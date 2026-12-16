//! Milestone's events socket (`/api/ws/events/v1` of the management server), as XVideo-Wall
//! listens to it (wall.rs): one connection, a session that can be taken up again after a short
//! break, and one subscription for the event types the entries name.
//!
//! Measured on 2026 R2 (AGENTS.md 6.18): commands are JSON with `command` and `commandId`, each
//! answered with the same `commandId` and an HTTP-like `status`. `startSession` with an empty
//! `sessionId` answers 201 and a new session; with the id of a session that is less than
//! `inactiveTimeoutSeconds` (30) gone and the id of the last event seen it answers 200 and sends
//! what was missed. Events come as `{"events":[{type, source, id, time, …}]}`. Nothing of it is
//! written to Milestone: a session and a subscription store nothing.

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

use crate::imageserver::Io;

/// How long the opening of the socket and the answer to one command may take.
const WITHIN: Duration = Duration::from_secs(10);
/// The largest message taken: a burst of events after a resume is a few KB per event.
const LARGEST: usize = 4 * 1024 * 1024;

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

/// An open events socket.
pub struct Socket {
    ws: tokio_tungstenite::WebSocketStream<Box<dyn Io>>,
    next: u64,
    /// Events that came while an answer to a command was awaited: handed out first by `next`.
    early: Vec<Event>,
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
    pub async fn open(address: &str, token: &str, accept_untrusted: bool) -> Result<Socket, String> {
        let url = reqwest::Url::parse(address).map_err(|e| format!("{address} is not valid: {e}"))?;
        let host = url.host_str().ok_or_else(|| format!("{address} names no host"))?.to_string();
        let tls = url.scheme() == "wss";
        let port = url.port().unwrap_or(if tls { 443 } else { 80 });
        let mut request = address.into_client_request().map_err(|e| format!("{address} is not valid: {e}"))?;
        request.headers_mut().insert("authorization", format!("Bearer {token}").parse().map_err(|_| "The token cannot be sent".to_string())?);
        let opening = async {
            // A name in brackets is an IPv6 address: connect takes it without them.
            let tcp = tokio::net::TcpStream::connect((host.trim_start_matches('[').trim_end_matches(']'), port)).await.map_err(|e| e.to_string())?;
            let _ = tcp.set_nodelay(true);
            let io: Box<dyn Io> = if tls {
                let connector = tokio_native_tls::native_tls::TlsConnector::builder()
                    .danger_accept_invalid_certs(accept_untrusted)
                    .danger_accept_invalid_hostnames(accept_untrusted)
                    .build()
                    .map_err(|e| format!("could not set up the encryption: {e}"))?;
                Box::new(tokio_native_tls::TlsConnector::from(connector).connect(&host, tcp).await.map_err(|e| e.to_string())?)
            } else {
                Box::new(tcp)
            };
            let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(LARGEST)).max_frame_size(Some(LARGEST));
            let (ws, _) = tokio_tungstenite::client_async_with_config(request, io, Some(config)).await.map_err(|e| match e {
                tokio_tungstenite::tungstenite::Error::Http(r) => format!("the management server answered {}", r.status()),
                other => other.to_string(),
            })?;
            Ok::<_, String>(ws)
        };
        let ws = tokio::time::timeout(WITHIN, opening).await.map_err(|_| "no answer in time".to_string())??;
        Ok(Socket { ws, next: 0, early: vec![] })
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

    /// The next events, or the end of the socket. Waits as long as nothing comes.
    pub async fn next(&mut self) -> Came {
        if !self.early.is_empty() {
            return Came::Events(std::mem::take(&mut self.early));
        }
        loop {
            match self.ws.next().await {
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
}
