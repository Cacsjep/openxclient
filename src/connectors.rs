//! Connectors: a connection to a device that is set up once and that the nodes of XRules choose
//! from a list: Modbus TCP (xmodbus.rs) and MQTT brokers (xmqtt.rs). How a connector is comes from real use only (`said`,
//! `state`); nothing of that is kept in the database, but for its two data points (points.rs): "Connected" and "Last
//! error". The troubles of the last hours are in memory.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::points::{Now, Points, What};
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
/// "Connected" goes off after this many failures in a row of the whole connector, and a "Modbus value" node or a
/// unit waits after as many.
pub const FAILED_TIMES: u32 = 3;
/// Errors kept of one connector, and troubles that go on which are remembered, of all.
const ERRORS_AT_MOST: usize = 20;
const GOING_AT_MOST: usize = 500;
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

/// Why nothing answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Miss {
    /// No connection could be made.
    Connect,
    /// A connection was made and nothing came that is an answer.
    Silent,
    /// The sign-in was refused.
    SignIn,
}

/// What was being done when something went wrong.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Doing {
    Connect,
    Read,
    Write,
    Listen,
    Send,
}

/// One trouble of a connector: since `time`, and how often and until when it went on.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Trouble {
    pub time: i64,
    pub last: i64,
    pub times: u64,
    pub doing: Doing,
    /// The title of the node, of a topic the topic; empty for connecting.
    pub of: String,
    pub said: String,
    #[serde(skip)]
    serial: u64,
}

/// What a node or topic last failed with, while that goes on: the entry that counts it.
struct Going {
    of: String,
    said: String,
    serial: u64,
}

/// What tells whether the connector is connected.
#[derive(Default)]
struct Reach {
    /// Failures in a row.
    fails: u32,
    /// By unit, whether its last exchange was answered.
    answered: HashMap<u32, bool>,
}

#[derive(Default)]
struct Held {
    all: HashMap<Uuid, Connector>,
    /// By connector and unit.
    said: HashMap<(Uuid, u32), Said>,
    reach: HashMap<Uuid, Reach>,
    /// Newest first, at most `ERRORS_AT_MOST` of a connector.
    errors: HashMap<Uuid, VecDeque<Trouble>>,
    /// By connector, what was done and the node or topic that did it.
    going: HashMap<(Uuid, Doing, String), Going>,
    /// Tells every entry of `errors` from the others.
    serial: u64,
}

impl Held {
    fn taken(&self, but: Option<Uuid>, name: &str) -> bool {
        let name = name.to_lowercase();
        self.all.values().any(|c| Some(c.id) != but && c.name.to_lowercase() == name)
    }

    fn forget(&mut self, id: Uuid) {
        self.said.retain(|(connector, _), _| *connector != id);
    }

    /// Whether an exchange that began when the connector was last changed at `modified` still counts.
    fn counts(&self, id: Uuid, modified: DateTime<Utc>) -> bool {
        self.all.get(&id).is_some_and(|c| c.enabled && c.modified == modified)
    }

    /// The entry goes on: it counts one more. One that fell off the list is not made again.
    fn count_up(&mut self, id: Uuid, serial: u64, now: i64) {
        if let Some(entry) = self.errors.get_mut(&id).and_then(|all| all.iter_mut().find(|e| e.serial == serial)) {
            entry.times = entry.times.saturating_add(1);
            entry.last = now;
        }
    }
}

/// What "Last error" says of a trouble.
fn words_of(doing: Doing, of: &str, said: &str) -> String {
    let what = match doing {
        Doing::Connect => return said.to_string(),
        Doing::Read => "Read",
        Doing::Write => "Write",
        Doing::Listen => "Listen",
        Doing::Send => "Send",
    };
    let mut letters = said.chars();
    let said: String = letters.next().into_iter().flat_map(char::to_lowercase).chain(letters).collect();
    format!("{what} “{of}”: {said}")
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
    points: Arc<Points>,
    held: Mutex<Held>,
}

impl Connectors {
    pub fn new(store: Arc<Store>, points: Arc<Points>) -> Arc<Connectors> {
        convert(&store);
        let all = store.connectors().into_iter().map(|c| (c.id, c)).collect();
        let hub = Connectors { store, points, held: Mutex::new(Held { all, ..Held::default() }) };
        {
            // Connectors stored before they had their points get them.
            let _editing = hub.store.editing();
            for c in hub.list() {
                hub.make_points(&c);
            }
        }
        Arc::new(hub)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The two data points of a connector, made where they are missing. One the database does not
    /// take is in the log and is made at the next start.
    fn make_points(&self, c: &Connector) {
        self.points.name_connector(c.id, &c.name);
        let connected = self.points.make(c.id, What::Connected);
        let _ = self.points.make(c.id, What::Error);
        if let (false, Ok(connected)) = (c.enabled, connected) {
            self.points.switched_off(connected);
        }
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
        self.make_points(&made);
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
        if before.name != after.name {
            self.points.name_connector(id, &after.name);
        }
        // More than the name: what is known is of the connector as it was.
        if before.kind != after.kind || before.enabled != after.enabled {
            held.reach.remove(&id);
            held.going.retain(|(connector, ..), _| *connector != id);
            if let Some(connected) = self.points.of(id, What::Connected) {
                if after.enabled {
                    self.points.not_current(connected, true);
                } else {
                    self.points.switched_off(connected);
                }
            }
        }
        Ok(after)
    }

    /// The connector and its data points.
    pub fn remove(&self, id: Uuid) -> Result<(), String> {
        self.points.unmake(id)?;
        self.store.try_delete_connector(id).inspect_err(|_| {
            if let Some(c) = self.get(id) {
                self.make_points(&c);
            }
        })?;
        let mut held = self.held();
        held.all.remove(&id);
        held.forget(id);
        held.reach.remove(&id);
        held.errors.remove(&id);
        held.going.retain(|(connector, ..), _| *connector != id);
        Ok(())
    }

    /// What an exchange with a unit of the device said: answered (also with a no), or why nothing
    /// answered and in what words. It decides what "Connected" is. Ignored when the connector was
    /// changed since the exchange began (`modified`).
    pub fn said(&self, id: Uuid, modified: DateTime<Utc>, unit: u32, miss: Option<(Miss, &str)>) {
        let mut held = self.held();
        if !held.counts(id, modified) {
            return;
        }
        let (ok, said) = (miss.is_none(), miss.map_or("", |(_, said)| said));
        if !held.said.get(&(id, unit)).is_some_and(|last| last.ok == ok && last.said == said) {
            held.said.insert((id, unit), Said { ok, said: said.to_string(), since: Utc::now().timestamp_millis() });
        }
        let modbus = held.all.get(&id).is_some_and(|c| c.modbus().is_some());
        let reach = held.reach.entry(id).or_default();
        reach.answered.insert(unit, ok);
        let connected = match miss {
            None => {
                reach.fails = 0;
                Some(true)
            }
            Some((Miss::SignIn, _)) => Some(false),
            // A silent unit behind a gateway that another unit answers through: the gateway is there.
            Some((Miss::Silent, _)) if modbus && reach.answered.values().any(|ok| *ok) => None,
            Some(_) => {
                reach.fails = reach.fails.saturating_add(1);
                (reach.fails >= FAILED_TIMES).then_some(false)
            }
        };
        if let Some((on, point)) = connected.zip(self.points.of(id, What::Connected)) {
            self.points.tell_value(point, Now::Switch(on));
        }
    }

    /// The units that are still in use: the answer of one that is not says nothing any more.
    pub fn in_use(&self, id: Uuid, units: &HashSet<u32>) {
        if let Some(reach) = self.held().reach.get_mut(&id) {
            reach.answered.retain(|unit, _| units.contains(unit));
        }
    }

    /// Nothing reads the Modbus device `device` any more: what its connectors know is not current.
    pub fn unread(&self, device: &str) {
        let mut held = self.held();
        let held = &mut *held;
        for c in held.all.values().filter(|c| c.enabled && c.modbus().is_some_and(|t| t.device() == device)) {
            held.reach.remove(&c.id);
            if let Some(connected) = self.points.of(c.id, What::Connected) {
                self.points.not_current(connected, true);
            }
        }
    }

    /// Something went wrong for `at` (a node or a topic, in the words `of`). The same that goes on
    /// is one: "Last error" is told and an entry made at its first time only, then it counts up.
    pub fn trouble(&self, id: Uuid, modified: DateTime<Utc>, doing: Doing, at: &str, of: &str, said: &str) {
        let mut held = self.held();
        if !held.counts(id, modified) {
            return;
        }
        let now = Utc::now().timestamp_millis();
        let key = (id, doing, at.to_string());
        if let Some(serial) = held.going.get(&key).filter(|g| g.of == of && g.said == said).map(|g| g.serial) {
            held.count_up(id, serial, now);
            return;
        }
        // Another node of the same title may be failing the same way already.
        let shared = held.going.iter().find(|((c, d, _), g)| *c == id && *d == doing && g.of == of && g.said == said).map(|(_, g)| g.serial);
        let serial = match shared {
            Some(serial) => {
                held.count_up(id, serial, now);
                serial
            }
            None => {
                held.serial = held.serial.wrapping_add(1);
                let serial = held.serial;
                let all = held.errors.entry(id).or_default();
                all.push_front(Trouble { time: now, last: now, times: 1, doing, of: of.to_string(), said: said.to_string(), serial });
                all.truncate(ERRORS_AT_MOST);
                if let Some(point) = self.points.of(id, What::Error) {
                    self.points.tell_value(point, Now::Text(words_of(doing, of, said)));
                }
                serial
            }
        };
        if held.going.len() >= GOING_AT_MOST && !held.going.contains_key(&key) {
            held.going.clear();
        }
        held.going.insert(key, Going { of: of.to_string(), said: said.to_string(), serial });
    }

    /// `at` did what it does: what it failed with before is over.
    pub fn went_well(&self, id: Uuid, modified: DateTime<Utc>, doing: Doing, at: &str) {
        let mut held = self.held();
        if held.counts(id, modified) {
            held.going.remove(&(id, doing, at.to_string()));
        }
    }

    /// The troubles of a connector since the start, the newest first.
    pub fn errors(&self, id: Uuid) -> Vec<Trouble> {
        self.held().errors.get(&id).map_or_else(Vec::new, |all| all.iter().cloned().collect())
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
    use crate::points::{Happened, State};
    use crate::recorders::tests::temp_store;

    fn hub_on(store: Arc<Store>) -> (Arc<Points>, Arc<Connectors>) {
        let points = Points::new(store.clone());
        let hub = Connectors::new(store, points.clone());
        (points, hub)
    }

    /// "Connected" and "Last error" of a connector.
    fn pair(points: &Points, id: Uuid) -> (Uuid, Uuid) {
        (points.of(id, What::Connected).unwrap(), points.of(id, What::Error).unwrap())
    }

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
        let (_, hub) = hub_on(store.clone());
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
        let (_, hub) = hub_on(store.clone());
        let all = hub.list();
        assert_eq!(all.iter().map(|c| (c.name.as_str(), c.kind.clone(), c.enabled)).collect::<Vec<_>>(), [("vms.example", modbus("vms.example", 502), true), ("vms.example:1502", modbus("vms.example", 1502), true)]);
        let (first, second) = (all[0].id.to_string(), all[1].id.to_string());
        let written = store.xrules_as_written().remove(0);
        assert_eq!(written["modified"], "2026-01-01T00:00:00Z");
        assert_eq!(written["nodes"].as_array().unwrap().iter().map(|n| (n["connector"].as_str().unwrap().to_string(), n.get("host").is_some() || n.get("port").is_some())).collect::<Vec<_>>(), [(first.clone(), false), (first, false), (second, false), (String::new(), false)]);
        assert_eq!(written["nodes"][0]["unit"], 3);
        assert_eq!(store.xrules().len(), 1, "the model reads it");
        // A second start changes nothing.
        let (_, again) = hub_on(store.clone());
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
        let (_, hub) = hub_on(temp_store("connectors-most"));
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
        let (_, hub) = hub_on(temp_store("connectors-state"));
        let c = hub.add("Meter".into(), true, modbus("192.0.2.1", 502)).unwrap();
        let units = HashSet::from([1, 5]);
        assert_eq!(hub.state(c.id, &units), None);
        hub.said(c.id, c.modified, 1, None);
        let first = hub.state(c.id, &units).unwrap();
        assert_eq!((first.ok, first.said.as_str()), (true, "Connected"));
        hub.said(c.id, c.modified, 5, Some((Miss::Silent, SILENT)));
        let failed = hub.state(c.id, &units).unwrap();
        assert_eq!((failed.ok, failed.said), (false, format!("Unit 5: {SILENT}")));
        assert_eq!(hub.state(c.id, &HashSet::from([5])).unwrap().said, SILENT);
        assert!(hub.state(c.id, &HashSet::from([1])).unwrap().ok, "a unit no node uses says nothing");
        let renamed = hub.edit(c.id, "Meter 2".into(), true, c.kind.clone()).unwrap();
        // An exchange that began before the change is not taken.
        hub.said(c.id, c.modified, 1, None);
        assert_eq!(hub.state(c.id, &units), None);
        hub.said(c.id, renamed.modified, 1, None);
        assert!(hub.state(c.id, &units).is_some());
        hub.edit(c.id, "Meter 2".into(), false, c.kind.clone()).unwrap();
        assert_eq!(hub.state(c.id, &units), None);
    }

    #[test]
    fn a_connector_has_its_two_points_made_for_a_stored_one_renamed_and_deleted_with_it() {
        let store = temp_store("connectors-points");
        let id = Uuid::new_v4();
        store.try_save_connector(&Connector { id, name: "Meter".into(), enabled: true, modified: Utc::now(), kind: modbus("192.0.2.1", 502) }).unwrap();
        let (points, hub) = hub_on(store.clone());
        let shown = |points: &Points| points.list().into_iter().map(|p| p.shown).collect::<Vec<_>>();
        assert_eq!(shown(&points), ["Meter / Connected", "Meter / Last error"]);
        let both = pair(&points, id);
        // A second start makes no more of them.
        let (again, _) = hub_on(store.clone());
        assert_eq!((pair(&again, id), again.list().len()), (both, 2));
        let c = hub.get(id).unwrap();
        hub.edit(id, "Hall".into(), true, c.kind.clone()).unwrap();
        assert_eq!(shown(&points), ["Hall / Connected", "Hall / Last error"]);
        let made = hub.add("Off".into(), false, modbus("192.0.2.2", 502)).unwrap();
        let off = points.get(pair(&points, made.id).0).unwrap();
        assert_eq!((off.state, off.now()), (State::Good, Now::Switch(false)));
        hub.remove(id).unwrap();
        hub.remove(made.id).unwrap();
        assert!(points.list().is_empty() && store.points().is_empty());
    }

    #[test]
    fn the_same_trouble_is_one_entry_and_two_side_by_side_do_not_alternate() {
        let (points, hub) = hub_on(temp_store("connectors-troubles"));
        let c = hub.add("Meter".into(), true, modbus("192.0.2.1", 502)).unwrap();
        let (_, last) = pair(&points, c.id);
        let mut rx = points.changes();
        let text = |points: &Points| points.get(last).unwrap().text;
        let trouble = |doing, at: &str, of: &str, said: &str| hub.trouble(c.id, c.modified, doing, at, of, said);
        let told = |hub: &Connectors| hub.errors(c.id).iter().map(|e| (e.doing, e.of.clone(), e.times)).collect::<Vec<_>>();
        for _ in 0..3 {
            trouble(Doing::Read, "r/a", "Meter value", "The device did not answer in time");
            trouble(Doing::Write, "r/b", "Write coil 1", "The device says: it is busy");
        }
        assert_eq!(told(&hub), [(Doing::Write, "Write coil 1".to_string(), 3), (Doing::Read, "Meter value".to_string(), 3)]);
        assert_eq!(text(&points), "Write “Write coil 1”: the device says: it is busy");
        // Another node of the same title joins it; one that goes well ends only its own.
        trouble(Doing::Read, "r/c", "Meter value", "The device did not answer in time");
        hub.went_well(c.id, c.modified, Doing::Read, "r/c");
        trouble(Doing::Read, "r/a", "Meter value", "The device did not answer in time");
        assert_eq!(told(&hub)[1], (Doing::Read, "Meter value".to_string(), 5));
        hub.went_well(c.id, c.modified, Doing::Read, "r/a");
        trouble(Doing::Read, "r/a", "Meter value", "The device did not answer in time");
        assert_eq!((told(&hub).len(), text(&points).as_str()), (3, "Read “Meter value”: the device did not answer in time"));
        trouble(Doing::Connect, "", "", "The device could not be reached");
        assert_eq!(text(&points), "The device could not be reached");
        // Every new entry told "Last error" once; what counts up does not.
        assert_eq!(std::iter::from_fn(|| rx.try_recv().ok()).filter(|e| e.what == Happened::Value).count(), 4);
        for n in 0..30 {
            trouble(Doing::Listen, &format!("a/{n}"), &format!("a/{n}"), "The broker refused the topic");
        }
        assert_eq!(hub.errors(c.id).len(), ERRORS_AT_MOST);
        assert_eq!(hub.errors(c.id)[0].of, "a/29");
    }

    #[test]
    fn connected_goes_off_after_three_failures_and_a_dead_unit_beside_a_good_one_does_not_count() {
        const SILENT: &str = "The device did not answer in time";
        let (points, hub) = hub_on(temp_store("connectors-connected"));
        let c = hub.add("Meter".into(), true, modbus("192.0.2.1", 502)).unwrap();
        let (connected, _) = pair(&points, c.id);
        let is = || (points.get(connected).unwrap().state, points.get(connected).unwrap().now());
        let mut rx = points.changes();
        let fail = |unit, miss| hub.said(c.id, c.modified, unit, Some((miss, SILENT)));
        // From unknown: no event.
        (0..3).for_each(|_| fail(1, Miss::Connect));
        assert_eq!((is(), rx.try_recv().is_ok()), ((State::Good, Now::Switch(false)), false));
        hub.said(c.id, c.modified, 1, None);
        assert_eq!((is(), rx.try_recv().is_ok()), ((State::Good, Now::Switch(true)), true));
        (0..5).for_each(|_| fail(5, Miss::Silent));
        assert_eq!(is(), (State::Good, Now::Switch(true)), "unit 1 answers through the gateway");
        (0..2).for_each(|_| fail(5, Miss::Connect));
        assert_eq!(is(), (State::Good, Now::Switch(true)));
        fail(5, Miss::Connect);
        assert_eq!(is(), (State::Good, Now::Switch(false)), "a gateway that is gone counts");
        hub.said(c.id, c.modified, 1, None);
        // A unit nobody reads any more says nothing.
        hub.in_use(c.id, &HashSet::from([5]));
        (0..3).for_each(|_| fail(5, Miss::Silent));
        assert_eq!(is(), (State::Good, Now::Switch(false)));
        hub.said(c.id, c.modified, 1, None);
        while rx.try_recv().is_ok() {}
        hub.unread("192.0.2.1:502");
        assert_eq!((is(), rx.try_recv().is_ok()), ((State::Old, Now::Switch(true)), false));
        hub.said(c.id, c.modified, 1, None);
        let off = hub.edit(c.id, "Meter".into(), false, c.kind.clone()).unwrap();
        assert_eq!((is(), rx.try_recv().is_ok()), ((State::Good, Now::Switch(false)), false), "switched off by hand");
        hub.edit(c.id, "Meter".into(), true, off.kind.clone()).unwrap();
        assert_eq!(is(), (State::Old, Now::Switch(false)));
    }

    #[test]
    fn a_refused_sign_in_is_not_connected_at_once() {
        let (points, hub) = hub_on(temp_store("connectors-refused"));
        let c = hub.add("Broker".into(), true, mqtt("192.0.2.20", "", "")).unwrap();
        hub.said(c.id, c.modified, 0, Some((Miss::SignIn, "The broker refused the user name or password")));
        assert_eq!(points.get(pair(&points, c.id).0).unwrap().state, State::Good);
    }
}
