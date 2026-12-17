//! Dashboards: a cell of a view of XProtect that shows widgets (buttons, a clock, alarms, states,
//! an audio stream, a picture) instead of a camera. The whole dashboard is kept in the
//! view item itself, as a plug-in's cell is kept (6.13), so it lives at Milestone with the view.
//! Only administrators put one into a view or change it (`viewing.rs`); everything read back from
//! Milestone is checked again here, as anybody who may change the view elsewhere may change it.

use serde_json::{json, Map, Value};
use uuid::Uuid;

/// The type of the plug-in's view item manager the cell names. No plug-in has it: measured on
/// 2026 R2, Milestone keeps such a cell whole (6.13).
pub const DASHBOARD_ITEM: &str = "OpenXClient.Dashboard, OpenXClient";
const PLATFORM_ITEM: &str = "VideoOS.RemoteClient.Application.MIP.PlatformViewItem, VideoOS.RemoteClient.Application";
/// The grid a dashboard's widgets are placed on, whatever the shape of its cell.
pub const COLS: u64 = 24;
pub const ROWS: u64 = 24;
const WIDGETS_AT_MOST: usize = 40;
/// Far below the 3 MB a cell was measured to hold.
const BYTES_AT_MOST: usize = 256 * 1024;
const COLOURS: [&str; 5] = ["red", "orange", "green", "blue", "grey"];

/// A text of a widget: at most `most` characters, no control characters.
fn text(w: &Map<String, Value>, key: &str, most: usize, needed: bool) -> Result<String, String> {
    let t = w.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if needed && t.is_empty() {
        return Err(format!("A widget needs its {key}."));
    }
    if t.chars().count() > most || t.chars().any(char::is_control) {
        return Err(format!("The {key} of a widget has at most {most} characters, on one line."));
    }
    Ok(t)
}

fn number(w: &Map<String, Value>, key: &str, from: u64, to: u64, default: u64) -> Result<u64, String> {
    match w.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_u64().filter(|n| (from..=to).contains(n)).ok_or_else(|| format!("The {key} of a widget is a whole number from {from} to {to}.")),
    }
}

fn id_of(v: Option<&Value>) -> Result<String, String> {
    v.and_then(Value::as_str).and_then(|s| Uuid::parse_str(s.trim()).ok()).map(|u| u.to_string()).ok_or_else(|| "A button names what it does by its id.".to_string())
}

/// The address of an audio stream or a picture: https, a host, no login in it, and never this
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
    let local = host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified());
    let own = own_host.is_some_and(|o| o.trim_end_matches('.').eq_ignore_ascii_case(&host));
    if local || own {
        return Err("A dashboard does not show pages of OpenXClient or of this computer.".into());
    }
    Ok(url.to_string())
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
    match kind {
        "button" => {
            put("text", json!(text(w, "text", 60, true)?));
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
            put("seconds", json!(w.get("seconds").and_then(Value::as_bool).unwrap_or(false)));
            put("date", json!(w.get("date").and_then(Value::as_bool).unwrap_or(true)));
        }
        "alarms" => put("most", json!(number(w, "most", 1, 20, 6)?)),
        "state" => {
            let of = w.get("of").and_then(Value::as_str).filter(|s| ["recorders", "cameras"].contains(s)).ok_or("A state widget shows recording servers or cameras.")?;
            put("of", json!(of));
        }
        "audio" | "image" => {
            put("url", json!(address(w.get("url").and_then(Value::as_str).unwrap_or(""), own_host)?));
            put("title", json!(text(w, "title", 60, false)?));
            if kind == "image" {
                put("every", json!(number(w, "every", 5, 3600, 30)?));
            }
        }
        _ => return Err("This kind of widget is not known.".into()),
    }
    Ok(out)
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

/// The view item of a dashboard, as a plug-in's cell is written (6.13).
pub fn item(id: &str, client: &str, dashboard: &Value) -> String {
    let inner = Uuid::new_v4();
    let value = crate::recorders::xml_escape(&dashboard.to_string());
    format!("<viewitem id=\"{id}\" displayname=\"OpenXClient dashboard\" shortcut=\"\" type=\"{PLATFORM_ITEM}\" smartClientId=\"{client}\"><iteminfo id=\"{inner}\" displayname=\"OpenXClient dashboard\" type=\"{PLATFORM_ITEM}\"><viewitem id=\"{inner}\" type=\"{DASHBOARD_ITEM}\"><properties><property name=\"dashboard\" value=\"{value}\" /></properties></viewitem></iteminfo><properties /></viewitem>")
}

/// The dashboard of a view item: None when the item is no dashboard, an error when it is one that
/// is not whole or not allowed (changed elsewhere).
pub fn of_item(xml: &str) -> Option<Result<Value, String>> {
    if !xml.contains(DASHBOARD_ITEM) {
        return None;
    }
    let doc = roxmltree::Document::parse(xml).ok();
    let found = doc.as_ref().and_then(|d| d.descendants().find(|n| n.has_tag_name("viewitem") && n.attribute("type") == Some(DASHBOARD_ITEM)))
        .and_then(|n| n.descendants().find(|p| p.has_tag_name("property") && p.attribute("name") == Some("dashboard")))
        .and_then(|p| p.attribute("value"))
        .and_then(|v| serde_json::from_str::<Value>(v).ok());
    Some(found.ok_or_else(|| "This dashboard cannot be read.".to_string()).and_then(|v| checked(&v, None)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(w: Value) -> Result<Value, String> {
        checked(&json!({ "widgets": [w] }), Some("oxc.example"))
    }

    #[test]
    fn a_dashboard_keeps_only_the_keys_of_its_widgets_and_reads_back_whole_from_its_item() {
        let d = checked(&json!({ "v": 1, "extra": 1, "widgets": [
            { "id": "a1", "kind": "button", "x": 0, "y": 0, "w": 6, "h": 4, "text": "Gate \"open\" <b>&", "colour": "red", "ask": "Sure?", "action": { "kind": "event", "id": "6EB95DD6-7CCC-4BCE-99F8-AF0D0B582D77", "name": "Gate", "more": 1 }, "onclick": "x" },
            { "kind": "clock", "x": 6, "y": 0, "w": 6, "h": 4, "note": "Night shift" },
            { "kind": "image", "x": 0, "y": 4, "w": 24, "h": 20, "url": "https://example.com/a?b=1&c=<2>", "title": "Departures", "every": 60 } ] }), Some("oxc.example")).unwrap();
        assert!(d.get("extra").is_none() && d["widgets"][0].get("onclick").is_none() && d["widgets"][0]["action"].get("more").is_none());
        assert_eq!(d["widgets"][0]["action"]["id"], "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77");
        let xml = item("i", "c", &d);
        assert!(!xml.contains("<b>") && xml.contains(DASHBOARD_ITEM));
        assert_eq!(of_item(&xml).unwrap().unwrap(), d);
        assert!(of_item("<viewitem type=\"x.CameraViewItem\" />").is_none());
        assert!(of_item(&xml.replace("Gate", "Gate\u{1}")).unwrap().is_err());
    }

    #[test]
    fn a_dashboard_refuses_what_could_leave_its_place_and_has_no_web_page() {
        for url in ["http://example.com/", "javascript:alert(1)", "https://user:pw@example.com/", "https://localhost/", "https://127.0.0.1:5290/", "https://[::1]/", "https://OXC.example./", "https://x.localhost/", "data:text/html,x", "https://"] {
            assert!(one(json!({ "kind": "image", "url": url })).is_err(), "{url}");
        }
        assert!(one(json!({ "kind": "image", "url": "https://example.com/" })).is_ok());
        assert!(one(json!({ "kind": "web", "url": "https://example.com/" })).is_err(), "no web page (4.5)");
        assert!(one(json!({ "kind": "clock", "x": 20, "w": 6 })).is_err(), "outside");
        assert!(one(json!({ "kind": "script" })).is_err());
        assert!(one(json!({ "kind": "button", "text": "x", "colour": "pink", "action": { "kind": "event", "id": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77" } })).is_err());
        assert!(one(json!({ "kind": "button", "text": "x", "action": { "kind": "rule", "id": "6eb95dd6-7ccc-4bce-99f8-af0d0b582d77" } })).is_err());
        assert!(one(json!({ "kind": "clock", "note": "a\nb" })).is_err());
        let two = json!({ "widgets": [{ "kind": "clock" }, { "kind": "clock", "x": 3, "y": 3 }] });
        assert!(checked(&two, None).is_err(), "over each other");
        let many = json!({ "widgets": (0..41).map(|i| json!({ "kind": "clock", "x": i % 24, "y": i / 24, "w": 1, "h": 1 })).collect::<Vec<_>>() });
        assert!(checked(&many, None).is_err());
    }
}
