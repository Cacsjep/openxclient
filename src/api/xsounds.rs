//! Sounds of XRules (xsounds.rs): OpenXClient's own, so only administrators list, upload, rename, delete and hear them
//! (`admin_only` by the path `xrules`). What is uploaded is the samples themselves, never a sound file.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{bad, conflict, fail, from_to, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, R};
use crate::xsounds::{wav, Sound, BYTES_AT_MOST, BYTES_A_SECOND, NAME_MOST, SECONDS_AT_MOST, SOUNDS_AT_MOST};

/// The largest body the upload reads: a little above the longest sound, so that one too long is refused with a sentence.
pub(super) const BODY_AT_MOST: usize = BYTES_AT_MOST + 128 * 1024;
const CHANGES_A_MINUTE: u32 = 30;
const HEARD_A_MINUTE: u32 = 120;
const CHANGES: &str = "sound changes";
const WHAT: &str = "This sound";

#[derive(Deserialize)]
pub struct Named {
    name: Option<String>,
}

/// A sound as the page has it, with the rules that play it.
fn told(app: &App, s: &Sound) -> Value {
    let used_by: Vec<Value> = app.xrules.uses_sound(s.id).into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    json!({ "id": s.id, "name": s.name, "seconds": s.bytes as f64 / BYTES_A_SECOND as f64, "bytes": s.bytes, "modified": s.modified, "usedBy": used_by })
}

/// Refuses a name another sound than `but` has, without regard to case.
fn free(all: &[Sound], but: Option<Uuid>, name: &str) -> Result<(), ApiError> {
    let lower = name.to_lowercase();
    if all.iter().any(|s| Some(s.id) != but && s.name.to_lowercase() == lower) {
        return Err(conflict(format!("A sound named “{name}” exists already.")));
    }
    Ok(())
}

fn found(app: &App, id: Uuid) -> Result<Sound, ApiError> {
    app.store.sounds().into_iter().find(|s| s.id == id).ok_or_else(|| not_found(WHAT))
}

/// `GET /api/xrules/sounds`: every sound, by name, and how many there may be of how many seconds.
pub async fn list(State(app): State<App>) -> R {
    let mut all = app.store.sounds();
    all.sort_by(|a, b| crate::report::natural(&a.name, &b.name));
    let sounds: Vec<Value> = all.iter().map(|s| told(&app, s)).collect();
    Ok(Json(json!({ "sounds": sounds, "limits": { "sounds": SOUNDS_AT_MOST, "seconds": SECONDS_AT_MOST } })))
}

/// `POST /api/xrules/sounds?name=`: a new sound, its samples as the body.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(asked): Query<Named>, headers: HeaderMap, body: Bytes) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let name = name_of(asked.name.as_deref(), "A sound", NAME_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Sound added", &name, &e); e };
    // Bytes, not a form: a page of another site cannot send this type without asking first.
    if headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) != Some("application/octet-stream") {
        return Err(refused(fail(StatusCode::UNSUPPORTED_MEDIA_TYPE, "A sound is sent as its samples, with Content-Type: application/octet-stream.")));
    }
    if body.is_empty() {
        return Err(refused(bad("The sound is empty.")));
    }
    if !body.len().is_multiple_of(2) {
        return Err(refused(bad("This is not a sound: each of its samples has two bytes.")));
    }
    if body.len() > BYTES_AT_MOST {
        return Err(refused(bad(format!("A sound is at most {SECONDS_AT_MOST} seconds long."))));
    }
    let _editing = app.store.editing();
    let all = app.store.sounds();
    if all.len() >= SOUNDS_AT_MOST {
        return Err(refused(conflict(format!("There are {SOUNDS_AT_MOST} sounds already, the most there may be."))));
    }
    free(&all, None, &name).map_err(refused)?;
    let sound = Sound { id: Uuid::new_v4(), name: name.clone(), bytes: body.len() as u64, modified: Utc::now() };
    let written = kept(app.store.try_add_sound(&sound, &body));
    note(&app, &who, "Sound added", &name, &written);
    written?;
    Ok(Json(json!({ "sound": told(&app, &sound) })))
}

/// `PUT /api/xrules/sounds/{id}` `{name}`: renames.
pub async fn rename(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Named>) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = found(&app, id)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Sound renamed", &before.name, &e); e };
    let name = name_of(asked.name.as_deref(), "A sound", NAME_MOST).map_err(refused)?;
    if name == before.name {
        return Ok(Json(json!({ "sound": told(&app, &before) })));
    }
    free(&app.store.sounds(), Some(id), &name).map_err(refused)?;
    let after = Sound { name, modified: Utc::now(), ..before.clone() };
    let written = kept(app.store.try_rename_sound(&after));
    note(&app, &who, "Sound renamed", &from_to("name", &before.name, &after.name), &written);
    written?;
    Ok(Json(json!({ "sound": told(&app, &after) })))
}

/// `DELETE /api/xrules/sounds/{id}`. One that a rule plays stays.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let sound = found(&app, id)?;
    if let Some((_, rule)) = app.xrules.uses_sound(id).first() {
        let refused = conflict(format!("This sound is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Sound deleted", &sound.name, &refused);
        return Err(refused);
    }
    let written = kept(app.store.try_delete_sound(id));
    note(&app, &who, "Sound deleted", &sound.name, &written);
    written?;
    super::done()
}

/// `GET /api/xrules/sounds/{id}/audio`: the sound as a WAV file, for the page to play it.
pub async fn audio(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    not_too_often(&me.user, "sounds heard", HEARD_A_MINUTE)?;
    let store = app.store.clone();
    let stored = tokio::task::spawn_blocking(move || store.sound_audio(id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The sound could not be read"))?;
    let (_, pcm) = stored.ok_or_else(|| not_found(WHAT))?;
    let mut response = wav(&pcm).into_response();
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    response.extensions_mut().insert(super::tiles::KeepCache);
    Ok(response)
}
