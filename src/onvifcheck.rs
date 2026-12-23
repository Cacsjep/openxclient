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

/// Whether an answer is a SOAP fault, and whether that fault says the login was not taken.
fn fault_of(xml: &str) -> Option<bool> {
    let doc = parse(xml)?;
    let fault = first(doc.root_element(), "Fault")?;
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
    Some((text(node, "Major")?.parse().ok()?, text(node, "Minor")?.parse().ok()?))
}

/// "21.12", "2.60", "22.06".
fn version_words(version: Option<(u32, u32)>) -> String {
    version.map(|(major, minor)| format!("{major}.{minor:02}")).unwrap_or_default()
}

fn services_of(xml: &str) -> Vec<Service> {
    let Some(doc) = parse(xml) else { return vec![] };
    let mut out: Vec<Service> = vec![];
    for service in elements(doc.root_element(), "Service") {
        let Some(namespace) = text(service, "Namespace") else { continue };
        let Some((_, name)) = SERVICES.iter().find(|(n, _)| *n == namespace) else { continue };
        if out.iter().all(|s| s.name != *name) {
            out.push(Service { name, version: version_words(child(service, "Version").and_then(version_of)), address: text(service, "XAddr").unwrap_or_default() });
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

#[derive(Debug, PartialEq)]
enum Fail {
    /// Nothing came: no connection or no answer in time.
    Silent,
    /// The login was not taken, or one is needed.
    Login(Option<Vec<String>>),
    /// Something else than an answer of SOAP, with its HTTP status.
    Other(u16),
    /// The device says it cannot do this.
    Fault,
}

enum How {
    Nothing,
    Digest(Auth),
    Token,
}

struct Device<'a> {
    target: &'a Target,
    login: Login<'a>,
    how: How,
    /// The device's clock less ours: the token is made with its time, so a wrong clock does not fail the check.
    ahead: TimeDelta,
    until: Instant,
}

impl Device<'_> {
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

    /// One call of one service, with whatever login is in use. A redirect is not followed: it is no answer.
    async fn call(&mut self, (port, path): (u16, &str), body: &str) -> Result<String, Fail> {
        let mut again = true;
        loop {
            let header = match self.how {
                How::Token => {
                    let created = (Utc::now() + self.ahead).to_rfc3339_opts(SecondsFormat::Secs, true);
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
                Fault::Silent | Fault::Closed => Fail::Silent,
                _ => Fail::Other(0),
            })?;
            let code = message.code().filter(|_| message.first.starts_with("HTTP/")).ok_or(Fail::Other(0))?;
            let text = String::from_utf8_lossy(&message.body).into_owned();
            if code == 401 {
                let lines: Vec<String> = message.all("WWW-Authenticate").map(str::to_string).collect();
                // A nonce that was only old is answered once with the new one.
                let next = challenge(&lines.iter().map(String::as_str).collect::<Vec<_>>());
                if again && matches!(self.how, How::Digest(_)) && matches!(next, Some(Challenge::Digest { stale: true, .. })) {
                    if let Some(next) = next {
                        (again, self.how) = (false, How::Digest(Auth::new(next)));
                        continue;
                    }
                }
                return Err(Fail::Login(Some(lines)));
            }
            return match fault_of(&text) {
                Some(true) => Err(Fail::Login(None)),
                Some(false) => Err(Fail::Fault),
                None if code == 200 && parse(&text).is_some_and(|d| d.root_element().tag_name().name() == "Envelope") => Ok(text),
                None => Err(Fail::Other(code)),
            };
        }
    }

    async fn ask(&mut self, service: (u16, &str), namespace: &str, name: &str, inside: &str) -> Result<String, Fail> {
        self.call(service, &operation(namespace, name, inside)).await
    }
}

/// Which forms of the login the device took. None: it took none.
async fn sign_in(device: &mut Device<'_>, first_refusal: Option<Vec<String>>) -> Option<(String, String)> {
    let about = operation(DEVICE, "GetDeviceInformation", "");
    let at = (device.target.port, DEVICE_PATH);
    let lines = first_refusal.unwrap_or_default();
    let digest = challenge(&lines.iter().map(String::as_str).collect::<Vec<_>>()).filter(|c| matches!(c, Challenge::Digest { .. }));
    let mut forms = vec![];
    let mut answer = None;
    let mut with_digest = false;
    if let Some(challenge) = digest {
        device.how = How::Digest(Auth::new(challenge));
        if let Ok(said) = device.call(at, &about).await {
            forms.push("HTTP digest");
            (answer, with_digest) = (Some(said), true);
        }
    }
    let kept = std::mem::replace(&mut device.how, How::Token);
    if let Ok(said) = device.call(at, &about).await {
        forms.push("user token (WS-Security)");
        answer = answer.or(Some(said));
    }
    // The digest is used when the device took it, else the token.
    if with_digest {
        device.how = kept;
    }
    answer.map(|said| (forms.join(" and "), said))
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
    if ahead.abs() <= 5 {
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
}

fn count_words(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The answer of the route (guide, 5.11).
fn report(target: &Target, steps: &Steps, found: &Found) -> Value {
    let (state, bad) = steps.worst();
    let text = match bad {
        Some(bad) => bad.to_string(),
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
    run(&mut steps, &mut found, target, login, until).await;
    report(target, &steps, &found)
}

async fn run(steps: &mut Steps, found: &mut Found, target: &Target, login: Login<'_>, until: Instant) {
    let (host, port) = (&target.host, target.port);
    let mut device = Device { target, login, how: How::Nothing, ahead: TimeDelta::zero(), until };
    let at = (port, DEVICE_PATH);

    // 1. The time, which a device gives without a login.
    let time = device.ask(at, DEVICE, "GetSystemDateAndTime", "").await;
    match &time {
        Err(Fail::Silent) => {
            let hint = if target.secure { "A secure address can also be added without a check." } else { "" };
            return steps.hinted("reached", State::Bad, format!("Nothing answers ONVIF at {host} port {port} from the OpenXClient computer."), hint);
        }
        Err(Fail::Other(_)) => return steps.set("reached", State::Bad, format!("Something answers at {host} port {port}, but no ONVIF device service.")),
        _ => {}
    }
    let certificate = if target.secure { "The certificate of the device was not checked." } else { "" };
    steps.hinted("reached", State::Ok, format!("The device answers ONVIF at {host} port {port}."), certificate);
    match time.ok().and_then(|xml| date_of(&xml)) {
        Some(theirs) => {
            device.ahead = theirs - Utc::now();
            clock_step(steps, device.ahead.num_seconds());
        }
        None => steps.set("clock", State::Na, "The device does not say its time."),
    }

    // 2. The login, on the details of the device.
    match device.ask(at, DEVICE, "GetDeviceInformation", "").await {
        Ok(xml) => {
            found.info = info_of(&xml).unwrap_or_default();
            steps.set("login", State::Ok, "The device gives its details without a login, so the login was not tried on them.");
            // A later call that asks for one gets the token.
            if !login.user.is_empty() {
                device.how = How::Token;
            }
        }
        Err(Fail::Login(_)) if login.user.is_empty() => return steps.set("login", State::Bad, "The device asks for a login and none was typed."),
        Err(Fail::Login(lines)) => match sign_in(&mut device, lines).await {
            Some((forms, xml)) => {
                found.info = info_of(&xml).unwrap_or_default();
                steps.set("login", State::Ok, format!("The device takes this login: {forms}."));
            }
            None => return steps.set("login", State::Bad, "The device refuses this user name and password."),
        },
        Err(_) => steps.set("login", State::Warn, "The device did not give its details."),
    }

    // 3. and 4. The services and the declared profiles.
    let mut pull_points = None;
    found.services = device.ask(at, DEVICE, "GetServices", "<o:IncludeCapability>false</o:IncludeCapability>").await.map(|xml| services_of(&xml)).unwrap_or_default();
    if found.services.is_empty() {
        if let Ok(xml) = device.ask(at, DEVICE, "GetCapabilities", "<o:Category>All</o:Category>").await {
            (found.services, pull_points) = capabilities_of(&xml);
        }
    }
    found.version = found.services.iter().find(|s| s.name == "device").map(|s| s.version.clone()).unwrap_or_default();
    found.scopes = device.ask(at, DEVICE, "GetScopes", "").await.map(|xml| scopes_of(&xml)).unwrap_or_default();
    if found.info.model.is_empty() {
        found.info.model = found.scopes.hardware.clone();
    }
    let services = found.services.clone();
    let of = |name: &str| services.iter().find(|s| s.name == name).and_then(|s| service_at(&s.address, target));

    video(&mut device, steps, found, of("media2"), of("media")).await;
    ptz(&mut device, steps, found, of("ptz")).await;
    events(&mut device, steps, found, of("events"), pull_points).await;

    // 7. Sound, from what the profiles hold.
    match (found.microphone, found.speaker) {
        (true, true) => steps.set("audio", State::Ok, "The device has a microphone and a speaker."),
        (true, false) => steps.set("audio", State::Ok, "The device has a microphone."),
        (false, true) => steps.set("audio", State::Ok, "The device has a speaker."),
        (false, false) => steps.set("audio", State::Na, "The device offers no audio."),
    }

    // 8. Inputs and outputs.
    let mut outputs = None;
    if let Some((port, path)) = of("deviceio") {
        found.inputs = device.ask((port, &path), DEVICE_IO, "GetDigitalInputs", "").await.map_or(0, |xml| count_of(&xml, "DigitalInputs"));
        outputs = device.ask((port, &path), DEVICE_IO, "GetRelayOutputs", "").await.ok().map(|xml| count_of(&xml, "RelayOutputs"));
    }
    found.outputs = match outputs {
        Some(n) => n,
        None => device.ask(at, DEVICE, "GetRelayOutputs", "").await.map_or(0, |xml| count_of(&xml, "RelayOutputs")),
    };
    if found.inputs + found.outputs == 0 {
        steps.set("io", State::Na, "The device names no inputs or outputs.");
    } else {
        steps.set("io", State::Ok, format!("{}, {}.", count_words(found.inputs, "input", "inputs"), count_words(found.outputs, "output", "outputs")));
    }
}

/// 5. The video profiles, and whether the first one's stream answers.
async fn video(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, media2: Option<(u16, String)>, media: Option<(u16, String)>) {
    let hint = if media2.is_none() { "Without the Media 2 service Milestone gets no H.265 through ONVIF." } else { "" };
    let mut profiles = vec![];
    let mut used = None;
    if let Some(service) = &media2 {
        if let Ok(xml) = device.ask((service.0, &service.1), MEDIA2, "GetProfiles", "<o:Type>All</o:Type>").await {
            profiles = profiles_of(&xml);
            used = Some((service.clone(), true));
        }
    }
    if let (true, Some(service)) = (profiles.is_empty(), &media) {
        if let Ok(xml) = device.ask((service.0, &service.1), MEDIA, "GetProfiles", "").await {
            profiles = profiles_of(&xml);
            used = Some((service.clone(), false));
        }
    }
    let Some((service, second)) = used else {
        let text = if media2.is_none() && media.is_none() { "The device names no media service." } else { "The device did not give its video profiles." };
        return steps.set("video", State::Bad, text);
    };
    found.microphone = profiles.iter().any(|p| p.microphone);
    found.speaker = profiles.iter().any(|p| p.speaker);
    found.metadata = profiles.iter().any(|p| p.metadata);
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
    let uri = device.ask((service.0, &service.1), if second { MEDIA2 } else { MEDIA }, "GetStreamUri", &inside).await.ok().and_then(|xml| stream_uri_of(&xml));
    let Some(stream) = uri.and_then(|uri| stream_at(&uri, &device.target.host)) else {
        return steps.hinted("video", State::Warn, format!("{streams}, but the device gave no RTSP address for the first."), hint);
    };
    let answered = rtspcheck::check(&stream, device.login, false, device.until).await;
    match answered.steps.worst() {
        (_, Some(bad)) => steps.hinted("video", State::Bad, format!("The first video stream does not answer: {bad}"), hint),
        _ => steps.hinted("video", State::Ok, format!("{streams}, the first answers: {}.", rtspcheck::picture_words(&answered.video)), hint),
    }
}

/// 6. PTZ: Milestone moves a camera by its continuous movement.
async fn ptz(device: &mut Device<'_>, steps: &mut Steps, found: &mut Found, service: Option<(u16, String)>) {
    let Some((port, path)) = service else { return steps.set("ptz", State::Na, "The device has no PTZ.") };
    let Ok(xml) = device.ask((port, &path), PTZ, "GetNodes", "").await else {
        found.ptz_present = true;
        return steps.set("ptz", State::Warn, "The device has a PTZ service, but did not describe it.");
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
async fn events(device: &mut Device<'_>, steps: &mut Steps, found: &Found, service: Option<(u16, String)>, mut pull: Option<bool>) {
    const HINT: &str = "Milestone reads events by pull point.";
    let profile_s = found.scopes.letters.contains(&"S");
    let Some((port, path)) = service else {
        return if profile_s {
            steps.hinted("events", State::Warn, "Profile S asks for events by pull point, and the device names no event service.", HINT)
        } else {
            steps.set("events", State::Na, "The device has no events.")
        };
    };
    if let Ok(xml) = device.ask((port, &path), EVENTS, "GetServiceCapabilities", "").await {
        pull = pull_points_of(&xml).or(pull);
    }
    let topics = device.ask((port, &path), EVENTS, "GetEventProperties", "").await.map_or(0, |xml| topics_of(&xml));
    if pull == Some(true) {
        let kinds = if topics > 0 { format!(", {}", count_words(topics, "kind of event", "kinds of event")) } else { String::new() };
        steps.hinted("events", State::Ok, format!("Events by pull point{kinds}."), HINT);
    } else if profile_s {
        steps.hinted("events", State::Warn, "Profile S asks for events by pull point, which the device does not say it offers.", HINT);
    } else {
        steps.hinted("events", State::Warn, "The device does not say it offers events by pull point.", HINT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtspcheck::fake::{device, rtsp};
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
            } else if !has("Authorization: Digest") {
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
