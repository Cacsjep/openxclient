//! The AI assistants: the entries under System (an address that speaks the OpenAI chat API, a model, a key), each
//! switched on by itself and saying who may use it, and what the assistant may do. Administrators only
//! (`/api/settings/`). As with the tile servers, a key is kept sealed and never read back, and an address is checked when it is saved and again before each call. What a
//! question needs leaves the site when the address is not this computer: such an entry is saved only with the
//! administrator's word for it, and who gave it and when stays with the entry.

use std::collections::HashMap;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::tileservers::{loopback, own_address, Own};
use super::{bad, conflict, done, fail, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{cut, Assistant, AssistantUse, UsedBy, UserGroup, UserRef};
use crate::store::KeyChange;

const ENTRIES_AT_MOST: usize = 20;
const ADDRESS_AT_MOST: usize = 2000;
pub(crate) const MODEL_AT_MOST: usize = 200;
/// Keys of model providers are longer than those of map servers.
const KEY_AT_MOST: usize = 1000;
const GROUPS_AT_MOST: usize = 200;
const USERS_AT_MOST: usize = 500;
/// Writes by one user in a minute; tests and lists of models are each counted apart.
const CHANGES_A_MINUTE: u32 = 30;
const WHAT: &str = "This assistant";

/// What the chat loop needs of the entry asked (and the test of the one being tried).
pub struct Entry {
    pub id: String,
    pub name: String,
    /// The base, without a slash at the end: the loop adds "/chat/completions".
    pub address: String,
    pub model: String,
    /// Opened for the call; None when there is none.
    pub key: Option<Zeroizing<String>>,
    /// The certificate is not checked.
    pub untrusted: bool,
    /// The address is not this computer.
    pub outside: bool,
}

// ---------- addresses

/// The address of an entry as it is kept and parsed, when it may be called: the rules of a tile server's (http or
/// https, no login in it, never a link-local address, and never this service when `own` says where it is), and no query
/// or fragment, because a path is added to it and a key has its own field.
fn address_of(raw: &str, own: Option<&Own>) -> Result<(String, reqwest::Url), String> {
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() {
        return Err("An assistant needs its address.".into());
    }
    if raw.chars().count() > ADDRESS_AT_MOST || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!("An address has at most {ADDRESS_AT_MOST} characters, without spaces."));
    }
    let lower = raw.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("Only addresses that begin with https:// or http:// are used.".into());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "This is not an address of a server.".to_string())?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err("The address is the base of the API, without ? or #. A key goes into the key field.".into());
    }
    super::tileservers::may_be_called(&url, own).map_err(|said| said.replace("A tile server", "An assistant").replace("a tile server", "an assistant"))?;
    Ok((raw.to_string(), url))
}

/// Whether a stored address may be called: asked again before every call.
pub(crate) fn may_be_called(address: &str) -> Result<(), String> {
    address_of(address, None).map(|_| ())
}

fn outside(url: &reqwest::Url) -> bool {
    !loopback(&url.host_str().unwrap_or("").trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase())
}

/// Whether a stored address is another computer; one that cannot be read counts as one.
pub(crate) fn is_outside(address: &str) -> bool {
    reqwest::Url::parse(address).map_or(true, |u| outside(&u))
}

/// The host of an address with a port that was written, for Activity: never the whole address.
fn host_of(address: &str) -> String {
    reqwest::Url::parse(address).ok().and_then(|u| u.host_str().map(|h| u.port().map_or_else(|| h.to_string(), |p| format!("{h}:{p}")))).unwrap_or_default()
}

/// Whether two addresses lead to the same server, so that the key of one may go to the other.
fn same_server(a: &str, b: &str) -> bool {
    let origin = |raw: &str| reqwest::Url::parse(raw).ok().map(|u| u.origin().ascii_serialization());
    origin(a).is_some_and(|a| Some(a) == origin(b))
}

// ---------- who may use it

/// Whether this person may use the entry: it is on, and names them, the administrators they are one of, or a user group
/// they are a member of (by SID, as `reasons` decides it).
fn allowed(a: &Assistant, groups: &[UserGroup], sid: &str, admin: bool) -> bool {
    a.on && ((admin && a.used_by.admins)
        || a.used_by.users.iter().any(|u| u.eq_ignore_ascii_case(sid))
        || groups.iter().any(|g| a.used_by.groups.contains(&g.id) && g.members.iter().any(|m| m.sid.eq_ignore_ascii_case(sid))))
}

/// The entries this person may use, in the order of the settings; none while answering is switched off.
pub(crate) fn entries_for(app: &App, me: &Me) -> Vec<Assistant> {
    if !app.store.assistant_use().answers {
        return vec![];
    }
    let groups = app.store.groups();
    app.store.assistants().into_iter().filter(|a| allowed(a, &groups, me.sid(), me.admin)).collect()
}

pub(crate) fn may_use(app: &App, me: &Me) -> bool {
    !me.viewing_only() && !entries_for(app, me).is_empty()
}

/// An entry ready to be called, its key opened.
pub(crate) fn opened(app: &App, a: Assistant) -> Entry {
    let key = app.store.assistant_key(a.id).map(Zeroizing::new);
    let outside = is_outside(&a.address);
    Entry { id: a.id.to_string(), name: a.name, address: a.address, model: a.model, key, untrusted: a.untrusted, outside }
}

// ---------- entries

/// What a page sends of an entry; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Asked {
    name: Option<String>,
    address: Option<String>,
    model: Option<String>,
    /// A key to set; absent or empty keeps the one there is.
    api_key: Option<String>,
    clear_key: bool,
    untrusted: Option<bool>,
    /// The person ticked that names and settings are sent to the host of the address.
    sends: Option<bool>,
    on: Option<bool>,
    /// The whole of it: who is left out may not use the entry any more.
    used_by: Option<UsedBy>,
    modified: Option<DateTime<Utc>>,
}

fn model_of(raw: &str) -> Result<String, ApiError> {
    let model = raw.trim();
    if model.is_empty() || model.chars().count() > MODEL_AT_MOST || model.chars().any(char::is_control) {
        return Err(bad(format!("An assistant needs the name of a model, of up to {MODEL_AT_MOST} characters.")));
    }
    Ok(model.to_string())
}

fn key_of(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    match raw.filter(|k| !k.is_empty()) {
        Some(k) if k.len() > KEY_AT_MOST || !k.bytes().all(|b| (0x21..=0x7e).contains(&b)) => Err(bad(format!("A key has at most {KEY_AT_MOST} characters, without spaces."))),
        k => Ok(k.map(str::to_string)),
    }
}

/// The chosen, each once and no more than there may be.
fn tidy(mut used: UsedBy) -> Result<UsedBy, ApiError> {
    used.groups.sort();
    used.groups.dedup();
    used.users = used.users.iter().map(|u| u.trim().to_uppercase()).collect();
    used.users.sort();
    used.users.dedup();
    if used.groups.len() > GROUPS_AT_MOST || used.users.len() > USERS_AT_MOST {
        return Err(bad(format!("An assistant is for at most {GROUPS_AT_MOST} user groups and {USERS_AT_MOST} users.")));
    }
    if !used.users.iter().all(|u| crate::wall::sid_like(u)) {
        return Err(bad("A chosen user is not valid."));
    }
    Ok(used)
}

/// What a new entry is where the request says nothing: switched on, and for nobody.
fn new_entry() -> Assistant {
    Assistant { on: true, ..Default::default() }
}

/// What was asked, checked, over what was there before: the entry, and what happens to its key.
fn shaped(asked: Asked, before: &Assistant, own: Option<&Own>, who: &str) -> Result<(Assistant, KeyChange), ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "An assistant", NAME_AT_MOST)?;
    let (address, url) = address_of(asked.address.as_deref().unwrap_or(&before.address), own).map_err(bad)?;
    let model = model_of(asked.model.as_deref().unwrap_or(&before.model))?;
    let key = match key_of(asked.api_key.as_deref())? {
        _ if asked.clear_key => KeyChange::Clear,
        Some(k) => KeyChange::Set(k),
        None => KeyChange::Keep,
    };
    // A kept key is not read back by anybody, so it must not be sent to another server by changing the address.
    if before.key_set && matches!(key, KeyChange::Keep) && !same_server(&before.address, &address) {
        return Err(bad("The address leads to another server. Type the key again, or remove it."));
    }
    let key_set = match key {
        KeyChange::Set(_) => true,
        KeyChange::Clear => false,
        KeyChange::Keep => before.key_set,
    };
    let (sent_by, sent_at) = if !outside(&url) {
        (String::new(), None)
    // A request that leaves the address as it is (the switch of the row) stands on the word given for it.
    } else if asked.sends != Some(true) && !(asked.address.is_none() && before.sent_at.is_some()) {
        return Err(bad(format!("Tick that names and settings are sent to {}.", host_of(&address))));
    } else if before.sent_at.is_some() && same_server(&before.address, &address) {
        (before.sent_by.clone(), before.sent_at)
    } else {
        (who.to_string(), Some(Utc::now()))
    };
    let untrusted = asked.untrusted.unwrap_or(before.untrusted);
    let on = asked.on.unwrap_or(before.on);
    let used_by = match asked.used_by {
        Some(used) => tidy(used)?,
        None => before.used_by.clone(),
    };
    Ok((Assistant { id: before.id, name, address, model, untrusted, key_set, sent_by, sent_at, modified: before.modified, on, used_by }, key))
}

/// What is newly chosen must be there: a user group here, a user in Milestone; one chosen before and gone since stays
/// until it is taken out. Answers the names of users by SID, for Activity.
async fn checked(app: &App, me: &Me, before: &UsedBy, after: &UsedBy) -> Result<HashMap<String, String>, ApiError> {
    if before == after {
        return Ok(HashMap::new());
    }
    let groups = app.store.groups();
    if after.groups.iter().any(|id| !before.groups.contains(id) && !groups.iter().any(|g| g.id == *id)) {
        return Err(not_found("A chosen user group"));
    }
    if before.users.is_empty() && after.users.is_empty() {
        return Ok(HashMap::new());
    }
    let added: Vec<&String> = after.users.iter().filter(|u| !before.users.contains(u)).collect();
    let known = match me.users(app).await {
        Ok(known) => known,
        // Only names for Activity were wanted: the SIDs stand for them.
        Err(_) if added.is_empty() => vec![],
        Err(e) => return Err(e.into()),
    };
    let names = names_by_sid(&known);
    if added.iter().any(|u| !names.contains_key(*u)) {
        return Err(not_found("A chosen user"));
    }
    Ok(names)
}

fn names_by_sid(users: &[UserRef]) -> HashMap<String, String> {
    users.iter().map(|u| (u.sid.to_uppercase(), if u.display_name.is_empty() { u.account.clone() } else { u.display_name.clone() })).collect()
}

/// Who an entry is for, in words and by name.
fn used_words(used: &UsedBy, groups: &[UserGroup], names: &HashMap<String, String>) -> String {
    let quoted = |v: &str| format!("“{}”", cut(v, 100));
    let mut parts = vec![];
    if used.admins {
        parts.push("Administrators".to_string());
    }
    let of_groups: Vec<String> = groups.iter().filter(|g| used.groups.contains(&g.id)).map(|g| quoted(&g.name)).collect();
    if !of_groups.is_empty() {
        parts.push(format!("groups {}", of_groups.join(", ")));
    }
    let of_users: Vec<String> = used.users.iter().map(|sid| quoted(names.get(sid).unwrap_or(sid))).collect();
    if !of_users.is_empty() {
        parts.push(format!("users {}", of_users.join(", ")));
    }
    if parts.is_empty() { "nobody".to_string() } else { parts.join(", ") }
}

fn on_off(v: bool) -> &'static str {
    if v { "on" } else { "off" }
}

fn words(a: &Assistant, groups: &[UserGroup], names: &HashMap<String, String>) -> String {
    let used = if a.used_by == UsedBy::default() { String::new() } else { format!(", used by: {}", used_words(&a.used_by, groups, names)) };
    format!("{}, {}{}{}{}{used}", host_of(&a.address), json!(cut(&a.model, 100)), if a.key_set { ", apiKey: (changed)" } else { "" }, if a.untrusted { ", untrusted certificate allowed" } else { "" }, if a.on { ", on" } else { "" })
}

fn changes(before: &Assistant, after: &Assistant, key: &KeyChange, groups: &[UserGroup], names: &HashMap<String, String>) -> Vec<String> {
    let quoted = |v: &str| json!(cut(v, 200)).to_string();
    let mut parts = vec![];
    if before.on != after.on {
        parts.push(format!("{} -> {}", on_off(before.on), on_off(after.on)));
    }
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", quoted(&before.name), quoted(&after.name)));
    }
    if before.address != after.address {
        let (old, new) = (host_of(&before.address), host_of(&after.address));
        parts.push(if old == new { "address changed".to_string() } else { format!("address: {} -> {}", quoted(&old), quoted(&new)) });
    }
    if before.model != after.model {
        parts.push(format!("model: {} -> {}", quoted(&before.model), quoted(&after.model)));
    }
    if before.untrusted != after.untrusted {
        parts.push(format!("untrusted certificate: {}", if after.untrusted { "allowed" } else { "not allowed" }));
    }
    match key {
        KeyChange::Set(_) => parts.push("apiKey: (changed)".into()),
        KeyChange::Clear if before.key_set => parts.push("apiKey: (removed)".into()),
        _ => {}
    }
    // Last: a long list of names is cut at its end, not what else changed.
    if before.used_by != after.used_by {
        parts.push(format!("used by: {} -> {}", used_words(&before.used_by, groups, names), used_words(&after.used_by, groups, names)));
    }
    parts
}

/// Writes the entry, unless it is one too many, its name is taken, or it changed since it was `seen`.
fn write(app: &App, a: &mut Assistant, key: KeyChange, new: bool, seen: DateTime<Utc>) -> Result<(), ApiError> {
    let _editing = app.store.editing();
    let all = app.store.assistants();
    if new && all.len() >= ENTRIES_AT_MOST {
        return Err(conflict(format!("There are {ENTRIES_AT_MOST} assistants already, the most there may be.")));
    }
    if !new {
        match all.iter().find(|x| x.id == a.id) {
            None => return Err(not_found(WHAT)),
            Some(now) if now.modified != seen => return Err(conflict(format!("{WHAT} was changed by somebody else meanwhile. {OPEN_AGAIN}"))),
            _ => {}
        }
    }
    if all.iter().any(|x| x.id != a.id && x.name.eq_ignore_ascii_case(&a.name)) {
        return Err(conflict(format!("An assistant named “{}” exists already.", a.name)));
    }
    kept(app.store.try_save_assistant(a, key))
}

fn view(a: &Assistant, groups: &[UserGroup]) -> Value {
    // A user group that was deleted is chosen no longer.
    let chosen: Vec<&Uuid> = a.used_by.groups.iter().filter(|id| groups.iter().any(|g| g.id == **id)).collect();
    let used = json!({ "admins": a.used_by.admins, "groups": chosen, "users": a.used_by.users });
    json!({ "id": a.id, "name": a.name, "address": a.address, "model": a.model, "keySet": a.key_set, "untrusted": a.untrusted, "on": a.on, "usedBy": used, "modified": a.modified })
}

/// `GET /api/settings/assistant`. A key is never in it, only whether there is one.
pub async fn get(State(app): State<App>) -> R {
    let used = app.store.assistant_use();
    let groups = app.store.groups();
    let entries: Vec<Value> = app.store.assistants().iter().map(|a| view(a, &groups)).collect();
    Ok(Json(json!({ "entries": entries, "answers": used.answers, "changes": used.changes, "includeDisabled": used.include_disabled })))
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AskedUse {
    answers: Option<bool>,
    changes: Option<bool>,
    include_disabled: Option<bool>,
}

/// What differs, as `old -> new`, for Activity.
fn use_changes(before: &AssistantUse, after: &AssistantUse) -> Vec<String> {
    let mut parts = vec![];
    for (name, old, new) in [("answer and open things", before.answers, after.answers), ("propose changes", before.changes, after.changes), ("include disabled devices", before.include_disabled, after.include_disabled)] {
        if old != new {
            parts.push(format!("{name}: {} -> {}", on_off(old), on_off(new)));
        }
    }
    parts
}

fn set_use(app: &App, who: &str, asked: AskedUse) -> Result<(), ApiError> {
    let _editing = app.store.editing();
    let before = app.store.assistant_use();
    let after = AssistantUse { answers: asked.answers.unwrap_or(before.answers), changes: asked.changes.unwrap_or(before.changes), include_disabled: asked.include_disabled.unwrap_or(before.include_disabled) };
    if after == before {
        return Ok(());
    }
    let written = kept(app.store.try_set_assistant_use(&after));
    note(app, who, "Assistant settings changed", &use_changes(&before, &after).join("; "), &written);
    written
}

/// `PUT /api/settings/assistant`: what the assistant may do.
pub async fn put_use(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<AskedUse>) -> R {
    not_too_often(&me.user, "assistant changes", CHANGES_A_MINUTE)?;
    // `set_use` writes the one entry, also of a failure.
    set_use(&app, &who, asked)?;
    done()
}

/// `POST /api/settings/assistant/entries`: a new entry. Its server need not answer: a model of one's own may be off.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "assistant changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "An assistant", NAME_AT_MOST)?;
    let own = own_address(&app, &uri, &headers);
    let refused = |e: &ApiError| note_refused(&app, &who, "Assistant added", &named, e);
    let (mut a, key) = shaped(asked, &new_entry(), Some(&own), &who).inspect_err(refused)?;
    let names = checked(&app, &me, &UsedBy::default(), &a.used_by).await.inspect_err(refused)?;
    let seen = a.modified;
    let written = write(&app, &mut a, key, true, seen);
    let groups = app.store.groups();
    note(&app, &who, "Assistant added", &cut(&format!("{}: {}", a.name, words(&a, &groups, &names)), 600), &written);
    written?;
    Ok(Json(view(&a, &groups)))
}

/// `PUT /api/settings/assistant/entries/{id}`.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "assistant changes", CHANGES_A_MINUTE)?;
    let before = app.store.assistant(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| {
        note_refused(&app, &who, "Assistant changed", &before.name, &e);
        e
    };
    super::unchanged_since(Some(super::must_name_modified(asked.modified).map_err(refused)?), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let own = own_address(&app, &uri, &headers);
    let (mut a, key) = shaped(asked, &before, Some(&own), &who).map_err(refused)?;
    let names = checked(&app, &me, &before.used_by, &a.used_by).await.map_err(refused)?;
    let groups = app.store.groups();
    let parts = changes(&before, &a, &key, &groups, &names);
    if parts.is_empty() {
        return Ok(Json(view(&before, &groups)));
    }
    let written = write(&app, &mut a, key, false, before.modified);
    note(&app, &who, "Assistant changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(view(&a, &groups)))
}

/// `DELETE /api/settings/assistant/entries/{id}`. Its key goes with it.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "assistant changes", CHANGES_A_MINUTE)?;
    let a = app.store.assistant(id).ok_or_else(|| not_found(WHAT))?;
    let written = {
        let _editing = app.store.editing();
        kept(app.store.try_delete_assistant(id))
    };
    note(&app, &who, "Assistant removed", &format!("{}: {}", a.name, host_of(&a.address)), &written);
    written?;
    done()
}

/// What the form holds, tried before or without saving it.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Tried {
    address: String,
    model: String,
    api_key: Option<String>,
    /// A stored entry, whose key is used when none is typed.
    id: Option<Uuid>,
    untrusted: bool,
}

/// The entry to try of what the form holds: the address checked, and the typed key or else the stored one of entry `id`,
/// which does not go to another server. The model is not looked at here.
fn tried(app: &App, asked: &Tried, uri: &Uri, headers: &HeaderMap) -> Result<Entry, ApiError> {
    let own = own_address(app, uri, headers);
    let (address, url) = address_of(&asked.address, Some(&own)).map_err(bad)?;
    let key = match (key_of(asked.api_key.as_deref())?, asked.id) {
        (Some(k), _) => Some(k),
        (None, Some(id)) => {
            let stored = app.store.assistant(id).ok_or_else(|| not_found(WHAT))?;
            if stored.key_set && !same_server(&stored.address, &address) {
                return Err(bad("The address leads to another server. Type the key for it."));
            }
            app.store.assistant_key(id)
        }
        (None, None) => None,
    };
    Ok(Entry { id: asked.id.map(|id| id.to_string()).unwrap_or_default(), name: "Test".into(), address, model: String::new(), key: key.map(Zeroizing::new), untrusted: asked.untrusted, outside: outside(&url) })
}

/// `POST /api/settings/assistant/test`: one small question to the server; it is sent no name of anything. Nothing is kept.
pub async fn test(State(app): State<App>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Tried>) -> R {
    not_too_often(&me.user, "assistant tests", CHANGES_A_MINUTE)?;
    let model = model_of(&asked.model)?;
    let entry = Entry { model, ..tried(&app, &asked, &uri, &headers)? };
    let probe = crate::assistant::model::probe(&entry).await.map_err(|said| fail(StatusCode::BAD_GATEWAY, said))?;
    Ok(Json(json!({ "ms": probe.ms, "tools": probe.tools })))
}

/// `POST /api/settings/assistant/models`: the names of the models the server lists. A read: nothing is kept.
pub async fn models(State(app): State<App>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Tried>) -> R {
    not_too_often(&me.user, "assistant model lists", CHANGES_A_MINUTE)?;
    let entry = tried(&app, &asked, &uri, &headers)?;
    let models = crate::assistant::model::models(&entry).await.map_err(|said| fail(StatusCode::BAD_GATEWAY, said))?;
    Ok(Json(json!({ "models": models })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(v: Value) -> Asked {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn an_address_is_the_base_of_an_api_and_never_a_link_local_one() {
        for good in ["https://api.example/v1/", "http://127.0.0.1:8080/v1", "http://localhost:11434/v1", "https://192.0.2.10:8443/openai/v1"] {
            assert!(may_be_called(good).is_ok(), "{good}");
        }
        for bad in ["", "api.example/v1", "ftp://api.example/v1", "https://user:pw@api.example/v1", "https://api.example/v1?key=abc", "https://api.example/v1#x", "https://api.example/a b", "http://169.254.169.254/v1", "http://[fe80::1]/v1"] {
            assert!(may_be_called(bad).is_err(), "{bad}");
        }
        assert_eq!(address_of(" https://api.example/v1// ", None).unwrap().0, "https://api.example/v1");
        assert_eq!(host_of("https://api.example:8443/v1"), "api.example:8443");
        assert!(may_be_called("http://169.254.169.254/v1").is_err_and(|e| !e.contains("tile")));
    }

    #[tokio::test]
    async fn a_failed_change_of_what_the_assistant_may_do_is_in_activity_once() {
        let (app, _) = crate::api::tests::served("assistant-use-once", None, true).await;
        let me = crate::api::tests::sign_in(&app, "use-once", "use-once", true, "http://127.0.0.1:9");
        app.store.refuse_settings();
        let asked = AskedUse { include_disabled: Some(!app.store.assistant_use().include_disabled), ..Default::default() };
        assert!(put_use(State(app.clone()), Extension(Who("use-once".into())), Extension(me), Json(asked)).await.is_err());
        assert_eq!(app.store.audit_page("Assistant settings changed", 0, 10).0.len(), 1);
    }

    #[test]
    fn what_leaves_the_computer_is_saved_only_with_the_word_of_who_saves_it() {
        let new = |v: Value| shaped(ask(v), &Assistant::default(), None, "anna");
        let outside = json!({ "name": "Far", "address": "https://api.example/v1", "model": "m" });
        assert!(new(outside.clone()).is_err());
        let mut said = outside;
        said["sends"] = json!(true);
        let (a, _) = new(said).unwrap();
        assert_eq!(a.sent_by, "anna");
        assert!(a.sent_at.is_some());
        let (a, _) = new(json!({ "name": "Near", "address": "http://127.0.0.1:8080/v1", "model": "m" })).unwrap();
        assert!(a.sent_at.is_none());
    }

    #[test]
    fn a_kept_key_does_not_follow_the_address_to_another_server() {
        let before = Assistant { name: "A".into(), address: "http://127.0.0.1:8080/v1".into(), model: "m".into(), key_set: true, ..Default::default() };
        let change = |v: Value| shaped(ask(v), &before, None, "anna");
        assert!(change(json!({ "address": "http://127.0.0.1:8080/v2" })).is_ok());
        assert!(change(json!({ "address": "http://127.0.0.1:9090/v1" })).is_err());
        assert!(change(json!({ "address": "http://127.0.0.1:9090/v1", "apiKey": "New-Key-1" })).is_ok());
        assert!(!change(json!({ "address": "http://127.0.0.1:9090/v1", "clearKey": true })).unwrap().0.key_set);
        assert!(change(json!({ "apiKey": "has space" })).is_err());
    }

    fn entry(used_by: UsedBy) -> Assistant {
        Assistant { name: "A".into(), address: "http://127.0.0.1:8080/v1".into(), model: "m".into(), on: true, used_by, ..Default::default() }
    }

    fn day() -> UserGroup {
        UserGroup { id: Uuid::new_v4(), name: "Day".into(), description: String::new(), members: vec![UserRef { sid: "S-1-5-21-7".into(), ..Default::default() }], modified: Utc::now(), ..Default::default() }
    }

    #[test]
    fn only_who_an_entry_names_may_use_it() {
        let groups = [day()];
        let nobody = entry(UsedBy::default());
        assert!(!allowed(&nobody, &groups, "S-1-5-21-7", true));
        let admins = entry(UsedBy { admins: true, ..Default::default() });
        assert!(allowed(&admins, &groups, "S-1-5-21-9", true));
        assert!(!allowed(&admins, &groups, "S-1-5-21-9", false));
        let group = entry(UsedBy { groups: vec![groups[0].id], ..Default::default() });
        assert!(allowed(&group, &groups, "s-1-5-21-7", false));
        assert!(!allowed(&group, &groups, "S-1-5-21-9", true));
        let one = entry(UsedBy { users: vec!["S-1-5-21-9".into()], ..Default::default() });
        assert!(allowed(&one, &groups, "s-1-5-21-9", false));
        assert!(!allowed(&one, &groups, "S-1-5-21-7", true));
        let off = Assistant { on: false, ..entry(UsedBy { admins: true, users: vec!["S-1-5-21-9".into()], groups: vec![groups[0].id] }) };
        assert!(!allowed(&off, &groups, "S-1-5-21-9", true) && !allowed(&off, &groups, "S-1-5-21-7", false));
    }

    #[test]
    fn the_chosen_are_kept_once_and_no_more_than_there_may_be() {
        let change = |v: Value| shaped(ask(v), &entry(UsedBy::default()), None, "anna").map(|(a, _)| a.used_by);
        let id = Uuid::new_v4();
        let used = change(json!({ "usedBy": { "groups": [id, id], "users": ["s-1-5-7", " S-1-5-7 "] } })).unwrap();
        assert_eq!((used.admins, used.groups, used.users), (false, vec![id], vec!["S-1-5-7".to_string()]));
        let groups: Vec<Uuid> = (0..=GROUPS_AT_MOST).map(|_| Uuid::new_v4()).collect();
        let users: Vec<String> = (0..=USERS_AT_MOST).map(|n| format!("S-1-{n}")).collect();
        assert!(change(json!({ "usedBy": { "groups": groups } })).is_err());
        assert!(change(json!({ "usedBy": { "users": users } })).is_err());
        assert!(change(json!({ "usedBy": { "users": ["<b>"] } })).is_err());
    }

    #[test]
    fn the_switch_of_an_outside_entry_needs_no_second_word_and_a_new_address_does() {
        let before = Assistant { address: "https://api.example/v1".into(), sent_by: "anna".into(), sent_at: Some(Utc::now()), ..entry(UsedBy::default()) };
        let change = |v: Value| shaped(ask(v), &before, None, "bert");
        assert_eq!(change(json!({ "on": false })).unwrap().0.sent_by, "anna");
        assert!(change(json!({ "address": "https://other.example/v1" })).is_err());
    }

    #[tokio::test]
    async fn whether_disabled_devices_are_included_is_stored_and_said_in_activity() {
        let (app, _) = crate::api::tests::served("assistant-disabled", None, true).await;
        set_use(&app, "anna", serde_json::from_value(json!({ "includeDisabled": true })).unwrap()).unwrap();
        let used = app.store.assistant_use();
        assert!(used.include_disabled && used.answers);
        let shown = get(State(app.clone())).await.unwrap().0;
        assert_eq!(shown["includeDisabled"], true);
        set_use(&app, "anna", serde_json::from_value(json!({ "answers": false })).unwrap()).unwrap();
        assert!(app.store.assistant_use().include_disabled, "what is not said stays");
    }

    #[test]
    fn activity_names_who_an_entry_is_for() {
        let groups = [day()];
        let before = Assistant { on: false, ..entry(UsedBy::default()) };
        let after = entry(UsedBy { admins: true, groups: vec![groups[0].id], users: vec!["S-1-5-9".into()] });
        let names = HashMap::from([("S-1-5-9".to_string(), "bert".to_string())]);
        assert_eq!(changes(&before, &after, &KeyChange::Keep, &groups, &names), ["off -> on", "used by: nobody -> Administrators, groups “Day”, users “bert”"]);
        let asked = AssistantUse { answers: false, changes: false, include_disabled: true };
        assert_eq!(use_changes(&AssistantUse::default(), &asked), ["answer and open things: on -> off", "include disabled devices: off -> on"]);
    }

    #[test]
    fn a_new_entry_is_on_and_answering_is_on_while_nothing_was_stored() {
        let new = |v: Value| shaped(ask(v), &new_entry(), None, "anna").unwrap().0;
        let asked = json!({ "name": "Near", "address": "http://127.0.0.1:8080/v1", "model": "m" });
        let a = new(asked.clone());
        assert!(a.on && a.used_by == UsedBy::default());
        let mut off = asked;
        off["on"] = json!(false);
        assert!(!new(off).on);
        assert!(AssistantUse::default().answers && !AssistantUse::default().changes && !AssistantUse::default().include_disabled);
        assert!(!serde_json::from_value::<AssistantUse>(json!({ "answers": false })).unwrap().answers);
    }
}
