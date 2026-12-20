//! What the metadata of an object says besides its class (AGENTS.md 6.13): colours, clothes, age, plate, speed, position and the
//! rest of the tables of Milestone's public document "Metadata Search integration", by the names the page filters by
//! (`FILTERS` of web/js/metafilters.js). Paths match any namespace or none, as there.

use roxmltree::Node;
use serde_json::{json, Map, Value};

use crate::recorders::child;

/// The kinds that are searched for, the first three in the order of `Seen::sure`. A place is a position and nothing else: that
/// of an object without a class, or of a camera that moves.
pub const KINDS: [&str; 4] = ["person", "vehicle", "face", "place"];
pub const PERSON: usize = 0;
pub const VEHICLE: usize = 1;
pub const FACE: usize = 2;
pub const PLACE: usize = 3;

/// Different values kept of one trait, positions of one object, and the length of a value.
const VALUES: usize = 16;
const PLACES: usize = 32;
const VALUE_LENGTH: usize = 64;
/// An object was somewhere else after so many metres.
const STEP_M: f64 = 25.0;

// ---------- reading the XML

pub fn all<'a, 'i: 'a>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

pub fn down<'a, 'i>(node: Node<'a, 'i>, path: &[&'static str]) -> Option<Node<'a, 'i>> {
    path.iter().try_fold(node, |n, name| all(n, name).next())
}

pub fn number(text: Option<&str>) -> Option<f32> {
    text?.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// A likelihood, an attribute or an element beside it, from 0 to 1.
pub fn likelihood(node: Node, beside: Option<Node>) -> Option<f32> {
    let said = number(node.attribute("Likelihood")).or_else(|| number(child(beside?, "Likelihood").as_deref()))?;
    Some(if said > 1.0 { said / 100.0 } else { said }.clamp(0.0, 1.0))
}

/// Milestone's own additions to an object.
pub fn properties<'a, 'i: 'a>(object: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    down(object, &["Extension", "Properties"]).into_iter().flat_map(|n| all(n, "Property"))
}

// ---------- colours

/// The colours with their values, and what has them (`c` clothes, `v` vehicles, `h` hair), from Milestone's document.
const COLOURS: [(&str, &str, [f32; 3]); 13] = [
    ("beige", "cv", [245.0, 245.0, 220.0]), ("black", "cvh", [0.0, 0.0, 0.0]), ("blond", "h", [184.0, 139.0, 80.0]), ("blue", "cv", [0.0, 0.0, 255.0]), ("brown", "ch", [153.0, 102.0, 51.0]),
    ("gray", "cvh", [128.0, 128.0, 128.0]), ("green", "cv", [0.0, 128.0, 0.0]), ("orange", "c", [255.0, 165.0, 0.0]), ("pink", "c", [255.0, 192.0, 203.0]), ("purple", "c", [128.0, 0.0, 128.0]),
    ("red", "cvh", [255.0, 0.0, 0.0]), ("white", "cvh", [255.0, 255.0, 255.0]), ("yellow", "cv", [255.0, 255.0, 0.0]),
];
type Tally = [f32; COLOURS.len()];

/// The colour of `what` nearest to a value of red, green and blue ("Colour metric": the distance weighted by how much red there is).
fn nearest(rgb: [f32; 3], what: &str) -> usize {
    let far = |of: [f32; 3]| {
        let red = (rgb[0] + of[0]) / 2.0;
        let d: [f32; 3] = std::array::from_fn(|i| (rgb[i] - of[i]).powi(2));
        (2.0 + red / 256.0) * d[0] + 4.0 * d[1] + (2.0 + (255.0 - red) / 256.0) * d[2]
    };
    (0..COLOURS.len()).filter(|i| COLOURS[*i].1.contains(what)).min_by(|a, b| far(COLOURS[*a].2).total_cmp(&far(COLOURS[*b].2))).unwrap_or(0)
}

/// The colours of something, each with its likelihood.
fn colours(of: Node, what: &str) -> Tally {
    let mut tally = Tally::default();
    for colour in all(of, "Color").flat_map(|n| all(n, "ColorCluster")).flat_map(|n| all(n, "Color")) {
        let (Some(x), Some(y), Some(z)) = (number(colour.attribute("X")), number(colour.attribute("Y")), number(colour.attribute("Z"))) else { continue };
        // Said on the colour or anything round it; ONVIF's default is YCbCr.
        let rgb = colour.ancestors().find_map(|n| n.attribute("Colorspace")).is_some_and(|s| s.ends_with("RGB"));
        let value = if rgb { [x, y, z] } else { [x + 1.402 * (z - 128.0), x - 0.344 * (y - 128.0) - 0.714 * (z - 128.0), x + 1.772 * (y - 128.0)] };
        tally[nearest(value.map(|v| v.clamp(0.0, 255.0)), what)] += likelihood(colour, None).unwrap_or(1.0).max(0.01);
    }
    tally
}

/// The names of the colours that make up at least a quarter, the strongest first.
fn named(tally: &Tally) -> Vec<&'static str> {
    let whole: f32 = tally.iter().sum();
    let mut list: Vec<(f32, &str)> = tally.iter().zip(COLOURS).filter(|(n, _)| **n > 0.0 && **n >= whole / 4.0).map(|(n, (name, ..))| (*n, name)).collect();
    list.sort_by(|a, b| b.0.total_cmp(&a.0));
    list.into_iter().map(|(_, name)| name).collect()
}

/// A colour as a web page writes it: `#rgb`, `#rrggbb` or a name.
fn written(text: &str) -> Option<[f32; 3]> {
    let text = text.trim().to_ascii_lowercase();
    let hex = match text.strip_prefix('#') {
        Some(hex) => hex,
        None => {
            let mut names = NAMES.split_whitespace();
            loop {
                let (name, value) = (names.next()?, names.next()?);
                if name == text {
                    break value;
                }
            }
        }
    };
    let digits: Vec<u32> = hex.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let parts: Vec<f32> = match digits.len() {
        3 => digits.iter().map(|d| (d * 17) as f32).collect(),
        6 => digits.as_chunks::<2>().0.iter().map(|d| (d[0] * 16 + d[1]) as f32).collect(),
        _ => return None,
    };
    parts.try_into().ok()
}

/// The names of CSS, each followed by its value.
const NAMES: &str = "aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc bisque ffe4c4 black 000000
    blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e
    coral ff7f50 cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b darkgoldenrod b8860b
    darkgray a9a9a9 darkgreen 006400 darkkhaki bdb76b darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc
    darkred 8b0000 darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f darkturquoise 00ced1 darkviolet 9400d3
    deeppink ff1493 deepskyblue 00bfff dimgray 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 forestgreen 228b22
    fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 goldenrod daa520 gray 808080 green 008000 greenyellow adff2f
    grey 808080 honeydew f0fff0 hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa
    lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 lightcyan e0ffff
    lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa
    lightskyblue 87cefa lightslategray 778899 lightsteelblue b0c4de lightyellow ffffe0 lime 00ff00 limegreen 32cd32 linen faf0e6
    magenta ff00ff maroon 800000 mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db
    mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc mediumvioletred c71585
    midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000
    olivedrab 6b8e23 orange ffa500 orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee
    palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd powderblue b0e0e6 purple 800080
    red ff0000 rosybrown bc8f8f royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 seashell fff5ee
    sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 snow fffafa springgreen 00ff7f steelblue 4682b4
    tan d2b48c teal 008080 thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff whitesmoke f5f5f5
    yellow ffff00 yellowgreen 9acd32";

// ---------- what an object has

/// A number said more than once: its lower and upper ends added up, how often, and the highest.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sum {
    low: f64,
    high: f64,
    times: f64,
    most: f64,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Traits {
    /// Values with how often and how surely each was said.
    words: Vec<(&'static str, String, f32)>,
    tones: Vec<(&'static str, Tally)>,
    numbers: Vec<(&'static str, Sum)>,
    /// Latitude and longitude, where it was.
    pub places: Vec<[f64; 2]>,
}

/// Whether a kind has a trait. A face and its person are often two objects: what is said of a face counts for both.
fn has_it(key: &str, kind: usize) -> bool {
    match key {
        "plate" | "plateType" | "country" | "issuer" | "type" | "brand" | "model" | "color" | "speed" => kind == VEHICLE,
        "age" | "gender" | "hair" | "hairLength" | "beard" | "mustache" | "sideburns" | "glasses" | "hat" | "hatColor" | "helmet" | "helmetColor" | "mask" | "maskColor" => kind == PERSON || kind == FACE,
        _ => kind == PERSON,
    }
}

/// Metres between two positions.
pub fn metres(a: [f64; 2], b: [f64; 2]) -> f64 {
    let [[a0, a1], [b0, b1]] = [a, b].map(|p| p.map(f64::to_radians));
    let h = ((b0 - a0) / 2.0).sin().powi(2) + a0.cos() * b0.cos() * ((b1 - a1) / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().min(1.0).asin()
}

impl Traits {
    pub fn word(&mut self, key: &'static str, text: &str, weight: f32) {
        let text: String = text.trim().chars().take(VALUE_LENGTH).collect();
        if text.is_empty() {
            return;
        }
        if let Some(known) = self.words.iter_mut().find(|(k, v, _)| *k == key && v.eq_ignore_ascii_case(&text)) {
            known.2 += weight;
        } else if self.words.iter().filter(|(k, ..)| *k == key).count() < VALUES {
            self.words.push((key, text, weight));
        }
    }

    /// The text of an element, which may say how sure it is.
    fn text(&mut self, key: &'static str, of: Option<Node>, name: &'static str) {
        for node in of.into_iter().flat_map(|n| all(n, name)) {
            self.word(key, node.text().unwrap_or(""), likelihood(node, None).unwrap_or(1.0).max(0.01));
        }
    }

    fn yes_no(&mut self, key: &'static str, of: Option<Node>, name: &'static str) {
        match of.and_then(|n| child(n, name)).map(|t| t.trim().to_ascii_lowercase()).as_deref() {
            Some("true" | "1") => self.word(key, "yes", 1.0),
            Some("false" | "0") => self.word(key, "no", 1.0),
            _ => {}
        }
    }

    fn tone(&mut self, key: &'static str, tally: Tally) {
        if tally.iter().all(|v| *v == 0.0) {
            return;
        }
        match self.tones.iter_mut().find(|(k, _)| *k == key) {
            Some((_, mine)) => mine.iter_mut().zip(tally).for_each(|(a, b)| *a += b),
            None => self.tones.push((key, tally)),
        }
    }

    fn sum(&mut self, key: &'static str, s: Sum) {
        match self.numbers.iter_mut().find(|(k, _)| *k == key) {
            Some((_, m)) => *m = Sum { low: m.low + s.low, high: m.high + s.high, times: m.times + s.times, most: m.most.max(s.most) },
            None => self.numbers.push((key, s)),
        }
    }

    /// A number, or what it is between. One below 0 or above `limit` is no value.
    fn number(&mut self, key: &'static str, low: f64, high: f64, limit: f64) {
        if low >= 0.0 && high >= low && high <= limit {
            self.sum(key, Sum { low, high, times: 1.0, most: high });
        }
    }

    pub fn place(&mut self, lat: Option<&str>, lon: Option<&str>) {
        let read = |text: Option<&str>, most: f64| text?.trim().parse::<f64>().ok().filter(|v| v.abs() <= most);
        if let (Some(lat), Some(lon)) = (read(lat, 90.0), read(lon, 180.0)) {
            self.stood([lat, lon]);
        }
    }

    fn stood(&mut self, at: [f64; 2]) {
        if self.places.len() < PLACES && self.places.iter().all(|p| metres(*p, at) > STEP_M) {
            self.places.push(at);
        }
    }

    /// Adds what another packet said of the same object.
    pub fn join(&mut self, other: Traits) {
        for (key, text, weight) in other.words {
            self.word(key, &text, weight);
        }
        for (key, tally) in other.tones {
            self.tone(key, tally);
        }
        for (key, sum) in other.numbers {
            self.sum(key, sum);
        }
        for at in other.places {
            self.stood(at);
        }
    }

    /// What the page filters by, a list per trait. Of words the one said most; of plates all that were read, as one plate is
    /// read differently now and then; of colours those that make up at least a quarter; of numbers the lower and upper end on
    /// average, of the speed the highest.
    pub fn said(&self, kind: usize) -> Map<String, Value> {
        let mut out = Map::new();
        let mut words: Vec<_> = self.words.iter().filter(|(key, ..)| has_it(key, kind)).collect();
        words.sort_by(|a, b| b.2.total_cmp(&a.2));
        for (key, text, _) in words {
            match out.get_mut(*key).and_then(Value::as_array_mut) {
                Some(list) if *key == "plate" => list.push(json!(text)),
                Some(_) => {}
                None => {
                    out.insert((*key).into(), json!([text]));
                }
            }
        }
        for (key, tally) in self.tones.iter().filter(|(key, _)| has_it(key, kind)) {
            out.insert((*key).into(), json!(named(tally)));
        }
        for (key, s) in self.numbers.iter().filter(|(key, _)| has_it(key, kind)) {
            let ends = if *key == "speed" { [s.most, s.most] } else { [s.low / s.times, s.high / s.times] };
            out.insert((*key).into(), json!(ends.map(f64::round)));
        }
        if !self.places.is_empty() {
            out.insert("geo".into(), json!(self.places));
        }
        out
    }
}

/// Everything the document lists for an object, besides its class. `look` is its `Appearance`.
pub fn traits(object: Node, look: Option<Node>) -> Traits {
    let mut t = Traits::default();
    for p in properties(object) {
        let text = p.text().unwrap_or("").trim();
        match (p.attribute("name").unwrap_or(""), number(Some(text)).map(f64::from)) {
            ("Age", Some(years)) => t.number("age", years, years, 150.0),
            ("Height", Some(tall)) => {
                // In centimetres by the table of the document, in metres by its example.
                let cm = if tall <= 3.0 { tall * 100.0 } else { tall };
                t.number("height", cm, cm, 300.0);
            }
            ("Gender", _) => t.word("gender", text, 1.0),
            ("LicensePlate", _) => t.word("plate", text, 1.0),
            ("Color", _) => {
                if let Some(rgb) = written(text) {
                    let mut tally = Tally::default();
                    tally[nearest(rgb, "v")] = 1.0;
                    t.tone("color", tally);
                }
            }
            _ => {}
        }
    }
    if let Some(speed) = number(down(object, &["Behaviour", "Speed"]).and_then(|n| n.text())) {
        // Said in metres a second, searched in kilometres an hour.
        let fast = f64::from(speed.abs()) * 3.6;
        t.number("speed", fast, fast, 1000.0);
    }
    let Some(look) = look else { return t };

    if let Some(n) = down(look, &["GeoLocation"]) {
        t.place(n.attribute("lat"), n.attribute("lon"));
    }
    t.tone("color", colours(look, "v"));
    let vehicle = down(look, &["VehicleInfo"]);
    for (name, key) in [("Type", "type"), ("Brand", "brand"), ("Model", "model")] {
        t.text(key, vehicle, name);
    }
    let plate = down(look, &["LicensePlateInfo"]);
    for (name, key) in [("PlateNumber", "plate"), ("PlateType", "plateType"), ("CountryCode", "country"), ("IssuingEntity", "issuer")] {
        t.text(key, plate, name);
    }

    // What somebody wears or carries: whether, of which kind, in which colours.
    let mut thing = |of: Option<Node>, wear: &'static str, colour: &'static str| {
        let Some(n) = of else { return };
        if !wear.is_empty() {
            t.yes_no(wear, of, "Wear");
        }
        if !colour.is_empty() {
            t.tone(colour, colours(n, "c"));
        }
    };
    let worn = |name| down(look, &["HumanBody", "Clothing", name]);
    let on = |name| down(look, &["HumanFace", "Accessory", name]);
    let bag = down(look, &["HumanBody", "Belonging", "Bag"]);
    thing(worn("Tops"), "", "upper");
    thing(worn("Bottoms"), "", "lower");
    thing(worn("Shoes"), "", "shoesColor");
    thing(worn("Gloves"), "gloves", "glovesColor");
    thing(worn("Scarf"), "scarf", "scarfColor");
    thing(bag, "", "bagColor");
    thing(on("Hat"), "hat", "hatColor");
    thing(on("Helmet"), "helmet", "helmetColor");
    thing(on("Mask"), "mask", "maskColor");
    thing(on("Opticals"), "glasses", "");
    for (of, name, key) in [
        (worn("Tops"), "Category", "upperType"), (worn("Tops"), "Style", "upperStyle"), (worn("Tops"), "Grain", "upperGrain"),
        (worn("Bottoms"), "Category", "lowerType"), (worn("Bottoms"), "Style", "lowerStyle"), (worn("Bottoms"), "Grain", "lowerGrain"),
        (worn("Shoes"), "Category", "shoes"), (bag, "Category", "bagType"),
    ] {
        t.text(key, of, name);
    }
    if bag.is_some() {
        t.word("bag", "yes", 1.0);
    }
    if let Some(cm) = number(down(look, &["HumanBody", "BodyMetric", "Height"]).and_then(|n| n.text())) {
        t.number("height", cm.into(), cm.into(), 300.0);
    }

    let Some(face) = down(look, &["HumanFace"]) else { return t };
    t.text("gender", Some(face), "Gender");
    let beard = down(face, &["FacialHair"]);
    for (name, key) in [("Beard", "beard"), ("Mustache", "mustache"), ("Sideburn", "sideburns")] {
        t.yes_no(key, beard, name);
    }
    if let Some(hair) = down(face, &["Hair"]) {
        t.text("hairLength", Some(hair), "Length");
        t.tone("hair", colours(hair, "h"));
    }
    if let Some(age) = down(face, &["Age"]) {
        let end = |name| number(child(age, name).as_deref());
        let (low, high) = (end("Min").or_else(|| number(age.text())), end("Max"));
        if let Some(low) = low.or(high) {
            t.number("age", low.into(), high.unwrap_or(low).into(), 150.0);
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_the_nearest_of_those_the_thing_can_have() {
        for (name, of, value) in COLOURS {
            for what in ["c", "v", "h"] {
                assert_eq!(COLOURS[nearest(value, what)].0 == name, of.contains(what), "{name} {what}");
            }
        }
        let name = |text: &str, what: &str| COLOURS[nearest(written(text).unwrap(), what)].0;
        assert_eq!((name("#3c32d2", "c"), name("#1e1e22", "c"), name("DarkRed", "v"), name("dimgray", "v"), name("#b88b50", "h")), ("blue", "black", "red", "gray", "blond"));
    }

    #[test]
    fn a_written_colour_is_read_and_anything_else_is_none() {
        assert_eq!((written("#546"), written(" #564565 "), written("Tomato")), (Some([85.0, 68.0, 102.0]), Some([86.0, 69.0, 101.0]), Some([255.0, 99.0, 71.0])));
        for none in ["", "#", "#12", "#12345g", "#+12345", "#é", "nocolour", "ffffff", "ff0000"] {
            assert_eq!(written(none), None, "{none}");
        }
        let names: Vec<&str> = NAMES.split_whitespace().collect();
        assert_eq!(names.len() % 2, 0);
        for pair in names.chunks(2) {
            assert!(pair[1].len() == 6 && written(pair[0]).is_some() && written(pair[0]) == written(&format!("#{}", pair[1])), "{pair:?}");
        }
    }

    #[test]
    fn the_distance_of_two_positions() {
        assert!((metres([48.0, 16.0], [48.0, 16.01]) - 744.0).abs() < 2.0);
        assert!(metres([0.0, 179.999], [0.0, -179.999]) < 223.0, "over the date line");
    }
}
