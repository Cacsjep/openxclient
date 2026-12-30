//! What a metadata device recorded, for its page: the packets of the recording server with their XML, newest
//! first, and what each of them holds.
//!
//! A metadata device is asked as a camera is (imageserver.rs, `Client::metadata`): `goto` answers a group of
//! packets (about a second, AGENTS.md 6.12), each an ONVIF `MetadataStream`. One connection per
//! request, with the user's own token; it ends with the answer.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::time::{timeout_at, Instant};

use crate::imageserver::{self, Client, Event};
use crate::live::{self, Live};
use crate::ptz::UserToken;
use crate::recorders::OwnToken;

/// Packets in one answer.
pub(crate) const PAGE: usize = 50;
/// An answer ends at this much XML, however few packets it has then.
pub(crate) const BYTES: usize = 4 * 1024 * 1024;
/// More of one packet is not sent to the page, and not looked into.
pub(crate) const XML_AT_MOST: usize = 512 * 1024;
/// An answer takes at most this long: what was read until then is given.
const WITHIN: Duration = Duration::from_secs(10);
/// How long a recording server may say nothing within one step back (`Back::step`).
const STEP_SILENCE: Duration = Duration::from_secs(20);
/// How many kinds of objects are named of one packet, and how long such a name is.
const KINDS: usize = 12;
const NAME: usize = 40;
/// How many of these requests one user may have under way.
const PER_USER: usize = 2;

pub(crate) const LOCKED: &str = "Milestone does not allow you to play recordings of this time.";

/// Said of a device a recording server has nothing of, after the server's name.
pub(crate) const NOTHING: &str = "gives no metadata of this device.";

static BUSY: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(Mutex::default);

/// A request or a search (metasearch.rs) under way. Dropping it frees its place.
pub struct Seat(String);

impl Seat {
    pub fn take(user: &str) -> Option<Seat> {
        Seat::take_of(user, PER_USER)
    }

    /// `places`: how many of this kind `user` may have under way.
    pub fn take_of(user: &str, places: usize) -> Option<Seat> {
        let user = user.to_lowercase();
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        let n = busy.entry(user.clone()).or_default();
        (*n < places).then(|| {
            *n += 1;
            Seat(user)
        })
    }

    /// Waits up to `within` for a place: who presses one thing after another asks again before the last answer is there.
    pub async fn wait(user: &str, within: Duration) -> Option<Seat> {
        Seat::wait_of(user, PER_USER, within).await
    }

    pub async fn wait_of(user: &str, places: usize, within: Duration) -> Option<Seat> {
        let until = Instant::now() + within;
        loop {
            if let Some(seat) = Seat::take_of(user, places) {
                return Some(seat);
            }
            if Instant::now() >= until {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(n) = busy.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                busy.remove(&self.0);
            }
        }
    }
}

/// What a packet holds: the kinds of objects with their number, and whether it tells an event.
#[derive(Debug, Default, PartialEq)]
pub struct Holds {
    pub objects: Vec<(String, u32)>,
    pub event: bool,
}

/// Names of namespaces in one packet, and attributes in one element. The parser compares each with all others in force: a packet
/// made for it would keep it busy for minutes.
const NAMESPACES: usize = 500;
const ATTRIBUTES: usize = 1000;

/// The XML of a packet, or None when it cannot be read or is none a device would send.
pub fn document(xml: &str) -> Option<roxmltree::Document<'_>> {
    // `<` does not stand inside a value, so what follows one holds no more than its element's attributes and its text.
    if xml.matches("xmlns").count() > NAMESPACES || xml.split('<').any(|part| part.matches('=').count() > ATTRIBUTES) {
        return None;
    }
    roxmltree::Document::parse(xml).ok()
}

/// Reads a packet by the local names, whatever prefix its maker chose. The kind of an object is its most likely
/// `Class`; "Person" and "People" are "Human" as in ONVIF, and an object without a class is "Object". Of several
/// frames in one packet the fullest counts, as they show the same objects. What cannot be read holds nothing.
pub fn holds(xml: &str) -> Holds {
    let Some(doc) = document(xml) else { return Holds::default() };
    let mut out = Holds::default();
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "NotificationMessage" => out.event = true,
            "Frame" => {
                let mut here: Vec<(String, u32)> = vec![];
                for object in node.children().filter(|n| n.is_element() && n.tag_name().name() == "Object") {
                    tally(&mut here, class_of(object), |n| n + 1);
                }
                for (name, n) in here {
                    tally(&mut out.objects, name, |most| most.max(n));
                }
            }
            _ => {}
        }
    }
    out
}

/// Sets the number of a kind from what it was (0 for a new one, as long as there is room for it).
fn tally(list: &mut Vec<(String, u32)>, name: String, set: impl Fn(u32) -> u32) {
    if let Some((_, n)) = list.iter_mut().find(|(known, _)| *known == name) {
        *n = set(*n);
    } else if list.len() < KINDS {
        list.push((name, set(0)));
    }
}

pub(crate) fn class_of(object: roxmltree::Node) -> String {
    let mut best: Option<(f32, &str)> = None;
    for class in object.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Class") {
        for kind in class.descendants().filter(|n| n.is_element() && n.tag_name().name() == "Type") {
            let Some(text) = kind.text().map(str::trim).filter(|t| !t.is_empty()) else { continue };
            // An attribute of the type, or an element beside it (the `ClassCandidate` of older ONVIF).
            let beside = || kind.parent()?.children().find(|n| n.tag_name().name() == "Likelihood")?.text();
            let likely = kind.attribute("Likelihood").or_else(beside).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
            if best.is_none_or(|(most, _)| likely > most) {
                best = Some((likely, text));
            }
        }
    }
    match best {
        Some((_, name)) if ["person", "people", "human"].contains(&name.to_lowercase().as_str()) => "Human".into(),
        Some((_, name)) => name.chars().take(NAME).collect(),
        None => "Object".into(),
    }
}

/// The XML of a packet's bytes, at most `XML_AT_MOST` of them, and whether that cut it.
pub(crate) fn xml_of(data: &[u8]) -> (String, bool) {
    let text = String::from_utf8_lossy(&data[..data.len().min(XML_AT_MOST)]);
    (text.trim_start_matches('\u{feff}').trim_end_matches('\0').trim().to_string(), data.len() > XML_AT_MOST)
}

/// One recorded packet as the page gets it.
fn packet(time: i64, data: &[u8]) -> Value {
    let (text, cut) = xml_of(data);
    let held = if cut { Holds::default() } else { holds(&text) };
    json!({ "time": time, "size": data.len(), "xml": text, "cut": cut, "event": held.event, "objects": held.objects })
}

async fn connect(live: &Live, token: &UserToken, device: &str) -> Result<Client, String> {
    let r = live.place_of("metadata", device).await.map_err(|(_, text)| text)?.recorder;
    let own = OwnToken::get(token).await?;
    let (addresses, _) = live.recorders.addresses(&r).await?;
    let io = imageserver::dial(&addresses, &r.host, r.tls, live.recorders.trust(), live.pace.dial).await.map_err(|e| {
        live.forget(device);
        crate::recorders::unreachable(&r.name, &r.uri, e.timed_out, &e.why)
    })?;
    let mut client = Client::metadata(io, device);
    match client.connect(&own.token).await {
        Ok(Ok(())) => Ok(client),
        Ok(Err(reason)) => {
            if live::token_trouble(&reason) {
                own.refused().await;
            }
            Err(format!("{} refused the metadata: {}.", r.name, reason.replace(&own.token, "<token>").trim_end_matches('.')))
        }
        // [M] 2026 R2: a recording server closes the connection, after 5 s and without a word, for a device it has no data of.
        Err(_) => Err(format!("{} {NOTHING}", r.name)),
    }
}

/// Reads a metadata device backwards, a group of packets at a time.
pub(crate) struct Back {
    client: Client,
    asked: i64,
    reached: i64,
}

/// One group: its packets newest first, the time of the group before it, its own time, and whether nothing older follows.
pub(crate) struct Step {
    pub packets: Vec<(i64, bytes::Bytes)>,
    pub prev: i64,
    pub current: i64,
    pub over: bool,
}

impl Back {
    /// Begins with the group that has what was recorded before `before`.
    pub async fn open(live: &Live, token: &UserToken, device: &str, before: i64) -> Result<Back, String> {
        Ok(Back { client: connect(live, token, device).await?, asked: before - 1, reached: i64::MAX })
    }

    /// The next older group, for a reading down to `oldest`. None: the user's role may not play it.
    pub async fn step(&mut self, oldest: i64) -> Result<Option<Step>, String> {
        let id = self.client.goto(u64::try_from(self.asked).unwrap_or(0)).await?;
        // Who calls gives the whole step less time than this (`page`, the search, the boxes): theirs is the limit.
        let group = self.client.group(id, STEP_SILENCE).await?.ok_or(imageserver::SILENT)?;
        if group.locked {
            return Ok(None);
        }
        let time_of = |ms: u64| i64::try_from(ms).unwrap_or(i64::MAX);
        let mut packets: Vec<(i64, bytes::Bytes)> = group.pictures.into_iter().filter_map(|p| if let Event::Metadata { timestamp_ms, data } = p { Some((time_of(timestamp_ms), data)) } else { None }).collect();
        packets.sort_by_key(|(time, _)| *time);
        packets.reverse();
        let (prev, current) = (time_of(group.prev), time_of(group.current));
        // The first recording names itself as the one before it, or none.
        let over = prev == 0 || prev >= current || current >= self.reached || current <= oldest;
        (self.asked, self.reached) = (prev, current);
        Ok(Some(Step { packets, prev, current, over }))
    }
}

/// The packets recorded before a time (not at it) and not before `oldest`, newest first. `older` is the time to ask
/// with for those that follow, null when there are none in this span.
pub async fn page(live: &Live, token: &UserToken, device: &str, before: i64, oldest: i64) -> Result<Value, String> {
    let until = Instant::now() + WITHIN;
    let late = || imageserver::SILENT.to_string();
    let mut back = timeout_at(until, Back::open(live, token, device, before)).await.map_err(|_| late())??;
    let mut out: Vec<Value> = vec![];
    let (mut last, mut bytes) = (before, 0usize);
    let given = |out: Vec<Value>, older: Option<i64>| Ok(json!({ "packets": out, "older": older }));
    loop {
        let step = match timeout_at(until, back.step(oldest)).await.map_err(|_| late()).and_then(|r| r) {
            Ok(step) => step,
            // What is there is worth more than why there is no more: asking on from it says so.
            Err(_) if !out.is_empty() => return given(out, Some(last)),
            Err(said) => return Err(said),
        };
        let Some(step) = step else { return if out.is_empty() { Err(LOCKED.into()) } else { given(out, Some(last)) } };
        let edge = last;
        for (time, data) in step.packets.into_iter().filter(|(time, _)| *time < edge && *time >= oldest) {
            // Packets of one millisecond stay together: the next answer begins before it.
            if time != last && (out.len() >= PAGE || bytes >= BYTES) {
                return given(out, Some(last));
            }
            bytes += data.len().min(XML_AT_MOST);
            last = time;
            out.push(packet(time, &data));
        }
        if step.over {
            return given(out, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::tests::{bench, own, METADATA};

    fn frame(objects: &str) -> String {
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><tt:MetadataStream xmlns:tt=\"http://www.onvif.org/ver10/schema\"><tt:VideoAnalytics><tt:Frame UtcTime=\"2026-12-20T11:57:24Z\">{objects}</tt:Frame></tt:VideoAnalytics></tt:MetadataStream>")
    }

    fn object(class: &str) -> String {
        format!("<tt:Object ObjectId=\"1\"><tt:Appearance><tt:Shape/>{class}</tt:Appearance></tt:Object>")
    }

    fn named(list: &[(&str, u32)]) -> Vec<(String, u32)> {
        list.iter().map(|(name, n)| (name.to_string(), *n)).collect()
    }

    #[test]
    fn the_objects_of_a_packet_are_counted_by_their_most_likely_class() {
        let human = object("<tt:Class><tt:Type Likelihood=\"0.9\">Human</tt:Type><tt:Type Likelihood=\"0.2\">Vehicle</tt:Type></tt:Class>");
        let person = object("<tt:Class><tt:ClassCandidate><tt:Type>Vehicle</tt:Type><tt:Likelihood>0.1</tt:Likelihood></tt:ClassCandidate><tt:ClassCandidate><tt:Type>Person</tt:Type><tt:Likelihood>0.8</tt:Likelihood></tt:ClassCandidate></tt:Class>");
        // The type of a vehicle is not its class.
        let car = object("<tt:Class><tt:Type Likelihood=\"0.7\">Vehicle</tt:Type></tt:Class><tt:VehicleInfo><tt:Type Likelihood=\"0.99\">Car</tt:Type></tt:VehicleInfo>");
        let said = holds(&frame(&[human, person, car, object("")].concat()));
        assert_eq!(said, Holds { objects: named(&[("Human", 2), ("Vehicle", 1), ("Object", 1)]), event: false });
        assert_eq!(holds(&frame("")), Holds::default());
    }

    #[test]
    fn the_frames_of_one_packet_show_the_same_objects_and_an_event_is_told() {
        let two = "<m><VideoAnalytics><Frame><Object/></Frame><Frame><Object/><Object/></Frame></VideoAnalytics><Event><w:NotificationMessage xmlns:w=\"b-2\"/></Event></m>";
        assert_eq!(holds(two), Holds { objects: named(&[("Object", 2)]), event: true });
    }

    #[test]
    fn xml_that_cannot_be_read_is_still_shown_and_a_huge_packet_is_cut() {
        for broken in ["", "<a>", "no xml", "<!DOCTYPE a [<!ENTITY b \"c\">]><a>&b;</a>"] {
            let p = packet(7, broken.as_bytes());
            assert_eq!((&p["xml"], &p["objects"], &p["event"]), (&json!(broken), &json!([]), &json!(false)));
        }
        assert_eq!(packet(7, b"\xEF\xBB\xBF<a/>\n\0")["xml"], "<a/>");
        // Cut in the middle of a letter.
        let p = packet(7, "é".repeat(XML_AT_MOST).split_at(1 + XML_AT_MOST / 2 * 2 + 1).0.as_bytes());
        assert_eq!((&p["cut"], p["xml"].as_str().unwrap().len() <= XML_AT_MOST + 2), (&json!(true), true));
        let many: String = (0..100).map(|n| object(&format!("<tt:Class><tt:Type>Kind {n}{}</tt:Type></tt:Class>", "x".repeat(99)))).collect();
        let held = holds(&frame(&many));
        assert!(held.objects.len() == KINDS && held.objects.iter().all(|(name, _)| name.chars().count() == NAME));
    }

    #[test]
    fn a_user_has_two_requests_under_way_and_no_third() {
        let (one, two) = (Seat::take("Seat-Test"), Seat::take("seat-test"));
        assert!(one.is_some() && two.is_some() && Seat::take("seat-test").is_none() && Seat::take("another").is_some());
        drop(one);
        assert!(Seat::take("seat-test").is_some());
    }

    #[tokio::test]
    async fn who_waits_for_a_place_gets_the_one_that_is_given_back_or_none() {
        let (one, _two) = (Seat::take("Wait-Test").unwrap(), Seat::take("wait-test").unwrap());
        assert!(Seat::wait("wait-test", Duration::from_millis(120)).await.is_none());
        let (got, ()) = tokio::join!(Seat::wait("wait-test", Duration::from_secs(5)), async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            drop(one);
        });
        assert!(got.is_some());
    }

    fn times(page: &Value) -> Vec<i64> {
        page["packets"].as_array().unwrap().iter().map(|p| p["time"].as_i64().unwrap()).collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_packets_come_newest_first_and_go_on_where_the_page_before_ended() {
        let b = bench(crate::live::Limits::default()).await;
        // 13 groups of 10 packets, 100 ms apart, and two of the same millisecond where a page ends.
        let mut groups: Vec<Vec<u64>> = (0..13u64).map(|g| (0..10).map(|n| 10_000 + g * 1000 + n * 100).collect()).collect();
        groups[8][1] = groups[8][0];
        b.fake.set(|s| s.packets = groups.clone());
        let token = own(&b.live.recorders);
        let first = page(&b.live, &token, METADATA, 1_000_000, 0).await.unwrap();
        let all: Vec<i64> = groups.concat().into_iter().rev().map(|t| t as i64).collect();
        assert_eq!(times(&first), all[..50]);
        assert!(b.fake.get(|s| s.connects[0].contains(METADATA) && !s.connects[0].contains("privacymask")));
        let mut got = times(&first);
        let mut older = first["older"].as_i64();
        while let Some(before) = older {
            let next = page(&b.live, &token, METADATA, before, 0).await.unwrap();
            got.extend(times(&next));
            older = next["older"].as_i64();
        }
        assert_eq!(got, all, "every packet once");
        assert_eq!(first["packets"][0]["objects"], json!([["Human", 1]]));
        // Nothing from before the span, and nothing at all from before the first recording.
        let span = page(&b.live, &token, METADATA, 1_000_000, 21_500).await.unwrap();
        assert_eq!((times(&span), &span["older"]), (all.iter().copied().filter(|t| *t >= 21_500).collect(), &Value::Null));
        assert_eq!(page(&b.live, &token, METADATA, 5_000, 0).await.unwrap(), json!({ "packets": [], "older": null }));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_time_limit_of_a_role_and_a_device_without_data_are_said() {
        let b = bench(crate::live::Limits::default()).await;
        let token = own(&b.live.recorders);
        assert_eq!(page(&b.live, &token, METADATA, 50_000, 0).await.unwrap_err(), "Recorder gives no metadata of this device.");
        b.fake.set(|s| (s.packets, s.locked_before) = (vec![vec![10_000], vec![20_000]], 15_000));
        assert_eq!(page(&b.live, &token, METADATA, 12_000, 0).await.unwrap_err(), LOCKED);
        // What may be played is given; asking on says why there is no more.
        let part = page(&b.live, &token, METADATA, 50_000, 0).await.unwrap();
        assert_eq!((times(&part), &part["older"]), (vec![20_000], &json!(20_000)));
    }
}
