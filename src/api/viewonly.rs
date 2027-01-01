//! The viewing-only sign-in: who may sign in to Milestone but not read its configuration (no "Read" under
//! Management Server) gets the Viewing mode and nothing else. This module says what that is: a list of
//! routes, asked by the guard for every request of such a session. What does not stand here is refused, so a
//! new route is closed to them until somebody writes it down on purpose.

use axum::http::Method;
use serde_json::{json, Value};

pub(crate) const VIEWING_ONLY: &str = "You are signed in for viewing only: your Milestone account may not read the configuration.";

/// Methods and address, as `routes()` writes it. Everything here goes with the user's own login or is
/// filtered by what they may see (5.2).
const OPEN: &[(&str, &str)] = &[
    ("GET", "/api/status"),
    ("GET", "/api/status/system"), // cut to `system_for_viewing`
    ("GET", "/api/status/devices"),
    ("GET", "/api/status/devices/{id}"),
    ("GET", "/api/status/io"),
    ("POST", "/api/tour/shown"),
    ("POST", "/api/privacy/approve"),
    // Cameras, views, dashboards, alarm views, overlays and maps.
    ("GET", "/api/viewing/cameras"),
    ("GET", "/api/viewing/xprotect"),
    ("PUT DELETE", "/api/viewing/xprotect/groups/{id}"),
    ("POST", "/api/viewing/xprotect/groups/{id}/groups"),
    ("POST", "/api/viewing/xprotect/groups/{id}/views"),
    ("PUT DELETE", "/api/viewing/xprotect/views/{id}"),
    ("POST", "/api/viewing/xprotect/views/{id}/move"),
    ("GET", "/api/viewing/alarmviews"),
    ("GET", "/api/viewing/overlays"),
    ("GET", "/api/viewing/overlays/history"),
    ("GET", "/api/viewing/dashboards"),
    ("GET", "/api/viewing/dashboards/{id}"),
    ("GET", "/api/viewing/dashboards/{id}/points"),
    ("GET", "/api/viewing/dashboards/{id}/history"),
    ("GET", "/api/viewing/dashboards/{id}/statistics/{part}"),
    ("GET", "/api/viewing/maps"),
    ("GET", "/api/viewing/maps/{id}"),
    ("GET", "/api/viewing/maps/{id}/points"),
    ("GET", "/api/viewing/maps/{id}/tracks"),
    ("GET", "/api/viewing/maps/{id}/picture"),
    ("GET", "/api/viewing/maptiles/{server}/{z}/{x}/{y}"),
    ("GET", "/api/viewing/mapassets/{server}/{*asset}"),
    ("GET", "/api/viewing/mapbase"),
    ("GET", "/api/viewing/mapsearch"),
    ("GET", "/api/viewing/smartmap"),
    ("POST", "/api/viewing/snapshot"),
    ("GET", "/api/viewing/objecttools"),
    ("GET", "/api/viewing/objecttools/model"),
    ("GET", "/api/wall"),
    // Forums: by the roles each forum names; a link says only what the user may open.
    ("GET", "/api/viewing/forums"),
    ("GET POST", "/api/viewing/forums/threads"),
    ("GET PUT DELETE", "/api/viewing/forums/threads/{id}"),
    ("POST", "/api/viewing/forums/threads/{id}/posts"),
    ("POST", "/api/viewing/forums/threads/{id}/follow"),
    ("GET PUT DELETE", "/api/viewing/forums/posts/{id}"),
    ("POST", "/api/viewing/forums/posts/{id}/tick"),
    ("POST", "/api/viewing/forums/pictures"),
    ("GET", "/api/viewing/forums/pictures/{id}"),
    ("POST", "/api/viewing/forums/seen"),
    ("GET", "/api/viewing/forums/people"),
    ("GET", "/api/viewing/forums/things"),
    ("GET", "/api/viewing/forums/about"),
    ("GET", "/api/viewing/forums/notes"),
    ("POST", "/api/viewing/forums/notes/read"),
    ("GET", "/api/viewing/forums/live"),
    // The buttons of dashboards and maps.
    ("POST", "/api/devices/outputs/{id}/switch"),
    ("POST", "/api/events/userevents/{id}/trigger"),
    // Pictures and sound, live and recorded.
    ("GET", "/api/live/{camera}"),
    ("GET", "/api/viewing/sound"),
    ("GET", "/api/sound/{camera}"),
    ("GET", "/api/speak/{camera}"),
    ("GET", "/api/viewing/recording"),
    ("POST", "/api/cameras/{id}/recording"),
    ("GET", "/api/archive"),
    ("GET", "/api/archive/objects"),
    ("GET", "/api/archive/sequence"),
    ("GET", "/api/archive/timelines"),
    ("GET", "/api/archive/lapse"),
    ("GET", "/api/archive/search"),
    ("GET", "/api/archive/boxes"),
    ("GET", "/api/archive/search/check"),
    ("GET", "/api/archive/search/picture"),
    ("GET POST", "/api/cameras/{id}/retrieve"),
    ("GET POST", "/api/bookmarks"),
    ("GET", "/api/bookmarks/beside"),
    ("GET PUT DELETE", "/api/bookmarks/{id}"),
    ("GET POST", "/api/locks"),
    ("PUT DELETE", "/api/locks/{id}"),
    ("GET POST", "/api/exports"),
    ("DELETE", "/api/exports/{id}"),
    ("GET", "/api/exports/{id}/file"),
    ("GET", "/api/exports/{id}/video"),
    ("GET", "/api/alarms"),
    ("GET", "/api/alarms/changes"),
    ("POST", "/api/alarms/act"),
    ("GET", "/api/alarms/people"),
    ("GET", "/api/alarms/stats"),
    ("GET", "/api/alarms/stats/csv"),
    ("GET", "/api/alarms/stats/pdf"),
    ("GET", "/api/alarms/{id}"),
    // Moving a camera.
    ("GET", "/api/ptz/{camera}"),
    ("GET", "/api/ptz/{camera}/capabilities"),
    ("GET POST", "/api/patrols/{camera}"),
    ("GET", "/api/patrols/{camera}/running"),
    ("PUT DELETE", "/api/patrols/{camera}/{id}"),
    ("POST", "/api/patrols/{camera}/{id}/start"),
    ("POST", "/api/patrols/{camera}/{id}/stop"),
    ("GET", "/api/patrols/{camera}/{id}/usedby"),
    ("GET POST", "/api/presets/{camera}"),
    ("POST", "/api/presets/{camera}/go"),
    ("GET", "/api/presets/{camera}/position"),
    ("GET", "/api/presets/{camera}/usedby"),
    ("POST", "/api/presets/{camera}/import"),
    ("PUT DELETE", "/api/presets/{camera}/{id}"),
    ("POST", "/api/presets/{camera}/{id}/default"),
    ("GET", "/api/presets/{camera}/{id}/usedby"),
];

/// Whether `path` is an address of `template`: `{id}` stands for one part, `{*rest}` for all that is left.
fn fits(template: &str, path: &str) -> bool {
    let mut parts = path.split('/');
    for asked in template.split('/') {
        match parts.next() {
            Some(_) if asked.starts_with("{*") => return true,
            Some(part) if asked == part || (asked.starts_with('{') && !part.is_empty()) => {}
            _ => return false,
        }
    }
    parts.next().is_none()
}

/// Whether a viewing-only session may ask this. The routes everybody reaches (sign-in, `session`, `clientlog`)
/// never come here.
pub(super) fn open(method: &Method, path: &str) -> bool {
    // The router answers a HEAD with the handler of the GET.
    let method = if *method == Method::HEAD { "GET" } else { method.as_str() };
    OPEN.iter().any(|(methods, template)| methods.split(' ').any(|m| m == method) && fits(template, path))
}

/// `status/system` for the Viewing mode: whether the states of the cameras are known, and how many of those they see have which. The recording servers,
/// their storages and what is wrong with them are the configuration's: Milestone names every one of them even
/// to a user who may see three cameras [M, 2026 R1].
pub(crate) fn system_for_viewing(whole: &Value) -> Value {
    let counts: serde_json::Map<String, Value> = ["cameras", "online", "offline", "unlicensed", "disabled", "unknown", "recording"].iter().map(|k| (k.to_string(), whole["counts"][k].clone())).collect();
    json!({ "at": whole["at"], "ready": whole["ready"], "counts": counts, "sources": { "inventory": { "ok": whole["sources"]["inventory"]["ok"] } } })
}

/// A camera of `status/devices` without the names and the address of what it hangs on.
pub(crate) fn camera_for_viewing(row: &mut Value) {
    for own in ["recorderName", "hardwareName", "address"] {
        row[own] = json!("");
    }
}

/// The list as (method, template), for the test beside the routes.
#[cfg(test)]
pub(super) fn listed() -> Vec<(String, String)> {
    OPEN.iter().flat_map(|(methods, template)| methods.split(' ').map(|m| (m.to_string(), template.to_string()))).collect()
}
