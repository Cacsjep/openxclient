//! Maps: OpenXClient's own objects under the area Visuals, a floor plan (a picture the administrator uploads) or a
//! geographic map (tiles, `tiles.rs`) with the cameras, the links to other maps and the data points placed on it. Administrators make,
//! change, copy and delete them (`admin_only` by the path `viewitems`) and choose the Milestone roles whose members
//! see them; administrators see every one. A map grants nothing: a viewer gets the cameras their own login may read,
//! and a link to a map they may not see does not open; the values of the data points on it are our own and go to
//! everybody who sees it (`seen_points`). Made as `dashboards.rs` is (4.5).

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map as Object, Value};
use uuid::Uuid;

use super::dashboards::{coloured, point_colour, point_icon, scale, role_names, roles_of, seen_by, shared_with, shares, PLATFORM_ITEM};
use super::datastore::{moment_at, tracks_of, trail, values_then, HISTORY};
use super::points::{values_of, VALUES_A_MINUTE};
use super::{bad, changed_meanwhile, conflict, fail, from_to, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::dxf;
use crate::models::{counted, cut, Map};
use crate::points::{Use, VALUE_MOST};

/// The sides a name may stand on beside the right one, which is not written down.
const LABELS: [&str; 3] = ["top", "left", "bottom"];

const KINDS: [&str; 2] = ["floorplan", "geo"];
/// How a camera is drawn: its own icon (the cone may have any angle up to 360 for both).
const CAMERA_KINDS: [&str; 2] = ["default", "ptz"];
/// The icons an item may have; a link has "link" when none is given, a camera and another item that of their kind.
const ICONS: [&str; 23] = ["link", "home", "back", "building", "floor-up", "floor-down", "floors", "stairs", "pin", "camera", "input", "output", "microphone", "speaker", "server", "event", "plugin", "door", "light", "alarm", "barrier", "note", "area"];
/// The other items a map may hold: lists of Milestone (`rules::things`), named as Milestone names them.
const THINGS: [&str; 7] = ["inputEvents", "outputs", "userDefinedEvents", "microphones", "speakers", "recordingServers", "mipItems"];

/// A name that is a text when it is there (absent or null: the default).
fn named<'a>(o: &'a Object<String, Value>, key: &str, default: &'a str) -> Result<&'a str, String> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(s)) => Ok(s),
        Some(_) => Err(format!("The {key} of an item is a text.")),
    }
}

/// A kind or icon stored before the sets were cut down is read as the one that replaced it, so a stored map still loads
/// and is written back with the new name. Anything else that is not in the set is refused by the caller.
fn earlier(value: &str) -> &str {
    match value {
        "dome" => "ptz",
        "fixed" | "panoramic" => "default",
        "map" | "gate" => "link",
        "floor" => "floors",
        other => other,
    }
}
const MAPS_AT_MOST: usize = 200;
// Guards against a mistake, far above what a site needs (a large one has 1000 cameras). The page has them from here (`limits`).
const CAMERAS_AT_MOST: usize = 5000;
const LINKS_AT_MOST: usize = 500;
const AREAS_AT_MOST: usize = 500;
const THINGS_AT_MOST: usize = 2000;
/// The data points placed on one map.
const POINTS_AT_MOST: usize = 50;
const MOVERS_AT_MOST: usize = 50;
/// Icons a moving item has beside those of the other items.
const MOVER_ICONS: [&str; 3] = ["person", "car", "drone"];
/// The minutes of tail a moving item may show behind it.
const TAILS: [u64; 5] = [0, 1, 5, 15, 60];
/// Asked of the moving items of a map by one user a minute: every second, from more than one page.
const MOVING_A_MINUTE: u32 = 300;
/// The saved positions of one map.
const PLACES_AT_MOST: usize = 500;
/// The corners of a polygon area: 3 to this many.
const VERTICES_AT_MOST: usize = 64;
/// The colours of an area: a fixed palette (the page draws them), never a text of the page's choosing.
const AREA_COLOURS: [&str; 6] = ["#4aa3ff", "#2ec4b6", "#b07cff", "#ff7ab8", "#ffb347", "#8bd450"];
/// The radius of a circle area: a fraction of the width of the picture on a floor plan, metres on a geographic map.
const RADIUS_AT_MOST_PLAN: f64 = 1.0;
const RADIUS_AT_MOST_GEO: f64 = 100_000.0;
/// What one map may take of the database: 5000 cameras with their cones are about 1.2 MiB. Below the 2 MiB axum takes of a request.
const BYTES_AT_MOST: usize = 1536 * 1024;
/// The longest view cone of a camera: a fraction of the width of the picture on a floor plan, metres on a geographic map.
const RANGE_AT_MOST_PLAN: f64 = 1.0;
pub(super) const RANGE_AT_MOST_GEO: f64 = 10_000.0;
/// The latitude the map of the web ends at (Web Mercator).
pub(super) const LATITUDE_AT_MOST: f64 = 85.0511;
pub(super) const ZOOM_AT_MOST: f64 = 24.0;
/// The nearest a floor plan is shown, in times the size that fits (a drawing; the page shows a picture up to 4 times).
const PLAN_ZOOM_AT_MOST: f64 = 32.0;
/// As many as a drawing may have (`dxf.rs`).
const LAYERS_AT_MOST: usize = 2000;
/// Maps made, changed, copied and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// The list of the maps a user sees and the maps opened, together.
const SHOWN_A_MINUTE: u32 = 120;
const WHAT: &str = "This map";
/// The type of the item of a cell of a view of XProtect that shows a map of ours.
pub const MAP_ITEM: &str = "OpenXClient.Map, OpenXClient";
const NOT_SHARED: &str = "This map is not shared with you.";

fn number(o: &Object<String, Value>, key: &str, from: f64, to: f64, what: &str) -> Result<f64, String> {
    o.get(key).and_then(Value::as_f64).filter(|n| n.is_finite() && (from..=to).contains(n)).ok_or_else(|| format!("The {what} of a map item is a number from {from} to {to}."))
}

/// The id of an item as it is kept: up to 36 letters, digits and `-`.
fn item_id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| (1..=36).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

fn short_id(o: &Object<String, Value>) -> String {
    o.get("id").and_then(item_id).map(str::to_string).unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..8].to_string())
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

/// The icon of an item, when it has one of its own.
fn icon(o: &Object<String, Value>) -> Result<Option<&'static str>, String> {
    match o.get("icon") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().and_then(|i| ICONS.iter().find(|x| **x == i)).map(|i| Some(*i)).ok_or_else(|| "An item has one of the icons offered.".to_string()),
    }
}

/// Where the name of an item stands, when it is not on the right.
fn label(o: &Object<String, Value>) -> Result<Option<&'static str>, String> {
    match o.get("label") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("right") => Ok(None),
            Some(l) => LABELS.iter().find(|x| **x == l).map(|l| Some(*l)).ok_or_else(|| "A name stands at the top, left, bottom or right.".to_string()),
            None => Err("A name stands at the top, left, bottom or right.".into()),
        },
    }
}

/// A text of one line for a person to read, up to `most` characters, not empty.
fn line(o: &Object<String, Value>, key: &str, most: usize, what: &str) -> Result<String, String> {
    let text = o.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() || text.chars().count() > most || text.chars().any(char::is_control) {
        return Err(format!("{what} needs a name of up to {most} characters, on one line."));
    }
    Ok(text)
}

/// Another item of Milestone on the map: what it is (`type`), its id, the name the administrator gives it here, and for a
/// plug-in item the words of its plug-in and kind (`sub`), by which items of one kind are known.
fn thing(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("An item of a map is an object.")?;
    let of = o.get("type").and_then(Value::as_str).and_then(|t| THINGS.iter().find(|x| **x == t)).ok_or("This kind of item cannot be put on a map.")?;
    let item = o.get("item").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("An item of a map is named by its id.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "type": of, "item": item.to_string(), "name": line(o, "name", 256, "An item")?, "x": x, "y": y });
    if o.get("sub").is_some_and(|s| s.as_str() != Some("") && !s.is_null()) {
        out["sub"] = json!(line(o, "sub", 300, "The kind of an item")?);
    }
    if let Some(i) = icon(o)? {
        out["icon"] = json!(i);
    }
    if let Some(l) = label(o)? {
        out["label"] = json!(l);
    }
    Ok(out)
}

/// A data point on the map: which one, where, and how it is drawn (a badge, left out, with an icon
/// if one is chosen and the coloured ranges of its number; a bar, with its scale too; a lamp or an icon
/// with its colours), and whether its name is hidden. Its name
/// and value are the point's own (`seen_points`).
fn data_point(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A data point of a map is an object.")?;
    let point = o.get("point").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("A data point of a map is named by its id.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "point": point.to_string(), "x": x, "y": y });
    if let Some(l) = label(o)? {
        out["label"] = json!(l);
    }
    point_look(o, &mut out)?;
    Ok(out)
}

/// How a data point is drawn on a map and over a live picture, from `o` into `out`.
pub(super) fn point_look(o: &serde_json::Map<String, Value>, out: &mut Value) -> Result<(), String> {
    let look = match o.get("look") {
        None | Some(Value::Null) => "badge",
        Some(v) => v.as_str().filter(|l| ["badge", "bar", "lamp", "icon"].contains(l)).ok_or("A data point is drawn as a badge, a bar, a lamp or an icon.")?,
    };
    if look != "badge" {
        out["look"] = json!(look);
    }
    if look == "lamp" || look == "icon" {
        out["onColour"] = json!(point_colour(o.get("onColour"), "green")?);
        out["offColour"] = json!(point_colour(o.get("offColour"), "grey")?);
    }
    if look == "icon" || (look != "lamp" && !matches!(o.get("icon"), None | Some(Value::Null))) {
        out["icon"] = json!(point_icon(o.get("icon"))?);
    }
    // The scale and the colours of a number, checked as a dashboard widget's. A badge has no scale: its ranges begin anywhere.
    if look == "bar" {
        let (least, most, ranges) = scale(o)?;
        out["least"] = json!(least);
        out["most"] = json!(most);
        out["ranges"] = json!(ranges);
    } else if look == "badge" {
        let ranges = coloured(o, -VALUE_MOST, VALUE_MOST)?;
        if !ranges.is_empty() {
            out["ranges"] = json!(ranges);
        }
    }
    hide_name(o, out)
}

fn hide_name(o: &serde_json::Map<String, Value>, out: &mut Value) -> Result<(), String> {
    match o.get("hideName") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => out["hideName"] = json!(true),
        Some(_) => return Err("The name of a data point is shown or hidden.".into()),
    }
    Ok(())
}

/// A saved position: a name for a place and a zoom of this map.
fn position(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A saved position is an object.")?;
    let (x, y) = place(o, kind)?;
    Ok(json!({ "id": short_id(o), "name": line(o, "name", 100, "A saved position")?, "x": x, "y": y, "zoom": number(o, "zoom", 0.0, ZOOM_AT_MOST, "zoom")? }))
}

fn camera(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A camera of a map is an object.")?;
    let id = o.get("camera").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or("A camera of a map is named by its id.")?;
    let how = earlier(named(o, "kind", "default")?);
    let how = CAMERA_KINDS.iter().find(|k| **k == how).ok_or("A camera is a default camera or a PTZ dome.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "camera": id, "kind": how, "x": x, "y": y });
    if let Some(c) = o.get("cone").filter(|c| !c.is_null()) {
        out["cone"] = cone(c, kind)?;
    }
    if let Some(i) = icon(o)? {
        out["icon"] = json!(i);
    }
    if let Some(l) = label(o)? {
        out["label"] = json!(l);
    }
    Ok(out)
}

fn link(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("A link of a map is an object.")?;
    let name = line(o, "name", 100, "A link")?;
    let icon = earlier(named(o, "icon", "link")?);
    let icon = ICONS.iter().find(|i| **i == icon).ok_or("A link has one of the icons offered.")?;
    let side = label(o)?;
    // Back to the map before, or home to the first one: where that is, the way here says.
    match o.get("to").and_then(Value::as_str) {
        None | Some("map") => {}
        Some(to @ ("back" | "home")) => {
            let (x, y) = place(o, kind)?;
            let mut out = json!({ "id": short_id(o), "name": name, "icon": icon, "to": to, "x": x, "y": y });
            if let Some(l) = side {
                out["label"] = json!(l);
            }
            return Ok(out);
        }
        Some(_) => return Err("A link opens a map, or leads back or home.".into()),
    }
    let target = o.get("target").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or("A link names the map it leads to by its id.")?;
    let (x, y) = place(o, kind)?;
    let mut out = json!({ "id": short_id(o), "name": name, "icon": icon, "target": target, "x": x, "y": y });
    if let Some(l) = side {
        out["label"] = json!(l);
    }
    if let Some(s) = o.get("start").filter(|s| !s.is_null()) {
        let s = s.as_object().ok_or("The start of a link is an object.")?;
        // The target may be of the other kind: its own kind decides what the place means.
        // A saved position of the target is named, not copied: it is looked up when the map is shown (`for_viewer`).
        if let Some(p) = s.get("place").filter(|p| !p.is_null()) {
            let p = item_id(p).ok_or("A saved position is named by its id.")?;
            out["start"] = json!({ "place": p });
            return Ok(out);
        }
        out["start"] = json!({ "x": number(s, "x", -1e6, 1e6, "start")?, "y": number(s, "y", -1e6, 1e6, "start")?, "zoom": number(s, "zoom", 0.0, ZOOM_AT_MOST, "zoom")? });
    }
    Ok(out)
}

/// An area: a polygon (3 to 64 corners), a rectangle (two opposite corners, kept as the smaller and the larger) or a circle
/// (middle and radius), with a name and one colour of the palette. Places are those of the map's own kind (`place`).
fn area(v: &Value, kind: &str) -> Result<Value, String> {
    let o = v.as_object().ok_or("An area of a map is an object.")?;
    let name = line(o, "name", 100, "An area")?;
    let colour = o.get("colour").and_then(Value::as_str).and_then(|c| AREA_COLOURS.iter().find(|p| p.eq_ignore_ascii_case(c))).ok_or("An area has one of the colours offered.")?;
    let corner = |p: &Value| -> Result<(f64, f64), String> {
        let a = p.as_array().filter(|a| a.len() == 2).ok_or("A corner of an area is a pair of numbers.")?;
        let mut at = serde_json::Map::new();
        at.insert("x".into(), a[0].clone());
        at.insert("y".into(), a[1].clone());
        place(&at, kind)
    };
    let mut out = json!({ "id": short_id(o), "name": name, "colour": colour });
    match o.get("shape").and_then(Value::as_str) {
        Some("polygon") => {
            let points = o.get("points").and_then(Value::as_array).filter(|p| (3..=VERTICES_AT_MOST).contains(&p.len())).ok_or_else(|| format!("A polygon area has 3 to {VERTICES_AT_MOST} corners."))?;
            let points: Vec<Value> = points.iter().map(|p| corner(p).map(|(x, y)| json!([x, y]))).collect::<Result<_, _>>()?;
            out["shape"] = json!("polygon");
            out["points"] = json!(points);
        }
        Some("rect") => {
            let (a, b) = (corner(o.get("a").unwrap_or(&Value::Null))?, corner(o.get("b").unwrap_or(&Value::Null))?);
            if a.0 == b.0 || a.1 == b.1 {
                return Err("A rectangle area has a width and a height.".into());
            }
            out["shape"] = json!("rect");
            out["a"] = json!([a.0.min(b.0), a.1.min(b.1)]);
            out["b"] = json!([a.0.max(b.0), a.1.max(b.1)]);
        }
        Some("circle") => {
            let (x, y) = corner(&json!([o.get("x").cloned().unwrap_or(Value::Null), o.get("y").cloned().unwrap_or(Value::Null)]))?;
            let r = number(o, "r", f64::MIN_POSITIVE, if kind == "geo" { RADIUS_AT_MOST_GEO } else { RADIUS_AT_MOST_PLAN }, "radius")?;
            out["shape"] = json!("circle");
            out["x"] = json!(x);
            out["y"] = json!(y);
            out["r"] = json!(r);
        }
        _ => return Err("An area is a polygon, a rectangle or a circle.".into()),
    }
    Ok(out)
}

/// A moving item of a geographic map: a data point that holds a position, where the map draws it. It has no place of
/// its own.
fn mover(v: &Value) -> Result<Value, String> {
    let o = v.as_object().ok_or("A moving item of a map is an object.")?;
    let point = o.get("point").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("A data point of a map is named by its id.")?;
    let icon = match o.get("icon") {
        None | Some(Value::Null) => "pin",
        Some(v) => v.as_str().filter(|i| MOVER_ICONS.contains(i) || ICONS.contains(i)).ok_or("Choose the icon of a moving item from the list.")?,
    };
    let tail = match o.get("tail") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().filter(|m| TAILS.contains(m)).ok_or("The tail of a moving item is 0, 1, 5, 15 or 60 minutes.")?,
    };
    let mut out = json!({ "id": short_id(o), "point": point.to_string(), "icon": icon, "tail": tail });
    if let Some(camera) = o.get("camera").filter(|c| !c.is_null()) {
        let camera = camera.as_str().and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("A camera of a map is named by its id.")?;
        out["camera"] = json!(camera.to_string());
    }
    if let Some(l) = label(o)? {
        out["label"] = json!(l);
    }
    hide_name(o, &mut out)?;
    Ok(out)
}

/// The items of a map as they are kept: `{v: 1, cameras, links, areas, things, points, places, movers, view, layers, metre}`, every item checked, only its keys. A map
/// made before a kind of item was there has none: it keeps loading. A later version adds more kinds of item under their own keys; `v` says which this is.
pub fn checked(v: &Value, kind: &str) -> Result<Value, String> {
    if !v.is_object() {
        return Err("The items of a map are an object with cameras, links and areas.".into());
    }
    // The locations of Smart Map among the saved positions (`share`) are Milestone's: never kept, and not counted.
    let mut v = v.clone();
    if let Some(places) = v.get_mut("places").and_then(Value::as_array_mut).filter(|_| kind == "geo") {
        places.retain(|p| p["shared"] != true);
    }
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
    let areas: Vec<Value> = list("areas", AREAS_AT_MOST, "areas")?.iter().map(|a| area(a, kind)).collect::<Result<_, _>>()?;
    let things: Vec<Value> = list("things", THINGS_AT_MOST, "other items")?.iter().map(|t| thing(t, kind)).collect::<Result<_, _>>()?;
    let points: Vec<Value> = list("points", POINTS_AT_MOST, "data points")?.iter().map(|p| data_point(p, kind)).collect::<Result<_, _>>()?;
    let places: Vec<Value> = list("places", PLACES_AT_MOST, "saved positions")?.iter().map(|p| position(p, kind)).collect::<Result<_, _>>()?;
    let movers: Vec<Value> = list("movers", MOVERS_AT_MOST, "moving items")?.iter().map(mover).collect::<Result<_, _>>()?;
    if kind != "geo" && !movers.is_empty() {
        return Err("Moving items are on a geographic map only.".into());
    }
    // Where a floor plan opens, and what its zoom goes back to; none is the whole plan.
    let view = match v.get("view") {
        Some(o) if kind == "floorplan" && !o.is_null() => {
            let o = o.as_object().ok_or("The default view of a floor plan is an object.")?;
            let (x, y) = place(o, kind)?;
            Some(json!({ "x": x, "y": y, "zoom": number(o, "zoom", 0.5, PLAN_ZOOM_AT_MOST, "zoom")? }))
        }
        _ => None,
    };
    // Of a drawing: the layers that are shown other than in its file, by name, and the metres in one of its units.
    let layers: Vec<Value> = list("layers", LAYERS_AT_MOST, "layers")?.iter().map(|l| match l.as_array().map(Vec::as_slice) {
        Some([Value::String(name), Value::Bool(on)]) if name.chars().count() <= 255 => Ok(json!([name, on])),
        _ => Err("A layer of a drawing is its name and whether it is shown."),
    }).collect::<Result<_, _>>()?;
    let metre = match v.get("metre") {
        None | Some(Value::Null) => None,
        Some(m) => Some(m.as_f64().filter(|m| (1e-6..=1e6).contains(m)).ok_or("The scale of a drawing is the metres in one of its units.")?),
    };
    let mut seen = HashSet::new();
    if !cameras.iter().chain(&links).chain(&areas).chain(&things).chain(&points).chain(&places).chain(&movers).all(|i| seen.insert(i["id"].as_str().unwrap_or("").to_string())) {
        return Err("Two items of a map have the same id.".into());
    }
    let mut out = json!({ "v": 1, "cameras": cameras, "links": links, "areas": areas, "things": things, "points": points, "places": places });
    if !movers.is_empty() {
        out["movers"] = json!(movers);
    }
    if let Some(view) = view {
        out["view"] = view;
    }
    if kind == "floorplan" && !layers.is_empty() {
        out["layers"] = json!(layers);
    }
    if let Some(metre) = metre.filter(|_| kind == "floorplan") {
        out["metre"] = json!(metre);
    }
    if out.to_string().len() > BYTES_AT_MOST {
        return Err("This map is too large. Remove items from it, or divide it into several maps.".into());
    }
    Ok(out)
}

/// The most items of each kind, for the editor.
fn limits() -> Value {
    json!({ "cameras": CAMERAS_AT_MOST, "links": LINKS_AT_MOST, "areas": AREAS_AT_MOST, "things": THINGS_AT_MOST, "points": POINTS_AT_MOST, "places": PLACES_AT_MOST, "movers": MOVERS_AT_MOST })
}

fn count_of(m: &Map, key: &str) -> usize {
    m.items.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

/// Puts the cameras of a geographic map where Milestone has them now, with the view cone it has there when the map shows
/// one, as the user's own login reads it: a camera has one place, on every map and in Smart Map. One without a place there, or a Milestone that does not answer within a few seconds, leaves what the map keeps.
/// The microphones, speakers, inputs and outputs stand where Milestone has them too.
async fn where_they_stand(me: &Me, m: &mut Map) {
    if m.kind != "geo" {
        return;
    }
    let kinds: Vec<&'static str> = super::smartmap::PLACED.into_iter().filter(|k| m.items["things"].as_array().is_some_and(|all| all.iter().any(|t| t["type"] == *k))).collect();
    let wait = std::time::Duration::from_secs(5);
    let (cameras, things) = tokio::join!(
        async { if count_of(m, "cameras") == 0 { None } else { tokio::time::timeout(wait, me.client.cameras_all()).await.ok()?.ok() } },
        async { if kinds.is_empty() { None } else { tokio::time::timeout(wait, super::smartmap::standing(me, &kinds)).await.ok()?.ok() } },
    );
    let six = |v: f64| (v * 1e6).round() / 1e6; // as the editor keeps a place
    if let Some(all) = things {
        let now: HashMap<(&str, &str), (f64, f64)> = all.iter().map(|(kind, id, at)| ((*kind, id.as_str()), *at)).collect();
        for t in m.items["things"].as_array_mut().into_iter().flatten() {
            let id = t["item"].as_str().unwrap_or("").to_lowercase();
            if let Some((x, y)) = now.get(&(t["type"].as_str().unwrap_or(""), id.as_str())).copied() {
                t["x"] = json!(six(x));
                t["y"] = json!(six(y));
            }
        }
    }
    let Some(all) = cameras else { return };
    let now: HashMap<String, &Value> = all.iter().filter_map(|c| Some((c["id"].as_str()?.to_lowercase(), c))).collect();
    for c in m.items["cameras"].as_array_mut().into_iter().flatten() {
        let Some(there) = c["camera"].as_str().and_then(|id| now.get(&id.to_lowercase())) else { continue };
        if let Some((x, y)) = there["gisPoint"].as_str().and_then(super::smartmap::place) {
            c["x"] = json!(six(x));
            c["y"] = json!(six(y));
        }
        if let Some(cone) = super::smartmap::cone(there).filter(|_| c["cone"].is_object()) {
            c["cone"] = cone;
        }
    }
}

/// The locations of Smart Map and how many more there are, or why they could not be read; `None` where none are wanted.
type Locations = Option<Result<(Vec<Value>, usize), String>>;

async fn locations(me: &Me, wanted: bool) -> Locations {
    if !wanted {
        return None;
    }
    Some(match tokio::time::timeout(std::time::Duration::from_secs(5), super::smartmap::locations(me)).await {
        Ok(read) => read.map_err(|e| e.to_string()),
        Err(_) => Err("Milestone did not answer in time".into()),
    })
}

/// Adds them to the saved positions (`places`) a geographic map has itself; items without any stay as they are where none were read.
fn share(items: &mut Value, read: &Locations) {
    if let Some(Ok((shared, _))) = read {
        let mut all = items.get("places").and_then(Value::as_array).cloned().unwrap_or_default();
        all.extend(shared.iter().cloned());
        items["places"] = json!(all);
    }
}

// ---------- who sees one

/// The cell of a view of XProtect that shows a map of ours: its id only, as a plug-in's cell is written (6.13), as a dashboard's is.
pub fn item(id: &str, client: &str, map: &Uuid) -> String {
    let inner = Uuid::new_v4();
    format!("<viewitem id=\"{id}\" displayname=\"OpenXClient map\" shortcut=\"\" type=\"{PLATFORM_ITEM}\" smartClientId=\"{client}\"><iteminfo id=\"{inner}\" displayname=\"OpenXClient map\" type=\"{PLATFORM_ITEM}\"><viewitem id=\"{inner}\" type=\"{MAP_ITEM}\"><properties><property name=\"mapId\" value=\"{map}\" /></properties></viewitem></iteminfo><properties /></viewitem>")
}

/// The map of ours a view item names, when it is such an item and names one.
pub fn reference(xml: &str) -> Option<Uuid> {
    if !xml.contains(MAP_ITEM) {
        return None;
    }
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants().find(|n| n.has_tag_name("viewitem") && n.attribute("type") == Some(MAP_ITEM))
        .and_then(|n| n.descendants().find(|p| p.has_tag_name("property") && p.attribute("name") == Some("mapId")))
        .and_then(|p| p.attribute("value"))
        .and_then(|v| Uuid::parse_str(v.trim()).ok())
}

/// The maps a save of a view puts into its cells: each must be there and shared with who saves it (a map in a view grants
/// nothing, and nobody puts in one they do not see).
pub(super) async fn put_in(app: &App, me: &Me, ids: &[Uuid]) -> Result<(), ApiError> {
    if ids.is_empty() {
        return Ok(());
    }
    let roles = roles_of(app, me).await?;
    let store = app.store.clone();
    let heads = tokio::task::spawn_blocking(move || store.map_heads()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))?;
    for id in ids {
        let (_, _, _, of) = heads.iter().find(|(known, ..)| known == id).ok_or_else(|| not_found(WHAT))?;
        if !shares(&roles, of) {
            return Err(fail(StatusCode::FORBIDDEN, NOT_SHARED));
        }
    }
    Ok(())
}

/// `GET /api/viewing/maps`: the maps this user sees, without their items.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "maps shown", SHOWN_A_MINUTE)?;
    let items: Vec<Value> = heads_seen(&app, &me).await?.into_iter().map(|(id, name, kind)| json!({ "id": id, "name": name, "kind": kind })).collect();
    Ok(Json(json!({ "items": items })))
}

/// The maps this user sees: id, name and kind.
async fn heads_seen(app: &App, me: &Me) -> Result<Vec<(Uuid, String, String)>, ApiError> {
    let roles = roles_of(app, me).await?;
    let store = app.store.clone();
    let heads = tokio::task::spawn_blocking(move || store.map_heads()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))?;
    Ok(heads.into_iter().filter(|(_, _, _, of)| shares(&roles, of)).map(|(id, name, kind, _)| (id, name, kind)).collect())
}

/// Of the maps this user sees, those that hold the camera. Whether the user may see the camera is asked by the caller:
/// `for_viewer` leaves out no other. The stored items are enough, as `seen_one` only moves them, and asking it for every
/// map would ask Milestone for each geographic one.
pub(super) async fn with_camera(app: &App, me: &Me, camera: &str) -> Result<Vec<(Uuid, String, String)>, ApiError> {
    let heads = heads_seen(app, me).await?;
    let (store, camera) = (app.store.clone(), camera.to_string());
    let holds = move |id: Uuid| store.map(id).is_some_and(|m| m.items["cameras"].as_array().into_iter().flatten().any(|c| c["camera"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(&camera))));
    tokio::task::spawn_blocking(move || heads.into_iter().filter(|(id, ..)| holds(*id)).collect::<Vec<_>>()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))
}

/// The map this user asks for, with their roles: 404 when it is gone, 403 when it is not shared with them.
async fn shared_to(app: &App, me: &Me, id: Uuid) -> Result<(Map, Option<HashSet<String>>), ApiError> {
    let store = app.store.clone();
    let m = tokio::task::spawn_blocking(move || store.map(id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The map could not be read"))?.ok_or_else(|| not_found(WHAT))?;
    let roles = roles_of(app, me).await?;
    if !shares(&roles, &m.roles) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_SHARED));
    }
    Ok((m, roles))
}

/// `GET /api/viewing/maps/{id}/points`: the values of the data points placed on it, for who sees it.
/// With `?moving`: those of its moving items only, which are asked much more often. With `at=<ms>`: as they were then.
pub async fn seen_points(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(query): Query<HashMap<String, String>>) -> R {
    let moving = query.contains_key("moving");
    if moving {
        not_too_often(&me.user, "moving item values of maps", MOVING_A_MINUTE)?;
    } else {
        not_too_often(&me.user, "data point values of maps", VALUES_A_MINUTE)?;
    }
    let (m, _) = shared_to(&app, &me, id).await?;
    let placed = m.items[if moving { "movers" } else { "points" }].as_array().into_iter().flatten().filter_map(|p| p["point"].as_str());
    let Some(at) = query.get("at") else { return Ok(values_of(&app, placed)) };
    let now = Utc::now().timestamp();
    let at = moment_at(at, now).map_err(bad)?;
    values_then(&app, placed.filter_map(|p| Uuid::parse_str(p).ok()).collect(), at, now).await
}

/// `GET /api/viewing/maps/{id}/tracks?from=<ms>&to=<ms>&points=<n>`: where the data points of its moving items were,
/// for who sees it; of no other point.
pub async fn seen_tracks(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(query): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, HISTORY, VALUES_A_MINUTE)?;
    let (m, _) = shared_to(&app, &me, id).await?;
    let mut asked = trail(&query, Utc::now().timestamp()).map_err(bad)?;
    asked.ids = m.items["movers"].as_array().into_iter().flatten().filter_map(|p| p["point"].as_str()?.parse().ok()).collect();
    tracks_of(&app, asked).await
}

/// `GET /api/viewing/maps/{id}`: one map to draw. 404 when it is gone, 403 when it is not shared with this user.
pub async fn seen_one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "maps shown", SHOWN_A_MINUTE)?;
    let (mut m, roles) = shared_to(&app, &me, id).await?;
    let store = app.store.clone();
    let heads = tokio::task::spawn_blocking(move || store.map_heads()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))?;
    let geo: HashSet<Uuid> = heads.iter().filter(|h| h.2 == "geo").map(|h| h.0).collect();
    let others: HashMap<String, Vec<String>> = heads.into_iter().map(|(id, _, _, of)| (id.to_string(), of)).collect();
    // The saved positions the links name, out of the maps they lead to.
    let named: HashSet<Uuid> = m.items["links"].as_array().into_iter().flatten().filter(|l| l["start"]["place"].is_string()).filter_map(|l| l["target"].as_str()?.parse().ok()).collect();
    let wanted = m.kind == "geo" || named.iter().any(|id| geo.contains(id));
    let (seen, (), shared) = tokio::join!(me.sees(&app, false), where_they_stand(&me, &mut m), locations(&me, wanted));
    let store = app.store.clone();
    let mut places = tokio::task::spawn_blocking(move || named.into_iter().filter_map(|id| Some((id, json!({ "places": store.map(id)?.items["places"] })))).collect::<Vec<_>>()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The maps could not be read"))?;
    places.iter_mut().filter(|(id, _)| geo.contains(id)).for_each(|(_, p)| share(p, &shared));
    let places: HashMap<String, Value> = places.into_iter().map(|(id, mut p)| (id.to_string(), p["places"].take())).collect();
    if m.kind == "geo" {
        share(&mut m.items, &shared);
    }
    let left = shared.and_then(Result::ok).map_or(0, |s| s.1);
    Ok(Json(json!({ "id": m.id, "name": m.name, "kind": m.kind, "picture": m.picture, "drawing": m.drawing, "left": left, "items": for_viewer(m.items, seen.as_deref(), &roles, &others, &places) })))
}

/// What a viewer who is no administrator gets of the items: only the cameras their own login may read, and a link
/// to a map they may not see without the map it leads to (`open: false`, no `target`), one to a map that is gone as
/// `gone`. The link keeps its own name: it is the administrator's word, not the target's. Of the other items, the inputs, outputs
/// and recording servers the user's login may read; events, microphones, speakers and plug-in items are there with the name the
/// administrator gave them on this map, as Milestone lists no right to read for one of them here; an action is Milestone's to allow.
/// A link that names a saved position of its target (`places`, by map) gets the place itself. Data points stay: they are
/// our own, and whoever sees the map sees them.
fn for_viewer(mut items: Value, seen: Option<&crate::milestone::Visible>, roles: &Option<HashSet<String>>, maps: &HashMap<String, Vec<String>>, places: &HashMap<String, Value>) -> Value {
    if let (Some(seen), Some(cameras)) = (seen, items.get_mut("cameras").and_then(Value::as_array_mut)) {
        cameras.retain(|c| c["camera"].as_str().is_some_and(|id| seen.cameras.contains(&id.to_lowercase())));
    }
    // A moving item stays; its camera is only for who may see it.
    if let (Some(seen), Some(movers)) = (seen, items.get_mut("movers").and_then(Value::as_array_mut)) {
        for m in movers.iter_mut().filter_map(Value::as_object_mut) {
            if m.get("camera").and_then(Value::as_str).is_some_and(|id| !seen.cameras.contains(&id.to_lowercase())) {
                m.remove("camera");
            }
        }
    }
    if let (Some(seen), Some(things)) = (seen, items.get_mut("things").and_then(Value::as_array_mut)) {
        things.retain(|t| {
            let id = t["item"].as_str().unwrap_or("").to_lowercase();
            match t["type"].as_str() {
                Some("inputEvents") => seen.inputs.contains(&id),
                Some("outputs") => seen.outputs.contains(&id),
                Some("recordingServers") => seen.recorders.contains(&id),
                Some("userDefinedEvents" | "microphones" | "speakers" | "mipItems") => true,
                _ => false,
            }
        });
    }
    if let Some(links) = items.get_mut("links").and_then(Value::as_array_mut) {
        for l in links {
            if l["to"].is_string() {
                continue;
            }
            let target = l["target"].as_str().unwrap_or("").to_lowercase();
            let (gone, open) = match maps.get(&target) {
                None => (true, false),
                Some(of) => (false, shares(roles, of)),
            };
            if let Some(named) = l["start"]["place"].as_str().map(str::to_string) {
                let at = places.get(&target).and_then(Value::as_array).and_then(|all| all.iter().find(|p| p["id"] == json!(named)));
                l["start"] = at.map_or(Value::Null, |p| json!({ "x": p["x"], "y": p["y"], "zoom": p["zoom"] }));
            }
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
    /// The saved positions of a geographic map that became locations of Smart Map, old id to new one: the links of other maps follow.
    renamed: HashMap<String, String>,
}

/// Leads the links to saved positions of `id` that have another id now there, in a map; whether one did.
fn follow_renamed(m: &mut Map, id: Uuid, renamed: &HashMap<String, String>) -> bool {
    let id = id.to_string();
    let mut any = false;
    for l in m.items["links"].as_array_mut().into_iter().flatten().filter(|l| l["target"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(&id))) {
        if let Some(new) = l["start"]["place"].as_str().and_then(|p| renamed.get(p)) {
            l["start"]["place"] = json!(new);
            any = true;
        }
    }
    any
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
    let roles = shared_with(asked.roles, &before.roles, names, "A map", "map")?;
    let items = match asked.items {
        None => before.items.clone(),
        Some(v) => checked(&v, &kind).map_err(bad)?,
    };
    Ok(Map { id: before.id, name, kind, roles, items, picture: before.picture.clone(), drawing: before.drawing, modified: before.modified })
}

fn kind_words(kind: &str) -> &'static str {
    if kind == "geo" { "geographic map" } else { "floor plan" }
}

/// A map in words, for Activity: "floor plan, seen by Guards; 3 cameras, 1 link".
fn words(m: &Map, names: &HashMap<String, String>) -> String {
    let mut said = format!("{}, seen by {}; {}, {}, {}", kind_words(&m.kind), seen_by(&m.roles, names), counted(count_of(m, "cameras"), "camera"), counted(count_of(m, "links"), "link"), counted(count_of(m, "areas"), "area"));
    for (key, word) in [("things", "other item"), ("points", "data point"), ("movers", "moving item")] {
        if count_of(m, key) > 0 {
            said += &format!(", {}", counted(count_of(m, key), word));
        }
    }
    said
}

/// What a change changed, in words.
fn changes(before: &Map, after: &Map, names: &HashMap<String, String>) -> Vec<String> {
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(from_to("name", &before.name, &after.name));
    }
    if before.roles != after.roles {
        parts.push(from_to("seen by", &seen_by(&before.roles, names), &seen_by(&after.roles, names)));
    }
    if before.items != after.items {
        let n = |k: &str| (count_of(before, k), count_of(after, k));
        let (c, l, a) = (n("cameras"), n("links"), n("areas"));
        parts.push(format!("items: {} -> {}, {} -> {}, {} -> {}", counted(c.0, "camera"), counted(c.1, "camera"), counted(l.0, "link"), counted(l.1, "link"), counted(a.0, "area"), counted(a.1, "area")));
        for (key, word) in [("things", "other item"), ("points", "data point"), ("movers", "moving item"), ("places", "saved position")] {
            let (old, new) = n(key);
            if old != new {
                parts.push(format!("{} -> {}", counted(old, word), counted(new, word)));
            }
        }
        if before.items.get("view") != after.items.get("view") {
            parts.push(if after.items.get("view").is_some() { "default view set" } else { "default view taken away" }.into());
        }
        if before.items.get("layers") != after.items.get("layers") {
            parts.push("layers shown changed".into());
        }
        if before.items.get("metre") != after.items.get("metre") {
            parts.push(if after.items.get("metre").is_some() { "scale set" } else { "scale taken away" }.into());
        }
    }
    parts
}

/// Whether the data points of the items may be shown where they are; a new moving item names one that is there.
fn points_fit(app: &App, m: &Map, before: &Map) -> Result<(), ApiError> {
    let named = |m: &Map, list: &str| -> Vec<Uuid> { m.items[list].as_array().into_iter().flatten().filter_map(|i| i["point"].as_str()?.parse().ok()).collect() };
    app.points.may_show(named(m, "points").into_iter(), Use::Pill).map_err(bad)?;
    let (moving, were) = (named(m, "movers"), named(before, "movers"));
    if moving.iter().any(|id| !were.contains(id) && app.points.get(*id).is_none()) {
        return Err(bad("This data point is gone. Choose another."));
    }
    app.points.may_show(moving.into_iter(), Use::Map).map_err(bad)
}

/// Writes a new map, unless there are as many as there may be or one has its name. With a picture (a copy): the room the pictures take is asked here, under the same lock that writes it, and the map and
/// its picture are written in one transaction.
fn write_new(store: &crate::store::Store, m: &mut Map, picture: Option<&(String, Vec<u8>)>) -> Result<(), ApiError> {
    let _editing = store.editing();
    let all = store.map_heads();
    if all.len() >= MAPS_AT_MOST {
        return Err(conflict(format!("There are {MAPS_AT_MOST} maps already, the most there may be.")));
    }
    if all.iter().any(|x| x.1.eq_ignore_ascii_case(&m.name)) {
        return Err(conflict(format!("A map named “{}” exists already.", m.name)));
    }
    match picture {
        None => kept(store.try_save_map(m)),
        Some((mime, data)) => {
            let (count, size) = store.map_pictures_size();
            if count >= PICTURES_COUNT_AT_MOST || size + i64::try_from(data.len()).unwrap_or(i64::MAX) > PICTURES_AT_MOST {
                return Err(conflict("The pictures of the floor plans take as much room as they may. Remove one first."));
            }
            kept(store.try_save_map_with_picture(m, Some((mime.as_str(), data.as_slice()))))
        }
    }
}

/// `GET /api/viewitems/maps`: every map without its items, with the names of Milestone's roles.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    let items: Vec<Value> = app.store.map_heads().into_iter().map(|(id, name, kind, roles)| json!({ "id": id, "name": name, "kind": kind, "roles": roles })).collect();
    Ok(Json(json!({ "items": items, "names": names, "limits": limits() })))
}

/// `GET /api/viewitems/maps/{id}`: one map whole, with the names of Milestone's roles; a geographic map with the locations of Smart
/// Map among its saved positions (`shared`), how many are left out (`left`), or why they are missing (`unread`).
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    let mut m = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let geo = m.kind == "geo";
    let (names, (), shared) = tokio::join!(role_names(&app, &me), where_they_stand(&me, &mut m), locations(&me, geo));
    let names = names.unwrap_or_default();
    share(&mut m.items, &shared);
    let (left, unread) = match shared {
        Some(Ok((_, left))) => (left, None),
        Some(Err(why)) => (0, Some(why)),
        None => (0, None),
    };
    Ok(Json(json!({ "map": m, "names": names, "limits": limits(), "left": left, "unread": unread })))
}

/// `POST /api/viewitems/maps`: a new map.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "A map", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Map created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut m = shaped(asked, &Map::default(), &names, true).map_err(refused)?;
    points_fit(&app, &m, &Map::default()).map_err(refused)?;
    let written = write_new(&app.store, &mut m, None);
    note(&app, &who, "Map created", &format!("{}: {}", m.name, words(&m, &names)), &written);
    written?;
    Ok(Json(json!(m)))
}

/// `PUT /api/viewitems/maps/{id}`: a map changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(mut asked): Json<Asked>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let renamed = std::mem::take(&mut asked.renamed);
    if renamed.len() > PLACES_AT_MOST || !renamed.iter().all(|(old, new)| [old, new].into_iter().all(|id| item_id(&json!(id)).is_some())) {
        return Err(bad("A saved position is named by its id."));
    }
    let before = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Map changed", &before.name, &e); e };
    super::unchanged_since(Some(super::must_name_modified(asked.modified).map_err(refused)?), before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut m = shaped(asked, &before, &names, false).map_err(refused)?;
    points_fit(&app, &m, &before).map_err(refused)?;
    let parts = changes(&before, &m, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // Milestone was asked meanwhile: what is written goes by the maps as they are now.
    let written = {
        let _editing = app.store.editing();
        match app.store.map(id) {
            None => Err(not_found(WHAT)),
            Some(now) if now.modified != before.modified => Err(changed_meanwhile(WHAT)),
            _ if app.store.map_heads().iter().any(|x| x.0 != id && x.1.eq_ignore_ascii_case(&m.name)) => Err(conflict(format!("A map named “{}” exists already.", m.name))),
            _ => kept(app.store.try_save_map(&mut m)).and_then(|()| {
                for other in app.store.map_heads().into_iter().map(|h| h.0).filter(|x| !renamed.is_empty() && *x != id) {
                    if let Some(mut other) = app.store.map(other).filter(|_| m.kind == "geo") {
                        if follow_renamed(&mut other, id, &renamed) {
                            kept(app.store.try_save_map(&mut other))?;
                        }
                    }
                }
                Ok(())
            }),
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
    // A link to a position of the map itself leads to the copy's own.
    let own = json!(from.id.to_string());
    for l in m.items.get_mut("links").and_then(Value::as_array_mut).into_iter().flatten().filter(|l| l["target"] == own) {
        l["target"] = json!(m.id.to_string());
    }
    // The picture is copied with the plan, as long as the pictures take no more room than they may.
    let store = app.store.clone();
    let from_id = from.id;
    let picture = tokio::task::spawn_blocking(move || store.map_picture(from_id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The picture could not be read"))?;
    let picture = picture.filter(|_| !from.picture.is_empty());
    if picture.is_none() {
        (m.picture, m.drawing) = (String::new(), false);
    }
    let store = app.store.clone();
    let (written, m) = tokio::task::spawn_blocking(move || {
        let written = write_new(&store, &mut m, picture.as_ref());
        (written, m)
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The map could not be written"))?;
    note(&app, &who, "Map copied", &format!("{} → {}", from.name, m.name), &written);
    written?;
    Ok(Json(json!(m)))
}

/// `DELETE /api/viewitems/maps/{id}`. A link that leads to it says it is gone.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "map changes", CHANGES_A_MINUTE)?;
    let m = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let written = {
        let _editing = app.store.editing();
        kept(app.store.try_delete_map(id))
    };
    note(&app, &who, "Map deleted", &m.name, &written);
    written?;
    super::done()
}

// ---------- the picture of a floor plan

/// What a picture may be: its bytes, and what the browser is made to draw of it (one side, and all pixels).
pub const PICTURE_AT_MOST: usize = 6 * 1024 * 1024;
/// A DXF file as it is sent. Kept is only what is drawn of it, packed, and that is at most as large as a picture.
pub const DRAWING_AT_MOST: usize = 32 * 1024 * 1024;
/// Reading a drawing takes many times its size in memory: one after the other.
static READING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
/// How a drawing is kept beside the pictures: `dxf::Plan` as JSON, packed (gzip).
const DRAWING: &str = "application/json";
const PICTURES_AT_MOST: i64 = 256 * 1024 * 1024;
const PICTURES_COUNT_AT_MOST: usize = 200;
const SIDE_AT_MOST: u32 = 12_000;
const PIXELS_AT_MOST: u64 = 80_000_000;
/// Pictures read, together with the maps shown.
const PICTURES_A_MINUTE: u32 = 120;
const NO_PICTURE: &str = "This floor plan has no picture.";
const NOT_A_PICTURE: &str = "A floor plan picture is a PNG or a JPEG file, or a DXF drawing.";

/// What the content says it is, never what a name or the browser says: the type and the size in pixels, read from the
/// header of a PNG, or from the first frame header of a JPEG. SVG is not accepted (it can carry script). Nothing else is;
/// a DXF drawing is told by reading it (`drawing_of`).
pub fn sniff(bytes: &[u8]) -> Option<(&'static str, u32, u32)> {
    const PNG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let be32 = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    if bytes.starts_with(&PNG) {
        return (bytes.get(12..16)? == b"IHDR").then(|| be32(16).zip(be32(20))).flatten().map(|(w, h)| ("image/png", w, h));
    }
    if !bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return None;
    }
    let mut at = 2;
    loop {
        // Fill bytes (FF FF) may come before a marker.
        while *bytes.get(at)? == 0xFF && *bytes.get(at + 1)? == 0xFF {
            at += 1;
        }
        if *bytes.get(at)? != 0xFF {
            return None;
        }
        let marker = *bytes.get(at + 1)?;
        match marker {
            // A frame header: precision, height, width.
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => {
                let h = u32::from(u16::from_be_bytes([*bytes.get(at + 5)?, *bytes.get(at + 6)?]));
                let w = u32::from(u16::from_be_bytes([*bytes.get(at + 7)?, *bytes.get(at + 8)?]));
                return Some(("image/jpeg", w, h));
            }
            // The data begins, or it ends, with no frame header seen.
            0xD9 | 0xDA => return None,
            // Markers without a length.
            0x01 | 0xD0..=0xD8 => at += 2,
            _ => at += 2 + usize::from(u16::from_be_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?])),
        }
    }
}

/// A picture that may be kept: a PNG or a JPEG within the limits, with its size.
fn picture_checked(bytes: &[u8]) -> Result<(&'static str, u32, u32), String> {
    if bytes.is_empty() {
        return Err("Choose a picture file.".into());
    }
    if bytes.len() > PICTURE_AT_MOST {
        return Err(format!("A floor plan picture is at most {} MB.", PICTURE_AT_MOST / 1024 / 1024));
    }
    let (mime, w, h) = sniff(bytes).ok_or(NOT_A_PICTURE)?;
    if w == 0 || h == 0 || w > SIDE_AT_MOST || h > SIDE_AT_MOST || u64::from(w) * u64::from(h) > PIXELS_AT_MOST {
        return Err(format!("A floor plan picture is at most {SIDE_AT_MOST} pixels on a side and {} million pixels.", PIXELS_AT_MOST / 1_000_000));
    }
    Ok((mime, w, h))
}

/// The part of a drawing that is asked for (`part=left,top,right,bottom`, fractions of the whole); none is the whole.
fn part_of(asked: &HashMap<String, String>) -> Result<Option<[f64; 4]>, String> {
    let Some(text) = asked.get("part") else { return Ok(None) };
    let all: Option<Vec<f64>> = text.split(',').map(|v| v.parse().ok()).collect();
    all.and_then(|v| v.try_into().ok()).map(Some).ok_or_else(|| "The part of a drawing is four numbers.".into())
}

/// Reads a DXF file: the plan, packed, and what Activity says of it.
async fn drawing_of(bytes: axum::body::Bytes, part: Option<[f64; 4]>) -> Result<(Vec<u8>, String), ApiError> {
    let one = READING.acquire().await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The drawing could not be read"))?;
    tokio::task::spawn_blocking(move || {
        let _one = one; // until it is read, also when the one who asked has gone
        let plan = dxf::read(&bytes).and_then(|d| d.plan(part)).map_err(|e| bad(if e == dxf::NOT_ONE { NOT_A_PICTURE.into() } else { e }))?;
        let mut packed = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        let data = serde_json::to_writer(&mut packed, &plan).map_err(std::io::Error::from).and_then(|()| packed.finish()).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The drawing could not be packed: {e}")))?;
        let words = format!("DXF drawing, {}, {}, {} KB", counted(plan.layers.len(), "layer"), counted(plan.lines.len(), "line"), data.len().div_ceil(1024));
        Ok((data, words))
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The drawing could not be read"))?
}

/// The picture as an answer: only what `picture_put` kept has a type; anything else in the database is not sent.
fn picture_response(mime: &str, data: Vec<u8>) -> Result<axum::response::Response, ApiError> {
    use axum::http::{header, HeaderValue};
    let mime = ["image/png", "image/jpeg", DRAWING].into_iter().find(|m| *m == mime).ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_PICTURE))?;
    let mut r = axum::response::Response::new(axum::body::Body::from(data));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if mime == DRAWING {
        r.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    Ok(r)
}

/// Bytes, not a form: a page of another site cannot send this type without asking first.
pub(super) fn sent_as_bytes(headers: &axum::http::HeaderMap) -> Result<(), ApiError> {
    if headers.get(axum::http::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) != Some("application/octet-stream") {
        return Err(fail(StatusCode::UNSUPPORTED_MEDIA_TYPE, "The picture is sent as the bytes of the file, with Content-Type: application/octet-stream."));
    }
    Ok(())
}

/// `POST /api/viewitems/maps/drawing`: a DXF file read whole, for the page to show it while its part is chosen. Nothing is kept.
pub async fn drawing_read(Extension(me): Extension<Me>, headers: axum::http::HeaderMap, body: axum::body::Bytes) -> Result<axum::response::Response, ApiError> {
    not_too_often(&me.user, "map pictures", PICTURES_A_MINUTE)?;
    sent_as_bytes(&headers)?;
    let (data, _) = drawing_of(body, None).await?;
    picture_response(DRAWING, data)
}

/// The `modified` of the map a picture is set on or taken from, as the page read it: a query value, because the body is
/// the file. One that cannot be read is none.
fn seen_modified(asked: &HashMap<String, String>) -> Result<DateTime<Utc>, ApiError> {
    super::must_name_modified(asked.get("modified").and_then(|m| m.parse().ok()))
}

/// `PUT /api/viewitems/maps/{id}/picture?modified=`: the picture of a floor plan, as the bytes of the file in the body. Sets or replaces.
/// Of a DXF drawing, `part` says which part of it is shown.
pub async fn picture_put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(asked): Query<HashMap<String, String>>, headers: axum::http::HeaderMap, body: axum::body::Bytes) -> R {
    not_too_often(&me.user, "map pictures", PICTURES_A_MINUTE)?;
    let before = app.store.map(id).ok_or_else(|| { let e = not_found(WHAT); note_refused(&app, &who, "Map picture set", &id.to_string(), &e); e })?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Map picture set", &before.name, &e); e };
    let seen = seen_modified(&asked).map_err(refused)?;
    sent_as_bytes(&headers).map_err(refused)?;
    if before.kind != "floorplan" {
        return Err(refused(bad("Only a floor plan has a picture.")));
    }
    let drawing = !body.is_empty() && sniff(&body).is_none();
    let (mime, bytes, words) = if drawing {
        let part = part_of(&asked).map_err(|e| refused(bad(e)))?;
        let (data, words) = drawing_of(body, part).await.map_err(refused)?;
        if data.len() > PICTURE_AT_MOST {
            return Err(refused(bad("This part of the drawing is too large. Choose a smaller one.")));
        }
        (DRAWING, axum::body::Bytes::from(data), words)
    } else if body.len() > PICTURE_AT_MOST {
        return Err(refused(fail(StatusCode::PAYLOAD_TOO_LARGE, format!("A floor plan picture is at most {} MB.", PICTURE_AT_MOST / 1024 / 1024))));
    } else {
        let (mime, w, h) = picture_checked(&body).map_err(|e| refused(bad(e)))?;
        let words = format!("{}, {w} × {h} pixels, {} KB", if mime == "image/png" { "PNG" } else { "JPEG" }, body.len().div_ceil(1024));
        (mime, body, words)
    };
    let store = app.store.clone();
    let written = tokio::task::spawn_blocking(move || {
        let _editing = store.editing();
        let (count, size) = store.map_pictures_size();
        let old = store.map_picture_len(id);
        let has = old > 0;
        match store.map(id) {
            None => Err(not_found(WHAT)),
            Some(m) if m.modified != seen => Err(changed_meanwhile(WHAT)),
            Some(_) if !has && count >= PICTURES_COUNT_AT_MOST => Err(conflict(format!("There are {PICTURES_COUNT_AT_MOST} pictures already, the most there may be."))),
            Some(_) if size - old + i64::try_from(bytes.len()).unwrap_or(i64::MAX) > PICTURES_AT_MOST => Err(conflict("The pictures of the floor plans take as much room as they may. Remove one first.")),
            Some(mut m) => {
                (m.picture, m.drawing) = (Uuid::new_v4().simple().to_string(), drawing);
                kept(store.try_save_map_with_picture(&mut m, Some((mime, &bytes[..])))).map(|()| m)
            }
        }
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The picture could not be written"))?;
    note(&app, &who, "Map picture set", &format!("{}: {words}", before.name), &written);
    Ok(Json(json!(written?)))
}

/// `DELETE /api/viewitems/maps/{id}/picture?modified=`: the picture away; the cameras and links stay where they are.
pub async fn picture_remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(asked): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "map pictures", PICTURES_A_MINUTE)?;
    let before = app.store.map(id).ok_or_else(|| { let e = not_found(WHAT); note_refused(&app, &who, "Map picture removed", &id.to_string(), &e); e })?;
    let seen = seen_modified(&asked).inspect_err(|e| note_refused(&app, &who, "Map picture removed", &before.name, e))?;
    let written = {
        let _editing = app.store.editing();
        match app.store.map(id) {
            None => Err(not_found(WHAT)),
            Some(m) if m.modified != seen => Err(changed_meanwhile(WHAT)),
            Some(mut m) => {
                (m.picture, m.drawing) = (String::new(), false);
                kept(app.store.try_save_map_with_picture(&mut m, None)).map(|()| m)
            }
        }
    };
    note(&app, &who, "Map picture removed", &before.name, &written);
    Ok(Json(json!(written?)))
}

/// `GET /api/viewing/maps/{id}/picture`: the picture of a floor plan this user sees. Its type is the one the content
/// had when it was written, `nosniff` and a policy that lets nothing run if the browser opens it as a page.
pub async fn picture_seen(State(app): State<App>, Extension(me): Extension<Me>, headers: axum::http::HeaderMap, Path(id): Path<Uuid>) -> Result<axum::response::Response, ApiError> {
    use axum::http::{header, HeaderValue};
    not_too_often(&me.user, "map pictures", PICTURES_A_MINUTE)?;
    let m = app.store.map(id).ok_or_else(|| not_found(WHAT))?;
    let roles = roles_of(&app, &me).await?;
    if !shares(&roles, &m.roles) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_SHARED));
    }
    let tag = format!("\"{}\"", m.picture);
    let mut response = if !m.picture.is_empty() && headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(tag.as_str()) {
        let mut r = axum::response::Response::new(axum::body::Body::empty());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r
    } else {
        let store = app.store.clone();
        let (mime, data) = tokio::task::spawn_blocking(move || store.map_picture(id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The picture could not be read"))?.filter(|_| !m.picture.is_empty()).ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_PICTURE))?;
        picture_response(&mime, data)?
    };
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if let Ok(v) = HeaderValue::from_str(&tag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    response.extensions_mut().insert(super::tiles::KeepCache);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAM: &str = "cccccccc-0000-4000-8000-000000000001";

    fn with(camera: Value, kind: &str) -> Result<Value, String> {
        checked(&json!({ "cameras": [camera] }), kind)
    }

    #[test]
    fn items_that_are_no_object_are_refused_and_not_saved_as_an_empty_map() {
        for items in [json!(5), json!("cameras"), json!([{ "id": "a" }]), json!(true)] {
            assert!(checked(&items, "geo").is_err(), "{items}");
        }
        assert!(checked(&json!({}), "geo").is_ok());
    }

    fn jpeg_of(w: u16, h: u16, before: &[u8]) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        b.extend(before);
        b.extend([0xFF, 0xC2, 0, 11, 8]);
        b.extend(h.to_be_bytes());
        b.extend(w.to_be_bytes());
        b.extend([1, 1, 0x11, 0]);
        b
    }

    #[test]
    fn a_picture_is_known_by_its_content_and_nothing_else_is_taken() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 3, 32, 0, 0, 2, 88];
        assert_eq!(sniff(&png), Some(("image/png", 800, 600)));
        // A first chunk that is not the header, or cut off before the sizes.
        png[12] = b'X';
        assert_eq!(sniff(&png), None);
        assert_eq!(sniff(&png[..20]), None);
        // JPEG: the frame header after a segment with a length, after fill bytes, and a marker without one.
        let app0 = [0xFF, 0xE0, 0, 4, 0xAA, 0xBB];
        assert_eq!(sniff(&[0xFF, 0xD8, 0x00, 0xFF, 0xC0, 0, 11, 8, 1, 224, 2, 128]), None, "a JPEG starts with FF D8 FF");
        assert_eq!(sniff(&jpeg_of(640, 480, &app0)), Some(("image/jpeg", 640, 480)));
        assert_eq!(sniff(&jpeg_of(640, 480, &[&app0[..], &[0xFF, 0xFF, 0xFF, 0x01], &app0[..]].concat())), Some(("image/jpeg", 640, 480)));
        // Data before any frame header, a segment that says it is longer than the file, and the end of the file.
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2, 1, 2]), None);
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0, 0xFF, 0xFF, 1]), None);
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF]), None);
        // Whatever else: a page, a drawing with script, a GIF, a WebP, a PDF, nothing.
        for other in [&b"<!doctype html><script>1</script>"[..], b"<svg xmlns='http://www.w3.org/2000/svg'/>", b"GIF89a", b"RIFF\0\0\0\0WEBPVP8 ", b"%PDF-1.7", b""] {
            assert_eq!(sniff(other), None);
        }
        // Limits: size of the file, each side, and all pixels; an empty picture is none.
        assert!(picture_checked(&[]).is_err());
        assert!(picture_checked(&jpeg_of(12_000, 100, &app0)).is_ok());
        assert!(picture_checked(&jpeg_of(12_001, 100, &app0)).is_err() && picture_checked(&jpeg_of(0, 100, &app0)).is_err() && picture_checked(&jpeg_of(9_000, 9_000, &app0)).is_err());
        let mut big = jpeg_of(10, 10, &app0);
        big.resize(PICTURE_AT_MOST + 1, 0);
        assert!(picture_checked(&big).is_err());
        big.truncate(PICTURE_AT_MOST);
        assert!(picture_checked(&big).is_ok());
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
    fn a_camera_is_a_default_camera_or_a_ptz_dome_and_earlier_kinds_are_read_as_those() {
        let kind_of = |k: Value| with(json!({ "camera": CAM, "kind": k, "x": 0.5, "y": 0.5 }), "floorplan").map(|v| v["cameras"][0]["kind"].clone());
        assert_eq!(kind_of(json!("default")), Ok(json!("default")));
        assert_eq!(kind_of(json!("ptz")), Ok(json!("ptz")));
        assert_eq!(kind_of(Value::Null), Ok(json!("default")));
        for (old, new) in [("dome", "ptz"), ("fixed", "default"), ("panoramic", "default")] {
            assert_eq!(kind_of(json!(old)), Ok(json!(new)), "{old}");
        }
        assert!(kind_of(json!("bullet")).is_err() && kind_of(json!(7)).is_err() && kind_of(json!("")).is_err());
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
        assert!(with(json!({ "camera": CAM, "kind": "bullet", "x": 0.5, "y": 0.5 }), "floorplan").is_err());
    }

    #[test]
    fn a_map_holds_so_many_items_and_links_are_checked() {
        let cams = |n: usize| json!({ "cameras": (0..n).map(|i| json!({ "camera": CAM, "x": 0.5, "y": 0.5, "id": format!("c{i}") })).collect::<Vec<_>>() });
        assert!(checked(&cams(CAMERAS_AT_MOST), "floorplan").is_ok());
        assert!(checked(&cams(CAMERAS_AT_MOST + 1), "floorplan").is_err());
        // Each limit is taken and one more refused, and the page is told the same numbers.
        for (key, most, of) in [
            ("links", 500, json!({ "name": "A", "target": CAM, "x": 0.5, "y": 0.5 })),
            ("areas", 500, json!({ "name": "A", "colour": "#4aa3ff", "shape": "circle", "x": 0.5, "y": 0.5, "r": 0.1 })),
            ("things", 2000, json!({ "type": "outputs", "item": CAM, "name": "A", "x": 0.5, "y": 0.5 })),
            ("places", 500, json!({ "name": "A", "x": 0.5, "y": 0.5, "zoom": 2 })),
            ("points", 50, json!({ "point": CAM, "x": 0.5, "y": 0.5 })),
        ] {
            let some = |n: usize| checked(&json!({ key: (0..n).map(|i| { let mut o = of.clone(); o["id"] = json!(format!("i{i}")); o }).collect::<Vec<_>>() }), "floorplan");
            assert_eq!(some(most).unwrap()[key].as_array().unwrap().len(), most, "{key}");
            assert!(some(most + 1).unwrap_err().contains(&most.to_string()), "{key}");
            assert_eq!(limits()[key], most, "{key}");
        }
        assert_eq!(limits()["cameras"], 5000);
        let link = |o: Value| {
            let mut l = json!({ "name": "A", "target": CAM, "x": 0.5, "y": 0.5, "icon": "link" });
            l.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            checked(&json!({ "links": [l] }), "floorplan")
        };
        assert!(link(json!({})).is_ok());
        assert!(link(json!({ "name": "" })).is_err() && link(json!({ "name": "a\nb" })).is_err() && link(json!({ "name": "x".repeat(101) })).is_err());
        // Every icon offered is kept as text; none is "link"; the names of earlier versions are read as their successors.
        for name in ICONS {
            assert_eq!(link(json!({ "icon": name })).unwrap()["links"][0]["icon"], name);
        }
        let mut bare = json!({ "name": "A", "target": CAM, "x": 0.5, "y": 0.5 });
        assert_eq!(checked(&json!({ "links": [bare.clone()] }), "floorplan").unwrap()["links"][0]["icon"], "link");
        for (old, new) in [("map", "link"), ("gate", "link"), ("floor", "floors")] {
            bare["icon"] = json!(old);
            assert_eq!(checked(&json!({ "links": [bare.clone()] }), "floorplan").unwrap()["links"][0]["icon"], new);
        }
        assert!(link(json!({ "icon": "skull" })).is_err() && link(json!({ "icon": 3 })).is_err() && link(json!({ "target": "../x" })).is_err());
        assert!(link(json!({ "start": { "x": 1, "y": 1, "zoom": 25 } })).is_err() && link(json!({ "start": { "x": 1, "y": 1, "zoom": 3 } })).is_ok());
        assert!(checked(&json!({ "cameras": "x" }), "floorplan").is_err());
    }

    #[test]
    fn a_map_of_the_most_cameras_with_cones_is_saved_and_read_back_and_a_larger_one_is_refused() {
        let cams = |n: usize, icon: &str| json!({ "cameras": (0..n).map(|i| json!({ "id": format!("{i:08x}"), "camera": Uuid::from_u128(i as u128), "kind": "default", "icon": icon, "label": "bottom",
            "x": 16.123456 + i as f64 / 1e5, "y": -48.123456, "cone": { "dir": 123.4, "angle": 108.5, "range": 1234.5 } })).collect::<Vec<_>>() });
        let items = checked(&cams(CAMERAS_AT_MOST, "camera"), "geo").unwrap();
        assert!(items.to_string().len() < 2 * 1024 * 1024 - 64 * 1024, "a request may have 2 MiB");
        let store = crate::store::Store::open(&std::env::temp_dir().join(format!("oxc-maps-{}.db", Uuid::new_v4().simple()))).unwrap();
        let mut m = Map { id: Uuid::new_v4(), name: "Large".into(), kind: "geo".into(), items: items.clone(), ..Map::default() };
        store.try_save_map(&mut m).unwrap();
        assert_eq!(store.map(m.id).unwrap().items, items);
        let mut full = cams(CAMERAS_AT_MOST, "microphone");
        full["things"] = json!((0..THINGS_AT_MOST).map(|i| json!({ "id": format!("t{i}"), "type": "mipItems", "item": CAM, "name": "x".repeat(250), "x": 1, "y": 1 })).collect::<Vec<_>>());
        assert!(checked(&full, "geo").unwrap_err().contains("too large"));
    }

    #[test]
    fn smart_map_locations_are_shown_among_the_positions_of_a_map_and_never_kept() {
        let own = json!({ "id": "p1", "name": "Own", "x": 1, "y": 2, "zoom": 3 });
        let theirs: Vec<Value> = (0..PLACES_AT_MOST + 1).map(|i| json!({ "id": format!("{i:036x}"), "name": "Theirs", "x": 1, "y": 2, "zoom": 3, "shared": true })).collect();
        let mut items = json!({ "places": [own] });
        share(&mut items, &Some(Ok((theirs.clone(), 0))));
        assert_eq!(items["places"].as_array().unwrap().len(), PLACES_AT_MOST + 2);
        let kept = checked(&items, "geo").unwrap();
        assert_eq!((kept["places"].as_array().unwrap().len(), &kept["places"][0]["id"]), (1, &json!("p1")), "they count for nothing either");
        // Not read: what the map has itself stays, and nothing is taken for deleted.
        let mut earlier = json!({ "v": 1 });
        for items in [&mut items, &mut earlier] {
            share(items, &Some(Err("broken off".into())));
        }
        assert_eq!((items["places"].as_array().unwrap().len(), earlier), (PLACES_AT_MOST + 2, json!({ "v": 1 })));
        let (here, there) = (Uuid::new_v4(), Uuid::new_v4());
        let mut m = Map { items: json!({ "links": [{ "target": here.to_string(), "start": { "place": "p1" } }, { "target": there.to_string(), "start": { "place": "p1" } }, { "to": "back" }] }), ..Map::default() };
        let renamed = HashMap::from([("p1".to_string(), "new".to_string())]);
        assert!(follow_renamed(&mut m, here, &renamed) && !follow_renamed(&mut m, here, &renamed));
        assert_eq!([&m.items["links"][0]["start"]["place"], &m.items["links"][1]["start"]["place"]], ["new", "p1"]);
    }

    fn areas(list: Value, kind: &str) -> Result<Value, String> {
        checked(&json!({ "areas": list }), kind)
    }

    fn poly(points: Value) -> Value {
        json!({ "name": "Yard", "colour": "#4aa3ff", "shape": "polygon", "points": points })
    }

    #[test]
    fn an_area_is_a_polygon_a_rectangle_or_a_circle_inside_the_range_of_its_map() {
        let ok = areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [0.5, 0.8]])), { "name": "Gate", "colour": "#2EC4B6", "shape": "rect", "a": [0.8, 0.9], "b": [0.2, 0.3], "x": 5 },
            { "name": "Round", "colour": "#b07cff", "shape": "circle", "x": 0.5, "y": 0.5, "r": 0.2 }]), "floorplan").unwrap();
        assert_eq!((ok["areas"][1]["a"].clone(), ok["areas"][1]["b"].clone(), ok["areas"][1].get("x"), ok["areas"][1]["colour"].clone()), (json!([0.2, 0.3]), json!([0.8, 0.9]), None, json!("#2ec4b6")), "corners ordered, only its keys, a colour of the palette");
        assert!(ok["areas"].as_array().unwrap().iter().all(|a| a["id"].as_str().is_some_and(|s| s.len() == 8)));
        // Old maps have no areas and keep loading.
        assert_eq!(checked(&json!({ "v": 1, "cameras": [], "links": [] }), "geo").unwrap()["areas"], json!([]));
        // Shapes that are not shapes: too few or too many corners, a corner that is not a pair, outside the picture, not a finite number.
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1]]))]), "floorplan").is_err());
        let many: Vec<Value> = (0..=VERTICES_AT_MOST).map(|i| json!([0.1 + f64::from(i as u32) * 0.001, 0.5])).collect();
        assert!(areas(json!([poly(json!(many[..VERTICES_AT_MOST]))]), "floorplan").is_ok());
        assert!(areas(json!([poly(json!(many))]), "floorplan").is_err(), "one corner too many");
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [0.5]]))]), "floorplan").is_err());
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [1.5, 0.8]]))]), "floorplan").is_err());
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], ["0.5", 0.8]]))]), "floorplan").is_err());
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [null, 0.8]]))]), "floorplan").is_err());
        // JSON has no NaN or infinity, but a number too large for a double reads as one on the way in.
        assert!(serde_json::from_str::<Value>("[1e999]").map_or(true, |v| areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [v[0].clone(), 0.8]]))]), "floorplan").is_err()));
        assert!(areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [16.0, 91.0]]))]), "geo").is_err() && areas(json!([poly(json!([[0.1, 0.1], [0.9, 0.1], [16.0, 48.0]]))]), "geo").is_ok());
        assert!(areas(json!([{ "name": "A", "colour": "#4aa3ff", "shape": "rect", "a": [0.2, 0.2], "b": [0.2, 0.6] }]), "floorplan").is_err(), "no width");
        assert!(areas(json!([{ "name": "A", "colour": "#4aa3ff", "shape": "star", "points": [] }]), "floorplan").is_err());
        // The radius: a fraction of the picture, or metres, never nothing and never more than the map allows.
        let circle = |r: Value, kind: &str| areas(json!([{ "name": "A", "colour": "#4aa3ff", "shape": "circle", "x": 0.5, "y": 0.5, "r": r }]), kind);
        assert!(circle(json!(0.5), "floorplan").is_ok() && circle(json!(1.5), "floorplan").is_err() && circle(json!(0), "floorplan").is_err() && circle(json!(-1), "floorplan").is_err() && circle(json!("1"), "floorplan").is_err());
        assert!(areas(json!([{ "name": "A", "colour": "#4aa3ff", "shape": "circle", "x": 16.3, "y": 48.2, "r": 250 }]), "geo").is_ok());
        assert!(areas(json!([{ "name": "A", "colour": "#4aa3ff", "shape": "circle", "x": 16.3, "y": 48.2, "r": 100_001 }]), "geo").is_err());
    }

    #[test]
    fn an_area_has_a_colour_of_the_palette_a_name_that_stays_text_and_a_cap_on_how_many() {
        let named = |name: Value, colour: &str| areas(json!([{ "name": name, "colour": colour, "shape": "circle", "x": 0.5, "y": 0.5, "r": 0.1 }]), "floorplan");
        for bad in ["red", "#ff0000", "url(javascript:1)", "#4aa3ff;background:url(x)", "", "var(--x)"] {
            assert!(named(json!("A"), bad).is_err(), "{bad}");
        }
        assert!(named(json!("A"), "#8bd450").is_ok());
        assert_eq!(named(json!("Dock <b>\"1\"</b> & 'x'"), "#8bd450").unwrap()["areas"][0]["name"], "Dock <b>\"1\"</b> & 'x'", "kept as text, shown as text by the page");
        for bad in [json!(""), json!("  "), json!("a\nb"), json!("x".repeat(101)), json!(5), Value::Null] {
            assert!(named(bad.clone(), "#8bd450").is_err(), "{bad}");
        }
        let n = |n: usize| areas(json!((0..n).map(|i| json!({ "id": format!("a{i}"), "name": "A", "colour": "#8bd450", "shape": "circle", "x": 0.5, "y": 0.5, "r": 0.1 })).collect::<Vec<_>>()), "floorplan");
        assert!(n(AREAS_AT_MOST).is_ok() && n(AREAS_AT_MOST + 1).is_err());
        // One id across cameras, links and areas.
        assert!(checked(&json!({ "cameras": [{ "id": "a", "camera": CAM, "x": 0.5, "y": 0.5 }], "areas": [{ "id": "a", "name": "A", "colour": "#8bd450", "shape": "circle", "x": 0.5, "y": 0.5, "r": 0.1 }] }), "floorplan").is_err());
        assert!(checked(&json!({ "areas": "x" }), "floorplan").is_err());
    }

    #[test]
    fn the_tail_of_a_moving_item_is_one_of_those_offered_and_none_when_not_said() {
        let of = |tail: Value| checked(&json!({ "movers": [{ "point": CAM, "tail": tail }] }), "geo").map(|v| v["movers"][0]["tail"].clone());
        assert_eq!(of(Value::Null), Ok(json!(0)));
        for minutes in TAILS {
            assert_eq!(of(json!(minutes)), Ok(json!(minutes)));
        }
        for bad in [json!(2), json!(-1), json!(1.5), json!("5"), json!(true)] {
            assert!(of(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_viewer_keeps_a_moving_item_and_loses_only_a_camera_they_may_not_read() {
        let items = json!({ "movers": [{ "id": "m1", "point": CAM, "icon": "pin", "camera": CAM }, { "id": "m2", "point": CAM, "icon": "pin", "camera": "cccccccc-0000-4000-8000-000000000002" }, { "id": "m3", "point": CAM, "icon": "pin" }] });
        let may = crate::milestone::Visible { cameras: HashSet::from([CAM.to_string()]), ..Default::default() };
        let shown = for_viewer(items.clone(), Some(&may), &None, &HashMap::new(), &HashMap::new());
        assert_eq!(shown["movers"], json!([{ "id": "m1", "point": CAM, "icon": "pin", "camera": CAM }, { "id": "m2", "point": CAM, "icon": "pin" }, { "id": "m3", "point": CAM, "icon": "pin" }]));
        // An administrator gets them as they are.
        assert_eq!(for_viewer(items.clone(), None, &None, &HashMap::new(), &HashMap::new())["movers"], items["movers"]);
    }

    #[test]
    fn a_viewer_gets_the_cameras_they_may_read_and_a_link_only_to_a_map_they_see() {
        let (a, b, gone) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
        let items = checked(&json!({ "cameras": [{ "id": "c1", "camera": CAM, "x": 0.1, "y": 0.1 }, { "id": "c2", "camera": "cccccccc-0000-4000-8000-000000000002", "x": 0.2, "y": 0.2 }],
            "links": [{ "id": "la", "name": "Open", "target": a, "x": 0.1, "y": 0.1, "start": { "x": 1, "y": 1, "zoom": 2 } }, { "id": "lb", "name": "Secret building", "target": b, "x": 0.2, "y": 0.2, "start": { "x": 1, "y": 1, "zoom": 2 } }, { "id": "lc", "name": "Old", "target": gone, "x": 0.3, "y": 0.3 }] }), "floorplan").unwrap();
        let maps: HashMap<String, Vec<String>> = HashMap::from([(a.clone(), vec!["r1".to_string()]), (b.clone(), vec!["r2".to_string()])]);
        let mine: Option<HashSet<String>> = Some(HashSet::from(["r1".to_string()]));
        let may = crate::milestone::Visible { cameras: HashSet::from([CAM.to_string()]), ..Default::default() };
        let shown = for_viewer(items.clone(), Some(&may), &mine, &maps, &HashMap::new());
        assert_eq!(shown["cameras"].as_array().unwrap().len(), 1);
        assert_eq!(shown["cameras"][0]["camera"], CAM);
        let links = shown["links"].as_array().unwrap();
        assert_eq!((links[0]["open"].clone(), links[0]["target"].clone(), links[0]["gone"].clone()), (json!(true), json!(a), json!(false)));
        assert_eq!((links[1]["open"].clone(), links[1].get("target"), links[1].get("start"), links[1]["name"].clone()), (json!(false), None, None, json!("Secret building")), "greyed, and no map to find by it");
        assert_eq!((links[2]["open"].clone(), links[2]["gone"].clone()), (json!(false), json!(true)));
        // An administrator gets every camera, and every link opens.
        let all = for_viewer(items, None, &None, &maps, &HashMap::new());
        assert_eq!((all["cameras"].as_array().unwrap().len(), all["links"][1]["open"].clone(), all["links"][2]["gone"].clone()), (2, json!(true), json!(true)));
    }

    #[test]
    fn other_items_icons_positions_and_links_back_are_kept_only_as_offered() {
        let thing = |o: Value| {
            let mut t = json!({ "type": "outputs", "item": CAM, "name": "Gate <b>\"1\"</b>", "x": 0.5, "y": 0.5 });
            t.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            checked(&json!({ "things": [t] }), "floorplan").map(|v| v["things"][0].clone())
        };
        let kept = thing(json!({ "icon": "door", "sub": "Doors", "script": 1 })).unwrap();
        assert_eq!((&kept["name"], &kept["icon"], &kept["sub"], kept.get("script")), (&json!("Gate <b>\"1\"</b>"), &json!("door"), &json!("Doors"), None));
        for of in THINGS {
            assert!(thing(json!({ "type": of })).is_ok(), "{of}");
        }
        for bad in [json!({ "type": "roles" }), json!({ "type": 1 }), json!({ "item": "../x" }), json!({ "name": "" }), json!({ "name": "a\nb" }), json!({ "icon": "skull" }), json!({ "icon": 1 }), json!({ "sub": "a\nb" }), json!({ "x": 2 })] {
            assert!(thing(bad.clone()).is_err(), "{bad}");
        }
        assert_eq!(checked(&json!({ "cameras": [{ "camera": CAM, "x": 0.5, "y": 0.5, "icon": "pin" }] }), "floorplan").unwrap()["cameras"][0]["icon"], "pin");
        assert!(checked(&json!({ "cameras": [{ "camera": CAM, "x": 0.5, "y": 0.5, "icon": "x" }] }), "floorplan").is_err());
        let position = |p: Value| checked(&json!({ "places": [p] }), "geo").map(|v| v["places"][0].clone());
        assert_eq!(position(json!({ "id": "p1", "name": "Vienna", "x": 16.37, "y": 48.2, "zoom": 12.5, "more": 1 })).unwrap(), json!({ "id": "p1", "name": "Vienna", "x": 16.37, "y": 48.2, "zoom": 12.5 }));
        assert!(position(json!({ "name": "Vienna", "x": 16.37, "y": 48.2 })).is_err() && position(json!({ "name": "", "x": 1, "y": 1, "zoom": 1 })).is_err() && position(json!({ "name": "A", "x": 1, "y": 91, "zoom": 1 })).is_err());
        let link = |o: Value| {
            let mut l = json!({ "name": "A", "x": 0.5, "y": 0.5 });
            l.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            checked(&json!({ "links": [l] }), "floorplan").map(|v| v["links"][0].clone())
        };
        let back = link(json!({ "to": "back", "target": CAM, "start": { "x": 1, "y": 1, "zoom": 1 } })).unwrap();
        assert_eq!((&back["to"], back.get("target"), back.get("start")), (&json!("back"), None, None));
        assert!(link(json!({ "to": "home" })).is_ok() && link(json!({ "to": "away" })).is_err() && link(json!({})).is_err());
        assert_eq!(link(json!({ "target": CAM, "start": { "place": "p1" } })).unwrap()["start"], json!({ "place": "p1" }));
        assert!(link(json!({ "target": CAM, "start": { "place": "a b" } })).is_err());
        // Where the name stands: one of four sides for every kind of item, the right one not written down.
        let camera = |l: Value| checked(&json!({ "cameras": [{ "camera": CAM, "x": 0.5, "y": 0.5, "label": l }] }), "floorplan").map(|v| v["cameras"][0].clone());
        for side in ["top", "left", "bottom"] {
            let of = json!({ "label": side });
            for kept in [camera(json!(side)), thing(of.clone()), link(json!({ "target": CAM, "label": side })), link(json!({ "to": "home", "label": side }))] {
                assert_eq!(kept.unwrap()["label"], side);
            }
        }
        assert!(camera(json!("right")).unwrap().get("label").is_none());
        for bad in [json!("middle"), json!(1)] {
            assert!(camera(bad.clone()).is_err() && thing(json!({ "label": bad })).is_err() && link(json!({ "to": "home", "label": bad })).is_err());
        }
    }

    #[test]
    fn a_data_point_on_a_map_is_named_by_id_and_placed_as_the_other_items_are() {
        let of = |o: Value, kind: &str| {
            let mut p = json!({ "point": CAM.to_uppercase(), "x": 0.5, "y": 0.5 });
            p.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            checked(&json!({ "points": [p] }), kind).map(|v| v["points"][0].clone())
        };
        assert_eq!(of(json!({ "id": "p1", "label": "top", "name": "x", "icon": "pin" }), "floorplan").unwrap(), json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "label": "top", "icon": "pin" }));
        assert!(of(json!({ "label": "right" }), "floorplan").unwrap().get("label").is_none());
        assert!(of(json!({ "x": 16.37, "y": 48.2 }), "geo").is_ok());
        for bad in [json!({ "point": "x" }), json!({ "point": null }), json!({ "x": 2 }), json!({ "y": -0.1 }), json!({ "x": "0.5" }), json!({ "label": "middle" })] {
            assert!(of(bad.clone(), "floorplan").is_err(), "{bad}");
        }
        // The look: a badge is the usual one and is not written; a lamp and an icon keep their colours.
        for none in [json!({}), json!({ "look": "badge", "onColour": "red", "icon": null, "hideName": false }), json!({ "hideName": null })] {
            assert_eq!(of(none, "floorplan").unwrap().as_object().unwrap().len(), 4);
        }
        // A badge may have an icon, not colours.
        let badge = of(json!({ "id": "p1", "look": "badge", "icon": "door", "onColour": "red" }), "floorplan").unwrap();
        assert_eq!(badge, json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "icon": "door" }));
        for look in [json!({}), json!({ "look": "lamp" }), json!({ "look": "icon", "icon": "door" })] {
            let mut hidden = look.clone();
            hidden["hideName"] = json!(true);
            assert_eq!(of(hidden, "floorplan").unwrap()["hideName"], json!(true), "{look}");
        }
        let lamp = of(json!({ "id": "p1", "look": "lamp", "icon": "door" }), "floorplan").unwrap();
        assert_eq!(lamp, json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "look": "lamp", "onColour": "green", "offColour": "grey" }));
        let icon = of(json!({ "id": "p1", "look": "icon", "icon": "door", "onColour": "amber", "offColour": "blue", "onWord": "x" }), "floorplan").unwrap();
        assert_eq!(icon, json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "look": "icon", "icon": "door", "onColour": "amber", "offColour": "blue" }));
        // A number: a badge keeps coloured ranges, beginning anywhere; a bar has its scale too.
        let range = |from: f64| json!({ "from": from, "colour": "red" });
        let ranged = of(json!({ "id": "p1", "ranges": [range(500.0), { "from": -5, "colour": "amber", "more": 1 }], "least": 1, "most": 2 }), "floorplan").unwrap();
        assert_eq!(ranged, json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "ranges": [{ "from": -5.0, "colour": "amber" }, { "from": 500.0, "colour": "red" }] }));
        assert!(of(json!({ "ranges": [] }), "floorplan").unwrap().get("ranges").is_none());
        let bar = of(json!({ "id": "p1", "look": "bar", "icon": "door", "onColour": "red" }), "floorplan").unwrap();
        assert_eq!(bar, json!({ "id": "p1", "point": CAM, "x": 0.5, "y": 0.5, "look": "bar", "icon": "door", "least": 0.0, "most": 100.0, "ranges": [] }));
        let full = of(json!({ "look": "bar", "least": -10, "most": 10, "ranges": [range(10.0)] }), "floorplan").unwrap();
        assert_eq!((&full["least"], &full["most"], &full["ranges"]), (&json!(-10.0), &json!(10.0), &json!([{ "from": 10.0, "colour": "red" }])));
        let five: Vec<Value> = (0..5).map(|n| range(f64::from(n))).collect();
        for bad in [json!({ "look": "bar", "least": 5, "most": 5 }), json!({ "look": "bar", "least": "0" }), json!({ "look": "bar", "most": 2e12 }), json!({ "look": "bar", "ranges": [range(101.0)] }), json!({ "look": "bar", "ranges": five.clone() }), json!({ "ranges": five }), json!({ "ranges": [range(2e12)] }), json!({ "ranges": [{ "from": 1, "colour": "orange" }] }), json!({ "ranges": 1 })] {
            assert!(of(bad.clone(), "floorplan").is_err(), "{bad}");
        }
        for bad in [json!({ "look": "gauge" }), json!({ "look": 1 }), json!({ "look": "lamp", "onColour": "#fff" }), json!({ "look": "icon" }), json!({ "look": "icon", "icon": "a b" }), json!({ "icon": "a b" }), json!({ "icon": 1 }), json!({ "hideName": "yes" }), json!({ "hideName": 1 })] {
            assert!(of(bad.clone(), "floorplan").is_err(), "{bad}");
        }
        assert!(of(json!({ "x": 181 }), "geo").is_err() && of(json!({ "y": 89 }), "geo").is_err());
        assert!(checked(&json!({ "cameras": [{ "id": "a", "camera": CAM, "x": 0.5, "y": 0.5 }], "points": [{ "id": "a", "point": CAM, "x": 0.5, "y": 0.5 }] }), "floorplan").is_err(), "one id across the kinds");
        let map = |items: Value| Map { items: checked(&items, "floorplan").unwrap(), ..Map::default() };
        let (none, one) = (map(json!({})), map(json!({ "points": [{ "point": CAM, "x": 0.5, "y": 0.5 }] })));
        let names = HashMap::new();
        assert!(words(&one, &names).ends_with("0 areas, 1 data point"), "{}", words(&one, &names));
        assert!(changes(&none, &one, &names).contains(&"0 data points -> 1 data point".to_string()));
    }

    #[test]
    fn a_floor_plan_keeps_the_view_it_opens_with_and_a_geographic_map_has_none() {
        let view = |v: Value, kind: &str| checked(&json!({ "view": v }), kind).map(|i| i.get("view").cloned());
        let whole = json!({ "x": 0.25, "y": 0.75, "zoom": 2.5 });
        assert_eq!(view(json!({ "x": 0.25, "y": 0.75, "zoom": 2.5, "more": 1 }), "floorplan").unwrap(), Some(whole.clone()));
        assert_eq!((view(Value::Null, "floorplan").unwrap(), view(whole, "geo").unwrap()), (None, None));
        for bad in [json!(1), json!({ "x": 2, "y": 0, "zoom": 1 }), json!({ "x": 0, "y": 0 }), json!({ "x": 0, "y": 0, "zoom": 33 })] {
            assert!(view(bad.clone(), "floorplan").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_floor_plan_keeps_the_layers_and_the_scale_of_its_drawing_and_a_geographic_map_has_none() {
        let of = |v: Value, kind: &str| checked(&v, kind).map(|i| (i.get("layers").cloned(), i.get("metre").cloned()));
        let both = json!({ "layers": [["<b>Walls</b>", true], ["Notes", false]], "metre": 0.0254 });
        assert_eq!(of(both.clone(), "floorplan").unwrap(), (Some(both["layers"].clone()), Some(json!(0.0254))));
        assert_eq!((of(both, "geo").unwrap(), of(json!({ "layers": [], "metre": null }), "floorplan").unwrap()), ((None, None), (None, None)));
        for bad in [json!({ "layers": 1 }), json!({ "layers": [["A"]] }), json!({ "layers": [["A", 1]] }), json!({ "layers": [["A", true, 1]] }), json!({ "layers": [["x".repeat(256), true]] }), json!({ "metre": 0 }), json!({ "metre": "1" }), json!({ "metre": 1e9 })] {
            assert!(of(bad.clone(), "floorplan").is_err(), "{bad}");
        }
        assert!(of(json!({ "layers": vec![json!(["A", true]); LAYERS_AT_MOST + 1] }), "floorplan").is_err());
        let names = HashMap::new();
        let map = |items: Value| Map { items: checked(&items, "floorplan").unwrap(), ..Map::default() };
        let said = changes(&map(json!({})), &map(json!({ "layers": [["A", false]], "metre": 1 })), &names).join("; ");
        assert!(said.contains("layers shown changed") && said.contains("scale set"), "{said}");
    }

    #[test]
    fn a_viewer_gets_the_items_they_may_read_and_the_place_a_link_names() {
        let target = Uuid::new_v4().to_string();
        let of = |kind: &str, n: u8| json!({ "id": format!("{kind}{n}"), "type": kind, "item": format!("cccccccc-0000-4000-8000-00000000000{n}"), "name": "Thing", "x": 0.1, "y": 0.1 });
        let items = checked(&json!({ "things": [of("outputs", 1), of("outputs", 2), of("inputEvents", 1), of("recordingServers", 1), of("mipItems", 1)],
            "links": [{ "id": "a", "name": "A", "target": target, "x": 0.1, "y": 0.1, "start": { "place": "p1" } }, { "id": "b", "name": "B", "target": target, "x": 0.1, "y": 0.1, "start": { "place": "gone" } }, { "id": "c", "name": "C", "to": "home", "x": 0.1, "y": 0.1 }] }), "floorplan").unwrap();
        let maps = HashMap::from([(target.clone(), vec!["r1".to_string()])]);
        let places = HashMap::from([(target.clone(), json!([{ "id": "p1", "name": "Vienna", "x": 16.37, "y": 48.2, "zoom": 12 }]))]);
        let may = crate::milestone::Visible { outputs: HashSet::from(["cccccccc-0000-4000-8000-000000000002".to_string()]), ..Default::default() };
        let shown = for_viewer(items.clone(), Some(&may), &Some(HashSet::from(["r1".to_string()])), &maps, &places);
        assert_eq!(shown["things"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect::<Vec<_>>(), ["outputs2", "mipItems1"]);
        assert_eq!((&shown["links"][0]["start"], &shown["links"][1]["start"], &shown["links"][1]["open"]), (&json!({ "x": 16.37, "y": 48.2, "zoom": 12 }), &Value::Null, &json!(true)));
        assert_eq!((&shown["links"][2]["to"], shown["links"][2].get("gone")), (&json!("home"), None));
        // Who may not see the map gets no place of it.
        let hidden = for_viewer(items, Some(&may), &Some(HashSet::new()), &maps, &places);
        assert_eq!((hidden["links"][0].get("start"), hidden["links"][0].get("target")), (None, None));
    }
}
