//! Connectors: a connection to a device that is set up once and that the nodes of XRules choose
//! from a list: Modbus TCP (xmodbus.rs), MQTT brokers (xmqtt.rs), OPC UA servers (xopcua.rs), mail servers (xmail.rs)
//! and SNMP devices (xsnmp.rs). How a connector is comes from real use only (`said`,
//! `state`); nothing of that is kept in the database, but for its two data points (points.rs): "Connected" and "Last
//! error". The values of a Modbus device and of a broker's topics are data points of its connector too. The troubles of the last hours are in memory.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use uuid::Uuid;

use crate::points::{Now, Points, What};
use crate::store::Store;
use crate::xhttp::{self, KeptFor};
use crate::xmail;
use crate::xmodbus::{device_of, Target};
use crate::xmqtt;
use crate::xopcua;
use crate::xsnmp;

pub const AT_MOST_OF_A_KIND: usize = 32;
pub const NAME_MOST: usize = 60;
const HOST_AT_MOST: usize = 253;
pub const MODBUS_PORT: u32 = 502;
pub const MQTT_PORT: u32 = 1883;
pub const MQTTS_PORT: u32 = 8883;
pub const SMTP_PORT: u32 = 25;
pub const SUBMISSION_PORT: u32 = 587;
pub const SMTPS_PORT: u32 = 465;
pub const SNMP_PORT: u32 = 161;
/// The hour of the limit of an email connector.
const HOUR: Duration = Duration::from_secs(3600);
/// Emails an hour a new email connector sends at most, and the most it may be set to.
const PER_HOUR_USUAL: u32 = 60;
const PER_HOUR_AT_MOST: u32 = 1000;
const FROM_NAME_AT_MOST: usize = 100;
/// "Connected" goes off after this many failures in a row of the whole connector, and a value of a device or a
/// unit of it waits after as many.
pub const FAILED_TIMES: u32 = 3;
/// Errors kept of one connector, and troubles that go on which are remembered, of all.
const ERRORS_AT_MOST: usize = 20;
const GOING_AT_MOST: usize = 2_000;
/// What a test email that fails is kept under, as a node is under its rule and id.
pub const TEST_EMAIL: &str = "test";
const COMMUNITY_AGAIN: &str = "Type the community again: it is kept for the device it was typed for.";
const PASSWORD_AGAIN: &str = "Type the password again: it is kept for the server, the user and the certificate check it was typed for.";

/// What a connector is of, with the fields of that kind.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Kind {
    Modbus { host: String, port: u32 },
    Mqtt(Box<Mqtt>),
    Email(Box<Email>),
    OpcUa(Box<OpcUa>),
    Snmp(Box<Snmp>),
}

/// A device that speaks SNMP 1 or 2c.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Snmp {
    pub host: String,
    pub port: u32,
    pub version: xsnmp::Version,
    /// The community.
    pub secret: xhttp::Secret,
    /// The UDP port the device's traps are taken at; none: they are not.
    pub trap_port: Option<u32>,
}

impl Snmp {
    fn kept_for(&self) -> KeptFor<'_, String> {
        KeptFor { server: device_of(&self.host, self.port), user: "", encrypted: false, any_certificate: false }
    }

    /// As `Mqtt::keep`, of the community, which every connector has.
    fn keep(&mut self, old: Option<&Snmp>) -> Result<(), &'static str> {
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        if self.secret.value.is_empty() && old.is_some_and(|o| !o.kept_for().allows(&self.kept_for())) {
            return Err(COMMUNITY_AGAIN);
        }
        self.secret.keep(old.map(|o| &o.secret));
        if !self.secret.there() {
            return Err("A connector needs a community.");
        }
        Ok(())
    }
}

/// An OPC UA server.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct OpcUa {
    /// `opc.tcp://host:port/path`.
    pub address: String,
    pub security: xopcua::Security,
    pub any_certificate: bool,
    /// Empty: anonymous.
    pub user: String,
    pub secret: xhttp::Secret,
}

impl OpcUa {
    /// One server, however its address is written.
    fn server(&self) -> String {
        xopcua::address(&self.address).map_or_else(|_| self.address.clone(), |a| format!("{}{}", device_of(&a.host, u32::from(a.port)), a.path))
    }

    fn kept_for(&self) -> KeptFor<'_, String> {
        KeptFor { server: self.server(), user: &self.user, encrypted: self.security == xopcua::Security::SignEncrypt, any_certificate: self.any_certificate }
    }

    /// As `Mqtt::keep`; a kept password does not follow to a lower security either (under "None" it may go in plain).
    fn keep(&mut self, old: Option<&OpcUa>) -> Result<(), &'static str> {
        if self.user.is_empty() {
            return Ok(());
        }
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        if self.secret.value.is_empty() && old.is_some_and(|o| o.security > self.security || !o.kept_for().allows(&self.kept_for())) {
            return Err(PASSWORD_AGAIN);
        }
        self.secret.keep(old.map(|o| &o.secret));
        Ok(())
    }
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
    fn kept_for(&self) -> KeptFor<'_, String> {
        KeptFor { server: device_of(&self.host, self.port), user: &self.user, encrypted: self.tls, any_certificate: self.any_certificate }
    }

    /// A kept password does not follow the connector where `KeptFor` does not allow it.
    fn keep(&mut self, old: Option<&Mqtt>) -> Result<(), &'static str> {
        if self.user.is_empty() {
            return Ok(());
        }
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        if self.secret.value.is_empty() && old.is_some_and(|o| !o.kept_for().allows(&self.kept_for())) {
            return Err(PASSWORD_AGAIN);
        }
        self.secret.keep(old.map(|o| &o.secret));
        Ok(())
    }
}

/// A mail server that emails are sent over.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Email {
    pub host: String,
    pub port: u32,
    pub security: xmail::Security,
    pub any_certificate: bool,
    /// Empty: no sign-in.
    pub user: String,
    pub secret: xhttp::Secret,
    /// The address the emails come from, and the name shown with it (empty: none).
    pub from: String,
    pub from_name: String,
    /// Emails sent in an hour at most.
    pub per_hour: u32,
}

impl Default for Email {
    fn default() -> Email {
        Email { host: String::new(), port: 0, security: xmail::Security::default(), any_certificate: false, user: String::new(), secret: xhttp::Secret::default(), from: String::new(), from_name: String::new(), per_hour: PER_HOUR_USUAL }
    }
}

impl Email {
    /// STARTTLS and TLS count alike: neither sends the password unencrypted.
    fn kept_for(&self) -> KeptFor<'_, String> {
        KeptFor { server: device_of(&self.host, self.port), user: &self.user, encrypted: self.security != xmail::Security::None, any_certificate: self.any_certificate }
    }

    /// As `Mqtt::keep`.
    fn keep(&mut self, old: Option<&Email>) -> Result<(), &'static str> {
        if self.user.is_empty() {
            return Ok(());
        }
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        if self.secret.value.is_empty() && old.is_some_and(|o| !o.kept_for().allows(&self.kept_for())) {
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
            Kind::Email(_) => "email",
            Kind::OpcUa(_) => "opcUa",
            Kind::Snmp(_) => "snmp",
        }
    }

    /// As a sentence names it.
    pub fn word(&self) -> &'static str {
        match self {
            Kind::Modbus { .. } => "Modbus",
            Kind::Mqtt(_) => "MQTT",
            Kind::Email(_) => "email",
            Kind::OpcUa(_) => "OPC UA",
            Kind::Snmp(_) => "SNMP",
        }
    }

    /// Whether every value comes over one connection that is held, so that none is current without it; else each
    /// unit is asked by itself, and one may answer where another does not.
    fn held_open(&self) -> bool {
        match self {
            Kind::Modbus { .. } | Kind::Snmp(_) => false,
            // A mail server gives no values; its one connection answers or it does not.
            Kind::Mqtt(_) | Kind::Email(_) | Kind::OpcUa(_) => true,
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
            Kind::Mqtt(_) | Kind::Email(_) | Kind::OpcUa(_) | Kind::Snmp(_) => None,
        }
    }

    /// The device of an SNMP connector.
    pub fn snmp(&self) -> Option<xsnmp::Agent> {
        let Kind::Snmp(s) = &self.kind else { return None };
        Some(xsnmp::Agent { host: s.host.clone(), port: s.port, version: s.version, community: s.secret.clone() })
    }

    /// The port the traps of an SNMP connector are taken at.
    pub fn trap_port(&self) -> Option<u16> {
        let Kind::Snmp(s) = &self.kind else { return None };
        s.trap_port.and_then(|port| u16::try_from(port).ok())
    }

    /// The server of an OPC UA connector.
    pub fn opcua(&self) -> Option<&OpcUa> {
        let Kind::OpcUa(o) = &self.kind else { return None };
        Some(o)
    }

    /// The broker of an MQTT connector.
    pub fn mqtt(&self) -> Option<xmqtt::Broker> {
        let Kind::Mqtt(m) = &self.kind else { return None };
        Some(xmqtt::Broker { host: m.host.clone(), port: m.port, tls: m.tls, any_certificate: m.any_certificate, user: m.user.clone(), password: m.secret.clone(), status_topic: m.status_topic.clone(), client_id: xmqtt::client_id(self.id) })
    }

    /// The mail server of an email connector.
    pub fn email(&self) -> Option<xmail::Server> {
        let Kind::Email(e) = &self.kind else { return None };
        Some(xmail::Server { host: e.host.clone(), port: e.port, security: e.security, any_certificate: e.any_certificate, user: e.user.clone(), password: e.secret.clone(), from: e.from.clone(), from_name: e.from_name.clone(), per_hour: e.per_hour })
    }

    /// `host:port`, of an OPC UA server its address, for Activity and the log.
    pub fn address(&self) -> String {
        match &self.kind {
            Kind::Modbus { host, port } => device_of(host, *port),
            Kind::Mqtt(m) => device_of(&m.host, m.port),
            Kind::Email(e) => device_of(&e.host, e.port),
            Kind::OpcUa(o) => o.address.clone(),
            Kind::Snmp(s) => device_of(&s.host, s.port),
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
    /// How often a connector was switched or changed in more than its name since the start.
    restarts: HashMap<Uuid, u64>,
    /// Newest first, at most `ERRORS_AT_MOST` of a connector.
    errors: HashMap<Uuid, VecDeque<Trouble>>,
    /// By connector, what was done and the node or topic that did it.
    going: HashMap<(Uuid, Doing, String), Going>,
    /// Tells every entry of `errors` from the others.
    serial: u64,
    /// By email connector, when each email of the last hour was begun: at most its limit.
    sends: HashMap<Uuid, VecDeque<Instant>>,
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
            tidy_login(&mut m.user, &mut m.secret)?;
            m.status_topic = m.status_topic.trim().to_string();
            if !m.status_topic.is_empty() && !xmqtt::topic_ok(&m.status_topic) {
                return Err("The status topic of a connector is one topic, without + and #, at most 300 characters.");
            }
            Ok(())
        }
        Kind::Email(e) => {
            tidy_host(&mut e.host, e.port)?;
            e.any_certificate &= e.security != xmail::Security::None;
            tidy_login(&mut e.user, &mut e.secret)?;
            e.from = e.from.trim().to_string();
            if !xmail::is_address(&e.from) {
                return Err("The sender of a connector is an email address.");
            }
            e.from_name = e.from_name.trim().to_string();
            if !xhttp::line(&e.from_name, FROM_NAME_AT_MOST) {
                return Err("The sender name of a connector is at most 100 characters, on one line.");
            }
            if !(1..=PER_HOUR_AT_MOST).contains(&e.per_hour) {
                return Err("A connector sends 1 to 1000 emails an hour.");
            }
            Ok(())
        }
        Kind::OpcUa(o) => {
            o.address = o.address.trim().to_string();
            if o.address.is_empty() {
                return Err("A connector needs an address.");
            }
            let mut at = xopcua::address(&o.address)?;
            tidy_host(&mut at.host, u32::from(at.port))?;
            // The certificate of a server is looked at only where the messages are protected, or a password is sent.
            o.any_certificate &= o.security != xopcua::Security::None || !o.user.trim().is_empty();
            tidy_login(&mut o.user, &mut o.secret)
        }
        Kind::Snmp(s) => {
            tidy_host(&mut s.host, s.port)?;
            if !xhttp::line(&s.secret.value, xsnmp::COMMUNITY_AT_MOST) {
                return Err("The community of a connector is at most 64 characters, on one line.");
            }
            if s.trap_port.is_some_and(|port| !(1..=65_535).contains(&port)) {
                return Err("The trap port of a connector is from 1 to 65535.");
            }
            Ok(())
        }
    }
}

/// The user name and the password of a sign-in; without a user there is none.
fn tidy_login(user: &mut String, secret: &mut xhttp::Secret) -> Result<(), &'static str> {
    *user = user.trim().to_string();
    if !xhttp::line(user, xhttp::USER_AT_MOST) {
        return Err("The user name of a connector is at most 100 characters, on one line.");
    }
    if user.is_empty() {
        *secret = xhttp::Secret::default();
    }
    if !xhttp::line(&secret.value, xhttp::SECRET_AT_MOST) {
        return Err("The password of a connector is at most 500 characters, on one line.");
    }
    Ok(())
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

/// The password of a broker, a mail server or an OPC UA server, or the community of an SNMP device: kept where none was typed, and sealed.
fn settle(kind: &mut Kind, old: Option<&Kind>) -> Result<(), Refused> {
    let secret = match kind {
        Kind::Modbus { .. } => return Ok(()),
        Kind::Mqtt(mqtt) => {
            let old = match old {
                Some(Kind::Mqtt(old)) => Some(old.as_ref()),
                _ => None,
            };
            mqtt.keep(old).map_err(Refused::Invalid)?;
            &mut mqtt.secret
        }
        Kind::Email(email) => {
            let old = match old {
                Some(Kind::Email(old)) => Some(old.as_ref()),
                _ => None,
            };
            email.keep(old).map_err(Refused::Invalid)?;
            &mut email.secret
        }
        Kind::OpcUa(server) => {
            let old = match old {
                Some(Kind::OpcUa(old)) => Some(old.as_ref()),
                _ => None,
            };
            server.keep(old).map_err(Refused::Invalid)?;
            &mut server.secret
        }
        Kind::Snmp(device) => {
            let old = match old {
                Some(Kind::Snmp(old)) => Some(old.as_ref()),
                _ => None,
            };
            device.keep(old).map_err(Refused::Invalid)?;
            &mut device.secret
        }
    };
    secret.seal().map_err(Refused::Store)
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
            let restarts = held.restarts.entry(id).or_default();
            *restarts = restarts.wrapping_add(1);
            if let Some(connected) = self.points.of(id, What::Connected) {
                if after.enabled {
                    self.points.not_current(connected, true);
                } else {
                    self.points.switched_off(connected);
                }
            }
            for point in self.points.read_points(id) {
                self.points.not_current(point.id, true);
            }
        }
        Ok(after)
    }

    /// The connector and its data points.
    pub fn remove(&self, id: Uuid) -> Result<(), String> {
        self.points.unmake(id)?;
        let mut held = self.held();
        held.all.remove(&id);
        held.forget(id);
        held.reach.remove(&id);
        held.restarts.remove(&id);
        held.errors.remove(&id);
        held.going.retain(|(connector, ..), _| *connector != id);
        held.sends.remove(&id);
        Ok(())
    }

    /// One more email of the connector begins now, over all rules; no, once its limit of a sliding
    /// hour is reached. Kept in memory: a restart counts anew.
    pub fn take_a_send(&self, id: Uuid) -> Result<(), String> {
        let mut held = self.held();
        let most = held.all.get(&id).and_then(Connector::email).ok_or("The connector no longer exists")?.per_hour;
        let sends = held.sends.entry(id).or_default();
        let now = Instant::now();
        while sends.front().is_some_and(|at| now.duration_since(*at) >= HOUR) {
            sends.pop_front();
        }
        if sends.len() >= most as usize {
            return Err(format!("At most {most} emails an hour are sent by this connector (its setting), and that many were tried. This one was not sent"));
        }
        sends.push_back(now);
        Ok(())
    }

    /// The email whose place was taken last did not reach the server: it does not count.
    pub fn give_back_a_send(&self, id: Uuid) {
        if let Some(sends) = self.held().sends.get_mut(&id) {
            sends.pop_back();
        }
    }

    /// How often the connector was switched or changed in more than its name: a connection that was
    /// held over it subscribes its topics anew.
    pub fn restarts(&self, id: Uuid) -> u64 {
        self.held().restarts.get(&id).copied().unwrap_or(0)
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
        let held_open = held.all.get(&id).is_some_and(|c| c.kind.held_open());
        let reach = held.reach.entry(id).or_default();
        reach.answered.insert(unit, ok);
        let connected = match miss {
            None => {
                reach.fails = 0;
                Some(true)
            }
            Some((Miss::SignIn, _)) => Some(false),
            // A silent unit behind a gateway that another unit answers through: the gateway is there.
            Some((Miss::Silent, _)) if !held_open && reach.answered.values().any(|ok| *ok) => None,
            Some(_) => {
                reach.fails = reach.fails.saturating_add(1);
                (reach.fails >= FAILED_TIMES).then_some(false)
            }
        };
        if held_open && connected == Some(false) {
            for point in self.points.read_points(id) {
                self.points.not_current(point.id, false);
            }
        }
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

    /// `at` did what it does: what it failed with before is over. When nothing of the connector fails
    /// any more, "Last error" is empty again; `errors` keeps what was.
    pub fn went_well(&self, id: Uuid, modified: DateTime<Utc>, doing: Doing, at: &str) {
        let mut held = self.held();
        if !held.counts(id, modified) {
            return;
        }
        held.going.remove(&(id, doing, at.to_string()));
        // Emails go out: that a test email did not says nothing any more.
        if doing == Doing::Send {
            held.going.remove(&(id, doing, TEST_EMAIL.to_string()));
        }
        // A data point that is gone is not read well any more either.
        held.going.retain(|(c, d, at), _| *c != id || *d != Doing::Read || Uuid::parse_str(at).map_or(true, |point| self.points.get(point).is_some()));
        self.nothing_fails(&held, id);
    }

    /// "Last error" is empty when nothing of the connector fails any more.
    fn nothing_fails(&self, held: &Held, id: Uuid) {
        if !held.going.keys().any(|(c, ..)| *c == id) {
            if let Some(point) = self.points.of(id, What::Error) {
                self.points.no_error(point);
            }
        }
    }

    /// The topics that are still wanted: that another was refused says nothing any more, also when it was given up
    /// while there was no connection.
    pub fn listens(&self, id: Uuid, wanted: &BTreeSet<(String, u8)>) {
        let mut held = self.held();
        let before = held.going.len();
        held.going.retain(|(c, doing, at), _| *c != id || *doing != Doing::Listen || wanted.iter().any(|(topic, _)| topic == at));
        if held.going.len() < before {
            self.nothing_fails(&held, id);
        }
    }

    /// A rule was changed or deleted: what its nodes failed to write or send says nothing any more.
    pub fn rule_changed(&self, rule: Uuid) {
        let of = format!("{rule}/");
        self.held().going.retain(|(_, doing, at), _| !matches!(doing, Doing::Write | Doing::Send) || !at.starts_with(&of));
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
    use serde_json::json;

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

    fn mail(host: &str, user: &str, password: &str) -> Email {
        Email { host: host.into(), port: 587, user: user.into(), secret: xhttp::Secret { value: password.into(), ..Default::default() }, from: "vms@vms.example".into(), ..Default::default() }
    }

    #[test]
    fn the_password_of_a_mail_server_is_typed_again_when_it_would_go_elsewhere_or_unencrypted() {
        let store = temp_store("connectors-email");
        let (_, hub) = hub_on(store.clone());
        let kind = |e: Email| Kind::Email(Box::new(e));
        let made = hub.add("Mail".into(), true, kind(mail("192.0.2.30", "u", "Invented-Pw-3"))).unwrap();
        assert_eq!(made.email().unwrap().password.open().as_deref(), Some("Invented-Pw-3"));
        assert!(!serde_json::to_string(&store.connectors()).unwrap().contains("Invented"));
        let same = mail("192.0.2.30", "u", "");
        for other in [mail("192.0.2.31", "u", ""), mail("192.0.2.30", "v", ""), Email { port: 25, ..same.clone() }, Email { security: xmail::Security::None, ..same.clone() }, Email { any_certificate: true, ..same.clone() }] {
            assert_eq!(hub.edit(made.id, "Mail".into(), true, kind(other)), Err(Refused::Invalid(PASSWORD_AGAIN)));
        }
        let tls = hub.edit(made.id, "Mail".into(), true, kind(Email { security: xmail::Security::Tls, from_name: "Gate".into(), ..same })).unwrap();
        assert_eq!(tls.email().unwrap().password.open().as_deref(), Some("Invented-Pw-3"));
        for (wrong, said) in [(Email { from: "vms".into(), ..mail("192.0.2.30", "", "") }, "The sender of a connector is an email address."), (Email { per_hour: 1001, ..mail("192.0.2.30", "", "") }, "A connector sends 1 to 1000 emails an hour.")] {
            assert_eq!(hub.add("Other".into(), true, kind(wrong)), Err(Refused::Invalid(said)));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_email_connector_sends_so_many_in_a_sliding_hour() {
        let (_, hub) = hub_on(temp_store("connectors-hour"));
        let c = hub.add("Mail".into(), true, Kind::Email(Box::new(Email { per_hour: 2, ..mail("192.0.2.30", "", "") }))).unwrap();
        assert_eq!(hub.take_a_send(c.id), Ok(()));
        tokio::time::advance(Duration::from_secs(1800)).await;
        assert_eq!(hub.take_a_send(c.id), Ok(()));
        assert_eq!(hub.take_a_send(c.id), Err("At most 2 emails an hour are sent by this connector (its setting), and that many were tried. This one was not sent".to_string()));
        hub.give_back_a_send(c.id);
        assert_eq!(hub.take_a_send(c.id), Ok(()), "one that did not reach the server does not count");
        tokio::time::advance(Duration::from_secs(1800)).await;
        assert_eq!(hub.take_a_send(c.id), Ok(()), "the first is an hour old");
        assert!(hub.take_a_send(c.id).is_err());
        // A test email that failed is over once an email goes out.
        hub.trouble(c.id, c.modified, Doing::Send, TEST_EMAIL, "Test email", "x");
        assert_eq!(hub.held().going.len(), 1);
        hub.went_well(c.id, c.modified, Doing::Send, "rule/node");
        assert!(hub.held().going.is_empty());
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

    fn opcua(address: &str, security: crate::xopcua::Security, user: &str, password: &str) -> Kind {
        let secret = xhttp::Secret { value: password.into(), ..Default::default() };
        Kind::OpcUa(Box::new(OpcUa { address: address.into(), security, any_certificate: false, user: user.into(), secret }))
    }

    #[test]
    fn the_password_of_an_opcua_server_is_sealed_and_kept_only_for_what_it_was_typed_for() {
        use crate::xopcua::Security;
        let store = temp_store("connectors-opcua");
        let (_, hub) = hub_on(store.clone());
        let at = |address: &str, security, user: &str, password: &str| opcua(address, security, user, password);
        let made = hub.add("Plant".into(), true, at("opc.tcp://192.0.2.30", Security::SignEncrypt, "u", "Invented-Pw-1")).unwrap();
        assert_eq!(made.opcua().unwrap().secret.open().as_deref(), Some("Invented-Pw-1"));
        assert!(!serde_json::to_string(&store.connectors()).unwrap().contains("Invented"));
        let json = serde_json::to_value(&made).unwrap();
        assert_eq!((&json["kind"], &json["address"], &json["security"], &json["anyCertificate"]), (&serde_json::json!("opcUa"), &serde_json::json!("opc.tcp://192.0.2.30"), &serde_json::json!("signEncrypt"), &serde_json::json!(false)));
        assert_eq!(serde_json::from_value::<Connector>(json).unwrap(), made);
        // The same server written with its port.
        assert!(hub.edit(made.id, "Plant".into(), true, at("opc.tcp://192.0.2.30:4840/", Security::SignEncrypt, "u", "")).is_ok());
        for (address, security) in [("opc.tcp://192.0.2.31", Security::SignEncrypt), ("opc.tcp://192.0.2.30", Security::Sign)] {
            assert_eq!(hub.edit(made.id, "Plant".into(), true, at(address, security, "u", "")), Err(Refused::Invalid(PASSWORD_AGAIN)));
        }
        // Typed again it is kept for "Sign", and from there not for "None".
        assert!(hub.edit(made.id, "Plant".into(), true, at("opc.tcp://192.0.2.30", Security::Sign, "u", "Invented-Pw-1")).is_ok());
        assert_eq!(hub.edit(made.id, "Plant".into(), true, at("opc.tcp://192.0.2.30", Security::None, "u", "")), Err(Refused::Invalid(PASSWORD_AGAIN)));
        let open = hub.edit(made.id, "Plant".into(), true, at("opc.tcp://192.0.2.32", Security::None, "", "")).unwrap();
        assert!(!open.opcua().unwrap().secret.there());
        assert_eq!(tidy(&mut at("opc.tcp://169.254.1.1", Security::None, "", "")), Err("The host of a connector cannot be called."));
        assert_eq!(tidy(&mut at(" ", Security::None, "", "")), Err("A connector needs an address."));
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
    fn the_last_error_is_empty_again_when_nothing_fails_any_more_and_that_is_no_event() {
        let (points, hub) = hub_on(temp_store("connectors-error-over"));
        let c = hub.add("Meter".into(), true, modbus("192.0.2.1", 502)).unwrap();
        let (_, last) = pair(&points, c.id);
        let text = || points.get(last).unwrap().text;
        let trouble = |doing, at: &str| hub.trouble(c.id, c.modified, doing, at, "Level", "The device says: it is busy");
        let well = |doing, at: &str| hub.went_well(c.id, c.modified, doing, at);
        let rule = Uuid::new_v4();
        trouble(Doing::Read, "a");
        trouble(Doing::Write, &format!("{rule}/n"));
        let mut rx = points.changes();
        well(Doing::Read, "a");
        assert_eq!(text(), "Write “Level”: the device says: it is busy", "the write did not work yet");
        well(Doing::Write, &format!("{rule}/n"));
        assert_eq!((text().as_str(), rx.try_recv().is_ok(), hub.errors(c.id).len()), ("", false, 2));
        // Nor does a rule or a data point that is gone keep it.
        trouble(Doing::Write, &format!("{rule}/n"));
        trouble(Doing::Read, &Uuid::new_v4().to_string());
        assert!(!text().is_empty());
        hub.rule_changed(rule);
        well(Doing::Connect, "");
        assert_eq!(text(), "");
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
