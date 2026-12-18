//! Maps: OpenXClient's own objects under the area Visuals, a floor plan (a picture, uploaded in a later phase) or a
//! geographic map (tiles, `tiles.rs`) with the cameras and the links to other maps placed on it. Administrators make,
//! change, copy and delete them (`admin_only` by the path `viewitems`) and choose the Milestone roles whose members
//! see them; administrators see every one. A map grants nothing: a viewer gets the cameras their own login may read,
//! and a link to a map they may not see does not open. Made as `dashboards.rs` is (4.5).

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map as Object, Value};
use uuid::Uuid;

use super::dashboards::{role_names, roles_of};
use super::{bad, conflict, fail, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{counted, cut, Map};

const KINDS: [&str; 2] = ["floorplan", "geo"];
/// How a camera is drawn: its own icon.
const CAMERA_KINDS: [&str; 4] = ["fixed", "dome", "panoramic", "default"];
/// What a link shows as its icon.
const ICONS: [&str; 5] = ["building", "floor", "stairs", "gate", "map"];
const MAPS_AT_MOST: usize = 200;
const CAMERAS_AT_MOST: usize = 500;
const LINKS_AT_MOST: usize = 50;
const ROLES_AT_MOST: usize = 500;
/// What one map may take of the database.
const BYTES_AT_MOST: usize = 512 * 1024;
/// The longest view cone of a camera: a fraction of the width of the picture on a floor plan, metres on a geographic map.
const RANGE_AT_MOST_PLAN: f64 = 1.0;
const RANGE_AT_MOST_GEO: f64 = 10_000.0;
/// The latitude the map of the web ends at (Web Mercator).
const LATITUDE_AT_MOST: f64 = 85.0511;
const ZOOM_AT_MOST: f64 = 24.0;
/// Maps made, changed, copied and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// The list of the maps a user sees and the maps opened, together.
const SHOWN_A_MINUTE: u32 = 120;
const WHAT: &str = "This map";
const NOT_SHARED: &str = "This map is not shared with you.";

fn number(o: &Object<String, Value>, key: &str, from: f64, to: f64, what: &str) -> Result<f64, String> {
    o.get(key).and_then(Value::as_f64).filter(|n| n.is_finite() && (from..=to).contains(n)).ok_or_else(|| format!("The {what} of a map item is a number from {from} to {to}."))
}

fn short_id(o: &Object<String, Value>) -> String {
    o.get("id").and_then(Value::as_str).filter(|s| (1..=36).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).map(str::to_string).unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..8].to_string())
}

/// The place of an item: 0 to 1 across and down a floor plan, longitude and latitude on a geographic map.
fn place(o: &Object<String, Value>, kind: &str) -> Result<(f64, f64), String> {
    if kind == "geo" {
        Ok((number(o, "x", -180.0, 180.0, "longitude")?, number(o, "y", -LATITUDE_AT_MOST, LATITUDE_AT_MOST, "latitude")?))
    } else {
        Ok((number(o, "x", 0.0, 1.0, "place")?, number(o, "y", 0.0, 1.0, "place")?))
    }
}

/// The view cone of a camera: where it looks (degrees clockwise from north or from the top of the picture), how wide, how far.
fn cone(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("The view cone of a camera is an object.")?;
    let dir = match o.get("dir") {
        None | Some(Value::Null) => 0.0,
        Some(_) => number(o, "dir", 0.0, 360.0, "direction")? % 360.0,
    };
    let angle = number(o, "angle", 1.0, 360.0, "opening angle")?;
    let range = number(o, "range", f64::MIN_POSITIVE, if kind == "geo" { RANGE_AT_MOST_GEO } else { RANGE_AT_MOST_PLAN }, "range")?;
    Ok(json!({ "dir": dir, "angle": angle, "range": range }))
}

fn camera(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A camera of a map is an object.")?;
    let id = o.get("camera").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or("A camera of a map is named by its id.")?;
    let how = o.get("kind").and_then(Value::as_str).unwrap_or("default");
    let how = CAMERA_KINDS.iter().find(|k| **k == how).ok_or("A camera is fixed, a dome, panoramic or plain.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "camera": id, "kind": how, "x": x, "y": y });
    if let Some(c) = o.get("cone").filter(|c| !c.is_null()) {
        out["cone"] = cone(c, kind)?;
    }
    Ok(out)
}

fn link(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A link of a map is an object.")?;
    let name = o.get("name").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("A link needs a name of up to 100 characters, on one line.".into());
    }
    let icon = o.get("icon").and_then(Value::as_str).unwrap_or("map");
    let icon = ICONS.iter().find(|i| **i == icon).ok_or("A link has one of the icons offered.")?;
    let target = o.get("target").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or("A link names the map it leads to by its id.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "name": name, "icon": icon, "target": target, "x": x, "y": y });
    if let Some(s) = o.get("start").filter(|s| !s.is_null()) {
        let s = s.as_object().ok_or("The start of a link is an object.")?;
        // The target may be of the other kind: its own kind decides what the place means.
        out["start"] = json!({ "x": number(s, "x", -1e6, 1e6, "start")?, "y": number(s, "y", -1e6, 1e6, "start")?, "zoom": number(s, "zoom", 0.0, ZOOM_AT_MOST, "zoom")? });
    }
    Ok(out)
}

/// The items of a map as they are kept: `{v: 1, cameras, links}`, every item checked, only its keys. A later version
/// adds more kinds of item under their own keys; `v` says which this is.
pub fn checked(v: &Value, kind: &str) -> Result<Value, String> {
    let list = |key: &str, most: usize, what: &str| -> Result<Vec<Value>, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(vec![]),
            Some(Value::Array(a)) if a.len() <= most => Ok(a.clone()),
            Some(Value::Array(_)) => Err(format!("A map holds at most {most} {what}.")),
            Some(_) => Err(format!("A map holds a list of {what}.")),
        }
    };
    let cameras: Vec<Value> = list("cameras", CAMERAS_AT_MOST, "cameras")?.iter().map(|c| camera(c, kind)).collect::<Result<_, _>>()?;
    let links: Vec<Value> = list("links", LINKS_AT_MOST, "links")?.iter().map(|l| link(l, kind)).collect::<Result<_, _>>()?;
    let mut seen = HashSet::new();
    if !cameras.iter().chain(&links).all(|i| seen.insert(i["id"].as_str().unwrap_or("").to_string())) {
        return Err("Two items of a map have the same id.".into());
    }
    let out = json!({ "v": 1, "cameras": cameras, "links": links });
    if out.to_string().len() > BYTES_AT_MOST {
        return Err("This map is too large.".into());
    }
    Ok(out)
}

fn count_of(m: &Map, key: &str) -> usize {
    m.items.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

// ---------- who sees one

fn sees(roles: &[String], mine: &Option<HashSet<String>>) -> bool {
    mine.as_ref().is_none_or(|mine| roles.iter().any(|r| mine.contains(r)))
}

/// `GET /api/viewing/maps`: the maps this user sees, without their items.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "maps shown", SHOWN_A_MINUTE)?;
    let roles = roles_of(&app, &me).await?;
    let store = app.store.clone();
    let heads = tokio::task::spawn_blocking(move || store.map_heads()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))?;
    let items: Vec<Value> = heads.into_iter().filter(|(_, _, _, of)| sees(of, &roles)).map(|(id, name, kind, _)| json!({ "id": id, "name": name, "kind": kind })).collect();
    Ok(Json(json!({ "items": items })))
}

/// `GET /api/viewing/maps/{id}`: one map to draw. 404 when it is gone, 403 when it is not shared with this user.
pub async fn seen_one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "maps shown", SHOWN_A_MINUTE)?;
    let store = app.store.clone();
    let m = tokio::task::spawn_blocking(move || store.map(id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The map could not be read"))?.ok_or_else(|| not_found(WHAT))?;
    let roles = roles_of(&app, &me).await?;
    if !sees(&m.roles, &roles) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_SHARED));
    }
    let seen = me.sees(&app, false).await;
    let others: HashMap<String, Vec<String>> = app.store.map_heads().into_iter().map(|(id, _, _, of)| (id.to_string(), of)).collect();
    Ok(Json(json!({ "id": m.id, "name": m.name, "kind": m.kind, "items": for_viewer(m.items, seen.as_deref(), &roles, &others) })))
}

/// What a viewer who is no administrator gets of the items: only the cameras their own login may read, and a link
/// to a map they may not see without the map it leads to (`open: false`, no `target`), one to a map that is gone as
/// `gone`. The link keeps its own name: it is the administrator's word, not the target's.
fn for_viewer(mut items: Value, seen: Option<&crate::milestone::Visible>, roles: &Option<HashSet<String>>, maps: &HashMap<String, Vec<String>>) -> Value {
    if let (Some(seen), Some(cameras)) = (seen, items.get_mut("cameras").and_then(Value::as_array_mut)) {
        cameras.retain(|c| c["camera"].as_str().is_some_and(|id| seen.cameras.contains(&id.to_lowercase())));
    }
    if let Some(links) = items.get_mut("links").and_then(Value::as_array_mut) {
        for l in links {
            let target = l["target"].as_str().unwrap_or("").to_lowercase();
            let (gone, open) = match maps.get(&target) {
                None => (true, false),
                Some(of) => (false, sees(of, roles)),
            };
            l["open"] = json!(open);
            l["gone"] = json!(gone);
            if !open {
                if let Some(o) = l.as_object_mut() {
                    o.remove("target");
                    o.remove("start");
                }
            }
        }
    }
    items
}

// ---------- made and changed by administrators

/// What a page sends of a map; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Asked {
    name: Option<String>,
    kind: Option<String>,
    roles: Option<Vec<String>>,
    items: Option<Value>,
    /// When it was last written as the page read it: a change of somebody else since is a conflict.
    modified: Option<DateTime<Utc>>,
}

/// What was asked, checked, over what was there before. A role that went from Milestone meanwhile goes from the map;
/// one it never had is refused. The kind is set when it is made and never changes (the places of its items mean
/// something else on the other kind).
fn shaped(asked: Asked, before: &Map, names: &HashMap<String, String>, making: bool) -> Result<Map, ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "A map", NAME_AT_MOST)?;
    let kind = match asked.kind.as_deref() {
        None if !making => before.kind.clone(),
        Some(k) if KINDS.contains(&k) && (making || k == before.kind) => k.to_string(),
        Some(k) if KINDS.contains(&k) => return Err(bad("The kind of a map cannot be changed.")),
        _ => return Err(bad("A map is a floor plan or a geographic map.")),
    };
    let mut roles: Vec<String> = vec![];
    for r in asked.roles.unwrap_or_else(|| before.roles.clone()) {
        if roles.len() >= ROLES_AT_MOST {
            return Err(bad(format!("A map names at most {ROLES_AT_MOST} roles.")));
        }
        let id = Uuid::parse_str(r.trim()).map(|u| u.to_string()).map_err(|_| bad("A role is named by its id."))?;
        if !names.contains_key(&id) && !before.roles.contains(&id) {
            return Err(bad("A role of this map is not known to Milestone. Choose it again."));
        }
        if names.contains_key(&id) && !roles.contains(&id) {
            roles.push(id);
        }
    }
    let items = match asked.items {
        None => before.items.clone(),
        Some(v) => checked(&v, &kind).map_err(bad)?,
    };
    Ok(Map { id: before.id, name, kind, roles, items, modified: before.modified })
}

fn seen_by(m: &Map, names: &HashMap<String, String>) -> String {
    if m.roles.is_empty() {
        return "administrators only".into();
    }
    m.roles.iter().map(|r| names.get(r).cloned().unwrap_or_else(|| r.clone())).collect::<Vec<_>>().join(", ")
}

fn kind_words(kind: &str) -> &'static str {
    if kind == "geo" { "geographic map" } else { "floor plan" }
}

/// A map in words, for Activity: "floor plan, seen by Guards; 3 cameras, 1 link".
fn words(m: &Map, names: &HashMap<String, String>) -> String {
    format!("{}, seen by {}; {}, {}", kind_words(&m.kind), seen_by(m, names), counted(count_of(m, "cameras"), "camera"), counted(count_of(m, "links"), "link"))
}

/// What a change changed, in words.
fn changes(before: &Map, after: &Map, names: &HashMap<String, String>) -> Vec<String> {
    let quoted = |v: &str| json!(cut(v, 200)).to_string();
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", quoted(&before.name), quoted(&after.name)));
    }
    if before.roles != after.roles {
        parts.push(format!("seen by: {} -> {}", quoted(&seen_by(before, names)), quoted(&seen_by(after, names))));
    }
    if before.items != after.items {
        let (c, l) = ((count_of(before, "cameras"), count_of(after, "cameras")), (count_of(before, "links"), count_of(after, "links")));
        parts.push(format!("items: {} -> {}, {} -> {}", counted(c.0, "camera"), counted(c.1, "camera"), counted(l.0, "link"), counted(l.1, "link")));
    }
    parts
}

/// Writes a new map, unless there are as many as there may be or one has its name.
fn write_new(app: &App, m: &mut Map) -> Result<(), ApiError> {
    let _editing = app.store.editing();
    let all = app.store.map_heads();
    if all.len() >= MAPS_AT_MOST {
        return Err(conflict(format!("There are {MAPS_AT_MOST} maps already, the most there may be.")));
    }
    if all.iter().any(|x| x.1.eq_ignore_ascii_case(&m.name)) {
        return Err(conflict(format!("A map named “{}” exists already.", m.name)));
    }
    kept(app.store.try_save_map(m))
}

/// `GET /api/viewitems/maps`: every map without its items, with the names of Milestone's roles.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    let items: Vec<Value> = app.store.map_heads().into_iter().map(|(id, name, kind, roles)| json!({ "id": id, "name": name, "kind": kind, "roles": roles })).collect();
    Ok(Json(json!({ "items": items, "names": names })))
}

/// `GET /api/viewitems/maps/{id}`: one map whole, with the names of Milestone's roles.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    let m = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "map": m, "names": names })))
}

/// `POST /api/viewitems/maps`: a new map.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "A map", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Map created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(&refused)?;
    let mut m = shaped(asked, &Map::default(), &names, true).map_err(&refused)?;
    let written = write_new(&app, &mut m);
    note(&app, &who, "Map created", &format!("{}: {}", m.name, words(&m, &names)), &written);
    written?;
    Ok(Json(json!(m)))
}

/// `PUT /api/viewitems/maps/{id}`: a map changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let before = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Map changed", &before.name, &e); e };
    super::unchanged_since(asked.modified, before.modified, WHAT, OPEN_AGAIN).map_err(&refused)?;
    let names = role_names(&app, &me).await.map_err(&refused)?;
    let mut m = shaped(asked, &before, &names, false).map_err(&refused)?;
    let parts = changes(&before, &m, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // Milestone was asked meanwhile: what is written goes by the maps as they are now.
    let written = {
        let _editing = app.store.editing();
        match app.store.map(id) {
            None => Err(not_found(WHAT)),
            Some(now) if now.modified != before.modified => Err(conflict(format!("{WHAT} was changed by somebody else meanwhile. {OPEN_AGAIN}"))),
            _ if app.store.map_heads().iter().any(|x| x.0 != id && x.1.eq_ignore_ascii_case(&m.name)) => Err(conflict(format!("A map named “{}” exists already.", m.name))),
            _ => kept(app.store.try_save_map(&mut m)),
        }
    };
    note(&app, &who, "Map changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(json!(m)))
}

#[derive(Deserialize)]
pub struct CopyAsked {
    name: Option<String>,
}

/// `POST /api/viewitems/maps/{id}/copy`: a copy under another name, seen by the same roles.
pub async fn copy(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<CopyAsked>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let from = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let name = name_of(asked.name.as_deref(), "A map", NAME_AT_MOST).inspect_err(|e| note_refused(&app, &who, "Map copied", &from.name, e))?;
    let mut m = Map { id: Uuid::new_v4(), name, ..from.clone() };
    let written = write_new(&app, &mut m);
    note(&app, &who, "Map copied", &format!("{} → {}", from.name, m.name), &written);
    written?;
    Ok(Json(json!(m)))
}

/// `DELETE /api/viewitems/maps/{id}`. A link that leads to it says it is gone.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let m = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let written = kept(app.store.try_delete_map(id));
    note(&app, &who, "Map deleted", &m.name, &written);
    written?;
    super::done()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAM: &str = "cccccccc-0000-4000-8000-000000000001";

    fn with(camera: Value, kind: &str) -> Result<Value, String> {
        checked(&json!({ "cameras": [camera] }), kind)
    }

    #[test]
    fn a_map_keeps_only_the_keys_of_its_items_and_checks_every_value() {
        let made = checked(&json!({ "v": 9, "extra": 1, "cameras": [
            { "id": "a1", "camera": CAM.to_uppercase(), "kind": "dome", "x": 0.25, "y": 0.5, "onclick": "x", "cone": { "dir": 370.0 - 20.0, "angle": 90, "range": 0.3, "more": 1 } },
            { "camera": CAM, "x": 1, "y": 0 }],
            "links": [{ "id": "l1", "name": "Floor <b>2</b>", "icon": "stairs", "target": CAM, "x": 0.1, "y": 0.9, "start": { "x": 0.5, "y": 0.5, "zoom": 2 }, "script": 1 }] }), "floorplan").unwrap();
        assert!(made.get("extra").is_none() && made["cameras"][0].get("onclick").is_none() && made["cameras"][0]["cone"].get("more").is_none() && made["links"][0].get("script").is_none());
        assert_eq!((made["v"].clone(), made["cameras"][0]["camera"].clone(), made["cameras"][0]["cone"]["dir"].clone(), made["cameras"][1]["kind"].clone()), (json!(1), json!(CAM), json!(350.0), json!("default")));
        assert_eq!(made["links"][0]["name"], "Floor <b>2</b>", "kept as text, shown as text by the page");
        // The same item twice by id, and an item without an id gets one.
        assert!(made["cameras"][1]["id"].as_str().is_some_and(|s| s.len() == 8));
        assert!(checked(&json!({ "cameras": [{ "id": "a", "camera": CAM, "x": 0.5, "y": 0.5 }, { "id": "a", "camera": CAM, "x": 0.5, "y": 0.5 }] }), "floorplan").is_err());
    }

    #[test]
    fn the_angle_the_range_and_the_place_of_a_camera_have_limits_that_depend_on_the_kind_of_map() {
        let c = |cone: Value, x: f64, y: f64| json!({ "camera": CAM, "x": x, "y": y, "cone": cone });
        // Angle 1 to 360.
        for angle in [0.0, 0.5, 360.5, -10.0, 1000.0] {
            assert!(with(c(json!({ "angle": angle, "range": 0.2 }), 0.5, 0.5), "floorplan").is_err(), "{angle}");
        }
        for angle in [1.0, 180.0, 360.0] {
            assert!(with(c(json!({ "angle": angle, "range": 0.2 }), 0.5, 0.5), "floorplan").is_ok(), "{angle}");
        }
        // A range of a floor plan is a fraction of the picture, one of a geographic map is metres, at most 10 km.
        assert!(with(c(json!({ "angle": 90, "range": 1.5 }), 0.5, 0.5), "floorplan").is_err());
        assert!(with(c(json!({ "angle": 90, "range": 0 }), 0.5, 0.5), "floorplan").is_err());
        assert!(with(c(json!({ "angle": 90, "range": 120 }), 10.0, 10.0), "geo").is_ok());
        assert!(with(c(json!({ "angle": 90, "range": 10_001 }), 10.0, 10.0), "geo").is_err());
        assert!(with(c(json!({ "angle": 90 }), 10.0, 10.0), "geo").is_err(), "no range");
        assert!(with(c(json!({ "angle": 90, "range": 5, "dir": 361 }), 10.0, 10.0), "geo").is_err());
        // Places: inside the picture, on the earth.
        assert!(with(c(Value::Null, 1.2, 0.5), "floorplan").is_err());
        assert!(with(c(Value::Null, 0.5, -0.1), "floorplan").is_err());
        assert!(with(c(Value::Null, 181.0, 0.0), "geo").is_err());
        assert!(with(c(Value::Null, 16.37, 48.21), "geo").is_ok());
        assert!(with(c(Value::Null, 16.37, 89.0), "geo").is_err());
        assert!(with(json!({ "camera": CAM, "x": "0.5", "y": 0.5 }), "floorplan").is_err(), "a number, not a text");
        assert!(with(json!({ "camera": "x", "x": 0.5, "y": 0.5 }), "floorplan").is_err());
        assert!(with(json!({ "camera": CAM, "kind": "ptz", "x": 0.5, "y": 0.5 }), "floorplan").is_err());
    }

    #[test]
    fn a_map_holds_so_many_items_and_links_are_checked() {
        let cams = |n: usize| json!({ "cameras": (0..n).map(|i| json!({ "camera": CAM, "x": 0.5, "y": 0.5, "id": format!("c{i}") })).collect::<Vec<_>>() });
        assert!(checked(&cams(CAMERAS_AT_MOST), "floorplan").is_ok());
        assert!(checked(&cams(CAMERAS_AT_MOST + 1), "floorplan").is_err());
        let links = |n: usize| json!({ "links": (0..n).map(|i| json!({ "name": "A", "target": CAM, "x": 0.5, "y": 0.5, "id": format!("l{i}") })).collect::<Vec<_>>() });
        assert!(checked(&links(LINKS_AT_MOST), "floorplan").is_ok());
        assert!(checked(&links(LINKS_AT_MOST + 1), "floorplan").is_err());
        let link = |o: Value| {
            let mut l = json!({ "name": "A", "target": CAM, "x": 0.5, "y": 0.5, "icon": "map" });
            l.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            checked(&json!({ "links": [l] }), "floorplan")
        };
        assert!(link(json!({})).is_ok());
        assert!(link(json!({ "name": "" })).is_err() && link(json!({ "name": "a\nb" })).is_err() && link(json!({ "name": "x".repeat(101) })).is_err());
        assert!(link(json!({ "icon": "skull" })).is_err() && link(json!({ "target": "../x" })).is_err());
        assert!(link(json!({ "start": { "x": 1, "y": 1, "zoom": 25 } })).is_err() && link(json!({ "start": { "x": 1, "y": 1, "zoom": 3 } })).is_ok());
        assert!(checked(&json!({ "cameras": "x" }), "floorplan").is_err());
    }

    #[test]
    fn a_viewer_gets_the_cameras_they_may_read_and_a_link_only_to_a_map_they_see() {
        let (a, b, gone) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        let items = checked(&json!({ "cameras": [{ "id": "c1", "camera": CAM, "x": 0.1, "y": 0.1 }, { "id": "c2", "camera": "cccccccc-0000-4000-8000-000000000002", "x": 0.2, "y": 0.2 }],
            "links": [{ "id": "la", "name": "Open", "target": a, "x": 0.1, "y": 0.1, "start": { "x": 1, "y": 1, "zoom": 2 } }, { "id": "lb", "name": "Secret building", "target": b, "x": 0.2, "y": 0.2, "start": { "x": 1, "y": 1, "zoom": 2 } }, { "id": "lc", "name": "Old", "target": gone, "x": 0.3, "y": 0.3 }] }), "floorplan").unwrap();
        let maps: HashMap<String, Vec<String>> = HashMap::from([(a.clone(), vec!["r1".to_string()]), (b.clone(), vec!["r2".to_string()])]);
        let mine: Option<HashSet<String>> = Some(HashSet::from(["r1".to_string()]));
        let may = crate::milestone::Visible { cameras: HashSet::from([CAM.to_string()]), ..Default::default() };
        let shown = for_viewer(items.clone(), Some(&may), &mine, &maps);
        assert_eq!(shown["cameras"].as_array().unwrap().len(), 1);
        assert_eq!(shown["cameras"][0]["camera"], CAM);
        let links = shown["links"].as_array().unwrap();
        assert_eq!((links[0]["open"].clone(), links[0]["target"].clone(), links[0]["gone"].clone()), (json!(true), json!(a), json!(false)));
        assert_eq!((links[1]["open"].clone(), links[1].get("target"), links[1].get("start"), links[1]["name"].clone()), (json!(false), None, None, json!("Secret building")), "greyed, and no map to find by it");
        assert_eq!((links[2]["open"].clone(), links[2]["gone"].clone()), (json!(false), json!(true)));
        // An administrator gets every camera, and every link opens.
        let all = for_viewer(items, None, &None, &maps);
        assert_eq!((all["cameras"].as_array().unwrap().len(), all["links"][1]["open"].clone(), all["links"][2]["gone"].clone()), (2, json!(true), json!(true)));
    }
}
