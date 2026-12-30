//! What the system status and the live video both stand on: the token that recording
//! servers accept, the recording servers with their addresses, one decision about certificates,
//! and for every recording server whether it could be reached.
//!
//! Nothing here asks by itself: the token is fetched when something needs one and renewed while
//! someone holds on to it, and a recording server is asked when a page asks. The token is never
//! written into the log and never leaves the service.
//!
//! Ported from two programs that are known to work against XProtect:
//! - the token (SOAP `Login` at the management server) and the fall-back of the address from
//!   MilestoneMobile, lib/milestone/milestone_session.dart (`_authenticate`, `_refresh`,
//!   `_reachableRecorders`),
//! - the address rule and `GetRecorderStatus` from the System Status plugin of mscp,
//!   Recorder/RecorderStatusProxy.cs and Background/SystemStatusBackgroundPlugin.cs (`RecorderBaseUri`).

use std::collections::HashMap;
use std::error::Error as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use roxmltree::{Document, Node};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::{watch, Semaphore};

use crate::milestone::{Milestone, MsError, NOT_ANSWERING};
use crate::models::ConnectionSettings;
use crate::store::Store;
use crate::sync::Conn;

type Res<T> = Result<T, MsError>;

const SOAP: &str = "http://schemas.xmlsoap.org/soap/envelope/";
const COMMAND_NS: &str = "http://videoos.net/2/XProtectCSServerCommand";
const STATUS_NS: &str = "http://videoos.net/2/XProtectCSRecorderStatus2";
const LOGIN_PATH: &str = "/ManagementServer/ServerCommandServiceOAuth.svc";
const STATUS_PATH: &str = "RecorderStatusService/RecorderStatusService2.asmx";
/// The port of a recording server unless it publishes another one.
pub const DEFAULT_PORT: u16 = 7563;

/// A token is renewed this long before it, or the login it came from, runs out.
const RENEW_MARGIN: Duration = Duration::from_secs(60);
/// After a renewal that failed, the next one is tried this much later.
const RETRY_AFTER: Duration = Duration::from_secs(15);
/// A token that a recording server refused is renewed out of turn, but not more often than this.
const FORCED_EVERY: Duration = Duration::from_secs(60);
/// What Milestone gives a token when the reply does not say.
const DEFAULT_TTL: Duration = Duration::from_secs(3600);

/// A recording server gets this long to take a connection, and to say how it is (`GetRecorderStatus`): the quick
/// question that finds one that is down.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
/// And this long to answer any other call (storages, the state and the figures of its cameras, timelines, sequences,
/// commands): a large or a busy one takes longer over these than over the quick question.
const CALL_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a recording server gets for one request: every call names which of the two it is (`post_to`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Patience {
    /// `GetRecorderStatus`.
    pub status: Duration,
    /// Every other call.
    pub call: Duration,
}

impl Default for Patience {
    fn default() -> Patience {
        Patience { status: PROBE_TIMEOUT, call: CALL_TIMEOUT }
    }
}
/// At most this many recording servers are asked at once, and each by one request at a time.
const MAX_PARALLEL: usize = 4;
static SLOTS: Semaphore = Semaphore::const_new(MAX_PARALLEL);
/// Two people who press "Check" in the same moment get the same answer.
const ANSWER_FOR: Duration = Duration::from_secs(3);

fn cut(text: &str) -> String {
    crate::models::cut(text.trim(), 300)
}

// ---------- XML: the requests are written by hand, the replies read by local name

/// Text for inside an element or an attribute. A token is an opaque string: it is never put
/// into a request as it is.
pub fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The sign-in for the recording servers. `current` is empty the first time and the token in
/// use when it is renewed; `instance_id` stays the same for this installation.
pub fn login_envelope(instance_id: &str, current: &str) -> String {
    format!(
        "<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><Login xmlns=\"{COMMAND_NS}\"><instanceId>{}</instanceId><currentToken>{}</currentToken></Login></s:Body></s:Envelope>",
        xml_escape(instance_id),
        xml_escape(current)
    )
}

/// `GetRecorderStatus`: the token goes in the body only, as the plugin sends it.
pub fn status_envelope(token: &str) -> String {
    format!("<soap:Envelope xmlns:soap=\"{SOAP}\"><soap:Body><GetRecorderStatus xmlns=\"{STATUS_NS}\"><token>{}</token></GetRecorderStatus></soap:Body></soap:Envelope>", xml_escape(token))
}

/// At most this many devices are asked about in one call.
pub const MAX_IDS: usize = 500;

/// Any other call of the status service: the token, and for the calls about devices their ids.
pub fn call_envelope(method: &str, token: &str, device_ids: Option<&[String]>) -> String {
    let ids = device_ids.map(|ids| format!("<deviceIds>{}</deviceIds>", ids.iter().map(|id| format!("<guid>{}</guid>", xml_escape(id))).collect::<String>())).unwrap_or_default();
    format!("<soap:Envelope xmlns:soap=\"{SOAP}\"><soap:Body><{method} xmlns=\"{STATUS_NS}\"><token>{}</token>{ids}</{method}></soap:Body></soap:Envelope>", xml_escape(token))
}

/// A reply as a tree. A document type is refused by the reader, so nothing in a reply can make
/// it grow or fetch anything.
pub(crate) fn parse(body: &str) -> Option<Document<'_>> {
    Document::parse(body.trim_start_matches('\u{feff}').trim()).ok()
}

pub(crate) fn first<'a, 'i>(node: Node<'a, 'i>, local: &str) -> Option<Node<'a, 'i>> {
    node.descendants().find(|n| n.is_element() && n.tag_name().name() == local)
}

pub(crate) fn text(node: Node) -> String {
    node.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect::<String>().trim().to_string()
}

pub(crate) fn child(node: Node, local: &str) -> Option<String> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == local).map(text)
}

/// What a SOAP fault says: `faultstring` (SOAP 1.1) or `Reason/Text` (1.2). None when the reply is no fault.
fn fault(doc: &Document) -> Option<String> {
    let fault = first(doc.root(), "Fault")?;
    let said = child(fault, "faultstring").filter(|t| !t.is_empty()).or_else(|| first(fault, "Text").map(text)).unwrap_or_default();
    Some(if said.is_empty() { "SOAP fault".into() } else { cut(&said) })
}

// ---------- the token for the recording servers

/// What `Login` answers. Written out for a log or a failed test, the token is left out.
#[derive(PartialEq)]
pub struct Login {
    pub token: String,
    /// How long the token lives; None when the reply does not say.
    pub ttl: Option<Duration>,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Login {{ token: <{} characters>, ttl: {:?} }}", self.token.chars().count(), self.ttl)
    }
}

/// Reads the reply of `Login`: `LoginResult` with `Token` and `TimeToLive/MicroSeconds`.
/// A fault counts whatever the status is, as in MilestoneMobile. The error is a sentence.
pub fn read_login(status: u16, body: &str) -> Res<Login> {
    let failed = |message: String| MsError { message, status: Some(status), bad_login: false };
    let doc = parse(body);
    if let Some(said) = doc.as_ref().and_then(fault) {
        return Err(failed(format!("Milestone gave no token for the recording servers: {said}")));
    }
    match status {
        200..=299 => {}
        401 | 403 => return Err(failed(format!("Milestone did not accept the login of the service for the recording servers ({status}). Check the login under General."))),
        404 => return Err(failed(format!("This Milestone has no sign-in for the recording servers at {LOGIN_PATH} (404)."))),
        _ => {
            let said = cut(body);
            return Err(failed(format!("Milestone gave no token for the recording servers ({status}){}{said}", if said.is_empty() { "" } else { ": " })));
        }
    }
    let nothing = || failed("Milestone gave no token for the recording servers: the reply is not a sign-in reply.".into());
    let doc = doc.ok_or_else(nothing)?;
    let result = first(doc.root(), "LoginResult").ok_or_else(nothing)?;
    let token = child(result, "Token").filter(|t| !t.is_empty()).ok_or_else(nothing)?;
    let ttl = first(result, "TimeToLive").and_then(|t| child(t, "MicroSeconds")).and_then(|m| m.parse::<u64>().ok()).filter(|m| *m > 0).map(Duration::from_micros);
    Ok(Login { token, ttl })
}

/// How long after a sign-in the token is renewed: a minute before it runs out, or before the
/// login it came from does, whichever is first. Never sooner than in ten seconds.
pub fn renew_after(ttl: Option<Duration>, login_left: Duration) -> Duration {
    ttl.unwrap_or(DEFAULT_TTL).min(login_left).saturating_sub(RENEW_MARGIN).max(Duration::from_secs(10))
}

/// The id this installation signs in with, made once and kept in the settings.
pub(crate) fn instance_id(store: &Store) -> String {
    if let Some(id) = store.setting("vmsInstanceId").and_then(|id| uuid::Uuid::parse_str(id.trim()).ok()) {
        return id.to_string();
    }
    let id = uuid::Uuid::new_v4().to_string();
    store.set_setting("vmsInstanceId", &id);
    id
}

struct Held {
    token: String,
    renew_at: Instant,
    expires: Instant,
    /// The connection the token came from: another server or login needs its own.
    of: Weak<Milestone>,
}

impl Held {
    fn of(&self, ms: &Arc<Milestone>) -> bool {
        std::ptr::eq(self.of.as_ptr(), Arc::as_ptr(ms))
    }
}

#[derive(Default)]
struct TokenState {
    held: Option<Held>,
    /// The last sign-in that failed, so the next one waits its turn.
    failed: Option<(Instant, Weak<Milestone>, MsError)>,
    forced: Option<Instant>,
}

/// The token that recording servers accept, got from the management server with the login of
/// the service. Asked for lazily: without `get` or `subscribe` nothing is ever requested.
pub struct VmsToken {
    conn: Arc<Conn>,
    store: Arc<Store>,
    state: tokio::sync::Mutex<TokenState>,
    news: watch::Sender<Option<String>>,
    keeping: AtomicBool,
}

impl VmsToken {
    pub fn new(conn: Arc<Conn>, store: Arc<Store>) -> VmsToken {
        VmsToken { conn, store, state: tokio::sync::Mutex::new(TokenState::default()), news: watch::channel(None).0, keeping: AtomicBool::new(false) }
    }

    /// The token, renewed first when it is due. While a renewal fails and the old token still
    /// lives, the old one is given.
    pub async fn get(&self) -> Res<String> {
        let ms = self.conn.need()?;
        let mut state = self.state.lock().await;
        if let Some(held) = state.held.as_ref().filter(|h| h.of(&ms)) {
            if Instant::now() < held.renew_at {
                return Ok(held.token.clone());
            }
        }
        self.renew(&ms, &mut state).await
    }

    /// Called by whoever had `refused` turned down by a recording server: signs in anew, once,
    /// however many report the same token. Not more often than once a minute.
    pub async fn refused(&self, refused: &str) -> Res<String> {
        let ms = self.conn.need()?;
        let mut state = self.state.lock().await;
        if let Some(held) = state.held.as_ref().filter(|h| h.of(&ms) && h.token != refused) {
            return Ok(held.token.clone()); // renewed in the meantime
        }
        if state.forced.is_some_and(|at| at.elapsed() < FORCED_EVERY) {
            return Err(MsError::new("A recording server refused the token that Milestone gave the service a moment ago."));
        }
        state.forced = Some(Instant::now());
        state.held = None; // a first sign-in, not a renewal of what was refused
        state.failed = None;
        self.renew(&ms, &mut state).await
    }

    /// For a consumer that keeps a connection open (live video, archive, export): the token as it
    /// changes. While someone holds a receiver the token is renewed in time; after the last
    /// one is dropped nothing is asked any more.
    pub fn subscribe(self: &Arc<Self>) -> watch::Receiver<Option<String>> {
        let receiver = self.news.subscribe();
        if !self.keeping.swap(true, Ordering::SeqCst) {
            let me = self.clone();
            // For every connection that is open, whoever opened the first: no request's id.
            tokio::spawn(async move { me.keep().await });
        }
        receiver
    }

    async fn keep(&self) {
        loop {
            if self.news.receiver_count() == 0 {
                self.keeping.store(false, Ordering::SeqCst);
                // Someone may have subscribed between the two lines above.
                if self.news.receiver_count() == 0 || self.keeping.swap(true, Ordering::SeqCst) {
                    return;
                }
            }
            let _ = self.get().await;
            let wait = self.state.lock().await.held.as_ref().map_or(RETRY_AFTER, |h| h.renew_at.saturating_duration_since(Instant::now())).max(Duration::from_secs(1));
            tokio::select! {
                _ = self.news.closed() => {}
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    async fn renew(&self, ms: &Arc<Milestone>, state: &mut TokenState) -> Res<String> {
        let now = Instant::now();
        let current = state.held.as_ref().filter(|h| h.of(ms) && now < h.expires).map(|h| h.token.clone());
        if current.is_none() {
            if let Some((at, of, e)) = &state.failed {
                if at.elapsed() < RETRY_AFTER && std::ptr::eq(of.as_ptr(), Arc::as_ptr(ms)) {
                    return Err(e.clone());
                }
            }
        }
        let started = Instant::now();
        let result = login(ms, &instance_id(&self.store), current.as_deref().unwrap_or("")).await;
        let took = started.elapsed().as_millis();
        let what = if current.is_some() { "renewed" } else { "signed in" };
        match result {
            Ok((login, login_expires)) => {
                let now = Instant::now();
                let after = renew_after(login.ttl, login_expires.saturating_duration_since(now));
                // The first one is said; the renewals are detail.
                crate::log::write(if current.is_some() { crate::log::Level::Debug } else { crate::log::Level::Info }, module_path!(), format_args!("SOAP Login ok ms={took} login={} for=\"the recording servers\" renewed_in_s={} as=service", if current.is_some() { "renewed" } else { "new" }, after.as_secs()));
                crate::log::recovered("recorders", "login", "SOAP Login for the recording servers");
                state.failed = None;
                state.held = Some(Held { token: login.token.clone(), renew_at: now + after, expires: now + login.ttl.unwrap_or(DEFAULT_TTL), of: Arc::downgrade(ms) });
                self.news.send_replace(Some(login.token.clone()));
                Ok(login.token)
            }
            Err(e) => {
                crate::log::trouble("recorders", "login", &format!("SOAP Login failed ms={took} login={} as=service {}", if what == "renewed" { "not renewed" } else { "none" }, crate::log::kv("said", &e.message)));
                match (current, state.held.as_mut()) {
                    // The token in use lives on: it is given, and the renewal tried again shortly.
                    (Some(token), Some(held)) => {
                        held.renew_at = Instant::now() + RETRY_AFTER;
                        Ok(token)
                    }
                    _ => {
                        state.held = None;
                        state.failed = Some((Instant::now(), Arc::downgrade(ms), e.clone()));
                        Err(e)
                    }
                }
            }
        }
    }
}

/// The token recording servers accept for one signed-in user: `Login` with that user's own
/// client, so that what is done with it (PTZ) is done in the user's name and with the user's
/// rights. Answers the token and how long it may be used before a new one is asked for.
pub async fn user_login(ms: &Milestone, instance_id: &str) -> Res<(String, Duration)> {
    let (login, login_expires) = login(ms, instance_id, "").await?;
    Ok((login.token, renew_after(login.ttl, login_expires.saturating_duration_since(Instant::now()))))
}

/// The token of one connection for recordings: that of the person who looks at them, so that the
/// recording server applies what their roles allow (how far back, at which hours).
pub struct OwnToken {
    ask: crate::ptz::UserToken,
    pub token: String,
    looked: Instant,
}

impl OwnToken {
    pub async fn get(ask: &crate::ptz::UserToken) -> Result<OwnToken, String> {
        Ok(OwnToken { token: ask(false).await?, ask: ask.clone(), looked: Instant::now() })
    }

    /// When it is looked again whether the token was renewed.
    pub fn due(&self, every: Duration) -> Instant {
        self.looked + every
    }

    /// The renewed token, when there is one. One that cannot be had now is looked for again: the
    /// token of the connection is good for a while yet, and the pictures do not wait long for it.
    pub async fn renewed(&mut self) -> Option<String> {
        self.looked = Instant::now();
        let fresh = tokio::time::timeout(Duration::from_secs(5), (self.ask)(false)).await.ok()?.ok()?;
        (fresh != self.token).then(|| {
            self.token = fresh.clone();
            fresh
        })
    }

    pub fn ask(&self) -> &crate::ptz::UserToken {
        &self.ask
    }

    /// The recording server refused it: the next connection gets another one.
    pub async fn refused(&self) {
        let _ = (self.ask)(true).await;
    }
}

/// Why a connection for recordings was not made.
pub enum NotOpened {
    /// No socket to the recording server: the sentence.
    Unreached(String),
    /// It said no: the sentence.
    Refused(String),
    /// It closed the connection, as it does for a device that is disabled or that it does not know.
    Closed,
    /// It did not answer `connect` in time: the sentence.
    Silent(String),
}

/// A connection to a recording server for what it recorded of a device: the socket, `connect` with the user's token
/// and what it answered, each within `within`. A refusal of the token gets another one for the next connection.
/// `what` names the device in the sentence of a refusal.
pub async fn open_recordings(r: &Recorder, addresses: &[SocketAddr], trust: Trust, within: Duration, own: &OwnToken, what: &str, client: impl FnOnce(Box<dyn crate::imageserver::Io>) -> crate::imageserver::Client) -> Result<crate::imageserver::Client, NotOpened> {
    let io = crate::imageserver::dial(addresses, &r.host, r.tls, trust, within).await.map_err(|e| NotOpened::Unreached(unreachable(&r.name, &r.uri, e.timed_out, &e.why)))?;
    let mut client = client(io);
    match tokio::time::timeout(within, client.connect(&own.token)).await {
        Ok(Ok(Ok(()))) => Ok(client),
        Ok(Ok(Err(reason))) => {
            if crate::live::token_trouble(&reason) {
                own.refused().await;
            }
            Err(NotOpened::Refused(format!("{} refused the {what}: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.'))))
        }
        Ok(Err(_)) => Err(NotOpened::Closed),
        Err(_) => Err(NotOpened::Silent(format!("{} did not answer the request for recordings.", r.name))),
    }
}

/// A place among the six requests the management server gets at once (`MAX_PARALLEL` of
/// milestone.rs), held until it is dropped: the sign-in for the recording servers counts
/// among them like every other request.
async fn management_slot() -> Res<tokio::sync::SemaphorePermit<'static>> {
    crate::milestone::slot().await.ok_or_else(|| MsError::new("The connection was closed"))
}

/// The word of the breaker of the management server while it holds, as milestone.rs says it
/// (`MsError::retry_in` reads the seconds back out of it).
fn held_back(ms: &Milestone) -> Option<MsError> {
    ms.breaker().wait().map(|seconds| MsError { message: format!("{NOT_ANSWERING}{} s.", seconds.max(1)), status: Some(503), bad_login: false })
}

/// One `Login` at the management server, with the login token of the service. A login token
/// that ran out is asked for again, once. Answers the reply and when the login token runs out.
/// It is a request to the management server like any other: not sent while its breaker holds,
/// and it waits for its place among the others.
async fn login(ms: &Milestone, instance_id: &str, current: &str) -> Res<(Login, Instant)> {
    let url = format!("{}{LOGIN_PATH}", ms.base());
    let mut fresh = false;
    loop {
        if let Some(held) = held_back(ms) {
            return Err(held);
        }
        let (access, expires) = ms.token_expiring(fresh).await?;
        let _slot = management_slot().await?;
        // The breaker may have closed the door while this waited for its place.
        if let Some(held) = held_back(ms) {
            return Err(held);
        }
        let request = ms.http().post(&url).bearer_auth(access).header("Content-Type", "text/xml; charset=utf-8").header("SOAPAction", format!("{COMMAND_NS}/IServerCommandService/Login")).body(login_envelope(instance_id, current));
        let resp = request.send().await.map_err(|e| ms.unreachable(&e))?;
        let status = resp.status().as_u16();
        let body = resp.text().await.map_err(|e| ms.unreachable(&e))?;
        if status == 401 && !fresh {
            fresh = true;
            continue;
        }
        // Whatever the server says about a renewal, the token it was asked with is not repeated.
        return read_login(status, &body).map(|l| (l, expires)).map_err(|mut e| {
            if !current.is_empty() {
                e.message = e.message.replace(current, "<token>");
            }
            e
        });
    }
}

/// One call of the management server's `ServerCommandService` (bookmarks, 6.13) with the login of
/// `ms` and `token`, the token of `Login` of that same login: so Milestone decides what it may do.
/// Like any request to the management server: not sent while its breaker holds, one place of the
/// login's four and one of the six, 20 s at most, one log line (DEBUG for a read). Answers the reply, or Milestone's fault
/// as the error, without the token in it.
pub async fn server_command(ms: &Milestone, method: &str, token: &str, inner: &str, read: bool) -> Res<String> {
    let url = format!("{}{LOGIN_PATH}", ms.base());
    let body = format!("<s:Envelope xmlns:s=\"{SOAP}\"><s:Body><{method} xmlns=\"{COMMAND_NS}\"><token>{}</token>{inner}</{method}></s:Body></s:Envelope>", xml_escape(token));
    let started = Instant::now();
    let mut fresh = false;
    let answer = loop {
        if let Some(held) = held_back(ms) {
            return Err(held);
        }
        let (access, _) = ms.token_expiring(fresh).await?;
        // The login's own share first, as for its REST requests: one user cannot hold all six.
        let _places = ms.places().await?;
        let request = ms.http().post(&url).bearer_auth(access).header("Content-Type", "text/xml; charset=utf-8").header("SOAPAction", format!("{COMMAND_NS}/IServerCommandService/{method}")).body(body.clone());
        let sent = tokio::time::timeout(Duration::from_secs(20), async {
            let resp = request.send().await?;
            let status = resp.status().as_u16();
            Ok::<_, reqwest::Error>((status, resp.text().await?))
        });
        match sent.await {
            Err(_) => break Err(MsError { message: "The management server did not answer in time".into(), status: Some(504), bad_login: false }),
            Ok(Err(e)) => break Err(ms.unreachable(&e)),
            Ok(Ok((401, _))) if !fresh => fresh = true,
            Ok(Ok((status, text))) => {
                let said = parse(&text).and_then(|d| fault(&d));
                break match said {
                    Some(said) => Err(MsError { message: said.replace(token, "<token>"), status: Some(if status == 200 { 500 } else { status }), bad_login: false }),
                    None if status == 200 => Ok(text),
                    None => Err(MsError { message: format!("the management server answered {status}"), status: Some(status), bad_login: false }),
                };
            }
        }
    };
    let took = started.elapsed().as_millis();
    match &answer {
        Ok(_) if read => crate::debug!("SOAP {method} ok ms={took} {}", ms.tag()),
        Ok(_) => crate::info!("SOAP {method} ok ms={took} {}", ms.tag()),
        Err(e) => crate::warn!("SOAP {method} failed ms={took} {} {}", ms.tag(), crate::log::kv("said", &e.message)),
    }
    answer
}

// ---------- the recording servers and their addresses

/// One recording server. `host`, `port` and `tls` are where it listens, for HTTP and for the
/// image socket alike; `uri` is the same as an address. Empty when Milestone gives none.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recorder {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub uri: String,
    /// The recording server encrypts: SOAP goes over https, and the image socket speaks TLS
    /// from the first byte, on the same port.
    pub tls: bool,
    pub version: String,
}

/// Host, port and whether encrypted, of an address as a recording server publishes it. Only
/// http and https with a host count. Without a port it is 7563 (as in MilestoneMobile).
fn web_address(raw: &str) -> Option<(String, u16, bool)> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let tls = match url.scheme() {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let host = url.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() {
        return None;
    }
    Some((host, url.port().unwrap_or(DEFAULT_PORT), tls))
}

/// Where a recording server listens: `activeWebServerUri`, else `webServerUri`, else
/// `http://{hostName}:7563/` (the rule of the System Status plugin).
pub fn address(active_web_server_uri: &str, web_server_uri: &str, host_name: &str) -> Option<(String, u16, bool)> {
    web_address(active_web_server_uri).or_else(|| web_address(web_server_uri)).or_else(|| {
        let host = host_name.trim();
        if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control() || "/\\@?#[]".contains(c)) {
            return None;
        }
        web_address(&format!("http://{}:{DEFAULT_PORT}/", if host.contains(':') { format!("[{host}]") } else { host.to_string() }))
    })
}

fn base_uri(host: &str, port: u16, tls: bool) -> String {
    let host = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    format!("{}://{host}:{port}/", if tls { "https" } else { "http" })
}

/// A field of an item of the configuration API as text, whatever case its name is written in
/// and whether it is text, a number or a flag.
pub(crate) fn field(item: &Value, name: &str) -> String {
    let value = item.get(name).or_else(|| item.as_object().and_then(|o| o.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v)));
    match value {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// The recording servers out of what `GET recordingServers` lists, by name. What is not an
/// item is left out; an item without an address stays, with nowhere to ask.
pub fn directory(list: &[Value]) -> Vec<Recorder> {
    let mut all: Vec<Recorder> = list
        .iter()
        .filter(|item| item.is_object())
        .map(|item| {
            let (host, port, tls) = address(&field(item, "activeWebServerUri"), &field(item, "webServerUri"), &field(item, "hostName")).unwrap_or_default();
            let id = field(item, "id");
            let name = [field(item, "name"), field(item, "displayName"), field(item, "hostName"), id.clone()].into_iter().find(|n| !n.is_empty()).unwrap_or_default();
            Recorder { uri: if host.is_empty() { String::new() } else { base_uri(&host, port, tls) }, id, name, enabled: !field(item, "enabled").eq_ignore_ascii_case("false"), host, port, tls, version: field(item, "version") }
        })
        .collect();
    all.sort_by_key(|r| r.name.to_lowercase());
    all
}

// ---------- certificates: one decision for everything that talks to a recording server

/// Whether a recording server is believed without a certificate this computer trusts: as the
/// management server is, by "Accept untrusted certificates" of the connection. A certificate
/// is checked against the host name the recording server publishes (`Recorder::host`), also
/// when it is reached by another address. A TLS socket to come (the image server) takes the
/// same two things: `accept_untrusted` and that host name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
    pub accept_untrusted: bool,
}

impl Trust {
    pub fn of(settings: Option<&ConnectionSettings>) -> Trust {
        Trust { accept_untrusted: settings.is_some_and(|s| s.accept_invalid_certificates) }
    }

    /// The HTTP client for the SOAP calls. With `pin`, the host is reached at these addresses
    /// while its name stays the one in the address and in the certificate check.
    pub fn http(self, pin: Option<(&str, &[SocketAddr])>) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder()
            .danger_accept_invalid_certs(self.accept_untrusted)
            .danger_accept_invalid_hostnames(self.accept_untrusted)
            .no_proxy() // a recording server is reached directly or not at all
            .redirect(reqwest::redirect::Policy::none()) // a token in a body goes to the address it was meant for, nowhere else
            .timeout(PROBE_TIMEOUT)
            .connect_timeout(PROBE_TIMEOUT);
        if let Some((host, addresses)) = pin {
            builder = builder.resolve_to_addrs(host, addresses);
        }
        builder.build().map_err(|e| format!("Could not set up the connection: {e}"))
    }
}

// ---------- whether a recording server could be reached

/// How long a recording server is left alone after this many failures in a row: 10 and 20 seconds,
/// so that a busy one is asked again soon (the system status shows it down only after three, 2.6),
/// then a minute, then five minutes.
pub fn back_off(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 => 0,
        1 => 10,
        2 => 20,
        3 => 60,
        _ => 300,
    })
}

/// What is known about reaching one recording server. Written by whoever talks to it.
#[derive(Debug, Clone, Default)]
pub struct Reach {
    pub last_ok: Option<DateTime<Utc>>,
    /// Why the last try failed, as a sentence. None after one that worked.
    pub last_error: Option<String>,
    failures: u32,
    wait_until: Option<Instant>,
}

impl Reach {
    fn ok(&mut self) {
        *self = Reach { last_ok: Some(Utc::now()), ..Reach::default() };
    }

    fn failed(&mut self, sentence: &str) {
        self.failures = self.failures.saturating_add(1);
        self.last_error = Some(sentence.to_string());
        self.wait_until = Some(Instant::now() + back_off(self.failures));
    }

    /// How long it is left alone still. Something that asks by itself keeps to this; a person
    /// who presses a button is answered at once.
    pub fn wait(&self) -> Option<Duration> {
        self.wait_until.map(|until| until.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero())
    }
}

// ---------- GetRecorderStatus

/// What a recording server says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub attach: String,
    pub connection: String,
}

impl State {
    /// Attached to the management server and connected to it.
    pub fn ok(&self) -> bool {
        self.attach.eq_ignore_ascii_case("Attached") && self.connection.eq_ignore_ascii_case("Connected")
    }
}

/// What came of asking one recording server.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    State(State),
    /// The token was not taken: worth one more try with a new one.
    Refused(String),
    Failed(String),
}

/// Reads the reply of `GetRecorderStatus`: `GetRecorderStatusResult` with `AttachState` and
/// `ConnectionState`. `name` is the recording server in the sentences.
pub fn read_status(name: &str, status: u16, body: &str) -> Reply {
    let doc = parse(body);
    if let Some(said) = doc.as_ref().and_then(fault) {
        if is_refusal(status, &said) {
            return Reply::Refused(refused(name, &said));
        }
        return Reply::Failed(format!("{name} answered with a fault: {said}"));
    }
    match status {
        200..=299 => {}
        401 | 403 => return Reply::Refused(refused(name, &status.to_string())),
        404 => return Reply::Failed(format!("{name} has no status service at this address (404). Is this the port of the recording server?")),
        _ => {
            let said = cut(body);
            return Reply::Failed(format!("{name} could not say how it is ({status}){}{said}", if said.is_empty() { "" } else { ": " }));
        }
    }
    let state = doc.as_ref().and_then(|d| first(d.root(), "GetRecorderStatusResult")).and_then(|r| Some(State { attach: child(r, "AttachState")?, connection: child(r, "ConnectionState")? }));
    match state {
        Some(state) => Reply::State(state),
        None => Reply::Failed(format!("{name} gave an answer that is not a status. Is this the port of the recording server?")),
    }
}

/// How a recording server words a token it does not take is not confirmed yet.
fn is_refusal(status: u16, said: &str) -> bool {
    let low = said.to_lowercase();
    matches!(status, 401 | 403) || low.contains("token") || low.contains("unauthori") || low.contains("not authori") || low.contains("access denied")
}

fn refused(name: &str, said: &str) -> String {
    format!("{name} did not accept the token of the service ({said}). The login of the service may not be allowed to see this recording server.")
}

// ---------- storage, device status and stream statistics

/// Why a call other than `GetRecorderStatus` gave nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// The token was not taken: worth one more try with a new one.
    Refused(String),
    Failed(String),
}

/// One storage of a recording server as `GetRecordingStorageStatus` or `GetArchiveStorageStatus` gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StorageStatus {
    pub id: String,
    pub name: String,
    pub path: String,
    pub available: bool,
    pub used: u64,
    pub free: u64,
}

/// One camera as `GetCurrentDeviceStatus` gives it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceStatus {
    pub id: String,
    pub enabled: bool,
    pub started: bool,
    pub error: bool,
    pub not_licensed: bool,
    pub no_connection: bool,
    pub recording: bool,
    pub motion: bool,
    pub overflow: bool,
    pub writing_gop: bool,
    pub db_move: bool,
    pub db_repair: bool,
}

/// One input or output as `GetCurrentDeviceStatus` gives it. `state` is Milestone's word: measured on 2026 R2
/// `Activated` and `NotAvailable`; `Deactivated` is the likely word for one that is off [U].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IoDeviceStatus {
    pub id: String,
    pub output: bool,
    pub enabled: bool,
    pub started: bool,
    pub error: bool,
    pub not_licensed: bool,
    pub no_connection: bool,
    pub state: String,
}

/// One stream of a camera as `GetVideoDeviceStatistics` gives it. `bps` is bytes per second: Milestone's `BPS` is bits
/// per second ([M] 2026 R2: eight times `ImageSizeInBytes` × `FPS` on every stream), divided by 8 when it is read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreamStatistics {
    pub id: String,
    pub name: String,
    pub recording: bool,
    pub live: bool,
    pub live_default: bool,
    pub bps: u64,
    pub fps: f64,
    /// None when the recording server knows no resolution (no picture yet).
    pub size: Option<(u32, u32)>,
    pub format: String,
    pub image_bytes: u64,
    pub fps_requested: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeviceStatistics {
    pub id: String,
    pub used: u64,
    pub streams: Vec<StreamStatistics>,
}

fn flag(node: Node, local: &str) -> bool {
    child(node, local).is_some_and(|t| t.eq_ignore_ascii_case("true") || t == "1")
}

fn number<T: std::str::FromStr + Default>(node: Node, local: &str) -> T {
    child(node, local).and_then(|t| t.parse().ok()).unwrap_or_default()
}

/// The elements named `item` of the answer to `method`, after everything that makes it no
/// answer: a fault, a status that is not success, something that is not the reply to this call.
/// An answer without any item is an empty list.
fn answered<T>(name: &str, method: &str, item: &str, status: u16, body: &str, read: impl Fn(Node) -> T) -> Result<Vec<T>, Trouble> {
    let doc = parse(body);
    if let Some(said) = doc.as_ref().and_then(fault) {
        return Err(if is_refusal(status, &said) { Trouble::Refused(refused(name, &said)) } else { Trouble::Failed(format!("{name} answered {method} with a fault: {said}")) });
    }
    match status {
        200..=299 => {}
        401 | 403 => return Err(Trouble::Refused(refused(name, &status.to_string()))),
        404 => return Err(Trouble::Failed(format!("{name} has no status service at this address (404). Is this the port of the recording server?"))),
        _ => {
            let said = cut(body);
            return Err(Trouble::Failed(format!("{name} did not answer {method} ({status}){}{said}", if said.is_empty() { "" } else { ": " })));
        }
    }
    let response = format!("{method}Response");
    match doc.as_ref().and_then(|d| first(d.root(), &response)) {
        Some(response) => Ok(response.descendants().filter(|n| n.is_element() && n.tag_name().name() == item).map(read).collect()),
        None => Err(Trouble::Failed(format!("{name} gave an answer to {method} that is not one. Is this the port of the recording server?"))),
    }
}

/// Reads the reply of `GetRecordingStorageStatus` or `GetArchiveStorageStatus` (`method`).
pub fn read_storages(name: &str, method: &str, status: u16, body: &str) -> Result<Vec<StorageStatus>, Trouble> {
    answered(name, method, "StorageStatus", status, body, |n| StorageStatus {
        id: child(n, "StorageId").unwrap_or_default().to_lowercase(),
        name: child(n, "Name").unwrap_or_default(),
        path: child(n, "Path").unwrap_or_default(),
        available: flag(n, "Available"),
        used: number(n, "UsedSpaceInBytes"),
        free: number(n, "FreeSpaceInBytes"),
    })
}

/// Reads the reply of `GetCurrentDeviceStatus`: the cameras of it. A flag that is missing is off.
pub fn read_device_status(name: &str, status: u16, body: &str) -> Result<Vec<DeviceStatus>, Trouble> {
    answered(name, "GetCurrentDeviceStatus", "CameraDeviceStatus", status, body, |n| DeviceStatus {
        id: child(n, "DeviceId").unwrap_or_default().to_lowercase(),
        enabled: flag(n, "Enabled"),
        started: flag(n, "Started"),
        error: flag(n, "Error"),
        not_licensed: flag(n, "ErrorNotLicensed"),
        no_connection: flag(n, "ErrorNoConnection"),
        recording: flag(n, "Recording"),
        motion: flag(n, "Motion"),
        overflow: flag(n, "ErrorOverflow"),
        writing_gop: flag(n, "ErrorWritingGop"),
        db_move: flag(n, "DbMoveInProgress"),
        db_repair: flag(n, "DbRepairInProgress"),
    })
}

/// Reads the reply of `GetCurrentDeviceStatus`: its inputs, then its outputs. A flag that is missing is off.
pub fn read_io_status(name: &str, status: u16, body: &str) -> Result<Vec<IoDeviceStatus>, Trouble> {
    let read = |output: bool| move |n: Node| IoDeviceStatus {
        id: child(n, "DeviceId").unwrap_or_default().to_lowercase(),
        output,
        enabled: flag(n, "Enabled"),
        started: flag(n, "Started"),
        error: flag(n, "Error"),
        not_licensed: flag(n, "ErrorNotLicensed"),
        no_connection: flag(n, "ErrorNoConnection"),
        state: child(n, "State").unwrap_or_default().trim().to_string(),
    };
    let mut all = answered(name, "GetCurrentDeviceStatus", "InputDeviceStatus", status, body, read(false))?;
    all.extend(answered(name, "GetCurrentDeviceStatus", "OutputDeviceStatus", status, body, read(true))?);
    Ok(all)
}

/// Reads the reply of `GetVideoDeviceStatistics`. A stream may come without `ImageResolution`.
pub fn read_device_statistics(name: &str, status: u16, body: &str) -> Result<Vec<DeviceStatistics>, Trouble> {
    answered(name, "GetVideoDeviceStatistics", "VideoDeviceStatistics", status, body, |n| DeviceStatistics {
        id: child(n, "DeviceId").unwrap_or_default().to_lowercase(),
        used: number(n, "UsedSpaceInBytes"),
        streams: n
            .children()
            .filter(|a| a.is_element() && a.tag_name().name() == "VideoStreamStatisticsArray")
            .flat_map(|a| a.children().filter(|s| s.is_element() && s.tag_name().name() == "VideoStreamStatistics"))
            .map(|s| StreamStatistics {
                id: child(s, "StreamId").unwrap_or_default().to_lowercase(),
                name: child(s, "Name").unwrap_or_default(),
                recording: flag(s, "RecordingStream"),
                live: flag(s, "LiveStream"),
                live_default: flag(s, "LiveStreamDefault"),
                bps: number::<u64>(s, "BPS") / 8,
                fps: number(s, "FPS"),
                size: s.children().find(|r| r.is_element() && r.tag_name().name() == "ImageResolution").and_then(|r| Some((child(r, "Width")?.parse().ok()?, child(r, "Height")?.parse().ok()?))),
                format: child(s, "VideoFormat").unwrap_or_default(),
                image_bytes: number(s, "ImageSizeInBytes"),
                fps_requested: number(s, "FPSRequested"),
            })
            .collect(),
    })
}

/// Why a request did not get an answer, as a sentence with the address that was tried.
pub fn unreachable(name: &str, address: &str, timed_out: bool, why: &str) -> String {
    let low = why.to_lowercase();
    if low.contains("certificate") || low.contains("trust") {
        return format!("The certificate of {name} at {address} is not trusted by this computer: {}. Switch on \"Accept untrusted certificates\" under General to talk to it anyway.", why.trim_end_matches('.'));
    }
    if timed_out {
        return unanswered(name, address, PROBE_TIMEOUT);
    }
    format!("{name} is not reachable at {address}: {}. OpenXClient needs a direct network path to the recording server on this port.", why.trim_end_matches('.'))
}

fn unanswered(name: &str, address: &str, within: Duration) -> String {
    format!("{name} did not answer at {address} within {} seconds. OpenXClient needs a direct network path to the recording server on this port.", within.as_secs())
}

/// The same for a request that was given `within` for its answer (a connection has `PROBE_TIMEOUT` whatever the call).
fn transport(name: &str, address: &str, e: &reqwest::Error, within: Duration) -> String {
    if e.is_timeout() && !e.is_connect() {
        return unanswered(name, address, within);
    }
    let mut why = e.to_string();
    let mut source = e.source();
    while let Some(inner) = source {
        why = inner.to_string();
        source = inner.source();
    }
    unreachable(name, address, e.is_timeout(), &why)
}

/// The host in the address of the management server.
fn management_host(base: &str) -> Option<String> {
    reqwest::Url::parse(base).ok()?.host_str().map(|h| h.trim_start_matches('[').trim_end_matches(']').to_string()).filter(|h| !h.is_empty())
}

/// What a name resolved to, and when; a name that did not resolve too. Windows takes about 2.6 s to give up on a
/// short name it does not know [M], and every call to a recording server reached through the management server's host
/// paid that wait before. Keyed by name and port, forgotten after `RESOLVED_FOR` (`UNRESOLVED_FOR` for a name that did not resolve), at most `RESOLVED_AT_MOST` names.
type Resolved = HashMap<(String, u16), (Instant, Vec<SocketAddr>)>;
static RESOLVED: LazyLock<Mutex<Resolved>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const RESOLVED_FOR: Duration = Duration::from_secs(300);
/// A name that did not resolve is asked again sooner: one failed lookup must not hold a recording server back for long.
const UNRESOLVED_FOR: Duration = Duration::from_secs(30);
const RESOLVED_AT_MOST: usize = 256;

pub(crate) async fn resolve(host: &str, port: u16) -> Vec<SocketAddr> {
    let key = (host.to_lowercase(), port);
    if let Some((at, found)) = RESOLVED.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if at.elapsed() < if found.is_empty() { UNRESOLVED_FOR } else { RESOLVED_FOR } {
            return found.clone();
        }
    }
    let found: Vec<SocketAddr> = match tokio::time::timeout(PROBE_TIMEOUT, tokio::net::lookup_host((host, port))).await {
        Ok(Ok(found)) => found.collect(),
        _ => vec![],
    };
    let mut all = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|_, (at, _)| at.elapsed() < RESOLVED_FOR);
    if all.len() >= RESOLVED_AT_MOST {
        all.clear();
    }
    all.insert(key, (Instant::now(), found.clone()));
    found
}

/// One recording server as it was checked: the address that was asked, and the state or why
/// there is none.
#[derive(Debug, Clone, PartialEq)]
pub struct Checked {
    pub address: String,
    /// The host that stood in for a name that does not resolve.
    pub via: Option<String>,
    pub state: Option<State>,
    pub error: Option<String>,
    pub at: DateTime<Utc>,
}

impl Checked {
    pub fn ok(&self) -> bool {
        self.state.as_ref().is_some_and(State::ok)
    }

    /// For the page: `attach`, `connection`, `ok`, or `error`; `address`, `via` and `checked`.
    pub fn json(&self) -> Value {
        json!({
            "address": self.address, "via": self.via, "ok": self.ok(), "error": self.error, "checked": self.at.to_rfc3339(),
            "attach": self.state.as_ref().map(|s| s.attach.clone()), "connection": self.state.as_ref().map(|s| s.connection.clone()),
        })
    }
}

/// The client for one recording server, with the setting and the addresses it was made for.
type Pinned = (Trust, Vec<SocketAddr>, reqwest::Client);
type Gate = Arc<tokio::sync::Mutex<Option<(Instant, Checked)>>>;

/// The token, the HTTP clients and what is known about reaching each recording server. The
/// list of recording servers itself is kept by the connection (`Conn::recorders`).
pub struct Recorders {
    conn: Arc<Conn>,
    pub token: Arc<VmsToken>,
    reach: Mutex<HashMap<String, Reach>>,
    gates: Mutex<HashMap<String, Gate>>,
    http: Mutex<Option<(Trust, reqwest::Client)>>,
    /// The clients for recording servers reached at other addresses than their names give, per
    /// name: made anew only when the addresses or the setting change.
    pinned: Mutex<HashMap<String, Pinned>>,
    pub(crate) patience: Patience,
}

impl Recorders {
    pub fn new(conn: Arc<Conn>, store: Arc<Store>) -> Recorders {
        Recorders { token: Arc::new(VmsToken::new(conn.clone(), store)), conn, reach: Mutex::new(HashMap::new()), gates: Mutex::new(HashMap::new()), http: Mutex::new(None), pinned: Mutex::new(HashMap::new()), patience: Patience::default() }
    }

    pub fn trust(&self) -> Trust {
        Trust::of(self.conn.settings().as_ref())
    }

    /// The client for recording servers whose names resolve: one, as long as the setting stays.
    pub(crate) fn http(&self, trust: Trust) -> Result<reqwest::Client, String> {
        let mut kept = self.http.lock().unwrap();
        if let Some((of, client)) = kept.as_ref() {
            if *of == trust {
                return Ok(client.clone());
            }
        }
        let client = trust.http(None)?;
        *kept = Some((trust, client.clone()));
        Ok(client)
    }

    /// The client that reaches `host` (in small letters) at `addresses`: kept while both and the setting stay.
    pub(crate) fn http_pinned(&self, trust: Trust, host: &str, addresses: &[SocketAddr]) -> Result<reqwest::Client, String> {
        let mut kept = self.pinned.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, client)) = kept.get(host).filter(|(of, at, _)| *of == trust && at == addresses) {
            return Ok(client.clone());
        }
        let client = trust.http(Some((host, addresses)))?;
        kept.insert(host.to_string(), (trust, addresses.to_vec(), client.clone()));
        Ok(client)
    }

    /// The addresses of a recording server, and the host that stands in for it when this computer
    /// cannot resolve its name: the host of the management server, on the same port.
    pub(crate) async fn addresses(&self, r: &Recorder) -> Result<(Vec<SocketAddr>, Option<String>), String> {
        let at = |host: String| async move {
            match host.parse::<std::net::IpAddr>() {
                Ok(ip) => vec![SocketAddr::new(ip, r.port)],
                Err(_) => resolve(&host, r.port).await,
            }
        };
        let own = at(r.host.clone()).await;
        if !own.is_empty() {
            return Ok((own, None));
        }
        let stand_in = self.conn.client().and_then(|ms| management_host(ms.base())).filter(|h| !h.eq_ignore_ascii_case(&r.host));
        if let Some(host) = stand_in {
            let through = at(host.clone()).await;
            if !through.is_empty() {
                return Ok((through, Some(host)));
            }
        }
        Err(unreachable(&r.name, &r.uri, false, &format!("the name {} is not known to this computer", r.host)))
    }

    pub fn reach(&self, id: &str) -> Reach {
        self.reach.lock().unwrap().get(&id.to_lowercase()).cloned().unwrap_or_default()
    }

    /// A recording server at a new address: what was learned at the old one does not hold it back.
    pub fn forget_reach(&self, id: &str) {
        self.reach.lock().unwrap().remove(&id.to_lowercase());
    }

    /// For whoever talked to a recording server: it answered.
    pub fn note_ok(&self, id: &str) {
        self.reach.lock().unwrap().entry(id.to_lowercase()).or_default().ok();
    }

    /// For whoever talked to a recording server: it did not, and why.
    pub fn note_failed(&self, id: &str, sentence: &str) {
        self.reach.lock().unwrap().entry(id.to_lowercase()).or_default().failed(sentence);
    }

    /// Asks one recording server how it is, now. One request at a time per recording server,
    /// four recording servers at once; whoever waited for a request that just came back gets
    /// its answer. Asked by a person: a recording server that is being left alone is asked anyway.
    pub async fn check(&self, r: &Recorder) -> Checked {
        let gate = self.gates.lock().unwrap().entry(r.id.to_lowercase()).or_default().clone();
        let mut last = gate.lock().await;
        if let Some((at, checked)) = last.as_ref() {
            if at.elapsed() < ANSWER_FOR {
                return checked.clone();
            }
        }
        let checked = self.check_now(r).await;
        *last = Some((Instant::now(), checked.clone()));
        checked
    }

    async fn check_now(&self, r: &Recorder) -> Checked {
        let failed = |address: &str, via: Option<String>, error: String| Checked { address: address.to_string(), via, state: None, error: Some(error), at: Utc::now() };
        if r.uri.is_empty() {
            return failed("", None, format!("Milestone gives no address for {}.", r.name));
        }
        let Ok(_slot) = SLOTS.acquire().await else { return failed(&r.uri, None, "The connection was closed".into()) };
        // Without a token the recording server is not asked, and nothing is noted about reaching it.
        let token = match self.token.get().await {
            Ok(token) => token,
            Err(e) => return failed(&r.uri, None, e.message),
        };
        let started = Instant::now();
        let (reply, via) = self.ask(r, &token).await;
        let reply = match reply {
            // A token that ran out early: one new one, one more try.
            Reply::Refused(said) => match self.token.refused(&token).await {
                Ok(fresh) if fresh != token => self.ask(r, &fresh).await.0,
                _ => Reply::Refused(said),
            },
            other => other,
        };
        let ms = started.elapsed().as_millis();
        crate::statistics::recorder_call(&r.id, ms as u64, matches!(reply, Reply::State(_)));
        match reply {
            Reply::State(state) => {
                crate::debug!("GetRecorderStatus ok recorder={} ms={ms} {} {}", r.id, crate::log::kv("attach", &state.attach.to_string()), crate::log::kv("connection", &state.connection.to_string()));
                crate::log::recovered("recorders", &format!("status {}", r.id), &format!("GetRecorderStatus recorder={} {}", r.id, crate::log::kv("name", &r.name)));
                self.note_ok(&r.id);
                Checked { address: r.uri.clone(), via, state: Some(state), error: None, at: Utc::now() }
            }
            Reply::Refused(said) | Reply::Failed(said) => {
                crate::log::trouble("recorders", &format!("status {}", r.id), &format!("GetRecorderStatus failed recorder={} {} ms={ms} {}", r.id, crate::log::kv("name", &r.name), crate::log::kv("said", &said)));
                self.note_failed(&r.id, &said);
                failed(&r.uri, via, said)
            }
        }
    }

    /// One `GetRecorderStatus`.
    async fn ask(&self, r: &Recorder, token: &str) -> (Reply, Option<String>) {
        let (sent, via) = self.post(r, "GetRecorderStatus", status_envelope(token), self.patience.status).await;
        let reply = match sent {
            Ok((status, body)) => read_status(&r.name, status, &body),
            Err(said) => Reply::Failed(said),
        };
        (reply, via)
    }

    /// One call of the status service: the status and the body of the answer, or why there is
    /// none. A name that does not resolve here is reached through the host of the management
    /// server, which is then named in the second value.
    async fn post(&self, r: &Recorder, method: &str, envelope: String, within: Duration) -> (Result<(u16, String), String>, Option<String>) {
        self.post_to(r, STATUS_PATH, STATUS_NS, method, envelope, within).await
    }

    /// The same for any SOAP service of a recording server (command.rs has the other one). `within` is how long the
    /// answer may take, the one place a request to a recording server gets its limit: `patience.status` for the
    /// quick question, `patience.call` for everything else. The shared client stays one.
    pub(crate) async fn post_to(&self, r: &Recorder, path: &str, namespace: &str, method: &str, envelope: String, within: Duration) -> (Result<(u16, String), String>, Option<String>) {
        if r.uri.is_empty() {
            return (Err(format!("Milestone gives no address for {}.", r.name)), None);
        }
        let trust = self.trust();
        let (addresses, via) = match self.addresses(r).await {
            Ok(found) => found,
            Err(text) => return (Err(text), None),
        };
        let client = if via.is_some() { self.http_pinned(trust, &r.host.to_lowercase(), &addresses) } else { self.http(trust) };
        let client = match client {
            Ok(client) => client,
            Err(e) => return (Err(e), via),
        };
        let tried = match &via {
            Some(host) => format!("{} (through {host})", r.uri),
            None => r.uri.clone(),
        };
        let request = client.post(format!("{}{path}", r.uri)).timeout(within).header("Content-Type", "text/xml; charset=utf-8").header("SOAPAction", format!("\"{namespace}/{method}\"")).body(envelope);
        let sent = match request.send().await {
            Err(e) => Err(transport(&r.name, &tried, &e, within)),
            Ok(resp) => {
                let status = resp.status().as_u16();
                resp.text().await.map(|body| (status, body)).map_err(|e| transport(&r.name, &tried, &e, within))
            }
        };
        (sent, via)
    }

    /// Any other call than `GetRecorderStatus`, for what asks by itself (the system status): one
    /// request at a time per recording server and four recording servers at once, as `check`.
    /// A token that is refused is renewed once and the call made again. Without a token nothing is asked and
    /// nothing noted. **A call that fails says nothing about the recording server by itself**: it is asked the
    /// quick question then (`GetRecorderStatus`, `patience.status`), and only when that fails too is the failure
    /// noted under `reach`, where it starts the long waits; one that answers it is up, and only this call gave
    /// nothing. Only what fails (once until it works again) or is slow is written into the log: these are asked
    /// every few seconds.
    async fn soap<T>(&self, r: &Recorder, method: &str, ids: Option<&[String]>, read: impl Fn(u16, &str) -> Result<T, Trouble>) -> Result<T, String> {
        if r.uri.is_empty() {
            return Err(format!("Milestone gives no address for {}.", r.name));
        }
        let gate = self.gates.lock().unwrap().entry(r.id.to_lowercase()).or_default().clone();
        let _one = gate.lock().await;
        let Ok(_slot) = SLOTS.acquire().await else { return Err("The connection was closed".into()) };
        let token = self.token.get().await.map_err(|e| e.message)?;
        let started = Instant::now();
        let read = &read;
        let once = |token: String| async move {
            match self.post(r, method, call_envelope(method, &token, ids), self.patience.call).await.0 {
                Ok((status, body)) => read(status, &body),
                Err(said) => Err(Trouble::Failed(said)),
            }
        };
        let mut result = once(token.clone()).await;
        if matches!(result, Err(Trouble::Refused(_))) {
            if let Ok(fresh) = self.token.refused(&token).await {
                if fresh != token {
                    result = once(fresh).await;
                }
            }
        }
        let ms = started.elapsed().as_millis();
        crate::statistics::recorder_call(&r.id, ms as u64, result.is_ok());
        match result {
            Ok(value) => {
                if ms >= 1500 {
                    crate::warn!("{method} ok recorder={} {} ms={ms} slow=true", r.id, crate::log::kv("name", &r.name));
                }
                crate::log::recovered("recorders", &format!("{method} {}", r.id), &format!("{method} recorder={} {}", r.id, crate::log::kv("name", &r.name)));
                self.note_ok(&r.id);
                Ok(value)
            }
            Err(Trouble::Refused(said) | Trouble::Failed(said)) => {
                crate::log::trouble("recorders", &format!("{method} {}", r.id), &format!("{method} failed recorder={} {} ms={ms} {}", r.id, crate::log::kv("name", &r.name), crate::log::kv("said", &said)));
                let fresh = self.token.get().await.unwrap_or(token);
                match self.ask(r, &fresh).await.0 {
                    Reply::State(_) => self.note_ok(&r.id),
                    Reply::Refused(_) | Reply::Failed(_) => self.note_failed(&r.id, &said),
                }
                Err(said)
            }
        }
    }

    /// The storages of a recording server with how full they are: those it records to, or its archives.
    pub async fn storage_status(&self, r: &Recorder, archive: bool) -> Result<Vec<StorageStatus>, String> {
        let method = if archive { "GetArchiveStorageStatus" } else { "GetRecordingStorageStatus" };
        self.soap(r, method, None, |status, body| read_storages(&r.name, method, status, body)).await
    }

    /// How these cameras are, as the recording server sees them. At most 500 per call; without
    /// ids nothing is asked. The ids must be GUIDs: one that is not fails the whole call.
    pub async fn device_status(&self, r: &Recorder, ids: &[String]) -> Result<Vec<DeviceStatus>, String> {
        let mut all = vec![];
        for part in ids.chunks(MAX_IDS) {
            all.extend(self.soap(r, "GetCurrentDeviceStatus", Some(part), |status, body| read_device_status(&r.name, status, body)).await?);
        }
        Ok(all)
    }

    /// How these inputs and outputs are, as the recording server sees them: as `device_status`.
    pub async fn io_status(&self, r: &Recorder, ids: &[String]) -> Result<Vec<IoDeviceStatus>, String> {
        let mut all = vec![];
        for part in ids.chunks(MAX_IDS) {
            all.extend(self.soap(r, "GetCurrentDeviceStatus", Some(part), |status, body| read_io_status(&r.name, status, body)).await?);
        }
        Ok(all)
    }

    /// The streams of these cameras with their figures, and the space each camera uses.
    pub async fn device_statistics(&self, r: &Recorder, ids: &[String]) -> Result<Vec<DeviceStatistics>, String> {
        let mut all = vec![];
        for part in ids.chunks(MAX_IDS) {
            all.extend(self.soap(r, "GetVideoDeviceStatistics", Some(part), |status, body| read_device_statistics(&r.name, status, body)).await?);
        }
        Ok(all)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // The replies below are put together from the data contracts in RecorderStatusProxy.cs, from
    // what milestone_session.dart reads, and from how WCF and ASMX write SOAP 1.1. They are not
    // captured from a server.
    pub(crate) const LOGIN_REPLY: &str = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><LoginResponse xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><LoginResult xmlns:i=\"http://www.w3.org/2001/XMLSchema-instance\"><RegistrationTime>2026-12-10T09:15:02.1234567Z</RegistrationTime><TimeToLive><MicroSeconds>14400000000</MicroSeconds></TimeToLive><TimeToLiveLimited>false</TimeToLiveLimited><Token>TOKEN#0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9#vms//ServerConnector#</Token></LoginResult></LoginResponse></s:Body></s:Envelope>";
    const WCF_FAULT: &str = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><faultcode>s:Client</faultcode><faultstring xml:lang=\"en-US\">The user is not allowed to log in at this time &amp; place.</faultstring></s:Fault></s:Body></s:Envelope>";
    pub(crate) const STATUS_REPLY: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\"><soap:Body><GetRecorderStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetRecorderStatusResult><AttachState>Attached</AttachState><ConnectionState>Connected</ConnectionState></GetRecorderStatusResult></GetRecorderStatusResponse></soap:Body></soap:Envelope>";
    pub(crate) const ASMX_FAULT: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><soap:Fault><faultcode>soap:Server</faultcode><faultstring>Server was unable to process request. ---&gt; Invalid token</faultstring><detail /></soap:Fault></soap:Body></soap:Envelope>";


    // The three replies below are constructed too: the element names are those a probe saw on
    // 26.2 and those of the data contracts in RecorderStatusProxy.cs, the values are made up.
    pub(crate) const STORAGE_REPLY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\"><soap:Body><GetRecordingStorageStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetRecordingStorageStatusResult><StorageStatus><StorageId>44444444-0000-4000-8000-000000000001</StorageId><Name>Local default</Name><Path>C:\\MediaDatabase</Path><Available>true</Available><UsedSpaceInBytes>31418307979</UsedSpaceInBytes><FreeSpaceInBytes>793946741</FreeSpaceInBytes><Mounted>true</Mounted></StorageStatus></GetRecordingStorageStatusResult></GetRecordingStorageStatusResponse></soap:Body></soap:Envelope>";
    pub(crate) const NO_ARCHIVES_REPLY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetArchiveStorageStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetArchiveStorageStatusResult /></GetArchiveStorageStatusResponse></soap:Body></soap:Envelope>";
    pub(crate) const DEVICE_STATUS_REPLY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetCurrentDeviceStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetCurrentDeviceStatusResult><CameraDeviceStatusArray>\
<CameraDeviceStatus><Time>2026-12-10T09:15:02.123Z</Time><DeviceId>33333333-0000-4000-8000-000000000001</DeviceId><IsChange>false</IsChange><Enabled>true</Enabled><Started>true</Started><Error>false</Error><ErrorNotLicensed>false</ErrorNotLicensed><ErrorNoConnection>false</ErrorNoConnection><Recording>true</Recording><DbMoveInProgress>false</DbMoveInProgress><ErrorOverflow>false</ErrorOverflow><ErrorWritingGop>false</ErrorWritingGop><DbRepairInProgress>false</DbRepairInProgress><Motion>true</Motion></CameraDeviceStatus>\
<CameraDeviceStatus><Time>2026-12-10T09:15:02.123Z</Time><DeviceId>33333333-0000-4000-8000-000000000002</DeviceId><IsChange>false</IsChange><Enabled>true</Enabled><Started>true</Started><Error>true</Error><ErrorNotLicensed>false</ErrorNotLicensed><ErrorNoConnection>true</ErrorNoConnection><Recording>false</Recording><DbMoveInProgress>false</DbMoveInProgress><ErrorOverflow>false</ErrorOverflow><ErrorWritingGop>false</ErrorWritingGop><DbRepairInProgress>false</DbRepairInProgress><Motion>false</Motion></CameraDeviceStatus>\
</CameraDeviceStatusArray><InputDeviceStatusArray /><OutputDeviceStatusArray /><MicrophoneDeviceStatusArray /><SpeakerDeviceStatusArray /><MetadataDeviceStatusArray /></GetCurrentDeviceStatusResult></GetCurrentDeviceStatusResponse></soap:Body></soap:Envelope>";
    pub(crate) const DEVICE_STATISTICS_REPLY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><soap:Body><GetVideoDeviceStatisticsResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetVideoDeviceStatisticsResult>\
<VideoDeviceStatistics><DeviceId>33333333-0000-4000-8000-000000000001</DeviceId><UsedSpaceInBytes>1234567890</UsedSpaceInBytes><VideoStreamStatisticsArray>\
<VideoStreamStatistics><StreamId>28DC44C3-079F-4C94-8EC9-60363451EB40</StreamId><Name>Video stream 2</Name><RecordingStream>true</RecordingStream><LiveStream>false</LiveStream><LiveStreamDefault>false</LiveStreamDefault><LiveStreamRunAlways>false</LiveStreamRunAlways><BPS>98400</BPS><FPS>12.5</FPS><ImageResolution><Width>640</Width><Height>360</Height></ImageResolution><VideoFormat>JPEG</VideoFormat><ImageSizeInBytes>7872</ImageSizeInBytes><FPSRequested>15</FPSRequested></VideoStreamStatistics>\
<VideoStreamStatistics><StreamId>28dc44c3-079f-4c94-8ec9-60363451eb41</StreamId><Name>Video stream 1</Name><RecordingStream>false</RecordingStream><LiveStream>true</LiveStream><LiveStreamDefault>true</LiveStreamDefault><LiveStreamRunAlways>false</LiveStreamRunAlways><BPS>770000</BPS><FPS>25</FPS><ImageResolution><Width>1920</Width><Height>1080</Height></ImageResolution><VideoFormat>H264</VideoFormat><ImageSizeInBytes>30800</ImageSizeInBytes><FPSRequested>30</FPSRequested></VideoStreamStatistics>\
</VideoStreamStatisticsArray></VideoDeviceStatistics>\
<VideoDeviceStatistics><DeviceId>33333333-0000-4000-8000-000000000002</DeviceId><UsedSpaceInBytes>0</UsedSpaceInBytes><VideoStreamStatisticsArray><VideoStreamStatistics><StreamId>28dc44c3-079f-4c94-8ec9-60363451eb42</StreamId><Name>Video stream 1</Name><RecordingStream>true</RecordingStream><LiveStream>true</LiveStream><LiveStreamDefault>true</LiveStreamDefault><BPS>0</BPS><FPS>0</FPS><ImageSizeInBytes>0</ImageSizeInBytes><FPSRequested>0</FPSRequested></VideoStreamStatistics></VideoStreamStatisticsArray></VideoDeviceStatistics>\
<VideoDeviceStatistics><DeviceId>33333333-0000-4000-8000-000000000009</DeviceId><UsedSpaceInBytes>5</UsedSpaceInBytes></VideoDeviceStatistics>\
</GetVideoDeviceStatisticsResult></GetVideoDeviceStatisticsResponse></soap:Body></soap:Envelope>";

    #[test]
    fn a_call_carries_the_token_and_the_ids_and_nothing_else() {
        assert_eq!(call_envelope("GetRecordingStorageStatus", "TOKEN#1&2#", None), "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetRecordingStorageStatus xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><token>TOKEN#1&amp;2#</token></GetRecordingStorageStatus></soap:Body></soap:Envelope>");
        let none = call_envelope("GetCurrentDeviceStatus", "t", Some(&[]));
        assert!(none.contains("<token>t</token><deviceIds></deviceIds></GetCurrentDeviceStatus>"));
        let ids: Vec<String> = (0..MAX_IDS).map(|n| format!("33333333-0000-4000-8000-{n:012}")).collect();
        let many = call_envelope("GetVideoDeviceStatistics", "t", Some(&ids));
        let doc = parse(&many).unwrap();
        let call = first(doc.root(), "GetVideoDeviceStatistics").unwrap();
        assert_eq!(call.tag_name().namespace(), Some(STATUS_NS));
        let sent: Vec<String> = first(call, "deviceIds").unwrap().children().filter(|n| n.tag_name().name() == "guid").map(text).collect();
        assert_eq!(sent, ids);
        assert_eq!(call.children().filter(|n| n.is_element()).map(|n| n.tag_name().name().to_string()).collect::<Vec<_>>(), ["token", "deviceIds"]);
        // An id is text like any other: it cannot become an element.
        let sly = call_envelope("GetCurrentDeviceStatus", "t", Some(&["x</guid><guid>y".to_string()]));
        assert_eq!(parse(&sly).unwrap().descendants().filter(|n| n.tag_name().name() == "guid").count(), 1);
        // Ids go out in parts of at most 500.
        let parts = |n: usize| vec![String::new(); n].chunks(MAX_IDS).map(|p| p.len()).collect::<Vec<_>>();
        assert_eq!((parts(0), parts(1), parts(500), parts(501), parts(1201)), (vec![], vec![1], vec![500], vec![500, 1], vec![500, 500, 201]));
    }

    #[test]
    fn the_storage_reply_gives_every_storage() {
        let all = read_storages("Rec", "GetRecordingStorageStatus", 200, STORAGE_REPLY).unwrap();
        assert_eq!(all, [StorageStatus { id: "44444444-0000-4000-8000-000000000001".into(), name: "Local default".into(), path: "C:\\MediaDatabase".into(), available: true, used: 31_418_307_979, free: 793_946_741 }]);
        let two = STORAGE_REPLY.replace("</StorageStatus>", "</StorageStatus><StorageStatus><StorageId>44444444-0000-4000-8000-00000000000A</StorageId><Name>Gone &amp; lost</Name><Path /><Available>false</Available><UsedSpaceInBytes>0</UsedSpaceInBytes><FreeSpaceInBytes>nonsense</FreeSpaceInBytes></StorageStatus>");
        let all = read_storages("Rec", "GetRecordingStorageStatus", 200, &two).unwrap();
        assert_eq!(all[1], StorageStatus { id: "44444444-0000-4000-8000-00000000000a".into(), name: "Gone & lost".into(), path: String::new(), available: false, used: 0, free: 0 });
        // No archives: an empty element, or none at all.
        assert_eq!(read_storages("Rec", "GetArchiveStorageStatus", 200, NO_ARCHIVES_REPLY), Ok(vec![]));
        assert_eq!(read_storages("Rec", "GetArchiveStorageStatus", 200, &NO_ARCHIVES_REPLY.replace("<GetArchiveStorageStatusResult />", "")), Ok(vec![]));
        // The reply to another call is not an answer to this one.
        assert_eq!(read_storages("Rec", "GetArchiveStorageStatus", 200, STORAGE_REPLY), Err(Trouble::Failed("Rec gave an answer to GetArchiveStorageStatus that is not one. Is this the port of the recording server?".into())));
        assert!(matches!(read_storages("Rec", "GetRecordingStorageStatus", 200, "<html></html>"), Err(Trouble::Failed(_))));
        assert!(matches!(read_storages("Rec", "GetRecordingStorageStatus", 200, ""), Err(Trouble::Failed(_))));
    }

    #[test]
    fn the_device_status_reply_gives_every_camera() {
        let all = read_device_status("Rec", 200, DEVICE_STATUS_REPLY).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0], DeviceStatus { id: "33333333-0000-4000-8000-000000000001".into(), enabled: true, started: true, recording: true, motion: true, ..Default::default() });
        assert_eq!(all[1], DeviceStatus { id: "33333333-0000-4000-8000-000000000002".into(), enabled: true, started: true, error: true, no_connection: true, ..Default::default() });
        // As measured for a camera without a licence; the other flags one by one.
        let unlicensed = DEVICE_STATUS_REPLY.replacen("<Started>true</Started><Error>false</Error><ErrorNotLicensed>false</ErrorNotLicensed><ErrorNoConnection>false</ErrorNoConnection>", "<Started>false</Started><Error>true</Error><ErrorNotLicensed>true</ErrorNotLicensed><ErrorNoConnection>true</ErrorNoConnection>", 1);
        let first = read_device_status("Rec", 200, &unlicensed).unwrap().remove(0);
        assert!(first.enabled && !first.started && first.error && first.not_licensed && first.no_connection);
        let flags = DEVICE_STATUS_REPLY.replace("<DbMoveInProgress>false", "<DbMoveInProgress>true").replace("<ErrorOverflow>false", "<ErrorOverflow>True").replace("<ErrorWritingGop>false", "<ErrorWritingGop>true").replace("<DbRepairInProgress>false", "<DbRepairInProgress>true").replace("<DeviceId>33333333", "<DeviceId>AAAAAAAA");
        let first = read_device_status("Rec", 200, &flags).unwrap().remove(0);
        assert!(first.db_move && first.overflow && first.writing_gop && first.db_repair && first.id.starts_with("aaaaaaaa-"));
        // No cameras: an empty array, an empty result, no result.
        let (start, rest) = DEVICE_STATUS_REPLY.split_once("<CameraDeviceStatusArray>").unwrap();
        let end = rest.split_once("</CameraDeviceStatusArray>").unwrap().1;
        assert_eq!(read_device_status("Rec", 200, &format!("{start}<CameraDeviceStatusArray />{end}")), Ok(vec![]));
        let bare = "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetCurrentDeviceStatusResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetCurrentDeviceStatusResult /></GetCurrentDeviceStatusResponse></soap:Body></soap:Envelope>";
        assert_eq!(read_device_status("Rec", 200, bare), Ok(vec![]));
        assert_eq!(read_device_status("Rec", 200, &bare.replace("<GetCurrentDeviceStatusResult />", "")), Ok(vec![]));
        // A camera of which nothing is said has every flag off.
        let nothing = bare.replace("<GetCurrentDeviceStatusResult />", "<GetCurrentDeviceStatusResult><CameraDeviceStatusArray><CameraDeviceStatus><DeviceId>x</DeviceId></CameraDeviceStatus></CameraDeviceStatusArray></GetCurrentDeviceStatusResult>");
        assert_eq!(read_device_status("Rec", 200, &nothing), Ok(vec![DeviceStatus { id: "x".into(), ..Default::default() }]));
    }

    #[test]
    fn the_device_status_reply_gives_every_input_and_output_with_its_state() {
        let io = |kind: &str, id: &str, enabled: bool, started: bool, flags: (bool, bool, bool), state: &str| format!("<{kind}DeviceStatus><Time>2026-12-18T07:40:00.000Z</Time><DeviceId>{id}</DeviceId><IsChange>false</IsChange><Enabled>{enabled}</Enabled><Started>{started}</Started><Error>{}</Error><ErrorNotLicensed>{}</ErrorNotLicensed><ErrorNoConnection>{}</ErrorNoConnection><State>{state}</State></{kind}DeviceStatus>", flags.0, flags.1, flags.2);
        let reply = DEVICE_STATUS_REPLY
            .replace("<InputDeviceStatusArray />", &format!("<InputDeviceStatusArray>{}{}</InputDeviceStatusArray>", io("Input", "44444444-0000-4000-8000-00000000000A", true, true, (false, false, false), "Activated"), io("Input", "44444444-0000-4000-8000-00000000000b", true, true, (true, false, true), "NotAvailable")))
            .replace("<OutputDeviceStatusArray />", &format!("<OutputDeviceStatusArray>{}{}</OutputDeviceStatusArray>", io("Output", "55555555-0000-4000-8000-000000000001", true, true, (false, false, false), "Deactivated"), io("Output", "55555555-0000-4000-8000-000000000002", false, false, (false, true, false), "NotAvailable")));
        let all = read_io_status("Rec", 200, &reply).unwrap();
        assert_eq!(all, vec![
            IoDeviceStatus { id: "44444444-0000-4000-8000-00000000000a".into(), output: false, enabled: true, started: true, state: "Activated".into(), ..Default::default() },
            IoDeviceStatus { id: "44444444-0000-4000-8000-00000000000b".into(), output: false, enabled: true, started: true, error: true, no_connection: true, state: "NotAvailable".into(), ..Default::default() },
            IoDeviceStatus { id: "55555555-0000-4000-8000-000000000001".into(), output: true, enabled: true, started: true, state: "Deactivated".into(), ..Default::default() },
            IoDeviceStatus { id: "55555555-0000-4000-8000-000000000002".into(), output: true, not_licensed: true, state: "NotAvailable".into(), ..Default::default() },
        ]);
        // The cameras are not inputs or outputs, and a reply without any has none.
        assert_eq!(read_io_status("Rec", 200, DEVICE_STATUS_REPLY), Ok(vec![]));
        assert!(matches!(read_io_status("Rec", 500, ASMX_FAULT), Err(Trouble::Refused(_))));
    }

    #[test]
    fn the_statistics_reply_gives_every_stream() {
        let all = read_device_statistics("Rec", 200, DEVICE_STATISTICS_REPLY).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].id.as_str(), all[0].used, all[0].streams.len()), ("33333333-0000-4000-8000-000000000001", 1_234_567_890, 2));
        assert_eq!(all[0].streams[0], StreamStatistics { id: "28dc44c3-079f-4c94-8ec9-60363451eb40".into(), name: "Video stream 2".into(), recording: true, live: false, live_default: false, bps: 12_300, fps: 12.5, size: Some((640, 360)), format: "JPEG".into(), image_bytes: 7872, fps_requested: 15.0 });
        assert_eq!(all[0].streams[1], StreamStatistics { id: "28dc44c3-079f-4c94-8ec9-60363451eb41".into(), name: "Video stream 1".into(), recording: false, live: true, live_default: true, bps: 96_250, fps: 25.0, size: Some((1920, 1080)), format: "H264".into(), image_bytes: 30_800, fps_requested: 30.0 });
        // A stream without a resolution and without a format; a camera without streams.
        let bare = &all[1].streams[0];
        assert_eq!((bare.size, bare.format.as_str(), bare.bps, bare.fps, bare.live_default), (None, "", 0, 0.0, true));
        assert_eq!(all[2], DeviceStatistics { id: "33333333-0000-4000-8000-000000000009".into(), used: 5, streams: vec![] });
        let half = DEVICE_STATISTICS_REPLY.replace("<Width>640</Width>", "");
        assert_eq!(read_device_statistics("Rec", 200, &half).unwrap()[0].streams[0].size, None);
        let empty = "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetVideoDeviceStatisticsResponse xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><GetVideoDeviceStatisticsResult /></GetVideoDeviceStatisticsResponse></soap:Body></soap:Envelope>";
        assert_eq!(read_device_statistics("Rec", 200, empty), Ok(vec![]));
    }

    #[test]
    fn a_call_that_fails_is_a_sentence() {
        let refused = read_device_status("Rec", 500, ASMX_FAULT).unwrap_err();
        assert_eq!(refused, Trouble::Refused("Rec did not accept the token of the service (Server was unable to process request. ---> Invalid token). The login of the service may not be allowed to see this recording server.".into()));
        assert!(matches!(read_storages("Rec", "GetRecordingStorageStatus", 401, ""), Err(Trouble::Refused(_))));
        let other = ASMX_FAULT.replace("Invalid token", "Guid should contain 32 digits");
        assert_eq!(read_device_statistics("Rec", 500, &other), Err(Trouble::Failed("Rec answered GetVideoDeviceStatistics with a fault: Server was unable to process request. ---> Guid should contain 32 digits".into())));
        assert!(matches!(read_device_status("Rec", 404, "<html>"), Err(Trouble::Failed(s)) if s.contains("no status service")));
        assert_eq!(read_device_status("Rec", 503, " busy "), Err(Trouble::Failed("Rec did not answer GetCurrentDeviceStatus (503): busy".into())));
        // A fault counts also when the status says all is well.
        assert!(read_device_status("Rec", 200, ASMX_FAULT).is_err());
    }

    fn status_reply(attach: &str, connection: &str) -> String {
        STATUS_REPLY.replace("Attached", attach).replace("Connected", connection)
    }

    #[test]
    fn a_token_cannot_break_out_of_its_element() {
        assert_eq!(xml_escape("a<b>&\"c'"), "a&lt;b&gt;&amp;&quot;c&apos;");
        let sly = "x</currentToken><instanceId>other</instanceId>&";
        let envelope = login_envelope("7b0e6d4a-1c2d-4e3f-8a9b-0c1d2e3f4a5b", sly);
        assert!(envelope.contains("<instanceId>7b0e6d4a-1c2d-4e3f-8a9b-0c1d2e3f4a5b</instanceId><currentToken>x&lt;/currentToken&gt;&lt;instanceId&gt;other&lt;/instanceId&gt;&amp;</currentToken>"));
        // What was put in is what a reader gets out, and nothing else became an element.
        let doc = parse(&envelope).unwrap();
        assert_eq!(child(first(doc.root(), "Login").unwrap(), "currentToken").unwrap(), sly);
        assert_eq!(doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "instanceId").count(), 1);
        assert_eq!(first(doc.root(), "Login").unwrap().tag_name().namespace(), Some(COMMAND_NS));

        assert_eq!(login_envelope("i", ""), "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><Login xmlns=\"http://videoos.net/2/XProtectCSServerCommand\"><instanceId>i</instanceId><currentToken></currentToken></Login></s:Body></s:Envelope>");
        let status = status_envelope("TOKEN#1&2#host//ServerConnector#");
        assert_eq!(status, "<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><GetRecorderStatus xmlns=\"http://videoos.net/2/XProtectCSRecorderStatus2\"><token>TOKEN#1&amp;2#host//ServerConnector#</token></GetRecorderStatus></soap:Body></soap:Envelope>");
        assert_eq!(child(first(parse(&status).unwrap().root(), "GetRecorderStatus").unwrap(), "token").unwrap(), "TOKEN#1&2#host//ServerConnector#");
    }

    #[test]
    fn the_login_reply_gives_token_and_lifetime() {
        let login = read_login(200, LOGIN_REPLY).unwrap();
        assert_eq!(login.token, "TOKEN#0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9#vms//ServerConnector#");
        assert_eq!(login.ttl, Some(Duration::from_secs(4 * 3600)));
        // Whatever is printed of it, the token is not in it.
        assert!(!format!("{login:?}").contains("TOKEN#"));
        // Other prefixes, an escaped token, no lifetime.
        let other = "<?xml version=\"1.0\"?><e:Envelope xmlns:e=\"http://schemas.xmlsoap.org/soap/envelope/\" xmlns:c=\"http://videoos.net/2/XProtectCSServerCommand\"><e:Body><c:LoginResponse><c:LoginResult><c:Token> a&lt;b&amp;c </c:Token><c:TimeToLive><c:MicroSeconds>soon</c:MicroSeconds></c:TimeToLive></c:LoginResult></c:LoginResponse></e:Body></e:Envelope>";
        assert_eq!(read_login(200, other).unwrap(), Login { token: "a<b&c".into(), ttl: None });

        let no_token = LOGIN_REPLY.replace("TOKEN#0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9#vms//ServerConnector#", "");
        assert!(read_login(200, &no_token).unwrap_err().message.contains("not a sign-in reply"));
        assert!(read_login(200, "<html>IIS</html>").unwrap_err().message.contains("not a sign-in reply"));
        assert!(read_login(200, "").is_err());
        // A document type is not read at all.
        assert!(read_login(200, &format!("<!DOCTYPE x [<!ENTITY a \"aaaa\">]>{LOGIN_REPLY}")).is_err());
    }

    #[test]
    fn a_failed_login_is_a_sentence() {
        let fault = read_login(500, WCF_FAULT).unwrap_err();
        assert_eq!(fault.message, "Milestone gave no token for the recording servers: The user is not allowed to log in at this time & place.");
        assert_eq!(fault.status, Some(500));
        // A fault counts also when the status says all is well.
        assert!(read_login(200, WCF_FAULT).is_err());
        let soap12 = "<s:Envelope xmlns:s=\"http://www.w3.org/2003/05/soap-envelope\"><s:Body><s:Fault><s:Code><s:Value>s:Sender</s:Value></s:Code><s:Reason><s:Text xml:lang=\"en\">Bad instance id</s:Text></s:Reason></s:Fault></s:Body></s:Envelope>";
        assert!(read_login(500, soap12).unwrap_err().message.ends_with(": Bad instance id"));
        let empty = "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault/></s:Body></s:Envelope>";
        assert!(read_login(500, empty).unwrap_err().message.ends_with(": SOAP fault"));

        assert!(read_login(401, "").unwrap_err().message.contains("did not accept the login of the service"));
        assert!(read_login(404, "<html>Not found</html>").unwrap_err().message.contains("has no sign-in for the recording servers"));
        assert_eq!(read_login(503, " Service Unavailable ").unwrap_err().message, "Milestone gave no token for the recording servers (503): Service Unavailable");
        assert_eq!(read_login(502, "").unwrap_err().message, "Milestone gave no token for the recording servers (502)");
    }

    #[test]
    fn the_token_is_renewed_a_minute_before_the_first_thing_runs_out() {
        let (minute, hour) = (Duration::from_secs(60), Duration::from_secs(3600));
        assert_eq!(renew_after(Some(4 * hour), hour), 59 * minute); // the login runs out first
        assert_eq!(renew_after(Some(30 * minute), hour), 29 * minute); // the token does
        assert_eq!(renew_after(None, 2 * hour), 59 * minute); // no lifetime given: an hour
        assert_eq!(renew_after(Some(hour), Duration::from_secs(61)), Duration::from_secs(10));
        assert_eq!(renew_after(Some(Duration::from_secs(5)), hour), Duration::from_secs(10));
        assert_eq!(renew_after(Some(hour), Duration::ZERO), Duration::from_secs(10));
    }

    #[test]
    fn the_address_is_the_active_one_then_the_published_one_then_the_host_name() {
        let at = |host: &str, port: u16, tls: bool| Some((host.to_string(), port, tls));
        assert_eq!(address("https://rec1.example.local:7563/", "http://other:7563/", "third"), at("rec1.example.local", 7563, true));
        assert_eq!(address("", "http://REC2:7564/", "third"), at("rec2", 7564, false));
        assert_eq!(address("  ", "", " rec3 "), at("rec3", 7563, false));
        assert_eq!(address("", "", ""), None);
        // Without a port it is the port of a recording server, with or without encryption.
        assert_eq!(address("http://rec4", "", ""), at("rec4", 7563, false));
        assert_eq!(address("https://rec4/", "", ""), at("rec4", 7563, true));
        assert_eq!(address("http://192.0.2.7:7563/some/path?x=1", "", ""), at("192.0.2.7", 7563, false));
        assert_eq!(address("http://[fe80::1]:7563/", "", ""), at("fe80::1", 7563, false));
        assert_eq!(address("", "", "fe80::1"), at("fe80::1", 7563, false));
        // What is no address is passed over for the next one.
        assert_eq!(address("rec5:7563", "ftp://rec5/", "rec5"), at("rec5", 7563, false));
        assert_eq!(address("not an address", "http://", "rec6"), at("rec6", 7563, false));
        assert_eq!(address("", "", "rec7/evil"), None);
        assert_eq!(address("", "", "user@rec7"), None);
        assert_eq!(address("", "", "two words"), None);
        assert_eq!(address("", "", "rec8:1234"), None);

        assert_eq!(base_uri("rec1", 7563, true), "https://rec1:7563/");
        assert_eq!(base_uri("fe80::1", 7563, false), "http://[fe80::1]:7563/");
        assert_eq!(management_host("https://VMS01.example.local").as_deref(), Some("vms01.example.local"));
        assert_eq!(management_host("https://[::1]:8443").as_deref(), Some("::1"));
        assert_eq!(management_host("nonsense"), None);
    }

    #[test]
    fn the_list_of_recording_servers_is_read_whatever_its_shape() {
        // The field names are the expected ones (camelCase), not confirmed against a server.
        let list = json!([
            { "id": "B", "name": "Recorder north", "enabled": true, "hostName": "rec-n", "portNumber": 7563, "webServerUri": "http://rec-n:7563/", "activeWebServerUri": "https://rec-n.example.local:7563/", "version": "26.2.0.1", "relations": { "self": { "type": "recordingServers", "id": "B" } } },
            { "Id": "A", "DisplayName": "recorder Alpha", "Enabled": "False", "HostName": "alpha", "Version": 26.2 },
            { "id": "C", "name": "", "hostName": "", "webServerUri": null, "enabled": null },
            "not an item", null, 7
        ]);
        let all = directory(list.as_array().unwrap());
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], Recorder { id: "C".into(), name: "C".into(), enabled: true, host: String::new(), port: 0, uri: String::new(), tls: false, version: String::new() });
        assert_eq!(all[1], Recorder { id: "A".into(), name: "recorder Alpha".into(), enabled: false, host: "alpha".into(), port: 7563, uri: "http://alpha:7563/".into(), tls: false, version: "26.2".into() });
        assert_eq!(all[2], Recorder { id: "B".into(), name: "Recorder north".into(), enabled: true, host: "rec-n.example.local".into(), port: 7563, uri: "https://rec-n.example.local:7563/".into(), tls: true, version: "26.2.0.1".into() });
        assert!(directory(&[]).is_empty());
        assert_eq!(json!(all[2])["uri"], "https://rec-n.example.local:7563/");
    }

    #[test]
    fn the_status_reply_gives_both_states() {
        let Reply::State(state) = read_status("Rec", 200, STATUS_REPLY) else { panic!("no state") };
        assert_eq!((state.attach.as_str(), state.connection.as_str()), ("Attached", "Connected"));
        assert!(state.ok());
        for (attach, connection) in [("Attached", "Disconnected"), ("Detached", "Connected"), ("NotAttached", "NotConnected"), ("Attached", "")] {
            let Reply::State(state) = read_status("Rec", 200, &status_reply(attach, connection)) else { panic!("no state") };
            assert_eq!(state, State { attach: attach.into(), connection: connection.into() });
            assert!(!state.ok(), "{attach} / {connection}");
        }
        assert!(State { attach: "attached".into(), connection: "CONNECTED".into() }.ok());
        let half = STATUS_REPLY.replace("<ConnectionState>Connected</ConnectionState>", "");
        assert_eq!(read_status("Rec", 200, &half), Reply::Failed("Rec gave an answer that is not a status. Is this the port of the recording server?".into()));
        assert!(matches!(read_status("Rec", 200, "<html></html>"), Reply::Failed(_)));
        assert!(matches!(read_status("Rec", 200, ""), Reply::Failed(_)));
    }

    #[test]
    fn a_failed_status_is_a_sentence() {
        let Reply::Refused(said) = read_status("Rec", 500, ASMX_FAULT) else { panic!("not refused") };
        assert_eq!(said, "Rec did not accept the token of the service (Server was unable to process request. ---> Invalid token). The login of the service may not be allowed to see this recording server.");
        assert!(matches!(read_status("Rec", 401, ""), Reply::Refused(_)));
        assert!(matches!(read_status("Rec", 403, "<html>Forbidden</html>"), Reply::Refused(_)));
        let other = ASMX_FAULT.replace("Invalid token", "Object reference not set");
        assert_eq!(read_status("Rec", 500, &other), Reply::Failed("Rec answered with a fault: Server was unable to process request. ---> Object reference not set".into()));
        assert!(matches!(read_status("Rec", 404, "<html>"), Reply::Failed(s) if s.contains("no status service")));
        assert_eq!(read_status("Rec", 503, " busy "), Reply::Failed("Rec could not say how it is (503): busy".into()));

        let refused = unreachable("Rec", "http://rec:7563/", false, "No connection could be made because the target machine actively refused it. (os error 10061)");
        assert_eq!(refused, "Rec is not reachable at http://rec:7563/: No connection could be made because the target machine actively refused it. (os error 10061). OpenXClient needs a direct network path to the recording server on this port.");
        assert!(unreachable("Rec", "http://rec:7563/", true, "operation timed out").starts_with("Rec did not answer at http://rec:7563/ within 3 seconds."));
        let untrusted = unreachable("Rec", "https://rec:7563/", false, "The certificate chain was issued by an authority that is not trusted.");
        assert!(untrusted.starts_with("The certificate of Rec at https://rec:7563/ is not trusted by this computer") && untrusted.contains("\"Accept untrusted certificates\" under General"));
    }

    #[test]
    fn a_recording_server_that_fails_is_left_alone_longer_each_time() {
        assert_eq!([0, 1, 2, 3, 4, 99].map(|n| back_off(n).as_secs()), [0, 10, 20, 60, 300, 300]);
        let mut reach = Reach::default();
        assert!(reach.wait().is_none() && reach.last_ok.is_none() && reach.last_error.is_none());
        reach.failed("first");
        assert!(reach.wait().is_some_and(|w| w > Duration::from_secs(8) && w <= Duration::from_secs(10)));
        reach.failed("second");
        assert!(reach.wait().is_some_and(|w| w > Duration::from_secs(18) && w <= Duration::from_secs(20)));
        reach.failed("third");
        reach.failed("fourth");
        assert!(reach.wait().is_some_and(|w| w > Duration::from_secs(298) && w <= Duration::from_secs(300)));
        assert_eq!(reach.last_error.as_deref(), Some("fourth"));
        reach.ok();
        assert!(reach.wait().is_none() && reach.last_error.is_none() && reach.last_ok.is_some());
        reach.failed("again");
        assert!(reach.wait().is_some_and(|w| w <= Duration::from_secs(10)), "after a success the steps start over");
        assert!(reach.last_ok.is_some(), "the last success stays known");
    }

    #[test]
    fn certificates_follow_the_setting_of_the_connection() {
        assert!(!Trust::of(None).accept_untrusted);
        assert!(!Trust::of(Some(&ConnectionSettings::default())).accept_untrusted);
        assert!(Trust::of(Some(&ConnectionSettings { accept_invalid_certificates: true, ..Default::default() })).accept_untrusted);
        assert!(Trust { accept_untrusted: false }.http(None).is_ok());
        assert!(Trust { accept_untrusted: true }.http(Some(("rec", &["127.0.0.1:7563".parse().unwrap()]))).is_ok());
    }

    // ---------- the whole way, against a stand-in server on 127.0.0.1

    use std::io::{Read, Write};
    use std::sync::atomic::AtomicUsize;

    /// A tiny HTTP server: `answer` gets the head and the body of each request.
    pub(crate) fn stand_in(answer: impl Fn(&str, &str) -> (u16, String) + Send + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut seen = vec![];
                let mut buffer = [0u8; 4096];
                let (head, body) = loop {
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head.lines().find_map(|l| { let low = l.to_lowercase(); low.strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()) }).unwrap_or(0);
                        if body.len() >= length {
                            break (head.to_string(), body.to_string());
                        }
                    }
                    match stream.read(&mut buffer) {
                        Ok(n) if n > 0 => seen.extend_from_slice(&buffer[..n]),
                        _ => break (text, String::new()),
                    }
                };
                let (status, text) = answer(&head, &body);
                // Of a 302 the text is where it leads.
                let to = if status == 302 { format!("Location: {text}\r\n") } else { String::new() };
                let _ = stream.write_all(format!("HTTP/1.1 {status} X\r\n{to}Content-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).as_bytes());
            }
        });
        base
    }

    pub(crate) fn temp_store(name: &str) -> Arc<Store> {
        let path = std::env::temp_dir().join(format!("oxc-recorders-{name}-{}.db", uuid::Uuid::new_v4().simple()));
        Arc::new(Store::open(&path).unwrap())
    }

    /// In real time, a tenth of the real limits (a request over a socket does not run on the stopped clock): the
    /// figures of the cameras that come after 0.8 s are taken where the quick question has 0.3 s.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_heavy_call_has_longer_than_the_quick_question_and_its_failure_alone_marks_no_recording_server_down() {
        // What the stand-in does with the two kinds of call: how long it sleeps first, in ms, and whether it answers at all (else 404).
        let (status_ms, heavy_ms, status_ok, heavy_ok) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(true)), Arc::new(AtomicBool::new(true)));
        let (s_ms, h_ms, s_ok, h_ok) = (status_ms.clone(), heavy_ms.clone(), status_ok.clone(), heavy_ok.clone());
        let own = Arc::new(Mutex::new(String::new()));
        let own_base = own.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            let wait = |ms: &AtomicUsize| std::thread::sleep(Duration::from_millis(ms.load(Ordering::SeqCst) as u64));
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"oauth-secret\",\"expires_in\":3600}".into())
            } else if line.contains("/api/rest/v1/sites") {
                (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into())
            } else if line.contains("/api/rest/v1/recordingServers") {
                (200, json!({ "array": [{ "id": "r1", "name": "Here", "enabled": true, "hostName": "ignored", "webServerUri": format!("{}/", own_base.lock().unwrap()), "version": "26.2" }] }).to_string())
            } else if line.to_lowercase().contains("/managementserver/servercommandserviceoauth.svc") {
                (200, LOGIN_REPLY.into())
            } else if head.contains("/GetRecorderStatus\"") {
                wait(&s_ms);
                if s_ok.load(Ordering::SeqCst) { (200, STATUS_REPLY.into()) } else { (404, String::new()) }
            } else if head.contains("/GetVideoDeviceStatistics\"") {
                wait(&h_ms);
                if h_ok.load(Ordering::SeqCst) { (200, DEVICE_STATISTICS_REPLY.into()) } else { (404, String::new()) }
            } else {
                (404, String::new())
            }
        });
        *own.lock().unwrap() = base.clone();
        let store = temp_store("patience");
        let conn = Arc::new(Conn::new(store.clone()));
        conn.connect(ConnectionSettings { server_url: base.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        let mut recorders = Recorders::new(conn.clone(), store.clone());
        recorders.patience = Patience { status: Duration::from_millis(300), call: Duration::from_millis(1500) };
        let here = conn.recorders().await.unwrap().remove(0);
        let ids = ["11111111-2222-4333-8444-555555555555".to_string()];
        let up = |recorders: &Recorders| { let reach = recorders.reach(&here.id); reach.wait().is_none() && reach.last_error.is_none() && reach.last_ok.is_some() };

        // The figures come after 0.8 s: longer than the quick question gets, and taken.
        heavy_ms.store(800, Ordering::SeqCst);
        assert!(!recorders.device_statistics(&here, &ids).await.unwrap().is_empty());
        assert!(up(&recorders));

        // The quick question answered after 0.4 s is a failure, and the recording server is left alone for a while.
        status_ms.store(400, Ordering::SeqCst);
        let said = recorders.check(&here).await.error.unwrap();
        assert!(said.starts_with(&format!("Here did not answer at {} within 0 seconds", here.uri)), "{said}");
        assert!(recorders.reach(&here.id).wait().is_some());
        recorders.forget_reach(&here.id);
        status_ms.store(0, Ordering::SeqCst);

        // The figures do not come in time (given up after 0.7 s; the stand-in, one request at a time, says how it is 0.3 s later):
        // the call fails with its sentence, and the recording server, which says how it is, is not marked down.
        recorders.patience = Patience { status: Duration::from_millis(1500), call: Duration::from_millis(700) };
        heavy_ms.store(1000, Ordering::SeqCst);
        let said = recorders.device_statistics(&here, &ids).await.unwrap_err();
        assert!(said.starts_with(&format!("Here did not answer at {} within 0 seconds", here.uri)), "{said}");
        assert!(up(&recorders), "{:?}", recorders.reach(&here.id));
        // The same for a call that is answered with a refusal.
        heavy_ms.store(0, Ordering::SeqCst);
        heavy_ok.store(false, Ordering::SeqCst);
        assert!(recorders.device_statistics(&here, &ids).await.is_err());
        assert!(up(&recorders), "{:?}", recorders.reach(&here.id));
        // One that does not say how it is either is down: noted, and left alone.
        status_ok.store(false, Ordering::SeqCst);
        let said = recorders.device_statistics(&here, &ids).await.unwrap_err();
        let reach = recorders.reach(&here.id);
        assert!(reach.wait().is_some() && reach.last_error == Some(said));
        assert_eq!((Patience::default().status, Patience::default().call), (Duration::from_secs(3), Duration::from_secs(15)));
    }

    #[tokio::test]
    async fn token_and_status_against_a_stand_in_server() {
        let logins = Arc::new(Mutex::new(Vec::<String>::new()));
        let asked = Arc::new(AtomicUsize::new(0));
        let (seen_logins, seen_asked) = (logins.clone(), asked.clone());
        let own = Arc::new(Mutex::new(String::new()));
        let own_base = own.clone();
        let base = stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"oauth-secret\",\"expires_in\":3600}".into())
            } else if line.contains("/api/rest/v1/sites") {
                (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into())
            } else if line.contains("/api/rest/v1/recordingServers") {
                let me = own_base.lock().unwrap().clone();
                (200, json!({ "array": [
                    { "id": "r1", "name": "Here", "enabled": true, "hostName": "ignored", "webServerUri": format!("{me}/"), "activeWebServerUri": "", "version": "26.2" },
                    { "id": "r2", "name": "Gone", "enabled": true, "hostName": "127.0.0.1", "webServerUri": "http://127.0.0.1:9/" },
                    { "id": "r3", "name": "Nowhere", "enabled": true }
                ] }).to_string())
            } else if line.to_lowercase().contains("/managementserver/servercommandserviceoauth.svc") {
                assert!(head.to_lowercase().contains("authorization: bearer oauth-secret"));
                assert!(head.to_lowercase().contains("soapaction: http://videoos.net/2/xprotectcsservercommand/iservercommandservice/login"));
                let mut all = seen_logins.lock().unwrap();
                all.push(body.to_string());
                (200, LOGIN_REPLY.replace("TOKEN#0a1b2c3d", &format!("TOKEN&lt;{}&gt;#0a1b2c3d", all.len())))
            } else if line.contains("/RecorderStatusService/RecorderStatusService2.asmx") {
                seen_asked.fetch_add(1, Ordering::SeqCst);
                assert!(!head.to_lowercase().contains("authorization:"), "the token goes in the body only");
                assert!(head.contains("\"http://videoos.net/2/XProtectCSRecorderStatus2/GetRecorderStatus\""));
                // The first token is refused, as one that ran out early would be.
                if body.contains("<token>TOKEN&lt;1&gt;#") { (500, ASMX_FAULT.into()) } else { (200, STATUS_REPLY.into()) }
            } else {
                (404, String::new())
            }
        });
        *own.lock().unwrap() = base.clone();

        let store = temp_store("whole");
        let conn = Arc::new(Conn::new(store.clone()));
        conn.connect(ConnectionSettings { server_url: base.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        let recorders = Recorders::new(conn.clone(), store.clone());
        assert!(logins.lock().unwrap().is_empty(), "nothing is asked before something needs a token");

        let list = conn.recorders().await.unwrap();
        assert_eq!(list.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Gone", "Here", "Nowhere"]);
        let (gone, here, nowhere) = (&list[0], &list[1], &list[2]);

        // One sign-in, however often the token is asked for.
        let token = recorders.token.get().await.unwrap();
        assert_eq!(token, "TOKEN<1>#0a1b2c3d-4e5f-6071-8293-a4b5c6d7e8f9#vms//ServerConnector#");
        assert_eq!(recorders.token.get().await.unwrap(), token);
        assert_eq!(logins.lock().unwrap().len(), 1);
        let instance = store.setting("vmsInstanceId").unwrap();
        assert!(uuid::Uuid::parse_str(&instance).is_ok());
        assert_eq!(logins.lock().unwrap()[0], login_envelope(&instance, ""));

        // The refused token is replaced by a first sign-in, and the status asked once more.
        let checked = recorders.check(here).await;
        assert_eq!(checked.error, None);
        assert!(checked.ok());
        assert_eq!(checked.address, here.uri);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert_eq!(logins.lock().unwrap().len(), 2);
        assert_eq!(logins.lock().unwrap()[1], login_envelope(&instance, ""));
        assert!(recorders.reach(&here.id).last_ok.is_some() && recorders.reach(&here.id).wait().is_none());
        let shown = checked.json().to_string();
        assert!(shown.contains("\"attach\":\"Attached\"") && shown.contains("\"ok\":true") && !shown.contains("TOKEN"));
        // Asked again in the same moment: the same answer, no second request.
        assert_eq!(recorders.check(here).await, checked);
        assert_eq!(asked.load(Ordering::SeqCst), 2);

        // A renewal that is due sends the token in use, escaped, with the same instance id.
        let current = recorders.token.get().await.unwrap();
        assert!(current.starts_with("TOKEN<2>#"));
        recorders.token.state.lock().await.held.as_mut().unwrap().renew_at = Instant::now();
        let mut news = recorders.token.subscribe();
        // Whoever holds a receiver is told, without asking for the token itself.
        tokio::time::timeout(Duration::from_secs(5), news.wait_for(|t| t.as_deref().is_some_and(|t| t.starts_with("TOKEN<3>#")))).await.unwrap().unwrap();
        assert_eq!(logins.lock().unwrap()[2], login_envelope(&instance, &current));
        assert!(logins.lock().unwrap()[2].contains("<currentToken>TOKEN&lt;2&gt;#"));
        drop(news);

        // A port nobody listens on, and a recording server without an address.
        let checked = recorders.check(gone).await;
        let said = checked.error.clone().unwrap();
        assert!(said.starts_with("Gone is not reachable at http://127.0.0.1:9/: ") || said.starts_with("Gone did not answer at http://127.0.0.1:9/ within 3 seconds"), "{said}");
        assert!(!checked.ok() && !said.contains("TOKEN"));
        assert_eq!(recorders.reach(&gone.id).last_error, Some(said));
        assert!(recorders.reach(&gone.id).wait().is_some());
        assert_eq!(recorders.check(nowhere).await.error.as_deref(), Some("Milestone gives no address for Nowhere."));

        // The list is kept until the connection says its data is stale.
        let before = conn.recorders().await.unwrap();
        conn.invalidate();
        assert_eq!(conn.recorders().await.unwrap(), before);
    }

    #[tokio::test]
    async fn a_login_that_fails_is_told_and_not_hammered() {
        let logins = Arc::new(AtomicUsize::new(0));
        let seen = logins.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"oauth-secret\",\"expires_in\":3600}".into())
            } else if line.contains("/api/rest/v1/sites") {
                (200, "{\"array\":[{\"name\":\"stand-in\",\"version\":\"26.2\"}]}".into())
            } else if line.to_lowercase().contains("servercommandserviceoauth.svc") {
                seen.fetch_add(1, Ordering::SeqCst);
                (500, WCF_FAULT.into())
            } else {
                (404, String::new())
            }
        });
        let store = temp_store("fails");
        let conn = Arc::new(Conn::new(store.clone()));
        let recorders = Recorders::new(conn.clone(), store);
        assert_eq!(recorders.token.get().await.unwrap_err().message, "Not connected to Milestone.");
        conn.connect(ConnectionSettings { server_url: base.clone(), username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        let first = recorders.token.get().await.unwrap_err();
        assert_eq!(first.message, "Milestone gave no token for the recording servers: The user is not allowed to log in at this time & place.");
        assert_eq!(recorders.token.get().await.unwrap_err().message, first.message);
        assert_eq!(logins.load(Ordering::SeqCst), 1, "the second ask within 15 s is answered from the first");
        // Without a token a recording server is not asked and nothing is held against it.
        let r = Recorder { id: "r1".into(), name: "Here".into(), enabled: true, host: "127.0.0.1".into(), port: 9, uri: "http://127.0.0.1:9/".into(), tls: false, version: String::new() };
        assert_eq!(recorders.check(&r).await.error, Some(first.message));
        assert!(recorders.reach("r1").last_error.is_none());
    }

    #[tokio::test]
    async fn the_sign_in_for_the_recording_servers_is_not_sent_while_the_management_server_is_not_answering() {
        let logins = Arc::new(AtomicUsize::new(0));
        let seen = logins.clone();
        let base = stand_in(move |head, _| {
            let line = head.lines().next().unwrap_or("");
            if line.contains("/API/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if line.contains(LOGIN_PATH) {
                seen.fetch_add(1, Ordering::SeqCst);
                (200, LOGIN_REPLY.into())
            } else {
                (500, "out of breath".into())
            }
        });
        let ms = Milestone::new(&ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        assert!(user_login(&ms, "instance").await.is_ok());
        // Five requests in a row without an answer: the breaker of this server holds.
        for _ in 0..5 {
            assert!(ms.call_once(reqwest::Method::POST, "cameraGroups", json!({})).await.is_err());
        }
        assert!(ms.breaker().wait().is_some());
        let held = user_login(&ms, "instance").await.unwrap_err();
        assert!(held.status == Some(503) && held.message.starts_with(NOT_ANSWERING) && held.retry_in().is_some_and(|s| (1..=5).contains(&s)), "{held:?}");
        assert_eq!(logins.load(Ordering::SeqCst), 1, "nothing went out while it held");
    }

    #[tokio::test]
    async fn a_recording_server_whose_name_is_not_known_is_reached_through_the_management_server() {
        let store = temp_store("addresses");
        let conn = Arc::new(Conn::new(store.clone()));
        let recorders = Recorders::new(conn.clone(), store);
        let at = |host: &str| Recorder { id: "r".into(), name: "Recorder 1".into(), enabled: true, host: host.into(), port: 7563, uri: format!("http://{host}:7563/"), tls: false, version: String::new() };
        let here: Vec<SocketAddr> = vec!["127.0.0.1:7563".parse().unwrap()];
        assert_eq!(recorders.addresses(&at("127.0.0.1")).await, Ok((here.clone(), None)));
        // Nobody stands in for it without a connection: a sentence that names the recording server.
        assert!(recorders.addresses(&at("recorder.invalid")).await.is_err_and(|e| e.contains("Recorder 1") && e.contains("recorder.invalid is not known to this computer")));
        let base = stand_in(|line, _| (200, if line.contains("/connect/token") { r#"{"access_token":"t","expires_in":3600}"# } else { r#"{"array":[]}"# }.into()));
        conn.connect(ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).await.unwrap();
        assert_eq!(recorders.addresses(&at("recorder.invalid")).await, Ok((here, Some("127.0.0.1".into()))), "its own port, at the host of the management server");
    }

    #[tokio::test]
    async fn a_name_is_looked_up_once_for_a_while_not_at_every_call() {
        let store = temp_store("resolved");
        let recorders = Recorders::new(Arc::new(Conn::new(store.clone())), store);
        let at = |host: &str| Recorder { id: "r".into(), name: "Recorder 1".into(), enabled: true, host: host.into(), port: 7563, uri: format!("http://{host}:7563/"), tls: false, version: String::new() };
        // A name nobody can resolve, as if it had resolved a moment ago: what was found stands, nothing is asked again.
        let known: Vec<SocketAddr> = vec!["192.0.2.7:7563".parse().unwrap()];
        RESOLVED.lock().unwrap().insert(("kept.invalid".into(), 7563), (Instant::now(), known.clone()));
        assert_eq!(recorders.addresses(&at("KEPT.invalid")).await, Ok((known, None)));
        // A lookup that failed is kept as well, so the next call does not wait for it again.
        assert!(recorders.addresses(&at("gone.invalid")).await.is_err());
        assert_eq!(RESOLVED.lock().unwrap().get(&("gone.invalid".to_string(), 7563)).map(|(_, f)| f.len()), Some(0));
    }

    #[tokio::test]
    async fn a_recording_server_reached_at_other_addresses_keeps_one_client_and_follows_no_redirect() {
        let store = temp_store("pinned");
        let recorders = Recorders::new(Arc::new(Conn::new(store.clone())), store);
        let trust = Trust { accept_untrusted: false };
        let at: Vec<SocketAddr> = vec!["127.0.0.1:7563".parse().unwrap()];
        assert!(recorders.http_pinned(trust, "rec-one", &at).is_ok() && recorders.http_pinned(trust, "rec-one", &at).is_ok());
        assert_eq!(recorders.pinned.lock().unwrap().len(), 1);
        // Other addresses or another setting: a new client in its place, not one more.
        let moved: Vec<SocketAddr> = vec!["127.0.0.2:7563".parse().unwrap()];
        assert!(recorders.http_pinned(trust, "rec-one", &moved).is_ok() && recorders.http_pinned(Trust { accept_untrusted: true }, "rec-one", &moved).is_ok());
        assert_eq!(recorders.pinned.lock().unwrap().get("rec-one").map(|(of, at, _)| (of.accept_untrusted, at.clone())), Some((true, moved)));
        // A recording server that answers with a redirect is not followed: the token in the body stays with it.
        let elsewhere = Arc::new(AtomicUsize::new(0));
        let went = elsewhere.clone();
        let other = stand_in(move |_, _| { went.fetch_add(1, Ordering::SeqCst); (200, STATUS_REPLY.into()) });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut head = [0u8; 4096];
                let _ = socket.read(&mut head).await;
                let _ = socket.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {other}/away\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
            }
        });
        let r = Recorder { id: "r-redirect".into(), name: "Here".into(), enabled: true, host: "127.0.0.1".into(), port, uri: format!("http://127.0.0.1:{port}/"), tls: false, version: String::new() };
        let (sent, _) = recorders.post_to(&r, STATUS_PATH, STATUS_NS, "GetRecorderStatus", status_envelope("TOKEN#secret#"), PROBE_TIMEOUT).await;
        assert_eq!(sent.map(|(status, _)| status), Ok(307));
        assert_eq!(elsewhere.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_call_of_the_server_command_service_waits_for_a_place_of_its_own_login() {
        let base = stand_in(|head, _| {
            if head.contains("/API/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            (200, "<s:Envelope><s:Body><BookmarkGetResponse/></s:Body></s:Envelope>".into())
        });
        let login = |name: &str| Milestone::for_user(&ConnectionSettings { server_url: base.clone(), username: name.into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let (busy, other) = (login("soap-busy"), login("soap-other"));
        // Every place of the login is taken (four of the six): its next call waits, another login's goes.
        let held = futures::future::join_all((0..4).map(|_| busy.places())).await;
        assert!(held.iter().all(Result::is_ok));
        let waits = tokio::time::timeout(Duration::from_millis(300), server_command(&busy, "BookmarkGet", "TOKEN#x#", "", true)).await;
        assert!(waits.is_err(), "it went out beside the four places of its login");
        assert!(server_command(&other, "BookmarkGet", "TOKEN#x#", "", true).await.is_ok());
        drop(held);
        assert!(server_command(&busy, "BookmarkGet", "TOKEN#x#", "", true).await.is_ok());
    }
}
