//! Forums: OpenXClient's own objects under the area Visuals. Here are the seven tables (`impl Store`), the text of a
//! post as strict types (never HTML) and the hub of the live sockets. Who may read and write what is decided in
//! `api\forums.rs`. A user is a SID in capitals; role ids and linked things are in small letters. Times are ms
//! since 1970. Every write takes one transaction, and its caller holds `Store::editing`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::types::Value as Sql;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::store::{wrote, Store};

pub const THREADS_A_PAGE: usize = 50;
pub const POSTS_A_PAGE: i64 = 50;
pub const NOTES_KEPT: i64 = 200;
const NOTES_FOR_MS: i64 = 90 * DAY_MS;
const UNUSED_PICTURE_MS: i64 = DAY_MS;
pub const DAY_MS: i64 = 86_400_000;
const PINNED_AT_MOST: usize = 200;
const TODOS_AT_MOST: usize = 100;
const ABOUT_AT_MOST: usize = 20;

/// The threads of the forum `?1` whose time is over at `now` with `keep` days, a condition on `forum_threads`: what the
/// tidy removes, and what is counted before a shorter `keep` is saved.
fn past_keeping(keep: u32, now: i64) -> String {
    let before = now - i64::from(keep) * DAY_MS;
    format!("forum = ?1 AND latest < {before} AND NOT (pinned = 1 AND (until IS NULL OR until > {now}))")
}

pub const CHARS_AT_MOST: usize = 20_000;
const BLOCKS_AT_MOST: usize = 400;
const ITEMS_AT_MOST: usize = 1000;
const RUNS_AT_MOST: usize = 5000;
const LINKS_AT_MOST: usize = 100;
const PICTURES_A_POST: usize = 20;
const LINK_NAME_AT_MOST: usize = 500;
const COLOURS: [&str; 4] = ["red", "orange", "green", "blue"];
/// The kinds of thing a text may link to, as `find.rs` names them.
pub const KINDS: [&str; 15] = ["camera", "hardware", "recorder", "microphone", "speaker", "input", "output", "metadata", "user", "role", "usergroup", "dashboard", "alarmview", "map", "xrule"];

pub const NOT_A_TEXT: &str = "This is not a text a forum takes.";

/// What a reader is told of a thing they may not open.
pub fn kind_word(kind: &str) -> &'static str {
    match kind {
        "camera" => "Camera",
        "hardware" => "Hardware",
        "recorder" => "Recording server",
        "microphone" => "Microphone",
        "speaker" => "Speaker",
        "input" => "Input",
        "output" => "Output",
        "metadata" => "Metadata device",
        "user" => "User",
        "role" => "Role",
        "usergroup" => "User group",
        "dashboard" => "Dashboard",
        "alarmview" => "Alarm view",
        "map" => "Map",
        "xrule" => "XRule",
        _ => "Thing",
    }
}

// ---------- what is kept

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tag {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Forum {
    pub id: Uuid,
    pub name: String,
    pub group: String,
    pub read: Vec<String>,
    pub write: Vec<String>,
    pub tags: Vec<Tag>,
    /// Days a thread is kept after its last post; 0 is for good.
    pub keep: u32,
    pub modified: i64,
}

#[derive(Clone, Debug)]
pub struct Thread {
    pub id: i64,
    pub forum: Uuid,
    pub title: String,
    pub tags: Vec<String>,
    pub author: String,
    pub name: String,
    pub created: i64,
    pub latest: i64,
    pub latest_post: i64,
    pub latest_by: String,
    pub replies: i64,
    pub pinned: bool,
    pub until: Option<i64>,
    pub closed: bool,
    pub rev: i64,
}

impl Thread {
    /// A pin whose time is over counts as none.
    pub fn pinned_at(&self, now: i64) -> bool {
        self.pinned && self.until.is_none_or(|until| until > now)
    }
}

#[derive(Clone, Debug)]
pub struct Post {
    pub id: i64,
    pub thread: i64,
    pub author: String,
    pub name: String,
    pub created: i64,
    pub edited: Option<i64>,
    pub rev: i64,
    pub ticks: i64,
    pub doc: Vec<Block>,
}

/// A link or a mention of a post, so that "threads about" and open to-dos are found by index.
#[derive(Debug, PartialEq)]
pub struct LinkRow {
    pub kind: String,
    pub thing: String,
    pub call: bool,
    pub block: Option<i64>,
    pub item: Option<i64>,
    pub done: bool,
}

/// What a write of a post brings.
pub struct Written {
    pub author: String,
    pub name: String,
    pub now: i64,
    pub doc: String,
    pub plain: String,
    pub links: Vec<LinkRow>,
    pub pictures: Vec<String>,
}

pub struct Note {
    pub id: i64,
    pub kind: String,
    pub who: String,
    pub time: i64,
    pub read: bool,
    pub thread: i64,
    pub post: i64,
    pub block: Option<i64>,
    pub item: Option<i64>,
    pub forum: Uuid,
    pub title: String,
}

pub struct Todo {
    pub post: Post,
    pub forum: Uuid,
    pub title: String,
    pub block: i64,
    pub item: i64,
}

/// The notes a write made: whose and which, for the socket.
pub type Noted = Vec<(String, i64)>;

/// Which threads of a list are asked for.
pub struct Listed {
    pub forums: Vec<Uuid>,
    pub tag: Option<String>,
    /// Words in small letters.
    pub words: Vec<String>,
    pub before: Option<i64>,
}

/// Which page of a thread's posts.
pub enum Page {
    /// The one that holds the first post above what was seen, else the first.
    Unread(i64),
    At(i64),
    After(i64),
    Before(i64),
}

// ---------- the text of a post

fn no(b: &bool) -> bool {
    !*b
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "no")]
    pub call: bool,
    /// The number of a link the reader may not open: sent back, the stored link takes its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<usize>,
    // What the service says of a link for one reader; sent back by the page, never stored.
    #[serde(default, skip_serializing_if = "no")]
    pub gone: bool,
    #[serde(default, skip_serializing_if = "no")]
    pub live: bool,
    #[serde(default, skip_serializing_if = "no")]
    pub me: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub s: String,
    #[serde(default, skip_serializing_if = "no")]
    pub b: bool,
    #[serde(default, skip_serializing_if = "no")]
    pub i: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub c: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<Entity>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub r: Vec<Run>,
    #[serde(default)]
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum Block {
    P { r: Vec<Run> },
    H { r: Vec<Run> },
    Quote { r: Vec<Run> },
    Ul { i: Vec<Vec<Run>> },
    Ol { i: Vec<Vec<Run>> },
    Todo { i: Vec<Item> },
    Img { id: String },
}

/// Every run in the order of the text, with the block and, in a to-do, the item it stands in.
pub fn each_run(doc: &mut [Block], mut f: impl FnMut(&mut Run, usize, Option<usize>)) {
    for (at, block) in doc.iter_mut().enumerate() {
        match block {
            Block::P { r } | Block::H { r } | Block::Quote { r } => r.iter_mut().for_each(|run| f(run, at, None)),
            Block::Ul { i } | Block::Ol { i } => i.iter_mut().flatten().for_each(|run| f(run, at, None)),
            Block::Todo { i } => i.iter_mut().enumerate().for_each(|(n, item)| item.r.iter_mut().for_each(|run| f(run, at, Some(n)))),
            Block::Img { .. } => {}
        }
    }
}

fn runs(doc: &[Block]) -> Vec<(&Run, usize, Option<usize>)> {
    let mut all = vec![];
    for (at, block) in doc.iter().enumerate() {
        match block {
            Block::P { r } | Block::H { r } | Block::Quote { r } => all.extend(r.iter().map(|run| (run, at, None))),
            Block::Ul { i } | Block::Ol { i } => all.extend(i.iter().flatten().map(|run| (run, at, None))),
            Block::Todo { i } => all.extend(i.iter().enumerate().flat_map(|(n, item)| item.r.iter().map(move |run| (run, at, Some(n))))),
            Block::Img { .. } => {}
        }
    }
    all
}

/// The links of a text that are no mentions, in order: `keep:n` counts these.
fn links(doc: &[Block]) -> Vec<Run> {
    runs(doc).into_iter().filter(|(r, _, _)| r.e.as_ref().is_some_and(|e| !e.call)).map(|(r, _, _)| r.clone()).collect()
}

/// A text the page sent, checked against what is known and the limits; `keep:n` links are put back from `before`,
/// the stored text of the same post. The error is a sentence.
pub fn parse(sent: Value, before: &[Block]) -> Result<Vec<Block>, String> {
    let mut doc: Vec<Block> = serde_json::from_value(sent).map_err(|_| NOT_A_TEXT.to_string())?;
    if doc.len() > BLOCKS_AT_MOST {
        return Err(format!("A post has at most {BLOCKS_AT_MOST} paragraphs."));
    }
    let (mut items, mut pictures) = (0, 0);
    for block in &mut doc {
        match block {
            Block::Ul { i } | Block::Ol { i } => items += i.len(),
            Block::Todo { i } => items += i.len(),
            Block::Img { id } => {
                pictures += 1;
                *id = Uuid::parse_str(id).map_err(|_| NOT_A_TEXT.to_string())?.to_string();
            }
            _ => {}
        }
    }
    if items > ITEMS_AT_MOST {
        return Err(format!("A post has at most {ITEMS_AT_MOST} entries in its lists."));
    }
    if pictures > PICTURES_A_POST {
        return Err(format!("A post has at most {PICTURES_A_POST} pictures."));
    }
    let stored = links(before);
    let (mut count, mut chars, mut linked, mut said) = (0, 0, 0, pictures > 0);
    let mut wrong: Option<String> = None;
    each_run(&mut doc, |run, _, _| {
        count += 1;
        if let Some(n) = run.e.as_ref().and_then(|e| e.keep) {
            match stored.get(n).filter(|old| old.e.as_ref().map(|e| &e.kind) == run.e.as_ref().map(|e| &e.kind)) {
                Some(old) => *run = old.clone(),
                None => wrong = Some("A link of this text is not known. Open the post again.".into()),
            }
        }
        chars += run.s.chars().count();
        said |= !run.s.trim().is_empty();
        if run.s.chars().any(|c| c.is_control() && c != '\n' && c != '\t') || run.c.as_deref().is_some_and(|c| !COLOURS.contains(&c)) {
            wrong = Some(NOT_A_TEXT.into());
        }
        let Some(e) = run.e.as_mut() else { return };
        linked += 1;
        (e.keep, e.gone, e.live, e.me) = (None, false, false, false);
        let known = if e.call { e.kind == "user" || e.kind == "role" } else { KINDS.contains(&e.kind.as_str()) };
        let id = e.id.as_deref().unwrap_or("");
        if !known || id.is_empty() || id.len() > 100 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') || run.s.chars().count() > LINK_NAME_AT_MOST {
            wrong = Some(NOT_A_TEXT.into());
            return;
        }
        // A user who is called is a SID in capitals, as everywhere inside; all else in small letters.
        e.id = e.id.as_ref().map(|id| if e.call && e.kind == "user" { id.to_uppercase() } else { id.to_lowercase() });
    });
    if let Some(wrong) = wrong {
        return Err(wrong);
    }
    if chars > CHARS_AT_MOST {
        return Err(format!("A post has at most {CHARS_AT_MOST} characters."));
    }
    if count > RUNS_AT_MOST {
        return Err("A post has fewer changes of style than this. Make it simpler.".into());
    }
    if linked > LINKS_AT_MOST {
        return Err(format!("A post has at most {LINKS_AT_MOST} links."));
    }
    if !said {
        return Err("Write something first.".into());
    }
    Ok(doc)
}

/// The words a search looks in, in small letters. Names of links are left out: they could tell what a reader may
/// not see.
pub fn plain(doc: &[Block]) -> String {
    let mut out = String::new();
    let mut last: Option<(usize, Option<usize>)> = None;
    for (run, block, item) in runs(doc) {
        if last.is_some_and(|l| l != (block, item)) {
            out.push(' ');
        }
        last = Some((block, item));
        match &run.e {
            Some(e) if !e.call => out.push(' '),
            _ => out.push_str(&run.s),
        }
    }
    out.to_lowercase()
}

fn words_of<'a>(all: impl Iterator<Item = &'a Run>) -> String {
    all.map(|r| if r.e.as_ref().is_some_and(|e| e.call) { format!("@{}", r.s) } else { r.s.clone() }).collect()
}

/// The beginning of a text whose links already say what this reader may know.
pub fn excerpt(doc: &[Block]) -> String {
    let mut parts: Vec<String> = vec![];
    let mut last = None;
    for (run, block, item) in runs(doc) {
        if last != Some((block, item)) {
            parts.push(String::new());
            last = Some((block, item));
        }
        if let Some(part) = parts.last_mut() {
            part.push_str(&words_of(std::iter::once(run)));
        }
    }
    crate::models::cut(parts.join(" ").trim(), 199)
}

/// The words of one entry of a to-do list.
pub fn item_text(doc: &[Block], block: i64, item: i64) -> String {
    let found = usize::try_from(block).ok().and_then(|b| doc.get(b)).and_then(|b| match b {
        Block::Todo { i } => usize::try_from(item).ok().and_then(|n| i.get(n)),
        _ => None,
    });
    found.map(|item| crate::models::cut(words_of(item.r.iter()).trim(), 199)).unwrap_or_default()
}

/// Ticks one entry. None: there is no such entry. Else whether it changed.
pub fn tick(doc: &mut [Block], block: usize, item: usize, done: bool) -> Option<bool> {
    let Some(Block::Todo { i }) = doc.get_mut(block) else { return None };
    let entry = i.get_mut(item)?;
    Some(std::mem::replace(&mut entry.done, done) != done)
}

pub fn pictures(doc: &[Block]) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for block in doc {
        if let Block::Img { id } = block {
            if !all.contains(id) {
                all.push(id.clone());
            }
        }
    }
    all
}

/// The mentions of the line above a to-do list; empty lines between are passed over.
fn called_above(doc: &[Block], list: usize) -> Vec<(String, String)> {
    let line = doc.iter().take(list).rev().find_map(|b| match b {
        Block::P { r } | Block::H { r } | Block::Quote { r } if r.iter().all(|run| run.e.is_none() && run.s.trim().is_empty()) => None,
        Block::P { r } | Block::H { r } => Some(r.as_slice()),
        _ => Some(&[][..]),
    });
    line.unwrap_or_default().iter().filter_map(|run| run.e.as_ref().filter(|e| e.call).and_then(|e| Some((e.kind.clone(), e.id.clone()?)))).collect()
}

/// What a text links to and whom it mentions. An entry of a to-do list that mentions nobody is for those the line above
/// the list mentions.
pub fn link_rows(doc: &[Block]) -> Vec<LinkRow> {
    let number = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let mut all: Vec<LinkRow> = vec![];
    for (run, block, item) in runs(doc) {
        let Some((e, id)) = run.e.as_ref().and_then(|e| Some((e, e.id.clone()?))) else { continue };
        let done = item.is_some_and(|n| matches!(doc.get(block), Some(Block::Todo { i }) if i.get(n).is_some_and(|i| i.done)));
        let row = LinkRow { kind: e.kind.clone(), thing: id, call: e.call, block: item.map(|_| number(block)), item: item.map(number), done };
        if !all.contains(&row) {
            all.push(row);
        }
    }
    for (block, list) in doc.iter().enumerate() {
        let Block::Todo { i } = list else { continue };
        let above = called_above(doc, block);
        for (n, item) in i.iter().enumerate().filter(|(_, item)| !item.r.iter().any(|run| run.e.as_ref().is_some_and(|e| e.call))) {
            all.extend(above.iter().map(|(kind, thing)| LinkRow { kind: kind.clone(), thing: thing.clone(), call: true, block: Some(number(block)), item: Some(number(n)), done: item.done }));
        }
    }
    all
}

// ---------- the store

/// The tables, made with the others (`Store::open`).
pub const TABLES_SQL: &str = "
    CREATE TABLE IF NOT EXISTS forums(id TEXT PRIMARY KEY, json TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS forum_threads(id INTEGER PRIMARY KEY AUTOINCREMENT, forum TEXT NOT NULL, title TEXT NOT NULL, low TEXT NOT NULL, tags TEXT NOT NULL, author TEXT NOT NULL, name TEXT NOT NULL, created INTEGER NOT NULL, latest INTEGER NOT NULL, latest_post INTEGER NOT NULL, latest_by TEXT NOT NULL, replies INTEGER NOT NULL, pinned INTEGER NOT NULL, until INTEGER, closed INTEGER NOT NULL, rev INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS forum_posts(id INTEGER PRIMARY KEY AUTOINCREMENT, thread INTEGER NOT NULL, author TEXT NOT NULL, name TEXT NOT NULL, created INTEGER NOT NULL, edited INTEGER, rev INTEGER NOT NULL, ticks INTEGER NOT NULL, doc TEXT NOT NULL, plain TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS forum_pictures(id TEXT PRIMARY KEY, post INTEGER, owner TEXT NOT NULL, mime TEXT NOT NULL, data BLOB NOT NULL, created INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS forum_links(post INTEGER NOT NULL, thread INTEGER NOT NULL, kind TEXT NOT NULL, thing TEXT NOT NULL, call INTEGER NOT NULL, block INTEGER, item INTEGER, done INTEGER NOT NULL);
    CREATE TABLE IF NOT EXISTS forum_seen(user TEXT NOT NULL, thread INTEGER NOT NULL, post INTEGER NOT NULL, follow INTEGER, PRIMARY KEY(user, thread));
    CREATE TABLE IF NOT EXISTS forum_notes(id INTEGER PRIMARY KEY AUTOINCREMENT, user TEXT NOT NULL, kind TEXT NOT NULL, who TEXT NOT NULL, thread INTEGER NOT NULL, post INTEGER NOT NULL, block INTEGER, item INTEGER, time INTEGER NOT NULL, read INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS forum_threads_by ON forum_threads(forum, latest_post);
    CREATE INDEX IF NOT EXISTS forum_posts_by ON forum_posts(thread, id);
    CREATE INDEX IF NOT EXISTS forum_pictures_by ON forum_pictures(post);
    CREATE INDEX IF NOT EXISTS forum_links_post ON forum_links(post);
    CREATE INDEX IF NOT EXISTS forum_links_thing ON forum_links(call, kind, thing);
    CREATE INDEX IF NOT EXISTS forum_notes_by ON forum_notes(user, id);
    CREATE INDEX IF NOT EXISTS forum_links_of ON forum_links(thread);
    CREATE INDEX IF NOT EXISTS forum_seen_of ON forum_seen(thread);
    CREATE INDEX IF NOT EXISTS forum_notes_of ON forum_notes(thread);";

const THREAD: &str = "t.id, t.forum, t.title, t.tags, t.author, t.name, t.created, t.latest, t.latest_post, t.latest_by, t.replies, t.pinned, t.until, t.closed, t.rev";
const POST: &str = "p.id, p.thread, p.author, p.name, p.created, p.edited, p.rev, p.ticks, p.doc";

fn uuid_at(r: &Row, at: usize) -> rusqlite::Result<Uuid> {
    Ok(Uuid::parse_str(&r.get::<_, String>(at)?).unwrap_or_default())
}

fn thread_of(r: &Row) -> rusqlite::Result<Thread> {
    Ok(Thread {
        id: r.get(0)?,
        forum: uuid_at(r, 1)?,
        title: r.get(2)?,
        tags: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
        author: r.get(4)?,
        name: r.get(5)?,
        created: r.get(6)?,
        latest: r.get(7)?,
        latest_post: r.get(8)?,
        latest_by: r.get(9)?,
        replies: r.get(10)?,
        pinned: r.get(11)?,
        until: r.get(12)?,
        closed: r.get(13)?,
        rev: r.get(14)?,
    })
}

fn post_of(r: &Row) -> rusqlite::Result<Post> {
    Ok(Post { id: r.get(0)?, thread: r.get(1)?, author: r.get(2)?, name: r.get(3)?, created: r.get(4)?, edited: r.get(5)?, rev: r.get(6)?, ticks: r.get(7)?, doc: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default() })
}

/// The rows of a reading; one the database does not give is empty and said in the log.
fn rows<T>(db: &Connection, sql: &str, with: impl rusqlite::Params, each: impl FnMut(&Row) -> rusqlite::Result<T>) -> Vec<T> {
    let read = db.prepare(sql).and_then(|mut q| {
        let all = q.query_map(with, each)?.collect::<rusqlite::Result<Vec<T>>>();
        all
    });
    read.unwrap_or_else(|e| {
        crate::log::trouble("forums", "read", &format!("the forums could not be read {}", crate::log::kv("said", &e.to_string())));
        vec![]
    })
}

/// "?,?,?" for a list of `n`.
fn places(n: usize) -> String {
    vec!["?"; n].join(",")
}

fn texts(of: &[Uuid]) -> impl Iterator<Item = Sql> + '_ {
    of.iter().map(|id| Sql::Text(id.to_string()))
}

fn like(word: &str) -> String {
    format!("%{}%", word.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
}

/// Everything of the threads `which` picks (a condition on `forum_threads` with one parameter).
fn drop_threads(db: &Connection, which: &str, with: &Sql) -> rusqlite::Result<usize> {
    let threads = format!("SELECT id FROM forum_threads WHERE {which}");
    db.execute(&format!("DELETE FROM forum_pictures WHERE post IN (SELECT id FROM forum_posts WHERE thread IN ({threads}))"), [with])?;
    for table in ["forum_links", "forum_posts", "forum_seen", "forum_notes"] {
        db.execute(&format!("DELETE FROM {table} WHERE thread IN ({threads})"), [with])?;
    }
    db.execute(&format!("DELETE FROM forum_threads WHERE {which}"), [with])
}

fn put_links(db: &Connection, post: i64, thread: i64, links: &[LinkRow]) -> rusqlite::Result<()> {
    for l in links {
        db.execute("INSERT INTO forum_links(post, thread, kind, thing, call, block, item, done) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)", params![post, thread, l.kind, l.thing, l.call, l.block, l.item, l.done])?;
    }
    Ok(())
}

fn put_post(db: &Connection, thread: i64, w: &Written) -> rusqlite::Result<i64> {
    db.execute("INSERT INTO forum_posts(thread, author, name, created, rev, ticks, doc, plain) VALUES(?1, ?2, ?3, ?4, 1, 0, ?5, ?6)", params![thread, w.author, w.name, w.now, w.doc, w.plain])?;
    let post = db.last_insert_rowid();
    put_links(db, post, thread, &w.links)?;
    for picture in &w.pictures {
        db.execute("UPDATE forum_pictures SET post = ?2 WHERE id = ?1 AND post IS NULL", params![picture, post])?;
    }
    Ok(post)
}

/// The writer follows, unless they switched it off for this thread, and has seen their own post.
fn follows(db: &Connection, user: &str, thread: i64, post: i64) -> rusqlite::Result<()> {
    db.execute("INSERT INTO forum_seen(user, thread, post, follow) VALUES(?1, ?2, ?3, 1) ON CONFLICT(user, thread) DO UPDATE SET post = MAX(post, excluded.post), follow = COALESCE(follow, 1)", params![user, thread, post]).map(|_| ())
}

/// A note for each user; answers the id of each, for the socket.
fn put_notes(db: &Connection, to: &[(String, &'static str)], who: &str, (thread, post): (i64, i64), entry: Option<(i64, i64)>, now: i64) -> rusqlite::Result<Noted> {
    let mut made = vec![];
    for (user, kind) in to {
        db.execute("INSERT INTO forum_notes(user, kind, who, thread, post, block, item, time, read) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)", params![user, kind, who, thread, post, entry.map(|e| e.0), entry.map(|e| e.1), now])?;
        made.push((user.clone(), db.last_insert_rowid()));
    }
    Ok(made)
}

impl Store {
    /// One write of several tables, all of it or nothing.
    fn forum_write<T>(&self, what: &str, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let db = self.db();
        let done = (|| -> rusqlite::Result<T> {
            let tx = db.unchecked_transaction()?;
            let out = work(&tx)?;
            tx.commit()?;
            Ok(out)
        })();
        done.map_err(|e| wrote(what, Err(e)).err().unwrap_or_default())
    }

    pub fn forums(&self) -> Vec<Forum> {
        let mut all: Vec<Forum> = self.read("forums");
        all.sort_by_key(|f| (f.group.to_lowercase(), f.name.to_lowercase()));
        all
    }

    pub fn forum(&self, id: Uuid) -> Option<Forum> {
        self.forums().into_iter().find(|f| f.id == id)
    }

    pub fn try_save_forum(&self, f: &mut Forum) -> Result<(), String> {
        // Never the same as before, or a save over another one in the same millisecond would be taken.
        f.modified = chrono::Utc::now().timestamp_millis().max(f.modified + 1);
        self.upsert("forums", "the forum", f.id, f)
    }

    pub fn try_delete_forum(&self, id: Uuid) -> Result<(), String> {
        let id = id.to_string();
        self.forum_write("the removal of the forum", |db| {
            drop_threads(db, "forum = ?1", &Sql::Text(id.clone()))?;
            db.execute("DELETE FROM forums WHERE id = ?1", params![id]).map(|_| ())
        })
    }

    /// How many threads and posts a forum has.
    pub fn forum_counts(&self, id: Uuid) -> (i64, i64) {
        let db = self.db();
        let one = |sql: &str| db.query_row(sql, params![id.to_string()], |r| r.get::<_, i64>(0)).unwrap_or(0);
        (one("SELECT count(*) FROM forum_threads WHERE forum = ?1"), one("SELECT count(*) FROM forum_posts WHERE thread IN (SELECT id FROM forum_threads WHERE forum = ?1)"))
    }

    pub fn forum_thread(&self, id: i64) -> Option<Thread> {
        rows(&self.db(), &format!("SELECT {THREAD} FROM forum_threads t WHERE t.id = ?1"), params![id], thread_of).pop()
    }

    /// The pinned threads (on the first page without a search), the rest latest first, and whether there are more.
    /// A search reads every post: through the connection of the long readings.
    pub fn forum_threads(&self, ask: &Listed, now: i64) -> (Vec<Thread>, Vec<Thread>, bool) {
        if ask.forums.is_empty() {
            return (vec![], vec![], false);
        }
        let db = if ask.words.is_empty() { self.db() } else { self.long() };
        let mut base = format!("SELECT {THREAD} FROM forum_threads t WHERE t.forum IN ({})", places(ask.forums.len()));
        let mut with: Vec<Sql> = texts(&ask.forums).collect();
        if let Some(tag) = &ask.tag {
            base.push_str(" AND EXISTS(SELECT 1 FROM json_each(t.tags) WHERE value = ?)");
            with.push(Sql::Text(tag.clone()));
        }
        for word in &ask.words {
            base.push_str(" AND (t.low LIKE ? ESCAPE '\\' OR EXISTS(SELECT 1 FROM forum_posts p WHERE p.thread = t.id AND p.plain LIKE ? ESCAPE '\\'))");
            with.extend([Sql::Text(like(word)), Sql::Text(like(word))]);
        }
        const PINNED: &str = "(t.pinned = 1 AND (t.until IS NULL OR t.until > ?))";
        let pinned = if ask.words.is_empty() && ask.before.is_none() {
            let mut all = with.clone();
            all.push(Sql::Integer(now));
            rows(&db, &format!("{base} AND {PINNED} ORDER BY t.latest_post DESC LIMIT {PINNED_AT_MOST}"), params_from_iter(all), thread_of)
        } else {
            vec![]
        };
        if ask.words.is_empty() {
            base.push_str(&format!(" AND NOT {PINNED}"));
            with.push(Sql::Integer(now));
        }
        if let Some(before) = ask.before {
            base.push_str(" AND t.latest_post < ?");
            with.push(Sql::Integer(before));
        }
        let mut items = rows(&db, &format!("{base} ORDER BY t.latest_post DESC LIMIT {}", THREADS_A_PAGE + 1), params_from_iter(with), thread_of);
        let more = items.len() > THREADS_A_PAGE;
        items.truncate(THREADS_A_PAGE);
        (pinned, items, more)
    }

    pub fn forum_post(&self, id: i64) -> Option<Post> {
        rows(&self.db(), &format!("SELECT {POST} FROM forum_posts p WHERE p.id = ?1"), params![id], post_of).pop()
    }

    /// One page of a thread, oldest first, with whether there are earlier and later posts, and the id of the first.
    pub fn forum_page(&self, thread: i64, page: Page) -> (Vec<Post>, bool, bool, i64) {
        let db = self.db();
        let number = |sql: &str, at: i64| db.query_row(sql, params![thread, at], |r| r.get::<_, Option<i64>>(0)).ok().flatten().unwrap_or(0);
        let first = number("SELECT MIN(id) FROM forum_posts WHERE thread = ?1 AND ?2 = 0", 0);
        let posts = |tail: &str, with: i64| rows(&db, &format!("SELECT {POST} FROM forum_posts p WHERE p.thread = ?1 {tail}"), params![thread, with], post_of);
        let size = POSTS_A_PAGE as usize;
        let from = |target: i64| {
            // A post that is gone from the end still gives the last page, not the empty one after it.
            let last = number("SELECT count(*) - 1 FROM forum_posts WHERE thread = ?1 AND ?2 = 0", 0).max(0);
            let offset = number("SELECT count(*) FROM forum_posts WHERE thread = ?1 AND id < ?2", target).min(last) / POSTS_A_PAGE * POSTS_A_PAGE;
            let mut all = posts(&format!("ORDER BY p.id LIMIT {} OFFSET ?2", size + 1), offset);
            let later = all.len() > size;
            all.truncate(size);
            (all, offset > 0, later, first)
        };
        match page {
            Page::Unread(seen) => from(number("SELECT MIN(id) FROM forum_posts WHERE thread = ?1 AND id > ?2", seen)),
            Page::At(at) => from(at),
            Page::After(at) => {
                let mut all = posts(&format!("AND p.id > ?2 ORDER BY p.id LIMIT {}", size + 1), at);
                let later = all.len() > size;
                all.truncate(size);
                (all, number("SELECT count(*) FROM forum_posts WHERE thread = ?1 AND id <= ?2", at) > 0, later, first)
            }
            Page::Before(at) => {
                let mut all = posts(&format!("AND p.id < ?2 ORDER BY p.id DESC LIMIT {}", size + 1), at);
                let earlier = all.len() > size;
                all.truncate(size);
                all.reverse();
                (all, earlier, number("SELECT count(*) FROM forum_posts WHERE thread = ?1 AND id >= ?2", at) > 0, first)
            }
        }
    }

    pub fn forum_first_post(&self, thread: i64) -> i64 {
        self.db().query_row("SELECT MIN(id) FROM forum_posts WHERE thread = ?1", params![thread], |r| r.get::<_, Option<i64>>(0)).ok().flatten().unwrap_or(0)
    }

    /// A new thread with its first post; answers both ids and the notes made.
    pub fn forum_start(&self, forum: Uuid, title: &str, tags: &[String], w: &Written, to: &[(String, &'static str)]) -> Result<(i64, i64, Noted), String> {
        let tags = serde_json::to_string(tags).map_err(|e| format!("The service could not write down the thread: {e}"))?;
        self.forum_write("the thread", |db| {
            db.execute("INSERT INTO forum_threads(forum, title, low, tags, author, name, created, latest, latest_post, latest_by, replies, pinned, closed, rev) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, 0, ?6, 0, 0, 0, 1)", params![forum.to_string(), title, title.to_lowercase(), tags, w.author, w.name, w.now])?;
            let thread = db.last_insert_rowid();
            let post = put_post(db, thread, w)?;
            db.execute("UPDATE forum_threads SET latest_post = ?2 WHERE id = ?1", params![thread, post])?;
            follows(db, &w.author, thread, post)?;
            Ok((thread, post, put_notes(db, to, &w.name, (thread, post), None, w.now)?))
        })
    }

    pub fn forum_reply(&self, thread: i64, w: &Written, to: &[(String, &'static str)]) -> Result<(i64, Noted), String> {
        self.forum_write("the post", |db| {
            let post = put_post(db, thread, w)?;
            db.execute("UPDATE forum_threads SET latest = ?2, latest_post = ?3, latest_by = ?4, replies = replies + 1 WHERE id = ?1", params![thread, w.now, post, w.name])?;
            follows(db, &w.author, thread, post)?;
            Ok((post, put_notes(db, to, &w.name, (thread, post), None, w.now)?))
        })
    }

    /// The new text of a post: its links, and its pictures; a picture no longer in it goes.
    pub fn forum_rewrite(&self, post: &Post, w: &Written, to: &[(String, &'static str)]) -> Result<Noted, String> {
        self.forum_write("the post", |db| {
            db.execute("UPDATE forum_posts SET doc = ?2, plain = ?3, edited = ?4, rev = rev + 1 WHERE id = ?1", params![post.id, w.doc, w.plain, w.now])?;
            db.execute("DELETE FROM forum_links WHERE post = ?1", params![post.id])?;
            // Which entry was ticked is said by its place, and the places are new; only the author, who edits, was told.
            db.execute("DELETE FROM forum_notes WHERE post = ?1 AND kind = 'tick'", params![post.id])?;
            put_links(db, post.id, post.thread, &w.links)?;
            let mut with: Vec<Sql> = vec![Sql::Integer(post.id)];
            with.extend(w.pictures.iter().map(|p| Sql::Text(p.clone())));
            db.execute(&format!("DELETE FROM forum_pictures WHERE post = ? AND id NOT IN ({})", places(w.pictures.len())), params_from_iter(with))?;
            for picture in &w.pictures {
                db.execute("UPDATE forum_pictures SET post = ?2 WHERE id = ?1 AND post IS NULL", params![picture, post.id])?;
            }
            put_notes(db, to, &w.name, (post.thread, post.id), None, w.now)
        })
    }

    pub fn forum_delete_post(&self, post: &Post) -> Result<(), String> {
        self.forum_write("the removal of the post", |db| {
            for table in ["forum_links", "forum_pictures", "forum_notes"] {
                db.execute(&format!("DELETE FROM {table} WHERE post = ?1"), params![post.id])?;
            }
            db.execute("DELETE FROM forum_posts WHERE id = ?1", params![post.id])?;
            db.execute(
                "UPDATE forum_threads SET (latest, latest_post, latest_by) = (SELECT created, id, name FROM forum_posts WHERE thread = ?1 ORDER BY id DESC LIMIT 1), replies = (SELECT count(*) - 1 FROM forum_posts WHERE thread = ?1) WHERE id = ?1",
                params![post.thread],
            )
            .map(|_| ())
        })
    }

    pub fn forum_delete_thread(&self, id: i64) -> Result<(), String> {
        self.forum_write("the removal of the thread", |db| drop_threads(db, "id = ?1", &Sql::Integer(id)).map(|_| ()))
    }

    /// What a change of a thread's head writes.
    pub fn forum_save_thread(&self, t: &Thread) -> Result<(), String> {
        let tags = serde_json::to_string(&t.tags).map_err(|e| format!("The service could not write down the thread: {e}"))?;
        self.forum_write("the thread", |db| {
            db.execute("UPDATE forum_threads SET forum = ?2, title = ?3, low = ?4, tags = ?5, pinned = ?6, until = ?7, closed = ?8, rev = ?9 WHERE id = ?1", params![t.id, t.forum.to_string(), t.title, t.title.to_lowercase(), tags, t.pinned, t.until, t.closed, t.rev]).map(|_| ())
        })
    }

    /// The text of a post with one entry ticked, and the note to its author.
    pub fn forum_tick(&self, post: &Post, doc: &str, (block, item, done): (i64, i64, bool), who: &str, to: &[(String, &'static str)], now: i64) -> Result<Noted, String> {
        self.forum_write("the tick", |db| {
            db.execute("UPDATE forum_posts SET doc = ?2, ticks = ticks + 1 WHERE id = ?1", params![post.id, doc])?;
            db.execute("UPDATE forum_links SET done = ?4 WHERE post = ?1 AND block = ?2 AND item = ?3", params![post.id, block, item, done])?;
            // One unread note an entry: a tick switched to and fro would push all else out of the list.
            for (user, _) in to {
                db.execute("DELETE FROM forum_notes WHERE user = ?1 AND kind = 'tick' AND post = ?2 AND block = ?3 AND item = ?4 AND read = 0", params![user, post.id, block, item])?;
            }
            put_notes(db, to, who, (post.thread, post.id), Some((block, item)), now)
        })
    }

    // ---------- what each has seen

    /// The newest post at this user's first look at the forums: all up to it counts as seen.
    pub fn forum_baseline(&self, user: &str) -> i64 {
        let db = self.db();
        if let Err(e) = wrote("the first look at the forums", db.execute("INSERT OR IGNORE INTO forum_seen(user, thread, post) SELECT ?1, 0, COALESCE(MAX(id), 0) FROM forum_posts", params![user])) {
            crate::log::trouble("forums", "baseline", &e);
        }
        db.query_row("SELECT post FROM forum_seen WHERE user = ?1 AND thread = 0", params![user], |r| r.get(0)).optional().ok().flatten().unwrap_or(0)
    }

    /// Of these threads what the user has seen and whether they follow.
    pub fn forum_marks(&self, user: &str, threads: &[i64]) -> HashMap<i64, (i64, bool)> {
        let mut with: Vec<Sql> = vec![Sql::Text(user.to_string())];
        with.extend(threads.iter().map(|t| Sql::Integer(*t)));
        let sql = format!("SELECT thread, post, COALESCE(follow, 0) FROM forum_seen WHERE user = ? AND thread IN ({})", places(threads.len()));
        rows(&self.db(), &sql, params_from_iter(with), |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, bool>(2)?)))).into_iter().collect()
    }

    /// Of these forums those with a thread that has something above what the user has seen. Only the threads above the
    /// baseline are looked at (index `forum_threads_by`).
    pub fn forum_fresh(&self, user: &str, baseline: i64, forums: &[Uuid]) -> HashSet<Uuid> {
        let db = self.db();
        let sql = "SELECT 1 FROM forum_threads t LEFT JOIN forum_seen s ON s.user = ?1 AND s.thread = t.id WHERE t.forum = ?2 AND t.latest_post > ?3 AND t.latest_post > COALESCE(s.post, 0) LIMIT 1";
        forums.iter().copied().filter(|forum| !rows(&db, sql, params![user, forum.to_string(), baseline], |_| Ok(())).is_empty()).collect()
    }

    /// Seen up to `post` of a thread, with the notes about it up to there.
    pub fn forum_seen_thread(&self, user: &str, thread: i64, post: i64) -> Result<(), String> {
        self.forum_write("what was read", |db| {
            db.execute("INSERT INTO forum_seen(user, thread, post) VALUES(?1, ?2, ?3) ON CONFLICT(user, thread) DO UPDATE SET post = MAX(post, excluded.post)", params![user, thread, post])?;
            db.execute("UPDATE forum_notes SET read = 1 WHERE user = ?1 AND thread = ?2 AND post <= ?3", params![user, thread, post]).map(|_| ())
        })
    }

    /// A whole forum seen; none: all of them.
    pub fn forum_seen_all(&self, user: &str, forum: Option<Uuid>) -> Result<(), String> {
        self.forum_write("what was read", |db| match forum {
            Some(forum) => db.execute("INSERT INTO forum_seen(user, thread, post) SELECT ?1, id, latest_post FROM forum_threads WHERE forum = ?2 ON CONFLICT(user, thread) DO UPDATE SET post = MAX(post, excluded.post)", params![user, forum.to_string()]).map(|_| ()),
            None => db.execute("INSERT INTO forum_seen(user, thread, post) SELECT ?1, 0, COALESCE(MAX(id), 0) FROM forum_posts WHERE true ON CONFLICT(user, thread) DO UPDATE SET post = excluded.post", params![user]).map(|_| ()),
        })
    }

    pub fn forum_follow(&self, user: &str, thread: i64, on: bool) -> Result<(), String> {
        self.forum_write("whether the thread is followed", |db| db.execute("INSERT INTO forum_seen(user, thread, post, follow) VALUES(?1, ?2, 0, ?3) ON CONFLICT(user, thread) DO UPDATE SET follow = excluded.follow", params![user, thread, on]).map(|_| ()))
    }

    pub fn forum_followers(&self, thread: i64) -> Vec<String> {
        rows(&self.db(), "SELECT user FROM forum_seen WHERE thread = ?1 AND follow = 1", params![thread], |r| r.get(0))
    }

    // ---------- notes, to-dos, threads about a thing (only of the forums named)

    /// The newest notes of a user, and how many of all of them are not read.
    pub fn forum_notes(&self, user: &str, forums: &[Uuid]) -> (Vec<Note>, i64) {
        let db = self.db();
        let mut with: Vec<Sql> = vec![Sql::Text(user.to_string())];
        with.extend(texts(forums));
        let from = format!("FROM forum_notes n JOIN forum_threads t ON t.id = n.thread WHERE n.user = ? AND t.forum IN ({})", places(forums.len()));
        let unread = db.query_row(&format!("SELECT count(*) {from} AND n.read = 0"), params_from_iter(with.clone()), |r| r.get(0)).unwrap_or(0);
        let sql = format!("SELECT n.id, n.kind, n.who, n.time, n.read, n.thread, n.post, n.block, n.item, t.forum, t.title {from} ORDER BY n.id DESC LIMIT {NOTES_KEPT}");
        let all = rows(&db, &sql, params_from_iter(with), |r| Ok(Note { id: r.get(0)?, kind: r.get(1)?, who: r.get(2)?, time: r.get(3)?, read: r.get(4)?, thread: r.get(5)?, post: r.get(6)?, block: r.get(7)?, item: r.get(8)?, forum: uuid_at(r, 9)?, title: r.get(10)? }));
        (all, unread)
    }

    /// `ids` none: all of them.
    pub fn forum_notes_read(&self, user: &str, ids: Option<&[i64]>) -> Result<(), String> {
        self.forum_write("what was read", |db| {
            let Some(ids) = ids else { return db.execute("UPDATE forum_notes SET read = 1 WHERE user = ?1", params![user]).map(|_| ()) };
            for id in ids {
                db.execute("UPDATE forum_notes SET read = 1 WHERE user = ?1 AND id = ?2", params![user, id])?;
            }
            Ok(())
        })
    }

    /// The open entries of to-do lists that call this user or one of their roles; a closed thread takes no tick.
    pub fn forum_todos(&self, user: &str, roles: &[String], forums: &[Uuid]) -> Vec<Todo> {
        let sql = format!(
            "SELECT {POST}, t.forum, t.title, l.block, l.item FROM forum_links l JOIN forum_posts p ON p.id = l.post JOIN forum_threads t ON t.id = l.thread WHERE t.closed = 0 AND l.call = 1 AND l.done = 0 AND l.block IS NOT NULL AND ((l.kind = 'user' AND l.thing = ?) OR (l.kind = 'role' AND l.thing IN ({}))) AND t.forum IN ({}) GROUP BY l.post, l.block, l.item ORDER BY l.post DESC, l.block, l.item LIMIT {TODOS_AT_MOST}",
            places(roles.len()),
            places(forums.len())
        );
        let mut with: Vec<Sql> = vec![Sql::Text(user.to_string())];
        with.extend(roles.iter().map(|r| Sql::Text(r.clone())));
        with.extend(texts(forums));
        rows(&self.db(), &sql, params_from_iter(with), |r| Ok(Todo { post: post_of(r)?, forum: uuid_at(r, 9)?, title: r.get(10)?, block: r.get(11)?, item: r.get(12)? }))
    }

    pub fn forum_about(&self, kind: &str, thing: &str, forums: &[Uuid]) -> Vec<Thread> {
        let sql = format!("SELECT {THREAD} FROM forum_threads t WHERE t.id IN (SELECT thread FROM forum_links WHERE call = 0 AND kind = ? AND thing = ?) AND t.forum IN ({}) ORDER BY t.latest_post DESC LIMIT {ABOUT_AT_MOST}", places(forums.len()));
        let mut with: Vec<Sql> = vec![Sql::Text(kind.to_string()), Sql::Text(thing.to_string())];
        with.extend(texts(forums));
        rows(&self.db(), &sql, params_from_iter(with), thread_of)
    }

    // ---------- pictures

    pub fn forum_picture_bytes(&self) -> i64 {
        self.db().query_row("SELECT coalesce(sum(length(data)), 0) FROM forum_pictures", [], |r| r.get(0)).unwrap_or(0)
    }

    pub fn forum_unused_pictures(&self, owner: &str) -> i64 {
        self.db().query_row("SELECT count(*) FROM forum_pictures WHERE post IS NULL AND owner = ?1", params![owner], |r| r.get(0)).unwrap_or(0)
    }

    pub fn forum_add_picture(&self, id: &str, owner: &str, mime: &str, data: &[u8], now: i64) -> Result<(), String> {
        wrote("the picture", self.db().execute("INSERT INTO forum_pictures(id, owner, mime, data, created) VALUES(?1, ?2, ?3, ?4, ?5)", params![id, owner, mime, data, now]))
    }

    /// The post a picture is in (none while unused), who uploaded it, and its type.
    pub fn forum_picture(&self, id: &str) -> Option<(Option<i64>, String, String)> {
        self.db().query_row("SELECT post, owner, mime FROM forum_pictures WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().ok().flatten()
    }

    pub fn forum_picture_data(&self, id: &str) -> Option<Vec<u8>> {
        self.db().query_row("SELECT data FROM forum_pictures WHERE id = ?1", params![id], |r| r.get(0)).optional().ok().flatten()
    }

    // ---------- tidying

    /// How many threads the tidy would remove from a forum at `now`, did it keep them `keep` days (0: for good).
    pub fn forum_past_keeping(&self, id: Uuid, keep: u32, now: i64) -> Result<i64, String> {
        if keep == 0 {
            return Ok(0);
        }
        let sql = format!("SELECT count(*) FROM forum_threads WHERE {}", past_keeping(keep, now));
        self.db().query_row(&sql, params![id.to_string()], |r| r.get(0)).map_err(|e| format!("The threads of the forum could not be counted: {e}"))
    }

    /// Threads past the time their forum keeps them, pictures never used and old notes. Answers of each forum that
    /// lost threads its name, how many and the days.
    pub fn forum_tidy(&self, now: i64) -> Vec<(String, usize, u32)> {
        let _editing = self.editing();
        let mut gone = vec![];
        for f in self.forums().into_iter().filter(|f| f.keep > 0) {
            let which = past_keeping(f.keep, now);
            match self.forum_write("the removal of old threads", |db| drop_threads(db, &which, &Sql::Text(f.id.to_string()))) {
                Ok(0) | Err(_) => {} // a write that failed is a line in the log
                Ok(n) => gone.push((f.name, n, f.keep)),
            }
        }
        let _ = self.forum_write("the tidying of the forums", |db| {
            db.execute("DELETE FROM forum_pictures WHERE post IS NULL AND created < ?1", params![now - UNUSED_PICTURE_MS])?;
            db.execute("DELETE FROM forum_notes WHERE time < ?1", params![now - NOTES_FOR_MS])?;
            db.execute("DELETE FROM forum_notes WHERE id IN (SELECT id FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY user ORDER BY id DESC) AS n FROM forum_notes) WHERE n > ?1)", params![NOTES_KEPT]).map(|_| ())
        });
        gone
    }
}

// ---------- the hub of the live sockets, and what was read of the things

/// What the pages are told: ids only, the rest they read by the routes, so rights are decided there.
#[derive(Clone, Debug)]
pub enum Told {
    /// Forums or their rights changed.
    Forums,
    Thread { thread: i64, forum: Uuid, what: &'static str, post: Option<i64> },
    Moved { thread: i64, from: Uuid, to: Uuid },
    /// The notes of one write, all in one word: a call of a large role must not push the others out of the channel.
    Notes(Arc<Noted>),
}

pub const PAGES_PER_USER: usize = 8;
/// How long the list of one kind of thing is taken for the next look, and a reading that failed.
const KNOWN_FOR: Duration = Duration::from_secs(60);
const FAILED_FOR: Duration = Duration::from_secs(10);
const KNOWN_AT_MOST: usize = 500;

/// The things of one kind as one user may open them.
pub struct Known<T> {
    pub things: Vec<T>,
    /// Of each id in small letters its place in `things`.
    pub places: HashMap<String, usize>,
    /// The cameras among them that may be watched live.
    pub live: HashSet<String>,
    /// All there are: what is not in it is gone.
    pub complete: bool,
    pub failed: bool,
}

impl<T> Known<T> {
    /// The thing of this id, whatever the case of its letters.
    pub fn thing(&self, id: &str) -> Option<&T> {
        self.places.get(&id.to_lowercase()).and_then(|at| self.things.get(*at))
    }
}

struct Kept<T> {
    at: Instant,
    changes: u64,
    known: Arc<Known<T>>,
}

/// `T` is `find.rs`'s thing.
pub struct Hub<T> {
    told: broadcast::Sender<Told>,
    pages: Mutex<HashMap<String, usize>>,
    sockets: crate::live::Sockets,
    /// By SID and kind: never one user's list for another.
    known: Mutex<HashMap<(String, &'static str), Kept<T>>>,
}

/// A page's place among its user's live sockets, held as long as the socket.
pub struct Seat<T> {
    hub: Arc<Hub<T>>,
    sid: String,
}

impl<T> Drop for Seat<T> {
    fn drop(&mut self) {
        let mut pages = self.hub.pages.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(open) = pages.get_mut(&self.sid) {
            *open = open.saturating_sub(1);
            if *open == 0 {
                pages.remove(&self.sid);
            }
        }
    }
}

impl<T> Hub<T> {
    pub fn new() -> Arc<Hub<T>> {
        Arc::new(Hub { told: broadcast::Sender::new(1024), pages: Default::default(), sockets: Default::default(), known: Default::default() })
    }

    pub fn tell(&self, word: Told) {
        // Nobody listening is no failure.
        let _ = self.told.send(word);
    }

    pub fn notes(&self, made: Noted) {
        if !made.is_empty() {
            self.tell(Told::Notes(Arc::new(made)));
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Told> {
        self.told.subscribe()
    }

    /// None: the user has `PAGES_PER_USER` open.
    pub fn seat(self: &Arc<Self>, sid: &str) -> Option<Seat<T>> {
        let mut pages = self.pages.lock().unwrap_or_else(|e| e.into_inner());
        let open = pages.entry(sid.to_string()).or_default();
        if *open >= PAGES_PER_USER {
            return None;
        }
        *open += 1;
        Some(Seat { hub: self.clone(), sid: sid.to_string() })
    }

    pub(crate) fn enter(&self) -> crate::live::Door {
        self.sockets.enter()
    }

    /// For the stop of the service. Answers how many are left.
    pub async fn close_all(&self, limit: Duration) -> usize {
        self.sockets.close_all("forums", limit, None).await
    }

    pub fn known(&self, sid: &str, kind: &'static str, changes: u64) -> Option<Arc<Known<T>>> {
        let all = self.known.lock().unwrap_or_else(|e| e.into_inner());
        all.get(&(sid.to_string(), kind)).filter(|k| k.changes == changes && k.at.elapsed() < if k.known.failed { FAILED_FOR } else { KNOWN_FOR }).map(|k| k.known.clone())
    }

    pub fn keep(&self, sid: &str, kind: &'static str, changes: u64, known: Arc<Known<T>>) {
        let mut all = self.known.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, k| k.at.elapsed() < KNOWN_FOR);
        if all.len() >= KNOWN_AT_MOST {
            let oldest = all.iter().min_by_key(|(_, k)| k.at).map(|(key, _)| key.clone());
            oldest.and_then(|key| all.remove(&key));
        }
        all.insert((sid.to_string(), kind), Kept { at: Instant::now(), changes, known });
    }

    /// At sign-out.
    pub fn forget(&self, sid: &str) {
        let sid = sid.to_uppercase();
        self.known.lock().unwrap_or_else(|e| e.into_inner()).retain(|(of, _), _| *of != sid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(sent: Value) -> Result<Vec<Block>, String> {
        parse(sent, &[])
    }

    #[test]
    fn a_text_takes_only_the_blocks_keys_colours_and_kinds_it_knows() {
        for sent in [
            json!([{ "t": "script", "r": [{ "s": "x" }] }]),
            json!([{ "t": "p", "r": [{ "s": "x" }], "onclick": "x" }]),
            json!([{ "t": "p", "r": [{ "s": "x", "u": true }] }]),
            json!([{ "t": "p", "r": [{ "s": "x", "c": "pink" }] }]),
            json!([{ "t": "p", "r": [{ "s": "x", "e": { "kind": "file", "id": "a" } }] }]),
            json!([{ "t": "p", "r": [{ "s": "x", "e": { "kind": "camera", "id": "../a" } }] }]),
            json!([{ "t": "p", "r": [{ "s": "x", "e": { "kind": "camera", "id": "a", "call": true } }] }]),
            json!([{ "t": "p", "r": [{ "s": "x", "e": { "kind": "camera", "id": "a", "url": "x" } }] }]),
            json!([{ "t": "todo", "i": [{ "r": [{ "s": "x" }], "done": true, "by": "x" }] }]),
            json!([{ "t": "img", "id": "not-an-id" }]),
            json!({ "t": "p" }),
        ] {
            assert_eq!(text(sent.clone()), Err(NOT_A_TEXT.to_string()), "{sent}");
        }
        assert_eq!(text(json!([{ "t": "p", "r": [{ "s": "  " }] }])), Err("Write something first.".into()));
        assert!(text(json!([{ "t": "img", "id": Uuid::new_v4().to_string() }])).is_ok());
        assert!(text(json!([{ "t": "p", "r": [{ "s": "a".repeat(CHARS_AT_MOST + 1) }] }])).is_err());
    }

    #[test]
    fn a_link_that_is_kept_is_put_back_and_an_unknown_one_is_refused() {
        let stored = text(json!([{ "t": "p", "r": [{ "s": "Gate", "e": { "kind": "camera", "id": "C1" } }, { "s": "Ann", "e": { "kind": "user", "id": "s-ann", "call": true } }, { "s": "Yard", "e": { "kind": "camera", "id": "c2" } }] }])).unwrap();
        let back = parse(json!([{ "t": "p", "r": [{ "s": "Camera", "e": { "kind": "camera", "keep": 1, "gone": true } }] }]), &stored).unwrap();
        assert_eq!(link_rows(&back), [LinkRow { kind: "camera".into(), thing: "c2".into(), call: false, block: None, item: None, done: false }]);
        assert_eq!(links(&back)[0].s, "Yard");
        for (kind, n) in [("camera", 2), ("map", 0)] {
            assert!(parse(json!([{ "t": "p", "r": [{ "s": "x", "e": { "kind": kind, "keep": n } }] }]), &stored).is_err());
        }
    }

    #[test]
    fn the_words_of_a_search_leave_the_names_of_links_out_and_keep_mentions() {
        let doc = text(json!([{ "t": "h", "r": [{ "s": "Night <b>Shift</b> " }, { "s": "Secret camera", "e": { "kind": "camera", "id": "c" } }] }, { "t": "todo", "i": [{ "r": [{ "s": "Anna", "e": { "kind": "user", "id": "s-1", "call": true } }, { "s": " check" }] }] }])).unwrap();
        assert_eq!(plain(&doc), "night <b>shift</b>   anna check");
        assert_eq!(item_text(&doc, 1, 0), "@Anna check");
        assert_eq!(excerpt(&doc), "Night <b>Shift</b> Secret camera @Anna check");
        let mut doc = doc;
        assert_eq!((tick(&mut doc, 1, 0, true), tick(&mut doc, 1, 0, true), tick(&mut doc, 0, 0, true), tick(&mut doc, 1, 1, true)), (Some(true), Some(false), None, None));
        assert!(link_rows(&doc).iter().any(|l| l.call && l.done && l.block == Some(1) && l.item == Some(0)));
    }

    #[test]
    fn a_mention_above_a_to_do_list_is_for_each_entry_that_mentions_nobody() {
        let call = |id: &str| json!({ "s": id, "e": { "kind": "user", "id": id, "call": true } });
        let list = || json!({ "t": "todo", "i": [{ "r": [{ "s": "one" }], "done": true }, { "r": [call("ben"), { "s": " two" }] }] });
        let of = |doc: Value| link_rows(&text(doc).unwrap()).into_iter().filter(|l| l.block.is_some()).map(|l| (l.thing, l.block.unwrap(), l.item.unwrap(), l.done)).collect::<HashSet<_>>();
        let ben = |block| ("BEN".to_string(), block, 1, false);
        assert_eq!(of(json!([{ "t": "p", "r": [call("ann"), { "s": " please" }] }, list()])), HashSet::from([("ANN".into(), 1, 0, true), ben(1)]));
        assert_eq!(of(json!([{ "t": "p", "r": [call("ann")] }, { "t": "p", "r": [] }, list()])), HashSet::from([("ANN".into(), 2, 0, true), ben(2)]));
        // Another line, a quote or another list stands between: it is not said to them.
        for between in [json!({ "t": "p", "r": [{ "s": "And:" }] }), json!({ "t": "quote", "r": [call("ann")] }), list()] {
            let all = of(json!([{ "t": "p", "r": [call("ann")] }, between, { "t": "todo", "i": [{ "r": [{ "s": "x" }] }] }]));
            assert!(!all.iter().any(|(_, block, _, _)| *block == 2), "{all:?}");
        }
    }

    #[test]
    fn a_post_that_is_gone_from_the_end_of_a_thread_still_gives_its_last_page() {
        let store = crate::recorders::tests::temp_store("forum-page");
        let text = || Written { author: "S-A".into(), name: "a".into(), now: 1, doc: "[]".into(), plain: String::new(), links: vec![], pictures: vec![] };
        let (thread, mut last, _) = store.forum_start(Uuid::new_v4(), "T", &[], &text(), &[]).unwrap();
        for _ in 1..POSTS_A_PAGE {
            last = store.forum_reply(thread, &text(), &[]).unwrap().0;
        }
        let (posts, earlier, later, _) = store.forum_page(thread, Page::At(last + 1));
        assert_eq!((posts.len() as i64, earlier, later), (POSTS_A_PAGE, false, false));
    }

    #[test]
    fn what_is_counted_before_a_shorter_keep_is_what_the_tidy_removes() {
        let store = crate::recorders::tests::temp_store("forum-keep");
        let now = 100 * DAY_MS;
        let mut f = Forum { id: Uuid::new_v4(), name: "F".into(), ..Default::default() };
        store.try_save_forum(&mut f).unwrap();
        let start = |days_ago: i64| {
            let text = Written { author: "S-A".into(), name: "a".into(), now: now - days_ago * DAY_MS, doc: "[]".into(), plain: String::new(), links: vec![], pictures: vec![] };
            store.forum_start(f.id, "T", &[], &text, &[]).unwrap().0
        };
        let (_, _, pinned) = (start(40), start(5), start(60));
        let mut t = store.forum_thread(pinned).unwrap();
        t.pinned = true;
        store.forum_save_thread(&t).unwrap();
        assert_eq!(store.forum_past_keeping(f.id, 0, now), Ok(0));
        assert_eq!(store.forum_past_keeping(f.id, 7, now), Ok(1));
        assert_eq!(store.forum_past_keeping(Uuid::new_v4(), 7, now), Ok(0));
        let counted = store.forum_past_keeping(f.id, 30, now).unwrap();
        f.keep = 30;
        store.try_save_forum(&mut f).unwrap();
        let gone = store.forum_tidy(now);
        assert_eq!((counted, gone.iter().map(|g| g.1).sum::<usize>()), (1, 1));
        assert_eq!(store.forum_counts(f.id).0, 2);
    }

    #[test]
    fn the_notes_of_one_write_are_one_word_of_the_hub() {
        let hub = Hub::<()>::new();
        let mut heard = hub.subscribe();
        hub.notes((0..2000).map(|n| (format!("S-{n}"), n)).collect());
        hub.notes(vec![]);
        assert!(matches!(heard.try_recv(), Ok(Told::Notes(made)) if made.len() == 2000));
        assert!(matches!(heard.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
    }

    #[test]
    fn what_goes_with_a_thread_is_found_by_an_index() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(TABLES_SQL).unwrap();
        for table in ["forum_links", "forum_seen", "forum_notes"] {
            let how: String = db.query_row(&format!("EXPLAIN QUERY PLAN DELETE FROM {table} WHERE thread = 1"), [], |r| r.get(3)).unwrap();
            assert!(how.contains("INDEX"), "{table}: {how}");
        }
    }

    #[test]
    fn a_search_takes_percent_and_underscore_as_they_are() {
        assert_eq!(like("5%_\\"), "%5\\%\\_\\\\%");
    }
}
