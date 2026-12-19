//! The terms of use (`TERMS.md`, then the licence): accepted once for an installation, in the first setup or, where that was
//! done before there were terms, by the next administrator who signs in. Asked again only when their text changes.

use axum::extract::State;
use axum::{Extension, Json};
use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{bad, conflict, kept, note, ApiError, App, AppState, Who, R};

/// Raised with every change of the text that has to be accepted anew.
pub const VERSION: u32 = 1;
const TEXT: &str = concat!(include_str!("../../TERMS.md"), "\n", include_str!("../../LICENSE"));
/// The setting that says which terms were accepted, when and by whom.
const KEY: &str = "terms";

pub fn owed(app: &AppState) -> bool {
    let accepted = app.store.setting(KEY).and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|v| v["version"].as_u64());
    accepted.is_none_or(|v| v < u64::from(VERSION))
}

/// The text for the page.
pub fn text() -> Value {
    json!({ "version": VERSION, "text": TEXT.replace("\r\n", "\n") })
}

/// Whether `version` is the one that was shown: an older page shows older terms.
pub fn fits(version: u32) -> Result<(), ApiError> {
    match version {
        VERSION => Ok(()),
        0 => Err(bad("Accept the terms of use first.")),
        _ => Err(conflict("The terms of use have changed. Reload the page.")),
    }
}

pub fn accept(app: &App, who: &str) -> Result<(), ApiError> {
    let written = kept(app.store.try_set_setting(KEY, &json!({ "version": VERSION, "user": who, "time": Local::now().to_rfc3339() }).to_string()));
    note(app, who, "Terms of use accepted", &format!("Version {VERSION}"), &written);
    written
}

/// `GET /api/settings/terms`: the text while it is still to be accepted, else null.
pub async fn get(State(app): State<App>) -> Json<Value> {
    Json(json!({ "terms": owed(&app).then(text) }))
}

#[derive(Deserialize)]
pub struct Accepted {
    version: u32,
}

/// `POST /api/settings/terms`
pub async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Accepted>) -> R {
    fits(asked.version)?;
    if owed(&app) {
        accept(&app, &who)?;
    }
    Ok(Json(json!({ "ok": true })))
}
