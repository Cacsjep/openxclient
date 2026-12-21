//! Privacy masks of cameras, as the recording server and Config REST say them, for the page that
//! paints them over the picture.
//!
//! Measured on 2026 R2 (`tools\probe-mask.ps1`, a simulated camera with a permanent solid area and
//! a liftable blurred one): without the client capability `privacymask` every picture of a masked
//! camera is a picture of a lock, and its header says `PrivacyMask: none`. With the capability of
//! version 2 the pictures come unmasked, as JPEG and as the camera's own video, and one early
//! picture of the camera's own video (the first or the second) carries `PrivacyMask: <base64>`:
//! the cells of the mask and how each is covered. As JPEG no such header comes. So the service
//! declares the capability, reads the mask from that header, and where there is none it takes the
//! mask Config REST stores (`cameras/<id>/privacyProtections`). The page paints it; the unmasked
//! picture reaches the browser, as it does in Milestone's own clients.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::sync::Conn;

/// The grids Milestone keeps a mask on: so many cells each way.
pub const GRIDS: [usize; 4] = [8, 16, 32, 64];
/// Ways of covering in one mask. A cell names its way with one hex digit for the page.
const METHODS_AT_MOST: usize = 15;
/// A mask of 64 × 64 cells is about 11 KB of XML; more is not a mask of Milestone's.
const XML_AT_MOST: usize = 32 * 1024;
/// The grey the recording server names for a solid area ([M] 2026 R2: 169, 169, 169), for a solid
/// area of Config REST, which names no colour.
const GREY: [u8; 3] = [169, 169, 169];

/// What is said of a camera whose mask cannot be read: it is not shown at all.
pub const UNREADABLE: &str = "The privacy mask of this camera cannot be read here, so the camera is not shown.";
/// What is said of a camera when nobody can say whether it has a mask.
pub const NOT_KNOWN: &str = "Milestone did not say whether this camera has a privacy mask, so it is not shown yet.";

/// How one area of a mask is covered.
#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    /// Covered whole; otherwise blurred.
    pub solid: bool,
    pub color: [u8; 3],
    /// The blurring as the Privacy tab of a camera shows it: 1 lightest to 10 strongest.
    pub level: u8,
    /// A liftable mask: who has Milestone's right may take it off.
    pub removable: bool,
}

/// A mask: `size` × `size` cells from the top left, row by row; a cell holds 0 (free) or the place
/// of its method plus one.
#[derive(Debug, Clone, PartialEq)]
pub struct Mask {
    pub size: usize,
    pub cells: Vec<u8>,
    pub methods: Vec<Method>,
}

impl Mask {
    /// Whether a liftable area covers a cell.
    pub fn liftable(&self) -> bool {
        self.cells.iter().any(|&c| c > 0 && self.methods.get(c as usize - 1).is_some_and(|m| m.removable))
    }

    pub fn json(&self) -> Value {
        let cells: String = self.cells.iter().map(|&c| char::from_digit(c as u32, 16).unwrap_or('f')).collect();
        let methods: Vec<Value> = self.methods.iter().map(|m| json!({ "solid": m.solid, "color": m.color, "level": m.level, "removable": m.removable })).collect();
        json!({ "size": self.size, "cells": cells, "methods": methods })
    }
}

/// The blurring of the recording server's header on the scale of Config REST and of the Privacy tab.
/// [M] 2026 R2, two points: stored 3 is said as 10, stored 7 as 18, so header = 2 × stored + 4; the
/// rest of the range is taken to follow the line. The one place this mapping is written.
pub fn stored_level(header: u32) -> u8 {
    (header.saturating_sub(4).saturating_add(1) / 2).clamp(1, 10) as u8
}

fn text_of<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children().find(|n| n.is_element() && n.tag_name().name() == name).and_then(|n| n.text()).map(str::trim)
}

fn elements<'a, 'i>(node: roxmltree::Node<'a, 'i>) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    node.children().filter(|n| n.is_element())
}

fn grid_size(grid: roxmltree::Node) -> Result<usize, String> {
    let size = grid.attribute("size").unwrap_or("");
    let (w, h) = size.split_once('x').ok_or("no grid size")?;
    let n: usize = w.parse().map_err(|_| "a grid size that is no number")?;
    (w == h && GRIDS.contains(&n)).then_some(n).ok_or_else(|| "a grid that is not 8, 16, 32 or 64 cells square".to_string())
}

fn flag(node: roxmltree::Node, name: &str) -> Result<bool, String> {
    match node.attribute(name).map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("true") => Ok(true),
        Some(v) if v.eq_ignore_ascii_case("false") => Ok(false),
        _ => Err(format!("no {name}")),
    }
}

fn document(xml: &str) -> Result<roxmltree::Document<'_>, String> {
    if xml.len() > XML_AT_MOST {
        return Err("a mask too long to be one".into());
    }
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim()).map_err(|_| "not XML")?;
    if doc.root_element().tag_name().name() != "mask" {
        return Err("no mask".into());
    }
    Ok(doc)
}

/// The two parts of a mask, each once.
fn parts<'a, 'i>(doc: &'a roxmltree::Document<'i>) -> Result<(roxmltree::Node<'a, 'i>, roxmltree::Node<'a, 'i>), String> {
    let (mut methods, mut grid) = (None, None);
    for part in elements(doc.root_element()) {
        let slot = match part.tag_name().name() {
            "methods" => &mut methods,
            "grid" => &mut grid,
            other => return Err(format!("an unknown part {}", crate::models::cut(other, 40))),
        };
        if slot.replace(part).is_some() {
            return Err("a part twice".into());
        }
    }
    Ok((methods.ok_or("no methods")?, grid.ok_or("no grid")?))
}

/// What a `PrivacyMask` header of a recording server says: `none` (no mask), or a mask in base64:
/// `<mask><methods><solid value="1" removable="false"><color><red>169</red>…</color></solid>
/// <blurring value="2" removable="true"><level>10</level></blurring></methods><grid size="8x8">
/// <row index="0" values="0101010100000000" />…</grid></mask>`, two hex digits per cell naming the
/// `value` of its method (00 free); a row without a masked cell may be left out. [M] 2026 R2, version 2
/// of the capability. Anything else is an error: such a camera is not shown.
pub fn from_header(value: &str) -> Result<Option<Mask>, String> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    if value.len() > XML_AT_MOST * 4 / 3 + 4 {
        return Err("a mask too long to be one".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(value).map_err(|_| "not base64")?;
    let xml = String::from_utf8(bytes).map_err(|_| "not text")?;
    let doc = document(&xml)?;
    let (methods_part, grid) = parts(&doc)?;
    let mut values: HashMap<u8, u8> = HashMap::new();
    let mut methods = vec![];
    for m in elements(methods_part) {
        if methods.len() >= METHODS_AT_MOST {
            return Err("too many ways of masking".into());
        }
        let number: u8 = m.attribute("value").and_then(|v| v.trim().parse().ok()).filter(|v| *v > 0).ok_or("a method without its value")?;
        let removable = flag(m, "removable")?;
        let method = match m.tag_name().name() {
            "solid" => {
                let color = elements(m).find(|n| n.tag_name().name() == "color").ok_or("a solid area without its colour")?;
                let part = |name: &str| text_of(color, name).and_then(|v| v.parse::<u8>().ok()).ok_or_else(|| format!("a colour without {name}"));
                Method { solid: true, color: [part("red")?, part("green")?, part("blue")?], level: 10, removable }
            }
            "blurring" => {
                let level: u32 = text_of(m, "level").and_then(|v| v.parse().ok()).filter(|l| *l <= 1000).ok_or("a blurring without its level")?;
                Method { solid: false, color: GREY, level: stored_level(level), removable }
            }
            other => return Err(format!("an unknown way of masking {}", crate::models::cut(other, 40))),
        };
        methods.push(method);
        if values.insert(number, methods.len() as u8).is_some() {
            return Err("a method value twice".into());
        }
    }
    let n = grid_size(grid)?;
    let mut cells = vec![0u8; n * n];
    let mut seen = vec![false; n];
    for row in elements(grid) {
        if row.tag_name().name() != "row" {
            return Err("a grid with something else than rows".into());
        }
        let index: usize = row.attribute("index").and_then(|v| v.trim().parse().ok()).filter(|i| *i < n).ok_or("a row outside the grid")?;
        if std::mem::replace(&mut seen[index], true) {
            return Err("a row twice".into());
        }
        let digits = row.attribute("values").unwrap_or("").as_bytes();
        if digits.len() != 2 * n || !digits.is_ascii() {
            return Err("a row of another length than the grid".into());
        }
        for (x, pair) in digits.chunks(2).enumerate() {
            let v = std::str::from_utf8(pair).ok().and_then(|p| u8::from_str_radix(p, 16).ok()).ok_or("a cell that is no number")?;
            cells[index * n + x] = if v == 0 { 0 } else { *values.get(&v).ok_or("a cell of a method that is not named")? };
        }
    }
    if !seen.contains(&true) {
        return Err("a grid without rows".into());
    }
    Ok(cells.iter().any(|&c| c > 0).then_some(Mask { size: n, cells, methods }))
}

/// The mask Config REST stores (`privacyProtections`: `enabled`, `privacyMaskXml`):
/// `<mask><methods><solid id="0" removable="false" /><blur id="1" level="3" removable="true" />
/// </methods><grid size="8x8"><cells><cell x="1" y="2" methodId="0" /></cells></grid></mask>`.
/// A way of masking other than blur is taken as solid: rather too much covered than too little.
pub fn from_rest(part: &Value) -> Result<Option<Mask>, String> {
    let xml = part["privacyMaskXml"].as_str().unwrap_or("").trim();
    if part["enabled"].as_bool() == Some(false) || xml.is_empty() {
        return Ok(None);
    }
    let doc = document(xml)?;
    let (methods_part, grid) = parts(&doc)?;
    let mut ids: HashMap<String, u8> = HashMap::new();
    let mut methods = vec![];
    for m in elements(methods_part) {
        if methods.len() >= METHODS_AT_MOST {
            return Err("too many ways of masking".into());
        }
        let removable = flag(m, "removable").unwrap_or(false);
        let blur = m.tag_name().name() == "blur";
        let level = if blur { m.attribute("level").and_then(|v| v.trim().parse::<u8>().ok()).ok_or("a blur without its level")?.clamp(1, 10) } else { 10 };
        methods.push(Method { solid: !blur, color: GREY, level, removable });
        ids.insert(m.attribute("id").unwrap_or("").trim().to_string(), methods.len() as u8);
    }
    let n = grid_size(grid)?;
    let mut cells = vec![0u8; n * n];
    let list = elements(grid).find(|e| e.tag_name().name() == "cells").ok_or("a grid without cells")?;
    for cell in elements(list) {
        let at = |name: &str| cell.attribute(name).and_then(|v| v.trim().parse::<usize>().ok()).filter(|v| *v < n).ok_or("a cell outside the grid");
        let (x, y) = (at("x")?, at("y")?);
        cells[y * n + x] = *ids.get(cell.attribute("methodId").unwrap_or("").trim()).ok_or("a cell of a method that is not named")?;
    }
    Ok(cells.iter().any(|&c| c > 0).then_some(Mask { size: n, cells, methods }))
}

/// What is painted over a camera, from what the recording server said (`header`: nothing came, or
/// its header read) and what Config REST stores. The header says what the recording server
/// applies, so it wins; where it says "none" and Config REST names a mask, the mask is painted.
/// No header and no answer of Config REST: nobody can say, and nothing is shown.
pub fn settle(header: Option<&Result<Option<Mask>, String>>, rest: &Result<Option<Mask>, String>) -> Result<Option<Mask>, String> {
    match (header, rest) {
        (Some(Err(_)), _) => Err(UNREADABLE.into()),
        (Some(Ok(Some(mask))), _) => Ok(Some(mask.clone())),
        (Some(Ok(None)), Ok(stored)) => Ok(stored.clone()),
        (Some(Ok(None)), Err(_)) => Ok(None),
        (None, Ok(stored)) => Ok(stored.clone()),
        (None, Err(why)) => Err(why.clone()),
    }
}

/// The word for the page: the mask (null for none) and whether this user may lift its liftable areas.
pub fn word(mask: Option<&Mask>, may: bool, cell: Option<usize>) -> String {
    let mut out = json!({ "type": "mask", "mask": mask.map(Mask::json), "may": may && mask.is_some_and(Mask::liftable) });
    if let Some(cell) = cell {
        out["cell"] = json!(cell);
    }
    out.to_string()
}

/// The word that a lift is granted or ended, with why when it was refused.
pub fn lift_word(on: bool, text: Option<&str>, cell: Option<usize>) -> String {
    let mut out = json!({ "type": "lift", "on": on });
    if let Some(text) = text {
        out["text"] = json!(text);
    }
    if let Some(cell) = cell {
        out["cell"] = json!(cell);
    }
    out.to_string()
}

/// How long a lift of a privacy mask lasts: then the mask comes back by itself. Milestone sets this
/// per Smart Client profile (30 minutes by default [D]); OpenXClient uses 30 minutes for now.
pub const LIFT_FOR: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// What is said when the time of a lift is over.
pub const LIFT_OVER: &str = "The privacy mask is back: a lift lasts 30 minutes.";

pub const NO_LIFT: &str = "Milestone does not allow you to lift privacy masks on this camera.";

/// Whether the user may lift the privacy masks of a camera (`LIFT_PRIVACY_MASKING`), asked with
/// their own login.
pub type MayLift = std::sync::Arc<dyn Fn(String) -> crate::live::Asking<bool> + Send + Sync>;

/// How long a mask read of Config REST counts, and a failure.
const KEPT_FOR: Duration = Duration::from_secs(300);
const FAILED_FOR: Duration = Duration::from_secs(15);
const CAMERAS_AT_MOST: usize = 4096;

/// How long a lift approved by another user may be begun and go on (`Approvals`): its 30 minutes
/// and a minute to begin it, so that the check while it lasts does not end it before its time.
pub const APPROVED_FOR: Duration = Duration::from_secs(LIFT_FOR.as_secs() + 60);

/// Lifts another user approved, for a user who may not lift masks themselves (owner's decision,
/// 2026-12-18): by session and camera, with who it is and who approved, until `APPROVED_FOR` is
/// over. Keyed by the session, so a sign-out ends it; at most `APPROVALS_AT_MOST`, the oldest go first.
#[derive(Default)]
pub struct Approvals {
    kept: Mutex<HashMap<(String, String), Approved>>,
}

const APPROVALS_AT_MOST: usize = 1000;

/// Of an approval, by session and camera: who it is for, who approved, until when.
type Approved = (String, String, Instant);

impl Approvals {
    pub fn approve(&self, session: &str, user: &str, camera: &str, approver: &str) {
        let now = Instant::now();
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|_, (_, _, until)| *until > now);
        while kept.len() >= APPROVALS_AT_MOST {
            let Some(oldest) = kept.iter().min_by_key(|(_, (_, _, until))| *until).map(|(k, _)| k.clone()) else { break };
            kept.remove(&oldest);
        }
        kept.insert((session.to_string(), camera.to_lowercase()), (user.to_lowercase(), approver.to_string(), now + APPROVED_FOR));
    }

    /// Whether a lift of this camera was approved for this session and still holds.
    pub fn holds(&self, session: &str, camera: &str) -> bool {
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.get(&(session.to_string(), camera.to_lowercase())).is_some_and(|(_, _, until)| *until > Instant::now())
    }

    /// Who approved a lift of this camera for this user, while it holds: for the Activity entry.
    pub fn approver(&self, user: &str, camera: &str) -> Option<String> {
        let (user, camera, now) = (user.to_lowercase(), camera.to_lowercase(), Instant::now());
        let kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.iter().filter(|((_, c), (u, _, until))| *c == camera && *u == user && *until > now).max_by_key(|(_, (_, _, until))| *until).map(|(_, (_, approver, _))| approver.clone())
    }
}

/// What a reading of a mask gave: none, a mask, or why it is not known.
pub type Read = Result<Option<Mask>, String>;

/// The masks Config REST stores, by camera (small letters), read with the service account. Each
/// counts five minutes (a failure 15 s) and until `Conn::changes` moves: a write through the
/// service, a configuration change Milestone announces.
#[derive(Default)]
pub struct Masks {
    kept: Mutex<HashMap<String, (Read, Instant, u64)>>,
}

impl Masks {
    pub async fn of(&self, conn: &Conn, camera: &str) -> Result<Option<Mask>, String> {
        self.of_within(conn, camera, KEPT_FOR).await
    }

    /// As `of`, but a mask kept is taken only while it was read less than `within` ago: a connection
    /// that holds one for long reads it anew (`Duration::ZERO`: always).
    pub async fn of_within(&self, conn: &Conn, camera: &str, within: Duration) -> Result<Option<Mask>, String> {
        let key = camera.to_lowercase();
        let changes = conn.changes();
        {
            let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
            kept.retain(|_, (read, at, of)| *of == changes && at.elapsed() < if read.is_ok() { KEPT_FOR } else { FAILED_FOR });
            if let Some((read, _, _)) = kept.get(&key).filter(|(_, at, _)| at.elapsed() < within) {
                return read.clone();
            }
        }
        let read = match conn.need() {
            Ok(ms) => match ms.look_up(&format!("cameras/{key}/privacyProtections?disabled")).await {
                Ok(answer) => {
                    let part = answer["array"].as_array().and_then(|a| a.first()).or_else(|| answer.get("data")).cloned().unwrap_or(Value::Null);
                    from_rest(&part).map_err(|why| {
                        crate::warn!("privacy mask of Config REST not read camera={key} {}", crate::log::kv("said", &why));
                        UNREADABLE.to_string()
                    })
                }
                Err(_) => Err(NOT_KNOWN.to_string()),
            },
            Err(_) => Err(NOT_KNOWN.to_string()),
        };
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.len() >= CAMERAS_AT_MOST {
            kept.clear();
        }
        kept.insert(key, (read.clone(), Instant::now(), changes));
        read
    }

    #[cfg(test)]
    pub fn forget_all(&self) {
        self.kept.lock().unwrap().clear();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The header as the recording server of 2026 R2 sent it for the probe's camera (the XML is
    /// the one measured; rows 1 to 6 are made up after it).
    pub(crate) const MEASURED: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><mask><methods><solid value=\"1\" removable=\"false\"><color><red>169</red><green>169</green><blue>169</blue></color></solid><blurring value=\"2\" removable=\"true\"><level>10</level></blurring></methods><grid size=\"8x8\"><row index=\"0\" values=\"0101010100000000\" /><row index=\"1\" values=\"0000000000000000\" /><row index=\"2\" values=\"0000000000000000\" /><row index=\"3\" values=\"0000000000000000\" /><row index=\"4\" values=\"0000000000000000\" /><row index=\"5\" values=\"0000000000000000\" /><row index=\"6\" values=\"0000000000000000\" /><row index=\"7\" values=\"0101010100020200\" /></grid></mask>";

    pub(crate) fn header(xml: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(xml)
    }

    #[test]
    fn the_header_of_the_recording_server_is_read_cell_by_cell() {
        let mask = from_header(&header(MEASURED)).unwrap().unwrap();
        assert_eq!(mask.size, 8);
        assert_eq!(mask.methods, [Method { solid: true, color: [169, 169, 169], level: 10, removable: false }, Method { solid: false, color: GREY, level: 3, removable: true }]);
        assert_eq!(&mask.cells[..8], &[1, 1, 1, 1, 0, 0, 0, 0]);
        assert_eq!(&mask.cells[56..], &[1, 1, 1, 1, 0, 2, 2, 0]);
        assert!(mask.cells[8..56].iter().all(|&c| c == 0) && mask.liftable());
        assert_eq!(mask.json()["cells"].as_str().unwrap().len(), 64);
        assert_eq!(from_header("none"), Ok(None));
        assert_eq!(from_header("  None "), Ok(None));
        assert_eq!(from_header(""), Ok(None));
    }

    #[test]
    fn the_blurring_of_the_header_is_said_on_the_scale_of_the_privacy_tab() {
        // [M] 2026 R2: stored 3 → 10, stored 7 → 18.
        assert_eq!((stored_level(10), stored_level(18)), (3, 7));
        assert_eq!((stored_level(6), stored_level(24), stored_level(0), stored_level(500)), (1, 10, 1, 10));
    }

    #[test]
    fn a_row_the_recording_server_leaves_out_has_nothing_masked() {
        // [M] 2026 R2: only the rows with a masked cell are sent.
        let xml = "<mask><methods><solid value=\"1\" removable=\"false\"><color><red>169</red><green>169</green><blue>169</blue></color></solid></methods><grid size=\"8x8\"><row index=\"2\" values=\"0001010000000000\" /><row index=\"5\" values=\"0000000000000001\" /></grid></mask>";
        let mask = from_header(&header(xml)).unwrap().unwrap();
        let covered: Vec<usize> = (0..64).filter(|&i| mask.cells[i] == 1).collect();
        assert_eq!((mask.size, covered), (8, vec![17, 18, 47]));
    }

    #[test]
    fn a_header_that_is_not_quite_a_mask_is_refused_whole() {
        let bad = |xml: String| from_header(&header(&xml)).is_err();
        let rows = |n: usize, values: &str| (0..n).map(|i| format!("<row index=\"{i}\" values=\"{values}\" />")).collect::<String>();
        let solid = "<solid value=\"1\" removable=\"false\"><color><red>1</red><green>2</green><blue>3</blue></color></solid>";
        let mask = |methods: &str, size: &str, rows: String| format!("<mask><methods>{methods}</methods><grid size=\"{size}\">{rows}</grid></mask>");
        assert!(from_header(&header(&mask(solid, "8x8", rows(8, "0100000000000000")))).unwrap().is_some());
        assert!(bad(mask(solid, "8x8", String::new())), "no row at all");
        assert!(bad(mask(solid, "8x8", rows(8, "01000000000000"))), "a row too short");
        assert!(bad(mask(solid, "8x8", rows(8, "010000000000000000"))), "a row too long");
        assert!(bad(mask(solid, "8x8", rows(8, "0300000000000000"))), "a method nobody named");
        assert!(bad(mask(solid, "8x8", rows(8, "0x00000000000000"))), "no number");
        assert!(bad(mask(solid, "10x10", rows(10, "01000000000000000000"))), "a grid Milestone has not");
        assert!(bad(mask(solid, "8x16", rows(8, "0100000000000000"))), "not square");
        assert!(bad(mask("<pixelate value=\"1\" removable=\"false\" />", "8x8", rows(8, "0100000000000000"))), "an unknown way");
        assert!(bad(mask("<solid value=\"1\" removable=\"false\" />", "8x8", rows(8, "0100000000000000"))), "no colour");
        assert!(bad(mask("<solid value=\"1\" removable=\"false\"><color><red>300</red><green>2</green><blue>3</blue></color></solid>", "8x8", rows(8, "0100000000000000"))), "a colour beyond 255");
        assert!(bad(mask("<blurring value=\"1\" removable=\"true\" />", "8x8", rows(8, "0100000000000000"))), "no level");
        assert!(bad(mask("<solid value=\"1\"><color><red>1</red><green>2</green><blue>3</blue></color></solid>", "8x8", rows(8, "0100000000000000"))), "not said whether liftable");
        assert!(bad(format!("{}<extra/>", mask(solid, "8x8", rows(8, "0100000000000000")))), "not XML");
        assert!(bad(mask(&solid.repeat(16).replace("value=\"1\"", "value=\"9\""), "8x8", rows(8, "0000000000000000"))), "too many ways");
        assert!(bad(mask(solid, "64x64", rows(64, &"01".repeat(64)) + &" ".repeat(XML_AT_MOST))), "too long");
        assert!(from_header("<mask/>").is_err() && from_header("!!!").is_err(), "not base64");
        assert!(from_header(&"A".repeat(XML_AT_MOST * 2)).is_err(), "too long before it is decoded");
        // The largest grid Milestone has fits.
        assert!(from_header(&header(&mask(solid, "64x64", rows(64, &"01".repeat(64))))).unwrap().is_some_and(|m| m.cells.len() == 4096));
    }

    #[test]
    fn the_mask_of_config_rest_is_read_and_a_way_it_does_not_know_covers_whole() {
        let part = |xml: &str| json!({ "enabled": true, "privacyMaskXml": xml });
        let xml = "<mask><methods><solid id=\"0\" motionDetection=\"false\" removable=\"false\" /><blur id=\"1\" level=\"3\" motionDetection=\"false\" removable=\"true\" /></methods><grid size=\"8x8\"><cells><cell x=\"0\" y=\"0\" methodId=\"0\" /><cell x=\"5\" y=\"7\" methodId=\"1\" /></cells></grid></mask>";
        let mask = from_rest(&part(xml)).unwrap().unwrap();
        assert_eq!((mask.cells[0], mask.cells[61], mask.cells.iter().filter(|&&c| c > 0).count()), (1, 2, 2));
        assert_eq!(mask.methods[1], Method { solid: false, color: GREY, level: 3, removable: true });
        assert!(mask.methods[0].solid && !mask.methods[0].removable);
        assert_eq!(from_rest(&json!({ "enabled": false, "privacyMaskXml": xml })), Ok(None));
        assert_eq!(from_rest(&part("")), Ok(None));
        assert_eq!(from_rest(&Value::Null), Ok(None));
        assert!(from_rest(&part(&xml.replace("<blur", "<mosaic"))).unwrap().unwrap().methods[1].solid);
        assert!(from_rest(&part(&xml.replace("x=\"5\"", "x=\"8\""))).is_err());
        assert!(from_rest(&part(&xml.replace("methodId=\"1\"", "methodId=\"7\""))).is_err());
        assert!(from_rest(&part("<mask>")).is_err());
    }

    #[test]
    fn the_header_wins_and_without_one_config_rest_decides_and_without_both_nothing_is_shown() {
        let measured = from_header(&header(MEASURED));
        let stored = Ok(Some(Mask { size: 8, cells: vec![1; 64], methods: vec![Method { solid: true, color: GREY, level: 10, removable: false }] }));
        assert_eq!(settle(Some(&measured), &stored), measured);
        assert_eq!(settle(Some(&measured), &Err("x".into())), measured);
        assert_eq!(settle(Some(&Ok(None)), &stored), stored, "a mask Config REST names is painted all the same");
        assert_eq!(settle(Some(&Ok(None)), &Err("x".into())), Ok(None));
        assert_eq!(settle(None, &stored), stored);
        assert_eq!(settle(None, &Ok(None)), Ok(None));
        assert_eq!(settle(None, &Err(NOT_KNOWN.into())), Err(NOT_KNOWN.into()));
        assert_eq!(settle(Some(&Err("bad".into())), &stored), Err(UNREADABLE.into()));
    }

    #[test]
    fn the_page_is_told_whether_it_may_lift_only_where_there_is_something_to_lift() {
        let mask = from_header(&header(MEASURED)).unwrap().unwrap();
        let w: Value = serde_json::from_str(&word(Some(&mask), true, Some(3))).unwrap();
        assert_eq!((w["type"].as_str(), w["may"].as_bool(), w["cell"].as_u64()), (Some("mask"), Some(true), Some(3)));
        let fixed = Mask { methods: vec![mask.methods[0].clone(), Method { removable: false, ..mask.methods[1].clone() }], ..mask.clone() };
        assert_eq!(serde_json::from_str::<Value>(&word(Some(&fixed), true, None)).unwrap()["may"], false);
        assert_eq!(serde_json::from_str::<Value>(&word(None, true, None)).unwrap(), json!({ "type": "mask", "mask": null, "may": false }));
        assert_eq!(serde_json::from_str::<Value>(&lift_word(false, Some(NO_LIFT), None)).unwrap(), json!({ "type": "lift", "on": false, "text": NO_LIFT }));
    }
}
