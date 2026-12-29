//! Checks an RTSP source before it is added to Milestone as Universal hardware (RFC 2326), from the computer of this
//! service: does it answer, take the login, have the path, what video and audio it sends, and whether frames come out of
//! order. Also what `onvifcheck` shares with it: the steps of a report, the addresses, the login by digest (RFC 2617)
//! and reading an answer with its caps.
//!
//! The address is typed by an administrator (AGENTS.md 5.11): every wait has a time limit, every buffer an upper end,
//! and nothing the device says goes back but the few fields of the report. No redirect is followed.

use std::time::Duration;

use base64::engine::{general_purpose::STANDARD, DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::{timeout_at, Instant};

use crate::h26x::{self, Codec};
use crate::imageserver::Io;

pub const CONNECT_WITHIN: Duration = Duration::from_secs(4);
pub const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// The whole check, whatever it is made of.
pub const WHOLE_WITHIN: Duration = Duration::from_secs(25);
const PLAY_FOR: Duration = Duration::from_secs(3);
const PLAY_AT_MOST: usize = 4 * 1024 * 1024;
const HEAD_AT_MOST: usize = 16 * 1024;
const BODY_AT_MOST: usize = 512 * 1024;
const PATH_AT_MOST: usize = 2000;
const LOGIN_AT_MOST: usize = 256;
/// Characters of a name the device says (make, model, a profile, a codec).
const NAME_AT_MOST: usize = 80;
const VIDEO_CLOCK: f64 = 90_000.0;
/// Upper ends of a description, so that reading it stays little work whatever a device writes.
const SECTIONS_AT_MOST: usize = 16;
const PAYLOADS_AT_MOST: usize = 16;
const ATTRIBUTES_AT_MOST: usize = 128;
const SECURE_UNTRIED: &str = "The settings Milestone needs for a secure stream were not tried, so check them after adding.";

// ---------- the report

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ok,
    Warn,
    Bad,
    Na,
}

#[derive(Serialize, Clone, Debug)]
pub struct Step {
    pub key: &'static str,
    pub state: State,
    pub text: String,
    pub hint: String,
}

/// The steps of one check, in the order of `keys` from the start: what is never set stays "not checked".
pub struct Steps(Vec<Step>);

impl Steps {
    pub fn new(keys: &[&'static str]) -> Steps {
        Steps(keys.iter().map(|key| Step { key, state: State::Na, text: "Not checked.".into(), hint: String::new() }).collect())
    }

    pub fn set(&mut self, key: &str, state: State, text: impl Into<String>) {
        self.hinted(key, state, text, "");
    }

    pub fn hinted(&mut self, key: &str, state: State, text: impl Into<String>, hint: &str) {
        if let Some(step) = self.0.iter_mut().find(|s| s.key == key) {
            (step.state, step.text, step.hint) = (state, text.into(), hint.to_string());
        }
    }

    /// Adds to the hint of a step that was checked; false when it was not.
    fn also(&mut self, key: &str, hint: &str) -> bool {
        let Some(step) = self.0.iter_mut().find(|s| s.key == key && s.state != State::Na) else { return false };
        step.hint = format!("{} {hint}", step.hint).trim().to_string();
        true
    }

    pub fn all(&self) -> &[Step] {
        &self.0
    }

    /// The worst that was found, and the sentence of the first step that is bad.
    pub fn worst(&self) -> (State, Option<&str>) {
        let bad = self.0.iter().find(|s| s.state == State::Bad);
        let state = if bad.is_some() { State::Bad } else if self.0.iter().any(|s| s.state == State::Warn) { State::Warn } else { State::Ok };
        (state, bad.map(|s| s.text.as_str()))
    }
}

/// A name the device says, as data: no control characters, never longer than `NAME_AT_MOST`.
pub fn named(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    crate::models::cut(clean.trim(), NAME_AT_MOST - 1)
}

// ---------- addresses

/// Where an address leads. `host` without brackets; `path` with its query, empty or beginning with "/".
#[derive(Debug, PartialEq, Eq)]
pub struct Parts {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
}

/// A host name, an IPv4 address written out in full, or an IPv6 address (without brackets).
pub fn host_ok(host: &str) -> bool {
    if host.contains(':') {
        return host.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let numbers = host.split('.').next_back().is_some_and(|last| !last.is_empty() && last.bytes().all(|c| c.is_ascii_digit()));
    !host.is_empty() && host.len() <= 253 && host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c)) && (!numbers || host.parse::<std::net::Ipv4Addr>().is_ok())
}

/// "scheme://[user@]host[:port][/path]". None for anything else, so also for a space or a line break, which would end a
/// request line. A login inside the address is dropped here; `has_login` tells whether there is one.
pub fn split_url(text: &str) -> Option<Parts> {
    let text = text.trim();
    let text = text.split('#').next()?;
    if text.len() > PATH_AT_MOST || !text.bytes().all(|c| (0x21..=0x7e).contains(&c)) {
        return None;
    }
    let (scheme, rest) = text.split_once("://")?;
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at_checked(end)?;
    let authority = authority.rsplit('@').next()?;
    let (host, port) = match authority.strip_prefix('[') {
        Some(v6) => {
            let (host, after) = v6.split_once(']')?;
            let port = if after.is_empty() { None } else { Some(after.strip_prefix(':')?) };
            if !host.contains(':') {
                return None;
            }
            (host, port)
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    let port = match port {
        Some(p) if !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()) => Some(p.parse::<u16>().ok().filter(|p| *p > 0)?),
        Some(_) => return None,
        None => None,
    };
    let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
    host_ok(host).then(|| Parts { scheme: scheme.to_ascii_lowercase(), host: host.to_string(), port, path })
}

fn has_login(text: &str) -> bool {
    text.split_once("://").is_some_and(|(_, rest)| rest.split(['/', '?', '#']).next().is_some_and(|a| a.contains('@')))
}

/// "host:port" as an address and a `Host` line write it.
pub fn authority(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Target {
    /// The typed address of a stream, or the sentence that says what is wrong with it.
    pub fn parse(url: &str) -> Result<Target, &'static str> {
        const NOT_ONE: &str = "Type an RTSP address: rtsp://host:port/path, with a port from 1 to 65535.";
        if has_login(url) {
            return Err("Type the user name and password in their fields, not in the address.");
        }
        let parts = split_url(url).ok_or(NOT_ONE)?;
        let secure = match parts.scheme.as_str() {
            "rtsp" => false,
            "rtsps" => true,
            _ => return Err(NOT_ONE),
        };
        Ok(Target { secure, port: parts.port.unwrap_or(if secure { 322 } else { 554 }), host: parts.host, path: parts.path })
    }

    fn url(&self) -> String {
        format!("{}://{}{}", if self.secure { "rtsps" } else { "rtsp" }, authority(&self.host, self.port), self.path)
    }
}

// ---------- the login

#[derive(Clone, Copy)]
pub struct Login<'a> {
    pub user: &'a str,
    pub password: &'a str,
}

/// A line break in a login would end a header line.
pub fn login_ok(login: Login) -> Result<(), &'static str> {
    let fits = |text: &str| text.chars().count() <= LOGIN_AT_MOST && !text.chars().any(char::is_control);
    if fits(login.user) && fits(login.password) { Ok(()) } else { Err("A user name and a password have at most 256 characters, without line breaks.") }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Challenge {
    Basic,
    /// `algorithm` as the server wrote it, to be said back; one that `Hash::named` knows.
    Digest { realm: String, nonce: String, opaque: Option<String>, algorithm: Option<String>, qop: bool, stale: bool },
}

/// The hash of a digest sign-in (RFC 7616), of what is sent from here and of what comes to a hook (`xhttp.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Md5,
    Sha256,
}

impl Hash {
    /// The hash an `algorithm` names and whether it is a "-sess" one; none that is not named is MD5.
    pub fn named(algorithm: &str) -> Option<(Hash, bool)> {
        let upper = algorithm.to_ascii_uppercase();
        let (name, session) = match upper.strip_suffix("-SESS") {
            Some(name) => (name, true),
            None => (upper.as_str(), false),
        };
        match name {
            "MD5" => Some((Hash::Md5, session)),
            "SHA-256" => Some((Hash::Sha256, session)),
            "" if !session => Some((Hash::Md5, false)),
            _ => None,
        }
    }

    pub fn of(self, text: &str) -> Option<String> {
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        match self {
            Hash::Md5 => crate::win::md5(text.as_bytes()).map(|b| hex(&b)),
            Hash::Sha256 => Some(hex(ring::digest::digest(&ring::digest::SHA256, text.as_bytes()).as_ref())),
        }
    }
}

/// The parameters of a challenge: `key=value` or `key="value"`, separated by commas.
pub(crate) fn parameters(text: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| *c == ',' || c.is_whitespace()).is_some() {}
        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && *c != ',') {
            key.push(c);
        }
        if chars.next_if_eq(&'=').is_none() {
            if chars.peek().is_none() {
                return out;
            }
            continue;
        }
        let mut value = String::new();
        if chars.next_if_eq(&'"').is_some() {
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => value.extend(chars.next()),
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ',') {
                value.push(c);
            }
        }
        out.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
}

/// The challenges of one `WWW-Authenticate` line, each as its scheme and its parameters: a line may hold several
/// ("Basic realm=\"x\", Digest realm=\"y\", …"). A comma within quotes parts nothing; a new challenge is a part that
/// begins with a word that is no name of a parameter.
fn challenges_in(line: &str) -> Vec<(&str, String)> {
    let (mut parts, mut from, mut quoted, mut escaped) = (vec![], 0, false, false);
    for (at, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                parts.extend(line.get(from..at));
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.extend(line.get(from..));
    let mut out: Vec<(&str, String)> = vec![];
    for part in parts.into_iter().map(str::trim).filter(|p| !p.is_empty()) {
        let (word, rest) = part.split_at(part.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(part.len()));
        if !rest.trim_start().starts_with('=') {
            out.push((word, rest.trim_start().to_string()));
        } else if let Some((_, parameters)) = out.last_mut() {
            parameters.push(',');
            parameters.push_str(part);
        }
    }
    out
}

/// The challenge to answer out of the `WWW-Authenticate` lines: digest first (SHA-256 before MD5, the first of each),
/// Basic otherwise. A digest of another algorithm cannot be answered and is passed over.
pub fn challenge(lines: &[&str]) -> Option<Challenge> {
    let all: Vec<(&str, String)> = lines.iter().flat_map(|l| challenges_in(l)).collect();
    let mut digest: Option<(Hash, Challenge)> = None;
    for (_, rest) in all.iter().filter(|(scheme, _)| scheme.eq_ignore_ascii_case("digest")) {
        let all = parameters(rest);
        let of = |key: &str| all.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
        let algorithm = of("algorithm");
        let Some((hash, _)) = Hash::named(algorithm.as_deref().unwrap_or("")) else { continue };
        let (Some(realm), Some(nonce)) = (of("realm"), of("nonce")) else { continue };
        if digest.as_ref().is_some_and(|(taken, _)| *taken == Hash::Sha256 || hash == Hash::Md5) {
            continue;
        }
        digest = Some((hash, Challenge::Digest {
            realm,
            nonce,
            opaque: of("opaque"),
            algorithm,
            qop: of("qop").is_some_and(|q| q.split(',').any(|one| one.trim().eq_ignore_ascii_case("auth"))),
            stale: of("stale").is_some_and(|s| s.eq_ignore_ascii_case("true")),
        }));
    }
    digest.map(|(_, c)| c).or_else(|| all.iter().any(|(scheme, _)| scheme.eq_ignore_ascii_case("basic")).then_some(Challenge::Basic))
}

/// The `response` of RFC 7616 (and of RFC 2617). `quality`: the count and the client's nonce, when the device asks for
/// `qop=auth`. `session`: the client's nonce, when the algorithm is a "-sess" one.
#[allow(clippy::too_many_arguments)]
pub fn digest_response(hash: Hash, session: Option<&str>, login: Login, realm: &str, method: &str, uri: &str, nonce: &str, quality: Option<(&str, &str)>) -> Option<String> {
    let mut first = hash.of(&format!("{}:{realm}:{}", login.user, login.password))?;
    if let Some(own) = session {
        first = hash.of(&format!("{first}:{nonce}:{own}"))?;
    }
    let second = hash.of(&format!("{method}:{uri}"))?;
    match quality {
        Some((count, own)) => hash.of(&format!("{first}:{nonce}:{count}:{own}:auth:{second}")),
        None => hash.of(&format!("{first}:{nonce}:{second}")),
    }
}

/// A challenge that is being answered, request after request.
pub struct Auth {
    pub challenge: Challenge,
    count: u32,
}

impl Auth {
    pub fn new(challenge: Challenge) -> Auth {
        Auth { challenge, count: 0 }
    }

    /// The value of the `Authorization` line of one request.
    pub fn answer(&mut self, login: Login, method: &str, uri: &str) -> Option<String> {
        let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        match &self.challenge {
            Challenge::Basic => Some(format!("Basic {}", STANDARD.encode(format!("{}:{}", login.user, login.password)))),
            Challenge::Digest { realm, nonce, opaque, algorithm, qop, .. } => {
                let (hash, session) = Hash::named(algorithm.as_deref().unwrap_or(""))?;
                self.count = self.count.saturating_add(1);
                let (count, own) = (format!("{:08x}", self.count), uuid::Uuid::new_v4().simple().to_string());
                let response = digest_response(hash, session.then_some(own.as_str()), login, realm, method, uri, nonce, qop.then_some((count.as_str(), own.as_str())))?;
                let mut out = format!("Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{response}\"", quoted(login.user), quoted(realm), quoted(nonce), quoted(uri));
                if let Some(algorithm) = algorithm {
                    out += &format!(", algorithm={algorithm}");
                }
                if *qop {
                    out += &format!(", qop=auth, nc={count}, cnonce=\"{own}\"");
                } else if session {
                    out += &format!(", cnonce=\"{own}\"");
                }
                if let Some(opaque) = opaque {
                    out += &format!(", opaque=\"{}\"", quoted(opaque));
                }
                Some(out)
            }
        }
    }
}

// ---------- the connection

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Nothing came in time.
    Silent,
    Closed,
    /// More than a cap allows.
    TooMuch,
    Unreadable,
    /// The name of the host leads nowhere.
    UnknownName,
    /// Something answers, and no encrypted connection comes of it.
    NotSecure,
}

/// What is said of a connection that could not be made, where "nothing answers" would be wrong.
pub fn not_connected(fault: Fault, host: &str, port: u16) -> Option<String> {
    match fault {
        Fault::UnknownName => Some(format!("The name {host} is not known to the OpenXClient computer.")),
        Fault::NotSecure => Some(format!("Something answers at {host} port {port}, but the secure connection failed.")),
        _ => None,
    }
}

/// An answer as RTSP and HTTP write it.
#[derive(Debug)]
pub struct Message {
    pub first: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Message {
    pub fn code(&self) -> Option<u16> {
        self.first.split_whitespace().nth(1)?.parse().ok()
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn header<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.all(name).next()
    }
}

fn find(all: &[u8], what: &[u8]) -> Option<usize> {
    all.windows(what.len()).position(|w| w == what)
}

/// The body of a chunked answer and how many bytes of `all` it took; None while more is to come.
fn chunked(all: &[u8]) -> Result<Option<(Vec<u8>, usize)>, Fault> {
    let (mut body, mut at) = (vec![], 0usize);
    loop {
        let rest = all.get(at..).unwrap_or_default();
        let Some(end) = find(rest, b"\r\n") else { return if rest.len() > 100 { Err(Fault::Unreadable) } else { Ok(None) } };
        let line = std::str::from_utf8(rest.get(..end).unwrap_or_default()).map_err(|_| Fault::Unreadable)?;
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| Fault::Unreadable)?;
        if size > BODY_AT_MOST || body.len() + size > BODY_AT_MOST {
            return Err(Fault::TooMuch);
        }
        at += end + 2;
        if size == 0 {
            return Ok(Some((body, at)));
        }
        let Some(data) = all.get(at..at + size + 2) else { return Ok(None) };
        body.extend_from_slice(data.get(..size).unwrap_or_default());
        at += size + 2;
    }
}

/// One answer at the start of `all` and how many bytes it took; None while more is to come. `to_close`: an answer that
/// names no length ends with the connection (HTTP), which `closed` says it has; else it has no body (RTSP).
pub fn read_message(all: &[u8], to_close: bool, closed: bool) -> Result<Option<(Message, usize)>, Fault> {
    let Some(end) = find(all, b"\r\n\r\n") else { return if all.len() > HEAD_AT_MOST { Err(Fault::TooMuch) } else { Ok(None) } };
    if end > HEAD_AT_MOST {
        return Err(Fault::TooMuch);
    }
    let head = String::from_utf8_lossy(all.get(..end).unwrap_or_default());
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("").to_string();
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string())).collect();
    let mut message = Message { first, headers, body: vec![] };
    let start = end + 4;
    let rest = all.get(start..).unwrap_or_default();
    if message.header("Transfer-Encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked")) {
        return Ok(chunked(rest)?.map(|(body, used)| {
            message.body = body;
            (message, start + used)
        }));
    }
    let length = match message.header("Content-Length") {
        Some(v) => Some(v.parse::<usize>().map_err(|_| Fault::Unreadable)?),
        None => None,
    };
    let take = match length {
        Some(n) if n > BODY_AT_MOST => return Err(Fault::TooMuch),
        Some(n) if rest.len() < n => return Ok(None),
        Some(n) => n,
        // An interim answer of HTTP (100 Continue) has no body: the real one comes after it.
        None if !to_close || message.code() == Some(100) => 0,
        None if rest.len() > BODY_AT_MOST => return Err(Fault::TooMuch),
        None if !closed => return Ok(None),
        None => rest.len(),
    };
    message.body = rest.get(..take).unwrap_or_default().to_vec();
    Ok(Some((message, start + take)))
}

/// One connection to a device, with what came and was not read yet.
pub struct Wire {
    io: Box<dyn Io>,
    buffer: Vec<u8>,
    received: usize,
    /// Where the whole check ends: no wait goes past it.
    until: Instant,
}

impl Wire {
    /// The certificate of a device is not checked: a camera signs its own.
    pub async fn open(host: &str, port: u16, secure: bool, until: Instant) -> Result<Wire, Fault> {
        let url = reqwest::Url::parse(&format!("http://{}", authority(host, port))).map_err(|_| Fault::Unreadable)?;
        let by = until.min(Instant::now() + CONNECT_WITHIN);
        let why = |fault: Fault, cause: String| {
            crate::info!("device check connect failed host={host} port={port} {}", crate::log::kv("why", &cause));
            fault
        };
        if let Err(cause) = timeout_at(by, tokio::net::lookup_host((host, port))).await.map_err(|_| Fault::Silent)? {
            return Err(why(Fault::UnknownName, cause.to_string()));
        }
        let (mut io, _) = timeout_at(by, crate::events::stream_to(&url, true)).await.map_err(|_| Fault::Silent)?.map_err(|_| Fault::Closed)?;
        if secure {
            let stream = timeout_at(by, crate::events::encrypted(io, url.host_str().unwrap_or(host), true)).await.map_err(|_| Fault::Silent)?;
            io = Box::new(stream.map_err(|cause| why(Fault::NotSecure, cause))?);
        }
        Ok(Wire { io, buffer: vec![], received: 0, until })
    }

    fn by(&self) -> Instant {
        self.until.min(Instant::now() + ANSWER_WITHIN)
    }

    pub async fn send(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        let by = self.by();
        timeout_at(by, async {
            self.io.write_all(bytes).await?;
            self.io.flush().await?;
            Ok::<(), std::io::Error>(())
        })
        .await
        .map_err(|_| Fault::Silent)?
        .map_err(|_| Fault::Closed)
    }

    async fn more(&mut self, by: Instant) -> Result<(), Fault> {
        // A device that never stops sending is not waited for past the time.
        if Instant::now() >= by {
            return Err(Fault::Silent);
        }
        let mut chunk = [0u8; 16 * 1024];
        let n = timeout_at(by, self.io.read(&mut chunk)).await.map_err(|_| Fault::Silent)?.map_err(|_| Fault::Closed)?;
        if n == 0 {
            return Err(Fault::Closed);
        }
        self.received = self.received.saturating_add(n);
        self.buffer.extend_from_slice(chunk.get(..n).unwrap_or_default());
        Ok(())
    }

    /// The next interleaved packet that has come whole: its channel and bytes (RFC 2326, 10.12).
    fn packet(&mut self) -> Option<(u8, Vec<u8>)> {
        let [b'$', channel, high, low, ..] = self.buffer[..] else { return None };
        let end = 4 + usize::from(u16::from_be_bytes([high, low]));
        let packet = self.buffer.get(4..end)?.to_vec();
        self.buffer.drain(..end);
        Some((channel, packet))
    }

    /// The next answer, within the time of one answer. Packets of a stream that come before it are dropped.
    pub async fn message(&mut self, to_close: bool) -> Result<Message, Fault> {
        let by = self.by();
        let mut closed = false;
        loop {
            while self.packet().is_some() {}
            if self.buffer.first() != Some(&b'$') {
                if let Some((message, used)) = read_message(&self.buffer, to_close, closed)? {
                    self.buffer.drain(..used);
                    return Ok(message);
                }
            }
            if closed || self.received > PLAY_AT_MOST {
                return Err(if closed { Fault::Closed } else { Fault::TooMuch });
            }
            match self.more(by).await {
                Ok(()) => {}
                Err(Fault::Closed) if to_close => closed = true,
                Err(fault) => return Err(fault),
            }
        }
    }
}

// ---------- the description of the stream (SDP)

#[derive(Debug, Default, PartialEq)]
pub struct VideoMedia {
    payload: u8,
    /// The name Milestone's driver has for it; None for another one.
    pub codec: Option<&'static str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub framerate: Option<f64>,
    control: Option<String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Sdp {
    pub video: Option<VideoMedia>,
    pub audio: Option<String>,
}

fn codec_name(codec: &str) -> &'static str {
    match codec {
        "h264" => "H.264",
        "h265" => "H.265",
        "jpeg" => "JPEG",
        _ => "MPEG-4",
    }
}

fn video_codec(name: &str) -> Option<&'static str> {
    match name.to_ascii_uppercase().as_str() {
        "H264" => Some("h264"),
        "H265" | "HEVC" => Some("h265"),
        "JPEG" => Some("jpeg"),
        "MP4V-ES" => Some("mpeg4"),
        _ => None,
    }
}

fn audio_codec(name: &str) -> String {
    match name.to_ascii_uppercase().as_str() {
        "MPEG4-GENERIC" | "MP4A-LATM" => "AAC".into(),
        "OPUS" => "Opus".into(),
        _ => named(&name.to_ascii_uppercase()),
    }
}

/// A parameter set as `sprop-…` writes it, some without the padding.
fn base64_of(text: &str) -> Option<Vec<u8>> {
    GeneralPurpose::new(&base64::alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent)).decode(text.trim()).ok()
}

/// The media sections of a description: (kind, payload numbers, attribute lines), each list capped.
fn sections(text: &str) -> Vec<(&str, Vec<u8>, Vec<&str>)> {
    let mut sections: Vec<(&str, Vec<u8>, Vec<&str>)> = vec![];
    // False in a section beyond the cap: its lines belong to no other one.
    let mut kept = false;
    for line in text.lines().map(str::trim) {
        if let Some(media) = line.strip_prefix("m=") {
            kept = sections.len() < SECTIONS_AT_MOST;
            if kept {
                let mut words = media.split_whitespace();
                let kind = words.next().unwrap_or("");
                let mut payloads: Vec<u8> = vec![];
                for payload in words.skip(2).filter_map(|w| w.parse::<u8>().ok()) {
                    if payloads.len() < PAYLOADS_AT_MOST && !payloads.contains(&payload) {
                        payloads.push(payload);
                    }
                }
                sections.push((kind, payloads, vec![]));
            }
        } else if let (true, Some(attribute), Some(section)) = (kept, line.strip_prefix("a="), sections.last_mut()) {
            if section.2.len() < ATTRIBUTES_AT_MOST {
                section.2.push(attribute);
            }
        }
    }
    sections
}

pub fn parse_sdp(text: &str) -> Sdp {
    let sections = sections(text);
    let of = |lines: &[&str], key: &str, payload: u8| -> Option<String> {
        lines.iter().filter_map(|l| l.strip_prefix(key)?.split_once(' ')).find(|(p, _)| p.trim().parse::<u8>() == Ok(payload)).map(|(_, rest)| rest.trim().to_string())
    };
    let rtpmap = |lines: &[&str], payload: u8| of(lines, "rtpmap:", payload).map(|m| m.split('/').next().unwrap_or("").to_string());
    let video = sections.iter().find(|s| s.0 == "video").map(|(_, payloads, lines)| {
        // Payload 26 is JPEG without a line that says so (RFC 3551).
        let codec_of = |p: u8| rtpmap(lines, p).map_or((p == 26).then_some("jpeg"), |name| video_codec(&name));
        let payload = payloads.iter().copied().find(|p| codec_of(*p).is_some()).or(payloads.first().copied()).unwrap_or(0);
        let codec = codec_of(payload);
        let fmtp = of(lines, "fmtp:", payload).unwrap_or_default();
        let sets = |key: &str| fmtp.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.split(',').filter_map(base64_of).collect::<Vec<_>>()).unwrap_or_default();
        let size = match codec {
            Some("h264") => sets("sprop-parameter-sets").iter().find_map(|nal| h26x::picture_size(nal, Codec::H264)),
            Some("h265") => sets("sprop-sps").iter().find_map(|nal| h26x::picture_size(nal, Codec::H265)),
            _ => None,
        };
        let attribute = |key: &str| lines.iter().find_map(|l| l.strip_prefix(key)).map(str::trim);
        let framerate = attribute("framerate:").or_else(|| attribute("x-framerate:")).and_then(|v| v.parse::<f64>().ok()).filter(|f| *f > 0.0 && *f <= 1000.0);
        VideoMedia { payload, codec, width: size.map(|s| s.0), height: size.map(|s| s.1), framerate, control: attribute("control:").map(str::to_string) }
    });
    let audio = sections.iter().find(|s| s.0 == "audio").map(|(_, payloads, lines)| {
        let payload = payloads.first().copied().unwrap_or(255);
        match rtpmap(lines, payload) {
            Some(name) => audio_codec(&name),
            None => match payload {
                0 => "PCMU".into(),
                8 => "PCMA".into(),
                14 => "MPA".into(),
                _ => "unknown".into(),
            },
        }
    });
    Sdp { video, audio }
}

/// The address of one track: `control` of the description against the base the device names.
fn control_url(base: &str, control: Option<&str>) -> String {
    let url = match control {
        None | Some("*") | Some("") => base.to_string(),
        Some(c) if c.contains("://") => c.to_string(),
        Some(c) if c.starts_with('/') => {
            let after = base.find("://").map_or(0, |at| at + 3);
            let end = base.get(after..).and_then(|rest| rest.find('/')).map_or(base.len(), |at| after + at);
            format!("{}{c}", base.get(..end).unwrap_or(base))
        }
        Some(c) => format!("{}/{c}", base.trim_end_matches('/')),
    };
    // It goes into a request line of the same connection.
    if url.len() <= PATH_AT_MOST && url.bytes().all(|c| (0x21..=0x7e).contains(&c)) { url } else { base.to_string() }
}

// ---------- the packets of the video (RTP)

/// What three seconds of packets say.
pub struct Frames {
    codec: &'static str,
    payload: u8,
    last: Option<u32>,
    /// The time of the frame last seen, counted from the first, in ticks of the 90 kHz clock.
    at: i64,
    least: i64,
    most: i64,
    pub frames: u32,
    bytes: u64,
    first_key: Option<i64>,
    last_key: Option<i64>,
    keys: u32,
    pub backwards: bool,
    pub size: Option<(u32, u32)>,
}

impl Frames {
    pub fn new(codec: &'static str, payload: u8) -> Frames {
        Frames { codec, payload, last: None, at: 0, least: 0, most: 0, frames: 0, bytes: 0, first_key: None, last_key: None, keys: 0, backwards: false, size: None }
    }

    pub fn take(&mut self, packet: &[u8]) {
        let Some((payload, time, data)) = rtp(packet) else { return };
        if payload != self.payload || data.is_empty() {
            return;
        }
        self.bytes = self.bytes.saturating_add(data.len() as u64);
        if self.last != Some(time) {
            let step = self.last.map_or(0, |last| i64::from(time.wrapping_sub(last) as i32));
            // Frames are sent in the order they are decoded in: a time that goes back is a B-frame.
            self.backwards |= step < 0;
            self.at = self.at.saturating_add(step);
            (self.least, self.most) = (self.least.min(self.at), self.most.max(self.at));
            self.frames = self.frames.saturating_add(1);
            self.last = Some(time);
        }
        let (key, sps) = match self.codec {
            "h264" => looked_at(data, Codec::H264),
            "h265" => looked_at(data, Codec::H265),
            "jpeg" => (true, None),
            _ => (false, None),
        };
        if let Some(sps) = sps {
            let codec = if self.codec == "h265" { Codec::H265 } else { Codec::H264 };
            self.size = self.size.or_else(|| h26x::picture_size(sps, codec));
        }
        if key && self.last_key != Some(self.at) {
            self.first_key = self.first_key.or(Some(self.at));
            self.last_key = Some(self.at);
            self.keys = self.keys.saturating_add(1);
        }
    }

    fn span(&self) -> f64 {
        (self.most - self.least) as f64 / VIDEO_CLOCK
    }

    /// Frames a second, one decimal.
    pub fn fps(&self) -> Option<f64> {
        (self.frames >= 2 && self.span() > 0.0).then(|| (f64::from(self.frames - 1) / self.span() * 10.0).round() / 10.0)
    }

    /// Bits a second.
    pub fn bitrate(&self) -> Option<u64> {
        self.fps().map(|fps| (self.bytes as f64 * 8.0 * fps / f64::from(self.frames)) as u64)
    }

    /// Seconds from one key frame to the next, when two came.
    fn key_every(&self) -> Option<f64> {
        let (first, last) = (self.first_key?, self.last_key?);
        (self.keys >= 2).then(|| (last - first) as f64 / f64::from(self.keys - 1) / VIDEO_CLOCK)
    }

    fn any_key(&self) -> bool {
        self.keys > 0
    }
}

/// Payload type, timestamp and payload of an RTP packet (RFC 3550).
fn rtp(packet: &[u8]) -> Option<(u8, u32, &[u8])> {
    let first = *packet.first()?;
    if first >> 6 != 2 {
        return None;
    }
    let payload = packet.get(1)? & 0x7f;
    let time = u32::from_be_bytes(packet.get(4..8)?.try_into().ok()?);
    let mut start = 12 + 4 * usize::from(first & 0x0f);
    if first & 0x10 != 0 {
        let words = u16::from_be_bytes(packet.get(start + 2..start + 4)?.try_into().ok()?);
        start += 4 + 4 * usize::from(words);
    }
    let mut end = packet.len();
    if first & 0x20 != 0 {
        end = end.checked_sub(usize::from(*packet.last()?))?;
    }
    Some((payload, time, packet.get(start..end)?))
}

/// Whether the payload belongs to a key frame, and the SPS it carries (RFC 6184, RFC 7798).
fn looked_at(data: &[u8], codec: Codec) -> (bool, Option<&[u8]>) {
    let h265 = codec == Codec::H265;
    let kind = |first: u8| if h265 { (first >> 1) & 0x3f } else { first & 0x1f };
    let key = |t: u8| if h265 { (16..=23).contains(&t) } else { t == 5 };
    let is_sps = |t: u8| t == if h265 { 33 } else { 7 };
    let Some(&first) = data.first() else { return (false, None) };
    let header = if h265 { 2 } else { 1 };
    match kind(first) {
        // Several NAL units in one packet, each behind its length.
        t if t == if h265 { 48 } else { 24 } => {
            let (mut at, mut found, mut sps) = (header, false, None);
            while let Some(length) = data.get(at..at + 2) {
                let end = at + 2 + usize::from(u16::from_be_bytes([length[0], length[1]]));
                let Some(nal) = data.get(at + 2..end).filter(|n| !n.is_empty()) else { break };
                found |= nal.first().is_some_and(|b| key(kind(*b)));
                sps = sps.or_else(|| nal.first().filter(|b| is_sps(kind(**b))).map(|_| nal));
                at = end;
            }
            (found, sps)
        }
        // A part of one NAL unit: the first part counts.
        t if t == if h265 { 49 } else { 28 } => (data.get(header).is_some_and(|b| b & 0x80 != 0 && key(b & if h265 { 0x3f } else { 0x1f })), None),
        t => (key(t), is_sps(t).then_some(data)),
    }
}

// ---------- the check

#[derive(Serialize, Default, Debug)]
pub struct Video {
    pub codec: Option<&'static str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    /// Bits a second.
    pub bitrate: Option<u64>,
}

pub struct Report {
    pub steps: Steps,
    pub video: Video,
    pub audio: Option<String>,
    keep_alive: &'static str,
    udp: bool,
    answered_ms: Option<u64>,
    /// The device asked for the password unprotected, and it was not to be sent so.
    pub unprotected: bool,
}

/// "1920 × 1080, 30 fps, H.264", with what is known of it.
pub fn picture_words(video: &Video) -> String {
    let mut words = vec![];
    if let (Some(w), Some(h)) = (video.width, video.height) {
        words.push(format!("{w} × {h}"));
    }
    words.extend(video.fps.map(|f| format!("{} fps", f.round())));
    words.extend(video.codec.map(|c| codec_name(c).to_string()));
    words.join(", ")
}

const UNCHECKED: &str = "The certificate of the device was not checked.";

impl Report {
    /// The answer of the route (the fields named in the guide, 5.11).
    pub fn json(&self, target: &Target) -> Value {
        let (state, bad) = self.steps.worst();
        let text = match bad {
            Some(bad) => bad.to_string(),
            None => format!("Valid RTSP source: {}", picture_words(&self.video)),
        };
        let mut detail = vec![];
        detail.extend(self.audio.as_ref().map(|a| format!("Audio {a}")));
        if self.keep_alive != "Default" {
            detail.push(format!("keeps alive with {}", self.keep_alive));
        }
        detail.extend(self.answered_ms.map(|ms| format!("answered in {ms} ms")));
        if target.secure {
            detail.push("certificate not checked".to_string());
        }
        // Without what follows a question mark: an address may carry a key there, and no answer repeats one (2.7).
        // The page sets the path it was given.
        let shown = target.path.split('?').next().unwrap_or("");
        let path = shown.strip_prefix('/').unwrap_or(shown);
        json!({
            "host": target.host, "port": target.port, "path": shown, "secure": target.secure,
            "summary": { "state": state, "text": text, "detail": detail.join(" · ") },
            "steps": self.steps.all(),
            "video": self.video,
            "audio": self.audio.as_ref().map(|codec| json!({ "codec": codec })),
            // The values of Milestone's Universal driver (6.7).
            "set": {
                "codec": self.video.codec, "connectionURI": path, "rTSPPort": target.port,
                "streamingMode": if self.udp { "RTP (UDP)" } else { "RTP over RTSP (TCP)" },
                "keepAliveType": self.keep_alive, "retrievalMode": "Streaming", "microphone": self.audio.is_some(),
            },
        })
    }
}

/// What a request came to, the login included.
enum Said {
    Answer(Message, u16),
    NeedsLogin,
    Refused,
    Unsupported,
    Unprotected,
}

struct Session<'a> {
    wire: Wire,
    login: Login<'a>,
    auth: Option<Auth>,
    number: u32,
    /// Whether a Basic challenge is answered, which sends the password as good as readable.
    basic: bool,
}

impl Session<'_> {
    async fn send(&mut self, method: &str, uri: &str, more: &str) -> Result<(), Fault> {
        self.number += 1;
        let mut head = format!("{method} {uri} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: OpenXClient\r\n{more}", self.number);
        if let Some(auth) = self.auth.as_mut() {
            let value = auth.answer(self.login, method, uri).ok_or(Fault::Unreadable)?;
            head += &format!("Authorization: {value}\r\n");
        }
        head += "\r\n";
        self.wire.send(head.as_bytes()).await
    }

    /// One request; a challenge is answered once (and once more when the device says only its nonce was old).
    async fn ask(&mut self, method: &str, uri: &str, more: &str) -> Result<Said, Fault> {
        let mut answered = false;
        loop {
            self.send(method, uri, more).await?;
            let message = self.wire.message(false).await?;
            if !message.first.starts_with("RTSP/") {
                return Err(Fault::Unreadable);
            }
            let code = message.code().ok_or(Fault::Unreadable)?;
            if code != 401 {
                return Ok(Said::Answer(message, code));
            }
            let next = challenge(&message.all("WWW-Authenticate").collect::<Vec<_>>());
            let stale = matches!(next, Some(Challenge::Digest { stale: true, .. }));
            if answered || (self.auth.is_some() && !stale) {
                return Ok(Said::Refused);
            }
            let Some(next) = next else { return Ok(Said::Unsupported) };
            if self.login.user.is_empty() {
                return Ok(Said::NeedsLogin);
            }
            if next == Challenge::Basic && !self.basic {
                return Ok(Said::Unprotected);
            }
            self.auth = Some(Auth::new(next));
            answered = true;
        }
    }
}

/// Puts into the step of the login why there is no answer to go on with.
fn login_failed(report: &mut Report, said: &Said) {
    if matches!(said, Said::Unprotected) {
        report.unprotected = true;
        return report.steps.set("login", State::Warn, "Not checked: the device asks for the password unprotected over RTSP.");
    }
    let text = match said {
        Said::NeedsLogin => "The device asks for a login and none was typed.",
        Said::Refused => "The device refuses this user name and password.",
        _ => "The device asks for a kind of login that cannot be checked.",
    };
    // [M] 2026-12-23, an AXIS camera: a path that does not exist is answered like a wrong login (401), also with the right one.
    let hint = if matches!(said, Said::Refused) { "Some devices answer a path that does not exist in the same way." } else { "" };
    report.steps.hinted("login", State::Bad, text, hint);
}

fn no_answer(fault: Fault) -> &'static str {
    match fault {
        Fault::Silent => "The device did not answer in time.",
        Fault::Closed => "The device ended the connection.",
        Fault::TooMuch => "The device sends more than a check reads.",
        Fault::Unreadable => "The answer of the device is not readable.",
        Fault::UnknownName => "The name of the device is not known.",
        Fault::NotSecure => "The secure connection failed.",
    }
}

/// The whole check of one stream, never past `until`. `play`: also receive the video for a few seconds.
pub async fn check(target: &Target, login: Login<'_>, play: bool, until: Instant) -> Report {
    checked(target, login, play, true, until).await
}

/// `check` without receiving video, for a login that must not travel readable: a Basic challenge is not answered.
pub async fn check_protected(target: &Target, login: Login<'_>, until: Instant) -> Report {
    checked(target, login, false, false, until).await
}

async fn checked(target: &Target, login: Login<'_>, play: bool, basic: bool, until: Instant) -> Report {
    let steps = Steps::new(&["reached", "login", "path", "video", "media", "order", "audio"]);
    let mut report = Report { steps, video: Video::default(), audio: None, keep_alive: "Default", udp: false, answered_ms: None, unprotected: false };
    run(&mut report, target, login, play, basic, until).await;
    if target.secure {
        secure_untried(&mut report.steps);
    }
    report
}

/// Said at the step the settings of a secure stream hang on: the video that arrived, else its description.
fn secure_untried(steps: &mut Steps) {
    if !steps.also("media", SECURE_UNTRIED) {
        steps.also("video", SECURE_UNTRIED);
    }
}

async fn run(report: &mut Report, target: &Target, login: Login<'_>, play: bool, basic: bool, until: Instant) {
    let (host, port) = (&target.host, target.port);
    let nothing = format!("Nothing answers RTSP at {host} port {port} from the OpenXClient computer.");
    let hint = if target.secure { "A secure address can also be added without a check." } else { "" };
    let wire = match Wire::open(host, port, target.secure, until).await {
        Ok(wire) => wire,
        Err(fault) => return report.steps.hinted("reached", State::Bad, not_connected(fault, host, port).unwrap_or(nothing), hint),
    };
    let mut session = Session { wire, login, auth: None, number: 0, basic };
    let url = target.url();

    let asked = Instant::now();
    let options = session.ask("OPTIONS", &url, "").await;
    let reached = if target.secure { UNCHECKED } else { "" };
    let options = match options {
        Ok(said) => said,
        Err(Fault::Silent | Fault::Closed) => return report.steps.hinted("reached", State::Bad, nothing, hint),
        Err(_) => return report.steps.set("reached", State::Bad, format!("Something answers at {host} port {port}, but not with RTSP.")),
    };
    report.answered_ms = Some(asked.elapsed().as_millis() as u64);
    report.steps.hinted("reached", State::Ok, format!("The device answers RTSP at {host} port {port}."), reached);
    match options {
        Said::Answer(message, 200) => {
            let listed = message.header("Public").is_some_and(|p| p.split(',').any(|m| m.trim().eq_ignore_ascii_case("GET_PARAMETER")));
            report.keep_alive = if listed { "GET_PARAMETER" } else { "OPTIONS" };
        }
        Said::Answer(..) => {}
        refused => return login_failed(report, &refused),
    }

    let (message, code) = match session.ask("DESCRIBE", &url, "Accept: application/sdp\r\n").await {
        Ok(Said::Answer(message, code)) => (message, code),
        Ok(refused) => return login_failed(report, &refused),
        Err(fault) => return report.steps.set("path", State::Bad, no_answer(fault)),
    };
    // What the login came to is told by the answer: a refusal says so, and any other code says nothing of it.
    match code {
        200 => {
            let taken = if session.auth.is_some() { "The device takes this user name and password." } else { "The device asks for no login." };
            report.steps.set("login", State::Ok, taken);
        }
        403 => {
            let text = if session.auth.is_some() { "The device does not allow this user to see the stream." } else { "The device refuses to show the stream without a login." };
            return report.steps.set("login", State::Bad, text);
        }
        _ => {}
    }
    match code {
        200 => report.steps.set("path", State::Ok, "The path exists."),
        404 => return report.steps.set("path", State::Bad, "The device has no stream at this path."),
        code => return report.steps.set("path", State::Bad, format!("The device answered {code} to this path.")),
    }

    let sdp = parse_sdp(&String::from_utf8_lossy(&message.body));
    report.audio = sdp.audio;
    match &report.audio {
        Some(codec) => {
            let text = format!("Audio: {codec}.");
            report.steps.set("audio", State::Ok, text);
        }
        None => report.steps.set("audio", State::Na, "The stream has no audio."),
    }
    let Some(media) = sdp.video else { return report.steps.set("video", State::Bad, "The stream has no video.") };
    report.video = Video { codec: media.codec, width: media.width, height: media.height, fps: media.framerate, bitrate: None };
    let Some(codec) = media.codec else { return report.steps.set("video", State::Bad, "The video is not H.264, H.265, JPEG or MPEG-4.") };
    video_step(report);
    if !play {
        return;
    }

    let base = message.header("Content-Base").or_else(|| message.header("Content-Location")).map(|b| control_url(&url, Some(b))).unwrap_or_else(|| url.clone());
    let track = control_url(&base, media.control.as_deref());
    let (setup, code) = match session.ask("SETUP", &track, "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n").await {
        Ok(Said::Answer(message, code)) => (message, code),
        Ok(refused) => return login_failed(report, &refused),
        Err(fault) => return report.steps.set("media", State::Bad, no_answer(fault)),
    };
    if code == 461 {
        report.udp = true;
        return report.steps.hinted("media", State::Warn, "The device does not send over TCP.", "Choose RTP (UDP) in Milestone. The stream was not received here.");
    }
    let id = setup.header("Session").and_then(|s| s.split(';').next()).map(str::trim).filter(|s| !s.is_empty() && s.len() <= 200 && s.bytes().all(|c| (0x21..=0x7e).contains(&c)));
    let (200, Some(id)) = (code, id) else { return report.steps.set("media", State::Bad, format!("The device answered {code} and does not set up the video.")) };
    let header = format!("Session: {id}\r\n");
    let channel = setup.header("Transport").and_then(|t| t.split(';').find_map(|p| p.trim().strip_prefix("interleaved="))).and_then(|v| v.split('-').next()?.parse::<u8>().ok()).unwrap_or(0);
    match session.ask("PLAY", &base, &format!("{header}Range: npt=0.000-\r\n")).await {
        Ok(Said::Answer(_, 200)) => {}
        Ok(Said::Answer(_, code)) => return report.steps.set("media", State::Bad, format!("The device answered {code} and does not play the video.")),
        Ok(refused) => return login_failed(report, &refused),
        Err(fault) => return report.steps.set("media", State::Bad, no_answer(fault)),
    }

    let mut frames = Frames::new(codec, media.payload);
    let began = Instant::now();
    let end = until.min(began + PLAY_FOR);
    let start = session.wire.received;
    loop {
        while let Some((of, packet)) = session.wire.packet() {
            if of == channel {
                frames.take(&packet);
            }
        }
        // An answer in between the packets is read past; anything else cannot be followed.
        if session.wire.buffer.first().is_some_and(|b| *b != b'$') {
            match read_message(&session.wire.buffer, false, false) {
                Ok(Some((_, used))) => {
                    session.wire.buffer.drain(..used);
                    continue;
                }
                Ok(None) => {}
                Err(_) => break,
            }
        }
        if session.wire.received - start >= PLAY_AT_MOST || session.wire.more(end).await.is_err() {
            break;
        }
    }
    // Less than the whole time: the cap on bytes, the device or the end of the check stopped the reading.
    let whole = began.elapsed() >= PLAY_FOR;
    // Said and not waited for: the connection ends with the check.
    let _ = session.send("TEARDOWN", &base, &header).await;

    if let Some((width, height)) = frames.size.filter(|_| report.video.width.is_none()) {
        (report.video.width, report.video.height) = (Some(width), Some(height));
        video_step(report);
    }
    report.video.fps = frames.fps().or(report.video.fps);
    report.video.bitrate = frames.bitrate();
    if frames.frames == 0 {
        return report.steps.set("media", State::Bad, "No video arrives.");
    }
    let mut words = vec![];
    words.extend(frames.fps().map(|f| format!("{f} fps")));
    words.extend(frames.bitrate().map(|b| format!("{:.1} Mbit/s", b as f64 / 1_000_000.0)));
    // Every picture of JPEG is whole by itself: there is nothing to tell of its key frames.
    words.extend(frames.key_every().filter(|_| codec != "jpeg").map(|s| format!("a key frame every {s:.1} s")));
    let words = if words.is_empty() { String::new() } else { format!(": {}", words.join(", ")) };
    // Only of these is a key frame told here.
    if frames.any_key() || codec == "mpeg4" {
        report.steps.set("media", State::Ok, format!("Video arrives over TCP{words}."));
    } else if whole {
        report.steps.hinted("media", State::Warn, "No key frame arrived in 3 seconds.", "A long key frame interval slows the start of live video.");
    } else {
        report.steps.hinted("media", State::Ok, format!("Video arrives over TCP{words}."), "Key frames were not judged: the video was read for less than 3 seconds.");
    }
    if frames.backwards {
        report.steps.hinted("order", State::Warn, "Frames arrive out of order, a sign of B-frames.", "Milestone does not show streams with B-frames. Switch them off in the camera.");
    } else {
        report.steps.set("order", State::Ok, "No B-frames seen.");
    }
}

fn video_step(report: &mut Report) {
    let Some(codec) = report.video.codec else { return };
    let size = match (report.video.width, report.video.height) {
        (Some(w), Some(h)) => format!(", {w} × {h}"),
        _ => String::new(),
    };
    report.steps.set("video", State::Ok, format!("{} video{size}.", codec_name(codec)));
}

/// A device on a port of this computer, for the tests of the checks.
#[cfg(test)]
pub mod fake {
    use std::io::{Read, Write};

    /// `answer(request)` gives what to send and whether the connection ends then. Requests with a body are read whole.
    pub fn device(answer: impl Fn(&str) -> (Vec<u8>, bool) + Send + Sync + 'static) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let answer = std::sync::Arc::new(answer);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let answer = answer.clone();
                std::thread::spawn(move || {
                    let (mut seen, mut chunk) = (Vec::new(), [0u8; 4096]);
                    loop {
                        let text = String::from_utf8_lossy(&seen).to_string();
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                            if body.len() >= length {
                                let (said, close) = answer(&text);
                                seen.clear();
                                if stream.write_all(&said).is_err() || close {
                                    return;
                                }
                                continue;
                            }
                        }
                        match stream.read(&mut chunk) {
                            Ok(n) if n > 0 => seen.extend_from_slice(&chunk[..n]),
                            _ => return,
                        }
                    }
                });
            }
        });
        port
    }

    /// Whether the request carries the digest answer of RFC 2617 for this login, worked out here by itself.
    pub fn digest_ok(request: &str, user: &str, password: &str, realm: &str, nonce: &str) -> bool {
        let md5 = |text: String| crate::win::md5(text.as_bytes()).map(|b| b.iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap_or_default();
        let mut words = request.split(' ');
        let (method, uri) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        let Some(line) = request.lines().find_map(|l| l.strip_prefix("Authorization: Digest ")) else { return false };
        let all = super::parameters(line);
        let of = |key: &str| all.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
        let first = md5(format!("{user}:{realm}:{password}"));
        let second = md5(format!("{method}:{uri}"));
        let expected = match of("qop") {
            "auth" if !of("nc").is_empty() && !of("cnonce").is_empty() => md5(format!("{first}:{nonce}:{}:{}:auth:{second}", of("nc"), of("cnonce"))),
            "" => md5(format!("{first}:{nonce}:{second}")),
            _ => return false,
        };
        of("username") == user && of("realm") == realm && of("nonce") == nonce && of("uri") == uri && of("response") == expected
    }

    pub fn rtsp(code: u16, headers: &str, body: &str) -> Vec<u8> {
        format!("RTSP/1.0 {code} X\r\nCSeq: 1\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// One interleaved RTP packet of channel 0.
    pub fn packet(payload: u8, time: u32, data: &[u8]) -> Vec<u8> {
        let rtp = [&[0x80, payload | 0x80, 0, 1][..], &time.to_be_bytes(), &[0, 0, 0, 9], data].concat();
        [&[b'$', 0][..], &(rtp.len() as u16).to_be_bytes(), &rtp].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{device, packet, rtsp};
    use super::*;
    use crate::h26x::samples::{h264_pps, h264_sps, h265_sps};

    fn until() -> Instant {
        Instant::now() + WHOLE_WITHIN
    }

    fn state(report: &Report, key: &str) -> State {
        report.steps.all().iter().find(|s| s.key == key).unwrap().state
    }

    fn sdp(width: u32, height: u32) -> String {
        let sets = format!("{},{}", STANDARD.encode(h264_sps(width, height)), STANDARD.encode(h264_pps()));
        format!("v=0\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1; sprop-parameter-sets={sets}\r\na=control:trackID=1\r\nm=audio 0 RTP/AVP 97\r\na=rtpmap:97 MPEG4-GENERIC/16000\r\n")
    }

    #[test]
    fn an_address_is_taken_apart_and_what_is_none_is_refused() {
        let t = Target::parse(" rtsp://192.0.2.7/live/1?sub=0 ").unwrap();
        assert_eq!((t.secure, t.host.as_str(), t.port, t.path.as_str()), (false, "192.0.2.7", 554, "/live/1?sub=0"));
        assert_eq!(Target::parse("RTSPS://vms.example:8554").unwrap(), Target { secure: true, host: "vms.example".into(), port: 8554, path: String::new() });
        assert_eq!(Target::parse("rtsp://[2001:db8::7]:554/a").unwrap().host, "2001:db8::7");
        for no in ["http://192.0.2.7/", "rtsp://", "rtsp://:554/", "rtsp://192.0.2.7:0/", "rtsp://192.0.2.7:65536/", "rtsp://999.1.1.1/", "rtsp://192.0.2.7/a b", "rtsp://192.0.2.7/a\r\nX: y", "192.0.2.7"] {
            assert!(Target::parse(no).is_err(), "{no}");
        }
        assert!(Target::parse("rtsp://root:pw@192.0.2.7/").unwrap_err().contains("in their fields"));
        assert!(login_ok(Login { user: "a\r\nb", password: "" }).is_err());
    }

    #[test]
    fn a_digest_answer_is_that_of_the_example_of_rfc_2617() {
        let login = Login { user: "Mufasa", password: "Circle Of Life" };
        let response = digest_response(Hash::Md5, None, login, "testrealm@host.com", "GET", "/dir/index.html", "dcd98b7102dd2f0e8b11d0f600bfb0c093", Some(("00000001", "0a4f113b")));
        assert_eq!(response.as_deref(), Some("6629fae49393a05397450978507c4ef1"));
        let said = challenge(&["Basic realm=\"x\"", "Digest realm=\"a, b\", qop=\"auth,auth-int\", nonce=\"n\\\"1\", stale=TRUE"]);
        assert_eq!(said, Some(Challenge::Digest { realm: "a, b".into(), nonce: "n\"1".into(), opaque: None, algorithm: None, qop: true, stale: true }));
        assert_eq!(challenge(&["Digest realm=\"r\", nonce=\"n\", algorithm=SHA-512-256", "Basic realm=\"r\""]), Some(Challenge::Basic));
        assert_eq!(challenge(&["Bearer"]), None);
    }

    /// The example of RFC 7616, 3.9.1, as a server writes it.
    #[test]
    fn a_digest_challenge_is_found_in_its_line_and_sha_256_is_taken_before_md5() {
        const NONCE: &str = "7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v";
        const OWN: &str = "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ";
        let one = |algorithm: &str| format!("Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm={algorithm}, nonce=\"{NONCE}\", opaque=\"o\"");
        let taken = |lines: &[&str]| match challenge(lines) {
            Some(Challenge::Digest { algorithm, realm, .. }) => {
                assert_eq!(realm, "http-auth@example.org");
                algorithm
            }
            other => panic!("{other:?}"),
        };
        let (md5, sha) = (one("MD5"), one("SHA-256"));
        assert_eq!(taken(&[&md5, &sha]).as_deref(), Some("SHA-256"));
        assert_eq!(taken(&[&sha, &md5]).as_deref(), Some("SHA-256"));
        assert_eq!(taken(&[&format!("Negotiate, Basic realm=\"a, Digest realm=b\", {md5}, {sha}, Bearer")]).as_deref(), Some("SHA-256"));
        assert_eq!(taken(&[&format!("Basic realm=\"x\", {}", one("sha-256-SESS"))]).as_deref(), Some("sha-256-SESS"));
        assert_eq!(taken(&[&one("SHA-512-256"), &md5]).as_deref(), Some("MD5"));
        assert_eq!(challenge(&["Newauth realm=\"apps\", type=1, Basic realm=\"simple\""]), Some(Challenge::Basic));

        let login = Login { user: "Mufasa", password: "Circle of Life" };
        let answer = |hash, session| digest_response(hash, session, login, "http-auth@example.org", "GET", "/dir/index.html", NONCE, Some(("00000001", OWN))).unwrap();
        assert_eq!(answer(Hash::Md5, None), "8ca523f5e9506fed4657c9700eebdbec");
        assert_eq!(answer(Hash::Sha256, None), "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1");
        // The RFC has no example of "-sess": these were worked out apart from this code, with md5sum and sha256sum.
        assert_eq!(answer(Hash::Md5, Some(OWN)), "e783283f46242139c486a698fec7211d");
        assert_eq!(answer(Hash::Sha256, Some(OWN)), "2fd51b3a77ad75bad6afad6003e818d767133c46d9e2749e7f5232ae1ea3efd7");

        let mut auth = Auth::new(challenge(&[&one("SHA-256-sess")]).unwrap());
        let line = auth.answer(login, "GET", "/dir/index.html").unwrap();
        let all = parameters(line.strip_prefix("Digest ").unwrap());
        let of = |key: &str| all.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
        assert_eq!((of("algorithm"), of("qop"), of("opaque")), ("SHA-256-sess", "auth", "o"));
        let expected = digest_response(Hash::Sha256, Some(of("cnonce")), login, of("realm"), "GET", of("uri"), of("nonce"), Some((of("nc"), of("cnonce"))));
        assert_eq!(Some(of("response")), expected.as_deref());
    }

    #[test]
    fn a_description_says_codec_picture_size_and_audio() {
        let read = parse_sdp(&sdp(1920, 1080));
        let video = read.video.unwrap();
        // 1080 is not a multiple of 16: the SPS crops 1088.
        assert_eq!((video.codec, video.width, video.height, video.control.as_deref()), (Some("h264"), Some(1920), Some(1080), Some("trackID=1")));
        assert_eq!(read.audio.as_deref(), Some("AAC"));
        let h265 = format!("m=video 0 RTP/AVP 98\na=rtpmap:98 H265/90000\na=fmtp:98 sprop-sps={}\na=framerate:12.5\n", STANDARD.encode(h265_sps(3840, 2160)));
        let video = parse_sdp(&h265).video.unwrap();
        assert_eq!((video.codec, video.width, video.height, video.framerate), (Some("h265"), Some(3840), Some(2160), Some(12.5)));
        let jpeg = parse_sdp("m=video 0 RTP/AVP 26\nm=audio 0 RTP/AVP 0\n");
        assert_eq!((jpeg.video.unwrap().codec, jpeg.audio.as_deref()), (Some("jpeg"), Some("PCMU")));
        let sound = parse_sdp("v=0\nm=audio 0 RTP/AVP 8\n");
        assert_eq!((sound.video, sound.audio.as_deref()), (None, Some("PCMA")));
    }

    #[test]
    fn the_address_of_a_track_is_made_of_the_base_and_the_control() {
        let base = "rtsp://192.0.2.7:554/live/";
        assert_eq!(control_url(base, Some("trackID=1")), "rtsp://192.0.2.7:554/live/trackID=1");
        assert_eq!(control_url(base, Some("/other")), "rtsp://192.0.2.7:554/other");
        assert_eq!(control_url(base, Some("*")), base);
        assert_eq!(control_url(base, Some("a b")), base);
    }

    #[test]
    fn frames_their_rate_key_frames_and_times_that_go_back_are_counted() {
        let mut frames = Frames::new("h264", 96);
        let take = |f: &mut Frames, time: u32, data: &[u8]| f.take(&packet(96, time, data)[4..]);
        // A key frame in two parts, then nine more frames at 10 a second, then the next key frame.
        take(&mut frames, 0, &[0x7c, 0x85, 1, 2]);
        take(&mut frames, 0, &[0x7c, 0x45, 3]);
        for n in 1..10u32 {
            take(&mut frames, n * 9000, &[0x41, 0x9a]);
        }
        take(&mut frames, 90_000, &[0x65, 0x88]);
        assert_eq!((frames.frames, frames.fps(), frames.key_every(), frames.backwards), (11, Some(10.0), Some(1.0), false));
        assert!(frames.bitrate().is_some());
        take(&mut frames, 81_000, &[0x41]);
        assert!(frames.backwards);
        // Across the end of the 32 bits of the clock it goes on, not back.
        let mut frames = Frames::new("h264", 96);
        take(&mut frames, u32::MAX - 100, &[0x41]);
        take(&mut frames, 8899, &[0x41]);
        assert_eq!((frames.backwards, frames.fps()), (false, Some(10.0)));
        // An SPS inside the stream, alone or with others in one packet, says the size.
        let sps = h264_sps(640, 480);
        let together = [&[0x78][..], &(sps.len() as u16).to_be_bytes(), &sps].concat();
        let mut frames = Frames::new("h264", 96);
        take(&mut frames, 0, &together);
        assert_eq!(frames.size, Some((640, 480)));
    }

    #[tokio::test]
    async fn a_whole_check_of_a_stream_behind_a_digest_login_ends_ok() {
        let port = device(|request| {
            let digest = super::fake::digest_ok(request, "root", "pw", "cam", "abc");
            let method = request.split(' ').next().unwrap_or("");
            match method {
                "OPTIONS" => (rtsp(200, "Public: OPTIONS, DESCRIBE, SETUP, PLAY, GET_PARAMETER\r\n", ""), false),
                _ if !digest => (rtsp(401, "WWW-Authenticate: Digest realm=\"cam\", nonce=\"abc\"\r\n", ""), false),
                "DESCRIBE" => (rtsp(200, "Content-Type: application/sdp\r\n", &sdp(1280, 720)), false),
                "SETUP" => (rtsp(200, "Session: 12345;timeout=60\r\nTransport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n", ""), false),
                _ => {
                    let mut said = rtsp(200, "", "");
                    for n in 0..5u32 {
                        said.extend(packet(96, n * 3600, &[0x65, 0x88, 1, 2, 3]));
                    }
                    (said, true)
                }
            }
        });
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let report = check(&target, Login { user: "root", password: "pw" }, true, until()).await;
        for key in ["reached", "login", "path", "video", "media", "order", "audio"] {
            assert_eq!(state(&report, key), State::Ok, "{key}: {:?}", report.steps.all());
        }
        assert_eq!((report.video.width, report.video.height, report.video.fps), (Some(1280), Some(720), Some(25.0)));
        let said = report.json(&target);
        assert_eq!(said["summary"]["text"], "Valid RTSP source: 1280 × 720, 25 fps, H.264");
        assert_eq!(said["set"], json!({ "codec": "h264", "connectionURI": "live", "rTSPPort": port, "streamingMode": "RTP over RTSP (TCP)", "keepAliveType": "GET_PARAMETER", "retrievalMode": "Streaming", "microphone": true }));
        assert!(!said.to_string().contains("\"pw\""));
    }

    #[tokio::test]
    async fn a_refused_login_a_missing_path_and_no_tcp_are_each_said() {
        let port = device(|request| {
            let target = request.split(' ').nth(1).unwrap_or("").to_string();
            let said = if request.starts_with("OPTIONS") {
                rtsp(200, "Public: OPTIONS, DESCRIBE\r\n", "")
            } else if target.ends_with("/locked") {
                rtsp(401, "WWW-Authenticate: Basic realm=\"cam\"\r\n", "")
            } else if target.ends_with("/gone") {
                rtsp(404, "", "")
            } else if request.starts_with("DESCRIBE") {
                rtsp(200, "", &sdp(640, 480))
            } else {
                rtsp(461, "", "")
            };
            (said, false)
        });
        let of = |path: &str| Target::parse(&format!("rtsp://127.0.0.1:{port}/{path}")).unwrap();
        let login = Login { user: "root", password: "wrong" };
        let report = check(&of("locked"), login, true, until()).await;
        assert_eq!((state(&report, "login"), state(&report, "path")), (State::Bad, State::Na));
        let report = check(&of("locked"), Login { user: "", password: "" }, true, until()).await;
        assert!(report.steps.worst().1.unwrap().contains("none was typed"));
        let report = check(&of("gone"), login, true, until()).await;
        assert_eq!((state(&report, "path"), report.steps.worst().1), (State::Bad, Some("The device has no stream at this path.")));
        let report = check(&of("udp"), login, true, until()).await;
        assert_eq!((state(&report, "media"), report.json(&of("udp"))["set"]["streamingMode"].clone()), (State::Warn, json!("RTP (UDP)")));
        assert_eq!(report.keep_alive, "OPTIONS");
    }

    #[tokio::test]
    async fn where_nothing_listens_the_first_step_says_so_and_the_rest_is_not_checked() {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let report = check(&target, Login { user: "", password: "" }, true, until()).await;
        assert_eq!(report.json(&target)["summary"]["text"], format!("Nothing answers RTSP at 127.0.0.1 port {port} from the OpenXClient computer."));
        assert!(report.steps.all().iter().skip(1).all(|s| s.state == State::Na));
    }

    #[tokio::test]
    async fn a_header_without_an_end_is_given_up_at_its_cap() {
        let port = device(|_| (format!("RTSP/1.0 200 OK\r\n{}", "X-More: 0123456789\r\n".repeat(2000)).into_bytes(), false));
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let started = Instant::now();
        let report = check(&target, Login { user: "", password: "" }, true, until()).await;
        assert_eq!(state(&report, "reached"), State::Bad);
        assert!(report.steps.worst().1.unwrap().contains("but not with RTSP"));
        assert!(started.elapsed() < ANSWER_WITHIN, "the cap ends it, not the time");
    }

    #[tokio::test]
    async fn a_wrong_password_does_not_pass_the_digest_of_a_stream() {
        let port = device(|request| {
            let said = if request.starts_with("OPTIONS") {
                rtsp(200, "", "")
            } else if super::fake::digest_ok(request, "root", "pw", "cam", "abc") {
                rtsp(200, "", &sdp(640, 480))
            } else {
                rtsp(401, "WWW-Authenticate: Digest realm=\"cam\", nonce=\"abc\", qop=\"auth\"\r\n", "")
            };
            (said, false)
        });
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        for (password, expected) in [("pw", State::Ok), ("wrong", State::Bad)] {
            let report = check(&target, Login { user: "root", password }, false, until()).await;
            assert_eq!(state(&report, "login"), expected, "{password}: {:?}", report.steps.all());
        }
    }

    #[test]
    fn a_description_is_read_up_to_its_caps() {
        let numbers: String = (0..20_000).map(|n| format!(" {}", n % 256)).collect();
        let attributes = "a=x\n".repeat(20_000);
        let text = format!("m=video 0 RTP/AVP{numbers}\n{attributes}{}", "m=audio 0 RTP/AVP 0\na=y\n".repeat(1000));
        let read = sections(&text);
        assert_eq!(read.len(), SECTIONS_AT_MOST);
        assert_eq!((read[0].1.len(), read[0].2.len()), (PAYLOADS_AT_MOST, ATTRIBUTES_AT_MOST));
        // A number that is written again is kept once, and a section beyond the cap gives its lines to no other.
        assert_eq!(sections("m=video 0 RTP/AVP 96 96 96\n")[0].1, [96]);
        assert_eq!(read[SECTIONS_AT_MOST - 1].2, ["y"]);
        assert!(parse_sdp(&text).video.is_some());
    }

    #[tokio::test]
    async fn a_refusal_without_a_challenge_is_not_taken_for_no_login() {
        let port = device(|request| (if request.starts_with("OPTIONS") { rtsp(200, "", "") } else { rtsp(403, "", "") }, false));
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        for user in ["", "root"] {
            let report = check(&target, Login { user, password: "" }, true, until()).await;
            assert_eq!((state(&report, "login"), state(&report, "path")), (State::Bad, State::Na), "{:?}", report.steps.all());
            assert_eq!(report.steps.worst().1, Some("The device refuses to show the stream without a login."));
        }
        // Another code says nothing of the login.
        let port = device(|request| (if request.starts_with("OPTIONS") { rtsp(200, "", "") } else { rtsp(500, "", "") }, false));
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let report = check(&target, Login { user: "", password: "" }, true, until()).await;
        assert_eq!((state(&report, "login"), state(&report, "path")), (State::Na, State::Bad));
    }

    /// A device that describes one video track of `payload` and, once it plays, sends `after` and ends or stays.
    fn playing(payload: u8, rtpmap: &'static str, after: Vec<u8>, ends: bool) -> u16 {
        device(move |request| match request.split(' ').next().unwrap_or("") {
            "DESCRIBE" => (rtsp(200, "", &format!("m=video 0 RTP/AVP {payload}\r\n{rtpmap}")), false),
            "SETUP" => (rtsp(200, "Session: 1\r\nTransport: RTP/AVP/TCP;interleaved=0-1\r\n", ""), false),
            "PLAY" => ([rtsp(200, "", ""), after.clone()].concat(), ends),
            _ => (rtsp(200, "", ""), false),
        })
    }

    async fn media_of(port: u16) -> Step {
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let report = check(&target, Login { user: "", password: "" }, true, until()).await;
        report.steps.all().iter().find(|s| s.key == "media").unwrap().clone()
    }

    #[tokio::test]
    async fn nothing_is_said_of_the_key_frames_of_jpeg() {
        let after = (0..5u32).flat_map(|n| packet(26, n * 9000, &[1, 2, 3])).collect();
        let media = media_of(playing(26, "", after, true)).await;
        assert!(media.state == State::Ok && media.text.contains("10 fps") && !media.text.contains("key frame"), "{media:?}");
    }

    #[tokio::test]
    async fn key_frames_are_not_judged_when_the_reading_ended_before_its_time() {
        // More than the cap on bytes, none of it a key frame, and the connection stays.
        let after = (0..100u32).flat_map(|n| packet(96, n * 3600, &[0x41; 60_000])).collect();
        let media = media_of(playing(96, "a=rtpmap:96 H264/90000\r\n", after, false)).await;
        assert!(media.state == State::Ok && !media.text.contains("key frame"), "{media:?}");
        assert!(media.hint.contains("not judged"), "{media:?}");
    }

    #[tokio::test]
    async fn a_secure_connection_that_fails_is_not_said_as_silence() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                use std::io::Write;
                let _ = stream.write_all(b"this is not TLS\r\n\r\n");
            }
        });
        let target = Target::parse(&format!("rtsps://127.0.0.1:{port}/live")).unwrap();
        let report = check(&target, Login { user: "", password: "" }, true, until()).await;
        assert_eq!(report.steps.worst().1, Some(format!("Something answers at 127.0.0.1 port {port}, but the secure connection failed.").as_str()));
    }

    #[tokio::test]
    async fn a_protected_check_never_sends_the_password_for_a_basic_challenge() {
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = sent.clone();
        let port = device(move |request| {
            seen.fetch_or(request.contains("Authorization: Basic"), std::sync::atomic::Ordering::SeqCst);
            let said = if request.starts_with("OPTIONS") { rtsp(200, "", "") } else { rtsp(401, "WWW-Authenticate: Basic realm=\"cam\"\r\n", "") };
            (said, false)
        });
        let target = Target::parse(&format!("rtsp://127.0.0.1:{port}/live")).unwrap();
        let report = check_protected(&target, Login { user: "root", password: "pw" }, until()).await;
        assert!(report.unprotected && state(&report, "login") == State::Warn, "{:?}", report.steps.all());
        assert!(!sent.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_secure_stream_says_that_its_settings_were_not_tried() {
        let mut steps = Steps::new(&["video", "media"]);
        steps.set("video", State::Ok, "H.264 video.");
        secure_untried(&mut steps);
        assert_eq!((steps.all()[0].hint.as_str(), steps.all()[1].hint.as_str()), (SECURE_UNTRIED, ""));
        steps.hinted("media", State::Warn, "The device does not send over TCP.", "Choose RTP (UDP).");
        secure_untried(&mut steps);
        assert_eq!(steps.all()[1].hint, format!("Choose RTP (UDP). {SECURE_UNTRIED}"));
    }

    #[test]
    fn an_interim_answer_has_no_body() {
        let text = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
        let (message, used) = read_message(text.as_bytes(), true, false).unwrap().unwrap();
        assert_eq!((message.code(), message.body.len(), used), (Some(100), 0, 25));
    }

    #[test]
    fn an_answer_is_read_by_its_length_its_chunks_or_the_end_of_the_connection() {
        let read = |text: &str, to_close, closed| read_message(text.as_bytes(), to_close, closed).map(|m| m.map(|(m, _)| String::from_utf8(m.body).unwrap()));
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nabc", true, false), Ok(Some("ab".into())));
        assert_eq!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n", true, false), Ok(Some("abc".into())));
        assert_eq!(read("HTTP/1.1 200 OK\r\n\r\nab", true, false), Ok(None));
        assert_eq!(read("HTTP/1.1 200 OK\r\n\r\nab", true, true), Ok(Some("ab".into())));
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n", true, false), Err(Fault::TooMuch));
        assert_eq!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffff\r\n", true, false), Err(Fault::TooMuch));
    }
}
