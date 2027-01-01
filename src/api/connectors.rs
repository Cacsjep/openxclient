//! Connectors (connectors.rs) and the data points that read their values: OpenXClient's own, so only administrators list,
//! make, change, try and delete them (`admin_only` by the path `connectors`).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use uuid::Uuid;

use super::points::{kind_of, showing, told, unit_of};
use super::{bad, conflict, fail, kept, must_name_modified, name_of, not_found, not_too_often, note, note_refused, unchanged_since, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::connectors::{Connector, Doing, Email, Kind, Mqtt, OpcUa, Refused, Snmp, AT_MOST_OF_A_KIND, MODBUS_PORT, MQTTS_PORT, MQTT_PORT, NAME_MOST, SMTPS_PORT, SMTP_PORT, SNMP_PORT, SUBMISSION_PORT, TEST_EMAIL};
use crate::models::cut;
use crate::points::{Point, PointKind, Reads, Refused as PointRefused, Source, Takes, What, CONNECTOR_POINTS_AT_MOST, NAME_MOST as POINT_NAME_MOST};
use crate::xhttp::Secret;
use crate::xengine::text_of;
use crate::xmail::{self, Security};
use crate::xmodbus::Register;
use crate::xmqtt::{Arrived, Topic};
use crate::xsnmp::{self, Item, Oid};
use crate::{xmodbus, xmqtt, xopcua};

/// Changes of connectors, and apart from those tries of them, by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const TESTS_A_MINUTE: u32 = 30;
/// Changes of their data points, and apart from those readings of a value by hand.
const POINT_CHANGES_A_MINUTE: u32 = 240;
/// What `not_too_often` counts them as: apart from the changes of the data points of our own, which have a lower limit.
const POINT_CHANGES: &str = "data point changes of a connector";
const READINGS_A_MINUTE: u32 = 30;

const WHAT: &str = "This connector";
/// The characters of a message that was read by hand which the page gets, so that a path can be written from it.
const MESSAGE_SHOWN: usize = 2000;
const NO_POINTS: &str = "An email connector has no data points of its own.";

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
    /// Of an email connector `starttls`, `tls` or `none`; of an OPC UA one `none`, `sign` or `signEncrypt`.
    security: Option<String>,
    /// Of an OPC UA server.
    address: Option<String>,
    from: Option<String>,
    from_name: Option<String>,
    per_hour: Option<u32>,
    /// Of an SNMP device, `1` or `2c`.
    version: Option<String>,
    /// Of an SNMP device; left out: as it is, null: no traps are taken.
    #[serde(default, deserialize_with = "given")]
    trap_port: Option<Option<u32>>,
}

/// A field that was sent, also as null.
fn given<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Option<u32>>, D::Error> {
    Option::<u32>::deserialize(from).map(Some)
}

/// The fields of `before` with what was asked for in their place.
fn asked_kind(asked: &Asked, before: &Kind) -> Result<Kind, ApiError> {
    Ok(match before {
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
        Kind::Email(old) => {
            let mut e = Email::clone(old);
            e.security = security_of(asked, e.security)?;
            e.any_certificate = asked.any_certificate.unwrap_or(e.any_certificate);
            e.host = asked.host.clone().unwrap_or(e.host);
            e.user = asked.user.clone().unwrap_or(e.user);
            e.from = asked.from.clone().unwrap_or(e.from);
            e.from_name = asked.from_name.clone().unwrap_or(e.from_name);
            e.per_hour = asked.per_hour.unwrap_or(e.per_hour);
            e.port = asked.port.unwrap_or(match (e.port, e.security) {
                (0, Security::Starttls) => SUBMISSION_PORT,
                (0, Security::Tls) => SMTPS_PORT,
                (0, Security::None) => SMTP_PORT,
                (port, _) => port,
            });
            e.secret = asked.secret.clone().unwrap_or_default();
            Kind::Email(Box::new(e))
        }
        Kind::OpcUa(old) => {
            let mut o = OpcUa::clone(old);
            o.address = asked.address.clone().unwrap_or(o.address);
            o.security = security_of(asked, o.security)?;
            o.any_certificate = asked.any_certificate.unwrap_or(o.any_certificate);
            o.user = asked.user.clone().unwrap_or(o.user);
            o.secret = asked.secret.clone().unwrap_or_default();
            Kind::OpcUa(Box::new(o))
        }
        Kind::Snmp(old) => {
            let mut s = Snmp::clone(old);
            s.host = asked.host.clone().unwrap_or(s.host);
            s.port = asked.port.unwrap_or(match s.port {
                0 => SNMP_PORT,
                port => port,
            });
            if let Some(said) = &asked.version {
                s.version = serde_json::from_value(Value::String(said.clone())).map_err(|_| bad("SNMP is spoken in version 1 or 2c."))?;
            }
            s.trap_port = asked.trap_port.unwrap_or(s.trap_port);
            s.secret = asked.secret.clone().unwrap_or_default();
            Kind::Snmp(Box::new(s))
        }
    })
}

/// The security asked for, of the kind of its connector; `old` without one.
fn security_of<T: serde::de::DeserializeOwned>(asked: &Asked, old: T) -> Result<T, ApiError> {
    match &asked.security {
        None => Ok(old),
        Some(said) => serde_json::from_value(Value::String(said.clone())).map_err(|_| bad("A connector of this kind does not know this security.")),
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
        (Kind::Email(old), Kind::Email(new)) => {
            let trimmed = |text: &str| text.trim().to_string();
            let tidied = Email { host: trimmed(&new.host), user: trimmed(&new.user), from: trimmed(&new.from), from_name: trimmed(&new.from_name), any_certificate: new.any_certificate && new.security != Security::None, secret: old.secret.clone(), ..(**new).clone() };
            new.secret.value.is_empty() && tidied == **old
        }
        (Kind::OpcUa(old), Kind::OpcUa(new)) => {
            let protected = new.security != xopcua::Security::None || !new.user.trim().is_empty();
            let tidied = OpcUa { address: new.address.trim().to_string(), user: new.user.trim().to_string(), any_certificate: new.any_certificate && protected, secret: old.secret.clone(), ..(**new).clone() };
            new.secret.value.is_empty() && tidied == **old
        }
        (Kind::Snmp(old), Kind::Snmp(new)) => {
            let tidied = Snmp { host: new.host.trim().to_string(), secret: old.secret.clone(), ..(**new).clone() };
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
    match &mut hidden.kind {
        Kind::Mqtt(m) => m.secret.hide(),
        Kind::Email(e) => e.secret.hide(),
        Kind::OpcUa(o) => o.secret.hide(),
        Kind::Snmp(s) => s.secret.hide(),
        Kind::Modbus { .. } => {}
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
        Some("email") => Kind::Email(Default::default()),
        Some("opcUa") => Kind::OpcUa(Default::default()),
        Some("snmp") => Kind::Snmp(Default::default()),
        _ => return Err(refused(bad("A connector is of the kind Modbus, MQTT, email, OPC UA or SNMP."))),
    };
    let kind = asked_kind(&asked, &blank).map_err(refused)?;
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
    let kind = asked_kind(&asked, &before.kind).inspect_err(|e| note_refused(&app, &who, "Connector changed", &before.name, e))?;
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
        (Kind::Email(old), Kind::Email(new)) => {
            said(parts, "host", json!(old.host), json!(new.host));
            said(parts, "port", json!(old.port), json!(new.port));
            said(parts, "encryption", json!(old.security), json!(new.security));
            switched(parts, "untrusted certificate", old.any_certificate, new.any_certificate);
            said(parts, "user", json!(old.user), json!(new.user));
            if old.secret != new.secret {
                parts.push("password changed".to_string());
            }
            said(parts, "sender", json!(old.from), json!(new.from));
            said(parts, "sender name", json!(old.from_name), json!(new.from_name));
            said(parts, "emails per hour", json!(old.per_hour), json!(new.per_hour));
        }
        (Kind::OpcUa(old), Kind::OpcUa(new)) => {
            said(parts, "address", json!(old.address), json!(new.address));
            said(parts, "security", json!(old.security), json!(new.security));
            switched(parts, "untrusted certificate", old.any_certificate, new.any_certificate);
            said(parts, "user", json!(old.user), json!(new.user));
            if old.secret != new.secret {
                parts.push("password changed".to_string());
            }
        }
        (Kind::Snmp(old), Kind::Snmp(new)) => {
            said(parts, "host", json!(old.host), json!(new.host));
            said(parts, "port", json!(old.port), json!(new.port));
            said(parts, "version", json!(old.version), json!(new.version));
            if old.secret != new.secret {
                parts.push("community changed".to_string());
            }
            said(parts, "trap port", json!(old.trap_port), json!(new.trap_port));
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

/// `POST /api/connectors/{id}/test`: connects to the device or signs in at the broker, the mail
/// or the OPC UA server and closes again; nothing is read, written, published or sent there. Of an SNMP device it
/// asks how long it is up, as there is nothing to connect to. `{ok, said}`.
pub async fn test(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "connector tests", TESTS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let gone = || not_found(WHAT);
    let tried = match &c.kind {
        Kind::Modbus { .. } => xmodbus::reach(&c.modbus().ok_or_else(gone)?).await.map(|()| "The device can be reached".to_string()),
        Kind::Mqtt(m) => xmqtt::once(&c.mqtt().ok_or_else(gone)?, None).await.map(|()| if m.user.is_empty() { "The broker can be reached".to_string() } else { "The broker can be reached and took the sign-in".to_string() }),
        Kind::Email(e) => {
            let tried = xmail::check(&c.email().ok_or_else(gone)?).await;
            // A mail connector may not be used for days: what a try finds is how it is.
            app.connectors.said(c.id, c.modified, 0, tried.as_ref().err().and_then(|f| f.miss.map(|miss| (miss, f.said.as_str()))));
            tried.map(|()| if e.user.is_empty() { "The mail server can be reached".to_string() } else { "The mail server can be reached and took the sign-in".to_string() }).map_err(|f| f.said)
        }
        Kind::OpcUa(o) => xopcua::test(app.store.folder(), o).await.map(|()| if o.user.is_empty() { "The server can be reached".to_string() } else { "The server can be reached and took the sign-in".to_string() }),
        Kind::Snmp(_) => app.xrules.test_agent(&c.snmp().ok_or_else(gone)?).await,
    };
    let (ok, said) = match tried {
        Ok(said) => (true, said),
        Err(said) => (false, said),
    };
    Ok(Json(json!({ "ok": ok, "said": said })))
}

#[derive(Deserialize)]
pub struct Mailed {
    to: Option<String>,
}

/// `POST /api/connectors/{id}/mail` `{to}`: sends a test email, which counts for the hourly limit
/// of the connector. `{ok, said}`.
pub async fn send_mail(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Mailed>) -> R {
    not_too_often(&me.user, "connector tests", TESTS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let server = c.email().ok_or_else(|| conflict("Only an email connector sends a test email."))?;
    if !c.enabled {
        return Err(conflict("This connector is switched off. Switch it on to send with it."));
    }
    let to = asked.to.as_deref().unwrap_or("").trim().to_string();
    if !xmail::is_address(&to) {
        return Err(bad("A test email is sent to one email address."));
    }
    let detail = format!("{}: to {to}", c.name);
    if let Err(why) = app.connectors.take_a_send(c.id) {
        note_refused(&app, &who, "Test email sent", &detail, &why);
        app.connectors.trouble(c.id, c.modified, Doing::Send, TEST_EMAIL, "Test email", &why);
        return Ok(Json(json!({ "ok": false, "said": why })));
    }
    let letter = xmail::Letter { to: vec![to], subject: "Test email of OpenXClient".to_string(), text: format!("This is a test email of OpenXClient, sent by the connector “{}”.", c.name), pictures: vec![] };
    // On a task of its own: what was sent has its entry also when the page no longer waits.
    let sending = crate::log::spawn(async move {
        let sent = xmail::send(&server, &letter).await;
        app.connectors.said(c.id, c.modified, 0, sent.as_ref().err().and_then(|f| f.miss.map(|miss| (miss, f.said.as_str()))));
        if sent.as_ref().is_err_and(xmail::Failed::unsent) {
            app.connectors.give_back_a_send(c.id);
        }
        let sent = sent.map(|_| ()).map_err(|failed| failed.said);
        match &sent {
            Ok(()) => app.connectors.went_well(c.id, c.modified, Doing::Send, TEST_EMAIL),
            Err(why) => app.connectors.trouble(c.id, c.modified, Doing::Send, TEST_EMAIL, "Test email", why),
        }
        note(&app, &who, "Test email sent", &detail, &sent);
        match sent {
            Ok(()) => json!({ "ok": true, "said": "The test email was sent" }),
            Err(why) => json!({ "ok": false, "said": why }),
        }
    });
    Ok(Json(sending.await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The test email could not be sent"))?))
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
    opcua: Option<Value>,
    snmp: Option<Value>,
    /// To read an OID of an SNMP device once, without saying what a point would make of it.
    oid: Option<String>,
    modified: Option<DateTime<Utc>>,
}

fn has_points(c: &Connector) -> Result<(), ApiError> {
    if c.email().is_some() {
        return Err(bad(NO_POINTS));
    }
    Ok(())
}

/// What the point is to be, checked: the block of the kind of its connector and no other. `name` is in the sentences.
fn takes_of(c: &Connector, modbus: Option<Value>, mqtt: Option<Value>, opcua: Option<Value>, snmp: Option<Value>, kind: PointKind, name: &str) -> Result<Takes, ApiError> {
    let unfilled = || bad("What this data point reads is not filled in as it must be.");
    match &c.kind {
        Kind::Email(_) => Err(bad(NO_POINTS)),
        Kind::Modbus { .. } | Kind::Mqtt(_) | Kind::OpcUa(_) if snmp.is_some() => Err(bad("Only a data point of an SNMP connector reads an OID.")),
        Kind::Snmp(_) if modbus.is_some() || mqtt.is_some() || opcua.is_some() => Err(bad("A data point of an SNMP connector reads an OID, no register, topic or node.")),
        Kind::Snmp(_) if !matches!(kind, PointKind::Number | PointKind::Text) => Err(bad("A data point of an SNMP connector holds a number or a text.")),
        Kind::Snmp(_) => {
            let mut item: Item = snmp.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
            item.fit(kind);
            item.tidy_and_check(name).map_err(bad)?;
            Ok(Takes::snmp(kind, item))
        }
        Kind::Modbus { .. } if mqtt.is_some() => Err(bad("A data point of a Modbus connector reads a register, it hears no topic.")),
        Kind::Modbus { .. } if opcua.is_some() => Err(bad("A data point of a Modbus connector reads a register, it reads no node.")),
        Kind::Modbus { .. } if matches!(kind, PointKind::Object(_)) => Err(bad("A data point of a Modbus connector holds a number or is on or off.")),
        Kind::Modbus { .. } => {
            let mut register: Register = modbus.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
            register.tidy_and_check(name).map_err(bad)?;
            Ok(Takes::modbus(register))
        }
        Kind::Mqtt(_) if modbus.is_some() => Err(bad("A data point of an MQTT connector hears a topic, it reads no register.")),
        Kind::Mqtt(_) if opcua.is_some() => Err(bad("A data point of an MQTT connector hears a topic, it reads no node.")),
        Kind::Mqtt(_) => {
            let mut topic: Topic = mqtt.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
            topic.fit(kind);
            topic.tidy_and_check(name).map_err(bad)?;
            if let PointKind::Object(of) = kind {
                if topic.paths.len() != of.fields.len() {
                    let named: Vec<String> = of.fields.iter().map(|f| f.name.to_lowercase()).collect();
                    return Err(bad(format!("\"{name}\" needs a path for the {}.", named.join(" and one for the "))));
                }
            }
            Ok(Takes::mqtt(kind, topic))
        }
        Kind::OpcUa(_) if modbus.is_some() || mqtt.is_some() => Err(bad("A data point of an OPC UA connector reads a node, no register and no topic.")),
        Kind::OpcUa(_) if matches!(kind, PointKind::Object(_)) => Err(bad("A data point of an OPC UA connector holds a number, on or off, or a text.")),
        Kind::OpcUa(_) => {
            let mut node: xopcua::Node = opcua.and_then(|v| serde_json::from_value(v).ok()).ok_or_else(unfilled)?;
            node.fit(kind);
            node.tidy_and_check(name).map_err(bad)?;
            Ok(Takes::opcua(kind, node))
        }
    }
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
        PointRefused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
        _ => not_found("This data point"),
    }
}

/// What a new point reads, in words for Activity.
fn read_words(p: &Point) -> String {
    match &p.reads {
        Some(Reads::Mqtt(t)) if !t.paths.is_empty() => format!("topic {}, paths {}", t.topic, t.paths.join(", ")),
        Some(Reads::Mqtt(t)) if t.path.is_empty() => format!("topic {}", t.topic),
        Some(Reads::Mqtt(t)) => format!("topic {}, path {}", t.topic, t.path),
        Some(Reads::OpcUa(n)) => format!("node {}", n.node),
        Some(Reads::Snmp(item)) => format!("OID {}", item.oid),
        Some(Reads::Modbus(register)) => {
            let read = json!(register);
            format!("unit {}, {} {}", read["unit"], read["table"].as_str().unwrap_or(""), read["address"])
        }
        None => String::new(),
    }
}

/// What a change of a point changed, for Activity.
fn changes_of(before: &Point, after: &Point) -> String {
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    if before.unit != after.unit {
        parts.push(format!("unit: {} -> {}", json!(before.unit), json!(after.unit)));
    }
    if before.kind != after.kind {
        parts.push(format!("holds: {} -> {}", json!(before.kind), json!(after.kind)));
    }
    let read = |p: &Point| match &p.reads {
        Some(Reads::Modbus(register)) => json!(register),
        Some(Reads::Mqtt(topic)) => json!(topic),
        Some(Reads::OpcUa(node)) => json!(node),
        Some(Reads::Snmp(item)) => json!(item),
        None => Value::Null,
    };
    let (old, new) = (read(before), read(after));
    // Of what is read the unit is the device's, not the one a number is shown with.
    for (key, value) in new.as_object().into_iter().flatten() {
        if old[key] != *value {
            let what = match key.as_str() {
                "unit" => "Modbus unit",
                "on" => "word for on",
                "off" => "word for off",
                "to" => "sent to",
                "oid" => "OID",
                key => key,
            };
            parts.push(format!("{what}: {} -> {value}", old[key]));
        }
    }
    parts.join("; ")
}

/// A new point as it was asked for, checked: its name, the unit of its value and what it reads.
fn new_point(c: &Connector, asked: PointAsked) -> Result<(String, String, Takes), ApiError> {
    let name = name_of(asked.name.as_deref(), "A data point", POINT_NAME_MOST)?;
    let kind = kind_of(asked.kind.as_deref())?;
    let unit = unit_of(asked.unit.as_deref().unwrap_or(""))?;
    let takes = takes_of(c, asked.modbus, asked.mqtt, asked.opcua, asked.snmp, kind, &name)?;
    Ok((name, unit, takes))
}

/// The point `before` as it was asked to be, checked as a new one, and that nobody changed it meanwhile.
fn changed_point(app: &App, c: &Connector, before: &Point, asked: PointAsked) -> Result<(Uuid, String, String, Takes), ApiError> {
    let seen = must_name_modified(asked.modified)?;
    unchanged_since(Some(seen), before.modified, "This data point", OPEN_AGAIN)?;
    let name = name_of(asked.name.as_deref(), "A data point", POINT_NAME_MOST)?;
    let unit = asked.unit.as_deref().map_or_else(|| Ok(before.unit.clone()), unit_of)?;
    let kind = asked.kind.as_deref().map_or(Ok(before.kind), |kind| kind_of(Some(kind)))?;
    let takes = takes_of(c, asked.modbus, asked.mqtt, asked.opcua, asked.snmp, kind, &name)?;
    // A node of a rule fits what the point holds, and nothing else.
    if takes.kind != before.kind {
        // What shows a point is made for what it holds: a map moves a position and a dashboard draws the rest.
        if let Some(PointKind::Object(of)) = [before.kind, takes.kind].into_iter().find(|k| matches!(k, PointKind::Object(_))) {
            return Err(conflict(format!("A data point does not change to or from a {}. Make a new one.", of.name.to_lowercase())));
        }
        if let Some(rule) = app.xrules.uses_point(before.id) {
            return Err(conflict(format!("This data point is used by the rule “{rule}”, so what it holds stays as it is. Take it out of the rule first.")));
        }
    }
    if before.reads.as_ref().is_some_and(Reads::writable) && !takes.reads.writable() {
        if let Some(rule) = app.xrules.writes_point(before.id) {
            return Err(conflict(format!("This data point is changed by the rule “{rule}”, so rules must be able to write it. Take it out of the rule first.")));
        }
    }
    Ok((before.id, name, unit, takes))
}

/// `POST /api/connectors/{id}/points`: a new data point that reads a value of the device.
pub async fn add_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<PointAsked>) -> R {
    not_too_often(&me.user, POINT_CHANGES, POINT_CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    let shown = format!("{} / {}", c.name, asked.name.as_deref().unwrap_or("").trim());
    let made = new_point(&c, asked).and_then(|new| app.points.add_read_points(id, vec![new]).map_err(|(_, why)| point_refusal(why, &shown)));
    let made = made.inspect_err(|e| note_refused(&app, &who, "Data point created", &cut(&shown, 600), e))?;
    app.xrules.points_changed();
    let p = made.first().ok_or_else(|| not_found("This data point"))?;
    app.store.audit(&who, "Data point created", &format!("{}: {}", p.shown, read_words(p)), true);
    Ok(Json(told(p)))
}

/// `PUT /api/connectors/{id}/points/{point}`: name, unit and what is read.
pub async fn change_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, point)): Path<(Uuid, Uuid)>, Json(asked): Json<PointAsked>) -> R {
    not_too_often(&me.user, POINT_CHANGES, POINT_CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    has_points(&c)?;
    let before = value_point(&app, id, point)?;
    let shown = format!("{} / {}", c.name, asked.name.as_deref().unwrap_or("").trim());
    let changed = changed_point(&app, &c, &before, asked).and_then(|new| app.points.edit_read_points(vec![new]).map_err(|(_, why)| point_refusal(why, &shown)));
    let changed = changed.inspect_err(|e| note_refused(&app, &who, "Data point changed", &before.shown, e))?;
    let after = changed.first().ok_or_else(|| not_found("This data point"))?;
    if after.modified != before.modified {
        app.xrules.points_changed();
        app.store.audit(&who, "Data point changed", &format!("{}: {}", before.shown, cut(&changes_of(&before, after), 600)), true);
    }
    Ok(Json(told(after)))
}

/// Several data points of one connector at once: one of the three.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum Many {
    Add(Vec<PointAsked>),
    Change(Vec<OneOfMany>),
    Remove(Vec<Uuid>),
}

#[derive(Deserialize)]
pub struct OneOfMany {
    id: Uuid,
    #[serde(flatten)]
    asked: PointAsked,
}

/// A refusal of one of several points, which says which one it is about.
fn about(e: ApiError, name: &str) -> ApiError {
    let said = e.1["error"].as_str().unwrap_or_default();
    if said.contains(name) { e } else { fail(e.0, format!("{}: {said}", cut(name, POINT_NAME_MOST))) }
}

/// `POST /api/connectors/{id}/points/many` `{add | change | remove: […]}`: all of them or none, with one Activity entry.
pub async fn many_points(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Many>) -> R {
    not_too_often(&me.user, POINT_CHANGES, POINT_CHANGES_A_MINUTE)?;
    let (action, count) = match &asked {
        Many::Add(all) => ("Data points created", all.len()),
        Many::Change(all) => ("Data points changed", all.len()),
        Many::Remove(all) => ("Data points deleted", all.len()),
    };
    if !(1..=CONNECTOR_POINTS_AT_MOST).contains(&count) {
        return Err(bad(format!("One to {CONNECTOR_POINTS_AT_MOST} data points at once.")));
    }
    let on = match &asked {
        Many::Remove(ids) => {
            let (store, ids) = (app.store.clone(), ids.clone());
            tokio::task::spawn_blocking(move || showing(&store, &ids)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards and maps could not be read"))?
        }
        _ => vec![],
    };
    let _editing = app.store.editing();
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    has_points(&c)?;
    let done = match asked {
        Many::Add(all) => add_many(&app, &c, all),
        Many::Change(all) => change_many(&app, &c, all),
        Many::Remove(ids) => remove_many(&app, &c, ids),
    };
    let (points, words) = done.inspect_err(|e| note_refused(&app, &who, action, &c.name, e))?;
    if !words.is_empty() {
        app.xrules.points_changed();
        let shown = if on.is_empty() { String::new() } else { format!("; shown on {}", cut(&on.join(", "), 600)) };
        app.store.audit(&who, action, &format!("{}: {}: {}{shown}", c.name, words.len(), cut(&words.join(", "), 600)), true);
    }
    let mut out = json!({ "ok": true });
    if !points.is_empty() {
        out["points"] = json!(points.iter().map(told).collect::<Vec<_>>());
    }
    if !on.is_empty() {
        out["shown"] = json!(on);
    }
    Ok(Json(out))
}

/// The points as they are now, and what Activity says of each that is another than before.
type Done = Result<(Vec<Point>, Vec<String>), ApiError>;

fn add_many(app: &App, c: &Connector, all: Vec<PointAsked>) -> Done {
    let new = all.into_iter().map(|asked| {
        let name = asked.name.as_deref().unwrap_or("").trim().to_string();
        new_point(c, asked).map_err(|e| about(e, &name))
    }).collect::<Result<Vec<_>, _>>()?;
    let names: Vec<String> = new.iter().map(|(name, ..)| format!("{} / {name}", c.name)).collect();
    let made = app.points.add_read_points(c.id, new).map_err(|(at, why)| point_refusal(why, names.get(at).map_or("", String::as_str)))?;
    let words = made.iter().map(|p| format!("{} ({})", p.name, read_words(p))).collect();
    Ok((made, words))
}

fn change_many(app: &App, c: &Connector, all: Vec<OneOfMany>) -> Done {
    let (mut before, mut new) = (vec![], vec![]);
    for one in all {
        let p = value_point(app, c.id, one.id)?;
        if before.iter().any(|other: &Point| other.id == p.id) {
            return Err(bad(format!("{} is there twice.", p.name)));
        }
        new.push(changed_point(app, c, &p, one.asked).map_err(|e| about(e, &p.name))?);
        before.push(p);
    }
    let names: Vec<String> = new.iter().map(|(_, name, ..)| format!("{} / {name}", c.name)).collect();
    let after = app.points.edit_read_points(new).map_err(|(at, why)| point_refusal(why, names.get(at).map_or("", String::as_str)))?;
    let words = before.iter().zip(&after).filter(|(old, new)| old.modified != new.modified).map(|(old, new)| format!("{} ({})", old.name, changes_of(old, new))).collect();
    Ok((after, words))
}

/// None goes while a rule uses one of them.
fn remove_many(app: &App, c: &Connector, ids: Vec<Uuid>) -> Done {
    let mut names = vec![];
    for id in &ids {
        let p = value_point(app, c.id, *id)?;
        if let Some(rule) = app.xrules.uses_point(*id) {
            return Err(conflict(format!("The data point “{}” is used by the rule “{rule}”. Take it out of the rule first.", p.name)));
        }
        names.push(p.name);
    }
    app.points.remove_read_points(&ids).map_err(|why| point_refusal(why, &c.name))?;
    Ok((vec![], names))
}

/// `DELETE /api/connectors/{id}/points/{point}`. One that a rule uses stays; a dashboard or a map that shows one is named
/// by the answer and Activity (`shown`).
pub async fn remove_point(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path((id, point)): Path<(Uuid, Uuid)>) -> R {
    not_too_often(&me.user, POINT_CHANGES, POINT_CHANGES_A_MINUTE)?;
    let store = app.store.clone();
    let on = tokio::task::spawn_blocking(move || showing(&store, &[point])).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards and maps could not be read"))?;
    let _editing = app.store.editing();
    let p = value_point(&app, id, point)?;
    if let Some(rule) = app.xrules.uses_point(point) {
        let refused = conflict(format!("This data point is used by the rule “{rule}”. Take it out of the rule first."));
        note_refused(&app, &who, "Data point deleted", &p.shown, &refused);
        return Err(refused);
    }
    let written = app.points.remove_read_points(&[point]).map_err(|why| point_refusal(why, &p.shown));
    let detail = if on.is_empty() { p.shown.clone() } else { format!("{}; shown on {}", p.shown, cut(&on.join(", "), 600)) };
    note(&app, &who, "Data point deleted", &detail, &written);
    written?;
    app.xrules.points_changed();
    if on.is_empty() {
        return super::done();
    }
    Ok(Json(json!({ "ok": true, "shown": on })))
}

#[derive(Deserialize)]
pub struct Looked {
    /// With + and # where wanted; none: all topics.
    filter: Option<String>,
}

/// `POST /api/connectors/{id}/topics`: listens at the broker for 5 s and keeps nothing. `{ok, values: [{topic, path, kind, said}],
/// more}`, or `{ok: false, said}` why nothing could be heard.
pub async fn find_topics(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Looked>) -> R {
    not_too_often(&me.user, "XRules value readings", READINGS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    has_points(&c)?;
    if c.mqtt().is_none() {
        return Err(bad("Only an MQTT connector has topics."));
    }
    let filter = asked.filter.as_deref().map(str::trim).filter(|f| !f.is_empty()).unwrap_or("#");
    xmqtt::filter_says(filter).map_err(bad)?;
    Ok(Json(match app.xrules.find_topics(id, filter).await {
        Ok(found) => {
            let values: Vec<Value> = found.values.iter().map(|((topic, path), value)| json!({ "topic": topic, "path": path, "kind": value.kind(), "said": cut(&text_of(value), 200) })).collect();
            json!({ "ok": true, "values": values, "more": found.more })
        }
        Err(said) => json!({ "ok": false, "said": said }),
    }))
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
    // An OID by itself is shown as the device has it.
    let as_kind = asked.kind.is_some().then_some(kind);
    let snmp = asked.snmp.or_else(|| asked.oid.map(|oid| json!({ "oid": oid })));
    let takes = takes_of(&c, asked.modbus, asked.mqtt, asked.opcua, snmp, kind, name)?;
    Ok(Json(match takes.reads {
        Reads::Modbus(register) => answer(app.xrules.read_now(id, &register).await),
        Reads::Mqtt(topic) => match app.xrules.hear_now(id, &topic).await {
            Ok(payload) => {
                let mut out = answer(topic.value(&Arrived::new(&topic.topic, &payload), kind).map(|value| text_of(&value)));
                out["message"] = json!(String::from_utf8_lossy(&payload).chars().take(MESSAGE_SHOWN).collect::<String>());
                out
            }
            Err(said) => answer(Err(said)),
        },
        Reads::OpcUa(node) => answer(app.xrules.node_now(app.store.folder(), id, &node, kind).await.map(|value| text_of(&value))),
        Reads::Snmp(item) => answer(app.xrules.snmp_now(id, &item, as_kind).await),
    }))
}

#[derive(Deserialize)]
pub struct Under {
    /// The node whose children are asked for; none: the Objects folder.
    node: Option<String>,
    /// Of an SNMP device: where its values are walked from; none: `xsnmp::WALK_FROM`.
    oid: Option<String>,
}

/// `POST /api/connectors/{id}/nodes` `{node?}`: asks the OPC UA server for the nodes under one and keeps nothing.
/// `{ok, nodes: [{node, name, folder, type, value}], cut}`, or `{ok: false, said}` why there are none. Of an SNMP device
/// `{oid?}` walks its values under an OID: `{ok, rows: [{oid, type, value}], cut}`.
pub async fn find_nodes(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Under>) -> R {
    not_too_often(&me.user, "XRules value readings", READINGS_A_MINUTE)?;
    let c = app.connectors.get(id).ok_or_else(|| not_found(WHAT))?;
    has_points(&c)?;
    if c.snmp().is_some() {
        let start = asked.oid.as_deref().map(str::trim).filter(|oid| !oid.is_empty()).unwrap_or(xsnmp::WALK_FROM);
        let start = Oid::parse(start).ok_or_else(|| bad("An OID is numbers with dots, such as 1.3.6.1.2.1."))?;
        return Ok(Json(match app.xrules.walk_now(id, &start).await {
            Ok(found) => json!({ "ok": true, "rows": found.rows, "cut": found.cut }),
            Err(said) => json!({ "ok": false, "said": said }),
        }));
    }
    if c.opcua().is_none() {
        return Err(bad("Only an OPC UA connector has nodes."));
    }
    let parent = match asked.node.as_deref().map(str::trim).filter(|node| !node.is_empty()) {
        Some(node) => Some(xopcua::node_id(node).ok_or_else(|| bad("A node is a node id such as ns=2;s=Counter or i=2258."))?),
        None => None,
    };
    Ok(Json(match app.xrules.find_nodes(app.store.folder(), id, parent).await {
        Ok(found) => json!({ "ok": true, "nodes": found.nodes, "cut": found.cut }),
        Err(said) => json!({ "ok": false, "said": said }),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_of_points_being_edited_does_not_use_up_the_changes_of_our_own_data_points() {
        let user = "counted-apart-user";
        for _ in 0..=super::super::points::CHANGES_A_MINUTE {
            assert!(not_too_often(user, POINT_CHANGES, POINT_CHANGES_A_MINUTE).is_ok());
        }
        assert!(not_too_often(user, super::super::points::CHANGES, super::super::points::CHANGES_A_MINUTE).is_ok());
    }
}
