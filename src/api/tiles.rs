//! The one way the page gets the pictures of a geographic map: a tile by (server id, z, x, y) and the assets of a
//! vector style by name. The page never calls a provider, and never names an address or holds a key: the service reads
//! the entry of the settings (`tileservers.rs`), puts the key into the address and fetches (owner's decision, 2026-12-18).
//!
//! **Nothing is stored and nothing is fetched ahead**: every request is one call to the provider, its answer passed on
//! with the provider's own `Cache-Control` and `ETag` (a browser may keep a tile as the provider allows). No redirect is
//! followed, the certificate is checked (unless the entry says otherwise), a call has a time limit and a size limit, each
//! user has a few at once, and a name that resolves to this computer or a link-local address is not called. A server of
//! the customer's own network may be named; a name that changes its address still has to show a certificate for it.

use std::collections::HashMap;
use std::io::Read;
use std::net::SocketAddr;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::Response;
use axum::{Extension, Json};
use serde_json::{json, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

use super::tileservers::{encoded, fill, loopback, may_be_called, own_address, Own};
use super::{fail, not_found, not_too_often, ApiError, App, LocalTiles, Me, R};
use crate::models::TileServer;

/// The deepest zoom of a tile, as maps of the web have it.
pub(super) const ZOOM_AT_MOST: u32 = 22;
/// The largest answer of a provider that is passed on.
pub(super) const BYTES_AT_MOST: usize = 2 * 1024 * 1024;
const CALL_WITHIN: Duration = Duration::from_secs(10);
const CONNECT_WITHIN: Duration = Duration::from_secs(5);
const RESOLVE_WITHIN: Duration = Duration::from_secs(5);
/// Tiles and assets one user gets in a minute: a map fills with some tens of tiles and fills again at every move
/// (measured: lively panning and zooming of one map asks for about 900 a minute).
const TILES_A_MINUTE: u32 = 3000;
const ASSETS_A_MINUTE: u32 = 600;
/// Calls to providers at once, of one user and of all.
const AT_ONCE_PER_USER: usize = 16;
const AT_ONCE_ALL: usize = 64;
/// How long a request waits for a place before it is refused (a map asks for tens of tiles together).
const SLOT_WAIT: Duration = Duration::from_secs(5);
/// The longest a tile may be kept by the browser, whatever the provider says: an entry changed or deleted by an
/// administrator, or another user of the same browser, must not be served old tiles for long.
pub(super) const KEEP_AT_MOST: u64 = 3600;
/// What a search may ask: characters of the text, results passed on, searches a minute for one user.
const SEARCH_AT_MOST: usize = 200;
const RESULTS_AT_MOST: usize = 8;
const SEARCHES_A_MINUTE: u32 = 30;
const BASE_A_MINUTE: u32 = 120;
const NOT_IN_USE: &str = "This tile server is not in use.";
const TOO_MANY: &str = "Too many tiles are being fetched at once. Wait a moment";
const ASSETS: [&str; 5] = ["style", "sprite.json", "sprite.png", "sprite@2x.json", "sprite@2x.png"];

/// Marks an answer whose `Cache-Control` is the provider's: the guard leaves it as it is (otherwise it says `no-store`).
#[derive(Clone)]
pub struct KeepCache;

// ---------- the one client

/// Resolves a name to the addresses of it that may be called.
struct Reachable;

/// The addresses of `host` that may be called (the call itself goes to what this answered, so a name cannot lead elsewhere
/// by changing between the check and the call). Loopback only for `localhost`, whose port `may_be_called` has checked. The
/// name of this computer has link-local addresses beside its own: they are left out.
pub async fn resolve(host: &str) -> Result<Vec<SocketAddr>, String> {
    let mut found: Vec<SocketAddr> = tokio::time::timeout(RESOLVE_WITHIN, tokio::net::lookup_host((host, 0))).await.map_err(|_| "the name did not resolve in time".to_string())?.map_err(|_| "the name does not resolve".to_string())?.collect();
    if found.is_empty() {
        return Err("the name does not resolve".into());
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let here = loopback(&name) && name.parse::<std::net::IpAddr>().is_err();
    found.retain(|a| if here { a.ip().to_canonical().is_loopback() } else { super::tileservers::may_be_reached(a.ip()) });
    if found.is_empty() {
        return Err("the name leads to no address of a tile server".into());
    }
    Ok(found)
}

impl reqwest::dns::Resolve for Reachable {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            let found = resolve(&host).await?;
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Two clients, one that checks certificates and one that takes any (an entry with `allow_untrusted`): they share no connection.
static CLIENTS: LazyLock<[Option<reqwest::Client>; 2]> = LazyLock::new(|| [false, true].map(client_of));

fn client_of(allow_untrusted: bool) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(allow_untrusted)
        .danger_accept_invalid_hostnames(allow_untrusted)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(CALL_WITHIN)
        .connect_timeout(CONNECT_WITHIN)
        // A proxy would resolve the name itself and so go past the check of `Reachable`.
        .no_proxy()
        .dns_resolver(std::sync::Arc::new(Reachable))
        .user_agent("OpenXClient")
        .build()
        .ok()
}

// ---------- how many at once

/// One semaphore per user (forgotten when nobody holds or waits for it) and one for all: tokio's semaphores wait in
/// order, so a request that came first gets the first free place.
static BUSY: LazyLock<Mutex<HashMap<String, Arc<Semaphore>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ALL_BUSY: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(AT_ONCE_ALL)));

/// A place among the calls to providers; given back when dropped.
struct Slot {
    _user: OwnedSemaphorePermit,
    _all: OwnedSemaphorePermit,
}

impl Slot {
    /// A place, waiting in turn for one to be free for at most `within`.
    async fn wait_for(user: &str, within: Duration) -> Option<Slot> {
        let mine = {
            let mut all = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            all.retain(|_, s| Arc::strong_count(s) > 1 || s.available_permits() < AT_ONCE_PER_USER);
            all.entry(user.to_lowercase()).or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE_PER_USER))).clone()
        };
        tokio::time::timeout(within, async {
            let _user = mine.acquire_owned().await.ok()?;
            let _all = ALL_BUSY.clone().acquire_owned().await.ok()?;
            Some(Slot { _user, _all })
        })
        .await
        .ok()
        .flatten()
    }
}

/// The task of a call, ended when the request that waits for it is dropped (the browser went away): its place is
/// given back with it.
struct EndsWithRequest<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for EndsWithRequest<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ---------- what is asked, what is accepted

/// A whole number of at most eight digits: no sign, no space.
fn whole(text: &str) -> Option<u32> {
    (!text.is_empty() && text.len() <= 8 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

/// The tile `z/x/y` of the request, when it lies on the map: zoom 0 to 22, and column and row below 2^zoom.
pub fn coordinates(z: &str, x: &str, y: &str) -> Option<(u32, u32, u32)> {
    let (z, x, y) = (whole(z)?, whole(x)?, whole(y)?);
    (z <= ZOOM_AT_MOST && x < (1u32 << z) && y < (1u32 << z)).then_some((z, x, y))
}

/// What an answer must be for what was asked, and what it is called when it is passed on.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Expect {
    Raster,
    Vector,
    Json,
    /// The JSON of a style, passed on without the addresses in it.
    Style,
    Png,
}

impl Expect {
    /// The type the answer is passed on as, when the provider's is one of those this may be. Nothing else comes out of
    /// the service: a page from a provider could not be shown from the origin of the service.
    fn accepts(self, content_type: &str) -> Option<&'static str> {
        let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        match (self, ct.as_str()) {
            (Expect::Raster, "image/png") | (Expect::Png, "image/png") => Some("image/png"),
            (Expect::Raster, "image/jpeg" | "image/jpg") => Some("image/jpeg"),
            (Expect::Raster, "image/webp") => Some("image/webp"),
            (Expect::Raster, "image/avif") => Some("image/avif"),
            (Expect::Vector, "application/x-protobuf" | "application/protobuf" | "application/vnd.mapbox-vector-tile" | "application/octet-stream" | "binary/octet-stream") => Some("application/x-protobuf"),
            (Expect::Json | Expect::Style, "application/json" | "text/json" | "text/plain" | "application/octet-stream") => Some("application/json"),
            _ => None,
        }
    }
}

/// A `Cache-Control` of the provider as it is passed on: one line of plain characters, of its directives only
/// `private`, `no-cache`, `no-store` and `max-age` / `s-maxage` (capped), and `public` made `private` (what is answered
/// to a signed-in user is not for a cache between). Others (`stale-while-revalidate`, `immutable`...) are dropped.
pub fn cache_control(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.len() > 200 || !value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return None;
    }
    let capped = |t: &str, name: &str| -> Option<String> {
        let (n, v) = t.split_once('=')?;
        let v = v.trim().trim_matches('"');
        // A number too large to read is the most; what is no number of seconds ("-1") allows nothing to be kept.
        let seconds = if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) { v.parse::<u64>().map_or(KEEP_AT_MOST, |s| s.min(KEEP_AT_MOST)) } else { 0 };
        n.trim().eq_ignore_ascii_case(name).then(|| format!("{name}={seconds}"))
    };
    let mut tokens: Vec<String> = vec![];
    for t in value.split(',').map(str::trim) {
        let kept = match t.to_ascii_lowercase().as_str() {
            "public" | "private" => Some("private".to_string()),
            "no-cache" | "no-store" => Some(t.to_ascii_lowercase()),
            _ => capped(t, "max-age").or_else(|| capped(t, "s-maxage")),
        };
        if let Some(k) = kept.filter(|k| !tokens.contains(k)) {
            tokens.push(k);
        }
    }
    (!tokens.is_empty()).then(|| tokens.join(", "))
}

/// An `ETag` as it is passed on (and as the browser's `If-None-Match` is sent on): visible characters, not long.
fn validator(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 200 && value.bytes().all(|b| (0x21..0x7f).contains(&b) || b == b' ')).then_some(value)
}

/// The entries a map may draw from: the active one first, then those a user may choose, by name. Without an active one there is none.
fn base_maps(mut all: Vec<TileServer>) -> Vec<TileServer> {
    if !all.iter().any(|t| t.active) {
        return vec![];
    }
    all.retain(|t| t.active || t.offered);
    all.sort_by_key(|t| (!t.active, t.name.to_lowercase()));
    all
}

/// The entry the page asked for, when it is in use (`base_maps`).
fn in_use(app: &App, id: &str) -> Result<TileServer, ApiError> {
    let id = Uuid::parse_str(id).map_err(|_| not_found("This tile server"))?;
    base_maps(app.store.tile_servers()).into_iter().find(|t| t.id == id).ok_or_else(|| fail(StatusCode::NOT_FOUND, NOT_IN_USE))
}

// ---------- the call

pub(super) struct Fetched {
    pub(super) status: StatusCode,
    pub(super) content_type: &'static str,
    pub(super) body: Vec<u8>,
    pub(super) cache_control: Option<String>,
    pub(super) etag: Option<String>,
}

/// A provider's 204 is a tile with nothing in it (an empty vector tile has no content type): passed on empty.
fn empty_answer(status: StatusCode, expect: Expect) -> bool {
    status == StatusCode::NO_CONTENT && !matches!(expect, Expect::Json | Expect::Style)
}

/// A word for the log about why no tile came: never the address (it may hold the key), never the provider's text.
fn said_once(entry: &TileServer, why: &str) {
    crate::log::trouble("maps", &format!("tiles {}", entry.id), &format!("a tile server gave no tile {} {}", crate::log::kv("name", &entry.name), crate::log::kv("why", why)));
}

/// Replaces `key` (and its encoded form) in every text of a JSON value: a style that repeats it is passed on without it.
fn without_key(v: &mut Value, key: &str) {
    match v {
        Value::String(s) => {
            for secret in [key.to_string(), encoded(key)] {
                if !secret.is_empty() && s.contains(&secret) {
                    *s = s.replace(&secret, "");
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| without_key(x, key)),
        Value::Object(o) => o.values_mut().for_each(|x| without_key(x, key)),
        _ => {}
    }
}

/// Takes the provider's addresses out of a style. The page puts its own in their place (`mapmath.restyle`) and needs to
/// know only that a source is a vector one and that there are glyphs and a sprite.
fn without_addresses(style: &mut Value) {
    for source in style.get_mut("sources").and_then(Value::as_object_mut).into_iter().flat_map(|s| s.values_mut()).filter_map(Value::as_object_mut) {
        source.retain(|k, v| !matches!(k.as_str(), "url" | "urls" | "tiles") && !(k == "data" && v.is_string()));
    }
    for part in ["glyphs", "sprite"] {
        if let Some(v) = style.get_mut(part) {
            *v = match v {
                Value::String(s) if !s.is_empty() => json!("given"),
                Value::Array(_) => json!(["given"]),
                _ => Value::Null,
            };
        }
    }
}

/// The content of a gzip body, at most `BYTES_AT_MOST` of it: nothing past that is unpacked.
fn unpacked(body: &[u8]) -> Result<Vec<u8>, Unpack> {
    let mut out = vec![];
    flate2::read::MultiGzDecoder::new(body).take(BYTES_AT_MOST as u64 + 1).read_to_end(&mut out).map_err(|_| Unpack::Broken)?;
    if out.len() > BYTES_AT_MOST { Err(Unpack::TooLarge) } else { Ok(out) }
}

#[derive(Debug, PartialEq)]
enum Unpack {
    Broken,
    TooLarge,
}

/// One call to a provider. The error is the sentence for the page; the log has a failure of an entry that is `kept` only.
async fn fetch(entry: TileServer, url: reqwest::Url, if_none_match: Option<String>, expect: Expect, key: Option<String>, kept: bool) -> Result<Fetched, ApiError> {
    let trouble = |why: &str| if kept { said_once(&entry, why) };
    let Some(client) = CLIENTS[usize::from(entry.allow_untrusted)].as_ref() else {
        return Err(fail(StatusCode::INTERNAL_SERVER_ERROR, "The service could not set up its connection to tile servers"));
    };
    let mut request = client.get(url);
    if let Some(tag) = if_none_match {
        request = request.header(header::IF_NONE_MATCH, tag);
    }
    let mut answer = match request.send().await {
        Ok(a) => a,
        Err(e) if crate::milestone::is_untrusted(&e) => {
            trouble("its certificate is not trusted");
            return Err(fail(StatusCode::BAD_GATEWAY, "The certificate of the tile server is not trusted. An administrator can allow it under Tile Servers."));
        }
        Err(e) => {
            trouble(if e.is_timeout() { "no answer in time" } else { "not reached" });
            return Err(fail(StatusCode::BAD_GATEWAY, if e.is_timeout() { "The tile server did not answer in time." } else { "The tile server could not be reached." }));
        }
    };
    let status = answer.status();
    let (cache_control, etag) = (
        answer.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()).and_then(cache_control),
        answer.headers().get(header::ETAG).and_then(|v| v.to_str().ok()).and_then(validator).map(str::to_string),
    );
    if status == StatusCode::NOT_MODIFIED {
        return Ok(Fetched { status, content_type: "application/octet-stream", body: vec![], cache_control, etag });
    }
    if empty_answer(status, expect) {
        return Ok(Fetched { status, content_type: "application/octet-stream", body: vec![], cache_control, etag });
    }
    if !status.is_success() {
        if !matches!(status.as_u16(), 404 | 410) {
            trouble(&format!("status {}", status.as_u16()));
        }
        return Err(match status.as_u16() {
            300..=399 => fail(StatusCode::BAD_GATEWAY, "The tile server sends the request on to another address, which is not followed."),
            404 | 410 => fail(StatusCode::NOT_FOUND, "There is no tile here."),
            401 | 403 | 407 => fail(StatusCode::BAD_GATEWAY, "The tile server refused the request. Check its key."),
            429 => fail(StatusCode::TOO_MANY_REQUESTS, "The tile server asks for fewer requests. Wait a moment"),
            n => fail(StatusCode::BAD_GATEWAY, format!("The tile server answered with an error ({n}).")),
        });
    }
    let content_type = answer.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).and_then(|c| expect.accepts(c));
    let Some(content_type) = content_type else {
        trouble("not a tile");
        return Err(fail(StatusCode::BAD_GATEWAY, "The tile server did not answer with a tile."));
    };
    // The client asks for no encoding; a server of stored vector tiles packs them all the same.
    let encoding = answer.headers().get_all(header::CONTENT_ENCODING).iter().map(|v| v.to_str().unwrap_or("?").trim().to_ascii_lowercase()).collect::<Vec<_>>().join(",");
    let packed = match encoding.as_str() {
        "" | "identity" => false,
        "gzip" | "x-gzip" => true,
        _ => {
            trouble("packed in a way that is not read");
            return Err(fail(StatusCode::BAD_GATEWAY, "The tile server packs its answers in a way that is not read here. Only gzip is."));
        }
    };
    let too_large = || fail(StatusCode::BAD_GATEWAY, format!("An answer of the tile server is larger than {} MiB, which is not passed on.", BYTES_AT_MOST / 1024 / 1024));
    if answer.content_length().is_some_and(|n| n > BYTES_AT_MOST as u64) {
        return Err(too_large());
    }
    let mut body: Vec<u8> = vec![];
    loop {
        match answer.chunk().await {
            Ok(Some(chunk)) => {
                if body.len() + chunk.len() > BYTES_AT_MOST {
                    return Err(too_large());
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => {
                trouble("broke off");
                return Err(fail(StatusCode::BAD_GATEWAY, "The tile server did not answer in time."));
            }
        }
    }
    if packed && !body.is_empty() {
        body = unpacked(&body).map_err(|e| match e {
            Unpack::TooLarge => too_large(),
            Unpack::Broken => {
                trouble("not a tile");
                fail(StatusCode::BAD_GATEWAY, "The tile server did not answer with a tile.")
            }
        })?;
    }
    if matches!(expect, Expect::Json | Expect::Style) {
        let mut json: Value = serde_json::from_slice(&body).map_err(|_| fail(StatusCode::BAD_GATEWAY, "The tile server did not answer with a tile."))?;
        if let Some(key) = key.as_deref() {
            without_key(&mut json, key);
        }
        if expect == Expect::Style {
            without_addresses(&mut json);
        }
        body = serde_json::to_vec(&json).map_err(|_| too_large())?;
    }
    Ok(Fetched { status, content_type, body, cache_control, etag })
}

/// An address with a place for the key, and no key that can be read (the sealed one is for another account, or gone):
/// the call would go out without it.
fn key_missing(template: &str, key: Option<&str>) -> bool {
    key.is_none() && template.contains(super::tileservers::KEY_HERE)
}

/// Makes the call, as the request's own task: dropped with the request (the browser went away), it ends and gives its
/// place back.
async fn call(app: &App, me: &Me, entry: TileServer, template: String, values: Vec<(&'static str, String)>, (own, tag): (Own, Option<String>), expect: Expect) -> Result<Fetched, ApiError> {
    let key = app.store.tile_key(entry.id);
    let id = entry.id;
    let got = call_with(me, entry, key, template, values, (own, tag, true), expect).await?;
    crate::log::recovered("maps", &format!("tiles {id}"), "a tile server");
    Ok(got)
}

/// `call` with the key given: an entry that is tested before it is kept (`kept` false) has its key with it, and the log
/// says nothing of it.
async fn call_with(me: &Me, entry: TileServer, key: Option<String>, template: String, values: Vec<(&'static str, String)>, (own, tag, kept): (Own, Option<String>, bool), expect: Expect) -> Result<Fetched, ApiError> {
    if key_missing(&template, key.as_deref()) {
        return Err(fail(StatusCode::BAD_GATEWAY, "The key of this tile server cannot be read."));
    }
    let mut values = values;
    if let Some(k) = &key {
        values.push(("key", encoded(k)));
    }
    let pairs: Vec<(&str, &str)> = values.iter().map(|(n, v)| (*n, v.as_str())).collect();
    // Checked again: what the settings hold is not trusted just because it was checked when it was saved.
    let url = reqwest::Url::parse(&fill(&template, &pairs)).map_err(|_| fail(StatusCode::BAD_GATEWAY, "The address of this tile server is not valid. An administrator can correct it."))?;
    may_be_called(&url, Some(&own)).map_err(|e| fail(StatusCode::BAD_GATEWAY, format!("The address of this tile server cannot be used: {e}")))?;
    let slot = Slot::wait_for(&me.user, SLOT_WAIT).await.ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, TOO_MANY))?;
    let mut done = EndsWithRequest(crate::log::spawn(async move {
        let _slot = slot;
        fetch(entry, url, tag, expect, key, kept).await
    }));
    (&mut done.0).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The tile could not be fetched"))?
}

/// `call`, the answer passed on as it is, with what the provider allows to be kept.
async fn pass_through(app: &App, me: &Me, entry: TileServer, template: String, values: Vec<(&'static str, String)>, from: (&Uri, &HeaderMap), expect: Expect) -> Result<Response, ApiError> {
    let (uri, headers) = from;
    let tag = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).and_then(validator).map(str::to_string);
    let got = call(app, me, entry, template, values, (own_address(app, uri, headers), tag), expect).await?;
    Ok(respond(got))
}

/// One call of the test of an entry: the address, what is put into it, and what must come back.
struct Try {
    what: &'static str,
    template: String,
    values: Vec<(&'static str, String)>,
    expect: Expect,
}

/// The tiles `z/x/y` a server is asked for, one after the other until it has one: the whole world, then Austria from afar
/// and Vienna from near, for a server that has only the zooms or the region of a customer.
const TRIED_AT: [(u32, u32, u32); 3] = [(0, 0, 0), (6, 34, 22), (12, 2234, 1420)];

/// What an entry is tested with: a tile (`TRIED_AT`), and of what else it names the style, the sprite and the search. The
/// glyphs are not asked for: their fonts are known from the style only.
fn tries(t: &TileServer) -> Vec<Try> {
    let mut all = vec![Try { what: "tile", template: t.url.clone(), values: vec![], expect: if t.kind == "vector" { Expect::Vector } else { Expect::Raster } }];
    if t.kind == "vector" {
        all.push(Try { what: "style", template: t.style_url.clone(), values: vec![], expect: Expect::Style });
        if !t.sprite_url.is_empty() {
            all.push(Try { what: "sprite", template: with_suffix(&t.sprite_url, ".json"), values: vec![], expect: Expect::Json });
        }
    }
    if !t.geocoder.is_empty() {
        all.push(Try { what: "search", template: t.geocoder.clone(), values: vec![("q", "Vienna".into())], expect: Expect::Json });
    }
    all
}

/// One part of the test; what is wrong with it as a sentence.
async fn ask_one(me: &Me, t: &TileServer, key: Option<String>, own: &Own, one: Try) -> Result<Fetched, String> {
    let Try { what, template, values, expect } = one;
    let ask = |values| call_with(me, t.clone(), key.clone(), template.clone(), values, (own.clone(), None, false), expect);
    let got = if what == "tile" {
        let mut got = Err(not_found("a tile"));
        for (z, x, y) in TRIED_AT {
            got = ask(vec![("z", z.to_string()), ("x", x.to_string()), ("y", y.to_string())]).await;
            if !matches!(&got, Err(e) if e.0 == StatusCode::NOT_FOUND) {
                break;
            }
        }
        got
    } else {
        ask(values).await
    };
    let got = got.map_err(|e| match e.0 {
        StatusCode::NOT_FOUND if what == "tile" => "The server answers, but has no tile of the world or of Austria at this address (404).".to_string(),
        StatusCode::NOT_FOUND => "The server answers, but has nothing at this address (404).".to_string(),
        _ => e.1["error"].as_str().unwrap_or("").to_string(),
    })?;
    let wrong = match what {
        "style" if !serde_json::from_slice::<Value>(&got.body).is_ok_and(|v| v["layers"].is_array()) => "The answer is not a map style.",
        "search" if !serde_json::from_slice::<Value>(&got.body).is_ok_and(|v| v.is_array()) => "The answer is not a list of places.",
        _ => return Ok(got),
    };
    Err(wrong.into())
}

/// Whether an entry gives a map, asked before it is kept (`tries`).
pub async fn tried(me: &Me, t: &TileServer, key: Option<String>, own: &Own) -> Result<(), ApiError> {
    for one in tries(t) {
        let what = one.what;
        ask_one(me, t, key.clone(), own, one).await.map_err(|why| fail(StatusCode::BAD_REQUEST, format!("Not saved, the test of the {what} address failed: {why}")))?;
    }
    Ok(())
}

/// The same test for the page, which shows what came of each part, and the picture of a raster tile as a `data:` address
/// (one of the picture types of `Expect::Raster`, at most `BYTES_AT_MOST`). Nothing of a style or of the key is in it.
pub async fn report(me: &Me, t: &TileServer, key: Option<String>, own: &Own) -> Value {
    let parts = futures::future::join_all(tries(t).into_iter().map(|one| async {
        let (what, expect) = (one.what, one.expect);
        match ask_one(me, t, key.clone(), own, one).await {
            Err(why) => json!({ "part": what, "ok": false, "text": why }),
            Ok(got) => {
                let text = match what {
                    "tile" if got.body.is_empty() => "The server gave an empty tile.",
                    "tile" => "The server gave a tile.",
                    "style" => "The server gave a map style.",
                    "sprite" => "The server gave the symbols.",
                    _ => "The server gave a list of places.",
                };
                let picture = (expect == Expect::Raster && !got.body.is_empty()).then(|| format!("data:{};base64,{}", got.content_type, base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &got.body)));
                json!({ "part": what, "ok": true, "text": text, "picture": picture })
            }
        }
    }))
    .await;
    json!({ "ok": parts.iter().all(|p| p["ok"] == true), "parts": parts })
}

/// The address of a part of a sprite. The key may stand in the query: the part of the name goes before it.
fn with_suffix(base: &str, suffix: &str) -> String {
    match base.split_once('?') {
        Some((path, query)) if !suffix.is_empty() => format!("{path}{suffix}?{query}"),
        _ => format!("{base}{suffix}"),
    }
}

/// The answer to the page: the provider's status, type (when it has a body) and what it allows to be kept.
pub(super) fn respond(got: Fetched) -> Response {
    let mut response = Response::new(Body::from(got.body));
    *response.status_mut() = got.status;
    let h = response.headers_mut();
    if got.status != StatusCode::NOT_MODIFIED && got.status != StatusCode::NO_CONTENT {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static(got.content_type));
    }
    // What the provider allows is what is passed on; where it says nothing, nothing may be kept.
    h.insert(header::CACHE_CONTROL, got.cache_control.and_then(|c| HeaderValue::from_str(&c).ok()).unwrap_or_else(|| HeaderValue::from_static("no-store")));
    if let Some(tag) = got.etag.and_then(|t| HeaderValue::from_str(&t).ok()) {
        h.insert(header::ETAG, tag);
    }
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    response.extensions_mut().insert(KeepCache);
    response
}

/// A text of dots only: put into a path it would be read as `.` or `..` and lead to another path of the provider.
fn dots_only(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b == b'.')
}

pub(super) fn invalid() -> ApiError {
    fail(StatusCode::BAD_REQUEST, "This tile is not valid.")
}

/// `GET /api/viewing/maptiles/{server}/{z}/{x}/{y}`: one tile, fetched now. For every signed-in user: it shows
/// nothing of the settings but a picture.
pub async fn tile(State(app): State<App>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Path((server, z, x, y)): Path<(String, String, String, String)>) -> Result<Response, ApiError> {
    not_too_often(&me.user, "map tiles", TILES_A_MINUTE)?;
    let (z, x, y) = coordinates(&z, &x, &y).ok_or_else(invalid)?;
    let entry = in_use(&app, &server)?;
    if entry.local {
        return from_file(&app, &me.user, &headers, move |file, held| file.tile(z, x, y, held)).await;
    }
    let expect = if entry.kind == "vector" { Expect::Vector } else { Expect::Raster };
    let template = entry.url.clone();
    pass_through(&app, &me, entry, template, vec![("z", z.to_string()), ("x", x.to_string()), ("y", y.to_string())], (&uri, &headers), expect).await
}

/// A tile or the style of the Local entry, out of its file: no call goes out, and a user has as many at once as of a
/// provider. A vector tile is sent as it is stored.
pub(super) async fn from_file(app: &App, user: &str, headers: &HeaderMap, read: impl FnOnce(&LocalTiles, Option<&str>) -> Result<Fetched, ApiError> + Send + 'static) -> Result<Response, ApiError> {
    let slot = Slot::wait_for(user, SLOT_WAIT).await.ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, TOO_MANY))?;
    let held = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).and_then(validator).map(str::to_string);
    let app = app.clone();
    let got = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        read(&app.local_tiles, held.as_deref())
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The map file could not be read"))??;
    let packed = got.status == StatusCode::OK && got.body.starts_with(&[0x1f, 0x8b]);
    let mut response = respond(got);
    if packed {
        response.headers_mut().insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    }
    Ok(response)
}

/// `GET /api/viewing/mapassets/{server}/{*asset}`: the style, a sprite or a range of glyphs of a vector entry, by
/// the names `style`, `sprite.json`, `sprite.png`, `sprite@2x.json`, `sprite@2x.png` and
/// `glyphs/<fontstack>/<from>-<to>.pbf` (a space in the font's name is a `+`). Never an address. The Local entry has
/// only a style, our own: the light one for `?theme=light`, else the dark one.
pub async fn asset(State(app): State<App>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Path((server, asset)): Path<(String, String)>, Query(asked): Query<HashMap<String, String>>) -> Result<Response, ApiError> {
    not_too_often(&me.user, "map assets", ASSETS_A_MINUTE)?;
    let entry = in_use(&app, &server)?;
    if entry.kind != "vector" {
        return Err(fail(StatusCode::NOT_FOUND, "This tile server has no style."));
    }
    let unknown = || fail(StatusCode::NOT_FOUND, "There is no such part of the style.");
    if entry.local {
        if asset != "style" {
            return Err(unknown());
        }
        let light = asked.get("theme").is_some_and(|t| t == "light");
        return from_file(&app, &me.user, &headers, move |file, held| file.style(light, held)).await;
    }
    let (template, values, expect) = if ASSETS.contains(&asset.as_str()) {
        let (base, expect) = match asset.as_str() {
            "style" => (&entry.style_url, Expect::Style),
            a if a.ends_with(".png") => (&entry.sprite_url, Expect::Png),
            _ => (&entry.sprite_url, Expect::Json),
        };
        if base.is_empty() {
            return Err(unknown());
        }
        let template = with_suffix(base, asset.strip_prefix("sprite").unwrap_or(""));
        (template, vec![], expect)
    } else if let Some(rest) = asset.strip_prefix("glyphs/") {
        let mut parts = rest.split('/');
        let (stack, range, end) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next());
        let range = range.strip_suffix(".pbf").unwrap_or("");
        let numbers: Vec<&str> = range.split('-').collect();
        let well_formed = numbers.len() == 2 && numbers.iter().all(|n| whole(n).is_some());
        if end.is_some() || entry.glyphs_url.is_empty() || !well_formed || stack.is_empty() || stack.len() > 200 || dots_only(stack) || !stack.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b',' | b'-' | b'.')) {
            return Err(unknown());
        }
        (entry.glyphs_url.clone(), vec![("fontstack", encoded(&stack.replace('+', " "))), ("range", range.to_string())], Expect::Vector)
    } else {
        return Err(unknown());
    };
    pass_through(&app, &me, entry, template, values, (&uri, &headers), expect).await
}

/// `GET /api/viewing/mapbase`: the base maps to choose from, for every signed-in user: the id, the name, the kind and the
/// attribution of each, the active one first, whether a search address is set, and whether there are entries and all are
/// turned off. Of the Local one also what its file says (`localtiles::base_item`). Never an address or a key.
pub async fn base(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "map base", BASE_A_MINUTE)?;
    let mut all = app.store.tile_servers();
    // Local is a base map to draw only with a file that can be read.
    let local = super::localtiles::base_item(&app).await?;
    all.retain(|t| !t.local || local.is_some());
    let off = !all.is_empty() && !all.iter().any(|t| t.active);
    let all = base_maps(all);
    let items: Vec<Value> = all
        .iter()
        .map(|t| {
            let mut item = match &local {
                Some(of_file) if t.local => of_file.clone(),
                _ => json!({}),
            };
            (item["id"], item["name"], item["kind"], item["attribution"]) = (json!(t.id), json!(t.name), json!(t.kind), json!(t.attribution));
            item
        })
        .collect();
    Ok(Json(json!({ "items": items, "search": searcher(all).is_some(), "off": off })))
}

/// The entry whose search address answers, whatever base map is chosen: the first of `base_maps` that has one.
fn searcher(all: Vec<TileServer>) -> Option<TileServer> {
    all.into_iter().find(|t| !t.geocoder.is_empty())
}

/// A number the geocoder gave as text or as a number, when it lies within `from` to `to`.
fn coordinate(v: &Value, from: f64, to: f64) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) if s.len() <= 32 => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    (n.is_finite() && (from..=to).contains(&n)).then_some(n)
}

/// What a Nominatim-compatible answer says, as the page may use it: at most `RESULTS_AT_MOST` places with a name of one
/// line and a place on the map; the box (west, south, east, north) when the geocoder gave a good one.
fn places(answer: &Value) -> Vec<Value> {
    answer.as_array().map(|list| list.iter().filter_map(|p| {
        let o = p.as_object()?;
        let (lat, lon) = (coordinate(o.get("lat")?, -90.0, 90.0)?, coordinate(o.get("lon")?, -180.0, 180.0)?);
        let name: String = o.get("display_name").or_else(|| o.get("name")).and_then(Value::as_str)?.chars().filter(|c| !c.is_control()).take(200).collect();
        let name = name.trim().to_string();
        if name.is_empty() {
            return None;
        }
        let bounds = o.get("boundingbox").and_then(Value::as_array).filter(|b| b.len() == 4).and_then(|b| {
            let (s, n, w, e) = (coordinate(&b[0], -90.0, 90.0)?, coordinate(&b[1], -90.0, 90.0)?, coordinate(&b[2], -180.0, 180.0)?, coordinate(&b[3], -180.0, 180.0)?);
            (s <= n && w <= e).then(|| json!([w, s, e, n]))
        });
        Some(json!({ "name": name, "lat": lat, "lon": lon, "box": bounds }))
    }).take(RESULTS_AT_MOST).collect()).unwrap_or_default()
}

/// `GET /api/viewing/mapsearch?q=`: places by name, from the search address of the first base map that has one (a Nominatim-compatible
/// one, set by an administrator). The text is only put into that address, encoded; no redirect is followed; nothing of
/// the user goes with it, and the text is not logged. Without an address the answer says so.
pub async fn search(State(app): State<App>, Extension(me): Extension<Me>, uri: Uri, headers: HeaderMap, Query(asked): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "map search", SEARCHES_A_MINUTE)?;
    let text = asked.get("q").map(|q| q.trim()).unwrap_or("");
    if text.is_empty() || text.chars().count() > SEARCH_AT_MOST || text.chars().any(char::is_control) || dots_only(text) {
        return Err(fail(StatusCode::BAD_REQUEST, format!("A search is a text of one line, up to {SEARCH_AT_MOST} characters.")));
    }
    let Some(entry) = searcher(base_maps(app.store.tile_servers())) else {
        return Ok(Json(json!({ "available": false, "results": [] })));
    };
    let template = entry.geocoder.clone();
    let got = call(&app, &me, entry, template, vec![("q", encoded(text))], (own_address(&app, &uri, &headers), None), Expect::Json).await.map_err(|e| if e.0 == StatusCode::NOT_FOUND { fail(StatusCode::BAD_GATEWAY, "The search address gave no answer.") } else { e })?;
    let answer: Value = serde_json::from_slice(&got.body).unwrap_or(Value::Null);
    Ok(Json(json!({ "available": true, "results": places(&answer) })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_is_asked_for_by_whole_numbers_that_lie_on_the_map() {
        assert_eq!(coordinates("0", "0", "0"), Some((0, 0, 0)));
        assert_eq!(coordinates("3", "7", "0"), Some((3, 7, 0)));
        assert_eq!(coordinates("22", "4194303", "4194303"), Some((22, 4_194_303, 4_194_303)));
        for (z, x, y) in [("23", "0", "0"), ("3", "8", "0"), ("3", "0", "8"), ("0", "1", "0"), ("-1", "0", "0"), ("1", "-1", "0"), ("1", "+1", "0"), ("1", "0.5", "0"), ("1", "", "0"), ("a", "0", "0"), ("1", "0x1", "0"), ("1", " 1", "0"), ("99999999999", "0", "0"), ("1", "000000001", "0"), ("2", "1e1", "0"), ("１", "0", "0")] {
            assert_eq!(coordinates(z, x, y), None, "{z}/{x}/{y}");
        }
    }

    #[test]
    fn only_a_picture_or_the_protobuf_or_json_that_was_asked_for_is_passed_on() {
        assert_eq!(Expect::Raster.accepts("image/PNG; charset=binary"), Some("image/png"));
        assert_eq!(Expect::Raster.accepts("image/jpg"), Some("image/jpeg"));
        assert_eq!(Expect::Vector.accepts("application/vnd.mapbox-vector-tile"), Some("application/x-protobuf"));
        assert_eq!(Expect::Json.accepts("text/plain"), Some("application/json"));
        for (expect, wrong) in [(Expect::Raster, "text/html"), (Expect::Raster, "image/svg+xml"), (Expect::Raster, "application/json"), (Expect::Raster, ""), (Expect::Vector, "text/html"), (Expect::Vector, "image/png"), (Expect::Json, "text/html"), (Expect::Png, "image/jpeg"), (Expect::Png, "text/html")] {
            assert_eq!(expect.accepts(wrong), None, "{expect:?} {wrong}");
        }
    }

    #[test]
    fn the_cache_control_of_a_provider_is_passed_on_made_private() {
        assert_eq!(cache_control("public, max-age=3600").as_deref(), Some("private, max-age=3600"));
        assert_eq!(cache_control("PUBLIC,max-age=60, immutable").as_deref(), Some("private, max-age=60"));
        assert_eq!(cache_control("max-age=60").as_deref(), Some("max-age=60"));
        assert_eq!(cache_control("public, max-age=31536000, immutable").as_deref(), Some("private, max-age=3600"));
        assert_eq!(cache_control("max-age=60, s-maxage=99999").as_deref(), Some("max-age=60, s-maxage=3600"));
        // No number of seconds allows nothing; one too large to read is the most.
        for none in ["max-age=-1", "max-age=", "max-age=1.5", "max-age=+60", "max-age=soon"] {
            assert_eq!(cache_control(none).as_deref(), Some("max-age=0"), "{none}");
        }
        assert_eq!(cache_control("max-age=99999999999999999999999").as_deref(), Some("max-age=3600"));
        assert_eq!(cache_control("immutable"), None);
        assert_eq!(cache_control("max-age=60, stale-while-revalidate=86400, stale-if-error=9, no-cache").as_deref(), Some("max-age=60, no-cache"));
        assert_eq!(cache_control("stale-while-revalidate=60"), None);
        assert_eq!(cache_control(""), None);
        assert_eq!(cache_control("max-age=60\r\nSet-Cookie: x"), None);
        assert_eq!(cache_control(&"a".repeat(201)), None);
    }

    #[tokio::test]
    async fn a_user_has_a_few_calls_at_once_and_gives_the_place_back() {
        let user = "slots-test-user";
        let short = Duration::from_millis(30);
        let mut held = vec![];
        for _ in 0..AT_ONCE_PER_USER {
            held.push(Slot::wait_for(user, short).await.expect("a place"));
        }
        assert!(Slot::wait_for(user, short).await.is_none(), "one more than a user may hold");
        assert!(Slot::wait_for("somebody-else-for-slots", short).await.is_some(), "another user is not held back");
        drop(held);
        assert!(Slot::wait_for(user, short).await.is_some());
    }

    #[tokio::test]
    async fn a_call_dropped_with_its_request_gives_its_place_back() {
        let user = "ends-test-user";
        let short = Duration::from_millis(30);
        let mut held = vec![];
        for _ in 0..AT_ONCE_PER_USER {
            held.push(Slot::wait_for(user, short).await.expect("a place"));
        }
        let last = held.pop().unwrap();
        let call = EndsWithRequest(tokio::spawn(async move {
            let _slot = last;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }));
        assert!(Slot::wait_for(user, short).await.is_none());
        drop(call);
        assert!(Slot::wait_for(user, Duration::from_secs(2)).await.is_some(), "the place of a dropped call was not given back");
    }

    #[tokio::test]
    async fn a_request_waits_for_a_place_and_is_refused_only_after_the_time_limit() {
        let user = "waits-test-user";
        let mut held = vec![];
        for _ in 0..AT_ONCE_PER_USER {
            held.push(Slot::wait_for(user, Duration::from_millis(30)).await.expect("a place"));
        }
        let started = tokio::time::Instant::now();
        assert!(Slot::wait_for(user, Duration::from_millis(150)).await.is_none());
        assert!(started.elapsed() >= Duration::from_millis(150), "refused without waiting");
        let waiting = tokio::spawn(async move { Slot::wait_for("waits-test-user", Duration::from_secs(3)).await.is_some() });
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(held);
        assert!(waiting.await.unwrap(), "the waiting request got the place that was given back");
    }

    #[test]
    fn an_address_with_a_place_for_a_key_is_not_called_without_the_key() {
        assert!(key_missing("https://t.example/{z}/{x}/{y}?k={key}", None));
        assert!(!key_missing("https://t.example/{z}/{x}/{y}?k={key}", Some("abc")));
        assert!(!key_missing("https://t.example/{z}/{x}/{y}", None));
    }

    #[test]
    fn an_empty_answer_of_a_provider_is_passed_on_empty() {
        assert!(empty_answer(StatusCode::NO_CONTENT, Expect::Vector));
        assert!(empty_answer(StatusCode::NO_CONTENT, Expect::Raster));
        assert!(!empty_answer(StatusCode::NO_CONTENT, Expect::Json), "a style or a search with nothing is not a tile");
        assert!(!empty_answer(StatusCode::OK, Expect::Vector));
        let r = respond(Fetched { status: StatusCode::NO_CONTENT, content_type: "application/octet-stream", body: vec![], cache_control: None, etag: None });
        assert_eq!(r.status(), StatusCode::NO_CONTENT);
        assert!(r.headers().get(header::CONTENT_TYPE).is_none());
    }

    #[test]
    fn a_text_of_dots_does_not_reach_the_provider_as_a_path() {
        for t in [".", "..", "..."] {
            assert!(dots_only(t), "{t}");
        }
        for t in ["", "a.b", ".a", "a,..", "Noto Sans"] {
            assert!(!dots_only(t), "{t}");
        }
    }

    #[test]
    fn a_style_that_repeats_the_key_is_passed_on_without_it() {
        let mut style = serde_json::json!({ "sprite": "https://t.example/s?key=Secret-Key-3380", "layers": [{ "id": "a b", "x": "Secret Key&3380" }], "n": 1 });
        without_key(&mut style, "Secret-Key-3380");
        without_key(&mut style, "Secret Key&3380");
        assert!(!style.to_string().contains("3380"), "{style}");
        assert_eq!(style["n"], 1);
    }

    #[test]
    fn a_style_is_passed_on_without_the_addresses_of_the_provider() {
        let mut style = json!({ "version": 8, "sources": { "a": { "type": "vector", "url": "https://p.example/t.json", "minzoom": 1 }, "b": { "type": "vector", "tiles": ["https://p.example/{z}/{x}/{y}"] },
            "c": { "type": "geojson", "data": "https://p.example/d.json" }, "d": { "type": "geojson", "data": { "type": "FeatureCollection", "features": [] } }, "e": 5 },
            "glyphs": "https://p.example/{fontstack}/{range}.pbf", "sprite": [{ "id": "x", "url": "https://p.example/s" }], "layers": [{ "id": "l", "source": "a" }] });
        without_addresses(&mut style);
        assert_eq!(style, json!({ "version": 8, "sources": { "a": { "type": "vector", "minzoom": 1 }, "b": { "type": "vector" }, "c": { "type": "geojson" }, "d": { "type": "geojson", "data": { "type": "FeatureCollection", "features": [] } }, "e": 5 },
            "glyphs": "given", "sprite": ["given"], "layers": [{ "id": "l", "source": "a" }] }));
        // One without glyphs or a sprite gets none, and what is no style is left as it is.
        for mut other in [json!({ "layers": [] }), json!({ "sources": [], "glyphs": null }), json!([1])] {
            let before = other.clone();
            without_addresses(&mut other);
            assert_eq!(other, before);
        }
    }

    #[tokio::test]
    async fn localhost_leads_to_this_computer_and_no_other_name_does() {
        assert!(resolve("localhost").await.unwrap().iter().all(|a| a.ip().is_loopback()));
        // "127.0.0.1" is resolved here as a name that leads to this computer would be.
        let host = "127.0.0.1.";
        if let Ok(all) = resolve(host).await {
            assert!(all.iter().all(|a| !a.ip().is_loopback()), "{all:?}");
        }
        assert!(resolve("169.254.169.254").await.is_err());
    }
}
