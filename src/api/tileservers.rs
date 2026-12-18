//! Tile servers: the entries of the settings under Visuals that say where the pictures of a geographic map come from
//! (a raster template, or a vector style with its tiles, glyphs and sprites). Administrators only (`viewitems`). The
//! page never learns an address to call, and never a key: a key is kept sealed (`Store::tile_key`) and sent by
//! the service alone (`tiles.rs`); an entry says only that one is set. Every address is checked here, when it is saved
//! and again before each call: https, no login in it, and never this computer, a private network or the host the page
//! was opened with.

use std::net::IpAddr;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Uri};
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::dashboards::own_host;
use super::{bad, conflict, kept, name_of, not_found, not_too_often, note, note_refused, ApiError, App, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::models::{cut, TileServer};
use crate::store::KeyChange;

const KINDS: [&str; 2] = ["raster", "vector"];
const ENTRIES_AT_MOST: usize = 20;
const ADDRESS_AT_MOST: usize = 2000;
const ATTRIBUTION_AT_MOST: usize = 300;
const KEY_AT_MOST: usize = 500;
/// Entries made, changed and deleted by one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const WHAT: &str = "This tile server";
/// Where the service puts the key: in the address, never in a header or a body of the page.
pub const KEY_HERE: &str = "{key}";
/// Words that make a query name look like a key: the key belongs into the key field.
const SECRET_NAMES: [&str; 8] = ["key", "token", "secret", "password", "passwd", "pwd", "auth", "sig"];

// ---------- addresses

/// Whether an address of the internet may be called: not this computer, not a private or special network.
/// (The documentation ranges are left alone: nothing is there, and the tests use them.)
pub fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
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
                return is_public(inner);
            }
            !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80 || (s[0] == 0x2001 && s[1] == 0))
        }
    }
}

/// Ports of a stand-in server of a test, which only a test may call (on loopback, over http).
#[cfg(test)]
static TEST_PORTS: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub fn allow_stand_in(port: u16) {
    TEST_PORTS.lock().unwrap().push(port);
}

/// Whether `url` may be called: https, a host, no login in it, and never this service, this computer, a private
/// network or the host the page was opened with. A name is checked again when it is resolved (`tiles::PublicOnly`).
pub fn may_be_called(url: &reqwest::Url, own_host: Option<&str>) -> Result<(), String> {
    #[cfg(test)]
    if url.host_str() == Some("127.0.0.1") && url.port().is_some_and(|p| TEST_PORTS.lock().unwrap().contains(&p)) {
        return Ok(());
    }
    if url.scheme() != "https" {
        return Err("Only addresses that begin with https:// are used.".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("An address must not carry a user name or password.".into());
    }
    let host = url.host_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    let here = || "A tile server is on the internet: not this computer, not a private network, not this service.".to_string();
    if host.is_empty() {
        return Err("This is not an address of a page.".into());
    }
    if own_host.is_some_and(|o| o.trim_end_matches('.').eq_ignore_ascii_case(&host)) {
        return Err(here());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return if is_public(ip) { Ok(()) } else { Err(here()) };
    }
    // A name without a dot is one of the local network; these endings are never the internet.
    let local = !host.contains('.') || host == "localhost" || [".localhost", ".local", ".internal", ".localdomain", ".lan", ".home.arpa", ".intranet", ".corp"].iter().any(|e| host.ends_with(e));
    if local { Err(here()) } else { Ok(()) }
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
pub fn template(raw: &str, places: &[&str], needs: &[&str], own_host: Option<&str>) -> Result<String, String> {
    let raw = raw.trim();
    if raw.chars().count() > ADDRESS_AT_MOST || raw.chars().any(char::is_control) {
        return Err(format!("An address has at most {ADDRESS_AT_MOST} characters, on one line."));
    }
    let rest = raw.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).map(|_| &raw[8..]).ok_or("Only addresses that begin with https:// are used.")?;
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
    may_be_called(&url, own_host)?;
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
    /// A key to set; absent or empty keeps the one there is.
    key: Option<String>,
    clear_key: bool,
    /// The id of the dark entry; empty for none.
    dark: Option<String>,
    geocoder: Option<String>,
    active: Option<bool>,
    modified: Option<DateTime<Utc>>,
}

fn pick(asked: &Option<String>, before: &str) -> String {
    asked.clone().unwrap_or_else(|| before.to_string())
}

/// What was asked, checked, over what was there before: the entry, and what happens to its key.
fn shaped(asked: Asked, before: &TileServer, others: &[TileServer], own_host: Option<&str>) -> Result<(TileServer, KeyChange), ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "A tile server", NAME_AT_MOST)?;
    let kind = pick(&asked.kind, &before.kind);
    if !KINDS.contains(&kind.as_str()) {
        return Err(bad("A tile server gives raster tiles or a vector style."));
    }
    let raster = kind == "raster";
    let url = template(&pick(&asked.url, &before.url), &["z", "x", "y", "key"], &["z", "x", "y"], own_host).map_err(bad)?;
    let (style_url, glyphs_url, sprite_url) = (pick(&asked.style_url, &before.style_url), pick(&asked.glyphs_url, &before.glyphs_url), pick(&asked.sprite_url, &before.sprite_url));
    let optional = |raw: &str, places: &[&str], needs: &[&str]| if raw.trim().is_empty() { Ok(String::new()) } else { template(raw, places, needs, own_host).map_err(bad) };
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
    Ok((TileServer { id: before.id, name, kind, url, style_url, glyphs_url, sprite_url, attribution, key_set, dark, geocoder, active, modified: before.modified }, key))
}

/// Whether `dark` may be the dark entry of `id` among `all`: it has none of its own, `id` is nobody's dark one, and it
/// is nobody else's dark one.
fn pair_ok(all: &[TileServer], id: Uuid, dark: Uuid) -> bool {
    all.iter().find(|o| o.id == dark).is_some_and(|o| o.dark.is_none()) && !all.iter().any(|o| o.dark == Some(id) || (o.id != id && o.dark == Some(dark)))
}

/// An entry in words, for Activity: its kind, the host (never the whole address, never the key).
fn words(t: &TileServer) -> String {
    format!("{}, {}, {}{}", t.kind, host_of(&t.url), if t.key_set { "key set" } else { "no key" }, if t.active { ", active" } else { "" })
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
    let (mut t, key) = shaped(asked, &TileServer::default(), &others, own_host(&uri, &headers).as_deref()).map_err(&refused)?;
    let seen = t.modified;
    let written = write(&app, &mut t, key, true, seen);
    note(&app, &who, "Tile server created", &format!("{}: {}", t.name, words(&t)), &written);
    written?;
    Ok(Json(json!(t)))
}

/// `PUT /api/viewitems/tileservers/{id}`: an entry changed.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<super::Me>, Path(id): Path<Uuid>, uri: Uri, headers: HeaderMap, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "tile server changes", CHANGES_A_MINUTE)?;
    let before = app.store.tile_server(id).ok_or_else(|| not_found(WHAT))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Tile server changed", &before.name, &e); e };
    super::unchanged_since(Some(super::must_name_modified(asked.modified).map_err(&refused)?), before.modified, WHAT, OPEN_AGAIN).map_err(&refused)?;
    let others = app.store.tile_servers();
    let (mut t, key) = shaped(asked, &before, &others, own_host(&uri, &headers).as_deref()).map_err(&refused)?;
    let parts = changes(&before, &t, &key);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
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
    use serde_json::Value;

    fn ok(raw: &str) -> Result<String, String> {
        template(raw, &["z", "x", "y", "key"], &["z", "x", "y"], Some("vms.example"))
    }

    #[test]
    fn an_address_is_https_on_the_internet_and_never_this_computer_or_a_private_network() {
        assert!(ok("https://tiles.example.org/{z}/{x}/{y}.png").is_ok());
        assert!(ok("HTTPS://tiles.example.org/{z}/{x}/{y}.png?subscription-key={key}").is_ok());
        assert!(ok("https://203.0.113.9:8443/{z}/{x}/{y}.png").is_ok());
        for bad in [
            "http://tiles.example.org/{z}/{x}/{y}.png",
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
            "https://[fd00::1]/{z}/{x}/{y}.png",
            "https://[64:ff9b::7f00:1]/{z}/{x}/{y}.png",
            "https://[2002:7f00:1::]/{z}/{x}/{y}.png",
            "https://169.254.169.254/latest/meta-data/{z}{x}{y}",
            "https://100.64.0.1/{z}/{x}/{y}.png",
            "https://0.0.0.0/{z}/{x}/{y}.png",
            "https://224.0.0.1/{z}/{x}/{y}.png",
            "https://255.255.255.255/{z}/{x}/{y}.png",
            "https://intranet/{z}/{x}/{y}.png",
            "https://tiles.internal/{z}/{x}/{y}.png",
            "https://printer.local/{z}/{x}/{y}.png",
            "https://vms.example/{z}/{x}/{y}.png",
            "https://VMS.example./{z}/{x}/{y}.png",
            "https://{z}.example.org/{x}/{y}",
            "https:///{z}/{x}/{y}",
            "https://tiles.example.org/{z}/{x}/{y}\n.png",
        ] {
            assert!(ok(bad).is_err(), "{bad}");
        }
        // The private networks, written out of their numbers (a test that holds no such address as text).
        for (a, b, c, d) in [(10, 1, 2, 3), (172, 16, 0, 1), (172, 31, 255, 255), (192, 168, 1, 1), (10, 0, 0, 1)] {
            for bad in [format!("https://{a}.{b}.{c}.{d}/{{z}}/{{x}}/{{y}}.png"), format!("https://tiles.example.org:443@{a}.{b}.{c}.{d}/{{z}}/{{x}}/{{y}}.png")] {
                assert!(ok(&bad).is_err(), "{bad}");
            }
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
    fn the_special_networks_are_not_public_and_the_documentation_ranges_are_left_alone() {
        let private = |a: u8, b: u8, c: u8, d: u8| std::net::Ipv4Addr::new(a, b, c, d);
        let mut not_public: Vec<IpAddr> = [private(10, 0, 0, 1), private(172, 20, 1, 1), private(192, 168, 0, 9)].into_iter().map(IpAddr::from).collect();
        not_public.push(private(10, 0, 0, 1).to_ipv6_mapped().into());
        for ip in not_public {
            assert!(!is_public(ip), "{ip}");
        }
        for ip in ["127.0.0.1", "169.254.1.1", "100.100.1.1", "0.1.2.3", "198.18.0.1", "192.0.0.8", "240.0.0.1", "::1", "::", "fc00::1", "fe80::1", "ff02::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "64:ff9b::a00:1", "2002:c0a8:101::", "::a00:1", "::7f00:1", "64:ff9b:1::1", "64:ff9b:1:ffff::8"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "203.0.113.9", "198.51.100.4", "192.0.2.1", "2001:db8::1", "2606:4700::1111", "::ffff:8.8.8.8", "::808:808"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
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
        for (address, good) in [("https://find.example.org/search?format=jsonv2&q={q}", true), ("https://find.example.org/search?format=jsonv2", false), ("https://find.example.org/{z}?q={q}", false), ("https://{q}.example.org/search", false), ("http://find.example.org/search?q={q}", false), ("https://localhost/search?q={q}", false)] {
            assert_eq!(shaped(ask(json!({ "geocoder": address })), &light, &[], None).is_ok(), good, "{address}");
        }
    }
}
