//! SNMP versions 1 and 2c for XRules, without a crate: what a data point of a connector reads and writes with its check
//! (`Item`), the trigger node "A trap arrives" (`Waiting`), the messages (BER) and the requests to the devices
//! (`Agents`). Neither version has a sign-in worth the name or encryption, and what arrives is read as that of a
//! stranger: never more than a packet may have, every length checked.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;
use tokio::time::Instant;
use uuid::Uuid;

use crate::points::{valid, Now, PointKind, TEXT_MOST};
use crate::xhttp::{self, Picked, PICKS_AT_MOST};
use crate::xmodbus::{device_of, round, Fault, Reckoned};
use crate::xrules::{as_number, chosen};

/// A packet that arrives, whole.
pub const PACKET_AT_MOST: usize = 8192;
/// Variables of one message.
pub const VARS_AT_MOST: usize = 32;
/// Numbers of an OID that arrives.
const ARCS_AT_MOST: usize = 128;
/// Numbers and characters of an OID that is typed.
pub const OID_ARCS_AT_MOST: usize = 64;
pub const OID_CHARS_AT_MOST: usize = 255;
pub const COMMUNITY_AT_MOST: usize = 64;
/// Values asked for in one request.
pub const GROUP_AT_MOST: usize = 20;
/// Rows of "Find values", and the characters of a value in one.
pub const WALK_ROWS_AT_MOST: usize = 500;
pub const WALK_VALUE_AT_MOST: usize = 100;
/// Where "Find values" begins when nothing else is said.
pub const WALK_FROM: &str = "1.3.6.1.2.1";
pub const DEVICES_AT_MOST: usize = 32;
const BULK: i64 = 20;
const WALK_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 8 } else { 10 });
const RESOLVE_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 3000 });
const ANSWER_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 3000 });
/// How long a request waits for the requests before it to the same device: one that gets no answer takes twice
/// `ANSWER_WITHIN`.
const TURN_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 3000 } else { 10_000 });

/// `sysUpTime.0`.
pub const UPTIME: [u32; 9] = [1, 3, 6, 1, 2, 1, 1, 3, 0];
/// `snmpTrapOID.0`.
const TRAP_OID: [u32; 11] = [1, 3, 6, 1, 6, 3, 1, 1, 4, 1, 0];
/// The six generic traps of version 1 lie under this (RFC 3584).
const GENERIC_TRAPS: [u32; 9] = [1, 3, 6, 1, 6, 3, 1, 1, 5];

pub const GET: u8 = 0xA0;
pub const GET_NEXT: u8 = 0xA1;
pub const RESPONSE: u8 = 0xA2;
pub const SET: u8 = 0xA3;
const TRAP_V1: u8 = 0xA4;
pub const GET_BULK: u8 = 0xA5;
const INFORM: u8 = 0xA6;
const TRAP_V2: u8 = 0xA7;

const NO_NAME: &str = "The name of the device could not be looked up";
const NOT_CALLABLE: &str = "This address cannot be called";
const UNREACHABLE: &str = "The device could not be reached";
pub const SILENT: &str = "The device did not answer in time";
const SILENT_WRITE: &str = "The device did not answer in time. It may have been written all the same";
const BUSY: &str = "The device is busy with other requests";
const CANNOT_READ: &str = "The stored community cannot be read. Type it again at the connector";
pub const NO_SUCH: &str = "The device has no such value";
const NOT_A_NUMBER: &str = "The value is a text, not a number";
const NOT_NUMERIC: &str = "The device holds something that is not a number";
const NOT_A_TEXT: &str = "The value is a number, not a text";
const TOO_LARGE: &str = "The number is too large";
const UNFIT: &str = "This action does not fit the kind of its data point";

// ---------- object identifiers

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Oid(pub Vec<u32>);

impl fmt::Display for Oid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, arc) in self.0.iter().enumerate() {
            if at > 0 {
                f.write_str(".")?;
            }
            write!(f, "{arc}")?;
        }
        Ok(())
    }
}

impl Oid {
    /// Numbers with dots, a leading dot allowed: 2 to `OID_ARCS_AT_MOST` of them, the first 0 to 2 (and the second
    /// under 40 where the first is 0 or 1, as a message can only hold that).
    pub fn parse(text: &str) -> Option<Oid> {
        let text = text.trim();
        if text.len() > OID_CHARS_AT_MOST {
            return None;
        }
        let text = text.strip_prefix('.').unwrap_or(text);
        let mut arcs = vec![];
        for part in text.split('.') {
            if part.is_empty() || arcs.len() >= OID_ARCS_AT_MOST || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            arcs.push(part.parse::<u32>().ok()?);
        }
        match arcs[..] {
            [0 | 1, second, ..] if second < 40 => {}
            [2, second, ..] if second <= u32::MAX - 80 => {}
            _ => return None,
        }
        Some(Oid(arcs))
    }

    /// It is `other` or lies under it.
    pub fn under(&self, other: &Oid) -> bool {
        self.0.starts_with(&other.0)
    }
}

// ---------- values

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Integer(i64),
    Bytes(Vec<u8>),
    Null,
    Oid(Oid),
    Ip([u8; 4]),
    Counter32(u32),
    Gauge32(u32),
    TimeTicks(u32),
    Opaque(Vec<u8>),
    Counter64(u64),
    NoSuchObject,
    NoSuchInstance,
    EndOfMibView,
}

/// The type of a value, which a number is written with again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Integer,
    Bytes,
    Null,
    Oid,
    Ip,
    Counter32,
    Gauge32,
    TimeTicks,
    Opaque,
    Counter64,
    Missing,
}

impl Sort {
    /// As a page names it.
    pub fn word(self) -> &'static str {
        match self {
            Sort::Integer => "INTEGER",
            Sort::Bytes => "OCTET STRING",
            Sort::Null => "NULL",
            Sort::Oid => "OBJECT IDENTIFIER",
            Sort::Ip => "IpAddress",
            Sort::Counter32 => "Counter32",
            Sort::Gauge32 => "Gauge32",
            Sort::TimeTicks => "TimeTicks",
            Sort::Opaque => "Opaque",
            Sort::Counter64 => "Counter64",
            Sort::Missing => "no value",
        }
    }
}

/// An OCTET STRING as text, when it can be read as one: UTF-8 without control characters, but for line breaks and
/// tabs, which become spaces, and zeros at the end, which are left out.
fn readable(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |at| at + 1);
    let text = std::str::from_utf8(bytes.get(..end)?).ok()?;
    let text: String = text.chars().map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c }).collect();
    (!text.chars().any(char::is_control)).then_some(text)
}

/// Else as hexadecimal pairs; no more than `most` characters either way.
fn shown_bytes(bytes: &[u8], most: usize) -> String {
    match readable(bytes) {
        Some(text) => text.chars().take(most).collect(),
        None => bytes.iter().take(most.div_ceil(3)).map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ").chars().take(most).collect(),
    }
}

impl Val {
    pub fn sort(&self) -> Sort {
        match self {
            Val::Integer(_) => Sort::Integer,
            Val::Bytes(_) => Sort::Bytes,
            Val::Null => Sort::Null,
            Val::Oid(_) => Sort::Oid,
            Val::Ip(_) => Sort::Ip,
            Val::Counter32(_) => Sort::Counter32,
            Val::Gauge32(_) => Sort::Gauge32,
            Val::TimeTicks(_) => Sort::TimeTicks,
            Val::Opaque(_) => Sort::Opaque,
            Val::Counter64(_) => Sort::Counter64,
            Val::NoSuchObject | Val::NoSuchInstance | Val::EndOfMibView => Sort::Missing,
        }
    }

    /// As text: a number as written, of at most `most` characters; none: there is no value.
    pub fn shown(&self, most: usize) -> Option<String> {
        let text = match self {
            Val::Integer(v) => v.to_string(),
            Val::Counter32(v) | Val::Gauge32(v) | Val::TimeTicks(v) => v.to_string(),
            Val::Counter64(v) => v.to_string(),
            Val::Bytes(b) | Val::Opaque(b) => shown_bytes(b, most),
            Val::Oid(oid) => oid.to_string(),
            Val::Ip([a, b, c, d]) => format!("{a}.{b}.{c}.{d}"),
            Val::Null => String::new(),
            Val::NoSuchObject | Val::NoSuchInstance | Val::EndOfMibView => return None,
        };
        Some(text.chars().take(most).collect())
    }

    fn number(&self) -> Result<f64, &'static str> {
        match self {
            Val::Integer(v) => Ok(*v as f64),
            Val::Counter32(v) | Val::Gauge32(v) | Val::TimeTicks(v) => Ok(f64::from(*v)),
            Val::Counter64(v) => Ok(*v as f64),
            Val::Bytes(b) => readable(b).and_then(|text| as_number(text.trim())).ok_or(NOT_A_NUMBER),
            Val::Oid(_) | Val::Ip(_) => Err(NOT_A_NUMBER),
            Val::Null | Val::Opaque(_) => Err(NOT_NUMERIC),
            Val::NoSuchObject | Val::NoSuchInstance | Val::EndOfMibView => Err(NO_SUCH),
        }
    }
}

// ---------- what a data point reads and writes

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Version {
    #[serde(rename = "1")]
    V1,
    #[default]
    #[serde(rename = "2c")]
    V2c,
}

impl Version {
    /// As a message says it.
    fn code(self) -> i64 {
        match self {
            Version::V1 => 0,
            Version::V2c => 1,
        }
    }
}

/// What a data point of an SNMP connector reads, and writes where `writable`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    pub oid: String,
    /// Seconds between two readings.
    pub every: u32,
    /// A number of the device is multiplied with this.
    pub factor: f64,
    pub writable: bool,
}

impl Default for Item {
    fn default() -> Item {
        Item { oid: String::new(), every: 30, factor: 1.0, writable: false }
    }
}

impl Item {
    /// What a point of `kind` has no use for is as in a new one.
    pub fn fit(&mut self, kind: PointKind) {
        if kind != PointKind::Number {
            self.factor = 1.0;
        }
    }

    pub fn tidy_and_check(&mut self, name: &str) -> Result<(), String> {
        let oid = Oid::parse(&self.oid).ok_or_else(|| format!("The OID of \"{name}\" is 2 to {OID_ARCS_AT_MOST} numbers with dots, such as 1.3.6.1.2.1.1.3.0, the first 0 to 2."))?;
        self.oid = oid.to_string();
        if !self.factor.is_finite() || self.factor == 0.0 {
            return Err(format!("The factor of \"{name}\" is a number other than 0."));
        }
        if !(1..=3600).contains(&self.every) {
            return Err(format!("\"{name}\" is read every 1 to 3600 seconds."));
        }
        Ok(())
    }

    /// Whether both read the same: then a value of one is one of the other.
    pub fn same_thing(&self, other: &Item) -> bool {
        (&self.oid, self.factor) == (&other.oid, other.factor)
    }

    pub fn object(&self) -> Result<Oid, Fault> {
        Oid::parse(&self.oid).ok_or_else(|| Fault::Link(NOT_CALLABLE.to_string()))
    }

    /// What the point of `kind` takes of what the device holds, else why not.
    pub fn value(&self, got: &Val, kind: PointKind) -> Result<Now, String> {
        if got.sort() == Sort::Missing {
            return Err(NO_SUCH.to_string());
        }
        match kind {
            PointKind::Number => {
                let value = got.number()? * self.factor;
                let value = value.is_finite().then(|| round(value)).filter(|v| valid(*v)).ok_or(TOO_LARGE)?;
                Ok(Now::Number(value))
            }
            PointKind::Text => match got {
                Val::Bytes(_) | Val::Oid(_) | Val::Ip(_) => Ok(Now::Text(got.shown(TEXT_MOST).unwrap_or_default())),
                _ => Err(NOT_A_TEXT.to_string()),
            },
            PointKind::Switch | PointKind::Object(_) => Err(UNFIT.to_string()),
        }
    }

    /// What is sent to write `wanted`, and what is said when the device took it. A number goes with the type `sort`
    /// the value had when it was read. `from` names the picked value it is, when it is one.
    pub fn ask(&self, wanted: &Now, from: Option<&str>, sort: Sort) -> Result<(Val, String), String> {
        let value = match wanted {
            Now::Text(text) => return Ok((Val::Bytes(text.as_bytes().to_vec()), format!("Written: {wanted}"))),
            Now::Number(value) => *value,
            Now::Switch(_) | Now::Object(..) => return Err(UNFIT.to_string()),
        };
        let raw = round(value / self.factor);
        // What arrived is not repeated: this sentence goes into the log of the service.
        let what = || from.map_or_else(|| Now::Number(raw).to_string(), |from| format!("“{from}”"));
        let whole = raw.round();
        let fits = |least: f64, most: f64| (least..=most).contains(&whole).then_some(whole).ok_or_else(|| format!("{} does not fit {}", what(), sort.word()));
        let (sent, held) = match sort {
            Sort::Integer => (Val::Integer(fits(f64::from(i32::MIN), f64::from(i32::MAX))? as i64), whole),
            Sort::Gauge32 => (Val::Gauge32(fits(0.0, f64::from(u32::MAX))? as u32), whole),
            // A number written as text keeps its decimals.
            Sort::Bytes if raw.is_finite() => (Val::Bytes(Now::Number(raw).to_string().into_bytes()), raw),
            Sort::Counter32 | Sort::Counter64 => return Err("A counter cannot be written".to_string()),
            Sort::TimeTicks => return Err("TimeTicks cannot be written".to_string()),
            _ => return Err(format!("A number cannot be written to a value of the type {}", sort.word())),
        };
        Ok((sent, format!("Written: {}", Now::Number(round(held * self.factor)))))
    }

    /// What Activity says of a write of `what`, at the connector `name`. A picked value stays a place.
    pub fn detail(&self, name: &str, agent: &Agent, what: &str) -> String {
        format!("{name} ({}) {}: {what}", agent.device(), self.oid)
    }
}

// ---------- the node "A trap arrives"

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct TrapPick {
    pub name: String,
    pub oid: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Waiting {
    /// The id of the SNMP connector (connectors.rs); empty: none chosen.
    pub connector: String,
    /// The trap's OID is this or lies under it; empty: every trap.
    pub oid: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<TrapPick>,
}

impl Waiting {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        chosen(&mut self.connector, "connector", node)?;
        let object = |text: &mut String| -> Result<(), String> {
            *text = text.trim().to_string();
            if !text.is_empty() {
                let oid = Oid::parse(text).ok_or_else(|| format!("An OID of \"{node}\" is 2 to {OID_ARCS_AT_MOST} numbers with dots, such as 1.3.6.1.6.3.1.1.5, the first 0 to 2."))?;
                *text = oid.to_string();
            }
            Ok(())
        };
        object(&mut self.oid)?;
        for pick in &mut self.picks {
            pick.name = pick.name.trim().to_string();
            object(&mut pick.oid)?;
        }
        // A row added and left empty says nothing.
        self.picks.retain(|p| !(p.name.is_empty() && p.oid.is_empty()));
        if self.picks.len() > PICKS_AT_MOST {
            return Err(format!("\"{node}\" picks at most {PICKS_AT_MOST} values."));
        }
        let mut names = HashSet::new();
        for pick in &self.picks {
            xhttp::check_pick_name(&mut names, &pick.name, node)?;
        }
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.connector.is_empty() {
            return Some("a connector");
        }
        self.picks.iter().any(|p| p.oid.is_empty()).then_some("an OID for each value it picks")
    }

    pub fn takes(&self, trap: &Trap) -> bool {
        self.oid.is_empty() || Oid::parse(&self.oid).is_some_and(|wanted| trap.oid.under(&wanted))
    }

    /// The values of this node out of a trap.
    pub fn pick(&self, trap: &Trap) -> Vec<Picked> {
        let one = |pick: &TrapPick| -> Option<String> {
            let wanted = Oid::parse(&pick.oid)?;
            let var = trap.vars.iter().find(|v| v.oid.under(&wanted))?;
            var.value.shown(xhttp::PICKED_AT_MOST).map(|text| xhttp::picked(&text))
        };
        self.picks.iter().map(|p| (p.name.clone(), one(p))).collect()
    }
}

// ---------- the messages

#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub oid: Oid,
    pub value: Val,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pdu {
    pub kind: u8,
    pub request: i64,
    /// The error status; of a GETBULK the non-repeaters.
    pub status: i64,
    /// The error index; of a GETBULK the max-repetitions.
    pub index: i64,
    pub vars: Vec<Var>,
}

#[derive(Debug, PartialEq)]
pub enum Body {
    Pdu(Pdu),
    TrapV1 { enterprise: Oid, generic: i64, specific: i64, vars: Vec<Var> },
}

#[derive(Debug, PartialEq)]
pub struct Message {
    pub version: i64,
    pub community: Vec<u8>,
    pub body: Body,
}

/// A trap as a rule hears it.
#[derive(Debug, PartialEq)]
pub struct Trap {
    pub oid: Oid,
    pub vars: Vec<Var>,
}

/// The community and the trap of a packet; none: it is none, also an inform, which is not answered.
pub fn trap_of(bytes: &[u8]) -> Option<(Vec<u8>, Trap)> {
    let message = decode(bytes)?;
    let trap = match (message.version, message.body) {
        (0, Body::TrapV1 { enterprise, generic, specific, vars }) => {
            let oid = match generic {
                0..=5 => {
                    let mut arcs = GENERIC_TRAPS.to_vec();
                    arcs.push(u32::try_from(generic).ok()? + 1);
                    Oid(arcs)
                }
                6 => {
                    let mut arcs = enterprise.0;
                    arcs.extend([0, u32::try_from(specific).ok()?]);
                    Oid(arcs)
                }
                _ => return None,
            };
            Trap { oid, vars }
        }
        (1, Body::Pdu(pdu)) if pdu.kind == TRAP_V2 => {
            let Some(Var { oid, value: Val::Oid(named) }) = pdu.vars.get(1) else { return None };
            if oid.0 != TRAP_OID {
                return None;
            }
            Trap { oid: named.clone(), vars: pdu.vars }
        }
        _ => return None,
    };
    Some((message.community, trap))
}

// ---------- BER

fn put(tag: u8, content: &[u8], out: &mut Vec<u8>) {
    out.push(tag);
    let length = content.len();
    match (u8::try_from(length), u16::try_from(length)) {
        (Ok(short), _) if short < 128 => out.push(short),
        (Ok(one), _) => out.extend([0x81, one]),
        (_, long) => {
            out.push(0x82);
            // Nothing we send is longer.
            out.extend(long.unwrap_or(u16::MAX).to_be_bytes());
        }
    }
    out.extend_from_slice(content);
}

/// Two's complement in as few bytes as it takes.
fn signed(value: i64) -> Vec<u8> {
    let mut bytes = value.to_be_bytes().to_vec();
    while matches!(bytes[..], [0x00, next, ..] if next < 0x80) || matches!(bytes[..], [0xFF, next, ..] if next >= 0x80) {
        bytes.remove(0);
    }
    bytes
}

fn unsigned(value: u64) -> Vec<u8> {
    let mut bytes = value.to_be_bytes().to_vec();
    while matches!(bytes[..], [0, next, ..] if next < 0x80) {
        bytes.remove(0);
    }
    if bytes.first().is_some_and(|b| *b >= 0x80) {
        bytes.insert(0, 0);
    }
    bytes
}

fn arcs(oid: &Oid) -> Vec<u8> {
    let mut out = vec![];
    let mut one = |mut arc: u64| {
        let mut bytes = vec![(arc & 0x7F) as u8];
        arc >>= 7;
        while arc > 0 {
            bytes.push((arc & 0x7F) as u8 | 0x80);
            arc >>= 7;
        }
        out.extend(bytes.into_iter().rev());
    };
    let first = u64::from(oid.0.first().copied().unwrap_or(0));
    let second = u64::from(oid.0.get(1).copied().unwrap_or(0));
    one(first.saturating_mul(40).saturating_add(second));
    oid.0.iter().skip(2).for_each(|arc| one(u64::from(*arc)));
    out
}

fn put_value(value: &Val, out: &mut Vec<u8>) {
    match value {
        Val::Integer(v) => put(0x02, &signed(*v), out),
        Val::Bytes(b) => put(0x04, b, out),
        Val::Null => put(0x05, &[], out),
        Val::Oid(oid) => put(0x06, &arcs(oid), out),
        Val::Ip(ip) => put(0x40, ip, out),
        Val::Counter32(v) => put(0x41, &unsigned(u64::from(*v)), out),
        Val::Gauge32(v) => put(0x42, &unsigned(u64::from(*v)), out),
        Val::TimeTicks(v) => put(0x43, &unsigned(u64::from(*v)), out),
        Val::Opaque(b) => put(0x44, b, out),
        Val::Counter64(v) => put(0x46, &unsigned(*v), out),
        Val::NoSuchObject => put(0x80, &[], out),
        Val::NoSuchInstance => put(0x81, &[], out),
        Val::EndOfMibView => put(0x82, &[], out),
    }
}

/// The whole message of a request or a response.
pub fn encode(version: i64, community: &[u8], pdu: &Pdu) -> Vec<u8> {
    let mut list = vec![];
    for var in &pdu.vars {
        let mut one = vec![];
        put(0x06, &arcs(&var.oid), &mut one);
        put_value(&var.value, &mut one);
        put(0x30, &one, &mut list);
    }
    let mut body = vec![];
    for number in [pdu.request, pdu.status, pdu.index] {
        put(0x02, &signed(number), &mut body);
    }
    put(0x30, &list, &mut body);
    let mut message = vec![];
    put(0x02, &signed(version), &mut message);
    put(0x04, community, &mut message);
    put(pdu.kind, &body, &mut message);
    let mut out = vec![];
    put(0x30, &message, &mut out);
    out
}

/// What is left of some content, read one element after the other.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    /// The next element: its tag and content. Only definite lengths, and tags of one byte.
    fn element(&mut self) -> Option<(u8, &'a [u8])> {
        let (&tag, rest) = self.0.split_first()?;
        if tag & 0x1F == 0x1F {
            return None;
        }
        let (&first, mut rest) = rest.split_first()?;
        let mut length = usize::from(first);
        if first >= 0x80 {
            let count = usize::from(first & 0x7F);
            if !(1..=4).contains(&count) {
                return None;
            }
            let (head, tail) = rest.split_at_checked(count)?;
            length = head.iter().try_fold(0usize, |sum, byte| sum.checked_mul(256)?.checked_add(usize::from(*byte)))?;
            rest = tail;
        }
        let (content, after) = rest.split_at_checked(length)?;
        self.0 = after;
        Some((tag, content))
    }

    fn expect(&mut self, wanted: u8) -> Option<&'a [u8]> {
        self.element().filter(|(tag, _)| *tag == wanted).map(|(_, content)| content)
    }

    fn integer(&mut self) -> Option<i64> {
        read_signed(self.expect(0x02)?)
    }

    fn end(&self) -> Option<()> {
        self.0.is_empty().then_some(())
    }
}

fn read_signed(content: &[u8]) -> Option<i64> {
    let (&first, _) = content.split_first()?;
    if content.len() > 8 {
        return None;
    }
    let start = if first >= 0x80 { -1i64 } else { 0 };
    Some(content.iter().fold(start, |sum, byte| (sum << 8) | i64::from(*byte)))
}

/// An unsigned number; some devices leave out the zero in front of one with the highest bit.
fn read_unsigned(content: &[u8], most: u64) -> Option<u64> {
    content.first()?;
    let content = match content {
        [0, rest @ ..] => rest,
        all => all,
    };
    if content.len() > 8 {
        return None;
    }
    Some(content.iter().fold(0u64, |sum, byte| (sum << 8) | u64::from(*byte))).filter(|v| *v <= most)
}

fn read_oid(content: &[u8]) -> Option<Oid> {
    let mut found: Vec<u32> = vec![];
    let mut sum = 0u64;
    let mut open = false;
    for byte in content {
        sum = sum.checked_mul(128)?.checked_add(u64::from(byte & 0x7F))?;
        if sum > u64::from(u32::MAX) {
            return None;
        }
        open = byte & 0x80 != 0;
        if open {
            continue;
        }
        if found.is_empty() {
            let (first, second) = match sum {
                0..40 => (0, sum),
                40..80 => (1, sum - 40),
                _ => (2, sum - 80),
            };
            found.extend([first, u32::try_from(second).ok()?]);
        } else {
            found.push(u32::try_from(sum).ok()?);
        }
        if found.len() > ARCS_AT_MOST {
            return None;
        }
        sum = 0;
    }
    (!open && !found.is_empty()).then_some(Oid(found))
}

fn read_value(tag: u8, content: &[u8]) -> Option<Val> {
    let empty = |value: Val| content.is_empty().then_some(value);
    let word = || read_unsigned(content, u64::from(u32::MAX)).and_then(|v| u32::try_from(v).ok());
    Some(match tag {
        0x02 => Val::Integer(read_signed(content)?),
        0x04 => Val::Bytes(content.to_vec()),
        0x05 => empty(Val::Null)?,
        0x06 => Val::Oid(read_oid(content)?),
        0x40 => Val::Ip(content.try_into().ok()?),
        0x41 => Val::Counter32(word()?),
        0x42 => Val::Gauge32(word()?),
        0x43 => Val::TimeTicks(word()?),
        0x44 => Val::Opaque(content.to_vec()),
        0x46 => Val::Counter64(read_unsigned(content, u64::MAX)?),
        0x80 => empty(Val::NoSuchObject)?,
        0x81 => empty(Val::NoSuchInstance)?,
        0x82 => empty(Val::EndOfMibView)?,
        _ => return None,
    })
}

fn read_vars(content: &[u8]) -> Option<Vec<Var>> {
    let mut list = Reader(content);
    let mut vars = vec![];
    while !list.0.is_empty() {
        if vars.len() >= VARS_AT_MOST {
            return None;
        }
        let mut one = Reader(list.expect(0x30)?);
        let oid = read_oid(one.expect(0x06)?)?;
        let (tag, content) = one.element()?;
        one.end()?;
        vars.push(Var { oid, value: read_value(tag, content)? });
    }
    Some(vars)
}

/// A message of version 1 or 2c, whole and with nothing left over; none: it is none.
pub fn decode(bytes: &[u8]) -> Option<Message> {
    if bytes.len() > PACKET_AT_MOST {
        return None;
    }
    let mut whole = Reader(bytes);
    let mut message = Reader(whole.expect(0x30)?);
    whole.end()?;
    let version = message.integer()?;
    if !(0..=1).contains(&version) {
        return None;
    }
    let community = message.expect(0x04)?.to_vec();
    let (kind, content) = message.element()?;
    message.end()?;
    let mut body = Reader(content);
    let body = match kind {
        TRAP_V1 => {
            let enterprise = read_oid(body.expect(0x06)?)?;
            let _address: [u8; 4] = body.expect(0x40)?.try_into().ok()?;
            let generic = body.integer()?;
            let specific = body.integer()?;
            read_unsigned(body.expect(0x43)?, u64::from(u32::MAX))?;
            let vars = read_vars(body.expect(0x30)?)?;
            body.end()?;
            Body::TrapV1 { enterprise, generic, specific, vars }
        }
        GET | GET_NEXT | RESPONSE | SET | GET_BULK | INFORM | TRAP_V2 => {
            let (request, status, index) = (body.integer()?, body.integer()?, body.integer()?);
            let vars = read_vars(body.expect(0x30)?)?;
            body.end()?;
            Body::Pdu(Pdu { kind, request, status, index, vars })
        }
        _ => return None,
    };
    Some(Message { version, community, body })
}

// ---------- the requests

/// Where a device is and how it is asked, as its connector says.
#[derive(Clone, Debug, PartialEq)]
pub struct Agent {
    pub host: String,
    pub port: u32,
    pub version: Version,
    pub community: xhttp::Secret,
}

impl Agent {
    pub fn device(&self) -> String {
        device_of(&self.host, self.port)
    }
}

/// What the error status of a response says.
fn refused(status: i64) -> String {
    let why = match status {
        1 => "its answer would be too large",
        2 => return NO_SUCH.to_string(),
        3 => "it does not take this value",
        4 | 17 => "it cannot be written",
        5 => "it failed",
        6 | 16 => "this community may not do that",
        7..=9 => "it does not take a value of this type",
        10 | 12 => "it does not take this value",
        11 => "it cannot be made",
        13..=15 => "it failed to carry this out",
        18 => "the name does not fit",
        other => return format!("The device refused (code {other})"),
    };
    format!("The device says: {why}")
}

/// One way to one device: a socket of its own, which takes nothing from another address or port.
struct Line {
    socket: UdpSocket,
    version: i64,
    community: Vec<u8>,
}

fn new_request() -> i64 {
    i64::from((Uuid::new_v4().as_u128() as u32) >> 1)
}

async fn open(agent: &Agent) -> Result<Line, Fault> {
    let unreachable = |why: &str| Fault::Unreachable(why.to_string());
    // The last line: an empty host would be looked up as this computer.
    let port = u16::try_from(agent.port).ok().filter(|_| !agent.host.is_empty()).ok_or_else(|| unreachable(NOT_CALLABLE))?;
    let community = agent.community.open().ok_or_else(|| unreachable(CANNOT_READ))?.into_bytes();
    let found = tokio::time::timeout(RESOLVE_WITHIN, xhttp::resolve(&agent.host, port)).await.map_err(|_| unreachable(NO_NAME))?.map_err(|_| unreachable(NO_NAME))?;
    let to: SocketAddr = found.iter().find(|a| a.is_ipv4()).or_else(|| found.first()).copied().ok_or_else(|| unreachable(NOT_CALLABLE))?;
    let any: SocketAddr = if to.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let socket = UdpSocket::bind(any).await.map_err(|_| unreachable(UNREACHABLE))?;
    socket.connect(to).await.map_err(|_| unreachable(UNREACHABLE))?;
    Ok(Line { socket, version: agent.version.code(), community })
}

impl Line {
    /// Sends `pdu` up to `tries` times and waits for its response: the request id, the community and what `fits` says.
    /// Anything else is passed over, and is no answer.
    async fn ask(&self, pdu: &Pdu, tries: u32, fits: impl Fn(&Pdu) -> bool) -> Result<Pdu, Fault> {
        let packet = encode(self.version, &self.community, pdu);
        let lost = || Fault::Unreachable(UNREACHABLE.to_string());
        let mut buffer = vec![0u8; PACKET_AT_MOST];
        for _ in 0..tries {
            self.socket.send(&packet).await.map_err(|_| lost())?;
            let deadline = Instant::now() + ANSWER_WITHIN;
            loop {
                let got = match tokio::time::timeout_at(deadline, self.socket.recv(&mut buffer)).await {
                    Err(_) => break,
                    Ok(Ok(got)) => got,
                    // What answers that nothing listens there.
                    Ok(Err(why)) if why.kind() == std::io::ErrorKind::ConnectionReset => return Err(lost()),
                    // A packet too large for the buffer is reported so on Windows.
                    Ok(Err(_)) => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let Some(Message { version, community, body: Body::Pdu(answer) }) = buffer.get(..got).and_then(decode) else { continue };
                if version == self.version && community == self.community && answer.kind == RESPONSE && answer.request == pdu.request && (answer.status != 0 || fits(&answer)) {
                    return Ok(answer);
                }
            }
        }
        Err(Fault::Unreachable(SILENT.to_string()))
    }
}

/// An answer to a request for just these, in their order.
fn same_objects(oids: &[Oid]) -> impl Fn(&Pdu) -> bool + '_ {
    move |answer| answer.vars.len() == oids.len() && answer.vars.iter().zip(oids).all(|(var, oid)| var.oid == *oid)
}

async fn get_over(line: &Line, oids: &[Oid]) -> Result<Vec<Var>, Fault> {
    let vars = oids.iter().map(|oid| Var { oid: oid.clone(), value: Val::Null }).collect();
    let answer = line.ask(&Pdu { kind: GET, request: new_request(), status: 0, index: 0, vars }, 2, same_objects(oids)).await?;
    if answer.status != 0 {
        return Err(Fault::Device(refused(answer.status)));
    }
    Ok(answer.vars)
}

/// Sent once. Without an answer it is a failed link, not a device that cannot be reached: it may have been written.
async fn set_over(line: &Line, oid: &Oid, value: Val) -> Result<(), Fault> {
    let pdu = Pdu { kind: SET, request: new_request(), status: 0, index: 0, vars: vec![Var { oid: oid.clone(), value }] };
    let answer = line.ask(&pdu, 1, same_objects(std::slice::from_ref(oid))).await.map_err(|why| match why {
        Fault::Unreachable(said) if said == SILENT => Fault::Link(SILENT_WRITE.to_string()),
        other => other,
    })?;
    if answer.status != 0 {
        return Err(Fault::Device(refused(answer.status)));
    }
    Ok(())
}

/// A row of "Find values".
#[derive(Debug, Serialize, PartialEq)]
pub struct Row {
    pub oid: String,
    #[serde(rename = "type")]
    pub sort: &'static str,
    pub value: String,
}

#[derive(Debug, Default)]
pub struct Walked {
    pub rows: Vec<Row>,
    /// There is more than what is here.
    pub cut: bool,
}

/// The requests to the devices. Those to one `host:port` go one after another; a device that is silent holds up
/// nobody else.
#[derive(Default)]
pub struct Agents {
    held: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Agents {
    fn held(&self) -> MutexGuard<'_, HashMap<String, Arc<tokio::sync::Mutex<()>>>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The device, to this caller alone until it is dropped.
    async fn turn(&self, agent: &Agent) -> Result<tokio::sync::OwnedMutexGuard<()>, Fault> {
        let shared = {
            let mut held = self.held();
            held.retain(|_, turn| Arc::strong_count(turn) > 1);
            let device = agent.device();
            if !held.contains_key(&device) && held.len() >= DEVICES_AT_MOST {
                return Err(Fault::Link(format!("{DEVICES_AT_MOST} SNMP devices are in use already")));
            }
            held.entry(device).or_default().clone()
        };
        tokio::time::timeout(TURN_WITHIN, shared.lock_owned()).await.map_err(|_| Fault::Link(BUSY.to_string()))
    }

    /// The values of `oids` in one request, in their order.
    pub async fn get(&self, agent: &Agent, oids: &[Oid]) -> Result<Vec<Var>, Fault> {
        let _turn = self.turn(agent).await?;
        get_over(&open(agent).await?, oids).await
    }

    /// One write, sent once.
    pub async fn set(&self, agent: &Agent, oid: &Oid, value: Val) -> Result<(), Fault> {
        let _turn = self.turn(agent).await?;
        set_over(&open(agent).await?, oid, value).await
    }

    /// Reads a value and writes what `reckon` makes of it, with the device to itself in between, so that two of them
    /// never reckon from the same number. A failed reading, and a value the device has not, write nothing.
    pub async fn change<T>(&self, agent: &Agent, oid: &Oid, reckon: impl FnOnce(&Val) -> Result<(Val, T), String>) -> Reckoned<T> {
        let _turn = match self.turn(agent).await {
            Ok(turn) => turn,
            Err(why) => return Reckoned::Unread(why),
        };
        let line = match open(agent).await {
            Ok(line) => line,
            Err(why) => return Reckoned::Unread(why),
        };
        let held = match get_over(&line, std::slice::from_ref(oid)).await {
            Ok(vars) => match vars.into_iter().next() {
                Some(var) if var.value.sort() != Sort::Missing => var.value,
                _ => return Reckoned::Unread(Fault::Device(NO_SUCH.to_string())),
            },
            Err(why) => return Reckoned::Unread(why),
        };
        let (value, more) = match reckon(&held) {
            Ok(made) => made,
            Err(why) => return Reckoned::Unfit(why),
        };
        Reckoned::Written(more, set_over(&line, oid, value).await)
    }

    /// The values under `start`: by GETBULK, of version 1 by GETNEXT, until the device goes past `start`, its OIDs no
    /// longer grow, `WALK_ROWS_AT_MOST` rows or `WALK_WITHIN`. A failure after the first rows only cuts the list.
    pub async fn walk(&self, agent: &Agent, start: &Oid) -> Result<Walked, Fault> {
        let mut found = Walked::default();
        let deadline = Instant::now() + WALK_WITHIN;
        let walked = tokio::time::timeout_at(deadline, self.walk_into(agent, start, &mut found)).await;
        match walked {
            Ok(Ok(())) => {}
            Ok(Err(why)) if found.rows.is_empty() => return Err(why),
            Err(_) if found.rows.is_empty() => return Err(Fault::Unreachable(SILENT.to_string())),
            _ => found.cut = true,
        }
        Ok(found)
    }

    async fn walk_into(&self, agent: &Agent, start: &Oid, found: &mut Walked) -> Result<(), Fault> {
        let line = open(agent).await?;
        let mut last = start.clone();
        loop {
            let (kind, most) = match agent.version {
                Version::V1 => (GET_NEXT, 0),
                Version::V2c => (GET_BULK, BULK),
            };
            let pdu = Pdu { kind, request: new_request(), status: 0, index: most, vars: vec![Var { oid: last.clone(), value: Val::Null }] };
            // One request at a time has the device, so that readings go on while it is walked.
            let answer = {
                let _turn = self.turn(agent).await?;
                line.ask(&pdu, 2, |_| true).await?
            };
            // Version 1 says so at the end of what it has.
            if answer.status == 2 && agent.version == Version::V1 {
                return Ok(());
            }
            if answer.status != 0 {
                return Err(Fault::Device(refused(answer.status)));
            }
            if answer.vars.is_empty() {
                return Ok(());
            }
            for var in answer.vars {
                if var.value == Val::EndOfMibView || var.oid <= last || !var.oid.under(start) {
                    return Ok(());
                }
                if found.rows.len() >= WALK_ROWS_AT_MOST {
                    found.cut = true;
                    return Ok(());
                }
                found.rows.push(Row { oid: var.oid.to_string(), sort: var.value.sort().word(), value: var.value.shown(WALK_VALUE_AT_MOST).unwrap_or_default() });
                last = var.oid;
            }
        }
    }

    /// "Test" of a connector: how long the device says it is up.
    pub async fn test(&self, agent: &Agent) -> Result<String, String> {
        let vars = self.get(agent, &[Oid(UPTIME.to_vec())]).await.map_err(Fault::said)?;
        let var = vars.first().ok_or(NO_SUCH)?;
        Ok(match var.value.shown(WALK_VALUE_AT_MOST) {
            Some(value) => format!("The device answered: sysUpTime is {value} ({})", var.value.sort().word()),
            None => "The device answered, but has no sysUpTime".to_string(),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Mood {
        Good,
        Silent,
        /// Answers from another port.
        OtherPort,
        /// Answers with another request id.
        OtherId,
        /// Says tooBig to a request for more than one value.
        TooBig,
        /// Answers GETNEXT and GETBULK with the object that was asked.
        Stuck,
    }

    /// A device with some values, which knows the community "public"; what it was asked.
    pub(crate) struct Device {
        pub port: u16,
        pub values: Mutex<BTreeMap<Oid, Val>>,
        pub got: Mutex<Vec<Pdu>>,
        pub mood: Mutex<Mood>,
    }

    pub(crate) fn oid(text: &str) -> Oid {
        Oid::parse(text).unwrap()
    }

    impl Device {
        pub(crate) fn hold(&self, at: &str, value: Val) {
            self.values.lock().unwrap().insert(oid(at), value);
        }

        pub(crate) fn asked(&self, kind: u8) -> usize {
            self.got.lock().unwrap().iter().filter(|p| p.kind == kind).count()
        }
    }

    fn reply(device: &Device, version: i64, asked: &Pdu) -> Pdu {
        let mut values = device.values.lock().unwrap();
        let mood = *device.mood.lock().unwrap();
        let mut answer = Pdu { kind: RESPONSE, request: asked.request, status: 0, index: 0, vars: vec![] };
        match asked.kind {
            GET if mood == Mood::TooBig && asked.vars.len() > 1 => answer.status = 1,
            GET => {
                for var in &asked.vars {
                    let value = values.get(&var.oid).cloned();
                    if value.is_none() && version == 0 {
                        (answer.status, answer.index, answer.vars) = (2, 1, asked.vars.clone());
                        return answer;
                    }
                    answer.vars.push(Var { oid: var.oid.clone(), value: value.unwrap_or(Val::NoSuchInstance) });
                }
            }
            SET => {
                for var in &asked.vars {
                    values.insert(var.oid.clone(), var.value.clone());
                }
                answer.vars = asked.vars.clone();
            }
            _ => {
                let from = asked.vars[0].oid.clone();
                let most = if asked.kind == GET_BULK { usize::try_from(asked.index).unwrap() } else { 1 };
                if mood == Mood::Stuck {
                    answer.vars = vec![Var { oid: from, value: Val::Integer(1) }];
                    return answer;
                }
                answer.vars = values.range((std::ops::Bound::Excluded(from.clone()), std::ops::Bound::Unbounded)).take(most).map(|(oid, value)| Var { oid: oid.clone(), value: value.clone() }).collect();
                if answer.vars.is_empty() {
                    if version == 0 {
                        (answer.status, answer.index, answer.vars) = (2, 1, asked.vars.clone());
                    } else {
                        answer.vars = vec![Var { oid: from, value: Val::EndOfMibView }];
                    }
                }
            }
        }
        answer
    }

    pub(crate) async fn stand_in() -> Arc<Device> {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let device = Arc::new(Device { port: socket.local_addr().unwrap().port(), values: Default::default(), got: Default::default(), mood: Mutex::new(Mood::Good) });
        device.hold("1.3.6.1.2.1.1.3.0", Val::TimeTicks(1234));
        let held = device.clone();
        tokio::spawn(async move {
            let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut buffer = vec![0u8; PACKET_AT_MOST];
            loop {
                let Ok((got, from)) = socket.recv_from(&mut buffer).await else { continue };
                let Some(Message { version, community, body: Body::Pdu(asked) }) = decode(&buffer[..got]) else { continue };
                held.got.lock().unwrap().push(asked.clone());
                let mood = *held.mood.lock().unwrap();
                if mood == Mood::Silent || community != b"public" {
                    continue;
                }
                let mut answer = reply(&held, version, &asked);
                if mood == Mood::OtherId {
                    answer.request += 1;
                }
                let packet = encode(version, &community, &answer);
                let by = if mood == Mood::OtherPort { &other } else { &socket };
                let _ = by.send_to(&packet, from).await;
            }
        });
        device
    }

    pub(crate) fn community(text: &str) -> xhttp::Secret {
        let mut secret = xhttp::Secret { value: text.into(), ..Default::default() };
        secret.seal().unwrap();
        secret
    }

    fn agent(port: u16, version: Version) -> Agent {
        Agent { host: "127.0.0.1".into(), port: u32::from(port), version, community: community("public") }
    }

    fn pdu(kind: u8, vars: Vec<Var>) -> Pdu {
        Pdu { kind, request: 7, status: 0, index: 0, vars }
    }

    fn var(at: &str, value: Val) -> Var {
        Var { oid: oid(at), value }
    }

    /// A response of version 2c, community "public", request 1: sysDescr.0 is "ok", sysServices.0 is 72, built byte
    /// by byte.
    const RESPONSE_BYTES: [u8; 57] = [
        0x30, 0x37, 0x02, 0x01, 0x01, 0x04, 0x06, b'p', b'u', b'b', b'l', b'i', b'c', 0xA2, 0x2A, 0x02, 0x01, 0x01, 0x02, 0x01, 0x00, 0x02, 0x01, 0x00, 0x30, 0x1F, //
        0x30, 0x0E, 0x06, 0x08, 0x2B, 0x06, 0x01, 0x02, 0x01, 0x01, 0x01, 0x00, 0x04, 0x02, b'o', b'k', //
        0x30, 0x0D, 0x06, 0x08, 0x2B, 0x06, 0x01, 0x02, 0x01, 0x01, 0x07, 0x00, 0x02, 0x01, 0x48,
    ];

    /// A version 1 trap: enterprise 1.3.6.1.4.1.9999, agent 192.0.2.1, linkDown (2), one variable ifIndex.3 = 3.
    const TRAP_BYTES: [u8; 58] = [
        0x30, 0x38, 0x02, 0x01, 0x00, 0x04, 0x06, b'p', b'u', b'b', b'l', b'i', b'c', 0xA4, 0x2B, //
        0x06, 0x07, 0x2B, 0x06, 0x01, 0x04, 0x01, 0xCE, 0x0F, 0x40, 0x04, 192, 0, 2, 1, 0x02, 0x01, 0x02, 0x02, 0x01, 0x00, 0x43, 0x01, 0x05, //
        0x30, 0x11, 0x30, 0x0F, 0x06, 0x0A, 0x2B, 0x06, 0x01, 0x02, 0x01, 0x02, 0x02, 0x01, 0x01, 0x03, 0x02, 0x01, 0x03,
    ];

    #[test]
    fn packets_built_byte_by_byte_are_read_and_a_get_request_is_written_as_the_standard_says() {
        let Some(Message { version: 1, community, body: Body::Pdu(answer) }) = decode(&RESPONSE_BYTES) else { panic!("not read") };
        assert_eq!((community.as_slice(), answer.kind, answer.request, answer.status), (&b"public"[..], RESPONSE, 1, 0));
        assert_eq!(answer.vars, [var("1.3.6.1.2.1.1.1.0", Val::Bytes(b"ok".to_vec())), var("1.3.6.1.2.1.1.7.0", Val::Integer(72))]);
        let (community, trap) = trap_of(&TRAP_BYTES).unwrap();
        assert_eq!((community.as_slice(), trap.oid.to_string().as_str()), (&b"public"[..], "1.3.6.1.6.3.1.1.5.3"));
        assert_eq!(trap.vars, [var("1.3.6.1.2.1.2.2.1.1.3", Val::Integer(3))]);
        let request = Pdu { kind: GET, request: 1, status: 0, index: 0, vars: vec![var("1.3.6.1.2.1.1.3.0", Val::Null)] };
        assert_eq!(
            encode(1, b"public", &request),
            [0x30, 0x26, 0x02, 0x01, 0x01, 0x04, 0x06, b'p', b'u', b'b', b'l', b'i', b'c', 0xA0, 0x19, 0x02, 0x01, 0x01, 0x02, 0x01, 0x00, 0x02, 0x01, 0x00, 0x30, 0x0E, 0x30, 0x0C, 0x06, 0x08, 0x2B, 0x06, 0x01, 0x02, 0x01, 0x01, 0x03, 0x00, 0x05, 0x00]
        );
    }

    #[test]
    fn every_type_is_written_and_read_back() {
        let values = [
            Val::Integer(0),
            Val::Integer(127),
            Val::Integer(128),
            Val::Integer(-1),
            Val::Integer(-129),
            Val::Integer(i64::MIN),
            Val::Integer(i64::MAX),
            Val::Bytes(vec![]),
            Val::Bytes(vec![7; 300]),
            Val::Null,
            Val::Oid(oid("2.999.4294967295.0.128.16384")),
            Val::Ip([192, 0, 2, 1]),
            Val::Counter32(u32::MAX),
            Val::Gauge32(128),
            Val::TimeTicks(0),
            Val::Opaque(vec![1, 2]),
            Val::Counter64(u64::MAX),
            Val::NoSuchObject,
            Val::NoSuchInstance,
            Val::EndOfMibView,
        ];
        for value in values {
            let sent = pdu(RESPONSE, vec![var("1.3.6.1.4.1.4294967295", value.clone())]);
            let read = decode(&encode(1, b"public", &sent));
            assert_eq!(read.map(|m| m.body), Some(Body::Pdu(sent)), "{value:?}");
        }
        assert_eq!((signed(128), signed(-128), unsigned(128)), (vec![0, 128], vec![128], vec![0, 128]));
    }

    #[test]
    fn what_is_no_message_is_refused_and_nothing_panics() {
        assert!(decode(&RESPONSE_BYTES).is_some() && decode(&TRAP_BYTES).is_some());
        for good in [&RESPONSE_BYTES[..], &TRAP_BYTES[..]] {
            for cut in 0..good.len() {
                assert_eq!(decode(&good[..cut]), None, "{cut}");
            }
            for at in 0..good.len() {
                for byte in [0x00, 0x01, 0x7F, 0x80, 0x81, 0x84, 0xFF, good[at] ^ 0x20] {
                    let mut bytes = good.to_vec();
                    bytes[at] = byte;
                    // Whatever comes of it, it comes back.
                    let _ = (decode(&bytes), trap_of(&bytes));
                }
            }
            let mut longer = good.to_vec();
            longer.push(0);
            assert_eq!(decode(&longer), None);
        }
        // An indefinite length, and one of far more than there is.
        assert_eq!(decode(&[0x30, 0x80, 0x02, 0x01, 0x01, 0x00, 0x00]), None);
        assert_eq!(decode(&[0x30, 0x84, 0xFF, 0xFF, 0xFF, 0xFF, 0x02]), None);
        assert_eq!(decode(b"HTTP/1.1 400 Bad Request\r\n\r\n"), None);
        assert_eq!(read_value(0x02, &[0; 9]), None);
        assert_eq!(read_value(0x46, &[1; 9]), None);
        assert_eq!(read_value(0x41, &[1, 0, 0, 0, 0]), None);
        assert_eq!(read_oid(&[0x2B, 0x86]), None);
        assert_eq!(read_oid(&[0x2B, 0x90, 0x80, 0x80, 0x80, 0x00]), None);
        assert_eq!(read_oid(&[1; 200]), None);
        let many = |count| decode(&encode(1, b"public", &pdu(RESPONSE, vec![var("1.3.6", Val::Null); count])));
        assert!(many(VARS_AT_MOST).is_some());
        assert_eq!(many(VARS_AT_MOST + 1), None);
        // Version 3 is not ours.
        assert_eq!(decode(&encode(3, b"public", &pdu(RESPONSE, vec![]))), None);
        assert_eq!(decode(&encode(1, &[0; PACKET_AT_MOST], &pdu(RESPONSE, vec![]))), None);
    }

    #[test]
    fn a_trap_of_version_1_gets_the_oid_of_rfc_3584_and_an_inform_is_no_trap() {
        let v1 = |generic: u8, specific: u8| {
            let mut bytes = TRAP_BYTES.to_vec();
            bytes[32] = generic;
            bytes[35] = specific;
            trap_of(&bytes).map(|(_, trap)| trap.oid.to_string())
        };
        for generic in 0..6 {
            assert_eq!(v1(generic, 9), Some(format!("1.3.6.1.6.3.1.1.5.{}", generic + 1)));
        }
        assert_eq!(v1(6, 17), Some("1.3.6.1.4.1.9999.0.17".to_string()));
        assert_eq!(v1(7, 0), None);
        let named = vec![var("1.3.6.1.2.1.1.3.0", Val::TimeTicks(5)), var("1.3.6.1.6.3.1.1.4.1.0", Val::Oid(oid("1.3.6.1.4.1.9999.0.2")))];
        let v2 = |version, kind, vars: &[Var]| trap_of(&encode(version, b"public", &pdu(kind, vars.to_vec()))).map(|(_, trap)| trap.oid.to_string());
        assert_eq!(v2(1, TRAP_V2, &named), Some("1.3.6.1.4.1.9999.0.2".to_string()));
        assert_eq!((v2(1, INFORM, &named), v2(0, TRAP_V2, &named), v2(1, TRAP_V2, &named[..1]), v2(1, RESPONSE, &named)), (None, None, None, None));
    }

    #[test]
    fn a_trap_node_takes_by_the_start_of_the_oid_and_picks_the_first_variable_under_its_own() {
        let trap = Trap { oid: oid("1.3.6.1.6.3.1.1.5.3"), vars: vec![var("1.3.6.1.2.1.2.2.1.1.3", Val::Integer(3)), var("1.3.6.1.2.1.2.2.1.2.3", Val::Bytes(b"eth0\r\n".to_vec()))] };
        let mut node = Waiting { connector: String::new(), oid: " .1.3.6.1.6.3.1.1.5 ".into(), picks: vec![TrapPick { name: "port".into(), oid: "1.3.6.1.2.1.2.2.1.1".into() }, TrapPick { name: "name".into(), oid: "1.3.6.1.2.1.2.2.1.2.3".into() }, TrapPick { name: "gone".into(), oid: "1.3.9".into() }, TrapPick::default()] };
        node.tidy_and_check("Trap").unwrap();
        assert_eq!((node.oid.as_str(), node.picks.len(), node.lacks()), ("1.3.6.1.6.3.1.1.5", 3, Some("a connector")));
        assert!(node.takes(&trap) && Waiting::default().takes(&trap));
        assert!(!Waiting { oid: "1.3.6.1.6.3.1.1.5.30".into(), ..Default::default() }.takes(&trap));
        assert_eq!(node.pick(&trap), [("port".to_string(), Some("3".to_string())), ("name".to_string(), Some("eth0  ".to_string())), ("gone".to_string(), None)]);
        let picks = |count| Waiting { picks: (0..count).map(|n| TrapPick { name: format!("v{n}"), oid: "1.3".into() }).collect(), ..Default::default() }.tidy_and_check("Trap");
        assert_eq!(picks(PICKS_AT_MOST), Ok(()));
        assert!(picks(PICKS_AT_MOST + 1).is_err());
        assert!(Waiting { oid: "x".into(), ..Default::default() }.tidy_and_check("Trap").is_err());
    }

    #[test]
    fn an_oid_and_a_value_of_a_device_are_checked_with_a_sentence_each() {
        let long = format!("1.3{}", ".1".repeat(OID_ARCS_AT_MOST - 2));
        assert_eq!(Oid::parse(".1.3.6").map(|o| o.to_string()), Some("1.3.6".to_string()));
        assert!(Oid::parse(&long).is_some() && Oid::parse(&format!("{long}.1")).is_none());
        for wrong in ["", "1", "1.", "3.1", "1.40", "1.3.-1", "1.3.4294967296", "1..3", "a.b", &"1.".repeat(200)] {
            assert_eq!(Oid::parse(wrong), None, "{wrong}");
        }
        let said = |change: fn(&mut Item)| {
            let mut item = Item { oid: "1.3.6".into(), ..Default::default() };
            change(&mut item);
            item.tidy_and_check("Load")
        };
        assert_eq!(said(|_| {}), Ok(()));
        assert!(said(|i| i.oid = "1".into()).unwrap_err().starts_with("The OID of \"Load\" is 2 to 64 numbers"));
        assert_eq!(said(|i| i.factor = 0.0), Err("The factor of \"Load\" is a number other than 0.".into()));
        assert_eq!(said(|i| i.every = 0), Err("\"Load\" is read every 1 to 3600 seconds.".into()));
        assert_eq!(said(|i| i.every = 3601), Err("\"Load\" is read every 1 to 3600 seconds.".into()));
        let item = Item { oid: "1.3".into(), factor: 0.1, ..Default::default() };
        let number = |value| item.value(&value, PointKind::Number);
        assert_eq!(number(Val::Gauge32(215)), Ok(Now::Number(21.5)));
        assert_eq!(number(Val::Bytes(b" 40 ".to_vec())), Ok(Now::Number(4.0)));
        assert_eq!(number(Val::Bytes(b"on line".to_vec())), Err(NOT_A_NUMBER.into()));
        assert_eq!(number(Val::Counter64(u64::MAX)), Err(TOO_LARGE.into()));
        assert_eq!(number(Val::NoSuchInstance), Err(NO_SUCH.into()));
        let text = |value| item.value(&value, PointKind::Text);
        assert_eq!(text(Val::Bytes(b"on line\0".to_vec())), Ok(Now::Text("on line".into())));
        assert_eq!(text(Val::Bytes(vec![0, 0x1B, 0xFF])), Ok(Now::Text("00 1B FF".into())));
        assert_eq!(text(Val::Ip([192, 0, 2, 7])), Ok(Now::Text("192.0.2.7".into())));
        assert_eq!(text(Val::Oid(oid("1.3.6"))), Ok(Now::Text("1.3.6".into())));
        assert_eq!(text(Val::Integer(1)), Err(NOT_A_TEXT.into()));
        let Ok(Now::Text(cut)) = text(Val::Bytes(vec![b'a'; 500])) else { panic!() };
        assert_eq!(cut.len(), TEXT_MOST);
    }

    #[test]
    fn a_write_goes_with_the_type_that_was_read_divided_by_the_factor() {
        let item = Item { oid: "1.3".into(), factor: 0.1, writable: true, ..Default::default() };
        let asked = |value, sort| item.ask(&Now::Number(value), None, sort);
        assert_eq!(asked(21.5, Sort::Integer), Ok((Val::Integer(215), "Written: 21.5".into())));
        assert_eq!(asked(21.54, Sort::Gauge32), Ok((Val::Gauge32(215), "Written: 21.5".into())));
        assert_eq!(asked(21.54, Sort::Bytes), Ok((Val::Bytes(b"215.4".to_vec()), "Written: 21.54".into())));
        assert_eq!(asked(-1.0, Sort::Gauge32), Err("-10 does not fit Gauge32".into()));
        assert_eq!(item.ask(&Now::Number(1e11), Some("level"), Sort::Integer), Err("“level” does not fit INTEGER".into()));
        assert_eq!(asked(1.0, Sort::Counter32), Err("A counter cannot be written".into()));
        assert_eq!(asked(1.0, Sort::Counter64), Err("A counter cannot be written".into()));
        assert_eq!(asked(1.0, Sort::TimeTicks), Err("TimeTicks cannot be written".into()));
        assert!(asked(1.0, Sort::Ip).is_err());
        assert_eq!(item.ask(&Now::Text("up".into()), None, Sort::Bytes), Ok((Val::Bytes(b"up".to_vec()), "Written: “up”".into())));
        assert!(item.ask(&Now::Switch(true), None, Sort::Integer).is_err());
    }

    #[tokio::test]
    async fn a_device_is_read_and_a_reply_from_elsewhere_or_to_another_request_is_none() {
        let device = stand_in().await;
        device.hold("1.3.6.1.4.1.9999.1.0", Val::Gauge32(42));
        let agents = Agents::default();
        let (there, missing) = (oid("1.3.6.1.4.1.9999.1.0"), oid("1.3.6.1.4.1.9999.2.0"));
        for version in [Version::V1, Version::V2c] {
            let got = agents.get(&agent(device.port, version), std::slice::from_ref(&there)).await;
            assert_eq!(got.map(|v| v[0].value.clone()), Ok(Val::Gauge32(42)), "{version:?}");
        }
        let v2 = agent(device.port, Version::V2c);
        let got = agents.get(&v2, &[there.clone(), missing.clone()]).await.unwrap();
        assert_eq!((got[0].value.clone(), got[1].value.clone()), (Val::Gauge32(42), Val::NoSuchInstance));
        assert_eq!(agents.get(&agent(device.port, Version::V1), &[missing]).await, Err(Fault::Device(NO_SUCH.into())));
        assert_eq!(agents.test(&v2).await, Ok("The device answered: sysUpTime is 1234 (TimeTicks)".to_string()));
        for mood in [Mood::Silent, Mood::OtherPort, Mood::OtherId] {
            *device.mood.lock().unwrap() = mood;
            let before = device.asked(GET);
            assert_eq!(agents.get(&v2, std::slice::from_ref(&there)).await, Err(Fault::Unreachable(SILENT.into())), "{mood:?}");
            assert_eq!(device.asked(GET), before + 2, "a reading is tried once more");
        }
        *device.mood.lock().unwrap() = Mood::Good;
        let other = Agent { community: community("private"), ..v2 };
        assert_eq!(agents.get(&other, &[there]).await, Err(Fault::Unreachable(SILENT.into())), "another community gets nothing");
    }

    #[tokio::test]
    async fn a_write_is_sent_once_with_the_type_that_was_read_first() {
        let device = stand_in().await;
        device.hold("1.3.6.1.4.1.9999.3.0", Val::Gauge32(5));
        let (agents, at) = (Agents::default(), oid("1.3.6.1.4.1.9999.3.0"));
        let v2 = agent(device.port, Version::V2c);
        let item = Item { oid: at.to_string(), writable: true, ..Default::default() };
        let wrote = agents.change(&v2, &at, |held| item.ask(&Now::Number(9.0), None, held.sort())).await;
        assert!(matches!(wrote, Reckoned::Written(_, Ok(()))));
        assert_eq!(device.values.lock().unwrap()[&at], Val::Gauge32(9));
        *device.mood.lock().unwrap() = Mood::Silent;
        assert_eq!(agents.set(&v2, &at, Val::Gauge32(1)).await, Err(Fault::Link(SILENT_WRITE.into())));
        assert_eq!(device.asked(SET), 2, "one each, never again");
        let unread = agents.change(&v2, &at, |held| item.ask(&Now::Number(1.0), None, held.sort())).await;
        assert!(matches!(unread, Reckoned::Unread(Fault::Unreachable(_))));
        assert_eq!(device.asked(SET), 2, "nothing is written without a reading");
    }

    #[tokio::test]
    async fn a_walk_stays_under_its_start_and_stops_at_500_rows_and_when_the_oids_do_not_grow() {
        let device = stand_in().await;
        for n in 0..600 {
            device.hold(&format!("1.3.6.1.4.1.9999.4.{n}"), Val::Bytes(vec![b'x'; 300]));
        }
        device.hold("1.3.6.1.4.1.9999.5.1", Val::Integer(-3));
        let agents = Agents::default();
        for version in [Version::V1, Version::V2c] {
            let agent = agent(device.port, version);
            let all = agents.walk(&agent, &oid("1.3.6.1.4.1.9999")).await.unwrap();
            assert_eq!((all.rows.len(), all.cut, all.rows[0].value.len()), (WALK_ROWS_AT_MOST, true, WALK_VALUE_AT_MOST), "{version:?}");
            let last = agents.walk(&agent, &oid("1.3.6.1.4.1.9999.5")).await.unwrap();
            assert_eq!((last.rows, last.cut), (vec![Row { oid: "1.3.6.1.4.1.9999.5.1".into(), sort: "INTEGER", value: "-3".into() }], false), "{version:?}");
        }
        // Under 1.3.6.1.2.1 there is the time the device is up, and nothing of what is beside it.
        let standard = agents.walk(&agent(device.port, Version::V2c), &oid(WALK_FROM)).await.unwrap();
        assert_eq!((standard.rows.len(), standard.cut), (1, false));
        *device.mood.lock().unwrap() = Mood::Stuck;
        let stuck = agents.walk(&agent(device.port, Version::V2c), &oid("1.3.6.1.4.1.9999")).await.unwrap();
        assert_eq!((stuck.rows.len(), stuck.cut), (0, false));
        *device.mood.lock().unwrap() = Mood::Silent;
        assert!(agents.walk(&agent(device.port, Version::V2c), &oid(WALK_FROM)).await.is_err());
    }
}
