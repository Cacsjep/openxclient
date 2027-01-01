//! The page Data storage, for administrators (`admin_only`: "xrules"): which data points keep their values over
//! time and how, and the limits of the store. What is written is `crate::datastore`. Also the reading of the
//! history, which a dashboard asks too (`dashboards::seen_history`).

use super::*;
use crate::models::cut;
use crate::points::PointKind;
use crate::datastore::{default_every, tidy, valid_every, Settings, Stored, DAYS_MOST, DEFAULT_DAYS, DEFAULT_MB, EVERY_CHOICES, FINE_FOR, MB_LEAST, MB_MOST, READ_AT_MOST, STORED_AT_MOST, TRACK_DEFAULT, TRACK_LEAST, TRACK_MOST, TRACK_STRETCH, VALUES_DEFAULT, VALUES_LEAST, VALUES_MOST};

const CHANGES_A_MINUTE: u32 = 30;
/// What `not_too_often` counts them as.
const CHANGES: &str = "data storage changes";
const CHANGED: &str = "Data storage changed";
const NO_ENTRY: &str = "This entry of the data storage";
/// What `not_too_often` counts a reading of the history as, here and on a dashboard.
pub(super) const HISTORY: &str = "data point history";
/// The longest stretch the overlays are read over, in seconds.
const STRETCH_AT_MOST: i64 = 6 * 3600;
const YEAR_2000: i64 = 946_684_800;

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(|e| {
        crate::error!("the data storage could not be worked on {}", crate::log::kv("said", &e.to_string()));
        fail(StatusCode::INTERNAL_SERVER_ERROR, "The data storage could not be worked on. The log of the service says why.")
    })
}

fn read(app: &AppState) -> Result<Settings, ApiError> {
    Settings::read(&app.store).map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))
}

/// The setting as it is to be changed, refused when it is not the one the page read. Called with `store.editing()` held.
fn changing(app: &AppState, rev: u64) -> Result<Settings, ApiError> {
    let settings = read(app)?;
    if settings.rev != rev {
        return Err(conflict(format!("The data storage was changed by somebody else meanwhile. {OPEN_AGAIN}")));
    }
    Ok(settings)
}

/// "on change", "every 5 seconds", "every minute": how a point is stored, for Activity.
fn every_words(every: u32) -> String {
    match every {
        0 => "on change".to_string(),
        1 => "every second".to_string(),
        60 => "every minute".to_string(),
        3600 => "every hour".to_string(),
        s if s < 60 => format!("every {s} seconds"),
        s => format!("every {} minutes", s / 60),
    }
}

fn shown(app: &AppState, id: Uuid) -> String {
    app.points.get(id).map_or_else(|| id.to_string(), |p| p.shown)
}

fn state_now(app: &AppState) -> Result<Value, ApiError> {
    let settings = read(app)?;
    let (bytes, since) = app.datastore.file.usage();
    let sizes = app.datastore.sizes();
    let points: Vec<Value> = app
        .points
        .list()
        .into_iter()
        .filter_map(|p| {
            let row = settings.points.iter().find(|r| r.id == p.id)?;
            let size = sizes.get(&p.id);
            Some(json!({ "id": p.id, "name": p.shown, "kind": p.kind, "unit": p.unit, "every": row.every, "values": size.map(|s| s.0), "oldest": size.and_then(|s| s.1).map(|t| t.saturating_mul(1000)) }))
        })
        .collect();
    Ok(json!({
        "rev": settings.rev, "maxMb": settings.max_mb, "days": settings.days,
        "mbLeast": MB_LEAST, "mbMost": MB_MOST, "daysMost": DAYS_MOST, "defaultMb": DEFAULT_MB, "defaultDays": DEFAULT_DAYS,
        "most": STORED_AT_MOST, "choices": EVERY_CHOICES,
        "bytes": bytes, "since": since.map(|t| t.saturating_mul(1000)), "points": points,
    }))
}

/// What the page shows, read away from the request workers (the size is asked of the file).
async fn answer(app: &App) -> R {
    let app = app.clone();
    blocking(move || state_now(&app)).await?.map(Json)
}

/// `GET /api/xrules/storage`: the limits, how full the store is and the stored data points.
pub(super) async fn list(State(app): State<App>) -> R {
    answer(&app).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Limits {
    rev: u64,
    max_mb: Option<u64>,
    days: Option<u32>,
    /// Said by who was asked: a limit below what is stored deletes the oldest values.
    #[serde(default)]
    confirm: bool,
}

/// `PUT /api/xrules/storage` `{rev, maxMb, days, confirm}`: the limits, applied at once. A smaller limit that the
/// store is over deletes the oldest values for good: taken only with `confirm: true`.
pub(super) async fn put_limits(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Limits>) -> R {
    not_too_often(&who, CHANGES, CHANGES_A_MINUTE)?;
    let words = [asked.max_mb.map(|mb| format!("at most: {mb} MB")), asked.days.map(|d| format!("kept: {d} days"))].into_iter().flatten().collect::<Vec<_>>().join("; ");
    let refused = |e: ApiError| {
        note_refused(&app, &who, CHANGED, &words, &e);
        e
    };
    if let Some(mb) = asked.max_mb.filter(|mb| !(MB_LEAST..=MB_MOST).contains(mb)) {
        return Err(refused(bad(format!("The data storage may take from {MB_LEAST} MB to {} GB, not {mb} MB.", MB_MOST / 1024))));
    }
    if let Some(days) = asked.days.filter(|d| !(1..=DAYS_MOST).contains(d)) {
        return Err(refused(bad(format!("The data storage keeps values from 1 to {DAYS_MOST} days, not {days}."))));
    }
    if !asked.confirm {
        let was = read(&app)?;
        // Only a limit that gets smaller: the one there is takes what it takes by itself.
        let (mb, days) = (asked.max_mb.filter(|mb| *mb < was.max_mb), asked.days.filter(|d| *d < was.days));
        if mb.is_some() || days.is_some() {
            let held = app.clone();
            let (used, since) = blocking(move || held.datastore.file.usage()).await?;
            if let Some(mb) = mb.filter(|mb| used > mb.saturating_mul(1048576)) {
                return Err(refused(bad(format!("The data storage takes {} MB at this moment: at most {mb} MB deletes the oldest values for good, and that was not confirmed. Nothing was changed.", used.div_ceil(1048576)))));
            }
            let now = chrono::Utc::now().timestamp();
            if let Some((days, since)) = days.zip(since).filter(|(days, since)| *since < now - i64::from(*days) * 86400) {
                let reaches = now.saturating_sub(since).max(0).unsigned_abs().div_ceil(86400);
                return Err(refused(bad(format!("The data storage reaches back {reaches} days: keeping {days} days deletes the older values for good, and that was not confirmed. Nothing was changed."))));
            }
        }
    }
    let (said, written) = {
        let _editing = app.store.editing();
        let was = changing(&app, asked.rev).map_err(refused)?;
        let mut now = was.clone();
        (now.max_mb, now.days) = (asked.max_mb.unwrap_or(was.max_mb), asked.days.unwrap_or(was.days));
        let mut said = vec![];
        if now.max_mb != was.max_mb {
            said.push(format!("at most: {} MB -> {} MB", was.max_mb, now.max_mb));
        }
        if now.days != was.days {
            said.push(format!("kept: {} days -> {} days", was.days, now.days));
        }
        now.rev = was.rev.saturating_add(1);
        let written = if said.is_empty() { Ok(()) } else { kept(now.write(&app.store)) };
        (said, written)
    };
    if !said.is_empty() {
        note(&app, &who, CHANGED, &said.join("; "), &written);
        written?;
        let held = app.clone();
        blocking(move || tidy(&held)).await?;
    }
    answer(&app).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Adding {
    rev: u64,
    ids: Vec<Uuid>,
}

/// `POST /api/xrules/storage/points` `{rev, ids}`: stores these data points too, each as its kind is by default;
/// all or none. One that is stored already stays as it is.
pub(super) async fn add(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(asked): Json<Adding>) -> R {
    not_too_often(&who, CHANGES, CHANGES_A_MINUTE)?;
    let refused = |e: ApiError| {
        note_refused(&app, &who, CHANGED, &format!("add {} data points", asked.ids.len()), &e);
        e
    };
    let too_many = || bad(format!("At most {STORED_AT_MOST} data points are stored. Nothing was added."));
    if asked.ids.len() > STORED_AT_MOST {
        return Err(refused(too_many()));
    }
    {
        let _editing = app.store.editing();
        let mut settings = changing(&app, asked.rev).map_err(refused)?;
        let mut added = vec![];
        for id in &asked.ids {
            if settings.points.iter().any(|p| p.id == *id) {
                continue;
            }
            let Some(p) = app.points.get(*id) else { return Err(refused(bad("One of the chosen data points is gone. Nothing was added."))) };
            let every = default_every(p.kind);
            settings.points.push(Stored { id: *id, every });
            added.push(format!("{} ({})", p.shown, every_words(every)));
        }
        if settings.points.len() > STORED_AT_MOST {
            return Err(refused(too_many()));
        }
        if !added.is_empty() {
            settings.rev = settings.rev.saturating_add(1);
            let written = kept(settings.write(&app.store));
            note(&app, &who, CHANGED, &format!("added: {}", cut(&added.join(", "), 600)), &written);
            written?;
        }
    }
    answer(&app).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Keep {
    rev: u64,
    every: u32,
}

/// `PUT /api/xrules/storage/points/{id}` `{rev, every}`: how one point is stored.
pub(super) async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>, Json(asked): Json<Keep>) -> R {
    not_too_often(&who, CHANGES, CHANGES_A_MINUTE)?;
    let name = shown(&app, id);
    let refused = |e: ApiError| {
        note_refused(&app, &who, CHANGED, &name, &e);
        e
    };
    // A switch and a text are written at every change, whatever is asked (`Writer::tick`).
    let every = if app.points.get(id).is_some_and(|p| matches!(p.kind, PointKind::Switch | PointKind::Text)) { 0 } else { asked.every };
    if !valid_every(every) {
        return Err(refused(bad("A data point is stored on change, every 1, 5, 10 or 30 seconds, every 1, 5 or 15 minutes, or every hour.")));
    }
    {
        let _editing = app.store.editing();
        let mut settings = changing(&app, asked.rev).map_err(refused)?;
        let Some(row) = settings.points.iter_mut().find(|p| p.id == id) else { return Err(refused(not_found(NO_ENTRY))) };
        let was = std::mem::replace(&mut row.every, every);
        if was != every {
            settings.rev = settings.rev.saturating_add(1);
            let written = kept(settings.write(&app.store));
            note(&app, &who, CHANGED, &format!("{name}: keep: {} -> {}", every_words(was), every_words(every)), &written);
            written?;
        }
    }
    answer(&app).await
}

/// `DELETE /api/xrules/storage/points/{id}?rev=&history=keep|delete`: the point is not stored any more. What was
/// stored is deleted at once, or stays until the limits remove it.
pub(super) async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<Uuid>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&who, CHANGES, CHANGES_A_MINUTE)?;
    let name = shown(&app, id);
    let refused = |e: ApiError| {
        note_refused(&app, &who, CHANGED, &name, &e);
        e
    };
    let Some(rev) = q.get("rev").and_then(|v| v.parse::<u64>().ok()) else { return Err(refused(bad("A change names what it was made from (rev). Open it again and make the change there."))) };
    let delete = match q.get("history").map(String::as_str) {
        Some("delete") => true,
        Some("keep") => false,
        _ => return Err(refused(bad("Say whether the history is kept or deleted."))),
    };
    let detail = format!("{name}: no longer stored, history {}", if delete { "deleted" } else { "kept" });
    let written = {
        let _editing = app.store.editing();
        let mut settings = changing(&app, rev).map_err(refused)?;
        let before = settings.points.len();
        settings.points.retain(|p| p.id != id);
        if settings.points.len() == before {
            return Err(refused(not_found(NO_ENTRY)));
        }
        settings.rev = settings.rev.saturating_add(1);
        kept(settings.write(&app.store))
    };
    let done = match written {
        Ok(()) if delete => {
            let held = app.clone();
            blocking(move || held.datastore.forget(id)).await.and_then(kept)
        }
        Ok(()) => {
            app.datastore.uncount(id);
            Ok(())
        }
        failed => failed,
    };
    note(&app, &who, CHANGED, &detail, &done);
    done?;
    answer(&app).await
}

/// What a reading of the history asks: times in seconds.
pub(super) struct Wanted {
    pub(super) ids: Vec<Uuid>,
    from: i64,
    to: i64,
    most: usize,
    now: i64,
}

/// `ids=<id,id>&from=<ms>&to=<ms>&points=<n>`; without a range the day before now.
pub(super) fn wanted(q: &HashMap<String, String>, now: i64) -> Result<Wanted, String> {
    let mut ids: Vec<Uuid> = vec![];
    for one in q.get("ids").map_or("", String::as_str).split(',').filter(|s| !s.is_empty()) {
        let id = Uuid::parse_str(one).map_err(|_| "A data point is named by its id.")?;
        if !ids.contains(&id) {
            if ids.len() >= READ_AT_MOST {
                return Err(format!("At most {READ_AT_MOST} data points are read at a time."));
            }
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err("Say which data points are read.".into());
    }
    let (from, to) = range(q, now)?;
    let most = match q.get("points") {
        None => VALUES_DEFAULT,
        Some(v) => v.parse::<usize>().ok().filter(|n| (VALUES_LEAST..=VALUES_MOST).contains(n)).ok_or_else(|| format!("A chart reads {VALUES_LEAST} to {VALUES_MOST} values of each data point."))?,
    };
    Ok(Wanted { ids, from, to, most, now })
}

/// `from=<ms>&to=<ms>` in seconds; without them the day before now.
fn range(q: &HashMap<String, String>, now: i64) -> Result<(i64, i64), String> {
    let moment = |key: &str| q.get(key).map(|v| v.parse::<i64>().map(|ms| ms.div_euclid(1000)).map_err(|_| "The range is not one a chart can show: its moments are no numbers.".to_string())).transpose();
    let to = moment("to")?.unwrap_or(now);
    let from = moment("from")?.unwrap_or(to.saturating_sub(86400));
    // In this order: what passes the first three is small enough to take one from the other.
    if from >= to || from < YEAR_2000 || to > now + 60 || to - from > i64::from(DAYS_MOST) * 86400 {
        return Err(format!("The range is not one a chart can show: at most {DAYS_MOST} days, its end after its beginning and not in the future."));
    }
    Ok((from, to))
}

/// A stretch of the Archive, for the overlays: a value for every second of it, as far as one reading has them.
/// Who asks adds the data points.
pub(super) fn stretch(q: &HashMap<String, String>, now: i64) -> Result<Wanted, String> {
    let (from, to) = range(q, now)?;
    if to - from > STRETCH_AT_MOST {
        return Err(format!("The overlays are read over at most {} hours at a time.", STRETCH_AT_MOST / 3600));
    }
    let most = usize::try_from(to - from).unwrap_or(VALUES_MOST).min(VALUES_MOST);
    Ok(Wanted { ids: vec![], from, to, most, now })
}

/// `from=<ms>&to=<ms>&points=<n>` of the tracks of positions, over what raw values are kept. Who asks adds the data
/// points.
pub(super) fn trail(q: &HashMap<String, String>, now: i64) -> Result<Wanted, String> {
    let (from, to) = range(q, now)?;
    if to - from > TRACK_STRETCH {
        return Err(format!("The track of a position is read over at most {} hours at a time.", TRACK_STRETCH / 3600));
    }
    // A minute for the clock of who asks.
    if from < now - FINE_FOR - 60 {
        return Err(format!("The track of a position is kept for {} days: choose a later beginning.", FINE_FOR / 86400));
    }
    let most = match q.get("points") {
        None => TRACK_DEFAULT,
        Some(v) => v.parse::<usize>().ok().filter(|n| (TRACK_LEAST..=TRACK_MOST).contains(n)).ok_or_else(|| format!("A track has {TRACK_LEAST} to {TRACK_MOST} positions of each data point."))?,
    };
    Ok(Wanted { ids: vec![], from, to, most, now })
}

/// The tracks as asked, read away from the request workers.
pub(super) async fn tracks_of(app: &App, w: Wanted) -> R {
    let app = app.clone();
    read_away(move || crate::datastore::tracks(&app, &w.ids, w.from, w.to, w.most, w.now)).await
}

/// `at=<ms>` in seconds.
pub(super) fn moment_at(at: &str, now: i64) -> Result<i64, String> {
    at.parse::<i64>()
        .ok()
        .map(|ms| ms.div_euclid(1000))
        .filter(|t| (YEAR_2000..=now + 60).contains(t))
        .ok_or_else(|| "The moment is not one that can be shown: a number, not before the year 2000 and not in the future.".to_string())
}

/// The history as asked, read away from the request workers; more points than one reading takes are read in pieces,
/// whose frame is the same.
pub(super) async fn history_of(app: &App, w: Wanted) -> R {
    let app = app.clone();
    read_away(move || {
        let read = |ids: &[Uuid]| crate::datastore::read(&app, ids, w.from, w.to, w.most, w.now);
        let (first, rest) = w.ids.split_at(w.ids.len().min(READ_AT_MOST));
        let mut all = read(first)?;
        for piece in rest.chunks(READ_AT_MOST) {
            let mut more = read(piece)?;
            if let (Some(all), Some(more)) = (all["series"].as_object_mut(), more["series"].as_object_mut()) {
                all.extend(std::mem::take(more));
            }
        }
        Ok(all)
    })
    .await
}

/// The values the data points had at a moment (seconds), read away from the request workers.
pub(super) async fn values_then(app: &App, ids: Vec<Uuid>, at: i64, now: i64) -> R {
    let app = app.clone();
    read_away(move || crate::datastore::values_at(&app, &ids, at, now)).await
}

async fn read_away(work: impl FnOnce() -> Result<Value, String> + Send + 'static) -> R {
    let read = tokio::task::spawn_blocking(work).await;
    read.map_err(|e| e.to_string()).and_then(|r| r).map(Json).map_err(|said| {
        crate::error!("the history of data points could not be read {}", crate::log::kv("said", &said));
        fail(StatusCode::INTERNAL_SERVER_ERROR, "The history of the data points could not be read. The log of the service says why.")
    })
}

/// `GET /api/xrules/storage/history`: what stored data points were over a range, for the editor of a dashboard.
pub(super) async fn history(State(app): State<App>, Extension(Who(who)): Extension<Who>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&who, HISTORY, super::points::VALUES_A_MINUTE)?;
    let asked = wanted(&q, chrono::Utc::now().timestamp()).map_err(bad)?;
    history_of(&app, asked).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_a_point_is_stored_is_said_in_words() {
        assert_eq!([0, 1, 5, 60, 300, 3600].map(every_words), ["on change", "every second", "every 5 seconds", "every minute", "every 5 minutes", "every hour"]);
    }

    #[test]
    fn a_reading_of_the_history_names_a_few_points_and_a_range_that_can_be_shown() {
        const NOW: i64 = 1_800_000_000;
        let id = Uuid::new_v4().to_string();
        let ask = |more: &[(&str, String)]| {
            let mut q: HashMap<String, String> = [("ids".to_string(), id.clone())].into();
            q.extend(more.iter().map(|(k, v)| (k.to_string(), v.clone())));
            wanted(&q, NOW).map(|w| (w.ids.len(), w.from, w.to, w.most))
        };
        assert_eq!(ask(&[]), Ok((1, NOW - 86400, NOW, 600)));
        assert_eq!(ask(&[("ids", format!("{id},{id}")), ("from", ((NOW - 60) * 1000).to_string()), ("to", ((NOW + 60) * 1000).to_string()), ("points", "50".to_string())]), Ok((1, NOW - 60, NOW + 60, 50)));
        let many = (0..9).map(|_| Uuid::new_v4().to_string()).collect::<Vec<_>>().join(",");
        for bad in [("ids", many), ("ids", "cars".to_string()), ("ids", String::new()), ("from", "x".to_string()), ("from", (NOW * 1000).to_string()), ("from", i64::MIN.to_string()), ("from", ((NOW - 3661 * 86400) * 1000).to_string()), ("to", ((NOW + 61) * 1000).to_string()), ("points", "49".to_string()), ("points", "1001".to_string())] {
            assert!(ask(std::slice::from_ref(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_track_is_read_over_a_day_at_most_and_within_what_raw_values_are_kept() {
        const NOW: i64 = 1_800_000_000;
        let ask = |from: i64, to: i64, points: Option<&str>| {
            let mut q: HashMap<String, String> = [("from".to_string(), (from * 1000).to_string()), ("to".to_string(), (to * 1000).to_string())].into();
            q.extend(points.map(|n| ("points".to_string(), n.to_string())));
            trail(&q, NOW).map(|w| (w.from, w.to, w.most))
        };
        assert_eq!(ask(NOW - 86400, NOW, None), Ok((NOW - 86400, NOW, 1000)));
        assert_eq!(ask(NOW - FINE_FOR, NOW - FINE_FOR + 60, Some("2000")), Ok((NOW - FINE_FOR, NOW - FINE_FOR + 60, 2000)));
        assert!(ask(NOW - 86401, NOW, None).is_err() && ask(NOW, NOW, None).is_err());
        assert!(ask(NOW - FINE_FOR - 61, NOW - FINE_FOR, None).is_err());
        assert!(ask(NOW - 60, NOW, Some("49")).is_err() && ask(NOW - 60, NOW, Some("2001")).is_err() && ask(NOW - 60, NOW, Some("x")).is_err());
    }

    #[test]
    fn a_stretch_of_the_overlays_is_at_most_six_hours_and_a_moment_is_a_number_not_in_the_future() {
        const NOW: i64 = 1_800_000_000;
        let ask = |from: i64, to: i64| {
            let q: HashMap<String, String> = [("from".to_string(), (from * 1000).to_string()), ("to".to_string(), (to * 1000).to_string())].into();
            stretch(&q, NOW).map(|w| (w.from, w.to, w.most))
        };
        assert_eq!(ask(NOW - 60, NOW), Ok((NOW - 60, NOW, 60)));
        assert_eq!(ask(NOW - 6 * 3600, NOW), Ok((NOW - 6 * 3600, NOW, 1000)));
        assert!(ask(NOW - 6 * 3600 - 1, NOW).is_err() && ask(NOW, NOW).is_err());
        assert_eq!(moment_at(&((NOW + 60) * 1000).to_string(), NOW), Ok(NOW + 60));
        for bad in ["", "x", "0", &((NOW + 61) * 1000).to_string()] {
            assert!(moment_at(bad, NOW).is_err(), "{bad}");
        }
    }
}
