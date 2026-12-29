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
/// Blocks that were asked for, and apart from them those only drawn ahead: these never push out what was looked at.
const BLOCKS_KEPT: usize = 160;
const AHEAD_KEPT: usize = 176;
/// Blocks drawn at once, each of which takes a processor and some 50 MB: half the processors, 2 to 4. A view of the
/// map needs several blocks at the same moment, but GDI makes them wait for each other: 24 blocks took 6.2 s one by one,
/// 1.9 s with 4 at once, 2.3 s with 6 and 3.4 s with 12.
static DRAWING: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(drawings()));
/// Blocks drawn at once that nobody asked for yet (`draw_ahead`): one place stays free for a request.
static AHEAD: LazyLock<Semaphore> = LazyLock::new(|| Semaphore::new(drawings() - 1));
/// Blocks asked for within this time of the last one are what the Smart Client shows.
const VIEW: Duration = Duration::from_secs(3);
/// The blocks of a view, the last ones asked for, that are looked at for what to draw ahead, and the most of a wider
/// level. With `WIDER` levels and the 4 closer ones of each block all fits into `AHEAD_KEPT`, or drawing ahead would
/// push out its own work and never end.
const VIEW_BLOCKS: usize = 24;
const WIDER: u32 = 3;
const DRAWN_WITHIN: Duration = Duration::from_secs(30);
const NOTHING: &str = "There is nothing at this address.";
const STILL_DRAWN: &str = "The map is being drawn. Ask again in a moment.";
const NOT_DRAWN: &str = "The map could not be drawn.";

fn drawings() -> usize {
    (std::thread::available_parallelism().map_or(2, |n| n.get()) / 2).clamp(2, 4)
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

/// The blocks in this one, one zoom level closer.
fn closer(&(stamp, look, z, bx, by): &Block) -> Vec<Block> {
    if z >= mapdraw::ZOOM_AT_MOST {
        return vec![];
    }
    let end = across(z + 1);
    let all = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, y)| (bx * 2 + x, by * 2 + y));
    all.into_iter().filter(|&(x, y)| x < end && y < end).map(|(x, y)| (stamp, look, z + 1, x, y)).collect()
}

/// A view of the same size around the same middle, some zoom levels wider: it shows more than the blocks this view
/// lies in. The blocks nearest to the middle, at most `VIEW_BLOCKS`.
fn wider(view: &[Block], (x, y): (f64, f64), levels: u32) -> Vec<Block> {
    let Some(&(stamp, look, z, ..)) = view.first() else { return vec![] };
    let Some(z) = z.checked_sub(levels) else { return vec![] };
    let end = across(z);
    // From the first to the last block that a view as wide as `of` touches around `at`.
    let touched = |at: f64, of: fn(&Block) -> u32| {
        let (low, high) = view.iter().map(of).fold((u32::MAX, 0), |(low, high), b| (low.min(b), high.max(b)));
        let half = f64::from(high - low + 1) / 2.0;
        let at = at * f64::from(end);
        // Below 0 becomes 0.
        (at - half) as u32..=((at + half) as u32).min(end - 1)
    };
    let (columns, rows) = (touched(x, |b| b.3), touched(y, |b| b.4));
    let mut all: Vec<Block> = rows.take(VIEW_BLOCKS).flat_map(|by| columns.clone().take(VIEW_BLOCKS).map(move |bx| (stamp, look, z, bx, by))).collect();
    all.sort_by(|a, b| far(a, (x, y)).total_cmp(&far(b, (x, y))));
    all.truncate(VIEW_BLOCKS);
    all
}

fn far(block: &Block, (x, y): (f64, f64)) -> f64 {
    let at = middle(block);
    (at.0 - x).hypot(at.1 - y)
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

    /// The next block to draw before it is asked for, around the view asked for last: one level wider first, then one
    /// closer; for somebody who is zooming out all the wider levels before the closer one. Each from the middle
    /// outwards. None when all of them are there.
    fn ahead(&self) -> Option<(Block, Pictures)> {
        let mut all = self.blocks();
        let mut asked: Vec<(Instant, Block)> = all.iter().filter_map(|k| Some((k.asked?, k.block))).collect();
        asked.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let &(last, (stamp, look, z, ..)) = asked.first()?;
        let zooming_out = asked.iter().find(|(_, b)| b.2 != z).is_some_and(|(_, b)| b.2 > z);
        let shown = |(at, b): &&(Instant, Block)| (b.0, b.1, b.2) == (stamp, look, z) && last.duration_since(*at) < VIEW;
        // The newest: what is drawn ahead pushes none of them out, so the view stays the same until it is done.
        let view: Vec<Block> = asked.iter().filter(shown).take(VIEW_BLOCKS).map(|(_, b)| *b).collect();
        let count = view.len() as f64;
        let at = view.iter().map(middle).fold((0.0, 0.0), |sum, at| (sum.0 + at.0 / count, sum.1 + at.1 / count));
        let mut nearer: Vec<Block> = view.iter().flat_map(closer).collect();
        nearer.sort_by(|a, b| far(a, at).total_cmp(&far(b, at)));
        let mut levels: Vec<Vec<Block>> = (1..=WIDER).map(|levels| wider(&view, at, levels)).collect();
        levels.insert(if zooming_out { levels.len() } else { 1 }, nearer);
        let block = levels.into_iter().flatten().find(|b| !all.iter().any(|k| k.block == *b))?;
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
    let ahead = kept.asked.is_none();
    all.push_back(kept);
    let same = |k: &Kept| k.asked.is_none() == ahead;
    if all.iter().filter(|k| same(k)).count() > if ahead { AHEAD_KEPT } else { BLOCKS_KEPT } {
        if let Some(oldest) = all.iter().position(same) {
            all.remove(oldest);
        }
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
        std::iter::from_fn(|| smart.ahead()).take(1000).map(|(block, _)| block).collect()
    }

    /// Somebody looks at 3 by 3 blocks.
    fn look_at(smart: &Smart, z: u32, (x, y): (u32, u32), at: Instant) {
        for i in 0..9 {
            smart.block((1, Look::Light, z, x + i % 3, y + i / 3), at);
        }
    }

    #[test]
    fn what_a_zoom_shows_next_is_drawn_around_the_last_view() {
        let smart = Smart::default();
        assert!(smart.ahead().is_none(), "nobody looked at anything");
        let start = Instant::now();
        look_at(&smart, 9, (2, 2), start);
        look_at(&smart, 10, (100, 60), start + VIEW * 2);
        let ahead = all_ahead(&smart);
        let level = |z: u32| ahead.iter().filter(|b| b.2 == z).copied().collect::<Vec<_>>();
        assert_eq!(level(11).len(), 36);
        // A view of this size one level wider, not only the 4 blocks this one lies in.
        for (x, y) in (0..9).map(|i| (49 + i % 3, 29 + i / 3)) {
            assert!(level(9).contains(&(1, Look::Light, 9, x, y)), "{x} {y}: {ahead:?}");
        }
        let order: Vec<u32> = ahead.iter().map(|b| b.2).fold(vec![], |mut all, z| { if all.last() != Some(&z) { all.push(z) } all });
        assert_eq!(order, [9, 11, 8, 7]);
        assert!(level(11)[..4].iter().all(|b| (202..=203).contains(&b.3) && (122..=123).contains(&b.4)), "from the middle: {ahead:?}");
        let block = level(11)[0];
        assert!(smart.block(block, start + VIEW * 3).1, "drawn ahead is not asked for");
        assert!(!smart.block(block, start + VIEW * 3).1);
    }

    #[test]
    fn who_zooms_out_gets_the_wider_levels_first() {
        let smart = Smart::default();
        let start = Instant::now();
        look_at(&smart, 11, (200, 120), start);
        look_at(&smart, 10, (100, 60), start + VIEW);
        let first: Vec<u32> = all_ahead(&smart).iter().map(|b| b.2).collect();
        assert!(first.is_sorted_by(|a, b| a >= b || *b == 11), "{first:?}");
        assert_eq!((first[0], first.last()), (9, Some(&11)));
    }

    #[test]
    fn drawing_ahead_ends_for_the_largest_view_and_at_the_ends_of_the_zoom() {
        let now = Instant::now();
        let smart = Smart::default();
        for i in 0..BLOCKS_KEPT as u32 {
            smart.block((1, Look::Dark, 12, 300 + i % 16 * 3, 300 + i / 16 * 3), now);
        }
        assert!(all_ahead(&smart).len() <= AHEAD_KEPT);
        assert_eq!(smart.blocks().iter().filter(|k| k.asked.is_some()).count(), BLOCKS_KEPT, "what was looked at stays");
        for (z, x) in [(0, 0), (1, 0), (2, 0), (3, 1), (mapdraw::ZOOM_AT_MOST, (1 << mapdraw::ZOOM_AT_MOST) / 4 - 1)] {
            let smart = Smart::default();
            smart.block((1, Look::Dark, z, x, x), now);
            let ahead = all_ahead(&smart);
            assert!(!ahead.is_empty() && ahead.iter().all(|b| b.2 <= mapdraw::ZOOM_AT_MOST && b.3 < across(b.2) && b.4 < across(b.2)), "{z}: {ahead:?}");
        }
    }
}
