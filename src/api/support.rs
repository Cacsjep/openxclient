//! The server report: one ZIP with everything that helps to find out why something went wrong:
//! the service's own state, what Milestone says about itself, the log files, Activity, and what
//! OpenXClient keeps itself. For administrators only (the routes are under `settings`).
//!
//! Nothing secret is in it: what goes in is built from fields that are not secret, and every
//! file passes `Cleaner` once more, which takes out every token the service holds in memory at
//! that moment and every licence code by their values, and anything shaped like a password in a
//! form or in JSON, a token, a licence code or a key (`log::scrub`).
//! With "Anonymise names and addresses" the names of users, computers, cameras, hardware, roles
//! and groups and every IP address are replaced by the same stand-in in every file ("user-1",
//! "host-2", "camera-17"); the list of who is who is not written anywhere.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

use super::*;
use crate::report::csv_cell;

/// The report is kept this long for its download, then deleted.
const KEPT_FOR: Duration = Duration::from_secs(600);
/// The most a report holds before it is packed. The log files are what is cut: the oldest first.
const AT_MOST: u64 = 200 * 1024 * 1024;
const DAYS: [u32; 4] = [1, 3, 7, 14];

/// A report that waits for its download: its file, its name, when it was made.
type Waiting = (PathBuf, String, Instant);
/// The reports that wait for their download, by id.
static WAITING: std::sync::LazyLock<Mutex<HashMap<String, Waiting>>> = std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn folder(app: &AppState) -> PathBuf {
    app.place.data.join("support")
}

/// Whether `tidy` ran since the start.
static SWEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Deletes the reports nobody fetched. The first time after the start everything goes that is
/// not waiting: the id of a report lives in memory, so none of an earlier run can be fetched.
pub(super) fn tidy(app: &AppState) {
    let first = !SWEPT.swap(true, std::sync::atomic::Ordering::SeqCst);
    // A report that is being written right now is not waiting yet: it is left to its ten minutes.
    sweep(&folder(app), first && !BUSY.load(std::sync::atomic::Ordering::SeqCst));
}

fn sweep(dir: &std::path::Path, all: bool) {
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    waiting.retain(|_, (_, _, at)| at.elapsed() < KEPT_FOR);
    let kept: HashSet<PathBuf> = waiting.values().map(|w| w.0.clone()).collect();
    drop(waiting);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= KEPT_FOR);
        if (all || old) && !kept.contains(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// ---------- a ZIP file, deflate only

/// Writes a ZIP archive file by file. Names are UTF-8; nothing is larger than 4 GB.
pub(crate) struct Zip<W: Write> {
    out: W,
    at: u64,
    entries: Vec<(String, u32, u32, u32, u32)>,
    stamp: (u16, u16),
}

impl<W: Write> Zip<W> {
    pub(crate) fn new(out: W, now: chrono::NaiveDateTime) -> Zip<W> {
        Zip { out, at: 0, entries: vec![], stamp: dos_stamp(now) }
    }

    pub(crate) fn add(&mut self, name: &str, data: &[u8]) -> std::io::Result<()> {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        packer.write_all(data)?;
        let packed = packer.finish()?;
        let name = name.replace('\\', "/");
        let mut head = Vec::with_capacity(30 + name.len());
        head.extend(0x0403_4b50u32.to_le_bytes());
        head.extend(20u16.to_le_bytes());
        head.extend(0x0800u16.to_le_bytes()); // names in UTF-8
        head.extend(8u16.to_le_bytes()); // deflate
        head.extend(self.stamp.0.to_le_bytes());
        head.extend(self.stamp.1.to_le_bytes());
        head.extend(crc.sum().to_le_bytes());
        head.extend((packed.len() as u32).to_le_bytes());
        head.extend((data.len() as u32).to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        head.extend(name.as_bytes());
        self.out.write_all(&head)?;
        self.out.write_all(&packed)?;
        self.entries.push((name, crc.sum(), packed.len() as u32, data.len() as u32, self.at as u32));
        self.at += head.len() as u64 + packed.len() as u64;
        Ok(())
    }

    /// Writes the list of the files at the end. Answers what it wrote to and the size of the archive.
    pub(crate) fn finish(mut self) -> std::io::Result<(W, u64)> {
        let start = self.at;
        let mut list = vec![];
        for (name, crc, packed, size, offset) in &self.entries {
            list.extend(0x0201_4b50u32.to_le_bytes());
            list.extend(20u16.to_le_bytes());
            list.extend(20u16.to_le_bytes());
            list.extend(0x0800u16.to_le_bytes());
            list.extend(8u16.to_le_bytes());
            list.extend(self.stamp.0.to_le_bytes());
            list.extend(self.stamp.1.to_le_bytes());
            list.extend(crc.to_le_bytes());
            list.extend(packed.to_le_bytes());
            list.extend(size.to_le_bytes());
            list.extend((name.len() as u16).to_le_bytes());
            list.extend([0u8; 12]); // extra, comment, disk, attributes
            list.extend(offset.to_le_bytes());
            list.extend(name.as_bytes());
        }
        let mut end = vec![];
        end.extend(0x0605_4b50u32.to_le_bytes());
        end.extend([0u8; 4]);
        end.extend((self.entries.len() as u16).to_le_bytes());
        end.extend((self.entries.len() as u16).to_le_bytes());
        end.extend((list.len() as u32).to_le_bytes());
        end.extend((start as u32).to_le_bytes());
        end.extend(0u16.to_le_bytes());
        self.out.write_all(&list)?;
        self.out.write_all(&end)?;
        self.out.flush()?;
        Ok((self.out, start + list.len() as u64 + end.len() as u64))
    }
}

/// The time and date of a ZIP entry, as DOS wrote them.
pub(crate) fn dos_stamp(now: chrono::NaiveDateTime) -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let date = (((now.year().clamp(1980, 2107) - 1980) as u16) << 9) | ((now.month() as u16) << 5) | now.day() as u16;
    let time = ((now.hour() as u16) << 11) | ((now.minute() as u16) << 5) | (now.second() / 2) as u16;
    (time, date)
}

/// One file of a ZIP that holds its files as they are (exports: video and JPEG do not get smaller).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stored {
    pub name: String,
    pub size: u64,
    pub crc: u32,
}

const FULL32: u64 = 0xFFFF_FFFF;

/// The bytes of a ZIP around files that are stored without compression: the header that goes in
/// front of each file, and the list with the end that follows the last. The files go between as
/// they are, so a ZIP of many gigabytes is handed out from the files themselves and never written
/// anywhere. ZIP64 fields are used where a size, a place or the number of files is too large for
/// the old ones (a file of 4 GB or more, an archive past 4 GB, 65535 files).
pub(crate) fn stored_layout(files: &[Stored], stamp: (u16, u16)) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut heads = vec![];
    let mut list = vec![];
    let mut at = 0u64;
    for file in files {
        let name = file.name.replace('\\', "/");
        let big = file.size >= FULL32;
        let mut head = vec![];
        head.extend(0x0403_4b50u32.to_le_bytes());
        head.extend((if big { 45u16 } else { 20 }).to_le_bytes());
        head.extend(0x0800u16.to_le_bytes()); // names in UTF-8
        head.extend(0u16.to_le_bytes()); // stored
        head.extend(stamp.0.to_le_bytes());
        head.extend(stamp.1.to_le_bytes());
        head.extend(file.crc.to_le_bytes());
        let small = if big { FULL32 as u32 } else { file.size as u32 };
        head.extend(small.to_le_bytes());
        head.extend(small.to_le_bytes());
        head.extend((name.len() as u16).to_le_bytes());
        head.extend((if big { 20u16 } else { 0 }).to_le_bytes());
        head.extend(name.as_bytes());
        if big {
            head.extend(1u16.to_le_bytes());
            head.extend(16u16.to_le_bytes());
            head.extend(file.size.to_le_bytes());
            head.extend(file.size.to_le_bytes());
        }
        // The central record names in its ZIP64 field only what does not fit the old one, in this order.
        let far = at >= FULL32;
        let mut extra = vec![];
        if big {
            extra.extend(file.size.to_le_bytes());
            extra.extend(file.size.to_le_bytes());
        }
        if far {
            extra.extend(at.to_le_bytes());
        }
        let extra = if extra.is_empty() { extra } else { [1u16.to_le_bytes().to_vec(), (extra.len() as u16).to_le_bytes().to_vec(), extra].concat() };
        let zip64 = big || far;
        list.extend(0x0201_4b50u32.to_le_bytes());
        list.extend((if zip64 { 45u16 } else { 20 }).to_le_bytes());
        list.extend((if zip64 { 45u16 } else { 20 }).to_le_bytes());
        list.extend(0x0800u16.to_le_bytes());
        list.extend(0u16.to_le_bytes());
        list.extend(stamp.0.to_le_bytes());
        list.extend(stamp.1.to_le_bytes());
        list.extend(file.crc.to_le_bytes());
        list.extend(small.to_le_bytes());
        list.extend(small.to_le_bytes());
        list.extend((name.len() as u16).to_le_bytes());
        list.extend((extra.len() as u16).to_le_bytes());
        list.extend([0u8; 8]); // comment, disk, attributes
        list.extend([0u8; 2]);
        list.extend((if far { FULL32 } else { at } as u32).to_le_bytes());
        list.extend(name.as_bytes());
        list.extend(&extra);
        at += head.len() as u64 + file.size;
        heads.push(head);
    }
    let (start, size, count) = (at, list.len() as u64, files.len() as u64);
    let mut end = list;
    if start >= FULL32 || size >= FULL32 || count >= 0xFFFF {
        let record = start + size;
        end.extend(0x0606_4b50u32.to_le_bytes());
        end.extend(44u64.to_le_bytes());
        end.extend(45u16.to_le_bytes());
        end.extend(45u16.to_le_bytes());
        end.extend([0u8; 8]);
        end.extend(count.to_le_bytes());
        end.extend(count.to_le_bytes());
        end.extend(size.to_le_bytes());
        end.extend(start.to_le_bytes());
        end.extend(0x0706_4b50u32.to_le_bytes());
        end.extend(0u32.to_le_bytes());
        end.extend(record.to_le_bytes());
        end.extend(1u32.to_le_bytes());
    }
    end.extend(0x0605_4b50u32.to_le_bytes());
    end.extend([0u8; 4]);
    end.extend((count.min(0xFFFF) as u16).to_le_bytes());
    end.extend((count.min(0xFFFF) as u16).to_le_bytes());
    end.extend((size.min(FULL32) as u32).to_le_bytes());
    end.extend((start.min(FULL32) as u32).to_le_bytes());
    end.extend(0u16.to_le_bytes());
    (heads, end)
}

// ---------- taking out what must not leave, and what names someone

/// Many texts looked for at once: from every place a text is walked down letter by letter.
#[derive(Default)]
struct Trie {
    nodes: Vec<HashMap<char, usize>>,
    ends: Vec<Option<String>>,
}

impl Trie {
    fn add(&mut self, key: &str, put: &str, fold: bool) {
        if self.nodes.is_empty() {
            self.nodes.push(HashMap::new());
            self.ends.push(None);
        }
        let mut at = 0;
        for c in key.chars() {
            let c = if fold { lower(c) } else { c };
            at = match self.nodes[at].get(&c) {
                Some(next) => *next,
                None => {
                    self.nodes.push(HashMap::new());
                    self.ends.push(None);
                    let next = self.nodes.len() - 1;
                    self.nodes[at].insert(c, next);
                    next
                }
            };
        }
        // The first one that claimed a text keeps it: a computer that is also a recording server is a host.
        if at != 0 && self.ends[at].is_none() {
            self.ends[at] = Some(put.to_string());
        }
    }

    /// The longest key that starts at `from` (and, with `whole`, ends where a word ends): its length and what to put.
    fn longest(&self, text: &[char], from: usize, fold: bool, whole: bool) -> Option<(usize, &str)> {
        if self.nodes.is_empty() {
            return None;
        }
        let (mut at, mut found) = (0, None);
        for (n, c) in text[from..].iter().enumerate() {
            let c = if fold { lower(*c) } else { *c };
            match self.nodes[at].get(&c) {
                Some(next) => at = *next,
                None => break,
            }
            if let Some(put) = &self.ends[at] {
                if !whole || text.get(from + n + 1).is_none_or(|next| !word(*next)) {
                    found = Some((n + 1, put.as_str()));
                }
            }
        }
        found
    }
}

/// What a name is made of: "user_name" is one word and not the user "user".
fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Words that are part of the form of a line of the log or of a file of the report (the keys of
/// fields, the levels, the parts, the headers of the tables). A group called "user" or a camera
/// called "status" keeps its name: replacing it would take the form out of every line, and such
/// a name says nothing about anyone.
const FORM_WORDS: [&str; 70] = [
    "rid", "status", "ms", "user", "admin", "peer", "said", "as", "wait_ms", "retries", "level", "part", "action", "ok", "detail", "camera", "cameras", "kind", "reason", "sent", "bytes", "file", "key", "name", "names",
    "time", "request", "page", "message", "agent", "error", "errors", "info", "warn", "debug", "true", "false", "null", "none", "api", "milestone", "live", "archive", "ptz", "audit", "client", "log", "main", "tls", "export",
    "id", "what", "since", "server", "told", "about", "layout", "cells", "shared", "owner", "modified", "created", "enabled", "version", "host", "port", "address", "state", "service", "localhost",
];

/// More words that are words before they are anybody's name: what the pages, the tables and
/// Milestone's own products are called. With `FORM_WORDS`, and with every name shorter than four
/// letters, such a name is replaced only where a field says that it is a name (`name_value`):
/// replaced wherever the word stands, a role called "total" would take the key out of a file
/// and a user called "test" the end off the name of a product.
const COMMON_WORDS: [&str; 78] = [
    "total", "users", "role", "roles", "system", "default", "test", "tests", "group", "groups", "view", "views", "servers", "device", "devices", "hardware", "recorder", "recorders", "licence", "license",
    "operator", "operators", "guest", "guests", "root", "security", "video", "audio", "public", "private", "all", "new", "old", "yes", "no", "on", "off", "site", "sites", "basic", "windows", "smart", "mobile",
    "management", "recording", "corporate", "expert", "professional", "express", "essential", "xprotect", "open", "network", "storage", "schedule", "schedules", "report", "reports", "settings", "connection",
    "password", "token", "data", "count", "size", "type", "value", "values", "list", "item", "items", "number", "date", "day", "days", "hour", "hours", "administrator",
];

/// The fields whose value is the name of somebody or something: a key of JSON, a field of a
/// line of the log ("user=", "as="), in small letters.
const NAME_KEYS: [&str; 17] = ["name", "user", "username", "displayname", "shortname", "account", "owner", "as", "by", "role", "camera", "hardware", "device", "group", "view", "schedule", "recorder"];

/// Whether a value starts at `i` that a field calls a name: its length. In a line of the log
/// `user=anna` and `user="Anna B"`, in JSON `"name": "anna"`.
fn name_value(chars: &[char], i: usize) -> Option<usize> {
    let key_before = |end: usize| -> Option<String> {
        let start = (0..end).rev().take_while(|at| word(chars[*at])).last()?;
        Some(chars[start..end].iter().collect::<String>().to_lowercase())
    };
    let quoted = i > 0 && chars[i - 1] == '"';
    let length = match quoted {
        true => chars[i..].iter().position(|c| *c == '"' || *c == '\\' || *c == '\n')?,
        false => chars[i..].iter().position(|c| *c == ' ' || *c == '\n' || *c == '\r').unwrap_or(chars.len() - i),
    };
    if length == 0 || (quoted && chars.get(i + length) != Some(&'"')) {
        return None;
    }
    let equals = if quoted { i.checked_sub(2)? } else { i.checked_sub(1)? };
    let key = if chars[equals] == '=' {
        // A field of a line starts the line or follows a space.
        let key = key_before(equals)?;
        (equals == key.chars().count() || chars[equals - key.chars().count() - 1] == ' ').then_some(key)?
    } else if quoted {
        // JSON: "key": "value", with or without the space.
        let colon = (0..i - 1).rev().find(|at| chars[*at] != ' ')?;
        if chars[colon] != ':' || colon == 0 || chars[colon - 1] != '"' {
            return None;
        }
        let key = key_before(colon - 1)?;
        (colon >= key.chars().count() + 2 && chars[colon - 2 - key.chars().count()] == '"').then_some(key)?
    } else {
        return None;
    };
    NAME_KEYS.contains(&key.as_str()).then_some(length)
}

/// By its value only what is long: a short secret is a word, and a word replaced wherever it
/// stands says what the secret is.
const SECRET_AT_LEAST: usize = 12;
/// A token of Milestone's identity server is far longer than this; a password hardly ever is.
const TOKEN_AT_LEAST: usize = 40;

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The last look over every file of a report.
#[derive(Default)]
pub(crate) struct Cleaner {
    /// What is taken out wherever it stands: long random secrets (tokens, licence codes, the
    /// password of the service account when it is long). Never the password of a user: a
    /// password that is a common word would be shown by every place the word was replaced.
    secrets: Trie,
    /// The password of the service account when it is short, in the forms it can stand in
    /// (as it is, as JSON writes it, as an address writes it): taken out where it stands as a
    /// whole word, whatever its length. It is the one password this report must never carry.
    words: Vec<Vec<char>>,
    /// With "Anonymise": names to their stand-ins, and the addresses met so far.
    names: Option<Trie>,
    /// Names that are words too (in small letters), to their stand-ins: replaced only where a
    /// field says that its value is a name.
    common: HashMap<String, String>,
    counts: BTreeMap<&'static str, usize>,
    addresses: HashMap<String, String>,
    /// Numbers that look like an address and are none: versions.
    versions: HashSet<String>,
    /// With "Anonymise": e-mail addresses (recipients of a notification profile) to `mail-N`.
    mails: HashMap<String, String>,
    /// With "Anonymise": the reasons given before recordings were opened (free text, which may
    /// name anybody) to `reason-N`.
    reasons: HashMap<String, String>,
    /// With "Anonymise": the comments written to alarms (free text) to `comment-N`.
    comments: HashMap<String, String>,
}

impl Cleaner {
    pub(crate) fn new(anonymise: bool) -> Cleaner {
        Cleaner { names: anonymise.then(Trie::default), ..Cleaner::default() }
    }

    pub(crate) fn secret(&mut self, value: &str) {
        if value.trim().chars().count() >= SECRET_AT_LEAST {
            self.secrets.add(value.trim(), "***", false);
        }
    }

    /// The password of the service account: by its value whatever its length. A long one
    /// wherever it stands, a short one where it stands as a whole word (and not as the key of a
    /// field: "admin=true" stays what it is for a password "admin").
    pub(crate) fn service_password(&mut self, value: &str) {
        if value.is_empty() {
            return;
        }
        // As JSON writes it inside a text (a quote and a backslash get a backslash), and as an
        // address or a form does ("%21" for "!", in either case of the letters, "+" for a blank).
        let in_json = serde_json::to_string(value).map(|quoted| quoted[1..quoted.len() - 1].to_string()).unwrap_or_default();
        let in_address = |capitals: bool, plus: bool| -> String {
            let one = |c: u8| match c {
                c if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) => char::from(c).to_string(),
                b' ' if plus => "+".to_string(),
                c if capitals => format!("%{c:02X}"),
                c => format!("%{c:02x}"),
            };
            value.bytes().map(one).collect()
        };
        // And as a line of the own log has it inside a quoted value (`said="…"`).
        let mut forms = vec![value.to_string()];
        for form in [in_json, crate::log::in_quotes(value), in_address(true, false), in_address(false, false), in_address(true, true), in_address(false, true)] {
            if !form.is_empty() && !forms.contains(&form) {
                forms.push(form);
            }
        }
        for form in forms {
            if value.trim().chars().count() >= SECRET_AT_LEAST {
                self.secrets.add(form.trim(), "***", false);
            } else {
                self.words.push(form.chars().collect());
            }
        }
    }

    /// The length of a form of the short service password that stands at `i` as a whole word.
    /// A word ends only where a letter, a digit or "_" would go on: a password that itself
    /// begins or ends with another character needs no edge there ("Pw7!x" holds "Pw7!").
    fn short_password(&self, chars: &[char], i: usize) -> Option<usize> {
        let whole = |form: &&Vec<char>| {
            let before = !word(form[0]) || i == 0 || !word(chars[i - 1]);
            let after = !word(form[form.len() - 1]) || chars.get(i + form.len()).is_none_or(|next| !word(*next));
            before && after
        };
        self.words.iter().filter(|form| chars[i..].starts_with(form)).filter(whole).map(Vec::len).max()
    }

    pub(crate) fn version(&mut self, value: &str) {
        self.versions.insert(value.trim().to_string());
    }

    /// A name of a `kind` ("user", "camera"): the same stand-in wherever it is written, in any
    /// letters, as a whole word. A name that cannot be told from a word (shorter than four
    /// letters, a small number, a word of `FORM_WORDS` or `COMMON_WORDS`) gets its stand-in only
    /// where a field says that it is a name (`name_value`, `whole`). Left alone altogether: the
    /// name of the built-in role, and an id (what has no name is written by its id, which says
    /// nothing about anyone and stays the same in every line).
    pub(crate) fn name(&mut self, kind: &'static str, name: &str) {
        let name = name.trim();
        let Some(names) = self.names.as_mut() else { return };
        let low = name.to_lowercase();
        // ("service" is what the log calls the login of the service itself: `as=service`.)
        if name.is_empty() || low == "service" || name.eq_ignore_ascii_case("Administrators") || name.parse::<std::net::Ipv4Addr>().is_ok() || uuid::Uuid::parse_str(name).is_ok() || self.common.contains_key(&low) {
            return;
        }
        if names.longest(&name.chars().collect::<Vec<_>>(), 0, true, true).is_some_and(|(n, _)| n == name.chars().count()) {
            return;
        }
        let n = self.counts.entry(kind).or_insert(0);
        *n += 1;
        let put = format!("{kind}-{n}");
        // (The name of a computer stands in addresses, where no field says what it is: three letters are enough there.)
        // A Windows account: also as JSON writes its backslash, and its two halves by themselves.
        if let Some((domain, account)) = name.split_once('\\').filter(|(domain, _)| kind == "user" && !domain.starts_with('[')) {
            names.add(name, &put, true);
            names.add(&name.replace('\\', "\\\\"), &put, true);
            self.name("user", account);
            self.name("domain", domain);
            return;
        }
        let common = name.chars().count() < if kind == "host" { 3 } else { 4 } || (name.len() < 5 && name.bytes().all(|c| c.is_ascii_digit())) || FORM_WORDS.contains(&low.as_str()) || COMMON_WORDS.contains(&low.as_str());
        match common {
            true => drop(self.common.insert(low, put)),
            false => names.add(name, &put, true),
        }
    }

    /// The stand-in of a value that is a name and nothing else (a cell of the column "user"),
    /// when the name is one that is replaced only in such places; else the value as it is, for
    /// `clean` to look at.
    pub(crate) fn whole(&self, value: &str) -> String {
        self.common.get(&value.trim().to_lowercase()).cloned().unwrap_or_else(|| value.to_string())
    }

    /// The same for the columns of a table that hold names: every row but the first, which names the columns.
    fn columns(&self, rows: &mut [Vec<String>], names: &[usize]) {
        for row in rows.iter_mut().skip(1) {
            for at in names {
                if let Some(cell) = row.get_mut(*at) {
                    *cell = self.whole(cell);
                }
            }
        }
    }

    /// The host of an address ("https://vms.example:443/x" or "192.0.2.5:80") as a name of a computer.
    pub(crate) fn host_of(&mut self, address: &str) {
        let rest = address.trim().split_once("://").map_or(address.trim(), |(_, rest)| rest);
        let host = rest.split(['/', '?']).next().unwrap_or("");
        let host = if host.starts_with('[') { host.split(']').next().unwrap_or("").trim_start_matches('[') } else { host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|c| c.is_ascii_digit())).map_or(host, |(name, _)| name) };
        self.name("host", host);
    }

    fn address(&mut self, text: &str) -> String {
        let n = self.addresses.len() + 1;
        self.addresses.entry(text.to_string()).or_insert_with(|| format!("ip-{n}")).clone()
    }

    fn mail(&mut self, text: &str) -> String {
        let n = self.mails.len() + 1;
        self.mails.entry(text.to_lowercase()).or_insert_with(|| format!("mail-{n}")).clone()
    }

    /// The reason of an entry (`reason: "…"`, written last by `reasons::because`) that starts at
    /// `i`: its length and its stand-in. Its quotes differ by file (`"` in Activity, `""` in a
    /// CSV cell, `'` in the log, where `log::kv` turns quotes into apostrophes): it ends at the
    /// last such quote of the line, else at the end of the line. The same text gets the same
    /// stand-in in every file.
    fn reason(&mut self, chars: &[char], i: usize) -> Option<(usize, String)> {
        const HEAD: &str = "reason: ";
        let head: Vec<char> = HEAD.chars().collect();
        if i < head.len() || chars[i - head.len()..i] != head[..] {
            return None;
        }
        let quote: &[char] = [&['"', '"'][..], &['\\', '"'][..], &['"'][..], &['\''][..]].into_iter().find(|q| chars[i..].starts_with(q))?;
        let from = i + quote.len();
        let mut line_end = chars.len();
        while line_end > from && matches!(chars[line_end - 1], '\n' | '\r') {
            line_end -= 1;
        }
        let mut end = (from..line_end).rev().find(|at| chars[*at..line_end].starts_with(quote)).unwrap_or(line_end);
        // In a CSV cell the reason ends in `"""`: its closing quote is the first of that run.
        while end > from && end < line_end && chars[end - 1..line_end].starts_with(quote) {
            end -= 1;
        }
        if end <= from {
            return None;
        }
        let said: String = chars[from..end].iter().map(|c| if matches!(c, '"' | '\\') { '\'' } else { *c }).collect::<String>().replace("''", "'");
        let put = self.reason_of(said);
        Some((end - i, format!("{}{put}", quote.iter().collect::<String>())))
    }

    /// The stand-in of a reason (one text, the same stand-in wherever it stands).
    fn reason_of(&mut self, said: String) -> String {
        let n = self.reasons.len() + 1;
        self.reasons.entry(said).or_insert_with(|| format!("reason-{n}")).clone()
    }

    /// The reason in the address of an archive socket (`?…&reason=…`, as log lines of earlier
    /// builds wrote it; the end line writes `reason=(given)` now) that starts at `i`: its length
    /// and its stand-in. It ends where the address does (`&`, a space, a quote).
    fn reason_in_address(&mut self, chars: &[char], i: usize) -> Option<(usize, String)> {
        const HEAD: &str = "reason=";
        let head: Vec<char> = HEAD.chars().collect();
        if i < head.len() + 1 || chars[i - head.len()..i] != head[..] || !matches!(chars[i - head.len() - 1], '?' | '&') {
            return None;
        }
        let n = chars[i..].iter().take_while(|c| !matches!(c, '&' | '"' | '\'' | '#') && !c.is_whitespace()).count();
        let raw: String = chars[i..i + n].iter().collect();
        if n == 0 || raw == "(given)" {
            return None;
        }
        // As the page sent it (`encodeURIComponent`), so the same reason has the stand-in it has in Activity.
        let said = percent_decoded(&raw.replace('+', " "));
        let said = super::reasons::given(Some(&said)).unwrap_or(said);
        let said = said.chars().map(|c| if matches!(c, '"' | '\\') { '\'' } else { c }).collect::<String>().replace("''", "'");
        Some((n, self.reason_of(said)))
    }

    /// The reason for closing or the comment of an alarm in its Activity entry (`: reason “…”`,
    /// `comment “…”`, `alarms::one_act`) whose opening quote is at `i`: its length up to the
    /// closing quote and its stand-in. A reason ends before `”; comment “` when a comment follows,
    /// else, like a comment, at the last `”` of the line (the text may hold one itself).
    fn alarm_text(&mut self, chars: &[char], i: usize) -> Option<(usize, String)> {
        if chars[i] != '“' {
            return None;
        }
        let before = |word: &str| {
            let w: Vec<char> = word.chars().collect();
            i > w.len() && chars[i - w.len()..i] == w[..] && matches!(chars[i - w.len() - 1], ' ' | ':' | ';')
        };
        let comment = before("comment ");
        if !comment && !before("reason ") {
            return None;
        }
        let from = i + 1;
        let next: Vec<char> = "”; comment “".chars().collect();
        let end = if comment { None } else { (from..chars.len()).find(|at| chars[*at..].starts_with(&next)) };
        let end = end.or_else(|| (from..chars.len()).rev().find(|at| chars[*at] == '”'))?;
        let said: String = chars[from..end].iter().collect();
        let put = if comment {
            let n = self.comments.len() + 1;
            self.comments.entry(said).or_insert_with(|| format!("comment-{n}")).clone()
        } else {
            self.reason_of(said)
        };
        Some((end - i, format!("“{put}")))
    }

    /// One text, cleaned: every file of the report passes here. Names are replaced as whole
    /// words only.
    pub(crate) fn clean(&mut self, text: &str) -> String {
        let text = crate::log::without_keys(text);
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let line = crate::log::scrub(line);
            let line = if self.names.is_some() { std::borrow::Cow::Owned(without_profile(&line)) } else { line };
            let chars: Vec<char> = line.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                if let Some((n, put)) = self.secrets.longest(&chars, i, false, false) {
                    out.push_str(put);
                    i += n;
                    continue;
                }
                // A word in front of "=" is the key of a field ("gate=open"), and so is one in
                // quotes in front of ":" in JSON: not somebody's name, and not a password.
                let a_key = |n: usize| {
                    let field = chars.get(i + n) == Some(&'=') && (i == 0 || chars[i - 1] == ' ');
                    let json = i > 0 && chars[i - 1] == '"' && chars.get(i + n) == Some(&'"') && chars[i + n + 1..].iter().find(|c| **c != ' ') == Some(&':');
                    field || json
                };
                if let Some(n) = self.short_password(&chars, i).filter(|n| !a_key(*n)) {
                    out.push_str("***");
                    i += n;
                    continue;
                }
                if self.names.is_some() {
                    if let Some((n, put)) = self.reason(&chars, i).or_else(|| self.reason_in_address(&chars, i)).or_else(|| self.alarm_text(&chars, i)) {
                        out.push_str(&put);
                        i += n;
                        continue;
                    }
                    if let Some(n) = email(&chars, i) {
                        let found: String = chars[i..i + n].iter().collect();
                        let put = self.mail(&found);
                        out.push_str(&put);
                        i += n;
                        continue;
                    }
                }
                let starts = i == 0 || !chars[i - 1].is_alphanumeric();
                if starts && !self.common.is_empty() {
                    // The value of a field that holds a name, when it is a name that is a word too.
                    let found = name_value(&chars, i).and_then(|n| self.common.get(&chars[i..i + n].iter().collect::<String>().to_lowercase()).map(|put| (n, put)));
                    if let Some((n, put)) = found {
                        out.push_str(put);
                        i += n;
                        continue;
                    }
                }
                if starts {
                    let names = self.names.as_ref().filter(|_| i == 0 || chars[i - 1] != '_');
                    if let Some((n, put)) = names.and_then(|names| names.longest(&chars, i, true, true)).filter(|(n, _)| !a_key(*n)) {
                        out.push_str(put);
                        i += n;
                        continue;
                    }
                    if self.names.is_some() {
                        if let Some(n) = ipv4(&chars, i) {
                            let found: String = chars[i..i + n].iter().collect();
                            if !self.versions.contains(&found) && !matches!(found.as_str(), "127.0.0.1" | "0.0.0.0") {
                                let put = self.address(&found);
                                out.push_str(&put);
                                i += n;
                                continue;
                            }
                        }
                    }
                }
                out.push(chars[i]);
                i += 1;
            }
        }
        out
    }
}

/// `%XX` of an address as the bytes they stand for (read as UTF-8); a `%` without two hex digits stays.
pub(super) fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => { out.push(b); i += 3; }
            None => { out.push(bytes[i]); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path under `C:\Users\<account>\` without the name of the account, however the path is
/// written (in JSON its backslashes are doubled).
fn without_profile(line: &str) -> String {
    // Only ASCII is folded: the places found in `low` are places in `line` then ("İ" in other
    // letters is longer than itself).
    let low = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while let Some(found) = low[at..].find("users") {
        let start = at + found + 5;
        let rest = &line[start..];
        let before_ok = line[..at + found].ends_with(['\\', '/']);
        let sep = ["\\\\", "\\", "/"].into_iter().find(|sep| rest.starts_with(sep));
        out.push_str(&line[at..start]);
        at = start;
        let (true, Some(sep)) = (before_ok, sep) else { continue };
        let name = &rest[sep.len()..];
        let end = name.find(['\\', '/', '"', ' ', '\n', '\r']).unwrap_or(name.len());
        if end > 0 && !["public", "default", "all users"].contains(&name[..end].to_lowercase().as_str()) {
            out.push_str(sep);
            out.push_str("account");
            at = start + sep.len() + end;
        }
    }
    out.push_str(&line[at..]);
    out
}

/// An e-mail address that starts at `from` ("name@host.example"): its length.
fn email(text: &[char], from: usize) -> Option<usize> {
    let local = |c: char| c.is_alphanumeric() || "._%+-'".contains(c);
    if (from > 0 && local(text[from - 1])) || !text[from].is_alphanumeric() {
        return None;
    }
    let mut i = from;
    while i < text.len() && local(text[i]) {
        i += 1;
    }
    if text.get(i) != Some(&'@') {
        return None;
    }
    i += 1;
    let host = i;
    let mut last_dot = None;
    while i < text.len() && (text[i].is_alphanumeric() || text[i] == '-' || (text[i] == '.' && text.get(i + 1).is_some_and(|c| c.is_alphanumeric()))) {
        if text[i] == '.' {
            last_dot = Some(i);
        }
        i += 1;
    }
    let dot = last_dot.filter(|d| *d > host)?;
    (i - dot > 2 && text[dot + 1..i].iter().all(|c| c.is_alphabetic())).then_some(i - from)
}

/// An IPv4 address that starts at `from`: its length. Not what is a version: a number after
/// "Name/" (a browser says "Chrome/131.0.0.0") or after the word "version".
fn ipv4(text: &[char], from: usize) -> Option<usize> {
    let mut i = from;
    for part in 0..4 {
        let start = i;
        while i < text.len() && text[i].is_ascii_digit() && i - start < 3 {
            i += 1;
        }
        let digits: String = text[start..i].iter().collect();
        if digits.is_empty() || digits.parse::<u16>().ok()? > 255 {
            return None;
        }
        if part < 3 {
            if text.get(i) != Some(&'.') {
                return None;
            }
            i += 1;
        }
    }
    if text.get(i).is_some_and(|c| c.is_alphanumeric()) || (text.get(i) == Some(&'.') && text.get(i + 1).is_some_and(|c| c.is_ascii_digit())) {
        return None;
    }
    let before: String = text[from.saturating_sub(9)..from].iter().collect::<String>().to_lowercase();
    let named = before.ends_with('/') && before.chars().rev().nth(1).is_some_and(|c| c.is_alphanumeric());
    if named || before.ends_with('.') || ["version ", "version=", "version\":\"", "version\": \""].iter().any(|word| before.ends_with(word)) {
        return None;
    }
    Some(i - from)
}

// ---------- what goes in

/// Rows as lines of a CSV file, every cell through `csv_cell`.
pub(super) fn csv(rows: &[Vec<String>]) -> String {
    rows.iter().map(|row| row.iter().map(|cell| csv_cell(cell)).collect::<Vec<_>>().join(",")).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default() + "\n"
}

/// The size of everything in a folder, and how many files that is.
fn folder_size(dir: &std::path::Path, depth: u32) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.metadata() {
            Ok(m) if m.is_dir() && depth < 6 => {
                let (b, f) = folder_size(&entry.path(), depth + 1);
                bytes += b;
                files += f;
            }
            Ok(m) if m.is_file() => {
                bytes += m.len();
                files += 1;
            }
            _ => {}
        }
    }
    (bytes, files)
}

/// The warnings and errors of the log by what they say, without what is particular to each (ids
/// and numbers): how often, first and last. Fed line by line, so no log is held for it.
#[derive(Default)]
pub(crate) struct Errors {
    groups: BTreeMap<(String, String, String), (u64, String, String)>,
}

impl Errors {
    fn pattern(text: &str) -> String {
        let mut out = String::new();
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let word_start = i == 0 || !chars[i - 1].is_alphanumeric();
            if word_start && chars[i].is_ascii_hexdigit() {
                let mut end = i;
                while end < chars.len() && (chars[end].is_ascii_hexdigit() || chars[end] == '-' || chars[end] == '.' || chars[end] == ':') {
                    end += 1;
                }
                let run: String = chars[i..end].iter().collect();
                let ends = chars.get(end).is_none_or(|c| !c.is_alphanumeric());
                // The answer's status says what kind of failure it was: it stays.
                if ends && out.ends_with("status=") {
                    out.push_str(&run);
                    i = end;
                    continue;
                }
                if ends && run.chars().any(|c| c.is_ascii_digit()) {
                    out.push_str(if run.len() >= 12 && run.contains('-') { "<id>" } else { "N" });
                    i = end;
                    continue;
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        out.chars().take(240).collect()
    }

    pub(crate) fn add(&mut self, line: &str) {
        let Some((time, level, part, _, text)) = crate::log::fields(line) else { return };
        if !matches!(level, "WARN" | "ERROR") {
            return;
        }
        let entry = self.groups.entry((level.to_string(), part.to_string(), Errors::pattern(text))).or_insert((0, time.to_string(), time.to_string()));
        entry.0 += 1;
        entry.2 = time.to_string();
    }

    pub(crate) fn text(self) -> String {
        let mut all: Vec<_> = self.groups.into_iter().collect();
        all.sort_by_key(|(key, seen)| (std::cmp::Reverse(seen.0), key.clone()));
        let mut out = format!("Warnings and errors of the log files in this report, by what they say (ids are <id>, numbers are N): {}.\n\n", crate::models::counted(all.len(), "kind"));
        for ((level, part, pattern), (count, first, last)) in all {
            out.push_str(&format!("{count:>6} x  {level:<5} {part}  first {first}  last {last}\n          {pattern}\n"));
        }
        out
    }
}

/// What was asked for: the days of logs, and whether names and addresses are replaced.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Options {
    pub days: u32,
    pub anonymise: bool,
}

/// What a report is made of before it is packed.
pub(crate) struct Parts {
    /// (name in the archive, text), not yet cleaned.
    files: Vec<(String, String)>,
    logs: Vec<PathBuf>,
    cleaner: Cleaner,
    notes: Vec<String>,
}

async fn timed<T>(what: &str, timings: &mut Vec<Value>, read: impl std::future::Future<Output = Result<T, MsError>>) -> Option<T> {
    let started = Instant::now();
    let result = read.await;
    timings.push(json!({ "read": what, "ms": started.elapsed().as_millis() as u64, "ok": result.is_ok(), "error": result.as_ref().err().map(|e| e.message.clone()) }));
    result.ok()
}

/// Gathers everything. Reads from Milestone with the login of the service, one request after
/// the other; what cannot be read is said in its place and the rest is still there.
pub(crate) async fn gather(app: &AppState, who: &str, options: Options) -> Parts {
    let mut cleaner = Cleaner::new(options.anonymise);
    let mut notes = vec![];
    let now = Local::now();
    let since = now - chrono::Duration::days(i64::from(options.days));
    let version = env!("CARGO_PKG_VERSION");
    cleaner.version(version);

    // ---- what must never be in it, by its value: what is long and random (`Cleaner::secret`
    // leaves out what is short). The passwords of the people signed in are not among it; their
    // clients are asked for their secrets and only what has the length of a token is taken.
    let settings = app.conn.settings().or_else(|| app.store.connection());
    // The password of the service account is the exception: always, whatever its length.
    if let Some(password) = settings.as_ref().and_then(|s| s.password.as_ref()) {
        cleaner.service_password(password);
    }
    let sessions: Vec<(String, bool, Vec<String>, u64, bool)> = {
        let sessions = app.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.iter().map(|(token, s)| (s.me.user.clone(), s.me.is_admin(), [vec![token.clone()], s.me.client.secrets().into_iter().filter(|secret| secret.len() >= TOKEN_AT_LEAST).collect()].concat(), s.born.elapsed().as_secs(), s.remember)).collect()
    };
    for secret in sessions.iter().flat_map(|s| s.2.iter()) {
        cleaner.secret(secret);
    }
    let client = app.conn.client();
    for secret in client.iter().flat_map(|c| c.secrets()) {
        cleaner.secret(&secret);
    }
    // The login of My Milestone kept for the licence page, whatever its length.
    if let Some(user) = super::licenses::login_kept(&app.store).and_then(|v| v["user"].as_str().map(String::from)) {
        cleaner.service_password(&user);
    }

    if options.anonymise {
        // First, so that a site or a recording server named like the computer is "host-1" everywhere.
        cleaner.name("host", &std::env::var("COMPUTERNAME").unwrap_or_default());
        if let Some(s) = &settings {
            cleaner.host_of(&s.server_url);
            cleaner.name("user", &s.username);
        }
        cleaner.name("user", who);
        // Activity names the hosts of the addresses this service keeps: an assistant's and a tile server's.
        for a in app.store.assistants() {
            cleaner.host_of(&a.address);
        }
        for t in app.store.tile_servers() {
            for address in [&t.url, &t.style_url, &t.glyphs_url, &t.sprite_url] {
                cleaner.host_of(address);
            }
        }
    }

    // ---- Milestone, with the login of the service
    let mut timings = vec![];
    let mut milestone = json!({ "server": settings.as_ref().map(|s| s.server_url.clone()), "account": settings.as_ref().map(|s| s.username.clone()), "connected": app.conn.connected(), "lastError": app.conn.state().last_error });
    let mut users = vec![];
    if let Some(client) = &client {
        if let Some(sites) = timed("sites", &mut timings, client.call(reqwest::Method::GET, "sites", None)).await {
            let sites: Vec<Value> = sites["array"].as_array().cloned().unwrap_or_default();
            for site in &sites {
                cleaner.name("site", site["name"].as_str().unwrap_or(""));
                cleaner.version(site["version"].as_str().unwrap_or(""));
            }
            milestone["sites"] = sites.iter().map(|s| json!({ "id": s["id"], "name": s["name"], "version": s["version"], "description": s["description"], "timeZone": s["timeZone"] })).collect();
        }
        if let Some(list) = timed("recordingServers", &mut timings, app.conn.recorders()).await {
            for r in &list {
                cleaner.name("host", &r.host);
                cleaner.host_of(&r.uri);
                cleaner.name("recorder", &r.name);
                cleaner.version(&r.version);
            }
            milestone["recordingServers"] = list.iter().map(|r| {
                let reach = app.recorders.reach(&r.id);
                json!({ "id": r.id, "name": r.name, "enabled": r.enabled, "host": r.host, "port": r.port, "encrypted": r.tls, "version": r.version, "lastAnswered": reach.last_ok.map(|t| t.to_rfc3339()), "state": if !r.enabled { "disabled" } else if reach.wait().is_some() { "not answering" } else if reach.last_ok.is_some() { "answers" } else { "not asked yet" } })
            }).collect();
        }
        let by_state = |list: &[Value]| json!({ "all": list.len(), "enabled": list.iter().filter(|x| x["enabled"] == true).count(), "disabled": list.iter().filter(|x| x["enabled"] != true).count() });
        if let Some(list) = timed("hardware?disabled", &mut timings, client.hardware_all()).await {
            for h in &list {
                cleaner.name("hardware", h["name"].as_str().unwrap_or(""));
                cleaner.host_of(h["address"].as_str().unwrap_or(""));
                cleaner.name("user", h["userName"].as_str().unwrap_or(""));
            }
            milestone["hardware"] = by_state(&list);
        }
        if let Some(list) = timed("cameras?disabled", &mut timings, client.cameras_all()).await {
            for c in &list {
                cleaner.name("camera", c["name"].as_str().unwrap_or(""));
                cleaner.name("camera", c["shortName"].as_str().unwrap_or(""));
            }
            milestone["cameras"] = by_state(&list);
        }
        if let Some(list) = timed("roles?includeChildren=users", &mut timings, client.roles_with_members()).await {
            for (role, members) in &list {
                cleaner.name("role", &role.name);
                for m in members {
                    cleaner.name("user", &m.account);
                    cleaner.name("user", &m.display_name);
                }
            }
            milestone["roles"] = json!({ "all": list.len(), "members": list.iter().map(|(_, m)| m.len()).sum::<usize>() });
        }
        if let Some(list) = timed("basicUsers", &mut timings, client.basic_users()).await {
            milestone["basicUsers"] = json!(list.len());
            users = list;
        }
        match timed("licenseInformations and its parts", &mut timings, licenses::read(client, true)).await {
            Some([info, products, overview, details]) => {
                // Every licence code is taken out by its value too, wherever else it may be written.
                for code in info["array"].as_array().into_iter().chain(products["array"].as_array()).flatten().filter_map(|x| x["slc"].as_str()) {
                    cleaner.secret(code);
                }
                let mut page = licenses::page(&info, &products, &overview, &details, false);
                fn no_codes(v: &mut Value) {
                    match v {
                        Value::Object(o) => {
                            o.retain(|k, _| !k.to_lowercase().contains("slc"));
                            o.values_mut().for_each(no_codes);
                        }
                        Value::Array(a) => a.iter_mut().for_each(no_codes),
                        _ => {}
                    }
                }
                no_codes(&mut page);
                milestone["licence"] = page;
            }
            None => milestone["licence"] = json!({ "known": false }),
        }
        match timed("failoverGroups and failoverRecorders", &mut timings, servers::failover_all(client)).await {
            Some(failover) => {
                fn names(v: &Value, cleaner: &mut Cleaner) {
                    match v {
                        Value::Object(o) => {
                            for (k, v) in o {
                                match (k.as_str(), v.as_str()) {
                                    ("name", Some(name)) => cleaner.name("server", name),
                                    ("hostName" | "address" | "host", Some(host)) => cleaner.host_of(host),
                                    _ => names(v, cleaner),
                                }
                            }
                        }
                        Value::Array(a) => a.iter().for_each(|v| names(v, cleaner)),
                        _ => {}
                    }
                }
                names(&failover, &mut cleaner);
                milestone["failover"] = failover;
            }
            None => milestone["failover"] = Value::Null,
        }
        if let Some(items) = timed("mobile servers (mipItems)", &mut timings, servers::mobile_items(client)).await {
            for (item, address) in &items {
                cleaner.name("server", item["Name"].as_str().unwrap_or(""));
                cleaner.host_of(address);
            }
            milestone["mobileServers"] = items.iter().map(|(item, address)| json!({ "name": item["Name"], "address": address, "answers": servers::reach(&servers::mobile_service(address)) })).collect();
        }
        if options.anonymise {
            // The names of everything else Milestone has that the log may name.
            for (resource, _, group_resource) in catalog::DEVICE_KINDS {
                if *resource != "cameras" {
                    for d in client.named(resource).await.unwrap_or_default() {
                        cleaner.name("device", &d.name);
                    }
                }
                for g in client.group_tree(group_resource, resource).await.unwrap_or_default() {
                    cleaner.name("devicegroup", &g.name);
                }
            }
        }
    } else {
        notes.push("The service is not connected to Milestone: milestone.json has only what the service knows by itself.".to_string());
    }
    milestone["timingsOfReadsDoneNow"] = json!(timings);
    let figures = crate::milestone::stats();
    milestone["lastErrorsPerRequest"] = figures["lastErrors"].clone();
    milestone["status"] = app.sysstatus.system(None);
    // Who uses the mobile app: counts only, and their names are taken out wherever else they stand.
    let (mobile, mobile_users) = app.mobile.figures();
    milestone["mobileStatus"] = mobile;
    // Who is connected to the Event Server: the same.
    let (online, connected) = app.mip.figures();
    milestone["online"] = online;
    for name in mobile_users.iter().chain(&connected) {
        cleaner.name("user", name);
    }

    // ---- names the service knows by itself
    if options.anonymise {
        for u in &users {
            cleaner.name("user", &u.account);
            cleaner.name("user", &u.display_name);
        }
        for s in &sessions {
            cleaner.name("user", &s.0);
        }
    }
    let groups = app.store.groups();
    for g in &groups {
        cleaner.name("usergroup", &g.name);
        for m in &g.members {
            cleaner.name("user", &m.account);
            cleaner.name("user", &m.display_name);
        }
    }

    // ---- the service itself
    let certificate = match app.tls.as_ref().map(|t| crate::tls::current(&t.data)) {
        Some(Ok((info, self_made))) => {
            for name in info.names.iter().chain([&info.subject, &info.issuer]) {
                cleaner.host_of(name.trim_start_matches("CN=").split(',').next().unwrap_or(""));
            }
            json!({ "served": true, "selfSigned": self_made, "certificate": info })
        }
        Some(Err(e)) => json!({ "served": true, "error": e }),
        None => json!({ "served": false }),
    };
    let data = &app.place.data;
    let sizes: BTreeMap<String, Value> = std::fs::read_dir(data)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let (bytes, files) = if e.path().is_dir() { folder_size(&e.path(), 0) } else { (e.metadata().map(|m| m.len()).unwrap_or(0), 1) };
            (e.file_name().to_string_lossy().to_string(), json!({ "bytes": bytes, "files": files }))
        })
        .collect();
    let setting = |key: &str| app.store.setting(key).map(|text| serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)));
    let (level, parts, revert) = crate::log::level();
    let limits = crate::log::limits();
    let memory = win::process_memory();
    let system = json!({
        "product": "OpenXClient", "version": version, "build": if cfg!(debug_assertions) { "debug" } else { "release" }, "program": std::env::current_exe().ok().map(|p| p.to_string_lossy().to_string()),
        "os": { "name": "Windows", "version": win::os_version(), "architecture": std::env::consts::ARCH, "computer": std::env::var("COMPUTERNAME").unwrap_or_default(), "processors": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0) },
        "started": app.place.started.1.to_rfc3339_opts(chrono::SecondsFormat::Secs, false), "uptimeSeconds": app.place.started.0.elapsed().as_secs(), "now": now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        "memoryBytes": memory.map(|(now, most, committed)| json!({ "inUse": now, "inUseMost": most, "committed": committed })),
        "dataFolder": { "path": data.to_string_lossy(), "contents": sizes },
        "listen": { "address": app.place.port.listen().to_string(), "missed": app.place.port.missed(), "encrypted": app.secure },
        "certificate": certificate,
        "settings": {
            "connection": settings.as_ref().map(|s| json!({ "serverUrl": s.server_url, "username": s.username, "acceptInvalidCertificates": s.accept_invalid_certificates, "reconcileIntervalSeconds": s.reconcile_interval_seconds, "passwordStored": s.password.is_some() })),
            "report": setting("report"), "reportLastDaily": setting("report.lastDaily"), "port": setting(crate::port::KEY), "updateCheckOff": setting("updates.off"),
            "liveMaxStreams": setting("liveMaxStreams"), "liveMaxViewers": setting("liveMaxViewers"), "archiveMaxSessions": setting("archiveMaxSessions"), "archiveMaxPerUser": setting("archiveMaxPerUser"), "archiveMaxCells": setting("archiveMaxCells"),
            "log": { "level": level.word(), "detailOf": parts, "backToInfoInSeconds": revert, "fileBytes": limits.file_bytes, "keepDays": limits.keep_days, "totalBytes": limits.total_bytes },
        },
        "limits": { "sessionsPerUser": SESSIONS_PER_USER, "sessionHours": SESSION_FOR.as_secs() / 3600, "rememberedDays": REMEMBERED_FOR.as_secs() / 86400, "requestBodyBytes": BODY_AT_MOST, "serverReportBytes": AT_MOST },
        "now_running": {
            "sessions": sessions.iter().map(|s| json!({ "user": s.0, "admin": s.1, "ageSeconds": s.3, "remembered": s.4 })).collect::<Vec<_>>(),
            "live": app.live.figures(), "archiveSessions": app.archive.open(), "exports": app.exports.figures(), "wall": app.wall.figures(),
            "requestsChangingSomething": jobs_running(), "reportBeingWritten": app.reports.overview()["running"],
        },
        "milestoneRequests": { "slots": figures["slots"], "requests": figures["requests"], "permissionTasks": figures["permissionTasks"], "breakers": figures["breakers"] },
    });

    // ---- what OpenXClient keeps itself
    // The long readings of the own database (the activity, the check of the file), not in the thread of the requests.
    type Long = Box<dyn FnOnce(&crate::store::Store) -> (Vec<crate::models::AuditEntry>, String) + Send>;
    let long = |read: Long| {
        let store = app.store.clone();
        async move { tokio::task::spawn_blocking(move || read(&store)).await.unwrap_or_else(|e| (vec![], format!("not read: {e}"))) }
    };
    let from = since.with_timezone(&chrono::Utc).to_rfc3339();
    let (audit, described) = long(Box::new(move |store| (store.audit_since(&from), store.describe()))).await;
    let mut activity = vec![vec!["time".to_string(), "user".into(), "action".into(), "ok".into(), "request".into(), "detail".into()]];
    for a in &audit {
        cleaner.name("user", &a.user);
        activity.push(vec![a.time.clone(), a.user.clone(), a.action.clone(), a.success.to_string(), a.rid.clone(), a.detail.clone()]);
    }
    let mut tasks = vec![vec!["id".to_string(), "what".into(), "since".into(), "server".into(), "user".into(), "about".into(), "told".into()]];
    for t in app.store.open_tasks() {
        cleaner.name("user", &t.user);
        cleaner.host_of(&t.about);
        tasks.push(vec![t.id, t.what, t.since.to_rfc3339(), t.server, t.user, t.about, t.told.to_string()]);
    }
    let schedules: Vec<Value> = app.store.work_schedules().iter().map(|w| {
        cleaner.name("schedule", &w.name);
        let days: BTreeMap<&String, Vec<&str>> = w.days.iter().filter(|(day, _)| day.as_str() >= since.format("%Y-%m-%d").to_string().as_str()).map(|(day, d)| (day, d.users.iter().map(|u| u.display_name.as_str()).collect())).collect();
        for u in w.days.values().flat_map(|d| d.users.iter()) {
            cleaner.name("user", &u.display_name);
            cleaner.name("user", &u.account);
        }
        json!({ "name": w.name, "enabled": w.enabled, "start": w.start, "end": w.end, "daysInAll": w.days.len(), "days": days, "modified": w.modified })
    }).collect();
    let schedules = json!({
        "workSchedules": schedules,
        "worker": { "lastRound": app.worker.last_run.read().unwrap().map(|t| t.to_rfc3339()), "nextChange": app.worker.next_change.read().unwrap().map(|t| t.to_string()), "usersLockedByAWorkSchedule": crate::shifts::locked_by_us(&app.store).len(), "lastError": app.conn.state().last_error },
        "userGroups": groups.iter().map(|g| json!({ "name": g.name, "members": g.members.len() })).collect::<Vec<_>>(),
    });
    let overview = app.reports.overview();
    let mut reports = vec![vec!["id".to_string(), "created".into(), "kind".into(), "pdfBytes".into(), "xlsxBytes".into(), "csvBytes".into()]];
    for r in overview["reports"].as_array().into_iter().flatten() {
        reports.push(vec![r["id"].as_str().unwrap_or("").to_string(), r["created"].as_str().unwrap_or("").to_string(), match r["kind"].as_str() { Some("cameras") => "camera permissions".into(), Some("inventory") => "device inventory".into(), Some("recordings") => "recordings".into(), _ => "roles and users".into() }, r["pdf"].to_string(), r["xlsx"].to_string(), r["csv"].to_string()]);
    }
    for rule in app.xrules.list() {
        cleaner.name("rule", &rule.name);
        for node in rule.nodes.iter().filter(|n| !n.label.is_empty()) {
            cleaner.name("node", &node.label);
        }
    }
    // The points of connectors are named by the service ("Connected"): words that stay.
    for p in app.points.list().into_iter().filter(|p| p.source.is_none()) {
        cleaner.name("data point", &p.name);
    }
    // The columns that hold names and nothing else, and the lists of who is on which day.
    cleaner.columns(&mut activity, &[1]);
    cleaner.columns(&mut tasks, &[4]);
    let mut schedules = schedules;
    for schedule in schedules["workSchedules"].as_array_mut().into_iter().flatten() {
        for day in schedule["days"].as_object_mut().into_iter().flat_map(|days| days.values_mut()) {
            for user in day.as_array_mut().into_iter().flatten() {
                *user = json!(cleaner.whole(user.as_str().unwrap_or("")));
            }
        }
    }
    if options.anonymise {
        // What Milestone no longer has (a camera that was removed, a role that was deleted) is still
        // named by Activity and the log: those names are learned from Activity of the last year.
        let year = (now - chrono::Duration::days(365)).with_timezone(&chrono::Utc).to_rfc3339();
        for a in long(Box::new(move |store| (store.audit_since(&year), String::new()))).await.0 {
            cleaner.name("user", &a.user);
            // Why a write failed is no part of what it was about.
            for name in named_in(&a.action, if a.success { &a.detail } else { super::without_why(&a.detail) }) {
                cleaner.name("item", &name);
            }
        }
    }
    let db = format!("{}\nFile: {} bytes (with its write-ahead log: {} bytes)\n\n{}", data.join("openxclient.db").display(), std::fs::metadata(data.join("openxclient.db")).map(|m| m.len()).unwrap_or(0), std::fs::metadata(data.join("openxclient.db-wal")).map(|m| m.len()).unwrap_or(0), described);

    let files = vec![
        ("system.json".to_string(), pretty(&system)),
        ("milestone.json".to_string(), pretty(&milestone)),
        ("activity.csv".to_string(), csv(&activity)),
        ("open-tasks.csv".to_string(), csv(&tasks)),
        ("schedules.json".to_string(), pretty(&schedules)),
        ("reports.csv".to_string(), csv(&reports)),
        ("db.txt".to_string(), db),
    ];
    Parts { files, logs: crate::log::files_of(Some(options.days)), cleaner, notes }
}

/// The names an entry of Activity carries: what it is about stands in front ("Gate: watched for
/// 2 min", "Gate (camera): name …", "anna → 'Guards'", "group “Site”"). Entries that are about
/// the service itself name nothing.
pub(crate) fn named_in(action: &str, detail: &str) -> Vec<String> {
    const ABOUT_THE_SERVICE: [&str; 21] = ["Settings", "Certificate replaced", "Certificate renewed", "Task ended", "Recording servers checked", "Milestone log read", "Report written", "Report deleted", "Report cancelled", "Server report downloaded", "Log settings changed", "Import", "Signed in", "Signed out", "Sign-in refused", "Setup refused", "Request stopped unexpectedly", "Basic user deleted", "Basic user updated", "Hardware detected", "Hardware scanned"];
    // A reason given before recordings were opened is free text, not a name: it gets a stand-in of its own (`Cleaner::reason`).
    let detail = detail.split_once("; reason: \"").map_or(detail, |(before, _)| before).trim();
    // So are the reason for closing and the comment of an alarm (`Cleaner::alarm_text`).
    let detail = if action.starts_with("Alarm ") { [": reason “", ": comment “"].iter().find_map(|at| detail.split_once(at)).map_or(detail, |(before, _)| before).trim() } else { detail };
    // Nor are the checksums of an export (`Exports::ended`), and many of them would make its entry too long to look at.
    // Only what is checksums to its end: a camera may be called "HQ; SHA-256".
    let sums = |text: &str| text.split(", ").all(|sum| sum.len() == 64 && sum.bytes().all(|c| c.is_ascii_hexdigit()));
    let detail = if action == "Export created" { detail.rsplit_once("; SHA-256: ").filter(|(_, rest)| sums(rest)).map_or(detail, |(before, _)| before) } else { detail };
    // Nor is its note, which can be as long. Only behind the span: a camera may be called "HQ; note".
    let detail = if action == "Export created" { detail.rsplit_once("; note: ").filter(|(before, _)| before.contains(", recordings from ")).map_or(detail, |(before, _)| before) } else { detail };
    if detail.is_empty() || detail.chars().count() > 400 || ABOUT_THE_SERVICE.contains(&action) {
        return vec![];
    }
    let mut out: Vec<String> = vec![];
    let mut quoted = detail.split('“').skip(1);
    out.extend(quoted.by_ref().filter_map(|rest| rest.split_once('”').map(|(name, _)| name.to_string())));
    if action == "Hardware added" {
        // "address as user"
        out.extend(detail.split_once(" as ").map(|(_, user)| user.split(['.', ' ']).next().unwrap_or("").to_string()));
        return out;
    }
    if let Some((one, other)) = [" → ", " ← "].iter().find_map(|arrow| detail.split_once(arrow)).filter(|_| matches!(action, "Added to role" | "Removed from role" | "Role updated")) {
        out.extend([one.to_string(), other.trim_matches('\'').to_string()]);
        return out;
    }
    if action == "Hardware moved" {
        out.extend(detail.split_once(" to ").map(|(name, _)| name.to_string()));
        return out;
    }
    // "11 Door to anna ([basic]\\anna)": the alarm, and whom it was assigned to.
    // The reason of a refusal may follow and have a " to " of its own.
    let person = |who: &str| who.starts_with("nobody") || who.split_once(" (").and_then(|(_, account)| account.split_once(')')).is_some_and(|(account, _)| account.contains('\\'));
    if let Some((alarm, who)) = detail.rmatch_indices(" to ").map(|(at, to)| (&detail[..at], &detail[at + to.len()..])).find(|(_, who)| action == "Alarm assigned" && person(who)) {
        out.push(alarm.to_string());
        out.extend(who.split_once(" (").map(|(name, _)| name.to_string()).filter(|name| name != "nobody"));
        out.retain(|name| name.chars().count() >= 3);
        return out;
    }
    let head = detail.split(": ").next().unwrap_or(detail);
    // A sentence is not a name: a whole sentence as one stand-in would take what happened out of the entry.
    if head.chars().count() > 120 || (head.contains(", ") && action != "Archive viewed") {
        out.retain(|name| name.chars().count() >= 3);
        return out;
    }
    out.push(head.to_string());
    // "Gate (camera)", "Encoder (192.0.2.5)", "Wall (shared with everyone)": also without what is in brackets at its end.
    if let Some((name, _)) = head.rsplit_once(" (").filter(|_| head.ends_with(')')) {
        out.push(name.to_string());
    }
    if action == "Archive viewed" {
        out.extend(head.split(", ").map(String::from));
    }
    // A new name: `name: "old" -> "new"`, both of them.
    if let Some((_, rest)) = detail.split_once("name: \"") {
        if let Some((old, after)) = rest.split_once("\" -> \"") {
            out.push(old.to_string());
            // The new name ends at the next field or at the end: a name may carry a quote itself.
            out.extend(after.split_once("\", ").map(|(new, _)| new).or_else(|| after.strip_suffix('"')).map(String::from));
        }
    }
    out.retain(|name| name.chars().count() >= 3);
    out
}

/// The users a log names (`user=…`, `as=…`), so that they are replaced too when Milestone no
/// longer lists them.
fn users_in(text: &str, cleaner: &mut Cleaner) {
    for key in [" user=", " as="] {
        for (at, _) in text.match_indices(key) {
            let rest = &text[at + key.len()..];
            let value = match rest.strip_prefix('"') {
                Some(quoted) => quoted.split('"').next().unwrap_or(""),
                None => rest.split([' ', '\n', '\r']).next().unwrap_or(""),
            };
            if value != "-" && !value.starts_with('(') {
                cleaner.name("user", value);
            }
        }
    }
}

/// A log file as text; with `last`, its last bytes only, from the first whole line.
fn log_text(path: &std::path::Path, last: Option<u64>) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let from = last.map_or(0, |last| bytes.len().saturating_sub(last as usize));
    if from > 0 {
        return Some(String::from_utf8_lossy(&bytes[from..]).split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default());
    }
    // Without a copy when it is UTF-8, which it is.
    Some(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// Packs the parts into `out`. The log files are cleaned as they are; when all would be more
/// than `at_most` the oldest are left out (and of the one at the edge its older lines), which the
/// manifest says. One log file is held at a time (as read, cleaned and packed), never all of
/// them. Answers the names of the files and the size of the archive.
pub(crate) fn pack<W: Write>(out: W, parts: Parts, who: &str, options: Options, at_most: u64) -> std::io::Result<(Vec<String>, u64)> {
    let Parts { files, logs, mut cleaner, mut notes } = parts;
    let now = Local::now();
    let mut zip = Zip::new(out, now.naive_local());
    let mut listed: Vec<(String, u64)> = vec![];
    // Which logs go in is decided by their sizes, the newest first, so that what is cut is the oldest.
    let mut left = at_most.saturating_sub(files.iter().map(|f| f.1.len() as u64).sum());
    let mut taken: Vec<(&PathBuf, String, Option<u64>)> = vec![];
    let mut cut: Vec<String> = vec![];
    for path in logs.iter().rev() {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if left == 0 {
            cut.push(name);
            continue;
        }
        let Ok(size) = std::fs::metadata(path).map(|m| m.len()) else { continue };
        if size > left {
            cut.push(format!("{name} (its older lines)"));
            taken.push((path, name, Some(left)));
            // What is older than a cut is left out whole: the report has no holes in the middle.
            left = 0;
        } else {
            taken.push((path, name, None));
            left -= size;
        }
    }
    if !cut.is_empty() {
        notes.push(format!("The log files of the chosen days are more than {} MB. Left out, the oldest first: {}.", at_most / 1048576, cut.join(", ")));
    }
    taken.reverse();
    if options.anonymise {
        // Who the logs name must be known before the first file is cleaned: one more reading.
        for (path, _, last) in &taken {
            if let Some(text) = log_text(path, *last) {
                users_in(&text, &mut cleaner);
            }
        }
    }
    for (name, text) in &files {
        let clean = cleaner.clean(text);
        zip.add(name, clean.as_bytes())?;
        listed.push((name.clone(), clean.len() as u64));
    }
    let mut client = String::new();
    let mut errors = Errors::default();
    for (path, name, last) in &taken {
        let Some(text) = log_text(path, *last) else { continue };
        let clean = cleaner.clean(&text);
        drop(text);
        zip.add(&format!("logs/{name}"), clean.as_bytes())?;
        listed.push((format!("logs/{name}"), clean.len() as u64));
        for line in clean.lines() {
            // Already clean: these lines come out of the cleaned file.
            if crate::log::fields(line).is_some_and(|f| f.2 == "client") {
                client.push_str(line);
                client.push('\n');
            }
            errors.add(line);
        }
    }
    zip.add("logs/client.log", client.as_bytes())?;
    listed.push(("logs/client.log".into(), client.len() as u64));
    let errors = errors.text();
    zip.add("errors.txt", errors.as_bytes())?;
    listed.push(("errors.txt".into(), errors.len() as u64));

    let about: [(&str, &str); 10] = [
        ("manifest.txt", "this list"),
        ("system.json", "the service: version, Windows, memory, data folder, address, certificate (never its key), settings and limits, who is signed in, what runs, the figures of the requests to Milestone"),
        ("milestone.json", "Milestone as the service account reads it now: sites, recording servers, counts, failover and mobile servers, the licence without its code, how long standard reads took, the last failure per kind of request, the system status"),
        ("logs/", "the log files of the service of the chosen days, and logs/client.log: what browsers reported (the lines of the part \"client\")"),
        ("errors.txt", "the warnings and errors of these log files by what they say, with how often, first and last"),
        ("activity.csv", "Activity of the chosen days"),
        ("open-tasks.csv", "tasks at Milestone whose records are still to be cleaned up"),
        ("schedules.json", "work schedules (names only), the worker, user groups (names and sizes)"),
        ("reports.csv", "the reports that are kept"),
        ("db.txt", "the database: tables, rows, size, integrity check"),
    ];
    let mut manifest = format!(
        "OpenXClient server report\r\n\r\nMade: {}\r\nBy: {}\r\nVersion: {} ({})\r\nDays of logs: {}\r\nNames and addresses anonymised: {}\r\n\r\n",
        now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        who,
        env!("CARGO_PKG_VERSION"),
        if cfg!(debug_assertions) { "debug" } else { "release" },
        options.days,
        if options.anonymise { "yes. Users, computers, IP addresses, cameras, hardware, other devices, roles, groups, views, work schedules, rules of XRules and data points are named by stand-ins (user-1, host-2, ip-3, camera-17), the same in every file. The list of who is who is not in this report. A name that is a common word too (shorter than four letters, a small number, or a word such as \"admin\", \"test\" or \"total\") is replaced only where a field says that it is a name (user=, \"name\":, the column of a table) and left as it is inside a sentence; ids are left as they are; IPv6 addresses are only replaced where they are the address of something Milestone lists." } else { "no" },
    );
    manifest.push_str("Passwords, tokens, session cookies, licence codes and keys are not in this report: every file was checked for them once more before it was packed.\r\n\r\nWhat is inside:\r\n");
    for (name, what) in about {
        manifest.push_str(&format!("  {name:<16} {what}\r\n"));
    }
    manifest.push_str("\r\nFiles:\r\n  manifest.txt\r\n");
    for (name, size) in &listed {
        manifest.push_str(&format!("  {name}  ({size} bytes)\r\n"));
    }
    if !notes.is_empty() {
        manifest.push_str("\r\nNotes:\r\n");
        for note in &notes {
            manifest.push_str(&format!("  {note}\r\n"));
        }
    }
    let manifest = cleaner.clean(&manifest);
    zip.add("manifest.txt", manifest.as_bytes())?;
    let (_, size) = zip.finish()?;
    let mut names = vec!["manifest.txt".to_string()];
    names.extend(listed.into_iter().map(|l| l.0));
    Ok((names, size))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Ask {
    days: u32,
    anonymise: bool,
}

/// Clears `BUSY` however the building ends.
struct Building;

impl Drop for Building {
    fn drop(&mut self) {
        BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// `POST /api/settings/report { days, anonymise }`: puts the report together and answers with
/// the id it is fetched with, once, within ten minutes (`download`). One at a time.
pub(super) async fn build(State(app): State<App>, Extension(Who(who)): Extension<Who>, Json(ask): Json<Ask>) -> R {
    if !DAYS.contains(&ask.days) {
        return Err(bad("The days of logs are 1, 3, 7 or 14."));
    }
    if BUSY.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err(conflict("A server report is being put together already. Try again when it is done."));
    }
    let _building = Building;
    let options = Options { days: ask.days, anonymise: ask.anonymise };
    let started = Instant::now();
    let parts = gather(&app, &who, options).await;
    let dir = folder(&app);
    let id = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let path = dir.join(format!("{id}.zip"));
    let name = format!("OpenXClient-server-report-{}.zip", Local::now().format("%Y%m%d-%H%M%S"));
    let (to, by) = (path.clone(), who.clone());
    let packed = tokio::task::spawn_blocking(move || -> std::io::Result<(Vec<String>, u64)> {
        std::fs::create_dir_all(&dir)?;
        let file = std::io::BufWriter::new(std::fs::File::create(&to)?);
        pack(file, parts, &by, options, AT_MOST)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r.map_err(|e| e.to_string()));
    let detail = format!("Logs of the last {}{}", crate::models::counted(options.days, "day"), if options.anonymise { ", names and addresses anonymised" } else { "" });
    match packed {
        Ok((files, size)) => {
            WAITING.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), (path, name.clone(), Instant::now()));
            crate::info!("server report made days={} anonymise={} files={} bytes={size} ms={}", options.days, options.anonymise, files.len(), started.elapsed().as_millis());
            app.store.audit(&who, "Server report downloaded", &format!("{detail}: {}", crate::export::size_text(size)), true);
            Ok(Json(json!({ "id": id, "name": name, "size": size, "files": files })))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&path);
            app.store.audit(&who, "Server report downloaded", &format!("{detail}: {e}"), false);
            Err(fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The server report could not be written: {e}")))
        }
    }
}

/// `GET /api/settings/report/{id}`: the file, once. The id is the one `build` answered.
pub(super) async fn download(Path(id): Path<String>) -> Result<Response, ApiError> {
    use tokio::io::AsyncReadExt;
    let waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner()).remove(&id).filter(|w| w.2.elapsed() < KEPT_FOR);
    let (path, name, _) = waiting.ok_or_else(|| not_found("This server report"))?;
    let file = tokio::fs::File::open(&path).await.map_err(|_| not_found("This server report"))?;
    let length = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    // Sent piece by piece; the file is deleted when its last piece was read (or by `tidy`, when
    // the browser went away half way).
    let pieces = futures::stream::unfold((Some(file), path, length), |(file, path, left)| async move {
        let mut file = file?;
        let mut piece = vec![0u8; 256 * 1024];
        match file.read(&mut piece).await {
            Ok(n) if n > 0 => {
                piece.truncate(n);
                let left = left.saturating_sub(n as u64);
                let file = if left == 0 {
                    drop(file);
                    let _ = tokio::fs::remove_file(&path).await;
                    None
                } else {
                    Some(file)
                };
                Some((Ok::<_, std::io::Error>(bytes::Bytes::from(piece)), (file, path, left)))
            }
            Ok(_) => {
                drop(file);
                let _ = tokio::fs::remove_file(&path).await;
                None
            }
            Err(e) => Some((Err(e), (None, path, left))),
        }
    });
    let headers = [(header::CONTENT_TYPE, "application/zip".to_string()), (header::CONTENT_LENGTH, length.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))];
    Ok((headers, axum::body::Body::from_stream(pieces)).into_response())
}

#[cfg(test)]
pub(crate) mod tests {
    #[tokio::test]
    async fn the_hosts_of_assistants_and_tile_servers_are_anonymised() {
        let (app, _) = crate::api::tests::served("support-hosts", None, true).await;
        let mut a = crate::models::Assistant { name: "A".into(), address: "https://model.vms.example:8443/v1".into(), model: "m".into(), ..Default::default() };
        app.store.try_save_assistant(&mut a, crate::store::KeyChange::Keep).unwrap();
        let mut t = crate::models::TileServer { id: uuid::Uuid::new_v4(), name: "T".into(), url: "https://tiles.vms.example/{z}/{x}/{y}".into(), ..Default::default() };
        app.store.try_change_tile_servers(None, &mut [(&mut t, crate::store::KeyChange::Keep)]).unwrap();
        let mut cleaner = super::gather(&app, "boss", super::Options { days: 1, anonymise: true }).await.cleaner;
        let said = cleaner.clean("address model.vms.example:8443, tiles from tiles.vms.example");
        assert!(!said.contains("vms.example"), "{said}");
    }

    #[test]
    fn a_windows_account_is_anonymised_whole_in_json_and_by_halves() {
        let mut c = super::Cleaner::new(true);
        c.name("user", "CORPNET\\hannah");
        assert_eq!(c.clean("user=CORPNET\\hannah as=corpnet\\Hannah"), "user=user-1 as=user-1");
        assert_eq!(c.clean("{\"user\": \"CORPNET\\\\hannah\"}"), "{\"user\": \"user-1\"}");
        assert_eq!(c.clean("to hannah (CORPNET\\hannah), CORPNET\\other"), "to user-2 (user-1), domain-1\\other");
    }

    use super::*;

    /// The files of a ZIP as this module writes them: name to text. The list at the end must say
    /// of every file what its own header says, in the same order, and where it starts.
    pub(crate) fn unzip(bytes: &[u8]) -> BTreeMap<String, String> {
        use std::io::Read;
        let n = |from: usize, len: usize| bytes[from..from + len].iter().rev().fold(0usize, |all, b| (all << 8) | *b as usize);
        let mut out = BTreeMap::new();
        // (name, method, flags, crc, packed, size, where it starts)
        let mut headers = vec![];
        let mut at = 0;
        while at + 30 <= bytes.len() && bytes[at..at + 4] == 0x0403_4b50u32.to_le_bytes() {
            let (flags, method, crc, packed, size, name_len, extra) = (n(at + 6, 2), n(at + 8, 2), n(at + 14, 4), n(at + 18, 4), n(at + 22, 4), n(at + 26, 2), n(at + 28, 2));
            let name = String::from_utf8(bytes[at + 30..at + 30 + name_len].to_vec()).unwrap();
            let data = &bytes[at + 30 + name_len + extra..at + 30 + name_len + extra + packed];
            assert_eq!((method, flags), (8, 0x0800), "deflate only, names in UTF-8");
            let mut text = Vec::new();
            flate2::read::DeflateDecoder::new(data).read_to_end(&mut text).unwrap();
            let mut sum = flate2::Crc::new();
            sum.update(&text);
            assert_eq!((text.len(), sum.sum() as usize), (size, crc), "{name}");
            assert!(out.insert(name.clone(), String::from_utf8_lossy(&text).to_string()).is_none(), "{name} is there twice");
            headers.push((name, method, flags, crc, packed, size, at));
            at += 30 + name_len + extra + packed;
        }
        // What follows is the list of the files and its end.
        let list = at;
        let mut listed = vec![];
        while at + 46 <= bytes.len() && bytes[at..at + 4] == 0x0201_4b50u32.to_le_bytes() {
            let (flags, method, crc, packed, size, name_len, more, offset) = (n(at + 8, 2), n(at + 10, 2), n(at + 16, 4), n(at + 20, 4), n(at + 24, 4), n(at + 28, 2), n(at + 30, 2) + n(at + 32, 2), n(at + 42, 4));
            listed.push((String::from_utf8(bytes[at + 46..at + 46 + name_len].to_vec()).unwrap(), method, flags, crc, packed, size, offset));
            at += 46 + name_len + more;
        }
        assert_eq!(listed, headers, "the list at the end and the files themselves say the same");
        assert_eq!((at + 22, bytes[at..at + 4].to_vec()), (bytes.len(), 0x0605_4b50u32.to_le_bytes().to_vec()), "the end follows the list and nothing follows the end");
        assert_eq!((n(at + 8, 2), n(at + 10, 2), n(at + 12, 4), n(at + 16, 4)), (headers.len(), headers.len(), at - list, list), "how many files, the size of the list and where it starts");
        out
    }

    #[test]
    fn a_zip_is_read_back_file_by_file() {
        let mut zip = Zip::new(Vec::new(), chrono::NaiveDate::from_ymd_opt(2026, 12, 10).unwrap().and_hms_opt(17, 23, 14).unwrap());
        zip.add("manifest.txt", b"what is inside").unwrap();
        zip.add("logs\\openxclient.log", "a line\nÄnother line\n".repeat(500).as_bytes()).unwrap();
        zip.add("empty.txt", b"").unwrap();
        let (whole, size) = zip.finish().unwrap();
        assert_eq!(size as usize, whole.len());
        let files = unzip(&whole);
        assert_eq!(files.keys().map(String::as_str).collect::<Vec<_>>(), ["empty.txt", "logs/openxclient.log", "manifest.txt"]);
        assert_eq!((files["manifest.txt"].as_str(), files["logs/openxclient.log"].len(), files["empty.txt"].as_str()), ("what is inside", "a line\nÄnother line\n".len() * 500, ""));
        assert!(whole.len() < 2000, "packed: {}", whole.len());
    }

    #[test]
    fn secrets_are_taken_out_of_every_text_whatever_form_they_have() {
        let mut c = Cleaner::new(false);
        c.secret("Hunter2-secret!");
        c.secret("tok0123456789abcdef");
        c.secret("abc"); // too short to be one
        c.secret("camera"); // a password that is a word is never looked for: replaced, it would show itself
        let text = "password was Hunter2-secret! and again xHunter2-secret!x\ncookie tok0123456789abcdef abc camera\nlicence M01-C01-262-01-AB12CD here, not M01-C01-262-01-AB12CDE\nTOKEN#1234-abcd#host//ServerConnector# eyJhbGciOiJSUzI1NiIsImtpZCI6IjEyMyJ9.eyJzdWIiOiJ4In0.sig\n-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBg\n-----END PRIVATE KEY-----\nafter the key 192.0.2.5 stays";
        let clean = c.clean(text);
        assert_eq!(clean, "password was *** and again x***x\ncookie *** abc camera\nlicence *** here, not M01-C01-262-01-AB12CDE\nTOKEN#*** <token>\n<private key removed>\nafter the key 192.0.2.5 stays");
        assert_eq!(c.clean("-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n"), "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n");
        assert_eq!(c.clean("-----BEGIN RSA PRIVATE KEY-----\nMIIE"), "<private key removed>");
    }

    #[test]
    fn the_password_of_the_service_account_is_taken_out_whatever_its_length() {
        // A short one: where it stands as a whole word, not inside another word.
        let mut c = Cleaner::new(false);
        c.service_password("Pw7!");
        assert_eq!(c.clean("typed Pw7! by mistake, \"Pw7!\" too; xPw7! and _Pw7! are other words\n"), "typed *** by mistake, \"***\" too; xPw7! and _Pw7! are other words\n");
        // It ends with a character no word goes on with: what follows it at once does not hide it.
        // And one that begins with such a character is found behind a letter.
        assert_eq!(c.clean("Pw7!x Pw7!_ Pw7!7 (Pw7!)"), "***x ***_ ***7 (***)");
        let mut c = Cleaner::new(false);
        c.service_password("#Pw7");
        assert_eq!(c.clean("x#Pw7 _#Pw7 #Pw7x #Pw7_"), "x*** _*** #Pw7x #Pw7_");
        // As JSON writes it inside a text, and as an address does.
        let mut c = Cleaner::new(false);
        c.service_password("a\"b\\c d!");
        assert_eq!(c.clean("{\"said\":\"typed a\\\"b\\\\c d! here\"} plain a\"b\\c d! and ?p=a%22b%5Cc%20d%21&q=a%22b%5cc+d%21"), "{\"said\":\"typed *** here\"} plain *** and ?p=***&q=***");
        // As a line of the own log writes it inside a quoted value: made by the log itself.
        let line = format!("WARN sync connecting failed {}", crate::log::kv("said", "refused: a\"b\\c d! is wrong"));
        assert_eq!(c.clean(&line), "WARN sync connecting failed said=\"refused: *** is wrong\"");
        let mut c = Cleaner::new(false);
        c.service_password("Pw\"7");
        assert_eq!(c.clean(&crate::log::kv("said", "typed Pw\"7 here")), "said=\"typed *** here\"");
        // One that is a word: the key of a field stays the key.
        let mut c = Cleaner::new(false);
        c.service_password("admin");
        assert_eq!(c.clean("POST /api/x status=200 user=anna admin=true said=\"admin typed admin\""), "POST /api/x status=200 user=anna admin=true said=\"*** typed ***\"");
        // A long one wherever it stands, as before; a user's password is never registered.
        let mut c = Cleaner::new(false);
        c.service_password("Long-Service-Pw-1");
        c.secret("short");
        assert_eq!(c.clean("xLong-Service-Pw-1x short"), "x***x short");
    }

    #[test]
    fn names_and_addresses_get_the_same_stand_in_everywhere() {
        let mut c = Cleaner::new(true);
        c.version("26.2.0.1");
        c.name("host", "DESKTOP-AB12CD3");
        c.name("recorder", "DESKTOP-AB12CD3"); // a recording server named like its computer stays the host
        c.name("user", "anna");
        c.name("user", "Anna"); // the same in other letters
        c.name("user", "al"); // too short
        c.name("camera", "Door");
        c.name("camera", "Door - Camera 12");
        c.name("camera", "12"); // a small number
        c.name("role", "Administrators"); // the built-in role keeps its name
        c.host_of("https://vms.example.local:443/api");
        c.host_of("198.51.100.23:8151");
        let a = c.clean("2026-12-10T10:00:00.000+01:00 INFO  api rid=- GET /api/x status=200 user=anna peer=203.0.113.120 said=\"Door - Camera 12 of ANNA at desktop-ab12cd3 (198.51.100.23) and Door, doorway, al, 12\"\n");
        assert_eq!(a, "2026-12-10T10:00:00.000+01:00 INFO  api rid=- GET /api/x status=200 user=user-1 peer=ip-1 said=\"camera-2 of user-1 at host-1 (ip-2) and camera-1, doorway, al, 12\"\n");
        // The same stand-ins in another file; versions and the loopback are no addresses of anyone.
        let b = c.clean("{\"owner\":\"Anna\",\"server\":\"https://vms.example.local\",\"peer\":\"203.0.113.120\",\"version\":\"26.2.0.1\",\"agent\":\"Chrome/131.0.0.0 Safari/537.36\",\"listen\":\"127.0.0.1:5290\",\"other\":\"198.51.100.169\"}");
        assert_eq!(b, "{\"owner\":\"user-1\",\"server\":\"https://host-2\",\"peer\":\"ip-1\",\"version\":\"26.2.0.1\",\"agent\":\"Chrome/131.0.0.0 Safari/537.36\",\"listen\":\"127.0.0.1:5290\",\"other\":\"ip-3\"}");
        assert_eq!(c.clean("Administrators and administrators"), "Administrators and administrators");
        // Somebody whose name is also the key of a field: the key stays what it is, in a line and in JSON.
        c.name("camera", "gate");
        assert_eq!(c.clean("status=200 camera=gate gate=open by Gate, not gate_2 or old_gate\n{\"gate\": \"gate\"}"), "status=200 camera=camera-4 gate=open by camera-4, not gate_2 or old_gate\n{\"gate\": \"camera-4\"}");
        // A group called like a word of the form of a line keeps its name, and the line its form.
        for name in ["user", "Status", "admin", "api", "time"] {
            c.name("usergroup", name);
        }
        let line = "2026-12-10T10:00:00.000+01:00 INFO  api rid=- GET /api/x status=200 user=anna admin=true\ntime,user,action\n";
        assert_eq!(c.clean(line), line.replace("user=anna", "user=user-1"));
        // Without the tick nothing is renamed.
        let mut plain = Cleaner::new(false);
        plain.name("user", "anna");
        assert_eq!(plain.clean("user=anna peer=203.0.113.120"), "user=anna peer=203.0.113.120");
        let mut seen = Cleaner::new(true);
        users_in("x api rid=- GET /a status=200 user=\"Old Operator\" admin=false\ny milestone rid=- GET roles status=200 as=gone-user\nz user=- as=service user=(not known)", &mut seen);
        assert_eq!(seen.clean("Old Operator, gone-user, service"), "user-1, user-2, service");
    }

    #[test]
    fn mail_addresses_and_reasons_get_the_same_stand_in_in_every_file_when_anonymised() {
        let mut c = Cleaner::new(true);
        // A recipient of a notification profile, changed in Activity and in the log.
        let detail = "Guards: recipients: [\"ops.lead@vms.example\"] -> [\"Ops.Lead@vms.example\",\"night-shift+gate@corp.vms.example\"]";
        assert_eq!(c.clean(detail), "Guards: recipients: [\"mail-1\"] -> [\"mail-1\",\"mail-2\"]");
        assert_eq!(c.clean("say hello to x@y or user@host but not @vms.example or 1.2@3.4"), "say hello to x@y or user@host but not @vms.example or 1.2@3.4");
        // The reason of an opening, as Activity keeps it, as a CSV cell writes it and as the log writes it.
        let raw = "Gate, Door: recordings; reason: \"Theft \"at\" the gate | ask Anna\"";
        assert_eq!(c.clean(raw), "Gate, Door: recordings; reason: \"reason-1\"");
        let cell = csv_cell(raw);
        assert_eq!(c.clean(&format!("2026-12-10,anna,Archive opened,true,abc,{cell}\r\n")), "2026-12-10,anna,Archive opened,true,abc,\"Gate, Door: recordings; reason: \"\"reason-1\"\"\"\r\n");
        let line = format!("2026-12-10T10:00:00.000+01:00 INFO  audit rid=abc action=\"Archive opened\" user=anna ok=true {}\n", crate::log::kv("detail", raw));
        assert_eq!(c.clean(&line), "2026-12-10T10:00:00.000+01:00 INFO  audit rid=abc action=\"Archive opened\" user=anna ok=true detail=\"Gate, Door: recordings; reason: 'reason-1'\"\n");
        assert_eq!(c.clean("; reason: \"another one\""), "; reason: \"reason-2\"");
        // Without the tick both stay.
        let mut plain = Cleaner::new(false);
        assert_eq!(plain.clean(detail), detail);
        assert_eq!(plain.clean(raw), raw);
    }

    #[test]
    fn a_reason_in_an_address_and_the_texts_of_alarms_get_stand_ins_when_anonymised() {
        let mut c = Cleaner::new(true);
        c.name("user", "anna");
        let raw = "Gate: recordings; reason: \"Theft \"at\" the gate | ask Anna\"";
        assert_eq!(c.clean(raw), "Gate: recordings; reason: \"reason-1\"");
        // The end line of an archive socket of an earlier build: the same reason, the same stand-in.
        let line = "2026-12-10T10:00:00.000+01:00 INFO  api rid=abc GET /api/archive?cameras=a,b&reason=Theft%20%22at%22%20the%20gate%0A%20ask%20Anna&time=5 status=101 user=anna\n";
        assert_eq!(c.clean(line), "2026-12-10T10:00:00.000+01:00 INFO  api rid=abc GET /api/archive?cameras=a,b&reason=reason-1&time=5 status=101 user=user-1\n");
        assert_eq!(c.clean("GET /api/archive?reason=Other+one status=101"), "GET /api/archive?reason=reason-2 status=101");
        // What this build writes, and a field of the log called reason, stay.
        assert_eq!(c.clean("GET /api/archive?cameras=a&reason=(given) status=101 reason=closed"), "GET /api/archive?cameras=a&reason=(given) status=101 reason=closed");
        // The reason for closing and the comment of an alarm, in Activity, in a failure and in the log.
        let closed = "11 Door 11: reason “False alarm”; comment “Called “Anna”, she said ok”";
        assert_eq!(c.clean(closed), "11 Door 11: reason “reason-3”; comment “comment-1”");
        assert_eq!(c.clean(&format!("{closed} (Milestone did not accept this: x)")), "11 Door 11: reason “reason-3”; comment “comment-1” (Milestone did not accept this: x)");
        let logged = format!("x INFO  audit rid=abc action=\"Alarm closed\" user=anna ok=true {}\n", crate::log::kv("detail", closed));
        assert_eq!(c.clean(&logged), "x INFO  audit rid=abc action=\"Alarm closed\" user=user-1 ok=true detail=\"11 Door 11: reason “reason-3”; comment “comment-1”\"\n");
        assert_eq!(c.clean("12 Gate: comment “Called “Anna”, she said ok”"), "12 Gate: comment “comment-1”");
        assert_eq!(c.clean("12 Gate: reason “False alarm”"), "12 Gate: reason “reason-3”");
        // Neither is a name of the alarm's entry.
        assert_eq!(named_in("Alarm closed", closed), ["11 Door 11"]);
        assert_eq!(named_in("Alarm assigned", "12 Gate to anna ([basic]\\anna) (This alarm cannot be assigned to this person)"), ["12 Gate", "anna"]);
        assert_eq!(named_in("Alarm assigned", "12 Gate to nobody"), ["12 Gate"]);
        assert_eq!(named_in("Alarm commented", "12 Gate: comment “Anna”"), ["12 Gate"]);
        // Without the tick all of it stays.
        let mut plain = Cleaner::new(false);
        assert_eq!(plain.clean(closed), closed);
        assert_eq!(plain.clean(line), line);
    }

    #[test]
    fn a_name_that_is_a_word_too_is_replaced_only_where_a_field_says_it_is_a_name() {
        let mut c = Cleaner::new(true);
        c.name("role", "total");
        c.name("user", "test");
        c.name("user", "Admin");
        c.name("user", "Bob"); // shorter than four letters
        c.name("camera", "Gate North");
        c.name("role", "Administrators");
        // The key of a field and a word inside the name of a product stay; the value of a field that names somebody goes.
        let json = "{\n  \"total\": 12,\n  \"product\": \"XProtect Corporate 2026 R2 Test\",\n  \"role\": \"total\",\n  \"user\": \"admin\",\n  \"displayName\":\"Bob\",\n  \"name\": \"Gate North\",\n  \"note\": \"total of Bob and admin at Gate North\",\n  \"test\": \"test\",\n  \"role\": \"Administrators\"\n}";
        assert_eq!(c.clean(json), "{\n  \"total\": 12,\n  \"product\": \"XProtect Corporate 2026 R2 Test\",\n  \"role\": \"role-1\",\n  \"user\": \"user-2\",\n  \"displayName\":\"user-3\",\n  \"name\": \"camera-1\",\n  \"note\": \"total of Bob and admin at camera-1\",\n  \"test\": \"test\",\n  \"role\": \"Administrators\"\n}");
        // The same in a line of the log, and the same stand-ins as in the other file.
        let line = "2026-12-10T10:00:00.000+01:00 WARN  api rid=- GET /api/test?total=1 status=403 user=admin admin=true as=test said=\"admin is no test, Bob\" user=\"Bob\" role=total total=3\nuser=TEST\n";
        assert_eq!(c.clean(line), "2026-12-10T10:00:00.000+01:00 WARN  api rid=- GET /api/test?total=1 status=403 user=user-2 admin=true as=user-1 said=\"admin is no test, Bob\" user=\"user-3\" role=role-1 total=3\nuser=user-1\n");
        // A value that only starts with such a name is another value.
        assert_eq!(c.clean("user=tester user=\"Bob Miller\" {\"name\": \"total cost\"} auser=admin"), "user=tester user=\"Bob Miller\" {\"name\": \"total cost\"} auser=admin");
        // The column of a table that holds names: every cell of it, not the header and no other column.
        let mut rows = vec![vec!["time".to_string(), "user".into(), "detail".into()], vec!["t".into(), "admin".into(), "admin".into()], vec!["t".into(), "Bob".into(), "test".into()], vec!["t".into(), "somebody".into(), "".into()]];
        c.columns(&mut rows, &[1]);
        assert_eq!(rows, [["time", "user", "detail"], ["t", "user-2", "admin"], ["t", "user-3", "test"], ["t", "somebody", ""]]);
        assert_eq!((c.whole(" Total "), c.whole("totally")), ("role-1".to_string(), "totally".to_string()));
        // Without the tick nothing of it happens.
        let mut plain = Cleaner::new(false);
        plain.name("user", "admin");
        assert_eq!((plain.clean("user=admin"), plain.whole("admin")), ("user=admin".to_string(), "admin".to_string()));
    }

    #[test]
    fn an_id_is_never_taken_for_a_name_and_a_short_computer_name_still_is_one() {
        // What had no name was written by its id (a camera that is gone, in Activity): were it
        // learned as a name, this one id would get a stand-in and every other id would stay.
        let mut c = Cleaner::new(true);
        let id = "c11c11cc-111c-cccc-1111-11c111111111";
        for name in named_in("Live view started", id) {
            c.name("item", &name);
        }
        c.name("camera", id);
        c.name("item", "Old Gate");
        let text = format!("camera={id} of Old Gate, not 7d0e3de9-46f5-45e0-a1f1-889b6c4f6486");
        assert_eq!(c.clean(&text), format!("camera={id} of item-1, not 7d0e3de9-46f5-45e0-a1f1-889b6c4f6486"));
        c.host_of("https://nvr:443/api");
        c.name("user", "nvr"); // the first that claimed it keeps it
        assert_eq!(c.clean("GET https://nvr/api from NVR by user=nvr"), "GET https://host-1/api from host-1 by user=host-1");
    }

    #[test]
    fn warnings_and_errors_are_counted_by_what_they_say() {
        let lines = [
            "2026-12-10T10:00:00.000+01:00 ERROR milestone rid=aaaaaaaaaaaa GET cameras/c11c11cc-111c-cccc-1111-11c111111111 status=500 ms=12 wait_ms=0",
            "2026-12-10T10:00:01.000+01:00 INFO  api rid=- GET /api/x status=200",
            "2026-12-10T11:00:00.000+01:00 ERROR milestone rid=bbbbbbbbbbbb GET cameras/00d7a895-b3cb-4da9-b178-a7eac385c346 status=500 ms=7001 wait_ms=3",
            "2026-12-10T12:00:00.000+01:00 WARN  live rid=- camera lost",
            "an old line",
        ];
        let mut errors = Errors::default();
        lines.into_iter().for_each(|line| errors.add(line));
        let text = errors.text();
        assert!(text.contains("2 kinds"), "{text}");
        assert!(text.contains("     2 x  ERROR milestone  first 2026-12-10T10:00:00.000+01:00  last 2026-12-10T11:00:00.000+01:00\n          GET cameras/<id> status=500 ms=N wait_ms=N\n"), "{text}");
        assert!(text.contains("     1 x  WARN  live"), "{text}");
    }

    #[test]
    fn the_account_of_a_path_is_left_out_however_the_path_is_written() {
        assert_eq!(without_profile("data=C:\\Users\\anna\\AppData\\x and \"C:\\\\Users\\\\Anna K\\\\y\" and /Users/ben/z"), "data=C:\\Users\\account\\AppData\\x and \"C:\\\\Users\\\\account K\\\\y\" and /Users/account/z");
        assert_eq!(without_profile("C:\\Users\\Public\\x, 3 users/day, users"), "C:\\Users\\Public\\x, 3 users/day, users");
        // Letters that are longer in small than in capitals move nothing.
        assert_eq!(without_profile("İİİ kapısı İSTANBUL C:\\Users\\İpek\\x İ"), "İİİ kapısı İSTANBUL C:\\Users\\account\\x İ");
        let mut c = Cleaner::new(true);
        c.name("camera", "İstanbul Kapısı");
        assert_eq!(c.clean("said=\"İİ İstanbul Kapısı at C:\\Users\\İpek\\x\" peer=198.51.100.23 İ\n"), "said=\"İİ camera-1 at C:\\Users\\account\\x\" peer=ip-1 İ\n");
    }

    #[test]
    fn a_cell_that_a_spreadsheet_would_take_for_a_formula_is_text() {
        for (cell, written) in [("=HYPERLINK(\"http://x\",\"y\")", "\"'=HYPERLINK(\"\"http://x\"\",\"\"y\"\")\""), ("+1", "'+1"), ("-2+3", "'-2+3"), ("@SUM(A1)", "'@SUM(A1)"), ("\tx", "'\tx"), ("\r=1", "' =1"), ("a=b", "a=b"), ("Gate - Camera 1", "Gate - Camera 1"), ("a, b", "\"a, b\""), ("", "")] {
            assert_eq!(csv_cell(cell), written, "{cell:?}");
        }
        assert_eq!(csv(&[vec!["user".into(), "detail".into()], vec!["=cmd|' /C calc'!A0".into(), "two\nlines".into()]]), "user,detail\r\n'=cmd|' /C calc'!A0,two lines\r\n");
    }

    #[test]
    fn reports_of_an_earlier_run_go_at_the_start_and_others_after_ten_minutes() {
        let dir = std::env::temp_dir().join(format!("oxc-test-support-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (stray, waiting) = (dir.join("of-an-earlier-run.zip"), dir.join("waiting.zip"));
        std::fs::write(&stray, b"x").unwrap();
        std::fs::write(&waiting, b"x").unwrap();
        WAITING.lock().unwrap().insert("sweep-test-id".into(), (waiting.clone(), "x.zip".into(), Instant::now()));
        // A round like any other: what is young may be one that is being fetched.
        sweep(&dir, false);
        assert!(stray.is_file() && waiting.is_file());
        // The first round after the start: nothing but what waits can be fetched any more.
        sweep(&dir, true);
        assert!(!stray.exists() && waiting.is_file());
        WAITING.lock().unwrap().remove("sweep-test-id");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_logs_are_packed_clean_the_newest_kept_when_they_are_too_many() {
        let dir = std::env::temp_dir().join(format!("oxc-test-support-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let line = |time: &str, level: &str, part: &str, text: &str| format!("2026-12-{time}+01:00 {level:<5} {part} rid=aaaaaaaaaaaa {text}\n");
        let old = line("08T10:00:00.000", "INFO", "api", "GET /api/audit status=200 ms=3 user=anna admin=false peer=203.0.113.120") + &line("08T10:00:01.000", "ERROR", "milestone", "GET sites status=500 ms=20000 as=service said=\"the old one\"");
        let new = line("10T10:00:00.000", "WARN", "client", "kind=decoder user=anna page=/#viewing message=\"Decoding failed\" peer=203.0.113.120 agent=\"Chrome/131.0.0.0\"")
            + &line("10T10:00:01.000", "ERROR", "milestone", "POST basicUsers status=500 ms=12 as=anna said=\"failed for Pack-Secret-3301 at vms.corp.example\"")
            + &line("10T10:00:02.000", "ERROR", "milestone", "POST basicUsers status=500 ms=15 as=anna said=\"failed for Pack-Secret-3301 at vms.corp.example\"")
            + &line("10T10:00:03.000", "INFO", "api", "POST /api/login status=200 ms=191 user=Old-Operator admin=false peer=203.0.113.121");
        let (older, newer) = (dir.join("openxclient-20261208-235959000.log"), dir.join("openxclient.log"));
        std::fs::write(&older, &old).unwrap();
        std::fs::write(&newer, &new).unwrap();
        let parts = |anonymise: bool| {
            let mut cleaner = Cleaner::new(anonymise);
            cleaner.secret("Pack-Secret-3301");
            cleaner.name("user", "anna");
            cleaner.host_of("https://vms.corp.example");
            Parts { files: vec![("system.json".into(), "{\"user\":\"anna\",\"password\":\"Pack-Secret-3301\"}".into())], logs: vec![older.clone(), newer.clone()], cleaner, notes: vec![] }
        };
        let options = |anonymise: bool| Options { days: 3, anonymise };
        // As they are: every file, the secret gone, the names left.
        let mut zip = vec![];
        let (names, size) = pack(&mut zip, parts(false), "anna", options(false), AT_MOST).unwrap();
        let files = unzip(&zip);
        assert_eq!((size as usize, names.len()), (zip.len(), files.len()));
        assert_eq!(names, ["manifest.txt", "system.json", "logs/openxclient-20261208-235959000.log", "logs/openxclient.log", "logs/client.log", "errors.txt"]);
        assert_eq!(files["logs/openxclient-20261208-235959000.log"], old);
        assert_eq!(files["logs/openxclient.log"], new.replace("Pack-Secret-3301", "***"));
        assert_eq!(files["system.json"], "{\"user\":\"anna\",\"password\":\"***\"}");
        assert_eq!(files["logs/client.log"].lines().count(), 1);
        assert!(files["logs/client.log"].contains("kind=decoder user=anna"));
        assert!(files["errors.txt"].contains("3 kinds") && files["errors.txt"].contains("     2 x  ERROR milestone  first 2026-12-10T10:00:01.000+01:00  last 2026-12-10T10:00:02.000+01:00\n          POST basicUsers status=500 ms=N as=anna said=\"failed for *** at vms.corp.example\""), "{}", files["errors.txt"]);
        // Anonymised: the same stand-in in every file, also for who is named only by a line of the log.
        let mut zip = vec![];
        pack(&mut zip, parts(true), "anna", options(true), AT_MOST).unwrap();
        let files = unzip(&zip);
        for (name, text) in &files {
            assert!(!text.contains("anna") && !text.contains("203.0.113.12") && !text.contains("vms.corp") && !text.contains("Old-Operator") && !text.contains("Pack-Secret"), "{name}: {text}");
        }
        assert_eq!(files["system.json"], "{\"user\":\"user-1\",\"password\":\"***\"}");
        assert!(files["logs/openxclient-20261208-235959000.log"].contains("user=user-1 admin=false peer=ip-") && files["logs/openxclient.log"].contains("as=user-1 said=\"failed for *** at host-1\"") && files["logs/openxclient.log"].contains("user=user-2 admin=false"), "{}", files["logs/openxclient.log"]);
        assert!(files["logs/client.log"].contains("user=user-1") && files["logs/client.log"].contains("agent=\"Chrome/131.0.0.0\"") && files["manifest.txt"].contains("By: user-1"), "{}", files["manifest.txt"]);
        let ip = |text: &str| text.split("peer=").nth(1).and_then(|rest| rest.split([' ', '\n']).next()).unwrap_or("").to_string();
        assert_eq!(ip(&files["logs/openxclient-20261208-235959000.log"]), ip(&files["logs/client.log"]), "one address, one stand-in");
        // Too much: the oldest go first, of the file at the edge its older lines, and the manifest says so.
        let mut zip = vec![];
        let room = "{\"user\":\"anna\",\"password\":\"Pack-Secret-3301\"}".len() as u64 + new.len() as u64 - 200;
        pack(&mut zip, parts(false), "anna", options(false), room).unwrap();
        let files = unzip(&zip);
        assert!(!files.contains_key("logs/openxclient-20261208-235959000.log"));
        let kept = &files["logs/openxclient.log"];
        assert!(kept.len() < new.len() && kept.starts_with("2026-12-10T") && kept.ends_with("user=Old-Operator admin=false peer=203.0.113.121\n"), "{kept}");
        assert!(files["manifest.txt"].contains("Left out, the oldest first: openxclient.log (its older lines), openxclient-20261208-235959000.log."), "{}", files["manifest.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn activity_says_what_it_is_about_also_when_milestone_no_longer_has_it() {
        let names = |action: &str, detail: &str| named_in(action, detail);
        assert_eq!(names("Live view started", "Old encoder (192.0.2.9) - Camera 3"), ["Old encoder (192.0.2.9) - Camera 3"]);
        assert_eq!(names("Live view ended", "Old encoder (192.0.2.9) - Camera 3: watched for 2 min"), ["Old encoder (192.0.2.9) - Camera 3"]);
        assert_eq!(names("Device changed", "Yard (camera): name: \"a (old)\" -> \"b - Camera 1\", enabled: false -> true"), ["Yard (camera)", "Yard", "a (old)", "b - Camera 1"]);
        assert_eq!(names("Device changed", "Yard: name: \"a b\" -> \"the \"new\" one\""), ["Yard", "a b", "the \"new\" one"]);
        assert_eq!(names("Hardware removed", "Old encoder (192.0.2.9)"), ["Old encoder (192.0.2.9)", "Old encoder"]);
        // A reason is free text with a stand-in of its own, never a name.
        assert_eq!(names("Archive opened", "Gate North; reason: \"Theft: “Anna” saw it\""), ["Gate North"]);
        // Nor are the checksums of an export, however many files it has.
        let sums = vec!["0123456789abcdef".repeat(4); 8].join(", ");
        assert_eq!(names("Export created", &format!("Gate North: MP4, recordings from 2026-12-10T10:00:00+01:00 to 2026-12-10T11:00:00+01:00, 14.2 GB; SHA-256: {sums}; reason: \"Theft\"")), ["Gate North"]);
        let note = "The export stopped at 14.2 GB: the exports of everyone together hold at most 20 GB. ".repeat(6);
        assert_eq!(names("Export created", &format!("Gate North: MP4, recordings from 2026-12-10T10:00:00+01:00 to 2026-12-10T11:00:00+01:00, 14.2 GB; note: {note}; SHA-256: {sums}")), ["Gate North"]);
        assert_eq!(names("Export created", "HQ; note: XProtect format, recordings from 2026-12-10T10:00:00+01:00 to 2026-12-10T10:05:00+01:00, 2.1 MB"), ["HQ; note"]);
        assert_eq!(names("Export created", &format!("HQ; note: XProtect format, recordings from 2026-12-10T10:00:00+01:00 to 2026-12-10T10:05:00+01:00, 2.1 MB; note: {note}")), ["HQ; note"]);
        assert_eq!(names("Export created", "HQ; SHA-256: still images (JPEG), one every 10 s, recordings from 2026-12-10T10:00:00+01:00 to 2026-12-10T10:05:00+01:00, 2.1 MB"), ["HQ; SHA-256"]);
        assert_eq!(names("Added to role", "Anna Keller → 'Night Guards'"), ["Anna Keller", "Night Guards"]);
        assert_eq!(names("Group permissions changed", "Guards: group “North site” (cameras): GENERIC_READ off → on"), ["North site", "Guards"]);
        assert_eq!(names("Archive viewed", "Gate, Yard: recordings from 10.12.2026 10:00:00 to 10:05:00, looked at for 1 min"), ["Gate, Yard", "Gate", "Yard"]);
        assert_eq!(names("Hardware added", "http://192.0.2.9 as root. The outcome is not known"), ["root"]);
        assert_eq!(names("Hardware moved", "Old encoder to REC-2"), ["Old encoder"]);
        assert!(names("Settings", "Connection set to https://vms as service").is_empty() && names("Server report downloaded", "Logs of the last 3 days: 1 MB").is_empty() && names("Signed in", "").is_empty());
        // Why a write was refused is no part of a name.
        let refused = |action: &str, detail: &str| named_in(action, super::super::without_why(detail));
        assert_eq!(refused("Device group removed", "Old yard (camera group) (The group is not empty)"), ["Old yard (camera group)", "Old yard"]);
        assert_eq!(refused("Role deleted", "Night Guards (Milestone did not accept this: the role is in use)"), ["Night Guards"]);
        assert_eq!(refused("Device changed", "Yard: name: \"a b\" -> \"c d\" (The camera no longer exists)"), ["Yard", "a b", "c d"]);
        // Learned like this, a camera that is gone is replaced whole, its address inside included.
        let mut c = Cleaner::new(true);
        names("Live view ended", "Old encoder (192.0.2.9) - Camera 3: watched for 2 min").iter().for_each(|n| c.name("item", n));
        assert_eq!(c.clean("PTZ refused,false,,Old encoder (192.0.2.9) - Camera 3: refused to move"), "PTZ refused,false,,item-1: refused to move");
    }
}
