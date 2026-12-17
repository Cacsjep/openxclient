//! AV1 as a recording server sends it (documented by Milestone under "Video sub-formats": one
//! temporal unit a packet, in the low-overhead format of section 5.2 of the AV1 specification, with a
//! sequence header in every key frame): its units (OBUs), whether a picture is a key frame, and what
//! the sequence header says. `h26x.rs` asks here for a stream of this codec.

use crate::h26x::{Bits, Shape};

const SEQUENCE: u8 = 1;
const DELIMITER: u8 = 2;
const FRAME_HEADER: u8 = 3;
const TILE_GROUP: u8 = 4;
const FRAME: u8 = 6;
const TILE_LIST: u8 = 8;
const PADDING: u8 = 15;

/// One unit: its kind, its header (one byte, or two with an extension) and what it holds.
struct Obu<'a> {
    kind: u8,
    header: &'a [u8],
    body: &'a [u8],
}

/// The units of a picture, up to the first that does not fit in it.
fn obus(b: &[u8]) -> Vec<Obu<'_>> {
    let (mut out, mut rest) = (vec![], b);
    while let Some(&first) = rest.first() {
        let long = 1 + usize::from(first & 4 != 0);
        if first & 0x80 != 0 || rest.len() < long {
            break;
        }
        let (header, after) = rest.split_at(long);
        // Without a size of its own a unit reaches to the end.
        let sized = if first & 2 != 0 { leb128(after) } else { Some((after.len(), 0)) };
        let Some(body) = sized.and_then(|(size, at)| after.get(at..at.checked_add(size)?).map(|body| (body, at + size))) else { break };
        out.push(Obu { kind: (first >> 3) & 15, header, body: body.0 });
        rest = &after[body.1..];
    }
    out
}

/// A number in groups of seven bits, and how many bytes it took.
fn leb128(b: &[u8]) -> Option<(usize, usize)> {
    let mut value = 0u64;
    for (i, byte) in b.iter().take(8).enumerate() {
        value |= u64::from(byte & 0x7F) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((usize::try_from(value).ok()?, i + 1));
        }
    }
    None
}

/// A unit with its size written into it.
fn write(out: &mut Vec<u8>, obu: &Obu) {
    out.push(obu.header[0] | 2);
    out.extend_from_slice(&obu.header[1..]);
    let mut size = obu.body.len();
    loop {
        let more = size > 0x7F;
        out.push((size & 0x7F) as u8 | if more { 0x80 } else { 0 });
        size >>= 7;
        if !more {
            break;
        }
    }
    out.extend_from_slice(obu.body);
}

/// The sequence header of a picture, as a unit of its own.
pub fn sequence(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    write(&mut out, obus(b).iter().find(|o| o.kind == SEQUENCE)?);
    Some(out)
}

pub fn has_picture(b: &[u8]) -> bool {
    obus(b).iter().any(|o| matches!(o.kind, FRAME_HEADER | TILE_GROUP | FRAME))
}

/// Whether decoding can begin here: the first frame is a key frame, and not one shown again.
pub fn is_key(b: &[u8]) -> bool {
    obus(b).iter().find(|o| matches!(o.kind, FRAME_HEADER | FRAME)).and_then(|o| o.body.first()).is_some_and(|first| first & 0xE0 == 0)
}

/// A picture as a file holds it: every unit with its size, without the delimiters and fillers that
/// have no place in MP4 and Matroska.
pub fn sample(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 8);
    for obu in obus(b).iter().filter(|o| !matches!(o.kind, DELIMITER | TILE_LIST | PADDING)) {
        write(&mut out, obu);
    }
    out
}

/// What a sequence header says of the stream.
#[derive(Debug, PartialEq)]
pub struct Head {
    pub width: u32,
    pub height: u32,
    profile: u8,
    level: u8,
    tier: u8,
    depth: u8,
    mono: bool,
    /// Whether the colour planes are half as wide and half as high, and where their samples lie.
    sub_x: bool,
    sub_y: bool,
    position: u8,
}

/// Reads a sequence header unit (section 5.5 of the specification).
pub fn head(unit: &[u8]) -> Option<Head> {
    let all = obus(unit);
    let mut r = Bits::new(all.iter().find(|o| o.kind == SEQUENCE)?.body);
    let profile = r.u(3)? as u8;
    let _still = r.u(1)?;
    let reduced = r.u(1)? == 1;
    let (mut level, mut tier) = (0, 0);
    if reduced {
        level = r.u(5)? as u8;
    } else {
        let mut delay_bits = None;
        if r.u(1)? == 1 {
            r.skip(64)?; // the units of the display clock
            if r.u(1)? == 1 {
                r.ue()?;
            }
            if r.u(1)? == 1 {
                delay_bits = Some(r.u(5)? as usize + 1);
                r.skip(42)?;
            }
        }
        let display_delay = r.u(1)? == 1;
        for point in 0..=r.u(5)? {
            r.skip(12)?;
            let l = r.u(5)? as u8;
            let t = if l > 7 { r.u(1)? as u8 } else { 0 };
            if point == 0 {
                (level, tier) = (l, t);
            }
            if let Some(bits) = delay_bits {
                if r.u(1)? == 1 {
                    r.skip(2 * bits + 1)?;
                }
            }
            if display_delay && r.u(1)? == 1 {
                r.skip(4)?;
            }
        }
    }
    let (wide, high) = (r.u(4)? + 1, r.u(4)? + 1);
    let (width, height) = (r.u(wide)? + 1, r.u(high)? + 1);
    if !reduced && r.u(1)? == 1 {
        r.skip(7)?;
    }
    r.skip(3)?;
    if !reduced {
        r.skip(4)?;
        let order = r.u(1)? == 1;
        if order {
            r.skip(2)?;
        }
        let screen_content = r.u(1)? == 1 || r.u(1)? == 1;
        if screen_content && r.u(1)? == 0 {
            r.skip(1)?;
        }
        if order {
            r.skip(3)?;
        }
    }
    r.skip(3)?;
    let high_depth = r.u(1)? == 1;
    let depth = match high_depth {
        true if profile == 2 && r.u(1)? == 1 => 12,
        true => 10,
        false => 8,
    };
    let mono = profile != 1 && r.u(1)? == 1;
    let colours = if r.u(1)? == 1 { Some((r.u(8)?, r.u(8)?, r.u(8)?)) } else { None };
    let (mut sub_x, mut sub_y, mut position) = (true, true, 0);
    if mono {
        r.skip(1)?;
    } else if colours == Some((1, 13, 0)) {
        (sub_x, sub_y) = (false, false); // RGB
    } else {
        r.skip(1)?;
        (sub_x, sub_y) = match profile {
            0 => (true, true),
            1 => (false, false),
            _ if depth == 12 => {
                let x = r.u(1)? == 1;
                (x, x && r.u(1)? == 1)
            }
            _ => (true, false),
        };
        if sub_x && sub_y {
            position = r.u(2)? as u8;
        }
    }
    Some(Head { width, height, profile, level, tier, depth, mono, sub_x, sub_y, position })
}

impl Head {
    /// The codec as WebCodecs names it: `av01.0.08M.08`.
    pub fn codec_string(&self) -> String {
        format!("av01.{}.{:02}{}.{:02}", self.profile, self.level, if self.tier == 1 { 'H' } else { 'M' }, self.depth)
    }

    /// The decoder configuration record of a file (`av1C`), with the sequence header in it.
    pub fn record(&self, sequence: &[u8]) -> Vec<u8> {
        let flags = (self.tier << 7) | (u8::from(self.depth > 8) << 6) | (u8::from(self.depth == 12) << 5) | (u8::from(self.mono) << 4) | (u8::from(self.sub_x) << 3) | (u8::from(self.sub_y) << 2) | self.position;
        [&[0x81, (self.profile << 5) | self.level, flags, 0], sequence].concat()
    }

    pub fn shape(&self) -> Shape {
        let chroma = match (self.mono, self.sub_x, self.sub_y) {
            (true, ..) => 0,
            (_, true, true) => 1,
            (_, true, false) => 2,
            _ => 3,
        };
        Shape { width: self.width, height: self.height, chroma, luma_depth: self.depth - 8, chroma_depth: self.depth - 8 }
    }
}

/// Pictures of 64 x 48 as Chrome's encoder made them, for the tests of this and the other video files.
#[cfg(test)]
pub mod samples {
    pub const KEY: &str = concat!(
        "12000a0c00000002aff78034404340413258104a00082082100024dd2b9406d61719df5d64037326fbb4a23bb842ad80b20a221cff986e32faec9d70",
        "157b27112ff5d2926a24483ee4489ba65ff8f44fc70812e224d085c8aca243ed51ccf7bbc316e675191abe2bc380",
    );
    pub const DELTA: &str = concat!(
        "120032da0130c040fdf841650f008000400000000000000410410241008000d5e9e27061eb4c18d1e1ca6e94a2340eb8a5062057746e563e89e544a8",
        "d5d389744d54c4774093e377041676d0e02022b0c085ae20621070038d45a1db3505e0ba434e9f0bc02a5d93a2cd252de36e86e783118f710dff85c6",
        "eb3ab617dd2c55fa3c8222ff9e728455aec18fa0327a9ffc5c23a9a490a287aad888098c11c9ab4edfb2792b4b24d902a2b59689306b48df931634ed",
        "60df53e78491c7b90f524a8f3041d34b73f4b1d209c6417a385a01f7d75194b34b8edc0000b47f4c852768",
    );

    pub fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;

    #[test]
    fn a_key_frame_of_av1_is_told_from_one_that_needs_others() {
        let (key, delta) = (bytes(KEY), bytes(DELTA));
        assert!(is_key(&key) && has_picture(&key) && sequence(&key).is_some());
        assert!(!is_key(&delta) && has_picture(&delta) && sequence(&delta).is_none());
        // A delimiter and a sequence header alone are no picture.
        assert!(!has_picture(&key[..16]) && !is_key(&key[..16]) && sequence(&key[..16]).is_some());
        // A picture shown again (the first bit of a frame header) is no place to begin.
        assert!(!is_key(&[0x1A, 1, 0x80]));
    }

    #[test]
    fn the_sequence_header_names_the_codec_its_size_and_its_record() {
        let unit = sequence(&bytes(KEY)).unwrap();
        let head = head(&unit).unwrap();
        assert_eq!((head.width, head.height), (64, 48));
        assert_eq!(head.codec_string(), "av01.0.00M.08");
        let record = head.record(&unit);
        assert_eq!((&record[..2], &record[3..4], &record[4..]), (&[0x81, 0][..], &[0][..], &unit[..]));
        assert_eq!(record[2] & 0xFC, 0x0C, "8 bits, 4:2:0");
        let shape = head.shape();
        assert_eq!((shape.chroma, shape.luma_depth), (1, 0));
    }

    #[test]
    fn a_sample_of_a_file_has_no_delimiter_and_every_unit_its_size() {
        let key = bytes(KEY);
        assert_eq!(sample(&key), key[2..]);
        // The last unit of a packet may come without its size.
        let frame = &obus(&key)[2];
        let bare = [&key[..16], &[frame.header[0] & !2][..], frame.body].concat();
        assert_eq!(sample(&bare), key[2..]);
        assert!(is_key(&bare));
    }

    #[test]
    fn what_is_cut_off_or_no_av1_is_passed_over() {
        let key = bytes(KEY);
        for n in 0..key.len() {
            let cut = &key[..n];
            let _ = (is_key(cut), has_picture(cut), sample(cut));
            if let Some(unit) = sequence(cut) {
                assert!(head(&unit).is_some());
            }
        }
        let unit = sequence(&key).unwrap();
        for n in 3..8 {
            assert_eq!(head(&[&[0x0A, n as u8 - 2][..], &unit[2..n]].concat()), None, "{n}");
        }
        for byte in 0..=255u8 {
            let _ = (is_key(&[byte; 40]), sample(&[byte; 40]), head(&[byte; 40]));
        }
        assert!(sample(&[0x32, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x7F, 1]).is_empty(), "a size beyond the packet");
    }
}
