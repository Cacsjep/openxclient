//! Tile servers: the entries of the settings under Visuals that say where the pictures of a geographic map come from
//! (a raster template, or a vector style with its tiles, glyphs and sprites). Administrators only (`viewitems`). The
//! page never learns an address to call, and never a key: a key is kept sealed (`Store::tile_key`) and sent by
//! the service alone (`tiles.rs`); an entry says only that one is set. Every address is checked here, when it is saved
//! and again before each call: http or https, no login in it, and never the service itself, a link-local address
//! or the service itself. A server in the customer's own network may be named (owner's decision, 2026-12-19): an
//! administrator sets it, and the service passes on nothing but tiles.

use std::net::IpAddr;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Uri};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{bad, conflict, host_port, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{cut, TileServer};
use crate::store::KeyChange;

const KINDS: [&str; 2] = ["raster", "vector"];
const ENTRIES_AT_MOST: usize = 20;
const ADDRESS_AT_MOST: usize = 2000;
const ATTRIBUTION_AT_MOST: usize = 300;
const KEY_AT_MOST: usize = 500;
/// Where a map of the web ends to the north and the south.
const LATITUDE_AT_MOST: f64 = 85.0511;
/// Entries made, changed and deleted by one user in a minute; tests of one in the wizard are counted apart.
const CHANGES_A_MINUTE: u32 = 30;
const WHAT: &str = "This tile server";
/// Where the service puts the key: in the address, never in a header or a body of the page.
pub const KEY_HERE: &str = "{key}";
/// Words that make a query name look like a key: the key belongs into the key field.
const SECRET_NAMES: [&str; 8] = ["key", "token", "secret", "password", "passwd", "pwd", "auth", "sig"];

// ---------- addresses

/// Whether an address a name resolved to may be called: one of the internet or of a private network, never loopback (only `localhost` leads there), a
/// link-local address (where clouds answer with their secrets) or one that names no single computer.
pub fn may_be_reached(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast()
                || o[0] == 0
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            // The local-use NAT64 prefix 64:ff9b:1::/48 reaches addresses of the network of the provider's own gateway.
            if s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1 {
                return false;
            }
            // NAT64 (64:ff9b::/96), the IPv4-compatible form (::a.b.c.d) and 6to4 (2002::/16) carry an IPv4 address: it decides.
            let inner = if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || s[..6] == [0; 6] || s[0] == 0x2002 {
                let v4 = if s[0] == 0x2002 { [(s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8] } else { [(s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8] };
                Some(IpAddr::from(v4))
            } else {
                None
            };
            if let Some(inner) = inner {
                return may_be_reached(inner);
            }
            !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || (s[0] & 0xffc0) == 0xfe80 || (s[0] == 0x2001 && s[1] == 0))
        }
    }
}

/// The service itself, which is never called as a tile server.
#[derive(Clone)]
pub struct Own {
    /// Host and port the page was opened with.
    opened: Option<String>,
    /// The port the service listens on, which a proxy before it may hide.
    port: Option<u16>,
}

pub fn own_address(app: &App, uri: &Uri, headers: &HeaderMap) -> Own {
    Own {
        opened: uri.authority().map(|a| a.as_str()).or_else(|| headers.get(axum::http::header::HOST).and_then(|v| v.to_str().ok())).map(str::to_string),
        port: app.place.listen.parse::<std::net::SocketAddr>().ok().map(|a| a.port()),
    }
}

/// Whether `host` (no brackets, small letters) is this computer by its loopback name or address.
pub fn loopback(host: &str) -> bool {
    host == "localhost" || host.ends_with(".localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.to_canonical().is_loopback())
}

const NOT_WEB: &str = "Only addresses that begin with https:// or http:// are used.";

/// Whether `url` may be called: http or https, a host, no login in it, and never this service (`own`). Another server of the
/// same computer may be, by `localhost` too: its port is another one. A name is checked again when it is resolved (`tiles::Reachable`).
pub fn may_be_called(url: &reqwest::Url, own: Option<&Own>) -> Result<(), String> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(NOT_WEB.into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address must not carry a user name or password.".into());
    }
    let host = url.host_str().unwrap_or("").trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err("This is not an address of a page.".into());
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let opened = own.and_then(|o| o.opened.as_deref()).and_then(host_port);
    // Without a port the page is on 443, or on 80 (`--http`): neither is called.
    let opened_here = opened.as_ref().is_some_and(|(_, p)| p.map_or(port == 443 || port == 80, |p| p == port));
    let listens_here = own.and_then(|o| o.port) == Some(port);
    let same_name = opened.is_some_and(|(h, _)| h.trim_matches(['[', ']']).trim_end_matches('.') == host);
    let here = loopback(&host);
    if (same_name || here) && (opened_here || listens_here) {
        return Err("This address leads to OpenXClient itself. A tile server on this computer has another port.".into());
    }
    if !here && host.parse::<IpAddr>().is_ok_and(|ip| !may_be_reached(ip)) {
        return Err("This address cannot be one of a tile server.".into());
    }
    Ok(())
}

/// Everything but letters, digits and `-._~` as `%XX`.
pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A template with its places filled: `{z}` and the like, by `values`.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(template.to_string(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// An address template as an administrator wrote it, checked. `places` are the names it may hold in braces,
/// `needs` those it must. Answers it trimmed, as it is kept.
pub fn template(raw: &str, places: &[&str], needs: &[&str], own: Option<&Own>) -> Result<String, String> {
    let raw = raw.trim();
    if raw.chars().count() > ADDRESS_AT_MOST || raw.chars().any(char::is_control) {
        return Err(format!("An address has at most {ADDRESS_AT_MOST} characters, on one line."));
    }
    let rest = raw.split_once("://").filter(|(s, _)| s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http")).map(|(_, rest)| rest).ok_or(NOT_WEB)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains(['{', '}']) {
        return Err("The name of the server in an address is written out, not a place in braces.".into());
    }
    for place in needs {
        if !raw.contains(&format!("{{{place}}}")) {
            return Err(format!("This address needs {{{place}}} where the {} goes.", match *place { "z" => "zoom level", "x" => "column", "y" => "row", "fontstack" => "name of the font", "range" => "range of the characters", "q" => "text to search for", _ => "key" }));
        }
    }
    let dummy: Vec<(&str, &str)> = places.iter().map(|p| (*p, match *p { "range" => "0-255", "key" => "k", "fontstack" => "f", _ => "1" })).collect();
    let probe = fill(raw, &dummy);
    if probe.contains(['{', '}']) {
        return Err(format!("An address may hold only {} in braces.", places.iter().map(|p| format!("{{{p}}}")).collect::<Vec<_>>().join(", ")));
    }
    let url = reqwest::Url::parse(&probe).map_err(|_| "This is not an address of a page.".to_string())?;
    may_be_called(&url, own)?;
    // A key written into the address would be shown to every administrator and kept unsealed: it has its own field.
    let query = raw.split_once('?').map_or("", |(_, q)| q.split('#').next().unwrap_or(""));
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let low = name.to_ascii_lowercase();
        if SECRET_NAMES.iter().any(|w| low.contains(w)) && value != KEY_HERE {
            return Err(format!("Put the key into the key field and write {KEY_HERE} here, as the value of {name}."));
        }
    }
    Ok(raw.to_string())
}

/// The host of an address template, for Activity: never the whole address.
fn host_of(raw: &str) -> String {
    raw.split_once("://").map_or(raw, |(_, r)| r).split(['/', '?', '#']).next().unwrap_or("").to_string()
}

// ---------- entries

/// What a page sends of an entry; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Asked {
    name: Option<String>,
    kind: Option<String>,
    url: Option<String>,
    style_url: Option<String>,
    glyphs_url: Option<String>,
    sprite_url: Option<String>,
    attribution: Option<String>,
    allow_untrusted: Option<bool>,
    /// A key to set; absent or empty keeps the one there is.
    key: Option<String>,
    clear_key: bool,
    /// The id of the dark entry; empty for none.
    dark: Option<String>,
    geocoder: Option<String>,
    active: Option<bool>,
    modified: Option<DateTime<Utc>>,
    /// Where the test asks for a tile, for a server that has no tile of the whole world. Not kept.
    place: Option<Place>,
}

#[derive(Deserialize, Clone, Copy)]
pub struct Place {
    latitude: f64,
    longitude: f64,
    zoom: u32,
}

/// The tile `z/x/y` the test asks for: the one that holds `place`, or the whole world where none is named.
fn tile_at(place: Option<Place>) -> Result<(u32, u32, u32), ApiError> {
    let Some(Place { latitude, longitude, zoom }) = place else { return Ok((0, 0, 0)) };
    // Also false for what is not a number.
    if !(-LATITUDE_AT_MOST..=LATITUDE_AT_MOST).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) || zoom > super::tiles::ZOOM_AT_MOST {
        return Err(bad(format!("The place for the test has a latitude of -{LATITUDE_AT_MOST} to {LATITUDE_AT_MOST}, a longitude of -180 to 180 and a zoom of 0 to {}.", super::tiles::ZOOM_AT_MOST)));
    }
    // Web Mercator; the outermost edge belongs to the last tile.
    let tiles = f64::from(1u32 << zoom);
    let index = |share: f64| (share * tiles).floor().clamp(0.0, tiles - 1.0) as u32;
    Ok((zoom, index((longitude + 180.0) / 360.0), index((1.0 - latitude.to_radians().tan().asinh() / std::f64::consts::PI) / 2.0)))
}

fn pick(asked: &Option<String>, before: &str) -> String {
    asked.clone().unwrap_or_else(|| before.to_string())
}

/// What was asked, checked, over what was there before: the entry, and what happens to its key.
fn shaped(asked: Asked, before: &TileServer, others: &[TileServer], own: Option<&Own>) -> Result<(TileServer, KeyChange), ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "A tile server", NAME_AT_MOST)?;
    let kind = pick(&asked.kind, &before.kind);
    if !KINDS.contains(&kind.as_str()) {
        return Err(bad("A tile server gives raster tiles or a vector style."));
    }
    let raster = kind == "raster";
    let url = template(&pick(&asked.url, &before.url), &["z", "x", "y", "key"], &["z", "x", "y"], own).map_err(bad)?;
    let (style_url, glyphs_url, sprite_url) = (pick(&asked.style_url, &before.style_url), pick(&asked.glyphs_url, &before.glyphs_url), pick(&asked.sprite_url, &before.sprite_url));
    let optional = |raw: &str, places: &[&str], needs: &[&str]| if raw.trim().is_empty() { Ok(String::new()) } else { template(raw, places, needs, own).map_err(bad) };
    let (style_url, glyphs_url, sprite_url) = if raster {
        if [&style_url, &glyphs_url, &sprite_url].iter().any(|u| !u.trim().is_empty()) {
            return Err(bad("A style, glyphs and sprites belong to a vector entry."));
        }
        (String::new(), String::new(), String::new())
    } else {
        if style_url.trim().is_empty() {
            return Err(bad("A vector entry needs the address of its style."));
        }
        (optional(&style_url, &["key"], &[])?, optional(&glyphs_url, &["fontstack", "range", "key"], &["fontstack", "range"])?, optional(&sprite_url, &["key"], &[])?)
    };
    let attribution = pick(&asked.attribution, &before.attribution).trim().to_string();
    if attribution.chars().count() > ATTRIBUTION_AT_MOST || attribution.chars().any(char::is_control) {
        return Err(bad(format!("The attribution has at most {ATTRIBUTION_AT_MOST} characters, on one line.")));
    }
    let geocoder = optional(&pick(&asked.geocoder, &before.geocoder), &["q", "key"], &["q"])?;
    let key = match asked.key.as_deref().filter(|k| !k.is_empty()) {
        _ if asked.clear_key => KeyChange::Clear,
        Some(k) if k.chars().count() > KEY_AT_MOST || !k.bytes().all(|b| (0x21..=0x7e).contains(&b)) => return Err(bad(format!("A key has at most {KEY_AT_MOST} characters, without spaces."))),
        Some(k) => KeyChange::Set(k.to_string()),
        None => KeyChange::Keep,
    };
    let key_set = match key { KeyChange::Set(_) => true, KeyChange::Clear => false, KeyChange::Keep => before.key_set };
    let uses_key = [&url, &style_url, &glyphs_url, &sprite_url, &geocoder].iter().any(|u| u.contains(KEY_HERE));
    if uses_key && !key_set {
        return Err(bad(format!("The address asks for a key ({KEY_HERE}). Give the key first.")));
    }
    if key_set && !uses_key {
        return Err(bad(format!("The key is sent where an address has {KEY_HERE}. Write it into the address, or remove the key.")));
    }
    let dark = match asked.dark.as_deref().map(str::trim) {
        None => before.dark,
        Some("") => None,
        Some(id) => {
            let id = Uuid::parse_str(id).map_err(|_| bad("The dark entry is named by its id."))?;
            if !others.iter().any(|o| o.id == id && o.id != before.id) {
                return Err(bad("The dark entry is not one of the tile servers."));
            }
            if !pair_ok(others, before.id, id) {
                return Err(bad("An entry is the light one or the dark one of a pair, not both."));
            }
            Some(id)
        }
    };
    if others.iter().any(|o| o.name.eq_ignore_ascii_case(&name) && o.id != before.id) {
        return Err(conflict(format!("A tile server named “{name}” exists already.")));
    }
    let active = asked.active.unwrap_or(before.active);
    Ok((TileServer { id: before.id, name, kind, url, style_url, glyphs_url, sprite_url, attribution, allow_untrusted: asked.allow_untrusted.unwrap_or(before.allow_untrusted), key_set, dark, geocoder, active, modified: before.modified }, key))
}

/// Whether `dark` may be the dark entry of `id` among `all`: it has none of its own, `id` is nobody's dark one, and it
/// is nobody else's dark one.
fn pair_ok(all: &[TileServer], id: Uuid, dark: Uuid) -> bool {
    all.iter().find(|o| o.id == dark).is_some_and(|o| o.dark.is_none()) && !all.iter().any(|o| o.dark == Some(id) || (o.id != id && o.dark == Some(dark)))
}

/// An entry in words, for Activity: its kind, the host (never the whole address, never the key).
fn words(t: &TileServer) -> String {
    format!("{}, {}, {}{}{}", t.kind, host_of(&t.url), if t.key_set { "key set" } else { "no key" }, if t.allow_untrusted { ", untrusted certificate allowed" } else { "" }, if t.active { ", active" } else { "" })
}

fn changes(before: &TileServer, after: &TileServer, key: &KeyChange) -> Vec<String> {
    let quoted = |v: &str| json!(cut(v, 200)).to_string();
    let mut parts = vec![];
    if before.name != after.name {
        parts.push(format!("name: {} -> {}", quoted(&before.name), quoted(&after.name)));
    }
    if before.kind != after.kind {
        parts.push(format!("kind: {} -> {}", before.kind, after.kind));
    }
    if (&before.url, &before.style_url, &before.glyphs_url, &before.sprite_url) != (&after.url, &after.style_url, &after.glyphs_url, &after.sprite_url) {
        let (old, new) = (host_of(&before.url), host_of(&after.url));
        parts.push(if old == new { "address changed".to_string() } else { format!("address: {} -> {}", quoted(&old), quoted(&new)) });
    }
    if before.attribution != after.attribution {
        parts.push("attribution changed".into());
    }
    if before.allow_untrusted != after.allow_untrusted {
        parts.push(format!("untrusted certificate: {}", if after.allow_untrusted { "allowed" } else { "not allowed" }));
    }
    match key {
        KeyChange::Set(_) => parts.push("key: (changed)".into()),
        KeyChange::Clear if before.key_set => parts.push("key: (removed)".into()),
        _ => {}
    }
    if before.dark != after.dark {
        parts.push(format!("dark entry: {}", if after.dark.is_some() { "set" } else { "none" }));
    }
    if before.geocoder != after.geocoder {
        parts.push(format!("search address: {} -> {}", quoted(&host_of(&before.geocoder)), quoted(&host_of(&after.geocoder))));
    }
    if before.active != after.active {
        parts.push(format!("active: {}", if after.active { "yes" } else { "no" }));
    }
    parts
}

/// Writes the entry, and where it became the active one, the others are no longer.
fn write(app: &App, t: &mut TileServer, key: KeyChange, new: bool, seen: DateTime<Utc>) -> Result<(), ApiError> {
    let _editing = app.store.editing();
    let all = app.store.tile_servers();
    if new && all.len() >= ENTRIES_AT_MOST {
        return Err(conflict(format!("There are {ENTRIES_AT_MOST} tile servers already, the most there may be.")));
    }
    if !new {
        match all.iter().find(|x| x.id == t.id) {
            None => return Err(not_found(WHAT)),
            Some(now) if now.modified != seen => return Err(conflict(format!("{WHAT} was changed by somebody else meanwhile. {OPEN_AGAIN}"))),
            _ => {}
        }
    }
    if all.iter().any(|x| x.id != t.id && x.name.eq_ignore_ascii_case(&t.name)) {
        return Err(conflict(format!("A tile server named “{}” exists already.", t.name)));
    }
    // The pair was checked against the list read before: it is checked again against this one.
    if t.dark.is_some_and(|d| d == t.id || !pair_ok(&all, t.id, d)) {
        return Err(conflict(format!("The dark entry of this tile server was changed by somebody else meanwhile. {OPEN_AGAIN}")));
    }
    // The entry and the end of the earlier active one are written together: never two are the active one.
    let mut others: Vec<TileServer> = if t.active { all.into_iter().filter(|x| x.id != t.id && x.active).collect() } else { vec![] };
    others.iter_mut().for_each(|o| o.active = false);
    let mut save: Vec<(&mut TileServer, KeyChange)> = vec![(t, key)];
    save.extend(others.iter_mut().map(|o| (o, KeyChange::Keep)));
    kept(app.store.try_change_tile_servers(None, &mut save))
}

/// `GET /api/viewitems/tileservers`: every entry. A key is never in it, only whether there is one.
pub async fn list(State(app): State<App>) -> R {
    Ok(Json(json!({ "items": app.store.tile_servers() })))
}

/// `POST /api/viewitems/tileservers`: a new entry.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<super::Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "A tile server", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Tile server created", &named, &e); e };
    let others = app.store.tile_servers();
    let own = own_address(&app, &uri, &headers);
    let at = tile_at(asked.place).map_err(&refused)?;
    let (mut t, key) = shaped(asked, &TileServer::default(), &others, Some(&own)).map_err(&refused)?;
    tested(&app, &me, &t, &key, &own, at).await.map_err(&refused)?;
    let seen = t.modified;
    let written = write(&app, &mut t, key, true, seen);
    note(&app, &who, "Tile server created", &format!("{}: {}", t.name, words(&t)), &written);
    written?;
    Ok(Json(json!(t)))
}

/// `POST /api/viewitems/tileservers/test`: what the server gives for a new entry, part by part (`tiles::report`), for the
/// wizard. The same checks and calls as `create`, and nothing is kept; `create` tests again, whatever was answered here.
pub async fn test(State(app): State<App>, Extension(me): Extension<super::Me>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "tile server tests", CHANGES_A_MINUTE)?;
    let own = own_address(&app, &uri, &headers);
    let at = tile_at(asked.place)?;
    // The wizard asks for the name after the test; a name or a pair says nothing about the server.
    let (t, key) = shaped(Asked { name: Some("New tile server".into()), dark: None, ..asked }, &TileServer::default(), &[], Some(&own))?;
    let key = if let KeyChange::Set(k) = key { Some(k) } else { None };
    Ok(Json(super::tiles::report(&me, &t, key, &own, at).await))
}

/// Nothing is kept that gives no map: the entry is asked with the key it will have (`tiles::tried`).
async fn tested(app: &App, me: &super::Me, t: &TileServer, key: &KeyChange, own: &Own, at: (u32, u32, u32)) -> Result<(), ApiError> {
    let key = match key {
        KeyChange::Set(k) => Some(k.clone()),
        KeyChange::Keep => app.store.tile_key(t.id),
        KeyChange::Clear => None,
    };
    super::tiles::tried(me, t, key, own, at).await
}

/// `PUT /api/viewitems/tileservers/{id}`: an entry changed; one whose addresses, key or certificate rule change is tested first.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<super::Me>, Path(id): Path<Uuid>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let before = app.store.tile_server(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Tile server changed", &before.name, &e); e };
    super::unchanged_since(Some(super::must_name_modified(asked.modified).map_err(&refused)?), before.modified, WHAT, OPEN_AGAIN).map_err(&refused)?;
    let others = app.store.tile_servers();
    let own = own_address(&app, &uri, &headers);
    let at = tile_at(asked.place).map_err(&refused)?;
    let (mut t, key) = shaped(asked, &before, &others, Some(&own)).map_err(&refused)?;
    let parts = changes(&before, &t, &key);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    // A name, a pair or who is active changes while the server is away too.
    let called = |t: &TileServer| (t.kind.clone(), t.url.clone(), t.style_url.clone(), t.glyphs_url.clone(), t.sprite_url.clone(), t.geocoder.clone(), t.allow_untrusted);
    if called(&before) != called(&t) || !matches!(key, KeyChange::Keep) {
        tested(&app, &me, &t, &key, &own, at).await.map_err(&refused)?;
    }
    let written = write(&app, &mut t, key, false, before.modified);
    note(&app, &who, "Tile server changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    Ok(Json(json!(t)))
}

/// `DELETE /api/viewitems/tileservers/{id}`. Its key goes with it; an entry that had it as its dark one has none then.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<super::Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let t = app.store.tile_server(id).ok_or_else(|| not_found(WHAT))?;
    let written = {
        let _editing = app.store.editing();
        // The entry goes, and the entries that had it as their dark one have none, in one write.
        let mut users: Vec<TileServer> = app.store.tile_servers().into_iter().filter(|x| x.dark == Some(id)).collect();
        users.iter_mut().for_each(|o| o.dark = None);
        let mut save: Vec<(&mut TileServer, KeyChange)> = users.iter_mut().map(|o| (o, KeyChange::Keep)).collect();
        kept(app.store.try_change_tile_servers(Some(id), &mut save))
    };
    note(&app, &who, "Tile server deleted", &t.name, &written);
    written?;
    super::done()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page opened with `at`, the service behind it on port 5290.
    fn opened(at: &str) -> Own {
        Own { opened: Some(at.into()), port: Some(5290) }
    }
    use serde_json::Value;

    fn ok(raw: &str) -> Result<String, String> {
        template(raw, &["z", "x", "y", "key"], &["z", "x", "y"], Some(&opened("vms.example")))
    }

    #[test]
    fn an_address_is_http_or_https_and_never_the_service_itself() {
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}.png").is_ok());
        assert!(ok("HTTPS://tiles.example.org/{z}/{x}/{y}.png?subscription-key={key}").is_ok());
        assert!(ok("https://203.0.113.9:8443/{z}/{x}/{y}.png").is_ok());
        for bad in [
            "http://127.0.0.1/{z}/{x}/{y}.png",
            "http://localhost:5290/{z}/{x}/{y}.png",
            "https://127.0.0.2:5290/{z}/{x}/{y}.png",
            "https://[::1]:5290/{z}/{x}/{y}.png",
            "https://vms.example:5290/{z}/{x}/{y}.png",
            "http://169.254.169.254/latest/meta-data/{z}{x}{y}",
            "http://user:pw@tiles.example.org/{z}/{x}/{y}.png",
            "http://vms.example/{z}/{x}/{y}.png",
            "ftp://tiles.example.org/{z}/{x}/{y}.png",
            "//tiles.example.org/{z}/{x}/{y}.png",
            "file:///c:/{z}/{x}/{y}",
            "javascript:alert(1)//{z}{x}{y}",
            "https://user:pw@tiles.example.org/{z}/{x}/{y}.png",
            "https://tiles.example.org@127.0.0.1/{z}/{x}/{y}.png",
            "https://127.0.0.1/{z}/{x}/{y}.png",
            "https://127.1/{z}/{x}/{y}.png",
            "https://2130706433/{z}/{x}/{y}.png",
            "https://0x7f.0.0.1/{z}/{x}/{y}.png",
            "https://0177.0.0.1/{z}/{x}/{y}.png",
            "https://localhost/{z}/{x}/{y}.png",
            "https://LOCALHOST./{z}/{x}/{y}.png",
            "https://a.localhost/{z}/{x}/{y}.png",
            "https://[::1]/{z}/{x}/{y}.png",
            "https://[::ffff:127.0.0.1]/{z}/{x}/{y}.png",
            "https://[::ffff:7f00:1]/{z}/{x}/{y}.png",
            "https://[::]/{z}/{x}/{y}.png",
            "https://[fe80::1]/{z}/{x}/{y}.png",
            "https://[64:ff9b::7f00:1]/{z}/{x}/{y}.png",
            "https://[2002:7f00:1::]/{z}/{x}/{y}.png",
            "https://169.254.169.254/latest/meta-data/{z}{x}{y}",
            "https://0.0.0.0/{z}/{x}/{y}.png",
            "https://224.0.0.1/{z}/{x}/{y}.png",
            "https://255.255.255.255/{z}/{x}/{y}.png",
            "https://vms.example/{z}/{x}/{y}.png",
            "https://VMS.example./{z}/{x}/{y}.png",
            "https://{z}.example.org/{x}/{y}",
            "https:///{z}/{x}/{y}",
            "https://tiles.example.org/{z}/{x}/{y}\n.png",
        ] {
            assert!(ok(bad).is_err(), "{bad}");
        }
        // A server of the customer's own network, by name or address, and another port of the computer of the service.
        for good in ["http://localhost:8080/{z}/{x}/{y}.png", "https://127.0.0.1:8443/{z}/{x}/{y}.png", "http://[::1]:8080/{z}/{x}/{y}.png", "http://a.localhost:8080/{z}/{x}/{y}.png", "http://tiles.example.org/{z}/{x}/{y}.png", "HTTP://intranet:8080/{z}/{x}/{y}.png", "http://vms.example:8080/{z}/{x}/{y}.png", "https://intranet/{z}/{x}/{y}.png", "https://tiles.internal/{z}/{x}/{y}.png", "https://tiles.local:8443/{z}/{x}/{y}.png", "https://[fd00::1]/{z}/{x}/{y}.png", "https://vms.example:8443/{z}/{x}/{y}.png"] {
            assert!(ok(good).is_ok(), "{good}");
        }
        for (a, b, c, d) in [(10, 1, 2, 3), (172, 16, 0, 1), (192, 168, 1, 1)] {
            assert!(ok(&format!("https://{a}.{b}.{c}.{d}/{{z}}/{{x}}/{{y}}.png")).is_ok(), "{a}.{b}.{c}.{d}");
        }
        let with_port = |raw: &str| template(raw, &["z", "x", "y"], &["z", "x", "y"], Some(&opened("vms.example:5290")));
        assert!(with_port("https://VMS.example:5290/{z}/{x}/{y}.png").is_err(), "the service itself");
        assert!(with_port("http://vms.example:5290/{z}/{x}/{y}.png").is_err(), "the service itself, without encryption");
        assert!(with_port("https://vms.example/{z}/{x}/{y}.png").is_ok(), "another server of its computer");
        assert!(with_port("http://vms.example/{z}/{x}/{y}.png").is_ok(), "another server of its computer");
        assert!(template("https://[2001:db8::1]:5290/{z}/{x}/{y}.png", &["z", "x", "y"], &["z"], Some(&opened("[2001:db8::1]:5290"))).is_err());
    }

    #[test]
    fn a_place_for_the_test_is_the_tile_that_holds_it_and_one_off_the_map_is_refused() {
        let at = |latitude, longitude, zoom| tile_at(Some(Place { latitude, longitude, zoom }));
        assert_eq!(tile_at(None).unwrap(), (0, 0, 0));
        assert_eq!(at(48.2082, 16.3738, 12).unwrap(), (12, 2234, 1420));
        assert_eq!(at(-33.87, 151.21, 3).unwrap(), (3, 7, 4));
        assert_eq!(at(0.0, 0.0, 1).unwrap(), (1, 1, 1));
        // The edges belong to the outermost tiles; at the deepest zoom the last column ends at 180.
        assert_eq!(at(85.0511, -180.0, 12).unwrap(), (12, 0, 0));
        assert_eq!(at(-85.0511, 180.0, 12).unwrap(), (12, 4095, 4095));
        assert_eq!(at(0.0, 180.0, 22).unwrap(), (22, (1 << 22) - 1, 1 << 21));
        for (latitude, longitude, zoom) in [(85.06, 0.0, 1), (-90.0, 0.0, 1), (0.0, 180.1, 1), (0.0, -181.0, 1), (0.0, 0.0, 23), (0.0, 0.0, 4_000_000_000), (f64::NAN, 0.0, 1), (0.0, f64::INFINITY, 1)] {
            assert!(at(latitude, longitude, zoom).is_err(), "{latitude} {longitude} {zoom}");
        }
    }

    #[test]
    fn an_address_has_the_places_it_needs_and_no_others_and_no_key_written_into_it() {
        assert!(ok("https://tiles.example.org/{z}/{x}.png").is_err(), "no row");
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}/{w}.png").is_err(), "a place nobody fills");
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}?key=Real-Key-5521").is_err());
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}?subscription-key=Real-Key-5521").is_err());
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}?api_token=abc&x=1").is_err());
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}?key={key}&style=a").is_ok());
        assert!(ok(&format!("https://tiles.example.org/{{z}}/{{x}}/{{y}}?{}", "a".repeat(2000))).is_err(), "too long");
        // The glyphs of a style and the style itself have their own places.
        assert!(template("https://fonts.example.org/{fontstack}/{range}.pbf", &["fontstack", "range", "key"], &["fontstack", "range"], None).is_ok());
        assert!(template("https://fonts.example.org/{fontstack}.pbf", &["fontstack", "range", "key"], &["fontstack", "range"], None).is_err());
        assert!(template("https://style.example.org/{z}/style.json", &["key"], &[], None).is_err());
        assert_eq!(fill("https://t.example/{z}/{x}/{y}?k={key}", &[("z", "3"), ("x", "4"), ("y", "5"), ("key", &encoded("a b&c"))]), "https://t.example/3/4/5?k=a%20b%26c");
    }

    #[test]
    fn a_name_may_lead_into_the_own_network_and_to_loopback_or_a_link_local_address_in_any_form_may_not() {
        let v4 = |a: u8, b: u8, c: u8, d: u8| std::net::Ipv4Addr::new(a, b, c, d);
        for ip in [v4(10, 0, 0, 1), v4(172, 20, 1, 1), v4(192, 168, 0, 9), v4(100, 100, 1, 1)] {
            assert!(may_be_reached(ip.into()) && may_be_reached(ip.to_ipv6_mapped().into()), "{ip}");
        }
        for ip in ["127.0.0.1", "::ffff:127.0.0.1", "169.254.1.1", "::ffff:169.254.169.254", "0.1.2.3", "198.18.0.1", "192.0.0.8", "240.0.0.1", "224.0.0.1", "::1", "::", "fe80::1", "ff02::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "64:ff9b::7f00:1", "2002:7f00:1::", "2002:a9fe:a9fe::", "::7f00:1", "64:ff9b:1::1", "64:ff9b:1:ffff::8"] {
            assert!(!may_be_reached(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "203.0.113.9", "2001:db8::1", "2606:4700::1111", "::ffff:8.8.8.8", "::808:808", "fd00::1"] {
            assert!(may_be_reached(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_pair_of_a_light_and_a_dark_entry_is_not_a_chain_and_a_key_belongs_to_an_address_that_has_a_place_for_it() {
        let entry = |name: &str| TileServer { name: name.into(), url: "https://t.example.org/{z}/{x}/{y}.png".into(), ..Default::default() };
        let (light, dark) = (entry("Light"), entry("Dark"));
        let ask = |v: Value| serde_json::from_value::<Asked>(v).unwrap();
        let others = vec![dark.clone()];
        assert_eq!(shaped(ask(json!({ "dark": dark.id.to_string() })), &light, &others, None).unwrap().0.dark, Some(dark.id));
        assert!(shaped(ask(json!({ "dark": Uuid::new_v4().to_string() })), &light, &others, None).is_err(), "not an entry");
        assert!(shaped(ask(json!({ "dark": light.id.to_string() })), &light, std::slice::from_ref(&light), None).is_err(), "not itself");
        assert!(pair_ok(std::slice::from_ref(&dark), light.id, dark.id));
        assert!(!pair_ok(std::slice::from_ref(&dark), light.id, Uuid::new_v4()), "gone meanwhile");
        assert!(!pair_ok(&[TileServer { dark: Some(Uuid::new_v4()), ..dark.clone() }], light.id, dark.id), "became a light one meanwhile");
        assert!(!pair_ok(&[dark.clone(), TileServer { dark: Some(light.id), ..entry("Other") }], light.id, dark.id), "became a dark one meanwhile");
        assert!(!pair_ok(&[dark.clone(), TileServer { dark: Some(dark.id), ..entry("Other") }], light.id, dark.id), "taken as dark one by another");
        let paired = TileServer { dark: Some(Uuid::new_v4()), ..dark.clone() };
        assert!(shaped(ask(json!({ "dark": paired.id.to_string() })), &light, &[paired], None).is_err(), "a dark one that has a dark one");
        let takes = TileServer { dark: Some(light.id), ..dark.clone() };
        assert!(shaped(ask(json!({ "dark": dark.id.to_string() })), &light, &[takes], None).is_err(), "a light one that is a dark one");
        assert!(shaped(ask(json!({ "key": "Some-Key-1" })), &light, &[], None).is_err(), "no place for the key in the address");
        let keyed = TileServer { url: "https://t.example.org/{z}/{x}/{y}.png?k={key}".into(), ..entry("Keyed") };
        assert!(shaped(ask(json!({})), &keyed, &[], None).is_err(), "a place for the key, and no key");
        let (t, key) = shaped(ask(json!({ "key": "Some-Key-1" })), &keyed, &[], None).unwrap();
        assert!(t.key_set && matches!(key, KeyChange::Set(_)));
        assert!(shaped(ask(json!({ "key": "has space" })), &keyed, &[], None).is_err());
        let (t, _) = shaped(ask(json!({ "clearKey": true, "url": "https://t.example.org/{z}/{x}/{y}.png" })), &TileServer { key_set: true, ..keyed }, &[], None).unwrap();
        assert!(!t.key_set);
        // A raster entry has no style; a vector entry needs one.
        assert!(shaped(ask(json!({ "styleUrl": "https://t.example.org/style.json" })), &light, &[], None).is_err());
        assert!(shaped(ask(json!({ "kind": "vector" })), &light, &[], None).is_err());
        assert!(shaped(ask(json!({ "kind": "vector", "styleUrl": "https://t.example.org/style.json", "glyphsUrl": "https://t.example.org/f/{fontstack}/{range}.pbf" })), &light, &[], None).is_ok());
        assert!(shaped(ask(json!({ "kind": "wms" })), &light, &[], None).is_err());
        // The search address has the place of the text, and no other.
        for (address, good) in [("https://find.example.org/search?format=jsonv2&q={q}", true), ("https://find.example.org/search?format=jsonv2", false), ("https://find.example.org/{z}?q={q}", false), ("https://{q}.example.org/search", false), ("http://find.example.org/search?q={q}", true), ("ftp://find.example.org/search?q={q}", false), ("https://localhost/search?q={q}", true)] {
            assert_eq!(shaped(ask(json!({ "geocoder": address })), &light, &[], None).is_ok(), good, "{address}");
        }
    }
}
