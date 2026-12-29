//! Raster tiles (PNG, 256 px) drawn from the vector tiles of the Local map file, for Milestone's Smart
//! Client, which shows nothing else. The layers, colours and widths are those of the two styles the page
//! draws with (`api\localstyle`), and only what those use is understood. A block of up to 4 x 4 tiles is
//! drawn as one picture, three times as large, and then made small again (GDI has no antialiasing of
//! its own) and cut, so that a name is not cut at a tile border inside the block.
//!
//! The vector tiles come out of an uploaded file and are read as hostile: our own reader, which skips
//! what it does not know, bounds on what is kept, and nothing that can panic on what is in them.

use std::borrow::Cow;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::io::{Read, Write};
use std::sync::LazyLock;

use serde_json::{Map, Value};

use crate::win::{Canvas, Font, Ink};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Look {
    Dark,
    Light,
}

/// One vector tile for the place `cell` (one of `wanted`): `from` is the tile the data is of, the cell
/// itself or a coarser one above it.
pub struct Source {
    pub cell: (u32, u32, u32),
    pub from: (u32, u32, u32),
    /// As stored, gzipped or not.
    pub data: Vec<u8>,
}

/// A place in the drawn picture, and a line or ring of them.
type Spot = (f64, f64);
type Path = Vec<Spot>;
/// Points rounded for GDI.
type Dots = Vec<(i32, i32)>;
/// Width and colour of the lines drawn together.
type Pen = (u32, u32);
/// The highest zoom of a tile.
pub const ZOOM_AT_MOST: u32 = 22;
const TILE: u32 = 256;
/// How many times larger the picture is drawn than it is kept.
const SS: u32 = 3;
const SCALE: f64 = SS as f64;
/// What GDI is handed stays within the picture and this much around it (drawn pixels): far more than
/// half the widest line, and coordinates of a strongly enlarged tile never leave what GDI can hold.
const MARGIN: f64 = 600.0;

// Upper ends of what one block keeps of its vector tiles; what is beyond them is left out.
const UNPACKED_AT_MOST: usize = 16 * 1024 * 1024;
const POINTS_AT_MOST: usize = 6_000_000;
const FEATURES_AT_MOST: usize = 500_000;
const VALUES_AT_MOST: usize = 500_000;
const TAGS_AT_MOST: usize = 256;
const NAMES_AT_MOST: usize = 20_000;
const NAME_AT_MOST: usize = 200;
const DASHES_AT_MOST: f64 = 20_000.0;
/// Lines handed to GDI in one call.
const LINES_AT_ONCE: usize = 16;
/// Points of one road or river looked at for its name.
const RUN_POINTS_AT_MOST: usize = 5_000;

/// Tiles a side of a block at zoom z: min(4, 2^z).
pub fn side(z: u32) -> u32 {
    1 << z.min(2)
}

/// The vector tiles (zoom, column, row, counted from the north) a block needs, given the zooms of the file.
pub fn wanted(z: u32, bx: u32, by: u32, min_zoom: u32, max_zoom: u32) -> Vec<(u32, u32, u32)> {
    if z > ZOOM_AT_MOST {
        return Vec::new();
    }
    // The styles count in tiles of 512 px, so a 256 px tile of zoom z shows the data of zoom z - 1.
    let shown = z.saturating_sub(1);
    let tiles = side(z);
    let blocks = (1u32 << z) / tiles;
    if min_zoom > max_zoom || min_zoom > shown || bx >= blocks || by >= blocks {
        return Vec::new();
    }
    let zoom = shown.min(max_zoom);
    let shift = z - zoom;
    let span = |b: u32| (b * tiles) >> shift..=(b * tiles + tiles - 1) >> shift;
    span(by).flat_map(|y| span(bx).map(move |x| (zoom, x, y))).collect()
}

/// The PNG files of the block's tiles, row by row from the north west, side(z)*side(z) of them. Blocking work.
pub fn block(look: Look, z: u32, bx: u32, by: u32, sources: &[Source]) -> Result<Vec<Vec<u8>>, String> {
    if z > ZOOM_AT_MOST || bx >= (1u32 << z) / side(z) || by >= (1u32 << z) / side(z) {
        return Err("There is no such tile".to_string());
    }
    let tiles = side(z);
    let size = tiles * TILE * SS;
    let style = &STYLES[match look {
        Look::Dark => 0,
        Look::Light => 1,
    }];
    // Below zoom 1 the styles are read at their zoom 0.
    let zoom = f64::from(z.saturating_sub(1));
    let mut budget = Budget { points: POINTS_AT_MOST, features: FEATURES_AT_MOST, values: VALUES_AT_MOST };
    let drawn: Vec<Drawn> = sources.iter().filter_map(|source| placed(style, z, (bx, by), source, &mut budget)).collect();

    let mut canvas = Canvas::new(size).map_err(|e| format!("The map picture could not be made: {e}"))?;
    canvas.fill(style.background);
    for layer in style.layers.iter().filter(|l| l.kind != Kind::Symbol && l.shows(zoom)) {
        for tile in &drawn {
            let Some(data) = tile.layers.get(&layer.source_layer) else { continue };
            canvas.clip(tile.clip);
            match layer.kind {
                Kind::Fill => fill(&mut canvas, style.background, layer, tile, data, zoom),
                _ => stroke(&mut canvas, style.background, layer, tile, data, zoom),
            }
        }
    }
    canvas.unclip();
    names(&mut canvas, style, &drawn, zoom, f64::from(size));

    let pixels = shrunk(canvas.pixels(), size as usize);
    cut(&pixels, tiles as usize)
}

// ---- the styles ----

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fill,
    Line,
    Symbol,
}

struct Layer {
    kind: Kind,
    source_layer: String,
    min_zoom: f64,
    max_zoom: f64,
    filter: Value,
    paint: Map<String, Value>,
    layout: Map<String, Value>,
}

impl Layer {
    fn shows(&self, zoom: f64) -> bool {
        (self.min_zoom..self.max_zoom).contains(&zoom)
    }
}

#[derive(Default)]
struct Style {
    background: u32,
    layers: Vec<Layer>,
}

static STYLES: LazyLock<[Style; 2]> = LazyLock::new(|| [parsed(include_str!("api/localstyle/dark.json")), parsed(include_str!("api/localstyle/light.json"))]);

fn parsed(text: &str) -> Style {
    let json: Value = serde_json::from_str(text).unwrap_or_default();
    let mut style = Style::default();
    for layer in json.get("layers").and_then(Value::as_array).into_iter().flatten() {
        let object = |name: &str| layer.get(name).and_then(Value::as_object).cloned().unwrap_or_default();
        let paint = object("paint");
        let kind = match layer.get("type").and_then(Value::as_str) {
            Some("fill") => Kind::Fill,
            Some("line") => Kind::Line,
            Some("symbol") => Kind::Symbol,
            Some("background") => {
                style.background = paint.get("background-color").and_then(colour).unwrap_or_default();
                continue;
            }
            _ => continue,
        };
        style.layers.push(Layer {
            kind,
            source_layer: layer.get("source-layer").and_then(Value::as_str).unwrap_or_default().to_string(),
            min_zoom: layer.get("minzoom").and_then(Value::as_f64).unwrap_or(0.0),
            max_zoom: layer.get("maxzoom").and_then(Value::as_f64).unwrap_or(f64::INFINITY),
            filter: layer.get("filter").cloned().unwrap_or_default(),
            paint,
            layout: object("layout"),
        });
    }
    style
}

/// A colour written "#rrggbb", the only way the styles write one.
fn colour(value: &Value) -> Option<u32> {
    let hex = value.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// `over` on `under` with this much of it. GDI cannot see through, so a half transparent colour is mixed
/// with the background of the style, whatever lies under it: good enough for the few layers that have one.
fn blend(under: u32, over: u32, much: f64) -> u32 {
    let much = much.clamp(0.0, 1.0);
    [16, 8, 0].iter().fold(0, |all, shift| {
        let (a, b) = (f64::from((under >> shift) & 0xff), f64::from((over >> shift) & 0xff));
        all | (((a + (b - a) * much).round() as u32) << shift)
    })
}

// ---- expressions ----

/// What an expression can ask about: the zoom and one feature.
struct Seen<'a> {
    zoom: f64,
    geometry: &'static str,
    tags: &'a [u32],
    keys: &'a [String],
    values: &'a [Value],
}

impl<'a> Seen<'a> {
    fn no_feature(zoom: f64) -> Seen<'a> {
        Seen { zoom, geometry: "", tags: &[], keys: &[], values: &[] }
    }

    fn get(&self, name: &str) -> Option<&'a Value> {
        let (keys, values) = (self.keys, self.values);
        self.tags.as_chunks::<2>().0.iter().find_map(|[key, value]| {
            let wanted = keys.get(*key as usize).is_some_and(|k| k == name);
            wanted.then(|| values.get(*value as usize)).flatten()
        })
    }
}

static NOTHING: Value = Value::Null;

/// `==` as the styles mean it: numbers by their worth, whether written whole or not.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

fn written(value: &Value) -> Cow<'_, str> {
    match value {
        Value::String(s) => Cow::Borrowed(s),
        Value::Bool(b) => Cow::Owned(b.to_string()),
        // A whole number has no ".0", however the file stored it.
        Value::Number(n) => Cow::Owned(n.as_f64().map(|f| f.to_string()).unwrap_or_default()),
        _ => Cow::Borrowed(""),
    }
}

fn eval<'a>(expr: &'a Value, seen: &Seen<'a>) -> Cow<'a, Value> {
    let Some(parts) = expr.as_array() else { return Cow::Borrowed(expr) };
    let Some(operator) = parts.first().and_then(Value::as_str) else { return Cow::Borrowed(expr) };
    let part = |i: usize| parts.get(i).unwrap_or(&NOTHING);
    let arg = |i: usize| eval(part(i), seen);
    let rest = parts.get(1..).unwrap_or_default();
    let truth = |b: bool| Cow::Owned(Value::Bool(b));
    match operator {
        "get" => Cow::Borrowed(part(1).as_str().and_then(|n| seen.get(n)).unwrap_or(&NOTHING)),
        "has" => truth(part(1).as_str().and_then(|n| seen.get(n)).is_some()),
        "geometry-type" => Cow::Owned(Value::from(seen.geometry)),
        "zoom" => Cow::Owned(Value::from(seen.zoom)),
        "==" => truth(same(&arg(1), &arg(2))),
        "!=" => truth(!same(&arg(1), &arg(2))),
        "<=" => truth(matches!((arg(1).as_f64(), arg(2).as_f64()), (Some(a), Some(b)) if a <= b)),
        "all" => truth(rest.iter().all(|e| eval(e, seen).as_bool() == Some(true))),
        "coalesce" => rest.iter().map(|e| eval(e, seen)).find(|v| !v.is_null()).unwrap_or(Cow::Borrowed(&NOTHING)),
        "concat" => Cow::Owned(Value::String(rest.iter().map(|e| written(&eval(e, seen)).into_owned()).collect())),
        "to-string" => Cow::Owned(Value::String(written(&arg(1)).into_owned())),
        "case" => {
            let (pairs, otherwise) = rest.as_chunks::<2>();
            let hit = pairs.iter().find(|[when, _]| eval(when, seen).as_bool() == Some(true)).map(|[_, then]| then);
            eval(hit.or_else(|| otherwise.first()).unwrap_or(&NOTHING), seen)
        }
        "match" => {
            let input = arg(1);
            let (pairs, otherwise) = parts.get(2..).unwrap_or_default().as_chunks::<2>();
            let hit = pairs.iter().find(|[label, _]| match label {
                Value::Array(labels) => labels.iter().any(|l| same(l, &input)),
                label => same(label, &input),
            }).map(|[_, then]| then);
            eval(hit.or_else(|| otherwise.first()).unwrap_or(&NOTHING), seen)
        }
        "interpolate" => interpolate(parts, seen),
        _ => Cow::Borrowed(&NOTHING),
    }
}

/// `["interpolate", ["linear"] or ["exponential", base], input, stop, value, …]`, of numbers or colours.
fn interpolate<'a>(parts: &'a [Value], seen: &Seen<'a>) -> Cow<'a, Value> {
    let base = parts.get(1).and_then(|k| k.get(1)).and_then(Value::as_f64).unwrap_or(1.0);
    let Some(x) = parts.get(2).and_then(|e| eval(e, seen).as_f64()) else { return Cow::Borrowed(&NOTHING) };
    let mut below: Option<(f64, &'a Value)> = None;
    for [at, value] in parts.get(3..).unwrap_or_default().as_chunks::<2>().0 {
        let Some(at) = at.as_f64() else { continue };
        if x <= at {
            let Some((low, under)) = below else { return eval(value, seen) };
            let (span, way) = (at - low, x - low);
            let t = if span <= 0.0 {
                0.0
            } else if (base - 1.0).abs() < 1e-6 {
                way / span
            } else {
                (base.powf(way) - 1.0) / (base.powf(span) - 1.0)
            };
            let (a, b) = (eval(under, seen), eval(value, seen));
            if let (Some(a), Some(b)) = (a.as_f64(), b.as_f64()) {
                return Cow::Owned(Value::from(a + (b - a) * t));
            }
            return match (colour(&a), colour(&b)) {
                (Some(from), Some(to)) => Cow::Owned(Value::String(format!("#{:06x}", blend(from, to, t)))),
                _ => a,
            };
        }
        below = Some((at, value));
    }
    below.map_or(Cow::Borrowed(&NOTHING), |(_, value)| eval(value, seen))
}

fn reads_feature(expr: &Value) -> bool {
    expr.as_array().is_some_and(|parts| matches!(parts.first().and_then(Value::as_str), Some("get" | "has" | "geometry-type")) || parts.iter().any(reads_feature))
}

/// A paint or layout property at one zoom: reckoned once when it asks nothing of the feature.
struct Property<'s> {
    fixed: Option<Value>,
    expr: &'s Value,
}

impl<'s> Property<'s> {
    fn new(of: &'s Map<String, Value>, name: &str, zoom: f64) -> Property<'s> {
        let expr = of.get(name).unwrap_or(&NOTHING);
        let fixed = (!reads_feature(expr)).then(|| eval(expr, &Seen::no_feature(zoom)).into_owned());
        Property { fixed, expr }
    }

    fn of<'a>(&'a self, seen: &Seen<'a>) -> Cow<'a, Value> {
        match &self.fixed {
            Some(value) => Cow::Borrowed(value),
            None => eval(self.expr, seen),
        }
    }

    fn number<'a>(&'a self, seen: &Seen<'a>, otherwise: f64) -> f64 {
        self.of(seen).as_f64().filter(|n| n.is_finite()).unwrap_or(otherwise)
    }

    fn colour<'a>(&'a self, seen: &Seen<'a>) -> u32 {
        colour(&self.of(seen)).unwrap_or_default()
    }
}

// ---- reading a vector tile (Mapbox Vector Tile 2.1) ----

/// What is left of the protobuf being read.
struct Pbf<'a>(&'a [u8]);

enum Field<'a> {
    Varint(u64),
    Eight([u8; 8]),
    Bytes(&'a [u8]),
    Four([u8; 4]),
}

impl<'a> Pbf<'a> {
    fn varint(&mut self) -> Option<u64> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = self.0.split_first()?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(value);
            }
        }
        None
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let head = self.0.get(..n)?;
        self.0 = self.0.get(n..)?;
        Some(head)
    }

    /// The next field and its number; `None` at the end and at what cannot be read, which `whole` tells apart.
    fn field(&mut self) -> Option<(u64, Field<'a>)> {
        let key = self.varint()?;
        let field = match key & 7 {
            0 => Field::Varint(self.varint()?),
            1 => Field::Eight(self.take(8)?.try_into().ok()?),
            2 => {
                let len = usize::try_from(self.varint()?).ok()?;
                Field::Bytes(self.take(len)?)
            }
            5 => Field::Four(self.take(4)?.try_into().ok()?),
            _ => return None,
        };
        Some((key >> 3, field))
    }
}

/// Every field of a message; `None` when it is broken somewhere.
fn whole(data: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    let mut message = Pbf(data);
    let mut fields = Vec::new();
    while !message.0.is_empty() {
        // A message of millions of empty fields is not a map tile.
        if fields.len() >= FEATURES_AT_MOST {
            return None;
        }
        fields.push(message.field()?);
    }
    Some(fields)
}

struct Budget {
    points: usize,
    features: usize,
    values: usize,
}

struct Feature {
    /// 1 point, 2 line, 3 polygon.
    kind: u8,
    tags: Vec<u32>,
    parts: Vec<Vec<(i32, i32)>>,
}

impl Feature {
    fn geometry(&self) -> &'static str {
        match self.kind {
            1 => "Point",
            2 => "LineString",
            _ => "Polygon",
        }
    }
}

struct Data {
    /// Version 2 of the format says by the direction of a ring whether it begins an area or is a hole.
    version: u64,
    extent: u32,
    keys: Vec<String>,
    values: Vec<Value>,
    features: Vec<Feature>,
}

impl Data {
    fn seen<'a>(&'a self, feature: &'a Feature, zoom: f64) -> Seen<'a> {
        Seen { zoom, geometry: feature.geometry(), tags: &feature.tags, keys: &self.keys, values: &self.values }
    }

    /// The features the layer's filter lets through.
    fn matching<'a>(&'a self, layer: &'a Layer, zoom: f64) -> impl Iterator<Item = (&'a Feature, Seen<'a>)> {
        self.features.iter().filter_map(move |feature| {
            let seen = self.seen(feature, zoom);
            (layer.filter.is_null() || eval(&layer.filter, &seen).as_bool() == Some(true)).then_some((feature, seen))
        })
    }
}

/// The layers of a tile the style draws; `None` when the tile cannot be read.
fn decode(data: &[u8], style: &Style, budget: &mut Budget) -> Option<HashMap<String, Data>> {
    let unpacked = if data.starts_with(&[0x1f, 0x8b]) {
        let mut out = Vec::new();
        flate2::read::MultiGzDecoder::new(data).take(UNPACKED_AT_MOST as u64 + 1).read_to_end(&mut out).ok()?;
        Cow::Owned(out)
    } else {
        Cow::Borrowed(data)
    };
    if unpacked.len() > UNPACKED_AT_MOST {
        return None;
    }
    let mut layers = HashMap::new();
    for (number, field) in whole(&unpacked)? {
        let (3, Field::Bytes(bytes)) = (number, field) else { continue };
        let fields = whole(bytes)?;
        let name = fields.iter().find_map(|f| match f {
            (1, Field::Bytes(name)) => std::str::from_utf8(name).ok(),
            _ => None,
        });
        // Layers nobody draws are not looked into, and of two with one name the first counts.
        let Some(name) = name.filter(|n| style.layers.iter().any(|l| l.source_layer == *n) && !layers.contains_key(*n)) else { continue };
        layers.insert(name.to_string(), layer_of(fields, budget)?);
    }
    Some(layers)
}

fn layer_of(fields: Vec<(u64, Field<'_>)>, budget: &mut Budget) -> Option<Data> {
    let mut data = Data { version: 1, extent: 4096, keys: Vec::new(), values: Vec::new(), features: Vec::new() };
    for (number, field) in fields {
        match (number, field) {
            (2, Field::Bytes(bytes)) if budget.features > 0 && budget.points > 0 => {
                budget.features -= 1;
                if let Some(feature) = feature_of(bytes, budget)? {
                    data.features.push(feature);
                }
            }
            (3, Field::Bytes(bytes)) if budget.values > 0 => {
                budget.values -= 1;
                data.keys.push(String::from_utf8_lossy(bytes).into_owned());
            }
            (4, Field::Bytes(bytes)) if budget.values > 0 => {
                budget.values -= 1;
                data.values.push(value_of(bytes)?);
            }
            (15, Field::Varint(version)) => data.version = version,
            (5, Field::Varint(extent)) => data.extent = u32::try_from(extent).ok()?,
            _ => {}
        }
    }
    (data.extent > 0).then_some(data)
}

fn value_of(bytes: &[u8]) -> Option<Value> {
    let mut value = Value::Null;
    for (number, field) in whole(bytes)? {
        value = match (number, field) {
            (1, Field::Bytes(text)) => Value::String(String::from_utf8_lossy(text).into_owned()),
            (2, Field::Four(b)) => Value::from(f64::from(f32::from_le_bytes(b))),
            (3, Field::Eight(b)) => Value::from(f64::from_le_bytes(b)),
            // int64 is written as its two's complement.
            (4, Field::Varint(n)) => Value::from(n as i64),
            (5, Field::Varint(n)) => Value::from(n),
            (6, Field::Varint(n)) => Value::from(((n >> 1) as i64) ^ -((n & 1) as i64)),
            (7, Field::Varint(n)) => Value::Bool(n != 0),
            _ => continue,
        };
    }
    Some(value)
}

/// One feature; `Some(None)` for one with nothing to draw.
fn feature_of(bytes: &[u8], budget: &mut Budget) -> Option<Option<Feature>> {
    let mut feature = Feature { kind: 0, tags: Vec::new(), parts: Vec::new() };
    let mut geometry: &[u8] = &[];
    for (number, field) in whole(bytes)? {
        match (number, field) {
            (2, Field::Bytes(packed)) => {
                let mut tags = Pbf(packed);
                while !tags.0.is_empty() && feature.tags.len() < TAGS_AT_MOST {
                    feature.tags.push(u32::try_from(tags.varint()?).unwrap_or(u32::MAX));
                }
            }
            (3, Field::Varint(kind)) => feature.kind = u8::try_from(kind).unwrap_or(0),
            (4, Field::Bytes(packed)) => geometry = packed,
            _ => {}
        }
    }
    if !(1..=3).contains(&feature.kind) {
        return Some(None);
    }
    feature.parts = parts_of(geometry, feature.kind, budget)?;
    Some((!feature.parts.is_empty()).then_some(feature))
}

/// The points of a geometry: every MoveTo starts a part (a point, a line or a ring).
fn parts_of(packed: &[u8], kind: u8, budget: &mut Budget) -> Option<Vec<Vec<(i32, i32)>>> {
    let mut input = Pbf(packed);
    let mut parts: Vec<Vec<(i32, i32)>> = Vec::new();
    let (mut x, mut y) = (0i32, 0i32);
    // Parameters are zigzag numbers of 32 bits, added up without regard to overflow: a wrong tile only draws wrong.
    let step = |input: &mut Pbf| -> Option<i32> {
        let n = input.varint()? as u32;
        Some(((n >> 1) as i32) ^ -((n & 1) as i32))
    };
    while !input.0.is_empty() && budget.points > 0 {
        let command = input.varint()?;
        let (id, count) = (command & 7, command >> 3);
        match id {
            1 | 2 => {
                // A count beyond the data fails where the data ends: the loop is never longer than it.
                for _ in 0..count {
                    if budget.points == 0 {
                        break;
                    }
                    x = x.wrapping_add(step(&mut input)?);
                    y = y.wrapping_add(step(&mut input)?);
                    budget.points -= 1;
                    match parts.last_mut() {
                        Some(part) if id == 2 => part.push((x, y)),
                        _ => parts.push(vec![(x, y)]),
                    }
                }
            }
            // ClosePath: rings are closed when they are drawn.
            7 => {}
            _ => return None,
        }
    }
    let least = match kind {
        1 => 1,
        2 => 2,
        _ => 3,
    };
    parts.retain(|p| p.len() >= least);
    Some(parts)
}

// ---- where a tile lies in the picture ----

struct Drawn {
    /// Left, top, right, bottom of its cell, in drawn pixels.
    clip: (i32, i32, i32, i32),
    cell: [f64; 4],
    /// Where the upper left corner of the data's tile is, and how wide that tile is, in drawn pixels.
    left: f64,
    top: f64,
    width: f64,
    size: f64,
    layers: HashMap<String, Data>,
}

impl Drawn {
    fn at(&self, extent: u32, (x, y): (i32, i32)) -> (f64, f64) {
        let unit = self.width / f64::from(extent);
        (self.left + f64::from(x) * unit, self.top + f64::from(y) * unit)
    }

    /// The box around the picture that GDI is given geometry in.
    fn bounds(&self) -> [f64; 4] {
        [-MARGIN, -MARGIN, self.size + MARGIN, self.size + MARGIN]
    }
}

fn placed(style: &Style, z: u32, (bx, by): (u32, u32), source: &Source, budget: &mut Budget) -> Option<Drawn> {
    let (cell_zoom, cell_x, cell_y) = source.cell;
    let (from_zoom, from_x, from_y) = source.from;
    if cell_zoom > z || from_zoom > cell_zoom {
        return None;
    }
    let tiles = side(z);
    let size = f64::from(tiles * TILE * SS);
    let origin = |b: u32| f64::from(b) * size;
    let width = |zoom: u32| f64::from(TILE * SS) * f64::from(1u32 << (z - zoom));
    let cell_width = width(cell_zoom);
    let (left, top) = (f64::from(cell_x) * cell_width - origin(bx), f64::from(cell_y) * cell_width - origin(by));
    let cell = [left, top, left + cell_width, top + cell_width];
    let inside = |v: f64| v.clamp(0.0, size) as i32;
    let clip = (inside(cell[0]), inside(cell[1]), inside(cell[2]), inside(cell[3]));
    // A cell that is not in this block draws nothing.
    if clip.0 >= clip.2 || clip.1 >= clip.3 {
        return None;
    }
    let from_width = width(from_zoom);
    let layers = decode(&source.data, style, budget)?;
    Some(Drawn { clip, cell, left: f64::from(from_x) * from_width - origin(bx), top: f64::from(from_y) * from_width - origin(by), width: from_width, size, layers })
}

// ---- areas and lines ----

fn rounded(path: &[Spot]) -> Dots {
    path.iter().map(|&(x, y)| (x.round() as i32, y.round() as i32)).collect()
}

/// A path rounded for GDI without the points nobody could tell apart: one nearer than half a pixel of the
/// finished map to the point kept before it goes; the ends stay.
fn thinned(path: &[Spot]) -> Dots {
    let mut kept: Path = Vec::with_capacity(path.len());
    for (i, &point) in path.iter().enumerate() {
        if i + 1 == path.len() || kept.last().is_none_or(|&last| length(last, point) >= SCALE / 2.0) {
            kept.push(point);
        }
    }
    rounded(&kept)
}

/// A ring cut to a box (Sutherland and Hodgman).
fn ring_in(ring: Path, [left, top, right, bottom]: [f64; 4]) -> Path {
    // Each edge: which coordinate, the limit, and whether what is kept lies above it.
    [(false, left, true), (true, top, true), (false, right, false), (true, bottom, false)].iter().fold(ring, |ring, &(vertical, limit, above)| {
        let value = |p: Spot| if vertical { p.1 } else { p.0 };
        let kept = |p: Spot| if above { value(p) >= limit } else { value(p) <= limit };
        let mut out = Vec::with_capacity(ring.len());
        let Some(&last) = ring.last() else { return out };
        let mut before = last;
        for &point in &ring {
            if kept(point) != kept(before) {
                let t = (limit - value(before)) / (value(point) - value(before));
                out.push((before.0 + (point.0 - before.0) * t, before.1 + (point.1 - before.1) * t));
            }
            if kept(point) {
                out.push(point);
            }
            before = point;
        }
        out
    })
}

/// The part of a segment inside a box (Liang and Barsky).
fn segment_in(a: Spot, b: Spot, [left, top, right, bottom]: [f64; 4]) -> Option<(Spot, Spot)> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a.0 - left), (dx, right - a.0), (-dy, a.1 - top), (dy, bottom - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            from = from.max(q / p);
        } else {
            to = to.min(q / p);
        }
    }
    let at = |t: f64| (a.0 + dx * t, a.1 + dy * t);
    (from <= to).then(|| (if from > 0.0 { at(from) } else { a }, if to < 1.0 { at(to) } else { b }))
}

/// The pieces of a line that are inside a box.
fn line_in(line: &[Spot], bounds: [f64; 4]) -> Vec<Path> {
    let mut pieces: Vec<Path> = Vec::new();
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        let Some((from, to)) = segment_in(*a, *b, bounds) else { continue };
        match pieces.last_mut() {
            Some(piece) if piece.last() == Some(&from) => piece.push(to),
            _ => pieces.push(vec![from, to]),
        }
    }
    pieces
}

fn length(a: Spot, b: Spot) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The dashes of some lines, the pattern (dash, gap, …) in drawn pixels starting anew with each line.
/// The lines as they are when there would be more dashes than anybody could see.
fn dashed(lines: Vec<Path>, pattern: &[f64]) -> Vec<Path> {
    let period: f64 = pattern.iter().sum();
    let total: f64 = lines.iter().flat_map(|l| l.windows(2)).map(|p| match p {
        [a, b] => length(*a, *b),
        _ => 0.0,
    }).sum();
    if period <= 0.0 || total / period * pattern.len() as f64 > DASHES_AT_MOST {
        return lines;
    }
    let mut dashes = Vec::new();
    for line in &lines {
        let mut lengths = pattern.iter().cycle();
        let mut left = lengths.next().copied().unwrap_or(period);
        let mut drawing = true;
        let mut dash: Path = line.first().copied().into_iter().collect();
        for pair in line.windows(2) {
            let [a, b] = pair else { continue };
            let whole = length(*a, *b);
            let mut done = 0.0;
            while whole - done > left {
                done += left;
                let at = (a.0 + (b.0 - a.0) * done / whole, a.1 + (b.1 - a.1) * done / whole);
                if drawing {
                    dash.push(at);
                    dashes.push(std::mem::take(&mut dash));
                } else {
                    dash = vec![at];
                }
                drawing = !drawing;
                left = lengths.next().copied().unwrap_or(period);
            }
            left -= whole - done;
            if drawing {
                dash.push(*b);
            }
        }
        if drawing {
            dashes.push(dash);
        }
    }
    dashes
}

/// Twice the area of a ring, below 0 when it goes round the other way.
fn turning(ring: &[(i32, i32)]) -> f64 {
    let ahead = ring.iter().cycle().skip(1);
    ring.iter().zip(ahead).map(|(a, b)| f64::from(a.0) * f64::from(b.1) - f64::from(b.0) * f64::from(a.1)).sum()
}

/// The rings of a feature by the areas they make, each outer ring with the holes that follow it. A file may hold all
/// the woods of a region as one feature, and GDI takes far more than twice as long for twice as many rings. In
/// version 1 the direction says nothing: the rings stay together.
fn areas(rings: &[Vec<(i32, i32)>], version: u64) -> Vec<&[Vec<(i32, i32)>]> {
    if version < 2 {
        return vec![rings];
    }
    rings.chunk_by(|_, next| turning(next) <= 0.0).collect()
}

fn fill(canvas: &mut Canvas, background: u32, layer: &Layer, tile: &Drawn, data: &Data, zoom: f64) {
    let color = Property::new(&layer.paint, "fill-color", zoom);
    let opacity = Property::new(&layer.paint, "fill-opacity", zoom);
    for (feature, seen) in data.matching(layer, zoom).filter(|(f, _)| f.kind == 3) {
        let rgb = blend(background, color.colour(&seen), opacity.number(&seen, 1.0));
        for area in areas(&feature.parts, data.version) {
            let rings: Vec<Dots> = area.iter().filter_map(|ring| {
                let cut = ring_in(ring.iter().map(|&p| tile.at(data.extent, p)).collect(), tile.bounds());
                let ring = thinned(&cut);
                (ring.len() >= 3).then_some(ring)
            }).collect();
            if !rings.is_empty() {
                canvas.polygons(&rings, rgb);
            }
        }
    }
}

fn stroke(canvas: &mut Canvas, background: u32, layer: &Layer, tile: &Drawn, data: &Data, zoom: f64) {
    let color = Property::new(&layer.paint, "line-color", zoom);
    let width = Property::new(&layer.paint, "line-width", zoom);
    let opacity = Property::new(&layer.paint, "line-opacity", zoom);
    let dashes: Vec<f64> = layer.paint.get("line-dasharray").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).collect();
    let round_caps = layer.layout.get("line-cap").and_then(Value::as_str) == Some("round");
    let round_joins = layer.layout.get("line-join").and_then(Value::as_str) == Some("round");
    // Lines of one width and colour are drawn together: one pen instead of one for every road.
    let mut pens: Vec<(Pen, Vec<Dots>)> = Vec::new();
    for (feature, seen) in data.matching(layer, zoom).filter(|(f, _)| f.kind != 1) {
        let wide = width.number(&seen, 1.0) * SCALE;
        if wide <= 0.0 {
            continue;
        }
        // A line thinner than a drawn pixel is one pixel, paler.
        let much = opacity.number(&seen, 1.0) * wide.min(1.0);
        let pen = (wide.round().clamp(1.0, MARGIN) as u32, blend(background, color.colour(&seen), much));
        let mut lines: Vec<Path> = feature.parts.iter().flat_map(|part| {
            let mut path: Path = part.iter().map(|&p| tile.at(data.extent, p)).collect();
            // The outline of an area goes round to where it began.
            if feature.kind == 3 {
                path.extend(path.first().copied());
            }
            line_in(&path, tile.bounds())
        }).collect();
        if !dashes.is_empty() {
            let pattern: Vec<f64> = dashes.iter().map(|d| d.max(0.0) * wide).collect();
            lines = dashed(lines, &pattern);
        }
        let drawn = lines.iter().map(|l| thinned(l));
        match pens.iter_mut().find(|(had, _)| *had == pen) {
            Some((_, all)) => all.extend(drawn),
            None => pens.push((pen, drawn.collect())),
        }
    }
    for ((wide, rgb), lines) in pens {
        // Of all lines of one call GDI makes one outline, which takes far more than twice as long for twice as many.
        for few in lines.chunks(LINES_AT_ONCE) {
            // Dashes have flat ends, as their pattern counts their whole length.
            canvas.lines(few, wide, rgb, round_caps && dashes.is_empty(), round_joins);
        }
    }
}

// ---- names ----

/// A straight stretch of a road or river: how long it is and which way it goes (radians, y downwards).
#[derive(Clone, Copy)]
struct Run {
    length: f64,
    direction: f64,
}

struct Name {
    text: String,
    key: f64,
    at: Spot,
    run: Option<Run>,
}

/// The pieces of one line joined where one ends and the next begins.
fn joined(parts: &[Vec<(i32, i32)>]) -> Vec<Vec<(i32, i32)>> {
    let mut chains: Vec<Vec<(i32, i32)>> = Vec::new();
    let mut points = 0;
    for part in parts {
        points += part.len();
        if points > RUN_POINTS_AT_MOST {
            break;
        }
        if let Some(chain) = chains.iter_mut().find(|c| c.last() == part.first()) {
            chain.extend(part.iter().skip(1));
        } else if let Some(chain) = chains.iter_mut().find(|c| c.first() == part.last()) {
            let mut longer = part.clone();
            longer.extend(chain.iter().skip(1));
            *chain = longer;
        } else {
            chains.push(part.clone());
        }
    }
    chains
}

/// The longest nearly straight stretch of a line (its middle and the chord), `turn` being how far a
/// piece may point away from the first one of the stretch.
fn straightest(line: &[Spot], turn: f64) -> Option<(Spot, Run)> {
    let mut best: Option<(Spot, Run)> = None;
    let mut start: Option<(Spot, f64)> = None;
    for pair in line.windows(2) {
        let [a, b] = pair else { continue };
        if a == b {
            continue;
        }
        let direction = (b.1 - a.1).atan2(b.0 - a.0);
        let off = |first: f64| ((direction - first + PI).rem_euclid(2.0 * PI) - PI).abs();
        let from = match start {
            Some((from, first)) if off(first) <= turn => from,
            _ => {
                start = Some((*a, direction));
                *a
            }
        };
        let long = length(from, *b);
        if best.is_none_or(|(_, run)| long > run.length) {
            best = Some((((from.0 + b.0) / 2.0, (from.1 + b.1) / 2.0), Run { length: long, direction: (b.1 - from.1).atan2(b.0 - from.0) }));
        }
    }
    best
}

/// A name without control characters (but its line breaks), not longer than a map can show.
fn tidy(text: &str) -> String {
    text.chars().filter(|c| *c == '\n' || !c.is_control()).take(NAME_AT_MOST).collect::<String>().trim().to_string()
}

/// The names one layer has in all tiles.
fn gather(layer: &Layer, drawn: &[Drawn], zoom: f64, room: usize) -> Vec<Name> {
    let field = Property::new(&layer.layout, "text-field", zoom);
    let sort = Property::new(&layer.layout, "symbol-sort-key", zoom);
    let along = layer.layout.get("symbol-placement").and_then(Value::as_str) == Some("line");
    let turn = layer.layout.get("text-max-angle").and_then(Value::as_f64).unwrap_or(45.0).to_radians() / 2.0;
    let upper = layer.layout.get("text-transform").and_then(Value::as_str) == Some("uppercase");
    let mut names = Vec::new();
    for tile in drawn {
        let Some(data) = tile.layers.get(&layer.source_layer) else { continue };
        // Along a line for lines, at a point for points: no layer of ours names an area by its middle.
        for (feature, seen) in data.matching(layer, zoom).filter(|(f, _)| f.kind == if along { 2 } else { 1 }) {
            if names.len() >= room {
                return names;
            }
            let mut text = tidy(&written(&field.of(&seen)));
            if upper {
                text = text.to_uppercase();
            }
            if text.is_empty() {
                continue;
            }
            let key = sort.number(&seen, 0.0);
            if along {
                let mut best: Option<(Spot, Run)> = None;
                for chain in joined(&feature.parts) {
                    let path: Path = chain.iter().map(|&p| tile.at(data.extent, p)).collect();
                    for piece in line_in(&path, [0.0, 0.0, tile.size, tile.size]) {
                        if let Some(found) = straightest(&piece, turn) {
                            if best.is_none_or(|(_, run)| found.1.length > run.length) {
                                best = Some(found);
                            }
                        }
                    }
                }
                if let Some((at, run)) = best {
                    names.push(Name { text, key, at, run: Some(run) });
                }
            } else {
                for &point in feature.parts.iter().filter_map(|p| p.first()) {
                    let at = tile.at(data.extent, point);
                    // What lies around the cell is the neighbour's to name.
                    let [left, top, right, bottom] = tile.cell;
                    if (left..right).contains(&at.0) && (top..bottom).contains(&at.1) && names.len() < room {
                        names.push(Name { text: text.clone(), key, at, run: None });
                    }
                }
            }
        }
    }
    names
}

/// The lines of a name, broken at spaces so that none is wider than `widest` where that can be.
fn wrapped(canvas: &mut Canvas, text: &str, font: &Font, widest: f64) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
                continue;
            }
            let longer = format!("{line} {word}");
            if f64::from(canvas.text_size(&longer, font).0) > widest {
                lines.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = longer;
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    lines
}

/// The boxes of the names placed so far, and where each text stands.
#[derive(Default)]
struct Taken {
    boxes: Vec<[f64; 4]>,
    texts: HashMap<String, Vec<Spot>>,
}

impl Taken {
    /// Takes the room of a name when it is all free and inside the picture, and the same text is not
    /// already near. A name across the border of a block is left out: the neighbour is drawn without
    /// knowing of it, and half a name is worse than none.
    fn take(&mut self, name: &Name, boxes: &[[f64; 4]], size: f64) -> bool {
        let near = if name.run.is_some() { 250.0 } else { 32.0 } * SCALE;
        if self.texts.get(&name.text).is_some_and(|at| at.iter().any(|&other| length(other, name.at) < near)) {
            return false;
        }
        // 2 px of room around every name.
        let pad = 2.0 * SCALE;
        let free = boxes.iter().all(|a| {
            a[0] >= 0.0 && a[1] >= 0.0 && a[2] <= size && a[3] <= size && !self.boxes.iter().any(|b| a[0] - pad < b[2] && a[2] + pad > b[0] && a[1] - pad < b[3] && a[3] + pad > b[1])
        });
        if free {
            self.boxes.extend_from_slice(boxes);
            self.texts.entry(name.text.clone()).or_default().push(name.at);
        }
        free
    }
}

/// The names, the most important first: MapLibre places the layers of a style from the last one.
fn names(canvas: &mut Canvas, style: &Style, drawn: &[Drawn], zoom: f64, size: f64) {
    let mut taken = Taken::default();
    let mut room = NAMES_AT_MOST;
    for layer in style.layers.iter().rev().filter(|l| l.kind == Kind::Symbol && l.shows(zoom)) {
        let mut names = gather(layer, drawn, zoom, room);
        room -= names.len().min(room);
        names.sort_by(|a, b| a.key.total_cmp(&b.key));

        let seen = Seen::no_feature(zoom);
        let number = |of: &Map<String, Value>, name: &str, otherwise: f64| Property::new(of, name, zoom).number(&seen, otherwise);
        let em = number(&layer.layout, "text-size", 16.0).clamp(4.0, 64.0) * SCALE;
        let bold = layer.layout.get("text-font").and_then(|f| f.get(0)).and_then(Value::as_str) == Some("Segoe UI Semibold");
        let spacing = number(&layer.layout, "text-letter-spacing", 0.0).clamp(0.0, 1.0) * em;
        let font = Font { height: em.round() as i32, weight: if bold { 600 } else { 400 }, spacing: spacing.round() as i32 };
        let widest = number(&layer.layout, "text-max-width", 10.0) * em;
        let halo = number(&layer.paint, "text-halo-width", 0.0).clamp(0.0, 8.0) * SCALE;
        let ink = Ink {
            color: Property::new(&layer.paint, "text-color", zoom).colour(&seen),
            halo: Property::new(&layer.paint, "text-halo-color", zoom).colour(&seen),
            // The pen is centred on the outline, and the letters cover its inner half.
            halo_width: (2.0 * halo).round() as u32,
        };
        for name in &names {
            match name.run {
                Some(run) => along(canvas, &mut taken, name, run, &font, ink, size),
                None => upright(canvas, &mut taken, name, &font, ink, widest, size),
            }
        }
    }
}

/// A name centred on its point, on as many lines as it needs.
fn upright(canvas: &mut Canvas, taken: &mut Taken, name: &Name, font: &Font, ink: Ink, widest: f64, size: f64) {
    let lines: Vec<(String, i32, i32)> = wrapped(canvas, &name.text, font, widest).into_iter().map(|line| {
        let (w, h) = canvas.text_size(&line, font);
        (line, w, h)
    }).collect();
    let across = lines.iter().map(|l| l.1).max().unwrap_or(0);
    if across <= 0 {
        return;
    }
    let step = f64::from(font.height) * 1.2;
    let high = step * lines.len() as f64;
    let (x, y) = name.at;
    let half = f64::from(across) / 2.0 + f64::from(ink.halo_width) / 2.0;
    if !taken.take(name, &[[x - half, y - high / 2.0, x + half, y + high / 2.0]], size) {
        return;
    }
    let mut middle = y - high / 2.0 + step / 2.0;
    for (line, w, h) in &lines {
        canvas.text(((x - f64::from(*w) / 2.0).round() as i32, (middle - f64::from(*h) / 2.0).round() as i32), 0, line, font, ink);
        middle += step;
    }
}

/// A name written straight along its road or river, never upside down.
fn along(canvas: &mut Canvas, taken: &mut Taken, name: &Name, run: Run, font: &Font, ink: Ink, size: f64) {
    let text = name.text.replace('\n', " ");
    let (w, h) = canvas.text_size(&text, font);
    let (w, h) = (f64::from(w), f64::from(h));
    if w <= 0.0 || h <= 0.0 || w + 4.0 * SCALE > run.length {
        return;
    }
    let mut direction = run.direction;
    if direction.cos() < 0.0 {
        direction += PI;
    }
    let (sin, cos) = direction.sin_cos();
    let (x, y) = name.at;
    // Several small boxes along the text claim less than one box around it when it stands askew.
    let count = (w / h).ceil().clamp(1.0, 64.0) as u32;
    let piece = w / f64::from(count);
    let half_x = cos.abs() * piece / 2.0 + sin.abs() * h / 2.0;
    let half_y = sin.abs() * piece / 2.0 + cos.abs() * h / 2.0;
    let boxes: Vec<[f64; 4]> = (0..count).map(|i| {
        let way = (f64::from(i) + 0.5) * piece - w / 2.0;
        let (cx, cy) = (x + cos * way, y + sin * way);
        [cx - half_x, cy - half_y, cx + half_x, cy + half_y]
    }).collect();
    if !taken.take(name, &boxes, size) {
        return;
    }
    // Half the width back along the line and half the height up across it is the corner GDI turns around.
    let corner = (x - cos * w / 2.0 + sin * h / 2.0, y - sin * w / 2.0 - cos * h / 2.0);
    // GDI turns against the clock, the picture's y runs downwards.
    let angle = (-direction.to_degrees() * 10.0).round().rem_euclid(3600.0) as i32;
    canvas.text((corner.0.round() as i32, corner.1.round() as i32), angle, &text, font, ink);
}

// ---- the picture and its files ----

/// The drawn picture made small: each pixel the mean of 3 x 3 drawn ones, red, green, blue.
fn shrunk(drawn: &[u8], size: usize) -> Vec<u8> {
    let factor = SS as usize;
    let stride = size * 4;
    let mut out = Vec::with_capacity(size / factor * (size / factor) * 3);
    let mut sums = vec![[0u16; 3]; size / factor];
    for rows in drawn.chunks_exact(stride * factor) {
        sums.fill([0; 3]);
        for row in rows.chunks_exact(stride) {
            for (sum, block) in sums.iter_mut().zip(row.chunks_exact(4 * factor)) {
                for [b, g, r, _] in block.as_chunks::<4>().0 {
                    sum[0] += u16::from(*r);
                    sum[1] += u16::from(*g);
                    sum[2] += u16::from(*b);
                }
            }
        }
        let count = (factor * factor) as u16;
        out.extend(sums.iter().flat_map(|sum| sum.map(|channel| ((channel + count / 2) / count) as u8)));
    }
    out
}

/// The tiles of a picture of `tiles` x `tiles`, row by row, each a PNG file.
fn cut(pixels: &[u8], tiles: usize) -> Result<Vec<Vec<u8>>, String> {
    let across = TILE as usize * 3;
    let mut files = Vec::with_capacity(tiles * tiles);
    for band in pixels.chunks_exact(across * tiles * TILE as usize) {
        for column in 0..tiles {
            let rows: Vec<&[u8]> = band.chunks_exact(across * tiles).filter_map(|row| row.get(column * across..(column + 1) * across)).collect();
            files.push(png(&rows).map_err(|e| format!("The map picture could not be packed: {e}"))?);
        }
    }
    Ok(files)
}

/// A PNG file of 8-bit RGB rows, each with the filter (Sub or Up) that leaves the smaller numbers.
fn png(rows: &[&[u8]]) -> std::io::Result<Vec<u8>> {
    let across = rows.first().map_or(0, |r| r.len());
    let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(3));
    let weight = |row: &[u8]| row.iter().map(|&b| u64::from((b as i8).unsigned_abs())).sum::<u64>();
    let mut above = vec![0u8; across];
    for row in rows {
        // Sub compares with the pixel before, 3 bytes back; there is nothing before the first.
        let none = [0u8; 3];
        let left = none.iter().chain(row.iter());
        let sub: Vec<u8> = row.iter().zip(left).map(|(&v, &l)| v.wrapping_sub(l)).collect();
        let up: Vec<u8> = row.iter().zip(&above).map(|(&v, &a)| v.wrapping_sub(a)).collect();
        let (filter, filtered) = if weight(&sub) <= weight(&up) { (1u8, sub) } else { (2u8, up) };
        packer.write_all(&[filter])?;
        packer.write_all(&filtered)?;
        above.copy_from_slice(row);
    }
    let packed = packer.finish()?;

    let mut header = Vec::with_capacity(13);
    header.extend((across as u32 / 3).to_be_bytes());
    header.extend((rows.len() as u32).to_be_bytes());
    // 8 bits a channel, colour type 2 (RGB), the only compression and filter methods, no interlace.
    header.extend([8, 2, 0, 0, 0]);
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, data) in [(b"IHDR", header.as_slice()), (b"IDAT", packed.as_slice()), (b"IEND", b"".as_slice())] {
        file.extend((data.len() as u32).to_be_bytes());
        file.extend(name);
        file.extend(data);
        let mut sum = flate2::Crc::new();
        sum.update(name);
        sum.update(data);
        file.extend(sum.sum().to_be_bytes());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    // A small writer of vector tiles.

    fn varint(out: &mut Vec<u8>, mut n: u64) {
        while n >= 0x80 {
            out.push((n as u8) | 0x80);
            n >>= 7;
        }
        out.push(n as u8);
    }

    fn bytes(out: &mut Vec<u8>, number: u64, data: &[u8]) {
        varint(out, (number << 3) | 2);
        varint(out, data.len() as u64);
        out.extend(data);
    }

    fn packed(numbers: &[u64]) -> Vec<u8> {
        let mut out = vec![];
        numbers.iter().for_each(|&n| varint(&mut out, n));
        out
    }

    fn zigzag(n: i32) -> u64 {
        u64::from(((n << 1) ^ (n >> 31)) as u32)
    }

    /// The commands of parts; `closed` for rings.
    fn commands(parts: &[&[(i32, i32)]], closed: bool) -> Vec<u64> {
        let mut out = vec![];
        let mut at = (0, 0);
        for part in parts {
            for (i, &p) in part.iter().enumerate() {
                if i == 0 {
                    out.push(1 | (1 << 3));
                } else if i == 1 {
                    out.push(2 | ((part.len() as u64 - 1) << 3));
                }
                out.push(zigzag(p.0 - at.0));
                out.push(zigzag(p.1 - at.1));
                at = p;
            }
            if closed {
                out.push(7 | (1 << 3));
            }
        }
        out
    }

    type Made<'a> = (u64, &'a [(&'a str, &'a str)], Vec<u64>);

    fn layer(name: &str, features: &[Made]) -> Vec<u8> {
        let mut out = vec![];
        bytes(&mut out, 1, name.as_bytes());
        let (mut keys, mut values) = (Vec::new(), Vec::new());
        for (kind, properties, geometry) in features {
            let mut tags = vec![];
            for (key, value) in *properties {
                tags.push(keys.len() as u64);
                tags.push(values.len() as u64);
                keys.push(*key);
                values.push(*value);
            }
            let mut feature = vec![];
            bytes(&mut feature, 2, &packed(&tags));
            varint(&mut feature, 3 << 3);
            varint(&mut feature, *kind);
            bytes(&mut feature, 4, &packed(geometry));
            bytes(&mut out, 2, &feature);
        }
        for key in keys {
            bytes(&mut out, 3, key.as_bytes());
        }
        for value in values {
            let mut message = vec![];
            bytes(&mut message, 1, value.as_bytes());
            bytes(&mut out, 4, &message);
        }
        out
    }

    fn tile(layers: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![];
        layers.iter().for_each(|l| bytes(&mut out, 3, l));
        out
    }

    fn square(from: i32, to: i32) -> [(i32, i32); 4] {
        [(from, from), (to, from), (to, to), (from, to)]
    }

    fn water(rings: &[&[(i32, i32)]]) -> Vec<u8> {
        tile(&[layer("water", &[(3, &[], commands(rings, true))])])
    }

    fn city(points: &[(i32, i32)]) -> Vec<u8> {
        let features: Vec<Made> = points.iter().map(|&p| (1, &[("class", "city"), ("name", "Aville")][..], commands(&[&[p]], false))).collect();
        tile(&[layer("place", &features)])
    }

    /// The pixels of one of our own PNG files, red, green, blue.
    fn read(file: &[u8]) -> Vec<u8> {
        assert_eq!(&file[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&file[12..24], [&b"IHDR"[..], &256u32.to_be_bytes(), &256u32.to_be_bytes()].concat().as_slice());
        let mut at = 8;
        let mut packed = vec![];
        while at < file.len() {
            let len = u32::from_be_bytes(file[at..at + 4].try_into().unwrap()) as usize;
            if &file[at + 4..at + 8] == b"IDAT" {
                packed.extend(&file[at + 8..at + 8 + len]);
            }
            at += 12 + len;
        }
        let mut raw = vec![];
        flate2::read::ZlibDecoder::new(packed.as_slice()).read_to_end(&mut raw).unwrap();
        let mut out: Vec<u8> = vec![];
        for row in raw.chunks(1 + 768) {
            let start = out.len();
            for (i, &v) in row[1..].iter().enumerate() {
                let before = match row[0] {
                    1 if i >= 3 => out[start + i - 3],
                    2 if start >= 768 => out[start + i - 768],
                    _ => 0,
                };
                out.push(v.wrapping_add(before));
            }
        }
        assert_eq!(out.len(), 256 * 768);
        out
    }

    fn pixel(files: &[Vec<u8>], x: usize, y: usize) -> u32 {
        let tiles = if files.len() == 16 { 4 } else { 1 };
        let rgb = read(&files[y / 256 * tiles + x / 256]);
        let at = (y % 256) * 768 + (x % 256) * 3;
        u32::from_be_bytes([0, rgb[at], rgb[at + 1], rgb[at + 2]])
    }

    fn source(cell: (u32, u32, u32), from: (u32, u32, u32), data: Vec<u8>) -> Source {
        Source { cell, from, data }
    }

    const WATER: u32 = 0x1b2c3a;
    const GROUND: u32 = 0x141416;

    #[test]
    fn a_block_has_up_to_four_tiles_a_side_and_asks_for_the_data_one_zoom_up() {
        assert_eq!([side(0), side(1), side(2), side(14)], [1, 2, 4, 4]);
        assert_eq!(wanted(0, 0, 0, 0, 12), [(0, 0, 0)]);
        assert_eq!(wanted(1, 0, 0, 0, 12), [(0, 0, 0)]);
        assert_eq!(wanted(2, 0, 0, 0, 12), [(1, 0, 0), (1, 1, 0), (1, 0, 1), (1, 1, 1)]);
        // Beyond the file's last zoom one coarse tile is enlarged.
        assert_eq!(wanted(14, 5, 9, 0, 12), [(12, 5, 9)]);
        assert_eq!(wanted(14, 5, 9, 0, 14), [(13, 10, 18), (13, 11, 18), (13, 10, 19), (13, 11, 19)]);
        assert!(wanted(5, 0, 0, 6, 12).is_empty(), "coarser than the file holds");
        assert!(wanted(2, 1, 0, 0, 12).is_empty(), "there is no such block");
    }

    #[test]
    fn a_block_is_png_tiles_of_the_background_where_there_is_no_data() {
        let files = block(Look::Dark, 2, 0, 0, &[]).unwrap();
        assert_eq!(files.len(), 16);
        for file in &files {
            assert!(read(file).chunks(3).all(|p| p == [0x14, 0x14, 0x16]));
        }
        assert_eq!(pixel(&block(Look::Light, 0, 0, 0, &[]).unwrap(), 10, 10), 0xf4f4f7);
        assert!(block(Look::Dark, 2, 1, 0, &[]).is_err());
    }

    #[test]
    fn water_is_coloured_where_it_is_and_its_hole_is_not() {
        let data = water(&[&square(1000, 3000), &square(1800, 2200)]);
        let files = block(Look::Dark, 2, 0, 0, &[source((1, 0, 0), (1, 0, 0), data)]).unwrap();
        assert_eq!(pixel(&files, 150, 150), WATER);
        assert_eq!(pixel(&files, 250, 250), GROUND);
        assert_eq!(pixel(&files, 400, 150), GROUND);
    }

    #[test]
    fn a_coarser_tile_is_enlarged_and_drawn_in_its_cell_alone() {
        // The north eastern cell of the block, filled from the one tile of zoom 0.
        let data = water(&[&square(500, 3500)]);
        let files = block(Look::Dark, 2, 0, 0, &[source((1, 1, 0), (0, 0, 0), data)]).unwrap();
        assert_eq!(pixel(&files, 750, 250), WATER);
        assert_eq!(pixel(&files, 950, 250), GROUND, "outside the water");
        assert_eq!(pixel(&files, 250, 250), GROUND, "outside the cell");
        assert_eq!(pixel(&files, 750, 750), GROUND, "outside the cell");
    }

    #[test]
    fn a_name_is_written_and_the_same_name_close_by_only_once() {
        let at = |data: Vec<u8>| block(Look::Dark, 6, 0, 0, &[source((5, 0, 0), (5, 0, 0), data)]).unwrap();
        let none = block(Look::Dark, 6, 0, 0, &[]).unwrap();
        let once = at(city(&[(2048, 2048)]));
        assert_ne!(once, none);
        // 24 px apart: the boxes do not touch, the text is the same.
        assert_eq!(at(city(&[(2048, 2048), (2048, 2240)])), once);
        assert_ne!(at(city(&[(2048, 2048), (2048, 3200)])), once, "far apart both are written");
    }

    #[test]
    fn a_road_has_its_line_and_its_name_along_it() {
        let road = |name: bool| {
            let line = commands(&[&[(400, 1200), (3600, 2800)]], false);
            let mut layers = vec![layer("transportation", &[(2, &[("class", "primary")], line.clone())])];
            if name {
                layers.push(layer("transportation_name", &[(2, &[("class", "primary"), ("name", "Long Road")], line)]));
            }
            block(Look::Light, 14, 0, 0, &[source((13, 0, 0), (13, 0, 0), tile(&layers))]).unwrap()
        };
        let plain = road(false);
        assert_eq!(pixel(&plain, 256, 253), 0xffffff);
        assert_ne!(road(true), plain);
    }

    fn read_as_tile(data: &[u8]) {
        let mut budget = Budget { points: POINTS_AT_MOST, features: FEATURES_AT_MOST, values: VALUES_AT_MOST };
        decode(data, &STYLES[0], &mut budget);
    }

    #[test]
    fn every_area_of_a_feature_is_drawn_on_its_own_with_its_holes() {
        let square = |x: i32, side: i32| vec![(x, 0), (x + side, 0), (x + side, side), (x, side)];
        let hole = |x: i32| square(x, 2).into_iter().rev().collect::<Vec<_>>();
        let rings = vec![square(0, 10), hole(2), hole(6), square(20, 10), square(40, 10), hole(42)];
        assert_eq!(areas(&rings, 2).iter().map(|a| a.len()).collect::<Vec<_>>(), [3, 1, 2]);
        assert_eq!(areas(&rings, 1).len(), 1, "version 1 does not say which ring is a hole");
    }

    #[test]
    fn a_line_loses_the_points_nobody_can_tell_apart_and_keeps_its_ends() {
        let fine: Path = (0..=1000).map(|i| (f64::from(i) / 100.0, 0.0)).collect();
        let kept = thinned(&fine);
        assert!(kept.len() <= 8 && kept.first() == Some(&(0, 0)) && kept.last() == Some(&(10, 0)), "{kept:?}");
        assert_eq!(thinned(&[(0.0, 0.0), (9.0, 0.0), (9.0, 9.0)]), vec![(0, 0), (9, 0), (9, 9)]);
        assert_eq!(thinned(&[(5.0, 5.0), (5.1, 5.0)]).len(), 2, "a line is never less than its two ends");
    }

    #[test]
    fn a_hostile_tile_is_drawn_as_far_as_it_goes_and_never_panics() {
        let good = tile(&[layer("water", &[(3, &[("class", "lake")], commands(&[&square(10, 4000)], true))]), layer("place", &[(1, &[("class", "city"), ("name", "A")], commands(&[&[(9, 9)]], false))])]);
        let draw = |data: Vec<u8>| assert!(block(Look::Dark, 0, 0, 0, &[source((0, 0, 0), (0, 0, 0), data)]).is_ok());
        for end in 0..=good.len() {
            read_as_tile(&good[..end]);
            if end % 16 == 0 {
                draw(good[..end].to_vec());
            }
        }
        // Random bytes, always the same ones (xorshift).
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..3000 {
            let mut data: Vec<u8> = (0..next() % 200).map(|_| next() as u8).collect();
            read_as_tile(&data);
            // Random bytes inside a layer of the right name reach further in.
            let mut inner = vec![];
            bytes(&mut inner, 1, b"water");
            bytes(&mut inner, 2, &data);
            data = tile(&[inner]);
            read_as_tile(&data);
            if round % 500 == 0 {
                draw(data);
            }
        }
        // A count of half a billion points, tags that point nowhere, an extent of nothing, coordinates at the ends.
        draw(tile(&[layer("water", &[(3, &[], vec![1 | (0x1FFF_FFFF << 3), 2, 2])])]));
        let mut feature = vec![];
        bytes(&mut feature, 2, &packed(&[u64::MAX, u64::MAX, 7]));
        varint(&mut feature, 3 << 3);
        varint(&mut feature, 3);
        let far = [(i32::MIN, i32::MIN), (i32::MAX, i32::MIN), (i32::MAX, i32::MAX)];
        bytes(&mut feature, 4, &packed(&commands_far(&far)));
        let mut inner = vec![];
        bytes(&mut inner, 1, b"water");
        bytes(&mut inner, 2, &feature);
        draw(tile(&[inner.clone()]));
        varint(&mut inner, 5 << 3);
        varint(&mut inner, 0);
        draw(tile(&[inner]));
        assert!(block(Look::Dark, 22, 0, 0, &[source((0, 0, 0), (0, 0, 0), good.clone())]).is_ok(), "enlarged as far as it goes");
        assert!(block(Look::Dark, 1, 0, 0, &[source((9, 0, 0), (0, 0, 0), good)]).is_ok(), "a cell that cannot be is left out");
    }

    /// A ring whose steps are as long as 32 bits hold.
    fn commands_far(ring: &[(i32, i32)]) -> Vec<u64> {
        let mut out = vec![];
        let mut at = (0i32, 0i32);
        for (i, &p) in ring.iter().enumerate() {
            if i < 2 {
                out.push(if i == 0 { 1 | (1 << 3) } else { 2 | ((ring.len() as u64 - 1) << 3) });
            }
            out.push(zigzag(p.0.wrapping_sub(at.0)));
            out.push(zigzag(p.1.wrapping_sub(at.1)));
            at = p;
        }
        out
    }

    /// Every operator the styles use is one `eval` knows.
    fn known(expr: &Value) {
        let Some(parts) = expr.as_array() else { return };
        let Some(operator) = parts.first().and_then(Value::as_str) else { return };
        match operator {
            "interpolate" => {
                assert!(matches!(parts[1][0].as_str(), Some("linear" | "exponential")));
                parts[2..].iter().for_each(known);
            }
            "match" => {
                known(&parts[1]);
                parts[2..].iter().skip(1).step_by(2).for_each(known);
                known(parts.last().unwrap());
            }
            "get" | "has" | "==" | "!=" | "<=" | "all" | "coalesce" | "case" | "concat" | "to-string" | "geometry-type" | "zoom" => parts[1..].iter().for_each(known),
            other => panic!("an expression nobody evaluates: {other}"),
        }
    }

    #[test]
    fn every_layer_of_both_styles_is_understood() {
        let properties = ["fill-color", "fill-opacity", "line-color", "line-width", "line-opacity", "line-dasharray", "line-cap", "line-join", "text-field", "text-font", "text-max-width", "symbol-placement", "text-max-angle", "text-size", "symbol-sort-key", "text-transform", "text-letter-spacing", "text-color", "text-halo-color", "text-halo-width", "background-color"];
        for (text, style) in [include_str!("api/localstyle/dark.json"), include_str!("api/localstyle/light.json")].into_iter().zip(STYLES.iter()) {
            let json: Value = serde_json::from_str(text).unwrap();
            let layers = json["layers"].as_array().unwrap();
            assert_eq!(style.layers.len(), layers.len() - 1, "all but the background");
            assert_ne!(style.background, 0);
            for layer in layers {
                if let Some(filter) = layer.get("filter") {
                    known(filter);
                }
                for group in ["paint", "layout"] {
                    for (name, value) in layer.get(group).and_then(Value::as_object).into_iter().flatten() {
                        assert!(properties.contains(&name.as_str()), "a property nobody draws: {name}");
                        // These two are lists, not expressions.
                        if name != "text-font" && name != "line-dasharray" {
                            known(value);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn expressions_say_what_maplibre_would() {
        let keys = ["ele".to_string(), "class".to_string()];
        let values = [Value::from(1200.0), Value::from("minor")];
        let tags = [0, 0, 1, 1];
        let seen = Seen { zoom: 12.5, geometry: "Point", tags: &tags, keys: &keys, values: &values };
        let of = |text: &str| {
            let expr: Value = serde_json::from_str(text).unwrap();
            eval(&expr, &seen).into_owned()
        };
        assert_eq!(of(r#"["concat",["to-string",["get","ele"]]," m"]"#), "1200 m");
        assert_eq!(of(r#"["match",["get","class"],["service","minor"],1,2]"#), 1);
        assert_eq!(of(r#"["match",["get","none"],"a",1,2]"#), 2);
        assert_eq!(of(r#"["==",["get","ele"],1200]"#), true);
        assert_eq!(of(r#"["!=",["get","none"],1]"#), true);
        assert_eq!(of(r#"["<=",["get","none"],4]"#), false);
        assert_eq!(of(r#"["interpolate",["linear"],["zoom"],12,1,13,2]"#), 1.5);
        assert_eq!(of(r##"["interpolate",["linear"],["zoom"],9,"#000000",25,"#202020"]"##), "#070707");
    }
}
