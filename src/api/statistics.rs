//! The page Statistics and its settings, for administrators (`admin_only`: "statistics"). What is kept is
//! `crate::statistics`; these routes read it, hand it out as CSV, change how much is kept and delete it. Also what
//! the charts of a dashboard name of it, read for who sees the dashboard (`dashboards::seen_statistics`).

use std::collections::HashSet;

use serde_json::Map;

use super::*;
use crate::statistics::{Ask, Part, Settings, MB_LEAST, MB_MOST};

/// At most this many rows of a CSV file.
const CSV_ROWS_AT_MOST: usize = 200_000;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `GET /api/statistics/{part}?from&to[&camera=]`: the figures of one part for the rows of the page. Of the cameras,
/// `each=<measure>&ids=a,b[&one=a]` gives one measure of many at once, `one` naming those that are a row of their own.
pub(super) async fn read(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(part): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&who, "statistics", 120)?;
    let now = now();
    let ask = Ask::parse(&part, &q, now).map_err(bad)?;
    figures(&app, ask, now).await.map(Json)
}

/// The figures of what is asked, read away from the request workers.
async fn figures(app: &App, ask: Ask, now: i64) -> Result<Value, ApiError> {
    let camera = ask.camera.clone().filter(|_| ask.part == Part::Cameras);
    // The cameras whose recording span is a row of its own.
    let spans = ask.each.as_ref().filter(|e| e.what == "span").map_or_else(Vec::new, |e| e.one.clone());
    let stats = app.statistics.clone();
    let read = tokio::task::spawn_blocking(move || stats.answer(&ask, now)).await.map_err(|e| unread(&e))?;
    let mut out = read.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    add_kept(&mut out, camera.as_deref(), &spans, |id| app.sysstatus.retain_minutes(id));
    Ok(out)
}

// ---------- what a chart of a dashboard may name of the statistics

/// What a measure is of.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Of {
    Camera,
    Recorder,
    Storage,
    /// Of the whole system: there is nothing to choose.
    Nothing,
}

impl Of {
    /// An id of a thing of this kind as the page writes it: of a storage `<recording server>:<storage>`.
    pub(super) fn id(self, v: &str) -> Option<String> {
        let plain = |v: &str| (1..=64).contains(&v.len()) && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'));
        let v = v.trim().to_ascii_lowercase();
        let fits = match self {
            Of::Camera | Of::Recorder => plain(&v),
            Of::Storage => v.split_once(':').is_some_and(|(recorder, storage)| plain(recorder) && plain(storage)),
            Of::Nothing => false,
        };
        fits.then_some(v)
    }
}

/// One measure of the page Statistics: the other half of `MEASURES` in `web\js\statistics.js`, which says how each
/// is drawn. `all` and `one` are what the page's `series` reads of an answer: a key added there is added here.
pub(super) struct Measure {
    pub(super) what: &'static str,
    part: Part,
    pub(super) of: Of,
    /// The keys of the answer for all together (`group.key`); `list[].key` is a key of every entry of a list, which
    /// the page adds up itself: it goes without the entry's id and name.
    all: &'static [&'static str],
    /// The keys of the entry of a thing that is named.
    one: &'static [&'static str],
}

const fn m(what: &'static str, part: Part, of: Of, all: &'static [&'static str], one: &'static [&'static str]) -> Measure {
    Measure { what, part, of, all, one }
}

const MEASURES: &[Measure] = &[
    m("outages", Part::Cameras, Of::Camera, &["offline.bad", "offline.unknown"], &["outages", "gaps", "cut"]),
    m("bps", Part::Cameras, Of::Camera, &["total.bps"], &["values", "streams"]),
    m("fps", Part::Cameras, Of::Camera, &["total.fps"], &["values", "asked"]),
    m("used", Part::Cameras, Of::Camera, &["total.used"], &["values"]),
    m("span", Part::Cameras, Of::Camera, &["total.span"], &["values", "keptSeconds"]),
    m("online", Part::Cameras, Of::Nothing, &["total.online"], &[]),
    m("unlicensed", Part::Cameras, Of::Nothing, &["total.unlicensed"], &[]),
    m("conn", Part::Recorders, Of::Recorder, &["state.bad", "state.unknown"], &["outages", "gaps", "cut"]),
    m("recorded", Part::Recorders, Of::Recorder, &["total.recorded"], &["recorded"]),
    m("received", Part::Recorders, Of::Recorder, &["total.received"], &["received"]),
    m("rsOnline", Part::Recorders, Of::Recorder, &["total.online"], &["online"]),
    m("rsOffline", Part::Recorders, Of::Recorder, &["total.offline"], &["offline"]),
    m("rsAnswer", Part::Recorders, Of::Recorder, &["recorders[].answer"], &["answer"]),
    m("usage", Part::Recorders, Of::Storage, &["storages[].pct"], &["pct"]),
    m("answer", Part::Milestone, Of::Nothing, &["answer.median"], &[]),
    m("requests", Part::Milestone, Of::Nothing, &["requests.total"], &[]),
    m("failed", Part::Milestone, Of::Nothing, &["requests.failed"], &[]),
    m("wait", Part::Milestone, Of::Nothing, &["wait"], &[]),
    m("held", Part::Milestone, Of::Nothing, &["held"], &[]),
    m("people", Part::Service, Of::Nothing, &["people"], &[]),
    m("live", Part::Service, Of::Nothing, &["viewing.live"], &[]),
    m("archive", Part::Service, Of::Nothing, &["viewing.archive"], &[]),
    m("exports", Part::Service, Of::Nothing, &["viewing.exports"], &[]),
    m("sent", Part::Service, Of::Nothing, &["sent"], &[]),
    m("cpu", Part::Service, Of::Nothing, &["cpu"], &[]),
    m("memory", Part::Service, Of::Nothing, &["memory"], &[]),
    m("pages", Part::Service, Of::Nothing, &["pages"], &[]),
    m("warnings", Part::Service, Of::Nothing, &["warnings"], &[]),
    m("errors", Part::Service, Of::Nothing, &["errors"], &[]),
];

/// The measure of this name.
pub(super) fn measure(what: &str) -> Option<&'static Measure> {
    MEASURES.iter().find(|m| m.what == what)
}

/// What the charts of a dashboard name of one measure.
struct Named {
    measure: &'static Measure,
    /// All together.
    all: bool,
    ids: HashSet<String>,
}

/// The sources of the charts among `widgets` whose measure is of this part.
fn named_by(widgets: &[Value], part: Part) -> Vec<Named> {
    let mut out: Vec<Named> = vec![];
    for source in widgets.iter().filter(|w| w["kind"] == "chart").flat_map(|w| w["stats"].as_array().into_iter().flatten()) {
        let Some(measure) = source["what"].as_str().and_then(measure).filter(|m| m.part == part) else { continue };
        let mut named = match out.iter().position(|n| n.measure.what == measure.what) {
            Some(at) => out.swap_remove(at),
            None => Named { measure, all: false, ids: HashSet::new() },
        };
        match source["of"].as_array() {
            None => named.all = true,
            Some(ids) => named.ids.extend(ids.iter().filter_map(Value::as_str).map(str::to_string)),
        }
        out.push(named);
    }
    out
}

/// Takes out of what is asked every id the charts do not name: of `each=` for its measure, of `camera=` for any.
fn narrow(ask: &mut Ask, named: &[Named]) {
    if let Some(each) = &mut ask.each {
        let ids = named.iter().find(|n| n.measure.what == each.what).map(|n| &n.ids);
        each.ids.retain(|id| ids.is_some_and(|ids| ids.contains(id)));
        each.one.retain(|id| each.ids.contains(id));
    }
    // No camera has the empty id: the answer is that of a camera that is none, and not that of all.
    if ask.camera.as_ref().is_some_and(|id| !named.iter().any(|n| n.ids.contains(id))) {
        ask.camera = Some(String::new());
    }
}

fn take(from: &Value, key: &str, into: &mut Map<String, Value>) {
    if let Some(v) = from.get(key) {
        into.insert(key.to_string(), v.clone());
    }
}

/// Of a reading only what the named measures are drawn from: every other key goes, above all the lists of things to
/// choose from, the names within the figures of all together and the figures of things nobody named.
fn only_named(full: &Value, named: &[Named], camera: Option<&str>) -> Value {
    let mut out = Map::new();
    for key in ["empty", "t", "step", "leftOut"] {
        take(full, key, &mut out);
    }
    if let Some(off) = full["off"].as_array() {
        let off: Vec<&Value> = off.iter().filter(|v| v.as_str().is_some_and(|id| named.iter().any(|n| n.ids.contains(id)))).collect();
        out.insert("off".into(), json!(off));
    }
    for path in named.iter().filter(|n| n.all).flat_map(|n| n.measure.all).filter(|p| !p.contains("[]")) {
        match path.split_once('.') {
            None => take(full, path, &mut out),
            Some((group, key)) => {
                if let Some(v) = full.get(group).and_then(|g| g.get(key)) {
                    if let Value::Object(kept) = out.entry(group).or_insert_with(|| json!({})) {
                        kept.insert(key.to_string(), v.clone());
                    }
                }
            }
        }
    }
    for list in ["each", "recorders", "storages"] {
        let Some(entries) = full[list].as_array() else { continue };
        let entries: Vec<Value> = entries.iter().filter_map(|entry| {
            let id = entry["id"].as_str().unwrap_or("");
            let mut kept = Map::new();
            for n in named {
                if n.ids.contains(id) {
                    for key in ["id", "name", "recorder"].iter().chain(n.measure.one) {
                        take(entry, key, &mut kept);
                    }
                }
                if n.all {
                    for key in n.measure.all.iter().filter_map(|p| p.strip_prefix(list)?.strip_prefix("[].")) {
                        take(entry, key, &mut kept);
                    }
                }
            }
            (!kept.is_empty()).then_some(Value::Object(kept))
        }).collect();
        out.insert(list.into(), Value::Array(entries));
    }
    // One camera (`camera=`), which the reading names by the measures themselves.
    if let Some(chosen) = full.get("chosen") {
        let mut kept = Map::new();
        for n in named.iter().filter(|n| camera.is_some_and(|id| n.ids.contains(id))) {
            take(chosen, "id", &mut kept);
            take(chosen, "name", &mut kept);
            for key in n.measure.one {
                let key = match *key {
                    "values" => n.measure.what,
                    "cut" => "outagesCut",
                    other => other,
                };
                take(chosen, key, &mut kept);
            }
        }
        out.insert("chosen".into(), if chosen.is_object() { Value::Object(kept) } else { Value::Null });
    }
    Value::Object(out)
}

/// A reading of one part for who sees a dashboard with these widgets: the query and the answer of `read`, of what
/// its charts name and nothing else. Who may see the dashboard the caller has checked.
pub(super) async fn of_charts(app: &App, widgets: &[Value], part: &str, q: &HashMap<String, String>) -> R {
    let now = now();
    let mut ask = Ask::parse(part, q, now).map_err(bad)?;
    let named = named_by(widgets, ask.part);
    if named.is_empty() {
        return Err(fail(StatusCode::FORBIDDEN, "No chart of this dashboard shows these statistics."));
    }
    narrow(&mut ask, &named);
    let camera = ask.camera.clone();
    let full = figures(app, ask, now).await?;
    Ok(Json(only_named(&full, &named, camera.as_deref())))
}

/// Adds how long the camera's recording storage keeps recordings (`retain`, minutes, as the system status knows it
/// now): to the one camera chosen, and to the cameras of `one` in a reading of many.
fn add_kept(out: &mut Value, camera: Option<&str>, one: &[String], retain: impl Fn(&str) -> Option<u64>) {
    let kept = |id: &str| retain(id).map(|minutes| json!(minutes.saturating_mul(60)));
    if let Some(seconds) = camera.filter(|_| out["chosen"].is_object()).and_then(kept) {
        out["chosen"]["keptSeconds"] = seconds;
    }
    for x in out.get_mut("each").and_then(Value::as_array_mut).into_iter().flatten() {
        if let Some(seconds) = x["id"].as_str().filter(|id| one.iter().any(|o| o == id)).and_then(kept) {
            x["keptSeconds"] = seconds;
        }
    }
}

/// `GET /api/statistics/{part}/csv?from&to`: every series of the tab, a row per point.
pub(super) async fn csv(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(part): Path<String>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    not_too_often(&who, "statistics as CSV", 6)?;
    let now = now();
    let ask = Ask::parse(&part, &q, now).map_err(bad)?;
    let (from, to) = (ask.from, ask.to);
    let stats = app.statistics.clone();
    let read = tokio::task::spawn_blocking(move || stats.csv_rows(&ask, now, CSV_ROWS_AT_MOST)).await.map_err(|e| unread(&e))?;
    let (rows, total) = read.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    let said = (total > rows.len()).then(|| format!("{} more rows were left out. Choose a shorter range.", logcsv::thousands((total - rows.len()) as u64)));
    app.store.audit(&who, "Statistics downloaded", &format!("{part}, {} to {}; {} rows as CSV", crate::models::moment(from * 1000), crate::models::moment(to * 1000), logcsv::thousands(rows.len() as u64)), true);
    Ok(logcsv::file(&format!("statistics-{part}"), &["Time", "Series", "Count", "Average", "Lowest", "Median", "95 % within", "Highest", "Failed"], logcsv::in_pieces(rows, |r| r), said))
}

fn settings_now(app: &AppState) -> Value {
    let s = Settings::read(&app.store);
    let (bytes, since) = app.statistics.usage();
    let mut out = s.json();
    out["bytes"] = json!(bytes);
    out["since"] = json!(since.map(|t| t * 1000));
    out["defaultMb"] = json!(crate::statistics::DEFAULT_MB);
    out["leastMb"] = json!(MB_LEAST);
    out["mostMb"] = json!(MB_MOST);
    out
}

/// What the settings are now, read away from the request workers (the size is asked of the file).
async fn answer_settings(app: &App) -> R {
    let app = app.clone();
    tokio::task::spawn_blocking(move || settings_now(&app)).await.map(Json).map_err(|e| unread(&e))
}

/// `GET /api/statistics/settings`: whether statistics are kept, how large they may get, how large they are.
pub(super) async fn settings(State(app): State<App>) -> R {
    answer_settings(&app).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Asked {
    keep: Option<bool>,
    max_mb: Option<u64>,
    /// Said by who was asked: a size below what the statistics take deletes the oldest of them.
    #[serde(default)]
    confirm: bool,
}

/// `PUT /api/statistics/settings` `{keep, maxMb, confirm}`: a smaller size makes the file smaller at once.
/// A size below what the statistics take at this moment deletes the oldest of them for good: taken only
/// with `confirm: true`, and without it nothing is stored (the round of `run` would prune to it too).
pub(super) async fn put_settings(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    if let Some(mb) = asked.max_mb.filter(|mb| !(MB_LEAST..=MB_MOST).contains(mb)) {
        let refused = bad(format!("The statistics may take from {MB_LEAST} MB to {} GB, not {mb} MB.", MB_MOST / 1024));
        note_refused(&app, &who, "Statistics settings changed", &format!("at most: {mb} MB"), &refused);
        return Err(refused);
    }
    if let Some(mb) = asked.max_mb.filter(|_| !asked.confirm) {
        let stats = app.statistics.clone();
        let used = tokio::task::spawn_blocking(move || stats.usage().0).await.map_err(|e| unread(&e))?;
        if used > mb.saturating_mul(1048576) {
            let refused = bad(format!("The statistics take {} MB at this moment: at most {mb} MB deletes the oldest of them for good, and that was not confirmed. Nothing was changed.", used.div_ceil(1048576)));
            note_refused(&app, &who, "Statistics settings changed", &format!("at most: {mb} MB"), &refused);
            return Err(refused);
        }
    }
    // Read, changed and written as one: two administrators at once do not undo each other.
    let (was, now, said, written) = {
        let _editing = app.store.editing();
        let was = Settings::read(&app.store);
        let now = Settings { keep: asked.keep.unwrap_or(was.keep), max_mb: asked.max_mb.unwrap_or(was.max_mb) };
        let mut said = vec![];
        if now.keep != was.keep {
            said.push(format!("kept: {} -> {}", if was.keep { "on" } else { "off" }, if now.keep { "on" } else { "off" }));
        }
        if now.max_mb != was.max_mb {
            said.push(format!("at most: {} MB -> {} MB", was.max_mb, now.max_mb));
        }
        let written = if said.is_empty() { Ok(()) } else { kept(app.store.try_set_setting("statistics", &now.json().to_string())) };
        (was, now, said, written)
    };
    if !said.is_empty() {
        note(&app, &who, "Statistics settings changed", &said.join("; "), &written);
        written?;
        if now.max_mb < was.max_mb {
            let stats = app.statistics.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || stats.prune(chrono::Utc::now().timestamp(), now.max_mb.saturating_mul(1048576))).await {
                crate::error!("the statistics were not made smaller {}", crate::log::kv("said", &e.to_string()));
            }
        }
    }
    answer_settings(&app).await
}

/// `DELETE /api/statistics`: every statistic is deleted; if they are kept, new ones begin with the next sample.
pub(super) async fn delete_all(State(app): State<App>, Extension(Who(who)): Extension<Who>) -> R {
    let stats = app.statistics.clone();
    let (bytes, done) = tokio::task::spawn_blocking(move || (stats.usage().0, stats.delete_all())).await.unwrap_or_else(|e| (0, Err(e.to_string())));
    note(&app, &who, "Statistics deleted", &format!("{} MB", bytes.div_ceil(1048576)), &done);
    done.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    answer_settings(&app).await
}

/// A reading that did not come back from its thread: the reader gets a sentence, the log the fault.
fn unread(e: &tokio::task::JoinError) -> ApiError {
    crate::error!("the statistics could not be read {}", crate::log::kv("said", &e.to_string()));
    fail(StatusCode::INTERNAL_SERVER_ERROR, "The statistics could not be read. The log of the service says why.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_says_how_long_the_storage_of_a_camera_that_is_a_row_of_its_own_keeps_recordings() {
        let retain = |id: &str| (id != "c").then_some(2);
        let mut out = json!({ "chosen": { "id": "a" } });
        add_kept(&mut out, Some("a"), &[], retain);
        assert_eq!(out["chosen"]["keptSeconds"], json!(120));
        let mut out = json!({ "chosen": null });
        add_kept(&mut out, Some("a"), &[], retain);
        assert_eq!(out, json!({ "chosen": null }));
        let mut out = json!({ "each": [{ "id": "a" }, { "id": "b" }, { "id": "c" }] });
        add_kept(&mut out, None, &["a".to_string(), "c".to_string()], retain);
        assert_eq!(out, json!({ "each": [{ "id": "a", "keptSeconds": 120 }, { "id": "b" }, { "id": "c" }] }));
    }
}
