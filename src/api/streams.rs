//! The video streams of a camera as one list: which are in use, and what each is used for.
//!
//! The page sends the whole list it wants (`PUT /api/cameras/{id}/streams`) with the streams it
//! started from. It is checked as a whole, because Milestone checks little of it and repairs some
//! of the rest without a word; then the new ones are added, what differs is written with one
//! `PATCH`, the ones left out are removed, and the list is read back and compared.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::devadmin::lost;
use super::{bad, conflict, done, fail, gone, item_id, name_of, note, App, Me, Who, CAMERA, R};
use crate::milestone::{Milestone, MsError};

const NAME: usize = 200;
/// Milestone's id of the primary recording, the same on every camera of the test system. Where a
/// camera offers no such track, the first one it offers is taken for it.
const PRIMARY: &str = "16ce3aa1-5f93-458a-abe5-5c95d9ed1372";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Stream {
    stream_reference_id: String,
    name: String,
    live_mode: String,
    live_default: bool,
    record_to: String,
    default_playback: bool,
    #[serde(default)]
    use_edge: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    streams: Vec<Stream>,
    /// The streams in use when the page read them.
    was: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    r#use: List,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Stream {
    fn of(v: &Value) -> Stream {
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let on = |k: &str| v[k] == true;
        Stream { stream_reference_id: text("streamReferenceId"), name: text("name"), live_mode: text("liveMode"), live_default: on("liveDefault"), record_to: text("recordTo"), default_playback: on("defaultPlayback"), use_edge: on("useEdge") }
    }
    /// A stream that was just added, before it is given a use.
    fn unused(&self) -> Stream {
        // Milestone refuses a stream that is neither live nor recorded (measured on 2026 R2).
        let live_mode = if self.live_mode == "Never" { "WhenNeeded".into() } else { self.live_mode.clone() };
        Stream { live_mode, live_default: false, record_to: String::new(), default_playback: false, use_edge: false, ..self.clone() }
    }
    /// What differs from `old`, in Milestone's keys.
    fn changes(&self, old: &Stream) -> Map<String, Value> {
        let mut out = Map::new();
        let mut put = |key: &str, differs: bool, value: Value| if differs { out.insert(key.into(), value); };
        put("name", self.name != old.name, json!(self.name));
        put("liveMode", self.live_mode != old.live_mode, json!(self.live_mode));
        put("liveDefault", self.live_default != old.live_default, json!(self.live_default));
        put("recordTo", !same(&self.record_to, &old.record_to), json!(self.record_to));
        put("defaultPlayback", self.default_playback != old.default_playback, json!(self.default_playback));
        put("useEdge", self.use_edge != old.use_edge, json!(self.use_edge));
        out
    }
    fn equals(&self, other: &Stream) -> bool {
        same(&self.stream_reference_id, &other.stream_reference_id) && self.changes(other).is_empty()
    }
}

fn find<'a>(list: &'a [Stream], reference: &str) -> Option<&'a Stream> {
    list.iter().find(|s| same(&s.stream_reference_id, reference))
}

fn primary_of(tracks: &[String]) -> &str {
    tracks.iter().find(|t| same(t, PRIMARY)).or(tracks.first()).map(String::as_str).unwrap_or(PRIMARY)
}

/// Why these uses do not go together, or nothing.
fn clash(list: &[Stream], primary: &str) -> Option<&'static str> {
    let recorded: Vec<&Stream> = list.iter().filter(|s| !s.record_to.is_empty()).collect();
    let on_primary = recorded.iter().filter(|s| same(&s.record_to, primary)).count();
    let twice = recorded.iter().enumerate().any(|(i, s)| recorded[..i].iter().any(|o| same(&o.record_to, &s.record_to)));
    if list.is_empty() {
        Some("A camera needs one stream.")
    } else if list.iter().filter(|s| s.live_default).count() != 1 {
        Some("One stream must be the default for live, and only one.")
    } else if list.iter().any(|s| s.live_default && s.live_mode == "Never") {
        Some("The default for live cannot be a stream that is never shown live.")
    } else if list.iter().any(|s| s.live_mode == "Never" && s.record_to.is_empty()) {
        Some("A stream must be live or recorded. Remove it when it is neither.")
    } else if twice {
        Some("Two streams cannot be recorded to the same recording.")
    } else if on_primary == 0 {
        Some("One stream must be the primary recording.")
    } else if recorded.iter().filter(|s| s.default_playback).count() != 1 || list.iter().any(|s| s.default_playback && s.record_to.is_empty()) {
        Some("One recorded stream must be the default for playback, and only one.")
    } else if list.iter().any(|s| s.use_edge && s.record_to.is_empty()) {
        Some("Only a recorded stream can have its gaps filled from the camera.")
    } else {
        None
    }
}

/// The wanted list, checked against what the camera offers. A clash that is there already is no
/// reason to refuse a change of something else.
fn checked(asked: List, now: &[Stream], offered: &[(String, String)], tracks: &[String]) -> Result<Vec<Stream>, super::ApiError> {
    if asked.streams.len() > offered.len().max(now.len()) {
        return Err(bad("The camera does not offer so many streams."));
    }
    if asked.was.len() != now.len() || asked.was.iter().any(|r| find(now, r).is_none()) {
        return Err(conflict("The streams of this camera were changed by somebody else meanwhile. Discard your changes and make them again."));
    }
    let mut list: Vec<Stream> = vec![];
    for mut s in asked.streams {
        if find(now, &s.stream_reference_id).is_none() && !offered.iter().any(|(r, _)| same(r, &s.stream_reference_id)) {
            return Err(bad("The camera does not offer this stream."));
        }
        if find(&list, &s.stream_reference_id).is_some() {
            return Err(bad("A stream can be in use once only."));
        }
        s.name = name_of(Some(&s.name), "A stream", NAME)?;
        if !matches!(s.live_mode.as_str(), "Always" | "Never" | "WhenNeeded") {
            return Err(bad("A stream is live always, when needed or never."));
        }
        if !s.record_to.is_empty() && !tracks.iter().any(|t| same(t, &s.record_to)) && !now.iter().any(|o| same(&o.record_to, &s.record_to)) {
            return Err(bad("The camera has no such recording."));
        }
        list.push(s);
    }
    let primary = primary_of(tracks);
    match clash(&list, primary) {
        Some(why) if clash(now, primary) != Some(why) => Err(bad(why)),
        _ => Ok(list),
    }
}

/// What changes, in words for Activity.
fn words(now: &[Stream], list: &[Stream], primary: &str) -> Vec<String> {
    let track = |t: &str| if t.is_empty() { "none" } else if same(t, primary) { "primary" } else { "secondary" };
    let mut out = vec![];
    for s in list {
        let fresh = s.unused();
        let old = match find(now, &s.stream_reference_id) {
            Some(old) => old,
            None => {
                out.push(format!("{} added", s.name));
                &fresh
            }
        };
        for (key, value) in s.changes(old) {
            out.push(match key.as_str() {
                "name" => format!("{}: name: {:?} -> {:?}", old.name, old.name, s.name),
                "liveMode" => format!("{}: liveMode: {:?} -> {:?}", s.name, old.live_mode, s.live_mode),
                "recordTo" => format!("{}: recording: {} -> {}", s.name, track(&old.record_to), track(&s.record_to)),
                _ => format!("{}: {key}: {} -> {value}", s.name, value != true),
            });
        }
    }
    out.extend(now.iter().filter(|s| find(list, &s.stream_reference_id).is_none()).map(|s| format!("{} removed", s.name)));
    out
}

/// The body of the one `PATCH`: the nth entry is the nth stream in use. A stream that is about to
/// be removed gives up what it was used for, so that Milestone has no default to pass on by itself.
fn entries(used: &[Stream], list: &[Stream]) -> Vec<Value> {
    let mut out: Vec<Value> = used.iter().map(|old| {
        let to = find(list, &old.stream_reference_id).cloned().unwrap_or_else(|| old.unused());
        Value::Object(to.changes(old))
    }).collect();
    while out.last().is_some_and(|v| v.as_object().is_some_and(Map::is_empty)) {
        out.pop();
    }
    out
}

fn read(used: &[Value]) -> Vec<Stream> {
    used.iter().map(Stream::of).collect()
}

async fn write(client: &Milestone, id: &str, now: &[Stream], list: &[Stream]) -> Result<(), MsError> {
    let new: Vec<&Stream> = list.iter().filter(|s| find(now, &s.stream_reference_id).is_none()).collect();
    let mut added = vec![];
    let result = async {
        for s in &new {
            client.add_stream(id, &s.stream_reference_id, &s.name).await?;
            added.push(s.stream_reference_id.as_str());
        }
        // Milestone gives a new stream uses of its own choice: what it has now is what is compared with.
        let used = if new.is_empty() { now.to_vec() } else { read(&client.camera_streams(id).await?.used) };
        let changes = entries(&used, list);
        if !changes.is_empty() {
            client.update_part("cameras", id, "streams", json!({ "stream": changes })).await?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        for reference in added {
            let _ = client.remove_stream(id, reference).await; // as it was before; the refusal is what is told
        }
        return Err(e);
    }
    for s in now.iter().filter(|s| find(list, &s.stream_reference_id).is_none()) {
        client.remove_stream(id, &s.stream_reference_id).await?;
    }
    Ok(())
}

/// `PUT /api/cameras/{id}/streams` with `{ "use": { "streams": […], "was": [ids] } }`.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<Asked>) -> R {
    let id = item_id(&CAMERA, &id)?;
    let client = me.client.clone();
    let had = client.camera_streams(&id).await.map_err(gone(CAMERA.this))?;
    let now = read(&had.used);
    let list = checked(asked.r#use, &now, &had.offered, &had.tracks)?;
    let what = words(&now, &list, primary_of(&had.tracks));
    if what.is_empty() {
        return done();
    }
    let name = match me.camera_name(&app, &id).await {
        Some(name) => name,
        // The status was not read yet (right after a start): Milestone is asked, as this user.
        None => client.item("cameras", &id).await.ok().and_then(|c| c["name"].as_str().map(String::from)).unwrap_or_else(|| id.clone()),
    };
    let written = write(&client, &id, &now, &list).await;
    forget_kept(&id);
    let result = match written {
        Err(e) => Err(lost(CAMERA.this)(e)),
        // Milestone may answer yes and store something else: what it has is what counts.
        Ok(()) => match client.camera_streams(&id).await.map(|had| read(&had.used)) {
            Ok(has) if has.len() == list.len() && list.iter().all(|s| find(&has, &s.stream_reference_id).is_some_and(|h| h.equals(s))) => Ok(()),
            Ok(_) => Err(fail(StatusCode::BAD_GATEWAY, "Milestone took the streams but keeps them differently. The page shows what it has now.")),
            Err(e) => Err(e.into()),
        },
    };
    note(&app, &who, CAMERA.audit, &format!("{name}, streams: {}", what.join(", ")), &result);
    result?;
    done()
}

// ---------- how the streams of many cameras are set

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use axum::extract::Query;
use axum::http::Method;
use futures::StreamExt;

use super::viewing::camera_id;
use super::{not_found, not_too_often, not_too_often_by};
use crate::report::natural;

/// The cameras of one answer when nothing is asked, and at most.
const CAMERAS: usize = 100;
const CAMERAS_AT_MOST: usize = 500;
/// The most cameras that can be named one by one.
const NAMED_AT_MOST: usize = 64;
/// Cameras read at the same time, for all users together: each is two requests to Milestone.
const AT_ONCE: usize = 4;
/// After this long no further camera is started: the answer says where the next part begins.
const WITHIN: Duration = Duration::from_secs(60);
/// What was read of a camera is kept this long for the login that read it, and not after a change
/// through the service: all of it with `Conn::invalidate`, one camera after a write of its parts or
/// streams (`forget_kept`). Short: a change in the Management Client tells nobody.
const KEEP: Duration = Duration::from_secs(30);
const KEPT_AT_MOST: usize = 5000;
const REQUESTS_A_MINUTE: u32 = 30;
/// Cameras one user may have read from Milestone in a minute (what is kept does not count).
const READ_A_MINUTE: u32 = 1000;

static TURNS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(AT_ONCE);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Of {
    cameras: Option<String>,
    group: Option<String>,
    limit: Option<usize>,
    after: Option<String>,
    /// `no`: without the cameras that are switched off.
    disabled: Option<String>,
}

#[derive(Debug, Clone)]
struct Cam {
    id: String,
    name: String,
    enabled: bool,
    recording: bool,
}

/// What a key of a driver's stream settings means, by the names the page knows (`FIRST` in
/// `streams.js`), whatever the case of their letters. [U] only "codec", "resolution", "FPS" and the
/// bit rates are names seen there; "frameRate" and "bitrate" are guesses for other drivers. A driver
/// with other names gives no figure, never a wrong one.
pub(crate) fn meaning(key: &str) -> Option<&'static str> {
    Some(match key.to_ascii_lowercase().as_str() {
        "codec" => "codec",
        "fps" | "framerate" => "fps",
        "resolution" => "resolution",
        "compression" => "compression",
        "controlmode" => "controlMode",
        "targetbitrate" => "targetBitrate",
        "maxbitrate" => "maxBitrate",
        "bitrate" => "bitrate",
        _ => return None,
    })
}

fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

/// A value as the page shows it: the name of the option it is, else itself. Frame rates and bit
/// rates that are numbers are given as numbers, so that they can be compared.
fn figure(name: &str, value: &Value, def: &Value) -> Option<Value> {
    let text = plain(value).filter(|t| !t.is_empty())?;
    let named = def["options"].as_array().and_then(|o| o.iter().find(|o| plain(&o["value"]).as_deref() == Some(text.as_str()))).and_then(|o| o["displayName"].as_str()).filter(|n| !n.is_empty());
    let text = named.map(str::to_string).unwrap_or(text);
    if matches!(name, "fps" | "targetBitrate" | "maxBitrate" | "bitrate") {
        if let Ok(n) = text.parse::<i64>() {
            return Some(json!(n));
        }
        if let Some(n) = text.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite()) {
            return Some(json!(n));
        }
    }
    Some(json!(text))
}

/// The streams in use with their figures, out of what `cameras/<id>/streams?definitions` and
/// `cameras/<id>/settings?definitions` answered. The settings of a stream are found by its
/// reference; a camera with one stream and one entry needs none (as `settingsOf` in `streams.js`).
fn rows(streams: &Value, settings: &Value) -> Vec<Value> {
    let used = streams["array"][0]["stream"].as_array().map(Vec::as_slice).unwrap_or_default();
    let parts = settings["array"].as_array().map(Vec::as_slice).unwrap_or_default();
    used.iter()
        .map(|s| {
            let s = Stream::of(s);
            let live = match s.live_mode.as_str() {
                _ if s.live_default => "default",
                "Never" => "no",
                "Always" => "always",
                _ => "available",
            };
            let mut row = Map::new();
            row.insert("name".into(), json!(s.name));
            row.insert("live".into(), json!(live));
            row.insert("record".into(), json!(!s.record_to.is_empty()));
            let found = parts.iter().enumerate().find_map(|(p, part)| {
                let list = part["stream"].as_array()?;
                let at = list.iter().position(|o| o["streamReferenceId"].as_str().is_some_and(|r| same(r, &s.stream_reference_id))).or((used.len() == 1 && list.len() == 1).then_some(0))?;
                Some((p, at, &list[at]))
            });
            if let Some((p, at, values)) = found {
                let defs = &settings["definitions"][p]["stream"];
                let defs = if defs[at].is_object() { &defs[at] } else { &defs[0] };
                for (key, value) in values.as_object().into_iter().flatten() {
                    // Only the keys named here leave: nothing else a driver keeps with a stream.
                    let Some(name) = meaning(key) else { continue };
                    if let Some(value) = figure(name, value, &defs[key.as_str()]) {
                        row.insert(name.into(), value);
                    }
                }
            }
            Value::Object(row)
        })
        .collect()
}

/// The streams of one camera, two requests; and whether both were answered (only then it is kept).
async fn figures(client: &Milestone, id: &str) -> Result<(Vec<Value>, bool), MsError> {
    let (streams, settings) = (format!("cameras/{id}/streams?definitions"), format!("cameras/{id}/settings?definitions"));
    let (streams, settings) = tokio::join!(client.call(Method::GET, &streams, None), client.call(Method::GET, &settings, None));
    let whole = settings.is_ok();
    Ok((rows(&streams?, &settings.unwrap_or(Value::Null)), whole))
}

/// What one login read of one camera.
struct Kept {
    /// Holds the address of the login's client, so that no later one can have it.
    who: Weak<Milestone>,
    of: u64,
    at: Instant,
    streams: Vec<Value>,
}

impl Kept {
    fn good(&self, changes: u64) -> bool {
        self.who.strong_count() > 0 && self.of == changes && self.at.elapsed() <= KEEP
    }
}

static KEPT: LazyLock<Mutex<HashMap<(usize, String), Kept>>> = LazyLock::new(Default::default);

fn kept(client: &Arc<Milestone>, id: &str, changes: u64) -> Option<Vec<Value>> {
    let all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    all.get(&(Arc::as_ptr(client) as usize, id.to_string())).filter(|k| k.good(changes)).map(|k| k.streams.clone())
}

fn keep(client: &Arc<Milestone>, id: &str, changes: u64, streams: &[Value]) {
    let mut all = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() >= KEPT_AT_MOST {
        all.retain(|_, k| k.good(changes));
        if all.len() >= KEPT_AT_MOST {
            all.clear();
        }
    }
    all.insert((Arc::as_ptr(client) as usize, id.to_string()), Kept { who: Arc::downgrade(client), of: changes, at: Instant::now(), streams: streams.to_vec() });
}

/// Forgets what every login read of this camera: the service has just written to it.
pub(super) fn forget_kept(id: &str) {
    KEPT.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, camera), _| !same(camera, id));
}

/// The ids of the cameras in the group `id` and in the groups under it; nothing when there is no such group.
fn in_group(groups: &Value, id: &str) -> Option<HashSet<String>> {
    fn all(g: &Value, out: &mut HashSet<String>) {
        out.extend(g["cameras"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str().map(str::to_lowercase)));
        g["cameraGroups"].as_array().into_iter().flatten().for_each(|g| all(g, out));
    }
    groups.as_array()?.iter().find_map(|g| {
        if g["id"].as_str().is_some_and(|i| same(i, id)) {
            let mut out = HashSet::new();
            all(g, &mut out);
            Some(out)
        } else {
            in_group(&g["cameraGroups"], id)
        }
    })
}

/// The camera of a row of Milestone's list, when it is one of `only` and the person sees it. It is switched off when it
/// or its hardware (`off`) is; with `enabled_only` such a camera is left out.
fn listed(c: &Value, only: Option<&HashSet<String>>, seen: Option<&HashSet<String>>, off: &HashSet<String>, enabled_only: bool) -> Option<Cam> {
    let id = c["id"].as_str()?.to_lowercase();
    if only.is_some_and(|o| !o.contains(&id)) || seen.is_some_and(|s| !s.contains(&id)) {
        return None;
    }
    let on = c["enabled"].as_bool().unwrap_or(false) && !c["relations"]["parent"]["id"].as_str().is_some_and(|h| off.contains(&h.to_lowercase()));
    if enabled_only && !on {
        return None;
    }
    Some(Cam { name: c["name"].as_str().or(c["displayName"].as_str()).unwrap_or("").to_string(), enabled: on, recording: c["recordingEnabled"] != false, id })
}

/// The next part of the cameras in the order of their names, and whether more follow. Nothing when
/// `after` is not among them.
fn part_of(mut all: Vec<Cam>, after: Option<&str>, limit: usize) -> Option<(Vec<Cam>, bool)> {
    all.sort_by(|a, b| natural(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    let from = match after {
        Some(after) => all.iter().position(|c| same(&c.id, after))? + 1,
        None => 0,
    };
    let more = all.len().saturating_sub(from) > limit;
    Some((all.into_iter().skip(from).take(limit).collect(), more))
}

/// `GET /api/streams?cameras=|group=&limit=&after=&disabled=`: codec, frames per second and resolution as
/// they are set, per stream in use, of many cameras. With the person's own login, only of cameras
/// they may read. Two requests a camera, and two or three for the lists. [U] one request for many
/// cameras, and whether a driver gives these settings of a camera that is switched off.
pub async fn of_all(State(app): State<App>, Extension(me): Extension<Me>, Query(of): Query<Of>) -> R {
    not_too_often(&me.user, "streams", REQUESTS_A_MINUTE)?;
    let named: Option<HashSet<String>> = match of.cameras.as_deref().filter(|c| !c.is_empty()) {
        Some(list) => {
            if of.group.is_some() {
                return Err(bad("Ask for cameras or for a group, not both."));
            }
            if list.split(',').count() > NAMED_AT_MOST {
                return Err(bad("At most 64 cameras can be named at once."));
            }
            Some(list.split(',').map(camera_id).collect::<Result<_, _>>()?)
        }
        None => None,
    };
    let after = of.after.as_deref().filter(|a| !a.is_empty()).map(camera_id).transpose()?;
    let enabled_only = super::find::leaves_disabled_out(of.disabled.as_deref()).map_err(bad)?;
    let limit = of.limit.unwrap_or(CAMERAS).clamp(1, CAMERAS_AT_MOST);

    let (all, hardware, seen) = tokio::join!(me.client.cameras_all(), me.client.hardware_all(), me.sees(&app, false));
    let only = match of.group.as_deref().filter(|g| !g.is_empty()) {
        Some(group) => {
            let groups = me.client.call(Method::GET, "cameraGroups?includeChildren=cameraGroups,cameras(id,name)", None).await?;
            Some(in_group(&groups["array"], group).ok_or_else(|| not_found("This camera group"))?)
        }
        None => named,
    };
    // Without the hardware a camera of switched-off hardware says it is enabled; the list is still right.
    let off: HashSet<String> = hardware.map(|all| all.iter().filter(|h| h["enabled"] == false).filter_map(|h| h["id"].as_str().map(str::to_lowercase)).collect()).unwrap_or_default();
    let cameras: Vec<Cam> = all?.iter().filter_map(|c| listed(c, only.as_ref(), seen.as_ref().map(|s| &s.cameras), &off, enabled_only)).collect();
    let (part, more) = part_of(cameras, after.as_deref(), limit).ok_or_else(|| bad("The camera to go on after is not in this list. Start again without it."))?;

    let changes = app.conn.changes();
    let unread = part.iter().filter(|c| kept(&me.client, &c.id, changes).is_none()).count();
    if unread > 0 {
        not_too_often_by(&me.user, "streams of cameras", READ_A_MINUTE, unread as u32)?;
    }
    let until = Instant::now() + WITHIN;
    let reads: Vec<_> = part
        .into_iter()
        .map(|cam| {
            let client = me.client.clone();
            async move {
                if let Some(streams) = kept(&client, &cam.id, changes) {
                    return Some((cam, Ok((streams, true))));
                }
                let _turn = TURNS.acquire().await;
                if Instant::now() > until {
                    return None;
                }
                let read = figures(&client, &cam.id).await.map(|(streams, whole)| {
                    if whole {
                        keep(&client, &cam.id, changes, &streams);
                    }
                    (streams, whole)
                });
                Some((cam, read))
            }
        })
        .collect();
    let read: Vec<_> = futures::stream::iter(reads).buffered(AT_ONCE).collect().await;
    Ok(Json(answered(read, after, more)))
}

/// One camera of the part as it was read: its streams and whether its settings were answered too. Nothing when it was
/// not started in time.
type ReadOf = Option<(Cam, Result<(Vec<Value>, bool), MsError>)>;

/// The answer of `of_all`. `after`: where the caller's part began, which stands when no camera of it was read.
fn answered(read: Vec<ReadOf>, after: Option<String>, mut more: bool) -> Value {
    let asked = read.len();
    let mut out = vec![];
    let mut last = None;
    // Up to the first that was not started: the next part goes on from there.
    for (cam, streams) in read.into_iter().map_while(|r| r) {
        last = Some(cam.id.clone());
        let mut one = json!({ "id": cam.id, "name": cam.name, "enabled": cam.enabled, "recordingEnabled": cam.recording });
        match streams {
            Ok((streams, whole)) => {
                one["streams"] = json!(streams);
                // Without this a camera whose settings were not answered looks like one without figures.
                if !whole {
                    one["error"] = json!("Its settings could not be read.");
                }
            }
            Err(_) => {
                one["streams"] = json!([]);
                one["error"] = json!("Milestone did not give the streams of this camera");
            }
        }
        out.push(one);
    }
    more |= out.len() < asked;
    json!({ "cameras": out, "more": more, "after": last.or(after).filter(|_| more) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorders::tests::stand_in;
    use std::sync::{Arc, Mutex};

    const SECOND: &str = "84fff8b9-8cd1-46b2-a451-c4a87d4cbbb0";
    fn stream(n: usize, live: bool, record: &str, play: bool) -> Stream {
        Stream { stream_reference_id: format!("ref-{n}"), name: format!("Stream {n}"), live_mode: "WhenNeeded".into(), live_default: live, record_to: record.into(), default_playback: play, use_edge: false }
    }
    fn ask(streams: Vec<Stream>, was: &[&str]) -> List {
        List { streams, was: was.iter().map(|s| s.to_string()).collect() }
    }
    fn client(base: String) -> Milestone {
        Milestone::new(&crate::models::ConnectionSettings { server_url: base, username: "service".into(), password: Some("x".into()), ..Default::default() }).unwrap()
    }
    fn offered() -> Vec<(String, String)> {
        (1..=4).map(|n| (format!("ref-{n}"), format!("Stream {n}"))).collect()
    }
    fn refused(asked: List, now: &[Stream]) -> String {
        match checked(asked, now, &offered(), &[PRIMARY.into(), SECOND.into()]) {
            Ok(_) => "taken".into(),
            Err(e) => e.1["error"].as_str().unwrap_or("").to_string(),
        }
    }

    #[test]
    fn uses_of_streams_that_do_not_go_together_are_refused() {
        let now = [stream(1, true, PRIMARY, true)];
        let two = |a: Stream, b: Stream| refused(ask(vec![a, b], &["REF-1"]), &now);
        assert_eq!(two(stream(1, true, PRIMARY, true), stream(2, false, SECOND, false)), "taken");
        assert!(refused(ask(vec![], &["ref-1"]), &now).contains("needs one stream"));
        assert!(two(stream(1, true, PRIMARY, true), stream(2, true, "", false)).contains("default for live"));
        assert!(two(stream(1, false, PRIMARY, true), stream(2, false, "", false)).contains("default for live"));
        assert!(two(stream(1, true, PRIMARY, true), stream(2, false, PRIMARY, false)).contains("same recording"));
        assert!(two(stream(1, true, "", false), stream(2, false, SECOND, true)).contains("primary recording"));
        assert!(two(stream(1, true, PRIMARY, false), stream(2, false, "", true)).contains("default for playback"));
        assert!(two(stream(1, true, PRIMARY, true), Stream { use_edge: true, ..stream(2, false, "", false) }).contains("gaps"));
        assert!(refused(ask(vec![Stream { live_mode: "Never".into(), ..stream(1, true, PRIMARY, true) }], &["ref-1"]), &now).contains("never shown live"));
        assert!(two(stream(1, true, PRIMARY, true), Stream { live_mode: "Never".into(), ..stream(2, false, "", false) }).contains("live or recorded"));
        assert!(refused(ask(vec![Stream { live_mode: "x".into(), ..stream(1, true, PRIMARY, true) }], &["ref-1"]), &now).contains("always"));
        assert!(refused(ask(vec![Stream { record_to: "x".into(), ..stream(1, true, "", true) }], &["ref-1"]), &now).contains("no such recording"));
        assert!(two(stream(1, true, PRIMARY, true), stream(1, false, "", false)).contains("once only"));
        assert!(two(stream(1, true, PRIMARY, true), stream(9, false, "", false)).contains("does not offer"));
        assert!(refused(ask(vec![stream(1, true, PRIMARY, true)], &["ref-2"]), &now).contains("somebody else"));
    }

    #[test]
    fn a_clash_that_is_there_already_does_not_hold_up_another_change() {
        let now = [stream(1, true, "", false)]; // a camera nobody records
        let renamed = Stream { name: "Front".into(), ..now[0].clone() };
        assert_eq!(refused(ask(vec![renamed], &["ref-1"]), &now), "taken");
        let none = Stream { live_default: false, ..now[0].clone() };
        assert!(refused(ask(vec![none], &["ref-1"]), &now).contains("default for live"));
    }

    /// Milestone's streams of one camera as measured: "AddStream" takes the first unused one, a
    /// `PATCH` goes by the place in the list.
    fn milestone(used: Vec<Stream>, log: Arc<Mutex<Vec<String>>>) -> String {
        let json_of = |s: &Stream| json!({ "streamReferenceId": s.stream_reference_id, "name": s.name, "liveMode": s.live_mode, "liveDefault": s.live_default, "recordTo": s.record_to, "defaultPlayback": s.default_playback, "useEdge": s.use_edge });
        let used = Mutex::new(used.iter().map(json_of).collect::<Vec<Value>>());
        stand_in(move |head, body| {
            let line = head.lines().next().unwrap_or("").to_string();
            let mut used = used.lock().unwrap();
            if line.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if line.starts_with("GET") {
                let options: Vec<Value> = offered().iter().map(|(r, t)| json!({ "value": r, "displayName": t })).collect();
                return (200, json!({ "array": [{ "stream": *used }], "definitions": [{ "stream": [{ "streamReferenceId": { "options": options }, "recordTo": { "options": [{ "value": "" }, { "value": PRIMARY }, { "value": SECOND }] } }] }] }).to_string());
            }
            log.lock().unwrap().push(format!("{} {sent}", if line.contains("AddStream") { "add" } else if line.contains("RemoveStream") { "remove" } else { "patch" }));
            if line.contains("AddStream") {
                let (reference, name) = offered().into_iter().find(|(r, _)| !used.iter().any(|s| s["streamReferenceId"] == r.as_str())).unwrap();
                used.push(json_of(&Stream { stream_reference_id: reference.clone(), name, ..stream(0, false, "", false) }));
                return (200, json!({ "result": { "state": "Success", "streamReferenceId": reference, "stream": *used } }).to_string());
            }
            if line.contains("RemoveStream") {
                used.retain(|s| s["streamReferenceId"] != sent["itemSelection"]);
                return (200, json!({ "result": { "state": "Success" } }).to_string());
            }
            for (i, entry) in sent["stream"].as_array().unwrap().iter().enumerate() {
                for (k, v) in entry.as_object().unwrap() {
                    if v == "refuse" {
                        return (400, json!({ "error": { "details": [{ "errorText": "No" }] } }).to_string());
                    }
                    used[i][k] = v.clone();
                }
            }
            (200, "{}".into())
        })
    }

    #[tokio::test]
    async fn streams_are_added_then_written_in_one_go_and_the_others_taken_out() {
        let now = vec![stream(1, true, PRIMARY, true), stream(2, false, "", false)];
        let log = Arc::new(Mutex::new(vec![]));
        let client = client(milestone(now.clone(), log.clone()));
        // Stream 1 goes, stream 4 comes and takes over everything; Milestone adds stream 3, which is pointed at 4.
        let list = vec![stream(2, false, SECOND, false), stream(4, true, PRIMARY, true)];
        write(&client, "c", &now, &list).await.unwrap();
        let has = read(&client.camera_streams("c").await.unwrap().used);
        assert_eq!(has, list);
        let log = log.lock().unwrap();
        assert_eq!(log.iter().map(|l| l.split(' ').next().unwrap()).collect::<Vec<_>>(), ["add", "patch", "patch", "remove"], "{log:?}");
        assert!(log[2].contains("\"liveDefault\":false") && log[2].contains("\"recordTo\":\"\""), "the one that goes gives up its uses first: {}", log[2]);
    }

    #[tokio::test]
    async fn a_refused_change_takes_the_added_stream_out_again() {
        let now = vec![stream(1, true, PRIMARY, true)];
        let log = Arc::new(Mutex::new(vec![]));
        let client = client(milestone(now.clone(), log.clone()));
        let list = vec![Stream { name: "refuse".into(), ..now[0].clone() }, stream(2, false, "", false)];
        assert!(write(&client, "c", &now, &list).await.is_err());
        assert_eq!(read(&client.camera_streams("c").await.unwrap().used), now);
    }

    #[test]
    fn activity_says_what_became_of_each_stream() {
        let now = [stream(1, true, PRIMARY, true), stream(2, false, SECOND, false)];
        let list = [Stream { name: "Front".into(), live_mode: "Always".into(), ..now[0].clone() }, stream(3, false, SECOND, false)];
        assert_eq!(words(&now, &list, PRIMARY), ["Stream 1: name: \"Stream 1\" -> \"Front\"", "Front: liveMode: \"WhenNeeded\" -> \"Always\"", "Stream 3 added", "Stream 3: recording: none -> secondary", "Stream 2 removed"]);
    }

    #[test]
    fn the_figures_of_a_stream_are_read_by_the_names_of_its_settings() {
        let streams = json!({ "array": [{ "stream": [
            { "streamReferenceId": "REF-1", "name": "Main", "liveMode": "WhenNeeded", "liveDefault": true, "recordTo": PRIMARY },
            { "streamReferenceId": "ref-2", "name": "Small", "liveMode": "Never", "liveDefault": false, "recordTo": "" },
        ] }] });
        // The settings stand in another order than the streams, after a part that has none.
        let settings = json!({
            "array": [{ "other": 1 }, { "stream": [
                { "streamReferenceId": "ref-2", "Codec": "1", "FrameRate": "7,5", "password": "x" },
                { "streamReferenceId": "ref-1", "codec": "h265", "FPS": 30, "resolution": "1920x1080", "maxBitrate": "4000", "compression": "" },
            ] }],
            "definitions": [{}, { "stream": [{ "Codec": { "options": [{ "value": "1", "displayName": "MJPEG" }] } }, { "codec": { "options": [{ "value": "h265", "displayName": "H.265" }] } }] }],
        });
        assert_eq!(rows(&streams, &settings), [
            json!({ "name": "Main", "live": "default", "record": true, "codec": "H.265", "fps": 30, "resolution": "1920x1080", "maxBitrate": 4000 }),
            json!({ "name": "Small", "live": "no", "record": false, "codec": "MJPEG", "fps": 7.5 }),
        ]);
        assert_eq!(rows(&streams, &Value::Null)[1], json!({ "name": "Small", "live": "no", "record": false }));
        // One stream and one entry without a reference belong together.
        let one = json!({ "array": [{ "stream": [{ "streamReferenceId": "r", "name": "Main", "liveMode": "Always", "liveDefault": false, "recordTo": "" }] }] });
        assert_eq!(rows(&one, &json!({ "array": [{ "stream": [{ "fps": "8" }] }] })), [json!({ "name": "Main", "live": "always", "record": false, "fps": 8 })]);
    }

    #[test]
    fn many_cameras_come_in_parts_by_name_and_a_group_takes_the_ones_under_it() {
        let cam = |n: &str| Cam { id: format!("id-{n}"), name: format!("Camera {n}"), enabled: true, recording: true };
        let names = |p: &[Cam]| p.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
        let all = vec![cam("10"), cam("2"), cam("1")];
        let (first, more) = part_of(all.clone(), None, 2).unwrap();
        assert_eq!((names(&first), more), (vec!["id-1".to_string(), "id-2".into()], true));
        let (next, more) = part_of(all.clone(), Some("ID-2"), 2).unwrap();
        assert_eq!((names(&next), more), (vec!["id-10".to_string()], false));
        assert!(part_of(all, Some("id-3"), 2).is_none());
        let groups = json!([{ "id": "A", "cameras": [{ "id": "C1" }], "cameraGroups": [{ "id": "B", "cameras": [{ "id": "c2" }], "cameraGroups": [{ "id": "C", "cameras": [{ "id": "c3" }] }] }] }]);
        assert_eq!(in_group(&groups, "b").unwrap(), HashSet::from(["c2".to_string(), "c3".into()]));
        assert_eq!(in_group(&groups, "a").unwrap().len(), 3);
        assert!(in_group(&groups, "x").is_none());
    }

    #[test]
    fn a_switched_off_camera_is_left_out_of_many_only_when_that_is_asked_for() {
        let row = |id: &str, enabled: bool, hardware: &str| json!({ "id": id, "name": id, "enabled": enabled, "relations": { "parent": { "id": hardware } } });
        let rows = [row("ON", true, "hw"), row("off", false, "hw"), row("boxoff", true, "HW-OFF")];
        let off = HashSet::from(["hw-off".to_string()]);
        let ids = |enabled_only: bool| rows.iter().filter_map(|c| listed(c, None, None, &off, enabled_only)).map(|c| (c.id, c.enabled)).collect::<Vec<_>>();
        assert_eq!(ids(false), [("on".to_string(), true), ("off".into(), false), ("boxoff".into(), false)]);
        assert_eq!(ids(true), [("on".to_string(), true)]);
    }

    #[tokio::test]
    async fn a_camera_of_many_costs_two_requests_and_is_kept_for_its_login_until_a_change() {
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        let base = stand_in(move |head, _| {
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            if path.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            log.lock().unwrap().push(path);
            (200, json!({ "array": [{ "stream": [] }] }).to_string())
        });
        let (mine, theirs) = (std::sync::Arc::new(client(base.clone())), std::sync::Arc::new(client(base)));
        let (streams, whole) = figures(&mine, "cam").await.unwrap();
        assert!(streams.is_empty() && whole);
        assert_eq!(asked.lock().unwrap().len(), 2);
        keep(&mine, "cam", 7, &streams);
        assert!(kept(&mine, "cam", 7).is_some());
        assert!(kept(&theirs, "cam", 7).is_none(), "what one login read is not another's");
        assert!(kept(&mine, "cam", 8).is_none(), "a change through the service forgets it");
    }

    #[test]
    fn a_camera_without_its_settings_says_so_and_the_place_to_go_on_from_is_kept() {
        let cam = Cam { id: "id-1".into(), name: "Gate".into(), enabled: true, recording: true };
        let row = json!({ "name": "Main" });
        let answer = answered(vec![Some((cam.clone(), Ok((vec![row.clone()], false))))], None, false);
        assert_eq!((&answer["cameras"][0]["streams"], answer["cameras"][0]["error"].as_str()), (&json!([row]), Some("Its settings could not be read.")));
        let answer = answered(vec![Some((cam.clone(), Ok((vec![], true))))], None, false);
        assert!(answer["cameras"][0]["error"].is_null() && answer["after"].is_null());
        // None was started in time.
        let answer = answered(vec![None], Some("id-0".into()), false);
        assert_eq!((answer["more"].as_bool(), answer["after"].as_str()), (Some(true), Some("id-0")));
    }

    #[tokio::test]
    async fn a_write_of_a_camera_forgets_what_every_login_read_of_it() {
        const GATE_ID: &str = "aaaaaaaa-0000-4000-8000-000000000001";
        let base = milestone(vec![stream(1, true, PRIMARY, true)], Arc::new(Mutex::new(vec![])));
        let (app, at) = crate::api::tests::served("streams-forgotten", None, true).await;
        let (mine, theirs) = (crate::api::tests::sign_in(&app, "boss", "boss", true, &base), crate::api::tests::sign_in(&app, "other", "other", true, &base));
        let changes = app.conn.changes();
        let headers = [("Cookie", "oxc_session=boss"), ("Content-Type", "application/json")];
        let used = json!({ "streamReferenceId": "ref-1", "name": "Front", "liveMode": "WhenNeeded", "liveDefault": true, "recordTo": PRIMARY, "defaultPlayback": true });
        for (path, body) in [(format!("/api/cameras/{GATE_ID}/settings"), json!({ "stream": [{ "FPS": "8" }] })), (format!("/api/cameras/{GATE_ID}/streams"), json!({ "use": { "streams": [used], "was": ["ref-1"] } }))] {
            keep(&mine.client, GATE_ID, changes, &[]);
            keep(&theirs.client, GATE_ID, changes, &[]);
            let (status, said) = crate::api::tests::ask(at, "PUT", &path, &headers, &body.to_string()).await;
            assert_eq!(status, 200, "{path} {said}");
            assert!(kept(&mine.client, GATE_ID, changes).is_none() && kept(&theirs.client, GATE_ID, changes).is_none(), "{path}");
        }
    }

    #[tokio::test]
    async fn one_of_many_cameras_is_read_without_what_their_page_does_not_show() {
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        let base = stand_in(move |head, _| {
            let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
            if path.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            log.lock().unwrap().push(path);
            (200, json!({ "data": { "name": "Gate", "relations": { "parent": { "type": "hardware", "id": "hw" } }, "recordingStorage": { "type": "storages", "id": "st" } } }).to_string())
        });
        let client = client(base);
        client.camera_details("cam", true).await.unwrap();
        let few = std::mem::take(&mut *asked.lock().unwrap());
        assert_eq!(few.len(), 6, "{few:?}");
        assert!(!few.iter().any(|p| ["storages", "privacyProtections", "hardwareDeviceEvents", "microphones"].iter().any(|part| p.contains(part))), "{few:?}");
        client.camera_details("cam", false).await.unwrap();
        assert!(asked.lock().unwrap().iter().any(|p| p.contains("storages/st")));
    }
}
