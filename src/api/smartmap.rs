//! What Milestone's Smart Map holds that our own maps take over (6.19): where the cameras stand with what they cover
//! (`viewitems/smartmap/cameras`: the editor of a geographic map puts a camera where Milestone has it), and the
//! OpenStreetMap tile servers the Smart Client profiles name (`viewitems/smartmap/servers`, to start a tile server
//! from). Administrators only, read with their own login when asked. A place and a view cone go back to Milestone as a
//! change of the camera (`PUT /api/cameras/{id}`, `gisPoint` and `coverage…`), not from here. The locations of Smart Map are
//! the saved positions of every geographic map: `maps.rs` adds them to a map that is read, and they are made, changed
//! and deleted here (`viewitems/smartmap/locations`). A cell of Smart Map in an XProtect view is drawn from `viewing/smartmap`, for
//! every user, with what their own login may see.

use axum::extract::{Path, State};
use axum::http::Method;
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map as Object, Value};

use super::maps::{LATITUDE_AT_MOST, RANGE_AT_MOST_GEO, ZOOM_AT_MOST};
use super::viewing::may;
use super::{bad, devadmin, done, name_of, not_found, not_too_often, note, refused, shown, App, Me, R};
use crate::milestone::MsError;
use crate::report::natural;

const READ_A_MINUTE: u32 = 60;
/// More tile servers than this, or a longer address, are left out.
const SERVERS_AT_MOST: usize = 50;
const ADDRESS_AT_MOST: usize = 1000;

/// Longitude and latitude of a `gisPoint` ("POINT (lon lat 0)"), none for `POINT EMPTY` or a point our maps do not hold.
pub(super) fn place(point: &str) -> Option<(f64, f64)> {
    let inner = point.trim().strip_prefix("POINT")?.trim().strip_prefix('(')?.strip_suffix(')')?;
    let mut n = inner.split_whitespace().map(|n| n.parse::<f64>().ok().filter(|n| n.is_finite()));
    let (lon, lat) = (n.next()??, n.next()??);
    ((-180.0..=180.0).contains(&lon) && (-LATITUDE_AT_MOST..=LATITUDE_AT_MOST).contains(&lat) && !(lon == 0.0 && lat == 0.0)).then_some((lon, lat))
}

/// An angle in degrees. Milestone keeps fractions of a whole turn (6.19); a value beyond one turn is taken as degrees.
fn degrees(v: &Value) -> Option<f64> {
    let v = v.as_f64().filter(|v| v.is_finite())?;
    Some(if v.abs() <= 1.0 { v * 360.0 } else { v })
}

/// What a camera covers as the view cone of our maps (`maps.rs` `cone`): none where Milestone has no width or no depth.
/// A whole turn stays 360 (it is a circle, not nothing).
pub(super) fn cone(camera: &Value) -> Option<Value> {
    let round = |v: f64| (v * 10.0).round() / 10.0;
    let range = camera["coverageDepth"].as_f64().filter(|d| d.is_finite() && *d > 0.0)?.min(RANGE_AT_MOST_GEO);
    let angle = degrees(&camera["coverageFieldOfView"])?.abs();
    if angle == 0.0 {
        return None;
    }
    let dir = round(degrees(&camera["coverageDirection"]).unwrap_or(0.0).rem_euclid(360.0)) % 360.0;
    Some(json!({ "dir": dir, "angle": round(angle.clamp(1.0, 360.0)), "range": round(range).max(0.1) }))
}

/// `GET /api/viewitems/smartmap/cameras`: the cameras Milestone has a place for, those that are off too (`enabled`), as items of a geographic map
/// (`x` the longitude, `y` the latitude, `cone` or null).
pub async fn cameras(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "smart map read", READ_A_MINUTE)?;
    let (all, seen) = tokio::join!(me.client.cameras_all(), me.sees(&app, false));
    let mut items: Vec<Value> = all?
        .iter()
        .filter_map(|c| {
            let id = c["id"].as_str()?.to_lowercase();
            if !may(&seen, &id, |s| &s.cameras) {
                return None;
            }
            let (x, y) = place(c["gisPoint"].as_str()?)?;
            Some(json!({ "id": id, "name": c["name"].as_str().or(c["displayName"].as_str()).unwrap_or(""), "enabled": c["enabled"].as_bool().unwrap_or(false), "x": x, "y": y, "cone": cone(c) }))
        })
        .collect();
    items.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    Ok(Json(json!({ "items": items })))
}

/// `GET /api/viewing/smartmap`: what a cell of Smart Map in an XProtect view (`viewing.rs` `is_smart_map`) draws, as a geographic map of
/// ours to show (`maps::seen_one`): the enabled cameras the user may see where Milestone places them, with their cone, and the locations
/// of Smart Map as its saved positions. Read with the user's own login; the locations are left out, and `left` stays 0, where
/// Milestone does not give them in a few seconds. The ground is the active tile server of our maps, not that of a Smart Client profile.
pub async fn view_cell(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "smart map shown", READ_A_MINUTE)?;
    let wait = std::time::Duration::from_secs(5);
    let (all, seen, places) = tokio::join!(me.client.cameras_all(), me.sees(&app, false), tokio::time::timeout(wait, locations(&me)));
    let mut cameras: Vec<Value> = all?
        .iter()
        .filter(|c| c["enabled"].as_bool().unwrap_or(false))
        .filter_map(|c| {
            let id = c["id"].as_str()?.to_lowercase();
            if !may(&seen, &id, |s| &s.cameras) {
                return None;
            }
            let (x, y) = place(c["gisPoint"].as_str()?)?;
            let mut item = json!({ "id": id, "camera": id, "kind": "default", "x": x, "y": y });
            if let Some(cone) = cone(c) {
                item["cone"] = cone;
            }
            Some(item)
        })
        .collect();
    cameras.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let (places, left) = match places {
        Ok(Ok(read)) => read,
        Ok(Err(e)) => {
            crate::warn!("the Smart Map locations could not be read for a view {}", crate::log::kv("said", &e.message));
            (vec![], 0)
        }
        Err(_) => (vec![], 0),
    };
    Ok(Json(json!({ "id": "smartmap", "name": "Smart Map", "kind": "geo", "picture": null, "drawing": null, "left": left, "items": { "cameras": cameras, "places": places } })))
}

/// The other devices that have a place in Milestone as cameras have: the kind of item on our maps, which is the name of Milestone's list.
pub(super) const PLACED: [&str; 4] = ["microphones", "speakers", "inputEvents", "outputs"];

/// Where the devices of these kinds (of `PLACED`) stand, by their id, as the user's own login reads them. All lists or none.
pub(super) async fn standing(me: &Me, kinds: &[&'static str]) -> Result<Vec<(&'static str, String, (f64, f64))>, MsError> {
    let read = futures::future::try_join_all(kinds.iter().map(|k| async move { me.client.call(Method::GET, &format!("{k}?disabled"), None).await.map(|all| (*k, all)) })).await?;
    let mut found = vec![];
    for (kind, all) in &read {
        for d in all["array"].as_array().into_iter().flatten() {
            if let (Some(id), Some(at)) = (d["id"].as_str(), d["gisPoint"].as_str().and_then(place)) {
                found.push((*kind, id.to_lowercase(), at));
            }
        }
    }
    Ok(found)
}

/// `GET /api/viewitems/smartmap/devices`: the microphones, speakers, inputs and outputs Milestone has a place for.
pub async fn devices(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "smart map read", READ_A_MINUTE)?;
    let (all, seen) = tokio::join!(standing(&me, &PLACED), me.sees(&app, false));
    let items: Vec<Value> = all?
        .into_iter()
        .filter(|(kind, id, _)| match *kind {
            "inputEvents" => may(&seen, id, |s| &s.inputs),
            "outputs" => may(&seen, id, |s| &s.outputs),
            _ => true,
        })
        .map(|(kind, id, (x, y))| json!({ "type": kind, "id": id, "x": x, "y": y }))
        .collect();
    Ok(Json(json!({ "items": items })))
}

/// The scale 1 : N of a map at zoom 0: 512 pixels of 1/96 inch for the circumference of the earth, as Web Mercator has it at the
/// equator. Milestone says of `scale` that 2 million show about 300 km, which is this scale on a screen of 570 pixels (6.19).
const SCALE_AT_ZERO: f64 = 295_828_763.795_777;
/// More locations than this are left out, and the page says how many.
pub(super) const LOCATIONS_AT_MOST: usize = 5000;
/// Locations made, changed and deleted by one user in a minute: a save of a map writes each by itself.
const LOCATIONS_A_MINUTE: u32 = 600;
const LOCATION: &str = "This Smart Map location";

/// [M] 2026 R2: a location that is gone is answered with 400 "ItemNotFound", not with 404.
fn no_location(e: MsError) -> super::ApiError {
    if e.status == Some(404) || (e.status == Some(400) && e.message.contains("ItemNotFound")) { not_found(LOCATION) } else { refused(e) }
}

/// The zoom of our maps for a scale of Smart Map, to two digits, as the editor keeps a zoom.
fn zoom_of(scale: f64) -> Option<f64> {
    (scale.is_finite() && scale > 0.0).then(|| ((SCALE_AT_ZERO / scale).log2().clamp(0.0, ZOOM_AT_MOST) * 100.0).round() / 100.0)
}

fn scale_of(zoom: f64) -> f64 {
    SCALE_AT_ZERO / zoom.exp2()
}

/// The locations as saved positions of a geographic map, by name, marked `shared`, and how many were left out. One without a
/// place our maps hold is left out without a word: it could not be shown.
fn locations_of(all: &[Value]) -> (Vec<Value>, usize) {
    let six = |v: f64| (v * 1e6).round() / 1e6; // as the editor keeps a place
    let mut items: Vec<Value> = all
        .iter()
        .filter_map(|l| {
            let (x, y) = (l["positionX"].as_f64()?, l["positionY"].as_f64()?);
            let inside = (-180.0..=180.0).contains(&x) && (-LATITUDE_AT_MOST..=LATITUDE_AT_MOST).contains(&y);
            let name = l["name"].as_str().or(l["displayName"].as_str()).unwrap_or("");
            inside.then_some(json!({ "id": l["id"].as_str()?.to_lowercase(), "name": name, "x": six(x), "y": six(y), "zoom": zoom_of(l["scale"].as_f64()?)?, "shared": true }))
        })
        .collect();
    items.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let left = items.len().saturating_sub(LOCATIONS_AT_MOST);
    items.truncate(LOCATIONS_AT_MOST);
    (items, left)
}

/// The locations of Smart Map as the user's own login reads them (`locations_of`). An answer without a whole list is an error, not
/// a system without locations: what is missing in it was not deleted.
pub(super) async fn locations(me: &Me) -> Result<(Vec<Value>, usize), MsError> {
    let all = me.client.call(Method::GET, "gisMapLocations", None).await?;
    all["array"].as_array().map(|a| locations_of(a)).ok_or_else(|| MsError::new("Milestone did not give the whole list of the Smart Map locations"))
}

/// What a page sends of a location; what it leaves out stays as it is.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskedLocation {
    name: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    zoom: Option<f64>,
}

/// The same in Milestone's words, checked.
fn location_values(asked: &AskedLocation) -> Result<Object<String, Value>, super::ApiError> {
    let mut out = Object::new();
    if asked.name.is_some() {
        out.insert("name".into(), json!(name_of(asked.name.as_deref(), "A saved position", 100)?));
    }
    for (key, value, most, what) in [("positionX", asked.x, 180.0, "longitude"), ("positionY", asked.y, LATITUDE_AT_MOST, "latitude")] {
        if let Some(v) = value {
            if !(-most..=most).contains(&v) {
                return Err(bad(format!("The {what} of a saved position is a number from {} to {most}.", -most)));
            }
            out.insert(key.into(), json!(v));
        }
    }
    if let Some(z) = asked.zoom {
        if !(0.0..=ZOOM_AT_MOST).contains(&z) {
            return Err(bad(format!("The zoom of a saved position is a number from 0 to {ZOOM_AT_MOST}.")));
        }
        out.insert("scale".into(), json!(scale_of(z)));
    }
    Ok(out)
}

/// `POST /api/viewitems/smartmap/locations` `{name, x, y, zoom}`: a new location for everybody who uses Smart Map.
pub async fn create_location(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<AskedLocation>) -> R {
    not_too_often(&me.user, "smart map locations written", LOCATIONS_A_MINUTE)?;
    let values = location_values(&asked)?;
    if values.len() < 4 {
        return Err(bad("A saved position has a name, a place and a zoom."));
    }
    let name = asked.name.as_deref().unwrap_or("").trim().to_string();
    let result = me.client.call(Method::POST, "gisMapLocations", Some(Value::Object(values))).await;
    note(&app, &me.user, "Smart Map location created", &name, &result);
    let made = result.map_err(refused)?;
    let id = made["result"]["id"].as_str().or(made["result"]["path"]["id"].as_str()).or(made["data"]["id"].as_str()).unwrap_or("").to_lowercase();
    if id.is_empty() {
        return Err(super::fail(axum::http::StatusCode::BAD_GATEWAY, "Milestone made the location but did not say its id. Open the map again."));
    }
    Ok(Json(json!({ "ok": true, "id": id })))
}

/// `PUT /api/viewitems/smartmap/locations/{id}`: the values that were changed.
pub async fn change_location(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>, Json(asked): Json<AskedLocation>) -> R {
    not_too_often(&me.user, "smart map locations written", LOCATIONS_A_MINUTE)?;
    let id = devadmin::guid(&id, LOCATION)?;
    let values = location_values(&asked)?;
    let before = me.client.item("gisMapLocations", &id).await.map_err(no_location)?;
    let values: Object<String, Value> = values.into_iter().filter(|(k, v)| before[k] != *v).collect();
    if values.is_empty() {
        return done();
    }
    let what: Vec<String> = values.iter().map(|(k, v)| format!("{k}: {} -> {}", shown(&before[k]), shown(v))).collect();
    let result = me.client.update_item("gisMapLocations", &id, Value::Object(values)).await.map_err(no_location);
    note(&app, &me.user, "Smart Map location changed", &format!("{}: {}", before["name"].as_str().unwrap_or(&id), what.join(", ")), &result);
    result?;
    done()
}

/// `DELETE /api/viewitems/smartmap/locations/{id}`: gone for everybody who uses Smart Map. The page has asked.
pub async fn delete_location(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    not_too_often(&me.user, "smart map locations written", LOCATIONS_A_MINUTE)?;
    let id = devadmin::guid(&id, LOCATION)?;
    let before = me.client.item("gisMapLocations", &id).await.map_err(no_location)?;
    let result = me.client.call(Method::DELETE, &format!("gisMapLocations/{id}"), None).await.map_err(no_location);
    note(&app, &me.user, "Smart Map location deleted", before["name"].as_str().unwrap_or(&id), &result);
    result?;
    done()
}

/// The tile address of the Smart Map section of a Smart Client profile, as a tile server of ours has it: none when the
/// profile offers no OpenStreetMap or names no server. Smart Client asks a plain address for `{z}/{x}/{y}.png`. The keys
/// of Bing and Google beside it are never read. Whether the address may be used is checked when the entry is saved.
fn tile_address(section: &Value) -> Option<String> {
    if section["gisMapOpenStreetMapGeographicLayer"].as_str() != Some("Available") {
        return None;
    }
    let text = section["gisMapOpenStreetMapAlternativeServer"].as_str()?.trim();
    let url = reqwest::Url::parse(text).ok()?;
    if text.len() > ADDRESS_AT_MOST || text.chars().any(char::is_control) || !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if text.contains("{z}") {
        return Some(text.to_string());
    }
    (url.query().is_none() && url.fragment().is_none()).then(|| format!("{}/{{z}}/{{x}}/{{y}}.png", text.trim_end_matches('/')))
}

/// Each tile server once, with the names of the profiles that use it.
fn servers_of(profiles: &[Value]) -> Vec<Value> {
    let mut found: Vec<(String, Vec<String>)> = vec![];
    for p in profiles {
        let Some(url) = tile_address(&p["clientProfileGisMap"]) else { continue };
        let name = p["name"].as_str().or(p["displayName"].as_str()).unwrap_or("").trim().to_string();
        if let Some((_, names)) = found.iter_mut().find(|(u, _)| *u == url) {
            names.push(name);
        } else if found.len() < SERVERS_AT_MOST {
            found.push((url, vec![name]));
        }
    }
    found.into_iter().map(|(url, profiles)| json!({ "url": url, "profiles": profiles })).collect()
}

/// `GET /api/viewitems/smartmap/servers`: the tile servers of the Smart Client profiles.
pub async fn servers(Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "smart map read", READ_A_MINUTE)?;
    let all = me.client.call(Method::GET, "clientProfiles", None).await?;
    Ok(Json(json!({ "items": servers_of(all["array"].as_array().map(Vec::as_slice).unwrap_or_default()) })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_server_is_one_a_profile_offers_and_its_address_gets_the_places_of_a_tile() {
        let gis = |layer: &str, server: &str| json!({ "gisMapOpenStreetMapGeographicLayer": layer, "gisMapOpenStreetMapAlternativeServer": server, "gisMapBingMapKey": "Bing-Secret-1" });
        let of = |server: &str| tile_address(&gis("Available", server));
        assert_eq!(of(" https://tiles.vms.example ").as_deref(), Some("https://tiles.vms.example/{z}/{x}/{y}.png"));
        assert_eq!(of("https://tiles.vms.example/osm/").as_deref(), Some("https://tiles.vms.example/osm/{z}/{x}/{y}.png"));
        assert_eq!(of("https://tiles.vms.example/{z}/{x}/{y}.jpg").as_deref(), Some("https://tiles.vms.example/{z}/{x}/{y}.jpg"));
        assert_eq!(tile_address(&gis("Unavailable", "https://tiles.vms.example/")), None);
        for none in ["", "tiles", "javascript:alert(1)", "https://user:pw@tiles.vms.example/", "https://tiles.vms.example/?key=1"] {
            assert_eq!(of(none), None, "{none}");
        }
        assert_eq!(tile_address(&Value::Null), None);
        let profile = |name: &str, server: &str| json!({ "name": name, "clientProfileGisMap": gis("Available", server) });
        let all = servers_of(&[profile("Default", "https://one.vms.example/"), profile("Night", "https://two.vms.example"), profile("Guards", "https://one.vms.example"), profile("None", "")]);
        assert_eq!(all, [json!({ "url": "https://one.vms.example/{z}/{x}/{y}.png", "profiles": ["Default", "Guards"] }), json!({ "url": "https://two.vms.example/{z}/{x}/{y}.png", "profiles": ["Night"] })]);
    }

    #[test]
    fn a_location_is_a_saved_position_with_the_zoom_of_its_scale_and_too_many_are_counted() {
        for zoom in [0.0, 1.5, 12.34, 17.0, 22.0, 24.0] {
            assert_eq!(zoom_of(scale_of(zoom)), Some(zoom));
        }
        // Milestone's own words: 2 million show about 300 km (here on 570 pixels of the equator), 2000 a city block.
        let kilometres = |scale: f64| 570.0 * 78.271_516_96 / zoom_of(scale).unwrap().exp2();
        assert!((290.0..310.0).contains(&kilometres(2e6)) && (0.28..0.32).contains(&kilometres(2000.0)));
        assert_eq!((zoom_of(0.0), zoom_of(-1.0), zoom_of(f64::NAN), zoom_of(1e12)), (None, None, None, Some(0.0)));
        let one = |i: usize| json!({ "id": format!("{i:036X}"), "name": format!("Place {i}"), "positionX": 16.12345678, "positionY": 48.5, "scale": scale_of(12.0), "color": "#FFFF5611" });
        let (items, left) = locations_of(&(0..LOCATIONS_AT_MOST + 1).rev().map(one).collect::<Vec<_>>());
        assert_eq!((items.len(), left), (LOCATIONS_AT_MOST, 1));
        assert_eq!(items[2], json!({ "id": format!("{:036x}", 2), "name": "Place 2", "x": 16.123457, "y": 48.5, "zoom": 12.0, "shared": true }));
        assert_eq!(locations_of(&[json!({ "id": "a", "name": "Pole", "positionX": 0, "positionY": 89, "scale": 1 }), json!({ "id": "b" })]), (vec![], 0));
        let asked = |v: Value| serde_json::from_value::<AskedLocation>(v).map_err(|_| ()).and_then(|a| location_values(&a).map_err(|_| ()));
        assert_eq!(asked(json!({ "name": " A ", "x": 1, "y": 2, "zoom": 0 })).unwrap().len(), 4);
        for wrong in [json!({ "name": "" }), json!({ "name": "a\nb" }), json!({ "x": 181 }), json!({ "y": 86 }), json!({ "zoom": 25 }), json!({ "color": "#FF000000" })] {
            assert!(asked(wrong.clone()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn coverage_is_turned_from_turns_into_a_view_cone_and_a_point_into_its_place() {
        let of = |dir: Value, fov: Value, depth: Value| cone(&json!({ "coverageDirection": dir, "coverageFieldOfView": fov, "coverageDepth": depth }));
        assert_eq!(of(json!(0.25), json!(0.3), json!(120.0)), Some(json!({ "dir": 90.0, "angle": 108.0, "range": 120.0 })));
        // 2026 R2 keeps negative turns too (6.19).
        assert_eq!(of(json!(-0.75), json!(0.25), json!(50)), Some(json!({ "dir": 90.0, "angle": 90.0, "range": 50.0 })));
        assert_eq!(of(json!(1.0), json!(1.0), json!(50)), Some(json!({ "dir": 0.0, "angle": 360.0, "range": 50.0 })), "all around is a circle, not nothing");
        assert_eq!(of(json!(0.99999), json!(0.001), json!(1e9)), Some(json!({ "dir": 0.0, "angle": 1.0, "range": 10_000.0 })), "inside what a map takes");
        for (fov, depth) in [(json!(0), json!(50)), (json!(0.2), json!(0)), (Value::Null, json!(50)), (json!(0.2), Value::Null), (json!(0.2), json!(-5))] {
            assert_eq!(of(json!(0.1), fov.clone(), depth.clone()), None, "{fov} {depth}");
        }
        assert_eq!(place("POINT (-73.98 40.75 0)"), Some((-73.98, 40.75)));
        assert_eq!(place("POINT (12.5 55.7)"), Some((12.5, 55.7)));
        for none in ["POINT EMPTY", "POINT (0 0 0)", "POINT (200 10)", "POINT (10 89)", "POINT (1)", "here", ""] {
            assert_eq!(place(none), None, "{none}");
        }
    }
}
