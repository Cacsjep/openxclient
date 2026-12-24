//! Signing in with the Windows login of the browser (security.md 5.12), Kerberos only.
//!
//! 1. The page posts to `/api/signin/windows`. Without a word of the handshake the answer is 401 with
//!    `WWW-Authenticate: Negotiate`, and a browser that may sign in to this address with Windows
//!    (the Local intranet zone, or its own list of such addresses) sends the same request again,
//!    with a Kerberos ticket for this service (`HTTP/<name of the page>`).
//! 2. Windows checks the ticket here (`win::AcceptSide`). Only Kerberos is taken: a browser that
//!    falls back to NTLM is refused, because what NTLM gives cannot be passed on to Milestone.
//! 3. The login Windows makes from the ticket asks Milestone's identity server for a token, the way a
//!    typed Windows login does (`windows_login`), as far as the domain lets this computer pass it on
//!    (constrained delegation). The SID Milestone names must be the SID of the ticket.
//! 4. The session keeps that login in memory to renew its token; it ends with the session.
//!
//! The service never makes a login of a user by name alone (S4U): only a ticket the user's own
//! browser brought signs anybody in. Off until an administrator switches it on, and only over HTTPS.

use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};

/// The setting that switches it on: present means on.
const ON: &str = "windowsSignIn";

/// The longest word of the handshake taken, as base64: a ticket with many groups is some 12 KB.
const LONGEST_WORD: usize = 64 * 1024;

pub(super) const NOT_ON: &str = "Signing in with Windows is not switched on for this service.";
pub(super) const NO_TICKET: &str = "Your browser did not sign in with Windows. Ask your administrator to add the address of this page to the Local intranet zone.";
pub(super) const NOT_KERBEROS: &str = "Your browser did not sign in with Kerberos, so your Windows login cannot be passed on to Milestone. Ask your administrator to add the address of this page to the Local intranet zone, and to open it under its full name.";
pub(super) const NOT_TAKEN: &str = "Windows did not accept the sign-in of your browser. Sign in with your user name and password.";
pub(super) const NOT_PASSED_ON: &str = "Milestone did not accept your Windows sign-in through this service. Ask your administrator to allow this computer to pass logins on to Milestone's management server (Kerberos delegation).";
const NOT_THE_SAME: &str = "Milestone named another Windows account than your browser did, so nobody was signed in. The log of the service says more.";

/// Whether the page offers it: switched on, served over HTTPS and set up.
pub(super) fn offered(app: &AppState) -> bool {
    app.secure && app.store.setting(ON).is_some() && stored(app)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Asked {
    remember: bool,
    /// Only who the ticket names, without signing in: the sign-in card shows it before the user signs in.
    who: bool,
}

/// `POST /api/signin/windows`.
pub(super) async fn sign_in(State(app): State<App>, axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>, headers: HeaderMap, Json(asked): Json<Asked>) -> Result<Response, ApiError> {
    if !offered(&app) {
        return Err(fail(StatusCode::NOT_FOUND, NOT_ON));
    }
    let Some(word) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Negotiate ")) else {
        return Ok(challenge());
    };
    let word = word.trim().to_string();
    match tokio::time::timeout(SIGN_IN_WITHIN, with_ticket(&app, word, &peer_of(&peer), passed_on(&headers), asked)).await {
        Ok(answer) => answer,
        Err(_) => Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone's management server did not answer within {} seconds. It may be busy: try again in a moment.", SIGN_IN_WITHIN.as_secs()))),
    }
}

/// The answer to a request without a word of the handshake. The browser answers it itself, when it
/// may sign in to this address with Windows: the page sees it only when the browser may not.
pub(super) fn challenge() -> Response {
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Negotiate")], Json(json!({ "error": NO_TICKET }))).into_response()
}

/// What Windows made of the word of the browser.
enum Checked {
    Taken { sid: String, name: String, login: crate::win::UserToken },
    /// Windows took the word, but not with Kerberos (it asks for more, or agreed on NTLM).
    NotKerberos(String),
    /// Not a word Windows takes.
    Refused(i32),
}

/// Checks the word with Windows, where blocking is fine: it may ask a domain controller.
fn check(said: &[u8]) -> Checked {
    let mut side = match crate::win::AcceptSide::new(None) {
        Ok(side) => side,
        Err(code) => return Checked::Refused(code),
    };
    let done = match side.step(said) {
        Ok((done, _)) => done,
        Err(code) => return Checked::Refused(code),
    };
    let package = side.package().unwrap_or_default();
    if !done || !package.eq_ignore_ascii_case("Kerberos") {
        return Checked::NotKerberos(if package.is_empty() { "unknown".into() } else { package });
    }
    let login = match side.token() {
        Ok(login) => login,
        Err(code) => return Checked::Refused(code),
    };
    match login.user() {
        Some((sid, name)) => Checked::Taken { sid, name, login },
        None => Checked::Refused(0),
    }
}

pub(super) async fn with_ticket(app: &App, word: String, peer: &str, passed_on: bool, asked: Asked) -> Result<Response, ApiError> {
    let Some(server) = known_server(app) else {
        return Err(fail(StatusCode::NOT_FOUND, NOT_ON));
    };
    // Counted like a password: a word Windows does not take is a guess.
    let mut tried = app.signins.attempt("(windows)", peer, passed_on)?;
    let said = (word.len() <= LONGEST_WORD).then(|| STANDARD.decode(&word).ok()).flatten();
    let Some(said) = said.filter(|s| !s.is_empty()) else {
        tried.wrong = true;
        crate::warn!("windows sign-in refused reason=\"not a word of the handshake\"");
        return refused_login(StatusCode::UNAUTHORIZED, NOT_TAKEN).await;
    };
    let checked = tokio::task::spawn_blocking(move || check(&said)).await.unwrap_or(Checked::Refused(0));
    let (sid, name, login) = match checked {
        Checked::Taken { sid, name, login } => (sid, name, login),
        Checked::NotKerberos(package) => {
            // Windows took who it was: no guess, and a browser that cannot do Kerberos here says so.
            drop(tried);
            crate::warn!("windows sign-in refused reason=\"the browser did not sign in with kerberos\" {}", crate::log::kv("package", &package));
            return refused_login(StatusCode::UNAUTHORIZED, NOT_KERBEROS).await;
        }
        Checked::Refused(code) => {
            tried.wrong = true;
            crate::warn!("windows sign-in refused reason=\"windows did not take the ticket\" code={code:#010x}");
            return refused_login(StatusCode::UNAUTHORIZED, NOT_TAKEN).await;
        }
    };
    // Windows vouched for who it is: whatever comes now, this was no wrong attempt.
    drop(tried);
    // Who the browser is tells it nothing it does not know: its own Windows login, as Windows names it.
    if asked.who {
        return Ok(Json(json!({ "user": name })).into_response());
    }
    let _one = app.signins.at_once.acquire().await.map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping"))?;
    let mut client = Milestone::for_windows_login(&server, &name, login).map_err(|e| bad(e.message))?;
    let (known_as, milestone_sid) = match client.who_am_i().await {
        Ok(who) => who,
        Err(e) if e.bad_login => {
            crate::warn!("windows sign-in refused reason=\"milestone did not take the login this service passed on\" {}", crate::log::kv("user", &name));
            return refused_login(StatusCode::FORBIDDEN, NOT_PASSED_ON).await;
        }
        Err(e) if e.status == Some(403) => {
            if e.message == windows_login::NO_ROLE {
                app.store.audit(&name, "Sign-in refused", "The Windows account has no role in Milestone", false);
            }
            return refused_login(StatusCode::FORBIDDEN, e.message).await;
        }
        Err(e) => return Err(no_milestone(&server.server_url)(e)),
    };
    if !milestone_sid.eq_ignore_ascii_case(&sid) {
        crate::error!("windows sign-in refused reason=\"milestone named another account than the ticket\" {}", crate::log::kv("user", &name));
        return Err(fail(StatusCode::BAD_GATEWAY, NOT_THE_SAME));
    }
    client.signed_in_as(&known_as);
    begin_session(app, client, known_as, milestone_sid, &server.server_url, asked.remember).await
}

/// `GET /api/settings/windowssignin`: on or off, and whether the page is served so it can be.
pub(super) async fn get(State(app): State<App>) -> Json<Value> {
    Json(json!({ "on": app.store.setting(ON).is_some(), "secure": app.secure }))
}

#[derive(Deserialize)]
pub(super) struct Put {
    on: bool,
}

/// `PUT /api/settings/windowssignin`.
pub(super) async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Put>) -> R {
    if asked.on != app.store.setting(ON).is_some() {
        let written = kept(if asked.on { app.store.try_set_setting(ON, "true") } else { app.store.try_forget_setting(ON) });
        note(&app, &who, "Settings", &format!("Sign-in with the Windows login of the browser: {}", if asked.on { "on" } else { "off" }), &written);
        written?;
    }
    Ok(get(State(app)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_kerberos_ticket_is_taken_never_ntlm_nor_nonsense() {
        // A browser that can only do NTLM begins with its first word: Windows asks for more.
        let mut client = crate::win::Handshake::of_this_process("localhost", None).unwrap();
        let first = client.step(None).unwrap();
        let said = |checked: Checked| match checked {
            Checked::Taken { name, .. } => format!("taken as {name}"),
            Checked::NotKerberos(package) => format!("not kerberos: {package}"),
            Checked::Refused(code) => format!("refused {code:#010x}"),
        };
        assert_eq!(said(check(&first)), "not kerberos: NTLM");
        assert!(said(check(b"not a word of the handshake")).starts_with("refused "));
    }
}
