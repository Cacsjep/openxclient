//! Rules of Milestone, read and written with the signed-in user's own login, and what a link of
//! a rule, an alarm definition or a time profile may name (`things`).
//!
//! A rule is never sent a part of its structure (measured on 2026 R2: one PATCH that gave a rule a
//! stop type without a stop action made every reading of `rules` fail, AGENTS.md section 7). So:
//! a look-ahead (`POST rules?definitions`) never carries a stop type, and Milestone cannot take it
//! as complete; a rule is written whole after it was checked here: the start part against a
//! look-ahead of it (every key Milestone asks, every value by its definition, no empty text, which
//! Milestone takes for missing), the stop part against the stop types Milestone offers for that
//! start and against the measured table of stop actions (`rule_stops.json`), or, for an action of a
//! plug-in, against what the look-ahead names for it as a start action. Name, description and
//! the switch alone may be written by themselves. Every write is followed by a reading of the rule.
//! A rule that is to be off is made held back by conditions that are never true, switched off,
//! and only then given its own conditions: it is never live.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use axum::extract::{Path, Query, State};
use axum::http::{header, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::{json, Map, Value};

use super::events::{guid, value_ok};
use super::{bad, conflict, fail, not_found, note, note_refused, refused, said, shown, ApiError, App, Me, NAME_AT_MOST, R};
use crate::milestone::MsError;

/// What a picker may list, and where Milestone lists it. `{of}` is the camera or video wall the
/// thing belongs to. Only these are asked: a kind that is not here is not listed.
const LISTED: &[(&str, &str)] = &[
    ("cameras", "cameras?disabled"),
    ("microphones", "microphones?disabled"),
    ("speakers", "speakers?disabled"),
    ("metadata", "metadata?disabled"),
    ("inputEvents", "inputEvents?disabled"),
    ("outputs", "outputs?disabled"),
    ("hardware", "hardware?disabled"),
    ("recordingServers", "recordingServers"),
    ("timeProfiles", "timeProfiles"),
    ("userDefinedEvents", "userDefinedEvents"),
    ("genericEvents", "genericEvents?disabled"),
    ("analyticsEvents", "analyticsEvents"),
    ("mailNotificationProfiles", "mailNotificationProfiles"),
    ("videoWalls", "videoWalls"),
    ("childSites", "childSites"),
    ("matrix", "matrix"),
    ("ptzPresets", "cameras/{of}/ptzPresets"),
    ("patrollingProfiles", "cameras/{of}/patrollingProfiles"),
    ("monitors", "videoWalls/{of}/monitors"),
    ("videoWallPresets", "videoWalls/{of}/videoWallPresets"),
];

/// Device groups are a tree: listed flat, each with the groups above it.
const GROUPS: &[&str] = &["cameraGroups", "microphoneGroups", "speakerGroups", "metadataGroups", "inputEventGroups", "outputGroups"];

fn flatten(list: &[Value], kind: &str, above: &str, out: &mut Vec<Value>) {
    for g in list {
        let name = g["name"].as_str().unwrap_or("").to_string();
        out.push(json!({ "id": g["id"], "name": name, "sub": above }));
        let inside = if above.is_empty() { name.clone() } else { format!("{above} › {name}") };
        flatten(g[kind].as_array().map(Vec::as_slice).unwrap_or(&[]), kind, &inside, out);
    }
}

/// Things Milestone lists only under something else, listed flat with `sub` saying where they are:
/// layouts under their layout groups, archives under the storages of each recording server.
/// Measured on 2026 R2: `GET layouts` and `GET archiveStorages` answer 400 and name the prefix they
/// need; `layoutGroups?includeChildren=layouts(id,name)` names every layout in one request.
/// `None` for any other kind.
async fn nested(me: &Me, kind: &str) -> Option<Result<Vec<Value>, MsError>> {
    let item = |x: &Value, sub: String| json!({ "id": x["id"], "name": x["name"].as_str().or(x["displayName"].as_str()).unwrap_or(""), "sub": sub, "off": false });
    match kind {
        "layouts" => Some(me.client.call(Method::GET, "layoutGroups?includeChildren=layouts(id,name)", None).await.map(|read| {
            let groups = read["array"].as_array().map(Vec::as_slice).unwrap_or(&[]);
            groups.iter().flat_map(|g| g["layouts"].as_array().into_iter().flatten().map(|l| item(l, g["name"].as_str().or(g["displayName"].as_str()).unwrap_or("").to_string()))).collect()
        })),
        // One request of the page costs 1 + servers + storages readings at Milestone: kept a minute per login (`ARCHIVES_FOR`).
        "archiveStorages" => Some(async {
            if let Some(Value::Array(kept)) = kept_now(&me.client, ARCHIVES) {
                return Ok(kept);
            }
            let began = reading_begins(&me.client);
            let servers = me.client.call(Method::GET, "recordingServers", None).await?;
            let servers = servers["array"].as_array().cloned().unwrap_or_default();
            // Measured on 2026 R2: `includeChildren=archiveStorages` on the list of storages leaves the archives out, so each
            // storage is asked for its own.
            let reads = servers.iter().filter_map(|r| guid(r["id"].as_str()?, "a recording server").ok().map(|id| (r, id))).map(|(r, id)| async move {
                let storages = me.client.call(Method::GET, &format!("recordingServers/{id}/storages"), None).await?;
                let server = r["name"].as_str().unwrap_or("");
                let mut out = vec![];
                for s in storages["array"].as_array().into_iter().flatten() {
                    let Some(sid) = s["id"].as_str().and_then(|sid| guid(sid, "a storage").ok()) else { continue };
                    let archives = me.client.call(Method::GET, &format!("storages/{sid}/archiveStorages"), None).await?;
                    let sub = format!("{server} › {}", s["name"].as_str().unwrap_or(""));
                    out.extend(archives["array"].as_array().into_iter().flatten().map(|a| item(a, sub.clone())));
                }
                Ok::<_, MsError>(out)
            });
            let mut out = vec![];
            for one in futures::future::join_all(reads).await {
                out.extend(one?);
            }
            keep(&me.client, ARCHIVES, &Value::Array(out.clone()), began);
            Ok(out)
        }.await),
        _ => None,
    }
}

/// `GET /api/rules/things/{type}?of=cameras/<id>`: id and name of everything of one kind, with
/// the user's own login (Milestone lists what they may read).
pub async fn things(Extension(me): Extension<Me>, Path(kind): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    super::not_too_often(&me.user, "rule picker lists", LISTS_A_MINUTE)?;
    let mut out = vec![];
    // The sources of an external event (a user-defined one) are one thing, "external", offered by the page itself.
    if kind == "externals" {
        return Ok(Json(json!({ "items": [] })));
    }
    if GROUPS.contains(&kind.as_str()) {
        let tree = me.client.call(Method::GET, &format!("{kind}?includeChildren={kind}"), None).await?;
        flatten(tree["array"].as_array().map(Vec::as_slice).unwrap_or(&[]), &kind, "", &mut out);
        return Ok(Json(json!({ "items": out })));
    }
    // Plug-in items and kinds: Milestone does not say of which kind a link of a plug-in's action
    // must be, so every item is offered, under the kind and plug-in it belongs to.
    if kind == "mipItems" || kind == "mipKinds" {
        let things = plugin_things(&me).await.ok_or_else(|| fail(StatusCode::BAD_GATEWAY, "Milestone did not list its plug-in items."))?;
        let kinds = &things["kinds"];
        let words = |k: &Value| match (k["name"].as_str(), k["plugin"].as_str()) {
            (Some(n), Some(p)) if n != p => format!("{p} › {n}"),
            (Some(n), _) => n.to_string(),
            _ => String::new(),
        };
        let list = if kind == "mipItems" { &things["items"] } else { kinds };
        for x in list.as_object().into_iter().flatten().map(|(_, x)| x) {
            let sub = if kind == "mipItems" { x["kind"].as_str().map(|k| words(&kinds[k])).unwrap_or_default() } else { x["plugin"].as_str().unwrap_or("").to_string() };
            let mut one = json!({ "id": x["id"], "name": x["name"], "sub": sub, "off": false });
            // An item says its kind, so the picker can keep to the kinds an event can come from.
            if kind == "mipItems" {
                one["kind"] = x["kind"].clone();
            }
            out.push(one);
        }
        return Ok(Json(json!({ "items": out })));
    }
    if let Some(read) = nested(&me, &kind).await {
        return Ok(Json(json!({ "items": read? })));
    }
    let (_, path) = LISTED.iter().find(|(k, _)| *k == kind).ok_or_else(|| bad("Milestone's list of these is not read here"))?;
    let path = if path.contains("{of}") {
        let of = q.get("of").map(String::as_str).unwrap_or("");
        let (owner, id) = of.split_once('/').ok_or_else(|| bad("Choose what it belongs to first"))?;
        let id = super::events::guid(id, "a camera or a video wall")?;
        if !(owner == "cameras" && path.starts_with("cameras/") || owner == "videoWalls" && path.starts_with("videoWalls/")) {
            return Err(bad("Choose what it belongs to first"));
        }
        path.replace("{of}", &id)
    } else {
        path.to_string()
    };
    let read = me.client.call(Method::GET, &path, None).await?;
    for x in read["array"].as_array().into_iter().flatten() {
        let name = x["name"].as_str().or(x["displayName"].as_str()).unwrap_or("").to_string();
        let sub = x["hostName"].as_str().or(x["address"].as_str()).unwrap_or("");
        // `off`: switched off in Milestone; the picker hides it until asked to show it.
        out.push(json!({ "id": x["id"], "name": name, "sub": sub, "off": x["enabled"] == json!(false) }));
    }
    Ok(Json(json!({ "items": out })))
}


/// Where the things a link may name are listed, for their names: the same lists as `things`
/// without those that belong to a camera or a video wall.
fn list_of(kind: &str) -> Option<&'static str> {
    LISTED.iter().find(|(k, p)| *k == kind && !p.contains("{of}")).map(|(_, p)| *p)
}

/// Ids that mean something of their own wherever a rule names them (the page names them itself):
/// the device of the event, the devices of the metadata, "external" and the built-in "All …" groups.
const BUILT_IN: &[&str] = &["00000000-0000-0000-0000-000000000000", "11111111-1111-1111-1111-111111111111", "e8bd6cee-1119-4296-ba91-e3803e2c591e",
    "0e1b0ad3-f67c-4d5f-b792-4bd6c3cf52f8", "76d123cb-1e0e-4a2a-bdd5-e4b4b2894614", "d92e5c68-f712-49d7-a99d-f88256645d5a", "875b442c-9e07-4359-8a70-4b64f21e356e"];

/// The name of one of Milestone's own "All …" groups in `BUILT_IN`, in the page's words (`ALL_GROUPS` of `web\js\fields.js`).
/// The ids before them mean something else in each place, which the page says.
fn all_group_name(id: &str) -> Option<&'static str> {
    BUILT_IN.iter().skip(3).zip(["All cameras", "All microphones", "All speakers", "All metadata"]).find(|(group, _)| **group == id).map(|(_, name)| name)
}

/// One thing of a kind, as a sentence says it: "camera", "camera group".
fn one_of(kind: &str) -> &'static str {
    match kind {
        "cameras" => "camera", "microphones" => "microphone", "speakers" => "speaker", "metadata" => "metadata device", "inputEvents" => "input", "outputs" => "output",
        "hardware" => "hardware", "recordingServers" => "recording server", "timeProfiles" => "time profile", "userDefinedEvents" => "user-defined event",
        "genericEvents" => "generic event", "analyticsEvents" => "analytics event", "mailNotificationProfiles" => "notification profile", "videoWalls" => "video wall",
        "childSites" => "site", "cameraGroups" => "camera group", "microphoneGroups" => "microphone group", "speakerGroups" => "speaker group",
        "metadataGroups" => "metadata group", "inputEventGroups" => "input group", "outputGroups" => "output group", "mipKinds" => "plug-in kind",
        "patrollingProfiles" => "patrolling profile", "layouts" => "layout", "archiveStorages" => "archive", "matrix" => "Matrix recipient", "monitors" => "monitor",
        "unknown" => "source", _ => "item",
    }
}

/// The names of what links name, by id in small letters: each kind that appears is read once;
/// device groups come with the groups above them. And `why` for what has no name: by id in small letters, the sentence that says why
/// Milestone cannot name it. Said only where the list that would name it was read whole, so a
/// failed reading is never taken for a deleted thing. Plug-in items and kinds (`mipItems`,
/// `mipKinds`, and the sources Milestone calls `unknown`) are named from `plugin_things`.
pub(crate) async fn names_and_why(me: &Me, links: &[Value]) -> (Map<String, Value>, Map<String, Value>) {
    let (names, why, _) = names_why_and_lists(me, links).await;
    (names, why)
}

/// `names_and_why`, and the lists it read whole: by kind, the name of every item by id in small
/// letters (for `mipItems`, `mipKinds` and `unknown`, the plug-in items, kinds or both).
pub(crate) async fn names_why_and_lists(me: &Me, links: &[Value]) -> (Map<String, Value>, Map<String, Value>, HashMap<String, Map<String, Value>>) {
    let mut kinds: Vec<String> = links.iter().filter_map(|l| l["type"].as_str().map(String::from)).filter(|k| !matches!(k.as_str(), "mipItems" | "mipKinds" | "unknown")).collect();
    kinds.sort();
    kinds.dedup();
    let reads = kinds.iter().map(|kind| async move {
        if GROUPS.contains(&kind.as_str()) {
            let tree = me.client.call(Method::GET, &format!("{kind}?includeChildren={kind}"), None).await.ok()?;
            let mut out = vec![];
            flatten(tree["array"].as_array().map(Vec::as_slice).unwrap_or(&[]), kind, "", &mut out);
            return Some((kind.clone(), out));
        }
        // A patrolling profile is listed under its camera only, a monitor under its video wall; Milestone also gives each by its id.
        if kind == "patrollingProfiles" || kind == "monitors" {
            let mut ids: Vec<String> = links.iter().filter(|l| l["type"] == kind.as_str()).filter_map(|l| guid(l["id"].as_str()?, "an item").ok()).filter(|id| !BUILT_IN.contains(&id.as_str())).collect();
            ids.sort();
            ids.dedup();
            let mut out = vec![];
            for id in ids {
                match me.client.item(kind, &id).await {
                    Ok(item) => out.push(item),
                    Err(e) if e.status == Some(404) => {}
                    Err(_) => return None,
                }
            }
            return Some((kind.clone(), out));
        }
        if let Some(read) = nested(me, kind).await {
            return Some((kind.clone(), read.ok()?));
        }
        let read = me.client.call(Method::GET, list_of(kind)?, None).await.ok()?;
        Some((kind.clone(), read["array"].as_array().cloned().unwrap_or_default()))
    });
    let plugins = links.iter().any(|l| matches!(l["type"].as_str(), Some("mipItems" | "mipKinds" | "unknown")));
    let (lists, things) = tokio::join!(futures::future::join_all(reads), async { if plugins { plugin_things(me).await } else { None } });
    let mut names = Map::new();
    let mut read_whole: Vec<String> = vec![];
    let mut whole: HashMap<String, Map<String, Value>> = HashMap::new();
    for (kind, list) in lists.into_iter().flatten() {
        let of_kind = whole.entry(kind.clone()).or_default();
        read_whole.push(kind);
        for x in list {
            // A generic event is named by its `shadowId` where it is a source of alarms or events.
            for id in ["id", "shadowId"].into_iter().filter_map(|key| x[key].as_str()) {
                if let Some(name) = x["name"].as_str().or(x["displayName"].as_str()) {
                    names.insert(id.to_lowercase(), json!(name));
                    of_kind.insert(id.to_lowercase(), json!(name));
                }
            }
        }
    }
    if let Some(t) = &things {
        for kind in ["mipItems", "mipKinds", "unknown"].into_iter().filter(|k| links.iter().any(|l| l["type"] == *k)) {
            let mut of_kind = Map::new();
            for part in ["items", "kinds"].into_iter().filter(|p| kind == "unknown" || (*p == "items") == (kind == "mipItems")) {
                for id in t[part].as_object().into_iter().flatten().map(|(id, _)| id) {
                    if let Some(name) = plugin_name(t, id) {
                        of_kind.insert(id.clone(), json!(name));
                    }
                }
            }
            whole.insert(kind.to_string(), of_kind);
        }
        for l in links.iter().filter(|l| matches!(l["type"].as_str(), Some("mipItems" | "mipKinds" | "unknown"))) {
            if let Some(id) = l["id"].as_str().map(str::to_lowercase) {
                if let Some(name) = plugin_name(t, &id) {
                    names.insert(id, json!(name));
                }
            }
        }
    }
    let mut why = Map::new();
    for l in links {
        let (Some(kind), Some(id)) = (l["type"].as_str(), l["id"].as_str().map(str::to_lowercase)) else { continue };
        if let Some(name) = all_group_name(&id) {
            names.insert(id, json!(name));
            continue;
        }
        if names.contains_key(&id) || BUILT_IN.contains(&id.as_str()) || why.contains_key(&id) {
            continue;
        }
        // Links of another type naming the same id name it there (measured: "All cameras" as `unknown`).
        if links.iter().any(|o| o["type"] != kind && o["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&id))) {
            continue;
        }
        let plugin = matches!(kind, "mipItems" | "mipKinds" | "unknown");
        if plugin && things.is_none() || !plugin && !read_whole.iter().any(|k| k == kind) {
            continue;
        }
        let what = one_of(kind);
        names.insert(id.clone(), json!(format!("Unknown {what}")));
        why.insert(id, json!(match kind {
            "unknown" => "Milestone does not say what this source is, and has nothing of this id: it was deleted, or you may not see it.".to_string(),
            "mipItems" => "Milestone has nothing of this id: it was deleted, or you may not see it.".to_string(),
            _ => format!("Milestone has no {what} of this id: it was deleted, or you may not see it."),
        }));
    }
    (names, why, whole)
}

/// The plug-in items and kinds of Milestone (`mipItems`, `mipKinds`), each read whole once with
/// the user's own login and kept five minutes: `{items: {id: {id, name, kind}}, kinds: {id: {id, name,
/// plugin}}}`, ids in small letters. Measured on 2026 R2: `GET mipItems` lists the items of every
/// kind (84, 123 KB, 0.2 to 0.4 s) and `GET mipKinds` every kind (123, 14 ms); only ids and names are kept.
pub(crate) async fn plugin_things(me: &Me) -> Option<Value> {
    kept(&me.client, "pluginThings", async {
        let (items, kinds) = tokio::join!(me.client.call(Method::GET, "mipItems?disabled", None), me.client.call(Method::GET, "mipKinds", None));
        let (items, kinds) = (items.ok()?, kinds.ok()?);
        let text = |v: &Value, keys: &[&str]| keys.iter().find_map(|k| v[*k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from));
        let mut out_items = Map::new();
        for x in items["array"].as_array().into_iter().flatten() {
            if let (Some(id), Some(name)) = (text(x, &["Id", "id"]), text(x, &["displayName", "Name", "name"])) {
                out_items.insert(id.to_lowercase(), json!({ "id": id, "name": name, "kind": x["FQID"]["Kind"].as_str().map(str::to_lowercase) }));
            }
        }
        let mut out_kinds = Map::new();
        for x in kinds["array"].as_array().into_iter().flatten() {
            if let (Some(id), Some(name)) = (text(x, &["id"]), text(x, &["displayName", "name"])) {
                out_kinds.insert(id.to_lowercase(), json!({ "id": id, "name": name, "plugin": text(x, &["pluginName"]) }));
            }
        }
        Some(json!({ "items": out_items, "kinds": out_kinds }))
    }).await
}

/// The name of a plug-in item, or of a plug-in kind with its plug-in ("Subscriber (Commend)").
fn plugin_name(things: &Value, id: &str) -> Option<String> {
    if let Some(name) = things["items"][id]["name"].as_str() {
        return Some(name.to_string());
    }
    let kind = &things["kinds"][id];
    let name = kind["name"].as_str()?;
    Some(match kind["plugin"].as_str().filter(|p| *p != name) {
        Some(plugin) => format!("{name} ({plugin})"),
        None => name.to_string(),
    })
}

/// The plug-in a link names, or the plug-in of the kind of the item it names.
pub(crate) fn plugin_of(things: &Value, id: &str) -> Option<String> {
    let id = id.to_lowercase();
    let kind = things["items"][&id]["kind"].as_str().map(String::from).unwrap_or(id);
    things["kinds"][&kind]["plugin"].as_str().map(String::from)
}

/// Why an event has no name: the plug-in of its sources, when they belong to one, does not offer it.
pub(crate) fn why_no_event(things: Option<&Value>, sources: &Value) -> String {
    let plugin = things.and_then(|t| sources.as_array().into_iter().flatten().chain(std::iter::once(sources)).find_map(|l| l["id"].as_str().and_then(|id| plugin_of(t, id))));
    match plugin {
        Some(p) => format!("Milestone does not list the events of the plug-in “{p}”, so it cannot name this one."),
        None => "Milestone lists no event of this id: it was deleted, or it belongs to a plug-in that does not offer its events.".into(),
    }
}

/// The kinds whose items an alarm definition may name as `mipItems`, and where they are listed.
pub(crate) const ITEM_KINDS: &[(&str, &str)] = &[("userDefinedEvents", "userDefinedEvents"), ("inputEvents", "inputEvents?disabled"), ("outputs", "outputs?disabled"), ("genericEvents", "genericEvents?disabled"), ("analyticsEvents", "analyticsEvents")];

/// What an id that Milestone writes back as `mipItems` really is, and its name: both by id (and
/// `shadowId`, by which alarm definitions name a generic event) in small letters, from one reading
/// of each kind. Measured on 2026 R2: an alarm definition made with
/// `{"type":"userDefinedEvents",…}` reads its lists back as `mipItems`, and refuses every PATCH ("…
/// is out of range") until they are sent again with the real kind.
pub(crate) async fn items_known(me: &Me) -> (HashMap<String, &'static str>, Map<String, Value>) {
    let reads = ITEM_KINDS.iter().map(|(kind, path)| async move { (*kind, me.client.call(Method::GET, path, None).await.ok()) });
    let (mut kinds, mut names) = (HashMap::new(), Map::new());
    for (kind, read) in futures::future::join_all(reads).await {
        for x in read.as_ref().and_then(|r| r["array"].as_array()).into_iter().flatten() {
            let name = x["name"].as_str().or(x["displayName"].as_str());
            for key in ["id", "shadowId"] {
                if let Some(id) = x[key].as_str() {
                    kinds.insert(id.to_lowercase(), kind);
                    if let Some(name) = name {
                        names.insert(id.to_lowercase(), json!(name));
                    }
                }
            }
        }
    }
    (kinds, names)
}

/// Links of `mipItems` with their real kind, where it is known.
pub(crate) fn real_kinds(list: &Value, kinds: &HashMap<String, &'static str>) -> Value {
    match list {
        Value::Array(links) => Value::Array(links.iter().map(|l| match (l["type"].as_str(), l["id"].as_str()) {
            (Some("mipItems"), Some(id)) => match kinds.get(&id.to_lowercase()) {
                Some(kind) => json!({ "type": kind, "id": id }),
                None => l.clone(),
            },
            _ => l.clone(),
        }).collect()),
        other => other.clone(),
    }
}

// ---------- the rules

/// The conditions of a rule; each may have keys of its own below it ("timeOfDayBetween.StartTime").
const CONDITIONS: &[&str] = &["always", "withinTimeProfile", "outsideTimeProfile", "timeOfDayBetween", "daysOfWeek", "withinWindow", "failoverActive", "failoverInactive"];
const START: &[&str] = &["name", "description", "startRuleType", "startEventGroup", "startEventType", "startEventSources", "startActions"];
const STOP: &[&str] = &["stopRuleType", "stopEventGroup", "stopEventType", "stopEventSources", "timerTime", "stopActions"];
/// Measured on 2026 R2: what Milestone answers for any reading of `rules` once one rule is stored
/// in a shape it cannot read back.
const UNREADABLE: &str = "Parameter name: source";
const STORED: &str = "rules.unreadable";
pub(crate) const ZERO: &str = "00000000-0000-0000-0000-000000000000";

fn word_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':' || b == b'-' || b == b'_')
}
fn is_condition(key: &str) -> bool {
    match key.split_once('.') {
        None => CONDITIONS.contains(&key),
        Some((parent, sub)) => CONDITIONS.contains(&parent) && word_ok(sub),
    }
}
/// "start.SetBookmark.Header" → ("SetBookmark", "Header").
fn action_key<'a>(key: &'a str, side: &str) -> Option<(&'a str, &'a str)> {
    let rest = key.strip_prefix(side)?.strip_prefix('.')?;
    let (action, param) = rest.rsplit_once('.')?;
    (word_ok(action) && word_ok(param)).then_some((action, param))
}
fn is_start(key: &str) -> bool {
    START.contains(&key) || is_condition(key) || action_key(key, "start").is_some() || key.strip_prefix("schedule.").is_some_and(|s| s.split('.').all(word_ok))
}
fn is_stop(key: &str) -> bool {
    STOP.contains(&key) || action_key(key, "stop").is_some()
}

/// The stop actions as measured: `{action: {display, params: {key: {def, default}}}}`.
fn stops() -> &'static Value {
    static TABLE: OnceLock<Value> = OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(include_str!("rule_stops.json")).unwrap_or(Value::Null))
}

/// The item of an answer, without its `relations`.
pub(crate) fn data(v: &Value) -> Value {
    let mut d = v.get("data").cloned().unwrap_or(Value::Null);
    if let Some(o) = d.as_object_mut() {
        o.remove("relations");
    }
    d
}

fn is_unreadable(e: &MsError) -> bool {
    e.message.contains(UNREADABLE)
}

/// The rules this service wrote and Milestone could then not read: `[{id, name}]`.
fn remembered(app: &App) -> Vec<Value> {
    app.store.setting(STORED).and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok()).unwrap_or_default()
}
fn remember(app: &App, id: &str, name: &str, keep: bool) {
    let mut list: Vec<Value> = remembered(app).into_iter().filter(|x| x["id"].as_str() != Some(id)).collect();
    if keep {
        list.push(json!({ "id": id, "name": name }));
    }
    app.store.set_setting(STORED, &Value::Array(list).to_string());
}

fn unreadable_error(app: &App, name: &str) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("Milestone cannot read its rules since the rule “{name}” was written. An administrator can remove that rule here."), "unreadable": remembered(app) }))
}

/// Milestone cannot read its rules, found by a reading that is no write's: no rule is blamed (any
/// one of them may be the cause), only those this service knows to be unreadable are named.
fn cannot_read(app: &App) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, json!({ "error": "Milestone cannot read its rules: one of them is stored in a shape it cannot read back.", "unreadable": remembered(app) }))
}

/// A rule read before it is changed, copied or deleted.
async fn read_rule(app: &App, me: &Me, id: &str) -> Result<Value, ApiError> {
    match me.client.call(Method::GET, &format!("rules/{id}"), None).await {
        Ok(v) => Ok(data(&v)),
        Err(e) if is_unreadable(&e) => Err(cannot_read(app)),
        Err(e) if e.status == Some(404) => Err(not_found("This rule")),
        Err(e) => Err(e.into()),
    }
}

/// Whether Milestone can read its rules now, before a new one is made: a rule that cannot be read
/// right after it was written is then known to be the cause.
async fn rules_readable(app: &App, me: &Me) -> Result<Vec<Value>, ApiError> {
    match me.client.call(Method::GET, "rules?disabled", None).await {
        Ok(read) => Ok(read["array"].as_array().cloned().unwrap_or_default()),
        Err(e) if is_unreadable(&e) => Err(cannot_read(app)),
        Err(e) => Err(e.into()),
    }
}

/// The reading that follows every write; the rules could be read right before it. A rule Milestone
/// cannot read back is said loudly: one ERROR line, one Activity entry, remembered so that an
/// administrator can remove it.
async fn read_back(app: &App, me: &Me, id: &str, name: &str) -> Result<Value, ApiError> {
    match me.client.call(Method::GET, &format!("rules/{id}"), None).await {
        Ok(v) => Ok(data(&v)),
        Err(e) if is_unreadable(&e) => {
            crate::error!("rule unreadable at Milestone after a write: every reading of the rules fails now {} {}", crate::log::kv("rule", name), crate::log::kv("id", id));
            app.store.audit(&me.user, "Rule unreadable at Milestone", &format!("{name}: Milestone cannot read its rules since this write ({})", said(&e)), false);
            remember(app, id, name, true);
            Err(unreadable_error(app, name))
        }
        Err(e) if e.status == Some(404) => Err(not_found("This rule")),
        Err(e) => Err(e.into()),
    }
}

/// An error after a new rule was made: the sentence says what exists now, and `made` lets the page
/// open it, so that nobody makes it once more.
fn after_made(e: ApiError, id: &str, name: &str, now: &str) -> ApiError {
    let ApiError(status, mut body) = e;
    let said = body["error"].as_str().unwrap_or("").trim().to_string();
    body["error"] = json!(format!("{said} The rule “{name}” exists now: {now}."));
    body["made"] = json!({ "id": id, "name": name, "now": now });
    ApiError(status, body)
}

/// Removes a rule Milestone made of a look-ahead (it should not: a look-ahead is never whole). A
/// REST `DELETE`, and the SOAP `RemoveRule` when Milestone cannot read it. One ERROR line, one
/// Activity entry; the sentence for the page. The SOAP way is otherwise for administrators only
/// (`remove_unreadable`); here it runs for whoever asked the look-ahead, with their own login,
/// because it removes only the id Milestone has just answered for that very look-ahead: nothing
/// else can be named this way (AGENTS.md section 6.17).
async fn undo_look_ahead(app: &App, me: &Me, made: &Value, name: &str) -> String {
    crate::error!("a look-ahead of a rule was taken as complete by Milestone {}", crate::log::kv("answer", &made.to_string()));
    let Some(id) = made["id"].as_str().and_then(|id| guid(id, "a rule").ok()) else {
        app.store.audit(&me.user, "Rule deleted", &format!("{name}: Milestone made a rule of a look-ahead and did not say which"), false);
        return "Milestone made a rule of a look-ahead and did not say which. Look at the list of rules.".into();
    };
    let gone = match me.client.call(Method::DELETE, &format!("rules/{id}"), None).await {
        Err(e) if is_unreadable(&e) => me.client.remove_rule(&id).await.map(|_| Value::Null),
        other => other,
    };
    note(app, &me.user, "Rule deleted", &format!("{name} ({id}): Milestone made it of a look-ahead"), &gone);
    match gone {
        Ok(_) => "Milestone made a rule of a look-ahead; it was deleted again.".into(),
        Err(e) => format!("Milestone made a rule “{name}” of a look-ahead, and it could not be deleted: {}. Delete it in the list of rules.", said(&e)),
    }
}

/// A look-ahead: Milestone's template for the start part. Never a stop key; without a name the
/// template asks nothing further, so one stands in for it.
async fn look_ahead(app: &App, me: &Me, start: &Map<String, Value>) -> Result<Value, ApiError> {
    let mut body = Map::new();
    for (k, v) in start {
        if !is_start(k) {
            return Err(bad(format!("{k} cannot be asked about here.")));
        }
        body.insert(k.clone(), v.clone());
    }
    if body.get("name").and_then(Value::as_str).is_none_or(|n| n.trim().is_empty()) {
        body.insert("name".into(), json!("look-ahead"));
    }
    let name = body["name"].as_str().unwrap_or("").to_string();
    let answer = me.client.template("rules?definitions", Value::Object(body)).await?;
    if let Some(made) = answer.get("result") {
        let sentence = undo_look_ahead(app, me, made, &name).await;
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, sentence));
    }
    Ok(answer)
}

/// The look-aheads of the page (each a POST to Milestone), per user and minute.
const LOOK_AHEADS_A_MINUTE: u32 = 120;
/// The lists of the pickers, per user and minute.
const LISTS_A_MINUTE: u32 = 120;
/// New, changed, made anew and copied rules, per user and minute: each sends look-aheads and
/// readings besides its write.
const WRITES_A_MINUTE: u32 = 30;

/// `POST /api/rules/draft {values}`: what Milestone asks next for this start part, with the
/// definitions of everything so far. Values are not checked here: nothing is written.
pub async fn draft(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Value>) -> R {
    super::not_too_often(&me.user, "rule look-aheads", LOOK_AHEADS_A_MINUTE)?;
    let values = asked["values"].as_object().cloned().ok_or_else(|| bad("The values are missing"))?;
    if values.len() > 400 {
        return Err(bad("Too many values"));
    }
    let mut answer = look_ahead(&app, &me, &values).await?;
    // Measured on 2026 R2: the look-ahead names no plug-in kind for the sources of a plug-in's event; its event type does.
    if let Some(event) = values.get("startEventType").and_then(Value::as_str).filter(|_| answer["definitions"]["startEventSources"].is_object()) {
        if let Some(kinds) = event_kinds(&app, &me, &event.to_lowercase()).await {
            answer["definitions"]["startEventSources"]["kinds"] = kinds;
        }
    }
    let asks: Vec<&String> = answer["params"].as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| !values.contains_key(*k)).collect();
    Ok(Json(json!({ "params": answer["params"], "definitions": answer["definitions"], "asks": asks, "said": answer["error"]["details"][0]["errorText"] })))
}

/// `GET /api/rules/stops`: the stop actions as measured, by action.
pub async fn stop_table() -> R {
    Ok(Json(stops().clone()))
}

/// The actions of a rule ("StartRecording;SetBookmark"), each named once. A rule has one set of keys
/// per action, so a second one would say nothing; and each stop action of a plug-in is a look-ahead
/// at Milestone, which a list that repeats one could cause by the thousand.
fn each_once(actions: &str) -> Result<Vec<&str>, ApiError> {
    let mut out: Vec<&str> = vec![];
    for a in actions.split(';') {
        if out.contains(&a) {
            return Err(bad("An action can be named only once."));
        }
        out.push(a);
    }
    Ok(out)
}

/// An action of a plug-in ("MIPAction:<id>", "MIPAction2:<id>"): its id is that of one system, so it is not in the table.
fn of_a_plugin(action: &str) -> bool {
    action.starts_with("MIPAction") && word_ok(action)
}

/// A stop action of a plug-in, as the table holds one: `{display, plugin, params: {key: {def, default}}}`. Measured on 2026 R2
/// for every plug-in action of the test system: Milestone offers the same plug-in actions at the start and at the stop and
/// names the same parameters for both (`start.<action>.Items` / `stop.<action>.Items`, the same definitions). So its keys
/// are those the look-ahead of this start names for it as a start action, and only an action that this start offers is
/// taken. The look-ahead carries no stop, as every look-ahead.
async fn plugin_stop(app: &App, me: &Me, start: &Map<String, Value>, action: &str) -> Result<Value, ApiError> {
    if !of_a_plugin(action) {
        return Err(bad(format!("{action} cannot be done when a rule stops here.")));
    }
    let mut probe: Map<String, Value> = start.iter().filter(|(k, _)| action_key(k, "start").is_none()).map(|(k, v)| (k.clone(), v.clone())).collect();
    probe.insert("startActions".into(), json!(action));
    let answer = look_ahead(app, me, &probe).await?;
    let offered = answer["definitions"]["startActions"]["options"].as_array().and_then(|o| o.iter().find(|x| x["value"] == action)).cloned();
    let Some(option) = offered.filter(|_| answer["params"].get("startActions").is_some()) else {
        return Err(bad(format!("{action} cannot be done when a rule stops here.")));
    };
    let prefix = format!("start.{action}.");
    let mut params = Map::new();
    for (k, default) in answer["params"].as_object().into_iter().flatten() {
        if let Some(param) = k.strip_prefix(&prefix) {
            params.insert(format!("stop.{action}.{param}"), json!({ "def": answer["definitions"][k.as_str()], "default": default }));
        }
    }
    Ok(json!({ "display": option["displayName"].as_str().unwrap_or(action), "plugin": true, "params": params }))
}

const NO_PLUGINS: &str = "Milestone names no plug-in that this rule can start or stop on devices.";

/// The plug-ins a stop action may start or stop on devices (`stop.<action>.PluginIds`). Measured on 2026 R2: the table of
/// the stop actions has no choices for them (a separator without options would take any text). They are the choices the
/// look-ahead of this start gives for the same action as a start action, or for its counterpart; none is refused.
async fn plugin_choices(app: &App, me: &Me, start: &Map<String, Value>, action: &str) -> Result<Value, ApiError> {
    let other = match action {
        "StartPluginOnDevices" => "StopPluginOnDevices",
        "StopPluginOnDevices" => "StartPluginOnDevices",
        _ => return Err(bad(NO_PLUGINS)),
    };
    let mut probe: Map<String, Value> = start.iter().filter(|(k, _)| action_key(k, "start").is_none()).map(|(k, v)| (k.clone(), v.clone())).collect();
    for a in [action, other] {
        probe.insert("startActions".into(), json!(a));
        let answer = look_ahead(app, me, &probe).await?;
        let options = &answer["definitions"][format!("start.{a}.PluginIds").as_str()]["options"];
        if options.as_array().is_some_and(|o| !o.is_empty()) {
            return Ok(json!({ "canSet": true, "valueType": "separator", "options": options }));
        }
    }
    Err(bad(NO_PLUGINS))
}

/// `POST /api/rules/draft/stop {values, action}`: a stop action of a plug-in for this start part, with its keys and
/// their definitions. Nothing is written.
pub async fn draft_stop(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Value>) -> R {
    super::not_too_often(&me.user, "rule look-aheads", LOOK_AHEADS_A_MINUTE)?;
    let values = asked["values"].as_object().cloned().ok_or_else(|| bad("The values are missing"))?;
    if values.len() > 400 {
        return Err(bad("Too many values"));
    }
    let action = asked["action"].as_str().unwrap_or("");
    Ok(Json(plugin_stop(&app, &me, &values, action).await?))
}

fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        // The zero id of a camera is "the device of the event" (the default rules use it).
        Value::Object(o) => o.get("id").and_then(Value::as_str).is_none_or(|id| id == ZERO && o.get("type").and_then(Value::as_str) != Some("cameras")),
        _ => false,
    }
}

/// Said when the event of a rule (`startEventType`) or the one that ends it (`stopEventType`) is not
/// one Milestone offers for its event group.
const NO_START_EVENT: &str = "Milestone does not offer the event of this rule.";
const NO_STOP_EVENT: &str = "Milestone does not offer the event that ends this rule.";

/// A key of a rule as a sentence names it: "The event group", "The time profile of the condition
/// “Within a time profile”", "Devices of the action “Start plug-in on devices”".
fn key_words(key: &str) -> String {
    let condition = |c: &str| match c {
        "always" => "Always", "withinTimeProfile" => "Within a time profile", "outsideTimeProfile" => "Outside a time profile", "timeOfDayBetween" => "Within a time of day",
        "daysOfWeek" => "On days of the week", "withinWindow" => "Within a time window", "failoverActive" => "While failover is active", "failoverInactive" => "While failover is inactive", other => other,
    }.to_string();
    let words = |w: &str| match w { "DeviceIds" => "Devices".to_string(), "DeviceId" => "Device".to_string(), "TimeProfile" => "Time profile".to_string(), "StartTime" => "From".to_string(), "EndTime" => "To".to_string(), "PluginIds" => "The list of plug-ins".to_string(), other => super::events::choice_words(other) };
    let fixed = match key {
        "name" => "The name", "description" => "The description", "startRuleType" => "How the rule starts", "startEventGroup" => "The event group", "startEventType" => "The event",
        "startEventSources" => "The sources", "startActions" => "The actions", "stopRuleType" => "How the rule stops", "stopEventGroup" => "The event group that ends the rule",
        "stopEventType" => "The event that ends the rule", "stopEventSources" => "The sources of the event that ends the rule", "timerTime" => "The time after which the rule stops",
        "stopActions" => "What is done when the rule stops", _ => "",
    };
    if !fixed.is_empty() {
        return fixed.into();
    }
    if CONDITIONS.contains(&key) {
        return format!("The condition “{}”", condition(key));
    }
    if let Some((c, sub)) = key.split_once('.').filter(|_| is_condition(key)) {
        return format!("{} of the condition “{}”", words(sub), condition(c));
    }
    for side in ["start", "stop"] {
        if let Some((action, param)) = action_key(key, side) {
            let action = stops()[action]["display"].as_str().map(|d| d.replace(['<', '>'], "")).unwrap_or_else(|| words(action));
            return format!("{} of the action “{action}”", words(param));
        }
    }
    if let Some(rest) = key.strip_prefix("schedule.") {
        return format!("{} of the schedule", words(rest.rsplit('.').next().unwrap_or(rest)));
    }
    key.to_string()
}

/// A sentence of `value_ok` about `key` with the key in words ("startEventGroup must be one of its
/// choices." is "The event group must be one of its choices.").
fn in_words(key: &str, said: String) -> String {
    let what = key.rsplit('.').next().unwrap_or(key);
    match said.strip_prefix(what).or_else(|| said.strip_prefix(key)) {
        Some(rest) if rest.starts_with(' ') => format!("{}{rest}", key_words(key)),
        _ => said,
    }
}

/// `key_words` inside a sentence: its first letter small, unless the key is a word of its own.
fn key_inside(key: &str) -> String {
    let w = key_words(key);
    if w == key { return w; }
    let mut c = w.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

/// A link of the type `unknown` is what was deleted, or what exists and Milestone does not place: a built-in id, a
/// plug-in kind or item, what another link of the rule names. What is gone is what the page was told has no name
/// (`names_and_why`), so both mean the same; nothing is while the plug-in items cannot be read. With `remove_gone`
/// it leaves the lists of `values`, and a single link to it refuses the save. Only for an administrator: to anybody
/// else what they may not see reads like what was deleted. Answers the ids (small letters) of those that exist: they
/// are kept as stored.
async fn unknown_links(me: &Me, values: &mut Map<String, Value>, remove_gone: bool) -> Result<HashSet<String>, ApiError> {
    let ids: Vec<String> = links_of(&Value::Object(values.clone())).iter().filter(|l| l["type"] == "unknown").filter_map(|l| l["id"].as_str().map(str::to_lowercase)).collect();
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let (names, why) = names_and_why(me, &links_of(&Value::Object(values.clone()))).await;
    let (rest, exists): (HashSet<String>, HashSet<String>) = ids.into_iter().filter(|id| why.contains_key(id) || names.contains_key(id) || BUILT_IN.contains(&id.as_str())).partition(|id| why.contains_key(id));
    if remove_gone && !rest.is_empty() {
        let gone = |l: &Value| l["type"] == "unknown" && l["id"].as_str().is_some_and(|id| rest.contains(&id.to_lowercase()));
        for (k, v) in values.iter_mut() {
            if !me.admin && (gone(v) || v.as_array().is_some_and(|list| list.iter().any(gone))) {
                return Err(bad(format!("{} names what was deleted or what you may not see. An administrator can save this rule without it.", key_words(k))));
            }
            if gone(v) {
                return Err(bad(format!("{} names what no longer exists: choose another.", key_words(k))));
            }
            if let Value::Array(list) = v {
                let had = list.len();
                list.retain(|l| !gone(l));
                // An action's emptied list is refused with its other empty values; the sources of an event here.
                if k == "startEventSources" && had > 0 && list.is_empty() {
                    return Err(bad("Choose at least one source."));
                }
            }
        }
    }
    Ok(exists)
}

/// A value as `value_ok` takes it: an `unknown` link that exists counts as one of the first kind its definition names,
/// which names no `unknown`. The value that is written stays as it is.
fn checkable(def: &Value, v: &Value, exists: &HashSet<String>) -> Value {
    let kind = def["type"].as_array().and_then(|a| a.first()).unwrap_or(&def["type"]);
    let one = |l: &Value| {
        let mut l = l.clone();
        if l["type"] == "unknown" && l["id"].as_str().is_some_and(|id| exists.contains(&id.to_lowercase())) {
            l["type"] = kind.clone();
        }
        l
    };
    match v {
        Value::Array(list) => Value::Array(list.iter().map(one).collect()),
        other => one(other),
    }
}

/// The rule, checked as a whole, as it is to be written (without `enabled`). `remove_gone`: a rule that is saved
/// again loses what no longer exists (`unknown_links`).
async fn checked_rule(app: &App, me: &Me, values: &Map<String, Value>, remove_gone: bool) -> Result<Map<String, Value>, ApiError> {
    let mut values = values.clone();
    let exists = unknown_links(me, &mut values, remove_gone).await?;
    let (mut start, mut stop) = (Map::new(), Map::new());
    for (k, v) in &values {
        if is_start(k) {
            start.insert(k.clone(), v.clone());
        } else if is_stop(k) {
            stop.insert(k.clone(), v.clone());
        } else {
            return Err(bad(format!("{k} cannot be written to a rule here.")));
        }
    }
    let name = start.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    if name.is_empty() {
        return Err(bad("A name is needed."));
    }
    if name.chars().count() > NAME_AT_MOST {
        return Err(bad(format!("The name is too long: at most {NAME_AT_MOST} characters are taken.")));
    }
    start.insert("name".into(), json!(name));
    each_once(start.get("startActions").and_then(Value::as_str).unwrap_or(""))?;
    // The start part: every key as Milestone asks it, every value by its definition.
    let answer = look_ahead(app, me, &start).await?;
    let (params, defs) = (&answer["params"], &answer["definitions"]);
    for (k, v) in &start {
        if params.get(k).is_none() {
            return Err(bad(format!("Milestone does not ask for {} in this rule.", key_inside(k))));
        }
        if k == "startEventType" && value_ok(k, &defs[k.as_str()], v).is_err() {
            return Err(bad(NO_START_EVENT));
        }
        if k != "name" {
            value_ok(k, &defs[k.as_str()], &checkable(&defs[k.as_str()], v, &exists)).map_err(|e| bad(in_words(k, e)))?;
        }
        // A separator without choices takes any text: plug-ins are only those Milestone names.
        if k.ends_with(".PluginIds") && defs[k.as_str()]["options"].as_array().is_none_or(Vec::is_empty) {
            return Err(bad(NO_PLUGINS));
        }
        // "Every 0 days" would never come.
        if k.ends_with(".Every") && v.as_i64().is_none_or(|n| n < 1) {
            return Err(bad(format!("{} must be 1 or more.", key_words(k))));
        }
    }
    let missing: Vec<&String> = params.as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| !start.contains_key(*k) && *k != "description" && *k != "stopRuleType").collect();
    if let Some(k) = missing.first() {
        return Err(bad(format!("Milestone needs {} too.", key_inside(k))));
    }
    for (k, v) in &start {
        if action_key(k, "start").is_some() && empty(v) && defs[k.as_str()]["valueType"] != "bool" && !k.ends_with(".Delay") {
            return Err(bad(format!("{} needs a value: Milestone takes an empty one for missing.", key_words(k))));
        }
    }
    let offered: Vec<&str> = defs["stopRuleType"]["options"].as_array().into_iter().flatten().filter_map(|o| o["value"].as_str()).collect();
    if offered.is_empty() || params.get("stopRuleType").is_none() {
        return Err(bad("The start of the rule is not complete."));
    }
    let stop = checked_stop(app, me, &start, &offered, stop, &exists).await?;
    let mut body = start;
    body.extend(stop);
    Ok(body)
}

/// The stop part of `checked_rule`, with every key of its actions: `start` is checked already, and
/// `offered` are the ways Milestone lets a rule with this start end.
async fn checked_stop(app: &App, me: &Me, start: &Map<String, Value>, offered: &[&str], mut stop: Map<String, Value>, exists: &HashSet<String>) -> Result<Map<String, Value>, ApiError> {
    let kind = stop.get("stopRuleType").and_then(Value::as_str).unwrap_or("").to_string();
    if !offered.contains(&kind.as_str()) {
        return Err(bad(format!("The rule cannot end this way: {}.", if kind.is_empty() { "no way is chosen" } else { kind.as_str() })));
    }
    let allowed: &[&str] = match kind.as_str() {
        "None" => &["stopRuleType"],
        "Timer" => &["stopRuleType", "timerTime", "stopActions"],
        "Event" => &["stopRuleType", "stopEventGroup", "stopEventType", "stopEventSources", "stopActions"],
        _ => &["stopRuleType", "stopActions"],
    };
    for k in stop.keys() {
        if !allowed.contains(&k.as_str()) && (kind == "None" || action_key(k, "stop").is_none()) {
            return Err(bad(format!("{k} does not belong to a rule that ends this way.")));
        }
    }
    if kind == "Timer" {
        let s = stop.get("timerTime").and_then(Value::as_i64).unwrap_or(0);
        if !(1..=86_400).contains(&s) {
            return Err(bad("The time after which the rule stops must be 1 to 86400 seconds."));
        }
    }
    if kind == "Event" {
        // The stop event is checked as Milestone checks a start event, one key after the other.
        let mut event = Map::new();
        event.insert("name".into(), start["name"].clone());
        event.insert("startRuleType".into(), json!("Event"));
        for (s, k) in [("stopEventGroup", "startEventGroup"), ("stopEventType", "startEventType"), ("stopEventSources", "startEventSources")] {
            let v = stop.get(s).cloned().filter(|v| !empty(v)).ok_or_else(|| bad("Choose the event that ends the rule and its sources."))?;
            let seen = look_ahead(app, me, &event).await?;
            if seen["params"].get(k).is_none() {
                return Err(bad("This event cannot end the rule."));
            }
            if s == "stopEventType" && value_ok(s, &seen["definitions"][k], &v).is_err() {
                return Err(bad(NO_STOP_EVENT));
            }
            value_ok(s, &seen["definitions"][k], &checkable(&seen["definitions"][k], &v, exists)).map_err(|e| bad(in_words(s, e)))?;
            event.insert(k.into(), v);
        }
    }
    if kind != "None" {
        let acts = stop.get("stopActions").and_then(Value::as_str).unwrap_or("").to_string();
        if acts.is_empty() {
            return Err(bad("Choose what is done when the rule stops."));
        }
        let table = stops();
        let mut wanted = Map::new();
        for a in each_once(&acts)? {
            let entry = match table.get(a) {
                Some(entry) => entry.clone(),
                None => plugin_stop(app, me, start, a).await?,
            };
            for (k, p) in entry["params"].as_object().into_iter().flatten() {
                wanted.insert(k.clone(), p.clone());
            }
        }
        for k in stop.keys().filter(|k| action_key(k, "stop").is_some()) {
            if !wanted.contains_key(k) {
                return Err(bad(format!("{k} does not belong to what is done when the rule stops.")));
            }
        }
        for (k, p) in &wanted {
            let v = stop.get(k).cloned().unwrap_or_else(|| p["default"].clone());
            // The plug-ins of a system are not in the table: the stop's choice is the start's.
            let def = match k.strip_prefix("stop.").and_then(|rest| rest.strip_suffix(".PluginIds")) {
                Some(action) => plugin_choices(app, me, start, action).await?,
                None => p["def"].clone(),
            };
            value_ok(k, &def, &checkable(&def, &v, exists)).map_err(|e| bad(in_words(k, e)))?;
            if empty(&v) && def["valueType"] != "bool" && !k.ends_with(".Delay") {
                return Err(bad(format!("{} needs a value: Milestone takes an empty one for missing.", key_words(k))));
            }
            stop.insert(k.clone(), v);
        }
    }
    Ok(stop)
}

/// The conditions of a body: every condition and every key below one.
fn conditions_of(body: &Map<String, Value>) -> Map<String, Value> {
    body.iter().filter(|(k, _)| is_condition(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Conditions that are never true, so that a rule made to be off is never live while it is made:
/// failover active and inactive at once; for a recurring rule, within and outside one time
/// profile (it has no other conditions).
async fn held_back(me: &Me, body: &Map<String, Value>) -> Result<Map<String, Value>, ApiError> {
    let mut guard = Map::new();
    for c in CONDITIONS {
        if body.contains_key(*c) {
            guard.insert((*c).into(), json!(false));
        }
    }
    if body.get("startRuleType").and_then(Value::as_str) == Some("RecurringTime") {
        let profiles = me.client.call(Method::GET, "timeProfiles", None).await?;
        let profile = profiles["array"].as_array().and_then(|a| a.first()).and_then(|p| p["id"].as_str()).map(String::from)
            .ok_or_else(|| bad("A recurring rule that is off is held back by a time profile while it is made, and there is none. Switch it on, or make a time profile first."))?;
        let link = json!({ "type": "timeProfiles", "id": profile });
        guard.insert("withinTimeProfile".into(), json!(true));
        guard.insert("withinTimeProfile.TimeProfile".into(), link.clone());
        guard.insert("outsideTimeProfile".into(), json!(true));
        guard.insert("outsideTimeProfile.TimeProfile".into(), link);
    } else {
        guard.insert("failoverActive".into(), json!(true));
        guard.insert("failoverInactive".into(), json!(true));
    }
    Ok(guard)
}

/// A 400 "parameters missing" to a whole rule means Milestone asked for more: a fault of these
/// checks, said as such and never sent again.
fn asked_more(e: &MsError) -> bool {
    e.status == Some(400) && e.message.contains("parameters missing")
}

/// Makes a rule from a checked body; off means made held back, switched off, then given its own
/// conditions. Answers the new id. Each write is read back. A rule made off is one Activity entry
/// (`action`, saying it was created switched off); its steps are log lines. A step that fails is an
/// entry of its own, and the entry of the creation then says where the rule was left. Every error
/// after the POST says what exists now (`after_made`). The caller has read the rules right before.
/// `tail` ends the detail of each entry of the creation ("; imported").
async fn make(app: &App, me: &Me, body: &Map<String, Value>, on: bool, action: &str, detail: &str, tail: &str) -> Result<String, ApiError> {
    let name = body["name"].as_str().unwrap_or("").to_string();
    let mut first = body.clone();
    if !on {
        first.extend(held_back(me, body).await?);
    }
    let result = me.client.change_once(Method::POST, "rules", Value::Object(first)).await;
    let made = match result {
        Ok(made) => made,
        Err(e) => {
            note_refused(app, &me.user, action, &format!("{detail}{}{tail}", if on { "" } else { "; to be created switched off" }), &e);
            return Err(if asked_more(&e) { fail(StatusCode::INTERNAL_SERVER_ERROR, "Milestone asked for more than the service checked. Nothing was made.") } else { refused(e) });
        }
    };
    let Some(id) = made["result"]["id"].as_str().and_then(|id| guid(id, "a rule").ok()) else {
        app.store.audit(&me.user, action, &format!("{detail}: Milestone made it and did not say which rule it made{tail}"), false);
        return Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone made the rule “{name}” and did not say which rule it made. Look at the list of rules before you make it again.")));
    };
    if on {
        app.store.audit(&me.user, action, &format!("{detail}{tail}"), true);
        read_back(app, me, &id, &name).await.map_err(|e| after_made(e, &id, &name, "switched on"))?;
        return Ok(id);
    }
    crate::info!("rule created held back by conditions that are never true {} {}", crate::log::kv("rule", &name), crate::log::kv("id", &id));
    match finish_off(app, me, &id, &name, body).await {
        Ok(()) => {
            app.store.audit(&me.user, action, &format!("{detail}; created switched off{tail}"), true);
            Ok(id)
        }
        Err((left, e)) => {
            app.store.audit(&me.user, action, &format!("{detail}; {left}{tail}"), true);
            Err(after_made(e, &id, &name, left))
        }
    }
}

/// The steps after a rule was made held back: switched off, then its own conditions, each read back
/// and a log line. On failure: where the rule was left, and the error.
async fn finish_off(app: &App, me: &Me, id: &str, name: &str, body: &Map<String, Value>) -> Result<(), (&'static str, ApiError)> {
    const ON_HELD: &str = "created switched on, held back by conditions that are never true";
    const OFF_HELD: &str = "created switched off, held back by conditions that are never true";
    read_back(app, me, id, name).await.map_err(|e| (ON_HELD, e))?;
    let off = me.client.call(Method::PATCH, &format!("rules/{id}"), Some(json!({ "enabled": false }))).await;
    if let Err(e) = off {
        note_refused(app, &me.user, "Rule changed", &format!("{name}: switched off"), &e);
        return Err((ON_HELD, refused(e)));
    }
    crate::info!("rule switched off {} {}", crate::log::kv("rule", name), crate::log::kv("id", id));
    read_back(app, me, id, name).await.map_err(|e| (OFF_HELD, e))?;
    let put = me.client.call(Method::PATCH, &format!("rules/{id}"), Some(Value::Object(conditions_of(body)))).await;
    if let Err(e) = put {
        note_refused(app, &me.user, "Rule changed", &format!("{name}: its own conditions, after it was made held back"), &e);
        return Err((OFF_HELD, fail(StatusCode::BAD_GATEWAY, format!("Milestone did not take the rule's own conditions: {}.", said(&e)))));
    }
    crate::info!("rule given its own conditions {} {}", crate::log::kv("rule", name), crate::log::kv("id", id));
    read_back(app, me, id, name).await.map_err(|e| ("created switched off", e))?;
    Ok(())
}

/// The links an item names: values that are a link, and the links in a list.
pub(crate) fn links_of(item: &Value) -> Vec<Value> {
    let mut links = vec![];
    for v in item.as_object().into_iter().flatten().map(|(_, v)| v) {
        match v {
            Value::Object(o) if o.contains_key("type") && o.contains_key("id") => links.push(v.clone()),
            Value::Array(a) => links.extend(a.iter().filter(|x| x.get("type").is_some()).cloned()),
            _ => {}
        }
    }
    links
}

/// Links of the type `unknown` (a source Milestone does not place, measured on 2026 R2 in rules
/// made in the Management Client) are named "Unknown source", unless a link of another type names
/// the same id (measured: the id of "All cameras" and of "external" stand as `unknown` in such rules).
fn name_unknown(names: &mut Map<String, Value>, links: &[Value]) {
    let placed: Vec<String> = links.iter().filter(|l| l["type"] != "unknown").filter_map(|l| l["id"].as_str().map(str::to_lowercase)).collect();
    for link in links.iter().filter(|l| l["id"].as_str().is_some_and(|id| !placed.contains(&id.to_lowercase()))) {
        if let (Some("unknown"), Some(id)) = (link["type"].as_str(), link["id"].as_str()) {
            names.entry(id.to_lowercase()).or_insert_with(|| json!("Unknown source"));
        }
    }
}

/// The lists of rules and of alarm definitions read, per user and minute: each reads the lists
/// of what the items name besides.
pub(crate) const LIST_READS_A_MINUTE: u32 = 60;

/// `GET /api/rules`: every rule as stored (without `relations` and keys named like a secret), with
/// `names` (what the rules link to, from one reading of each kind for all rules) and `events` (the
/// start and stop event types by id in small letters, from the one kept reading of `eventTypes`;
/// one it does not list is "Unknown event"). When Milestone cannot read its rules, `error` says so
/// and `unreadable` names the rules this service knows to be the cause.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    super::not_too_often(&me.user, "rule lists", LIST_READS_A_MINUTE)?;
    let read = match me.client.call(Method::GET, "rules?disabled", None).await {
        Ok(read) => read,
        Err(e) if is_unreadable(&e) => return Ok(Json(json!({ "items": [], "error": "Milestone cannot read its rules: one of them is stored in a shape it cannot read back.", "unreadable": remembered(&app) }))),
        Err(e) => return Err(e.into()),
    };
    let mut items = vec![];
    let mut links = vec![];
    for r in read["array"].as_array().into_iter().flatten() {
        let mut item = r.clone();
        if let Some(o) = item.as_object_mut() {
            o.remove("relations");
        }
        super::events::without_hidden(&mut item);
        links.extend(links_of(&item));
        items.push(item);
    }
    // Each event with the sources that go with it, for why it has no name.
    let wanted: Vec<(String, Value)> = items.iter().flat_map(|item| ["start", "stop"].map(|side| item[format!("{side}EventType")].as_str().filter(|e| uuid::Uuid::parse_str(e).is_ok()).map(|e| (e.to_lowercase(), item[format!("{side}EventSources")].clone())))).flatten().collect();
    let ((mut names, mut why), types) = tokio::join!(names_and_why(&me, &links), async {
        if wanted.is_empty() { None } else { event_types(&app, &me).await }
    });
    let mut events = Map::new();
    if let Some(types) = types {
        let things = if wanted.iter().any(|(e, _)| !types.contains_key(e)) { plugin_things(&me).await } else { None };
        for (event, sources) in wanted {
            match types.get(&event) {
                Some(name) => { events.insert(event, name.clone()); }
                None => {
                    events.insert(event.clone(), json!("Unknown event"));
                    why.entry(event).or_insert_with(|| json!(why_no_event(things.as_ref(), &sources)));
                }
            }
        }
    }
    name_unknown(&mut names, &links);
    Ok(Json(json!({ "items": items, "names": names, "events": events, "why": why })))
}

/// The client that reads what is the same for everybody (the event types, the event groups of
/// alarm definitions and their events): the service account, or the user's own login while the
/// service is not connected (as the alarm book, AGENTS.md 5.2). What it read is kept under its
/// login, so a reading of one user's login is never handed to another.
pub(crate) fn shared(app: &App, me: &Me) -> std::sync::Arc<crate::milestone::Milestone> {
    app.conn.client().unwrap_or_else(|| me.client.clone())
}

/// What is read once for many lists (the names of event types, the event groups of alarm
/// definitions), by the login that read it (`login_key`: management server and user) and what it
/// is, kept `KEPT_FOR`. A reading that failed is not kept here (see `failed_lately`).
#[derive(Default)]
struct Kept {
    values: HashMap<(String, String), (std::time::Instant, Value)>,
    /// How often each management server's values were forgotten (`forget_kept_of`), by its "<base>|".
    forgotten: HashMap<String, u64>,
}
impl Kept {
    fn forgotten(&self, login: &str) -> u64 {
        login.split_inclusive('|').next().and_then(|of| self.forgotten.get(of)).copied().unwrap_or(0)
    }
}

static KEPT: std::sync::LazyLock<std::sync::Mutex<Kept>> = std::sync::LazyLock::new(Default::default);
const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(300);
/// Readings that failed, by login and what, with their moment: not asked again for `FAILED_FOR`.
static FAILED: std::sync::LazyLock<std::sync::Mutex<HashMap<(String, String), std::time::Instant>>> = std::sync::LazyLock::new(Default::default);
const FAILED_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// The archives of every storage for the rule picker (`nested`), kept only `ARCHIVES_FOR`: the page keeps
/// its picker lists a minute too, and an archive made meanwhile shows that much later at most.
const ARCHIVES: &str = "archiveStorages";
const ARCHIVES_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// One look into the kept value, inside the lock: `pick` takes what is wanted of it.
fn kept_with<T>(client: &crate::milestone::Milestone, what: &str, pick: impl FnOnce(&Value) -> Option<T>) -> Option<T> {
    let kept = KEPT.lock().unwrap();
    let fresh_for = if what == ARCHIVES { ARCHIVES_FOR } else { KEPT_FOR };
    kept.values.get(&(client.login_key(), what.to_string())).filter(|(at, _)| at.elapsed() < fresh_for).and_then(|(_, v)| pick(v))
}

pub(crate) fn kept_now(client: &crate::milestone::Milestone, what: &str) -> Option<Value> {
    kept_with(client, what, |v| Some(v.clone()))
}

/// Asked for before a reading begins, and handed to `keep` with what it read.
pub(crate) fn reading_begins(client: &crate::milestone::Milestone) -> u64 {
    KEPT.lock().unwrap().forgotten(&client.login_key())
}

/// Keeps what was read, unless something was forgotten since the reading began: it may then be
/// what Milestone had before the change, and would stand for five minutes.
pub(crate) fn keep(client: &crate::milestone::Milestone, what: &str, v: &Value, began: u64) {
    let mut kept = KEPT.lock().unwrap();
    if kept.forgotten(&client.login_key()) != began {
        return;
    }
    kept.values.retain(|_, (at, _)| at.elapsed() < KEPT_FOR);
    kept.values.insert((client.login_key(), what.to_string()), (std::time::Instant::now(), v.clone()));
}

/// Whether a reading of `what` failed less than `FAILED_FOR` ago.
pub(crate) fn failed_lately(client: &crate::milestone::Milestone, what: &str) -> bool {
    FAILED.lock().unwrap().get(&(client.login_key(), what.to_string())).is_some_and(|at| at.elapsed() < FAILED_FOR)
}

pub(crate) fn note_failed(client: &crate::milestone::Milestone, what: &str) {
    let mut failed = FAILED.lock().unwrap();
    failed.retain(|_, at| at.elapsed() < FAILED_FOR);
    failed.insert((client.login_key(), what.to_string()), std::time::Instant::now());
}

/// Whether a login of the management server at `base` keeps something here that is still fresh.
pub(crate) fn keeps_anything(base: &str) -> bool {
    let of = format!("{}|", base.to_lowercase());
    KEPT.lock().unwrap().values.iter().any(|((login, _), (at, _))| login.starts_with(&of) && at.elapsed() < KEPT_FOR)
}

/// Forgets everything kept of the management server at `base`, for every login: Milestone said
/// that its configuration changed (`changes.rs`).
pub(crate) fn forget_kept_of(base: &str) {
    let of = format!("{}|", base.to_lowercase());
    let mut kept = KEPT.lock().unwrap();
    kept.values.retain(|(login, _), _| !login.starts_with(&of));
    *kept.forgotten.entry(of.clone()).or_default() += 1;
    drop(kept);
    FAILED.lock().unwrap().retain(|(login, _), _| !login.starts_with(&of));
}

/// The kept value, or a new reading of it.
pub(crate) async fn kept<F: std::future::Future<Output = Option<Value>>>(client: &crate::milestone::Milestone, what: &str, read: F) -> Option<Value> {
    if let Some(v) = kept_now(client, what) {
        return Some(v);
    }
    let began = reading_begins(client);
    let v = read.await?;
    keep(client, what, &v, began);
    Some(v)
}

/// A plug-in event's `sourceFilterArray` longer than this is taken for nonsense: nothing is narrowed
/// (one kind each was seen, 2026 R2).
const KINDS_AT_MOST: usize = 64;

/// The plug-in kinds whose items can be the source of an event type: the ids in its
/// `sourceFilterArray` (small letters), when `sourceArray` says its sources are plug-in items.
fn source_kinds(event: &Value) -> Vec<String> {
    let plugin = event["sourceArray"].as_array().is_some_and(|a| a.iter().any(|s| s == "MIPItem"));
    let Some(filter) = event["sourceFilterArray"].as_array().filter(|f| plugin && f.len() <= KINDS_AT_MOST) else { return vec![] };
    filter.iter().filter_map(Value::as_str).filter(|id| uuid::Uuid::parse_str(id).is_ok()).map(str::to_lowercase).collect()
}

/// One reading of `eventTypes` (604 on the test system, 0.1 to 0.3 s) with the service account,
/// kept five minutes: `{names: {id: name}, kinds: {id: [kind id]}}`, ids in small letters; `kinds`
/// only of the events that have some (`source_kinds`).
async fn read_event_types(app: &App, me: &Me) -> Option<Value> {
    let client = shared(app, me);
    kept(&client, "eventTypes", async {
        let read = client.call(Method::GET, "eventTypes", None).await.ok()?;
        let (mut names, mut kinds) = (Map::new(), Map::new());
        for x in read["array"].as_array().into_iter().flatten() {
            let Some(id) = x["id"].as_str().map(str::to_lowercase) else { continue };
            let of = source_kinds(x);
            if !of.is_empty() {
                kinds.insert(id.clone(), json!(of));
            }
            if let Some(name) = x["displayName"].as_str().or(x["name"].as_str()).filter(|n| !n.trim().is_empty()) {
                names.insert(id, json!(name));
            }
        }
        Some(json!({ "names": names, "kinds": kinds }))
    }).await
}

/// The names of all event types, by id in small letters.
pub(crate) async fn event_types(app: &App, me: &Me) -> Option<Map<String, Value>> {
    read_event_types(app, me).await?["names"].as_object().cloned()
}

/// The plug-in kinds the sources of an event type must be of, if it names any. A look-ahead asks
/// this often, so a reading that failed is not tried again for a minute (`failed_lately`).
async fn event_kinds(app: &App, me: &Me, event: &str) -> Option<Value> {
    let client = shared(app, me);
    if failed_lately(&client, "eventTypes") {
        return None;
    }
    let Some(read) = read_event_types(app, me).await else {
        note_failed(&client, "eventTypes");
        return None;
    };
    read["kinds"].get(event).cloned()
}

/// The name of an event type that the definitions of a rule do not offer, read with the service
/// account (`shared`) and kept five minutes, so a rule opened again does not ask again. A 404 is
/// kept too (it means "not known", and its line is detail); any other failure is not kept, and
/// asked the next time.
pub(crate) async fn event_name(app: &App, me: &Me, event: &str) -> Option<String> {
    let client = shared(app, me);
    // The kept reading of all event types names most of them.
    if let Some(name) = kept_with(&client, "eventTypes", |all| all["names"][event].as_str().map(String::from)) {
        return Some(name);
    }
    // `Null` when Milestone has no event type of this id.
    let what = format!("eventTypes.{event}");
    if let Some(name) = kept_now(&client, &what) {
        return name.as_str().map(String::from);
    }
    let began = reading_begins(&client);
    let name = match client.look_up(&format!("eventTypes/{event}")).await {
        Ok(v) => v["data"]["displayName"].as_str().or(v["data"]["name"].as_str()).filter(|n| !n.trim().is_empty()).map(String::from),
        Err(e) if e.status == Some(404) => None,
        Err(_) => return None,
    };
    keep(&client, &what, &json!(name), began);
    name
}

/// `GET /api/rules/{id}`: the rule, its definitions and the names of what it names. `events`
/// names the start and stop event types the definitions do not offer, by their id in small
/// letters: `{"<id>": "<name>" | "Unknown event"}`.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "a rule")?;
    let read = match me.client.call(Method::GET, &format!("rules/{id}?definitions"), None).await {
        Ok(v) => v,
        // Any stored rule may be the cause: the one opened is not blamed.
        Err(e) if is_unreadable(&e) => return Err(cannot_read(&app)),
        Err(e) if e.status == Some(404) => return Err(not_found("This rule")),
        Err(e) => return Err(e.into()),
    };
    let mut item = data(&read);
    super::events::without_hidden(&mut item);
    let links = links_of(&item);
    let (mut names, mut why) = names_and_why(&me, &links).await;
    // Measured on 2026 R2: a rule made in the Management Client can be stored with an empty event
    // group, an event that `eventTypes` does not list (so no option of the definitions names it)
    // and its source as `{"type":"unknown"}`. The event is looked up by its id; what is still not
    // named is said to be unknown rather than left empty.
    let mut events = Map::new();
    for side in ["start", "stop"] {
        let Some(event) = item[format!("{side}EventType")].as_str().filter(|e| uuid::Uuid::parse_str(e).is_ok()).map(str::to_lowercase) else { continue };
        let offered = read["definitions"][format!("{side}EventType")]["options"].as_array().is_some_and(|o| o.iter().any(|x| x["value"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(&event))));
        if offered || events.contains_key(&event) {
            continue;
        }
        match event_name(&app, &me, &event).await {
            Some(name) => { events.insert(event, json!(name)); }
            None => {
                let things = plugin_things(&me).await;
                why.insert(event.clone(), json!(why_no_event(things.as_ref(), &item[format!("{side}EventSources")])));
                events.insert(event, json!("Unknown event"));
            }
        }
    }
    name_unknown(&mut names, &links);
    Ok(Json(json!({ "item": item, "definitions": read["definitions"], "names": names, "events": events, "why": why })))
}

/// `POST /api/rules {values, enabled}`
pub async fn create(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Value>) -> R {
    super::not_too_often(&me.user, "rule changes", WRITES_A_MINUTE)?;
    let values = asked["values"].as_object().cloned().ok_or_else(|| bad("The values are missing"))?;
    let on = asked["enabled"].as_bool().unwrap_or(false);
    let body = checked_rule(&app, &me, &values, false).await?;
    let name = body["name"].as_str().unwrap_or("").to_string();
    rules_readable(&app, &me).await?;
    let id = make(&app, &me, &body, on, "Rule created", &name, "").await?;
    Ok(Json(json!({ "ok": true, "id": id, "name": name })))
}

const GENERAL: &[&str] = &["name", "description", "enabled"];

/// `PUT /api/rules/{id}` with `{changes}` for name, description and the switch alone, or with
/// `{rule}`: the whole rule, checked and written in one PATCH. A rule that is given an action with
/// devices it did not have answers 409 `replace` (measured: Milestone refuses that PATCH with
/// "Element group not found"); it can be made anew instead.
pub async fn change(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "a rule")?;
    super::not_too_often(&me.user, "rule changes", WRITES_A_MINUTE)?;
    let before = read_rule(&app, &me, &id).await?;
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    if let Some(changes) = asked["changes"].as_object() {
        let mut send = Map::new();
        for (k, v) in changes {
            if !GENERAL.contains(&k.as_str()) {
                return Err(bad(format!("{k} is changed with the whole rule.")));
            }
            let def = if k == "enabled" { json!({ "canSet": true, "valueType": "bool" }) } else { json!({ "canSet": true, "valueType": "string" }) };
            value_ok(k, &def, v).map_err(bad)?;
            if k == "name" && v.as_str().is_none_or(|n| n.trim().is_empty()) {
                return Err(bad("A name is needed."));
            }
            let v = if k == "name" { json!(v.as_str().unwrap_or("").trim()) } else { v.clone() };
            if before.get(k) != Some(&v) {
                send.insert(k.clone(), v);
            }
        }
        if send.is_empty() {
            return Ok(Json(json!({ "ok": true })));
        }
        let what: Vec<String> = send.iter().map(|(k, v)| format!("{k}: {} -> {}", shown(&before[k.as_str()]), shown(v))).collect();
        let action = if send.len() == 1 && send.contains_key("name") { "Rule renamed" } else { "Rule changed" };
        let result = me.client.call(Method::PATCH, &format!("rules/{id}"), Some(Value::Object(send))).await;
        note(&app, &me.user, action, &format!("{name}: {}", what.join(", ")), &result);
        result.map_err(refused)?;
        read_back(&app, &me, &id, &name).await?;
        return Ok(Json(json!({ "ok": true })));
    }
    let rule = asked["rule"].as_object().cloned().ok_or_else(|| bad("The rule is missing"))?;
    let body = checked_rule(&app, &me, &rule, true).await?;
    patch_whole(&app, &me, &id, &name, &before, body, "").await?;
    Ok(Json(json!({ "ok": true })))
}

/// The keys of a checked rule that differ from the rule as it was read, as Activity says them.
fn changes_of(before: &Value, body: &Map<String, Value>) -> Vec<String> {
    body.iter().filter(|(k, v)| before.get(*k) != Some(*v)).map(|(k, v)| format!("{k}: {} -> {}", shown(before.get(k).unwrap_or(&Value::Null)), shown(v))).collect()
}

/// A checked rule written over the rule `before` in one PATCH, then read back; nothing is sent when
/// nothing differs (answers whether something was written). One Activity entry, its detail ended by
/// `tail`. A rule that is given an action with devices it did not have answers 409 `replace`.
async fn patch_whole(app: &App, me: &Me, id: &str, name: &str, before: &Value, body: Map<String, Value>, tail: &str) -> Result<bool, ApiError> {
    let changed = changes_of(before, &body);
    if changed.is_empty() {
        return Ok(false);
    }
    let result = me.client.call(Method::PATCH, &format!("rules/{id}"), Some(Value::Object(body))).await;
    note(app, &me.user, "Rule changed", &format!("{name}: {}{tail}", changed.join(", ")), &result);
    match result {
        Ok(_) => {}
        Err(e) if e.status == Some(404) && e.message.contains("Element group not found") => {
            return Err(ApiError(StatusCode::CONFLICT, json!({ "error": "Milestone does not add an action with devices to a rule that does not have it. The rule can be made anew with the changes: it gets a new id.", "replace": true })));
        }
        Err(e) => return Err(refused(e)),
    }
    read_back(app, me, id, name).await?;
    Ok(true)
}

/// `POST /api/rules/{id}/replace {rule}`: the rule made anew with the changes (checked as a new
/// one): made switched off and held back, the old one deleted, then switched on as the old one was.
/// A failure after the new rule stands says what exists now, the old rule included, and `made`.
pub async fn replace(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "a rule")?;
    super::not_too_often(&me.user, "rule changes", WRITES_A_MINUTE)?;
    let before = read_rule(&app, &me, &id).await?;
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let rule = asked["rule"].as_object().cloned().ok_or_else(|| bad("The rule is missing"))?;
    let body = checked_rule(&app, &me, &rule, true).await?;
    let on = before["enabled"] != false;
    let (new, new_name) = make_anew(&app, &me, &id, &name, &body, on, "").await?;
    Ok(Json(json!({ "ok": true, "id": new, "name": new_name })))
}

/// The rule `id` (called `name`) made anew from a checked body: made switched off and held back, the
/// old one deleted, then switched on when `on`. Answers the new id and name. `tail` ends the detail
/// of the entries of the creation and of the delete.
async fn make_anew(app: &App, me: &Me, id: &str, name: &str, body: &Map<String, Value>, on: bool, tail: &str) -> Result<(String, String), ApiError> {
    let new_name = body["name"].as_str().unwrap_or("").to_string();
    let new = make(app, me, body, false, "Rule made anew", &format!("{name} (was {id})"), tail).await.map_err(|ApiError(status, mut said)| {
        if let Some(now) = said["error"].as_str().filter(|_| said.get("made").is_some()).map(String::from) {
            said["error"] = json!(format!("{now} The old rule “{name}” is as it was."));
        }
        ApiError(status, said)
    })?;
    let gone = match me.client.call(Method::DELETE, &format!("rules/{id}"), None).await {
        // Deleted by somebody else meanwhile: it is gone, which is what is wanted.
        Err(e) if e.status == Some(404) => Ok(Value::Null),
        other => other,
    };
    match &gone {
        Ok(_) => app.store.audit(&me.user, "Rule deleted", &format!("{name}: replaced by the rule made anew{tail}"), true),
        Err(e) => app.store.audit(&me.user, "Rule deleted", &format!("{name}: to be replaced by the rule made anew ({}); both are there, the new one “{new_name}” switched off{tail}", said(e)), false),
    }
    if let Err(e) = gone {
        return Err(after_made(fail(StatusCode::BAD_GATEWAY, format!("Milestone did not delete the old rule “{name}”: {}.", said(&e))), &new, &new_name, "switched off, beside the old rule, which is as it was"));
    }
    if on {
        let result = me.client.call(Method::PATCH, &format!("rules/{new}"), Some(json!({ "enabled": true }))).await;
        match &result {
            Ok(_) => app.store.audit(&me.user, "Rule changed", &format!("{new_name}: switched on, as the rule it replaced"), true),
            Err(e) => app.store.audit(&me.user, "Rule changed", &format!("{new_name}: switched on, as the rule it replaced ({}); it stays switched off, and the old rule is deleted", said(e)), false),
        }
        if let Err(e) = result {
            return Err(after_made(refused(e), &new, &new_name, "switched off, and the old rule is deleted"));
        }
        read_back(app, me, &new, &new_name).await.map_err(|e| after_made(e, &new, &new_name, "switched on, and the old rule is deleted"))?;
    }
    Ok((new, new_name))
}

/// `POST /api/rules/{id}/copy {name}`: the same rule under another name, made switched off.
pub async fn copy(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<Value>) -> R {
    let id = guid(&id, "a rule")?;
    super::not_too_often(&me.user, "rule changes", WRITES_A_MINUTE)?;
    let before = read_rule(&app, &me, &id).await?;
    let from = before["name"].as_str().unwrap_or("").to_string();
    let name = asked["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| format!("{from} (copy)"));
    let mut values = values_of(&before);
    values.insert("name".into(), json!(name));
    let body = checked_rule(&app, &me, &values, false).await.map_err(|e| ApiError(e.0, json!({ "error": format!("This rule cannot be copied as it is: {}", e.1["error"].as_str().unwrap_or("")) })))?;
    let new = make(&app, &me, &body, false, "Rule copied", &format!("{from} → {name}"), "").await?;
    Ok(Json(json!({ "ok": true, "id": new, "name": name })))
}

/// The values of a stored rule that are written to make it again: its start and its stop. What
/// Milestone keeps of a condition that is off (its time, its days) is not asked again.
fn values_of(stored: &Value) -> Map<String, Value> {
    let mut values = Map::new();
    for (k, v) in stored.as_object().into_iter().flatten() {
        if !(is_start(k) || is_stop(k)) {
            continue;
        }
        if let Some((parent, _)) = k.split_once('.').filter(|_| is_condition(k)) {
            if stored[parent] != true {
                continue;
            }
        }
        values.insert(k.clone(), v.clone());
    }
    values
}

// ---------- a file of rules: export and import

/// What an exported file says it is, and the version of its shape.
const FILE_KIND: &str = "rules";
/// Version 2 names what the rules link to (`names`) and their events (`events`); a file of version 1 is read too.
const FILE_VERSION: u64 = 2;
/// The most rules of one file: they are checked, then written one after the other.
const IMPORT_AT_MOST: usize = 200;
/// The most ids of a file that an import replaces by those of this system.
const MAP_AT_MOST: usize = 2000;
/// The most rules named in one export.
const EXPORT_IDS_AT_MOST: usize = 500;
/// Exports, looks at a file and imports together, per user and minute: each reads every rule, a
/// look sends look-aheads for every rule of the file, and an import writes up to 200 rules.
const FILES_A_MINUTE: u32 = 6;

fn rules_word(n: usize) -> String {
    format!("{n} rule{}", if n == 1 { "" } else { "s" })
}

/// `GET /api/rules/export?ids=`: the rules as the list hands them over (stored, without `relations`
/// and keys named like a secret), as one JSON file; `ids` (comma between) chooses some, else all.
/// Beside them `names`, what the rules link to by id in small letters (`{kind, name}`, from the
/// readings the list makes; what has no name is left out), and `events`, the names of their start and
/// stop events, so that another system can say what it lacks. One Activity entry.
pub async fn export(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    super::not_too_often(&me.user, "rule files", FILES_A_MINUTE)?;
    let asked: Vec<&str> = q.get("ids").map(|s| s.split(',').map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    if asked.len() > EXPORT_IDS_AT_MOST {
        return Err(bad(format!("At most {EXPORT_IDS_AT_MOST} rules are exported at once.")));
    }
    let ids = asked.into_iter().map(|id| guid(id, "a rule")).collect::<Result<Vec<_>, _>>()?;
    let mut rules: Vec<Value> = rules_readable(&app, &me).await?.into_iter().filter(|r| ids.is_empty() || r["id"].as_str().is_some_and(|id| ids.iter().any(|x| x.eq_ignore_ascii_case(id)))).collect();
    if !ids.is_empty() && rules.is_empty() {
        return Err(not_found("These rules"));
    }
    for r in &mut rules {
        if let Some(o) = r.as_object_mut() {
            o.remove("relations");
        }
        super::events::without_hidden(r);
    }
    let links: Vec<Value> = rules.iter().flat_map(links_of).collect();
    let wanted: Vec<String> = rules.iter().flat_map(|r| ["start", "stop"].map(|side| r[format!("{side}EventType")].as_str().filter(|e| uuid::Uuid::parse_str(e).is_ok()).map(str::to_lowercase))).flatten().collect();
    let ((names, why), types) = tokio::join!(names_and_why(&me, &links), async { if wanted.is_empty() { None } else { event_types(&app, &me).await } });
    let mut named = Map::new();
    for l in &links {
        let (Some(kind), Some(id)) = (l["type"].as_str(), l["id"].as_str().map(str::to_lowercase)) else { continue };
        if why.contains_key(&id) || named.contains_key(&id) {
            continue;
        }
        if let Some(name) = names.get(&id).and_then(Value::as_str) {
            named.insert(id, json!({ "kind": kind, "name": name }));
        }
    }
    let events: Map<String, Value> = wanted.into_iter().filter_map(|e| types.as_ref().and_then(|t| t.get(&e)).map(|n| (e.clone(), n.clone()))).collect();
    app.store.audit(&me.user, "Rules exported", &format!("{} as JSON", rules_word(rules.len())), true);
    let file = json!({ "openxclient": FILE_KIND, "version": FILE_VERSION, "rules": rules, "names": named, "events": events });
    let name = format!("rules {}.json", chrono::Local::now().format("%Y-%m-%d"));
    let text = serde_json::to_string_pretty(&file).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be written: {e}")))?;
    Ok(([(header::CONTENT_TYPE, "application/json; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], text).into_response())
}

/// What is to become of one rule of a file.
enum Plan {
    /// Made as a new rule, switched off.
    New(Map<String, Value>),
    /// Written over the rule of this id, which is switched off first.
    Replaces { id: String, was: String, body: Map<String, Value> },
    /// The rule of this id is so already, and off.
    Same { id: String },
    /// Checked, but it names what this system lacks (ids in small letters) and nothing takes its place.
    Needs { id: Option<String>, was: Option<String>, missing: Vec<String> },
    /// Not written: why.
    Refused { id: Option<String>, why: String },
}

/// The rules of a file of the export's shape; a file of another shape, or of too many rules, is refused whole.
fn rules_of(file: &Value) -> Result<&Vec<Value>, ApiError> {
    if file["openxclient"] != FILE_KIND {
        return Err(bad("This is not a file of rules that OpenXClient exported."));
    }
    if !matches!(file["version"].as_u64(), Some(1..=FILE_VERSION)) {
        return Err(bad(format!("This file is of another version: OpenXClient reads files of version 1 to {FILE_VERSION}.")));
    }
    let rules = file["rules"].as_array().ok_or_else(|| bad("This file holds no list of rules."))?;
    if rules.is_empty() {
        return Err(bad("This file holds no rules."));
    }
    if rules.len() > IMPORT_AT_MOST {
        return Err(bad(format!("This file holds {} rules: at most {IMPORT_AT_MOST} are imported at once.", rules.len())));
    }
    Ok(rules)
}

/// The values a rule of a file gives: its start and its stop, as of a stored rule (`values_of`);
/// its id, its switch, Milestone's bookkeeping and keys named like a secret are not taken.
fn file_values(raw: &Value) -> Map<String, Value> {
    let mut raw = raw.clone();
    super::events::without_hidden(&mut raw);
    values_of(&raw)
}

/// One thing a rule of a file names that this system lacks, with what the file calls it.
struct Lacking {
    kind: String,
    said: String,
    /// The rules (by their place in the file) that name it, and where.
    rules: Vec<usize>,
    places: Vec<String>,
}

/// One rule of a file: its name, what is to become of it, and the end of the detail of its Activity
/// entries ("; imported", with the ids replaced by those of this system).
struct Planned {
    name: String,
    plan: Plan,
    tail: String,
}

/// The ids a link value holds (a link, or a list of links), replaced where `map` names them.
fn mapped(v: &Value, map: &HashMap<String, String>) -> Value {
    let one = |l: &Value| match (l.get("type"), l["id"].as_str().and_then(|id| map.get(&id.to_lowercase()))) {
        (Some(kind), Some(new)) => json!({ "type": kind, "id": new }),
        _ => l.clone(),
    };
    match v {
        Value::Object(o) if o.contains_key("type") && o.contains_key("id") => one(v),
        Value::Array(a) => Value::Array(a.iter().map(|x| if x.get("type").is_some() { one(x) } else { x.clone() }).collect()),
        other => other.clone(),
    }
}

/// What a file calls something by id: its name from `names`, else "Unknown <kind>".
fn file_name(names: &Value, id: &str, kind: &str) -> String {
    names[id]["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(String::from).unwrap_or_else(|| format!("Unknown {}", one_of(kind)))
}

/// Whether `new` is an item of `kind` on this system, as the user's own login sees it: in the list
/// of that kind read for the file, a patrolling profile or monitor by its id, or one of Milestone's
/// own "All …" groups for a kind of group. Answers its name.
async fn exists_here(me: &Me, lists: &HashMap<String, Map<String, Value>>, kind: &str, new: &str) -> Option<String> {
    if let Some(name) = lists.get(kind).and_then(|l| l.get(new)).and_then(Value::as_str) {
        return Some(name.to_string());
    }
    // Milestone's own "All …" groups (`BUILT_IN`, in the order of the page's `ALL_GROUPS`), each of its kind of group only.
    let all = match kind { "cameraGroups" => Some(3), "microphoneGroups" => Some(4), "speakerGroups" => Some(5), "metadataGroups" => Some(6), _ => None };
    if all.is_some_and(|at| BUILT_IN[at] == new) {
        return all_group_name(new).map(String::from);
    }
    if kind == "patrollingProfiles" || kind == "monitors" {
        return me.client.item(kind, new).await.ok().and_then(|x| x["name"].as_str().or(x["displayName"].as_str()).map(String::from));
    }
    None
}

/// What becomes of every rule of a file, checked as a new or a changed rule is (`checked_rule`), each
/// against the rules Milestone has now (`stored`). A link to something Milestone does not have
/// (deleted, of another system, or not to be seen by this user) is lacking: `map` (old id to new id)
/// names what takes its place, which must be an item of the same kind here; a rule with something
/// lacking that `map` does not replace is `Needs` at a look and refused at the import. A rule that
/// replaces a stored rule may keep what that rule names already. Nothing is written. Answers, beside
/// the rules, what is lacking (`id → Lacking`).
async fn plan(app: &App, me: &Me, file: &Value, rules: &[Value], stored: &[Value], asked: &Map<String, Value>) -> Result<(Vec<Planned>, Vec<(String, Lacking)>, HashMap<String, Map<String, Value>>), ApiError> {
    let names = &file["names"];
    let values: Vec<Map<String, Value>> = rules.iter().map(file_values).collect();
    let links: Vec<Value> = values.iter().flat_map(|v| links_of(&Value::Object(v.clone()))).collect();
    let (_, why, lists) = names_why_and_lists(me, &links).await;
    let known_of = |raw: &Value| raw["id"].as_str().and_then(|id| guid(id, "a rule").ok()).and_then(|id| stored.iter().find(|r| r["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&id))).map(|r| (id, r)));
    // What each rule lacks: what Milestone has no name for, but what the stored rule it replaces names already.
    let mut lacking: Vec<(String, Lacking)> = vec![];
    let mut lacks: Vec<Vec<String>> = vec![];
    for (i, (raw, v)) in rules.iter().zip(&values).enumerate() {
        let kept: Vec<String> = known_of(raw).map(|(_, r)| links_of(r).iter().filter_map(|l| l["id"].as_str().map(str::to_lowercase)).collect()).unwrap_or_default();
        let mut mine = vec![];
        for (key, value) in v {
            for l in links_of(&json!({ "x": value })) {
                let (Some(kind), Some(id)) = (l["type"].as_str(), l["id"].as_str().map(str::to_lowercase)) else { continue };
                let Some(said) = why.get(&id).and_then(Value::as_str) else { continue };
                if kept.contains(&id) {
                    continue;
                }
                if !mine.contains(&id) {
                    mine.push(id.clone());
                }
                match lacking.iter_mut().find(|(x, _)| *x == id) {
                    Some((_, one)) => {
                        if !one.rules.contains(&i) { one.rules.push(i); }
                        if !one.places.contains(key) { one.places.push(key.clone()); }
                    }
                    None => lacking.push((id, Lacking { kind: kind.to_string(), said: said.to_string(), rules: vec![i], places: vec![key.clone()] })),
                }
            }
        }
        lacks.push(mine);
    }
    // What takes the place of each: only for what is lacking, each checked against the lists of this system.
    if asked.len() > MAP_AT_MOST {
        return Err(bad(format!("At most {MAP_AT_MOST} things of a file are replaced at once.")));
    }
    let mut map: HashMap<String, String> = HashMap::new();
    let mut replaced_names: HashMap<String, String> = HashMap::new();
    for (old, new) in asked {
        let old = old.to_lowercase();
        let Some((_, one)) = lacking.iter().find(|(id, _)| *id == old) else { continue };
        let what = one_of(&one.kind);
        let wrong = || bad(format!("What takes the place of the {what} “{}” is not a {what} of this system.", file_name(names, &old, &one.kind)));
        let new = new.as_str().and_then(|n| guid(n, "an item").ok()).map(|n| n.to_lowercase()).ok_or_else(wrong)?;
        let name = exists_here(me, &lists, &one.kind, &new).await.ok_or_else(wrong)?;
        replaced_names.insert(new.clone(), name);
        map.insert(old, new);
    }
    let mut seen: Vec<String> = vec![];
    let mut out = vec![];
    for ((raw, values), lacks) in rules.iter().zip(values).zip(lacks) {
        let name = raw["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("(no name)").to_string();
        let known = known_of(raw);
        let id = known.as_ref().map(|(id, _)| id.clone());
        let refuse = |why: String| Planned { name: name.clone(), plan: Plan::Refused { id: id.clone(), why }, tail: "; imported".into() };
        if !raw.is_object() {
            out.push(refuse("This is not a rule.".into()));
            continue;
        }
        if let Some(id) = &id {
            if seen.contains(id) {
                out.push(refuse("The file names this rule twice.".into()));
                continue;
            }
            seen.push(id.clone());
        }
        // Measured on 2026 R2: a rule of the Management Client or of a plug-in can be stored without an event group, and Milestone's own check refuses it.
        if values.get("startRuleType").is_none_or(|t| t == "Event") && values.get("startEventGroup").is_some_and(|g| g.as_str().is_some_and(|g| g.trim().is_empty())) {
            out.push(refuse("Milestone stores this rule without an event group and does not take it back in that form.".into()));
            continue;
        }
        let values: Map<String, Value> = values.iter().map(|(k, v)| (k.clone(), mapped(v, &map))).collect();
        let replaced: Vec<String> = lacks.iter().filter_map(|old| {
            let new = map.get(old)?;
            let kind = &lacking.iter().find(|(id, _)| id == old)?.1.kind;
            Some(format!("{} → {}", file_name(names, old, kind), replaced_names.get(new).map(String::as_str).unwrap_or(new)))
        }).collect();
        let tail = if replaced.is_empty() { "; imported".to_string() } else { crate::models::cut(&format!("; imported, {}", replaced.join(", ")), 600) };
        let left: Vec<String> = lacks.into_iter().filter(|old| !map.contains_key(old)).collect();
        let body = match checked_rule(app, me, &values, false).await {
            Ok(body) => body,
            Err(e) => {
                let said = super::Why::why(&e);
                let event = |side: &str| { let e = values.get(&format!("{side}EventType")).and_then(Value::as_str).unwrap_or("").to_lowercase(); file["events"][&e].as_str().map(String::from).unwrap_or(e) };
                out.push(refuse(match said.as_str() {
                    NO_START_EVENT => format!("This system has no event “{}”.", event("start")),
                    NO_STOP_EVENT => format!("This system has no event “{}”, which ends this rule.", event("stop")),
                    _ => said,
                }));
                continue;
            }
        };
        if !left.is_empty() {
            out.push(Planned { name: name.clone(), plan: Plan::Needs { id: id.clone(), was: known.map(|(_, r)| r["name"].as_str().unwrap_or("").to_string()), missing: left }, tail });
            continue;
        }
        let plan = match known {
            None => Plan::New(body),
            Some((id, before)) if changes_of(before, &body).is_empty() && before["enabled"] == false => Plan::Same { id },
            Some((id, before)) => Plan::Replaces { id, was: before["name"].as_str().unwrap_or("").to_string(), body },
        };
        out.push(Planned { name, plan, tail });
    }
    Ok((out, lacking, lists))
}

/// What became of one rule, for the page: `{name, outcome, id?, was?, said?, made?}`.
fn told(name: &str, outcome: &str, more: Value) -> Value {
    let mut v = json!({ "name": name, "outcome": outcome });
    if let (Some(o), Some(more)) = (v.as_object_mut(), more.as_object()) {
        o.extend(more.iter().filter(|(_, x)| !x.is_null()).map(|(k, x)| (k.clone(), x.clone())));
    }
    v
}

/// `POST /api/rules/import` with a file as `export` writes it (`{openxclient: "rules", version: 1 or 2,
/// rules, names?, events?}`, and `map`: `{"<id of the file>": "<id here>"}` for what this system lacks).
/// With `?look` it only says what would become of each rule: `new`, `replaces` (`was`: the name of
/// the rule now), `unchanged`, `needs` (`missing`: the ids it names that this system lacks) or
/// `refused` (`said`); and `missing`: each thing lacking once, `{id, kind, what, name, said, rules,
/// places, suggested, suggestedName}` (`name` as the file calls it; `suggested`: the one item of
/// the same kind here of that name, when there is exactly one). Without, it checks the file again
/// and writes one rule after the other, through the paths of the other routes, every rule switched
/// off: a new one is made switched off (`make`), one that replaces a rule switches that rule off and
/// then writes it whole (`patch_whole`), or makes it anew where Milestone does not take the change in
/// place (`make_anew`). Answers `created`, `changed`, `made anew`, `unchanged`, `refused`, `failed`
/// or `not done` for each. The page sends only the rules chosen. A rule Milestone then cannot read
/// stops the import, and so does the stop of the service; what was written stays, and Activity names
/// every rule with its outcome and what took the place of what.
pub async fn import(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, Json(file): Json<Value>) -> R {
    let look = q.contains_key("look");
    let rules = rules_of(&file)?;
    let asked = match &file["map"] {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err(bad("What takes the place of what must be named by id.")),
    };
    super::not_too_often(&me.user, "rule files", FILES_A_MINUTE)?;
    if !look {
        // However many rules it writes, an import counts once among the rule changes.
        super::not_too_often(&me.user, "rule changes", WRITES_A_MINUTE)?;
    }
    let stored = rules_readable(&app, &me).await?;
    let (planned, lacking, lists) = plan(&app, &me, &file, rules, &stored, &asked).await?;
    if look {
        let needs: Vec<usize> = planned.iter().enumerate().filter(|(_, p)| matches!(p.plan, Plan::Needs { .. })).map(|(i, _)| i).collect();
        let said: Vec<Value> = planned.iter().map(|p| match &p.plan {
            Plan::New(_) => told(&p.name, "new", Value::Null),
            Plan::Replaces { id, was, .. } => told(&p.name, "replaces", json!({ "id": id, "was": was })),
            Plan::Same { id } => told(&p.name, "unchanged", json!({ "id": id })),
            Plan::Needs { id, was, missing } => told(&p.name, "needs", json!({ "id": id, "was": was, "missing": missing })),
            Plan::Refused { id, why } => told(&p.name, "refused", json!({ "id": id, "said": why })),
        }).collect();
        let missing: Vec<Value> = lacking.into_iter().filter_map(|(id, one)| {
            let rules: Vec<usize> = one.rules.into_iter().filter(|i| needs.contains(i)).collect();
            if rules.is_empty() {
                return None;
            }
            let name = file["names"][&id]["name"].as_str().map(str::trim).filter(|n| !n.is_empty()).map(String::from);
            let alike: Vec<(&String, &Value)> = name.as_ref().map(|n| lists.get(&one.kind).into_iter().flatten().filter(|(_, x)| x.as_str().is_some_and(|x| x.trim().to_lowercase() == n.to_lowercase())).collect()).unwrap_or_default();
            let suggested = if alike.len() == 1 { Some(alike[0]) } else { None };
            Some(json!({ "id": id, "kind": one.kind, "what": one_of(&one.kind), "name": name, "said": one.said, "rules": rules, "places": one.places,
                "suggested": suggested.map(|(id, _)| id), "suggestedName": suggested.map(|(_, n)| n) }))
        }).collect();
        return Ok(Json(json!({ "rules": said, "missing": missing })));
    }
    let mut said = vec![];
    let mut stopped: Option<String> = None;
    let total = planned.len();
    for Planned { name, plan: p, tail } in planned {
        if let Some(why) = &stopped {
            said.push(told(&name, "not done", json!({ "said": why })));
            continue;
        }
        if super::stopping() {
            stopped = Some("The service is stopping.".into());
            said.push(told(&name, "not done", json!({ "said": "The service is stopping." })));
            continue;
        }
        let (outcome, more, error) = match p {
            Plan::Same { id } => ("unchanged", json!({ "id": id }), None),
            Plan::Refused { id, why } => {
                let action = if id.is_some() { "Rule changed" } else { "Rule created" };
                note_refused(&app, &me.user, action, &format!("{name}{tail}"), &why);
                ("refused", json!({ "id": id, "said": why }), None)
            }
            Plan::Needs { id, missing, .. } => {
                let why = missing.first().and_then(|old| lacking.iter().find(|(x, _)| x == old)).map(|(old, one)| format!("Nothing of this system was chosen for the {} “{}”.", one_of(&one.kind), file_name(&file["names"], old, &one.kind))).unwrap_or_default();
                let action = if id.is_some() { "Rule changed" } else { "Rule created" };
                note_refused(&app, &me.user, action, &format!("{name}{tail}"), &why);
                ("refused", json!({ "id": id, "said": why }), None)
            }
            Plan::New(body) => match make(&app, &me, &body, false, "Rule created", &name, &tail).await {
                Ok(id) => ("created", json!({ "id": id }), None),
                Err(e) => ("failed", json!({ "made": e.1["made"] }), Some(e)),
            },
            Plan::Replaces { id, was, body } => match replace_one(&app, &me, &id, &was, body, &tail).await {
                Ok(Some(new)) => ("made anew", json!({ "id": new, "was": was }), None),
                Ok(None) => ("changed", json!({ "id": id, "was": was }), None),
                Err(e) => ("failed", json!({ "id": id, "was": was, "made": e.1["made"] }), Some(e)),
            },
        };
        let mut one = told(&name, outcome, more);
        if let Some(e) = error {
            one["said"] = json!(super::Why::why(&e));
            if e.1.get("unreadable").is_some() {
                stopped = Some("Milestone cannot read its rules since a rule of this file was written.".into());
            }
        }
        said.push(one);
    }
    if let Some(why) = &stopped {
        let left: Vec<String> = said.iter().filter(|x| x["outcome"] == "not done").map(|x| format!("“{}”", x["name"].as_str().unwrap_or(""))).collect();
        app.store.audit(&me.user, "Rules import stopped", &format!("{} of {total} done; {why} Not done: {}", rules_word(total - left.len()), left.join(", ")), false);
    }
    Ok(Json(json!({ "rules": said, "stopped": stopped })))
}

/// A rule of a file written over the rule `id` (called `was`): switched off first, so that its new
/// shape is never live, then written whole; made anew where Milestone does not take that in place.
/// Answers the new id when it was made anew. `tail` ends the detail of its Activity entries.
async fn replace_one(app: &App, me: &Me, id: &str, was: &str, body: Map<String, Value>, tail: &str) -> Result<Option<String>, ApiError> {
    let before = read_rule(app, me, id).await?;
    let was = before["name"].as_str().unwrap_or(was).to_string();
    if before["enabled"] != false {
        let off = me.client.call(Method::PATCH, &format!("rules/{id}"), Some(json!({ "enabled": false }))).await;
        note(app, &me.user, "Rule changed", &format!("{was}: enabled: true -> false; imported"), &off);
        off.map_err(refused)?;
        read_back(app, me, id, &was).await?;
    }
    match patch_whole(app, me, id, &was, &before, body.clone(), tail).await {
        Ok(_) => Ok(None),
        Err(e) if e.0 == StatusCode::CONFLICT && e.1["replace"] == true => Ok(Some(make_anew(app, me, id, &was, &body, false, tail).await?.0)),
        Err(e) => Err(e),
    }
}

/// `DELETE /api/rules/{id}`
pub async fn remove(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "a rule")?;
    let before = read_rule(&app, &me, &id).await?;
    let name = before["name"].as_str().unwrap_or(&id).to_string();
    let result = me.client.call(Method::DELETE, &format!("rules/{id}"), None).await;
    note(&app, &me.user, "Rule deleted", &name, &result);
    result.map_err(|e| if e.status == Some(404) { not_found("This rule") } else { refused(e) })?;
    Ok(Json(json!({ "ok": true, "name": name })))
}

/// `POST /api/rules/{id}/remove-unreadable`: administrators remove a rule that Milestone cannot
/// read back, through the SOAP Configuration API (the one way that worked, measured on 2026 R2).
/// Only a rule this service wrote and could then not read is taken (Milestone cannot say which of
/// its rules is the cause, and this way removes any). It is forgotten once the rules can be read.
pub async fn remove_unreadable(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, "a rule")?;
    if !me.admin {
        return Err(fail(StatusCode::FORBIDDEN, "Only members of the Administrators role in Milestone may do this"));
    }
    let Some(known) = remembered(&app).into_iter().find(|x| x["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&id))) else {
        return Err(conflict("This rule is not one the service wrote and Milestone could then not read, so it is not removed this way."));
    };
    let name = known["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("a rule").to_string();
    let detail = format!("{name} ({id})");
    if let Err(e) = me.client.remove_rule(&id).await {
        note_refused(&app, &me.user, "Unreadable rule removed", &detail, &e);
        return Err(refused(e));
    }
    match me.client.call(Method::GET, "rules?disabled", None).await {
        Ok(read) => {
            remember(&app, &id, &name, false);
            let still = read["array"].as_array().into_iter().flatten().any(|r| r["id"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(&id)));
            if still {
                app.store.audit(&me.user, "Unreadable rule removed", &format!("{detail}: Milestone said it was removed, and it still lists the rule; its rules can be read again"), false);
                return Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone said the rule “{name}” was removed, and it still lists it. Its rules can be read again.")));
            }
            app.store.audit(&me.user, "Unreadable rule removed", &format!("{detail}; Milestone can read its rules again"), true);
            Ok(Json(json!({ "ok": true })))
        }
        Err(e) if is_unreadable(&e) => {
            app.store.audit(&me.user, "Unreadable rule removed", &format!("{detail}: removed, and Milestone still cannot read its rules"), false);
            Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("Milestone removed the rule “{name}”, and it still cannot read its rules: another rule is stored in a shape it cannot read back."), "unreadable": remembered(&app) })))
        }
        Err(e) => {
            app.store.audit(&me.user, "Unreadable rule removed", &format!("{detail}: removed; whether Milestone can read its rules again is not known ({})", said(&e)), true);
            Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone removed the rule “{name}”, and its rules could not be read again to see it: {}.", said(&e))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_rule_comes_without_what_is_named_like_a_secret() {
        const RULE: &str = "cccccccc-0000-4000-8000-000000000001";
        let base = crate::recorders::tests::stand_in(|head, _| match head {
            h if h.contains("/IDP/connect/token") => (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into()),
            h if h.contains(&format!("/rules/{RULE}")) => (200, json!({ "data": { "id": RULE, "name": "Night", "apiKey": "PLANTED-a", "action": { "password": "PLANTED-b" } } }).to_string()),
            _ => (404, "{}".into()),
        });
        let (app, at) = crate::api::tests::served("rule-hidden", None, true).await;
        crate::api::tests::sign_in(&app, "boss", "boss", true, &base);
        let (status, said) = crate::api::tests::ask(at, "GET", &format!("/api/rules/{RULE}"), &[("Cookie", "oxc_session=boss")], "").await;
        assert!(status == 200 && said.contains("Night") && !said.contains("PLANTED"), "{status} {said}");
    }

    #[tokio::test]
    async fn a_rule_saved_again_loses_what_no_longer_exists_and_keeps_what_does() {
        const RULE: &str = "cccccccc-0000-4000-8000-000000000011";
        const EVENT: &str = "cccccccc-0000-4000-8000-000000000012";
        const CAM: &str = "cccccccc-0000-4000-8000-000000000013";
        const PLUGIN_ITEM: &str = "cccccccc-0000-4000-8000-000000000014";
        const GONE: &str = "cccccccc-0000-4000-8000-000000000015";
        let writes = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let kept = writes.clone();
        let base = crate::recorders::tests::stand_in(move |head, body| {
            let given: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let choice = |of: &str| json!({ "canSet": true, "valueType": "enum", "options": [{ "value": of }] });
            let cameras = json!({ "canSet": true, "valueType": "pathList", "type": ["cameras"] });
            if head.contains("/IDP/connect/token") {
                (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into())
            } else if head.contains("/mipItems") {
                (200, json!({ "array": [{ "Id": PLUGIN_ITEM, "Name": "Bell" }] }).to_string())
            } else if head.contains("/mipKinds") {
                (200, json!({ "array": [] }).to_string())
            } else if head.contains("rules?definitions") {
                // Every key given is asked, then how the rule stops.
                let mut params = given.clone();
                params["stopRuleType"] = json!("");
                let defs = json!({
                    "name": { "canSet": true, "valueType": "string" }, "startRuleType": choice("Event"), "startEventGroup": choice("G"), "startEventType": choice(EVENT),
                    "startEventSources": cameras, "startActions": { "canSet": true, "valueType": "separator" }, "start.StartRecording.DeviceIds": cameras,
                    "start.PtzMoveToPreset.PresetId": { "canSet": true, "valueType": "path", "type": ["ptzPresets"] }, "stopRuleType": choice("None"),
                });
                (400, json!({ "error": { "httpCode": 400, "details": [{ "errorText": "Bad request: parameters missing" }] }, "params": params, "definitions": defs }).to_string())
            } else if head.starts_with("PATCH ") {
                kept.lock().unwrap().push(body.to_string());
                (200, json!({ "state": "Success" }).to_string())
            } else if head.contains(&format!("/rules/{RULE}")) {
                (200, json!({ "data": { "id": RULE, "name": "Night", "enabled": true } }).to_string())
            } else {
                (404, "{}".into())
            }
        });
        let (app, at) = crate::api::tests::served("rule-gone-links", None, true).await;
        crate::api::tests::sign_in(&app, "linker", "linker", true, &base);
        let headers = [("Cookie", "oxc_session=linker"), ("Content-Type", "application/json")];
        let link = |kind: &str, id: &str| json!({ "type": kind, "id": id });
        let (all, plugin, gone, camera) = (link("unknown", BUILT_IN[3]), link("unknown", PLUGIN_ITEM), link("unknown", GONE), link("cameras", CAM));
        let rule = |sources: Value, devices: Value, preset: Option<Value>| {
            let mut v = json!({ "name": "Night", "startRuleType": "Event", "startEventGroup": "G", "startEventType": EVENT, "startEventSources": sources,
                "startActions": "StartRecording", "start.StartRecording.DeviceIds": devices, "stopRuleType": "None" });
            if let Some(p) = preset {
                v["start.PtzMoveToPreset.PresetId"] = p;
            }
            json!({ "rule": v }).to_string()
        };
        let path = format!("/api/rules/{RULE}");
        let some = json!([camera, gone, all, plugin]);
        let (status, said) = crate::api::tests::ask(at, "PUT", &path, &headers, &rule(some.clone(), some.clone(), None)).await;
        assert_eq!(status, 200, "{said}");
        let written: Value = serde_json::from_str(&writes.lock().unwrap()[0]).unwrap();
        let left = json!([camera, all, plugin]);
        assert_eq!((&written["startEventSources"], &written["start.StartRecording.DeviceIds"]), (&left, &left), "{written}");

        // A single link that is gone blocks the save, and so does a list with nothing left in it.
        let (status, said) = crate::api::tests::ask(at, "PUT", &path, &headers, &rule(left.clone(), left.clone(), Some(gone.clone()))).await;
        assert!(status == 400 && said.contains("names what no longer exists: choose another."), "{status} {said}");
        let (status, said) = crate::api::tests::ask(at, "PUT", &path, &headers, &rule(json!([gone]), left.clone(), None)).await;
        assert_eq!((status, said.as_str()), (400, "Choose at least one source."));
        let (status, said) = crate::api::tests::ask(at, "PUT", &path, &headers, &rule(left.clone(), json!([gone]), None)).await;
        assert!(status == 400 && said.contains("needs a value"), "{status} {said}");
        assert_eq!(writes.lock().unwrap().len(), 1);

        // Somebody who is no administrator may just not see it: nothing is removed for them.
        crate::api::tests::sign_in(&app, "plain", "plain", false, &base);
        let plain = [("Cookie", "oxc_session=plain"), ("Content-Type", "application/json")];
        let (status, said) = crate::api::tests::ask(at, "PUT", &path, &plain, &rule(some.clone(), left.clone(), None)).await;
        assert!(status == 400 && said.contains("names what was deleted or what you may not see"), "{status} {said}");
        assert_eq!(writes.lock().unwrap().len(), 1);
    }

    /// What was read before a change of the configuration is not kept after it.
    #[tokio::test]
    async fn a_reading_that_began_before_a_configuration_change_is_not_kept_after_it() {
        let of = |base: &str| crate::milestone::Milestone::for_user(&crate::models::ConnectionSettings { server_url: base.into(), username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let (here, other) = (of("https://late-reading.vms.example"), of("https://other.vms.example"));
        // The change comes while Milestone's answer is on its way: whoever asked gets it, nobody after.
        let read = kept(&here, "names", async {
            forget_kept_of("https://late-reading.vms.example");
            Some(json!("Old gate"))
        }).await;
        assert_eq!((read, kept_now(&here, "names")), (Some(json!("Old gate")), None));
        assert_eq!(kept(&here, "names", async { Some(json!("New gate")) }).await, Some(json!("New gate")));
        assert_eq!(kept_now(&here, "names"), Some(json!("New gate")));
        // A change of another management server is none of this one.
        kept(&here, "more", async { forget_kept_of("https://other.vms.example"); Some(json!(1)) }).await;
        assert_eq!((kept_now(&here, "more"), kept_now(&other, "more")), (Some(json!(1)), None));
    }

    #[tokio::test]
    async fn a_patrolling_profile_of_a_rule_is_named_by_its_id() {
        const ROUND: &str = "bbbbbbbb-0000-4000-8000-000000000001";
        let base = crate::recorders::tests::stand_in(|head, _| match head {
            h if h.contains("/IDP/connect/token") => (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into()),
            h if h.contains(&format!("/patrollingProfiles/{ROUND}")) => (200, json!({ "data": { "id": ROUND, "name": "Night round" } }).to_string()),
            _ => (404, "{}".into()),
        });
        let client = crate::milestone::Milestone::for_user(&crate::models::ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let me = Me::new("anna".into(), "S-1".into(), true, std::sync::Arc::new(client));
        let link = |id: &str| json!({ "type": "patrollingProfiles", "id": id });
        let gone = ROUND.replace("01", "02");
        let (names, why) = names_and_why(&me, &[link(ROUND), link(&gone), link(BUILT_IN[0])]).await;
        assert_eq!(Value::Object(names), json!({ ROUND: "Night round", gone.as_str(): "Unknown patrolling profile" }));
        assert!(why[&gone].as_str().unwrap().starts_with("Milestone has no patrolling profile of this id"));
    }

    #[tokio::test]
    async fn a_generic_event_is_named_by_the_shadow_id_too() {
        const SHADOW: &str = "eeeeeeee-0000-4000-8000-00000000000a";
        let base = crate::recorders::tests::stand_in(|head, _| {
            if head.contains("/IDP/connect/token") {
                return (200, "{\"access_token\":\"t\",\"expires_in\":3600}".into());
            }
            (200, json!({ "array": [{ "id": "eeeeeeee-0000-4000-8000-00000000000b", "shadowId": SHADOW.to_uppercase(), "name": "Gate line" }] }).to_string())
        });
        let client = crate::milestone::Milestone::for_user(&crate::models::ConnectionSettings { server_url: base, username: "anna".into(), password: Some("x".into()), ..Default::default() }).unwrap();
        let me = Me::new("anna".into(), "S-1".into(), true, std::sync::Arc::new(client));
        let (names, why) = names_and_why(&me, &[json!({ "type": "genericEvents", "id": SHADOW })]).await;
        assert_eq!((&names[SHADOW], why.len()), (&json!("Gate line"), 0));
    }

    #[test]
    fn an_action_named_twice_is_refused_so_a_list_cannot_cause_a_look_ahead_each() {
        assert_eq!(each_once("StopRecording;SetBookmark").ok(), Some(vec!["StopRecording", "SetBookmark"]));
        let plugin = "MIPAction:cccccccc-0000-4000-8000-000000000001";
        assert!(each_once(&[plugin; 500].join(";")).is_err());
    }

    #[test]
    fn a_key_belongs_to_the_start_or_the_stop_of_a_rule_or_to_neither() {
        for k in ["name", "startEventSources", "timeOfDayBetween.StartTime", "start.SetBookmark.DeviceIds", "schedule.Weekly.Days", "start.MIPAction2:3232f964-5297-4b73-a8fb-3bd2f380d211.Items2"] {
            assert!(is_start(k) && !is_stop(k), "{k}");
        }
        for k in ["stopRuleType", "timerTime", "stop.StopRecording.Delay", "stopEventSources"] {
            assert!(is_stop(k) && !is_start(k), "{k}");
        }
        for k in ["enabled", "id", "start.Set Bookmark.x", "stop..Delay", "relations", "nothing.always", "start.x", "schedule."] {
            assert!(!is_start(k) && !is_stop(k), "{k}");
        }
        assert!(stops()["StopRecording"]["params"]["stop.StopRecording.Delay"]["def"]["valueType"] == "int");
    }
}
