//! Metadata search (AGENTS.md 4.5.5, 6.13): the people, vehicles and faces cameras recognised, found in what their
//! metadata devices recorded, for the timeline of the Archive.
//!
//! Milestone has no search of its own for this: its recording servers only keep the packets. So the packets of the time
//! asked for are read, newest first, as metadata.rs does, and all packets of one object become one find. The fields
//! (metatraits.rs) are those of Milestone's public document "Metadata Search integration". Nothing is kept: the finds go to the page, which
//! filters them.
//!
//! `boxes` gives the same objects packet by packet, to be drawn over the picture.
//!
//! To the browser, text: `{"type":"finds","camera":n,"finds":[…]}`, `{"type":"at","camera":n,"time":ms,"whole":ms}` (searched from the
//! end of the time down to there; every find from `whole` on was sent), `{"type":"done","camera":n,"time":ms,"none":…,"said":…,"found":n,"unnamed":n}`
//! (`none`: there is nothing to search of it; `found` is without positions), and
//! `{"type":"session","state":"end"|"ended"|"refused","text":…}` last. From it: `stop` ends the search with what was seen until then. `camera` counts the cameras asked for.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use futures::future::BoxFuture;
use futures::StreamExt;
use roxmltree::Node;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::{timeout, Instant};

use crate::imageserver::{self, Client, Event, Picture};
use crate::live::{self, Allowed, Browser, Live, Out};
use crate::metadata::{self, Seat};
use crate::metatraits::{all, down, likelihood, metres, number, properties, traits, Traits, FACE, KINDS, PERSON, PLACE, VEHICLE};
use crate::milestone::{Milestone, MsError};
use crate::ptz::UserToken;
use crate::recorders::{child, OwnToken};
use crate::sound::{know, known, Known};

/// An object that is not named for this long has gone: the same number after it is another one.
const GAP_MS: i64 = 10_000;
/// Cameras of one search read at once, and connections of all searches together.
const AT_ONCE: usize = 4;
static LINES: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(16));
/// A search ends after this, and waits this long for one answer of a recording server.
const WITHIN: Duration = Duration::from_secs(600);
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// A connection that breaks is opened again this often for one device.
const TRIES: usize = 3;
/// Finds of one camera, objects followed at the same time, and the length of an object's number.
const FINDS: usize = 5000;
const TRACKS: usize = 1000;
const ID_LENGTH: usize = 64;
/// The position of a camera ends after so many metres, and the next begins.
const PIECE_M: f64 = 100.0;
/// So does one that stays the same: what came before it can be shown while the search goes on.
const PIECE_MS: i64 = 300_000;
/// The camera itself, as an object.
const CAMERA: &str = "the camera";
/// A larger packet is not looked into.
const XML_AT_MOST: usize = 512 * 1024;
/// How often the page hears how far a camera is.
const WORD_EVERY: Duration = Duration::from_millis(200);

/// Boxes for the pictures of the Archive: an answer takes at most this long, all answers together use so many connections,
/// and one device gives so many packets with so many objects each.
const BOXES_WITHIN: Duration = Duration::from_secs(8);
static BOX_LINES: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(16));
const FRAMES: usize = 3000;
const BOXES: usize = 100;

const NO_LONGER: &str = "The search has ended: you are signed out, or Milestone no longer allows you to play these recordings.";
const TOO_LONG: &str = "The search took too long and was stopped. Search a shorter time.";
const TOO_MANY: &str = "More was found than is shown. Search a shorter time.";

// ---------- what a packet says

/// The kind a class belongs to. Milestone counts faces as people; here they are a kind of their own (owner's decision).
fn kind_of(class: &str) -> Option<usize> {
    Some(match class.to_ascii_lowercase().as_str() {
        "human" | "person" | "people" => PERSON,
        // "Vehical" is how ONVIF's own list spells it.
        "vehical" | "vehicle" | "bicycle" | "bike" | "licenseplate" | "bus" | "car" | "truck" | "motorcycle" => VEHICLE,
        "face" | "humanface" => FACE,
        _ => return None,
    })
}

/// What one packet says of one object.
#[derive(Debug, Default, Clone, PartialEq)]
struct Seen {
    /// By kind: named, with the highest likelihood; `None` inside when it came without one.
    sure: [Option<Option<f32>>; 3],
    /// Named as something else.
    other: bool,
    /// Without a class: what it has says the kind.
    hint: Option<usize>,
    /// Left, top, right and bottom as parts of the picture.
    spot: Option<[f32; 4]>,
    /// Everything else that is said of it.
    has: Traits,
}

/// `Transformation` of a frame or an appearance: how its numbers become those of the picture (-1 to 1).
#[derive(Clone, Copy)]
struct Shift([f32; 2], [f32; 2]);

impl Shift {
    fn of(node: Node) -> Shift {
        let pair = |name: &'static str, none: f32| down(node, &["Transformation", name]).map_or([none; 2], |n| [number(n.attribute("x")).unwrap_or(none), number(n.attribute("y")).unwrap_or(none)]);
        Shift(pair("Scale", 1.0), pair("Translate", 0.0))
    }

    fn put(self, p: [f32; 2]) -> [f32; 2] {
        [p[0] * self.0[0] + self.1[0], p[1] * self.0[1] + self.1[1]]
    }
}

fn seen(object: Node, frame: Shift) -> Seen {
    let mut out = Seen::default();
    let mut types = vec![];
    let mut name = |class: &str, sure: Option<f32>| match kind_of(class.trim()) {
        Some(kind) => {
            // A class that says which vehicle it is.
            if ["bicycle", "bike", "bus", "car", "truck", "motorcycle"].contains(&class.trim().to_ascii_lowercase().as_str()) {
                types.push((class.trim().to_string(), sure.unwrap_or(1.0).max(0.01)));
            }
            let most = out.sure[kind].flatten();
            out.sure[kind] = Some(match (most, sure) { (Some(a), Some(b)) => Some(a.max(b)), (a, b) => a.or(b) });
        }
        None if class.trim().is_empty() => {}
        None => out.other = true,
    };
    let look = down(object, &["Appearance"]);
    for class in look.into_iter().flat_map(|n| all(n, "Class")) {
        for kind in all(class, "Type") {
            name(kind.text().unwrap_or(""), likelihood(kind, None));
        }
        for candidate in all(class, "ClassCandidate") {
            for kind in all(candidate, "Type") {
                name(kind.text().unwrap_or(""), likelihood(kind, Some(candidate)));
            }
        }
    }
    for p in properties(object).filter(|p| p.attribute("name") == Some("Class")) {
        name(p.text().unwrap_or(""), None);
    }
    out.has = traits(object, look);
    for (class, sure) in types {
        out.has.word("type", &class, sure);
    }
    let has = |names: &[&str]| properties(object).any(|p| p.attribute("name").is_some_and(|n| names.contains(&n)));
    let shows = |names: &[&'static str]| look.is_some_and(|n| names.iter().any(|name| all(n, name).next().is_some()));
    // Milestone's search also takes a speed or a colour alone for a vehicle. Not here: cameras send them for everything that moves.
    out.hint = if shows(&["HumanBody"]) || has(&["Age", "Gender", "Height"]) { Some(PERSON) }
        else if shows(&["HumanFace"]) { Some(FACE) }
        else if shows(&["VehicleInfo", "LicensePlateInfo"]) || has(&["LicensePlate"]) { Some(VEHICLE) }
        else if !out.has.places.is_empty() { Some(PLACE) }
        else { None };
    let Some(look) = look else { return out };
    let side = |b: Node, name: &str| number(b.attribute(name));
    if let Some(b) = down(look, &["Shape", "BoundingBox"]) {
        if let (Some(left), Some(top), Some(right), Some(bottom)) = (side(b, "left"), side(b, "top"), side(b, "right"), side(b, "bottom")) {
            let own = Shift::of(look);
            let [a, z] = [[left, top], [right, bottom]].map(|p| frame.put(own.put(p))).map(|[x, y]| [((x + 1.0) / 2.0).clamp(0.0, 1.0), ((1.0 - y) / 2.0).clamp(0.0, 1.0)]);
            out.spot = Some([a[0].min(z[0]), a[1].min(z[1]), a[0].max(z[0]), a[1].max(z[1])]);
        }
    }
    out
}

/// The event of AXIS licence plate readers that Milestone's document names.
const PLATES: &str = "CameraApplicationPlatform/ALPV.AllPlates";

/// Every object of a packet with its number; as objects of their own a plate that came as an event, and where the camera itself
/// was. What cannot be read holds nothing.
fn objects(xml: &str, mut each: impl FnMut(&str, Seen)) {
    // Most packets of a quiet scene name nothing.
    if !["Object", PLATES, "NavigationalData"].iter().any(|word| xml.contains(word)) {
        return;
    }
    let Some(doc) = metadata::document(xml.trim_start_matches('\u{feff}').trim_end_matches('\0').trim()) else { return };
    for frame in doc.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Frame") {
        let shift = Shift::of(frame);
        for object in all(frame, "Object") {
            each(object.attribute("ObjectId").unwrap_or(""), seen(object, shift));
        }
    }
    let root = doc.root_element();
    for event in all(root, "Event").flat_map(|n| all(n, "NotificationMessage")) {
        if !child(event, "Topic").is_some_and(|topic| topic.trim().ends_with(PLATES)) {
            continue;
        }
        let data = down(event, &["Message", "Message", "Data"]);
        for item in data.into_iter().flat_map(|n| all(n, "SimpleItem")).filter(|n| n.attribute("Name") == Some("text")) {
            let plate = item.attribute("Value").unwrap_or("").trim();
            if plate.is_empty() {
                continue;
            }
            let mut seen = Seen::default();
            seen.sure[VEHICLE] = Some(None);
            seen.has.word("plate", plate, 1.0);
            each(&format!("plate {plate}"), seen);
        }
    }
    for at in all(root, "Extension").flat_map(|n| all(n, "NavigationalData")) {
        let mut seen = Seen { hint: Some(PLACE), ..Seen::default() };
        seen.has.place(child(at, "Latitude").as_deref(), child(at, "Longitude").as_deref());
        if !seen.has.places.is_empty() {
            each(CAMERA, seen);
        }
    }
}

// ---------- the packets of one object become one find

struct Track {
    from: i64,
    to: i64,
    all: Seen,
    /// The packet that shows it best: how sure, how large, when, where.
    best: (f32, f32, i64, Option<[f32; 4]>),
}

impl Track {
    fn new(time: i64) -> Track {
        Track { from: time, to: time, all: Seen::default(), best: (-1.0, 0.0, time, None) }
    }

    fn add(&mut self, time: i64, seen: Seen) {
        (self.from, self.to) = (self.from.min(time), self.to.max(time));
        let mut sure = 0.0f32;
        for (mine, its) in self.all.sure.iter_mut().zip(seen.sure) {
            let Some(its) = its else { continue };
            sure = sure.max(its.unwrap_or(0.0));
            *mine = Some(match (mine.flatten(), its) { (Some(a), Some(b)) => Some(a.max(b)), (a, b) => a.or(b) });
        }
        self.all.other |= seen.other;
        // A packet with more in it says more: a position is the last word, and a face may belong to a body.
        self.all.hint = [self.all.hint, seen.hint].into_iter().flatten().min();
        self.all.has.join(seen.has);
        let size = seen.spot.map_or(0.0, |[l, t, r, b]| (r - l) * (b - t));
        if sure > self.best.0 || (sure == self.best.0 && size > self.best.1) {
            self.best = (sure, size, time, seen.spot);
        }
    }

    /// Whether the way of a camera is cut here: each piece is a find of its own, so that a search round a place finds when it was passed.
    fn cut(&self, time: i64, seen: &Seen) -> bool {
        self.to - time > PIECE_MS || matches!((self.all.has.places.first(), seen.has.places.first()), (Some(a), Some(b)) if metres(*a, *b) > PIECE_M)
    }

    /// The find, when it is one of the kinds. Of several classes the one named most surely counts; properties say the kind only
    /// of an object that never had a class. One named as a person and as a face is a person whose face was seen.
    fn find(&self, id: &str) -> Option<Value> {
        let mut sure = self.all.sure;
        let face = sure[PERSON].is_some() && sure[FACE].is_some();
        if face {
            sure[PERSON] = Some(match (sure[PERSON].flatten(), sure[FACE].take().flatten()) { (Some(a), Some(b)) => Some(a.max(b)), (a, b) => a.or(b) });
        }
        let most = (0..sure.len()).filter_map(|k| sure[k].map(|sure| (k, sure))).max_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0)).then(b.0.cmp(&a.0)));
        let (kind, sure) = match most {
            Some(most) => most,
            None if self.all.other => return None,
            None => (self.all.hint?, None),
        };
        let mut has = self.all.has.said(kind);
        if face && kind == PERSON {
            has.insert("face".into(), json!(["yes"]));
        }
        // The pieces of a way are told apart by where they are.
        let id = match self.all.has.places.first() {
            Some([lat, lon]) if id == CAMERA => format!("{id} {lat:.4} {lon:.4}"),
            _ => id.to_string(),
        };
        Some(json!({ "id": id, "kind": KINDS[kind], "sure": sure, "from": self.from, "to": self.to, "at": self.best.2, "box": self.best.3, "has": has }))
    }
}

/// The number an object is followed by. Without one nobody can tell two of a kind apart, but a person is no car.
fn numbered(id: &str, seen: &Seen) -> String {
    if !id.is_empty() {
        return id.chars().take(ID_LENGTH).collect();
    }
    let kind = (0..seen.sure.len()).find(|k| seen.sure[*k].is_some()).or(seen.hint.filter(|_| !seen.other));
    format!("no number, {}", kind.map_or("no kind", |k| KINDS[k]))
}

/// The objects followed while the packets come newest first.
#[derive(Default)]
struct Tracks {
    open: HashMap<String, Track>,
    /// Objects that were never named as anything.
    unnamed: usize,
}

impl Tracks {
    fn packet(&mut self, time: i64, data: &[u8], out: &mut Vec<Value>) {
        if data.len() > XML_AT_MOST {
            return;
        }
        objects(&String::from_utf8_lossy(data), |id, seen| {
            let id = numbered(id, &seen);
            if self.open.get(&id).is_some_and(|t| t.from - time > GAP_MS || (id == CAMERA && t.cut(time, &seen))) {
                let gone = self.open.remove_entry(&id);
                self.unnamed += usize::from(Self::end(gone, out));
            }
            if self.open.len() < TRACKS || self.open.contains_key(&id) {
                self.open.entry(id).or_insert_with(|| Track::new(time)).add(time, seen);
            }
        });
    }

    /// Whether it ended without a name.
    fn end(gone: Option<(String, Track)>, out: &mut Vec<Value>) -> bool {
        let Some((id, track)) = gone else { return false };
        match track.find(&id) {
            Some(find) => out.push(find),
            None => return !track.all.other,
        }
        false
    }

    /// Ends what is not named any more, read down to `time`; everything with the earliest time there is.
    fn settle(&mut self, time: i64, out: &mut Vec<Value>) {
        let over: Vec<String> = self.open.iter().filter(|(_, t)| t.from.saturating_sub(time) > GAP_MS).map(|(id, _)| id.clone()).collect();
        for id in over {
            let gone = self.open.remove_entry(&id);
            self.unnamed += usize::from(Self::end(gone, out));
        }
    }
}

// ---------- one camera

/// What is searched of one camera.
pub struct Plan {
    /// Its number in the request.
    pub camera: usize,
    /// Its metadata devices, each with its place among all the camera has.
    pub devices: Vec<(usize, String)>,
    /// Why it cannot be searched.
    pub said: Option<String>,
}

struct Reading<'a> {
    live: &'a Live,
    token: &'a UserToken,
    camera: usize,
    from: i64,
    out: &'a mpsc::Sender<Value>,
    until: Instant,
    /// The user stopped the search.
    stop: &'a AtomicBool,
    /// The last device of the camera says how far it is.
    last: bool,
    found: usize,
    /// Positions of the camera, counted by themselves: a long way is no reason to leave people out.
    places: usize,
    tracks: Tracks,
    /// Read down to here: the time of the last packet that counted.
    at: i64,
}

enum Stop {
    /// The page is gone.
    Closed,
    /// The user stopped it.
    Asked,
    /// No use to go on.
    Said(String),
    /// The connection broke: tried again.
    Broke(String),
}

impl Reading<'_> {
    async fn give(&mut self, device: usize, mut finds: Vec<Value>) -> Result<(), Stop> {
        if finds.is_empty() {
            return Ok(());
        }
        // Numbers of two devices of one camera are not the same object.
        for find in &mut finds {
            find["id"] = json!(format!("{device}/{}", find["id"].as_str().unwrap_or("")));
        }
        let (mut found, mut places) = (self.found, self.places);
        finds.retain(|find| {
            let n = if find["kind"] == KINDS[PLACE] { &mut places } else { &mut found };
            *n += 1;
            *n <= FINDS
        });
        (self.found, self.places) = (found.min(FINDS), places);
        self.out.send(json!({ "type": "finds", "camera": self.camera, "finds": finds })).await.map_err(|_| Stop::Closed)?;
        if self.found >= FINDS { Err(Stop::Said(TOO_MANY.into())) } else { Ok(()) }
    }

    /// Reads from `self.at` back to the beginning of the time.
    async fn run(&mut self, n: usize, device: &str) -> Result<(), Stop> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(Stop::Asked);
        }
        let late = || Stop::Broke(imageserver::SILENT.into());
        let _line = LINES.acquire().await.map_err(|_| Stop::Closed)?;
        let mut back = timeout(ANSWER_WITHIN, metadata::Back::open(self.live, self.token, device, self.at)).await.map_err(|_| late())?.map_err(Stop::Broke)?;
        let mut word = Instant::now();
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return Err(Stop::Asked);
            }
            if Instant::now() > self.until {
                return Err(Stop::Said(TOO_LONG.into()));
            }
            let answer = timeout(ANSWER_WITHIN, back.step(self.from)).await.map_err(|_| late())?.map_err(Stop::Broke)?;
            let Some(step) = answer else { return Err(Stop::Said(metadata::LOCKED.into())) };
            let (edge, mut finds) = (self.at, vec![]);
            for (time, data) in step.packets.into_iter().filter(|(time, _)| *time < edge && *time >= self.from) {
                self.tracks.packet(time, &data, &mut finds);
                self.at = time;
            }
            self.tracks.settle(if step.over { i64::MIN } else { step.prev }, &mut finds);
            self.give(n, finds).await?;
            if step.over {
                return Ok(());
            }
            if self.last && word.elapsed() >= WORD_EVERY {
                word = Instant::now();
                let time = step.current.clamp(self.from, edge);
                // An object that is followed still is sent later: what is before its end is not whole yet.
                let whole = self.tracks.open.values().map(|t| t.to + 1).max().map_or(time, |to| to.max(time));
                self.out.send(json!({ "type": "at", "camera": self.camera, "time": time, "whole": whole })).await.map_err(|_| Stop::Closed)?;
            }
        }
    }
}

/// Searches one camera and says how it ended. `Err`: the page is gone.
async fn search(live: &Live, token: &UserToken, plan: Plan, (from, to): (i64, i64), until: Instant, stop: &AtomicBool, out: &mpsc::Sender<Value>) -> Result<(), ()> {
    let mut said = plan.said;
    let (mut unnamed, mut found, mut places, mut at, count) = (0, 0, 0, from, plan.devices.len());
    for (nth, (n, device)) in plan.devices.iter().enumerate() {
        let n = *n;
        let mut reading = Reading { live, token, camera: plan.camera, from, out, until, stop, last: nth + 1 == count, found, places, tracks: Tracks::default(), at: to + 1 };
        let mut tries = 0;
        let ended = loop {
            let before = reading.at;
            match reading.run(n, device).await {
                // One that got further may go on as often as it takes.
                Err(Stop::Broke(_)) if reading.at < before || tries + 1 < TRIES => {
                    tries = if reading.at < before { 0 } else { tries + 1 };
                    tokio::time::sleep(Duration::from_millis(500) * u32::try_from(tries).unwrap_or(0)).await;
                }
                other => break other,
            }
        };
        let whole = ended.is_ok();
        let why = match ended {
            Ok(()) => None,
            Err(Stop::Closed) => return Err(()),
            Err(Stop::Asked) => None,
            Err(Stop::Said(text) | Stop::Broke(text)) => Some(text),
        };
        if !whole {
            // What was followed until here is shown as far as it was seen.
            let mut finds = vec![];
            reading.tracks.settle(i64::MIN, &mut finds);
            if matches!(reading.give(n, finds).await, Err(Stop::Closed)) {
                return Err(());
            }
            at = at.max(reading.at);
        }
        (unnamed, found, places) = (unnamed + reading.tracks.unnamed, reading.found, reading.places);
        said = said.or(why);
    }
    if places > FINDS {
        said = said.or(Some(TOO_MANY.into()));
    }
    out.send(json!({ "type": "done", "camera": plan.camera, "time": at.min(to), "none": count == 0, "said": said, "found": found, "unnamed": unnamed })).await.map_err(|_| ())
}

// ---------- the boxes over a picture

/// The objects one device recorded from a time to another, packet by packet: `frames` [[time, [[place in `who`, left, top,
/// right, bottom], …]], …] in order of time, `who` one entry per object, as a find has it (kind null: never named). `from` is
/// how far back it was read.
async fn boxes(live: &Live, token: &UserToken, device: &str, (from, to): (i64, i64)) -> Result<Value, String> {
    let until = Instant::now() + BOXES_WITHIN;
    let late = |_| imageserver::SILENT.to_string();
    let _line = tokio::time::timeout_at(until, BOX_LINES.acquire()).await.map_err(late)?.map_err(|e| e.to_string())?;
    let mut back = tokio::time::timeout_at(until, metadata::Back::open(live, token, device, to + 1)).await.map_err(late)??;
    let (mut frames, mut who, mut places) = (Vec::<Value>::new(), Vec::<(String, Track)>::new(), HashMap::<String, usize>::new());
    let mut down = to + 1;
    loop {
        let step = match tokio::time::timeout_at(until, back.step(from)).await.map_err(late).and_then(|r| r) {
            Ok(Some(step)) => step,
            Ok(None) if frames.is_empty() => return Err(metadata::LOCKED.into()),
            Err(said) if frames.is_empty() => return Err(said),
            // What was read is worth more than why there is no more.
            _ => break,
        };
        let edge = down;
        for (time, data) in step.packets.into_iter().filter(|(time, data)| *time < edge && *time >= from && data.len() <= XML_AT_MOST) {
            down = time;
            let xml = String::from_utf8_lossy(&data);
            // An event is no word about what is in the picture; a frame without objects is.
            if !xml.contains("Frame") {
                continue;
            }
            let mut here: Vec<(usize, [f32; 4])> = vec![];
            objects(&xml, |id, seen| {
                let (Some(spot), true) = (seen.spot, here.len() < BOXES) else { return };
                let own = !id.is_empty();
                let id = numbered(id, &seen);
                let at = match places.get(&id) {
                    Some(at) => *at,
                    None if who.len() >= TRACKS => return,
                    None => {
                        who.push((id.clone(), Track::new(time)));
                        places.insert(id, who.len() - 1);
                        who.len() - 1
                    }
                };
                who[at].1.add(time, seen);
                // Several frames of one packet show the same objects: the last place counts.
                match here.iter_mut().find(|(known, _)| own && *known == at) {
                    Some((_, place)) => *place = spot,
                    None => here.push((at, spot)),
                }
            });
            let here: Vec<Value> = here.into_iter().map(|(at, [l, t, r, b])| json!([at, l, t, r, b])).collect();
            frames.push(json!([time, here]));
        }
        if step.over {
            down = from;
            break;
        }
        if frames.len() >= FRAMES {
            break;
        }
    }
    frames.reverse();
    let who: Vec<Value> = who.iter().map(|(id, track)| track.find(id).unwrap_or_else(|| json!({ "id": id, "kind": null, "sure": null, "has": {} }))).collect();
    Ok(json!({ "from": down, "frames": frames, "who": who }))
}

// ---------- which devices, and the socket

/// What keeps the searches: which metadata device belongs to a camera, and what a user may see of it.
pub struct Searches {
    live: Arc<Live>,
    related: Known<Vec<String>>,
    /// User and device → enabled and recording switched on, or None when they may not read it.
    states: Known<Option<(bool, bool)>>,
    /// Devices a recording server has nothing of: it takes 5 s to say so, and the boxes of the other cameras would wait for it.
    silent: Known<()>,
    sockets: live::Sockets,
}

/// A metadata device of a camera: its id, and enabled and recording when the user may read it.
pub type Device = (String, Option<(bool, bool)>);

impl Searches {
    pub fn new(live: Arc<Live>) -> Arc<Searches> {
        Arc::new(Searches { live, related: Known::default(), states: Known::default(), silent: Known::default(), sockets: live::Sockets::default() })
    }

    /// The metadata devices Milestone relates to a camera. `own` is the login of `user`.
    pub async fn devices(&self, own: &Milestone, user: &str, camera: &str) -> Result<Vec<Device>, MsError> {
        let changes = self.live.conn.changes();
        let related = match known(&self.related, camera, changes) {
            Some(related) => related,
            None => {
                let read = self.live.conn.need()?.related_devices("cameras", camera, "metadata").await?;
                know(&self.related, camera.to_string(), read.clone(), changes);
                read
            }
        };
        let mut out = vec![];
        for id in related {
            let key = format!("{} {id}", user.to_lowercase());
            let state = match known(&self.states, &key, changes) {
                Some(state) => state,
                None => {
                    let state = own.metadata_device(&id).await?;
                    know(&self.states, key, state, changes);
                    state
                }
            };
            out.push((id, state));
        }
        Ok(out)
    }

    /// The boxes of a device. `Ok(None)`: the recording server has nothing of it.
    pub async fn boxes(&self, token: &UserToken, device: &str, span: (i64, i64)) -> Result<Option<Value>, String> {
        let changes = self.live.conn.changes();
        if known(&self.silent, device, changes).is_some() {
            return Ok(None);
        }
        let began = Instant::now();
        match boxes(&self.live, token, device, span).await {
            Ok(found) => Ok(Some(found)),
            Err(said) if said.ends_with(metadata::NOTHING) => {
                // One that was refused at once may have had another reason: asked again next time.
                if began.elapsed() >= Duration::from_secs(4) {
                    know(&self.silent, device.to_string(), (), changes);
                }
                Ok(None)
            }
            Err(said) => Err(said),
        }
    }

    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("metadata search", limit, None).await
    }
}

/// `plans` says what there is to search once it is asked; `allowed` is asked now and then while it runs.
#[allow(clippy::too_many_arguments)] // what the route knows and the socket needs
pub fn upgrade(hub: Arc<Searches>, who: String, token: UserToken, plans: BoxFuture<'static, Vec<Plan>>, span: (i64, i64), headers: &HeaderMap, secure: bool, allowed: Allowed, ws: WebSocketUpgrade) -> Response {
    if !crate::api::same_origin(headers, None, secure) {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "This request did not come from the page of this service" }))).into_response();
    }
    let rid = crate::log::rid();
    ws.max_message_size(4096).max_frame_size(4096).on_upgrade(move |socket| crate::log::with(rid, serve(hub, socket, who, token, plans, span, allowed)))
}

async fn serve(hub: Arc<Searches>, socket: WebSocket, who: String, token: UserToken, plans: BoxFuture<'static, Vec<Plan>>, span: (i64, i64), allowed: Allowed) {
    let (sink, mut source) = socket.split();
    let pace = hub.live.pace.clone();
    let mut page = Browser::new(sink, pace.send);
    let mut door = hub.sockets.enter();
    let word = |state: &str, text: &str| json!({ "type": "session", "state": state, "text": text }).to_string();
    let Some(_seat) = Seat::take(&format!("search {who}")) else {
        crate::warn!("metadata search refused: too many at once {}", crate::log::kv("user", &who));
        page.say(word("refused", "You search in too many tabs or windows at once. Stop the search in one of them.")).await;
        page.close(None, &mut source).await;
        return;
    };
    let began = Instant::now();
    crate::info!("metadata search begins from={} to={} {}", span.0, span.1, crate::log::kv("user", &who));
    let (out, mut words) = mpsc::channel::<Value>(64);
    let live = hub.live.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let mut searching: BoxFuture<'static, ()> = Box::pin(async move {
        let plans = plans.await;
        let until = Instant::now() + WITHIN;
        let (live, token, out, stop) = (&*live, &token, &out, &*stopped);
        let mut all = futures::stream::iter(plans).map(|plan| search(live, token, plan, span, until, stop, out)).buffer_unordered(AT_ONCE);
        while all.next().await.is_some() {}
    });
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval_at(Instant::now() + pace.ping, pace.ping);
    let mut check = live::Recheck::new(allowed, pace.ping * 3);
    let mut reason = String::from("sending to the browser failed");
    let (mut open, mut running, mut finds) = (true, true, 0);
    while open {
        tokio::select! {
            message = words.recv() => match message {
                Some(message) => {
                    finds += message["finds"].as_array().map_or(0, Vec::len);
                    open = page.send(Out::Text(message.to_string())).await;
                }
                // The search is dropped with its end of the channel, after its last word was taken.
                None => {
                    page.say(word("end", "")).await;
                    reason = "done".into();
                    break;
                }
            },
            () = &mut searching, if running => {
                running = false;
                searching = Box::pin(std::future::pending());
            }
            message = source.next() => match message {
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                    reason = "closed by the browser".into();
                    break;
                }
                Some(Ok(message)) => {
                    heard = Instant::now();
                    if matches!(&message, Message::Text(text) if text.as_str() == "stop") {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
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
    crate::info!("metadata search ended {} ms={} finds={finds} sent={} bytes={} {}", crate::log::kv("user", &who), began.elapsed().as_millis(), page.sent, page.bytes, crate::log::kv("reason", &reason));
}

// ---------- the small picture of a find

/// The small picture of a find, at most this large.
const SMALL: (u32, u32) = (480, 270);
/// The largest picture asked for, whatever a recording says of its size.
const LARGEST: (u32, u32) = (7680, 4320);

/// A recorded picture of a camera at a time as JPEG: small for the card of a find, or `full`, as large as the camera recorded it,
/// for the part of the picture in a box (metaboxes.js). The recording server enlarges a picture to the size asked for,
/// `allowupsizing` or not (6.12), so the size recorded is read first, on a connection of its own. None where there is no
/// picture, where the role may not play it, where nothing says the size, and of a camera with a privacy mask: nobody paints
/// it on this one.
pub async fn still(live: &Live, token: &UserToken, camera: &str, time: i64, full: bool) -> Result<Option<Bytes>, String> {
    if live.stored_mask(camera).await?.is_some() {
        return Ok(None);
    }
    let (width, height) = if full {
        let Some(group) = group_at(live, token, camera, time, Picture::Raw).await? else { return Ok(None) };
        let Some((w, h)) = live::recorded_size(&group.pictures) else { return Ok(None) };
        (w.clamp(1, LARGEST.0), h.clamp(1, LARGEST.1))
    } else {
        SMALL
    };
    let Some(group) = group_at(live, token, camera, time, Picture::Jpeg { width, height }).await? else { return Ok(None) };
    // `goto` gives the last picture before a time without recordings, however old.
    Ok(group.pictures.into_iter().find_map(|p| match p {
        Event::Jpeg { timestamp_ms, data } if i64::try_from(timestamp_ms).is_ok_and(|t| (t - time).abs() <= 5000) => Some(data),
        _ => None,
    }))
}

/// What a recording server answers for a camera at a time, on a connection of its own. None where the recording is locked
/// or the answer carries a privacy mask.
async fn group_at(live: &Live, token: &UserToken, camera: &str, time: i64, picture: Picture) -> Result<Option<imageserver::Group>, String> {
    let r = live.place(camera).await.map_err(|(_, text)| text)?.recorder;
    let own = OwnToken::get(token).await?;
    let (addresses, _) = live.recorders.addresses(&r).await?;
    let io = imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await.map_err(|e| {
        live.forget(camera);
        crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why)
    })?;
    let mut client = Client::export(io, camera, picture);
    let answer = async {
        if let Err(reason) = client.connect(&own.token).await? {
            if live::token_trouble(&reason) {
                own.refused().await;
            }
            return Err(reason.replace(&own.token, "<token>"));
        }
        let id = client.goto(u64::try_from(time).unwrap_or(0)).await?;
        client.group(id, Duration::from_secs(10)).await?.ok_or_else(|| imageserver::SILENT.to_string())
    };
    let group = timeout(Duration::from_secs(10), answer).await.map_err(|_| format!("{} did not answer in time.", r.name))??;
    if group.locked || group.mask.as_deref().is_some_and(|m| crate::privacy::from_header(m) != Ok(None)) {
        return Ok(None);
    }
    Ok(Some(group))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{bench, own, METADATA};

    /// A packet as an AXIS camera sends it, with made-up values.
    fn packet(objects: &str) -> String {
        format!("<tt:MetadataStream xmlns:tt=\"http://www.onvif.org/ver10/schema\" xmlns:bd=\"http://www.onvif.org/ver20/analytics/humanbody\"><tt:VideoAnalytics><tt:Frame UtcTime=\"2026-12-20T11:57:24Z\">{objects}</tt:Frame></tt:VideoAnalytics></tt:MetadataStream>")
    }

    fn object(id: u32, look: &str) -> String {
        format!("<tt:Object ObjectId=\"{id}\"><tt:Appearance><tt:Shape><tt:BoundingBox bottom=\"-0.5\" left=\"-0.5\" right=\"0\" top=\"0.5\"/></tt:Shape>{look}</tt:Appearance></tt:Object>")
    }

    fn class(name: &str, sure: &str) -> String {
        format!("<tt:Class><tt:Type Likelihood=\"{sure}\">{name}</tt:Type></tt:Class>")
    }

    /// The finds of packets given newest first.
    fn finds(packets: &[(i64, String)]) -> (Vec<Value>, usize) {
        let (mut tracks, mut out) = (Tracks::default(), vec![]);
        for (time, objects) in packets {
            tracks.packet(*time, packet(objects).as_bytes(), &mut out);
        }
        tracks.settle(i64::MIN, &mut out);
        out.sort_by_key(|f| f["from"].as_i64());
        (out, tracks.unnamed)
    }

    #[test]
    fn the_packets_of_one_object_are_one_find_with_its_best_moment() {
        let red = "<tt:HumanBody><bd:Clothing><bd:Tops><bd:Color><tt:ColorCluster><tt:Color Colorspace=\"RGB\" Likelihood=\"0.6\" X=\"250\" Y=\"8\" Z=\"0\"/></tt:ColorCluster><tt:ColorCluster><tt:Color Colorspace=\"RGB\" Likelihood=\"0.1\" X=\"0\" Y=\"0\" Z=\"0\"/></tt:ColorCluster></bd:Color></bd:Tops><bd:Bottoms><bd:Color><tt:ColorCluster><tt:Color X=\"0\" Y=\"128\" Z=\"128\"/></tt:ColorCluster></bd:Color></bd:Bottoms></bd:Clothing></tt:HumanBody>";
        // Not every packet names the class; the same number much later is another object.
        let (found, unnamed) = finds(&[(60_000, object(7, &class("Human", "0.4"))), (12_000, object(7, "")), (9_000, object(7, &format!("{}{red}", class("Human", "0.8")))), (5_000, object(7, &class("Human", "0.3")))]);
        assert_eq!((found.len(), unnamed), (2, 0), "{found:?}");
        let first = &found[0];
        assert_eq!((&first["kind"], &first["from"], &first["to"], &first["at"], &first["has"]["upper"], &first["has"]["lower"]), (&json!("person"), &json!(5000), &json!(12_000), &json!(9000), &json!(["red"]), &json!(["black"])));
        assert_eq!(first["box"], json!([0.25, 0.25, 0.5, 0.75]), "up is up in the packet, down in the picture");
        assert!((first["sure"].as_f64().unwrap() - 0.8).abs() < 0.001);
        assert_eq!((&found[1]["from"], &found[1]["to"]), (&json!(60_000), &json!(60_000)));
    }

    #[test]
    fn the_kind_is_the_surest_class_and_an_unknown_one_is_no_find() {
        let kind = |look: &str| { let (found, unnamed) = finds(&[(1000, object(1, look))]); (found.first().map(|f| f["kind"].as_str().unwrap().to_string()), unnamed) };
        for (look, of) in [
            (class("Vehical", "0.5"), "vehicle"), (class("Truck", "0.5"), "vehicle"), (class("HumanFace", "0.5"), "face"), (class("PEOPLE", "0.5"), "person"),
            ("<tt:Class><tt:ClassCandidate><tt:Type>Vehicle</tt:Type><tt:Likelihood>0.2</tt:Likelihood></tt:ClassCandidate><tt:ClassCandidate><tt:Type>Human</tt:Type><tt:Likelihood>0.7</tt:Likelihood></tt:ClassCandidate></tt:Class>".into(), "person"),
            ("<tt:HumanBody/>".into(), "person"), ("<tt:HumanFace/>".into(), "face"), ("<tt:LicensePlateInfo/>".into(), "vehicle"),
        ] {
            assert_eq!(kind(&look), (Some(of.into()), 0), "{look}");
        }
        // Something else by name is none of these, whatever it has; without any name it is counted.
        assert_eq!(kind(&format!("{}<tt:HumanBody/>", class("Animal", "0.9"))), (None, 0));
        assert_eq!(kind(""), (None, 1));
        // The type of a vehicle is no class.
        assert_eq!(kind(&format!("{}<tt:VehicleInfo><tt:Type Likelihood=\"0.99\">Car</tt:Type></tt:VehicleInfo>", class("Human", "0.3"))).0.as_deref(), Some("person"));
    }

    /// Every field of the tables of Milestone's document, by its path there.
    #[test]
    fn everything_the_document_lists_is_read() {
        let red = "<tt:ColorCluster><tt:Color Colorspace=\"RGB\" X=\"250\" Y=\"0\" Z=\"0\"/></tt:ColorCluster>";
        let part = |name: &str, inner: &str| format!("<bd:{name}>{inner}<bd:Color>{red}</bd:Color></bd:{name}>");
        let worn = "<bd:Wear>true</bd:Wear>";
        let body = format!("<tt:HumanBody><bd:BodyMetric><bd:Height>181</bd:Height></bd:BodyMetric><bd:Clothing>{}{}{}{}{}</bd:Clothing><bd:Belonging>{}</bd:Belonging></tt:HumanBody>",
            part("Tops", "<bd:Category>LongSleeve</bd:Category><bd:Grain>Plaid</bd:Grain><bd:Style>Jacket</bd:Style>"), part("Bottoms", "<bd:Category>Trousers</bd:Category><bd:Grain>Stria</bd:Grain><bd:Style>Jeans</bd:Style>"),
            part("Gloves", worn), part("Scarf", "<bd:Wear>0</bd:Wear>"), part("Shoes", "<bd:Category>Sneakers</bd:Category>"), part("Bag", "<bd:Category>Backpack</bd:Category>"));
        let face = format!("<tt:HumanFace><bd:Age><bd:Min>30</bd:Min><bd:Max>40</bd:Max></bd:Age><bd:Gender>Female</bd:Gender><bd:Hair><bd:Color>{red}</bd:Color><bd:Length>Long</bd:Length></bd:Hair>\
            <bd:FacialHair><bd:Mustache>false</bd:Mustache><bd:Sideburn>true</bd:Sideburn><bd:Beard>1</bd:Beard></bd:FacialHair><bd:Accessory>{}{}{}<bd:Opticals>{worn}</bd:Opticals></bd:Accessory></tt:HumanFace>",
            part("Hat", worn), part("Helmet", "<bd:Wear>false</bd:Wear>"), part("Mask", worn));
        let has = |look: &str| finds(&[(1000, object(1, look))]).0.remove(0)["has"].take();
        let of_face = json!({ "age": [30.0, 40.0], "gender": ["Female"], "hair": ["red"], "hairLength": ["Long"], "mustache": ["no"], "sideburns": ["yes"], "beard": ["yes"], "glasses": ["yes"],
            "hat": ["yes"], "hatColor": ["red"], "helmet": ["no"], "helmetColor": ["red"], "mask": ["yes"], "maskColor": ["red"] });
        let mut of_person = json!({ "height": [181.0, 181.0], "upper": ["red"], "upperType": ["LongSleeve"], "upperGrain": ["Plaid"], "upperStyle": ["Jacket"],
            "lower": ["red"], "lowerType": ["Trousers"], "lowerGrain": ["Stria"], "lowerStyle": ["Jeans"], "gloves": ["yes"], "glovesColor": ["red"], "scarf": ["no"], "scarfColor": ["red"],
            "shoes": ["Sneakers"], "shoesColor": ["red"], "bag": ["yes"], "bagType": ["Backpack"], "bagColor": ["red"] });
        of_person.as_object_mut().unwrap().extend(of_face.as_object().unwrap().clone());
        assert_eq!(has(&format!("{}{body}{face}", class("Human", "0.9"))), of_person);
        assert_eq!(has(&format!("{}{body}{face}", class("Face", "0.9"))), of_face);
        // A vehicle has nothing of a person, and the other way round.
        let vehicle = format!("<tt:Color>{red}</tt:Color><tt:VehicleInfo><tt:Type>Car</tt:Type><tt:Brand>Brand A</tt:Brand><tt:Model>Model B</tt:Model></tt:VehicleInfo>\
            <tt:LicensePlateInfo><tt:PlateNumber>AB12345</tt:PlateNumber><tt:PlateType>Police</tt:PlateType><tt:CountryCode>DK</tt:CountryCode><tt:IssuingEntity>Somebody</tt:IssuingEntity></tt:LicensePlateInfo><tt:GeoLocation lat=\"16.5\" lon=\"-27.25\"/>");
        let of_vehicle = json!({ "color": ["red"], "type": ["Car"], "brand": ["Brand A"], "model": ["Model B"], "plate": ["AB12345"], "plateType": ["Police"], "country": ["DK"], "issuer": ["Somebody"], "geo": [[16.5, -27.25]] });
        assert_eq!(has(&format!("{}{vehicle}{body}{face}", class("Vehicle", "0.9"))), of_vehicle);
        assert_eq!(has(&format!("{}{vehicle}", class("Human", "0.9"))), json!({ "geo": [[16.5, -27.25]] }));
        // What is no value is none.
        assert_eq!(has(&format!("{}<tt:HumanFace><bd:Age><bd:Min>x</bd:Min></bd:Age><bd:Gender> </bd:Gender></tt:HumanFace><tt:GeoLocation lat=\"91\" lon=\"NaN\"/>", class("Human", "1"))), json!({}));
    }

    #[test]
    fn the_additions_of_milestone_are_read_without_an_appearance_too() {
        let own = |object: &str| finds(&[(1000, format!("<tt:Object ObjectId=\"1\">{object}</tt:Object>"))]).0.remove(0);
        let find = own("<tt:Extension><Properties><Property name=\"Gender\">Male</Property><Property name=\"Height\">1.81</Property><Property name=\"Age\">48</Property></Properties></tt:Extension>");
        assert_eq!((&find["kind"], &find["has"]), (&json!("person"), &json!({ "gender": ["Male"], "height": [181.0, 181.0], "age": [48.0, 48.0] })));
        // A class that says which vehicle it is, and metres a second.
        let find = own("<tt:Behaviour><tt:Speed>10</tt:Speed></tt:Behaviour><tt:Extension><Properties><Property name=\"Class\">Bike</Property><Property name=\"Color\">#f00</Property><Property name=\"LicensePlate\">X 1</Property></Properties></tt:Extension>");
        assert_eq!((&find["kind"], &find["has"]), (&json!("vehicle"), &json!({ "type": ["Bike"], "color": ["red"], "plate": ["X 1"], "speed": [36.0, 36.0] })));
        // One object that is a person and a face, as in the document's example.
        let both = finds(&[(1000, object(1, &format!("{}{}", class("Human", "0.3"), class("Face", "0.9"))))]).0.remove(0);
        assert_eq!((&both["kind"], &both["has"]), (&json!("person"), &json!({ "face": ["yes"] })));
        assert!((both["sure"].as_f64().unwrap() - 0.9).abs() < 0.001);
        // Something that moves is no vehicle for that, and has no name.
        assert_eq!(finds(&[(1000, "<tt:Object ObjectId=\"1\"><tt:Behaviour><tt:Speed>10</tt:Speed></tt:Behaviour></tt:Object>".into())]), (vec![], 1));
    }

    #[test]
    fn of_several_packets_what_was_said_most_counts_and_every_plate_read() {
        let car = |plate: &str, kind: &str, speed: u32| format!("<tt:Object ObjectId=\"1\"><tt:Appearance>{}<tt:VehicleInfo><tt:Type>{kind}</tt:Type></tt:VehicleInfo><tt:LicensePlateInfo><tt:PlateNumber>{plate}</tt:PlateNumber></tt:LicensePlateInfo></tt:Appearance><tt:Behaviour><tt:Speed>{speed}</tt:Speed></tt:Behaviour></tt:Object>", class("Vehicle", "0.9"));
        let (found, _) = finds(&[(4000, car("AB1", "Car", 5)), (3000, car("A81", "Truck", 20)), (2000, car("AB1", "Car", 10))]);
        assert_eq!((found.len(), &found[0]["has"]), (1, &json!({ "type": ["Car"], "plate": ["AB1", "A81"], "speed": [72.0, 72.0] })));
        // However many different ones come, only so many are kept.
        let many: Vec<_> = (0..100).map(|n| (9000 - n, car(&format!("P{n}"), "Car", 1))).collect();
        assert_eq!(finds(&many).0[0]["has"]["plate"].as_array().unwrap().len(), 16);
    }

    #[test]
    fn a_plate_sent_as_an_event_and_the_way_of_a_camera_are_finds() {
        let run = |packets: &[(i64, String)]| {
            let (mut tracks, mut out) = (Tracks::default(), vec![]);
            packets.iter().for_each(|(time, xml)| tracks.packet(*time, xml.as_bytes(), &mut out));
            tracks.settle(i64::MIN, &mut out);
            out.sort_by_key(|f| f["from"].as_i64());
            out
        };
        let event = |topic: &str, plate: &str| format!("<tt:MetadataStream xmlns:tt=\"t\" xmlns:wsnt=\"w\"><tt:Event><wsnt:NotificationMessage><wsnt:Topic>tnsaxis:CameraApplicationPlatform/{topic}</wsnt:Topic><wsnt:Message><tt:Message><tt:Data><tt:SimpleItem Name=\"country\" Value=\"X\"/><tt:SimpleItem Name=\"text\" Value=\"{plate}\"/></tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage></tt:Event></tt:MetadataStream>");
        let found = run(&[(3000, event("ALPV.AllPlates", "CD2")), (2000, event("ALPV.AllPlates", "AB1")), (1000, event("ALPV.AllPlates", "AB1")), (500, event("ALPV.Other", "NO"))]);
        let plates: Vec<_> = found.iter().map(|f| (f["kind"].as_str().unwrap(), f["has"]["plate"][0].as_str().unwrap(), f["from"].as_i64().unwrap(), f["to"].as_i64().unwrap())).collect();
        assert_eq!(plates, [("vehicle", "AB1", 1000, 2000), ("vehicle", "CD2", 3000, 3000)]);
        // 0.0005 degrees of latitude are 55 m: a piece ends where it is more than 100 m from its begin. A person in the same packets is one find.
        let way = |n: i64| format!("<tt:MetadataStream xmlns:tt=\"t\"><tt:VideoAnalytics><tt:Frame>{}</tt:Frame></tt:VideoAnalytics><tt:Extension><NavigationalData><Latitude>{}</Latitude><Longitude>16.4</Longitude></NavigationalData></tt:Extension></tt:MetadataStream>", object(1, &class("Human", "0.9")), 48.0 + 0.0005 * n as f64);
        let found = run(&(0..4).rev().map(|n| (n * 1000, way(n))).collect::<Vec<_>>());
        let places: Vec<_> = found.iter().filter(|f| f["kind"] == "place").collect();
        assert_eq!(places.iter().map(|f| (f["from"].as_i64().unwrap(), f["to"].as_i64().unwrap(), f["has"]["geo"].as_array().unwrap().len())).collect::<Vec<_>>(), [(0, 1000, 2), (2000, 3000, 2)]);
        assert_ne!(places[0]["id"], places[1]["id"]);
        assert_eq!(found.iter().filter(|f| f["kind"] == "person").count(), 1);
        // A camera that stands still: a piece every five minutes, so that a search that is stopped has something.
        let found = run(&(0..700).rev().map(|n| (n * 1000, way(0))).collect::<Vec<_>>());
        assert_eq!(found.iter().filter(|f| f["kind"] == "place").count(), 3);
    }

    #[test]
    fn objects_without_a_number_are_one_per_kind() {
        let some = format!("{}{}{}", object(1, &class("Human", "0.9")), object(1, &class("Car", "0.8")), object(1, "")).replace(" ObjectId=\"1\"", "");
        let (found, unnamed) = finds(&[(2000, some.clone()), (1000, some)]);
        let mut kinds: Vec<_> = found.iter().map(|f| f["kind"].as_str().unwrap()).collect();
        kinds.sort();
        assert_eq!((kinds, unnamed), (vec!["person", "vehicle"], 1));
    }

    #[test]
    fn a_packet_made_to_keep_the_parser_busy_is_not_read() {
        let deep = |n: usize| format!("{}<Frame><Object ObjectId=\"1\"/></Frame>{}", (0..n).map(|i| format!("<a xmlns:p{i}=\"x\">")).collect::<String>(), "</a>".repeat(n));
        let wide = |n: usize| format!("<a {}><Frame><Object ObjectId=\"1\"/></Frame></a>", (0..n).map(|i| format!("b{i}=\"\" ")).collect::<String>());
        let read = |xml: String| { let mut n = 0; objects(&xml, |_, _| n += 1); n };
        let began = std::time::Instant::now();
        assert_eq!((read(deep(450)), read(wide(900)), read(deep(15_000)), read(wide(40_000))), (1, 1, 0, 0));
        assert!(began.elapsed() < Duration::from_secs(3), "{:?}", began.elapsed());
    }

    #[test]
    fn a_position_is_the_last_word_on_what_an_object_is() {
        let at = |lat: f64, more: &str| object(1, &format!("<tt:GeoLocation lat=\"{lat}\" lon=\"16\"/>{more}"));
        // The newest packets have the position only, and it moves.
        let (found, _) = finds(&[(3000, at(48.01, "")), (2000, at(48.005, "")), (1000, at(48.0, "<tt:HumanBody/>"))]);
        assert_eq!((found.len(), &found[0]["kind"], &found[0]["id"], found[0]["has"]["geo"].as_array().unwrap().len()), (1, &json!("person"), &json!("1"), 3));
        assert_eq!(finds(&[(2000, at(48.01, "")), (1000, at(48.0, &class("Animal", "0.9")))]), (vec![], 0));
        assert_eq!(finds(&[(2000, at(48.01, "")), (1000, at(48.0, ""))]).0[0]["kind"], "place");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_way_of_a_camera_does_not_use_up_the_finds() {
        let b = bench(crate::live::Limits::default()).await;
        // Every packet a kilometre on, one more than is shown, and a person in the oldest: found, and it is said that places are missing.
        fn far(time: u64) -> String {
            let who = if time == 1000 { object(1, &class("Human", "0.9")) } else { String::new() };
            format!("<m><VideoAnalytics><Frame>{}</Frame></VideoAnalytics><Extension><NavigationalData><Latitude>{}</Latitude><Longitude>1</Longitude></NavigationalData></Extension></m>", who.replace("tt:", ""), time as f64 / 1e5)
        }
        let times: Vec<Vec<u64>> = (1..=FINDS as u64 + 1).map(|n| n * 1000).collect::<Vec<_>>().chunks(200).map(<[u64]>::to_vec).collect();
        b.fake.set(|s| (s.packets, s.packet_xml) = (times, Some(far as fn(u64) -> String)));
        let all = searched(&b, plan(&[METADATA]), (1000, 6_000_000)).await;
        let last = all.last().unwrap();
        assert_eq!((&last["time"], &last["found"], &last["said"]), (&json!(1000), &json!(1), &json!(TOO_MANY)));

        let (out, mut words) = mpsc::channel::<Value>(10);
        let (stop, token) = (AtomicBool::new(false), own(&b.live.recorders));
        let mut reading = Reading { live: &b.live, token: &token, camera: 0, from: 0, out: &out, until: Instant::now(), stop: &stop, last: true, found: 0, places: 0, tracks: Tracks::default(), at: 0 };
        let many = |kind: &str, n: usize| vec![json!({ "id": "1", "kind": kind }); n];
        assert!(reading.give(1, [many("place", FINDS + 10), many("person", 1)].concat()).await.is_ok());
        assert_eq!((words.recv().await.unwrap()["finds"].as_array().unwrap().len(), reading.found), (FINDS + 1, 1));
        assert!(matches!(reading.give(1, many("person", FINDS)).await, Err(Stop::Said(_))));
        assert_eq!(reading.found, FINDS);
    }

    #[test]
    fn the_place_goes_through_the_transformation_of_the_frame_and_broken_packets_hold_nothing() {
        let xml = "<m><Frame><Transformation><Translate x=\"-1\" y=\"1\"/><Scale x=\"0.002\" y=\"-0.002\"/></Transformation><Object ObjectId=\"1\"><Appearance><Shape><BoundingBox left=\"100\" top=\"200\" right=\"300\" bottom=\"900\"/></Shape></Appearance></Object></Frame></m>";
        let mut spots = vec![];
        objects(xml, |_, seen| spots.push(seen.spot.unwrap()));
        assert!(spots.len() == 1 && spots[0].iter().zip([0.1, 0.2, 0.3, 0.9]).all(|(a, b)| (a - b).abs() < 0.001), "{spots:?}");
        for broken in ["", "Object", "<Frame><Object>", "<!DOCTYPE a [<!ENTITY b \"c\">]><Frame><Object/></Frame>"] {
            objects(broken, |_, _| panic!("{broken}"));
        }
        // Numbers that are none, and sides the wrong way round.
        objects("<m><Frame><Object ObjectId=\"1\"><Appearance><Shape><BoundingBox left=\"NaN\" top=\"1\" right=\"1\" bottom=\"0\"/></Shape></Appearance></Object></Frame></m>", |_, seen| assert_eq!(seen.spot, None));
    }

    async fn searched(b: &crate::live::tests::Bench, plan: Plan, span: (i64, i64)) -> Vec<Value> {
        let (out, mut words) = mpsc::channel(1000);
        search(&b.live, &own(&b.live.recorders), plan, span, Instant::now() + WITHIN, &AtomicBool::new(false), &out).await.unwrap();
        drop(out);
        let mut all = vec![];
        while let Some(word) = words.recv().await {
            all.push(word);
        }
        all
    }

    fn plan(devices: &[&str]) -> Plan {
        Plan { camera: 3, devices: devices.iter().map(|d| d.to_string()).enumerate().collect(), said: None }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_search_reads_the_time_asked_for_and_says_how_it_ended() {
        let b = bench(crate::live::Limits::default()).await;
        // A person in every packet but for a pause of twenty seconds; nothing from outside the time is told.
        let times: Vec<Vec<u64>> = [10u64, 11, 12, 13, 33, 34, 35, 36].iter().map(|s| vec![s * 1000, s * 1000 + 500]).collect();
        fn person(_: u64) -> String {
            packet(&object(1, &class("Human", "0.9")))
        }
        b.fake.set(|s| (s.packets, s.packet_xml) = (times, Some(person as fn(u64) -> String)));
        let all = searched(&b, plan(&[METADATA]), (11_000, 35_000)).await;
        let found: Vec<(i64, i64)> = all.iter().flat_map(|w| w["finds"].as_array().cloned().unwrap_or_default()).map(|f| (f["from"].as_i64().unwrap(), f["to"].as_i64().unwrap())).collect();
        assert_eq!(found, [(33_000, 35_000), (11_000, 13_500)], "newest first");
        assert!(all.iter().all(|w| w["camera"] == 3));
        assert_eq!(all.last().unwrap(), &json!({ "type": "done", "camera": 3, "time": 11_000, "none": false, "said": null, "found": 2, "unnamed": 0 }));
        // The number of an object says which of the camera's devices sent it, whichever of them are searched.
        let second = searched(&b, Plan { camera: 3, devices: vec![(1, METADATA.into())], said: None }, (11_000, 13_900)).await;
        assert_eq!(second[0]["finds"][0]["id"], "1/1");
        // What the role may not play is said with how far it came, and what was found until there is shown.
        b.fake.set(|s| s.locked_before = 20_000);
        let all = searched(&b, plan(&[METADATA]), (11_000, 35_000)).await;
        let last = all.last().unwrap();
        assert_eq!((&last["said"], &last["time"], &last["found"]), (&json!(metadata::LOCKED), &json!(33_000), &json!(1)));
        // A camera that cannot be searched says why.
        let none = Plan { camera: 0, devices: vec![], said: Some("No metadata device".into()) };
        assert_eq!(searched(&b, none, (11_000, 35_000)).await, [json!({ "type": "done", "camera": 0, "time": 11_000, "none": true, "said": "No metadata device", "found": 0, "unnamed": 0 })]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_search_that_is_stopped_gives_what_it_followed_until_then() {
        let b = bench(crate::live::Limits::default()).await;
        // A car parked the whole time: without the stop it would be sent at the very end.
        fn car(_: u64) -> String {
            std::thread::sleep(Duration::from_millis(2)); // the word of how far it is comes every 200 ms
            packet(&object(1, &class("Vehicle", "0.9")))
        }
        let times: Vec<Vec<u64>> = (10..400u64).map(|s| vec![s * 1000]).collect();
        b.fake.set(|s| (s.packets, s.packet_xml) = (times, Some(car as fn(u64) -> String)));
        let (out, mut words) = mpsc::channel::<Value>(1);
        let (stop, token) = (AtomicBool::new(false), own(&b.live.recorders));
        let mut all = vec![];
        let hear = async {
            while let Some(word) = words.recv().await {
                if word["type"] == "at" {
                    assert!(word["whole"].as_i64().unwrap() > 399_000, "nothing is whole while the car is followed: {word}");
                    stop.store(true, Ordering::Relaxed);
                }
                all.push(word);
            }
        };
        let run = async {
            search(&b.live, &token, plan(&[METADATA]), (10_000, 399_000), Instant::now() + WITHIN, &stop, &out).await.unwrap();
            drop(out);
        };
        tokio::join!(run, hear);
        let done = all.last().unwrap();
        let find = all.iter().find(|w| w["type"] == "finds").expect("the car was sent")["finds"][0].clone();
        assert_eq!((&find["kind"], &find["to"], &done["type"], &done["said"], &done["found"]), (&json!("vehicle"), &json!(399_000), &json!("done"), &Value::Null, &json!(1)));
        assert_eq!(find["from"], done["time"], "searched down to where the car was seen");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_masked_camera_has_no_small_picture_and_no_large_one() {
        let b = bench(crate::live::Limits::default()).await;
        let token = own(&b.live.recorders);
        b.fake.set(|s| s.stored = Some(crate::live::tests::STORED.into()));
        for full in [false, true] {
            assert_eq!(still(&b.live, &token, crate::live::tests::CAMERA, 11_000, full).await, Ok(None));
        }
        assert_eq!(b.fake.get(|s| s.logins), 0, "the recording server is not even asked");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_picture_of_a_box_is_asked_for_as_large_as_it_was_recorded() {
        let b = bench(crate::live::Limits::default()).await;
        let token = own(&b.live.recorders);
        b.fake.set(|s| s.recorded = vec![10_000]);
        assert!(still(&b.live, &token, crate::live::tests::CAMERA, 11_000, true).await.unwrap().is_some());
        let connects = b.fake.get(|s| s.connects.clone());
        assert_eq!(connects.len(), 2, "the size is read first");
        assert!(!connects[0].contains("<transcode>"), "{}", connects[0]);
        // The fake camera recorded 1280 x 720: that is asked for, not the largest there is.
        assert!(connects[1].contains("<width>1280</width><height>720</height>"), "{}", connects[1]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_small_picture_is_asked_for_small_at_once() {
        let b = bench(crate::live::Limits::default()).await;
        let token = own(&b.live.recorders);
        b.fake.set(|s| s.recorded = vec![10_000]);
        assert!(still(&b.live, &token, crate::live::tests::CAMERA, 11_000, false).await.unwrap().is_some());
        let connects = b.fake.get(|s| s.connects.clone());
        assert_eq!(connects.len(), 1);
        assert!(connects[0].contains("<width>480</width><height>270</height>"), "{}", connects[0]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_boxes_are_given_packet_by_packet_with_who_they_are() {
        let b = bench(crate::live::Limits::default()).await;
        fn scene(time: u64) -> String {
            match time {
                // Named once only; beside it something never named; then nobody; then an event.
                12_000 => packet(&format!("{}{}", object(1, &class("Human", "0.9")), object(2, ""))),
                // Two frames in one packet: the object stands where the last one has it.
                11_500 => packet(&format!("{}</tt:Frame><tt:Frame>{}", object(1, "").replace("right=\"0\"", "right=\"1\""), object(1, ""))),
                13_000 => packet(""),
                13_500 => "<tt:MetadataStream xmlns:tt=\"t\"><tt:Event/></tt:MetadataStream>".into(),
                _ => packet(&object(1, "")),
            }
        }
        b.fake.set(|s| (s.packets, s.packet_xml) = (vec![vec![10_000, 11_000, 11_500], vec![12_000, 13_000], vec![13_500, 14_000]], Some(scene as fn(u64) -> String)));
        let token = own(&b.live.recorders);
        let said = boxes(&b.live, &token, METADATA, (11_000, 13_900)).await.unwrap();
        let spot = |n: usize| json!([n, 0.25, 0.25, 0.5, 0.75]);
        assert_eq!(said["frames"], json!([[11_000, [spot(0)]], [11_500, [spot(0)]], [12_000, [spot(0), spot(1)]], [13_000, []]]));
        assert_eq!((&said["from"], &said["who"][0]["id"], &said["who"][0]["kind"], &said["who"][1]["kind"]), (&json!(11_000), &json!("1"), &json!("person"), &Value::Null));
        // What the role may not play is refused, not shown as empty.
        b.fake.set(|s| s.locked_before = 20_000);
        assert_eq!(boxes(&b.live, &token, METADATA, (11_000, 13_900)).await, Err(metadata::LOCKED.to_string()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_search_of_a_device_that_never_answers_ends_with_a_sentence() {
        let b = bench(crate::live::Limits::default()).await;
        let all = searched(&b, plan(&[METADATA]), (11_000, 35_000)).await;
        assert_eq!((all.len(), &all[0]["said"], &all[0]["time"]), (1, &json!("Recorder gives no metadata of this device."), &json!(35_000)));
    }
}
