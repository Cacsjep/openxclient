//! The sound of a camera's microphone, live and recorded, for who listens in the Viewing mode.
//!
//! A microphone is a device of its own at the recording server: it is asked for over a second
//! connection of the same protocol as video (imageserver.rs), and what it sends is read after
//! Milestone's documentation ([D], AGENTS.md 6.12). Which microphone belongs to a camera is what
//! Milestone relates to it (the camera's client settings). One connection per listener, with the
//! user's own token; the page has one camera sound at a time.
//!
//! To the browser: text `{"type":"sound","state":…,"text":…}` when it ends (`refused`: not tried
//! again; `lost`: tried again; `ended`), and binary packets: what it is (1: PCM of 16 bits,
//! little-endian, 2: AAC with ADTS headers), channels, two zeros, samples a second (u32), the time
//! of the first sample (u64, ms), then the data. From the browser, of recorded sound only:
//! `{"type":"play","time":ms}` at every begin and jump, and `{"type":"stop"}`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::imageserver::{self, Client, Event, Sound};
use crate::live::{self, Allowed, Browser, Live, Noted, Out};
use crate::milestone::{Milestone, MsError};
use crate::ptz::UserToken;
use crate::recorders::OwnToken;

/// How long it counts which microphone a camera has, and whether a user may read it.
const KNOWN_FOR: Duration = Duration::from_secs(300);
const KNOWN_AT_MOST: usize = 4096;
/// How many sounds one user may have open: a tab has one.
const PER_USER: usize = 4;
/// Recorded sound is sent this far ahead of what is heard.
const AHEAD_MS: i64 = 3000;
/// At the end of the recordings: looked again for what was recorded since.
const EDGE: Duration = Duration::from_secs(1);

const NO_LONGER: &str = "The sound has ended: you are signed out, or Milestone no longer allows you to listen to this microphone.";

/// What was read, when, and after how many changes of the configuration.
pub(crate) type Known<T> = Mutex<HashMap<String, (T, std::time::Instant, u64)>>;

pub(crate) fn known<T: Clone>(all: &Known<T>, key: &str, changes: u64) -> Option<T> {
    all.lock().unwrap().get(key).filter(|(_, at, of)| at.elapsed() < KNOWN_FOR && *of == changes).map(|(value, ..)| value.clone())
}

pub(crate) fn know<T>(all: &Known<T>, key: String, value: T, changes: u64) {
    let mut all = all.lock().unwrap();
    if all.len() >= KNOWN_AT_MOST {
        all.retain(|_, (_, at, of)| at.elapsed() < KNOWN_FOR && *of == changes);
        if all.len() >= KNOWN_AT_MOST {
            all.clear();
        }
    }
    all.insert(key, (value, std::time::Instant::now(), changes));
}

pub struct Sounds {
    live: Arc<Live>,
    /// Camera → the microphones Milestone relates to it.
    related: Known<Vec<String>>,
    /// User and microphone → its name, when it is enabled and they may read it.
    names: Known<Option<String>>,
    /// How many sounds a user has open.
    open: Mutex<HashMap<String, usize>>,
    noted: Noted,
    sockets: live::Sockets,
}

/// One open sound. Dropping it frees its place.
struct Seat(Arc<Sounds>, String);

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

impl Sounds {
    pub fn new(live: Arc<Live>) -> Arc<Sounds> {
        Arc::new(Sounds { live, related: Known::default(), names: Known::default(), open: Mutex::default(), noted: Mutex::default(), sockets: live::Sockets::default() })
    }

    /// The id and the name of the microphone `user` hears with a camera: the first one related to
    /// it that is enabled and that they may read. `own` is their login.
    pub async fn microphone(&self, own: &Milestone, user: &str, camera: &str) -> Result<Option<(String, String)>, MsError> {
        let changes = self.live.conn.changes();
        let related = match known(&self.related, camera, changes) {
            Some(related) => related,
            None => {
                let read = self.live.conn.need()?.related_devices("cameras", camera, "microphones").await?;
                know(&self.related, camera.to_string(), read.clone(), changes);
                read
            }
        };
        for id in related {
            let key = format!("{} {id}", user.to_lowercase());
            let name = match known(&self.names, &key, changes) {
                Some(name) => name,
                None => {
                    let name = own.microphone(&id).await?;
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

    /// Where the microphone a user hears with a camera has recordings, as marks like those of its video (`Recorders::timeline`);
    /// none without a microphone, or when the recording server does not say: the row of the camera is drawn without it.
    pub async fn line(&self, own: &Milestone, user: &str, camera: &str, token: &UserToken, (begin, interval, count): (i64, i64, u32)) -> Option<String> {
        let (id, _) = self.microphone(own, user, camera).await.ok()??;
        let place = self.live.place_of("microphones", &id).await.ok()?;
        let line = self.live.recorders.timeline(&place.recorder, token, &id, begin, interval, count).await;
        line.map_err(|e| crate::warn!("the recordings of a microphone could not be looked up camera={camera} {}", crate::log::kv("said", &e))).ok().map(|l| l.recorded)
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
        self.sockets.close_all("sound", limit, None).await
    }
}

// ---------- what a browser can play

/// A sample of G.711 as 16 bits: µ-law.
fn mu_law(coded: u8) -> i16 {
    let u = !coded;
    let t = ((i16::from(u & 0x0F) << 3) + 0x84) << ((u & 0x70) >> 4);
    if u & 0x80 != 0 { 0x84 - t } else { t - 0x84 }
}

/// A sample of G.711 as 16 bits: A-law.
fn a_law(coded: u8) -> i16 {
    let a = coded ^ 0x55;
    let segment = (a & 0x70) >> 4;
    let t = i16::from(a & 0x0F) << 4;
    let t = if segment == 0 { t + 8 } else { (t + 0x108) << (segment - 1) };
    if a & 0x80 != 0 { t } else { -t }
}

/// The content of a packet as everyone can play it, and what it is (1: PCM of 16 bits,
/// little-endian, 2: AAC with ADTS headers), or the sentence why it cannot be played.
pub fn playable(sound: &Sound) -> Result<(u8, Vec<u8>), String> {
    if !(1..=2).contains(&sound.channels) || !(8000..=96_000).contains(&sound.rate) {
        return Err(format!("This microphone sends {} channels at {} Hz, which cannot be played here.", sound.channels, sound.rate));
    }
    let samples = |of: fn(u8) -> i16| sound.data.iter().flat_map(|b| of(*b).to_le_bytes()).collect::<Vec<u8>>();
    Ok(match (sound.codec, sound.sub, sound.bits) {
        (0x0001, _, 16) => (1, sound.data.to_vec()),
        // As in a WAVE file: 8 bits are unsigned.
        (0x0001, _, 8) => (1, samples(|b| (i16::from(b) - 128) << 8)),
        (0x0002 | 0x0003, 1, _) => (1, samples(mu_law)),
        (0x0002 | 0x0003, 2, _) => (1, samples(a_law)),
        (0x0011 | 0x0012, ..) => (2, sound.data.to_vec()),
        (codec, ..) => {
            let name = match codec {
                0x0004 => "G.721".to_string(),
                0x0007 => "G.723".to_string(),
                0x0009 => "G.726".to_string(),
                other => format!("an unknown format ({other:#06x})"),
            };
            return Err(format!("This microphone sends its sound as {name}, which cannot be played here. G.711 and AAC can."));
        }
    })
}

/// One packet for the browser, or the sentence why it cannot be played.
fn wire(sound: &Sound) -> Result<Bytes, String> {
    let (kind, data) = playable(sound)?;
    let mut out = Vec::with_capacity(16 + data.len());
    out.extend_from_slice(&[kind, sound.channels, 0, 0]);
    out.extend_from_slice(&sound.rate.to_be_bytes());
    out.extend_from_slice(&sound.timestamp_ms.to_be_bytes());
    out.extend_from_slice(&data);
    Ok(out.into())
}

// ---------- from the recording server

/// What the page plays of the recordings: from this time, since then. Nothing while it stands.
type Playing = Option<(i64, Instant)>;

/// Why there is no more sound.
enum Ended {
    /// The browser is gone.
    Closed,
    /// Asking again would give the same.
    Refused(String),
    /// The connection broke.
    Lost(String),
}

struct Feeder {
    hub: Arc<Sounds>,
    token: UserToken,
    microphone: String,
    out: mpsc::Sender<Out>,
}

/// What comes between the packets: the end of the connection, or a renewed token that is refused.
async fn other(event: Event, own: &OwnToken) -> Result<(), Ended> {
    match event {
        Event::Closed(why) => Err(Ended::Lost(why)),
        Event::Reply { connected: Some(false), .. } => {
            own.refused().await;
            Err(Ended::Lost("The recording server did not take the renewed token.".into()))
        }
        _ => Ok(()),
    }
}

async fn renew(client: &mut Client, own: &mut OwnToken) -> Result<(), Ended> {
    match own.renewed().await {
        Some(fresh) => client.update_token(&fresh).await.map_err(Ended::Lost),
        None => Ok(()),
    }
}

impl Feeder {
    async fn connect(&self, recorded: bool) -> Result<(Client, OwnToken), Ended> {
        let live = &self.hub.live;
        let r = live.place_of("microphones", &self.microphone).await.map_err(|(_, text)| Ended::Lost(text))?.recorder;
        let own = OwnToken::get(&self.token).await.map_err(Ended::Lost)?;
        let (addresses, _) = live.recorders.addresses(&r).await.map_err(Ended::Lost)?;
        let io = imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await.map_err(|e| {
            live.forget(&self.microphone);
            Ended::Lost(crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why))
        })?;
        let mut client = Client::sound(io, &self.microphone, recorded);
        match tokio::time::timeout(live.pace.dial, client.connect(&own.token)).await {
            Ok(Ok(Ok(()))) => Ok((client, own)),
            Ok(Ok(Err(reason))) => {
                let text = format!("{} refused the microphone: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.'));
                if live::token_trouble(&reason) {
                    own.refused().await;
                    return Err(Ended::Lost(text));
                }
                Err(Ended::Refused(text))
            }
            // What a recording server does for a device that is disabled or that it does not know.
            Ok(Err(_)) => Err(Ended::Refused(format!("{} gives no sound of this microphone.", r.name))),
            Err(_) => Err(Ended::Lost(format!("{} did not answer the request for sound.", r.name))),
        }
    }

    async fn send(&self, sound: &Sound) -> Result<(), Ended> {
        self.out.send(Out::Binary(wire(sound).map_err(Ended::Refused)?)).await.map_err(|_| Ended::Closed)
    }

    async fn live(self) -> Result<(), Ended> {
        let pace = self.hub.live.pace.clone();
        let (mut client, mut own) = self.connect(false).await?;
        client.listen().await.map_err(Ended::Lost)?;
        let mut heard = false;
        let mut last = Instant::now();
        loop {
            tokio::select! {
                event = client.next() => match event {
                    Event::Sound(sound) => {
                        (heard, last) = (true, Instant::now());
                        self.send(&sound).await?;
                    }
                    Event::Closed(_) if !heard => return Err(Ended::Refused("The recording server has no sound of this microphone.".into())),
                    event => other(event, &own).await?,
                },
                _ = tokio::time::sleep_until(last + pace.no_video) => return Err(if heard { Ended::Lost("The microphone stopped sending sound.".into()) } else { Ended::Refused("This microphone sends no sound.".into()) }),
                _ = tokio::time::sleep_until(own.due(pace.recheck).into()) => renew(&mut client, &mut own).await?,
            }
        }
    }

    /// Follows what the page plays. Every piece is asked for by its time (`goto`), the next one by
    /// the time the recording server names for it, a little ahead of what is heard.
    async fn recorded(self, mut playing: watch::Receiver<Playing>) -> Result<(), Ended> {
        let pace = self.hub.live.pace.clone();
        let (mut client, mut own) = self.connect(true).await?;
        // The time asked for next, the last packet sent, and not before when it is asked.
        let (mut at, mut last, mut not_before) = (0i64, i64::MIN, Instant::now());
        playing.mark_changed();
        loop {
            let now = *playing.borrow();
            let wake = now.map(|(time, since)| not_before.max(since + Duration::from_millis(at.saturating_sub(time).saturating_sub(AHEAD_MS).max(0) as u64)));
            tokio::select! {
                // First, so that nothing is asked for a time that no longer counts.
                biased;
                changed = playing.changed() => {
                    changed.map_err(|_| Ended::Closed)?;
                    if let Some((time, _)) = *playing.borrow_and_update() {
                        (at, last, not_before) = (time, time.saturating_sub(1000), Instant::now());
                    }
                }
                event = client.next() => other(event, &own).await?,
                _ = tokio::time::sleep_until(own.due(pace.recheck).into()) => renew(&mut client, &mut own).await?,
                _ = async { match wake { Some(wake) => tokio::time::sleep_until(wake).await, None => std::future::pending().await } } => {
                    let id = client.goto(at.max(0) as u64).await.map_err(Ended::Lost)?;
                    let answer = tokio::select! {
                        answer = client.group(id, pace.dial) => answer,
                        // Another time: the answer to this one is not waited for.
                        _ = playing.changed() => { playing.mark_changed(); continue }
                    };
                    let group = match answer {
                        Ok(Some(group)) => group,
                        Err(why) => return Err(Ended::Lost(why)),
                        // A recording server says nothing of a device without recordings: silence, looked at again.
                        Ok(None) => {
                            not_before = Instant::now() + pace.recheck;
                            continue;
                        }
                    };
                    for packet in &group.pictures {
                        let Event::Sound(sound) = packet else { continue };
                        let time = i64::try_from(sound.timestamp_ms).unwrap_or(i64::MAX);
                        if time > last {
                            last = time;
                            self.send(sound).await?;
                        }
                    }
                    match i64::try_from(group.next) {
                        Ok(next) if next > at => at = next,
                        _ => not_before = Instant::now() + EDGE,
                    }
                }
            }
        }
    }
}

// ---------- the socket

/// What the page says it plays: `Some(None)` when it stands, `None` for anything else it sent.
fn said(text: &str) -> Option<Option<i64>> {
    let message: Value = serde_json::from_str(text).ok()?;
    match message["type"].as_str()? {
        "stop" => Some(None),
        "play" => message["time"].as_i64().filter(|t| (0..=8_640_000_000_000_000).contains(t)).map(Some),
        _ => None,
    }
}

/// `camera` is whose sound it is, for the log and Activity; `allowed` is asked now and then while it is open.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(hub: Arc<Sounds>, who: String, token: UserToken, camera: String, microphone: String, recorded: bool, headers: &HeaderMap, secure: bool, allowed: Allowed, ws: WebSocketUpgrade) -> Response {
    if !crate::api::same_origin(headers, None, secure) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "This request did not come from the page of this service" }))).into_response();
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| crate::log::with(rid, serve(hub, socket, who, token, camera, microphone, recorded, allowed)))
}

#[allow(clippy::too_many_arguments)] // the same
async fn serve(hub: Arc<Sounds>, socket: WebSocket, who: String, token: UserToken, camera: String, microphone: String, recorded: bool, allowed: Allowed) {
    let (sink, mut source) = socket.split();
    let pace = hub.live.pace.clone();
    let mut page = Browser::new(sink, pace.send);
    let mut door = hub.sockets.enter();
    let word = |state: &str, text: &str| json!({ "type": "sound", "state": state, "text": text }).to_string();
    let Some(_seat) = hub.seat(&who) else {
        crate::warn!("sound socket refused: too many open {}", crate::log::kv("user", &who));
        page.say(word("refused", "You listen in too many tabs or windows at once. Switch the sound off in one of them.")).await;
        page.close(None, &mut source).await;
        return;
    };
    let began = Instant::now();
    crate::info!("sound socket open camera={camera} microphone={microphone} recorded={recorded} {}", crate::log::kv("user", &who));
    if live::note_watching(&hub.noted, &who, &format!("{camera} {recorded}"), std::time::Instant::now()) {
        let (hub, who, camera) = (hub.clone(), who.clone(), camera.clone());
        crate::log::spawn(async move {
            let name = hub.live.name(&camera).await;
            hub.live.store.audit(&who, if recorded { "Recorded sound opened" } else { "Live sound started" }, &name, true);
        });
    }

    let (playing, plays) = watch::channel::<Playing>(None);
    let (out, mut packets) = mpsc::channel::<Out>(32);
    let feeder = Feeder { hub: hub.clone(), token, microphone: microphone.clone(), out };
    let mut feeding: std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), Ended>> + Send>> = if recorded { Box::pin(feeder.recorded(plays)) } else { Box::pin(feeder.live()) };
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval_at(Instant::now() + pace.ping, pace.ping);
    let mut check = live::Recheck::new(allowed, pace.ping * 3);
    let mut reason = String::from("sending to the browser failed");
    let mut open = true;
    while open {
        tokio::select! {
            Some(packet) = packets.recv() => open = page.send(packet).await,
            ended = &mut feeding => {
                let (state, text) = match ended {
                    Ok(()) | Err(Ended::Closed) => break,
                    Err(Ended::Refused(text)) => ("refused", text),
                    Err(Ended::Lost(text)) => ("lost", text),
                };
                page.say(word(state, &text)).await;
                reason = text;
                break;
            }
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    if let Some(time) = said(text.as_str()) {
                        playing.send_replace(time.map(|time| (time, heard)));
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                    reason = "closed by the browser".into();
                    break;
                }
                Some(Ok(_)) => heard = Instant::now(),
            },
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
                break;
            }
        }
    }
    page.close((reason == live::STOPPING).then_some(live::GOING_AWAY), &mut source).await;
    crate::info!("sound socket closed camera={camera} recorded={recorded} {} s={} sent={} bytes={} {}", crate::log::kv("user", &who), began.elapsed().as_secs(), page.sent, page.bytes, crate::log::kv("reason", &reason));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{bench, own, CAMERA, MICROPHONE};
    use futures::SinkExt;

    fn packet(codec: u16, sub: u16, bits: u8, data: &'static [u8]) -> Sound {
        Sound { codec, sub, channels: 1, bits, rate: 8000, timestamp_ms: 0x1_0000_0002, data: Bytes::from_static(data) }
    }

    #[test]
    fn what_a_microphone_sends_is_made_into_samples_or_refused_by_name() {
        // The ends and the middle of both laws of G.711.
        assert_eq!([0x00, 0x80, 0x7F, 0xFF].map(mu_law), [-32124, 32124, 0, 0]);
        assert_eq!([0x2A, 0xAA, 0x55, 0xD5].map(a_law), [-32256, 32256, -8, 8]);
        let out = wire(&packet(3, 1, 16, &[0x80, 0xFF])).unwrap();
        assert_eq!(out[..], [&[1, 1, 0, 0, 0, 0, 0x1F, 0x40, 0, 0, 0, 1, 0, 0, 0, 2][..], &32124i16.to_le_bytes(), &[0, 0]].concat()[..]);
        assert_eq!(wire(&packet(1, 0, 8, &[0, 128])).unwrap()[16..], [&i16::MIN.to_le_bytes()[..], &[0, 0]].concat()[..]);
        assert_eq!(wire(&packet(1, 0, 16, &[1, 2])).unwrap()[16..], [1, 2]);
        assert_eq!(wire(&packet(0x11, 0, 16, &[0xFF, 0xF1])).unwrap()[..], [&[2, 1, 0, 0, 0, 0, 0x1F, 0x40, 0, 0, 0, 1, 0, 0, 0, 2][..], &[0xFF, 0xF1]].concat()[..]);
        assert!(wire(&packet(9, 1, 16, &[1])).unwrap_err().contains("G.726"));
        for (channels, rate) in [(0, 8000), (3, 8000), (1, 0), (1, u32::MAX)] {
            assert!(wire(&Sound { channels, rate, ..packet(1, 0, 16, &[1, 2]) }).is_err());
        }
    }

    #[test]
    fn what_the_page_says_is_read_and_anything_else_ignored() {
        assert_eq!(said("{\"type\":\"play\",\"time\":5}"), Some(Some(5)));
        assert_eq!(said("{\"type\":\"stop\"}"), Some(None));
        for other in ["", "{}", "{\"type\":\"play\"}", "{\"type\":\"play\",\"time\":-1}", "{\"type\":\"play\",\"time\":9e99}"] {
            assert_eq!(said(other), None, "{other}");
        }
    }

    type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    async fn browser(hub: Arc<Sounds>, recorded: bool) -> Socket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let token = own(&hub.live.recorders);
        let route = move |headers: HeaderMap, ws: WebSocketUpgrade| async move { upgrade(hub, "tester".into(), token, CAMERA.into(), MICROPHONE.into(), recorded, &headers, false, Arc::new(|| Box::pin(async { true })), ws) };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, axum::Router::new().route("/s", axum::routing::get(route))).await });
        let mut request = format!("ws://{at}/s").into_client_request().unwrap();
        request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }

    /// The time of the next packet, or the state a word says.
    async fn heard(ws: &mut Socket) -> Result<u64, String> {
        use tokio_tungstenite::tungstenite::Message;
        loop {
            match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("nothing came for 5 seconds").unwrap().unwrap() {
                Message::Binary(data) => return Ok(u64::from_be_bytes(data[8..16].try_into().unwrap())),
                Message::Text(text) => return Err(serde_json::from_str::<Value>(&text).unwrap()["state"].as_str().unwrap().to_string()),
                _ => {}
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn live_sound_comes_until_the_listener_leaves_and_a_fifth_is_refused() {
        let b = bench(crate::live::Limits::default()).await;
        let hub = Sounds::new(b.live.clone());
        let mut ws = browser(hub.clone(), false).await;
        let first = heard(&mut ws).await.unwrap();
        assert!(heard(&mut ws).await.unwrap() > first);
        assert!(b.fake.get(|s| s.connects[0].contains(MICROPHONE) && !s.connects[0].contains("privacymask")));
        let mut more = vec![];
        for _ in 0..3 {
            more.push(browser(hub.clone(), false).await);
            heard(more.last_mut().unwrap()).await.unwrap();
        }
        assert_eq!(heard(&mut browser(hub.clone(), false).await).await, Err("refused".into()));
        drop(more);
        ws.close(None).await.unwrap();
        b.fake.until("the connections of the microphone are closed", |s| s.playing == 0).await;
        let began = std::time::Instant::now();
        while !hub.open.lock().unwrap().is_empty() || b.store.audit_page("Live sound started", 0, 10).0.len() != 1 {
            assert!(began.elapsed() < Duration::from_secs(5));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(b.store.audit_page("Live sound started", 0, 10).0[0].detail, "Front door");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn recorded_sound_follows_the_clock_a_little_ahead_and_stops_with_it() {
        use tokio_tungstenite::tungstenite::Message;
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 60_000, 61_000]);
        let mut ws = browser(Sounds::new(b.live.clone()), true).await;
        ws.send(Message::Text("{\"type\":\"play\",\"time\":10500}".into())).await.unwrap();
        // The packet the time lies in, then what lies ahead; the one after the gap is not asked for yet.
        for time in [10_000, 11_000, 12_000] {
            assert_eq!(heard(&mut ws).await, Ok(time));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(b.fake.get(|s| s.asked.clone()), ["goto 10500", "goto 11000", "goto 12000"]);
        // A jump goes on from there at once; at the end it is looked again without sending anything twice.
        ws.send(Message::Text("{\"type\":\"play\",\"time\":60000}".into())).await.unwrap();
        assert_eq!((heard(&mut ws).await, heard(&mut ws).await), (Ok(60_000), Ok(61_000)));
        ws.send(Message::Text("{\"type\":\"stop\"}".into())).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(1300), heard(&mut ws)).await.is_err(), "nothing while the clock stands");
    }

    #[tokio::test]
    async fn the_recordings_of_a_microphone_are_the_marks_of_its_camera_and_a_camera_without_one_has_none() {
        let b = bench(crate::live::Limits::default()).await;
        let sounds = Sounds::new(b.live.clone());
        let ms = b.live.conn.need().unwrap();
        let t0 = 1_766_000_000_000u64;
        b.fake.set(|s| s.recorded = vec![t0 + 500, t0 + 2500]);
        let token: UserToken = own(&b.live.recorders);
        let line = |camera: &'static str| sounds.line(&ms, "ann", camera, &token, (t0 as i64, 1000, 4));
        assert_eq!(line(CAMERA).await.as_deref(), Some("1010"));
        assert_eq!(line(crate::live::tests::FAR_CAMERA).await, None);
    }
}
