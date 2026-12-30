//! Modbus TCP for the data points of connectors (points.rs): what a point reads and writes with its
//! check, the frames, the values of registers and the connections to the devices. Modbus has no sign-in and no encryption, and a device's answer is read as that of a
//! stranger: never more than a frame may have, every length checked.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::points::{valid, Now};
use crate::xhttp::{self, BUILT_IN};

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

const NOT_MODBUS: &str = "The device gave an answer that is not Modbus";
const OTHER_REQUEST: &str = "The device answered another request";
const OTHER_UNIT: &str = "Another unit answered than the one that was asked";
const OTHER_FUNCTION: &str = "The device answered another function";
const WRONG_SIZE: &str = "The answer of the device does not have the size it should";
const NOT_A_NUMBER: &str = "The device holds something that is not a number";
const TOO_LARGE: &str = "The number is too large";
const NOT_CALLABLE: &str = "This address cannot be called";
const NO_NAME: &str = "The name of the device could not be looked up";
const UNREACHABLE: &str = "The device could not be reached";
const LOST: &str = "The connection to the device was lost";
const SILENT: &str = "The device did not answer in time";
const SILENT_WRITE: &str = "The device did not answer in time. It may have been written all the same";
const BUSY: &str = "The device is busy with other requests";

// ---------- what a data point reads and writes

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

/// What a data point of a Modbus connector reads, and writes where `writable`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Register {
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
    /// Rules may write it: only a coil or a holding register.
    pub writable: bool,
}

impl Default for Register {
    fn default() -> Self {
        Register { unit: 1, table: Table::Holding, address: 0, value_type: ValueType::Uint16, order: Order::High, factor: 1.0, every: 5, writable: false }
    }
}

pub(crate) fn tidy_name(name: &mut String, what: &str, node: &str) -> Result<(), String> {
    *name = name.trim().to_string();
    if name.is_empty() || xhttp::pick_name_ok(name) {
        return Ok(());
    }
    Err(format!("The {what} of \"{node}\" cannot be used: a letter, then letters, digits and underscores, at most 24, and none of point, {}.", BUILT_IN.join(", ")))
}

/// Where a device is, as its connector says.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub host: String,
    pub port: u32,
}

impl Target {
    pub fn device(&self) -> String {
        device_of(&self.host, self.port)
    }
}

/// `host:port` as one device is told from another: a name in small letters, an address written
/// one way (`0::1` is `::1`).
pub(crate) fn device_of(host: &str, port: u32) -> String {
    let bare = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
    let host = bare.parse::<IpAddr>().map_or_else(|_| host.to_ascii_lowercase(), |ip| ip.to_canonical().to_string());
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

/// Twelve figures of a number: a tenth of 217 is 21.7, not 21.700000000000003.
pub(crate) fn round(v: f64) -> f64 {
    // Adding nothing makes -0 a plain 0.
    format!("{v:.11e}").parse::<f64>().unwrap_or(v) + 0.0
}

impl Register {
    pub fn tidy_and_check(&mut self, name: &str) -> Result<(), String> {
        if self.table.bits() {
            (self.value_type, self.order, self.factor) = (ValueType::Uint16, Order::High, 1.0);
        }
        self.writable &= matches!(self.table, Table::Coil | Table::Holding);
        if self.unit > 255 {
            return Err(format!("The unit of \"{name}\" is from 0 to 255."));
        }
        if self.address > 65_535 {
            return Err(format!("The address of \"{name}\" is from 0 to 65535."));
        }
        if self.address + u32::from(self.registers()) > 65_536 {
            return Err(format!("The value of \"{name}\" takes two registers: its address is at most 65534."));
        }
        if !self.factor.is_finite() || self.factor == 0.0 {
            return Err(format!("The factor of \"{name}\" is a number other than 0."));
        }
        if !(1..=3600).contains(&self.every) {
            return Err(format!("\"{name}\" is read every 1 to 3600 seconds."));
        }
        Ok(())
    }

    /// A coil or a discrete input: on or off.
    pub fn bits(&self) -> bool {
        self.table.bits()
    }

    /// Whether both read the same: then a value of one is one of the other.
    pub fn same_thing(&self, other: &Register) -> bool {
        (self.unit, self.table, self.address, self.value_type, self.order, self.factor) == (other.unit, other.table, other.address, other.value_type, other.order, other.factor)
    }

    fn registers(&self) -> u16 {
        if self.table.bits() { 1 } else { self.value_type.registers() }
    }

    /// The addresses it takes: the first, and the one after the last.
    pub fn span(&self) -> (u32, u32) {
        (self.address, self.address.saturating_add(u32::from(self.registers())))
    }

    /// How many addresses of its table one request may read.
    pub fn at_once(&self) -> u32 {
        if self.table.bits() { 2000 } else { 125 }
    }

    /// Its value among `words`, which were read from the address `from` on.
    pub fn among(&self, from: u32, words: &[u16]) -> Result<Now, Fault> {
        let at = self.address.checked_sub(from).and_then(|at| usize::try_from(at).ok()).ok_or_else(|| link(WRONG_SIZE))?;
        let own = words.get(at..).and_then(|rest| rest.get(..usize::from(self.registers()))).ok_or_else(|| link(WRONG_SIZE))?;
        self.taken(own)
    }

    /// The value from what the device answered: a switch, or the number times the factor.
    fn value(&self, words: &[u16]) -> Option<Now> {
        if self.table.bits() {
            return Some(Now::Switch(*words.first()? != 0));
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
        value.is_finite().then(|| Now::Number(round(value)))
    }

    /// The value of an answer to a reading. One beyond what a data point takes is refused: clamped it
    /// would be another number than the device's.
    fn taken(&self, words: &[u16]) -> Result<Now, Fault> {
        match self.value(words) {
            None => Err(Fault::Device(NOT_A_NUMBER.to_string())),
            Some(Now::Number(v)) if !valid(v) => Err(Fault::Device(TOO_LARGE.to_string())),
            Some(value) => Ok(value),
        }
    }

    /// What is sent to write `wanted`, and what is said when the device took it. `from` names the
    /// picked value it is, when it is one.
    pub fn ask(&self, wanted: &Now, from: Option<&str>) -> Result<(Ask, String), String> {
        let address = u16::try_from(self.address).map_err(|_| NOT_CALLABLE)?;
        let value = match (self.table, wanted) {
            (Table::Coil, Now::Switch(on)) => return Ok((Ask::Coil { address, on: *on }, format!("Switched {wanted}"))),
            (Table::Holding, Now::Number(value)) => *value,
            _ => return Err("This action does not fit the kind of its data point".to_string()),
        };
        let raw = round(value / self.factor);
        let words = registers_of(self.value_type, self.order, raw).ok_or_else(|| {
            // What arrived is not repeated: this sentence goes into the log of the service.
            let what = from.map_or_else(|| Now::Number(raw).to_string(), |from| format!("“{from}”"));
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

    /// What Activity says of a write of `what`, at the connector `name`. A picked value stays a place.
    pub fn detail(&self, name: &str, target: &Target, what: &str) -> String {
        let table = if self.table == Table::Coil { "coil" } else { "holding register" };
        format!("{name} ({}) unit {}, {table} {}: {what}", target.device(), self.unit, self.address)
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
    /// No connection could be made.
    Unreachable(String),
}

impl Fault {
    pub fn said(self) -> String {
        match self {
            Fault::Device(said) | Fault::Link(said) | Fault::Unreachable(said) => said,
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

/// What came of `Devices::change`.
pub enum Reckoned<T> {
    /// Nothing was written: there was no reading.
    Unread(Fault),
    /// Nothing was written: what was to be made of the value is not possible.
    Unfit(String),
    /// Written once, with what came of it.
    Written(T, Result<(), Fault>),
}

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

    /// The connection of a device, to this caller alone until it is dropped.
    async fn turn(&self, device: &str) -> Result<tokio::sync::OwnedMutexGuard<Link>, Fault> {
        let shared = self.link_of(device)?;
        tokio::time::timeout(TURN_WITHIN, shared.lock_owned()).await.map_err(|_| link(BUSY))
    }

    async fn ask(&self, host: &str, port: u32, unit: u32, ask: &Ask) -> Result<Vec<u16>, Fault> {
        let unit = u8::try_from(unit).map_err(|_| link(NOT_CALLABLE))?;
        let mut state = self.turn(&device_of(host, port)).await?;
        self.over(&mut state, host, port, unit, ask).await
    }

    /// Sends one request, once, over the connection that is held. After anything but an answer of the
    /// device it is closed, so a late answer is never read for the next request; a caller that gives up
    /// meanwhile closes it too.
    async fn over(&self, state: &mut Link, host: &str, port: u32, unit: u8, ask: &Ask) -> Result<Vec<u16>, Fault> {
        let device = device_of(host, port);
        state.transaction = state.transaction.wrapping_add(1);
        let transaction = state.transaction;
        let mut stream = match state.stream.take().filter(quiet) {
            Some(stream) => stream,
            None => connect(host, port).await.map_err(|why| Fault::Unreachable(why.said()))?,
        };
        let silent = if matches!(ask, Ask::Read { .. }) { SILENT } else { SILENT_WRITE };
        let got = tokio::time::timeout(ANSWER_WITHIN, exchange(&mut stream, transaction, unit, ask)).await.unwrap_or_else(|_| Err(link(silent)));
        if !matches!(got, Err(Fault::Link(_) | Fault::Unreachable(_))) {
            state.stream = Some(stream);
        }
        if let Some(slot) = self.held().get_mut(&device) {
            slot.used = Instant::now();
        }
        got
    }

    /// One reading of a register.
    pub async fn read(&self, target: &Target, register: &Register) -> Result<Now, Fault> {
        let (from, to) = register.span();
        register.among(from, &self.read_span(target, register, from, to).await?)
    }

    /// What the addresses `from` to before `to` of the unit and the table of `like` hold, in one request.
    pub async fn read_span(&self, target: &Target, like: &Register, from: u32, to: u32) -> Result<Vec<u16>, Fault> {
        let (Ok(address), Ok(count)) = (u16::try_from(from), u16::try_from(to.saturating_sub(from))) else { return Err(link(NOT_CALLABLE)) };
        self.ask(&target.host, target.port, like.unit, &Ask::Read { table: like.table, address, count }).await
    }

    /// Whether the device takes a connection now; it is closed again and nothing is sent. One that is still open says
    /// nothing of a device that lost its power, and some devices take one at a time: it is closed first.
    pub async fn knock(&self, target: &Target) -> Result<(), Fault> {
        let mut state = self.turn(&target.device()).await?;
        state.stream = None;
        connect(&target.host, target.port).await.map(drop).map_err(|why| Fault::Unreachable(why.said()))
    }

    /// Reads a register and writes what `reckon` makes of it, with the device to itself in between, so
    /// that two of them never reckon from the same number. Sent once each; a failed reading writes
    /// nothing.
    pub async fn change<T>(&self, target: &Target, register: &Register, reckon: impl FnOnce(&Now) -> Result<(Ask, T), String>) -> Reckoned<T> {
        let (Ok(unit), Ok(address)) = (u8::try_from(register.unit), u16::try_from(register.address)) else { return Reckoned::Unread(link(NOT_CALLABLE)) };
        let mut state = match self.turn(&target.device()).await {
            Ok(state) => state,
            Err(why) => return Reckoned::Unread(why),
        };
        let read = Ask::Read { table: register.table, address, count: register.registers() };
        let held = self.over(&mut state, &target.host, target.port, unit, &read).await.and_then(|words| register.taken(&words));
        let (ask, more) = match held {
            Err(why) => return Reckoned::Unread(why),
            Ok(held) => match reckon(&held) {
                Ok(made) => made,
                Err(why) => return Reckoned::Unfit(why),
            },
        };
        let wrote = self.over(&mut state, &target.host, target.port, unit, &ask).await.map(drop);
        Reckoned::Written(more, wrote)
    }

    /// One write, as `Register::ask` made it.
    pub async fn write(&self, target: &Target, unit: u32, ask: &Ask) -> Result<(), Fault> {
        self.ask(&target.host, target.port, unit, ask).await.map(|_| ())
    }
}

/// Whether the device takes a connection; it is closed again and nothing is sent.
pub async fn reach(target: &Target) -> Result<(), String> {
    connect(&target.host, target.port).await.map(drop).map_err(Fault::said)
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
        /// Readings of this address are dropped too, also among others.
        pub dead_address: Mutex<Option<u16>>,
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
                1 | 2 => {
                    let mut bits = vec![0u8; usize::from(word(10)).div_ceil(8)];
                    (0..word(10)).filter(|n| at(&registers, address + n) != 0).for_each(|n| bits[usize::from(n / 8)] |= 1 << (n % 8));
                    [vec![function, u8::try_from(bits.len()).unwrap()], bits].concat()
                }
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

    /// The addresses a request reads.
    pub(crate) fn reads_of(request: &[u8]) -> std::ops::Range<u16> {
        let word = |at: usize| u16::from_be_bytes([request[at], request[at + 1]]);
        if request[7] <= 4 { word(8)..word(8) + word(10) } else { 0..0 }
    }

    pub(crate) async fn stand_in() -> Arc<Device> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let device = Arc::new(Device { port: listener.local_addr().unwrap().port(), registers: Default::default(), got: Default::default(), connections: Default::default(), mood: Mutex::new(Mood::Good), dead_unit: Default::default(), dead_address: Default::default() });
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
                        if mood == Mood::Drops || *device.dead_unit.lock().unwrap() == Some(request[6]) || device.dead_address.lock().unwrap().is_some_and(|dead| reads_of(&request).contains(&dead)) {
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

    fn holding() -> Register {
        Register::default()
    }

    fn target(port: u16) -> Target {
        Target { host: "127.0.0.1".into(), port: u32::from(port) }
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
        let of = |value_type, order, factor| Register { value_type, order, factor, ..holding() };
        for (kind, order, words, number) in [
            (ValueType::Uint16, Order::High, vec![65_535], 65_535.0),
            (ValueType::Int16, Order::High, vec![0xFFFF], -1.0),
            (ValueType::Uint32, Order::High, vec![1, 2], 65_538.0),
            (ValueType::Uint32, Order::Low, vec![2, 1], 65_538.0),
            (ValueType::Int32, Order::High, vec![0xFFFF, 0xFFFE], -2.0),
            (ValueType::Int32, Order::Low, vec![0xFFFE, 0xFFFF], -2.0),
            (ValueType::Float32, Order::High, vec![0x41AD, 0x999A], 21.7),
            (ValueType::Float32, Order::Low, vec![0x999A, 0x41AD], 21.7),
        ] {
            assert_eq!(of(kind, order, 1.0).value(&words), Some(Now::Number(number)), "{kind:?} {order:?}");
            assert_eq!(registers_of(kind, order, number), Some(words), "{kind:?} {order:?}");
        }
        assert_eq!(of(ValueType::Uint16, Order::High, 0.1).value(&[217]), Some(Now::Number(21.7)));
        assert_eq!(of(ValueType::Int16, Order::High, -10.0).value(&[0]).map(|v| v.to_string()), Some("0".into()));
        for nothing in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bits = nothing.to_bits();
            assert_eq!(of(ValueType::Float32, Order::High, 1.0).value(&[(bits >> 16) as u16, bits as u16]), None);
        }
        assert_eq!(Register { table: Table::Coil, ..holding() }.value(&[1]), Some(Now::Switch(true)));
        assert_eq!(Register { table: Table::Input, ..holding() }.value(&[0]), Some(Now::Switch(false)));
    }

    #[test]
    fn a_write_divides_by_the_factor_and_refuses_what_does_not_fit() {
        let asked = |value_type, value: f64, factor| Register { value_type, factor, ..holding() }.ask(&Now::Number(value), None);
        assert_eq!(asked(ValueType::Uint16, 21.5, 0.1), Ok((Ask::Register { address: 0, value: 215 }, "Written: 21.5".into())));
        assert_eq!(asked(ValueType::Uint16, 2.6, 1.0), Ok((Ask::Register { address: 0, value: 3 }, "Written: 3".into())));
        assert_eq!(asked(ValueType::Uint16, 65_536.0, 1.0), Err("65536 does not fit uint16".into()));
        assert_eq!(asked(ValueType::Uint16, -1.0, 1.0), Err("-1 does not fit uint16".into()));
        assert_eq!(asked(ValueType::Int16, 4000.0, 0.1), Err("40000 does not fit int16".into()));
        assert_eq!(asked(ValueType::Uint32, 5e9, 1.0), Err("5000000000 does not fit uint32".into()));
        assert!(asked(ValueType::Float32, 1e39, 1.0).is_err());
        assert_eq!(holding().ask(&Now::Number(70_000.0), Some("level")), Err("“level” does not fit uint16".into()));
        let coil = Register { table: Table::Coil, ..holding() };
        assert_eq!(coil.ask(&Now::Switch(false), None), Ok((Ask::Coil { address: 0, on: false }, "Switched off".into())));
        assert!(coil.ask(&Now::Number(1.0), None).is_err() && holding().ask(&Now::Switch(true), None).is_err());
        let meter = Target { host: "192.0.2.10".into(), port: 502 };
        assert_eq!(coil.detail("Meter room", &meter, "{door}"), "Meter room (192.0.2.10:502) unit 1, coil 0: {door}");
        // Not held to what a data point takes before the factor is applied.
        let large = Register { value_type: ValueType::Uint32, factor: 1e6, ..holding() };
        assert_eq!(large.ask(&Now::Number(9e12), Some("count")), Ok((Ask::Registers { address: 0, values: [(9_000_000u32 >> 16) as u16, 9_000_000u32 as u16] }, "Written: 9000000000000".into())));
        // A float32 says what was asked for.
        let float = Register { value_type: ValueType::Float32, ..holding() };
        assert_eq!(float.ask(&Now::Number(0.1), None).map(|a| a.1), Ok("Written: 0.1".into()));
    }

    #[test]
    fn a_register_is_checked_with_a_sentence_each_and_is_writable_only_where_it_can_be() {
        let said = |change: fn(&mut Register)| {
            let mut register = holding();
            change(&mut register);
            register.tidy_and_check("Meter")
        };
        assert_eq!(said(|_| {}), Ok(()));
        assert_eq!(said(|n| n.unit = 256), Err("The unit of \"Meter\" is from 0 to 255.".into()));
        assert_eq!(said(|n| n.address = 65_536), Err("The address of \"Meter\" is from 0 to 65535.".into()));
        assert_eq!(said(|n| (n.address, n.value_type) = (65_535, ValueType::Int32)), Err("The value of \"Meter\" takes two registers: its address is at most 65534.".into()));
        assert_eq!(said(|n| n.factor = 0.0), Err("The factor of \"Meter\" is a number other than 0.".into()));
        assert_eq!(said(|n| n.factor = f64::NAN), Err("The factor of \"Meter\" is a number other than 0.".into()));
        for every in [0, 3601] {
            let mut register = Register { every, ..holding() };
            assert_eq!(register.tidy_and_check("Meter"), Err("\"Meter\" is read every 1 to 3600 seconds.".into()));
        }
        for (table, writable) in [(Table::Coil, true), (Table::Holding, true), (Table::Input, false), (Table::InputRegister, false)] {
            let mut register = Register { table, writable: true, value_type: ValueType::Float32, factor: 2.0, ..holding() };
            register.tidy_and_check("Meter").unwrap();
            assert_eq!(register.writable, writable, "{table:?}");
            // Of a bit there is no type and no factor.
            assert_eq!((register.value_type == ValueType::Uint16, register.factor == 1.0), (register.bits(), register.bits()));
        }
        assert!(holding().same_thing(&Register { every: 30, writable: true, ..holding() }) && !holding().same_thing(&Register { address: 1, ..holding() }));
        assert_eq!(device_of("0::1", 502), device_of("::1", 502));
        assert_eq!((device_of("[0:0::1]", 502), device_of("VMS.Example", 502)), ("[::1]:502".to_string(), "vms.example:502".to_string()));
    }

    #[tokio::test]
    async fn a_device_is_read_and_written_over_one_connection() {
        let device = stand_in().await;
        device.registers.lock().unwrap().insert(0, 215);
        let devices = Devices::default();
        let at = target(device.port);
        assert_eq!(devices.read(&at, &Register { factor: 0.1, ..holding() }).await, Ok(Now::Number(21.5)));
        let written = Register { value_type: ValueType::Int32, address: 4, ..holding() };
        let (ask, _) = written.ask(&Now::Number(-2.0), None).unwrap();
        assert_eq!(devices.write(&at, written.unit, &ask).await, Ok(()));
        assert_eq!(devices.read(&at, &written).await, Ok(Now::Number(-2.0)));
        assert_eq!(connections(&device), 1);
    }

    #[tokio::test]
    async fn a_number_beyond_what_a_data_point_takes_is_refused() {
        let device = stand_in().await;
        device.registers.lock().unwrap().insert(0, 2);
        let read = Devices::default().read(&target(device.port), &Register { factor: 1e12, ..holding() }).await;
        assert_eq!(read, Err(Fault::Device(TOO_LARGE.into())));
    }

    #[tokio::test]
    async fn a_late_answer_is_never_taken_for_the_next_request() {
        let device = stand_in().await;
        device.registers.lock().unwrap().insert(0, 1);
        let devices = Devices::default();
        *device.mood.lock().unwrap() = Mood::Late;
        assert_eq!(devices.read(&target(device.port), &holding()).await, Err(link(SILENT)));
        *device.mood.lock().unwrap() = Mood::Good;
        device.registers.lock().unwrap().insert(0, 2);
        assert_eq!(devices.read(&target(device.port), &holding()).await, Ok(Now::Number(2.0)));
        assert_eq!(connections(&device), 2);
    }

    #[tokio::test]
    async fn a_device_that_closes_or_sends_garbage_gets_a_new_connection() {
        let device = stand_in().await;
        let devices = Devices::default();
        *device.mood.lock().unwrap() = Mood::Closes;
        assert_eq!(devices.read(&target(device.port), &holding()).await, Ok(Now::Number(0.0)));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(devices.read(&target(device.port), &holding()).await, Ok(Now::Number(0.0)), "the end was seen before the request");
        *device.mood.lock().unwrap() = Mood::Garbage;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(devices.read(&target(device.port), &holding()).await, Err(link(NOT_MODBUS)));
        *device.mood.lock().unwrap() = Mood::Refuses;
        assert!(matches!(devices.read(&target(device.port), &holding()).await, Err(Fault::Device(_))));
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
