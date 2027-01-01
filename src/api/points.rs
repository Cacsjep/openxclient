//! Data points (points.rs): OpenXClient's own, so only administrators list, make, change and
//! delete them (`admin_only` by the path `points`). Who sees a dashboard or a map reads the values of
//! the points on it through that one's own route (`values_of`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{bad, conflict, fail, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::models::cut;
use crate::points::{valid, Now, Point, PointKind, Refused, NAME_MOST, POINTS_AT_MOST, TEXT_MOST, TYPES, UNIT_MOST, VALUE_BOUNDS};
use crate::store::Store;

/// Changes of data points a user may make in a minute.
pub(super) const CHANGES_A_MINUTE: u32 = 30;
/// What `not_too_often` counts them as.
pub(super) const CHANGES: &str = "data point changes";
/// The values of the points of a dashboard, and apart from those of a map, read by one user in a minute: the page
/// asks every 5 seconds for each one in sight, and a view may show several.
pub(super) const VALUES_A_MINUTE: u32 = 120;
/// Dashboards and maps named when a data point they show is deleted.
const SHOWING_AT_MOST: usize = 10;

const WHAT: &str = "This data point";
const NOT_ITS_KIND: &str = "This value does not fit the kind of the data point.";

fn not_a_value() -> ApiError {
    bad(format!("A value is a number {VALUE_BOUNDS}."))
}

/// What a page sends to make or change a point.
#[derive(Deserialize)]
pub struct Asked {
    name: Option<String>,
    /// Chosen when the point is made, a number without it.
    kind: Option<String>,
    unit: Option<String>,
    /// Read as they came, so that what does not fit the kind is refused with a sentence of our own.
    value: Option<Value>,
    text: Option<Value>,
    /// Of an object.
    fields: Option<Value>,
    modified: Option<DateTime<Utc>>,
}

pub(super) fn unit_of(asked: &str) -> Result<String, ApiError> {
    let unit = asked.trim();
    if unit.chars().count() > UNIT_MOST || unit.chars().any(char::is_control) {
        return Err(bad(format!("A unit has at most {UNIT_MOST} characters, on one line.")));
    }
    Ok(unit.to_string())
}

pub(super) fn kind_of(asked: Option<&str>) -> Result<PointKind, ApiError> {
    match asked {
        None => Ok(PointKind::Number),
        Some(word) => PointKind::of(word).ok_or_else(|| bad("A data point holds a number, on or off, a text, or a position.")),
    }
}

/// The value asked for, for a point of this kind; none: none was asked.
fn value_of(kind: PointKind, value: Option<&Value>, text: Option<&Value>, fields: Option<&Value>) -> Result<Option<Now>, ApiError> {
    if !matches!(kind, PointKind::Object(_)) && fields.is_some_and(|f| f.as_array().is_none_or(|a| !a.is_empty())) {
        return Err(bad(NOT_ITS_KIND));
    }
    let not_text = || bad(format!("A text has at most {TEXT_MOST} characters, on one line."));
    if kind != PointKind::Text && text.is_some_and(|t| t.as_str() != Some("")) {
        return Err(bad(NOT_ITS_KIND));
    }
    if matches!(kind, PointKind::Text | PointKind::Object(_)) && value.is_some_and(|v| v.as_f64() != Some(0.0)) {
        return Err(bad(NOT_ITS_KIND));
    }
    match kind {
        PointKind::Number => value.map(|v| v.as_f64().filter(|v| valid(*v)).map(Now::Number).ok_or_else(not_a_value)).transpose(),
        PointKind::Switch => value
            .map(|v| match v.as_f64() {
                Some(v) if v == 0.0 || v == 1.0 => Ok(Now::Switch(v == 1.0)),
                _ => Err(bad("A data point that is on or off has the value 1 or 0.")),
            })
            .transpose(),
        PointKind::Text => text
            .map(|t| {
                let t = t.as_str().ok_or_else(not_text)?.trim();
                if t.chars().count() > TEXT_MOST || t.chars().any(char::is_control) {
                    return Err(not_text());
                }
                Ok(Now::Text(t.to_string()))
            })
            .transpose(),
        PointKind::Object(of) => fields
            .map(|f| {
                // What is no number is refused by the sentence of its field.
                let values: Vec<f64> = f.as_array().map(|all| all.iter().take(of.fields.len() + 1).map(|v| v.as_f64().unwrap_or(f64::NAN)).collect()).unwrap_or_default();
                of.check(&values).map_err(bad)?;
                Ok(Now::Object(of, values))
            })
            .transpose(),
    }
}

fn refusal(why: Refused, name: &str) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {POINTS_AT_MOST} data points already, the most there may be.")),
        Refused::Name => conflict(format!("A data point named “{name}” exists already.")),
        Refused::Value => not_a_value(),
        Refused::Kind => bad(NOT_ITS_KIND),
        Refused::OfConnector => conflict("This data point belongs to a connector and is not changed here."),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// What who looks at a dashboard or a map gets of the data points on it (`ids`): `{points: {<id>: {name, unit, kind, value, text}}}`,
/// of an object also `fields`, of a point of a connector also `state` and `since` (when it got old). The name is the one it is shown by. One that is gone is left out.
pub(super) fn values_of<'a>(app: &App, ids: impl Iterator<Item = &'a str>) -> Json<Value> {
    let said = |p: Point| {
        let mut said = json!({ "name": p.shown, "unit": p.unit, "kind": p.kind, "value": p.value, "text": p.text });
        if let Some(fields) = &p.fields {
            said["fields"] = json!(fields);
        }
        if p.source.is_some() {
            (said["state"], said["since"]) = (json!(p.state), json!(p.since));
        }
        (p.id.to_string(), said)
    };
    let found: serde_json::Map<String, Value> = ids.filter_map(|id| app.points.get(Uuid::parse_str(id).ok()?)).map(said).collect();
    Json(json!({ "points": found }))
}

/// The dashboards, maps and overlays that show one of the data points, at most `SHOWING_AT_MOST`, as the page and Activity name them.
pub(super) fn showing(store: &Store, ids: &[Uuid]) -> Vec<String> {
    let ids: Vec<Value> = ids.iter().map(|id| json!(id.to_string())).collect();
    let dashboards = store.dashboards().into_iter().filter(|d| super::dashboards::named_points(&d.widgets).any(|p| ids.iter().any(|id| *id == p))).map(|d| format!("Dashboard “{}”", d.name));
    let on_map = |items: &Value| ["points", "movers"].into_iter().any(|list| items[list].as_array().is_some_and(|all| all.iter().any(|p| ids.contains(&p["point"]))));
    let maps = store.map_heads().into_iter().filter(|(map, ..)| store.map(*map).is_some_and(|m| on_map(&m.items))).map(|(_, name, ..)| format!("Map “{name}”"));
    let overlays = store.overlays().into_iter().filter(|o| o.point.is_some_and(|p| ids.contains(&json!(p.to_string())))).map(|o| format!("Overlay “{}”", o.name));
    dashboards.chain(maps).chain(overlays).take(SHOWING_AT_MOST).collect()
}

/// A point as the page of the rules has it: with the name it is shown by, and of one of a connector
/// its `source` and `state`.
pub(super) fn told(p: &Point) -> Value {
    let mut told = json!(p);
    if let Some(map) = told.as_object_mut() {
        map.remove("read");
    }
    told["shown"] = json!(p.shown);
    if p.source.is_some() {
        (told["state"], told["since"]) = (json!(p.state), json!(p.since));
    }
    told
}

/// A point of a connector is written by the service alone.
fn of_connector(app: &App, connector: Uuid) -> ApiError {
    let name = app.connectors.get(connector).map(|c| c.name).unwrap_or_default();
    conflict(format!("This data point belongs to the connector “{name}” and is not changed here."))
}

/// A new point in words, for Activity.
fn said(p: &Point) -> String {
    match p.now() {
        Now::Number(v) => format!("{}: value {v}{}{}", p.name, if p.unit.is_empty() { "" } else { " " }, p.unit),
        Now::Switch(_) => format!("{}: {}", p.name, p.now()),
        Now::Text(text) => format!("{}: text {}", p.name, json!(text)),
        Now::Object(of, fields) if fields.is_empty() => format!("{}: no {} yet", p.name, of.name.to_lowercase()),
        now @ Now::Object(of, _) => format!("{}: {} {now}", p.name, of.name.to_lowercase()),
    }
}

/// `GET /api/points`: every point, by the name it is shown by, and the types of object there are.
pub async fn list(State(app): State<App>) -> R {
    Ok(Json(json!({ "points": app.points.list().iter().map(told).collect::<Vec<_>>(), "types": TYPES })))
}

/// `POST /api/points`: a new point.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let name = name_of(asked.name.as_deref(), "A data point", NAME_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point created", &name, &e); e };
    let kind = kind_of(asked.kind.as_deref()).map_err(refused)?;
    // Only a number has a unit.
    let unit = if kind == PointKind::Number { unit_of(asked.unit.as_deref().unwrap_or("")).map_err(refused)? } else { String::new() };
    let value = value_of(kind, asked.value.as_ref(), asked.text.as_ref(), asked.fields.as_ref()).map_err(refused)?.unwrap_or_else(|| match kind {
        PointKind::Number => Now::Number(0.0),
        PointKind::Switch => Now::Switch(false),
        PointKind::Text => Now::Text(String::new()),
        PointKind::Object(of) => Now::Object(of, vec![]),
    });
    let _editing = app.store.editing();
    let p = app.points.add(name.clone(), unit, value).map_err(|why| refused(refusal(why, &name)))?;
    app.store.audit(&who, "Data point created", &said(&p), true);
    Ok(Json(told(&p)))
}

/// `PUT /api/points/{id}`: name and unit, and the value where one is set by hand.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.points.get(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point changed", &before.name, &e); e };
    if let Some(source) = before.source {
        return Err(refused(of_connector(&app, source.connector)));
    }
    let seen = super::must_name_modified(asked.modified).map_err(refused)?;
    super::unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let name = name_of(asked.name.as_deref(), "A data point", NAME_MOST).map_err(refused)?;
    if let Some(kind) = asked.kind.as_deref() {
        if kind_of(Some(kind)).map_err(refused)? != before.kind {
            return Err(refused(bad("The kind of a data point cannot be changed. Make a new one.")));
        }
    }
    let unit = match asked.unit.as_deref() {
        Some(unit) if before.kind == PointKind::Number => unit_of(unit).map_err(refused)?,
        _ => before.unit.clone(),
    };
    let value = value_of(before.kind, asked.value.as_ref(), asked.text.as_ref(), asked.fields.as_ref()).map_err(refused)?.filter(|v| *v != before.now());
    let mut parts = vec![];
    if before.name != name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(name)));
    }
    if before.unit != unit {
        parts.push(format!("unit: {} -> {}", json!(before.unit), json!(unit)));
    }
    let action = if parts.is_empty() { "Data point value set" } else { "Data point changed" };
    if let Some(v) = &value {
        parts.push(match v {
            Now::Number(v) => format!("value: {} -> {v}", before.value),
            Now::Switch(_) => format!("state: {} -> {v}", before.now()),
            Now::Text(text) => format!("text: {} -> {}", json!(before.text), json!(text)),
            Now::Object(of, _) => {
                let old = match before.now() {
                    Now::Object(_, fields) if fields.is_empty() => "none".to_string(),
                    old => old.to_string(),
                };
                format!("{}: {old} -> {v}", of.name.to_lowercase())
            }
        });
    }
    if parts.is_empty() {
        return Ok(Json(told(&before)));
    }
    let written = app.points.edit(id, name.clone(), unit, value).map_err(|why| refusal(why, &name));
    note(&app, &who, action, &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    Ok(Json(told(&written?)))
}

/// `DELETE /api/points/{id}`. One that a rule uses stays; one that a dashboard or a map shows goes, and the answer and
/// Activity name those (`shown`): they say that it is gone.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, CHANGES, CHANGES_A_MINUTE)?;
    let store = app.store.clone();
    let shown = tokio::task::spawn_blocking(move || showing(&store, &[id])).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards and maps could not be read"))?;
    let _editing = app.store.editing();
    let p = app.points.get(id).ok_or_else(|| not_found(WHAT))?;
    if let Some(source) = p.source {
        let refused = of_connector(&app, source.connector);
        note_refused(&app, &who, "Data point deleted", &p.shown, &refused);
        return Err(refused);
    }
    if let Some(rule) = app.xrules.uses_point(id) {
        let refused = conflict(format!("This data point is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Data point deleted", &p.name, &refused);
        return Err(refused);
    }
    let written = app.points.remove(id).map_err(|why| refusal(why, &p.name));
    let detail = if shown.is_empty() { p.name.clone() } else { format!("{}; shown on {}", p.name, cut(&shown.join(", "), 600)) };
    note(&app, &who, "Data point deleted", &detail, &written);
    written?;
    if shown.is_empty() {
        return super::done();
    }
    Ok(Json(json!({ "ok": true, "shown": shown })))
}
