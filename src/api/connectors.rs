//! Connectors (connectors.rs) and the data points that read their values: OpenXClient's own, so only administrators list,
//! make, change, try and delete them (`admin_only` by the path `connectors`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::points::{kind_of, showing, told, unit_of};
use super::{bad, conflict, fail, kept, must_name_modified, name_of, not_found, not_too_often, note, note_refused, unchanged_since, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::connectors::{Connector, Kind, Mqtt, Refused, AT_MOST_OF_A_KIND, MODBUS_PORT, MQTTS_PORT, MQTT_PORT, NAME_MOST};
use crate::models::cut;
use crate::points::{Point, PointKind, Reads, Refused as PointRefused, Source, What, CONNECTOR_POINTS_AT_MOST, NAME_MOST as POINT_NAME_MOST};
use crate::xhttp::Secret;
use crate::xengine::text_of;
use crate::xmodbus::Register;
use crate::xmqtt::{Arrived, Topic};
use crate::{xmodbus, xmqtt};

/// Changes of connectors, and apart from those tries of them, by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const TESTS_A_MINUTE: u32 = 30;
/// Changes of their data points, and apart from those readings of a value by hand.
const POINT_CHANGES_A_MINUTE: u32 = 30;
const READINGS_A_MINUTE: u32 = 30;

const WHAT: &str = "This connector";
/// The characters of a message that was read by hand which the page gets, so that a path can be written from it.
const MESSAGE_SHOWN: usize = 2000;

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
    let seen = must_name_modified(asked.modified).map_err(refused)?;
    unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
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

// ---------- data points that read a value

/// What a page sends to make or change such a point, or to read its value once.
#[derive(Deserialize)]
pub struct PointAsked {
    name: Option<String>,
    /// What a value of a broker is taken as, chosen when the point is made; a register's follows from its table.
    kind: Option<String>,
    unit: Option<String>,
    /// Read as they came, so that what does not fit is refused with a sentence of our own.
    modbus: Option<Value>,
    mqtt: Option<Value>,
    modified: Option<DateTime<Utc>>,
}

/// What the point is to read, checked: the block of the kind of its connector and no other. `name` is in the sentences.
fn reads_of(c: &Connector, modbus: Option<Value>, mqtt: Option<Value>, kind: PointKind, name: &str) -> Result<Reads, ApiError> {
    let unfilled = || bad("What this data point reads is not filled in as it must be.");
    if c.mqtt().is_some() {
        if modbus.is_some() {
            return Err(bad("A data point of an MQTT connector hears a topic, it reads no register."));
        }
        let mut topic: Topic = mqtt.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
        topic.tidy_and_check(name).map_err(bad)?;
        return Ok(Reads::Mqtt(kind, topic));
    }
    if mqtt.is_some() {
        return Err(bad("A data point of a Modbus connector reads a register, it hears no topic."));
    }
    let mut register: Register = modbus.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
    register.tidy_and_check(name).map_err(bad)?;
    Ok(Reads::Modbus(register))
}

/// The data point of this connector that reads a value.
fn value_point(app: &App, connector: Uuid, id: Uuid) -> Result<Point, ApiError> {
    let source = Some(Source { connector, what: What::Value });
    app.points.get(id).filter(|p| p.source == source).ok_or_else(|| not_found("This data point"))
}

fn point_refusal(why: PointRefused, shown: &str) -> ApiError {
    match why {
        PointRefused::Full => conflict(format!("There are {CONNECTOR_POINTS_AT_MOST} data points of connectors already, the most there may be.")),
        PointRefused::Name => conflict(format!("A data point named “{shown}” exists already.")),
        PointRefused::Kind => bad("The kind of a data point cannot be changed. Make a new one."),
        PointRefused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
        _ => not_found("This data point"),
    }
}

/// `POST /api/connectors/{id}/points`: a new data point that reads a value of the device.
pub async fn add_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<PointAsked>) -> R {
    not_too_often(&me.user, "data point changes", POINT_CHANGES_A_MINUTE)?;
    let name = name_of(asked.name.as_deref(), "A data point", POINT_NAME_MOST)?;
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let shown = format!("{} / {name}", c.name);
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point created", &shown, &e); e };
    let kind = kind_of(asked.kind.as_deref()).map_err(refused)?;
    let unit = unit_of(asked.unit.as_deref().unwrap_or("")).map_err(refused)?;
    let reads = reads_of(&c, asked.modbus, asked.mqtt, kind, &name).map_err(refused)?;
    let p = app.points.add_read_point(id, name, unit, reads).map_err(|why| refused(point_refusal(why, &shown)))?;
    app.xrules.points_changed();
    let detail = match &p.mqtt {
        Some(t) if t.path.is_empty() => format!("topic {}", t.topic),
        Some(t) => format!("topic {}, path {}", t.topic, t.path),
        None => {
            let read = json!(p.modbus);
            format!("unit {}, {} {}", read["unit"], read["table"].as_str().unwrap_or(""), read["address"])
        }
    };
    app.store.audit(&who, "Data point created", &format!("{}: {detail}", p.shown), true);
    Ok(Json(told(&p)))
}

/// `PUT /api/connectors/{id}/points/{point}`: name, unit and what is read.
pub async fn change_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, point)): Path<(Uuid, Uuid)>, Json(asked): Json<PointAsked>) -> R {
    not_too_often(&me.user, "data point changes", POINT_CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = value_point(&app, id, point)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Data point changed", &before.shown, &e); e };
    let seen = must_name_modified(asked.modified).map_err(refused)?;
    unchanged_since(Some(seen), before.modified, "This data point", OPEN_AGAIN).map_err(refused)?;
    let name = name_of(asked.name.as_deref(), "A data point", POINT_NAME_MOST).map_err(refused)?;
    let unit = asked.unit.as_deref().map_or_else(|| Ok(before.unit.clone()), unit_of).map_err(refused)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let kind = asked.kind.as_deref().map_or(Ok(before.kind), |kind| kind_of(Some(kind))).map_err(refused)?;
    if kind != before.kind {
        return Err(refused(point_refusal(PointRefused::Kind, &before.shown)));
    }
    let reads = reads_of(&c, asked.modbus, asked.mqtt, kind, &name).map_err(refused)?;
    let shown = format!("{} / {name}", c.name);
    let after = app.points.edit_read_point(point, name, unit, reads).map_err(|why| refused(point_refusal(why, &shown)))?;
    if after.modified == before.modified {
        return Ok(Json(told(&after)));
    }
    app.xrules.points_changed();
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    if before.unit != after.unit {
        parts.push(format!("unit: {} -> {}", json!(before.unit), json!(after.unit)));
    }
    let read = |p: &Point| p.mqtt.as_ref().map_or_else(|| json!(p.modbus), |t| json!(t));
    let (old, new) = (read(&before), read(&after));
    // Of what is read the unit is the device's, not the one a number is shown with.
    for (key, value) in new.as_object().into_iter().flatten() {
        if old[key] != *value {
            let what = if key == "unit" { "Modbus unit" } else { key };
            parts.push(format!("{what}: {} -> {value}", old[key]));
        }
    }
    app.store.audit(&who, "Data point changed", &format!("{}: {}", before.shown, cut(&parts.join("; "), 600)), true);
    Ok(Json(told(&after)))
}

/// `DELETE /api/connectors/{id}/points/{point}`. One that a rule uses stays; a dashboard or a map that shows one is named
/// by the answer and Activity (`shown`).
pub async fn remove_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, point)): Path<(Uuid, Uuid)>) -> R {
    not_too_often(&me.user, "data point changes", POINT_CHANGES_A_MINUTE)?;
    let store = app.store.clone();
    let on = tokio::task::spawn_blocking(move || showing(&store, &[point])).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards and maps could not be read"))?;
    let _editing = app.store.editing();
    let p = value_point(&app, id, point)?;
    if let Some(rule) = app.xrules.uses_point(point) {
        let refused = conflict(format!("This data point is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Data point deleted", &p.shown, &refused);
        return Err(refused);
    }
    let written = app.points.remove_read_point(point).map_err(|why| point_refusal(why, &p.shown));
    let detail = if on.is_empty() { p.shown.clone() } else { format!("{}; shown on {}", p.shown, cut(&on.join(", "), 600)) };
    note(&app, &who, "Data point deleted", &detail, &written);
    written?;
    app.xrules.points_changed();
    if on.is_empty() {
        return super::done();
    }
    Ok(Json(json!({ "ok": true, "shown": on })))
}

/// `POST /api/connectors/{id}/points/read`: reads the value once and keeps nothing. `{ok, said}` is the value, or why
/// there is none; of a broker also `message`, the one that came.
pub async fn read_point(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<PointAsked>) -> R {
    not_too_often(&me.user, "XRules value readings", READINGS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let kind = kind_of(asked.kind.as_deref())?;
    let name = asked.name.as_deref().map_or(c.name.as_str(), str::trim);
    let answer = |read: Result<String, String>| match read {
        Ok(value) => json!({ "ok": true, "said": value }),
        Err(said) => json!({ "ok": false, "said": said }),
    };
    Ok(Json(match reads_of(&c, asked.modbus, asked.mqtt, kind, name)? {
        Reads::Modbus(register) => answer(app.xrules.read_now(id, &register).await),
        Reads::Mqtt(kind, topic) => match app.xrules.hear_now(id, &topic).await {
            Ok(payload) => {
                let mut out = answer(topic.value(&Arrived::new(&topic.topic, &payload), kind).map(|value| text_of(&value)));
                out["message"] = json!(String::from_utf8_lossy(&payload).chars().take(MESSAGE_SHOWN).collect::<String>());
                out
            }
            Err(said) => answer(Err(said)),
        },
    }))
}
