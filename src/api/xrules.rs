//! XRules (xengine.rs): the rules of nodes and wires. They are OpenXClient's own, so only
//! administrators list, make, change, delete and try them, read the run log and follow the live
//! socket (`admin_only` by the path `xrules`).
//!
//! `/api/hook/{key}` (the "HTTP request arrives" node) is the one route a foreign program calls:
//! it has no session and no origin, so it stands outside those checks of the guard. The key in the
//! address is the secret, the node may ask for a sign-in on top, and the answer says nothing of
//! what the rule does. No cookie is read.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::devadmin::playable_metadata;
use super::{bad, conflict, cookie, fail, passed_on, peer_of, SignIns, kept, must_name_modified, not_found, not_too_often, note, note_refused, same_origin, unchanged_since, ApiError, App, Me, Who, OPEN_AGAIN, R};
use crate::live::{Allowed, Browser, Live, Recheck, GOING_AWAY, STOPPING};
use crate::metadata::{self, Back};
use crate::models::cut;
use crate::points::{Now, Point, Points};
use crate::ptz::UserToken;
use crate::wall::SIGNED_OUT;
use crate::xhttp::{self, Scheme, Verdict};
use crate::xengine::{shown, Feed, Refused, Seat, Seen, Told, XRules, PAGES_PER_USER, RULES_AT_MOST};
use crate::xmeta::{self, What};
use crate::xrules::{Kind, Node, Rule, NAME_AT_MOST};

/// Rules made, changed and deleted by a user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// Tests and actions run by hand by a user in a minute: they act at Milestone.
const TRIES_A_MINUTE: u32 = 30;
/// Searches of recorded packets: every press on a kind of the picker is one.
const FINDS_A_MINUTE: u32 = 120;
/// How long a reading of recorded metadata waits for one of the user's others to end.
const SEAT_WITHIN: Duration = Duration::from_secs(5);
/// Requests to hooks in a minute, from one address and to one hook.
const CALLS_FROM_ONE: u32 = 120;
const CALLS_TO_ONE: u32 = 120;
const NO_ADDRESS: &str = "There is no such address";
/// Addresses whose requests to hooks are counted apart; the ones beyond share one count: whoever
/// calls has no session and chooses the address it calls from.
const HOOK_CALLERS: usize = 1000;
pub(super) type Callers = std::collections::HashMap<String, (Instant, u32)>;
static HOOK_CALLS: std::sync::LazyLock<std::sync::Mutex<Callers>> = std::sync::LazyLock::new(Default::default);

/// One more request without a session from `peer` (a hook, a tile for Smart Client, `smarttiles.rs`): whether it
/// is one of the `most` of this minute.
pub(super) fn called_from(callers: &mut Callers, peer: &str, most: u32, now: Instant) -> bool {
    let minute = Duration::from_secs(60);
    if callers.len() >= HOOK_CALLERS {
        callers.retain(|_, (since, _)| now.saturating_duration_since(*since) < minute);
    }
    let peer = if callers.len() >= HOOK_CALLERS && !callers.contains_key(peer) { "(others)" } else { peer };
    let entry = callers.entry(peer.to_string()).or_insert((now, 0));
    if now.saturating_duration_since(entry.0) >= minute {
        *entry = (now, 0);
    }
    entry.1 = entry.1.saturating_add(1);
    entry.1 <= most
}

/// Wrong sign-ins of hooks, counted as sign-in attempts are, but apart from them: a device with an
/// old password must not lock anybody out of the page.
static HOOK_SIGN_INS: std::sync::LazyLock<SignIns> = std::sync::LazyLock::new(SignIns::default);
const ROWS_USUAL: u32 = 100;
const ROWS_MOST: u32 = 200;

/// The session and the right of an open socket are asked again, and the page is pinged, this often.
const RECHECK: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 20_000 });
/// The watched rule's status is said again this often, so what counts down on the page stays true.
const STATUS_EVERY: Duration = Duration::from_secs(2);
/// The data points' values are said at most this often.
const POINTS_EVERY: Duration = Duration::from_secs(1);
/// A message of the page is no longer than this.
const WORD_AT_MOST: usize = 1024;

/// A reading of recorded metadata for the list of what a device sends, and for a try: as far back as it gets in this
/// time and so many packets.
const SCAN_WITHIN: Duration = Duration::from_secs(15);
const SCANNED_AT_MOST: usize = 50_000;
/// A search for packets to pick from takes at most this long: what was found until then is given.
const FIND_WITHIN: Duration = Duration::from_secs(10);
const SEARCHED_AT_MOST: usize = 200;
/// Kinds listed of what a device sends, and kept while it is read.
const KINDS_SHOWN: usize = 100;
const KINDS_KEPT: usize = 1000;
/// Times a try names of those at which the rule would have started.
const STARTS_SHOWN: usize = 50;

const WHAT: &str = "This rule";
const TOO_SLOW: &str = "the page did not take it";

fn refusal(why: Refused) -> ApiError {
    match why {
        Refused::Gone => not_found(WHAT),
        Refused::Full => conflict(format!("There are {RULES_AT_MOST} rules already, the most there may be.")),
        Refused::Invalid(said) => bad(said),
        Refused::Store(said) => fail(StatusCode::INTERNAL_SERVER_ERROR, said),
    }
}

/// What a saved change did, for Activity.
fn changed(before: &Rule, after: &Rule) -> String {
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", json!(before.name), json!(after.name)));
    }
    if before.enabled != after.enabled {
        parts.push(if after.enabled { "off -> on" } else { "on -> off" }.to_string());
    }
    if before.nodes != after.nodes || before.wires != after.wires {
        parts.push("nodes or wires changed".to_string());
    }
    cut(&format!("{}: {}", before.name, parts.join("; ")), 600)
}

/// `GET /api/xrules`: every rule, by name.
pub async fn list(State(app): State<App>) -> R {
    Ok(Json(json!({ "rules": app.xrules.list().into_iter().map(Rule::shown).collect::<Vec<_>>() })))
}

/// `POST /api/xrules`: a new rule.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(mut rule): Json<Rule>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    rule.id = Uuid::new_v4();
    let name = cut(rule.name.trim(), NAME_AT_MOST);
    let _editing = app.store.editing();
    let saved = app.xrules.save(rule).map_err(refusal);
    note(&app, &who, "XRule created", &name, &saved);
    Ok(Json(json!(saved?.shown())))
}

/// `PUT /api/xrules/{id}`: the whole rule, changed. One that only switches it on or off is said so.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(mut rule): Json<Rule>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let before = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    rule.id = id;
    // What the page was not told (sealed secrets, the address of a hook) is taken from the stored rule.
    rule.keep_secrets(Some(&before)).map_err(|said| {
        let refused = bad(said);
        note_refused(&app, &who, "XRule changed", &before.name, &refused);
        refused
    })?;
    let seen = (rule.modified != DateTime::<Utc>::default()).then_some(rule.modified);
    // What was asked for as it would be kept, without the switch: a draft passes the check whatever it lacks.
    let mut asked = rule.clone();
    asked.enabled = false;
    let checked = asked.tidy_and_check();
    asked.enabled = before.enabled;
    asked.modified = before.modified;
    let same = checked.is_ok() && asked == before;
    let action = match (same && rule.enabled != before.enabled, rule.enabled) {
        (true, true) => "XRule switched on",
        (true, false) => "XRule switched off",
        _ => "XRule changed",
    };
    let refused = |e: ApiError| { note_refused(&app, &who, action, &before.name, &e); e };
    let seen = must_name_modified(seen).map_err(refused)?;
    unchanged_since(Some(seen), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    if same && rule.enabled == before.enabled {
        return Ok(Json(json!(before.shown())));
    }
    let saved = app.xrules.save(rule).map_err(refusal);
    let detail = match &saved {
        Ok(after) if !same => changed(&before, after),
        _ => before.name.clone(),
    };
    note(&app, &who, action, &detail, &saved);
    Ok(Json(json!(saved?.shown())))
}

/// `DELETE /api/xrules/{id}`.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let written = kept(app.xrules.remove(id));
    note(&app, &who, "XRule deleted", &rule.name, &written);
    written?;
    super::done()
}

#[derive(Deserialize)]
pub struct LogAsked {
    rule: Option<Uuid>,
    /// The id of a row: only older ones.
    before: Option<i64>,
    take: Option<u32>,
}

/// `GET /api/xrules/log`: rows of the run log, the newest first.
pub async fn log(State(app): State<App>, Query(q): Query<LogAsked>) -> R {
    let take = q.take.unwrap_or(ROWS_USUAL).min(ROWS_MOST);
    Ok(Json(json!({ "rows": app.store.rule_log(q.rule, q.before, take) })))
}

/// `DELETE /api/xrules/log`: every row of the run log goes, of all rules, for everybody.
pub async fn clear_log(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "XRules changes", CHANGES_A_MINUTE)?;
    let _editing = app.store.editing();
    let cleared = app.xrules.clear_log();
    let detail = match &cleared {
        Ok(1) => "1 row".to_string(),
        Ok(rows) => format!("{rows} rows"),
        Err(_) => "all rows".to_string(),
    };
    let written = kept(cleared.map(|_| ()));
    note(&app, &who, "XRules run log cleared", &detail, &written);
    written?;
    super::done()
}

#[derive(Deserialize)]
pub struct Tested {
    node: String,
    act: bool,
}

/// `POST /api/xrules/{id}/test`: as if an "Event", "HTTP request arrives" or "Time" node had fired. What came of it is a row
/// of the run log.
pub async fn test(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Tested>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    // The rule is there: what is gone is a node of the kind asked for.
    let done = app.xrules.test(id, &asked.node, asked.act).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    let how = if asked.act { "with its actions" } else { "without its actions" };
    note(&app, &who, "XRule tested", &format!("{}: {how}", rule.name), &done);
    done?;
    super::done()
}

#[derive(Deserialize)]
pub struct Ran {
    node: String,
}

/// `POST /api/xrules/{id}/run`: carries out one action node now.
pub async fn run(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let done = app.xrules.run_now(id, &asked.node).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    note(&app, &who, "XRule action run", &rule.name, &done);
    done?;
    super::done()
}

/// `POST /api/xrules/{id}/press`: a "Button" node of the rule as saved is pressed. A run like that
/// of an event, not a test; what came of it is a row of the run log.
pub async fn press(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules tries", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let done = app.xrules.press(id, &asked.node).map_err(|why| if why == Refused::Gone { not_found("This node") } else { refusal(why) });
    note(&app, &who, "XRule button pressed", &rule.name, &done);
    done?;
    super::done()
}

/// `POST /api/xrules/{id}/read`: reads the "Modbus value" node as it is saved, once. No run is
/// started; `{ok, said}` is the value, or why there is none.
pub async fn read(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Ran>) -> R {
    not_too_often(&me.user, "XRules Modbus readings", TRIES_A_MINUTE)?;
    let rule = app.xrules.get(id).ok_or_else(|| not_found(WHAT))?;
    let Some(Kind::Modbus(reading)) = rule.node(&asked.node).map(|n| &n.kind) else { return Err(not_found("This node")) };
    // Of what a rule needs, a reading needs the connector only.
    if reading.connector.is_empty() {
        return Err(bad("This node needs a connector."));
    }
    let (ok, said) = match app.xrules.read_now(reading).await {
        Ok(value) => (true, value),
        Err(said) => (false, said),
    };
    Ok(Json(json!({ "ok": ok, "said": said })))
}

// ---------- what a metadata device recorded, to pick from and to try a node on

/// How far a reading got: back to `from`, the start of the span when all of it was read.
#[derive(Debug, PartialEq)]
struct Walked {
    from: i64,
    all: bool,
    packets: usize,
}

/// Reads what a device recorded before `before` and not before `oldest`, newest first, and hands each packet to
/// `take` with whether it is of another millisecond than the one before it; false ends the reading before that packet.
/// It also ends when `within` is over. A device with nothing recorded is read through.
async fn walk(live: &Live, token: &UserToken, device: &str, (before, oldest): (i64, i64), within: Duration, mut take: impl FnMut(i64, bool, &[u8]) -> bool + Send) -> Result<Walked, String> {
    let until = tokio::time::Instant::now() + within;
    let late = || crate::imageserver::SILENT.to_string();
    let mut out = Walked { from: before, all: false, packets: 0 };
    let mut back = match tokio::time::timeout_at(until, Back::open(live, token, device, before)).await.map_err(|_| late()).and_then(|r| r) {
        Ok(back) => back,
        Err(why) if why.ends_with(metadata::NOTHING) => return Ok(Walked { from: oldest, all: true, packets: 0 }),
        Err(why) => return Err(why),
    };
    while tokio::time::Instant::now() < until {
        let step = match tokio::time::timeout_at(until, back.step(oldest)).await.map_err(|_| late()).and_then(|r| r) {
            Ok(step) => step,
            // What is there is worth more than why there is no more: asking on from it says so.
            Err(_) if out.packets > 0 => break,
            Err(why) => return Err(why),
        };
        let Some(step) = step else {
            if out.packets == 0 {
                return Err(metadata::LOCKED.into());
            }
            break;
        };
        let edge = out.from;
        for (time, data) in step.packets.iter().filter(|(time, _)| *time < edge && *time >= oldest) {
            if !take(*time, *time != out.from, data) {
                return Ok(out);
            }
            out.from = *time;
            out.packets += 1;
        }
        if step.over {
            return Ok(Walked { from: oldest, all: true, ..out });
        }
        // Parsing what came is work: others get their turn between the steps.
        tokio::task::yield_now().await;
    }
    Ok(out)
}

/// The XML of a packet that can be looked into: a cut one is none.
fn looked_into<T>(data: &[u8], look: impl FnOnce(&roxmltree::Document) -> T) -> Option<T> {
    if data.len() > metadata::XML_AT_MOST {
        return None;
    }
    let (text, _) = metadata::xml_of(data);
    metadata::document(&text).map(|doc| look(&doc))
}

/// What the device sent since `oldest`: each kind of object and each topic with the number of packets that hold it.
async fn sends(live: &Live, token: &UserToken, device: &str, now: i64, before: i64, oldest: i64) -> Result<Value, String> {
    let mut kinds: Vec<(What, String, u32, i64)> = vec![];
    let mut read = 0;
    let walked = walk(live, token, device, (before, oldest), SCAN_WITHIN, |time, new_time, data| {
        if new_time && read >= SCANNED_AT_MOST {
            return false;
        }
        read += 1;
        for (what, name, _) in looked_into(data, xmeta::holds).unwrap_or_default() {
            if let Some(kind) = kinds.iter_mut().find(|k| k.0 == what && k.1 == name) {
                kind.2 += 1;
            } else if kinds.len() < KINDS_KEPT {
                // Newest first: the first time seen is the last.
                kinds.push((what, name, 1, time));
            }
        }
        true
    })
    .await?;
    kinds.sort_by_key(|kind| std::cmp::Reverse(kind.2));
    let sends: Vec<Value> = kinds.into_iter().take(KINDS_SHOWN).map(|(what, name, packets, last)| json!({ "what": what, "name": name, "packets": packets, "last": last })).collect();
    Ok(json!({ "sends": sends, "from": walked.from, "to": now, "packets": walked.packets }))
}

/// What a search of packets asks for. `text` in small letters; empty: any.
struct Sought {
    what: Option<What>,
    name: Option<String>,
    text: String,
}

/// The packets between `oldest` and `before` that hold what is sought, newest first, a page of them.
async fn find(live: &Live, token: &UserToken, device: &str, before: i64, oldest: i64, sought: &Sought) -> Result<Value, String> {
    let mut packets: Vec<Value> = vec![];
    let mut bytes = 0;
    let walked = walk(live, token, device, (before, oldest), FIND_WITHIN, |time, new_time, data| {
        // Packets of one millisecond stay together: the next answer begins before it.
        if new_time && (packets.len() >= metadata::PAGE || bytes >= metadata::BYTES) {
            return false;
        }
        let (xml, cut) = metadata::xml_of(data);
        if !sought.text.is_empty() && !xml.to_lowercase().contains(&sought.text) {
            return true;
        }
        if sought.what.is_some() || sought.name.is_some() {
            let held = looked_into(data, xmeta::holds).unwrap_or_default();
            if !held.iter().any(|(what, name, _)| sought.what.is_none_or(|w| w == *what) && sought.name.as_ref().is_none_or(|n| n == name)) {
                return true;
            }
        }
        bytes += data.len().min(metadata::XML_AT_MOST);
        packets.push(json!({ "time": time, "size": data.len(), "xml": xml, "cut": cut }));
        true
    })
    .await?;
    let older = (!walked.all).then_some(walked.from);
    Ok(json!({ "packets": packets, "older": older, "from": walked.from }))
}

/// What the node would have done with what was recorded since `oldest`.
async fn tried(live: &Live, token: &UserToken, watch: &xmeta::Watch, now: i64, before: i64, oldest: i64) -> Result<Value, String> {
    let mut found: Vec<(i64, xmeta::Match)> = vec![];
    let mut read = 0;
    let walked = walk(live, token, &watch.device, (before, oldest), SCAN_WITHIN, |time, new_time, data| {
        if new_time && read >= SCANNED_AT_MOST {
            return false;
        }
        read += 1;
        if let Some(Some(one)) = looked_into(data, |doc| watch.matched(doc)) {
            found.push((time, one));
        }
        true
    })
    .await?;
    // What a node remembers is of the order the packets came in: the oldest first.
    let mut memory = xmeta::Memory::default();
    let mut starts = 0;
    let mut times: VecDeque<Value> = VecDeque::new();
    for (time, one) in found.iter().rev() {
        if memory.starts(watch.fires, *time, one) {
            starts += 1;
            if times.len() >= STARTS_SHOWN {
                times.pop_front();
            }
            times.push_back(json!({ "time": time, "values": shown(&one.values) }));
        }
    }
    let times: Vec<Value> = times.into_iter().rev().collect();
    Ok(json!({ "starts": starts, "times": times, "matches": found.len(), "packets": walked.packets, "from": walked.from, "to": now }))
}

/// The span asked for as (now, the start of it).
fn span(minutes: u32, most: u32) -> Result<(i64, i64), ApiError> {
    if !(1..=most).contains(&minutes) {
        return Err(bad(format!("Choose between 1 and {most} minutes.")));
    }
    let now = Utc::now().timestamp_millis();
    Ok((now, now - i64::from(minutes) * 60_000))
}

/// The newest time asked from: the clock of a recording server may be a little ahead.
fn newest(now: i64) -> i64 {
    now + 3_600_000
}

/// What a reading of recorded metadata needs: a device the user may play, and a place among their readings.
async fn may_read(me: &Me, device: &str) -> Result<(String, metadata::Seat), ApiError> {
    let id = playable_metadata(me, device, false).await?;
    let seat = metadata::Seat::wait(&me.user, SEAT_WITHIN).await.ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))?;
    Ok((id, seat))
}

fn unread(text: String) -> ApiError {
    fail(StatusCode::BAD_GATEWAY, crate::log::without_os_error(&text))
}

#[derive(Deserialize)]
pub struct SendsAsked {
    device: String,
    minutes: u32,
}

/// `POST /api/xrules/metadata/sends`: what a metadata device sent, to pick from. Read with the user's own token; nothing
/// is written.
pub async fn metadata_sends(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<SendsAsked>) -> R {
    not_too_often(&me.user, "XRules metadata readings", TRIES_A_MINUTE)?;
    let (now, oldest) = span(asked.minutes, 4320)?;
    let (device, _seat) = may_read(&me, &asked.device).await?;
    sends(&app.live, &super::presets::token_of(&me), &device, now, newest(now), oldest).await.map(Json).map_err(unread)
}

#[derive(Deserialize)]
pub struct FindAsked {
    device: String,
    minutes: u32,
    before: Option<i64>,
    what: Option<What>,
    name: Option<String>,
    text: Option<String>,
}

/// `POST /api/xrules/metadata/find`: the packets that hold an item and a text, newest first, to pick from. As
/// `metadata_sends`.
pub async fn metadata_find(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<FindAsked>) -> R {
    not_too_often(&me.user, "XRules metadata searches", FINDS_A_MINUTE)?;
    let (now, oldest) = span(asked.minutes, 4320)?;
    let text = asked.text.unwrap_or_default();
    if text.chars().count() > SEARCHED_AT_MOST {
        return Err(bad(format!("Search for at most {SEARCHED_AT_MOST} characters.")));
    }
    let sought = Sought { what: asked.what, name: asked.name, text: text.to_lowercase() };
    let (device, _seat) = may_read(&me, &asked.device).await?;
    let before = asked.before.unwrap_or_else(|| newest(now)).clamp(1, newest(now));
    find(&app.live, &super::presets::token_of(&me), &device, before, oldest, &sought).await.map(Json).map_err(unread)
}

#[derive(Deserialize)]
pub struct TryAsked {
    node: Node,
    minutes: u32,
}

/// `POST /api/xrules/metadata/try`: when the node, as it stands on the page, would have started its rule. As
/// `metadata_sends`; no rule is needed and none is run.
pub async fn metadata_try(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<TryAsked>) -> R {
    not_too_often(&me.user, "XRules metadata readings", TRIES_A_MINUTE)?;
    let (now, oldest) = span(asked.minutes, 1440)?;
    let Kind::Metadata(mut watch) = asked.node.kind else { return Err(bad("This is no \"Metadata arrives\" node.")) };
    watch.tidy_and_check("Metadata arrives").map_err(bad)?;
    if let Some(what) = watch.lacks() {
        return Err(bad(format!("This node needs {what}.")));
    }
    let (device, _seat) = may_read(&me, &watch.device).await?;
    watch.device = device;
    tried(&app.live, &super::presets::token_of(&me), &watch, now, newest(now), oldest).await.map(Json).map_err(unread)
}

/// `GET` and `POST /api/hook/{key}`: fires the "HTTP request arrives" node of that address and
/// answers 204 at once; the rule runs after. A key nobody has, a rule that is off and a draft
/// answer the same 404. A body is read up to the limit of who is not signed in; of it only the
/// values the node picks go on.
pub async fn hook(State(app): State<App>, Path(key): Path<String>, request: Request) -> Response {
    // HEAD would be served by the handler of GET, and must not fire anything.
    if !matches!(*request.method(), Method::GET | Method::POST) {
        return fail(StatusCode::METHOD_NOT_ALLOWED, "This address takes GET and POST.").into_response();
    }
    let peer = request.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| peer_of(&c.0)).unwrap_or_default();
    if !called_from(&mut HOOK_CALLS.lock().unwrap_or_else(|e| e.into_inner()), &peer, CALLS_FROM_ONE, Instant::now()) {
        return fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment").into_response();
    }
    let Some(at) = xhttp::is_key(&key).then(|| app.xrules.hook(&key)).flatten() else {
        return fail(StatusCode::NOT_FOUND, NO_ADDRESS).into_response();
    };
    if at.hook.auth != Scheme::None {
        let mut tried = match HOOK_SIGN_INS.attempt_at(&key, &peer, passed_on(request.headers())) {
            Ok(tried) => tried,
            Err(e) => return e.into_response(),
        };
        let uri = request.uri().path_and_query().map_or("", |p| p.as_str());
        let calling = xhttp::Calling { method: request.method().as_str(), uri, headers: request.headers() };
        if let Verdict::Refused { wrong, challenges } = xhttp::admit(&at.hook, at.hook.secret.open().as_deref(), &calling) {
            tried.wrong = wrong;
            let mut response = fail(StatusCode::UNAUTHORIZED, "The sign-in of this address is missing or wrong").into_response();
            for line in challenges.iter().filter_map(|c| HeaderValue::from_str(c).ok()) {
                response.headers_mut().append(header::WWW_AUTHENTICATE, line);
            }
            return response;
        }
    }
    // Counted only here: who has the address but not the sign-in cannot use up what the hook takes.
    if let Err(e) = not_too_often(&key, "Requests to one hook", CALLS_TO_ONE) {
        return e.into_response();
    }
    // `to_the_end` has read the body of a POST already; of a GET it is read here, with the same
    // limits and the same answers, and nothing runs when it is refused.
    let (parts, body) = request.into_parts();
    let body = match super::whole_body(body, super::UNKNOWN_BODY_AT_MOST, super::UNKNOWN_BODY_WITHIN).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    let content_type = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    app.xrules.arrived(&at, &xhttp::Arrived { body: std::str::from_utf8(&body).ok(), content_type, query: parts.uri.query().unwrap_or("") });
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /api/xrules/live`: the socket of the page of the rules. The page says which rule it watches
/// (`{"watch": id | null}`) and whether it wants the incoming events (`{"feed": bool}`); it is told
/// of rows of the run log and that it was emptied, the watched rule's status, events, data point
/// values and that rules were saved or removed.
pub async fn live(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !same_origin(&headers, None, app.secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service").into_response();
    }
    let Some(seat) = app.xrules.seat(&me.sid().to_uppercase()) else {
        return fail(StatusCode::TOO_MANY_REQUESTS, format!("At most {PAGES_PER_USER} pages of one user follow XRules at once.")).into_response();
    };
    let token = cookie(&headers);
    let (app_of, me_of) = (app.clone(), me.clone());
    let allowed: Allowed = Arc::new(move || {
        let (app, me, token) = (app_of.clone(), me_of.clone(), token.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) && me.is_admin() })
    });
    let rid = crate::log::rid();
    let (hub, points, user) = (app.xrules.clone(), app.points.clone(), me.user.clone());
    ws.max_message_size(WORD_AT_MOST).max_frame_size(WORD_AT_MOST).on_upgrade(move |socket| crate::log::with(rid, serve(hub, points, socket, user, allowed, seat)))
}

/// Every data point's value by its id, as the socket says it: a number (of a switch 1 or 0), or
/// the text of a point that holds one; of a point of a connector `{value}` or `{text}` with its `state`.
fn said_values(points: &Points) -> serde_json::Map<String, Value> {
    let said = |p: &Point| {
        let (word, value) = match p.now() {
            Now::Number(v) => ("value", json!(v)),
            Now::Switch(on) => ("value", json!(u8::from(on))),
            Now::Text(text) => ("text", json!(text)),
        };
        match p.source {
            Some(_) => json!({ word: value, "state": p.state, "since": p.since }),
            None => value,
        }
    };
    points.list().iter().map(|p| (p.id.to_string(), said(p))).collect()
}

/// The live status of the rule as a word to the page; none: there is no such rule.
fn status_of(hub: &XRules, id: Uuid) -> Option<String> {
    let status = hub.status(id)?;
    let mut word = json!(status);
    word["rule"] = json!(id);
    Some(json!({ "status": word }).to_string())
}

/// The next event of the feed; never done without one.
async fn next_seen(feed: &mut Option<Feed>) -> Result<Seen, RecvError> {
    match feed {
        Some(feed) => feed.events.recv().await,
        None => std::future::pending().await,
    }
}

/// One open page. What it cannot take in time ends the socket: nothing is queued beyond the
/// hub's bounded channels, and a page that reads anew has the log to go by.
async fn serve(hub: Arc<XRules>, points: Arc<Points>, socket: WebSocket, user: String, allowed: Allowed, _seat: Seat) {
    let (sink, mut source) = socket.split();
    let mut page = Browser::new(sink, Duration::from_secs(10));
    let mut door = hub.enter();
    let started = Instant::now();
    crate::info!("xrules socket open {}", crate::log::kv("user", &user));
    let mut told = hub.subscribe();
    let mut values = points.subscribe();
    // So that the first second's look, which is at once, says all values.
    values.mark_changed();
    let mut watched: Option<Uuid> = None;
    let mut feed: Option<Feed> = None;
    let mut feed_full = false;
    let mut check = Recheck::new(allowed, RECHECK * 3);
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + RECHECK, RECHECK);
    let mut status = tokio::time::interval(STATUS_EVERY);
    let mut second = tokio::time::interval(POINTS_EVERY);
    let mut heard = Instant::now();
    let reason = 'socket: loop {
        let words: Vec<String> = tokio::select! {
            said = told.recv() => match said {
                Ok(Told::Row(row)) => vec![json!({ "row": row.as_ref() }).to_string()],
                Ok(Told::Status(id)) => watched.filter(|w| *w == id).and_then(|id| status_of(&hub, id)).into_iter().collect(),
                Ok(Told::Rules) => vec![json!({ "rules": true }).to_string()],
                Ok(Told::Cleared) => vec![json!({ "cleared": true }).to_string()],
                Err(RecvError::Lagged(_)) => break TOO_SLOW,
                Err(RecvError::Closed) => break "the service let go of it",
            },
            seen = next_seen(&mut feed) => match seen {
                Ok(seen) => vec![json!({ "event": seen }).to_string()],
                Err(RecvError::Lagged(_)) => break TOO_SLOW,
                Err(RecvError::Closed) => break "the service let go of it",
            },
            came = source.next() => match came {
                Some(Ok(Message::Text(text))) => {
                    heard = Instant::now();
                    let said: Value = serde_json::from_str(text.as_str()).unwrap_or(Value::Null);
                    let mut words = vec![];
                    match said.get("watch") {
                        Some(Value::Null) => watched = None,
                        Some(watch) => {
                            if let Some(id) = watch.as_str().and_then(|w| Uuid::parse_str(w).ok()) {
                                watched = Some(id);
                                words.extend(status_of(&hub, id));
                            }
                        }
                        None => {}
                    }
                    match said.get("feed").and_then(Value::as_bool) {
                        Some(true) if feed.is_none() => {
                            feed = hub.feed();
                            if feed.is_none() && !feed_full {
                                feed_full = true;
                                words.push(json!({ "feedFull": true }).to_string());
                            }
                        }
                        Some(false) => feed = None,
                        _ => {}
                    }
                    words
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "the page closed it",
                Some(Ok(_)) => {
                    heard = Instant::now();
                    vec![]
                }
            },
            _ = status.tick() => watched.and_then(|id| status_of(&hub, id)).into_iter().collect(),
            _ = second.tick() => {
                if values.has_changed().unwrap_or(false) {
                    let _ = values.borrow_and_update();
                    vec![json!({ "points": said_values(&points) }).to_string()]
                } else {
                    vec![]
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > RECHECK * 3 {
                    break "the page no longer answers";
                }
                check.begin();
                if !page.ping().await {
                    break "the page is gone";
                }
                vec![]
            }
            still = check.answer() => {
                if !still {
                    page.close(Some(SIGNED_OUT), &mut source).await;
                    break "the session is over";
                }
                vec![]
            }
            _ = door.stopping() => {
                page.close(Some(GOING_AWAY), &mut source).await;
                break STOPPING;
            }
        };
        for word in words {
            if !page.say(word).await {
                break 'socket TOO_SLOW;
            }
        }
    };
    crate::info!("xrules socket closed {} s={} sent={} {}", crate::log::kv("user", &user), started.elapsed().as_secs(), page.sent, crate::log::kv("reason", reason));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{bench, own, METADATA};

    /// A packet with one object of a class, and a number that tells the packets apart.
    fn seen(time: u64) -> String {
        let class = if time % 2000 < 1000 { "Human" } else { "Vehicle" };
        format!("<m><VideoAnalytics><Frame><Object ObjectId=\"{time}\"><Appearance><Class><Type>{class}</Type></Class></Appearance></Object></Frame></VideoAnalytics></m>")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_a_device_recorded_is_listed_searched_and_tried_and_nothing_recorded_is_empty() {
        let b = bench(crate::live::Limits::default()).await;
        let token = own(&b.live.recorders);
        // A device with no data: the recording server closes the connection.
        assert_eq!(sends(&b.live, &token, METADATA, 9_000_000, 9_000_000, 0).await.unwrap(), json!({ "sends": [], "from": 0, "to": 9_000_000, "packets": 0 }));
        // 4 groups of 10 packets, 100 ms apart: a second of each class in turn.
        b.fake.set(|s| (s.packets, s.packet_xml) = ((0..4u64).map(|g| (0..10).map(|n| 10_000 + g * 1000 + n * 100).collect()).collect(), Some(seen as fn(u64) -> String)));
        let listed = sends(&b.live, &token, METADATA, 99_000, 99_000, 0).await.unwrap();
        assert_eq!((&listed["packets"], &listed["from"]), (&json!(40), &json!(0)));
        assert_eq!(listed["sends"].as_array().unwrap().iter().map(|k| (k["name"].clone(), k["packets"].clone(), k["last"].clone())).collect::<Vec<_>>(), [(json!("Vehicle"), json!(20), json!(13_900)), (json!("Human"), json!(20), json!(12_900))]);
        let sought = Sought { what: Some(What::Object), name: Some("Human".into()), text: "objectid=\"121".into() };
        let found = find(&b.live, &token, METADATA, 99_000, 0, &sought).await.unwrap();
        assert_eq!(found["packets"].as_array().unwrap().iter().map(|p| p["time"].as_i64().unwrap()).collect::<Vec<_>>(), [12_100]);
        assert_eq!(found["older"], Value::Null);
        let node: Node = serde_json::from_value(json!({ "id": "m", "x": 0, "y": 0, "kind": "metadata", "device": METADATA, "where": [{ "path": "Appearance/Class/Type", "is": "is", "value": "human" }], "picks": [{ "name": "class", "path": "Appearance/Class/Type" }], "fires": "always" })).unwrap();
        let Kind::Metadata(watch) = node.kind else { panic!("not the kind") };
        let did = tried(&b.live, &token, &watch, 99_000, 99_000, 0).await.unwrap();
        assert_eq!((&did["starts"], &did["matches"], &did["packets"]), (&json!(20), &json!(20), &json!(40)));
        assert_eq!((&did["times"][0]["time"], &did["times"][0]["values"]), (&json!(12_900), &json!(["class = Human"])));
    }

    #[test]
    fn the_callers_of_hooks_are_counted_and_only_so_many_apart() {
        let mut callers = Callers::default();
        let now = Instant::now();
        assert_eq!((0..CALLS_FROM_ONE + 1).filter(|_| called_from(&mut callers, "192.0.2.1", CALLS_FROM_ONE, now)).count(), CALLS_FROM_ONE as usize);
        for n in 0..HOOK_CALLERS * 3 {
            called_from(&mut callers, &format!("2001:db8::{n:x}"), CALLS_FROM_ONE, now);
        }
        assert_eq!(callers.len(), HOOK_CALLERS + 1);
        assert!(!called_from(&mut callers, "2001:db8::ffff:1", CALLS_FROM_ONE, now), "the ones beyond share one count");
        assert!(called_from(&mut callers, "2001:db8::ffff:1", CALLS_FROM_ONE, now + Duration::from_secs(61)), "a new minute");
        assert!(callers.len() <= 2);
    }
}
