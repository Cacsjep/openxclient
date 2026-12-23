//! H.264 and H.265 as a recording server sends them (Annex B: NAL units behind start codes):
//! which of the two it is, whether a picture is a key frame, the parameter sets with the picture
//! size, and what a browser's decoder needs to be set up (the WebCodecs codec string and the
//! `avcC` / `hvcC` record).
//!
//! Ported from MilestoneMobile, lib/milestone/h26x.dart, which plays the streams of a real
//! XProtect. The codec strings and the configuration records are not in that program: they
//! follow ISO/IEC 14496-15.
//!
//! AV1 has no NAL units and no parameter sets: what is asked here of a stream of that codec is
//! answered by `av1.rs`, with its sequence header in the place of the SPS.

use crate::av1;

/// What a picture is coded in. `Other` carries the code of the recording server (MPEG-4, MxPEG…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    Av1,
    Other(u16),
}

impl Codec {
    /// The name in the messages to the page.
    pub fn kind(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::H265 => "h265",
            Codec::Av1 => "av1",
            Codec::Other(_) => "other",
        }
    }

    /// The name in a sentence.
    pub fn name(self) -> String {
        match self {
            Codec::H264 => "H.264".into(),
            Codec::H265 => "H.265".into(),
            Codec::Av1 => "AV1".into(),
            Codec::Other(0x0080) => "MxPEG".into(),
            Codec::Other(code) => format!("a format of its own (0x{code:04X})"),
        }
    }
}

/// Every NAL unit: where its start code begins and where its header byte is.
pub fn nals(b: &[u8]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i + 2] > 1 {
            i += 3; // no start code can end here or one byte on
        } else if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            out.push((if i > 0 && b[i - 1] == 0 { i - 1 } else { i }, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    out
}

/// H.264 or H.265, told from a parameter set (one NAL byte alone fits both). None when the
/// picture carries no parameter set.
pub fn sniff(b: &[u8]) -> Option<Codec> {
    for (_, h) in nals(b) {
        if h + 1 >= b.len() {
            continue;
        }
        let (b0, b1) = (b[h], b[h + 1]);
        if b0 & 0x80 != 0 {
            continue;
        }
        let t265 = (b0 >> 1) & 0x3F;
        if (32..=34).contains(&t265) && (((b0 & 1) << 5) | (b1 >> 3)) == 0 && (b1 & 7) != 0 {
            return Some(Codec::H265);
        }
        if b0 & 0x1F == 7 && (b0 >> 5) & 3 != 0 {
            return Some(Codec::H264);
        }
    }
    None
}

/// Of one NAL: whether it is part of a picture, and whether that picture is a key frame.
fn classify(b: &[u8], h: usize, codec: Codec) -> (bool, bool) {
    let Some(&first) = b.get(h) else { return (false, false) };
    if codec == Codec::H265 {
        let t = (first >> 1) & 0x3F;
        return (t <= 31, (16..=23).contains(&t));
    }
    let t = first & 0x1F;
    ((1..=5).contains(&t), t == 5)
}

/// Whether the picture is a key frame (IDR, or IRAP in H.265): its first slice says.
pub fn is_key(b: &[u8], codec: Codec) -> bool {
    if codec == Codec::Av1 {
        return av1::is_key(b);
    }
    nals(b).into_iter().map(|(_, h)| classify(b, h, codec)).find(|(vcl, _)| *vcl).is_some_and(|(_, key)| key)
}

/// Whether there is a picture in it at all: some cameras send the parameter sets on their own.
pub fn has_picture(b: &[u8], codec: Codec) -> bool {
    if codec == Codec::Av1 {
        return av1::has_picture(b);
    }
    nals(b).into_iter().any(|(_, h)| classify(b, h, codec).0)
}

/// The parameter sets seen so far, without start codes. Kept across pictures, because a camera
/// may send them once and not with every key frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sets {
    pub vps: Option<Vec<u8>>,
    pub sps: Option<Vec<u8>>,
    pub pps: Option<Vec<u8>>,
}

/// Which parameter sets a picture carries itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Carried {
    pub vps: bool,
    pub sps: bool,
    pub pps: bool,
}

impl Sets {
    /// Takes over the parameter sets of a picture (the first of each kind) and says which it had.
    pub fn take(&mut self, b: &[u8], codec: Codec) -> Carried {
        if codec == Codec::Av1 {
            let seen = av1::sequence(b);
            let carried = Carried { sps: seen.is_some(), ..Carried::default() };
            self.sps = seen.or(self.sps.take());
            return carried;
        }
        let all = nals(b);
        let mut carried = Carried::default();
        for (i, (_, h)) in all.iter().enumerate() {
            let mut end = all.get(i + 1).map_or(b.len(), |next| next.0);
            while end > *h && b[end - 1] == 0 {
                end -= 1; // zeros at the end belong to the next start code
            }
            if *h >= end {
                continue;
            }
            let (slot, seen) = match (codec, b[*h]) {
                (Codec::H265, first) => match (first >> 1) & 0x3F {
                    32 => (&mut self.vps, &mut carried.vps),
                    33 => (&mut self.sps, &mut carried.sps),
                    34 => (&mut self.pps, &mut carried.pps),
                    _ => continue,
                },
                (_, first) => match first & 0x1F {
                    7 => (&mut self.sps, &mut carried.sps),
                    8 => (&mut self.pps, &mut carried.pps),
                    _ => continue,
                },
            };
            if !*seen {
                *seen = true;
                *slot = Some(b[*h..end].to_vec());
            }
        }
        carried
    }

    /// What a decoder needs, when the sets are complete (H.265 needs a VPS) and the SPS can be read.
    pub fn build(&self, codec: Codec) -> Option<Params> {
        if codec == Codec::Av1 {
            let sps = self.sps.clone()?;
            let shape = av1::head(&sps)?.shape();
            return Some(Params { codec, vps: None, sps, pps: vec![], width: shape.width, height: shape.height, chroma: shape.chroma, luma_depth: shape.luma_depth, chroma_depth: shape.chroma_depth });
        }
        let (sps, pps) = (self.sps.clone()?, self.pps.clone()?);
        let vps = if codec == Codec::H265 { Some(self.vps.clone()?) } else { None };
        if sps.len() > 0xFFFF || pps.len() > 0xFFFF || vps.as_ref().is_some_and(|v| v.len() > 0xFFFF) {
            return None;
        }
        let shape = if codec == Codec::H265 { h265_shape(&sps) } else { h264_shape(&sps) }?;
        Some(Params { codec, vps, sps, pps, width: shape.width, height: shape.height, chroma: shape.chroma, luma_depth: shape.luma_depth, chroma_depth: shape.chroma_depth })
    }
}

/// The picture size that one SPS (a NAL unit with its header, without a start code) says.
pub fn picture_size(sps: &[u8], codec: Codec) -> Option<(u32, u32)> {
    let first = *sps.first()?;
    let shape = match codec {
        Codec::H264 if first & 0x1F == 7 => h264_shape(sps),
        Codec::H265 if (first >> 1) & 0x3F == 33 => h265_shape(sps),
        _ => None,
    }?;
    Some((shape.width, shape.height))
}

/// The parameter sets of a stream with the picture size from its SPS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Params {
    pub codec: Codec,
    pub vps: Option<Vec<u8>>,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub width: u32,
    pub height: u32,
    chroma: u8,
    luma_depth: u8,
    chroma_depth: u8,
}

impl Params {
    /// The codec as WebCodecs names it: `avc1.640028`, `hev1.1.6.L120.90`.
    pub fn codec_string(&self) -> String {
        match self.codec {
            Codec::H265 => hevc_codec_string(&self.sps),
            Codec::Av1 => av1::head(&self.sps).map(|head| head.codec_string()),
            _ => avc_codec_string(&self.sps),
        }
        .unwrap_or_default()
    }

    /// Those parameter sets a key frame did not carry itself, as Annex B (of AV1 the sequence
    /// header as it is), to put in front of it.
    pub fn annex_b(&self, carried: Carried) -> Vec<u8> {
        if self.codec == Codec::Av1 {
            return if carried.sps { vec![] } else { self.sps.clone() };
        }
        let mut out = vec![];
        let sets = [(self.vps.as_deref(), carried.vps), (Some(self.sps.as_slice()), carried.sps), (Some(self.pps.as_slice()), carried.pps)];
        for set in sets.iter().filter(|(_, there)| !there).filter_map(|(set, _)| *set) {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(set);
        }
        out
    }

    /// The decoder configuration record: `av1C` for AV1, `avcC` for H.264, `hvcC` for H.265, with NAL lengths
    /// of four bytes. A decoder set up with it expects length-prefixed NALs, not Annex B.
    pub fn description(&self) -> Vec<u8> {
        if self.codec == Codec::Av1 {
            return av1::head(&self.sps).map(|head| head.record(&self.sps)).unwrap_or_default();
        }
        let sized = |out: &mut Vec<u8>, nal: &[u8]| {
            out.extend_from_slice(&(nal.len() as u16).to_be_bytes());
            out.extend_from_slice(nal);
        };
        let mut out = vec![1];
        if self.codec == Codec::H265 {
            let rbsp = unescape(&self.sps, 2);
            let layers = rbsp.first().map_or(0, |b| ((b >> 1) & 7) + 1);
            let nested = rbsp.first().map_or(0, |b| b & 1);
            // general profile space, tier and profile; compatibility flags; constraint flags; level
            out.extend((1..13).map(|i| rbsp.get(i).copied().unwrap_or(0)));
            out.extend_from_slice(&[0xF0, 0x00, 0xFC, 0xFC | self.chroma, 0xF8 | self.luma_depth, 0xF8 | self.chroma_depth, 0, 0]);
            out.push((layers << 3) | (nested << 2) | 3);
            out.push(3);
            for (kind, nal) in [(32u8, self.vps.as_deref().unwrap_or(&[])), (33, &self.sps), (34, &self.pps)] {
                out.push(0x80 | kind);
                out.extend_from_slice(&[0, 1]);
                sized(&mut out, nal);
            }
            return out;
        }
        out.extend((1..4).map(|i| self.sps.get(i).copied().unwrap_or(0)));
        out.extend_from_slice(&[0xFF, 0xE1]);
        sized(&mut out, &self.sps);
        out.push(1);
        sized(&mut out, &self.pps);
        if matches!(self.sps.get(1), Some(100 | 110 | 122 | 144)) {
            out.extend_from_slice(&[0xFC | self.chroma, 0xF8 | self.luma_depth, 0xF8 | self.chroma_depth, 0]);
        }
        out
    }
}

/// `avc1.PPCCLL` from an SPS (with its NAL header): profile, constraint flags and level, in hex.
pub fn avc_codec_string(sps: &[u8]) -> Option<String> {
    (sps.len() >= 4).then(|| format!("avc1.{:02X}{:02X}{:02X}", sps[1], sps[2], sps[3]))
}

/// `hev1.` with the profile space and profile, the compatibility flags in reverse bit order,
/// the tier with the level, and the constraint bytes up to the last one that is not zero.
pub fn hevc_codec_string(sps: &[u8]) -> Option<String> {
    let rbsp = unescape(sps, 2);
    let general = rbsp.get(1..13)?;
    let space = ["", "A", "B", "C"][(general[0] >> 6) as usize];
    let compatibility = u32::from_be_bytes([general[1], general[2], general[3], general[4]]).reverse_bits();
    let mut out = format!("hev1.{space}{}.{compatibility:X}.{}{}", general[0] & 0x1F, if general[0] & 0x20 != 0 { 'H' } else { 'L' }, general[11]);
    let constraints = &general[5..11];
    let used = constraints.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
    for byte in &constraints[..used] {
        out.push_str(&format!(".{byte:X}"));
    }
    Some(out)
}

pub struct Shape {
    pub width: u32,
    pub height: u32,
    pub chroma: u8,
    pub luma_depth: u8,
    pub chroma_depth: u8,
}

fn shape(width: i64, height: i64, chroma: u32, luma_depth: u32, chroma_depth: u32) -> Option<Shape> {
    let fits = (1..=16384).contains(&width) && (1..=16384).contains(&height) && chroma <= 3 && luma_depth <= 7 && chroma_depth <= 7;
    fits.then_some(Shape { width: width as u32, height: height as u32, chroma: chroma as u8, luma_depth: luma_depth as u8, chroma_depth: chroma_depth as u8 })
}

fn h264_shape(nal: &[u8]) -> Option<Shape> {
    let rbsp = unescape(nal, 1);
    let mut r = Bits::new(&rbsp);
    let profile = r.u(8)?;
    r.u(16)?; // constraint flags and level
    r.ue()?; // sps id
    let (mut chroma, mut luma_depth, mut chroma_depth) = (1, 0, 0);
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = r.ue()?;
        if chroma == 3 {
            r.u(1)?;
        }
        luma_depth = r.ue()?;
        chroma_depth = r.ue()?;
        r.u(1)?;
        if r.u(1)? == 1 {
            for i in 0..(if chroma == 3 { 12 } else { 8 }) {
                if r.u(1)? == 1 {
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..(if i < 6 { 16 } else { 64 }) {
                        if next != 0 {
                            next = (last + r.se()? + 256).rem_euclid(256);
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    r.ue()?; // log2_max_frame_num
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.u(1)?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()?.min(256) {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?; // max_num_ref_frames
    r.u(1)?;
    let width_mbs = r.ue()? as i64 + 1;
    let height_maps = r.ue()? as i64 + 1;
    let frames_only = r.u(1)? as i64;
    if frames_only == 0 {
        r.u(1)?;
    }
    r.u(1)?;
    let (mut left, mut right, mut top, mut bottom) = (0, 0, 0, 0);
    if r.u(1)? == 1 {
        left = r.ue()? as i64;
        right = r.ue()? as i64;
        top = r.ue()? as i64;
        bottom = r.ue()? as i64;
    }
    let crop_x = if chroma == 1 || chroma == 2 { 2 } else { 1 };
    let crop_y = (if chroma == 1 { 2 } else { 1 }) * (2 - frames_only);
    shape(width_mbs * 16 - crop_x * (left + right), (2 - frames_only) * height_maps * 16 - crop_y * (top + bottom), chroma, luma_depth, chroma_depth)
}

fn h265_shape(nal: &[u8]) -> Option<Shape> {
    let rbsp = unescape(nal, 2);
    let mut r = Bits::new(&rbsp);
    r.u(4)?; // vps id
    let sub_layers = r.u(3)?;
    r.u(1)?;
    r.skip(96)?; // the general profile, tier and level
    let present: Vec<(u32, u32)> = (0..sub_layers).map(|_| Some((r.u(1)?, r.u(1)?))).collect::<Option<_>>()?;
    if sub_layers > 0 {
        r.skip(2 * (8 - sub_layers as usize))?;
    }
    for (profile, level) in present {
        r.skip(if profile == 1 { 88 } else { 0 } + if level == 1 { 8 } else { 0 })?;
    }
    r.ue()?; // sps id
    let chroma = r.ue()?;
    if chroma == 3 {
        r.u(1)?;
    }
    let (mut width, mut height) = (r.ue()? as i64, r.ue()? as i64);
    if r.u(1)? == 1 {
        let (sub_w, sub_h) = (if chroma == 1 || chroma == 2 { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 });
        width -= sub_w * (r.ue()? as i64 + r.ue()? as i64);
        height -= sub_h * (r.ue()? as i64 + r.ue()? as i64);
    }
    let luma_depth = r.ue()?;
    let chroma_depth = r.ue()?;
    shape(width, height, chroma, luma_depth, chroma_depth)
}

/// A NAL without its header and without the bytes that keep start codes out of it (00 00 03 → 00 00).
fn unescape(nal: &[u8], header: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal.iter().skip(header) {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        out.push(b);
        zeros = if b == 0 { zeros + 1 } else { 0 };
    }
    out
}

/// Reads bits. None where the data ends: a cut-off SPS is no SPS.
pub struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(b: &'a [u8]) -> Bits<'a> {
        Bits { b, at: 0 }
    }

    pub fn u(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.b.get(self.at >> 3)?;
            v = (v << 1) | ((byte >> (7 - (self.at & 7))) & 1) as u32;
            self.at += 1;
        }
        Some(v)
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.at += n;
        (self.at <= self.b.len() * 8).then_some(())
    }

    pub fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.u(1)? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1) as u32 + if zeros == 0 { 0 } else { self.u(zeros)? })
    }

    fn se(&mut self) -> Option<i64> {
        let k = self.ue()? as i64;
        Some(if k & 1 == 1 { (k + 1) >> 1 } else { -(k >> 1) })
    }
}

/// Byte samples for the tests of this and the other video files. They are constructed (written
/// bit by bit after the standards), not captured, except where a test says otherwise.
#[cfg(test)]
pub mod samples {
    /// Writes bits, most significant first.
    #[derive(Default)]
    pub struct Writer {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Writer {
        pub fn u(&mut self, n: u32, value: u64) -> &mut Self {
            for i in (0..n).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let last = self.bytes.len() - 1;
                self.bytes[last] |= (((value >> i) & 1) as u8) << (7 - self.bits % 8);
                self.bits += 1;
            }
            self
        }

        pub fn ue(&mut self, value: u32) -> &mut Self {
            let code = value as u64 + 1;
            let length = 64 - code.leading_zeros();
            self.u(length - 1, 0).u(length, code)
        }

        /// With the stop bit, filled up to a whole byte, and with 00 00 0x kept apart by a 03.
        pub fn nal(&mut self, header: &[u8]) -> Vec<u8> {
            self.u(1, 1);
            let mut out = header.to_vec();
            let mut zeros = 0;
            for &b in &self.bytes {
                if zeros >= 2 && b <= 3 {
                    out.push(3);
                    zeros = 0;
                }
                out.push(b);
                zeros = if b == 0 { zeros + 1 } else { 0 };
            }
            out
        }
    }

    /// An H.264 SPS: High profile, level 4.0, 4:2:0, 8 bit. It starts with the bytes a real
    /// XProtect 26.2 sent (`67 64 00 28 AC`); what follows them is constructed.
    pub fn h264_sps(width: u32, height: u32) -> Vec<u8> {
        let (mbs_w, mbs_h) = (width.div_ceil(16), height.div_ceil(16));
        let mut w = Writer::default();
        w.u(8, 100).u(8, 0).u(8, 40).ue(0); // profile, constraints, level, sps id
        w.ue(1).ue(0).ue(0).u(1, 0).u(1, 0); // 4:2:0, 8 bit, no scaling lists
        w.ue(0).ue(0).ue(0); // frame numbers and picture order
        w.ue(4).u(1, 0).ue(mbs_w - 1).ue(mbs_h - 1).u(1, 1).u(1, 1);
        let (crop_x, crop_y) = ((mbs_w * 16 - width) / 2, (mbs_h * 16 - height) / 2);
        if crop_x + crop_y > 0 {
            w.u(1, 1).ue(0).ue(crop_x).ue(0).ue(crop_y);
        } else {
            w.u(1, 0);
        }
        w.u(1, 0).nal(&[0x67])
    }

    pub fn h264_pps() -> Vec<u8> {
        vec![0x68, 0xEE, 0x3C, 0xB0]
    }

    /// An H.265 SPS: Main profile, main tier, level 4.0 (120), 4:2:0, 8 bit, one layer.
    pub fn h265_sps(width: u32, height: u32) -> Vec<u8> {
        let mut w = Writer::default();
        w.u(4, 0).u(3, 0).u(1, 1); // vps id, one layer, nested
        w.u(2, 0).u(1, 0).u(5, 1).u(32, 0x6000_0000); // space, tier, Main, compatible with Main and Main 10
        w.u(8, 0x90).u(40, 0).u(8, 120); // progressive and frame only; level 4.0
        w.ue(0).ue(1).ue(width).ue(height.div_ceil(8) * 8); // sps id, 4:2:0, size
        let crop = (height.div_ceil(8) * 8 - height) / 2;
        if crop > 0 {
            w.u(1, 1).ue(0).ue(0).ue(0).ue(crop);
        } else {
            w.u(1, 0);
        }
        w.ue(0).ue(0).ue(4).nal(&[0x42, 0x01])
    }

    pub fn h265_vps() -> Vec<u8> {
        vec![0x40, 0x01, 0x0C, 0x01, 0xFF, 0xFF, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x78, 0x95, 0x98, 0x09]
    }

    pub fn h265_pps() -> Vec<u8> {
        vec![0x44, 0x01, 0xC1, 0x72, 0xB4, 0x62, 0x40]
    }

    /// NAL units as one Annex B picture, with start codes of four bytes.
    pub fn annex_b(nals: &[&[u8]]) -> Vec<u8> {
        nals.iter().flat_map(|nal| [&[0u8, 0, 0, 1][..], nal].concat()).collect()
    }

    /// An H.264 key frame as a camera sends it: SPS, PPS and an IDR slice with `fill` bytes.
    pub fn h264_key(width: u32, height: u32, fill: usize) -> Vec<u8> {
        let slice = [vec![0x65, 0x88, 0x84], vec![0x5A; fill]].concat();
        annex_b(&[&h264_sps(width, height), &h264_pps(), &slice])
    }

    /// An H.264 picture that needs the ones before it.
    pub fn h264_delta(fill: usize) -> Vec<u8> {
        annex_b(&[&[vec![0x41, 0x9A, 0x24], vec![0x5A; fill]].concat()])
    }
}

#[cfg(test)]
mod tests {
    use super::samples::*;
    use super::*;

    #[test]
    fn nal_units_are_found_behind_start_codes_of_three_and_four_bytes() {
        let b = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9];
        assert_eq!(nals(&b), vec![(0, 4), (7, 10), (12, 16)]);
        assert_eq!(nals(&[0, 0, 1]), vec![(0, 3)]);
        assert!(nals(&[]).is_empty() && nals(&[0, 0]).is_empty() && nals(&[1, 2, 3, 4, 5]).is_empty());
        // 00 00 03 is not a start code, and neither is 00 00 00 without a 01.
        assert!(nals(&[9, 0, 0, 3, 1, 0, 0, 0, 2]).is_empty());
        // Every way the zeros can lie before the 01.
        for lead in 0..6 {
            let b = [vec![7u8; lead], vec![0, 0, 1, 0x41]].concat();
            assert_eq!(nals(&b), vec![(lead, lead + 3)], "{lead}");
        }
    }

    #[test]
    fn the_codec_is_told_from_the_parameter_sets() {
        assert_eq!(sniff(&h264_key(1920, 1080, 10)), Some(Codec::H264));
        assert_eq!(sniff(&annex_b(&[&h265_vps(), &h265_sps(1920, 1080), &h265_pps()])), Some(Codec::H265));
        assert_eq!(sniff(&annex_b(&[&h265_sps(1920, 1080)])), Some(Codec::H265));
        // A picture without parameter sets says nothing, whichever codec it is.
        assert_eq!(sniff(&h264_delta(10)), None);
        assert_eq!(sniff(&annex_b(&[&[0x02, 0x01, 0xD0]])), None);
        assert_eq!(sniff(&[]), None);
        assert_eq!(sniff(&[0, 0, 1]), None);
    }

    #[test]
    fn a_key_frame_is_told_from_its_first_slice() {
        assert!(is_key(&h264_key(1920, 1080, 10), Codec::H264));
        assert!(!is_key(&h264_delta(10), Codec::H264));
        // Parameter sets alone are no picture, and so no key frame.
        let sets = annex_b(&[&h264_sps(640, 480), &h264_pps()]);
        assert!(!is_key(&sets, Codec::H264) && !has_picture(&sets, Codec::H264));
        assert!(has_picture(&h264_delta(1), Codec::H264));
        // An access unit delimiter and SEI before the slice do not decide.
        assert!(is_key(&annex_b(&[&[0x09, 0x10], &[0x06, 5, 1, 0x80], &[0x65, 0x88]]), Codec::H264));
        assert!(!is_key(&annex_b(&[&[0x09, 0x30], &[0x41, 0x9A]]), Codec::H264));
        // H.265: IDR (19, 20), CRA (21) and BLA (16-18) are key frames, a trailing picture (1) is not.
        for (kind, key) in [(19u8, true), (20, true), (21, true), (16, true), (1, false), (0, false), (9, false)] {
            let picture = annex_b(&[&h265_vps(), &h265_sps(640, 480), &h265_pps(), &[kind << 1, 1, 0xAF]]);
            assert_eq!(is_key(&picture, Codec::H265), key, "type {kind}");
            assert!(has_picture(&picture, Codec::H265));
        }
        assert!(!is_key(&[], Codec::H264) && !is_key(&[1, 2, 3], Codec::H265));
    }

    #[test]
    fn the_codec_string_of_the_real_sps_is_avc1_640028() {
        // The first bytes of the SPS of a real XProtect 26.2 (captured): High profile, level 4.0.
        assert_eq!(avc_codec_string(&[0x67, 0x64, 0x00, 0x28, 0xAC]).as_deref(), Some("avc1.640028"));
        assert_eq!(avc_codec_string(&[0x67, 0x42, 0xC0, 0x1E]).as_deref(), Some("avc1.42C01E"));
        assert_eq!(avc_codec_string(&[0x67, 0x64]), None);
        // The constructed SPS starts with the same bytes as the real one.
        assert_eq!(h264_sps(1920, 1080)[..5], [0x67, 0x64, 0x00, 0x28, 0xAC]);
    }

    #[test]
    fn the_picture_size_is_read_from_the_sps() {
        for (width, height) in [(1920, 1080), (1280, 720), (640, 480), (2592, 1944), (704, 576), (3840, 2160)] {
            let mut sets = Sets::default();
            let carried = sets.take(&h264_key(width, height, 4), Codec::H264);
            assert_eq!(carried, Carried { vps: false, sps: true, pps: true });
            let params = sets.build(Codec::H264).unwrap();
            assert_eq!((params.width, params.height), (width, height));
            assert_eq!(params.codec_string(), "avc1.640028");

            let mut sets = Sets::default();
            sets.take(&annex_b(&[&h265_vps(), &h265_sps(width, height), &h265_pps(), &[0x26, 1, 0xAF]]), Codec::H265);
            let params = sets.build(Codec::H265).unwrap();
            assert_eq!((params.width, params.height), (width, height), "H.265");
        }
        // Baseline profile: no chroma fields in the SPS.
        let mut w = Writer::default();
        w.u(8, 66).u(8, 0xC0).u(8, 30).ue(0).ue(0).ue(0).ue(0).ue(1).u(1, 0).ue(39).ue(29).u(1, 1).u(1, 1).u(1, 0).u(1, 0);
        let sets = Sets { vps: None, sps: Some(w.nal(&[0x67])), pps: Some(h264_pps()) };
        let params = sets.build(Codec::H264).unwrap();
        assert_eq!((params.width, params.height, params.codec_string().as_str()), (640, 480, "avc1.42C01E"));
    }

    #[test]
    fn parameter_sets_are_kept_without_start_codes_and_must_be_complete() {
        let (sps, pps) = (h264_sps(1280, 720), h264_pps());
        let mut sets = Sets::default();
        // Zeros before the next start code are not part of the set.
        let b = [&[0u8, 0, 0, 1][..], &sps, &[0, 0, 0, 0, 1], &pps, &[0, 0, 1, 0x65, 1]].concat();
        sets.take(&b, Codec::H264);
        assert_eq!((sets.sps.as_deref(), sets.pps.as_deref()), (Some(&sps[..]), Some(&pps[..])));
        // A picture without sets changes nothing and says so.
        assert_eq!(sets.take(&h264_delta(5), Codec::H264), Carried::default());
        assert!(sets.build(Codec::H264).is_some());

        assert!(Sets { sps: Some(sps.clone()), ..Sets::default() }.build(Codec::H264).is_none(), "no PPS");
        assert!(Sets { pps: Some(pps.clone()), ..Sets::default() }.build(Codec::H264).is_none(), "no SPS");
        assert!(Sets { sps: Some(sps[..6].to_vec()), pps: Some(pps.clone()), vps: None }.build(Codec::H264).is_none(), "an SPS that is cut off");
        assert!(Sets { sps: Some(h265_sps(640, 480)), pps: Some(h265_pps()), vps: None }.build(Codec::H265).is_none(), "H.265 without VPS");
        assert!(Sets { sps: Some(vec![0x67]), pps: Some(pps), vps: None }.build(Codec::H264).is_none());
    }

    #[test]
    fn the_hevc_codec_string_follows_the_profile_tier_and_level() {
        assert_eq!(hevc_codec_string(&h265_sps(1920, 1080)).as_deref(), Some("hev1.1.6.L120.90"));
        // Main 10, high tier, level 5.1, profile space 1, no constraint flags.
        let mut w = Writer::default();
        w.u(4, 0).u(3, 0).u(1, 1).u(2, 1).u(1, 1).u(5, 2).u(32, 0x2000_0000).u(48, 0).u(8, 153).ue(0).ue(1).ue(3840).ue(2160).u(1, 0).ue(2).ue(2).ue(4);
        let sps = w.nal(&[0x42, 0x01]);
        assert_eq!(hevc_codec_string(&sps).as_deref(), Some("hev1.A2.4.H153"));
        let params = Sets { vps: Some(h265_vps()), sps: Some(sps), pps: Some(h265_pps()) }.build(Codec::H265).unwrap();
        assert_eq!((params.width, params.height, params.luma_depth), (3840, 2160, 2));
        // A constraint byte in the middle keeps the zero bytes before it.
        let mut w = Writer::default();
        w.u(8, 1).u(8, 1).u(32, 0x4000_0000).u(8, 0xB0).u(8, 0).u(8, 0x10).u(24, 0).u(8, 93);
        assert_eq!(hevc_codec_string(&w.nal(&[0x42, 0x01])).as_deref(), Some("hev1.1.2.L93.B0.0.10"));
        assert_eq!(hevc_codec_string(&[0x42, 0x01, 0x01]), None);
    }

    #[test]
    fn the_avcc_record_carries_both_sets_with_their_lengths() {
        let (sps, pps) = (h264_sps(1920, 1080), h264_pps());
        let params = Sets { vps: None, sps: Some(sps.clone()), pps: Some(pps.clone()) }.build(Codec::H264).unwrap();
        let record = params.description();
        assert_eq!(record[..6], [1, 0x64, 0x00, 0x28, 0xFF, 0xE1]);
        assert_eq!(record[6..8], (sps.len() as u16).to_be_bytes());
        assert_eq!(record[8..8 + sps.len()], sps[..]);
        let at = 8 + sps.len();
        assert_eq!(record[at], 1);
        assert_eq!(record[at + 1..at + 3], (pps.len() as u16).to_be_bytes());
        assert_eq!(record[at + 3..at + 3 + pps.len()], pps[..]);
        // High profile: chroma format 4:2:0 and 8 bit for both, no SPS extension.
        assert_eq!(record[at + 3 + pps.len()..], [0xFD, 0xF8, 0xF8, 0]);
    }

    #[test]
    fn the_hvcc_record_carries_profile_and_three_arrays() {
        let (vps, sps, pps) = (h265_vps(), h265_sps(1920, 1080), h265_pps());
        let params = Sets { vps: Some(vps.clone()), sps: Some(sps.clone()), pps: Some(pps.clone()) }.build(Codec::H265).unwrap();
        let record = params.description();
        // version; Main profile; compatibility; constraints; level 120; then the fixed fields.
        assert_eq!(record[..13], [1, 0x01, 0x60, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 120]);
        assert_eq!(record[13..23], [0xF0, 0x00, 0xFC, 0xFD, 0xF8, 0xF8, 0, 0, 0x0F, 3]);
        let mut at = 23;
        for (kind, nal) in [(32u8, &vps), (33, &sps), (34, &pps)] {
            assert_eq!(record[at..at + 3], [0x80 | kind, 0, 1]);
            assert_eq!(record[at + 3..at + 5], (nal.len() as u16).to_be_bytes());
            assert_eq!(record[at + 5..at + 5 + nal.len()], nal[..]);
            at += 5 + nal.len();
        }
        assert_eq!(at, record.len());
    }

    #[test]
    fn missing_sets_are_put_in_front_as_annex_b() {
        let params = Sets { vps: None, sps: Some(h264_sps(640, 480)), pps: Some(h264_pps()) }.build(Codec::H264).unwrap();
        assert!(params.annex_b(Carried { vps: false, sps: true, pps: true }).is_empty());
        assert_eq!(params.annex_b(Carried::default()), annex_b(&[&h264_sps(640, 480), &h264_pps()]));
        assert_eq!(params.annex_b(Carried { vps: false, sps: true, pps: false }), annex_b(&[&h264_pps()]));
        let params = Sets { vps: Some(h265_vps()), sps: Some(h265_sps(640, 480)), pps: Some(h265_pps()) }.build(Codec::H265).unwrap();
        assert_eq!(params.annex_b(Carried::default()), annex_b(&[&h265_vps(), &h265_sps(640, 480), &h265_pps()]));
    }
}
