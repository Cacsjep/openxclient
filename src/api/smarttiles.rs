//! The map for Smart Client: the Smart Map of Milestone's Smart Client takes the address of an "OpenStreetMap server",
//! asks `<address>{z}/{x}/{y}.png` there and cannot sign in. Behind a switch that is off at first, the file of the Local
//! tile server (`localtiles.rs`) is read at an address that carries a secret key. A raster file gives its tiles as they
//! are; a vector file is drawn (`mapdraw.rs`), a block of up to 4×4 tiles at once, and the last blocks are kept in memory.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{OnceCell, Semaphore};

use super::localtiles::{answer, blocking, holds, out_of_file};
use super::tiles::{coordinates, from_file, invalid, respond};
use super::tileservers::CHANGES_A_MINUTE;
use super::xrules::{called_from, Callers};
use super::{bad, fail, kept, not_too_often, note, note_refused, peer_of, ApiError, App, Me, Who, R};
use crate::mapdraw::{self, Look};
use crate::xhttp;

const SETTING: &str = "tilesLocalExternal";
/// Requests in a minute from one address: whoever asks has no session.
const CALLS_A_MINUTE: u32 = 6000;
static CALLS: LazyLock<Mutex<Callers>> = LazyLock::new(Default::default);
/// The tiles of a raster file that are read at once, counted as of one user; no account name has a slash.
const READERS: &str = "smart client/";
const BLOCKS_KEPT: usize = 128;
/// Blocks drawn at once, each of which takes a processor and some 50 MB: half the processors, 2 to 6. A view of the
/// map needs several blocks at the same moment.
static DRAWING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new((std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(2, 6)));
const DRAWN_WITHIN: Duration = Duration::from_secs(30);
const NOTHING: &str = "There is nothing at this address.";
const STILL_DRAWN: &str = "The map is being drawn. Ask again in a moment.";
const NOT_DRAWN: &str = "The map could not be drawn.";

/// The switch and the key, one settings row.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct External {
    #[serde(default)]
    on: bool,
    /// 32 hex digits once it was switched on; kept while off, so that switching on gives the same address.
    #[serde(default)]
    key: String,
}

/// File (time of upload), look, zoom, and column and row of the block.
type Block = (i64, Look, u32, u32, u32);
/// The tiles of a block, row by row; empty until it is drawn.
type Pictures = Arc<OnceCell<Vec<Vec<u8>>>>;

/// What is held in memory for one service (`LocalTiles::smart`).
#[derive(Default)]
pub(super) struct Smart {
    /// The setting as it was last read or written, so that a tile does not ask the database. None until it was read.
    external: Mutex<Option<External>>,
    /// The blocks asked for last, the newest at the back.
    blocks: Mutex<VecDeque<(Block, Pictures)>>,
}

impl Smart {
    fn external(&self) -> MutexGuard<'_, Option<External>> {
        self.external.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn blocks(&self) -> MutexGuard<'_, VecDeque<(Block, Pictures)>> {
        self.blocks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The place of one block: all who ask for it at the same moment get the same one, so it is drawn once.
    fn block(&self, block: Block) -> Pictures {
        let mut all = self.blocks();
        let found = all.iter().position(|(b, _)| *b == block).and_then(|i| all.remove(i));
        let entry = found.unwrap_or_else(|| (block, Pictures::default()));
        let pictures = entry.1.clone();
        all.push_back(entry);
        while all.len() > BLOCKS_KEPT {
            all.pop_front();
        }
        pictures
    }

    /// The file is another or gone, or the address is off: no drawing is kept.
    pub(super) fn forget(&self) {
        self.blocks().clear();
    }
}

fn external(app: &App) -> Result<External, String> {
    // Held while the setting is read, so that an earlier value cannot replace a later one.
    let mut held = app.local_tiles.smart.external();
    if let Some(external) = held.as_ref() {
        return Ok(external.clone());
    }
    let read: External = app.store.try_setting(SETTING)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    *held = Some(read.clone());
    Ok(read)
}

/// What `viewitems/tileservers/local` says of it: the key only while it is on.
pub(super) fn shown(app: &App) -> Value {
    let external = external(app).unwrap_or_default();
    json!({ "on": external.on, "key": external.on.then_some(external.key) })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Asked {
    on: Option<bool>,
    new_key: Option<bool>,
}

#[derive(Clone, Copy)]
enum Wanted {
    On,
    Off,
    NewAddress,
}

/// `PUT /api/viewitems/tileservers/local/external`: `{"on": bool}` or `{"newKey": true}`.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let wanted = match (asked.on, asked.new_key) {
        (Some(true), None) => Wanted::On,
        (Some(false), None) => Wanted::Off,
        (None, Some(true)) => Wanted::NewAddress,
        _ => return Err(bad("Send either \"on\" or \"newKey\".")),
    };
    let from = app.clone();
    blocking(move || set(&from, &who, wanted)).await?;
    answer(app).await
}

fn set(app: &App, who: &str, wanted: Wanted) -> Result<(), ApiError> {
    let title = match wanted {
        Wanted::On => "Local map for Smart Client switched on",
        Wanted::Off => "Local map for Smart Client switched off",
        Wanted::NewAddress => "New address of the local map for Smart Client",
    };
    let refused = |e: ApiError| {
        note_refused(app, who, title, "Local", &e);
        e
    };
    // Asked before `editing`: it may take the check of the file.
    if matches!(wanted, Wanted::On) && app.local_tiles.shape().is_err() {
        return Err(refused(bad("Upload a map file first.")));
    }
    let new_key = || xhttp::new_key().map_err(|said| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, said)));
    let _editing = app.store.editing();
    let before = external(app).map_err(|said| refused(fail(StatusCode::INTERNAL_SERVER_ERROR, said)))?;
    let mut after = before.clone();
    match wanted {
        Wanted::On => {
            after.on = true;
            if !xhttp::is_key(&after.key) {
                after.key = new_key()?;
            }
        }
        Wanted::Off => after.on = false,
        Wanted::NewAddress if before.on => after.key = new_key()?,
        Wanted::NewAddress => return Err(refused(bad("Allow the use in Smart Client first."))),
    }
    if after == before {
        return Ok(());
    }
    let written = serde_json::to_string(&after).map_err(|e| e.to_string()).and_then(|v| app.store.try_set_setting(SETTING, &v));
    let written = kept(written);
    if written.is_ok() {
        if !after.on {
            app.local_tiles.smart.forget();
        }
        *app.local_tiles.smart.external() = Some(after);
    }
    note(app, who, title, "Local", &written);
    written
}

/// A raster file without a tile at a place is a 404 here: the 410 is a word to the map of our own page.
fn not_here(e: ApiError) -> ApiError {
    if e.0 == StatusCode::GONE { ApiError(StatusCode::NOT_FOUND, e.1) } else { e }
}

/// `GET /api/tiles/{key}/{look}/{z}/{x}/{y}.png`: one tile of the Local file, for who has the key. No session, no
/// cookie is read (`admit`). The look, `light` or `dark`, is that of a vector file.
pub async fn tile(State(app): State<App>, Path((key, look, z, x, file)): Path<(String, String, String, String, String)>, request: Request) -> Result<Response, ApiError> {
    let (parts, _) = request.into_parts();
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| peer_of(&c.0)).unwrap_or_default();
    if !called_from(&mut CALLS.lock().unwrap_or_else(|e| e.into_inner()), &peer, CALLS_A_MINUTE, Instant::now()) {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"));
    }
    let external = external(&app).unwrap_or_default();
    let right = external.on && xhttp::is_key(&key) && xhttp::same(key.as_bytes(), external.key.as_bytes());
    let drawn_as = match look.as_str() {
        "light" => Some(Look::Light),
        "dark" => Some(Look::Dark),
        _ => None,
    };
    // One answer for an unknown key, a switch that is off and a look there is not.
    let Some(drawn_as) = drawn_as.filter(|_| right) else { return Err(fail(StatusCode::NOT_FOUND, NOTHING)) };
    let (z, x, y) = file.strip_suffix(".png").and_then(|y| coordinates(&z, &x, y)).ok_or_else(invalid)?;
    let from = app.clone();
    let (vector, stamp) = blocking(move || from.local_tiles.shape()).await?;
    if !vector {
        return from_file(&app, READERS, &parts.headers, move |file, held| file.tile(z, x, y, held).map_err(not_here)).await;
    }
    // The version too: an update of the service may draw another way while the file stays.
    let etag = format!("\"{stamp}-{look}-{}\"", env!("CARGO_PKG_VERSION"));
    if holds(parts.headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()), &etag) {
        return Ok(respond(out_of_file(&etag, StatusCode::NOT_MODIFIED, "image/png", vec![])));
    }
    let (bx, by) = (x / 4, y / 4);
    let block = app.local_tiles.smart.block((stamp, drawn_as, z, bx, by));
    let pictures = tokio::time::timeout(DRAWN_WITHIN, block.get_or_try_init(|| draw(app.clone(), drawn_as, z, bx, by)))
        .await
        .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, STILL_DRAWN))??;
    let picture = pictures.get(((y % 4) * mapdraw::side(z) + x % 4) as usize).cloned().ok_or_else(|| fail(StatusCode::INTERNAL_SERVER_ERROR, NOT_DRAWN))?;
    Ok(respond(out_of_file(&etag, StatusCode::OK, "image/png", picture)))
}

/// Why a block is not drawn, said once in the log until one is drawn again.
fn not_drawn(why: &str) -> ApiError {
    crate::log::trouble("maps", "smart tiles", &format!("the map for Smart Client could not be drawn {}", crate::log::kv("why", why)));
    fail(StatusCode::INTERNAL_SERVER_ERROR, NOT_DRAWN)
}

/// Reads the tiles of a block and draws it. The place among the drawings goes with the work, which runs on when the
/// request is dropped.
async fn draw(app: App, look: Look, z: u32, bx: u32, by: u32) -> Result<Vec<Vec<u8>>, ApiError> {
    let place = DRAWING.acquire().await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, NOT_DRAWN))?;
    tokio::task::spawn_blocking(move || -> Result<Vec<Vec<u8>>, ApiError> {
        let _place = place;
        let sources = app.local_tiles.sources(z, bx, by)?;
        let pictures = mapdraw::block(look, z, bx, by, &sources).map_err(|why| not_drawn(&why))?;
        crate::log::recovered("maps", "smart tiles", "the map for Smart Client");
        Ok(pictures)
    })
    .await
    .unwrap_or_else(|_| Err(not_drawn("the drawing stopped unexpectedly")))
}
