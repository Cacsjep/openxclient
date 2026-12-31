//! Talking through the speaker of a camera, for who presses the button in the Viewing mode: the
//! mirror of sound.rs.
//!
//! The browser sends what its microphone hears over a WebSocket, and it goes to the speaker Milestone
//! relates to the camera over the speak requests of the ImageServer protocol ([D], Milestone's page
//! "ImageServer - audio speaker requests and responses"): HTTP POSTs on one kept connection to the
//! recording server, `connect`, `initialize`, `beginspeak`, one `speak` per piece of sound, `endspeak`,
//! `uninitialize`. The connection has the state, so the requests are written here by hand. With the
//! user's own token. [M] 2026 R2, 2026-12-31: heard on a real speaker (AGENTS.md 6.12).
//! The same requests play a stored sound of XRules (xsounds.rs), on several speakers of one
//! recording server at once and with the service's token.
//!
//! From the browser: binary messages of PCM, 16 bits little-endian, one channel, 8000 samples a
//! second, at most `CHUNK_AT_MOST` bytes. To the browser: text `{"type":"speak","state":…,"text":…}`:
//! `ready` (the text is the name of the speaker), then on an end `refused` (asking again gives the
//! same), `lost` (the connection broke) or `ended`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{close_code, Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::imageserver::{self, Io, Sound};
use crate::live::{self, Allowed, Browser, Live};
use crate::milestone::{Milestone, MsError};
use crate::ptz::UserToken;
use crate::recorders::{xml_escape, OwnToken, Recorder};
use crate::sound::{know, known, Known};

/// How many talks one user may have open.
const PER_USER: usize = 2;
/// One talk ends after this, so that a button that hangs does not hold a speaker.
const TALK_AT_MOST: Duration = Duration::from_secs(300);
/// The largest message of sound the page sends: 100 ms.
const CHUNK_AT_MOST: usize = 1600;
/// Messages of sound that wait for the recording server; when it is full the newest is dropped.
const WAITING: usize = 32;
const RATE: u64 = 8000;
/// Each of the two requests that free the speaker gets this long at most.
const FREE_WITHIN: Duration = Duration::from_secs(3);
/// The head and the body of an answer of the recording server are at most this long.
const HEAD_AT_MOST: usize = 16 * 1024;
const BODY_AT_MOST: usize = 64 * 1024;
const XML: &str = "text/xml";
const PACKET: &str = "application/x-genericbytedata-octet-stream";

const ACTION: &str = "Talk through speaker";
const NO_LONGER: &str = "Talking has ended: you are signed out, or Milestone no longer allows you to speak through this speaker.";
const TIME_UP: &str = "Talking ended after 5 minutes. Press the button again to go on.";
const TOO_MANY: &str = "You talk in too many tabs or windows at once.";

pub struct Speaks {
    live: Arc<Live>,
    /// Camera → the speakers Milestone relates to it.
    related: Known<Vec<String>>,
    /// User and speaker → its name, when it is enabled and they may read it.
    names: Known<Option<String>>,
    /// How many talks a user has open.
    open: Mutex<HashMap<String, usize>>,
    sockets: live::Sockets,
}

/// One open talk. Dropping it frees its place.
struct Seat(Arc<Speaks>, String);

impl Drop for Seat {
    fn drop(&mut self) {
        let mut open = self.0.open.lock().unwrap();
        if let Some(n) = open.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.1);
            }
        }
    }
}

impl Speaks {
    pub fn new(live: Arc<Live>) -> Arc<Speaks> {
        Arc::new(Speaks { live, related: Known::default(), names: Known::default(), open: Mutex::default(), sockets: live::Sockets::default() })
    }

    /// The id and the name of the speaker `user` talks through at a camera: the first one related to
    /// it that is enabled and that they may read. `own` is their login.
    pub async fn speaker(&self, own: &Milestone, user: &str, camera: &str) -> Result<Option<(String, String)>, MsError> {
        let changes = self.live.conn.changes();
        let related = match known(&self.related, camera, changes) {
            Some(related) => related,
            None => {
                let read = self.live.conn.need()?.related_devices("cameras", camera, "speakers").await?;
                know(&self.related, camera.to_string(), read.clone(), changes);
                read
            }
        };
        for id in related {
            let key = format!("{} {id}", user.to_lowercase());
            let name = match known(&self.names, &key, changes) {
                Some(name) => name,
                None => {
                    let name = own.speaker(&id).await?;
                    know(&self.names, key, name.clone(), changes);
                    name
                }
            };
            if let Some(name) = name {
                return Ok(Some((id, name)));
            }
        }
        Ok(None)
    }

    fn seat(self: &Arc<Self>, who: &str) -> Option<Seat> {
        let who = who.to_lowercase();
        let mut open = self.open.lock().unwrap();
        let n = open.entry(who.clone()).or_default();
        if *n >= PER_USER {
            return None;
        }
        *n += 1;
        Some(Seat(self.clone(), who))
    }

    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("speak", limit, None).await
    }
}

// ---------- to the recording server

/// Why there is no more talking.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ended {
    /// Asking again would give the same.
    Refused(String),
    /// The connection broke.
    Lost(String),
    /// The recording server did not take the token: a new one is asked for, then it is as `Lost`.
    Token(String),
}

struct Answer {
    status: u16,
    body: String,
}

/// The kept connection to a recording server, one request and its answer at a time.
pub(crate) struct Wire {
    io: Box<dyn Io>,
    /// What was read and belongs to no answer yet.
    read: Vec<u8>,
    host: String,
    request: u32,
    /// How long one request and its answer may take.
    within: Duration,
}

impl Wire {
    fn new(io: Box<dyn Io>, host: String, within: Duration) -> Wire {
        Wire { io, read: Vec::new(), host, request: 0, within }
    }

    /// One `POST /imageserver?methodcall=…`. The error is for the log: the connection is of no use after it.
    async fn post(&mut self, method: &str, kind: Option<&str>, body: &[u8]) -> Result<Answer, String> {
        self.request = self.request.wrapping_add(1);
        let kind = kind.map(|k| format!("Content-Type: {k}\r\n")).unwrap_or_default();
        let mut request = format!("POST /imageserver?methodcall={method} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nX-RequestId: {}\r\n{kind}\r\n", self.host, body.len(), self.request).into_bytes();
        request.extend_from_slice(body);
        let within = self.within;
        let exchange = async {
            self.io.write_all(&request).await.map_err(|e| e.to_string())?;
            self.io.flush().await.map_err(|e| e.to_string())?;
            self.answer().await
        };
        tokio::time::timeout(within, exchange).await.map_err(|_| "no answer in time".to_string())?
    }

    async fn more(&mut self) -> Result<(), String> {
        let mut chunk = [0u8; 2048];
        match self.io.read(&mut chunk).await {
            Ok(0) => Err("the connection was closed".into()),
            Ok(n) => {
                self.read.extend(chunk.iter().take(n));
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Status line, headers, and as many bytes as `Content-Length` says. An answer without it is
    /// refused: there would be no telling where it ends ([U]: that every answer has it).
    async fn answer(&mut self) -> Result<Answer, String> {
        let end = loop {
            if let Some(end) = self.read.windows(4).take(HEAD_AT_MOST).position(|w| w == b"\r\n\r\n") {
                break end;
            }
            if self.read.len() >= HEAD_AT_MOST {
                return Err("an answer with too long a header".into());
            }
            self.more().await?;
        };
        let head = String::from_utf8_lossy(self.read.get(..end).unwrap_or_default()).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or("").split_whitespace();
        let status = first.next().filter(|v| v.starts_with("HTTP/1.")).and_then(|_| first.next()).and_then(|s| s.parse::<u16>().ok()).ok_or("an answer that is not HTTP")?;
        let length = lines.filter_map(|l| l.split_once(':')).find(|(key, _)| key.trim().eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()).ok_or("an answer without a length")?;
        if length > BODY_AT_MOST {
            return Err("an answer with too long a body".into());
        }
        let (from, total) = (end + 4, end + 4 + length);
        while self.read.len() < total {
            self.more().await?;
        }
        let body = String::from_utf8_lossy(self.read.get(from..total).unwrap_or_default()).into_owned();
        self.read.drain(..total.min(self.read.len()));
        Ok(Answer { status, body })
    }

    /// Frees the speakers, whatever happened before; what does not work is only logged.
    async fn free(&mut self, speakers: &[String]) {
        self.within = self.within.min(FREE_WITHIN);
        for method in ["endspeak", "uninitialize"] {
            let said = match self.post(method, None, &[]).await {
                Ok(answer) if answer.status == 200 => continue,
                Ok(answer) => format!("status {}", answer.status),
                Err(why) => why,
            };
            crate::warn!("the speaker may not be freed speaker={} call={method} {}", speakers.join(","), crate::log::kv("said", &said));
        }
    }
}

/// What an answer to `connect`, `initialize`, `beginspeak` or `speak` means.
fn verdict(recorder: &str, answer: &Answer) -> Result<(), Ended> {
    let busy = || Ended::Lost(format!("{recorder} is busy. Try again in a moment."));
    let token = || Ended::Token(format!("{recorder} did not take the token of your sign-in."));
    Err(match answer.status {
        200 => return Ok(()),
        // [D] errorNumber 20001 is about the token; subErrorNumber 4 is "retry later".
        400 if imageserver::tag(&answer.body, "errornumber").as_deref() == Some("20001") => {
            if imageserver::tag(&answer.body, "suberrornumber").as_deref() == Some("4") { busy() } else { token() }
        }
        401 => token(),
        403 => Ended::Refused(format!("{recorder} does not allow you to speak through this speaker.")),
        409 => {
            let reason = imageserver::tag(&answer.body, "errorreason").unwrap_or_default();
            let reason = reason.split_whitespace().collect::<Vec<_>>().join(" ");
            let reason = crate::models::cut(reason.trim_end_matches('.'), 200);
            Ended::Refused(if reason.is_empty() { format!("{recorder} cannot use this speaker now: somebody else may be talking through it.") } else { format!("{recorder} refused the speaker: {reason}.") })
        }
        503 => busy(),
        status => Ended::Lost(format!("{recorder} answered {status} to the request to speak.")),
    })
}

/// How much sound was handed to the recording server: packets, and bytes of PCM.
pub(crate) type Count = Arc<(AtomicU64, AtomicU64)>;

/// Numbers the audio packets and gives each the time of its first sample: without gaps, counted
/// from the first one.
struct Packets {
    began: u64,
    samples: u64,
    sequence: u16,
}

impl Packets {
    fn next(&mut self, data: Bytes) -> Vec<u8> {
        let samples = data.len() as u64 / 2;
        let timestamp_ms = self.began.saturating_add(self.samples.saturating_mul(1000) / RATE);
        let packet = imageserver::sound_packet(&Sound { codec: 1, sub: 0, channels: 1, bits: 16, rate: RATE as u32, timestamp_ms, data }, self.sequence);
        (self.samples, self.sequence) = (self.samples.saturating_add(samples), self.sequence.wrapping_add(1));
        packet
    }
}

/// Everything said over an open connection, until `sound` has no sender left. `ready` is told once
/// the recording server takes sound. The speakers (at least one, each a GUID) are freed on the way out.
pub(crate) async fn session(wire: &mut Wire, recorder: &str, speakers: &[String], token: &str, sound: &mut mpsc::Receiver<Bytes>, ready: mpsc::Sender<()>, sent: &Count) -> Result<(), Ended> {
    let connect = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodcall><token>{}</token></methodcall>", xml_escape(token));
    let answer = wire.post("connect", Some(XML), connect.as_bytes()).await.map_err(|why| unanswered(recorder, &why))?;
    verdict(recorder, &answer)?;
    let spoken = speaking(wire, recorder, speakers, sound, ready, sent).await;
    wire.free(speakers).await;
    spoken
}

fn unanswered(recorder: &str, why: &str) -> Ended {
    crate::warn!("the request to speak got no answer {} {}", crate::log::kv("recorder", recorder), crate::log::kv("said", why));
    Ended::Lost(format!("{recorder} did not answer the request to speak."))
}

async fn speaking(wire: &mut Wire, recorder: &str, speakers: &[String], sound: &mut mpsc::Receiver<Bytes>, ready: mpsc::Sender<()>, sent: &Count) -> Result<(), Ended> {
    // Each is a GUID: `related_devices` and the check of a rule take nothing else.
    for (method, exclusive) in [("initialize", ""), ("beginspeak", "<exclusive>yes</exclusive>")] {
        // Released meanwhile: the speaker is not taken any more.
        if sound.is_closed() && sound.is_empty() {
            return Ok(());
        }
        // [D] a list of devices, one `<device>` each.
        let devices: String = speakers.iter().map(|speaker| format!("<device><id>{}</id>{exclusive}</device>", xml_escape(speaker))).collect();
        let body = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><action>speak</action><devices>{devices}</devices></methodcall>");
        let answer = wire.post(method, Some(XML), body.as_bytes()).await.map_err(|why| unanswered(recorder, &why))?;
        verdict(recorder, &answer)?;
    }
    // One place, used once: it cannot be full, and nobody left to hear it is no trouble.
    let _ = ready.try_send(());
    let mut packets = Packets { began: u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0), samples: 0, sequence: 0 };
    while let Some(chunk) = sound.recv().await {
        let bytes = chunk.len() as u64;
        let answer = wire.post("speak", Some(PACKET), &packets.next(chunk)).await.map_err(|why| {
            crate::warn!("sound could not be sent speaker={} {}", speakers.join(","), crate::log::kv("said", &why));
            Ended::Lost(format!("The connection to {recorder} was lost while talking."))
        })?;
        verdict(recorder, &answer)?;
        sent.0.fetch_add(1, Ordering::Relaxed);
        sent.1.fetch_add(bytes, Ordering::Relaxed);
    }
    Ok(())
}

/// A new connection to a recording server for the speak requests; the error is its sentence.
pub(crate) async fn dial(live: &Live, r: &Recorder) -> Result<Wire, String> {
    let (addresses, _) = live.recorders.addresses(r).await?;
    let io = imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await.map_err(|e| crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why))?;
    let host = if r.host.contains(':') { format!("[{}]:{}", r.host, r.port) } else { format!("{}:{}", r.host, r.port) };
    Ok(Wire::new(io, host, live.pace.dial))
}

struct Talker {
    hub: Arc<Speaks>,
    token: UserToken,
    speaker: String,
    sent: Count,
}

impl Talker {
    async fn run(self, mut sound: mpsc::Receiver<Bytes>, ready: mpsc::Sender<()>) -> Result<(), Ended> {
        let live = &self.hub.live;
        let r = live.place_of("speakers", &self.speaker).await.map_err(|(_, text)| Ended::Lost(text))?.recorder;
        let own = OwnToken::get(&self.token).await.map_err(Ended::Lost)?;
        let mut wire = dial(live, &r).await.map_err(|why| {
            live.forget(&self.speaker);
            Ended::Lost(why)
        })?;
        match session(&mut wire, &r.name, std::slice::from_ref(&self.speaker), &own.token, &mut sound, ready, &self.sent).await {
            Err(Ended::Token(text)) => {
                own.refused().await;
                Err(Ended::Lost(text))
            }
            other => other,
        }
    }
}

// ---------- the socket

/// The Activity entry of a talk: that it began, or with `refused` why the recording server would not.
fn enter(hub: &Arc<Speaks>, who: &str, camera: &str, speaker: &str, refused: Option<String>) {
    let (hub, who, camera, speaker) = (hub.clone(), who.to_string(), camera.to_string(), speaker.to_string());
    crate::log::spawn(async move {
        let detail = format!("{}: {speaker}", hub.live.name(&camera).await);
        match refused {
            None => hub.live.store.audit(&who, ACTION, &detail, true),
            Some(why) => hub.live.store.audit(&who, ACTION, &crate::api::with_why(&detail, &why), false),
        }
    });
}

/// `speaker` is its id and name; `allowed` is asked now and then while it is open.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(hub: Arc<Speaks>, who: String, token: UserToken, camera: String, speaker: (String, String), headers: &HeaderMap, secure: bool, allowed: Allowed, ws: WebSocketUpgrade) -> Response {
    if !crate::api::same_origin(headers, None, secure) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "This request did not come from the page of this service" }))).into_response();
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| crate::log::with(rid, serve(hub, socket, who, token, camera, speaker, allowed)))
}

async fn serve(hub: Arc<Speaks>, socket: WebSocket, who: String, token: UserToken, camera: String, (speaker, name): (String, String), allowed: Allowed) {
    let (sink, mut source) = socket.split();
    let pace = hub.live.pace.clone();
    let mut page = Browser::new(sink, pace.send);
    let mut door = hub.sockets.enter();
    let word = |state: &str, text: &str| json!({ "type": "speak", "state": state, "text": text }).to_string();
    let Some(_seat) = hub.seat(&who) else {
        crate::warn!("speak socket refused: too many open {}", crate::log::kv("user", &who));
        page.say(word("refused", TOO_MANY)).await;
        page.close(None, &mut source).await;
        return;
    };
    let began = Instant::now();
    crate::info!("speak socket open camera={camera} speaker={speaker} {}", crate::log::kv("user", &who));

    let (sound, sounds) = mpsc::channel::<Bytes>(WAITING);
    let (ready, mut readied) = mpsc::channel::<()>(1);
    let sent = Count::default();
    let mut talking = Box::pin(Talker { hub: hub.clone(), token, speaker: speaker.clone(), sent: sent.clone() }.run(sounds, ready));
    let mut talks = false;
    let mut done = None;
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval_at(Instant::now() + pace.ping, pace.ping);
    let mut check = live::Recheck::new(allowed, pace.ping * 3);
    let mut reason = String::from("sending to the browser failed");
    let mut with = None;
    let mut open = true;
    while open {
        tokio::select! {
            Some(()) = readied.recv(), if !talks => {
                talks = true;
                enter(&hub, &who, &camera, &name, None);
                open = page.say(word("ready", &name)).await;
            }
            ended = &mut talking => {
                let said = match &ended {
                    // Only when nothing more can come, and that is after this loop.
                    Ok(()) => None,
                    Err(Ended::Refused(text)) => Some(("refused", text.clone())),
                    Err(Ended::Lost(text) | Ended::Token(text)) => Some(("lost", text.clone())),
                };
                if let Some((state, text)) = said {
                    page.say(word(state, &text)).await;
                    reason = text;
                }
                done = Some(ended);
                break;
            }
            message = source.next() => match message {
                Some(Ok(Message::Binary(data))) => {
                    heard = Instant::now();
                    if data.len() > CHUNK_AT_MOST || data.len() % 2 != 0 {
                        reason = "the browser sent what is no sound".into();
                        with = Some((close_code::PROTOCOL, "This is not sound"));
                        break;
                    }
                    if talks && !data.is_empty() {
                        // Full: the newest is dropped, so that what is heard does not fall behind.
                        let _ = sound.try_send(data);
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                    reason = "closed by the browser".into();
                    break;
                }
                Some(Ok(_)) => heard = Instant::now(),
            },
            _ = tokio::time::sleep_until(began + TALK_AT_MOST) => {
                page.say(word("ended", TIME_UP)).await;
                reason = "the time of a talk is over".into();
                break;
            }
            _ = ping.tick() => {
                if heard.elapsed() > pace.ping * 3 {
                    reason = "the browser no longer answers".into();
                    break;
                }
                check.begin();
                open = page.ping().await;
            }
            still = check.answer() => if !still {
                page.say(word("ended", NO_LONGER)).await;
                reason = "signed out or no longer allowed".into();
                break;
            },
            _ = door.stopping() => {
                reason = live::STOPPING.into();
                with = Some(live::GOING_AWAY);
                break;
            }
        }
    }
    // No more sound: what waits is still sent, then the speaker is freed.
    drop(sound);
    let finishing = async {
        match done {
            Some(done) => Some(done),
            None => tokio::time::timeout(pace.dial * 3, &mut talking).await.ok(),
        }
    };
    let (_, done) = tokio::join!(page.close(with, &mut source), finishing);
    if !talks && readied.try_recv().is_ok() {
        enter(&hub, &who, &camera, &name, None);
    }
    match done {
        Some(Err(Ended::Refused(text))) => enter(&hub, &who, &camera, &name, Some(text)),
        Some(Err(Ended::Lost(text) | Ended::Token(text))) if text != reason => crate::warn!("talking did not end well speaker={speaker} {}", crate::log::kv("said", &text)),
        None => crate::warn!("talking did not end in time, the speaker may not be freed speaker={speaker}"),
        _ => {}
    }
    crate::info!("speak socket closed camera={camera} speaker={speaker} {} s={} packets={} bytes={} {}", crate::log::kv("user", &who), began.elapsed().as_secs(), sent.0.load(Ordering::Relaxed), sent.1.load(Ordering::Relaxed), crate::log::kv("reason", &reason));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::imageserver::{samples, Client, Event};

    const SPEAKER: &str = "7a1b2c3d-4e5f-4a6b-8c9d-0e1f2a3b4c5d";

    #[tokio::test]
    async fn the_audio_packet_says_its_samples_time_and_number_and_is_read_back() {
        let mut packets = Packets { began: 1000, samples: 0, sequence: u16::MAX };
        let first = packets.next(Bytes::from(vec![1u8; 1600]));
        let second = packets.next(Bytes::from(vec![2u8; 320]));
        let header = [&[0x00, 0x20][..], &1642u32.to_be_bytes(), &[0, 1, 0xFF, 0xFF, 0, 0], &1000u64.to_be_bytes(), &800u32.to_be_bytes(), &[1, 16], &8000u32.to_be_bytes(), &[0; 12]].concat();
        assert_eq!((first.len(), &first[..42], &first[42..]), (1642, &header[..], &vec![1u8; 1600][..]));
        // The number wraps, and the time goes on by the samples before.
        assert_eq!((&second[8..10], &second[12..20], &second[20..24]), (&[0u8, 0][..], &1100u64.to_be_bytes()[..], &160u32.to_be_bytes()[..]));

        let (near, mut far) = tokio::io::duplex(64 * 1024);
        far.write_all(&samples::response(5, "", &first)).await.unwrap();
        let mut client = Client::sound(Box::new(near), SPEAKER, false);
        assert_eq!(client.next().await, Event::Sound(Sound { codec: 1, sub: 0, channels: 1, bits: 16, rate: 8000, timestamp_ms: 1000, data: Bytes::from(vec![1u8; 1600]) }));
    }

    /// A recording server: answers each request with what `answer` says of its method, until the
    /// connection ends. Gives what it was asked, as (head, body).
    pub(crate) async fn recorder(answer: fn(&str) -> (u16, &'static str)) -> (Wire, tokio::task::JoinHandle<Vec<(String, Vec<u8>)>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (mut seen, mut asked) = (Vec::new(), Vec::new());
            loop {
                if let Some(end) = seen.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8(seen[..end].to_vec()).unwrap();
                    let length: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                    if seen.len() >= end + 4 + length {
                        let method = head.split("methodcall=").nth(1).unwrap().split(' ').next().unwrap().to_string();
                        asked.push((head, seen[end + 4..end + 4 + length].to_vec()));
                        seen.drain(..end + 4 + length);
                        let (status, body) = answer(&method);
                        socket.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
                        continue;
                    }
                }
                let mut chunk = [0u8; 4096];
                match socket.read(&mut chunk).await {
                    Ok(n) if n > 0 => seen.extend_from_slice(&chunk[..n]),
                    _ => return asked,
                }
            }
        });
        let stream = tokio::net::TcpStream::connect(at).await.unwrap();
        (Wire::new(Box::new(stream), "vms.example:7563".into(), Duration::from_secs(5)), server)
    }

    /// Talks `chunks` to a recording server that answers as `answer`: how it ended, whether it was ready, and what was asked.
    async fn talked(answer: fn(&str) -> (u16, &'static str), chunks: usize) -> (Result<(), Ended>, bool, Vec<(String, Vec<u8>)>) {
        let (mut wire, server) = recorder(answer).await;
        let (sound, mut sounds) = mpsc::channel(WAITING);
        for _ in 0..chunks {
            sound.try_send(Bytes::from_static(&[3; 320])).unwrap();
        }
        drop(sound);
        let (ready, mut readied) = mpsc::channel(1);
        let sent = Count::default();
        let ended = session(&mut wire, "Recorder", &[SPEAKER.to_string()], "TOKEN#a&b#", &mut sounds, ready, &sent).await;
        drop(wire);
        (ended, readied.try_recv().is_ok(), server.await.unwrap())
    }

    pub(crate) fn methods(asked: &[(String, Vec<u8>)]) -> Vec<&str> {
        asked.iter().map(|(head, _)| head.split("methodcall=").nth(1).unwrap().split(' ').next().unwrap()).collect()
    }

    #[tokio::test]
    async fn a_talk_is_asked_for_in_order_and_the_speaker_freed() {
        let (ended, ready, asked) = talked(|_| (200, ""), 2).await;
        assert_eq!((ended, ready), (Ok(()), true));
        assert_eq!(methods(&asked), ["connect", "initialize", "beginspeak", "speak", "speak", "endspeak", "uninitialize"]);
        for (number, (head, body)) in asked.iter().enumerate() {
            assert!(head.starts_with("POST /imageserver?methodcall=") && head.contains(" HTTP/1.1\r\n") && head.contains("\r\nHost: vms.example:7563\r\n") && head.contains(&format!("\r\nX-RequestId: {}", number + 1)), "{head}");
            assert_eq!(String::from_utf8_lossy(body).contains("TOKEN#a&amp;b#"), number == 0, "the token is in connect only");
        }
        assert!(asked[..3].iter().all(|(head, _)| head.contains("Content-Type: text/xml")) && asked[3].0.contains(&format!("Content-Type: {PACKET}")));
        assert_eq!(String::from_utf8_lossy(&asked[0].1), "<?xml version=\"1.0\" encoding=\"UTF-8\"?><methodcall><token>TOKEN#a&amp;b#</token></methodcall>");
        assert_eq!(String::from_utf8_lossy(&asked[1].1), format!("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodcall><action>speak</action><devices><device><id>{SPEAKER}</id></device></devices></methodcall>"));
        assert!(String::from_utf8_lossy(&asked[2].1).contains(&format!("<id>{SPEAKER}</id><exclusive>yes</exclusive></device>")));
        assert_eq!((asked[3].1.len(), &asked[4].1[8..10]), (362, &[0u8, 1][..]));
        assert!(asked[5..].iter().all(|(head, body)| body.is_empty() && head.contains("Content-Length: 0") && !head.contains("Content-Type")));
    }

    #[tokio::test]
    async fn a_speaker_the_recording_server_refuses_is_said_with_its_reason_and_freed() {
        let (ended, ready, asked) = talked(|method| if method == "beginspeak" { (409, "<methodresponse><devices><device><id>x</id><success>no</success><errorreason>The device\n is in use.</errorreason></device></devices></methodresponse>") } else { (200, "") }, 1).await;
        assert_eq!((ended, ready), (Err(Ended::Refused("Recorder refused the speaker: The device is in use.".into())), false));
        assert_eq!(methods(&asked), ["connect", "initialize", "beginspeak", "endspeak", "uninitialize"]);
        let (ended, ..) = talked(|method| if method == "speak" { (403, "") } else { (200, "") }, 1).await;
        assert_eq!(ended, Err(Ended::Refused("Recorder does not allow you to speak through this speaker.".into())));
        let (ended, ..) = talked(|method| if method == "initialize" { (409, "") } else { (200, "") }, 1).await;
        assert_eq!(ended, Err(Ended::Refused("Recorder cannot use this speaker now: somebody else may be talking through it.".into())));
    }

    #[tokio::test]
    async fn a_token_the_recording_server_does_not_take_is_told_apart() {
        let token = Err(Ended::Token("Recorder did not take the token of your sign-in.".into()));
        let (ended, ready, asked) = talked(|_| (401, ""), 1).await;
        assert_eq!((ended, ready, methods(&asked)), (token.clone(), false, vec!["connect"]));
        let (ended, ..) = talked(|_| (400, "<methodresponse><errorNumber>20001</errorNumber><subErrorNumber>3</subErrorNumber></methodresponse>"), 1).await;
        assert_eq!(ended, token);
        let (ended, ..) = talked(|_| (503, ""), 1).await;
        assert_eq!(ended, Err(Ended::Lost("Recorder is busy. Try again in a moment.".into())));
    }

    /// What is read of an answer that arrives in these pieces.
    async fn answered(pieces: Vec<Vec<u8>>) -> Result<(u16, String), String> {
        let (near, mut far) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move {
            let _ = far.read(&mut [0u8; 4096]).await;
            for piece in pieces {
                let _ = far.write_all(&piece).await;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            // Kept open: an answer that is refused is not waited for to its end.
            std::future::pending::<()>().await;
        });
        let answer = Wire::new(Box::new(near), "vms.example:7563".into(), Duration::from_secs(5)).post("endspeak", None, &[]).await;
        server.abort();
        answer.map(|a| (a.status, a.body))
    }

    #[tokio::test]
    async fn an_answer_split_over_reads_is_read_and_one_without_a_length_or_too_long_is_refused() {
        let pieces = ["HTTP/1.1 4", "09 Conflict\r\nConte", "nt-Length: 5\r\n", "\r\nab", "cde"].map(|p| p.as_bytes().to_vec());
        assert_eq!(answered(pieces.into()).await, Ok((409, "abcde".into())));
        assert_eq!(answered(vec![b"HTTP/1.1 200 OK\r\n\r\nand on and on".to_vec()]).await, Err("an answer without a length".into()));
        assert_eq!(answered(vec![format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", BODY_AT_MOST + 1).into_bytes()]).await, Err("an answer with too long a body".into()));
        assert_eq!(answered(vec![b"HTTP/1.1 200 OK\r\nX: ".to_vec(), vec![b'x'; HEAD_AT_MOST]]).await, Err("an answer with too long a header".into()));
    }
}
