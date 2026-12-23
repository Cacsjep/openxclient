//! The log of the service: openxclient.log in the data folder, also printed to the console.
//! One line per event, the same fields in the same order:
//!
//! `2026-12-10T17:23:14.940+01:00 INFO  api rid=1a2b3c4d5e6f POST /api/login status=200 ms=191 user=anna`
//!
//! time with zone and milliseconds, level, the part of the service (`api`, `milestone`, `live`,
//! `audit`, `client`, …), the id of the request it belongs to (`rid=-` for what the service does
//! by itself), then what happened with its details as `key=value` (a value with spaces in
//! quotes). The id comes from the page with every request (or is made here), is carried through
//! everything the request causes, and is what a user quotes from an error message.
//!
//! Levels: ERROR needs attention; WARN is degraded or tried again; INFO is one line per action of
//! a user, per call to Milestone it caused and per change of state; DEBUG is detail (what is
//! polled, calls in the background). The level is changed while the service runs.
//!
//! Files: `openxclient.log` is written to; it becomes `openxclient-<day>-<time>.log` when the day
//! changes or it reaches the size limit. Old files go after `keep_days` and, the oldest first,
//! when all together pass `max_total`. Never without a bound.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime};

const ACTIVE: &str = "openxclient.log";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
}

impl Level {
    pub fn word(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
        }
    }

    pub fn parse(text: &str) -> Option<Level> {
        match text.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Level::Error),
            "warn" | "warning" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            _ => None,
        }
    }

    fn of(n: u8) -> Level {
        match n {
            1 => Level::Error,
            2 => Level::Warn,
            4 => Level::Debug,
            _ => Level::Info,
        }
    }
}

/// How large the files may get. Setting `logLimits`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub file_bytes: u64,
    pub keep_days: u32,
    pub total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { file_bytes: 20 * 1024 * 1024, keep_days: 30, total_bytes: 500 * 1024 * 1024 }
    }
}

impl Limits {
    /// From what was typed: megabytes and days, held to what makes sense.
    pub fn of(file_mb: u64, keep_days: u32, total_mb: u64) -> Limits {
        let file_mb = file_mb.clamp(1, 200);
        Limits { file_bytes: file_mb * 1024 * 1024, keep_days: keep_days.clamp(1, 365), total_bytes: total_mb.clamp(file_mb * 2, 10_000) * 1024 * 1024 }
    }
}

struct Logger {
    dir: PathBuf,
    file: Option<File>,
    size: u64,
    /// The day the lines of the file in use are of.
    day: chrono::NaiveDate,
    limits: Limits,
    /// Moves the file aside. A test puts one here that fails.
    rename: fn(&Path, &Path) -> std::io::Result<()>,
    /// While the file could not be put aside: when that is tried again.
    stuck: Option<Instant>,
}

/// Detail (DEBUG, or the detail of single parts) is on for this long at most.
pub const DETAIL_FOR: Duration = Duration::from_secs(3600);
/// A file that cannot be put aside is tried again this often, not with every line.
const ASIDE_AGAIN: Duration = Duration::from_secs(60);

static LOG: OnceLock<Mutex<Logger>> = OnceLock::new();
static LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);
/// The parts of the service that write their detail whatever the level is.
static DEBUG_PARTS: RwLock<Vec<String>> = RwLock::new(Vec::new());
/// When the level goes back to INFO by itself (seconds since 1970); 0 for never.
static REVERT_AT: AtomicI64 = AtomicI64::new(0);

/// What the tests look through: every line written while they run.
#[cfg(test)]
static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[cfg(test)]
pub fn seen() -> Vec<String> {
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

// ---------- the request a line belongs to

#[derive(Clone, Debug, Default)]
pub struct Ctx {
    pub rid: String,
    /// The request is one the service sends for the assistant (`assistant::Through`).
    pub assistant: bool,
}

tokio::task_local! {
    static CTX: Ctx;
}

/// A new id for a request or a socket: twelve characters, enough to find it and short enough to quote.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

/// The id a page sent, when it is one: letters, digits and dashes, 6 to 36 of them.
pub fn given_id(text: Option<&str>) -> Option<String> {
    let text = text?.trim();
    ((6..=36).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')).then(|| text.to_string())
}

/// The id of the request this runs for; empty for what the service does by itself.
pub fn rid() -> String {
    CTX.try_with(|c| c.rid.clone()).unwrap_or_default()
}

/// Whether this runs for the assistant.
pub fn through_assistant() -> bool {
    CTX.try_with(|c| c.assistant).unwrap_or(false)
}

/// Runs `work` as part of the request `rid`: every line it writes carries the id.
pub async fn with<F: std::future::Future>(rid: String, work: F) -> F::Output {
    with_mark(rid, false, work).await
}

/// `with`, and whether the request is the assistant's: what Activity writes meanwhile says so.
pub async fn with_mark<F: std::future::Future>(rid: String, assistant: bool, work: F) -> F::Output {
    CTX.scope(Ctx { rid, assistant }, work).await
}

/// Runs `work` as part of the request `rid`, where nothing can be waited for (a `Drop`).
pub fn with_now<R>(rid: String, work: impl FnOnce() -> R) -> R {
    CTX.sync_scope(Ctx { rid, assistant: false }, work)
}

/// `tokio::spawn` that keeps the request id: for work a request starts and does not wait for.
pub fn spawn<F>(work: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    match CTX.try_with(|c| c.clone()) {
        Ok(ctx) => tokio::spawn(CTX.scope(ctx, work)),
        Err(_) => tokio::spawn(work),
    }
}

/// The pause before background work that died starts again: doubled each time it dies again,
/// and the first one again once it had run for `BACKGROUND_SOUND`.
const BACKGROUND_FIRST: Duration = Duration::from_secs(1);
const BACKGROUND_MOST: Duration = Duration::from_secs(300);
const BACKGROUND_SOUND: Duration = Duration::from_secs(600);

/// The pause after a death, when the work had run for `ran` and the pause before was `last`.
fn background_pause(last: Option<Duration>, ran: Duration) -> Duration {
    match last {
        Some(last) if ran < BACKGROUND_SOUND => (last * 2).min(BACKGROUND_MOST),
        _ => BACKGROUND_FIRST,
    }
}

/// Background work of the service that runs for as long as it does (`main.rs` starts it): `start`
/// makes it, from nothing. Nothing in it is meant to panic; should it anyway, one ERROR line says
/// which work and what the panic said, and after a pause it is started again. Work that returns
/// (the service is stopping) is not started again.
pub fn background<F, W>(name: &'static str, start: F) -> tokio::task::JoinHandle<()>
where
    F: Fn() -> W + Send + 'static,
    W: std::future::Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut pause = None;
        loop {
            let began = tokio::time::Instant::now();
            let died = match tokio::spawn(start()).await {
                Err(e) if e.is_panic() => e.into_panic(),
                // It returned, or the runtime is going.
                _ => return,
            };
            let said = died.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| died.downcast_ref::<String>().cloned()).unwrap_or_default();
            let wait = background_pause(pause, began.elapsed());
            pause = Some(wait);
            emit(Level::Error, "background", &format!("background work stopped unexpectedly and starts again {} pause_s={} {}", kv("work", name), wait.as_secs(), kv("said", &said)));
            tokio::time::sleep(wait).await;
        }
    })
}

// ---------- levels

/// The level, the parts that write their detail anyway, and the seconds until it is INFO again.
pub fn level() -> (Level, Vec<String>, Option<i64>) {
    revert_if_due();
    let until = REVERT_AT.load(Ordering::Relaxed);
    (Level::of(LEVEL.load(Ordering::Relaxed)), DEBUG_PARTS.read().unwrap_or_else(|e| e.into_inner()).clone(), (until > 0).then(|| (until - chrono::Utc::now().timestamp()).max(0)))
}

/// When a level goes back by itself: detail always does, after `DETAIL_FOR` at the latest,
/// whatever was asked for. It is switched on to catch one thing and then forgotten. INFO without
/// detail is where every level goes back to: nothing is pending there.
fn reverts(level: Level, detail_of_parts: bool, asked: Option<Duration>) -> Option<Duration> {
    if level == Level::Debug || detail_of_parts {
        Some(asked.unwrap_or(DETAIL_FOR).min(DETAIL_FOR))
    } else if level == Level::Info {
        None
    } else {
        asked
    }
}

/// Sets the level from now on. `revert_after`: back to INFO (and no parts) after that long;
/// with DEBUG or parts that is an hour at most, also when nothing or more was asked for.
pub fn set_level(level: Level, parts: Vec<String>, revert_after: Option<Duration>) {
    let parts: Vec<String> = parts.into_iter().map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty() && p.len() <= 24 && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')).take(16).collect();
    let revert_after = reverts(level, !parts.is_empty(), revert_after);
    LEVEL.store(level as u8, Ordering::Relaxed);
    *DEBUG_PARTS.write().unwrap_or_else(|e| e.into_inner()) = parts.clone();
    REVERT_AT.store(revert_after.map_or(0, |d| chrono::Utc::now().timestamp() + d.as_secs() as i64), Ordering::Relaxed);
    emit(Level::Info, "log", &format!("level set {}{}{}", kv("level", level.word()), if parts.is_empty() { String::new() } else { format!(" {}", kv("debug_parts", &parts.join(","))) }, revert_after.map(|d| format!(" revert_in_s={}", d.as_secs())).unwrap_or_default()));
}

fn revert_if_due() {
    let until = REVERT_AT.load(Ordering::Relaxed);
    if until > 0 && chrono::Utc::now().timestamp() >= until && REVERT_AT.compare_exchange(until, 0, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        LEVEL.store(Level::Info as u8, Ordering::Relaxed);
        DEBUG_PARTS.write().unwrap_or_else(|e| e.into_inner()).clear();
        emit(Level::Info, "log", "level back to INFO by itself");
    }
}

/// The part of the service a module belongs to: "openxclient::api::viewing" is "api".
pub fn part(module: &str) -> &str {
    let mut names = module.split("::");
    let first = names.next().unwrap_or("");
    names.next().unwrap_or(if first.is_empty() || first == "openxclient" { "main" } else { first })
}

/// Whether a line of this level from this part is written now.
pub fn on(level: Level, part: &str) -> bool {
    if REVERT_AT.load(Ordering::Relaxed) > 0 {
        revert_if_due();
    }
    level as u8 <= LEVEL.load(Ordering::Relaxed) || (level == Level::Debug && DEBUG_PARTS.read().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == part))
}

// ---------- writing

/// `key=value`, the value in quotes when it has a space, a quote or is empty.
pub fn kv(key: &str, value: &str) -> String {
    if !value.is_empty() && !value.contains([' ', '"', '=', '\t']) {
        return format!("{key}={value}");
    }
    format!("{key}=\"{}\"", in_quotes(value))
}

/// A value as `kv` writes it between its quotes. Whoever looks for a value in a log line looks for this too.
pub fn in_quotes(value: &str) -> String {
    value.replace('"', "'")
}

/// One line: no line breaks, no control characters.
fn one_line(text: &str) -> String {
    let text = text.replace("\r\n", " | ").replace(['\n', '\r'], " | ");
    if text.chars().any(|c| c.is_control()) { text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect() } else { text }
}

fn secret_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '&' | ';' | ',' | ')' | '|')
}

/// A private key in PEM, on one line or over many: it goes whole, to its end or to the end of
/// the text when that was cut off.
pub fn without_keys(text: &str) -> Cow<'_, str> {
    if !text.contains("PRIVATE KEY-----") {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(from) = rest.find("-----BEGIN ") {
        let after = &rest[from..];
        let label = after[11..].find("-----").map(|end| &after[11..11 + end]);
        if !label.is_some_and(|l| l.ends_with("PRIVATE KEY") && l.len() <= 40) {
            // A certificate, a request: not a key. Looked on behind it.
            out.push_str(&rest[..from + 11]);
            rest = &rest[from + 11..];
            continue;
        }
        out.push_str(&rest[..from]);
        out.push_str("<private key removed>");
        rest = match after.find("-----END ").and_then(|end| after[end..].find("KEY-----").map(|k| end + k + 8)) {
            Some(end) => &after[end..],
            None => "",
        };
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// A software licence code of Milestone at the start of `text` ("M01-C01-262-01-AB12CD"): its
/// length. The id of a camera (8-4-4-4-12 hexadecimal) has another shape and is none.
pub fn licence_code(text: &[u8]) -> Option<usize> {
    const SHAPE: &[u8] = b"A99-A99-999-99-XXXXXX";
    if text.len() < SHAPE.len() || text.get(SHAPE.len()).is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    SHAPE.iter().zip(text).all(|(shape, c)| match shape {
        b'A' => c.is_ascii_uppercase(),
        b'9' => c.is_ascii_digit(),
        b'X' => c.is_ascii_digit() || c.is_ascii_uppercase(),
        other => c == other,
    }).then_some(SHAPE.len())
}

/// What a secret is named by, in a query or a form (`password=…`) and as the end of a key in
/// JSON (`"clientSecret": "…"`).
const SECRET_NAMES: [&str; 7] = ["password", "pwd", "passphrase", "token", "secret", "apikey", "api_key"];

/// `"password": "…"` at the start of `rest`, also with its quotes escaped (JSON inside JSON) or
/// as single ones (`kv` turns them): where the value starts and how long it is. Only a text is
/// a secret: `"passwordStored": true` and `"passwordLastModified"` are none.
fn json_secret(rest: &str, low: &str) -> Option<(usize, usize)> {
    let bytes = rest.as_bytes();
    let quote = bytes[0];
    let close = 1 + bytes[1..].iter().take(48).position(|c| *c == quote)?;
    let key = low[1..close].trim_end_matches('\\');
    if !key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')) || !SECRET_NAMES.iter().chain(&["credential", "credentials"]).any(|name| key.ends_with(name)) {
        return None;
    }
    let mut at = close + 1;
    let spaces = |at: &mut usize| while bytes.get(*at).is_some_and(|c| *c == b' ') { *at += 1 };
    spaces(&mut at);
    if bytes.get(at) != Some(&b':') {
        return None;
    }
    at += 1;
    spaces(&mut at);
    let escaped = bytes.get(at) == Some(&b'\\');
    at += usize::from(escaped);
    let open = *bytes.get(at).filter(|c| matches!(c, b'"' | b'\''))?;
    at += 1;
    // An escaped text ends at its escaped quote; a plain one at the first quote that is not escaped.
    let mut end = at;
    while end < bytes.len() && !(bytes[end] == open && (escaped || bytes[end - 1] != b'\\')) {
        end += 1;
    }
    let end = if escaped && end < bytes.len() && bytes[end - 1] == b'\\' && end > at { end - 1 } else { end };
    Some((at, end - at))
}

/// What must never be written, wherever a text came from: a token for the recording servers
/// (`TOKEN#…`), a token of the identity server (`eyJ…`), what follows `Bearer` in any letters,
/// the session cookie, the value of anything named like a password or a token in a query, a
/// form or JSON, a private key in PEM and a licence code. The last line of defence: what writes
/// a line leaves secrets out by itself. Shared with the server report (`Cleaner`).
pub fn scrub(text: &str) -> Cow<'_, str> {
    match without_keys(text) {
        Cow::Borrowed(text) => scrubbed(text).map_or(Cow::Borrowed(text), Cow::Owned),
        Cow::Owned(text) => Cow::Owned(scrubbed(&text).unwrap_or(text)),
    }
}

/// None when nothing in the text looks like a secret: most lines.
fn scrubbed(text: &str) -> Option<String> {
    let low = text.to_ascii_lowercase();
    let bytes = text.as_bytes();
    let coded = |at: usize| bytes.len() >= at + 21 && bytes[at + 3] == b'-' && bytes[at + 7] == b'-' && licence_code(&bytes[at..]).is_some();
    if !(text.contains("TOKEN#") || text.contains("eyJ") || low.contains("bearer ") || low.contains("c_session=") || SECRET_NAMES.iter().any(|n| low.contains(n)) || low.contains("credential") || (0..bytes.len()).any(coded)) {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    'text: while i < text.len() {
        let (rest, low_rest) = (&text[i..], &low[i..]);
        let value_end = |value: &str| value.find(secret_end).unwrap_or(value.len());
        if let Some(value) = rest.strip_prefix("TOKEN#") {
            out.push_str("TOKEN#***");
            i += 6 + value_end(value);
            continue;
        }
        if rest.starts_with("eyJ") && value_end(rest) >= 23 {
            out.push_str("<token>");
            i += value_end(rest);
            continue;
        }
        if low_rest.starts_with("bearer ") {
            // A token, not a word: "bearer authentication failed" stays.
            let value = &rest[7..];
            let end = value_end(value);
            if end >= 8 && !value[..end].bytes().all(|c| c.is_ascii_alphabetic()) {
                out.push_str(&rest[..7]);
                out.push_str("***");
                i += 7 + end;
                continue;
            }
        }
        // The cookie of a session, also under the name it had before the product was renamed.
        for name in ["oxc_session=", "mc_session="] {
            if low_rest.starts_with(name) && value_end(&rest[name.len()..]) > 0 {
                out.push_str(&rest[..name.len()]);
                out.push_str("***");
                i += name.len() + value_end(&rest[name.len()..]);
                continue 'text;
            }
        }
        for name in SECRET_NAMES {
            if low_rest.starts_with(name) && rest.as_bytes().get(name.len()) == Some(&b'=') {
                let value = &rest[name.len() + 1..];
                // A value in quotes ends at the closing one.
                let end = match value.chars().next().filter(|q| matches!(q, '"' | '\'')) {
                    Some(q) => value[1..].find(q).map_or(value.len(), |at| at + 2),
                    None => value_end(value),
                };
                out.push_str(&rest[..name.len() + 1]);
                out.push_str("***");
                i += name.len() + 1 + end;
                continue 'text;
            }
        }
        if matches!(rest.as_bytes()[0], b'"' | b'\'') {
            if let Some((from, len)) = json_secret(rest, low_rest) {
                out.push_str(&rest[..from]);
                out.push_str("***");
                i += from + len;
                continue;
            }
        }
        if coded(i) && !text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric()) {
            out.push_str("***");
            i += 21;
            continue;
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push(c);
        i += c.len_utf8();
    }
    Some(out)
}

/// Says where the log goes and how large it may get. Before this, lines only reach the console.
pub fn init(dir: &Path, limits: Limits) {
    let path = dir.join(ACTIVE);
    let file = OpenOptions::new().create(true).append(true).open(&path).ok();
    let meta = std::fs::metadata(&path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    // A file with lines of an earlier day is put aside with the first line of today.
    let day = meta.filter(|m| m.len() > 0).and_then(|m| m.modified().ok()).map(|t| chrono::DateTime::<chrono::Local>::from(t).date_naive()).unwrap_or_else(|| chrono::Local::now().date_naive());
    if LOG.set(Mutex::new(Logger { dir: dir.to_path_buf(), file, size, day, limits, rename: move_file, stuck: None })).is_err() {
        set_limits(limits);
    }
}

pub fn set_limits(limits: Limits) {
    if let Some(lock) = LOG.get() {
        let mut log = lock.lock().unwrap_or_else(|e| e.into_inner());
        log.limits = limits;
        prune(&log.dir, limits, SystemTime::now());
    }
}

pub fn limits() -> Limits {
    LOG.get().map(|l| l.lock().unwrap_or_else(|e| e.into_inner()).limits).unwrap_or_default()
}

/// The files that were put aside, the newest first, with their sizes and times.
fn put_aside(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut all: Vec<(PathBuf, u64, SystemTime)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            // Also the files of before the product was renamed, in a data folder that was kept: nothing writes them any more.
            name != ACTIVE && (name.starts_with("openxclient") || name.starts_with("commander")) && name.ends_with(".log")
        })
        .filter_map(|e| e.metadata().ok().map(|m| (e.path(), m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH))))
        .collect();
    all.sort_by_key(|f| std::cmp::Reverse(f.2));
    all
}

/// Deletes what is too old, then the oldest until all files together fit.
fn prune(dir: &Path, limits: Limits, now: SystemTime) {
    let active = std::fs::metadata(dir.join(ACTIVE)).map(|m| m.len()).unwrap_or(0);
    let oldest = now.checked_sub(Duration::from_secs(u64::from(limits.keep_days) * 86400)).unwrap_or(SystemTime::UNIX_EPOCH);
    let mut total = active;
    for (path, size, at) in put_aside(dir) {
        if at < oldest || total + size > limits.total_bytes {
            let _ = std::fs::remove_file(path);
        } else {
            total += size;
        }
    }
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

fn open(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// A line as it is written: time, level, part, request id, text.
fn line_of(now: chrono::DateTime<chrono::Local>, level: Level, part: &str, rid: &str, text: &str) -> String {
    format!("{} {:<5} {part} rid={} {}\n", now.format("%Y-%m-%dT%H:%M:%S%.3f%:z"), level.word(), if rid.is_empty() { "-" } else { rid }, scrub(&one_line(text)))
}

/// To the console, and to where the tests look.
fn show(line: &str) {
    print!("{line}");
    #[cfg(test)]
    SEEN.lock().unwrap_or_else(|e| e.into_inner()).push(line.to_string());
}

impl Logger {
    /// A line of the log about itself, written where it stands.
    fn note(&mut self, now: chrono::DateTime<chrono::Local>, level: Level, text: &str) {
        let line = line_of(now, level, "log", "", text);
        show(&line);
        self.append(&line);
    }

    fn append(&mut self, line: &str) {
        if let Some(file) = self.file.as_mut() {
            if file.write_all(line.as_bytes()).is_ok() {
                self.size += line.len() as u64;
            }
        }
    }

    /// Puts the file aside and starts a new one. When it cannot be moved (something holds it)
    /// nothing is emptied: the lines go on into the same file, which is said once, and the move
    /// is tried again a minute later. Only past twice the size limit the bound counts more than
    /// one file: it is copied aside and then emptied, so that no line is lost as long as the
    /// copy works; a file that can neither be moved nor copied is emptied, or the disk fills.
    fn rotate(&mut self, now: chrono::DateTime<chrono::Local>) {
        let over = self.size > self.limits.file_bytes * 2;
        if self.stuck.is_some_and(|again| Instant::now() < again) && !over {
            return;
        }
        let path = self.dir.join(ACTIVE);
        let stamp = format!("openxclient-{}-{}", self.day.format("%Y%m%d"), now.format("%H%M%S%3f"));
        // Never onto a file that is there: a rename would replace it.
        let aside = (0..1000).map(|n| self.dir.join(if n == 0 { format!("{stamp}.log") } else { format!("{stamp}-{n}.log") })).find(|p| !p.exists()).unwrap_or_else(|| self.dir.join(format!("{stamp}.log")));
        self.file = None;
        let mut said = None;
        if let Err(e) = (self.rename)(&path, &aside) {
            if !over {
                let first = self.stuck.is_none();
                self.stuck = Some(Instant::now() + ASIDE_AGAIN);
                self.file = open(&path);
                if first {
                    self.note(now, Level::Warn, &format!("the log file cannot be put aside, the lines go on into it {} {} (said once until it works again)", kv("file", &path.to_string_lossy()), kv("said", &e.to_string())));
                }
                return;
            }
            let copied = std::fs::copy(&path, &aside).is_ok();
            let _ = OpenOptions::new().write(true).truncate(true).open(&path);
            said = Some((Level::Warn, if copied { format!("the log file could not be put aside and was copied instead {}", kv("copy", &aside.to_string_lossy())) } else { "the log file could neither be put aside nor copied and was emptied at twice its size limit: earlier lines are lost".to_string() }));
        } else if self.stuck.is_some() {
            said = Some((Level::Info, "the log file is put aside again".to_string()));
        }
        self.stuck = None;
        self.file = open(&path);
        self.size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.day = now.date_naive();
        prune(&self.dir, self.limits, SystemTime::now());
        if let Some((level, text)) = said {
            self.note(now, level, &text);
        }
    }

    /// One line into the file, which is put aside first when the day changed or it is full.
    fn put(&mut self, line: &str, now: chrono::DateTime<chrono::Local>) {
        if self.size > 0 && (self.day != now.date_naive() || self.size + line.len() as u64 > self.limits.file_bytes) {
            self.rotate(now);
        }
        if self.file.is_none() {
            let path = self.dir.join(ACTIVE);
            self.file = open(&path);
            self.size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        }
        if self.size == 0 {
            self.day = now.date_naive();
        }
        self.append(line);
    }
}

/// Writes one line. `part` is the part of the service it is about.
pub fn emit(level: Level, part: &str, text: &str) {
    let now = chrono::Local::now();
    let line = line_of(now, level, part, &rid(), text);
    crate::statistics::logged(level);
    show(&line);
    let Some(lock) = LOG.get() else { return };
    lock.lock().unwrap_or_else(|e| e.into_inner()).put(&line, now);
}

/// Writes a line when its level is on: what the macros call.
pub fn write(level: Level, module: &str, text: std::fmt::Arguments) {
    let part = part(module);
    if on(level, part) {
        emit(level, part, &text.to_string());
    }
}

// ---------- something that fails again and again

static TROUBLE: std::sync::LazyLock<Mutex<HashMap<String, (Instant, u32)>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));

/// A failure of something that is tried again and again (a poll, a renewal): the first one is a
/// warning, the repeats are detail, and `recovered` says when it works again and how many were left out.
pub fn trouble(part: &str, key: &str, text: &str) {
    let first = {
        let mut all = TROUBLE.lock().unwrap_or_else(|e| e.into_inner());
        let entry = all.entry(format!("{part}/{key}")).or_insert((Instant::now(), 0));
        entry.1 += 1;
        entry.1 == 1
    };
    if first {
        emit(Level::Warn, part, &format!("{text} (said once until it works again)"));
    } else if on(Level::Debug, part) {
        emit(Level::Debug, part, text);
    }
}

/// What a failure says with every number as `#`: "again in 37 s" and "again in 5 s" are one failure.
pub fn without_numbers(text: &str) -> String {
    let mut plain = String::new();
    for c in text.chars() {
        if !c.is_ascii_digit() {
            plain.push(c);
        } else if !plain.ends_with('#') {
            plain.push('#');
        }
    }
    plain
}

pub fn recovered(part: &str, key: &str, what: &str) {
    let was = TROUBLE.lock().unwrap_or_else(|e| e.into_inner()).remove(&format!("{part}/{key}"));
    if let Some((since, times)) = was {
        emit(Level::Info, part, &format!("{what} works again after_s={} failures={times}", since.elapsed().as_secs()));
    }
}

/// What failed is not tried any more (it was removed): nothing is said, and nothing of it is kept.
pub fn forget(part: &str, key: &str) {
    TROUBLE.lock().unwrap_or_else(|e| e.into_inner()).remove(&format!("{part}/{key}"));
}

#[cfg(test)]
pub fn in_trouble(part: &str, key: &str) -> bool {
    TROUBLE.lock().unwrap().contains_key(&format!("{part}/{key}"))
}

// ---------- reading

/// The files of the log, the oldest first, that have lines of the last `days` days; all with None.
pub fn files_of(days: Option<u32>) -> Vec<PathBuf> {
    let Some(lock) = LOG.get() else { return vec![] };
    let dir = lock.lock().unwrap_or_else(|e| e.into_inner()).dir.clone();
    let since = days.and_then(|d| SystemTime::now().checked_sub(Duration::from_secs(u64::from(d) * 86400)));
    let mut all: Vec<PathBuf> = put_aside(&dir).into_iter().filter(|f| since.is_none_or(|s| f.2 >= s)).map(|f| f.0).collect();
    all.reverse();
    all.push(dir.join(ACTIVE));
    all
}

/// How much of the log is looked through, the newest of it, over the files.
pub const TAIL_AT_MOST: u64 = 16 * 1024 * 1024;

/// The last lines of the log, oldest first. Reads at most the last `TAIL_AT_MOST` bytes, over the files.
pub fn tail(lines: usize) -> Vec<String> {
    let mut left = TAIL_AT_MOST;
    let mut pieces: Vec<String> = vec![];
    for path in files_of(None).into_iter().rev() {
        if left == 0 {
            break;
        }
        let Ok(mut file) = File::open(path) else { continue };
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let from = size.saturating_sub(left);
        let _ = file.seek(SeekFrom::Start(from));
        let mut bytes = Vec::new();
        let _ = file.read_to_end(&mut bytes);
        left = left.saturating_sub(bytes.len() as u64);
        let text = String::from_utf8_lossy(&bytes);
        // A line cut in the middle is left out.
        pieces.push(if from > 0 { text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default() } else { text.to_string() });
    }
    pieces.reverse();
    let all: Vec<&str> = pieces.iter().flat_map(|p| p.lines()).collect();
    all[all.len().saturating_sub(lines)..].iter().map(|l| l.to_string()).collect()
}

/// The file written to, the size of all files together and how many there are, for the log page.
pub fn files() -> (String, u64, usize) {
    let Some(lock) = LOG.get() else { return (String::new(), 0, 0) };
    let dir = lock.lock().unwrap_or_else(|e| e.into_inner()).dir.clone();
    let aside = put_aside(&dir);
    let size = aside.iter().map(|f| f.1).sum::<u64>() + std::fs::metadata(dir.join(ACTIVE)).map(|m| m.len()).unwrap_or(0);
    (dir.join(ACTIVE).to_string_lossy().to_string(), size, aside.len() + 1)
}

/// The fields of a line: (time, level, part, request id, text). None for what is no line of this log.
/// A line of an earlier version ("2026-12-07 06:47:03.372 INFO  api POST …": the time in two
/// words, no request id, the part only where the line came from a module) is read too: its time
/// with the space in it, its part when the first word is one, and no request id.
pub fn fields(line: &str) -> Option<(&str, &str, &str, &str, &str)> {
    let (time, rest) = line.split_once(' ')?;
    if !time.contains('T') {
        let (clock, rest) = rest.split_once(' ')?;
        let digits = |text: &str, marks: char| text.len() >= 8 && text.starts_with(|c: char| c.is_ascii_digit()) && text.contains(marks) && text.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'-' | b':' | b'.'));
        if !digits(time, '-') || !digits(clock, ':') {
            return None;
        }
        let time = &line[..time.len() + 1 + clock.len()];
        let (level, rest) = rest.trim_start().split_once(' ')?;
        let rest = rest.trim_start();
        Level::parse(level)?;
        return Some(match rest.split_once(' ') {
            Some((part, text)) if part.len() <= 16 && part.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') => (time, level, part, "", text),
            _ => (time, level, "", "", rest),
        });
    }
    let rest = rest.trim_start();
    let (level, rest) = rest.split_once(' ')?;
    let rest = rest.trim_start();
    Level::parse(level)?;
    let Some((part, more)) = rest.split_once(' ') else { return Some((time, level, "", "", rest)) };
    match more.strip_prefix("rid=").and_then(|m| m.split_once(' ').or(Some((m, "")))) {
        Some((rid, text)) => Some((time, level, part, if rid == "-" { "" } else { rid }, text)),
        _ => Some((time, level, "", "", rest)),
    }
}

/// A sentence without the numbers of the operating system in it ("… refused it. (os error
/// 10061)"): they say nothing to who reads the page. For what leaves the service; the log keeps them.
pub fn without_os_error(text: &str) -> Cow<'_, str> {
    if !text.contains("(os error ") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("(os error ") {
        let after = &rest[at + 10..];
        let digits = after.bytes().take_while(|c| c.is_ascii_digit() || *c == b'-').count();
        if digits == 0 || !after[digits..].starts_with(')') {
            out.push_str(&rest[..at + 10]);
            rest = after;
            continue;
        }
        out.push_str(rest[..at].trim_end_matches(' '));
        rest = &after[digits + 1..];
        // "… refused it. (os error 10061)." keeps one full stop.
        if out.ends_with('.') && rest.starts_with('.') {
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// A panic anywhere is a line with where it happened, before the usual words on the console.
pub fn catch_panics() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let said = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("").to_string();
        emit(Level::Error, "panic", &format!("the service ran into a fault {} {} {}", kv("at", &place), kv("thread", &thread), kv("said", &said)));
        usual(info);
    }));
}

/// Measures an operation: `done` writes how long it took. Slow ones are warnings.
pub struct Timer {
    what: String,
    part: &'static str,
    start: Instant,
    slow_ms: u128,
}

pub fn timer(part: &'static str, what: impl Into<String>, slow_ms: u128) -> Timer {
    Timer { what: what.into(), part, start: Instant::now(), slow_ms }
}

impl Timer {
    pub fn ms(&self) -> u128 {
        self.start.elapsed().as_millis()
    }
    pub fn done(self, outcome: &str) {
        let ms = self.ms();
        let slow = ms >= self.slow_ms;
        emit(if slow { Level::Warn } else { Level::Info }, self.part, &format!("{} {outcome} ms={ms}{}", self.what, if slow { " slow=true" } else { "" }));
    }
    pub fn failed(self, error: &str) {
        let ms = self.ms();
        emit(Level::Error, self.part, &format!("{} failed ms={ms} {}", self.what, kv("said", error)));
    }
}

#[macro_export]
macro_rules! debug { ($($arg:tt)*) => { $crate::log::write($crate::log::Level::Debug, module_path!(), format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! info { ($($arg:tt)*) => { $crate::log::write($crate::log::Level::Info, module_path!(), format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! warn { ($($arg:tt)*) => { $crate::log::write($crate::log::Level::Warn, module_path!(), format_args!($($arg)*)) }; }
#[macro_export]
macro_rules! error { ($($arg:tt)*) => { $crate::log::write($crate::log::Level::Error, module_path!(), format_args!($($arg)*)) }; }

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn background_work_that_dies_is_started_again_after_a_pause_and_work_that_returns_is_not() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let starts = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = starts.clone();
        // Dies at its first two starts, then runs until it is told to end.
        let end = std::sync::Arc::new(tokio::sync::Notify::new());
        let ending = end.clone();
        let job = background("test work", move || {
            let (n, ending) = (counted.fetch_add(1, SeqCst) + 1, ending.clone());
            async move {
                assert!(n > 2, "start {n} of the test work fails");
                ending.notified().await;
            }
        });
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert_eq!(starts.load(SeqCst), 1);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(starts.load(SeqCst), 2);
        // The second pause is twice the first.
        tokio::time::sleep(Duration::from_millis(1900)).await;
        assert_eq!(starts.load(SeqCst), 2);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(starts.load(SeqCst), 3);
        // It runs now; when it returns it is not started again, and the one who started it is told.
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert!(!job.is_finished());
        end.notify_one();
        job.await.unwrap();
        tokio::time::sleep(Duration::from_secs(3600)).await;
        assert_eq!(starts.load(SeqCst), 3);
        let told: Vec<String> = seen().into_iter().filter(|l| l.contains("work=\"test work\"")).collect();
        assert!(told.len() == 2 && told[0].contains("ERROR") && told[0].contains("pause_s=1") && told[1].contains("pause_s=2") && told[1].contains("start 2 of the test work fails"), "{told:?}");
    }

    #[test]
    fn the_pause_of_background_work_that_keeps_dying_grows_to_five_minutes_and_starts_anew_after_a_good_run() {
        let s = Duration::from_secs;
        let mut pause = None;
        let mut all = vec![];
        for _ in 0..11 {
            pause = Some(background_pause(pause, s(0)));
            all.push(pause.unwrap().as_secs());
        }
        assert_eq!(all, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
        assert_eq!((background_pause(pause, s(599)), background_pause(pause, s(600))), (s(300), s(1)));
    }

    #[test]
    fn a_line_has_its_fields_in_one_order_and_is_read_back() {
        assert_eq!(kv("user", "anna"), "user=anna");
        assert_eq!(kv("said", "This camera no longer exists"), "said=\"This camera no longer exists\"");
        assert_eq!(kv("said", "a \"b\""), "said=\"a 'b'\"");
        assert_eq!(kv("q", ""), "q=\"\"");
        assert_eq!(one_line("a\r\nb\nc\u{7}d"), "a | b | c d");
        assert_eq!((part("openxclient::api::viewing"), part("openxclient::milestone"), part("openxclient"), part("api")), ("api", "milestone", "main", "api"));
        let line = "2026-12-10T17:23:14.940+01:00 INFO  api rid=1a2b3c4d5e6f POST /api/login status=200 ms=191";
        assert_eq!(fields(line), Some(("2026-12-10T17:23:14.940+01:00", "INFO", "api", "1a2b3c4d5e6f", "POST /api/login status=200 ms=191")));
        assert_eq!(fields("2026-12-10T17:23:14.940+01:00 WARN  live rid=- camera lost"), Some(("2026-12-10T17:23:14.940+01:00", "WARN", "live", "", "camera lost")));
        assert_eq!(fields("not a line"), None);
        assert_eq!(fields("2026-12-10 not a time INFO x"), None);
        assert_eq!((given_id(Some("1a2b3c4d5e6f")), given_id(Some("short")), given_id(Some("has space 1")), given_id(Some("x\"y=1234")), given_id(None)), (Some("1a2b3c4d5e6f".to_string()), None, None, None, None));
        assert_eq!(new_id().len(), 12);
    }

    #[test]
    fn a_line_of_an_earlier_version_is_read_into_the_same_fields() {
        // The time in two words, no request id; the part where the line had one.
        assert_eq!(fields("2026-12-07 07:13:32.253 WARN  api POST /api/login 401 in 878 ms"), Some(("2026-12-07 07:13:32.253", "WARN", "api", "", "POST /api/login 401 in 878 ms")));
        assert_eq!(fields("2026-12-07 06:47:03.372 INFO  Made a self-signed certificate"), Some(("2026-12-07 06:47:03.372", "INFO", "", "", "Made a self-signed certificate")));
        assert_eq!(fields("2026-12-07 07:13:37.337 ERROR milestone POST basicUsers failed after 166 ms").map(|f| (f.1, f.2)), Some(("ERROR", "milestone")));
        assert_eq!(fields("2026-12-07 07:13:37.337 LOUD milestone x"), None);
    }

    #[test]
    fn the_numbers_of_the_operating_system_are_cut_from_what_leaves_the_service() {
        assert_eq!(without_os_error("https://vms.example did not answer: No connection could be made because the target machine actively refused it. (os error 10061)."), "https://vms.example did not answer: No connection could be made because the target machine actively refused it.");
        assert_eq!(without_os_error("a (os error 5) b (os error -2)"), "a b");
        assert!(matches!(without_os_error("nothing of it (os error x)"), Cow::Owned(ref t) if t == "nothing of it (os error x)"));
        assert!(matches!(without_os_error("plain"), Cow::Borrowed("plain")));
    }

    #[test]
    fn what_looks_like_a_secret_is_never_written() {
        assert!(matches!(scrub("GET roles status=200"), Cow::Borrowed(_)));
        assert_eq!(scrub("token TOKEN#0a1b2c3d-4e5f#vms//ServerConnector# was refused"), "token TOKEN#*** was refused");
        assert_eq!(scrub("Authorization: Bearer abcdefgh12345678 sent"), "Authorization: Bearer *** sent");
        assert_eq!(scrub("got eyJhbGciOiJSUzI1NiIsImtpZCI6IjEyMyJ9.eyJzdWIiOiJ4In0.sig-part_1 back"), "got <token> back");
        assert_eq!(scrub("cookie oxc_session=ab12cd34ef56; Path=/"), "cookie oxc_session=***; Path=/");
        assert_eq!(scrub("cookie __Host-mc_session=ab12cd34ef56; Path=/"), "cookie __Host-mc_session=***; Path=/");
        assert_eq!(scrub("form grant_type=password&username=anna&password=Hunter2-secret!&client_id=x"), "form grant_type=password&username=anna&password=***&client_id=x");
        assert_eq!(scrub("?connectionToken=abc&x=1 Password=\"x\""), "?connectionToken=***&x=1 Password=***");
        // Words that only look alike stay: "eyJ" must be long, "passwordLastModified" is no value.
        assert_eq!(scrub("eyJ short and passwordLastModified: 2026"), "eyJ short and passwordLastModified: 2026");
    }

    #[test]
    fn secrets_in_json_in_any_letters_as_keys_and_as_licence_codes_are_never_written() {
        // JSON, plain, with single quotes as `kv` leaves them, and escaped inside another text.
        assert_eq!(scrub(r#"body {"userName":"root","password":"Json-Pw-4411","port":80}"#), r#"body {"userName":"root","password":"***","port":80}"#);
        assert_eq!(scrub(r#"{"SystemInfoPassword" : "Json-Pw-4412", "access_token":"Json-Tok-4413","clientSecret":"a \"b\" Json-Pw-4414","apiKey":"Json-Key-4415"}"#), r#"{"SystemInfoPassword" : "***", "access_token":"***","clientSecret":"***","apiKey":"***"}"#);
        assert_eq!(scrub("said=\"{'password':'Json-Pw-4416','name':'x'}\""), "said=\"{'password':'***','name':'x'}\"");
        assert_eq!(scrub(r#"{"body":"{\"passphrase\":\"Json-Pw-4417\",\"n\":1}"}"#), r#"{"body":"{\"passphrase\":\"***\",\"n\":1}"}"#);
        assert_eq!(scrub(r#"{"credential":"Json-Pw-4418"#), r#"{"credential":"***"#);
        // What is no text is no secret, and a key that only starts like one is none.
        let plain = r#"{"passwordStored":true,"passwordLastModified":"2026-12-10","useDefaultCredentials":false,"tokens":3}"#;
        assert_eq!(scrub(plain), plain);
        // Bearer in any letters, and the names of tokens in a query.
        assert_eq!(scrub("authorization: bearer Low-Bearer-4419x and BEARER Up-Bearer-4420x"), "authorization: bearer *** and BEARER ***");
        assert_eq!(scrub("?token=Q-Tok-4421&refresh_token=Q-Tok-4422&access_token=Q-Tok-4423&id_token=Q-Tok-4424 apikey=Q-Key-4425"), "?token=***&refresh_token=***&access_token=***&id_token=*** apikey=***");
        // A private key, on one line as the log has it, with or without its end.
        assert_eq!(scrub("key -----BEGIN PRIVATE KEY----- | KEYBODY4426 | -----END PRIVATE KEY----- | after"), "key <private key removed> | after");
        assert_eq!(scrub("cut -----BEGIN EC PRIVATE KEY----- | KEYBODY4427"), "cut <private key removed>");
        assert_eq!(scrub("-----BEGIN CERTIFICATE----- | MIIB | -----END CERTIFICATE-----"), "-----BEGIN CERTIFICATE----- | MIIB | -----END CERTIFICATE-----");
        // A licence code, by its shape.
        assert_eq!(scrub("slc M01-C01-262-01-QX44ZT, \"M09-C12-262-01-AAAAAA\""), "slc ***, \"***\"");
        // Ordinary lines stay as they are: words, fields, ids of cameras, dates.
        for line in [
            "token renewed as=service",
            "the token was refused, bearer authentication failed",
            "POST /api/login status=200 ms=191 user=anna admin=true",
            "GET cameras/c11c11cc-111c-cccc-1111-11c111111111 status=200 ms=12 wait_ms=0 retries=0 as=service",
            "not a code: M01-C01-262-01-QX44ZTX xM01-C01-262-01-QX44ZT m01-c01-262-01-qx44zt 2026-12-10T17:23:14",
            "it's the user's 'secret' word: 'x' and a \"token\" of thanks",
            "İstanbul kapısı: password changed",
        ] {
            assert_eq!(scrub(line), line);
        }
    }

    #[test]
    fn the_request_id_goes_with_the_work_and_into_what_it_starts() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            assert_eq!(rid(), "");
            with("req-0000001".into(), async {
                assert_eq!(rid(), "req-0000001");
                emit(Level::Info, "test", "inside the request marker-7f1");
                assert_eq!(spawn(async { rid() }).await.unwrap(), "req-0000001");
                assert_eq!(tokio::spawn(async { rid() }).await.unwrap(), "");
            })
            .await;
            assert_eq!(spawn(async { rid() }).await.unwrap(), "");
        });
        let line = seen().into_iter().find(|l| l.contains("marker-7f1")).unwrap();
        assert!(line.contains(" INFO  test rid=req-0000001 inside the request"), "{line}");
        // Time with zone and milliseconds: 2026-12-10T17:23:14.940+01:00
        let time = line.split(' ').next().unwrap();
        assert!(time.len() == 29 && time.as_bytes()[10] == b'T' && time.as_bytes()[19] == b'.' && matches!(time.as_bytes()[23], b'+' | b'-'), "{time}");
    }

    #[test]
    fn a_failure_that_repeats_is_said_once_and_its_end_is_said_too() {
        trouble("test", "poll-91c", "the poll failed marker-91c");
        trouble("test", "poll-91c", "the poll failed marker-91c");
        trouble("test", "poll-91c", "the poll failed marker-91c");
        recovered("test", "poll-91c", "the poll marker-91c");
        recovered("test", "poll-91c", "the poll marker-91c");
        let lines: Vec<String> = seen().into_iter().filter(|l| l.contains("marker-91c")).collect();
        assert_eq!(lines.iter().filter(|l| l.contains(" WARN ")).count(), 1, "{lines:?}");
        assert_eq!(lines.iter().filter(|l| l.contains("works again") && l.contains("failures=3")).count(), 1, "{lines:?}");
    }

    fn logger(name: &str, limits: Limits) -> Logger {
        let dir = std::env::temp_dir().join(format!("oxc-log-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        Logger { dir, file: None, size: 0, day: chrono::Local::now().date_naive(), limits, rename: move_file, stuck: None }
    }

    /// Every line of every file of a log, whatever file it ended in.
    fn lines_in(dir: &Path) -> Vec<String> {
        let mut files: Vec<PathBuf> = put_aside(dir).into_iter().map(|f| f.0).collect();
        files.push(dir.join(ACTIVE));
        files.iter().flat_map(|f| std::fs::read_to_string(f).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>()).collect()
    }

    #[test]
    fn files_are_put_aside_by_size_and_day_and_never_grow_without_bound() {
        let limits = Limits { file_bytes: 1000, keep_days: 2, total_bytes: 3500 };
        let mut log = logger("size", limits);
        let dir = log.dir.clone();
        let now = chrono::Local::now();
        // Lines of 100 bytes, ten to a file of 1000: 54 lines are five files put aside and four lines.
        for n in 0..54i64 {
            log.put(&format!("{n:098}\r\n"), now + chrono::Duration::milliseconds(n));
            std::thread::sleep(Duration::from_millis(2));
        }
        let kept = put_aside(&dir);
        assert!(kept.iter().all(|f| f.1 == 1000), "{kept:?}");
        assert_eq!((kept.len(), log.size), (3, 400), "only what fits 3500 bytes with the file in use stays: {kept:?}");
        assert!(kept.iter().all(|f| f.0.file_name().unwrap().to_string_lossy().starts_with(&format!("openxclient-{}-", now.format("%Y%m%d")))));
        assert_eq!(lines_in(&dir).last().map(|l| l.trim_start_matches('0').to_string()), Some("53".into()));
        // The first line of another day starts a new file, however small the one before is.
        log.put("tomorrow\n", now + chrono::Duration::days(1));
        assert_eq!((log.size, std::fs::read_to_string(dir.join(ACTIVE)).unwrap().as_str()), (9, "tomorrow\n"));
        // What is older than the days to keep goes, whatever its size; the file of an earlier version counts too.
        // So do the files of before the product was renamed, in a data folder that was kept; nothing else of the folder.
        for file in ["openxclient.1.log", "commander.log", "commander-20261201-101500000.log", "commander.db", "notes.log"] {
            std::fs::write(dir.join(file), b"old").unwrap();
        }
        assert_eq!(put_aside(&dir).iter().filter(|f| f.0.file_name().unwrap().to_string_lossy().starts_with("commander")).count(), 2);
        prune(&dir, limits, SystemTime::now() + Duration::from_secs(3 * 86400));
        assert!(put_aside(&dir).is_empty());
        assert!(!dir.join("commander.log").exists() && !dir.join("commander-20261201-101500000.log").exists() && dir.join("commander.db").exists() && dir.join("notes.log").exists());
        assert_eq!(Limits::of(0, 0, 0), Limits { file_bytes: 1024 * 1024, keep_days: 1, total_bytes: 2 * 1024 * 1024 });
        assert_eq!(Limits::of(20, 30, 500), Limits::default());
        drop(log);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_log_file_that_cannot_be_put_aside_loses_no_line() {
        let mut log = logger("stuck", Limits { file_bytes: 2000, keep_days: 2, total_bytes: 1_000_000 });
        let dir = log.dir.clone();
        log.rename = |_, _| Err(std::io::Error::other("held by marker-5d2"));
        let now = chrono::Local::now();
        let mut n = 0i64;
        let mut write = |log: &mut Logger, count: i64| {
            for _ in 0..count {
                log.put(&format!("line {n:093}\r\n"), now + chrono::Duration::milliseconds(n));
                n += 1;
            }
        };
        // Past the limit: the lines go on into the same file, and that is said once.
        write(&mut log, 25);
        assert!(put_aside(&dir).is_empty() && log.stuck.is_some() && log.size > 2500);
        assert_eq!(lines_in(&dir).iter().filter(|l| l.starts_with("line ")).count(), 25);
        assert_eq!(lines_in(&dir).iter().filter(|l| l.contains(" WARN  log rid=- the log file cannot be put aside") && l.contains("marker-5d2")).count(), 1);
        // Past twice the limit it is copied aside and emptied: bounded, and still every line.
        write(&mut log, 15);
        let kept = put_aside(&dir);
        assert!(kept.len() == 1 && kept[0].1 > 4000 && log.size < 2000 && log.stuck.is_none(), "{kept:?} {}", log.size);
        assert!(lines_in(&dir).iter().any(|l| l.contains("was copied instead")));
        // When the file can be moved again, it is, and the log says so.
        write(&mut log, 20);
        assert!(log.stuck.is_some());
        log.rename = move_file;
        log.stuck = Some(Instant::now());
        write(&mut log, 12);
        let all = lines_in(&dir);
        assert_eq!(all.iter().filter(|l| l.starts_with("line ")).count(), 72, "no line is lost");
        assert!(all.iter().any(|l| l.contains("the log file is put aside again")) && put_aside(&dir).len() >= 2 && log.stuck.is_none());
        assert_eq!(seen().iter().filter(|l| l.contains("marker-5d2")).count(), 2, "once per time it is stuck");
        drop(log);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_level_can_be_changed_while_it_runs_and_detail_always_ends_after_an_hour() {
        // Only this test changes the level; "leveltest" is a part nothing else writes as.
        assert!(on(Level::Info, "leveltest") && !on(Level::Debug, "leveltest"));
        assert_eq!((Level::parse("Debug"), Level::parse("warning"), Level::parse("loud")), (Some(Level::Debug), Some(Level::Warn), None));
        // Detail ends by itself whatever was asked; a level without detail stays as long as asked.
        let (hour, day) = (Duration::from_secs(3600), Duration::from_secs(86400));
        assert_eq!((reverts(Level::Debug, false, None), reverts(Level::Debug, false, Some(day)), reverts(Level::Info, true, None), reverts(Level::Warn, true, Some(day))), (Some(hour), Some(hour), Some(hour), Some(hour)));
        assert_eq!((reverts(Level::Debug, false, Some(Duration::from_secs(60))), reverts(Level::Info, false, None), reverts(Level::Warn, false, Some(day))), (Some(Duration::from_secs(60)), None, Some(day)));
        // At INFO without detail nothing is pending, whatever was asked for.
        assert_eq!(reverts(Level::Info, false, Some(hour)), None);
        // The detail of one part, asked for without an end: it has one.
        set_level(Level::Info, vec![" LevelTest ".into(), "not a part!".into()], None);
        let (level, parts, left) = super::level();
        assert_eq!((level, parts), (Level::Info, vec!["leveltest".to_string()]));
        assert!(left.is_some_and(|s| (3590..=3600).contains(&s)), "{left:?}");
        assert!(on(Level::Debug, "leveltest") && !on(Level::Debug, "otherpart"));
        // The hour is over.
        REVERT_AT.store(chrono::Utc::now().timestamp() - 1, Ordering::Relaxed);
        assert!(!on(Level::Debug, "leveltest"));
        assert_eq!(super::level(), (Level::Info, vec![], None));
    }
}
