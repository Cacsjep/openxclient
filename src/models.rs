//! What the service keeps and what crosses its API. JSON is camelCase.
//! The readers are lenient on purpose: they also accept what an earlier service wrote into its
//! database (enums as numbers).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A number of things as a person says it: "1 camera", "4 cameras", "0 views".
pub fn counted<N: std::fmt::Display + PartialEq + From<u8>>(n: N, one: &str) -> String {
    let more = if n == N::from(1) { "" } else { "s" };
    format!("{n} {one}{more}")
}

/// The first `at_most` characters of a text, with "…" when there was more.
pub fn cut(text: &str, at_most: usize) -> String {
    match text.char_indices().nth(at_most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum MemberKind {
    #[default]
    Basic,
    Windows,
}

impl<'de> Deserialize<'de> for MemberKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::Number(n) if n.as_i64() == Some(1) => MemberKind::Windows,
            Value::String(s) if s.eq_ignore_ascii_case("windows") => MemberKind::Windows,
            _ => MemberKind::Basic,
        })
    }
}

/// A Milestone identity (basic user or Windows account), identified by its SID.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserRef {
    pub sid: String,
    pub display_name: String,
    pub account: String,
    pub kind: MemberKind,
}

/// A virtual user group. Milestone has no groups for basic users, so these live here.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserGroup {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub members: Vec<UserRef>,
    pub modified: DateTime<Utc>,
    /// Its members give a reason before they open recordings or export them (`api::reasons`).
    pub ask_reason: bool,
}

impl Default for UserGroup {
    fn default() -> Self {
        UserGroup { id: Uuid::new_v4(), name: String::new(), description: String::new(), members: vec![], modified: Utc::now(), ask_reason: false }
    }
}

/// A dashboard (`api\dashboards.rs`): OpenXClient's own, seen by the members of the Milestone roles it
/// names and by every administrator. Its widgets are kept as `dashboards::checked` leaves them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Dashboard {
    pub id: Uuid,
    pub name: String,
    /// Ids of Milestone roles, in small letters.
    pub roles: Vec<String>,
    pub widgets: Vec<Value>,
    pub modified: DateTime<Utc>,
    /// Squares of the grid its widgets are placed on, across and down: 48 (owner's wish, 2026-12-18); a dashboard kept
    /// before has none and was on 24, so its places are doubled when it is read (`on_today_grid`).
    #[serde(default = "Dashboard::earlier_grid")]
    pub grid: u64,
}

impl Default for Dashboard {
    fn default() -> Self {
        Dashboard { id: Uuid::new_v4(), name: String::new(), roles: vec![], widgets: vec![], modified: Utc::now(), grid: Dashboard::GRID }
    }
}

impl Dashboard {
    pub const GRID: u64 = 48;
    fn earlier_grid() -> u64 {
        24
    }
    /// A dashboard as it is placed today: a grid of 24 becomes 48, every place and size doubled.
    pub fn on_today_grid(mut self) -> Self {
        if self.grid != Dashboard::GRID && self.grid > 0 && Dashboard::GRID.is_multiple_of(self.grid) {
            let times = Dashboard::GRID / self.grid;
            for w in &mut self.widgets {
                for k in ["x", "y", "w", "h"] {
                    if let Some(n) = w.get(k).and_then(Value::as_u64) {
                        w[k] = Value::from(n.saturating_mul(times));
                    }
                }
            }
        }
        self.grid = Dashboard::GRID;
        self
    }
}

/// An alarm view (`api\alarmviews.rs`): a wall of the open alarms, shared with Milestone roles as a dashboard is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AlarmView {
    pub id: Uuid,
    pub name: String,
    /// Ids of Milestone roles, in small letters.
    pub roles: Vec<String>,
    /// "free", "priority" or "newest".
    pub order: String,
    /// "calm" or "instant": whether new alarms wait while the operator works on the wall.
    pub placing: String,
    pub all_definitions: bool,
    /// Ids of alarm definitions in small letters; empty when all are on the wall.
    pub definitions: Vec<String>,
    /// The largest grid: 2 to 5 tiles a side.
    pub grid: u64,
    pub modified: DateTime<Utc>,
}

impl Default for AlarmView {
    fn default() -> Self {
        AlarmView { id: Uuid::new_v4(), name: String::new(), roles: vec![], order: "free".into(), placing: "calm".into(), all_definitions: true, definitions: vec![], grid: 4, modified: Utc::now() }
    }
}

/// A data point overlay (`api\overlays.rs`): the value of one data point over the live picture of cameras, shared with
/// Milestone roles as a dashboard is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Overlay {
    pub id: Uuid,
    pub name: String,
    /// Ids of Milestone roles, in small letters.
    pub roles: Vec<String>,
    /// The id of the data point; none until one is chosen.
    pub point: Option<Uuid>,
    /// Ids of cameras, in small letters.
    pub cameras: Vec<String>,
    /// The corner or edge of the picture, of `overlays::PLACES`.
    pub place: String,
    /// Shown only while the pointer is on the picture.
    pub hover: bool,
    /// How it is drawn, as `overlays::styled` leaves it.
    pub style: serde_json::Value,
    pub modified: DateTime<Utc>,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay { id: Uuid::new_v4(), name: String::new(), roles: vec![], point: None, cameras: vec![], place: "top-left".into(), hover: false, style: serde_json::json!({}), modified: Utc::now() }
    }
}

/// A map (`api\maps.rs`): a floor plan or a geographic map, OpenXClient's own, seen by the members of the Milestone
/// roles it names and by every administrator. `items` is kept as `maps::checked` leaves it: `{v: 1, cameras, links, areas}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Map {
    pub id: Uuid,
    pub name: String,
    /// "floorplan" or "geo".
    pub kind: String,
    /// Ids of Milestone roles, in small letters.
    pub roles: Vec<String>,
    pub items: Value,
    /// A floor plan: a token that changes with every picture written, empty without one; the browser keeps the picture by it.
    #[serde(default)]
    pub picture: String,
    /// That picture is a drawing (`dxf::Plan`), which the page draws itself.
    #[serde(default)]
    pub drawing: bool,
    pub modified: DateTime<Utc>,
}

impl Default for Map {
    fn default() -> Self {
        Map { id: Uuid::new_v4(), name: String::new(), kind: "floorplan".into(), roles: vec![], items: serde_json::json!({ "v": 1, "cameras": [], "links": [], "areas": [] }), picture: String::new(), drawing: false, modified: Utc::now() }
    }
}

/// The id of the Local entry of the tile servers, which is always there (`api\localtiles.rs`).
pub const LOCAL_TILES: Uuid = Uuid::from_u128(0x00000000_0000_4000_8000_00006c6f6361);

/// An entry of the tile servers (`api\tileservers.rs`). It holds no key: a key is kept sealed apart (`Store::tile_key`),
/// so that no answer made of this value can carry it; `key_set` only says that there is one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TileServer {
    pub id: Uuid,
    pub name: String,
    /// "raster" or "vector".
    pub kind: String,
    /// The template of a tile (`{z}`, `{x}`, `{y}`, and `{key}` where the provider wants the key).
    pub url: String,
    /// A vector entry: the style (JSON), and where its glyphs (`{fontstack}`, `{range}`) and sprites are.
    pub style_url: String,
    pub glyphs_url: String,
    pub sprite_url: String,
    pub attribution: String,
    /// The certificate of its servers is not checked (a self-signed one of the customer's own network).
    pub allow_untrusted: bool,
    pub key_set: bool,
    /// A user may choose it as the base map of their browser; the active one can always be chosen.
    pub offered: bool,
    /// A Nominatim-compatible search address, for the search box of a map (`{q}` is the text, `{key}` the key).
    pub geocoder: String,
    pub active: bool,
    pub modified: DateTime<Utc>,
    /// The Local entry: its tiles come out of an uploaded file, and it has no address and no key.
    pub local: bool,
}

impl Default for TileServer {
    fn default() -> Self {
        TileServer { id: Uuid::new_v4(), name: String::new(), kind: "raster".into(), url: String::new(), style_url: String::new(), glyphs_url: String::new(), sprite_url: String::new(), attribution: String::new(), allow_untrusted: false, key_set: false, offered: false, geocoder: String::new(), active: false, modified: Utc::now(), local: false }
    }
}

/// An entry of the AI assistants (`api\assistants.rs`). As a tile server's, its key is kept sealed apart
/// (`Store::assistant_key`), so that no answer made of this value can carry it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Assistant {
    pub id: Uuid,
    pub name: String,
    /// The base of the chat API, without a slash at the end.
    pub address: String,
    pub model: String,
    /// The certificate of the server is not checked.
    pub untrusted: bool,
    pub key_set: bool,
    /// Who said, and when, that names and settings are sent to this address; empty for one of this computer.
    pub sent_by: String,
    pub sent_at: Option<DateTime<Utc>>,
    pub modified: DateTime<Utc>,
    /// Switched on; an entry that is off answers nobody.
    pub on: bool,
    pub used_by: UsedBy,
}

/// Who an entry of the assistant is for. Nobody at first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UsedBy {
    pub admins: bool,
    /// User groups of OpenXClient.
    pub groups: Vec<Uuid>,
    /// Single users, by SID (in capitals).
    pub users: Vec<String>,
}

impl Default for Assistant {
    fn default() -> Self {
        Assistant { id: Uuid::new_v4(), name: String::new(), address: String::new(), model: String::new(), untrusted: false, key_set: false, sent_by: String::new(), sent_at: None, modified: Utc::now(), on: false, used_by: UsedBy::default() }
    }
}

/// What the assistant may do, the same for every entry. While nothing was ever stored it answers and proposes nothing:
/// who is asked by it is said by each entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AssistantUse {
    pub answers: bool,
    /// The assistant may propose changes, made only after a press on its card (5.10).
    pub changes: bool,
    /// Devices that are switched off are part of what the assistant is given without asking for them.
    pub include_disabled: bool,
}

impl Default for AssistantUse {
    fn default() -> Self {
        AssistantUse { answers: true, changes: false, include_disabled: false }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MilestoneRole {
    pub id: String,
    pub name: String,
    pub description: String,
    pub role_type: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleMember {
    pub id: String,
    pub sid: String,
    pub display_name: String,
    pub account: String,
    pub identity_type: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: i64,
    pub time: String,
    pub user: String,
    pub action: String,
    pub detail: String,
    pub success: bool,
    /// The id of the request of the page that caused it; empty for what the service did by itself.
    pub rid: String,
    /// "assistant" for what was done through the AI assistant, else empty.
    pub via: String,
}

/// How the service reaches the management server. The password never leaves the service.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConnectionSettings {
    pub server_url: String,
    pub username: String,
    pub password: Option<String>,
    pub accept_invalid_certificates: bool,
    /// How often the service looks at Milestone, apart from the starts and ends of shifts.
    pub reconcile_interval_seconds: u32,
    /// "name@domain" that is a Windows account and no basic user (`whose_login` in api.rs). Never
    /// stored: the service account is kept as `DOMAIN\name`, which says it by itself.
    #[serde(skip)]
    pub windows: bool,
}

impl ConnectionSettings {
    /// Whether the login is a Windows account. Milestone takes no basic user with a backslash in
    /// the name (measured on 2026 R2: refused), but one with an "@".
    pub fn is_windows(&self) -> bool {
        self.windows || self.username.contains('\\')
    }
}

/// Written by hand: a `{:?}` in a log line or a panic must not carry the password.
impl std::fmt::Debug for ConnectionSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionSettings")
            .field("server_url", &self.server_url)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("accept_invalid_certificates", &self.accept_invalid_certificates)
            .field("reconcile_interval_seconds", &self.reconcile_interval_seconds)
            .finish()
    }
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        ConnectionSettings { server_url: "https://localhost".into(), username: String::new(), password: None, accept_invalid_certificates: false, reconcile_interval_seconds: 60, windows: false }
    }
}

/// A live role membership in Milestone.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleMembership {
    pub sid: String,
    pub role_id: String,
    pub role_name: String,
}

// ---------- role editor

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedRef {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoleDetails {
    pub id: String,
    pub name: String,
    pub description: String,
    pub role_type: String,
    pub allow_smart_client_log_on: bool,
    pub allow_web_client_log_on: bool,
    pub allow_mobile_client_log_on: bool,
    pub dual_authorization_required: bool,
    pub make_users_anonymous_during_ptz_session: bool,
    pub client_profile_id: String,
    pub log_on_time_profile_id: String,
    pub default_time_profile_id: String,
    #[serde(skip_deserializing)]
    pub is_administrators: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OverallPermissions {
    pub namespace_id: String,
    pub namespace_name: String,
    /// Allow, Deny or None per permission key.
    pub values: std::collections::BTreeMap<String, String>,
    /// A save: what the page had read of the area. Only the permissions that differ from it are
    /// written (without it: all that are given).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DevicePermissions {
    pub device_id: String,
    pub device_name: String,
    pub groups: Vec<String>,
    /// What is to be set on the device itself.
    pub values: std::collections::BTreeMap<String, bool>,
    /// What was set on the device itself when the page read it: only what differs is written.
    pub before: std::collections::BTreeMap<String, bool>,
}

/// What a role is to get on one device group itself, as the role editor sends it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupPermissions {
    pub group_id: String,
    pub group_name: String,
    pub values: std::collections::BTreeMap<String, bool>,
    pub before: std::collections::BTreeMap<String, bool>,
}

/// A layout drawn by its user: `cols` × `rows` unit squares, and the cells as rectangles of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub cols: u32,
    pub rows: u32,
    pub cells: Vec<GridCell>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridCell {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

pub const GRID_SIDE_AT_MOST: u32 = 8;

impl Grid {
    /// What is wrong with it, as a sentence: every unit square belongs to exactly one cell.
    pub fn check(&self) -> Result<(), &'static str> {
        if !(1..=GRID_SIDE_AT_MOST).contains(&self.cols) || !(1..=GRID_SIDE_AT_MOST).contains(&self.rows) {
            return Err("A layout has 1 to 8 columns and 1 to 8 rows");
        }
        if self.cells.is_empty() || self.cells.len() > 64 {
            return Err("A layout has 1 to 64 cells");
        }
        let mut taken = vec![false; (self.cols * self.rows) as usize];
        for c in &self.cells {
            if c.w == 0 || c.h == 0 || c.x >= self.cols || c.y >= self.rows || c.w > self.cols - c.x || c.h > self.rows - c.y {
                return Err("A cell of the layout is outside of it");
            }
            for y in c.y..c.y + c.h {
                for x in c.x..c.x + c.w {
                    let at = (y * self.cols + x) as usize;
                    if std::mem::replace(&mut taken[at], true) {
                        return Err("Two cells of the layout overlap");
                    }
                }
            }
        }
        if taken.contains(&false) { Err("The cells of the layout leave a part of it empty") } else { Ok(()) }
    }
}


/// A moment as the service writes it into a sentence (Activity, the note of an export): ISO with
/// the offset of the service's clock, to the second. The page shows it in the manner of the
/// reader's browser (`dated` in util.js); the log and the server report keep it as it is.
pub fn moment(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%dT%H:%M:%S%:z").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_of_the_connection_is_never_printed_but_is_still_written_and_read() {
        let cs = ConnectionSettings { username: "svc".into(), password: Some("hunter2-models".into()), ..Default::default() };
        let printed = format!("{cs:?} {:#?}", Some(&cs));
        assert!(!printed.contains("hunter2-models") && printed.contains("password: Some(\"***\")") && printed.contains("username: \"svc\""), "{printed}");
        assert!(format!("{:?}", ConnectionSettings::default()).contains("password: None"));
        let json = serde_json::to_string(&cs).unwrap();
        assert!(json.contains("\"password\":\"hunter2-models\"") && json.contains("\"serverUrl\""));
        assert_eq!(serde_json::from_str::<ConnectionSettings>(&json).unwrap().password.as_deref(), Some("hunter2-models"));
    }

    #[test]
    fn a_moment_in_a_sentence_is_iso_with_its_offset() {
        let text = moment(1_796_900_000_123);
        assert_eq!((text.len(), DateTime::parse_from_rfc3339(&text).map(|t| t.timestamp_millis())), (25, Ok(1_796_900_000_000)), "{text}");
        assert_eq!(moment(i64::MAX), "");
    }
}
