//! The XRules node "Metadata arrives" (xrules.rs): what it is stored as, its check, whether one packet of a metadata
//! device matches it, and what it remembers from one packet to the next. Only data and logic, as xrules.rs: the engine
//! follows the devices and hands in the parsed packets (`metadata::document`) and their times.
//!
//! An item is one object of a video analytics frame, or one notification of the chosen topic. Everything is read by
//! local names: every maker chooses its own prefixes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::metadata;
use crate::xhttp::{self, Picked, BUILT_IN, PICKS_AT_MOST, PICK_NAME_AT_MOST};
use crate::xrules::as_number;

pub const WHERE_AT_MOST: usize = 4;
pub const PATH_AT_MOST: usize = 300;
pub const STEPS_AT_MOST: usize = 16;
pub const VALUE_AT_MOST: usize = 200;
/// A topic, stored and listed: one that is longer is not offered, as cut it would match nothing.
pub const TOPIC_AT_MOST: usize = 300;
const DEVICE_NAME_AT_MOST: usize = 200;
/// "When it begins": a match this long after the last one is a new beginning.
pub const GAP_MS: i64 = 5000;
/// Children looked at for one packet by all paths of a node together: a packet made to be slow says nothing.
const VISITS_AT_MOST: usize = 10_000;
/// Kinds named of one packet.
const KINDS_AT_MOST: usize = 100;

/// What a node reads of a packet.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum What {
    #[default]
    Object,
    Event,
}

/// When a match starts the rule.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Fires {
    /// A match when the last one was more than `GAP_MS` ago.
    #[default]
    Begins,
    /// The picked values differ from those of the last match.
    Change,
    Always,
}

/// How a condition holds the values of its path against its own.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Is {
    #[default]
    #[serde(rename = "is")]
    Same,
    Not,
    Contains,
    Above,
    Below,
    There,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Condition {
    pub path: String,
    pub is: Is,
    pub value: String,
}

/// A value the node picks of the item that matched.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Taken {
    pub name: String,
    pub path: String,
}

/// The parameters of a "Metadata arrives" node.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Watch {
    /// The id of the metadata device; empty: a draft.
    pub device: String,
    /// What the page showed when the device was chosen, for the log and the run.
    #[serde(rename = "deviceName")]
    pub device_name: String,
    pub what: What,
    /// Of `event` only.
    pub topic: String,
    pub r#where: Vec<Condition>,
    pub picks: Vec<Taken>,
    pub fires: Fires,
}

/// What a packet says to a node: the values of the first item that meets every condition, in the order of the picks. An
/// event that only tells how things stand gives way to one that happened.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub values: Vec<Picked>,
    /// An event that tells how things stand, not that something happened.
    pub initialized: bool,
}

/// What is remembered of a node from one packet to the next.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// "When it begins": the time of the last match.
    last: Option<i64>,
    /// "When a value changes": the values of the last match.
    picked: Option<Vec<Picked>>,
}

impl Memory {
    /// Whether this match starts the rule; remembers it. `time_ms` is the packet's.
    pub fn starts(&mut self, fires: Fires, time_ms: i64, found: &Match) -> bool {
        match fires {
            Fires::Always => !found.initialized,
            Fires::Begins => {
                if found.initialized {
                    return false;
                }
                // Either way: a clock that is set back would else keep the rule still until it has caught up.
                let begins = self.last.is_none_or(|last| time_ms.saturating_sub(last).saturating_abs() > GAP_MS);
                self.last = Some(time_ms);
                begins
            }
            // The first reading is no change; one that tells how things stand is a reading.
            Fires::Change => {
                let changed = self.picked.as_ref().is_some_and(|picked| *picked != found.values);
                self.picked = Some(found.values.clone());
                changed && !found.initialized
            }
        }
    }
}

// ---------- the paths

/// One step of a path: the local name of a child, and an attribute it must have.
struct Step<'a> {
    name: &'a str,
    has: Option<(&'a str, &'a str)>,
}

/// Steps from an item down, and the attribute that is taken at the end; without one, the element's own text.
struct Path<'a> {
    steps: Vec<Step<'a>>,
    attribute: Option<&'a str>,
}

/// What is left of `VISITS_AT_MOST`.
struct Budget {
    left: usize,
    over: bool,
}

/// A local name at the start of `text`, and what follows it.
fn name_of(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))).unwrap_or(text.len());
    text.split_at_checked(end)
}

impl<'a> Path<'a> {
    /// A path such as `Data/SimpleItem[Name="text"]/@Value`; none: it is not one.
    fn read(text: &'a str) -> Option<Path<'a>> {
        if text.chars().count() > PATH_AT_MOST || text.chars().any(char::is_control) {
            return None;
        }
        let mut path = Path { steps: vec![], attribute: None };
        let mut rest = text;
        // Every turn takes a step or ends; an empty text has no name.
        for _ in 0..STEPS_AT_MOST {
            if let Some(after) = rest.strip_prefix('@') {
                let (name, after) = name_of(after)?;
                path.attribute = Some(name);
                return after.is_empty().then_some(path);
            }
            let (name, mut after) = name_of(rest)?;
            let mut has = None;
            if let Some(inside) = after.strip_prefix('[') {
                let (attribute, value) = name_of(inside)?;
                // Up to the next quote, so a value may hold `/` and `]`.
                let (value, end) = value.strip_prefix("=\"")?.split_once('"')?;
                after = end.strip_prefix(']')?;
                has = Some((attribute, value));
            }
            path.steps.push(Step { name, has });
            if after.is_empty() {
                return Some(path);
            }
            rest = after.strip_prefix('/')?;
        }
        None
    }

    /// Hands every value the path has below `item` to `found`, in document order, until it says it has enough.
    fn values(&self, item: roxmltree::Node, budget: &mut Budget, found: &mut dyn FnMut(&str) -> bool) {
        walk(item, &self.steps, self.attribute, budget, found);
    }
}

/// Whether to stop. It goes no deeper than the path has steps.
fn walk(node: roxmltree::Node, steps: &[Step], attribute: Option<&str>, budget: &mut Budget, found: &mut dyn FnMut(&str) -> bool) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        let value = match attribute {
            Some(wanted) => node.attributes().find(|a| a.name() == wanted).map(|a| a.value()),
            None => node.text(),
        };
        return value.map(str::trim).filter(|v| !v.is_empty()).is_some_and(found);
    };
    for child in node.children() {
        let Some(left) = budget.left.checked_sub(1) else {
            budget.over = true;
            return true;
        };
        budget.left = left;
        let named = child.is_element() && child.tag_name().name() == step.name && step.has.is_none_or(|(name, value)| child.attributes().any(|a| a.name() == name && a.value() == value));
        if named && walk(child, rest, attribute, budget, found) {
            return true;
        }
    }
    false
}

impl Condition {
    /// Whether one of the values of its path holds; of `not`, whether none is its value.
    fn holds(&self, path: &Path, item: roxmltree::Node, budget: &mut Budget) -> bool {
        let wanted = self.value.to_lowercase();
        let number = as_number(&self.value);
        let mut one = false;
        path.values(item, budget, &mut |v| {
            one = match self.is {
                Is::Same | Is::Not => v.to_lowercase() == wanted,
                Is::Contains => v.to_lowercase().contains(&wanted),
                Is::Above => matches!((as_number(v), number), (Some(v), Some(n)) if v > n),
                Is::Below => matches!((as_number(v), number), (Some(v), Some(n)) if v < n),
                Is::There => true,
            };
            one
        });
        if self.is == Is::Not { !one } else { one }
    }
}

// ---------- the items of a packet

fn named<'a, 'input: 'a>(node: roxmltree::Node<'a, 'input>, name: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// The frames of a packet. Only where ONVIF has them, so no item lies inside another and none is read twice.
fn frames<'a, 'input: 'a>(doc: &'a roxmltree::Document<'input>) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    named(doc.root_element(), "VideoAnalytics").flat_map(|analytics| named(analytics, "Frame"))
}

fn notifications<'a, 'input: 'a>(doc: &'a roxmltree::Document<'input>) -> impl Iterator<Item = roxmltree::Node<'a, 'input>> {
    named(doc.root_element(), "Event").flat_map(|event| named(event, "NotificationMessage"))
}

fn topic_of<'a, 'input: 'a>(notification: roxmltree::Node<'a, 'input>) -> Option<&'a str> {
    named(notification, "Topic").next().and_then(|topic| topic.text()).map(str::trim)
}

fn initialized(notification: roxmltree::Node) -> bool {
    named(notification, "Message").flat_map(|outer| named(outer, "Message")).any(|m| m.attribute("PropertyOperation") == Some("Initialized"))
}

/// What one packet holds, for the list of what a device sends: ("object", "Human"), ("object", "") without a class,
/// ("event", the topic); each once with its number. Of several frames the fullest counts, as they show the same
/// objects (`metadata::holds`).
pub fn holds(doc: &roxmltree::Document) -> Vec<(What, String, u32)> {
    let mut out = vec![];
    for frame in frames(doc) {
        let mut here = vec![];
        for object in named(frame, "Object") {
            let class = metadata::class_of(object);
            // `metadata::class_of` calls an object without a class "Object".
            tally(&mut here, What::Object, if class == "Object" { "" } else { &class }, |n| n + 1);
        }
        for (what, name, n) in here {
            tally(&mut out, what, &name, |most| most.max(n));
        }
    }
    for topic in notifications(doc).filter_map(topic_of).filter(|t| !t.is_empty() && t.chars().count() <= TOPIC_AT_MOST) {
        tally(&mut out, What::Event, topic, |n| n + 1);
    }
    out
}

/// Sets the number of a kind from what it was (0 for a new one, as long as there is room for it).
fn tally(list: &mut Vec<(What, String, u32)>, what: What, name: &str, set: impl Fn(u32) -> u32) {
    if let Some((_, _, n)) = list.iter_mut().find(|(w, known, _)| *w == what && known == name) {
        *n = set(*n);
    } else if list.len() < KINDS_AT_MOST {
        list.push((what, name.to_string(), set(0)));
    }
}

// ---------- the node

impl Watch {
    pub fn tidy_and_check(&mut self, node: &str) -> Result<(), String> {
        self.device = self.device.trim().to_string();
        if !self.device.is_empty() {
            // In its one spelling, so two of them are compared as text.
            self.device = Uuid::parse_str(&self.device).map_err(|_| format!("The metadata device of \"{node}\" is not valid."))?.to_string();
        }
        // Only shown: a long name is cut, never a reason not to save.
        self.device_name = self.device_name.trim().chars().filter(|c| !c.is_control()).take(DEVICE_NAME_AT_MOST).collect();
        match self.what {
            What::Object => self.topic.clear(),
            What::Event => {
                self.topic = self.topic.trim().to_string();
                if self.topic.chars().count() > TOPIC_AT_MOST || self.topic.chars().any(char::is_control) {
                    return Err(format!("The topic of \"{node}\" is at most {TOPIC_AT_MOST} characters, on one line."));
                }
            }
        }
        for condition in &mut self.r#where {
            condition.path = condition.path.trim().to_string();
            condition.value = if condition.is == Is::There { String::new() } else { condition.value.trim().to_string() };
        }
        for pick in &mut self.picks {
            pick.name = pick.name.trim().to_string();
            pick.path = pick.path.trim().to_string();
        }
        // A row added and left empty says nothing.
        self.r#where.retain(|c| !(c.path.is_empty() && c.value.is_empty()));
        self.picks.retain(|p| !(p.name.is_empty() && p.path.is_empty()));
        if self.r#where.len() > WHERE_AT_MOST {
            return Err(format!("\"{node}\" has at most {WHERE_AT_MOST} conditions."));
        }
        if self.picks.len() > PICKS_AT_MOST {
            return Err(format!("\"{node}\" picks at most {PICKS_AT_MOST} values."));
        }
        let paths = self.r#where.iter().map(|c| &c.path).chain(self.picks.iter().map(|p| &p.path));
        // An empty one is a draft; `lacks` asks for it.
        if paths.filter(|p| !p.is_empty()).any(|p| Path::read(p).is_none()) {
            return Err(format!("A path of \"{node}\" is written like Appearance/Class/Type or Data/SimpleItem[Name=\"text\"]/@Value, at most {PATH_AT_MOST} characters and {STEPS_AT_MOST} steps."));
        }
        if self.r#where.iter().any(|c| c.value.chars().count() > VALUE_AT_MOST || c.value.chars().any(char::is_control)) {
            return Err(format!("The value of a condition of \"{node}\" is at most {VALUE_AT_MOST} characters, on one line."));
        }
        let mut names = std::collections::HashSet::new();
        for pick in self.picks.iter().filter(|p| !p.name.is_empty()) {
            if !xhttp::pick_name_ok(&pick.name) {
                return Err(format!("A value of \"{node}\" has a name that cannot be used: a letter, then letters, digits and underscores, at most {PICK_NAME_AT_MOST}, and none of point, {}.", BUILT_IN.join(", ")));
            }
            if !names.insert(pick.name.as_str()) {
                return Err(format!("\"{node}\" picks two values called “{}”.", pick.name));
            }
        }
        Ok(())
    }

    /// The first thing still to be chosen or written; a node that lacks nothing is followed.
    pub fn lacks(&self) -> Option<&'static str> {
        if self.device.is_empty() {
            return Some("a metadata device");
        }
        if self.what == What::Event && self.topic.is_empty() {
            return Some("a topic");
        }
        if self.r#where.iter().any(|c| c.path.is_empty()) {
            return Some("a path for each condition");
        }
        if self.r#where.iter().any(|c| c.is != Is::There && c.value.is_empty()) {
            return Some("a value for each condition");
        }
        if self.picks.iter().any(|p| p.name.is_empty() || p.path.is_empty()) {
            return Some("a path for each value it picks");
        }
        (self.fires == Fires::Change && self.picks.is_empty()).then_some("a value it picks, to start when one changes")
    }

    /// The first item of a packet that meets every condition, with the values picked of it.
    pub fn matched(&self, doc: &roxmltree::Document) -> Option<Match> {
        // Read once for the whole packet, not for each item. A path that is none holds nothing.
        let conditions: Vec<(&Condition, Option<Path>)> = self.r#where.iter().map(|c| (c, Path::read(&c.path))).collect();
        let picks: Vec<(&str, Option<Path>)> = self.picks.iter().map(|p| (p.name.as_str(), Path::read(&p.path))).collect();
        let mut budget = Budget { left: VISITS_AT_MOST, over: false };
        let objects = (self.what == What::Object).then(|| frames(doc).flat_map(|frame| named(frame, "Object")));
        let events = (self.what == What::Event).then(|| notifications(doc).filter(|n| topic_of(*n) == Some(self.topic.as_str())));
        let mut standing = None;
        for item in objects.into_iter().flatten().chain(events.into_iter().flatten()) {
            let meets = conditions.iter().all(|(condition, path)| path.as_ref().is_some_and(|path| condition.holds(path, item, &mut budget)));
            // Half read, "is not" would hold: nothing is said at all.
            if budget.over {
                return None;
            }
            if !meets {
                continue;
            }
            let values: Vec<Picked> = picks
                .iter()
                .map(|(name, path)| {
                    let mut first = None;
                    if let Some(path) = path {
                        path.values(item, &mut budget, &mut |v| {
                            first = Some(xhttp::picked(v));
                            true
                        });
                    }
                    (name.to_string(), first)
                })
                .collect();
            if budget.over {
                return None;
            }
            let found = Match { values, initialized: self.what == What::Event && initialized(item) };
            if !found.initialized {
                return Some(found);
            }
            standing.get_or_insert(found);
        }
        standing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DEVICE: &str = "11111111-2222-3333-4444-555555555555";

    fn stream(body: &str) -> String {
        format!("<tt:MetadataStream xmlns:tt=\"http://www.onvif.org/ver10/schema\" xmlns:wsnt=\"w\">{body}</tt:MetadataStream>")
    }

    fn frame(objects: &str) -> String {
        stream(&format!("<tt:VideoAnalytics><tt:Frame UtcTime=\"2026-12-29T08:30:07Z\">{objects}</tt:Frame></tt:VideoAnalytics>"))
    }

    fn object(id: u32, class: &str, likely: &str) -> String {
        format!("<tt:Object ObjectId=\"{id}\"><tt:Appearance><tt:Class><tt:Type Likelihood=\"{likely}\">{class}</tt:Type></tt:Class></tt:Appearance></tt:Object>")
    }

    fn event(topic: &str, operation: &str, items: &str) -> String {
        format!("<tt:Event><wsnt:NotificationMessage><wsnt:Topic Dialect=\"d\"> {topic} </wsnt:Topic><wsnt:Message><tt:Message PropertyOperation=\"{operation}\"><tt:Data>{items}</tt:Data></tt:Message></wsnt:Message></wsnt:NotificationMessage></tt:Event>")
    }

    fn watch(body: serde_json::Value) -> Watch {
        serde_json::from_value(body).unwrap()
    }

    fn said(watch: &Watch, xml: &str) -> Option<Match> {
        watch.matched(&metadata::document(xml).unwrap())
    }

    fn values(watch: &Watch, xml: &str) -> Vec<Option<String>> {
        said(watch, xml).unwrap().values.into_iter().map(|(_, v)| v).collect()
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_string())
    }

    fn picking(paths: &[&str]) -> Watch {
        watch(json!({ "picks": paths.iter().enumerate().map(|(n, p)| json!({ "name": format!("v{n}"), "path": p })).collect::<Vec<_>>() }))
    }

    #[test]
    fn a_path_goes_by_local_names_and_takes_an_attribute_or_the_text() {
        let xml = frame(&object(9, " Human ", "0.57"));
        let w = picking(&["@ObjectId", "Appearance/Class/Type", "Appearance/Class/Type/@Likelihood", "Appearance", "Appearance/Nothing", "Appearance/Class/Type[Likelihood=\"0.57\"]", "Appearance/Class/Type[Likelihood=\"1\"]"]);
        assert_eq!(values(&w, &xml), [some("9"), some("Human"), some("0.57"), None, None, some("Human"), None]);
    }

    #[test]
    fn a_predicate_value_may_hold_slashes_brackets_and_spaces() {
        let xml = stream(&event("t", "Changed", "<tt:SimpleItem Name=\"a/b] c\" Value=\"one\"/><tt:SimpleItem Name=\"text\" Value=\"ABC123\"/>"));
        let mut w = picking(&["Message/Message/Data/SimpleItem[Name=\"a/b] c\"]/@Value", "Message/Message/Data/SimpleItem[Name=\"text\"]/@Value", "Message/Message/Data/SimpleItem/@Value"]);
        (w.what, w.topic) = (What::Event, "t".to_string());
        assert_eq!(values(&w, &xml), [some("one"), some("ABC123"), some("one")]);
    }

    #[test]
    fn what_is_no_path_is_refused() {
        let long = "a/".repeat(STEPS_AT_MOST) + "a";
        let wide = "a".repeat(PATH_AT_MOST + 1);
        for bad in ["a/", "/a", "a//b", "@", "@a/b", "a/@b/c", "a b", "1a", "a[b]", "a[b=c]", "a[b=\"c\"", "a[b=\"c\"]d", "a[b=\"c\"d\"]", "a[1]", "a:b", &long, &wide] {
            assert!(Path::read(bad).is_none(), "{bad}");
        }
        assert!(Path::read("").is_none());
        let most = "a/".repeat(STEPS_AT_MOST - 1) + "@a";
        assert!(Path::read(&most).is_some() && Path::read("_a.b-c[d=\"\"]").is_some());
    }

    #[test]
    fn every_value_of_a_path_is_tried_by_every_relation() {
        let xml = frame("<tt:Object ObjectId=\"1\"><c><t>Red Car</t><t>Blue</t></c><n>7.5</n></tt:Object>");
        let holds = |path: &str, is: &str, value: &str| said(&watch(json!({ "where": [{ "path": path, "is": is, "value": value }] })), &xml).is_some();
        assert!(holds("c/t", "is", "blue") && holds("c/t", "is", "RED CAR") && !holds("c/t", "is", "Red"));
        assert!(holds("c/t", "not", "green") && !holds("c/t", "not", "BLUE") && holds("c/missing", "not", "blue"));
        assert!(holds("c/t", "contains", "d c") && !holds("c/t", "contains", "green"));
        assert!(holds("n", "above", "7") && !holds("n", "above", "7.5") && holds("n", "below", "8") && !holds("n", "below", "x") && !holds("c/t", "above", "0"));
        assert!(holds("c/t", "there", "") && !holds("c", "there", "") && !holds("x", "there", ""));
        let both = watch(json!({ "where": [{ "path": "n", "is": "there" }, { "path": "c/t", "value": "green" }] }));
        assert_eq!(said(&both, &xml), None, "all conditions hold");
    }

    #[test]
    fn the_first_object_that_meets_every_condition_is_the_match() {
        let xml = frame(&[object(1, "Vehicle", "0.9"), object(2, "Human", "0.3"), object(3, "Human", "0.9")].concat());
        let w = watch(json!({ "where": [{ "path": "Appearance/Class/Type", "value": "human" }], "picks": [{ "name": "id", "path": "@ObjectId" }] }));
        assert_eq!(said(&w, &xml), Some(Match { values: vec![("id".to_string(), some("2"))], initialized: false }));
        assert_eq!(said(&w, &frame(&object(1, "Vehicle", "0.9"))), None);
        let any = watch(json!({}));
        assert_eq!(said(&any, &frame("")), None);
        assert!(said(&any, &xml).is_some() && said(&any, &stream(&event("t", "Changed", ""))).is_none());
    }

    #[test]
    fn an_event_is_an_item_of_its_topic_and_says_when_it_only_tells_how_things_stand() {
        let w = watch(json!({ "what": "event", "topic": "tns:a/Plates" }));
        let found = |topic: &str, operation: &str| said(&w, &stream(&event(topic, operation, "")));
        assert_eq!(found("tns:a/Plates", "Changed"), Some(Match { values: vec![], initialized: false }));
        assert!(found("tns:a/Plates", "Initialized").unwrap().initialized);
        assert_eq!((found("tns:a/Other", "Changed"), said(&w, &frame(&object(1, "Human", "1")))), (None, None));
    }

    #[test]
    fn an_event_that_happened_is_found_behind_one_that_only_tells_how_things_stand() {
        let w = watch(json!({ "what": "event", "topic": "t" }));
        let both = [event("t", "Initialized", ""), event("t", "Changed", "")].concat();
        assert!(!said(&w, &stream(&both)).unwrap().initialized);
    }

    #[test]
    fn a_picked_value_is_one_line_and_cut() {
        let xml = frame(&format!("<tt:Object ObjectId=\"a&#10;b\"><t>{}</t></tt:Object>", "x".repeat(1000)));
        assert_eq!(values(&picking(&["@ObjectId", "t"]), &xml), [some("a b"), some(&"x".repeat(xhttp::PICKED_AT_MOST))]);
    }

    fn found(value: &str, initialized: bool) -> Match {
        Match { values: vec![("v".to_string(), Some(value.to_string()))], initialized }
    }

    #[test]
    fn when_it_begins_starts_again_only_after_a_pause() {
        let mut memory = Memory::default();
        let mut at = |time: i64, initialized: bool| memory.starts(Fires::Begins, time, &found("a", initialized));
        assert!(!at(100, true), "how things stand does not count");
        assert!(at(200, false) && !at(5200, false) && !at(10_200, false), "each match counts as the last");
        assert!(at(15_201, false) && !at(14_000, false), "a packet that comes late is no new beginning");
    }

    #[test]
    fn a_change_is_another_value_than_that_of_the_last_match() {
        let mut memory = Memory::default();
        let mut of = |value: &str, initialized: bool| memory.starts(Fires::Change, 0, &found(value, initialized));
        assert!(!of("a", false) && !of("a", false) && of("b", false));
        assert!(!of("c", true) && !of("c", false) && of("b", false), "how things stand is a reading");
        let mut fresh = Memory::default();
        assert!(!fresh.starts(Fires::Change, 0, &found("a", true)) && fresh.starts(Fires::Change, 0, &found("b", false)));
    }

    #[test]
    fn every_match_starts_but_one_that_tells_how_things_stand() {
        let mut memory = Memory::default();
        assert!(memory.starts(Fires::Always, 0, &found("a", false)) && memory.starts(Fires::Always, 0, &found("a", false)));
        assert!(!memory.starts(Fires::Always, 0, &found("a", true)));
    }

    #[test]
    fn a_node_is_tidied_and_says_what_it_lacks() {
        let mut w = watch(json!({ "device": format!(" {} ", DEVICE.to_uppercase()), "deviceName": "n".repeat(300), "topic": "left over", "where": [{ "path": " ", "value": " " }, { "path": " a ", "is": "there", "value": "x" }], "picks": [{}, { "name": " plate ", "path": " @a " }] }));
        assert_eq!(w.tidy_and_check("N"), Ok(()));
        assert_eq!((w.device.as_str(), w.device_name.len(), w.topic.as_str(), w.lacks()), (DEVICE, DEVICE_NAME_AT_MOST, "", None));
        assert_eq!((w.r#where.len(), w.r#where[0].path.as_str(), w.r#where[0].value.as_str(), w.picks.len(), w.picks[0].name.as_str(), w.picks[0].path.as_str()), (1, "a", "", 1, "plate", "@a"));
        let lacks = |body: serde_json::Value| {
            let mut w = watch(body);
            w.tidy_and_check("N").unwrap();
            w.lacks()
        };
        assert_eq!(lacks(json!({})), Some("a metadata device"));
        assert_eq!(lacks(json!({ "device": DEVICE, "what": "event" })), Some("a topic"));
        assert_eq!(lacks(json!({ "device": DEVICE, "where": [{ "value": "x" }] })), Some("a path for each condition"));
        assert_eq!(lacks(json!({ "device": DEVICE, "picks": [{ "name": "a" }] })), Some("a path for each value it picks"));
        assert_eq!(lacks(json!({ "device": DEVICE, "picks": [{ "path": "@a" }] })), Some("a path for each value it picks"));
        assert_eq!(lacks(json!({ "device": DEVICE, "fires": "change" })), Some("a value it picks, to start when one changes"));
    }

    #[test]
    fn a_node_over_its_limits_or_with_a_bad_part_is_refused() {
        let check = |body: serde_json::Value| watch(body).tidy_and_check("N");
        let rows = |n: usize| (0..n).map(|i| json!({ "name": format!("v{i}"), "path": "a" })).collect::<Vec<_>>();
        assert!(check(json!({ "picks": rows(PICKS_AT_MOST), "where": vec![json!({ "path": "a" }); WHERE_AT_MOST] })).is_ok());
        for bad in [
            json!({ "device": "camera" }),
            json!({ "what": "event", "topic": "t".repeat(TOPIC_AT_MOST + 1) }),
            json!({ "where": vec![json!({ "path": "a" }); WHERE_AT_MOST + 1] }),
            json!({ "where": [{ "path": "a b" }] }),
            json!({ "where": [{ "path": "a", "value": "v".repeat(VALUE_AT_MOST + 1) }] }),
            json!({ "where": [{ "path": "a", "value": "a\nb" }] }),
            json!({ "picks": rows(PICKS_AT_MOST + 1) }),
            json!({ "picks": [{ "name": "source", "path": "a" }] }),
            json!({ "picks": [{ "name": "a", "path": "a" }, { "name": "a", "path": "b" }] }),
            json!({ "picks": [{ "name": "a", "path": "a[1]" }] }),
        ] {
            assert!(check(bad.clone()).is_err(), "{bad}");
        }
        assert!(serde_json::from_value::<Watch>(json!({ "host": "x" })).is_err());
        assert!(serde_json::from_value::<Watch>(json!({ "where": [{ "path": "a", "from": "x" }] })).is_err());
    }

    #[test]
    fn a_packet_made_to_be_slow_says_nothing() {
        let crowded = format!("<tt:Object ObjectId=\"1\">{}</tt:Object>", "<a/>".repeat(VISITS_AT_MOST + 1));
        let xml = frame(&(crowded + &object(2, "Human", "1")));
        // Read to its end, "is not" would hold of the first object: cut short it must not.
        for is in ["not", "there"] {
            assert_eq!(said(&watch(json!({ "where": [{ "path": "b", "is": is, "value": "x" }] })), &xml), None, "{is}");
        }
        assert_eq!(said(&picking(&["b"]), &xml), None);
    }

    #[test]
    fn what_a_packet_holds_is_counted_by_class_and_topic() {
        let bare = "<tt:Object ObjectId=\"3\"/>";
        let two = format!("{}{}{bare}", object(1, "Person", "0.9"), object(2, "Human", "0.9"));
        let xml = stream(&format!("<tt:VideoAnalytics><tt:Frame>{two}</tt:Frame><tt:Frame>{bare}</tt:Frame></tt:VideoAnalytics>{}{}", event("t/a", "Changed", ""), event("t/a", "Changed", "")));
        let held = holds(&metadata::document(&xml).unwrap());
        assert_eq!(held, [(What::Object, "Human".to_string(), 2), (What::Object, String::new(), 1), (What::Event, "t/a".to_string(), 2)]);
    }

    #[test]
    fn a_condition_without_a_value_is_a_draft_and_a_clock_set_back_does_not_keep_a_rule_still() {
        let of = |is: Is, value: &str| Watch { device: "x".into(), r#where: vec![Condition { path: "@ObjectId".into(), is, value: value.into() }], ..Watch::default() }.lacks();
        assert_eq!((of(Is::Same, ""), of(Is::Above, "1"), of(Is::There, "")), (Some("a value for each condition"), None, None));
        let (mut memory, found) = (Memory::default(), Match { values: vec![], initialized: false });
        assert!(memory.starts(Fires::Begins, 9_000_000, &found) && !memory.starts(Fires::Begins, 9_000_100, &found));
        assert!(memory.starts(Fires::Begins, 1_000, &found) && !memory.starts(Fires::Begins, 1_100, &found));
    }
}
