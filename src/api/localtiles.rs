//! The Local tile server: one MBTiles file (an SQLite file) an administrator uploads, kept as
//! `<data folder>\tiles\local.mbtiles`; the only map tiles the service keeps. The file is hostile input: it is
//! opened read-only with SQLite's defences, with a bound on what a row and a statement may be and on how long a
//! reading may take. An upload goes to `local.mbtiles.part`, is checked there and then takes the place of the file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use futures::StreamExt;
use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::Value as Sql;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use super::smarttiles::{self, Smart};
use super::tiles::{Fetched, BYTES_AT_MOST, ZOOM_AT_MOST};
use super::tileservers::{shown, ATTRIBUTION_AT_MOST, CHANGES_A_MINUTE};
use super::{bad, conflict, fail, kept, not_found, not_too_often, note, note_refused, ApiError, App, Me, Who, R};
use crate::export::{free_space, size_text};
use crate::mapdraw::Source;
use crate::models::LOCAL_TILES;
use crate::store::KeyChange;

/// The address of the upload, whose body the guard does not read into memory (`to_the_end`).
pub const UPLOAD: &str = "/api/viewitems/tileservers/local/file";
const FILE: &str = "local.mbtiles";
const PART: &str = "local.mbtiles.part";
/// The earlier file while a new one takes its place.
const ASIDE: &str = "local.mbtiles.old";
const LIMIT_KEY: &str = "tilesLocalMaxGb";
const MAX_GB: u64 = 20;
const MAX_GB_AT_MOST: u64 = 1000;
/// Characters of the name a file gives itself.
const FILE_NAME_AT_MOST: usize = 100;
/// An upload ends when nothing comes for this long, and after this long in all.
const SILENT_AT_MOST: Duration = Duration::from_secs(60);
const UPLOAD_WITHIN: Duration = Duration::from_secs(12 * 3600);
/// How long the check of a file and the reading of one tile may take: a view of a file from outside can run for ever.
const CHECK_WITHIN: Duration = Duration::from_secs(60);
const TILE_WITHIN: Duration = Duration::from_secs(5);
/// A row of the file: the largest tile with its numbers.
const ROW_AT_MOST: i32 = BYTES_AT_MOST as i32 + 64 * 1024;
const NO_FILE: &str = "There is no map file.";
const NO_TILE: &str = "The map file has no tile here.";
const UNREADABLE: &str = "The map file cannot be read. Upload it again.";
const NOT_SQLITE: &str = "This is not an MBTiles file: it cannot be read as an SQLite database.";
const BAD_TILE: &str = "A tile of this file cannot be read, or is larger than 2 MiB.";
const TILE_UNREADABLE: &str = "This tile cannot be read from the map file.";
/// Our own styles for a vector file, drawn from the layers of OpenMapTiles. They name no address, no glyphs and no
/// sprite: the browser writes the names with a font of the computer, as the product bundles none.
const DARK: &str = include_str!("localstyle/dark.json");
const LIGHT: &str = include_str!("localstyle/light.json");

/// What the file says of itself, checked.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    name: String,
    bytes: u64,
    kind: &'static str,
    format: &'static str,
    min_zoom: u32,
    max_zoom: u32,
    bounds: Option<[f64; 4]>,
    uploaded: DateTime<Utc>,
    #[serde(skip)]
    attribution: String,
    /// Rows are counted from the north; the MBTiles default (tms) counts them from the south.
    #[serde(skip)]
    xyz: bool,
}

struct Opened {
    db: Connection,
    info: Info,
}

pub struct LocalTiles {
    folder: PathBuf,
    /// Set while an upload runs: there is one at a time.
    pub(super) uploading: AtomicBool,
    /// Held while the file is opened and checked, which takes up to `CHECK_WITHIN`, and while it is replaced or
    /// deleted: one check at a time, and no handle on the file when it is moved (Windows does not let an open file
    /// go). Taken before `Store::editing` and `file`.
    checking: Mutex<()>,
    /// Taken after `Store::editing`, never before; never held while a file is checked.
    file: Mutex<Kept>,
    /// What the address for Smart Client needs in memory.
    pub(super) smart: Smart,
    #[cfg(test)]
    checks: std::sync::atomic::AtomicUsize,
}

/// What is known of the file.
#[derive(Default)]
struct Kept {
    /// The connection to it, opened at the first need and closed before the file is replaced or deleted.
    open: Option<Opened>,
    /// Length and time of change of a file that failed its check: it is not checked again until it is another.
    failed: Option<(u64, SystemTime)>,
}

impl LocalTiles {
    /// Of the data folder `data`. What an upload left unfinished is removed.
    pub fn new(data: &Path) -> LocalTiles {
        let folder = data.join("tiles");
        if let Err(e) = std::fs::create_dir_all(&folder) {
            crate::warn!("the folder of the local map file could not be made {}", crate::log::kv("said", &e.to_string()));
        }
        let part = folder.join(PART);
        if std::fs::remove_file(&part).is_ok() {
            crate::info!("a map file whose upload did not end was removed");
        }
        drop_side_files(&part);
        // A replacement that was cut off: without a new file the earlier one comes back, else it is done with.
        let (file, aside) = (folder.join(FILE), folder.join(ASIDE));
        if file.is_file() {
            let _ = std::fs::remove_file(aside); // usually there is none
        } else if std::fs::rename(aside, file).is_ok() {
            crate::info!("the earlier map file, whose replacement did not end, is in use again");
        }
        LocalTiles {
            folder,
            uploading: AtomicBool::new(false),
            checking: Mutex::new(()),
            file: Mutex::new(Kept::default()),
            smart: Smart::default(),
            #[cfg(test)]
            checks: Default::default(),
        }
    }

    pub fn file_in(&self) -> bool {
        self.folder.join(FILE).is_file()
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn checking(&self) -> MutexGuard<'_, ()> {
        self.checking.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The lock of the file with the file open in it, opened and checked first where it is not.
    fn opened(&self) -> Result<MutexGuard<'_, Kept>, ApiError> {
        let file = self.lock();
        if file.open.is_some() {
            return Ok(file);
        }
        drop(file);
        let _checking = self.checking();
        let path = self.folder.join(FILE);
        let now = std::fs::metadata(&path).ok().filter(|m| m.is_file()).and_then(|m| Some((m.len(), m.modified().ok()?)));
        {
            let file = self.lock();
            // Another may have opened it, or found it unreadable, while this one waited.
            if file.open.is_some() {
                return Ok(file);
            }
            if now.is_none() {
                return Err(fail(StatusCode::NOT_FOUND, NO_FILE));
            }
            if file.failed == now {
                return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, UNREADABLE));
            }
        }
        #[cfg(test)]
        self.checks.fetch_add(1, Ordering::SeqCst);
        let checked = open(&path);
        let mut file = self.lock();
        match checked {
            Ok(opened) => {
                crate::log::recovered("maps", "local tiles", "the local map file");
                file.open = Some(opened);
                Ok(file)
            }
            Err(why) => {
                crate::log::trouble("maps", "local tiles", &format!("the local map file cannot be read {}", crate::log::kv("why", why)));
                file.failed = now;
                Err(fail(StatusCode::INTERNAL_SERVER_ERROR, UNREADABLE))
            }
        }
    }

    /// What is in the file, when there is one that can be read.
    fn info(&self) -> Option<Info> {
        self.opened().ok()?.open.as_ref().map(|o| o.info.clone())
    }

    /// The tile `z/x/y` of the file, or 304 when the browser holds it (`held`). Where the file has none it is 410, not 204 or
    /// 404: MapLibre takes those two for a tile with nothing in it, and after any other refusal draws the nearest coarser tile
    /// it gets, enlarged (measured with 5.24.1; `geomap.js`).
    pub(super) fn tile(&self, z: u32, x: u32, y: u32, held: Option<&str>) -> Result<Fetched, ApiError> {
        let mut file = self.opened()?;
        let open = file.open.as_mut().ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_FILE))?;
        // A new file has another tag, so the browser asks anew.
        let etag = format!("\"{}\"", open.info.uploaded.timestamp_micros());
        let answer = |status, content_type, body| out_of_file(&etag, status, content_type, body);
        if holds(held, &etag) {
            return Ok(answer(StatusCode::NOT_MODIFIED, "application/octet-stream", vec![]));
        }
        let content_type = match open.info.format {
            "png" => "image/png",
            "jpg" => "image/jpeg",
            "webp" => "image/webp",
            _ => "application/x-protobuf",
        };
        let found = within(&mut open.db, TILE_WITHIN).and_then(|()| stored(&open.db, open.info.xyz, (z, x, y)));
        match found {
            Ok(None) => Err(fail(StatusCode::GONE, NO_TILE)),
            Ok(Some(tile)) if tile.len() <= BYTES_AT_MOST => Ok(answer(StatusCode::OK, content_type, tile)),
            _ => Err(fail(StatusCode::INTERNAL_SERVER_ERROR, TILE_UNREADABLE)),
        }
    }

    /// Whether the file has vector tiles, and the time of its upload, which changes with every file.
    pub(super) fn shape(&self) -> Result<(bool, i64), ApiError> {
        let file = self.opened()?;
        let open = file.open.as_ref().ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_FILE))?;
        Ok((open.info.format == "pbf", open.info.uploaded.timestamp_micros()))
    }

    /// The tiles of a vector file that the block `bx`, `by` of zoom `z` is drawn from, as they are stored: where the
    /// file has none for a place, the nearest coarser one above it, and where there is none at all the place is left out.
    pub(super) fn sources(&self, z: u32, bx: u32, by: u32) -> Result<Vec<Source>, ApiError> {
        let mut file = self.opened()?;
        let open = file.open.as_mut().ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_FILE))?;
        let unreadable = |_: rusqlite::Error| fail(StatusCode::INTERNAL_SERVER_ERROR, TILE_UNREADABLE);
        within(&mut open.db, TILE_WITHIN).map_err(unreadable)?;
        let mut sources = vec![];
        for cell in crate::mapdraw::wanted(z, bx, by, open.info.min_zoom, open.info.max_zoom) {
            let mut from = cell;
            loop {
                match stored(&open.db, open.info.xyz, from).map_err(unreadable)? {
                    Some(data) if data.len() <= BYTES_AT_MOST => {
                        sources.push(Source { cell, from, data });
                        break;
                    }
                    Some(_) => return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, TILE_UNREADABLE)),
                    None if from.0 > open.info.min_zoom => from = (from.0 - 1, from.1 / 2, from.2 / 2),
                    None => break,
                }
            }
        }
        Ok(sources)
    }

    /// The style of a vector file, the dark or the light one, or 304. Its source gets what the file says of itself:
    /// the zooms (beyond the deepest, the map enlarges its tiles) and the attribution. Not the bounds: a tile is asked
    /// for outside of them too, so that the coarser one above it is found.
    pub(super) fn style(&self, light: bool, held: Option<&str>) -> Result<Fetched, ApiError> {
        let info = self.info().ok_or_else(|| fail(StatusCode::NOT_FOUND, NO_FILE))?;
        // The version too: an update of the service may bring another style while the file stays.
        let etag = format!("\"{}-{}-{}\"", info.uploaded.timestamp_micros(), if light { "light" } else { "dark" }, env!("CARGO_PKG_VERSION"));
        if holds(held, &etag) {
            return Ok(out_of_file(&etag, StatusCode::NOT_MODIFIED, "application/json", vec![]));
        }
        let broken = || fail(StatusCode::INTERNAL_SERVER_ERROR, "The style of the map cannot be read.");
        let mut style: Value = serde_json::from_str(if light { LIGHT } else { DARK }).map_err(|_| broken())?;
        let source = style.pointer_mut("/sources/openmaptiles").and_then(Value::as_object_mut).ok_or_else(broken)?;
        source.insert("minzoom".into(), json!(info.min_zoom));
        source.insert("maxzoom".into(), json!(info.max_zoom));
        if !info.attribution.is_empty() {
            source.insert("attribution".into(), json!(info.attribution));
        }
        let body = serde_json::to_vec(&style).map_err(|_| broken())?;
        Ok(out_of_file(&etag, StatusCode::OK, "application/json", body))
    }
}

/// An answer made from the file: the browser may keep it, and asks each time with its tag whether it still holds, so
/// that nothing of a replaced file is shown.
pub(super) fn out_of_file(etag: &str, status: StatusCode, content_type: &'static str, body: Vec<u8>) -> Fetched {
    Fetched { status, content_type, body, cache_control: Some("private, no-cache".to_string()), etag: Some(etag.to_string()) }
}

/// Whether the browser holds what has this tag (`If-None-Match`).
pub(super) fn holds(held: Option<&str>, etag: &str) -> bool {
    held.is_some_and(|h| h.split(',').any(|t| t.trim() == etag))
}

// ---------- the file

/// The tile `z/x/y` as the file stores it, `y` counted from the north and below 2^z.
fn stored(db: &Connection, xyz: bool, (z, x, y): (u32, u32, u32)) -> rusqlite::Result<Option<Vec<u8>>> {
    let row = if xyz { y } else { (1u32 << z) - 1 - y };
    db.query_row("SELECT tile_data FROM tiles WHERE zoom_level = ?1 AND tile_column = ?2 AND tile_row = ?3 LIMIT 1", params![z, x, row], |r| r.get::<_, Vec<u8>>(0)).optional()
}

/// Removes what SQLite may have left beside a file.
fn drop_side_files(path: &Path) {
    for end in ["-wal", "-shm", "-journal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        let _ = std::fs::remove_file(name); // usually there is none
    }
}

/// `path` as a URI of SQLite that says the file never changes (`immutable=1`), as https://www.sqlite.org/uri.html
/// writes one. A file in WAL mode is then read without `-wal` and `-shm` beside it (https://www.sqlite.org/wal.html,
/// read-only databases). The word holds: the service moves or deletes the file only after its connection is dropped
/// (`LocalTiles::checking`, `file`) and never writes into it.
fn immutable_uri(path: &Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    let path = path.to_str()?.replace('%', "%25").replace('?', "%3F").replace('#', "%23").replace(' ', "%20").replace('\\', "/");
    // A network path begins with its two slashes, behind an empty authority; a drive letter gets one slash before it.
    let scheme = if path.starts_with('/') { "file://" } else { "file:///" };
    Some(format!("{scheme}{path}?immutable=1"))
}

/// Ends a statement of the connection that runs longer than `limit` from now.
fn within(db: &mut Connection, limit: Duration) -> rusqlite::Result<()> {
    let until = Instant::now() + limit;
    db.progress_handler(1000, Some(move || Instant::now() > until))
}

fn defend(db: &mut Connection) -> rusqlite::Result<()> {
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, ROW_AT_MOST)?;
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 100_000)?;
    db.set_limit(Limit::SQLITE_LIMIT_COLUMN, 100)?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.pragma_update(None, "query_only", true)?;
    within(db, CHECK_WITHIN)
}

/// A value of the table `metadata` as text; the table has no declared types.
fn text(value: Sql) -> Option<String> {
    match value {
        Sql::Text(t) => Some(t),
        Sql::Integer(n) => Some(n.to_string()),
        Sql::Real(n) => Some(n.to_string()),
        _ => None,
    }
}

fn metadata(db: &Connection) -> rusqlite::Result<HashMap<String, String>> {
    let mut statement = db.prepare("SELECT name, value FROM metadata WHERE name IN ('name', 'attribution', 'format', 'minzoom', 'maxzoom', 'bounds', 'scheme', 'json') LIMIT 32")?;
    let mut rows = statement.query([])?;
    let mut said = HashMap::new();
    while let Some(row) = rows.next()? {
        if let (Some(name), Some(value)) = (text(row.get(0)?), text(row.get(1)?)) {
            said.insert(name, value);
        }
    }
    Ok(said)
}

/// A text of the file for the page and Activity: one line, at most `at_most` characters.
fn line(text: Option<&String>, at_most: usize) -> String {
    text.map(|t| t.chars().filter(|c| !c.is_control()).take(at_most).collect::<String>().trim().to_string()).unwrap_or_default()
}

/// West, south, east, north; none when the file says nothing usable.
fn bounds(text: &str) -> Option<[f64; 4]> {
    let numbers = text.split(',').map(|n| n.trim().parse::<f64>().ok()).collect::<Option<Vec<_>>>()?;
    let [w, s, e, n] = <[f64; 4]>::try_from(numbers).ok()?;
    let lon = -180.0..=180.0;
    let lat = -90.0..=90.0;
    (lon.contains(&w) && lon.contains(&e) && lat.contains(&s) && lat.contains(&n) && w < e && s < n).then_some([w, s, e, n])
}

/// Whether the first bytes of a tile are those of its format. A vector tile is a gzip stream or the plain message,
/// which begins with its layers (field 3).
fn fits(format: &str, tile: &[u8]) -> bool {
    match format {
        "png" => tile.starts_with(&[0x89, b'P', b'N', b'G']),
        "jpg" => tile.starts_with(&[0xff, 0xd8]),
        "webp" => tile.starts_with(b"RIFF") && tile.get(8..12) == Some(b"WEBP".as_slice()),
        _ => tile.starts_with(&[0x1f, 0x8b]) || tile.starts_with(&[0x1a]),
    }
}

/// The layers a style of OpenMapTiles draws from, by which its layout is known.
fn open_map_tiles(json: Option<&String>) -> bool {
    let Some(said) = json.and_then(|j| serde_json::from_str::<Value>(j).ok()) else { return false };
    let Some(layers) = said["vector_layers"].as_array() else { return false };
    ["water", "transportation", "place"].iter().all(|id| layers.iter().any(|l| l["id"] == *id))
}

/// Opens a file and checks that it is one the service can serve; the sentence why it is not.
fn open(path: &Path) -> Result<Opened, &'static str> {
    let at = std::fs::metadata(path).map_err(|_| NOT_SQLITE)?;
    let uri = immutable_uri(path).ok_or(NOT_SQLITE)?;
    let mut db = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI).map_err(|_| NOT_SQLITE)?;
    defend(&mut db).map_err(|_| NOT_SQLITE)?;
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get::<_, i64>(0)).map_err(|_| NOT_SQLITE)?;
    const NO_TABLES: &str = "This is not an MBTiles file: it needs the tables metadata and tiles.";
    db.prepare("SELECT zoom_level, tile_column, tile_row, tile_data FROM tiles").map_err(|_| NO_TABLES)?;
    let said = metadata(&db).map_err(|_| NO_TABLES)?;
    let format = match said.get("format").map(|f| f.trim().to_ascii_lowercase()).as_deref() {
        Some("pbf") => "pbf",
        Some("png") => "png",
        Some("jpg" | "jpeg") => "jpg",
        Some("webp") => "webp",
        _ => return Err("Only files with pbf, png, jpg or webp tiles are taken."),
    };
    // What the metadata leaves out is read from the tiles.
    let zoom = |name: &str, sql: &str| {
        let z = match said.get(name) {
            Some(t) => t.trim().parse::<i64>().ok(),
            None => db.query_row(sql, [], |r| r.get::<_, Option<i64>>(0)).ok().flatten(),
        };
        z.and_then(|z| u32::try_from(z).ok()).filter(|z| *z <= ZOOM_AT_MOST).ok_or("The zoom levels of this file are not numbers from 0 to 22.")
    };
    let (min_zoom, max_zoom) = (zoom("minzoom", "SELECT min(zoom_level) FROM tiles")?, zoom("maxzoom", "SELECT max(zoom_level) FROM tiles")?);
    if min_zoom > max_zoom {
        return Err("The lowest zoom level of this file is above its highest.");
    }
    let tile = db
        .query_row("SELECT tile_data FROM tiles WHERE zoom_level = ?1 LIMIT 1", params![min_zoom], |r| r.get::<_, Vec<u8>>(0))
        .optional()
        .map_err(|_| BAD_TILE)?
        .ok_or("This file holds no tile at its lowest zoom level.")?;
    if tile.len() > BYTES_AT_MOST {
        return Err(BAD_TILE);
    }
    if !fits(format, &tile) {
        return Err("A tile of this file is not what its format says.");
    }
    if format == "pbf" && !open_map_tiles(said.get("json")) {
        return Err("This file has vector tiles in a layout OpenXClient has no style for (OpenMapTiles is needed).");
    }
    let info = Info {
        name: line(said.get("name"), FILE_NAME_AT_MOST),
        bytes: at.len(),
        kind: if format == "pbf" { "vector" } else { "raster" },
        format,
        min_zoom,
        max_zoom,
        bounds: said.get("bounds").and_then(|b| bounds(b)),
        uploaded: at.modified().map(DateTime::<Utc>::from).map_err(|_| NOT_SQLITE)?,
        attribution: line(said.get("attribution"), ATTRIBUTION_AT_MOST),
        xyz: said.get("scheme").is_some_and(|s| s.trim().eq_ignore_ascii_case("xyz")),
    };
    Ok(Opened { db, info })
}

/// A file in words, for Activity.
fn words(name: &str, bytes: u64) -> String {
    format!("{}, {}", if name.is_empty() { "(no name)" } else { name }, size_text(bytes))
}

// ---------- the routes

fn max_gb(app: &App) -> u64 {
    app.store.setting(LIMIT_KEY).and_then(|v| v.parse().ok()).filter(|gb| (1..=MAX_GB_AT_MOST).contains(gb)).unwrap_or(MAX_GB)
}

pub(super) async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The map file could not be worked on"))?
}

/// What `viewing/mapbase` says of the Local entry beyond what it says of every other: `tag` changes with every upload.
/// None when there is no file that can be read.
pub(super) async fn base_item(app: &App) -> Result<Option<Value>, ApiError> {
    let app = app.clone();
    blocking(move || {
        Ok(app.local_tiles.info().map(|info| {
            let mut item = json!({ "local": true, "tag": info.uploaded.timestamp_micros().to_string(), "minZoom": info.min_zoom, "maxZoom": info.max_zoom });
            if let Some(bounds) = info.bounds {
                item["bounds"] = json!(bounds);
            }
            item
        }))
    })
    .await
}

/// Refuses when the file that is there cannot be read.
pub(super) async fn must_be_readable(app: &App) -> Result<(), ApiError> {
    let app = app.clone();
    blocking(move || match app.local_tiles.info() {
        None if app.local_tiles.file_in() => Err(bad(UNREADABLE)),
        _ => Ok(()),
    })
    .await
}

/// The entry, the file, the limit and the address for Smart Client, as every route here answers.
pub(super) async fn answer(app: App) -> R {
    blocking(move || {
        let entry = app.store.tile_server(LOCAL_TILES).ok_or_else(|| not_found("The Local entry"))?;
        let free = free_space(&app.local_tiles.folder).unwrap_or(0);
        Ok(Json(json!({ "entry": shown(&app, &entry), "file": app.local_tiles.info(), "maxGb": max_gb(&app), "freeBytes": free, "external": smarttiles::shown(&app) })))
    })
    .await
}

/// `GET /api/viewitems/tileservers/local`.
pub async fn show(State(app): State<App>) -> R {
    answer(app).await
}

/// Why an upload did not arrive on the disk.
enum Broke {
    TooLarge,
    NoRoom,
    Cut,
    Silent,
    Stopping,
    Disk(std::io::Error),
}

/// Writes the body to `to` as it comes: at most `cap` bytes, and no more than the disk has `room` for.
async fn receive(body: Body, to: &Path, cap: u64, room: u64) -> Result<(), Broke> {
    let mut file = tokio::fs::File::create(to).await.map_err(Broke::Disk)?;
    let mut pieces = body.into_data_stream();
    let mut got = 0u64;
    while let Some(piece) = tokio::time::timeout(SILENT_AT_MOST, pieces.next()).await.map_err(|_| Broke::Silent)? {
        let piece = piece.map_err(|_| Broke::Cut)?;
        got = got.saturating_add(piece.len() as u64);
        if got > cap {
            return Err(Broke::TooLarge);
        }
        if got > room {
            return Err(Broke::NoRoom);
        }
        if super::stopping() {
            return Err(Broke::Stopping);
        }
        file.write_all(&piece).await.map_err(Broke::Disk)?;
    }
    file.flush().await.map_err(Broke::Disk)?;
    file.sync_all().await.map_err(Broke::Disk)?;
    // Closed here and not some time later: the file is renamed next.
    drop(file.into_std().await);
    Ok(())
}

/// The upload of a file (the map file, the object model, a backup): refused when the length it says is over `cap` or
/// more than the disk of `folder` may still take, else written to `to` as `receive` does, the whole of it `within`.
/// `too_large`: the sentence of a file over `cap`.
pub(super) async fn receive_upload(headers: &HeaderMap, body: Body, to: &Path, folder: &Path, cap: u64, within: Duration, too_large: &str) -> Result<(), ApiError> {
    let reserve = crate::export::Limits::default().free_bytes;
    let room = free_space(folder).map_or(u64::MAX, |free| free.saturating_sub(reserve));
    let too_large = || fail(StatusCode::PAYLOAD_TOO_LARGE, too_large);
    let no_room = || conflict(format!("The disk of the service has not enough room for this file: {} stay free.", size_text(reserve)));
    // What is said to be too large is refused before a byte of it is read.
    let said = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    if said > cap {
        return Err(too_large());
    }
    if said > room {
        return Err(no_room());
    }
    let got = tokio::time::timeout(within, receive(body, to, cap, room)).await.unwrap_or(Err(Broke::Silent));
    got.map_err(|why| match why {
        Broke::TooLarge => too_large(),
        Broke::NoRoom => no_room(),
        Broke::Cut => bad("The upload did not arrive complete."),
        Broke::Silent => fail(StatusCode::REQUEST_TIMEOUT, "The upload did not arrive in time."),
        Broke::Stopping => fail(StatusCode::SERVICE_UNAVAILABLE, "The service is stopping. Upload the file again after it has started."),
        Broke::Disk(e) if e.kind() == std::io::ErrorKind::StorageFull => no_room(),
        Broke::Disk(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be written: {e}")),
    })
}

/// The one upload: dropped, however it ends, the part that is left goes and the next one may begin.
struct Uploading(App);

impl Drop for Uploading {
    fn drop(&mut self) {
        let part = self.0.local_tiles.folder.join(PART);
        let _ = std::fs::remove_file(&part); // renamed already when it was taken
        drop_side_files(&part);
        self.0.local_tiles.uploading.store(false, Ordering::SeqCst);
    }
}

fn upload_refused(app: &App, who: &str, e: ApiError) -> ApiError {
    note_refused(app, who, "Local map file refused", "Local", &e);
    e
}

/// `PUT /api/viewitems/tileservers/local/file`: the body is the file. It is streamed to disk, checked, and takes
/// the place of the earlier one, which stays in use when this one is refused.
pub async fn upload(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, headers: HeaderMap, body: Body) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let refused = |e| upload_refused(&app, &who, e);
    if app.local_tiles.uploading.swap(true, Ordering::SeqCst) {
        return Err(refused(conflict("Another map file is being uploaded. Wait until it is in.")));
    }
    let upload = Uploading(app.clone());
    let gb = max_gb(&app);
    let part = app.local_tiles.folder.join(PART);
    let larger = format!("The file is larger than {gb} GB, the most the map file may be.");
    receive_upload(&headers, body, &part, &app.local_tiles.folder, gb << 30, UPLOAD_WITHIN, &larger).await.map_err(refused)?;
    let (to, by) = (app.clone(), who.clone());
    blocking(move || {
        let _upload = upload; // until the file is in place, also when the one who asked has gone
        install(&to, &by)
    })
    .await?;
    answer(app).await
}

/// Checks the part that arrived and puts it in the place of the file. The earlier file stays aside until the entry
/// is written: where that fails, it is back in use.
fn install(app: &App, who: &str) -> Result<(), ApiError> {
    let tiles = &app.local_tiles;
    let part = tiles.folder.join(PART);
    let info = open(&part).map(|o| o.info).map_err(|why| upload_refused(app, who, bad(why)))?;
    let _checking = tiles.checking();
    let _editing = app.store.editing();
    let mut file = tiles.lock();
    *file = Kept::default();
    tiles.smart.forget();
    let (path, aside) = (tiles.folder.join(FILE), tiles.folder.join(ASIDE));
    let not_placed = |e: std::io::Error| upload_refused(app, who, fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be put in place: {e}")));
    let had = path.is_file();
    if had {
        std::fs::rename(&path, &aside).map_err(not_placed)?;
    }
    drop_side_files(&path);
    let placed = std::fs::rename(&part, &path);
    drop_side_files(&part);
    if let Err(e) = placed {
        put_back(&path, &aside, had);
        return Err(not_placed(e));
    }
    let written = app.store.tile_server(LOCAL_TILES).ok_or_else(|| not_found("The Local entry")).and_then(|mut entry| {
        entry.kind = info.kind.to_string();
        entry.attribution = info.attribution.clone();
        kept(app.store.try_change_tile_servers(None, &mut [(&mut entry, KeyChange::Keep)]))
    });
    if written.is_err() {
        put_back(&path, &aside, had);
    } else {
        let _ = std::fs::remove_file(&aside); // there is none after a first upload; one that stays goes at the start
    }
    note(app, who, "Local map file uploaded", &format!("{}, zoom {} to {}", words(&info.name, info.bytes), info.min_zoom, info.max_zoom), &written);
    written
}

/// The earlier file back in its place; where there was none, the new one goes.
fn put_back(path: &Path, aside: &Path, had: bool) {
    let done = if had { std::fs::rename(aside, path) } else { std::fs::remove_file(path) };
    match done {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => crate::warn!("the local map file could not be put back {}", crate::log::kv("said", &e.to_string())),
        _ => {}
    }
}

/// `DELETE /api/viewitems/tileservers/local/file`: the file goes, and Local is off.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let from = app.clone();
    blocking(move || delete(&from, &who)).await?;
    answer(app).await
}

fn delete(app: &App, who: &str) -> Result<(), ApiError> {
    const DELETED: &str = "Local map file deleted";
    let tiles = &app.local_tiles;
    let path = tiles.folder.join(FILE);
    // Read before the locks, as it may take the check of the file. One that cannot be read is deleted all the same.
    let name = tiles.info().map(|i| i.name).unwrap_or_default();
    let _checking = tiles.checking();
    let _editing = app.store.editing();
    let mut file = tiles.lock();
    let refused = |e: ApiError| { note_refused(app, who, DELETED, "Local", &e); e };
    let bytes = std::fs::metadata(&path).map_err(|_| refused(fail(StatusCode::NOT_FOUND, NO_FILE)))?.len();
    *file = Kept::default();
    tiles.smart.forget();
    std::fs::remove_file(&path).map_err(|e| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The file could not be deleted: {e}"))))?;
    drop_side_files(&path);
    let _ = std::fs::remove_file(tiles.folder.join(ASIDE)); // so that the start cannot bring one back
    let mut entry = app.store.tile_server(LOCAL_TILES).ok_or_else(|| not_found("The Local entry"))?;
    (entry.active, entry.offered) = (false, false);
    entry.kind = "raster".into();
    entry.attribution = String::new();
    let written = kept(app.store.try_change_tile_servers(None, &mut [(&mut entry, KeyChange::Keep)]));
    note(app, who, DELETED, &words(&name, bytes), &written);
    written
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskedLimit {
    max_gb: u64,
}

/// `PUT /api/viewitems/tileservers/local/limit`: how large an uploaded file may be.
pub async fn limit(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<AskedLimit>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    const CHANGED: &str = "Local map size limit changed";
    if !(1..=MAX_GB_AT_MOST).contains(&asked.max_gb) {
        let e = bad(format!("The size limit is a whole number of GB from 1 to {MAX_GB_AT_MOST}."));
        note_refused(&app, &who, CHANGED, "Local", &e);
        return Err(e);
    }
    let before = max_gb(&app);
    if before != asked.max_gb {
        let written = kept(app.store.try_set_setting(LIMIT_KEY, &asked.max_gb.to_string()));
        note(&app, &who, CHANGED, &format!("{before} GB -> {} GB", asked.max_gb), &written);
        written?;
    }
    answer(app).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The count is what stops a body that says no length, or a false one.
    #[tokio::test]
    async fn a_body_is_written_only_as_far_as_the_limit_and_the_room_of_the_disk() {
        let to = std::env::temp_dir().join(format!("oxc-receive-{}.part", uuid::Uuid::new_v4().simple()));
        assert!(matches!(receive(Body::from(vec![0u8; 100]), &to, 99, u64::MAX).await, Err(Broke::TooLarge)));
        assert!(matches!(receive(Body::from(vec![0u8; 100]), &to, 100, 99).await, Err(Broke::NoRoom)));
        assert!(receive(Body::from(vec![0u8; 100]), &to, 100, 100).await.is_ok());
        assert_eq!(std::fs::metadata(&to).unwrap().len(), 100);
        let _ = std::fs::remove_file(to);
    }

    #[test]
    fn a_view_that_never_ends_is_stopped_when_its_time_is_over() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE VIEW tiles AS WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i AS zoom_level FROM n WHERE i < 0").unwrap();
        within(&mut db, Duration::from_millis(100)).unwrap();
        assert!(db.query_row("SELECT zoom_level FROM tiles", [], |r| r.get::<_, i64>(0)).is_err());
    }

    #[test]
    fn a_file_that_fails_its_check_is_checked_once_until_it_is_another() {
        let data = std::env::temp_dir().join(format!("oxc-local-check-{}", uuid::Uuid::new_v4().simple()));
        let tiles = LocalTiles::new(&data);
        std::fs::write(data.join("tiles").join(FILE), "no database").unwrap();
        for _ in 0..3 {
            assert_eq!(tiles.tile(0, 0, 0, None).err().map(|e| e.1["error"].clone()), Some(json!(UNREADABLE)));
            assert!(tiles.info().is_none());
        }
        assert_eq!(tiles.checks.load(Ordering::SeqCst), 1);
        std::fs::write(data.join("tiles").join(FILE), "another that is no database").unwrap();
        assert!(tiles.info().is_none() && tiles.info().is_none());
        assert_eq!(tiles.checks.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn a_cut_off_replacement_leaves_one_file_at_the_start() {
        let data = std::env::temp_dir().join(format!("oxc-local-aside-{}", uuid::Uuid::new_v4().simple()));
        let folder = data.join("tiles");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(ASIDE), "earlier").unwrap();
        LocalTiles::new(&data);
        assert_eq!(std::fs::read_to_string(folder.join(FILE)).unwrap(), "earlier", "there was no new file yet");
        std::fs::write(folder.join(ASIDE), "older").unwrap();
        LocalTiles::new(&data);
        assert!(!folder.join(ASIDE).exists());
        assert_eq!(std::fs::read_to_string(folder.join(FILE)).unwrap(), "earlier");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn the_uri_of_a_file_keeps_the_marks_of_its_path_out_of_the_query() {
        assert_eq!(immutable_uri(Path::new(r"C:\Map data\50% #1\local.mbtiles")).as_deref(), Some("file:///C:/Map%20data/50%25%20%231/local.mbtiles?immutable=1"));
        assert_eq!(immutable_uri(Path::new(r"\\server\share\local.mbtiles")).as_deref(), Some("file:////server/share/local.mbtiles?immutable=1"));
    }

    #[test]
    fn bounds_are_four_numbers_on_the_earth_or_left_out() {
        assert_eq!(bounds("9.5, 46.4,17.2,49.0"), Some([9.5, 46.4, 17.2, 49.0]));
        for none in ["", "1,2,3", "1,2,3,4,5", "a,2,3,4", "-181,0,0,1", "0,-91,1,1", "5,0,4,1", "0,2,1,1", "NaN,0,1,1"] {
            assert_eq!(bounds(none), None, "{none}");
        }
    }
}
