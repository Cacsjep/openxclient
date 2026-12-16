//! PTZ presets of a camera, read and written with the signed-in user's own login.
//!
//! Measured on 2026 R2: `POST`, `PATCH` and `DELETE` of `cameras/<id>/ptzPresets` and its task
//! `DefaultPtzPreset` answer at once, without a task record. A changed preset keeps its id, so the
//! rules that name it keep it; one that is deleted is gone for them, and Milestone does not ask.
//! Its task `GetDevicePresets` is left out: what it does to the presets there was not measured.

use axum::extract::{Path, State};
use axum::http::{Method, StatusCode};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::{follow, lost};
use super::events::{guid, used_by};
use super::viewing::{camera_id, may};
use super::{bad, conflict, done, fail, gone, name_of, not_found, not_too_often, note, shown, ApiError, App, Me, Who, NAME_AT_MOST, R};

const CHANGES_A_MINUTE: u32 = 60;
const READS_A_MINUTE: u32 = 120;
const DESCRIPTION_AT_MOST: usize = 1024;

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

pub(super) async fn read(me: &Me, camera: &str) -> Result<Vec<Value>, ApiError> {
    let all = me.client.call(Method::GET, &format!("cameras/{camera}/ptzPresets"), None).await.map_err(gone("This camera"))?;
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
    let items: Vec<Value> = all.iter().map(|p| json!({ "id": p["id"], "name": name(p), "description": p["description"].as_str().unwrap_or(""), "locked": p["locked"] == true, "default": p["defaultPreset"] == true })).collect();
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
    let (patrols, rules) = tokio::join!(super::patrols::that_use(&me, &id, &ids[0]), used_by(&me, &ids));
    Ok(Json(json!({ "users": patrols.zip(rules).map(|(patrols, rules)| [patrols, rules].concat()) })))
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
        let patrols = super::patrols::that_use(&me, &id, &preset).await.unwrap_or_default();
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
