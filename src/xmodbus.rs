//! Modbus TCP for the two Modbus nodes of XRules (xrules.rs): the parameters of "Modbus value" and
//! "Write to Modbus" with their check, the frames, the values of registers and the connections to
//! the devices. Modbus has no sign-in and no encryption, and a device's answer is read as that of a
//! stranger: never more than a frame may have, every length checked.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::points::{Now, VALUE_MOST};
use crate::xhttp::{self, BUILT_IN};
use crate::xrules::{as_number, set_from};

/// What the look-up of a name, the connecting and the answer to a request may each take.
const RESOLVE_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 3000 });
const CONNECT_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 2000 } else { 3000 });
const ANSWER_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 3000 });
/// How long a request waits for the requests before it to the same device.
const TURN_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 3000 } else { 5000 });
/// A connection nobody used for this long is closed.
const IDLE: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 60_000 });
pub const DEVICES_AT_MOST: usize = 32;
/// The header of a frame: transaction id, protocol id, length, unit id.
const HEADER: usize = 7;
/// The length field counts the unit id, the function and what follows: with the six bytes before
/// it a frame has at most 260.
const LENGTH: std::ops::RangeInclusive<usize> = 3..=254;
const HOST_AT_MOST: usize = 253;

const NOT_MODBUS: &str = "The device gave an answer that is not Modbus";
const OTHER_REQUEST: &str = "The device answered another request";
const OTHER_UNIT: &str = "Another unit answered than the one that was asked";
const OTHER_FUNCTION: &str = "The device answered another function";
const WRONG_SIZE: &str = "The answer of the device does not have the size it should";
const NOT_A_NUMBER: &str = "The device holds something that is not a number";
const NOT_CALLABLE: &str = "This address cannot be called";
const NO_NAME: &str = "The name of the device could not be looked up";
const UNREACHABLE: &str = "The device could not be reached";
const LOST: &str = "The connection to the device was lost";
const SILENT: &str = "The device did not answer in time";
const SILENT_WRITE: &str = "The device did not answer in time. It may have been written all the same";
const BUSY: &str = "The device is busy with other requests";

// ---------- the parameters of the two nodes

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Table {
    Coil,
    /// A discrete input.
    Input,
    #[default]
    Holding,
    InputRegister,
}

impl Table {
    fn bits(self) -> bool {
        matches!(self, Table::Coil | Table::Input)
    }

    fn read_function(self) -> u8 {
        match self {
            Table::Coil => 1,
            Table::Input => 2,
            Table::Holding => 3,
            Table::InputRegister => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum ValueType {
    #[default]
    Uint16,
    Int16,
    Uint32,
    Int32,
    Float32,
}

impl ValueType {
    fn registers(self) -> u16 {
        match self {
            ValueType::Uint16 | ValueType::Int16 => 1,
            _ => 2,
        }
    }

    fn name(self) -> &'static str {
        match self {
            ValueType::Uint16 => "uint16",
            ValueType::Int16 => "int16",
            ValueType::Uint32 => "uint32",
            ValueType::Int32 => "int32",
            ValueType::Float32 => "float32",
        }
    }
}

/// Which of the two registers of a 32-bit value holds its upper half.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    /// High word first.
    #[default]
    High,
    /// Low word first.
    Low,
}

/// When a reading starts the rule.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Fires {
    #[default]
    Change,
    Always,
}

/// What "Write to Modbus" does with a coil.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum To {
    On,
    Off,
    From,
}

/// The parameters of a "Modbus value" node.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Reading {
    pub host: String,
    pub port: u32,
    pub unit: u32,
    pub table: Table,
    /// As it is sent: the first is 0.
    pub address: u32,
    #[serde(rename = "type")]
    pub value_type: ValueType,
    pub order: Order,
    /// The number of the device is multiplied with this.
    pub factor: f64,
    /// Seconds between two readings.
    pub every: u32,
    pub fires: Fires,
    /// The name of the value the node gives.
    pub name: String,
}

impl Default for Reading {
    fn default() -> Self {
        Reading { host: String::new(), port: 502, unit: 1, table: Table::Holding, address: 0, value_type: ValueType::Uint16, order: Order::High, factor: 1.0, every: 5, fires: Fires::Change, name: "value".to_string() }
    }
}

/// The parameters of a "Write to Modbus" node.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Writing {
    pub host: String,
    pub port: u32,
    pub unit: u32,
    /// A coil or a holding register.
    pub table: Table,
    pub address: u32,
    #[serde(rename = "type")]
    pub value_type: ValueType,
    pub order: Order,
    /// The number is divided by this before it is written.
    pub factor: f64,
    /// Of a coil.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<To>,
    /// Of a register: the number that is written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The name of the value that is written, in place of `value`, or with `to: from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

impl Default for Writing {
    fn default() -> Self {
        Writing { host: String::new(), port: 502, unit: 1, table: Table::Holding, address: 0, value_type: ValueType::Uint16, order: Order::High, factor: 1.0, to: None, value: None, from: None }
    }
}

/// The host, port, unit and address of a node, trimmed and in range; an empty host is a draft.
fn tidy_target(host: &mut String, port: u32, unit: u32, address: u32, registers: u16, node: &str) -> Result<(), String> {
    *host = host.trim().to_string();
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host.as_str());
    match bare.parse::<IpAddr>() {
        // As the address of an HTTP request.
        Ok(ip) if !xhttp::reachable(ip) => return Err(format!("The host of \"{node}\" cannot be called.")),
        Ok(_) => *host = bare.to_string(),
        Err(_) => {
            if host.len() > HOST_AT_MOST || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')) {
                return Err(format!("The host of \"{node}\" is a name or an IP address, without a port or a path."));
            }
        }
    }
    if !(1..=65_535).contains(&port) {
        return Err(format!("The port of \"{node}\" is from 1 to 65535."));
    }
    if unit > 255 {
        return Err(format!("The unit of \"{node}\" is from 0 to 255."));
    }
    if address > 65_535 {
        return Err(format!("The address of \"{node}\" is from 0 to 65535."));
    }
    if address + u32::from(registers) > 65_536 {
        return Err(format!("The value of \"{node}\" takes two registers: its address is at most 65534."));
    }
    Ok(())
}

fn tidy_factor(factor: f64, node: &str) -> Result<(), String> {
    if factor.is_finite() && factor != 0.0 {
        return Ok(());
    }
    Err(format!("The factor of \"{node}\" is a number other than 0."))
}

fn tidy_name(name: &mut String, what: &str, node: &str) -> Result<(), String> {
    *name = name.trim().to_string();
    if name.is_empty() || xhttp::pick_name_ok(name) {
        return Ok(());
    }
    Err(format!("The {what} of \"{node}\" cannot be used: a letter, then letters, digits and underscores, at most 24, and none of point, {}.", BUILT_IN.join(", ")))
}

/// `host:port` as one device is told from another: a name in small letters, an address written
/// one way (`0::1` is `::1`).
fn device_of(host: &str, port: u32) -> String {
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let host = bare.parse::<IpAddr>().map_or_else(|_| host.to_ascii_lowercase(), |ip| ip.to_canonical().to_string());
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Twelve figures of a number: a tenth of 217 is 21.7, not 21.700000000000003.
fn round(v: f64) -> f64 {
    // Adding nothing makes -0 a plain 0.
    format!("{v:.11e}").parse::<f64>().unwrap_or(v) + 0.0
}

impl Reading {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        if self.table.bits() {
            (self.value_type, self.order, self.factor) = (ValueType::Uint16, Order::High, 1.0);
        }
        let registers = self.registers();
        tidy_target(&mut self.host, self.port, self.unit, self.address, registers, node)?;
        tidy_factor(self.factor, node)?;
        if !(1..=3600).contains(&self.every) {
            return Err(format!("\"{node}\" is read every 1 to 3600 seconds."));
        }
        // A rule acts at most 60 times a minute: one node must not use that up.
        if self.fires == Fires::Always && self.every < 2 {
            return Err(format!("\"{node}\" starts the rule at every reading, so it is read every 2 seconds or more."));
        }
        tidy_name(&mut self.name, "name of the value", node)
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.host.is_empty() {
            return Some("a host");
        }
        self.name.is_empty().then_some("a name for its value")
    }

    pub fn device(&self) -> String {
        device_of(&self.host, self.port)
    }

    fn registers(&self) -> u16 {
        if self.table.bits() { 1 } else { self.value_type.registers() }
    }

    /// The value as text from what the device answered: `on` or `off`, or the number times the factor.
    fn value(&self, words: &[u16]) -> Option<String> {
        if self.table.bits() {
            return Some(Now::Switch(*words.first()? != 0).to_string());
        }
        let first = *words.first()?;
        let raw = match self.value_type {
            ValueType::Uint16 => f64::from(first),
            ValueType::Int16 => f64::from(first as i16),
            kind => {
                let second = *words.get(1)?;
                let (high, low) = match self.order {
                    Order::High => (first, second),
                    Order::Low => (second, first),
                };
                let bits = u32::from(high) << 16 | u32::from(low);
                match kind {
                    ValueType::Uint32 => f64::from(bits),
                    ValueType::Int32 => f64::from(bits as i32),
                    // As the 32 bits write it: not the longer 64-bit spelling of the same number.
                    _ => {
                        let float = f32::from_bits(bits);
                        if !float.is_finite() {
                            return None;
                        }
                        float.to_string().parse().ok()?
                    }
                }
            }
        };
        let value = raw * self.factor;
        value.is_finite().then(|| Now::Number(round(value)).to_string())
    }
}

impl Writing {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        match self.table {
            Table::Coil => {
                (self.value_type, self.order, self.factor, self.value) = (ValueType::Uint16, Order::High, 1.0, None);
                if *self.to.get_or_insert(To::On) == To::From {
                    self.from.get_or_insert_default();
                } else {
                    self.from = None;
                }
            }
            Table::Holding => {
                self.to = None;
                if self.from.is_some() {
                    self.value = None;
                } else {
                    let value = *self.value.get_or_insert(0.0);
                    if !value.is_finite() || value.abs() > VALUE_MOST {
                        return Err(format!("The number of \"{node}\" is {}.", crate::points::VALUE_BOUNDS));
                    }
                }
            }
            Table::Input | Table::InputRegister => return Err(format!("\"{node}\" writes a coil or a holding register.")),
        }
        let registers = if self.table == Table::Coil { 1 } else { self.value_type.registers() };
        tidy_target(&mut self.host, self.port, self.unit, self.address, registers, node)?;
        tidy_factor(self.factor, node)?;
        // A fixed number that could never be written is not kept.
        if let Some(value) = self.value {
            let raw = round(value / self.factor);
            if registers_of(self.value_type, self.order, raw).is_none() {
                return Err(format!("In \"{node}\", {} does not fit {}.", Now::Number(raw), self.value_type.name()));
            }
        }
        self.from.as_mut().map_or(Ok(()), |from| tidy_name(from, "picked value", node))
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.host.is_empty() {
            return Some("a host");
        }
        self.from.as_ref().is_some_and(String::is_empty).then_some("a picked value")
    }

    pub fn device(&self) -> String {
        device_of(&self.host, self.port)
    }

    /// What is sent, and what is said when the device took it. `picked` is the value of `from`.
    pub fn ask(&self, picked: Option<&str>) -> Result<(Ask, String), String> {
        let address = u16::try_from(self.address).map_err(|_| NOT_CALLABLE)?;
        let from = self.from.as_deref().unwrap_or("");
        let taken = |kind: Now| set_from(&kind, picked.unwrap_or("")).map_err(|why| format!("“{from}” {why}"));
        if self.table == Table::Coil {
            let on = match self.to {
                Some(To::Off) => false,
                Some(To::From) => taken(Now::Switch(false))? == Now::Switch(true),
                _ => true,
            };
            return Ok((Ask::Coil { address, on }, format!("Switched {}", Now::Switch(on))));
        }
        let value = match &self.from {
            // As it arrived: not held to what a data point takes, which would write another number.
            Some(_) => picked.and_then(as_number).ok_or_else(|| format!("“{from}” is not a number"))?,
            None => self.value.unwrap_or(0.0),
        };
        let raw = round(value / self.factor);
        let words = registers_of(self.value_type, self.order, raw).ok_or_else(|| {
            // What arrived is not repeated: this sentence goes into the log of the service.
            let what = if self.from.is_some() { format!("“{from}”") } else { Now::Number(raw).to_string() };
            format!("{what} does not fit {}", self.value_type.name())
        })?;
        let ask = match words[..] {
            [one] => Ask::Register { address, value: one },
            [first, second] => Ask::Registers { address, values: [first, second] },
            _ => return Err(WRONG_SIZE.to_string()),
        };
        // An integer type holds the nearest whole number, so that is what is said; of a float32
        // the number asked for.
        let held = if self.value_type == ValueType::Float32 { value } else { round(raw.round() * self.factor) };
        Ok((ask, format!("Written: {}", Now::Number(held))))
    }

    /// What Activity says of the write. A picked value stays a place.
    pub fn detail(&self) -> String {
        let (what, table) = match (self.table, &self.from, self.to) {
            (Table::Coil, None, Some(To::Off)) => ("off".to_string(), "coil"),
            (Table::Coil, None, _) => ("on".to_string(), "coil"),
            (table, from, _) => {
                let what = from.as_ref().map_or_else(|| Now::Number(self.value.unwrap_or(0.0)).to_string(), |from| format!("{{{from}}}"));
                (what, if table == Table::Coil { "coil" } else { "holding register" })
            }
        };
        format!("{} unit {}, {table} {}: {what}", self.device(), self.unit, self.address)
    }
}

/// The registers of a number; none: it does not fit the type.
fn registers_of(kind: ValueType, order: Order, number: f64) -> Option<Vec<u16>> {
    if !number.is_finite() {
        return None;
    }
    let whole = number.round();
    let fits = |least: f64, most: f64| (least..=most).contains(&whole).then_some(whole);
    let bits: u32 = match kind {
        ValueType::Uint16 => return Some(vec![fits(0.0, f64::from(u16::MAX))? as u16]),
        ValueType::Int16 => return Some(vec![fits(f64::from(i16::MIN), f64::from(i16::MAX))? as i16 as u16]),
        ValueType::Uint32 => fits(0.0, f64::from(u32::MAX))? as u32,
        ValueType::Int32 => fits(f64::from(i32::MIN), f64::from(i32::MAX))? as i32 as u32,
        ValueType::Float32 => {
            let float = number as f32;
            if !float.is_finite() {
                return None;
            }
            float.to_bits()
        }
    };
    let (high, low) = ((bits >> 16) as u16, bits as u16);
    Some(match order {
        Order::High => vec![high, low],
        Order::Low => vec![low, high],
    })
}

// ---------- the frames

/// One request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Read { table: Table, address: u16, count: u16 },
    Coil { address: u16, on: bool },
    Register { address: u16, value: u16 },
    Registers { address: u16, values: [u16; 2] },
}

impl Ask {
    fn function(&self) -> u8 {
        match self {
            Ask::Read { table, .. } => table.read_function(),
            Ask::Coil { .. } => 5,
            Ask::Register { .. } => 6,
            Ask::Registers { .. } => 16,
        }
    }

    /// The function and what follows it.
    fn body(&self) -> Vec<u8> {
        let mut out = vec![self.function()];
        let mut put = |word: u16| out.extend_from_slice(&word.to_be_bytes());
        match *self {
            Ask::Read { address, count, .. } => {
                put(address);
                put(count);
            }
            Ask::Coil { address, on } => {
                put(address);
                put(if on { 0xFF00 } else { 0 });
            }
            Ask::Register { address, value } => {
                put(address);
                put(value);
            }
            Ask::Registers { address, values } => {
                put(address);
                put(2);
                out.push(4);
                values.iter().for_each(|v| out.extend_from_slice(&v.to_be_bytes()));
            }
        }
        out
    }
}

/// The whole frame of a request.
pub fn frame(transaction: u16, unit: u8, ask: &Ask) -> Vec<u8> {
    let body = ask.body();
    let mut out = transaction.to_be_bytes().to_vec();
    out.extend_from_slice(&[0, 0]);
    // A request is some bytes long.
    out.extend_from_slice(&u16::try_from(body.len() + 1).unwrap_or(0).to_be_bytes());
    out.push(unit);
    out.extend_from_slice(&body);
    out
}

/// Why there is no value and nothing was taken.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// The device answered as Modbus does, and the answer is no: the connection stays.
    Device(String),
    /// No answer, or one that is none: the connection is closed.
    Link(String),
}

impl Fault {
    pub fn said(self) -> String {
        match self {
            Fault::Device(said) | Fault::Link(said) => said,
        }
    }
}

fn link(said: &str) -> Fault {
    Fault::Link(said.to_string())
}

/// What an exception of this code says.
fn refused(code: u8) -> String {
    let why = match code {
        1 => "it cannot do this",
        2 => "there is no such address",
        3 => "it does not take this value",
        4 => "it failed to carry this out",
        6 => "it is busy",
        10 => "the gateway has no way to it",
        11 => "the device behind the gateway does not answer",
        other => return format!("The device refused (code {other})"),
    };
    format!("The device says: {why}")
}

/// How many bytes follow the header of the answer to the request `transaction` of `unit`.
fn follows(transaction: u16, unit: u8, header: &[u8; HEADER]) -> Result<usize, Fault> {
    let [t0, t1, p0, p1, l0, l1, from] = *header;
    if [p0, p1] != [0, 0] {
        return Err(link(NOT_MODBUS));
    }
    let length = usize::from(u16::from_be_bytes([l0, l1]));
    if !LENGTH.contains(&length) {
        return Err(link(WRONG_SIZE));
    }
    if u16::from_be_bytes([t0, t1]) != transaction {
        return Err(link(OTHER_REQUEST));
    }
    if from != unit {
        return Err(link(OTHER_UNIT));
    }
    Ok(length - 1)
}

/// What a whole answer says to `ask`: the registers that were read, or the bits as 0 and 1; nothing
/// of a write.
pub fn answer(transaction: u16, unit: u8, ask: &Ask, frame: &[u8]) -> Result<Vec<u16>, Fault> {
    let header: &[u8; HEADER] = frame.first_chunk().ok_or_else(|| link(WRONG_SIZE))?;
    let follows = follows(transaction, unit, header)?;
    let body = frame.get(HEADER..).filter(|body| body.len() == follows).ok_or_else(|| link(WRONG_SIZE))?;
    let [function, rest @ ..] = body else { return Err(link(WRONG_SIZE)) };
    if *function == ask.function() | 0x80 {
        return match rest {
            [code] => Err(Fault::Device(refused(*code))),
            _ => Err(link(WRONG_SIZE)),
        };
    }
    if *function != ask.function() {
        return Err(link(OTHER_FUNCTION));
    }
    let Ask::Read { table, count, .. } = *ask else {
        // A write is answered with its address and what was written, or how many.
        let sent = ask.body();
        return if body.len() == 5 && sent.get(..5) == Some(body) { Ok(vec![]) } else { Err(link("The device did not confirm what was written")) };
    };
    let [bytes, data @ ..] = rest else { return Err(link(WRONG_SIZE)) };
    let count = usize::from(count);
    let wanted = if table.bits() { count.div_ceil(8) } else { count.saturating_mul(2) };
    if usize::from(*bytes) != wanted || data.len() != wanted {
        return Err(link(WRONG_SIZE));
    }
    Ok(if table.bits() {
        data.iter().flat_map(|byte| (0..8).map(move |bit| u16::from(byte >> bit & 1))).take(count).collect()
    } else {
        data.as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes).collect()
    })
}

// ---------- the connections

#[derive(Default)]
struct Link {
    stream: Option<TcpStream>,
    transaction: u16,
}

struct Slot {
    link: Arc<tokio::sync::Mutex<Link>>,
    used: Instant,
}

/// The connections to the devices, one for each `host:port`, shared by all nodes that name it.
/// Requests to one device go one after another; a device that is silent holds up nobody else.
#[derive(Default)]
pub struct Devices {
    held: Mutex<HashMap<String, Slot>>,
}

/// Closes what nobody used for a while.
fn idle_out(held: &mut HashMap<String, Slot>) {
    held.retain(|_, slot| Arc::strong_count(&slot.link) > 1 || slot.used.elapsed() < IDLE);
}

/// Nothing to read and not closed: an answer that came late, or an end, would show here.
fn quiet(stream: &TcpStream) -> bool {
    matches!(stream.try_read(&mut [0u8; 1]), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
}

async fn connect(host: &str, port: u32) -> Result<TcpStream, Fault> {
    // The last line: an empty host would be looked up as this computer.
    if host.is_empty() {
        return Err(link(NOT_CALLABLE));
    }
    let port = u16::try_from(port).map_err(|_| link(NOT_CALLABLE))?;
    let found = tokio::time::timeout(RESOLVE_WITHIN, tokio::net::lookup_host((host, port))).await.map_err(|_| link(NO_NAME))?.map_err(|_| link(NO_NAME))?;
    // A name cannot lead where its address could not be written.
    let found: Vec<SocketAddr> = found.filter(|a| xhttp::reachable(a.ip())).collect();
    if found.is_empty() {
        return Err(link(NOT_CALLABLE));
    }
    let first_that_takes = async {
        for address in found {
            if let Ok(stream) = TcpStream::connect(address).await {
                return Some(stream);
            }
        }
        None
    };
    tokio::time::timeout(CONNECT_WITHIN, first_that_takes).await.ok().flatten().ok_or_else(|| link(UNREACHABLE))
}

async fn exchange(stream: &mut TcpStream, transaction: u16, unit: u8, ask: &Ask) -> Result<Vec<u16>, Fault> {
    stream.write_all(&frame(transaction, unit, ask)).await.map_err(|_| link(LOST))?;
    let mut header = [0u8; HEADER];
    stream.read_exact(&mut header).await.map_err(|_| link(LOST))?;
    // Checked before the rest is read: at most 253 bytes follow.
    let follows = follows(transaction, unit, &header)?;
    let mut whole = header.to_vec();
    whole.resize(HEADER + follows, 0);
    let rest = whole.get_mut(HEADER..).ok_or_else(|| link(WRONG_SIZE))?;
    stream.read_exact(rest).await.map_err(|_| link("The answer of the device was cut short"))?;
    answer(transaction, unit, ask, &whole)
}

impl Devices {
    fn held(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Closes the connections nobody used for a while.
    pub fn tidy(&self) {
        idle_out(&mut self.held());
    }

    fn link_of(&self, device: &str) -> Result<Arc<tokio::sync::Mutex<Link>>, Fault> {
        let mut held = self.held();
        idle_out(&mut held);
        if !held.contains_key(device) && held.len() >= DEVICES_AT_MOST {
            return Err(Fault::Link(format!("{DEVICES_AT_MOST} Modbus devices are in use already")));
        }
        let slot = held.entry(device.to_string()).or_insert_with(|| Slot { link: Arc::default(), used: Instant::now() });
        slot.used = Instant::now();
        Ok(slot.link.clone())
    }

    /// Sends one request, once. After anything but an answer of the device the connection is
    /// closed, so a late answer is never read for the next request; a caller that gives up
    /// meanwhile closes it too.
    async fn ask(&self, host: &str, port: u32, unit: u32, ask: &Ask) -> Result<Vec<u16>, Fault> {
        let unit = u8::try_from(unit).map_err(|_| link(NOT_CALLABLE))?;
        let device = device_of(host, port);
        let shared = self.link_of(&device)?;
        let mut state = tokio::time::timeout(TURN_WITHIN, shared.lock()).await.map_err(|_| link(BUSY))?;
        state.transaction = state.transaction.wrapping_add(1);
        let transaction = state.transaction;
        let mut stream = match state.stream.take().filter(quiet) {
            Some(stream) => stream,
            None => connect(host, port).await?,
        };
        let silent = if matches!(ask, Ask::Read { .. }) { SILENT } else { SILENT_WRITE };
        let got = tokio::time::timeout(ANSWER_WITHIN, exchange(&mut stream, transaction, unit, ask)).await.unwrap_or_else(|_| Err(link(silent)));
        if !matches!(got, Err(Fault::Link(_))) {
            state.stream = Some(stream);
        }
        if let Some(slot) = self.held().get_mut(&device) {
            slot.used = Instant::now();
        }
        got
    }

    /// One reading of a "Modbus value" node, as text.
    pub async fn read(&self, reading: &Reading) -> Result<String, Fault> {
        let address = u16::try_from(reading.address).map_err(|_| link(NOT_CALLABLE))?;
        let words = self.ask(&reading.host, reading.port, reading.unit, &Ask::Read { table: reading.table, address, count: reading.registers() }).await?;
        reading.value(&words).ok_or_else(|| Fault::Device(NOT_A_NUMBER.to_string()))
    }

    /// The write of a "Write to Modbus" node.
    pub async fn write(&self, writing: &Writing, ask: &Ask) -> Result<(), String> {
        self.ask(&writing.host, writing.port, writing.unit, ask).await.map(|_| ()).map_err(Fault::said)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// How a stand-in device behaves.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum Mood {
        Good,
        /// Answers after the time of a request is over.
        Late,
        /// Closes the connection after its answer.
        Closes,
        Garbage,
        /// Answers with the exception "no such address".
        Refuses,
        /// Closes the connection without an answer.
        Drops,
    }

    /// A device: registers (a coil is one that is not 0), the frames it got, how many connections
    /// it took and how it behaves now.
    pub(crate) struct Device {
        pub port: u16,
        pub registers: Mutex<HashMap<u16, u16>>,
        pub got: Mutex<Vec<Vec<u8>>>,
        pub connections: std::sync::atomic::AtomicUsize,
        pub mood: Mutex<Mood>,
        /// Requests to this unit are dropped whatever the mood.
        pub dead_unit: Mutex<Option<u8>>,
    }

    fn reply(device: &Device, request: &[u8]) -> Vec<u8> {
        let word = |at: usize| u16::from_be_bytes([request[at], request[at + 1]]);
        let (function, address) = (request[7], word(8));
        let mut registers = device.registers.lock().unwrap();
        let at = |registers: &HashMap<u16, u16>, a: u16| registers.get(&a).copied().unwrap_or(0);
        let body = if *device.mood.lock().unwrap() == Mood::Refuses {
            vec![function | 0x80, 2]
        } else {
            match function {
                1 | 2 => vec![function, 1, u8::from(at(&registers, address) != 0)],
                3 | 4 => {
                    let count = word(10);
                    let mut out = vec![function, u8::try_from(count * 2).unwrap()];
                    (0..count).for_each(|n| out.extend_from_slice(&at(&registers, address + n).to_be_bytes()));
                    out
                }
                5 | 6 => {
                    registers.insert(address, word(10));
                    request[7..].to_vec()
                }
                _ => {
                    registers.insert(address, word(13));
                    registers.insert(address + 1, word(15));
                    request[7..12].to_vec()
                }
            }
        };
        let mut out = request[..4].to_vec();
        out.extend_from_slice(&u16::try_from(body.len() + 1).unwrap().to_be_bytes());
        out.push(request[6]);
        out.extend_from_slice(&body);
        out
    }

    pub(crate) async fn stand_in() -> Arc<Device> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = Arc::new(Device { port: listener.local_addr().unwrap().port(), registers: Default::default(), got: Default::default(), connections: Default::default(), mood: Mutex::new(Mood::Good), dead_unit: Default::default() });
        let held = device.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                held.connections.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let device = held.clone();
                tokio::spawn(async move {
                    loop {
                        let mut request = vec![0u8; 6];
                        if stream.read_exact(&mut request).await.is_err() {
                            return;
                        }
                        let length = usize::from(u16::from_be_bytes([request[4], request[5]]));
                        request.resize(6 + length, 0);
                        if stream.read_exact(&mut request[6..]).await.is_err() {
                            return;
                        }
                        device.got.lock().unwrap().push(request.clone());
                        let mood = *device.mood.lock().unwrap();
                        if mood == Mood::Drops || *device.dead_unit.lock().unwrap() == Some(request[6]) {
                            return;
                        }
                        let answer = if mood == Mood::Garbage { b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec() } else { reply(&device, &request) };
                        if mood == Mood::Late {
                            tokio::time::sleep(ANSWER_WITHIN * 2).await;
                        }
                        if stream.write_all(&answer).await.is_err() || mood == Mood::Closes {
                            return;
                        }
                    }
                });
            }
        });
        device
    }

    pub(crate) fn reading(port: u16) -> Reading {
        Reading { host: "127.0.0.1".into(), port: u32::from(port), ..Reading::default() }
    }

    fn connections(device: &Device) -> usize {
        device.connections.load(std::sync::atomic::Ordering::SeqCst)
    }

    const READ: Ask = Ask::Read { table: Table::Holding, address: 100, count: 2 };
    /// The answer to `READ` as request 7 of unit 1: registers 1 and 2.
    const GOOD: [u8; 13] = [0, 7, 0, 0, 0, 7, 1, 3, 4, 0, 1, 0, 2];

    #[test]
    fn requests_are_framed_as_modbus_says() {
        assert_eq!(frame(7, 1, &READ), [0, 7, 0, 0, 0, 6, 1, 3, 0, 100, 0, 2]);
        for (table, function) in [(Table::Coil, 1), (Table::Input, 2), (Table::Holding, 3), (Table::InputRegister, 4)] {
            assert_eq!(frame(1, 2, &Ask::Read { table, address: 0, count: 1 })[7], function);
        }
        assert_eq!(frame(1, 1, &Ask::Coil { address: 3, on: true }), [0, 1, 0, 0, 0, 6, 1, 5, 0, 3, 0xFF, 0]);
        assert_eq!(frame(1, 1, &Ask::Coil { address: 3, on: false })[10..], [0, 0]);
        assert_eq!(frame(1, 1, &Ask::Register { address: 7, value: 215 }), [0, 1, 0, 0, 0, 6, 1, 6, 0, 7, 0, 215]);
        assert_eq!(frame(1, 1, &Ask::Registers { address: 7, values: [1, 2] }), [0, 1, 0, 0, 0, 11, 1, 16, 0, 7, 0, 2, 4, 0, 1, 0, 2]);
    }

    #[test]
    fn an_answer_is_taken_only_when_everything_of_it_fits() {
        assert_eq!(answer(7, 1, &READ, &GOOD), Ok(vec![1, 2]));
        let with = |at: usize, byte: u8| {
            let mut bytes = GOOD.to_vec();
            bytes[at] = byte;
            answer(7, 1, &READ, &bytes)
        };
        assert_eq!(with(1, 8), Err(link(OTHER_REQUEST)));
        assert_eq!(with(3, 1), Err(link(NOT_MODBUS)));
        // The length field says too little, too much, nothing and 65535.
        for length in [0u16, 2, 6, 8, 255, 65_535] {
            let mut bytes = GOOD.to_vec();
            bytes[4..6].copy_from_slice(&length.to_be_bytes());
            assert_eq!(answer(7, 1, &READ, &bytes), Err(link(WRONG_SIZE)), "{length}");
        }
        assert_eq!(with(6, 2), Err(link(OTHER_UNIT)));
        assert_eq!(with(7, 4), Err(link(OTHER_FUNCTION)));
        // A byte count that does not match.
        for count in [0, 2, 3, 5, 255] {
            assert_eq!(with(8, count), Err(link(WRONG_SIZE)), "{count}");
        }
        for cut in 0..GOOD.len() {
            assert_eq!(answer(7, 1, &READ, &GOOD[..cut]), Err(link(WRONG_SIZE)), "{cut}");
        }
        let mut longer = GOOD.to_vec();
        longer.push(0);
        assert_eq!(answer(7, 1, &READ, &longer), Err(link(WRONG_SIZE)));
        assert_eq!(answer(7, 1, &Ask::Read { table: Table::Coil, address: 0, count: 1 }, &[0, 7, 0, 0, 0, 4, 1, 1, 1, 1]), Ok(vec![1]));
    }

    #[test]
    fn an_exception_is_said_in_words() {
        let said = |code: u8| answer(7, 1, &READ, &[0, 7, 0, 0, 0, 3, 1, 0x83, code]);
        assert_eq!(said(2), Err(Fault::Device("The device says: there is no such address".into())));
        for code in [1, 3, 4, 6, 10, 11] {
            assert!(said(code).unwrap_err().said().starts_with("The device says: "), "{code}");
        }
        assert_eq!(said(5), Err(Fault::Device("The device refused (code 5)".into())));
        assert_eq!(answer(7, 1, &READ, &[0, 7, 0, 0, 0, 4, 1, 0x83, 2, 0]), Err(link(WRONG_SIZE)));
    }

    #[test]
    fn a_write_is_taken_only_with_its_echo() {
        for ask in [Ask::Coil { address: 3, on: true }, Ask::Register { address: 7, value: 9 }, Ask::Registers { address: 7, values: [1, 2] }] {
            let sent = frame(1, 1, &ask);
            let mut echo = sent[..12].to_vec();
            echo[5] = 6;
            assert_eq!(answer(1, 1, &ask, &echo), Ok(vec![]), "{ask:?}");
            echo[11] ^= 1;
            assert!(matches!(answer(1, 1, &ask, &echo), Err(Fault::Link(_))), "{ask:?}");
        }
    }

    #[test]
    fn every_type_and_order_reads_and_writes_back() {
        let node = |value_type, order, factor| Reading { value_type, order, factor, ..Reading::default() };
        for (kind, order, words, text) in [
            (ValueType::Uint16, Order::High, vec![65_535], "65535"),
            (ValueType::Int16, Order::High, vec![0xFFFF], "-1"),
            (ValueType::Uint32, Order::High, vec![1, 2], "65538"),
            (ValueType::Uint32, Order::Low, vec![2, 1], "65538"),
            (ValueType::Int32, Order::High, vec![0xFFFF, 0xFFFE], "-2"),
            (ValueType::Int32, Order::Low, vec![0xFFFE, 0xFFFF], "-2"),
            (ValueType::Float32, Order::High, vec![0x41AD, 0x999A], "21.7"),
            (ValueType::Float32, Order::Low, vec![0x999A, 0x41AD], "21.7"),
        ] {
            assert_eq!(node(kind, order, 1.0).value(&words), Some(text.to_string()), "{kind:?} {order:?}");
            assert_eq!(registers_of(kind, order, text.parse().unwrap()), Some(words), "{kind:?} {order:?}");
        }
        assert_eq!(node(ValueType::Uint16, Order::High, 0.1).value(&[217]), Some("21.7".into()));
        assert_eq!(node(ValueType::Int16, Order::High, -10.0).value(&[0]), Some("0".into()));
        for nothing in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bits = nothing.to_bits();
            assert_eq!(node(ValueType::Float32, Order::High, 1.0).value(&[(bits >> 16) as u16, bits as u16]), None);
        }
        assert_eq!(Reading { table: Table::Coil, ..Reading::default() }.value(&[1]), Some("on".into()));
        assert_eq!(Reading { table: Table::Input, ..Reading::default() }.value(&[0]), Some("off".into()));
    }

    #[test]
    fn a_write_divides_by_the_factor_and_refuses_what_does_not_fit() {
        let node = |value_type, value: f64, factor| Writing { value_type, value: Some(value), factor, ..Writing::default() };
        let asked = |w: Writing| w.ask(None);
        assert_eq!(asked(node(ValueType::Uint16, 21.5, 0.1)), Ok((Ask::Register { address: 0, value: 215 }, "Written: 21.5".into())));
        assert_eq!(asked(node(ValueType::Uint16, 2.6, 1.0)), Ok((Ask::Register { address: 0, value: 3 }, "Written: 3".into())));
        assert_eq!(asked(node(ValueType::Uint16, 65_536.0, 1.0)), Err("65536 does not fit uint16".into()));
        assert_eq!(asked(node(ValueType::Uint16, -1.0, 1.0)), Err("-1 does not fit uint16".into()));
        assert_eq!(asked(node(ValueType::Int16, 4000.0, 0.1)), Err("40000 does not fit int16".into()));
        assert_eq!(asked(node(ValueType::Uint32, 5e9, 1.0)), Err("5000000000 does not fit uint32".into()));
        assert!(asked(node(ValueType::Float32, 1e39, 1.0)).is_err());
        let picked = Writing { from: Some("level".into()), ..Writing::default() };
        assert_eq!(picked.ask(Some("12")).map(|a| a.0), Ok(Ask::Register { address: 0, value: 12 }));
        assert_eq!(picked.ask(Some("warm")), Err("“level” is not a number".into()));
        assert_eq!(picked.ask(Some("70000")), Err("“level” does not fit uint16".into()));
        let coil = Writing { table: Table::Coil, to: Some(To::From), from: Some("door".into()), ..Writing::default() };
        for (value, on) in [("on", true), ("TRUE", true), ("1", true), ("off", false), ("false", false), ("0", false)] {
            assert_eq!(coil.ask(Some(value)).map(|a| a.0), Ok(Ask::Coil { address: 0, on }), "{value}");
        }
        assert_eq!(coil.ask(Some("open")), Err("“door” is not on or off".into()));
        assert_eq!(coil.detail(), ":502 unit 1, coil 0: {door}");
        // Not held to what a data point takes before the factor is applied.
        let large = Writing { value_type: ValueType::Uint32, factor: 1e6, from: Some("count".into()), ..Writing::default() };
        assert_eq!(large.ask(Some("9e12")), Ok((Ask::Registers { address: 0, values: [(9_000_000u32 >> 16) as u16, 9_000_000u32 as u16] }, "Written: 9000000000000".into())));
        assert_eq!(large.ask(Some("inf")), Err("“count” is not a number".into()));
        // A float32 says what was asked for.
        let float = Writing { value_type: ValueType::Float32, value: Some(0.1), ..Writing::default() };
        assert_eq!(float.ask(None).map(|a| a.1), Ok("Written: 0.1".into()));
    }

    #[test]
    fn the_parameters_are_checked_with_a_sentence_each() {
        let said = |change: fn(&mut Reading)| {
            let mut node = reading(502);
            change(&mut node);
            node.tidy_and_check("Meter")
        };
        assert_eq!(said(|_| {}), Ok(()));
        assert_eq!(said(|n| n.host = " vms.example ".into()), Ok(()));
        assert_eq!(said(|n| n.host = "[::1]".into()), Ok(()));
        assert_eq!(said(|n| n.host = "169.254.1.1".into()), Err("The host of \"Meter\" cannot be called.".into()));
        assert_eq!(said(|n| n.host = "224.0.0.1".into()), Err("The host of \"Meter\" cannot be called.".into()));
        for host in ["vms.example:502", "a/b", "{source}"] {
            let mut node = reading(502);
            node.host = host.into();
            assert_eq!(node.tidy_and_check("Meter"), Err("The host of \"Meter\" is a name or an IP address, without a port or a path.".into()), "{host}");
        }
        assert_eq!(said(|n| n.port = 0), Err("The port of \"Meter\" is from 1 to 65535.".into()));
        assert_eq!(said(|n| n.unit = 256), Err("The unit of \"Meter\" is from 0 to 255.".into()));
        assert_eq!(said(|n| n.address = 65_536), Err("The address of \"Meter\" is from 0 to 65535.".into()));
        assert_eq!(said(|n| (n.address, n.value_type) = (65_535, ValueType::Int32)), Err("The value of \"Meter\" takes two registers: its address is at most 65534.".into()));
        assert_eq!(said(|n| n.factor = 0.0), Err("The factor of \"Meter\" is a number other than 0.".into()));
        assert_eq!(said(|n| n.factor = f64::NAN), Err("The factor of \"Meter\" is a number other than 0.".into()));
        assert_eq!(said(|n| n.every = 0), Err("\"Meter\" is read every 1 to 3600 seconds.".into()));
        assert_eq!(said(|n| n.every = 3601), Err("\"Meter\" is read every 1 to 3600 seconds.".into()));
        assert!(said(|n| n.name = "source".into()).unwrap_err().starts_with("The name of the value of \"Meter\" cannot be used"));
        assert_eq!(Writing { table: Table::Input, ..Writing::default() }.tidy_and_check("Relay"), Err("\"Relay\" writes a coil or a holding register.".into()));
        assert!(Writing { from: Some("1a".into()), ..Writing::default() }.tidy_and_check("Relay").is_err());
        assert!(Writing { value: Some(f64::INFINITY), ..Writing::default() }.tidy_and_check("Relay").is_err());
        assert_eq!(Writing { value: Some(70_000.0), ..Writing::default() }.tidy_and_check("Relay"), Err("In \"Relay\", 70000 does not fit uint16.".into()));
        assert_eq!(Writing { value: Some(7000.0), factor: 0.1, ..Writing::default() }.tidy_and_check("Relay"), Err("In \"Relay\", 70000 does not fit uint16.".into()));
        assert_eq!(Writing { value: Some(70_000.0), factor: 10.0, ..Writing::default() }.tidy_and_check("Relay"), Ok(()));
        assert_eq!(said(|n| (n.every, n.fires) = (1, Fires::Always)), Err("\"Meter\" starts the rule at every reading, so it is read every 2 seconds or more.".into()));
        assert_eq!(said(|n| (n.every, n.fires) = (2, Fires::Always)), Ok(()));
        assert_eq!(said(|n| n.every = 1), Ok(()));
        assert_eq!(device_of("0::1", 502), device_of("::1", 502));
        assert_eq!((device_of("[0:0::1]", 502), device_of("VMS.Example", 502)), ("[::1]:502".to_string(), "vms.example:502".to_string()));
        assert_eq!((Reading::default().lacks(), Writing::default().lacks()), (Some("a host"), Some("a host")));
        assert_eq!(Reading { host: "a".into(), name: String::new(), ..Reading::default() }.lacks(), Some("a name for its value"));
    }

    #[tokio::test]
    async fn a_device_is_read_and_written_over_one_connection() {
        let device = stand_in().await;
        device.registers.lock().unwrap().insert(0, 215);
        let devices = Devices::default();
        let node = Reading { factor: 0.1, ..reading(device.port) };
        assert_eq!(devices.read(&node).await, Ok("21.5".into()));
        let writing = Writing { host: node.host.clone(), port: node.port, value_type: ValueType::Int32, value: Some(-2.0), address: 4, ..Writing::default() };
        let (ask, _) = writing.ask(None).unwrap();
        assert_eq!(devices.write(&writing, &ask).await, Ok(()));
        assert_eq!(devices.read(&Reading { value_type: ValueType::Int32, address: 4, ..reading(device.port) }).await, Ok("-2".into()));
        assert_eq!(connections(&device), 1);
    }

    #[tokio::test]
    async fn a_late_answer_is_never_taken_for_the_next_request() {
        let device = stand_in().await;
        device.registers.lock().unwrap().insert(0, 1);
        let devices = Devices::default();
        *device.mood.lock().unwrap() = Mood::Late;
        assert_eq!(devices.read(&reading(device.port)).await, Err(link(SILENT)));
        *device.mood.lock().unwrap() = Mood::Good;
        device.registers.lock().unwrap().insert(0, 2);
        assert_eq!(devices.read(&reading(device.port)).await, Ok("2".into()));
        assert_eq!(connections(&device), 2);
    }

    #[tokio::test]
    async fn a_device_that_closes_or_sends_garbage_gets_a_new_connection() {
        let device = stand_in().await;
        let devices = Devices::default();
        *device.mood.lock().unwrap() = Mood::Closes;
        assert_eq!(devices.read(&reading(device.port)).await, Ok("0".into()));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(devices.read(&reading(device.port)).await, Ok("0".into()), "the end was seen before the request");
        *device.mood.lock().unwrap() = Mood::Garbage;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(devices.read(&reading(device.port)).await, Err(link(NOT_MODBUS)));
        *device.mood.lock().unwrap() = Mood::Refuses;
        assert!(matches!(devices.read(&reading(device.port)).await, Err(Fault::Device(_))));
        assert_eq!(connections(&device), 4);
    }

    #[tokio::test]
    async fn thirty_two_devices_at_once_and_an_idle_one_is_closed() {
        let devices = Devices::default();
        let held: Vec<_> = (0..DEVICES_AT_MOST).map(|n| devices.link_of(&format!("192.0.2.{n}:502")).unwrap()).collect();
        assert_eq!(devices.link_of("198.51.100.1:502").err(), Some(link("32 Modbus devices are in use already")));
        assert!(devices.link_of("192.0.2.0:502").is_ok());
        drop(held);
        tokio::time::sleep(IDLE + Duration::from_millis(100)).await;
        devices.tidy();
        assert!(devices.held().is_empty());
        assert!(devices.link_of("198.51.100.1:502").is_ok());
    }
}
