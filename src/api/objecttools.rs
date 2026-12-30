//! Object Tools (decisions log): the model an administrator uploads for the object search of the Archive, what the page
//! found out about it, and the route of the search socket (objectsearch.rs). The file is
//! `<data folder>\objecttools\model.onnx`: the service keeps and serves it and never reads it as a model, so it is the
//! browser that says what kind it is.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::AsyncReadExt;

use super::localtiles::{receive, Broke};
use super::viewing::{camera_id, may, still_played};
use super::{bad, conflict, cookie, fail, kept, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, NO_PLAYBACK, R};
use crate::export::{free_space, size_text};
use crate::objectsearch::{Asked, Note, Refused};

/// The address of the upload, whose body the guard does not read into memory (`to_the_end`).
pub const UPLOAD: &str = "/api/settings/objecttools/model";
const FILE: &str = "model.onnx";
const PART: &str = "model.onnx.part";
/// An uploaded file that waits for what the page finds in it: the model in use stays until then.
const NEW: &str = "model.onnx.new";
const KEY: &str = "objectTools";
/// The largest model taken: what the models of the documentation need, several times over.
const MODEL_AT_MOST: u64 = 128 * 1024 * 1024;
const UPLOAD_WITHIN: Duration = Duration::from_secs(1800);
/// Characters of the name of an uploaded file, which is only shown.
const NAME_AT_MOST: usize = 100;
const CHANGES_A_MINUTE: u32 = 20;
/// The file is large, and a browser asks for it once and then only whether it changed.
const MODELS_A_MINUTE: u32 = 60;
/// Connections begun: one search is up to 2 (objects-worker.js).
const SEARCHES_A_MINUTE: u32 = 60;
/// As long as the timeline shows at most.
const SPAN_AT_MOST_MS: i64 = 7 * 86_400_000;

const CHANGED: &str = "Object Tools changed";
const UPLOADED: &str = "Object model uploaded";
const REMOVED: &str = "Object model removed";
const SEARCHED: &str = "Objects searched";
const OFF: &str = "Object Tools is switched off.";

/// The folder of the model, and the one upload.
pub struct ObjectModel {
    folder: PathBuf,
    uploading: AtomicBool,
}

impl ObjectModel {
    pub fn new(data: &std::path::Path) -> ObjectModel {
        let folder = data.join("objecttools");
        if let Err(e) = std::fs::create_dir_all(&folder) {
            crate::warn!("the folder of Object Tools could not be made {}", crate::log::kv("said", &e.to_string()));
        }
        // What an upload that was cut off, or never read by the page, left.
        let _ = std::fs::remove_file(folder.join(PART));
        let _ = std::fs::remove_file(folder.join(NEW));
        ObjectModel { folder, uploading: AtomicBool::new(false) }
    }

    /// Size and time of the file, and the tag that changes with it. None without a file.
    fn file(&self) -> Option<Model> {
        Model::of(&std::fs::metadata(self.folder.join(FILE)).ok()?)
    }

    /// The same of the uploaded file that waits to be read; its tag stays when it is put in place.
    fn waiting(&self) -> Option<Model> {
        Model::of(&std::fs::metadata(self.folder.join(NEW)).ok()?)
    }
}

struct Model {
    size: u64,
    modified: i64,
    etag: String,
}

impl Model {
    fn of(data: &std::fs::Metadata) -> Option<Model> {
        let since = data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        data.is_file().then(|| Model { size: data.len(), modified: i64::try_from(since.as_millis()).unwrap_or(0), etag: format!("\"{:x}-{:x}\"", data.len(), since.as_nanos()) })
    }
}

/// The one row of the settings.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Stored {
    on: bool,
    /// What the page found in the file: how its output is read, the side of its square, how many kinds it knows.
    kind: Option<String>,
    size: Option<u32>,
    kinds: Option<u32>,
    /// The name the file was uploaded with, to be shown.
    name: Option<String>,
    /// The name of the file that waits to be read.
    new_name: Option<String>,
}

impl Stored {
    fn facts(&self) -> bool {
        self.kind.is_some() && self.size.is_some() && self.kinds.is_some()
    }

    /// Switched on, with a file and what is known of it.
    fn usable<'a>(&self, file: Option<&'a Model>) -> Option<&'a Model> {
        file.filter(|_| self.on && self.facts())
    }
}

fn stored(app: &App) -> Result<Stored, ApiError> {
    let read = app.store.try_setting(KEY).map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))?;
    Ok(read.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
}

fn save(app: &App, value: &Stored) -> Result<(), ApiError> {
    kept(app.store.try_set_setting(KEY, &serde_json::to_string(value).unwrap_or_default()))
}

fn answer(app: &App) -> R {
    let (stored, file) = (stored(app)?, app.object_model.file());
    let on = stored.usable(file.as_ref()).is_some();
    let file = file.map(|f| json!({ "name": stored.name.clone().unwrap_or_else(|| FILE.into()), "size": f.size, "modified": f.modified }));
    Ok(Json(json!({ "on": on, "kind": stored.kind, "size": stored.size, "kinds": stored.kinds, "file": file })))
}

/// `GET /api/settings/objecttools`.
pub async fn get(State(app): State<App>) -> R {
    answer(&app)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    on: Option<bool>,
    kind: Option<String>,
    size: Option<i64>,
    kinds: Option<i64>,
    /// The tag of the uploaded file the three above are of.
    etag: Option<String>,
}

fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// What the settings become, or why not. `waiting` is the tag of the uploaded file that waits: what is known of it is
/// stored as it becomes the model, and the switch stays as it is.
fn changed(before: &Stored, asked: &Change, file: bool, waiting: Option<&str>) -> Result<Stored, ApiError> {
    let mut after = before.clone();
    let mut file = file;
    match (&asked.kind, asked.size, asked.kinds, &asked.etag) {
        (None, None, None, None) => {}
        (Some(kind), Some(size), Some(kinds), Some(etag)) => {
            if !["yolox", "detr"].contains(&kind.as_str()) {
                return Err(bad("The kind of a model is yolox or detr."));
            }
            let size = u32::try_from(size).ok().filter(|n| (32..=2048).contains(n)).ok_or_else(|| bad("The side of a model's picture is from 32 to 2048."))?;
            let kinds = u32::try_from(kinds).ok().filter(|n| (1..=1000).contains(n)).ok_or_else(|| bad("A model knows from 1 to 1000 kinds of object."))?;
            if waiting != Some(etag.as_str()) {
                return Err(conflict("The uploaded file is no longer there: another one may have been uploaded meanwhile. Upload yours again."));
            }
            (after.kind, after.size, after.kinds) = (Some(kind.clone()), Some(size), Some(kinds));
            after.name = after.new_name.take();
            file = true;
        }
        _ => return Err(bad("The kind, the size, the number of kinds and the file of a model are stored together.")),
    }
    if let Some(on) = asked.on {
        if on && !file {
            return Err(conflict("Upload a model before you switch Object Tools on."));
        }
        if on && !after.facts() {
            return Err(conflict("What the model is was not stored yet. Upload it again."));
        }
        after.on = on;
    }
    Ok(after)
}

/// `PUT /api/settings/objecttools`: the switch, and what the page found out about the file.
pub async fn put(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Change>) -> R {
    not_too_often(&me.user, "object tools changes", CHANGES_A_MINUTE)?;
    {
        let _editing = app.store.editing();
        let before = stored(&app)?;
        let waiting = app.object_model.waiting().map(|model| model.etag);
        let after = match changed(&before, &asked, app.object_model.file().is_some(), waiting.as_deref()) {
            Ok(after) => after,
            Err(refused) => {
                let wanted = asked.on.map_or_else(|| "model".to_string(), |on| format!("switch {}", switch(on)));
                note_refused(&app, &who, CHANGED, &wanted, &refused);
                return Err(refused);
            }
        };
        if after != before {
            let mut said = vec![];
            if after.on != before.on {
                said.push(format!("on: {} -> {}", switch(before.on), switch(after.on)));
            }
            if asked.etag.is_some() {
                said.push(format!("model: {}, {}, {} px, {} kinds", after.name.as_deref().unwrap_or(FILE), after.kind.as_deref().unwrap_or("-"), after.size.unwrap_or(0), after.kinds.unwrap_or(0)));
            }
            let written = if asked.etag.is_some() { put_in_place(&app, &before, &after) } else { save(&app, &after) };
            note(&app, &who, CHANGED, &said.join(", "), &written);
            written?;
        }
    }
    answer(&app)
}

/// The waiting file becomes the model. Nothing is known while the files change places: the facts of one file must never
/// stand beside another.
fn put_in_place(app: &App, before: &Stored, after: &Stored) -> Result<(), ApiError> {
    save(app, &Stored { on: before.on, new_name: before.new_name.clone(), ..Stored::default() })?;
    let folder = &app.object_model.folder;
    if let Err(e) = std::fs::rename(folder.join(NEW), folder.join(FILE)) {
        save(app, before)?;
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be put in place: {e}")));
    }
    save(app, after)
}

/// The name an upload says it has. It is shown and nothing else; one that reads like a path is refused all the same.
fn name_said(name: Option<&str>) -> Result<String, ApiError> {
    let name = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(FILE);
    if name.chars().count() > NAME_AT_MOST || name == "." || name == ".." || name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':')) {
        return Err(bad(format!("The name of the file is at most {NAME_AT_MOST} characters, without a folder.")));
    }
    Ok(name.to_string())
}

/// The one upload: dropped, however it ends, the part that is left goes and the next one may begin.
struct Uploading(App);

impl Drop for Uploading {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.object_model.folder.join(PART)); // renamed already when it was taken
        self.0.object_model.uploading.store(false, Ordering::SeqCst);
    }
}

/// `PUT /api/settings/objecttools/model?name=<file name>`: the body is the file, streamed to disk. It waits until the
/// page looked at it and stored what it is with its tag (`uploaded` of the answer): the model in use stays until then.
pub async fn upload(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, body: Body) -> R {
    not_too_often(&me.user, "object tools changes", CHANGES_A_MINUTE)?;
    let name = name_said(q.get("name").map(String::as_str)).inspect_err(|e| note_refused(&app, &who, UPLOADED, "model", e))?;
    let refused = |e: ApiError| {
        note_refused(&app, &who, UPLOADED, &name, &e);
        e
    };
    if app.object_model.uploading.swap(true, Ordering::SeqCst) {
        return Err(refused(conflict("Another model is being uploaded. Wait until it is in.")));
    }
    let _upload = Uploading(app.clone());
    let reserve = crate::export::Limits::default().free_bytes;
    let room = free_space(&app.object_model.folder).map_or(u64::MAX, |free| free.saturating_sub(reserve));
    let too_large = || fail(StatusCode::PAYLOAD_TOO_LARGE, format!("The file is larger than {}, the most a model may be.", size_text(MODEL_AT_MOST)));
    let no_room = || conflict(format!("The disk of the service has not enough room for this file: {} stay free.", size_text(reserve)));
    // What is said to be too large is refused before a byte of it is read.
    let said = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    if said > MODEL_AT_MOST {
        return Err(refused(too_large()));
    }
    if said > room {
        return Err(refused(no_room()));
    }
    let part = app.object_model.folder.join(PART);
    let got = tokio::time::timeout(UPLOAD_WITHIN, receive(body, &part, MODEL_AT_MOST, room)).await.unwrap_or(Err(Broke::Silent));
    if let Err(why) = got {
        return Err(refused(match why {
            Broke::TooLarge => too_large(),
            Broke::NoRoom => no_room(),
            Broke::Cut => bad("The upload did not arrive complete."),
            Broke::Silent => fail(StatusCode::REQUEST_TIMEOUT, "The upload did not arrive in time."),
            Broke::Stopping => fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping. Upload the file again after it has started."),
            Broke::Disk(e) if e.kind() == std::io::ErrorKind::StorageFull => no_room(),
            Broke::Disk(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be written: {e}")),
        }));
    }
    let bytes = tokio::fs::metadata(&part).await.map_or(0, |m| m.len());
    if bytes == 0 {
        return Err(refused(bad("The file is empty.")));
    }
    let uploaded = {
        let _editing = app.store.editing();
        let before = stored(&app)?;
        std::fs::rename(&part, app.object_model.folder.join(NEW)).map_err(|e| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be put in place: {e}"))))?;
        save(&app, &Stored { new_name: Some(name.clone()), ..before }).map_err(refused)?;
        app.store.audit(&who, UPLOADED, &format!("{name}, {}", size_text(bytes)), true);
        app.object_model.waiting().map(|model| model.etag)
    };
    let mut said = answer(&app)?;
    said.0["uploaded"] = json!(uploaded);
    Ok(said)
}

/// `DELETE /api/settings/objecttools/model`: the file goes, and the search is off. With `?uploaded=<tag>` only the
/// waiting file of that tag goes, one the page could not read; the model in use stays.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "object tools changes", CHANGES_A_MINUTE)?;
    {
        let _editing = app.store.editing();
        let before = stored(&app)?;
        let uploaded = q.get("uploaded");
        let name = if uploaded.is_some() { before.new_name.clone() } else { before.name.clone() }.unwrap_or_else(|| FILE.into());
        let refused = |e: ApiError| {
            note_refused(&app, &who, REMOVED, &name, &e);
            e
        };
        let gone = |file: &str| std::fs::remove_file(app.object_model.folder.join(file)).map_err(|e| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be deleted: {e}"))));
        if let Some(tag) = uploaded {
            if app.object_model.waiting().is_none_or(|model| &model.etag != tag) {
                return Err(refused(not_found("The uploaded file")));
            }
            gone(NEW)?;
            save(&app, &Stored { new_name: None, ..before }).map_err(refused)?;
            app.store.audit(&who, REMOVED, &format!("{name}, not in use"), true);
        } else {
            if app.object_model.file().is_none() {
                return Err(refused(not_found("The model")));
            }
            save(&app, &Stored::default()).map_err(refused)?;
            gone(FILE)?;
            let _ = std::fs::remove_file(app.object_model.folder.join(NEW)); // there is none, mostly
            let off = if before.on { "; on: on -> off" } else { "" };
            app.store.audit(&who, REMOVED, &format!("{name}{off}"), true);
        }
    }
    answer(&app)
}

/// `GET /api/viewing/objecttools`, for every signed-in user: what the page needs to offer the search. Nothing is said
/// of a model while the search is off.
pub async fn offered(State(app): State<App>) -> R {
    let (stored, file) = (stored(&app)?, app.object_model.file());
    Ok(Json(match stored.usable(file.as_ref()) {
        Some(model) => json!({ "on": true, "kind": stored.kind, "size": stored.size, "kinds": stored.kinds, "etag": model.etag }),
        None => json!({ "on": false, "kind": null, "size": null, "kinds": null, "etag": null }),
    }))
}

/// `GET /api/viewing/objecttools/model`, for every signed-in user while the search is on: the file, with a tag the
/// browser asks by. It is data for a model and nothing a browser may show as a page.
pub async fn model(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap) -> Result<Response, ApiError> {
    not_too_often(&me.user, "object model", MODELS_A_MINUTE)?;
    let gone = || not_found("The model");
    if !stored(&app)?.on {
        return Err(gone());
    }
    let file = tokio::fs::File::open(app.object_model.folder.join(FILE)).await.map_err(|_| gone())?;
    // Of the open file: the tag and the length are of the bytes that are sent.
    let found = file.metadata().await.ok().and_then(|data| Model::of(&data)).ok_or_else(gone)?;
    if stored(&app)?.usable(Some(&found)).is_none() {
        return Err(gone());
    }
    let tagged = [
        (header::ETAG, found.etag.clone()),
        (header::CACHE_CONTROL, "private, no-cache".to_string()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; sandbox".to_string()),
    ];
    let same = headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|asked| asked.trim().trim_start_matches("W/") == found.etag);
    let mut response = if same {
        (StatusCode::NOT_MODIFIED, tagged).into_response()
    } else {
        let pieces = futures::stream::try_unfold(file.take(found.size), |mut rest| async move {
            let mut piece = vec![0u8; 256 * 1024];
            let n = rest.read(&mut piece).await?;
            piece.truncate(n);
            Ok::<_, std::io::Error>((n > 0).then_some((piece, rest)))
        });
        (tagged, [(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, found.size.to_string())], Body::from_stream(pieces)).into_response()
    };
    response.extensions_mut().insert(super::tiles::KeepCache);
    Ok(response)
}

/// Camera, period (at most seven days) and every how many key frames are looked at: each (absent or 1) or every second (2).
fn asked_for(q: &HashMap<String, String>) -> Result<(String, i64, i64, u8), ApiError> {
    let camera = camera_id(q.get("camera").map_or("", String::as_str))?;
    let time = |key: &str| q.get(key).and_then(|v| v.parse::<i64>().ok()).filter(|t| (0..=8_640_000_000_000_000).contains(t));
    let (Some(from), Some(to)) = (time("from"), time("to")) else { return Err(bad("A search needs the times it is from and to")) };
    if to <= from || to - from > SPAN_AT_MOST_MS {
        return Err(bad("A search needs a time of at most seven days"));
    }
    let every = match q.get("every").map(String::as_str) {
        None | Some("1") => 1,
        Some("2") => 2,
        _ => return Err(bad("A search looks at every key frame or at every second one")),
    };
    Ok((camera, from, to, every))
}

/// `GET /api/archive/objects?camera=id&from=ms&to=ms[&every=2][&reason=…]`: the WebSocket with the key frames of the period.
/// The rights are asked here and again while it runs; refusals come through the socket, where the page reads them.
pub async fn search(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let (camera, from, to, every) = match asked_for(&q) {
        Ok(asked) => asked,
        Err(refused) => return refused.into_response(),
    };
    let reason = super::reasons::given(q.get("reason").map(String::as_str));
    if reason.is_none() && super::reasons::asked(&app, &me) {
        return crate::archive::refuse_without_reason(who, super::reasons::ARCHIVE_FIRST, &headers, app.secure, ws);
    }
    let seen = me.sees(&app, false).await;
    let on = match stored(&app) {
        Ok(stored) => stored.usable(app.object_model.file().as_ref()).is_some(),
        Err(refused) => return refused.into_response(),
    };
    let refused = if let Err(e) = not_too_often(&me.user, "object search", SEARCHES_A_MINUTE) {
        // Not an entry each: that would be as many as somebody asks.
        Some(Refused { state: "limit", text: super::Why::why(&e), noted: false })
    } else if !may(&seen, &camera, |s| &s.playback) {
        Some(Refused { state: "denied", text: NO_PLAYBACK.into(), noted: true })
    } else if !on {
        Some(Refused { state: "denied", text: OFF.into(), noted: true })
    } else {
        None
    };
    let token = cookie(&headers);
    let own = super::presets::token_of(&me);
    let (app_of, id) = (app.clone(), camera.clone());
    let allowed: crate::live::Allowed = Arc::new(move || {
        let (app, me, ids, token, seen) = (app_of.clone(), me.clone(), vec![id.clone()], token.clone(), seen.clone());
        Box::pin(async move { me.still_signed_in(&app, token.as_deref()) && still_played(&seen, &me.sees(&app, false).await, &ids) })
    });
    let (app_of, name, id) = (app.clone(), who.clone(), camera.clone());
    let note: Note = Box::new(move |refused| {
        // The name is asked for on the side; the pictures do not wait for Activity.
        crate::log::spawn(async move {
            let because = reason.as_deref().map(super::reasons::because).unwrap_or_default();
            let detail = format!("{}, {} to {}{because}", app_of.live.name(&id).await, crate::models::moment(from), crate::models::moment(to));
            match refused {
                None => app_of.store.audit(&name, SEARCHED, &detail, true),
                Some(why) => note_refused(&app_of, &name, SEARCHED, &detail, &fail(StatusCode::FORBIDDEN, why)),
            }
        });
    });
    let asked = Asked { who, token: own, camera, from, to, every };
    crate::objectsearch::upgrade(app.object_searches.clone(), asked, refused, note, &headers, app.secure, allowed, ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_known_of_a_model_is_stored_whole_and_within_its_limits_and_on_needs_it() {
        // Facts come with the tag of the file that waits, "new".
        let change = |on: Option<bool>, kind: Option<&str>, size: Option<i64>, kinds: Option<i64>| Change { on, kind: kind.map(Into::into), size, kinds, etag: kind.map(|_| "new".into()) };
        let changed = |before: &Stored, asked: &Change, file: bool| super::changed(before, asked, file, file.then_some("new"));
        let none = Stored::default();
        let facts = changed(&none, &change(None, Some("yolox"), Some(416), Some(80)), true).unwrap();
        assert_eq!((facts.kind.as_deref(), facts.size, facts.kinds, facts.on), (Some("yolox"), Some(416), Some(80), false));
        for bad in [change(None, Some("yolo"), Some(416), Some(80)), change(None, Some("detr"), Some(31), Some(80)), change(None, Some("detr"), Some(2049), Some(80)), change(None, Some("detr"), Some(640), Some(0)), change(None, Some("detr"), Some(640), Some(1001)), change(None, Some("detr"), Some(640), None), change(None, None, Some(640), None)] {
            assert_eq!(changed(&none, &bad, true).err().map(|e| e.0), Some(StatusCode::BAD_REQUEST), "{bad:?}");
        }
        // Without a file there is nothing to know of, and nothing to switch on.
        assert!(changed(&none, &change(None, Some("yolox"), Some(416), Some(80)), false).is_err());
        assert!(changed(&facts, &change(Some(true), None, None, None), false).is_err());
        assert!(changed(&none, &change(Some(true), None, None, None), true).is_err());
        assert!(changed(&facts, &change(Some(true), None, None, None), true).is_ok_and(|s| s.on));
        assert!(changed(&none, &change(Some(true), Some("detr"), Some(640), Some(80)), true).is_ok_and(|s| s.on));
        assert!(changed(&facts, &change(Some(false), None, None, None), false).is_ok());
    }

    #[test]
    fn what_is_known_of_a_new_file_goes_with_its_tag_and_the_switch_stays() {
        let before = Stored { on: true, kind: Some("yolox".into()), size: Some(416), kinds: Some(80), name: Some("old.onnx".into()), new_name: Some("new.onnx".into()) };
        let facts = |etag: Option<&str>| Change { on: None, kind: Some("detr".into()), size: Some(640), kinds: Some(3), etag: etag.map(Into::into) };
        let after = changed(&before, &facts(Some("b")), true, Some("b")).unwrap();
        assert_eq!((after.on, after.kind.as_deref(), after.name.as_deref(), after.new_name), (true, Some("detr"), Some("new.onnx"), None));
        // Of another file than the one that waits, of none, or without saying of which: not stored.
        for (etag, waiting, status) in [(Some("a"), Some("b"), StatusCode::CONFLICT), (Some("a"), None, StatusCode::CONFLICT), (None, Some("b"), StatusCode::BAD_REQUEST)] {
            assert_eq!(changed(&before, &facts(etag), true, waiting).err().map(|e| e.0), Some(status), "{etag:?} {waiting:?}");
        }
    }

    #[test]
    fn a_search_looks_at_every_key_frame_or_every_second_one_and_nothing_else_is_taken() {
        let asked = |every: Option<&str>| {
            let mut q: HashMap<String, String> = [("camera", "11111111-2222-3333-4444-555555555555"), ("from", "1000"), ("to", "2000")].map(|(k, v)| (k.into(), v.into())).into();
            q.extend(every.map(|v| ("every".to_string(), v.to_string())));
            asked_for(&q).map(|asked| asked.3).map_err(|e| e.0)
        };
        assert_eq!((asked(None), asked(Some("1")), asked(Some("2"))), (Ok(1), Ok(1), Ok(2)));
        for bad in ["", "0", "3", "02", "2.0", " 2", "two", "-2"] {
            assert_eq!(asked(Some(bad)), Err(StatusCode::BAD_REQUEST), "{bad:?}");
        }
    }

    #[test]
    fn a_file_name_cannot_leave_the_folder() {
        assert_eq!(name_said(None).ok().as_deref(), Some(FILE));
        assert_eq!(name_said(Some(" yolox_s <b>\".onnx ")).ok().as_deref(), Some("yolox_s <b>\".onnx"));
        let long = "a".repeat(NAME_AT_MOST + 1);
        for bad in ["..", ".", "..\\openxclient.db", "../x.onnx", "C:x.onnx", "a\nb", long.as_str()] {
            assert!(name_said(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
