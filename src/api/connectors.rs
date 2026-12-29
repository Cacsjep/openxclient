//! Connectors (connectors.rs): OpenXClient's own, so only administrators list, make, change, try
//! and delete them (`admin_only` by the path `connectors`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::points::showing;
use super::{bad, conflict, fail, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::connectors::{Connector, Kind, Mqtt, Refused, AT_MOST_OF_A_KIND, MODBUS_PORT, MQTTS_PORT, MQTT_PORT, NAME_MOST};
use crate::models::cut;
use crate::xhttp::Secret;
use crate::{xmodbus, xmqtt};

/// Changes of connectors, and apart from those tries of them, by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const TESTS_A_MINUTE: u32 = 30;

const WHAT: &str = "This connector";

/// What a page sends to make or change a connector.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    name: Option<String>,
    kind: Option<String>,
    host: Option<String>,
    port: Option<u32>,
    enabled: Option<bool>,
    modified: Option<DateTime<Utc>>,
    tls: Option<bool>,
    any_certificate: Option<bool>,
    user: Option<String>,
    /// A new password; none keeps the one there is.
    secret: Option<Secret>,
    status_topic: Option<String>,
}

/// The fields of `before` with what was asked for in their place.
fn asked_kind(asked: &Asked, before: &Kind) -> Kind {
    match before {
        Kind::Modbus { host, port } => Kind::Modbus { host: asked.host.clone().unwrap_or_else(|| host.clone()), port: asked.port.unwrap_or(*port) },
        Kind::Mqtt(old) => {
            let mut m = Mqtt::clone(old);
            m.tls = asked.tls.unwrap_or(m.tls);
            m.any_certificate = asked.any_certificate.unwrap_or(m.any_certificate);
            m.host = asked.host.clone().unwrap_or(m.host);
            m.user = asked.user.clone().unwrap_or(m.user);
            m.status_topic = asked.status_topic.clone().unwrap_or(m.status_topic);
            // A new connector has no port yet.
            m.port = asked.port.unwrap_or(match m.port {
                0 if m.tls => MQTTS_PORT,
                0 => MQTT_PORT,
                port => port,
            });
            m.secret = asked.secret.clone().unwrap_or_default();
            Kind::Mqtt(Box::new(m))
        }
    }
}

/// Whether what is asked for is what there is, but for the case of switching it on or off.
fn same_fields(old: &Kind, new: &Kind) -> bool {
    match (old, new) {
        (Kind::Modbus { host, port }, Kind::Modbus { host: asked, port: to }) => asked.trim() == host && to == port,
        (Kind::Mqtt(old), Kind::Mqtt(new)) => {
            let tidied = Mqtt { host: new.host.trim().to_string(), user: new.user.trim().to_string(), status_topic: new.status_topic.trim().to_string(), any_certificate: new.any_certificate && new.tls, secret: old.secret.clone(), ..(**new).clone() };
            new.secret.value.is_empty() && tidied == **old
        }
        _ => false,
    }
}

fn refusal(why: Refused, name: &str, word: &str) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {AT_MOST_OF_A_KIND} {word} connectors already, the most there may be.")),
        Refused::Name => conflict(format!("A connector named “{name}” exists already.")),
        Refused::Invalid(said) => bad(said),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// A connector as the page has it: with the rules that name it and how it is.
fn shown(app: &App, c: &Connector) -> Value {
    let mut hidden = c.clone();
    if let Kind::Mqtt(m) = &mut hidden.kind {
        m.secret.hide();
    }
    let mut out = json!(hidden);
    out["rules"] = json!(app.xrules.uses_connector(c.id));
    out["state"] = json!(app.connectors.state(c.id, &app.xrules.units_of(c.id)));
    out["errors"] = json!(app.connectors.errors(c.id));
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
    let blank = match asked.kind.as_deref() {
        Some("modbus") => Kind::Modbus { host: String::new(), port: MODBUS_PORT },
        Some("mqtt") => Kind::Mqtt(Default::default()),
        _ => return Err(refused(bad("A connector is of the kind Modbus or MQTT."))),
    };
    let kind = asked_kind(&asked, &blank);
    let word = kind.word();
    let _editing = app.store.editing();
    let c = app.connectors.add(name.clone(), asked.enabled.unwrap_or(true), kind).map_err(|why| refused(refusal(why, &name, word)))?;
    // A broker is connected to at once.
    app.xrules.connector_changed(c.id, true);
    app.store.audit(&who, "Connector created", &format!("{}: {}", c.name, c.address()), true);
    Ok(Json(shown(&app, &c)))
}

/// `PUT /api/connectors/{id}`: the connector, changed. One that only switches it on or off is said so.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "connector changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let enabled = asked.enabled.unwrap_or(before.enabled);
    let name = asked.name.as_deref().map_or(before.name.as_str(), str::trim).to_string();
    let kind = asked_kind(&asked, &before.kind);
    let same = name == before.name && same_fields(&before.kind, &kind);
    let action = match (same && enabled != before.enabled, enabled) {
        (true, true) => "Connector switched on",
        (true, false) => "Connector switched off",
        _ => "Connector changed",
    };
    let refused = |e: ApiError| { note_refused(&app, &who, action, &before.name, &e); e };
    let seen = super::must_name_modified(asked.modified).map_err(refused)?;
    super::unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    if asked.kind.as_deref().is_some_and(|kind| kind != before.kind.tag()) {
        return Err(refused(bad("The kind of a connector cannot be changed. Make a new one.")));
    }
    let name = name_of(Some(&name), "A connector", NAME_MOST).map_err(refused)?;
    let after = app.connectors.edit(id, name.clone(), enabled, kind).map_err(|why| refused(refusal(why, &name, before.kind.word())))?;
    if after == before {
        return Ok(Json(shown(&app, &before)));
    }
    app.xrules.connector_changed(id, after.kind == before.kind && after.enabled == before.enabled);
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    changed_fields(&before.kind, &after.kind, &mut parts);
    if !parts.is_empty() && before.enabled != after.enabled {
        parts.push(if after.enabled { "off -> on" } else { "on -> off" }.to_string());
    }
    let detail = if parts.is_empty() { before.name.clone() } else { format!("{}: {}", before.name, cut(&parts.join("; "), 600)) };
    app.store.audit(&who, action, &detail, true);
    Ok(Json(shown(&app, &after)))
}

/// What Activity says of the fields that changed; of the password only that it did.
fn changed_fields(before: &Kind, after: &Kind, parts: &mut Vec<String>) {
    let said = |parts: &mut Vec<String>, what: &str, old: Value, new: Value| {
        if old != new {
            parts.push(format!("{what}: {old} -> {new}"));
        }
    };
    let on = |yes: bool| if yes { "on" } else { "off" };
    let switched = |parts: &mut Vec<String>, what: &str, old: bool, new: bool| {
        if old != new {
            parts.push(format!("{what}: {} -> {}", on(old), on(new)));
        }
    };
    match (before, after) {
        (Kind::Modbus { host, port }, Kind::Modbus { host: new_host, port: new_port }) => {
            said(parts, "host", json!(host), json!(new_host));
            said(parts, "port", json!(port), json!(new_port));
        }
        (Kind::Mqtt(old), Kind::Mqtt(new)) => {
            said(parts, "host", json!(old.host), json!(new.host));
            said(parts, "port", json!(old.port), json!(new.port));
            switched(parts, "encryption", old.tls, new.tls);
            switched(parts, "untrusted certificate", old.any_certificate, new.any_certificate);
            said(parts, "user", json!(old.user), json!(new.user));
            if old.secret != new.secret {
                parts.push("password changed".to_string());
            }
            said(parts, "status topic", json!(old.status_topic), json!(new.status_topic));
        }
        _ => {}
    }
}

/// `DELETE /api/connectors/{id}`, with its data points. One that a rule names, or whose data points a rule uses, stays; a
/// dashboard or a map that shows one is named by the answer and Activity (`shown`).
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "connector changes", CHANGES_A_MINUTE)?;
    let (store, points) = (app.store.clone(), app.points.ids_of(id));
    let on = tokio::task::spawn_blocking(move || showing(&store, &points)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards and maps could not be read"))?;
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    if let Some(rule) = app.xrules.uses_connector(id).first() {
        let refused = conflict(format!("This connector is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Connector deleted", &c.name, &refused);
        return Err(refused);
    }
    let written = kept(app.connectors.remove(id));
    let detail = if on.is_empty() { c.name.clone() } else { format!("{}; shown on {}", c.name, cut(&on.join(", "), 600)) };
    note(&app, &who, "Connector deleted", &detail, &written);
    written?;
    // Its connection to a broker ends.
    app.xrules.connector_changed(id, true);
    if on.is_empty() {
        return super::done();
    }
    Ok(Json(json!({ "ok": true, "shown": on })))
}

/// `POST /api/connectors/{id}/test`: connects to the device or signs in at the broker and closes
/// again; nothing is read, written or published there. `{ok, said}`.
pub async fn test(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "connector tests", TESTS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let tried = match (c.modbus(), c.mqtt()) {
        (Some(target), _) => xmodbus::reach(&target).await.map(|()| "The device can be reached"),
        (None, Some(broker)) => xmqtt::once(&broker, None).await.map(|()| if broker.user.is_empty() { "The broker can be reached" } else { "The broker can be reached and took the sign-in" }),
        (None, None) => return Err(not_found(WHAT)),
    };
    let (ok, said) = match tried {
        Ok(said) => (true, said.to_string()),
        Err(said) => (false, said),
    };
    Ok(Json(json!({ "ok": ok, "said": said })))
}
