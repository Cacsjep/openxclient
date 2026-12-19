//! Signing in through an external identity provider (OpenID Connect), as Milestone has it set up.
//!
//! Milestone does the sign-in, on pages of its own and of the provider. OpenXClient takes part as
//! a web client of Milestone does, with the authorization code flow and PKCE:
//!
//! 1. `start` keeps what belongs to one sign-in (state, nonce, code verifier) here, gives the
//!    browser a short-lived cookie for it, and the page goes to Milestone's authorize page.
//! 2. Milestone sends the browser back to `https://<this page>/index.html` with a code. That is the
//!    page itself, a file: no route of the API is ever opened from another site, so the guard, the
//!    origin rule, the cookies (SameSite=Strict) and the content security policy need no exception.
//! 3. The page takes the code out of its address and hands it to `finish`, which exchanges it for
//!    the tokens, checks who it is, and ends like every other sign-in (`begin_session`).
//!
//! No token ever reaches the page. The code passes through the address of the page once; alone it
//! is worth nothing: the exchange needs the verifier, which never leaves the service.
//!
//! What is checked of the ID token: the signature (RS256 only, with a key Milestone publishes), who
//! made it and for whom, that it has not expired, and the nonce, which ties it to this sign-in.
//! The access token is not checked here: it comes from Milestone's own address in answer to our
//! request, is read for the name and the id of the user only, must name the user of the ID token,
//! and Milestone checks it itself with the first request it is used for (`begin_session`).
//!
//! Addresses and parameters are those of Milestone's own Web Client, measured on 2026 R2.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use zeroize::Zeroizing;

use super::*;
use crate::milestone::{claims_of, TokenAnswer, TOKEN_ENDPOINT, WEB_CLIENT_ID};

const DISCOVERY: &str = "/idp/.well-known/openid-configuration";
const PROVIDERS: &str = "/idp/.well-known/openid-configuration/externalproviders";
const KEYS: &str = "/idp/.well-known/openid-configuration/jwks";
const AUTHORIZE: &str = "/idp/connect/authorize";
const SCOPES: &str = "openid profile managementserver offline_access";

const SIGN_IN_COOKIE: &str = "oxc_signin";
/// How long somebody may take on the pages of Milestone and of the provider.
const FLOW_FOR: Duration = Duration::from_secs(600);
/// Sign-ins under way that are kept: in all, and of one address (the oldest goes for a new one).
const FLOWS_AT_MOST: usize = 500;
const FLOWS_PER_ADDRESS: usize = 20;
/// How long what the identity server offers is kept, a failure too, and an address it takes.
const KNOWN_FOR: Duration = Duration::from_secs(60);
/// How often a sign-in may be started in a minute: from one address, and by everybody.
const STARTS_PER_ADDRESS: u32 = 20;
const STARTS_OF_ALL: u32 = 100;
/// How far the clocks of the management server and of this computer may differ.
const CLOCKS_APART: i64 = 300;

const LOST: &str = "This sign-in is not known here any more: it took too long, or it was begun in another browser. Start it again.";

/// One sign-in that is on its way.
struct Flow {
    cookie: String,
    nonce: String,
    verifier: Zeroizing<String>,
    redirect: String,
    /// The management server it was begun at.
    server: String,
    /// The name of the provider, for the name of the user here.
    provider: String,
    remember: bool,
    peer: String,
    until: Instant,
}

/// What the identity server of one management server says about itself.
#[derive(Clone, Default)]
struct Known {
    server: String,
    issuer: String,
    keys: Value,
    /// The providers that are switched on: (id, display name).
    providers: Vec<(String, String)>,
}

#[derive(Default)]
pub struct Flows {
    open: Mutex<HashMap<String, Flow>>,
    /// Read once for everybody who asks; a failure is kept as nothing.
    known: tokio::sync::Mutex<Option<(Instant, Option<Known>)>>,
    /// Addresses Milestone took as a redirect address, with the server and until when that counts.
    taken: Mutex<HashMap<(String, String), Instant>>,
}

impl Flows {
    /// Every sign-in under way is over: the service went to another management server.
    pub(super) fn forget(&self) {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.taken.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub(super) fn tidy(&self, now: Instant) {
        self.open.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, f| f.until > now);
        self.taken.lock().unwrap_or_else(|e| e.into_inner()).retain(|_, until| *until > now);
    }

    /// Reads the providers anew the next time: one was made, changed or deleted.
    pub(super) async fn providers_changed(&self) {
        *self.known.lock().await = None;
    }

    fn keep(&self, state: String, flow: Flow, now: Instant) -> Result<(), ApiError> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.retain(|_, f| f.until > now);
        let mut own: Vec<(Instant, String)> = open.iter().filter(|(_, f)| f.peer == flow.peer).map(|(s, f)| (f.until, s.clone())).collect();
        own.sort();
        own.iter().take((own.len() + 1).saturating_sub(FLOWS_PER_ADDRESS)).for_each(|(_, s)| {
            open.remove(s);
        });
        if open.len() >= FLOWS_AT_MOST {
            return Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many sign-ins are under way. Wait a moment"));
        }
        open.insert(state, flow);
        Ok(())
    }

    /// The sign-in of this state, for the browser that began it. It is used up by this; a state
    /// that comes with another cookie leaves it where it is, for the browser it belongs to.
    fn take(&self, state: &str, cookie: &str, now: Instant) -> Option<Flow> {
        let mut open = self.open.lock().unwrap_or_else(|e| e.into_inner());
        open.get(state).filter(|f| f.until > now && !cookie.is_empty() && f.cookie == cookie)?;
        open.remove(state)
    }
}

fn sign_in_cookie(secure: bool) -> String {
    format!("{}{SIGN_IN_COOKIE}", if secure { "__Host-" } else { "" })
}

/// Goes with every answer of `finish`, and lives as long as a sign-in may take.
fn cookie_line(secure: bool, value: &str) -> String {
    format!("{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{}", sign_in_cookie(secure), if value.is_empty() { 0 } else { FLOW_FOR.as_secs() }, if secure { "; Secure" } else { "" })
}

/// Nobody can guess it: 244 random bits, in letters an address takes as they are.
fn secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn sha256(text: &str) -> ring::digest::Digest {
    ring::digest::digest(&ring::digest::SHA256, text.as_bytes())
}

/// What stands for a provider before anybody is signed in: its id at Milestone is not said.
fn choice_of(id: &str) -> String {
    URL_SAFE_NO_PAD.encode(&sha256(&format!("{} {id}", RUN.as_str())).as_ref()[..12])
}

/// The client that asks the identity server. It needs no login.
fn identity_server(app: &AppState) -> Result<(Milestone, ConnectionSettings), ApiError> {
    let server = known_server(app).filter(|_| stored(app)).ok_or_else(|| conflict("The service account is not set up yet. Open this page on the computer of the service itself, under localhost, and set it up there."))?;
    let client = Milestone::new(&ConnectionSettings { password: None, ..server.clone() }).map_err(|e| bad(e.message))?;
    Ok((client, server))
}

async fn read_json(client: &Milestone, path: &str) -> Result<Value, MsError> {
    let (status, _, body) = client.identity(path, None).await?;
    if status != 200 {
        return Err(MsError { message: format!("{path} answered with {status}"), status: Some(status), bad_login: false });
    }
    serde_json::from_str(&body).map_err(|_| MsError::new(format!("{path} gave an answer that is not JSON")))
}

async fn read_known(client: &Milestone, server: &str) -> Result<Known, MsError> {
    let providers: Vec<(String, String)> = read_json(client, PROVIDERS).await?.as_array().into_iter().flatten().filter_map(|p| {
        let id = p["loginProviderId"].as_str().filter(|id| devadmin::is_guid(id))?;
        let name = p["displayName"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("the identity provider");
        Some((id.to_string(), crate::models::cut(name, NAME_AT_MOST)))
    }).collect();
    // Without a provider nobody needs the rest.
    if providers.is_empty() {
        return Ok(Known { server: server.into(), ..Known::default() });
    }
    let issuer = read_json(client, DISCOVERY).await?["issuer"].as_str().unwrap_or("").to_string();
    if issuer.is_empty() {
        return Err(MsError::new("the identity server does not say its issuer"));
    }
    let keys = read_json(client, KEYS).await?["keys"].clone();
    Ok(Known { server: server.into(), issuer, keys, providers })
}

/// What the identity server offers, read at most once a minute for everybody, or now (`fresh`).
async fn known(app: &AppState, fresh: bool) -> Option<Known> {
    let (client, server) = identity_server(app).ok()?;
    let mut kept = app.external.known.lock().await;
    if let Some((at, known)) = kept.as_ref() {
        let same = known.as_ref().is_none_or(|k| k.server.eq_ignore_ascii_case(&server.server_url));
        if !fresh && same && at.elapsed() < KNOWN_FOR {
            return known.clone();
        }
    }
    let read = tokio::time::timeout(Duration::from_secs(10), read_known(&client, &server.server_url)).await.unwrap_or_else(|_| Err(MsError::new("no answer in time")));
    match &read {
        Ok(_) => crate::log::recovered("api", "external providers", "the identity providers of Milestone can be read again"),
        Err(e) => crate::log::trouble("api", "external providers", &format!("the identity providers of Milestone could not be read {}", crate::log::kv("said", &e.message))),
    }
    let known = read.ok();
    *kept = Some((Instant::now(), known.clone()));
    known
}

/// Whether anybody can sign in through a provider; false too when Milestone cannot be asked.
pub(super) async fn offered(app: &AppState) -> bool {
    known(app, false).await.is_some_and(|k| !k.providers.is_empty())
}

/// `GET /api/signin/providers`: the providers one can sign in through, for the sign-in page. Who
/// is not signed in learns their names and nothing else.
pub(super) async fn providers(State(app): State<App>) -> Json<Value> {
    let all = known(&app, false).await.map(|k| k.providers).unwrap_or_default();
    Json(json!(all.iter().map(|(id, name)| json!({ "choice": choice_of(id), "name": name })).collect::<Vec<_>>()))
}

/// The address Milestone sends the browser back to: the page as it was opened. The browser names
/// it in `Origin`, which the guard has compared with the address of the request; whether it is one
/// to send a code to, Milestone's own list decides (`taken`). Only https, as Milestone asks.
pub(super) fn own_address(headers: &HeaderMap) -> Result<String, ApiError> {
    let origin = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()).unwrap_or("");
    let (host, port) = origin.strip_prefix("https://").and_then(host_port).ok_or_else(|| bad("Signing in through an identity provider needs this page to be opened with https://"))?;
    Ok(format!("https://{host}{}/index.html", port.filter(|p| *p != 443).map(|p| format!(":{p}")).unwrap_or_default()))
}

/// The address of the management server for the browser: that of the settings, but where the
/// service reaches it as its own computer, the browser takes the host it found this page at.
pub(super) fn for_browser(server: &str, page: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(server).ok()?;
    let host = url.host_str()?.trim_matches(['[', ']']).to_string();
    if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback()) {
        let page = reqwest::Url::parse(page).ok()?;
        url.set_host(page.host_str()).ok()?;
    }
    Some(url)
}

/// The parameters of Milestone's authorize page.
fn authorize<'a>(redirect: &'a str, state: &'a str, nonce: &'a str, challenge: &'a str) -> Vec<(&'a str, &'a str)> {
    vec![("client_id", WEB_CLIENT_ID), ("response_type", "code"), ("scope", SCOPES), ("redirect_uri", redirect), ("state", state), ("nonce", nonce), ("code_challenge", challenge), ("code_challenge_method", "S256")]
}

/// Whether Milestone sends a browser back to this address, asked the way a browser would ask.
/// Measured on 2026 R2: an address that is not in its list of redirect addresses for web clients
/// leads to its error page, one that is to its sign-in page. The list itself cannot be read.
pub(super) async fn taken(app: &AppState, redirect: &str) -> Result<bool, ApiError> {
    let (client, server) = identity_server(app)?;
    let key = (server.server_url.to_lowercase(), redirect.to_string());
    if app.external.taken.lock().unwrap_or_else(|e| e.into_inner()).get(&key).is_some_and(|until| *until > Instant::now()) {
        return Ok(true);
    }
    let (state, nonce, challenge) = (secret(), secret(), URL_SAFE_NO_PAD.encode(sha256(&secret()).as_ref()));
    let query = reqwest::Url::parse_with_params("http://localhost/", authorize(redirect, &state, &nonce, &challenge)).ok().and_then(|u| u.query().map(String::from)).unwrap_or_default();
    let (status, to, _) = client.identity(&format!("{AUTHORIZE}?{query}"), None).await.map_err(no_milestone(&server.server_url))?;
    let to = to.filter(|_| (300..400).contains(&status)).ok_or_else(|| fail(StatusCode::BAD_GATEWAY, format!("The identity server of Milestone answered with {status} and no sign-in page")))?;
    let path = to.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_lowercase();
    let taken = !path.ends_with("/error");
    if taken {
        app.external.taken.lock().unwrap_or_else(|e| e.into_inner()).insert(key, Instant::now() + KNOWN_FOR);
    }
    Ok(taken)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Start {
    choice: String,
    remember: bool,
}

/// `POST /api/signin/start`: where the page goes to sign in through a provider.
pub(super) async fn start(State(app): State<App>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(asked): Json<Start>) -> Result<Response, ApiError> {
    let peer = peer_of(&peer);
    not_too_often(&format!("address {peer}"), "external sign-ins", STARTS_PER_ADDRESS)?;
    not_too_often("everybody", "external sign-ins", STARTS_OF_ALL)?;
    let redirect = own_address(&headers)?;
    let (_, server) = identity_server(&app)?;
    let all = known(&app, false).await.map(|k| k.providers).unwrap_or_default();
    let (id, provider) = all.into_iter().find(|(id, _)| choice_of(id) == asked.choice).ok_or_else(|| not_found("This way to sign in"))?;
    if !taken(&app, &redirect).await? {
        crate::warn!("external sign-in not started: Milestone does not take the address {} {}", crate::log::kv("address", &redirect), crate::log::kv("peer", &peer));
        return Err(conflict(format!("Milestone does not send anybody back to this page yet. An administrator has to add {redirect} to the redirect URIs for web clients in the Management Client.")));
    }
    let (state, nonce, verifier, cookie) = (secret(), secret(), Zeroizing::new(secret()), secret());
    let challenge = URL_SAFE_NO_PAD.encode(sha256(&verifier).as_ref());
    let provider_hint = format!("idp:{id}");
    let mut to = for_browser(&server.server_url, &redirect).ok_or_else(|| bad("The address of the management server is not valid"))?;
    to.set_path(AUTHORIZE);
    to.query_pairs_mut().extend_pairs(authorize(&redirect, &state, &nonce, &challenge)).append_pair("acr_values", &provider_hint).append_pair("prompt", "login");
    crate::info!("external sign-in started {} {}", crate::log::kv("provider", &provider), crate::log::kv("peer", &peer));
    app.external.keep(state, Flow { cookie: cookie.clone(), nonce, verifier, redirect, server: server.server_url, provider, remember: asked.remember, peer, until: Instant::now() + FLOW_FOR }, Instant::now())?;
    Ok(([(header::SET_COOKIE, cookie_line(app.secure, &cookie))], Json(json!({ "go": to.as_str() }))).into_response())
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Finish {
    code: String,
    state: String,
    error: String,
}

/// `POST /api/signin/finish`: the page is back with what Milestone gave it.
pub(super) async fn finish(State(app): State<App>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(asked): Json<Finish>) -> Result<Response, ApiError> {
    let answer = match tokio::time::timeout(SIGN_IN_WITHIN, sign_in_with(&app, asked, &headers, &peer_of(&peer))).await {
        Ok(answer) => answer,
        Err(_) => Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone's management server did not answer within {} seconds. It may be busy: try again in a moment.", SIGN_IN_WITHIN.as_secs()))),
    };
    let mut answer = answer.unwrap_or_else(IntoResponse::into_response);
    if let Ok(over) = header::HeaderValue::from_str(&cookie_line(app.secure, "")) {
        answer.headers_mut().append(header::SET_COOKIE, over);
    }
    Ok(answer)
}

async fn sign_in_with(app: &App, asked: Finish, headers: &HeaderMap, peer: &str) -> Result<Response, ApiError> {
    // A state or a code that is none is a guess, counted like a wrong password.
    let mut tried = app.signins.attempt("(external)", peer, passed_on(headers))?;
    let cookie = cookie_named(headers, &sign_in_cookie(app.secure)).unwrap_or_default();
    let Some(flow) = app.external.take(&asked.state, &cookie, Instant::now()) else {
        tried.wrong = true;
        crate::warn!("external sign-in refused reason=\"no sign-in of this browser is under way\"");
        return refused_login(StatusCode::UNAUTHORIZED, LOST).await;
    };
    let (client, server) = identity_server(app)?;
    if !server.server_url.eq_ignore_ascii_case(&flow.server) {
        return Err(conflict("The service was connected to another management server meanwhile. Sign in again."));
    }
    let provider = &flow.provider;
    if !asked.error.is_empty() || asked.code.is_empty() {
        // Only a word of the protocol: what stands in an address may be anybody's.
        let word: String = asked.error.chars().filter(|c| c.is_ascii_lowercase() || *c == '_').take(40).collect();
        crate::warn!("external sign-in ended without a code {} {}", crate::log::kv("provider", provider), crate::log::kv("said", &word));
        return refused_login(StatusCode::UNAUTHORIZED, if word == "access_denied" { format!("The sign-in through {provider} was cancelled.") } else { format!("Milestone did not finish the sign-in through {provider}. The log of the service says more.") }).await;
    }
    let _one = app.signins.at_once.acquire().await.map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping"))?;
    let form = [("grant_type", "authorization_code"), ("client_id", WEB_CLIENT_ID), ("code", asked.code.as_str()), ("code_verifier", flow.verifier.as_str()), ("redirect_uri", flow.redirect.as_str())];
    let (status, _, body) = client.identity(TOKEN_ENDPOINT, Some(&form)).await.map_err(no_milestone(&server.server_url))?;
    let body = Zeroizing::new(body);
    let given: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if status != 200 {
        tried.wrong = given["error"] == "invalid_grant";
        let word: String = given["error"].as_str().unwrap_or("").chars().filter(|c| c.is_ascii_lowercase() || *c == '_').take(40).collect();
        crate::warn!("external sign-in refused {} status={status} {}", crate::log::kv("provider", provider), crate::log::kv("said", &word));
        return refused_login(StatusCode::UNAUTHORIZED, format!("Milestone did not finish the sign-in through {provider}. Start it again.")).await;
    }
    drop(tried);
    let not_checked = |why: &str| {
        crate::error!("external sign-in refused: the token of Milestone does not hold {} {}", crate::log::kv("provider", provider), crate::log::kv("reason", why));
        fail(StatusCode::BAD_GATEWAY, "The answer of Milestone's identity server could not be checked, so nobody was signed in. The log of the service says more.")
    };
    let id_token = given["id_token"].as_str().unwrap_or("");
    let checked = match known(app, false).await {
        // A key that came since the last reading: read once more.
        Some(k) if !knows_key(id_token, &k.keys) => known(app, true).await,
        k => k,
    };
    let checked = checked.ok_or_else(|| not_checked("the keys of the identity server could not be read"))?;
    let claims = check_id_token(id_token, &checked.keys, &checked.issuer, &flow.nonce, Utc::now().timestamp()).map_err(not_checked)?;
    let answer = TokenAnswer::read(&given).map_err(|e| not_checked(&e.message))?;
    let who = claims_of(&answer.access.token);
    let sid = who["sub"].as_str().unwrap_or("").to_uppercase();
    if sid.is_empty() || claims["sub"].as_str().is_none_or(|sub| !sub.eq_ignore_ascii_case(&sid)) {
        return Err(not_checked("the two tokens name different users"));
    }
    let name = who["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&sid).to_string();
    let mut user = Milestone::for_external(&server, &name, answer).map_err(|e| bad(e.message))?;
    let known_as = name_here(&name, who["idp"].as_str().unwrap_or(""));
    user.signed_in_as(&known_as);
    begin_session(app, user, known_as, sid, &server.server_url, flow.remember).await
}

/// What a user of a provider is called here: "anna@corp.example (external)". What is theirs here
/// (exports, limits, kept tabs) goes by the name, and the provider chooses it: without the word beside
/// it a user there could be called like a basic user or a Windows account and have what is that
/// one's. Not the name of the provider: renaming it would take everybody's exports away. Somebody who took Milestone's own login on that page (`idp` "local", measured on
/// 2026 R2) is who they are with a password.
fn name_here(name: &str, idp: &str) -> String {
    if idp == "local" { name.to_string() } else { format!("{name} (external)") }
}

fn part(token: &str, n: usize) -> Option<Value> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(token.split('.').nth(n)?).ok()?).ok()
}

/// The published key a token says it was signed with.
fn key_of<'a>(token: &str, keys: &'a Value) -> Option<&'a Value> {
    let head = part(token, 0)?;
    let kid = head["kid"].as_str()?;
    keys.as_array()?.iter().find(|k| k["kid"] == kid && k["kty"] == "RSA")
}

fn knows_key(token: &str, keys: &Value) -> bool {
    key_of(token, keys).is_some()
}

/// The claims of an ID token that holds, or why it does not. `now` in seconds since 1970.
fn check_id_token(token: &str, keys: &Value, issuer: &str, nonce: &str, now: i64) -> Result<Value, &'static str> {
    let (signed, signature) = token.rsplit_once('.').filter(|(signed, _)| signed.matches('.').count() == 1).ok_or("there is no ID token")?;
    // Never "none", and never a kind where the public key would be the secret.
    if part(token, 0).is_none_or(|head| head["alg"] != "RS256") {
        return Err("it is not signed with RS256");
    }
    let key = key_of(token, keys).ok_or("its key is not one the identity server publishes")?;
    let number = |name: &str| key[name].as_str().and_then(|v| URL_SAFE_NO_PAD.decode(v).ok()).ok_or("its key cannot be read");
    let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| "its signature cannot be read")?;
    ring::signature::RsaPublicKeyComponents { n: number("n")?, e: number("e")? }
        .verify(&ring::signature::RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &signature)
        .map_err(|_| "its signature is wrong")?;
    let claims = part(token, 1).ok_or("it cannot be read")?;
    if issuer.is_empty() || claims["iss"] != issuer {
        return Err("another identity server made it");
    }
    let for_us = match &claims["aud"] {
        Value::String(one) => one == WEB_CLIENT_ID,
        // With others beside it, it must have been given to this client (`azp`).
        Value::Array(all) => all.iter().any(|a| a == WEB_CLIENT_ID) && (all.len() == 1 || claims["azp"] == WEB_CLIENT_ID),
        _ => false,
    };
    if !for_us {
        return Err("it is for another client");
    }
    if claims["exp"].as_i64().is_none_or(|exp| exp.saturating_add(CLOCKS_APART) < now) {
        return Err("it has expired");
    }
    if nonce.is_empty() || claims["nonce"] != nonce {
        return Err("it is of another sign-in");
    }
    Ok(claims)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An RSA key made for these tests and used nowhere else: n, e, d, p, q, dp, dq, qi as a JSON Web Key has them.
    const KEY: [&str; 8] = [
        "m_uxP2cOcYNtyzTQCSIdMYQNB5iSd2a3FNdM7AyjVDKueSdicVrxNr7C4v7vBZz5S0qIOOo2mKybqz1E4xunMhEHG4YPSh41uRdbqZVkGaNmBQAfrpFLceKPKtY25QRtyeU3LNWThx8eRts8J0MlzsNpLTf4OuLi_hRZW_f0I1a3smZbk1c5g-V0m8cbJQJ85OIOcVtl03e-6JKFmGQe_G-H0b-34UeVrCaUn9W6HK9O_8r0WN6C6iy5RFmKZwZtVlCr1znhLbrkPIkKpJxxIbmUC_gSadev5YeldCslMEvdkBcj4FpQBYpmsAg8uC9UwKg5bCMFpVjgpc_uO-ta-Q",
        "AQAB",
        "EfJGLSWKCaDlvbrEkbxxT-xhxGU3OtIgT99KnCEDHLGdFdbkcmbUeGg_y3ap4QMzwogffq7h27SGT5Aj0B5zIOVJJE9LDIvHwhUwKGWGCBYe64XdX0wbuk1nC_ZsB_L3v8Il1Dx5dhMsPFpGhDzrSWv9uqRlJL9Mfw-vzU9MsVD_oNTomWau0y1Y5yrk4kE_zQvdn9DAEoeDPIohfAi3r9jHDzv7oc9PcSHLcFWrq8INsKwcD4Xx_9B9XbLxWtR5yv6a4hYrgDwxS0sG0EtjZu2Df7JeeP5GehzpNJOipf7ATYVsYSMMQq4zg2Je2exqwlFpZqXpny5waRYOx7Ke5Q",
        "zCvFcm_4mvDopJR0dv2Ey_tq80IDCDX3AN4E8swdXhh_iDkpeyESiQ50jrvm85cP1ZuhfHocxUkH3XSZcXCYerVJdAuqpIWF0bBf83hc7bTupb9TIO2n4sJsuY9Q_zaDp0WSAJJb4YKUKenZXQ_0Q0g_L7P-tbFUd3Iu6yAI1FU",
        "w5Rk_UK7GmYQeeCKYPW9VJ9t3Z3torjFcSG0JksEf7O4OEtFLM8ufyTDDjq99kj-3sDQHATznTs0wjS6P2LS_8cQvtIeZ-fREYMx7DSNAApULBvYE5F3NcUSpL_xthXYmbDVJamHUVB4Jz8JPUR0y8K9kZ-nBgNPZbq0YJfaMBU",
        "DimTHqcJtaW0XYY2tfJL_eJIvur7Ttx_b7321ei2uMo2PnrIl9PpdzxbdXMvSAJYhNaw0vOdf0nbk878vdOzn_9nQvd0NMlWSP9VCIx21b5RN4oX-BbEKISYCh8Y3Tso0reOsx9z5CaspGOmQkBTDz-5slNn_a55T3fKLWEhe6k",
        "noAMuBL0fxhoEd2fR6Tfo0zxRMFQbKdBm8WssbvqEXQcv8KAdSgSjofEbCu-93GA3BV2kr6Qj8QDpcAFkIkOZqt1LrAqZBrCnGaudra_7mBwhq6qFnG1IqZrzYig4ugheayNkNArEgMc3PGBE13_KYLRDstMGNtl5RPCSuXFtWE",
        "N92hBMmGeqzJbBKL4QFf3YTtZuInPLFLhbx1FbuBw-VVAKuofSNiyN9ngKvgTiTmu0XieTPAG7VxJ2evZUI8rV7JT2G6UBZwRAkvrVcLZfJKRWyNFin9Zoaqv19hIAyPL4uTPMWxNkG3Alb-yk7qArDMD2oIwh4wcgq2LOY7P4k",
    ];

    pub(crate) fn keys() -> Value {
        json!([{ "kty": "RSA", "use": "sig", "alg": "RS256", "kid": "one", "n": KEY[0], "e": KEY[1] }])
    }

    /// A token as the identity server signs it, with any head.
    pub(crate) fn signed(head: Value, claims: &Value) -> String {
        let part: Vec<Vec<u8>> = KEY.iter().map(|k| URL_SAFE_NO_PAD.decode(k).unwrap()).collect();
        let components = ring::rsa::KeyPairComponents { public_key: ring::rsa::PublicKeyComponents { n: &part[0], e: &part[1] }, d: &part[2], p: &part[3], q: &part[4], dP: &part[5], dQ: &part[6], qInv: &part[7] };
        let pair = ring::rsa::KeyPair::from_components(&components).unwrap();
        let text = format!("{}.{}", URL_SAFE_NO_PAD.encode(head.to_string()), URL_SAFE_NO_PAD.encode(claims.to_string()));
        let mut signature = vec![0; pair.public().modulus_len()];
        pair.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), text.as_bytes(), &mut signature).unwrap();
        format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    #[test]
    fn an_id_token_holds_only_when_milestone_signed_it_for_this_very_sign_in() {
        let head = || json!({ "alg": "RS256", "kid": "one" });
        let good = json!({ "iss": "http://vms/IDP", "aud": WEB_CLIENT_ID, "sub": "a", "nonce": "n1", "exp": 1000 });
        let with = |key: &str, value: Value| { let mut c = good.clone(); c[key] = value; c };
        let check = |token: &str| check_id_token(token, &keys(), "http://vms/IDP", "n1", 1000).map(|c| c["sub"].clone());
        let token = signed(head(), &good);
        assert_eq!(check(&token), Ok(json!("a")));
        assert_eq!(check(&signed(head(), &with("aud", json!([WEB_CLIENT_ID])))), Ok(json!("a")));
        for (claims, why) in [
            (with("iss", json!("http://evil/IDP")), "another identity server made it"),
            (with("aud", json!("VmsAdminClient")), "it is for another client"),
            (with("aud", json!([WEB_CLIENT_ID, "other"])), "it is for another client"),
            (with("aud", Value::Null), "it is for another client"),
            (with("nonce", json!("n2")), "it is of another sign-in"),
            (with("nonce", Value::Null), "it is of another sign-in"),
            (with("exp", json!(1000 - CLOCKS_APART - 1)), "it has expired"),
            (with("exp", Value::Null), "it has expired"),
        ] {
            assert_eq!(check(&signed(head(), &claims)), Err(why), "{claims}");
        }
        // Another key, no signature, a changed one, claims put under the signature of others.
        assert_eq!(check(&signed(json!({ "alg": "RS256", "kid": "two" }), &good)), Err("its key is not one the identity server publishes"));
        for alg in ["none", "HS256", "PS256"] {
            assert_eq!(check(&signed(json!({ "alg": alg, "kid": "one" }), &good)), Err("it is not signed with RS256"));
        }
        let parts: Vec<&str> = token.split('.').collect();
        let other = URL_SAFE_NO_PAD.encode(with("sub", json!("b")).to_string());
        assert_eq!(check(&format!("{}.{other}.{}", parts[0], parts[2])), Err("its signature is wrong"));
        assert_eq!(check(&format!("{}.{}.", parts[0], parts[1])), Err("its signature is wrong"));
        for broken in ["", "a", "a.b", "a.b.c.d"] {
            assert!(check(broken).is_err(), "{broken}");
        }
        // The nonce of a sign-in is never empty, and neither is the issuer.
        assert!(check_id_token(&signed(head(), &with("nonce", json!(""))), &keys(), "http://vms/IDP", "", 1000).is_err());
        assert!(check_id_token(&signed(head(), &with("iss", json!(""))), &keys(), "", "n1", 1000).is_err());
    }

    #[test]
    fn the_browser_is_sent_back_to_the_page_it_had_open_and_only_over_https() {
        let origin = |text: &str| { let mut h = HeaderMap::new(); h.insert(header::ORIGIN, text.parse().unwrap()); own_address(&h).ok() };
        assert_eq!(origin("https://OXC.example:5290").as_deref(), Some("https://oxc.example:5290/index.html"));
        assert_eq!(origin("https://oxc.example").as_deref(), Some("https://oxc.example/index.html"));
        assert_eq!(origin("https://[2001:db8::1]:5290").as_deref(), Some("https://[2001:db8::1]:5290/index.html"));
        for none in ["http://oxc.example:5290", "null", "https://", "https://a@b", ""] {
            assert_eq!(origin(none), None, "{none}");
        }
        assert!(own_address(&HeaderMap::new()).is_err());
        let to = |server: &str| for_browser(server, "https://oxc.example:5290/index.html").unwrap().to_string();
        assert_eq!((to("https://localhost"), to("https://127.0.0.1:8443"), to("https://vms.example")), ("https://oxc.example/".into(), "https://oxc.example:8443/".into(), "https://vms.example/".into()));
    }

    #[test]
    fn a_sign_in_is_good_once_for_its_own_browser_and_for_a_while_and_they_are_not_kept_without_end() {
        let flows = Flows::default();
        let now = Instant::now();
        let flow = |cookie: &str, peer: &str, until: Instant| Flow { cookie: cookie.into(), nonce: "n".into(), verifier: Zeroizing::new("v".into()), redirect: "r".into(), server: "s".into(), provider: "p".into(), remember: false, peer: peer.into(), until };
        flows.keep("one".into(), flow("c1", "192.0.2.1", now + FLOW_FOR), now).unwrap();
        // With another cookie or none it is not given out, and stays for who began it.
        assert!(flows.take("one", "c2", now).is_none() && flows.take("one", "", now).is_none() && flows.take("two", "c1", now).is_none());
        assert!(flows.take("one", "c1", now).is_some() && flows.take("one", "c1", now).is_none(), "once");
        flows.keep("late".into(), flow("c1", "192.0.2.1", now + FLOW_FOR), now).unwrap();
        assert!(flows.take("late", "c1", now + FLOW_FOR).is_none());
        // One address has so many, the oldest goes; all together have an upper end.
        for n in 0..FLOWS_PER_ADDRESS + 1 {
            flows.keep(format!("s{n}"), flow("c", "192.0.2.1", now + FLOW_FOR + Duration::from_secs(n as u64)), now).unwrap();
        }
        assert!(flows.take("s0", "c", now).is_none() && flows.take("s1", "c", now).is_some());
        let full = (0..FLOWS_AT_MOST).find_map(|n| flows.keep(format!("t{n}"), flow("c", &format!("peer {n}"), now + FLOW_FOR), now).err());
        assert_eq!(full.map(|e| e.0), Some(StatusCode::TOO_MANY_REQUESTS));
        flows.forget();
        assert!(flows.open.lock().unwrap().is_empty());
    }

    #[test]
    fn a_user_of_a_provider_is_never_called_like_a_user_of_milestone() {
        assert_eq!(name_here("CORP\\boss", "0d7c3a52"), "CORP\\boss (external)");
        assert_eq!(name_here("anna", ""), "anna (external)");
        assert_eq!(name_here("anna", "local"), "anna");
    }
}
