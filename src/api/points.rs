//! Data points (points.rs): OpenXClient's own, so only administrators list, make, change and
//! delete them (`admin_only` by the path `points`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{bad, conflict, fail, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::models::cut;
use crate::points::{valid, Refused, NAME_MOST, POINTS_AT_MOST, UNIT_MOST, VALUE_BOUNDS};

/// Changes of data points a user may make in a minute.
const CHANGES_A_MINUTE: u32 = 30;

const WHAT: &str = "This data point";

fn not_a_value() -> ApiError {
    bad(format!("A value is a number {VALUE_BOUNDS}."))
}

/// What a page sends to make or change a point.
#[derive(Deserialize)]
pub struct Asked {
    name: Option<String>,
    unit: Option<String>,
    /// Read as it came, so that what is no number is refused with a sentence of our own.
    value: Option<Value>,
    modified: Option<DateTime<Utc>>,
}

fn unit_of(asked: &str) -> Result<String, ApiError> {
    let unit = asked.trim();
    if unit.chars().count() > UNIT_MOST || unit.chars().any(char::is_control) {
        return Err(bad(format!("A unit has at most {UNIT_MOST} characters, on one line.")));
    }
    Ok(unit.to_string())
}

fn number(asked: Option<&Value>) -> Result<Option<f64>, ApiError> {
    asked.map(|v| v.as_f64().filter(|v| valid(*v)).ok_or_else(not_a_value)).transpose()
}

fn refusal(why: Refused, name: &str) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {POINTS_AT_MOST} data points already, the most there may be.")),
        Refused::Name => conflict(format!("A data point named “{name}” exists already.")),
        Refused::Value => not_a_value(),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// `GET /api/points`: every point, by name.
pub async fn list(State(app): State<App>) -> R {
    Ok(Json(json!({ "points": app.points.list() })))
}

/// `POST /api/points`: a new point.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "data point changes", CHANGES_A_MINUTE)?;
    let name = name_of(asked.name.as_deref(), "A data point", NAME_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point created", &name, &e); e };
    let unit = unit_of(asked.unit.as_deref().unwrap_or("")).map_err(refused)?;
    let value = number(asked.value.as_ref()).map_err(refused)?.unwrap_or(0.0);
    let _editing = app.store.editing();
    let p = app.points.add(name.clone(), unit, value).map_err(|why| refused(refusal(why, &name)))?;
    let detail = format!("{}: value {}{}{}", p.name, p.value, if p.unit.is_empty() { "" } else { " " }, p.unit);
    app.store.audit(&who, "Data point created", &detail, true);
    Ok(Json(json!(p)))
}

/// `PUT /api/points/{id}`: name and unit, and the value where one is set by hand.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "data point changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.points.get(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point changed", &before.name, &e); e };
    let seen = super::must_name_modified(asked.modified).map_err(refused)?;
    super::unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let name = name_of(asked.name.as_deref(), "A data point", NAME_MOST).map_err(refused)?;
    let unit = match asked.unit.as_deref() {
        Some(unit) => unit_of(unit).map_err(refused)?,
        None => before.unit.clone(),
    };
    let value = number(asked.value.as_ref()).map_err(refused)?.filter(|v| *v != before.value);
    let mut parts = vec![];
    if before.name != name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(name)));
    }
    if before.unit != unit {
        parts.push(format!("unit: {} -> {}", json!(before.unit), json!(unit)));
    }
    let action = if parts.is_empty() { "Data point value set" } else { "Data point changed" };
    if let Some(v) = value {
        parts.push(format!("value: {} -> {v}", before.value));
    }
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    let written = app.points.edit(id, name.clone(), unit, value).map_err(|why| refusal(why, &name));
    note(&app, &who, action, &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    Ok(Json(json!(written?)))
}

/// `DELETE /api/points/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "data point changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let p = app.points.get(id).ok_or_else(|| not_found(WHAT))?;
    if let Some(rule) = app.xrules.uses_point(id) {
        let refused = conflict(format!("This data point is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Data point deleted", &p.name, &refused);
        return Err(refused);
    }
    let written = kept(app.points.remove(id));
    note(&app, &who, "Data point deleted", &p.name, &written);
    written?;
    super::done()
}
