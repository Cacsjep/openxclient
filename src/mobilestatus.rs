//! How the mobile servers are, and who uses the mobile app now (`GET /api/status/mobile`, administrators only).
//!
//! A mobile server tells its status only to who signed in to it, on its own communication channel
//! (`<mobile server>/XProtectMobile/Communication`, 6.10): `Connect` with a Diffie-Hellman key exchange, `LogIn`
//! with the login encrypted by the shared key, then commands that each carry an answer to a challenge
//! (CHAP), `GetServerStatus` among them, and `Disconnect`. Ported from `tools\probe-mobile.ps1`, which follows
//! Milestone's web SDK.
//!
//! The service signs in with the service account (its stored login; a Windows account as `ActiveDirectory`),
//! only while somebody looks (a request in the last 90 s), and asks every 15 s; the mobile server ends a session
//! after 30 s without a command, so the session is kept between the readings. It signs out when nobody looks any
//! more, when the connection changes and at the stop of the service. Which mobile servers there are and where
//! they answer comes from Milestone (`servers::mobile_items`), read again every five minutes.
//!
//! What is kept: the last reading of each mobile server, for everybody, until the next one (or until it is gone
//! from Milestone's list), and the names of the cameras for five minutes. The password, the shared key, the
//! session id and the challenges never leave this module and are overwritten when the session goes.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::{Extension, Json};
use num_bigint::BigUint;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Notify;
use zeroize::Zeroizing;

use crate::api::{AppState, Me};

const WATCHED_FOR: Duration = Duration::from_secs(90);
const EVERY: Duration = Duration::from_secs(15);
const LIST_EVERY: Duration = Duration::from_secs(300);
const LIST_RETRY: Duration = Duration::from_secs(30);
const CAMERAS_EVERY: Duration = Duration::from_secs(300);
/// One command, its answer included. A sign-in is three of them.
const COMMAND_WITHIN: Duration = Duration::from_secs(8);
const ANSWER_AT_MOST: usize = 1024 * 1024;
pub const USERS_AT_MOST: usize = 500;
pub const CONNECTIONS_AT_MOST: usize = 2000;
const SERVERS_AT_MOST: usize = 32;
const NUM_CHALLENGES: &str = "100";
const PART: &str = "mobile";

/// The 2048-bit prime of Milestone's web SDK (Lib/security/DiffieHellman.js), generator 2.
const PRIME: &str = "87A8E61DB4B6663CFFBBD19C651959998CEEF608660DD0F25D2CEED4435E3B00E00DF8F1D61957D4FAF7DF4561B2AA3016C3D91134096FAA3BF4296D830E9A7C209E0C6497517ABD5A8A9D306BCF67ED91F9E6725B4758C022E0B1EF4275BF7B6C5BFC11D45F9088B941F54EB1E59BB8BC39A0BF12307F5C4FDB70C581B23F76B63ACAE1CAA6B7902D52526735488A0EF13C6D9A51BFA4AB3AD8347796524D8EF6A167B5A41825D967E144E5140564251CCACB83E6B486F6B3CA3F7971506026C0B857F689962856DED4010ABD0BE621C3A3960A54E710C375F26375D7014103A4B54330C198AF126116D2276E11715F693877FAD7EF09CADB094AE91E1A1597";
static P: LazyLock<BigUint> = LazyLock::new(|| BigUint::parse_bytes(PRIME.as_bytes(), 16).unwrap_or_default());

// ---------- the key exchange and the encryption of the SDK

fn random(bytes: &mut [u8]) -> Result<(), String> {
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(bytes).map_err(|_| "No random numbers could be had.".to_string())
}

/// A positive number as the SDK writes it: little-endian bytes and a 0 byte, in base64.
fn sdk_number(n: &BigUint) -> String {
    use base64::Engine;
    let mut b = n.to_bytes_le();
    b.push(0);
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// Our public key g^x mod p for the private exponent `x` (160 bits, as `randBigInt(160, 0)` of the SDK).
fn public_key(x: &BigUint) -> String {
    sdk_number(&BigUint::from(2u8).modpow(x, &P))
}

/// The shared key: the hex (small letters) of the little-endian bytes of y^x mod p, y the server's key.
fn shared_key(server: &str, x: &BigUint) -> Result<Zeroizing<String>, String> {
    use base64::Engine;
    let b = Zeroizing::new(base64::engine::general_purpose::STANDARD.decode(server.trim()).map_err(|_| "The mobile server's key is not readable.".to_string())?);
    let y = BigUint::from_bytes_le(&b);
    if y < BigUint::from(2u8) || y >= *P {
        return Err("The mobile server's key is not one of this exchange.".into());
    }
    let shared = Zeroizing::new(y.modpow(x, &P).to_bytes_le());
    let mut hex = Zeroizing::new(String::with_capacity(shared.len() * 2));
    for byte in shared.iter() {
        hex.push_str(&format!("{byte:02x}"));
    }
    if hex.len() < 96 {
        return Err("The shared key of the mobile server is too short.".into());
    }
    Ok(hex)
}

fn hex_bytes(hex: &[u8]) -> Zeroizing<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
    Zeroizing::new(hex.as_chunks::<2>().0.iter().map(|[a, b]| (digit(*a) << 4) | digit(*b)).collect())
}

/// `encodeString` of the SDK: AES-256-CBC, the IV the hex characters 0 to 31 of the shared key, the key 32 to 95,
/// ISO 10126 padding (random bytes, the last one the length of the padding), base64. `filler` makes the random bytes.
fn encrypt(plain: &[u8], shared: &str, filler: impl Fn(&mut [u8]) -> Result<(), String>) -> Result<String, String> {
    use aes::cipher::{BlockModeEncrypt, KeyIvInit};
    use base64::Engine;
    let hex = shared.as_bytes();
    if hex.len() < 96 {
        return Err("The shared key of the mobile server is too short.".into());
    }
    let (iv, key) = (hex_bytes(&hex[..32]), hex_bytes(&hex[32..96]));
    let pad = 16 - plain.len() % 16;
    // Room for the padding from the start: a vector that grows would leave a copy of the password behind.
    let mut buf = Zeroizing::new(Vec::with_capacity(plain.len() + 16));
    buf.extend_from_slice(plain);
    let start = buf.len();
    buf.resize(start + pad, 0);
    filler(&mut buf[start..start + pad - 1])?;
    buf[start + pad - 1] = pad as u8;
    let mut cbc = cbc::Encryptor::<aes::Aes256>::new_from_slices(&key, &iv).map_err(|_| "The shared key of the mobile server is not usable.".to_string())?;
    for chunk in buf.as_chunks_mut::<16>().0 {
        cbc.encrypt_block(chunk.into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(&*buf))
}

/// `CHAP.calculate` of the SDK: base64 of SHA-512 over challenge and shared key in capitals.
fn chap(challenge: &str, shared: &str) -> String {
    use base64::Engine;
    let both = Zeroizing::new(format!("{challenge}{shared}").to_uppercase());
    base64::engine::general_purpose::STANDARD.encode(ring::digest::digest(&ring::digest::SHA512, both.as_bytes()))
}

// ---------- commands

/// The words of Milestone's error codes on this channel, as the web SDK names them.
fn code_word(code: &str) -> Option<&'static str> {
    Some(match code.trim() {
        "12" => "WrongID",
        "13" => "MissingInputParameter",
        "14" => "WrongInputParameter",
        "15" => "InvalidCredentials",
        "16" => "IncorrectPublicKey",
        "17" => "SurveillanceServerDown",
        "18" => "InvalidLicense",
        "19" => "SecurityError",
        "23" => "NotAllowedInThisState",
        "24" => "FeatureIsDisabled",
        "25" => "InsufficientUserRights",
        "26" => "TooManySessions",
        "34" => "SecondStepAuthenticationRequired",
        "51" => "ChallengesLimitReached",
        "60" => "ChangePassword",
        "61" => "AccountLockedOut",
        _ => return None,
    })
}

#[derive(Debug, Default)]
struct Answer {
    ok: bool,
    code: String,
    said: String,
    out: Vec<(String, Zeroizing<String>)>,
    /// The response as it came, for `GetServerStatus`.
    text: String,
}

impl Answer {
    fn param(&self, name: &str) -> Option<&str> {
        self.out.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    /// Why a command was refused, in a sentence.
    fn why(&self, what: &str) -> String {
        let word = code_word(&self.code).map(|w| format!(" ({w})")).unwrap_or_default();
        let said = crate::log::scrub(self.said.trim()).to_string();
        let said = if said.is_empty() { String::new() } else { format!(": {}", crate::models::cut(&said, 300)) };
        format!("The mobile server refused {what}{word}{said}")
    }
}

fn xml_text(text: &str) -> String {
    crate::recorders::xml_escape(text)
}

/// One command as `ConnectionRequest.generateData` of the SDK writes it.
fn request(connection: Option<&str>, sequence: u64, name: &str, params: &[(&str, &str)]) -> Zeroizing<String> {
    let mut p = Zeroizing::new(String::new());
    for (k, v) in params {
        p.push_str(&format!("<Param Name=\"{k}\" Value=\"{}\" />", xml_text(v)));
    }
    let id = connection.map(|c| format!("<ConnectionId>{}</ConnectionId>", xml_text(c))).unwrap_or_default();
    Zeroizing::new(format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><Communication xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">{id}<Command SequenceId=\"{sequence}\"><Type>Request</Type><Name>{name}</Name><InputParams>{}</InputParams></Command></Communication>\r\n\r\n", p.as_str()))
}

/// The answer: the last part that is no `Processing` message. Parts end with an empty line.
fn answer_of(text: &str) -> Result<Answer, String> {
    let mut found = None;
    for part in text.split("\r\n\r\n").map(str::trim).filter(|p| !p.is_empty()) {
        let doc = roxmltree::Document::parse(part).map_err(|_| "The mobile server answered with something that is not its XML.".to_string())?;
        let Some(command) = doc.root_element().children().find(|n| n.has_tag_name("Command")) else { continue };
        let child = |name: &str| command.children().find(|n| n.has_tag_name(name)).and_then(|n| n.text()).unwrap_or("").trim().to_string();
        if child("Type").eq_ignore_ascii_case("Processing") {
            continue;
        }
        let out = command.children().filter(|n| n.has_tag_name("OutputParams")).flat_map(|o| o.children().filter(|n| n.has_tag_name("Param"))).map(|n| (n.attribute("Name").unwrap_or("").to_string(), Zeroizing::new(n.attribute("Value").unwrap_or("").to_string()))).collect();
        found = Some(Answer { ok: child("Result").eq_ignore_ascii_case("OK"), code: child("ErrorCode"), said: child("ErrorString"), out, text: part.to_string() });
    }
    found.ok_or_else(|| "The mobile server's answer held no response.".to_string())
}

/// The client for the mobile servers: one that checks the certificate and one that does not, as the connection
/// to the management server says (5.6). No redirect is followed: the login goes to the address Milestone names only.
fn http(accept_untrusted: bool) -> Result<reqwest::Client, String> {
    static KEPT: LazyLock<Mutex<[Option<reqwest::Client>; 2]>> = LazyLock::new(|| Mutex::new([None, None]));
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = &kept[usize::from(accept_untrusted)] {
        return Ok(c.clone());
    }
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(accept_untrusted)
        .danger_accept_invalid_hostnames(accept_untrusted)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(COMMAND_WITHIN)
        .connect_timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| format!("Could not set up the connection: {e}"))?;
    kept[usize::from(accept_untrusted)] = Some(client.clone());
    Ok(client)
}

async fn post(http: &reqwest::Client, url: &str, body: &str) -> Result<String, String> {
    let sent = http.post(url).header("Content-Type", "text/xml; charset=utf-8").body(body.to_string()).send();
    let mut response = tokio::time::timeout(COMMAND_WITHIN, sent).await.map_err(|_| "The mobile server did not answer in time.".to_string())?.map_err(|e| if e.is_timeout() { "The mobile server did not answer in time.".to_string() } else if e.is_connect() { "The mobile server does not answer: no connection.".to_string() } else { "The mobile server does not answer.".to_string() })?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("The mobile server answered with HTTP {status}."));
    }
    let mut got: Vec<u8> = vec![];
    loop {
        match tokio::time::timeout(COMMAND_WITHIN, response.chunk()).await {
            Ok(Ok(Some(c))) if got.len().saturating_add(c.len()) <= ANSWER_AT_MOST => got.extend_from_slice(&c),
            Ok(Ok(Some(_))) => return Err("The mobile server's answer is larger than 1 MiB.".into()),
            Ok(Ok(None)) => break,
            _ => return Err("The mobile server's answer broke off.".into()),
        }
    }
    String::from_utf8(got).map_err(|_| "The mobile server's answer is not readable.".into())
}

/// A session at one mobile server. Dropped, its secrets are overwritten.
struct Session {
    url: String,
    id: Zeroizing<String>,
    shared: Zeroizing<String>,
    chap: bool,
    challenges: VecDeque<Zeroizing<String>>,
    sequence: u64,
}

impl Session {
    async fn send(&mut self, http: &reqwest::Client, name: &str, params: &[(&str, &str)]) -> Result<Answer, String> {
        let mut all: Vec<(&str, &str)> = params.to_vec();
        let challenge = if self.chap { self.challenges.pop_front() } else { None };
        if self.chap && challenge.is_none() && name != "LogIn" {
            return Err("The mobile server handed out no more challenges.".into());
        }
        let answer_to = challenge.as_ref().map(|c| Zeroizing::new(chap(c, &self.shared)));
        if let (Some(c), Some(a)) = (&challenge, &answer_to) {
            all.push(("Challenge", c.as_str()));
            all.push(("ChalAnswer", a.as_str()));
        }
        self.sequence = self.sequence.saturating_add(1);
        let body = request(Some(&self.id), self.sequence, name, &all);
        let answer = answer_of(&post(http, &self.url, &body).await?)?;
        self.take_challenges(&answer);
        Ok(answer)
    }

    fn take_challenges(&mut self, answer: &Answer) {
        for (k, v) in &answer.out {
            if k == "Challenge" && self.challenges.len() < 1000 {
                self.challenges.push_back(v.clone());
            }
        }
    }
}

/// `Connect` and `LogIn` with the login given.
async fn sign_in(http: &reqwest::Client, url: &str, user: &str, password: &str, windows: bool) -> Result<Session, String> {
    let mut secret = Zeroizing::new([0u8; 20]);
    random(&mut secret[..])?;
    let x = BigUint::from_bytes_le(&secret[..]);
    let connect = [("PublicKey", public_key(&x)), ("PrimeLength", "2048".into()), ("EncryptionPadding", "ISO10126".into()), ("ProcessingMessage", "No".into())];
    let params: Vec<(&str, &str)> = connect.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let answer = answer_of(&post(http, url, &request(None, 1, "Connect", &params)).await?)?;
    if !answer.ok {
        return Err(answer.why("the connection"));
    }
    let id = answer.param("ConnectionId").filter(|i| !i.trim().is_empty()).ok_or("The mobile server answered without a session.")?;
    let server = answer.param("PublicKey").filter(|k| !k.trim().is_empty()).ok_or("The mobile server does not encrypt its sign-in, so the service does not send it a password.")?;
    let shared = shared_key(server, &x)?;
    let chap = answer.param("SecurityEnabled") == Some("Yes") && answer.param("CHAPSupported") == Some("Yes");
    let mut session = Session { url: url.to_string(), id: Zeroizing::new(id.to_string()), shared, chap, challenges: VecDeque::new(), sequence: 1 };
    let fill = |b: &mut [u8]| random(b);
    let (name, word) = (Zeroizing::new(encrypt(user.as_bytes(), &session.shared, fill)?), Zeroizing::new(encrypt(password.as_bytes(), &session.shared, fill)?));
    let mut login = vec![("Username", name.as_str()), ("Password", word.as_str()), ("LoginType", if windows { "ActiveDirectory" } else { "Basic" })];
    if chap {
        login.push(("NumChallenges", NUM_CHALLENGES));
    }
    login.extend([("SupportsResampling", "Yes"), ("SupportsExtendedResamplingFactor", "Yes"), ("ClientType", "WebClient")]);
    let answer = session.send(http, "LogIn", &login).await?;
    if !answer.ok {
        let mut why = answer.why("the login of the service account");
        for secret in [password, user].into_iter().filter(|s| s.len() >= 3) {
            why = why.replace(secret, "***");
        }
        // Ended at once: it is not signed in, and a Disconnect would need a challenge.
        return Err(why);
    }
    Ok(session)
}

async fn sign_out(http: &reqwest::Client, mut session: Session) -> bool {
    session.send(http, "Disconnect", &[]).await.is_ok_and(|a| a.ok)
}

// ---------- what GetServerStatus says

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// Live, Playback, Upload [D].
    pub kind: Option<String>,
    /// Transcoded, fMP4 [D].
    pub stream: Option<String>,
    /// Video, Audio [D].
    pub data: Option<String>,
    pub camera_id: Option<String>,
    pub camera: Option<String>,
    /// Bytes a second, from `BandWidthDecimalKb` / `BandWidthKb`, kilobytes of 1024 bytes [D].
    pub bytes_in: Option<u64>,
    pub bytes_out: Option<u64>,
    pub fps: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct User {
    #[serde(skip)]
    pub id: String,
    pub name: Option<String>,
    pub state: Option<String>,
    pub connections: Vec<Connection>,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub version: Option<String>,
    pub up_since: Option<String>,
    pub cpu: Option<f64>,
    pub threads: Option<u64>,
    pub hw_accelerated: Option<u64>,
    pub users: Vec<User>,
    /// More users or connections than are kept were named.
    pub cut: bool,
}

/// A value of a node: its attribute, else the text of a child element of that name, either in any case.
fn value_of(node: roxmltree::Node, name: &str) -> Option<String> {
    let attribute = node.attributes().find(|a| a.name().eq_ignore_ascii_case(name)).map(|a| a.value().to_string());
    attribute.or_else(|| node.children().find(|c| c.is_element() && c.tag_name().name().eq_ignore_ascii_case(name)).and_then(|c| c.text()).map(str::to_string)).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn child_of<'a, 'i>(node: roxmltree::Node<'a, 'i>, name: &str) -> Option<roxmltree::Node<'a, 'i>> {
    node.children().find(|c| c.is_element() && c.tag_name().name().eq_ignore_ascii_case(name))
}

fn number(v: Option<String>) -> Option<f64> {
    v.and_then(|v| v.replace(',', ".").parse::<f64>().ok()).filter(|n| n.is_finite() && *n >= 0.0)
}

/// Kilobytes of 1024 bytes a second (`BandWidthDecimalKb`, else the whole `BandWidthKb`) of an `InBand` / `OutBand` as bytes a
/// second [D]: the mobile server reckons bytes written ÷ seconds ÷ 1024, and the Management Client shows it as "kB/s".
fn band(connection: roxmltree::Node, name: &str) -> Option<u64> {
    let node = child_of(connection, name)?;
    let kb = number(value_of(node, "BandWidthDecimalKb")).or_else(|| number(value_of(node, "BandWidthKb"))).or_else(|| number(node.text().map(str::to_string)))?;
    Some((kb * 1024.0).min(1e15) as u64)
}

fn fps_of(node: roxmltree::Node) -> Option<f64> {
    number(value_of(node, "FpsTousends")).map(|f| f / 1000.0)
}

/// `ServerStatus` out of the answer, wherever it stands. Lenient: what is missing is left out, nothing fails.
pub fn parse_status(text: &str) -> Result<ServerStatus, String> {
    let doc = roxmltree::Document::parse(text).map_err(|_| "The mobile server's status is not readable.".to_string())?;
    let status = doc.descendants().find(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("ServerStatus")).ok_or("The mobile server's answer held no status.")?;
    let version = child_of(status, "ServerVersion").and_then(|v| value_of(v, "VersionString").or_else(|| Some([value_of(v, "Major")?, value_of(v, "Minor")?].join("."))));
    let up_since = value_of(status, "UpSince").and_then(|v| v.parse::<i64>().ok()).filter(|ms| *ms > 0).map(crate::models::moment).filter(|m| !m.is_empty());
    let mut out = ServerStatus {
        version: version.map(|v| crate::models::cut(&v, 100)),
        up_since,
        cpu: number(value_of(status, "CpuUsage")),
        threads: number(value_of(status, "ThreadsCount")).map(|n| n as u64),
        hw_accelerated: number(value_of(status, "HwAcceleratedCount")).map(|n| n as u64),
        ..Default::default()
    };
    let text = |v: Option<String>| v.map(|v| crate::models::cut(&v, 200));
    let mut connections = 0usize;
    for u in child_of(status, "MobileUsers").into_iter().flat_map(|m| m.children().filter(|c| c.is_element())) {
        if out.users.len() >= USERS_AT_MOST {
            out.cut = true;
            break;
        }
        let mut user = User { id: value_of(u, "Id").unwrap_or_default().to_lowercase(), name: text(value_of(u, "Name")), state: text(value_of(u, "State")), ..Default::default() };
        for c in child_of(u, "Connections").into_iter().flat_map(|m| m.children().filter(|c| c.is_element())) {
            if connections >= CONNECTIONS_AT_MOST {
                out.cut = true;
                break;
            }
            connections += 1;
            let fps = child_of(c, "OutBand").and_then(fps_of).or_else(|| child_of(c, "InBand").and_then(fps_of)).or_else(|| fps_of(c));
            let camera_id = value_of(c, "CameraId").map(|id| id.to_lowercase()).filter(|id| uuid::Uuid::parse_str(id).is_ok_and(|g| !g.is_nil()));
            let conn = Connection { kind: text(value_of(c, "Type")), stream: text(value_of(c, "Stream")), data: text(value_of(c, "StreamData")), camera_id, camera: None, bytes_in: band(c, "InBand"), bytes_out: band(c, "OutBand"), fps };
            user.bytes_in = user.bytes_in.saturating_add(conn.bytes_in.unwrap_or(0));
            user.bytes_out = user.bytes_out.saturating_add(conn.bytes_out.unwrap_or(0));
            user.connections.push(conn);
        }
        out.users.push(user);
    }
    Ok(out)
}

/// Whether a name the mobile server gives is the service account: as typed, the part after a backslash, or
/// `[BASIC]\name`, in any case.
fn is_account(name: &str, account: &str) -> bool {
    let bare = |n: &str| n.rsplit('\\').next().unwrap_or(n).trim().to_lowercase();
    let (name, account) = (name.trim(), account.trim());
    !name.is_empty() && (name.eq_ignore_ascii_case(account) || (bare(name) == bare(account) && (!name.contains('\\') || name.to_lowercase().starts_with("[basic]\\") || !account.contains('\\'))))
}

/// The service's own session is no user of the app: one entry is taken out, the one of the service account by
/// name, else one without a name or connections whose id is none or the zero GUID ([M] 2026 R2: so the probe's
/// own session was listed, alone, with no name attribute).
pub fn without_own(users: &mut Vec<User>, account: &str) {
    let ours = users.iter().position(|u| u.name.as_deref().is_some_and(|n| is_account(n, account))).or_else(|| {
        users.iter().position(|u| u.name.is_none() && u.connections.is_empty() && (u.id.is_empty() || uuid::Uuid::parse_str(&u.id).is_ok_and(|g| g.is_nil())))
    });
    if let Some(i) = ours {
        users.remove(i);
    }
}

// ---------- the readings, kept for everybody

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub id: String,
    pub name: String,
    pub at: Option<String>,
    pub status: Option<ServerStatus>,
    pub error: Option<String>,
    /// Said when the status is read over http: which https address did not answer, or that Milestone names none.
    pub warning: Option<String>,
}

struct Server {
    id: String,
    name: String,
    /// Where to ask, the https addresses first.
    urls: Vec<String>,
}

#[derive(Default)]
pub struct MobileStatus {
    asked: Mutex<Option<Instant>>,
    wake: Notify,
    readings: Mutex<Vec<Reading>>,
    /// Whether the readings are of a round that began after somebody looked.
    ready: AtomicBool,
    stopping: AtomicBool,
    /// Sessions held at the mobile servers now.
    open: Mutex<usize>,
    closed: Notify,
}

impl MobileStatus {
    /// Somebody looks: the readings go on for another 90 seconds, or start.
    pub fn touch(&self) {
        let now = Instant::now();
        let was = self.asked.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
        if !was.is_some_and(|at| now.saturating_duration_since(at) <= WATCHED_FOR) {
            self.wake.notify_one();
        }
    }

    fn watched(&self) -> bool {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() <= WATCHED_FOR)
    }

    fn set_open(&self, n: usize) {
        *self.open.lock().unwrap_or_else(|e| e.into_inner()) = n;
        if n == 0 {
            self.closed.notify_waiters();
        }
    }

    /// What `GET /api/status/mobile` answers.
    pub fn answer(&self) -> Value {
        json!({ "servers": *self.readings.lock().unwrap_or_else(|e| e.into_inner()), "ready": self.ready.load(Ordering::Relaxed) })
    }

    /// For the server report: per mobile server whether it was read, how many users and connections, and why not;
    /// and the names of the users, so that the report can take them out.
    pub fn figures(&self) -> (Value, Vec<String>) {
        let readings = self.readings.lock().unwrap_or_else(|e| e.into_inner());
        let names = readings.iter().filter_map(|r| r.status.as_ref()).flat_map(|s| s.users.iter().filter_map(|u| u.name.clone())).collect();
        let figures = readings.iter().map(|r| json!({ "name": r.name, "at": r.at, "users": r.status.as_ref().map(|s| s.users.len()), "connections": r.status.as_ref().map(|s| s.users.iter().map(|u| u.connections.len()).sum::<usize>()), "error": r.error })).collect();
        (Value::Array(figures), names)
    }

    /// At the stop of the service: signs out of every mobile server, within `wait`.
    pub async fn close_all(&self, wait: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_one();
        let open = || *self.open.lock().unwrap_or_else(|e| e.into_inner());
        let n = open();
        let ended = tokio::time::timeout(wait, async {
            while open() > 0 {
                let closed = self.closed.notified();
                if open() == 0 {
                    break;
                }
                closed.await;
            }
        });
        if ended.await.is_err() {
            crate::warn!("mobile server sessions did not all end in time open={}", open());
        } else if n > 0 {
            crate::info!("mobile server sessions ended for the stop open={n}");
        }
    }
}

/// Where the service signs in: the address Milestone names, as it names it, http or https (owner's decision,
/// 2026-12-23: a mobile server that is set up for http only answers nowhere else). Over http the channel has no
/// TLS; user name and password are still sent encrypted with the key of the exchange of `Connect` (6.10).
fn communication_url(address: &str) -> Option<String> {
    let url = reqwest::Url::parse(address.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    Some(format!("{}://{host}{}/XProtectMobile/Communication", url.scheme(), url.port().map(|p| format!(":{p}")).unwrap_or_default()))
}

/// `https://host:port` of an address of ours, to say it in a sentence.
fn origin(url: &str) -> String {
    url.strip_suffix("/XProtectMobile/Communication").unwrap_or(url).to_string()
}

/// What to say when a session runs over http (owner, 2026-12-23: https first, http when it does not answer, and a
/// warning that says which).
fn plain_note(urls: &[String], used: &str) -> Option<String> {
    if !used.starts_with("http://") {
        return None;
    }
    Some(match urls.iter().find(|u| u.starts_with("https://")) {
        Some(tls) => format!("{} does not answer, so this is read over {}, without TLS. Check the https port and the certificate of the mobile server, and avoid http.", origin(tls), origin(used)),
        None => format!("Milestone names only an http address of this mobile server ({}): this is read without TLS. Set up https on the mobile server, and avoid http.", origin(used)),
    })
}

/// Whether nothing answered at an address: only then the next one is tried. A refused login is never sent twice
/// (each try is an entry in the audit log).
fn no_answer(why: &str) -> bool {
    why.starts_with("The mobile server did not answer in time") || why.starts_with("The mobile server does not answer")
}

/// The login of the service account, its password taken out of the settings so that it is overwritten.
struct Login {
    key: String,
    user: String,
    password: Zeroizing<String>,
    windows: bool,
    accept_untrusted: bool,
}

fn login_of(app: &AppState) -> Option<Login> {
    let mut s = app.conn.settings()?;
    let password = Zeroizing::new(s.password.take().unwrap_or_default());
    Some(Login { key: format!("{}|{}|{}", s.server_url.trim().to_lowercase(), s.username.to_lowercase(), s.accept_invalid_certificates), user: s.username.clone(), windows: s.is_windows(), accept_untrusted: s.accept_invalid_certificates, password })
}

const ALL_USERS: &str = "00000000-0000-0000-0000-000000000000";

/// One mobile server: its session, signed in when there is none, and its status. A session that fails is
/// given up and one more sign-in is tried at once (the mobile server may have ended it).
async fn read_one(http: &reqwest::Client, server: &Server, session: Option<Session>, login: &Login) -> (Option<Session>, Result<String, String>, bool) {
    let mut fresh = false;
    let mut session = session;
    for _ in 0..2 {
        let mut s = match session.take() {
            Some(s) => s,
            None => {
                let started = Instant::now();
                let mut signed = Err("Milestone names no address of this mobile server.".to_string());
                for (i, url) in server.urls.iter().enumerate() {
                    let tried = sign_in(http, url, &login.user, &login.password, login.windows).await;
                    // The first address says why when none answers: it is the one that should.
                    let go_on = tried.as_ref().err().is_some_and(|e| no_answer(e));
                    if i == 0 || tried.is_ok() {
                        signed = tried;
                    }
                    if !go_on {
                        break;
                    }
                }
                match signed {
                    Ok(s) => {
                        crate::info!("mobile server signed in {} tls={} ms={}", crate::log::kv("server", &server.name), s.url.starts_with("https://"), started.elapsed().as_millis());
                        fresh = true;
                        s
                    }
                    Err(e) => return (None, Err(e), fresh),
                }
            }
        };
        // Asked for all users (`UserId` the zero GUID) the mobile server leaves names and ids in (6.10, [M] 2026 R2).
        match s.send(http, "GetServerStatus", &[("UserId", ALL_USERS)]).await {
            Ok(a) if a.ok => return (Some(s), Ok(a.text), fresh),
            Ok(a) if fresh => return (None, Err(a.why("to tell its status")), fresh),
            Err(e) if fresh => return (None, Err(e), fresh),
            _ => continue,
        }
    }
    (None, Err("The mobile server ended the session.".into()), fresh)
}

/// Why every session ends now: the stop, another login, or nobody looks.
fn ends(stopping: bool, watched: bool, new_login: bool) -> Option<&'static str> {
    if stopping {
        Some("the service is stopping")
    } else if new_login {
        Some("the connection changed")
    } else if !watched {
        Some("nobody looks")
    } else {
        None
    }
}

/// Runs for as long as the service does.
pub async fn run(app: std::sync::Arc<AppState>) {
    let mut sessions: HashMap<String, Session> = HashMap::new();
    let mut servers: Vec<Server> = vec![];
    let mut listed: Option<(Instant, u64, bool)> = None;
    let mut cameras: (Option<Instant>, HashMap<String, String>) = (None, HashMap::new());
    let mut key = String::new();
    let mut held: Held = HashMap::new();
    loop {
        let stopping = app.mobile.stopping.load(Ordering::SeqCst);
        let login = login_of(&app);
        let new_login = login.as_ref().map_or("", |l| l.key.as_str()) != key;
        if let Some(why) = ends(stopping, app.mobile.watched(), new_login) {
            end_all(&mut sessions, key.ends_with("|true"), why).await;
            app.mobile.set_open(0);
            if new_login {
                key = login.as_ref().map(|l| l.key.clone()).unwrap_or_default();
                listed = None;
                held.clear();
                *app.mobile.readings.lock().unwrap_or_else(|e| e.into_inner()) = vec![];
            }
            if stopping {
                return;
            }
            if !app.mobile.watched() {
                app.mobile.ready.store(false, Ordering::Relaxed);
                app.mobile.wake.notified().await;
                continue;
            }
        }
        let started = Instant::now();
        if let Some(login) = &login {
            round(&app, login, &mut sessions, &mut servers, &mut listed, &mut cameras, &mut held).await;
        } else {
            *app.mobile.readings.lock().unwrap_or_else(|e| e.into_inner()) = vec![];
        }
        app.mobile.ready.store(true, Ordering::Relaxed);
        app.mobile.set_open(sessions.len());
        let rest = EVERY.saturating_sub(started.elapsed());
        let _ = tokio::time::timeout(rest, app.mobile.wake.notified()).await;
    }
}

async fn end_all(sessions: &mut HashMap<String, Session>, accept_untrusted: bool, why: &str) {
    if sessions.is_empty() {
        return;
    }
    let Ok(http) = http(accept_untrusted) else {
        sessions.clear();
        return;
    };
    let all: Vec<(String, Session)> = sessions.drain().collect();
    let ended = futures::future::join_all(all.into_iter().map(|(_, s)| sign_out(&http, s))).await;
    crate::info!("mobile server sessions signed out {} sessions={} ended={}", crate::log::kv("reason", why), ended.len(), ended.iter().filter(|e| **e).count());
}

/// The mobile servers whose sign-in failed: until when nothing is sent, how long the next wait is, and why. A login
/// that is refused must not be sent every 15 s: each try is an entry in the audit log, and enough may lock the account.
type Held = HashMap<String, (Instant, Duration, String)>;
const HELD_FIRST: Duration = Duration::from_secs(60);
const HELD_MOST: Duration = Duration::from_secs(600);

#[allow(clippy::too_many_arguments)] // what one run keeps between its rounds
async fn round(app: &AppState, login: &Login, sessions: &mut HashMap<String, Session>, servers: &mut Vec<Server>, listed: &mut Option<(Instant, u64, bool)>, cameras: &mut (Option<Instant>, HashMap<String, String>), held: &mut Held) {
    let Some(client) = app.conn.client() else {
        *app.mobile.readings.lock().unwrap_or_else(|e| e.into_inner()) = vec![];
        return;
    };
    let changes = app.conn.changes();
    let due = listed.is_none_or(|(at, count, ok)| at.elapsed() >= if ok { LIST_EVERY } else { LIST_RETRY } || count != changes);
    if due {
        match crate::api::servers::mobile_items(&client).await {
            Ok(items) => {
                let named = crate::api::servers::mobile_addresses(&client, &items).await;
                *servers = items.iter().zip(named).take(SERVERS_AT_MOST).filter_map(|((item, _), all)| Some(Server { id: item["Id"].as_str()?.to_lowercase(), name: item["Name"].as_str().unwrap_or("").to_string(), urls: all.iter().filter_map(|a| communication_url(a)).collect() })).collect();
                *listed = Some((Instant::now(), changes, true));
                crate::log::recovered(PART, "list", "reading the mobile servers");
            }
            Err(e) => {
                *listed = Some((Instant::now(), changes, false));
                crate::log::trouble(PART, "list", &format!("the mobile servers could not be read {}", crate::log::kv("said", &e.message)));
            }
        }
    }
    let gone: Vec<String> = sessions.keys().filter(|id| !servers.iter().any(|s| &s.id == *id && !s.urls.is_empty())).cloned().collect();
    let mut left = HashMap::new();
    for id in gone {
        if let Some(s) = sessions.remove(&id) {
            left.insert(id, s);
        }
    }
    let Ok(http) = http(login.accept_untrusted) else { return };
    end_all(&mut left, login.accept_untrusted, "the mobile server is gone").await;
    held.retain(|id, _| servers.iter().any(|s| &s.id == id));
    let asked = futures::future::join_all(servers.iter().map(|server| {
        let session = sessions.remove(&server.id);
        let wait = held.get(&server.id).filter(|(until, ..)| session.is_none() && Instant::now() < *until).map(|(.., why)| why.clone());
        let http = &http;
        async move {
            if server.urls.is_empty() {
                return (None, Err("Milestone names no address of this mobile server.".to_string()), false);
            }
            if let Some(why) = wait {
                return (None, Err(why), true);
            }
            // The third: whether nothing was sent because of an earlier failure.
            let (session, said, _) = read_one(http, server, session, login).await;
            (session, said, false)
        }
    }))
    .await;
    let now = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let mut readings = vec![];
    for (server, (session, said, waited)) in servers.iter().zip(asked) {
        match (&session, &said) {
            (Some(_), _) => {
                held.remove(&server.id);
            }
            (None, Err(why)) if !waited && !server.urls.is_empty() => {
                let next = held.get(&server.id).map_or(HELD_FIRST, |(_, wait, _)| (*wait * 2).min(HELD_MOST));
                held.insert(server.id.clone(), (Instant::now() + next, next, why.clone()));
            }
            _ => {}
        }
        let warning = session.as_ref().and_then(|s| plain_note(&server.urls, &s.url));
        if let Some(s) = session {
            sessions.insert(server.id.clone(), s);
        }
        let reading = said.and_then(|text| parse_status(&text));
        match &reading {
            Ok(_) => crate::log::recovered(PART, &server.id, &format!("reading the mobile server {}", crate::log::kv("server", &server.name))),
            Err(e) => crate::log::trouble(PART, &server.id, &format!("the status of a mobile server could not be read {} {}", crate::log::kv("server", &server.name), crate::log::kv("said", e))),
        }
        let (status, error) = match reading {
            Ok(mut s) => {
                without_own(&mut s.users, &login.user);
                (Some(s), None)
            }
            Err(e) => (None, Some(e)),
        };
        readings.push(Reading { id: server.id.clone(), name: server.name.clone(), at: Some(now.clone()), status, error, warning });
    }
    name_cameras(&client, &mut readings, cameras).await;
    *app.mobile.readings.lock().unwrap_or_else(|e| e.into_inner()) = readings;
}

/// The cameras of the connections by name, out of Milestone's list, read with the service account when a
/// reading names a camera and the list is older than five minutes or does not know it.
async fn name_cameras(client: &crate::milestone::Milestone, readings: &mut [Reading], cameras: &mut (Option<Instant>, HashMap<String, String>)) {
    let wanted: Vec<String> = readings.iter().filter_map(|r| r.status.as_ref()).flat_map(|s| s.users.iter().flat_map(|u| u.connections.iter().filter_map(|c| c.camera_id.clone()))).collect();
    if wanted.is_empty() {
        return;
    }
    let unknown = wanted.iter().any(|id| !cameras.1.contains_key(id));
    if cameras.0.is_none_or(|at| at.elapsed() >= CAMERAS_EVERY || (unknown && at.elapsed() >= LIST_RETRY)) {
        cameras.0 = Some(Instant::now());
        if let Ok(all) = client.cameras_all().await {
            cameras.1 = all.iter().filter_map(|c| Some((c["id"].as_str()?.to_lowercase(), c["name"].as_str().unwrap_or("").to_string()))).collect();
        }
    }
    for c in readings.iter_mut().filter_map(|r| r.status.as_mut()).flat_map(|s| s.users.iter_mut().flat_map(|u| u.connections.iter_mut())) {
        c.camera = c.camera_id.as_ref().and_then(|id| cameras.1.get(id)).cloned();
    }
}

/// `GET /api/status/mobile`: the last reading of every mobile server; asking counts as looking for 90 seconds.
pub async fn get_mobile(State(app): State<std::sync::Arc<AppState>>, Extension(_me): Extension<Me>) -> Json<Value> {
    app.mobile.touch();
    Json(app.mobile.answer())
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    // Made with tools\probe-mobile.ps1 (dot-sourced, .NET's BigInteger, AES and SHA-512): our secret the bytes 1 to 20,
    // the server's the bytes 0xA0 to 0xB3, little-endian. The encryptions with ANSI X.923 padding, which is ISO 10126
    // with zero bytes for the random ones.
    const PUB: &str = "yrVV0Ln86h2X2OKzLLuGgvZs5MZAuvK9W2kZBoV/HIDhO9PKjb7n7l6tE3E8CUqTHSwg5v0cKgOpC7hSQMQNsfTXq8xaWii7FNuIar0yS2Po0olKOuE54yycqjZUQW9auaHO2sL/wq3cHme5dSif2yT29uBf4MYW9//h3bM3ojDnmnQjaspYLLl32eQ7rB9ykzR5l/BpVD2d728iWYdT2/UQ+BMDFehsHm6QYZOSBIeB3hlspay3tJCnnrWa5gWV2G3/0+/Moa4huAQto1lKasklvRHp17fXTbbu6AknlcQS+QrywG+7jF+B3X0s2XCniEemNe2xYD6av9vSg0I6LwA=";
    const SPUB: &str = "yBi19LJDs6+vIBfixau23PGvtHUsMv2ZZeVQ/igyePaAhdHUxi0Mb7/BxaBZdcKfRMan4Hy8af2sjBivlj9cVQu6NzYoxdRHLJZfBguMVGARglqVJu68cZNC/kjp/WBnrFQJqkl2Tej7qdc1YtgNLIh+jCM9P5BKm19NkaTZUS9XcwAcLDfdnDNy9sUYDUsly6EzmU4r30EdW/eoKu2h+B4/rm8LreC4nG1g4udOBLBX5WSrTso8P1jGBjvwkzrU8rOkP09pC+EZCfoEBeasWkE8SdrKphyl0ehGeZMF3jzE9Fe6Q8QOHUSmfrs7UoeWR78cmVTCjbFUuCOHC/kxSgA=";
    const SHARED: &str = "27046dd23f3b24550b0c959ebbe7ad56aa1d1da09e233c827d3c29993010d6aa863a34393606662fe8e464599e264e7812ee159751f4286dadb82dd26120010bdb529a7085470b953997be05b3e0798ccf6c9bb0a908cab72cbb7eed6129b439e0b24eafe5309e7dc3dd37290476a569dd900bd84ad810f0957272ded4defc3dc5a808a953a1b0fe5e4e14799c3ad0726f2252b2747310663def60fd9b0a28c9739918eab5f9a83221e249a8afa7c6833ec5efbdc20630ebdb369fdb023b8c472ba979fc42082b4146bae57a5d4a364250685bac21dc8a72757def1ba709efcdea6f7e233f6617357c04830d092a6f877025c99f0e4a9861b6ce5505eade7a7b";

    fn secret(from: u8) -> BigUint {
        BigUint::from_bytes_le(&(0..20).map(|i| from + i).collect::<Vec<u8>>())
    }
    fn zeros(b: &mut [u8]) -> Result<(), String> {
        b.fill(0);
        Ok(())
    }

    #[test]
    fn the_key_exchange_encryption_and_chap_answer_are_those_of_milestones_sdk() {
        assert_eq!(public_key(&secret(1)), PUB);
        assert_eq!(public_key(&secret(0xA0)), SPUB);
        assert_eq!(shared_key(SPUB, &secret(1)).unwrap().as_str(), SHARED);
        assert_eq!(shared_key(PUB, &secret(0xA0)).unwrap().as_str(), SHARED);
        assert_eq!(chap("abcDEF123", SHARED), "/0bgDG8V0gPVgM3twXIkgwGQ0/Ygy/t+pvWnCSjhTb5gpwS6iYtLzNqm6SrYzNbLTYeOxLvqXOFY8RmG6uQ1ng==");
        assert_eq!(encrypt(b"operator", SHARED, zeros).unwrap(), "mH87hBGG+Ite2B6bS8wxWA==");
        // A whole block gets a whole block of padding.
        assert_eq!(encrypt(b"sixteen bytes!!!", SHARED, zeros).unwrap(), "yFjQFJ3MuXJLlaSGr/PKepFGr0eotvCE51ah2HYUBLw=");
        // The random bytes of the padding differ, the last byte says its length.
        assert_ne!(encrypt(b"operator", SHARED, random).unwrap(), encrypt(b"operator", SHARED, random).unwrap());
        assert_eq!(decrypt(&encrypt(b"operator", SHARED, random).unwrap(), SHARED), "operator");
        // A key that is no number of the exchange, or too short a shared key, is refused.
        assert!(shared_key("AQA=", &secret(1)).is_err() && encrypt(b"x", "abcd", zeros).is_err());
    }

    /// The other way round, as the mobile server does it (for the stand-in).
    fn decrypt(text: &str, shared: &str) -> String {
        use aes::cipher::{BlockModeDecrypt, KeyIvInit};
        use base64::Engine;
        let mut buf = base64::engine::general_purpose::STANDARD.decode(text).unwrap();
        let hex = shared.as_bytes();
        let mut cbc = cbc::Decryptor::<aes::Aes256>::new_from_slices(&hex_bytes(&hex[32..96]), &hex_bytes(&hex[..32])).unwrap();
        for chunk in buf.as_chunks_mut::<16>().0 {
            cbc.decrypt_block(chunk.into());
        }
        let pad = *buf.last().unwrap() as usize;
        buf.truncate(buf.len() - pad);
        String::from_utf8(buf).unwrap()
    }

    /// What 2026 R2 answered the probe, with the values made up.
    const MEASURED: &str = r#"<?xml version="1.0" encoding="utf-8"?><Communication><ConnectionId>x</ConnectionId><Command SequenceId="3"><Type>Response</Type><Name>GetServerStatus</Name><Result>OK</Result><ServerStatus><ServerVersion><Major>26</Major><Minor>2</Minor><Build>7</Build><Revision>1</Revision><VersionString>26.2a (7)</VersionString></ServerVersion><UpSince>1797000000000</UpSince><CpuUsage>0</CpuUsage><ThreadsCount>16</ThreadsCount><MobileUsers><User Id="00000000-0000-0000-0000-000000000000" State="LoggedInXProtect"><Connections /></User></MobileUsers><Cameras /><EndpointsLastCheck>1797000000000</EndpointsLastCheck><ServerIp>192.0.2.10</ServerIp><HwAcceleratedCount>0</HwAcceleratedCount></ServerStatus></Command></Communication>"#;

    #[test]
    fn the_measured_answer_is_read_and_the_services_own_session_is_no_user() {
        let mut s = parse_status(MEASURED).unwrap();
        assert_eq!((s.version.as_deref(), s.cpu, s.threads, s.hw_accelerated, s.users.len(), s.cut), (Some("26.2a (7)"), Some(0.0), Some(16), Some(0), 1, false));
        assert!(s.up_since.as_deref().is_some_and(|t| t.starts_with("2026-")));
        assert_eq!((s.users[0].name.as_deref(), s.users[0].state.as_deref()), (None, Some("LoggedInXProtect")));
        without_own(&mut s.users, "svc-account");
        assert!(s.users.is_empty());
    }

    #[test]
    fn users_with_connections_are_read_from_attributes_or_elements_and_added_up() {
        let text = r#"<ServerStatus><CpuUsage>12,5</CpuUsage><MobileUsers>
            <User Id="11111111-1111-4111-8111-111111111111" Name="[BASIC]\anna" State="LoggedInXProtect"><Connections>
              <Connection Type="Live" Stream="Transcoded" StreamData="Video" CameraId="AAAAAAAA-0000-4000-8000-000000000001"><InBand BandWidthKb="8" /><OutBand BandWidthKb="800" FpsTousends="15000" /></Connection>
              <Connection><Type>Playback</Type><Stream>fMP4</Stream><StreamData>Audio</StreamData><CameraId>00000000-0000-0000-0000-000000000000</CameraId><OutBand><BandWidthDecimalKb>160</BandWidthDecimalKb></OutBand></Connection>
            </Connections></User>
            <User Name="svc" State="LoggedInXProtect" />
            <User Id="22222222-2222-4222-8222-222222222222" State="Connected"><Connections /></User>
          </MobileUsers></ServerStatus>"#;
        let mut s = parse_status(text).unwrap();
        assert_eq!(s.cpu, Some(12.5));
        let anna = &s.users[0];
        assert_eq!((anna.name.as_deref(), anna.bytes_in, anna.bytes_out), (Some("[BASIC]\\anna"), 8 * 1024, 960 * 1024));
        assert_eq!(anna.connections[0], Connection { kind: Some("Live".into()), stream: Some("Transcoded".into()), data: Some("Video".into()), camera_id: Some("aaaaaaaa-0000-4000-8000-000000000001".into()), camera: None, bytes_in: Some(8 * 1024), bytes_out: Some(800 * 1024), fps: Some(15.0) });
        assert_eq!((anna.connections[1].kind.as_deref(), anna.connections[1].camera_id.as_deref(), anna.connections[1].bytes_out), (Some("Playback"), None, Some(160 * 1024)));
        // As measured on 2026 R2: the decimal value counts before the whole one, kilobytes of 1024 bytes.
        let measured = parse_status(r#"<ServerStatus><MobileUsers><User State="LoggedInXProtect"><Connections><Connection Type="Live"><InBand FpsTousends="1" BandWidthKb="1" BandWidthDecimalKb="0" /><OutBand FpsTousends="2965" BandWidthKb="18" BandWidthDecimalKb="18.656168752463831" /></Connection></Connections></User></MobileUsers></ServerStatus>"#).unwrap();
        assert_eq!((measured.users[0].connections[0].bytes_out, measured.users[0].connections[0].bytes_in, measured.users[0].connections[0].fps), (Some(19_103), Some(0), Some(2.965)));
        // The service account by name goes, and only it: the user without a name but with an id stays.
        without_own(&mut s.users, "svc");
        assert_eq!(s.users.iter().map(|u| u.state.clone().unwrap_or_default()).collect::<Vec<_>>(), ["LoggedInXProtect", "Connected"]);
        // A Windows account is the service account with or without its domain; a basic user of that name is not it.
        assert!(is_account("CORP\\svc", "CORP\\svc") && is_account("svc", "CORP\\svc") && is_account("[BASIC]\\svc", "svc") && !is_account("OTHER\\svc", "CORP\\svc") && !is_account("svc2", "svc"));
        // Nothing of what is missing fails.
        assert_eq!(parse_status("<ServerStatus/>").unwrap(), ServerStatus::default());
        assert!(parse_status("<x/>").is_err() && parse_status("not xml").is_err());
    }

    #[test]
    fn users_and_connections_are_kept_within_their_bounds() {
        let users: String = (0..USERS_AT_MOST + 10).map(|i| format!("<User Name=\"u{i}\"><Connections>{}</Connections></User>", "<Connection Type=\"Live\"/>".repeat(5))).collect();
        let s = parse_status(&format!("<ServerStatus><MobileUsers>{users}</MobileUsers></ServerStatus>")).unwrap();
        assert!(s.cut && s.users.len() <= USERS_AT_MOST && s.users.iter().map(|u| u.connections.len()).sum::<usize>() == CONNECTIONS_AT_MOST);
    }

    #[test]
    fn the_mobile_server_is_asked_at_the_address_milestone_names() {
        assert_eq!(communication_url("https://mobile.vms.example:8082/").as_deref(), Some("https://mobile.vms.example:8082/XProtectMobile/Communication"));
        // An address Milestone names with http is asked over http, on its port: a mobile server set up for http only.
        assert_eq!(communication_url("http://mobile.vms.example:8081/").as_deref(), Some("http://mobile.vms.example:8081/XProtectMobile/Communication"));
        assert_eq!(communication_url("http://[2001:db8::1]:8081/").as_deref(), Some("http://[2001:db8::1]:8081/XProtectMobile/Communication"));
        assert_eq!(communication_url("ftp://mobile.vms.example/"), None);
        assert_eq!(communication_url(""), None);
    }

    #[test]
    fn a_session_over_http_says_which_https_address_did_not_answer() {
        let c = |a: &str| communication_url(a).unwrap();
        let both = [c("https://mobile.vms.example:8082/"), c("http://mobile.vms.example:8081/")];
        assert_eq!(plain_note(&both, &both[0]), None);
        assert_eq!(plain_note(&both, &both[1]).unwrap(), "https://mobile.vms.example:8082 does not answer, so this is read over http://mobile.vms.example:8081, without TLS. Check the https port and the certificate of the mobile server, and avoid http.");
        assert!(plain_note(&both[1..], &both[1]).unwrap().starts_with("Milestone names only an http address of this mobile server (http://mobile.vms.example:8081)"));
        // Only an address where nothing answers is followed by the next: a refused login is sent once.
        assert!(no_answer("The mobile server did not answer in time.") && !no_answer("The mobile server refused the login of the service account (InvalidCredentials)") && !no_answer("The mobile server answered with HTTP 404."));
    }

    #[test]
    fn every_session_ends_when_nobody_looks_the_login_changes_or_the_service_stops() {
        assert_eq!(ends(false, true, false), None);
        assert_eq!(ends(false, false, false), Some("nobody looks"));
        assert_eq!(ends(false, true, true), Some("the connection changed"));
        assert_eq!(ends(true, true, false), Some("the service is stopping"));
    }

    /// A mobile server as the SDK talks to it: what it was sent, by command.
    #[derive(Default)]
    struct Seen {
        shared: String,
        logins: Vec<(String, String, String)>,
        commands: Vec<String>,
        challenges: Vec<String>,
        bad_answers: usize,
    }

    fn mobile_stand_in(password: &'static str) -> (String, Arc<Mutex<Seen>>) {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let state = seen.clone();
        let base = crate::recorders::tests::stand_in(move |_, body| {
            let doc = roxmltree::Document::parse(body.trim()).unwrap();
            let name = doc.descendants().find(|n| n.has_tag_name("Name")).and_then(|n| n.text()).unwrap_or("").to_string();
            let param = |k: &str| doc.descendants().find(|n| n.has_tag_name("Param") && n.attribute("Name") == Some(k)).and_then(|n| n.attribute("Value")).unwrap_or("").to_string();
            let mut s = state.lock().unwrap();
            s.commands.push(name.clone());
            if name != "Connect" && name != "LogIn" {
                let c = param("Challenge");
                if !s.challenges.contains(&c) || param("ChalAnswer") != chap(&c, &s.shared) {
                    s.bad_answers += 1;
                }
            }
            let reply = |result: &str, params: &str, more: &str| format!("<?xml version=\"1.0\"?><Communication><Command SequenceId=\"1\"><Type>Processing</Type><Name>{name}</Name></Command></Communication>\r\n\r\n<?xml version=\"1.0\"?><Communication><Command SequenceId=\"1\"><Type>Response</Type><Name>{name}</Name><Result>{result}</Result>{more}<OutputParams>{params}</OutputParams></Command></Communication>\r\n\r\n");
            let challenge = |s: &mut Seen, n: usize| (0..n).map(|i| { let c = format!("CH{}-{i}", s.challenges.len()); s.challenges.push(c.clone()); format!("<Param Name=\"Challenge\" Value=\"{c}\"/>") }).collect::<String>();
            let text = match name.as_str() {
                "Connect" => {
                    s.shared = shared_key(&param("PublicKey"), &secret(0xA0)).unwrap().to_string();
                    reply("OK", &format!("<Param Name=\"ConnectionId\" Value=\"sess-1\"/><Param Name=\"PublicKey\" Value=\"{SPUB}\"/><Param Name=\"SecurityEnabled\" Value=\"Yes\"/><Param Name=\"CHAPSupported\" Value=\"Yes\"/><Param Name=\"Timeout\" Value=\"30\"/>"), "")
                }
                "LogIn" => {
                    let (user, word) = (decrypt(&param("Username"), &s.shared), decrypt(&param("Password"), &s.shared));
                    s.logins.push((user, word.clone(), param("LoginType")));
                    if word == password {
                        let c = challenge(&mut s, 3);
                        reply("OK", &c, "")
                    } else {
                        reply("Error", "", &format!("<ErrorCode>15</ErrorCode><ErrorString>Wrong password {word}</ErrorString>"))
                    }
                }
                "GetServerStatus" => {
                    let c = challenge(&mut s, 1);
                    // As the mobile server: names only when all users were asked for.
                    let names = param("UserId") == ALL_USERS;
                    reply("OK", &c, &"<ServerStatus><ThreadsCount>9</ThreadsCount><MobileUsers><User Name=\"[BASIC]\\svc\" State=\"LoggedInXProtect\"/><User Name=\"anna\" State=\"LoggedInXProtect\"/></MobileUsers></ServerStatus>".replace("anna", if names { "anna" } else { "" }))
                }
                _ => reply("OK", "", ""),
            };
            (200, text)
        });
        (format!("{base}/XProtectMobile/Communication"), seen)
    }

    #[tokio::test]
    async fn sign_in_status_and_sign_out_against_a_stand_in_mobile_server() {
        let (url, seen) = mobile_stand_in("Mobile-Secret-9001");
        let http = http(false).unwrap();
        let server = Server { id: "m".into(), name: "Mobile".into(), urls: vec!["https://127.0.0.1:9/XProtectMobile/Communication".into(), url.clone()] }; // nothing answers at the first
        let login = Login { key: String::new(), user: "CORP\\svc".into(), password: Zeroizing::new("Mobile-Secret-9001".into()), windows: true, accept_untrusted: false };
        let (session, said, fresh) = read_one(&http, &server, None, &login).await;
        let mut status = parse_status(&said.unwrap()).unwrap();
        without_own(&mut status.users, &login.user);
        assert!(fresh && session.as_ref().is_some_and(|s| s.url == url), "the second address is used when nothing answers at the first");
        assert!(plain_note(&server.urls, &url).is_some());
        assert_eq!((status.threads, status.users.iter().map(|u| u.name.clone().unwrap()).collect::<Vec<_>>()), (Some(9), vec!["anna".to_string()]));
        // The session is kept: the next reading signs in no more.
        let (session, said, fresh) = read_one(&http, &server, session, &login).await;
        assert!(!fresh && said.is_ok());
        let mut kept = HashMap::from([("m".to_string(), session.unwrap())]);
        end_all(&mut kept, false, "nobody looks").await;
        let s = seen.lock().unwrap();
        assert_eq!(s.commands, ["Connect", "LogIn", "GetServerStatus", "GetServerStatus", "Disconnect"]);
        assert_eq!(s.logins, [("CORP\\svc".to_string(), "Mobile-Secret-9001".to_string(), "ActiveDirectory".to_string())]);
        assert_eq!(s.bad_answers, 0);
        assert!(kept.is_empty());
    }

    #[tokio::test]
    async fn a_refused_login_says_why_without_the_password_it_was_sent() {
        let (url, seen) = mobile_stand_in("another");
        let http = http(false).unwrap();
        let said = sign_in(&http, &url, "svc", "Mobile-Secret-9002", false).await.err().unwrap();
        assert!(said.contains("InvalidCredentials") && !said.contains("Mobile-Secret-9002"), "{said}");
        assert_eq!(seen.lock().unwrap().logins[0].2, "Basic");
        assert!(!crate::log::seen().iter().any(|l| l.contains("Mobile-Secret-9002")));
    }
}
