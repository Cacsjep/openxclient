//! Connectors (connectors.rs): OpenXClient's own, so only administrators list, make, change, try
//! and delete them (`admin_only` by the path `connectors`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{bad, conflict, fail, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::connectors::{Connector, Kind, Refused, AT_MOST_OF_A_KIND, MODBUS_PORT, NAME_MOST};
use crate::models::cut;
use crate::xmodbus;

/// Changes of connectors, and apart from those tries of them, by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const TESTS_A_MINUTE: u32 = 30;

const WHAT: &str = "This connector";
const MODBUS: &str = "modbus";

/// What a page sends to make or change a connector.
#[derive(Deserialize)]
pub struct Asked {
    name: Option<String>,
    kind: Option<String>,
    host: Option<String>,
    port: Option<u32>,
    enabled: Option<bool>,
    modified: Option<DateTime<Utc>>,
}

fn refusal(why: Refused, name: &str) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {AT_MOST_OF_A_KIND} Modbus connectors already, the most there may be.")),
        Refused::Name => conflict(format!("A connector named “{name}” exists already.")),
        Refused::Invalid(said) => bad(said),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// A connector as the page has it: with the rules that name it and how it is.
fn shown(app: &App, c: &Connector) -> Value {
    let mut out = json!(c);
    out["rules"] = json!(app.xrules.uses_connector(c.id));
    out["state"] = json!(app.connectors.state(c.id, &app.xrules.units_of(c.id)));
    out
}

/// `GET /api/connectors`: every connector, by name.
pub async fn list(State(app): State<App>) -> R {
    let all: Vec<Value> = app.connectors.list().iter().map(|c| shown(&app, c)).collect();
    Ok(Json(json!({ "connectors": all })))
}

/// `POST /api/connectors`: a new connector.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "connector changes", CHANGES_A_MINUTE)?;
    let name = name_of(asked.name.as_deref(), "A connector", NAME_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Connector created", &name, &e); e };
    if asked.kind.as_deref() != Some(MODBUS) {
        return Err(refused(bad("A connector is of the kind Modbus.")));
    }
    let kind = Kind::Modbus { host: asked.host.unwrap_or_default(), port: asked.port.unwrap_or(MODBUS_PORT) };
    let _editing = app.store.editing();
    let c = app.connectors.add(name.clone(), asked.enabled.unwrap_or(true), kind).map_err(|why| refused(refusal(why, &name)))?;
    app.store.audit(&who, "Connector created", &format!("{}: {}", c.name, c.target().device()), true);
    Ok(Json(shown(&app, &c)))
}

/// `PUT /api/connectors/{id}`: the connector, changed. One that only switches it on or off is said so.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "connector changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let Kind::Modbus { host: old_host, port: old_port } = &before.kind;
    let enabled = asked.enabled.unwrap_or(before.enabled);
    let name = asked.name.as_deref().map_or(before.name.as_str(), str::trim).to_string();
    let host = asked.host.clone().unwrap_or_else(|| old_host.clone());
    let port = asked.port.unwrap_or(*old_port);
    let same = name == before.name && host.trim() == old_host && port == *old_port;
    let action = match (same && enabled != before.enabled, enabled) {
        (true, true) => "Connector switched on",
        (true, false) => "Connector switched off",
        _ => "Connector changed",
    };
    let refused = |e: ApiError| { note_refused(&app, &who, action, &before.name, &e); e };
    let seen = super::must_name_modified(asked.modified).map_err(refused)?;
    super::unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    if asked.kind.as_deref().is_some_and(|kind| kind != MODBUS) {
        return Err(refused(bad("The kind of a connector cannot be changed. Make a new one.")));
    }
    let name = name_of(Some(&name), "A connector", NAME_MOST).map_err(refused)?;
    let after = app.connectors.edit(id, name.clone(), enabled, Kind::Modbus { host, port }).map_err(|why| refused(refusal(why, &name)))?;
    if after == before {
        return Ok(Json(shown(&app, &before)));
    }
    app.xrules.connector_changed(id, after.kind == before.kind && after.enabled == before.enabled);
    let Kind::Modbus { host: new_host, port: new_port } = &after.kind;
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    if old_host != new_host {
        parts.push(format!("host: {} -> {}", json!(old_host), json!(new_host)));
    }
    if old_port != new_port {
        parts.push(format!("port: {old_port} -> {new_port}"));
    }
    if !parts.is_empty() && before.enabled != after.enabled {
        parts.push(if after.enabled { "off -> on" } else { "on -> off" }.to_string());
    }
    let detail = if parts.is_empty() { before.name.clone() } else { format!("{}: {}", before.name, cut(&parts.join("; "), 600)) };
    app.store.audit(&who, action, &detail, true);
    Ok(Json(shown(&app, &after)))
}

/// `DELETE /api/connectors/{id}`. One that a rule names stays.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "connector changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    if let Some(rule) = app.xrules.uses_connector(id).first() {
        let refused = conflict(format!("This connector is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Connector deleted", &c.name, &refused);
        return Err(refused);
    }
    let written = kept(app.connectors.remove(id));
    note(&app, &who, "Connector deleted", &c.name, &written);
    written?;
    super::done()
}

/// `POST /api/connectors/{id}/test`: connects to the device and closes again; nothing is read or
/// written there. `{ok, said}`.
pub async fn test(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "connector tests", TESTS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let (ok, said) = match xmodbus::reach(&c.target()).await {
        Ok(()) => (true, "The device can be reached".to_string()),
        Err(said) => (false, said),
    };
    Ok(Json(json!({ "ok": ok, "said": said })))
}
