//! Object search (AGENTS.md 4.5.5, decisions log): the recorded key frames of one camera over a period, sent to the page,
//! whose worker looks at each picture with a model. Nothing is looked at here: the service only reads and hands on.
//!
//! A recording server answers `goto` and `next` with a whole group of pictures, so everything recorded in the period is
//! read and the first picture of each group is sent; with `every` 2 the group after a picture that was sent is jumped
//! over with `goto` and never read. Where nothing was recorded (the marks of the timeline, lapse.rs)
//! nothing is asked. The pictures are fetched with the user's own recorder token; the privacy mask is told before the
//! first of them, as for recordings played back (archive.rs, privacy.rs).
//!
//! To the page, text: `{"type":"session","state":"ok"}` (or `"reason"`, `"limit"`, `"denied"` with a sentence, and
//! nothing more), `config` and `mask` as the Archive's socket sends them for cell 0, `{"type":"progress","at":ms}` after
//! each recorded stretch, and last `{"type":"end","why":"done"|"stopped"|"limit"|"ended"|"error","text":…}`. Binary:
//! a key frame with the 16-byte header of `archive::wire`.
//! From the page: `{"taken":n}`, the pictures it has finished with since the start (at most `WINDOW` go out beyond
//! that), and `{"stop":true}`. A browser takes every message into memory, so only this says that the model lags.
//! `WINDOW` is wide because the page's decoder holds several pictures and its model takes several in one run.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::future::BoxFuture;
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::{timeout, Instant};

use crate::archive::{wire, Collector, Shot, LOCKED};
use crate::imageserver::{self, Client, Picture};
use crate::live::{self, Allowed, Browser, Config, Feed, Live, Out, Stored};
use crate::privacy::{self, Mask};
use crate::ptz::UserToken;
use crate::recorders::OwnToken;

/// Connections that run at once: of one user, and of everyone. Apart from the Archive's sessions. The page reads one
/// search over two connections, as one gives fewer pictures than its model takes (objects-worker.js).
const PER_USER: usize = 4;
const AT_ONCE: usize = 16;
/// Pictures sent and not yet said to be taken: more than the page's decoder holds back and one run of its model takes
/// (objects-worker.js), or each would wait for the other.
const WINDOW: u64 = 32;
/// A connection that breaks without getting further is opened again this often.
const TRIES: usize = 3;

/// The retry of a read of a recording server, here and in the export (export.rs): a connection that broke is opened
/// again after half a second, until `TRIES` breaks came without getting further.
#[derive(Default)]
pub(crate) struct Tries(usize);

impl Tries {
    /// Waits and answers true when it is to be tried once more. `further`: it got further since the break before.
    pub(crate) async fn again(&mut self, further: bool) -> bool {
        self.0 = if further { 0 } else { self.0 + 1 };
        if self.0 >= TRIES {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        true
    }
}

const NO_LONGER: &str = "The search has ended: you are signed out, or Milestone no longer allows you to play these recordings.";
const TOO_LONG: &str = "The search has run for four hours and was stopped. Search a shorter time.";
const NOT_TAKEN: &str = "The search has ended: the page did not take the pictures.";
const STOPPED_SERVICE: &str = "The service is stopping.";
const NOT_PLAYABLE: &str = "The video of this camera cannot be searched: a browser cannot play it.";

/// How long things wait. One place, so the tests can hurry.
#[derive(Debug, Clone)]
pub struct Pace {
    /// The page may say nothing for this long while pictures wait for it.
    pub stall: Duration,
    /// A search ends after this.
    pub within: Duration,
    /// A recording server may say nothing for this long while it answers.
    pub answer: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { stall: Duration::from_secs(30), within: Duration::from_secs(4 * 3600), answer: Duration::from_secs(20) }
    }
}

/// The searches that run, and what they need to reach a recording server.
pub struct ObjectSearches {
    live: Arc<Live>,
    pace: Pace,
    running: Mutex<HashMap<u64, String>>,
    number: AtomicU64,
    sockets: live::Sockets,
}

/// One running search. Dropping it frees its place.
struct Seat {
    hub: Arc<ObjectSearches>,
    id: u64,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.hub.running().remove(&self.id);
    }
}

/// Why a search is not begun: the state of the `session` word and its sentence, and whether Activity has it.
pub struct Refused {
    pub state: &'static str,
    pub text: String,
    pub noted: bool,
}

/// Writes the one Activity entry: without a sentence the search began, with one it was refused.
pub type Note = Box<dyn FnOnce(Option<String>) + Send>;

/// What a route knows of a search.
pub struct Asked {
    pub who: String,
    pub token: UserToken,
    pub camera: String,
    pub from: i64,
    pub to: i64,
    /// 1: every key frame of a recorded stretch is sent; 2: every second one, the first of them included.
    pub every: u8,
}

impl ObjectSearches {
    pub fn new(live: Arc<Live>) -> Arc<ObjectSearches> {
        ObjectSearches::with(live, Pace::default())
    }

    pub(crate) fn with(live: Arc<Live>, pace: Pace) -> Arc<ObjectSearches> {
        Arc::new(ObjectSearches { live, pace, running: Mutex::new(HashMap::new()), number: AtomicU64::new(0), sockets: live::Sockets::default() })
    }

    fn running(&self) -> MutexGuard<'_, HashMap<u64, String>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seat(self: &Arc<Self>, who: &str) -> Result<Seat, String> {
        let mut running = self.running();
        if running.values().filter(|user| user.eq_ignore_ascii_case(who)).count() >= PER_USER {
            return Err("Your object searches already run as many parts as you may have at once, in this or another tab. Stop one to start this one.".into());
        }
        if running.len() >= AT_ONCE {
            return Err(format!("{AT_ONCE} parts of object searches are running, which is the most at once. Try again when one of them has ended."));
        }
        let id = self.number.fetch_add(1, Ordering::Relaxed);
        running.insert(id, who.to_string());
        Ok(Seat { hub: self.clone(), id })
    }

    /// For the stop of the service: every search ends with its line in the log, within `limit`.
    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("object search", limit, None).await
    }
}

/// `allowed` is asked now and then while it runs; `refused` is why there is nothing to do but say so.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(hub: Arc<ObjectSearches>, asked: Asked, refused: Option<Refused>, note: Note, headers: &HeaderMap, secure: bool, allowed: Allowed, ws: WebSocketUpgrade) -> Response {
    if !crate::api::same_origin(headers, None, secure) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "This request did not come from the page of this service" }))).into_response();
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| crate::log::with(rid, serve(hub, socket, asked, refused, note, allowed)))
}

fn session(state: &str, text: &str) -> String {
    json!({ "type": "session", "state": state, "text": text }).to_string()
}

fn end(why: &str, text: &str) -> String {
    json!({ "type": "end", "why": why, "text": text }).to_string()
}

async fn serve(hub: Arc<ObjectSearches>, socket: WebSocket, asked: Asked, refused: Option<Refused>, note: Note, allowed: Allowed) {
    let (sink, mut source) = socket.split();
    let mut page = Browser::new(sink, hub.live.pace.send);
    let mut door = hub.sockets.enter();
    let who = asked.who.clone();
    let seat = match refused {
        Some(refused) => Err(refused),
        None => hub.seat(&who).map_err(|text| Refused { state: "limit", text, noted: true }),
    };
    let seat = match seat {
        Ok(seat) => seat,
        Err(refused) => {
            crate::warn!("object search refused camera={} {} {}", asked.camera, crate::log::kv("user", &who), crate::log::kv("said", &refused.text));
            if refused.noted {
                note(Some(refused.text.clone()));
            }
            page.say(session(refused.state, &refused.text)).await;
            page.close(None, &mut source).await;
            return;
        }
    };
    note(None);
    let began = Instant::now();
    crate::info!("object search begins camera={} from={} to={} {}", asked.camera, asked.from, asked.to, crate::log::kv("user", &who));
    let (out, mut words) = mpsc::channel::<Out>(4);
    let camera = asked.camera.clone();
    let mut reading: BoxFuture<'static, ()> = Box::pin(Reading::new(hub.clone(), asked, out).run());
    let ping_every = hub.live.pace.ping;
    let mut ping = tokio::time::interval_at(Instant::now() + ping_every, ping_every);
    let mut check = live::Recheck::new(allowed, ping_every * 3);
    let (mut heard, mut waiting) = (Instant::now(), Instant::now());
    let (mut sent, mut taken) = (0u64, 0u64);
    let mut reason = String::from("sending to the browser failed");
    let mut open = page.say(json!({ "type": "session", "state": "ok" }).to_string()).await;
    let mut running = true;
    // The word the page is owed when the search does not end by its own.
    let mut last: Option<(&str, &str)> = None;
    while open {
        tokio::select! {
            out = words.recv(), if sent - taken < WINDOW => match out {
                Some(out) => {
                    if matches!(out, Out::Binary(_)) {
                        if sent == taken {
                            waiting = Instant::now();
                        }
                        sent += 1;
                    }
                    open = page.send(out).await;
                }
                // The reader has said its last word and it was taken.
                None => {
                    reason = "done".into();
                    break;
                }
            },
            () = &mut reading, if running => {
                running = false;
                reading = Box::pin(std::future::pending());
            }
            message = source.next() => match message {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                    reason = "closed by the browser".into();
                    break;
                }
                Some(Ok(message)) => {
                    heard = Instant::now();
                    let Message::Text(text) = message else { continue };
                    let Ok(word) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                    if word["stop"] == true {
                        last = Some(("stopped", ""));
                        reason = "stopped by the user".into();
                        break;
                    }
                    if let Some(n) = word["taken"].as_u64() {
                        taken = taken.max(n.min(sent));
                        waiting = heard;
                    }
                }
            },
            _ = tokio::time::sleep_until(waiting + hub.pace.stall), if sent > taken => {
                last = Some(("error", NOT_TAKEN));
                reason = "the page did not take the pictures".into();
                break;
            }
            _ = tokio::time::sleep_until(began + hub.pace.within) => {
                last = Some(("limit", TOO_LONG));
                reason = "ran too long".into();
                break;
            }
            _ = ping.tick() => {
                if heard.elapsed() > ping_every * 3 {
                    reason = "the browser no longer answers".into();
                    break;
                }
                check.begin();
                open = page.ping().await;
            }
            still = check.answer() => if !still {
                last = Some(("ended", NO_LONGER));
                reason = "signed out or no longer allowed".into();
                break;
            },
            _ = door.stopping() => {
                last = Some(("error", STOPPED_SERVICE));
                reason = live::STOPPING.into();
                break;
            }
        }
    }
    // Its connection is closed and its place free before the browser is waited for.
    drop(reading);
    drop(seat);
    if let Some((why, text)) = last {
        page.say(end(why, text)).await;
    }
    page.close((reason == live::STOPPING).then_some(live::GOING_AWAY), &mut source).await;
    crate::info!("object search ended camera={camera} {} ms={} pictures={sent} bytes={} {}", crate::log::kv("user", &who), began.elapsed().as_millis(), page.bytes, crate::log::kv("reason", &reason));
    drop(door);
}

// ---------- reading

enum Halt {
    /// The page is gone.
    Closed,
    /// No use to go on.
    Said(String),
    /// The connection broke: tried again.
    Broke(String),
}

struct Reading {
    hub: Arc<ObjectSearches>,
    asked: Asked,
    out: mpsc::Sender<Out>,
    feed: Feed,
    generation: u32,
    /// The newest decoder set-up and the one the page was told.
    config: Option<Arc<Config>>,
    told: u32,
    /// The privacy mask told to the page: nothing before the first.
    mask: Option<Option<Mask>>,
    header_seen: Option<privacy::Read>,
    /// The time of the last picture sent or left out: none comes twice.
    last: Option<i64>,
}

impl Reading {
    fn new(hub: Arc<ObjectSearches>, asked: Asked, out: mpsc::Sender<Out>) -> Reading {
        Reading { hub, asked, out, feed: Feed::default(), generation: 0, config: None, told: 0, mask: None, header_seen: None, last: None }
    }

    async fn run(mut self) {
        let word = match self.read().await {
            Ok(()) => end("done", ""),
            Err(Halt::Closed) => return,
            Err(Halt::Said(text) | Halt::Broke(text)) => {
                crate::warn!("object search stopped camera={} {}", self.asked.camera, crate::log::kv("said", &text));
                end("error", &text)
            }
        };
        let _ = self.out.send(Out::Text(word)).await;
    }

    async fn text(&self, text: String) -> Result<(), Halt> {
        self.out.send(Out::Text(text)).await.map_err(|_| Halt::Closed)
    }

    /// Everything recorded from `from` to `to`, stretch by stretch.
    async fn read(&mut self) -> Result<(), Halt> {
        let (from, to) = (self.asked.from, self.asked.to);
        let live = self.hub.live.clone();
        let timelines = crate::lapse::read(&live, &self.asked.token, vec![self.asked.camera.clone()], from, to).await.pop().unwrap_or_else(|| Ok(vec![])).map_err(Halt::Said)?;
        let stretches: Vec<(i64, i64)> = crate::lapse::segments(&timelines).into_iter().filter(|(begin, end)| *end > from && *begin <= to).collect();
        let (mut next, mut tries) = (0, Tries::default());
        while next < stretches.len() {
            let before = self.last;
            match self.connection(&stretches, &mut next).await {
                // One that got further may go on as often as it takes.
                Err(Halt::Broke(why)) => {
                    if !tries.again(self.last > before).await {
                        return Err(Halt::Broke(why));
                    }
                }
                other => other?,
            }
        }
        Ok(())
    }

    /// One connection to the recording server, for the stretches from `next` on.
    async fn connection(&mut self, stretches: &[(i64, i64)], next: &mut usize) -> Result<(), Halt> {
        let live = self.hub.live.clone();
        let camera = self.asked.camera.clone();
        let mut stored = live.stored(&camera).await;
        let r = live.place(&camera).await.map_err(|(_, text)| Halt::Said(text))?.recorder;
        let mut own = OwnToken::get(&self.asked.token).await.map_err(Halt::Said)?;
        let (addresses, _) = live.recorders.addresses(&r).await.map_err(Halt::Said)?;
        let io = imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await.map_err(|e| {
            live.forget(&camera);
            Halt::Broke(crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why))
        })?;
        let mut client = Client::playback(io, &camera, Picture::Raw);
        match timeout(live.pace.dial, client.connect(&own.token)).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(reason))) => {
                if live::token_trouble(&reason) {
                    own.refused().await;
                }
                return Err(Halt::Said(format!("{} refused the camera: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.'))));
            }
            Ok(Err(_)) => return Err(Halt::Said("The recording server has no recordings of this camera to show: the camera is disabled, or it closed the connection.".into())),
            Err(_) => return Err(Halt::Broke(format!("{} did not answer the request for recordings.", r.name))),
        }
        let (from, to) = (self.asked.from, self.asked.to);
        while let Some(&(begin, stretch_end)) = stretches.get(*next) {
            let mut request = client.goto(u64::try_from(begin.max(from).max(self.last.map_or(0, |t| t.saturating_add(1)))).unwrap_or(0)).await.map_err(Halt::Broke)?;
            let mut at_group: Option<u64> = None;
            // For `every` 2: the shortest distance of two groups seen, which is how far a jump goes, and the group the
            // last jump left out. A jump that lands in that group (it is longer than the others, or the last of the
            // stretch) does not send it.
            let (mut step, mut left_out) = (u64::MAX, None);
            loop {
                if Instant::now().into_std() >= own.due(live.pace.recheck) {
                    if let Some(fresh) = own.renewed().await {
                        client.update_token(&fresh).await.map_err(Halt::Broke)?;
                    }
                }
                let answer = client.group(request, self.hub.pace.answer).await.map_err(Halt::Broke)?.ok_or_else(|| Halt::Broke(imageserver::SILENT.into()))?;
                // The same group again, or one before: the recordings end here.
                if at_group.is_some_and(|b| answer.current <= b) {
                    break;
                }
                at_group = Some(answer.current);
                let current = i64::try_from(answer.current).unwrap_or(i64::MAX);
                if current > to {
                    break;
                }
                if answer.locked && current >= from {
                    return Err(Halt::Said(LOCKED.into()));
                }
                let follows = answer.next > answer.current;
                if !answer.locked {
                    // The mask before the picture, as for recordings played back (archive.rs).
                    let header = answer.mask.as_deref().map(privacy::from_header);
                    if header.is_some() {
                        self.header_seen.clone_from(&header);
                    }
                    let anew = live.stale(&stored) && live.reread(&camera, &mut stored).await;
                    self.tell_mask(&header, &stored, anew).await?;
                    if left_out != Some(answer.current) {
                        self.key_frame(answer.pictures).await?;
                    }
                }
                if !follows || current >= stretch_end {
                    break;
                }
                // [M] 2026 R2: `goto` answers as fast as `next` (2 to 6 ms), with the group that holds the time, so the
                // group after a picture that went out, now or before the connection broke, is not read. The first of the
                // next stretch is never the one left out.
                let sent = self.last.is_some_and(|last| last >= current);
                request = if self.asked.every == 2 && sent && left_out != Some(answer.current) && i64::try_from(answer.next).unwrap_or(i64::MAX) <= stretch_end {
                    step = step.min(answer.next - answer.current);
                    left_out = Some(answer.next);
                    client.goto(answer.next.saturating_add(step)).await
                } else {
                    left_out = None;
                    client.following().await
                }
                .map_err(Halt::Broke)?;
            }
            *next += 1;
            self.text(json!({ "type": "progress", "at": stretch_end.min(to) }).to_string()).await?;
        }
        Ok(())
    }

    async fn tell_mask(&mut self, header: &Option<privacy::Read>, stored: &Stored, anew: bool) -> Result<(), Halt> {
        let settled = match (header, &self.mask) {
            (None, Some(told)) if !anew => Ok(told.clone()),
            _ => privacy::settle(self.header_seen.as_ref(), &stored.read),
        };
        let mask = settled.map_err(Halt::Said)?;
        if self.mask.as_ref() != Some(&mask) {
            // Who may lift a mask is not asked: in a search it stays painted.
            let word = privacy::word(mask.as_ref(), false, Some(0));
            self.mask = Some(mask);
            self.text(word).await?;
        }
        Ok(())
    }

    /// Sends the first picture of a group and nothing else, when it lies in the period and was not sent before.
    async fn key_frame(&mut self, pictures: Vec<imageserver::Event>) -> Result<(), Halt> {
        self.feed.reset();
        let (mut shots, mut configs): (Vec<Shot>, Vec<Arc<Config>>) = (vec![], vec![]);
        for picture in pictures {
            let mut collector = Collector { pictures_only: false, generation: &mut self.generation, configs: &mut configs, out: &mut shots };
            if self.feed.take(&mut collector, picture).is_some() {
                return Err(Halt::Said(NOT_PLAYABLE.into()));
            }
            if !shots.is_empty() {
                break;
            }
        }
        if let Some(config) = configs.pop() {
            self.config = Some(config);
        }
        let Some(shot) = shots.into_iter().next() else { return Ok(()) };
        if shot.time < self.asked.from || shot.time > self.asked.to || self.last.is_some_and(|last| shot.time <= last) {
            return Ok(());
        }
        let Some(config) = self.config.clone().filter(|c| c.generation == shot.generation) else { return Ok(()) };
        if self.told != config.generation {
            self.told = config.generation;
            let mut text: Value = serde_json::from_str(&config.json()).unwrap_or_default();
            text["cell"] = json!(0);
            self.text(text.to_string()).await?;
        }
        self.out.send(Out::Binary(wire(&shot, false, 0))).await.map_err(|_| Halt::Closed)?;
        self.last = Some(shot.time);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use futures::SinkExt;

    use super::*;
    use crate::live::tests::{bench, own, CAMERA};

    type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    /// Recordings from 10 s to 13 s (a group every second), nothing until 60 s, then two more groups.
    const RECORDED: [u64; 6] = [10_000, 11_000, 12_000, 13_000, 60_000, 61_000];

    async fn served(hub: Arc<ObjectSearches>) -> std::net::SocketAddr {
        use axum::extract::{Query, State};
        let route = move |State(hub): State<Arc<ObjectSearches>>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade| async move {
            let every = q.get("every").and_then(|v| v.parse().ok()).unwrap_or(1);
            let asked = Asked { who: q.get("who").cloned().unwrap_or("tester".into()), token: own(&hub.live.recorders), camera: CAMERA.into(), from: 0, to: 100_000, every };
            upgrade(hub, asked, None, Box::new(|_| {}), &headers, false, Arc::new(|| Box::pin(async { true })), ws)
        };
        let app = axum::Router::new().route("/api/archive/objects", axum::routing::get(route)).with_state(hub);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        at
    }

    async fn browser(at: std::net::SocketAddr, who: &str) -> Socket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut request = format!("ws://{at}/api/archive/objects?who={who}").into_client_request().unwrap();
        request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }

    async fn say(ws: &mut Socket, word: Value) {
        ws.send(tokio_tungstenite::tungstenite::Message::Text(word.to_string().into())).await.unwrap();
    }

    /// The next message: a word, or a picture as { "picture": time, "key" }; None when nothing comes within `time`.
    async fn next(ws: &mut Socket, time: Duration) -> Option<Value> {
        use tokio_tungstenite::tungstenite::Message as Sent;
        loop {
            match timeout(time, ws.next()).await.ok()?? {
                Ok(Sent::Text(text)) => return serde_json::from_str(text.as_str()).ok(),
                Ok(Sent::Binary(bytes)) => return Some(json!({ "picture": u64::from_be_bytes(bytes[8..16].try_into().unwrap()), "key": bytes[1] & 1 == 1 })),
                Ok(Sent::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    /// Everything up to the end word, saying that every picture was taken.
    async fn all(ws: &mut Socket) -> Vec<Value> {
        let (mut seen, mut taken) = (vec![], 0);
        while let Some(word) = next(ws, Duration::from_secs(8)).await {
            if word["picture"].is_u64() {
                taken += 1;
                say(ws, json!({ "taken": taken })).await;
            }
            let over = word["type"] == "end";
            seen.push(word);
            if over {
                break;
            }
        }
        seen
    }

    fn pictures(seen: &[Value]) -> Vec<u64> {
        seen.iter().filter_map(|w| w["picture"].as_u64()).collect()
    }

    async fn hub(recorded: &[u64], mask: bool, pace: Pace) -> (crate::live::tests::Bench, std::net::SocketAddr) {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| (s.recorded, s.mask) = (recorded.to_vec(), mask));
        let at = served(ObjectSearches::with(b.live.clone(), pace)).await;
        (b, at)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_the_key_frame_of_each_group_goes_out_and_nothing_is_asked_where_nothing_was_recorded() {
        let (b, at) = hub(&RECORDED, false, Pace::default()).await;
        let mut ws = browser(at, "tester").await;
        let seen = all(&mut ws).await;
        assert_eq!(pictures(&seen), RECORDED, "{seen:?}");
        assert!(seen.iter().filter(|w| w["picture"].is_u64()).all(|w| w["key"] == true));
        assert_eq!(seen.first().unwrap(), &json!({ "type": "session", "state": "ok" }));
        assert_eq!(seen.last().unwrap(), &json!({ "type": "end", "why": "done", "text": "" }));
        let place = |kind: &str| seen.iter().position(|w| w["type"] == kind);
        let first = seen.iter().position(|w| w["picture"].is_u64());
        assert!(place("mask") < first && place("config") < first && place("mask").is_some() && place("config").is_some(), "{seen:?}");
        assert_eq!(seen.iter().filter(|w| w["type"] == "progress").count(), 2);
        // The second stretch is gone to, not read to: one `goto` for each, none in the gap.
        let gotos: Vec<String> = b.fake.get(|s| s.asked.clone()).into_iter().filter(|a| a.starts_with("goto")).collect();
        assert_eq!(gotos, ["goto 10000", "goto 60001"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn every_second_key_frame_of_each_stretch_goes_out_beginning_with_its_first() {
        // Five groups, then two: the second stretch begins with its first, though an odd number came before it.
        let recorded = [10_000, 11_000, 12_000, 13_000, 14_000, 60_000, 61_000];
        let (_b, at) = hub(&recorded, false, Pace::default()).await;
        // As `who` is the end of the address, `every` goes with it.
        let mut ws = browser(at, "tester&every=2").await;
        let seen = all(&mut ws).await;
        assert_eq!(pictures(&seen), [10_000, 12_000, 14_000, 60_000], "{seen:?}");
        // What is left out is not read: each picture is gone to, and no group is asked with `next`.
        assert_eq!(_b.fake.get(|s| s.asked.clone()), ["goto 10000", "goto 12000", "goto 14000", "next", "goto 60001", "goto 62000"]);
        // The search says it got to the end of each stretch, and ends as any.
        let reached: Vec<u64> = seen.iter().filter(|w| w["type"] == "progress").filter_map(|w| w["at"].as_u64()).collect();
        assert_eq!(reached.len(), 2, "{seen:?}");
        assert!(reached[0] >= 14_000 && reached[1] >= 61_000, "{reached:?}");
        assert_eq!(seen.last().unwrap(), &json!({ "type": "end", "why": "done", "text": "" }));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nothing_goes_out_past_thirty_two_pictures_the_page_has_not_taken() {
        let recorded: Vec<u64> = (10..46).map(|s| s * 1000).collect();
        let (_b, at) = hub(&recorded, false, Pace::default()).await;
        let mut ws = browser(at, "tester").await;
        let mut seen = vec![];
        while let Some(word) = next(&mut ws, Duration::from_millis(700)).await {
            seen.push(word);
        }
        assert_eq!(pictures(&seen), recorded[..32], "{seen:?}");
        say(&mut ws, json!({ "taken": 2 })).await;
        let mut more = vec![];
        while let Some(word) = next(&mut ws, Duration::from_millis(700)).await {
            more.push(word);
        }
        assert_eq!(pictures(&more), recorded[32..34], "{more:?}");
        say(&mut ws, json!({ "taken": 34 })).await;
        // The last two are within the window: the search ends without another word, and may have closed before one came.
        assert_eq!(pictures(&all_without_taking(&mut ws).await), recorded[34..]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_mask_is_told_before_the_first_picture_of_a_masked_camera() {
        let (_b, at) = hub(&RECORDED, true, Pace::default()).await;
        let mut ws = browser(at, "tester").await;
        let seen = all(&mut ws).await;
        let mask = seen.iter().position(|w| w["type"] == "mask").expect("a mask");
        assert!(mask < seen.iter().position(|w| w["picture"].is_u64()).expect("a picture"), "{seen:?}");
        assert_eq!((seen[mask]["cell"].as_u64(), seen[mask]["mask"]["size"].as_u64(), seen[mask]["may"].as_bool()), (Some(0), Some(8), Some(false)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn four_connections_a_user_which_stop_ends_and_a_page_that_takes_nothing_loses() {
        let recorded: Vec<u64> = (10..60).map(|s| s * 1000).collect();
        let (_b, at) = hub(&recorded, false, Pace { stall: Duration::from_millis(1500), ..Pace::default() }).await;
        let mut first = browser(at, "ann").await;
        assert_eq!(next(&mut first, Duration::from_secs(5)).await.unwrap()["state"], "ok");
        // A user's searches run beside each other; their fifth connection is one too many.
        let mut others = vec![];
        for who in ["ANN", "ann", "Ann"] {
            let mut other = browser(at, who).await;
            assert_eq!(next(&mut other, Duration::from_secs(5)).await.unwrap()["state"], "ok");
            others.push(other);
        }
        let mut fifth = browser(at, "ANN").await;
        assert_eq!(next(&mut fifth, Duration::from_secs(5)).await.unwrap()["state"], "limit");
        say(&mut first, json!({ "stop": true })).await;
        let seen = all_without_taking(&mut first).await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "end", "why": "stopped", "text": "" }));
        // Its place is free again; a page that says nothing of what it took loses its search.
        let mut third = browser(at, "ann").await;
        let seen = all_without_taking(&mut third).await;
        assert_eq!((pictures(&seen).len(), &seen.last().unwrap()["why"], &seen.last().unwrap()["text"]), (32, &json!("error"), &json!(NOT_TAKEN)));
    }

    async fn all_without_taking(ws: &mut Socket) -> Vec<Value> {
        let mut seen = vec![];
        while let Some(word) = next(ws, Duration::from_secs(8)).await {
            let over = word["type"] == "end";
            seen.push(word);
            if over {
                break;
            }
        }
        seen
    }
}
