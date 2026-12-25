//! Recordings for the page: a view of up to sixteen cameras played back in step.
//!
//! One WebSocket per view. Every camera of it ("cell") has its own connection for recordings
//! to its recording server (imageserver.rs, `Client::playback`), and all cells follow one clock.
//! A recording server cannot play: it answers `goto` with one group of pictures. So the clock is
//! kept here: a cell asks for the group that holds the time of the clock and hands out each
//! picture when the clock reaches it. Faster than 4×, backwards and while the timeline is
//! dragged only the key frames are shown. Where no camera of the view has recordings the clock
//! jumps to the next recording.
//!
//! The pictures are fetched with the user's own recorder token (`OwnToken`). The privacy mask
//! of a cell is told before its first picture, as for live pictures (privacy.rs, live.rs).

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::{BufMut, Bytes, BytesMut};
use futures::StreamExt;
use serde_json::{json, Value};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::imageserver::{self, Client, Event, Picture};
use crate::live::{self, Allowed, Browser, Config, Draft, Feed, Live, Noted, Out, Sink};
use crate::privacy::{self, Mask};
use crate::ptz::UserToken;
use crate::recorders::OwnToken;

// ---------- limits and timing

/// How much is served at once.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Views of recordings open at once, of everyone (settings key `archiveMaxSessions`).
    pub max_sessions: usize,
    /// Views of recordings one user has open at once (settings key `archiveMaxPerUser`).
    pub max_per_user: usize,
    /// Cameras one view plays at once: each is a connection to a recording server (settings
    /// key `archiveMaxCells`, 1 to 64).
    pub max_cells: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { max_sessions: 16, max_per_user: 4, max_cells: 16 }
    }
}

/// How long things wait. One place, so the tests can hurry.
#[derive(Debug, Clone)]
pub struct Pace {
    /// A view that plays and was not touched for this long is paused.
    pub idle: Duration,
    /// The last picture of a recording stands for this long; after it the camera has no recording.
    pub gap_ms: i64,
    /// A recording server may say nothing for this long after `goto`, and between the pictures of its answer.
    pub answer: Duration,
    /// At the end of the recordings a playing view looks for new ones this often.
    pub edge: Duration,
    /// Whether all cameras are in a gap is looked at this often.
    pub watch: Duration,
    /// The browser is told the time of the clock this often while it runs.
    pub tell: Duration,
    /// Key frames only: at most one this often per camera.
    pub keys: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { idle: Duration::from_secs(600), gap_ms: 2000, answer: Duration::from_secs(5), edge: Duration::from_secs(1), watch: Duration::from_millis(200), tell: Duration::from_secs(1), keys: Duration::from_millis(125) }
    }
}

/// The speeds a view can play at, forwards and backwards.
pub const SPEEDS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

const NO_LONGER: &str = "The view has ended: you are signed out, or Milestone no longer allows you to play back one of its cameras.";
const BLANK: &str = "No recording at this time";
const LOCKED: &str = "Your role in Milestone does not allow you to play this time.";

// ---------- the clock

/// The time all cells of a view show. While it plays, the time runs from `media_ms` at `at`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clock {
    pub media_ms: i64,
    pub at: Instant,
    /// Negative plays backwards.
    pub speed: f64,
    pub playing: bool,
    /// Standing still: the exact picture. Without it only the key frame before the time is
    /// shown, for dragging along the timeline.
    pub exact: bool,
    /// Counts every change: what was fetched for an earlier one is of no use any more.
    pub epoch: u64,
    /// Counts what the user asked for (another time, play, pause, a step): a cell that waits to dial again does so now.
    pub asked: u64,
}

impl Clock {
    pub fn at(media_ms: i64, now: Instant) -> Clock {
        Clock { media_ms, at: now, speed: 1.0, playing: false, exact: true, epoch: 1, asked: 0 }
    }

    pub fn now(&self, at: Instant) -> i64 {
        if !self.playing {
            return self.media_ms;
        }
        self.media_ms + (at.saturating_duration_since(self.at).as_secs_f64() * 1000.0 * self.speed).round() as i64
    }

    /// When the clock reaches a time. None while it stands; at once for a time it has passed.
    pub fn when(&self, media_ms: i64) -> Option<Instant> {
        if !self.playing {
            return None;
        }
        let ahead = (media_ms - self.media_ms) as f64 / self.speed;
        Some(if ahead <= 0.0 { self.at } else { self.at + Duration::from_secs_f64(ahead / 1000.0) })
    }

    pub fn forward(&self) -> bool {
        self.speed > 0.0
    }

    /// Only the key frame of each group is shown: faster than 4×, backwards, and while dragging.
    pub fn keys_only(&self) -> bool {
        if self.playing { self.speed > 4.0 || self.speed < 0.0 } else { !self.exact }
    }

    fn changed(&self, now: Instant, change: impl FnOnce(&mut Clock)) -> Clock {
        let mut next = Clock { media_ms: self.now(now), at: now, epoch: self.epoch + 1, ..*self };
        change(&mut next);
        next
    }

    fn json(&self, now: Instant, note: Option<&str>) -> String {
        json!({ "type": "clock", "time": self.now(now), "speed": self.speed, "playing": self.playing, "epoch": self.epoch, "note": note }).to_string()
    }
}

// ---------- a group of pictures and what of it goes out

/// One picture as it goes to the browser.
#[derive(Debug, Clone)]
pub struct Shot {
    pub time: i64,
    pub key: bool,
    pub kind: u8,
    pub generation: u32,
    pub data: Bytes,
}

/// What a recording server answered: the pictures from a key frame to before the next, and
/// where the groups before and after begin (equal to `current` where the recordings end).
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub prev: i64,
    pub current: i64,
    pub next: i64,
    pub shots: Vec<Shot>,
}

impl Group {
    fn first(&self) -> i64 {
        self.shots.first().map_or(self.current, |s| s.time)
    }

    fn last(&self) -> i64 {
        self.shots.last().map_or(self.current, |s| s.time)
    }

    /// Nothing recorded after this group (yet).
    pub fn at_end(&self) -> bool {
        self.next <= self.current
    }

    pub fn at_begin(&self) -> bool {
        self.prev >= self.current
    }

    /// Until when the last picture stands for what was recorded: the start of the next group
    /// when that follows closely, else `gap` after it.
    pub fn until(&self, gap: i64) -> i64 {
        if !self.at_end() && self.next - self.last() <= gap { self.next } else { self.last() + gap }
    }

    /// Whether this is the group `goto` would answer for the time.
    pub fn holds(&self, time: i64) -> bool {
        !self.shots.is_empty() && (time >= self.first() || self.at_begin()) && (time < self.next || self.at_end())
    }

    /// The newest picture that is not after the time.
    pub fn index(&self, time: i64) -> Option<usize> {
        self.shots.iter().rposition(|s| s.time <= time)
    }
}

/// What a cell does to show a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// What is shown is right.
    Nothing,
    /// The camera has no recording at this time.
    Blank,
    /// These pictures of the group, in order; all but the last only feed the decoder.
    Send(RangeInclusive<usize>),
}

/// `sent` is the last picture of this group the browser's decoder was given, when what it was
/// given since the key frame has no hole.
pub fn plan(group: &Group, sent: Option<usize>, time: i64, keys_only: bool, gap: i64) -> Plan {
    let Some(index) = group.index(time) else { return Plan::Blank };
    if time > group.until(gap) {
        return Plan::Blank;
    }
    if keys_only {
        return if sent.is_some() { Plan::Nothing } else { Plan::Send(0..=0) };
    }
    match sent {
        Some(s) if index == s => Plan::Nothing,
        Some(s) if index > s => Plan::Send(s + 1..=index),
        _ => Plan::Send(0..=index),
    }
}

/// The time of the clock at which a cell has the next thing to do while the clock runs: the
/// next picture, the next group, or the end of what the last picture stands for. None: nothing
/// more in this direction.
pub fn due(group: &Group, time: i64, forward: bool, keys_only: bool, gap: i64) -> Option<i64> {
    if forward {
        let next_picture = if keys_only { None } else { group.shots.iter().map(|s| s.time).find(|t| *t > time) };
        let blank = (time <= group.until(gap) && (group.at_end() || group.until(gap) < group.next)).then(|| group.until(gap) + 1);
        return next_picture.or(blank).or((!group.at_end()).then_some(group.next));
    }
    if time > group.until(gap) {
        return Some(group.until(gap));
    }
    // Before the first picture of all there is nothing: the cell says so when the clock gets there.
    (time >= group.first()).then(|| group.first() - 1)
}

/// What a cell says of itself, for the steps and for jumping over gaps.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Report {
    /// The change of the clock this is about.
    pub epoch: u64,
    /// Has no part in the clock: not allowed, no recordings at all, no connection.
    pub out: bool,
    /// Has a recording at the time of the clock.
    pub covered: bool,
    /// The picture before and after the one at the time of the clock.
    pub before: Option<i64>,
    pub after: Option<i64>,
    /// Where its recordings go on after the time, and where they ended before it.
    pub ahead: Option<i64>,
    pub behind: Option<i64>,
}

pub fn report(group: &Group, time: i64, gap: i64, epoch: u64) -> Report {
    let index = group.index(time);
    let covered = index.is_some() && time <= group.until(gap);
    let after = match index {
        Some(i) => group.shots.get(i + 1).map(|s| s.time).or((!group.at_end()).then_some(group.next)),
        None => group.shots.first().map(|s| s.time),
    };
    let before = match index {
        Some(0) => (!group.at_begin()).then(|| group.first() - 1),
        Some(i) => Some(group.shots[i - 1].time),
        None => None,
    };
    let ahead = if index.is_none() { group.shots.first().map(|s| s.time) } else { (!group.at_end()).then_some(group.next) };
    Report { epoch, out: false, covered, before, after, ahead, behind: index.map(|_| group.last()) }
}

/// Whether the clock of a playing view jumps.
#[derive(Debug, PartialEq)]
pub enum Skip {
    Stay,
    /// No camera has a recording now: on to where the first one has.
    To(i64),
    /// No camera has anything further in this direction.
    Ended,
}

pub fn skip(reports: &[Report], clock: &Clock, now: i64) -> Skip {
    let active: Vec<&Report> = reports.iter().filter(|r| !r.out).collect();
    if !clock.playing || active.is_empty() || active.iter().any(|r| r.epoch != clock.epoch || r.covered) {
        return Skip::Stay;
    }
    let to = if clock.forward() { active.iter().filter_map(|r| r.ahead).filter(|t| *t > now).min() } else { active.iter().filter_map(|r| r.behind).filter(|t| *t < now).max() };
    to.map_or(Skip::Ended, Skip::To)
}

// ---------- what the browser says

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmd {
    Seek { time: i64, exact: bool },
    Play { speed: f64 },
    Pause,
    /// One picture on or back, by the camera of this cell.
    Step { forward: bool, cell: usize },
    /// A cell whose video the browser cannot play asks for pictures.
    Mode { cell: usize, jpeg: bool },
}

pub fn command(text: &str) -> Option<Cmd> {
    let m: Value = serde_json::from_str(text).ok()?;
    let cell = || m["cell"].as_u64().map(|c| c as usize);
    match m["type"].as_str()? {
        "seek" => Some(Cmd::Seek { time: m["time"].as_f64().filter(|t| t.is_finite() && *t >= 0.0 && *t < 1e14)? as i64, exact: m["exact"].as_bool().unwrap_or(true) }),
        "play" => m["speed"].as_f64().filter(|s| SPEEDS.contains(&s.abs())).map(|speed| Cmd::Play { speed }),
        "pause" => Some(Cmd::Pause),
        "step" => Some(Cmd::Step { forward: m["dir"].as_i64()? > 0, cell: cell()? }),
        "mode" => Some(Cmd::Mode { cell: cell()?, jpeg: m["want"].as_str()? == "jpeg" }),
        _ => None,
    }
}

/// The clock after a command; None when the command changes nothing of it.
pub fn apply(clock: &Clock, cmd: Cmd, reports: &[Report], now: Instant) -> Option<Clock> {
    match cmd {
        Cmd::Seek { time, exact } => Some(clock.changed(now, |c| (c.media_ms, c.exact) = (time, exact || c.playing))),
        Cmd::Play { speed } => Some(clock.changed(now, |c| (c.speed, c.playing, c.exact) = (speed, true, true))),
        Cmd::Pause => Some(clock.changed(now, |c| (c.playing, c.exact) = (false, true))),
        Cmd::Step { forward, cell } => {
            let r = reports.get(cell).filter(|r| !r.out && r.epoch == clock.epoch)?;
            let to = if forward { r.after } else { r.before }?;
            Some(clock.changed(now, |c| (c.media_ms, c.playing, c.exact) = (to, false, true)))
        }
        Cmd::Mode { .. } => None,
    }
}

// ---------- the pictures of one answer

/// A picture for the browser: 16 bytes (kind; flags: 1 key frame, 2 only for the decoder; the
/// cell; the generation; the time in milliseconds; big-endian), then the picture.
pub fn wire(shot: &Shot, hidden: bool, cell: u16) -> Bytes {
    let mut out = BytesMut::with_capacity(16 + shot.data.len());
    out.put_u8(shot.kind);
    out.put_u8(shot.key as u8 | (hidden as u8) << 1);
    out.put_u16(cell);
    out.put_u32(shot.generation);
    out.put_u64(shot.time.max(0) as u64);
    out.put_slice(&shot.data);
    out.freeze()
}

/// Takes what `Feed` makes of an answer: pictures with the decoder set-up they belong to.
struct Collector<'a> {
    pictures_only: bool,
    generation: &'a mut u32,
    configs: &'a mut Vec<Arc<Config>>,
    out: &'a mut Vec<Shot>,
}

impl Sink for &mut Collector<'_> {
    fn pictures_only(&self) -> bool {
        self.pictures_only
    }

    fn picture(&mut self, draft: Option<Draft>, kind: u8, key: bool, timestamp_ms: u64, parts: &[&[u8]]) {
        if let Some(draft) = draft {
            *self.generation = live::next_generation();
            self.configs.push(Arc::new(Config { codec: draft.codec, kind: draft.kind, width: draft.width, height: draft.height, description: draft.description, generation: *self.generation }));
        }
        self.out.push(Shot { time: timestamp_ms as i64, key, kind, generation: *self.generation, data: parts.concat().into() });
    }
}

// ---------- one cell

/// What a cell and its view share.
struct Shared {
    reports: Mutex<Vec<Report>>,
    /// The earliest and the latest time of which a picture was shown.
    span: Mutex<Option<(i64, i64)>>,
}

struct Cell {
    archive: Arc<Archive>,
    /// Of the person who looks (`OwnToken`).
    token: UserToken,
    index: usize,
    camera: String,
    clock: watch::Receiver<Clock>,
    /// One bit per cell that wants pictures instead of video.
    pictures: watch::Receiver<u64>,
    out: mpsc::Sender<Out>,
    shared: Arc<Shared>,
    generation: u32,
    /// The decoder set-ups of the group that is held: a stream can change in the middle of one,
    /// and its first pictures still need the set-up they came with.
    configs: Vec<Arc<Config>>,
    told: u32,
    state: String,
    /// The privacy mask told to the page: nothing before the first.
    mask: Option<Option<Mask>>,
    /// Who looks may lift the liftable areas of a mask.
    may_lift: bool,
    /// Connections that failed one after the other, for the pause before the next (`live::back_off`): none again
    /// once a picture was shown, and when the user asks for something.
    failures: u32,
}

/// How one connection of a cell ended.
enum Ended {
    /// The view is gone.
    Closed,
    /// Pictures instead of video were asked for, or video again.
    Mode,
    /// The camera's video cannot be shown: pictures from now on.
    Fallback(String),
    /// Nothing to show: a word and a sentence, and when to look again.
    Problem(&'static str, String, Duration),
    /// The connection failed: a word and a sentence. Dialled again after a pause that grows with each failure.
    Failed(&'static str, String),
}

impl Cell {
    async fn say(&mut self, state: &str, text: &str) -> bool {
        if self.state == state {
            return true;
        }
        self.state = state.to_string();
        self.out.send(Out::Text(json!({ "type": "cell", "cell": self.index, "state": state, "text": text }).to_string())).await.is_ok()
    }

    /// Tells the page the privacy mask of the pictures that follow, when it changed.
    async fn tell_mask(&mut self, mask: Option<Mask>) -> bool {
        if self.mask.as_ref() == Some(&mask) {
            return true;
        }
        let word = privacy::word(mask.as_ref(), self.may_lift, Some(self.index));
        self.mask = Some(mask);
        self.out.send(Out::Text(word)).await.is_ok()
    }

    fn report(&self, report: Report) {
        if let Some(slot) = self.shared.reports.lock().unwrap().get_mut(self.index) {
            *slot = report;
        }
    }

    fn wants_pictures(&self) -> bool {
        *self.pictures.borrow() & (1 << self.index) != 0
    }

    async fn run(mut self) {
        let mut only_pictures: Option<String> = None;
        let mut said = String::new();
        loop {
            let jpeg = only_pictures.is_some() || self.wants_pictures();
            match self.attempt(jpeg).await {
                Ended::Closed => return,
                Ended::Mode => {}
                Ended::Fallback(why) => {
                    crate::warn!("archive: {}: {why}", self.camera);
                    only_pictures = Some(why);
                }
                ended @ (Ended::Problem(..) | Ended::Failed(..)) => {
                    let (state, text, wait) = match ended {
                        Ended::Failed(state, text) => {
                            self.failures = self.failures.saturating_add(1);
                            (state, text, live::back_off(&self.archive.live.pace.steps, self.failures))
                        }
                        Ended::Problem(state, text, wait) => (state, text, wait),
                        _ => continue,
                    };
                    self.report(Report { out: true, ..Report::default() });
                    // Looked at again every few seconds: written down when it changes, or after it had worked.
                    let plain = crate::log::without_numbers(&text);
                    if said != plain || matches!(self.state.as_str(), "ok" | "blank" | "locked") {
                        crate::warn!("archive camera not shown camera={} state={state} again_in_s={} {}", self.camera, wait.as_secs(), crate::log::kv("said", &text));
                        said = plain;
                    }
                    if !self.say(state, &text).await {
                        return;
                    }
                    let (wanted, bit) = (self.wants_pictures(), 1u64 << self.index);
                    // What the user asks for ends the wait and the count of failures, but not before the first step is
                    // over: dragging along the timeline dials a camera that fails once a second, not at every move.
                    let (asked, soonest) = (self.clock.borrow().asked, Instant::now() + self.archive.live.pace.steps[0]);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = self.out.closed() => return,
                        _ = async { let _ = self.pictures.wait_for(|bits| (*bits & bit != 0) != wanted).await; } => {}
                        _ = async {
                            if self.clock.wait_for(|c| c.asked != asked).await.is_err() {
                                std::future::pending::<()>().await;
                            }
                            tokio::time::sleep_until(soonest).await;
                        } => self.failures = 0,
                    }
                }
            }
        }
    }

    /// One connection: opened, and then the clock is followed until something ends it.
    async fn attempt(&mut self, jpeg: bool) -> Ended {
        let archive = self.archive.clone();
        let (live, pace) = (&archive.live, &archive.pace);
        let recheck = live.pace.recheck;
        // A camera with nothing to show says so until there is something: not "connecting" at every look.
        if !matches!(self.state.as_str(), "empty" | "masked") && !self.say("connecting", "Connecting…").await {
            return Ended::Closed;
        }
        let place = match live.place(&self.camera).await {
            Ok(place) => place,
            Err((_, text)) => return Ended::Problem("error", text, recheck),
        };
        // The mask Config REST stores; the recording server says it with the camera's own video,
        // as JPEG this is all there is (privacy.rs).
        let mut stored = live.stored(&self.camera).await;
        let masked = |why: String| if why == privacy::NOT_KNOWN { Ended::Problem("error", why, recheck) } else { Ended::Problem("masked", why, live.pace.masked) };
        if jpeg {
            match privacy::settle(None, &stored.read) {
                Ok(mask) => {
                    if !self.tell_mask(mask).await {
                        return Ended::Closed;
                    }
                }
                Err(why) => return masked(why),
            }
        }
        // The last header of the recording server in this connection: a mask read again is settled with it.
        let mut header_seen: Option<privacy::Read> = None;
        let r = &place.recorder;
        let mut own = match OwnToken::get(&self.token).await {
            Ok(own) => own,
            Err(text) => return Ended::Problem("error", text, recheck),
        };
        let (addresses, _) = match live.recorders.addresses(r).await {
            Ok(found) => found,
            Err(text) => {
                live.forget(&self.camera);
                return Ended::Problem("error", text, recheck);
            }
        };
        let io = match imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await {
            Ok(io) => io,
            Err(e) => {
                live.forget(&self.camera);
                return Ended::Problem("error", crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why), recheck);
            }
        };
        let mut client = Client::playback(io, &self.camera, if jpeg { Picture::Jpeg { width: 1280, height: 1280 } } else { Picture::Raw });
        match tokio::time::timeout(live.pace.dial, client.connect(&own.token)).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(reason))) => {
                if live::token_trouble(&reason) {
                    own.refused().await;
                }
                return Ended::Problem("error", format!("{} refused the camera: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.')), recheck);
            }
            // What a recording server does for a camera that is disabled or that it does not know.
            Ok(Err(_)) => return Ended::Problem("empty", "The recording server has no recordings of this camera to show: the camera is disabled, or it closed the connection.".into(), recheck),
            Err(_) => return Ended::Problem("error", format!("{} did not answer the request for recordings.", r.name), recheck),
        }

        let mut feed = Feed::default();
        let mut group: Option<Group> = None;
        let mut sent: Option<usize> = None;
        // At the end of the recordings: look again for what was recorded since.
        let mut stale = false;
        let mut shown_at = Instant::now();
        // The change of the clock the browser was last told nothing follows of.
        let mut kept = 0u64;
        loop {
            let clock = *self.clock.borrow_and_update();
            let time = clock.now(Instant::now());
            if stale || group.as_ref().is_none_or(|g| !g.holds(time)) {
                stale = false;
                let id = match client.goto(time.max(0) as u64).await {
                    Ok(id) => id,
                    Err(why) => return Ended::Failed("error", why),
                };
                let answer = tokio::select! {
                    answer = client.group(id, pace.answer) => answer,
                    // A newer time: the answer to this one is not waited for.
                    changed = self.clock.changed() => if changed.is_ok() { continue } else { return Ended::Closed },
                    _ = self.out.closed() => return Ended::Closed,
                };
                let answer = match answer {
                    Ok(Some(answer)) => answer,
                    // Nothing came at all: what a recording server says of a time without recordings.
                    Ok(None) => return Ended::Problem("empty", "This camera has no recordings.".into(), recheck),
                    // Asking again brings the same group: looked at again as seldom as what changes slowly.
                    Err(why) if why == imageserver::too_large() => return Ended::Problem("error", why, recheck),
                    // Also a group that stopped in the middle (`imageserver::SILENT`).
                    Err(why) => return Ended::Failed("error", why),
                };
                // Before any picture of the group: its mask. A group without the header keeps the
                // mask told before; the first one without, what Config REST stores.
                // A mask stored anew while the connection lasts (the configuration changed, or a minute passed) is
                // settled with the last header, as at the start; a number is compared for every group.
                let anew = live.stale(&stored) && live.reread(&self.camera, &mut stored).await;
                if jpeg && anew {
                    match privacy::settle(None, &stored.read) {
                        Ok(mask) => {
                            if !self.tell_mask(mask).await {
                                return Ended::Closed;
                            }
                        }
                        Err(why) => return masked(why),
                    }
                }
                if !jpeg {
                    let header = answer.mask.as_deref().map(privacy::from_header);
                    if let Some(Err(why)) = &header {
                        crate::warn!("archive privacy mask not read camera={} {}", self.camera, crate::log::kv("said", why));
                    }
                    if header.is_some() {
                        header_seen.clone_from(&header);
                    }
                    let settled = match (&header, &self.mask) {
                        (None, Some(told)) if !anew => Ok(told.clone()),
                        _ => privacy::settle(header_seen.as_ref(), &stored.read),
                    };
                    match settled {
                        Ok(mask) => {
                            if !self.tell_mask(mask).await {
                                return Ended::Closed;
                            }
                        }
                        Err(why) => return masked(why),
                    }
                }
                if answer.locked {
                    // Every picture is answered like that, one by one: not asked for at the pace of
                    // the video, but again each second while it plays.
                    (group, sent) = (None, None);
                    self.report(Report { epoch: clock.epoch, covered: true, ..Report::default() });
                    if !self.say("locked", LOCKED).await {
                        return Ended::Closed;
                    }
                    let (wanted, bit) = (jpeg, 1u64 << self.index);
                    tokio::select! {
                        _ = async { if clock.playing { tokio::time::sleep(pace.edge).await } else { std::future::pending().await } } => {}
                        changed = self.clock.changed() => if changed.is_err() { return Ended::Closed },
                        _ = self.out.closed() => return Ended::Closed,
                        _ = async { let _ = self.pictures.wait_for(|bits| (*bits & bit != 0) != wanted).await; } => return Ended::Mode,
                        _ = tokio::time::sleep_until(own.due(recheck).into()) => if let Some(fresh) = own.renewed().await {
                            if let Err(why) = client.update_token(&fresh).await {
                                return Ended::Failed("error", why);
                            }
                        },
                    }
                    continue;
                }
                let mut shots = vec![];
                feed.reset();
                let current = self.generation;
                self.configs.retain(|c| c.generation == current);
                for picture in answer.pictures {
                    let mut collector = Collector { pictures_only: jpeg, generation: &mut self.generation, configs: &mut self.configs, out: &mut shots };
                    if let Some(why) = feed.take(&mut collector, picture) {
                        return if jpeg { Ended::Problem("error", why, recheck) } else { Ended::Fallback(why) };
                    }
                }
                let fresh = Group { prev: answer.prev as i64, current: answer.current as i64, next: answer.next as i64, shots };
                // The same group again (asked at the end of the recordings): what was sent of it still counts.
                let same = group.as_ref().is_some_and(|g| g.current == fresh.current && g.shots.len() <= fresh.shots.len() && g.shots.first().map(|s| s.generation) == fresh.shots.first().map(|s| s.generation));
                if !same {
                    sent = None;
                }
                group = Some(fresh);
            }
            let Some(g) = group.as_ref() else { continue };
            if g.shots.is_empty() {
                return Ended::Problem("empty", "This camera has no recordings that can be shown.".into(), recheck);
            }
            match plan(g, sent, time, clock.keys_only(), pace.gap_ms) {
                // A key-frame seek inside the group that is shown brings no picture: the browser is told once,
                // so that who waits for the picture of each seek (a time-lapse) does not wait for this one.
                Plan::Nothing => {
                    if !clock.playing && !clock.exact && kept != clock.epoch {
                        kept = clock.epoch;
                        if self.out.send(Out::Text(json!({ "type": "kept", "cell": self.index, "epoch": clock.epoch }).to_string())).await.is_err() {
                            return Ended::Closed;
                        }
                    }
                }
                Plan::Blank => {
                    if !self.say("blank", BLANK).await {
                        return Ended::Closed;
                    }
                }
                Plan::Send(range) => {
                    let last = *range.end();
                    let mut reached = None;
                    for i in range {
                        let shot = &g.shots[i];
                        if self.told != shot.generation {
                            let Some(config) = self.configs.iter().find(|c| c.generation == shot.generation).cloned() else { break };
                            self.told = config.generation;
                            let mut text: Value = serde_json::from_str(&config.json()).unwrap_or_default();
                            text["cell"] = json!(self.index);
                            if self.out.send(Out::Text(text.to_string())).await.is_err() {
                                return Ended::Closed;
                            }
                        }
                        if self.out.send(Out::Binary(wire(shot, i != last, self.index as u16))).await.is_err() {
                            return Ended::Closed;
                        }
                        reached = Some(i);
                    }
                    // A picture without its decoder set-up was not sent: nothing is claimed for it,
                    // and the decoder starts from the key frame the next time.
                    if reached != Some(last) {
                        sent = None;
                        if self.state != "error" {
                            crate::warn!("archive: a recorded picture has no decoder set-up camera={} generation={}", self.camera, g.shots[last].generation);
                        }
                        if !self.say("error", "This recording cannot be shown here: its video came without what a decoder needs.").await {
                            return Ended::Closed;
                        }
                    } else {
                        sent = Some(last);
                        self.failures = 0;
                        shown_at = Instant::now();
                        let at = g.shots[last].time;
                        {
                            let mut span = self.shared.span.lock().unwrap();
                            *span = Some(span.map_or((at, at), |(from, to)| (from.min(at), to.max(at))));
                        }
                        if !self.say("ok", "").await {
                            return Ended::Closed;
                        }
                    }
                }
            }
            self.report(report(g, time, pace.gap_ms, clock.epoch));

            // Until the clock reaches the next picture, or something else happens.
            let at_edge = clock.playing && clock.forward() && g.at_end();
            let wake = match due(g, time, clock.forward(), clock.keys_only(), pace.gap_ms).and_then(|media| clock.when(media)) {
                Some(at) if clock.keys_only() => Some(at.max(shown_at + pace.keys)),
                Some(at) => Some(at),
                None if at_edge => Some(Instant::now() + pace.edge),
                None => None,
            };
            let (wanted, bit) = (jpeg, 1u64 << self.index);
            tokio::select! {
                _ = async { match wake { Some(at) => tokio::time::sleep_until(at).await, None => std::future::pending().await } } => stale = at_edge && due(g, time, true, clock.keys_only(), pace.gap_ms).is_none(),
                changed = self.clock.changed() => if changed.is_err() { return Ended::Closed },
                _ = self.out.closed() => return Ended::Closed,
                _ = async { let _ = self.pictures.wait_for(|bits| (*bits & bit != 0) != wanted).await; } => return Ended::Mode,
                event = client.next() => match event {
                    Event::Closed(why) => return Ended::Failed("connecting", format!("{}. Connecting again…", why.trim_end_matches('.'))),
                    Event::Reply { connected: Some(false), reason, .. } => {
                        own.refused().await;
                        return Ended::Failed("error", format!("{} did not take the renewed token: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.')));
                    }
                    _ => {}
                },
                // Looked for here and not beside the pictures: each of them would break the question off.
                _ = tokio::time::sleep_until(own.due(recheck).into()) => if let Some(fresh) = own.renewed().await {
                    if let Err(why) = client.update_token(&fresh).await {
                        return Ended::Failed("error", why);
                    }
                },
            }
        }
    }
}

// ---------- all views

/// The views of recordings that are open, and what they need to reach a recording server.
pub struct Archive {
    pub(crate) live: Arc<Live>,
    pub limits: Limits,
    pace: Pace,
    /// Who has which view open.
    sessions: Mutex<HashMap<u64, String>>,
    number: AtomicU64,
    /// Whose looking at which camera's recordings Activity already has.
    noted: Noted,
    sockets: live::Sockets,
}

/// One open view. Dropping it frees its place.
struct Seat {
    archive: Arc<Archive>,
    id: u64,
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.archive.sessions.lock().unwrap().remove(&self.id);
    }
}

impl Archive {
    pub fn new(live: Arc<Live>) -> Arc<Archive> {
        let number = |key: &str, default: usize| live.store.setting(key).and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| (1..=64).contains(n)).unwrap_or(default);
        let most = Limits::default();
        let limits = Limits { max_sessions: number("archiveMaxSessions", most.max_sessions), max_per_user: number("archiveMaxPerUser", most.max_per_user), max_cells: number("archiveMaxCells", most.max_cells) };
        Archive::with(live, limits, Pace::default())
    }

    pub(crate) fn with(live: Arc<Live>, limits: Limits, pace: Pace) -> Arc<Archive> {
        Arc::new(Archive { live, limits, pace, sessions: Mutex::new(HashMap::new()), number: AtomicU64::new(0), noted: Mutex::new(HashMap::new()), sockets: live::Sockets::default() })
    }

    /// A place for one more view of this user, or the sentence why there is none.
    fn seat(self: &Arc<Self>, who: &str) -> Result<Seat, String> {
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.values().filter(|user| user.eq_ignore_ascii_case(who)).count() >= self.limits.max_per_user {
            return Err(format!("You have {} views of recordings open already. Close one of them (another tab or window) to open this one.", self.limits.max_per_user));
        }
        if sessions.len() >= self.limits.max_sessions {
            return Err(format!("At most {} views of recordings can be open at once, and that many are. Try again when one of them was closed.", self.limits.max_sessions));
        }
        let id = self.number.fetch_add(1, Ordering::Relaxed);
        sessions.insert(id, who.to_string());
        Ok(Seat { archive: self.clone(), id })
    }

    /// For the stop of the service: every view of recordings ends as it does when its browser
    /// leaves (its line in the log, "Archive viewed" in Activity), within `limit`. Answers how
    /// many are left.
    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("archive", limit, None).await
    }

    /// How many views of recordings are open.
    pub fn open(&self) -> usize {
        self.sessions.lock().unwrap().len()
    }
}

/// One camera of a view: its id, and whether who asks may play back its recordings.
pub struct Asked {
    pub camera: String,
    pub allowed: bool,
    /// May lift the liftable areas of its privacy mask, as known at the opening.
    pub lift: bool,
}

/// `GET /api/archive?cameras=id,id,…&time=ms`, for a signed-in user: the WebSocket with the
/// recordings of these cameras in step. `allowed` is asked now and then while it is open.
#[allow(clippy::too_many_arguments)] // all of one view
/// `lift` asks Milestone whether the user may lift the privacy masks of a camera, before a lift is granted.
pub fn upgrade(archive: Arc<Archive>, who: String, token: UserToken, cameras: Vec<Asked>, time_ms: i64, reason: Option<String>, headers: &HeaderMap, secure: bool, allowed: Allowed, lift: privacy::MayLift, ws: WebSocketUpgrade) -> Response {
    let fail = |status: StatusCode, sentence: String| (status, Json(json!({ "error": sentence }))).into_response();
    if !crate::api::same_origin(headers, None, secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service".into());
    }
    if cameras.is_empty() || cameras.len() > archive.limits.max_cells {
        return fail(StatusCode::BAD_REQUEST, format!("Recordings are played for 1 to {} cameras at once", archive.limits.max_cells));
    }
    if cameras.iter().any(|c| uuid::Uuid::parse_str(&c.camera).is_err()) {
        return fail(StatusCode::BAD_REQUEST, "This is not the id of a camera".into());
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| crate::log::with(rid, serve(archive, socket, who, token, cameras, time_ms, reason, allowed, lift)))
}

/// The close code of a view that is refused because a reason was not given: the page asks for
/// one and opens the view again with it.
pub const REASON_OWED: u16 = 4001;

/// A view of recordings that is refused until a reason is given. The socket is taken and closed
/// with a `session` word that says so (`state: "reason"`) and the code `REASON_OWED`: a browser
/// is told nothing of a refused upgrade (it sees 1006, which a page takes for a connection that
/// broke and tries again for ever), so the refusal comes through the socket.
pub fn refuse_without_reason(who: String, sentence: &'static str, headers: &HeaderMap, secure: bool, ws: WebSocketUpgrade) -> Response {
    if !crate::api::same_origin(headers, None, secure) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "This request did not come from the page of this service" }))).into_response();
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |mut socket| {
        crate::log::with(rid, async move {
            crate::info!("archive socket refused: no reason given {}", crate::log::kv("user", &who));
            let word = json!({ "type": "session", "state": "reason", "text": sentence }).to_string();
            let close = Message::Close(Some(axum::extract::ws::CloseFrame { code: REASON_OWED, reason: "reason".into() }));
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                if socket.send(Message::Text(word.into())).await.is_ok() {
                    let _ = socket.send(close).await;
                }
            })
            .await;
        })
    })
}

use crate::models::moment as local;

#[allow(clippy::too_many_arguments)] // the same
async fn serve(archive: Arc<Archive>, socket: WebSocket, who: String, token: UserToken, cameras: Vec<Asked>, time_ms: i64, given: Option<String>, allowed: Allowed, lift: privacy::MayLift) {
    let (sink, mut source) = socket.split();
    let pace = archive.pace.clone();
    let mut page = Browser::new(sink, archive.live.pace.send);
    // What the browser asked for, and why the socket ended, for the line at its end.
    let mut commands = 0u32;
    let mut reason = "";
    let mut door = archive.sockets.enter();
    let rid = crate::log::rid();
    let seat = match archive.seat(&who) {
        Ok(seat) => seat,
        Err(sentence) => {
            crate::warn!("archive socket refused {} {}", crate::log::kv("user", &who), crate::log::kv("said", &sentence));
            page.say(json!({ "type": "session", "state": "limit", "text": sentence }).to_string()).await;
            page.close(None, &mut source).await;
            return;
        }
    };
    let began = std::time::Instant::now();
    let ids: Vec<String> = cameras.iter().filter(|c| c.allowed).map(|c| c.camera.clone()).collect();
    crate::info!("archive socket open cells={} allowed={} cameras={} at={} {}", cameras.len(), ids.len(), ids.join(","), chrono::DateTime::from_timestamp_millis(time_ms).map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_default(), crate::log::kv("user", &who));
    // The names are asked for on the side; the pictures do not wait for the activity log.
    let naming = {
        let (archive, who, ids) = (archive.clone(), who.clone(), ids.clone());
        crate::log::spawn(async move {
            let mut names = vec![];
            for id in &ids {
                let name = archive.live.name(id).await;
                if live::note_watching(&archive.noted, &who, id, std::time::Instant::now()) && given.is_none() {
                    archive.live.store.audit(&who, "Archive opened", &name, true);
                }
                names.push(name);
            }
            // A reason was given: one entry with every camera and the reason, unless the same cameras were opened with the same reason in the last ten minutes (a socket that connects again).
            if let Some(reason) = given.filter(|r| live::note_watching(&archive.noted, &who, &format!("reason {} {r}", ids.join(",")), std::time::Instant::now())) {
                archive.live.store.audit(&who, "Archive opened", &format!("{}{}", names.join(", "), crate::api::reasons::because(&reason)), true);
            }
            names
        })
    };

    let (clock_tx, clock_rx) = watch::channel(Clock::at(time_ms, Instant::now()));
    let (pictures_tx, pictures_rx) = watch::channel(0u64);
    let (out_tx, mut out_rx) = mpsc::channel::<Out>(32);
    let shared = Arc::new(Shared { reports: Mutex::new(cameras.iter().map(|c| Report { out: !c.allowed, ..Report::default() }).collect()), span: Mutex::new(None) });
    let mut cells = tokio::task::JoinSet::new();
    let mut open = page.say(json!({ "type": "session", "state": "ok", "cells": cameras.len() }).to_string()).await;
    for (index, asked) in cameras.iter().enumerate() {
        if !asked.allowed {
            open = open && page.say(json!({ "type": "cell", "cell": index, "state": "denied", "text": crate::api::NO_PLAYBACK }).to_string()).await;
            continue;
        }
        // What a cell writes to the log carries the id of the request that opened the view.
        cells.spawn(crate::log::with(rid.clone(), Cell { archive: archive.clone(), token: token.clone(), index, camera: asked.camera.clone(), clock: clock_rx.clone(), pictures: pictures_rx.clone(), out: out_tx.clone(), shared: shared.clone(), generation: 0, configs: vec![], told: 0, state: String::new(), mask: None, may_lift: asked.lift, failures: 0 }.run()));
    }
    drop((out_tx, clock_rx, pictures_rx));
    let clock = clock_tx.borrow().json(Instant::now(), None);
    open = open && page.say(clock).await;

    let ping_every = archive.live.pace.ping;
    let mut ping = tokio::time::interval_at(Instant::now() + ping_every, ping_every);
    let mut check = live::Recheck::new(allowed, ping_every * 3);
    let mut watch = tokio::time::interval(pace.watch);
    watch.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let mut touched = Instant::now();
    let mut told = Instant::now();
    let mut cells_left = true;
    // Lifts of privacy masks: wanted by the page, granted after Milestone said yes, asked again at
    // every ping while they last; the questions on their way.
    let (mut lift_wanted, mut lifted) = (vec![false; cameras.len()], vec![false; cameras.len()]);
    let mut asking = vec![false; cameras.len()];
    let mut lift_ends: Vec<Option<Instant>> = vec![None; cameras.len()];
    let mut lift_again = vec![false; cameras.len()];
    let mut lifts = futures::stream::FuturesUnordered::new();
    // When a lift was last acted on, for all cells of the socket together (`live::lift_taken`).
    let mut last_lift: Option<std::time::Instant> = None;
    let ask_lift = |cell: usize| {
        let asking = lift(cameras[cell].camera.clone());
        async move { (cell, asking.await) }
    };
    while open {
        tokio::select! {
            // With no cell at all the view stays for what it says.
            out = out_rx.recv(), if cells_left => match out {
                Some(out) => open = page.send(out).await,
                None => cells_left = false,
            },
            message = source.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    if let Some(live::LiftAsked { on, cell: Some(cell), again }) = live::lift_asked(text.as_str()) {
                        let cell = cell as usize;
                        if cell < cameras.len() && cameras[cell].allowed && (!on || live::lift_taken(&mut last_lift, archive.live.pace.lift_every, &who, &cameras[cell].camera)) {
                            (lift_wanted[cell], lift_again[cell]) = (on, again);
                            if on && !asking[cell] {
                                asking[cell] = true;
                                lifts.push(ask_lift(cell));
                            } else if !on && std::mem::take(&mut lifted[cell]) {
                                lift_ends[cell] = None;
                                live::note_lift_ended(&who, &cameras[cell].camera, "archive", "put back");
                                open = page.say(privacy::lift_word(false, None, Some(cell))).await;
                            }
                        }
                        continue;
                    }
                    let Some(cmd) = command(text.as_str()) else { continue };
                    touched = heard;
                    commands += 1;
                    if let Cmd::Mode { cell, jpeg } = cmd {
                        if cell < cameras.len() {
                            pictures_tx.send_modify(|bits| *bits = if jpeg { *bits | 1u64 << cell } else { *bits & !(1u64 << cell) });
                        }
                        continue;
                    }
                    let now = Instant::now();
                    let next = { let reports = shared.reports.lock().unwrap(); apply(&clock_tx.borrow(), cmd, &reports, now) };
                    if let Some(next) = next {
                        clock_tx.send_replace(Clock { asked: next.asked + 1, ..next });
                        told = now;
                        open = page.say(next.json(now, None)).await;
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
            _ = watch.tick() => {
                let now = Instant::now();
                let clock = *clock_tx.borrow();
                if !clock.playing {
                    continue;
                }
                let time = clock.now(now);
                let jump = { let reports = shared.reports.lock().unwrap(); skip(&reports, &clock, time) };
                let (next, note) = match jump {
                    _ if touched.elapsed() >= pace.idle => (Some(clock.changed(now, |c| c.playing = false)), Some("Paused: nothing was touched for a while.")),
                    Skip::To(to) => (Some(clock.changed(now, |c| c.media_ms = to)), None),
                    Skip::Ended => (Some(clock.changed(now, |c| c.playing = false)), Some(if clock.forward() { "The recordings end here." } else { "The recordings begin here." })),
                    Skip::Stay => (None, None),
                };
                if let Some(next) = next {
                    clock_tx.send_replace(next);
                    told = now;
                    open = page.say(next.json(now, note)).await;
                } else if told.elapsed() >= pace.tell {
                    told = now;
                    open = page.say(clock.json(now, None)).await;
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > ping_every * 3 {
                    reason = "the browser no longer answers";
                    break;
                }
                check.begin();
                for cell in 0..cameras.len() {
                    if lifted[cell] && !asking[cell] {
                        asking[cell] = true;
                        lifts.push(ask_lift(cell));
                    }
                }
                open = page.ping().await;
            }
            Some((cell, may)) = futures::StreamExt::next(&mut lifts), if !lifts.is_empty() => {
                asking[cell] = false;
                let camera = &cameras[cell].camera;
                if may && lift_wanted[cell] && !lifted[cell] {
                    lifted[cell] = true;
                    lift_ends[cell] = Some(Instant::now() + archive.live.pace.lift);
                    live::note_lift(&archive.live, &archive.noted, &who, camera, "archive", true, lift_again[cell]);
                    open = page.say(privacy::lift_word(true, None, Some(cell))).await;
                } else if !may && (lift_wanted[cell] || lifted[cell]) {
                    if lifted[cell] {
                        live::note_lift_ended(&who, camera, "archive", "no longer allowed");
                    } else {
                        live::note_lift(&archive.live, &archive.noted, &who, camera, "archive", false, lift_again[cell]);
                    }
                    (lift_wanted[cell], lifted[cell], lift_ends[cell]) = (false, false, None);
                    open = page.say(privacy::lift_word(false, Some(privacy::NO_LIFT), Some(cell))).await;
                }
            }
            _ = async { match lift_ends.iter().flatten().min() { Some(at) => tokio::time::sleep_until(*at).await, None => std::future::pending().await } } => {
                let now = Instant::now();
                for cell in 0..cameras.len() {
                    if lift_ends[cell].is_some_and(|at| at <= now) {
                        (lift_wanted[cell], lifted[cell], lift_ends[cell]) = (false, false, None);
                        live::note_lift_ended(&who, &cameras[cell].camera, "archive", "its time is over");
                        open = open && page.say(privacy::lift_word(false, Some(privacy::LIFT_OVER), Some(cell))).await;
                    }
                }
            }
            still = check.answer() => {
                if !still {
                    page.say(json!({ "type": "session", "state": "ended", "text": NO_LONGER }).to_string()).await;
                    reason = "signed out or no longer allowed";
                    break;
                }
            }
            _ = door.stopping() => {
                reason = live::STOPPING;
                break;
            }
        }
    }
    cells.shutdown().await;
    // Its connections are closed: the place is free, however long Milestone takes to say the names.
    drop(seat);
    page.close((reason == live::STOPPING).then_some(live::GOING_AWAY), &mut source).await;
    let names = naming.await.unwrap_or_default();
    let span = *shared.span.lock().unwrap();
    crate::info!("archive socket closed cells={} {} s={} sent={} bytes={} commands={commands} looked_at={} {}", cameras.len(), crate::log::kv("user", &who), began.elapsed().as_secs(), page.sent, page.bytes, span.is_some(), crate::log::kv("reason", if reason.is_empty() { "sending to the browser failed" } else { reason }));
    if let Some((from, to)) = span {
        archive.live.store.audit(&who, "Archive viewed", &format!("{}: recordings from {} to {}, looked at for {}", names.join(", "), local(from), local(to), live::watched(began.elapsed())), true);
    }
    drop(door);
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::SinkExt;
    use crate::live::tests::{bench, fast, CAMERA};

    fn shot(time: i64, key: bool) -> Shot {
        Shot { time, key, kind: live::VIDEO, generation: 1, data: Bytes::from_static(&[1, 2, 3]) }
    }

    /// A group of five pictures 40 ms apart from `start`.
    fn group(prev: i64, start: i64, next: i64) -> Group {
        Group { prev, current: start, next, shots: (0..5).map(|i| shot(start + i * 40, i == 0)).collect() }
    }

    #[test]
    fn a_time_is_shown_by_the_pictures_from_the_key_frame_or_from_where_the_decoder_is() {
        let g = group(0, 1000, 2000);
        // Nothing sent yet: from the key frame to the picture at the time.
        assert_eq!(plan(&g, None, 1090, false, 2000), Plan::Send(0..=2));
        assert_eq!(plan(&g, None, 1000, false, 2000), Plan::Send(0..=0));
        // The decoder has the first three: only what follows; the same picture again: nothing; an earlier one: from the key frame.
        assert_eq!(plan(&g, Some(2), 1165, false, 2000), Plan::Send(3..=4));
        assert_eq!(plan(&g, Some(2), 1119, false, 2000), Plan::Nothing);
        assert_eq!(plan(&g, Some(3), 1045, false, 2000), Plan::Send(0..=1));
        // Key frames only: the key frame once.
        assert_eq!(plan(&g, None, 1165, true, 2000), Plan::Send(0..=0));
        assert_eq!(plan(&g, Some(0), 1900, true, 2000), Plan::Nothing);
        // Before the first picture there is nothing, and neither long after the last one.
        assert_eq!(plan(&g, None, 999, false, 2000), Plan::Blank);
        assert_eq!(plan(&group(0, 1000, 9000), Some(4), 3161, false, 2000), Plan::Blank);
        assert_eq!(plan(&group(0, 1000, 9000), Some(4), 3160, false, 2000), Plan::Nothing);
        // The next group follows closely: the last picture stands until it begins.
        assert_eq!((g.until(2000), group(0, 1000, 9000).until(2000), group(0, 1000, 1000).until(2000)), (2000, 3160, 3160));
    }

    #[test]
    fn a_group_holds_the_times_goto_would_answer_with_it() {
        let g = group(500, 1000, 2000);
        assert!(g.holds(1000) && g.holds(1999) && !g.holds(2000) && !g.holds(999));
        // The first group also answers for everything before it, the last for everything after.
        assert!(group(1000, 1000, 2000).holds(5) && group(500, 1000, 1000).holds(99_999));
        assert!(!Group { prev: 1, current: 1, next: 1, shots: vec![] }.holds(1));
        assert_eq!((g.index(999), g.index(1000), g.index(1079), g.index(5000)), (None, Some(0), Some(1), Some(4)));
    }

    #[test]
    fn a_gap_is_seen_and_the_clock_jumps_to_where_the_first_camera_goes_on() {
        let now = Instant::now();
        let playing = Clock { playing: true, ..Clock::at(4000, now) };
        // Camera one is in a gap until 9000, camera two in one until 7000.
        let one = report(&group(0, 1000, 9000), 4000, 2000, 1);
        let two = report(&group(0, 1500, 7000), 4000, 2000, 1);
        assert!(!one.covered && !two.covered && (one.ahead, two.ahead, one.behind) == (Some(9000), Some(7000), Some(1160)));
        assert_eq!(skip(&[one, two], &playing, 4000), Skip::To(7000));
        // One camera with a recording at the time: the clock stays.
        let three = report(&group(0, 3900, 5000), 4000, 2000, 1);
        assert!(three.covered);
        assert_eq!(skip(&[one, two, three], &playing, 4000), Skip::Stay);
        // A report about an earlier change of the clock says nothing yet; a camera that takes no part is left out.
        assert_eq!(skip(&[one, Report { epoch: 0, ..two }], &playing, 4000), Skip::Stay);
        assert_eq!(skip(&[one, Report { out: true, ..Report::default() }], &playing, 4000), Skip::To(9000));
        assert_eq!(skip(&[Report { out: true, ..Report::default() }], &playing, 4000), Skip::Stay);
        // Backwards: to where the recordings ended before the gap; standing still: never.
        let back = Clock { speed: -1.0, ..playing };
        assert_eq!(skip(&[one, two], &back, 4000), Skip::To(1660));
        assert_eq!(skip(&[one, two], &Clock::at(4000, now), 4000), Skip::Stay);
        // Nothing further: the end, and the beginning.
        let last = report(&group(0, 1000, 1000), 9000, 2000, 1);
        assert_eq!(skip(&[last], &playing, 9000), Skip::Ended);
        let before = report(&group(1000, 1000, 2000), 500, 2000, 1);
        assert_eq!((before.covered, before.ahead, before.behind), (false, Some(1000), None));
        assert_eq!((skip(&[before], &back, 500), skip(&[before], &playing, 500)), (Skip::Ended, Skip::To(1000)));
    }

    #[test]
    fn the_pictures_before_and_after_are_known_for_stepping() {
        let g = group(500, 1000, 2000);
        let r = report(&g, 1090, 2000, 7);
        assert_eq!((r.epoch, r.covered, r.before, r.after), (7, true, Some(1040), Some(1120)));
        // At the first picture a step back goes into the group before; at the last a step on into the next.
        assert_eq!((report(&g, 1000, 2000, 1).before, report(&g, 1170, 2000, 1).after), (Some(999), Some(2000)));
        assert_eq!((report(&group(1000, 1000, 1000), 1000, 2000, 1).before, report(&group(1000, 1000, 1000), 1160, 2000, 1).after), (None, None));
        // A step moves the clock to that picture and stops it.
        let now = Instant::now();
        let clock = Clock { epoch: 7, playing: true, ..Clock::at(1090, now) };
        let stepped = apply(&clock, Cmd::Step { forward: true, cell: 0 }, &[r], now).unwrap();
        assert_eq!((stepped.media_ms, stepped.playing, stepped.exact, stepped.epoch), (1120, false, true, 8));
        assert_eq!(apply(&clock, Cmd::Step { forward: false, cell: 0 }, &[r], now).unwrap().media_ms, 1040);
        // Not by a cell that is not there, has no part, or has not caught up with the clock.
        assert!(apply(&clock, Cmd::Step { forward: true, cell: 3 }, &[r], now).is_none());
        assert!(apply(&clock, Cmd::Step { forward: true, cell: 0 }, &[Report { epoch: 6, ..r }], now).is_none());
        assert!(apply(&clock, Cmd::Step { forward: true, cell: 0 }, &[Report { out: true, ..r }], now).is_none());
    }

    #[test]
    fn what_the_browser_says_is_read_and_anything_else_ignored() {
        assert_eq!(command("{\"type\":\"seek\",\"time\":1796911697192}"), Some(Cmd::Seek { time: 1796911697192, exact: true }));
        assert_eq!(command("{\"type\":\"seek\",\"time\":5.6,\"exact\":false}"), Some(Cmd::Seek { time: 5, exact: false }));
        assert_eq!(command("{\"type\":\"play\",\"speed\":-0.25}"), Some(Cmd::Play { speed: -0.25 }));
        assert_eq!(command("{\"type\":\"pause\"}"), Some(Cmd::Pause));
        assert_eq!(command("{\"type\":\"step\",\"dir\":-1,\"cell\":2}"), Some(Cmd::Step { forward: false, cell: 2 }));
        assert_eq!(command("{\"type\":\"mode\",\"cell\":1,\"want\":\"jpeg\"}"), Some(Cmd::Mode { cell: 1, jpeg: true }));
        for nonsense in ["", "play", "{\"type\":\"play\",\"speed\":3}", "{\"type\":\"play\",\"speed\":0}", "{\"type\":\"seek\",\"time\":-1}", "{\"type\":\"seek\",\"time\":1e300}", "{\"type\":\"step\",\"dir\":1}", "{\"type\":\"delete\"}"] {
            assert_eq!(command(nonsense), None, "{nonsense}");
        }
    }

    /// The pictures of two groups go out when a clock that the test moves by hand reaches them.
    #[tokio::test(start_paused = true)]
    async fn pictures_go_out_when_the_stopped_clock_is_moved_to_them() {
        let groups = [group(1000, 1000, 2000), group(1000, 2000, 2000)];
        let start = Instant::now();
        // Plays the clock for `time` and answers what went out: (when in ms since the start, time of the picture).
        let play = |speed: f64, from: i64, time: Duration| {
            let groups = groups.clone();
            async move {
                let began = Instant::now();
                let clock = Clock { speed, playing: true, ..Clock::at(from, began) };
                let (mut at, mut sent, mut out) = (if from < 2000 { 0 } else { 1 }, None, vec![]);
                loop {
                    let now = clock.now(Instant::now());
                    if !groups[at].holds(now) {
                        let Some(other) = groups.iter().position(|g| g.holds(now)) else { break };
                        (at, sent) = (other, None);
                    }
                    if let Plan::Send(range) = plan(&groups[at], sent, now, clock.keys_only(), 2000) {
                        sent = Some(*range.end());
                        out.extend(range.map(|i| (began.elapsed().as_millis() as i64, groups[at].shots[i].time)));
                    }
                    let Some(wake) = due(&groups[at], now, clock.forward(), clock.keys_only(), 2000).and_then(|m| clock.when(m)) else { break };
                    if wake.duration_since(began) > time {
                        break;
                    }
                    tokio::time::sleep_until(wake).await;
                }
                out
            }
        };
        // At 1×: every picture at its own time.
        let out = play(1.0, 1000, Duration::from_millis(1100)).await;
        assert_eq!(out, [(0, 1000), (40, 1040), (80, 1080), (120, 1120), (160, 1160), (1000, 2000), (1040, 2040), (1080, 2080)]);
        // At 2× in half the time, at ¼× in four times the time.
        assert_eq!(play(2.0, 1000, Duration::from_millis(100)).await, [(0, 1000), (20, 1040), (40, 1080), (60, 1120), (80, 1160)]);
        assert_eq!(play(0.25, 1000, Duration::from_millis(330)).await, [(0, 1000), (160, 1040), (320, 1080)]);
        // At 8× only the key frames, each when the clock reaches its group.
        assert_eq!(play(8.0, 1000, Duration::from_millis(500)).await, [(0, 1000), (125, 2000)]);
        // Backwards: the key frame of the group before, when the clock comes down to what it stands for.
        assert_eq!(play(-1.0, 2100, Duration::from_millis(2000)).await, [(0, 2000), (101, 1000)]);
        // The test never waited for real: its clock stood still but for what it was moved.
        assert!(start.elapsed() >= Duration::from_millis(1100));
        // A clock that stands says nothing of when; one that runs gives the instant, and at once for what is past.
        let clock = Clock::at(5000, start);
        assert_eq!((clock.now(start + Duration::from_secs(9)), clock.when(6000)), (5000, None));
        let fast = Clock { playing: true, speed: 4.0, ..clock };
        assert_eq!((fast.now(start + Duration::from_secs(1)), fast.when(9000), fast.when(100)), (9000, Some(start + Duration::from_secs(1)), Some(start)));
        let back = Clock { playing: true, speed: -2.0, ..clock };
        assert_eq!((back.now(start + Duration::from_secs(1)), back.when(3000), back.keys_only()), (3000, Some(start + Duration::from_secs(1)), true));
        assert!(!fast.keys_only() && Clock { speed: 8.0, ..fast }.keys_only() && !clock.keys_only() && Clock { exact: false, ..clock }.keys_only());
    }

    #[test]
    fn a_picture_for_the_browser_names_its_cell_and_whether_it_is_shown() {
        let bytes = wire(&Shot { time: 1796911697192, key: true, kind: live::VIDEO, generation: 9, data: Bytes::from_static(&[7, 8]) }, true, 5);
        assert_eq!(&bytes[..], &[1, 3, 0, 5, 0, 0, 0, 9, 0, 0, 0x01, 0xA2, 0x60, 0x48, 0x8D, 0x28, 7, 8]);
        assert_eq!(wire(&shot(5, false), false, 0)[..4], [1, 0, 0, 0]);
    }

    // ---------- the whole way: a browser, this service, a stand-in recording server

    type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

    async fn message(ws: &mut Socket) -> (Value, Vec<u8>) {
        use tokio_tungstenite::tungstenite::Message as Sent;
        loop {
            match tokio::time::timeout(Duration::from_secs(8), ws.next()).await.expect("nothing came for 8 seconds").expect("closed").unwrap() {
                Sent::Text(text) => return (serde_json::from_str(text.as_str()).unwrap(), vec![]),
                Sent::Binary(bytes) => return (Value::Null, bytes.to_vec()),
                _ => {}
            }
        }
    }

    /// Everything up to the first message that fits; pictures as { "picture": time, "hidden", "key", "cell" }.
    async fn until(ws: &mut Socket, fits: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = vec![];
        loop {
            let (text, picture) = message(ws).await;
            let value = if picture.is_empty() { text } else { json!({ "picture": u64::from_be_bytes(picture[8..16].try_into().unwrap()), "key": picture[1] & 1 == 1, "hidden": picture[1] & 2 == 2, "cell": picture[3], "generation": u32::from_be_bytes(picture[4..8].try_into().unwrap()) }) };
            let done = fits(&value);
            seen.push(value);
            if done {
                return seen;
            }
        }
    }

    fn pictures(seen: &[Value]) -> Vec<(u64, bool)> {
        seen.iter().filter(|v| v["picture"].is_u64()).map(|v| (v["picture"].as_u64().unwrap(), v["hidden"].as_bool().unwrap())).collect()
    }

    async fn served(archive: Arc<Archive>, allowed: bool) -> std::net::SocketAddr {
        let own = crate::live::tests::own(&archive.live.recorders);
        served_as(archive, allowed, own).await
    }

    async fn served_as(archive: Arc<Archive>, allowed: bool, own: UserToken) -> std::net::SocketAddr {
        use axum::extract::{Query, State as Hub};
        let route = move |Hub(archive): Hub<Arc<Archive>>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade| async move {
            let cameras = q.get("cameras").map(|c| c.split(',').map(|id| Asked { camera: id.to_string(), allowed: allowed || id != CAMERA, lift: q.contains_key("lift") }).collect()).unwrap_or_default();
            // `lift=yes`: may lift privacy masks; `lift=no`: Milestone says no when asked.
            let may = q.get("lift").map(String::as_str) == Some("yes");
            upgrade(archive, q.get("who").cloned().unwrap_or("tester".into()), own.clone(), cameras, q.get("time").and_then(|t| t.parse().ok()).unwrap_or(0), q.get("reason").cloned(), &headers, false, Arc::new(|| Box::pin(async { true })), Arc::new(move |_| Box::pin(async move { may })), ws)
        };
        let app = axum::Router::new().route("/api/archive", axum::routing::get(route)).with_state(archive);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        at
    }

    async fn browser(at: std::net::SocketAddr, query: &str) -> Socket {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let mut request = format!("ws://{at}/api/archive?{query}").into_client_request().unwrap();
        request.headers_mut().insert("Origin", format!("http://{at}").parse().unwrap());
        tokio_tungstenite::connect_async(request).await.unwrap().0
    }

    async fn say(ws: &mut Socket, text: &str) {
        ws.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.unwrap();
    }

    /// Recordings from 10 s to 13.2 s (a group every second), nothing until 60 s, then two more groups.
    const RECORDED: [u64; 6] = [10_000, 11_000, 12_000, 13_000, 60_000, 61_000];

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_view_seeks_steps_plays_and_jumps_over_the_gap() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let pace = Pace { watch: Duration::from_millis(50), tell: Duration::from_millis(200), ..Pace::default() };
        let archive = Archive::with(b.live.clone(), Limits::default(), pace);
        let at = served(archive.clone(), true).await;

        // Refused before any WebSocket: the page of another site, no camera, too many, an id that is none.
        let refused = |query: String, origin: Option<&'static str>| async move {
            use tokio_tungstenite::tungstenite::client::IntoClientRequest;
            let mut request = format!("ws://{at}/api/archive?{query}").into_client_request().unwrap();
            if let Some(origin) = origin {
                request.headers_mut().insert("Origin", origin.parse().unwrap());
            }
            match tokio_tungstenite::connect_async(request).await {
                Err(tokio_tungstenite::tungstenite::Error::Http(response)) => response.status().as_u16(),
                other => panic!("not refused: {:?}", other.map(|_| ())),
            }
        };
        assert_eq!(refused(format!("cameras={CAMERA}"), Some("https://evil.example")).await, 403);
        assert_eq!((refused("cameras=".into(), None).await, refused("cameras=not-a-camera".into(), None).await, refused(format!("cameras={}", [CAMERA; 17].join(",")), None).await), (400, 400, 400));
        assert_eq!(b.fake.get(|s| s.playing), 0);

        // Opened at 11.09 s: the decoder set-up, then the group from its key frame, shown is the picture at the time.
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=11090")).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        assert_eq!(seen[0], json!({ "type": "session", "state": "ok", "cells": 1 }));
        assert_eq!((&seen[1]["type"], &seen[1]["time"], &seen[1]["playing"]), (&json!("clock"), &json!(11090), &json!(false)));
        let config = seen.iter().find(|v| v["type"] == "config").expect("a decoder set-up");
        assert_eq!((&config["cell"], &config["kind"], &config["width"], &config["codec"]), (&json!(0), &json!("h264"), &json!(1280), &json!("avc1.640028")));
        assert_eq!(pictures(&seen), [(11_000, true), (11_040, true), (11_080, false)]);
        assert!(seen.iter().position(|v| v["type"] == "config") < seen.iter().position(|v| v["picture"].is_u64()));
        assert!(b.fake.get(|s| s.connects.len() == 1 && s.connects[0].contains("<multipartdata>yes</multipartdata>") && s.asked == ["goto 11090"] && s.playing == 1));

        // One picture on: only that one goes out. One back: from the key frame again.
        say(&mut ws, "{\"type\":\"step\",\"dir\":1,\"cell\":0}").await;
        let seen = until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        assert_eq!((pictures(&seen), &seen.iter().find(|v| v["type"] == "clock").unwrap()["time"]), (vec![(11_120, false)], &json!(11_120)));
        say(&mut ws, "{\"type\":\"step\",\"dir\":-1,\"cell\":0}").await;
        assert_eq!(pictures(&until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await), [(11_000, true), (11_040, true), (11_080, false)]);
        assert_eq!(b.fake.get(|s| s.asked.len()), 1, "all of it out of the group that was fetched once");

        // Dragging along the timeline shows key frames only; letting go shows the exact picture.
        say(&mut ws, "{\"type\":\"seek\",\"time\":12100,\"exact\":false}").await;
        assert_eq!(pictures(&until(&mut ws, |v| v["picture"].is_u64()).await), [(12_000, false)]);
        say(&mut ws, "{\"type\":\"seek\",\"time\":12100}").await;
        assert_eq!(pictures(&until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await), [(12_040, true), (12_080, false)]);

        // Into the gap: nothing recorded at this time.
        say(&mut ws, "{\"type\":\"seek\",\"time\":30000}").await;
        let seen = until(&mut ws, |v| v["type"] == "cell").await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "cell", "cell": 0, "state": "blank", "text": BLANK }));

        // Playing from just before the gap: the last pictures at their times, then the clock jumps to 60 s and goes on.
        say(&mut ws, "{\"type\":\"seek\",\"time\":13100}").await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        say(&mut ws, "{\"type\":\"play\",\"speed\":4}").await;
        let began = std::time::Instant::now();
        let seen = until(&mut ws, |v| v["picture"] == 60_080).await;
        assert!(pictures(&seen).iter().map(|p| p.0).collect::<Vec<_>>().ends_with(&[13_120, 13_160, 60_000, 60_040, 60_080]), "{:?}", pictures(&seen));
        assert!(seen.iter().any(|v| v["type"] == "cell" && v["state"] == "blank") && seen.iter().any(|v| v["type"] == "clock" && v["time"] == 60_000 && v["playing"] == true));
        // The 2 seconds the last picture stands for pass at 4×: half a second, not the 47 of the gap.
        assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());

        // On to the end of the recordings: the clock stops there and says so.
        let seen = until(&mut ws, |v| v["type"] == "clock" && v["playing"] == false).await;
        assert_eq!(seen.last().unwrap()["note"], "The recordings end here.");
        assert!(pictures(&seen).iter().any(|p| p.0 == 61_160));

        // Backwards at 1×: the key frames, newest first, to the beginning.
        say(&mut ws, "{\"type\":\"seek\",\"time\":12500}").await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        say(&mut ws, "{\"type\":\"play\",\"speed\":-4}").await;
        let seen = until(&mut ws, |v| v["type"] == "clock" && v["playing"] == false).await;
        assert_eq!(pictures(&seen).iter().map(|p| p.0).collect::<Vec<_>>(), [11_000, 10_000]);
        assert_eq!(seen.last().unwrap()["note"], "The recordings begin here.");

        // Closing ends the connection to the recording server and is written down, once, with the span.
        ws.close(None).await.unwrap();
        b.fake.until("the connection for recordings is closed", |s| s.playing == 0).await;
        let started = std::time::Instant::now();
        while b.store.audit_page("Archive viewed", 0, 10).0.is_empty() {
            assert!(started.elapsed() < Duration::from_secs(5));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let viewed = &b.store.audit_page("Archive viewed", 0, 10).0[0];
        assert!(viewed.detail.starts_with("Front door: recordings from ") && viewed.detail.contains(" to ") && viewed.user == "tester", "{}", viewed.detail);
        assert_eq!(b.store.audit_page("Archive opened", 0, 10).0.len(), 1);
        assert_eq!(archive.open(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cells_play_in_step_and_what_may_not_be_shown_is_said_per_cell() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let archive = Archive::with(b.live.clone(), Limits { max_sessions: 2, max_per_user: 1, max_cells: 16 }, Pace::default());
        // The stand-in knows one camera: it is in the view twice, and once more as one that may not be played back.
        let denied = served(archive.clone(), false).await;
        let mut ws = browser(denied, &format!("cameras={CAMERA}&time=10000")).await;
        let seen = until(&mut ws, |v| v["type"] == "clock").await;
        assert_eq!(seen[1], json!({ "type": "cell", "cell": 0, "state": "denied", "text": crate::api::NO_PLAYBACK }));
        assert_eq!(b.fake.get(|s| s.connects.len()), 0, "nothing is fetched for who may not see it");

        // One view per user here: a second is told why not, and another user gets in.
        let mut second = browser(denied, &format!("cameras={CAMERA}")).await;
        let (said, _) = message(&mut second).await;
        assert_eq!((&said["type"], &said["state"]), (&json!("session"), &json!("limit")));
        assert!(said["text"].as_str().unwrap().starts_with("You have 1 views of recordings open already"));
        ws.close(None).await.unwrap();
        let started = std::time::Instant::now();
        while archive.open() > 0 {
            assert!(started.elapsed() < Duration::from_secs(5));
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(b.store.audit_page("Archive", 0, 10).0.is_empty(), "nothing was shown, nothing is written down");

        let at = served(archive.clone(), true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA},{CAMERA}&time=10000")).await;
        let mut shown = [vec![], vec![]];
        while shown.iter().any(|s| s.is_empty()) {
            let seen = until(&mut ws, |v| v["picture"].is_u64()).await;
            let p = seen.last().unwrap();
            shown[p["cell"].as_u64().unwrap() as usize].push(p["picture"].as_u64().unwrap());
        }
        assert_eq!(shown, [vec![10_000], vec![10_000]]);
        b.fake.until("both cells have a connection", |s| s.playing == 2).await;
        // Played: both cells show the same times, each from its own connection.
        say(&mut ws, "{\"type\":\"play\",\"speed\":2}").await;
        let mut times = [vec![], vec![]];
        while times.iter().any(|t| t.len() < 6) {
            let seen = until(&mut ws, |v| v["picture"].is_u64()).await;
            let p = seen.last().unwrap();
            times[p["cell"].as_u64().unwrap() as usize].push(p["picture"].as_u64().unwrap());
        }
        assert_eq!(times[0][..6], [10_040, 10_080, 10_120, 10_160, 11_000, 11_040]);
        assert_eq!(times[0][..6], times[1][..6]);
        // A cell that asks for pictures gets them from a connection of its own kind; the other goes on.
        say(&mut ws, "{\"type\":\"pause\"}").await;
        say(&mut ws, "{\"type\":\"mode\",\"cell\":1,\"want\":\"jpeg\"}").await;
        let seen = until(&mut ws, |v| v["type"] == "config" && v["kind"] == "jpeg").await;
        assert_eq!(seen.last().unwrap()["cell"], 1);
        b.fake.until("the cell has a connection for pictures", |s| s.connects.iter().any(|c| c.contains("<alwaysstdjpeg>yes"))).await;
        ws.close(None).await.unwrap();
        b.fake.until("all connections for recordings are closed", |s| s.playing == 0).await;
        let _ = fast();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_camera_without_recordings_says_so_and_a_masked_one_tells_its_mask_before_its_pictures() {
        let b = bench(crate::live::Limits::default()).await;
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace { answer: Duration::from_millis(300), ..Pace::default() });
        let at = served(archive.clone(), true).await;
        // Nothing recorded: the stand-in says nothing, as a real recording server.
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=5000")).await;
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] != "connecting").await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "cell", "cell": 0, "state": "empty", "text": "This camera has no recordings." }));
        ws.close(None).await.unwrap();
        // A masked camera: its mask before its first picture.
        b.fake.set(|s| (s.recorded, s.mask) = (RECORDED.to_vec(), true));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000&who=other&lift=yes")).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64()).await;
        let mask = seen.iter().find(|v| v["type"] == "mask").expect("the mask before the picture");
        assert_eq!((mask["cell"].as_u64(), mask["mask"]["size"].as_u64(), mask["may"].as_bool()), (Some(0), Some(8), Some(true)));
        // A lift of that cell, granted for its time.
        say(&mut ws, &json!({ "type": "lift", "on": true, "cell": 0 }).to_string()).await;
        let seen = until(&mut ws, |v| v["type"] == "lift").await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "lift", "on": true, "cell": 0 }));
        ws.close(None).await.unwrap();
        // Milestone says no: nothing is lifted.
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000&who=third&lift=no")).await;
        until(&mut ws, |v| v["type"] == "mask").await;
        say(&mut ws, &json!({ "type": "lift", "on": true, "cell": 0 }).to_string()).await;
        let seen = until(&mut ws, |v| v["type"] == "lift").await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "lift", "on": false, "text": privacy::NO_LIFT, "cell": 0 }));
        ws.close(None).await.unwrap();
        // A mask that cannot be read: nothing of the camera is shown.
        b.fake.set(|s| s.bad_header = Some("bm90IGEgbWFzaw=="));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000&who=fourth")).await;
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] != "connecting").await;
        assert_eq!(seen.last().unwrap()["state"], "masked");
        assert_eq!(seen.last().unwrap()["text"], privacy::UNREADABLE);
        assert!(pictures(&seen).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stored_mask_that_changes_while_recordings_play_without_a_header_is_told_before_the_next_group() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| (s.recorded, s.no_header) = (RECORDED.to_vec(), true));
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace { answer: Duration::from_millis(300), ..Pace::default() });
        let at = served(archive.clone(), true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64()).await;
        assert!(seen.iter().any(|v| v["type"] == "mask" && v["mask"].is_null()), "{seen:?}");
        // A mask is stored and the configuration announced as changed: told before the pictures of the next group.
        b.fake.set(|s| s.stored = Some("<mask><methods><solid id=\"0\" removable=\"false\" /></methods><grid size=\"16x16\"><cells><cell x=\"0\" y=\"0\" methodId=\"0\" /></cells></grid></mask>".into()));
        b.live.conn.invalidate();
        say(&mut ws, &json!({ "type": "seek", "time": 12_000 }).to_string()).await;
        let seen = until(&mut ws, |v| v["type"] == "mask" || v["picture"].as_u64().is_some_and(|t| t >= 12_000)).await;
        assert_eq!(seen.last().unwrap()["mask"]["size"], 16, "{seen:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_key_frame_seek_inside_the_group_that_is_shown_says_once_that_no_picture_follows() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        until(&mut ws, |v| v["picture"].is_u64()).await;
        // Into the same group: its key frame is on the screen, so nothing but this word comes.
        say(&mut ws, &json!({ "type": "seek", "time": 10_500, "exact": false }).to_string()).await;
        let seen = until(&mut ws, |v| v["type"] == "kept").await;
        let epoch = seen.iter().find(|v| v["type"] == "clock").map(|v| v["epoch"].clone());
        assert_eq!(seen.last().unwrap(), &json!({ "type": "kept", "cell": 0, "epoch": seen.last().unwrap()["epoch"] }));
        assert!(epoch.is_none_or(|e| e == seen.last().unwrap()["epoch"]), "{seen:?}");
        assert!(seen.iter().all(|v| v["picture"].is_null()), "{seen:?}");
        // Into another group: its picture, and no such word.
        say(&mut ws, &json!({ "type": "seek", "time": 12_000, "exact": false }).to_string()).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64()).await;
        assert!(seen.iter().all(|v| v["type"] != "kept"), "{seen:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_camera_not_shown_while_milestone_does_not_answer_is_written_down_once_not_at_every_second_less() {
        let b = bench(crate::live::Limits::default()).await;
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        (0..5).for_each(|_| crate::milestone::breaker(&b.fake.base).enter().unwrap().leave(Some("no answer")));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        // The sentence counts down: the second one says another number of seconds.
        let first = until(&mut ws, |v| v["type"] == "cell" && v["state"] == "error").await.last().unwrap()["text"].clone();
        assert!(first.as_str().unwrap().starts_with(crate::milestone::NOT_ANSWERING), "{first}");
        until(&mut ws, |v| v["type"] == "cell" && v["state"] == "error" && v["text"] != first).await;
        let lines = crate::log::seen().iter().filter(|l| l.contains("archive camera not shown") && l.contains(crate::milestone::NOT_ANSWERING)).count();
        assert_eq!(lines, 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_whose_stream_changes_in_the_middle_is_shown_before_and_after_the_change() {
        let b = bench(crate::live::Limits::default()).await;
        // The third picture of every group is a key frame of another size.
        b.fake.set(|s| (s.recorded, s.resized_from) = (RECORDED.to_vec(), Some(2)));
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        // Opened after the change: all pictures of the group feed the decoder, each kind after its own set-up.
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10130")).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        let order: Vec<String> = seen.iter().filter_map(|v| if v["type"] == "config" { Some(format!("config {}", v["width"])) } else { v["picture"].as_u64().map(|t| t.to_string()) }).collect();
        assert_eq!(order, ["config 1280", "10000", "10040", "config 640", "10080", "10120"]);
        // Back to before the change: the first set-up again, and the picture that is claimed is really sent.
        say(&mut ws, "{\"type\":\"seek\",\"time\":10050}").await;
        let seen = until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        let order: Vec<String> = seen.iter().filter_map(|v| if v["type"] == "config" { Some(format!("config {}", v["width"])) } else { v["picture"].as_u64().map(|t| t.to_string()) }).collect();
        assert_eq!(order, ["config 1280", "10000", "10040"]);
        assert!(!seen.iter().any(|v| v["type"] == "cell" && v["state"] == "error"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_stop_of_the_service_ends_a_view_with_its_entry_in_activity() {
        use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
        use tokio_tungstenite::tungstenite::Message as Sent;
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=11090&who=stopper")).await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        assert_eq!(archive.close_all(Duration::from_secs(5)).await, 0);
        // What a dropped task would have lost: the entry in Activity and the line in the log.
        let viewed = b.store.audit_page("Archive viewed", 0, 10).0;
        assert!(viewed.len() == 1 && viewed[0].user == "stopper" && viewed[0].detail.starts_with("Front door: recordings from "), "{:?}", viewed.iter().map(|v| &v.detail).collect::<Vec<_>>());
        assert!(crate::log::seen().iter().any(|line| line.contains("archive socket closed") && line.contains("user=stopper") && line.contains("reason=\"the service is stopping\"")));
        assert_eq!((archive.open(), b.fake.get(|s| s.playing)), (0, 0));
        let closed = loop {
            match tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("the socket is closed") {
                Some(Ok(Sent::Close(frame))) => break frame.map(|f| f.code),
                Some(Ok(_)) => {}
                other => panic!("closed without a word: {other:?}"),
            }
        };
        assert_eq!(closed, Some(CloseCode::Away));
    }

    #[tokio::test]
    async fn a_time_the_role_may_not_play_is_said_and_not_shown_as_a_picture() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| (s.recorded, s.locked_before) = (RECORDED.to_vec(), 11_000));
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive, true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] == "locked").await;
        assert!(seen.last().unwrap()["text"].as_str().unwrap().contains("does not allow you to play this time"));
        assert!(!seen.iter().any(|v| v["picture"].is_u64()), "{seen:?}");
        ws.send(tokio_tungstenite::tungstenite::Message::Text(json!({ "type": "seek", "time": 11_000 }).to_string().into())).await.unwrap();
        until(&mut ws, |v| v["type"] == "cell" && v["state"] == "ok").await;
    }

    #[tokio::test]
    async fn recordings_are_played_with_the_token_of_who_plays_them() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served_as(archive, true, Arc::new(|_| Box::pin(async { Ok("TOKEN#of-ann#".to_string()) }))).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        let connects = b.fake.get(|s| s.connects.clone());
        assert!(!connects.is_empty() && connects.iter().all(|c| c.contains("connectiontoken=TOKEN#of-ann#")), "{connects:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cell_that_fails_dials_again_after_a_pause_that_grows_and_from_the_first_step_once_a_picture_was_shown() {
        let b = bench(crate::live::Limits::default()).await;
        let ms = Duration::from_millis;
        let steps = [ms(50), ms(300), ms(600), ms(600), ms(600)];
        let live = crate::live::Live::with(b.live.conn.clone(), b.recorders.clone(), b.store.clone(), crate::live::Limits::default(), crate::live::Pace { steps, ..fast() });
        let archive = Archive::with(live, Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        // The recording server closes the connection at the first three requests.
        b.fake.set(|s| (s.recorded, s.breaks) = (RECORDED.to_vec(), 3));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        let dialled = b.fake.get(|s| s.connected_at.clone());
        assert_eq!(dialled.len(), 4);
        for (i, step) in steps[..3].iter().enumerate() {
            assert!(dialled[i + 1] - dialled[i] >= *step, "pause {i}: {:?}", dialled[i + 1] - dialled[i]);
        }
        // A picture was shown: the next failure waits the first step again, not the fourth.
        b.fake.set(|s| s.breaks = 1);
        let asked = std::time::Instant::now();
        say(&mut ws, &json!({ "type": "seek", "time": 60_000 }).to_string()).await;
        until(&mut ws, |v| v["picture"].as_u64().is_some_and(|t| t >= 60_000)).await;
        let again = b.fake.get(|s| s.connected_at.clone());
        assert_eq!(again.len(), 5);
        assert!(again[4] - asked < steps[1], "{:?}", again[4] - asked);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_over_the_limit_is_not_asked_for_again_at_the_short_steps_but_at_once_when_the_user_asks_for_another_time() {
        let b = bench(crate::live::Limits::default()).await;
        let live = crate::live::Live::with(b.live.conn.clone(), b.recorders.clone(), b.store.clone(), crate::live::Limits::default(), crate::live::Pace { recheck: Duration::from_secs(4), ..fast() });
        let archive = Archive::with(live, Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        b.fake.set(|s| (s.recorded, s.group_pictures) = (RECORDED.to_vec(), imageserver::MAX_GROUP_PICTURES as u64 + 4));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] == "error").await;
        assert_eq!(seen.last().unwrap()["text"], imageserver::too_large());
        // All five short steps would be over by now.
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert_eq!(b.fake.get(|s| s.connects.len()), 1, "the same group is not fetched again and again");
        // Another time, where the group is one that is taken: dialled at once, not after the long wait.
        b.fake.set(|s| s.group_pictures = 5);
        let asked = Instant::now();
        say(&mut ws, &json!({ "type": "seek", "time": 60_000 }).to_string()).await;
        until(&mut ws, |v| v["picture"].as_u64().is_some_and(|t| t >= 60_000)).await;
        assert!(asked.elapsed() < Duration::from_secs(2), "{:?}", asked.elapsed());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_that_takes_long_is_shown_and_one_that_stops_in_the_middle_is_said_as_that_not_as_no_recordings() {
        let b = bench(crate::live::Limits::default()).await;
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace { answer: Duration::from_millis(400), ..Pace::default() });
        let at = served(archive.clone(), true).await;
        // Five pictures, 150 ms apart: the group takes longer than the recording server may say nothing.
        b.fake.set(|s| (s.recorded, s.slowly) = (RECORDED.to_vec(), Some(Duration::from_millis(150))));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        let seen = until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        assert!(!seen.iter().any(|v| v["type"] == "cell" && v["state"] == "empty"), "{seen:?}");
        ws.close(None).await.unwrap();
        // After two pictures nothing more comes.
        b.fake.set(|s| (s.slowly, s.stalls_at) = (None, Some(2)));
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000&who=other")).await;
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] != "connecting").await;
        assert_eq!(seen.last().unwrap(), &json!({ "type": "cell", "cell": 0, "state": "error", "text": imageserver::SILENT }));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cell_whose_renewed_token_is_refused_connects_again() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = RECORDED.to_vec());
        let archive = Archive::with(b.live.clone(), Limits::default(), Pace::default());
        let at = served(archive.clone(), true).await;
        let mut ws = browser(at, &format!("cameras={CAMERA}&time=10000")).await;
        until(&mut ws, |v| v["picture"].is_u64() && v["hidden"] == false).await;
        b.fake.set(|s| s.refuse_update = true);
        let connects = b.fake.get(|s| s.connects.len());
        let token = b.recorders.token.get().await.unwrap();
        b.recorders.token.refused(&token).await.unwrap();
        // Said while the view stands still, not at the next seek as "This camera has no recordings."
        let seen = until(&mut ws, |v| v["type"] == "cell" && v["state"] == "error").await;
        assert!(seen.last().unwrap()["text"].as_str().unwrap().contains("did not take the renewed token"), "{seen:?}");
        until(&mut ws, |v| v["type"] == "cell" && v["state"] == "ok").await;
        assert!(b.fake.get(|s| s.connects.len()) > connects);
    }
}
