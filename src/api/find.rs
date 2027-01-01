//! `GET /api/find`: one search by name over what the person may see (cameras, devices, groups, views, users,
//! pages of the Configuration, ...), for who has no tree and no smart bar, the assistant above all. Nothing is kept
//! here and no right is decided here: each kind is read the way its own page reads it, through the same handler or
//! the same cache, and filtered by what that filters by (`Me::sees`, the login of who asks, the roles of our own
//! dashboards, alarm views and maps).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use futures::future::join_all;
use serde_json::{json, Value};

use super::{alarmviews, bad, dashboards, devadmin, maps, not_too_often, viewing, ApiError, App, Me, R};
use crate::milestone::Visible;
use crate::report::natural;

/// A search costs Milestone some requests, so a user has this many a minute.
const FINDS_A_MINUTE: u32 = 120;
const Q_AT_MOST: usize = 100;
const LIMIT: usize = 20;
const LIMIT_AT_MOST: usize = 50;
/// How many things of other kinds are named when nothing of the kinds asked for fits.
const OTHERS_AT_MOST: usize = 5;

/// The kinds, in the order that decides between two equally good names.
const KINDS: &[&str] = &["camera", "group", "view", "dashboard", "alarmview", "map", "page", "recorder", "hardware", "microphone", "speaker", "input", "output", "metadata", "user", "role", "usergroup", "xrule", "datapoint", "connector"];

/// The kinds that are devices: the word of the route `/api/devices/{kind}` for each.
const DEVICES: &[(&str, &str)] = &[("camera", "cameras"), ("microphone", "microphones"), ("speaker", "speakers"), ("metadata", "metadata"), ("input", "inputs"), ("output", "outputs")];

/// The pages of the Configuration: (key of `nav.go`, name, where in the tree, administrators only), as `web\js\tree.js`,
/// `viewitems.js` and `maps.js` build the tree. A page that shows one thing (a user, a role, a camera) is that thing's kind.
const PAGES: &[(&str, &str, &str, bool)] = &[
    ("overview", "Overview", "", false),
    ("statistics", "Statistics", "Overview", true),
    ("servers", "Servers", "", false),
    ("recorders", "Recording servers", "Servers", false),
    ("failover", "Failover servers", "Servers", false),
    ("mobile", "Mobile servers", "Servers", false),
    ("devices", "Devices", "", false),
    ("dev:cameras", "Cameras", "Devices", false),
    ("dev:microphones", "Microphones", "Devices", false),
    ("dev:speakers", "Speakers", "Devices", false),
    ("dev:metadata", "Metadata", "Devices", false),
    ("dev:inputs", "Inputs", "Devices", false),
    ("dev:outputs", "Outputs", "Devices", false),
    ("rx", "Rules and events", "", false),
    ("rx:rules", "Rules", "Rules and events", false),
    ("rx:timeprofiles", "Time profiles", "Rules and events", false),
    ("rx:notificationprofiles", "Notification profiles", "Rules and events", false),
    ("rx:userevents", "User-defined events", "Rules and events › Events", false),
    ("rx:analyticsevents", "Analytics events", "Rules and events › Events", false),
    ("rx:genericevents", "Generic events", "Rules and events › Events", false),
    ("rx:alarmdefs", "Alarm definitions", "Rules and events", false),
    ("xrules", "XRules", "Rules and events", true),
    ("xrules/points", "Data points", "Rules and events › XRules", true),
    ("xrules/storage", "Data storage", "Rules and events › XRules", true),
    ("xrules/connectors", "Connectors", "Rules and events › XRules", true),
    ("xrules/sounds", "Sounds", "Rules and events › XRules", true),
    ("viewitems", "Visuals", "", true),
    ("dashboards", "Dashboards", "Visuals", true),
    ("alarmviews", "Alarm views", "Visuals", true),
    ("forums", "Forums", "Visuals", true),
    ("overlays", "Overlays", "Visuals", true),
    ("maps", "Maps", "Visuals", true),
    ("tiles", "Tile Servers", "Visuals › Maps", true),
    ("maplist", "Maps", "Visuals › Maps", true),
    ("security", "Security", "", false),
    ("users:basic", "Basic users", "Security › Users", false),
    ("users:windows", "Windows users", "Security › Users", false),
    ("users:ungrouped", "Not in any group", "Security › Users", true),
    ("groups", "User groups", "Security › Users", true),
    ("roles", "Roles", "Security", false),
    ("works", "Work schedules", "Security", true),
    ("idp", "External identity provider", "Security", true),
    ("system", "System", "", true),
    ("reports", "Reports", "System › OpenXClient", true),
    ("activity", "Activity", "System › OpenXClient", true),
    ("log", "Log", "System › OpenXClient", true),
    ("connection", "General", "System › OpenXClient", true),
    ("assistants", "AI Assistant", "System › OpenXClient", true),
    ("objecttools", "Object Tools", "System › OpenXClient", true),
    ("backup", "Backup", "System › OpenXClient", true),
    ("mslog:audit", "Audit log", "System › Milestone", false),
    ("mslog:system", "System log", "System › Milestone", false),
    ("mslog:rule", "Rule log", "System › Milestone", false),
    ("mslog:events", "Event log", "System › Milestone", true),
    ("licenses", "Licence and system", "System › Milestone", false),
];

#[derive(Clone)]
pub struct Thing {
    pub(super) kind: &'static str,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) at: String,
    /// The id of the hardware of a device (`whereId`): the next question is often about it.
    pub(super) at_id: String,
    pub(super) disabled: bool,
}

impl Thing {
    pub(super) fn new(kind: &'static str, id: &str, name: &str, at: impl Into<String>) -> Thing {
        Thing { kind, id: id.to_string(), name: name.to_string(), at: at.into(), at_id: String::new(), disabled: false }
    }

    fn out(&self) -> Value {
        let mut v = json!({ "kind": self.kind, "id": self.id, "name": self.name, "where": self.at });
        if !self.at_id.is_empty() {
            v["whereId"] = json!(self.at_id);
        }
        if self.disabled {
            v["state"] = json!("disabled");
        }
        v
    }
}

#[derive(Debug)]
struct Ask {
    words: Vec<String>,
    kinds: Vec<&'static str>,
    limit: usize,
    /// Devices that are switched off are left out (`disabled=no`).
    enabled_only: bool,
}

/// `disabled=yes|no` of this search and of `/api/streams`: whether devices that are switched off are left out. Said
/// nothing, they are in, as the page's own reads have it. The error is a sentence.
pub(super) fn leaves_disabled_out(said: Option<&str>) -> Result<bool, &'static str> {
    match said {
        None | Some("yes") => Ok(false),
        Some("no") => Ok(true),
        Some(_) => Err("disabled is yes or no"),
    }
}

/// The error is a sentence.
fn parse(q: &HashMap<String, String>) -> Result<Ask, String> {
    let text = q.get("q").map(|v| v.trim()).unwrap_or("");
    if text.chars().count() > Q_AT_MOST {
        return Err(format!("Search for up to {Q_AT_MOST} characters"));
    }
    let mut kinds = Vec::new();
    for name in q.get("kinds").map(String::as_str).unwrap_or("").split(',').map(str::trim).filter(|k| !k.is_empty()) {
        // "cameras" is taken for "camera": the lists of devices are named so.
        let kind = KINDS.iter().find(|k| **k == name || name.strip_suffix('s') == Some(**k)).ok_or_else(|| format!("The kinds are {}", KINDS.join(", ")))?;
        if !kinds.contains(kind) {
            kinds.push(*kind);
        }
    }
    let words: Vec<String> = text.to_lowercase().split_whitespace().map(String::from).collect();
    if words.is_empty() && kinds.is_empty() {
        return Err("Say what to search for, or name the kinds to list".into());
    }
    if kinds.is_empty() {
        kinds = KINDS.to_vec();
    }
    let limit = match q.get("limit").map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => LIMIT,
        Some(n) => n.parse().ok().filter(|n| (1..=LIMIT_AT_MOST).contains(n)).ok_or_else(|| format!("The limit is a number from 1 to {LIMIT_AT_MOST}"))?,
    };
    let enabled_only = leaves_disabled_out(q.get("disabled").map(String::as_str))?;
    Ok(Ask { words, kinds, limit, enabled_only })
}

/// Whether `word` starts a word of `text`: after a space or a sign, or where letters turn into digits.
fn starts_word(text: &str, word: &str) -> bool {
    let digit = word.starts_with(|c: char| c.is_ascii_digit());
    text.match_indices(word).any(|(i, _)| text.get(..i).and_then(|before| before.chars().next_back()).is_none_or(|b| !b.is_alphanumeric() || (digit && !b.is_ascii_digit())))
}

/// Whether `word` stands in `text` as a word of its own: "1" is in "camera 1", not in "camera 10".
fn whole_word(text: &str, word: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|w| w == word)
}

/// How well a thing fits (the rules of `score` in `smartbar.js`, simplified); None when a word is nowhere. Both
/// texts in small letters.
fn score(name: &str, at: &str, words: &[String]) -> Option<u32> {
    let mut total = 0;
    for w in words {
        let s = if name == w {
            120
        } else if name.starts_with(w.as_str()) {
            100
        } else if starts_word(name, w) {
            70
        } else if name.contains(w.as_str()) {
            40
        } else if starts_word(at, w) {
            20
        } else if at.contains(w.as_str()) {
            10
        } else {
            return None;
        };
        total += s + if s >= 70 && whole_word(name, w) { 10 } else { 0 };
    }
    // The whole name typed comes before every name that only holds its words.
    if !words.is_empty() && called(name, &words.join(" ")) {
        total += 1000;
    }
    Some(total)
}

/// The words of a text: what stands between signs and spaces.
pub(super) fn tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect()
}

/// Whether a thing of this name is called what was typed: the same words in the same order, whatever stands between
/// them ("yard (north)" typed as "yard north"). Both in small letters.
pub(super) fn called(name: &str, typed: &str) -> bool {
    !typed.is_empty() && (name == typed || (tokens(name) == tokens(typed) && !tokens(typed).is_empty()))
}

/// How many letters are put in, taken out or changed to make one word of the other; None beyond `most`.
fn apart(a: &str, b: &str, most: usize) -> Option<usize> {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let here = (before + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            before = std::mem::replace(&mut row[j + 1], here);
        }
    }
    row.last().copied().filter(|n| *n <= most)
}

/// How far a name is from words typed with a mistake; None when a word is near none of the name. A number is never
/// taken for another ("camera 2" is not "camera 3"), nor a word of one or two letters ("b" is not in "bulding a"); a longer word may differ in one
/// letter, from four letters in two, with the first letter right. Both in small letters.
pub(super) fn near(name: &str, typed: &[&str]) -> Option<usize> {
    let words = tokens(name);
    let mut total = 0;
    for w in typed {
        let number = w.chars().any(|c| c.is_ascii_digit());
        let letters = w.chars().count();
        if if number || letters < 3 { words.contains(w) } else { name.contains(w) } {
            continue;
        }
        if number || letters < 3 {
            return None;
        }
        let most = if letters < 4 { 1 } else { 2 };
        total += words.iter().filter(|n| n.chars().next() == w.chars().next() && !n.chars().any(|c| c.is_ascii_digit())).filter_map(|n| apart(w, n, most)).min()?;
    }
    (total > 0).then_some(total)
}

/// The things whose name is close to what was typed, nearest first: asked when nothing has the name.
fn similar(things: &[Thing], words: &[String]) -> Vec<Thing> {
    let typed = words.join(" ");
    let typed = tokens(&typed);
    let mut close: Vec<(usize, &Thing)> = things.iter().filter_map(|t| Some((near(&t.name.to_lowercase(), &typed)?, t))).collect();
    close.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| natural(&a.1.name, &b.1.name)));
    close.into_iter().take(OTHERS_AT_MOST).map(|c| c.1.clone()).collect()
}

/// Without the devices that are switched off. A recording server, a rule of XRules and a connector are no devices and
/// stay, whatever their state: "why did it not run" is asked of one that is off. So does a device whose whole name was
/// typed while no working thing has that name: it was asked for, and without it the working one beside it is taken for
/// it. Says how many of those left out have the name: without it "not found" reads as "there is none".
fn switched_on(things: &mut Vec<Thing>, words: &[String]) -> usize {
    let whole = words.join(" ");
    let is_whole = |t: &Thing| called(&t.name.to_lowercase(), &whole);
    let only_off = !things.iter().any(|t| !t.disabled && is_whole(t));
    let mut named = 0;
    things.retain(|t| {
        let stays = !t.disabled || matches!(t.kind, "recorder" | "xrule" | "connector") || (only_off && is_whole(t));
        if !stays && !words.is_empty() && score(&t.name.to_lowercase(), &t.at.to_lowercase(), words).is_some() {
            named += 1;
        }
        stays
    });
    named
}

/// The best `limit` of what fits, whether there is more, and how many fit.
pub(super) fn ranked(things: Vec<Thing>, words: &[String], limit: usize) -> (Vec<Thing>, bool, usize) {
    let order = |kind: &str| KINDS.iter().position(|k| *k == kind).unwrap_or(KINDS.len());
    let mut hits: Vec<(u32, Thing)> = things.into_iter().filter_map(|t| Some((score(&t.name.to_lowercase(), &t.at.to_lowercase(), words)?, t))).collect();
    // A switched-off thing comes after the working one of the same fit.
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.disabled.cmp(&b.1.disabled)).then_with(|| order(a.1.kind).cmp(&order(b.1.kind))).then_with(|| natural(&a.1.name, &b.1.name)));
    let (more, total) = (hits.len() > limit, hits.len());
    (hits.into_iter().take(limit).map(|h| h.1).collect(), more, total)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

fn pages(admin: bool) -> Vec<Thing> {
    PAGES.iter().filter(|p| admin || !p.3).map(|p| Thing::new("page", p.0, p.1, p.2)).collect()
}

/// A hardware as the reads of the devices name it: its name, its recording server and whether it is on.
struct Hardware {
    name: String,
    recorder: String,
    enabled: bool,
}

/// The devices of one kind out of `/api/devices/{kind}`. Cameras are those `seen` holds, as the tree and the Viewing
/// mode have them; the other kinds are what Milestone lists to the login of who asks, as their page shows them.
fn devices_of(kind: &'static str, answer: &Value, seen: Option<&Visible>, hardware: &HashMap<String, Hardware>) -> Vec<Thing> {
    list(answer, "devices")
        .iter()
        .filter_map(|d| {
            let id = d["id"].as_str()?.to_lowercase();
            if kind == "camera" && seen.is_some_and(|s| !s.cameras.contains(&id)) {
                return None;
            }
            let of = hardware.get(&text(d, "hardwareId").to_lowercase());
            let mut thing = Thing::new(kind, &id, text(d, "name"), of.map(|h| h.name.clone()).unwrap_or_default());
            thing.disabled = d["enabled"] == false || of.is_some_and(|h| !h.enabled);
            if of.is_some() {
                thing.at_id = text(d, "hardwareId").to_lowercase();
            }
            Some(thing)
        })
        .collect()
}

/// The camera groups of `/api/viewing/cameras` (only those with a camera the person sees), each with the way to it.
fn camera_groups(groups: &[Value], path: &str, out: &mut Vec<Thing>) {
    for g in groups {
        out.push(Thing::new("group", &text(g, "id").to_lowercase(), text(g, "name"), path));
        camera_groups(list(g, "groups"), &below(path, text(g, "name")), out);
    }
}

/// The views of `/api/viewing/xprotect`, each with its folders.
fn views(groups: &[Value], path: &str, out: &mut Vec<Thing>) {
    for g in groups {
        let here = below(path, text(g, "name"));
        out.extend(list(g, "views").iter().map(|v| Thing::new("view", text(v, "id"), text(v, "name"), here.clone())));
        views(list(g, "groups"), &here, out);
    }
}

pub(super) fn below(path: &str, name: &str) -> String {
    if path.is_empty() { name.to_string() } else { format!("{path} › {name}") }
}

/// What several kinds are made of, read once.
pub(super) struct Shared {
    seen: Option<Arc<Visible>>,
    hardware: Option<Result<Vec<Value>, ApiError>>,
    by_id: HashMap<String, Hardware>,
    recorders: Option<Result<Vec<crate::recorders::Recorder>, ApiError>>,
    /// The answer of `/api/data`: users, roles and user groups as this person gets them.
    data: Option<Result<Value, ApiError>>,
}

fn again(e: &ApiError) -> ApiError {
    ApiError(e.0, e.1.clone())
}

pub(super) async fn shared(app: &App, me: &Me, wanted: &[&'static str]) -> Shared {
    let any = |of: &[&str]| wanted.iter().any(|k| of.contains(k));
    let devices = any(&["camera", "hardware", "microphone", "speaker", "input", "output", "metadata"]);
    let (seen, hardware, recorders, data) = tokio::join!(
        me.sees(app, false),
        async {
            match devices {
                true => Some(me.client.hardware_all().await.map_err(ApiError::from)),
                false => None,
            }
        },
        async {
            match any(&["recorder", "hardware"]) {
                true => Some(app.conn.recorders().await.map_err(ApiError::from)),
                false => None,
            }
        },
        async {
            match any(&["user", "role", "usergroup"]) {
                true => Some(super::data(State(app.clone()), Extension(me.clone()), Query(HashMap::new())).await.map(|j| j.0)),
                false => None,
            }
        },
    );
    let by_id = hardware
        .iter()
        .flat_map(|r| r.iter().flatten())
        .filter_map(|h| Some((h["id"].as_str()?.to_lowercase(), Hardware { name: text(h, "name").to_string(), recorder: h["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase(), enabled: h["enabled"] != false })))
        .collect();
    Shared { seen, hardware, by_id, recorders, data }
}

pub(super) async fn read(kind: &'static str, app: &App, me: &Me, shared: &Shared) -> Result<Vec<Thing>, ApiError> {
    let seen = shared.seen.as_deref();
    let asked = |a: &Option<Result<Value, ApiError>>| match a {
        Some(Ok(v)) => Ok(v.clone()),
        Some(Err(e)) => Err(again(e)),
        None => Ok(Value::Null),
    };
    // The recording servers this person may see, as `/api/servers` filters them.
    let recorders = || match &shared.recorders {
        Some(Ok(all)) => Ok(all.iter().filter(|r| seen.is_none_or(|s| s.recorders.contains(&r.id.to_lowercase()))).collect::<Vec<_>>()),
        Some(Err(e)) => Err(again(e)),
        None => Ok(Vec::new()),
    };
    if let Some((_, plural)) = DEVICES.iter().find(|d| d.0 == kind) {
        let answer = devadmin::devices(Extension(me.clone()), Path(plural.to_string())).await?.0;
        return Ok(devices_of(kind, &answer, seen, &shared.by_id));
    }
    let mut out = Vec::new();
    match kind {
        "hardware" => {
            if let Some(Err(e)) = &shared.hardware {
                return Err(again(e));
            }
            // Without the recording servers the hardware is still found, only without the name of its server.
            let names: HashMap<String, &str> = recorders().unwrap_or_default().into_iter().map(|r| (r.id.to_lowercase(), r.name.as_str())).collect();
            for (id, h) in shared.by_id.iter().filter(|(id, _)| seen.is_none_or(|s| s.hardware.contains(*id))) {
                let mut thing = Thing::new("hardware", id, &h.name, names.get(&h.recorder).copied().unwrap_or(""));
                thing.disabled = !h.enabled;
                out.push(thing);
            }
        }
        "recorder" => {
            for r in recorders()? {
                let mut thing = Thing::new("recorder", &r.id.to_lowercase(), &r.name, "");
                thing.disabled = !r.enabled;
                out.push(thing);
            }
        }
        "group" => {
            let answer = viewing::cameras(State(app.clone()), Extension(me.clone())).await?.0;
            if answer["groupsUnread"] == true {
                return Err(super::fail(StatusCode::BAD_GATEWAY, "The camera groups could not be read."));
            }
            camera_groups(list(&answer, "groups"), "", &mut out);
        }
        "view" => {
            let answer = viewing::xprotect(Extension(me.clone())).await?.0;
            views(list(&answer, "groups"), "", &mut out);
        }
        "dashboard" => {
            let answer = dashboards::seen(State(app.clone()), Extension(me.clone())).await?.0;
            out.extend(list(&answer, "items").iter().map(|d| Thing::new("dashboard", text(d, "id"), text(d, "name"), "")));
        }
        "alarmview" => {
            let answer = alarmviews::seen(State(app.clone()), Extension(me.clone())).await?.0;
            out.extend(list(&answer, "items").iter().map(|v| Thing::new("alarmview", text(v, "id"), text(v, "name"), "")));
        }
        "map" => {
            let answer = maps::seen(State(app.clone()), Extension(me.clone())).await?.0;
            out.extend(list(&answer, "items").iter().map(|m| Thing::new("map", text(m, "id"), text(m, "name"), if text(m, "kind") == "geo" { "Geographic map" } else { "Floor plan" })));
        }
        "page" => out = pages(me.admin),
        // OpenXClient's own, so only administrators find them (`admin_only` of their routes). Names alone.
        "xrule" if me.admin => {
            out.extend(app.xrules.list().into_iter().map(|r| Thing { disabled: !r.enabled, ..Thing::new("xrule", &r.id.to_string(), &r.name, "") }));
        }
        "datapoint" if me.admin => {
            for p in app.points.list() {
                let of = p.source.and_then(|s| app.connectors.get(s.connector)).map(|c| c.name).unwrap_or_default();
                out.push(Thing::new("datapoint", &p.id.to_string(), &p.name, of));
            }
        }
        "connector" if me.admin => {
            out.extend(app.connectors.list().into_iter().map(|c| Thing { disabled: !c.enabled, ..Thing::new("connector", &c.id.to_string(), &c.name, c.kind.word()) }));
        }
        "user" => {
            let data = asked(&shared.data)?;
            out.extend(list(&data, "users").iter().map(|u| Thing::new("user", text(u, "sid"), text(u, "displayName"), text(u, "account"))));
        }
        "role" => {
            let data = asked(&shared.data)?;
            out.extend(list(&data, "roles").iter().map(|r| Thing::new("role", text(r, "id"), text(r, "name"), "")));
        }
        // Empty for who is no administrator: `/api/data` gives them no user group.
        "usergroup" => {
            let data = asked(&shared.data)?;
            out.extend(list(&data, "groups").iter().map(|g| Thing::new("usergroup", text(g, "id"), text(g, "name"), "")));
        }
        _ => {}
    }
    Ok(out)
}

/// `GET /api/find?q=&kinds=&limit=&disabled=`. A kind that could not be read is named in `unread`, so that "not found" is not
/// taken for "there is none"; only when nothing at all could be read is the request a failure. When nothing of the kinds
/// asked for has the name, `otherKinds` holds the best things of the other kinds that do: a camera is often looked for
/// as hardware, and an empty answer reads as "there is no such thing". `switchedOff` is the number of switched-off devices
/// with the name that `disabled=no` left out. `similar`: nothing has the name, these few of the kinds asked for are
/// called nearly so (`near`).
pub async fn find(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "find", FINDS_A_MINUTE)?;
    let ask = parse(&q).map_err(bad)?;
    let shared = shared(&app, &me, &ask.kinds).await;
    let answers = join_all(ask.kinds.iter().map(|kind| read(kind, &app, &me, &shared))).await;
    let (mut things, mut unread, mut failed, mut got) = (Vec::new(), HashSet::new(), None, false);
    for (kind, answer) in ask.kinds.iter().zip(answers) {
        match answer {
            Ok(found) => {
                got = true;
                things.extend(found);
            }
            // What Milestone does not let this person list is nothing for them, as on the pages.
            Err(e) if e.0 == StatusCode::FORBIDDEN && !me.admin => got = true,
            Err(e) => {
                unread.insert(*kind);
                failed.get_or_insert(e);
            }
        }
    }
    if let (false, Some(e)) = (got, failed) {
        return Err(e);
    }
    let mut unsure = |kinds: &[&str]| unread.extend(ask.kinds.iter().filter(|k| kinds.contains(*k)));
    // Without the hardware, the devices of switched-off hardware stayed in as if they were on.
    if ask.enabled_only && matches!(&shared.hardware, Some(Err(e)) if me.admin || e.0 != StatusCode::FORBIDDEN) {
        unsure(&DEVICES.iter().map(|d| d.0).collect::<Vec<_>>());
    }
    // What the person may see was not read: what is filtered by it may be missing.
    if me.sight_failed().await {
        unsure(&["camera", "group", "hardware", "recorder"]);
    }
    let off = if ask.enabled_only { switched_on(&mut things, &ask.words) } else { 0 };
    let fits = |t: &Thing| score(&t.name.to_lowercase(), &t.at.to_lowercase(), &ask.words).is_some();
    let close = if ask.words.is_empty() || things.iter().any(fits) { Vec::new() } else { similar(&things, &ask.words) };
    let (found, more, total) = ranked(things, &ask.words, ask.limit);
    let mut out = json!({ "things": found.iter().map(Thing::out).collect::<Vec<_>>(), "more": more, "total": total });
    // Nothing has the name, these are called nearly so: a name typed wrong read as "there is none".
    if !close.is_empty() {
        out["similar"] = close.iter().map(Thing::out).collect();
    }
    if off > 0 {
        out["switchedOff"] = json!(off);
    }
    // Several fit and none is called exactly so: said, because the first of them was taken for the one meant.
    let whole = ask.words.join(" ");
    if total > 1 && !whole.is_empty() && !found.iter().any(|t| called(&t.name.to_lowercase(), &whole)) {
        out["several"] = json!(true);
    }
    if found.is_empty() && !ask.words.is_empty() {
        let others = elsewhere(&app, &me, &ask).await;
        if !others.is_empty() {
            out["otherKinds"] = others.iter().map(Thing::out).collect();
        }
    }
    if !unread.is_empty() {
        out["unread"] = json!(ask.kinds.iter().filter(|k| unread.contains(*k)).collect::<Vec<_>>());
    }
    Ok(Json(out))
}

/// What fits among the kinds that were not asked for. A kind that could not be read is left out: this is only a hint.
async fn elsewhere(app: &App, me: &Me, ask: &Ask) -> Vec<Thing> {
    let kinds: Vec<&'static str> = KINDS.iter().filter(|k| !ask.kinds.contains(k)).copied().collect();
    if kinds.is_empty() {
        return Vec::new();
    }
    let shared = shared(app, me, &kinds).await;
    let mut things: Vec<Thing> = join_all(kinds.iter().map(|kind| read(kind, app, me, &shared))).await.into_iter().flatten().flatten().collect();
    if ask.enabled_only {
        switched_on(&mut things, &ask.words);
    }
    ranked(things, &ask.words, OTHERS_AT_MOST).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    fn asked(pairs: &[(&str, &str)]) -> Result<Ask, String> {
        parse(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn names_are_ranked_equal_then_start_then_word_then_inside_then_where() {
        let things = ["Backyard", "Old yard", "Yard two", "yard", "Gate"].iter().map(|n| Thing::new("camera", n, n, if *n == "Gate" { "yard box" } else { "" })).collect();
        let (found, more, _) = ranked(things, &words("yard"), 50);
        assert_eq!(found.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["yard", "Yard two", "Old yard", "Backyard", "Gate"]);
        assert!(!more);
    }

    #[test]
    fn every_word_must_be_found_and_a_whole_number_beats_a_longer_one() {
        assert_eq!(score("camera 1", "", &words("gate 1")), None);
        assert!(score("camera 1", "north gate", &words("gate 1")).is_some());
        assert!(score("camera 1", "", &words("1")) > score("camera 10", "", &words("1")));
        assert!(score("cam12", "", &words("12")) >= Some(70));
    }

    #[test]
    fn a_name_typed_wrong_is_near_the_right_one_and_a_number_never_another() {
        let thing = |name: &str| Thing::new("view", name, name, "");
        let things = [thing("Building A"), thing("Building B"), thing("New View (1 + 3)"), thing("New View (1 x 1)"), thing("bench-role-046"), thing("bench-role-045"), thing("Open X Client test view")];
        let names = |typed: &str| similar(&things, &words(typed)).iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("bulding a"), ["Building A"]);
        assert_eq!(names("buling a"), ["Building A"]);
        // A single letter is a word of the name, not a letter of one.
        assert_eq!(names("builing b"), ["Building B"]);
        assert_eq!(names("new viw (1 + 3)"), ["New View (1 + 3)"]);
        assert_eq!(names("new viw"), ["New View (1 + 3)", "New View (1 x 1)"]);
        assert_eq!(names("bech-role-046"), ["bench-role-046"]);
        assert_eq!(names("open x cint test view"), ["Open X Client test view"]);
        // Too far, a short word, another first letter.
        assert!(names("zzyzx tower 77").is_empty() && names("bx a").is_empty() && names("wuilding a").is_empty());
        assert!(called("gate (192.0.2.9) - output 2", "gate 192.0.2.9 output 2") && !called("gate - output 2", "gate output") && !called("-", "-()"));
        assert_eq!(apart("camra", "camera", 2), Some(1));
        assert_eq!(apart("abc", "xyz", 2), None);
        assert_eq!(asked(&[("q", "x"), ("kinds", "outputs,cameras")]).unwrap().kinds, ["output", "camera"]);
    }

    #[test]
    fn the_answer_is_capped_and_says_so() {
        let things = (0..7).map(|i| Thing::new("camera", &i.to_string(), &format!("Camera {i}"), "")).collect();
        let (found, more, total) = ranked(things, &[], 3);
        assert_eq!((found.len(), more, total), (3, true, 7));
    }

    #[test]
    fn what_is_asked_is_checked() {
        assert!(asked(&[]).is_err());
        assert!(asked(&[("q", "a"), ("limit", "0")]).is_err());
        assert!(asked(&[("q", "a"), ("limit", "51")]).is_err());
        assert!(asked(&[("q", "a"), ("kinds", "camera,nothing")]).is_err());
        assert!(asked(&[("q", &"a".repeat(101))]).is_err());
        let all = asked(&[("q", "North Gate")]).unwrap();
        assert_eq!((all.words, all.kinds.len(), all.limit), (words("north gate"), KINDS.len(), LIMIT));
        assert_eq!(asked(&[("kinds", "role,role")]).unwrap().kinds, ["role"]);
    }

    #[test]
    fn switched_off_devices_are_left_out_only_when_that_is_asked_for() {
        assert!(!asked(&[("q", "a")]).unwrap().enabled_only);
        assert!(!asked(&[("q", "a"), ("disabled", "yes")]).unwrap().enabled_only);
        assert!(asked(&[("q", "a"), ("disabled", "no")]).unwrap().enabled_only);
        assert!(asked(&[("q", "a"), ("disabled", "false")]).is_err());
        let off = |kind: &'static str, id: &str| Thing { disabled: true, ..Thing::new(kind, id, id, "") };
        let mut things = vec![Thing::new("camera", "on", "on", ""), off("camera", "c"), off("hardware", "h"), off("input", "i"), off("recorder", "r"), Thing::new("role", "role", "role", "")];
        assert_eq!(switched_on(&mut things, &[]), 0);
        assert_eq!(things.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["on", "r", "role"]);
    }

    #[test]
    fn pages_of_our_own_are_for_administrators() {
        let of = |admin: bool| pages(admin).into_iter().map(|t| t.id).collect::<Vec<_>>();
        for own in ["groups", "activity", "connection", "xrules", "xrules/points", "xrules/storage", "xrules/connectors", "xrules/sounds", "dashboards", "alarmviews", "forums", "overlays", "mslog:events", "assistants", "objecttools", "backup"] {
            assert!(of(true).iter().any(|k| k == own), "{own}");
            assert!(!of(false).iter().any(|k| k == own), "{own}");
        }
        assert!(of(false).iter().any(|k| k == "roles"));
    }

    #[tokio::test]
    async fn every_failed_reading_names_its_kinds_as_unread() {
        // Camera groups, hardware and the permissions fail; the lists of devices answer. A stand-in of its own for each
        // question: after five failures nothing more is sent to an address for a while, and that would be another refusal.
        let failing = || {
            crate::recorders::tests::stand_in(|head, _| {
                let line = head.lines().next().unwrap_or("").to_string();
                if line.contains("connect/token") {
                    return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
                }
                if ["cameraGroups", "/v1/hardware", "securitynamespaces"].iter().any(|bad| line.contains(bad)) {
                    return (500, "{}".into());
                }
                (200, json!({ "array": [] }).to_string())
            })
        };
        let (app, _) = crate::api::tests::served("find-unread", None, true).await;
        let unread = |name: &'static str, admin: bool, pairs: &'static [(&'static str, &'static str)]| {
            let me = crate::api::tests::sign_in(&app, name, name, admin, &failing());
            let asked = find(State(app.clone()), Extension(me), Query(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()));
            async move { asked.await.map(|answer| answer.0["unread"].clone()) }
        };
        assert_eq!(unread("find-boss-1", true, &[("kinds", "group,page")]).await.unwrap(), json!(["group"]));
        assert_eq!(unread("find-boss-2", true, &[("kinds", "camera,input,page"), ("disabled", "no")]).await.unwrap(), json!(["camera", "input"]));
        assert_eq!(unread("find-boss-3", true, &[("kinds", "camera,page")]).await.unwrap(), Value::Null);
        assert_eq!(unread("find-sub", false, &[("kinds", "camera,page")]).await.unwrap(), json!(["camera"]));
    }

    #[tokio::test]
    async fn a_name_only_another_kind_has_is_found_there_and_said_so() {
        let milestone = crate::recorders::tests::stand_in(|head, _| {
            let line = head.lines().next().unwrap_or("").to_string();
            if line.contains("connect/token") {
                return (200, json!({ "access_token": "t", "expires_in": 3600 }).to_string());
            }
            let array = if line.contains("/v1/cameras?") { json!([{ "id": "C1", "name": "North Gate", "enabled": true }, { "id": "C2", "name": "North Gate old", "enabled": false }]) } else { json!([]) };
            (200, json!({ "array": array }).to_string())
        });
        let (app, _) = crate::api::tests::served("find-other-kinds", None, true).await;
        let me = crate::api::tests::sign_in(&app, "find-other", "find-other", true, &milestone);
        let answer = |pairs: &'static [(&'static str, &'static str)]| {
            let asked = find(State(app.clone()), Extension(me.clone()), Query(pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()));
            // Boxed: with every question of this test the future of the test grew past the stack of its thread.
            async move { Box::pin(asked).await.unwrap().0 }
        };
        let said = answer(&[("q", "north gate"), ("kinds", "hardware"), ("disabled", "no")]).await;
        assert_eq!((&said["things"], &said["otherKinds"]), (&json!([]), &json!([{ "kind": "camera", "id": "c1", "name": "North Gate", "where": "" }])), "{said}");
        // The switched-off camera of the name is counted where it was left out, and only there.
        let said = answer(&[("q", "north gate"), ("kinds", "camera"), ("disabled", "no")]).await;
        assert_eq!((said["things"].as_array().map(Vec::len), &said["switchedOff"]), (Some(1), &json!(1)), "{said}");
        // Its whole name typed, the switched-off one is given all the same, and said to be off.
        // Beside a working one of the same name it stays out; several that fit without one called so are said.
        assert_eq!(answer(&[("q", "north"), ("kinds", "camera")]).await["several"], json!(true));
        assert!(answer(&[("q", "north gate"), ("kinds", "camera")]).await.get("several").is_none());
        let said = answer(&[("q", "North Gate OLD"), ("kinds", "camera"), ("disabled", "no")]).await;
        assert_eq!((&said["things"][0]["id"], &said["things"][0]["state"], said.get("switchedOff")), (&json!("c2"), &json!("disabled"), None), "{said}");
        let said = answer(&[("q", "north gate"), ("kinds", "camera")]).await;
        assert_eq!((said["things"].as_array().map(Vec::len), said.get("switchedOff")), (Some(2), None), "{said}");
        // Nothing is said of other kinds when something was found, when nothing has the name, and when all kinds were asked.
        for pairs in [&[("q", "north gate"), ("kinds", "camera")] as &'static [(&str, &str)], &[("q", "south gate"), ("kinds", "hardware")], &[("q", "south gate")], &[("kinds", "hardware")]] {
            let said = answer(pairs).await;
            assert!(said.get("otherKinds").is_none(), "{pairs:?}: {said}");
        }
    }

    #[tokio::test]
    async fn rules_data_points_and_connectors_are_found_by_administrators_alone_with_no_address() {
        let (app, _) = crate::api::tests::served("find-xrules", None, true).await;
        app.xrules.save(crate::xrules::Rule { id: uuid::Uuid::new_v4(), name: "Gate watch".into(), enabled: false, modified: Default::default(), nodes: vec![], wires: vec![] }).unwrap();
        app.connectors.add("Gate meter".into(), false, crate::connectors::Kind::Modbus { host: "192.0.2.7".into(), port: 502 }).unwrap();
        let asked = |name: &'static str, admin: bool| {
            let me = crate::api::tests::sign_in(&app, name, name, admin, "http://127.0.0.1:9");
            let q = [("q", "gate"), ("kinds", "xrule,datapoint,connector"), ("disabled", "no")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let found = find(State(app.clone()), Extension(me), Query(q));
            async move { found.await.unwrap().0 }
        };
        let said = asked("find-xr-boss", true).await;
        let things: Vec<(&str, &str, &str, &str)> = list(&said, "things").iter().map(|t| (text(t, "kind"), text(t, "name"), text(t, "where"), text(t, "state"))).collect();
        // Switched off, and still found: they are no devices.
        assert!(things.contains(&("xrule", "Gate watch", "", "disabled")), "{said}");
        assert!(things.contains(&("connector", "Gate meter", "Modbus", "disabled")), "{said}");
        // "gate" is in the place of the points of that connector.
        assert!(things.contains(&("datapoint", "Connected", "Gate meter", "")), "{said}");
        assert!(!said.to_string().contains("192.0.2.7"), "{said}");
        assert_eq!(list(&asked("find-xr-sub", false).await, "things"), &[] as &[Value]);
    }

    #[test]
    fn cameras_a_person_does_not_see_are_not_found() {
        let answer = json!({ "devices": [{ "id": "AA", "name": "Seen", "enabled": true, "hardwareId": "H" }, { "id": "bb", "name": "Hidden", "enabled": true, "hardwareId": "H" }] });
        let hardware = HashMap::from([("h".to_string(), Hardware { name: "Box".into(), recorder: String::new(), enabled: false })]);
        let seen = Visible { cameras: HashSet::from(["aa".to_string()]), ..Default::default() };
        let found = devices_of("camera", &answer, Some(&seen), &hardware);
        assert_eq!(found.iter().map(Thing::out).collect::<Vec<_>>(), [json!({ "kind": "camera", "id": "aa", "name": "Seen", "where": "Box", "whereId": "h", "state": "disabled" })]);
        assert_eq!(devices_of("camera", &answer, None, &hardware).len(), 2);
    }
}
