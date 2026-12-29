//! Connectors: a connection to a device that is set up once and that the nodes of XRules choose
//! from a list: Modbus TCP (xmodbus.rs) and MQTT brokers (xmqtt.rs). How a connector is comes from real use only (`said`,
//! `state`); nothing of that is kept in the database.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::store::Store;
use crate::xhttp;
use crate::xmodbus::{device_of, Target};
use crate::xmqtt;

pub const AT_MOST_OF_A_KIND: usize = 32;
pub const NAME_MOST: usize = 60;
const HOST_AT_MOST: usize = 253;
pub const MODBUS_PORT: u32 = 502;
pub const MQTT_PORT: u32 = 1883;
pub const MQTTS_PORT: u32 = 8883;
const PASSWORD_AGAIN: &str = "Type the password again: it is kept for the broker, the user and the certificate check it was typed for.";

/// What a connector is of, with the fields of that kind.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Kind {
    Modbus { host: String, port: u32 },
    Mqtt(Box<Mqtt>),
}

/// An MQTT broker.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Mqtt {
    pub host: String,
    pub port: u32,
    pub tls: bool,
    pub any_certificate: bool,
    /// Empty: no sign-in.
    pub user: String,
    pub secret: xhttp::Secret,
    /// Where "online" and "offline" are kept; empty: nowhere.
    pub status_topic: String,
}

impl Mqtt {
    /// A kept password belongs to the broker, the user and the check of the certificate it was typed
    /// for: another broker, or whoever stands in for one once the connection is open, must not get it.
    fn keep(&mut self, old: Option<&Mqtt>) -> Result<(), &'static str> {
        if self.user.is_empty() {
            return Ok(());
        }
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        let other = |o: &Mqtt| device_of(&o.host, o.port) != device_of(&self.host, self.port) || o.user != self.user || (o.tls && !self.tls) || (self.any_certificate && !o.any_certificate);
        if self.secret.value.is_empty() && old.is_some_and(other) {
            return Err(PASSWORD_AGAIN);
        }
        self.secret.keep(old.map(|o| &o.secret));
        Ok(())
    }
}

impl Kind {
    /// As a page names it.
    pub fn tag(&self) -> &'static str {
        match self {
            Kind::Modbus { .. } => "modbus",
            Kind::Mqtt(_) => "mqtt",
        }
    }

    /// As a sentence names it.
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Modbus { .. } => "Modbus",
            Kind::Mqtt(_) => "MQTT",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Connector {
    pub id: Uuid,
    pub name: String,
    pub enabled: bool,
    /// The last change: what two people who edit are compared by, and what an exchange with the
    /// device that began before it is told by.
    pub modified: DateTime<Utc>,
    #[serde(flatten)]
    pub kind: Kind,
}

impl Connector {
    /// Where the device of a Modbus connector is.
    pub fn modbus(&self) -> Option<Target> {
        match &self.kind {
            Kind::Modbus { host, port } => Some(Target { host: host.clone(), port: *port }),
            Kind::Mqtt(_) => None,
        }
    }

    /// The broker of an MQTT connector.
    pub fn mqtt(&self) -> Option<xmqtt::Broker> {
        let Kind::Mqtt(m) = &self.kind else { return None };
        Some(xmqtt::Broker { host: m.host.clone(), port: m.port, tls: m.tls, any_certificate: m.any_certificate, user: m.user.clone(), password: m.secret.clone(), status_topic: m.status_topic.clone(), client_id: xmqtt::client_id(self.id) })
    }

    /// `host:port`, for Activity and the log.
    pub fn address(&self) -> String {
        match &self.kind {
            Kind::Modbus { host, port } => device_of(host, *port),
            Kind::Mqtt(m) => device_of(&m.host, m.port),
        }
    }
}

/// Why something was not made or changed.
#[derive(Debug, PartialEq)]
pub enum Refused {
    Gone,
    Full,
    /// Another connector has the name.
    Name,
    /// What the check of the fields says.
    Invalid(&'static str),
    /// The database did not take it: its sentence.
    Store(String),
}

/// How a connector is, from the exchanges with its device; `time` is since when it is that.
#[derive(Debug, Serialize, PartialEq)]
pub struct Health {
    pub ok: bool,
    pub said: String,
    pub time: i64,
}

/// What the last exchange with a unit said; `said` is empty when it went well.
struct Said {
    ok: bool,
    said: String,
    since: i64,
}

struct Held {
    all: HashMap<Uuid, Connector>,
    /// By connector and unit.
    said: HashMap<(Uuid, u32), Said>,
}

impl Held {
    fn taken(&self, but: Option<Uuid>, name: &str) -> bool {
        let name = name.to_lowercase();
        self.all.values().any(|c| Some(c.id) != but && c.name.to_lowercase() == name)
    }

    fn forget(&mut self, id: Uuid) {
        self.said.retain(|(connector, _), _| *connector != id);
    }
}

/// The fields as they are kept, else why they are not taken.
fn tidy(kind: &mut Kind) -> Result<(), &'static str> {
    match kind {
        Kind::Modbus { host, port } => tidy_host(host, *port),
        Kind::Mqtt(m) => {
            tidy_host(&mut m.host, m.port)?;
            m.any_certificate &= m.tls;
            m.user = m.user.trim().to_string();
            if !xhttp::line(&m.user, xhttp::USER_AT_MOST) {
                return Err("The user name of a connector is at most 100 characters, on one line.");
            }
            if m.user.is_empty() {
                m.secret = xhttp::Secret::default();
            }
            if !xhttp::line(&m.secret.value, xhttp::SECRET_AT_MOST) {
                return Err("The password of a connector is at most 500 characters, on one line.");
            }
            m.status_topic = m.status_topic.trim().to_string();
            if !m.status_topic.is_empty() && !xmqtt::topic_ok(&m.status_topic) {
                return Err("The status topic of a connector is one topic, without + and #, at most 300 characters.");
            }
            Ok(())
        }
    }
}

fn tidy_host(host: &mut String, port: u32) -> Result<(), &'static str> {
    *host = host.trim().to_string();
    if host.is_empty() {
        return Err("A connector needs a host.");
    }
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host.as_str());
    match bare.parse::<IpAddr>() {
        // As the address of an HTTP request.
        Ok(ip) if !xhttp::reachable(ip) => return Err("The host of a connector cannot be called."),
        Ok(_) => *host = bare.to_string(),
        Err(_) => {
            if host.len() > HOST_AT_MOST || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
                return Err("The host of a connector is a name or an IP address, without a port or a path.");
            }
        }
    }
    if !(1..=65_535).contains(&port) {
        return Err("The port of a connector is from 1 to 65535.");
    }
    Ok(())
}

/// The password of a broker: kept where none was typed, and sealed.
fn settle(kind: &mut Kind, old: Option<&Kind>) -> Result<(), Refused> {
    let Kind::Mqtt(mqtt) = kind else { return Ok(()) };
    let old = match old {
        Some(Kind::Mqtt(old)) => Some(old.as_ref()),
        _ => None,
    };
    mqtt.keep(old).map_err(Refused::Invalid)?;
    mqtt.secret.seal().map_err(Refused::Store)
}

/// A name for the connector of a host that a rule named: the host, with the port when it is not the
/// usual one, and a number where another has that already.
fn name_for(known: &[Connector], host: &str, port: u32) -> String {
    let whole = if port == MODBUS_PORT { host.to_string() } else { format!("{host}:{port}") };
    let mut name: String = whole.chars().take(NAME_MOST).collect();
    let mut n = 1;
    while known.iter().any(|c| c.name.to_lowercase() == name.to_lowercase()) {
        n += 1;
        let end = format!(" {n}");
        name = whole.chars().take(NAME_MOST.saturating_sub(end.len())).collect::<String>() + &end;
    }
    name
}

/// The connector of this device, made and stored when there is none.
fn connector_for(store: &Store, known: &mut Vec<Connector>, host: &str, port: u32) -> Result<Uuid, String> {
    let device = device_of(host, port);
    if let Some(found) = known.iter().find(|c| c.modbus().is_some_and(|t| t.device() == device)) {
        return Ok(found.id);
    }
    let made = Connector { id: Uuid::new_v4(), name: name_for(known, host, port), enabled: true, modified: Utc::now(), kind: Kind::Modbus { host: host.to_string(), port } };
    store.try_save_connector(&made)?;
    let id = made.id;
    known.push(made);
    Ok(id)
}

/// The Modbus nodes of rules that name a host, as they were written before there were connectors,
/// name a connector instead. Runs at every start, before the rules are read: the model does not
/// take a host any more. The connectors are stored before their rule, so a stop half way is taken up.
fn convert(store: &Store) {
    let mut known = store.connectors();
    let before = known.len();
    for mut rule in store.xrules_as_written() {
        let Some(id) = rule["id"].as_str().and_then(|id| Uuid::parse_str(id).ok()) else { continue };
        let Some(nodes) = rule.get_mut("nodes").and_then(Value::as_array_mut) else { continue };
        let (mut changed, mut failed) = (false, None);
        for node in nodes.iter_mut().filter(|n| matches!(n["kind"].as_str(), Some("modbus" | "modbusWrite"))) {
            let Some(node) = node.as_object_mut().filter(|n| n.contains_key("host")) else { continue };
            let host = node.get("host").and_then(Value::as_str).unwrap_or("").trim().to_string();
            let port = node.get("port").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()).unwrap_or(MODBUS_PORT);
            // An empty host was a draft, and stays one.
            let chosen = if host.is_empty() {
                String::new()
            } else {
                match connector_for(store, &mut known, &host, port) {
                    Ok(connector) => connector.to_string(),
                    Err(said) => {
                        failed = Some(said);
                        break;
                    }
                }
            };
            node.remove("host");
            node.remove("port");
            node.insert("connector".to_string(), json!(chosen));
            changed = true;
        }
        if let Some(said) = failed.or_else(|| if changed { store.try_save_xrule_as_written(id, &rule).err() } else { None }) {
            crate::warn!("a rule could not be changed to use connectors {} {}", crate::log::kv("rule", rule["name"].as_str().unwrap_or("")), crate::log::kv("said", &said));
        }
    }
    let made = known.len().saturating_sub(before);
    if made > 0 {
        crate::info!("connectors made from the Modbus hosts that rules named count={made}");
    }
}

/// The hub. `add`, `edit` and `remove` are called with `store.editing()` held. Its own lock is
/// taken after that of the rules (xengine.rs), never before it.
pub struct Connectors {
    store: Arc<Store>,
    held: Mutex<Held>,
}

impl Connectors {
    pub fn new(store: Arc<Store>) -> Arc<Connectors> {
        convert(&store);
        let all = store.connectors().into_iter().map(|c| (c.id, c)).collect();
        Arc::new(Connectors { store, held: Mutex::new(Held { all, said: HashMap::new() }) })
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every connector, by name.
    pub fn list(&self) -> Vec<Connector> {
        let mut all: Vec<Connector> = self.held().all.values().cloned().collect();
        all.sort_by(|a, b| crate::report::natural(&a.name, &b.name));
        all
    }

    pub fn get(&self, id: Uuid) -> Option<Connector> {
        self.held().all.get(&id).cloned()
    }

    pub fn add(&self, name: String, enabled: bool, mut kind: Kind) -> Result<Connector, Refused> {
        tidy(&mut kind).map_err(Refused::Invalid)?;
        {
            let held = self.held();
            let of_the_kind = held.all.values().filter(|c| std::mem::discriminant(&c.kind) == std::mem::discriminant(&kind)).count();
            if of_the_kind >= AT_MOST_OF_A_KIND {
                return Err(Refused::Full);
            }
            if held.taken(None, &name) {
                return Err(Refused::Name);
            }
        }
        settle(&mut kind, None)?;
        let made = Connector { id: Uuid::new_v4(), name, enabled, modified: Utc::now(), kind };
        self.store.try_save_connector(&made).map_err(Refused::Store)?;
        self.held().all.insert(made.id, made.clone());
        Ok(made)
    }

    /// The connector changed; one that stays as it was is not written.
    pub fn edit(&self, id: Uuid, name: String, enabled: bool, mut kind: Kind) -> Result<Connector, Refused> {
        tidy(&mut kind).map_err(Refused::Invalid)?;
        let before = {
            let held = self.held();
            let Some(before) = held.all.get(&id) else { return Err(Refused::Gone) };
            if held.taken(Some(id), &name) {
                return Err(Refused::Name);
            }
            before.clone()
        };
        settle(&mut kind, Some(&before.kind))?;
        let mut after = Connector { id, name, enabled, modified: before.modified, kind };
        if after == before {
            return Ok(before);
        }
        after.modified = Utc::now();
        self.store.try_save_connector(&after).map_err(Refused::Store)?;
        let mut held = self.held();
        held.all.insert(id, after.clone());
        held.forget(id);
        Ok(after)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), String> {
        self.store.try_delete_connector(id)?;
        let mut held = self.held();
        held.all.remove(&id);
        held.forget(id);
        Ok(())
    }

    /// What an exchange with a unit of the device said. Ignored when the connector was changed
    /// since the exchange began (`modified`).
    pub fn said(&self, id: Uuid, modified: DateTime<Utc>, unit: u32, ok: bool, said: &str) {
        let mut held = self.held();
        if !held.all.get(&id).is_some_and(|c| c.enabled && c.modified == modified) {
            return;
        }
        let said = if ok { "" } else { said };
        if held.said.get(&(id, unit)).is_some_and(|last| last.ok == ok && last.said == said) {
            return;
        }
        held.said.insert((id, unit), Said { ok, said: said.to_string(), since: Utc::now().timestamp_millis() });
    }

    /// How the connector is by the `units` that are in use: a failing one decides. None: it is off,
    /// or nothing was exchanged with it since the start or its last change.
    pub fn state(&self, id: Uuid, units: &HashSet<u32>) -> Option<Health> {
        let held = self.held();
        if !held.all.get(&id)?.enabled {
            return None;
        }
        let mut known: Vec<(u32, &Said)> = held.said.iter().filter(|((c, unit), _)| *c == id && units.contains(unit)).map(|((_, unit), said)| (*unit, said)).collect();
        known.sort_by_key(|(unit, _)| *unit);
        if let Some((unit, failed)) = known.iter().find(|(_, s)| !s.ok) {
            let said = if known.len() > 1 { format!("Unit {unit}: {}", failed.said) } else { failed.said.clone() };
            return Some(Health { ok: false, said, time: failed.since });
        }
        let since = known.iter().map(|(_, s)| s.since).max()?;
        Some(Health { ok: true, said: "Connected".to_string(), time: since })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorders::tests::temp_store;

    fn modbus(host: &str, port: u32) -> Kind {
        Kind::Modbus { host: host.into(), port }
    }

    fn mqtt(host: &str, user: &str, password: &str) -> Kind {
        Kind::Mqtt(Box::new(Mqtt { host: host.into(), port: 1883, user: user.into(), secret: xhttp::Secret { value: password.into(), ..Default::default() }, ..Default::default() }))
    }

    #[test]
    fn a_stored_modbus_connector_still_loads() {
        let old = json!({ "id": Uuid::nil(), "name": "Meter", "enabled": true, "modified": "2026-01-01T00:00:00Z", "kind": "modbus", "host": "192.0.2.1", "port": 502 });
        let read: Connector = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(read.kind, modbus("192.0.2.1", 502));
        assert_eq!(serde_json::to_value(&read).unwrap(), old);
    }

    #[test]
    fn the_password_of_a_broker_is_sealed_and_kept_only_for_what_it_was_typed_for() {
        let store = temp_store("connectors-mqtt");
        let hub = Connectors::new(store.clone());
        let made = hub.add("Broker".into(), true, mqtt("192.0.2.20", "u", "Invented-Pw-1")).unwrap();
        assert_eq!(made.mqtt().unwrap().password.open().as_deref(), Some("Invented-Pw-1"));
        assert!(!serde_json::to_string(&store.connectors()).unwrap().contains("Invented"));
        assert!(!format!("{made:?}").contains("Invented"));
        // Nothing typed: kept, and nothing is written.
        assert_eq!(hub.edit(made.id, "Broker".into(), true, mqtt("192.0.2.20", "u", "")), Ok(made.clone()));
        for (host, user) in [("192.0.2.21", "u"), ("192.0.2.20", "v")] {
            assert_eq!(hub.edit(made.id, "Broker".into(), true, mqtt(host, user, "")), Err(Refused::Invalid(PASSWORD_AGAIN)));
        }
        let moved = hub.edit(made.id, "Broker".into(), true, mqtt("192.0.2.21", "u", "Invented-Pw-2")).unwrap();
        assert_eq!(moved.mqtt().unwrap().password.open().as_deref(), Some("Invented-Pw-2"));
        // No user: no password is kept.
        let open = hub.edit(made.id, "Broker".into(), true, mqtt("192.0.2.22", "", "")).unwrap();
        assert!(!open.mqtt().unwrap().password.there());
    }

    #[test]
    fn hosts_that_rules_named_become_connectors_once() {
        let store = temp_store("connectors-convert");
        let id = Uuid::new_v4();
        let node = |id: &str, kind: &str, more: Value| {
            let mut node = json!({ "id": id, "x": 0, "y": 0, "kind": kind });
            node.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            node
        };
        let rule = json!({ "id": id, "name": "Door", "enabled": false, "modified": "2026-01-01T00:00:00Z", "wires": [], "nodes": [
            node("a", "modbus", json!({ "host": "vms.example", "port": 502, "unit": 3 })),
            node("b", "modbusWrite", json!({ "host": "VMS.Example" })),
            node("c", "modbusWrite", json!({ "host": "vms.example", "port": 1502 })),
            node("d", "modbus", json!({ "host": "", "port": 502 })),
        ] });
        store.try_save_xrule_as_written(id, &rule).unwrap();
        let hub = Connectors::new(store.clone());
        let all = hub.list();
        assert_eq!(all.iter().map(|c| (c.name.as_str(), c.kind.clone(), c.enabled)).collect::<Vec<_>>(), [("vms.example", modbus("vms.example", 502), true), ("vms.example:1502", modbus("vms.example", 1502), true)]);
        let (first, second) = (all[0].id.to_string(), all[1].id.to_string());
        let written = store.xrules_as_written().remove(0);
        assert_eq!(written["modified"], "2026-01-01T00:00:00Z");
        assert_eq!(written["nodes"].as_array().unwrap().iter().map(|n| (n["connector"].as_str().unwrap().to_string(), n.get("host").is_some() || n.get("port").is_some())).collect::<Vec<_>>(), [(first.clone(), false), (first, false), (second, false), (String::new(), false)]);
        assert_eq!(written["nodes"][0]["unit"], 3);
        assert_eq!(store.xrules().len(), 1, "the model reads it");
        // A second start changes nothing.
        let again = Connectors::new(store.clone());
        assert_eq!((again.list(), store.xrules_as_written().remove(0)), (all, written));
    }

    #[test]
    fn a_name_for_a_host_is_unique_and_not_too_long() {
        let taken = [Connector { id: Uuid::new_v4(), name: "a".repeat(NAME_MOST), enabled: true, modified: DateTime::default(), kind: modbus("vms.example", 502) }];
        assert_eq!(name_for(&taken, &"a".repeat(100), 502), format!("{} 2", "a".repeat(NAME_MOST - 2)));
        assert_eq!(name_for(&taken, "192.0.2.10", 1502), "192.0.2.10:1502");
    }

    #[test]
    fn names_are_unique_and_there_are_so_many_of_a_kind_and_no_more() {
        let hub = Connectors::new(temp_store("connectors-most"));
        let first = hub.add("Meter room".into(), true, modbus("192.0.2.1", 502)).unwrap();
        assert_eq!(hub.add("METER ROOM".into(), true, modbus("192.0.2.2", 502)), Err(Refused::Name));
        for n in 1..AT_MOST_OF_A_KIND {
            hub.add(format!("Meter {n}"), true, modbus("192.0.2.2", 502)).unwrap();
        }
        assert_eq!(hub.add("One more".into(), true, modbus("192.0.2.3", 502)), Err(Refused::Full));
        assert_eq!(hub.edit(first.id, "meter 1".into(), true, first.kind.clone()), Err(Refused::Name));
        // Its own name in other letters is not somebody else's; unchanged, nothing is written.
        let renamed = hub.edit(first.id, "METER ROOM".into(), true, first.kind.clone()).unwrap();
        assert!(renamed.modified > first.modified);
        assert_eq!(hub.edit(first.id, "METER ROOM".into(), true, renamed.kind.clone()), Ok(renamed));
        hub.remove(first.id).unwrap();
        assert_eq!((hub.get(first.id), hub.list().len()), (None, AT_MOST_OF_A_KIND - 1));
    }

    #[test]
    fn host_and_port_are_checked_with_a_sentence_each() {
        let said = |host: &str, port: u32| tidy(&mut modbus(host, port));
        assert_eq!(said(" vms.example ", 502), Ok(()));
        assert_eq!(said("[::1]", 502), Ok(()));
        assert_eq!(said("", 502), Err("A connector needs a host."));
        assert_eq!(said("169.254.1.1", 502), Err("The host of a connector cannot be called."));
        assert_eq!(said("224.0.0.1", 502), Err("The host of a connector cannot be called."));
        for host in ["vms.example:502", "a/b", "{source}"] {
            assert_eq!(said(host, 502), Err("The host of a connector is a name or an IP address, without a port or a path."), "{host}");
        }
        for port in [0, 65_536] {
            assert_eq!(said("vms.example", port), Err("The port of a connector is from 1 to 65535."), "{port}");
        }
        let mut kept = modbus(" [0::1] ", 502);
        tidy(&mut kept).unwrap();
        assert_eq!(kept, modbus("0::1", 502));
    }

    #[test]
    fn a_failing_unit_decides_the_state_and_a_change_forgets_it() {
        const SILENT: &str = "The device did not answer in time";
        let hub = Connectors::new(temp_store("connectors-state"));
        let c = hub.add("Meter".into(), true, modbus("192.0.2.1", 502)).unwrap();
        let units = HashSet::from([1, 5]);
        assert_eq!(hub.state(c.id, &units), None);
        hub.said(c.id, c.modified, 1, true, "");
        let first = hub.state(c.id, &units).unwrap();
        assert_eq!((first.ok, first.said.as_str()), (true, "Connected"));
        hub.said(c.id, c.modified, 5, false, SILENT);
        let failed = hub.state(c.id, &units).unwrap();
        assert_eq!((failed.ok, failed.said), (false, format!("Unit 5: {SILENT}")));
        assert_eq!(hub.state(c.id, &HashSet::from([5])).unwrap().said, SILENT);
        assert!(hub.state(c.id, &HashSet::from([1])).unwrap().ok, "a unit no node uses says nothing");
        let renamed = hub.edit(c.id, "Meter 2".into(), true, c.kind.clone()).unwrap();
        // An exchange that began before the change is not taken.
        hub.said(c.id, c.modified, 1, true, "");
        assert_eq!(hub.state(c.id, &units), None);
        hub.said(c.id, renamed.modified, 1, true, "");
        assert!(hub.state(c.id, &units).is_some());
        hub.edit(c.id, "Meter 2".into(), false, c.kind.clone()).unwrap();
        assert_eq!(hub.state(c.id, &units), None);
    }
}
