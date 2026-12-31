//! Moving a storage or an archive to another folder of its recording server, and encrypting a storage: tasks of
//! Milestone that work on the recordings themselves and may take hours. Each is sent once, after a yes to what it
//! does, and followed in the background until it ended; then it is read back, as a task that was stopped in the
//! Management Client ends like one that went well. While one runs the storage is left alone: no second one, no change, no stop.
//! The passwords of the encryption go to Milestone and nowhere else.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::Method;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use super::archives::ask_first;
use super::devadmin::{follow_paced, guid, hush, hushed, still_at_it, task_of, unknown, works_on_storage, Followed};
use super::servers::{amount, get, megabytes, one, storage_of, storage_path, text};
use super::{bad, conflict, done, gone, note, not_found, App, ApiError, Me, Who, ARCHIVE, R, RECORDER, STORAGE};
use crate::milestone::{secret_values, Milestone, MsError};
use crate::store::Store;

/// How long the answer waits for the end, and how long the task is followed. In a test long enough for a loaded
/// computer, where each thing written down has taken a second: a task that ended at once must be answered as ended.
const ANSWERED_AFTER: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 15 });
const FOLLOWED_FOR: Duration = Duration::from_secs(7 * 86_400);
const PASSWORD_AT_MOST: usize = 128;

fn pause(since: Duration) -> Duration {
    match since.as_secs() {
        0..5 => Duration::from_millis(500),
        5..60 => Duration::from_secs(2),
        _ => Duration::from_secs(15),
    }
}

/// What a task works on and what must be so when it has ended, kept with the open task: by ids, as names may change meanwhile.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Subject {
    recorder: String,
    storage: String,
    archive: Option<String>,
    /// What the page says of it meanwhile: "Being moved".
    said: String,
    /// A property of the storage or archive and its value in the end.
    then: Option<(String, String)>,
}

impl Subject {
    fn thing(&self) -> (&'static str, &str) {
        match &self.archive {
            Some(archive) => (ARCHIVE.resource, archive),
            None => (STORAGE.resource, &self.storage),
        }
    }
}

/// What is worked on, from before its task is sent until it has ended, and what somebody changes just now.
static HELD: Mutex<Vec<Holding>> = Mutex::new(Vec::new());

/// The management server, and what is done there. A change names the storage, or the recording server whose storages it is about.
struct Holding {
    server: String,
    what: Doing,
    key: u64,
}
enum Doing {
    Task(Subject),
    Change(String),
}

/// Takes its line out of `HELD` when it goes.
#[must_use]
pub(super) struct Held(u64);

impl Held {
    fn new(held: &mut Vec<Holding>, server: &str, what: Doing) -> Held {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let key = NEXT.fetch_add(1, Ordering::Relaxed);
        held.push(Holding { server: server.into(), what, key });
        Held(key)
    }

    /// Takes the storage for a task, unless one works on it or somebody changes it: looked at and taken in one go.
    fn take(store: &Store, server: &str, subject: &Subject) -> Result<Held, ApiError> {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        free(&all(store, server, &held), &subject.storage)?;
        if held.iter().any(|h| h.server == server && matches!(&h.what, Doing::Change(id) if id.eq_ignore_ascii_case(&subject.storage) || id.eq_ignore_ascii_case(&subject.recorder))) {
            return Err(conflict("This storage is being changed right now. Try again in a moment."));
        }
        Ok(Held::new(&mut held, server, Doing::Task(subject.clone())))
    }

    /// The task was sent and no answer came: it may run all the same, or never have arrived. The storage stays taken while
    /// Milestone works on any storage, and is free when its list of tasks twice names none.
    async fn settle(self, client: &Milestone) {
        let began = Instant::now();
        let mut none = 0;
        while none < 2 && began.elapsed() < UNANSWERED_KEPT {
            tokio::time::sleep(LOOKED_AGAIN).await;
            none = match client.running_tasks().await {
                Ok(tasks) if !tasks.iter().any(|t| works_on_storage(t["kind"].as_str().unwrap_or(""))) => none + 1,
                _ => 0,
            };
        }
    }
}
const UNANSWERED_KEPT: Duration = Duration::from_secs(3600);
const LOOKED_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });

impl Drop for Held {
    fn drop(&mut self) {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).retain(|h| h.key != self.0);
    }
}

fn all(store: &Store, server: &str, held: &[Holding]) -> Vec<Subject> {
    let written = store.open_tasks().into_iter().filter(|t| !t.told && !t.subject.is_empty() && t.server.eq_ignore_ascii_case(server)).filter_map(|t| serde_json::from_str(&t.subject).ok());
    let now = held.iter().filter(|h| h.server == server).filter_map(|h| match &h.what {
        Doing::Task(subject) => Some(subject.clone()),
        Doing::Change(_) => None,
    });
    now.chain(written).collect()
}

/// What is moved or encrypted now.
pub(super) fn at_work(store: &Store, server: &str) -> Vec<Subject> {
    all(store, server, &HELD.lock().unwrap_or_else(|e| e.into_inner()))
}

/// What the page says of the storage, or of its archive, while something works on it.
pub(super) fn said_of<'a>(busy: &'a [Subject], storage: &str, archive: Option<&str>) -> Option<&'a str> {
    busy.iter().find(|s| s.storage.eq_ignore_ascii_case(storage) && s.archive.as_deref().map(str::to_lowercase) == archive.map(str::to_lowercase)).map(|s| s.said.as_str())
}

fn at_it(s: &Subject) -> ApiError {
    conflict(format!("Milestone is at work on {} ({}). Wait until that has ended.", if s.archive.is_some() { "an archive of this storage" } else { "this storage" }, s.said.to_lowercase()))
}

fn free(busy: &[Subject], storage: &str) -> Result<(), ApiError> {
    busy.iter().find(|s| s.storage.eq_ignore_ascii_case(storage)).map_or(Ok(()), |s| Err(at_it(s)))
}

/// Refuses while a storage, or an archive of it, is moved or encrypted.
fn left_alone(app: &App, client: &Milestone, storage: &str) -> Result<(), ApiError> {
    free(&at_work(&app.store, client.base()), storage)
}

/// For every change of a storage or its archives: refused while a task works on it. What it gives is kept until the
/// change is through: no task begins on the storage meanwhile.
pub(super) fn changing(app: &App, client: &Milestone, storage: &str) -> Result<Held, ApiError> {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    free(&all(&app.store, client.base(), &held), storage)?;
    Ok(Held::new(&mut held, client.base(), Doing::Change(storage.into())))
}

/// The same for every storage of a recording server.
pub(super) fn changing_all(app: &App, client: &Milestone, recorder: &str) -> Result<Held, ApiError> {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = all(&app.store, client.base(), &held).iter().find(|s| s.recorder.eq_ignore_ascii_case(recorder)) {
        return Err(conflict(format!("Milestone is at work on a storage of this recording server ({}). Wait until that has ended.", s.said.to_lowercase())));
    }
    Ok(Held::new(&mut held, client.base(), Doing::Change(recorder.into())))
}

/// `GET /api/recorders/{id}/busy`: which of its storages and archives are worked on. What the page asks again and again
/// while one is: one small read at Milestone, with the user's own login.
pub async fn busy(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<String>) -> R {
    let id = guid(&id, RECORDER.this)?;
    me.client.item(RECORDER.resource, &id).await.map_err(gone(RECORDER.this))?;
    let ids: Vec<String> = at_work(&app.store, me.client.base()).into_iter().filter(|s| s.recorder.eq_ignore_ascii_case(&id)).map(|s| s.archive.unwrap_or(s.storage)).collect();
    Ok(Json(json!({ "busy": ids })))
}

/// For the timer of the tasks nobody follows any more: why one that ended like one that went well did not do what it was
/// for. An error when Milestone did not answer: then nothing is known yet.
pub(super) async fn undone(client: &Milestone, subject: &str) -> Result<Option<String>, MsError> {
    match serde_json::from_str::<Subject>(subject) {
        Ok(subject) => not_so(client, &subject).await,
        Err(_) => Ok(None),
    }
}

/// One task: what it is called, what Activity says, and what it works on.
struct Task {
    what: &'static str,
    action: &'static str,
    detail: String,
    place: String,
    task: &'static str,
    body: Value,
    subject: Subject,
}

/// As Milestone has it, whatever the case and a "\\" at the end.
fn same_value(now: &Value, then: &str) -> bool {
    now.as_str().is_some_and(|v| v.trim_end_matches('\\').eq_ignore_ascii_case(then.trim_end_matches('\\')))
}

async fn run(app: App, me: Me, who: String, t: Task) -> R {
    let held = Held::take(&app.store, me.client.base(), &t.subject)?;
    let (begin, began) = oneshot::channel();
    let (tell, told) = oneshot::channel();
    // By itself from here on: a closed browser must not give the storage back while the task is on its way.
    crate::log::spawn(async move {
        // Taken out of whatever Milestone says, the longest first: one password may be the beginning of the other.
        let secrets = secret_values(&t.body);
        let quiet = move |e: ApiError| secrets.iter().fold(e, |e, p| hushed(e, p));
        // Asked about with the service account where there is one: it may take hours, and the user signs out.
        let service = app.conn.client();
        let client = service.clone().unwrap_or_else(|| me.client.clone());
        let (resource, id) = t.subject.thing();
        let started = match me.client.call_once(Method::POST, &format!("{resource}/{id}?task={}", t.task), t.body.clone()).await {
            Ok(started) => started,
            Err(e) => {
                // `retry_in`: Milestone was known not to answer, so it was not sent.
                let unanswered = e.status.is_none_or(|status| status >= 500) && e.retry_in().is_none();
                let failed = if e.status == Some(404) { not_found("This storage") } else { quiet(hush(e, "")) };
                super::note_refused(&app, &who, t.action, &t.detail, &failed);
                if !unanswered {
                    drop(held);
                    let _ = begin.send(Err(failed)); // nobody waits any more
                } else {
                    let _ = begin.send(Err(failed));
                    held.settle(&client).await;
                }
                return;
            }
        };
        // Written down with what it works on before anything waits: after a restart the storage is still left alone.
        let followed = task_of(&started).map(|task| {
            let followed = Followed::new(task);
            app.store.task_opened(task, t.what, me.client.base(), &who, &t.place);
            app.store.task_subject(task, &serde_json::to_string(&t.subject).unwrap_or_default());
            followed
        });
        crate::info!("{} began {}", t.what, crate::log::kv("storage", &t.place));
        let _ = begin.send(Ok(()));
        let ended = follow_paced(&app.store, &client, service.as_deref(), &started, FOLLOWED_FOR, t.what, (&who, &t.place), pause).await;
        let ended = match ended {
            Ok(_) => read_back(&client, &t.subject).await,
            Err(e) => Err(quiet(e)),
        };
        app.conn.invalidate();
        // Not known after that time, or not told to this login: the timer of the left tasks tells its end ("Task ended").
        if !still_at_it(&ended) {
            note(&app, &who, t.action, &t.detail, &ended);
        }
        drop((held, followed));
        let _ = tell.send(ended); // nobody waits any more when it took long
    });
    began.await.unwrap_or_else(|_| Err(unknown("OpenXClient stopped while this was sent. Look in Management Client before trying again.".into(), "unknown")))?;
    match tokio::time::timeout(ANSWERED_AFTER, told).await {
        Ok(Ok(ended)) if !still_at_it(&ended) => {
            ended?;
            done()
        }
        _ => Ok(Json(json!({ "ok": true, "running": true }))),
    }
}

/// What is not as it was asked for, in a sentence: a task that was stopped ends as "Completed" too. An error when
/// Milestone did not answer.
async fn not_so(client: &Milestone, subject: &Subject) -> Result<Option<String>, MsError> {
    let Some((key, then)) = &subject.then else { return Ok(None) };
    let (resource, id) = subject.thing();
    match client.item(resource, id).await {
        Ok(now) if same_value(&now[key], then) => Ok(None),
        Ok(now) => Ok(Some(format!("Milestone calls the task completed, but still has “{}”. It may have been stopped. Look in Management Client.", now[key].as_str().unwrap_or("")))),
        Err(e) if e.status.is_none_or(|status| status >= 500) => Err(e),
        Err(e) => Ok(Some(format!("The task ended, and it could not be read back: {}", e.message))),
    }
}

/// `not_so`, asked again for a while when Milestone does not answer.
async fn read_back(client: &Milestone, subject: &Subject) -> Result<(), ApiError> {
    let mut tries = 0;
    loop {
        match not_so(client, subject).await {
            Ok(None) => return Ok(()),
            Ok(Some(why)) => return Err(conflict(why)),
            Err(e) if tries == READ_AGAIN => return Err(unknown(format!("The task ended, and it could not be read back: {}", e.message), "unknown")),
            Err(_) => tries += 1,
        }
        tokio::time::sleep(LOOKED_AGAIN).await;
    }
}
const READ_AGAIN: u32 = 12;

const LEAVE_IT: &str = "This can take hours. Do not stop the recording server meanwhile.";

/// How much the recordings take, in words: "its recordings (12.3 GB)".
async fn holds(client: &Milestone, resource: &str, id: &str) -> String {
    let info = get(client, format!("{resource}/{id}")).await.map(one).unwrap_or(Value::Null);
    match amount(&info["usedSpace"]) {
        Some(used) => format!("its recordings ({})", megabytes(used as u64)),
        None => "its recordings".into(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveAsked {
    disk_path: String,
    #[serde(default)]
    confirm: bool,
}

/// The new folder, when it is another one.
fn target(asked: &MoveAsked, now: &Value) -> Result<String, ApiError> {
    let path = storage_path(&asked.disk_path).map_err(bad)?;
    if same_value(&now["diskPath"], &path) {
        return Err(bad("It is in this folder already."));
    }
    Ok(path)
}

fn move_question(name: &str, holds: &str, from: &str, to: &str) -> String {
    format!("Milestone moves “{name}” with {holds} from {from} to {to}. {LEAVE_IT} OpenXClient cannot see whether there is enough room in the new folder.")
}

/// `POST /api/storages/{id}/move` with `{ diskPath, confirm }`: to another folder of the same recording server.
pub async fn move_storage(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<MoveAsked>) -> R {
    let id = guid(&id, STORAGE.this)?;
    let (storage, recorder, place) = named(&app, &me.client, &id).await?;
    let name = text(&storage, "name");
    let path = target(&asked, &storage)?;
    let from = text(&storage, "diskPath");
    if !asked.confirm {
        return Err(ask_first(move_question(&name, &holds(&me.client, "storageInformation", &id).await, &from, &path)));
    }
    run(app, me, who, Task { what: "Moving the storage", action: "Storage moved", detail: format!("{place}: {from} -> {path}"), place, task: "MoveRecordingStorage", body: json!({ "diskPath": path }), subject: Subject { recorder, storage: id, archive: None, said: "Being moved".into(), then: Some(("diskPath".into(), path)) } }).await
}

/// `POST /api/archives/{id}/move`: the same for an archive.
pub async fn move_archive(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<MoveAsked>) -> R {
    let id = guid(&id, ARCHIVE.this)?;
    let archive = me.client.item(ARCHIVE.resource, &id).await.map_err(gone(ARCHIVE.this))?;
    let parent = guid(archive["relations"]["parent"]["id"].as_str().unwrap_or(""), STORAGE.this)?;
    let (_, recorder, storage) = named(&app, &me.client, &parent).await?;
    let (name, from, path) = (text(&archive, "name"), text(&archive, "diskPath"), target(&asked, &archive)?);
    if !asked.confirm {
        return Err(ask_first(move_question(&name, &holds(&me.client, "archiveStorageInformation", &id).await, &from, &path)));
    }
    let place = format!("{storage} / {name}");
    run(app, me, who, Task { what: "Moving the archive", action: "Archive moved", detail: format!("{place}: {from} -> {path}"), place, task: "MoveArchiveStorage", body: json!({ "diskPath": path }), subject: Subject { recorder, storage: parent, archive: Some(id), said: "Being moved".into(), then: Some(("diskPath".into(), path)) } }).await
}

/// The storage, the id of its recording server, and both names for Activity; refused while something works on it.
async fn named(app: &App, client: &Milestone, id: &str) -> Result<(Value, String, String), ApiError> {
    left_alone(app, client, id)?;
    let (storage, recorder) = storage_of(client, id).await?;
    let server = client.item("recordingServers", &recorder).await?;
    let place = format!("{}: {}", text(&server, "name"), text(&storage, "name"));
    Ok((storage, recorder, place))
}

/// What is done with the encryption of a storage.
#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Encryption {
    Encrypt { method: String, password: String },
    Method { method: String, password: String },
    Password { password: String, new_password: String },
    Remove { password: String },
}

#[derive(Deserialize)]
pub struct EncryptionAsked {
    #[serde(flatten)]
    what: Encryption,
    #[serde(default)]
    confirm: bool,
}

fn method(asked: &str) -> Result<&'static str, ApiError> {
    ["Light", "Strong"].into_iter().find(|m| *m == asked).ok_or_else(|| bad("The encryption is Light or Strong."))
}

fn password(p: &str, which: &str) -> Result<(), ApiError> {
    if p.is_empty() {
        return Err(bad(format!("Type the {which}.")));
    }
    if p.chars().count() > PASSWORD_AT_MOST || p.chars().any(char::is_control) {
        return Err(bad(format!("The {which} is too long or has characters that cannot be typed.")));
    }
    Ok(())
}

/// `POST /api/storages/{id}/encryption`: `{ do: "encrypt" | "method", method, password }`,
/// `{ do: "password", password, newPassword }` or `{ do: "remove", password }`, with `confirm`.
pub async fn encryption(State(app): State<App>, Extension(me): Extension<Me>, Extension(Who(who)): Extension<Who>, Path(id): Path<String>, Json(asked): Json<EncryptionAsked>) -> R {
    let id = guid(&id, STORAGE.this)?;
    let (storage, recorder, place) = named(&app, &me.client, &id).await?;
    let name = text(&storage, "name");
    let now = text(&storage, "encryptionMethod");
    let encrypted = !matches!(now.as_str(), "" | "None");
    if matches!(asked.what, Encryption::Encrypt { .. }) == encrypted {
        return Err(conflict(format!("“{name}” is {}.", if encrypted { "encrypted already" } else { "not encrypted" })));
    }
    const CURRENT: &str = "password of the encryption";
    let holds = if asked.confirm { String::new() } else { holds(&me.client, "storageInformation", &id).await };
    let ((what, said), action, detail, task, body, then, question) = match asked.what {
        Encryption::Encrypt { method: m, password: p } => {
            let m = method(&m)?;
            password(&p, CURRENT)?;
            let question = format!("Milestone encrypts “{name}” with {holds}. {LEAVE_IT} Keep the password safe: OpenXClient does not store it and cannot show it again.");
            (("Encrypting the storage", "Being encrypted"), "Storage encrypted", format!("{place}: {m}"), "EnableEncryption", json!({ "encryptionMethod": m, "password": p }), Some(m.to_string()), question)
        }
        Encryption::Method { method: m, password: p } => {
            let m = method(&m)?;
            password(&p, CURRENT)?;
            if m == now {
                return Err(bad("It is encrypted this way already."));
            }
            (("Changing the encryption of the storage", "Being encrypted again"), "Storage encryption changed", format!("{place}: {now} -> {m}"), "ChangeEncryptionMethod", json!({ "encryptionMethod": m, "password": p }), Some(m.to_string()), format!("Milestone encrypts “{name}” with {holds} again. {LEAVE_IT}"))
        }
        Encryption::Password { password: old, new_password: new } => {
            password(&old, CURRENT)?;
            password(&new, "new password")?;
            let question = format!("Milestone changes the password of “{name}”. {LEAVE_IT} Keep the new password safe: OpenXClient does not store it and cannot show it again.");
            (("Changing the password of the encryption", "Password being changed"), "Storage encryption password changed", place.clone(), "ChangePasswordStorageEncryption", json!({ "oldPassword": old, "newPassword": new }), None, question)
        }
        Encryption::Remove { password: p } => {
            password(&p, CURRENT)?;
            (("Removing the encryption of the storage", "Being decrypted"), "Storage encryption removed", format!("{place}: {now}"), "DisableEncryption", json!({ "password": p }), Some("None".to_string()), format!("Milestone removes the encryption of “{name}” with {holds}. {LEAVE_IT} Whoever gets hold of the files can play them then."))
        }
    };
    if !asked.confirm {
        return Err(ask_first(question));
    }
    run(app, me, who, Task { what, action, detail, place, task, body, subject: Subject { recorder, storage: id, archive: None, said: said.into(), then: then.map(|t| ("encryptionMethod".into(), t)) } }).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storage_is_taken_by_one_task_and_not_while_it_is_changed() {
        let store = Store::open(&std::env::temp_dir().join(format!("oxc-held-{}.db", uuid::Uuid::new_v4().simple()))).unwrap();
        let on = |storage: &str, archive: Option<&str>| Subject { recorder: "held-north".into(), storage: storage.into(), archive: archive.map(String::from), said: "Being moved".into(), then: None };
        let take = |subject: &Subject| Held::take(&store, "https://vms.example", subject);
        let first = take(&on("held-main", None)).ok().unwrap();
        assert!(take(&on("held-main", None)).is_err() && take(&on("HELD-MAIN", Some("held-long"))).is_err(), "neither it nor an archive of it");
        assert!(take(&on("held-other", None)).is_ok(), "another storage is free");
        assert!(Held::take(&store, "https://other.example", &on("held-main", None)).is_ok(), "so is one of another system");
        drop(first);
        let again = take(&on("held-main", Some("held-long"))).ok().unwrap();
        let busy = at_work(&store, "https://vms.example");
        assert_eq!((said_of(&busy, "held-main", None), said_of(&busy, "held-main", Some("held-long"))), (None, Some("Being moved")));
        drop(again);
        // Two may change it at once (cameras that record to it); no task begins before both are through.
        let change = |id: &str| Held::new(&mut HELD.lock().unwrap(), "https://vms.example", Doing::Change(id.into()));
        let (one, two) = (change("held-main"), change("held-main"));
        drop(one);
        assert!(take(&on("held-main", None)).is_err());
        drop(two);
        assert!(take(&on("held-main", None)).is_ok());
        let server = change("held-north");
        assert!(take(&on("held-main", None)).is_err(), "nor while its recording server is deleted");
        drop(server);
        assert!(take(&on("held-main", None)).is_ok() && at_work(&store, "https://vms.example").is_empty());
    }
}
