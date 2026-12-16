//! The external identity provider Milestone signs people in through, as its Management Client has
//! it under Tools > Options: the provider, the claims registered for it, and the claims that put
//! its users into a role. With the login of the administrator who asks.
//!
//! The client secret goes one way: it is sent to Milestone and said nowhere, only whether one is
//! set. Milestone's list of redirect addresses for web clients has no documented interface
//! (looked for on 2026 R2 in the configuration API, its SOAP twin and the identity server): the
//! page shows the address to enter and whether Milestone takes it (`external::taken`).

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::{guid, lost};
use super::external;
use super::{bad, changed_values, done, gone, name_of, not_found, note, refused, role_id, short_enough, ApiError, App, Me, Who, NAME_AT_MOST, R};

const SECRET_AT_MOST: usize = 1024;
const ADDRESS_AT_MOST: usize = 2048;

/// What may be written of a provider; any other key is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Asked {
    name: Option<String>,
    authority: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    callback_path: Option<String>,
    prompt_for_login: Option<bool>,
    user_name_claim_type: Option<String>,
    scopes: Option<Vec<String>>,
    enabled: Option<bool>,
}

/// One word: no space in it and nothing that cannot be seen.
fn word(text: &str, what: &str, at_most: usize) -> Result<String, ApiError> {
    let text = text.trim();
    if text.chars().count() > at_most {
        return Err(bad(format!("{what} can have at most {at_most} characters.")));
    }
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad(format!("{what} cannot hold spaces.")));
    }
    Ok(text.to_string())
}

fn needed(text: &str, what: &str, at_most: usize) -> Result<String, ApiError> {
    match word(text, what, at_most)? {
        empty if empty.is_empty() => Err(bad(format!("{what} is needed."))),
        text => Ok(text),
    }
}

/// The address of the provider. Milestone takes none without encryption (measured on 2026 R2).
fn authority(text: &str) -> Result<String, ApiError> {
    let text = needed(text, "The authority", ADDRESS_AT_MOST)?;
    let url = reqwest::Url::parse(&text).ok().filter(|u| u.host_str().is_some() && u.username().is_empty() && u.password().is_none() && u.query().is_none() && u.fragment().is_none());
    match url {
        Some(u) if u.scheme() == "https" => Ok(text),
        _ => Err(bad("The authority is the address of the identity provider and starts with https://")),
    }
}

fn callback_path(text: &str) -> Result<String, ApiError> {
    let text = word(text, "The callback path", NAME_AT_MOST)?;
    if !text.starts_with('/') || text.len() < 2 || text.contains("..") || !text.chars().all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c)) {
        return Err(bad("The callback path starts with / and holds letters, digits, - and _ only, like /signin-oidc"));
    }
    Ok(text)
}

/// What is to be written, out of what was asked.
fn wanted(asked: Asked) -> Result<Map<String, Value>, ApiError> {
    let mut out = Map::new();
    if asked.name.is_some() {
        out.insert("name".into(), json!(name_of(asked.name.as_deref(), "An identity provider", NAME_AT_MOST)?));
    }
    if let Some(text) = asked.authority {
        out.insert("authority".into(), json!(authority(&text)?));
    }
    if let Some(text) = asked.client_id {
        out.insert("clientId".into(), json!(needed(&text, "The client ID", NAME_AT_MOST)?));
    }
    // An empty one is none typed: the one Milestone has stays.
    if let Some(secret) = asked.client_secret.filter(|s| !s.is_empty()) {
        if secret.chars().count() > SECRET_AT_MOST || secret.chars().any(char::is_control) {
            return Err(bad(format!("The client secret can have at most {SECRET_AT_MOST} characters, and no line breaks.")));
        }
        out.insert("clientSecret".into(), json!(secret));
    }
    if let Some(text) = asked.callback_path {
        out.insert("callbackPath".into(), json!(callback_path(&text)?));
    }
    if let Some(on) = asked.prompt_for_login {
        out.insert("promptForLogin".into(), json!(on));
    }
    if let Some(text) = asked.user_name_claim_type {
        out.insert("userNameClaimType".into(), json!(word(&text, "The claim for the user name", NAME_AT_MOST)?));
    }
    if let Some(list) = asked.scopes {
        short_enough(&list, "scopes")?;
        let mut scopes: Vec<String> = vec![];
        for scope in list {
            let scope = word(&scope, "A scope", NAME_AT_MOST)?;
            if !scope.is_empty() && !scopes.contains(&scope) {
                scopes.push(scope);
            }
        }
        out.insert("scopes".into(), json!(scopes));
    }
    if let Some(on) = asked.enabled {
        out.insert("enabled".into(), json!(on));
    }
    Ok(out)
}

/// A provider as the page gets it: named one by one, so that nothing else of it ever goes along.
fn shown(p: &Value, claims: Vec<Value>) -> Value {
    json!({
        "id": p["id"], "name": p["name"], "authority": p["authority"], "clientId": p["clientId"], "hasSecret": p["clientSecretHasValue"] == true,
        "callbackPath": p["callbackPath"], "promptForLogin": p["promptForLogin"] == true, "userNameClaimType": p["userNameClaimType"].as_str().unwrap_or(""),
        "scopes": p["scopes"].as_array().cloned().unwrap_or_default(), "enabled": p["enabled"] == true, "claims": claims,
    })
}

async fn read(me: &Me) -> Result<Vec<Value>, ApiError> {
    Ok(me.client.call(Method::GET, "loginProviders?disabled", None).await.map_err(refused)?["array"].as_array().cloned().unwrap_or_default())
}

async fn claims_of(me: &Me, id: &str) -> Result<Vec<Value>, ApiError> {
    let all = me.client.call(Method::GET, &format!("loginProviders/{id}/registeredClaims"), None).await.map_err(lost("This identity provider"))?;
    let mut claims: Vec<Value> = all["array"].as_array().into_iter().flatten().map(|c| json!({ "id": claim_id(c), "name": c["name"], "displayName": c["displayName"], "caseSensitive": c["caseSensitive"] == true })).collect();
    claims.sort_by(|a, b| crate::report::natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    Ok(claims)
}

/// The id of a registered claim is a number at Milestone, or a text that holds one.
fn claim_id(claim: &Value) -> String {
    match &claim["id"] {
        Value::String(id) => id.clone(),
        Value::Number(id) => id.to_string(),
        _ => claim["relations"]["self"]["id"].as_str().unwrap_or("").to_string(),
    }
}

fn named(p: &Value) -> String {
    p["name"].as_str().unwrap_or("").to_string()
}

async fn one(me: &Me, id: &str) -> Result<(String, Value), ApiError> {
    let id = guid(id, "This identity provider")?;
    // Milestone answers 400 for an id it does not have, so the list is looked through.
    let found = read(me).await?.into_iter().find(|p| p["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(&id)));
    found.map(|p| (id, p)).ok_or_else(|| not_found("This identity provider"))
}

/// `GET /api/loginproviders`
pub async fn list(Extension(me): Extension<Me>) -> R {
    let mut out = vec![];
    let providers = read(&me).await?;
    // Which roles go by a claim: Milestone removes none that is in use. One request for all roles (measured on 2026 R2: the key is "Claim", and is left out where a role has none).
    let roles = if providers.is_empty() { None } else { me.client.call(Method::GET, "roles?includeChildren=claims", None).await.ok() };
    for p in providers {
        let mut claims = claims_of(&me, &guid(p["id"].as_str().unwrap_or(""), "This identity provider")?).await?;
        if let Some(roles) = &roles {
            for claim in &mut claims {
                let goes_by = |c: &Value| c["claimName"] == claim["name"] && c["claimProvider"].as_str().unwrap_or("").eq_ignore_ascii_case(p["id"].as_str().unwrap_or(""));
                let mut used: Vec<Value> = roles["array"].as_array().into_iter().flatten().filter(|r| r["Claim"].as_array().or_else(|| r["claims"].as_array()).is_some_and(|all| all.iter().any(goes_by))).map(|r| json!({ "id": r["id"], "name": r["name"] })).collect();
                used.sort_by(|a, b| crate::report::natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
                claim["roles"] = used.into();
            }
        }
        out.push(shown(&p, claims));
    }
    Ok(Json(json!({ "items": out })))
}

/// `POST /api/loginproviders/address`: the address of this page as Milestone has to know it, and
/// whether it does; and where the provider sends its users back to, which is Milestone.
pub async fn address(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap) -> R {
    super::not_too_often(&me.user, "redirect address checks", 60)?;
    let page = external::own_address(&headers)?;
    let milestone = external::for_browser(me.client.base(), &page).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
    let (taken, said) = match external::taken(&app, &page).await {
        Ok(taken) => (json!(taken), Value::Null),
        Err(e) => (Value::Null, e.1["error"].clone()),
    };
    Ok(Json(json!({ "page": page, "taken": taken, "said": said, "callback": format!("{milestone}/idp") })))
}

/// The values of a provider in the order of the page, as Activity says them. Never the secret.
fn in_words(body: &Map<String, Value>) -> String {
    let mut words = vec![];
    let _ = changed_values(&Value::Object(body.clone()), "", None, &mut words);
    words.join(", ")
}

/// `POST /api/loginproviders`
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    if asked.client_secret.as_deref().unwrap_or("").is_empty() {
        return Err(bad("The client secret is needed."));
    }
    let asked = Asked {
        name: Some(asked.name.unwrap_or_default()),
        authority: Some(asked.authority.unwrap_or_default()),
        client_id: Some(asked.client_id.unwrap_or_default()),
        callback_path: asked.callback_path.filter(|p| !p.trim().is_empty()).or_else(|| Some("/signin-oidc".into())),
        enabled: Some(asked.enabled.unwrap_or(true)),
        ..asked
    };
    let body = wanted(asked)?;
    let detail = format!("{}; {}", body["name"].as_str().unwrap_or(""), in_words(&body.iter().filter(|(k, _)| *k != "name").map(|(k, v)| (k.clone(), v.clone())).collect()));
    let made = me.client.call_once(Method::POST, "loginProviders", Value::Object(body)).await.map_err(refused);
    note(&app, &who, "Identity provider created", &detail, &made);
    let made = made?;
    app.external.providers_changed().await;
    Ok(Json(json!({ "ok": true, "id": made["result"]["id"] })))
}

/// `PUT /api/loginproviders/{id}`: only what differs is written.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Asked>) -> R {
    let mut body = wanted(asked)?;
    let (id, old) = one(&me, &id).await?;
    body.retain(|key, new| key == "clientSecret" || old[key.as_str()] != *new);
    if body.is_empty() {
        return done();
    }
    let mut words = vec![];
    changed_values(&Value::Object(body.clone()), "", Some(&old), &mut words).map_err(bad)?;
    let result = me.client.call_once(Method::PATCH, &format!("loginProviders/{id}"), Value::Object(body)).await.map_err(lost("This identity provider"));
    note(&app, &who, "Identity provider changed", &format!("{}; {}", named(&old), words.join(", ")), &result);
    app.external.providers_changed().await;
    result?;
    done()
}

/// `DELETE /api/loginproviders/{id}`: its users cannot sign in any more, and one that is made
/// again has another id, so they come back as new users. The page says so before.
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let (id, old) = one(&me, &id).await?;
    let result = me.client.call(Method::DELETE, &format!("loginProviders/{id}"), None).await.map_err(lost("This identity provider"));
    note(&app, &who, "Identity provider deleted", &named(&old), &result);
    app.external.providers_changed().await;
    app.conn.invalidate();
    result?;
    done()
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct NewClaim {
    name: String,
    display_name: String,
    case_sensitive: bool,
}

/// `POST /api/loginproviders/{id}/claims`: a claim the roles can go by.
pub async fn add_claim(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<NewClaim>) -> R {
    let claim = needed(&asked.name, "The name of the claim", NAME_AT_MOST)?;
    let shown = match asked.display_name.trim() {
        "" => claim.clone(),
        text => name_of(Some(text), "The display name", NAME_AT_MOST)?,
    };
    let (id, provider) = one(&me, &id).await?;
    let body = json!({ "name": claim, "displayName": shown, "caseSensitive": asked.case_sensitive });
    let made = me.client.change_once(Method::POST, &format!("loginProviders/{id}/registeredClaims"), body).await.map_err(lost("This identity provider"));
    note(&app, &who, "Claim registered", &format!("{}: {claim}{}{}", named(&provider), if shown == claim { String::new() } else { format!(" ({shown})") }, if asked.case_sensitive { "; case-sensitive" } else { "" }), &made);
    made?;
    done()
}

/// `DELETE /api/loginproviders/{id}/claims/{claim}`
pub async fn remove_claim(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((id, claim)): Path<(String, String)>) -> R {
    if claim.is_empty() || claim.len() > 64 || !claim.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(not_found("This claim"));
    }
    let (id, provider) = one(&me, &id).await?;
    let name = claims_of(&me, &id).await?.iter().find(|c| c["id"] == claim.as_str()).map(named).ok_or_else(|| not_found("This claim"))?;
    let result = me.client.call(Method::DELETE, &format!("loginProviders/{id}/registeredClaims/{claim}"), None).await.map_err(lost("This claim"));
    note(&app, &who, "Registered claim removed", &format!("{}: {name}", named(&provider)), &result);
    app.conn.invalidate();
    result?;
    done()
}

// ---------- the claims of a role: who has one of them is in the role

/// `GET /api/roleeditor/roles/{id}/claims`: the claims of a role, and what can be added.
pub async fn role_claims(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = role_id(&id)?;
    let claims = me.client.call(Method::GET, &format!("roles/{id}/claims"), None).await.map_err(gone("The role"))?;
    let providers = read(&me).await?;
    let mut offered = vec![];
    for p in &providers {
        offered.push(json!({ "id": p["id"], "name": p["name"], "claims": claims_of(&me, &guid(p["id"].as_str().unwrap_or(""), "This identity provider")?).await? }));
    }
    let mut items: Vec<Value> = claims["array"].as_array().into_iter().flatten().map(|c| json!({ "provider": c["claimProvider"], "name": c["claimName"], "value": c["claimValue"] })).collect();
    items.sort_by(|a, b| {
        let key = |c: &Value| format!("{} {}", c["name"].as_str().unwrap_or(""), c["value"].as_str().unwrap_or(""));
        crate::report::natural(&key(a), &key(b))
    });
    Ok(Json(json!({ "items": items, "providers": offered })))
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct RoleClaim {
    provider: String,
    name: String,
    value: String,
}

async fn role_claim(app: &App, me: &Me, who: &str, id: &str, asked: RoleClaim, adds: bool) -> R {
    let id = role_id(id)?;
    let provider = guid(&asked.provider, "This identity provider")?;
    let name = needed(&asked.name, "The name of the claim", NAME_AT_MOST)?;
    let value = asked.value.trim();
    if value.is_empty() || value.chars().count() > NAME_AT_MOST || value.chars().any(char::is_control) {
        return Err(bad(format!("The value of the claim is needed, with at most {NAME_AT_MOST} characters.")));
    }
    let role = me.client.role(&id).await.map_err(gone("The role"))?;
    let (task, action, arrow) = if adds { ("AddRoleClaim", "Claim added to role", "→") } else { ("RemoveRoleClaim", "Claim removed from role", "←") };
    let result = me.client.change_once(Method::POST, &format!("roles/{id}/claims?task={task}"), json!({ "claimProvider": provider, "claimName": name, "claimValue": value })).await.map_err(gone("The role"));
    let result = result.and_then(|said| match said["result"]["state"].as_str() {
        Some(state) if !state.eq_ignore_ascii_case("Success") => Err(refused(crate::milestone::MsError::new(said["result"]["errorText"].as_str().unwrap_or(state)))),
        _ => Ok(()),
    });
    note(app, who, action, &format!("{name} = {value} {arrow} '{}'", role.name), &result);
    app.conn.invalidate();
    result?;
    done()
}

/// `POST /api/roleeditor/roles/{id}/claims`
pub async fn add_role_claim(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<RoleClaim>) -> R {
    role_claim(&app, &me, &who, &id, asked, true).await
}

/// `POST /api/roleeditor/roles/{id}/claims/remove`
pub async fn remove_role_claim(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<RoleClaim>) -> R {
    role_claim(&app, &me, &who, &id, asked, false).await
}
