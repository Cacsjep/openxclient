//! The Viewing mode: the cameras a user may look at with their groups, the views of XProtect and
//! their folders (Milestone's view groups: made, saved, moved and deleted in Milestone), recordings
//! (archive.rs), the timeline and PTZ (ptz.rs).
//! Lists are read from Milestone with the login of who is signed in, so they hold what that
//! user may read; what may be done with each camera comes from `Me::sees`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::{bad, conflict, cookie, done, fail, kept, not_found, note, note_refused, ApiError, App, AppState, Me, Who, NO_PLAYBACK, R};
use crate::lapse::{self, MARKS_AT_MOST};
use crate::milestone::Visible;
use crate::models::Grid;
use crate::report::natural;
use crate::xprotect::XProtect;

const VIEW_NAME_AT_MOST: usize = 80;
/// The most cells a layout has (`Grid::check`), and so the most cameras of a view or of one request.
const CELLS_AT_MOST: usize = 64;
/// How often a user asks for a timeline and for the next recording in a minute, at most. The
/// page asks for a timeline when the camera, the zoom or the part in sight changes and every 30 s,
/// and for a recording with a press of a button: it stays far below both.
const TIMELINES_A_MINUTE: u32 = 120;
const SEQUENCES_A_MINUTE: u32 = 60;
/// One time-lapse may ask six timelines of each of its cameras; its dialog asks anew at every change of a choice.
const LAPSES_A_MINUTE: u32 = 30;
/// The page asks which cameras have a microphone once for the cameras it shows anew.
const MICROPHONES_A_MINUTE: u32 = 120;
/// The page asks which of the live cameras it shows are recorded by hand every 15 s and after a press.
const RECORDING_LOOKS_A_MINUTE: u32 = 120;
/// Presses of the record button of one user in a minute: each is a command to a recording server.
const RECORDINGS_A_MINUTE: u32 = 30;
const NO_RECORD_START: &str = "Milestone does not allow you to start a manual recording of this camera";
const NO_RECORD_STOP: &str = "Milestone does not allow you to stop a manual recording of this camera";
/// Recordings are not asked for before 2000-01-01, nor for more than a day ahead of now.
const EARLIEST_MS: i64 = 946_684_800_000;
const AHEAD_MS: i64 = 86_400_000;

pub(crate) const NO_SEQUENCES: &str = "Milestone does not allow you to read the sequences of this camera's recordings";
pub(crate) const EXPORT_NO_LONGER: &str = "Milestone no longer allows you to export the recordings of this camera, so this export cannot be downloaded";

/// What a user may do with a camera. An administrator may all of it.
pub(super) fn may(seen: &Option<Arc<Visible>>, id: &str, of: fn(&Visible) -> &HashSet<String>) -> bool {
    seen.as_ref().is_none_or(|s| of(s).contains(&id.to_lowercase()))
}

/// For a socket with recordings, asked again while it is open: whether every camera that could be played back when it
/// was opened (`then`: all of them for an administrator) still can (`now`). Who was an administrator then and is none
/// any more is asked about every camera.
pub(super) fn still_played(then: &Option<Arc<Visible>>, now: &Option<Arc<Visible>>, ids: &[String]) -> bool {
    now.as_ref().is_none_or(|now| ids.iter().all(|id| !may(then, id, |s| &s.playback) || now.playback.contains(id)))
}

/// Whose recordings a user may look up on the timeline and search for: Playback and Read
/// sequences, as Milestone asks for both.
fn may_look_up(seen: &Option<Arc<Visible>>, id: &str) -> bool {
    may(seen, id, |s| &s.playback) && may(seen, id, |s| &s.sequences)
}

/// The time a view of recordings begins at: a minute ago when none is asked for.
fn begin_time(asked: Option<&str>, now: i64) -> Result<i64, ApiError> {
    let Some(asked) = asked else { return Ok(now - 60_000) };
    asked.trim().parse::<f64>().ok().filter(|t| t.is_finite() && *t >= EARLIEST_MS as f64 && *t <= (now + AHEAD_MS) as f64).map(|t| t as i64).ok_or_else(|| bad("This is not a time recordings can be of"))
}

/// A camera the user may not read, or that Milestone does not have (any more), is "no longer
/// exists". An administrator has no list of cameras here, so Milestone is asked where the camera
/// is (kept for a while by `Live::place`). Anything else that keeps it from saying is told by
/// what follows, not here.
async fn there(app: &App, seen: &Option<Arc<Visible>>, id: &str) -> Result<(), ApiError> {
    if !may(seen, id, |s| &s.cameras) {
        return Err(not_found("This camera"));
    }
    match app.live.place(id).await {
        Err((_, said)) if said == crate::live::NO_SUCH_CAMERA => Err(not_found("This camera")),
        _ => Ok(()),
    }
}

pub(super) fn camera_id(id: &str) -> Result<String, ApiError> {
    Uuid::parse_str(id.trim()).map(|id| id.to_string()).map_err(|_| bad("This is not the id of a camera"))
}

/// A group with the ids of its cameras; groups that hold no camera the user sees are left out.
fn group_out(g: &Value, known: &HashSet<String>) -> Option<Value> {
    let mut inner: Vec<Value> = g["cameraGroups"].as_array().map(|a| a.iter().filter_map(|c| group_out(c, known)).collect()).unwrap_or_default();
    inner.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let mut cameras: Vec<(&str, String)> = g["cameras"].as_array().map(|a| a.iter().filter_map(|c| Some((c["name"].as_str().unwrap_or(""), c["id"].as_str()?.to_lowercase()))).filter(|(_, id)| known.contains(id)).collect()).unwrap_or_default();
    cameras.sort_by(|a, b| natural(a.0, b.0));
    (!inner.is_empty() || !cameras.is_empty()).then(|| json!({ "id": g["id"], "name": g["name"], "groups": inner, "cameras": cameras.into_iter().map(|c| c.1).collect::<Vec<_>>() }))
}

/// `GET /api/viewing/cameras`: the enabled cameras of enabled hardware the user may read, what the user may do
/// with each, and the camera groups of Milestone. Three requests to Milestone; when the hardware cannot be read, a
/// camera of switched-off hardware stays in the list (it says so by its state) rather than none.
pub async fn cameras(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let (all, groups, seen, hardware) = tokio::join!(me.client.cameras_all(), me.client.call(Method::GET, "cameraGroups?includeChildren=cameraGroups,cameras(id,name)", None), me.sees(&app, false), me.client.hardware_all());
    let off: HashSet<String> = hardware.map(|all| all.iter().filter(|h| h["enabled"] == false).filter_map(|h| h["id"].as_str().map(str::to_lowercase)).collect()).unwrap_or_default();
    let mut cameras: Vec<Value> = all?
        .iter()
        .filter(|c| c["enabled"].as_bool().unwrap_or(false))
        .filter(|c| !c["relations"]["parent"]["id"].as_str().is_some_and(|h| off.contains(&h.to_lowercase())))
        .filter_map(|c| {
            let id = c["id"].as_str()?.to_lowercase();
            if !may(&seen, &id, |s| &s.cameras) {
                return None;
            }
            let ptz = c["ptzEnabled"].as_bool().unwrap_or(false);
            Some(json!({ "id": id, "name": c["name"].as_str().or(c["displayName"].as_str()).unwrap_or(""), "ptz": ptz,
                "live": may(&seen, &id, |s| &s.live), "playback": may(&seen, &id, |s| &s.playback), "sequences": may(&seen, &id, |s| &s.sequences), "export": may(&seen, &id, |s| &s.export),
                "move": ptz && may(&seen, &id, |s| &s.ptz), "preset": ptz && may(&seen, &id, |s| &s.preset),
                "record": may(&seen, &id, |s| &s.record_start) }))
        })
        .collect();
    cameras.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let known: HashSet<String> = cameras.iter().filter_map(|c| c["id"].as_str().map(str::to_string)).collect();
    // The groups are an extra: without them there is still the list of all cameras.
    let groups_unread = groups.is_err();
    let mut tree: Vec<Value> = groups.ok().and_then(|g| g["array"].as_array().map(|a| a.iter().filter_map(|g| group_out(g, &known)).collect())).unwrap_or_default();
    tree.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let mut out = json!({ "cameras": cameras, "groups": tree, "limits": { "cells": app.archive.limits.max_cells, "exportMinutes": app.exports.limits.span_ms / 60_000 } });
    // For the search by name: no group is found, which is not that there is none.
    if groups_unread {
        out["groupsUnread"] = json!(true);
    }
    Ok(Json(out))
}

// ---------- the views of XProtect

/// The number of a tag like `<X>250</X>` inside a piece of XML.
fn tag_number(xml: &str, tag: &str) -> f64 {
    xml.split(&format!("<{tag}>")).nth(1).and_then(|rest| rest.split('<').next()).and_then(|n| n.trim().parse().ok()).unwrap_or(0.0)
}

/// The value of an attribute (`cameraid="…"`) inside a piece of XML.
fn attribute<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    xml.split(&format!(" {name}=\"")).nth(1).and_then(|rest| rest.split('"').next())
}

/// The kind of a view item: the class of its `type` without namespace and assembly ("CameraViewItem").
fn item_kind(xml: &str) -> &str {
    attribute(xml, "type").and_then(|t| t.split(',').next()).and_then(|t| t.rsplit('.').next()).unwrap_or("")
}

/// Whether the type of an item, or of the item inside it (a plug-in's cell), names `word`, whatever the case of its letters.
fn of_type(xml: &str, word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    xml.split(" type=\"").skip(1).filter_map(|rest| rest.split('"').next()).any(|t| t.to_ascii_lowercase().contains(&word))
}

/// A cell of Smart Map: an item whose type is one of GisMap.
fn is_smart_map(xml: &str) -> bool {
    of_type(xml, "GisMap")
}

/// A hotspot: the cell shows the camera last chosen in another cell of the view, as the Smart Client has it. [M] 2026 R1 (26.1):
/// `VideoOS.RemoteClient.Plugin.Hotspot.HotspotViewItem`, with a small s (6.19).
fn is_hotspot(xml: &str) -> bool {
    of_type(xml, "Hotspot")
}

/// The camera a view item shows, when it is a camera item.
fn item_camera(xml: &str) -> Option<String> {
    attribute(xml, "cameraid").and_then(|id| Uuid::parse_str(id).ok()).filter(|id| !id.is_nil()).map(|id| id.to_string())
}

/// A view of XProtect as the page shows it: the place of each cell in thousandths of the area,
/// the camera in it when it shows a camera, and the name of what else it shows (a map, a page of
/// a plug-in) as `other`, `map` for a cell of Smart Map and `hotspot` for a hotspot. `modified` is Milestone's time of its last change.
pub(crate) fn xprotect_view(v: &Value) -> Value {
    let places: Vec<Value> = v["layoutViewItems"].as_str().unwrap_or("").split("<ViewItem>").skip(1).map(|item| json!({ "x": tag_number(item, "X"), "y": tag_number(item, "Y"), "w": tag_number(item, "Width"), "h": tag_number(item, "Height") })).collect();
    let mut cells = places;
    for item in v["viewItem"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(cell) = item["viewItemPosition"].as_u64().and_then(|at| cells.get_mut(at as usize)) else { continue };
        let xml = item["viewItemDefinitionXml"].as_str().unwrap_or("");
        match super::dashboards::reference(xml) {
            Some(Some(dashboard)) => { cell["dashboard"] = json!(dashboard); cell["camera"] = Value::Null; continue; }
            // A whole dashboard of an earlier build: shown as gone, kept as it is.
            Some(None) => { cell["dashboardGone"] = json!(true); cell["camera"] = Value::Null; continue; }
            None => {}
        }
        // A map of ours in the cell: the page draws it as in a tab of its own.
        if let Some(map) = super::maps::reference(xml) {
            cell["ownMap"] = json!(map);
            cell["camera"] = Value::Null;
            continue;
        }
        let camera = item_camera(xml);
        if camera.is_none() && !matches!(item_kind(xml), "EmptyViewItem" | "" | "CameraViewItem") {
            cell["other"] = json!(attribute(xml, "displayname").filter(|n| !n.trim().is_empty()).map(unescape).unwrap_or_else(|| item_kind(xml).to_string()));
            // A cell of Smart Map: the page draws it from `viewing/smartmap` (6.19).
            if is_smart_map(xml) { cell["map"] = json!(true); }
            // A hotspot: the page fills it with the camera chosen in another cell, and never writes that into the view.
            if is_hotspot(xml) { cell["hotspot"] = json!(true); }
        }
        cell["camera"] = json!(camera);
    }
    json!({ "id": v["id"].as_str().map(str::to_lowercase), "name": v["name"].as_str().or(v["displayName"].as_str()).unwrap_or(""), "modified": v["lastModified"], "cells": cells })
}

/// A view group as the page shows it, a folder of views. `top`: it is in no other group.
fn xprotect_group(g: &Value, top: bool) -> Option<Value> {
    let mut groups: Vec<Value> = g["viewGroups"].as_array().map(|a| a.iter().filter_map(|inner| xprotect_group(inner, false)).collect()).unwrap_or_default();
    groups.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    let mut views: Vec<Value> = g["views"].as_array().map(|a| a.iter().map(xprotect_view).filter(|v| v["cells"].as_array().is_some_and(|c| !c.is_empty())).collect()).unwrap_or_default();
    views.sort_by(|a, b| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("")));
    // The user's private group is shown as Milestone's clients show it, also while it is empty: a new view goes there.
    // So is a folder inside another one: views and folders are made in it. An empty group at the top (a role's) is left out.
    let private = crate::milestone::is_private_group(g, top);
    (private || !top || !groups.is_empty() || !views.is_empty()).then(|| json!({ "id": g["id"].as_str().map(str::to_lowercase), "name": if private { "Private" } else { g["name"].as_str().or(g["displayName"].as_str()).unwrap_or("") }, "private": private, "top": top, "groups": groups, "views": views }))
}

/// `GET /api/viewing/xprotect`: the view groups of XProtect the user may read, with their
/// views, in one request (two with views in the private group).
pub async fn xprotect(Extension(me): Extension<Me>) -> R {
    let mut node = me.client.call(Method::GET, "viewGroups?includeChildren=viewGroups,views,viewItems", None).await?;
    // Measured on 2026 R2: the list gives the views of the groups inside a top group, never the
    // views directly in a top group (read by its id neither). Those of the user's private group,
    // where a new view may go, are asked for by themselves: one request more.
    for g in node["array"].as_array_mut().into_iter().flatten() {
        if crate::milestone::is_private_group(g, true) {
            let Some(id) = g["id"].as_str().map(str::to_string) else { continue };
            if let Ok(own) = me.client.call(Method::GET, &format!("viewGroups/{id}/views"), None).await {
                g["views"] = own["array"].clone();
            }
        }
    }
    let mut groups: Vec<Value> = node["array"].as_array().map(|a| a.iter().filter_map(|g| xprotect_group(g, true)).collect()).unwrap_or_default();
    // The private group first, as in the Smart Client.
    groups.sort_by(|a, b| b["private"].as_bool().cmp(&a["private"].as_bool()).then_with(|| natural(a["name"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or(""))));
    Ok(Json(json!({ "groups": groups })))
}

// ---------- where a camera is shown

/// How often a user asks where a camera is shown in a minute, at most: it reads every view and every map they see.
const SHOWN_LOOKS_A_MINUTE: u32 = 60;
/// The most views, and the most maps, one answer about a camera names.
const SHOWN_AT_MOST: usize = 200;

/// The views of these folders (as `xprotect` answers them) with a cell that shows the camera, each with its folders.
fn views_with(groups: &Value, path: &str, camera: &str, out: &mut Vec<Value>) {
    for g in groups.as_array().into_iter().flatten() {
        let folder = super::find::below(path, g["name"].as_str().unwrap_or(""));
        for v in g["views"].as_array().into_iter().flatten() {
            if v["cells"].as_array().is_some_and(|cells| cells.iter().any(|c| c["camera"] == camera)) {
                out.push(json!({ "id": v["id"], "name": v["name"], "folder": folder }));
            }
        }
        views_with(&g["groups"], &folder, camera, out);
    }
}

/// `GET /api/viewing/cameras/{id}/shown`: the views of XProtect and the maps that show one camera, of those the user
/// sees. `more` is there when a list was cut.
pub async fn shown(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    super::not_too_often(&me.user, "where a camera is shown", SHOWN_LOOKS_A_MINUTE)?;
    let id = camera_id(&id)?;
    let (all, seen) = tokio::join!(me.client.cameras_all(), me.sees(&app, false));
    let all = all?;
    let camera = all.iter().find(|c| c["id"].as_str().is_some_and(|c| c.eq_ignore_ascii_case(&id))).filter(|_| may(&seen, &id, |s| &s.cameras)).ok_or_else(|| not_found("This camera"))?;
    let (folders, maps) = tokio::join!(xprotect(Extension(me.clone())), super::maps::with_camera(&app, &me, &id));
    let mut views = vec![];
    views_with(&folders?.0["groups"], "", &id, &mut views);
    let text = |v: &Value, key: &str| v[key].as_str().unwrap_or("").to_string();
    views.sort_by(|a, b| natural(&text(a, "name"), &text(b, "name")).then_with(|| natural(&text(a, "folder"), &text(b, "folder"))));
    let mut maps = maps?;
    maps.sort_by(|a, b| natural(&a.1, &b.1));
    let more = views.len() > SHOWN_AT_MOST || maps.len() > SHOWN_AT_MOST;
    views.truncate(SHOWN_AT_MOST);
    let maps: Vec<Value> = maps.into_iter().take(SHOWN_AT_MOST).map(|(id, name, kind)| json!({ "id": id, "name": name, "kind": kind })).collect();
    let name = camera["name"].as_str().or(camera["displayName"].as_str()).unwrap_or("");
    let mut out = json!({ "camera": { "id": id, "name": name }, "views": views, "maps": maps });
    if more {
        out["more"] = json!(true);
    }
    Ok(Json(out))
}

// ---------- changing the views of XProtect
//
// Measured on 2026 R2: a view is `{name, viewLayoutType, layoutCustomId, layoutIcon,
// layoutViewItems, clientId, shortcut, viewItem: [{viewItemDefinitionXml}]}`, the places of its
// cells in thousandths in `layoutViewItems`, one item per place in that order (`viewItemPosition`
// is read only). Milestone does not take another layout in place (the owner's word), so a save
// that changes more than the name makes the view anew in its group and deletes the old one
// after: a failure never loses the view, at worst both are there.

/// How often a user changes views of XProtect and their folders in a minute, at most (new, saved,
/// moved, deleted, renamed).
const XVIEW_CHANGES_A_MINUTE: u32 = 30;
const CUSTOM_LAYOUT: &str = "VideoOS.RemoteClient.Application.Data.ViewLayouts.ViewLayoutCustom, VideoOS.RemoteClient.Application";
const CAMERA_ITEM: &str = "VideoOS.RemoteClient.Application.Data.ContentTypes.CameraContentType.CameraViewItem, VideoOS.RemoteClient.Application";
const EMPTY_ITEM: &str = "VideoOS.RemoteClient.Application.Data.Configuration.EmptyViewItem, VideoOS.RemoteClient.Application";
const HOTSPOT_ITEM: &str = "VideoOS.RemoteClient.Plugin.Hotspot.HotspotViewItem, VideoOS.RemoteClient.Plugin.Hotspot";
const NO_STREAM: &str = "00000000-0000-0000-0000-000000000000";

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The item of a cell that shows a camera, as the Smart Client writes one (measured on 2026 R2).
fn camera_item(id: &str, camera: &str, name: &str, client: &str) -> String {
    let name = crate::recorders::xml_escape(name);
    format!("<viewitem id=\"{id}\" displayname=\"Camera ViewItem\" shortcut=\"\" type=\"{CAMERA_ITEM}\" smartClientId=\"{client}\"><iteminfo cameraid=\"{camera}\" lastknowncameradisplayname=\"{name}\" livestreamid=\"{NO_STREAM}\" maintainimageaspectratio=\"True\" usedefaultdisplaysettings=\"True\" showtitlebar=\"True\" updateonmotiononly=\"False\" soundonmotion=\"0\" soundonevent=\"0\" smartsearchgridwidth=\"0\" smartsearchgridheight=\"0\" smartsearchgridmask=\"\" pointandclickmode=\"0\" usingproperties=\"True\" /><properties><property name=\"cameraid\" value=\"{camera}\" /><property name=\"lastknowncameradisplayname\" value=\"{name}\" /></properties></viewitem>")
}

/// The item of a hotspot, as the Smart Client writes one (6.19, measured on 2026 R2): a camera item of its own type without a camera.
fn hotspot_item(id: &str, client: &str) -> String {
    format!("<viewitem id=\"{id}\" displayname=\"HotspotViewItem\" shortcut=\"\" type=\"{HOTSPOT_ITEM}\" smartClientId=\"{client}\"><iteminfo cameraid=\"{NO_STREAM}\" lastknowncameradisplayname=\"\" livestreamid=\"{NO_STREAM}\" maintainimageaspectratio=\"True\" usedefaultdisplaysettings=\"True\" showtitlebar=\"True\" updateonmotiononly=\"False\" soundonmotion=\"0\" soundonevent=\"0\" smartsearchgridwidth=\"0\" smartsearchgridheight=\"0\" smartsearchgridmask=\"\" pointandclickmode=\"0\" usingproperties=\"True\" /><properties /></viewitem>")
}

fn empty_item(id: &str, client: &str) -> String {
    format!("<viewitem id=\"{id}\" displayname=\"Empty ViewItem\" shortcut=\"\" type=\"{EMPTY_ITEM}\" smartClientId=\"{client}\"><properties /></viewitem>")
}

/// An item of the old view in the new one: as it was, with an id of its own (Milestone takes the
/// id of an item from its XML: both views stand side by side for a moment).
fn kept_item(xml: &str, id: &str) -> String {
    match xml.find(" id=\"").and_then(|at| xml[at + 5..].find('"').map(|len| (at + 5, at + 5 + len))) {
        Some((from, to)) => format!("{}{id}{}", &xml[..from], &xml[to..]),
        None => xml.to_string(),
    }
}

/// The places of the cells of a drawn layout, in thousandths, as `layoutViewItems` has them.
fn layout_xml(grid: &Grid) -> String {
    let at = |n: u32, of: u32| n * 1000 / of;
    let items: String = grid.cells.iter().map(|c| {
        let (x, y) = (at(c.x, grid.cols), at(c.y, grid.rows));
        format!("<ViewItem><Position><X>{x}</X><Y>{y}</Y></Position><Size><Width>{}</Width><Height>{}</Height></Size></ViewItem>", at(c.x + c.w, grid.cols) - x, at(c.y + c.h, grid.rows) - y)
    }).collect();
    format!("<ViewItems>{items}</ViewItems>")
}

/// The icon of a drawn layout, as the Smart Client shows it in its list of layouts: a PNG of
/// 16 × 16 pixels, the cells framed, base 64.
fn layout_icon(grid: &Grid) -> String {
    use base64::Engine;
    use std::io::Write;
    const SIDE: u32 = 16;
    let mut lit = vec![[false; SIDE as usize]; SIDE as usize];
    let edge = |n: u32, of: u32| (n * (SIDE - 1) / of) as usize;
    for c in &grid.cells {
        let (x0, x1, y0, y1) = (edge(c.x, grid.cols), edge(c.x + c.w, grid.cols), edge(c.y, grid.rows), edge(c.y + c.h, grid.rows));
        for x in x0..=x1 {
            lit[y0][x] = true;
            lit[y1][x] = true;
        }
        for row in lit.iter_mut().take(y1 + 1).skip(y0) {
            row[x0] = true;
            row[x1] = true;
        }
    }
    let mut raw = Vec::new();
    for row in &lit {
        raw.push(0u8);
        for &on in row {
            raw.extend_from_slice(if on { &[0x40, 0x40, 0x40, 0xff] } else { &[0, 0, 0, 0] });
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(&raw);
    let data = z.finish().unwrap_or_default();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        png.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(kind);
        crc.update(body);
        png.extend_from_slice(kind);
        png.extend_from_slice(body);
        png.extend_from_slice(&crc.sum().to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend_from_slice(&SIDE.to_be_bytes());
    head.extend_from_slice(&SIDE.to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    base64::engine::general_purpose::STANDARD.encode(png)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XViewAsked {
    name: Option<String>,
    grid: Option<Grid>,
    /// One per cell: a camera's id, null for an empty cell, `{"keep": n}` for what the cell n of
    /// the view showed before (a map, a camera with its settings, one the user may not see), or
    /// `{"dashboard": "<id>"}`, a dashboard the user sees, `{"map": "<id>"}`, a map of ours the user sees, or `{"hotspot": true}`, a new hotspot.
    cells: Option<Vec<Value>>,
    /// Milestone's time of the last change of the view as the page had it: another change since is a conflict.
    seen: Option<String>,
}

/// What a cell is to show.
#[derive(Debug, PartialEq)]
enum Cell {
    Empty,
    Camera(String),
    Keep(usize),
    Dashboard(Uuid),
    Map(Uuid),
    Hotspot,
}

fn cells_asked(cells: Vec<Value>, count: usize, before: usize) -> Result<Vec<Cell>, ApiError> {
    if cells.len() != count {
        return Err(bad(format!("This layout has {count} cells, and {} were sent", cells.len())));
    }
    cells.into_iter().map(|c| match c {
        Value::Null => Ok(Cell::Empty),
        Value::String(id) if id.trim().is_empty() => Ok(Cell::Empty),
        Value::String(id) => camera_id(&id).map(Cell::Camera),
        Value::Object(o) if o.len() == 1 && o.contains_key("dashboard") => o["dashboard"].as_str().and_then(|id| Uuid::parse_str(id.trim()).ok()).map(Cell::Dashboard).ok_or_else(|| bad("A dashboard is named by its id")),
        Value::Object(o) if o.len() == 1 && o.contains_key("map") => o["map"].as_str().and_then(|id| Uuid::parse_str(id.trim()).ok()).map(Cell::Map).ok_or_else(|| bad("A map is named by its id")),
        Value::Object(o) if o.len() == 1 && o.get("hotspot") == Some(&Value::Bool(true)) => Ok(Cell::Hotspot),
        Value::Object(o) => match o.get("keep").and_then(Value::as_u64) {
            Some(n) if (n as usize) < before && o.len() == 1 => Ok(Cell::Keep(n as usize)),
            _ => Err(bad("A cell keeps only what a cell of the view showed before")),
        },
        _ => Err(bad("A cell holds a camera, nothing, or what it showed before")),
    }).collect()
}

fn xview_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > VIEW_NAME_AT_MOST || name.chars().any(char::is_control) {
        return Err(bad(format!("A view needs a name of at most {VIEW_NAME_AT_MOST} characters")));
    }
    Ok(name.to_string())
}

/// The items of the cells, in their order. Cameras must be ones the user may see; their names go
/// into the item, as the Smart Client keeps the last known name of a camera there. Dashboards must
/// and maps of ours must be there and shared with the user (`dashboards::put_in`, `maps::put_in`); the item holds only the id.
async fn items_of(app: &App, me: &Me, cells: &[Cell], before: &[Value], client: &str) -> Result<Vec<Value>, ApiError> {
    let wanted: HashSet<&str> = cells.iter().filter_map(|c| if let Cell::Camera(id) = c { Some(id.as_str()) } else { None }).collect();
    let dashboards: Vec<Uuid> = cells.iter().filter_map(|c| if let Cell::Dashboard(id) = c { Some(*id) } else { None }).collect();
    super::dashboards::put_in(app, me, &dashboards).await?;
    let maps: Vec<Uuid> = cells.iter().filter_map(|c| if let Cell::Map(id) = c { Some(*id) } else { None }).collect();
    super::maps::put_in(app, me, &maps).await?;
    let mut names: HashMap<String, String> = HashMap::new();
    if !wanted.is_empty() {
        let (all, seen) = tokio::join!(me.client.cameras_all(), me.sees(app, false));
        for c in all? {
            let Some(id) = c["id"].as_str().map(str::to_lowercase) else { continue };
            if wanted.contains(id.as_str()) && may(&seen, &id, |s| &s.cameras) {
                names.insert(id, c["name"].as_str().or(c["displayName"].as_str()).unwrap_or("").to_string());
            }
        }
    }
    cells.iter().map(|c| {
        let id = Uuid::new_v4().to_string();
        let xml = match c {
            Cell::Empty => empty_item(&id, client),
            Cell::Camera(camera) => camera_item(&id, camera, names.get(camera).ok_or_else(|| not_found("A camera of this view"))?, client),
            Cell::Dashboard(d) => super::dashboards::item(&id, client, d),
            Cell::Map(m) => super::maps::item(&id, client, m),
            Cell::Hotspot => hotspot_item(&id, client),
            Cell::Keep(n) => before.iter().find(|i| i["viewItemPosition"].as_u64() == Some(*n as u64)).and_then(|i| i["viewItemDefinitionXml"].as_str()).map(|xml| kept_item(xml, &id)).unwrap_or_else(|| empty_item(&id, client)),
        };
        Ok(json!({ "viewItemDefinitionXml": xml }))
    }).collect()
}

/// The names of the other views of a group, to keep two of one name out of it.
async fn names_in(me: &Me, group: &str) -> Result<Vec<(String, String)>, ApiError> {
    let list = me.client.call(Method::GET, &format!("viewGroups/{group}/views"), None).await.map_err(super::gone("This view group"))?;
    Ok(list["array"].as_array().map(|a| a.iter().map(|v| (v["id"].as_str().unwrap_or("").to_lowercase(), v["name"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default())
}

fn named_twice(names: &[(String, String)], name: &str, not: &str) -> Result<(), ApiError> {
    if names.iter().any(|(id, n)| id != not && n.eq_ignore_ascii_case(name)) {
        return Err(conflict(format!("There is a view named “{name}” in this folder already.")));
    }
    Ok(())
}

/// One view read now, by the user's own login.
async fn xview_now(me: &Me, id: &str) -> Result<Value, ApiError> {
    let read = me.client.call(Method::GET, &format!("views/{id}"), None).await.map_err(super::gone("This view"))?;
    Ok(read["data"].clone())
}

/// What a group is called, for Activity: "Private" for the user's own.
async fn group_name(me: &Me, id: &str) -> String {
    match me.client.view_group(id).await {
        Ok(g) if g.private => "Private".into(),
        Ok(g) => g.name,
        Err(_) => id.to_string(),
    }
}

/// Whether a group is the private group of `user`: `[BASIC]\anna` of a basic user, `DOMAIN\anna`
/// of a Windows user, who is signed in under that very name.
fn own_private(g: &crate::milestone::ViewGroup, user: &str) -> bool {
    g.private && if user.contains('\\') { g.name.eq_ignore_ascii_case(user) } else { g.name.split_once("]\\").is_some_and(|(_, who)| who.eq_ignore_ascii_case(user.trim())) }
}

/// Makes a view in a group and reads it back: the view as the page shows it, and its id.
async fn make_xview(me: &Me, group: &str, body: Value) -> Result<(String, Value), ApiError> {
    let name = body["name"].as_str().unwrap_or("").to_string();
    let made = me.client.change_once(Method::POST, &format!("viewGroups/{group}/views"), body).await?;
    let said = made["result"]["id"].as_str().or(made["result"]["relations"]["self"]["id"].as_str()).map(str::to_lowercase);
    // No id in the answer: the view stands all the same, and a group holds one view of a name.
    let id = match said {
        Some(id) => id,
        None => names_in(me, group).await.ok().and_then(|views| views.into_iter().find(|(_, n)| n == &name).map(|(id, _)| id)).filter(|id| !id.is_empty())
            .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, format!("Milestone made the view “{name}” but did not say which one it is, and it was not found in its group")))?,
    };
    let back = xview_now(me, &id).await.map(|v| xprotect_view(&v)).unwrap_or_else(|_| json!({ "id": id }));
    Ok((id, back))
}

/// Deletes a view; Milestone may follow up with a task, which is followed to its end.
async fn drop_xview(app: &App, me: &Me, who: &str, id: &str, name: &str) -> Result<(), ApiError> {
    match me.client.call(Method::DELETE, &format!("views/{id}"), None).await {
        Ok(started) => super::devadmin::follow(&app.store, &me.client, app.conn.client().as_deref(), &started, std::time::Duration::from_secs(60), "Deleting the view", (who, name)).await.map(|_| ()),
        Err(e) if e.status == Some(404) => Err(not_found("This view")),
        Err(e) => Err(e.into()),
    }
}

fn what_it_holds(cells: &[Cell]) -> String {
    let cameras = cells.iter().filter(|c| matches!(c, Cell::Camera(_))).count();
    let kept = cells.iter().filter(|c| matches!(c, Cell::Keep(_))).count();
    let dashboards = cells.iter().filter(|c| matches!(c, Cell::Dashboard(_))).count();
    let hotspots = cells.iter().filter(|c| matches!(c, Cell::Hotspot)).count();
    let maps = cells.iter().filter(|c| matches!(c, Cell::Map(_))).count();
    let some = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    format!("{}, {}{}{}{} put in{}", some(cells.len(), "cell"), some(cameras, "camera"), if dashboards > 0 { format!(" and {}", some(dashboards, "dashboard")) } else { String::new() }, if maps > 0 { format!(" and {}", some(maps, "map")) } else { String::new() }, if hotspots > 0 { format!(" and {}", some(hotspots, "hotspot")) } else { String::new() }, if kept > 0 { format!(", {kept} kept") } else { String::new() })
}

/// `POST /api/viewing/xprotect/groups/{id}/views`: a new view of XProtect in a group. Milestone
/// decides whether the user may write there.
pub async fn create_xview(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(group): Path<String>, Json(ask): Json<XViewAsked>) -> R {
    let group = super::devadmin::guid(group.trim(), "This view group")?;
    let name = xview_name(ask.name.as_deref().unwrap_or(""))?;
    let grid = ask.grid.ok_or_else(|| bad("A view needs a layout"))?;
    grid.check().map_err(bad)?;
    let cells = cells_asked(ask.cells.unwrap_or_else(|| vec![Value::Null; grid.cells.len()]), grid.cells.len(), 0)?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    // As the Smart Client keeps them: in the user's own private group or in a group inside a top
    // group, never directly in a top group (a role's group, or another user's private one).
    let target = me.client.view_group(&group).await.map_err(super::gone("This view group"))?;
    let where_ = if target.private { "Private".to_string() } else { target.name.clone() };
    // A refusal after the group is known is an entry too: somebody tried to make a view there.
    let refused = |e: ApiError| { super::note_refused(&app, &who, "XProtect view created", &format!("{where_} / {name}: {}", what_it_holds(&cells)), &e); e };
    if target.top && !own_private(&target, me.client.milestone_name()) {
        return Err(refused(bad("Views are made in the private group or in a group inside a top group.")));
    }
    named_twice(&names_in(&me, &group).await.map_err(refused)?, &name, "").map_err(refused)?;
    let client = Uuid::new_v4().to_string();
    let items = items_of(&app, &me, &cells, &[], &client).await.map_err(refused)?;
    let body = json!({ "name": name, "shortcut": "", "viewLayoutType": CUSTOM_LAYOUT, "layoutCustomId": Uuid::new_v4().to_string(), "layoutIcon": layout_icon(&grid), "layoutViewItems": layout_xml(&grid), "clientId": client, "viewItem": items });
    let result = make_xview(&me, &group, body).await;
    super::note(&app, &who, "XProtect view created", &format!("{where_} / {name}: {}", what_it_holds(&cells)), &result);
    let (_, view) = result?;
    Ok(Json(json!({ "ok": true, "view": view, "group": group })))
}

/// `PUT /api/viewing/xprotect/views/{id}`: a view of XProtect saved. Only another name is changed
/// in place; another layout or other cells make the view anew under a new id, the old one is
/// deleted after. When that delete fails both are there, and the answer and Activity say so.
pub async fn update_xview(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(ask): Json<XViewAsked>) -> R {
    let id = super::devadmin::guid(id.trim(), "This view")?;
    let name = ask.name.as_deref().map(xview_name).transpose()?;
    if let Some(grid) = &ask.grid {
        grid.check().map_err(bad)?;
        if ask.cells.is_none() {
            return Err(bad("Another layout comes with what its cells show"));
        }
    }
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let old = xview_now(&me, &id).await?;
    let old_name = old["name"].as_str().unwrap_or("").to_string();
    let group = old["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase();
    let where_ = group_name(&me, &group).await;
    let refused = |e: ApiError| { super::note_refused(&app, &who, "XProtect view saved", &format!("{where_} / {old_name}"), &e); e };
    if ask.seen.as_deref().is_some_and(|seen| old["lastModified"].as_str() != Some(seen)) {
        return Err(refused(conflict("This view was changed by somebody else meanwhile. It is shown as it is now; make the change again.")));
    }
    let new_name = name.unwrap_or_else(|| old_name.clone());
    let renamed = new_name != old_name;
    if renamed {
        named_twice(&names_in(&me, &group).await.map_err(refused)?, &new_name, &id).map_err(refused)?;
    }
    let named = if renamed { format!("{where_} / {old_name}: name: \"{old_name}\" -> \"{new_name}\"") } else { format!("{where_} / {old_name}") };
    // Another name alone: changed in place, the view keeps its id.
    let Some(cells) = ask.cells else {
        if !renamed {
            return Ok(Json(json!({ "ok": true, "view": xprotect_view(&old), "group": group })));
        }
        let result = me.client.change_once(Method::PATCH, &format!("views/{id}"), json!({ "name": new_name })).await.map_err(super::gone("This view"));
        super::note(&app, &who, "XProtect view saved", &named, &result);
        result?;
        let now = xview_now(&me, &id).await.map(|v| xprotect_view(&v)).unwrap_or_else(|_| json!({ "id": id, "name": new_name }));
        return Ok(Json(json!({ "ok": true, "view": now, "group": group })));
    };
    let before = old["viewItem"].as_array().cloned().unwrap_or_default();
    let places = old["layoutViewItems"].as_str().unwrap_or("").matches("<ViewItem>").count();
    let count = ask.grid.as_ref().map_or(places, |g| g.cells.len());
    let cells = cells_asked(cells, count, before.len())?;
    let client = Uuid::new_v4().to_string();
    let items = items_of(&app, &me, &cells, &before, &client).await.map_err(refused)?;
    let mut body = json!({ "name": new_name, "shortcut": old["shortcut"].as_str().unwrap_or(""), "clientId": client, "viewItem": items });
    match &ask.grid {
        Some(grid) => {
            body["viewLayoutType"] = json!(CUSTOM_LAYOUT);
            body["layoutCustomId"] = json!(Uuid::new_v4().to_string());
            body["layoutIcon"] = json!(layout_icon(grid));
            body["layoutViewItems"] = json!(layout_xml(grid));
        }
        None => for key in ["viewLayoutType", "layoutCustomId", "layoutIcon", "layoutViewItems"] {
            body[key] = old[key].clone();
        },
    }
    // Measured on 2026 R2: a group does not take a second view of the same name ("View name
    // already exists"). So the new one is made under a name of its time, and given its own once
    // the old one is gone.
    let interim = if new_name.eq_ignore_ascii_case(&old_name) { format!("{new_name} (saving {})", &Uuid::new_v4().simple().to_string()[..8]) } else { new_name.clone() };
    body["name"] = json!(interim);
    let holds = what_it_holds(&cells);
    let (new_id, view) = match make_xview(&me, &group, body).await {
        Ok(made) => made,
        Err(e) => {
            super::note_refused(&app, &who, "XProtect view saved", &format!("{named}: {holds}"), &e);
            return Err(e);
        }
    };
    let follow = rules_follow(&app, &id, &new_id);
    let failed = |e: &ApiError| e.1["error"].as_str().unwrap_or("Milestone gave no reason").trim_end_matches('.').to_string();
    // The new one stands: the old one goes. When it does not, both are there, and that is said.
    if let Err(e) = drop_xview(&app, &me, &who, &id, &old_name).await.or_else(|e| if e.0 == StatusCode::NOT_FOUND { Ok(()) } else { Err(e) }) {
        let why = failed(&e);
        let sentence = format!("The view was made anew as “{interim}”, but the old one could not be deleted: {why}. Both are there now; delete the one that is not wanted.");
        super::note_refused(&app, &who, "XProtect view saved", &format!("{named}: {holds}; made anew as \"{interim}\", but the old view could not be deleted, both are there{follow}"), &e);
        return Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": sentence, "made": { "id": new_id, "name": interim, "group": group }, "view": view })));
    }
    if interim == new_name {
        app.store.audit(&who, "XProtect view saved", &format!("{named}: {holds}; made anew{follow}"), true);
        return Ok(Json(json!({ "ok": true, "view": view, "group": group, "replaced": id })));
    }
    // Its own name again: the old view, which had it, is gone.
    if let Err(e) = me.client.change_once(Method::PATCH, &format!("views/{new_id}"), json!({ "name": new_name })).await.map_err(ApiError::from) {
        let why = failed(&e);
        super::note_refused(&app, &who, "XProtect view saved", &format!("{named}: {holds}; made anew and the old view deleted, but the new one is still called \"{interim}\"{follow}"), &e);
        return Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("The view was made anew and the old one deleted, but the new one could not be given its name back and is called “{interim}”: {why}. Rename it."), "made": { "id": new_id, "name": interim, "group": group }, "view": view })));
    }
    app.store.audit(&who, "XProtect view saved", &format!("{named}: {holds}; made anew{follow}"), true);
    let view = xview_now(&me, &new_id).await.map(|v| xprotect_view(&v)).unwrap_or_else(|_| { let mut v = view; v["name"] = json!(new_name); v });
    Ok(Json(json!({ "ok": true, "view": view, "group": group, "replaced": id })))
}

/// The rules of XRules that show the view `old` show `new` from now on: a view made anew has
/// another id. Said in the Activity entry of the view as "; XRules rule “x” follows it".
fn rules_follow(app: &App, old: &str, new: &str) -> String {
    let followed: Vec<String> = {
        let _editing = app.store.editing();
        app.xrules.follow_view(old, new).into_iter().map(|name| format!("“{name}”")).collect()
    };
    if followed.is_empty() {
        return String::new();
    }
    format!("; XRules {} {} follow{} it", if followed.len() == 1 { "rule" } else { "rules" }, followed.join(", "), if followed.len() == 1 { "s" } else { "" })
}

/// `DELETE /api/viewing/xprotect/views/{id}`: a view of XProtect deleted, by the user's own login.
pub async fn delete_xview(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = super::devadmin::guid(id.trim(), "This view")?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let old = xview_now(&me, &id).await?;
    let name = old["name"].as_str().unwrap_or("").to_string();
    let where_ = group_name(&me, &old["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase()).await;
    let result = drop_xview(&app, &me, &who, &id, &name).await;
    super::note(&app, &who, "XProtect view deleted", &format!("{where_} / {name}"), &result);
    result?;
    done()
}

#[derive(Deserialize)]
pub struct MoveAsked {
    /// The folder (view group) the view goes into.
    group: String,
    /// Milestone's time of the last change of the view as the page had it.
    seen: Option<String>,
}

/// `POST /api/viewing/xprotect/views/{id}/move`: a view of XProtect into another folder. Milestone
/// has no move for a view, so it is made anew there, whole (every cell as it was), and the old one
/// is deleted after; when that delete fails both are there, and the answer and Activity say so.
pub async fn move_xview(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(ask): Json<MoveAsked>) -> R {
    let id = super::devadmin::guid(id.trim(), "This view")?;
    let to = super::devadmin::guid(ask.group.trim(), "This folder")?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let old = xview_now(&me, &id).await?;
    let name = old["name"].as_str().unwrap_or("").to_string();
    let from = old["relations"]["parent"]["id"].as_str().unwrap_or("").to_lowercase();
    let from_name = group_name(&me, &from).await;
    let target = me.client.view_group(&to).await.map_err(super::gone("This folder"))?;
    let to_name = if target.private { "Private".to_string() } else { target.name.clone() };
    let detail = format!("{from_name} / {name} -> {to_name}");
    let refused = |e: ApiError| { super::note_refused(&app, &who, "XProtect view moved", &detail, &e); e };
    if ask.seen.as_deref().is_some_and(|seen| old["lastModified"].as_str() != Some(seen)) {
        return Err(refused(conflict("This view was changed by somebody else meanwhile. It is shown as it is now; make the change again.")));
    }
    if to == from {
        return Err(refused(bad("The view is in this folder already.")));
    }
    if target.top && !own_private(&target, me.client.milestone_name()) {
        return Err(refused(bad("Views are made in the private group or in a group inside a top group.")));
    }
    // A name the folder has already is refused before anything is sent: Milestone takes no second one.
    named_twice(&names_in(&me, &to).await.map_err(refused)?, &name, "").map_err(refused)?;
    let mut before = old["viewItem"].as_array().cloned().unwrap_or_default();
    before.sort_by_key(|i| i["viewItemPosition"].as_u64().unwrap_or(u64::MAX));
    let items: Vec<Value> = before.iter().map(|i| json!({ "viewItemDefinitionXml": kept_item(i["viewItemDefinitionXml"].as_str().unwrap_or(""), &Uuid::new_v4().to_string()) })).collect();
    let mut body = json!({ "name": name, "shortcut": old["shortcut"].as_str().unwrap_or(""), "clientId": Uuid::new_v4().to_string(), "viewItem": items });
    for key in ["viewLayoutType", "layoutCustomId", "layoutIcon", "layoutViewItems"] {
        body[key] = old[key].clone();
    }
    let (new_id, view) = make_xview(&me, &to, body).await.map_err(refused)?;
    let follow = rules_follow(&app, &id, &new_id);
    if let Err(e) = drop_xview(&app, &me, &who, &id, &name).await.or_else(|e| if e.0 == StatusCode::NOT_FOUND { Ok(()) } else { Err(e) }) {
        let why = e.1["error"].as_str().unwrap_or("Milestone gave no reason").trim_end_matches('.').to_string();
        super::note_refused(&app, &who, "XProtect view moved", &format!("{detail}; made there, but the old view could not be deleted, both are there{follow}"), &e);
        return Err(ApiError(StatusCode::BAD_GATEWAY, json!({ "error": format!("The view was made in “{to_name}”, but the old one could not be deleted: {why}. Both are there now; delete the one that is not wanted."), "made": { "id": new_id, "name": name, "group": to }, "view": view })));
    }
    app.store.audit(&who, "XProtect view moved", &format!("{detail}{follow}"), true);
    Ok(Json(json!({ "ok": true, "view": view, "group": to, "replaced": id })))
}

// ---------- folders of views: the view groups of XProtect inside others
//
// Not measured on a real system: Milestone's answers to `POST viewGroups/<id>/viewGroups` and to
// `PATCH viewGroups/<id> {name}`. Each is sent once and read back.

#[derive(Deserialize)]
pub struct FolderAsked {
    name: Option<String>,
}

fn folder_name(name: Option<&str>) -> Result<String, ApiError> {
    let name = name.unwrap_or("").trim();
    if name.is_empty() || name.chars().count() > VIEW_NAME_AT_MOST || name.chars().any(char::is_control) {
        return Err(bad(format!("A folder needs a name of at most {VIEW_NAME_AT_MOST} characters.")));
    }
    Ok(name.to_string())
}

/// A folder as Activity names it: "Private" for the user's own group.
fn shown_as(g: &crate::milestone::ViewGroup) -> String {
    if g.private { "Private".into() } else { g.name.clone() }
}

fn named_twice_here(parent: &crate::milestone::ViewGroup, name: &str, not: &str) -> Result<(), ApiError> {
    if parent.inner.iter().any(|(id, n)| id != not && n.eq_ignore_ascii_case(name)) {
        return Err(conflict(format!("There is a folder named “{name}” here already.")));
    }
    Ok(())
}

/// `POST /api/viewing/xprotect/groups/{id}/groups`: a new folder in a folder, by the user's own login.
/// Anywhere the user may write but in the private group of somebody else: a folder directly in a group at the top is where
/// the Smart Client keeps its views (only a view directly there is refused, as Milestone lists none such).
pub async fn create_folder(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(parent): Path<String>, Json(ask): Json<FolderAsked>) -> R {
    let parent = super::devadmin::guid(parent.trim(), "This folder")?;
    let name = folder_name(ask.name.as_deref())?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let target = me.client.view_group(&parent).await.map_err(super::gone("This folder"))?;
    // The private group of somebody else is named by its owner, not as "Private".
    let mine = !target.private || own_private(&target, me.client.milestone_name());
    let detail = format!("{} / {name}", if mine { shown_as(&target) } else { target.name.clone() });
    let refused = |e: ApiError| { super::note_refused(&app, &who, "View group created", &detail, &e); e };
    if !mine {
        return Err(refused(bad("Folders are not made in the private group of somebody else.")));
    }
    named_twice_here(&target, &name, "").map_err(refused)?;
    let result = async {
        let made = me.client.change_once(Method::POST, &format!("viewGroups/{parent}/viewGroups"), json!({ "name": name, "description": "" })).await?;
        let said = made["result"]["id"].as_str().or(made["result"]["relations"]["self"]["id"].as_str()).map(str::to_lowercase);
        // No id in the answer: the folder is looked for by its name in the one it was made in.
        let id = match said {
            Some(id) => id,
            None => me.client.view_group(&parent).await.ok().and_then(|g| g.inner.into_iter().find(|(_, n)| n == &name).map(|(id, _)| id)).filter(|id| !id.is_empty())
                .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, format!("Milestone made the folder “{name}” but did not say which one it is, and it was not found where it was made")))?,
        };
        // Read back: the name Milestone keeps is the one the page shows.
        let back = me.client.view_group(&id).await.map(|g| g.name).unwrap_or_else(|_| name.clone());
        Ok::<_, ApiError>((id, back))
    }.await;
    super::note(&app, &who, "View group created", &detail, &result);
    let (id, kept) = result?;
    Ok(Json(json!({ "ok": true, "group": { "id": id, "name": kept }, "parent": parent })))
}

/// The folder of a request, read now, and how Activity names it: "<the folder it is in> / <name>".
async fn inner_folder(me: &Me, id: &str) -> Result<(crate::milestone::ViewGroup, String), ApiError> {
    let g = me.client.view_group(id).await.map_err(super::gone("This folder"))?;
    if g.id != id {
        return Err(not_found("This folder"));
    }
    let named = if g.top { shown_as(&g) } else { format!("{} / {}", group_name(me, &g.parent).await, g.name) };
    Ok((g, named))
}

/// `PUT /api/viewing/xprotect/groups/{id}` `{name}`: a folder renamed, by the user's own login, and read back.
pub async fn rename_folder(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(ask): Json<FolderAsked>) -> R {
    let id = super::devadmin::guid(id.trim(), "This folder")?;
    let name = folder_name(ask.name.as_deref())?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let (g, named) = inner_folder(&me, &id).await?;
    let detail = format!("{named}: name: \"{}\" -> \"{name}\"", shown_as(&g));
    let refused = |e: ApiError| { super::note_refused(&app, &who, "View group renamed", &detail, &e); e };
    if g.top {
        return Err(refused(conflict("The private group and the groups at the top are not renamed here.")));
    }
    if g.name == name {
        return Ok(Json(json!({ "ok": true, "group": { "id": id, "name": name } })));
    }
    let siblings = me.client.view_group(&g.parent).await.map_err(super::gone("The folder it is in")).map_err(refused)?;
    named_twice_here(&siblings, &name, &id).map_err(refused)?;
    let result = async {
        me.client.change_once(Method::PATCH, &format!("viewGroups/{id}"), json!({ "name": name })).await.map_err(super::gone("This folder"))?;
        let now = me.client.view_group(&id).await.map_err(super::gone("This folder"))?;
        if now.name != name {
            return Err(fail(StatusCode::BAD_GATEWAY, format!("Milestone took the change, but the folder is still called “{}”", now.name)));
        }
        Ok(())
    }.await;
    super::note(&app, &who, "View group renamed", &detail, &result);
    result?;
    Ok(Json(json!({ "ok": true, "group": { "id": id, "name": name } })))
}

/// `DELETE /api/viewing/xprotect/groups/{id}`: an empty folder deleted, by the user's own login.
/// One that holds views or folders is refused with what is in it: that is somebody's work.
pub async fn delete_folder(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = super::devadmin::guid(id.trim(), "This folder")?;
    super::not_too_often(&me.user, "xview changes", XVIEW_CHANGES_A_MINUTE)?;
    let (mut g, detail) = inner_folder(&me, &id).await?;
    let refused = |e: ApiError| { super::note_refused(&app, &who, "View group deleted", &detail, &e); e };
    if g.top {
        return Err(refused(conflict("The private group and the groups at the top are not deleted here.")));
    }
    // The views directly in it are asked for by themselves too: what a reading of the group lists of them is not all measured.
    g.views = g.views.max(names_in(&me, &id).await.map_err(refused)?.len());
    if !g.empty() {
        return Err(refused(conflict(format!("This folder is not empty: it holds {}. Move or delete them first.", holds(&g, "folder")))));
    }
    delete_seen_view_group(&app, &me, &who, &g, &detail).await?;
    done()
}

// ---------- the view groups of XProtect, as far as an administrator tidies them

/// What a view group holds, as a person says it: "2 view groups and 5 views" (`group` is the word
/// of a group: "view group", or "folder" in the Viewing mode).
fn holds(g: &crate::milestone::ViewGroup, group: &str) -> String {
    let some = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    match (g.groups, g.views) {
        (groups, 0) => some(groups, group),
        (0, views) => some(views, "view"),
        (groups, views) => format!("{} and {}", some(groups, group), some(views, "view")),
    }
}

/// `GET /api/viewing/viewgroups`: the view groups at the top level with how many views and
/// groups each holds, for administrators. The private groups of users are not among them.
pub async fn view_groups(Extension(me): Extension<Me>) -> R {
    let mut groups: Vec<crate::milestone::ViewGroup> = me.client.view_groups().await?.into_iter().filter(|g| g.top && !g.private).collect();
    groups.sort_by(|a, b| natural(&a.name, &b.name));
    Ok(Json(json!({ "groups": groups.iter().map(|g| json!({ "id": g.id, "name": g.name, "views": g.views, "groups": g.groups })).collect::<Vec<_>>() })))
}

/// Deletes a view group that was just seen to be empty, and writes it to Activity as `detail`.
async fn delete_seen_view_group(app: &App, me: &Me, who: &str, group: &crate::milestone::ViewGroup, detail: &str) -> Result<(), ApiError> {
    let result = match me.client.delete_view_group(&group.id).await {
        Ok(started) => super::devadmin::follow(&app.store, &me.client, app.conn.client().as_deref(), &started, std::time::Duration::from_secs(60), "Deleting the view group", (who, &group.name)).await.map(|_| ()),
        Err(e) if e.status == Some(404) => Err(not_found("This view group")),
        Err(e) => Err(e.into()),
    };
    super::note(app, who, "View group deleted", detail, &result);
    result
}

/// `DELETE /api/viewing/viewgroups/{id}`: deletes one view group of XProtect, for
/// administrators, and only an empty one at the top level: what holds views is somebody's work.
pub async fn delete_view_group(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let id = super::devadmin::guid(id.trim(), "This view group")?;
    let group = me.client.view_group(&id).await.map_err(super::gone("This view group"))?;
    if group.id != id {
        return Err(not_found("This view group"));
    }
    if !group.top {
        return Err(conflict("This view group is inside another one. Only an empty view group at the top level is deleted here."));
    }
    if group.private {
        return Err(conflict("This is the private view group of a user. It is not deleted here."));
    }
    if !group.empty() {
        return Err(conflict(format!("This view group is not empty: it holds {}. Delete or move them in the Smart Client first.", holds(&group, "view group"))));
    }
    delete_seen_view_group(&app, &me, &who, &group, &group.name).await?;
    done()
}

/// After a role was deleted: the view group Milestone made with it goes too, when it is safe to
/// say which one that is and that nothing is lost. Nothing links the two but the name (measured
/// on 2026 R2), so: exactly one group at the top level with exactly the name of the role, and
/// nothing in it. Gives "deleted", "kept" with the reason as a sentence, or "none".
pub(super) async fn delete_view_group_of(app: &App, me: &Me, who: &str, role: &str) -> (&'static str, Option<String>) {
    let all = match me.client.view_groups().await {
        Ok(all) => all,
        Err(e) => return ("kept", Some(format!("The view groups could not be read, so a view group of this role was not looked for: {}", super::said(&e)))),
    };
    let named: Vec<&crate::milestone::ViewGroup> = all.iter().filter(|g| g.top && !g.private && g.name == role).collect();
    match named.as_slice() {
        [] => ("none", None),
        [one] if !one.empty() => ("kept", Some(format!("The view group “{role}” was kept: it holds {}.", holds(one, "view group")))),
        // The list is a moment old and names the group by its name only: read again by its id
        // right before it goes, and still the same empty group at the top, or it stays.
        [one] => match me.client.view_group(&one.id).await {
            Err(e) if e.status == Some(404) => ("none", None),
            Err(e) => ("kept", Some(format!("The view group “{role}” was kept: it could not be read again before deleting it: {}", super::said(&e)))),
            Ok(now) if now.id != one.id || now.name != role || now.private || !now.top => ("kept", Some(format!("The view group “{role}” was kept: it changed while the role was deleted."))),
            Ok(now) if !now.empty() => ("kept", Some(format!("The view group “{role}” was kept: it has {}.", holds(&now, "view group")))),
            Ok(now) => match delete_seen_view_group(app, me, who, &now, &now.name).await {
                Ok(()) => ("deleted", None),
                Err(e) => ("kept", Some(format!("The view group “{role}” could not be deleted: {}", e.1["error"].as_str().unwrap_or("Milestone gave no reason")))),
            },
        },
        more => ("kept", Some(format!("{} view groups are called “{role}”, so none of them was deleted.", more.len()))),
    }
}

// ---------- recordings

/// The cameras of a request (`id,id`): ids of cameras, and no more of them than a layout has cells.
pub(super) fn cameras_asked(list: &str) -> Result<Vec<String>, ApiError> {
    let ids: Vec<&str> = list.split(',').map(str::trim).filter(|id| !id.is_empty()).take(CELLS_AT_MOST + 1).collect();
    if ids.len() > CELLS_AT_MOST {
        return Err(bad(format!("At most {CELLS_AT_MOST} cameras can be asked for at once")));
    }
    ids.into_iter().map(camera_id).collect()
}

/// `GET /api/archive?cameras=id,id&time=ms`: the WebSocket with the recordings of a view. A
/// camera the user may not play back keeps its cell and says so there.
pub async fn archive(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let time = match begin_time(q.get("time").map(String::as_str), chrono::Utc::now().timestamp_millis()) {
        Ok(time) => time,
        Err(refused) => return refused.into_response(),
    };
    let ids = match cameras_asked(q.get("cameras").map_or("", String::as_str)) {
        Ok(ids) => ids,
        Err(refused) => return refused.into_response(),
    };
    // Who is to give a reason before recordings are opened gives it with the socket (a switch of a
    // user group). Without one no recording is sent: the socket says so, and the page asks.
    let reason = super::reasons::given(q.get("reason").map(String::as_str));
    if reason.is_none() && super::reasons::asked(&app, &me) {
        return crate::archive::refuse_without_reason(who, super::reasons::ARCHIVE_FIRST, &headers, app.secure, ws);
    }
    let seen = me.sees(&app, false).await;
    let cameras: Vec<crate::archive::Asked> = ids.iter().map(|id| crate::archive::Asked { camera: id.clone(), allowed: may(&seen, id, |s| &s.playback), lift: may(&seen, id, |s| &s.lift) }).collect();
    let token = cookie(&headers);
    let own = super::presets::token_of(&me);
    let lift = super::may_lift(&app, &me, token.clone());
    let app_of = app.clone();
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, ids, token, seen) = (app_of.clone(), me.clone(), ids.clone(), token.clone(), seen.clone());
        Box::pin(async move {
            let signed_in = me.still_signed_in(&app, token.as_deref());
            // The view ends when a camera that was shown may no longer be played back.
            signed_in && still_played(&seen, &me.sees(&app, false).await, &ids)
        })
    });
    crate::archive::upgrade(app.archive.clone(), who, own, cameras, time, reason, &headers, app.secure, allowed, lift, ws)
}

/// `GET /api/viewing/sound?cameras=id,id`: which of these cameras have a microphone this user may
/// listen to: the first one Milestone relates to the camera that is enabled and that they may read.
/// And which have a speaker they may talk through: found the same way, of a camera they may watch
/// live, and Milestone allows them to speak.
pub async fn microphones(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    super::not_too_often(&me.user, "microphones", MICROPHONES_A_MINUTE)?;
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let seen = me.sees(&app, false).await;
    let asked = ids.into_iter().filter(|id| may(&seen, id, |s| &s.cameras)).map(|id| {
        let (app, me) = (app.clone(), me.clone());
        let live = may(&seen, &id, |s| &s.live);
        async move {
            let found = app.sounds.microphone(&me.client, &me.user, &id).await;
            let speaker = if live { app.speaks.speaker(&me.client, &me.user, &id).await } else { Ok(None) };
            (id, found, speaker)
        }
    });
    let found: Vec<_> = futures::StreamExt::collect(futures::StreamExt::buffer_unordered(futures::stream::iter(asked), 4)).await;
    let mut out = serde_json::Map::new();
    let mut speakers = vec![];
    for (id, found, speaker) in found {
        match speaker {
            Ok(Some(speaker)) => speakers.push((id.clone(), speaker)),
            Ok(None) => {}
            Err(e) => crate::warn!("the speaker of a camera could not be read camera={id} {}", crate::log::kv("said", &e.message)),
        }
        match found {
            Ok(Some((_, name))) => {
                out.insert(id, json!(name));
            }
            Ok(None) => {}
            Err(e) => crate::warn!("the microphone of a camera could not be read camera={id} {}", crate::log::kv("said", &e.message)),
        }
    }
    // Asked once for all of them. A Milestone that does not answer is no refusal.
    let speakable = if speakers.is_empty() { None } else { me.client.speakable().await.ok().flatten() };
    let speakers: serde_json::Map<String, Value> = speakers.into_iter().filter(|(_, (speaker, _))| speakable.as_ref().is_none_or(|ids| ids.contains(speaker))).map(|(camera, (_, name))| (camera, json!(name))).collect();
    Ok(Json(json!({ "microphones": out, "speakers": speakers })))
}

const NO_SPEAKER: &str = "Milestone does not allow you to speak through the speaker of this camera";

/// `GET /api/speak/{camera}`: the WebSocket over which the page talks through the speaker of a camera
/// (speak.rs). The right to watch the camera live and to speak through the speaker are asked here and
/// again while it runs; it is sent with the user's own token, so the recording server has its say too.
pub async fn speak(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(camera): Path<String>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let id = match camera_id(&camera) {
        Ok(id) => id,
        Err(refused) => return refused.into_response(),
    };
    if !may(&me.sees(&app, false).await, &id, |s| &s.live) {
        return fail(StatusCode::FORBIDDEN, super::NO_LIVE).into_response();
    }
    let speaker = match app.speaks.speaker(&me.client, &me.user, &id).await {
        Ok(Some(speaker)) => speaker,
        Ok(None) => return not_found("A speaker of this camera that you may speak through").into_response(),
        Err(e) => return fail(StatusCode::BAD_GATEWAY, super::said(&e)).into_response(),
    };
    if me.client.may_speak(&speaker.0).await.is_ok_and(|may| !may) {
        return fail(StatusCode::FORBIDDEN, NO_SPEAKER).into_response();
    }
    let token = cookie(&headers);
    let own = super::presets::token_of(&me);
    let (app_of, camera, same) = (app.clone(), id.clone(), speaker.0.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, id, token, same) = (app_of.clone(), me.clone(), camera.clone(), token.clone(), same.clone());
        Box::pin(async move {
            me.still_signed_in(&app, token.as_deref())
                && may(&me.sees(&app, false).await, &id, |s| &s.live)
                // A Milestone that does not answer is no refusal.
                && app.speaks.speaker(&me.client, &me.user, &id).await.map_or(true, |now| now.is_some_and(|(now, _)| now == same))
                && me.client.may_speak(&same).await.unwrap_or(true)
        })
    });
    crate::speak::upgrade(app.speaks.clone(), who, own, id, speaker, &headers, app.secure, allowed, ws)
}

/// `GET /api/viewing/recording?cameras=id,id`: which of these cameras are recorded by hand now, as their recording
/// servers say to the user's own token. Only cameras the user may watch live and record are asked about; one that
/// is not answered for is left out.
pub async fn recordings(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    super::not_too_often(&me.user, "looks at manual recordings", RECORDING_LOOKS_A_MINUTE)?;
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let seen = me.sees(&app, false).await;
    let own = super::presets::token_of(&me);
    let asked = ids.into_iter().filter(|id| may(&seen, id, |s| &s.live) && may(&seen, id, |s| &s.record_start)).map(|id| {
        let (app, own) = (app.clone(), own.clone());
        async move {
            let on = match app.live.place(&id).await {
                Ok(place) => app.recorders.is_manual_recording(&place.recorder, &own, &id).await.map_err(|e| e.sentence().to_string()),
                Err((_, said)) => Err(said),
            };
            (id, on)
        }
    });
    let found: Vec<_> = futures::StreamExt::collect(futures::StreamExt::buffer_unordered(futures::stream::iter(asked), 4)).await;
    let mut out = serde_json::Map::new();
    for (id, on) in found {
        match on {
            Ok(on) => {
                out.insert(id, json!(on));
            }
            Err(said) => crate::debug!("the manual recording of a camera could not be read camera={id} {}", crate::log::kv("said", &said)),
        }
    }
    Ok(Json(json!({ "recording": out })))
}

/// What may be sent; any other key is refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordAsked {
    on: bool,
}

/// `POST /api/cameras/{id}/recording` `{on}`: starts or stops the manual recording of a camera with the user's own
/// token. No stop is sent later: the camera's own setting ends it (`manualRecordingTimeoutMinutes`).
pub async fn record(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(ask): Json<RecordAsked>) -> R {
    let id = camera_id(&id)?;
    super::not_too_often(&me.user, "manual recordings", RECORDINGS_A_MINUTE)?;
    let seen = me.sees(&app, false).await;
    if !may(&seen, &id, |s| &s.cameras) {
        return Err(not_found("This camera"));
    }
    let item = me.client.item("cameras", &id).await.map_err(super::devadmin::lost("This camera"))?;
    let name = item["name"].as_str().unwrap_or(&id);
    let action = if ask.on { "Recording started" } else { "Recording stopped" };
    let right = if ask.on { may(&seen, &id, |s| &s.record_start) } else { may(&seen, &id, |s| &s.record_stop) };
    let refused = if !may(&seen, &id, |s| &s.live) {
        Some(fail(StatusCode::FORBIDDEN, super::NO_LIVE))
    } else if !right {
        Some(fail(StatusCode::FORBIDDEN, if ask.on { NO_RECORD_START } else { NO_RECORD_STOP }))
    } else {
        crate::xrecord::why_not(&item, ask.on).map(conflict)
    };
    if let Some(refused) = refused {
        note_refused(&app, &who, action, name, &refused);
        return Err(refused);
    }
    let own = super::presets::token_of(&me);
    let sent = async {
        let place = app.live.place(&id).await.map_err(|(_, said)| fail(StatusCode::BAD_GATEWAY, said))?;
        app.recorders.manual_recording(&place.recorder, &own, &id, ask.on).await.map_err(|e| fail(StatusCode::BAD_GATEWAY, e.sentence()))
    }
    .await;
    note(&app, &who, action, name, &sent);
    sent?;
    Ok(Json(json!({ "ok": true })))
}

const NO_MICROPHONE: &str = "Milestone does not allow you to listen to the microphone of this camera";
/// How long a timeline waits for where the microphone of a camera recorded.
const SOUND_LINE: std::time::Duration = std::time::Duration::from_secs(4);

/// `GET /api/sound/{camera}`: the WebSocket with the sound of a camera's microphone, live, or with
/// `recorded=1` what was recorded of it. The rights to the camera and to the microphone itself are asked
/// here and again while it runs; it is fetched with the user's own token, so the recording server has its say too.
pub async fn sound(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(camera): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let id = match camera_id(&camera) {
        Ok(id) => id,
        Err(refused) => return refused.into_response(),
    };
    let recorded = q.get("recorded").is_some_and(|v| v == "1");
    if recorded && super::reasons::asked(&app, &me) && super::reasons::given(q.get("reason").map(String::as_str)).is_none() {
        return crate::archive::refuse_without_reason(who, super::reasons::ARCHIVE_FIRST, &headers, app.secure, ws);
    }
    let right: fn(&Visible) -> &HashSet<String> = if recorded { |s| &s.playback } else { |s| &s.live };
    if !may(&me.sees(&app, false).await, &id, right) {
        return fail(StatusCode::FORBIDDEN, if recorded { NO_PLAYBACK } else { super::NO_LIVE }).into_response();
    }
    let microphone = match app.sounds.microphone(&me.client, &me.user, &id).await {
        Ok(Some((microphone, _))) => microphone,
        Ok(None) => return not_found("A microphone of this camera that you may listen to").into_response(),
        Err(e) => return fail(StatusCode::BAD_GATEWAY, super::said(&e)).into_response(),
    };
    if me.client.may_hear(&microphone, recorded).await.is_ok_and(|may| !may) {
        return fail(StatusCode::FORBIDDEN, NO_MICROPHONE).into_response();
    }
    let token = cookie(&headers);
    let own = super::presets::token_of(&me);
    let (app_of, camera, same) = (app.clone(), id.clone(), microphone.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, id, token, same) = (app_of.clone(), me.clone(), camera.clone(), token.clone(), same.clone());
        Box::pin(async move {
            me.still_signed_in(&app, token.as_deref())
                && may(&me.sees(&app, false).await, &id, right)
                // A Milestone that does not answer is no refusal.
                && app.sounds.microphone(&me.client, &me.user, &id).await.map_or(true, |now| now.is_some_and(|(now, _)| now == same))
                && me.client.may_hear(&same, recorded).await.unwrap_or(true)
        })
    });
    crate::sound::upgrade(app.sounds.clone(), who, own, id, microphone, recorded, &headers, app.secure, allowed, ws)
}

/// `GET /api/archive/timelines?cameras=id,id&from=ms&to=ms&count=n`: where each of these cameras
/// has recordings and motion between two times, as `count` marks per camera: the rows of the
/// timeline of a view, in one request (it counts once for the limit of a minute, however many
/// cameras it names; at most 64). A camera whose recordings the user may not look up (Playback
/// and Read sequences), that is gone, or whose recording server did not answer has its line all
/// the same, with `said` in place of the marks: one row stays empty, the others are drawn.
/// `sound` has the recordings of the camera's microphone, where the user may hear one.
/// The recording servers are asked for four cameras at a time.
pub async fn timelines(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    use futures::StreamExt;
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    if ids.is_empty() {
        return Err(bad("A timeline needs the cameras it is of"));
    }
    super::not_too_often(&me.user, "timeline", TIMELINES_A_MINUTE)?;
    let seen = me.sees(&app, false).await;
    let number = |key: &str| q.get(key).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
    let (Some(from), Some(to)) = (number("from"), number("to")) else { return Err(bad("A timeline needs the times it is from and to")) };
    let count = (number("count").unwrap_or(600.0) as u32).clamp(1, MARKS_AT_MOST);
    if to <= from || to - from > 400.0 * 86_400_000.0 {
        return Err(bad("These are not the times of a timeline"));
    }
    let interval = (((to - from) / count as f64).ceil() as i64).max(1);
    let own = super::presets::token_of(&me);
    let lines: Vec<Value> = futures::stream::iter(ids.into_iter().map(|id| {
        let (app, seen, own, me) = (app.clone(), seen.clone(), own.clone(), me.clone());
        async move {
            let marks = async {
                if !may(&seen, &id, |s| &s.playback) {
                    return Err(NO_PLAYBACK.to_string());
                }
                if !may_look_up(&seen, &id) {
                    return Err(NO_SEQUENCES.to_string());
                }
                let place = app.live.place(&id).await.map_err(|(_, text)| if text == crate::live::NO_SUCH_CAMERA { "This camera no longer exists".to_string() } else { text })?;
                let (line, sound) = tokio::join!(app.recorders.timeline(&place.recorder, &own, &id, from as i64, interval, count), async {
                    // The line of the sound is an extra: it never keeps the recordings waiting for long.
                    tokio::time::timeout(SOUND_LINE, app.sounds.line(&me.client, &me.user, &id, &own, (from as i64, interval, count))).await.ok().flatten()
                });
                line.map(|line| (line, sound))
            };
            match marks.await {
                Ok((line, None)) => json!({ "camera": id, "recorded": line.recorded, "motion": line.motion }),
                Ok((line, Some(sound))) => json!({ "camera": id, "recorded": line.recorded, "motion": line.motion, "sound": sound }),
                Err(said) => json!({ "camera": id, "said": crate::log::without_os_error(&said) }),
            }
        }
    }))
    .buffered(4)
    .collect()
    .await;
    Ok(Json(json!({ "begin": from as i64, "interval": interval, "lines": lines })))
}

/// `GET /api/archive/lapse?cameras=id,id&from=ms&to=ms&every=s&mode=continuous|events&most=n&daily=a-b`:
/// the moments a time-lapse of these cameras shows (lapse.rs), one list for all of them, in marks
/// of `grain` ms. A camera whose recordings the user may not look up, that is gone, or whose
/// recording server did not answer is named in `lines` and left out.
pub async fn lapse(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let ids = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    if ids.is_empty() {
        return Err(bad("A time-lapse needs the cameras it is of"));
    }
    if ids.len() > app.archive.limits.max_cells {
        return Err(bad(format!("A time-lapse holds at most {} cameras", app.archive.limits.max_cells)));
    }
    let number = |key: &str| q.get(key).map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
    let (Some(from), Some(to)) = (number("from"), number("to")) else { return Err(bad("A time-lapse needs the times it is from and to")) };
    if !(from >= 0.0 && to > from && to < 1e14 && to - from <= lapse::SPAN_AT_MOST_MS as f64) {
        return Err(bad("A time-lapse is of at most 31 days, and ends after it begins"));
    }
    let (from, to) = (from as i64, to as i64);
    let sampling = lapse::Asked { every: number("every"), mode: q.get("mode").cloned(), most: number("most"), daily: q.get("daily").cloned(), fps: None }.sampling().map_err(bad)?;
    super::not_too_often(&me.user, "lapse", LAPSES_A_MINUTE)?;
    let seen = me.sees(&app, false).await;
    let refused = |id: &str| {
        if !may(&seen, id, |s| &s.playback) {
            Some(NO_PLAYBACK)
        } else {
            (!may_look_up(&seen, id)).then_some(NO_SEQUENCES)
        }
    };
    let allowed: Vec<String> = ids.iter().filter(|id| refused(id).is_none()).cloned().collect();
    let read = lapse::read(&app.live, &super::presets::token_of(&me), allowed.clone(), from, to).await;
    let mut lines: Vec<Value> = ids.iter().filter_map(|id| refused(id).map(|said| json!({ "camera": id, "said": said }))).collect();
    lines.extend(allowed.iter().zip(&read).filter_map(|(id, r)| r.as_ref().err().map(|said| json!({ "camera": id, "said": crate::log::without_os_error(said) }))));
    let segments = lapse::segments(read.iter().filter_map(|r| r.as_ref().ok()).flatten());
    let (times, cut) = lapse::times(&segments, from, to, &sampling, &chrono::Local);
    Ok(Json(json!({ "times": times, "cut": cut, "grain": lapse::grain_ms(from, to), "lines": lines })))
}

/// Where the sequence before or after a time begins, of sequences given as (begin, end) by begin.
/// Back from inside a sequence goes to its begin first, unless the time is (nearly) there.
pub(crate) fn neighbour(sequences: &[(i64, i64)], time: i64, forward: bool) -> Option<i64> {
    if forward { sequences.iter().map(|s| s.0).find(|begin| *begin > time) } else { sequences.iter().map(|s| s.0).rfind(|begin| *begin < time - 2000) }
}

/// `GET /api/archive/sequence?cameras=id,id&time=ms&dir=1|-1`: the begin of the next (or the
/// one before) recording of any of these cameras.
/// Cameras whose sequences the user may not read are left out; when that leaves none, it is said.
pub async fn sequence(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    super::not_too_often(&me.user, "sequence", SEQUENCES_A_MINUTE)?;
    let asked = cameras_asked(q.get("cameras").map_or("", String::as_str))?;
    let seen = me.sees(&app, false).await;
    let time = q.get("time").and_then(|t| t.parse::<f64>().ok()).filter(|t| t.is_finite() && *t >= 0.0).ok_or_else(|| bad("The time is missing"))? as i64;
    let forward = q.get("dir").is_none_or(|d| !d.starts_with('-'));
    let ids: Vec<String> = asked.iter().filter(|id| may_look_up(&seen, id)).take(app.archive.limits.max_cells).cloned().collect();
    if ids.is_empty() && !asked.is_empty() {
        return Err(fail(StatusCode::FORBIDDEN, if asked.iter().any(|id| may(&seen, id, |s| &s.playback)) { NO_SEQUENCES } else { NO_PLAYBACK }));
    }
    let own = super::presets::token_of(&me);
    let found = futures::future::join_all(ids.iter().map(|id| {
        let (app, own) = (app.clone(), own.clone());
        async move {
            let place = app.live.place(id).await.ok()?;
            let all = app.recorders.sequences_around(&place.recorder, &own, id, time, 3, 3).await.ok()?;
            neighbour(&all, time, forward)
        }
    }))
    .await;
    let to = if forward { found.into_iter().flatten().min() } else { found.into_iter().flatten().max() };
    Ok(Json(json!({ "time": to })))
}

#[derive(Deserialize)]
pub struct SnapshotAsked {
    camera: String,
    /// The time of the picture when it is of a recording; without it the picture is live.
    time: Option<f64>,
}

/// `POST /api/viewing/snapshot`: the page saved a picture of a camera; written to Activity. Only of a picture the user
/// may see: live, or of a recording.
pub async fn snapshot(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Json(ask): Json<SnapshotAsked>) -> R {
    let id = camera_id(&ask.camera)?;
    let seen = me.sees(&app, false).await;
    there(&app, &seen, &id).await?;
    let of = match ask.time.filter(|t| t.is_finite() && *t > 0.0).and_then(|t| chrono::DateTime::from_timestamp_millis(t as i64)) {
        Some(at) if may(&seen, &id, |s| &s.playback) => format!("recording of {}", crate::models::moment(at.timestamp_millis())),
        Some(_) => return Err(fail(StatusCode::FORBIDDEN, NO_PLAYBACK)),
        None if may(&seen, &id, |s| &s.live) => "live picture".to_string(),
        None => return Err(fail(StatusCode::FORBIDDEN, super::NO_LIVE)),
    };
    let name = app.live.name(&id).await;
    app.store.audit(&who, "Snapshot taken", &format!("{name}: {of}"), true);
    done()
}

// ---------- exports

#[derive(Deserialize)]
pub struct ExportAsked {
    /// One camera (as an earlier page sends it), or `cameras`.
    #[serde(default)]
    camera: Option<String>,
    #[serde(default)]
    cameras: Vec<String>,
    from: f64,
    to: f64,
    /// Why the recordings are exported: asked of the members of a user group with the switch on.
    #[serde(default)]
    reason: Option<String>,
    /// "mp4" (when not given), "mkv", "jpeg" or "xprotect".
    #[serde(default)]
    format: Option<String>,
    /// For "jpeg": the seconds between two still images.
    #[serde(default)]
    every: Option<f64>,
    /// For video: with the sound of the microphones related to the cameras.
    #[serde(default)]
    sound: bool,
    /// For video: a time-lapse of the recordings instead of all of them.
    #[serde(default)]
    lapse: Option<lapse::Asked>,
    /// For "xprotect": protected by this password, signed, not to be exported again, with the Smart Client Player.
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    sign: bool,
    #[serde(default, rename = "noReExport")]
    no_re_export: bool,
    #[serde(default)]
    player: bool,
}

/// The longest password of an export in the XProtect format.
const EXPORT_PASSWORD_AT_MOST: usize = 64;

/// What a request says of an export in the XProtect format; none for the other formats, which take none of it.
fn xprotect_of(app: &AppState, me: &Me, format: crate::export::Format, ask: &mut ExportAsked) -> Result<Option<XProtect>, ApiError> {
    // Out of the request at once: what is left of it is overwritten when it is dropped.
    let password = ask.password.take().map(zeroize::Zeroizing::new);
    if format != crate::export::Format::XProtect {
        if password.is_some() || ask.sign || ask.no_re_export || ask.player {
            return Err(bad("A password, a signature, preventing re-export and the Smart Client Player are only for an export in the XProtect format."));
        }
        return Ok(None);
    }
    if password.as_ref().is_some_and(|p| !(1..=EXPORT_PASSWORD_AT_MOST).contains(&p.chars().count()) || p.chars().any(char::is_control)) {
        return Err(bad(format!("A password has 1 to {EXPORT_PASSWORD_AT_MOST} characters, none of them a line break or another control character.")));
    }
    if ask.player && crate::xprotect::smart_client(&app.store).is_none() {
        return Err(bad("No XProtect Smart Client was found on the computer of OpenXClient. An administrator sets its folder under System, General."));
    }
    let options = crate::xprotect::Options { sign: ask.sign, no_re_export: ask.no_re_export, player: ask.player, protected: password.is_some() };
    Ok(Some(XProtect { options, login: Some(crate::xprotect::Login { token: library_token_of(me), password }) }))
}

/// The user's own token of the identity server, for Milestone's library in the sub service: asked anew while it writes.
fn library_token_of(me: &Me) -> crate::ptz::UserToken {
    let client = me.client.clone();
    std::sync::Arc::new(move |fresh| {
        let client = client.clone();
        Box::pin(async move { client.token(fresh).await.map_err(|e| e.message) })
    })
}

pub(crate) const NO_EXPORT: &str = "Milestone does not allow you to export the recordings of this camera";

/// `GET /api/exports`: the user's own exports, running and finished, and what an export may hold.
pub async fn exports(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let l = &app.exports.limits;
    let helper = crate::mip::helper("export in the XProtect format");
    let xprotect = json!({ "ready": helper.is_ok(), "why": helper.err(), "player": crate::xprotect::smart_client(&app.store).is_some() });
    Ok(Json(json!({ "exports": app.exports.list(&me.user), "limits": { "xprotect": xprotect, "minutes": l.span_ms / 60_000, "bytes": l.bytes, "cameras": l.cameras, "stills": l.stills, "every": crate::export::EVERY_S, "running": l.running, "runningPerUser": l.running_per_user, "totalBytes": l.total_bytes, "keptHours": l.keep.as_secs() / 3600, "keptMinutesAfterDownload": l.after_download.as_secs() / 60 } })))
}

/// `POST /api/exports` `{cameras, from, to, format, every, sound, lapse, password, sign, noReExport, player}`: writes the recordings of the cameras
/// in this span to files, for who may export every one of these cameras in Milestone. Answers at
/// once; the list tells how far it is.
pub async fn start_export(State(app): State<App>, Extension(me): Extension<Me>, Json(mut ask): Json<ExportAsked>) -> R {
    let reason = super::reasons::given(ask.reason.as_deref());
    if reason.is_none() && super::reasons::asked(&app, &me) {
        return Err(fail(StatusCode::FORBIDDEN, super::reasons::EXPORT_FIRST));
    }
    // More cameras than an export holds are refused before anything is looked at, not cut.
    if ask.camera.iter().count() + ask.cameras.len() > app.exports.limits.cameras {
        return Err(bad(format!("One export holds at most {} cameras", app.exports.limits.cameras)));
    }
    let mut ids: Vec<String> = vec![];
    for asked in ask.camera.iter().chain(&ask.cameras) {
        let id = camera_id(asked)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(bad("Choose at least one camera"));
    }
    let format = crate::export::Format::parse(ask.format.as_deref().unwrap_or("mp4"), ask.every).map_err(bad)?;
    if ask.lapse.is_some() && matches!(format, crate::export::Format::Stills { .. }) {
        return Err(bad(crate::export::STILLS_NO_LAPSE));
    }
    if ask.lapse.is_some() && format == crate::export::Format::XProtect {
        return Err(bad(crate::export::XPROTECT_NO_LAPSE));
    }
    let xprotect = xprotect_of(&app, &me, format, &mut ask)?;
    let lapse = ask.lapse.as_ref().map(lapse::Asked::timelapse).transpose().map_err(bad)?;
    if !(ask.from.is_finite() && ask.to.is_finite() && ask.from > 0.0 && ask.to < 1e14) {
        return Err(bad("These are not the times of a span"));
    }
    let seen = me.sees(&app, false).await;
    let mut cameras = vec![];
    for id in ids {
        if !may(&seen, &id, |s| &s.cameras) {
            return Err(not_found("This camera"));
        }
        let name = app.live.name(&id).await;
        if !may(&seen, &id, |s| &s.export) {
            return Err(fail(StatusCode::FORBIDDEN, if cameras.is_empty() && ask.cameras.len() <= 1 { NO_EXPORT.to_string() } else { format!("Milestone does not allow you to export the recordings of {name}") }));
        }
        there(&app, &seen, &id).await?;
        cameras.push((id, name));
    }
    let sound = if ask.sound && lapse.is_none() && !matches!(format, crate::export::Format::Stills { .. }) { microphones_to_export(&app, &me, &cameras).await } else { Default::default() };
    let order = crate::export::Order { cameras, from: ask.from as i64, to: ask.to as i64, format, reason, sound, lapse, xprotect };
    let job = app.exports.start(&me.user, super::presets::token_of(&me), order).map_err(|r| if r.conflict { conflict(r.sentence) } else { bad(r.sentence) })?;
    Ok(Json(json!({ "ok": true, "export": job.json() })))
}

/// The microphones that are exported with these cameras: each with the one the user hears with it, when
/// Milestone allows them to export that too. A camera without one is left out; what else keeps the
/// sound out is said in the export, which is made without it.
async fn microphones_to_export(app: &App, me: &Me, cameras: &[(String, String)]) -> crate::export::Microphones {
    let mut out = crate::export::Microphones::new();
    let allowed = me.client.may_export_sound().await;
    for (id, _) in cameras {
        let found = match app.sounds.microphone(&me.client, &me.user, id).await {
            Ok(None) => continue,
            Ok(Some((microphone, _))) => match &allowed {
                Ok(ids) if ids.as_ref().is_none_or(|ids| ids.contains(&microphone)) => Ok(microphone),
                Ok(_) => Err("Milestone does not allow you to export the recordings of its microphone.".to_string()),
                Err(e) => Err(format!("{}.", e.message.trim_end_matches('.'))),
            },
            Err(e) => Err(format!("its microphone could not be read: {}.", e.message.trim_end_matches('.'))),
        };
        out.insert(id.clone(), found);
    }
    out
}

/// `DELETE /api/exports/{id}`: stops an export that runs, or deletes a finished one with its files.
pub async fn remove_export(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> R {
    let (job, running) = app.exports.remove(&me.user, &id).await.ok_or_else(|| not_found("This export"))?;
    app.store.audit(&who, if running { "Export cancelled" } else { "Export deleted" }, &job.name, true);
    done()
}

/// `GET /api/exports/{id}/file`: a finished export of the user, as a download: a ZIP of its
/// files with `export.txt`.
/// It is sent piece by piece: an export can be larger than what the service should hold at once.
/// **The download that took everything deletes the export** (`export::Reading`: when the
/// answer is dropped, with the one entry "Export downloaded"); one that stopped before the end
/// leaves it. The download is always sent whole: a `Range` is not looked at, so no part of it
/// counts as a download.
/// A HEAD is the page asking whether the download would be handed out: answered the same way, without the files and without an entry.
pub async fn export_file(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, method: axum::http::Method, Path(id): Path<String>) -> Result<Response, ApiError> {
    let job = handed_out(&app, &me, &id).await?;
    if method == axum::http::Method::HEAD {
        let package = app.exports.package(&job).await.ok_or_else(|| not_found("This export"))?;
        return Ok(([(axum::http::header::CONTENT_TYPE, package.kind.to_string()), (axum::http::header::CONTENT_LENGTH, package.length.to_string())], ()).into_response());
    }
    let reading = app.exports.read(&who, &job).await.ok_or_else(|| not_found("This export"))?;
    let (length, kind, name) = (reading.length(), reading.kind(), reading.name().to_string());
    // The name in ASCII for old readers of the header, and as it is (UTF-8) for all others.
    let plain: String = name.chars().map(|c| if c.is_ascii() && c != '"' && c != '\\' { c } else { '_' }).collect();
    let coded: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    let headers = [(axum::http::header::CONTENT_TYPE, kind.to_string()), (axum::http::header::CONTENT_LENGTH, length.to_string()), (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{coded}"))];
    Ok((headers, axum::body::Body::from_stream(reading.pieces())).into_response())
}

/// A finished export of this user that may be handed out now.
async fn handed_out(app: &App, me: &Me, id: &str) -> Result<std::sync::Arc<crate::export::Job>, ApiError> {
    let job = app.exports.file(&me.user, id).ok_or_else(|| not_found("This export"))?;
    // The files wait for their download for up to a day, the permission may be gone before: asked
    // again with every download, for every camera whose recordings are in it (not for one that was
    // asked for but not exported).
    let seen = me.sees(app, false).await;
    let exported = job.exported();
    if let Some((_, name)) = exported.iter().find(|(camera, _)| !may(&seen, camera, |s| &s.export)) {
        return Err(fail(StatusCode::FORBIDDEN, if exported.len() == 1 { EXPORT_NO_LONGER.to_string() } else { format!("Milestone no longer allows you to export the recordings of {name}, so this export cannot be downloaded") }));
    }
    let microphones = job.microphones();
    if !microphones.is_empty() {
        let allowed = me.client.may_export_sound().await?;
        if let Some((_, name)) = microphones.iter().find(|(id, _)| allowed.as_ref().is_some_and(|ids| !ids.contains(id))) {
            return Err(fail(StatusCode::FORBIDDEN, format!("Milestone no longer allows you to export the sound of {name}, so this export cannot be downloaded")));
        }
    }
    Ok(job)
}

/// The one range of bytes a `Range` header asks of a file of `length` bytes, as its first and last byte: `Ok(None)` for
/// none (or one that is not understood, several among them: the whole file is sent), `Err` when nothing of it is in the file.
fn one_range(asked: Option<&str>, length: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some((first, last)) = asked.and_then(|v| v.trim().strip_prefix("bytes=")).and_then(|v| v.split_once('-')) else { return Ok(None) };
    let number = |v: &str| v.bytes().all(|b| b.is_ascii_digit()).then(|| v.parse::<u64>().ok()).flatten();
    match (first.trim(), last.trim()) {
        // The last so many bytes.
        ("", n) => match number(n) {
            Some(n) if n > 0 && length > 0 => Ok(Some((length.saturating_sub(n), length - 1))),
            Some(_) => Err(()),
            None => Ok(None),
        },
        (a, b) => match (number(a), number(b)) {
            (Some(a), _) if b.is_empty() => if a < length { Ok(Some((a, length - 1))) } else { Err(()) },
            (Some(a), Some(b)) if a <= b => if a < length { Ok(Some((a, b.min(length - 1)))) } else { Err(()) },
            _ => Ok(None),
        },
    }
}

/// `GET /api/settings/exports`: the folder of the Smart Client whose Player goes with an export: the one set
/// (empty: none) and the one that is used, when there is a Smart Client there.
pub async fn export_settings(State(app): State<App>) -> Json<Value> {
    let set = app.store.setting(crate::xprotect::SETTING).unwrap_or_default();
    Json(json!({ "smartClientFolder": set, "inUse": crate::xprotect::smart_client(&app.store) }))
}

#[derive(Deserialize)]
pub struct ExportSettings {
    #[serde(rename = "smartClientFolder")]
    smart_client_folder: String,
}

/// Whether a path begins with a drive letter that is no network drive: programs that go into a download are not read
/// from a share somebody else may write to.
fn on_own_drive(path: &std::path::Path, remote: impl Fn(char) -> bool) -> bool {
    match path.components().next() {
        Some(std::path::Component::Prefix(p)) => matches!(p.kind(), std::path::Prefix::Disk(letter) if !remote(letter as char)),
        _ => false,
    }
}

/// `PUT /api/settings/exports` `{smartClientFolder}`: empty looks in the usual place. A folder is taken only with a
/// drive of this computer and a Smart Client in it: its files are sent to whoever exports with the Player.
pub async fn put_export_settings(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(ask): Json<ExportSettings>) -> R {
    let folder = ask.smart_client_folder.trim();
    if !folder.is_empty() {
        let path = std::path::Path::new(folder);
        let on_a_drive = on_own_drive(path, crate::win::drive_is_remote);
        if folder.chars().count() > crate::xprotect::FOLDER_AT_MOST || folder.chars().any(char::is_control) || !path.is_absolute() || !on_a_drive {
            return Err(bad(format!("The folder is a full path on a drive of the computer of OpenXClient, of at most {} characters.", crate::xprotect::FOLDER_AT_MOST)));
        }
        if crate::xprotect::smart_client_at(path, crate::win::drive_is_remote).is_none() {
            return Err(bad("This folder does not hold the XProtect Smart Client: it needs Client.exe and Player\\SmartClient-Player.exe."));
        }
    }
    let was = app.store.setting(crate::xprotect::SETTING).unwrap_or_default();
    if folder != was {
        let written = kept(if folder.is_empty() { app.store.try_forget_setting(crate::xprotect::SETTING) } else { app.store.try_set_setting(crate::xprotect::SETTING, folder) });
        let shown = |f: &str| if f.is_empty() { "the usual place".to_string() } else { f.to_string() };
        note(&app, &who, "Settings", &format!("Smart Client folder: {} -> {}", shown(&was), shown(folder)), &written);
        written?;
    }
    Ok(export_settings(State(app)).await)
}

/// `GET /api/exports/{id}/video`: the first video file of a finished export of the user, to be played in the page, whole
/// or one range of it. Who may have it is as for `export_file`; it is no download: the export stays as long as before and
/// nothing is written to Activity.
pub async fn export_video(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, Path(id): Path<String>) -> Result<Response, ApiError> {
    use axum::http::header;
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let job = handed_out(&app, &me, &id).await?;
    let none = if job.format == crate::export::Format::XProtect { "This export holds a database of Milestone, not a video" } else { "This export holds still images, not a video" };
    let (path, length, kind) = app.exports.video_file(&job).ok_or_else(|| bad(none))?;
    let gone = || not_found("This export");
    let mut file = tokio::fs::File::open(&path).await.map_err(|_| gone())?;
    if file.metadata().await.map_err(|_| gone())?.len() != length {
        return Err(gone());
    }
    let Ok(range) = one_range(headers.get(header::RANGE).and_then(|v| v.to_str().ok()), length) else {
        return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{length}"))], Json(json!({ "error": "This part is outside of the video." }))).into_response());
    };
    let (first, size) = range.map_or((0, length), |(first, last)| (first, last - first + 1));
    file.seek(std::io::SeekFrom::Start(first)).await.map_err(|_| gone())?;
    let pieces = futures::stream::try_unfold(file.take(size), |mut rest| async move {
        let mut piece = vec![0u8; 256 * 1024];
        let n = rest.read(&mut piece).await?;
        piece.truncate(n);
        Ok::<_, std::io::Error>((n > 0).then_some((piece, rest)))
    });
    let mut answer = ([(header::CONTENT_TYPE, kind.to_string()), (header::CONTENT_LENGTH, size.to_string()), (header::CONTENT_DISPOSITION, "inline".to_string()), (header::ACCEPT_RANGES, "bytes".to_string())], axum::body::Body::from_stream(pieces)).into_response();
    if let Some((first, last)) = range {
        *answer.status_mut() = StatusCode::PARTIAL_CONTENT;
        if let Ok(value) = format!("bytes {first}-{last}/{length}").parse() {
            answer.headers_mut().insert(header::CONTENT_RANGE, value);
        }
    }
    Ok(answer)
}

// ---------- PTZ

/// Looks for a key anywhere in what Milestone answered, and whether its value says yes.
fn says_yes(v: &Value, key: &str) -> Option<bool> {
    match v {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                return Some(found.as_bool().unwrap_or_else(|| found.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))));
            }
            // A setting can also be an entry { "key": name, "value": … } of a list.
            if map.get("key").and_then(Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case(key)) {
                let value = &map["value"];
                return Some(value.as_bool().unwrap_or_else(|| value.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true"))));
            }
            map.values().find_map(|inner| says_yes(inner, key))
        }
        Value::Array(list) => list.iter().find_map(|inner| says_yes(inner, key)),
        _ => None,
    }
}

/// `GET /api/ptz/{camera}/capabilities`: what the camera's driver says it can do, and what
/// the user may do with it.
pub async fn ptz_capabilities(State(app): State<App>, Extension(me): Extension<Me>, Path(camera): Path<String>) -> R {
    let id = camera_id(&camera)?;
    let seen = me.sees(&app, false).await;
    if !may(&seen, &id, |s| &s.cameras) {
        return Err(not_found("This camera"));
    }
    let (one, its_settings) = (format!("cameras/{id}"), format!("cameras/{id}/settings"));
    let (camera, settings) = tokio::join!(me.client.call(Method::GET, &one, None), me.client.call(Method::GET, &its_settings, None));
    let camera = camera.map_err(super::gone("This camera"))?;
    let ptz = camera["data"]["ptzEnabled"].as_bool().or(camera["ptzEnabled"].as_bool()).unwrap_or(false);
    let settings = settings.unwrap_or(Value::Null);
    let can = |key: &str, otherwise: bool| says_yes(&settings, key).unwrap_or(otherwise);
    Ok(Json(json!({ "ptz": ptz, "move": ptz && may(&seen, &id, |s| &s.ptz), "preset": ptz && may(&seen, &id, |s| &s.preset),
        "center": can("ptzCenterOnPositionInView", false), "home": can("ptzHomeSupport", false), "diagonal": can("ptzDiagonalSupport", true) })))
}

/// `GET /api/ptz/{camera}`: the WebSocket a PTZ camera is moved through, for who may move it.
pub async fn ptz(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(camera): Path<String>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let id = camera.trim().to_lowercase();
    if !may(&me.sees(&app, false).await, &id, |s| &s.ptz) {
        return fail(StatusCode::FORBIDDEN, crate::ptz::NO_PTZ).into_response();
    }
    let session = cookie(&headers);
    let (app_of, me_of, id_of) = (app.clone(), me.clone(), id.clone());
    let rights: crate::ptz::Rights = Arc::new(move || {
        let (app, me, id, session) = (app_of.clone(), me_of.clone(), id_of.clone(), session.clone());
        Box::pin(async move {
            let signed_in = me.still_signed_in(&app, session.as_deref());
            let seen = me.sees(&app, false).await;
            (signed_in && may(&seen, &id, |s| &s.ptz), may(&seen, &id, |s| &s.preset))
        })
    });
    crate::ptz::upgrade(app.ptz.clone(), who, &id, &headers, app.secure, super::presets::token_of(&me), rights, ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAM: &str = "11111111-2222-4333-8444-555555555555";

    #[test]
    fn the_folder_of_the_smart_client_is_on_a_drive_of_this_computer() {
        let network = |letter: char| letter == 'Z';
        assert!(on_own_drive(std::path::Path::new("C:\\Program Files\\Milestone\\XProtect Smart Client"), network));
        for out in ["Z:\\Smart Client", "\\\\server\\share\\Smart Client", "\\\\?\\UNC\\server\\share", "relative\\folder", "\\rooted", ""] {
            assert!(!on_own_drive(std::path::Path::new(out), network), "{out:?}");
        }
    }

    #[test]
    fn a_view_of_recordings_ends_for_who_may_no_longer_play_a_camera_back_also_for_who_was_an_administrator() {
        const OTHER: &str = "11111111-2222-4333-8444-666666666666";
        let sees = |ids: &[&str]| Some(Arc::new(Visible { playback: ids.iter().map(|s| s.to_string()).collect(), ..Default::default() }));
        let both = [CAM.to_string(), OTHER.to_string()];
        // An administrator who stays one; one who is none any more and may still play both; and one who may not play one of them.
        assert!(still_played(&None, &None, &both));
        assert!(still_played(&None, &sees(&[CAM, OTHER]), &both));
        assert!(!still_played(&None, &sees(&[CAM]), &both));
        assert!(!still_played(&None, &sees(&[]), &both));
        // Who is none: what was refused at the start does not end the view, what was shown and is taken away does.
        assert!(still_played(&sees(&[CAM]), &sees(&[CAM]), &both));
        assert!(still_played(&sees(&[CAM]), &sees(&[CAM, OTHER]), &both));
        assert!(!still_played(&sees(&[CAM, OTHER]), &sees(&[CAM]), &both));
        assert!(still_played(&sees(&[CAM]), &None, &both), "who became an administrator");
    }

    #[test]
    fn one_range_of_a_file_is_read_and_what_is_outside_of_it_refused() {
        let of = |v: &str| one_range(Some(v), 1000);
        assert_eq!((of("bytes=0-99"), of("bytes=500-"), of("bytes=-100"), of("bytes=990-2000"), of("bytes=-5000")), (Ok(Some((0, 99))), Ok(Some((500, 999))), Ok(Some((900, 999))), Ok(Some((990, 999))), Ok(Some((0, 999)))));
        assert_eq!((of("bytes=1000-"), of("bytes=1000-1001"), of("bytes=-0"), one_range(Some("bytes=-1"), 0)), (Err(()), Err(()), Err(()), Err(())));
        // Several ranges and what is no range: the whole file.
        for no in ["bytes=0-1,3-4", "bytes=9-1", "bytes=a-", "bytes=-", "bytes=+1-2", "items=0-1", "bytes=0-99999999999999999999"] {
            assert_eq!(of(no), Ok(None), "{no}");
        }
        assert_eq!(one_range(None, 1000), Ok(None));
    }

    #[test]
    fn a_layout_of_ones_own_is_whole_or_refused() {
        use crate::models::{Grid, GridCell};
        let cell = |x, y, w, h| GridCell { x, y, w, h };
        let grid = |cols, rows, cells: Vec<GridCell>| Grid { cols, rows, cells };
        // One large cell of 3 × 3 with seven small ones round it.
        let mut cells = vec![cell(0, 0, 3, 3)];
        cells.extend((0..3).map(|y| cell(3, y, 1, 1)));
        cells.extend((0..4).map(|x| cell(x, 3, 1, 1)));
        let good = grid(4, 4, cells.clone());
        assert_eq!(good.check(), Ok(()));
        assert_eq!(grid(1, 1, vec![cell(0, 0, 1, 1)]).check(), Ok(()));
        assert_eq!(grid(8, 8, (0..64).map(|i| cell(i % 8, i / 8, 1, 1)).collect()).check(), Ok(()));
        assert_eq!(grid(9, 1, vec![cell(0, 0, 9, 1)]).check(), Err("A layout has 1 to 8 columns and 1 to 8 rows"));
        assert_eq!(grid(0, 2, vec![]).check(), Err("A layout has 1 to 8 columns and 1 to 8 rows"));
        assert_eq!(grid(2, 2, vec![]).check(), Err("A layout has 1 to 64 cells"));
        assert_eq!(grid(2, 2, vec![cell(0, 0, 2, 2), cell(1, 1, 1, 1)]).check(), Err("Two cells of the layout overlap"));
        assert_eq!(grid(2, 2, vec![cell(0, 0, 2, 1)]).check(), Err("The cells of the layout leave a part of it empty"));
        for outside in [cell(1, 0, 2, 1), cell(0, 2, 1, 1), cell(0, 0, 0, 1), cell(0, 0, 1, u32::MAX), cell(u32::MAX, 0, 2, 1)] {
            assert_eq!(grid(2, 2, vec![outside]).check(), Err("A cell of the layout is outside of it"));
        }
    }

    #[test]
    fn what_a_user_may_do_with_a_camera_comes_from_their_rights() {
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        let seen = Some(Arc::new(Visible { cameras: set(&[CAM, "b"]), live: set(&[CAM]), playback: set(&["b"]), ptz: set(&[CAM]), ..Default::default() }));
        assert!(may(&seen, &CAM.to_uppercase(), |s| &s.live) && !may(&seen, CAM, |s| &s.playback) && may(&seen, "b", |s| &s.playback) && !may(&seen, "b", |s| &s.ptz) && !may(&seen, "c", |s| &s.cameras));
        assert!(!may(&seen, CAM, |s| &s.export) && !may(&seen, CAM, |s| &s.preset));
        // An administrator is not filtered.
        assert!(may(&None, "anything", |s| &s.ptz));
        // Groups keep only the cameras the user sees, and a group without any is left out.
        let tree = json!({ "id": "g", "name": "Site", "cameraGroups": [{ "id": "g1", "name": "Empty", "cameras": [{ "id": "zzz", "name": "Hidden" }] }, { "id": "g2", "name": "Yard", "cameras": [{ "id": "B", "name": "Cam 10" }, { "id": CAM, "name": "Cam 2" }, { "id": "zzz", "name": "Hidden" }] }], "cameras": [] });
        assert_eq!(group_out(&tree, &set(&[CAM, "b"])).unwrap(), json!({ "id": "g", "name": "Site", "groups": [{ "id": "g2", "name": "Yard", "groups": [], "cameras": [CAM, "b"] }], "cameras": [] }));
        assert_eq!(group_out(&tree, &set(&[])), None);
    }

    #[test]
    fn a_view_of_xprotect_gives_the_place_and_the_camera_of_each_cell() {
        // The shape is that of a real 2026 R2 answer; ids and names replaced.
        let view = json!({ "id": "v1", "name": "Entrance", "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>1000</Width><Height>500</Height></Size></ViewItem><ViewItem><Position><X>0</X><Y>500</Y></Position><Size><Width>500</Width><Height>500</Height></Size></ViewItem><ViewItem><Position><X>500</X><Y>500</Y></Position><Size><Width>500</Width><Height>500</Height></Size></ViewItem></ViewItems>",
            "viewItem": [
                { "viewItemPosition": 1, "viewItemDefinitionXml": format!("<viewitem id=\"a\" displayname=\"Camera\" type=\"VideoOS.RemoteClient.Application.Data.ContentTypes.CameraContentType.CameraViewItem, VideoOS.RemoteClient.Application\"><iteminfo cameraid=\"{}\" lastknowncameradisplayname=\"Door\" livestreamid=\"00000000-0000-0000-0000-000000000000\" /><properties /></viewitem>", CAM.to_uppercase()) },
                { "viewItemPosition": 0, "viewItemDefinitionXml": "<viewitem id=\"b\" displayname=\"Map\" type=\"VideoOS.RemoteClient.Plugin.Map.MapViewItem, VideoOS.RemoteClient.Plugin.Map\"><iteminfo mapguid=\"2f0c7f3a-1111-4158-8e58-dad2be964757\" /><properties /></viewitem>" },
                { "viewItemPosition": 9, "viewItemDefinitionXml": "<viewitem />" } ] });
        assert_eq!(xprotect_view(&view), json!({ "id": "v1", "name": "Entrance", "modified": null, "cells": [{ "x": 0.0, "y": 0.0, "w": 1000.0, "h": 500.0, "camera": null, "other": "Map" }, { "x": 0.0, "y": 500.0, "w": 500.0, "h": 500.0, "camera": CAM }, { "x": 500.0, "y": 500.0, "w": 500.0, "h": 500.0 }] }));
        // A cell of Smart Map is an `other` cell marked `map`, whatever the namespace of its type.
        let gis = json!({ "id": "v2", "name": "Site map", "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>1000</Width><Height>1000</Height></Size></ViewItem></ViewItems>",
            "viewItem": [{ "viewItemPosition": 0, "viewItemDefinitionXml": "<viewitem id=\"m\" displayname=\"Smart map\" type=\"VideoOS.RemoteClient.Plugin.GisMap.GisMapViewItem, VideoOS.RemoteClient.Plugin.GisMap\"><properties /></viewitem>" }] });
        assert_eq!(xprotect_view(&gis)["cells"][0], json!({ "x": 0.0, "y": 0.0, "w": 1000.0, "h": 1000.0, "camera": null, "other": "Smart map", "map": true }));
        assert!(is_smart_map("<viewitem type=\"VideoOS.RemoteClient.Application.MIP.PlatformViewItem, X\"><iteminfo><viewitem type=\"VideoOS.Platform.GisMap.GisMapViewItemManager, Y\" /></iteminfo></viewitem>"));
        assert!(!is_smart_map("<viewitem type=\"VideoOS.RemoteClient.Plugin.Map.MapViewItem, Z\" />"));
        // A hotspot is an `other` cell marked `hotspot`.
        let hot = json!({ "id": "v3", "name": "Lobby", "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>1000</Width><Height>1000</Height></Size></ViewItem></ViewItems>",
            "viewItem": [{ "viewItemPosition": 0, "viewItemDefinitionXml": "<viewitem id=\"h\" displayname=\"Hotspot\" type=\"VideoOS.RemoteClient.Plugin.Hotspot.HotspotViewItem, VideoOS.RemoteClient.Plugin.Hotspot\"><iteminfo cameraid=\"00000000-0000-0000-0000-000000000000\" livestreamid=\"00000000-0000-0000-0000-000000000000\" /><properties /></viewitem>" }] });
        assert_eq!(xprotect_view(&hot)["cells"][0], json!({ "x": 0.0, "y": 0.0, "w": 1000.0, "h": 1000.0, "camera": null, "other": "Hotspot", "hotspot": true }));
        assert!(!is_hotspot("<viewitem type=\"VideoOS.RemoteClient.Application.Data.ContentTypes.CameraContentType.CameraViewItem, X\" />"));
        let of = |name: &str| crate::milestone::ViewGroup { name: name.into(), private: true, ..Default::default() };
        assert!(own_private(&of("[BASIC]\\anna"), "Anna") && own_private(&of("CORP\\anna"), "corp\\anna"));
        assert!(!own_private(&of("CORP\\anna"), "anna") && !own_private(&of("[BASIC]\\anna"), "CORP\\anna"), "a Windows user and a basic user of one name are two people");
        // A group at the top without a view in it is not shown, but for the user's private group, which is called so.
        // A folder inside another one is shown also while it is empty: views and folders are made in it.
        let groups = json!({ "id": "g", "name": "Top", "viewGroups": [{ "id": "e", "name": "Nothing here", "views": [] }, { "id": "p", "name": "Gates", "views": [view] }] });
        let out = xprotect_group(&groups, true).unwrap();
        assert_eq!((out["groups"].as_array().unwrap().len(), &out["groups"][0]["name"], &out["groups"][0]["views"][0]["name"], &out["private"], &out["top"]), (2, &json!("Gates"), &json!("Entrance"), &json!(false), &json!(true)));
        assert_eq!((&out["groups"][1]["name"], &out["groups"][1]["top"], &out["groups"][1]["views"]), (&json!("Nothing here"), &json!(false), &json!([])));
        assert_eq!(xprotect_group(&json!({ "id": "r", "name": "Guards", "viewGroups": [], "views": [] }), true), None);
        let mine = xprotect_group(&json!({ "id": "P", "name": "[BASIC]\\anna", "displayName": "Private" }), true).unwrap();
        assert_eq!(mine, json!({ "id": "p", "name": "Private", "private": true, "top": true, "groups": [], "views": [] }));
    }

    #[test]
    fn a_drawn_layout_becomes_the_places_and_the_icon_milestone_keeps() {
        let grid: Grid = serde_json::from_value(json!({ "cols": 3, "rows": 2, "cells": [{ "x": 0, "y": 0, "w": 2, "h": 2 }, { "x": 2, "y": 0, "w": 1, "h": 1 }, { "x": 2, "y": 1, "w": 1, "h": 1 }] })).unwrap();
        let xml = layout_xml(&grid);
        assert_eq!(xml, "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>666</Width><Height>1000</Height></Size></ViewItem><ViewItem><Position><X>666</X><Y>0</Y></Position><Size><Width>334</Width><Height>500</Height></Size></ViewItem><ViewItem><Position><X>666</X><Y>500</Y></Position><Size><Width>334</Width><Height>500</Height></Size></ViewItem></ViewItems>");
        // Read back as the page reads a view of XProtect: the same places.
        let back = xprotect_view(&json!({ "id": "v", "name": "n", "layoutViewItems": xml }));
        assert_eq!(back["cells"].as_array().unwrap().iter().map(|c| (c["x"].as_f64().unwrap() as u32, c["w"].as_f64().unwrap() as u32)).collect::<Vec<_>>(), [(0, 666), (666, 334), (666, 334)]);
        let png = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, layout_icon(&grid)).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n") && png[12..16] == *b"IHDR" && png[16..24] == [0, 0, 0, 16, 0, 0, 0, 16] && png.ends_with(&[0xae, 0x42, 0x60, 0x82]));
    }

    #[test]
    fn a_cell_of_a_view_of_xprotect_is_a_camera_nothing_or_what_it_showed() {
        let cells = cells_asked(vec![json!(CAM.to_uppercase()), Value::Null, json!({ "keep": 1 }), json!("")], 4, 2).unwrap();
        assert_eq!(cells, [Cell::Camera(CAM.into()), Cell::Empty, Cell::Keep(1), Cell::Empty]);
        assert_eq!(cells_asked(vec![Value::Null], 2, 0).unwrap_err().1["error"], "This layout has 2 cells, and 1 were sent");
        assert!(cells_asked(vec![json!({ "keep": 2 })], 1, 2).is_err() && cells_asked(vec![json!({ "keep": 0, "xml": "<x/>" })], 1, 2).is_err() && cells_asked(vec![json!("no camera")], 1, 0).is_err() && cells_asked(vec![json!(5)], 1, 0).is_err());
        // A camera's item as the Smart Client writes it, its name made safe for the XML; what is kept gets an id of its own.
        let item = camera_item("i1", CAM, "Gate \"North\" <1> & 2", "c1");
        assert!(item.contains(&format!("cameraid=\"{CAM}\"")) && item.contains("lastknowncameradisplayname=\"Gate &quot;North&quot; &lt;1&gt; &amp; 2\"") && item.contains("smartClientId=\"c1\""));
        assert_eq!(item_camera(&item).as_deref(), Some(CAM));
        assert_eq!(kept_item("<viewitem id=\"old\" displayname=\"Map\"><iteminfo id=\"inner\" /></viewitem>", "new"), "<viewitem id=\"new\" displayname=\"Map\"><iteminfo id=\"inner\" /></viewitem>");
        assert_eq!(item_kind(&empty_item("e", "c")), "EmptyViewItem");
        // A new hotspot: asked for by its word alone, written as the Smart Client writes one, and read back as a hotspot without a camera.
        assert_eq!(cells_asked(vec![json!({ "hotspot": true }), Value::Null], 2, 0).unwrap(), [Cell::Hotspot, Cell::Empty]);
        assert!(cells_asked(vec![json!({ "hotspot": false })], 1, 0).is_err() && cells_asked(vec![json!({ "hotspot": true, "keep": 0 })], 1, 1).is_err());
        let spot = hotspot_item("h", "c");
        assert!(is_hotspot(&spot) && item_camera(&spot).is_none() && spot.starts_with("<viewitem id=\"h\" displayname=\"HotspotViewItem\"") && spot.contains("smartClientId=\"c\""), "{spot}");
        assert_eq!(what_it_holds(&[Cell::Hotspot, Cell::Camera(CAM.into()), Cell::Empty]), "3 cells, 1 camera and 1 hotspot put in");
        // A map of ours: asked for by its id, written as a plug-in's cell that holds the id alone, and read back as that map, not as a Smart Map.
        let plan = Uuid::parse_str("aaaaaaaa-1111-4222-8333-444444444444").unwrap();
        assert_eq!(cells_asked(vec![json!({ "map": plan.to_string().to_uppercase() })], 1, 0).unwrap(), [Cell::Map(plan)]);
        assert!(cells_asked(vec![json!({ "map": "\"><x" })], 1, 0).is_err() && cells_asked(vec![json!({ "map": plan.to_string(), "keep": 0 })], 1, 1).is_err());
        let item = super::super::maps::item("m", "c", &plan);
        assert_eq!(super::super::maps::reference(&item), Some(plan));
        assert!(!is_smart_map(&item) && super::super::dashboards::reference(&item).is_none() && super::super::maps::reference(&super::super::dashboards::item("d", "c", &plan)).is_none());
        let view = json!({ "id": "v4", "name": "Plan", "layoutViewItems": "<ViewItems><ViewItem><Position><X>0</X><Y>0</Y></Position><Size><Width>1000</Width><Height>1000</Height></Size></ViewItem></ViewItems>", "viewItem": [{ "viewItemPosition": 0, "viewItemDefinitionXml": item }] });
        assert_eq!(xprotect_view(&view)["cells"][0], json!({ "x": 0.0, "y": 0.0, "w": 1000.0, "h": 1000.0, "camera": null, "ownMap": plan }));
        assert_eq!(what_it_holds(&[Cell::Map(plan), Cell::Empty]), "2 cells, 0 cameras and 1 map put in");
        assert!(xview_name("  ").is_err() && xview_name(&"x".repeat(81)).is_err() && xview_name("a\nb").is_err() && xview_name(" Gate ").unwrap() == "Gate");
    }

    #[test]
    fn the_sequence_before_and_after_a_time_is_found() {
        let all = [(1_000, 5_000), (20_000, 30_000), (60_000, 61_000)];
        assert_eq!((neighbour(&all, 2_000, true), neighbour(&all, 20_000, true), neighbour(&all, 60_000, true)), (Some(20_000), Some(60_000), None));
        // Back from the middle of a sequence: its begin. From (nearly) its begin: the one before.
        assert_eq!((neighbour(&all, 25_000, false), neighbour(&all, 21_500, false), neighbour(&all, 1_500, false)), (Some(20_000), Some(1_000), None));
    }

    #[test]
    fn a_setting_is_found_wherever_milestone_puts_it() {
        let nested = json!({ "data": { "ptz": [{ "displayName": "PTZ", "ptzHomeSupport": "True", "ptzCenterOnPositionInView": false }] } });
        assert_eq!((says_yes(&nested, "ptzHomeSupport"), says_yes(&nested, "ptzCenterOnPositionInView"), says_yes(&nested, "ptzDiagonalSupport")), (Some(true), Some(false), None));
        let listed = json!({ "array": [{ "key": "PtzHomeSupport", "value": "true" }] });
        assert_eq!(says_yes(&listed, "ptzHomeSupport"), Some(true));
    }

    #[test]
    fn the_time_a_view_of_recordings_begins_at_is_one_recordings_can_be_of() {
        let now = 1_796_900_000_000;
        assert_eq!(begin_time(None, now).unwrap(), now - 60_000);
        assert_eq!((begin_time(Some("1796800000000"), now).unwrap(), begin_time(Some("946684800000.4"), now).unwrap(), begin_time(Some(&(now + AHEAD_MS).to_string()), now).unwrap()), (1_796_800_000_000, EARLIEST_MS, now + AHEAD_MS));
        for wrong in ["0", "-5", "946684799999", "99999999999999", "1e300", "NaN", "inf", "soon", "", &(now + AHEAD_MS + 1).to_string()] {
            let refused = begin_time(Some(wrong), now).unwrap_err();
            assert_eq!((refused.0, refused.1["error"].as_str()), (StatusCode::BAD_REQUEST, Some("This is not a time recordings can be of")), "{wrong}");
        }
    }

    #[test]
    fn a_request_names_cameras_by_their_ids_and_no_more_than_a_layout_has_cells() {
        let other = "AAAAAAAA-2222-4333-8444-555555555555";
        assert_eq!(cameras_asked(&format!(" {CAM}, ,{other},")).unwrap(), [CAM.to_string(), other.to_lowercase()]);
        assert!(cameras_asked("").unwrap().is_empty());
        assert_eq!(cameras_asked(&format!("{CAM},../roles")).unwrap_err().0, StatusCode::BAD_REQUEST);
        assert_eq!(cameras_asked(&vec![CAM; 64].join(",")).unwrap().len(), 64);
        assert_eq!(cameras_asked(&vec![CAM; 65].join(",")).unwrap_err().0, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn the_timeline_and_the_search_for_recordings_need_playback_and_read_sequences() {
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        let seen = Some(Arc::new(Visible { cameras: set(&[CAM, "b", "c"]), playback: set(&[CAM, "b"]), sequences: set(&[CAM, "c"]), ..Default::default() }));
        assert!(may_look_up(&seen, CAM) && may_look_up(&seen, &CAM.to_uppercase()));
        // Playback alone is not enough, and neither is Read sequences alone.
        assert!(!may_look_up(&seen, "b") && !may_look_up(&seen, "c") && !may_look_up(&seen, "d"));
        // An administrator is not filtered.
        assert!(may_look_up(&None, "anything"));
    }

    #[test]
    fn an_export_is_downloaded_only_while_the_camera_may_still_be_exported() {
        // What `export_file` asks with every download: the rights as they are now, not as they
        // were when the export was made.
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<HashSet<String>>();
        let then = Some(Arc::new(Visible { cameras: set(&[CAM]), export: set(&[CAM]), ..Default::default() }));
        let now = Some(Arc::new(Visible { cameras: set(&[CAM]), ..Default::default() }));
        assert!(may(&then, CAM, |s| &s.export) && !may(&now, CAM, |s| &s.export) && may(&None, CAM, |s| &s.export));
        assert!(EXPORT_NO_LONGER.starts_with("Milestone no longer allows you to export"));
    }
}
