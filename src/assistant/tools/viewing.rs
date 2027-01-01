//! The tools of the areas `viewing`, `views` and `page`, and why the other routes of those areas are none.
//! Every (method, path) of `routes()` in these areas is in `TOOLS` or `NOT_TOOLS`.
//!
//! The routes take times as milliseconds since 1970, so they are `Whole` here; only the page tools take RFC 3339.

use super::devices::always;
use crate::assistant::{Class::*, Kind, Kind::*, NotTool, Param, Place, Place::*, Tool};

const fn needed(name: &'static str, place: Place, kind: Kind, about: &'static str) -> Param {
    Param { name, place, kind, needed: true, about }
}

const fn may_leave(name: &'static str, place: Place, kind: Kind, about: &'static str) -> Param {
    Param { name, place, kind, needed: false, about }
}

/// A tool that reads: a `GET` of the service.
const fn read(name: &'static str, area: &'static str, about: &'static str, says: &'static str, path: &'static str, takes: &'static [Param], hide: &'static [&'static str]) -> Tool {
    Tool { name, area, about, says, class: Read, method: "GET", path, takes, hide, core: false }
}

/// A tool the open page runs: no route, no Activity. Offered in every request.
const fn page(name: &'static str, about: &'static str, says: &'static str, takes: &'static [Param]) -> Tool {
    Tool { name, area: "page", about, says, class: Page, method: "", path: "", takes, hide: &[], core: true }
}

const CAMERA: Param = needed("camera", Path, Id, "The id of a camera (from things_find).");
const CAMERAS: Param = needed("cameras", Query, Ids, "Camera ids (from things_find), at most 64.");
const FROM: Param = needed("from", Query, Whole, "Start of the period, milliseconds since 1970 (UTC).");
const TO: Param = needed("to", Query, Whole, "End of the period, milliseconds since 1970 (UTC).");

/// Where things stand: left out of what a model reads of maps.
/// The corners of polygon areas are `points` too, as are the data points of a map: `assistant::without_corners`.
const PLACES_OF_A_MAP: &[&str] = &["x", "y", "cone", "a", "b", "r", "start", "view"];
/// A dashboard's pictures are large, and an address of one may carry a token.
const OF_A_DASHBOARD: &[&str] = &["picture", "url"];

const AT: Param = may_leave("at", Body, Moment, "A time (RFC 3339 with offset): the recordings from then are shown instead of live.");

pub static TOOLS: &[Tool] = &[
    // ---------- viewing
    read("viewing_cameras_list", "viewing", "The enabled cameras the person may see, with what they may do with each (live, playback, export, PTZ), the camera groups as a tree of camera ids, and the limits of a layout and an export.", "Cameras to view read", "/api/viewing/cameras", &[], &[]),
    read("camera_microphones_list", "viewing", "Which of the given cameras have a microphone the person may listen to: camera id to microphone name.", "Microphones of the cameras read", "/api/viewing/sound", &[CAMERAS], &[]),
    read("recordings_timeline_get", "viewing", "Where cameras have recordings and motion between two times. For each camera `recorded` and `motion` are strings of one mark per interval from `begin` (ms), each `interval` ms long: 1 something there, 0 nothing. Answers whether and when something was recorded. At most 400 days.", "Recording timeline read", "/api/archive/timelines", &[CAMERAS, FROM, TO, may_leave("count", Query, Whole, "Marks per camera, 1 to 4000; 600 when left out. Ask for few, such as 200.")], &[]),
    read("recording_neighbour_get", "viewing", "The begin (ms) of the next or the previous recording of any of the cameras, seen from a time; `time` is null when there is none. The first 16 cameras are asked.", "Next recording looked up", "/api/archive/sequence", &[CAMERAS, needed("time", Query, Whole, "Milliseconds since 1970 (UTC)."), may_leave("dir", Query, OneOf(&["1", "-1"]), "1 the next (default), -1 the one before.")], &[]),
    read("bookmarks_list", "viewing", "The bookmarks of the given cameras in a period of at most 400 days, the newest first when there are too many (`cut`); no text search. Times are in ms.", "Bookmarks read", "/api/bookmarks", &[CAMERAS, FROM, TO], &["user"]),
    read("evidence_locks_list", "viewing", "The evidence locks of the given cameras, with their period and until when they are kept (null: forever). Give a period, or `all` for every lock (slower, 20 a minute).", "Evidence locks read", "/api/locks", &[CAMERAS, may_leave("from", Query, Whole, "Start of the period, ms since 1970; needed without `all`."), may_leave("to", Query, Whole, "End of the period, ms since 1970; needed without `all`."), may_leave("all", Query, OneOf(&["1"]), "Set to 1 for every lock, whenever it is; leave out otherwise.")], &["user"]),
    read("exports_list", "viewing", "The person's own exports, running and finished, with their state and progress, and the limits of an export.", "Exports read", "/api/exports", &[], &["file"]),
    read("metadata_search_check", "viewing", "Which of the given cameras cannot be searched by metadata in a period of at most seven days, and why. It gives no finds.", "Metadata search checked", "/api/archive/search/check", &[CAMERAS, FROM, TO], &[]),
    read("ptz_capabilities_get", "viewing", "Whether a camera is a PTZ camera, what its driver can do and whether the person may move it or use presets.", "PTZ abilities read", "/api/ptz/{camera}/capabilities", &[CAMERA], &[]),
    read("ptz_presets_list", "viewing", "The PTZ presets of a camera by name, with their ids, and what the person may do with them.", "Presets read", "/api/presets/{camera}", &[CAMERA], &[]),
    read("ptz_position_get", "viewing", "Where a PTZ camera stands now: pan, tilt and zoom. Needs the right to edit presets.", "PTZ position read", "/api/presets/{camera}/position", &[CAMERA], &[]),
    read("ptz_presets_uses_list", "viewing", "How many presets a camera has and which patrolling profiles, rules and alarm definitions name any of them (`users` null: could not be read).", "Uses of the presets read", "/api/presets/{camera}/usedby", &[CAMERA], &[]),
    read("ptz_preset_uses_list", "viewing", "Which patrolling profiles, rules and alarm definitions name one preset (`users` null: could not be read).", "Uses of a preset read", "/api/presets/{camera}/{id}/usedby", &[CAMERA, needed("id", Path, Id, "The id of the preset (from ptz_presets_list).")], &[]),
    read("patrols_list", "viewing", "The patrolling profiles of a PTZ camera with their stops, and the presets they name. Waits and speeds are as Milestone keeps them.", "Patrolling profiles read", "/api/patrols/{camera}", &[CAMERA], &[]),
    read("patrol_running_get", "viewing", "The patrolling profile a camera runs now (`id` null: it does not patrol). Ids and names come from patrols_list.", "Running patrol read", "/api/patrols/{camera}/running", &[CAMERA], &[]),
    read("patrol_uses_list", "viewing", "Which rules and alarm definitions name one patrolling profile (`users` null: could not be read).", "Uses of a patrol read", "/api/patrols/{camera}/{id}/usedby", &[CAMERA, needed("id", Path, Id, "The id of the profile (from patrols_list).")], &[]),
    // ---------- views, dashboards, alarm views, maps
    read("views_list", "views", "All view folders and views of XProtect the person may see, with the cells of each view: the camera id of a cell, or a dashboard, map or other content. Use it to open a view; for the views that show one camera use camera_shown_list. Can be large.", "Views read", "/api/viewing/xprotect", &[], &[]),
    always(read("camera_shown_list", "views", "The views and the maps that show one camera: use it for \"which views show this camera\" and \"on which maps is it\". Empty lists mean it is in none the person sees. Take the camera id from things_find.", "Views and maps of a camera read", "/api/viewing/cameras/{id}/shown", &[needed("id", Path, Id, "The id of a camera (from things_find).")], &[])),
    read("view_top_groups_list", "views", "Administrators only: the view groups at the top level with how many views and folders each holds.", "View groups read", "/api/viewing/viewgroups", &[], &[]),
    read("viewing_dashboards_list", "views", "The dashboards shared with the person: id and name.", "Dashboards read", "/api/viewing/dashboards", &[], &[]),
    read("viewing_dashboard_get", "views", "The widgets of one dashboard as the person sees it. Pictures and picture addresses are left out; a dashboard with large pictures may be refused as too much.", "Dashboard read", "/api/viewing/dashboards/{id}", &[needed("id", Path, Id, "The id of a dashboard (from things_find).")], OF_A_DASHBOARD),
    read("dashboards_list", "views", "Administrators only: all dashboards with the roles they are shared with and the role names. Widgets are left out: use dashboard_get for one.", "Dashboards read", "/api/viewitems/dashboards", &[], &["picture", "url", "widgets"]),
    read("dashboard_get", "views", "Administrators only: one dashboard whole, with its widgets and roles. Pictures and picture addresses are left out; one with large pictures may be refused as too much.", "Dashboard read", "/api/viewitems/dashboards/{id}", &[needed("id", Path, Id, "The id of a dashboard (from things_find).")], OF_A_DASHBOARD),
    read("viewing_alarm_views_list", "views", "The alarm views shared with the person (a wall of the open alarms in the Viewing mode), with their settings.", "Alarm views read", "/api/viewing/alarmviews", &[], &[]),
    read("alarm_views_list", "views", "Administrators only: all alarm views with their settings, the roles they are shared with and the role names.", "Alarm views read", "/api/viewitems/alarmviews", &[], &[]),
    read("viewing_overlays_list", "views", "The overlays shared with the person: values of data points shown over the live picture of cameras, with the values now.", "Overlays read", "/api/viewing/overlays", &[], &[]),
    read("overlays_list", "views", "Administrators only: all overlays (the value of a data point over the live picture of cameras) with data point, cameras, place, look, the roles they are shared with and the role names.", "Overlays read", "/api/viewitems/overlays", &[], &[]),
    read("overlay_get", "views", "Administrators only: one overlay with its settings and roles.", "Overlay read", "/api/viewitems/overlays/{id}", &[needed("id", Path, Id, "The id of an overlay (from overlays_list).")], &[]),
    read("alarm_view_get", "views", "Administrators only: one alarm view with its settings and roles.", "Alarm view read", "/api/viewitems/alarmviews/{id}", &[needed("id", Path, Id, "The id of an alarm view (from things_find).")], &[]),
    read("viewing_maps_list", "views", "The maps the person sees: id, name and kind (floorplan or geo).", "Maps read", "/api/viewing/maps", &[], &[]),
    read("viewing_map_get", "views", "The cameras, links, areas and other items on one map as the person sees it, without their positions.", "Map read", "/api/viewing/maps/{id}", &[needed("id", Path, Id, "The id of a map (from things_find).")], PLACES_OF_A_MAP),
    read("maps_list", "views", "Administrators only: all maps with the roles they are shared with, the role names and the limits of a map.", "Maps read", "/api/viewitems/maps", &[], &[]),
    read("map_get", "views", "Administrators only: one map with its items and roles, without positions.", "Map read", "/api/viewitems/maps/{id}", &[needed("id", Path, Id, "The id of a map (from things_find).")], PLACES_OF_A_MAP),
    read("map_bases_list", "views", "The base maps a geographic map can be shown on, and whether places can be searched by name.", "Base maps read", "/api/viewing/mapbase", &[], &[]),
    read("map_places_find", "views", "Places of the world by name, with latitude and longitude. The words are sent to an outside search service: search only for what the person named as a place.", "Places searched", "/api/viewing/mapsearch", &[needed("q", Query, Text, "One line, up to 200 characters.")], &[]),
    read("smartmap_cell_get", "views", "What a Smart Map cell of a view draws: the cameras the person sees that Milestone has a place for, and the names of saved locations; positions are left out.", "Smart Map read", "/api/viewing/smartmap", &[], &["x", "y", "cone"]),
    read("smartmap_cameras_list", "views", "Administrators only: which cameras Milestone has a place for on the Smart Map (names and whether enabled; positions are left out).", "Cameras of the Smart Map read", "/api/viewitems/smartmap/cameras", &[], &["x", "y", "cone"]),
    read("smartmap_devices_list", "views", "Administrators only: which microphones, speakers, inputs and outputs have a place on the Smart Map (ids; positions are left out).", "Devices of the Smart Map read", "/api/viewitems/smartmap/devices", &[], &["x", "y"]),
    read("smartmap_tile_servers_list", "views", "Administrators only: which Smart Client profiles use an own tile server, by profile name; addresses are left out.", "Tile servers of the profiles read", "/api/viewitems/smartmap/servers", &[], &["url"]),
    read("tile_servers_list", "views", "Administrators only: the tile servers of the maps: name, kind, whether active or offered; addresses and keys are left out.", "Tile servers read", "/api/viewitems/tileservers", &[], &["url", "styleUrl", "glyphsUrl", "spriteUrl", "geocoder"]),
    read("tile_server_local_get", "views", "Administrators only: the Local tile server: its entry, what the uploaded map file is (name, size, zoom levels), the size limit and the free disk space.", "Local tile server read", "/api/viewitems/tileservers/local", &[], &["url", "styleUrl", "glyphsUrl", "spriteUrl", "geocoder", "external"]),
    // ---------- the page
    page("page_rows_show", "Show things as rows the person can open. Use it whenever your answer lists or names cameras or other things, instead of writing the list as text. Give `items`, or `groups` when they fall into kinds; at most 64 rows in all.", "Rows shown", &[
        may_leave("items", Body, Texts, "Rows without a group. Each \"<kind>:<id>\" or \"<kind>:<id>|<note>\"; kind is camera, group, view, dashboard, map, hardware, recorder, user, role, page, or for administrators xrule, datapoint or connector (of XRules); the note is at most 60 characters. Ids come from things_find."),
        may_leave("groups", Body, Groups, "Named groups of rows, at most 12, each with its count. `rows` as in `items`; `note` is one grey sentence under the title (at most 200 characters); `open` true for a group that starts open, such as the exceptions."),
    ]),
    page("page_figures_show", "Show 2 to 6 counts as a bar and tiles. Use it for \"how many\", \"do all\" and shares, instead of writing the counts in the text.", "Figures shown", &[
        may_leave("title", Body, Text, "A short title, when one is needed."),
        needed("figures", Body, Figures, "Each {label, value, tone}: `value` a number; `tone` good, warn, bad or info, left out when neutral."),
    ]),
    page("page_camera_open", "Show 1 to 16 cameras in the Viewing mode, live, or their recordings when `at` is given.", "Cameras shown", &[needed("cameras", Body, Texts, "1 to 16 camera ids; a whole name is taken too."), AT]),
    page("page_group_open", "Show a camera group (its first 16 cameras) or all cameras, live, or recordings when `at` is given.", "Camera group shown", &[needed("group", Body, Text, "The id of a camera group or its whole name, or the word all."), AT]),
    page("page_view_open", "Show a view of XProtect, live, or recordings when `at` is given.", "View shown", &[needed("view", Body, Text, "The id of a view, or its whole name with what stands in brackets, like New View (2 x 2)."), AT]),
    page("page_dashboard_open", "Show a dashboard.", "Dashboard shown", &[needed("dashboard", Body, Text, "The id of a dashboard, or its whole name.")]),
    page("page_map_open", "Show a map.", "Map shown", &[needed("map", Body, Text, "The id of a map, or its whole name.")]),
    page("page_alarms_open", "Open the alarm panel.", "Alarms opened", &[]),
    page("page_alarm_open", "Open one alarm.", "Alarm opened", &[needed("alarm", Body, Id, "The id of an alarm.")]),
    page("page_alarm_stats_open", "Open the alarm statistics.", "Alarm statistics opened", &[]),
    page("page_config_open", "Open a thing or a page in the Configuration mode.", "Configuration opened", &[needed("kind", Body, OneOf(&["camera", "group", "dashboard", "map", "hardware", "recorder", "user", "role", "page", "xrule", "datapoint", "connector"]), "What is opened."), needed("id", Body, Text, "The id of the thing or its whole name, or for `page` the key of the page as things_find gives it.")]),
    page("page_live_show", "Show what is on screen live again.", "Back to live", &[]),
    page("page_archive_goto", "Move what is already on screen to a time in its recordings. To show a camera, group or view the person names at a time, call its page tool with `at`, not this.", "Archive opened at the time", &[needed("at", Body, Moment, "RFC 3339 with offset.")]),
    page("page_theme_set", "Switch the page to dark or light.", "Theme set", &[needed("theme", Body, OneOf(&["dark", "light"]), "The theme.")]),
    page("page_client_setting_set", "Change one setting of how this browser shows the Viewing mode. stats (stream statistics), dots (recording and motion dots), sound (sound for a new alarm), adaptive (adaptive streaming, on by default), boxes (bounding boxes in the Archive), searchBoxes (bounding boxes in search results, on by default) and hideOffline (hide offline cameras in the Live tree) take \"true\" or \"false\"; name (camera name) takes \"always\" or \"hover\"; fit (picture) takes \"keep\" (aspect ratio) or \"fill\" (the pane).", "Setting changed", &[needed("setting", Body, OneOf(&["stats", "name", "dots", "fit", "sound", "adaptive", "boxes", "searchBoxes", "hideOffline"]), "The setting."), needed("value", Body, Text, "The new value, as the description says for the setting.")]),
    page("page_views_sync", "Read the views, dashboards and maps again in the Viewing mode, after they changed elsewhere.", "Views read again", &[]),
];

pub static NOT_TOOLS: &[NotTool] = &[
    // ---------- viewing
    ("POST", "/api/viewing/snapshot", "writes that a snapshot was taken; without a picture the entry would be false"),
    ("GET", "/api/archive", "a socket"),
    ("GET", "/api/archive/objects", "a socket: recorded pictures for a model in the browser"),
    ("GET", "/api/viewing/objecttools", "what the page needs to offer the object search"),
    ("GET", "/api/viewing/objecttools/model", "a file"),
    ("GET", "/api/sound/{camera}", "a socket"),
    ("GET", "/api/speak/{camera}", "a socket"),
    ("GET", "/api/viewing/recording", "which cameras on screen are recorded by hand, for their buttons"),
    ("POST", "/api/cameras/{id}/recording", "an action: stage 3"),
    ("GET", "/api/live/{camera}", "a socket"),
    ("GET", "/api/wall", "a socket"),
    ("GET", "/api/ptz/{camera}", "a socket"),
    ("GET", "/api/archive/search", "a socket; finds carry plates, age and gender"),
    ("GET", "/api/archive/lapse", "up to 10,000 moments for the preview of a time-lapse; timelines_read says where the recordings are"),
    ("GET", "/api/archive/boxes", "finds of metadata: personal data"),
    ("GET", "/api/archive/search/picture", "a picture"),
    ("GET", "/api/bookmarks/beside", "the next or previous bookmark from a time, for the jump buttons of the page; bookmarks_list reads them"),
    ("POST", "/api/bookmarks", "a change: stage 3"),
    ("GET", "/api/bookmarks/{id}", "what a link opens: bookmarks_list has them all"),
    ("PUT", "/api/bookmarks/{id}", "a change: stage 3"),
    ("DELETE", "/api/bookmarks/{id}", "a change: stage 3"),
    ("POST", "/api/locks", "an action: stage 3"),
    ("PUT", "/api/locks/{id}", "a change: stage 3"),
    ("DELETE", "/api/locks/{id}", "an action: stage 3"),
    ("POST", "/api/exports", "an action: stage 3"),
    ("DELETE", "/api/exports/{id}", "a change: stage 3"),
    ("GET", "/api/exports/{id}/file", "a file"),
    ("GET", "/api/exports/{id}/video", "a file"),
    ("POST", "/api/presets/{camera}", "a change: stage 3"),
    ("POST", "/api/presets/{camera}/go", "an action: stage 3"),
    ("POST", "/api/presets/{camera}/import", "dangerous: the product's own dialog"),
    ("PUT", "/api/presets/{camera}/{id}", "a change: stage 3"),
    ("DELETE", "/api/presets/{camera}/{id}", "a change: stage 3"),
    ("POST", "/api/presets/{camera}/{id}/default", "a change: stage 3"),
    ("POST", "/api/patrols/{camera}", "a change: stage 3"),
    ("PUT", "/api/patrols/{camera}/{id}", "a change: stage 3"),
    ("DELETE", "/api/patrols/{camera}/{id}", "a change: stage 3"),
    ("POST", "/api/patrols/{camera}/{id}/start", "an action: stage 3"),
    ("POST", "/api/patrols/{camera}/{id}/stop", "an action: stage 3"),
    // ---------- views, dashboards, maps
    ("PUT", "/api/viewing/xprotect/groups/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewing/xprotect/groups/{id}", "a change: stage 3"),
    ("POST", "/api/viewing/xprotect/groups/{id}/groups", "a change: stage 3"),
    ("POST", "/api/viewing/xprotect/groups/{id}/views", "a change: stage 3"),
    ("PUT", "/api/viewing/xprotect/views/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewing/xprotect/views/{id}", "a change: stage 3"),
    ("POST", "/api/viewing/xprotect/views/{id}/move", "a change: stage 3"),
    ("DELETE", "/api/viewing/viewgroups/{id}", "a change: stage 3"),
    ("POST", "/api/viewitems/overlays", "a change: stage 3"),
    ("PUT", "/api/viewitems/overlays/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/overlays/{id}", "a change: stage 3"),
    ("POST", "/api/viewitems/alarmviews", "a change: stage 3"),
    ("PUT", "/api/viewitems/alarmviews/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/alarmviews/{id}", "a change: stage 3"),
    ("POST", "/api/viewitems/dashboards", "a change: stage 3"),
    ("PUT", "/api/viewitems/dashboards/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/dashboards/{id}", "a change: stage 3"),
    ("POST", "/api/viewitems/dashboards/{id}/copy", "a change: stage 3"),
    ("GET", "/api/viewing/dashboards/{id}/points", "the values of the data points a dashboard shows, for the page; points_list reads them"),
    ("GET", "/api/viewing/dashboards/{id}/history", "what the data points of a dashboard's charts were, as lines for the page to draw"),
    ("GET", "/api/viewing/dashboards/{id}/statistics/{part}", "the statistics a dashboard's charts show, as lines for the page to draw; statistics_get reads them for an administrator"),
    ("GET", "/api/viewing/overlays/history", "what the data points of the overlays were over a stretch of the Archive, for the page to follow the playback"),
    ("GET", "/api/viewing/maps/{id}/points", "the values of the data points a map shows, for the page; points_list reads them"),
    ("GET", "/api/viewing/maps/{id}/tracks", "where the positions of a map's moving items were, as lines for the page to draw"),
    ("GET", "/api/viewing/maps/{id}/picture", "a picture"),
    ("GET", "/api/viewing/maptiles/{server}/{z}/{x}/{y}", "a picture"),
    ("GET", "/api/viewing/mapassets/{server}/{*asset}", "a file"),
    ("POST", "/api/viewitems/maps", "a change: stage 3"),
    ("POST", "/api/viewitems/maps/drawing", "a file"),
    ("PUT", "/api/viewitems/maps/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/maps/{id}", "a change: stage 3"),
    ("POST", "/api/viewitems/maps/{id}/copy", "a change: stage 3"),
    ("PUT", "/api/viewitems/maps/{id}/picture", "a file"),
    ("DELETE", "/api/viewitems/maps/{id}/picture", "a change: stage 3"),
    ("POST", "/api/viewitems/smartmap/locations", "a change: stage 3"),
    ("PUT", "/api/viewitems/smartmap/locations/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/smartmap/locations/{id}", "a change: stage 3"),
    ("GET", "/api/tiles/{key}/{look}/{z}/{x}/{file}", "an address with a key for another program"),
    ("PUT", "/api/viewitems/tileservers/local/external", "opens an address without a sign-in: the product's own dialog"),
    ("POST", "/api/viewitems/tileservers", "a secret"),
    ("POST", "/api/viewitems/tileservers/test", "a secret; calls a chosen address"),
    ("PUT", "/api/viewitems/tileservers/{id}", "a secret"),
    ("DELETE", "/api/viewitems/tileservers/{id}", "a change: stage 3"),
    ("PUT", "/api/viewitems/tileservers/local/file", "a file"),
    ("DELETE", "/api/viewitems/tileservers/local/file", "takes the ground of every map: the product's own dialog"),
    ("PUT", "/api/viewitems/tileservers/local/limit", "the limit of the disk belongs to the administrator"),
    // ---------- forums
    ("GET", "/api/viewitems/forums", "who reads which forum is set up in the page; no tool of forums yet"),
    ("GET", "/api/viewitems/forums/{id}", "who reads which forum is set up in the page; no tool of forums yet"),
    ("POST", "/api/viewitems/forums", "a change: stage 3"),
    ("PUT", "/api/viewitems/forums/{id}", "a change: stage 3"),
    ("DELETE", "/api/viewitems/forums/{id}", "a change: stage 3"),
    ("GET", "/api/viewing/forums", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/threads", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/threads", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/threads/{id}", "posts are text of other people and could steer the model"),
    ("PUT", "/api/viewing/forums/threads/{id}", "posts are text of other people and could steer the model"),
    ("DELETE", "/api/viewing/forums/threads/{id}", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/threads/{id}/posts", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/threads/{id}/follow", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/posts/{id}", "posts are text of other people and could steer the model"),
    ("PUT", "/api/viewing/forums/posts/{id}", "posts are text of other people and could steer the model"),
    ("DELETE", "/api/viewing/forums/posts/{id}", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/posts/{id}/tick", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/pictures", "a picture"),
    ("GET", "/api/viewing/forums/pictures/{id}", "a picture"),
    ("POST", "/api/viewing/forums/seen", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/people", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/things", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/about", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/notes", "posts are text of other people and could steer the model"),
    ("POST", "/api/viewing/forums/notes/read", "posts are text of other people and could steer the model"),
    ("GET", "/api/viewing/forums/live", "a socket"),
];
