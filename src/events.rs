//! Milestone's events socket (`/api/ws/events/v1` of the management server), as XVideo-Wall
//! (wall.rs) and the configuration changes (changes.rs) listen to it: one connection each, a
//! session that can be taken up again after a short break, and a subscription to event types.
//!
//! Measured on 2026 R2 (AGENTS.md 6.18): commands are JSON with `command` and `commandId`, each
//! answered with the same `commandId` and an HTTP-like `status`. `startSession` with an empty
//! `sessionId` answers 201 and a new session; with the id of a session that is less than
//! `inactiveTimeoutSeconds` (30) gone and the id of the last event seen it answers 200 and sends
//! what was missed. Events come as `{"events":[{type, source, id, time, …}]}`. Nothing of it is
//! written to Milestone: a session and a subscription store nothing.

use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

use crate::imageserver::Io;
use crate::milestone::{Milestone, MsError};

/// How long the opening of the socket and the answer to one command may take.
const WITHIN: Duration = Duration::from_secs(10);
/// The largest message taken: a burst of events after a resume is a few KB per event.
const LARGEST: usize = 4 * 1024 * 1024;
/// After this long without a word from Milestone the socket is pinged: a connection that broke
/// without a goodbye (a cable, a firewall) is only found out by sending something.
const QUIET: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 30_000 });
/// The socket is opened anew this long before its token runs out.
const RENEW_BEFORE: Duration = Duration::from_secs(60);
/// A socket that lived shorter than this counts as a failure (`BackOff`).
const LIVED: Duration = Duration::from_secs(10);

/// The waits before a socket is opened again: 1 s, doubled up to `most` until one lived.
pub struct BackOff {
    next: Duration,
    most: Duration,
}

impl BackOff {
    pub fn new(most: Duration) -> BackOff {
        BackOff { next: Duration::from_secs(1), most }
    }

    /// The wait after a socket that was open for `lived` (zero: it could not be opened). No wait
    /// once it lived: then the next one is opened at once.
    pub fn after(&mut self, lived: Duration) -> Duration {
        if lived >= LIVED {
            self.next = Duration::from_secs(1);
            return Duration::ZERO;
        }
        let wait = self.next;
        self.next = (wait * 2).min(self.most);
        wait
    }
}

/// Opens the events socket of the management server of `client` (or the one at `at`, for tests)
/// as every request goes out: past the breaker, which hears how it ended, and in one of the six
/// slots. A token Milestone refuses is renewed once. Answers the socket and when it is due to
/// be opened anew, as the token it was opened with runs out.
pub async fn connect(client: &Milestone, accept_untrusted: bool, at: Option<String>) -> Result<(Socket, Instant), MsError> {
    let address = match at {
        Some(at) => at,
        None => address_of(client.base()).map_err(MsError::new)?,
    };
    let mut fresh = false;
    loop {
        // Before the breaker is entered: the token enters it by itself, and says how that ended.
        let (token, expires) = client.token_expiring(fresh).await?;
        let _slot = crate::milestone::slot().await;
        let entered = client.breaker().enter()?;
        let opened = Socket::open(&address, &token, accept_untrusted).await;
        // A refusal (401, 404) is an answer; nothing at all, or a fault of the server, is none.
        entered.leave(opened.as_ref().err().filter(|e| e.status.is_none_or(|s| s >= 500)).map(|e| e.message.as_str()));
        match opened {
            Err(e) if e.status == Some(401) && !fresh => fresh = true,
            Err(e) => return Err(e),
            Ok(socket) => {
                let now = Instant::now();
                return Ok((socket, expires.checked_sub(RENEW_BEFORE).unwrap_or(now).max(now + Duration::from_secs(30))));
            }
        }
    }
}

/// One event as the socket sends it. `kind` is the id of its event type, in small letters;
/// `source` is "<kind of item>/<id>" as Milestone writes it ("cameras/…"), the id in small letters.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Event {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub time: String,
}

/// The events of one message of the socket; anything else in it is left out.
pub fn events_of(text: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return vec![] };
    let s = |e: &Value, key: &str| e[key].as_str().unwrap_or("").to_string();
    v["events"].as_array().into_iter().flatten().filter(|e| e["type"].is_string()).map(|e| {
        let source = s(e, "source");
        // The kind of the source keeps its letters ("userDefinedEvents"); only the id is made small.
        let source = match source.split_once('/') { Some((kind, id)) => format!("{kind}/{}", id.to_lowercase()), None => source.to_lowercase() };
        Event { id: s(e, "id"), kind: s(e, "type").to_lowercase(), source, time: s(e, "time") }
    }).collect()
}

/// Where the socket of a management server is: `https://vms.example` → `wss://vms.example/api/ws/events/v1`.
pub fn address_of(base: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/');
    let rest = base.strip_prefix("https://").map(|r| ("wss", r)).or_else(|| base.strip_prefix("http://").map(|r| ("ws", r)));
    let Some((scheme, host)) = rest.filter(|(_, r)| !r.is_empty() && !r.contains('/')) else { return Err(format!("{base} is no address of a management server")) };
    Ok(format!("{scheme}://{host}/api/ws/events/v1"))
}

/// A connection of its own to a management server, for what the shared HTTP client cannot do (the
/// events socket, the sign-in with a Windows account): encrypted for https and wss, the
/// certificate checked unless the connection settings accept any. With it the hash of that
/// certificate ("tls-server-end-point") when there is one.
pub(crate) async fn stream_to(url: &reqwest::Url, accept_untrusted: bool) -> Result<(Box<dyn Io>, Option<Vec<u8>>), String> {
    let host = url.host_str().ok_or_else(|| format!("{url} names no host"))?.to_string();
    let tls = matches!(url.scheme(), "https" | "wss");
    let port = url.port().unwrap_or(if tls { 443 } else { 80 });
    // A name in brackets is an IPv6 address: connect takes it without them.
    let tcp = tokio::net::TcpStream::connect((host.trim_start_matches('[').trim_end_matches(']'), port)).await.map_err(|e| e.to_string())?;
    let _ = tcp.set_nodelay(true);
    if !tls {
        return Ok((Box::new(tcp), None));
    }
    let stream = encrypted(tcp, &host, accept_untrusted).await?;
    let certificate = stream.get_ref().tls_server_end_point().ok().flatten();
    Ok((Box::new(stream), certificate))
}

/// TLS on a connection that is there. `accept_untrusted`: neither the certificate nor its name is checked.
pub(crate) async fn encrypted<S: Io>(stream: S, host: &str, accept_untrusted: bool) -> Result<tokio_native_tls::TlsStream<S>, String> {
    let connector = tokio_native_tls::native_tls::TlsConnector::builder()
        .danger_accept_invalid_certs(accept_untrusted)
        .danger_accept_invalid_hostnames(accept_untrusted)
        .build()
        .map_err(|e| format!("could not set up the encryption: {e}"))?;
    tokio_native_tls::TlsConnector::from(connector).connect(host, stream).await.map_err(|e| e.to_string())
}

/// An open events socket.
pub struct Socket {
    ws: tokio_tungstenite::WebSocketStream<Box<dyn Io>>,
    next: u64,
    /// Events that came while an answer to a command was awaited: handed out first by `next`.
    early: Vec<Event>,
    /// When the socket is pinged, unless something comes before.
    ping_at: tokio::time::Instant,
}

/// What `next` brought.
pub enum Came {
    Events(Vec<Event>),
    /// The socket was closed, with the reason Milestone gave (or none).
    Closed(String),
}

impl Socket {
    /// Opens the socket at `address` (`address_of`) with the OAuth token of a login. The
    /// certificate is checked unless the connection settings accept any (`accept_untrusted`).
    /// The token goes only into the header; no line ever holds it.
    /// `status` of the error is there when the server answered and refused.
    async fn open(address: &str, token: &str, accept_untrusted: bool) -> Result<Socket, MsError> {
        let failed = |message: String| MsError::new(message);
        let url = reqwest::Url::parse(address).map_err(|e| failed(format!("{address} is not valid: {e}")))?;
        let mut request = address.into_client_request().map_err(|e| failed(format!("{address} is not valid: {e}")))?;
        request.headers_mut().insert("authorization", format!("Bearer {token}").parse().map_err(|_| failed("The token cannot be sent".into()))?);
        let opening = async {
            let (io, _) = stream_to(&url, accept_untrusted).await.map_err(failed)?;
            let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(LARGEST)).max_frame_size(Some(LARGEST));
            let (ws, _) = tokio_tungstenite::client_async_with_config(request, io, Some(config)).await.map_err(|e| match e {
                tokio_tungstenite::tungstenite::Error::Http(r) => MsError { message: format!("the management server answered {}", r.status()), status: Some(r.status().as_u16()), bad_login: false },
                other => failed(other.to_string()),
            })?;
            Ok::<_, MsError>(ws)
        };
        let ws = tokio::time::timeout(WITHIN, opening).await.map_err(|_| failed("no answer in time".into()))??;
        Ok(Socket { ws, next: 0, early: vec![], ping_at: tokio::time::Instant::now() + QUIET })
    }

    /// Sends a command and waits for its answer (events that come meanwhile are kept for `next`).
    async fn ask(&mut self, mut command: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        command["commandId"] = json!(id);
        tokio::time::timeout(WITHIN, self.ws.send(Message::Text(command.to_string().into()))).await.map_err(|_| "the command could not be sent in time".to_string())?.map_err(|e| e.to_string())?;
        let waiting = async {
            loop {
                match self.ws.next().await {
                    Some(Ok(Message::Text(text))) => {
                        let v: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                        if v["commandId"].as_u64() == Some(id) {
                            return Ok(v);
                        }
                        self.early.extend(events_of(text.as_str()));
                    }
                    Some(Ok(Message::Close(frame))) => return Err(format!("the socket was closed{}", frame.map(|f| format!(": {}", f.reason)).unwrap_or_default())),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e.to_string()),
                    None => return Err("the socket was closed".into()),
                }
            }
        };
        tokio::time::timeout(WITHIN, waiting).await.map_err(|_| format!("no answer to {} in time", command["command"].as_str().unwrap_or("the command")))?
    }

    /// Starts a session, or takes up `session` again from the event `last` seen. Answers the id
    /// of the session and whether the old one was taken up (200) rather than a new one begun (201).
    pub async fn start_session(&mut self, session: &str, last: &str) -> Result<(String, bool), String> {
        let said = self.ask(json!({ "command": "startSession", "sessionId": session, "eventId": last })).await?;
        let status = said["status"].as_u64().unwrap_or(0);
        let id = said["sessionId"].as_str().unwrap_or("").to_string();
        if !(200..300).contains(&status) || id.is_empty() {
            return Err(format!("startSession was answered {status}{}", refusal(&said)));
        }
        Ok((id, status == 200 && !session.is_empty()))
    }

    /// Subscribes to the events of these types (ids), from any source. Answers the id of the subscription.
    pub async fn subscribe(&mut self, types: &[String]) -> Result<String, String> {
        let said = self.ask(json!({ "command": "addSubscription", "filters": [{ "modifier": "include", "resourceTypes": ["*"], "sourceIds": ["*"], "eventTypes": types }] })).await?;
        let status = said["status"].as_u64().unwrap_or(0);
        match said["subscriptionId"].as_str() {
            Some(id) if (200..300).contains(&status) => Ok(id.to_string()),
            _ => Err(format!("addSubscription was answered {status}{}", refusal(&said))),
        }
    }

    /// Ends a subscription; one that is not known any more is no failure.
    pub async fn unsubscribe(&mut self, id: &str) -> Result<(), String> {
        let said = self.ask(json!({ "command": "removeSubscription", "subscriptionId": id })).await?;
        let status = said["status"].as_u64().unwrap_or(0);
        if (200..300).contains(&status) || status == 404 { Ok(()) } else { Err(format!("removeSubscription was answered {status}{}", refusal(&said))) }
    }

    /// The next events, or the end of the socket. Waits as long as nothing comes, and pings
    /// meanwhile. May be dropped while it waits (a `select!`): nothing is lost.
    pub async fn next(&mut self) -> Came {
        if !self.early.is_empty() {
            return Came::Events(std::mem::take(&mut self.early));
        }
        loop {
            let came = tokio::select! {
                came = self.ws.next() => came,
                _ = tokio::time::sleep_until(self.ping_at) => {
                    self.ping_at = tokio::time::Instant::now() + QUIET;
                    match tokio::time::timeout(WITHIN, self.ws.send(Message::Ping(Default::default()))).await {
                        Ok(Ok(())) => continue,
                        _ => return Came::Closed("the connection broke".into()),
                    }
                }
            };
            self.ping_at = tokio::time::Instant::now() + QUIET;
            match came {
                Some(Ok(Message::Text(text))) => {
                    let events = events_of(text.as_str());
                    if !events.is_empty() {
                        return Came::Events(events);
                    }
                }
                Some(Ok(Message::Close(frame))) => return Came::Closed(frame.map(|f| f.reason.to_string()).unwrap_or_default()),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Came::Closed(e.to_string()),
                None => return Came::Closed(String::new()),
            }
        }
    }

    /// Closes the socket; whether Milestone answers the close is not waited for long.
    pub async fn close(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.ws.close(None)).await;
    }
}

/// What a refusal of a command said, for its line in the log.
fn refusal(said: &Value) -> String {
    let text = said["error"]["errorText"].as_str().or(said["error"].as_str()).or(said["message"].as_str()).unwrap_or("");
    if text.is_empty() { String::new() } else { format!(": {}", text.chars().take(200).collect::<String>()) }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_events_of_a_message_are_read_with_their_ids_in_small_letters() {
        let text = r#"{"events":[{"specversion":"1.0","type":"0FCB1955-0E80-4FD4-A78A-DB47EE89700C","source":"cameras/ABC-1","id":"e1","time":"2026-12-16T16:04:28.743Z","stategroupid":"x"},{"source":"no type"}]}"#;
        assert_eq!(events_of(text), vec![Event { id: "e1".into(), kind: "0fcb1955-0e80-4fd4-a78a-db47ee89700c".into(), source: "cameras/abc-1".into(), time: "2026-12-16T16:04:28.743Z".into() }]);
        assert!(events_of("{\"commandId\":1,\"status\":200}").is_empty());
        assert!(events_of("not json").is_empty());
        assert_eq!(events_of(r#"{"events":[{"type":"T","source":"userDefinedEvents/A"}]}"#)[0].source, "userDefinedEvents/a");
    }

    #[test]
    fn the_socket_is_at_the_address_of_the_management_server() {
        assert_eq!(address_of("https://vms.example/").unwrap(), "wss://vms.example/api/ws/events/v1");
        assert_eq!(address_of("http://vms.example:8080").unwrap(), "ws://vms.example:8080/api/ws/events/v1");
        assert!(address_of("ftp://vms.example").is_err());
        assert!(address_of("https://vms.example/other").is_err());
    }

    /// A client of a stand-in management server whose identity server answers as `token` says
    /// (given the number of the question, from 1).
    fn client(token: impl Fn(usize) -> (u16, String) + Send + 'static) -> Milestone {
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let base = crate::recorders::tests::stand_in(move |_, _| token(asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1));
        Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap()
    }

    #[tokio::test]
    async fn an_identity_server_that_does_not_answer_the_events_socket_opens_the_breaker() {
        let client = client(|_| (500, "down".into()));
        for _ in 0..5 {
            assert!(connect(&client, false, Some("ws://127.0.0.1:9/".into())).await.is_err());
        }
        assert!(client.breaker().wait().is_some(), "{}", client.breaker().state());
    }

    #[tokio::test]
    #[allow(clippy::result_large_err)] // the shape of the callback is tungstenite's
    async fn a_refused_token_is_renewed_once_and_is_an_answer_and_a_quiet_socket_is_pinged() {
        use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
        let client = client(|n| (200, json!({ "access_token": format!("t{n}"), "expires_in": 3600 }).to_string()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("ws://{}/", listener.local_addr().unwrap());
        let (pinged, mut pings) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let check = |request: &Request, response: Response| -> Result<Response, ErrorResponse> {
                    if request.headers()["authorization"] == "Bearer t2" {
                        return Ok(response);
                    }
                    let mut refused = ErrorResponse::new(None);
                    *refused.status_mut() = axum::http::StatusCode::UNAUTHORIZED;
                    Err(refused)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, check).await else { continue };
                while let Some(Ok(m)) = ws.next().await {
                    if m.is_ping() {
                        let _ = pinged.send(());
                    }
                }
            }
        });
        let (mut socket, renew_at) = connect(&client, false, Some(at)).await.map_err(|e| e.message).unwrap();
        let left = renew_at.saturating_duration_since(Instant::now());
        assert!(left > Duration::from_secs(3500) && left <= Duration::from_secs(3540), "{left:?}");
        assert_eq!(client.breaker().state()["failuresInARow"], 0, "a refusal is an answer");
        // Dropped and asked again faster than the socket is quiet, as a `select!` does it.
        for _ in 0..20 {
            let _ = tokio::time::timeout(Duration::from_millis(50), socket.next()).await;
        }
        assert!(pings.try_recv().is_ok(), "a socket without a word is pinged");
    }

    #[test]
    fn the_waits_double_until_a_socket_lived() {
        let mut wait = BackOff::new(Duration::from_secs(5));
        // A socket that opens and is closed at once is a failure like one that does not open.
        let waits = [0, 2, 0, 9, 10, 0].map(|lived| wait.after(Duration::from_secs(lived)).as_secs());
        assert_eq!(waits, [1, 2, 4, 5, 0, 1]);
    }
}
