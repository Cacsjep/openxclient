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
const BLOCKS_KEPT: usize = 192;
/// Blocks drawn at once, each of which takes a processor and some 50 MB: half the processors, 2 to 6. A view of the
/// map needs several blocks at the same moment.
static DRAWING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(drawings()));
/// Blocks drawn at once that nobody asked for yet (`draw_ahead`): half of the places, so that a request finds one.
static AHEAD: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(drawings() / 2));
/// Blocks asked for within this time of the last one are what the Smart Client shows.
const VIEW: Duration = Duration::from_secs(3);
/// The blocks of a view, the last ones asked for, that are looked at for what to draw ahead. Each has 4 closer ones and a wider one: all of
/// them together fit into `BLOCKS_KEPT`, or drawing ahead would push out its own work and never end.
const VIEW_BLOCKS: usize = 24;
const DRAWN_WITHIN: Duration = Duration::from_secs(30);
const NOTHING: &str = "There is nothing at this address.";
const STILL_DRAWN: &str = "The map is being drawn. Ask again in a moment.";
const NOT_DRAWN: &str = "The map could not be drawn.";

fn drawings() -> usize {
    (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(2, 6)
}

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

struct Kept {
    block: Block,
    pictures: Pictures,
    /// When a tile of it was last asked for; None while it was only drawn ahead.
    asked: Option<Instant>,
}

/// Blocks of a zoom level in one direction.
fn across(z: u32) -> u32 {
    (1 << z) / mapdraw::side(z)
}

/// What a zoom from this block may show next: the block it lies in one level wider, and those in it one level closer.
fn beside((stamp, look, z, bx, by): Block) -> Vec<Block> {
    let mut all = vec![];
    if z > 0 {
        all.push((stamp, look, z - 1, bx / 2, by / 2));
    }
    if z < mapdraw::ZOOM_AT_MOST {
        let end = across(z + 1);
        let closer = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| (bx * 2 + x, by * 2 + y));
        all.extend(closer.into_iter().filter(|&(x, y)| x < end && y < end).map(|(x, y)| (stamp, look, z + 1, x, y)));
    }
    all
}

/// The middle of a block, the whole map being 1 wide.
fn middle(&(_, _, z, bx, by): &Block) -> (f64, f64) {
    let across = f64::from(across(z));
    ((f64::from(bx) + 0.5) / across, (f64::from(by) + 0.5) / across)
}

/// What is held in memory for one service (`LocalTiles::smart`).
#[derive(Default)]
pub(super) struct Smart {
    /// The setting as it was last read or written, so that a tile does not ask the database. None until it was read.
    external: Mutex<Option<External>>,
    /// The blocks asked for last, the newest at the back.
    blocks: Mutex<VecDeque<Kept>>,
}

impl Smart {
    fn external(&self) -> MutexGuard<'_, Option<External>> {
        self.external.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn blocks(&self) -> MutexGuard<'_, VecDeque<Kept>> {
        self.blocks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The place of one block: all who ask for it at the same moment get the same one, so it is drawn once. Also
    /// whether nobody asked for it before.
    fn block(&self, block: Block, now: Instant) -> (Pictures, bool) {
        let mut all = self.blocks();
        let found = all.iter().position(|k| k.block == block).and_then(|i| all.remove(i));
        let first = found.as_ref().is_none_or(|k| k.asked.is_none());
        let pictures = found.map(|k| k.pictures).unwrap_or_default();
        keep(&mut all, Kept { block, pictures: pictures.clone(), asked: Some(now) });
        (pictures, first)
    }

    /// The next block to draw before it is asked for: around the view asked for last, the wider level first (few
    /// blocks), then the closer one from the middle outwards. None when all of them are there.
    fn ahead(&self) -> Option<(Block, Pictures)> {
        let mut all = self.blocks();
        let (last, (stamp, look, z, ..)) = all.iter().filter_map(|k| Some((k.asked?, k.block))).max_by_key(|(asked, _)| *asked)?;
        let shown = |k: &&Kept| (k.block.0, k.block.1, k.block.2) == (stamp, look, z) && k.asked.is_some_and(|at| last.duration_since(at) < VIEW);
        // From the newest on: what is drawn ahead cannot push these out, so the view stays the same until it is done.
        let view: Vec<Block> = all.iter().rev().filter(shown).take(VIEW_BLOCKS).map(|k| k.block).collect();
        let count = view.len() as f64;
        let (x, y) = view.iter().map(middle).fold((0.0, 0.0), |sum, at| (sum.0 + at.0 / count, sum.1 + at.1 / count));
        let far = |block: &Block| {
            let at = middle(block);
            (at.0 - x).hypot(at.1 - y)
        };
        let missing = view.into_iter().flat_map(beside).filter(|b| !all.iter().any(|k| k.block == *b));
        let block = missing.min_by(|a, b| a.2.cmp(&b.2).then(far(a).total_cmp(&far(b))))?;
        let pictures = Pictures::default();
        keep(&mut all, Kept { block, pictures: pictures.clone(), asked: None });
        Some((block, pictures))
    }

    /// The file is another or gone, or the address is off: no drawing is kept.
    pub(super) fn forget(&self) {
        self.blocks().clear();
    }
}

fn keep(all: &mut VecDeque<Kept>, kept: Kept) {
    all.push_back(kept);
    while all.len() > BLOCKS_KEPT {
        all.pop_front();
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
    let (block, first) = app.local_tiles.smart.block((stamp, drawn_as, z, bx, by), Instant::now());
    let pictures = tokio::time::timeout(DRAWN_WITHIN, block.get_or_try_init(|| draw(app.clone(), drawn_as, z, bx, by)))
        .await
        .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, STILL_DRAWN))??;
    if first {
        draw_ahead(&app);
    }
    let picture = pictures.get(((y % 4) * mapdraw::side(z) + x % 4) as usize).cloned().ok_or_else(|| fail(StatusCode::INTERNAL_SERVER_ERROR, NOT_DRAWN))?;
    Ok(respond(out_of_file(&etag, StatusCode::OK, "image/png", picture)))
}

/// A zoom asks for blocks nobody saw yet, all at once: they are drawn while the view before it is looked at. Ends when
/// everything around the view asked for last is there; at most `AHEAD` of these run.
fn draw_ahead(app: &App) {
    let Ok(place) = AHEAD.try_acquire() else { return };
    let app = app.clone();
    crate::log::spawn(async move {
        let _place = place;
        while let Some(((_, look, z, bx, by), pictures)) = app.local_tiles.smart.ahead() {
            // `not_drawn` has said it in the log, and who asks for the block has it drawn again.
            if pictures.get_or_try_init(|| draw(app.clone(), look, z, bx, by)).await.is_err() {
                return;
            }
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn all_ahead(smart: &Smart) -> Vec<Block> {
        std::iter::from_fn(|| smart.ahead()).take(BLOCKS_KEPT * 2).map(|(block, _)| block).collect()
    }

    #[test]
    fn what_a_zoom_shows_next_is_drawn_around_the_last_view() {
        let smart = Smart::default();
        assert!(smart.ahead().is_none(), "nobody looked at anything");
        let start = Instant::now();
        // An earlier view elsewhere, then one of 3 by 3 blocks.
        smart.block((1, Look::Light, 9, 2, 2), start);
        for (x, y) in (0..9).map(|i| (100 + i % 3, 60 + i / 3)) {
            assert!(smart.block((1, Look::Light, 10, x, y), start + VIEW * 2).1);
        }
        let ahead = all_ahead(&smart);
        assert_eq!(ahead.len(), 4 + 36);
        assert!(ahead[..4].iter().all(|b| b.2 == 9), "the wider level first: {ahead:?}");
        assert!(ahead[4..8].iter().all(|b| b.2 == 11 && (202..=203).contains(&b.3) && (122..=123).contains(&b.4)), "then from the middle: {ahead:?}");
        let (_, first) = smart.block(ahead[4], start + VIEW * 3);
        assert!(first, "drawn ahead is not asked for");
        assert!(!smart.block(ahead[4], start + VIEW * 3).1);
    }

    #[test]
    fn drawing_ahead_ends_for_the_largest_view_and_at_the_ends_of_the_zoom() {
        let now = Instant::now();
        let smart = Smart::default();
        for i in 0..BLOCKS_KEPT as u32 {
            smart.block((1, Look::Dark, 12, 300 + i % 16 * 3, 300 + i / 16 * 3), now);
        }
        assert!(all_ahead(&smart).len() <= VIEW_BLOCKS * 5);
        assert_eq!(beside((1, Look::Dark, 0, 0, 0)), [(1, Look::Dark, 1, 0, 0)]);
        assert_eq!(beside((1, Look::Dark, 1, 0, 0)), [(1, Look::Dark, 0, 0, 0), (1, Look::Dark, 2, 0, 0)]);
        assert_eq!(beside((1, Look::Dark, mapdraw::ZOOM_AT_MOST, 9, 9)), [(1, Look::Dark, mapdraw::ZOOM_AT_MOST - 1, 4, 4)]);
    }
}
