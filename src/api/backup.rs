//! The routes of System › OpenXClient › Backup, all under `settings` and so for administrators only. What a backup
//! is and how it is restored is in `backup.rs`. No password goes into the log, Activity or an answer.

use std::collections::HashMap;
use std::path::{Path as FilePath, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncReadExt;
use zeroize::Zeroizing;

use super::localtiles::{receive, Broke};
use super::{bad, conflict, fail, kept, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, R};
use crate::backup::{self, file, Auto, Last, Waiting, Wanted};
use crate::export::{free_space, size_text};

/// The address of the upload, whose body the guard does not read into memory (`to_the_end`).
pub const UPLOAD: &str = "/api/settings/backup/upload";
const EXTENSION: &str = ".oxcbackup";
const CHANGES_A_MINUTE: u32 = 20;
const PASSWORD_AT_LEAST: usize = 12;
const PASSWORD_AT_MOST: usize = 1024;
/// With the largest map file, and room to spare.
const UPLOAD_AT_MOST: u64 = 2 << 40;
const UPLOAD_WITHIN: Duration = Duration::from_secs(12 * 3600);
const MADE_FOR: Duration = Duration::from_secs(600);

const MADE: &str = "Backup made";
const DOWNLOADED: &str = "Backup downloaded";
const SETTINGS: &str = "Backup settings changed";
const DELETED: &str = "Backup deleted";
const BEGUN: &str = "Restore begun";
const BUSY: &str = "Another backup or check is running. Wait until it is done.";
const WAITING: &str = "A restore waits for the service to start again.";

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The backup could not be worked on."))?
}

fn password_fits(password: &str) -> Result<(), ApiError> {
    let length = password.chars().count();
    if length < PASSWORD_AT_LEAST {
        return Err(bad(format!("The password of a backup has at least {PASSWORD_AT_LEAST} characters.")));
    }
    if length > PASSWORD_AT_MOST {
        return Err(bad(format!("The password of a backup has at most {PASSWORD_AT_MOST} characters.")));
    }
    Ok(())
}

fn size_of(path: &FilePath) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// What every route that changes something answers, and `GET`.
async fn answer(app: App) -> R {
    blocking(move || {
        let data = app.backups.data.clone();
        let auto = Auto::read(&app.store);
        let folder = backup::folder_of(&data, &auto.folder);
        let folder_error = match (&folder, auto.on) {
            (_, false) => None,
            (Ok(folder), true) => crate::report::writable(folder).err(),
            (Err(said), true) => Some(said.clone()),
        };
        let files = folder.map(|f| backup::list(&f)).unwrap_or_default();
        let last = Last::read(&app.store).map(|l| json!({ "at": l.at, "ok": l.ok, "said": l.said }));
        let time = if auto.time.is_empty() { "02:00" } else { &auto.time };
        let sizes = json!({ "tiles": size_of(&data.join("tiles").join(file::MAP)) });
        let auto = json!({ "on": auto.on, "time": time, "folder": auto.folder, "passwordSet": !auto.password.is_empty() });
        let state = app.backups.state();
        let job = state.job.as_ref().map(|(what, p)| json!({ "what": what, "done": p.done.load(Ordering::Relaxed), "total": p.total.load(Ordering::Relaxed) }));
        let ready = state.made.as_ref().filter(|m| m.at.elapsed() < MADE_FOR).map(|m| json!({ "id": m.id, "name": m.name, "size": m.size, "missing": m.missing }));
        let told = json!({
            "service": std::env::args().any(|a| a == "--service"),
            "sizes": sizes,
            "auto": auto,
            "defaultFolder": backup::default_folder(&data).to_string_lossy(),
            "last": last,
            "folderError": folder_error,
            "files": files,
            "job": job,
            "ready": ready,
            "failed": state.failed.as_ref().map(|(what, said)| json!({ "what": what, "said": said })),
            "restored": state.restored.as_ref().map(|(ok, said)| json!({ "ok": ok, "said": said })),
            "staged": state.staged.as_ref().map(|s| &s.0),
        });
        Ok(Json(told))
    })
    .await
}

/// `GET /api/settings/backup`.
pub async fn get(State(app): State<App>) -> R {
    answer(app).await
}

#[derive(Deserialize)]
pub struct Change {
    on: bool,
    time: String,
    folder: String,
    password: Option<String>,
}

/// `PUT /api/settings/backup`: the automatic backup.
pub async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Change>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    let password = asked.password.map(Zeroizing::new).filter(|p| !p.is_empty());
    let (on, time, folder) = (asked.on, asked.time, asked.folder.trim().to_string());
    let to = app.clone();
    blocking(move || {
        let app = to;
        let refused = |e: ApiError| {
            note_refused(&app, &who, SETTINGS, "automatic backup", &e);
            e
        };
        if chrono::NaiveTime::parse_from_str(&time, "%H:%M").is_err() {
            return Err(refused(bad("The time is written like 02:00.")));
        }
        if folder.chars().count() > 260 {
            return Err(refused(bad("The path of the folder has at most 260 characters.")));
        }
        if let Some(password) = &password {
            password_fits(password).map_err(refused)?;
        }
        if on || !folder.is_empty() {
            let path = backup::folder_of(&app.backups.data, &folder).map_err(|said| refused(bad(said)))?;
            crate::report::writable(&path).map_err(|said| refused(bad(said)))?;
        }
        let _editing = app.store.editing();
        let mut auto = Auto::read(&app.store);
        let mut said = vec![];
        if auto.on != on {
            said.push(format!("on: {} -> {}", if auto.on { "on" } else { "off" }, if on { "on" } else { "off" }));
        }
        if auto.time != time {
            said.push(format!("time: {time}"));
        }
        if auto.folder != folder {
            said.push(format!("folder: {}", if folder.is_empty() { "the data folder" } else { &folder }));
        }
        (auto.on, auto.time, auto.folder) = (on, time, folder);
        if let Some(password) = &password {
            auto.set_password(password).map_err(|said| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, said)))?;
            said.push("password set".to_string());
        }
        if on && auto.password.is_empty() {
            return Err(refused(bad("Set a password for the automatic backup first.")));
        }
        if !said.is_empty() {
            let written = kept(app.store.try_set_setting("backup", &serde_json::to_string(&auto).unwrap_or_default()));
            note(&app, &who, SETTINGS, &said.join(", "), &written);
            written?;
        }
        Ok(())
    })
    .await?;
    answer(app).await
}

#[derive(Deserialize)]
pub struct Make {
    password: String,
    #[serde(default)]
    tiles: bool,
}

/// `POST /api/settings/backup/make`: begins a backup, which is fetched with `made/{id}` when it is there.
pub async fn make(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Make>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    let password = Zeroizing::new(asked.password);
    let refused = |e: ApiError| {
        note_refused(&app, &who, MADE, "by hand", &e);
        e
    };
    password_fits(&password).map_err(refused)?;
    let busy = app.backups.begin(Some("backup")).ok_or_else(|| refused(conflict(BUSY)))?;
    {
        let mut state = app.backups.state();
        state.failed = None;
        if let Some(earlier) = state.made.take() {
            let _ = std::fs::remove_file(earlier.path); // else it goes at the next start
        }
    }
    let tiles = asked.tiles;
    let job = app.clone();
    crate::log::spawn(async move {
        let wanted = Wanted { password, tiles, by: who.clone(), site: backup::site(&job).await };
        let (of, progress) = (job.clone(), busy.progress.clone());
        let done = tokio::task::spawn_blocking(move || -> Result<(String, PathBuf, backup::Made), String> {
            of.points.persist();
            let name = format!("OpenXClient-{}{EXTENSION}", Local::now().format("%Y%m%d-%H%M%S"));
            let folder = of.backups.work_folder();
            std::fs::create_dir_all(&folder).map_err(|e| format!("The service cannot create {}: {e}", folder.display()))?;
            let path = folder.join(&name);
            let made = backup::make(&of.store, &of.backups.data, &wanted, of.backups.iterations, &path, &progress)?;
            Ok((name, path, made))
        })
        .await
        .unwrap_or_else(|_| Err("The backup stopped unexpectedly. The log says more.".to_string()));
        match done {
            Ok((name, path, made)) => {
                if made.missing > 0 {
                    job.store.audit(&who, MADE, &backup::missing_said(made.missing), false);
                }
                crate::info!("backup made size={} secrets_missing={}", made.size, made.missing);
                job.backups.state().made = Some(Waiting { id: uuid::Uuid::new_v4().to_string(), name, path, size: made.size, missing: made.missing, at: Instant::now() });
            }
            Err(said) => {
                note_refused(&job, &who, MADE, "by hand", &said);
                job.backups.state().failed = Some(("backup", said));
            }
        }
        drop(busy); // only now: a page never sees neither the job nor its end
    });
    answer(app).await
}

/// The file, piece by piece, as an attachment.
async fn send(app: &App, who: &str, path: PathBuf, name: String) -> Result<Response, ApiError> {
    let gone = || not_found("This backup");
    let file = tokio::fs::File::open(&path).await.map_err(|_| gone())?;
    let length = file.metadata().await.map_err(|_| gone())?.len();
    app.store.audit(who, DOWNLOADED, &format!("{name}, {}", size_text(length)), true);
    let pieces = futures::stream::unfold(Some(file), |file| async move {
        let mut file = file?;
        let mut piece = vec![0u8; 256 * 1024];
        match file.read(&mut piece).await {
            Ok(0) => None,
            Ok(n) => {
                piece.truncate(n);
                Some((Ok::<_, std::io::Error>(bytes::Bytes::from(piece)), Some(file)))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    // Our own name, or one out of the list that begins and ends as ours do; what could end the header is left out.
    let shown: String = name.chars().filter(|c| c.is_ascii_graphic() && *c != '"' && *c != '\\').collect();
    let headers = [(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, length.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{shown}\""))];
    Ok((headers, Body::from_stream(pieces)).into_response())
}

/// `GET /api/settings/backup/made/{id}`: a backup made by hand, for ten minutes.
pub async fn made(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let found = app.backups.state().made.as_ref().filter(|m| m.id == id && m.at.elapsed() < MADE_FOR).map(|m| (m.path.clone(), m.name.clone()));
    let (path, name) = found.ok_or_else(|| not_found("This backup"))?;
    send(&app, &who, path, name).await
}

/// The path of a file of the list of automatic backups, as the service reads it now.
async fn listed(app: &App, name: String) -> Result<(PathBuf, String), ApiError> {
    let app = app.clone();
    blocking(move || {
        let folder = backup::folder_of(&app.backups.data, &Auto::read(&app.store).folder).map_err(bad)?;
        let found = backup::list(&folder).into_iter().find(|f| f.name == name).ok_or_else(|| not_found("This backup"))?;
        Ok((folder.join(&found.name), found.name))
    })
    .await
}

/// `GET /api/settings/backup/files/{name}`.
pub async fn file(State(app): State<App>, Extension(Who(who)): Extension<Who>, Path(name): Path<String>) -> Result<Response, ApiError> {
    let (path, name) = listed(&app, name).await?;
    send(&app, &who, path, name).await
}

/// `DELETE /api/settings/backup/files/{name}`.
pub async fn delete_file(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(name): Path<String>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    let (path, name) = listed(&app, name).await?;
    let done = tokio::fs::remove_file(&path).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be deleted: {e}")));
    note(&app, &who, DELETED, &name, &done);
    done?;
    answer(app).await
}

fn restore_waits(app: &App) -> bool {
    app.restart.asked.load(Ordering::SeqCst) || backup::waiting(&app.backups.data)
}

/// Removes the part of an upload that did not end, however it ends.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0); // renamed already when it was taken
    }
}

/// `PUT /api/settings/backup/upload?name=<file name>`: the body is the file, streamed to disk.
pub async fn upload(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Body) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    // Shown and nothing else.
    let name: String = q.get("name").map(|n| n.chars().filter(|c| !c.is_control()).take(100).collect()).unwrap_or_default();
    let name = if name.is_empty() { "uploaded file".to_string() } else { name };
    let refused = |e: ApiError| {
        note_refused(&app, &who, BEGUN, &name, &e);
        e
    };
    if restore_waits(&app) {
        return Err(refused(conflict(WAITING)));
    }
    let busy = app.backups.begin(None).ok_or_else(|| refused(conflict(BUSY)))?;
    app.backups.forget(); // a new file takes the place of the earlier one and what was made of it
    let to = app.backups.upload_path();
    let part = Part(PathBuf::from(format!("{}.part", to.display())));
    if let Some(folder) = to.parent() {
        tokio::fs::create_dir_all(folder).await.map_err(|e| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The service cannot create {}: {e}", folder.display()))))?;
    }
    let reserve = crate::export::Limits::default().free_bytes;
    let room = free_space(&app.backups.data).map_or(u64::MAX, |free| free.saturating_sub(reserve));
    let no_room = || conflict(format!("The disk of the service has not enough room for this file: {} stay free.", size_text(reserve)));
    let said = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    if said > room {
        return Err(refused(no_room()));
    }
    let got = tokio::time::timeout(UPLOAD_WITHIN, receive(body, &part.0, UPLOAD_AT_MOST, room)).await.unwrap_or(Err(Broke::Silent));
    if let Err(why) = got {
        return Err(refused(match why {
            Broke::TooLarge => fail(StatusCode::PAYLOAD_TOO_LARGE, "The file is too large for a backup."),
            Broke::NoRoom => no_room(),
            Broke::Cut => bad("The upload did not arrive complete."),
            Broke::Silent => fail(StatusCode::REQUEST_TIMEOUT, "The upload did not arrive in time."),
            Broke::Stopping => fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping. Upload the file again after it has started."),
            Broke::Disk(e) if e.kind() == std::io::ErrorKind::StorageFull => no_room(),
            Broke::Disk(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be written: {e}")),
        }));
    }
    let mut magic = [0u8; file::MAGIC.len()];
    let begins = match tokio::fs::File::open(&part.0).await {
        Ok(mut from) => from.read_exact(&mut magic).await.is_ok() && magic == *file::MAGIC,
        Err(_) => false,
    };
    if !begins {
        return Err(refused(bad("This is not a backup of OpenXClient.")));
    }
    tokio::fs::rename(&part.0, &to).await.map_err(|e| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be put in place: {e}"))))?;
    app.backups.state().upload = Some((name.clone(), Instant::now()));
    drop(busy);
    answer(app).await
}

#[derive(Deserialize)]
pub struct Check {
    /// A file of the automatic backups; none: the uploaded one.
    #[serde(default)]
    file: Option<String>,
    /// Empty: the one of the automatic backup.
    #[serde(default)]
    password: String,
}

/// `POST /api/settings/backup/check`: reads the whole file and leaves it ready to be restored.
pub async fn check(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Check>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    let refused = |e: ApiError| {
        note_refused(&app, &who, BEGUN, "backup", &e);
        e
    };
    if restore_waits(&app) {
        return Err(refused(conflict(WAITING)));
    }
    let password = Zeroizing::new(asked.password);
    let password = if password.is_empty() {
        Auto::read(&app.store).plain_password().ok_or_else(|| refused(bad("Give the password of the backup.")))?
    } else if password.chars().count() > PASSWORD_AT_MOST {
        return Err(refused(bad(file::WRONG)));
    } else {
        password
    };
    let (source, name) = match asked.file {
        Some(name) => listed(&app, name).await.map_err(refused)?,
        None => {
            let name = app.backups.state().upload.as_ref().map(|u| u.0.clone()).ok_or_else(|| refused(not_found("The uploaded file")))?;
            (app.backups.upload_path(), name)
        }
    };
    let busy = app.backups.begin(Some("check")).ok_or_else(|| refused(conflict(BUSY)))?;
    {
        let mut state = app.backups.state();
        (state.failed, state.staged) = (None, None);
    }
    let job = app.clone();
    crate::log::spawn(async move {
        let (of, progress, shown) = (job.clone(), busy.progress.clone(), name.clone());
        let here = backup::site(&job).await;
        let done = tokio::task::spawn_blocking(move || backup::check(&of.store, &of.backups.data, &source, &shown, &password, here.as_ref(), &progress))
            .await
            .unwrap_or_else(|_| Err("The check stopped unexpectedly. The log says more.".to_string()));
        match done {
            Ok(staged) => job.backups.state().staged = Some((staged, Instant::now())),
            Err(said) => {
                note_refused(&job, &who, BEGUN, &name, &said);
                job.backups.state().failed = Some(("check", said));
            }
        }
        drop(busy);
    });
    answer(app).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Restore {
    /// Of the summary the administrator saw.
    id: String,
    #[serde(default)]
    switch_on: bool,
}

/// `POST /api/settings/backup/restore`: the checked backup is put in place at the next start, which is asked for.
pub async fn restore(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Restore>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    let refused = |e: ApiError| {
        note_refused(&app, &who, BEGUN, "backup", &e);
        e
    };
    if restore_waits(&app) {
        return Err(refused(conflict(WAITING)));
    }
    let _busy = app.backups.begin(None).ok_or_else(|| refused(conflict(BUSY)))?;
    let staged = app.backups.state().staged.as_ref().map(|s| s.0.clone()).ok_or_else(|| refused(conflict("Choose a backup and check it first.")))?;
    if staged.id != asked.id {
        return Err(refused(conflict("Another backup was checked meanwhile. Look at what is in it first.")));
    }
    let detail = format!("{}, made {}", staged.name, staged.created);
    let (data, by, switch_on) = (app.backups.data.clone(), who.clone(), asked.switch_on);
    let done = blocking(move || backup::confirm(&data, &staged, switch_on, &by).map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))).await;
    note(&app, &who, BEGUN, &detail, &done);
    done?;
    {
        let mut state = app.backups.state();
        (state.staged, state.upload) = (None, None);
    }
    app.restart.asked.store(true, Ordering::SeqCst);
    let ending = app.clone();
    crate::log::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await; // the answer goes out first
        ending.restart.now.notify_one();
    });
    Ok(Json(json!({ "restart": true })))
}

/// `DELETE /api/settings/backup/restore`: the upload and what was checked are forgotten.
pub async fn forget(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "backup changes", CHANGES_A_MINUTE)?;
    if restore_waits(&app) {
        return Err(conflict(WAITING));
    }
    {
        let _busy = app.backups.begin(None).ok_or_else(|| conflict(BUSY))?;
        app.backups.forget();
    }
    answer(app).await
}
