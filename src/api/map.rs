//! The map of the Viewing mode (6.19): the background as the user's Smart Client profile sets it
//! (an OpenStreetMap tile server, or none), where the cameras the user may see stand with what
//! they cover, and the saved locations of Smart Map. Only read; nothing is changed in Milestone.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::http::Method;
use axum::{Extension, Json};
use serde_json::{json, Value};

use super::viewing::may;
use super::{not_too_often, App, Me, R};
use crate::report::natural;

/// The page reads the map when its tab opens and every five minutes while it shows.
const READ_A_MINUTE: u32 = 60;
/// More saved locations than this are left out.
const LOCATIONS_AT_MOST: usize = 500;
/// How long what was read of the profiles and roles is kept.
const KEEP: Duration = Duration::from_secs(300);

/// The map part of one Smart Client profile: the tile server, when one is to be offered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Background {
    pub address: Option<String>,
    pub why: Option<&'static str>,
}

/// What was read of the profiles: each profile's background, the default profile, and the
/// profile of each role. Kept for the whole service by management server, five minutes, and
/// read again when `Conn::changes` moved (a write through the service, a change Milestone
/// announced, another connection). One at a time: another server replaces it.
struct Profiles {
    base: String,
    of: u64,
    at: Instant,
    backgrounds: HashMap<String, Background>,
    /// profile id → its name.
    names: HashMap<String, String>,
    default: Option<String>,
    /// role id → (role name, profile id), ids in small letters.
    roles: HashMap<String, (String, String)>,
}

static KEPT: Mutex<Option<Profiles>> = Mutex::new(None);

pub(crate) const NOT_HTTPS: &str = "The tile server of your Smart Client profile is not an https address, so a browser does not load its tiles.";
pub(crate) const NO_SERVER: &str = "Your Smart Client profile names no tile server.";
pub(crate) const OFF: &str = "Your Smart Client profile does not offer OpenStreetMap.";
pub(crate) const NOT_READ: &str = "Your Smart Client profile could not be read.";

/// The background a `clientProfileGisMap` section offers (measured on 2026 R2, 6.19): OpenStreetMap
/// when it is `Available` and names a server. Only https: the page loads tiles itself, and its
/// content security policy takes https pictures only. The keys of Bing and Google are never read.
pub(crate) fn background_of(section: &Value) -> Background {
    if section["gisMapOpenStreetMapGeographicLayer"].as_str() != Some("Available") {
        return Background { address: None, why: Some(OFF) };
    }
    let text = section["gisMapOpenStreetMapAlternativeServer"].as_str().unwrap_or("").trim();
    if text.is_empty() {
        return Background { address: None, why: Some(NO_SERVER) };
    }
    match reqwest::Url::parse(text) {
        Ok(url) if url.scheme() == "https" && url.host_str().is_some() && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none() => {
            let mut address = url.to_string();
            if !address.ends_with('/') {
                address.push('/');
            }
            Background { address: Some(address), why: None }
        }
        _ => Background { address: None, why: Some(NOT_HTTPS) },
    }
}

/// The profiles and the roles, read with the service account (an operator may not read
/// either; 5.2), or with the user's own login while the service is not connected.
type Read = (HashMap<String, Background>, HashMap<String, String>, Option<String>, HashMap<String, (String, String)>);

async fn profiles(app: &App, me: &Me) -> Option<Read> {
    let of = app.conn.changes();
    let client = app.conn.client().unwrap_or_else(|| me.client.clone());
    let base = client.base().to_string();
    if let Some(p) = KEPT.lock().unwrap().as_ref().filter(|p| p.base == base && p.of == of && p.at.elapsed() <= KEEP) {
        return Some((p.backgrounds.clone(), p.names.clone(), p.default.clone(), p.roles.clone()));
    }
    let (all, roles) = tokio::join!(client.call(Method::GET, "clientProfiles", None), client.call(Method::GET, "roles", None));
    let (all, roles) = match (all, roles) {
        (Ok(all), Ok(roles)) => (all, roles),
        (Err(e), _) | (_, Err(e)) => {
            crate::warn!("the Smart Client profiles could not be read {}", crate::log::kv("said", &e.message));
            return None;
        }
    };
    let mut backgrounds = HashMap::new();
    let mut names = HashMap::new();
    let mut default = None;
    for p in all["array"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(id) = p["id"].as_str().map(str::to_lowercase) else { continue };
        if p["isDefaultProfile"].as_bool() == Some(true) {
            default = Some(id.clone());
        }
        names.insert(id.clone(), p["name"].as_str().or(p["displayName"].as_str()).unwrap_or("").to_string());
        backgrounds.insert(id, background_of(&p["clientProfileGisMap"]));
    }
    let roles: HashMap<String, (String, String)> = roles["array"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| Some((r["id"].as_str()?.to_lowercase(), (r["name"].as_str().unwrap_or("").to_string(), r["clientProfile"]["id"].as_str()?.to_lowercase()))))
        .collect();
    *KEPT.lock().unwrap() = Some(Profiles { base, of, at: Instant::now(), backgrounds: backgrounds.clone(), names: names.clone(), default: default.clone(), roles: roles.clone() });
    Some((backgrounds, names, default, roles))
}

/// The profiles of a user, the first being their own: that of the first of their roles by name which names one Milestone
/// listed, else the default profile. [U] which one Milestone itself gives a user of several roles.
pub(crate) fn profiles_of(mine: &[String], roles: &HashMap<String, (String, String)>, backgrounds: &HashMap<String, Background>, default: Option<&String>) -> Vec<String> {
    let mut named: Vec<&(String, String)> = mine.iter().filter_map(|r| roles.get(r)).filter(|(_, p)| backgrounds.contains_key(p)).collect();
    named.sort_by(|a, b| natural(&a.0, &b.0));
    let mut out: Vec<String> = Vec::new();
    for (_, p) in named {
        if !out.contains(p) {
            out.push(p.clone());
        }
    }
    if out.is_empty() {
        out.extend(default.cloned());
    }
    out
}

/// The layers a user may choose between: the tile server of each profile of their roles, once per
/// address, named by its profile, the user's own profile first.
pub(crate) fn layers_of(profiles: &[String], backgrounds: &HashMap<String, Background>, names: &HashMap<String, String>) -> Vec<Value> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for p in profiles {
        let Some(address) = backgrounds.get(p).and_then(|b| b.address.as_deref()) else { continue };
        if seen.contains(&address) {
            continue;
        }
        seen.push(address);
        out.push(json!({ "name": names.get(p).map(String::as_str).filter(|n| !n.trim().is_empty()).unwrap_or("Smart Client profile"), "address": address }));
    }
    out
}

/// The background of this user's profile, and the layers of all the profiles of their roles.
async fn background(app: &App, me: &Me) -> (Background, Vec<Value>) {
    let Some((backgrounds, names, default, roles)) = profiles(app, me).await else { return (Background { address: None, why: Some(NOT_READ) }, Vec::new()) };
    let all = match app.conn.memberships().await {
        Ok(all) => Ok(all),
        Err(_) => me.memberships(app).await,
    };
    let sid = me.sid().to_uppercase();
    let mine: Vec<String> = all.map(|all| all.into_iter().filter(|m| m.sid == sid).map(|m| m.role_id.to_lowercase()).collect()).unwrap_or_default();
    let theirs = profiles_of(&mine, &roles, &backgrounds, default.as_ref());
    let own = theirs.first().and_then(|p| backgrounds.get(p).cloned()).unwrap_or(Background { address: None, why: Some(NOT_READ) });
    (own, layers_of(&theirs, &backgrounds, &names))
}

/// A coverage angle in degrees from 0 to 360. Milestone keeps fractions of a whole turn (6.19);
/// a value beyond one turn is taken as degrees.
pub(crate) fn degrees(v: &Value) -> Option<f64> {
    let v = v.as_f64().filter(|v| v.is_finite())?;
    let d = if v.abs() <= 1.0 { v * 360.0 } else { v };
    Some(d.rem_euclid(360.0))
}

/// Longitude and latitude of a `gisPoint` ("POINT (lon lat 0)"), none for `POINT EMPTY` or a point off the earth.
pub(crate) fn place(point: &str) -> Option<(f64, f64)> {
    let inner = point.trim().strip_prefix("POINT")?.trim().strip_prefix('(')?.strip_suffix(')')?;
    let mut n = inner.split_whitespace().map(|n| n.parse::<f64>().ok().filter(|n| n.is_finite()));
    let (lon, lat) = (n.next()??, n.next()??);
    ((-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat) && !(lon == 0.0 && lat == 0.0)).then_some((lon, lat))
}

/// `GET /api/viewing/map`: `{background: {address} | {why}, layers: [{name, address}], cameras: [{id, name, lon, lat, direction, fov, depth, live}], locations: [{name, lon, lat, scale}]}`.
/// Cameras with the user's own login (Milestone lists what they may read), only the enabled ones
/// `Me::sees` lets them see; the locations with the user's own login too, none when Milestone refuses.
pub async fn map(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "map read", READ_A_MINUTE)?;
    let (all, places, seen, back) = tokio::join!(me.client.cameras_all(), me.client.call(Method::GET, "gisMapLocations", None), me.sees(&app, false), background(&app, &me));
    let (back, layers) = back;
    let mut cameras: Vec<Value> = all?
        .iter()
        .filter(|c| c["enabled"].as_bool().unwrap_or(false))
        .filter_map(|c| {
            let id = c["id"].as_str()?.to_lowercase();
            if !may(&seen, &id, |s| &s.cameras) {
                return None;
            }
            let (lon, lat) = place(c["gisPoint"].as_str()?)?;
            let depth = c["coverageDepth"].as_f64().filter(|d| d.is_finite() && *d > 0.0);
            Some(json!({ "id": id, "name": c["name"].as_str().or(c["displayName"].as_str()).unwrap_or(""), "lon": lon, "lat": lat,
                "direction": degrees(&c["coverageDirection"]), "fov": degrees(&c["coverageFieldOfView"]).filter(|f| *f > 0.0), "depth": depth, "live": may(&seen, &id, |s| &s.live) }))
        })
        .collect();
    cameras.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let mut locations: Vec<Value> = places
        .ok()
        .and_then(|p| p["array"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|l| {
            let (lon, lat) = (l["positionX"].as_f64()?, l["positionY"].as_f64()?);
            ((-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat)).then(|| json!({ "name": l["name"].as_str().or(l["displayName"].as_str()).unwrap_or(""), "lon": lon, "lat": lat, "scale": l["scale"].as_f64() }))
        })
        .take(LOCATIONS_AT_MOST)
        .collect();
    locations.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let background = match back.address {
        Some(address) => json!({ "address": address }),
        None => json!({ "why": back.why }),
    };
    Ok(Json(json!({ "background": background, "layers": layers, "cameras": cameras, "locations": locations })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_offered_https_tile_server_is_a_background() {
        let gis = |layer: &str, server: &str| json!({ "gisMapOpenStreetMapGeographicLayer": layer, "gisMapOpenStreetMapAlternativeServer": server, "gisMapBingMapKey": "Bing-Secret-1" });
        assert_eq!(background_of(&gis("Available", "https://tiles.vms.example")).address.as_deref(), Some("https://tiles.vms.example/"));
        assert_eq!(background_of(&gis("Available", " https://tiles.vms.example/osm/ ")).address.as_deref(), Some("https://tiles.vms.example/osm/"));
        assert_eq!(background_of(&gis("Unavailable", "https://tiles.vms.example/")).why, Some(OFF));
        assert_eq!(background_of(&gis("Available", "")).why, Some(NO_SERVER));
        for wrong in ["http://tiles.vms.example/", "https://user:pw@tiles.vms.example/", "https://tiles.vms.example/?key=1", "javascript:alert(1)", "tiles"] {
            assert_eq!(background_of(&gis("Available", wrong)), Background { address: None, why: Some(NOT_HTTPS) }, "{wrong}");
        }
        assert_eq!(background_of(&Value::Null).why, Some(OFF));
    }

    #[test]
    fn coverage_is_turned_from_turns_into_degrees_and_a_point_into_its_place() {
        // 2026 R2 keeps fractions of a turn, negative ones too (6.19).
        assert!((degrees(&json!(0.3)).unwrap() - 108.0).abs() < 0.01);
        assert!((degrees(&json!(-0.75)).unwrap() - 90.0).abs() < 0.01);
        assert_eq!(degrees(&json!(90.0)), Some(90.0));
        assert_eq!(degrees(&json!(-90.0)), Some(270.0));
        assert_eq!(degrees(&Value::Null), None);
        assert_eq!(place("POINT (-73.98 40.75 0)"), Some((-73.98, 40.75)));
        assert_eq!(place("POINT (12.5 55.7)"), Some((12.5, 55.7)));
        for none in ["POINT EMPTY", "POINT (0 0 0)", "POINT (200 10)", "POINT (1)", "here", ""] {
            assert_eq!(place(none), None, "{none}");
        }
    }

    #[test]
    fn a_user_gets_the_profile_of_their_first_role_by_name_else_the_default_and_the_layers_of_all_their_roles() {
        let b = |a: &str| Background { address: Some(a.into()), why: None };
        let backgrounds = HashMap::from([("p1".to_string(), b("https://one.vms.example/")), ("p2".to_string(), b("https://two.vms.example/")), ("pd".to_string(), b("https://default.vms.example/"))]);
        let roles = HashMap::from([("r-night".to_string(), ("Night".to_string(), "p2".to_string())), ("r-day".to_string(), ("Day".to_string(), "p1".to_string())), ("r-gone".to_string(), ("Alpha".to_string(), "gone".to_string()))]);
        let pd = "pd".to_string();
        let profile_of = |mine: &[String], roles: &HashMap<String, (String, String)>, backgrounds: &HashMap<String, Background>, default: Option<&String>| profiles_of(mine, roles, backgrounds, default).into_iter().next();
        assert_eq!(profile_of(&["r-night".into(), "r-day".into(), "r-gone".into()], &roles, &backgrounds, Some(&pd)).as_deref(), Some("p1"));
        assert_eq!(profile_of(&["r-night".into()], &roles, &backgrounds, Some(&pd)).as_deref(), Some("p2"));
        assert_eq!(profile_of(&[], &roles, &backgrounds, Some(&pd)).as_deref(), Some("pd"));
        assert_eq!(profile_of(&["r-gone".into()], &roles, &backgrounds, None), None);
        // The layers: each profile of the user's roles once per address, the user's own first; one without a server is left out.
        let mut backgrounds = backgrounds;
        backgrounds.insert("p3".into(), Background { address: None, why: Some(OFF) });
        backgrounds.insert("p4".into(), b("https://one.vms.example/"));
        let roles = HashMap::from([("r-day".to_string(), ("Day".to_string(), "p1".to_string())), ("r-night".to_string(), ("Night".to_string(), "p2".to_string())), ("r-off".to_string(), ("Off".to_string(), "p3".to_string())), ("r-same".to_string(), ("Same".to_string(), "p4".to_string()))]);
        let names = HashMap::from([("p1".to_string(), "Day profile".to_string()), ("p2".to_string(), "Night profile".to_string()), ("p4".to_string(), "Copy".to_string())]);
        let theirs = profiles_of(&["r-same".into(), "r-night".into(), "r-off".into(), "r-day".into()], &roles, &backgrounds, Some(&pd));
        assert_eq!(theirs, ["p1", "p2", "p3", "p4"]);
        assert_eq!(layers_of(&theirs, &backgrounds, &names), vec![json!({ "name": "Day profile", "address": "https://one.vms.example/" }), json!({ "name": "Night profile", "address": "https://two.vms.example/" })]);
    }
}
