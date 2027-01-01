//! XRules: a rule of OpenXClient's own as a graph of nodes and wires (events and conditions in,
//! actions out). Here only data and logic: the model, its check, and what one rule remembers
//! between events. Nothing is read, written or waited for, and there is no clock: whoever calls
//! hands in the moment, so every behaviour is tested without sleeping.
//!
//! A wire carries an event (a moment) or a state (a value that stands). "Schedule" and "Compare"
//! put out a state, and only the inputs 1 to 4 of "Only if" take one. Data points are numbers,
//! switches and texts the service keeps: none is held or changed here, the caller hands in their values.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{de::Error as _, Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::certificates::Shown;
use crate::points::{Happened, Now, PointKind, Shape, Topics, Type, Use, TEXT_MOST, VALUE_MOST};
use crate::xhealth;
use crate::xhttp::{self, Picked};
use crate::xmail;
use crate::xmeta;
use crate::xmodbus;
use crate::xmqtt;
use crate::xsnmp;
use crate::wall::{tidy_for, Show, When, Who};

pub const NAME_AT_MOST: usize = 100;
pub const NODES_AT_MOST: usize = 40;
pub const WIRES_AT_MOST: usize = 80;
/// Events a rule may hold in its "Wait" and "Quiet for" nodes at once.
pub const WAITING_AT_MOST: usize = 100;
/// At most this many runs of one rule reach an action within `STORM_MS`.
pub const ACTS_AT_MOST: usize = 60;
const STORM_MS: i64 = 60_000;
const PLACE_AT_MOST: i32 = 100_000;
const LABEL_AT_MOST: usize = 60;
/// Inputs of a "Data point" action, above what any type has fields.
const INPUTS_AT_MOST: usize = 8;
/// Inputs of "All within", "Any of" and "In order".
const JOINED_AT_MOST: u32 = 8;
/// Conditions of "Only if", in the inputs 1 to this.
const CONDITIONS_AT_MOST: u32 = 4;
/// Speakers one "Play a sound" node plays on.
const SPEAKERS_AT_MOST: usize = 16;
/// The most days "A certificate ends" looks ahead.
const CERTIFICATE_DAYS_MOST: u32 = 365;
/// The names of the values "A certificate ends" hands on.
const CERTIFICATES: &str = "certificates";
const CERTIFICATE_DAYS: &str = "certificateDays";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub modified: DateTime<Utc>,
    #[serde(default)]
    pub nodes: Vec<Node>,
    #[serde(default)]
    pub wires: Vec<Wire>,
}

/// `x` and `y` are only the place on the page's canvas, and the order actions are carried out in.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Node {
    pub id: String,
    pub x: i32,
    pub y: i32,
    /// The name the page gives the node, of the thing chosen in it; empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(flatten)]
    pub kind: Kind,
}

/// From a node's output into the input `slot` of another.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    pub from: String,
    pub to: String,
    pub slot: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Kind {
    Event(When),
    Schedule {
        from: String,
        to: String,
        /// 1 (Monday) to 7; empty: every day.
        #[serde(default)]
        days: Vec<u8>,
    },
    /// True while a certificate of the system ends within so many days, is over or could not be read.
    Certificates {
        #[serde(default = "within_usual")]
        within: u32,
    },
    All { within: u32 },
    // With braces: serde lets a variant without them take any field.
    Any {},
    Order { within: u32 },
    Once {
        #[serde(rename = "in")]
        in_s: u32,
    },
    Wait {
        #[serde(rename = "for")]
        for_s: u32,
    },
    /// The last of several events, once none came for so long (a debounce).
    Quiet {
        #[serde(rename = "for")]
        for_s: u32,
    },
    Only {},
    // What is chosen from a list in an action or "Compare" may be left empty (or out) in a draft.
    Wall {
        #[serde(default)]
        who: Who,
        #[serde(default)]
        show: Show,
        #[serde(rename = "for")]
        for_s: Option<u32>,
    },
    Bookmark {
        #[serde(default)]
        camera: String,
        #[serde(default)]
        header: String,
        #[serde(default = "before_usual")]
        before: u32,
        #[serde(default = "after_usual")]
        after: u32,
    },
    Trigger {
        #[serde(default)]
        event: String,
    },
    Output {
        #[serde(default)]
        output: String,
        on: bool,
    },
    /// The manual recording of a camera (xrecord.rs): begun, with `for` ended after so many seconds, or ended.
    Record {
        #[serde(default)]
        camera: String,
        on: bool,
        #[serde(rename = "for", default, skip_serializing_if = "Option::is_none")]
        for_s: Option<u32>,
    },
    Point {
        #[serde(default)]
        point: String,
        op: Op,
        /// With "set": the name of the picked value it is set to, in place of `value` or `text`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// Of a number; left out: what `tidy_and_check` fills in, 1 to count and 0 to set.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
        /// With "set": what a text is set to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// With "set" of a point that holds an object: one input for each of its fields, in their order.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<FieldInput>,
    },
    Compare {
        #[serde(default)]
        point: String,
        /// The name of a picked value, compared in place of a data point, by the run that has it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pick: Option<String>,
        is: Relation,
        /// Of a number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<f64>,
        /// Of "exactly".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// Starts by the local clock: every so many minutes or seconds, or at a time of day.
    Time {
        /// Fires at the minutes of the day that are a multiple of this.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        every: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        /// With `at`: 1 (Monday) to 7; empty: every day.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        days: Vec<u8>,
        /// Instead of `every` and `at`: fires once this many seconds passed since it last did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seconds: Option<u32>,
    },
    /// Sends an HTTP request (xhttp.rs).
    Http(Box<xhttp::Request>),
    /// Starts when an HTTP request arrives at its own address.
    Hook(xhttp::Hook),
    /// Starts when an MQTT broker sends a message of a topic (xmqtt.rs).
    Mqtt(Box<xmqtt::Waiting>),
    /// Starts when a trap of an SNMP device arrives (xsnmp.rs).
    #[serde(rename = "snmpTrap")]
    SnmpTrap(Box<xsnmp::Waiting>),
    /// Sends a message to an MQTT broker.
    #[serde(rename = "mqttSend")]
    MqttSend(Box<xmqtt::Sending>),
    /// Sends an email, with pictures of cameras (xmail.rs).
    Email(Box<xmail::Sending>),
    /// Plays a stored sound on speakers of Milestone (xsounds.rs).
    PlaySound {
        /// The id of the sound.
        #[serde(default)]
        sound: String,
        #[serde(default)]
        speakers: Vec<String>,
    },
    /// Starts when a metadata device sends what is chosen (xmeta.rs).
    Metadata(Box<xmeta::Watch>),
    /// Starts when a recording server, camera or storage gets a problem or is fine again (xhealth.rs).
    Health(Box<xhealth::Watch>),
    /// Starts when somebody presses it on the page of the rule.
    Button {},
    /// Starts when a data point changes.
    Changed {
        #[serde(default)]
        point: String,
        #[serde(default)]
        on: Edge,
        /// The name of the picked value it gives.
        #[serde(default = "value_name")]
        name: String,
    },
}

/// Where a field of an object comes from: exactly one of the three.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct FieldInput {
    /// The name of a picked value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// A data point that is a number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

impl FieldInput {
    fn tidy(&mut self, node: &str) -> Result<(), String> {
        if let Some(from) = &mut self.from {
            picked_name(from, node)?;
        }
        if let Some(point) = &mut self.point {
            chosen(point, "data point", node)?;
        }
        if let Some(value) = self.value {
            number(value, node)?;
        }
        let given = [self.from.as_deref().is_some_and(|f| !f.is_empty()), self.point.as_deref().is_some_and(|p| !p.is_empty()), self.value.is_some()];
        // None of them yet: a rule that is not finished (`lacks`).
        if given.into_iter().filter(|g| *g).count() > 1 {
            return Err(format!("Each input of \"{node}\" is a picked value, a data point or a number."));
        }
        Ok(())
    }
}

/// Which change of its data point a "Data point changes" node waits for.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    /// Any change of the value.
    #[default]
    Value,
    /// A switch that goes on.
    On,
    Off,
    /// The value is not current any more.
    Lost,
    Back,
}

impl Edge {
    /// Whether it waits for what happened to its point, whose value is `now`.
    pub fn takes(self, what: Happened, now: &Now) -> bool {
        match self {
            Edge::Value => what == Happened::Value,
            Edge::On => what == Happened::Value && *now == Now::Switch(true),
            Edge::Off => what == Happened::Value && *now == Now::Switch(false),
            Edge::Lost => what == Happened::Lost,
            Edge::Back => what == Happened::Back,
        }
    }
}

fn value_name() -> String {
    "value".to_string()
}

/// The data point a node writes, compares or waits for.
pub(crate) fn point_of(node: &Node) -> Option<Uuid> {
    match &node.kind {
        Kind::Point { point, .. } | Kind::Compare { point, .. } | Kind::Changed { point, .. } => Uuid::parse_str(point).ok(),
        _ => None,
    }
}

/// The data points a node names: its own and those its inputs take their numbers from.
pub(crate) fn points_of(node: &Node) -> impl Iterator<Item = Uuid> + '_ {
    let inputs = match &node.kind {
        Kind::Point { fields, .. } => fields.as_slice(),
        _ => &[],
    };
    point_of(node).into_iter().chain(inputs.iter().filter_map(|i| Uuid::parse_str(i.point.as_deref()?).ok()))
}

/// What a "Data point" action does: up, down and set a number; on, off and over (toggle) a
/// switch; set a text.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Op {
    Up,
    Down,
    Set,
    On,
    Off,
    Toggle,
}

/// How "Compare" holds a data point: a number against its number, a switch on or off, a text
/// exactly as its text.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Relation {
    Above,
    Below,
    Equal,
    Atleast,
    Atmost,
    On,
    Off,
    Exactly,
    /// Of a picked value: it was not there.
    Missing,
}

/// The value of a data point after a "Data point" action, a number within the limits and never
/// "not a number"; none: the action is not one for a point of this kind.
pub fn applied(op: Op, value: f64, text: Option<&str>, old: &Now) -> Option<Now> {
    Some(match (op, text, old) {
        (Op::Up | Op::Down, _, Now::Number(old)) | (Op::Set, None, Now::Number(old)) => {
            let old = if old.is_nan() { 0.0 } else { *old };
            let new = match op {
                Op::Up => old + value,
                Op::Down => old - value,
                _ => value,
            };
            Now::Number(if new.is_nan() { old } else { new }.clamp(-VALUE_MOST, VALUE_MOST))
        }
        (Op::On, _, Now::Switch(_)) => Now::Switch(true),
        (Op::Off, _, Now::Switch(_)) => Now::Switch(false),
        (Op::Toggle, _, Now::Switch(on)) => Now::Switch(!on),
        (Op::Set, Some(text), Now::Text(_)) => Now::Text(text.to_string()),
        _ => return None,
    })
}

/// A picked value as a number: finite, written with a decimal point.
pub(crate) fn as_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// What a data point is set to from a picked value, by the kind it has; else what the value is not.
pub fn set_from(old: &Now, picked: &str) -> Result<Now, &'static str> {
    match old {
        Now::Number(_) => as_number(picked).map(|v| Now::Number(v.clamp(-VALUE_MOST, VALUE_MOST))).ok_or("is not a number"),
        Now::Switch(_) => match picked.trim().to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => Ok(Now::Switch(true)),
            "off" | "false" | "0" => Ok(Now::Switch(false)),
            _ => Err("is not on or off"),
        },
        Now::Text(_) => Ok(Now::Text(picked.to_string())),
        Now::Object(..) => Err("cannot be set from one value"),
    }
}

fn within_usual() -> u32 {
    30
}

fn before_usual() -> u32 {
    10
}

fn after_usual() -> u32 {
    30
}

/// Refuses a field not named here. The wall's types take any field (entries of earlier versions
/// are read with them), so what a node takes over from them is looked at by name.
fn only(object: Option<&Value>, known: &[&str]) -> Result<(), String> {
    match object.and_then(Value::as_object).and_then(|o| o.keys().find(|k| !known.contains(&k.as_str()))) {
        Some(k) => Err(format!("unknown field `{}`", k.chars().take(40).collect::<String>())),
        None => Ok(()),
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Node, D::Error> {
        let mut rest = Map::<String, Value>::deserialize(from)?;
        let mut take = |key: &'static str| rest.remove(key).ok_or_else(|| D::Error::missing_field(key));
        let id: String = serde_json::from_value(take("id")?).map_err(D::Error::custom)?;
        let x: i32 = serde_json::from_value(take("x")?).map_err(D::Error::custom)?;
        let y: i32 = serde_json::from_value(take("y")?).map_err(D::Error::custom)?;
        let label: String = match rest.remove("label") {
            Some(v) => serde_json::from_value(v).map_err(D::Error::custom)?,
            None => String::new(),
        };
        let rest = Value::Object(rest);
        match rest.get("kind").and_then(Value::as_str) {
            Some("event") => {
                only(Some(&rest), &["kind", "group", "event", "sources"]).map_err(D::Error::custom)?;
                for source in rest.get("sources").and_then(Value::as_array).into_iter().flatten() {
                    only(Some(source), &["type", "id"]).map_err(D::Error::custom)?;
                }
            }
            Some("wall") => {
                only(rest.get("who"), &["users", "groups"]).map_err(D::Error::custom)?;
                only(rest.get("show"), &["kind", "id", "cameras", "cell"]).map_err(D::Error::custom)?;
            }
            Some("health") => {
                for source in rest.get("sources").and_then(Value::as_array).into_iter().flatten() {
                    only(Some(source), &["type", "id"]).map_err(D::Error::custom)?;
                }
            }
            _ => {}
        }
        let kind = serde_json::from_value(rest).map_err(D::Error::custom)?;
        Ok(Node { id, x, y, label, kind })
    }
}

/// What a kind of node is called.
fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Event(_) => "Event",
        Kind::Schedule { .. } => "Schedule",
        Kind::Certificates { .. } => "A certificate ends",
        Kind::All { .. } => "All within",
        Kind::Any {} => "Any of",
        Kind::Order { .. } => "In order",
        Kind::Once { .. } => "Once in",
        Kind::Wait { .. } => "Wait",
        Kind::Quiet { .. } => "Quiet for",
        Kind::Only {} => "Only if",
        Kind::Wall { .. } => "XVideo-Wall",
        Kind::Bookmark { .. } => "Bookmark",
        Kind::Trigger { .. } => "Trigger event",
        Kind::Output { .. } => "Output",
        Kind::Record { .. } => "Record",
        Kind::Point { .. } => "Data point",
        Kind::Compare { .. } => "Compare",
        Kind::Time { .. } => "Time",
        Kind::Http(_) => "Send HTTP request",
        Kind::Hook(_) => "HTTP request arrives",
        Kind::Mqtt(_) => "MQTT message arrives",
        Kind::SnmpTrap(_) => "A trap arrives",
        Kind::MqttSend(_) => "Send MQTT message",
        Kind::Email(_) => "Send email",
        Kind::PlaySound { .. } => "Play a sound",
        Kind::Metadata(_) => "Metadata arrives",
        Kind::Health(_) => "System health",
        Kind::Button {} => "Button",
        Kind::Changed { .. } => "Data point changes",
    }
}

/// How a sentence of the check names a node: by its label, else by its kind.
pub(crate) fn title(node: &Node) -> &str {
    if node.label.is_empty() { kind_name(&node.kind) } else { &node.label }
}

/// How the log names a node: by its label, else by its kind with what tells it from others.
pub(crate) fn words(node: &Node) -> String {
    if !node.label.is_empty() {
        return node.label.clone();
    }
    let name = kind_name(&node.kind);
    match &node.kind {
        Kind::Schedule { from, to, .. } => format!("{name} {from} to {to}"),
        Kind::Certificates { within } => format!("{name} within {within} {}", if *within == 1 { "day" } else { "days" }),
        Kind::All { within } => format!("{name} {within} s"),
        Kind::Order { within } => format!("{name} within {within} s"),
        Kind::Once { in_s } => format!("{name} {in_s} s"),
        Kind::Wait { for_s } | Kind::Quiet { for_s } => format!("{name} {for_s} s"),
        Kind::Compare { pick, is, value, text, .. } => {
            let name = match pick {
                Some(pick) if !pick.is_empty() => format!("{name} {pick}"),
                _ => name.to_string(),
            };
            let is = match is {
                Relation::Above => "above",
                Relation::Below => "below",
                Relation::Equal => "equal to",
                Relation::Atleast => "at least",
                Relation::Atmost => "at most",
                Relation::On => "on",
                Relation::Off => "off",
                Relation::Exactly => "exactly",
                Relation::Missing => "missing",
            };
            match (value, text) {
                (Some(value), _) => format!("{name} {is} {value}"),
                (None, Some(text)) => format!("{name} {is} “{text}”"),
                (None, None) => format!("{name} {is}"),
            }
        }
        Kind::Time { seconds: Some(seconds), .. } => format!("Every {seconds} s"),
        Kind::Time { every: Some(60), .. } => "Every hour".to_string(),
        Kind::Time { every: Some(every), .. } => format!("Every {every} min"),
        Kind::Time { at: Some(at), days, .. } => {
            const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
            let named: Vec<&str> = (1u8..).zip(DAYS).filter(|(day, _)| days.contains(day)).map(|(_, n)| n).collect();
            if named.is_empty() { format!("Every day at {at}") } else { format!("{} at {at}", named.join(", ")) }
        }
        _ => name.to_string(),
    }
}

pub(crate) fn is_action(kind: &Kind) -> bool {
    matches!(kind, Kind::Wall { .. } | Kind::Bookmark { .. } | Kind::Trigger { .. } | Kind::Output { .. } | Kind::Record { .. } | Kind::Point { .. } | Kind::Http(_) | Kind::MqttSend(_) | Kind::Email(_) | Kind::PlaySound { .. })
}

fn is_state(kind: &Kind) -> bool {
    matches!(kind, Kind::Schedule { .. } | Kind::Compare { .. } | Kind::Certificates { .. })
}

/// How many inputs a kind has.
fn slots(kind: &Kind) -> u32 {
    match kind {
        Kind::Event(_) | Kind::Hook(_) | Kind::Mqtt(_) | Kind::SnmpTrap(_) | Kind::Metadata(_) | Kind::Health(_) | Kind::Button {} | Kind::Changed { .. } | Kind::Time { .. } | Kind::Schedule { .. } | Kind::Compare { .. } | Kind::Certificates { .. } => 0,
        Kind::All { .. } | Kind::Any {} | Kind::Order { .. } => JOINED_AT_MOST,
        Kind::Only {} => 1 + CONDITIONS_AT_MOST,
        _ => 1,
    }
}

/// The minute of the day of "HH:MM".
fn minute_of(text: &str) -> Option<u32> {
    let (h, m) = text.split_once(':')?;
    let two = |t: &str| (t.len() == 2 && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse::<u32>().ok()).flatten();
    let (h, m) = (two(h)?, two(m)?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Whether a schedule is true. One that passes midnight belongs to the day it begins on: "Friday,
/// 22:00 to 06:00" holds on Saturday at 02:00.
fn holds(from: &str, to: &str, days: &[u8], now: Moment) -> bool {
    let (Some(from), Some(to)) = (minute_of(from), minute_of(to)) else { return false };
    let on = |day: u8| days.is_empty() || days.contains(&day);
    let minute = u32::from(now.minute);
    if from == to {
        on(now.weekday)
    } else if from < to {
        (from..to).contains(&minute) && on(now.weekday)
    } else {
        let yesterday = if now.weekday <= 1 { 7 } else { now.weekday - 1 };
        (minute >= from && on(now.weekday)) || (minute < to && on(yesterday))
    }
}

/// A number against the number of a "Compare"; none: it is not compared with a number.
fn against(is: Relation, current: f64, value: Option<f64>) -> Option<bool> {
    let v = value?;
    match is {
        Relation::Above => Some(current > v),
        Relation::Below => Some(current < v),
        Relation::Equal => Some(current == v),
        Relation::Atleast => Some(current >= v),
        Relation::Atmost => Some(current <= v),
        Relation::On | Relation::Off | Relation::Exactly | Relation::Missing => None,
    }
}

const DAY_MS: i64 = 86_400_000;

/// Whether an address has a certificate that ends within the days, is over or could not be read. One without encryption
/// has none.
fn concerns(shown: &Shown, within: u32, at: i64) -> bool {
    match &shown.read {
        Some(Ok(info)) => info.not_after.timestamp_millis().saturating_sub(at) <= i64::from(within) * DAY_MS,
        Some(Err(_)) => true,
        None => false,
    }
}

/// What "A certificate ends" hands on: `certificates`, a line for each address it goes on for, the worst first, and
/// `certificateDays`, the least days of them (0 or less for one that is over, "unknown" when none could be read).
fn handed(read: &[Shown], within: u32, at: i64) -> [Picked; 2] {
    let days = |n: i64| format!("{n} {}", if n == 1 { "day" } else { "days" });
    // By the order of the dialog: what is over, what could not be read, what ends soon.
    let mut lines: Vec<(u8, i64, String)> = read
        .iter()
        .filter(|s| concerns(s, within, at))
        .map(|s| {
            let (rank, left, said) = match &s.read {
                Some(Ok(info)) => {
                    let ms = info.not_after.timestamp_millis().saturating_sub(at);
                    let left = ms / DAY_MS;
                    let n = left.saturating_abs();
                    let far = if n == 0 { "less than a day".to_string() } else { days(n) };
                    if ms < 0 { (0, left, format!("ended {far} ago")) } else { (2, left, format!("ends in {far}")) }
                }
                _ => (1, 0, "could not be read".to_string()),
            };
            // The names are Milestone's: one line, so that each address keeps its own.
            let names = crate::xhttp::picked(&s.names.join(", "));
            // The page's own certificate has no address.
            (rank, left, if s.address.is_empty() { format!("{names}: {said}") } else { format!("{names} ({}): {said}", s.address) })
        })
        .collect();
    lines.sort_by_key(|(rank, left, _)| (*rank, *left));
    let least = lines.iter().filter(|(rank, ..)| *rank != 1).map(|(_, left, _)| *left).min();
    let list = lines.into_iter().map(|(.., line)| line).collect::<Vec<_>>().join("\n");
    [(CERTIFICATES.to_string(), Some(list)), (CERTIFICATE_DAYS.to_string(), Some(least.map_or_else(|| "unknown".to_string(), |d| d.to_string())))]
}

/// Whether the state a node puts out is true; none: its data point is not known, or the certificates were not read.
fn state(kind: &Kind, now: Moment) -> Option<bool> {
    match kind {
        Kind::Schedule { from, to, days } => Some(holds(from, to, days, now)),
        // None: nothing was read yet.
        Kind::Certificates { within } => now.certificates.map(|read| read.iter().any(|s| concerns(s, *within, now.at))),
        Kind::Compare { pick: Some(pick), is, value, text, .. } => {
            let picked = now.picks.iter().find(|(name, _)| name == pick).and_then(|(_, v)| v.as_deref());
            Some(match is {
                Relation::Missing => picked.is_none(),
                Relation::Exactly => picked.is_some() && picked == text.as_deref(),
                is => picked.and_then(as_number).and_then(|current| against(*is, current, *value)) == Some(true),
            })
        }
        Kind::Compare { point, is, value, text, .. } => match (is, now.points.get(&Uuid::parse_str(point).ok()?)?) {
            (Relation::On, Now::Switch(on)) => Some(*on),
            (Relation::Off, Now::Switch(on)) => Some(!on),
            (Relation::Exactly, Now::Text(current)) => Some(Some(current) == text.as_ref()),
            (is, Now::Number(current)) => against(*is, *current, *value),
            // Of another kind than the point: not known.
            _ => None,
        },
        _ => Some(false),
    }
}

/// Whether a "Time" node of minutes or of a time of day fires in the minute of `now`.
fn strikes(every: Option<u32>, at: Option<&str>, days: &[u8], now: Moment) -> bool {
    match (every, at) {
        (Some(every), None) => u32::from(now.minute).checked_rem(every) == Some(0),
        (None, Some(at)) => minute_of(at) == Some(u32::from(now.minute)) && (days.is_empty() || days.contains(&now.weekday)),
        _ => false,
    }
}

fn tidy_days(days: &mut Vec<u8>, node: &str) -> Result<(), String> {
    if days.iter().any(|d| !(1..=7).contains(d)) {
        return Err(format!("A day of \"{node}\" is not valid."));
    }
    days.sort();
    days.dedup();
    Ok(())
}

fn number(value: f64, node: &str) -> Result<(), String> {
    if value.is_finite() && value.abs() <= VALUE_MOST {
        return Ok(());
    }
    Err(format!("The number of \"{node}\" is {}.", crate::points::VALUE_BOUNDS))
}

fn seconds(value: u32, least: u32, most: u32, node: &str) -> Result<(), String> {
    if (least..=most).contains(&value) {
        return Ok(());
    }
    Err(format!("The seconds of \"{node}\" are from {least} to {most}."))
}

/// A text a data point is set to or compared with: one line.
fn one_line(text: &mut String, node: &str) -> Result<(), String> {
    *text = text.trim().to_string();
    if text.chars().count() > TEXT_MOST || text.chars().any(char::is_control) {
        return Err(format!("The text of \"{node}\" is at most {TEXT_MOST} characters, on one line."));
    }
    Ok(())
}

/// An id in its one spelling, small letters with hyphens, so two of them are compared as text.
fn canonical(id: &mut String) {
    if let Ok(read) = Uuid::parse_str(id) {
        *id = read.to_string();
    }
}

/// An id chosen from a list: empty (a draft) or one.
pub(crate) fn chosen(id: &mut String, what: &str, node: &str) -> Result<(), String> {
    *id = id.trim().to_lowercase();
    if id.is_empty() {
        return Ok(());
    }
    if Uuid::parse_str(id).is_err() {
        return Err(format!("The {what} of \"{node}\" is not valid."));
    }
    canonical(id);
    Ok(())
}

/// The name of a picked value as a node has it: empty (a draft) or one.
fn picked_name(pick: &mut String, node: &str) -> Result<(), String> {
    *pick = pick.trim().to_string();
    if pick.is_empty() || xhttp::pick_name_ok(pick) {
        return Ok(());
    }
    Err(format!("The picked value of \"{node}\" is not valid."))
}

/// Whether a "Data point" action on a point that holds an object is one: "set", one input for each field and nothing
/// else (`alone`), a data point among them a number.
fn fits_object(node: &Node, of: &Type, points: &HashMap<Uuid, Shape>, (op, alone, fields): (Op, bool, &[FieldInput])) -> Result<(), String> {
    if op != Op::Set || !alone || fields.len() != of.fields.len() {
        return Err(format!("The data point of \"{}\" is a {}: it is set from one input for each of its fields.", title(node), of.name.to_lowercase()));
    }
    let other = fields.iter().filter_map(|i| points.get(&Uuid::parse_str(i.point.as_deref()?).ok()?)).find(|s| s.kind != PointKind::Number);
    match other {
        Some(shape) => Err(format!("An input of \"{}\" takes a number data point, and “{}” is none.", title(node), shape.name)),
        None => Ok(()),
    }
}

/// The first thing still to be chosen or written in a node; `completeness` asks for it.
fn lacks(kind: &Kind) -> Option<&'static str> {
    match kind {
        Kind::Http(request) => return request.lacks(),
        Kind::Hook(hook) => return hook.lacks(),
        Kind::Mqtt(waiting) => return waiting.lacks(),
        Kind::SnmpTrap(waiting) => return waiting.lacks(),
        Kind::MqttSend(sending) => return sending.lacks(),
        Kind::Email(sending) => return sending.lacks(),
        Kind::Metadata(watch) => return watch.lacks(),
        _ => {}
    }
    let (empty, what) = match kind {
        Kind::Wall { who, .. } if who.users.is_empty() && who.groups.is_empty() => (true, "someone who sees it"),
        Kind::Wall { show, .. } => match show.kind.as_str() {
            "xview" => (show.id.is_empty(), "a view"),
            "cameras" => (show.cameras.is_empty(), "a camera"),
            kind => (kind.is_empty(), "something to show"),
        },
        Kind::Bookmark { camera, .. } if camera.is_empty() => (true, "a camera"),
        Kind::Bookmark { header, .. } => (header.is_empty(), "a headline"),
        Kind::Trigger { event } => (event.is_empty(), "a user-defined event"),
        Kind::Output { output, .. } => (output.is_empty(), "an output"),
        Kind::Record { camera, .. } => (camera.is_empty(), "a camera"),
        Kind::Compare { pick: Some(pick), .. } => (pick.is_empty(), "a picked value"),
        Kind::Point { point, from: Some(from), .. } if !point.is_empty() => (from.is_empty(), "a picked value"),
        Kind::Point { point, fields, .. } if !point.is_empty() && !fields.is_empty() => (fields.iter().any(|i| i.from.as_deref().is_none_or(str::is_empty) && i.point.as_deref().is_none_or(str::is_empty) && i.value.is_none()), "an input for each field"),
        Kind::Point { point, .. } | Kind::Compare { point, .. } => (point.is_empty(), "a data point"),
        Kind::Changed { point, .. } if point.is_empty() => (true, "a data point"),
        Kind::Changed { name, .. } => (name.is_empty(), "a name for its value"),
        Kind::PlaySound { sound, .. } if sound.is_empty() => (true, "a sound"),
        Kind::PlaySound { speakers, .. } => (speakers.is_empty(), "a speaker"),
        _ => (false, ""),
    };
    empty.then_some(what)
}

/// The parameters of one node, trimmed and in range. What is not chosen yet passes.
fn tidy_node(kind: &mut Kind, name: &str) -> Result<(), String> {
    match kind {
        Kind::Event(when) => {
            when.tidy_and_check("event", true)?;
            canonical(&mut when.event);
            when.sources.iter_mut().filter_map(|s| s.id.as_mut()).for_each(canonical);
            Ok(())
        }
        Kind::Schedule { from, to, days } => {
            *from = from.trim().to_string();
            *to = to.trim().to_string();
            if minute_of(from).is_none() || minute_of(to).is_none() {
                return Err(format!("The times of \"{name}\" are written as hours and minutes, like 06:30."));
            }
            tidy_days(days, name)
        }
        Kind::Certificates { within } => {
            if !(1..=CERTIFICATE_DAYS_MOST).contains(within) {
                return Err(format!("The days of \"{name}\" are from 1 to {CERTIFICATE_DAYS_MOST}."));
            }
            Ok(())
        }
        Kind::Time { every, at, days, seconds } => match (every, at, seconds) {
            (None, None, Some(seconds)) => {
                if !(3..=59).contains(seconds) {
                    return Err(format!("\"{name}\" runs every 3 to 59 seconds."));
                }
                if !days.is_empty() {
                    return Err(format!("The days of \"{name}\" go with a time of day, not with seconds."));
                }
                Ok(())
            }
            (Some(every), None, None) => {
                if !(1..=1440).contains(every) {
                    return Err(format!("\"{name}\" runs every 1 to 1440 minutes."));
                }
                if !days.is_empty() {
                    return Err(format!("The days of \"{name}\" go with a time of day, not with minutes."));
                }
                Ok(())
            }
            (None, Some(at), None) => {
                *at = at.trim().to_string();
                if minute_of(at).is_none() {
                    return Err(format!("The time of \"{name}\" is written as hours and minutes, like 06:30."));
                }
                tidy_days(days, name)
            }
            _ => Err(format!("\"{name}\" runs either every so many seconds or minutes, or at a time of day.")),
        },
        Kind::All { within } | Kind::Order { within } => seconds(*within, 1, 3600, name),
        Kind::Once { in_s } => seconds(*in_s, 1, 86_400, name),
        Kind::Wait { for_s } => seconds(*for_s, 1, 3600, name),
        Kind::Quiet { for_s } => seconds(*for_s, 1, 86_400, name),
        Kind::Any {} | Kind::Only {} | Kind::Button {} => Ok(()),
        Kind::Changed { point, name: value, .. } => {
            chosen(point, "data point", name)?;
            xmodbus::tidy_name(value, "name of the value", name)
        }
        Kind::Wall { who, show, for_s } => {
            who.tidy_and_check("action", true)?;
            show.tidy_and_check("action", true)?;
            canonical(&mut show.id);
            show.cameras.iter_mut().for_each(canonical);
            tidy_for(show, for_s)
        }
        Kind::Bookmark { camera, header, before, after } => {
            chosen(camera, "camera", name)?;
            *header = header.trim().to_string();
            if header.chars().count() > 100 || header.chars().any(char::is_control) {
                return Err(format!("The headline of \"{name}\" is at most 100 characters, on one line."));
            }
            seconds(*before, 0, 3600, name)?;
            seconds(*after, 0, 3600, name)
        }
        Kind::Trigger { event } => chosen(event, "user-defined event", name),
        Kind::PlaySound { sound, speakers } => {
            chosen(sound, "sound", name)?;
            if speakers.len() > SPEAKERS_AT_MOST {
                return Err(format!("\"{name}\" plays on at most {SPEAKERS_AT_MOST} speakers."));
            }
            for speaker in speakers.iter_mut() {
                chosen(speaker, "speaker", name)?;
                if speaker.is_empty() {
                    return Err(format!("The speaker of \"{name}\" is not valid."));
                }
            }
            let mut seen = HashSet::new();
            if !speakers.iter().all(|speaker| seen.insert(speaker.as_str())) {
                return Err(format!("A speaker of \"{name}\" is chosen twice."));
            }
            Ok(())
        }
        Kind::Output { output, .. } => chosen(output, "output", name),
        Kind::Record { camera, on, for_s } => {
            chosen(camera, "camera", name)?;
            if !*on {
                *for_s = None;
            }
            for_s.map_or(Ok(()), |s| seconds(s, 1, 86_400, name))
        }
        // Only what the action or the relation goes by is kept.
        Kind::Point { point, op, value, text, from, fields } => {
            chosen(point, "data point", name)?;
            if !fields.is_empty() {
                if *op != Op::Set || from.is_some() || value.is_some() || text.is_some() || fields.len() > INPUTS_AT_MOST {
                    return Err(format!("\"{name}\" sets a data point from one input for each of its fields, and nothing else."));
                }
                return fields.iter_mut().try_for_each(|input| input.tidy(name));
            }
            if *op != Op::Set {
                *from = None;
            }
            if let Some(from) = from {
                (*value, *text) = (None, None);
                return picked_name(from, name);
            }
            match (*op, text.as_mut()) {
                (Op::On | Op::Off | Op::Toggle, _) => {
                    (*value, *text) = (None, None);
                    Ok(())
                }
                (Op::Set, Some(text)) => {
                    *value = None;
                    one_line(text, name)
                }
                _ => {
                    *text = None;
                    let n = *value.get_or_insert(if *op == Op::Set { 0.0 } else { 1.0 });
                    number(n, name)?;
                    if *op != Op::Set && n <= 0.0 {
                        return Err(format!("The number of \"{name}\" is more than 0."));
                    }
                    Ok(())
                }
            }
        }
        Kind::Compare { point, pick, is, value, text } => {
            match pick {
                Some(pick) => {
                    point.clear();
                    picked_name(pick, name)?;
                    if matches!(is, Relation::On | Relation::Off) {
                        return Err(format!("\"{name}\" compares a picked value with a number or a text, or says that it is missing."));
                    }
                }
                None => {
                    chosen(point, "data point", name)?;
                    if *is == Relation::Missing {
                        return Err(format!("\"is missing\" of \"{name}\" goes with a picked value."));
                    }
                }
            }
            match is {
                Relation::On | Relation::Off | Relation::Missing => {
                    (*value, *text) = (None, None);
                    Ok(())
                }
                Relation::Exactly => {
                    *value = None;
                    one_line(text.get_or_insert_default(), name)
                }
                _ => {
                    *text = None;
                    number(value.ok_or_else(|| format!("\"{name}\" needs a number."))?, name)
                }
            }
        }
        Kind::Http(request) => request.tidy_and_check(name),
        Kind::Hook(hook) => hook.tidy_and_check(name),
        Kind::Mqtt(waiting) => waiting.tidy_and_check(name),
        Kind::SnmpTrap(waiting) => waiting.tidy_and_check(name),
        Kind::MqttSend(sending) => sending.tidy_and_check(name),
        Kind::Email(sending) => sending.tidy_and_check(name),
        Kind::Metadata(watch) => watch.tidy_and_check(name),
        Kind::Health(watch) => watch.tidy_and_check(name),
    }
}

impl Rule {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The names of the values its "HTTP request arrives", "MQTT message arrives" and "Metadata arrives" nodes pick and its
    /// "Data point changes", "System health" and "A certificate ends" nodes give, each once.
    pub fn pick_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = vec![];
        for node in &self.nodes {
            let given: Vec<&str> = match &node.kind {
                Kind::Hook(hook) => hook.picks.iter().map(|pick| pick.name.as_str()).collect(),
                Kind::Mqtt(waiting) => waiting.picks.iter().map(|pick| pick.name.as_str()).collect(),
                Kind::SnmpTrap(waiting) => waiting.picks.iter().map(|pick| pick.name.as_str()).collect(),
                Kind::Metadata(watch) => watch.picks.iter().map(|pick| pick.name.as_str()).collect(),
                Kind::Changed { name, .. } => vec![name.as_str()],
                Kind::Health(_) => xhealth::PICKS.to_vec(),
                Kind::Certificates { .. } => vec![CERTIFICATES, CERTIFICATE_DAYS],
                _ => continue,
            };
            for name in given {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        names
    }

    /// The connected inputs of a node, in the order of their slots.
    fn inputs(&self, id: &str) -> Vec<u32> {
        let mut slots: Vec<u32> = self.wires.iter().filter(|w| w.to == id).map(|w| w.slot).collect();
        slots.sort();
        slots.dedup();
        slots
    }

    /// Before a rule as a page sent it is checked and saved: what only the stored rule `old` knows
    /// is taken from it, by node. That is the sealed secrets (a new value stays, one to keep is
    /// taken over) and the address of an "HTTP request arrives" node, which a page cannot choose.
    pub fn keep_secrets(&mut self, old: Option<&Rule>) -> Result<(), String> {
        for node in &mut self.nodes {
            let name = title(node).to_string();
            let before = old.and_then(|o| o.node(&node.id)).map(|n| &n.kind);
            match &mut node.kind {
                Kind::Http(request) => request.keep(match before {
                    Some(Kind::Http(b)) => Some(b),
                    _ => None,
                }, &name)?,
                Kind::Hook(hook) => hook.keep(match before {
                    Some(Kind::Hook(b)) => Some(b),
                    _ => None,
                }),
                _ => {}
            }
        }
        Ok(())
    }

    /// New secrets are sealed and every "HTTP request arrives" node without an address gets one.
    pub fn seal_secrets(&mut self) -> Result<(), String> {
        for node in &mut self.nodes {
            match &mut node.kind {
                Kind::Http(request) => request.secret.seal()?,
                Kind::Hook(hook) => {
                    hook.secret.seal()?;
                    if hook.key.is_empty() {
                        hook.key = xhttp::new_key()?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The rule as a page is told of it: of a secret only that there is one.
    pub fn shown(mut self) -> Rule {
        for node in &mut self.nodes {
            match &mut node.kind {
                Kind::Http(request) => request.secret.hide(),
                Kind::Hook(hook) => hook.secret.hide(),
                _ => {}
            }
        }
        self
    }

    /// What is wrong with a rule as the page sent it, as a sentence; ids are made small.
    pub fn tidy_and_check(&mut self) -> Result<(), String> {
        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            return Err("A name is needed.".into());
        }
        if self.name.chars().count() > NAME_AT_MOST || self.name.chars().any(char::is_control) {
            return Err(format!("The name is at most {NAME_AT_MOST} characters, on one line."));
        }
        if self.nodes.len() > NODES_AT_MOST {
            return Err(format!("A rule has at most {NODES_AT_MOST} nodes."));
        }
        if self.wires.len() > WIRES_AT_MOST {
            return Err(format!("A rule has at most {WIRES_AT_MOST} wires."));
        }
        let mut ids = HashSet::new();
        for node in &mut self.nodes {
            node.label = node.label.trim().to_string();
            if node.label.chars().count() > LABEL_AT_MOST || node.label.chars().any(char::is_control) {
                return Err(format!("The label of \"{}\" is at most {LABEL_AT_MOST} characters, on one line.", kind_name(&node.kind)));
            }
            let name = title(node).to_string();
            if node.id.is_empty() || node.id.len() > 16 || !node.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                return Err(format!("The id of \"{name}\" is not valid."));
            }
            if !ids.insert(node.id.clone()) {
                return Err("Two nodes have the same id.".into());
            }
            let place = -PLACE_AT_MOST..=PLACE_AT_MOST;
            if !place.contains(&node.x) || !place.contains(&node.y) {
                return Err(format!("\"{name}\" lies too far out."));
            }
            tidy_node(&mut node.kind, &name)?;
        }
        self.check_wires()?;
        self.check_circle()?;
        self.check_own_trigger()?;
        if self.enabled {
            self.completeness()?;
        }
        Ok(())
    }

    fn check_wires(&self) -> Result<(), String> {
        let mut taken = HashSet::new();
        for wire in &self.wires {
            let (Some(from), Some(to)) = (self.node(&wire.from), self.node(&wire.to)) else {
                return Err("A wire joins a node that is gone.".into());
            };
            if wire.from == wire.to {
                return Err(format!("\"{}\" cannot be wired into itself.", title(from)));
            }
            if is_action(&from.kind) {
                return Err(format!("\"{}\" puts out nothing to wire from.", title(from)));
            }
            let name = title(to);
            if wire.slot >= slots(&to.kind) {
                return Err(format!("\"{name}\" has no such input."));
            }
            let takes_state = matches!(to.kind, Kind::Only {}) && wire.slot > 0;
            match (is_state(&from.kind), takes_state) {
                (true, false) => return Err(format!("\"{name}\" takes an event there, not a condition.")),
                (false, true) => return Err(format!("\"{name}\" takes a condition there, not an event.")),
                _ => {}
            }
            if !taken.insert((wire.to.as_str(), wire.slot)) {
                return Err(format!("\"{name}\" has two wires into one input."));
            }
        }
        Ok(())
    }

    /// Takes away, again and again, the nodes nothing left leads into: what stays lies on a circle.
    fn check_circle(&self) -> Result<(), String> {
        let mut left: HashSet<&str> = self.nodes.iter().map(|n| n.id.as_str()).collect();
        loop {
            let led: HashSet<&str> = self.wires.iter().filter(|w| left.contains(w.from.as_str())).map(|w| w.to.as_str()).collect();
            let before = left.len();
            left.retain(|id| led.contains(id));
            if left.is_empty() {
                return Ok(());
            }
            if left.len() == before {
                return Err("The wires go round in a circle.".into());
            }
        }
    }

    /// The user-defined events its "Trigger event" actions raise; one not chosen yet is none.
    fn raises(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|n| match &n.kind {
            Kind::Trigger { event } if !event.is_empty() => Some(event.as_str()),
            _ => None,
        })
    }

    /// Whether an "Event" node of it waits for the user-defined event. One that is raised comes on
    /// the events socket with its own id as the event type and `userDefinedEvents/<id>` as the
    /// source (measured on 2026 R2, 6.18), so either of the two names it.
    fn waits_for(&self, event: &str) -> bool {
        self.nodes.iter().any(|n| match &n.kind {
            Kind::Event(when) => when.event == event || when.sources.iter().any(|s| s.kind == "userDefinedEvents" && s.id.as_deref() == Some(event)),
            _ => false,
        })
    }

    /// The connector and topic of its "Send MQTT message" actions whose topic is what is written
    /// (one with places is another every time, which the limit of a minute holds), and of its "Data
    /// point" actions on a point that is sent.
    fn sends<'a>(&'a self, topics: &'a Topics) -> impl Iterator<Item = (&'a Node, &'a str, &'a str)> {
        self.nodes.iter().filter_map(|n| match &n.kind {
            Kind::MqttSend(s) if s.lacks().is_none() && !s.topic.contains('{') => Some((n, s.connector.as_str(), s.topic.as_str())),
            Kind::Point { point, .. } => topics.sent.iter().find(|(.., p)| p == point).map(|(connector, topic, _)| (n, connector.as_str(), topic.as_str())),
            _ => None,
        })
    }

    /// Whether an "MQTT message arrives" node of it waits for a message of this topic at the connector.
    fn hears(&self, connector: &str, topic: &str) -> bool {
        self.nodes.iter().any(|n| match &n.kind {
            Kind::Mqtt(w) => w.lacks().is_none() && w.connector == connector && xmqtt::matches(&w.topic, topic),
            _ => false,
        })
    }

    /// Whether a "Data point changes" node of it waits for a point that hears the topic at the connector.
    fn waits_on(&self, topics: &Topics, connector: &str, topic: &str) -> bool {
        topics.heard.iter().any(|(c, t, point)| c == connector && t == topic && self.watches(point))
    }

    /// No action of it sends what a data point hears that it waits for, or changes a data point whose message it waits for.
    pub fn check_heard(&self, topics: &Topics) -> Result<(), String> {
        if let Some((node, _, _)) = self.sends(topics).find(|(_, connector, topic)| self.waits_on(topics, connector, topic)) {
            return Err(format!("\"{}\" changes a data point this rule waits for, so it would never end.", title(node)));
        }
        self.check_own_message(topics)
    }

    /// No action of it sends a message that starts it.
    fn check_own_message(&self, topics: &Topics) -> Result<(), String> {
        match self.sends(topics).find(|(_, connector, topic)| self.hears(connector, topic)) {
            Some((node, _, _)) => Err(format!("\"{}\" sends a message this rule waits for, so it would never end.", title(node))),
            None => Ok(()),
        }
    }

    /// The data points its "Data point" actions write, each with the action.
    fn writes(&self) -> impl Iterator<Item = (&Node, &str)> {
        self.nodes.iter().filter_map(|n| match &n.kind {
            Kind::Point { point, .. } if !point.is_empty() => Some((n, point.as_str())),
            _ => None,
        })
    }

    /// Whether a "Data point changes" node of it waits for a value written into the point.
    fn watches(&self, point: &str) -> bool {
        self.nodes.iter().any(|n| matches!(&n.kind, Kind::Changed { point: waited, on: Edge::Value | Edge::On | Edge::Off, .. } if waited == point))
    }

    /// Whether an action of it starts `other`.
    fn leads_to(&self, other: &Rule, topics: &Topics) -> bool {
        self.raises().any(|e| other.waits_for(e)) || self.sends(topics).any(|(_, connector, topic)| other.hears(connector, topic) || other.waits_on(topics, connector, topic)) || self.writes().any(|(_, point)| other.watches(point))
    }

    /// Whether what this rule raises comes back to it over the rules of `others` that are on: then
    /// the first of them on that way. Each rule is walked from once. What an "Output" action sets
    /// off at Milestone is not followed.
    pub fn loop_through<'a>(&self, others: &[&'a Rule], topics: &Topics) -> Option<&'a Rule> {
        let next = |from: &Rule, seen: &mut HashSet<Uuid>| -> Vec<&'a Rule> {
            others.iter().copied().filter(|o| o.enabled && o.id != self.id && from.leads_to(o, topics) && seen.insert(o.id)).collect()
        };
        let mut seen = HashSet::new();
        let mut line: VecDeque<(&'a Rule, &'a Rule)> = next(self, &mut seen).into_iter().map(|r| (r, r)).collect();
        while let Some((rule, first)) = line.pop_front() {
            if rule.leads_to(self, topics) {
                return Some(first);
            }
            line.extend(next(rule, &mut seen).into_iter().map(|r| (r, first)));
        }
        None
    }

    /// No loop inside one rule; loops over several are `loop_through`'s.
    fn check_own_trigger(&self) -> Result<(), String> {
        for node in &self.nodes {
            let Kind::Trigger { event } = &node.kind else { continue };
            // Not chosen yet: it would match every "Event" node without one.
            if !event.is_empty() && self.waits_for(event) {
                return Err(format!("\"{}\" fires an event this rule waits for, so it would never end.", title(node)));
            }
        }
        self.check_own_message(&Topics::default())?;
        if let Some((node, _)) = self.writes().find(|(_, point)| self.watches(point)) {
            return Err(format!("\"{}\" changes a data point this rule waits for, so it would never end.", title(node)));
        }
        Ok(())
    }

    /// Whether what its "Data point" actions and "Compare" nodes ask is for the kind of their
    /// point, of the points that exist (`points`): else the first that does not fit, as a sentence.
    pub fn fits(&self, points: &HashMap<Uuid, Shape>) -> Result<(), String> {
        for node in &self.nodes {
            let shape = point_of(node).and_then(|id| points.get(&id));
            match (&node.kind, shape) {
                (Kind::Point { .. }, Some(shape)) if shape.source && !shape.writable => return Err(format!("The data point of \"{}\" belongs to a connector and is only read.", title(node))),
                (Kind::Point { op, value, text, from, fields, .. }, Some(shape)) if matches!(shape.kind, PointKind::Object(_)) => {
                    let PointKind::Object(of) = shape.kind else { continue };
                    fits_object(node, of, points, (*op, value.is_none() && text.is_none() && from.is_none(), fields))?;
                    continue;
                }
                (Kind::Point { fields, .. }, Some(_)) if !fields.is_empty() => return Err(format!("The data point of \"{}\" holds one value: it takes no inputs for fields.", title(node))),
                // "Data point changes" and "Compare" read the point.
                (Kind::Changed { .. } | Kind::Compare { .. }, Some(shape)) if !shape.kind.may(Use::Rules) => return Err(shape.kind.refusal(&shape.name)),
                (Kind::Changed { on: Edge::On | Edge::Off, .. }, Some(shape)) if shape.kind != PointKind::Switch => {
                    let is = if shape.kind == PointKind::Number { "a number" } else { "a text" };
                    return Err(format!("The data point of \"{}\" is {is}: it is waited for to go on or off.", title(node)));
                }
                (Kind::Changed { on: Edge::Lost | Edge::Back, .. }, Some(shape)) if !shape.source => {
                    return Err(format!("The data point of \"{}\" belongs to no connector: its value is always current.", title(node)));
                }
                _ => {}
            }
            let (point, asked, compares) = match &node.kind {
                // A picked value is read by the kind its point has when the rule runs.
                Kind::Point { from: Some(_), .. } => continue,
                // Nor the inputs of an object whose point is gone or not chosen.
                Kind::Point { fields, .. } if !fields.is_empty() => continue,
                Kind::Point { point, op, text, .. } => (point, match op {
                    Op::On | Op::Off | Op::Toggle => PointKind::Switch,
                    Op::Set if text.is_some() => PointKind::Text,
                    Op::Up | Op::Down | Op::Set => PointKind::Number,
                }, false),
                Kind::Compare { point, is, .. } => (point, match is {
                    Relation::On | Relation::Off => PointKind::Switch,
                    Relation::Exactly => PointKind::Text,
                    // Refused for a data point by `tidy_node`.
                    Relation::Missing => continue,
                    Relation::Above | Relation::Below | Relation::Equal | Relation::Atleast | Relation::Atmost => PointKind::Number,
                }, true),
                _ => continue,
            };
            let Some(kind) = Uuid::parse_str(point).ok().and_then(|id| points.get(&id)).map(|s| s.kind) else { continue };
            if kind == asked {
                continue;
            }
            let (is, does) = match (kind, compares) {
                // Judged above, by its type.
                (PointKind::Object(_), _) => continue,
                (PointKind::Number, false) => ("a number", "it is counted up, down or set to a number"),
                (PointKind::Switch, false) => ("on or off", "it is switched on, off or over"),
                (PointKind::Text, false) => ("a text", "it is set to a text"),
                (PointKind::Number, true) => ("a number", "it is compared with a number"),
                (PointKind::Switch, true) => ("on or off", "it is compared with on or off"),
                (PointKind::Text, true) => ("a text", "it is compared with a text"),
            };
            return Err(format!("The data point of \"{}\" is {is}: {does}.", title(node)));
        }
        Ok(())
    }

    /// Whether the rule can do something: else the first thing it lacks. A draft may be kept
    /// incomplete, a rule that is on may not. That every action is reached from an "Event" or "Time"
    /// node follows: only those begin a chain of events, every other node in it needs its input, and
    /// there is no circle.
    pub fn completeness(&self) -> Result<(), String> {
        if !self.nodes.iter().any(|n| is_action(&n.kind)) {
            return Err("A rule needs at least one action.".into());
        }
        for node in &self.nodes {
            let name = title(node);
            let inputs = self.inputs(&node.id);
            if let Some(what) = lacks(&node.kind) {
                return Err(format!("\"{name}\" needs {what}."));
            }
            let named: Vec<&String> = match &node.kind {
                Kind::Compare { pick, .. } => pick.iter().collect(),
                Kind::Point { from, fields, .. } => from.iter().chain(fields.iter().filter_map(|i| i.from.as_ref())).collect(),
                _ => vec![],
            };
            for pick in named {
                if !self.pick_names().contains(&pick.as_str()) {
                    let mut givers = vec!["\"HTTP request arrives\""];
                    if self.nodes.iter().any(|n| matches!(n.kind, Kind::Metadata(_))) {
                        givers.push("\"Metadata arrives\"");
                    }
                    if self.nodes.iter().any(|n| matches!(n.kind, Kind::Mqtt(_))) {
                        givers.push("\"MQTT message arrives\"");
                    }
                    if self.nodes.iter().any(|n| matches!(n.kind, Kind::SnmpTrap(_))) {
                        givers.push("\"A trap arrives\"");
                    }
                    if self.nodes.iter().any(|n| matches!(n.kind, Kind::Changed { .. })) {
                        givers.push("\"Data point changes\"");
                    }
                    if self.nodes.iter().any(|n| matches!(n.kind, Kind::Health(_))) {
                        givers.push("\"System health\"");
                    }
                    let last = givers.pop().unwrap_or_default();
                    let givers = if givers.is_empty() { last.to_string() } else { format!("{} or {last}", givers.join(", ")) };
                    return Err(format!("\"{name}\" uses “{pick}”, which no {givers} node of this rule picks."));
                }
            }
            match &node.kind {
                Kind::Event(when) if when.event.is_empty() => return Err(format!("Choose the event of \"{name}\".")),
                Kind::Event(_) | Kind::Hook(_) | Kind::Mqtt(_) | Kind::SnmpTrap(_) | Kind::Metadata(_) | Kind::Health(_) | Kind::Button {} | Kind::Changed { .. } | Kind::Time { .. } | Kind::Schedule { .. } | Kind::Compare { .. } | Kind::Certificates { .. } => {}
                Kind::All { .. } | Kind::Any {} | Kind::Order { .. } if inputs.len() < 2 => return Err(format!("\"{name}\" needs at least two events.")),
                Kind::All { .. } | Kind::Any {} | Kind::Order { .. } => {}
                Kind::Only {} if !inputs.contains(&0) => return Err(format!("\"{name}\" needs an event.")),
                Kind::Only {} if !inputs.iter().any(|s| *s > 0) => return Err(format!("\"{name}\" needs a condition.")),
                Kind::Only {} => {}
                _ if !inputs.contains(&0) => return Err(format!("\"{name}\" needs an event.")),
                _ => {}
            }
        }
        Ok(())
    }
}

// ---------- what a rule remembers while it runs

/// Now, as the caller knows it: milliseconds since 1970, the local weekday (1 Monday to 7) and
/// minute of the day for schedules, the current values of the data points for "Compare", and the
/// values picked from the request the run began with (none for other events).
#[derive(Clone, Copy, Debug)]
pub struct Moment<'a> {
    pub at: i64,
    pub weekday: u8,
    pub minute: u16,
    pub points: &'a HashMap<Uuid, Now>,
    pub picks: &'a [Picked],
    /// What was last read of the certificates; none: nothing yet.
    pub certificates: Option<&'a [Shown]>,
    /// What happened, for "All within" and "In order": the same for every node that one event, message, strike or
    /// change fires (`new_event`). 0: one of its own.
    pub event: u64,
}

/// A number no other event has.
pub(crate) fn new_event() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// Where a branch of a run ended, and why, as a sentence for the log.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Stop {
    pub node: String,
    pub said: String,
}

/// An event held by a "Wait" or "Quiet for" node until `due`.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Waits {
    pub node: String,
    pub due: i64,
    /// Tells this wait from every other of its memory: what the caller keeps about it goes by this.
    #[serde(skip)]
    pub id: u64,
    /// The picked values of the run that waits: all that is kept of what arrived.
    #[serde(skip)]
    pub picks: Arc<[Picked]>,
    /// The event it waits with (`Moment::event`).
    #[serde(skip)]
    pub event: u64,
}

/// What came of one event.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Run {
    /// The node it began at: an "Event" or "Time" node, or a "Wait" or "Quiet for" node whose time was over.
    pub from: String,
    /// The nodes it passed, in order.
    pub passed: Vec<String>,
    pub stops: Vec<Stop>,
    /// The action nodes to carry out now, from the top of the page down, then from the left.
    pub actions: Vec<String>,
    pub waiting: Vec<Waits>,
    /// The ids of the waits its event took the place of ("Quiet for").
    #[serde(skip)]
    pub replaced: Vec<u64>,
    /// The id of the wait it came out of, when its time was over.
    #[serde(skip)]
    pub wait: Option<u64>,
    /// The picked values it carries.
    #[serde(skip)]
    pub picks: Arc<[Picked]>,
    /// The event it is of (`Moment::event`).
    #[serde(skip)]
    pub event: u64,
}

/// Whether the actions of a run may be carried out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Storm {
    Act,
    /// Too many: drop this run and the rest, and log it now, once.
    TooMany,
    /// Drop it without a word.
    Dropped,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Input {
    pub slot: u32,
    pub seen: Option<i64>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(untagged)]
pub enum Status {
    /// "All within", "In order": when each connected input was last seen, while it still counts.
    Joined { inputs: Vec<Input> },
    Once { until: Option<i64> },
    Wait { waiting: usize, next: Option<i64> },
    /// "Schedule" and "Compare": whether it is true.
    State { on: bool },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct NodeStatus {
    pub node: String,
    #[serde(flatten)]
    pub status: Status,
}

/// What one rule remembers between events. It is of one version of the rule: a rule that was
/// changed starts with a new one, which takes over only when its "Time" nodes last struck
/// (`take_over`). Whether an event is fired into a rule that is off is the caller's to ask.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// "All within" and "In order": by node, when each slot was last seen.
    seen: HashMap<String, Slots>,
    /// Of those two: by node, the event that completed it last, which does not begin the next round.
    done: HashMap<String, u64>,
    /// "In order": by node, the event that set it back and what was there before, for when the input that was
    /// expected next gets that event too.
    undo: HashMap<String, (u64, Slots)>,
    /// The latest time handed in: one clearly earlier is a clock that was set back.
    last: Option<i64>,
    /// "Once in": by node, until when it blocks.
    blocked: HashMap<String, i64>,
    waiting: Vec<Waits>,
    /// How many waits there have been: the id of the next.
    waits: u64,
    /// "Time" of minutes or of a time of day: by node, the minute since 1970 it last fired in.
    struck: HashMap<String, i64>,
    /// "Time" of seconds: by node, when it last fired or began to count.
    counted: HashMap<String, i64>,
    /// When the runs that acted within the last minute did.
    acted: VecDeque<i64>,
    silent_until: Option<i64>,
}

/// By slot: when it was last seen, and the event that filled it.
type Slots = BTreeMap<u32, (i64, u64)>;

/// Events arrive a little out of order: only a time further back than this is a clock that was set back.
const CLOCK_SLACK_MS: i64 = 5000;

/// Whether a time seen still counts `within` seconds at `now`.
fn counts(seen: i64, within: u32, now: i64) -> bool {
    now.saturating_sub(seen) <= i64::from(within) * 1000
}

/// Puts the wires out of `node` in line. A node puts out once in a run, so a run takes each wire
/// once at most: that is its end, also for a rule with a circle that was never checked.
fn send<'a>(rule: &'a Rule, node: &Node, run: &mut Run, line: &mut VecDeque<&'a Wire>) {
    if run.passed.contains(&node.id) {
        return;
    }
    run.passed.push(node.id.clone());
    let mut out: Vec<&Wire> = rule.wires.iter().filter(|w| w.from == node.id).collect();
    out.sort_by_key(|w| (rule.node(&w.to).map(|n| (n.y, n.x)), w.slot));
    line.extend(out);
}

fn stop(run: &mut Run, node: &Node, said: String) {
    run.stops.push(Stop { node: node.id.clone(), said });
}

/// "All within" and "In order" while inputs are missing.
fn wait_for(rule: &Rule, node: &Node, missing: &[u32], run: &mut Run) {
    let names: Vec<String> = missing
        .iter()
        .filter_map(|slot| rule.wires.iter().find(|w| w.to == node.id && w.slot == *slot))
        .filter_map(|w| rule.node(&w.from))
        .map(words)
        .collect();
    // A later input of the same run says it anew.
    run.stops.retain(|s| s.node != node.id);
    stop(run, node, format!("Waiting at \"{}\" for {}", words(node), names.join(" and ")));
}

impl Memory {
    /// The event of the "Event", "HTTP request arrives", "MQTT message arrives", "A trap arrives", "Metadata arrives", "System health",
    /// "Data point changes" or "Button" node `node` came; none when the rule has no such node.
    pub fn fire(&mut self, rule: &Rule, node: &str, now: Moment) -> Option<Run> {
        let node = rule.node(node).filter(|n| matches!(n.kind, Kind::Event(_) | Kind::Hook(_) | Kind::Mqtt(_) | Kind::SnmpTrap(_) | Kind::Metadata(_) | Kind::Health(_) | Kind::Button {} | Kind::Changed { .. }))?;
        Some(self.follow(rule, node, now))
    }

    /// For a test by hand: as if the "Event", "HTTP request arrives", "Metadata arrives", "Data point changes", "Button" or
    /// "Time" node `node` had fired now; none when the rule has no such node. What the run leaves behind in the memory stays.
    pub fn pretend(&mut self, rule: &Rule, node: &str, now: Moment) -> Option<Run> {
        let node = rule.node(node).filter(|n| matches!(n.kind, Kind::Event(_) | Kind::Hook(_) | Kind::Mqtt(_) | Kind::SnmpTrap(_) | Kind::Metadata(_) | Kind::Health(_) | Kind::Button {} | Kind::Changed { .. } | Kind::Time { .. }))?;
        Some(self.follow(rule, node, now))
    }

    /// The "Time" nodes of seconds begin to count at `at`: they fire once their seconds have passed.
    pub fn count_from(&mut self, rule: &Rule, at: i64) {
        for node in rule.nodes.iter().filter(|n| matches!(n.kind, Kind::Time { seconds: Some(_), .. })) {
            self.counted.insert(node.id.clone(), at);
        }
    }

    /// The memory of a rule saved at `at`: a "Time" node of minutes or of a time of day that was
    /// there the same, in a rule that was on, keeps when it last struck; any other counts as struck
    /// in this minute, and one of seconds counts from `at`, so saving never fires at once.
    pub fn take_over(&mut self, old: Option<(&Rule, &Memory)>, rule: &Rule, at: i64) {
        self.count_from(rule, at);
        for node in rule.nodes.iter().filter(|n| matches!(n.kind, Kind::Time { seconds: None, .. })) {
            let same = old.filter(|(r, _)| r.enabled && r.node(&node.id).is_some_and(|n| n.kind == node.kind));
            let struck = match same {
                Some((_, memory)) => memory.struck.get(&node.id).copied(),
                None => Some(at.div_euclid(60_000)),
            };
            if let Some(minute) = struck {
                self.struck.insert(node.id.clone(), minute);
            }
        }
    }

    /// Time went on: a run for every wait that is over, the earliest first, then, of a rule that is
    /// on, one for every "Time" node whose minute it is or whose seconds have passed, and what ran out
    /// is forgotten. To be called a few times a minute and when `next_strike` is due: a minute or a
    /// stretch of seconds nobody called in (the service was not running) is not made up for later. By
    /// the local clock, so an hour that is set back strikes again and one that is skipped does not.
    pub fn time_passed(&mut self, rule: &Rule, now: Moment) -> Vec<Run> {
        self.set_back(now.at);
        self.seen.retain(|id, seen| {
            match rule.node(id).map(|n| &n.kind) {
                Some(Kind::All { within }) => seen.retain(|_, (t, _)| counts(*t, *within, now.at)),
                // The first input decides: what followed it goes with it.
                Some(Kind::Order { within }) if seen.values().all(|(t, _)| counts(*t, *within, now.at)) => {}
                _ => seen.clear(),
            }
            !seen.is_empty()
        });
        self.blocked.retain(|_, until| *until > now.at);
        let (mut due, later): (Vec<Waits>, Vec<Waits>) = std::mem::take(&mut self.waiting).into_iter().partition(|w| w.due <= now.at);
        self.waiting = later;
        due.sort_by_key(|w| w.due);
        let mut runs: Vec<Run> = due.iter().filter_map(|w| Some(Run { wait: Some(w.id), ..self.follow(rule, rule.node(&w.node)?, Moment { picks: &w.picks, event: w.event, ..now }) })).collect();
        if !rule.enabled {
            return runs;
        }
        let minute = now.at.div_euclid(60_000);
        // One strike, however many "Time" nodes it has.
        let strike = Moment { event: new_event(), ..now };
        let first = runs.len();
        for node in &rule.nodes {
            let Kind::Time { every, at, days, seconds } = &node.kind else { continue };
            let struck = match seconds {
                Some(seconds) => {
                    let last = self.counted.entry(node.id.clone()).or_insert(now.at);
                    let due = now.at.saturating_sub(*last) >= i64::from(*seconds) * 1000;
                    if due {
                        *last = now.at;
                    }
                    due
                }
                None => strikes(*every, at.as_deref(), days, now) && self.struck.insert(node.id.clone(), minute) != Some(minute),
            };
            if struck {
                runs.push(self.follow(rule, node, strike));
            }
        }
        for run in runs.iter_mut().skip(first) {
            self.take_back(run);
        }
        runs
    }

    /// A clock that was set back would else keep "Once in", waits, pauses and inputs for that much longer: what is
    /// remembered moves back with it.
    fn set_back(&mut self, at: i64) {
        let Some(last) = self.last else {
            self.last = Some(at);
            return;
        };
        let by = last.saturating_sub(at);
        if by <= CLOCK_SLACK_MS {
            self.last = Some(last.max(at));
            return;
        }
        self.last = Some(at);
        let back = |t: &mut i64| *t = t.saturating_sub(by);
        self.seen.values_mut().chain(self.undo.values_mut().map(|(_, slots)| slots)).flat_map(|slots| slots.values_mut()).for_each(|(t, _)| back(t));
        self.blocked.values_mut().for_each(back);
        self.counted.values_mut().for_each(back);
        self.waiting.iter_mut().for_each(|w| back(&mut w.due));
        self.acted.iter_mut().for_each(back);
        self.silent_until.iter_mut().for_each(back);
    }

    /// Takes the stop of an "All within" or "In order" out of a run when its event filled an input of it after all,
    /// by this run or by one of another node.
    pub fn take_back(&self, run: &mut Run) {
        let event = run.event;
        run.stops.retain(|s| {
            let filled = self.done.get(&s.node) == Some(&event) || self.seen.get(&s.node).is_some_and(|slots| slots.values().any(|(_, e)| *e == event));
            !(filled && s.said.starts_with("Stopped"))
        });
    }

    /// When the next "Wait" or "Quiet for" is over; "Time" nodes are not in this.
    pub fn next_due(&self) -> Option<i64> {
        self.waiting.iter().map(|w| w.due).min()
    }

    /// When the next "Time" node of seconds of a rule that is on is due.
    pub fn next_strike(&self, rule: &Rule) -> Option<i64> {
        if !rule.enabled {
            return None;
        }
        rule.nodes
            .iter()
            .filter_map(|node| match node.kind {
                Kind::Time { seconds: Some(seconds), .. } => Some(self.counted.get(&node.id)?.saturating_add(i64::from(seconds) * 1000)),
                _ => None,
            })
            .min()
    }

    /// What a run left waiting at a "Wait" is taken back: it was one run too many (`may_act`).
    pub fn not_waiting(&mut self, ids: &[u64]) {
        self.waiting.retain(|w| !ids.contains(&w.id));
    }

    /// Asked for a run that reaches an action or leaves something waiting at a "Wait". After one too many nothing
    /// acts for a minute.
    pub fn may_act(&mut self, at: i64) -> Storm {
        self.set_back(at);
        if self.silent_until.is_some_and(|until| at < until) {
            return Storm::Dropped;
        }
        self.acted.retain(|t| at.saturating_sub(*t) < STORM_MS);
        if self.acted.len() < ACTS_AT_MOST {
            self.acted.push_back(at);
            return Storm::Act;
        }
        self.silent_until = Some(at.saturating_add(STORM_MS));
        Storm::TooMany
    }

    /// Until when nothing acts, after one run too many; none: it is not paused.
    pub fn paused(&self, at: i64) -> Option<i64> {
        self.silent_until.filter(|until| at < *until)
    }

    /// How each node that remembers or stands for something is at `now`.
    pub fn status(&self, rule: &Rule, now: Moment) -> Vec<NodeStatus> {
        rule.nodes
            .iter()
            .filter_map(|node| {
                let status = match &node.kind {
                    Kind::All { within } | Kind::Order { within } => {
                        let seen = self.seen.get(&node.id);
                        // Of "In order" the whole chain ran out with its first input.
                        let out = matches!(node.kind, Kind::Order { .. }) && seen.is_some_and(|s| s.values().any(|(t, _)| !counts(*t, *within, now.at)));
                        let inputs = rule
                            .inputs(&node.id)
                            .into_iter()
                            .map(|slot| Input { slot, seen: seen.and_then(|s| s.get(&slot)).map(|(t, _)| *t).filter(|t| !out && counts(*t, *within, now.at)) })
                            .collect();
                        Status::Joined { inputs }
                    }
                    Kind::Once { .. } => Status::Once { until: self.blocked.get(&node.id).copied().filter(|until| *until > now.at) },
                    Kind::Wait { .. } | Kind::Quiet { .. } => {
                        let mine = self.waiting.iter().filter(|w| w.node == node.id);
                        Status::Wait { waiting: mine.clone().count(), next: mine.map(|w| w.due).min() }
                    }
                    // A picked value stands for nothing between runs.
                    Kind::Compare { pick: Some(_), .. } => return None,
                    Kind::Schedule { .. } | Kind::Compare { .. } | Kind::Certificates { .. } => Status::State { on: state(&node.kind, now) == Some(true) },
                    _ => return None,
                };
                Some(NodeStatus { node: node.id.clone(), status })
            })
            .collect()
    }

    fn follow(&mut self, rule: &Rule, from: &Node, now: Moment) -> Run {
        self.set_back(now.at);
        let event = if now.event == 0 { new_event() } else { now.event };
        let mut run = Run { from: from.id.clone(), picks: now.picks.into(), event, ..Run::default() };
        let mut line = VecDeque::new();
        send(rule, from, &mut run, &mut line);
        while let Some(wire) = line.pop_front() {
            if let Some(node) = rule.node(&wire.to) {
                self.arrive(rule, node, wire.slot, now, &mut run, &mut line);
            }
        }
        run.actions.sort_by_cached_key(|id| (rule.node(id).map(|n| (n.y, n.x)), id.clone()));
        self.take_back(&mut run);
        run
    }

    /// An event enters the input `slot` of `node`.
    fn arrive<'a>(&mut self, rule: &'a Rule, node: &Node, slot: u32, now: Moment, run: &mut Run, line: &mut VecDeque<&'a Wire>) {
        let said = words(node);
        match &node.kind {
            Kind::Event(_) | Kind::Hook(_) | Kind::Mqtt(_) | Kind::SnmpTrap(_) | Kind::Metadata(_) | Kind::Health(_) | Kind::Button {} | Kind::Changed { .. } | Kind::Time { .. } | Kind::Schedule { .. } | Kind::Compare { .. } | Kind::Certificates { .. } => {}
            Kind::Any {} => send(rule, node, run, line),
            Kind::All { within } => {
                // One event newly fills one input at most, and does not begin the round after the one it completed.
                if self.done.get(&node.id) == Some(&run.event) {
                    return;
                }
                let inputs = rule.inputs(&node.id);
                let seen = self.seen.entry(node.id.clone()).or_default();
                seen.retain(|_, (t, _)| counts(*t, *within, now.at));
                if let Some(had) = seen.get_mut(&slot) {
                    had.0 = now.at;
                } else {
                    // Where two inputs could take it, the first by slot does, whichever it reached first.
                    match seen.iter().find(|(_, (_, e))| *e == run.event).map(|(s, _)| *s) {
                        Some(other) if other < slot => return,
                        Some(other) => {
                            seen.remove(&other);
                        }
                        None => {}
                    }
                    seen.insert(slot, (now.at, run.event));
                }
                let missing: Vec<u32> = inputs.into_iter().filter(|s| !seen.contains_key(s)).collect();
                if missing.is_empty() {
                    self.seen.remove(&node.id);
                    self.done.insert(node.id.clone(), run.event);
                    run.stops.retain(|s| s.node != node.id);
                    send(rule, node, run, line);
                } else {
                    wait_for(rule, node, &missing, run);
                }
            }
            Kind::Order { within } => {
                let inputs = rule.inputs(&node.id);
                let Some(place) = inputs.iter().position(|s| *s == slot) else { return };
                if self.done.get(&node.id) == Some(&run.event) {
                    return;
                }
                // The input that is expected next wins: what this event set back before it got there is taken back.
                let expected = self.undo.get(&node.id).is_some_and(|(e, before)| *e == run.event && before.len() == place && before.values().all(|(t, _)| counts(*t, *within, now.at)));
                if let Some((_, before)) = expected.then(|| self.undo.remove(&node.id)).flatten() {
                    self.seen.insert(node.id.clone(), before);
                }
                let seen = self.seen.entry(node.id.clone()).or_default();
                if !expected && seen.values().any(|(_, e)| *e == run.event) {
                    return;
                }
                let in_turn = place == 0 || (seen.len() == place && inputs.iter().take(place).all(|s| seen.contains_key(s)));
                let in_time = place == 0 || seen.values().all(|(t, _)| counts(*t, *within, now.at));
                if (place == 0 || !in_turn || !in_time) && !seen.is_empty() && self.undo.get(&node.id).is_none_or(|(e, _)| *e != run.event) {
                    self.undo.insert(node.id.clone(), (run.event, seen.clone()));
                }
                if !in_turn || !in_time {
                    self.seen.remove(&node.id);
                    run.stops.retain(|s| s.node != node.id);
                    let why = if in_turn { "too late" } else { "out of order" };
                    stop(run, node, format!("Stopped at \"{said}\": an event came {why}"));
                    return;
                }
                if place == 0 {
                    seen.clear();
                }
                seen.insert(slot, (now.at, run.event));
                let missing: Vec<u32> = inputs.into_iter().skip(place + 1).collect();
                if missing.is_empty() {
                    self.seen.remove(&node.id);
                    self.undo.remove(&node.id);
                    self.done.insert(node.id.clone(), run.event);
                    run.stops.retain(|s| s.node != node.id);
                    send(rule, node, run, line);
                } else {
                    wait_for(rule, node, &missing, run);
                }
            }
            Kind::Once { in_s } => {
                if self.blocked.get(&node.id).is_some_and(|until| *until > now.at) {
                    stop(run, node, format!("Stopped at \"{said}\""));
                } else {
                    self.blocked.insert(node.id.clone(), now.at.saturating_add(i64::from(*in_s) * 1000));
                    send(rule, node, run, line);
                }
            }
            Kind::Wait { for_s } | Kind::Quiet { for_s } => {
                if matches!(node.kind, Kind::Quiet { .. }) {
                    // One whose time is over already was quiet for long enough: it is passed on all the same.
                    self.waiting.retain(|w| {
                        let gives_way = w.node == node.id && w.due > now.at;
                        if gives_way {
                            run.replaced.push(w.id);
                        }
                        !gives_way
                    });
                }
                if self.waiting.len() >= WAITING_AT_MOST {
                    stop(run, node, format!("Stopped at \"{said}\": {WAITING_AT_MOST} events wait already"));
                } else {
                    let waits = Waits { node: node.id.clone(), due: now.at.saturating_add(i64::from(*for_s) * 1000), id: self.waits, picks: run.picks.clone(), event: run.event };
                    self.waits = self.waits.wrapping_add(1);
                    self.waiting.push(waits.clone());
                    run.waiting.push(waits);
                }
            }
            Kind::Only {} => {
                if slot != 0 {
                    return;
                }
                // What a condition before this one handed on is asked about here too.
                let picks = run.picks.clone();
                let now = Moment { picks: &picks, ..now };
                let conditions: Vec<&Node> = rule.wires.iter().filter(|w| w.to == node.id && w.slot > 0).filter_map(|w| rule.node(&w.from)).collect();
                let untrue = conditions
                    .iter()
                    .map(|&n| (n, state(&n.kind, now)))
                    .find(|(_, on)| *on != Some(true));
                match untrue {
                    Some((condition, on)) => {
                        // A data point that is not among the values has no current one.
                        let without = matches!(&condition.kind, Kind::Compare { pick: None, point, .. } if Uuid::parse_str(point).is_ok_and(|id| !now.points.contains_key(&id)));
                        let why = match on {
                            Some(_) => "was false",
                            None if without => "is not known, its data point has no current value",
                            None if matches!(condition.kind, Kind::Certificates { .. }) => "is not known, the certificates were not read yet",
                            None => "is not known",
                        };
                        stop(run, node, format!("Stopped at \"{said}\": {} {why}", words(condition)));
                    }
                    None => {
                        // Of two, the one that asks for more days has the other's list in its own.
                        let within = conditions.iter().filter_map(|n| if let Kind::Certificates { within } = n.kind { Some(within) } else { None }).max();
                        if let Some((within, read)) = within.zip(now.certificates) {
                            let values = handed(read, within, now.at);
                            run.picks = picks.iter().filter(|(name, _)| values.iter().all(|(n, _)| n != name)).cloned().chain(values.clone()).collect();
                        }
                        send(rule, node, run, line);
                    }
                }
            }
            Kind::Wall { .. } | Kind::Bookmark { .. } | Kind::Trigger { .. } | Kind::Output { .. } | Kind::Record { .. } | Kind::Point { .. } | Kind::Http(_) | Kind::MqttSend(_) | Kind::Email(_) | Kind::PlaySound { .. } => {
                if !run.actions.contains(&node.id) {
                    run.passed.push(node.id.clone());
                    run.actions.push(node.id.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MOTION: &str = "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77";
    const CAM: &str = "11111111-2222-3333-4444-555555555555";
    const UDE: &str = "aaaaaaaa-0000-4000-8000-000000000002";
    const POINT: &str = "bbbbbbbb-0000-4000-8000-000000000003";

    static NONE: std::sync::LazyLock<HashMap<Uuid, Now>> = std::sync::LazyLock::new(HashMap::new);

    fn node(id: &str, y: i32, mut body: Value) -> Node {
        body["id"] = json!(id);
        body["x"] = json!(0);
        body["y"] = json!(y);
        serde_json::from_value(body).unwrap()
    }

    fn event(id: &str) -> Node {
        node(id, 0, json!({ "kind": "event", "group": "DevicePredefined", "event": MOTION }))
    }

    fn mark(id: &str, y: i32) -> Node {
        node(id, y, json!({ "kind": "bookmark", "camera": CAM, "header": "Door" }))
    }

    fn night(id: &str, days: &[u8]) -> Node {
        node(id, 0, json!({ "kind": "schedule", "from": "22:00", "to": "06:00", "days": days }))
    }

    fn rule(nodes: Vec<Node>, wires: &[(&str, &str, u32)]) -> Rule {
        let wires = wires.iter().map(|(from, to, slot)| Wire { from: from.to_string(), to: to.to_string(), slot: *slot }).collect();
        Rule { id: Uuid::new_v4(), name: "Door".into(), enabled: true, modified: DateTime::default(), nodes, wires }
    }

    /// Two events into one node, and a bookmark after it.
    fn joined(body: Value) -> Rule {
        rule(vec![event("a"), event("b"), node("j", 0, body), mark("m", 0)], &[("a", "j", 0), ("b", "j", 1), ("j", "m", 0)])
    }

    /// An event through one node into a bookmark.
    fn through(body: Value) -> Rule {
        rule(vec![event("a"), node("n", 0, body), mark("m", 0)], &[("a", "n", 0), ("n", "m", 0)])
    }

    fn at(second: i64) -> Moment<'static> {
        Moment { at: second * 1000, weekday: 1, minute: 720, points: &NONE, picks: &[], certificates: None, event: 0 }
    }

    fn acts(memory: &mut Memory, rule: &Rule, node: &str, second: i64) -> Vec<String> {
        memory.fire(rule, node, at(second)).unwrap().actions
    }

    #[test]
    fn the_json_of_every_kind_of_node_reads_back_as_it_was_written() {
        let bodies = [
            json!({ "kind": "event", "group": "DevicePredefined", "event": MOTION, "sources": [{ "type": "cameras", "id": CAM }] }),
            json!({ "kind": "schedule", "from": "22:00", "to": "06:00", "days": [1, 5] }),
            json!({ "kind": "certificates", "within": 30 }),
            json!({ "kind": "all", "within": 10 }),
            json!({ "kind": "any" }),
            json!({ "kind": "order", "within": 10 }),
            json!({ "kind": "once", "in": 30 }),
            json!({ "kind": "wait", "for": 5 }),
            json!({ "kind": "quiet", "for": 30 }),
            json!({ "kind": "only" }),
            json!({ "kind": "wall", "who": { "users": ["S-1-2"], "groups": [] }, "show": { "kind": "blank", "id": "", "cameras": [], "cell": null }, "for": 10 }),
            json!({ "kind": "bookmark", "camera": CAM, "header": "Door", "before": 10, "after": 30 }),
            json!({ "kind": "trigger", "event": UDE }),
            json!({ "kind": "output", "output": CAM, "on": true }),
            json!({ "kind": "record", "camera": CAM, "on": true, "for": 30 }),
            json!({ "kind": "record", "camera": CAM, "on": false }),
            json!({ "kind": "time", "every": 60 }),
            json!({ "kind": "time", "at": "06:00", "days": [1, 2] }),
            json!({ "kind": "time", "at": "06:00" }),
            json!({ "kind": "point", "point": POINT, "op": "up", "value": 2.0 }),
            json!({ "kind": "compare", "point": POINT, "is": "atleast", "value": 3.0 }),
            json!({ "kind": "compare", "point": POINT, "is": "atmost", "value": 3.0, "label": "Gate alarms today" }),
            json!({ "kind": "compare", "point": POINT, "is": "on" }),
            json!({ "kind": "compare", "point": POINT, "is": "off" }),
            json!({ "kind": "compare", "point": POINT, "is": "exactly", "text": "open" }),
            json!({ "kind": "point", "point": POINT, "op": "toggle" }),
            json!({ "kind": "point", "point": POINT, "op": "set", "text": "open" }),
            json!({ "kind": "button" }),
            json!({ "kind": "button", "label": "Try it" }),
            json!({ "kind": "changed", "point": POINT, "on": "back", "name": "value" }),
            json!({ "kind": "metadata", "device": CAM, "deviceName": "Door", "what": "event", "topic": "t/a", "where": [{ "path": "@a", "is": "there", "value": "" }], "picks": [{ "name": "plate", "path": "a/b" }], "fires": "always" }),
        ];
        for body in bodies {
            let read = node("n1", 7, body.clone());
            let written = serde_json::to_value(&read).unwrap();
            let mut expected = body;
            expected["id"] = json!("n1");
            expected["x"] = json!(0);
            expected["y"] = json!(7);
            assert_eq!(written, expected);
            assert_eq!(serde_json::from_value::<Node>(written).unwrap(), read);
        }
        assert!(matches!(node("n", 0, json!({ "kind": "bookmark", "camera": CAM, "header": "D" })).kind, Kind::Bookmark { before: 10, after: 30, .. }));
        let whole = joined(json!({ "kind": "all", "within": 10 }));
        assert_eq!(serde_json::from_value::<Rule>(serde_json::to_value(&whole).unwrap()).unwrap(), whole);
    }

    #[test]
    fn an_unknown_kind_or_field_is_refused_when_read() {
        let refused = |body: Value| {
            let mut body = body;
            body["id"] = json!("n");
            body["x"] = json!(0);
            body["y"] = json!(0);
            assert!(serde_json::from_value::<Node>(body.clone()).is_err(), "{body}");
        };
        refused(json!({ "kind": "shout" }));
        refused(json!({ "kind": "point", "point": POINT, "op": "times" }));
        refused(json!({ "kind": "compare", "point": POINT, "is": "near", "value": 1 }));
        refused(json!({ "kind": "compare", "point": POINT, "is": "above", "value": 1, "more": 1 }));
        refused(json!({ "kind": "any", "within": 1 }));
        refused(json!({ "kind": "only", "more": 1 }));
        refused(json!({ "kind": "button", "more": 1 }));
        refused(json!({ "kind": "all", "within": 1, "more": 1 }));
        refused(json!({ "kind": "event", "event": MOTION, "more": 1 }));
        refused(json!({ "kind": "event", "event": MOTION, "sources": [{ "type": "cameras", "more": 1 }] }));
        refused(json!({ "kind": "wall", "who": { "more": 1 }, "show": { "kind": "blank" } }));
        refused(json!({ "kind": "wall", "who": {}, "show": { "kind": "blank", "more": 1 } }));
        assert!(serde_json::from_value::<Rule>(json!({ "name": "x", "more": 1 })).is_err());
        assert!(serde_json::from_value::<Wire>(json!({ "from": "a", "to": "b", "slot": 0, "more": 1 })).is_err());
    }

    #[test]
    fn a_rule_is_checked_before_it_is_kept() {
        let good = || joined(json!({ "kind": "all", "within": 10 }));
        assert_eq!(good().tidy_and_check(), Ok(()));
        let wrong = |change: &dyn Fn(&mut Rule), said: &str| {
            let mut r = good();
            change(&mut r);
            assert_eq!(r.tidy_and_check(), Err(said.to_string()));
        };
        let wire = |from: &str, to: &str, slot: u32| Wire { from: from.into(), to: to.into(), slot };
        wrong(&|r| r.name = " ".into(), "A name is needed.");
        wrong(&|r| r.name = "x".repeat(101), "The name is at most 100 characters, on one line.");
        wrong(&|r| r.nodes = vec![event("a"); 41], "A rule has at most 40 nodes.");
        wrong(&|r| r.wires = vec![wire("a", "j", 0); 81], "A rule has at most 80 wires.");
        wrong(&|r| r.nodes.push(event("bad id")), "The id of \"Event\" is not valid.");
        wrong(&|r| r.nodes.push(event(&"x".repeat(17))), "The id of \"Event\" is not valid.");
        wrong(&|r| r.nodes.push(event("a")), "Two nodes have the same id.");
        wrong(&|r| r.nodes.push(node("far", 100_001, json!({ "kind": "any" }))), "\"Any of\" lies too far out.");
        wrong(&|r| r.wires.push(wire("a", "gone", 0)), "A wire joins a node that is gone.");
        wrong(&|r| r.wires.push(wire("j", "j", 2)), "\"All within\" cannot be wired into itself.");
        wrong(&|r| r.wires.push(wire("m", "j", 2)), "\"Bookmark\" puts out nothing to wire from.");
        wrong(&|r| r.wires.push(wire("a", "j", 8)), "\"All within\" has no such input.");
        wrong(&|r| r.wires.push(wire("a", "b", 0)), "\"Event\" has no such input.");
        wrong(&|r| r.wires.push(wire("b", "j", 0)), "\"All within\" has two wires into one input.");
        wrong(&|r| { r.nodes.push(night("s", &[])); r.wires.push(wire("s", "j", 2)); }, "\"All within\" takes an event there, not a condition.");
        wrong(&|r| { r.nodes.push(node("o", 0, json!({ "kind": "only" }))); r.wires.push(wire("a", "o", 1)); }, "\"Only if\" takes a condition there, not an event.");
        wrong(&|r| { r.nodes.push(node("y", 0, json!({ "kind": "any" }))); r.wires.push(wire("j", "y", 0)); r.wires.push(wire("y", "j", 2)); }, "The wires go round in a circle.");
        wrong(&|r| r.nodes.push(node("t", 0, json!({ "kind": "trigger", "event": MOTION.to_uppercase() }))), "\"Trigger event\" fires an event this rule waits for, so it would never end.");
        wrong(
            &|r| {
                r.nodes.push(node("u", 0, json!({ "kind": "event", "event": MOTION, "sources": [{ "type": "userDefinedEvents", "id": UDE }] })));
                r.nodes.push(node("t", 0, json!({ "kind": "trigger", "event": UDE })));
            },
            "\"Trigger event\" fires an event this rule waits for, so it would never end.",
        );
        let add = |body: Value, said: &str| wrong(&|r| r.nodes.push(node("p", 0, body.clone())), said);
        add(json!({ "kind": "event", "event": "motion" }), "Choose the event.");
        add(json!({ "kind": "schedule", "from": "24:00", "to": "06:00" }), "The times of \"Schedule\" are written as hours and minutes, like 06:30.");
        add(json!({ "kind": "schedule", "from": "22:00", "to": "06:00", "days": [8] }), "A day of \"Schedule\" is not valid.");
        let either = "\"Time\" runs either every so many seconds or minutes, or at a time of day.";
        add(json!({ "kind": "time" }), either);
        add(json!({ "kind": "time", "every": 60, "at": "06:00" }), either);
        add(json!({ "kind": "time", "every": 0 }), "\"Time\" runs every 1 to 1440 minutes.");
        add(json!({ "kind": "time", "every": 1441 }), "\"Time\" runs every 1 to 1440 minutes.");
        add(json!({ "kind": "time", "every": 60, "days": [1] }), "The days of \"Time\" go with a time of day, not with minutes.");
        add(json!({ "kind": "time", "seconds": 2 }), "\"Time\" runs every 3 to 59 seconds.");
        add(json!({ "kind": "time", "seconds": 60 }), "\"Time\" runs every 3 to 59 seconds.");
        add(json!({ "kind": "time", "seconds": 5, "every": 1 }), either);
        add(json!({ "kind": "time", "seconds": 5, "at": "06:00" }), either);
        add(json!({ "kind": "time", "seconds": 5, "days": [1] }), "The days of \"Time\" go with a time of day, not with seconds.");
        add(json!({ "kind": "time", "at": "6:00" }), "The time of \"Time\" is written as hours and minutes, like 06:30.");
        add(json!({ "kind": "time", "at": "06:00", "days": [0] }), "A day of \"Time\" is not valid.");
        add(json!({ "kind": "all", "within": 0 }), "The seconds of \"All within\" are from 1 to 3600.");
        add(json!({ "kind": "order", "within": 3601 }), "The seconds of \"In order\" are from 1 to 3600.");
        add(json!({ "kind": "once", "in": 86401 }), "The seconds of \"Once in\" are from 1 to 86400.");
        add(json!({ "kind": "wait", "for": 0 }), "The seconds of \"Wait\" are from 1 to 3600.");
        add(json!({ "kind": "quiet", "for": 86401 }), "The seconds of \"Quiet for\" are from 1 to 86400.");
        add(json!({ "kind": "wall", "who": { "users": ["S-1; x"] }, "show": { "kind": "blank" } }), "A user of this action is not valid.");
        add(json!({ "kind": "wall", "who": { "users": ["S-1"] }, "show": { "kind": "x" } }), "Choose what it shows.");
        add(json!({ "kind": "wall", "who": { "users": ["S-1"] }, "show": { "kind": "blank" }, "for": 2 }), "“For” is from 5 seconds to a day.");
        add(json!({ "kind": "bookmark", "camera": "x", "header": "D" }), "The camera of \"Bookmark\" is not valid.");
        add(json!({ "kind": "bookmark", "camera": CAM, "header": "x".repeat(101) }), "The headline of \"Bookmark\" is at most 100 characters, on one line.");
        add(json!({ "kind": "bookmark", "camera": CAM, "header": "D", "after": 3601 }), "The seconds of \"Bookmark\" are from 0 to 3600.");
        add(json!({ "kind": "trigger", "event": "x" }), "The user-defined event of \"Trigger event\" is not valid.");
        add(json!({ "kind": "output", "output": "x", "on": true }), "The output of \"Output\" is not valid.");
        add(json!({ "kind": "record", "camera": "x", "on": true }), "The camera of \"Record\" is not valid.");
        add(json!({ "kind": "record", "camera": CAM, "on": true, "for": 0 }), "The seconds of \"Record\" are from 1 to 86400.");
        add(json!({ "kind": "point", "point": "x", "op": "up" }), "The data point of \"Data point\" is not valid.");
        add(json!({ "kind": "point", "point": POINT, "op": "down", "value": 0 }), "The number of \"Data point\" is more than 0.");
        add(json!({ "kind": "point", "point": POINT, "op": "set", "value": 2e12 }), "The number of \"Data point\" is from -1000000000000 to 1000000000000.");
        add(json!({ "kind": "compare", "point": "x", "is": "above", "value": 1, "label": " Visitors " }), "The data point of \"Visitors\" is not valid.");
        add(json!({ "kind": "compare", "point": POINT, "is": "above", "value": -2e12 }), "The number of \"Compare\" is from -1000000000000 to 1000000000000.");
        add(json!({ "kind": "any", "label": "x".repeat(61) }), "The label of \"Any of\" is at most 60 characters, on one line.");
    }

    #[test]
    fn an_incomplete_rule_is_kept_only_while_it_is_off() {
        let lacks = |mut r: Rule, said: &str| {
            assert_eq!(r.completeness(), Err(said.to_string()));
            assert_eq!(r.tidy_and_check(), Err(said.to_string()));
            r.enabled = false;
            assert_eq!(r.tidy_and_check(), Ok(()));
        };
        lacks(rule(vec![event("a")], &[]), "A rule needs at least one action.");
        lacks(rule(vec![mark("m", 0)], &[]), "\"Bookmark\" needs an event.");
        lacks(rule(vec![node("a", 0, json!({ "kind": "event" })), mark("m", 0)], &[("a", "m", 0)]), "Choose the event of \"Event\".");
        lacks(rule(vec![event("a"), node("j", 0, json!({ "kind": "all", "within": 5 })), mark("m", 0)], &[("a", "j", 0), ("j", "m", 0)]), "\"All within\" needs at least two events.");
        lacks(through(json!({ "kind": "only" })), "\"Only if\" needs a condition.");
        lacks(rule(vec![night("s", &[]), node("o", 0, json!({ "kind": "only" })), mark("m", 0)], &[("s", "o", 1), ("o", "m", 0)]), "\"Only if\" needs an event.");
    }

    #[test]
    fn a_play_a_sound_node_is_read_back_checked_and_says_what_it_lacks() {
        let made = node("s", 0, json!({ "kind": "playsound", "sound": CAM.to_uppercase(), "speakers": [format!(" {} ", CAM.to_uppercase())] }));
        let mut r = rule(vec![event("a"), made], &[("a", "s", 0)]);
        assert_eq!(r.tidy_and_check(), Ok(()));
        let written = serde_json::to_value(&r.nodes[1]).unwrap();
        assert_eq!((&written["kind"], &written["sound"], &written["speakers"]), (&json!("playsound"), &json!(CAM.to_lowercase()), &json!([CAM.to_lowercase()])));
        assert_eq!(serde_json::from_value::<Node>(written).unwrap(), r.nodes[1]);
        let many: Vec<String> = (0..17).map(|n| format!("c11c11cc-111c-cccc-1111-{n:012}")).collect();
        let refused = [
            (json!(["x"]), "The speaker of \"Play a sound\" is not valid."),
            (json!([""]), "The speaker of \"Play a sound\" is not valid."),
            (json!([CAM, CAM.to_uppercase()]), "A speaker of \"Play a sound\" is chosen twice."),
            (json!(many), "\"Play a sound\" plays on at most 16 speakers."),
        ];
        for (speakers, said) in refused {
            let mut r = rule(vec![event("a"), node("s", 0, json!({ "kind": "playsound", "sound": CAM, "speakers": speakers }))], &[("a", "s", 0)]);
            r.enabled = false;
            assert_eq!(r.tidy_and_check(), Err(said.to_string()));
        }
        for (body, said) in [(json!({ "kind": "playsound" }), "\"Play a sound\" needs a sound."), (json!({ "kind": "playsound", "sound": CAM }), "\"Play a sound\" needs a speaker.")] {
            let mut r = rule(vec![event("a"), node("s", 0, body)], &[("a", "s", 0)]);
            assert_eq!(r.tidy_and_check(), Err(said.to_string()));
            r.enabled = false;
            assert_eq!(r.tidy_and_check(), Ok(()), "{said}");
        }
    }

    #[test]
    fn what_is_not_chosen_yet_is_kept_in_a_rule_that_is_off_and_asked_for_when_it_is_switched_on() {
        let who = json!({ "users": ["S-1-2"] });
        let cases = [
            (json!({ "kind": "wall" }), "\"XVideo-Wall\" needs someone who sees it."),
            (json!({ "kind": "wall", "who": who }), "\"XVideo-Wall\" needs something to show."),
            (json!({ "kind": "wall", "who": who, "show": { "kind": "xview" } }), "\"XVideo-Wall\" needs a view."),
            (json!({ "kind": "wall", "who": who, "show": { "kind": "cameras" } }), "\"XVideo-Wall\" needs a camera."),
            (json!({ "kind": "bookmark" }), "\"Bookmark\" needs a camera."),
            (json!({ "kind": "bookmark", "camera": CAM, "header": " " }), "\"Bookmark\" needs a headline."),
            (json!({ "kind": "trigger" }), "\"Trigger event\" needs a user-defined event."),
            (json!({ "kind": "output", "on": true }), "\"Output\" needs an output."),
            (json!({ "kind": "record", "on": true }), "\"Record\" needs a camera."),
            (json!({ "kind": "point", "op": "up" }), "\"Data point\" needs a data point."),
        ];
        let mut all = vec![node("a", 0, json!({ "kind": "event" })), node("c", 0, json!({ "kind": "compare", "is": "above", "value": 1 }))];
        for (n, (body, said)) in cases.into_iter().enumerate() {
            let mut r = rule(vec![event("a"), node("x", 0, body.clone())], &[("a", "x", 0)]);
            assert_eq!(r.tidy_and_check(), Err(said.to_string()));
            r.enabled = false;
            assert_eq!(r.tidy_and_check(), Ok(()), "{said}");
            all.push(node(&format!("x{n}"), 0, body));
        }
        // All of them at once, beside an event and a data point not chosen either.
        let mut draft = rule(all, &[]);
        draft.enabled = false;
        assert_eq!(draft.tidy_and_check(), Ok(()));
        let mut compared = through(json!({ "kind": "only" }));
        compared.nodes.push(node("c", 0, json!({ "kind": "compare", "is": "above", "value": 1 })));
        compared.wires.push(Wire { from: "c".into(), to: "n".into(), slot: 1 });
        assert_eq!(compared.tidy_and_check(), Err("\"Compare\" needs a data point.".to_string()));
    }

    #[test]
    fn all_within_fires_for_its_inputs_in_any_order_and_then_forgets_them() {
        let r = joined(json!({ "kind": "all", "within": 10 }));
        for (first, second) in [("a", "b"), ("b", "a")] {
            let mut memory = Memory::default();
            let waiting = memory.fire(&r, first, at(0)).unwrap();
            assert!(waiting.actions.is_empty());
            assert_eq!(waiting.stops, vec![Stop { node: "j".into(), said: "Waiting at \"All within 10 s\" for Event".into() }]);
            let fired = memory.fire(&r, second, at(10)).unwrap();
            assert_eq!((fired.actions, fired.passed, fired.stops), (vec!["m".to_string()], vec![second.to_string(), "j".into(), "m".into()], vec![]));
            assert!(acts(&mut memory, &r, first, 11).is_empty(), "what fired it does not count again");
        }
    }

    #[test]
    fn all_within_does_not_fire_for_inputs_too_far_apart() {
        let r = joined(json!({ "kind": "all", "within": 10 }));
        let mut memory = Memory::default();
        assert!(acts(&mut memory, &r, "a", 0).is_empty());
        assert!(acts(&mut memory, &r, "b", 11).is_empty());
        assert_eq!(acts(&mut memory, &r, "a", 12), ["m"], "the later one still counts");
    }

    #[test]
    fn in_order_fires_only_for_its_inputs_in_the_order_of_their_slots_and_in_time() {
        let r = joined(json!({ "kind": "order", "within": 10 }));
        let mut memory = Memory::default();
        assert!(acts(&mut memory, &r, "a", 0).is_empty());
        assert_eq!(acts(&mut memory, &r, "b", 10), ["m"]);
        let wrong = memory.fire(&r, "b", at(11)).unwrap();
        assert_eq!(wrong.stops[0].said, "Stopped at \"In order within 10 s\": an event came out of order");
        assert!(acts(&mut memory, &r, "a", 12).is_empty());
        let late = memory.fire(&r, "b", at(23)).unwrap();
        assert_eq!((late.actions.len(), late.stops[0].said.as_str()), (0, "Stopped at \"In order within 10 s\": an event came too late"));
        assert!(acts(&mut memory, &r, "b", 24).is_empty(), "it starts anew");
    }

    /// One event that fires all of `nodes`, in that order: what runs, and whether a row would say a run stopped.
    fn together(memory: &mut Memory, rule: &Rule, nodes: &[&str], second: i64) -> (usize, bool) {
        let moment = Moment { event: new_event(), ..at(second) };
        let mut runs: Vec<Run> = nodes.iter().map(|n| memory.fire(rule, n, moment).unwrap()).collect();
        runs.iter_mut().for_each(|run| memory.take_back(run));
        let acted = runs.iter().filter(|r| !r.actions.is_empty()).count();
        (acted, runs.iter().any(|r| r.stops.iter().any(|s| s.said.starts_with("Stopped"))))
    }

    #[test]
    fn one_event_fills_one_input_of_a_join_and_does_not_begin_the_next_round() {
        for kind in ["all", "order"] {
            let r = joined(json!({ "kind": kind, "within": 10 }));
            for nodes in [["a", "b"], ["b", "a"]] {
                let mut memory = Memory::default();
                let seen: Vec<_> = (0..4).map(|second| together(&mut memory, &r, &nodes, second)).collect();
                assert_eq!(seen, [(0, false), (1, false), (0, false), (1, false)], "{kind} {nodes:?}");
            }
            // One node wired to both inputs.
            let r = rule(vec![event("a"), node("j", 0, json!({ "kind": kind, "within": 10 })), mark("m", 0)], &[("a", "j", 0), ("a", "j", 1), ("j", "m", 0)]);
            let mut memory = Memory::default();
            let seen: Vec<_> = (0..4).map(|second| together(&mut memory, &r, &["a"], second)).collect();
            assert_eq!(seen, [(0, false), (1, false), (0, false), (1, false)], "{kind}");
        }
    }

    #[test]
    fn nodes_whose_sources_overlap_give_the_same_in_either_order() {
        // "a" hears two cameras, "b" only the first of them.
        for kind in ["all", "order"] {
            let r = joined(json!({ "kind": kind, "within": 100 }));
            for both in [["a", "b"], ["b", "a"]] {
                let mut memory = Memory::default();
                let first = together(&mut memory, &r, &both, 0).0;
                let other = together(&mut memory, &r, &["a"], 1).0;
                let again = together(&mut memory, &r, &both, 2).0;
                assert_eq!((first, other, again), (0, 0, 1), "{kind} {both:?}");
            }
        }
    }

    #[test]
    fn an_event_that_comes_later_through_a_wait_fills_no_second_input() {
        let r = rule(
            vec![event("a"), event("b"), node("w", 0, json!({ "kind": "wait", "for": 5 })), node("j", 0, json!({ "kind": "all", "within": 10 })), mark("m", 0)],
            &[("a", "j", 0), ("b", "w", 0), ("w", "j", 1), ("j", "m", 0)],
        );
        let mut memory = Memory::default();
        together(&mut memory, &r, &["a", "b"], 0);
        assert!(memory.time_passed(&r, at(5)).iter().all(|run| run.actions.is_empty()));
    }

    #[test]
    fn a_clock_set_back_does_not_keep_once_in_waits_and_the_pause_for_longer() {
        let r = through(json!({ "kind": "once", "in": 30 }));
        let mut memory = Memory::default();
        assert_eq!(acts(&mut memory, &r, "a", 1000), ["m"]);
        // A little out of order is no clock that was set back.
        assert!(acts(&mut memory, &r, "a", 998).is_empty());
        assert!(acts(&mut memory, &r, "a", 100).is_empty(), "set back: still 30 s to go, not 930");
        assert_eq!(acts(&mut memory, &r, "a", 130), ["m"]);
        let waits = through(json!({ "kind": "wait", "for": 5 }));
        let mut memory = Memory::default();
        memory.fire(&waits, "a", at(1000)).unwrap();
        assert!(memory.time_passed(&waits, at(100)).is_empty());
        assert_eq!(memory.next_due(), Some(105_000));
        let mut memory = Memory::default();
        for _ in 0..=ACTS_AT_MOST {
            memory.may_act(1_000_000);
        }
        assert_eq!(memory.may_act(100_000), Storm::Dropped);
        assert_eq!(memory.may_act(160_000), Storm::Act);
    }

    #[test]
    fn once_in_lets_one_pass_and_blocks_until_its_time_is_over() {
        let r = through(json!({ "kind": "once", "in": 30 }));
        let mut memory = Memory::default();
        assert_eq!(acts(&mut memory, &r, "a", 0), ["m"]);
        let held = memory.fire(&r, "a", at(29)).unwrap();
        assert_eq!((held.actions.len(), held.stops), (0, vec![Stop { node: "n".into(), said: "Stopped at \"Once in 30 s\"".into() }]));
        assert_eq!(acts(&mut memory, &r, "a", 30), ["m"]);
    }

    #[test]
    fn wait_passes_an_event_on_when_its_time_is_over() {
        let r = through(json!({ "kind": "wait", "for": 5 }));
        let mut memory = Memory::default();
        let first = memory.fire(&r, "a", at(0)).unwrap();
        assert_eq!((first.actions.len(), first.waiting), (0, vec![Waits { node: "n".into(), due: 5000, id: 0, picks: Default::default(), event: first.event }]));
        memory.fire(&r, "a", at(2)).unwrap();
        assert_eq!(memory.next_due(), Some(5000));
        assert!(memory.time_passed(&r, at(4)).is_empty());
        let due = memory.time_passed(&r, at(5));
        assert_eq!(due.len(), 1);
        assert_eq!((due[0].from.as_str(), due[0].actions.clone()), ("n", vec!["m".to_string()]));
        assert_eq!(memory.time_passed(&r, at(100)).len(), 1);
        assert_eq!(memory.next_due(), None);
    }

    #[test]
    fn quiet_for_passes_the_last_event_on_once_none_came_for_its_time() {
        let r = rule(vec![node("h", 0, json!({ "kind": "hook" })), node("q", 0, json!({ "kind": "quiet", "for": 5 })), mark("m", 0)], &[("h", "q", 0), ("q", "m", 0)]);
        let pick = |v: &str| vec![("t".to_string(), Some(v.to_string()))];
        let mut memory = Memory::default();
        for (second, value) in [(0, "1"), (3, "2"), (6, "3")] {
            assert!(memory.time_passed(&r, at(second)).is_empty());
            let run = memory.fire(&r, "h", Moment { picks: &pick(value), ..at(second) }).unwrap();
            assert_eq!((run.actions.len(), run.waiting.len(), run.stops.len(), run.replaced.len()), (0, 1, 0, usize::from(second > 0)));
        }
        assert_eq!((memory.waiting.len(), memory.next_due()), (1, Some(11_000)));
        assert!(memory.time_passed(&r, at(10)).is_empty());
        let runs = memory.time_passed(&r, at(11));
        assert_eq!(runs.iter().map(|run| (run.actions.len(), run.picks.to_vec())).collect::<Vec<_>>(), [(1, pick("3"))]);
        // An event that comes when the time is over, before the clock looked, takes nothing away.
        memory.fire(&r, "h", at(20)).unwrap();
        memory.fire(&r, "h", at(25)).unwrap();
        assert_eq!(memory.time_passed(&r, at(25)).len(), 1);
        assert_eq!(memory.time_passed(&r, at(30)).len(), 1);
    }

    #[test]
    fn wait_holds_no_more_events_than_its_limit() {
        let r = through(json!({ "kind": "wait", "for": 5 }));
        let mut memory = Memory::default();
        for _ in 0..WAITING_AT_MOST {
            memory.fire(&r, "a", at(0)).unwrap();
        }
        let over = memory.fire(&r, "a", at(0)).unwrap();
        assert_eq!((over.waiting.len(), over.stops.len(), memory.waiting.len()), (0, 1, WAITING_AT_MOST));
    }

    #[test]
    fn only_if_passes_while_its_schedule_is_true_also_over_midnight_and_by_weekday() {
        // Friday nights: from Friday 22:00 to Saturday 06:00.
        let r = rule(vec![event("a"), night("s", &[5]), node("o", 0, json!({ "kind": "only" })), mark("m", 0)], &[("a", "o", 0), ("s", "o", 1), ("o", "m", 0)]);
        let passes = |weekday: u8, hour: u16| !Memory::default().fire(&r, "a", Moment { at: 0, weekday, minute: hour * 60, points: &NONE, picks: &[], certificates: None, event: 0 }).unwrap().actions.is_empty();
        assert!(passes(5, 22) && passes(5, 23) && passes(6, 0) && passes(6, 5));
        assert!(!passes(5, 21) && !passes(5, 5) && !passes(6, 6) && !passes(6, 22) && !passes(4, 23));
        let held = Memory::default().fire(&r, "a", at(0)).unwrap();
        assert_eq!(held.stops, vec![Stop { node: "o".into(), said: "Stopped at \"Only if\": Schedule 22:00 to 06:00 was false".into() }]);
        // Monday morning after a Sunday night, and equal times for all day.
        assert!(holds("22:00", "06:00", &[7], Moment { at: 0, weekday: 1, minute: 0, points: &NONE, picks: &[], certificates: None, event: 0 }));
        assert!(holds("08:00", "08:00", &[1], at(0)) && !holds("08:00", "08:00", &[2], at(0)));
    }

    #[test]
    fn any_of_passes_each_of_its_inputs() {
        let r = joined(json!({ "kind": "any" }));
        let mut memory = Memory::default();
        assert_eq!(acts(&mut memory, &r, "a", 0), ["m"]);
        assert_eq!(acts(&mut memory, &r, "b", 0), ["m"]);
    }

    #[test]
    fn an_event_follows_every_branch_and_its_actions_go_from_the_top_down() {
        let r = rule(vec![event("a"), mark("low", 200), mark("high", 100)], &[("a", "low", 0), ("a", "high", 0)]);
        let run = Memory::default().fire(&r, "a", at(0)).unwrap();
        assert_eq!(run.actions, ["high", "low"]);
        assert_eq!(run.passed, ["a", "high", "low"]);
        assert!(Memory::default().fire(&r, "low", at(0)).is_none(), "only an event node is fired");
    }

    #[test]
    fn a_circle_in_a_rule_never_checked_ends() {
        let r = rule(vec![event("a"), node("p", 0, json!({ "kind": "any" })), node("q", 0, json!({ "kind": "any" }))], &[("a", "p", 0), ("p", "q", 0), ("q", "p", 1)]);
        assert_eq!(Memory::default().fire(&r, "a", at(0)).unwrap().passed, ["a", "p", "q"]);
    }

    #[test]
    fn at_most_sixty_runs_of_a_rule_act_within_a_minute_and_the_first_dropped_one_is_told() {
        let mut memory = Memory::default();
        for n in 0..60 {
            assert_eq!(memory.may_act(n), Storm::Act);
        }
        assert_eq!(memory.paused(99), None);
        assert_eq!(memory.may_act(100), Storm::TooMany);
        assert_eq!(memory.may_act(101), Storm::Dropped);
        assert_eq!((memory.paused(60_099), memory.paused(60_100)), (Some(60_100), None));
        assert_eq!(memory.may_act(60_099), Storm::Dropped);
        assert_eq!(memory.may_act(60_100), Storm::Act);
    }

    #[test]
    fn the_status_says_what_every_node_remembers() {
        let r = rule(
            vec![event("a"), event("b"), night("s", &[]), node("j", 0, json!({ "kind": "all", "within": 10 })), node("c", 0, json!({ "kind": "once", "in": 30 })), node("w", 0, json!({ "kind": "wait", "for": 5 }))],
            &[("a", "j", 0), ("b", "j", 1), ("a", "c", 0), ("a", "w", 0)],
        );
        let mut memory = Memory::default();
        memory.fire(&r, "a", at(1)).unwrap();
        let of = |memory: &Memory, second: i64| serde_json::to_value(memory.status(&r, at(second))).unwrap();
        assert_eq!(
            of(&memory, 2),
            json!([
                { "node": "s", "on": false },
                { "node": "j", "inputs": [{ "slot": 0, "seen": 1000 }, { "slot": 1, "seen": null }] },
                { "node": "c", "until": 31000 },
                { "node": "w", "waiting": 1, "next": 6000 },
            ])
        );
        memory.time_passed(&r, at(40));
        assert_eq!(
            of(&memory, 40),
            json!([
                { "node": "s", "on": false },
                { "node": "j", "inputs": [{ "slot": 0, "seen": null }, { "slot": 1, "seen": null }] },
                { "node": "c", "until": null },
                { "node": "w", "waiting": 0, "next": null },
            ])
        );
        assert!(memory.seen.is_empty() && memory.blocked.is_empty(), "what ran out is forgotten");
    }

    #[test]
    fn a_data_point_action_counts_one_and_sets_nothing_when_no_number_is_given() {
        for (op, usual) in [("up", 1.0), ("down", 1.0), ("set", 0.0)] {
            let mut r = rule(vec![event("a"), node("p", 0, json!({ "kind": "point", "point": POINT.to_uppercase(), "op": op }))], &[("a", "p", 0)]);
            assert_eq!(r.tidy_and_check(), Ok(()));
            assert!(matches!(&r.nodes[1].kind, Kind::Point { point, value: Some(v), .. } if point == POINT && *v == usual), "{op}");
            assert_eq!(Memory::default().fire(&r, "a", at(0)).unwrap().actions, ["p"]);
        }
    }

    #[test]
    fn a_data_point_is_counted_up_down_and_set_within_its_limits() {
        let number = |op: Op, value: f64, old: f64| match applied(op, value, None, &Now::Number(old)) {
            Some(Now::Number(new)) => new,
            other => panic!("{other:?}"),
        };
        assert_eq!(number(Op::Up, 2.0, 5.0), 7.0);
        assert_eq!(number(Op::Down, 2.0, 5.0), 3.0);
        assert_eq!(number(Op::Set, 0.0, 5.0), 0.0);
        assert_eq!(number(Op::Up, VALUE_MOST, VALUE_MOST), VALUE_MOST);
        assert_eq!(number(Op::Down, VALUE_MOST, -5.0), -VALUE_MOST);
        assert_eq!(number(Op::Up, 1.0, f64::NAN), 1.0);
        assert_eq!(number(Op::Set, f64::NAN, 4.0), 4.0);
    }

    #[test]
    fn a_switch_is_switched_and_a_text_set_and_no_action_touches_a_point_of_another_kind() {
        let (on, off) = (Now::Switch(true), Now::Switch(false));
        assert_eq!((applied(Op::On, 1.0, None, &off), applied(Op::Off, 1.0, None, &on)), (Some(on.clone()), Some(off.clone())));
        assert_eq!((applied(Op::Toggle, 1.0, None, &off), applied(Op::Toggle, 1.0, None, &on)), (Some(on.clone()), Some(off.clone())));
        let text = Now::Text("shut".into());
        assert_eq!(applied(Op::Set, 0.0, Some("open"), &text), Some(Now::Text("open".into())));
        assert_eq!(applied(Op::Set, 0.0, Some(""), &text), Some(Now::Text(String::new())));
        for (op, set, old) in [(Op::Up, None, &on), (Op::Set, None, &on), (Op::Set, None, &text), (Op::Toggle, None, &text), (Op::On, None, &Now::Number(0.0)), (Op::Set, Some("x"), &Now::Number(0.0))] {
            assert_eq!(applied(op, 1.0, set, old), None, "{op:?} {old:?}");
        }
    }

    #[test]
    fn compare_takes_a_switch_as_on_or_off_and_a_text_exactly_and_knows_nothing_of_another_kind() {
        let id = Uuid::parse_str(POINT).unwrap();
        let held = |value: Now| HashMap::from([(id, value)]);
        let is = |values: &HashMap<Uuid, Now>, mut body: Value| {
            body["kind"] = json!("compare");
            body["point"] = json!(POINT);
            state(&node("c", 0, body).kind, Moment { points: values, ..at(0) })
        };
        let (on, open, five) = (held(Now::Switch(true)), held(Now::Text("Open".into())), held(Now::Number(5.0)));
        assert_eq!((is(&on, json!({ "is": "on" })), is(&on, json!({ "is": "off" }))), (Some(true), Some(false)));
        assert_eq!((is(&open, json!({ "is": "exactly", "text": "Open" })), is(&open, json!({ "is": "exactly", "text": "open" }))), (Some(true), Some(false)));
        assert_eq!((is(&five, json!({ "is": "on" })), is(&on, json!({ "is": "above", "value": 0 })), is(&five, json!({ "is": "exactly", "text": "5" }))), (None, None, None));
    }

    #[test]
    fn the_value_of_a_data_point_changes_node_is_named_like_a_picked_one() {
        let meter = node("m", 0, json!({ "kind": "changed", "point": UDE, "name": "power" }));
        let relay = |from: &str| node("w", 90, json!({ "kind": "point", "point": POINT, "op": "set", "from": from }));
        let wired = |from: &str| rule(vec![meter.clone(), relay(from)], &[("m", "w", 0)]);
        let mut good = wired("power");
        assert_eq!((good.tidy_and_check(), good.pick_names()), (Ok(()), vec!["power"]));
        assert_eq!(wired("other").tidy_and_check(), Err("\"Data point\" uses “other”, which no \"HTTP request arrives\" or \"Data point changes\" node of this rule picks.".to_string()));
        assert_eq!(wired("").tidy_and_check(), Err("\"Data point\" needs a picked value.".to_string()));
    }

    #[test]
    fn a_metadata_node_starts_a_rule_and_gives_the_values_it_picks() {
        let seen = node("m", 0, json!({ "kind": "metadata", "device": CAM, "picks": [{ "name": "plate", "path": "@ObjectId" }] }));
        let relay = |from: &str| node("w", 90, json!({ "kind": "point", "point": POINT, "op": "set", "from": from }));
        let wired = |from: &str| rule(vec![seen.clone(), relay(from)], &[("m", "w", 0)]);
        let mut good = wired("plate");
        assert_eq!((good.tidy_and_check(), good.pick_names()), (Ok(()), vec!["plate"]));
        assert_eq!(wired("other").tidy_and_check(), Err("\"Data point\" uses “other”, which no \"HTTP request arrives\" or \"Metadata arrives\" node of this rule picks.".to_string()));
        assert_eq!(acts(&mut Memory::default(), &good, "m", 0), ["w"]);
        let mut draft = rule(vec![node("m", 0, json!({ "kind": "metadata" })), mark("b", 0)], &[("m", "b", 0)]);
        assert_eq!(draft.tidy_and_check(), Err("\"Metadata arrives\" needs a metadata device.".to_string()));
    }

    #[test]
    fn compare_takes_a_picked_value_as_a_number_a_text_or_missing() {
        let picks = vec![("t".to_string(), Some("21.5".to_string())), ("s".to_string(), Some("Open".to_string())), ("m".to_string(), None)];
        let is = |mut body: Value| {
            body["kind"] = json!("compare");
            state(&node("c", 0, body).kind, Moment { picks: &picks, ..at(0) }) == Some(true)
        };
        assert!(is(json!({ "pick": "t", "is": "above", "value": 21 })) && !is(json!({ "pick": "t", "is": "below", "value": 21 })));
        assert!(is(json!({ "pick": "s", "is": "exactly", "text": "Open" })) && !is(json!({ "pick": "s", "is": "exactly", "text": "open" })));
        assert!(!is(json!({ "pick": "s", "is": "atmost", "value": 1 })) && !is(json!({ "pick": "m", "is": "below", "value": 1 })) && !is(json!({ "pick": "m", "is": "exactly", "text": "" })));
        assert!(is(json!({ "pick": "m", "is": "missing" })) && is(json!({ "pick": "other", "is": "missing" })) && !is(json!({ "pick": "t", "is": "missing" })));

        let check = |body: Value| rule(vec![node("c", 0, body)], &[]).tidy_and_check();
        for body in [json!({ "kind": "compare", "pick": "t", "is": "on" }), json!({ "kind": "compare", "point": POINT, "is": "missing" }), json!({ "kind": "compare", "pick": "a b", "is": "missing" }), json!({ "kind": "point", "point": POINT, "op": "set", "from": "source" })] {
            let mut r = rule(vec![node("c", 0, body.clone())], &[]);
            r.enabled = false;
            assert!(r.tidy_and_check().is_err(), "{body}");
        }
        assert!(check(json!({ "kind": "compare", "pick": "t", "is": "missing" })).is_err(), "a rule that is on needs an action");

        let hook = |picks: Value| node("h", 0, json!({ "kind": "hook", "picks": picks }));
        let mut on = rule(vec![hook(json!([{ "name": "t", "from": "text" }])), node("p", 0, json!({ "kind": "point", "point": POINT, "op": "set", "from": "u" }))], &[("h", "p", 0)]);
        assert_eq!(on.tidy_and_check(), Err("\"Data point\" uses “u”, which no \"HTTP request arrives\" node of this rule picks.".to_string()));
    }

    #[test]
    fn a_health_node_gives_its_four_values_to_a_rule_that_is_on_and_takes_no_field_it_does_not_know() {
        let health = || node("h", 0, json!({ "kind": "health", "what": "camera", "sources": [{ "type": "cameraGroups", "id": CAM }] }));
        for name in ["state", "count", "names", "first"] {
            let mut on = rule(vec![health(), node("p", 0, json!({ "kind": "point", "point": POINT, "op": "set", "from": name }))], &[("h", "p", 0)]);
            assert_eq!(on.tidy_and_check(), Ok(()), "{name}");
        }
        let mut wrong = rule(vec![health(), node("p", 0, json!({ "kind": "point", "point": POINT, "op": "set", "from": "u" }))], &[("h", "p", 0)]);
        assert_eq!(wrong.tidy_and_check(), Err("\"Data point\" uses “u”, which no \"HTTP request arrives\" or \"System health\" node of this rule picks.".to_string()));
        for body in [json!({ "kind": "health", "what": "camera", "extra": 1 }), json!({ "kind": "health", "what": "camera", "sources": [{ "type": "cameras", "name": "x" }] }), json!({ "kind": "health" })] {
            let mut body = body;
            (body["id"], body["x"], body["y"]) = (json!("h"), json!(0), json!(0));
            assert!(serde_json::from_value::<Node>(body.clone()).is_err(), "{body}");
        }
    }

    #[test]
    fn a_data_point_takes_a_picked_value_of_its_kind_only() {
        assert_eq!(set_from(&Now::Number(0.0), " -2.5 "), Ok(Now::Number(-2.5)));
        for bad in ["", "2,5", "nan", "inf", "five"] {
            assert_eq!(set_from(&Now::Number(0.0), bad), Err("is not a number"), "{bad}");
        }
        for (text, on) in [("ON", true), ("true", true), ("1", true), ("Off", false), ("false", false), ("0", false)] {
            assert_eq!(set_from(&Now::Switch(!on), text), Ok(Now::Switch(on)), "{text}");
        }
        assert_eq!(set_from(&Now::Switch(true), "yes"), Err("is not on or off"));
        assert_eq!(set_from(&Now::Text(String::new()), "any"), Ok(Now::Text("any".into())));
    }

    #[test]
    fn a_button_starts_a_rule_and_takes_no_input() {
        let mut r = rule(vec![node("b", 0, json!({ "kind": "button" })), event("a"), node("j", 0, json!({ "kind": "any" })), mark("m", 0)], &[("b", "j", 0), ("a", "j", 1), ("j", "m", 0)]);
        assert_eq!(r.tidy_and_check(), Ok(()));
        let mut memory = Memory::default();
        assert_eq!(acts(&mut memory, &r, "b", 0), ["m"]);
        assert_eq!(memory.pretend(&r, "b", at(1)).unwrap().actions, ["m"]);
        r.wires.push(Wire { from: "a".into(), to: "b".into(), slot: 0 });
        assert_eq!(r.tidy_and_check(), Err("\"Button\" has no such input.".to_string()));
    }

    #[test]
    fn a_wait_keeps_the_picked_values_of_its_run() {
        let r = rule(vec![node("h", 0, json!({ "kind": "hook" })), node("w", 0, json!({ "kind": "wait", "for": 5 })), mark("m", 0)], &[("h", "w", 0), ("w", "m", 0)]);
        let picks = vec![("t".to_string(), Some("1".to_string()))];
        let mut memory = Memory::default();
        memory.fire(&r, "h", Moment { picks: &picks, ..at(0) }).unwrap();
        let runs = memory.time_passed(&r, at(10));
        assert_eq!(runs.iter().map(|run| run.picks.to_vec()).collect::<Vec<_>>(), [picks]);
    }

    #[test]
    fn after_all_within_and_in_order_the_values_are_those_of_the_event_that_completed_it() {
        let picks = vec![("t".to_string(), Some("1".to_string()))];
        for join in [json!({ "kind": "all", "within": 10 }), json!({ "kind": "order", "within": 10 })] {
            let r = rule(vec![node("h", 0, json!({ "kind": "hook" })), event("a"), node("j", 0, join), mark("m", 0)], &[("h", "j", 0), ("a", "j", 1), ("j", "m", 0)]);
            let mut memory = Memory::default();
            memory.fire(&r, "h", Moment { picks: &picks, ..at(0) }).unwrap();
            let run = memory.fire(&r, "a", at(1)).unwrap();
            assert_eq!((run.actions.len(), run.picks.len()), (1, 0), "completed by an event without values");
        }
        let r = rule(vec![event("a"), node("h", 0, json!({ "kind": "hook" })), node("j", 0, json!({ "kind": "all", "within": 10 })), mark("m", 0)], &[("a", "j", 0), ("h", "j", 1), ("j", "m", 0)]);
        let mut memory = Memory::default();
        memory.fire(&r, "a", at(0)).unwrap();
        assert_eq!(memory.fire(&r, "h", Moment { picks: &picks, ..at(1) }).unwrap().picks.to_vec(), picks);
    }

    #[test]
    fn what_a_rule_asks_of_a_data_point_fits_the_kind_of_the_point_that_exists() {
        let id = Uuid::parse_str(POINT).unwrap();
        let check = |value: Option<Now>, body: Value| {
            let mut r = rule(vec![event("a"), node("p", 0, body)], &[]);
            r.enabled = false;
            r.tidy_and_check().unwrap();
            r.fits(&value.map(|v| (id, Shape { kind: v.kind(), name: "P".into(), source: false, writable: false })).into_iter().collect())
        };
        let act = |op: &str| json!({ "kind": "point", "point": POINT, "op": op });
        let set_text = json!({ "kind": "point", "point": POINT, "op": "set", "text": "a" });
        let compare = |is: &str| json!({ "kind": "compare", "point": POINT, "is": is, "value": 1 });
        let (number, switch, text) = (Now::Number(0.0), Now::Switch(false), Now::Text(String::new()));
        for (value, body) in [(&number, act("up")), (&number, act("set")), (&switch, act("on")), (&switch, act("off")), (&switch, act("toggle")), (&text, set_text.clone()), (&number, compare("above")), (&switch, compare("on")), (&text, compare("exactly"))] {
            assert_eq!(check(Some(value.clone()), body.clone()), Ok(()), "{body}");
        }
        let said = |value: &Now, body: Value| check(Some(value.clone()), body).unwrap_err();
        assert_eq!(said(&number, act("toggle")), "The data point of \"Data point\" is a number: it is counted up, down or set to a number.");
        assert_eq!(said(&switch, act("up")), "The data point of \"Data point\" is on or off: it is switched on, off or over.");
        assert_eq!(said(&text, act("set")), "The data point of \"Data point\" is a text: it is set to a text.");
        assert_eq!(said(&number, set_text.clone()), "The data point of \"Data point\" is a number: it is counted up, down or set to a number.");
        assert_eq!(said(&number, compare("on")), "The data point of \"Compare\" is a number: it is compared with a number.");
        assert_eq!(said(&switch, compare("equal")), "The data point of \"Compare\" is on or off: it is compared with on or off.");
        assert_eq!(said(&text, compare("off")), "The data point of \"Compare\" is a text: it is compared with a text.");
        // A point that does not exist is not judged.
        assert_eq!(check(None, act("toggle")), Ok(()));
    }

    #[test]
    fn a_point_that_holds_a_position_is_only_written_from_an_input_for_each_field() {
        let id = Uuid::parse_str(POINT).unwrap();
        let number = Uuid::new_v4();
        let shape = |kind, name: &str| Shape { kind, name: name.into(), source: false, writable: false };
        let points = HashMap::from([(id, shape(PointKind::Object(&crate::points::POSITION), "Drone")), (number, shape(PointKind::Number, "Alt"))]);
        let check = |body: Value| {
            let mut r = rule(vec![event("a"), node("p", 0, body)], &[]);
            r.enabled = false;
            r.tidy_and_check().and_then(|()| r.fits(&points))
        };
        let set = |fields: Value| json!({ "kind": "point", "point": POINT, "op": "set", "fields": fields });
        assert_eq!(check(set(json!([{ "from": "lat" }, { "point": number.to_string() }]))), Ok(()));
        assert_eq!(check(set(json!([{ "value": 1 }, { "value": 2 }]))), Ok(()));
        let one_each = Err("The data point of \"Data point\" is a position: it is set from one input for each of its fields.".to_string());
        assert_eq!(check(set(json!([{ "value": 1 }]))), one_each);
        assert_eq!(check(json!({ "kind": "point", "point": POINT, "op": "set", "value": 1 })), one_each);
        assert_eq!(check(json!({ "kind": "point", "point": POINT, "op": "up" })), one_each);
        assert_eq!(check(set(json!([{ "value": 1, "from": "x" }, { "value": 1 }]))), Err("Each input of \"Data point\" is a picked value, a data point or a number.".to_string()));
        // An input that is not chosen yet is kept in a rule that is off, and named when it is switched on.
        for draft in [json!([{}, { "value": 1 }]), json!([{ "from": "" }, { "value": 1 }])] {
            assert_eq!(check(set(draft.clone())), Ok(()), "{draft}");
            let mut r = rule(vec![event("a"), node("p", 0, set(draft.clone()))], &[]);
            assert_eq!(r.tidy_and_check().and_then(|()| r.completeness()), Err("\"Data point\" needs an input for each field.".to_string()), "{draft}");
        }
        assert_eq!(check(set(json!([{ "point": POINT }, { "value": 1 }]))), Err("An input of \"Data point\" takes a number data point, and “Drone” is none.".to_string()));
        assert!(check(json!({ "kind": "point", "point": POINT, "op": "up", "fields": [{ "value": 1 }, { "value": 1 }] })).is_err());
        assert!(check(json!({ "kind": "point", "point": number.to_string(), "op": "set", "fields": [{ "value": 1 }, { "value": 1 }] })).is_err());
        let refused = Err("“Drone” is a position. It is shown on a geographic map as a moving item.".to_string());
        assert_eq!(check(json!({ "kind": "compare", "point": POINT, "is": "above", "value": 1 })), refused);
        assert_eq!(check(json!({ "kind": "changed", "point": POINT })), refused);
    }

    #[test]
    fn a_data_point_changes_node_starts_a_rule_and_asks_what_fits_its_point() {
        let id = Uuid::parse_str(POINT).unwrap();
        let waits = |on: &str| json!({ "kind": "changed", "point": POINT, "on": on });
        let read = node("w", 0, json!({ "kind": "changed", "point": POINT }));
        assert!(matches!(&read.kind, Kind::Changed { on: Edge::Value, name, .. } if name == "value"));
        assert_eq!(serde_json::to_value(&read).unwrap()["on"], "value");
        let built = rule(vec![node("w", 0, waits("on")), mark("m", 90)], &[("w", "m", 0)]);
        let mut good = built.clone();
        assert_eq!((good.tidy_and_check(), good.pick_names()), (Ok(()), vec!["value"]));
        assert_eq!(acts(&mut Memory::default(), &good, "w", 0), ["m"]);
        let mut empty = rule(vec![node("w", 0, json!({ "kind": "changed" })), mark("m", 90)], &[("w", "m", 0)]);
        assert_eq!(empty.tidy_and_check(), Err("\"Data point changes\" needs a data point.".to_string()));
        let fits = |on: &str, kind, source| rule(vec![node("w", 0, waits(on))], &[]).fits(&HashMap::from([(id, Shape { kind, name: "P".into(), source, writable: false })]));
        assert_eq!((fits("value", PointKind::Text, false), fits("on", PointKind::Switch, false), fits("lost", PointKind::Number, true)), (Ok(()), Ok(()), Ok(())));
        assert_eq!(fits("off", PointKind::Number, false), Err("The data point of \"Data point changes\" is a number: it is waited for to go on or off.".to_string()));
        assert_eq!(fits("back", PointKind::Switch, false), Err("The data point of \"Data point changes\" belongs to no connector: its value is always current.".to_string()));
        let write = rule(vec![node("p", 0, json!({ "kind": "point", "point": POINT, "op": "set", "from": "x" }))], &[]);
        let of_a_device = |writable| write.fits(&HashMap::from([(id, Shape { kind: PointKind::Number, name: "P".into(), source: true, writable })]));
        assert_eq!(of_a_device(false), Err("The data point of \"Data point\" belongs to a connector and is only read.".to_string()));
        // A value of a device that rules may write is written as one of our own.
        assert_eq!(of_a_device(true), Ok(()));
        // What it writes and waits for itself would never end; over two rules it is found too.
        let counts = |point: &str| node("p", 90, json!({ "kind": "point", "point": point, "op": "up" }));
        let mut own = rule(vec![node("w", 0, waits("value")), counts(POINT)], &[("w", "p", 0)]);
        assert_eq!(own.tidy_and_check(), Err("\"Data point\" changes a data point this rule waits for, so it would never end.".to_string()));
        let mut lost = rule(vec![node("w", 0, waits("lost")), counts(POINT)], &[("w", "p", 0)]);
        assert_eq!(lost.tidy_and_check(), Ok(()));
        let first = rule(vec![node("w", 0, waits("value")), counts(UDE)], &[("w", "p", 0)]);
        let second = rule(vec![node("w", 0, json!({ "kind": "changed", "point": UDE })), counts(POINT)], &[("w", "p", 0)]);
        assert_eq!(second.loop_through(&[&first], &Topics::default()).map(|r| r.id), Some(first.id));
    }

    #[test]
    fn a_text_of_a_node_is_one_line_of_at_most_200_characters_and_only_what_is_used_is_kept() {
        let tidied = |body: Value| {
            let mut r = rule(vec![event("a"), node("p", 0, body)], &[]);
            r.enabled = false;
            r.tidy_and_check().map(|()| serde_json::to_value(&r.nodes[1]).unwrap())
        };
        let kept = tidied(json!({ "kind": "point", "point": POINT, "op": "set", "text": " open ", "value": 3 })).unwrap();
        assert_eq!((kept["text"].as_str(), kept.get("value")), (Some("open"), None));
        let toggled = tidied(json!({ "kind": "point", "point": POINT, "op": "toggle", "text": "x", "value": 3 })).unwrap();
        assert_eq!((toggled.get("text"), toggled.get("value")), (None, None));
        let switched = tidied(json!({ "kind": "compare", "point": POINT, "is": "on", "value": 3 })).unwrap();
        assert_eq!(switched.get("value"), None);
        for body in [json!({ "kind": "point", "point": POINT, "op": "set" }), json!({ "kind": "compare", "point": POINT, "is": "exactly" })] {
            let long = "x".repeat(201);
            for bad in [long.as_str(), "a\nb"] {
                let mut body = body.clone();
                body["text"] = json!(bad);
                assert!(tidied(body).unwrap_err().ends_with("is at most 200 characters, on one line."), "{bad}");
            }
        }
        assert_eq!(tidied(json!({ "kind": "compare", "point": POINT, "is": "above" })), Err("\"Compare\" needs a number.".to_string()));
    }

    #[test]
    fn compare_holds_a_data_point_against_its_number() {
        let values = HashMap::from([(Uuid::parse_str(POINT).unwrap(), Now::Number(5.0))]);
        let now = Moment { points: &values, ..at(0) };
        let is = |relation: &str, number: f64| state(&node("c", 0, json!({ "kind": "compare", "point": POINT, "is": relation, "value": number })).kind, now);
        for (relation, below, same, above) in [("above", true, false, false), ("below", false, false, true), ("equal", false, true, false), ("atleast", true, true, false), ("atmost", false, true, true)] {
            assert_eq!((is(relation, 4.0), is(relation, 5.0), is(relation, 6.0)), (Some(below), Some(same), Some(above)), "{relation}");
        }
        assert_eq!(state(&node("c", 0, json!({ "kind": "compare", "point": UDE, "is": "equal", "value": 5.0 })).kind, now), None);
    }

    #[test]
    fn only_if_needs_its_data_point_and_its_schedule_both_true() {
        let compare = node("c", 0, json!({ "kind": "compare", "point": POINT, "is": "above", "value": 3, "label": "Gate alarms today" }));
        let r = rule(vec![event("a"), night("s", &[]), compare, node("o", 0, json!({ "kind": "only" })), mark("m", 0)], &[("a", "o", 0), ("s", "o", 1), ("c", "o", 2), ("o", "m", 0)]);
        let run = |value: Option<f64>, hour: u16| {
            let values: HashMap<Uuid, Now> = value.map(|v| (Uuid::parse_str(POINT).unwrap(), Now::Number(v))).into_iter().collect();
            let run = Memory::default().fire(&r, "a", Moment { at: 0, weekday: 1, minute: hour * 60, points: &values, picks: &[], certificates: None, event: 0 }).unwrap();
            (run.actions.len(), run.stops.first().map(|s| s.said.clone()))
        };
        let said = |why: &str| (0, Some(format!("Stopped at \"Only if\": {why}")));
        assert_eq!(run(Some(4.0), 23), (1, None));
        assert_eq!(run(Some(3.0), 23), said("Gate alarms today was false"));
        assert_eq!(run(None, 23), said("Gate alarms today is not known, its data point has no current value"));
        assert_eq!(run(Some(4.0), 12), said("Schedule 22:00 to 06:00 was false"));
    }

    /// A "Time" node that sets a data point to 0.
    fn reset(time: Value) -> Rule {
        rule(vec![node("t", 0, time), node("p", 0, json!({ "kind": "point", "point": POINT, "op": "set" }))], &[("t", "p", 0)])
    }

    /// Seconds after a full hour that is `minute` of a local day.
    fn clock(weekday: u8, minute: u16, second: i64) -> Moment<'static> {
        Moment { at: (i64::from(minute) * 60 + second) * 1000, weekday, minute, points: &NONE, picks: &[], certificates: None, event: 0 }
    }

    /// An address whose certificate ends so many days and an hour after the moment 0, or ended an hour and so many days
    /// before it (`days` below 0).
    fn certificate(name: &str, days: i64) -> Shown {
        let hour = if days < 0 { -3_600_000 } else { 3_600_000 };
        let not_after = DateTime::from_timestamp_millis(days * 86_400_000 + hour).unwrap();
        let info = crate::tls::Info { subject: String::new(), issuer: String::new(), names: vec![], not_before: DateTime::default(), not_after, fingerprint: String::new(), chain: 1 };
        Shown { names: vec![name.into()], address: "https://vms.example".into(), read: Some(Ok(info)) }
    }

    #[test]
    fn a_certificate_ends_within_the_days_or_is_over_or_cannot_be_read() {
        let asks = |within: u32, read: &[Shown]| state(&node("c", 0, json!({ "kind": "certificates", "within": within })).kind, Moment { certificates: Some(read), ..at(0) });
        let soon = [certificate("Management server", 12)];
        assert_eq!((asks(30, &soon), asks(12, &soon), asks(10, &soon)), (Some(true), Some(false), Some(false)));
        assert_eq!(asks(1, &[certificate("Old", -3)]), Some(true));
        let unreadable = Shown { names: vec!["Quiet".into()], address: "https://vms.example:8443".into(), read: Some(Err("Does not answer".into())) };
        assert_eq!(asks(1, std::slice::from_ref(&unreadable)), Some(true));
        let plain = Shown { names: vec!["Plain".into()], address: "http://vms.example".into(), read: None };
        assert_eq!(asks(365, &[plain]), Some(false));
        assert_eq!(state(&node("c", 0, json!({ "kind": "certificates" })).kind, at(0)), None, "nothing was read yet");
        let refused = |within: u32| rule(vec![node("c", 0, json!({ "kind": "certificates", "within": within })), event("a"), mark("m", 0)], &[("a", "m", 0)]).tidy_and_check();
        assert_eq!((refused(1), refused(365)), (Ok(()), Ok(())));
        for wrong in [0, 366] {
            assert_eq!(refused(wrong), Err("The days of \"A certificate ends\" are from 1 to 365.".to_string()));
        }
        assert!(matches!(node("c", 0, json!({ "kind": "certificates" })).kind, Kind::Certificates { within: 30 }));
    }

    #[test]
    fn only_if_a_certificate_ends_hands_on_the_list_and_the_least_days() {
        let r = rule(
            vec![event("a"), node("o", 0, json!({ "kind": "only" })), node("c", 0, json!({ "kind": "certificates", "within": 30 })), mark("m", 0)],
            &[("a", "o", 0), ("c", "o", 1), ("o", "m", 0)],
        );
        assert_eq!(r.pick_names(), ["certificates", "certificateDays"]);
        let run = |read: Option<&[Shown]>| Memory::default().fire(&r, "a", Moment { certificates: read, ..at(0) }).unwrap();
        let none = run(None);
        assert!(none.actions.is_empty() && none.picks.is_empty());
        assert_eq!(none.stops[0].said, "Stopped at \"Only if\": A certificate ends within 30 days is not known, the certificates were not read yet");
        assert!(run(Some(&[certificate("Far", 300)])).actions.is_empty());
        let read = [
            certificate("Recorder\nnorth", 12),
            certificate("Far", 300),
            Shown { names: vec!["Quiet".into()], address: "https://vms.example:8443".into(), read: Some(Err("Does not answer".into())) },
            certificate("Old", -3),
            Shown { address: String::new(), ..certificate("OpenXClient", 20) },
        ];
        let went = run(Some(&read));
        assert_eq!(went.actions, ["m"]);
        let list = "Old (https://vms.example): ended 3 days ago\nQuiet (https://vms.example:8443): could not be read\nRecorder north (https://vms.example): ends in 12 days\nOpenXClient: ends in 20 days";
        assert_eq!(went.picks.to_vec(), [("certificates".to_string(), Some(list.to_string())), ("certificateDays".to_string(), Some("-3".to_string()))]);
        assert_eq!(run(Some(&read[2..3])).picks[1].1.as_deref(), Some("unknown"));
    }

    #[test]
    fn a_time_node_and_an_action_are_a_complete_rule() {
        assert_eq!(reset(json!({ "kind": "time", "at": "00:00" })).tidy_and_check(), Ok(()));
    }

    #[test]
    fn every_hour_fires_once_in_its_minute_however_often_time_is_told() {
        let r = reset(json!({ "kind": "time", "every": 60 }));
        let mut memory = Memory::default();
        assert!(memory.time_passed(&r, clock(1, 359, 59)).is_empty());
        let runs = memory.time_passed(&r, clock(1, 360, 0));
        assert_eq!(runs.len(), 1);
        assert_eq!((runs[0].from.as_str(), runs[0].actions.clone()), ("t", vec!["p".to_string()]));
        assert!(memory.time_passed(&r, clock(1, 360, 20)).is_empty() && memory.time_passed(&r, clock(1, 360, 59)).is_empty());
        assert!(memory.time_passed(&r, clock(1, 361, 0)).is_empty());
        assert_eq!(memory.time_passed(&r, clock(1, 420, 5)).len(), 1);
        assert!(memory.fire(&r, "t", clock(1, 480, 0)).is_none(), "only the clock starts it");
    }

    #[test]
    fn three_and_59_seconds_are_taken_and_a_stored_time_node_without_seconds_still_loads() {
        for seconds in [3, 59] {
            assert_eq!(reset(json!({ "kind": "time", "seconds": seconds })).tidy_and_check(), Ok(()), "{seconds}");
        }
        let stored = reset(json!({ "kind": "time", "every": 5 }));
        assert!(matches!(stored.nodes[0].kind, Kind::Time { every: Some(5), seconds: None, .. }));
        assert_eq!(words(&reset(json!({ "kind": "time", "seconds": 5 })).nodes[0]), "Every 5 s");
    }

    #[test]
    fn seconds_fire_once_they_have_passed_and_are_not_made_up_for() {
        let r = reset(json!({ "kind": "time", "seconds": 5 }));
        let mut memory = Memory::default();
        memory.count_from(&r, clock(1, 360, 0).at);
        assert_eq!(memory.next_strike(&r), Some(clock(1, 360, 5).at));
        let mut fires = |second: i64| memory.time_passed(&r, clock(1, 360, second)).len();
        assert_eq!((fires(0), fires(4), fires(5), fires(5), fires(9), fires(10)), (0, 0, 1, 0, 0, 1));
        // Nobody called for a long time: one strike, and the next counts from it.
        assert_eq!((fires(40), fires(41), fires(44), fires(45)), (1, 0, 0, 1));
        // The clock is set back: it neither fires at once nor waits for the old time to come again.
        assert_eq!((fires(15), fires(19), fires(20)), (0, 0, 1));
    }

    #[test]
    fn a_time_node_of_seconds_that_nobody_started_counts_from_the_first_look() {
        let r = reset(json!({ "kind": "time", "seconds": 3 }));
        let mut memory = Memory::default();
        assert!(memory.time_passed(&r, clock(1, 360, 10)).is_empty() && memory.time_passed(&r, clock(1, 360, 12)).is_empty());
        assert_eq!(memory.time_passed(&r, clock(1, 360, 13)).len(), 1);
        let mut off = r.clone();
        off.enabled = false;
        assert!(memory.time_passed(&off, clock(1, 361, 0)).is_empty());
        assert_eq!(memory.next_strike(&off), None);
    }

    #[test]
    fn a_saved_rule_counts_its_seconds_anew() {
        let r = reset(json!({ "kind": "time", "seconds": 10 }));
        let mut memory = Memory::default();
        memory.take_over(None, &r, clock(1, 360, 0).at);
        let mut saved = Memory::default();
        saved.take_over(Some((&r, &memory)), &r, clock(1, 360, 8).at);
        assert!(saved.time_passed(&r, clock(1, 360, 17)).is_empty());
        assert_eq!(saved.time_passed(&r, clock(1, 360, 18)).len(), 1);
    }

    #[test]
    fn a_time_of_day_fires_on_its_weekdays_only() {
        let r = reset(json!({ "kind": "time", "at": "06:00", "days": [1, 2] }));
        let fires = |weekday: u8, minute: u16| Memory::default().time_passed(&r, clock(weekday, minute, 0)).len();
        assert_eq!((fires(1, 360), fires(2, 360), fires(3, 360), fires(1, 361), fires(1, 0)), (1, 1, 0, 0, 0));
        let daily = reset(json!({ "kind": "time", "at": "06:00" }));
        assert_eq!(Memory::default().time_passed(&daily, clock(7, 360, 0)).len(), 1);
    }

    #[test]
    fn a_rule_that_is_off_finishes_its_waits_and_its_time_nodes_do_not_strike() {
        let mut r = rule(vec![node("t", 0, json!({ "kind": "time", "every": 1 })), node("n", 0, json!({ "kind": "wait", "for": 5 })), mark("m", 0)], &[("t", "n", 0), ("n", "m", 0)]);
        r.enabled = false;
        let mut memory = Memory::default();
        memory.pretend(&r, "t", clock(1, 360, 0)).unwrap();
        let due = memory.time_passed(&r, clock(1, 361, 0));
        assert_eq!((due.len(), due[0].from.as_str(), due[0].wait), (1, "n", Some(0)));
        assert_eq!(memory.next_due(), None, "the clock put nothing new into the wait");
    }

    #[test]
    fn a_saved_rule_keeps_when_its_time_nodes_struck_and_does_not_fire_at_once() {
        let r = reset(json!({ "kind": "time", "every": 1 }));
        // New: struck in the minute it is saved in.
        let mut memory = Memory::default();
        memory.take_over(None, &r, clock(1, 360, 0).at);
        assert!(memory.time_passed(&r, clock(1, 360, 30)).is_empty());
        assert_eq!(memory.time_passed(&r, clock(1, 361, 0)).len(), 1);
        // The same node saved again within that minute.
        let mut saved = Memory::default();
        saved.take_over(Some((&r, &memory)), &r, clock(1, 370, 0).at);
        assert!(saved.time_passed(&r, clock(1, 361, 30)).is_empty());
        assert_eq!(saved.time_passed(&r, clock(1, 362, 0)).len(), 1);
        // Other parameters, or a rule that was off: as new.
        let other = reset(json!({ "kind": "time", "at": "06:11" }));
        let mut off = r.clone();
        off.enabled = false;
        for (old, new) in [(&r, &other), (&off, &other), (&off, &r)] {
            let mut changed = Memory::default();
            changed.take_over(Some((old, &Memory::default())), new, clock(1, 371, 0).at);
            assert!(changed.time_passed(new, clock(1, 371, 10)).is_empty());
        }
    }

    #[test]
    fn an_id_is_kept_in_one_spelling_however_it_was_written() {
        let other = |id: &str| [format!("{{{id}}}"), format!("urn:uuid:{id}"), id.replace('-', "").to_uppercase()];
        for spelled in other(UDE) {
            let mut r = rule(vec![event("a"), node("t", 0, json!({ "kind": "trigger", "event": spelled }))], &[("a", "t", 0)]);
            assert_eq!(r.tidy_and_check(), Ok(()), "{spelled}");
            assert!(matches!(&r.nodes[1].kind, Kind::Trigger { event } if event == UDE), "{spelled}");
            // So a rule that waits for what it raises is seen, however the two are written.
            r.nodes.push(node("u", 0, json!({ "kind": "event", "event": MOTION, "sources": [{ "type": "userDefinedEvents", "id": UDE.replace('-', "") }] })));
            assert_eq!(r.tidy_and_check(), Err("\"Trigger event\" fires an event this rule waits for, so it would never end.".into()), "{spelled}");
        }
        let braced = format!("{{{CAM}}}");
        let mut wall = rule(
            vec![node("a", 0, json!({ "kind": "event", "event": format!("urn:uuid:{MOTION}") })), node("w", 0, json!({ "kind": "wall", "who": { "users": ["S-1-2"] }, "show": { "kind": "cameras", "cameras": [braced] } }))],
            &[("a", "w", 0)],
        );
        assert_eq!(wall.tidy_and_check(), Ok(()));
        assert!(matches!(&wall.nodes[0].kind, Kind::Event(when) if when.event == MOTION));
        assert!(matches!(&wall.nodes[1].kind, Kind::Wall { show, .. } if show.cameras == [CAM]));
    }

    #[test]
    fn a_loop_over_several_rules_is_found_through_those_that_are_on() {
        let ude = |n: u8| format!("aaaaaaaa-0000-4000-8000-{n:012}");
        let chain = |from: u8, to: u8| rule(vec![node("a", 0, json!({ "kind": "event", "event": ude(from) })), node("t", 0, json!({ "kind": "trigger", "event": ude(to) }))], &[("a", "t", 0)]);
        let (a, b, mut c) = (chain(1, 2), chain(2, 3), chain(3, 1));
        assert_eq!(a.loop_through(&[&b, &c], &Topics::default()).map(|r| r.id), Some(b.id));
        assert_eq!(a.loop_through(&[&b], &Topics::default()), None);
        c.enabled = false;
        assert_eq!(a.loop_through(&[&b, &c], &Topics::default()), None);
        // A circle the rule is not part of ends the walk.
        let (d, e) = (chain(2, 4), chain(4, 2));
        assert_eq!(a.loop_through(&[&d, &e], &Topics::default()), None);
    }

    #[test]
    fn a_time_node_is_named_by_when_it_fires() {
        let named = |body: Value| words(&node("t", 0, body));
        assert_eq!(named(json!({ "kind": "time", "every": 15 })), "Every 15 min");
        assert_eq!(named(json!({ "kind": "time", "every": 60 })), "Every hour");
        assert_eq!(named(json!({ "kind": "time", "at": "06:00" })), "Every day at 06:00");
        assert_eq!(named(json!({ "kind": "time", "at": "06:00", "days": [1, 2] })), "Mon, Tue at 06:00");
        assert_eq!(named(json!({ "kind": "time", "every": 15, "label": "Quarter" })), "Quarter");
    }

    fn http_rule(hook: Value, call: Value) -> Rule {
        let node = |id: &str, mut body: Value| {
            body["id"] = json!(id);
            body["x"] = json!(0);
            body["y"] = json!(0);
            serde_json::from_value::<Node>(body).unwrap()
        };
        Rule { id: Uuid::new_v4(), name: "Gate".into(), enabled: true, modified: DateTime::default(), nodes: vec![node("h", hook), node("c", call)], wires: vec![Wire { from: "h".into(), to: "c".into(), slot: 0 }] }
    }

    #[test]
    fn a_hook_starts_an_http_request_and_their_secrets_stay_inside() {
        let mut r = http_rule(
            json!({ "kind": "hook", "auth": "basic", "user": "device", "secret": { "value": "Hook-Test-2" } }),
            json!({ "kind": "http", "method": "POST", "url": "https://vms.example/a", "auth": "bearer", "secret": { "value": "Hook-Test-3" } }),
        );
        r.keep_secrets(None).unwrap();
        r.tidy_and_check().unwrap();
        r.seal_secrets().unwrap();
        let stored = serde_json::to_string(&r).unwrap();
        assert!(!stored.contains("Hook-Test"), "{stored}");
        assert_eq!(serde_json::from_str::<Rule>(&stored).unwrap(), r);
        let Kind::Hook(hook) = &r.nodes[0].kind else { panic!() };
        assert!(crate::xhttp::is_key(&hook.key));
        let key = hook.key.clone();

        // As a page is told of it, and as it sends it back.
        let shown = serde_json::to_string(&r.clone().shown()).unwrap();
        assert!(!shown.contains("sealed") && !shown.contains("Hook-Test") && shown.contains(&key), "{shown}");
        let mut back: Rule = serde_json::from_str(&shown).unwrap();
        back.keep_secrets(Some(&r)).unwrap();
        back.tidy_and_check().unwrap();
        back.seal_secrets().unwrap();
        assert_eq!(back.nodes, r.nodes);
        // A copy of the rule has no stored one: no secret, and an address of its own.
        let mut copy: Rule = serde_json::from_str(&shown).unwrap();
        copy.keep_secrets(None).unwrap();
        assert_eq!(copy.tidy_and_check().unwrap_err(), "\"HTTP request arrives\" needs a password.");
        copy.enabled = false;
        copy.seal_secrets().unwrap();
        let Kind::Hook(other) = &copy.nodes[0].kind else { panic!() };
        assert!(other.key != key && crate::xhttp::is_key(&other.key));

        let mut memory = Memory::default();
        let points = HashMap::new();
        let now = Moment { at: 0, weekday: 1, minute: 0, points: &points, picks: &[], certificates: None, event: 0 };
        assert_eq!(memory.fire(&r, "h", now).unwrap().actions, ["c"]);
        assert!(is_action(&r.nodes[1].kind) && !is_action(&r.nodes[0].kind));
    }

    #[test]
    fn an_http_node_that_lacks_something_keeps_a_rule_off() {
        let lacks = |call: Value| {
            let mut r = http_rule(json!({ "kind": "hook" }), call);
            r.tidy_and_check().unwrap_err()
        };
        assert_eq!(lacks(json!({ "kind": "http" })), "\"Send HTTP request\" needs an address.");
        assert_eq!(lacks(json!({ "kind": "http", "url": "http://vms.example", "auth": "digest", "user": "u" })), "\"Send HTTP request\" needs a password.");
        assert!(lacks(json!({ "kind": "http", "url": "http://169.254.169.254/" })).contains("cannot be used"));
        for unknown in [json!({ "kind": "http", "method": "DELETE" }), json!({ "kind": "http", "retries": 3 }), json!({ "kind": "hook", "secret": { "plain": "x" } })] {
            let mut body = unknown.clone();
            body["id"] = json!("a");
            body["x"] = json!(0);
            body["y"] = json!(0);
            assert!(serde_json::from_value::<Node>(body).is_err(), "{unknown}");
        }
    }
}
