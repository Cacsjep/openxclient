//! The page Statistics and its settings, for administrators (`admin_only`: "statistics"). What is kept is
//! `crate::statistics`; these routes read it, hand it out as CSV, change how much is kept and delete it.

use super::*;
use crate::statistics::{Ask, Settings, MB_LEAST, MB_MOST};

/// At most this many rows of a CSV file.
const CSV_ROWS_AT_MOST: usize = 200_000;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `GET /api/statistics/{part}?from&to[&kind|&recorder|&camera]`: one tab of the page.
pub(super) async fn read(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(part): Path<String>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&who, "statistics", 120)?;
    let now = now();
    let ask = Ask::parse(&part, &q, now).map_err(bad)?;
    let stats = app.statistics.clone();
    let read = tokio::task::spawn_blocking(move || stats.answer(&ask, now)).await.map_err(|e| unread(&e))?;
    let mut out = read.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    with_used_space(&mut out, &app.sysstatus.used_space());
    Ok(Json(out))
}

/// Gives each camera of the table the room its recordings take now (`used`, bytes; null while it is not known).
/// It is of this moment, not of the range, so it is not kept with the statistics.
fn with_used_space(out: &mut Value, used: &HashMap<String, u64>) {
    for row in out.get_mut("cameras").and_then(Value::as_array_mut).into_iter().flatten() {
        row["used"] = json!(row["id"].as_str().and_then(|id| used.get(id)));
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
    fn a_camera_of_the_table_has_the_room_its_recordings_take_or_null() {
        let used = HashMap::from([("a".to_string(), 1_234_567_890), ("b".to_string(), 0)]);
        let mut out = json!({ "cameras": [{ "id": "a" }, { "id": "b" }, { "id": "c" }] });
        with_used_space(&mut out, &used);
        assert_eq!(out, json!({ "cameras": [{ "id": "a", "used": 1_234_567_890 }, { "id": "b", "used": 0 }, { "id": "c", "used": null }] }));
        // The curves of one camera and the other tabs have no table.
        let mut one = json!({ "chosen": { "id": "a" } });
        with_used_space(&mut one, &used);
        assert_eq!(one, json!({ "chosen": { "id": "a" } }));
    }
}
