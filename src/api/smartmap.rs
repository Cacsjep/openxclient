//! What Milestone's Smart Map holds that our own maps take over (6.19): where the cameras stand with what they cover
//! (`viewitems/smartmap/cameras`: the editor of a geographic map puts a camera where Milestone has it), and the
//! OpenStreetMap tile servers the Smart Client profiles name (`viewitems/smartmap/servers`, to start a tile server
//! from). Administrators only, read with their own login when asked. A place and a view cone go back to Milestone as a
//! change of the camera (`PUT /api/cameras/{id}`, `gisPoint` and `coverage…`), not from here.

use axum::extract::State;
use axum::http::Method;
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::maps::{LATITUDE_AT_MOST, RANGE_AT_MOST_GEO};
use super::viewing::may;
use super::{not_too_often, App, Me, R};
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

/// The other devices that have a place in Milestone as cameras have: the kind of item on our maps, which is the name of Milestone's list.
pub(super) const PLACED: [&str; 4] = ["microphones", "speakers", "inputEvents", "outputs"];

/// Where the devices of these kinds (of `PLACED`) stand, by their id, as the user's own login reads them. All lists or none.
pub(super) async fn standing(me: &Me, kinds: &[&'static str]) -> Result<Vec<(&'static str, String, (f64, f64))>, crate::milestone::MsError> {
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
