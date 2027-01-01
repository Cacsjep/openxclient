//! An export in the XProtect format: Milestone's database, written by Milestone's own library in the sub service
//! `openxclient-mip.exe` (`services\mip`, 2.10), one process for each export, signed in as who exports; and the
//! Smart Client Player, taken from an XProtect Smart Client on this computer, for the download.
//!
//! The helper writes into `<exports>/<id>.part/x`; its files are then moved beside the ones of the other formats
//! (`<n>`), each with the name it gets in the ZIP. The Player's files are never stored with an export: they are
//! read from the Smart Client's folder while the download is sent. The token of the user and the password go to
//! the helper over its stdin and are kept nowhere else.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::export::{digest, Exports, Fault, Job, Made, TOKEN_EVERY};
use crate::lapse;
use crate::models::moment;
use crate::ptz::UserToken;
use crate::store::Store;
use crate::subservice::Sub;

/// The part its lines have in the log.
const PART: &str = "export";
const CONNECT_WITHIN: Duration = Duration::from_secs(60);
const ASK_WITHIN: Duration = Duration::from_secs(10);
const END_WITHIN: Duration = Duration::from_secs(3);
/// Closing a large export, signed or with a password, on a slow disk can take far longer than any other answer. [U] how long.
const CLOSE_WITHIN: Duration = Duration::from_secs(600);
/// What a running export says of itself while the library closes it.
const CLOSING: &str = "Milestone's library is closing the export.";
const ASKED_EVERY: Duration = Duration::from_millis(500);
const WEIGHED_EVERY: Duration = Duration::from_secs(2);
/// An export that gets neither further nor larger for this long is given up: it would hold its place for writing for ever.
const STALLED_AFTER: Duration = Duration::from_secs(600);
/// Of what the library says of a failure, at most this many characters are passed on.
const SAID_AT_MOST: usize = 300;
/// Of what the library wrote.
const WRITTEN_AT_MOST: usize = 100_000;
/// Of the Player: a Smart Client's folder has far less; a folder that has more is not one.
const PLAYER_FILES_AT_MOST: usize = 20_000;
const PLAYER_BYTES_AT_MOST: u64 = 4 * 1024 * 1024 * 1024;
/// Folders at the top of a Smart Client that are not part of its Player (owner's decision: no list of single plug-ins).
const NOT_THE_PLAYER: [&str; 2] = ["MIPPlugins", "plugin"];
const PLAYER_EXE: &str = "SmartClient-Player.exe";
const AUTORUN: &str = "[autorun]\r\nopen=SmartClient-Player.exe\r\nicon=SmartClient-Player.exe\r\naction=Start Video Playback\r\n";

/// The setting with the folder of a Smart Client that is not in the usual place.
pub const SETTING: &str = "smartClientFolder";
/// The longest folder an administrator can set.
pub const FOLDER_AT_MOST: usize = 260;

/// How an export in this format is written. No secret is in it: it is kept with the export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub sign: bool,
    pub no_re_export: bool,
    /// With the Smart Client Player in the download.
    pub player: bool,
    /// Protected by a password, which is kept nowhere.
    pub protected: bool,
}

impl Options {
    /// What follows the name of the format in Activity and in the note of the export.
    pub fn said(&self, with_player: bool) -> String {
        [(self.sign, ", signed"), (self.protected, ", with a password"), (self.no_re_export, ", re-export prevented"), (self.player && with_player, ", with the Smart Client Player")].iter().filter(|(on, _)| *on).map(|(_, words)| *words).collect()
    }
}

/// What the helper is signed in with and protects the export with: the user's own token and the password.
#[derive(Clone)]
pub struct Login {
    pub token: UserToken,
    pub password: Option<Zeroizing<String>>,
}

/// What an order of this format has besides what every order has.
#[derive(Clone)]
pub struct XProtect {
    pub options: Options,
    pub login: Option<Login>,
}

/// Written by hand: a `{:?}` of an order must not carry the password.
impl fmt::Debug for XProtect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.options.fmt(f)
    }
}

// ---------- writing

/// Writes the export of a job into `dir`, as `Exports::write` does for the other formats.
pub(crate) async fn write(exports: &Exports, job: &Job, dir: &Path) -> Result<String, String> {
    tokio::fs::create_dir_all(dir).await.map_err(|e| format!("The files could not be made: {e}"))?;
    // The library leaves a camera without recordings out without a word: the recording servers are asked first.
    let ask = job.token.lock().unwrap().clone().ok_or("The export has ended.")?;
    let read = lapse::read(&exports.live, &ask, job.cameras.iter().map(|c| c.0.clone()).collect(), job.from, job.to).await;
    let mut recorded = vec![];
    let mut missed: Vec<(usize, String)> = vec![];
    for (index, timelines) in read.into_iter().enumerate() {
        match timelines {
            Ok(timelines) if lapse::segments(&timelines).iter().any(|(begin, end)| *begin < job.to && *end > job.from) => recorded.push(index),
            Ok(_) => missed.push((index, nothing_recorded(job, "This camera has"))),
            Err(why) => missed.push((index, why)),
        }
    }
    if recorded.is_empty() {
        return Err(nothing_exported(job, &missed));
    }
    let program = crate::mip::helper("export in the XProtect format")?;
    let settings = exports.live.conn.settings().ok_or("OpenXClient is not connected to Milestone.")?;
    let mut sub = Sub::start(&program, PART, env!("CARGO_PKG_VERSION")).await.map_err(|e| format!("The part of OpenXClient that writes this format does not run. {e}"))?;
    let done = run(exports, job, &mut sub, dir, (settings.server_url.trim(), settings.accept_invalid_certificates), recorded, missed).await;
    // Ended before anything of a failed export is deleted: it may hold files open.
    sub.stop(END_WITHIN, "the export ended").await;
    done
}

fn nothing_recorded(job: &Job, who: &str) -> String {
    format!("{who} no recordings between {} and {}.", moment(job.from), moment(job.to))
}

/// Why there is no export at all: with one camera its own sentence.
fn nothing_exported(job: &Job, missed: &[(usize, String)]) -> String {
    match missed {
        [(_, why)] if job.cameras.len() == 1 => why.clone(),
        _ => format!("Nothing was exported. {}", said_of(job, missed).join(" ")),
    }
}

fn said_of(job: &Job, missed: &[(usize, String)]) -> Vec<String> {
    missed.iter().filter_map(|(i, why)| job.cameras.get(*i).map(|(_, name)| format!("{name}: {why}"))).collect()
}

/// The work with a helper that runs: sign in, start, follow to the end, take the files.
async fn run(exports: &Exports, job: &Job, sub: &mut Sub, dir: &Path, (server, untrusted): (&str, bool), recorded: Vec<usize>, mut missed: Vec<(usize, String)>) -> Result<String, String> {
    let options = job.xprotect.unwrap_or_default();
    let login = job.login.lock().unwrap().take().ok_or("The export has ended.")?;
    let mut token = Zeroizing::new((login.token)(false).await?);
    sub.ask("connect", json!({ "server": server, "token": token.as_str(), "untrusted": untrusted, "use": "export" }), CONNECT_WITHIN).await.map_err(|e| sign_in_sentence(&e, dir))?;

    let mut microphones = vec![];
    for (camera, name) in recorded.iter().filter_map(|i| job.cameras.get(*i)) {
        match job.sound.get(camera) {
            Some(Ok(microphone)) => microphones.push(microphone.clone()),
            Some(Err(why)) => job.status.lock().unwrap().notes.push(format!("{name} has no sound: {why}")),
            None => {}
        }
    }
    let written = dir.join("x");
    tokio::fs::create_dir_all(&written).await.map_err(|e| format!("The files could not be made: {e}"))?;
    let cameras: Vec<&str> = recorded.iter().filter_map(|i| job.cameras.get(*i)).map(|c| c.0.as_str()).collect();
    let mut with = json!({ "cameras": cameras, "microphones": microphones, "folder": written, "from": job.from, "to": job.to, "sign": options.sign, "noReExport": options.no_re_export, "bookmarks": false });
    // Moved out of the login: it is dropped, and overwritten, as soon as the helper has it.
    if let Some(password) = login.password {
        with["password"] = Value::from(password.as_str());
    }
    let started = sub.ask("export.start", with, CONNECT_WITHIN).await.map_err(|e| {
        if e.starts_with("NoVideoInTimeSpanMIPException") {
            let none = nothing_recorded(job, if cameras.len() == 1 { "This camera has" } else { "These cameras have" });
            if job.cameras.len() == 1 { none } else { format!("Nothing was exported. {none}") }
        } else {
            crate::warn!("the library did not start the export id={} {}", job.id, crate::log::kv("said", &e));
            format!("The export did not start: {}", said(&e, dir))
        }
    })?;
    let unseen: Vec<String> = started["missing"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_lowercase)).collect();
    let is_unseen = |id: &str| unseen.iter().any(|u| u.eq_ignore_ascii_case(id));
    let mut exported = vec![];
    for i in recorded {
        match job.cameras.get(i) {
            Some((id, _)) if is_unseen(id) => missed.push((i, "Milestone does not show you this camera.".into())),
            Some(_) => exported.push(i),
            None => {}
        }
    }
    missed.sort_by_key(|m| m.0);
    if started["started"] != true || exported.is_empty() {
        return Err(if missed.is_empty() { "The export did not start.".into() } else { nothing_exported(job, &missed) });
    }
    for (i, (camera, name)) in exported.iter().filter_map(|i| job.cameras.get(*i).map(|c| (*i, c))) {
        match job.sound.get(camera) {
            Some(Ok(microphone)) if is_unseen(microphone) => job.status.lock().unwrap().notes.push(format!("{name} has no sound: Milestone does not show you its microphone.")),
            // Who downloads it is asked for the right to this sound again (`Job::microphones`).
            Some(Ok(_)) => job.status.lock().unwrap().heard.push(i),
            _ => {}
        }
        if matches!(exports.live.stored_mask(camera).await, Ok(Some(_))) {
            job.status.lock().unwrap().notes.push(format!("{name}: its privacy mask is burnt into the video."));
        }
    }

    let ended = follow(exports, job, sub, &written, &login.token, &mut token).await?;
    // Closed after a failure too; then what the library said of the writing is the reason.
    let closed = close(job, sub, &written, CLOSE_WITHIN).await;
    if ended["progress"].as_i64().is_none_or(|p| p < 0) || ended["error"].as_i64().unwrap_or(0) != 0 {
        let why = ended["said"].as_str().unwrap_or_default();
        crate::warn!("the library could not write the export id={} error={} {}", job.id, ended["error"], crate::log::kv("said", why));
        let why = said(why, dir);
        return Err(if why.is_empty() { "Milestone's library could not write the export.".into() } else { format!("Milestone's library could not write the export: {why}") });
    }
    // Until then the files are not complete and may be held open.
    closed?;
    {
        let mut status = job.status.lock().unwrap();
        if ended["warning"].as_i64() == Some(1) {
            status.flaws.push("Not everything of the span was exported.".into());
        }
        if ended["signatures"] == true {
            status.flaws.push("Milestone found a signature fault in the recordings.".into());
        }
        let flaws = status.flaws.clone();
        status.notes.extend(flaws);
    }
    take(exports, job, dir, written).await?;
    let mut status = job.status.lock().unwrap();
    let text = said_of(job, &missed).into_iter().chain(status.notes.clone()).collect::<Vec<_>>().join(" ");
    status.missed = missed;
    Ok(text)
}

/// Asks how far it is until it has ended, and answers the last word. While it writes, what it takes on the disk is
/// booked and the helper gets the user's token when there is a new one.
async fn follow(exports: &Exports, job: &Job, sub: &mut Sub, written: &Path, login: &UserToken, token: &mut Zeroizing<String>) -> Result<Value, String> {
    let stopped = |said_by: String, dir: &Path| format!("Milestone's library stopped while it wrote the export: {}", said(&said_by, dir));
    let (mut weighed, mut renewed, mut moved, mut looked) = (Instant::now(), Instant::now(), Instant::now(), Instant::now());
    let (mut furthest, mut largest) = (0i64, 0u64);
    loop {
        tokio::time::sleep(ASKED_EVERY).await;
        let status = sub.ask("export.status", json!({}), ASK_WITHIN).await.map_err(|e| stopped(e, written))?;
        let progress = status["progress"].as_i64().unwrap_or(0);
        job.status.lock().unwrap().at = job.from + (job.to - job.from) * progress.clamp(0, 100) / 100;
        if status["ended"] == true {
            return Ok(status);
        }
        if progress > furthest {
            (furthest, moved) = (progress, Instant::now());
        }
        let mut why = match exports.disk_low(&mut looked) {
            Err(Fault::Camera(why) | Fault::Export(why)) => Some(why),
            Ok(()) => None,
        };
        if why.is_none() && weighed.elapsed() >= WEIGHED_EVERY {
            weighed = Instant::now();
            let folder = written.to_path_buf();
            let size = tokio::task::spawn_blocking(move || walk(&folder, &[], WRITTEN_AT_MOST, u64::MAX).map_or(0, |files| files.iter().map(|f| f.size).sum())).await.unwrap_or(0);
            if size > largest {
                (largest, moved) = (size, Instant::now());
            }
            if !exports.book(job, size) {
                why = Some(exports.full());
            }
        }
        if why.is_none() && moved.elapsed() >= STALLED_AFTER {
            why = Some(format!("The export was stopped: Milestone's library made no progress for {} minutes.", STALLED_AFTER.as_secs() / 60));
        }
        if let Some(why) = why {
            let _ = sub.ask("export.cancel", json!({}), ASK_WITHIN).await; // it is ended right after whatever it says
            return Err(why);
        }
        if renewed.elapsed() >= TOKEN_EVERY {
            renewed = Instant::now();
            // No new one just now is no reason to end what works: the old one holds for another while.
            if let Ok(fresh) = login(false).await {
                if fresh != **token {
                    sub.ask("token", json!({ "token": fresh }), ASK_WITHIN).await.map_err(|e| stopped(e, written))?;
                    *token = Zeroizing::new(fresh);
                }
            }
        }
    }
}

/// Has the library close an export it has written, and says so on the job while it does.
async fn close(job: &Job, sub: &mut Sub, written: &Path, within: Duration) -> Result<(), String> {
    job.status.lock().unwrap().text = CLOSING.into();
    let closed = sub.ask("export.end", json!({}), within).await;
    job.status.lock().unwrap().text.clear();
    closed.map(drop).map_err(|e| {
        crate::warn!("the library did not close the export id={} {}", job.id, crate::log::kv("said", &e));
        format!("Milestone's library could not close the export: {}", said(&e, written))
    })
}

/// Moves what the library wrote beside the files of the other formats, each with its name in the download.
async fn take(exports: &Exports, job: &Job, dir: &Path, written: PathBuf) -> Result<(), String> {
    let folder = written.clone();
    let files = tokio::task::spawn_blocking(move || named(&folder)).await.map_err(|_| "The files could not be read back.".to_string())??;
    for (n, (path, name)) in files.into_iter().enumerate() {
        let (sha256, crc, size) = digest(&path).await.map_err(|e| format!("The file could not be read back: {e}"))?;
        tokio::fs::rename(&path, dir.join(n.to_string())).await.map_err(|e| format!("The files could not be written: {e}"))?;
        job.status.lock().unwrap().files.push(Made { name, size, sha256, crc });
    }
    tokio::fs::remove_dir_all(&written).await.map_err(|e| format!("The files could not be written: {e}"))?;
    let size = job.status.lock().unwrap().files.iter().map(|f| f.size).sum();
    if !exports.book(job, size) {
        return Err(exports.full());
    }
    Ok(())
}

/// The files the library wrote, each with its name in the ZIP, laid out as a Smart Client's own export is.
fn named(written: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let files = walk(written, &[], WRITTEN_AT_MOST, u64::MAX).map_err(|e| format!("The files Milestone's library wrote could not be read: {e}"))?;
    let mut out = vec![];
    for file in files {
        let name = if file.relative.as_os_str().eq_ignore_ascii_case("Project.scp") { Some("Client Files/Exported Project.scp".to_string()) } else { zip_name("Client Files", &file.relative) };
        let name = name.ok_or("Milestone's library wrote a file with a name that cannot go into the download.")?;
        out.push((written.join(&file.relative), name));
    }
    if !out.iter().any(|(_, name)| name == "Client Files/Exported Project.scp") {
        return Err("Milestone's library wrote no export.".into());
    }
    Ok(out)
}

/// The name of a file from disk inside the ZIP: `prefix` and its path with `/`. None for a path that would leave the
/// folder it is unpacked into, or has a part Windows would not take as it is.
fn zip_name(prefix: &str, relative: &Path) -> Option<String> {
    let mut name = prefix.to_string();
    for part in relative.components() {
        let Component::Normal(part) = part else { return None };
        let part = part.to_str()?;
        if part.chars().any(|c| c.is_control() || "\\/:".contains(c)) || part.ends_with(['.', ' ']) {
            return None;
        }
        name.push('/');
        name.push_str(part);
    }
    (name.len() > prefix.len() && name.len() < 2000).then_some(name)
}

/// What the library says, fit to be read: without the name of the exception, ids and the folder, and cut.
fn said(text: &str, dir: &Path) -> String {
    let text = text.split_once(": ").filter(|(kind, _)| kind.ends_with("Exception") && !kind.contains(' ')).map_or(text, |(_, rest)| rest);
    let text = text.replace(&dir.to_string_lossy().into_owned(), "the folder of the export");
    let chars: Vec<char> = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        if chars.get(at..at + 36).is_some_and(|c| Uuid::try_parse(&c.iter().collect::<String>()).is_ok()) {
            out.push_str("(id)");
            at += 36;
        } else {
            out.push(chars[at]);
            at += 1;
        }
    }
    out.trim().chars().take(SAID_AT_MOST).collect()
}

fn sign_in_sentence(said_by: &str, dir: &Path) -> String {
    if said_by.starts_with("ServerNotFoundMIPException") {
        "The management server did not answer Milestone's library, or Windows does not trust its certificate.".into()
    } else if said_by.starts_with("InvalidCredentialsMIPException") {
        "Milestone's library was refused with your login.".into()
    } else {
        format!("Milestone's library did not sign in: {}", said(said_by, dir))
    }
}

// ---------- the files of a folder

struct Found {
    relative: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// Every file under a folder, sorted by its path, without the folders of `not_at_top` directly in it. A link or
/// junction is not followed and not listed. More files or bytes than allowed is an error.
fn walk(root: &Path, not_at_top: &[&str], most_files: usize, most_bytes: u64) -> std::io::Result<Vec<Found>> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    let too_much = || std::io::Error::other("it holds too many files or bytes");
    let (mut files, mut folders, mut bytes, mut seen) = (vec![], vec![PathBuf::new()], 0u64, 0usize);
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(root.join(&folder))? {
            let entry = entry?;
            // Of the entry itself, not of what a link points to.
            let about = entry.metadata()?;
            if about.file_attributes() & REPARSE_POINT != 0 {
                continue;
            }
            let relative = folder.join(entry.file_name());
            // Folders count too: a tree of empty ones ends as well.
            seen += 1;
            if seen > most_files.saturating_mul(2) {
                return Err(too_much());
            }
            if about.is_dir() {
                if !(folder.as_os_str().is_empty() && not_at_top.iter().any(|n| entry.file_name().eq_ignore_ascii_case(n))) {
                    folders.push(relative);
                }
                continue;
            }
            bytes = bytes.saturating_add(about.len());
            if files.len() >= most_files || bytes > most_bytes {
                return Err(too_much());
            }
            files.push(Found { relative, size: about.len(), modified: about.modified().ok() });
        }
    }
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(files)
}

// ---------- the Smart Client Player

/// Whether a folder is a Smart Client with a Player.
pub fn is_smart_client(folder: &Path) -> bool {
    folder.join("Client.exe").is_file() && folder.join("Player").join(PLAYER_EXE).is_file()
}

/// A folder somebody named, as Windows resolves it (links, junctions and `..` followed), when that lies on a drive of
/// this computer and is a Smart Client with a Player: what was looked at is what is read afterwards, and a junction
/// on an own drive does not lead to a share somebody else may write to.
pub fn smart_client_at(folder: &Path, remote: impl Fn(char) -> bool) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    let real = folder.canonicalize().ok()?;
    // A resolved path begins with `\\?\` and a drive letter, or with a share.
    let letter = match real.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::VerbatimDisk(letter) => letter as char,
            _ => return None,
        },
        _ => return None,
    };
    if remote(letter) {
        return None;
    }
    // The same once more as where the path begins: the form a code scanner knows as a check of a path.
    if !real.starts_with(format!(r"\\?\{letter}:\")) {
        return None;
    }
    if !is_smart_client(&real) {
        return None;
    }
    // Without the `\\?\` Windows puts in front: the folder is shown.
    Some(real.to_str().and_then(|r| r.strip_prefix(r"\\?\")).map(PathBuf::from).unwrap_or(real))
}

/// The folder of the Smart Client whose Player goes with an export: the one set, else the usual one.
pub fn smart_client(store: &Store) -> Option<PathBuf> {
    match store.setting(SETTING).filter(|f| !f.trim().is_empty()) {
        Some(set) => smart_client_at(Path::new(&set), crate::win::drive_is_remote),
        None => std::env::var_os("ProgramFiles").map(|p| Path::new(&p).join("Milestone").join("XProtect Smart Client")).filter(|f| is_smart_client(f)),
    }
}

/// A file the Player adds to a download.
pub struct Added {
    pub name: String,
    pub size: u64,
    pub crc: u32,
    pub source: AddedSource,
}

pub enum AddedSource {
    File(PathBuf),
    Bytes(Bytes),
}

/// A file of the Player as it lies in the Smart Client's folder, with its name in the ZIP.
struct Part {
    name: String,
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// The files of the Player of a Smart Client's folder.
fn player_files(folder: &Path) -> Result<Vec<Part>, String> {
    const UNREADABLE: &str = "The folder of the Smart Client cannot be read.";
    let mut out = vec![];
    let exe = Path::new("Player").join(PLAYER_EXE);
    let about = std::fs::metadata(folder.join(&exe)).map_err(|_| UNREADABLE)?;
    out.push(Part { name: PLAYER_EXE.to_string(), path: folder.join(&exe), size: about.len(), modified: about.modified().ok() });
    let files = walk(folder, &NOT_THE_PLAYER, PLAYER_FILES_AT_MOST, PLAYER_BYTES_AT_MOST).map_err(|e| format!("{UNREADABLE} {e}"))?;
    for file in files {
        let name = zip_name("Client Files/Client", &file.relative).ok_or(UNREADABLE)?;
        out.push(Part { name, path: folder.join(&file.relative), size: file.size, modified: file.modified });
    }
    Ok(out)
}

/// What the Player's files of a folder were when their checksums were made.
#[derive(PartialEq)]
struct Key {
    folder: PathBuf,
    files: usize,
    bytes: u64,
    newest: Option<SystemTime>,
}

/// The files of the Player with their checksums, which a stored ZIP needs before anything is sent. One entry at most,
/// keyed by the folder, how many files it has, their bytes and the newest time of change; forgotten when the key
/// differs. So the HEAD and the GET of a download read the folder's hundreds of megabytes once.
#[derive(Default)]
pub struct Player(Mutex<Option<(Key, Arc<Vec<Added>>)>>);

impl Player {
    /// Whether the files of a folder were read.
    #[cfg(test)]
    pub(crate) fn read(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    /// Blocking. The lock is held while the files are read: a second download waits instead of reading them too.
    pub fn files(&self, folder: &Path) -> Result<Arc<Vec<Added>>, String> {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let found = player_files(folder)?;
        let key = Key { folder: folder.to_path_buf(), files: found.len(), bytes: found.iter().map(|f| f.size).sum(), newest: found.iter().filter_map(|f| f.modified).max() };
        if let Some((_, files)) = kept.as_ref().filter(|(of, _)| *of == key) {
            return Ok(files.clone());
        }
        let mut out = vec![];
        for Part { name, path, size, .. } in found {
            let crc = crc_of(&path, size).map_err(|e| format!("A file of the Smart Client cannot be read: {e}"))?;
            out.push(Added { name, size, crc, source: AddedSource::File(path) });
        }
        let mut crc = flate2::Crc::new();
        crc.update(AUTORUN.as_bytes());
        out.push(Added { name: "autorun.inf".into(), size: AUTORUN.len() as u64, crc: crc.sum(), source: AddedSource::Bytes(Bytes::from_static(AUTORUN.as_bytes())) });
        let out = Arc::new(out);
        *kept = Some((key, out.clone()));
        Ok(out)
    }
}

/// The CRC-32 of the first `size` bytes of a file, which must have them.
fn crc_of(path: &Path, size: u64) -> std::io::Result<u32> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?.take(size);
    let mut crc = flate2::Crc::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut read = 0u64;
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        crc.update(&buffer[..n]);
        read += n as u64;
    }
    if read != size {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(crc.sum())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::export::{Format, Limits, Microphones, Order};

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("oxc-xprotect-{name}-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn put(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A folder that passes for a Smart Client with a Player, for the tests of a download.
    pub(crate) fn smart_client_stand_in() -> PathBuf {
        let root = folder("client");
        put(&root, "Client.exe", b"client");
        put(&root, "Player\\SmartClient-Player.exe", b"player");
        put(&root, "Resources\\a b.txt", b"words");
        put(&root, "mipplugins\\x\\x.dll", b"left out");
        put(&root, "PLUGIN\\y.dll", b"left out");
        put(&root, "Resources\\plugin\\z.dll", b"kept");
        root
    }

    #[test]
    fn the_player_is_the_smart_client_without_its_two_plug_in_folders() {
        let root = smart_client_stand_in();
        assert!(is_smart_client(&root));
        let names: Vec<String> = player_files(&root).unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["SmartClient-Player.exe", "Client Files/Client/Client.exe", "Client Files/Client/Player/SmartClient-Player.exe", "Client Files/Client/Resources/a b.txt", "Client Files/Client/Resources/plugin/z.dll"]);
        // With the file that starts it; read once for the same folder, again when a file changed.
        let cache = Player::default();
        let first = cache.files(&root).unwrap();
        assert_eq!(first.iter().map(|f| f.name.as_str()).next_back(), Some("autorun.inf"));
        assert!(Arc::ptr_eq(&first, &cache.files(&root).unwrap()));
        put(&root, "Client.exe", b"another client");
        assert!(!Arc::ptr_eq(&first, &cache.files(&root).unwrap()));
        // The limits end the reading.
        assert!(walk(&root, &[], 3, u64::MAX).is_err() && walk(&root, &[], 100, 10).is_err());
        std::fs::remove_file(root.join("Client.exe")).unwrap();
        assert!(!is_smart_client(&root));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_named_folder_is_taken_as_windows_resolves_it_and_only_on_an_own_drive() {
        let root = smart_client_stand_in();
        let real = root.canonicalize().unwrap();
        let shown = PathBuf::from(real.to_str().unwrap().strip_prefix(r"\\?\").unwrap());
        assert_eq!(smart_client_at(&root, |_| false), Some(shown.clone()));
        // A way with `..` in it, and a junction to it: the folder itself is answered, not the way there.
        assert_eq!(smart_client_at(&root.join("Player").join(".."), |_| false), Some(shown.clone()));
        let link = folder("client-link").join("to");
        assert!(std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&link).arg(&root).output().unwrap().status.success());
        assert_eq!(smart_client_at(&link, |_| false), Some(shown));
        // What it resolves to decides about the drive, and a folder that is not there or no Smart Client is none.
        assert_eq!(smart_client_at(&link, |_| true), None);
        assert_eq!(smart_client_at(&root.join("Resources"), |_| false), None);
        assert_eq!(smart_client_at(&root.join("not here"), |_| false), None);
        std::fs::remove_dir(&link).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_name_of_a_file_cannot_leave_the_folder_it_is_unpacked_into() {
        assert_eq!(zip_name("Client Files", Path::new("Data\\a\\b.blk")).as_deref(), Some("Client Files/Data/a/b.blk"));
        for out in ["..\\x", "Data\\..\\..\\x", "\\x", "C:\\Windows\\x", "C:x", "\\\\server\\share\\x", "a.\\b", "a \\b", "a\u{1}b", ""] {
            assert_eq!(zip_name("Client Files", Path::new(out)), None, "{out:?}");
        }
    }

    #[test]
    fn what_the_library_says_is_passed_on_without_ids_and_folders() {
        let dir = Path::new("C:\\data\\exports\\1.part");
        assert_eq!(said("SomethingMIPException: Camera 0d7c3a52-4b1e-4c57-9a35-2f6f3c1f7a10 in C:\\data\\exports\\1.part\\x\r\nfailed", dir), "Camera (id) in the folder of the export\\x  failed");
        assert_eq!(said(&"é".repeat(500), dir).chars().count(), SAID_AT_MOST);
    }

    fn order(cameras: &[(&str, &str)], options: Options, password: Option<&str>) -> Order {
        let token: UserToken = Arc::new(|_| Box::pin(async { Ok("user-token".to_string()) }));
        let login = Some(Login { token, password: password.map(|p| Zeroizing::new(p.to_string())) });
        Order { cameras: cameras.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect(), from: 10_000, to: 20_000, format: Format::XProtect, reason: None, sound: Microphones::new(), lapse: None, xprotect: Some(XProtect { options, login }) }
    }

    /// A sub service that is a batch file: it says who it is and then does `script`, one `set /p` for each request.
    async fn stand_in(root: &Path, part: &'static str, script: &[String]) -> Sub {
        let program = root.join("stand-in.cmd");
        std::fs::write(&program, ["@echo off\r\n".to_string(), answer(1, "{\"protocol\":1,\"version\":\"9.9.9\"}"), script.concat(), "set /p a=\r\n".to_string()].concat()).unwrap();
        Sub::start(&program, part, "9.9.9").await.unwrap()
    }

    fn answer(id: u32, result: &str) -> String {
        format!("set /p a=\r\necho {{\"id\":{id},\"result\":{result}}}\r\n")
    }

    /// The helper loop against a batch file that answers each request in turn and writes what the library would.
    /// The project file is there only once the export was closed.
    #[tokio::test]
    async fn an_export_is_followed_to_its_end_and_its_files_are_taken() {
        let b = crate::live::tests::bench(Default::default()).await;
        let root = folder("run");
        let exports = Exports::with(b.live.clone(), root.join("exports"), Limits::default());
        let dir = root.join("work");
        let x = dir.join("x").display().to_string();
        let script = [
            answer(2, "{}"),
            format!("set /p a=\r\nmkdir \"{x}\\Data\\a\"\r\n>\"{x}\\Data\\a\\1.blk\" echo block\r\necho {{\"id\":3,\"result\":{{\"started\":true,\"missing\":[\"CCCCCCCC-0000-4000-8000-000000000002\"]}}}}\r\n"),
            answer(4, "{\"progress\":40,\"ended\":false}"),
            answer(5, "{\"progress\":100,\"ended\":true,\"error\":0,\"said\":\"\",\"warning\":1,\"signatures\":true}"),
            format!("set /p a=\r\n>\"{x}\\Project.scp\" echo project\r\necho {{\"id\":6,\"result\":{{}}}}\r\n"),
        ];
        let mut sub = stand_in(&root, "xprotectrun", &script).await;
        let order = order(&[("cccccccc-0000-4000-8000-000000000001", "Gate"), ("cccccccc-0000-4000-8000-000000000002", "Yard")], Options { sign: true, protected: true, ..Options::default() }, Some("Stand-in-Secret-9911"));
        let job = exports.planted("ann", &order);
        std::fs::create_dir_all(&dir).unwrap();
        let text = run(&exports, &job, &mut sub, &dir, ("https://vms.example", false), vec![0, 1], vec![]).await.unwrap();
        sub.stop(END_WITHIN, "the test is over").await;
        assert_eq!(text, "Yard: Milestone does not show you this camera. Not everything of the span was exported. Milestone found a signature fault in the recordings.");
        assert_eq!(job.status.lock().unwrap().flaws, ["Not everything of the span was exported.", "Milestone found a signature fault in the recordings."]);
        let status = job.status.lock().unwrap().clone();
        assert_eq!(status.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Client Files/Data/a/1.blk", "Client Files/Exported Project.scp"]);
        assert_eq!(std::fs::read(dir.join("1")).unwrap(), b"project\r\n");
        assert!(!dir.join("x").exists() && status.bytes == status.files.iter().map(|f| f.size).sum::<u64>() && status.missed.len() == 1);
        assert!(job.login.lock().unwrap().is_none() && !crate::log::seen().iter().any(|l| l.contains("Stand-in-Secret-9911")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn an_export_that_has_ended_but_was_not_closed_is_not_finished() {
        let b = crate::live::tests::bench(Default::default()).await;
        let root = folder("unclosed");
        let exports = Exports::with(b.live.clone(), root.join("exports"), Limits::default());
        let dir = root.join("work");
        let x = dir.join("x").display().to_string();
        let script = [
            answer(2, "{}"),
            format!("set /p a=\r\n>\"{x}\\Project.scp\" echo project\r\necho {{\"id\":3,\"result\":{{\"started\":true,\"missing\":[]}}}}\r\n"),
            answer(4, "{\"progress\":100,\"ended\":true,\"error\":0,\"said\":\"\",\"warning\":0,\"signatures\":false}"),
            "set /p a=\r\necho {\"id\":5,\"error\":{\"code\":-32000,\"message\":\"IOException: The disk is gone.\"}}\r\n".to_string(),
        ];
        let mut sub = stand_in(&root, "xprotectunclosed", &script).await;
        let job = exports.planted("ann", &order(&[("cccccccc-0000-4000-8000-000000000001", "Gate")], Options::default(), None));
        std::fs::create_dir_all(&dir).unwrap();
        let why = run(&exports, &job, &mut sub, &dir, ("https://vms.example", false), vec![0], vec![]).await.unwrap_err();
        sub.stop(END_WITHIN, "the test is over").await;
        assert_eq!(why, "Milestone's library could not close the export: The disk is gone.");
        assert!(job.status.lock().unwrap().files.is_empty());
        assert!(crate::log::seen().iter().any(|l| l.contains("the library did not close the export")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_close_that_runs_out_of_time_is_an_error_and_is_said_while_it_runs() {
        let b = crate::live::tests::bench(Default::default()).await;
        let root = folder("slow-close");
        let exports = Exports::with(b.live.clone(), root.join("exports"), Limits::default());
        // Reads the request and never answers it.
        let mut sub = stand_in(&root, "xprotectslow", &["set /p a=\r\n".to_string()]).await;
        let job = exports.planted("ann", &order(&[("cccccccc-0000-4000-8000-000000000001", "Gate")], Options::default(), None));
        let during = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            job.status.lock().unwrap().text.clone()
        };
        let (closed, said_meanwhile) = tokio::join!(close(&job, &mut sub, &root, Duration::from_secs(1)), during);
        sub.stop(END_WITHIN, "the test is over").await;
        assert_eq!(closed, Err("Milestone's library could not close the export: It did not answer within 1 seconds.".into()));
        assert_eq!(said_meanwhile, CLOSING);
        let _ = std::fs::remove_dir_all(root);
    }
}
