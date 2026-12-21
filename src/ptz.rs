//! Moving a PTZ camera from the page.
//!
//! One WebSocket per camera a user steers. What it asks for goes to the command service of the
//! camera's recording server (command.rs) with the USER's own token, so that Milestone decides by
//! that user's PTZ priority and names the person in its own log.
//!
//! A camera that was told to move goes on until it is told to stop. So that it cannot run away:
//! the page says "still moving" several times a second, and when nothing came for two seconds,
//! or the socket closes, the stop is sent from here. All calls of a socket go out one after
//! the other, so a stop always arrives after its move. A user gets at most five calls a second
//! through; moves that come faster replace each other, a stop is never left out.
//!
//! A move the recording server refuses (someone with a higher PTZ priority has the camera) is
//! not tried again by the "still moving" that follow it: nothing more goes out until the page
//! says stop, which is the end of the gesture. The next gesture is a new try.
//!
//! A camera counts as moving until a stop got through to it (or the recording server refused
//! the stop: then nothing of ours moves it). A stop that got no answer is tried again, with
//! waits that double, for as long as the socket lives and a few times after it. A start that got
//! no answer may have started the camera: it is followed by a stop. Whether the user still may
//! is asked beside the socket (`live::Recheck`), so that a slow Milestone never holds up a stop.
//! When the service stops, every socket ends the same way, stop included (`Ptz::close_all`).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::command::{Failed, Move};
use crate::live::{Browser, Live, Recheck, Sockets, GOING_AWAY, STOPPING};
use crate::recorders::Recorder;

/// How long things wait, and how much gets through. One place, so the tests can hurry.
#[derive(Debug, Clone)]
pub struct Pace {
    /// A move that was not confirmed for this long is stopped.
    pub deadman: Duration,
    /// Moves that follow each other within this are one entry in Activity.
    pub burst: Duration,
    /// Calls to recording servers per user in `window`.
    pub calls: usize,
    pub window: Duration,
    /// A refusal is written to Activity at most once in this per user and camera.
    pub refusal: Duration,
    /// Whether the user is still allowed is asked this often.
    pub recheck: Duration,
    /// A call to a recording server, and the token for it, get this long. After it the outcome
    /// of the call is not known.
    pub answer: Duration,
    /// The wait before a stop that failed is tried again; it doubles up to eight times this.
    pub retry: Duration,
    /// How often a stop is tried after the socket has closed.
    pub last_stops: u32,
    /// And for how long at most, all tries together: less than the stop of the service waits
    /// for the sockets (`SOCKETS_WAIT`, main.rs), so that the last try is not cut off unsaid.
    pub last_within: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { deadman: Duration::from_secs(2), burst: Duration::from_secs(5), calls: 5, window: Duration::from_secs(1), refusal: Duration::from_secs(60), recheck: Duration::from_secs(15), answer: Duration::from_secs(4), retry: Duration::from_millis(500), last_stops: 5, last_within: Duration::from_secs(8) }
    }
}

pub const NO_PTZ: &str = "Milestone does not allow you to move this camera";
const TOO_FAST: &str = "That was too fast. Try again in a moment.";
const NO_POSITION: &str = "This camera does not say where it stands, so its position cannot be saved.";
pub const NO_PRESET: &str = "Milestone does not allow you to send this camera to a preset";
const NO_LONGER: &str = "You are signed out, or Milestone no longer allows you to move this camera.";

/// The calls of one user in the last window.
#[derive(Debug, Default)]
pub struct Rate {
    sent: VecDeque<Instant>,
}

impl Rate {
    /// Takes a place for a call now, or says when there is one.
    pub fn take(&mut self, now: Instant, calls: usize, window: Duration) -> Result<(), Instant> {
        while self.sent.front().is_some_and(|at| now.saturating_duration_since(*at) >= window) {
            self.sent.pop_front();
        }
        if self.sent.len() >= calls {
            return Err(self.sent[self.sent.len() - calls] + window);
        }
        self.sent.push_back(now);
        Ok(())
    }

    /// A stop goes out whatever was sent before; it still counts for what follows.
    pub fn force(&mut self, now: Instant) {
        self.sent.push_back(now);
    }
}

/// What the page asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Start moving like this, or: still moving like this.
    Move(Move),
    Stop,
    /// Make this point of the picture its middle.
    Center { width: f64, height: f64, x: f64, y: f64 },
    Home,
    Preset(String),
    Position,
}

pub fn ask(text: &str) -> Option<Ask> {
    let m: Value = serde_json::from_str(text).ok()?;
    let n = |key: &str| m[key].as_f64().filter(|v| v.is_finite());
    match m["type"].as_str()? {
        "move" => Some(Ask::Move(Move { pan: n("pan").unwrap_or(0.0), tilt: n("tilt").unwrap_or(0.0), zoom: n("zoom").unwrap_or(0.0) }.clamped())),
        "stop" => Some(Ask::Stop),
        "center" => Some(Ask::Center { width: n("width").filter(|w| *w >= 1.0)?, height: n("height").filter(|h| *h >= 1.0)?, x: n("x")?, y: n("y")? }),
        "home" => Some(Ask::Home),
        "preset" => m["name"].as_str().filter(|name| !name.is_empty() && name.chars().count() <= crate::api::NAME_AT_MOST).map(|name| Ask::Preset(name.to_string())),
        "position" => Some(Ask::Position),
        _ => None,
    }
}

/// What one socket has going. Kept apart from the socket so that the rules can be tested alone.
#[derive(Debug, Default)]
pub struct Steering {
    /// What the camera was last told to do, while it moves.
    pub moving: Option<Move>,
    /// What it is to be told next: a move that waits for its turn.
    pub wanted: Option<Move>,
    /// When the page last said that it still wants the move.
    pub confirmed: Option<Instant>,
    /// The recording server refused the move: nothing is asked of it until the page said stop.
    pub refused: bool,
    /// A stop did not get through: not before this is it tried again.
    pub retry: Option<Instant>,
    /// How many stops in a row did not get through.
    pub stops_failed: u32,
    /// The camera is owed a stop before anything else: the page let go while it moved, a stop
    /// did not get through, or a start got no answer. A move that is asked for meanwhile, the
    /// same one too, waits behind that stop: it is a new gesture, not the old one going on.
    pub owed: bool,
    /// A start got no answer (it may still arrive, after the stop that followed it): one more
    /// stop goes out at this time, and until then the camera counts as moving.
    pub again: Option<Instant>,
}

/// What is to go out next.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Start(Move),
    Stop,
}

impl Steering {
    /// The page asks for a move (or says it still moves): only a different one is sent on.
    pub fn ask(&mut self, m: Move, now: Instant) {
        if m.is_still() {
            return self.release();
        }
        if self.refused {
            return;
        }
        self.confirmed = Some(now);
        self.wanted = (self.owed || self.moving != Some(m)).then_some(m);
    }

    pub fn stop(&mut self) {
        (self.wanted, self.confirmed) = (None, None);
        self.owed |= self.moving.is_some();
    }

    /// A start got no answer: the camera may be moving like this, now or in a moment. It is
    /// owed a stop at once and one more at `again`, should the start arrive after the first.
    pub fn unknown(&mut self, m: Move, again: Instant) {
        (self.moving, self.owed, self.again) = (Some(m), true, Some(again));
    }

    /// The page says stop: the gesture is over, and with it what a refusal held back.
    pub fn release(&mut self) {
        self.stop();
        self.refused = false;
    }

    /// The recording server said no: the "still moving" of this gesture ask for nothing more.
    pub fn refuse(&mut self) {
        self.stop();
        self.refused = true;
    }

    /// What to send now: a stop when the camera moves and the page no longer confirms it (or
    /// asked for the stop), else the move that waits.
    pub fn next(&self, now: Instant, deadman: Duration) -> Option<Next> {
        let alive = self.confirmed.is_some_and(|at| now.saturating_duration_since(at) < deadman);
        match (self.moving, self.wanted) {
            (Some(_), _) if !alive || self.owed => self.retry.is_none_or(|at| now >= at).then_some(Next::Stop),
            (_, Some(m)) if alive => Some(Next::Start(m)),
            _ => None,
        }
    }

    /// When a stop is due: the dead-man's, or the next try of one that failed.
    pub fn deadline(&self, deadman: Duration) -> Option<Instant> {
        self.moving?;
        if self.owed {
            // Not the dead-man's time: the stop is due as soon as it may be tried.
            return self.retry;
        }
        [self.confirmed.map(|at| at + deadman), self.retry].into_iter().flatten().max()
    }

    /// The camera was told to stop, or to move: nothing is owed to it any more.
    pub fn settled(&mut self, moving: Option<Move>) {
        (self.moving, self.retry, self.stops_failed, self.owed, self.again) = (moving, None, 0, false, None);
    }

    /// A stop got through. After a start without an answer it is not the last word: the start
    /// may arrive behind it, so the camera still counts as moving until one more stop at `again`.
    /// `again` stays until its time has come: a further stop before it (one that goes ahead of
    /// a preset) is not the last word either.
    pub fn stopped(&mut self, now: Instant) {
        match self.again.filter(|at| now < *at) {
            Some(at) => (self.retry, self.stops_failed) = (Some(at), 0),
            None => self.settled(None),
        }
    }

    /// The camera took an order that ends by itself (a preset, home, centre): a stop that was
    /// owed is not any more, it would cut the order short. Unless a start without an answer may
    /// still arrive behind it: then the stop at `again` stays due, and the camera counts as moving.
    pub fn ordered(&mut self, now: Instant) {
        match self.again.filter(|at| now < *at && self.moving.is_some()) {
            Some(at) => (self.retry, self.stops_failed, self.owed) = (Some(at), 0, true),
            None => self.settled(None),
        }
    }

    /// A stop got no answer: the camera still counts as moving, and the stop is tried again
    /// after a wait that doubles from `first` to eight times it.
    pub fn stop_failed(&mut self, now: Instant, first: Duration) {
        self.retry = Some(now + first * (1 << self.stops_failed.min(3)));
        self.stops_failed += 1;
        self.owed = true;
    }

    /// The camera does not get a move that was only waiting when the page went quiet.
    pub fn expire(&mut self, now: Instant, deadman: Duration) {
        if self.confirmed.is_some_and(|at| now.saturating_duration_since(at) >= deadman) {
            self.stop();
        }
    }
}

/// The token of the signed-in user for recording servers; `true` asks for a new one.
pub type UserToken = Arc<dyn Fn(bool) -> crate::live::Asking<Result<String, String>> + Send + Sync>;
/// Whether the user is (still) signed in and may move the camera, and may send it to presets.
pub type Rights = crate::live::Ask<(bool, bool)>;

pub struct Ptz {
    live: Arc<Live>,
    pace: Pace,
    rates: Mutex<HashMap<String, Rate>>,
    refused: Mutex<HashMap<(String, String), Instant>>,
    sockets: Sockets,
}

impl Ptz {
    pub fn new(live: Arc<Live>) -> Arc<Ptz> {
        Ptz::with(live, Pace::default())
    }

    pub(crate) fn with(live: Arc<Live>, pace: Pace) -> Arc<Ptz> {
        Arc::new(Ptz { live, pace, rates: Mutex::new(HashMap::new()), refused: Mutex::new(HashMap::new()), sockets: Sockets::default() })
    }

    /// For the stop of the service: every PTZ socket ends as it does when its page leaves, so a
    /// camera that still moves is told to stop and the moves get their entry in Activity.
    /// Waits for that, `limit` at most, and answers how many sockets are left: each of them
    /// can be a camera that was not told to stop.
    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("ptz", limit, Some("a camera may still be moving")).await
    }

    fn take(&self, who: &str, now: Instant) -> Result<(), Instant> {
        let mut rates = self.rates.lock().unwrap();
        rates.retain(|_, rate| rate.sent.back().is_some_and(|at| now.saturating_duration_since(*at) < Duration::from_secs(60)));
        rates.entry(who.to_lowercase()).or_default().take(now, self.pace.calls, self.pace.window)
    }

    fn force(&self, who: &str, now: Instant) {
        self.rates.lock().unwrap().entry(who.to_lowercase()).or_default().force(now);
    }

    /// The camera for one order outside a socket, with a call of this user's taken for it.
    async fn hand(self: &Arc<Ptz>, who: &str, camera: &str, token: UserToken) -> Result<Hand, (StatusCode, String)> {
        let place = self.live.place(camera).await.map_err(|(_, said)| (StatusCode::BAD_GATEWAY, said))?;
        self.take(who, Instant::now()).map_err(|_| (StatusCode::TOO_MANY_REQUESTS, TOO_FAST.to_string()))?;
        Ok(Hand { ptz: self.clone(), who: who.to_string(), camera: camera.to_string(), name: place.name, recorder: place.recorder, token, current: None })
    }

    /// Sends a camera to a preset for who has no PTZ socket open: the same order, entry in
    /// Activity and share of calls as through one.
    pub async fn send_to(self: &Arc<Ptz>, who: &str, camera: &str, preset: &str, token: UserToken) -> Result<(), (StatusCode, String)> {
        let mut hand = self.hand(who, camera, token).await?;
        hand.send_to(preset).await.map_err(|failed| {
            hand.refusal(&failed);
            status_of(failed)
        })
    }

    /// Where the camera stands, asked with the user's own token.
    pub async fn position(self: &Arc<Ptz>, who: &str, camera: &str, token: UserToken) -> Result<(f64, f64, f64), (StatusCode, String)> {
        let mut hand = self.hand(who, camera, token).await?;
        hand.position().await.map_err(status_of)?.ok_or_else(|| (StatusCode::CONFLICT, NO_POSITION.to_string()))
    }

    /// Starts or stops a patrolling profile with the user's own token. The caller writes it down.
    pub async fn patrol(self: &Arc<Ptz>, who: &str, camera: &str, profile: &str, on: bool, token: UserToken) -> Result<(), (StatusCode, String)> {
        let mut hand = self.hand(who, camera, token).await?;
        let profile = profile.to_string();
        hand.call(move |live, r, token, camera| { let profile = profile.clone(); async move { live.recorders.ptz_patrol(&r, &token, &camera, &profile, on).await } }).await.map_err(status_of)
    }

    /// The patrolling profile the camera runs now, asked with the user's own token.
    pub async fn patrolling(self: &Arc<Ptz>, who: &str, camera: &str, token: UserToken) -> Result<Option<String>, (StatusCode, String)> {
        let mut hand = self.hand(who, camera, token).await?;
        hand.call(|live, r, token, camera| async move { live.recorders.ptz_patrolling(&r, &token, &camera).await }).await.map_err(status_of)
    }

    /// A refusal is written down, but not every one of a row of them.
    fn note_refusal(&self, who: &str, camera: &str, name: &str, sentence: &str) {
        let now = Instant::now();
        let mut refused = self.refused.lock().unwrap();
        refused.retain(|_, at| now.saturating_duration_since(*at) < self.pace.refusal);
        if refused.insert((who.to_lowercase(), camera.to_lowercase()), now).is_none() {
            self.live.store.audit(who, "PTZ refused", &format!("{name}: {sentence}"), false);
        }
    }
}

/// `GET /api/ptz/{camera}` for a signed-in user who may move the camera: the WebSocket.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(ptz: Arc<Ptz>, who: String, camera: &str, headers: &HeaderMap, secure: bool, token: UserToken, rights: Rights, ws: WebSocketUpgrade) -> Response {
    let fail = |status: StatusCode, sentence: &str| (status, Json(json!({ "error": sentence }))).into_response();
    if !crate::api::same_origin(headers, None, secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service");
    }
    let Ok(id) = uuid::Uuid::parse_str(camera.trim()) else { return fail(StatusCode::BAD_REQUEST, "This is not the id of a camera") };
    let camera = id.to_string();
    let rid = crate::log::rid();
    ws.max_message_size(2048).max_frame_size(2048).on_upgrade(move |socket| crate::log::with(rid, serve(ptz, socket, who, camera, token, rights)))
}

/// One socket: its camera, whose it is, and what it needs for a call.
struct Hand {
    ptz: Arc<Ptz>,
    who: String,
    camera: String,
    name: String,
    recorder: Recorder,
    token: UserToken,
    current: Option<String>,
}

impl Hand {
    /// One call with the user's token; a token that is not taken is asked for again, once.
    /// `Failed::Other` is a call whose outcome is not known: it may have reached the camera.
    /// Without a token nothing was sent, which is said as a token that was not taken.
    async fn call<T, F>(&mut self, call: impl Fn(Arc<Live>, Recorder, String, String) -> F) -> Result<T, Failed>
    where
        F: std::future::Future<Output = Result<T, Failed>>,
    {
        let within = self.ptz.pace.answer;
        let mut fresh = false;
        loop {
            let token = match self.current.clone().filter(|_| !fresh) {
                Some(token) => token,
                None => {
                    let token = match tokio::time::timeout(within, (self.token)(fresh)).await {
                        Ok(Ok(token)) => token,
                        Ok(Err(said)) => return Err(Failed::Token(said)),
                        Err(_) => return Err(Failed::Token("Milestone did not give the sign-in for the recording server in time.".into())),
                    };
                    self.current = Some(token.clone());
                    token
                }
            };
            match tokio::time::timeout(within, call(self.ptz.live.clone(), self.recorder.clone(), token, self.camera.clone())).await {
                Err(_) => return Err(Failed::Other(format!("{} did not answer in time.", self.recorder.name))),
                Ok(Err(Failed::Token(_))) if !fresh => fresh = true,
                Ok(other) => return other,
            }
        }
    }

    async fn start(&mut self, m: Move) -> Result<(), Failed> {
        self.call(|live, r, token, camera| async move { live.recorders.ptz_start(&r, &token, &camera, m).await }).await
    }

    async fn stop(&mut self) -> Result<(), Failed> {
        self.ptz.force(&self.who, Instant::now());
        self.call(|live, r, token, camera| async move { live.recorders.ptz_stop(&r, &token, &camera).await }).await
    }

    /// Tells the camera to stop and keeps the books. A fault is an answer: the recording server
    /// lets this user neither move nor stop the camera, so nothing of theirs is moving it.
    /// Anything else leaves the stop owed.
    async fn halt(&mut self, steering: &mut Steering) -> Result<(), Failed> {
        let result = self.stop().await;
        match &result {
            Ok(()) | Err(Failed::Fault { .. }) => {
                if steering.stops_failed > 0 {
                    crate::info!("ptz stop got through camera={} {} failures={}", self.camera, crate::log::kv("user", &self.who), steering.stops_failed);
                }
                steering.stopped(Instant::now());
            }
            Err(failed) => {
                let line = format!("ptz stop not done, trying again camera={} {} failures={} {}", self.camera, crate::log::kv("user", &self.who), steering.stops_failed + 1, crate::log::kv("said", failed.sentence()));
                if steering.stops_failed == 0 {
                    crate::warn!("{line}");
                } else {
                    crate::debug!("{line}");
                }
                steering.stop_failed(Instant::now(), self.ptz.pace.retry);
            }
        }
        result
    }

    async fn send_to(&mut self, preset: &str) -> Result<(), Failed> {
        let wanted = preset.to_string();
        self.call(move |live, r, token, camera| { let preset = wanted.clone(); async move { live.recorders.ptz_preset(&r, &token, &camera, &preset).await } }).await?;
        self.ptz.live.store.audit(&self.who, "PTZ preset", &format!("{}: {preset}", self.name), true);
        Ok(())
    }

    async fn position(&mut self) -> Result<Option<(f64, f64, f64)>, Failed> {
        self.call(|live, r, token, camera| async move { live.recorders.ptz_position(&r, &token, &camera).await }).await
    }

    fn refusal(&self, failed: &Failed) -> String {
        let sentence = failed.sentence().to_string();
        if matches!(failed, Failed::Fault { .. }) {
            self.ptz.note_refusal(&self.who, &self.camera, &self.name, &sentence);
        }
        json!({ "type": "error", "text": sentence, "refused": matches!(failed, Failed::Fault { .. }) }).to_string()
    }
}

/// A call that was not done as the answer to a request: a fault is a refusal, the rest is silence.
fn status_of(failed: Failed) -> (StatusCode, String) {
    let status = if matches!(failed, Failed::Fault { .. }) { StatusCode::CONFLICT } else { StatusCode::BAD_GATEWAY };
    (status, failed.sentence().to_string())
}

/// Moves that follow each other closely: one entry in Activity for the row of them.
struct Burst {
    began: std::time::Instant,
    /// When its last move ended; none while the camera moves.
    ended: Option<Instant>,
    moves: u32,
}

impl Burst {
    /// One more move, in the row that is open or in a new one.
    fn count(burst: &mut Option<Burst>, ended: Option<Instant>) {
        let b = burst.get_or_insert(Burst { began: std::time::Instant::now(), ended: None, moves: 0 });
        b.ended = ended;
        b.moves += 1;
    }
}

async fn serve(ptz: Arc<Ptz>, socket: WebSocket, who: String, camera: String, token: UserToken, rights: Rights) {
    let (sink, mut source) = socket.split();
    let pace = ptz.pace.clone();
    let mut page = Browser::new(sink, ptz.live.pace.send);
    let mut door = ptz.sockets.enter();
    let place = match ptz.live.place(&camera).await {
        Ok(place) => place,
        Err((_, text)) => {
            crate::warn!("ptz socket refused camera={camera} {} {}", crate::log::kv("user", &who), crate::log::kv("said", &text));
            page.say(json!({ "type": "error", "text": text, "fatal": true }).to_string()).await;
            page.close(None, &mut source).await;
            return;
        }
    };
    let mut hand = Hand { ptz: ptz.clone(), who: who.clone(), camera: camera.clone(), name: place.name.clone(), recorder: place.recorder.clone(), token, current: None };
    let mut steering = Steering::default();
    let mut burst: Option<Burst> = None;
    let mut open = page.say(json!({ "type": "ready" }).to_string()).await;
    let mut recheck = tokio::time::interval_at(Instant::now() + pace.recheck, pace.recheck);
    let mut check = Recheck::new(rights, pace.recheck * 3);
    let mut heard = Instant::now();
    let mut may_preset = true;
    let began = std::time::Instant::now();
    crate::info!("ptz socket open camera={camera} {}", crate::log::kv("user", &who));
    // What was asked for and what Milestone refused, and why the socket ended, for the line at its end.
    let (mut asks, mut moves, mut refusals) = (0u32, 0u32, 0u32);
    let mut reason = "";
    let write_burst = |burst: &mut Option<Burst>| {
        if let Some(Burst { began, moves, .. }) = burst.take() {
            ptz.live.store.audit(&who, "PTZ moved", &format!("{}: {} move{} within {} s", place.name, moves, if moves == 1 { "" } else { "s" }, began.elapsed().as_secs().max(1)), true);
        }
    };
    while open {
        let now = Instant::now();
        let went_quiet = steering.confirmed.is_some_and(|at| now.saturating_duration_since(at) >= pace.deadman);
        steering.expire(now, pace.deadman);
        // What is due goes out first: a stop always, a move when the user has a call left.
        let mut wait_for_rate = None;
        match steering.next(now, pace.deadman) {
            Some(Next::Stop) => {
                if let Some(b) = burst.as_mut() {
                    b.ended = Some(now);
                }
                let first = steering.stops_failed == 0;
                match hand.halt(&mut steering).await {
                    Ok(()) => open = page.say(json!({ "type": "stopped", "text": if !went_quiet { "" } else { "Stopped: the page did not confirm the move any more." } }).to_string()).await,
                    // A stop that fails is said once, not with every try that follows.
                    Err(failed) if first || matches!(failed, Failed::Fault { .. }) => open = page.say(hand.refusal(&failed)).await,
                    Err(_) => {}
                }
                continue;
            }
            Some(Next::Start(m)) => match ptz.take(&who, now) {
                Ok(()) => {
                    steering.wanted = None;
                    match hand.start(m).await {
                        Ok(()) => {
                            steering.settled(Some(m));
                            Burst::count(&mut burst, None);
                            moves += 1;
                            open = page.say(json!({ "type": "moving" }).to_string()).await;
                        }
                        Err(failed) => {
                            // No answer is not a no: the camera may have started, or will when the
                            // start arrives after all. It counts as moving: with the gesture over
                            // the stop goes out next, and once more when the start's time is over.
                            steering.refuse();
                            if matches!(failed, Failed::Other(_)) {
                                steering.unknown(m, Instant::now() + pace.answer);
                            }
                            refusals += 1;
                            crate::warn!("ptz move not done camera={camera} {} {}", crate::log::kv("user", &who), crate::log::kv("said", failed.sentence()));
                            open = page.say(hand.refusal(&failed)).await;
                        }
                    }
                    continue;
                }
                Err(at) => wait_for_rate = Some(at),
            },
            None => {}
        }
        let burst_over = burst.as_ref().and_then(|b| b.ended).map(|at| at + pace.burst);
        let wake = [steering.deadline(pace.deadman), wait_for_rate, burst_over].into_iter().flatten().min();
        tokio::select! {
            _ = async { match wake { Some(at) => tokio::time::sleep_until(at).await, None => std::future::pending().await } } => {
                if burst_over.is_some_and(|at| Instant::now() >= at) {
                    write_burst(&mut burst);
                }
            }
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    let Some(asked) = ask(text.as_str()) else { continue };
                    asks += 1;
                    match asked {
                        Ask::Move(m) => steering.ask(m, heard),
                        Ask::Stop => steering.release(),
                        other => {
                            // Anything else ends a move first, and takes a call of its own.
                            if steering.moving.is_some() {
                                steering.stop();
                                if let Some(b) = burst.as_mut() {
                                    b.ended = Some(heard);
                                }
                                // A stop that fails here stays owed: the loop tries it again.
                                let _ = hand.halt(&mut steering).await;
                            }
                            if ptz.take(&who, Instant::now()).is_err() {
                                open = page.say(json!({ "type": "error", "text": TOO_FAST }).to_string()).await;
                                continue;
                            }
                            let name = place.name.clone();
                            let reply = match other {
                                Ask::Center { width, height, x, y } => match hand.call(|live, r, token, camera| async move { live.recorders.ptz_center(&r, &token, &camera, width, height, x, y).await }).await {
                                    Ok(()) => {
                                        steering.ordered(Instant::now());
                                        Burst::count(&mut burst, Some(Instant::now()));
                                        json!({ "type": "done", "what": "center" }).to_string()
                                    }
                                    Err(failed) => hand.refusal(&failed),
                                },
                                Ask::Home => match hand.call(|live, r, token, camera| async move { live.recorders.ptz_home(&r, &token, &camera).await }).await {
                                    Ok(()) => {
                                        steering.ordered(Instant::now());
                                        ptz.live.store.audit(&who, "PTZ home", &name, true);
                                        json!({ "type": "done", "what": "home" }).to_string()
                                    }
                                    Err(failed) => hand.refusal(&failed),
                                },
                                Ask::Preset(_) if !may_preset => json!({ "type": "error", "text": NO_PRESET }).to_string(),
                                Ask::Preset(preset) => match hand.send_to(&preset).await {
                                    Ok(()) => {
                                        steering.ordered(Instant::now());
                                        json!({ "type": "done", "what": "preset", "name": preset }).to_string()
                                    }
                                    Err(failed) => hand.refusal(&failed),
                                },
                                Ask::Position => match hand.position().await {
                                    Ok(Some((pan, tilt, zoom))) => json!({ "type": "position", "pan": pan, "tilt": tilt, "zoom": zoom }).to_string(),
                                    Ok(None) => json!({ "type": "position" }).to_string(),
                                    // Asking where it stands is no attempt to move it: not for Activity.
                                    Err(failed) => json!({ "type": "position", "text": failed.sentence() }).to_string(),
                                },
                                Ask::Move(_) | Ask::Stop => continue,
                            };
                            open = page.say(reply).await;
                        }
                    }
                }
                Some(Ok(Message::Close(_))) => {
                    reason = "closed by the browser";
                    break;
                }
                Some(Err(_)) | None => {
                    reason = "the connection ended";
                    break;
                }
                Some(Ok(_)) => heard = Instant::now(),
            },
            _ = recheck.tick() => {
                if heard.elapsed() > pace.recheck * 3 {
                    reason = "the browser no longer answers";
                    break;
                }
                check.begin();
                open = page.ping().await;
            }
            (may_move, preset) = check.answer() => {
                may_preset = preset;
                if !may_move {
                    reason = "signed out or no longer allowed";
                    page.say(json!({ "type": "error", "text": NO_LONGER, "fatal": true }).to_string()).await;
                    break;
                }
            }
            _ = door.stopping() => {
                reason = STOPPING;
                break;
            }
        }
    }
    write_burst(&mut burst);
    stop_for_good(&mut hand, &mut steering, &pace).await;
    crate::info!("ptz socket closed camera={camera} {} s={} asks={asks} moves={moves} refused={refusals} stopped={} {}", crate::log::kv("user", &who), began.elapsed().as_secs(), steering.moving.is_none(), crate::log::kv("reason", if reason.is_empty() { "sending to the browser failed" } else { reason }));
    page.close((reason == STOPPING).then_some(GOING_AWAY), &mut source).await;
    drop(door);
}

/// However the socket ended: a camera that moves is stopped. Nobody else will do it, so a stop that
/// fails is tried again a few times before it is given up, loudly.
async fn stop_for_good(hand: &mut Hand, steering: &mut Steering, pace: &Pace) {
    let (camera, user) = (hand.camera.clone(), hand.who.clone());
    let mut tries = 0;
    let give_up = Instant::now() + pace.last_within;
    while steering.moving.is_some() {
        let gave_up = |tries: u32, said: &str| crate::error!("ptz camera could not be stopped when its user left camera={camera} {} tries={tries} {}", crate::log::kv("user", &user), crate::log::kv("said", said));
        if steering.retry.is_some_and(|at| at >= give_up) {
            gave_up(tries, "the time for it is over");
            break;
        }
        if let Some(at) = steering.retry {
            tokio::time::sleep_until(at).await;
        }
        tries += 1;
        match tokio::time::timeout_at(give_up, hand.halt(steering)).await {
            Err(_) => {
                gave_up(tries, "the time for it is over");
                break;
            }
            Ok(Err(failed)) if steering.moving.is_some() && tries >= pace.last_stops => {
                gave_up(tries, failed.sentence());
                break;
            }
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::SinkExt;
    use crate::live::tests::{bench, CAMERA};

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn at_most_five_calls_a_second_and_a_stop_gets_through_anyway() {
        let (start, window) = (Instant::now(), Duration::from_secs(1));
        let mut rate = Rate::default();
        for i in 0..5 {
            assert_eq!(rate.take(start + MS * 100 * i, 5, window), Ok(()));
        }
        // The sixth has to wait until the first is a second old.
        assert_eq!(rate.take(start + MS * 450, 5, window), Err(start + window));
        assert_eq!(rate.take(start + MS * 999, 5, window), Err(start + window));
        assert_eq!(rate.take(start + MS * 1000, 5, window), Ok(()));
        // A stop is sent whatever the count; it takes the place of a later move.
        rate.force(start + MS * 1001);
        assert_eq!(rate.take(start + MS * 1002, 5, window), Err(start + MS * 1200));
        assert_eq!(rate.take(start + MS * 3000, 5, window), Ok(()));
    }

    #[test]
    fn a_move_that_is_not_confirmed_for_two_seconds_is_stopped() {
        let (t0, deadman) = (Instant::now(), Duration::from_secs(2));
        let right = Move { pan: 0.5, tilt: 0.0, zoom: 0.0 };
        let mut s = Steering::default();
        assert_eq!((s.next(t0, deadman), s.deadline(deadman)), (None, None));
        // Asked: it goes out. Sent: nothing more to do until something changes.
        s.ask(right, t0);
        assert_eq!(s.next(t0, deadman), Some(Next::Start(right)));
        (s.moving, s.wanted) = (Some(right), None);
        assert_eq!((s.next(t0 + MS * 500, deadman), s.deadline(deadman)), (None, Some(t0 + deadman)));
        // Confirmed with the same move: nothing is sent again, the stop is due later.
        s.ask(right, t0 + MS * 1500);
        assert_eq!((s.next(t0 + MS * 1500, deadman), s.deadline(deadman)), (None, Some(t0 + MS * 3500)));
        // A different move replaces it; two that come before the turn leave only the last.
        let up = Move { pan: 0.0, tilt: 0.3, zoom: 0.0 };
        s.ask(Move { pan: -1.0, tilt: 0.0, zoom: 0.0 }, t0 + MS * 1600);
        s.ask(up, t0 + MS * 1700);
        assert_eq!(s.next(t0 + MS * 1700, deadman), Some(Next::Start(up)));
        (s.moving, s.wanted) = (Some(up), None);
        // Silence: at two seconds after the last word the stop is due, and it is a stop, not the move.
        assert_eq!(s.next(t0 + MS * 3699, deadman), None);
        assert_eq!(s.next(t0 + MS * 3700, deadman), Some(Next::Stop));
        // A move that still waited for its turn when the page went quiet is never sent.
        let mut late = Steering::default();
        late.ask(right, t0);
        late.expire(t0 + MS * 2000, deadman);
        assert_eq!((late.wanted, late.next(t0 + MS * 2000, deadman)), (None, None));
        // The page asks for the stop, or for a move that is none: stop at once.
        let mut s = Steering { moving: Some(right), confirmed: Some(t0), ..Steering::default() };
        s.release();
        assert_eq!(s.next(t0 + MS, deadman), Some(Next::Stop));
        let mut s = Steering { moving: Some(right), confirmed: Some(t0), ..Steering::default() };
        s.ask(Move::default(), t0 + MS);
        assert_eq!(s.next(t0 + MS, deadman), Some(Next::Stop));
    }

    #[test]
    fn a_move_asked_for_while_a_stop_is_owed_waits_behind_the_stop() {
        let (t0, deadman) = (Instant::now(), Duration::from_secs(2));
        let right = Move { pan: 0.5, tilt: 0.0, zoom: 0.0 };
        // The camera moves, the page lets go, the stop does not get through and waits for its next
        // try. The same direction pressed again is a new gesture: it is not taken for the old move.
        let mut s = Steering { moving: Some(right), confirmed: Some(t0), ..Steering::default() };
        s.release();
        s.stop_failed(t0, MS * 500);
        s.ask(right, t0 + MS * 100);
        assert_eq!((s.wanted, s.next(t0 + MS * 100, deadman), s.deadline(deadman)), (Some(right), None, Some(t0 + MS * 500)));
        assert_eq!(s.next(t0 + MS * 500, deadman), Some(Next::Stop));
        s.stopped(t0 + MS * 500);
        assert_eq!(s.next(t0 + MS * 500, deadman), Some(Next::Start(right)));
        // A start without an answer: a stop at once, and one more when the start's time is over,
        // because it may arrive behind the first. Until then the camera counts as moving, and a
        // new move waits behind that stop too.
        let mut s = Steering::default();
        s.ask(right, t0);
        s.refuse();
        s.unknown(right, t0 + MS * 4000);
        assert_eq!(s.next(t0, deadman), Some(Next::Stop));
        s.stopped(t0 + MS * 10);
        assert_eq!((s.moving, s.next(t0 + MS * 1000, deadman), s.deadline(deadman)), (Some(right), None, Some(t0 + MS * 4000)));
        s.release();
        s.ask(right, t0 + MS * 3500);
        assert_eq!(s.next(t0 + MS * 3500, deadman), None);
        assert_eq!(s.next(t0 + MS * 4000, deadman), Some(Next::Stop));
        s.stopped(t0 + MS * 4000);
        assert_eq!((s.moving, s.owed, s.next(t0 + MS * 4000, deadman)), (None, false, Some(Next::Start(right))));
        // A stop that only got through after that time is the last word at once.
        let mut s = Steering::default();
        s.unknown(right, t0 + MS * 4000);
        s.stopped(t0 + MS * 4500);
        assert_eq!((s.moving, s.owed, s.again), (None, false, None));
    }

    #[test]
    fn a_preset_after_a_start_without_an_answer_does_not_take_the_second_stop_away() {
        let (t0, deadman) = (Instant::now(), Duration::from_secs(2));
        const MS: Duration = Duration::from_millis(1);
        let right = Move { pan: 1.0, tilt: 0.0, zoom: 0.0 };
        let mut s = Steering::default();
        s.unknown(right, t0 + MS * 4000);
        s.stopped(t0 + MS * 10);
        // A preset is asked for inside that time: the stop that goes ahead of it, and the preset
        // itself, leave the stop for the late start due.
        s.stop();
        s.stopped(t0 + MS * 1000);
        assert_eq!((s.moving, s.again), (Some(right), Some(t0 + MS * 4000)));
        s.ordered(t0 + MS * 1100);
        assert_eq!((s.moving, s.owed, s.next(t0 + MS * 1200, deadman), s.deadline(deadman)), (Some(right), true, None, Some(t0 + MS * 4000)));
        assert_eq!(s.next(t0 + MS * 4000, deadman), Some(Next::Stop));
        s.stopped(t0 + MS * 4000);
        assert_eq!((s.moving, s.owed, s.again, s.retry), (None, false, None, None));
        // Without such a start, and after its time, an order that ends by itself owes no stop.
        let mut s = Steering { moving: Some(right), owed: true, ..Default::default() };
        s.ordered(t0);
        assert_eq!((s.moving, s.owed), (None, false));
        let mut s = Steering::default();
        s.unknown(right, t0 + MS * 4000);
        s.ordered(t0 + MS * 4000);
        assert_eq!((s.moving, s.owed, s.again), (None, false, None));
    }

    #[test]
    fn a_refused_move_is_not_tried_again_until_the_gesture_is_over() {
        let (t0, deadman) = (Instant::now(), Duration::from_secs(2));
        let right = Move { pan: 0.5, tilt: 0.0, zoom: 0.0 };
        let mut s = Steering::default();
        s.ask(right, t0);
        assert_eq!(s.next(t0, deadman), Some(Next::Start(right)));
        // The recording server said no: the "still moving" that follow, and other directions, ask for nothing.
        s.refuse();
        for i in 1..=10 {
            s.ask(if i % 2 == 0 { right } else { Move { pan: -0.5, tilt: 0.2, zoom: 0.0 } }, t0 + MS * 200 * i);
            assert_eq!((s.next(t0 + MS * 200 * i, deadman), s.wanted, s.deadline(deadman)), (None, None, None));
        }
        // The page says stop (the pointer was let go): the next move is a new try.
        s.release();
        s.ask(right, t0 + MS * 3000);
        assert_eq!(s.next(t0 + MS * 3000, deadman), Some(Next::Start(right)));
        // A move that is none ends the gesture as a stop does.
        s.refuse();
        s.ask(Move::default(), t0 + MS * 3100);
        s.ask(right, t0 + MS * 3200);
        assert_eq!(s.next(t0 + MS * 3200, deadman), Some(Next::Start(right)));
    }

    #[test]
    fn what_the_page_asks_is_read_and_kept_in_bounds() {
        assert_eq!(ask("{\"type\":\"move\",\"pan\":0.4,\"tilt\":-7,\"zoom\":null}"), Some(Ask::Move(Move { pan: 0.4, tilt: -1.0, zoom: 0.0 })));
        assert_eq!(ask("{\"type\":\"stop\"}"), Some(Ask::Stop));
        assert_eq!(ask("{\"type\":\"center\",\"width\":1280,\"height\":720,\"x\":100,\"y\":50}"), Some(Ask::Center { width: 1280.0, height: 720.0, x: 100.0, y: 50.0 }));
        assert_eq!(ask("{\"type\":\"preset\",\"name\":\"Gate\"}"), Some(Ask::Preset("Gate".into())));
        assert_eq!((ask("{\"type\":\"home\"}"), ask("{\"type\":\"position\"}")), (Some(Ask::Home), Some(Ask::Position)));
        // As long as Milestone takes a name: 256 characters, however many bytes they have.
        let long = |n: usize| ask(&json!({ "type": "preset", "name": "ü".repeat(n) }).to_string());
        assert_eq!((long(256), long(257)), (Some(Ask::Preset("ü".repeat(256))), None));
        for nonsense in ["", "{}", "{\"type\":\"center\",\"width\":0,\"height\":720,\"x\":1,\"y\":1}", "{\"type\":\"center\",\"width\":10,\"height\":10}", "{\"type\":\"preset\",\"name\":\"\"}", "{\"type\":\"preset\"}", "{\"type\":\"reserve\"}"] {
            assert_eq!(ask(nonsense), None, "{nonsense}");
        }
    }

    // ---------- the whole way: a page, this service, a stand-in recording server

    type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    async fn heard(ws: &mut Socket) -> Value {
        use tokio_tungstenite::tungstenite::Message as Sent;
        loop {
            if let Sent::Text(text) = tokio::time::timeout(Duration::from_secs(8), ws.next()).await.expect("nothing came for 8 seconds").expect("closed").unwrap() {
                return serde_json::from_str(text.as_str()).unwrap();
            }
        }
    }

    async fn say(ws: &mut Socket, text: &str) {
        ws.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.unwrap();
    }

    /// The service with the stand-in behind it; the user's token is asked for at the stand-in's
    /// own sign-in, as the service does it. Answers the address and how often a token was asked for.
    async fn served(ptz: Arc<Ptz>, recorders: Arc<crate::recorders::Recorders>) -> (std::net::SocketAddr, Arc<Mutex<Vec<bool>>>) {
        use axum::extract::{Path, Query, State as Hub};
        let asked = Arc::new(Mutex::new(vec![]));
        let tokens = asked.clone();
        let route = move |Hub(ptz): Hub<Arc<Ptz>>, Path(camera): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade| {
            let (recorders, tokens) = (recorders.clone(), tokens.clone());
            async move {
                let token: UserToken = Arc::new(move |fresh| {
                    let (recorders, tokens) = (recorders.clone(), tokens.clone());
                    Box::pin(async move {
                        tokens.lock().unwrap().push(fresh);
                        recorders.token.get().await.map_err(|e| e.message)
                    })
                });
                let (preset, hangs) = (!q.contains_key("nopreset"), q.contains_key("hang"));
                // With `hang` Milestone never says whether the user still may.
                let rights: Rights = Arc::new(move || Box::pin(async move { if hangs { std::future::pending::<()>().await } (true, preset) }));
                upgrade(ptz, q.get("who").cloned().unwrap_or("tester".into()), &camera, &headers, false, token, rights, ws)
            }
        };
        let app = axum::Router::new().route("/api/ptz/{camera}", axum::routing::get(route)).with_state(ptz);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        (at, asked)
    }

    async fn page(at: std::net::SocketAddr, query: &str) -> Socket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut request = format!("ws://{at}/api/ptz/{CAMERA}?{query}").into_client_request().unwrap();
        request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
        let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        assert_eq!(heard(&mut ws).await, json!({ "type": "ready" }));
        ws
    }

    /// The calls the stand-in got, without whose token they carried.
    fn calls(b: &crate::live::tests::Bench) -> Vec<String> {
        b.fake.get(|s| s.commands.iter().map(|c| c.split(" by ").next().unwrap().trim().to_string()).collect())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_move_is_started_and_stopped_in_that_order() {
        let b = bench(crate::live::Limits::default()).await;
        // Nothing here is about time: the page is waited for, however busy the computer is.
        let ptz = Ptz::with(b.live.clone(), Pace { deadman: Duration::from_secs(60), ..Pace::default() });
        let (at, tokens) = served(ptz.clone(), b.recorders.clone()).await;
        let mut ws = page(at, "").await;

        // Start, then stop: the recording server gets them in this order, with the user's token in the body.
        say(&mut ws, "{\"type\":\"move\",\"pan\":0.3,\"tilt\":0,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        say(&mut ws, "{\"type\":\"stop\"}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "stopped", "text": "" }));
        let direction = crate::command::move_xml(Move { pan: 0.3, tilt: 0.0, zoom: 0.0 }).contains("<value>1</value>");
        assert_eq!(calls(&b), [format!("PTZMoveStart pan={} | speed pan=0.3 | normalized false", if direction { 1 } else { -1 }), "PTZMoveStop".to_string()]);
        assert!(b.fake.get(|s| s.commands.iter().all(|c| c.contains(" by TOKEN#"))));
        assert_eq!(*tokens.lock().unwrap(), [false], "one token for all calls of the socket");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_move_is_stopped_when_the_page_is_quiet_or_goes() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { deadman: Duration::from_secs(1), burst: Duration::from_millis(300), ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        let mut ws = page(at, "").await;

        // A move the page stops confirming is stopped from here.
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0,\"zoom\":1}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        let began = std::time::Instant::now();
        let stopped = heard(&mut ws).await;
        assert_eq!((&stopped["type"], stopped["text"].as_str().unwrap().starts_with("Stopped:")), (&json!("stopped"), true));
        assert!(began.elapsed() >= Duration::from_millis(350) && began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
        assert_eq!(calls(&b), ["PTZMoveStart zoom=1 | speed zoom=1 | normalized false", "PTZMoveStop"]);

        // Confirmed in time it goes on past the time of a quiet page, and nothing is sent again for the same move.
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0,\"zoom\":-0.5}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(300)).await;
            say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0,\"zoom\":-0.5}").await;
        }
        assert_eq!(calls(&b).len(), 3, "{:?}", calls(&b));

        // The page goes while the camera moves: the stop is sent for it.
        drop(ws);
        b.fake.until("the camera is stopped after the page left", |s| s.commands.len() == 4).await;
        assert_eq!(calls(&b)[2..], ["PTZMoveStart zoom=-1 | speed zoom=0.5 | normalized false", "PTZMoveStop"]);
        // All of it is one entry in Activity.
        let started = std::time::Instant::now();
        while b.store.audit_page("PTZ moved", 0, 10).0.is_empty() {
            assert!(started.elapsed() < Duration::from_secs(5));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let moved = b.store.audit_page("PTZ moved", 0, 10).0;
        assert!(moved.len() <= 2 && moved.iter().all(|m| m.detail.starts_with("Front door: ") && m.user == "tester"), "{:?}", moved.iter().map(|m| &m.detail).collect::<Vec<_>>());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn presets_home_centre_and_what_the_recording_server_refuses() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { calls: 50, ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        let mut ws = page(at, "").await;
        say(&mut ws, "{\"type\":\"preset\",\"name\":\"Gate 2\"}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "done", "what": "preset", "name": "Gate 2" }));
        say(&mut ws, "{\"type\":\"home\"}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "done", "what": "home" }));
        say(&mut ws, "{\"type\":\"center\",\"width\":1000,\"height\":500,\"x\":250,\"y\":100}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "done", "what": "center" }));
        let all = calls(&b);
        assert_eq!(all[..2], ["PresetMoveTo Gate 2", "PTZMoveHome"]);
        assert!(all[2] == "PTZCenter 1000x500 at 750,100 zoom -1" || all[2] == "PTZCenter 1000x500 at 250,100 zoom -1", "{}", all[2]);
        assert_eq!((b.store.audit_page("PTZ preset", 0, 10).0[0].detail.as_str(), b.store.audit_page("PTZ home", 0, 10).0[0].detail.as_str()), ("Front door: Gate 2", "Front door"));

        // Someone with a higher priority has the camera: said in a sentence, and written down once, not per try.
        b.fake.set(|s| s.ptz_fault = Some((40295, 20)));
        let before_refusals = calls(&b).len();
        for gesture in 1..=3 {
            say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
            let said = heard(&mut ws).await;
            assert!(said["type"] == "error" && said["refused"] == true && said["text"].as_str().unwrap().starts_with("Someone with a higher PTZ priority is controlling this camera"), "{said}");
            // What the page says while the pointer stays down asks the recording server for nothing more.
            for _ in 0..5 {
                say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
                say(&mut ws, "{\"type\":\"move\",\"pan\":0.5,\"tilt\":0.5,\"zoom\":0}").await;
            }
            // Asking where the camera stands is answered after all of them: they are read by then.
            say(&mut ws, "{\"type\":\"position\"}").await;
            assert_eq!(heard(&mut ws).await["type"], "position");
            assert_eq!(calls(&b).iter().filter(|c| c.starts_with("PTZMoveStart")).count() - calls(&b)[..before_refusals].iter().filter(|c| c.starts_with("PTZMoveStart")).count(), gesture, "one try per gesture: {:?}", &calls(&b)[before_refusals..]);
            // Letting go ends the gesture: the next one is tried again.
            say(&mut ws, "{\"type\":\"stop\"}").await;
        }
        let refused = b.store.audit_page("PTZ refused", 0, 10).0;
        assert_eq!((refused.len(), refused[0].success), (1, false));
        // A move that was refused is not moving: no stop is owed for it.
        let before = calls(&b).len();
        drop(ws);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(calls(&b).len(), before);

        // Without the right for presets going to one is refused here.
        b.fake.set(|s| s.ptz_fault = None);
        let ptz = Ptz::with(b.live.clone(), Pace { recheck: Duration::from_millis(100), ..Pace::default() });
        let (at, _) = served(ptz, b.recorders.clone()).await;
        let mut ws = page(at, "nopreset=1&who=guard").await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        say(&mut ws, "{\"type\":\"preset\",\"name\":\"Gate 2\"}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "error", "text": NO_PRESET }));
        assert_eq!(calls(&b).len(), before);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_camera_is_sent_to_a_preset_without_a_socket_under_the_same_limit() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { calls: 2, ..Pace::default() });
        let recorders = b.recorders.clone();
        let token: UserToken = Arc::new(move |_| { let recorders = recorders.clone(); Box::pin(async move { recorders.token.get().await.map_err(|e| e.message) }) });
        ptz.send_to("ann", CAMERA, "Gate 2", token.clone()).await.unwrap();
        assert_eq!(calls(&b), ["PresetMoveTo Gate 2"]);
        assert_eq!(b.store.audit_page("PTZ preset", 0, 10).0[0].detail, "Front door: Gate 2");
        b.fake.set(|s| s.ptz_fault = Some((40295, 20)));
        let (status, said) = ptz.send_to("ann", CAMERA, "Gate 2", token.clone()).await.unwrap_err();
        assert!(status == StatusCode::CONFLICT && said.starts_with("Someone with a higher PTZ priority"), "{status} {said}");
        assert_eq!(b.store.audit_page("PTZ refused", 0, 10).0.len(), 1);
        assert_eq!(ptz.send_to("ann", CAMERA, "Gate 2", token.clone()).await, Err((StatusCode::TOO_MANY_REQUESTS, TOO_FAST.into())));
        // Where it stands is asked with the same token; what is no answer is a sentence, and no entry.
        b.fake.set(|s| s.ptz_fault = Some((10000, 0)));
        let (status, said) = ptz.position("ben", CAMERA, token).await.unwrap_err();
        assert!(status == StatusCode::CONFLICT && said.starts_with("The camera did not say where it stands."), "{status} {said}");
        assert_eq!(b.store.audit_page("PTZ refused", 0, 10).0.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_patrol_is_started_stopped_and_asked_about_with_the_users_token() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace::default());
        let recorders = b.recorders.clone();
        let token: UserToken = Arc::new(move |_| { let recorders = recorders.clone(); Box::pin(async move { recorders.token.get().await.map_err(|e| e.message) }) });
        let round = "bbbbbbbb-0000-4000-8000-000000000001";
        assert_eq!(ptz.patrolling("ann", CAMERA, token.clone()).await, Ok(None));
        ptz.patrol("ann", CAMERA, round, true, token.clone()).await.unwrap();
        assert_eq!(ptz.patrolling("ann", CAMERA, token.clone()).await, Ok(Some(round.into())));
        ptz.patrol("ann", CAMERA, round, false, token.clone()).await.unwrap();
        assert_eq!(calls(&b), ["PTZGetSessionInfo".to_string(), format!("PTZActivatePatrollingSchema {round}"), "PTZGetSessionInfo".into(), format!("PTZDeactivatePatrollingSchema {round}")]);
        b.fake.set(|s| s.ptz_fault = Some((40295, 20)));
        let (status, said) = ptz.patrol("ben", CAMERA, round, true, token).await.unwrap_err();
        assert!(status == StatusCode::CONFLICT && said.starts_with("Someone with a higher PTZ priority"), "{status} {said}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn moves_that_come_faster_than_five_a_second_replace_each_other() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { calls: 2, window: Duration::from_millis(600), ..Pace::default() });
        let (at, _) = served(ptz, b.recorders.clone()).await;
        let mut ws = page(at, "").await;
        // Ten different moves at once: the first two go out, of the rest only the last, when there is a call again.
        for i in 1..=10 {
            say(&mut ws, &format!("{{\"type\":\"move\",\"pan\":0.{i:02},\"tilt\":0,\"zoom\":0}}")).await;
        }
        for _ in 0..3 {
            assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        }
        let all = calls(&b);
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(all[2].contains("speed pan=0.1 "), "{all:?}");
        // The stop does not wait for a free call.
        say(&mut ws, "{\"type\":\"stop\"}").await;
        let began = std::time::Instant::now();
        assert_eq!(heard(&mut ws).await["type"], "stopped");
        assert!(began.elapsed() < Duration::from_millis(400));
        assert_eq!(calls(&b).last().unwrap(), "PTZMoveStop");
    }

    #[test]
    fn a_camera_counts_as_moving_until_a_stop_got_through_and_the_tries_wait_longer_each_time() {
        let (t0, deadman, first) = (Instant::now(), Duration::from_secs(2), Duration::from_millis(500));
        let right = Move { pan: 0.5, tilt: 0.0, zoom: 0.0 };
        let mut s = Steering { moving: Some(right), ..Steering::default() };
        assert_eq!(s.next(t0, deadman), Some(Next::Stop));
        // The stop got no answer: still moving, and the next try is due after the wait, not at once.
        s.stop_failed(t0, first);
        assert_eq!((s.moving, s.next(t0 + MS * 499, deadman), s.deadline(deadman)), (Some(right), None, Some(t0 + first)));
        assert_eq!(s.next(t0 + first, deadman), Some(Next::Stop));
        // The waits double up to eight times the first.
        let waits: Vec<Duration> = (0..5).map(|_| { s.stop_failed(t0, first); s.retry.unwrap() - t0 }).collect();
        assert_eq!(waits, [first * 2, first * 4, first * 8, first * 8, first * 8]);
        // The page asking for the same move again does not send it before the stop: it waits behind it, and the stop stays owed.
        s.ask(right, t0 + MS * 100);
        assert_eq!((s.wanted, s.next(t0 + MS * 100, deadman)), (Some(right), None));
        assert_eq!(s.deadline(deadman), Some(t0 + first * 8));
        // A stop that got through, or a new move that was taken, settles it.
        s.settled(None);
        assert_eq!((s.moving, s.retry, s.stops_failed, s.deadline(deadman)), (None, None, 0, None));
    }

    fn stops(b: &crate::live::tests::Bench) -> usize {
        calls(b).iter().filter(|c| c.as_str() == "PTZMoveStop").count()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_that_fails_is_tried_again_until_it_gets_through() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { retry: Duration::from_millis(40), calls: 50, ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        let mut ws = page(at, "").await;
        say(&mut ws, "{\"type\":\"move\",\"pan\":0.3,\"tilt\":0,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        // Three stops are answered with an error that is no refusal: the page hears of it once, the fourth gets through.
        b.fake.set(|s| s.stops_fail = 3);
        say(&mut ws, "{\"type\":\"stop\"}").await;
        let said = heard(&mut ws).await;
        assert!(said["type"] == "error" && said["refused"] == false, "{said}");
        assert_eq!(heard(&mut ws).await, json!({ "type": "stopped", "text": "" }));
        assert_eq!(stops(&b), 4, "{:?}", calls(&b));
        // Stopped is stopped: nothing more goes out, not when the page leaves either.
        drop(ws);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(stops(&b), 4);

        // The page leaves while the camera moves and the stop fails: it is tried again without the page.
        let mut ws = page(at, "").await;
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0.5,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        b.fake.set(|s| s.stops_fail = 2);
        drop(ws);
        b.fake.until("the stop got through after the page left", |s| s.stops_fail == 0 && s.commands.iter().filter(|c| c.starts_with("PTZMoveStop")).count() == 7).await;
        // A fault is an answer: the recording server lets this user do nothing with the camera, and no stop is owed.
        let mut ws = page(at, "").await;
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0.5,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        b.fake.set(|s| s.ptz_fault = Some((40295, 20)));
        say(&mut ws, "{\"type\":\"stop\"}").await;
        assert_eq!(heard(&mut ws).await["refused"], true);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(stops(&b), 8, "{:?}", calls(&b));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_start_that_gets_no_answer_is_followed_by_a_stop() {
        let b = bench(crate::live::Limits::default()).await;
        // The time to answer is used for the token and for every call: 1.5 s, so that a test
        // starved of the CPU still gets its token and its stops answered in time.
        let ptz = Ptz::with(b.live.clone(), Pace { answer: Duration::from_millis(1500), ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        let mut ws = page(at, "").await;
        // The recording server starts the camera and never answers while the test runs.
        b.fake.set(|s| s.late = Some(("PTZMoveStart", Duration::from_secs(120))));
        say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
        let said = heard(&mut ws).await;
        // The start that got no answer, said first: anything else here says why it went otherwise.
        assert!(said["type"] == "error" && said["refused"] == false && said["text"] == "Recorder did not answer in time.", "{said} {:?}", calls(&b));
        // Nobody knows whether it moves: it is told to stop, without the page asking.
        assert_eq!(heard(&mut ws).await, json!({ "type": "stopped", "text": "" }));
        assert_eq!(calls(&b).iter().map(|c| c.split(' ').next().unwrap()).collect::<Vec<_>>(), ["PTZMoveStart", "PTZMoveStop"]);
        // The start may still arrive behind that stop: when its time is over the camera is told once more.
        assert_eq!(heard(&mut ws).await, json!({ "type": "stopped", "text": "" }));
        assert_eq!(calls(&b).iter().map(|c| c.split(' ').next().unwrap()).collect::<Vec<_>>(), ["PTZMoveStart", "PTZMoveStop", "PTZMoveStop"]);
        // The pointer that is still down asks for nothing more; the next gesture is a new try.
        b.fake.set(|s| s.late = None);
        say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
        say(&mut ws, "{\"type\":\"position\"}").await;
        assert_eq!(heard(&mut ws).await["type"], "position");
        assert_eq!(calls(&b).iter().filter(|c| c.starts_with("PTZMoveStart")).count(), 1);
        say(&mut ws, "{\"type\":\"stop\"}").await;
        say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        // A refusal is an answer: no stop follows it.
        say(&mut ws, "{\"type\":\"stop\"}").await;
        assert_eq!(heard(&mut ws).await["type"], "stopped");
        b.fake.set(|s| s.ptz_fault = Some((40295, 20)));
        let before = stops(&b);
        say(&mut ws, "{\"type\":\"move\",\"pan\":1,\"tilt\":0,\"zoom\":0}").await;
        assert_eq!(heard(&mut ws).await["refused"], true);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(stops(&b), before);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_dead_man_stops_the_camera_while_the_rights_check_hangs() {
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { deadman: Duration::from_millis(350), recheck: Duration::from_millis(100), ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        // Milestone never answers whether this user still may move the camera.
        let mut ws = page(at, "hang=1").await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0,\"zoom\":1}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
        let began = std::time::Instant::now();
        let stopped = heard(&mut ws).await;
        assert!(stopped["type"] == "stopped" && stopped["text"].as_str().unwrap().starts_with("Stopped:"), "{stopped}");
        assert!(began.elapsed() < Duration::from_secs(2), "{:?}", began.elapsed());
        assert_eq!(calls(&b).last().unwrap(), "PTZMoveStop");
        // The socket goes on with the last answer: the next move is taken.
        say(&mut ws, "{\"type\":\"move\",\"pan\":0,\"tilt\":0,\"zoom\":-1}").await;
        assert_eq!(heard(&mut ws).await, json!({ "type": "moving" }));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_stop_of_the_service_stops_a_camera_that_moves() {
        use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
        use tokio_tungstenite::tungstenite::Message as Sent;
        let b = bench(crate::live::Limits::default()).await;
        let ptz = Ptz::with(b.live.clone(), Pace { retry: Duration::from_millis(40), ..Pace::default() });
        let (at, _) = served(ptz.clone(), b.recorders.clone()).await;
        let mut moving = page(at, "").await;
        let mut idle = page(at, "who=guard").await;
        say(&mut moving, "{\"type\":\"move\",\"pan\":-0.4,\"tilt\":0,\"zoom\":0}").await;
        assert_eq!(heard(&mut moving).await, json!({ "type": "moving" }));
        // The first stop fails, as it can when everything stops at once.
        b.fake.set(|s| s.stops_fail = 1);
        assert_eq!(ptz.close_all(Duration::from_secs(10)).await, 0, "all sockets ended within the limit");
        assert_eq!(calls(&b)[1..], ["PTZMoveStop", "PTZMoveStop"], "the camera that moved was told to stop, the other one nothing");
        // The moves are in Activity, and the pages are told that the service goes away.
        let moved = b.store.audit_page("PTZ moved", 0, 10).0;
        assert_eq!((moved.len(), moved[0].user.as_str()), (1, "tester"));
        for ws in [&mut moving, &mut idle] {
            let closed = loop {
                match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("the socket is closed") {
                    Some(Ok(Sent::Close(frame))) => break frame.map(|f| f.code),
                    Some(Ok(_)) => {}
                    other => panic!("closed without a word: {other:?}"),
                }
            };
            assert_eq!(closed, Some(CloseCode::Away));
        }
        // A socket that opens after it ends at once.
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut request = format!("ws://{at}/api/ptz/{CAMERA}").into_client_request().unwrap();
        request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
        let (mut late, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        let ended = tokio::time::timeout(Duration::from_secs(5), async { while let Some(Ok(message)) = late.next().await { if message.is_close() { return true } } true }).await;
        assert_eq!(ended, Ok(true));
        assert_eq!(ptz.close_all(Duration::from_secs(5)).await, 0);
    }

    #[test]
    fn the_last_stops_end_before_the_service_gives_up_waiting_for_the_sockets() {
        // Else the line that says the camera may still be moving is never written.
        assert!(Pace::default().last_within < crate::SOCKETS_WAIT);
    }
}
