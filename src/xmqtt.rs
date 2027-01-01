//! MQTT 3.1.1 for XRules: the parameters of the two MQTT nodes ("MQTT message arrives" and "Send MQTT message",
//! xrules.rs) and of a data point that hears a topic (points.rs) with their check, the topics, the packets and the
//! connection to a broker.
//! What a broker sends is read as that of a stranger: never more than a packet may have, every
//! length checked. The connection that is held open is in xengine/mqtt.rs.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::imageserver::Io;
use crate::points::{Now, PointKind};
use crate::xhttp::{self, Picked, PICKS_AT_MOST};
use crate::xmodbus::device_of;
use crate::xrules::{as_number, chosen, set_from};

pub const TOPIC_AT_MOST: usize = 300;
/// Characters of a word for on or off.
const WORD_AT_MOST: usize = 40;
/// A packet that arrives, whole.
pub const PACKET_AT_MOST: usize = 128 * 1024;
/// The look-up, the connection and the CONNACK together, a write, and one sending.
pub const WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// How long the one message is waited for that is read by hand.
const HEARD_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 8 });
/// How long is listened when topics are looked for.
const FIND_FOR: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 5000 });
/// The values of one such search, and of one message in it.
const FOUND_AT_MOST: usize = 2000;
const FOUND_IN_ONE: usize = 200;
pub const NONE_CAME: &str = "No message came within 8 s";
pub const REFUSED_TOPIC: &str = "The broker refused the topic";
/// After how many seconds without a packet a broker takes a connection for broken (times 1.5).
const KEEP_ALIVE: u16 = 30;

pub const PINGREQ: [u8; 2] = [0xC0, 0];
const DISCONNECT: [u8; 2] = [0xE0, 0];

const UNREACHABLE: &str = "The broker could not be reached";
pub const SILENT: &str = "The broker did not answer in time";
const UNTRUSTED: &str = "The certificate of the broker is not trusted. “Allow untrusted certificate” of the connector is for a broker with its own";
const TLS_FAILED: &str = "The encrypted connection to the broker failed";
pub const CLOSED: &str = "The broker closed the connection";
const NOT_MQTT: &str = "What answered does not speak MQTT 3.1.1";
const CANNOT_READ: &str = "The stored password cannot be read. Type it again at the connector";
pub const NOT_CONFIRMED: &str = "The broker did not confirm in time. It may have arrived all the same";
pub const ENDED: &str = "The connection ended before the broker confirmed. It may have arrived all the same";

// ---------- the parameters of the two nodes and of a data point

/// Where a picked value of a message is taken from.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PickFrom {
    #[default]
    Json,
    Text,
    /// A level of the topic, by its number from 1; without one the whole topic.
    Topic,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Pick {
    pub name: String,
    pub from: PickFrom,
    pub path: String,
}

/// What an "MQTT message arrives" node waits for.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Waiting {
    /// The id of the connector of the broker (connectors.rs); empty: none chosen.
    pub connector: String,
    pub topic: String,
    pub qos: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Pick>,
}

/// What a message is written as.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    #[default]
    Text,
    Json,
}

/// The message of a "Send MQTT message" node.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Sending {
    pub connector: String,
    pub topic: String,
    pub qos: u8,
    pub retain: bool,
    pub content: Content,
    pub body: String,
}

/// What a data point of a broker's connector hears, and where it is sent to when a rule changes it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Topic {
    pub topic: String,
    pub qos: u8,
    /// Where in a JSON message the value is; empty: it is the whole message.
    pub path: String,
    /// Of an object, in place of `path`: where each of its fields is, in the order of its type.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// Minutes without a message after which the value is not current; 0: never.
    pub stale: u32,
    /// A number is what the message says times this, and is divided by it when it is sent.
    pub factor: f64,
    /// What the messages say for on and for off, and what is sent for them; empty: on, true, 1 and off, false, 0.
    pub on: String,
    pub off: String,
    /// The topic a rule's change is sent to; empty: the value is only read.
    pub to: String,
}

impl Default for Topic {
    fn default() -> Topic {
        Topic { topic: String::new(), qos: 0, path: String::new(), paths: vec![], stale: 0, factor: 1.0, on: String::new(), off: String::new(), to: String::new() }
    }
}

/// A message as it is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: u8,
    pub retain: bool,
}

/// A message that arrived, read once for all nodes it starts.
pub struct Arrived<'a> {
    topic: &'a str,
    /// None: empty, or not UTF-8.
    text: Option<&'a str>,
    json: Option<Value>,
}

impl<'a> Arrived<'a> {
    pub fn new(topic: &'a str, payload: &'a [u8]) -> Arrived<'a> {
        let text = std::str::from_utf8(payload).ok().map(|t| t.trim_start_matches('\u{feff}').trim()).filter(|t| !t.is_empty());
        Arrived { topic, text, json: text.and_then(|t| serde_json::from_str(t).ok()) }
    }
}

fn topic_line(topic: &str, node: &str) -> Result<(), String> {
    if topic.chars().count() > TOPIC_AT_MOST || topic.chars().any(char::is_control) {
        return Err(format!("The topic of \"{node}\" is at most {TOPIC_AT_MOST} characters, on one line."));
    }
    Ok(())
}

fn tidy_qos(qos: u8, node: &str) -> Result<(), String> {
    if qos > 1 {
        return Err(format!("The quality of service of \"{node}\" is 0 or 1."));
    }
    Ok(())
}

impl Waiting {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        chosen(&mut self.connector, "connector", node)?;
        tidy_qos(self.qos, node)?;
        self.topic = self.topic.trim().to_string();
        if !self.topic.is_empty() {
            topic_line(&self.topic, node)?;
            if !wildcards_ok(&self.topic) {
                return Err(format!("The topic of \"{node}\" may have + only as a whole level and # only as the last one."));
            }
            if self.topic.split('/').next() == Some("$share") {
                return Err(format!("The topic of \"{node}\" cannot begin with $share."));
            }
        }
        for pick in &mut self.picks {
            pick.name = pick.name.trim().to_string();
            pick.path = if pick.from == PickFrom::Text { String::new() } else { pick.path.trim().to_string() };
        }
        // A row added and left empty says nothing.
        self.picks.retain(|p| !(p.name.is_empty() && p.path.is_empty()));
        if self.picks.len() > PICKS_AT_MOST {
            return Err(format!("\"{node}\" picks at most {PICKS_AT_MOST} values."));
        }
        let mut names = HashSet::new();
        for pick in &self.picks {
            xhttp::check_pick_name(&mut names, &pick.name, node)?;
            if pick.path.is_empty() {
                continue;
            }
            match pick.from {
                PickFrom::Json => xhttp::check_pick_path(&pick.name, &pick.path, node)?,
                PickFrom::Topic if level_of(&pick.path).is_none() => return Err(format!("“{}” of \"{node}\" names a level of the topic by its number, from 1.", pick.name)),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.connector.is_empty() {
            return Some("a connector");
        }
        if self.topic.is_empty() {
            return Some("a topic");
        }
        self.picks.iter().any(|p| p.from == PickFrom::Json && p.path.is_empty()).then_some("a path for each value it picks")
    }

    /// The values of this node out of a message.
    pub fn pick(&self, message: &Arrived) -> Vec<Picked> {
        let one = |pick: &Pick| -> Option<String> {
            match pick.from {
                PickFrom::Json => xhttp::json_value(message.json.as_ref()?, &pick.path),
                PickFrom::Text => message.text.map(xhttp::picked),
                PickFrom::Topic if pick.path.is_empty() => Some(xhttp::picked(message.topic)),
                PickFrom::Topic => message.topic.split('/').nth(level_of(&pick.path)? - 1).map(xhttp::picked),
            }
        };
        self.picks.iter().map(|p| (p.name.clone(), one(p))).collect()
    }
}

impl Topic {
    /// What a point of `kind` has no use for is as in a new one.
    pub fn fit(&mut self, kind: PointKind) {
        if kind != PointKind::Number {
            self.factor = 1.0;
        }
        if kind != PointKind::Switch {
            (self.on, self.off) = (String::new(), String::new());
        }
        if matches!(kind, PointKind::Object(_)) {
            (self.path, self.to) = (String::new(), String::new());
        } else {
            self.paths.clear();
        }
    }

    /// What makes a value: with another of it the value starts over.
    pub fn heard_as(&self) -> Topic {
        Topic { qos: 0, stale: 0, to: String::new(), ..self.clone() }
    }

    /// The words that are sent for on and off.
    fn words(&self) -> (&str, &str) {
        (if self.on.is_empty() { "on" } else { &self.on }, if self.off.is_empty() { "off" } else { &self.off })
    }

    /// `name` is that of the data point.
    pub fn tidy_and_check(&mut self, name: &str) -> Result<(), String> {
        for text in [&mut self.topic, &mut self.path, &mut self.on, &mut self.off, &mut self.to] {
            *text = text.trim().to_string();
        }
        if !topic_ok(&self.topic) {
            return Err(format!("The topic of \"{name}\" is one topic of 1 to {TOPIC_AT_MOST} characters, without + and #."));
        }
        if self.topic.split('/').next() == Some("$share") {
            return Err(format!("The topic of \"{name}\" cannot begin with $share."));
        }
        tidy_qos(self.qos, name)?;
        if !self.path.is_empty() {
            xhttp::check_pick_path("value", &self.path, name)?;
        }
        for path in &mut self.paths {
            *path = path.trim().to_string();
            xhttp::check_pick_path("value", path, name)?;
        }
        if self.stale > 10_080 {
            return Err(format!("\"{name}\" is old after 0 to 10080 minutes without a message."));
        }
        if !self.factor.is_finite() || self.factor == 0.0 {
            return Err(format!("The factor of \"{name}\" is a number other than 0."));
        }
        if [&self.on, &self.off].iter().any(|word| word.chars().count() > WORD_AT_MOST || word.chars().any(char::is_control)) {
            return Err(format!("The words for on and off of \"{name}\" are at most {WORD_AT_MOST} characters each."));
        }
        let (on, off) = self.words();
        if on.to_lowercase() == off.to_lowercase() {
            return Err(format!("The words for on and off of \"{name}\" are the same."));
        }
        if !self.to.is_empty() && (!topic_ok(&self.to) || self.to.split('/').next() == Some("$share")) {
            return Err(format!("\"{name}\" is sent to one topic of 1 to {TOPIC_AT_MOST} characters, without + and #."));
        }
        Ok(())
    }

    /// The message that asks the device for `wanted`; none: the number cannot be sent.
    pub fn message(&self, wanted: &Now) -> Option<Message> {
        let text = match wanted {
            Now::Number(v) if self.factor == 1.0 => v.to_string(),
            Now::Number(v) => Some(v / self.factor).filter(|v| v.is_finite()).map(|v| crate::xmodbus::round(v).to_string())?,
            Now::Switch(on) => if *on { self.words().0 } else { self.words().1 }.to_string(),
            Now::Text(text) => text.clone(),
            // A point of an object is never sent: `fit` leaves it no topic to send to.
            Now::Object(..) => return None,
        };
        Some(Message { topic: self.to.clone(), payload: text.into_bytes(), qos: self.qos, retain: false })
    }

    /// Whether a JSON message says nothing of the value: many devices send only what changed.
    pub fn left_out(&self, message: &Arrived) -> bool {
        message.json.as_ref().is_some_and(|json| std::iter::once(&self.path).filter(|p| !p.is_empty()).chain(&self.paths).any(|p| xhttp::json_value(json, p).is_none()))
    }

    /// The value of a data point of `kind` out of a message; else what the message is not, never what it says.
    pub fn value(&self, message: &Arrived, kind: PointKind) -> Result<Now, String> {
        let text = message.text.ok_or("The message is empty or not text")?;
        if let PointKind::Object(of) = kind {
            if self.paths.len() != of.fields.len() {
                return Err(format!("A {} needs a path for each of its fields", of.name.to_lowercase()));
            }
            let json = message.json.as_ref().ok_or("The message is not JSON")?;
            let mut values = vec![];
            for (field, path) in of.fields.iter().zip(&self.paths) {
                let found = xhttp::json_value(json, path).ok_or_else(|| format!("The message has no “{path}”"))?;
                values.push(as_number(&found).ok_or_else(|| format!("The {} of the message is not a number", field.name.to_lowercase()))?);
            }
            of.check(&values).map_err(|why| why.trim_end_matches('.').to_string())?;
            return Ok(Now::Object(of, values));
        }
        let found = if self.path.is_empty() {
            xhttp::picked(text)
        } else {
            let json = message.json.as_ref().ok_or("The message is not JSON")?;
            xhttp::json_value(json, &self.path).ok_or_else(|| format!("The message has no “{}”", self.path))?
        };
        let like = match kind {
            PointKind::Number => Now::Number(0.0),
            PointKind::Switch => Now::Switch(false),
            PointKind::Text => Now::Text(String::new()),
            PointKind::Object(of) => Now::Object(of, vec![]),
        };
        if let (PointKind::Number, Some(said)) = (kind, as_number(&found)) {
            let value = if self.factor == 1.0 { said } else { crate::xmodbus::round(said * self.factor) };
            // `set_from` would clamp it, to another number than the sender's.
            return if crate::points::valid(value) { Ok(Now::Number(value)) } else { Err("The number is too large".to_string()) };
        }
        if kind == PointKind::Switch {
            // A word of its own stands in place of the usual ones, so that "0" can be on.
            let is = |word: &str| !word.is_empty() && word.to_lowercase() == found.trim().to_lowercase();
            if is(&self.on) || is(&self.off) {
                return Ok(Now::Switch(is(&self.on)));
            }
            let usual = set_from(&like, &found).ok();
            let taken = |on: bool| usual == Some(Now::Switch(on)) && !(if on { &self.on } else { &self.off }).is_empty();
            if taken(true) || taken(false) {
                return Err("The message is not on or off".to_string());
            }
        }
        set_from(&like, &found).map_err(|why| format!("The message {why}"))
    }
}

/// The number of a level, from 1.
fn level_of(path: &str) -> Option<usize> {
    (path.len() <= 5 && path.bytes().all(|b| b.is_ascii_digit())).then(|| path.parse::<usize>().ok()).flatten().filter(|n| *n > 0)
}

impl Sending {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        chosen(&mut self.connector, "connector", node)?;
        tidy_qos(self.qos, node)?;
        self.topic = self.topic.trim().to_string();
        topic_line(&self.topic, node)?;
        if self.topic.contains(['+', '#']) {
            return Err(format!("The topic of \"{node}\" is one topic: + and # are only for listening."));
        }
        if self.body.len() > xhttp::BODY_AT_MOST || self.body.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
            return Err(format!("The message of \"{node}\" is at most 8 KB of text."));
        }
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.connector.is_empty() {
            return Some("a connector");
        }
        self.topic.is_empty().then_some("a topic")
    }

    /// Whether a place in braces stands anywhere in what is sent.
    pub fn uses(&self, place: &str) -> bool {
        self.topic.contains(place) || self.body.contains(place)
    }

    /// The message with its places filled.
    pub fn filled(&self, values: &xhttp::Values) -> Result<Message, String> {
        let topic = xhttp::fill(&self.topic, values, xhttp::Escape::Topic);
        // What `Escape::Topic` puts for an empty value: a level would be another or none.
        if topic.contains('\0') {
            return Err("A place in the topic is empty once it is filled".to_string());
        }
        if topic.is_empty() {
            return Err("The topic is empty once its places are filled".to_string());
        }
        if topic.chars().count() > TOPIC_AT_MOST {
            return Err(format!("The topic is longer than {TOPIC_AT_MOST} characters once its places are filled"));
        }
        let how = match self.content {
            Content::Json => xhttp::Escape::Json,
            Content::Text => xhttp::Escape::Plain,
        };
        Ok(Message { topic, payload: xhttp::fill(&self.body, values, how).into_bytes(), qos: self.qos, retain: self.retain })
    }
}

// ---------- topics

/// `+` stands for a whole level, `#` for the last one.
fn wildcards_ok(filter: &str) -> bool {
    let mut levels = filter.split('/').peekable();
    while let Some(level) = levels.next() {
        let whole = level == "+" || (level == "#" && levels.peek().is_none());
        if !whole && level.contains(['+', '#']) {
            return false;
        }
    }
    true
}

/// What topics are looked for with, or why not.
pub fn filter_says(filter: &str) -> Result<(), &'static str> {
    let fits = !filter.is_empty() && filter.chars().count() <= TOPIC_AT_MOST && !filter.chars().any(char::is_control);
    if !fits || !wildcards_ok(filter) || filter.split('/').next() == Some("$share") {
        return Err("Topics are looked for with a topic of 1 to 300 characters: + stands for one whole level, # at the end for all below.");
    }
    Ok(())
}

/// Whether it is one topic, as a message is sent to.
pub fn topic_ok(topic: &str) -> bool {
    !topic.is_empty() && topic.chars().count() <= TOPIC_AT_MOST && !topic.chars().any(char::is_control) && !topic.contains(['+', '#'])
}

/// Whether a message of `topic` is one of the subscription `filter` (MQTT 3.1.1, 4.7).
pub fn matches(filter: &str, topic: &str) -> bool {
    // A wildcard at the first level leaves what the broker says of itself alone.
    if topic.starts_with('$') && filter.starts_with(['+', '#']) {
        return false;
    }
    let (mut filter, mut topic) = (filter.split('/'), topic.split('/'));
    loop {
        match (filter.next(), topic.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Whether everything `b` matches is matched by `a` too.
pub fn covers(a: &str, b: &str) -> bool {
    if b.starts_with('$') && a.starts_with(['+', '#']) {
        return false;
    }
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        match (a.next(), b.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(level)) if level != "#" => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// What is subscribed for these topics and their quality of service: each once, and none that
/// another covers, which takes its quality. A broker may send a message once for every
/// subscription it matches. One the broker `refused` covers nothing: what it would have covered is
/// asked for by itself.
pub fn subscriptions<'a>(wanted: impl Iterator<Item = (&'a str, u8)>, refused: &HashSet<String>) -> BTreeMap<String, u8> {
    let mut all: BTreeMap<String, u8> = BTreeMap::new();
    for (topic, qos) in wanted {
        let held = all.entry(topic.to_string()).or_default();
        *held = (*held).max(qos);
    }
    // The quality of every covered topic, refused or not: a filter keeps its own when the broker said no to it,
    // so it is not asked for again only for that.
    let own: Vec<(String, u8)> = all.iter().map(|(topic, qos)| (topic.clone(), *qos)).collect();
    for (topic, qos) in &own {
        for (by, held) in &mut all {
            if by != topic && covers(by, topic) {
                *held = (*held).max(*qos);
            }
        }
    }
    all.retain(|b, _| !own.iter().any(|(a, _)| a != b && !refused.contains(a) && covers(a, b)));
    all
}

// ---------- the packets

/// A text with its length before it.
fn put(out: &mut Vec<u8>, text: &[u8]) {
    let length = u16::try_from(text.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(&text[..usize::from(length).min(text.len())]);
}

/// The first byte, the remaining length and the body.
fn packet(first: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    let mut length = body.len();
    loop {
        let byte = (length % 128) as u8;
        length /= 128;
        out.push(if length > 0 { byte | 0x80 } else { byte });
        if length == 0 {
            break;
        }
    }
    out.extend_from_slice(body);
    out
}

/// CONNECT with a clean session; `will` is the topic of the last will "offline".
pub fn connect(client_id: &str, user: &str, password: Option<&str>, will: Option<&str>) -> Vec<u8> {
    let mut flags = 0x02u8;
    if will.is_some() {
        // Retained, quality of service 1.
        flags |= 0x04 | 0x08 | 0x20;
    }
    if !user.is_empty() {
        flags |= 0x80;
        if password.is_some() {
            flags |= 0x40;
        }
    }
    let mut body = vec![];
    put(&mut body, b"MQTT");
    body.push(4);
    body.push(flags);
    body.extend_from_slice(&KEEP_ALIVE.to_be_bytes());
    put(&mut body, client_id.as_bytes());
    if let Some(topic) = will {
        put(&mut body, topic.as_bytes());
        put(&mut body, b"offline");
    }
    if !user.is_empty() {
        put(&mut body, user.as_bytes());
        if let Some(password) = password {
            put(&mut body, password.as_bytes());
        }
    }
    packet(0x10, &body)
}

/// PUBLISH; `id` is written only with quality of service 1.
pub fn publish(message: &Message, id: u16) -> Vec<u8> {
    let mut body = vec![];
    put(&mut body, message.topic.as_bytes());
    if message.qos > 0 {
        body.extend_from_slice(&id.to_be_bytes());
    }
    body.extend_from_slice(&message.payload);
    packet(0x30 | u8::from(message.qos > 0) << 1 | u8::from(message.retain), &body)
}

pub fn subscribe(id: u16, topic: &str, qos: u8) -> Vec<u8> {
    let mut body = id.to_be_bytes().to_vec();
    put(&mut body, topic.as_bytes());
    body.push(qos);
    packet(0x82, &body)
}

pub fn unsubscribe(id: u16, topic: &str) -> Vec<u8> {
    let mut body = id.to_be_bytes().to_vec();
    put(&mut body, topic.as_bytes());
    packet(0xA2, &body)
}

pub fn puback(id: u16) -> Vec<u8> {
    packet(0x40, &id.to_be_bytes())
}

/// What a broker sends.
#[derive(Debug, PartialEq)]
pub enum Packet {
    Connack { code: u8 },
    Publish { topic: String, payload: Vec<u8>, retain: bool, id: Option<u16> },
    /// A PUBLISH of more than `PACKET_AT_MOST`, read to its end and dropped.
    TooLarge { id: Option<u16> },
    Puback(u16),
    Suback { id: u16, codes: Vec<u8> },
    Unsuback,
    Pingresp,
}

/// The first byte, how long the fixed header is and how many bytes follow it; none: not all there yet.
fn header(bytes: &[u8]) -> Result<Option<(u8, usize, usize)>, &'static str> {
    let Some(first) = bytes.first() else { return Ok(None) };
    let mut length = 0usize;
    for n in 0..4 {
        let Some(byte) = bytes.get(1 + n) else { return Ok(None) };
        length |= usize::from(byte & 0x7F) << (7 * n);
        if byte & 0x80 == 0 {
            return Ok(Some((*first, 2 + n, length)));
        }
    }
    Err(NOT_MQTT)
}

fn number(bytes: &[u8]) -> Result<u16, &'static str> {
    bytes.first_chunk().map(|b| u16::from_be_bytes(*b)).ok_or(NOT_MQTT)
}

fn parse(first: u8, body: &[u8]) -> Result<Packet, &'static str> {
    let flags = first & 0x0F;
    match first >> 4 {
        2 if flags == 0 => match body {
            [_, code] => Ok(Packet::Connack { code: *code }),
            _ => Err(NOT_MQTT),
        },
        3 => {
            let qos = flags >> 1 & 3;
            let length = usize::from(number(body)?);
            let topic = body.get(2..2 + length).and_then(|t| std::str::from_utf8(t).ok()).ok_or(NOT_MQTT)?;
            let mut rest = body.get(2 + length..).ok_or(NOT_MQTT)?;
            let id = match qos {
                0 => None,
                1 => {
                    let id = number(rest)?;
                    rest = rest.get(2..).ok_or(NOT_MQTT)?;
                    Some(id)
                }
                // Never asked for.
                _ => return Err(NOT_MQTT),
            };
            Ok(Packet::Publish { topic: topic.to_string(), payload: rest.to_vec(), retain: flags & 1 != 0, id })
        }
        4 if flags == 0 && body.len() == 2 => Ok(Packet::Puback(number(body)?)),
        9 if flags == 0 && body.len() > 2 => Ok(Packet::Suback { id: number(body)?, codes: body.get(2..).ok_or(NOT_MQTT)?.to_vec() }),
        11 if flags == 0 && body.len() == 2 => Ok(Packet::Unsuback),
        13 if flags == 0 && body.is_empty() => Ok(Packet::Pingresp),
        _ => Err(NOT_MQTT),
    }
}

/// A PUBLISH that is too large, on its way to its end.
struct Skip {
    left: usize,
    id: Option<u16>,
}

/// Packets out of the bytes as they come. It never holds much more than one packet may have.
#[derive(Default)]
pub struct Reader {
    buf: Vec<u8>,
    /// How much of `buf` was taken. It is dropped once no whole packet is left, so a burst of small
    /// packets is not shifted for each of them.
    at: usize,
    skip: Option<Skip>,
}

impl Reader {
    /// The next packet that is whole; none: more bytes are needed.
    pub fn read(&mut self) -> Result<Option<Packet>, &'static str> {
        let got = self.next_packet();
        if matches!(got, Ok(None)) {
            self.buf.drain(..self.at.min(self.buf.len()));
            self.at = 0;
        }
        got
    }

    fn next_packet(&mut self) -> Result<Option<Packet>, &'static str> {
        loop {
            let left = self.buf.get(self.at..).unwrap_or_default();
            if let Some(mut skip) = self.skip.take() {
                let n = skip.left.min(left.len());
                self.at += n;
                skip.left -= n;
                if skip.left > 0 {
                    self.skip = Some(skip);
                    return Ok(None);
                }
                return Ok(Some(Packet::TooLarge { id: skip.id }));
            }
            let Some((first, head, length)) = header(left)? else { return Ok(None) };
            if head + length <= PACKET_AT_MOST {
                let Some(body) = left.get(head..head + length) else { return Ok(None) };
                let got = parse(first, body);
                self.at += head + length;
                return got.map(Some);
            }
            // Only a message may be that large: its topic and id are read, to acknowledge it.
            let qos = first >> 1 & 3;
            if first >> 4 != 3 || qos > 1 {
                return Err(NOT_MQTT);
            }
            let Some(after) = left.get(head..).filter(|after| after.len() >= 2) else { return Ok(None) };
            let variable = 2 + usize::from(number(after)?) + if qos > 0 { 2 } else { 0 };
            if variable > length {
                return Err(NOT_MQTT);
            }
            if after.len() < variable {
                return Ok(None);
            }
            let id = if qos > 0 { Some(number(after.get(variable - 2..).ok_or(NOT_MQTT)?)?) } else { None };
            self.at += head + variable;
            self.skip = Some(Skip { left: length - variable, id });
        }
    }
}

// ---------- the connection

/// A broker as its connector says. The password stays sealed until the moment it is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Broker {
    pub host: String,
    pub port: u32,
    pub tls: bool,
    pub any_certificate: bool,
    pub user: String,
    pub password: xhttp::Secret,
    pub status_topic: String,
    pub client_id: String,
}

impl Broker {
    pub fn address(&self) -> String {
        device_of(&self.host, self.port)
    }
}

/// The id a connection of a connector signs in with: stable, so a broker may give it its rights.
pub fn client_id(connector: Uuid) -> String {
    let hex = connector.simple().to_string();
    format!("openxclient-{}", hex.get(..8).unwrap_or(&hex))
}

/// Why there is no connection or it ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Failed {
    pub said: String,
    /// The broker said no to the sign-in: it is not tried again soon.
    pub refused_sign_in: bool,
}

impl From<String> for Failed {
    fn from(said: String) -> Failed {
        Failed { said, refused_sign_in: false }
    }
}

impl From<&str> for Failed {
    fn from(said: &str) -> Failed {
        said.to_string().into()
    }
}

/// A connection the broker took.
pub struct Open {
    io: Box<dyn Io>,
    reader: Reader,
    last_id: u16,
    /// The topic "offline" is published to before an ordered end.
    farewell: Option<String>,
}

fn status(topic: &str, text: &str) -> Message {
    Message { topic: topic.to_string(), payload: text.as_bytes().to_vec(), qos: 1, retain: true }
}

impl Open {
    /// A packet id: never 0.
    pub fn id(&mut self) -> u16 {
        self.last_id = self.last_id.wrapping_add(1).max(1);
        self.last_id
    }

    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        let work = async {
            self.io.write_all(bytes).await?;
            self.io.flush().await
        };
        match tokio::time::timeout(WITHIN, work).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(CLOSED.to_string()),
            Err(_) => Err(SILENT.to_string()),
        }
    }

    /// Waits for more bytes. It may be dropped while it waits (a `select!`): nothing is lost.
    pub async fn read(&mut self) -> Result<(), String> {
        self.reader.buf.reserve(4096);
        match self.io.read_buf(&mut self.reader.buf).await {
            Ok(0) | Err(_) => Err(CLOSED.to_string()),
            Ok(_) => Ok(()),
        }
    }

    pub fn packet(&mut self) -> Result<Option<Packet>, String> {
        Ok(self.reader.read()?)
    }

    /// An ordered end: "offline" is said and the broker forgets the last will.
    pub async fn close(mut self) {
        if let Some(topic) = self.farewell.take() {
            let id = self.id();
            if self.write(&publish(&status(&topic, "offline"), id)).await.is_err() {
                return;
            }
        }
        if self.write(&DISCONNECT).await.is_err() {
            return;
        }
        // Until the broker closes: a socket closed with something unread is reset, and what was written may be lost.
        let _ = tokio::time::timeout(Duration::from_secs(1), async {
            let _ = self.io.shutdown().await;
            let mut rest = [0u8; 512];
            while matches!(self.io.read(&mut rest).await, Ok(n) if n > 0) {}
        })
        .await;
    }
}

async fn socket(broker: &Broker) -> Result<Box<dyn Io>, Failed> {
    let port = u16::try_from(broker.port).map_err(|_| UNREACHABLE)?;
    // The last line: an empty host would be looked up as this computer.
    if broker.host.is_empty() {
        return Err(UNREACHABLE.into());
    }
    let found = xhttp::resolve(&broker.host, port).await.map_err(|_| UNREACHABLE)?;
    let tcp = xhttp::dial(&found, WITHIN).await.ok_or(UNREACHABLE)?;
    let _ = tcp.set_nodelay(true);
    if !broker.tls {
        return Ok(Box::new(tcp));
    }
    let stream = crate::events::encrypted(tcp, &broker.host, broker.any_certificate).await.map_err(|e| if crate::milestone::says_untrusted(&e) { UNTRUSTED } else { TLS_FAILED })?;
    Ok(Box::new(stream))
}

async fn opening(broker: &Broker, will: bool) -> Result<Open, Failed> {
    let password = if broker.user.is_empty() || !broker.password.there() { None } else { Some(broker.password.open().ok_or(CANNOT_READ)?) };
    let farewell = (will && !broker.status_topic.is_empty()).then(|| broker.status_topic.clone());
    let io = socket(broker).await?;
    let mut open = Open { io, reader: Reader::default(), last_id: 0, farewell };
    open.write(&connect(&broker.client_id, &broker.user, password.as_deref(), open.farewell.as_deref())).await?;
    loop {
        // Whatever else answers is told at once, not waited for.
        if open.reader.buf.first().is_some_and(|first| *first != 0x20) {
            return Err(NOT_MQTT.into());
        }
        if let Some(packet) = open.packet()? {
            let Packet::Connack { code } = packet else { return Err(NOT_MQTT.into()) };
            let (said, refused_sign_in) = match code {
                0 => break,
                2 => ("The broker refused the client id", false),
                3 => ("The broker is not available now", false),
                4 => ("The broker refused the user name or password", true),
                5 => ("The broker refused the sign-in. Check the user name and password", true),
                _ => (NOT_MQTT, false),
            };
            return Err(Failed { said: said.to_string(), refused_sign_in });
        }
        open.read().await?;
    }
    if let Some(topic) = open.farewell.clone() {
        let id = open.id();
        open.write(&publish(&status(&topic, "online"), id)).await?;
    }
    Ok(open)
}

/// Connects and signs in; with `will` the status topic is kept (`online`, and `offline` as last will).
pub async fn open(broker: &Broker, will: bool) -> Result<Open, Failed> {
    tokio::time::timeout(WITHIN, opening(broker, will)).await.unwrap_or_else(|_| Err(SILENT.into()))
}

async fn sent(open: &mut Open, message: &Message) -> Result<(), String> {
    let id = open.id();
    open.write(&publish(message, id)).await?;
    if message.qos == 0 {
        return Ok(());
    }
    loop {
        while let Some(packet) = open.packet()? {
            if packet == Packet::Puback(id) {
                return Ok(());
            }
        }
        open.read().await.map_err(|_| ENDED.to_string())?;
    }
}

/// Signed in over a connection of its own, without a last will and status topic.
async fn own(broker: &Broker, by: tokio::time::Instant) -> Result<Open, String> {
    let mut broker = broker.clone();
    // Beside a held connection of the connector, which a broker would end for one of the same id.
    let own = Uuid::new_v4().simple().to_string();
    broker.client_id = format!("{}-{}", broker.client_id, own.get(..4).unwrap_or(&own));
    tokio::time::timeout_at(by, opening(&broker, false)).await.unwrap_or_else(|_| Err(SILENT.into())).map_err(|f| f.said)
}

async fn first_of(open: &mut Open, topic: &str, qos: u8) -> Result<Vec<u8>, String> {
    let id = open.id();
    open.write(&subscribe(id, topic, qos)).await?;
    loop {
        while let Some(packet) = open.packet()? {
            match packet {
                Packet::Publish { topic: of, payload, .. } if of == topic => return Ok(payload),
                Packet::TooLarge { .. } => return Err(format!("The message is larger than {} KB", PACKET_AT_MOST / 1024)),
                Packet::Suback { codes, .. } if codes.first() == Some(&0x80) => return Err(REFUSED_TOPIC.to_string()),
                _ => {}
            }
        }
        open.read().await?;
    }
}

/// The next message of one topic, kept or new, over a connection of its own.
pub async fn hear(broker: &Broker, topic: &str, qos: u8) -> Result<Vec<u8>, String> {
    let mut open = own(broker, tokio::time::Instant::now() + WITHIN).await?;
    let heard = tokio::time::timeout(HEARD_WITHIN, first_of(&mut open, topic, qos)).await.unwrap_or_else(|_| Err(NONE_CAME.to_string()));
    open.close().await;
    heard
}

/// The values that came while topics were looked for, by topic and path, each as a data point would hold it.
#[derive(Debug, Default)]
pub struct Found {
    pub values: BTreeMap<(String, String), Now>,
    /// There were more than are kept.
    pub more: bool,
}

/// The paths of the values in a JSON document, the first `FOUND_IN_ONE`.
fn paths_in(json: &Value, path: &str, depth: usize, out: &mut Vec<String>) {
    if out.len() >= FOUND_IN_ONE || depth > 16 {
        return;
    }
    match json {
        Value::Object(fields) => fields.iter().for_each(|(key, inner)| paths_in(inner, &if path.is_empty() { key.clone() } else { format!("{path}.{key}") }, depth + 1, out)),
        Value::Array(items) => items.iter().enumerate().for_each(|(at, inner)| paths_in(inner, &format!("{path}[{at}]"), depth + 1, out)),
        _ => out.push(path.to_string()),
    }
}

/// The values of one message with their paths: of JSON each one in it, else the message itself. What no path leads to is left out.
fn values_in(topic: &str, payload: &[u8]) -> Vec<(String, Now)> {
    let message = Arrived::new(topic, payload);
    let mut paths = vec![];
    match &message.json {
        Some(json) if json.is_object() || json.is_array() => paths_in(json, "", 0, &mut paths),
        _ => paths.push(String::new()),
    }
    let kinds = [PointKind::Number, PointKind::Switch, PointKind::Text];
    paths.into_iter().filter_map(|path| {
        let mut one = Topic { topic: topic.to_string(), path, ..Topic::default() };
        one.tidy_and_check("").ok()?;
        let value = kinds.iter().find_map(|kind| one.value(&message, *kind).ok())?;
        Some((one.path, value))
    }).collect()
}

async fn gather(open: &mut Open, filter: &str, found: &mut Found) -> Result<(), String> {
    let id = open.id();
    open.write(&subscribe(id, filter, 0)).await?;
    loop {
        while let Some(packet) = open.packet()? {
            match packet {
                Packet::Publish { topic, payload, .. } if matches(filter, &topic) => {
                    for (path, value) in values_in(&topic, &payload) {
                        let key = (topic.clone(), path);
                        if found.values.len() < FOUND_AT_MOST || found.values.contains_key(&key) {
                            found.values.insert(key, value);
                        } else {
                            found.more = true;
                        }
                    }
                }
                Packet::Suback { codes, .. } if codes.first() == Some(&0x80) => return Err(REFUSED_TOPIC.to_string()),
                _ => {}
            }
        }
        open.read().await?;
    }
}

/// What comes for some seconds under `filter`, kept or new, over a connection of its own.
pub async fn find(broker: &Broker, filter: &str) -> Result<Found, String> {
    let mut open = own(broker, tokio::time::Instant::now() + WITHIN).await?;
    let mut found = Found::default();
    let ended = tokio::time::timeout(FIND_FOR, gather(&mut open, filter, &mut found)).await;
    open.close().await;
    match ended {
        Ok(Err(said)) if found.values.is_empty() => Err(said),
        _ => Ok(found),
    }
}

/// A connection of its own for one try or one message.
pub async fn once(broker: &Broker, message: Option<&Message>) -> Result<(), String> {
    let by = tokio::time::Instant::now() + WITHIN;
    let mut open = own(broker, by).await?;
    if let Some(message) = message {
        tokio::time::timeout_at(by, sent(&mut open, message)).await.unwrap_or_else(|_| Err(NOT_CONFIRMED.to_string()))?;
    }
    open.close().await;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) mod broker {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::sync::broadcast;

        use super::super::*;

        /// How a stand-in broker behaves.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub(crate) enum Mood {
            Accept,
            /// CONNACK with this code, then the connection is closed.
            Refuse(u8),
            /// Closes the connection without an answer.
            Drop,
            Silent,
            /// Takes messages and never confirms one.
            NoAck,
            /// Takes the sign-in, and the connection is closed right after.
            ThenDrop,
        }

        /// A broker: the packets it got (first byte and body), how many connections it took and how it
        /// behaves now. It sends to every client what `send` is given, whatever it subscribed; a topic
        /// that begins with "refused" is refused.
        pub(crate) struct Stand {
            pub port: u16,
            pub got: Mutex<Vec<(u8, Vec<u8>)>>,
            pub connections: AtomicUsize,
            pub mood: Mutex<Mood>,
            out: broadcast::Sender<Vec<u8>>,
            end: broadcast::Sender<()>,
        }

        /// The text with its length at the start of `bytes`, and what follows.
        pub(crate) fn text(bytes: &[u8]) -> (String, &[u8]) {
            let length = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
            (String::from_utf8_lossy(&bytes[2..2 + length]).into_owned(), &bytes[2 + length..])
        }

        impl Stand {
            pub(crate) fn send(&self, topic: &str, payload: &str, retain: bool) {
                let message = Message { topic: topic.into(), payload: payload.as_bytes().to_vec(), qos: 0, retain };
                let _ = self.out.send(publish(&message, 0));
            }

            /// Ends every connection there is.
            pub(crate) fn drop_all(&self) {
                let _ = self.end.send(());
            }

            fn bodies(&self, kind: u8) -> Vec<(u8, Vec<u8>)> {
                self.got.lock().unwrap().iter().filter(|(first, _)| first >> 4 == kind).cloned().collect()
            }

            /// The topics of the SUBSCRIBE or UNSUBSCRIBE packets, in their order.
            pub(crate) fn subscribed(&self) -> Vec<String> {
                self.bodies(8).iter().map(|(_, body)| text(&body[2..]).0).collect()
            }

            pub(crate) fn unsubscribed(&self) -> Vec<String> {
                self.bodies(10).iter().map(|(_, body)| text(&body[2..]).0).collect()
            }

            /// Topic, payload, quality of service and retain of what was published to the broker.
            pub(crate) fn published(&self) -> Vec<(String, String, u8, bool)> {
                self.bodies(3).iter().map(|(first, body)| {
                    let (topic, rest) = text(body);
                    let qos = first >> 1 & 3;
                    let rest = if qos > 0 { &rest[2..] } else { rest };
                    (topic, String::from_utf8_lossy(rest).into_owned(), qos, first & 1 != 0)
                }).collect()
            }

            pub(crate) fn disconnects(&self) -> usize {
                self.bodies(14).len()
            }

            /// Takes one packet: what is answered; none: the connection is closed.
            fn take(&self, first: u8, body: Vec<u8>) -> Option<Vec<u8>> {
                self.got.lock().unwrap().push((first, body.clone()));
                let mood = *self.mood.lock().unwrap();
                if mood == Mood::Drop {
                    return None;
                }
                if mood == Mood::Silent {
                    return Some(vec![]);
                }
                Some(match first >> 4 {
                    1 => match mood {
                        Mood::Refuse(code) => vec![0x20, 2, 0, code],
                        _ => vec![0x20, 2, 0, 0],
                    },
                    8 => {
                        let (topic, rest) = text(&body[2..]);
                        vec![0x90, 3, body[0], body[1], if topic.starts_with("refused") || topic == "walled/#" { 0x80 } else { rest[0] }]
                    }
                    10 => vec![0xB0, 2, body[0], body[1]],
                    3 if first >> 1 & 3 == 1 && mood != Mood::NoAck => {
                        let (_, rest) = text(&body);
                        vec![0x40, 2, rest[0], rest[1]]
                    }
                    12 => vec![0xD0, 0],
                    14 => return None,
                    _ => vec![],
                })
            }
        }

        pub(crate) async fn stand_in() -> Arc<Stand> {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let stand = Arc::new(Stand { port: listener.local_addr().unwrap().port(), got: Default::default(), connections: Default::default(), mood: Mutex::new(Mood::Accept), out: broadcast::Sender::new(64), end: broadcast::Sender::new(4) });
            let held = stand.clone();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    held.connections.fetch_add(1, Ordering::SeqCst);
                    let stand = held.clone();
                    let (mut out, mut end) = (stand.out.subscribe(), stand.end.subscribe());
                    tokio::spawn(async move {
                        let mut bytes: Vec<u8> = vec![];
                        loop {
                            while let Ok(Some((first, head, length))) = header(&bytes) {
                                if bytes.len() < head + length {
                                    break;
                                }
                                let body: Vec<u8> = bytes.drain(..head + length).skip(head).collect();
                                let refused = first >> 4 == 1 && matches!(*stand.mood.lock().unwrap(), Mood::Refuse(_) | Mood::ThenDrop);
                                let Some(answer) = stand.take(first, body) else { return };
                                if stream.write_all(&answer).await.is_err() || refused {
                                    return;
                                }
                            }
                            bytes.reserve(1024);
                            tokio::select! {
                                read = stream.read_buf(&mut bytes) => if !matches!(read, Ok(n) if n > 0) {
                                    return;
                                },
                                Ok(packet) = out.recv() => if stream.write_all(&packet).await.is_err() {
                                    return;
                                },
                                _ = end.recv() => return,
                            }
                        }
                    });
                }
            });
            stand
        }
    }

    const CONNECTOR: &str = "6f1d2e4b-8c53-4a1f-9d22-0b7e3c8a5f69";

    fn message(qos: u8, retain: bool) -> Message {
        Message { topic: "a/b".into(), payload: b"hi".to_vec(), qos, retain }
    }

    #[test]
    fn the_packets_are_those_of_the_specification() {
        let id = client_id(Uuid::parse_str(CONNECTOR).unwrap());
        assert_eq!(id, "openxclient-6f1d2e4b");
        let mut wanted = vec![0x10, 0x3C, 0, 4, b'M', b'Q', b'T', b'T', 4, 0xEE, 0, 30, 0, 20];
        wanted.extend_from_slice(b"openxclient-6f1d2e4b");
        wanted.extend_from_slice(&[0, 11]);
        wanted.extend_from_slice(b"site/status");
        wanted.extend_from_slice(&[0, 7]);
        wanted.extend_from_slice(b"offline");
        wanted.extend_from_slice(&[0, 1, b'u', 0, 1, b'p']);
        assert_eq!(connect(&id, "u", Some("p"), Some("site/status")), wanted);
        assert_eq!(connect("c", "", None, None), [0x10, 13, 0, 4, b'M', b'Q', b'T', b'T', 4, 0x02, 0, 30, 0, 1, b'c']);
        assert_eq!(connect("c", "u", None, None)[9], 0x82, "a user without a password");
        assert_eq!(subscribe(1, "a/b", 1), [0x82, 8, 0, 1, 0, 3, b'a', b'/', b'b', 1]);
        assert_eq!(unsubscribe(2, "a/b"), [0xA2, 7, 0, 2, 0, 3, b'a', b'/', b'b']);
        assert_eq!(publish(&message(0, false), 7), [0x30, 7, 0, 3, b'a', b'/', b'b', b'h', b'i']);
        assert_eq!(publish(&message(1, true), 10), [0x33, 9, 0, 3, b'a', b'/', b'b', 0, 10, b'h', b'i']);
        assert_eq!(puback(10), [0x40, 2, 0, 10]);
        assert_eq!((PINGREQ, DISCONNECT), ([0xC0, 0], [0xE0, 0]));
        for (length, bytes) in [(0, vec![0]), (127, vec![0x7F]), (128, vec![0x80, 1]), (16_383, vec![0xFF, 0x7F]), (16_384, vec![0x80, 0x80, 1]), (2_097_152, vec![0x80, 0x80, 0x80, 1])] {
            let made = packet(0x30, &vec![0; length]);
            assert_eq!(made[1..=bytes.len()], bytes, "{length}");
            assert_eq!(header(&made), Ok(Some((0x30, 1 + bytes.len(), length))), "{length}");
        }
    }

    fn read(bytes: &[u8]) -> Result<Option<Packet>, &'static str> {
        let mut reader = Reader { buf: bytes.to_vec(), ..Reader::default() };
        reader.read()
    }

    #[test]
    fn a_packet_that_is_taken_shifts_nothing_until_none_is_left() {
        let mut reader = Reader { buf: vec![0xD0, 0, 0xD0, 0, 0xD0], ..Reader::default() };
        assert_eq!((reader.read(), reader.buf.len()), (Ok(Some(Packet::Pingresp)), 5));
        assert_eq!((reader.read(), reader.buf.len()), (Ok(Some(Packet::Pingresp)), 5));
        // The half packet at the end stays.
        assert_eq!((reader.read(), reader.buf.as_slice()), (Ok(None), [0xD0].as_slice()));
        reader.buf.push(0);
        assert_eq!(reader.read(), Ok(Some(Packet::Pingresp)));
    }

    #[test]
    fn packets_are_read_as_they_come_and_what_is_wrong_is_refused() {
        let whole = publish(&message(1, true), 10);
        let mut reader = Reader::default();
        for byte in &whole[..whole.len() - 1] {
            reader.buf.push(*byte);
            assert_eq!(reader.read(), Ok(None));
        }
        reader.buf.push(whole[whole.len() - 1]);
        assert_eq!(reader.read(), Ok(Some(Packet::Publish { topic: "a/b".into(), payload: b"hi".to_vec(), retain: true, id: Some(10) })));
        assert_eq!((reader.read(), reader.buf.len()), (Ok(None), 0));
        assert_eq!(read(&[0x20, 2, 0, 5]), Ok(Some(Packet::Connack { code: 5 })));
        assert_eq!(read(&[0x90, 3, 0, 1, 0x80]), Ok(Some(Packet::Suback { id: 1, codes: vec![0x80] })));
        assert_eq!(read(&[0x40, 2, 0, 1]), Ok(Some(Packet::Puback(1))));
        assert_eq!(read(&[0xD0, 0]), Ok(Some(Packet::Pingresp)));
        let wrong: [&[u8]; 9] = [
            &[0x30, 0xFF, 0xFF, 0xFF, 0xFF],
            &[0x20, 1, 0],
            &[0x00, 0],
            &[0x10, 0],
            // A topic longer than the packet, not UTF-8, quality 2 and 3.
            &[0x30, 3, 0, 9, b'a'],
            &[0x30, 3, 0, 1, 0xFF],
            &[0x34, 5, 0, 1, b'a', 0, 1],
            &[0x36, 5, 0, 1, b'a', 0, 1],
            // Only a message may be large.
            &[0x90, 0x80, 0x80, 0x10],
        ];
        for bytes in wrong {
            assert_eq!(read(bytes), Err(NOT_MQTT), "{bytes:?}");
        }
    }

    #[test]
    fn a_message_that_is_too_large_is_read_to_its_end_and_dropped() {
        let large = Message { topic: "a".into(), payload: vec![7; 300_000], qos: 1, retain: false };
        let mut bytes = publish(&large, 4);
        bytes.extend_from_slice(&[0xD0, 0]);
        let mut reader = Reader::default();
        let mut got = vec![];
        for chunk in bytes.chunks(4096) {
            reader.buf.extend_from_slice(chunk);
            while let Some(packet) = reader.read().unwrap() {
                got.push(packet);
            }
            assert!(reader.buf.len() <= 4096);
        }
        assert_eq!(got, [Packet::TooLarge { id: Some(4) }, Packet::Pingresp]);
    }

    #[test]
    fn topics_match_and_cover_as_the_specification_says() {
        for (filter, topic, yes) in [
            ("a/b", "a/b", true),
            ("a/b", "a/b/c", false),
            ("a/+", "a/b", true),
            ("a/+", "a/", true),
            ("a/+", "a", false),
            ("a/#", "a", true),
            ("a/#", "a/b/c", true),
            ("#", "a/b", true),
            ("+/+", "/a", true),
            ("#", "$SYS/up", false),
            ("+/up", "$SYS/up", false),
            ("$SYS/#", "$SYS/up", true),
            ("A", "a", false),
        ] {
            assert_eq!(matches(filter, topic), yes, "{filter} {topic}");
        }
        for (a, b, yes) in [("a/#", "a/b", true), ("a/#", "a", true), ("a/#", "a/+/c", true), ("a/+", "a/b", true), ("a/+", "a/#", false), ("a/b", "a/+", false), ("#", "+/#", true), ("+/#", "#", false), ("#", "$SYS/x", false), ("a/+/c", "a/b/+", false)] {
            assert_eq!(covers(a, b), yes, "{a} {b}");
        }
        assert!(wildcards_ok("a/+/#") && wildcards_ok("#") && wildcards_ok("+"));
        assert!(!wildcards_ok("a/#/b") && !wildcards_ok("a+/b") && !wildcards_ok("a/b#"));
        assert!(topic_ok("a/b") && !topic_ok("a/+") && !topic_ok("") && !topic_ok(&"a".repeat(TOPIC_AT_MOST + 1)));
        let wanted = [("a/b", 1), ("a/#", 0), ("c", 0), ("c", 1), ("+/x", 0), ("a/x", 0)];
        assert_eq!(subscriptions(wanted.into_iter(), &HashSet::new()), BTreeMap::from([("+/x".to_string(), 0), ("a/#".to_string(), 1), ("c".to_string(), 1)]));
        // A refused one covers nothing and keeps the quality it took.
        let refused = HashSet::from(["a/#".to_string()]);
        assert_eq!(subscriptions([("a/#", 0), ("a/b", 1)].into_iter(), &refused), BTreeMap::from([("a/#".to_string(), 1), ("a/b".to_string(), 1)]));
    }

    #[test]
    fn a_node_picks_from_the_message_and_the_topic() {
        let pick = |name: &str, from, path: &str| Pick { name: name.into(), from, path: path.into() };
        let node = Waiting { picks: vec![pick("state", PickFrom::Json, "door.state"), pick("all", PickFrom::Text, ""), pick("room", PickFrom::Topic, "2"), pick("topic", PickFrom::Topic, ""), pick("none", PickFrom::Topic, "9")], ..Waiting::default() };
        let values = |payload: &[u8]| node.pick(&Arrived::new("site/hall/door", payload)).into_iter().map(|(_, v)| v).collect::<Vec<_>>();
        let text = |t: &str| Some(t.to_string());
        assert_eq!(values(br#"{"door":{"state":"open"}}"#), [text("open"), text(r#"{"door":{"state":"open"}}"#), text("hall"), text("site/hall/door"), None]);
        assert_eq!(values(&[0xFF, 0xFE]), [None, None, text("hall"), text("site/hall/door"), None]);
    }

    #[test]
    fn the_two_nodes_are_checked_with_a_sentence_each() {
        let waiting = |topic: &str| Waiting { topic: topic.into(), ..Waiting::default() }.tidy_and_check("N");
        assert_eq!(waiting(" site/+/door "), Ok(()));
        assert_eq!(waiting("a/#/b"), Err("The topic of \"N\" may have + only as a whole level and # only as the last one.".into()));
        assert_eq!(waiting("$share/g/a"), Err("The topic of \"N\" cannot begin with $share.".into()));
        assert_eq!(waiting(&"a".repeat(301)), Err("The topic of \"N\" is at most 300 characters, on one line.".into()));
        let mut wrong = Waiting { picks: vec![Pick { name: "x".into(), from: PickFrom::Topic, path: "0".into() }], ..Waiting::default() };
        assert_eq!(wrong.tidy_and_check("N"), Err("“x” of \"N\" names a level of the topic by its number, from 1.".into()));
        assert_eq!(Sending { topic: "a/+".into(), ..Sending::default() }.tidy_and_check("N"), Err("The topic of \"N\" is one topic: + and # are only for listening.".into()));
        assert_eq!(Waiting::default().lacks(), Some("a connector"));
        assert_eq!(Waiting { connector: CONNECTOR.into(), ..Waiting::default() }.lacks(), Some("a topic"));
    }

    #[test]
    fn the_topic_of_a_data_point_is_checked_and_a_message_read_by_its_kind() {
        let checked = |topic: &str, qos, path: &str, stale| Topic { topic: topic.into(), qos, path: path.into(), stale, ..Topic::default() }.tidy_and_check("N");
        assert_eq!(checked(" site/a ", 1, " a.b[0] ", 10_080), Ok(()));
        let one = "The topic of \"N\" is one topic of 1 to 300 characters, without + and #.";
        for wrong in ["", "a/+", "a/#", "a\nb", &"a".repeat(301)] {
            assert_eq!(checked(wrong, 0, "", 0), Err(one.into()), "{wrong:?}");
        }
        assert_eq!(checked("$share/g/a", 0, "", 0), Err("The topic of \"N\" cannot begin with $share.".into()));
        assert_eq!(checked("a", 2, "", 0), Err("The quality of service of \"N\" is 0 or 1.".into()));
        assert!(checked("a", 0, "a..b", 0).unwrap_err().starts_with("The path of “value” of \"N\" is written like"));
        assert_eq!(checked("a", 0, "", 10_081), Err("\"N\" is old after 0 to 10080 minutes without a message.".into()));
        assert!(serde_json::from_value::<Topic>(serde_json::json!({ "topic": "a", "retain": true })).is_err());

        let value = |path: &str, kind, payload: &str| Topic { path: path.into(), ..Topic::default() }.value(&Arrived::new("a", payload.as_bytes()), kind);
        assert_eq!(value("", PointKind::Number, " 21.5\n"), Ok(Now::Number(21.5)));
        assert_eq!(value("", PointKind::Switch, "ON"), Ok(Now::Switch(true)));
        assert_eq!(value("a.b", PointKind::Switch, r#"{"a":{"b":false}}"#), Ok(Now::Switch(false)));
        assert_eq!(value("", PointKind::Text, &"x".repeat(300)), Ok(Now::Text("x".repeat(200))));
        for (path, kind, payload, said) in [("", PointKind::Number, "warm", "The message is not a number"), ("", PointKind::Number, "1e13", "The number is too large"), ("a", PointKind::Number, r#"{"a":-2e12}"#, "The number is too large"), ("", PointKind::Switch, "2", "The message is not on or off"), ("battery", PointKind::Number, r#"{"a":1}"#, "The message has no “battery”"), ("battery", PointKind::Number, "7", "The message has no “battery”"), ("a", PointKind::Number, "{", "The message is not JSON"), ("", PointKind::Text, "", "The message is empty or not text")] {
            assert_eq!(value(path, kind, payload), Err(said.into()), "{path} {payload}");
        }
    }

    #[test]
    fn a_topic_has_a_factor_words_of_its_own_and_a_topic_it_is_sent_to() {
        let checked = |change: fn(&mut Topic)| {
            let mut one = Topic { topic: "a".into(), ..Topic::default() };
            change(&mut one);
            one.tidy_and_check("N").map(|()| one)
        };
        // One stored before there was a factor has none.
        assert_eq!(serde_json::from_value::<Topic>(serde_json::json!({ "topic": "a" })).unwrap(), checked(|_| {}).unwrap());
        assert_eq!(checked(|t| t.to = " a/set ".into()).unwrap().to, "a/set");
        for (change, said) in [
            ((|t| t.factor = 0.0) as fn(&mut Topic), "The factor of \"N\" is a number other than 0."),
            (|t| t.factor = f64::NAN, "The factor of \"N\" is a number other than 0."),
            (|t| t.on = "OFF".into(), "The words for on and off of \"N\" are the same."),
            (|t| (t.on, t.off) = ("Open".into(), "open".into()), "The words for on and off of \"N\" are the same."),
            (|t| t.off = "x".repeat(41), "The words for on and off of \"N\" are at most 40 characters each."),
            (|t| t.to = "a/+".into(), "\"N\" is sent to one topic of 1 to 300 characters, without + and #."),
        ] {
            assert_eq!(checked(change), Err(said.into()));
        }
        let read = |topic: &Topic, kind, payload: &str| topic.value(&Arrived::new("a", payload.as_bytes()), kind);
        let sent = |topic: &Topic, wanted: Now| topic.message(&wanted).map(|m| (m.topic, String::from_utf8(m.payload).unwrap(), m.qos, m.retain));
        let tenth = checked(|t| (t.factor, t.to, t.qos) = (0.1, "a/set".into(), 1)).unwrap();
        assert_eq!(read(&tenth, PointKind::Number, "217"), Ok(Now::Number(21.7)));
        assert_eq!(sent(&tenth, Now::Number(21.7)), Some(("a/set".into(), "217".into(), 1, false)));
        assert_eq!(sent(&Topic { factor: 1e-300, ..tenth.clone() }, Now::Number(1e12)), None);
        let door = checked(|t| (t.on, t.off) = ("OPEN".into(), "CLOSED".into())).unwrap();
        assert_eq!((read(&door, PointKind::Switch, "open"), read(&door, PointKind::Switch, "CLOSED")), (Ok(Now::Switch(true)), Ok(Now::Switch(false))));
        assert_eq!(read(&door, PointKind::Switch, "on"), Err("The message is not on or off".into()));
        assert_eq!((sent(&door, Now::Switch(true)).unwrap().1, sent(&door, Now::Switch(false)).unwrap().1), ("OPEN".into(), "CLOSED".into()));
        // A contact that says 0 for on; and one word alone, the other is the usual one.
        let turned = checked(|t| (t.on, t.off) = ("0".into(), "1".into())).unwrap();
        assert_eq!((read(&turned, PointKind::Switch, "0"), read(&turned, PointKind::Switch, "1")), (Ok(Now::Switch(true)), Ok(Now::Switch(false))));
        let one = checked(|t| t.on = "open".into()).unwrap();
        assert_eq!((read(&one, PointKind::Switch, "open"), read(&one, PointKind::Switch, "false"), read(&one, PointKind::Switch, "true").is_err()), (Ok(Now::Switch(true)), Ok(Now::Switch(false)), true));
        let plain = checked(|_| {}).unwrap();
        assert_eq!((sent(&plain, Now::Switch(true)).unwrap().1, sent(&plain, Now::Text("a b".into())).unwrap().1), ("on".into(), "a b".into()));
        let mut kept = Topic { factor: 2.0, ..door };
        kept.fit(PointKind::Text);
        assert_eq!(kept, plain);
    }

    #[tokio::test]
    async fn one_message_is_read_over_a_connection_of_its_own() {
        let stand = broker::stand_in().await;
        let settings = at(stand.port);
        let teller = stand.clone();
        let told = tokio::spawn(async move {
            while !teller.subscribed().contains(&"a/b".to_string()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            teller.send("a/b", "7", true);
        });
        assert_eq!(hear(&settings, "a/b", 0).await, Ok(b"7".to_vec()));
        told.await.unwrap();
        assert_eq!(hear(&settings, "quiet", 0).await, Err(NONE_CAME.to_string()));
        assert_eq!(hear(&settings, "refused/a", 0).await, Err(REFUSED_TOPIC.to_string()));
        assert_eq!((stand.published(), stand.disconnects()), (vec![], 3), "no status topic");
    }

    #[test]
    fn every_value_of_a_message_is_found_with_its_path_and_what_it_would_hold() {
        let of = |payload: &str| values_in("a", payload.as_bytes());
        let text = |t: &str| Now::Text(t.into());
        assert_eq!(of("21.5"), [(String::new(), Now::Number(21.5))]);
        assert_eq!(of("on"), [(String::new(), Now::Switch(true))]);
        assert_eq!(of("Open until 18:00"), [(String::new(), text("Open until 18:00"))]);
        assert_eq!(of(r#"{"b":{"low":false,"level":87},"list":[1,{"x":"y"}],"none":null,"a b":{"/":1}}"#).into_iter().filter(|(path, _)| !path.contains(' ')).collect::<Vec<_>>(),
            [("b.low".into(), Now::Switch(false)), ("b.level".into(), Now::Number(87.0)), ("list[0]".into(), Now::Number(1.0)), ("list[1].x".into(), text("y"))]);
        assert!(of("").is_empty() && of("{}").is_empty() && values_in("a", &[0xff, 0xfe]).is_empty());
        assert_eq!(of(&format!("[{}1]", "1,".repeat(300))).len(), FOUND_IN_ONE);
    }

    #[test]
    fn a_position_is_taken_from_a_message_only_with_both_fields_there_and_within_their_limits() {
        let kind = PointKind::Object(&crate::points::POSITION);
        let mut topic = Topic { topic: "site/d".into(), paths: vec![" at.lat".into(), "at.lon ".into()], path: "x".into(), to: "y".into(), factor: 2.0, ..Topic::default() };
        topic.fit(kind);
        topic.tidy_and_check("Drone").unwrap();
        assert_eq!((topic.path.as_str(), topic.to.as_str(), topic.factor, topic.paths.join(" ")), ("", "", 1.0, "at.lat at.lon".to_string()));
        let of = |payload: &str| {
            let message = Arrived::new("site/d", payload.as_bytes());
            (topic.value(&message, kind), topic.left_out(&message))
        };
        assert_eq!(of(r#"{"at":{"lat":48.5,"lon":"16.25"}}"#), (Ok(Now::Object(&crate::points::POSITION, vec![48.5, 16.25])), false));
        assert_eq!(of(r#"{"at":{"lat":48.5}}"#), (Err("The message has no “at.lon”".to_string()), true));
        assert_eq!(of(r#"{"at":{"lat":91,"lon":1}}"#), (Err("Latitude is a number from -90 to 90".to_string()), false));
        assert_eq!(of(r#"{"at":{"lat":1,"lon":"east"}}"#), (Err("The longitude of the message is not a number".to_string()), false));
        assert!(of("48.5").0.is_err() && of("").0.is_err());
        topic.fit(PointKind::Number);
        assert!(topic.paths.is_empty());
    }

    #[tokio::test]
    async fn topics_are_looked_for_over_a_connection_of_its_own() {
        let stand = broker::stand_in().await;
        let settings = at(stand.port);
        let teller = stand.clone();
        let told = tokio::spawn(async move {
            while teller.subscribed().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            teller.send("site/a", r#"{"t":1}"#, true);
            teller.send("site/a", r#"{"t":2,"on":true}"#, false);
            teller.send("other/b", "5", false);
        });
        let found = find(&settings, "site/#").await.unwrap();
        told.await.unwrap();
        assert_eq!(found.values.into_iter().collect::<Vec<_>>(), [(("site/a".into(), "on".into()), Now::Switch(true)), (("site/a".into(), "t".into()), Now::Number(2.0))]);
        assert!(!found.more && find(&settings, "quiet").await.unwrap().values.is_empty());
        assert_eq!(find(&settings, "refused/#").await.unwrap_err(), REFUSED_TOPIC);
        assert_eq!((stand.published(), stand.disconnects()), (vec![], 3), "no status topic");
        assert!(filter_says("#").is_ok() && filter_says("site/+/a").is_ok());
        for wrong in ["", "a#", "#/a", "a\nb", "$share/g/a"] {
            assert!(filter_says(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_value_never_adds_a_level_to_a_topic() {
        let node = Sending { topic: "site/{source}/x".into(), body: "{source}".into(), content: Content::Json, ..Sending::default() };
        let with = |source: &str| node.filled(&xhttp::Values { source: source.into(), ..Default::default() });
        let made = with("a/b+#\"").unwrap();
        assert_eq!((made.topic.as_str(), made.payload.as_slice()), ("site/a_b__\"/x", br#"a/b+#\""#.as_slice()));
        assert_eq!(with(""), Err("A place in the topic is empty once it is filled".into()));
        assert!(with(&"a".repeat(400)).is_err());
    }

    #[test]
    fn a_broker_never_shows_its_password() {
        let broker = Broker { host: "192.0.2.20".into(), port: 1883, tls: false, any_certificate: false, user: "u".into(), password: xhttp::Secret { value: "Invented-Pw-1".into(), sealed: "Invented-Sealed".into(), set: true }, status_topic: String::new(), client_id: "c".into() };
        let shown = format!("{broker:?}");
        assert!(!shown.contains("Invented"), "{shown}");
    }

    fn at(port: u16) -> Broker {
        Broker { host: "127.0.0.1".into(), port: port.into(), tls: false, any_certificate: false, user: String::new(), password: Default::default(), status_topic: "oxc/status".into(), client_id: "openxclient-test".into() }
    }

    #[tokio::test]
    async fn one_message_over_a_connection_of_its_own_says_how_it_went() {
        use broker::Mood;
        let stand = broker::stand_in().await;
        let broker = at(stand.port);
        assert_eq!(once(&broker, Some(&message(1, false))).await, Ok(()));
        assert_eq!(once(&broker, Some(&message(0, false))).await, Ok(()));
        assert_eq!(once(&broker, None).await, Ok(()));
        assert_eq!(stand.published().iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["a/b", "a/b"], "no status topic");
        assert_eq!(stand.disconnects(), 3);
        for (mood, said) in [(Mood::Refuse(4), "The broker refused the user name or password"), (Mood::Refuse(5), "The broker refused the sign-in. Check the user name and password"), (Mood::Refuse(2), "The broker refused the client id"), (Mood::Drop, CLOSED), (Mood::Silent, SILENT), (Mood::NoAck, NOT_CONFIRMED)] {
            *stand.mood.lock().unwrap() = mood;
            assert_eq!(once(&broker, Some(&message(1, false))).await, Err(said.to_string()), "{mood:?}");
        }
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = free.local_addr().unwrap().port();
        drop(free);
        assert_eq!(once(&at(closed), None).await, Err(UNREACHABLE.to_string()));
    }
}
