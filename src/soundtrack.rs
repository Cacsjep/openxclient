//! The sound in an exported video file: what a microphone recorded, as the second track that the
//! muxers of export.rs write beside the pictures.
//!
//! AAC stays as it was recorded. G.711 and PCM become FLAC, which loses nothing and which browsers
//! and players read in MP4 and Matroska alike (G.711 they do not). The FLAC written here is not
//! compressed: its size is nothing beside the video's.
//!
//! The track has no holes: players go by the length of the sound, not by its times. Where the
//! microphone recorded nothing there is silence, which takes next to no room.

use bytes::Bytes;

use crate::imageserver::Sound;

/// Samples in one FLAC frame: within what a streamable file may have at every rate.
const FLAC_BLOCK: usize = 4096;
/// FLAC has no frame of fewer samples, but for the last one.
const FLAC_LEAST: usize = 16;
const AAC_BLOCK: u32 = 1024;

/// One frame of the track. Times are in samples from the first picture of the file.
pub struct Frame {
    pub at: u64,
    pub samples: u32,
    pub data: Bytes,
}

#[derive(Debug, Clone, PartialEq)]
enum Kind {
    Flac,
    /// With its AudioSpecificConfig.
    Aac([u8; 2]),
}

#[derive(Debug, Clone)]
pub struct Track {
    kind: Kind,
    pub rate: u32,
    pub channels: u8,
    /// Where the next frame begins.
    next: u64,
    /// Samples that do not fill a frame yet (interleaved).
    pending: Vec<i16>,
    /// What was heard and is not written yet, and up to which time it was read, when the next group is further away.
    heard: Vec<Sound>,
    until: Option<i64>,
    /// Whether anything but silence was written.
    pub sounding: bool,
}

impl Track {
    /// The track for a microphone that sends this. The error says why its sound cannot be exported.
    pub fn of(first: &Sound) -> Result<Track, String> {
        let (kind, data) = crate::sound::playable(first)?;
        let (kind, rate, channels) = if kind == 2 {
            let first = adts(&data).ok_or("The AAC sound of this microphone cannot be read.")?;
            (Kind::Aac(first.config), first.rate, first.channels)
        } else {
            (Kind::Flac, first.rate, first.channels)
        };
        Ok(Track { kind, rate, channels, next: 0, pending: vec![], heard: vec![], until: None, sounding: false })
    }

    /// The same track at the begin of another file.
    pub fn again(&self) -> Track {
        Track { next: 0, pending: vec![], heard: vec![], until: None, sounding: false, ..self.clone() }
    }

    /// Whether a packet belongs into this track: a microphone can be set to another format.
    pub fn takes(&self, sound: &Sound) -> bool {
        Track::of(sound).is_ok_and(|t| (&t.kind, t.rate, t.channels) == (&self.kind, self.rate, self.channels))
    }

    /// Packets for the next group of pictures, in the order of their times. With `until` they are
    /// only those before that time, and more follow before the group after it.
    pub fn hear(&mut self, sounds: &[Sound], until: Option<i64>) {
        self.heard.extend_from_slice(sounds);
        self.until = until;
    }

    /// A time of the track in milliseconds.
    pub fn ms(&self, samples: u64) -> i64 {
        (samples * 1000 / u64::from(self.rate.max(1))) as i64
    }

    /// How long the track is, in samples.
    pub fn length(&self) -> u64 {
        self.next
    }

    /// The frames of what was heard: `start` is the time of the first picture of the file, `end`
    /// where the next group of pictures begins, when one follows.
    pub fn frames(&mut self, start: i64, end: Option<i64>) -> Vec<Frame> {
        let end = self.until.take().or(end);
        let rate = i64::from(self.rate);
        let place = |time: i64| time.saturating_sub(start).saturating_mul(rate) / 1000;
        let mut out = vec![];
        for sound in std::mem::take(&mut self.heard) {
            let Ok((_, data)) = crate::sound::playable(&sound) else { continue };
            let mut at = place(i64::try_from(sound.timestamp_ms).unwrap_or(i64::MAX));
            if self.kind == Kind::Flac {
                self.samples(at, &data, &mut out);
                continue;
            }
            let mut rest = &data[..];
            while let Some(Adts { head, whole, .. }) = adts(rest) {
                if let Some(at) = self.due(at) {
                    self.silence(at, &mut out);
                    self.push(AAC_BLOCK, Bytes::copy_from_slice(&rest[head..whole]), &mut out);
                    self.sounding = true;
                }
                at = at.saturating_add(i64::from(AAC_BLOCK));
                rest = &rest[whole..];
            }
        }
        // A few samples wait for the next group, when there is one.
        if end.is_none() || self.pending.len() >= FLAC_LEAST * usize::from(self.channels) {
            self.flush(&mut out);
        }
        // A pause until the next group is written with this one: there the track goes on at its time.
        if let Some(end) = end.map(place).filter(|end| *end > self.reached() + rate / 2) {
            self.flush(&mut out);
            self.silence(end as u64, &mut out);
        }
        out
    }

    /// Where the sound that is there ends.
    fn reached(&self) -> i64 {
        (self.next + (self.pending.len() / usize::from(self.channels)) as u64) as i64
    }

    /// Where sound of this time goes: at its time when there is a hole before it, else right
    /// behind what is there (the times of packets are not exact to the sample). None for sound
    /// from before the file, or that is there already.
    fn due(&self, at: i64) -> Option<u64> {
        let reached = self.reached();
        let slack = if reached == 0 { 0 } else { i64::from(self.rate) / 10 };
        if at < 0 || at < reached - slack {
            None
        } else if at > reached + slack {
            Some(at as u64)
        } else {
            Some(reached as u64)
        }
    }

    fn push(&mut self, samples: u32, data: Bytes, out: &mut Vec<Frame>) {
        out.push(Frame { at: self.next, samples, data });
        self.next += u64::from(samples);
    }

    /// Samples (16 bits, little-endian, interleaved) of a time.
    fn samples(&mut self, at: i64, data: &[u8], out: &mut Vec<Frame>) {
        let wide = usize::from(self.channels) * 2;
        // What lies before the first picture is cut off.
        let before = usize::try_from(at.saturating_neg()).unwrap_or(0).min(data.len() / wide);
        let data = &data[before * wide..];
        let Some(at) = self.due(at.saturating_add(before as i64)).filter(|_| data.len() >= wide) else { return };
        if at as i64 > self.reached() {
            self.flush(out);
            self.silence(at, out);
        }
        self.pending.extend(data[..data.len() / wide * wide].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)));
        self.sounding = true;
        let full = FLAC_BLOCK * usize::from(self.channels);
        while self.pending.len() >= full {
            let rest = self.pending.split_off(full);
            let samples = std::mem::replace(&mut self.pending, rest);
            let frame = flac_frame(self.channels, self.next, FLAC_BLOCK, Some(&samples));
            self.push(FLAC_BLOCK as u32, frame, out);
        }
    }

    fn flush(&mut self, out: &mut Vec<Frame>) {
        if self.pending.is_empty() {
            return;
        }
        // Fewer than a frame may have are filled up with silence.
        let n = (self.pending.len() / usize::from(self.channels)).max(FLAC_LEAST);
        let mut samples = std::mem::take(&mut self.pending);
        samples.resize(n * usize::from(self.channels), 0);
        let frame = flac_frame(self.channels, self.next, n, Some(&samples));
        self.push(n as u32, frame, out);
    }

    /// Silence up to a place in the track.
    fn silence(&mut self, to: u64, out: &mut Vec<Frame>) {
        match self.kind {
            Kind::Flac => {
                while to.saturating_sub(self.next) >= FLAC_LEAST as u64 {
                    let n = (to - self.next).min(FLAC_BLOCK as u64) as usize;
                    let frame = flac_frame(self.channels, self.next, n, None);
                    self.push(n as u32, frame, out);
                }
            }
            Kind::Aac(config) => {
                // A frame of silence in AAC-LC. Another kind of AAC goes on at its time, with a hole.
                let quiet: &'static [u8] = match (config[0] >> 3, self.channels) {
                    (2, 1) => &[0x00, 0xC8, 0x00, 0x80, 0x23, 0x80],
                    (2, 2) => &[0x21, 0x00, 0x49, 0x90, 0x02, 0x19, 0x00, 0x23, 0x80],
                    _ => {
                        self.next = self.next.max(to);
                        return;
                    }
                };
                while to.saturating_sub(self.next) >= u64::from(AAC_BLOCK) {
                    self.push(AAC_BLOCK, Bytes::from_static(quiet), out);
                }
            }
        }
    }

    /// FLAC's STREAMINFO as a metadata block (the last one).
    fn stream_info(&self) -> Vec<u8> {
        let mut out = vec![0x80, 0, 0, 34];
        out.extend((FLAC_LEAST as u16).to_be_bytes());
        out.extend((FLAC_BLOCK as u16).to_be_bytes());
        out.extend([0; 6]); // the sizes of the frames: not known
        // Samples a second (20 bits), channels (3), bits of a sample (5), all samples (36: not known).
        let packed = u64::from(self.rate) << 44 | u64::from(self.channels - 1) << 41 | 15 << 36;
        out.extend(packed.to_be_bytes());
        out.extend([0; 16]); // the MD5 of the samples: not reckoned
        out
    }

    /// The codec of the track for Matroska, and what its decoder is set up with.
    pub fn matroska(&self) -> (&'static str, Vec<u8>) {
        match self.kind {
            Kind::Flac => ("A_FLAC", [&b"fLaC"[..], &self.stream_info()].concat()),
            Kind::Aac(config) => ("A_AAC", config.to_vec()),
        }
    }

    /// The sample entry for MP4: its kind, and the kind and body of the (full) box with the set-up.
    pub fn mp4(&self) -> (&'static [u8; 4], &'static [u8; 4], Vec<u8>) {
        match self.kind {
            Kind::Flac => (b"fLaC", b"dfLa", self.stream_info()),
            Kind::Aac(config) => {
                let part = |tag: u8, body: &[u8]| [&[tag, body.len() as u8][..], body].concat();
                let setup = part(0x04, &[&[0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][..], &part(0x05, &config)].concat());
                (b"mp4a", b"esds", part(0x03, &[&[0, 2, 0][..], &setup, &part(0x06, &[2])].concat()))
            }
        }
    }
}

/// An AAC frame with an ADTS header: what it is, and where its content begins and ends.
struct Adts {
    /// The AudioSpecificConfig.
    config: [u8; 2],
    rate: u32,
    channels: u8,
    head: usize,
    whole: usize,
}

/// The first AAC frame of `b`.
fn adts(b: &[u8]) -> Option<Adts> {
    const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8000, 7350];
    let h = b.get(..7)?;
    if h[0] != 0xFF || h[1] & 0xF6 != 0xF0 {
        return None;
    }
    let (object, index, channels) = ((h[2] >> 6) + 1, (h[2] >> 2) & 0x0F, ((h[2] & 1) << 2) | (h[3] >> 6));
    let rate = *RATES.get(usize::from(index))?;
    let head = if h[1] & 1 == 1 { 7 } else { 9 };
    let whole = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | (usize::from(h[5]) >> 5);
    if !(1..=2).contains(&channels) || whole <= head || whole > b.len() {
        return None;
    }
    Some(Adts { config: [(object << 3) | (index >> 1), ((index & 1) << 7) | (channels << 3)], rate, channels, head, whole })
}

/// One FLAC frame of `n` samples at a place in the track: the samples as they are, or silence.
fn flac_frame(channels: u8, at: u64, n: usize, samples: Option<&[i16]>) -> Bytes {
    // A frame of any number of samples, which says where it begins; the rate is that of STREAMINFO.
    let mut out = vec![0xFF, 0xF9, 0x70, ((channels - 1) << 4) | 0x08];
    coded_number(at, &mut out);
    out.extend(((n - 1) as u16).to_be_bytes());
    out.push(crc(&out, 0x0700, 8) as u8);
    for channel in 0..usize::from(channels) {
        match samples {
            Some(all) => {
                out.push(0x02);
                out.extend(all.iter().skip(channel).step_by(usize::from(channels)).flat_map(|s| s.to_be_bytes()));
            }
            None => out.extend([0, 0, 0]),
        }
    }
    let sum = crc(&out, 0x8005, 16);
    out.extend(sum.to_be_bytes());
    out.into()
}

/// A number of up to 36 bits in the way of UTF-8, as a FLAC frame has it.
fn coded_number(n: u64, out: &mut Vec<u8>) {
    if n < 0x80 {
        return out.push(n as u8);
    }
    // With k bytes to follow, the first has room for 6 - k bits.
    let k = (1..6).find(|k| n < 1u64 << (6 * k + 6 - k)).unwrap_or(6);
    out.push((0xFF00u16 >> (k + 1)) as u8 | if k < 6 { (n >> (6 * k)) as u8 } else { 0 });
    out.extend((0..k).rev().map(|i| 0x80 | ((n >> (6 * i)) as u8 & 0x3F)));
}

/// The two sums of FLAC: of 16 bits, and of 8 bits with the polynomial in the upper byte.
fn crc(data: &[u8], polynomial: u16, bits: u8) -> u16 {
    let sum = data.iter().fold(0u16, |sum, byte| (0..8).fold(sum ^ (u16::from(*byte) << 8), |s, _| if s & 0x8000 != 0 { (s << 1) ^ polynomial } else { s << 1 }));
    sum >> (16 - bits)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 20 ms of G.711 at 8 kHz, loud all through.
    pub(crate) fn packet(time: u64) -> Sound {
        Sound { codec: 3, sub: 1, channels: 1, bits: 16, rate: 8000, timestamp_ms: time, data: Bytes::from(vec![0x80u8; 160]) }
    }

    /// A frame of AAC-LC, 48 kHz, stereo, with `content` after its header.
    pub(crate) fn aac(time: u64, content: &[u8]) -> Sound {
        let whole = content.len() + 7;
        let head = [0xFF, 0xF1, (1 << 6) | (3 << 2), (2 << 6) | (whole >> 11) as u8, (whole >> 3) as u8, (whole << 5) as u8 | 0x1F, 0xFC];
        Sound { codec: 0x11, sub: 0, channels: 2, bits: 16, rate: 48_000, timestamp_ms: time, data: [&head[..], content].concat().into() }
    }

    fn joined(frames: &[Frame]) {
        assert!(frames.windows(2).all(|w| w[0].at + u64::from(w[0].samples) == w[1].at), "no holes: {:?}", frames.iter().map(|f| (f.at, f.samples)).collect::<Vec<_>>());
    }

    #[test]
    fn the_sums_and_numbers_of_flac_are_those_of_the_format() {
        assert_eq!((crc(b"123456789", 0x0700, 8), crc(b"123456789", 0x8005, 16)), (0xF4, 0xFEE8));
        let coded = |n: u64| {
            let mut out = vec![];
            coded_number(n, &mut out);
            out
        };
        for letter in ['\u{7F}', '\u{80}', '\u{7FF}', '\u{800}', '\u{FFFF}', '\u{10FFFF}'] {
            assert_eq!(coded(u64::from(u32::from(letter))), letter.to_string().into_bytes());
        }
        assert_eq!(coded((1 << 36) - 1), [0xFE, 0xBF, 0xBF, 0xBF, 0xBF, 0xBF, 0xBF]);
        assert_eq!((coded(1 << 21).len(), coded(1 << 26).len(), coded(1 << 31).len()), (5, 6, 7));
    }

    #[test]
    fn packets_follow_each_other_and_a_pause_is_silence_up_to_the_next_group() {
        let mut t = Track::of(&packet(0)).unwrap();
        // From before the first picture nothing but the half of a packet that reaches over it; then packets whose times are not exact.
        t.hear(&[packet(960), packet(990), packet(1011), packet(1029), packet(1500)], None);
        let frames = t.frames(1000, Some(3000));
        joined(&frames);
        let loud: Vec<(u64, u32)> = frames.iter().filter(|f| f.data.len() > 30).map(|f| (f.at, f.samples)).collect();
        assert_eq!(loud, [(0, 400), (4000, 160)]);
        assert_eq!((t.length(), frames.iter().map(|f| f.samples).max()), (16_000, Some(4096)));
        // A packet that is there already is not written twice; the next group goes on where this one ended.
        t.hear(&[packet(1500), packet(3000)], None);
        let frames = t.frames(1000, None);
        assert_eq!(frames.iter().map(|f| (f.at, f.samples)).collect::<Vec<_>>(), [(16_000, 160)]);
        assert_eq!(t.again().length(), 0);
    }

    #[test]
    fn aac_stays_as_it_was_and_its_pauses_are_frames_of_silence() {
        let first = aac(10_000, &[1, 2, 3]);
        let mut t = Track::of(&first).unwrap();
        assert_eq!((t.rate, t.channels, t.matroska()), (48_000, 2, ("A_AAC", vec![0x11, 0x90])));
        // Two frames in one packet, then a pause of a second.
        let two = Sound { data: [&first.data[..], &aac(0, &[4, 5]).data].concat().into(), ..first.clone() };
        t.hear(&[two, aac(11_000, &[6])], None);
        let frames = t.frames(10_000, None);
        joined(&frames);
        assert_eq!((&frames[0].data[..], &frames[1].data[..], &frames.last().unwrap().data[..]), (&[1u8, 2, 3][..], &[4u8, 5][..], &[6u8][..]));
        assert!(frames[2..frames.len() - 1].iter().all(|f| f.data.len() == 9) && (t.ms(frames.last().unwrap().at) - 1000).abs() < 25);
        assert!(t.takes(&first) && !t.takes(&packet(0)));
        assert!(Track::of(&Sound { data: Bytes::from_static(&[1, 2, 3, 4, 5, 6, 7, 8]), ..first }).unwrap_err().contains("AAC"));
    }
}
