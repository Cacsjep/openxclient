//! Checks an ONVIF device before it is added to Milestone, from the computer of this service: SOAP 1.2 over HTTP POST
//! to its device service and to the services it names. Reads only; nothing of the device is changed.
//!
//! The limits are those of `rtspcheck.rs`, and one more: of an address the device names only the path and an explicit
//! port are taken, the host is always the typed one. Answers are read by local name, whatever prefixes a device uses.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, NaiveDate, SecondsFormat, TimeDelta, Utc};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::recorders::xml_escape;
use crate::rtspcheck::{self, authority, challenge, host_ok, named, split_url, Auth, Challenge, Fault, Login, State, Steps, Wire};

const DEVICE_PATH: &str = "/onvif/device_service";
const DEVICE: &str = "http://www.onvif.org/ver10/device/wsdl";
const MEDIA: &str = "http://www.onvif.org/ver10/media/wsdl";
const MEDIA2: &str = "http://www.onvif.org/ver20/media/wsdl";
const PTZ: &str = "http://www.onvif.org/ver20/ptz/wsdl";
const EVENTS: &str = "http://www.onvif.org/ver10/events/wsdl";
const DEVICE_IO: &str = "http://www.onvif.org/ver10/deviceIO/wsdl";
/// The services that are told, by their namespace.
const SERVICES: [(&str, &str); 10] = [
    (DEVICE, "device"),
    (MEDIA, "media"),
    (MEDIA2, "media2"),
    (PTZ, "ptz"),
    (EVENTS, "events"),
    (DEVICE_IO, "deviceio"),
    ("http://www.onvif.org/ver20/imaging/wsdl", "imaging"),
    ("http://www.onvif.org/ver10/recording/wsdl", "recording"),
    ("http://www.onvif.org/ver10/replay/wsdl", "replay"),
    ("http://www.onvif.org/ver20/analytics/wsdl", "analytics"),
];
/// Upper ends of what is counted of a device.
const PROFILES_AT_MOST: usize = 32;
const COUNTED_AT_MOST: usize = 500;
const SERVICES_AT_MOST: usize = 64;
/// A device whose clock is further off than this, about ten years, has no time a login could be made with.
const CLOCK_OFF_AT_MOST_DAYS: u64 = 3653;
const SOAP: &str = "http://www.w3.org/2003/05/soap-envelope";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub secure: bool,
    pub host: String,
    pub port: u16,
}

impl Target {
    /// The typed host and port, or the sentence that says what is wrong with them.
    pub fn parse(address: &str, port: Option<i64>) -> Result<Target, &'static str> {
        const NOT_ONE: &str = "Type the host name or IP address of the device, without a path.";
        let address = address.trim();
        let (secure, host) = match address.split_once("://") {
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => (true, rest),
            Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => (false, rest),
            Some(_) => return Err(NOT_ONE),
            None => (false, address),
        };
        let host = host.strip_suffix('/').unwrap_or(host);
        let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        if !host_ok(host) {
            return Err(NOT_ONE);
        }
        let port = match port {
            None => if secure { 443 } else { 80 },
            Some(p) => u16::try_from(p).ok().filter(|p| *p > 0).ok_or("The port is a number from 1 to 65535.")?,
        };
        Ok(Target { secure, host: host.to_string(), port })
    }
}

/// Where a service that the device names is asked: its path, and its port when it writes one (of the same kind of
/// address). Its host is never used.
fn service_at(address: &str, target: &Target) -> Option<(u16, String)> {
    let parts = split_url(address.split_whitespace().next()?)?;
    let scheme = if target.secure { "https" } else { "http" };
    if parts.scheme != "http" && parts.scheme != "https" {
        return None;
    }
    let port = parts.port.filter(|_| parts.scheme == scheme).unwrap_or(target.port);
    Some((port, if parts.path.is_empty() { "/".into() } else { parts.path }))
}

/// The address of a stream as it is asked: the typed host, the port the device writes or that of RTSP.
fn stream_at(address: &str, host: &str) -> Option<rtspcheck::Target> {
    let parts = split_url(address)?;
    (parts.scheme == "rtsp").then(|| rtspcheck::Target { secure: false, host: host.to_string(), port: parts.port.unwrap_or(554), path: parts.path })
}

// ---------- reading XML

fn parse(xml: &str) -> Option<Document<'_>> {
    Document::parse(xml.trim_start_matches('\u{feff}').trim()).ok()
}

fn elements<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.descendants().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

fn first<'a, 'i>(node: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    elements(node, name).next()
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name)
}

fn text(node: Node, name: &'static str) -> Option<String> {
    first(node, name).and_then(|n| n.text()).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

/// Whether an answer is a SOAP fault, and whether that fault says the login was not taken. Only a `Fault` of the
/// `Body` of the envelope is one.
fn fault_of(xml: &str) -> Option<bool> {
    let doc = parse(xml)?;
    let envelope = doc.root_element();
    if !envelope.has_tag_name((SOAP, "Envelope")) {
        return None;
    }
    let body = envelope.children().find(|n| n.has_tag_name((SOAP, "Body")))?;
    let fault = body.children().find(|n| n.has_tag_name((SOAP, "Fault")))?;
    let words: String = fault.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect::<String>().to_ascii_lowercase();
    Some(["notauthorized", "not authorized", "failedauthentication", "unauthorized"].iter().any(|w| words.contains(w)))
}

fn date_of(xml: &str) -> Option<DateTime<Utc>> {
    let doc = parse(xml)?;
    let utc = first(doc.root_element(), "UTCDateTime")?;
    let number = |name: &'static str| text(utc, name)?.parse::<u32>().ok();
    let date = NaiveDate::from_ymd_opt(i32::try_from(number("Year")?).ok()?, number("Month")?, number("Day")?)?;
    Some(date.and_hms_opt(number("Hour")?, number("Minute")?, number("Second")?.min(59))?.and_utc())
}

#[derive(Default, Debug, PartialEq)]
struct Info {
    make: String,
    model: String,
    firmware: String,
}

fn info_of(xml: &str) -> Option<Info> {
    let doc = parse(xml)?;
    let response = first(doc.root_element(), "GetDeviceInformationResponse")?;
    let of = |name: &'static str| named(&text(response, name).unwrap_or_default());
    Some(Info { make: of("Manufacturer"), model: of("Model"), firmware: of("FirmwareVersion") })
}

#[derive(Debug, PartialEq, Clone)]
struct Service {
    name: &'static str,
    version: String,
    address: String,
}

fn version_of(node: Node) -> Option<(u32, u32)> {
    let number = |name: &str| -> Option<u32> { child(node, name)?.text()?.trim().parse().ok() };
    Some((number("Major")?, number("Minor")?))
}

/// "21.12", "2.60", "22.06".
fn version_words(version: Option<(u32, u32)>) -> String {
    version.map(|(major, minor)| format!("{major}.{minor:02}")).unwrap_or_default()
}

fn services_of(xml: &str) -> Vec<Service> {
    let Some(doc) = parse(xml) else { return vec![] };
    let mut out: Vec<Service> = vec![];
    // Only the children of each are read: services inside services cost no more than services beside each other.
    for service in elements(doc.root_element(), "Service").take(SERVICES_AT_MOST) {
        let said = |name: &str| child(service, name).and_then(|n| n.text()).map(str::trim).unwrap_or("");
        let namespace = said("Namespace");
        let Some((_, name)) = SERVICES.iter().find(|(n, _)| *n == namespace) else { continue };
        if out.iter().all(|s| s.name != *name) {
            out.push(Service { name, version: version_words(child(service, "Version").and_then(version_of)), address: said("XAddr").to_string() });
        }
    }
    out
}

/// The services of a device that has no `GetServices`, and whether it says it offers pull points.
fn capabilities_of(xml: &str) -> (Vec<Service>, Option<bool>) {
    let Some(doc) = parse(xml) else { return (vec![], None) };
    let Some(all) = first(doc.root_element(), "Capabilities") else { return (vec![], None) };
    let mut out = vec![];
    for (element, name) in [("Device", "device"), ("Media", "media"), ("PTZ", "ptz"), ("Events", "events"), ("Imaging", "imaging"), ("DeviceIO", "deviceio"), ("Recording", "recording"), ("Replay", "replay")] {
        // "Media" and the like also appear deeper down, without an address of their own.
        let found = all.descendants().filter(|n| n.is_element() && n.tag_name().name() == element).find_map(|n| child(n, "XAddr").map(|a| (n, a.text().unwrap_or("").trim().to_string())));
        if let Some((node, address)) = found {
            let version = if name == "device" { elements(node, "SupportedVersions").filter_map(version_of).max() } else { None };
            out.push(Service { name, version: version_words(version), address });
        }
    }
    let pull = text(all, "WSPullPointSupport").map(|v| v.eq_ignore_ascii_case("true"));
    (out, pull)
}

#[derive(Default, Debug, PartialEq)]
struct Scopes {
    /// The declared profiles of those that are told: S, T, G, M.
    letters: Vec<&'static str>,
    hardware: String,
}

fn scopes_of(xml: &str) -> Scopes {
    let mut out = Scopes::default();
    let Some(doc) = parse(xml) else { return out };
    for item in elements(doc.root_element(), "ScopeItem").filter_map(|n| n.text()).map(str::trim) {
        let Some(rest) = item.strip_prefix("onvif://www.onvif.org/") else { continue };
        if let Some(profile) = rest.strip_prefix("Profile/") {
            let letter = match profile.trim_end_matches('/') {
                "Streaming" => "S",
                "T" => "T",
                "G" => "G",
                "M" => "M",
                _ => continue,
            };
            if !out.letters.contains(&letter) {
                out.letters.push(letter);
            }
        } else if let Some(hardware) = rest.strip_prefix("hardware/") {
            out.hardware = named(&hardware.replace("%20", " "));
        }
    }
    out
}

/// A bit rate limit from this on means none is set. [M] 2026-12-23, an AXIS camera answers the largest 32 bit number.
const NO_LIMIT_KBIT: u64 = 1_000_000;

#[derive(Default, Debug, PartialEq)]
struct Profile {
    token: String,
    name: String,
    /// None: the profile has no video encoder, or one of a codec Milestone's names have no word for.
    codec: Option<&'static str>,
    video: bool,
    source: String,
    width: Option<u32>,
    height: Option<u32>,
    fps: Option<f64>,
    /// Bits a second.
    bitrate: Option<u64>,
    ptz: bool,
    microphone: bool,
    speaker: bool,
    metadata: bool,
}

/// Profiles of Media 1 and Media 2: the second keeps the same things under `Configurations`, with shorter names.
fn profiles_of(xml: &str) -> Vec<Profile> {
    let Some(doc) = parse(xml) else { return vec![] };
    elements(doc.root_element(), "Profiles")
        .take(PROFILES_AT_MOST)
        .map(|profile| {
            let holder = child(profile, "Configurations").unwrap_or(profile);
            let of = |short: &str, long: &str| child(holder, short).or_else(|| child(holder, long));
            let encoder = of("VideoEncoder", "VideoEncoderConfiguration");
            let resolution = encoder.and_then(|e| child(e, "Resolution"));
            let rate = encoder.and_then(|e| child(e, "RateControl"));
            let codec = encoder.and_then(|e| text(e, "Encoding")).and_then(|e| match e.to_ascii_uppercase().as_str() {
                "H264" => Some("h264"),
                "H265" => Some("h265"),
                "JPEG" => Some("jpeg"),
                "MPEG4" | "MPV4-ES" => Some("mpeg4"),
                _ => None,
            });
            let output = of("AudioOutput", "AudioOutputConfiguration").or_else(|| child(profile, "Extension").and_then(|e| child(e, "AudioOutputConfiguration")));
            Profile {
                token: attribute(profile, "token").unwrap_or("").to_string(),
                name: named(child(profile, "Name").and_then(|n| n.text()).unwrap_or("")),
                codec,
                video: encoder.is_some(),
                source: of("VideoSource", "VideoSourceConfiguration").and_then(|s| text(s, "SourceToken")).unwrap_or_default(),
                width: resolution.and_then(|r| text(r, "Width")).and_then(|v| v.parse().ok()),
                height: resolution.and_then(|r| text(r, "Height")).and_then(|v| v.parse().ok()),
                fps: rate.and_then(|r| text(r, "FrameRateLimit").or_else(|| attribute(r, "FrameRateLimit").map(str::to_string))).and_then(|v| v.parse().ok()).filter(|f: &f64| f.is_finite()),
                bitrate: rate.and_then(|r| text(r, "BitrateLimit")).and_then(|v| v.parse::<u64>().ok()).filter(|kbit| *kbit < NO_LIMIT_KBIT).map(|kbit| kbit.saturating_mul(1000)),
                ptz: of("PTZ", "PTZConfiguration").is_some(),
                microphone: of("AudioEncoder", "AudioEncoderConfiguration").is_some() || of("AudioSource", "AudioSourceConfiguration").is_some(),
                speaker: output.is_some(),
                metadata: of("Metadata", "MetadataConfiguration").is_some(),
            }
        })
        .collect()
}

fn stream_uri_of(xml: &str) -> Option<String> {
    let doc = parse(xml)?;
    text(doc.root_element(), "Uri")
}

#[derive(Default, Debug, PartialEq)]
struct Ptz {
    nodes: usize,
    continuous: bool,
    absolute: bool,
    relative: bool,
    home: bool,
    presets: u32,
}

fn nodes_of(xml: &str) -> Ptz {
    let mut out = Ptz::default();
    let Some(doc) = parse(xml) else { return out };
    for node in elements(doc.root_element(), "PTZNode").take(PROFILES_AT_MOST) {
        out.nodes += 1;
        let has = |name: &'static str| first(node, name).is_some();
        out.continuous |= has("ContinuousPanTiltVelocitySpace");
        out.absolute |= has("AbsolutePanTiltPositionSpace") || has("AbsoluteZoomPositionSpace");
        out.relative |= has("RelativePanTiltTranslationSpace") || has("RelativeZoomTranslationSpace");
        out.home |= text(node, "HomeSupported").is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
        out.presets = out.presets.max(text(node, "MaximumNumberOfPresets").and_then(|v| v.parse().ok()).unwrap_or(0));
    }
    out
}

/// What the event service says of pull points. None: it says nothing of them.
fn pull_points_of(xml: &str) -> Option<bool> {
    let doc = parse(xml)?;
    let capabilities = first(doc.root_element(), "Capabilities")?;
    if attribute(capabilities, "MaxPullPoints").and_then(|v| v.parse::<u32>().ok()).is_some_and(|n| n > 0) {
        return Some(true);
    }
    attribute(capabilities, "WSPullPointSupport").map(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

fn topics_of(xml: &str) -> usize {
    let Some(doc) = parse(xml) else { return 0 };
    doc.descendants().filter(|n| n.is_element() && attribute(*n, "topic") == Some("true")).take(COUNTED_AT_MOST).count()
}

fn count_of(xml: &str, element: &'static str) -> usize {
    parse(xml).map_or(0, |doc| elements(doc.root_element(), element).take(COUNTED_AT_MOST).count())
}

// ---------- asking

/// Base64(SHA-1(nonce + created + password)), the `PasswordDigest` of WS-Security. SHA-1 is what the standard names.
fn password_digest(nonce: &[u8], created: &str, password: &str) -> String {
    let all = [nonce, created.as_bytes(), password.as_bytes()].concat();
    STANDARD.encode(ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &all).as_ref())
}

fn token_header(login: Login, nonce: &[u8], created: &str) -> String {
    format!(
        "<wsse:Security xmlns:wsse=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd\" xmlns:wsu=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd\"><wsse:UsernameToken><wsse:Username>{}</wsse:Username><wsse:Password Type=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest\">{}</wsse:Password><wsse:Nonce EncodingType=\"http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary\">{}</wsse:Nonce><wsu:Created>{}</wsu:Created></wsse:UsernameToken></wsse:Security>",
        xml_escape(login.user),
        password_digest(nonce, created, login.password),
        STANDARD.encode(nonce),
        xml_escape(created),
    )
}

fn envelope(header: &str, body: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\"><s:Header>{header}</s:Header><s:Body>{body}</s:Body></s:Envelope>")
}

/// An operation without anything to say but itself, or with `inside`.
fn operation(namespace: &str, name: &str, inside: &str) -> String {
    format!("<o:{name} xmlns:o=\"{namespace}\" xmlns:tt=\"http://www.onvif.org/ver10/schema\">{inside}</o:{name}>")
}

#[derive(Debug, PartialEq, Clone)]
enum Fail {
    /// No connection or no answer in time.
    Silent,
    /// The connection ended without an answer.
    Closed,
    /// The name is unknown or the secure connection failed.
    Unconnected(Fault),
    /// The login was not taken, or one is needed: with the challenges of a 401, without for a fault.
    Login(Option<Vec<String>>),
    /// Something else than an answer of SOAP, with its HTTP status.
    Other(u16),
    /// The device says it cannot do this.
    Fault,
}

/// Why a question has no answer, to follow "Not checked: ".
fn why(fail: &Fail) -> &'static str {
    match fail {
        Fail::Silent => "the device did not answer in time.",
        Fail::Login(_) => "the device did not take the login for this question.",
        _ => "the device did not answer this question.",
    }
}

fn not_checked(fail: &Fail) -> String {
    format!("Not checked: {}", why(fail))
}

enum How {
    Nothing,
    Digest(Auth),
    Token,
}

/// The digest challenge among the lines of a 401.
fn digest_of(lines: &[String]) -> Option<Challenge> {
    challenge(&lines.iter().map(String::as_str).collect::<Vec<_>>()).filter(|c| matches!(c, Challenge::Digest { .. }))
}

struct Device<'a> {
    target: &'a Target,
    login: Login<'a>,
    how: How,
    /// The device's clock less ours: the token is made with its time, so a wrong clock does not fail the check.
    ahead: TimeDelta,
    until: Instant,
    /// The time was asked and something that may be ONVIF answered.
    answered: bool,
    /// Some answer was a SOAP envelope.
    soap: bool,
    /// Its details came without the login, or did not come (with why): what the login is worth is told at the end.
    open: Option<Option<Fail>>,
    /// From here on a call that is refused is asked again with a login.
    later: bool,
    /// A call that needed the login succeeded with it.
    proven: bool,
    /// The login was refused at a later call: it is not sent again.
    refused: bool,
}

impl<'a> Device<'a> {
    fn new(target: &'a Target, login: Login<'a>, until: Instant) -> Device<'a> {
        Device { target, login, how: How::Nothing, ahead: TimeDelta::zero(), until, answered: false, soap: false, open: None, later: false, proven: false, refused: false }
    }

    async fn post(&self, port: u16, path: &str, envelope: &str, authorization: Option<&str>) -> Result<rtspcheck::Message, Fault> {
        let mut wire = Wire::open(&self.target.host, port, self.target.secure, self.until).await?;
        let mut head = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: OpenXClient\r\nContent-Type: application/soap+xml; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n",
            authority(&self.target.host, port),
            envelope.len()
        );
        if let Some(value) = authorization {
            head += &format!("Authorization: {value}\r\n");
        }
        head += "\r\n";
        wire.send(format!("{head}{envelope}").as_bytes()).await?;
        let mut message = wire.message(true).await?;
        if message.code() == Some(100) {
            message = wire.message(true).await?;
        }
        Ok(message)
    }

    /// One request with whatever login is in use. A redirect is not followed: it is no answer.
    async fn once(&mut self, (port, path): (u16, &str), body: &str) -> Result<String, Fail> {
        let header = match self.how {
            How::Token => {
                let created = Utc::now().checked_add_signed(self.ahead).unwrap_or_else(Utc::now).to_rfc3339_opts(SecondsFormat::Secs, true);
                token_header(self.login, uuid::Uuid::new_v4().as_bytes(), &created)
            }
            _ => String::new(),
        };
        let login = self.login;
        let authorization = match &mut self.how {
            How::Digest(auth) => auth.answer(login, "POST", path),
            _ => None,
        };
        let message = self.post(port, path, &envelope(&header, body), authorization.as_deref()).await.map_err(|fault| match fault {
            Fault::Silent => Fail::Silent,
            Fault::Closed => Fail::Closed,
            Fault::UnknownName | Fault::NotSecure => Fail::Unconnected(fault),
            Fault::TooMuch | Fault::Unreadable => Fail::Other(0),
        })?;
        let code = message.code().filter(|_| message.first.starts_with("HTTP/")).ok_or(Fail::Other(0))?;
        let text = String::from_utf8_lossy(&message.body).into_owned();
        let is_soap = parse(&text).is_some_and(|d| d.root_element().tag_name().name() == "Envelope");
        self.soap |= is_soap;
        if code == 401 {
            return Err(Fail::Login(Some(message.all("WWW-Authenticate").map(str::to_string).collect())));
        }
        match fault_of(&text) {
            Some(true) => Err(Fail::Login(None)),
            Some(false) => Err(Fail::Fault),
            None if code == 200 && is_soap => Ok(text),
            None => Err(Fail::Other(code)),
        }
    }

    /// One call of one service. A nonce that was only old is answered once with the new one. After the login step a
    /// refused call is asked again: with HTTP digest when the device challenges so, else with the user token.
    async fn call(&mut self, at: (u16, &str), body: &str) -> Result<String, Fail> {
        let (mut again, mut needed) = (true, false);
        loop {
            let said = self.once(at, body).await;
            let Err(Fail::Login(lines)) = &said else {
                self.proven |= needed && said.is_ok();
                return said;
            };
            let next = lines.as_deref().and_then(digest_of);
            let stale = matches!(next, Some(Challenge::Digest { stale: true, .. }));
            let (nothing, digest) = (matches!(self.how, How::Nothing), matches!(self.how, How::Digest(_)));
            let may = self.later && !self.login.user.is_empty();
            match next {
                Some(next) if digest && stale && again => (again, self.how) = (false, How::Digest(Auth::new(next))),
                Some(next) if !digest && may => (needed, self.how) = (true, How::Digest(Auth::new(next))),
                None if nothing && may => (needed, self.how) = (true, How::Token),
                _ => {
                    if self.later && !self.proven {
                        // No more tries: a device may lock the account.
                        (self.refused, self.later, self.how) = (true, false, How::Nothing);
                    }
                    return said;
                }
            }
        }
    }

    async fn ask(&mut self, service: (u16, &str), namespace: &str, name: &str, inside: &str) -> Result<String, Fail> {
        self.call(service, &operation(namespace, name, inside)).await
    }
}

enum SignIn {
    /// The forms of the login the device took, and its details.
    Taken(String, String),
    Refused,
    /// The login could not be tried to its end.
    Broke(Fail),
}

async fn sign_in(device: &mut Device<'_>, first_refusal: Option<Vec<String>>) -> SignIn {
    let about = operation(DEVICE, "GetDeviceInformation", "");
    let at = (device.target.port, DEVICE_PATH);
    let mut forms = vec![];
    let mut answer = None;
    let mut failed = vec![];
    let mut with_digest = false;
    if let Some(challenge) = first_refusal.as_deref().and_then(digest_of) {
        device.how = How::Digest(Auth::new(challenge));
        match device.call(at, &about).await {
            Ok(said) => {
                forms.push("HTTP digest");
                (answer, with_digest) = (Some(said), true);
            }
            Err(fail) => failed.push(fail),
        }
    }
    let kept = std::mem::replace(&mut device.how, How::Token);
    match device.call(at, &about).await {
        Ok(said) => {
            forms.push("user token (WS-Security)");
            answer = answer.or(Some(said));
        }
        Err(fail) => failed.push(fail),
    }
    // The digest is used when the device took it, else the token.
    if with_digest {
        device.how = kept;
    }
    if let Some(said) = answer {
        return SignIn::Taken(forms.join(" and "), said);
    }
    // Only a refusal says the login is wrong, and not when the other form got no answer at all.
    let refused = failed.iter().any(|f| matches!(f, Fail::Login(_)));
    match failed.into_iter().find(|f| !matches!(f, Fail::Login(_))) {
        Some(other) if !refused || matches!(other, Fail::Silent | Fail::Closed) => SignIn::Broke(other),
        _ => SignIn::Refused,
    }
}

/// "3 s", "5 min", "2 days": how far a clock is off.
fn apart(seconds: i64) -> String {
    match seconds.unsigned_abs() {
        s if s < 120 => format!("{s} s"),
        s if s < 7200 => format!("{} min", s / 60),
        s if s < 172_800 => format!("{} hours", s / 3600),
        s => format!("{} days", s / 86_400),
    }
}

fn clock_step(steps: &mut Steps, ahead: i64) {
    let way = if ahead < 0 { "behind" } else { "ahead of" };
    if ahead.unsigned_abs() <= 5 {
        steps.set("clock", State::Ok, "The clock of the device agrees with the clock of this computer.");
    } else {
        steps.hinted("clock", State::Warn, format!("The clock of the device is {} {way} the clock of this computer.", apart(ahead)), "A difference can make the login fail on devices that take only the user token.");
    }
}

#[derive(Default)]
struct Found {
    info: Info,
    version: String,
    services: Vec<Service>,
    scopes: Scopes,
    streams: Vec<Profile>,
    cameras: usize,
    microphone: bool,
    speaker: bool,
    metadata: bool,
    inputs: usize,
    outputs: usize,
    ptz_present: bool,
    ptz: Ptz,
    /// What the summary names as not checked.
    unchecked: Vec<&'static str>,
}

/// A step whose question got no answer: said at the step and named in the summary.
fn unchecked(steps: &mut Steps, found: &mut Found, key: &str, name: &'static str, fail: &Fail) {
    steps.set(key, State::Warn, not_checked(fail));
    found.unchecked.push(name);
}

fn count_words(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The answer of the route (guide, 5.11).
fn report(target: &Target, steps: &Steps, found: &Found) -> Value {
    let (state, bad) = steps.worst();
    let text = match bad {
        Some(bad) => bad.to_string(),
        None if !found.unchecked.is_empty() => format!("Not everything was checked on this ONVIF device: {}", found.unchecked.join(", ")),
        None => {
            let mut with = vec!["video"];
            with.extend(found.ptz_present.then_some("PTZ"));
            with.extend(found.services.iter().any(|s| s.name == "events").then_some("events"));
            with.extend((found.microphone || found.speaker).then_some("audio"));
            format!("ONVIF device ready for Milestone: {}", with.join(", "))
        }
    };
    let mut detail = vec![];
    let make = [found.info.make.as_str(), found.info.model.as_str()].join(" ").trim().to_string();
    if !make.is_empty() {
        detail.push(if found.info.firmware.is_empty() { make } else { format!("{make}, firmware {}", found.info.firmware) });
    }
    if !found.version.is_empty() {
        detail.push(format!("ONVIF {}", found.version));
    }
    if !found.scopes.letters.is_empty() {
        detail.push(format!("Profiles {}", found.scopes.letters.join(", ")));
    }
    if !found.streams.is_empty() {
        detail.push(count_words(found.streams.len(), "stream", "streams"));
    }
    if target.secure {
        detail.push("certificate not checked".to_string());
    }
    let ptz = &found.ptz;
    let complete = found.ptz_present && ptz.continuous;
    json!({
        "host": target.host, "port": target.port, "secure": target.secure,
        "summary": { "state": state, "text": text, "detail": detail.join(" · ") },
        "steps": steps.all(),
        "device": { "make": found.info.make, "model": found.info.model, "firmware": found.info.firmware },
        "version": found.version,
        "services": found.services.iter().map(|s| json!({ "name": s.name, "version": s.version })).collect::<Vec<_>>(),
        "profiles": (["S", "T", "G", "M"].iter().map(|l| json!({ "letter": l, "declared": found.scopes.letters.contains(l) })).collect::<Vec<_>>()),
        "streams": found.streams.iter().map(|p| json!({ "name": p.name, "codec": p.codec, "width": p.width, "height": p.height, "fps": p.fps, "bitrate": p.bitrate })).collect::<Vec<_>>(),
        "found": { "cameras": found.cameras, "microphones": u8::from(found.microphone), "speakers": u8::from(found.speaker), "metadata": u8::from(found.metadata), "inputs": found.inputs, "outputs": found.outputs },
        "ptz": { "present": found.ptz_present, "complete": complete, "continuous": ptz.continuous, "absolute": ptz.absolute, "relative": ptz.relative, "home": ptz.home, "presets": ptz.presets },
        "set": { "ptz": complete },
    })
}

/// The whole check of one device, never past `until`.
pub async fn check(target: &Target, login: Login<'_>, until: Instant) -> Value {
    let mut steps = Steps::new(&["reached", "clock", "login", "video", "ptz", "events", "audio", "io"]);
    let mut found = Found::default();
    let mut device = Device::new(target, login, until);
    run(&mut steps, &mut found, &mut device).await;
    settle(&mut steps, &mut found, &device);
    report(target, &steps, &found)
}

/// What only all the calls together say: whether it was ONVIF that answered, and what the login is worth.
fn settle(steps: &mut Steps, found: &mut Found, device: &Device<'_>) {
    let (host, port) = (&device.target.host, device.target.port);
    if device.answered {
        let certificate = if device.target.secure { "The certificate of the device was not checked." } else { "" };
        if device.soap {
            steps.hinted("reached", State::Ok, format!("The device answers ONVIF at {host} port {port}."), certificate);
        } else {
            steps.hinted("reached", State::Warn, format!("Something answers at {host} port {port}, but it is not known to be ONVIF."), certificate);
        }
    }
    let Some(details) = &device.open else { return };
    let typed = !device.login.user.is_empty();
    if device.proven {
        steps.set("login", State::Ok, "The device takes this user name and password.");
    } else if device.refused {
        let text = if typed { "The device refuses this user name and password." } else { "The device asks for a login and none was typed." };
        steps.set("login", State::Bad, text);
    } else if let Some(fail) = details {
        unchecked(steps, found, "login", "login", fail);
    } else if typed {
        steps.set("login", State::Ok, "The device asked for no login, so this user name and password were not tried.");
    } else {
        steps.set("login", State::Ok, "The device asked for no login.");
    }
}

async fn run(steps: &mut Steps, found: &mut Found, device: &mut Device<'_>) {
    let (target, login) = (device.target, device.login);
    let (host, port) = (&target.host, target.port);
    let at = (port, DEVICE_PATH);

    // 1. The time, which a device gives without a login.
    let time = device.ask(at, DEVICE, "GetSystemDateAndTime", "").await;
    let nothing = || format!("Nothing answers ONVIF at {host} port {port} from the OpenXClient computer.");
    let hint = if target.secure { "A secure address can also be added without a check." } else { "" };
    match &time {
        Err(Fail::Silent | Fail::Closed) => return steps.hinted("reached", State::Bad, nothing(), hint),
        Err(Fail::Unconnected(fault)) => return steps.hinted("reached", State::Bad, rtspcheck::not_connected(*fault, host, port).unwrap_or_else(nothing), hint),
        Err(Fail::Other(_)) => return steps.set("reached", State::Bad, format!("Something answers at {host} port {port}, but no ONVIF device service.")),
        _ => {}
    }
    device.answered = true;
    match time.map(|xml| date_of(&xml)) {
        Ok(Some(theirs)) => {
            let ahead = theirs - Utc::now();
            if ahead.num_days().unsigned_abs() > CLOCK_OFF_AT_MOST_DAYS {
                steps.hinted("clock", State::Warn, "The clock of the device is far off, so its time was not used.", "Set the clock of the device.");
            } else {
                device.ahead = ahead;
                clock_step(steps, ahead.num_seconds());
            }
        }
        Ok(None) => steps.set("clock", State::Na, "The device does not say its time."),
        Err(fail) => steps.set("clock", State::Na, not_checked(&fail)),
    }

    // 2. The login, on the details of the device.
    match device.ask(at, DEVICE, "GetDeviceInformation", "").await {
        Ok(xml) => {
            found.info = info_of(&xml).unwrap_or_default();
            device.open = Some(None);
        }
        Err(Fail::Login(_)) if login.user.is_empty() => return steps.set("login", State::Bad, "The device asks for a login and none was typed."),
        Err(Fail::Login(lines)) => match sign_in(device, lines).await {
            SignIn::Taken(forms, xml) => {
                found.info = info_of(&xml).unwrap_or_default();
                device.proven = true;
                steps.set("login", State::Ok, format!("The device takes this login: {forms}."));
            }
            SignIn::Refused => return steps.set("login", State::Bad, "The device refuses this user name and password."),
            SignIn::Broke(fail) => {
                crate::info!("device check login not finished host={host} port={port} {}", crate::log::kv("why", &format!("{fail:?}")));
                found.unchecked.extend(["login", "video", "PTZ", "events"]);
                return steps.set("login", State::Warn, "Not checked: the device stopped answering during the login.");
            }
        },
        Err(fail) => device.open = Some(Some(fail)),
    }
    device.later = true;

    // 3. and 4. The services and the declared profiles.
    let mut pull_points = None;
    // Why the services are not known: what is not named then is not thereby missing.
    let mut unknown = None;
    found.services = device.ask(at, DEVICE, "GetServices", "<o:IncludeCapability>false</o:IncludeCapability>").await.map(|xml| services_of(&xml)).unwrap_or_default();
    if found.services.is_empty() {
        match device.ask(at, DEVICE, "GetCapabilities", "<o:Category>All</o:Category>").await {
            Ok(xml) => (found.services, pull_points) = capabilities_of(&xml),
            Err(fail) => unknown = Some(fail),
        }
    }
    found.version = found.services.iter().find(|s| s.name == "device").map(|s| s.version.clone()).unwrap_or_default();
    found.scopes = device.ask(at, DEVICE, "GetScopes", "").await.map(|xml| scopes_of(&xml)).unwrap_or_default();
    if found.info.model.is_empty() {
        found.info.model = found.scopes.hardware.clone();
    }
    let services = found.services.clone();
    let of = |name: &str| services.iter().find(|s| s.name == name).and_then(|s| service_at(&s.address, target));

    // 5. to 7.
    video(device, steps, found, of("media2"), of("media"), unknown.as_ref()).await;
    ptz(device, steps, found, of("ptz"), unknown.as_ref()).await;
    events(device, steps, found, of("events"), pull_points, unknown.as_ref()).await;

    // 8. Inputs and outputs.
    let mut failed = unknown;
    let mut outputs = None;
    if let Some((port, path)) = of("deviceio") {
        match device.ask((port, &path), DEVICE_IO, "GetDigitalInputs", "").await {
            Ok(xml) => found.inputs = count_of(&xml, "DigitalInputs"),
            Err(fail) => failed = Some(fail),
        }
        outputs = device.ask((port, &path), DEVICE_IO, "GetRelayOutputs", "").await.ok().map(|xml| count_of(&xml, "RelayOutputs"));
    }
    match outputs {
        Some(n) => found.outputs = n,
        None => match device.ask(at, DEVICE, "GetRelayOutputs", "").await {
            Ok(xml) => found.outputs = count_of(&xml, "RelayOutputs"),
            Err(fail) => failed = Some(fail),
        },
    }
    match failed {
        Some(fail @ Fail::Silent) => unchecked(steps, found, "io", "inputs and outputs", &fail),
        // Inputs and outputs do not decide whether the device is ready: said at the step only.
        Some(fail) => steps.set("io", State::Na, not_checked(&fail)),
        None if found.inputs + found.outputs == 0 => steps.set("io", State::Na, "The device names no inputs or outputs."),
        None => steps.set("io", State::Ok, format!("{}, {}.", count_words(found.inputs, "input", "inputs"), count_words(found.outputs, "output", "outputs"))),
    }
}

/// The stream the device names. Over a secure address the password must not travel readable, and RTSP has no TLS here.
async fn stream_checked(stream: &rtspcheck::Target, login: Login<'_>, secure: bool, until: Instant) -> rtspcheck::Report {
    if secure {
        rtspcheck::check_protected(stream, login, until).await
    } else {
        rtspcheck::check(stream, login, false, until).await
    }
}

/// 5. The video profiles, and whether the first one's stream answers. And 7, sound.
async fn video(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, media2: Option<(u16, String)>, media: Option<(u16, String)>, unknown: Option<&Fail>) {
    let hint = if media2.is_none() { "Without the Media 2 service Milestone gets no H.265 through ONVIF." } else { "" };
    let mut profiles = vec![];
    let mut used = None;
    let mut failed = unknown.cloned();
    if let Some(service) = &media2 {
        match device.ask((service.0, &service.1), MEDIA2, "GetProfiles", "<o:Type>All</o:Type>").await {
            Ok(xml) => {
                profiles = profiles_of(&xml);
                used = Some((service.clone(), true));
            }
            Err(fail) => failed = Some(fail),
        }
    }
    if let (true, Some(service)) = (profiles.is_empty(), &media) {
        match device.ask((service.0, &service.1), MEDIA, "GetProfiles", "").await {
            Ok(xml) => {
                profiles = profiles_of(&xml);
                used = Some((service.clone(), false));
            }
            Err(fail) => failed = Some(fail),
        }
    }
    let Some((service, second)) = used else {
        return match failed {
            Some(fail) => {
                steps.set("audio", State::Na, not_checked(&fail));
                unchecked(steps, found, "video", "video", &fail);
            }
            None => {
                steps.set("audio", State::Na, "The device offers no audio.");
                steps.set("video", State::Bad, "The device names no media service.");
            }
        };
    };
    found.microphone = profiles.iter().any(|p| p.microphone);
    found.speaker = profiles.iter().any(|p| p.speaker);
    found.metadata = profiles.iter().any(|p| p.metadata);
    // Without Media 1, the profiles came from Media 2.
    match &media {
        Some(first_media) => audio(device, steps, found, first_media, false).await,
        None => audio(device, steps, found, &service, true).await,
    }
    profiles.retain(|p| p.video);
    found.cameras = profiles.iter().map(|p| p.source.as_str()).collect::<std::collections::HashSet<_>>().len();
    found.streams = profiles;
    let Some(token) = found.streams.first().map(|p| p.token.clone()) else { return steps.hinted("video", State::Bad, "The device offers no video stream.", hint) };
    let streams = count_words(found.streams.len(), "video stream", "video streams");

    let token = format!("<o:ProfileToken>{}</o:ProfileToken>", xml_escape(&token));
    let inside = if second {
        format!("<o:Protocol>RTSP</o:Protocol>{token}")
    } else {
        format!("<o:StreamSetup><tt:Stream>RTP-Unicast</tt:Stream><tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></o:StreamSetup>{token}")
    };
    let uri = match device.ask((service.0, &service.1), if second { MEDIA2 } else { MEDIA }, "GetStreamUri", &inside).await {
        Ok(xml) => stream_uri_of(&xml),
        Err(fail) => {
            found.unchecked.push("video");
            return steps.hinted("video", State::Warn, format!("{streams}. The first was not checked: {}", why(&fail)), hint);
        }
    };
    let Some(stream) = uri.and_then(|uri| stream_at(&uri, &device.target.host)) else {
        return steps.hinted("video", State::Warn, format!("{streams}, but the device gave no RTSP address for the first."), hint);
    };
    let answered = stream_checked(&stream, device.login, device.target.secure, device.until).await;
    if answered.unprotected {
        found.unchecked.push("video");
        return steps.hinted("video", State::Warn, format!("{streams}. The first was not checked: the device asks for the password unprotected over RTSP."), hint);
    }
    match answered.steps.worst() {
        // The time of the whole check ran out: that says nothing of the stream.
        (_, Some(_)) if Instant::now() >= device.until => {
            found.unchecked.push("video");
            steps.hinted("video", State::Warn, format!("{streams}. The first was not checked: {}", why(&Fail::Silent)), hint);
        }
        (_, Some(bad)) => steps.hinted("video", State::Bad, format!("The first video stream does not answer: {bad}"), hint),
        _ => steps.hinted("video", State::Ok, format!("{streams}, the first answers: {}.", rtspcheck::picture_words(&answered.video)), hint),
    }
}

/// Step 7, sound. The profiles of a device need not carry what it has, so what they lack is asked of the media service: its
/// audio sources and outputs, of Media 2 its configurations of them ([D] the WSDLs of both). A fault is "none".
async fn audio(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, (port, path): &(u16, String), second: bool) {
    let (namespace, [sources, outputs]) = if second {
        (MEDIA2, [("GetAudioSourceConfigurations", "Configurations"), ("GetAudioOutputConfigurations", "Configurations")])
    } else {
        (MEDIA, [("GetAudioSources", "AudioSources"), ("GetAudioOutputs", "AudioOutputs")])
    };
    let mut failed = None;
    for (has, (name, element)) in [(&mut found.microphone, sources), (&mut found.speaker, outputs)] {
        if *has {
            continue;
        }
        match device.ask((*port, path), namespace, name, "").await {
            Ok(xml) => *has = count_of(&xml, element) > 0,
            Err(Fail::Fault) => {}
            Err(fail) => failed = Some(fail),
        }
    }
    let had = match (found.microphone, found.speaker) {
        (true, true) => Some("The device has a microphone and a speaker."),
        (true, false) => Some("The device has a microphone."),
        (false, true) => Some("The device has a speaker."),
        (false, false) => None,
    };
    match (had, failed) {
        (Some(had), None) => steps.set("audio", State::Ok, had),
        (None, None) => steps.set("audio", State::Na, "The device offers no audio."),
        (None, Some(fail)) => unchecked(steps, found, "audio", "audio", &fail),
        (Some(had), Some(fail)) => {
            let other = if found.microphone { "speaker" } else { "microphone" };
            found.unchecked.push("audio");
            steps.set("audio", State::Warn, format!("{had} The {other} was not checked: {}", why(&fail)));
        }
    }
}

/// 6. PTZ: Milestone moves a camera by its continuous movement.
async fn ptz(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, service: Option<(u16, String)>, unknown: Option<&Fail>) {
    let Some((port, path)) = service else {
        return match unknown {
            Some(fail) => unchecked(steps, found, "ptz", "PTZ", fail),
            None => steps.set("ptz", State::Na, "The device has no PTZ."),
        };
    };
    let xml = match device.ask((port, &path), PTZ, "GetNodes", "").await {
        Ok(xml) => xml,
        Err(fail) => {
            found.ptz_present = true;
            found.unchecked.push("PTZ");
            return steps.hinted("ptz", State::Warn, not_checked(&fail), "The device names a PTZ service.");
        }
    };
    found.ptz = nodes_of(&xml);
    found.ptz_present = found.ptz.nodes > 0;
    if !found.ptz_present {
        return steps.set("ptz", State::Na, "The device has no PTZ.");
    }
    if found.ptz.continuous {
        let mut with = vec!["continuous movement".to_string()];
        with.extend(found.ptz.absolute.then(|| "absolute positions".to_string()));
        with.extend((found.ptz.presets > 0).then(|| format!("up to {} presets", found.ptz.presets)));
        steps.hinted("ptz", State::Ok, format!("PTZ with {}.", with.join(", ")), "Switch PTZ on in Milestone after adding the device.");
    } else if found.scopes.letters.contains(&"S") {
        steps.set("ptz", State::Bad, "Profile S asks a PTZ device for continuous move.");
    } else {
        steps.set("ptz", State::Warn, "The PTZ of the device has no continuous movement.");
    }
}

/// 7. Events: Milestone reads them by pull point.
async fn events(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, service: Option<(u16, String)>, mut pull: Option<bool>, unknown: Option<&Fail>) {
    const HINT: &str = "Milestone reads events by pull point.";
    let profile_s = found.scopes.letters.contains(&"S");
    let Some((port, path)) = service else {
        return match unknown {
            Some(fail) => unchecked(steps, found, "events", "events", fail),
            None if profile_s => steps.hinted("events", State::Warn, "Profile S asks for events by pull point, and the device names no event service.", HINT),
            None => steps.set("events", State::Na, "The device has no events."),
        };
    };
    let mut failed = None;
    match device.ask((port, &path), EVENTS, "GetServiceCapabilities", "").await {
        Ok(xml) => pull = pull_points_of(&xml).or(pull),
        Err(fail) => failed = Some(fail),
    }
    let topics = device.ask((port, &path), EVENTS, "GetEventProperties", "").await.map_or(0, |xml| topics_of(&xml));
    if pull == Some(true) {
        let kinds = if topics > 0 { format!(", {}", count_words(topics, "kind of event", "kinds of event")) } else { String::new() };
        steps.hinted("events", State::Ok, format!("Events by pull point{kinds}."), HINT);
    } else if let (None, Some(fail)) = (pull, &failed) {
        unchecked(steps, found, "events", "events", fail);
    } else if profile_s {
        steps.hinted("events", State::Warn, "Profile S asks for events by pull point, which the device does not say it offers.", HINT);
    } else {
        steps.hinted("events", State::Warn, "The device does not say it offers events by pull point.", HINT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtspcheck::fake::{device, digest_ok, rtsp};
    use crate::rtspcheck::WHOLE_WITHIN;

    fn answer(body: &str) -> String {
        // Other prefixes than the usual ones.
        format!("<?xml version=\"1.0\"?><env:Envelope xmlns:env=\"http://www.w3.org/2003/05/soap-envelope\" xmlns:a=\"urn:a\" xmlns:b=\"urn:b\"><env:Body>{body}</env:Body></env:Envelope>")
    }

    fn service(namespace: &str, address: &str) -> String {
        format!("<a:Service><a:Namespace>{namespace}</a:Namespace><a:XAddr>{address}</a:XAddr><a:Version><b:Major>21</b:Major><b:Minor>12</b:Minor></a:Version></a:Service>")
    }

    const SCOPES: &str = "<a:GetScopesResponse><a:Scopes><b:ScopeItem>onvif://www.onvif.org/Profile/Streaming</b:ScopeItem></a:Scopes><a:Scopes><b:ScopeItem>onvif://www.onvif.org/Profile/T</b:ScopeItem></a:Scopes><a:Scopes><b:ScopeItem>onvif://www.onvif.org/hardware/Model%20Seven</b:ScopeItem></a:Scopes></a:GetScopesResponse>";
    const PROFILES: &str = "<a:GetProfilesResponse><a:Profiles token=\"p&amp;1\"><a:Name>Main</a:Name><a:Configurations><a:VideoSource><b:SourceToken>v1</b:SourceToken></a:VideoSource><a:AudioEncoder/><a:VideoEncoder><b:Encoding>H265</b:Encoding><b:Resolution><b:Width>2560</b:Width><b:Height>1440</b:Height></b:Resolution><b:RateControl><b:FrameRateLimit>25</b:FrameRateLimit><b:BitrateLimit>4096</b:BitrateLimit></b:RateControl></a:VideoEncoder><a:PTZ/></a:Configurations></a:Profiles></a:GetProfilesResponse>";
    const NODES: &str = "<a:GetNodesResponse><a:PTZNode><b:SupportedPTZSpaces><b:AbsolutePanTiltPositionSpace/><b:ContinuousPanTiltVelocitySpace/></b:SupportedPTZSpaces><b:MaximumNumberOfPresets>64</b:MaximumNumberOfPresets><b:HomeSupported>true</b:HomeSupported></a:PTZNode></a:GetNodesResponse>";

    #[test]
    fn the_password_digest_is_that_of_the_example_of_onvif() {
        let nonce = STANDARD.decode("LKqI6G/AikKCQrN0zqZFlg==").unwrap();
        assert_eq!(password_digest(&nonce, "2010-09-16T07:50:45Z", "userpassword"), "tuOSpGlFlIXsozq4HFNeeGeFLEI=");
    }

    #[test]
    fn a_user_name_cannot_break_out_of_the_header() {
        let user = "a</wsse:Username><x y=\"&\">";
        let xml = envelope(&token_header(Login { user, password: "p" }, b"nonce", "2026-01-01T00:00:00Z"), &operation(DEVICE, "GetScopes", ""));
        let doc = parse(&xml).expect("well formed");
        assert_eq!(elements(doc.root_element(), "Username").map(|n| n.text().unwrap_or("")).collect::<Vec<_>>(), [user]);
        assert!(first(doc.root_element(), "x").is_none());
    }

    #[test]
    fn services_scopes_profiles_and_nodes_are_read_by_local_name() {
        let xml = answer(&format!("<a:GetServicesResponse>{}{}{}</a:GetServicesResponse>", service(DEVICE, "http://198.51.100.9/onvif/device_service"), service(MEDIA2, "http://198.51.100.9:8000/onvif/media2"), service("urn:own", "http://198.51.100.9/own")));
        let services = services_of(&xml);
        assert_eq!(services.iter().map(|s| (s.name, s.version.as_str())).collect::<Vec<_>>(), [("device", "21.12"), ("media2", "21.12")]);
        assert_eq!(version_words(Some((2, 60))), "2.60");
        assert_eq!(version_words(Some((22, 6))), "22.06");
        let scopes = scopes_of(&answer(SCOPES));
        assert_eq!((scopes.letters, scopes.hardware.as_str()), (vec!["S", "T"], "Model Seven"));
        let profiles = profiles_of(&answer(PROFILES));
        let p = &profiles[0];
        assert_eq!((p.token.as_str(), p.codec, p.width, p.height, p.fps, p.bitrate), ("p&1", Some("h265"), Some(2560), Some(1440), Some(25.0), Some(4_096_000)));
        assert!(p.ptz && p.microphone && !p.speaker && !p.metadata);
        let first_media = "<a:R><a:Profiles token=\"t\"><b:Name>old</b:Name><b:VideoEncoderConfiguration><b:Encoding>MPEG4</b:Encoding></b:VideoEncoderConfiguration><b:Extension><b:AudioOutputConfiguration/></b:Extension><b:MetadataConfiguration/></a:Profiles></a:R>";
        let old = &profiles_of(&answer(first_media))[0];
        assert_eq!((old.codec, old.speaker, old.metadata, old.microphone, old.ptz), (Some("mpeg4"), true, true, false, false));
        let ptz = nodes_of(&answer(NODES));
        assert_eq!(ptz, Ptz { nodes: 1, continuous: true, absolute: true, relative: false, home: true, presets: 64 });
        assert_eq!(pull_points_of(&answer("<a:Capabilities WSPullPointSupport=\"false\"/>")), Some(false));
        assert_eq!(pull_points_of(&answer("<a:Capabilities MaxPullPoints=\"4\"/>")), Some(true));
        assert_eq!(topics_of(&answer("<a:TopicSet><b:x b:topic=\"true\"><b:y topic=\"true\"/></b:x></a:TopicSet>")), 2);
    }

    #[test]
    fn the_time_of_the_device_is_read_and_a_difference_is_said() {
        let xml = answer("<a:R><a:SystemDateAndTime><b:UTCDateTime><b:Time><b:Hour>7</b:Hour><b:Minute>50</b:Minute><b:Second>45</b:Second></b:Time><b:Date><b:Year>2010</b:Year><b:Month>9</b:Month><b:Day>16</b:Day></b:Date></b:UTCDateTime></a:SystemDateAndTime></a:R>");
        assert_eq!(date_of(&xml).unwrap().to_rfc3339(), "2010-09-16T07:50:45+00:00");
        for (ahead, state, words) in [(5, State::Ok, "agrees"), (-600, State::Warn, "10 min behind"), (90, State::Warn, "90 s ahead of")] {
            let mut steps = Steps::new(&["clock"]);
            clock_step(&mut steps, ahead);
            assert!(steps.all()[0].state == state && steps.all()[0].text.contains(words), "{}", steps.all()[0].text);
        }
    }

    #[test]
    fn the_host_the_device_names_is_replaced_by_the_typed_one() {
        let target = Target::parse("192.0.2.7", Some(8080)).unwrap();
        assert_eq!(service_at("http://198.51.100.9/onvif/media", &target), Some((8080, "/onvif/media".into())));
        assert_eq!(service_at("http://198.51.100.9:8000/onvif/ptz?x=1 http://[::1]/a", &target), Some((8000, "/onvif/ptz?x=1".into())));
        // A port of an https address says nothing about plain HTTP.
        assert_eq!(service_at("https://198.51.100.9:8443/a", &target), Some((8080, "/a".into())));
        assert_eq!(service_at("ftp://198.51.100.9/a", &target), None);
        let stream = stream_at("rtsp://root:pw@198.51.100.9:8554/live?p=1", "192.0.2.7").unwrap();
        assert_eq!((stream.host.as_str(), stream.port, stream.path.as_str()), ("192.0.2.7", 8554, "/live?p=1"));
        assert!(stream_at("http://198.51.100.9/live", "192.0.2.7").is_none());
        assert_eq!(Target::parse("https://vms.example/", None).unwrap(), Target { secure: true, host: "vms.example".into(), port: 443 });
        for (address, port) in [("", None), ("192.0.2.7/path", None), ("a b", None), ("192.0.2.7", Some(0)), ("192.0.2.7", Some(70000)), ("rtsp://192.0.2.7", None)] {
            assert!(Target::parse(address, port).is_err(), "{address} {port:?}");
        }
    }

    /// An answer of HTTP that ends the connection.
    fn http(code: u16, headers: &str, body: &str) -> (Vec<u8>, bool) {
        (format!("HTTP/1.1 {code} X\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes(), true)
    }

    fn fault(words: &str) -> String {
        answer(&format!("<env:Fault><env:Code><env:Value>env:Sender</env:Value></env:Code><env:Reason><env:Text>{words}</env:Text></env:Reason></env:Fault>"))
    }

    const CHALLENGE: &str = "WWW-Authenticate: Digest realm=\"cam\", nonce=\"n\", qop=\"auth\"\r\n";

    /// Whether the request carries the user token of this login, its digest worked out here by itself.
    fn token_ok(request: &str, user: &str, password: &str) -> bool {
        let Some((_, xml)) = request.split_once("\r\n\r\n") else { return false };
        let Some(doc) = parse(xml) else { return false };
        let said = |name: &'static str| text(doc.root_element(), name).unwrap_or_default();
        let Ok(nonce) = STANDARD.decode(said("Nonce")) else { return false };
        let all = [nonce.as_slice(), said("Created").as_bytes(), password.as_bytes()].concat();
        said("Username") == user && said("Password") == STANDARD.encode(ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &all).as_ref())
    }

    /// The services Media 2, PTZ and events, at paths of their own.
    fn all_services() -> String {
        let all: String = [(MEDIA2, "media"), (PTZ, "ptz"), (EVENTS, "events")].iter().map(|(n, p)| service(n, &format!("http://198.51.100.9/{p}"))).collect();
        answer(&format!("<a:GetServicesResponse>{all}</a:GetServicesResponse>"))
    }

    async fn checked_at(port: u16, user: &str, password: &str, within: std::time::Duration) -> Value {
        let target = Target::parse("127.0.0.1", Some(i64::from(port))).unwrap();
        check(&target, Login { user, password }, Instant::now() + within).await
    }

    fn step<'a>(said: &'a Value, key: &str) -> (&'a str, &'a str) {
        let step = said["steps"].as_array().unwrap().iter().find(|s| s["key"] == key).unwrap();
        (step["state"].as_str().unwrap(), step["text"].as_str().unwrap())
    }

    #[tokio::test]
    async fn a_clock_far_off_is_said_and_not_used_and_the_token_is_verified() {
        let port = device(|request| {
            if request.contains("GetSystemDateAndTime") {
                let date = "<a:R><b:UTCDateTime><b:Time><b:Hour>23</b:Hour><b:Minute>59</b:Minute><b:Second>59</b:Second></b:Time><b:Date><b:Year>262000</b:Year><b:Month>12</b:Month><b:Day>31</b:Day></b:Date></b:UTCDateTime></a:R>";
                http(200, "", &answer(date))
            } else if token_ok(request, "root", "pw") {
                // A continue that was not asked for comes before the answer.
                let (said, close) = http(200, "", &answer("<a:GetDeviceInformationResponse/>"));
                ([b"HTTP/1.1 100 Continue\r\n\r\n".as_slice(), &said].concat(), close)
            } else {
                http(400, "", &fault("Sender not authorized"))
            }
        });
        let said = checked_at(port, "root", "pw", WHOLE_WITHIN).await;
        assert!(step(&said, "clock").0 == "warn" && step(&said, "clock").1.contains("far off"), "{said}");
        assert_eq!(step(&said, "login"), ("ok", "The device takes this login: user token (WS-Security)."), "{said}");
        let said = checked_at(port, "root", "wrong", WHOLE_WITHIN).await;
        assert_eq!(said["summary"]["text"], "The device refuses this user name and password.", "{said}");
    }

    #[test]
    fn only_so_many_services_are_read_and_only_their_own_children() {
        let others = service("urn:own", "http://198.51.100.9/own").repeat(SERVICES_AT_MOST);
        assert!(services_of(&answer(&format!("<a:R>{others}{}</a:R>", service(DEVICE, "http://198.51.100.9/d")))).is_empty());
        let deeper = format!("<a:R><a:Service><a:x><a:Namespace>{DEVICE}</a:Namespace></a:x></a:Service></a:R>");
        assert!(services_of(&answer(&deeper)).is_empty());
    }

    #[test]
    fn only_a_fault_of_the_body_of_the_envelope_is_a_fault() {
        assert_eq!(fault_of(&fault("no")), Some(false));
        assert_eq!(fault_of(&fault("Sender not authorized")), Some(true));
        assert_eq!(fault_of(&answer("<a:R><a:Fault>not authorized</a:Fault></a:R>")), None);
        assert_eq!(fault_of(&answer("<a:Fault>not authorized</a:Fault>")), None);
        assert_eq!(fault_of("<Envelope><Body><Fault>not authorized</Fault></Body></Envelope>"), None);
    }

    #[tokio::test]
    async fn what_was_not_answered_in_time_is_not_checked_and_not_said_to_be_missing() {
        let port = device(|request| {
            if request.contains("GetServices") {
                http(200, "", &all_services())
            } else if request.contains("GetProfiles") {
                std::thread::sleep(std::time::Duration::from_secs(4));
                http(200, "", &answer(PROFILES))
            } else {
                http(200, "", &answer(""))
            }
        });
        let said = checked_at(port, "", "", std::time::Duration::from_secs(2)).await;
        for key in ["video", "ptz", "events", "io"] {
            assert_eq!(step(&said, key), ("warn", "Not checked: the device did not answer in time."), "{key}: {said}");
        }
        assert_eq!(said["summary"]["state"], "warn", "{said}");
        assert_eq!(said["summary"]["text"], "Not everything was checked on this ONVIF device: video, PTZ, events, inputs and outputs");
    }

    #[tokio::test]
    async fn services_that_could_not_be_read_are_not_said_to_be_missing() {
        let port = device(|request| {
            if request.contains("GetServices") || request.contains("GetCapabilities") {
                http(400, "", &fault("no"))
            } else {
                http(200, "", &answer(""))
            }
        });
        let said = checked_at(port, "", "", WHOLE_WITHIN).await;
        for key in ["video", "ptz", "events"] {
            assert_eq!(step(&said, key), ("warn", "Not checked: the device did not answer this question."), "{key}: {said}");
        }
        assert!(said["summary"]["text"].as_str().unwrap().starts_with("Not everything was checked"), "{said}");
    }

    /// A device with one media service whose profile carries no sound; `sound` answers the questions about it.
    fn mute_device(namespace: &'static str, sound: impl Fn(&str) -> (Vec<u8>, bool) + Send + Sync + 'static) -> u16 {
        const MUTE: &str = "<a:GetProfilesResponse><a:Profiles token=\"t\"><a:Name>Main</a:Name></a:Profiles></a:GetProfilesResponse>";
        device(move |request| {
            if request.contains("GetServices") {
                http(200, "", &answer(&format!("<a:GetServicesResponse>{}</a:GetServicesResponse>", service(namespace, "http://198.51.100.9/media"))))
            } else if request.contains("GetProfiles") {
                http(200, "", &answer(MUTE))
            } else if request.contains("GetAudio") {
                sound(request)
            } else {
                http(200, "", &answer(""))
            }
        })
    }

    #[tokio::test]
    async fn sound_the_profiles_do_not_carry_is_asked_of_the_media_service() {
        for (namespace, sources, outputs, element) in [
            (MEDIA, "GetAudioSources", "GetAudioOutputs", ["AudioSources", "AudioOutputs"]),
            (MEDIA2, "GetAudioSourceConfigurations", "GetAudioOutputConfigurations", ["Configurations", "Configurations"]),
        ] {
            let port = mute_device(namespace, move |request| {
                let element = if request.contains(sources) {
                    element[0]
                } else if request.contains(outputs) {
                    element[1]
                } else {
                    return http(400, "", &fault("no"));
                };
                http(200, "", &answer(&format!("<a:R><a:{element} token=\"a\"/></a:R>")))
            });
            let said = checked_at(port, "", "", WHOLE_WITHIN).await;
            assert_eq!(step(&said, "audio"), ("ok", "The device has a microphone and a speaker."), "{said}");
            assert_eq!((&said["found"]["microphones"], &said["found"]["speakers"]), (&json!(1), &json!(1)), "{said}");
        }
        // A fault is a device that has none.
        let port = mute_device(MEDIA, |_| http(400, "", &fault("no")));
        let said = checked_at(port, "", "", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "audio"), ("na", "The device offers no audio."), "{said}");
    }

    #[tokio::test]
    async fn sound_that_was_not_answered_is_not_said_to_be_missing() {
        let port = mute_device(MEDIA, |_| {
            std::thread::sleep(std::time::Duration::from_secs(4));
            http(200, "", &answer(""))
        });
        let said = checked_at(port, "", "", std::time::Duration::from_secs(2)).await;
        assert_eq!(step(&said, "audio"), ("warn", "Not checked: the device did not answer in time."), "{said}");
        assert_eq!(said["found"]["microphones"], 0, "{said}");
    }

    #[tokio::test]
    async fn a_login_that_broke_off_is_not_said_to_be_refused() {
        let port = device(|request| {
            if request.contains("GetSystemDateAndTime") {
                http(200, "", &answer(""))
            } else if request.contains("UsernameToken") {
                http(500, "", "")
            } else {
                http(401, "", "")
            }
        });
        let said = checked_at(port, "root", "pw", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "login"), ("warn", "Not checked: the device stopped answering during the login."), "{said}");
        assert!(!said.to_string().contains("refuses"), "{said}");
    }

    #[tokio::test]
    async fn details_without_a_login_and_a_digest_for_the_profiles_try_the_password_there() {
        let tries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let counted = tries.clone();
        let port = device(move |request| {
            if request.contains("Authorization: Digest") {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            if request.contains("GetServices") {
                http(200, "", &all_services())
            } else if request.contains("GetProfiles") && !digest_ok(request, "root", "pw", "cam", "n") {
                http(401, CHALLENGE, "")
            } else if request.contains("GetProfiles") {
                http(200, "", &answer(PROFILES))
            } else {
                http(200, "", &answer(""))
            }
        });
        let said = checked_at(port, "root", "pw", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "login"), ("ok", "The device takes this user name and password."), "{said}");
        assert_eq!(said["found"]["cameras"], 1, "{said}");
        tries.store(0, std::sync::atomic::Ordering::SeqCst);
        let said = checked_at(port, "root", "wrong", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "login"), ("bad", "The device refuses this user name and password."), "{said}");
        assert_eq!(said["summary"]["text"], "The device refuses this user name and password.");
        assert_eq!(tries.load(std::sync::atomic::Ordering::SeqCst), 1, "a wrong password is not sent again");
        let said = checked_at(port, "", "", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "login"), ("bad", "The device asks for a login and none was typed."), "{said}");
    }

    #[tokio::test]
    async fn a_device_that_never_asks_for_a_login_is_said_so() {
        let port = device(|_| http(200, "", &answer("")));
        let said = checked_at(port, "root", "pw", WHOLE_WITHIN).await;
        assert_eq!(step(&said, "login"), ("ok", "The device asked for no login, so this user name and password were not tried."), "{said}");
    }

    #[tokio::test]
    async fn a_web_server_that_only_refuses_is_not_said_to_answer_onvif() {
        let port = device(|_| http(401, "", ""));
        for user in ["", "root"] {
            let said = checked_at(port, user, "", WHOLE_WITHIN).await;
            assert_eq!(step(&said, "reached"), ("warn", format!("Something answers at 127.0.0.1 port {port}, but it is not known to be ONVIF.").as_str()), "{said}");
        }
    }

    #[tokio::test]
    async fn the_stream_of_a_secure_device_is_not_given_the_password_readable() {
        let port = device(|request| {
            let said = if request.starts_with("OPTIONS") { rtsp(200, "", "") } else { rtsp(401, "WWW-Authenticate: Basic realm=\"cam\"\r\n", "") };
            (said, false)
        });
        let stream = stream_at(&format!("rtsp://198.51.100.9:{port}/s"), "127.0.0.1").unwrap();
        let login = Login { user: "root", password: "pw" };
        let until = Instant::now() + WHOLE_WITHIN;
        assert!(stream_checked(&stream, login, true, until).await.unprotected);
        assert!(!stream_checked(&stream, login, false, until).await.unprotected);
    }

    #[tokio::test]
    async fn a_whole_check_of_a_small_device_with_a_digest_login_ends_ready() {
        let stream_port = device(|request| {
            let said = if request.starts_with("OPTIONS") {
                rtsp(200, "Public: DESCRIBE\r\n", "")
            } else {
                rtsp(200, "", "m=video 0 RTP/AVP 26\r\n")
            };
            (said, false)
        });
        let http = move |request: &str| {
            let has = |what: &str| request.contains(what);
            let (code, body) = if has("GetSystemDateAndTime") {
                (200, answer("<a:GetSystemDateAndTimeResponse/>"))
            } else if !digest_ok(request, "root", "pw", "cam", "n") {
                (401, String::new())
            } else if has("GetDeviceInformation") {
                (200, answer("<a:GetDeviceInformationResponse><a:Manufacturer>Acme</a:Manufacturer><a:Model>Seven</a:Model><a:FirmwareVersion>1.0</a:FirmwareVersion></a:GetDeviceInformationResponse>"))
            } else if has("GetServices") {
                let all: String = [(DEVICE, "device_service"), (MEDIA2, "media"), (PTZ, "ptz"), (EVENTS, "events")].iter().map(|(n, p)| service(n, &format!("http://198.51.100.9/onvif/{p}"))).collect();
                (200, answer(&format!("<a:GetServicesResponse>{all}</a:GetServicesResponse>")))
            } else if has("GetScopes") {
                (200, answer(SCOPES))
            } else if has("GetProfiles") {
                (200, answer(PROFILES))
            } else if has("GetStreamUri") {
                assert!(has("p&amp;1"), "the token goes in as text");
                (200, answer(&format!("<a:R><a:Uri>rtsp://198.51.100.9:{stream_port}/s</a:Uri></a:R>")))
            } else if has("GetNodes") {
                (200, answer(NODES))
            } else if has("GetServiceCapabilities") {
                (200, answer("<a:Capabilities WSPullPointSupport=\"true\"/>"))
            } else {
                (400, answer("<env:Fault><env:Reason>no</env:Reason></env:Fault>"))
            };
            let challenge = if code == 401 { "WWW-Authenticate: Digest realm=\"cam\", nonce=\"n\", qop=\"auth\"\r\n" } else { "" };
            (format!("HTTP/1.1 {code} X\r\n{challenge}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes(), true)
        };
        let port = device(http);
        let target = Target::parse("127.0.0.1", Some(i64::from(port))).unwrap();
        let said = check(&target, Login { user: "root", password: "pw" }, Instant::now() + WHOLE_WITHIN).await;
        assert_eq!(said["summary"]["state"], "ok", "{said}");
        assert_eq!(said["summary"]["text"], "ONVIF device ready for Milestone: video, PTZ, events, audio");
        assert_eq!(said["summary"]["detail"], "Acme Seven, firmware 1.0 · ONVIF 21.12 · Profiles S, T · 1 stream");
        assert_eq!(said["set"]["ptz"], true);
        assert_eq!(said["found"], json!({ "cameras": 1, "microphones": 1, "speakers": 0, "metadata": 0, "inputs": 0, "outputs": 0 }));
        assert!(said["steps"].as_array().unwrap().iter().any(|s| s["key"] == "video" && s["text"].as_str().unwrap().contains("JPEG")), "{said}");

        // The same device refuses a login it does not know: nothing more is asked of it.
        let refusing = device(|request| {
            let (code, body) = if request.contains("GetSystemDateAndTime") { (200, answer("")) } else { (401, String::new()) };
            (format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes(), true)
        });
        let target = Target::parse("127.0.0.1", Some(i64::from(refusing))).unwrap();
        let said = check(&target, Login { user: "root", password: "no" }, Instant::now() + WHOLE_WITHIN).await;
        assert_eq!(said["summary"]["text"], "The device refuses this user name and password.", "{said}");
        assert_eq!(said["steps"][3]["state"], "na");
    }
}
