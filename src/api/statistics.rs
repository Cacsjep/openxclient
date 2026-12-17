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
    let read = tokio::task::spawn_blocking(move || stats.answer(&ask, now)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The statistics could not be read: {e}")))?;
    read.map(Json).map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))
}

/// `GET /api/statistics/{part}/csv?from&to`: every series of the tab, a row per point.
pub(super) async fn csv(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(part): Path<String>, Query(q): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    not_too_often(&who, "statistics as CSV", 6)?;
    let now = now();
    let ask = Ask::parse(&part, &q, now).map_err(bad)?;
    let (from, to) = (ask.from, ask.to);
    let stats = app.statistics.clone();
    let read = tokio::task::spawn_blocking(move || stats.csv_rows(&ask, now)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The statistics could not be read: {e}")))?;
    let mut rows = read.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    let total = rows.len();
    rows.truncate(CSV_ROWS_AT_MOST);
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

/// `GET /api/statistics/settings`: whether statistics are kept, how large they may get, how large they are.
pub(super) async fn settings(State(app): State<App>) -> Json<Value> {
    let app2 = app.clone();
    Json(tokio::task::spawn_blocking(move || settings_now(&app2)).await.unwrap_or(Value::Null))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Asked {
    keep: Option<bool>,
    max_mb: Option<u64>,
}

/// `PUT /api/statistics/settings` `{keep, maxMb}`: a smaller size makes the file smaller at once.
pub(super) async fn put_settings(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Asked>) -> R {
    let was = Settings::read(&app.store);
    if let Some(mb) = asked.max_mb.filter(|mb| !(MB_LEAST..=MB_MOST).contains(mb)) {
        return Err(bad(format!("The statistics may take from {MB_LEAST} MB to {} GB, not {mb} MB.", MB_MOST / 1024)));
    }
    let now = Settings { keep: asked.keep.unwrap_or(was.keep), max_mb: asked.max_mb.unwrap_or(was.max_mb) };
    let mut said = vec![];
    if now.keep != was.keep {
        said.push(format!("kept: {} -> {}", if was.keep { "on" } else { "off" }, if now.keep { "on" } else { "off" }));
    }
    if now.max_mb != was.max_mb {
        said.push(format!("at most: {} MB -> {} MB", was.max_mb, now.max_mb));
    }
    if !said.is_empty() {
        kept(app.store.try_set_setting("statistics", &now.json().to_string()))?;
        app.store.audit(&who, "Statistics settings changed", &said.join("; "), true);
        if now.max_mb < was.max_mb {
            let stats = app.statistics.clone();
            let _ = tokio::task::spawn_blocking(move || stats.prune(chrono::Utc::now().timestamp(), now.max_mb.saturating_mul(1048576))).await;
        }
    }
    let app2 = app.clone();
    Ok(Json(tokio::task::spawn_blocking(move || settings_now(&app2)).await.unwrap_or(Value::Null)))
}

/// `DELETE /api/statistics`: every statistic is deleted; if they are kept, new ones begin with the next sample.
pub(super) async fn delete_all(State(app): State<App>, Extension(Who(who)): Extension<Who>) -> R {
    let stats = app.statistics.clone();
    let (bytes, done) = tokio::task::spawn_blocking(move || (stats.usage().0, stats.delete_all())).await.unwrap_or_else(|e| (0, Err(e.to_string())));
    note(&app, &who, "Statistics deleted", &format!("{} MB", bytes.div_ceil(1048576)), &done);
    done.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    let app2 = app.clone();
    Ok(Json(tokio::task::spawn_blocking(move || settings_now(&app2)).await.unwrap_or(Value::Null)))
}
