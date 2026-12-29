//! Device groups, adding a hardware to a recording server and removing one. Measured on 2026 R2:
//! a scan, an add and a removal are tasks that are followed until they end, and every finished
//! task is cleaned up, because Milestone keeps the password of the device readable in its record.
//! Everything here goes to Milestone with the login of who is signed in; only the cleaning up of
//! task records is done with the login of the service.

use std::net::IpAddr;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::Method;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

use super::{bad, change_item, change_part, conflict, done, fail, gone, name_of, not_found, not_too_often, note, note_refused, refused, ApiError, App, Kind, Me, Who, R, CAMERA_AS_DEVICE, INPUT, METADATA, MICROPHONE, OUTPUT, SPEAKER};
use crate::milestone::{secret_values, without_secrets, Milestone, MsError};
use crate::{onvifcheck, rtspcheck};
use crate::store::{OpenTask, Store};
use axum::http::StatusCode;

/// The kinds of devices as the service calls them, with the resource of their groups and of the
/// devices themselves.
const KINDS: &[(&str, &str, &str, &str)] = &[
    ("cameras", "cameraGroups", "cameras", "camera"),
    ("microphones", "microphoneGroups", "microphones", "microphone"),
    ("speakers", "speakerGroups", "speakers", "speaker"),
    ("metadata", "metadataGroups", "metadata", "metadata device"),
    ("inputs", "inputEventGroups", "inputEvents", "input"),
    ("outputs", "outputGroups", "outputs", "output"),
];

fn kind(name: &str) -> Result<(&'static str, &'static str, &'static str), ApiError> {
    KINDS.iter().find(|k| k.0 == name).map(|k| (k.1, k.2, k.3)).ok_or_else(|| not_found("This kind of device"))
}

/// Whether a text has the shape of an id of Milestone: 8-4-4-4-12 hexadecimal digits.
pub(super) fn is_guid(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() })
}

/// An id of Milestone and nothing that could change the request: the one check for every id
/// that goes into an address at Milestone. What is no id cannot exist: 404 with `what`.
pub(super) fn guid(id: &str, what: &str) -> Result<String, ApiError> {
    if is_guid(id) { Ok(id.to_lowercase()) } else { Err(not_found(what)) }
}

/// The longest list a request may carry (devices for a group, drivers for a scan).
const LIST_AT_MOST: usize = 500;
/// A scan tries the drivers it is given one after the other: a hundred take minutes already.
const DRIVERS_AT_MOST: usize = 100;
/// Milestone's express scan takes three logins.
const LOGINS_AT_MOST: usize = 3;

/// A list in a request has an end, said before anything is asked of Milestone.
fn at_most(listed: usize, most: usize, what: &str) -> Result<(), ApiError> {
    if listed > most { Err(bad(format!("At most {most} {what} at once."))) } else { Ok(()) }
}
/// The longest name of a device group (measured on 2026 R2): shorter than `NAME_AT_MOST`.
const GROUP_NAME_AT_MOST: usize = 200;

// ---------- device groups

/// A group with its groups and its devices, as the tree shows it.
fn group_view(g: &Value, groups: &str, devices: &str) -> Value {
    let mut members: Vec<Value> = g[devices].as_array().map(|a| a.iter().map(|d| json!({ "id": d["id"], "name": d["name"], "enabled": d["enabled"] })).collect()).unwrap_or_default();
    members.sort_by_key(|d| d["name"].as_str().unwrap_or("").to_lowercase());
    let mut inner: Vec<Value> = g[groups].as_array().map(|a| a.iter().map(|c| group_view(c, groups, devices)).collect()).unwrap_or_default();
    inner.sort_by_key(|d| d["name"].as_str().unwrap_or("").to_lowercase());
    json!({ "id": g["id"], "name": g["name"], "description": g["description"], "builtIn": g["builtIn"].as_bool().unwrap_or(false), "groups": inner, "devices": members })
}

/// All groups of one kind of device with their members, in one request to Milestone. Of a member
/// only what the tree shows is asked for.
pub async fn groups(Extension(me): Extension<Me>, Path(k): Path<String>) -> R {
    let (groups, devices, _) = kind(&k)?;
    let node = me.client.call(Method::GET, &format!("{groups}?includeChildren={groups},{devices}(id,name,enabled)&disabled"), None).await?;
    let mut top: Vec<Value> = node["array"].as_array().map(|a| a.iter().map(|g| group_view(g, groups, devices)).collect()).unwrap_or_default();
    top.sort_by_key(|d| d["name"].as_str().unwrap_or("").to_lowercase());
    Ok(Json(json!({ "groups": top })))
}

#[derive(Deserialize)]
pub struct GroupAsked {
    name: Option<String>,
    description: Option<String>,
    parent: Option<String>,
}

pub async fn create_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(k): Path<String>, Json(req): Json<GroupAsked>) -> R {
    let (groups, _, word) = kind(&k)?;
    let name = name_of(req.name.as_deref(), "A group", GROUP_NAME_AT_MOST)?;
    let path = match req.parent.as_deref().filter(|p| !p.is_empty()) {
        Some(parent) => format!("{groups}/{}/{groups}", guid(parent, "The group above")?),
        None => groups.to_string(),
    };
    let result = me.client.call(Method::POST, &path, Some(json!({ "name": name, "description": req.description.unwrap_or_default() }))).await.map_err(lost("The group above"));
    note(&app, &who, "Device group created", &format!("{name} ({word} group)"), &result);
    let made = result?;
    app.conn.invalidate();
    let id = made["result"]["id"].as_str().or(made["result"]["path"]["id"].as_str()).unwrap_or("").to_string();
    Ok(Json(json!({ "ok": true, "id": id })))
}

pub async fn update_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((k, id)): Path<(String, String)>, Json(req): Json<GroupAsked>) -> R {
    let (groups, _, word) = kind(&k)?;
    let id = guid(&id, "This group")?;
    let mut changes = Map::new();
    if req.name.is_some() {
        changes.insert("name".into(), json!(name_of(req.name.as_deref(), "A group", GROUP_NAME_AT_MOST)?));
    }
    if let Some(d) = req.description {
        changes.insert("description".into(), json!(d));
    }
    if changes.is_empty() {
        return done();
    }
    let client = me.client.clone();
    let before = client.call(Method::GET, &format!("{groups}/{id}"), None).await.map_err(gone("This group"))?;
    let result = client.call(Method::PATCH, &format!("{groups}/{id}"), Some(Value::Object(changes.clone()))).await.map_err(lost("This group"));
    let what: Vec<String> = changes.iter().map(|(key, v)| format!("{key}: {} -> {}", super::shown(&before["data"][key]), super::shown(v))).collect();
    note(&app, &who, "Device group changed", &format!("{} ({word} group): {}", before["data"]["name"].as_str().unwrap_or(&id), what.join(", ")), &result);
    result?;
    app.conn.invalidate();
    done()
}

/// Removes a group. With `contents=1` also the groups in it; the devices themselves always stay.
pub async fn delete_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((k, id)): Path<(String, String)>, Query(q): Query<HashMap<String, String>>) -> R {
    let (groups, _, word) = kind(&k)?;
    let id = guid(&id, "This group")?;
    let client = me.client.clone();
    let before = client.call(Method::GET, &format!("{groups}/{id}"), None).await.map_err(gone("This group"))?;
    let name = before["data"]["name"].as_str().unwrap_or(&id).to_string();
    if before["data"]["builtIn"].as_bool() == Some(true) {
        return Err(bad("This group belongs to Milestone and cannot be removed."));
    }
    let all = q.get("contents").is_some_and(|v| v == "1");
    let result = client.call(Method::DELETE, &format!("{groups}/{id}{}", if all { "?removeMembers=true" } else { "" }), None).await;
    let result = result.map_err(|e| if !all && not_empty(&e) { fail(StatusCode::CONFLICT, "The group is not empty.") } else { lost("This group")(e) });
    note(&app, &who, "Device group removed", &format!("{name} ({word} group){}", if all { " with what was in it" } else { "" }), &result);
    result?;
    // Its devices lose what roles had on the group: who sees what is read anew.
    app.conn.invalidate();
    done()
}

/// Whether Milestone refused to remove a group because something is in it (VMO60187 on 2026 R2).
/// Every other refusal is said as it is.
fn not_empty(e: &MsError) -> bool {
    let said = e.message.to_lowercase();
    e.status == Some(400) && (said.contains("vmo60187") || said.contains("not empty"))
}

#[derive(Deserialize)]
pub struct Ids {
    ids: Vec<String>,
}

/// Puts devices into a group. One that is already in it counts as done.
pub async fn add_members(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((k, id)): Path<(String, String)>, Json(req): Json<Ids>) -> R {
    let (groups, devices, word) = kind(&k)?;
    let id = guid(&id, "This group")?;
    if req.ids.is_empty() {
        return Err(bad("Name at least one device."));
    }
    at_most(req.ids.len(), LIST_AT_MOST, "devices")?;
    let ids: Vec<String> = req.ids.iter().map(|d| guid(d, "This device")).collect::<Result<_, _>>()?;
    let client = me.client.clone();
    let group = client.call(Method::GET, &format!("{groups}/{id}"), None).await.map_err(gone("This group"))?;
    let name = group["data"]["name"].as_str().unwrap_or(&id).to_string();
    let mut added = 0;
    for device in &ids {
        // Tried again after a fault of Milestone: a device that got in the first time "already exists".
        match client.call_again(Method::POST, &format!("{groups}/{id}/{devices}"), Some(json!({ "itemSelection": { "type": devices, "id": device } }))).await {
            Ok(_) => added += 1,
            Err(e) if e.message.contains("already exists") => {}
            Err(e) => {
                app.conn.invalidate(); // the ones added before this one are in the group
                let e = lost("This device")(e);
                note_refused(&app, &who, "Device group members added", &format!("{name}: {added} of {}", crate::models::counted(ids.len(), word)), &e);
                return Err(e);
            }
        }
    }
    // A device in a group gets what roles may on the group: who sees what is read anew.
    app.conn.invalidate();
    app.store.audit(&who, "Device group members added", &format!("{name}: {}", crate::models::counted(added, word)), true);
    Ok(Json(json!({ "ok": true, "added": added })))
}

pub async fn remove_member(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((k, id, device)): Path<(String, String, String)>) -> R {
    let (groups, devices, word) = kind(&k)?;
    let (id, device) = (guid(&id, "This group")?, guid(&device, "This device")?);
    let client = me.client.clone();
    let group = client.call(Method::GET, &format!("{groups}/{id}"), None).await.map_err(gone("This group"))?;
    let result = client.call_again(Method::DELETE, &format!("{groups}/{id}/{devices}/{device}"), None).await.map_err(lost("This device"));
    note(&app, &who, "Device group member removed", &format!("{}: one {word}", group["data"]["name"].as_str().unwrap_or(&id)), &result);
    result?;
    app.conn.invalidate();
    done()
}

#[derive(Deserialize)]
pub struct ClearAsked {
    role: String,
    /// Also the devices in the groups below, and what is set for the role on those groups.
    #[serde(default)]
    below: bool,
    /// The numbers Milestone gave in its preview. Without them this is the preview: nothing is changed.
    devices: Option<u64>,
    groups: Option<u64>,
}

/// Takes away what one role was given directly on the devices of a group (and, with `below`, of
/// the groups under it, with what is set for the role on those groups). Asked twice: first
/// without numbers, which changes nothing and says how many devices and groups Milestone would
/// clear; then with these numbers, which clears. Milestone refuses numbers that are no longer
/// right (409 here, with the numbers as they are now). Who may do this Milestone decides.
pub async fn clear_permissions(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((k, id)): Path<(String, String)>, Json(req): Json<ClearAsked>) -> R {
    let (groups, _, word) = kind(&k)?;
    let id = guid(&id, "This group")?;
    let role = guid(&req.role, "This role")?;
    let task = if req.below { "ClearHierarchyMembersPermissions" } else { "ClearDeviceMemberPermissions" };
    let client = me.client.clone();
    // Every kind had the tasks when measured; a system that does not offer one says so here.
    let group = client.call(Method::GET, &format!("{groups}/{id}?tasks"), None).await.map_err(gone("This group"))?;
    let name = group["data"]["name"].as_str().unwrap_or(&id).to_string();
    if !group["tasks"].as_array().is_some_and(|all| all.iter().any(|t| t["id"] == task)) {
        return Err(bad(format!("Milestone does not offer this for {word} groups.")));
    }
    let role_name = client.role(&role).await.map_err(gone("This role"))?.name;
    let counts = req.devices.map(|devices| (devices, req.groups.unwrap_or(0)));
    let result = client.clear_group_permissions(groups, &id, req.below, &role, counts).await;
    let Some((devices, below)) = counts else {
        let preview = result.map_err(lost("This group"))?;
        return Ok(Json(json!({ "devices": preview.devices, "groups": preview.groups })));
    };
    // The kind of the group in the words "Group permissions changed" uses: "cameras", "inputs".
    let kinds = crate::catalog::DEVICE_KINDS.iter().find(|x| x.2 == groups).map(|x| x.1.to_lowercase()).unwrap_or_else(|| word.to_string());
    let about = format!("{role_name}: group “{name}” ({kinds}): what was set directly on {}{}", crate::models::counted(devices, "device"), if req.below { format!(" in it and below and on {} below", crate::models::counted(below, "group")) } else { " in it".into() });
    match result {
        Ok(cleared) if cleared.done => {
            app.store.audit(&who, "Group permissions cleared", &about, true);
            super::forget_group_values(&role, None);
            app.conn.invalidate();
            Ok(Json(json!({ "ok": true, "devices": devices, "groups": below })))
        }
        // Nothing was cleared: the numbers are no longer what Milestone counts.
        Ok(now) => Err(ApiError(StatusCode::CONFLICT, json!({ "error": "Milestone now counts differently, so nothing was cleared.", "preview": { "devices": now.devices, "groups": now.groups } }))),
        Err(e) => {
            let e = lost("This group")(e);
            note_refused(&app, &who, "Group permissions cleared", &about, &e);
            Err(e)
        }
    }
}

/// All devices of one kind, the disabled ones too, each with the hardware it is on: what can be put into a group.
pub async fn devices(Extension(me): Extension<Me>, Path(k): Path<String>) -> R {
    let (_, devices, _) = kind(&k)?;
    let node = me.client.call(Method::GET, &format!("{devices}?disabled"), None).await?;
    let list: Vec<Value> = node["array"].as_array().map(|a| a.iter().map(|d| json!({ "id": d["id"], "name": d["name"], "enabled": d["enabled"], "hardwareId": d["relations"]["parent"]["id"] })).collect()).unwrap_or_default();
    Ok(Json(json!({ "devices": list })))
}

// ---------- tasks

// Every request that changes something runs to its end, also when the browser has gone (see
// `to_the_end` in api.rs): a task is followed up to the entry in Activity and to its cleaning up.

/// The tasks that are being followed right now: the timer leaves those alone.
static FOLLOWED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// The tasks of this service that were told to stop here. [M] 2026 R2: the record of a stopped task reads "Completed",
/// as one that went well, so whoever tells its end has to know. Taken out when its end is told.
static STOPPED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn stopping_task(task: &str, on: bool) -> bool {
    let mut all = STOPPED.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.get_or_insert_with(HashSet::new);
    if on { all.insert(task.to_string()) } else { all.remove(task) }
}
/// What the timer warned about already: said once per task, not every five minutes.
static WARNED: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn first_time(about: String) -> bool {
    WARNED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(about)
}

/// Whether somebody waits for the end of this task.
pub(super) fn followed(task: &str) -> bool {
    FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|all| all.contains(task))
}

pub(super) struct Followed(String);

impl Followed {
    pub(super) fn new(task: &str) -> Followed {
        FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(task.to_string());
        Followed(task.to_string())
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        if let Some(all) = FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            all.remove(&self.0);
        }
    }
}

fn went_well(state: Option<&str>) -> bool {
    state.is_some_and(|s| s.eq_ignore_ascii_case("Success") || s.eq_ignore_ascii_case("Completed"))
}

fn still_running(state: Option<&str>) -> bool {
    matches!(state, Some("Idle") | Some("InProgress"))
}

fn reason(ended: &Value) -> &str {
    ended["errorText"].as_str().filter(|t| !t.is_empty()).unwrap_or("Milestone gave no reason")
}

/// The same without the login the task holds: Milestone repeats it in its `errorText`.
/// Also without a user name that is an e-mail address: the login of My Milestone of a licence activation, which a
/// reason written later ("Task ended") must not carry. The login of a device ("root") stays: it says which one failed.
fn reason_without_secrets(ended: &Value) -> String {
    let why = secret_values(ended).iter().fold(reason(ended).to_string(), |why, secret| why.replace(secret.as_str(), "***"));
    // A login of My Milestone is not said in any form (5.5); a login of a device only when it is an address.
    let activation = ended["taskType"] == "ActivateLicense" || ended.get("activationAutomatic").is_some();
    match ended["userName"].as_str().filter(|u| activation || u.contains('@')) {
        Some(user) => without_word(&why, user),
        None => why,
    }
}

/// `text` with `word` put as "***" only where it stands as a whole word: a short login such as "ops" is not
/// taken out of "stops".
pub(super) fn without_word(text: &str, word: &str) -> String {
    if word.is_empty() {
        return text.to_string();
    }
    let inside = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in text.match_indices(word) {
        if at < from || inside(text[..at].chars().next_back()) || inside(text[at + word.len()..].chars().next()) {
            continue;
        }
        out.push_str(&text[from..at]);
        out.push_str("***");
        from = at + word.len();
    }
    out.push_str(&text[from..]);
    out
}

/// A task is asked about often while it is young and once a second after ten seconds.
pub(super) fn poll_pause(since: Duration) -> Duration {
    Duration::from_millis(if since < Duration::from_secs(10) { 400 } else { 1000 })
}

/// Nobody knows how the task ended: not a failure. `outcome` is "running" when the time was up
/// and "unknown" when its record is gone.
pub(super) fn unknown(sentence: String, outcome: &str) -> ApiError {
    ApiError(StatusCode::GATEWAY_TIMEOUT, json!({ "error": sentence, "outcome": outcome }))
}

/// How a task that was followed came out, in a word for the log: one nobody knows the end of is
/// no failure.
fn outcome<T>(result: &Result<T, ApiError>) -> &'static str {
    match result {
        Ok(_) => "answered",
        Err(e) if e.1["outcome"].is_string() => "outcome unknown",
        Err(_) => "failed",
    }
}

/// Whether the time was up while Milestone was still at the task.
pub(super) fn still_at_it<T>(result: &Result<T, ApiError>) -> bool {
    matches!(result, Err(e) if e.1["outcome"] == "running")
}

/// Follows a task Milestone started until it ended, and cleans its record up whatever came of it.
/// Gives what the task ended with; a task that failed is an error with what Milestone said, and
/// one that did not end in time is an error that says the outcome is unknown (see `unknown`).
/// `by` is who asked for it and what it is about (a name, an address, never a secret): what
/// Activity says should the task end after the wait for it was over.
/// The task was started with the login of who asked for it (`client`), and is asked about with
/// it; its record is cleaned up with the login of the service (`service`), as the timer does for
/// the tasks that were left. Without a connection of the service the record waits for the timer.
pub(super) async fn follow(store: &Store, client: &Milestone, service: Option<&Milestone>, started: &Value, limit: Duration, what: &str, by: (&str, &str)) -> Result<Value, ApiError> {
    follow_paced(store, client, service, started, limit, what, by, poll_pause).await
}

/// As `follow`, asked about at the pace of `pause` (the time since it began gives the wait before the next question).
#[allow(clippy::too_many_arguments)]
pub(super) async fn follow_paced(store: &Store, client: &Milestone, service: Option<&Milestone>, started: &Value, limit: Duration, what: &str, by: (&str, &str), pause: fn(Duration) -> Duration) -> Result<Value, ApiError> {
    let mut ended = follow_whole(store, client, service, started, limit, what, by, pause).await?;
    without_secrets(&mut ended);
    Ok(ended)
}

/// The id of the task Milestone answered with, when it began one.
pub(super) fn task_of(started: &Value) -> Option<&str> {
    let first = if started["result"].is_object() { &started["result"] } else { started };
    first["path"]["id"].as_str().filter(|id| first["path"]["type"] == "tasks" && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// As `follow`, but with the login the task names still in it: only for what stays inside the service.
/// The task is written down before it is followed and crossed out when its record was cleaned
/// up; what is left (time up, service stopped) the timer cleans up, see `clean_left_tasks`.
#[allow(clippy::too_many_arguments)]
async fn follow_whole(store: &Store, client: &Milestone, service: Option<&Milestone>, started: &Value, limit: Duration, what: &str, by: (&str, &str), pause: fn(Duration) -> Duration) -> Result<Value, ApiError> {
    let first = if started["result"].is_object() { &started["result"] } else { started };
    let Some(task) = task_of(started) else {
        // Milestone answered at once, without a task: also then it may have refused.
        return match first["state"].as_str() {
            None => Ok(first.clone()),
            state if went_well(state) => Ok(first.clone()),
            _ => Err(bad(format!("{what} failed: {}", reason_without_secrets(first)))),
        };
    };
    // Marked as followed first: the timer must not find it written down and nobody following it.
    let _followed = Followed::new(task);
    store.task_opened(task, what, client.base(), by.0, by.1);
    let began = Instant::now();
    let mut warned = false;
    let mut refused: Option<Instant> = None; // since when every question was refused
    let ended = loop {
        tokio::time::sleep(pause(began.elapsed())).await;
        match client.poll(&format!("tasks/{task}")).await {
            Ok(now) if !still_running(now["data"]["state"].as_str()) => break now["data"].clone(),
            Ok(_) => refused = None,
            Err(e) if e.status == Some(404) => {
                store.task_closed(task);
                return Err(unknown(format!("{what}: Milestone no longer has the record of this task, so the outcome is unknown. Look in Management Client before trying again."), "unknown"));
            }
            // A login that may not ask (any more) is not asked with for days: the timer goes on, with the login of then.
            Err(e) if matches!(e.status, Some(400..=499)) && refused.get_or_insert_with(Instant::now).elapsed() > REFUSED_FOR => {
                crate::warn!("task {task} ({what}) is left to the timer, as Milestone refuses to say how it is: {}", e.message);
                return Err(unknown(format!("{what}: Milestone does not say how it is, so the outcome is unknown. Look in Management Client before trying again."), "running"));
            }
            // One answer that did not come says nothing about the task: asked again until the time is up.
            Err(e) if !warned => {
                crate::warn!("task {task} ({what}) could not be asked about, trying on: {}", e.message);
                warned = true;
            }
            Err(_) => {}
        }
        if began.elapsed() > limit {
            crate::warn!("task {task} ({what}) did not end in {} seconds; its record is cleaned up when it has", limit.as_secs());
            return Err(unknown(format!("{what} did not end in {} seconds: the outcome is unknown. Look in Management Client before trying again.", limit.as_secs()), "running"));
        }
    };
    // How it ended is said by whoever waited for it (the entry of the request in Activity). Noted
    // before the cleaning up: a record that does not let itself be cleaned up now is left to the
    // timer, which must not say "Task ended" a second time.
    store.task_told(task);
    match service {
        Some(service) => drop(clean_up(store, service, task).await),
        None => crate::warn!("the record of task {task} ({what}) is cleaned up when the service is connected again"),
    }
    let stopped = stopping_task(task, false);
    match went_well(ended["state"].as_str()) {
        true if stopped => Err(conflict(format!("{what} was stopped."))),
        true => Ok(ended),
        false => Err(bad(format!("{what} failed: {}", reason_without_secrets(&ended)))),
    }
}

/// Cleans up the record of a task that ended and crosses it out. One that could not be cleaned
/// up stays written down for the timer.
async fn clean_up(store: &Store, client: &Milestone, task: &str) -> bool {
    let cleaned = match client.call(Method::POST, &format!("tasks/{task}?task=TaskCleanup"), Some(json!({}))).await {
        Ok(said) => {
            let state = said["result"]["state"].as_str();
            if state.is_none() || went_well(state) { Ok(()) } else { Err(format!("state {}", state.unwrap_or(""))) }
        }
        Err(e) if e.status == Some(404) => Ok(()), // gone already
        Err(e) => Err(e.message),
    };
    match &cleaned {
        Ok(()) => store.task_closed(task),
        Err(why) => crate::warn!("the record of task {task} could not be cleaned up, trying again later: {why}"),
    }
    cleaned.is_ok()
}

/// How long a task that never ends, or never lets itself be cleaned up, is tried.
const TASK_GIVEN_UP: chrono::Duration = chrono::Duration::days(7);

/// How long a task is followed whose state Milestone refuses to tell, and how old one is of which the timer then says so.
const REFUSED_FOR: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 600 });
const REFUSED_LEFT: chrono::Duration = chrono::Duration::minutes(15);

/// How a task ended that nobody waited for any more, for Activity: said once, under the name of
/// who asked for it, before its record is cleaned up. What Milestone says about a failure may
/// repeat a login the record holds: never written down.
/// `undone`: what to say instead, when it ended like one that went well and what it was for is not so, or nobody can know.
fn tell_ended(store: &Store, task: &OpenTask, ended: Option<&Value>, undone: Option<String>) {
    let about = if task.about.is_empty() { task.what.clone() } else { format!("{} ({})", task.what, task.about) };
    let stopped = stopping_task(&task.id, false);
    let (said, fine) = match ended {
        Some(_) if stopped => ("was stopped".to_string(), true),
        _ if undone.is_some() => (undone.unwrap_or_default(), false),
        None => ("Milestone no longer has the record of this task: how it ended stays unknown".to_string(), false),
        Some(e) if went_well(e["state"].as_str()) => ("went well in the end".to_string(), true),
        Some(e) => (format!("failed in the end ({}): {}", e["state"].as_str().unwrap_or("no state"), reason_without_secrets(e)), false),
    };
    store.audit(&task.user, "Task ended", &format!("{about}: {said}"), fine);
    store.task_told(&task.id);
}

/// Cleans up the records of the tasks that were left: the time was up before they ended, or the
/// service was stopped while one ran. Called when the service starts and every few minutes, with
/// the time it is. A task that has not ended yet, or that Milestone is away for, stays for the
/// next round; how one ended goes into Activity before its record is cleaned up. The record of a
/// task is at the management server that ran it: after the connection was changed to another
/// one, the tasks of the old server are not asked about. They stay written down for a week, in
/// case the connection goes back to that server, and are given up then like any other: from
/// here nothing can clean them up, and the list must not grow for ever.
pub(super) async fn clean_left_tasks(store: &Store, client: &Milestone, at: chrono::DateTime<chrono::Utc>) {
    for id in store.open_tasks().into_iter().map(|t| t.id) {
        let id = id.as_str();
        if followed(id) {
            continue;
        }
        // As it is now: a round takes a while, and whoever followed this task when it began may
        // have told its end and cleaned it up meanwhile.
        let Some(task) = store.open_tasks().into_iter().find(|t| t.id == id) else { continue };
        if task.server.is_empty() {
            store.task_server(id, client.base()); // written down by an earlier version
        } else if !task.server.eq_ignore_ascii_case(client.base()) {
            if at - task.since > TASK_GIVEN_UP {
                crate::warn!("the record of task {id} ({}) is at {}, which has not been the server of the connection for a week: given up here. That server still holds the record, with any login of a device in it, until its tasks are cleaned up in Management Client.", task.what, task.server);
                store.task_closed(id);
            } else if first_time(format!("server {id}")) {
                crate::warn!("the record of task {id} ({}) is at {}, not at the server of the connection now: it stays there with any login it holds. Clean up the tasks of that server, or connect to it again.", task.what, task.server);
            }
            continue;
        }
        let cleaned = match client.poll(&format!("tasks/{id}")).await {
            Err(e) if e.status == Some(404) => {
                if !task.told {
                    tell_ended(store, &task, None, None);
                }
                store.task_closed(id);
                continue;
            }
            Err(e) if e.status.is_none_or(|status| status >= 500) => continue, // Milestone is away
            // A refusal (400, 403) does not go away by itself: tried until the task is given up.
            Err(e) => {
                // A storage is not left alone for a week on that: said, and free to be changed again.
                if !task.told && !task.subject.is_empty() && at - task.since > REFUSED_LEFT {
                    tell_ended(store, &task, None, Some("Milestone refuses to say how it is, so how it ends stays unknown. Look in Management Client".into()));
                }
                if first_time(format!("asked {id}")) {
                    crate::warn!("Milestone does not say how task {id} ({}) is, trying on for a week: {}", task.what, e.message);
                }
                false
            }
            // A move of many recordings may take longer than a week: not given up while Milestone is at it.
            Ok(now) if still_running(now["data"]["state"].as_str()) && !task.subject.is_empty() => continue,
            Ok(now) if still_running(now["data"]["state"].as_str()) => false,
            Ok(now) => {
                if !task.told {
                    let undone = match went_well(now["data"]["state"].as_str()) {
                        true => super::storagetasks::undone(client, &task.subject).await,
                        false => Ok(None),
                    };
                    let Ok(undone) = undone else { continue }; // Milestone is away: read back in the next round
                    tell_ended(store, &task, Some(&now["data"]), undone);
                }
                clean_up(store, client, id).await
            }
        };
        if cleaned {
            crate::info!("cleaned up the record of task {id} ({}) that was left", task.what);
        } else if at - task.since > TASK_GIVEN_UP {
            crate::warn!("the record of task {id} ({}) could not be cleaned up in a week and is left alone now: look at the tasks in Management Client", task.what);
            store.task_closed(id);
        }
    }
}

/// How many records of deleted users one round cleans up at most, and the pause between two.
const USER_RECORDS_A_ROUND: usize = 40;
pub(super) const USER_RECORD_PAUSE: Duration = Duration::from_millis(300);

/// With every basic user that is deleted Milestone runs a task of its own ("DeleteIdpUser",
/// "Delete user in Identity Provider") and leaves its record in the list of tasks, whoever
/// deleted the user and with whatever client (measured on 2026 R2). The timer cleans those up
/// with the login of the service: only records of exactly this type that ended well, one after
/// the other with a pause, one line each. Nothing else in the list is touched: a record of
/// another type may be somebody's work in Management Client. When the list cannot be read, or a
/// record does not let itself be cleaned up, the round ends. Gives how many were cleaned up.
pub(super) async fn clean_left_user_records(store: &Store, client: &Milestone, pause: Duration) -> usize {
    let records = match client.task_records().await {
        Ok(records) => records,
        Err(e) => {
            if e.retry_in().is_none() {
                crate::log::trouble("api", "task records", &format!("the records of tasks at Milestone could not be listed, so none is cleaned up: {}", e.message));
            }
            return 0;
        }
    };
    crate::log::recovered("api", "task records", "the records of tasks at Milestone are listed again");
    let ours: HashSet<String> = store.open_tasks().into_iter().map(|t| t.id).collect();
    let mut cleaned = 0;
    for (id, kind, state, done) in records {
        let followed = ours.contains(&id) || FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|all| all.contains(&id));
        if kind != "DeleteIdpUser" || state != "Success" || done || followed || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            continue;
        }
        if cleaned == USER_RECORDS_A_ROUND {
            break;
        }
        if cleaned > 0 {
            tokio::time::sleep(pause).await;
        }
        match client.call(Method::POST, &format!("tasks/{id}?task=TaskCleanup"), Some(json!({}))).await {
            Ok(_) => {
                cleaned += 1;
                crate::info!("cleaned up the record of task {id} (DeleteIdpUser) that a deleted user left");
            }
            Err(e) if e.status == Some(404) => {} // gone already
            Err(e) => {
                crate::log::trouble("api", "task records", &format!("the record of task {id} (DeleteIdpUser) could not be cleaned up, leaving the others for the next round: {}", e.message));
                break;
            }
        }
    }
    cleaned
}

/// As `refused`, for a request about one thing: Milestone's 404 says that `what` is gone.
pub(super) fn lost(what: &'static str) -> impl Fn(MsError) -> ApiError {
    move |e| if e.status == Some(404) { not_found(what) } else { refused(e) }
}

/// What Milestone said, without the password should it have repeated it.
pub(super) fn hush(e: MsError, password: &str) -> ApiError {
    let mut e = e;
    if !password.is_empty() {
        e.message = e.message.replace(password, "***");
    }
    refused(e)
}

/// The same for what a task ended with: Milestone repeats what it was given in its `errorText` too.
pub(super) fn hushed(e: ApiError, password: &str) -> ApiError {
    match e.1["error"].as_str() {
        Some(said) if !password.is_empty() && said.contains(password) => {
            let mut body = e.1.clone();
            body["error"] = json!(said.replace(password, "***"));
            ApiError(e.0, body)
        }
        _ => e,
    }
}

// ---------- adding and removing hardware

/// A factory login a scan found, and the addresses it is for: the one that was asked for and the
/// one Milestone made of it.
struct Factory {
    recorder: String,
    addresses: Vec<String>,
    user: String,
    password: String,
    at: Instant,
}

/// The factory logins scans found. They stay here for half an hour at most (a timer throws them
/// out, see `purge_factory`) and until they were used, so that the hardware can be added with
/// one without the page ever seeing it. Never more than 500: then the oldest go.
static FACTORY: Mutex<Vec<Factory>> = Mutex::new(Vec::new());
/// Half an hour less the half minute between two rounds of the timer.
const FACTORY_KEPT: Duration = Duration::from_secs(1770);
const FACTORY_MOST: usize = 500;

/// An address as it is compared: scheme, host and port, the usual port written out, without the
/// "/" at the end. "http://CAM", "http://cam/" and "http://cam:80/" are one address.
fn address_key(address: &str) -> String {
    match reqwest::Url::parse(address.trim()) {
        Ok(url) if url.host_str().is_some() => format!("{}://{}:{}{}", url.scheme(), url.host_str().unwrap_or("").to_lowercase(), url.port_or_known_default().unwrap_or(0), url.path().trim_end_matches('/')),
        _ => address.trim().trim_end_matches('/').to_lowercase(),
    }
}

fn keep_factory(recorder: &str, addresses: &[&str], user: &str, password: &str) {
    let mut keys: Vec<String> = addresses.iter().filter(|a| !a.trim().is_empty()).map(|a| address_key(a)).collect();
    keys.dedup();
    let mut kept = FACTORY.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| k.at.elapsed() < FACTORY_KEPT && !(k.recorder == recorder && k.addresses.iter().any(|a| keys.contains(a))));
    kept.push(Factory { recorder: recorder.into(), addresses: keys, user: user.into(), password: password.into(), at: Instant::now() });
    let over = kept.len().saturating_sub(FACTORY_MOST);
    kept.drain(..over);
}

/// The factory login kept for an address, which is forgotten with this: it is used once.
fn take_factory(recorder: &str, address: &str) -> Option<(String, String)> {
    let key = address_key(address);
    let mut kept = FACTORY.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|k| k.at.elapsed() < FACTORY_KEPT);
    let at = kept.iter().position(|k| k.recorder == recorder && k.addresses.contains(&key))?;
    let found = kept.remove(at);
    Some((found.user, found.password))
}

/// Throws out the factory logins that were kept long enough at the time `now`. Called by the timer.
pub(super) fn purge_factory(now: Instant) {
    FACTORY.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| now.saturating_duration_since(k.at) < FACTORY_KEPT);
}

/// What the page asks every 10 s while it is in sight, for the number on the round button.
const RUNNING_A_MINUTE: u32 = 120;
/// The tasks a list hands over at most; the number counts them all.
const RUNNING_SHOWN: usize = 50;

/// The tasks Milestone is working on (the Management Client's "Current tasks"), with the user's own login:
/// Milestone decides who sees which.
pub async fn running(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>) -> R {
    not_too_often(&me.user, "current tasks", RUNNING_A_MINUTE)?;
    let mut all = me.client.running_tasks().await.map_err(refused)?;
    // Milestone's record names no camera or hardware; what this service started it knows: `about` (the thing and its
    // detail, as Activity says them), for whoever started it only. `stop`: whether it is offered to be stopped.
    let mine: std::collections::HashMap<String, String> = app.store.open_tasks().into_iter().filter(|t| t.user == who && t.server.eq_ignore_ascii_case(me.client.base()) && !t.about.is_empty()).map(|t| (t.id, t.about)).collect();
    let storage_tasks: HashSet<String> = app.store.open_tasks().into_iter().filter(|t| t.server.eq_ignore_ascii_case(me.client.base()) && !t.subject.is_empty()).map(|t| t.id).collect();
    for t in &mut all {
        let id = t["id"].as_str().unwrap_or("").to_string();
        if let (Some(about), Some(fields)) = (mine.get(&id), t.as_object_mut()) {
            fields.insert("about".into(), json!(crate::models::cut(about, 200)));
        }
        t["stop"] = json!(task_id(&id).is_ok() && may_not_be_stopped(t["kind"].as_str().unwrap_or("")).is_none() && !storage_tasks.contains(&id));
    }
    Ok(Json(json!({ "count": all.len(), "tasks": all.into_iter().take(RUNNING_SHOWN).collect::<Vec<_>>() })))
}

const STOPS_A_MINUTE: u32 = 30;
/// How long it is watched whether a task ends after it was told to stop.
const STOPPED_WITHIN: Duration = Duration::from_secs(8);

fn task_id(id: &str) -> Result<&str, ApiError> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(not_found("This task"));
    }
    Ok(id)
}

/// The types of task a stop is known to end cleanly, each with where that was measured. The one place
/// that says so, for the list (`stop`) and for the route. A type is added only with its measurement in
/// the guide (6.4): what a stop leaves of any other task in the middle of its work is not known [U].
const STOPPABLE: &[&str] = &[
    // [M] 2026 R2, 2026-12-19 (6.4 "Stop", 6.8): a retrieval from a camera's own storage that waited `Idle` ended at once.
    "StorageRetrieval",
];
const NOT_STOPPED_HERE: &str = "This kind of task is not stopped from here: what a stop would leave of it is not known. The Management Client can stop it.";

/// Why a task of this type is not stopped here, or None for one that is. A device whose firmware is written
/// must not be left in the middle of it, nor recordings that are moved or encrypted; of the others only
/// the types of `STOPPABLE` are stopped, and a type nobody knows is none of them.
fn may_not_be_stopped(kind: &str) -> Option<&'static str> {
    let lower = kind.to_lowercase();
    if lower.contains("firmware") {
        Some("A firmware update is not stopped: the device could be left without a working firmware.")
    } else if works_on_storage(&lower) {
        Some(STORAGE_NOT_STOPPED)
    } else if !STOPPABLE.iter().any(|known| known.eq_ignore_ascii_case(kind)) {
        Some(NOT_STOPPED_HERE)
    } else {
        None
    }
}
/// Whether a task of this type moves or encrypts a storage or an archive.
pub(super) fn works_on_storage(kind: &str) -> bool {
    let kind = kind.to_lowercase();
    kind.contains("encrypt") || (kind.contains("move") && (kind.contains("storage") || kind.contains("archive")))
}
const STORAGE_NOT_STOPPED: &str = "Moving or encrypting a storage is not stopped: recordings could be lost.";

/// `POST /api/tasks/{id}/stop`: tells Milestone to stop a task it is working on, with the user's own login: Milestone
/// decides who may. `stopped` says whether it had ended a moment later.
pub async fn stop_task(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = task_id(&id)?;
    not_too_often(&me.user, "stopping tasks", STOPS_A_MINUTE)?;
    let path = format!("tasks/{id}");
    let now = me.client.poll(&path).await.map_err(lost("This task"))?;
    let task = &now["data"];
    let name = task["displayName"].as_str().filter(|n| !n.is_empty()).or_else(|| task["taskType"].as_str()).unwrap_or("Task");
    let written = app.store.open_tasks().into_iter().find(|t| t.id == id && t.server.eq_ignore_ascii_case(me.client.base()));
    let detail = match written.as_ref().filter(|t| !t.about.is_empty()) {
        Some(t) => format!("{name} ({})", t.about),
        None => format!("{name} (task {id})"),
    };
    let result = async {
        if task["alreadyCleaned"] == true || !still_running(task["state"].as_str()) {
            return Err(conflict("This task has ended already."));
        }
        let ours = written.as_ref().filter(|t| !t.subject.is_empty()).map(|_| STORAGE_NOT_STOPPED);
        if let Some(why) = may_not_be_stopped(task["taskType"].as_str().unwrap_or("")).or(ours) {
            return Err(conflict(why));
        }
        if written.is_some() {
            stopping_task(id, true);
        }
        let said = me.client.change_once(Method::POST, &format!("{path}?task=TaskStop"), json!({})).await.map_err(|e| {
            // A refusal: it goes on. Without an answer it may have got through.
            if e.status.is_some_and(|status| status < 500) {
                stopping_task(id, false);
            }
            lost("This task")(e)
        })?;
        let said = if said["result"].is_object() { &said["result"] } else { &said };
        if said["state"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("Error")) {
            stopping_task(id, false);
            return Err(bad(format!("Milestone did not stop the task: {}", reason_without_secrets(said))));
        }
        let began = Instant::now();
        while began.elapsed() < STOPPED_WITHIN {
            match me.client.poll(&path).await {
                Err(e) if e.status == Some(404) => return Ok(true),
                Ok(now) if !still_running(now["data"]["state"].as_str()) => return Ok(true),
                _ => tokio::time::sleep(poll_pause(began.elapsed())).await,
            }
        }
        Ok(false)
    }
    .await;
    let detail = if matches!(result, Ok(false)) { format!("{detail}; it had not ended yet") } else { detail };
    note(&app, &who, "Task stopped", &detail, &result);
    let stopped = result?;
    // Nobody waits for it any more: the timer cleans its record up and need not tell its end a second time.
    if stopped && written.is_some() && !FOLLOWED.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|all| all.contains(id)) {
        app.store.task_told(id);
        stopping_task(id, false);
    }
    Ok(Json(json!({ "ok": true, "stopped": stopped })))
}

pub async fn drivers(Extension(me): Extension<Me>, Path(recorder): Path<String>) -> R {
    let recorder = guid(&recorder, "This recording server")?;
    let node = me.client.call(Method::GET, &format!("recordingServers/{recorder}/hardwareDrivers"), None).await.map_err(gone("This recording server"))?;
    let mut list: Vec<Value> = node["array"].as_array().map(|a| a.iter().map(|d| json!({ "id": d["id"], "name": d["name"], "group": d["groupName"], "number": d["number"], "inUse": d["useCount"] })).collect()).unwrap_or_default();
    if list.is_empty() {
        // Milestone answers with an empty list for a recording server it does not have: asked to be sure.
        me.client.call(Method::GET, &format!("recordingServers/{recorder}"), None).await.map_err(gone("This recording server"))?;
    }
    list.sort_by_key(|d| (d["group"].as_str().unwrap_or("").to_lowercase(), d["name"].as_str().unwrap_or("").to_lowercase()));
    Ok(Json(json!({ "drivers": list })))
}

/// Whether a host is a name, or an IPv4 address written out in full: four numbers up to 255.
/// "999.1.1.1" and "10.1" are neither.
fn host_ok(host: &str) -> bool {
    let numbers = host.split('.').next_back().is_some_and(|last| !last.is_empty() && last.bytes().all(|c| c.is_ascii_digit()));
    !host.is_empty() && (!numbers || host.parse::<std::net::Ipv4Addr>().is_ok())
}

/// "192.0.2.20", "192.0.2.20:8080" or a whole http(s) address, as the address Milestone wants. A
/// port is 1 to 65535.
fn hardware_address(text: &str, https: bool) -> Option<String> {
    let t = text.trim();
    let full = if t.contains("://") { t.to_string() } else { format!("{}://{t}", if https { "https" } else { "http" }) };
    let url = reqwest::Url::parse(&full).ok()?; // refuses a port past 65535
    // The host as it was typed: the parser would make 192.0.2.1 of "10.1".
    let typed = full.split_once("://").map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or("")).unwrap_or("");
    let (typed_host, typed_port) = match typed.strip_prefix('[') {
        Some(v6) => ("[", v6.split_once(']').map(|(_, after)| after).unwrap_or("x").strip_prefix(':')),
        None => typed.rsplit_once(':').map(|(host, port)| (host, Some(port))).unwrap_or((typed, None)),
    };
    let ok = typed_port.is_none_or(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())) && matches!(url.scheme(), "http" | "https") && url.host_str().is_some() && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none() && url.port() != Some(0)
        && (typed_host == "[" || host_ok(typed_host)) && t.len() <= 300 && !t.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| full.trim_end_matches('/').to_string())
}

/// How Milestone says that nothing it knows answered at an address.
fn nothing_there(said: &str) -> bool {
    said.contains("VMO60638") || said.to_lowercase().contains("no driver for hardware found")
}

/// What a scan came to, for the page and for Activity: "found" (a device and a login that fits),
/// "answered" (a device answers with a driver, but the login was refused) or "nothing".
fn scan_state(found: &Value) -> &'static str {
    if found["hardwareScanValidated"].as_bool().unwrap_or(false) {
        "found"
    } else if found["hardwareDriverPath"]["id"].as_str().is_some_and(|id| !id.is_empty()) {
        "answered"
    } else {
        "nothing"
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanAsked {
    address: String,
    #[serde(default)]
    https: bool,
    /// The numbers of the drivers to try; none means all (slow).
    #[serde(default)]
    drivers: Vec<u32>,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    factory_login: bool,
    /// The page tries several logins and lots of drivers at one address: all but the last say
    /// `false`, so that one scan of an address is one entry in Activity.
    #[serde(default = "yes")]
    last: bool,
}

fn yes() -> bool {
    true
}

/// Asks the recording server what is at an address and which driver fits. Changes nothing.
/// Activity gets one entry per address with what came of it, never with a login.
pub async fn scan(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(recorder): Path<String>, Json(req): Json<ScanAsked>) -> R {
    let recorder = guid(&recorder, "This recording server")?;
    let address = hardware_address(&req.address, req.https).ok_or_else(|| bad("The address must be a host name or an IP address, with a port if it is not the usual one."))?;
    at_most(req.drivers.len(), DRIVERS_AT_MOST, "drivers")?;
    // Milestone answers "The argument cannot be null. Parameter name: userName" to a scan without any login.
    if req.user_name.trim().is_empty() && !req.factory_login {
        return Err(bad("Type a user name, or let the factory default login be tried."));
    }
    let client = me.client.clone();
    let ids = req.drivers.iter().map(u32::to_string).collect::<Vec<_>>().join(";");
    let body = json!({ "hardwareAddress": address, "hardwareDriverIds": ids, "userName": req.user_name, "password": req.password, "useDefaultCredentials": req.factory_login });
    // Trying every driver takes minutes; a few take seconds.
    let limit = Duration::from_secs(if req.drivers.is_empty() { 600 } else { 120 });
    let found = match client.call_once(Method::POST, &format!("recordingServers/{recorder}?task=HardwareScan"), body).await {
        Ok(started) => follow_whole(&app.store, &client, app.conn.client().as_deref(), &started, limit, "The scan", (&who, &address), poll_pause).await.map_err(|e| hushed(e, &req.password)),
        Err(e) if e.status == Some(404) => Err(not_found("This recording server")),
        Err(e) => Err(hush(e, &req.password)),
    };
    crate::info!("hardware scan address={address} recorder={recorder} {} outcome=\"{}\"", crate::log::kv("user", &who), outcome(&found));
    // The factory login fitted, but Milestone does not say which it was: nothing to add the
    // hardware with (never with an empty login), so it counts as a device whose login is not known.
    let nameless = |f: &Value| req.factory_login && scan_state(f) == "found" && f["userName"].as_str().is_none_or(str::is_empty);
    // What ends the scan of an address is written down: a find, a failure, or the last try.
    let (said, ends, fine) = match &found {
        Ok(f) if nameless(f) => ("a device answers to its factory login, but Milestone did not say which that is".to_string(), req.last, true),
        Ok(f) => match scan_state(f) {
            "found" => (format!("found{}", f["macAddress"].as_str().filter(|m| !m.is_empty()).map(|m| format!(" (MAC address {m})")).unwrap_or_default()), true, true),
            "answered" => ("a device answers, but the login was refused".to_string(), req.last, true),
            _ => ("nothing found".to_string(), req.last, true),
        },
        Err(e) if nothing_there(e.1["error"].as_str().unwrap_or("")) => ("nothing found".to_string(), req.last, true),
        Err(e) => (e.1["error"].as_str().unwrap_or("failed").to_string(), true, false),
    };
    if ends {
        app.store.audit(&who, "Hardware scanned", &format!("{address}: {said}"), fine);
    }
    let found = found?;
    // A factory login that fitted stays in the service; the page only learns that there is one.
    let state = if nameless(&found) { "answered" } else { scan_state(&found) };
    let factory = req.factory_login && state == "found";
    if factory {
        // Under the address that was asked for and under the one Milestone made of it: the page may send either.
        keep_factory(&recorder, &[&address, found["hardwareAddress"].as_str().unwrap_or("")], found["userName"].as_str().unwrap_or(""), found["password"].as_str().unwrap_or(""));
    }
    Ok(Json(json!({
        "userName": found["userName"].as_str().unwrap_or(""),
        "factoryLogin": factory,
        "address": found["hardwareAddress"].as_str().unwrap_or(&address),
        "found": state == "found",
        // A device answers here and names its driver, but took none of the logins.
        "answered": state == "answered",
        "note": if nameless(&found) { json!("The factory login fits, but Milestone did not say which it is. Type the login of the device and scan again.") } else { Value::Null },
        "driverId": found["hardwareDriverPath"]["id"],
        "mac": found["macAddress"],
        "onThisRecorder": found["macAddressExistsLocal"].as_bool().unwrap_or(false),
        "onAnotherRecorder": found["macAddressExistsGlobal"].as_bool().unwrap_or(false) && !found["macAddressExistsLocal"].as_bool().unwrap_or(false),
    })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Login {
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpressAsked {
    /// Up to three logins, tried in this order at whatever answers.
    #[serde(default)]
    logins: Vec<Login>,
    #[serde(default)]
    factory_login: bool,
    #[serde(default)]
    https: bool,
}

/// The rows of an express scan: the record of the task lists them under "task", one per device
/// that answered (measured on 2026 R2). Each is shaped as what a scan of one address ends with.
fn express_rows(ended: &Value) -> Vec<&Value> {
    ended["task"].as_array().map(|a| a.iter().filter(|r| r["hardwareAddress"].as_str().is_some_and(|a| !a.is_empty())).collect()).unwrap_or_default()
}

/// One row of an express scan for the page: as a scan of one address answers, never with a
/// password. `typed` are the logins that were asked with: a row found with another user name was
/// found with the factory login.
fn express_row(recorder: &str, found: &Value, typed: &[&Login], here: &[IpAddr]) -> Value {
    let (address, user, password) = (found["hardwareAddress"].as_str().unwrap_or(""), found["userName"].as_str().unwrap_or(""), found["password"].as_str().unwrap_or(""));
    let state = scan_state(found);
    // Whatever login fitted stays in the service, as after a scan with the factory login: the
    // hardware is added with it (`factoryLogin` of the add) without the page ever holding it.
    let own = typed.iter().any(|l| l.user_name == user);
    let kept = state == "found" && !user.is_empty();
    if kept {
        keep_factory(recorder, &[address], user, password);
    }
    let nameless = state == "found" && !own && user.is_empty();
    json!({
        "address": address,
        // Something on the recording server itself answers (Milestone's ONVIF Bridge does), not a camera.
        "ownAddress": at_one_of(address, here),
        "userName": user,
        "factoryLogin": kept && !own,
        "kept": kept,
        "found": state == "found" && !nameless,
        "answered": state == "answered" || nameless,
        "note": if nameless { json!("A login fits, but Milestone did not say which it is. Type the login of the device and scan again.") } else { Value::Null },
        "driverId": found["hardwareDriverPath"]["id"],
        "mac": found["macAddress"],
        "onThisRecorder": found["macAddressExistsLocal"].as_bool().unwrap_or(false),
        "onAnotherRecorder": found["macAddressExistsGlobal"].as_bool().unwrap_or(false) && !found["macAddressExistsLocal"].as_bool().unwrap_or(false),
    })
}

/// The addresses the name of a recording server leads to: on the same computer all of its network cards, the virtual ones too.
async fn own_addresses(app: &App, recorder: &str) -> Vec<IpAddr> {
    let Ok(all) = app.conn.recorders().await else { return vec![] };
    match all.iter().find(|r| r.id.eq_ignore_ascii_case(recorder)) {
        Some(r) if !r.host.is_empty() => crate::recorders::resolve(&r.host, r.port).await.into_iter().map(|a| a.ip()).collect(),
        _ => vec![],
    }
}

/// Whether the address of a hardware is one of these.
fn at_one_of(address: &str, own: &[IpAddr]) -> bool {
    let host = reqwest::Url::parse(address).ok().and_then(|u| u.host_str().map(|h| h.trim_matches(['[', ']']).to_string()));
    host.and_then(|h| h.parse::<IpAddr>().ok()).is_some_and(|ip| own.contains(&ip))
}

/// Milestone says "Another scanning session is already running" (VMO60631) also when its discovery program crashed in
/// the middle of the search (6.7).
fn broke_off(e: &ApiError) -> bool {
    e.1["error"].as_str().is_some_and(|said| said.contains("VMO60631"))
}
const AGAIN_AFTER: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 3 });
const BROKE_OFF: &str = "The recording server broke off the search twice (VMO60631). Its discovery program stopped, or another search is running there. Wait a moment and press Detect again, or go back and choose Manual for a device whose address you know.";

/// "Express" as Management Client has it: the recording server looks on its own network for
/// hardware and says which driver fits each (the task "Detect hardware"). Changes nothing. One
/// entry in Activity, with how many were found and never with a login.
pub async fn scan_express(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(recorder): Path<String>, Json(req): Json<ExpressAsked>) -> R {
    let recorder = guid(&recorder, "This recording server")?;
    // More than Milestone takes is refused, not dropped without a word.
    at_most(req.logins.len(), LOGINS_AT_MOST, "logins")?;
    let typed: Vec<&Login> = req.logins.iter().filter(|l| !l.user_name.trim().is_empty()).collect();
    if typed.is_empty() && !req.factory_login {
        return Err(bad("Type a user name, or let the factory default login be tried."));
    }
    let of = |n: usize| typed.get(n).map(|l| (l.user_name.as_str(), l.password.as_str())).unwrap_or(("", ""));
    let body = json!({ "primaryUserName": of(0).0, "primaryPassword": of(0).1, "secondaryUserName": of(1).0, "secondaryPassword": of(1).1, "tertiaryUserName": of(2).0, "tertiaryPassword": of(2).1,
        "useDefaultCredentials": req.factory_login, "useSecurePort": req.https });
    let quiet = |mut e: ApiError| { for l in &typed { e = hushed(e, &l.password); } e };
    let client = me.client.clone();
    let about = if req.https { "the network of the recording server, HTTPS" } else { "the network of the recording server" };
    let search = || async {
        match client.call_once(Method::POST, &format!("recordingServers/{recorder}?task=HardwareScanExpress"), body.clone()).await {
            Ok(started) => follow_whole(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(600), "Detecting hardware", (&who, about), poll_pause).await.map_err(quiet),
            Err(e) if e.status == Some(404) => Err(not_found("This recording server")),
            Err(mut e) => { for l in &typed { if !l.password.is_empty() { e.message = e.message.replace(&l.password, "***"); } } Err(refused(e)) }
        }
    };
    let mut found = search().await;
    // A search changes nothing: one that broke off is started once more, when the recording server has had a moment.
    if found.as_ref().is_err_and(broke_off) {
        crate::warn!("hardware detection recorder={recorder} broke off (VMO60631), trying once more");
        tokio::time::sleep(AGAIN_AFTER).await;
        found = search().await.map_err(|e| if broke_off(&e) { bad(BROKE_OFF) } else { e });
    }
    let own = match &found {
        Ok(_) => own_addresses(&app, &recorder).await,
        Err(_) => vec![],
    };
    let list: Vec<Value> = found.as_ref().map(|ended| express_rows(ended).into_iter().map(|r| express_row(&recorder, r, &typed, &own)).collect()).unwrap_or_default();
    let said = match &found {
        Ok(_) => format!("{} found", list.iter().filter(|r| r["found"] == true).count()) + &match list.iter().filter(|r| r["answered"] == true).count() { 0 => String::new(), n => format!(", {n} more answered and refused the login") },
        Err(e) => e.1["error"].as_str().unwrap_or("failed").to_string(),
    };
    crate::info!("hardware detection recorder={recorder} {} outcome=\"{}\"", crate::log::kv("user", &who), outcome(&found));
    app.store.audit(&who, "Hardware detected", &format!("{about}: {said}"), found.is_ok());
    found?;
    Ok(Json(json!({ "rows": list })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddAsked {
    address: String,
    #[serde(default)]
    https: bool,
    driver_id: String,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
    /// Use the factory login the scan of this address found, which only the service knows.
    #[serde(default)]
    factory_login: bool,
}

/// The devices of a hardware by kind, out of the hardware read with its children. A kind the
/// hardware has none of is missing in Milestone's answer: an empty list here.
fn devices_view(hardware: &Value) -> Value {
    let mut out = Map::new();
    for (k, _, resource, _) in KINDS {
        let rows: Vec<Value> = hardware[*resource].as_array().map(|a| a.iter().map(|d| json!({ "id": d["id"], "name": d["name"], "enabled": d["enabled"], "channel": d["channel"] })).collect()).unwrap_or_default();
        out.insert((*k).into(), Value::Array(rows));
    }
    Value::Object(out)
}

/// One hardware with the devices on it, the disabled ones too (a new hardware has only those):
/// one request (75 ms on 2026 R2) where there were six, one per kind.
async fn hardware_with_devices(client: &Milestone, hardware: &str) -> Result<Value, MsError> {
    let children: Vec<String> = KINDS.iter().map(|k| format!("{}(id,name,enabled,channel)", k.2)).collect();
    let read = client.call(Method::GET, &format!("hardware/{hardware}?includeChildren={}&disabled", children.join(",")), None).await?;
    Ok(read.get("data").cloned().unwrap_or(read))
}

/// Adds one hardware. Milestone creates it and its devices switched off; the answer names them so
/// that they can be named, switched on and put into groups. Never sent twice.
pub async fn add_hardware(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(recorder): Path<String>, Json(req): Json<AddAsked>) -> R {
    let recorder = guid(&recorder, "This recording server")?;
    let driver = guid(&req.driver_id, "This driver")?;
    let address = hardware_address(&req.address, req.https).ok_or_else(|| bad("The address must be a host name or an IP address, with a port if it is not the usual one."))?;
    let client = me.client.clone();
    let mut req = req;
    if req.factory_login {
        (req.user_name, req.password) = take_factory(&recorder, &address).ok_or_else(|| bad("The factory login the scan found is no longer kept. Scan the address again."))?;
    }
    let body = json!({ "hardwareAddress": address, "hardwareDriverPath": { "type": "hardwareDrivers", "id": driver }, "userName": req.user_name, "password": req.password });
    // Whatever Milestone says about it, never with the password: also not the factory one.
    let result = match client.call_once(Method::POST, &format!("recordingServers/{recorder}?task=AddHardware"), body).await {
        Ok(started) => follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(300), "Adding the hardware", (&who, &address)).await.map_err(|e| hushed(e, &req.password)),
        Err(e) if e.status == Some(404) => Err(not_found("This recording server")),
        Err(e) => Err(hush(e, &req.password)),
    };
    let id = result.as_ref().ok().and_then(|r| r["path"]["id"].as_str().filter(|_| r["path"]["type"] == "hardware")).and_then(|id| guid(id, "").ok());
    let made = result.and_then(|_| id.ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "Milestone did not say which hardware it created. Look in Management Client.")));
    note(&app, &who, "Hardware added", &format!("{address} as {}", if req.user_name.is_empty() { "nobody" } else { &req.user_name }), &made);
    app.conn.invalidate();
    let id = made?;
    // The hardware is there; should it not let itself be read now, the page gets it without devices.
    let hw = hardware_with_devices(&client, &id).await.unwrap_or(Value::Null);
    Ok(Json(json!({ "ok": true, "id": id, "name": hw["name"], "devices": devices_view(&hw) })))
}

// ---------- check a device before it is added (5.11)

/// A check has this computer connect to a typed address and try a typed login.
const CHECKS_A_MINUTE: u32 = 10;

/// Only who may add hardware to this recording server, one they can read, has this computer reach out for them.
/// Nothing goes to the device before this has said yes; what Milestone cannot say is a no.
async fn may_check(me: &Me, recorder: &str) -> Result<(), ApiError> {
    not_too_often(&me.user, "device checks", CHECKS_A_MINUTE)?;
    let recorder = guid(recorder, "This recording server")?;
    me.client.call(Method::GET, &format!("recordingServers/{recorder}"), None).await.map_err(gone("This recording server"))?;
    if !me.admin && !me.client.may_add_hardware(&recorder).await? {
        return Err(fail(StatusCode::FORBIDDEN, "Milestone does not allow you to add hardware to this recording server."));
    }
    Ok(())
}

/// One line for a check: where to and how it ended, never the path, the query, the user or the password.
fn checked(kind: &str, host: &str, port: u16, report: &Value, since: Instant, who: &str) {
    crate::info!("device check kind={kind} host={host} port={port} outcome={} ms={} {}", report["summary"]["state"].as_str().unwrap_or(""), since.elapsed().as_millis(), crate::log::kv("user", who));
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RtspAsked {
    url: String,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
}

/// `POST /api/recorders/{id}/check/rtsp`: what an RTSP source sends, before it is added (rtspcheck.rs). Writes nothing.
pub async fn check_rtsp(Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(recorder): Path<String>, Json(req): Json<RtspAsked>) -> R {
    let target = rtspcheck::Target::parse(&req.url).map_err(bad)?;
    let login = rtspcheck::Login { user: &req.user_name, password: &req.password };
    rtspcheck::login_ok(login).map_err(bad)?;
    may_check(&me, &recorder).await?;
    let since = Instant::now();
    let until = tokio::time::Instant::now() + rtspcheck::WHOLE_WITHIN;
    let report = rtspcheck::check(&target, login, true, until).await.json(&target);
    checked("rtsp", &target.host, target.port, &report, since, &who);
    Ok(Json(report))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnvifAsked {
    /// A host, or "https://host" for a secure one.
    address: String,
    port: Option<i64>,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
}

/// `POST /api/recorders/{id}/check/onvif`: what an ONVIF device offers, before it is added (onvifcheck.rs). Writes nothing.
pub async fn check_onvif(Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(recorder): Path<String>, Json(req): Json<OnvifAsked>) -> R {
    let target = onvifcheck::Target::parse(&req.address, req.port).map_err(bad)?;
    let login = rtspcheck::Login { user: &req.user_name, password: &req.password };
    rtspcheck::login_ok(login).map_err(bad)?;
    may_check(&me, &recorder).await?;
    let since = Instant::now();
    let until = tokio::time::Instant::now() + rtspcheck::WHOLE_WITHIN;
    let report = onvifcheck::check(&target, login, until).await;
    checked("onvif", &target.host, target.port, &report, since, &who);
    Ok(Json(report))
}

pub async fn hardware_devices(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "This hardware")?;
    let client = me.client.clone();
    let hw = hardware_with_devices(&client, &id).await.map_err(gone("This hardware"))?;
    Ok(Json(json!({ "devices": devices_view(&hw) })))
}

/// The kind as the generic editing knows it: what of it may be changed.
pub(super) fn edited(name: &str) -> Result<&'static Kind, ApiError> {
    Ok(match name {
        "cameras" => &CAMERA_AS_DEVICE,
        "microphones" => &MICROPHONE,
        "speakers" => &SPEAKER,
        "metadata" => &METADATA,
        "inputs" => &INPUT,
        "outputs" => &OUTPUT,
        _ => return Err(not_found("This kind of device")),
    })
}

/// `GET /api/devices/{kind}/{id}`: one device with its parts, for its page. A camera has a route of its own.
pub async fn device(Extension(me): Extension<Me>, Path((k, id)): Path<(String, String)>) -> R {
    let kind = edited(&k)?;
    if kind.parts.is_empty() {
        return Err(not_found("This page"));
    }
    let id = guid(&id, kind.this)?;
    let mut details = me.client.device_details(kind.resource, &id, kind.parts).await.map_err(gone(kind.this))?;
    if kind.resource == OUTPUT.resource {
        // Not known is null: the page then offers it, and the press is checked again.
        details["maySwitch"] = json!(me.client.may_switch(&id).await.ok());
    }
    Ok(Json(details))
}

const PACKETS_A_MINUTE: u32 = 60;
const NO_METADATA: &str = "Milestone does not allow you to play the recordings of this metadata device.";
const NO_METADATA_LINE: &str = "Milestone does not allow you to look up where this metadata device recorded.";

#[derive(Deserialize)]
pub struct MetadataSpan {
    /// How far back from now: at most 3 days.
    hours: Option<u32>,
    /// Packets recorded before this time (ms); the newest without it.
    before: Option<i64>,
}

impl MetadataSpan {
    fn hours(&self) -> i64 {
        i64::from(self.hours.unwrap_or(24).clamp(1, 72))
    }
}

/// The id of a metadata device whose recordings this user may play. When Milestone does not answer about the
/// right, the recording server decides by the user's own token.
pub(super) async fn playable_metadata(me: &Me, id: &str, sequences: bool) -> Result<String, ApiError> {
    let id = guid(id, METADATA.this)?;
    if me.client.may_play_metadata(&id, sequences).await.is_ok_and(|may| !may) {
        return Err(fail(StatusCode::FORBIDDEN, if sequences { NO_METADATA_LINE } else { NO_METADATA }));
    }
    Ok(id)
}

/// `GET /api/devices/metadata/{id}/packets?hours=24&before=ms`: what the device recorded, 50 packets newest first
/// (metadata.rs), with the user's own token.
pub async fn metadata_packets(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Query(span): Query<MetadataSpan>) -> R {
    not_too_often(&me.user, "metadata packets", PACKETS_A_MINUTE)?;
    let id = playable_metadata(&me, &id, false).await?;
    let _seat = crate::metadata::Seat::take(&me.user).ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))?;
    let now = chrono::Utc::now().timestamp_millis();
    // The clock of a recording server may be a little ahead.
    let newest = now + 3_600_000;
    let page = crate::metadata::page(&app.live, &super::presets::token_of(&me), &id, span.before.unwrap_or(newest).clamp(1, newest), now - span.hours() * 3_600_000).await;
    page.map(Json).map_err(|text| fail(StatusCode::BAD_GATEWAY, crate::log::without_os_error(&text)))
}

/// `GET /api/devices/metadata/{id}/recorded?hours=24`: where the device recorded, as 600 marks up to now.
pub async fn metadata_recorded(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Query(span): Query<MetadataSpan>) -> R {
    const MARKS: u32 = 600;
    not_too_often(&me.user, "metadata line", PACKETS_A_MINUTE)?;
    let id = playable_metadata(&me, &id, true).await?;
    let failed = |text: String| fail(StatusCode::BAD_GATEWAY, crate::log::without_os_error(&text));
    let place = app.live.place_of("metadata", &id).await.map_err(|(_, text)| failed(text))?;
    let interval = span.hours() * 3_600_000 / i64::from(MARKS);
    let begin = chrono::Utc::now().timestamp_millis() - interval * i64::from(MARKS);
    let line = app.recorders.timeline(&place.recorder, &super::presets::token_of(&me), &id, begin, interval, MARKS).await.map_err(failed)?;
    Ok(Json(json!({ "begin": begin, "interval": interval, "recorded": line.recorded })))
}

/// How often one user may switch outputs in a minute.
const SWITCHES_A_MINUTE: u32 = 30;
const NO_SWITCH: &str = "Milestone does not allow you to switch this output.";

#[derive(Deserialize)]
pub struct Switching {
    #[serde(rename = "do")]
    what: String,
}

/// `POST /api/devices/outputs/{id}/switch`: activates, deactivates or triggers an output now, with the
/// user's own login. Something in the world moves: sent once, whatever comes of it, and only when
/// Milestone says that this user may.
pub async fn switch_output(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Switching>) -> R {
    let (task, action, did) = match asked.what.as_str() {
        "activate" => ("Activate", "Output activated", "activated"),
        "deactivate" => ("Deactivate", "Output deactivated", "deactivated"),
        "trigger" => ("Trigger", "Output triggered", "triggered"),
        _ => return Err(bad("An output is activated, deactivated or triggered.")),
    };
    let id = guid(&id, OUTPUT.this)?;
    not_too_often(&me.user, "outputs switched", SWITCHES_A_MINUTE)?;
    let output = me.client.item(OUTPUT.resource, &id).await.map_err(gone(OUTPUT.this))?;
    let name = output["name"].as_str().unwrap_or(&id).to_string();
    let result = async {
        if output["enabled"] != true {
            return Err(conflict("This output is disabled."));
        }
        if !me.client.may_switch(&id).await.map_err(refused)? {
            return Err(fail(StatusCode::FORBIDDEN, NO_SWITCH));
        }
        let service = app.conn.client();
        switch_now(&app.store, &me.client, service.as_deref(), &id, task, did, Duration::from_secs(30), (&me.user, &name)).await
    }
    .await;
    note(&app, &me.user, action, &name, &result);
    result?;
    Ok(Json(json!({ "ok": true, "name": name })))
}

/// Switches an output, sent once, and follows the task when Milestone starts one: what the route
/// does with the user's own login, and a rule of XRules with the service's. `did` is "activated"
/// or the like, `by` who asked for it and the output's name.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn switch_now(store: &Store, client: &Milestone, service: Option<&Milestone>, id: &str, task: &str, did: &str, limit: Duration, by: (&str, &str)) -> Result<(), ApiError> {
    match client.change_once(Method::POST, &format!("outputs/{id}?task={task}"), json!({})).await {
        Ok(started) => follow(store, client, service, &started, limit, "Switching the output", by).await.map(|_| ()),
        // No answer, or one of something in between: it may have got through. Never sent again.
        Err(e) if e.retry_in().is_none() && e.status.is_none_or(|status| status >= 500) => Err(unknown(format!("Milestone did not say whether the output was {did}. Look at it before you try again."), "unknown")),
        Err(e) => Err(lost(OUTPUT.this)(e)),
    }
}

/// `PUT /api/devices/{kind}/{id}`: the properties of a device of any kind that may be changed here.
pub async fn update_device(State(app): State<App>, Extension(me): Extension<Me>, Path((k, id)): Path<(String, String)>, Json(asked): Json<Value>) -> R {
    change_item(&app, &me, edited(&k)?, &id, &asked).await
}

/// `PUT /api/devices/{kind}/{id}/{part}`: values in one part of a device (not of a camera).
pub async fn update_device_part(State(app): State<App>, Extension(me): Extension<Me>, Path((k, id, part)): Path<(String, String, String)>, Json(changes): Json<Value>) -> R {
    let kind = edited(&k)?;
    // 2026 R2 marks the related cameras of these kinds as not settable: they are related on the camera.
    if changes.get("related").is_some() {
        return Err(bad("The related cameras are set on the camera."));
    }
    let id = guid(&id, kind.this)?;
    let before = me.client.item(kind.resource, &id).await.map_err(gone(kind.this))?;
    let name = before["name"].as_str().map(String::from);
    change_part(&app, &me, kind, &id, &part, changes, name).await
}

/// Removes a hardware with all its devices. Their recordings can no longer be reached. The page
/// asks before it sends this, naming the hardware and what goes with it.
pub async fn remove_hardware(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, body: axum::body::Bytes) -> R {
    let id = guid(&id, "This hardware")?;
    let client = me.client.clone();
    let before = client.call(Method::GET, &format!("hardware/{id}"), None).await.map_err(|e| if e.status == Some(404) { not_found("This hardware") } else { e.into() })?;
    let name = before["data"]["name"].as_str().unwrap_or(&id).to_string();
    let detail = format!("{name} ({})", before["data"]["address"].as_str().unwrap_or(""));
    // Taken only with the name it has now (`{"name": …}`), as a recording server is: no slip and no script removes one.
    if !super::servers::named(&body, &name) {
        let refused = bad("This is not the name of the hardware. Nothing was removed.");
        note_refused(&app, &who, "Hardware removed", &detail, &refused);
        return Err(refused);
    }
    // A removal is sent once: a second one would find nothing and call the first a failure.
    let result = match client.call(Method::DELETE, &format!("hardware/{id}"), None).await {
        Ok(started) => follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(300), "Removing the hardware", (&who, &name)).await.map(|_| ()),
        Err(e) => Err(lost("This hardware")(e)),
    };
    note(&app, &who, "Hardware removed", &detail, &result);
    app.conn.invalidate();
    result?;
    done()
}

// ---------- what Management Client's menu of a hardware has beyond name, enabled and removing

/// Which of the tasks Milestone offers for this hardware: not every hardware can be updated.
pub async fn hardware_actions(Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "This hardware")?;
    let node = me.client.call(Method::GET, &format!("hardware/{id}?tasks"), None).await.map_err(|e| if e.status == Some(404) { not_found("This hardware") } else { e.into() })?;
    let has = |task: &str| node["tasks"].as_array().is_some_and(|a| a.iter().any(|t| t["id"] == task));
    Ok(Json(json!({ "update": has("UpdateHardware"), "move": has("MoveHardware"), "replace": has("ReplaceHardware") })))
}

/// The name of a hardware for the record of what was done to it.
async fn hardware_name(client: &Milestone, id: &str) -> Result<String, ApiError> {
    let before = client.call(Method::GET, &format!("hardware/{id}"), None).await.map_err(|e| if e.status == Some(404) { not_found("This hardware") } else { e.into() })?;
    Ok(before["data"]["name"].as_str().unwrap_or(id).to_string())
}

/// "Update hardware": Milestone reads the device again and brings its devices and settings in line.
pub async fn update_hardware_data(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = guid(&id, "This hardware")?;
    let client = me.client.clone();
    let name = hardware_name(&client, &id).await?;
    let result = match client.call_once(Method::POST, &format!("hardware/{id}?task=UpdateHardware"), json!({})).await {
        Ok(started) => follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(300), "Updating the hardware", (&who, &name)).await.map(|_| ()),
        Err(e) => Err(lost("This hardware")(e)),
    };
    note(&app, &who, "Hardware updated", &name, &result);
    app.conn.invalidate();
    result?;
    done()
}

#[derive(Deserialize)]
pub struct MoveAsked {
    recorder: String,
}

/// Moves a hardware to another recording server. What it recorded stays on the old one.
///
/// UNTESTED: this could not be tried, the test system has one recording server. How Milestone
/// wants the destination named ("destinationRecordingServer": "RecordingServer[ID]") is a guess
/// from its configuration API. Whatever it answers, a refusal is never written down as done:
/// `follow` takes only "Success" or "Completed" for it, in a task and in an answer without one.
pub async fn move_hardware(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(req): Json<MoveAsked>) -> R {
    let id = guid(&id, "This hardware")?;
    let to = guid(&req.recorder, "This recording server")?;
    let client = me.client.clone();
    let name = hardware_name(&client, &id).await?;
    let target = client.call(Method::GET, &format!("recordingServers/{to}"), None).await.map_err(|e| if e.status == Some(404) { not_found("This recording server") } else { e.into() })?;
    // Milestone names the destination as its configuration does (not measured: this needs two recording servers).
    let result = match client.call_once(Method::POST, &format!("hardware/{id}?task=MoveHardware"), json!({ "destinationRecordingServer": format!("RecordingServer[{}]", to.to_uppercase()) })).await {
        Ok(started) => follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(600), "Moving the hardware", (&who, &name)).await.map(|_| ()),
        Err(e) => Err(lost("This hardware")(e)),
    };
    note(&app, &who, "Hardware moved", &format!("{name} to {}", target["data"]["name"].as_str().unwrap_or(&to)), &result);
    app.conn.invalidate();
    result?;
    done()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceAsked {
    /// The host alone: an IP address or a name.
    address: String,
    port: u16,
    #[serde(default)]
    use_https: bool,
    #[serde(default = "https_port")]
    https_port: u16,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    password: String,
    /// The number of the driver.
    driver: u32,
    #[serde(default)]
    allow_deleting_disabled_devices: bool,
}

fn https_port() -> u16 {
    443
}

/// A host name or an IP address and nothing else.
fn host(text: &str) -> Option<String> {
    let t = text.trim();
    let ok = !t.is_empty() && t.len() <= 253 && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']')) && (t.contains(':') || host_ok(t));
    ok.then(|| t.to_string())
}

/// "Replace hardware": another device, or the same one with another driver, takes the place of
/// this hardware and keeps its devices and their recordings. Devices the new one has no channel for go.
pub async fn replace_hardware(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(req): Json<ReplaceAsked>) -> R {
    let id = guid(&id, "This hardware")?;
    let address = host(&req.address).ok_or_else(|| bad("The address must be a host name or an IP address, without http:// and without a port."))?;
    if req.port == 0 || req.https_port == 0 {
        return Err(bad("A port is a number from 1 to 65535."));
    }
    // Milestone sets the replacement up with this login and gives the old password to nobody.
    if req.password.is_empty() {
        return Err(bad("Type the password of the device: Milestone does not give out the one it has, and the replacement is set up with it."));
    }
    let client = me.client.clone();
    let name = hardware_name(&client, &id).await?;
    let body = json!({ "address": address, "port": req.port, "useHttps": req.use_https, "httpsPort": req.https_port, "userName": req.user_name, "password": req.password,
        "driver": req.driver.to_string(), "customDriverData": "", "allowDeletingDisabledDevices": req.allow_deleting_disabled_devices });
    let result = match client.call_once(Method::POST, &format!("hardware/{id}?task=ReplaceHardware"), body).await {
        Ok(started) => follow(&app.store, &client, app.conn.client().as_deref(), &started, Duration::from_secs(600), "Replacing the hardware", (&who, &name)).await.map(|_| ()).map_err(|e| hushed(e, &req.password)),
        Err(e) if e.status == Some(404) => Err(not_found("This hardware")),
        Err(e) => Err(hush(e, &req.password)),
    };
    note(&app, &who, "Hardware replaced", &format!("{name}: now {address} port {}, driver {}, as {}", if req.use_https { req.https_port } else { req.port }, req.driver, if req.user_name.is_empty() { "nobody" } else { &req.user_name }), &result);
    app.conn.invalidate();
    result?;
    done()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_of_the_recording_server_itself_is_told_from_a_camera() {
        let own = ["192.0.2.17".parse().unwrap(), "169.254.15.1".parse().unwrap(), "2001:db8::5".parse().unwrap()];
        for yes in ["http://169.254.15.1/", "http://192.0.2.17:580/", "https://[2001:db8::5]/"] {
            assert!(at_one_of(yes, &own), "{yes}");
        }
        for no in ["http://192.0.2.170/", "http://camera.example/", "", "169.254.15.1 x"] {
            assert!(!at_one_of(no, &own), "{no}");
        }
    }

    /// Milestone repeats a login in plain words too, where no line of the log could know it for one.
    #[test]
    fn why_a_task_failed_never_says_the_login_its_record_holds() {
        let ended = json!({ "state": "Error", "userName": "root", "password": "plain-word-7781", "errorText": "The device did not take plain-word-7781 for root." });
        assert_eq!(reason_without_secrets(&ended), reason(&ended).replace("plain-word-7781", "***"));
        assert!(reason_without_secrets(&ended).contains("did not take *** for root"), "{}", reason_without_secrets(&ended));
        let licence = json!({ "state": "Error", "userName": "owner@mail.example", "errorText": "My Milestone refused owner@mail.example." });
        assert_eq!(reason_without_secrets(&licence), "My Milestone refused ***.");
        // A login of My Milestone that is no address is taken out too, but only as a whole word.
        let short = json!({ "state": "Error", "taskType": "ActivateLicense", "userName": "ops", "errorText": "Activation stops: ops may not activate." });
        assert_eq!(reason_without_secrets(&short), "Activation stops: *** may not activate.");
        assert_eq!(without_word("ops, ops_x and (ops)", "ops"), "***, ops_x and (***)");
        assert_eq!(without_word("nothing", ""), "nothing");
    }

    #[test]
    fn the_devices_of_a_hardware_come_out_of_one_answer_and_a_missing_kind_is_empty() {
        // As 2026 R2 answers "hardware/{id}?includeChildren=cameras(id,name,enabled,channel),…&disabled".
        let hw = json!({ "id": "h", "name": "Door", "userName": "root",
            "cameras": [{ "enabled": false, "id": "c1", "name": "Door - Camera 1", "channel": 0 }, { "enabled": true, "id": "c2", "name": "Door - Camera 2", "channel": 1, "more": 1 }],
            "inputEvents": [{ "enabled": false, "id": "i1", "name": "Door - Input 1", "channel": 0 }], "outputs": [] });
        let view = devices_view(&hw);
        assert_eq!(view.as_object().unwrap().keys().collect::<Vec<_>>(), ["cameras", "microphones", "speakers", "metadata", "inputs", "outputs"]);
        assert_eq!(view["cameras"], json!([{ "id": "c1", "name": "Door - Camera 1", "enabled": false, "channel": 0 }, { "id": "c2", "name": "Door - Camera 2", "enabled": true, "channel": 1 }]));
        assert_eq!(view["inputs"][0]["id"], "i1");
        assert_eq!((view["microphones"].clone(), view["outputs"].clone()), (json!([]), json!([])));
        // A hardware that could not be read: every kind empty.
        assert!(devices_view(&Value::Null).as_object().unwrap().values().all(|list| list == &json!([])));
    }

    #[test]
    fn an_address_is_a_host_with_or_without_scheme_and_never_carries_a_login() {
        assert_eq!(hardware_address("192.0.2.20", false).as_deref(), Some("http://192.0.2.20"));
        assert_eq!(hardware_address(" 192.0.2.20:8080 ", true).as_deref(), Some("https://192.0.2.20:8080"));
        assert_eq!(hardware_address("https://cam.example/", false).as_deref(), Some("https://cam.example"));
        assert_eq!(hardware_address("192.0.2.200:65535", false).as_deref(), Some("http://192.0.2.200:65535"));
        assert_eq!(hardware_address("camera-7.example:8080", false).as_deref(), Some("http://camera-7.example:8080"));
        assert_eq!(hardware_address("[fe80::1]:8080", false).as_deref(), Some("http://[fe80::1]:8080"));
        for no in ["", "ftp://x", "http://user:pw@192.0.2.1", "http://192.0.2.1/?a=1", "192.0.2.1 x",
            // A port is 1 to 65535, and an address of numbers is four of them up to 255.
            "192.0.2.200:99999", "192.0.2.200:65536", "192.0.2.200:0", "192.0.2.200:", "192.0.2.200:80a", "999.1.1.1", "192.0.2.256", "10.0.0", "10.1", "1.2.3.4.5", "http://300.1.1.1:80/", "192.0.2.1#x"] {
            assert_eq!(hardware_address(no, false), None, "{no}");
        }
        assert!(host_ok("cam1") && host_ok("cam-1.example") && host_ok("192.0.2.20") && host_ok("10cams.example") && !host_ok("") && !host_ok("999.1.1.1") && !host_ok("cam.5"));
    }

    #[test]
    fn a_scan_tells_a_device_that_refused_the_login_from_nothing() {
        let driver = json!({ "type": "hardwareDrivers", "id": "6f7ca4f1-0a1c-4b6f-b0a9-7b1b6a0d3f11" });
        assert_eq!(scan_state(&json!({ "hardwareScanValidated": true, "hardwareDriverPath": driver })), "found");
        assert_eq!(scan_state(&json!({ "hardwareScanValidated": false, "hardwareDriverPath": driver })), "answered");
        assert_eq!(scan_state(&json!({ "hardwareScanValidated": false, "hardwareDriverPath": { "type": "hardwareDrivers", "id": "" } })), "nothing");
        assert_eq!(scan_state(&json!({ "hardwareScanValidated": false })), "nothing");
        assert_eq!(scan_state(&json!({})), "nothing");
        assert!(nothing_there("The scan failed: VMO60638: No driver for hardware found") && nothing_there("no driver for hardware found.") && !nothing_there("The scan failed: timeout"));
        // A scan without a field `last` is the last one: a plain call of the API is written down.
        let asked: ScanAsked = serde_json::from_value(json!({ "address": "192.0.2.1", "userName": "u" })).unwrap();
        assert!(asked.last && !asked.factory_login);
        assert!(!serde_json::from_value::<ScanAsked>(json!({ "address": "192.0.2.1", "last": false })).unwrap().last);
    }

    #[test]
    fn an_express_scan_gives_its_rows_without_a_password_and_keeps_the_login_that_fitted() {
        let driver = json!({ "type": "hardwareDrivers", "id": "6f7ca4f1-0a1c-4b6f-b0a9-7b1b6a0d3f11" });
        // Constructed after the fields a record of the task had on 2026 R2.
        let ended = json!({ "state": "Success", "task": [
            { "hardwareAddress": "http://198.51.100.71:80/", "userName": "admin", "password": "typed-pw", "hardwareScanValidated": true, "macAddress": "AABBCC000001", "macAddressExistsLocal": false, "macAddressExistsGlobal": true, "hardwareDriverPath": driver },
            { "hardwareAddress": "http://198.51.100.72:80/", "userName": "root", "password": "factory-pw", "hardwareScanValidated": true, "macAddress": "AABBCC000002", "macAddressExistsLocal": true, "macAddressExistsGlobal": true, "hardwareDriverPath": driver },
            { "hardwareAddress": "http://198.51.100.73:80/", "userName": "root", "password": "", "hardwareScanValidated": false, "macAddress": "", "hardwareDriverPath": driver },
            { "hardwareAddress": "", "userName": "x" } ] });
        let typed = Login { user_name: "admin".into(), password: "typed-pw".into() };
        let rows: Vec<Value> = express_rows(&ended).into_iter().map(|r| express_row("rx", r, &[&typed], &[])).collect();
        assert_eq!(rows.len(), 3, "a row without an address is none");
        assert!(!rows.iter().any(|r| r.to_string().contains("-pw") || r.get("password").is_some()), "never a password: {rows:?}");
        assert_eq!((&rows[0]["found"], &rows[0]["factoryLogin"], &rows[0]["kept"], &rows[0]["onAnotherRecorder"], &rows[0]["mac"]), (&json!(true), &json!(false), &json!(true), &json!(true), &json!("AABBCC000001")));
        assert_eq!((&rows[1]["found"], &rows[1]["factoryLogin"], &rows[1]["onThisRecorder"], &rows[1]["onAnotherRecorder"]), (&json!(true), &json!(true), &json!(true), &json!(false)));
        assert_eq!((&rows[2]["found"], &rows[2]["answered"], &rows[2]["kept"]), (&json!(false), &json!(true), &json!(false)), "a device that refused the login is not to be added");
        // The login that fitted waits in the service for the add, under the address Milestone gave, and is used once.
        assert_eq!(take_factory("rx", "http://198.51.100.71"), Some(("admin".into(), "typed-pw".into())));
        assert_eq!(take_factory("rx", "http://198.51.100.72:80"), Some(("root".into(), "factory-pw".into())));
        assert_eq!(take_factory("rx", "http://198.51.100.73"), None);
        assert!(express_rows(&json!({ "state": "Success" })).is_empty());
        // Up to three logins, a factory login or both; the body of the request names none that was not typed.
        let asked: ExpressAsked = serde_json::from_value(json!({ "logins": [{ "userName": "a", "password": "b" }], "factoryLogin": true })).unwrap();
        assert!(asked.factory_login && !asked.https && asked.logins[0].user_name == "a");
    }

    #[test]
    fn a_group_is_shown_with_its_groups_and_devices_by_name() {
        let g = json!({ "id": "g", "name": "A", "builtIn": false, "cameraGroups": [{ "id": "c2", "name": "b" }, { "id": "c1", "name": "A1" }], "cameras": [{ "id": "2", "name": "Z", "enabled": true }, { "id": "1", "name": "a", "enabled": false }] });
        let v = group_view(&g, "cameraGroups", "cameras");
        assert_eq!(v["groups"][0]["name"], "A1");
        assert_eq!(v["devices"][0]["name"], "a");
        assert_eq!(v["devices"][0]["enabled"], false);
    }

    #[test]
    fn a_factory_login_is_kept_for_its_address_until_it_was_used() {
        keep_factory("r1", &["http://198.51.100.99"], "root", "first");
        keep_factory("r1", &["http://198.51.100.99", "http://198.51.100.99:80/"], "root", "second");
        assert_eq!(take_factory("r2", "http://198.51.100.99"), None);
        assert_eq!(take_factory("r1", "http://198.51.100.99"), Some(("root".into(), "second".into())));
        assert_eq!(take_factory("r1", "http://198.51.100.99"), None, "used once");
        // Found under the address that was asked for and under the one Milestone made of it, however written.
        keep_factory("r1", &["http://Cam-7.example:8080", "http://198.51.100.97:8080/"], "admin", "pw");
        assert_eq!(take_factory("r1", "HTTP://198.51.100.97:8080"), Some(("admin".into(), "pw".into())));
        keep_factory("r1", &["https://198.51.100.98", ""], "admin", "pw");
        assert_eq!(take_factory("r1", "http://198.51.100.98"), None, "another scheme is another address");
        assert_eq!(take_factory("r1", "https://198.51.100.98:443/"), Some(("admin".into(), "pw".into())));
        assert_eq!((address_key("http://CAM"), address_key("http://cam:80/"), address_key("https://cam/")), ("http://cam:80".into(), "http://cam:80".into(), "https://cam:443".into()));
        // Never more than the cap, and nothing that is too old.
        for n in 0..FACTORY_MOST + 20 {
            keep_factory("cap", &[&format!("http://10.8.{}.{}", n / 250, n % 250 + 1)], "u", "p");
        }
        assert!(FACTORY.lock().unwrap().len() <= FACTORY_MOST);
        assert_eq!(take_factory("cap", "http://10.8.0.1"), None, "the oldest went");
        assert!(FACTORY.lock().unwrap().iter().any(|k| k.recorder == "cap" && k.addresses.contains(&address_key(&format!("http://10.8.{}.{}", (FACTORY_MOST + 19) / 250, (FACTORY_MOST + 19) % 250 + 1)))), "the newest is there");
        // The timer, at a time of its own: just before the half hour is over they stay, after it they go.
        let kept = || FACTORY.lock().unwrap().iter().filter(|k| k.recorder == "cap").count();
        let before = kept();
        assert!(before > 0);
        purge_factory(Instant::now() + FACTORY_KEPT - Duration::from_secs(60));
        assert_eq!(kept(), before);
        purge_factory(Instant::now() + FACTORY_KEPT + Duration::from_secs(1));
        assert_eq!(kept(), 0);
    }

    #[test]
    fn the_address_of_a_replacement_is_a_host_alone() {
        assert_eq!(host(" 192.0.2.20 ").as_deref(), Some("192.0.2.20"));
        assert_eq!(host("cam-1.example").as_deref(), Some("cam-1.example"));
        for no in ["", "http://192.0.2.1", "192.0.2.1/x", "a b", "x?y=1", "999.1.1.1", "10.0.0"] {
            assert_eq!(host(no), None, "{no}");
        }
    }

    use crate::models::ConnectionSettings;
    use crate::recorders::tests::{stand_in, temp_store};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn client(base: &str) -> Milestone {
        Milestone::new(&ConnectionSettings { server_url: base.into(), username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap()
    }

    fn said<T>(result: &Result<T, ApiError>) -> String {
        result.as_ref().err().map(|e| e.1["error"].as_str().unwrap_or("").to_string()).unwrap_or_default()
    }

    #[tokio::test]
    async fn an_answer_without_a_task_is_done_only_when_it_says_so() {
        // Nothing is asked: an answer without a task is all there is.
        let (store, nobody) = (temp_store("direct"), client("http://127.0.0.1:9"));
        let limit = Duration::from_secs(1);
        let by = ("admin", "Door north");
        let refused = follow(&store, &nobody, Some(&nobody), &json!({ "result": { "state": "Error", "errorText": "The recording server is not known" } }), limit, "Moving the hardware", by).await;
        assert_eq!((refused.as_ref().err().map(|e| e.0), said(&refused).as_str()), (Some(StatusCode::BAD_REQUEST), "Moving the hardware failed: The recording server is not known"));
        assert_eq!(outcome(&refused), "failed", "a refusal is a failure, not an unknown outcome");
        assert_eq!(said(&follow(&store, &nobody, Some(&nobody), &json!({ "state": "Failed" }), limit, "The scan", by).await), "The scan failed: Milestone gave no reason");
        // A task whose id could change the request is not followed, and so not done either.
        assert!(follow(&store, &nobody, Some(&nobody), &json!({ "result": { "state": "Idle", "path": { "type": "tasks", "id": "1/../../roles" } } }), limit, "x", by).await.is_err());
        for fine in [json!({}), json!({ "result": { "state": "Success", "password": "pw", "path": { "type": "hardware", "id": "h" } } }), json!({ "result": { "state": "Completed" } })] {
            let done = follow(&store, &nobody, Some(&nobody), &fine, limit, "x", by).await;
            assert!(done.as_ref().is_ok_and(|v| v.get("password").is_none()), "{fine}");
        }
        assert!(store.open_tasks().is_empty());
    }

    #[tokio::test]
    async fn a_task_is_followed_over_an_answer_that_did_not_come_and_cleaned_up() {
        let (polls, cleaned) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (p, c) = (polls.clone(), cleaned.clone());
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if line.starts_with("POST /api/rest/v1/tasks/t-1?task=TaskCleanup") {
                c.fetch_add(1, Ordering::SeqCst);
                (200, "{\"result\":{\"state\":\"Success\"}}".into())
            } else if line.starts_with("GET /api/rest/v1/tasks/t-1 ") {
                match p.fetch_add(1, Ordering::SeqCst) {
                    0 => (400, "not now".into()),
                    1 => (200, "{\"data\":{\"state\":\"InProgress\"}}".into()),
                    _ => (200, "{\"data\":{\"state\":\"Success\",\"userName\":\"root\",\"password\":\"factory\",\"path\":{\"type\":\"hardware\",\"id\":\"h\"}}}".into()),
                }
            } else {
                (404, String::new())
            }
        });
        let (store, client) = (temp_store("follow"), client(&base));
        let started = json!({ "result": { "state": "Idle", "path": { "type": "tasks", "id": "t-1" } } });
        let ended = follow(&store, &client, Some(&client), &started, Duration::from_secs(20), "Adding the hardware", ("admin", "http://192.0.2.5")).await.unwrap_or_else(|e| panic!("one answer that did not come is not the end: {:?}", e.1));
        assert_eq!(ended, json!({ "state": "Success", "userName": "root", "path": { "type": "hardware", "id": "h" } }), "and never with the password");
        assert_eq!((polls.load(Ordering::SeqCst), cleaned.load(Ordering::SeqCst)), (3, 1));
        assert!(store.open_tasks().is_empty(), "cleaned up and crossed out");
        // Inside the service the login stays in it, and a task that failed says why.
        polls.store(2, Ordering::SeqCst);
        assert_eq!(follow_whole(&store, &client, Some(&client), &started, Duration::from_secs(20), "x", ("", ""), poll_pause).await.ok().unwrap()["password"], "factory");
    }

    #[tokio::test]
    async fn a_task_that_does_not_end_in_time_has_an_unknown_outcome_and_is_cleaned_up_later() {
        let (ended, cleaned) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (e, c) = (ended.clone(), cleaned.clone());
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if line.starts_with("POST /api/rest/v1/tasks/t-2?task=TaskCleanup") {
                c.fetch_add(1, Ordering::SeqCst);
                (200, "{\"result\":{\"state\":\"Success\"}}".into())
            } else if line.starts_with("GET /api/rest/v1/tasks/t-2 ") {
                (200, if e.load(Ordering::SeqCst) == 0 { "{\"data\":{\"state\":\"InProgress\"}}".into() } else { "{\"data\":{\"state\":\"Error\",\"password\":\"s3cret!\",\"errorText\":\"The device refused root with s3cret!\"}}".into() })
            } else {
                (404, String::new()) // also every task nobody knows
            }
        });
        let (store, client) = (temp_store("timeout"), client(&base));
        let result = follow(&store, &client, Some(&client), &json!({ "result": { "path": { "type": "tasks", "id": "t-2" } } }), Duration::from_secs(1), "Replacing the hardware", ("admin", "Door north")).await;
        assert_eq!(result.as_ref().err().map(|e| e.0), Some(StatusCode::GATEWAY_TIMEOUT));
        assert_eq!(said(&result), "Replacing the hardware did not end in 1 seconds: the outcome is unknown. Look in Management Client before trying again.");
        assert_eq!(outcome(&result), "outcome unknown");
        assert!(still_at_it(&result) && !said(&result).contains("failed"));
        assert_eq!(store.open_tasks().iter().map(|t| (t.id.as_str(), t.what.as_str(), t.server == base, t.user.as_str(), t.about.as_str())).collect::<Vec<_>>(), [("t-2", "Replacing the hardware", true, "admin", "Door north")], "written down for the timer");
        assert_eq!(cleaned.load(Ordering::SeqCst), 0, "a task that still runs is not cleaned up");
        let activity = || store.audit_page("Task ended", 0, 50).0.into_iter().rev().map(|a| (a.user, a.detail, a.success)).collect::<Vec<_>>();
        // The timer: one that still runs stays, one that ended is cleaned up, one Milestone no longer has is crossed out.
        store.task_opened("gone", "The scan", &base, "eve", "http://192.0.2.9");
        clean_left_tasks(&store, &client, chrono::Utc::now()).await;
        assert_eq!((store.open_tasks().len(), cleaned.load(Ordering::SeqCst)), (1, 0));
        assert_eq!(activity(), [("eve".to_string(), "The scan (http://192.0.2.9): Milestone no longer has the record of this task: how it ended stays unknown".to_string(), false)]);
        ended.store(1, Ordering::SeqCst);
        {
            let _someone = Followed::new("t-2");
            clean_left_tasks(&store, &client, chrono::Utc::now()).await;
            assert_eq!(store.open_tasks().len(), 1, "not while someone follows it");
        }
        // How it ended goes into Activity before the record is cleaned up, without the login the record holds.
        clean_left_tasks(&store, &client, chrono::Utc::now()).await;
        assert_eq!((store.open_tasks().len(), cleaned.load(Ordering::SeqCst)), (0, 1));
        assert_eq!(activity()[1], ("admin".to_string(), "Replacing the hardware (Door north): failed in the end (Error): The device refused root with ***".to_string(), false));
        assert_eq!(activity().len(), 2);
        // A record that is gone while it is followed: unknown as well, and nothing left to clean up.
        let gone = follow(&store, &client, Some(&client), &json!({ "result": { "path": { "type": "tasks", "id": "t-3" } } }), Duration::from_secs(5), "The scan", ("admin", "x")).await;
        assert!(outcome(&gone) == "outcome unknown" && !still_at_it(&gone) && store.open_tasks().is_empty(), "{}", said(&gone));
    }

    #[tokio::test]
    async fn the_timer_tells_how_a_left_task_ended_and_keeps_what_it_cannot_settle() {
        let (polls, cleanups) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (p, c) = (polls.clone(), cleanups.clone());
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            if line.contains("t-elsewhere") {
                p.fetch_add(1, Ordering::SeqCst);
            }
            match line.as_str() {
                l if l.starts_with("GET /api/rest/v1/tasks/t-ok ") => (200, "{\"data\":{\"state\":\"Success\",\"password\":\"pw\"}}".into()),
                l if l.starts_with("POST /api/rest/v1/tasks/t-ok?task=TaskCleanup") => {
                    // The record cannot be cleaned up the first time: the task stays, and is not told twice.
                    if c.fetch_add(1, Ordering::SeqCst) == 0 { (200, "{\"result\":{\"state\":\"Error\"}}".into()) } else { (200, "{\"result\":{\"state\":\"Success\"}}".into()) }
                }
                l if l.starts_with("GET /api/rest/v1/tasks/t-refused ") => (403, "{\"error\":{\"details\":[{\"errorText\":\"Forbidden\"}]}}".into()),
                l if l.starts_with("GET /api/rest/v1/tasks/t-away ") => (503, "down".into()),
                _ => (404, String::new()),
            }
        });
        let (store, client) = (temp_store("timer"), client(&base));
        let ids = || store.open_tasks().into_iter().map(|t| t.id).collect::<Vec<_>>();
        let now = chrono::Utc::now();
        let later = now + TASK_GIVEN_UP + chrono::Duration::hours(1);
        store.task_opened("t-ok", "Changing the storage", &base.to_uppercase(), "admin", "Gate: storage: A -> B, recordings moved too");
        store.task_opened("t-refused", "Updating the hardware", &base, "admin", "Door");
        // A task of another management server: its record is not here. Not asked about, and kept for a week.
        store.task_opened("t-elsewhere", "Changing the password", "https://old-server", "admin", "Door");
        // A task written down by an earlier version, without its server, belongs to the server of the connection.
        store.task_opened("t-old", "The scan", "", "", "");
        clean_left_tasks(&store, &client, now).await;
        assert_eq!(ids(), ["t-ok", "t-refused", "t-elsewhere"], "only the one Milestone no longer has is settled in the first round");
        let told = || store.audit_page("Task ended", 0, 50).0.into_iter().rev().map(|a| (a.user, a.detail, a.success)).collect::<Vec<_>>();
        assert_eq!(told(), [("admin".to_string(), "Changing the storage (Gate: storage: A -> B, recordings moved too): went well in the end".to_string(), true),
            (String::new(), "The scan: Milestone no longer has the record of this task: how it ended stays unknown".to_string(), false)]);
        assert_eq!((cleanups.load(Ordering::SeqCst), store.open_tasks()[0].told), (1, true));
        // The next round cleans up what ended, without a second entry.
        clean_left_tasks(&store, &client, now).await;
        assert_eq!((ids(), told().len(), cleanups.load(Ordering::SeqCst)), (vec!["t-refused".to_string(), "t-elsewhere".to_string()], 2, 2));
        // A week later: a refusal that never went away is given up, and so is the task of the other server,
        // which nothing here can clean up; a Milestone that is away is waited for however old the task is.
        store.task_opened("t-away", "Adding the hardware", &base, "admin", "http://192.0.2.5");
        clean_left_tasks(&store, &client, later).await;
        assert_eq!(ids(), ["t-away"]);
        assert!(crate::log::seen().iter().any(|l| l.contains("the record of task t-elsewhere") && l.contains("That server still holds the record")), "given up with a word on what stays behind");
        assert_eq!(polls.load(Ordering::SeqCst), 0, "the other server's task is never asked about here");
        assert!(!first_time("server t-elsewhere".into()) && !first_time("asked t-refused".into()), "warned about once, not every round");
    }

    #[tokio::test]
    async fn a_task_that_was_settled_while_the_timer_was_at_another_one_is_left_alone() {
        let store = temp_store("settled");
        let theirs = store.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            if line.contains("tasks/t-first ") {
                // Whoever followed the second one has told its end and cleaned it up meanwhile.
                theirs.task_told("t-second");
                theirs.task_closed("t-second");
                return (200, "{\"data\":{\"state\":\"InProgress\"}}".into());
            }
            (404, String::new())
        });
        let client = client(&base);
        store.task_opened("t-first", "The scan", &base, "admin", "Door");
        store.task_opened("t-second", "Adding the hardware", &base, "admin", "Gate");
        clean_left_tasks(&store, &client, chrono::Utc::now()).await;
        assert_eq!(store.audit_page("Task ended", 0, 50).1, 0);
    }

    #[tokio::test]
    async fn a_task_that_ended_while_it_was_followed_is_never_told_again_by_the_timer() {
        let cleanups = Arc::new(AtomicUsize::new(0));
        let c = cleanups.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if line.starts_with("POST /api/rest/v1/tasks/t-once?task=TaskCleanup") {
                // The record does not let itself be cleaned up the first time.
                if c.fetch_add(1, Ordering::SeqCst) == 0 { (200, "{\"result\":{\"state\":\"Error\"}}".into()) } else { (200, "{\"result\":{\"state\":\"Success\"}}".into()) }
            } else if line.starts_with("GET /api/rest/v1/tasks/t-once ") {
                (200, "{\"data\":{\"state\":\"Error\",\"errorText\":\"The device did not answer\"}}".into())
            } else {
                (404, String::new())
            }
        });
        let (store, client) = (temp_store("told-once"), client(&base));
        let result = follow(&store, &client, Some(&client), &json!({ "result": { "path": { "type": "tasks", "id": "t-once" } } }), Duration::from_secs(20), "Adding the hardware", ("admin", "http://192.0.2.6")).await;
        assert_eq!(said(&result), "Adding the hardware failed: The device did not answer", "whoever waited knows how it ended, and writes it down");
        assert_eq!(store.open_tasks().iter().map(|t| (t.id.as_str(), t.told)).collect::<Vec<_>>(), [("t-once", true)], "left for the timer, as told");
        clean_left_tasks(&store, &client, chrono::Utc::now()).await;
        assert_eq!((store.open_tasks().len(), cleanups.load(Ordering::SeqCst)), (0, 2));
        assert!(store.audit_page("Task ended", 0, 50).0.is_empty(), "no second entry in Activity for the same end");
    }

    #[tokio::test]
    async fn a_task_that_was_stopped_is_never_told_as_one_that_went_well() {
        let base = stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if line.contains("?task=TaskCleanup") {
                (200, "{\"result\":{\"state\":\"Success\"}}".into())
            } else {
                (200, "{\"data\":{\"state\":\"Completed\",\"progress\":0}}".into())
            }
        });
        let (store, client) = (temp_store("stopped"), client(&base));
        stopping_task("t-stopped", true);
        let started = json!({ "result": { "path": { "type": "tasks", "id": "t-stopped" } } });
        let go = || follow(&store, &client, Some(&client), &started, Duration::from_secs(20), "Retrieving the recordings", ("admin", "Gate"));
        assert_eq!(said(&go().await), "Retrieving the recordings was stopped.");
        assert!(go().await.is_ok(), "said once: the mark is gone");
        // One nobody follows any more, told by the timer.
        store.task_opened("t-left", "Retrieving the recordings", &base, "admin", "Gate");
        stopping_task("t-left", true);
        clean_left_tasks(&store, &client, chrono::Utc::now()).await;
        assert_eq!(store.audit_page("Task ended", 0, 50).0[0].detail, "Retrieving the recordings (Gate): was stopped");
    }

    #[test]
    fn a_list_in_a_request_has_an_end() {
        let said = |listed, most, what| at_most(listed, most, what).err().map(|e| (e.0, e.1["error"].as_str().unwrap_or("").to_string()));
        assert_eq!((said(0, LIST_AT_MOST, "devices"), said(500, LIST_AT_MOST, "devices")), (None, None));
        assert_eq!(said(501, LIST_AT_MOST, "devices"), Some((StatusCode::BAD_REQUEST, "At most 500 devices at once.".into())));
        assert_eq!((said(100, DRIVERS_AT_MOST, "drivers"), said(101, DRIVERS_AT_MOST, "drivers").map(|e| e.1)), (None, Some("At most 100 drivers at once.".into())));
        assert_eq!((said(3, LOGINS_AT_MOST, "logins"), said(4, LOGINS_AT_MOST, "logins").map(|e| e.1)), (None, Some("At most 3 logins at once.".into())));
    }

    #[test]
    fn what_milestone_said_never_repeats_the_password_and_only_a_full_group_is_called_full() {
        let refusal = |message: &str, status| MsError { message: message.into(), status: Some(status), bad_login: false };
        let quiet = hush(refusal("POST x failed (400): Property: Password - 's3cret!' is too short", 400), "s3cret!");
        assert_eq!(quiet.1["error"], "Milestone did not accept this: password - '***' is too short");
        let task = hushed(bad("Adding the hardware failed: could not log in as root with s3cret!"), "s3cret!");
        assert_eq!((task.0, &task.1["error"]), (StatusCode::BAD_REQUEST, &json!("Adding the hardware failed: could not log in as root with ***")));
        assert_eq!(hushed(bad("Adding the hardware failed: no"), "").1["error"], "Adding the hardware failed: no");
        assert_eq!(hushed(unknown("x did not end".into(), "running"), "end").1["outcome"], "running", "what else the answer says stays");
        assert!(not_empty(&refusal("DELETE cameraGroups/1 failed (400): VMO60187: The device group is not empty.", 400)));
        assert!(not_empty(&refusal("DELETE cameraGroups/1 failed (400): Group not empty", 400)));
        assert!(!not_empty(&refusal("DELETE cameraGroups/1 failed (400): The group is used by a rule", 400)));
        assert!(!not_empty(&refusal("DELETE cameraGroups/1 failed (500): not empty", 500)));
        assert_eq!((poll_pause(Duration::from_secs(1)), poll_pause(Duration::from_secs(11))), (Duration::from_millis(400), Duration::from_secs(1)));
    }

    #[test]
    fn only_ids_and_known_kinds_reach_a_request() {
        assert!(guid("555eee55-55e5-eE5e-e555-e5e5e55E5555", "x").is_ok());
        assert!(guid("555eee55-55e5-ee5e-e555-e5e5e55e5555/../roles", "x").is_err());
        // What "%3F" and "%23" in an address become before the id is looked at.
        for wrong in ["555eee55-55e5-ee5e-e555-e5e5e55e5555?task=TaskCleanup", "904bfb48-43b8-fc5d-b356-b4d6b51c02?9", "904bfb48-43b8-fc5d-b356-b4d6b51c02#a", "../../../904bfb48-43b8-fc5d-b356-b4d6b5", "", "555eee55-55e5-ee5e-e555-e5e5e55e5555 "] {
            assert!(guid(wrong, "x").is_err(), "{wrong:?}");
        }
        // The shape of an id, not only its length and its characters.
        for wrong in ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "------------------------------------", "904bfb484-3b8-fc5d-b356-b4d6b51c0293", "904bfb48-43b8-fc5d-b356-b4d6b51c029g", "23f0c0fb-f80b-c76e-086d_b4d6b51c0293", "{04bfb48-43b8-fc5d-b356-b4d6b51c029}", "904bfb4843b8-fc5d-b356-b4d6b51c0293-"] {
            assert!(!is_guid(wrong) && guid(wrong, "x").is_err(), "{wrong:?}");
        }
        assert!(is_guid("00000000-0000-0000-0000-000000000000"));
        assert_eq!(guid(&"a".repeat(36), "This group").err().map(|e| (e.0, e.1["error"].clone())), Some((StatusCode::NOT_FOUND, json!("This group no longer exists"))));
        assert!(name_of(Some(&"n".repeat(256)), "A device", super::super::NAME_AT_MOST).is_ok() && name_of(Some(&"n".repeat(257)), "A device", super::super::NAME_AT_MOST).is_err());
        assert!(name_of(Some(&"n".repeat(200)), "A group", GROUP_NAME_AT_MOST).is_ok() && name_of(Some(&"n".repeat(201)), "A group", GROUP_NAME_AT_MOST).is_err() && name_of(Some(" "), "A group", GROUP_NAME_AT_MOST).is_err());
        assert!(kind("cameras").is_ok());
        assert!(kind("roles").is_err());
    }
}
