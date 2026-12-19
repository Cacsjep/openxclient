//! What is fixed across XProtect installations: the security areas, the kinds of devices,
//! the names shown for permission keys, and the starting points for a new role.

use serde_json::{json, Value};

/// Built-in "Always" time profile of role time-profile fields, and "no profile".
pub const ALWAYS_TIME_PROFILE: &str = "11111111-1111-1111-1111-111111111111";
pub const NO_TIME_PROFILE: &str = "00000000-0000-0000-0000-000000000000";

/// The overall-security area "Management Server": its "Read" is what lets a login read the configuration.
pub const MANAGEMENT_SERVER: &str = "e9914e39-a67a-496c-a3c1-5b4aaab28f15";
/// Security namespaces of rules, alarm definitions and user-defined events (measured on 2026 R2:
/// Rules GENERIC_WRITE 2, CREATE_RULE 8; Alarm Definitions GENERIC_WRITE 2; User-defined Events
/// GENERIC_WRITE 2, TRIGGER 8).
pub const RULES_NS: &str = "c24c91a7-7d89-459b-b78e-c4548c74640d";
pub const ALARM_DEFINITIONS_NS: &str = "9807ca8a-46c2-45ed-9446-6423dae2cd88";
pub const USER_EVENTS_NS: &str = "d4ff31cd-d9ac-46df-8e92-5b545d191baf";
const CAMERAS: &str = "623d03f8-c5d5-46bc-a2f4-4c03562d4f85";
const MICROPHONES: &str = "15f48f88-ca89-4926-9a84-2b02864ec77a";
const METADATA: &str = "ede4d51c-f691-4894-9c0b-c3ae096dc04d";
const VIEW_GROUPS: &str = "ec543c56-adf7-4600-b9ad-97e166552be9";
const ACCESS_CONTROL_UNITS: &str = "6d3bdb33-d913-470f-8784-3dd4ee94db8c";
const SEARCH: &str = "d2d396e4-819e-4226-aa7f-af36896d78bc";

/// Overall-security areas: (id, name).
pub const NAMESPACES: &[(&str, &str)] = &[
    (MANAGEMENT_SERVER, "Management Server"),
    ("9710735d-eb10-44ea-888d-fa8ab05a6433", "Recording Servers"),
    ("6339122c-04f5-41f2-b3e3-3555997cfcef", "Failover Servers"),
    ("f97772d8-7b6d-4ea4-b6b5-ee4ea010fa2c", "Hardware"),
    (CAMERAS, "Cameras"),
    (MICROPHONES, "Microphones"),
    ("48b602bc-e752-4bbf-8e2a-7de01f53a6dd", "Speakers"),
    (METADATA, "Metadata"),
    ("3ed79ef0-ee2f-40b8-a49a-17e9380c5932", "Input"),
    ("a95fce90-753d-4cb7-86fb-f8cad9f93b67", "Output"),
    ("8732fcac-a63c-46ea-9683-532b4c6644e7", "Smart Wall"),
    (VIEW_GROUPS, "View Groups"),
    ("d4ff31cd-d9ac-46df-8e92-5b545d191baf", "User-defined Events"),
    ("2e319f3e-0350-4df1-90c6-633ead31c117", "Analytics Events"),
    ("d4d19c01-03f2-4ac6-9d2b-5356b5de62f1", "Generic Events"),
    ("988d493d-1597-4be6-aff0-396bfd5d047a", "Matrix"),
    ("c24c91a7-7d89-459b-b78e-c4548c74640d", "Rules"),
    ("875f4a4e-4d78-4a8d-a978-290227253475", "Sites"),
    ("2d4048fa-41da-435a-a800-2419137e4a3e", "System Monitor"),
    ("46bb0392-fd06-465b-8776-b90ac16639b3", "Alarms"),
    ("9807ca8a-46c2-45ed-9446-6423dae2cd88", "Alarm Definitions"),
    ("55bf1320-0224-48c7-8f57-bd41090576c8", "Metadata Search"),
    (SEARCH, "Search"),
    ("c201ae6f-6ff3-41d4-bcbf-0f9db5049988", "Server Logs"),
    (ACCESS_CONTROL_UNITS, "Access Control Units"),
    ("77fa1106-fa1d-4c52-a945-b6f87f89deec", "Incident Properties"),
    ("743c1a10-c864-4f9f-8a56-57f31e42d1db", "Incident Projects"),
    ("14d0e992-e258-4582-8ee3-ae8e42966c66", "Reports"),
    ("b9a5bc9c-e9a5-4a15-8453-ffa41f2815ac", "Webhooks"),
    ("116be85f-64c6-4125-9f7a-73d41006e7d1", "Users"),
    ("d4ce420c-9387-4afa-a15a-21abe59150c3", "FlexView"),
];

pub fn namespace_name(id: &str) -> Option<&'static str> {
    NAMESPACES.iter().find(|n| n.0 == id).map(|n| n.1)
}

/// Kinds of devices: (REST resource, name, REST resource of its groups).
pub const DEVICE_KINDS: &[(&str, &str, &str)] = &[
    ("cameras", "Cameras", "cameraGroups"),
    ("microphones", "Microphones", "microphoneGroups"),
    ("speakers", "Speakers", "speakerGroups"),
    ("metadata", "Metadata", "metadataGroups"),
    ("inputEvents", "Inputs", "inputEventGroups"),
    ("outputs", "Outputs", "outputGroups"),
];

/// What else a role is given permissions on, one by one: (REST resource, name, security namespace).
/// The items of plug-ins come with it, as Milestone names them. Not here, as Milestone has no such
/// task for them (measured on 2026 R2): recording servers, rules, alarm definitions, analytics events.
pub const ITEM_KINDS: &[(&str, &str, &str)] = &[
    ("videoWalls", "Smart Walls", "8732fcac-a63c-46ea-9683-532b4c6644e7"),
    ("viewGroups", "View groups", VIEW_GROUPS),
    ("userDefinedEvents", "User-defined events", USER_EVENTS_NS),
    ("matrix", "Matrix", "988d493d-1597-4be6-aff0-396bfd5d047a"),
    ("accessControlGroups", "Access control groups", ACCESS_CONTROL_UNITS),
    ("accessControlUnits", "Access control units", ACCESS_CONTROL_UNITS),
];

pub fn group_resource(resource: &str) -> Option<&'static str> {
    DEVICE_KINDS.iter().find(|k| k.0 == resource).map(|k| k.2)
}

/// The device permissions shown first; the rest are behind "all permissions".
const ESSENTIAL: &[&str] = &[
    "GENERIC_READ", "VIEW_LIVE", "LIVE", "LISTEN", "PLAYBACK", "EXPORT", "ptz_CONTROL", "PTZ_CONTROL", "ACTIVATE_PTZ_PRESET", "READ_BOOKMARKS", "CREATE_BOOKMARKS", "SMARTSEARCH", "ACTIVATE", "GENERIC_WRITE",
];

const LABELS: &[(&str, &str)] = &[
    ("GENERIC_READ", "Read"), ("GENERIC_WRITE", "Edit"), ("VIEW_LIVE", "Live"), ("LIVE", "Live"),
    ("VIEW_RESTRICTED_LIVE", "Live (restricted)"), ("LISTEN", "Listen"), ("LISTEN_RESTRICTED_LIVE", "Listen (restricted)"), ("SPEAK", "Speak"),
    ("PLAYBACK", "Playback"), ("PLAYBACK_RESTRICTED_RECORDINGS", "Playback (restricted)"),
    ("READ_REMOTE_RECORDINGS", "Retrieve remote recordings"), ("READ_SEQUENCES", "Read sequences"), ("SMARTSEARCH", "Smart search"),
    ("EXPORT", "Export"), ("CREATE_BOOKMARKS", "Create bookmarks"), ("READ_BOOKMARKS", "View bookmarks"),
    ("EDIT_BOOKMARKS", "Edit bookmarks"), ("DELETE_BOOKMARKS", "Delete bookmarks"),
    ("CREATE_EVIDENCE_LOCK", "Create evidence locks"), ("READ_EVIDENCE_LOCK", "View evidence locks"), ("DELETE_EVIDENCE_LOCK", "Delete evidence locks"),
    ("CREATE_RESTRICTIONS", "Create restrictions"), ("READ_RESTRICTIONS", "View restrictions"), ("DELETE_RESTRICTIONS", "Delete restrictions"),
    ("START_MANUAL_RECORDING", "Start manual recording"), ("STOP_MANUAL_RECORDING", "Stop manual recording"),
    ("AUX_COMMANDS", "AUX commands"), ("HARDWARECOMMAND", "Hardware commands"), ("ptz_CONTROL", "PTZ control"), ("PTZ_CONTROL", "PTZ control"), ("ACTIVATE_PTZ_PRESET", "PTZ presets"),
    ("MANAGE_PTZ_PRESET", "Manage PTZ presets"), ("MANAGE_LOCK_PTZ_PRESET", "Lock PTZ presets"),
    ("RESERVE_PTZ_SESSION", "Reserve PTZ session"), ("RELEASE_PTZ_SESSION", "Release PTZ session"),
    ("DELETE_RECORDINGS", "Delete recordings"), ("LIFT_PRIVACY_MASKING", "Lift privacy masking"), ("DEVICEPTZPRIORITY", "PTZ priority"),
    ("ACTIVATE", "Activate"), ("CONNECT", "Connect"), ("STATUS_API", "Status API"), ("ADMIN_SECURITY", "Manage security"),
    ("ADMIN_FEDERATED_HIERARCHY", "Federated hierarchy"), ("BACKUP_CONFIGURATION", "Backup configuration"),
    ("AUTHORIZE_USER", "Authorize users (dual authorization)"), ("GENERIC_DISABLE", "Disable"), ("GENERIC_NOTIFY", "Receive notifications"),
    ("EDIT_ALARM_SETTINGS", "Edit alarm settings"), ("DELETE", "Delete"), ("OPERATE", "Operate"), ("CREATE_VIEWGROUP", "Create view groups"),
    ("READ_PUBLIC_SEARCH", "Read public searches"), ("CREATE_PUBLIC_SEARCH", "Create public searches"),
    ("EDIT_PUBLIC_SEARCH", "Edit public searches"), ("DELETE_PUBLIC_SEARCH", "Delete public searches"),
];

/// The name shown for a permission key; one the list does not have is said in plain words.
pub fn label(key: &str) -> String {
    match LABELS.iter().find(|l| l.0.eq_ignore_ascii_case(key)) {
        Some(l) => l.1.to_string(),
        None => {
            let plain = key.replace('_', " ").to_lowercase();
            plain[..1.min(plain.len())].to_uppercase() + plain.get(1..).unwrap_or("")
        }
    }
}

/// A starting point for a new role: permissions allowed in overall security (so they hold for
/// devices added later too). Nothing is denied. Every device permission needs Read.
pub struct Template {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// (namespace id, keys to allow)
    pub allow: Vec<(&'static str, Vec<&'static str>)>,
}

pub fn templates() -> Vec<Template> {
    let live = vec![
        (CAMERAS, vec!["GENERIC_READ", "VIEW_LIVE"]),
        (MICROPHONES, vec!["GENERIC_READ", "LISTEN"]),
        (METADATA, vec!["GENERIC_READ", "LIVE"]),
        (VIEW_GROUPS, vec!["GENERIC_READ", "OPERATE"]),
    ];
    let plus = |base: &[(&'static str, Vec<&'static str>)], add: &[(&'static str, &[&'static str])]| {
        let mut all = base.to_vec();
        for (ns, keys) in add {
            match all.iter_mut().find(|x| x.0 == *ns) {
                Some(entry) => entry.1.extend(keys.iter().copied()),
                None => all.push((ns, keys.to_vec())),
            }
        }
        all
    };
    let archive = plus(&live, &[
        (CAMERAS, &["PLAYBACK", "READ_SEQUENCES", "SMARTSEARCH", "READ_BOOKMARKS"]),
        (MICROPHONES, &["PLAYBACK", "READ_SEQUENCES"]),
        (METADATA, &["PLAYBACK", "READ_SEQUENCES"]),
        (SEARCH, &["GENERIC_READ"]),
    ]);
    let export = plus(&archive, &[(CAMERAS, &["EXPORT"]), (MICROPHONES, &["EXPORT"]), (METADATA, &["EXPORT"])]);
    vec![
        Template { id: "live", name: "Live only", description: "Watch live video and listen to live audio. No recordings.", allow: live },
        Template { id: "archive", name: "Live and archive", description: "Live plus playback, timeline, smart search and viewing bookmarks.", allow: archive },
        Template { id: "export", name: "Live, archive and export", description: "Everything in Live and archive, plus exporting video, audio and metadata.", allow: export },
    ]
}

/// The fixed part of what the role editor needs.
pub fn lookups() -> Value {
    json!({
        "namespaces": NAMESPACES.iter().map(|n| json!({ "id": n.0, "name": n.1 })).collect::<Vec<_>>(),
        // The page says how long saving device permissions will take (and reading them, where
        // Milestone has no effective permissions and they are read device by device).
        "permissionSeconds": crate::milestone::permission_seconds(1),
        "deviceKinds": DEVICE_KINDS.iter().map(|k| json!({ "resource": k.0, "name": k.1, "groups": k.2 })).collect::<Vec<_>>(),
        "essentialKeys": ESSENTIAL,
        "labels": LABELS.iter().map(|l| (l.0.to_string(), Value::from(l.1))).collect::<serde_json::Map<_, _>>(),
        "templates": templates().iter().map(|t| json!({ "id": t.id, "name": t.name, "description": t.description })).collect::<Vec<_>>(),
        "alwaysTimeProfileId": ALWAYS_TIME_PROFILE,
        "noTimeProfileId": NO_TIME_PROFILE,
    })
}
