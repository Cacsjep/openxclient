//! Dashboards: OpenXClient's own objects under the area Visuals, which show widgets (buttons, a
//! clock, alarms, states, inputs and outputs, a picture: uploaded, or of another site, a data point, a chart of data points) instead of a camera. Administrators make,
//! change, copy and delete them (`admin_only` by the path `viewitems`) and choose the Milestone roles
//! whose members see them; administrators see every one. A viewer opens one in a tab of its own, or
//! sees it in a cell of a view of XProtect, which holds only its id (`item`, `reference`). A dashboard
//! grants nothing: its widgets act with the viewer's own login. The values of the data points on it are
//! our own and go to everybody who sees it (`seen_points`), the history of those of its charts too (`seen_history`),
//! and of the statistics what its charts name (`seen_statistics`).

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::datastore::{history_of, moment_at, values_then, wanted, HISTORY};
use super::points::{values_of, VALUES_A_MINUTE};
use super::statistics::{self, Of};
use super::{bad, changed_meanwhile, conflict, fail, from_to, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::datastore::READ_AT_MOST;
use crate::models::{counted, cut, Dashboard};
use crate::points::{valid, Use, VALUE_BOUNDS};

/// The type of the plug-in's view item manager the cell names. No plug-in has it: measured on
/// 2026 R2, Milestone keeps such a cell whole (6.13).
pub const DASHBOARD_ITEM: &str = "OpenXClient.Dashboard, OpenXClient";
pub(super) const PLATFORM_ITEM: &str = "VideoOS.RemoteClient.Application.MIP.PlatformViewItem, VideoOS.RemoteClient.Application";
/// The grid a dashboard's widgets are placed on; a dashboard is drawn over its whole place (owner's decision, 2027-01-02).
pub const COLS: u64 = Dashboard::GRID;
pub const ROWS: u64 = Dashboard::GRID;
const WIDGETS_AT_MOST: usize = 40;
/// What one dashboard may take of the database.
const BYTES_AT_MOST: usize = 1536 * 1024;
/// A picture uploaded into an image widget: a data: address of one of these kinds, at most this many bytes of base64
/// (the page makes it smaller first). An SVG is never taken: it could carry a script.
const PICTURE_KINDS: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const PICTURE_AT_MOST: usize = 820 * 1024;
/// The text sizes of a button and of a clock (13, 20 and 32 px in the page).
const SIZES: [&str; 3] = ["small", "medium", "large"];
const COLOURS: [&str; 5] = ["red", "orange", "green", "blue", "grey"];
/// How a Data point widget shows its point; whether a look fits the point's kind the page says, as
/// the point may be gone or another.
const LOOKS: [&str; 6] = ["number", "gauge", "bar", "lamp", "icon", "text"];
const POINT_COLOURS: [&str; 5] = ["green", "amber", "red", "blue", "grey"];
/// How a Chart widget draws its data points, and the time it shows at first; the first of each when none is said.
const CHART_LOOKS: [&str; 4] = ["line", "step", "area", "bars"];
const CHART_RANGES: [&str; 5] = ["day", "hour", "week", "month", "year"];
/// Coloured ranges of a gauge or bar.
const RANGES_AT_MOST: usize = 4;
/// A word for on or off.
const WORD_AT_MOST: usize = 20;
const DASHBOARDS_AT_MOST: usize = 200;
/// Inputs and outputs one widget shows.
const DEVICES_AT_MOST: usize = 20;
const ROLES_AT_MOST: usize = 500;
/// Dashboards made, changed, copied and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
/// The list of the dashboards a user sees and the dashboards opened, together, by one user in a minute: a
/// Viewing mode reads the list once and each dashboard once where a tab or cell shows it.
const SHOWN_A_MINUTE: u32 = 120;
const WHAT: &str = "This dashboard";
const NOT_SHARED: &str = "This dashboard is not shared with you.";

/// What a key of a widget is called on the page, for the sentences of a refusal.
fn word(key: &str) -> &str {
    match key {
        "ask" => "question",
        "note" => "text under the time",
        "every" => "time until it is loaded again (in seconds)",
        "most" => "number of alarms shown",
        "decimals" => "number of decimals",
        "onWord" => "word for on",
        "offWord" => "word for off",
        "x" | "y" => "place",
        "w" => "width",
        "h" => "height",
        other => other,
    }
}

/// A text of a widget: at most `most` characters, no control characters.
fn text(w: &Map<String, Value>, key: &str, most: usize, needed: bool) -> Result<String, String> {
    let t = w.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if needed && t.is_empty() {
        return Err(format!("A widget needs its {}.", word(key)));
    }
    if t.chars().count() > most || t.chars().any(char::is_control) {
        return Err(format!("The {} of a widget has at most {most} characters, on one line.", word(key)));
    }
    Ok(t)
}

fn number(w: &Map<String, Value>, key: &str, from: u64, to: u64, default: u64) -> Result<u64, String> {
    match w.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_u64().filter(|n| (from..=to).contains(n)).ok_or_else(|| format!("The {} of a widget is a whole number from {from} to {to}.", word(key))),
    }
}

fn id_of(v: Option<&Value>) -> Result<String, String> {
    v.and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or_else(|| "A button names what it does by its id.".to_string())
}

/// The address of a picture of another site: https, a host, no login in it, and never this
/// service or this computer (the page checks it again with the address it was opened with).
pub fn address(raw: &str, own_host: Option<&str>) -> Result<String, String> {
    let raw = raw.trim();
    if raw.len() > 2000 || raw.chars().any(char::is_control) {
        return Err("An address has at most 2000 characters.".into());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| "This is not an address of a page.".to_string())?;
    if url.scheme() != "https" {
        return Err("Only addresses that begin with https:// are shown.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address must not carry a user name or password.".into());
    }
    let host = url.host_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    let local = host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| {
        let ip = ip.to_canonical(); // an IPv4 address written as IPv6 (::ffff:127.0.0.1) too
        ip.is_loopback() || ip.is_unspecified()
    });
    let own = own_host.is_some_and(|o| o.trim_end_matches('.').eq_ignore_ascii_case(&host));
    if local || own {
        return Err("A dashboard does not show pages of OpenXClient or of this computer.".into());
    }
    Ok(url.to_string())
}

/// A colour of a data point's look, `default` when none is given.
pub(super) fn point_colour(v: Option<&Value>, default: &'static str) -> Result<&'static str, String> {
    let wanted = match v {
        None | Some(Value::Null) => return Ok(default),
        Some(v) => v.as_str(),
    };
    POINT_COLOURS.iter().find(|c| Some(**c) == wanted).copied().ok_or_else(|| "A data point is shown in green, amber, red, blue or grey.".to_string())
}

/// The name of the drawing of a data point shown as an icon; the page owns the drawings, so only
/// the shape is checked.
pub(super) fn point_icon(v: Option<&Value>) -> Result<String, String> {
    v.and_then(Value::as_str)
        .filter(|s| (1..=30).contains(&s.len()) && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
        .map(str::to_string)
        .ok_or_else(|| "The icon of a data point is missing or is not the name of a drawing.".to_string())
}

/// The scale of a gauge or bar: `least`, `most` and the coloured `ranges`, by where they begin.
pub(super) fn scale(w: &Map<String, Value>) -> Result<(f64, f64, Vec<Value>), String> {
    let bound = |key: &str, default: f64| match w.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().filter(|v| valid(*v)).ok_or_else(|| format!("The ends of a gauge or bar are numbers {VALUE_BOUNDS}.")),
    };
    let (least, most) = (bound("least", 0.0)?, bound("most", 100.0)?);
    if least >= most {
        return Err("The least of a gauge or bar is below its most.".into());
    }
    Ok((least, most, coloured(w, least, most)?))
}

/// The coloured `ranges` of a look, each beginning from `least` to `most`, by where they begin.
pub(super) fn coloured(w: &Map<String, Value>, least: f64, most: f64) -> Result<Vec<Value>, String> {
    let ranges = match w.get("ranges") {
        None | Some(Value::Null) => &[][..],
        Some(v) => v.as_array().filter(|r| r.len() <= RANGES_AT_MOST).map(Vec::as_slice).ok_or_else(|| format!("A gauge or bar has at most {RANGES_AT_MOST} coloured ranges."))?,
    };
    let mut kept = vec![];
    for range in ranges {
        let from = range.get("from").and_then(Value::as_f64).filter(|n| (least..=most).contains(n)).ok_or("A coloured range begins between the least and the most of its gauge or bar.")?;
        let colour = range.get("colour").filter(|c| !c.is_null()).ok_or("A coloured range needs its colour.")?;
        kept.push((from, point_colour(Some(colour), "grey")?));
    }
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(kept.into_iter().map(|(from, colour)| json!({ "from": from, "colour": colour })).collect())
}

fn lines_refused() -> String {
    format!("A chart shows 1 to {READ_AT_MOST} lines: data points and statistics together.")
}

/// A list of a Chart widget: empty when left out, no longer than the lines of a chart.
fn chart_list<'a>(w: &'a Map<String, Value>, key: &str) -> Result<&'a [Value], String> {
    match w.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(v) => v.as_array().filter(|a| a.len() <= READ_AT_MOST).map(Vec::as_slice).ok_or_else(lines_refused),
    }
}

/// One source of statistics of a chart, `{what, of}`: `of` none for all together, else ids, each once.
fn source(s: &Value) -> Result<(&'static str, Option<Vec<String>>), String> {
    let s = s.as_object().ok_or("A source of statistics is an object.")?;
    let measure = s.get("what").and_then(Value::as_str).and_then(statistics::measure).ok_or("These statistics are not known.")?;
    let of = match s.get("of") {
        None | Some(Value::Null) => None,
        Some(_) if measure.of == Of::Nothing => return Err("These statistics are of the whole system: there is nothing to choose.".into()),
        Some(v) => {
            let named = v.as_array().filter(|a| !a.is_empty()).ok_or("A source of statistics names its things, or all of them.")?;
            if named.len() > READ_AT_MOST {
                return Err(lines_refused());
            }
            let mut ids: Vec<String> = vec![];
            for id in named {
                let id = id.as_str().and_then(|id| measure.of.id(id)).ok_or("A chart names the things of its statistics by their ids.")?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            Some(ids)
        }
    };
    Ok((measure.what, of))
}

/// One widget as it is kept: only the keys of its kind.
fn widget(w: &Value, own_host: Option<&str>) -> Result<Value, String> {
    let w = w.as_object().ok_or("A widget is an object.")?;
    let (x, y) = (number(w, "x", 0, COLS - 1, 0)?, number(w, "y", 0, ROWS - 1, 0)?);
    let (wide, high) = (number(w, "w", 1, COLS, 4)?, number(w, "h", 1, ROWS, 4)?);
    if x + wide > COLS || y + high > ROWS {
        return Err("A widget lies outside its dashboard.".into());
    }
    let id = w.get("id").and_then(Value::as_str).filter(|s| (1..=36).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).map(str::to_string).unwrap_or_else(|| Uuid::new_v4().simple().to_string()[..8].to_string());
    let kind = w.get("kind").and_then(Value::as_str).unwrap_or("");
    let mut out = json!({ "id": id, "kind": kind, "x": x, "y": y, "w": wide, "h": high });
    let o = out.as_object_mut().expect("an object");
    let mut put = |k: &str, v: Value| { o.insert(k.into(), v); };
    let size = || -> Result<Value, String> {
        let s = w.get("size").and_then(Value::as_str).unwrap_or("small");
        SIZES.iter().find(|x| **x == s).map(|x| json!(x)).ok_or_else(|| "A text is small, medium or large.".to_string())
    };
    match kind {
        "button" => {
            put("text", json!(text(w, "text", 60, true)?));
            put("size", size()?);
            let colour = w.get("colour").and_then(Value::as_str).unwrap_or("grey");
            put("colour", json!(COLOURS.iter().find(|c| **c == colour).ok_or("A button has one of the colours offered.")?));
            put("ask", json!(text(w, "ask", 200, false)?));
            let action = w.get("action").and_then(Value::as_object).ok_or("A button needs something to do.")?;
            let does = match action.get("kind").and_then(Value::as_str) {
                Some("event") => json!({ "kind": "event", "id": id_of(action.get("id"))? }),
                Some("output") => {
                    let how = action.get("how").and_then(Value::as_str).filter(|h| ["activate", "deactivate", "trigger"].contains(h)).ok_or("An output is activated, deactivated or triggered.")?;
                    json!({ "kind": "output", "id": id_of(action.get("id"))?, "how": how })
                }
                _ => return Err("A button triggers a user-defined event or switches an output.".into()),
            };
            let mut does = does;
            does["name"] = json!(text(action, "name", 200, false)?);
            put("action", does);
        }
        "clock" => {
            put("note", json!(text(w, "note", 200, false)?));
            put("size", size()?);
            put("seconds", json!(w.get("seconds").and_then(Value::as_bool).unwrap_or(false)));
            put("date", json!(w.get("date").and_then(Value::as_bool).unwrap_or(true)));
        }
        "alarms" => put("most", json!(number(w, "most", 1, 20, 6)?)),
        "state" => {
            let of = w.get("of").and_then(Value::as_str).filter(|s| ["recorders", "cameras"].contains(s)).ok_or("A state widget shows recording servers or cameras.")?;
            put("of", json!(of));
        }
        "io" => {
            let devices = w.get("devices").and_then(Value::as_array).ok_or("An inputs and outputs widget names its inputs and outputs.")?;
            if devices.is_empty() || devices.len() > DEVICES_AT_MOST {
                return Err(format!("An inputs and outputs widget shows 1 to {DEVICES_AT_MOST} inputs and outputs."));
            }
            let mut kept: Vec<Value> = vec![];
            for d in devices {
                let d = d.as_object().ok_or("An input or output is an object.")?;
                let kind = d.get("kind").and_then(Value::as_str).filter(|k| ["input", "output"].contains(k)).ok_or("An inputs and outputs widget shows inputs and outputs.")?;
                let id = d.get("id").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or("An input or output is named by its id.")?;
                if !kept.iter().any(|k| k["id"] == id) {
                    kept.push(json!({ "kind": kind, "id": id, "name": text(d, "name", 200, false)? }));
                }
            }
            put("devices", json!(kept));
        }
        "point" => {
            let point = w.get("point").and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("A data point widget shows a data point.")?;
            put("point", json!(point.to_string()));
            put("label", json!(text(w, "label", 60, false)?));
            put("decimals", json!(number(w, "decimals", 0, 3, 0)?));
            let look = match w.get("look") {
                None | Some(Value::Null) => "number",
                Some(v) => v.as_str().and_then(|l| LOOKS.iter().find(|x| **x == l)).copied().ok_or("A data point is shown as a number, gauge, bar, lamp, icon or text.")?,
            };
            put("look", json!(look));
            match look {
                "gauge" | "bar" => {
                    let (least, most, ranges) = scale(w)?;
                    put("least", json!(least));
                    put("most", json!(most));
                    put("ranges", json!(ranges));
                }
                "lamp" | "icon" => {
                    put("onColour", json!(point_colour(w.get("onColour"), "green")?));
                    put("offColour", json!(point_colour(w.get("offColour"), "grey")?));
                    for (key, default) in [("onWord", "On"), ("offWord", "Off")] {
                        let word = text(w, key, WORD_AT_MOST, false)?;
                        put(key, json!(if word.is_empty() { default.to_string() } else { word }));
                    }
                    if look == "icon" {
                        put("icon", json!(point_icon(w.get("icon"))?));
                    }
                }
                _ => {}
            }
        }
        "chart" => {
            let mut points: Vec<String> = vec![];
            for p in chart_list(w, "points")? {
                let point = p.as_str().and_then(|s| Uuid::parse_str(s.trim()).ok()).ok_or("A chart names its data points by their ids.")?.to_string();
                if !points.contains(&point) {
                    points.push(point);
                }
            }
            // A line each: a data point, all together of a measure, and each thing of a list.
            let mut lines = points.len();
            let (mut stats, mut seen) = (vec![], vec![]);
            for s in chart_list(w, "stats")? {
                let (what, of) = source(s)?;
                let mut sorted = of.clone();
                if let Some(ids) = &mut sorted {
                    ids.sort();
                }
                if !seen.contains(&(what, sorted.clone())) {
                    seen.push((what, sorted));
                    lines += of.as_ref().map_or(1, Vec::len);
                    stats.push(json!({ "what": what, "of": of }));
                }
            }
            if !(1..=READ_AT_MOST).contains(&lines) {
                return Err(lines_refused());
            }
            put("points", json!(points));
            if !stats.is_empty() {
                put("stats", json!(stats));
            }
            for (key, offered, refused) in [("look", &CHART_LOOKS[..], "A chart is drawn as a line, steps, an area or bars."), ("range", &CHART_RANGES[..], "A chart shows an hour, a day, a week, a month or a year.")] {
                let chosen = match w.get(key) {
                    None | Some(Value::Null) => offered[0],
                    Some(v) => v.as_str().and_then(|l| offered.iter().find(|x| **x == l)).copied().ok_or(refused)?,
                };
                put(key, json!(chosen));
            }
            put("label", json!(text(w, "label", 60, false)?));
            // The names of its lines above the drawing are shown unless this says otherwise.
            match w.get("hideLegend") {
                None | Some(Value::Null | Value::Bool(false)) => {}
                Some(Value::Bool(true)) => put("hideLegend", json!(true)),
                Some(_) => return Err("The legend of a chart is shown or hidden.".into()),
            }
        }
        "image" => {
            match w.get("picture").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                Some(p) => put("picture", json!(picture(p)?)),
                None => {
                    put("url", json!(address(w.get("url").and_then(Value::as_str).unwrap_or(""), own_host)?));
                    put("every", json!(number(w, "every", 5, 3600, 30)?));
                }
            }
            put("title", json!(text(w, "title", 60, false)?));
        }
        _ => return Err("This kind of widget is not known.".into()),
    }
    Ok(out)
}

/// A picture uploaded into an image widget, checked: `data:<kind>;base64,<base64>` of a raster kind, not too large.
fn picture(p: &str) -> Result<String, String> {
    let (head, body) = p.strip_prefix("data:").and_then(|r| r.split_once(";base64,")).ok_or("A picture is uploaded as a PNG, JPEG, WebP or GIF.")?;
    if !PICTURE_KINDS.contains(&head) {
        return Err("A picture is uploaded as a PNG, JPEG, WebP or GIF.".into());
    }
    if body.len() > PICTURE_AT_MOST {
        return Err("This picture is too large.".into());
    }
    if body.is_empty() || !body.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) {
        return Err("This picture cannot be read.".into());
    }
    Ok(p.to_string())
}

/// A dashboard as it is kept: `{v: 1, widgets: [...]}`, every widget checked, none over another.
pub fn checked(v: &Value, own_host: Option<&str>) -> Result<Value, String> {
    let widgets = v.get("widgets").and_then(Value::as_array).ok_or("A dashboard holds a list of widgets.")?;
    if widgets.len() > WIDGETS_AT_MOST {
        return Err(format!("A dashboard holds at most {WIDGETS_AT_MOST} widgets."));
    }
    let widgets: Vec<Value> = widgets.iter().map(|w| widget(w, own_host)).collect::<Result<_, _>>()?;
    let mut taken = vec![false; (COLS * ROWS) as usize];
    for w in &widgets {
        let at = |k: &str| w[k].as_u64().unwrap_or(0);
        for y in at("y")..at("y") + at("h") {
            for x in at("x")..at("x") + at("w") {
                let cell = &mut taken[(y * COLS + x) as usize];
                if *cell {
                    return Err("Two widgets of a dashboard lie over each other.".into());
                }
                *cell = true;
            }
        }
    }
    let out = json!({ "v": 1, "widgets": widgets });
    if out.to_string().len() > BYTES_AT_MOST {
        return Err("This dashboard is too large.".into());
    }
    Ok(out)
}

/// The cell of a view of XProtect that shows a dashboard: its id only, as a plug-in's cell is written (6.13).
pub fn item(id: &str, client: &str, dashboard: &Uuid) -> String {
    let inner = Uuid::new_v4();
    format!("<viewitem id=\"{id}\" displayname=\"OpenXClient dashboard\" shortcut=\"\" type=\"{PLATFORM_ITEM}\" smartClientId=\"{client}\"><iteminfo id=\"{inner}\" displayname=\"OpenXClient dashboard\" type=\"{PLATFORM_ITEM}\"><viewitem id=\"{inner}\" type=\"{DASHBOARD_ITEM}\"><properties><property name=\"dashboardId\" value=\"{dashboard}\" /></properties></viewitem></iteminfo><properties /></viewitem>")
}

/// The dashboard a view item names: None when the item is no dashboard's; `Some(None)` when it is one
/// that names none (a whole dashboard of an earlier build, which is kept as it is and shown as gone).
pub fn reference(xml: &str) -> Option<Option<Uuid>> {
    if !xml.contains(DASHBOARD_ITEM) {
        return None;
    }
    let doc = roxmltree::Document::parse(xml).ok();
    Some(doc.as_ref().and_then(|d| d.descendants().find(|n| n.has_tag_name("viewitem") && n.attribute("type") == Some(DASHBOARD_ITEM)))
        .and_then(|n| n.descendants().find(|p| p.has_tag_name("property") && p.attribute("name") == Some("dashboardId")))
        .and_then(|p| p.attribute("value"))
        .and_then(|v| Uuid::parse_str(v.trim()).ok()))
}

/// The host the page was opened with: a dashboard never shows a page of it. Over HTTP/2 a browser sends no `Host`:
/// the host is the authority of the address, as `same_origin` reads it.
pub(super) fn own_host(uri: &Uri, headers: &HeaderMap) -> Option<String> {
    let host = uri.authority().map(|a| a.as_str()).or_else(|| headers.get(axum::http::header::HOST).and_then(|v| v.to_str().ok()))?;
    let host = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")) } else { host.split(':').next().map(str::to_string) };
    host.filter(|h| !h.is_empty())
}

// ---------- who sees one

/// The roles (ids, small letters) of the user the dashboards are shown to; None for an administrator,
/// who sees every one. Read with the login of the service, whoever asks (5.2); while that is away, with
/// the user's own. Only members of a role by their own account: one through a Windows group is not named.
pub(super) async fn roles_of(app: &App, me: &Me) -> Result<Option<HashSet<String>>, ApiError> {
    if me.is_admin() {
        return Ok(None);
    }
    let all = match app.conn.memberships().await {
        Ok(all) => all,
        Err(_) => me.memberships(app).await?,
    };
    let sid = me.sid().to_uppercase();
    Ok(Some(all.into_iter().filter(|m| m.sid == sid).map(|m| m.role_id.to_lowercase()).collect()))
}

/// Whether a user of the roles `mine` (`roles_of`; None for an administrator) sees what is shared with the roles `with`.
pub(super) fn shares(mine: &Option<HashSet<String>>, with: &[String]) -> bool {
    mine.as_ref().is_none_or(|mine| with.iter().any(|r| mine.contains(r)))
}

/// `GET /api/viewing/dashboards`: the dashboards this user sees, without their widgets.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "dashboards shown", SHOWN_A_MINUTE)?;
    let roles = roles_of(&app, &me).await?;
    let store = app.store.clone();
    let heads = tokio::task::spawn_blocking(move || store.dashboard_heads()).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboards could not be read"))?;
    let items: Vec<Value> = heads.into_iter().filter(|(_, _, of)| shares(&roles, of)).map(|(id, name, _)| json!({ "id": id, "name": name })).collect();
    Ok(Json(json!({ "items": items })))
}

/// The dashboard this user asks for: 404 when it is gone, 403 when it is not shared with them.
async fn shared_to(app: &App, me: &Me, id: Uuid) -> Result<Dashboard, ApiError> {
    let store = app.store.clone();
    let d = tokio::task::spawn_blocking(move || store.dashboard(id)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The dashboard could not be read"))?.ok_or_else(|| not_found(WHAT))?;
    if !shares(&roles_of(app, me).await?, &d.roles) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_SHARED));
    }
    Ok(d)
}

/// `GET /api/viewing/dashboards/{id}`: one dashboard to draw. 404 when it is gone, 403 when it is
/// not shared with this user: a cell of a view says which.
pub async fn seen_one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "dashboards shown", SHOWN_A_MINUTE)?;
    let d = shared_to(&app, &me, id).await?;
    let seen = me.sees(&app, false).await;
    Ok(Json(json!({ "id": d.id, "name": d.name, "widgets": for_viewer(d.widgets, seen.as_deref()) })))
}

/// `GET /api/viewing/dashboards/{id}/points`: the values of the data points its widgets name, for who sees it;
/// with `at=<ms>` as they were then.
pub async fn seen_points(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "data point values of dashboards", VALUES_A_MINUTE)?;
    let d = shared_to(&app, &me, id).await?;
    let Some(at) = q.get("at") else { return Ok(values_of(&app, named_points(&d.widgets))) };
    let now = Utc::now().timestamp();
    let at = moment_at(at, now).map_err(bad)?;
    values_then(&app, named_points(&d.widgets).filter_map(|p| Uuid::parse_str(p).ok()).collect(), at, now).await
}

/// `GET /api/viewing/dashboards/{id}/history`: what the data points of its charts were over a range, for who sees
/// it. Another id is left out: a page may ask with an older copy of the dashboard.
pub async fn seen_history(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, HISTORY, VALUES_A_MINUTE)?;
    let d = shared_to(&app, &me, id).await?;
    let mut asked = wanted(&q, Utc::now().timestamp()).map_err(bad)?;
    let charted: HashSet<Uuid> = d.widgets.iter().filter(|w| w["kind"] == "chart").flat_map(|w| named_points(std::slice::from_ref(w))).filter_map(|p| Uuid::parse_str(p).ok()).collect();
    asked.ids.retain(|p| charted.contains(p));
    history_of(&app, asked).await
}

/// `GET /api/viewing/dashboards/{id}/statistics/{part}`: as `GET /api/statistics/{part}`, for who sees the
/// dashboard, of what its charts name alone. Counted with the readings of the history of data points.
pub async fn seen_statistics(State(app): State<App>, Extension(me): Extension<Me>, Path((id, part)): Path<(Uuid, String)>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, HISTORY, VALUES_A_MINUTE)?;
    let d = shared_to(&app, &me, id).await?;
    statistics::of_charts(&app, &d.widgets, &part, &q).await
}

/// The data points the widgets name: of a Data point widget its one, of a Chart widget its list.
pub(super) fn named_points(widgets: &[Value]) -> impl Iterator<Item = &str> {
    widgets.iter().flat_map(|w| w["point"].as_str().into_iter().chain(w["points"].as_array().into_iter().flatten().filter_map(Value::as_str)))
}

/// What a viewer who is no administrator (`seen`, what Milestone lets them read) gets of the widgets: the inputs
/// and outputs of an Inputs and outputs widget they may read, and a button without the name of what it triggers
/// or switches, which they may not be allowed to see. The button still acts: Milestone decides with their login.
fn for_viewer(widgets: Vec<Value>, seen: Option<&crate::milestone::Visible>) -> Vec<Value> {
    let Some(seen) = seen else { return widgets };
    widgets.into_iter().map(|mut w| {
        if let Some(action) = w.get_mut("action").and_then(Value::as_object_mut) {
            action.remove("name");
        }
        if let Some(devices) = w.get_mut("devices").and_then(Value::as_array_mut) {
            devices.retain(|d| {
                let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_lowercase();
                match d.get("kind").and_then(Value::as_str) {
                    Some("input") => seen.inputs.contains(&id),
                    Some("output") => seen.outputs.contains(&id),
                    _ => false,
                }
            });
        }
        w
    }).collect()
}

/// The dashboards a save of a view puts into its cells: each must be there and shared with who saves
/// it (a dashboard grants nothing, and nobody puts in one they do not see). Answers their names.
pub(super) async fn put_in(app: &App, me: &Me, ids: &[Uuid]) -> Result<Vec<String>, ApiError> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let roles = roles_of(app, me).await?;
    ids.iter().map(|id| {
        let d = app.store.dashboard(*id).ok_or_else(|| not_found(WHAT))?;
        if shares(&roles, &d.roles) { Ok(d.name) } else { Err(fail(StatusCode::FORBIDDEN, NOT_SHARED)) }
    }).collect()
}

// ---------- made and changed by administrators

/// What a page sends of a dashboard; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Asked {
    name: Option<String>,
    roles: Option<Vec<String>>,
    widgets: Option<Vec<Value>>,
    /// When it was last written as the page read it: a change of somebody else since is a conflict.
    modified: Option<DateTime<Utc>>,
}

/// The names of Milestone's roles by id in small letters, read with the administrator's own login.
pub(super) async fn role_names(app: &App, me: &Me) -> Result<HashMap<String, String>, ApiError> {
    Ok(me.roles(app).await?.into_iter().map(|r| (r.id.to_lowercase(), r.name)).collect())
}

/// The roles something of ours (`a` dashboard, `this` dashboard in the sentences) is shared with, as asked or as before.
/// A role that went from Milestone meanwhile goes from it; one it never had is refused.
pub(super) fn shared_with(asked: Option<Vec<String>>, before: &[String], names: &HashMap<String, String>, a: &str, this: &str) -> Result<Vec<String>, ApiError> {
    let mut roles: Vec<String> = vec![];
    for r in asked.unwrap_or_else(|| before.to_vec()) {
        if roles.len() >= ROLES_AT_MOST {
            return Err(bad(format!("{a} names at most {ROLES_AT_MOST} roles.")));
        }
        let id = Uuid::parse_str(r.trim()).map(|u| u.to_string()).map_err(|_| bad("A role is named by its id."))?;
        if !names.contains_key(&id) && !before.contains(&id) {
            return Err(bad(format!("A role of this {this} is not known to Milestone. Choose it again.")));
        }
        if names.contains_key(&id) && !roles.contains(&id) {
            roles.push(id);
        }
    }
    Ok(roles)
}

/// What was asked, checked, over what was there before: a name, roles Milestone has, the
/// widgets.
fn shaped(asked: Asked, before: &Dashboard, names: &HashMap<String, String>, own_host: Option<&str>) -> Result<Dashboard, ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "A dashboard", NAME_AT_MOST)?;
    let roles = shared_with(asked.roles, &before.roles, names, "A dashboard", "dashboard")?;
    let widgets = match asked.widgets {
        None => before.widgets.clone(),
        Some(list) => checked(&json!({ "widgets": list }), own_host).map_err(bad)?["widgets"].as_array().cloned().unwrap_or_default(),
    };
    Ok(Dashboard { id: before.id, name, roles, widgets, modified: before.modified, grid: Dashboard::GRID })
}

/// Whether the data points its widgets show may be shown on a dashboard.
fn points_fit(app: &App, d: &Dashboard) -> Result<(), ApiError> {
    let named = named_points(&d.widgets).filter_map(|p| p.parse().ok());
    app.points.may_show(named, Use::Dashboard).map_err(bad)
}

/// A widget in words, for Activity: "button “Gate”", "image from example.com".
fn widget_words(w: &Value) -> String {
    let s = |k: &str| w[k].as_str().unwrap_or("").to_string();
    let host = || reqwest::Url::parse(&s("url")).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    match s("kind").as_str() {
        "button" => format!("button “{}”", s("text")),
        "state" => format!("state of {}", if s("of") == "cameras" { "cameras" } else { "recording servers" }),
        "io" => format!("inputs and outputs ({})", w["devices"].as_array().map_or(0, Vec::len)),
        "image" if !s("picture").is_empty() => "image (uploaded)".into(),
        "point" if s("label").is_empty() => "data point".into(),
        "point" => format!("data point “{}”", s("label")),
        "chart" if !s("label").is_empty() => format!("chart “{}”", s("label")),
        "image" => format!("image from {}", host()),
        kind => kind.to_string(),
    }
}

/// Who sees something shared with `roles`, in words for Activity.
pub(super) fn seen_by(roles: &[String], names: &HashMap<String, String>) -> String {
    if roles.is_empty() {
        return "administrators only".into();
    }
    roles.iter().map(|r| names.get(r).cloned().unwrap_or_else(|| r.clone())).collect::<Vec<_>>().join(", ")
}

/// A dashboard in words, for Activity: "seen by Guards, Night; 3 widgets".
fn words(d: &Dashboard, names: &HashMap<String, String>) -> String {
    format!("seen by {}; {}", seen_by(&d.roles, names), counted(d.widgets.len(), "widget"))
}

/// What a change changed, in words.
fn changes(before: &Dashboard, after: &Dashboard, names: &HashMap<String, String>) -> Vec<String> {
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(from_to("name", &before.name, &after.name));
    }
    if before.roles != after.roles {
        parts.push(from_to("seen by", &seen_by(&before.roles, names), &seen_by(&after.roles, names)));
    }
    if before.widgets != after.widgets {
        let list = |d: &Dashboard| d.widgets.iter().map(widget_words).collect::<Vec<_>>().join(", ");
        let (old, new) = (list(before), list(after));
        parts.push(if old == new { "widgets: placed or set anew".to_string() } else { from_to("widgets", &old, &new) });
    }
    parts
}

/// Writes a new dashboard, unless there are as many as there may be or one has its name.
fn write_new(app: &App, d: &mut Dashboard) -> Result<(), ApiError> {
    let _editing = app.store.editing();
    let all = app.store.dashboards();
    if all.len() >= DASHBOARDS_AT_MOST {
        return Err(conflict(format!("There are {DASHBOARDS_AT_MOST} dashboards already, the most there may be.")));
    }
    if all.iter().any(|x| x.name.eq_ignore_ascii_case(&d.name)) {
        return Err(conflict(format!("A dashboard named “{}” exists already.", d.name)));
    }
    kept(app.store.try_save_dashboard(d))
}

/// `GET /api/viewitems/dashboards`: every dashboard, with the names of Milestone's roles.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "items": app.store.dashboards(), "names": names })))
}

/// `GET /api/viewitems/dashboards/{id}`: one dashboard, with the names of Milestone's roles.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    let d = app.store.dashboard(id).ok_or_else(|| not_found(WHAT))?;
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "dashboard": d, "names": names })))
}

/// `POST /api/viewitems/dashboards`: a new dashboard.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "dashboard changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "A dashboard", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Dashboard created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut d = shaped(asked, &Dashboard::default(), &names, own_host(&uri, &headers).as_deref()).map_err(refused)?;
    points_fit(&app, &d).map_err(refused)?;
    let written = write_new(&app, &mut d);
    note(&app, &who, "Dashboard created", &format!("{}: {}", d.name, words(&d, &names)), &written);
    written?;
    Ok(Json(json!(d)))
}

/// `PUT /api/viewitems/dashboards/{id}`: a dashboard changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "dashboard changes", CHANGES_A_MINUTE)?;
    let before = app.store.dashboard(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Dashboard changed", &before.name, &e); e };
    super::unchanged_since(asked.modified, before.modified, WHAT, OPEN_AGAIN).map_err(refused)?;
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut d = shaped(asked, &before, &names, own_host(&uri, &headers).as_deref()).map_err(refused)?;
    points_fit(&app, &d).map_err(refused)?;
    let parts = changes(&before, &d, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // Milestone was asked meanwhile: what is written goes by the dashboards as they are now.
    let written = {
        let _editing = app.store.editing();
        let all = app.store.dashboards();
        match all.iter().find(|x| x.id == id) {
            None => Err(not_found(WHAT)),
            Some(now) if now.modified != before.modified => Err(changed_meanwhile(WHAT)),
            _ if all.iter().any(|x| x.id != id && x.name.eq_ignore_ascii_case(&d.name)) => Err(conflict(format!("A dashboard named “{}” exists already.", d.name))),
            _ => kept(app.store.try_save_dashboard(&mut d)),
        }
    };
    note(&app, &who, "Dashboard changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(json!(d)))
}

#[derive(Deserialize)]
pub struct CopyAsked {
    name: Option<String>,
}

/// `POST /api/viewitems/dashboards/{id}/copy`: a copy under another name, seen by the same roles.
pub async fn copy(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<CopyAsked>) -> R {
    not_too_often(&me.user, "dashboard changes", CHANGES_A_MINUTE)?;
    let from = app.store.dashboard(id).ok_or_else(|| not_found(WHAT))?;
    let name = name_of(asked.name.as_deref(), "A dashboard", NAME_AT_MOST).inspect_err(|e| note_refused(&app, &who, "Dashboard copied", &from.name, e))?;
    let mut d = Dashboard { id: Uuid::new_v4(), name, ..from.clone() };
    let written = write_new(&app, &mut d);
    note(&app, &who, "Dashboard copied", &format!("{} → {}", from.name, d.name), &written);
    written?;
    Ok(Json(json!(d)))
}

/// `DELETE /api/viewitems/dashboards/{id}`. Cells of views that name it say it is gone.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "dashboard changes", CHANGES_A_MINUTE)?;
    // Under the lock of a change: one that read it before would write it back.
    let (d, written) = {
        let _editing = app.store.editing();
        let d = app.store.dashboard(id).ok_or_else(|| not_found(WHAT))?;
        (d, kept(app.store.try_delete_dashboard(id)))
    };
    note(&app, &who, "Dashboard deleted", &d.name, &written);
    written?;
    super::done()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(w: Value) -> Result<Value, String> {
        checked(&json!({ "widgets": [w] }), Some("oxc.example"))
    }

    #[test]
    fn a_picture_address_of_this_computer_is_refused_in_every_spelling() {
        for here in ["https://127.0.0.1/a.png", "https://localhost/a.png", "https://[::1]/a.png", "https://[::ffff:127.0.0.1]/a.png", "https://[::ffff:7f00:1]/a.png", "https://ops.example/a.png"] {
            assert!(address(here, Some("ops.example")).is_err(), "{here}");
        }
        assert!(address("https://radar.example/now.png", Some("ops.example")).is_ok());
    }

    #[test]
    fn a_dashboard_keeps_only_the_keys_of_its_widgets() {
        let d = checked(&json!({ "v": 1, "extra": 1, "widgets": [
            { "id": "a1", "kind": "button", "x": 0, "y": 0, "w": 6, "h": 4, "text": "Gate \"open\" <b>&", "colour": "red", "ask": "Sure?", "action": { "kind": "event", "id": "6EB95DD6-7CCC-4BCE-99F8-AF0D0B582D77", "name": "Gate", "more": 1 }, "onclick": "x" },
            { "kind": "clock", "x": 6, "y": 0, "w": 6, "h": 4, "note": "Night shift" },
            { "kind": "image", "x": 0, "y": 4, "w": 24, "h": 20, "url": "https://example.com/a?b=1&c=<2>", "title": "Departures", "every": 60 } ] }), Some("oxc.example")).unwrap();
        assert!(d.get("extra").is_none() && d["widgets"][0].get("onclick").is_none() && d["widgets"][0]["action"].get("more").is_none());
        assert_eq!(d["widgets"][0]["action"]["id"], "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77");
        assert_eq!(d["widgets"][0]["text"], "Gate \"open\" <b>&");
    }

    #[test]
    fn a_viewer_who_is_no_administrator_gets_no_name_of_a_target_and_only_the_inputs_and_outputs_they_may_read() {
        let widgets = vec![
            json!({ "kind": "button", "action": { "kind": "output", "id": "o1", "how": "trigger", "name": "Vault door" } }),
            json!({ "kind": "io", "devices": [{ "kind": "input", "id": "i1", "name": "Hall" }, { "kind": "input", "id": "i2", "name": "Vault" }, { "kind": "output", "id": "o1", "name": "Vault door" }, { "kind": "output", "id": "o2", "name": "Siren" }] }),
        ];
        let set = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect();
        let seen = crate::milestone::Visible { inputs: set(&["i1"]), outputs: set(&["o2"]), ..Default::default() };
        let shown = for_viewer(widgets.clone(), Some(&seen));
        assert_eq!(shown[0]["action"], json!({ "kind": "output", "id": "o1", "how": "trigger" }));
        assert_eq!(shown[1]["devices"], json!([{ "kind": "input", "id": "i1", "name": "Hall" }, { "kind": "output", "id": "o2", "name": "Siren" }]));
        // An administrator gets them as they are kept.
        assert_eq!(for_viewer(widgets.clone(), None), widgets);
    }

    #[test]
    fn the_host_the_page_was_opened_with_is_known_over_http2_without_a_host_header() {
        let none = HeaderMap::new();
        let mut host = HeaderMap::new();
        host.insert(axum::http::header::HOST, "vms.example:5290".parse().unwrap());
        // Over HTTP/2 the host is the authority of the address, and there is no Host header.
        assert_eq!(own_host(&"https://vms.example:5290/api/viewing/xprotect/views/x".parse().unwrap(), &none).as_deref(), Some("vms.example"));
        assert_eq!(own_host(&"https://[2001:db8::1]:5290/api".parse().unwrap(), &none).as_deref(), Some("[2001:db8::1]"));
        assert_eq!(own_host(&"/api/viewing".parse().unwrap(), &host).as_deref(), Some("vms.example"));
        assert_eq!(own_host(&"/api/viewing".parse().unwrap(), &none), None);
    }

    #[test]
    fn a_cell_of_a_view_names_its_dashboard_by_id_only_and_the_whole_one_of_an_earlier_build_names_none() {
        let id = Uuid::new_v4();
        let xml = item("i", "c", &id);
        assert!(xml.contains(DASHBOARD_ITEM) && !xml.contains("widgets"), "{xml}");
        assert_eq!(reference(&xml), Some(Some(id)));
        assert_eq!(reference("<viewitem type=\"x.CameraViewItem\" />"), None);
        let earlier = format!("<viewitem id=\"i\" type=\"{PLATFORM_ITEM}\"><iteminfo><viewitem type=\"{DASHBOARD_ITEM}\"><properties><property name=\"dashboard\" value=\"{{&quot;v&quot;:1,&quot;widgets&quot;:[]}}\" /></properties></viewitem></iteminfo></viewitem>");
        assert_eq!(reference(&earlier), Some(None));
    }

    #[test]
    fn a_dashboard_refuses_what_could_leave_its_place_and_has_no_web_page() {
        for url in ["http://example.com/", "javascript:alert(1)", "https://user:pw@example.com/", "https://localhost/", "https://127.0.0.1:5290/", "https://[::1]/", "https://OXC.example./", "https://x.localhost/", "data:text/html,x", "https://"] {
            assert!(one(json!({ "kind": "image", "url": url })).is_err(), "{url}");
        }
        assert!(one(json!({ "kind": "image", "url": "https://example.com/" })).is_ok());
        assert!(one(json!({ "kind": "web", "url": "https://example.com/" })).is_err(), "no web page (4.5)");
        assert!(one(json!({ "kind": "clock", "x": 44, "w": 6 })).is_err(), "outside");
        assert!(one(json!({ "kind": "script" })).is_err());
        assert!(one(json!({ "kind": "button", "text": "x", "colour": "pink", "action": { "kind": "event", "id": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77" } })).is_err());
        assert!(one(json!({ "kind": "button", "text": "x", "action": { "kind": "rule", "id": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77" } })).is_err());
        assert!(one(json!({ "kind": "clock", "note": "a\nb" })).is_err());
        assert!(one(json!({ "kind": "clock", "size": "huge" })).is_err());
        assert_eq!(one(json!({ "kind": "clock", "size": "large" })).unwrap()["widgets"][0]["size"], "large");
        assert_eq!(one(json!({ "kind": "clock" })).unwrap()["widgets"][0]["size"], "small");
        let two = json!({ "widgets": [{ "kind": "clock" }, { "kind": "clock", "x": 3, "y": 3 }] });
        assert!(checked(&two, None).is_err(), "over each other");
        let many = json!({ "widgets": (0..41).map(|i| json!({ "kind": "clock", "x": i % 24, "y": i / 24, "w": 1, "h": 1 })).collect::<Vec<_>>() });
        assert!(checked(&many, None).is_err());
    }

    #[test]
    fn a_data_point_widget_names_its_point_by_id_with_a_short_label_and_up_to_three_decimals() {
        const POINT: &str = "55555555-0000-4000-8000-00000000000A";
        let made = one(json!({ "kind": "point", "point": POINT, "label": " Cars <b>\"in\"</b> ", "decimals": 2, "more": 1 })).unwrap()["widgets"][0].clone();
        assert_eq!((&made["point"], &made["label"], &made["decimals"], made.get("more")), (&json!(POINT.to_lowercase()), &json!("Cars <b>\"in\"</b>"), &json!(2), None));
        let bare = one(json!({ "kind": "point", "point": POINT })).unwrap()["widgets"][0].clone();
        assert_eq!((&bare["label"], &bare["decimals"]), (&json!(""), &json!(0)));
        assert_eq!((widget_words(&made), widget_words(&bare)), ("data point “Cars <b>\"in\"</b>”".to_string(), "data point".to_string()));
        for none in [json!(null), json!(""), json!("cars"), json!(5)] {
            assert_eq!(one(json!({ "kind": "point", "point": none })), Err("A data point widget shows a data point.".to_string()), "{none}");
        }
        assert!(one(json!({ "kind": "point", "point": POINT, "label": "x".repeat(60) })).is_ok());
        for bad in [json!({ "label": "x".repeat(61) }), json!({ "label": "a\nb" }), json!({ "decimals": 4 }), json!({ "decimals": -1 }), json!({ "decimals": 1.5 })] {
            let mut w = json!({ "kind": "point", "point": POINT });
            w.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            assert!(one(w).is_err(), "{bad}");
        }
        let kept = vec![made];
        assert_eq!(for_viewer(kept.clone(), Some(&Default::default())), kept, "a viewer gets it as it is kept");
    }

    #[test]
    fn a_data_point_widget_keeps_the_keys_of_its_look_and_no_others() {
        const POINT: &str = "55555555-0000-4000-8000-00000000000a";
        let made = |look: Value| {
            let mut w = json!({ "kind": "point", "point": POINT });
            w.as_object_mut().unwrap().extend(look.as_object().unwrap().clone());
            one(w).map(|d| d["widgets"][0].clone())
        };
        let every = json!({ "least": -5, "most": 5, "ranges": [{ "from": 3, "colour": "red", "more": 1 }, { "from": -5, "colour": "amber" }], "onColour": "blue", "offColour": "red", "onWord": " Open ", "offWord": "", "icon": "door-2" });
        let with = |look: &str| {
            let mut all = every.clone();
            all["look"] = json!(look);
            made(all).unwrap()
        };
        let keys = |w: &Value| w.as_object().unwrap().keys().filter(|k| !["id", "kind", "x", "y", "w", "h", "point", "label", "decimals"].contains(&k.as_str())).cloned().collect::<std::collections::BTreeSet<_>>();
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(made(json!({})).unwrap()["look"], "number");
        for look in ["number", "text"] {
            assert_eq!(keys(&with(look)), set(&["look"]), "{look}");
        }
        for look in ["gauge", "bar"] {
            let w = with(look);
            assert_eq!(keys(&w), set(&["look", "least", "most", "ranges"]), "{look}");
            assert_eq!(w["ranges"], json!([{ "from": -5.0, "colour": "amber" }, { "from": 3.0, "colour": "red" }]));
        }
        let lamp = with("lamp");
        assert_eq!(keys(&lamp), set(&["look", "onColour", "offColour", "onWord", "offWord"]));
        assert_eq!((&lamp["onColour"], &lamp["offColour"], &lamp["onWord"], &lamp["offWord"]), (&json!("blue"), &json!("red"), &json!("Open"), &json!("Off")));
        let icon = with("icon");
        assert_eq!((keys(&icon), &icon["icon"]), (set(&["look", "onColour", "offColour", "onWord", "offWord", "icon"]), &json!("door-2")));
        let bare = made(json!({ "look": "lamp" })).unwrap();
        assert_eq!((&bare["onColour"], &bare["offColour"], &bare["onWord"]), (&json!("green"), &json!("grey"), &json!("On")));
        let bare = made(json!({ "look": "gauge" })).unwrap();
        assert_eq!((&bare["least"], &bare["most"], &bare["ranges"]), (&json!(0.0), &json!(100.0), &json!([])));
        let range = json!({ "from": 1, "colour": "red" });
        for bad in [
            json!({ "look": "dial" }), json!({ "look": 1 }),
            json!({ "look": "gauge", "least": 5, "most": 5 }), json!({ "look": "bar", "least": "0" }), json!({ "look": "gauge", "most": 2e12 }),
            json!({ "look": "gauge", "ranges": [range, range, range, range, range] }), json!({ "look": "gauge", "ranges": 1 }),
            json!({ "look": "gauge", "ranges": [{ "from": 101, "colour": "red" }] }), json!({ "look": "gauge", "ranges": [{ "from": 1, "colour": "orange" }] }), json!({ "look": "gauge", "ranges": [{ "from": 1 }] }),
            json!({ "look": "lamp", "onColour": "orange" }), json!({ "look": "lamp", "offColour": 1 }), json!({ "look": "lamp", "onWord": "x".repeat(21) }), json!({ "look": "lamp", "offWord": "a\nb" }),
            json!({ "look": "icon" }), json!({ "look": "icon", "icon": "Door" }), json!({ "look": "icon", "icon": "<b>" }), json!({ "look": "icon", "icon": "x".repeat(31) }),
        ] {
            assert!(made(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_chart_widget_names_one_to_eight_data_points_and_how_it_draws_them() {
        let point = |i: usize| format!("55555555-0000-4000-8000-{i:012}");
        let made = one(json!({ "kind": "chart", "points": ["55555555-0000-4000-8000-00000000000A", point(1), point(1)], "label": " Cars ", "look": "bars", "range": "week", "decimals": 2 })).unwrap()["widgets"][0].clone();
        assert_eq!((&made["points"], &made["look"], &made["range"], &made["label"], made.get("decimals")), (&json!(["55555555-0000-4000-8000-00000000000a", point(1)]), &json!("bars"), &json!("week"), &json!("Cars"), None), "{made}");
        let bare = one(json!({ "kind": "chart", "points": [point(1)] })).unwrap()["widgets"][0].clone();
        assert_eq!((&bare["look"], &bare["range"], &bare["label"]), (&json!("line"), &json!("day"), &json!("")));
        // The legend is shown unless the widget says it is hidden; nothing else is taken for that.
        assert!(bare.get("hideLegend").is_none());
        assert_eq!(one(json!({ "kind": "chart", "points": [point(1)], "hideLegend": true })).unwrap()["widgets"][0]["hideLegend"], json!(true));
        assert!(one(json!({ "kind": "chart", "points": [point(1)], "hideLegend": false })).unwrap()["widgets"][0].get("hideLegend").is_none());
        assert!(one(json!({ "kind": "chart", "points": [point(1)], "hideLegend": "yes" })).is_err());
        assert_eq!((widget_words(&made), widget_words(&bare)), ("chart “Cars”".to_string(), "chart".to_string()));
        assert_eq!(named_points(&[made, json!({ "kind": "point", "point": "p" }), json!({ "kind": "clock" })]).count(), 3);
        assert!(one(json!({ "kind": "chart", "points": (0..8).map(point).collect::<Vec<_>>() })).is_ok());
        for bad in [json!({}), json!({ "points": [] }), json!({ "points": (0..9).map(point).collect::<Vec<_>>() }), json!({ "points": ["cars"] }), json!({ "points": [1] }), json!({ "points": [point(1)], "look": "pie" }), json!({ "points": [point(1)], "range": 7 }), json!({ "points": [point(1)], "label": "x".repeat(61) })] {
            let mut w = json!({ "kind": "chart" });
            w.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
            assert!(one(w).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_chart_widget_names_statistics_beside_or_instead_of_data_points_eight_lines_at_most() {
        const POINT: &str = "55555555-0000-4000-8000-000000000001";
        let id = |i: usize| format!("66666666-0000-4000-8000-{i:012}");
        let chart = |more: Value| {
            let mut w = json!({ "kind": "chart" });
            w.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            one(w).map(|d| d["widgets"][0].clone())
        };
        let storage = format!("{}:{}", id(1), id(2));
        let made = chart(json!({ "stats": [
            { "what": "people", "of": null, "more": 1 }, { "what": "people" },
            { "what": "bps", "of": [id(1).to_uppercase(), id(2), id(1)] }, { "what": "bps", "of": [id(2), id(1)] },
            { "what": "usage", "of": [storage] }] })).unwrap();
        assert_eq!(made["stats"], json!([{ "what": "people", "of": null }, { "what": "bps", "of": [id(1), id(2)] }, { "what": "usage", "of": [storage] }]), "each once, only its keys");
        assert_eq!(made["points"], json!([]));
        assert_eq!(chart(json!({ "points": [POINT], "stats": [] })).unwrap().get("stats"), None, "kept as before");
        let seven = (0..7).map(id).collect::<Vec<_>>();
        assert!(chart(json!({ "points": [POINT], "stats": [{ "what": "bps", "of": seven }] })).is_ok(), "8 lines");
        let said = "A chart shows 1 to 8 lines: data points and statistics together.".to_string();
        for many in [json!({ "points": [POINT], "stats": [{ "what": "bps", "of": seven }, { "what": "people" }] }), json!({ "stats": [{ "what": "bps", "of": (0..9).map(id).collect::<Vec<_>>() }] }), json!({ "stats": vec![json!({ "what": "people" }); 9] }), json!({ "stats": [] })] {
            assert_eq!(chart(many.clone()), Err(said.clone()), "{many}");
        }
        for bad in [json!("people"), json!({}), json!({ "what": "nothing" }), json!({ "what": "people", "of": [id(1)] }), json!({ "what": "bps", "of": [] }), json!({ "what": "bps", "of": id(1) }), json!({ "what": "bps", "of": ["x y"] }), json!({ "what": "bps", "of": [storage] }), json!({ "what": "usage", "of": [id(1)] })] {
            assert!(chart(json!({ "stats": [bad] })).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_inputs_and_outputs_widget_names_one_to_twenty_inputs_and_outputs_by_id() {
        let d = |kind: &str, i: usize| json!({ "kind": kind, "id": format!("44444444-0000-4000-8000-{i:012}"), "name": format!("Door {i}"), "more": 1 });
        let good = one(json!({ "kind": "io", "x": 0, "y": 0, "w": 16, "h": 10, "devices": [d("input", 1), d("output", 2), { "kind": "input", "id": "44444444-0000-4000-8000-00000000000A".to_string() }, d("input", 1)] })).unwrap()["widgets"][0].clone();
        assert_eq!(good["devices"], json!([
            { "kind": "input", "id": "44444444-0000-4000-8000-000000000001", "name": "Door 1" },
            { "kind": "output", "id": "44444444-0000-4000-8000-000000000002", "name": "Door 2" },
            { "kind": "input", "id": "44444444-0000-4000-8000-00000000000a", "name": "" }]), "each once, in small letters, only its keys");
        assert_eq!(widget_words(&good), "inputs and outputs (3)");
        assert!(one(json!({ "kind": "io", "devices": [] })).is_err(), "none");
        assert!(one(json!({ "kind": "io" })).is_err(), "no list");
        assert!(one(json!({ "kind": "io", "devices": (0..21).map(|i| d("input", i)).collect::<Vec<_>>() })).is_err(), "21");
        assert!(one(json!({ "kind": "io", "devices": (0..20).map(|i| d("output", i)).collect::<Vec<_>>() })).is_ok(), "20");
        assert!(one(json!({ "kind": "io", "devices": [{ "kind": "input", "id": "x" }] })).is_err(), "bad id");
        assert!(one(json!({ "kind": "io", "devices": [{ "kind": "camera", "id": "44444444-0000-4000-8000-000000000001" }] })).is_err(), "bad kind");
        assert!(one(json!({ "kind": "io", "devices": [{ "kind": "input", "id": "44444444-0000-4000-8000-000000000001", "name": "a\nb" }] })).is_err(), "a name on one line");
        assert!(one(json!({ "kind": "io", "devices": ["44444444-0000-4000-8000-000000000001"] })).is_err(), "not an object");
    }

    #[test]
    fn a_dashboard_kept_on_a_grid_of_24_is_read_on_one_of_48_with_its_places_doubled() {
        let kept: Dashboard = serde_json::from_value(json!({ "name": "Old", "widgets": [{ "kind": "clock", "x": 3, "y": 2, "w": 8, "h": 4 }] })).unwrap();
        let today = kept.on_today_grid();
        assert_eq!((today.grid, &today.widgets[0]["x"], &today.widgets[0]["y"], &today.widgets[0]["w"], &today.widgets[0]["h"]), (48, &json!(6), &json!(4), &json!(16), &json!(8)));
        assert_eq!(today.clone().on_today_grid().widgets, today.widgets, "once only");
        assert!(checked(&json!({ "widgets": today.widgets }), None).is_ok());
    }

    #[test]
    fn an_uploaded_picture_is_a_raster_picture_never_an_svg_and_an_audio_stream_is_no_widget() {
        let made = one(json!({ "kind": "image", "picture": "data:image/webp;base64,UklGRg==", "url": "http://ignored/" })).unwrap()["widgets"][0].clone();
        assert_eq!((made["picture"].as_str(), made.get("url"), made.get("every")), (Some("data:image/webp;base64,UklGRg=="), None, None));
        for p in ["data:image/svg+xml;base64,PHN2Zz4=", "data:text/html;base64,PGI+", "data:image/png,<svg>", "data:image/png;base64,a\"b", "data:image/png;base64,"] {
            assert!(one(json!({ "kind": "image", "picture": p })).is_err(), "{p}");
        }
        let large = format!("data:image/png;base64,{}", "A".repeat(PICTURE_AT_MOST + 1));
        assert!(one(json!({ "kind": "image", "picture": large })).is_err());
        assert!(one(json!({ "kind": "audio", "url": "https://example.com/live.mp3" })).is_err());
    }
}
