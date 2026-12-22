//! Reads a CAD drawing (DXF as text) into what a floor plan needs of it (`Drawing`): layers, lines, texts, the unit. Curves
//! become short lines, blocks are put in where they stand. `Drawing::plan` makes of it, or of a part of it, the form that is
//! kept and sent to the page (`Plan`); the file itself is not kept. The file comes from outside: nothing in it is trusted, and what is made of
//! it has an upper end (`POINTS_AT_MOST`, `STEPS_AT_MOST`), because a small file of nested blocks can stand for billions of lines.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

const LAYERS_AT_MOST: usize = 2000;
const POINTS_AT_MOST: usize = 1_500_000;
const TEXTS_AT_MOST: usize = 50_000;
/// Elements looked at (a long one, by its fields and its text, counts for several), those in blocks counted each time the block is put in.
const STEPS_AT_MOST: usize = 5_000_000;
const DEPTH_AT_MOST: usize = 16;
const TEXT_AT_MOST: usize = 500;
/// A coordinate beyond this is a mistake, not a place.
const FAR: f64 = 1e12;
/// The largest turn of one short line of a curve.
const TURN: f64 = std::f64::consts::PI / 45.0;
/// The longer side of a plan in its own whole numbers: at 200 m a fifth of a millimetre.
const SIDE: f64 = 1_000_000.0;
/// The smallest part of a drawing that can be chosen, of its width and height.
const PART_AT_LEAST: f64 = 0.005;
/// What is no DXF at all; the caller may say more.
pub const NOT_ONE: &str = "This is not a DXF drawing.";

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    /// Shown when the drawing was saved: neither off nor frozen.
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub layer: usize,
    pub closed: bool,
    pub points: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub layer: usize,
    pub at: [f64; 2],
    pub height: f64,
    /// Degrees, against the clock.
    pub angle: f64,
    /// Where `at` is in the text: 0 left or bottom, 0.5 middle, 1 right or top.
    pub anchor: [f64; 2],
    /// How wide its lines may be before they go on below; 0 as wide as they are.
    pub width: f64,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Drawing {
    pub layers: Vec<Layer>,
    pub lines: Vec<Line>,
    pub texts: Vec<Text>,
    /// `$INSUNITS`: 1 inch, 2 foot, 4 mm, 5 cm, 6 m; 0 not said.
    pub unit: i64,
    /// Kinds of elements that are not shown, and how many.
    pub left_out: BTreeMap<String, usize>,
}

type PlanText = (usize, i64, i64, i64, f64, f64, f64, i64, String);

/// A drawing, or a part of one, as it is kept and sent to the page: whole numbers from its top left corner, y downwards.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    v: u8,
    w: i64,
    h: i64,
    /// The unit the file names (it is wrong in many files), where the top left corner lies in the drawing, and how wide the plan is there.
    unit: i64,
    at: [f64; 2],
    width: f64,
    /// Name, and whether it was shown when the drawing was saved.
    pub layers: Vec<(String, bool)>,
    /// Layer, closed (1) or not, x, y, x, y, ...
    pub lines: Vec<(usize, u8, Vec<i64>)>,
    /// Layer, x, y, height, angle against the clock, anchor across and up, width of a line (0: as wide as it is), text.
    texts: Vec<PlanText>,
    left_out: BTreeMap<String, usize>,
}

impl Drawing {
    /// Left, bottom, right and top of the drawing with a small margin. A few things far away (a forgotten line a kilometre
    /// off) do not count, or the building would be a dot. A text close by belongs to it: the name of a floor stands under its drawing.
    fn extent(&self) -> [f64; 4] {
        let along = |axis: usize| {
            let mut all: Vec<f64> = self.lines.iter().flat_map(|l| l.points.iter().map(move |p| p[axis])).collect();
            all.sort_unstable_by(f64::total_cmp);
            let at = |part: f64| all.get((all.len().saturating_sub(1) as f64 * part) as usize).copied().unwrap_or(0.0);
            let (from, to, low, high) = (at(0.0), at(1.0), at(0.01), at(0.99));
            let most = high - low;
            if most > 0.0 && to - from > most * 3.0 { (from.max(low - most * 0.15), to.min(high + most * 0.15)) } else { (from, to) }
        };
        let ((l, r), (b, t)) = (along(0), along(1));
        let near = (r - l).max(t - b) * 0.15;
        let (mut l, mut b, mut r, mut t) = (l, b, r, t);
        let [x0, y0, x1, y1] = [l - near, b - near, r + near, t + near];
        for text in self.texts.iter().filter(|w| (x0..=x1).contains(&w.at[0]) && (y0..=y1).contains(&w.at[1])) {
            let ([x, y], high) = (text.at, text.height.min(near));
            (l, b, r, t) = (l.min(x), b.min(y - high), r.max(x), t.max(y + high));
        }
        let margin = (r - l).max(t - b) * 0.01;
        [l - margin, b - margin, r + margin, t + margin]
    }

    /// The plan of the whole drawing, or of a part of it: left, top, right and bottom as fractions of the whole, from its top left.
    pub fn plan(self, part: Option<[f64; 4]>) -> Result<Plan, String> {
        let [l, b, r, t] = self.extent();
        let (across, up) = (r - l, t - b);
        if !(across > 0.0 && up > 0.0) {
            return Err("The drawing has no extent.".into());
        }
        let [x0, y0, x1, y1] = part.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        if ![x0, y0, x1, y1].iter().all(|v| (0.0..=1.0).contains(v)) || x1 - x0 < PART_AT_LEAST || y1 - y0 < PART_AT_LEAST {
            return Err("The part of the drawing is too small. Choose a larger one.".into());
        }
        let (left, top) = (l + across * x0, t - up * y0);
        let (wide, high) = (across * (x1 - x0), up * (y1 - y0));
        let k = SIDE / wide.max(high);
        let (w, h) = (((wide * k) as i64).max(1), ((high * k) as i64).max(1));
        let put = |[x, y]: [f64; 2]| (((x - left) * k).round() as i64, ((top - y) * k).round() as i64);
        let mut lines = vec![];
        for line in &self.lines {
            let mut at = Vec::with_capacity(line.points.len() * 2);
            let (mut last, mut reaches) = (None, false);
            // Each piece is asked, not the line as a whole: the outline of a hall does not reach into the middle of it.
            let again = line.points.first().filter(|_| line.closed);
            for (n, (x, y)) in line.points.iter().chain(again).map(|p| put(*p)).enumerate() {
                if let Some((a, b)) = last {
                    reaches |= x.max(a) >= 0 && y.max(b) >= 0 && x.min(a) <= w && y.min(b) <= h;
                }
                if last != Some((x, y)) && n < line.points.len() {
                    at.extend([x, y]);
                }
                last = Some((x, y));
            }
            if at.len() > 2 && reaches {
                lines.push((line.layer, u8::from(line.closed), at));
            }
        }
        if lines.is_empty() {
            return Err("There are no lines in this part of the drawing. Choose another one.".into());
        }
        let short = |v: f64| (v * 100.0).round() / 100.0;
        let texts = self.texts.into_iter().filter_map(|t| {
            let (x, y) = put(t.at);
            let inside = (0..=w).contains(&x) && (0..=h).contains(&y);
            inside.then(|| (t.layer, x, y, (t.height * k).round() as i64, short(t.angle), t.anchor[0], t.anchor[1], (t.width * k).round() as i64, t.text))
        }).filter(|t| t.3 > 0).collect();
        Ok(Plan { v: 1, w, h, unit: self.unit, at: [left, top], width: wide, layers: self.layers.into_iter().map(|l| (l.name, l.on)).collect(), lines, texts, left_out: self.left_out })
    }
}

struct Element<'a> {
    kind: &'a str,
    fields: Vec<(i32, &'a str)>,
}

impl<'a> Element<'a> {
    fn text(&self, code: i32) -> Option<&'a str> {
        self.fields.iter().find(|(c, _)| *c == code).map(|(_, v)| *v)
    }
    fn number(&self, code: i32) -> Option<f64> {
        self.text(code).and_then(finite)
    }
    fn whole(&self, code: i32) -> i64 {
        self.text(code).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    }
    fn all(&self, code: i32) -> impl Iterator<Item = f64> + '_ {
        self.fields.iter().filter(move |(c, _)| *c == code).filter_map(|(_, v)| finite(v))
    }
    fn point(&self, code: i32) -> Option<[f64; 2]> {
        Some([self.number(code)?, self.number(code + 10)?])
    }
    /// Drawn seen from behind (extrusion 0,0,-1), as mirroring leaves it: x runs the other way.
    fn seen_from_behind(&self) -> bool {
        self.number(230).is_some_and(|z| z < 0.0)
    }
}

fn finite(v: &str) -> Option<f64> {
    v.trim().parse::<f64>().ok().filter(|n| n.is_finite() && n.abs() < FAR)
}

struct Block<'a> {
    base: [f64; 2],
    elements: Vec<Element<'a>>,
}

/// Turn, scale and move: x' = a x + c y + e, y' = b x + d y + f.
#[derive(Clone, Copy)]
struct Place([f64; 6]);

impl Place {
    const HERE: Place = Place([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn put(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let m = &self.0;
        [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
    }
    /// `inner` first, then this.
    fn over(&self, inner: &Place) -> Place {
        let (m, n) = (&self.0, &inner.0);
        let [e, f] = self.put([n[4], n[5]]);
        Place([m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], e, f])
    }
    fn mirror() -> Place {
        Place([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
    }
    fn scale(&self) -> f64 {
        (self.0[0] * self.0[3] - self.0[1] * self.0[2]).abs().sqrt()
    }
    fn turned(&self, degrees: f64) -> f64 {
        let (s, c) = degrees.to_radians().sin_cos();
        (self.0[1] * c + self.0[3] * s).atan2(self.0[0] * c + self.0[2] * s).to_degrees()
    }
}

/// The text of the file: UTF-8, or, when it is not, the Windows code page older drawings are written in.
fn decoded(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    const HIGH: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(t) => t.into(),
        Err(_) => bytes.iter().map(|b| if (0x80..0xA0).contains(b) { HIGH.get(usize::from(*b) - 0x80).copied().unwrap_or(' ') } else { char::from(*b) }).collect::<String>().into(),
    }
}

pub fn read(bytes: &[u8]) -> Result<Drawing, String> {
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        return Err("This is a binary DXF file. Save it as a DXF file in text form.".into());
    }
    if bytes.starts_with(b"AC10") {
        return Err("This is a DWG file. Save it as DXF first.".into());
    }
    let text = decoded(bytes);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let mut section = "";
    let mut began = false;
    let mut wants_name = false;
    let mut unit_next = false;
    let mut unit = 0;
    let (mut tables, mut model, mut blocks): (Vec<Element>, Vec<Element>, HashMap<&str, Block>) = Default::default();
    let mut block: Option<(&str, Block)> = None;
    // Where the fields that follow go: the element begun last.
    let mut open: Option<Element> = None;
    loop {
        let pair = lines.next().zip(lines.next());
        let (code, value) = match pair {
            Some((c, v)) => (c.trim().parse::<i32>().map_err(|_| if began { "The drawing is damaged: a line that should be a number is none." } else { NOT_ONE })?, v.trim_end_matches('\r')),
            None => (0, "EOF"),
        };
        if code != 0 {
            if wants_name && code == 2 {
                section = value.trim();
                wants_name = false;
            } else if section == "HEADER" {
                if unit_next && code == 70 {
                    unit = value.trim().parse().unwrap_or(0);
                }
                unit_next = code == 9 && value.trim() == "$INSUNITS";
            } else if let Some(e) = open.as_mut() {
                // After 101 comes an object inside this one, with the same numbers for other things (the columns of a long text).
                if e.fields.last().is_none_or(|(c, _)| *c != 101) {
                    e.fields.push((code, value));
                }
            }
            continue;
        }
        if let Some(e) = open.take() {
            match (section, e.kind) {
                ("TABLES", "LAYER") => tables.push(e),
                ("BLOCKS", "BLOCK") => block = Some((e.text(2).unwrap_or("").trim(), Block { base: e.point(10).unwrap_or([0.0; 2]), elements: vec![] })),
                ("BLOCKS", "ENDBLK") => blocks.extend(block.take()),
                ("BLOCKS", _) => if let Some((_, b)) = block.as_mut() { b.elements.push(e) },
                ("ENTITIES", _) => model.push(e),
                _ => {}
            }
        }
        match value.trim() {
            "SECTION" => (began, wants_name) = (true, true),
            "ENDSEC" => section = "",
            "EOF" => break,
            kind if matches!(section, "TABLES" | "BLOCKS" | "ENTITIES") => open = Some(Element { kind, fields: vec![] }),
            _ => {}
        }
    }
    if !began {
        return Err(NOT_ONE.into());
    }
    let mut made = Maker { blocks: &blocks, out: Drawing { unit, ..Default::default() }, by_name: HashMap::new(), points: 0, steps: 0 };
    for t in &tables {
        let at = made.layer(t.text(2).unwrap_or("0"))?;
        if let Some(l) = made.out.layers.get_mut(at) {
            // A layer that is off has its colour below 0; 1 is frozen.
            l.on = t.whole(62) >= 0 && t.whole(70) & 1 == 0;
        }
    }
    made.draw(&model, Place::HERE, None, 0)?;
    if made.out.lines.is_empty() {
        return Err("The drawing has no lines that can be shown.".into());
    }
    Ok(made.out)
}

struct Maker<'a> {
    blocks: &'a HashMap<&'a str, Block<'a>>,
    out: Drawing,
    by_name: HashMap<String, usize>,
    points: usize,
    steps: usize,
}

impl Maker<'_> {
    fn layer(&mut self, name: &str) -> Result<usize, String> {
        let name = unescaped(name.trim());
        // Names of layers do not differ by capitals.
        let key = name.to_lowercase();
        if let Some(at) = self.by_name.get(&key) {
            return Ok(*at);
        }
        if self.out.layers.len() >= LAYERS_AT_MOST {
            return Err(format!("The drawing has more than {LAYERS_AT_MOST} layers."));
        }
        self.out.layers.push(Layer { name: name.chars().take(255).collect(), on: true });
        self.by_name.insert(key, self.out.layers.len() - 1);
        Ok(self.out.layers.len() - 1)
    }

    fn line(&mut self, layer: usize, place: &Place, closed: bool, points: impl IntoIterator<Item = [f64; 2]>) -> Result<(), String> {
        let mut put: Vec<[f64; 2]> = vec![];
        for p in points {
            self.points += 1;
            if self.points > POINTS_AT_MOST {
                return Err("The drawing is too large. Remove what the plan does not need and save it again.".into());
            }
            let p = place.put(p);
            if !p.iter().all(|v| v.is_finite() && v.abs() < FAR) || put.last() == Some(&p) {
                continue;
            }
            put.push(p);
        }
        if put.len() > 1 {
            self.out.lines.push(Line { layer, closed, points: put });
        }
        Ok(())
    }

    fn step(&mut self, e: &Element) -> Result<(), String> {
        self.steps += 1 + e.fields.iter().map(|(_, v)| 16 + v.len()).sum::<usize>() / 256;
        if self.steps > STEPS_AT_MOST {
            return Err("The drawing is too large: its blocks stand for too many elements.".into());
        }
        Ok(())
    }

    /// `on` is the layer of the block that is being put in: what lies on layer 0 in it takes that one.
    fn draw(&mut self, elements: &[Element], place: Place, on: Option<usize>, depth: usize) -> Result<(), String> {
        let mut rest = elements.iter().peekable();
        while let Some(e) = rest.next() {
            self.step(e)?;
            // Of a sheet, or hidden.
            if e.whole(67) == 1 || e.whole(60) == 1 {
                continue;
            }
            let name = e.text(8).unwrap_or("0").trim();
            let layer = match on { Some(l) if name == "0" => l, _ => self.layer(name)? };
            let seen = if e.seen_from_behind() { place.over(&Place::mirror()) } else { place };
            match e.kind {
                "LINE" => if let Some((a, b)) = e.point(10).zip(e.point(11)) { self.line(layer, &place, false, [a, b])? },
                "LWPOLYLINE" => {
                    let mut corners: Vec<([f64; 2], f64)> = vec![];
                    let mut x = None;
                    for (code, v) in &e.fields {
                        match code {
                            10 => x = finite(v),
                            20 => if let Some((x, y)) = x.take().zip(finite(v)) { corners.push(([x, y], 0.0)) },
                            42 => if let Some((c, b)) = corners.last_mut().zip(finite(v)) { c.1 = b },
                            _ => {}
                        }
                    }
                    let closed = e.whole(70) & 1 == 1;
                    self.line(layer, &seen, closed, with_bulges(&corners, closed))?;
                }
                "POLYLINE" => {
                    let flags = e.whole(70);
                    let mut corners = vec![];
                    while let Some(v) = rest.next_if(|v| v.kind == "VERTEX") {
                        self.step(v)?;
                        // 16: a control point of a curve, not a point of it.
                        if v.whole(70) & 16 == 0 {
                            if let Some(p) = v.point(10) { corners.push((p, v.number(42).unwrap_or(0.0))); }
                        }
                    }
                    if flags & (16 | 64) != 0 { self.left_out("3D mesh"); } else { self.line(layer, &seen, flags & 1 == 1, with_bulges(&corners, flags & 1 == 1))?; }
                }
                "CIRCLE" | "ARC" => if let Some((c, r)) = e.point(10).zip(e.number(40)) {
                    let whole = e.kind == "CIRCLE";
                    let from = if whole { 0.0 } else { e.number(50).unwrap_or(0.0) };
                    let sweep = if whole { 360.0 } else { let s = (e.number(51).unwrap_or(360.0) - from).rem_euclid(360.0); if s == 0.0 { 360.0 } else { s } };
                    self.line(layer, &seen, whole, arc(c, [r, 0.0], [0.0, r], from.to_radians(), sweep.to_radians()))?;
                },
                "ELLIPSE" => if let Some((c, major)) = e.point(10).zip(e.point(11)) {
                    let ratio = e.number(40).unwrap_or(1.0) * if e.seen_from_behind() { -1.0 } else { 1.0 };
                    let from = e.number(41).unwrap_or(0.0);
                    let sweep = (e.number(42).unwrap_or(std::f64::consts::TAU) - from).rem_euclid(std::f64::consts::TAU);
                    let whole = !(1e-9..=std::f64::consts::TAU - 1e-9).contains(&sweep);
                    self.line(layer, &place, whole, arc(c, major, [-major[1] * ratio, major[0] * ratio], from, if whole { std::f64::consts::TAU } else { sweep }))?;
                },
                "SPLINE" => {
                    let points = spline(e);
                    self.line(layer, &place, false, points)?;
                }
                "LEADER" => {
                    let points: Vec<[f64; 2]> = e.all(10).zip(e.all(20)).map(|(x, y)| [x, y]).collect();
                    self.line(layer, &place, false, points)?;
                }
                // The corners of a filled shape go 1, 2, 4, 3.
                "SOLID" | "TRACE" => {
                    let points: Vec<[f64; 2]> = [10, 11, 13, 12].iter().filter_map(|c| e.point(*c)).collect();
                    self.line(layer, &seen, true, points)?;
                }
                "INSERT" => self.insert(e, &seen, layer, depth)?,
                // The program that saved the drawing drew the dimension already, into a block of its own.
                "DIMENSION" => match e.text(2).and_then(|n| self.blocks.get(n.trim())) {
                    Some(b) if depth < DEPTH_AT_MOST => self.draw(&b.elements, place, Some(layer), depth + 1)?,
                    _ => self.left_out("DIMENSION"),
                },
                "TEXT" | "ATTRIB" => self.text(e, layer, &seen)?,
                "MTEXT" => self.long_text(e, layer, &place)?,
                // Parts of others, and what is no drawing.
                "VERTEX" | "SEQEND" | "ATTDEF" | "VIEWPORT" | "POINT" => {}
                other => self.left_out(other),
            }
        }
        Ok(())
    }

    fn left_out(&mut self, kind: &str) {
        if self.out.left_out.len() < 100 || self.out.left_out.contains_key(kind) {
            *self.out.left_out.entry(kind.chars().take(40).collect()).or_default() += 1;
        }
    }

    fn insert(&mut self, e: &Element, place: &Place, layer: usize, depth: usize) -> Result<(), String> {
        let Some(b) = e.text(2).and_then(|n| self.blocks.get(n.trim())) else { self.left_out("INSERT"); return Ok(()) };
        if depth >= DEPTH_AT_MOST {
            self.left_out("INSERT");
            return Ok(());
        }
        let at = e.point(10).unwrap_or([0.0; 2]);
        let (sx, sy) = (e.number(41).unwrap_or(1.0), e.number(42).unwrap_or(1.0));
        let (sin, cos) = e.number(50).unwrap_or(0.0).to_radians().sin_cos();
        let (columns, rows) = (e.whole(70).max(1), e.whole(71).max(1));
        let (wide, high) = (e.number(44).unwrap_or(0.0), e.number(45).unwrap_or(0.0));
        for row in 0..rows {
            for column in 0..columns {
                // An empty block costs a step too: a grid of a billion of them ends.
                self.step(e)?;
                let (dx, dy) = (column as f64 * wide, row as f64 * high);
                let turned = Place([cos, sin, -sin, cos, at[0], at[1]]);
                let scaled = Place([sx, 0.0, 0.0, sy, dx - b.base[0] * sx, dy - b.base[1] * sy]);
                self.draw(&b.elements, place.over(&turned).over(&scaled), Some(layer), depth + 1)?;
            }
        }
        Ok(())
    }

    /// Writes `t`, which is as it stands in its block, where the block is put.
    fn write(&mut self, place: &Place, t: Text) -> Result<(), String> {
        let (at, height) = (place.put(t.at), t.height * place.scale());
        if t.text.trim().is_empty() || !(height > 0.0 && height < FAR) || !at.iter().all(|v| v.is_finite() && v.abs() < FAR) {
            return Ok(());
        }
        if self.out.texts.len() >= TEXTS_AT_MOST {
            return Err(format!("The drawing has more than {TEXTS_AT_MOST} texts."));
        }
        self.out.texts.push(Text { at, height, angle: place.turned(t.angle), width: t.width * place.scale(), text: t.text.chars().take(TEXT_AT_MOST).collect(), ..t });
        Ok(())
    }

    fn text(&mut self, e: &Element, layer: usize, place: &Place) -> Result<(), String> {
        let (across, up) = (e.whole(72), e.whole(if e.kind == "ATTRIB" { 74 } else { 73 }));
        // Invisible attributes hold data, not what is seen.
        if e.kind == "ATTRIB" && e.whole(70) & 1 == 1 {
            return Ok(());
        }
        let moved = across != 0 || up != 0;
        let Some(at) = (if moved { e.point(11) } else { None }).or_else(|| e.point(10)) else { return Ok(()) };
        // 3 and 5 stretch the text between two points: it begins at the first.
        let (at, x) = if matches!(across, 3 | 5) { (e.point(10).unwrap_or(at), 0.0) } else { (at, match across { 1 | 4 => 0.5, 2 => 1.0, _ => 0.0 }) };
        let y = match up { 2 => 0.5, 3 => 1.0, _ if across == 4 => 0.5, _ => 0.0 };
        self.write(place, Text { layer, at, height: e.number(40).unwrap_or(0.0), angle: e.number(50).unwrap_or(0.0), anchor: [x, y], width: 0.0, text: plain(e.text(1).unwrap_or("")) })
    }

    fn long_text(&mut self, e: &Element, layer: usize, place: &Place) -> Result<(), String> {
        let Some(at) = e.point(10) else { return Ok(()) };
        // Long ones come in pieces of 250 characters (3), the last one is 1.
        let whole: String = e.fields.iter().filter(|(c, _)| *c == 3).chain(e.fields.iter().filter(|(c, _)| *c == 1)).map(|(_, v)| *v).collect();
        let angle = e.point(11).map(|[x, y]| y.atan2(x).to_degrees()).or_else(|| e.number(50)).unwrap_or(0.0);
        let corner = (e.whole(71).clamp(1, 9)) - 1;
        let anchor = [(corner % 3) as f64 / 2.0, 1.0 - (corner / 3) as f64 / 2.0];
        self.write(place, Text { layer, at, height: e.number(40).unwrap_or(0.0), angle, anchor, width: e.number(41).unwrap_or(0.0).max(0.0), text: unformatted(&whole) })
    }
}

/// Short lines along a part of an ellipse: `c` its middle, `u` and `v` its two half axes.
fn arc(c: [f64; 2], u: [f64; 2], v: [f64; 2], from: f64, sweep: f64) -> Vec<[f64; 2]> {
    let n = (sweep.abs() / TURN).ceil().clamp(1.0, 360.0) as usize;
    (0..=n).map(|i| {
        let (s, k) = (from + sweep * i as f64 / n as f64).sin_cos();
        [c[0] + u[0] * k + v[0] * s, c[1] + u[1] * k + v[1] * s]
    }).collect()
}

/// The corners with the arcs between them: a bulge is the tangent of a quarter of the arc's angle, below 0 with the clock.
fn with_bulges(corners: &[([f64; 2], f64)], closed: bool) -> Vec<[f64; 2]> {
    let mut out = vec![];
    for (i, (a, bulge)) in corners.iter().enumerate() {
        out.push(*a);
        let next = corners.get(i + 1).or(if closed { corners.first() } else { None });
        let Some((b, _)) = next else { continue };
        if bulge.abs() < 1e-9 || a == b {
            continue;
        }
        let sweep = 4.0 * bulge.atan();
        let k = (1.0 - bulge * bulge) / (4.0 * bulge);
        let c = [(a[0] + b[0]) / 2.0 - (b[1] - a[1]) * k, (a[1] + b[1]) / 2.0 + (b[0] - a[0]) * k];
        let r = (a[0] - c[0]).hypot(a[1] - c[1]);
        let from = (a[1] - c[1]).atan2(a[0] - c[0]);
        out.extend(arc(c, [r, 0.0], [0.0, r], from, sweep).into_iter().skip(1));
        out.pop(); // the end is the next corner
    }
    if let (true, Some((a, b))) = (closed, corners.first()) {
        if *b != 0.0 || corners.last().is_some_and(|l| l.1 != 0.0) { out.push(*a); }
    }
    out
}

/// A curve by its control points (de Boor); one that has only the points it goes through is drawn from one to the next.
fn spline(e: &Element) -> Vec<[f64; 2]> {
    let control: Vec<[f64; 2]> = e.all(10).zip(e.all(20)).map(|(x, y)| [x, y]).collect();
    let knots: Vec<f64> = e.all(40).collect();
    let weights: Vec<f64> = e.all(41).collect();
    let degree = usize::try_from(e.whole(71)).unwrap_or(3).clamp(1, 10);
    if control.len() <= degree || knots.len() != control.len() + degree + 1 || knots.windows(2).any(|w| matches!(w, [a, b] if a > b)) {
        let through: Vec<[f64; 2]> = e.all(11).zip(e.all(21)).map(|(x, y)| [x, y]).collect();
        return if through.len() > 1 { through } else { control };
    }
    let mut out = vec![];
    for span in degree..control.len() {
        let (Some(&from), Some(&to)) = (knots.get(span), knots.get(span + 1)) else { break };
        if to <= from {
            continue;
        }
        for i in 0..=8 {
            let t = from + (to - from) * f64::from(i) / 8.0;
            let mut d: Vec<[f64; 3]> = (0..=degree).filter_map(|j| {
                let at = span - degree + j;
                let w = weights.get(at).copied().unwrap_or(1.0);
                control.get(at).map(|p| [p[0] * w, p[1] * w, w])
            }).collect();
            for r in 1..=degree {
                for j in (r..=degree).rev() {
                    let (Some(&low), Some(&high)) = (knots.get(span - degree + j), knots.get(span + 1 + j - r)) else { continue };
                    let a = if high > low { (t - low) / (high - low) } else { 0.0 };
                    let (Some(&p), Some(&q)) = (d.get(j - 1), d.get(j)) else { continue };
                    if let Some(x) = d.get_mut(j) { *x = [p[0] + (q[0] - p[0]) * a, p[1] + (q[1] - p[1]) * a, p[2] + (q[2] - p[2]) * a]; }
                }
            }
            if let Some([x, y, w]) = d.last().filter(|p| p[2] != 0.0) { out.push([x / w, y / w]); }
        }
    }
    out
}

/// `\U+00B2` as the character it stands for.
fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\\U+") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        match from.get(3..7).and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
            Some(c) => { out.push(c); rest = from.get(7..).unwrap_or(""); }
            None => { out.push_str("\\U+"); rest = from.get(3..).unwrap_or(""); }
        }
    }
    out + rest
}

/// A short text without its marks: `%%u` underlines, `%%d` is a degree.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let text = unescaped(text);
    let mut rest = text.as_str();
    while let Some(at) = rest.find("%%") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let mark = from.chars().nth(2);
        match mark.map(|c| c.to_ascii_lowercase()) {
            Some('d') => out.push('°'),
            Some('p') => out.push('±'),
            Some('c') => out.push('Ø'),
            Some('%') => out.push('%'),
            Some('u' | 'o' | 'k') => {}
            _ => { out.push_str("%%"); rest = from.get(2..).unwrap_or(""); continue; }
        }
        rest = from.get(3..).unwrap_or("");
    }
    out + rest
}

/// A long text without its formatting (`\fArial|b0;`, `\H2x;`, braces), its lines apart.
fn unformatted(text: &str) -> String {
    let text = plain(text);
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {}
            '^' => match chars.next() { Some('J') => out.push('\n'), Some('I') => out.push(' '), Some('M') | None => {} Some(o) => { out.push('^'); out.push(o) } },
            '\\' => match chars.next() {
                Some('P' | 'X' | 'N') => out.push('\n'),
                Some('~') => out.push(' '),
                Some(o @ ('\\' | '{' | '}')) => out.push(o),
                Some('S') => out.extend(chars.by_ref().take_while(|c| *c != ';').map(|c| if matches!(c, '^' | '#') { '/' } else { c })),
                Some('A' | 'C' | 'c' | 'f' | 'F' | 'H' | 'Q' | 'T' | 'W' | 'p') => { chars.by_ref().find(|c| *c == ';'); }
                _ => {}
            },
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A file of these pairs, written as `code value` separated by `|`.
    pub(crate) fn file(tables: &str, blocks: &str, entities: &str) -> Vec<u8> {
        let part = |name: &str, inner: &str| format!("0 SECTION|2 {name}|{inner}{}0 ENDSEC|", if inner.is_empty() || inner.ends_with('|') { "" } else { "|" });
        let all = format!("0 SECTION|2 HEADER|9 $INSUNITS|70 4|0 ENDSEC|{}{}{}0 EOF", part("TABLES", tables), part("BLOCKS", blocks), part("ENTITIES", entities));
        all.split('|').map(|p| p.split_once(' ').unwrap_or((p, ""))).map(|(c, v)| format!("{c:>3}\r\n{v}\r\n")).collect::<String>().into_bytes()
    }
    fn drawn(entities: &str) -> Drawing {
        read(&file("", "", entities)).unwrap()
    }
    fn near(a: &[[f64; 2]], b: &[[f64; 2]]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6)
    }
    const LINE: &str = "0 LINE|8 Walls|10 0|20 0|11 10|21 5";

    #[test]
    fn layers_are_read_with_what_was_off_or_frozen_and_do_not_differ_by_capitals() {
        let d = read(&file("0 LAYER|2 Walls|62 7|70 0|0 LAYER|2 Off|62 -3|70 0|0 LAYER|2 Frozen|62 3|70 1", "", "0 LINE|8 WALLS|10 0|20 0|11 1|21 1")).unwrap();
        assert_eq!(d.layers.iter().map(|l| (l.name.as_str(), l.on)).collect::<Vec<_>>(), [("Walls", true), ("Off", false), ("Frozen", false)]);
        assert_eq!((d.lines[0].layer, d.unit), (0, 4));
    }

    #[test]
    fn lines_arcs_and_bulges_lie_where_they_belong() {
        assert_eq!(drawn(LINE).lines[0].points, [[0.0, 0.0], [10.0, 5.0]]);
        let quarter = &drawn("0 ARC|8 0|10 1|20 1|40 2|50 0|51 90").lines[0].points;
        assert!(near(&[quarter[0], quarter[quarter.len() - 1]], &[[3.0, 1.0], [1.0, 3.0]]) && quarter.len() > 20);
        assert!(quarter.iter().all(|p| ((p[0] - 1.0).hypot(p[1] - 1.0) - 2.0).abs() < 1e-9));
        // A bulge of 1 is half a circle, against the clock: from (0,0) to (2,0) it goes below.
        let half = &drawn("0 LWPOLYLINE|8 0|70 0|10 0|20 0|42 1|10 2|20 0").lines[0].points;
        assert!(near(&[half[0], half[half.len() - 1]], &[[0.0, 0.0], [2.0, 0.0]]));
        assert!(half.iter().map(|p| p[1]).fold(f64::MAX, f64::min) < -0.99 && half.iter().all(|p| p[1] < 1e-9));
        // Seen from behind, x runs the other way.
        assert_eq!(drawn("0 LWPOLYLINE|8 0|70 1|10 1|20 0|10 2|20 0|10 2|20 3|230 -1").lines[0].points, [[-1.0, 0.0], [-2.0, 0.0], [-2.0, 3.0]]);
        let old = drawn("0 POLYLINE|8 0|70 1|0 VERTEX|8 0|10 0|20 0|0 VERTEX|8 0|10 4|20 0|0 VERTEX|8 0|10 4|20 4|0 SEQEND");
        assert_eq!((old.lines[0].points.len(), old.lines[0].closed, old.lines.len()), (3, true, 1));
    }

    #[test]
    fn a_curve_of_two_points_and_two_handles_is_that_of_bezier() {
        let c = &drawn("0 SPLINE|8 0|71 3|40 0|40 0|40 0|40 0|40 1|40 1|40 1|40 1|10 0|20 0|10 0|20 4|10 4|20 4|10 4|20 0").lines[0].points;
        assert!(near(&[c[0], c[4], c[8]], &[[0.0, 0.0], [2.0, 3.0], [4.0, 0.0]]), "{c:?}");
    }

    #[test]
    fn a_block_is_put_in_turned_scaled_and_in_rows_and_its_layer_0_is_that_of_the_insert() {
        let door = "0 BLOCK|8 0|2 Door|10 1|20 0|0 LINE|8 0|10 1|20 0|11 2|21 0|0 LINE|8 Glass|10 1|20 0|11 1|21 1|0 ENDBLK";
        let d = read(&file("", door, "0 INSERT|8 Doors|2 Door|10 10|20 20|41 2|42 2|50 90")).unwrap();
        assert!(near(&d.lines[0].points, &[[10.0, 20.0], [10.0, 22.0]]) && near(&d.lines[1].points, &[[10.0, 20.0], [8.0, 20.0]]), "{:?}", d.lines);
        assert_eq!([d.lines[0].layer, d.lines[1].layer].map(|l| d.layers[l].name.as_str()), ["Doors", "Glass"]);
        let rows = read(&file("", door, "0 INSERT|8 0|2 Door|10 0|20 0|70 3|71 2|44 5|45 7")).unwrap();
        assert_eq!(rows.lines.len(), 12);
        assert!(near(&rows.lines[10].points, &[[10.0, 7.0], [11.0, 7.0]]), "{:?}", rows.lines[10]);
    }

    #[test]
    fn a_small_file_that_stands_for_billions_of_lines_is_refused() {
        // Each block holds the one before ten times; the first one holds itself.
        let mut blocks = "0 BLOCK|2 b0|10 0|20 0|0 LINE|8 0|10 0|20 0|11 1|21 1|0 INSERT|8 0|2 b0|10 0|20 0|0 ENDBLK".to_string();
        for i in 1..15 {
            blocks += &format!("|0 BLOCK|2 b{i}|10 0|20 0{}|0 ENDBLK", format!("|0 INSERT|8 0|2 b{}|10 0|20 0", i - 1).repeat(10));
        }
        assert!(read(&file("", &blocks, "0 INSERT|8 0|2 b14|10 0|20 0")).unwrap_err().contains("too large"));
        let grid = "0 BLOCK|2 empty|10 0|20 0|0 ENDBLK";
        assert!(read(&file("", grid, &format!("{LINE}|0 INSERT|8 0|2 empty|10 0|20 0|70 9223372036854775807|71 9"))).unwrap_err().contains("too large"));
        // One that holds only itself ends by its depth, and that is said.
        let own = read(&file("", "0 BLOCK|2 b|10 0|20 0|0 LINE|8 0|10 0|20 0|11 1|21 1|0 INSERT|8 0|2 b|10 0|20 0|0 ENDBLK", "0 INSERT|8 0|2 b|10 0|20 0")).unwrap();
        assert_eq!((own.lines.len(), own.left_out["INSERT"]), (DEPTH_AT_MOST, 1));
    }

    #[test]
    fn a_long_text_in_a_block_put_in_many_times_is_refused() {
        let blocks = format!("0 BLOCK|2 T|10 0|20 0|0 TEXT|8 0|10 0|20 0|40 1|1 {}|0 ENDBLK", "x".repeat(4_000_000));
        let said = read(&file("", &blocks, "0 LINE|8 0|10 0|20 0|11 9|21 9|0 INSERT|2 T|8 0|10 0|20 0|70 40|71 40|44 5|45 5"));
        assert!(said.as_ref().is_err_and(|e| e.contains("too many elements")), "{:?}", said.map(|d| d.texts.len()));
    }

    #[test]
    fn what_an_object_inside_a_text_says_is_not_taken_for_the_text() {
        let d = drawn("0 LINE|8 0|10 0|20 0|11 9|21 9|0 MTEXT|8 0|10 3|20 4|40 2|1 Hall|101 Embedded Object|10 1|20 0|11 3|21 4|40 9");
        assert!(matches!(d.texts.as_slice(), [t] if t.at == [3.0, 4.0] && t.angle == 0.0 && t.height == 2.0), "{:?}", d.texts);
    }

    #[test]
    fn what_is_no_drawing_is_refused_with_a_sentence_and_nothing_panics() {
        for (bytes, said) in [(&b""[..], "not a DXF"), (b"<svg></svg>", "not a DXF"), (b"PK\x03\x04", "not a DXF"), (b"AutoCAD Binary DXF\r\n\x1a\0", "binary DXF"), (b"AC1032\0\0", "DWG"), (b"0\nSECTION\n2\nHEADER\nx\ny\n", "damaged")] {
            let e = read(bytes).unwrap_err();
            assert!(e.contains(said), "{said}: {e}");
        }
        assert!(read(&file("", "", "")).unwrap_err().contains("no lines"));
        // Numbers that are none, not finite or beyond any place are left out; what is cut off anywhere is read or refused.
        assert!(read(&file("", "", "0 LINE|8 0|10 nan|20 inf|11 1e300|21 x")).is_err());
        let whole = file("0 LAYER|2 Wände|62 7", "0 BLOCK|2 b|10 0|20 0|0 CIRCLE|8 0|10 0|20 0|40 1|0 ENDBLK", "0 INSERT|2 b|10 1|20 1|0 MTEXT|8 0|10 0|20 0|40 1|1 {\\fArial|0 SPLINE|71 99|40 1|10 1|20 1|0 TEXT|1 %%|40 1|10 0|20 0");
        for end in 0..whole.len() {
            let _ = read(whole.get(..end).unwrap()).map(|d| d.plan(None));
        }
    }

    #[test]
    fn texts_lose_their_formatting_and_keep_their_place() {
        let d = drawn(&format!("{LINE}|0 TEXT|8 T|10 1|20 2|40 3|50 90|1 %%uHall%%u 20%%d|0 MTEXT|8 T|10 5|20 5|40 2|41 30|71 5|3 {{\\fArial,b0;Room\\P|1 \\H2x;12\\~m\\U+00B2}}|0 ATTRIB|8 T|70 1|10 0|20 0|40 1|1 hidden"));
        assert_eq!(d.texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["Hall 20°", "Room\n12 m²"]);
        assert_eq!((d.texts[0].at, d.texts[0].angle.round(), d.texts[1].anchor, d.texts[1].width), ([1.0, 2.0], 90.0, [0.5, 0.5], 30.0));
    }

    #[test]
    fn an_older_file_is_read_by_its_code_page() {
        let bytes: Vec<u8> = file("", "", "0 LINE|8 W#nde|10 0|20 0|11 1|21 1").into_iter().map(|b| if b == b'#' { 0xE4 } else { b }).collect();
        assert_eq!(read(&bytes).unwrap().layers[0].name, "Wände");
    }

    #[test]
    fn what_is_not_shown_is_counted() {
        assert_eq!(drawn(&format!("{LINE}|0 HATCH|8 0|0 HATCH|8 0|0 LINE|8 0|67 1|10 0|20 0|11 9|21 9")).left_out, BTreeMap::from([("HATCH".to_string(), 2)]));
    }

    #[test]
    fn a_plan_has_its_corner_at_the_top_left_and_a_part_holds_only_what_reaches_into_it() {
        let two = "0 LWPOLYLINE|8 0|70 1|10 0|20 0|10 100|20 0|10 100|20 50|10 0|20 50|0 LINE|8 0|10 10|20 10|11 20|21 10|0 LINE|8 0|10 80|20 40|11 90|21 40|0 TEXT|8 0|10 80|20 41|40 2|1 East";
        let whole = drawn(two).plan(None).unwrap();
        assert_eq!((whole.w, whole.h, whole.unit, whole.lines.len()), (1_000_000, 509_803, 4, 3));
        assert!((whole.width - 102.0).abs() < 1e-9);
        // The right upper half: the line down on the left is not in it, and what is in it is twice as large.
        let part = drawn(two).plan(Some([0.5, 0.0, 1.0, 0.5])).unwrap();
        assert_eq!((part.lines.len(), part.texts.len(), part.texts[0].8.as_str()), (2, 1, "East"));
        assert!((part.lines[1].2[2] - part.lines[1].2[0] - 2 * (whole.lines[2].2[2] - whole.lines[2].2[0])).abs() < 3);
        for bad in [[0.5, 0.0, 0.5, 1.0], [0.0, 0.0, 1.1, 1.0], [f64::NAN, 0.0, 1.0, 1.0], [0.9, 0.0, 0.1, 1.0]] {
            assert!(drawn(two).plan(Some(bad)).is_err());
        }
    }

    #[test]
    fn the_name_under_a_drawing_is_on_the_plan_and_a_text_far_away_is_not() {
        let plan = drawn("0 LINE|8 0|10 0|20 0|11 100|21 100|0 TEXT|8 0|10 50|20 -8|40 3|1 First floor|0 TEXT|8 0|10 50|20 -900|40 3|1 Lost").plan(None).unwrap();
        assert!(matches!(plan.texts.as_slice(), [t] if t.8 == "First floor"), "{:?}", plan.texts);
    }

    #[test]
    fn a_forgotten_line_far_away_does_not_make_the_building_a_dot() {
        let house: String = (0..200).map(|i| format!("0 LINE|8 0|10 {i}|20 0|11 {i}|21 100|")).collect();
        let plan = drawn(&format!("{house}0 LINE|8 0|10 900000|20 900000|11 900001|21 900001")).plan(None).unwrap();
        assert!(plan.width < 300.0 && plan.lines.len() == 200, "{} {}", plan.width, plan.lines.len());
    }
}
