//! Data points: named values that are OpenXClient's own, each a number, on or off, a text, or an object of a
//! built-in type (`TYPES`) (its kind, chosen when it is made and never changed). A rule of XRules writes one and
//! compares it. They are held in memory: a value may change many times a second, so
//! what was counted is written to the database every few seconds and at the stop of the service.
//! What is made, renamed, set by hand or deleted is written at once.
//!
//! A point without a source is internal. One with a source belongs to a connector, is written by the
//! service only (a value of a Modbus device also by a rule, through the device), and its value may not be current
//! (`State`). Every change is an event.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

use crate::store::Store;
use crate::xmodbus::Register;
use crate::xmqtt::Topic;
use crate::xopcua::Node;
use crate::xsnmp::Item;

pub const POINTS_AT_MOST: usize = 500;
/// The points that read a value of a connector; "Connected" and "Last error" are not counted.
pub const CONNECTOR_POINTS_AT_MOST: usize = 500;
pub const NAME_MOST: usize = 60;
pub const UNIT_MOST: usize = 16;
pub const TEXT_MOST: usize = 200;
/// A data point's value and every number a rule names with one is from minus this to this.
pub const VALUE_MOST: f64 = 1e12;
/// The same as words, for the sentences that refuse a number.
pub const VALUE_BOUNDS: &str = "from -1000000000000 to 1000000000000";
/// What was counted is written at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Changes that wait for who hears them.
const CHANGES_AT_MOST: usize = 1024;

/// Where a data point of a type may be used. A rule that writes it is always allowed and is none of these.
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Use {
    /// A moving item on a geographic map.
    Map,
    Dashboard,
    /// Over a live picture.
    Overlay,
    /// A fixed badge on a map or plan.
    Pill,
    /// A rule reads it or waits for it.
    Rules,
}

/// A number of an object, with the limits it is within.
#[derive(Debug, Serialize, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub name: &'static str,
    pub min: f64,
    pub max: f64,
}

/// A built-in type of object a data point may hold: a row of `TYPES`.
#[derive(Debug, Serialize, PartialEq)]
pub struct Type {
    /// The word of its kind.
    pub kind: &'static str,
    pub name: &'static str,
    pub fields: &'static [Field],
    pub uses: &'static [Use],
    /// What a refusal of a use says after what the point is.
    #[serde(skip)]
    instead: &'static str,
}

pub static POSITION: Type = Type {
    kind: "position",
    name: "Position",
    fields: &[Field { key: "lat", name: "Latitude", min: -90.0, max: 90.0 }, Field { key: "lon", name: "Longitude", min: -180.0, max: 180.0 }],
    uses: &[Use::Map],
    instead: "It is shown on a geographic map as a moving item.",
};

pub static TYPES: [&Type; 1] = [&POSITION];

impl Type {
    /// Whether these are its fields, each within its limits; else the sentence that says what is.
    pub fn check(&self, values: &[f64]) -> Result<(), String> {
        if values.len() != self.fields.len() {
            let named: Vec<String> = self.fields.iter().map(|f| format!("a {}", f.name.to_lowercase())).collect();
            return Err(format!("A {} is {}.", self.name.to_lowercase(), named.join(" and ")));
        }
        match self.fields.iter().zip(values).find(|(f, v)| !(v.is_finite() && (f.min..=f.max).contains(*v))) {
            Some((f, _)) => Err(f.limits()),
            None => Ok(()),
        }
    }
}

impl Field {
    pub fn limits(&self) -> String {
        format!("{} is a number from {} to {}.", self.name, self.min, self.max)
    }
}

/// What of its connector a point with a source holds.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Connected,
    Error,
    /// A value the connector reads or hears (`Point::reads`).
    Value,
}

impl What {
    fn name(self) -> &'static str {
        match self {
            What::Connected => "Connected",
            What::Error => "Last error",
            // Named by who makes it.
            What::Value => "Value",
        }
    }

    fn kind(self) -> PointKind {
        match self {
            What::Connected => PointKind::Switch,
            What::Error => PointKind::Text,
            What::Value => PointKind::Number,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub connector: Uuid,
    pub what: What,
}

/// Where a point of `What::Value` has its value from, by the kind of its connector; stored and told as a field of that
/// name (`modbus`, `mqtt`). What differs between the kinds is a `match` without a rest, so that a new kind is
/// asked for everywhere.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Reads {
    Modbus(Register),
    Mqtt(Topic),
    OpcUa(Node),
    Snmp(Item),
}

/// What such a point is to be: where its value comes from and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Takes {
    pub kind: PointKind,
    pub reads: Reads,
}

impl Takes {
    /// What a register holds follows from its table.
    pub fn modbus(register: Register) -> Takes {
        Takes { kind: if register.bits() { PointKind::Switch } else { PointKind::Number }, reads: Reads::Modbus(register) }
    }

    pub fn mqtt(kind: PointKind, topic: Topic) -> Takes {
        Takes { kind, reads: Reads::Mqtt(topic) }
    }

    pub fn opcua(kind: PointKind, node: Node) -> Takes {
        Takes { kind, reads: Reads::OpcUa(node) }
    }

    pub fn snmp(kind: PointKind, item: Item) -> Takes {
        Takes { kind, reads: Reads::Snmp(item) }
    }
}

impl Reads {

    /// Whether rules may write it, through the device.
    pub fn writable(&self) -> bool {
        match self {
            Reads::Modbus(register) => register.writable,
            Reads::Mqtt(topic) => !topic.to.is_empty(),
            Reads::OpcUa(node) => node.writable,
            Reads::Snmp(item) => item.writable,
        }
    }

    /// Whether both read the same: then a value of one is one of the other, where they hold the same.
    fn same_thing(&self, other: &Reads) -> bool {
        match (self, other) {
            (Reads::Modbus(a), Reads::Modbus(b)) => a.same_thing(b),
            (Reads::Mqtt(a), Reads::Mqtt(b)) => a.heard_as() == b.heard_as(),
            (Reads::OpcUa(a), Reads::OpcUa(b)) => a.read_as() == b.read_as(),
            (Reads::Snmp(a), Reads::Snmp(b)) => a.same_thing(b),
            (Reads::Modbus(_) | Reads::Mqtt(_) | Reads::OpcUa(_) | Reads::Snmp(_), _) => false,
        }
    }
}

/// How current the value of a point with a source is; internal points are always good.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// Never read.
    Waiting,
    #[default]
    Good,
    /// It had a value, which is not current.
    Old,
}

/// What happened to a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Happened {
    /// The value differs from before.
    Value,
    /// It is not current any more.
    Lost,
    /// It is current again.
    Back,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub point: Uuid,
    pub what: Happened,
    /// The value, of `Lost` the last one.
    pub now: Now,
}

/// The topics of data points: the connector, the topic and the point, each as a rule writes it.
#[derive(Clone, Debug, Default)]
pub struct Topics {
    pub heard: Vec<(String, String, String)>,
    /// Where a rule's change of the point is sent.
    pub sent: Vec<(String, String, String)>,
}

/// What a rule asks about a point before it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub kind: PointKind,
    /// As it is read.
    pub name: String,
    /// It belongs to a connector.
    pub source: bool,
    /// Rules may write it all the same, through the device.
    pub writable: bool,
}

/// What a data point holds. One stored without a kind is a number. Written as its word.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PointKind {
    #[default]
    Number,
    Switch,
    Text,
    Object(&'static Type),
}

impl PointKind {
    pub fn word(self) -> &'static str {
        match self {
            PointKind::Number => "number",
            PointKind::Switch => "switch",
            PointKind::Text => "text",
            PointKind::Object(of) => of.kind,
        }
    }

    pub fn of(word: &str) -> Option<PointKind> {
        [PointKind::Number, PointKind::Switch, PointKind::Text].into_iter().chain(TYPES.into_iter().map(PointKind::Object)).find(|k| k.word() == word)
    }

    /// Whether a point of this kind may be used so: a number, a switch and a text everywhere but as a moving item.
    pub fn may(self, used: Use) -> bool {
        match self {
            PointKind::Number | PointKind::Switch | PointKind::Text => used != Use::Map,
            PointKind::Object(of) => of.uses.contains(&used),
        }
    }

    /// Why the point `name` is refused where `may` says no.
    pub fn refusal(self, name: &str) -> String {
        match self {
            PointKind::Number => format!("“{name}” is a number. A moving item shows a position."),
            PointKind::Switch => format!("“{name}” is on or off. A moving item shows a position."),
            PointKind::Text => format!("“{name}” is a text. A moving item shows a position."),
            PointKind::Object(of) => format!("“{name}” is a {}. {}", of.name.to_lowercase(), of.instead),
        }
    }
}

impl Serialize for PointKind {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(self.word())
    }
}

impl<'de> Deserialize<'de> for PointKind {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<PointKind, D::Error> {
        let word = String::deserialize(from)?;
        PointKind::of(&word).ok_or_else(|| serde::de::Error::custom("a kind of data point that is not known"))
    }
}

/// The value of a data point, with its kind.
#[derive(Clone, Debug, PartialEq)]
pub enum Now {
    Number(f64),
    Switch(bool),
    Text(String),
    /// The fields of an object, in the order of its type; none: no value yet.
    Object(&'static Type, Vec<f64>),
}

impl Now {
    pub fn kind(&self) -> PointKind {
        match self {
            Now::Number(_) => PointKind::Number,
            Now::Switch(_) => PointKind::Switch,
            Now::Text(_) => PointKind::Text,
            Now::Object(of, _) => PointKind::Object(of),
        }
    }
}

impl From<f64> for Now {
    fn from(value: f64) -> Now {
        Now::Number(value)
    }
}

/// As the run log and Activity say it.
impl fmt::Display for Now {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Now::Number(v) => write!(f, "{v}"),
            Now::Switch(on) => f.write_str(if *on { "on" } else { "off" }),
            Now::Text(text) => write!(f, "“{text}”"),
            Now::Object(_, fields) if fields.is_empty() => f.write_str("no value"),
            Now::Object(_, fields) => f.write_str(&fields.iter().map(f64::to_string).collect::<Vec<_>>().join(", ")),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub kind: PointKind,
    /// Only shown; of a number alone.
    #[serde(default)]
    pub unit: String,
    /// A number; of a switch 1 (on) or 0 (off); of a text 0.
    #[serde(default)]
    pub value: f64,
    /// Of a text; else empty.
    #[serde(default)]
    pub text: String,
    /// Of an object, empty while it has no value; else none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<f64>>,
    /// The last change of name or unit: what two people who edit are compared by.
    pub modified: DateTime<Utc>,
    /// The last change of the value.
    pub changed: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// Where its value comes from, of a point of `What::Value` and no other.
    #[serde(flatten)]
    pub reads: Option<Reads>,
    /// Whether it ever had a value; says nothing of an internal one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read: bool,
    #[serde(skip)]
    pub state: State,
    /// Whether it was good since the start, the last edit of its connector or its switching on:
    /// only then is something of a point with a source an event.
    #[serde(skip)]
    fresh: bool,
    /// Since when it is old: the start of the service for what was read before it.
    #[serde(skip)]
    pub since: Option<DateTime<Utc>>,
    /// The name as it is read: of a point with a source `"{connector} / {name}"`. Filled by the hub.
    #[serde(skip)]
    pub shown: String,
}

/// Why something was not made or changed.
#[derive(Debug, PartialEq)]
pub enum Refused {
    Gone,
    Full,
    /// Another point has the name.
    Name,
    /// Not a number within the bounds, or a text that is too long or of several lines.
    Value,
    /// A value of another kind than the point's.
    Kind,
    /// The point belongs to a connector: only the service writes it.
    OfConnector,
    /// The database did not take it: its sentence.
    Store(String),
}

/// Whether a value that was asked for is taken.
pub fn valid(value: f64) -> bool {
    value.is_finite() && value.abs() <= VALUE_MOST
}

/// A value that arithmetic made, as it is kept: within the bounds; what is no number leaves `before`.
fn clamped(value: f64, before: f64) -> f64 {
    if value.is_nan() { before } else { value.clamp(-VALUE_MOST, VALUE_MOST) }
}

/// Whether a value of its kind that was asked for is taken.
fn fits(value: &Now) -> bool {
    match value {
        Now::Number(v) => valid(*v),
        Now::Switch(_) => true,
        Now::Text(t) => t.chars().count() <= TEXT_MOST && !t.chars().any(char::is_control),
        Now::Object(of, fields) => fields.is_empty() || of.check(fields).is_ok(),
    }
}

/// A text as it is kept: one line of at most `TEXT_MOST` characters.
fn one_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(TEXT_MOST).collect()
}

impl Point {
    pub fn now(&self) -> Now {
        match self.kind {
            PointKind::Number => Now::Number(self.value),
            PointKind::Switch => Now::Switch(self.value != 0.0),
            PointKind::Text => Now::Text(self.text.clone()),
            PointKind::Object(of) => Now::Object(of, self.fields.clone().unwrap_or_default()),
        }
    }

    /// No value, as its kind has none.
    fn blank(&mut self) {
        (self.value, self.text) = (0.0, String::new());
        self.fields = matches!(self.kind, PointKind::Object(_)).then(Vec::new);
    }

    /// The register it reads, of a Modbus device.
    pub fn register(&self) -> Option<&Register> {
        if let Some(Reads::Modbus(register)) = &self.reads { Some(register) } else { None }
    }

    /// The topic it hears, at an MQTT broker.
    pub fn topic(&self) -> Option<&Topic> {
        if let Some(Reads::Mqtt(topic)) = &self.reads { Some(topic) } else { None }
    }

    /// The node it reads, of an OPC UA server.
    pub fn node(&self) -> Option<&Node> {
        if let Some(Reads::OpcUa(node)) = &self.reads { Some(node) } else { None }
    }

    /// Of a point of an SNMP device.
    pub fn item(&self) -> Option<&Item> {
        if let Some(Reads::Snmp(item)) = &self.reads { Some(item) } else { None }
    }

    /// Takes a value of its own kind, kept within the bounds; false: it is of another kind.
    fn put(&mut self, value: Now) -> bool {
        match (self.kind, value) {
            (PointKind::Number, Now::Number(v)) => self.value = clamped(v, self.value),
            (PointKind::Switch, Now::Switch(on)) => self.value = f64::from(u8::from(on)),
            (PointKind::Text, Now::Text(t)) => self.text = one_line(&t),
            // A value is never taken away.
            (PointKind::Object(of), Now::Object(other, fields)) if of == other && of.check(&fields).is_ok() => self.fields = Some(fields),
            _ => return false,
        }
        true
    }

    /// As it came out of the database.
    fn tidy(&mut self) {
        self.value = match self.kind {
            PointKind::Number => clamped(self.value, 0.0),
            PointKind::Switch => f64::from(u8::from(self.value == 1.0)),
            PointKind::Text | PointKind::Object(_) => 0.0,
        };
        self.text = if self.kind == PointKind::Text { one_line(&self.text) } else { String::new() };
        self.fields = match self.kind {
            PointKind::Object(of) => Some(self.fields.take().filter(|f| of.check(f).is_ok()).unwrap_or_default()),
            _ => None,
        };
    }
}

#[derive(Default)]
struct Held {
    points: HashMap<Uuid, Point>,
    /// The points whose value is not in the database yet.
    dirty: HashSet<Uuid>,
    /// The names of the connectors, as they are told.
    names: HashMap<Uuid, String>,
}

impl Held {
    fn shown(&self, p: &Point) -> String {
        match &p.source {
            Some(s) => format!("{} / {}", self.names.get(&s.connector).map_or("", String::as_str), p.name),
            None => p.name.clone(),
        }
    }

    /// A point as it is handed out, with its shown name.
    fn out(&self, p: &Point) -> Point {
        Point { shown: self.shown(p), ..p.clone() }
    }

    fn taken(&self, but: Option<Uuid>, name: &str) -> bool {
        self.points.values().any(|p| Some(p.id) != but && same_name(&self.shown(p), name))
    }

    fn of(&self, connector: Uuid, what: What) -> Option<Uuid> {
        let source = Some(Source { connector, what });
        self.points.values().find(|p| p.source == source).map(|p| p.id)
    }
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The hub. `add`, `edit`, `remove`, `add_read_points`, `edit_read_points`, `remove_read_points`, `make` and `unmake` are called with `store.editing()` held;
/// `persist` takes it itself. It is always taken before the hub's own lock.
pub struct Points {
    store: Arc<Store>,
    held: Mutex<Held>,
    /// Goes up with every change, for who sends the new values on.
    told: watch::Sender<u64>,
    /// Every change one by one, for the rules that wait for one.
    changes: broadcast::Sender<Change>,
}

impl Points {
    pub fn new(store: Arc<Store>) -> Arc<Points> {
        // A value whose source cannot be read (of a later version) is left where it is.
        let known = |p: &Point| p.reads.is_some() || p.source.is_none_or(|s| s.what != What::Value);
        let points = store.points().into_iter().filter(known).map(|mut p: Point| {
            p.tidy();
            if let Some(source) = &p.source {
                // The last error is what it is; the rest is not known to be current after a start.
                p.fresh = source.what == What::Error;
                p.state = match (p.fresh, p.read) {
                    (true, _) => State::Good,
                    (false, true) => State::Old,
                    (false, false) => State::Waiting,
                };
                p.since = (p.state == State::Old).then(Utc::now);
            }
            (p.id, p)
        });
        let held = Held { points: points.collect(), dirty: HashSet::new(), names: HashMap::new() };
        Arc::new(Points { store, held: Mutex::new(held), told: watch::Sender::new(0), changes: broadcast::Sender::new(CHANGES_AT_MOST) })
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tell(&self) {
        self.told.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn send(&self, point: Uuid, what: Happened, now: Now) {
        // Nobody listening is no failure.
        let _ = self.changes.send(Change { point, what, now });
    }

    /// Every point, by the name it is shown by; of two that have the same the internal one first.
    pub fn list(&self) -> Vec<Point> {
        let held = self.held();
        let mut all: Vec<Point> = held.points.values().map(|p| held.out(p)).collect();
        all.sort_by(|a, b| crate::report::natural(&a.shown, &b.shown).then(a.source.is_some().cmp(&b.source.is_some())));
        all
    }

    pub fn get(&self, id: Uuid) -> Option<Point> {
        let held = self.held();
        held.points.get(&id).map(|p| held.out(p))
    }

    /// Every value that is current by the id of its point, for the comparisons of rules.
    pub fn values(&self) -> HashMap<Uuid, Now> {
        self.held().points.values().filter(|p| p.state == State::Good).map(|p| (p.id, p.now())).collect()
    }

    /// What every point is, whatever its state.
    pub fn kinds(&self) -> HashMap<Uuid, Shape> {
        let held = self.held();
        held.points.values().map(|p| (p.id, Shape { kind: p.kind, name: held.shown(p), source: p.source.is_some(), writable: p.reads.as_ref().is_some_and(Reads::writable) })).collect()
    }

    /// Whether each of these points may be used so; else why the first may not. One that is gone passes.
    pub fn may_show(&self, ids: impl Iterator<Item = Uuid>, used: Use) -> Result<(), String> {
        let held = self.held();
        match ids.filter_map(|id| held.points.get(&id)).find(|p| !p.kind.may(used)) {
            Some(p) => Err(p.kind.refusal(&held.shown(p))),
            None => Ok(()),
        }
    }

    /// Every change from now on.
    pub fn changes(&self) -> broadcast::Receiver<Change> {
        self.changes.subscribe()
    }

    /// Hears that something changed, without asking again and again.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.told.subscribe()
    }

    /// The value becomes what `f` makes of it, kept within the bounds; `persist` writes it later.
    /// `f` runs under the hub's lock, so it only calculates. `Gone`: there is no such point;
    /// `Kind`: `f` makes nothing of this one's kind, and it stays.
    pub fn change(&self, id: Uuid, f: impl FnOnce(&Now) -> Option<Now>) -> Result<Now, Refused> {
        let (value, differs) = {
            let mut held = self.held();
            let Held { points, dirty, .. } = &mut *held;
            let p = points.get_mut(&id).ok_or(Refused::Gone)?;
            if p.source.is_some() {
                return Err(Refused::OfConnector);
            }
            let before = p.now();
            if !f(&before).is_some_and(|new| p.put(new)) {
                return Err(Refused::Kind);
            }
            let now = p.now();
            let differs = now != before;
            if differs {
                p.changed = Utc::now();
                dirty.insert(id);
                self.send(id, Happened::Value, now.clone());
            }
            (now, differs)
        };
        if differs {
            self.tell();
        }
        Ok(value)
    }

    /// A new point, of the kind of its first value. Only a number has a unit.
    pub fn add(&self, name: String, unit: String, value: impl Into<Now>) -> Result<Point, Refused> {
        let value = value.into();
        if !fits(&value) {
            return Err(Refused::Value);
        }
        {
            let held = self.held();
            if held.points.values().filter(|p| p.source.is_none()).count() >= POINTS_AT_MOST {
                return Err(Refused::Full);
            }
            if held.taken(None, &name) {
                return Err(Refused::Name);
            }
        }
        let now = Utc::now();
        let kind = value.kind();
        let unit = if kind == PointKind::Number { unit } else { String::new() };
        let mut p = Point { id: Uuid::new_v4(), shown: name.clone(), name, kind, unit, value: 0.0, text: String::new(), modified: now, changed: now, source: None, reads: None, read: false, state: State::Good, fresh: true, since: None, fields: None };
        p.blank();
        p.put(value);
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        self.held().points.insert(p.id, p.clone());
        self.tell();
        Ok(p)
    }

    /// Name and unit of a point, and its value where one is set by hand.
    pub fn edit(&self, id: Uuid, name: String, unit: String, value: Option<Now>) -> Result<Point, Refused> {
        if value.as_ref().is_some_and(|v| !fits(v)) {
            return Err(Refused::Value);
        }
        let mut p = {
            let held = self.held();
            let Some(p) = held.points.get(&id) else { return Err(Refused::Gone) };
            if p.source.is_some() {
                return Err(Refused::OfConnector);
            }
            // A connector renamed onto its name takes nothing from it: it may still be edited.
            if p.name != name && held.taken(Some(id), &name) {
                return Err(Refused::Name);
            }
            p.clone()
        };
        let now = Utc::now();
        let unit = if p.kind == PointKind::Number { unit } else { String::new() };
        if p.name != name || p.unit != unit {
            (p.name, p.unit, p.modified) = (name, unit, now);
        }
        let by_hand = value.is_some();
        if let Some(v) = value {
            let before = p.now();
            if !p.put(v) {
                return Err(Refused::Kind);
            }
            if p.now() != before {
                p.changed = now;
            }
        }
        self.store.try_save_point(&p).map_err(Refused::Store)?;
        {
            let mut held = self.held();
            let Held { points, dirty, .. } = &mut *held;
            let Some(held_now) = points.get_mut(&id) else { return Err(Refused::Gone) };
            let before = held_now.now();
            // A rule may have written meanwhile: without a value set by hand what it wrote stays.
            if by_hand {
                dirty.remove(&id);
            } else {
                (p.value, p.text, p.fields, p.changed) = (held_now.value, held_now.text.clone(), held_now.fields.clone(), held_now.changed);
            }
            p.shown = p.name.clone();
            *held_now = p.clone();
            if p.now() != before {
                self.send(id, Happened::Value, p.now());
            }
        }
        self.tell();
        Ok(p)
    }

    pub fn remove(&self, id: Uuid) -> Result<(), Refused> {
        if self.held().points.get(&id).is_some_and(|p| p.source.is_some()) {
            return Err(Refused::OfConnector);
        }
        self.delete(id).map_err(Refused::Store)
    }

    fn delete(&self, id: Uuid) -> Result<(), String> {
        self.store.try_delete_point(id)?;
        {
            let mut held = self.held();
            held.points.remove(&id);
            held.dirty.remove(&id);
        }
        self.tell();
        Ok(())
    }

    // ---------- the points of connectors (connectors.rs, which alone calls these)

    /// The name of a connector, for the shown names of its points.
    pub fn name_connector(&self, connector: Uuid, name: &str) {
        self.held().names.insert(connector, name.to_string());
        self.tell();
    }

    pub fn of(&self, connector: Uuid, what: What) -> Option<Uuid> {
        self.held().of(connector, what)
    }

    /// The points of a connector.
    pub fn ids_of(&self, connector: Uuid) -> Vec<Uuid> {
        self.held().points.values().filter(|p| p.source.is_some_and(|s| s.connector == connector)).map(|p| p.id).collect()
    }

    /// The point of a connector, made and stored when it has none.
    pub fn make(&self, connector: Uuid, what: What) -> Result<Uuid, String> {
        if let Some(id) = self.of(connector, what) {
            return Ok(id);
        }
        let now = Utc::now();
        let kept = what == What::Error;
        let p = Point {
            id: Uuid::new_v4(),
            name: what.name().to_string(),
            kind: what.kind(),
            unit: String::new(),
            value: 0.0,
            text: String::new(),
            modified: now,
            changed: now,
            source: Some(Source { connector, what }),
            reads: None,
            read: kept,
            state: if kept { State::Good } else { State::Waiting },
            fresh: kept,
            since: None,
            shown: String::new(),
            fields: None,
        };
        self.store.try_save_point(&p)?;
        let id = p.id;
        self.held().points.insert(id, p);
        self.tell();
        Ok(id)
    }

    /// The points that read a value of the connector.
    pub fn read_points(&self, connector: Uuid) -> Vec<Point> {
        let held = self.held();
        let source = Some(Source { connector, what: What::Value });
        held.points.values().filter(|p| p.source == source).map(|p| held.out(p)).collect()
    }

    /// Those of them that hear `topic`.
    pub fn of_topic(&self, connector: Uuid, topic: &str) -> Vec<Point> {
        let held = self.held();
        let source = Some(Source { connector, what: What::Value });
        held.points.values().filter(|p| p.source == source && p.topic().is_some_and(|t| t.topic == topic)).map(|p| held.out(p)).collect()
    }

    /// The topics every point hears and is sent to, as the nodes of a rule name them.
    pub fn topics(&self) -> Topics {
        let held = self.held();
        let mut topics = Topics::default();
        for p in held.points.values() {
            let (Some(source), Some(topic)) = (p.source, p.topic()) else { continue };
            let of = |topic: &str| (source.connector.to_string(), topic.to_string(), p.id.to_string());
            topics.heard.push(of(&topic.topic));
            if !topic.to.is_empty() {
                topics.sent.push(of(&topic.to));
            }
        }
        topics
    }

    /// New points that read values of the connector, all or none: each waits for its first one. Refused with the place in
    /// `new` of the one it is about.
    pub fn add_read_points(&self, connector: Uuid, new: Vec<(String, String, Takes)>) -> Result<Vec<Point>, (usize, Refused)> {
        let now = Utc::now();
        let source = Some(Source { connector, what: What::Value });
        let mut made: Vec<Point> = Vec::with_capacity(new.len());
        {
            let held = self.held();
            let there = held.points.values().filter(|p| p.source.is_some_and(|s| s.what == What::Value)).count();
            for (at, (name, unit, Takes { kind, reads })) in new.into_iter().enumerate() {
                if there + at >= CONNECTOR_POINTS_AT_MOST {
                    return Err((at, Refused::Full));
                }
                let unit = if kind == PointKind::Number { unit } else { String::new() };
                let mut p = Point { id: Uuid::new_v4(), shown: String::new(), name, kind, unit, value: 0.0, text: String::new(), modified: now, changed: now, source, reads: Some(reads), read: false, state: State::Waiting, fresh: false, since: None, fields: None };
                p.blank();
                p.shown = held.shown(&p);
                if held.taken(None, &p.shown) || made.iter().any(|other| same_name(&other.shown, &p.shown)) {
                    return Err((at, Refused::Name));
                }
                made.push(p);
            }
        }
        self.store.try_save_points(&made).map_err(|said| (0, Refused::Store(said)))?;
        self.held().points.extend(made.iter().map(|p| (p.id, p.clone())));
        self.tell();
        Ok(made)
    }

    /// Name, unit and what is read of such points, all or none, refused as `add_read_points`. What reads another thing
    /// than before starts over: the value it has is not one of that.
    pub fn edit_read_points(&self, changes: Vec<(Uuid, String, String, Takes)>) -> Result<Vec<Point>, (usize, Refused)> {
        let mut edited: Vec<(Point, bool)> = Vec::with_capacity(changes.len());
        {
            let held = self.held();
            for (at, (id, name, unit, Takes { kind, reads })) in changes.into_iter().enumerate() {
                let Some(mut p) = held.points.get(&id).filter(|p| p.reads.is_some()).cloned() else { return Err((at, Refused::Gone)) };
                // A register may become a coil and the other way round, and a topic may hold something else.
                let holds_another = std::mem::replace(&mut p.kind, kind) != kind;
                let renamed = p.name != name;
                let unit = if p.kind == PointKind::Number { unit } else { String::new() };
                let another = holds_another || !p.reads.as_ref().is_some_and(|before| before.same_thing(&reads));
                if renamed || p.unit != unit || holds_another || p.reads.as_ref() != Some(&reads) {
                    (p.name, p.unit, p.reads, p.modified) = (name, unit, Some(reads), Utc::now());
                }
                p.shown = held.shown(&p);
                if (renamed && held.taken(Some(id), &p.shown)) || edited.iter().any(|(other, _)| same_name(&other.shown, &p.shown)) {
                    return Err((at, Refused::Name));
                }
                if another {
                    p.blank();
                    (p.read, p.state, p.fresh, p.since, p.changed) = (false, State::Waiting, false, None, p.modified);
                }
                edited.push((p, another));
            }
        }
        let stored: Vec<Point> = edited.iter().map(|(p, _)| p.clone()).collect();
        self.store.try_save_points(&stored).map_err(|said| (0, Refused::Store(said)))?;
        let mut out = Vec::with_capacity(edited.len());
        {
            let mut held = self.held();
            for (at, (mut p, another)) in edited.into_iter().enumerate() {
                let Held { points, dirty, .. } = &mut *held;
                let Some(held_now) = points.get_mut(&p.id) else { return Err((at, Refused::Gone)) };
                // It may have been read meanwhile.
                if another {
                    dirty.remove(&p.id);
                } else {
                    (p.value, p.text, p.fields, p.changed, p.read, p.state, p.fresh, p.since) = (held_now.value, held_now.text.clone(), held_now.fields.clone(), held_now.changed, held_now.read, held_now.state, held_now.fresh, held_now.since);
                }
                *held_now = p.clone();
                out.push(p);
            }
        }
        self.tell();
        Ok(out)
    }

    /// Deletes such points, all or none.
    pub fn remove_read_points(&self, ids: &[Uuid]) -> Result<(), Refused> {
        if !ids.iter().all(|id| self.held().points.get(id).is_some_and(|p| p.reads.is_some())) {
            return Err(Refused::Gone);
        }
        self.store.try_delete_points(ids).map_err(Refused::Store)?;
        {
            let mut held = self.held();
            for id in ids {
                held.points.remove(id);
                held.dirty.remove(id);
            }
        }
        self.tell();
        Ok(())
    }

    /// Deletes a connector with its points, all or none.
    pub fn unmake(&self, connector: Uuid) -> Result<(), String> {
        let ids = self.ids_of(connector);
        self.store.try_delete_connector(connector, &ids)?;
        {
            let mut held = self.held();
            for id in &ids {
                held.points.remove(id);
                held.dirty.remove(id);
            }
            held.names.remove(&connector);
        }
        self.tell();
        Ok(())
    }

    /// A value the connector read: the point is good.
    pub fn tell_value(&self, id: Uuid, value: Now) {
        self.take_read(id, None, value, false);
    }

    /// As `tell_value`, of a reading of the point as it was at `modified`: one edited meanwhile does not take it.
    pub fn tell_read(&self, id: Uuid, modified: DateTime<Utc>, value: Now) {
        self.take_read(id, Some(modified), value, false);
    }

    /// As `tell_read`, of a message. A `kept` one says how something was, not that something happened: its value is
    /// no event, that the point is current again is.
    pub fn tell_heard(&self, id: Uuid, modified: DateTime<Utc>, value: Now, kept: bool) {
        self.take_read(id, Some(modified), value, kept);
    }

    fn take_read(&self, id: Uuid, modified: Option<DateTime<Utc>>, value: Now, quiet: bool) {
        let mut held = self.held();
        let Held { points, dirty, .. } = &mut *held;
        let Some(p) = points.get_mut(&id).filter(|p| p.source.is_some() && modified.is_none_or(|m| p.modified == m)) else { return };
        let (before, was, fresh, first) = (p.now(), p.state, p.fresh, !p.read);
        if !p.put(value) {
            return;
        }
        let now = p.now();
        // A new error in the words of the one before is told all the same: connectors.rs tells each once.
        let differs = now != before || p.source.is_some_and(|s| s.what == What::Error);
        (p.read, p.state, p.fresh, p.since) = (true, State::Good, true, None);
        if differs || first {
            p.changed = Utc::now();
            dirty.insert(id);
        }
        if fresh {
            if was == State::Old {
                self.send(id, Happened::Back, now.clone());
            }
            if differs && !quiet {
                self.send(id, Happened::Value, now);
            }
        }
        if differs || first || was != State::Good {
            self.tell();
        }
    }

    /// Nothing goes wrong any more: the last error is empty, which is no event.
    pub fn no_error(&self, id: Uuid) {
        let mut held = self.held();
        let Held { points, dirty, .. } = &mut *held;
        let Some(p) = points.get_mut(&id).filter(|p| p.source.is_some_and(|s| s.what == What::Error) && !p.text.is_empty()) else { return };
        (p.text, p.changed) = (String::new(), Utc::now());
        dirty.insert(id);
        self.tell();
    }

    /// The connector was switched off: the switch is off, which is known, and no event.
    pub fn switched_off(&self, id: Uuid) {
        let mut held = self.held();
        let Held { points, dirty, .. } = &mut *held;
        let Some(p) = points.get_mut(&id).filter(|p| p.source.is_some()) else { return };
        if p.value != 0.0 || !p.read {
            (p.value, p.read, p.changed) = (0.0, true, Utc::now());
            dirty.insert(id);
        }
        (p.state, p.fresh, p.since) = (State::Good, false, None);
        self.tell();
    }

    /// The value is not current any more; with `anew` it starts over, as after a start: no event
    /// until it was good again. The last error stays as it is.
    pub fn not_current(&self, id: Uuid, anew: bool) {
        let mut held = self.held();
        let Some(p) = held.points.get_mut(&id).filter(|p| p.source.is_some_and(|s| s.what != What::Error)) else { return };
        if anew {
            p.fresh = false;
        }
        if p.state != State::Good {
            return;
        }
        (p.state, p.since) = (State::Old, Some(Utc::now()));
        if p.fresh {
            self.send(id, Happened::Lost, p.now());
        }
        self.tell();
    }

    /// Writes the values that changed. Names and units stay as the database has them, and a point
    /// that is gone there is not made again.
    pub fn persist(&self) {
        if self.held().dirty.is_empty() {
            return;
        }
        let _editing = self.store.editing();
        let due: Vec<Point> = {
            let mut held = self.held();
            let ids = std::mem::take(&mut held.dirty);
            ids.iter().filter_map(|id| held.points.get(id).cloned()).collect()
        };
        let mut stored: HashMap<Uuid, Point> = self.store.points().into_iter().map(|p| (p.id, p)).collect();
        let mut written = vec![];
        for now in due {
            let Some(mut p) = stored.remove(&now.id) else { continue };
            (p.value, p.text, p.fields, p.changed, p.read) = (now.value, now.text, now.fields, now.changed, now.read);
            written.push(p);
        }
        // Not taken (the store said so in the log): tried again with the next round.
        if self.store.try_save_points(&written).is_err() {
            self.held().dirty.extend(written.iter().map(|p| p.id));
        }
    }

    /// The saving: runs as long as the service; `main` calls `persist` once more at its stop.
    pub async fn run(self: Arc<Self>) {
        loop {
            tokio::time::sleep(SAVE_EVERY).await;
            let points = self.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || points.persist()).await {
                crate::error!("the values of the data points could not be saved {}", crate::log::kv("said", &e.to_string()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub() -> (Arc<Store>, Arc<Points>) {
        let path = std::env::temp_dir().join(format!("oxc-points-{}.db", Uuid::new_v4().simple()));
        let store = Arc::new(Store::open(&path).unwrap());
        let points = Points::new(store.clone());
        (store, points)
    }

    /// Counts on a number as a rule does.
    fn count(points: &Points, id: Uuid, f: impl FnOnce(f64) -> f64) -> Result<Now, Refused> {
        points.change(id, |old| match old {
            Now::Number(v) => Some(Now::Number(f(*v))),
            _ => None,
        })
    }

    #[test]
    fn a_value_stays_a_number_within_the_bounds() {
        let (_store, points) = hub();
        for refused in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 2e12, -2e12] {
            assert_eq!(points.add("Cars".into(), String::new(), refused), Err(Refused::Value), "{refused}");
        }
        let id = points.add("Cars".into(), String::new(), 5.0).unwrap().id;
        assert_eq!(points.edit(id, "Cars".into(), String::new(), Some(Now::Number(f64::NAN))), Err(Refused::Value));
        assert_eq!(count(&points, id, |v| v + 1.0), Ok(Now::Number(6.0)));
        assert_eq!(count(&points, id, |_| f64::NAN), Ok(Now::Number(6.0)));
        assert_eq!(count(&points, id, |_| f64::INFINITY), Ok(Now::Number(VALUE_MOST)));
        assert_eq!(count(&points, id, |v| -v * 10.0), Ok(Now::Number(-VALUE_MOST)));
        assert_eq!(points.values().get(&id), Some(&Now::Number(-VALUE_MOST)));
    }

    fn add_one(points: &Points, connector: Uuid, name: String, unit: String, reads: Takes) -> Result<Point, Refused> {
        points.add_read_points(connector, vec![(name, unit, reads)]).map(|mut all| all.remove(0)).map_err(|(_, why)| why)
    }

    fn edit_one(points: &Points, id: Uuid, name: String, unit: String, reads: Takes) -> Result<Point, Refused> {
        points.edit_read_points(vec![(id, name, unit, reads)]).map(|mut all| all.remove(0)).map_err(|(_, why)| why)
    }

    #[test]
    fn many_points_of_a_connector_are_made_changed_and_deleted_all_or_none() {
        let (store, points) = hub();
        let connector = Uuid::new_v4();
        points.name_connector(connector, "Meter");
        let at = |address| Takes::modbus(Register { address, ..Register::default() });
        let new = |names: &[&str]| names.iter().map(|n| (n.to_string(), String::new(), at(0))).collect::<Vec<_>>();
        assert_eq!(points.add_read_points(connector, new(&["A", "B", "a"])), Err((2, Refused::Name)));
        assert!(points.list().is_empty() && store.points().is_empty());
        let made = points.add_read_points(connector, new(&["A", "B"])).unwrap();
        let (a, b) = (made[0].id, made[1].id);
        points.tell_value(a, Now::Number(5.0));
        assert_eq!(points.edit_read_points(vec![(a, "C".into(), String::new(), at(0)), (b, "A".into(), String::new(), at(1)), (Uuid::new_v4(), "D".into(), String::new(), at(0))]), Err((1, Refused::Name)));
        assert_eq!(points.edit_read_points(vec![(a, "C".into(), String::new(), at(0)), (b, "c".into(), String::new(), at(1))]), Err((1, Refused::Name)));
        assert_eq!(points.get(a).unwrap().name, "A");
        let changed = points.edit_read_points(vec![(a, "C".into(), "kW".into(), at(0)), (b, "D".into(), String::new(), at(1))]).unwrap();
        assert_eq!((changed[0].value, changed[0].shown.as_str(), changed[1].state), (5.0, "Meter / C", State::Waiting));
        assert_eq!(points.remove_read_points(&[a, Uuid::new_v4()]), Err(Refused::Gone));
        assert_eq!(store.points().len(), 2);
        points.remove_read_points(&[a, b]).unwrap();
        assert!(points.list().is_empty() && store.points().is_empty());
    }

    #[test]
    fn counting_on_a_point_that_is_not_there_does_nothing_and_tells_nobody() {
        let (_store, points) = hub();
        let heard = points.subscribe();
        assert_eq!(count(&points, Uuid::new_v4(), |v| v + 1.0), Err(Refused::Gone));
        assert!(!heard.has_changed().unwrap() && points.values().is_empty());
    }

    #[test]
    fn a_count_is_written_later_and_never_undoes_a_rename_or_brings_back_a_deleted_point() {
        let (store, points) = hub();
        let heard = points.subscribe();
        let id = points.add("Cars".into(), String::new(), 0.0).unwrap().id;
        let gone = points.add("Vans".into(), String::new(), 0.0).unwrap().id;
        count(&points, id, |v| v + 3.0).unwrap();
        count(&points, gone, |v| v + 1.0).unwrap();
        assert!(heard.has_changed().unwrap());
        assert!(store.points().iter().all(|p| p.value == 0.0), "a count does not write by itself");
        // Renamed in the database, deleted there: the values go into what is there.
        let mut renamed = store.points().into_iter().find(|p| p.id == id).unwrap();
        renamed.name = "Trucks".into();
        store.try_save_point(&renamed).unwrap();
        store.try_delete_point(gone).unwrap();
        points.persist();
        assert_eq!(store.points().iter().map(|p| (p.name.clone(), p.value)).collect::<Vec<_>>(), [("Trucks".to_string(), 3.0)]);
        assert_eq!(Points::new(store).values().get(&id), Some(&Now::Number(3.0)));
    }

    #[test]
    fn a_switch_and_a_text_keep_their_kind_take_no_unit_and_are_written_and_read_again() {
        let (store, points) = hub();
        let door = points.add("Door".into(), "cars".into(), Now::Switch(true)).unwrap();
        assert_eq!((door.kind, door.value, door.unit.as_str(), door.text.as_str()), (PointKind::Switch, 1.0, "", ""));
        let note = points.add("Note".into(), "cars".into(), Now::Text(String::new())).unwrap();
        assert_eq!((note.kind, note.value, note.unit.as_str(), note.text.as_str()), (PointKind::Text, 0.0, "", ""));
        for refused in ["x".repeat(TEXT_MOST + 1), "a\nb".into()] {
            assert_eq!(points.add("More".into(), String::new(), Now::Text(refused.clone())), Err(Refused::Value));
            assert_eq!(points.edit(note.id, "Note".into(), String::new(), Some(Now::Text(refused))), Err(Refused::Value));
        }
        // A value of another kind is not taken, and nothing changes.
        assert_eq!(points.edit(door.id, "Door".into(), String::new(), Some(Now::Number(1.0))), Err(Refused::Kind));
        assert_eq!(points.change(note.id, |_| Some(Now::Switch(true))), Err(Refused::Kind));
        assert_eq!(points.change(door.id, |_| None), Err(Refused::Kind));
        assert_eq!(points.change(door.id, |_| Some(Now::Switch(false))), Ok(Now::Switch(false)));
        assert_eq!(points.change(note.id, |_| Some(Now::Text("Gate 2".into()))), Ok(Now::Text("Gate 2".into())));
        points.persist();
        let again = Points::new(store);
        assert_eq!((again.values().get(&door.id), again.values().get(&note.id)), (Some(&Now::Switch(false)), Some(&Now::Text("Gate 2".into()))));
    }

    #[test]
    fn a_data_point_stored_without_a_kind_is_a_number() {
        let path = std::env::temp_dir().join(format!("oxc-points-{}.db", Uuid::new_v4().simple()));
        let id = Uuid::new_v4();
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute("CREATE TABLE points(id TEXT PRIMARY KEY, json TEXT NOT NULL)", []).unwrap();
            let json = format!(r#"{{"id":"{id}","name":"Cars","unit":"cars","value":4.0,"modified":"2026-01-01T00:00:00Z","changed":"2026-01-01T00:00:00Z"}}"#);
            db.execute("INSERT INTO points(id, json) VALUES(?1, ?2)", rusqlite::params![id.to_string(), json]).unwrap();
        }
        let points = Points::new(Arc::new(Store::open(&path).unwrap()));
        let p = points.get(id).unwrap();
        assert_eq!((p.kind, p.value, p.unit.as_str(), p.text.as_str()), (PointKind::Number, 4.0, "cars", ""));
    }

    #[test]
    fn a_position_is_stored_and_read_again_and_a_point_without_a_kind_stays_a_number() {
        let (store, points) = hub();
        let kind = PointKind::Object(&POSITION);
        let drone = points.add("Drone".into(), "m".into(), Now::Object(&POSITION, vec![])).unwrap();
        assert_eq!((drone.kind, drone.fields.clone(), drone.unit.as_str(), drone.value, drone.now().to_string()), (kind, Some(vec![]), "", 0.0, "no value".to_string()));
        let bike = points.add("Bike".into(), String::new(), Now::Object(&POSITION, vec![48.2082, 16.3738])).unwrap();
        assert_eq!((bike.now().to_string(), serde_json::to_value(&bike).unwrap()["kind"].clone()), ("48.2082, 16.3738".to_string(), serde_json::json!("position")));
        assert_eq!(points.change(drone.id, |_| Some(Now::Object(&POSITION, vec![-90.0, 180.0]))), Ok(Now::Object(&POSITION, vec![-90.0, 180.0])));
        points.persist();
        let again = Points::new(store);
        assert_eq!(again.get(drone.id).unwrap().fields, Some(vec![-90.0, 180.0]));
        assert_eq!(again.get(bike.id).unwrap().now(), Now::Object(&POSITION, vec![48.2082, 16.3738]));
        let number = points.add("Cars".into(), String::new(), 1.0).unwrap();
        assert!(serde_json::to_value(&number).unwrap().get("fields").is_none());
        let mut plain = serde_json::to_value(&number).unwrap();
        plain.as_object_mut().unwrap().remove("kind");
        assert_eq!(serde_json::from_value::<Point>(plain).unwrap().kind, PointKind::Number);
    }

    #[test]
    fn the_fields_of_a_position_are_within_their_limits_and_a_value_is_never_taken_away() {
        let (_store, points) = hub();
        for (refused, said) in [(vec![90.5, 0.0], "Latitude is a number from -90 to 90."), (vec![0.0, -180.5], "Longitude is a number from -180 to 180."), (vec![f64::NAN, 0.0], "Latitude is a number from -90 to 90."), (vec![1.0], "A position is a latitude and a longitude.")] {
            assert_eq!(POSITION.check(&refused), Err(said.to_string()), "{refused:?}");
            assert_eq!(points.add("Drone".into(), String::new(), Now::Object(&POSITION, refused)), Err(Refused::Value));
        }
        let id = points.add("Drone".into(), String::new(), Now::Object(&POSITION, vec![1.0, 2.0])).unwrap().id;
        assert_eq!(points.change(id, |_| Some(Now::Object(&POSITION, vec![]))), Err(Refused::Kind));
        assert_eq!(points.change(id, |_| Some(Now::Number(1.0))), Err(Refused::Kind));
        assert_eq!(points.get(id).unwrap().fields, Some(vec![1.0, 2.0]));
        assert_eq!(points.may_show([id].into_iter(), Use::Map), Ok(()));
        for used in [Use::Dashboard, Use::Overlay, Use::Pill, Use::Rules] {
            assert_eq!(points.may_show([id].into_iter(), used), Err("“Drone” is a position. It is shown on a geographic map as a moving item.".to_string()));
        }
        let cars = points.add("Cars".into(), String::new(), 1.0).unwrap().id;
        assert_eq!(points.may_show([cars].into_iter(), Use::Map), Err("“Cars” is a number. A moving item shows a position.".to_string()));
        assert_eq!(points.may_show([cars, Uuid::new_v4()].into_iter(), Use::Dashboard), Ok(()));
    }

    #[test]
    fn names_are_unique_without_regard_to_case() {
        let (_store, points) = hub();
        points.add("Äpfel".into(), String::new(), 0.0).unwrap();
        assert_eq!(points.add("äPFEL".into(), String::new(), 0.0), Err(Refused::Name));
        let pears = points.add("Pears".into(), String::new(), 0.0).unwrap().id;
        assert_eq!(points.edit(pears, "ÄPFEL".into(), String::new(), None), Err(Refused::Name));
        // Its own name in other letters is not somebody else's.
        assert_eq!(points.edit(pears, "PEARS".into(), String::new(), None).unwrap().name, "PEARS");
    }

    #[test]
    fn there_are_at_most_five_hundred_points() {
        let (_store, points) = hub();
        for n in 0..POINTS_AT_MOST {
            points.add(format!("Point {n}"), String::new(), 0.0).unwrap();
        }
        assert_eq!(points.add("One more".into(), String::new(), 0.0), Err(Refused::Full));
        assert_eq!(points.list().len(), POINTS_AT_MOST);
        // The points of connectors are not counted.
        let connector = Uuid::new_v4();
        points.make(connector, What::Connected).unwrap();
        points.make(connector, What::Error).unwrap();
        assert_eq!(points.list().len(), POINTS_AT_MOST + 2);
    }

    /// The events that wait.
    fn heard(rx: &mut broadcast::Receiver<Change>) -> Vec<(Happened, Now)> {
        std::iter::from_fn(|| rx.try_recv().ok().map(|c| (c.what, c.now))).collect()
    }

    #[test]
    fn a_value_that_stays_is_no_change_and_no_event() {
        let (store, points) = hub();
        let id = points.add("Cars".into(), String::new(), 3.0).unwrap().id;
        let before = points.get(id).unwrap().changed;
        let mut rx = points.changes();
        let watched = points.subscribe();
        assert_eq!(count(&points, id, |v| v), Ok(Now::Number(3.0)));
        assert_eq!(points.edit(id, "Cars".into(), String::new(), Some(Now::Number(3.0))).unwrap().changed, before);
        points.persist();
        assert_eq!((heard(&mut rx), points.get(id).unwrap().changed, store.points()[0].changed), (vec![], before, before));
        assert!(watched.has_changed().unwrap(), "the edit told all the same");
        count(&points, id, |v| v + 1.0).unwrap();
        points.edit(id, "Cars".into(), String::new(), Some(Now::Number(9.0))).unwrap();
        assert_eq!(heard(&mut rx), [(Happened::Value, Now::Number(4.0)), (Happened::Value, Now::Number(9.0))]);
    }

    #[test]
    fn a_point_of_a_connector_is_waiting_good_or_old_and_its_first_value_is_no_event() {
        let (store, points) = hub();
        let connector = Uuid::new_v4();
        points.name_connector(connector, "Meter room");
        let id = points.make(connector, What::Connected).unwrap();
        assert_eq!(points.make(connector, What::Connected), Ok(id));
        let p = points.get(id).unwrap();
        assert_eq!((p.shown.as_str(), p.state, p.kind, points.values().get(&id)), ("Meter room / Connected", State::Waiting, PointKind::Switch, None));
        assert_eq!(points.kinds()[&id], Shape { kind: PointKind::Switch, name: "Meter room / Connected".into(), source: true, writable: false });
        let mut rx = points.changes();
        points.tell_value(id, Now::Switch(true));
        assert_eq!((heard(&mut rx), points.get(id).unwrap().state, points.values()[&id].clone()), (vec![], State::Good, Now::Switch(true)));
        points.tell_value(id, Now::Switch(true));
        points.tell_value(id, Now::Switch(false));
        assert_eq!(heard(&mut rx), [(Happened::Value, Now::Switch(false))]);
        points.not_current(id, false);
        assert_eq!((points.get(id).unwrap().state, points.values().get(&id)), (State::Old, None));
        points.not_current(id, false);
        points.tell_value(id, Now::Switch(true));
        assert_eq!(heard(&mut rx), [(Happened::Lost, Now::Switch(false)), (Happened::Back, Now::Switch(true)), (Happened::Value, Now::Switch(true))]);
        // Starting over: old, and what comes first is no event.
        points.not_current(id, true);
        points.tell_value(id, Now::Switch(false));
        assert_eq!(heard(&mut rx), []);
        points.tell_value(id, Now::Switch(true));
        points.switched_off(id);
        assert_eq!((points.get(id).unwrap().state, points.values()[&id].clone()), (State::Good, Now::Switch(false)));
        points.not_current(id, true);
        points.tell_value(id, Now::Switch(true));
        assert_eq!(heard(&mut rx), [(Happened::Value, Now::Switch(true))]);
        // After a restart: old and not fresh.
        points.persist();
        let again = Points::new(store);
        let mut rx = again.changes();
        assert_eq!((again.get(id).unwrap().state, again.values().get(&id)), (State::Old, None));
        again.tell_value(id, Now::Switch(false));
        assert_eq!((heard(&mut rx), again.get(id).unwrap().state), (vec![], State::Good));
    }

    #[test]
    fn a_point_that_reads_a_register_has_its_own_name_its_limit_and_starts_over_when_it_reads_another_thing() {
        let (store, points) = hub();
        let connector = Uuid::new_v4();
        points.name_connector(connector, "Meter");
        points.make(connector, What::Connected).unwrap();
        let register = Register::default();
        let p = add_one(&points, connector, "Power".into(), "kW".into(), Takes::modbus(register.clone())).unwrap();
        assert_eq!((p.shown.as_str(), p.kind, p.state, p.unit.as_str()), ("Meter / Power", PointKind::Number, State::Waiting, "kW"));
        assert_eq!(add_one(&points, connector, "power".into(), String::new(), Takes::modbus(register.clone())), Err(Refused::Name));
        assert_eq!(add_one(&points, connector, "Connected".into(), String::new(), Takes::modbus(register.clone())), Err(Refused::Name));
        assert_eq!(points.add("meter / power".into(), String::new(), 0.0), Err(Refused::Name));
        let coil = Register { table: crate::xmodbus::Table::Coil, ..register.clone() };
        assert_eq!(edit_one(&points, p.id, "Power".into(), String::new(), Takes::modbus(coil.clone())).map(|p| (p.kind, p.unit, p.state)), Ok((PointKind::Switch, String::new(), State::Waiting)));
        let p = edit_one(&points, p.id, "Power".into(), "kW".into(), Takes::modbus(register.clone())).unwrap();
        assert_eq!(p.kind, PointKind::Number);
        let relay = add_one(&points, connector, "Relay".into(), "kW".into(), Takes::modbus(coil)).unwrap();
        assert_eq!((relay.kind, relay.unit.as_str()), (PointKind::Switch, ""));
        points.tell_value(p.id, Now::Number(5.0));
        // A new name or how often it is read keeps the value; another address is another thing.
        let renamed = edit_one(&points, p.id, "Load".into(), "kW".into(), Takes::modbus(Register { every: 60, ..register.clone() })).unwrap();
        assert_eq!((renamed.value, renamed.state), (5.0, State::Good));
        let moved = edit_one(&points, p.id, "Load".into(), "kW".into(), Takes::modbus(Register { address: 1, ..register.clone() })).unwrap();
        assert_eq!((moved.value, moved.state, points.values().get(&p.id)), (0.0, State::Waiting, None));
        // A reading of the point as it was is not taken.
        points.tell_read(p.id, renamed.modified, Now::Number(7.0));
        assert_eq!(points.get(p.id).unwrap().state, State::Waiting);
        let mut rx = points.changes();
        points.tell_read(p.id, moved.modified, Now::Number(7.0));
        assert_eq!((heard(&mut rx), points.get(p.id).unwrap().value), (vec![], 7.0));
        // The limit is one for what is read and what is heard, of all connectors.
        let topic = || Takes::mqtt(PointKind::Text, Topic { topic: "site/a".into(), ..Topic::default() });
        for n in 2..CONNECTOR_POINTS_AT_MOST - 1 {
            add_one(&points, connector, format!("R{n}"), String::new(), Takes::modbus(register.clone())).unwrap();
        }
        add_one(&points, Uuid::new_v4(), "Heard".into(), String::new(), topic()).unwrap();
        for one_more in [Takes::modbus(register), topic()] {
            assert_eq!(add_one(&points, connector, "One more".into(), String::new(), one_more), Err(Refused::Full));
        }
        points.remove_read_points(&[relay.id]).unwrap();
        points.unmake(connector).unwrap();
        assert_eq!((points.list().len(), store.points().len()), (1, 1));
    }

    #[test]
    fn the_last_error_is_always_good_and_kept_and_a_point_of_a_connector_is_not_written_by_others() {
        let (store, points) = hub();
        let connector = Uuid::new_v4();
        points.name_connector(connector, "Meter");
        let id = points.make(connector, What::Error).unwrap();
        let mut rx = points.changes();
        points.not_current(id, true);
        // The same words again are another error.
        points.tell_value(id, Now::Text("no answer".into()));
        points.tell_value(id, Now::Text("no answer".into()));
        assert_eq!(heard(&mut rx).len(), 2);
        points.tell_value(id, Now::Text("x".repeat(300)));
        assert_eq!((points.get(id).unwrap().state, heard(&mut rx).len(), points.get(id).unwrap().text.len()), (State::Good, 1, TEXT_MOST));
        assert_eq!(points.change(id, |_| Some(Now::Text("mine".into()))), Err(Refused::OfConnector));
        assert_eq!(points.edit(id, "Mine".into(), String::new(), None), Err(Refused::OfConnector));
        assert_eq!(points.remove(id), Err(Refused::OfConnector));
        // Its shown name is not taken by an internal point.
        assert_eq!(points.add("meter / last error".into(), String::new(), 0.0), Err(Refused::Name));
        points.persist();
        let again = Points::new(store.clone());
        assert_eq!((again.get(id).unwrap().state, again.values()[&id].clone()), (State::Good, Now::Text("x".repeat(TEXT_MOST))));
        points.unmake(connector).unwrap();
        assert!(points.get(id).is_none() && store.points().is_empty());
    }

    #[test]
    fn what_a_point_reads_is_stored_as_a_field_named_by_its_kind() {
        let stored = |more: &str| format!(r#"{{"id":"{}","name":"A","unit":"","kind":"number","value":2.5,"modified":"2026-12-29T10:00:00Z","changed":"2026-12-29T10:00:00Z","source":{{"connector":"{}","what":"value"}},"read":true{more}}}"#, Uuid::new_v4(), Uuid::new_v4());
        let read = |more: &str| serde_json::from_str::<Point>(&stored(more)).unwrap();
        let power = read(r#","modbus":{"unit":3,"address":7,"writable":true}"#);
        assert_eq!((power.register().map(|r| (r.unit, r.address)), power.topic(), power.value), (Some((3, 7)), None, 2.5));
        let heard = read(r#","mqtt":{"topic":"site/a","to":"site/a/set"}"#);
        assert_eq!((heard.register(), heard.topic().map(|t| t.to.as_str())), (None, Some("site/a/set")));
        let held = read(r#","opcua":{"node":"ns=2;s=Counter","writable":true}"#);
        assert_eq!(held.node().map(|n| (n.node.as_str(), n.factor, n.writable)), Some(("ns=2;s=Counter", 1.0, true)));
        assert_eq!(read("").reads, None);
        for (p, field, other) in [(&power, "modbus", "mqtt"), (&heard, "mqtt", "modbus"), (&held, "opcua", "mqtt")] {
            let out = serde_json::to_value(p).unwrap();
            assert!(out[field].is_object() && out.get(other).is_none() && out.get("reads").is_none(), "{out}");
            assert_eq!(serde_json::from_value::<Point>(out).unwrap(), *p);
        }
        // A value from what this version does not know is not taken up; it stays in the database.
        let (store, _) = hub();
        store.try_save_points(&[power.clone(), read(r#","later":{"node":"a"}"#)]).unwrap();
        assert_eq!(Points::new(store).list().iter().map(|p| p.id).collect::<Vec<_>>(), [power.id]);
    }
}
