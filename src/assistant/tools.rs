//! The catalogue of the assistant's tools: one table per area of the product, joined here. Every route of
//! `routes()` is a tool's route or stands in a `NOT_TOOLS` with why (a test beside the routes keeps that).

use super::{NotTool, Tool};

pub mod devices;
pub mod people;
pub mod viewing;

/// The areas and what is in each: what `tools_open` offers to open.
pub const AREAS: &[(&str, &str)] = &[
    ("devices", "Hardware, cameras, microphones, speakers, inputs, outputs, metadata and their device groups."),
    ("servers", "Recording servers, storages and archives, failover, mobile servers and the site."),
    ("system", "State of the system, licences, logs, Activity, reports, statistics and settings of OpenXClient."),
    ("users", "Basic and Windows users, roles and their permissions, user groups, work schedules and identity providers."),
    ("rules", "Rules, user-defined and other events, time and notification profiles, XRules, data points and connectors."),
    ("alarms", "Alarms, alarm definitions and alarm statistics."),
    ("viewing", "Camera groups, live and recorded viewing, bookmarks, evidence locks, exports and PTZ presets."),
    ("views", "Views, view groups, dashboards, alarm views and maps."),
    ("page", "What the open page does: show things as rows, open a camera, view, map or page, change how it looks."),
];

pub fn all() -> impl Iterator<Item = &'static Tool> {
    devices::TOOLS.iter().chain(people::TOOLS).chain(viewing::TOOLS)
}

/// The routes that are no tools, each with why.
pub fn not_tools() -> impl Iterator<Item = &'static NotTool> {
    devices::NOT_TOOLS.iter().chain(people::NOT_TOOLS).chain(viewing::NOT_TOOLS)
}

/// The tool of a name; also of a name with a part in the plural or the singular where it is not ("alarms_definitions_list"
/// of a small model), as long as only one tool is meant.
pub fn tool(name: &str) -> Option<&'static Tool> {
    let parts = |name: &str| name.split('_').map(|part| part.trim_end_matches('s').to_string()).collect::<Vec<_>>();
    all().find(|t| t.name == name).or_else(|| {
        let mut meant = all().filter(|t| parts(t.name) == parts(name));
        meant.next().filter(|_| meant.next().is_none())
    })
}
