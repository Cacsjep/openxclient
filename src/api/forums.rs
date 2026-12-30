//! Forums (`forums.rs` holds the tables, the text of a post and the hub): the routes. Administrators make and change
//! forums (`admin_only` by the path `viewitems`) and name for each the Milestone roles that read and those that write;
//! administrators read and write in every one. A forum, thread, post or picture somebody may not see is answered as
//! one that is gone. What a text links to is resolved for each reader with their own rights (`find.rs`), and nothing
//! of a thing they may not open is sent. SIDs of authors never reach the page.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use futures::StreamExt;
use serde::{Deserialize, Deserializer};
use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use super::dashboards::{role_names, roles_of, seen_by, shared_with};
use super::find::{self, Thing};
use super::maps::{sent_as_bytes, sniff};
use super::{bad, conflict, cookie, fail, kept, name_of, not_found, not_too_often, note, note_refused, same_origin, ApiError, App, Me, Who, NAME_AT_MOST, OPEN_AGAIN, R};
use crate::forums::{self as model, Block, Entity, Forum, Known, Listed, Page, Post, Tag, Thread, Told, Written, KINDS};
use crate::live::{Ask, Browser, Recheck, GOING_AWAY, STOPPING};
use crate::metadata::Seat;
use crate::milestone::{MsError, Visible};
use crate::models::{counted, cut, moment, MilestoneRole, RoleMember};
use crate::store::Store;
use crate::sysstatus::Names;
use crate::wall::SIGNED_OUT;

const FORUMS_AT_MOST: usize = 200;
const THREADS_A_FORUM: i64 = 20_000;
const POSTS_A_THREAD: i64 = 5_000;
const GROUP_AT_MOST: usize = 60;
const TAGS_AT_MOST: usize = 50;
const TAG_AT_MOST: usize = 30;
const TITLE_AT_MOST: usize = 200;
const Q_AT_MOST: usize = 200;
/// How long a search waits for the one before it: who types on asks again before the last answer is there.
const SEARCH_WITHIN: Duration = Duration::from_secs(10);
const WORDS_AT_MOST: usize = 10;
pub(super) const PICTURE_AT_MOST: usize = 2 * 1024 * 1024;
/// Above the limit of a picture, so that one that is too large gets its own sentence.
pub(super) const PICTURE_BODY: usize = PICTURE_AT_MOST + 64 * 1024;
const PICTURES_BYTES: i64 = 1024 * 1024 * 1024;
/// Uploads of one user that no post uses yet: else one writer alone fills the room of all.
const UNUSED_PICTURES_AT_MOST: i64 = 40;
const SIDE_AT_MOST: u32 = 4096;

// By one user in a minute.
const CHANGES_A_MINUTE: u32 = 30;
const POSTS_A_MINUTE: u32 = 20;
const PICTURES_A_MINUTE: u32 = 30;
const PICTURES_SHOWN_A_MINUTE: u32 = 600;
const HEADS_A_MINUTE: u32 = 60;
const TICKS_A_MINUTE: u32 = 120;
const SEARCHES_A_MINUTE: u32 = 60;
const THINGS_A_MINUTE: u32 = 120;
/// Things to link to in one answer: one more than the picker of the page shows, so it can say that there are more.
const THINGS_SHOWN: usize = 301;
/// Reads of the lists, a thread or a post, and what is marked as read or followed, each counted apart: a page asks
/// again about a second after a message of the socket.
const READS_A_MINUTE: u32 = 240;

/// The kinds a viewing-only session may learn of.
const VIEWING_KINDS: [&str; 4] = ["camera", "dashboard", "alarmview", "map"];
const FORUM: &str = "This forum";
const THREAD: &str = "This thread";
const POST: &str = "This post";
const PICTURE: &str = "This picture";
const NOT_WRITER: &str = "You may read this forum but not write in it.";
const CLOSED: &str = "This thread is closed.";

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Work on the database beside the requests' own threads.
async fn off<T: Send + 'static>(app: &App, work: impl FnOnce(&Store) -> Result<T, ApiError> + Send + 'static) -> Result<T, ApiError> {
    let store = app.store.clone();
    tokio::task::spawn_blocking(move || work(&store)).await.map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "The forums could not be read"))?
}

fn stored<T>(written: Result<T, String>) -> Result<T, ApiError> {
    written.map_err(|said| fail(StatusCode::INTERNAL_SERVER_ERROR, said))
}

// ---------- who reads, who writes, who there is

#[derive(Clone)]
struct Seer {
    sid: String,
    /// None: an administrator.
    roles: Option<HashSet<String>>,
}

impl Seer {
    fn writes(&self, f: &Forum) -> bool {
        self.roles.as_ref().is_none_or(|mine| f.write.iter().any(|r| mine.contains(r)))
    }

    fn reads(&self, f: &Forum) -> bool {
        self.writes(f) || self.roles.as_ref().is_some_and(|mine| f.read.iter().any(|r| mine.contains(r)))
    }
}

async fn seer(app: &App, me: &Me) -> Result<Seer, ApiError> {
    Ok(Seer { sid: me.sid().to_uppercase(), roles: roles_of(app, me).await? })
}

/// The forums this user reads.
async fn readable(app: &App, me: &Me) -> Result<(Seer, Vec<Forum>), ApiError> {
    let seer = seer(app, me).await?;
    let of = seer.clone();
    let forums = off(app, move |s| Ok(s.forums().into_iter().filter(|f| of.reads(f)).collect::<Vec<_>>())).await?;
    Ok((seer, forums))
}

fn ids(forums: &[Forum]) -> Vec<Uuid> {
    forums.iter().map(|f| f.id).collect()
}

/// Whether a member of a role can be called. A Windows group is nobody, and Milestone does not say who is in it; the
/// accounts Windows runs services under may be in a role and are nobody either.
fn callable(m: &RoleMember) -> bool {
    !m.sid.is_empty() && m.identity_type != "WindowsGroup" && !["S-1-5-18", "S-1-5-19", "S-1-5-20"].iter().any(|sid| m.sid.eq_ignore_ascii_case(sid))
}

/// The roles of Milestone with their members.
struct People(Vec<(MilestoneRole, Vec<RoleMember>)>);

async fn people(app: &App, me: &Me) -> Result<People, MsError> {
    match app.conn.roles_with_members().await {
        Ok(all) => Ok(People(all)),
        Err(_) => Ok(People(me.own.directory.roles_with_members(&me.client, app.conn.changes()).await?)),
    }
}

impl People {
    /// The roles whose members read the forum: those it names and the Administrators.
    fn reading<'a>(&'a self, f: &'a Forum) -> impl Iterator<Item = &'a (MilestoneRole, Vec<RoleMember>)> {
        self.0.iter().filter(move |(role, _)| {
            let id = role.id.to_lowercase();
            (!role.role_type.is_empty() && role.role_type != "UserDefined") || f.read.contains(&id) || f.write.contains(&id)
        })
    }

    /// The members of those roles who can be called, by SID with their name.
    fn of_roles(&self, f: &Forum) -> HashMap<String, String> {
        self.reading(f).flat_map(|(_, members)| members).filter(|m| callable(m)).map(|m| (m.sid.to_uppercase(), m.display_name.clone())).collect()
    }

    /// Who reads the forum: those of the roles, and administrators who are signed in (who are one through a Windows
    /// group are in no list of members).
    fn readers(&self, app: &App, f: &Forum) -> HashMap<String, String> {
        let mut all = self.of_roles(f);
        let now = Instant::now();
        for s in app.sessions.lock().unwrap_or_else(|e| e.into_inner()).values().filter(|s| !s.over(now) && s.me.is_admin()) {
            all.entry(s.me.sid().to_uppercase()).or_insert_with(|| s.me.user.clone());
        }
        all
    }

    fn name(&self, sid: &str) -> Option<String> {
        self.0.iter().flat_map(|(_, members)| members).find(|m| m.sid.eq_ignore_ascii_case(sid)).map(|m| m.display_name.clone()).filter(|n| !n.is_empty())
    }

    fn members(&self, role: &str) -> Vec<String> {
        self.0.iter().filter(|(r, _)| r.id.eq_ignore_ascii_case(role)).flat_map(|(_, members)| members).filter(|m| callable(m)).map(|m| m.sid.to_uppercase()).collect()
    }

    fn roles_of(&self, sid: &str) -> Vec<String> {
        self.0.iter().filter(|(_, members)| members.iter().any(|m| m.sid.eq_ignore_ascii_case(sid))).map(|(r, _)| r.id.to_lowercase()).collect()
    }
}

/// The roles this user is in, administrator or not: what calls them.
async fn mine(app: &App, me: &Me) -> Vec<String> {
    people(app, me).await.map(|p| p.roles_of(me.sid())).unwrap_or_default()
}

// ---------- what a text links to

/// The kinds whose names the service holds already (`sysstatus`).
const HELD_KINDS: [&str; 3] = ["camera", "hardware", "recorder"];
/// How long a reading of names waits for the one of the same kind and user before it.
const NAMES_WITHIN: Duration = Duration::from_secs(20);

/// The things of one of `HELD_KINDS` out of what the service holds, only those this user may see (`seen` is `Me::sees`;
/// `sighted`: it could be read).
fn held_known(kind: &'static str, held: &Names, seen: Option<&Visible>, sighted: bool, admin: bool) -> Known<Thing> {
    let (all, may) = match kind {
        "camera" => (&held.cameras, seen.map(|s| &s.cameras)),
        "hardware" => (&held.hardware, seen.map(|s| &s.hardware)),
        _ => (&held.recorders, seen.map(|s| &s.recorders)),
    };
    let things: Vec<Thing> = all.iter().filter(|(id, _)| may.is_none_or(|may| may.contains(&id.to_lowercase()))).map(|(id, name)| Thing::new(kind, &id.to_lowercase(), name, "")).collect();
    let places = things.iter().enumerate().map(|(at, t)| (t.id.clone(), at)).collect();
    let live = match (kind, seen) {
        ("camera", Some(seen)) => seen.live.clone(),
        ("camera", None) => things.iter().map(|t| t.id.clone()).collect(),
        _ => HashSet::new(),
    };
    Known { things, places, live, complete: admin && sighted && held.current, failed: !sighted }
}

/// What a text links to, by name: cameras, hardware and recording servers out of what the service holds, so that reading
/// a thread asks Milestone for no list; the other kinds, and these while nothing is held yet, out of `known_of`.
async fn names_of(app: &App, me: &Me, kinds: &HashSet<String>) -> HashMap<&'static str, Arc<Known<Thing>>> {
    let mut rest = kinds.clone();
    let mut all = HashMap::new();
    let wanted: Vec<&'static str> = HELD_KINDS.iter().copied().filter(|k| kinds.contains(*k) && (!me.viewing_only() || VIEWING_KINDS.contains(k))).collect();
    if !wanted.is_empty() {
        app.sysstatus.touch();
        if let Some(held) = app.conn.client().and_then(|ms| app.sysstatus.names(&ms, app.conn.changes())) {
            let seen = me.sees(app, false).await;
            let sighted = !me.sight_failed().await;
            for kind in wanted {
                rest.remove(kind);
                all.insert(kind, Arc::new(held_known(kind, &held, seen.as_deref(), sighted, me.is_admin())));
            }
        }
    }
    all.extend(known_of(app, me, &rest).await);
    all
}

/// The lists of these kinds as this user may open them, read at most once a minute and by one request at a time. A kind
/// a viewing-only session has nothing to do with is left out: not known.
async fn known_of(app: &App, me: &Me, kinds: &HashSet<String>) -> HashMap<&'static str, Arc<Known<Thing>>> {
    let sid = me.sid().to_uppercase();
    let changes = app.conn.changes();
    let admin = me.is_admin();
    let mut all = HashMap::new();
    let mut missing: Vec<&'static str> = vec![];
    for kind in KINDS.iter().copied().filter(|k| kinds.contains(*k) && (!me.viewing_only() || VIEWING_KINDS.contains(k))) {
        // Kept from when the user was, or was not, an administrator says the wrong thing about what is gone.
        match app.forums.known(&sid, kind, changes).filter(|k| k.failed || k.complete == admin) {
            Some(known) => {
                all.insert(kind, known);
            }
            None => missing.push(kind),
        }
    }
    // Taken in the order of `KINDS` by everyone, so two cannot wait for each other. Who waited finds it kept.
    let mut turns = vec![];
    for kind in &missing {
        turns.push(Seat::wait_of(&format!("forum names {sid} {kind}"), 1, NAMES_WITHIN).await);
    }
    missing.retain(|kind| match app.forums.known(&sid, kind, changes).filter(|k| k.failed || k.complete == admin) {
        Some(known) => {
            all.insert(*kind, known);
            false
        }
        None => true,
    });
    if missing.is_empty() {
        return all;
    }
    let shared = find::shared(app, me, &missing).await;
    let seen = me.sees(app, false).await;
    let sighted = !me.sight_failed().await;
    for kind in missing {
        // A list sifted by rights that could not be read may be missing things: it counts as failed.
        let unsighted = !sighted && matches!(kind, "camera" | "hardware" | "recorder");
        let known = match find::read(kind, app, me, &shared).await {
            Ok(things) => {
                let live = match (&seen, kind) {
                    (_, k) if k != "camera" => HashSet::new(),
                    (Some(seen), _) => seen.live.clone(),
                    (None, _) => things.iter().map(|t| t.id.to_lowercase()).collect(),
                };
                // Backwards, so that of two with one id the first stays.
                let places = things.iter().enumerate().rev().map(|(at, t)| (t.id.to_lowercase(), at)).collect();
                Known { things, places, live, complete: admin && sighted, failed: unsighted }
            }
            Err(_) => Known { things: vec![], places: HashMap::new(), live: HashSet::new(), complete: false, failed: true },
        };
        let known = Arc::new(known);
        app.forums.keep(&sid, kind, changes, known.clone());
        all.insert(kind, known);
    }
    all
}

fn linked<'a>(docs: impl Iterator<Item = &'a Vec<Block>>) -> HashSet<String> {
    docs.flat_map(|d| model::link_rows(d)).filter(|l| !l.call).map(|l| l.kind).collect()
}

/// What one reader is told of the links.
struct Look {
    known: HashMap<&'static str, Arc<Known<Thing>>>,
    sid: String,
    roles: Vec<String>,
    admin: bool,
    writer: bool,
}

fn show(doc: &mut [Block], look: &Look) {
    let mut number = 0;
    model::each_run(doc, |run, _, _| {
        let Some(e) = run.e.take() else { return };
        let id = e.id.unwrap_or_default();
        let mut shown = Entity { kind: e.kind, call: e.call, ..Default::default() };
        if shown.call {
            shown.me = if shown.kind == "user" { id.eq_ignore_ascii_case(&look.sid) } else { look.roles.iter().any(|r| r.eq_ignore_ascii_case(&id)) };
            shown.id = look.writer.then_some(id);
        } else {
            let at = number;
            number += 1;
            let known = look.known.get(shown.kind.as_str());
            match known.and_then(|k| k.thing(&id).map(|t| (k, t))) {
                Some((known, thing)) => {
                    run.s = thing.name.clone();
                    shown.live = shown.kind == "camera" && known.live.contains(&id.to_lowercase());
                    shown.id = Some(id);
                }
                None => {
                    shown.keep = Some(at);
                    shown.gone = look.admin && known.is_some_and(|k| k.complete);
                    if !shown.gone {
                        run.s = model::kind_word(&shown.kind).to_string();
                    }
                }
            }
        }
        run.e = Some(shown);
    });
}

async fn look(app: &App, me: &Me, kinds: &HashSet<String>, writer: bool) -> Look {
    Look { known: names_of(app, me, kinds).await, sid: me.sid().to_uppercase(), roles: mine(app, me).await, admin: me.is_admin(), writer }
}

fn post_json(mut p: Post, sid: &str, first: i64, look: &Look) -> Value {
    show(&mut p.doc, look);
    json!({ "id": p.id, "name": p.name, "mine": p.author == sid, "first": p.id == first, "created": p.created, "edited": p.edited, "rev": p.rev, "ticks": p.ticks, "doc": p.doc })
}

/// A thread for one reader: `mark` is what they have seen of it and whether they follow.
fn thread_json(t: &Thread, f: Option<&Forum>, sid: &str, mark: (i64, bool), baseline: i64, now: i64) -> Value {
    let tags: Vec<&String> = t.tags.iter().filter(|tag| f.is_some_and(|f| f.tags.iter().any(|x| &x.id == *tag))).collect();
    let pinned = t.pinned_at(now).then(|| json!({ "until": t.until }));
    json!({ "id": t.id, "forum": t.forum, "title": t.title, "tags": tags, "name": t.name, "mine": t.author == sid, "created": t.created, "latest": t.latest, "latestPost": t.latest_post, "latestBy": t.latest_by, "replies": t.replies, "pinned": pinned, "closed": t.closed, "fresh": t.latest_post > mark.0.max(baseline), "follow": mark.1, "rev": t.rev })
}

/// Threads with what this user has seen of each.
async fn threads_json(app: &App, sid: &str, forums: &[Forum], lists: Vec<Vec<Thread>>) -> Result<Vec<Vec<Value>>, ApiError> {
    let (of, all): (String, Vec<i64>) = (sid.to_string(), lists.iter().flatten().map(|t| t.id).collect());
    let (baseline, marks) = off(app, move |s| Ok((s.forum_baseline(&of), s.forum_marks(&of, &all)))).await?;
    let now = now_ms();
    Ok(lists.into_iter().map(|list| list.iter().map(|t| thread_json(t, forums.iter().find(|f| f.id == t.forum), sid, marks.get(&t.id).copied().unwrap_or_default(), baseline, now)).collect()).collect())
}

/// The thread and its forum, for who reads it; else as one that is gone.
async fn thread_of(app: &App, seer: &Seer, id: i64) -> Result<(Thread, Forum), ApiError> {
    let found = off(app, move |s| Ok(s.forum_thread(id).and_then(|t| s.forum(t.forum).map(|f| (t, f))))).await?;
    found.filter(|(_, f)| seer.reads(f)).ok_or_else(|| not_found(THREAD))
}

async fn post_of(app: &App, seer: &Seer, id: i64) -> Result<(Post, Thread, Forum), ApiError> {
    let found = off(app, move |s| {
        let found = s.forum_post(id).and_then(|p| s.forum_thread(p.thread).map(|t| (p, t)));
        Ok(found.and_then(|(p, t)| s.forum(t.forum).map(|f| (p, t, f))))
    })
    .await?;
    found.filter(|(_, _, f)| seer.reads(f)).ok_or_else(|| not_found(POST))
}

/// The thread and forum as they are now, under `editing`: still there, and still one to write in.
fn still_writes(s: &Store, seer: &Seer, thread: i64) -> Result<(Thread, Forum), ApiError> {
    let found = s.forum_thread(thread).and_then(|t| s.forum(t.forum).map(|f| (t, f)));
    let (t, f) = found.filter(|(_, f)| seer.reads(f)).ok_or_else(|| not_found(THREAD))?;
    if !seer.writes(&f) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_WRITER));
    }
    Ok((t, f))
}

// ---------- configuration

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct AskedTag {
    id: Option<String>,
    name: String,
}

/// What a page sends of a forum; what it leaves out stays as it was.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Asked {
    name: Option<String>,
    group: Option<String>,
    read: Option<Vec<String>>,
    write: Option<Vec<String>>,
    tags: Option<Vec<AskedTag>>,
    keep: Option<u64>,
    modified: Option<i64>,
}

fn shaped(asked: Asked, before: &Forum, names: &HashMap<String, String>) -> Result<Forum, ApiError> {
    let name = name_of(Some(asked.name.as_deref().unwrap_or(&before.name)), "A forum", NAME_AT_MOST)?;
    let group = asked.group.as_deref().unwrap_or(&before.group).trim().to_string();
    if group.chars().count() > GROUP_AT_MOST || group.chars().any(char::is_control) {
        return Err(bad(format!("A group of forums has at most {GROUP_AT_MOST} characters, on one line.")));
    }
    let read = shared_with(asked.read, &before.read, names, "A forum", "forum")?;
    let write = shared_with(asked.write, &before.write, names, "A forum", "forum")?;
    let tags = match asked.tags {
        None => before.tags.clone(),
        Some(asked) => {
            if asked.len() > TAGS_AT_MOST {
                return Err(bad(format!("A forum has at most {TAGS_AT_MOST} tags.")));
            }
            let mut tags: Vec<Tag> = vec![];
            for tag in asked {
                let name = tag.name.trim().to_string();
                if name.is_empty() || name.chars().count() > TAG_AT_MOST || name.chars().any(char::is_control) {
                    return Err(bad(format!("A tag needs a name of up to {TAG_AT_MOST} characters.")));
                }
                let id = match tag.id.filter(|id| !id.is_empty()) {
                    None => Uuid::new_v4().to_string(),
                    Some(id) if before.tags.iter().any(|t| t.id == id) => id,
                    Some(_) => return Err(bad("A tag of this forum is not known. Open the forum again.")),
                };
                if tags.iter().any(|t| t.id == id || t.name.to_lowercase() == name.to_lowercase()) {
                    return Err(bad(format!("The tag “{name}” stands twice.")));
                }
                tags.push(Tag { id, name });
            }
            tags
        }
    };
    let keep = asked.keep.unwrap_or(u64::from(before.keep));
    let keep = u32::try_from(keep).ok().filter(|k| *k == 0 || (7..=3650).contains(k)).ok_or_else(|| bad("Threads are kept for good, or from 7 to 3650 days."))?;
    Ok(Forum { id: before.id, name, group, read, write, tags, keep, modified: before.modified })
}

fn kept_for(keep: u32) -> String {
    if keep == 0 { "for good".into() } else { format!("{keep} days") }
}

fn tag_names(f: &Forum) -> String {
    f.tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// A forum in words, for Activity.
fn words(f: &Forum, names: &HashMap<String, String>) -> String {
    format!("read by {}; written by {}; {}; kept {}", seen_by(&f.read, names), seen_by(&f.write, names), counted(f.tags.len(), "tag"), kept_for(f.keep))
}

fn changes(before: &Forum, after: &Forum, names: &HashMap<String, String>) -> Vec<String> {
    let quoted = |v: &str| json!(cut(v, 200)).to_string();
    let mut parts = vec![];
    let mut said = |what: &str, old: String, new: String| {
        if old != new {
            parts.push(format!("{what}: {} -> {}", quoted(&old), quoted(&new)));
        }
    };
    said("name", before.name.clone(), after.name.clone());
    said("group", before.group.clone(), after.group.clone());
    said("read by", seen_by(&before.read, names), seen_by(&after.read, names));
    said("written by", seen_by(&before.write, names), seen_by(&after.write, names));
    said("tags", tag_names(before), tag_names(after));
    said("kept", kept_for(before.keep), kept_for(after.keep));
    parts
}

fn name_taken(all: &[Forum], f: &Forum) -> Result<(), ApiError> {
    if all.iter().any(|x| x.id != f.id && x.name.to_lowercase() == f.name.to_lowercase()) {
        return Err(conflict(format!("A forum named “{}” exists already.", f.name)));
    }
    Ok(())
}

fn changed_meanwhile() -> ApiError {
    conflict(format!("{FORUM} was changed by somebody else meanwhile. {OPEN_AGAIN}"))
}

/// `GET /api/viewitems/forums`.
pub async fn list(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    let names = role_names(&app, &me).await.unwrap_or_default();
    let items = off(&app, |s| {
        Ok(s.forums().into_iter().map(|f| {
            let threads = s.forum_counts(f.id).0;
            let mut v = json!(f);
            v["threads"] = json!(threads);
            v
        }).collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(json!({ "items": items, "names": names })))
}

#[derive(Deserialize)]
pub struct Shorter {
    keep: Option<u32>,
}

/// `GET /api/viewitems/forums/{id}?keep=`: with `keep`, also how many threads (`old`) the tidy would remove with that
/// many days.
pub async fn one(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Query(q): Query<Shorter>) -> R {
    let (forum, (threads, posts), old) = off(&app, move |s| {
        let forum = s.forum(id).ok_or_else(|| not_found(FORUM))?;
        let old = q.keep.map(|keep| stored(s.forum_past_keeping(id, keep, now_ms()))).transpose()?;
        Ok((forum, s.forum_counts(id), old))
    })
    .await?;
    let names = role_names(&app, &me).await.unwrap_or_default();
    Ok(Json(json!({ "forum": forum, "names": names, "threads": threads, "posts": posts, "old": old })))
}

/// `POST /api/viewitems/forums`.
pub async fn create(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "forum changes", CHANGES_A_MINUTE)?;
    let named = name_of(asked.name.as_deref(), "A forum", NAME_AT_MOST)?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum created", &named, &e); e };
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut f = shaped(asked, &Forum { id: Uuid::new_v4(), ..Default::default() }, &names).map_err(refused)?;
    let written = {
        let _editing = app.store.editing();
        let all = app.store.forums();
        if all.len() >= FORUMS_AT_MOST {
            Err(conflict(format!("There are {FORUMS_AT_MOST} forums already, the most there may be.")))
        } else {
            name_taken(&all, &f).and_then(|()| kept(app.store.try_save_forum(&mut f)))
        }
    };
    note(&app, &who, "Forum created", &format!("{}: {}", f.name, words(&f, &names)), &written);
    written?;
    app.forums.tell(Told::Forums);
    Ok(Json(json!(f)))
}

/// `PUT /api/viewitems/forums/{id}`.
pub async fn change(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>, Json(asked): Json<Asked>) -> R {
    not_too_often(&me.user, "forum changes", CHANGES_A_MINUTE)?;
    let before = app.store.forum(id).ok_or_else(|| not_found(FORUM))?;
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum changed", &before.name, &e); e };
    if asked.modified.is_some_and(|seen| seen != before.modified) {
        return Err(refused(changed_meanwhile()));
    }
    let names = role_names(&app, &me).await.map_err(refused)?;
    let mut f = shaped(asked, &before, &names).map_err(refused)?;
    let parts = changes(&before, &f, &names);
    if parts.is_empty() {
        return Ok(Json(json!(before)));
    }
    let written = {
        let _editing = app.store.editing();
        let all = app.store.forums();
        match all.iter().find(|x| x.id == id) {
            None => Err(not_found(FORUM)),
            Some(now) if now.modified != before.modified => Err(changed_meanwhile()),
            _ => name_taken(&all, &f).and_then(|()| kept(app.store.try_save_forum(&mut f))),
        }
    };
    note(&app, &who, "Forum changed", &format!("{}: {}", before.name, cut(&parts.join("; "), 600)), &written);
    written?;
    app.forums.tell(Told::Forums);
    Ok(Json(json!(f)))
}

/// `DELETE /api/viewitems/forums/{id}`: with everything in it.
pub async fn remove(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<Uuid>) -> R {
    not_too_often(&me.user, "forum changes", CHANGES_A_MINUTE)?;
    let (f, written) = off(&app, move |s| {
        let _editing = s.editing();
        let f = s.forum(id).ok_or_else(|| not_found(FORUM))?;
        Ok((f, kept(s.try_delete_forum(id))))
    })
    .await?;
    note(&app, &who, "Forum deleted", &f.name, &written);
    written?;
    app.forums.tell(Told::Forums);
    Ok(Json(json!({})))
}

// ---------- reading

/// `GET /api/viewing/forums`: the forums this user reads.
pub async fn seen(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "forum lists", READS_A_MINUTE)?;
    let (seer, forums) = readable(&app, &me).await?;
    let (sid, of) = (seer.sid.clone(), ids(&forums));
    let fresh = off(&app, move |s| {
        let baseline = s.forum_baseline(&sid);
        Ok(s.forum_fresh(&sid, baseline, &of))
    })
    .await?;
    let items: Vec<Value> = forums.iter().map(|f| json!({ "id": f.id, "name": f.name, "group": f.group, "tags": f.tags, "write": seer.writes(f), "fresh": fresh.contains(&f.id) })).collect();
    Ok(Json(json!({ "items": items })))
}

/// `GET /api/viewing/forums/threads?forum=&tag=&q=&before=`.
pub async fn threads(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    let given = |key: &str| q.get(key).map(|v| v.trim()).filter(|v| !v.is_empty());
    let text = given("q").unwrap_or("");
    if text.chars().count() > Q_AT_MOST {
        return Err(bad(format!("Search for up to {Q_AT_MOST} characters")));
    }
    let words: Vec<String> = text.to_lowercase().split_whitespace().take(WORDS_AT_MOST).map(String::from).collect();
    if !words.is_empty() {
        not_too_often(&me.user, "forum searches", SEARCHES_A_MINUTE)?;
    }
    let before = given("before").map(|v| v.parse::<i64>().map_err(|_| bad("The list goes on before the number of a post."))).transpose()?;
    let (seer, forums) = readable(&app, &me).await?;
    let asked = match given("forum") {
        None => ids(&forums),
        Some(one) => vec![Uuid::parse_str(one).ok().filter(|id| forums.iter().any(|f| f.id == *id)).ok_or_else(|| not_found(FORUM))?],
    };
    let ask = Listed { forums: asked, tag: given("tag").map(String::from), words, before };
    // One search of a user at a time: each reads every post.
    let seat = match ask.words.is_empty() {
        true => None,
        false => Some(Seat::wait_of(&format!("forum search {}", me.user), 1, SEARCH_WITHIN).await.ok_or_else(|| fail(StatusCode::TOO_MANY_REQUESTS, "Too many requests of this kind. Wait a moment"))?),
    };
    let (pinned, items, more) = off(&app, move |s| {
        // Held until the reading ends, also when the page went away.
        let _seat = seat;
        Ok(s.forum_threads(&ask, now_ms()))
    })
    .await?;
    let mut lists = threads_json(&app, &seer.sid, &forums, vec![pinned, items]).await?;
    let items = lists.pop().unwrap_or_default();
    let pinned = lists.pop().unwrap_or_default();
    Ok(Json(json!({ "pinned": pinned, "items": items, "more": more })))
}

/// `GET /api/viewing/forums/threads/{id}?at=&after=&before=`.
pub async fn thread(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<i64>, Query(q): Query<HashMap<String, i64>>) -> R {
    not_too_often(&me.user, "forum threads read", READS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (t, f) = thread_of(&app, &seer, id).await?;
    let sid = seer.sid.clone();
    let (at, after, before) = (q.get("at").copied(), q.get("after").copied(), q.get("before").copied());
    let (posts, earlier, later, first, baseline, mark) = off(&app, move |s| {
        let baseline = s.forum_baseline(&sid);
        let mark = s.forum_marks(&sid, &[id]).get(&id).copied().unwrap_or_default();
        let page = match (at, after, before) {
            (Some(at), _, _) => Page::At(at),
            (_, Some(after), _) => Page::After(after),
            (_, _, Some(before)) => Page::Before(before),
            _ => Page::Unread(mark.0.max(baseline)),
        };
        let (posts, earlier, later, first) = s.forum_page(id, page);
        Ok((posts, earlier, later, first, baseline, mark))
    })
    .await?;
    let writer = seer.writes(&f);
    let look = look(&app, &me, &linked(posts.iter().map(|p| &p.doc)), writer).await;
    let posts: Vec<Value> = posts.into_iter().map(|p| post_json(p, &seer.sid, first, &look)).collect();
    let thread = thread_json(&t, Some(&f), &seer.sid, mark, baseline, now_ms());
    Ok(Json(json!({ "thread": thread, "forum": { "id": f.id, "name": f.name, "write": writer, "tags": f.tags }, "posts": posts, "earlier": earlier, "later": later })))
}

/// `GET /api/viewing/forums/posts/{id}`.
pub async fn one_post(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<i64>) -> R {
    not_too_often(&me.user, "forum posts read", READS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (p, t, f) = post_of(&app, &seer, id).await?;
    let thread = t.id;
    let first = off(&app, move |s| Ok(s.forum_first_post(thread))).await?;
    let look = look(&app, &me, &linked(std::iter::once(&p.doc)), seer.writes(&f)).await;
    Ok(Json(json!({ "post": post_json(p, &seer.sid, first, &look), "thread": thread })))
}

// ---------- writing

/// A text ready to be written: checked, with the names of today; who is newly called, and who reads the forum.
struct Prepared {
    doc: Vec<Block>,
    name: String,
    called: Vec<String>,
    readers: HashMap<String, String>,
}

async fn prepare(app: &App, me: &Me, f: &Forum, sent: Value, before: &[Block]) -> Result<Prepared, ApiError> {
    let mut doc = model::parse(sent, before).map_err(bad)?;
    let people = people(app, me).await?;
    let readers = people.readers(app, f);
    let sid = me.sid().to_uppercase();
    let targets = |doc: &[Block]| model::link_rows(doc).into_iter().filter(|l| l.call).map(|l| (l.kind, l.thing)).collect::<HashSet<_>>();
    let already = targets(before);
    let mut wrong = None;
    model::each_run(&mut doc, |run, _, _| {
        let Some(e) = run.e.as_ref().filter(|e| e.call) else { return };
        let id = e.id.clone().unwrap_or_default();
        let old = already.contains(&(e.kind.clone(), id.clone()));
        let (reads, name) = if e.kind == "user" {
            (readers.contains_key(&id), readers.get(&id).cloned())
        } else {
            let role = people.reading(f).find(|(r, _)| r.id.eq_ignore_ascii_case(&id));
            (role.is_some(), role.map(|(r, _)| r.name.clone()))
        };
        // A call that is in the stored text stays, whatever became of who was called.
        if !old && !reads {
            wrong = Some(format!("{} cannot read this forum.", cut(&run.s, 200)));
        } else if let Some(name) = name.filter(|n| !n.is_empty()) {
            run.s = name;
        }
    });
    if let Some(wrong) = wrong {
        return Err(bad(wrong));
    }
    let known = names_of(app, me, &linked(std::iter::once(&doc))).await;
    model::each_run(&mut doc, |run, _, _| {
        let Some(e) = run.e.as_ref().filter(|e| !e.call) else { return };
        let id = e.id.as_deref().unwrap_or("");
        if let Some(thing) = known.get(e.kind.as_str()).and_then(|k| k.thing(id)) {
            run.s = thing.name.clone();
        }
    });
    let users = |(kind, id): &(String, String)| if kind == "user" { vec![id.clone()] } else { people.members(id) };
    let before_users: HashSet<String> = already.iter().flat_map(users).collect();
    let mut called: Vec<String> = targets(&doc).difference(&already).flat_map(users).filter(|u| *u != sid && !before_users.contains(u) && readers.contains_key(u)).collect();
    called.sort();
    called.dedup();
    let name = people.name(&sid).unwrap_or_else(|| me.user.clone());
    Ok(Prepared { doc, name, called, readers })
}

fn written(sid: &str, name: &str, doc: &[Block]) -> Result<Written, ApiError> {
    let json = serde_json::to_string(doc).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The service could not write down the post: {e}")))?;
    Ok(Written { author: sid.to_string(), name: name.to_string(), now: now_ms(), doc: json, plain: model::plain(doc), links: model::link_rows(doc), pictures: model::pictures(doc) })
}

/// The pictures of a text are unused ones of the writer, or those of the post itself.
fn own_pictures(s: &Store, sid: &str, post: Option<i64>, pictures: &[String]) -> Result<(), ApiError> {
    for id in pictures {
        // A draft's picture goes after a day.
        let Some((of, owner, _)) = s.forum_picture(id) else {
            return Err(bad("A picture of this text is gone. Add it again."));
        };
        let usable = match of {
            None => owner == sid,
            Some(of) => Some(of) == post,
        };
        if !usable {
            return Err(bad("A picture of this text is not yours to use."));
        }
    }
    Ok(())
}

fn called(to: &[String]) -> Vec<(String, &'static str)> {
    to.iter().map(|u| (u.clone(), "mention")).collect()
}

fn title_of(asked: &str) -> Result<String, ApiError> {
    let title = asked.trim();
    if title.is_empty() || title.chars().count() > TITLE_AT_MOST || title.chars().any(char::is_control) {
        return Err(bad(format!("A thread needs a title of up to {TITLE_AT_MOST} characters.")));
    }
    Ok(title.to_string())
}

fn tags_of(asked: &[String], f: &Forum) -> Result<Vec<String>, ApiError> {
    let mut tags: Vec<String> = vec![];
    for tag in asked {
        if !f.tags.iter().any(|t| &t.id == tag) {
            return Err(bad("A tag of this thread is not one of this forum."));
        }
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    Ok(tags)
}

fn about_thread(forum: &str, title: &str) -> String {
    format!("{forum} / {}", cut(title, 200))
}

#[derive(Deserialize)]
pub struct Start {
    forum: Uuid,
    title: String,
    #[serde(default)]
    tags: Vec<String>,
    doc: Value,
}

/// `POST /api/viewing/forums/threads`: a new thread with its first post.
pub async fn start(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Json(asked): Json<Start>) -> R {
    not_too_often(&me.user, "forum posts", POSTS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let f = app.store.forum(asked.forum).filter(|f| seer.reads(f)).ok_or_else(|| not_found(FORUM))?;
    let about = about_thread(&f.name, &asked.title);
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum thread started", &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    let title = title_of(&asked.title).map_err(refused)?;
    let tags = tags_of(&asked.tags, &f).map_err(refused)?;
    let prepared = prepare(&app, &me, &f, asked.doc, &[]).await.map_err(refused)?;
    let w = written(&seer.sid, &prepared.name, &prepared.doc).map_err(refused)?;
    let forum = f.id;
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let f = s.forum(forum).filter(|f| seer.reads(f)).ok_or_else(|| not_found(FORUM))?;
        if !seer.writes(&f) {
            return Err(fail(StatusCode::FORBIDDEN, NOT_WRITER));
        }
        if s.forum_counts(forum).0 >= THREADS_A_FORUM {
            return Err(conflict(format!("This forum has {THREADS_A_FORUM} threads already, the most there may be.")));
        }
        own_pictures(s, &seer.sid, None, &w.pictures)?;
        stored(s.forum_start(forum, &title, &tags, &w, &called(&prepared.called)))
    })
    .await;
    note(&app, &who, "Forum thread started", &about, &made);
    let (thread, post, notes) = made?;
    app.forums.tell(Told::Thread { thread, forum, what: "new", post: Some(post) });
    app.forums.notes(notes);
    Ok(Json(json!({ "id": thread, "post": post })))
}

#[derive(Deserialize)]
pub struct Reply {
    doc: Value,
}

/// `POST /api/viewing/forums/threads/{id}/posts`.
pub async fn reply(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<i64>, Json(asked): Json<Reply>) -> R {
    not_too_often(&me.user, "forum posts", POSTS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (t, f) = thread_of(&app, &seer, id).await?;
    let about = about_thread(&f.name, &t.title);
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum post written", &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    if t.closed {
        return Err(refused(conflict(CLOSED)));
    }
    let prepared = prepare(&app, &me, &f, asked.doc, &[]).await.map_err(refused)?;
    let w = written(&seer.sid, &prepared.name, &prepared.doc).map_err(refused)?;
    let checked = f.id;
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let (t, f) = still_writes(s, &seer, id)?;
        if t.closed {
            return Err(conflict(CLOSED));
        }
        // Who was called was checked against the forum the thread was in.
        if f.id != checked {
            return Err(conflict("This thread was moved meanwhile. Send your reply again."));
        }
        if t.replies + 1 >= POSTS_A_THREAD {
            return Err(conflict(format!("This thread has {POSTS_A_THREAD} posts already, the most there may be.")));
        }
        own_pictures(s, &seer.sid, None, &w.pictures)?;
        let mut to = called(&prepared.called);
        to.extend(s.forum_followers(id).into_iter().filter(|u| *u != seer.sid && !prepared.called.contains(u) && prepared.readers.contains_key(u)).map(|u| (u, "reply")));
        stored(s.forum_reply(id, &w, &to))
    })
    .await;
    note(&app, &who, "Forum post written", &about, &made);
    let (post, notes) = made?;
    app.forums.tell(Told::Thread { thread: id, forum: checked, what: "post", post: Some(post) });
    app.forums.notes(notes);
    Ok(Json(json!({ "id": post })))
}

#[derive(Deserialize)]
pub struct Edit {
    doc: Value,
    rev: i64,
    ticks: i64,
}

fn post_changed() -> ApiError {
    conflict(format!("This post was changed by somebody else meanwhile. {OPEN_AGAIN}"))
}

/// `PUT /api/viewing/forums/posts/{id}`: the author alone, also an administrator changes nobody else's words.
pub async fn edit(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<i64>, Json(asked): Json<Edit>) -> R {
    not_too_often(&me.user, "forum posts", POSTS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (p, t, f) = post_of(&app, &seer, id).await?;
    let about = about_thread(&f.name, &t.title);
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum post changed", &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    if p.author != seer.sid {
        return Err(refused(fail(StatusCode::FORBIDDEN, "Only its author can change a post.")));
    }
    if t.closed {
        return Err(refused(conflict(CLOSED)));
    }
    if p.rev != asked.rev || p.ticks != asked.ticks {
        return Err(refused(post_changed()));
    }
    let prepared = prepare(&app, &me, &f, asked.doc, &p.doc).await.map_err(refused)?;
    let w = written(&seer.sid, &prepared.name, &prepared.doc).map_err(refused)?;
    let writer = seer.clone();
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let p = s.forum_post(id).ok_or_else(|| not_found(POST))?;
        let (t, _) = still_writes(s, &writer, p.thread)?;
        if t.closed {
            return Err(conflict(CLOSED));
        }
        if p.rev != asked.rev || p.ticks != asked.ticks {
            return Err(post_changed());
        }
        own_pictures(s, &writer.sid, Some(id), &w.pictures)?;
        // The name stays the one the post was written under.
        let w = Written { name: p.name.clone(), ..w };
        let notes = stored(s.forum_rewrite(&p, &w, &called(&prepared.called)))?;
        let now = s.forum_post(id).ok_or_else(|| not_found(POST))?;
        Ok((now, s.forum_first_post(p.thread), t.forum, notes))
    })
    .await;
    note(&app, &who, "Forum post changed", &about, &made);
    let (p, first, forum, notes) = made?;
    app.forums.tell(Told::Thread { thread: p.thread, forum, what: "edit", post: Some(id) });
    app.forums.notes(notes);
    let look = look(&app, &me, &linked(std::iter::once(&p.doc)), true).await;
    Ok(Json(post_json(p, &seer.sid, first, &look)))
}

/// `DELETE /api/viewing/forums/posts/{id}`: every writer; the first post goes only with its thread.
pub async fn remove_post(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<i64>) -> R {
    not_too_often(&me.user, "forum thread changes", HEADS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (p, t, f) = post_of(&app, &seer, id).await?;
    let about = format!("{}, written by {}", about_thread(&f.name, &t.title), p.name);
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum post deleted", &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let p = s.forum_post(id).ok_or_else(|| not_found(POST))?;
        let (t, _) = still_writes(s, &seer, p.thread)?;
        if s.forum_first_post(p.thread) == p.id {
            return Err(conflict("Delete the thread instead."));
        }
        stored(s.forum_delete_post(&p))?;
        Ok((p.thread, t.forum))
    })
    .await;
    note(&app, &who, "Forum post deleted", &about, &made);
    let (thread, forum) = made?;
    app.forums.tell(Told::Thread { thread, forum, what: "gone", post: Some(id) });
    Ok(Json(json!({})))
}

/// `DELETE /api/viewing/forums/threads/{id}`.
pub async fn remove_thread(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<i64>) -> R {
    not_too_often(&me.user, "forum thread changes", HEADS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (t, f) = thread_of(&app, &seer, id).await?;
    let about = format!("{}, started by {}", about_thread(&f.name, &t.title), t.name);
    let refused = |e: ApiError| { note_refused(&app, &who, "Forum thread deleted", &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let (t, _) = still_writes(s, &seer, id)?;
        stored(s.forum_delete_thread(id))?;
        Ok(t.forum)
    })
    .await;
    note(&app, &who, "Forum thread deleted", &about, &made);
    let forum = made?;
    app.forums.tell(Told::Thread { thread: id, forum, what: "gone", post: None });
    Ok(Json(json!({})))
}

/// A field that is there, also as `null`.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Deserialize, Clone, Copy)]
pub struct Pin {
    #[serde(default)]
    until: Option<i64>,
}

#[derive(Deserialize)]
pub struct Head {
    title: Option<String>,
    tags: Option<Vec<String>>,
    #[serde(default, deserialize_with = "given")]
    pinned: Option<Option<Pin>>,
    closed: Option<bool>,
    forum: Option<Uuid>,
    rev: i64,
}

/// `PUT /api/viewing/forums/threads/{id}`: the title its author and administrators, all else every writer.
pub async fn head(State(app): State<App>, Extension(Who(who)): Extension<Who>, Extension(me): Extension<Me>, Path(id): Path<i64>, Json(asked): Json<Head>) -> R {
    not_too_often(&me.user, "forum thread changes", HEADS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (t, f) = thread_of(&app, &seer, id).await?;
    // The entry of a refusal is the one of the first thing asked for.
    let action = match &asked {
        Head { forum: Some(_), .. } => "Forum thread moved",
        Head { pinned: Some(Some(_)), .. } => "Forum thread pinned",
        Head { pinned: Some(None), .. } => "Forum thread unpinned",
        Head { closed: Some(true), .. } => "Forum thread closed",
        Head { closed: Some(false), .. } => "Forum thread opened",
        _ => "Forum thread changed",
    };
    let about = about_thread(&f.name, &t.title);
    let refused = |e: ApiError| { note_refused(&app, &who, action, &about, &e); e };
    if !seer.writes(&f) {
        return Err(refused(fail(StatusCode::FORBIDDEN, NOT_WRITER)));
    }
    let (writer, admin) = (seer.clone(), me.is_admin());
    let made = off(&app, move |s| {
        let _editing = s.editing();
        let (before, from) = still_writes(s, &writer, id)?;
        if before.rev != asked.rev {
            return Err(conflict(format!("This thread was changed by somebody else meanwhile. {OPEN_AGAIN}")));
        }
        let mut t = before.clone();
        if let Some(title) = &asked.title {
            t.title = title_of(title)?;
            if t.title != before.title && before.author != writer.sid && !admin {
                return Err(fail(StatusCode::FORBIDDEN, "Only its author or an administrator can change the title."));
            }
        }
        let to = match asked.forum.filter(|to| *to != before.forum) {
            None => from.clone(),
            Some(to) => {
                let to = s.forum(to).filter(|f| writer.reads(f)).ok_or_else(|| not_found(FORUM))?;
                if !writer.writes(&to) {
                    return Err(fail(StatusCode::FORBIDDEN, "You may not write in the forum the thread is to go to."));
                }
                if s.forum_counts(to.id).0 >= THREADS_A_FORUM {
                    return Err(conflict(format!("That forum has {THREADS_A_FORUM} threads already, the most there may be.")));
                }
                // Tags go along by their name.
                let names: Vec<String> = from.tags.iter().filter(|x| before.tags.contains(&x.id)).map(|x| x.name.to_lowercase()).collect();
                t.tags = to.tags.iter().filter(|x| names.contains(&x.name.to_lowercase())).map(|x| x.id.clone()).collect();
                t.forum = to.id;
                to
            }
        };
        if let Some(tags) = &asked.tags {
            t.tags = tags_of(tags, &to)?;
        }
        if let Some(pinned) = asked.pinned {
            (t.pinned, t.until) = (pinned.is_some(), pinned.and_then(|p| p.until));
        }
        t.closed = asked.closed.unwrap_or(t.closed);
        let now = now_ms();
        let pin = |t: &Thread| t.pinned_at(now).then_some(t.until);
        let mut entries: Vec<(&str, String)> = vec![];
        let mut parts = vec![];
        if t.title != before.title {
            parts.push(format!("title: {} -> {}", json!(cut(&before.title, 200)), json!(cut(&t.title, 200))));
        }
        if t.forum == before.forum && t.tags != before.tags {
            parts.push("tags changed".to_string());
        }
        if !parts.is_empty() {
            entries.push(("Forum thread changed", format!("{}: {}", about_thread(&from.name, &before.title), parts.join("; "))));
        }
        let now_about = about_thread(&to.name, &t.title);
        if t.forum != before.forum {
            entries.push(("Forum thread moved", format!("{}: moved to {}", about_thread(&from.name, &before.title), to.name)));
        }
        if pin(&t) != pin(&before) {
            match pin(&t) {
                Some(until) => entries.push(("Forum thread pinned", format!("{now_about}{}", until.map(|u| format!(", until {}", moment(u))).unwrap_or_default()))),
                None => entries.push(("Forum thread unpinned", now_about.clone())),
            }
        }
        if t.closed != before.closed {
            entries.push((if t.closed { "Forum thread closed" } else { "Forum thread opened" }, now_about));
        }
        if !entries.is_empty() {
            t.rev += 1;
            stored(s.forum_save_thread(&t))?;
        }
        Ok((before.forum, t, to, entries))
    })
    .await;
    let (from, t, to, entries) = made.map_err(refused)?;
    for (action, detail) in &entries {
        app.store.audit(&who, action, detail, true);
    }
    if !entries.is_empty() {
        app.forums.tell(if from == t.forum { Told::Thread { thread: id, forum: from, what: "head", post: None } } else { Told::Moved { thread: id, from, to: t.forum } });
    }
    let mut lists = threads_json(&app, &seer.sid, std::slice::from_ref(&to), vec![vec![t]]).await?;
    Ok(Json(lists.pop().and_then(|mut l| l.pop()).unwrap_or_default()))
}

#[derive(Deserialize)]
pub struct Ticked {
    block: usize,
    item: usize,
    done: bool,
    rev: i64,
}

/// `POST /api/viewing/forums/posts/{id}/tick`: every writer. Not noted in Activity.
pub async fn tick(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<i64>, Json(asked): Json<Ticked>) -> R {
    not_too_often(&me.user, "forum ticks", TICKS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let (_, _, f) = post_of(&app, &seer, id).await?;
    if !seer.writes(&f) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_WRITER));
    }
    let people = people(&app, &me).await.ok();
    let readers = people.as_ref().map(|p| p.readers(&app, &f)).unwrap_or_default();
    let who = people.and_then(|p| p.name(&seer.sid)).unwrap_or_else(|| me.user.clone());
    let (ticks, told) = off(&app, move |s| {
        let _editing = s.editing();
        let mut p = s.forum_post(id).ok_or_else(|| not_found(POST))?;
        let (t, _) = still_writes(s, &seer, p.thread)?;
        if t.closed {
            return Err(conflict(CLOSED));
        }
        if p.rev != asked.rev {
            return Err(post_changed());
        }
        match model::tick(&mut p.doc, asked.block, asked.item, asked.done) {
            None => Err(bad("There is no such entry in this post.")),
            Some(false) => Ok((p.ticks, None)),
            Some(true) => {
                let to: Vec<(String, &'static str)> = if asked.done && p.author != seer.sid && readers.contains_key(&p.author) { vec![(p.author.clone(), "tick")] } else { vec![] };
                let doc = serde_json::to_string(&p.doc).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, format!("The service could not write down the post: {e}")))?;
                let entry = (i64::try_from(asked.block).unwrap_or(i64::MAX), i64::try_from(asked.item).unwrap_or(i64::MAX), asked.done);
                let notes = stored(s.forum_tick(&p, &doc, entry, &who, &to, now_ms()))?;
                Ok((p.ticks + 1, Some((t.id, t.forum, notes))))
            }
        }
    })
    .await?;
    if let Some((thread, forum, notes)) = told {
        app.forums.tell(Told::Thread { thread, forum, what: "tick", post: Some(id) });
        app.forums.notes(notes);
    }
    Ok(Json(json!({ "ticks": ticks })))
}

// ---------- pictures

/// The type of a picture the forums take: a PNG or a JPEG of at most `SIDE_AT_MOST` pixels a side, since every reader of
/// its thread has it drawn.
fn picture_kind(bytes: &[u8]) -> Result<&'static str, ApiError> {
    let (mime, w, h) = sniff(bytes).ok_or_else(|| bad("A picture is a PNG or a JPEG file."))?;
    if w == 0 || h == 0 || w > SIDE_AT_MOST || h > SIDE_AT_MOST {
        return Err(bad(format!("A picture is at most {SIDE_AT_MOST} pixels on a side.")));
    }
    Ok(mime)
}

/// `POST /api/viewing/forums/pictures`: the bytes of a PNG or JPEG; its owner's alone until a post uses it.
pub async fn picture_put(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, body: Bytes) -> R {
    not_too_often(&me.user, "forum pictures", PICTURES_A_MINUTE)?;
    sent_as_bytes(&headers)?;
    let (seer, forums) = readable(&app, &me).await?;
    if !forums.iter().any(|f| seer.writes(f)) {
        return Err(fail(StatusCode::FORBIDDEN, "You may not write in any forum."));
    }
    if body.len() > PICTURE_AT_MOST {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, format!("A picture is at most {} MB.", PICTURE_AT_MOST / 1024 / 1024)));
    }
    let mime = picture_kind(&body)?;
    let id = Uuid::new_v4().to_string();
    let made = id.clone();
    off(&app, move |s| {
        let _editing = s.editing();
        if s.forum_unused_pictures(&seer.sid) >= UNUSED_PICTURES_AT_MOST {
            return Err(conflict(format!("You have {UNUSED_PICTURES_AT_MOST} pictures that are in no post yet, the most there may be. Send your text, or try again tomorrow.")));
        }
        if s.forum_picture_bytes() + i64::try_from(body.len()).unwrap_or(i64::MAX) > PICTURES_BYTES {
            return Err(conflict("The pictures of the forums take as much room as they may."));
        }
        stored(s.forum_add_picture(&made, &seer.sid, mime, &body, now_ms()))
    })
    .await?;
    Ok(Json(json!({ "id": id })))
}

/// `GET /api/viewing/forums/pictures/{id}`: of its owner while unused, else of who reads the forum of its post.
pub async fn picture(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, Path(id): Path<Uuid>) -> Result<Response, ApiError> {
    not_too_often(&me.user, "forum pictures shown", PICTURES_SHOWN_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let id = id.to_string();
    let (of, key) = (seer.clone(), id.clone());
    let mime = off(&app, move |s| {
        let found = s.forum_picture(&key).filter(|(post, owner, _)| match post {
            None => *owner == of.sid,
            Some(post) => s.forum_post(*post).and_then(|p| s.forum_thread(p.thread)).and_then(|t| s.forum(t.forum)).is_some_and(|f| of.reads(&f)),
        });
        Ok(found.map(|(_, _, mime)| mime))
    })
    .await?;
    let mime = mime.and_then(|m| ["image/png", "image/jpeg"].into_iter().find(|k| *k == m)).ok_or_else(|| not_found(PICTURE))?;
    // A picture never changes under its id.
    let tag = format!("\"{id}\"");
    let mut response = if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(tag.as_str()) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let data = off(&app, move |s| s.forum_picture_data(&id).ok_or_else(|| not_found(PICTURE))).await?;
        let mut r = Response::new(axum::body::Body::from(data));
        r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
        r
    };
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if let Ok(v) = HeaderValue::from_str(&tag) {
        h.insert(header::ETAG, v);
    }
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    response.extensions_mut().insert(super::tiles::KeepCache);
    Ok(response)
}

// ---------- seen, followed, notes

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Read {
    thread: Option<i64>,
    post: Option<i64>,
    forum: Option<Uuid>,
}

/// `POST /api/viewing/forums/seen`.
pub async fn mark_seen(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<Read>) -> R {
    not_too_often(&me.user, "forum reads marked", READS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let sid = seer.sid.clone();
    if let Some(thread) = asked.thread {
        let (t, _) = thread_of(&app, &seer, thread).await?;
        // Nothing that is not there yet counts as seen.
        let post = asked.post.unwrap_or(t.latest_post).min(t.latest_post);
        off(&app, move |s| stored(s.forum_seen_thread(&sid, thread, post))).await?;
    } else {
        if let Some(forum) = asked.forum {
            app.store.forum(forum).filter(|f| seer.reads(f)).ok_or_else(|| not_found(FORUM))?;
        }
        off(&app, move |s| stored(s.forum_seen_all(&sid, asked.forum))).await?;
    }
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Follow {
    on: bool,
}

/// `POST /api/viewing/forums/threads/{id}/follow`.
pub async fn follow(State(app): State<App>, Extension(me): Extension<Me>, Path(id): Path<i64>, Json(asked): Json<Follow>) -> R {
    not_too_often(&me.user, "forum follows", READS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    thread_of(&app, &seer, id).await?;
    off(&app, move |s| stored(s.forum_follow(&seer.sid, id, asked.on))).await?;
    Ok(Json(json!({})))
}

/// `GET /api/viewing/forums/people?forum=`: who can be called there, for who writes there.
pub async fn who_reads(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "forum people", THINGS_A_MINUTE)?;
    let seer = seer(&app, &me).await?;
    let f = q.get("forum").and_then(|v| Uuid::parse_str(v).ok()).and_then(|id| app.store.forum(id)).filter(|f| seer.reads(f)).ok_or_else(|| not_found(FORUM))?;
    if !seer.writes(&f) {
        return Err(fail(StatusCode::FORBIDDEN, NOT_WRITER));
    }
    let people = people(&app, &me).await?;
    let mut users: Vec<(String, String)> = people.readers(&app, &f).into_iter().map(|(id, name)| (name, id)).collect();
    users.sort_by_key(|u| u.0.to_lowercase());
    let mut roles: Vec<(String, String)> = people.reading(&f).map(|(r, _)| (r.name.clone(), r.id.to_lowercase())).collect();
    roles.sort_by_key(|r| r.0.to_lowercase());
    let out = |all: Vec<(String, String)>| all.into_iter().map(|(name, id)| json!({ "id": id, "name": name })).collect::<Vec<_>>();
    Ok(Json(json!({ "users": out(users), "roles": out(roles) })))
}

/// `GET /api/viewing/forums/things?q=&kind=`: what can be linked, with the rights of who asks.
pub async fn things(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "forum things", THINGS_A_MINUTE)?;
    let text = q.get("q").map(|v| v.trim()).unwrap_or("");
    if text.chars().count() > 100 {
        return Err(bad("Search for up to 100 characters"));
    }
    let kinds: HashSet<String> = match q.get("kind").filter(|k| !k.is_empty()) {
        Some(some) if some.split(',').all(|k| KINDS.contains(&k)) => some.split(',').map(String::from).collect(),
        Some(_) => return Err(bad(format!("The kinds are {}", KINDS.join(", ")))),
        None => KINDS.iter().map(|k| k.to_string()).collect(),
    };
    let known = known_of(&app, &me, &kinds).await;
    let all: Vec<Thing> = KINDS.iter().filter_map(|k| known.get(k)).flat_map(|k| k.things.iter().cloned()).collect();
    let words: Vec<String> = text.to_lowercase().split_whitespace().map(String::from).collect();
    let kinds: Vec<&str> = KINDS.iter().filter(|k| known.get(**k).is_some_and(|x| !x.things.is_empty())).copied().collect();
    Ok(Json(json!({ "things": offered(all, &words, me.viewing_only()), "kinds": kinds })))
}

/// The best fits of what can be linked. A viewing-only session is told no name of a hardware: `at` goes before the
/// ranking, or a search for it would tell.
fn offered(mut all: Vec<Thing>, words: &[String], bare: bool) -> Vec<Value> {
    if bare {
        all.iter_mut().for_each(|t| t.at.clear());
    }
    let (found, _) = find::ranked(all, words, THINGS_SHOWN);
    found.into_iter().map(|t| json!({ "kind": t.kind, "id": t.id, "name": t.name, "at": t.at, "off": t.disabled })).collect()
}

/// `GET /api/viewing/forums/about?kind=&id=`: the threads with a link to a thing this user may open.
pub async fn about(State(app): State<App>, Extension(me): Extension<Me>, Query(q): Query<HashMap<String, String>>) -> R {
    not_too_often(&me.user, "forum threads about", THINGS_A_MINUTE)?;
    let kind = q.get("kind").and_then(|k| KINDS.iter().find(|x| **x == k.as_str()).copied());
    let id = q.get("id").map(|v| v.to_lowercase()).unwrap_or_default();
    let gone = || not_found("This thing");
    let kind = kind.ok_or_else(gone)?;
    let known = names_of(&app, &me, &[kind.to_string()].into()).await;
    if !known.get(kind).is_some_and(|k| k.thing(&id).is_some()) {
        return Err(gone());
    }
    let (seer, forums) = readable(&app, &me).await?;
    let of = ids(&forums);
    let found = off(&app, move |s| Ok(s.forum_about(kind, &id, &of))).await?;
    let items = threads_json(&app, &seer.sid, &forums, vec![found]).await?.pop().unwrap_or_default();
    Ok(Json(json!({ "items": items })))
}

/// `GET /api/viewing/forums/notes`: the bell.
pub async fn notes(State(app): State<App>, Extension(me): Extension<Me>) -> R {
    not_too_often(&me.user, "forum notes", THINGS_A_MINUTE)?;
    let (seer, forums) = readable(&app, &me).await?;
    let roles = mine(&app, &me).await;
    let (sid, of) = (seer.sid.clone(), ids(&forums));
    let (news, unread, todos) = off(&app, move |s| {
        s.forum_baseline(&sid);
        let (notes, unread) = s.forum_notes(&sid, &of);
        let news: Vec<_> = notes.into_iter().filter_map(|n| s.forum_post(n.post).map(|p| (n, p.doc))).collect();
        Ok((news, unread, s.forum_todos(&sid, &roles, &of)))
    })
    .await?;
    let kinds = linked(news.iter().map(|(_, doc)| doc).chain(todos.iter().map(|t| &t.post.doc)));
    let look = look(&app, &me, &kinds, false).await;
    let news: Vec<Value> = news.into_iter().map(|(n, mut doc)| {
        show(&mut doc, &look);
        let text = match (n.block, n.item) {
            (Some(block), Some(item)) => model::item_text(&doc, block, item),
            _ => model::excerpt(&doc),
        };
        json!({ "id": n.id, "kind": n.kind, "by": n.who, "time": n.time, "read": n.read, "thread": n.thread, "post": n.post, "forum": n.forum, "title": n.title, "text": text })
    }).collect();
    let todos: Vec<Value> = todos.into_iter().map(|mut t| {
        show(&mut t.post.doc, &look);
        let text = model::item_text(&t.post.doc, t.block, t.item);
        json!({ "post": t.post.id, "thread": t.post.thread, "forum": t.forum, "title": t.title, "by": t.post.name, "time": t.post.created, "block": t.block, "item": t.item, "rev": t.post.rev, "text": text })
    }).collect();
    Ok(Json(json!({ "news": news, "todos": todos, "unread": unread })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct NotesRead {
    ids: Vec<i64>,
    all: bool,
}

/// `POST /api/viewing/forums/notes/read`.
pub async fn notes_read(State(app): State<App>, Extension(me): Extension<Me>, Json(asked): Json<NotesRead>) -> R {
    not_too_often(&me.user, "forum notes marked", READS_A_MINUTE)?;
    if asked.ids.len() > model::NOTES_KEPT as usize {
        return Err(bad(format!("At most {} notes are marked at once.", model::NOTES_KEPT)));
    }
    let sid = me.sid().to_uppercase();
    off(&app, move |s| stored(s.forum_notes_read(&sid, (!asked.all).then_some(&asked.ids[..])))).await?;
    Ok(Json(json!({})))
}

// ---------- the live socket

/// How often a socket asks whether its session still is one and which forums its user reads.
const RECHECK: Duration = Duration::from_secs(20);
const WORD_AT_MOST: usize = 1024;
const TOO_SLOW: &str = "the page took too long";

/// None: the session is over. `Some(None)`: the forums could not be read.
type Reads = Option<Option<HashSet<Uuid>>>;

/// `GET /api/viewing/forums/live`: the service speaks only.
pub async fn live(State(app): State<App>, Extension(me): Extension<Me>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !same_origin(&headers, None, app.secure) {
        return fail(StatusCode::FORBIDDEN, "This request did not come from the page of this service").into_response();
    }
    let sid = me.sid().to_uppercase();
    let Some(seat) = app.forums.seat(&sid) else {
        return fail(StatusCode::TOO_MANY_REQUESTS, format!("At most {} pages of one user follow the forums at once.", model::PAGES_PER_USER)).into_response();
    };
    // Heard from before the forums are read, so that nothing falls between.
    let told = app.forums.subscribe();
    let reads: HashSet<Uuid> = readable(&app, &me).await.map(|(_, f)| ids(&f).into_iter().collect()).unwrap_or_default();
    let token = cookie(&headers);
    let (app_of, me_of) = (app.clone(), me.clone());
    let ask: Ask<Reads> = Arc::new(move || {
        let (app, me, token) = (app_of.clone(), me_of.clone(), token.clone());
        Box::pin(async move {
            if !me.still_signed_in(&app, token.as_deref()) {
                return None;
            }
            Some(readable(&app, &me).await.ok().map(|(_, f)| ids(&f).into_iter().collect()))
        })
    });
    let rid = crate::log::rid();
    let (hub, user) = (app.forums.clone(), me.user.clone());
    ws.max_message_size(WORD_AT_MOST).max_frame_size(WORD_AT_MOST).on_upgrade(move |socket| {
        crate::log::with(rid, async move {
            let _seat = seat;
            serve(hub.enter(), socket, Watcher { user, sid, reads }, told, ask).await
        })
    })
}

/// Who a socket is for, and what they read.
struct Watcher {
    user: String,
    sid: String,
    reads: HashSet<Uuid>,
}

/// What one page is told of a word of the hub: only of forums its user reads, notes only of their own.
fn said(word: &Told, sid: &str, reads: &HashSet<Uuid>) -> Option<Value> {
    let thread = |thread: i64, forum: Uuid, what: &str, post: Option<i64>| reads.contains(&forum).then(|| json!({ "thread": thread, "forum": forum, "what": what, "post": post }));
    match word {
        Told::Forums => None,
        Told::Thread { thread: t, forum, what, post } => thread(*t, *forum, what, *post),
        Told::Moved { thread: t, from, to } => thread(*t, *to, "head", None).or_else(|| thread(*t, *from, "gone", None)),
        Told::Notes(made) => made.iter().find(|(user, _)| user == sid).map(|(_, id)| json!({ "note": id })),
    }
}

async fn serve(mut door: crate::live::Door, socket: WebSocket, mut of: Watcher, mut told: tokio::sync::broadcast::Receiver<Told>, ask: Ask<Reads>) {
    let (sink, mut source) = socket.split();
    let mut page = Browser::new(sink, Duration::from_secs(10));
    let started = Instant::now();
    crate::info!("forums socket open {}", crate::log::kv("user", &of.user));
    let mut check = Recheck::new(ask.clone(), RECHECK * 3);
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + RECHECK, RECHECK);
    let mut heard = Instant::now();
    // The forums changed: the page is told once what its user reads now is known.
    let mut anew = false;
    let reason = loop {
        let word: Option<Value> = tokio::select! {
            word = told.recv() => match word {
                Ok(Told::Forums) => {
                    // Nothing of a forum is said until it is known again whether it may be.
                    of.reads.clear();
                    anew = true;
                    check = Recheck::new(ask.clone(), RECHECK * 3);
                    check.begin();
                    None
                }
                Ok(word) => said(&word, &of.sid, &of.reads),
                Err(RecvError::Lagged(_)) => break TOO_SLOW,
                Err(RecvError::Closed) => break "the service let go of it",
            },
            came = source.next() => match came {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break "the page closed it",
                Some(Ok(_)) => {
                    heard = Instant::now();
                    None
                }
            },
            _ = ping.tick() => {
                if heard.elapsed() > RECHECK * 3 {
                    break "the page no longer answers";
                }
                check.begin();
                if !page.ping().await {
                    break "the page is gone";
                }
                None
            }
            answer = check.answer() => match answer {
                None => {
                    page.close(Some(SIGNED_OUT), &mut source).await;
                    break "the session is over";
                }
                Some(None) => None,
                Some(Some(reads)) => {
                    let changed = anew || reads != of.reads;
                    of.reads = reads;
                    anew = false;
                    changed.then(|| json!({ "forums": true }))
                }
            },
            _ = door.stopping() => {
                page.close(Some(GOING_AWAY), &mut source).await;
                break STOPPING;
            }
        };
        if let Some(word) = word {
            if !page.say(word.to_string()).await {
                break TOO_SLOW;
            }
        }
    };
    crate::info!("forums socket closed {} s={} sent={} {}", crate::log::kv("user", &of.user), started.elapsed().as_secs(), page.sent, crate::log::kv("reason", reason));
}

// ---------- hourly

/// The hourly tidy (`keep_tidy`).
pub(super) async fn tidy(app: &App) {
    let store = app.store.clone();
    let Ok(gone) = tokio::task::spawn_blocking(move || store.forum_tidy(now_ms())).await else {
        crate::error!("the tidying of the forums stopped unexpectedly");
        return;
    };
    for (forum, threads, days) in &gone {
        app.store.audit("", "Forum threads deleted", &format!("{forum}: {}, kept {days} days after the last post", counted(*threads, "thread")), true);
    }
    if !gone.is_empty() {
        app.forums.tell(Told::Forums);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_says_nothing_of_forums_its_user_does_not_read() {
        let (mine, other) = (Uuid::new_v4(), Uuid::new_v4());
        let reads: HashSet<Uuid> = [mine].into();
        let of = |word: Told| said(&word, "S-ME", &reads);
        assert_eq!(of(Told::Thread { thread: 1, forum: other, what: "post", post: Some(2) }), None);
        assert_eq!(of(Told::Thread { thread: 1, forum: mine, what: "post", post: Some(2) }), Some(json!({ "thread": 1, "forum": mine, "what": "post", "post": 2 })));
        assert_eq!(of(Told::Moved { thread: 1, from: mine, to: other }), Some(json!({ "thread": 1, "forum": mine, "what": "gone", "post": null })));
        assert_eq!(of(Told::Moved { thread: 1, from: other, to: mine }), Some(json!({ "thread": 1, "forum": mine, "what": "head", "post": null })));
        assert_eq!(of(Told::Notes(Arc::new(vec![("S-YOU".into(), 3)]))), None);
        assert_eq!(of(Told::Notes(Arc::new(vec![("S-YOU".into(), 3), ("S-ME".into(), 4)]))), Some(json!({ "note": 4 })));
    }

    #[test]
    fn a_windows_group_and_the_accounts_of_services_are_nobody_to_call() {
        let member = |sid: &str, kind: &str| RoleMember { id: String::new(), sid: sid.into(), display_name: sid.into(), account: String::new(), identity_type: kind.into() };
        let role = MilestoneRole { id: "r".into(), name: "R".into(), description: String::new(), role_type: "UserDefined".into() };
        let people = People(vec![(role, vec![member("S-anna", "BasicUser"), member("S-guards", "WindowsGroup"), member("S-1-5-18", "WindowsUser"), member("S-1-5-20", "WindowsUser")])]);
        let forum = Forum { read: vec!["r".into()], ..Default::default() };
        assert_eq!(people.of_roles(&forum).into_keys().collect::<Vec<_>>(), ["S-ANNA"]);
        assert_eq!(people.members("r"), ["S-ANNA"]);
    }

    #[test]
    fn a_name_out_of_what_the_service_holds_is_given_only_to_who_may_see_the_thing() {
        let pair = |id: &str, name: &str| (id.to_string(), name.to_string());
        let held = Names { cameras: vec![pair("C1", "Gate"), pair("c2", "Vault")], hardware: vec![pair("h2", "Cellar box")], recorders: vec![pair("r2", "Site B")], current: true };
        let mut seen = Visible::default();
        seen.cameras.insert("c1".into());
        let name = |known: &Known<Thing>, id: &str| known.thing(id).map(|t| t.name.clone());
        let mine = held_known("camera", &held, Some(&seen), true, false);
        assert_eq!((name(&mine, "c1"), name(&mine, "c2")), (Some("Gate".into()), None));
        assert_eq!(name(&held_known("hardware", &held, Some(&seen), true, false), "h2"), None);
        assert_eq!(name(&held_known("recorder", &held, Some(&seen), true, false), "r2"), None);
        assert_eq!(name(&held_known("camera", &held, None, true, true), "C2"), Some("Vault".into()));
        let mut doc = model::parse(json!([{ "t": "p", "r": [{ "s": "Vault", "e": { "kind": "camera", "id": "c2" } }] }]), &[]).unwrap();
        show(&mut doc, &Look { known: [("camera", Arc::new(mine))].into(), sid: "S-ME".into(), roles: vec![], admin: false, writer: false });
        assert_eq!(serde_json::to_value(&doc).unwrap(), json!([{ "t": "p", "r": [{ "s": "Camera", "e": { "kind": "camera", "keep": 0 } }] }]));
    }

    #[test]
    fn a_picture_over_4096_pixels_a_side_is_refused() {
        // The head of a PNG is all that is read of it.
        let png = |w: u32, h: u32| [&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13][..], b"IHDR", &w.to_be_bytes(), &h.to_be_bytes()].concat();
        assert_eq!(picture_kind(&png(4096, 4096)).ok(), Some("image/png"));
        assert!(picture_kind(&png(4097, 1)).is_err());
        assert!(picture_kind(&png(1, 4097)).is_err());
        assert!(picture_kind(&png(0, 1)).is_err());
    }

    #[test]
    fn a_viewing_only_session_cannot_find_a_thing_by_where_it_is() {
        let things = || vec![Thing::new("camera", "c1", "Gate", "Cellar box")];
        assert!(offered(things(), &["cellar".into()], true).is_empty());
        assert_eq!(offered(things(), &["gate".into()], true), [json!({ "kind": "camera", "id": "c1", "name": "Gate", "at": "", "off": false })]);
        assert_eq!(offered(things(), &["cellar".into()], false)[0]["at"], "Cellar box");
    }
}
