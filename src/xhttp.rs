//! The two HTTP nodes of XRules (xrules.rs): the request a rule sends ("Send HTTP request") and the
//! request a rule waits for ("HTTP request arrives"). Here their parameters with their check, the
//! places in braces, the sending, and the check of who is calling. Secrets (password, token, key)
//! are kept sealed for the account of the service and never go back to a page.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::http::header::{HeaderMap, HeaderName, HeaderValue};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};

use crate::rtspcheck::{self, Hash};

const URL_AT_MOST: usize = 2000;
pub const HEADERS_AT_MOST: usize = 10;
const HEADER_NAME_AT_MOST: usize = 64;
const HEADER_VALUE_AT_MOST: usize = 500;
pub const BODY_AT_MOST: usize = 8 * 1024;
pub(crate) const USER_AT_MOST: usize = 100;
pub(crate) const SECRET_AT_MOST: usize = 500;
/// A value put into a place in braces is cut to this.
const VALUE_AT_MOST: usize = 500;
/// Values a "HTTP request arrives" node picks from what arrives, and the sizes of one.
pub const PICKS_AT_MOST: usize = 8;
pub(crate) const PICK_NAME_AT_MOST: usize = 24;
pub const PICKED_AT_MOST: usize = 200;
const PATH_AT_MOST: usize = 200;
const FIELD_AT_MOST: usize = 100;
const STEPS_AT_MOST: usize = 16;
/// The places every rule has: no picked value may be called one of them, nor "point".
pub const BUILT_IN: [&str; 7] = ["rule", "time", "event", "eventId", "source", "sourceId", "sourceType"];
/// The whole of one sending, the answer of a digest challenge included.
const SEND_WITHIN: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 10 });
/// Of an answer this much is read and thrown away.
const ANSWER_AT_MOST: usize = 64 * 1024;
/// And for this long: the status is there, an answer that never ends does not take it away.
const REST_WITHIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 1000 });
/// The realm of the sign-in of an incoming request.
const REALM: &str = "OpenXClient";
const NONCES_AT_MOST: usize = 1000;
const NONCE_FOR: Duration = Duration::from_secs(300);

/// Headers the connection itself writes, or that would go with the body chosen on the node.
const HEADERS_REFUSED: [&str; 5] = ["host", "content-length", "transfer-encoding", "connection", "content-type"];

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Method {
    #[default]
    #[serde(rename = "GET")]
    Get,
    #[serde(rename = "POST")]
    Post,
}

/// What the body of a POST is.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    #[default]
    Json,
    Text,
    Form,
    Xml,
}

impl Content {
    fn mime(self) -> &'static str {
        match self {
            Content::Json => "application/json; charset=utf-8",
            Content::Text => "text/plain; charset=utf-8",
            Content::Form => "application/x-www-form-urlencoded",
            Content::Xml => "application/xml; charset=utf-8",
        }
    }
}

/// How somebody signs in. `Query` (a key in the address) is for incoming requests only.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    #[default]
    None,
    Basic,
    Digest,
    Bearer,
    Apikey,
    Query,
}

impl Scheme {
    fn with_user(self) -> bool {
        matches!(self, Scheme::Basic | Scheme::Digest)
    }

    fn named(self) -> bool {
        matches!(self, Scheme::Apikey | Scheme::Query)
    }

    /// What the secret of this way to sign in is called.
    fn secret_word(self) -> &'static str {
        match self {
            Scheme::Basic | Scheme::Digest => "a password",
            Scheme::Bearer => "a token",
            _ => "a key",
        }
    }
}

/// A password, token or key. A page sends a new one in `value`, or none to keep the one there
/// is; it is told `set` and nothing else. What is stored is `sealed` (`win::protect`). There is
/// no way to take one away but to choose no sign-in: so nothing a page forgot to send, and no
/// step undone on its canvas, loses it.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Secret {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sealed: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub set: bool,
}

/// Never the secret itself, sealed or not.
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret {{ set: {} }}", self.there())
    }
}

impl Secret {
    pub fn there(&self) -> bool {
        !self.value.is_empty() || !self.sealed.is_empty()
    }

    /// Before a rule is saved: what the page sent as `sealed` is never taken; without a new value
    /// the one of `old` stays.
    pub fn keep(&mut self, old: Option<&Secret>) {
        self.sealed.clear();
        if self.value.is_empty() {
            self.sealed = old.map(|o| o.sealed.clone()).unwrap_or_default();
        }
        self.set = !self.sealed.is_empty();
    }

    /// Seals a new value for the account the service runs as.
    pub fn seal(&mut self) -> Result<(), String> {
        if self.value.is_empty() {
            return Ok(());
        }
        self.sealed = crate::store::seal(&self.value).ok_or("Windows could not encrypt the secret for the account the service runs as.")?;
        self.value.clear();
        self.set = true;
        Ok(())
    }

    /// What was sealed; none when this account cannot read it.
    pub fn open(&self) -> Option<String> {
        crate::store::unseal(&self.sealed)
    }

    /// As a page is told of it.
    pub fn hide(&mut self) {
        self.set = self.there();
        self.value.clear();
        self.sealed.clear();
    }
}

/// The server of a "Send HTTP request" node as `KeptFor` compares it: how it signs in, and where.
type Asked = (Scheme, Option<(String, String, u16)>);

/// What a stored password, token or key was typed for, of a connector or a node.
pub struct KeptFor<'a, S> {
    /// Where it is sent, and how it signs in there.
    pub server: S,
    pub user: &'a str,
    pub encrypted: bool,
    pub any_certificate: bool,
}

impl<S: PartialEq> KeptFor<'_, S> {
    /// Whether it may go where `next` says without being typed again: the same server and user, not less
    /// encrypted, and not newly to whoever stands in for the server with a certificate of its own.
    pub fn allows(&self, next: &Self) -> bool {
        self.server == next.server && self.user == next.user && (next.encrypted || !self.encrypted) && (self.any_certificate || !next.any_certificate)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: String,
}

/// The request of a "Send HTTP request" node.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Request {
    pub method: Method,
    pub url: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<Header>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body: String,
    pub content: Content,
    pub auth: Scheme,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// The header an API key goes in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub any_certificate: bool,
    pub secret: Secret,
}

/// What a "HTTP request arrives" node waits for.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Hook {
    /// The last part of the address, made by the service: whoever knows it may call.
    pub key: String,
    pub auth: Scheme,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user: String,
    /// The header or the query parameter an API key goes in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub secret: Secret,
    /// What is taken from a request that arrives.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Pick>,
}

/// Where a picked value is taken from: a path into a JSON body, a query parameter or a field of a
/// form body, or the whole body.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum PickFrom {
    #[default]
    Json,
    Field,
    Text,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Pick {
    pub name: String,
    pub from: PickFrom,
    pub path: String,
}

/// A picked value by its name; none: it was not there.
pub type Picked = (String, Option<String>);

/// What arrived at a hook, as far as values are picked from it. It lives only while they are.
#[derive(Default)]
pub struct Arrived<'a> {
    /// None: no body, or one that is not UTF-8.
    pub body: Option<&'a str>,
    pub content_type: &'a str,
    pub query: &'a str,
}

/// A name of a picked value: a letter, then letters, digits and "_".
pub fn pick_name_ok(name: &str) -> bool {
    name.len() <= PICK_NAME_AT_MOST
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && name != "point"
        && !BUILT_IN.contains(&name)
}

#[derive(Debug, PartialEq)]
enum Step<'a> {
    Key(&'a str),
    Index(usize),
}

/// The steps of a path such as `items[0].id`; none: it is not one.
fn steps(path: &str) -> Option<Vec<Step<'_>>> {
    if path.is_empty() || path.chars().count() > PATH_AT_MOST || path.chars().any(char::is_control) {
        return None;
    }
    let mut out = vec![];
    let mut rest = path;
    while !rest.is_empty() {
        if out.len() >= STEPS_AT_MOST {
            return None;
        }
        if let Some(inside) = rest.strip_prefix('[') {
            let (digits, after) = inside.split_once(']')?;
            if digits.len() > 5 || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            out.push(Step::Index(digits.parse().ok()?));
            rest = after;
        } else {
            if !out.is_empty() {
                rest = rest.strip_prefix('.')?;
            }
            let end = rest.find(['.', '[', ']']).unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            let (key, after) = rest.split_at(end);
            out.push(Step::Key(key));
            rest = after;
        }
    }
    Some(out)
}

/// One line of at most `PICKED_AT_MOST` characters. What breaks a line, turns the direction of
/// writing or cannot be seen becomes a space, so a value reads as what it is.
pub(crate) fn picked(value: &str) -> String {
    let unseen = |c: char| c.is_control() || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{FFFE}' | '\u{FFFF}');
    value.chars().take(PICKED_AT_MOST).map(|c| if unseen(c) { ' ' } else { c }).collect()
}

/// A query, or the body of a form, as names and values; none when it cannot be read.
fn pairs(text: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse("http://localhost/").ok()?;
    url.set_query(Some(text));
    Some(url)
}

fn value_of(url: &Option<reqwest::Url>, name: &str) -> Option<String> {
    url.as_ref()?.query_pairs().find(|(n, _)| n == name).map(|(_, v)| v.into_owned())
}

/// The value at `path` of a JSON document: a text, a number or a yes or no.
pub(crate) fn json_value(json: &serde_json::Value, path: &str) -> Option<String> {
    let found = steps(path)?.iter().try_fold(json, |at, step| match step {
        Step::Key(key) => at.get(*key),
        Step::Index(index) => at.get(*index),
    })?;
    match found {
        serde_json::Value::String(text) => Some(picked(text)),
        serde_json::Value::Number(number) => Some(picked(&number.to_string())),
        serde_json::Value::Bool(on) => Some(on.to_string()),
        _ => None,
    }
}

// ---------- the check

/// The name of one picked value of a node: one that can be a place, and not one of `names`.
pub(crate) fn check_pick_name<'a>(names: &mut std::collections::HashSet<&'a str>, name: &'a str, node: &str) -> Result<(), String> {
    if !pick_name_ok(name) {
        return Err(format!("A value of \"{node}\" has a name that cannot be used: a letter, then letters, digits and underscores, at most {PICK_NAME_AT_MOST}, and none of point, {}.", BUILT_IN.join(", ")));
    }
    if !names.insert(name) {
        return Err(format!("\"{node}\" picks two values called “{name}”."));
    }
    Ok(())
}

/// The path of a value picked from JSON.
pub(crate) fn check_pick_path(name: &str, path: &str, node: &str) -> Result<(), String> {
    if steps(path).is_none() {
        return Err(format!("The path of “{name}” of \"{node}\" is written like sensors.temp or items[0].id, at most {PATH_AT_MOST} characters and {STEPS_AT_MOST} steps."));
    }
    Ok(())
}

pub(crate) fn line(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(char::is_control)
}

fn header_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= HEADER_NAME_AT_MOST && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn header_refused(name: &str) -> bool {
    HEADERS_REFUSED.iter().any(|r| name.eq_ignore_ascii_case(r))
}

/// The user, the name of the API key and the secret, as the way to sign in needs them.
fn tidy_sign_in(auth: Scheme, user: &mut String, name: &mut String, secret: &mut Secret, node: &str) -> Result<(), String> {
    if !auth.with_user() {
        user.clear();
    }
    if !auth.named() {
        name.clear();
    }
    if auth == Scheme::None {
        *secret = Secret::default();
    }
    *user = user.trim().to_string();
    *name = name.trim().to_string();
    // A colon ends the user name of Basic.
    if !line(user, USER_AT_MOST) || (auth == Scheme::Basic && user.contains(':')) {
        return Err(format!("The user name of \"{node}\" is at most {USER_AT_MOST} characters, on one line, and for Basic without a colon."));
    }
    let named = match auth {
        Scheme::Apikey => name.is_empty() || (header_name_ok(name) && !header_refused(name)),
        Scheme::Query => name.len() <= HEADER_NAME_AT_MOST && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        _ => true,
    };
    if !named {
        return Err(format!("The name of the key of \"{node}\" is not valid: letters, digits, hyphens and underscores, at most {HEADER_NAME_AT_MOST}."));
    }
    // A token or a key in a header is one word of plain letters; a password may be any line.
    let plain = matches!(auth, Scheme::Bearer | Scheme::Apikey);
    if !line(&secret.value, SECRET_AT_MOST) || (plain && !secret.value.bytes().all(|b| b.is_ascii_graphic())) {
        return Err(format!("The password, token or key of \"{node}\" is at most {SECRET_AT_MOST} characters, on one line{}.", if plain { ", without spaces and only plain letters, digits and marks" } else { "" }));
    }
    Ok(())
}

/// What a way to sign in still lacks.
fn sign_in_lacks(auth: Scheme, user: &str, name: &str, secret: &Secret) -> Option<&'static str> {
    if auth.with_user() && user.is_empty() {
        return Some("a user name");
    }
    if auth.named() && name.is_empty() {
        return Some("a name for the key");
    }
    (auth != Scheme::None && !secret.there()).then(|| auth.secret_word())
}

/// The parsed address of a request with its places filled, or the sentence why it cannot be called.
fn address(text: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(text).map_err(|_| "This is not an address of a page.".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("An address begins with http:// or https://.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address must not carry a user name or password. Choose the sign-in instead.".into());
    }
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
    if host.is_empty() {
        return Err("This is not an address of a page.".into());
    }
    if host.parse::<std::net::IpAddr>().is_ok_and(|ip| !reachable(ip)) {
        return Err("This address cannot be called.".into());
    }
    Ok(url)
}

/// This computer and every address of a network, but none where clouds answer with their secrets
/// (link-local) and none that names no single computer.
pub fn reachable(ip: std::net::IpAddr) -> bool {
    ip.to_canonical().is_loopback() || crate::api::may_be_reached(ip)
}

/// Scheme, host and port of an address, as it is read when it is called; none when it has no
/// server written out. The places in braces are filled two different ways, and both must lead to
/// the same server. What is written after "://" must be its name: "http:///{source}.example" would
/// be read with the value as the server.
fn origin(url: &str) -> Option<(String, String, u16)> {
    let (_, rest) = url.split_once("://")?;
    if rest.starts_with(['/', '\\']) {
        return None;
    }
    let of = |word: &str| {
        let url = reqwest::Url::parse(&fill(url, &Values::probe(word), Escape::Url)).ok()?;
        let host = url.host_str()?.to_string();
        // A place that is not one of ours stays in its braces.
        (!host.contains(['{', '}'])).then(|| (url.scheme().to_string(), host, url.port_or_known_default().unwrap_or(0)))
    };
    let one = of("1")?;
    (of("2")? == one).then_some(one)
}

impl Request {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        self.url = self.url.trim().to_string();
        if !self.url.is_empty() {
            if !line(&self.url, URL_AT_MOST) {
                return Err(format!("The address of \"{node}\" is at most {URL_AT_MOST} characters, on one line."));
            }
            // The server is written out: no value that comes from outside chooses where a request goes.
            if origin(&self.url).is_none() {
                return Err(format!("The address of \"{node}\" begins with http:// or https:// and the name of the server, without places in braces."));
            }
            address(&fill(&self.url, &Values::probe("1"), Escape::Url)).map_err(|why| format!("The address of \"{node}\" cannot be used. {why}"))?;
        }
        self.headers.retain(|h| !h.name.trim().is_empty() || !h.value.trim().is_empty());
        if self.headers.len() > HEADERS_AT_MOST {
            return Err(format!("\"{node}\" has at most {HEADERS_AT_MOST} headers."));
        }
        if self.auth == Scheme::Query {
            return Err(format!("\"{node}\" cannot sign in with a key in the address: choose another sign-in."));
        }
        tidy_sign_in(self.auth, &mut self.user, &mut self.name, &mut self.secret, node)?;
        for header in &mut self.headers {
            header.name = header.name.trim().to_string();
            header.value = header.value.trim().to_string();
            let taken = header_refused(&header.name) || (self.auth != Scheme::None && header.name.eq_ignore_ascii_case("authorization")) || (self.auth == Scheme::Apikey && header.name.eq_ignore_ascii_case(&self.name));
            if !header_name_ok(&header.name) || taken {
                return Err(format!("A header of \"{node}\" has a name that cannot be used: letters, digits, hyphens and underscores, and none of Host, Content-Length, Transfer-Encoding, Connection, Content-Type or the one of the sign-in."));
            }
            if !line(&header.value, HEADER_VALUE_AT_MOST) {
                return Err(format!("A header of \"{node}\" is at most {HEADER_VALUE_AT_MOST} characters, on one line."));
            }
        }
        if self.body.len() > BODY_AT_MOST || self.body.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
            return Err(format!("The body of \"{node}\" is at most 8 KB of text."));
        }
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.url.is_empty() {
            return Some("an address");
        }
        sign_in_lacks(self.auth, &self.user, &self.name, &self.secret)
    }

    /// The scheme is part of the server here, so no change of the encryption is allowed at all.
    fn kept_for(&self) -> KeptFor<'_, Asked> {
        KeptFor { server: (self.auth, origin(&self.url)), user: &self.user, encrypted: true, any_certificate: self.any_certificate }
    }

    /// A kept secret does not follow the node where `KeptFor` does not allow it.
    pub fn keep(&mut self, old: Option<&Request>, node: &str) -> Result<(), String> {
        let wanted = self.auth != Scheme::None && self.secret.value.is_empty();
        let old = old.filter(|o| !o.secret.sealed.is_empty());
        if wanted && old.is_some_and(|o| !o.kept_for().allows(&self.kept_for())) {
            return Err(format!("Type the password, token or key of \"{node}\" again: it is kept for the server, the sign-in and the certificate check it was typed for."));
        }
        self.secret.keep(old.map(|o| &o.secret));
        Ok(())
    }

    /// Whether a place in braces stands anywhere in what is sent.
    pub fn uses(&self, place: &str) -> bool {
        self.url.contains(place) || (self.method == Method::Post && self.body.contains(place)) || self.headers.iter().any(|h| h.value.contains(place))
    }
}

/// Sixteen bytes nobody can guess, as hex.
fn random() -> Option<String> {
    let mut bytes = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut bytes).ok()?;
    Some(hex(&bytes))
}

/// The key of a new address.
pub fn new_key() -> Result<String, String> {
    random().ok_or_else(|| "Windows gave no random numbers for the address.".to_string())
}

/// What a page sends as the key of a node whose address is to be another.
pub const NEW_ADDRESS: &str = "new";

pub fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Hook {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        if !is_key(&self.key) {
            self.key.clear();
        }
        tidy_sign_in(self.auth, &mut self.user, &mut self.name, &mut self.secret, node)?;
        for pick in &mut self.picks {
            pick.name = pick.name.trim().to_string();
            pick.path = if pick.from == PickFrom::Text { String::new() } else { pick.path.trim().to_string() };
        }
        // A row added and left empty says nothing.
        self.picks.retain(|p| !(p.name.is_empty() && p.path.is_empty()));
        if self.picks.len() > PICKS_AT_MOST {
            return Err(format!("\"{node}\" picks at most {PICKS_AT_MOST} values."));
        }
        let mut names = std::collections::HashSet::new();
        for pick in &self.picks {
            check_pick_name(&mut names, &pick.name, node)?;
            if pick.from == PickFrom::Field && self.auth == Scheme::Query && !self.name.is_empty() && pick.path == self.name {
                return Err(format!("“{}” of \"{node}\" names the field the key of the sign-in is in: the key is never picked.", pick.name));
            }
            // An empty one is a draft; `lacks` asks for it.
            if pick.path.is_empty() {
                continue;
            }
            match pick.from {
                PickFrom::Json => check_pick_path(&pick.name, &pick.path, node)?,
                PickFrom::Field if !line(&pick.path, FIELD_AT_MOST) => return Err(format!("The field of “{}” of \"{node}\" is at most {FIELD_AT_MOST} characters, on one line.", pick.name)),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn lacks(&self) -> Option<&'static str> {
        if self.picks.iter().any(|p| p.from != PickFrom::Text && p.path.is_empty()) {
            return Some("a path or field for each value it picks");
        }
        sign_in_lacks(self.auth, &self.user, &self.name, &self.secret)
    }

    /// The values of this node out of what arrived. The key of a sign-in in the address is never one.
    pub fn pick(&self, arrived: &Arrived) -> Vec<Picked> {
        let body = arrived.body.map(|b| b.trim_start_matches('\u{feff}').trim()).filter(|b| !b.is_empty());
        let json = body.filter(|_| self.picks.iter().any(|p| p.from == PickFrom::Json)).and_then(|b| serde_json::from_str::<serde_json::Value>(b).ok());
        let query = pairs(arrived.query);
        let form = arrived.content_type.split(';').next().is_some_and(|t| t.trim().eq_ignore_ascii_case(Content::Form.mime()));
        let form = body.filter(|_| form).and_then(pairs);
        let one = |pick: &Pick| -> Option<String> {
            match pick.from {
                PickFrom::Json => json_value(json.as_ref()?, &pick.path),
                PickFrom::Field if self.auth == Scheme::Query && pick.path == self.name => None,
                PickFrom::Field => value_of(&query, &pick.path).or_else(|| value_of(&form, &pick.path)).map(|v| picked(&v)),
                PickFrom::Text => body.map(picked),
            }
        };
        self.picks.iter().map(|p| (p.name.clone(), one(p))).collect()
    }

    /// The node's address is the stored one, whatever the page sent (a step undone on its canvas
    /// may hold an older one); `NEW_ADDRESS` asks for another. The wish stays until the check
    /// (`tidy_and_check`) takes it away, so asking this twice gives the same.
    pub fn keep(&mut self, old: Option<&Hook>) {
        self.key = match old {
            Some(old) if self.key != NEW_ADDRESS => old.key.clone(),
            Some(_) => NEW_ADDRESS.to_string(),
            None => String::new(),
        };
        self.secret.keep(old.filter(|o| o.auth == self.auth).map(|o| &o.secret));
    }
}

// ---------- places in braces

/// What a rule knows about the run, by the places it goes to.
#[derive(Clone, Debug, Default)]
pub struct Values {
    pub rule: String,
    pub time: String,
    pub event: String,
    pub event_id: String,
    pub source: String,
    pub source_id: String,
    pub source_type: String,
    /// The picked values the rule names, those that are not there too.
    pub picks: Vec<Picked>,
    /// Name and value of the data points, for `{point:Name}`. None while an address is checked:
    /// such a place then stays, so it can never stand in the name of the server.
    pub points: Option<Vec<(String, String)>>,
    /// The data points that were never read: a text that names one is not sent.
    pub waiting: Vec<String>,
    /// The data points that no rule reads, each with why: a text that names one is not sent.
    pub refused: Vec<(String, String)>,
}

impl Values {
    /// The first picked value a text names that this run does not have; `uses` says whether the
    /// text holds a place. One that is there and empty is not missing.
    pub fn missing(&self, uses: impl Fn(&str) -> bool) -> Option<&str> {
        self.picks.iter().find(|(name, value)| value.is_none() && uses(&format!("{{{name}}}"))).map(|(name, _)| name.as_str())
    }

    /// The first data point a text names that has no value yet.
    pub fn unread(&self, uses: impl Fn(&str) -> bool) -> Option<&str> {
        self.waiting.iter().find(|name| uses(&format!("{{point:{name}}}"))).map(String::as_str)
    }

    fn get(&self, name: &str) -> Option<&str> {
        Some(match name {
            "rule" => &self.rule,
            "time" => &self.time,
            "event" => &self.event,
            "eventId" => &self.event_id,
            "source" => &self.source,
            "sourceId" => &self.source_id,
            "sourceType" => &self.source_type,
            _ => match name.strip_prefix("point:") {
                Some(point) => self.points.as_ref()?.iter().find(|(n, _)| n == point).map_or("", |(_, value)| value.as_str()),
                None => self.picks.iter().find(|(n, _)| n == name)?.1.as_deref().unwrap_or(""),
            },
        })
    }

    /// Every place filled with `word`, something harmless, to try an address that is being saved.
    fn probe(word: &str) -> Values {
        let one = || word.to_string();
        Values { rule: one(), time: one(), event: one(), event_id: one(), source: one(), source_id: one(), source_type: one(), ..Values::default() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Escape {
    Url,
    Header,
    Json,
    Xml,
    Form,
    Plain,
    /// A part of an MQTT topic.
    Topic,
}

/// A value as it may stand where it is put. A value comes from names of devices and of rules: it
/// never ends a string, a header line, a part of an address or an element.
pub fn escaped(value: &str, how: Escape) -> String {
    let value = crate::models::cut(value, VALUE_AT_MOST);
    match how {
        // A part of an address that is only dots would step out of its folder, escaped or not.
        Escape::Url if !value.is_empty() && value.chars().all(|c| c == '.') => "_".repeat(value.len()),
        Escape::Url | Escape::Form => crate::api::encoded(&value),
        // Printable plain letters stay; a line break, a control character and every other letter as %XX.
        Escape::Header => value.bytes().map(|b| if (0x20..0x7f).contains(&b) && b != b'%' { char::from(b).to_string() } else { format!("%{b:02X}") }).collect(),
        Escape::Json => {
            let quoted = serde_json::Value::String(value).to_string();
            quoted.strip_prefix('"').and_then(|q| q.strip_suffix('"')).unwrap_or_default().to_string()
        }
        Escape::Xml => crate::recorders::xml_escape(&value.chars().filter(|c| !c.is_control()).collect::<String>()),
        Escape::Plain => value,
        // A value never adds a level or a wildcard. An empty one leaves a mark the sender refuses.
        Escape::Topic if value.is_empty() => "\0".to_string(),
        Escape::Topic => value.chars().map(|c| if matches!(c, '+' | '#' | '/') || c.is_control() { '_' } else { c }).collect(),
    }
}

/// The template with every known place in braces filled, in one pass: a value that holds a place
/// itself is not filled again. Other braces stay as they are (the body of JSON has many).
pub fn fill(template: &str, values: &Values, how: Escape) -> String {
    let mut parts = template.split('{');
    let mut out = parts.next().unwrap_or("").to_string();
    for part in parts {
        match part.split_once('}').and_then(|(name, after)| values.get(name).map(|value| (value, after))) {
            Some((value, after)) => {
                out.push_str(&escaped(value, how));
                out.push_str(after);
            }
            None => {
                out.push('{');
                out.push_str(part);
            }
        }
    }
    out
}

// ---------- connecting

/// What `host` resolves to and may be called: a name cannot lead where its address could not be written. An empty
/// host is for the caller to refuse: it would be looked up as this computer.
pub async fn resolve(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    Ok(tokio::net::lookup_host((host, port)).await?.filter(|a| reachable(a.ip())).collect())
}

/// Tries the addresses one after another until one takes, each with its share of the time left until `until`: one
/// that does not answer leaves the others theirs. The error is that of the last one; none when it was silent, or
/// there was no address.
pub async fn in_turn<T, E, F>(addresses: &[SocketAddr], until: tokio::time::Instant, mut attempt: impl FnMut(SocketAddr) -> F) -> Result<T, Option<E>>
where
    F: std::future::Future<Output = Result<T, E>>,
{
    let mut last = None;
    for (at, address) in addresses.iter().enumerate() {
        let share = until.saturating_duration_since(tokio::time::Instant::now()) / u32::try_from(addresses.len() - at).unwrap_or(1);
        match tokio::time::timeout(share, attempt(*address)).await {
            Ok(Ok(made)) => return Ok(made),
            Ok(Err(why)) => last = Some(why),
            Err(_) => last = None,
        }
    }
    Err(last)
}

/// A TCP connection to the first of `addresses` that takes one, all within `within`.
pub async fn dial(addresses: &[SocketAddr], within: Duration) -> Option<tokio::net::TcpStream> {
    in_turn(addresses, tokio::time::Instant::now() + within, tokio::net::TcpStream::connect).await.ok()
}

// ---------- sending

/// Resolves a name and leaves out what may not be called, so a name cannot lead there either.
struct Callable;

impl reqwest::dns::Resolve for Callable {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let found = resolve(&host, 0).await?;
            if found.is_empty() {
                return Err("the name leads to no address that may be called".into());
            }
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Two clients, one that checks certificates and one that takes any: they share no connection.
static CLIENTS: LazyLock<[Option<reqwest::Client>; 2]> = LazyLock::new(|| [false, true].map(client_of));

fn client_of(any_certificate: bool) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(any_certificate)
        .danger_accept_invalid_hostnames(any_certificate)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(SEND_WITHIN)
        // A proxy would resolve the name itself and so go past `Callable`.
        .no_proxy()
        .dns_resolver(std::sync::Arc::new(Callable))
        .user_agent("OpenXClient")
        .build()
        .ok()
}

const CANNOT_READ: &str = "The stored password, token or key cannot be read. Type it again on the node";

/// Why a request got no answer, without the address: it may hold what must not be written down.
fn unanswered(e: reqwest::Error) -> String {
    if crate::milestone::is_untrusted(&e) {
        "The certificate of the server is not trusted. “Allow untrusted certificate” on the node is for a device with its own"
    } else if e.is_timeout() {
        "No answer in time. It may have arrived all the same"
    } else if e.is_connect() {
        "The server could not be reached"
    } else if e.is_builder() {
        "The request could not be sent"
    } else {
        // Closed without an answer, or no valid HTTP: the request was on its way.
        "The server gave no valid answer. The request may have arrived all the same"
    }
    .to_string()
}

/// The request with its places filled and, but for digest, its sign-in.
fn built(client: &reqwest::Client, request: &Request, secret: &str, values: &Values) -> Result<reqwest::RequestBuilder, String> {
    let url = address(&fill(&request.url, values, Escape::Url))?;
    let method = match request.method {
        Method::Get => reqwest::Method::GET,
        Method::Post => reqwest::Method::POST,
    };
    let mut out = client.request(method, url);
    const BAD_HEADER: &str = "A header of this node cannot be sent";
    for header in &request.headers {
        let name = HeaderName::from_bytes(header.name.as_bytes()).map_err(|_| BAD_HEADER)?;
        let value = HeaderValue::from_bytes(fill(&header.value, values, Escape::Header).as_bytes()).map_err(|_| BAD_HEADER)?;
        out = out.header(name, value);
    }
    match request.auth {
        Scheme::Basic => out = out.basic_auth(&request.user, Some(secret)),
        Scheme::Bearer => out = out.bearer_auth(secret),
        Scheme::Apikey => {
            let name = HeaderName::from_bytes(request.name.as_bytes()).map_err(|_| BAD_HEADER)?;
            let mut value = HeaderValue::from_bytes(secret.as_bytes()).map_err(|_| BAD_HEADER)?;
            value.set_sensitive(true);
            out = out.header(name, value);
        }
        Scheme::None | Scheme::Digest | Scheme::Query => {}
    }
    if request.method == Method::Post {
        let how = match request.content {
            Content::Json => Escape::Json,
            Content::Xml => Escape::Xml,
            Content::Form => Escape::Form,
            Content::Text => Escape::Plain,
        };
        out = out.header(reqwest::header::CONTENT_TYPE, request.content.mime()).body(fill(&request.body, values, how));
    }
    Ok(out)
}

async fn exchange(request: &Request, secret: &str, values: &Values) -> Result<reqwest::Response, String> {
    let client = CLIENTS[usize::from(request.any_certificate)].as_ref().ok_or("The service could not set up its connection")?;
    let first = built(client, request, secret, values)?.build().map_err(|_| "The request could not be made")?;
    let (method, url) = (first.method().clone(), first.url().clone());
    let answer = client.execute(first).await.map_err(unanswered)?;
    if request.auth != Scheme::Digest || answer.status() != reqwest::StatusCode::UNAUTHORIZED {
        return Ok(answer);
    }
    // One challenge, answered once. A server that asks for the password itself gets none.
    let lines: Vec<&str> = answer.headers().get_all(reqwest::header::WWW_AUTHENTICATE).iter().filter_map(|v| v.to_str().ok()).collect();
    let challenge = rtspcheck::challenge(&lines).filter(|c| matches!(c, rtspcheck::Challenge::Digest { .. })).ok_or("The server answered 401 without a digest sign-in that can be answered")?;
    let uri = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    let line = rtspcheck::Auth::new(challenge).answer(rtspcheck::Login { user: &request.user, password: secret }, method.as_str(), &uri).ok_or("Windows could not work out the digest sign-in")?;
    let mut value = HeaderValue::from_bytes(line.as_bytes()).map_err(|_| "The digest sign-in cannot be sent")?;
    value.set_sensitive(true);
    built(client, request, secret, values)?.header(reqwest::header::AUTHORIZATION, value).send().await.map_err(unanswered)
}

/// Sends the request once. What came of it as a sentence, without the address, a header or the body.
pub async fn send(request: &Request, values: &Values) -> Result<String, String> {
    let secret = match request.auth {
        Scheme::None => String::new(),
        _ => request.secret.open().ok_or(CANNOT_READ)?,
    };
    let mut answer = tokio::time::timeout(SEND_WITHIN, exchange(request, &secret, values)).await.unwrap_or_else(|_| Err("No answer in time. It may have arrived all the same".to_string()))?;
    let status = answer.status();
    let rest = async {
        let mut read = 0;
        // Read and thrown away, so that the server is not cut off in the middle of its answer.
        while read < ANSWER_AT_MOST {
            match answer.chunk().await {
                Ok(Some(chunk)) => read += chunk.len(),
                _ => break,
            }
        }
    };
    // Whether the rest came changes nothing of what the status says.
    let _ = tokio::time::timeout(REST_WITHIN, rest).await;
    let code = status.as_u16();
    if status.is_success() {
        Ok(format!("Sent, answered {code}"))
    } else if status.is_redirection() {
        Err(format!("The server answered {code}. Redirects are not followed"))
    } else {
        Err(format!("The server answered {code}"))
    }
}

// ---------- who is calling

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().to_vec()
}

/// Whether two secrets are the same, in a time that says nothing about where they differ.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    sha256(a).iter().zip(sha256(b)).fold(0u8, |differ, (x, y)| differ | (x ^ y)) == 0
}

/// A nonce this service gave out: for which address, when, and the highest count seen with it.
struct Nonce {
    value: String,
    key: String,
    made: Instant,
    count: u32,
}

static NONCES: LazyLock<Mutex<VecDeque<Nonce>>> = LazyLock::new(Default::default);

fn new_nonce(key: &str) -> Option<String> {
    let value = random()?;
    let mut all = NONCES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|n| n.made.elapsed() < NONCE_FOR);
    while all.len() >= NONCES_AT_MOST {
        all.pop_front();
    }
    all.push_back(Nonce { value: value.clone(), key: key.to_string(), made: Instant::now(), count: 0 });
    Some(value)
}

/// Takes the count of a request: false when the nonce is not one of this address, is too old, or
/// the count is not higher than the last (the same request sent again).
fn count_nonce(value: &str, key: &str, count: u32) -> bool {
    let mut all = NONCES.lock().unwrap_or_else(|e| e.into_inner());
    match all.iter_mut().find(|n| n.value == value) {
        Some(n) if n.key == key && n.made.elapsed() < NONCE_FOR && count > n.count => {
            n.count = count;
            true
        }
        _ => false,
    }
}

/// The answer of a digest sign-in with `qop=auth` (RFC 7616).
#[allow(clippy::too_many_arguments)]
fn digest(hash: Hash, user: &str, realm: &str, password: &str, method: &str, uri: &str, nonce: &str, count: &str, own: &str) -> Option<String> {
    rtspcheck::digest_response(hash, None, rtspcheck::Login { user, password }, realm, method, uri, nonce, Some((count, own)))
}

/// One incoming request, as far as its sign-in needs it.
pub struct Calling<'a> {
    pub method: &'a str,
    /// Path and query as they came.
    pub uri: &'a str,
    pub headers: &'a HeaderMap,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Allowed,
    Refused {
        /// Something was presented and it was wrong: it counts as a wrong attempt.
        wrong: bool,
        /// The `WWW-Authenticate` lines of the answer.
        challenges: Vec<String>,
    },
}

/// What stands behind the word of an `Authorization` line.
fn scheme_of<'a>(headers: &'a HeaderMap, scheme: &str) -> Option<&'a str> {
    // As UTF-8 (a digest header writes a user name as it is); `to_str` would take plain ASCII alone.
    let line = std::str::from_utf8(headers.get(axum::http::header::AUTHORIZATION)?.as_bytes()).ok()?;
    let (word, rest) = line.split_once(' ')?;
    word.eq_ignore_ascii_case(scheme).then(|| rest.trim())
}

/// Whether the request may fire the node, by the sign-in of the node. `secret` is the sealed one
/// opened; without it a node with a sign-in refuses everybody.
pub fn admit(hook: &Hook, secret: Option<&str>, calling: &Calling) -> Verdict {
    let refused = |wrong: bool, challenges: Vec<String>| Verdict::Refused { wrong, challenges };
    let ok = |right: bool| if right { Verdict::Allowed } else { refused(true, vec![]) };
    if hook.auth == Scheme::None {
        return Verdict::Allowed;
    }
    let Some(secret) = secret else { return refused(false, vec![]) };
    match hook.auth {
        Scheme::None => Verdict::Allowed,
        Scheme::Basic => {
            let challenge = vec![format!("Basic realm=\"{REALM}\", charset=\"UTF-8\"")];
            let Some(given) = scheme_of(calling.headers, "Basic") else { return refused(false, challenge) };
            let right = B64.decode(given).ok().and_then(|b| String::from_utf8(b).ok()).and_then(|text| text.split_once(':').map(|(user, password)| same(user.as_bytes(), hook.user.as_bytes()) & same(password.as_bytes(), secret.as_bytes())));
            if right == Some(true) { Verdict::Allowed } else { refused(true, challenge) }
        }
        Scheme::Bearer => {
            let challenge = vec![format!("Bearer realm=\"{REALM}\"")];
            match scheme_of(calling.headers, "Bearer") {
                Some(given) if same(given.as_bytes(), secret.as_bytes()) => Verdict::Allowed,
                Some(_) => refused(true, challenge),
                None => refused(false, challenge),
            }
        }
        Scheme::Apikey => match calling.headers.get(hook.name.as_str()) {
            Some(given) => ok(same(given.as_bytes(), secret.as_bytes())),
            None => refused(false, vec![]),
        },
        Scheme::Query => {
            let query = calling.uri.split_once('?').map_or("", |(_, q)| q);
            match value_of(&pairs(query), &hook.name) {
                Some(given) => ok(same(given.as_bytes(), secret.as_bytes())),
                None => refused(false, vec![]),
            }
        }
        Scheme::Digest => admit_digest(hook, secret, calling),
    }
}

/// The two challenges of a digest sign-in: MD5 first, which every device knows; SHA-256 for a
/// client that picks it.
fn challenges(key: &str, stale: bool) -> Vec<String> {
    let Some(nonce) = new_nonce(key) else { return vec![] };
    let stale = if stale { ", stale=true" } else { "" };
    ["MD5", "SHA-256"].iter().map(|algorithm| format!("Digest realm=\"{REALM}\", qop=\"auth\", algorithm={algorithm}, nonce=\"{nonce}\"{stale}")).collect()
}

fn admit_digest(hook: &Hook, secret: &str, calling: &Calling) -> Verdict {
    let refused = |wrong: bool, stale: bool| Verdict::Refused { wrong, challenges: challenges(&hook.key, stale) };
    let Some(given) = scheme_of(calling.headers, "Digest") else { return refused(false, false) };
    let all = rtspcheck::parameters(given);
    let of = |key: &str| all.iter().find(|(k, _)| k == key).map_or("", |(_, v)| v.as_str());
    // The challenges offer no "-sess" one.
    let Some((hash, false)) = Hash::named(of("algorithm")) else { return refused(true, false) };
    // Some clients name the whole address, most the path and query.
    let uri = of("uri");
    let asked = uri == calling.uri || uri.split_once("://").is_some_and(|(_, rest)| rest.split_once('/').is_some_and(|(_, after)| calling.uri.strip_prefix('/') == Some(after)));
    let (nonce, count, own) = (of("nonce"), of("nc"), of("cnonce"));
    let expected = digest(hash, &hook.user, REALM, secret, calling.method, uri, nonce, count, own);
    let right = expected.is_some_and(|e| same(e.as_bytes(), of("response").to_ascii_lowercase().as_bytes()));
    if !(right & asked & (of("username") == hook.user) & (of("realm") == REALM) & of("qop").eq_ignore_ascii_case("auth") & !own.is_empty()) {
        return refused(true, false);
    }
    match u32::from_str_radix(count, 16) {
        Ok(count) if count_nonce(nonce, &hook.key, count) => Verdict::Allowed,
        // The password was right: the client tries again with a new nonce, and it is no wrong guess.
        _ => refused(false, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef0123456789abcdef";

    fn values() -> Values {
        Values { rule: "Door".into(), time: "2026-12-28T10:00:00+01:00".into(), event: "Motion".into(), event_id: "e".into(), source: "Gate".into(), source_id: "s".into(), source_type: "cameras".into(), ..Values::default() }
    }

    fn nasty() -> Values {
        Values { rule: "a\"}\r\nX-Evil: 1 <b>&/?#=../{time}".into(), ..values() }
    }

    fn picking(picks: &[(&str, PickFrom, &str)]) -> Hook {
        Hook { picks: picks.iter().map(|(name, from, path)| Pick { name: name.to_string(), from: *from, path: path.to_string() }).collect(), ..Hook::default() }
    }

    fn got(hook: &Hook, body: &str, content_type: &str, query: &str) -> Vec<Option<String>> {
        hook.pick(&Arrived { body: Some(body), content_type, query }).into_iter().map(|(_, v)| v).collect()
    }

    #[test]
    fn a_path_is_steps_of_names_and_places_and_nothing_else() {
        assert_eq!(steps("sensors.temp"), Some(vec![Step::Key("sensors"), Step::Key("temp")]));
        assert_eq!(steps("items[0].id"), Some(vec![Step::Key("items"), Step::Index(0), Step::Key("id")]));
        assert_eq!(steps("[2][65000]"), Some(vec![Step::Index(2), Step::Index(65000)]));
        for bad in ["", ".", "a.", ".a", "a..b", "a.[0]", "a[", "a]", "a[]", "a[x]", "a[-1]", "a[+1]", "a[1", "a[999999]", "a[99999999999999999999]", "a[0]b", "a\nb"] {
            assert_eq!(steps(bad), None, "{bad:?}");
        }
        assert!(steps(&["a"; 16].join(".")).is_some());
        assert_eq!(steps(&["a"; 17].join(".")), None);
        assert_eq!(steps(&"[0]".repeat(17)), None);
        assert_eq!(steps(&"a".repeat(201)), None);
    }

    #[test]
    fn values_are_picked_from_json_fields_and_the_whole_body() {
        let hook = picking(&[("t", PickFrom::Json, "sensors.temp"), ("id", PickFrom::Json, "items[1].id"), ("on", PickFrom::Json, "on"), ("none", PickFrom::Json, "none"), ("obj", PickFrom::Json, "sensors"), ("list", PickFrom::Json, "items"), ("far", PickFrom::Json, "items[9].id")]);
        let body = r#"{"sensors":{"temp":21.5},"items":[{"id":1},{"id":"b7"}],"on":true,"none":null}"#;
        let some = |v: &str| Some(v.to_string());
        assert_eq!(got(&hook, body, "application/json", ""), [some("21.5"), some("b7"), some("true"), None, None, None, None]);
        assert!(got(&hook, "not json", "application/json", "").iter().all(Option::is_none));
        let deep = format!("{}1{}", "[".repeat(30_000), "]".repeat(30_000));
        assert_eq!(got(&picking(&[("d", PickFrom::Json, "[0]")]), &deep, "", ""), [None]);

        let hook = picking(&[("a", PickFrom::Field, "a"), ("b", PickFrom::Field, "b b"), ("c", PickFrom::Field, "c")]);
        let form = "application/x-www-form-urlencoded; charset=utf-8";
        assert_eq!(got(&hook, "a=form&b+b=x+%26+y", form, "a=query"), [some("query"), some("x & y"), None]);
        assert_eq!(got(&hook, "a=form", "text/plain", ""), [None, None, None]);
        let mut keyed = picking(&[("k", PickFrom::Field, "key")]);
        (keyed.auth, keyed.name) = (Scheme::Query, "key".into());
        assert_eq!(got(&keyed, "key=again", form, "key=secret"), [None]);

        let whole = picking(&[("w", PickFrom::Text, "")]);
        assert_eq!(got(&whole, "  one\r\ntwo\u{0}three\u{2028}  ", "", ""), [some("one  two three")]);
        assert_eq!(got(&whole, &"ä".repeat(300), "", ""), [some(&"ä".repeat(200))]);
        assert_eq!(got(&whole, "   ", "", ""), [None]);
        assert_eq!(whole.pick(&Arrived::default()), [("w".to_string(), None)]);
        let unseen = "a\u{200b}b\u{200d}c\u{200e}d\u{202e}e\u{2066}f\u{2069}g\u{2060}h\u{feff}i\u{61c}j\u{fffe}k\u{ffff}l";
        assert_eq!(got(&whole, unseen, "", ""), [some("a b c d e f g h i j k l")]);
    }

    #[test]
    fn the_values_a_node_picks_are_checked() {
        let check = |mut h: Hook| h.tidy_and_check("Hook").map(|()| h);
        let kept = check(picking(&[(" temp ", PickFrom::Json, " a.b "), ("", PickFrom::Json, ""), ("all", PickFrom::Text, "gone"), ("later", PickFrom::Field, "")])).unwrap();
        assert_eq!(kept.picks, picking(&[("temp", PickFrom::Json, "a.b"), ("all", PickFrom::Text, ""), ("later", PickFrom::Field, "")]).picks);
        assert_eq!(kept.lacks(), Some("a path or field for each value it picks"));
        for name in ["", "1a", "_a", "a b", "a-b", "ä", "point", "rule", "eventId", "sourceType", "a234567890123456789012345", "{x}", "point:a"] {
            assert!(check(picking(&[(name, PickFrom::Json, "a")])).is_err(), "{name}");
        }
        assert!(check(picking(&[("a", PickFrom::Json, "a"), ("a", PickFrom::Text, "")])).is_err());
        assert!(check(picking(&[("a", PickFrom::Json, "a[")])).is_err());
        assert!(check(picking(&[("", PickFrom::Json, ""), ("", PickFrom::Field, ""), ("", PickFrom::Text, "")])).unwrap().picks.is_empty());
        assert!(check(picking(&[("", PickFrom::Field, "a")])).is_err());
        let keyed = |from, path: &str| Hook { auth: Scheme::Query, name: "key".into(), secret: Secret { value: "k".into(), ..Secret::default() }, ..picking(&[("a", from, path)]) };
        assert_eq!(check(keyed(PickFrom::Field, " key ")).unwrap_err(), "“a” of \"Hook\" names the field the key of the sign-in is in: the key is never picked.");
        assert!(check(keyed(PickFrom::Field, "keys")).is_ok() && check(keyed(PickFrom::Json, "key")).is_ok());
        assert!(check(picking(&[("a", PickFrom::Field, &"f".repeat(101))])).is_err());
        let many: Vec<String> = (0..9).map(|i| format!("v{i}")).collect();
        assert!(check(picking(&many.iter().map(|n| (n.as_str(), PickFrom::Text, "")).collect::<Vec<_>>())).is_err());
    }

    #[test]
    fn picked_values_and_data_points_fill_their_places_once_and_never_name_the_server() {
        let with = Values { picks: vec![("temp".into(), Some("{source}".into())), ("gone".into(), None), ("bad".into(), Some("a\"}&b=1/..".into()))], points: Some(vec![("Cars in".into(), "7".into())]), ..values() };
        assert_eq!(fill("{temp}|{gone}|{point:Cars in}|{point:Bikes}|{other}", &with, Escape::Plain), "{source}||7||{other}");
        let read: serde_json::Value = serde_json::from_str(&fill("{\"a\":\"{bad}\"}", &with, Escape::Json)).unwrap();
        assert_eq!(read["a"], "a\"}&b=1/..");
        let url = fill("http://vms.example/x/{bad}?q={bad}", &with, Escape::Url);
        assert_eq!((url.matches('/').count(), url.matches('&').count()), (4, 0), "{url}");
        for url in ["http://{temp}/", "http://{point:Cars in}/", "http://vms{point:a}.example/", "http://vms.example:8{temp}/", "http://a{point:@vms.example/}", "http://a{temp}@vms.example/"] {
            assert!(request(url).tidy_and_check("Call").is_err(), "{url}");
        }
        assert!(request("http://vms.example/{temp}?n={point:Cars in}").tidy_and_check("Call").is_ok());
        let uses = |text: &'static str| move |place: &str| text.contains(place);
        assert_eq!((with.missing(uses("{temp} {gone}")), with.missing(uses("{temp} gone {other} {point:Bikes}"))), (Some("gone"), None));
        let post = Request { body: "{gone}".into(), method: Method::Post, ..request("http://vms.example/") };
        assert_eq!(with.missing(|place| post.uses(place)), Some("gone"));
        assert_eq!(with.missing(|place| Request { method: Method::Get, ..post.clone() }.uses(place)), None, "a GET sends no body");
    }

    fn request(url: &str) -> Request {
        Request { url: url.into(), ..Request::default() }
    }

    #[test]
    fn a_value_never_breaks_out_of_where_it_is_put() {
        let url = fill("http://vms.example/a/{rule}?q={rule}", &nasty(), Escape::Url);
        assert!(!url.contains(['"', '\r', '\n', '<', '{']) && url.matches('?').count() == 1 && url.matches('/').count() == 4, "{url}");
        let header = fill("x {rule}", &nasty(), Escape::Header);
        assert!(!header.contains(['\r', '\n']) && header.contains("%0D%0A"), "{header}");
        let json = fill("{\"a\":\"{rule}\"}", &nasty(), Escape::Json);
        let read: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(read["a"], nasty().rule.as_str(), "{json}");
        assert_eq!(read.as_object().unwrap().len(), 1);
        let xml = fill("<a x=\"{rule}\">{rule}</a>", &nasty(), Escape::Xml);
        assert!(!xml.contains("<b>") && !xml.contains("\"}") && xml.ends_with("</a>"), "{xml}");
        let form = fill("a={rule}&b=1", &nasty(), Escape::Form);
        assert_eq!(form.matches('&').count(), 1, "{form}");
        // A part of an address made of dots only would leave its folder.
        let dots = Values { rule: "..".into(), ..values() };
        assert_eq!(fill("http://vms.example/a/{rule}/b", &dots, Escape::Url), "http://vms.example/a/__/b");
    }

    #[test]
    fn places_are_filled_once_and_other_braces_stay() {
        assert_eq!(fill("{rule}: {source} {nothing} { \"a\": {} } {time}", &values(), Escape::Plain), "Door: Gate {nothing} { \"a\": {} } 2026-12-28T10:00:00+01:00");
        let inner = Values { rule: "{source}".into(), ..values() };
        assert_eq!(fill("{rule}", &inner, Escape::Plain), "{source}");
    }

    #[test]
    fn a_request_is_checked_field_by_field() {
        let check = |mut r: Request| r.tidy_and_check("Call").map(|()| r);
        assert!(check(request("")).is_ok(), "a draft may have no address");
        assert_eq!(check(request(" https://vms.example:8443/a?x={rule} ")).unwrap().url, "https://vms.example:8443/a?x={rule}");
        assert!(check(request("http://127.0.0.1:81/a")).is_ok());
        assert!(check(request("http://192.0.2.7/a")).is_ok());
        for bad in ["ftp://vms.example", "vms.example", "http://", "http://admin:pw@vms.example", "http://{source}.example/", "http://169.254.169.254/latest", "http://[fe80::1]/", "http://0.0.0.0/"] {
            assert!(check(request(bad)).is_err(), "{bad}");
        }
        assert!(check(request(&format!("http://vms.example/{}", "a".repeat(2000)))).is_err());
        let with = |name: &str, value: &str| Request { headers: vec![Header { name: name.into(), value: value.into() }], ..request("http://vms.example") };
        assert!(check(with("X-Own_1", "v {rule}")).is_ok());
        for name in ["Host", "content-length", "Transfer-Encoding", "CONNECTION", "Content-Type", "a b", "a:b", "", "ä"] {
            assert!(check(with(name, "v")).is_err(), "{name}");
        }
        assert!(check(with("X-A", "a\nb")).is_err());
        assert!(check(with("X-A", &"a".repeat(501))).is_err());
        assert!(check(Request { auth: Scheme::Bearer, ..with("Authorization", "v") }).is_err());
        let many = Request { headers: (0..11).map(|i| Header { name: format!("X-{i}"), value: "v".into() }).collect(), ..request("http://vms.example") };
        assert!(check(many).is_err());
        assert!(check(Request { body: "a\nb".into(), ..request("http://vms.example") }).is_ok());
        assert!(check(Request { body: "a".repeat(BODY_AT_MOST + 1), ..request("http://vms.example") }).is_err());
        assert!(check(Request { body: "a\u{0}".into(), ..request("http://vms.example") }).is_err());
        let signed = |auth, user: &str, name: &str, value: &str| Request { auth, user: user.into(), name: name.into(), secret: Secret { value: value.into(), ..Secret::default() }, ..request("http://vms.example") };
        assert!(check(signed(Scheme::Basic, "a:b", "", "p")).is_err());
        assert!(check(signed(Scheme::Apikey, "", "Host", "k")).is_err());
        assert!(check(signed(Scheme::Bearer, "", "", "two words")).is_err());
        assert!(check(signed(Scheme::Basic, "u", "", &"p".repeat(501))).is_err());
        let none = check(signed(Scheme::None, "u", "n", "p")).unwrap();
        assert!(none.user.is_empty() && none.name.is_empty() && !none.secret.there());
        assert_eq!(signed(Scheme::Basic, "", "", "p").lacks(), Some("a user name"));
        assert_eq!(signed(Scheme::Bearer, "", "", "").lacks(), Some("a token"));
        assert_eq!(signed(Scheme::Apikey, "", "", "k").lacks(), Some("a name for the key"));
    }

    #[test]
    fn the_server_of_an_address_is_written_out_however_it_is_spelled() {
        for url in ["http:///{source}.cams.example/x", "http://\\/{source}.x/", "http:///vms.example/x", "http://{source}/x", "http://cam{rule}.example/", "http://vms.example:8{rule}/", "http://{other}.example/"] {
            assert!(request(url).tidy_and_check("Call").is_err(), "{url}");
            assert_eq!(origin(url), None, "{url}");
        }
        for url in ["http://vms.example/{source}?q={rule}", "HTTP://VMS.example:80/a"] {
            assert!(request(url).tidy_and_check("Call").is_ok(), "{url}");
            assert_eq!(origin(url), origin("http://vms.example/"), "{url}");
        }
    }

    #[test]
    fn a_request_takes_no_key_in_the_address_and_accepting_any_certificate_asks_for_the_secret() {
        let mut query = Request { auth: Scheme::Query, name: "key".into(), secret: Secret { value: "k".into(), ..Secret::default() }, ..request("https://vms.example/a") };
        assert!(query.tidy_and_check("Call").is_err());
        let mut old = Request { auth: Scheme::Bearer, secret: Secret { value: "Hook-Test-4".into(), ..Secret::default() }, ..request("https://vms.example/a") };
        old.secret.seal().unwrap();
        let mut open = Request { any_certificate: true, secret: Secret { set: true, ..Secret::default() }, ..old.clone() };
        assert!(open.keep(Some(&old), "Call").is_err());
        open.secret.value = "Hook-Test-5".into();
        assert!(open.keep(Some(&old), "Call").is_ok());
        // Switched off again, or left on, it is kept.
        let mut was_open = old.clone();
        was_open.any_certificate = true;
        for any_certificate in [true, false] {
            let mut again = Request { any_certificate, secret: Secret::default(), ..old.clone() };
            again.keep(Some(&was_open), "Call").unwrap();
            assert_eq!(again.secret.sealed, old.secret.sealed);
        }
    }

    #[tokio::test]
    async fn an_address_that_does_not_answer_leaves_the_next_one_its_share_of_the_time() {
        let [silent, good]: [SocketAddr; 2] = ["192.0.2.1:9", "192.0.2.2:9"].map(|a| a.parse().unwrap());
        let within = Duration::from_millis(800);
        let until = tokio::time::Instant::now() + within;
        let both = [silent, good];
        let taken = in_turn(&both, until, |address| async move {
            if address == silent {
                std::future::pending::<()>().await;
            }
            Ok::<_, ()>(address)
        });
        assert_eq!(tokio::time::timeout(within, taken).await.ok(), Some(Ok(good)));
        let none = in_turn(&[silent], tokio::time::Instant::now(), |_| std::future::pending::<Result<(), ()>>()).await;
        assert_eq!(none, Err(None));
    }

    #[test]
    fn a_secret_is_sealed_kept_for_its_server_and_never_shown() {
        let mut old = Request { auth: Scheme::Basic, user: "u".into(), secret: Secret { value: "Hook-Test-1".into(), ..Secret::default() }, ..request("https://vms.example/a") };
        old.secret.seal().unwrap();
        assert!(old.secret.value.is_empty() && old.secret.set);
        assert_eq!(old.secret.open().as_deref(), Some("Hook-Test-1"));
        assert!(!serde_json::to_string(&old).unwrap().contains("Hook-Test-1"));
        assert!(!format!("{old:?}").contains(&old.secret.sealed));

        let told = |url: &str, secret: Secret| Request { url: url.into(), secret, ..old.clone() };
        let keeps = Secret { set: true, ..Secret::default() };
        let mut same_server = told("https://vms.example/other", keeps.clone());
        same_server.keep(Some(&old), "Call").unwrap();
        assert_eq!(same_server.secret, old.secret);
        // What a page sends as sealed is never taken, and without a stored node there is none.
        let mut forged = told("https://vms.example/a", Secret { sealed: "AAAA".into(), ..Secret::default() });
        forged.keep(Some(&old), "Call").unwrap();
        assert_eq!(forged.secret, old.secret);
        let mut unknown = told("https://vms.example/a", Secret { sealed: "AAAA".into(), set: true, ..Secret::default() });
        unknown.keep(None, "Call").unwrap();
        assert!(!unknown.secret.there() && !unknown.secret.set);
        for url in ["https://other.example/a", "http://vms.example/a", "https://vms.example:8443/a"] {
            assert!(told(url, keeps.clone()).keep(Some(&old), "Call").is_err(), "{url}");
        }
        assert!(Request { auth: Scheme::Digest, ..told("https://vms.example/a", keeps.clone()) }.keep(Some(&old), "Call").is_err());
        assert!(Request { user: "other".into(), ..told("https://vms.example/a", keeps.clone()) }.keep(Some(&old), "Call").is_err());
        let mut shown = old.secret.clone();
        shown.hide();
        assert_eq!(serde_json::to_value(&shown).unwrap(), serde_json::json!({ "set": true }));
    }

    #[test]
    fn the_address_of_a_node_is_the_stored_one_until_a_new_one_is_asked_for() {
        let old = Hook { key: KEY.into(), ..Hook::default() };
        for sent in [KEY, "", &"f".repeat(32)] {
            let mut node = Hook { key: sent.into(), ..Hook::default() };
            node.keep(Some(&old));
            assert_eq!(node.key, KEY, "{sent}");
        }
        // The route and then the save both ask: the wish for a new address is not lost between them.
        let mut renew = Hook { key: NEW_ADDRESS.into(), ..Hook::default() };
        renew.keep(Some(&old));
        renew.keep(Some(&old));
        renew.tidy_and_check("Hook").unwrap();
        assert!(renew.key.is_empty());
        let mut fresh = old.clone();
        fresh.keep(None);
        assert!(fresh.key.is_empty());
        assert!(is_key(&new_key().unwrap()));
        assert_ne!(new_key().unwrap(), new_key().unwrap());
    }

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        pairs.iter().map(|(n, v)| (HeaderName::from_static(n), HeaderValue::from_bytes(v.as_bytes()).unwrap())).collect()
    }

    fn call(hook: &Hook, uri: &str, sent: &[(&'static str, &str)]) -> Verdict {
        let headers = headers(sent);
        admit(hook, Some("open sesame"), &Calling { method: "POST", uri, headers: &headers })
    }

    fn wrong(v: &Verdict) -> Option<bool> {
        match v {
            Verdict::Allowed => None,
            Verdict::Refused { wrong, .. } => Some(*wrong),
        }
    }

    #[test]
    fn each_way_to_sign_in_takes_the_right_one_and_refuses_the_others() {
        let hook = |auth, name: &str| Hook { key: KEY.into(), auth, user: "device".into(), name: name.into(), ..Hook::default() };
        let path = "/api/hook/0123456789abcdef0123456789abcdef";
        assert_eq!(call(&hook(Scheme::None, ""), path, &[]), Verdict::Allowed);

        let basic = hook(Scheme::Basic, "");
        let line = |text: &str| format!("Basic {}", B64.encode(text));
        assert_eq!(call(&basic, path, &[("authorization", &line("device:open sesame"))]), Verdict::Allowed);
        for bad in ["device:open", "Device:open sesame", "device", ":"] {
            assert_eq!(wrong(&call(&basic, path, &[("authorization", &line(bad))])), Some(true), "{bad}");
        }
        assert_eq!(wrong(&call(&basic, path, &[])), Some(false));
        let Verdict::Refused { challenges, .. } = call(&basic, path, &[]) else { panic!() };
        assert!(challenges[0].starts_with("Basic realm="));

        let bearer = hook(Scheme::Bearer, "");
        assert_eq!(call(&bearer, path, &[("authorization", "bearer open sesame")]), Verdict::Allowed);
        assert_eq!(wrong(&call(&bearer, path, &[("authorization", "Bearer open")])), Some(true));
        assert_eq!(wrong(&call(&bearer, path, &[])), Some(false));

        let header = hook(Scheme::Apikey, "X-Key");
        assert_eq!(call(&header, path, &[("x-key", "open sesame")]), Verdict::Allowed);
        assert_eq!(wrong(&call(&header, path, &[("x-key", "open sesam")])), Some(true));
        assert_eq!(wrong(&call(&header, path, &[("x-other", "open sesame")])), Some(false));

        let query = hook(Scheme::Query, "key");
        assert_eq!(call(&query, &format!("{path}?a=1&key=open%20sesame"), &[]), Verdict::Allowed);
        assert_eq!(wrong(&call(&query, &format!("{path}?key=open"), &[])), Some(true));
        assert_eq!(wrong(&call(&query, &format!("{path}?Key=open%20sesame"), &[])), Some(false));

        // Without the secret (another account sealed it) a node with a sign-in refuses everybody.
        let none = headers(&[]);
        assert_ne!(admit(&basic, None, &Calling { method: "GET", uri: path, headers: &none }), Verdict::Allowed);
    }

    /// The worked example of RFC 7616, 3.9.1: the numbers are those of the document.
    #[test]
    fn the_digest_answers_of_the_rfc_come_out() {
        let of = |hash| digest(hash, "Mufasa", "http-auth@example.org", "Circle of Life", "GET", "/dir/index.html", "7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v", "00000001", "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ").unwrap();
        assert_eq!(of(Hash::Md5), "8ca523f5e9506fed4657c9700eebdbec");
        assert_eq!(of(Hash::Sha256), "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1");
    }

    #[test]
    fn a_digest_sign_in_is_taken_once_and_refused_wrong_stale_or_repeated() {
        let hook = Hook { key: KEY.into(), auth: Scheme::Digest, user: "device".into(), ..Hook::default() };
        let path = "/api/hook/0123456789abcdef0123456789abcdef";
        for hash in [Hash::Md5, Hash::Sha256] {
            let Verdict::Refused { wrong: counted, challenges } = call(&hook, path, &[]) else { panic!() };
            assert!(!counted && challenges.len() == 2 && challenges[0].contains("algorithm=MD5") && challenges[1].contains("algorithm=SHA-256"));
            let nonce = challenges[0].split("nonce=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
            let line = |password: &str, count: &str, nonce: &str, uri: &str| {
                let response = digest(hash, "device", REALM, password, "POST", uri, nonce, count, "own").unwrap();
                let algorithm = if matches!(hash, Hash::Md5) { "MD5" } else { "SHA-256" };
                format!("Digest username=\"device\", realm=\"{REALM}\", nonce=\"{nonce}\", uri=\"{uri}\", algorithm={algorithm}, qop=auth, nc={count}, cnonce=\"own\", response=\"{response}\"")
            };
            let send = |text: String| call(&hook, path, &[("authorization", &text)]);
            assert_eq!(wrong(&send(line("open", "00000001", &nonce, path))), Some(true));
            assert_eq!(wrong(&send(line("open sesame", "00000001", &nonce, "/api/hook/other"))), Some(true));
            assert_eq!(send(line("open sesame", "00000001", &nonce, path)), Verdict::Allowed);
            // The same request again, and one with a nonce this service never gave out or with none.
            assert_eq!(wrong(&send(line("open sesame", "00000001", &nonce, path))), Some(false));
            for strange in ["made-up", ""] {
                let Verdict::Refused { challenges, .. } = send(line("open sesame", "00000001", strange, path)) else { panic!() };
                assert!(challenges[0].ends_with("stale=true"));
            }
            assert_eq!(send(line("open sesame", "00000002", &nonce, path)), Verdict::Allowed);
        }
    }

    #[test]
    fn a_user_name_beyond_ascii_signs_in_and_bytes_that_are_no_utf_8_do_not() {
        let hook = |auth| Hook { key: KEY.into(), auth, user: "Jörg".into(), ..Hook::default() };
        let path = "/api/hook/0123456789abcdef0123456789abcdef";
        let digest_hook = hook(Scheme::Digest);
        let Verdict::Refused { challenges, .. } = call(&digest_hook, path, &[]) else { panic!() };
        let nonce = challenges[0].split("nonce=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let response = digest(Hash::Md5, "Jörg", REALM, "open sesame", "POST", path, &nonce, "00000001", "own").unwrap();
        let line = format!("Digest username=\"Jörg\", realm=\"{REALM}\", nonce=\"{nonce}\", uri=\"{path}\", qop=auth, nc=00000001, cnonce=\"own\", response=\"{response}\"");
        assert_eq!(call(&digest_hook, path, &[("authorization", &line)]), Verdict::Allowed);
        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::from_static("authorization"), HeaderValue::from_bytes(b"Digest username=\"J\xf6rg\"").unwrap());
        assert_eq!(scheme_of(&headers, "Digest"), None);
    }

    /// A server that answers each request of a connection as `answer` says and then leaves it open, or closes it.
    async fn raw(answer: fn(&str) -> (&'static str, bool)) -> SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let (mut seen, mut chunk) = (Vec::new(), [0u8; 4096]);
                    while let Ok(read @ 1..) = stream.read(&mut chunk).await {
                        seen.extend_from_slice(&chunk[..read]);
                        if !seen.ends_with(b"\r\n\r\n") {
                            continue;
                        }
                        let (said, close) = answer(&String::from_utf8_lossy(&seen));
                        seen.clear();
                        if stream.write_all(said.as_bytes()).await.is_err() || close {
                            return;
                        }
                    }
                });
            }
        });
        at
    }

    #[tokio::test]
    async fn the_status_stays_when_the_answer_never_ends_also_after_a_digest_challenge() {
        const UNENDING: &str = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nab";
        let at = raw(|_| (UNENDING, false)).await;
        assert_eq!(send(&request(&format!("http://{at}/a")), &values()).await, Ok("Sent, answered 200".to_string()));
        let at = raw(|asked| {
            if asked.to_ascii_lowercase().contains("authorization: digest") {
                (UNENDING, false)
            } else {
                ("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\", Digest realm=\"cam\", nonce=\"abc\", qop=\"auth\", algorithm=SHA-256\r\nContent-Length: 0\r\n\r\n", false)
            }
        }).await;
        let mut signed = Request { auth: Scheme::Digest, user: "u".into(), secret: Secret { value: "p".into(), ..Secret::default() }, ..request(&format!("http://{at}/a")) };
        signed.secret.seal().unwrap();
        assert_eq!(send(&signed, &values()).await, Ok("Sent, answered 200".to_string()));
    }

    #[tokio::test]
    async fn a_server_that_closes_or_answers_no_http_may_have_got_the_request() {
        const NO_ANSWER: &str = "The server gave no valid answer. The request may have arrived all the same";
        for at in [raw(|_| ("", true)).await, raw(|_| ("hello there\r\n\r\n", true)).await] {
            assert_eq!(send(&request(&format!("http://{at}/a")), &values()).await, Err(NO_ANSWER.to_string()), "{at}");
        }
        // Nothing listens: not sent.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert_eq!(send(&request(&format!("http://{free}/a")), &values()).await, Err("The server could not be reached".to_string()));
    }

    #[tokio::test]
    async fn a_self_signed_server_is_called_only_when_the_node_allows_an_untrusted_certificate() {
        let (cert, key, _) = crate::tls::tests::made(&["vms.example"], -1, 30);
        let config = axum_server::tls_rustls::RustlsConfig::from_pem(cert.into_bytes(), key.into_bytes()).await.unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let site = axum::Router::new().fallback(|| async { "ok" });
        tokio::spawn(axum_server::from_tcp_rustls(listener, config).unwrap().serve(site.into_make_service()));
        let checked = request(&format!("https://127.0.0.1:{port}/a"));
        assert!(send(&checked, &values()).await.is_err_and(|why| why.starts_with("The certificate of the server is not trusted")));
        assert_eq!(send(&Request { any_certificate: true, ..checked }, &values()).await, Ok("Sent, answered 200".to_string()));
    }

    #[tokio::test]
    async fn a_name_that_leads_to_a_link_local_address_is_not_called() {
        use reqwest::dns::Resolve;
        // A name written as an address is looked up without any DNS.
        let resolve = |name: &str| Callable.resolve(name.parse().unwrap());
        assert!(resolve("169.254.169.254").await.is_err());
        assert!(resolve("127.0.0.1").await.is_ok());
    }

    #[tokio::test]
    async fn a_request_is_sent_with_its_places_and_a_digest_challenge_is_answered_once() {
        use axum::routing::any;
        let seen = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let log = seen.clone();
        let site = axum::Router::new().route(
            "/{*rest}",
            any(move |method: axum::http::Method, uri: axum::http::Uri, headers: HeaderMap, body: String| {
                let log = log.clone();
                async move {
                    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    log.lock().unwrap().push(format!("{method} {uri} {} {body} {}", headers.get("x-own").and_then(|v| v.to_str().ok()).unwrap_or(""), auth.split(' ').next().unwrap_or("")));
                    match uri.path() {
                        "/digest" if auth.is_empty() => (axum::http::StatusCode::UNAUTHORIZED, [("www-authenticate", "Digest realm=\"cam\", nonce=\"abc\", qop=\"auth\"")], "no"),
                        "/moved" => (axum::http::StatusCode::FOUND, [("location", "/a")], ""),
                        "/bad" => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, [("x", "y")], "secret words"),
                        _ => (axum::http::StatusCode::OK, [("x", "y")], "ok"),
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, site).await });
        let to = |path: &str| request(&format!("http://{at}{path}"));
        let post = Request { method: Method::Post, headers: vec![Header { name: "X-Own".into(), value: "{source}".into() }], body: "{\"r\":\"{rule}\"}".into(), ..to("/a?e={event}") };
        assert_eq!(send(&post, &values()).await, Ok("Sent, answered 200".to_string()));
        assert_eq!(seen.lock().unwrap().pop().unwrap(), "POST /a?e=Motion Gate {\"r\":\"Door\"} ");
        let mut signed = Request { auth: Scheme::Digest, user: "u".into(), secret: Secret { value: "p".into(), ..Secret::default() }, ..to("/digest") };
        signed.secret.seal().unwrap();
        assert_eq!(send(&signed, &values()).await, Ok("Sent, answered 200".to_string()));
        assert!(seen.lock().unwrap().pop().unwrap().ends_with("Digest"));
        assert_eq!(seen.lock().unwrap().len(), 1, "the challenge was answered once");
        assert_eq!(send(&to("/moved"), &values()).await, Err("The server answered 302. Redirects are not followed".to_string()));
        assert_eq!(send(&to("/bad"), &values()).await, Err("The server answered 500".to_string()));
        assert_eq!(seen.lock().unwrap().len(), 3, "nothing is sent twice");
    }
}
