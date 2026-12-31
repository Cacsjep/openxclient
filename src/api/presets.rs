//! PTZ presets of a camera, read and written with the signed-in user's own login.
//!
//! Measured on 2026 R2: `POST`, `PATCH` and `DELETE` of `cameras/<id>/ptzPresets` and its task
//! `DefaultPtzPreset` answer at once, without a task record. A changed preset keeps its id, so the
//! rules that name it keep it; one that is deleted is gone for them, and Milestone does not ask.
//! Its task `GetDevicePresets` takes over the presets stored in the camera, in two calls: the first
//! (`sessionDataId` 0) only fetches them, the second, with the id the first one gave, puts them in place
//! of those there. [D] Milestone's administrator guide and its staff on its forum; [U] never run here.

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::{follow, lost, unknown};
use super::events::{guid, used_by};
use super::viewing::{camera_id, may};
use super::{bad, conflict, done, fail, gone, name_of, not_found, not_too_often, note, shown, ApiError, App, Me, Who, NAME_AT_MOST, R};
use crate::milestone::MsError;
use crate::sysstatus::CamState;

const CHANGES_A_MINUTE: u32 = 60;
const READS_A_MINUTE: u32 = 120;
const DESCRIPTION_AT_MOST: usize = 1024;
/// How long each of the two calls that take over the presets of the camera may run.
const IMPORT_WITHIN: std::time::Duration = std::time::Duration::from_secs(60);

const NO_CHANGE: &str = "Milestone does not allow you to change the presets of this camera";

/// Where a camera stands: pan and tilt from -1 to 1, zoom from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Position {
    pan: f64,
    tilt: f64,
    zoom: f64,
}

/// What may be written; any other key is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    name: Option<String>,
    description: Option<String>,
    locked: Option<bool>,
    position: Option<Position>,
}

#[derive(Deserialize)]
pub struct Going {
    name: String,
}

/// What the user may do with the presets of this camera: send it to one, make and change them,
/// lock them. Nothing of a camera the user may not read.
pub(super) async fn rights(app: &App, me: &Me, camera: &str) -> Result<(String, [bool; 3]), ApiError> {
    let id = camera_id(camera)?;
    let seen = me.sees(app, false).await;
    if !may(&seen, &id, |s| &s.cameras) {
        return Err(not_found("This camera"));
    }
    let all = [may(&seen, &id, |s| &s.preset), may(&seen, &id, |s| &s.preset_edit), may(&seen, &id, |s| &s.preset_lock)];
    Ok((id, all))
}

/// For a change: the camera's id and name, and whether the user may lock.
async fn to_change(app: &App, me: &Me, camera: &str) -> Result<(String, String, bool), ApiError> {
    let (id, [_, edit, lock]) = rights(app, me, camera).await?;
    if !edit {
        return Err(fail(StatusCode::FORBIDDEN, NO_CHANGE));
    }
    not_too_often(&me.user, "PTZ preset changes", CHANGES_A_MINUTE)?;
    let item = me.client.item("cameras", &id).await.map_err(gone("This camera"))?;
    let name = item["name"].as_str().unwrap_or(&id).to_string();
    Ok((id, name, lock))
}

/// Why the presets or patrolling profiles of a camera were not read. Milestone answers such a reading of a camera
/// without PTZ with 400.
pub(super) fn unread(e: MsError) -> ApiError {
    if e.status == Some(400) { conflict("This camera has no PTZ.") } else { gone("This camera")(e) }
}

pub(super) async fn read(me: &Me, camera: &str) -> Result<Vec<Value>, ApiError> {
    let all = me.client.call(Method::GET, &format!("cameras/{camera}/ptzPresets"), None).await.map_err(unread)?;
    Ok(all["array"].as_array().cloned().unwrap_or_default())
}

pub(super) fn name(preset: &Value) -> &str {
    preset["name"].as_str().unwrap_or("")
}

pub(super) fn is(preset: &Value, id: &str) -> bool {
    preset["id"].as_str().is_some_and(|i| i.eq_ignore_ascii_case(id))
}

/// The preset that is to be changed. A locked one is for who may lock.
fn one<'a>(all: &'a [Value], id: &str, lock: bool) -> Result<&'a Value, ApiError> {
    let preset = all.iter().find(|p| is(p, id)).ok_or_else(|| not_found("This preset"))?;
    if preset["locked"] == true && !lock {
        return Err(fail(StatusCode::FORBIDDEN, "This preset is locked, and Milestone does not allow you to change locked presets"));
    }
    Ok(preset)
}

/// Going to a preset goes by its name, so a camera has each name once.
/// So with a patrolling profile (`what`), which the menu of the live picture tells by its name.
pub(super) fn named_twice(what: &str, all: &[Value], wanted: &str, not: &str) -> Result<(), ApiError> {
    if all.iter().any(|p| !is(p, not) && name(p).to_lowercase() == wanted.to_lowercase()) {
        return Err(conflict(format!("This camera has a {what} named “{wanted}” already.")));
    }
    Ok(())
}

pub(super) fn description_of(text: &str) -> Result<&str, ApiError> {
    let text = text.trim();
    if text.chars().count() > DESCRIPTION_AT_MOST || text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(bad(format!("A description has at most {DESCRIPTION_AT_MOST} characters.")));
    }
    Ok(text)
}

/// What is to be written, out of what was asked.
fn wanted(asked: Asked) -> Result<Map<String, Value>, ApiError> {
    let mut out = Map::new();
    if asked.name.is_some() {
        out.insert("name".into(), json!(name_of(asked.name.as_deref(), "A preset", NAME_AT_MOST)?));
    }
    if let Some(text) = asked.description {
        out.insert("description".into(), json!(description_of(&text)?));
    }
    if let Some(locked) = asked.locked {
        out.insert("locked".into(), json!(locked));
    }
    if let Some(p) = asked.position {
        if !(-1.0..=1.0).contains(&p.pan) || !(-1.0..=1.0).contains(&p.tilt) || !(0.0..=1.0).contains(&p.zoom) {
            return Err(bad("This is not a position of a camera"));
        }
        for (key, value) in [("pan", p.pan), ("tilt", p.tilt), ("zoom", p.zoom)] {
            out.insert(key.into(), json!(value));
        }
    }
    Ok(out)
}

/// `GET /api/presets/{camera}`: the presets by name, and what the user may do with them.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let (id, [go, edit, lock]) = rights(&app, &me, &camera).await?;
    not_too_often(&me.user, "PTZ presets", READS_A_MINUTE)?;
    let mut all = read(&me, &id).await?;
    all.sort_by(|a, b| crate::report::natural(name(a), name(b)));
    let items: Vec<Value> = all.iter().map(|p| json!({ "id": p["id"], "name": name(p), "description": p["description"].as_str().unwrap_or(""), "locked": p["locked"] == true, "default": p["defaultPreset"] == true, "device": p["devicePreset"] == true })).collect();
    Ok(Json(json!({ "items": items, "may": { "go": go, "edit": edit, "lock": edit && lock } })))
}

pub(super) fn token_of(me: &Me) -> crate::ptz::UserToken {
    let me = me.clone();
    std::sync::Arc::new(move |fresh| {
        let me = me.clone();
        Box::pin(async move { me.vms_token(fresh).await })
    })
}

/// `GET /api/presets/{camera}/position`: where the camera stands now. Asked for apart from the
/// write: a rule may drive the camera home while a name is typed.
pub async fn position(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let (id, [_, edit, _]) = rights(&app, &me, &camera).await?;
    if !edit {
        return Err(fail(StatusCode::FORBIDDEN, NO_CHANGE));
    }
    let (pan, tilt, zoom) = app.ptz.position(&me.user, &id, token_of(&me)).await.map_err(|(status, said)| fail(status, said))?;
    Ok(Json(json!({ "pan": pan, "tilt": tilt, "zoom": zoom })))
}

/// `POST /api/presets/{camera}/go`: sends the camera there, without a PTZ socket.
pub async fn go(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>, Json(asked): Json<Going>) -> R {
    let (id, [go, ..]) = rights(&app, &me, &camera).await?;
    if !go {
        return Err(fail(StatusCode::FORBIDDEN, crate::ptz::NO_PRESET));
    }
    let preset = name_of(Some(&asked.name), "A preset", NAME_AT_MOST)?;
    app.ptz.send_to(&me.user, &id, &preset, token_of(&me)).await.map_err(|(status, said)| fail(status, said))?;
    done()
}

/// What a change is written with, "locked" only by who may lock.
fn lockable(body: &Map<String, Value>, lock: bool) -> Result<(), ApiError> {
    if body.contains_key("locked") && !lock {
        return Err(fail(StatusCode::FORBIDDEN, "Milestone does not allow you to lock or unlock the presets of this camera"));
    }
    Ok(())
}

/// The changes as Activity says them: `name: "old" -> "new"`.
fn in_words(old: &Value, body: &Map<String, Value>) -> String {
    body.iter().map(|(key, new)| format!("{key}: {} -> {}", shown(&old[key]), shown(new))).collect::<Vec<_>>().join(", ")
}

/// `POST /api/presets/{camera}`: a new preset at the position given.
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(camera): Path<String>, Json(asked): Json<Asked>) -> R {
    if asked.position.is_none() {
        return Err(bad("A preset needs a position"));
    }
    let locks = asked.locked == Some(true);
    let body = wanted(Asked { name: Some(asked.name.unwrap_or_default()), description: Some(asked.description.unwrap_or_default()), locked: locks.then_some(true), ..asked })?;
    let (id, camera, lock) = to_change(&app, &me, &camera).await?;
    let preset = body["name"].as_str().unwrap_or("").to_string();
    let made = async {
        lockable(&body, lock)?;
        named_twice("preset", &read(&me, &id).await?, &preset, "")?;
        let mut body = body;
        body.insert("locked".into(), json!(locks));
        me.client.change_once(Method::POST, &format!("cameras/{id}/ptzPresets"), Value::Object(body)).await.map_err(lost("This camera"))
    }
    .await;
    note(&app, &who, "PTZ preset created", &format!("{camera}: {preset}{}", if locks { "; locked" } else { "" }), &made);
    let made = made?;
    super::forget_kept(me.client.base());
    Ok(Json(json!({ "ok": true, "id": made["result"]["id"], "name": preset })))
}

/// `PUT /api/presets/{camera}/{id}`: name, description, position, lock. Milestone changes a preset
/// in place, its id stays (a `PATCH` that its OpenAPI text does not list).
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, preset)): Path<(String, String)>, Json(asked): Json<Asked>) -> R {
    let preset = guid(&preset, "a preset")?;
    let mut body = wanted(asked)?;
    let (id, camera, lock) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {preset}");
    let result = async {
        let all = read(&me, &id).await?;
        let old = all.iter().find(|p| is(p, &preset)).ok_or_else(|| not_found("This preset"))?;
        body.retain(|key, new| old[key.as_str()] != *new);
        detail = format!("{camera}: {}{}", name(old), if body.is_empty() { String::new() } else { format!("; {}", in_words(old, &body)) });
        one(&all, &preset, lock)?;
        lockable(&body, lock)?;
        if old["devicePreset"] == true && ["pan", "tilt", "zoom"].iter().any(|k| body.contains_key(*k)) {
            return Err(conflict("This preset is stored in the camera. Change its position there, then take over the presets of the camera again."));
        }
        if body.is_empty() {
            return Ok(false);
        }
        if let Some(wanted) = body.get("name").and_then(Value::as_str) {
            named_twice("preset", &all, wanted, &preset)?;
        }
        me.client.change_once(Method::PATCH, &format!("cameras/{id}/ptzPresets/{preset}"), Value::Object(body)).await.map_err(lost("This preset"))?;
        Ok::<bool, ApiError>(true)
    }
    .await;
    if !matches!(result, Ok(false)) {
        note(&app, &who, "PTZ preset changed", &detail, &result);
        super::forget_kept(me.client.base());
    }
    result?;
    done()
}

/// `POST /api/presets/{camera}/{id}/default`: the one before is the default no longer.
pub async fn make_default(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, preset)): Path<(String, String)>) -> R {
    let preset = guid(&preset, "a preset")?;
    let (id, camera, lock) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {preset}");
    let result = async {
        let all = read(&me, &id).await?;
        detail = format!("{camera}: {}", name(one(&all, &preset, lock)?));
        let started = me.client.change_once(Method::POST, &format!("cameras/{id}/ptzPresets?task=DefaultPtzPreset"), json!({ "itemSelection": { "type": "ptzPresets", "id": preset } })).await.map_err(lost("This preset"))?;
        follow(&app.store, &me.client, app.conn.client().as_deref(), &started, std::time::Duration::from_secs(60), "Setting the default preset", (&who, &detail)).await
    }
    .await;
    note(&app, &who, "PTZ preset made the default", &detail, &result);
    result?;
    done()
}

/// `GET /api/presets/{camera}/{id}/usedby`: the patrolling profiles and rules that name it (`users` is null
/// when they could not be read), for the question before it is deleted.
pub async fn used(State(app): State<App>, Extension(me): Extension<Me>, Path((camera, preset)): Path<(String, String)>) -> R {
    let (id, _) = rights(&app, &me, &camera).await?;
    let preset = guid(&preset, "a preset")?;
    not_too_often(&me.user, "PTZ presets", READS_A_MINUTE)?;
    let ids = [preset];
    Ok(Json(json!({ "users": users_of(&me, &id, &ids).await })))
}

/// The patrolling profiles, rules and alarm definitions that name one of these presets; None when they could not be read.
async fn users_of(me: &Me, camera: &str, presets: &[String]) -> Option<Vec<Value>> {
    let (patrols, rules) = tokio::join!(super::patrols::that_use(me, camera, presets), used_by(me, presets));
    Some([patrols?, rules?].concat())
}

fn ids_of(all: &[Value]) -> Vec<String> {
    all.iter().filter_map(|p| p["id"].as_str().map(str::to_lowercase)).collect()
}

/// `GET /api/presets/{camera}/usedby`: how many presets there are and what names one of them, for the question
/// before they are replaced by those of the camera.
pub async fn all_used(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let (id, _) = rights(&app, &me, &camera).await?;
    not_too_often(&me.user, "PTZ presets", READS_A_MINUTE)?;
    let ids = ids_of(&read(&me, &id).await?);
    Ok(Json(json!({ "presets": ids.len(), "users": users_of(&me, &id, &ids).await })))
}

/// The id by which the fetched presets are put in place, out of what the first call ended with: a number, also
/// when it is written as text. Its spelling differs between Milestone's interfaces.
fn session_of(ended: &Value) -> Option<u64> {
    let (_, value) = ended.as_object()?.iter().find(|(key, _)| key.eq_ignore_ascii_case("sessionDataId"))?;
    value.as_u64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|id| *id != 0)
}

/// One of the two calls, sent once and followed to its end.
async fn device_presets(app: &App, me: &Me, id: &str, session: u64, what: &str, by: (&str, &str)) -> Result<Value, ApiError> {
    let path = format!("cameras/{id}/ptzPresets?task=GetDevicePresets");
    let started = me.client.change_once(Method::POST, &path, json!({ "sessionDataId": session })).await.map_err(|e| {
        // No answer to the call that replaces them, or one of something in between: it may have got through.
        if session != 0 && e.retry_in().is_none() && e.status.is_none_or(|status| status >= 500) {
            unknown("Milestone did not say whether it replaced the presets. Look at them before you try again.".into(), "unknown")
        } else {
            lost("This camera")(e)
        }
    })?;
    follow(&app.store, &me.client, app.conn.client().as_deref(), &started, IMPORT_WITHIN, what, by).await
}

/// `POST /api/presets/{camera}/import`: the presets stored in the camera take the place of those there. When they
/// cannot be fetched, nothing is replaced.
pub async fn import(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(camera): Path<String>) -> R {
    let (id, camera, lock) = to_change(&app, &me, &camera).await?;
    // Goes on to its end, with its entry, also when the page is closed meanwhile.
    crate::log::spawn(async move {
        let mut detail = camera.clone();
        let result = async {
            let old = read(&me, &id).await?;
            if !lock && old.iter().any(|p| p["locked"] == true) {
                return Err(fail(StatusCode::FORBIDDEN, "A preset of this camera is locked, and Milestone does not allow you to change locked presets"));
            }
            // [C] A task for a camera that is offline is taken all the same and then never ends (edge.rs).
            if let Some((state, why)) = app.sysstatus.not_running(&app.conn, &app.recorders, &id).await {
                return Err(conflict(if state == CamState::Offline { "This camera is offline.".into() } else { format!("This camera does not run: {why}.") }));
            }
            let users = users_of(&me, &id, &ids_of(&old)).await.unwrap_or_default();
            let fetched = device_presets(&app, &me, &id, 0, "Fetching the presets of the camera", (&who, &camera)).await?;
            let Some(session) = session_of(&fetched) else {
                return Err(fail(StatusCode::BAD_GATEWAY, "Milestone fetched the presets of the camera, but did not say how to take them over. Nothing was replaced."));
            };
            detail = format!("{camera}: {} replaced{}", old.len(), named_by(&users));
            device_presets(&app, &me, &id, session, "Taking over the presets of the camera", (&who, &detail)).await?;
            // They are taken over by now: a list that cannot be read is no failure.
            let count = read(&me, &id).await.ok().map(|now| now.len());
            if let Some(count) = count {
                detail = format!("{camera}: {count} taken over, {} replaced{}", old.len(), named_by(&users));
            }
            Ok(count)
        }
        .await;
        note(&app, &who, "PTZ presets taken over from the camera", &detail, &result);
        super::forget_kept(me.client.base());
        Ok(Json(json!({ "ok": true, "presets": result? })))
    })
    .await
    .unwrap_or_else(|_| Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "Taking over the presets of the camera broke off. Look at the presets before you try again.")))
}

/// “x”, “y”
fn quoted(things: &[Value]) -> String {
    things.iter().map(|t| format!("“{}”", name(t))).collect::<Vec<_>>().join(", ")
}

/// "; named by “x”, “y”", for the entry about a thing that was deleted.
pub(super) fn named_by(users: &[Value]) -> String {
    if users.is_empty() { String::new() } else { format!("; named by {}", quoted(users)) }
}

/// `DELETE /api/presets/{camera}/{id}`
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path((camera, preset)): Path<(String, String)>) -> R {
    let preset = guid(&preset, "a preset")?;
    let (id, camera, lock) = to_change(&app, &me, &camera).await?;
    let mut detail = format!("{camera}: {preset}");
    let result = async {
        let all = read(&me, &id).await?;
        detail = format!("{camera}: {}", name(one(&all, &preset, lock)?));
        // Milestone refuses this too, with the words "could not move the hardware".
        let patrols = super::patrols::that_use(&me, &id, std::slice::from_ref(&preset)).await.unwrap_or_default();
        if !patrols.is_empty() {
            return Err(conflict(format!("This preset is used by the patrolling profile {}. Take it out there first.", quoted(&patrols))));
        }
        detail += &named_by(&used_by(&me, std::slice::from_ref(&preset)).await.unwrap_or_default());
        me.client.call(Method::DELETE, &format!("cameras/{id}/ptzPresets/{preset}"), None).await.map_err(lost("This preset"))
    }
    .await;
    note(&app, &who, "PTZ preset deleted", &detail, &result);
    result?;
    super::forget_kept(me.client.base());
    done()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_of_the_fetched_presets_is_found_however_it_is_spelled_and_none_is_never_taken_for_one() {
        for (ended, id) in [
            (json!({ "state": "Success", "sessionDataId": 7 }), Some(7)),
            (json!({ "SessionDataId": "7" }), Some(7)),
            (json!({ "sessionDataId": 0 }), None),
            (json!({ "sessionDataId": "" }), None),
            (json!({ "state": "Success" }), None),
            (Value::Null, None),
        ] {
            assert_eq!(session_of(&ended), id, "{ended}");
        }
    }
}
