//! Export of recordings: a span of the recordings of one or more cameras, as video files (MP4 or
//! Matroska), as still images (JPEG) or in the XProtect format (xprotect.rs, which writes that one).
//!
//! A job has a connection for recordings of its own (imageserver.rs, `Client::playback`), one
//! camera after the other. For video: `goto` the begin of the span, then `next` until its end.
//! Every answer is one group of pictures as the camera coded them, and that is what goes into the
//! file: H.264, H.265 or AV1, nothing is coded again. The sound of the camera's microphone is read
//! beside it over a connection of its own and goes in as a second track (soundtrack.rs). For still images the connection asks
//! the recording server for JPEG (it converts the pictures itself) and `goto` every interval of
//! the span. The pictures are fetched with the login of who exports; whether they
//! may is decided before (api/viewing.rs: the user's own Export permission).
//!
//! The files are written by the small muxers here. `Mkv`: EBML header, one Segment with SeekHead,
//! Info, Tracks (the `avcC` / `hvcC` record of h26x.rs as CodecPrivate), a Cluster per group of
//! pictures with SimpleBlocks (NAL units behind their lengths), and Cues to every key frame at
//! the end. `Mp4`: a fragmented ISO BMFF file: `ftyp`, `moov` (the same record as `avcC` /
//! `hvcC`), a `moof` and `mdat` per group of pictures, and `mfra` at the end to find the key
//! frames. The times are those of the pictures themselves, counted from the first one; where a
//! camera's times jump about inside a group, the pictures are spread by the median distance.
//!
//! An export's files are kept in a folder of their own (`exports/<id>/0`, `1`, …) with a note
//! beside it (`exports/<id>.json`). They are downloaded as one ZIP, one video file too, that is put
//! together while it is sent (api/support.rs, `stored_layout`), with `export.txt` in it: what
//! was exported, by whom, and the SHA-256 of every file.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::watch;
use uuid::Uuid;

use crate::av1;
use crate::h26x::{self, Codec, Params, Sets};
use crate::imageserver::{self, Client, Event, Picture};
use crate::lapse::{self, Timelapse};
use crate::live::{self, Live};
use crate::objectsearch::Tries;
use crate::ptz::UserToken;
use crate::recorders::{NotOpened, OwnToken};
use crate::soundtrack::Track;
use crate::xprotect::{self, XProtect};

// ---------- limits

/// How much is exported.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Exports that are written at once, of everyone.
    pub running: usize,
    /// The longest span of one export.
    pub span_ms: i64,
    /// The largest file of an export: a camera's video that is larger is split into parts.
    pub bytes: u64,
    /// Cameras in one export.
    pub cameras: usize,
    /// Still images in one export.
    pub stills: u64,
    /// A finished export is kept for this long.
    pub keep: Duration,
    /// And for this long after the first download that took all of it.
    pub after_download: Duration,
    /// Exports one user has in the list at once (running and finished).
    pub per_user: usize,
    /// A recording server gets this long to answer one request.
    pub answer: Duration,
    /// Exports one user has running at once.
    pub running_per_user: usize,
    /// What the exports of everyone take together at most (settings key `exportsMaxTotalGb`).
    pub total_bytes: u64,
    /// Nothing is exported while the disk of the exports has less than this free.
    pub free_bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { running: 2, span_ms: 24 * 3_600_000, bytes: 2 * 1024 * 1024 * 1024, cameras: 16, stills: 10_000, keep: Duration::from_secs(24 * 3600), after_download: Duration::from_secs(600), per_user: 10, answer: Duration::from_secs(10), running_per_user: 1, total_bytes: 20 * 1024 * 1024 * 1024, free_bytes: 2 * 1024 * 1024 * 1024 }
    }
}

/// How long a stopped export's writes that were on their way get before what they left is deleted again.
const SETTLE: Duration = Duration::from_secs(1);
/// How long the tidy still looks for what a stopped export's late writes left (`stopped`).
const WATCH_STOPPED: Duration = Duration::from_secs(600);

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(directory: *const u16, free_for_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
}

/// How much room the disk of a folder has left for the service. None when Windows does not say.
pub fn free_space(folder: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // A path that ends with a zero and one number to fill in; the other two are not asked for.
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
    #[cfg(not(windows))]
    {
        let _ = folder;
        None
    }
}

// ---------- Matroska

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER: u32 = 0x1F43_B675;
const CUES: u32 = 0x1C53_BB6B;
/// A block's time is 16 bits from its cluster's: a cluster is ended before that runs out.
const CLUSTER_AT_MOST_MS: i64 = 30_000;

fn id_bytes(id: u32) -> Vec<u8> {
    id.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect()
}

/// A length as EBML writes it, in as few bytes as it needs.
fn vint(n: u64) -> Vec<u8> {
    let length = (1..8).find(|l| n < (1u64 << (7 * l)) - 1).unwrap_or(8);
    let marked = n | 1u64 << (7 * length);
    marked.to_be_bytes()[8 - length..].to_vec()
}

/// A length in eight bytes, for what is filled in when the file is complete.
fn vint8(n: u64) -> [u8; 8] {
    (n | 1u64 << 56).to_be_bytes()
}

fn el(id: u32, body: &[u8]) -> Vec<u8> {
    [id_bytes(id), vint(body.len() as u64), body.to_vec()].concat()
}

fn uint(id: u32, value: u64) -> Vec<u8> {
    let bytes: Vec<u8> = value.to_be_bytes().into_iter().skip_while(|b| *b == 0).collect();
    el(id, if bytes.is_empty() { &[0] } else { &bytes })
}

fn text(id: u32, value: &str) -> Vec<u8> {
    el(id, value.as_bytes())
}

/// The NAL units of a picture in Annex B, each behind its length in four bytes.
pub fn length_prefixed(annex_b: &[u8]) -> Vec<u8> {
    let all = h26x::nals(annex_b);
    let mut out = Vec::with_capacity(annex_b.len() + 8);
    for (i, (_, h)) in all.iter().enumerate() {
        let mut end = all.get(i + 1).map_or(annex_b.len(), |next| next.0);
        // Zeros at the end belong to the next start code. The last unit keeps what it has: its
        // closing bit is never zero, so nothing of it is zeros to cut.
        while i + 1 < all.len() && end > *h && annex_b[end - 1] == 0 {
            end -= 1;
        }
        if *h >= end {
            continue;
        }
        out.extend_from_slice(&((end - h) as u32).to_be_bytes());
        out.extend_from_slice(&annex_b[*h..end]);
    }
    out
}

/// A picture as a file holds it: NAL units behind their lengths, or the units of AV1.
fn sample(codec: Codec, data: &[u8]) -> Vec<u8> {
    if codec == Codec::Av1 { av1::sample(data) } else { length_prefixed(data) }
}

fn median(mut values: Vec<i64>) -> Option<i64> {
    values.sort_unstable();
    (!values.is_empty()).then(|| values[values.len() / 2])
}

/// The times the pictures of one group get in the file. As a rule their own. Where they jump
/// about (one that is not after the one before, or a step of more than three times or less than
/// a third of the usual one), the pictures are spread from the first by the median step, and
/// closer when they would reach into the next group, which begins at `next`.
pub fn stamps(times: &[i64], next: Option<i64>) -> Vec<i64> {
    let steps: Vec<i64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let Some(usual) = median(steps.clone()).map(|m| m.max(1)) else { return times.to_vec() };
    if steps.iter().all(|s| *s > 0 && *s <= usual * 3 && *s * 3 >= usual) {
        return times.to_vec();
    }
    let room = next.map(|next| (next - times[0]) / times.len() as i64).filter(|room| *room >= 1);
    let step = room.map_or(usual, |room| usual.min(room));
    (0..times.len() as i64).map(|i| times[0] + i * step).collect()
}

/// One picture of a recording: its time, whether it is a key frame, and its bytes in Annex B.
pub type Shot = (i64, bool, Bytes);

/// What is filled in at an offset of the file when it is complete.
pub type Patch = (u64, Vec<u8>);

/// What can be decoded of the groups of one camera: the parameter sets seen so far, the first
/// complete ones (the decoder set-up of the file), and how many groups held nothing to show.
#[derive(Clone, Default)]
struct Coded {
    codec: Option<Codec>,
    sets: Sets,
    params: Option<Params>,
    unreadable: u32,
}

impl Coded {
    /// The pictures of a group that can be decoded, NAL units behind their lengths: nothing
    /// before the first key frame with its parameter sets, and every key frame with the sets it
    /// does not carry put in front. The error is video that cannot be read or changed its codec.
    fn pictures(&mut self, codec: Codec, shots: &[Shot]) -> Result<Vec<(i64, bool, Vec<u8>)>, String> {
        if self.codec != Some(codec) {
            if self.params.is_some() {
                return Err(format!("The camera changed from {} to {} inside this span. Export the two parts one by one.", self.codec.map(Codec::name).unwrap_or_default(), codec.name()));
            }
            (self.codec, self.sets) = (Some(codec), Sets::default());
        }
        // Parameter sets that came on their own are kept; what holds no picture is left out.
        let mut pictures: Vec<(i64, bool, Vec<u8>)> = vec![];
        let mut started = false;
        for (time, key, data) in shots {
            let carried = self.sets.take(data, codec);
            if !h26x::has_picture(data, codec) {
                continue;
            }
            if !*key {
                if started {
                    pictures.push((*time, false, sample(codec, data)));
                }
                continue;
            }
            let Some(params) = self.sets.build(codec) else { continue };
            // A key frame gets the parameter sets it does not carry: every one of them can be decoded from.
            let front = params.annex_b(carried);
            pictures.push((*time, true, sample(codec, &[&front[..], &data[..]].concat())));
            if self.params.is_none() {
                self.params = Some(params);
            }
            started = true;
        }
        if pictures.is_empty() {
            self.unreadable += 1;
            if self.unreadable >= 5 && self.params.is_none() {
                return Err(format!("The {} video of this camera cannot be read, so it cannot be exported.", codec.name()));
            }
        }
        Ok(pictures)
    }
}

/// Writes a Matroska file piece by piece: every call answers the bytes that follow.
#[derive(Clone)]
pub struct Mkv {
    title: String,
    app: String,
    /// Bytes handed out so far.
    pub pos: u64,
    /// Where the content of the Segment begins.
    segment: u64,
    /// The time of the first picture: the zero of the file.
    pub start: Option<i64>,
    /// The time of the last picture written, from the start.
    last: i64,
    step: i64,
    /// The times given are those of the file, however far apart: a time-lapse, whose picture stays where no moment brought a new one.
    given: bool,
    cues: Vec<(u64, u64)>,
    coded: Coded,
    sound: Option<Track>,
    pub pictures: u64,
    segment_size_at: u64,
    duration_at: u64,
    cues_seek_at: u64,
}

impl Mkv {
    pub fn new(title: &str) -> Mkv {
        Mkv { title: title.chars().take(200).collect(), app: format!("OpenXClient {}", env!("CARGO_PKG_VERSION")), pos: 0, segment: 0, start: None, last: -1, step: 40, given: false, cues: vec![], coded: Coded::default(), sound: None, pictures: 0, segment_size_at: 0, duration_at: 0, cues_seek_at: 0 }
    }

    /// How many bytes the end of the file takes at most.
    pub fn tail(&self) -> u64 {
        32 + self.cues.len() as u64 * 32
    }

    /// Everything before the first cluster. All lengths in it are known, so it is made in one piece.
    fn head(&mut self, params: &Params, start: i64) -> Vec<u8> {
        let ebml = el(EBML, &[uint(0x4286, 1), uint(0x42F7, 1), uint(0x42F2, 4), uint(0x42F3, 8), text(0x4282, "matroska"), uint(0x4287, 4), uint(0x4285, 2)].concat());
        // A place in the Segment as eight bytes, whatever the number: the SeekHead has one size.
        let seek = |id: u32, at: u64| el(0x4DBB, &[el(0x53AB, &id_bytes(id)), el(0x53AC, &at.to_be_bytes())].concat());
        let seek_head_size = el(SEEK_HEAD, &[seek(INFO, 0), seek(TRACKS, 0), seek(CUES, 0)].concat()).len() as u64;
        // 2001-01-01T00:00:00Z in milliseconds since 1970: the zero of a Matroska date.
        let date = (start - 978_307_200_000).saturating_mul(1_000_000);
        let info_body = [uint(0x2A_D7B1, 1_000_000), text(0x4D80, &self.app), text(0x5741, &self.app), el(0x4461, &date.to_be_bytes()), text(0x7BA9, &self.title), el(0x4489, &0f64.to_be_bytes())].concat();
        let info = el(INFO, &info_body);
        let codec_id = match params.codec {
            Codec::H265 => "V_MPEGH/ISO/HEVC",
            Codec::Av1 => "V_AV1",
            _ => "V_MPEG4/ISO/AVC",
        };
        let video = el(0xE0, &[uint(0xB0, params.width as u64), uint(0xBA, params.height as u64)].concat());
        let entry = el(0xAE, &[uint(0xD7, 1), uint(0x73C5, 1), uint(0x83, 1), uint(0x9C, 0), text(0x86, codec_id), el(0x63A2, &params.description()), uint(0x23_E383, self.step.max(1) as u64 * 1_000_000), video].concat());
        let sound = self.sound.as_ref().map(|t| {
            let (codec_id, setup) = t.matroska();
            let audio = el(0xE1, &[el(0xB5, &f64::from(t.rate).to_be_bytes()), uint(0x9F, u64::from(t.channels)), uint(0x6264, 16)].concat());
            el(0xAE, &[uint(0xD7, 2), uint(0x73C5, 2), uint(0x83, 2), uint(0x9C, 0), text(0x86, codec_id), el(0x63A2, &setup), audio].concat())
        });
        let tracks = el(TRACKS, &[entry, sound.unwrap_or_default()].concat());
        let seek_head = el(SEEK_HEAD, &[seek(INFO, seek_head_size), seek(TRACKS, seek_head_size + info.len() as u64), seek(CUES, 0)].concat());

        self.segment_size_at = ebml.len() as u64 + 4;
        self.segment = self.segment_size_at + 8;
        // The place of the Cues is the last eight bytes of the SeekHead; the duration the last eight of Info.
        self.cues_seek_at = self.segment + seek_head_size - 8;
        self.duration_at = self.segment + seek_head_size + info.len() as u64 - 8;
        [ebml, id_bytes(SEGMENT), vec![0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF], seek_head, info, tracks].concat()
    }

    /// One group of pictures (from a key frame to before the next), all of one codec. `next` is
    /// where the group after it begins, when one follows. Answers the bytes for the file: nothing
    /// while no key frame with its parameter sets was seen. The error is video that cannot be read.
    pub fn group(&mut self, codec: Codec, shots: &[Shot], next: Option<i64>) -> Result<Vec<u8>, String> {
        let pictures = self.coded.pictures(codec, shots)?;
        if pictures.is_empty() {
            return Ok(vec![]);
        }
        let times: Vec<i64> = pictures.iter().map(|p| p.0).collect();
        let times = if self.given { times } else { stamps(&times, next) };
        let mut out = vec![];
        if self.start.is_none() {
            let start = times[0];
            self.step = median(times.windows(2).map(|w| w[1] - w[0]).collect()).unwrap_or(self.step).clamp(1, 10_000);
            let params = self.coded.params.clone().ok_or("The video of this camera cannot be read.")?;
            out = self.head(&params, start);
            self.pos = out.len() as u64;
            self.start = Some(start);
        }
        let start = self.start.unwrap_or(0);
        // The pictures (track 1) and the sound (track 2) in the order of their times, a picture first.
        let frames = self.sound.as_mut().map(|t| t.frames(start, next)).unwrap_or_default();
        let mut blocks: Vec<(i64, u8, bool, &[u8])> = vec![];
        for ((_, key, data), time) in pictures.iter().zip(times) {
            // Never back, and never two pictures at one time: players sort by it.
            self.last = (time - start).max(self.last + 1);
            blocks.push((self.last, 1, *key, data));
        }
        self.pictures += pictures.len() as u64;
        if let Some(t) = &self.sound {
            blocks.extend(frames.iter().map(|f| (t.ms(f.at), 2, true, &f.data[..])));
        }
        blocks.sort_by_key(|b| (b.0, b.1));
        // Sound from before the first picture (silence up to it) has clusters of its own: the times in a cluster
        // count from its begin, in 16 bits.
        let pictures = blocks.split_off(blocks.iter().position(|b| b.1 == 1).unwrap_or(0));
        out.extend(self.clusters(blocks));
        out.extend(self.clusters(pictures));
        Ok(out)
    }

    /// Sound alone, between two groups of pictures that are far apart: what was heard since the last call.
    pub fn pause(&mut self, next: Option<i64>) -> Vec<u8> {
        let (Some(start), Some(track)) = (self.start, self.sound.as_mut()) else { return vec![] };
        let frames = track.frames(start, next);
        let blocks = frames.iter().map(|f| (track.ms(f.at), 2, true, &f.data[..])).collect();
        self.clusters(blocks)
    }

    /// Clusters of these blocks: time, track, whether it is a key frame, and the data.
    fn clusters(&mut self, blocks: Vec<(i64, u8, bool, &[u8])>) -> Vec<u8> {
        let mut out = vec![];
        let mut cluster: Option<(i64, Vec<u8>)> = None;
        let close = |me: &mut Mkv, out: &mut Vec<u8>, cluster: Option<(i64, Vec<u8>)>| {
            if let Some((_, body)) = cluster {
                let bytes = el(CLUSTER, &body);
                me.pos += bytes.len() as u64;
                out.extend(bytes);
            }
        };
        for (at, track, key, data) in blocks {
            if cluster.as_ref().is_none_or(|(began, _)| at - began > CLUSTER_AT_MOST_MS) {
                close(self, &mut out, cluster.take());
                if key && track == 1 {
                    self.cues.push((at as u64, self.pos - self.segment));
                }
                cluster = Some((at, uint(0xE7, at as u64)));
            }
            let (began, body) = cluster.as_mut().expect("a cluster is open");
            body.extend(id_bytes(0xA3));
            body.extend(vint(data.len() as u64 + 4));
            body.push(0x80 | track);
            body.extend_from_slice(&((at - *began) as i16).to_be_bytes());
            body.push(if key { 0x80 } else { 0 });
            body.extend_from_slice(data);
        }
        close(self, &mut out, cluster.take());
        out
    }

    /// The end of the file: the Cues, and what is filled in further up now that all is known.
    /// None when no picture was written: there is no file to end.
    pub fn finish(&mut self) -> Option<(Vec<u8>, Vec<Patch>)> {
        self.start?;
        let points: Vec<u8> = self.cues.iter().flat_map(|(time, at)| el(0xBB, &[uint(0xB3, *time), el(0xB7, &[uint(0xF7, 1), uint(0xF1, *at)].concat())].concat())).collect();
        let cues = el(CUES, &points);
        let cues_at = self.pos - self.segment;
        self.pos += cues.len() as u64;
        let duration = (self.last + self.step).max(self.sound.as_ref().map_or(0, |t| t.ms(t.length()))) as f64;
        Some((cues, vec![(self.segment_size_at, vint8(self.pos - self.segment).to_vec()), (self.cues_seek_at, cues_at.to_be_bytes().to_vec()), (self.duration_at, duration.to_be_bytes().to_vec())]))
    }
}

// ---------- MP4 (fragmented ISO BMFF)

fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [((body.len() + 8) as u32).to_be_bytes().as_slice(), kind, body].concat()
}

/// A box with a version and flags in front of its body.
fn full(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    boxed(kind, &[&[version][..], &flags.to_be_bytes()[1..], body].concat())
}

/// The sample table of a track of a fragmented file: how its samples are coded, and no samples.
fn sample_table(entry: &[u8]) -> Vec<u8> {
    boxed(b"stbl", &[full(b"stsd", 0, 0, &[&1u32.to_be_bytes()[..], entry].concat()), full(b"stts", 0, 0, &[0u8; 4]), full(b"stsc", 0, 0, &[0u8; 4]), full(b"stsz", 0, 0, &[0u8; 8]), full(b"stco", 0, 0, &[0u8; 4])].concat())
}

/// A `traf`: the samples of one track in a fragment, the first at `at`. `run` is the body of its
/// `trun`, which begins with their number and the place of their data (filled in later); answers
/// where in the box that place is.
fn track_run(track: u32, at: u64, flags: u32, run: &[u8]) -> (Vec<u8>, usize) {
    let tfhd = full(b"tfhd", 0, 0x02_0000, &track.to_be_bytes());
    let tfdt = full(b"tfdt", 1, 0, &at.to_be_bytes());
    let place = 8 + tfhd.len() + tfdt.len() + 12 + 4;
    (boxed(b"traf", &[tfhd, tfdt, full(b"trun", 0, flags, run)].concat()), place)
}

/// The `traf` of these frames of sound, as `track_run`; nothing when there are none.
fn sound_run(frames: &[crate::soundtrack::Frame]) -> (Vec<u8>, usize) {
    let Some(first) = frames.first() else { return (vec![], 0) };
    let mut run = [(frames.len() as u32).to_be_bytes(), [0; 4]].concat();
    for (i, f) in frames.iter().enumerate() {
        let duration = frames.get(i + 1).map_or(u64::from(f.samples), |n| n.at - f.at);
        run.extend((duration as u32).to_be_bytes());
        run.extend((f.data.len() as u32).to_be_bytes());
    }
    track_run(2, first.at, 0x00_0301, &run)
}

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];
/// Seconds from 1904-01-01 to 1970-01-01: the zero of an MP4 date.
const MP4_EPOCH_S: i64 = 2_082_844_800;
/// Sample flags: a key frame (depends on nothing), and a picture that depends on others and is no place to start.
const SYNC: u32 = 0x0200_0000;
const NOT_SYNC: u32 = 0x0101_0000;

/// Writes a fragmented MP4 file piece by piece, as `Mkv` does: `ftyp` and `moov` before the
/// first group, then a `moof` and its `mdat` per group of pictures, and `mfra` at the end. The
/// time scale is milliseconds. The last picture of a group lasts until the next group begins,
/// so a gap in the recordings shows the last picture before it, in every player alike.
#[derive(Clone)]
pub struct Mp4 {
    coded: Coded,
    sound: Option<Track>,
    /// Bytes handed out so far.
    pub pos: u64,
    /// The time of the first picture: the zero of the file.
    pub start: Option<i64>,
    /// The time of the last picture written, and where it ends, from the start.
    last: i64,
    end: i64,
    step: i64,
    /// The times given are those of the file, however far apart: a time-lapse, whose picture stays where no moment brought a new one.
    given: bool,
    sequence: u32,
    pub pictures: u64,
    /// Each fragment: its time and where its `moof` begins in the file.
    fragments: Vec<(u64, u64)>,
    /// Where the durations (eight bytes each) are filled in when the file is complete: of the film,
    /// of the pictures, and of the sound (in milliseconds, then in samples).
    film_at: Vec<u64>,
    pictures_at: Vec<u64>,
    sound_at: Vec<u64>,
}

impl Default for Mp4 {
    fn default() -> Mp4 {
        Mp4 { coded: Coded::default(), sound: None, pos: 0, start: None, last: -1, end: 0, step: 40, given: false, sequence: 0, pictures: 0, fragments: vec![], film_at: vec![], pictures_at: vec![], sound_at: vec![] }
    }
}

impl Mp4 {
    /// How many bytes the end of the file takes at most.
    pub fn tail(&self) -> u64 {
        8 + 24 + self.fragments.len() as u64 * 19 + 16
    }

    fn head(&mut self, params: &Params, start: i64) -> Vec<u8> {
        let (kind, record) = match params.codec {
            Codec::H265 => (b"hev1", b"hvcC"),
            Codec::Av1 => (b"av01", b"av1C"),
            _ => (b"avc1", b"avcC"),
        };
        let ftyp = boxed(b"ftyp", &[b"isom".as_slice(), &0x200u32.to_be_bytes(), b"isom", b"iso6", b"mp41", kind].concat());
        let created = (start / 1000 + MP4_EPOCH_S).max(0) as u64;
        let matrix: Vec<u8> = MATRIX.iter().flat_map(|m| m.to_be_bytes()).collect();
        let mvhd = full(b"mvhd", 1, 0, &[&created.to_be_bytes()[..], &created.to_be_bytes(), &1000u32.to_be_bytes(), &0u64.to_be_bytes(), &0x0001_0000u32.to_be_bytes(), &0x0100u16.to_be_bytes(), &[0u8; 10], &matrix, &[0u8; 24], &(if self.sound.is_some() { 3u32 } else { 2 }).to_be_bytes()].concat());
        let (w, h) = (params.width.min(0xFFFF), params.height.min(0xFFFF));
        let tkhd = full(b"tkhd", 1, 3, &[&created.to_be_bytes()[..], &created.to_be_bytes(), &1u32.to_be_bytes(), &[0u8; 4], &0u64.to_be_bytes(), &[0u8; 8], &[0u8; 8], &matrix, &(w << 16).to_be_bytes(), &(h << 16).to_be_bytes()].concat());
        let mdhd = full(b"mdhd", 1, 0, &[&created.to_be_bytes()[..], &created.to_be_bytes(), &1000u32.to_be_bytes(), &0u64.to_be_bytes(), &0x55C4u16.to_be_bytes(), &[0u8; 2]].concat());
        let hdlr = full(b"hdlr", 0, 0, &[&[0u8; 4][..], b"vide", &[0u8; 12], b"VideoHandler\0"].concat());
        // The parameter sets go in front of key frames too (`Coded`): `hev1` is the HEVC entry that allows that; `avc1` allows it as it is.
        let config = boxed(record, &params.description());
        let entry = boxed(kind, &[&[0u8; 6][..], &1u16.to_be_bytes(), &[0u8; 16], &(w as u16).to_be_bytes(), &(h as u16).to_be_bytes(), &0x0048_0000u32.to_be_bytes(), &0x0048_0000u32.to_be_bytes(), &[0u8; 4], &1u16.to_be_bytes(), &[0u8; 32], &0x0018u16.to_be_bytes(), &0xFFFFu16.to_be_bytes(), &config].concat());
        let dinf = boxed(b"dinf", &full(b"dref", 0, 0, &[&1u32.to_be_bytes()[..], &full(b"url ", 0, 1, &[])].concat()));
        let minf = boxed(b"minf", &[full(b"vmhd", 0, 1, &[0u8; 8]), dinf.clone(), sample_table(&entry)].concat());
        let mdia = boxed(b"mdia", &[mdhd.clone(), hdlr, minf].concat());
        let trak = boxed(b"trak", &[tkhd.clone(), mdia].concat());
        let trex = |track: u32| full(b"trex", 0, 0, &[&track.to_be_bytes()[..], &1u32.to_be_bytes(), &[0u8; 12]].concat());
        let mut sound = vec![];
        let mut extends = vec![full(b"mehd", 1, 0, &0u64.to_be_bytes()), trex(1)];
        if let Some(t) = &self.sound {
            let tkhd = full(b"tkhd", 1, 3, &[&created.to_be_bytes()[..], &created.to_be_bytes(), &2u32.to_be_bytes(), &[0u8; 4], &0u64.to_be_bytes(), &[0u8; 8], &[0, 0, 0, 0, 1, 0, 0, 0], &matrix, &[0u8; 8]].concat());
            let mdhd = full(b"mdhd", 1, 0, &[&created.to_be_bytes()[..], &created.to_be_bytes(), &t.rate.to_be_bytes(), &0u64.to_be_bytes(), &0x55C4u16.to_be_bytes(), &[0u8; 2]].concat());
            let hdlr = full(b"hdlr", 0, 0, &[&[0u8; 4][..], b"soun", &[0u8; 12], b"SoundHandler\0"].concat());
            let (kind, setup_kind, setup) = t.mp4();
            // The field has 16 bits for the samples a second; more than that only the set-up says.
            let rate = u16::try_from(t.rate).unwrap_or(0);
            let entry = boxed(kind, &[&[0u8; 6][..], &1u16.to_be_bytes(), &[0u8; 8], &u16::from(t.channels).to_be_bytes(), &16u16.to_be_bytes(), &[0u8; 4], &rate.to_be_bytes(), &[0u8; 2], &full(setup_kind, 0, 0, &setup)].concat());
            let minf = boxed(b"minf", &[full(b"smhd", 0, 0, &[0u8; 4]), dinf, sample_table(&entry)].concat());
            let at = (ftyp.len() + 8 + mvhd.len() + trak.len() + 8) as u64;
            self.sound_at = vec![at + 36, at + tkhd.len() as u64 + 8 + 32];
            sound = boxed(b"trak", &[tkhd, boxed(b"mdia", &[mdhd, hdlr, minf].concat())].concat());
            extends.push(trex(2));
        }
        let mvex = boxed(b"mvex", &extends.concat());
        let moov = boxed(b"moov", &[mvhd.clone(), trak.clone(), sound.clone(), mvex].concat());
        // Where the durations are: in mvhd, tkhd and mdhd after the box, version, flags and two dates (and the time scale or track), in mehd right after its flags.
        let moov_at = ftyp.len() as u64;
        let mvhd_at = moov_at + 8;
        let trak_at = mvhd_at + mvhd.len() as u64;
        let tkhd_at = trak_at + 8;
        let mdhd_at = tkhd_at + tkhd.len() as u64 + 8;
        let mehd_at = trak_at + (trak.len() + sound.len()) as u64 + 8;
        (self.film_at, self.pictures_at) = (vec![mvhd_at + 32, mehd_at + 12], vec![tkhd_at + 36, mdhd_at + 32]);
        [ftyp, moov].concat()
    }

    /// One group of pictures, as `Mkv::group`. `next` is where the group after it begins.
    pub fn group(&mut self, codec: Codec, shots: &[Shot], next: Option<i64>) -> Result<Vec<u8>, String> {
        let pictures = self.coded.pictures(codec, shots)?;
        if pictures.is_empty() {
            return Ok(vec![]);
        }
        let times: Vec<i64> = pictures.iter().map(|p| p.0).collect();
        let times = if self.given { times } else { stamps(&times, next) };
        let mut out = vec![];
        if self.start.is_none() {
            let start = times[0];
            self.step = median(times.windows(2).map(|w| w[1] - w[0]).collect()).unwrap_or(self.step).clamp(1, 10_000);
            let params = self.coded.params.clone().ok_or("The video of this camera cannot be read.")?;
            out = self.head(&params, start);
            self.pos = out.len() as u64;
            self.start = Some(start);
        }
        let start = self.start.unwrap_or(0);
        // Never back, and never two pictures at one time; a group begins where the one before ended.
        let mut at: Vec<i64> = vec![];
        for time in &times {
            let t = if at.is_empty() { (time - start).max(self.end) } else { (time - start).max(self.last + 1) };
            at.push(t);
            self.last = t;
        }
        let last = *at.last().expect("a group has pictures");
        let tail = next.map(|n| n - start - last).filter(|d| *d >= 1).unwrap_or(self.step);
        self.end = last + tail;
        self.sequence += 1;
        let mut run = vec![];
        run.extend((pictures.len() as u32).to_be_bytes());
        run.extend(0u32.to_be_bytes()); // where the data begins: filled in below
        for (i, (_, key, data)) in pictures.iter().enumerate() {
            let duration = at.get(i + 1).map_or(tail, |n| n - at[i]);
            run.extend((duration as u32).to_be_bytes());
            run.extend((data.len() as u32).to_be_bytes());
            run.extend((if *key { SYNC } else { NOT_SYNC }).to_be_bytes());
        }
        let mfhd = full(b"mfhd", 0, 0, &self.sequence.to_be_bytes());
        let (traf, place) = track_run(1, at[0] as u64, 0x00_0701, &run);
        let frames = self.sound.as_mut().map(|t| t.frames(start, next)).unwrap_or_default();
        let (sound, sound_place) = sound_run(&frames);
        let (place, sound_place) = (8 + mfhd.len() + place, 8 + mfhd.len() + traf.len() + sound_place);
        let mut moof = boxed(b"moof", &[mfhd, traf, sound].concat());
        // The pictures, then the sound.
        let mut data: Vec<u8> = pictures.iter().flat_map(|p| p.2.iter().copied()).collect();
        let data_at = moof.len() + 8;
        moof[place..place + 4].copy_from_slice(&(data_at as u32).to_be_bytes());
        if !frames.is_empty() {
            moof[sound_place..sound_place + 4].copy_from_slice(&((data_at + data.len()) as u32).to_be_bytes());
            data.extend(frames.iter().flat_map(|f| f.data.iter().copied()));
        }
        self.fragments.push((at[0] as u64, self.pos));
        self.pos += moof.len() as u64 + 8 + data.len() as u64;
        self.pictures += pictures.len() as u64;
        out.extend(moof);
        out.extend(((data.len() + 8) as u32).to_be_bytes());
        out.extend(b"mdat");
        out.extend(data);
        Ok(out)
    }

    /// Sound alone, as `Mkv::pause`: a fragment without pictures.
    pub fn pause(&mut self, next: Option<i64>) -> Vec<u8> {
        let (Some(start), Some(track)) = (self.start, self.sound.as_mut()) else { return vec![] };
        let frames = track.frames(start, next);
        if frames.is_empty() {
            return vec![];
        }
        self.sequence += 1;
        let mfhd = full(b"mfhd", 0, 0, &self.sequence.to_be_bytes());
        let (traf, place) = sound_run(&frames);
        let place = 8 + mfhd.len() + place;
        let mut moof = boxed(b"moof", &[mfhd, traf].concat());
        let data_at = moof.len() as u32 + 8;
        moof[place..place + 4].copy_from_slice(&data_at.to_be_bytes());
        moof.extend(boxed(b"mdat", &frames.iter().flat_map(|f| f.data.iter().copied()).collect::<Vec<u8>>()));
        self.pos += moof.len() as u64;
        moof
    }

    /// The end of the file: `mfra` with the place of every fragment, and the durations further up.
    pub fn finish(&mut self) -> Option<(Vec<u8>, Vec<Patch>)> {
        self.start?;
        let entries: Vec<u8> = self.fragments.iter().flat_map(|(time, at)| [&time.to_be_bytes()[..], &at.to_be_bytes(), &[1u8, 1, 1]].concat()).collect();
        let tfra = full(b"tfra", 1, 0, &[&1u32.to_be_bytes()[..], &0u32.to_be_bytes(), &(self.fragments.len() as u32).to_be_bytes(), &entries].concat());
        let size = (8 + tfra.len() + 16) as u32;
        let mfra = boxed(b"mfra", &[tfra, full(b"mfro", 0, 0, &size.to_be_bytes())].concat());
        self.pos += mfra.len() as u64;
        let pictures = self.end.max(1) as u64;
        let (sound, samples) = self.sound.as_ref().map_or((0, 0), |t| (t.ms(t.length()) as u64, t.length()));
        let film = self.film_at.iter().map(|at| (*at, pictures.max(sound)));
        let all = film.chain(self.pictures_at.iter().map(|at| (*at, pictures))).chain(self.sound_at.iter().copied().zip([sound, samples]));
        Some((mfra, all.map(|(at, n)| (at, n.to_be_bytes().to_vec())).collect()))
    }
}

/// The muxer of one video file.
#[derive(Clone)]
pub enum Mux {
    Mkv(Mkv),
    Mp4(Mp4),
}

/// What a muxer can be taken back to: itself without the list that grows with every group (the
/// cues, the fragments), and how long that list was. Made in a time that does not grow with the file.
pub struct Mark(Mux, usize);

impl Mark {
    /// Whether the file had pictures at the mark.
    pub fn started(&self) -> bool {
        self.0.started()
    }
}

impl Mux {
    /// Where the muxer is now, to take it back there when a group is not written after all.
    pub fn mark(&mut self) -> Mark {
        match self {
            Mux::Mkv(m) => {
                let cues = std::mem::take(&mut m.cues);
                let (light, n) = (m.clone(), cues.len());
                m.cues = cues;
                Mark(Mux::Mkv(light), n)
            }
            Mux::Mp4(m) => {
                let fragments = std::mem::take(&mut m.fragments);
                let (light, n) = (m.clone(), fragments.len());
                m.fragments = fragments;
                Mark(Mux::Mp4(light), n)
            }
        }
    }

    /// Back to the mark: as if the groups after it had not been given.
    pub fn rewind(&mut self, mark: Mark) {
        let Mark(light, n) = mark;
        match (self, light) {
            (Mux::Mkv(m), Mux::Mkv(light)) => {
                let mut cues = std::mem::take(&mut m.cues);
                cues.truncate(n);
                *m = light;
                m.cues = cues;
            }
            (Mux::Mp4(m), Mux::Mp4(light)) => {
                let mut fragments = std::mem::take(&mut m.fragments);
                fragments.truncate(n);
                *m = light;
                m.fragments = fragments;
            }
            (me, light) => *me = light,
        }
    }

    /// The muxer of the next file of the same camera: empty, but with the codec and the
    /// parameter sets seen so far, for a camera that does not send them with every key frame.
    pub fn follow(&self, title: &str) -> Mux {
        let carried = |c: &Coded| Coded { codec: c.codec, sets: c.sets.clone(), params: None, unreadable: 0 };
        match self {
            Mux::Mkv(m) => Mux::Mkv(Mkv { coded: carried(&m.coded), sound: m.sound.as_ref().map(Track::again), ..Mkv::new(title) }),
            Mux::Mp4(m) => Mux::Mp4(Mp4 { coded: carried(&m.coded), sound: m.sound.as_ref().map(Track::again), ..Mp4::default() }),
        }
    }

    /// How long a picture lasts that no other follows within its group, as each of a time-lapse,
    /// whose pictures keep the times they are given.
    fn paced(&mut self, step: i64) {
        match self {
            Mux::Mkv(m) => (m.step, m.given) = (step, true),
            Mux::Mp4(m) => (m.step, m.given) = (step, true),
        }
    }

    /// The track with the sound, when the file gets one: set before the first group.
    pub fn sound(&mut self) -> &mut Option<Track> {
        match self {
            Mux::Mkv(m) => &mut m.sound,
            Mux::Mp4(m) => &mut m.sound,
        }
    }

    /// The sound for the next group, up to where the group after it begins, or up to `until`
    /// when that is far away: `pause` writes the rest.
    fn hear(&mut self, sounds: &[imageserver::Sound], until: Option<i64>) {
        if let Some(track) = self.sound() {
            track.hear(sounds, until);
        }
    }
    fn pause(&mut self, next: Option<i64>) -> Vec<u8> {
        match self {
            Mux::Mkv(m) => m.pause(next),
            Mux::Mp4(m) => m.pause(next),
        }
    }

    /// Whether the file has sound that is not silence.
    fn sounding(&mut self) -> bool {
        self.sound().as_ref().is_some_and(|t| t.sounding)
    }

    pub fn group(&mut self, codec: Codec, shots: &[Shot], next: Option<i64>) -> Result<Vec<u8>, String> {
        match self {
            Mux::Mkv(m) => m.group(codec, shots, next),
            Mux::Mp4(m) => m.group(codec, shots, next),
        }
    }
    /// What the file would take if it ended now.
    pub fn takes(&self) -> u64 {
        match self {
            Mux::Mkv(m) => m.pos + m.tail(),
            Mux::Mp4(m) => m.pos + m.tail(),
        }
    }
    pub fn pictures(&self) -> u64 {
        match self {
            Mux::Mkv(m) => m.pictures,
            Mux::Mp4(m) => m.pictures,
        }
    }
    pub fn started(&self) -> bool {
        match self {
            Mux::Mkv(m) => m.start.is_some(),
            Mux::Mp4(m) => m.start.is_some(),
        }
    }
    pub fn finish(&mut self) -> Option<(Vec<u8>, Vec<Patch>)> {
        match self {
            Mux::Mkv(m) => m.finish(),
            Mux::Mp4(m) => m.finish(),
        }
    }
}

// ---------- what is exported

/// Said when a time-lapse is asked for as still images.
pub const STILLS_NO_LAPSE: &str = "Still images have their own interval.";
/// Said when one is asked for in the XProtect format, which holds what was recorded and nothing else.
pub const XPROTECT_NO_LAPSE: &str = "A time-lapse is exported as MP4 or Matroska.";

/// The intervals a still image can be taken at, in seconds.
pub const EVERY_S: [i64; 5] = [1, 5, 10, 30, 60];

/// What an export is written as.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    /// The cameras' own video in a fragmented MP4 file.
    Mp4,
    /// The cameras' own video in a Matroska file.
    Mkv,
    /// A JPEG picture every so often, converted by the recording server.
    Stills { every_ms: i64 },
    /// Milestone's own database, written by its library (xprotect.rs).
    XProtect,
}

impl Format {
    /// The format a request names: "mp4", "mkv", "jpeg" (with `every`, the seconds between two pictures) or "xprotect".
    pub fn parse(word: &str, every_s: Option<f64>) -> Result<Format, String> {
        match word {
            "mp4" => Ok(Format::Mp4),
            "mkv" => Ok(Format::Mkv),
            "xprotect" => Ok(Format::XProtect),
            "jpeg" => {
                let every = every_s.unwrap_or(10.0);
                if !(every.is_finite() && every.fract() == 0.0 && EVERY_S.contains(&(every as i64))) {
                    return Err("A still image can be taken every 1, 5, 10, 30 or 60 seconds".into());
                }
                Ok(Format::Stills { every_ms: every as i64 * 1000 })
            }
            _ => Err("An export is written as MP4, as Matroska, as still images (JPEG) or in the XProtect format".into()),
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Format::Mp4 => "mp4",
            Format::Mkv => "mkv",
            Format::Stills { .. } => "jpeg",
            Format::XProtect => "xprotect",
        }
    }

    /// How it is said in Activity and in the note of an export.
    pub fn said(self) -> String {
        match self {
            Format::Mp4 => "MP4".into(),
            Format::Mkv => "Matroska".into(),
            Format::Stills { every_ms } => format!("still images (JPEG), one every {}", every_text(every_ms)),
            Format::XProtect => "XProtect format".into(),
        }
    }

    fn mux(self, title: &str) -> Mux {
        match self {
            Format::Mkv => Mux::Mkv(Mkv::new(title)),
            _ => Mux::Mp4(Mp4::default()),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Format::Mkv => "mkv",
            Format::Mp4 => "mp4",
            Format::Stills { .. } => "jpg",
            Format::XProtect => "scp",
        }
    }
}

fn every_text(ms: i64) -> String {
    if ms >= 60_000 && ms % 60_000 == 0 { format!("{} min", ms / 60_000) } else { format!("{} s", ms / 1000) }
}

/// What a user asked to export.
#[derive(Debug, Clone)]
pub struct Order {
    /// The cameras, each with its name, in the order they are exported.
    pub cameras: Vec<(String, String)>,
    pub from: i64,
    pub to: i64,
    pub format: Format,
    /// Why the recordings are exported, when the user was asked: it goes into the note of the export.
    pub reason: Option<String>,
    /// The microphones whose sound goes into the video files. A time-lapse has none.
    pub sound: Microphones,
    /// A time-lapse of the recordings instead of all of them: video only.
    pub lapse: Option<Timelapse>,
    /// What an export in the XProtect format has besides.
    pub xprotect: Option<XProtect>,
}

/// Camera → the microphone that is exported with it, or why none is, though sound was asked for.
pub type Microphones = HashMap<String, Result<String, String>>;

/// One file of an export: its name in the download, its size, and what a recipient checks it by.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub crc: u32,
}

// ---------- jobs

/// How an export is.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// "running", "done" or "failed".
    pub state: &'static str,
    /// Why it failed, or what is to be said about files that are done.
    pub text: String,
    pub bytes: u64,
    /// The time of the last picture written.
    pub at: i64,
    pub pictures: u64,
    pub codec: String,
    pub ended: Option<DateTime<Utc>>,
    /// The camera that is being exported (its place in the order).
    pub camera: usize,
    /// The files that are complete: `exports/<id>/<n>` is the nth.
    pub files: Vec<Made>,
    /// The cameras of an export of several that were not exported (their place in the order), and why.
    pub missed: Vec<(usize, String)>,
    /// The cameras whose files have sound (their place in the order), and what is to be said about sound that is missing.
    pub heard: Vec<usize>,
    pub notes: Vec<String>,
    /// What its entry in Activity says of files that are done: where it stopped, what Milestone's library warned of.
    /// Sentences of ours only: a word of a recording server may carry what does not belong there.
    pub flaws: Vec<String>,
}

impl Status {
    fn new(from: i64) -> Status {
        Status { state: "running", text: String::new(), bytes: 0, at: from, pictures: 0, codec: String::new(), ended: None, camera: 0, files: vec![], missed: vec![], heard: vec![], notes: vec![], flaws: vec![] }
    }

    fn made(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// What it is before a camera of the export begins, to go back to when that camera is not exported after all.
    fn before(&self) -> Before {
        Before { files: self.files.len(), pictures: self.pictures, codec: self.codec.clone(), heard: self.heard.len(), notes: self.notes.len() }
    }

    /// Back to what it was before a camera that is not exported: its files, pictures and codec are not the export's.
    fn back_to(&mut self, before: &Before) {
        self.files.truncate(before.files);
        self.heard.truncate(before.heard);
        self.notes.truncate(before.notes);
        (self.pictures, self.codec) = (before.pictures, before.codec.clone());
        self.bytes = self.made();
    }
}

/// What an export had before one of its cameras began (`Status::before`).
#[derive(Debug, Clone)]
struct Before {
    files: usize,
    pictures: u64,
    codec: String,
    heard: usize,
    notes: usize,
}

/// What is said of a camera with a privacy mask: its recordings are not exported.
const MASKED: &str = "This camera has a privacy mask. OpenXClient does not export masked cameras.";

pub struct Job {
    pub id: Uuid,
    pub owner: String,
    /// The cameras, each with its name.
    pub cameras: Vec<(String, String)>,
    /// What the export is called in the list: the camera, or the first and how many more.
    pub name: String,
    pub from: i64,
    pub to: i64,
    pub format: Format,
    pub reason: Option<String>,
    pub sound: Microphones,
    pub lapse: Option<Timelapse>,
    pub xprotect: Option<xprotect::Options>,
    pub created: DateTime<Utc>,
    pub status: Mutex<Status>,
    cancel: watch::Sender<bool>,
    /// The token of its owner for the recording servers, while it is written.
    pub(crate) token: Mutex<Option<UserToken>>,
    /// For the XProtect format: the owner's token for Milestone's library and the password, until the sub service has them.
    pub(crate) login: Mutex<Option<xprotect::Login>>,
    /// Downloads of its files that are on their way, when the first of them took everything, and
    /// whether its owner deleted it meanwhile: all are read and written while the list of the
    /// exports is held. A restart forgets `fetched`: the export waits for a download again.
    readers: AtomicUsize,
    fetched: Mutex<Option<DateTime<Utc>>>,
    dropped: AtomicBool,
}

use crate::models::moment;

/// A moment for the name of a file, on the clock of the service.
fn local(ms: i64, format: &str) -> String {
    DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format(format).to_string()).unwrap_or_default()
}

/// A size as people say it: 12.3 MB.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.2} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1024)),
    }
}

/// A name without what a file name may not hold.
fn clean(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    // Cut first: Windows takes no folder that ends with a space or a dot, and still images go into one.
    let clean = clean.trim().chars().take(80).collect::<String>();
    let clean = clean.trim_end_matches([' ', '.']);
    // Nor a file or folder with the name of a device, whatever its ending: "AUX.mp4" may not unpack.
    let first = clean.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = first.strip_prefix("COM").or(first.strip_prefix("LPT")).is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n));
    if numbered || matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return format!("_{clean}");
    }
    if clean.is_empty() { "Camera".into() } else { clean.to_string() }
}

/// The names of the cameras as folders and files of the download: two cameras of one name get a number.
fn labels(cameras: &[(String, String)]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (_, name) in cameras {
        let base = clean(name);
        let mut label = base.clone();
        let mut n = 2;
        while out.iter().any(|l| l.eq_ignore_ascii_case(&label)) {
            label = format!("{base} ({n})");
            n += 1;
        }
        out.push(label);
    }
    out
}

impl Job {
    fn new(who: &str, order: &Order) -> Job {
        let name = match order.cameras.as_slice() {
            [(_, one)] => one.clone(),
            [(_, first), more @ ..] => format!("{first} and {} more", more.len()),
            [] => String::new(),
        };
        Job { id: Uuid::new_v4(), owner: who.to_string(), cameras: order.cameras.clone(), name, from: order.from, to: order.to, format: order.format, reason: order.reason.clone(), sound: if order.lapse.is_some() { Microphones::new() } else { order.sound.clone() }, lapse: order.lapse, xprotect: order.xprotect.as_ref().map(|x| x.options), created: Utc::now(), status: Mutex::new(Status::new(order.from)), token: Mutex::new(None), login: Mutex::new(order.xprotect.as_ref().and_then(|x| x.login.clone())), cancel: watch::channel(false).0, readers: AtomicUsize::new(0), fetched: Mutex::new(None), dropped: AtomicBool::new(false) }
    }

    fn running(&self) -> bool {
        self.status.lock().unwrap().state == "running"
    }

    /// What its files take on the disk: nothing when it failed, for then there are none.
    fn takes(&self) -> u64 {
        let status = self.status.lock().unwrap();
        if status.state == "failed" { 0 } else { status.bytes }
    }

    fn span(&self) -> String {
        format!("{} to {}", moment(self.from), moment(self.to))
    }

    /// The format as Activity and the note of the export say it, with what a time-lapse takes.
    fn said(&self) -> String {
        if let Some(options) = &self.xprotect {
            return format!("{}{}", self.format.said(), options.said(true));
        }
        match &self.lapse {
            Some(lapse) => format!("{}, {}", self.format.said(), lapse.said()),
            None => self.format.said(),
        }
    }

    /// The cameras' names, for Activity and the log.
    pub fn names(&self) -> String {
        self.cameras.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")
    }

    /// The cameras whose recordings are in the export: those asked for but the ones that were not
    /// exported (`Status::missed`, known once it is written).
    pub fn exported(&self) -> Vec<(String, String)> {
        let missed: Vec<usize> = self.status.lock().unwrap().missed.iter().map(|(i, _)| *i).collect();
        self.cameras.iter().enumerate().filter(|(i, _)| !missed.contains(i)).map(|(_, c)| c.clone()).collect()
    }

    /// The microphones whose sound is in its files, each with the name of its camera.
    pub fn microphones(&self) -> Vec<(String, String)> {
        let heard = self.status.lock().unwrap().heard.clone();
        heard.iter().filter_map(|i| self.cameras.get(*i)).filter_map(|(id, name)| Some((self.sound.get(id)?.as_ref().ok()?.clone(), name.clone()))).collect()
    }

    /// The name the download gets in the browser: the camera (or how many) and the span, of the cameras that are in it.
    pub fn file_name(&self) -> String {
        let cameras = Some(self.exported()).filter(|c| !c.is_empty()).unwrap_or_else(|| self.cameras.clone());
        let what = if cameras.len() == 1 { clean(&cameras[0].1) } else { format!("{} cameras", cameras.len()) };
        format!("{what} {} to {}.zip", local(self.from, "%Y-%m-%d %H.%M.%S"), local(self.to, "%H.%M.%S"))
    }

    pub fn json(&self) -> Value {
        let s = self.status.lock().unwrap().clone();
        // One run of Milestone's library writes all cameras: it says how far it is as a whole.
        let n = if self.format == Format::XProtect { 1.0 } else { self.cameras.len().max(1) as f64 };
        let within = ((s.at - self.from) as f64 / (self.to - self.from).max(1) as f64).clamp(0.0, 1.0);
        let done = if s.state == "done" { 1.0 } else { ((s.camera as f64 + within) / n).clamp(0.0, 1.0) };
        let cameras: Vec<Value> = self.cameras.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
        json!({ "id": self.id, "camera": self.cameras.first().map(|c| c.0.clone()), "cameras": cameras, "name": self.name, "from": self.from, "to": self.to, "format": self.format.word(), "lapse": self.lapse.map(|l| l.json()), "state": s.state, "text": s.text, "bytes": s.bytes, "pictures": s.pictures, "codec": s.codec, "sound": !s.heard.is_empty(), "files": s.files.len(), "progress": done, "created": self.created.timestamp_millis(), "ended": s.ended.map(|t| t.timestamp_millis()), "downloaded": self.fetched.lock().unwrap().map(|t| t.timestamp_millis()), "file": self.file_name() })
    }

    fn sidecar(&self) -> Value {
        let s = self.status.lock().unwrap().clone();
        let every = if let Format::Stills { every_ms } = self.format { Some(every_ms) } else { None };
        let cameras: Vec<Value> = self.cameras.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
        json!({ "id": self.id, "owner": self.owner, "cameras": cameras, "from": self.from, "to": self.to, "format": self.format.word(), "everyMs": every, "lapse": self.lapse, "reason": self.reason, "created": self.created, "text": s.text, "bytes": s.bytes, "pictures": s.pictures, "codec": s.codec, "ended": s.ended, "files": s.files, "missed": s.missed, "sound": self.sound, "heard": s.heard, "xprotect": self.xprotect })
    }

    /// A job of an earlier run of the service, from its note.
    fn kept(v: &Value) -> Option<Job> {
        let cameras: Vec<(String, String)> = v["cameras"].as_array()?.iter().map(|c| Some((c["id"].as_str()?.to_string(), c["name"].as_str()?.to_string()))).collect::<Option<_>>()?;
        let format = match v["format"].as_str()? {
            "jpeg" => Format::Stills { every_ms: v["everyMs"].as_i64()? },
            word => Format::parse(word, None).ok()?,
        };
        let files: Vec<Made> = serde_json::from_value(v["files"].clone()).ok()?;
        let order = Order { cameras, from: v["from"].as_i64()?, to: v["to"].as_i64()?, format, reason: v["reason"].as_str().map(str::to_string), sound: serde_json::from_value(v["sound"].clone()).unwrap_or_default(), lapse: serde_json::from_value(v["lapse"].clone()).unwrap_or_default(), xprotect: serde_json::from_value::<Option<xprotect::Options>>(v["xprotect"].clone()).unwrap_or_default().map(|options| XProtect { options, login: None }) };
        let mut job = Job::new(v["owner"].as_str()?, &order);
        job.id = serde_json::from_value(v["id"].clone()).ok()?;
        job.created = serde_json::from_value(v["created"].clone()).ok()?;
        let ended: DateTime<Utc> = serde_json::from_value(v["ended"].clone()).ok()?;
        // A note of an earlier build has no list of the cameras that were not exported.
        let missed: Vec<(usize, String)> = serde_json::from_value(v["missed"].clone()).unwrap_or_default();
        let heard: Vec<usize> = serde_json::from_value(v["heard"].clone()).unwrap_or_default();
        job.status = Mutex::new(Status { state: "done", text: v["text"].as_str().unwrap_or("").to_string(), bytes: v["bytes"].as_u64()?, at: order.to, pictures: v["pictures"].as_u64().unwrap_or(0), codec: v["codec"].as_str().unwrap_or("").to_string(), ended: Some(ended), camera: order.cameras.len().saturating_sub(1), files, missed, heard, notes: vec![], flaws: vec![] });
        let any = !job.status.lock().unwrap().files.is_empty();
        any.then_some(job)
    }

    /// `export.txt` of a ZIP: what was exported, by whom, and the SHA-256 of every file, in the
    /// form `sha256sum -c` reads. `player`: whether the ZIP has the Smart Client Player in it.
    pub fn note(&self, player: bool) -> String {
        let s = self.status.lock().unwrap().clone();
        let mut lines = vec![format!("Recordings exported with OpenXClient {}", env!("CARGO_PKG_VERSION")), String::new()];
        lines.push(format!("Cameras: {}", self.exported().iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ")));
        lines.push(format!("Span: {}", self.span()));
        let how = match self.format {
            Format::Stills { .. } => format!("{}, converted by the recording server", self.format.said()),
            Format::XProtect => format!("{} (Milestone's database), written by Milestone's library{}", self.format.said(), self.xprotect.unwrap_or_default().said(false)),
            _ => format!("{}, the cameras' own video ({}), not coded again", self.said(), if s.codec.is_empty() { "H.264 or H.265" } else { &s.codec }),
        };
        lines.push(format!("Format: {how}"));
        if let Some(options) = &self.xprotect {
            lines.push("Open it with XProtect Smart Client \u{2013} Player.".into());
            if player {
                lines.push("The Smart Client Player is in this download: start SmartClient-Player.exe.".into());
            } else if options.player {
                lines.push("The Smart Client Player is not in this download: OpenXClient found no XProtect Smart Client it could take it from.".into());
            }
        }
        let heard: Vec<&str> = s.heard.iter().filter_map(|i| self.cameras.get(*i)).map(|(_, n)| n.as_str()).collect();
        if !heard.is_empty() {
            lines.push(format!("Sound: of the microphones of {}", heard.join(", ")));
        }
        lines.push(format!("Exported by: {}", self.owner));
        lines.push(format!("Exported at: {}", moment(self.created.timestamp_millis())));
        if let Some(reason) = self.reason.as_deref().filter(|r| !r.trim().is_empty()) {
            lines.push(format!("Reason: {}", reason.trim()));
        }
        if !s.text.is_empty() {
            lines.push(format!("Note: {}", s.text));
        }
        lines.push(String::new());
        lines.push("SHA-256 of every file:".into());
        lines.extend(s.files.iter().map(|f| format!("{}  {}", f.sha256, f.name)));
        lines.push(String::new());
        lines.join("\r\n")
    }
}

/// The exports that run and those that wait for their download: a finished one is kept for
/// `Limits::after_download` after it was downloaded once, and for `Limits::keep` at most.
pub struct Exports {
    pub(crate) live: Arc<Live>,
    folder: PathBuf,
    pub limits: Limits,
    jobs: Mutex<HashMap<Uuid, Arc<Job>>>,
    /// Exports that are off the list and whose files could not be deleted yet: tried again with every tidy.
    left: Mutex<Vec<Uuid>>,
    /// Exports that were stopped while they wrote, with when: a write on a thread for blocking
    /// work is not stopped with them and may land later than `SETTLE`. Every tidy deletes what it
    /// left, for `WATCH_STOPPED`.
    stopped: Mutex<Vec<(Uuid, std::time::Instant)>>,
    /// The files of the Smart Client Player as they go into a download.
    player: xprotect::Player,
}

/// What became of an export when a download of it ended.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Fetched {
    /// Everything went out: the export stays for `Limits::after_download` from the first such download.
    Stays,
    /// The download stopped before the end: the export stays.
    Kept,
    /// Its owner had deleted the export meanwhile: it is gone.
    Dropped,
}

/// What a download is made of: bytes made for it (the parts of a ZIP around the files, `export.txt`), and files.
pub enum Source {
    Bytes(Bytes),
    File(PathBuf, u64),
}

/// The download of a finished export: what it is made of, how long it is, its type and name.
pub struct Package {
    pub sources: Vec<Source>,
    pub length: u64,
    pub kind: &'static str,
    pub name: String,
}

/// One download of a finished export on its way: the files are handed out piece by piece, and
/// when the download ends (the answer is dropped, however that came) it is written down what
/// became of it. **The export is deleted `Limits::after_download` after the first download that
/// took everything** (`due`); one that stopped half way leaves it as it was.
pub struct Reading {
    exports: Arc<Exports>,
    job: Arc<Job>,
    sources: VecDeque<Source>,
    file: Option<(tokio::fs::File, u64)>,
    length: u64,
    kind: &'static str,
    name: String,
    out: u64,
    who: String,
    rid: String,
}

impl Reading {
    pub fn length(&self) -> u64 {
        self.length
    }

    /// The type of the download and the name it gets in the browser.
    pub fn kind(&self) -> &'static str {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The next piece; nothing when all of it was handed out.
    pub async fn piece(&mut self) -> Option<std::io::Result<Bytes>> {
        use tokio::io::AsyncReadExt;
        loop {
            if let Some((file, left)) = self.file.as_mut() {
                if *left == 0 {
                    self.file = None;
                    continue;
                }
                let mut piece = vec![0u8; (*left).min(256 * 1024) as usize];
                return match file.read(&mut piece).await {
                    // A file that ends before its length: the download is not whole, and says so.
                    Ok(0) => Some(Err(std::io::ErrorKind::UnexpectedEof.into())),
                    Ok(n) => {
                        piece.truncate(n);
                        *left -= n as u64;
                        self.out += n as u64;
                        Some(Ok(Bytes::from(piece)))
                    }
                    Err(e) => Some(Err(e)),
                };
            }
            match self.sources.pop_front()? {
                Source::Bytes(bytes) if bytes.is_empty() => {}
                Source::Bytes(bytes) => {
                    self.out += bytes.len() as u64;
                    return Some(Ok(bytes));
                }
                Source::File(path, length) => match tokio::fs::File::open(&path).await {
                    Ok(file) => self.file = Some((file, length)),
                    Err(e) => return Some(Err(e)),
                },
            }
        }
    }

    /// The pieces as the body of an answer.
    pub fn pieces(self) -> impl futures::Stream<Item = std::io::Result<Bytes>> + Send {
        futures::stream::unfold(self, |mut reading| async move { reading.piece().await.map(|piece| (piece, reading)) })
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        // The file is closed before it is deleted.
        drop(self.file.take());
        let whole = self.out >= self.length;
        let detail = match self.exports.read_ended(&self.job, whole) {
            Fetched::Stays => format!("{}: {}; the export is deleted {} minutes after its first download", self.job.name, size_text(self.length), self.exports.limits.after_download.as_secs() / 60),
            Fetched::Dropped if whole => format!("{}: {}; the export was deleted by its owner meanwhile", self.job.name, size_text(self.length)),
            Fetched::Kept => format!("{}: the download stopped after {} of {}; the export is kept", self.job.name, size_text(self.out), size_text(self.length)),
            Fetched::Dropped => format!("{}: the download stopped after {} of {}; the export was deleted by its owner meanwhile", self.job.name, size_text(self.out), size_text(self.length)),
        };
        // The answer is dropped outside the request: its entry carries the id of the request all the same.
        let store = &self.exports.live.store;
        crate::log::with_now(std::mem::take(&mut self.rid), || store.audit(&self.who, "Export downloaded", &detail, whole));
    }
}

/// Why an export is not started: whether the state does not fit (else the request is wrong), and the sentence.
pub struct Refused {
    pub conflict: bool,
    pub sentence: String,
}

/// Why a camera of an export was not exported, or why the export ends.
pub(crate) enum Fault {
    /// This camera: the others of the export go on.
    Camera(String),
    /// The whole export fails (the disk of the service, a file that cannot be written).
    Export(String),
}

/// How a camera of an export ended: all of its span, or a limit of the export was reached (the sentence) and nothing more is exported.
type Ended = Result<Option<String>, Fault>;

/// How often a running export looks whether its owner's token was renewed.
pub(crate) const TOKEN_EVERY: Duration = Duration::from_secs(20);

/// A connection for recordings of one camera, with the token it was opened with.
struct Opened {
    client: Client,
    own: OwnToken,
    recorder: crate::recorders::Recorder,
}

/// What a read of the pictures of a camera asks for.
struct Wanted<'a> {
    camera: &'a str,
    picture: Picture,
    /// The time asked by `goto`: also the way back to it over a new connection.
    at: i64,
    /// Ask `next` instead, the group after the one before.
    next: bool,
    first: bool,
}

/// The recordings of a microphone, read beside those of its camera.
struct Ear {
    open: Opened,
    microphone: String,
    /// The time asked for next, and whether anything was asked for.
    at: i64,
    asked: bool,
    /// The time of the last packet taken.
    last: i64,
    ended: bool,
    /// Packets that belong to a later group of pictures.
    held: VecDeque<imageserver::Sound>,
    track: Option<Track>,
    /// Whether there were packets that do not fit the track.
    other: bool,
}

/// Sound is read and written in pieces of at most this long where no pictures were recorded: a
/// camera that records on motion beside a microphone that always does can have hours of it.
const SOUND_PIECE_MS: i64 = 60_000;

fn no_sound(job: &Job) -> String {
    format!("Its microphone has no recordings between {} and {}.", moment(job.from), moment(job.to))
}

/// The time limits of the role, kept by the recording server: nothing is exported with a hole nobody sees.
const LOCKED: &str = "Your role in Milestone does not allow you to play all of this time.";

impl Ear {
    /// Goes on at this time; what was recorded before it is not read.
    fn skip_to(&mut self, time: i64) {
        self.at = self.at.max(time);
        while self.held.front().is_some_and(|s| (s.timestamp_ms as i64) < time - 1000) {
            self.held.pop_front();
        }
    }
}

impl Opened {
    /// Hands a renewed token to the recording server, when there is one.
    async fn renew(&mut self) -> Result<(), String> {
        if std::time::Instant::now() >= self.own.due(TOKEN_EVERY) {
            if let Some(fresh) = self.own.renewed().await {
                self.client.update_token(&fresh).await?;
            }
        }
        Ok(())
    }
}

/// The SHA-256 (in hex) and the CRC-32 of a file, read back from the disk as it is.
pub(crate) async fn digest(path: &Path) -> std::io::Result<(String, u32, u64)> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut sha = ring::digest::Context::new(&ring::digest::SHA256);
    let mut crc = flate2::Crc::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
        crc.update(&buffer[..n]);
        size += n as u64;
    }
    Ok((hex(sha.finish().as_ref()), crc.sum(), size))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Exports {
    /// Reads what an earlier run of the service left in the folder: finished exports with their
    /// note stay until they are a day old, everything else (files that were being written) goes.
    pub fn new(live: Arc<Live>, folder: PathBuf) -> Arc<Exports> {
        let gb = live.store.setting("exportsMaxTotalGb").and_then(|v| v.trim().parse::<u64>().ok()).filter(|n| (1..=10_000).contains(n)).unwrap_or(20);
        Exports::with(live, folder, Limits { total_bytes: gb * 1024 * 1024 * 1024, ..Limits::default() })
    }

    pub(crate) fn with(live: Arc<Live>, folder: PathBuf, limits: Limits) -> Arc<Exports> {
        let mut jobs = HashMap::new();
        let _ = std::fs::create_dir_all(&folder);
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if !path.extension().is_some_and(|e| e == "json") {
                continue;
            }
            let kept = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|v| Job::kept(&v)).filter(|job| {
                // Every file is there, as large as it was made.
                job.status.lock().unwrap().files.iter().enumerate().all(|(n, f)| std::fs::metadata(folder.join(job.id.to_string()).join(n.to_string())).is_ok_and(|m| m.is_file() && m.len() == f.size))
            });
            match kept {
                Some(job) => drop(jobs.insert(job.id, Arc::new(job))),
                None => drop(std::fs::remove_file(&path)),
            }
        }
        // What belongs to no kept export goes: files and folders of exports that were being written or of an earlier build.
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let known = path.file_stem().and_then(|s| Uuid::parse_str(&s.to_string_lossy()).ok()).is_some_and(|id| jobs.contains_key(&id)) && path.extension().is_none_or(|e| e == "json");
            if !known {
                let _ = if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) };
            }
        }
        let exports = Arc::new(Exports { live, folder, limits, jobs: Mutex::new(jobs), left: Mutex::new(vec![]), stopped: Mutex::new(vec![]), player: Default::default() });
        // At the start, before anything else runs: deleted here and now.
        let still: Vec<Uuid> = exports.due(Utc::now()).into_iter().filter(|id| !exports.forget_files(*id)).collect();
        exports.left.lock().unwrap().extend(still);
        exports
    }

    fn path(&self, id: Uuid, extension: &str) -> PathBuf {
        self.folder.join(format!("{id}.{extension}"))
    }

    /// The folder of the files of a finished export.
    fn files_of(&self, id: Uuid) -> PathBuf {
        self.folder.join(id.to_string())
    }

    /// Starts an export for a user who may export the cameras.
    pub fn start(self: &Arc<Self>, who: &str, token: UserToken, order: Order) -> Result<Arc<Job>, Refused> {
        let wrong = |sentence: String| Refused { conflict: false, sentence };
        let busy = |sentence: String| Refused { conflict: true, sentence };
        let (from, to) = (order.from, order.to);
        if order.cameras.is_empty() {
            return Err(wrong("Choose at least one camera".into()));
        }
        if order.cameras.len() > self.limits.cameras {
            return Err(wrong(format!("One export holds at most {} cameras", self.limits.cameras)));
        }
        if to <= from {
            return Err(wrong("The end of the span must be after its begin".into()));
        }
        if to - from < 1000 {
            return Err(wrong("The span is shorter than a second".into()));
        }
        if order.lapse.is_some() {
            if matches!(order.format, Format::Stills { .. }) {
                return Err(wrong(STILLS_NO_LAPSE.into()));
            }
            if order.format == Format::XProtect {
                return Err(wrong(XPROTECT_NO_LAPSE.into()));
            }
            if to.saturating_sub(from) > lapse::SPAN_AT_MOST_MS {
                return Err(wrong("A time-lapse holds at most 31 days. Choose a shorter span.".into()));
            }
        } else if to - from > self.limits.span_ms {
            let most = if self.limits.span_ms % 3_600_000 == 0 && self.limits.span_ms > 3_600_000 { format!("{} hours", self.limits.span_ms / 3_600_000) } else { format!("{} minutes", self.limits.span_ms / 60_000) };
            return Err(wrong(format!("One export holds at most {most}. Choose a shorter span.")));
        }
        if from > Utc::now().timestamp_millis() {
            return Err(wrong("This span has not happened yet".into()));
        }
        let mut jobs = self.jobs.lock().unwrap();
        // One user cannot take all the places there are for writing.
        if jobs.values().filter(|j| j.owner.eq_ignore_ascii_case(who) && j.running()).count() >= self.limits.running_per_user {
            return Err(busy("An export of yours is being written already. Wait until it is done, or stop it.".into()));
        }
        if jobs.values().filter(|j| j.running()).count() >= self.limits.running {
            return Err(busy(format!("{} exports are being written already. Try again when one of them is done.", self.limits.running)));
        }
        if jobs.values().filter(|j| j.owner.eq_ignore_ascii_case(who)).count() >= self.limits.per_user {
            return Err(busy(format!("You have {} exports in the list. Delete one you no longer need.", self.limits.per_user)));
        }
        let taken: u64 = jobs.values().map(|j| j.takes()).sum();
        if taken >= self.limits.total_bytes {
            return Err(busy(format!("The exports of everyone together take {}, and {} is the most. Delete exports you no longer need, or wait until the old ones are deleted.", size_text(taken), size_text(self.limits.total_bytes))));
        }
        if free_space(&self.folder).is_some_and(|free| free < self.limits.free_bytes) {
            return Err(busy(format!("The disk of the service has less than {} free, so nothing is exported now.", size_text(self.limits.free_bytes))));
        }
        let job = Arc::new(Job::new(who, &order));
        *job.token.lock().unwrap() = Some(token);
        jobs.insert(job.id, job.clone());
        drop(jobs);
        let (exports, running) = (self.clone(), job.clone());
        crate::log::spawn(async move {
            exports.clone().run(running.clone()).await;
            // The login of its owner is not held longer than it is needed.
            *running.token.lock().unwrap() = None;
            *running.login.lock().unwrap() = None;
            let _ = tokio::task::spawn_blocking(move || exports.warm(&running)).await;
        });
        Ok(job)
    }

    /// How many exports there are and how many of them are being written, with the limits.
    pub fn figures(&self) -> Value {
        let jobs = self.jobs.lock().unwrap();
        serde_json::json!({ "kept": jobs.len(), "writing": jobs.values().filter(|j| j.running()).count(), "writingAtMost": self.limits.running, "perUserAtMost": self.limits.per_user, "bytes": jobs.values().map(|j| j.takes()).sum::<u64>(), "bytesAtMost": self.limits.total_bytes, "diskFree": free_space(&self.folder) })
    }

    /// The exports of a user, newest first.
    pub fn list(&self, who: &str) -> Vec<Value> {
        let mut own: Vec<Arc<Job>> = self.jobs.lock().unwrap().values().filter(|j| j.owner.eq_ignore_ascii_case(who)).cloned().collect();
        own.sort_by_key(|j| std::cmp::Reverse(j.created));
        own.iter().map(|j| j.json()).collect()
    }

    pub fn job(&self, who: &str, id: &str) -> Option<Arc<Job>> {
        let id = Uuid::parse_str(id).ok()?;
        self.jobs.lock().unwrap().get(&id).filter(|j| j.owner.eq_ignore_ascii_case(who)).cloned()
    }

    /// A finished export of this user, as its status says. Whether its files are all there is
    /// looked at once, by `package` (the disk is not asked here: this runs on every request).
    pub fn file(&self, who: &str, id: &str) -> Option<Arc<Job>> {
        let job = self.job(who, id)?;
        let status = job.status.lock().unwrap();
        (status.state == "done" && !status.files.is_empty()).then(|| job.clone())
    }

    /// The first video file of a finished export with its length and type, to be played: no download, so
    /// nothing is counted or written down. None for still images.
    pub fn video_file(&self, job: &Job) -> Option<(PathBuf, u64, &'static str)> {
        let kind = match job.format {
            Format::Mp4 => "video/mp4",
            Format::Mkv => "video/x-matroska",
            Format::Stills { .. } | Format::XProtect => return None,
        };
        let size = job.status.lock().unwrap().files.first()?.size;
        Some((self.files_of(job.id).join("0"), size, kind))
    }

    /// `package_now` away from the workers of the requests: it asks the disk about every file.
    pub async fn package(self: &Arc<Self>, job: &Arc<Job>) -> Option<Package> {
        let (exports, job) = (self.clone(), job.clone());
        tokio::task::spawn_blocking(move || exports.package_now(&job)).await.ok().flatten()
    }

    /// What the download of a finished export is made of: a ZIP of its files with `export.txt`
    /// first. None while it is not done or when a file is missing.
    fn package_now(&self, job: &Job) -> Option<Package> {
        let files = {
            let status = job.status.lock().unwrap();
            (status.state == "done").then(|| status.files.clone())?
        };
        let folder = self.files_of(job.id);
        let mut paths = vec![];
        for (n, f) in files.iter().enumerate() {
            let path = folder.join(n.to_string());
            std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() == f.size)?;
            paths.push(path);
        }
        if files.is_empty() {
            return None;
        }
        // The Player is taken from the Smart Client as it is now; without one the export is handed out all the same.
        let player = job.xprotect.filter(|x| x.player).and_then(|_| {
            let found = xprotect::smart_client(&self.live.store).ok_or_else(|| "no XProtect Smart Client was found".to_string());
            found.and_then(|client| self.player.files(&client)).map_err(|why| crate::warn!("export handed out without the Player id={} {}", job.id, crate::log::kv("said", &why))).ok()
        });
        let note = Bytes::from(job.note(player.is_some()));
        let mut crc = flate2::Crc::new();
        crc.update(&note);
        let mut entries = vec![crate::api::support::Stored { name: "export.txt".into(), size: note.len() as u64, crc: crc.sum() }];
        let mut bodies = vec![Source::Bytes(note)];
        for (f, path) in files.iter().zip(paths) {
            entries.push(crate::api::support::Stored { name: f.name.clone(), size: f.size, crc: f.crc });
            bodies.push(Source::File(path, f.size));
        }
        for added in player.iter().flat_map(|p| p.iter()) {
            entries.push(crate::api::support::Stored { name: added.name.clone(), size: added.size, crc: added.crc });
            bodies.push(match &added.source {
                xprotect::AddedSource::File(path) => Source::File(path.clone(), added.size),
                xprotect::AddedSource::Bytes(bytes) => Source::Bytes(bytes.clone()),
            });
        }
        let (heads, end) = crate::api::support::stored_layout(&entries, crate::api::support::dos_stamp(job.created.with_timezone(&chrono::Local).naive_local()));
        let mut sources: Vec<Source> = heads.into_iter().zip(bodies).flat_map(|(head, body)| [Source::Bytes(Bytes::from(head)), body]).collect();
        sources.push(Source::Bytes(Bytes::from(end)));
        let length = sources.iter().map(|s| match s { Source::Bytes(b) => b.len() as u64, Source::File(_, n) => *n }).sum();
        Some(Package { sources, length, kind: "application/zip", name: job.file_name() })
    }

    /// Opens a finished export for one download. `who` is the name for Activity. The reading
    /// counts from here until it is dropped: the files are not deleted under it.
    pub async fn read(self: &Arc<Self>, who: &str, job: &Arc<Job>) -> Option<Reading> {
        let package = self.package(job).await?;
        let jobs = self.jobs.lock().unwrap();
        // Deleted while it was looked at: there is nothing to hand out any more.
        jobs.get(&job.id).filter(|j| Arc::ptr_eq(j, job))?;
        job.readers.fetch_add(1, Ordering::SeqCst);
        Some(Reading { exports: self.clone(), job: job.clone(), sources: package.sources.into(), file: None, length: package.length, kind: package.kind, name: package.name, out: 0, who: who.to_string(), rid: crate::log::rid() })
    }

    /// A job that is in no list, for a test of what writes it.
    #[cfg(test)]
    pub(crate) fn planted(&self, who: &str, order: &Order) -> Job {
        Job::new(who, order)
    }

    /// A finished export of these files in the XProtect format, for a test of its download.
    #[cfg(test)]
    pub(crate) fn plant_xprotect(&self, who: &str, options: xprotect::Options, files: &[(&str, &[u8])]) -> Arc<Job> {
        let order = Order { cameras: vec![("cccccccc-0000-4000-8000-000000000001".into(), "Gate".into())], from: 10_000, to: 20_000, format: Format::XProtect, reason: None, lapse: None, sound: Default::default(), xprotect: Some(XProtect { options, login: None }) };
        let job = Job::new(who, &order);
        std::fs::create_dir_all(self.files_of(job.id)).unwrap();
        let made: Vec<Made> = files
            .iter()
            .enumerate()
            .map(|(n, (name, bytes))| {
                std::fs::write(self.files_of(job.id).join(n.to_string()), bytes).unwrap();
                let mut crc = flate2::Crc::new();
                crc.update(bytes);
                Made { name: name.to_string(), size: bytes.len() as u64, sha256: String::new(), crc: crc.sum() }
            })
            .collect();
        *job.status.lock().unwrap() = Status { state: "done", text: String::new(), bytes: made.iter().map(|f| f.size).sum(), at: 20_000, pictures: 0, codec: String::new(), ended: Some(Utc::now()), camera: 0, files: made, missed: vec![], heard: vec![], notes: vec![], flaws: vec![] };
        std::fs::write(self.path(job.id, "json"), job.sidecar().to_string()).unwrap();
        let job = Arc::new(job);
        self.jobs.lock().unwrap().insert(job.id, job.clone());
        job
    }

    /// A finished export of one video file with these bytes, for a test of its download.
    #[cfg(test)]
    pub(crate) fn plant(&self, who: &str, camera: &str, name: &str, bytes: &[u8]) -> Arc<Job> {
        self.plant_with_sound(who, camera, name, bytes, None)
    }

    /// The same, with the sound of a microphone in it.
    #[cfg(test)]
    pub(crate) fn plant_with_sound(&self, who: &str, camera: &str, name: &str, bytes: &[u8], microphone: Option<&str>) -> Arc<Job> {
        let order = Order { cameras: vec![(camera.into(), name.into())], from: 10_000, to: 20_000, format: Format::Mkv, reason: None, lapse: None, sound: microphone.iter().map(|id| (camera.to_string(), Ok(id.to_string()))).collect(), xprotect: None };
        let job = Job::new(who, &order);
        let mut crc = flate2::Crc::new();
        crc.update(bytes);
        let made = Made { name: format!("{name}.mkv"), size: bytes.len() as u64, sha256: String::new(), crc: crc.sum() };
        *job.status.lock().unwrap() = Status { state: "done", text: String::new(), bytes: bytes.len() as u64, at: 20_000, pictures: 1, codec: "H.264".into(), ended: Some(Utc::now()), camera: 0, files: vec![made], missed: vec![], heard: microphone.iter().map(|_| 0).collect(), notes: vec![], flaws: vec![] };
        std::fs::create_dir_all(self.files_of(job.id)).unwrap();
        std::fs::write(self.files_of(job.id).join("0"), bytes).unwrap();
        std::fs::write(self.path(job.id, "json"), job.sidecar().to_string()).unwrap();
        let job = Arc::new(job);
        self.jobs.lock().unwrap().insert(job.id, job.clone());
        job
    }

    /// A download ended. The first that took everything is written down with its time: the export
    /// goes `Limits::after_download` later (`due`). One its owner deleted while it was read goes,
    /// with its files, as soon as nobody reads it any more.
    fn read_ended(self: &Arc<Self>, job: &Arc<Job>, whole: bool) -> Fetched {
        let (dropped, goes) = {
            let _jobs = self.jobs.lock().unwrap();
            let dropped = job.dropped.load(Ordering::SeqCst);
            if whole && !dropped {
                job.fetched.lock().unwrap().get_or_insert_with(Utc::now);
            }
            let readers = job.readers.fetch_sub(1, Ordering::SeqCst) - 1;
            (dropped, dropped && readers == 0)
        };
        // Its owner deleted it: it goes with the last download, this one or one still on its way.
        if goes {
            self.forget_soon(job.id);
        }
        match (dropped, whole) {
            (true, _) => Fetched::Dropped,
            (false, true) => Fetched::Stays,
            (false, false) => Fetched::Kept,
        }
    }

    /// Takes an export out of the list: one that runs is stopped, and its files go in any case
    /// (after the downloads that are on their way). Answers the job, and whether it was still
    /// running. Whether it was is read while the list is held, as its end is written down
    /// (`ended`): so it is stopped here or it ended there, and Activity gets one entry for it.
    pub async fn remove(self: &Arc<Self>, who: &str, id: &str) -> Option<(Arc<Job>, bool)> {
        let id = Uuid::parse_str(id).ok()?;
        let (job, running, read) = {
            let mut jobs = self.jobs.lock().unwrap();
            let job = jobs.get(&id).filter(|j| j.owner.eq_ignore_ascii_case(who)).cloned()?;
            jobs.remove(&id);
            job.dropped.store(true, Ordering::SeqCst);
            let running = job.running();
            let read = job.readers.load(Ordering::SeqCst) > 0;
            (job, running, read)
        };
        // `send` would keep nothing when the job, just started, does not listen yet: it would be written to its end.
        job.cancel.send_replace(true);
        if !read {
            self.forget(vec![job.id], false).await;
        }
        Some((job, running))
    }

    /// Deletes the files of exports on a thread for blocking work (a folder of thousands of still
    /// images takes a while, and the disk is asked about every file), away from the workers of the
    /// requests. What could not be deleted is kept in `left` for the next tidy.
    async fn forget(self: &Arc<Self>, ids: Vec<Uuid>, say: bool) {
        if ids.is_empty() {
            return;
        }
        let (exports, asked) = (self.clone(), ids.clone());
        // A deletion that panicked deleted nothing that can be told: all are tried again.
        let still = tokio::task::spawn_blocking(move || asked.into_iter().filter(|id| !exports.forget_files(*id)).collect::<Vec<_>>()).await.unwrap_or(ids);
        let mut left = self.left.lock().unwrap();
        for id in still {
            if say {
                crate::warn!("export files not deleted, tried again later id={id}");
            }
            if !left.contains(&id) {
                left.push(id);
            }
        }
    }

    /// `forget` from where nothing can be waited for (a download that ends, in a `Drop`).
    fn forget_soon(self: &Arc<Self>, id: Uuid) {
        if tokio::runtime::Handle::try_current().is_ok() {
            let exports = self.clone();
            crate::log::spawn(async move { exports.forget(vec![id], true).await });
        } else if !self.forget_files(id) {
            self.left.lock().unwrap().push(id);
        }
    }

    /// Deletes the files of an export, and says whether none of them is left. It blocks: `forget` runs it.
    fn forget_files(&self, id: Uuid) -> bool {
        let (folder, part, note) = (self.files_of(id), self.path(id, "part"), self.path(id, "json"));
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(&part);
        let _ = std::fs::remove_file(&note);
        ![folder, part, note].iter().any(|p| p.exists())
    }

    /// Exports that ended longer ago than they are kept go, with their files, and those whose first
    /// whole download is `Limits::after_download` ago (a download on its way is finished first: the
    /// next tidy takes the export). They are looked at
    /// and taken out of the list while it is held, as `read` counts its readers: a download that
    /// begins then finds the export gone, never its files deleted under it.
    pub async fn tidy(self: &Arc<Self>, now: DateTime<Utc>) {
        let due = self.due(now);
        self.forget(due, false).await;
    }

    /// The exports that are due to go (`tidy`), taken out of the list, and those whose files are still left.
    fn due(&self, now: DateTime<Utc>) -> Vec<Uuid> {
        let keep = chrono::Duration::from_std(self.limits.keep).unwrap_or(chrono::Duration::hours(24));
        let old: Vec<Uuid> = {
            let mut jobs = self.jobs.lock().unwrap();
            let after = chrono::Duration::from_std(self.limits.after_download).unwrap_or(chrono::Duration::minutes(10));
            let over = |j: &Job| j.status.lock().unwrap().ended.is_some_and(|ended| now - ended >= keep) || j.fetched.lock().unwrap().is_some_and(|at| now - at >= after);
            let old: Vec<Uuid> = jobs.values().filter(|j| j.readers.load(Ordering::SeqCst) == 0 && over(j)).map(|j| j.id).collect();
            for id in &old {
                jobs.remove(id);
            }
            old
        };
        // What could not be deleted before (something else held a file open) is tried again with them,
        // and what stopped exports may have left since.
        let left = std::mem::take(&mut *self.left.lock().unwrap());
        let stopped: Vec<Uuid> = {
            let mut stopped = self.stopped.lock().unwrap();
            stopped.retain(|(_, at)| at.elapsed() < WATCH_STOPPED);
            stopped.iter().map(|(id, _)| *id).filter(|id| !left.contains(id)).collect()
        };
        old.into_iter().chain(left).chain(stopped).collect()
    }

    async fn run(self: Arc<Self>, job: Arc<Job>) {
        let part = self.path(job.id, "part");
        self.ended(&job, &part, self.write(&job, &part)).await;
    }

    /// Blocking. Reads the files of the Smart Client Player for a finished export that goes out with it: their checksums
    /// take the reading of some hundred megabytes, which the first download would otherwise wait for before it begins.
    fn warm(&self, job: &Job) {
        if job.xprotect.is_some_and(|x| x.player) && job.status.lock().unwrap().state == "done" {
            if let Some(client) = xprotect::smart_client(&self.live.store) {
                let _ = self.player.files(&client); // a download says what is wrong with the folder
            }
        }
    }

    /// Follows the work of a job to its end and writes down the one thing that came of it: the
    /// files, why there are none, or nothing when the job was stopped (who stopped it wrote that down).
    async fn ended(self: &Arc<Self>, job: &Arc<Job>, part: &Path, work: impl std::future::Future<Output = Result<String, String>> + Send) {
        let began = std::time::Instant::now();
        let mut cancel = job.cancel.subscribe();
        // A fault in the work must not leave the job running for ever, with its place for writing.
        let outcome = tokio::select! {
            outcome = futures::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(work)) => Some(outcome),
            _ = cancel.wait_for(|stop| *stop) => None,
        };
        let Some(outcome) = outcome else {
            // Stopped by `remove`, which deleted what was there. A write of the work that was on its
            // way on a thread for blocking work is not stopped with it and can still make or hold
            // `<id>.part`: deleted again once it has had its time, or kept in `left` for the tidy;
            // a write that lands later still is deleted by the tidies of the next minutes (`stopped`).
            tokio::time::sleep(SETTLE).await;
            self.forget(vec![job.id], false).await;
            self.stopped.lock().unwrap().push((job.id, std::time::Instant::now()));
            return;
        };
        let outcome = match outcome {
            Ok(Ok(note)) => tokio::fs::rename(part, self.files_of(job.id)).await.map(|()| note).map_err(|e| format!("The files could not be written: {e}")),
            Ok(Err(why)) => Err(why),
            Err(panic) => {
                let said = panic.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_default();
                crate::error!("export stopped unexpectedly id={} {} {}", job.id, crate::log::kv("cameras", &job.names()), crate::log::kv("said", &said));
                Err("The export stopped unexpectedly: the service ran into a fault.".to_string())
            }
        };
        if outcome.is_err() {
            let _ = tokio::fs::remove_dir_all(part).await;
        }
        // How it ended is set while the list is held, as `remove` reads it: a job that was taken
        // out of the list meanwhile was stopped, and that is what is written down of it.
        let listed = {
            let jobs = self.jobs.lock().unwrap();
            let listed = jobs.contains_key(&job.id);
            if listed {
                let mut status = job.status.lock().unwrap();
                match &outcome {
                    Ok(note) => (status.state, status.text, status.at, status.ended) = ("done", note.clone(), job.to, Some(Utc::now())),
                    Err(why) => (status.state, status.text, status.ended, status.files) = ("failed", why.clone(), Some(Utc::now()), vec![]),
                }
            }
            listed
        };
        if !listed {
            self.forget(vec![job.id], false).await;
            return;
        }
        let store = &self.live.store;
        let what = format!("{}: {}", job.names(), job.said());
        let with_sound = if job.status.lock().unwrap().heard.is_empty() { "" } else { " with sound" };
        match outcome {
            Ok(_) => {
                let (bytes, pictures, files, missed, flaws, sha) = {
                    let status = job.status.lock().unwrap();
                    // The export goes with its download, the entry stays: a video file is found by its checksum later.
                    // Without the names of the files: the server report anonymises a camera's name, not the form `clean` gives it.
                    // Not for still images, of which there are up to 10,000.
                    // Nor for the XProtect format, whose database has thousands.
                    let sha = if matches!(job.format, Format::Stills { .. } | Format::XProtect) { String::new() } else { format!("; SHA-256: {}", status.files.iter().map(|f| f.sha256.as_str()).collect::<Vec<_>>().join(", ")) };
                    (status.bytes, status.pictures, status.files.len(), status.missed.clone(), status.flaws.join(" "), sha)
                };
                // The cameras that were exported, and those that were not, with why.
                let exported = job.cameras.iter().enumerate().filter(|(i, _)| !missed.iter().any(|(m, _)| m == i)).map(|(_, (_, n))| n.as_str()).collect::<Vec<_>>().join(", ");
                let not = missed.iter().filter_map(|(i, why)| job.cameras.get(*i).map(|(_, n)| format!("{n} ({})", why.trim().trim_end_matches('.')))).collect::<Vec<_>>();
                let not = if not.is_empty() { String::new() } else { format!("; not exported: {}", not.join(", ")) };
                // The note of `export.txt` says it too, and goes with the download.
                let note = if flaws.is_empty() { String::new() } else { format!("; note: {}", flaws.trim_end_matches('.')) };
                let _ = tokio::fs::write(self.path(job.id, "json"), job.sidecar().to_string()).await;
                let seconds = began.elapsed().as_secs_f64().max(0.001);
                crate::info!("export written id={} {} {} format={} {} bytes={bytes} files={files} s={:.1} pictures={pictures}", job.id, crate::log::kv("user", &job.owner), crate::log::kv("cameras", &job.names()), job.format.word(), crate::log::kv("span", &job.span()), seconds);
                store.audit(&job.owner, "Export created", &format!("{exported}: {}{with_sound}, recordings from {}, {}{not}{note}{sha}{}", job.said(), job.span(), size_text(bytes), crate::api::reasons::because(job.reason.as_deref().unwrap_or("").trim())), true);
            }
            Err(why) => {
                crate::warn!("export not written id={} {} {} format={} {} {}", job.id, crate::log::kv("user", &job.owner), crate::log::kv("cameras", &job.names()), job.format.word(), crate::log::kv("span", &job.span()), crate::log::kv("said", &why));
                store.audit(&job.owner, "Export failed", &format!("{what}, recordings from {}: {}{}", job.span(), why.trim_end_matches('.'), crate::api::reasons::because(job.reason.as_deref().unwrap_or("").trim())), false);
            }
        }
        // Deleted while its note was being written: nothing of it stays.
        let gone = !self.jobs.lock().unwrap().contains_key(&job.id);
        if gone {
            self.forget(vec![job.id], false).await;
        }
    }

    /// Said when what the library writes does not fit: nothing of a database is of use in part.
    pub(crate) fn full(&self) -> String {
        format!("Nothing was exported: the exports of everyone together hold at most {}.", size_text(self.limits.total_bytes))
    }

    /// Books what the files of a job take now, unless the exports of everyone together would
    /// then take more than they may. Looked up and booked in one go, so two jobs that write at
    /// once cannot both take the last of the room.
    pub(crate) fn book(&self, job: &Job, bytes: u64) -> bool {
        let jobs = self.jobs.lock().unwrap();
        let others: u64 = jobs.values().filter(|j| j.id != job.id).map(|j| j.takes()).sum();
        let fits = others.saturating_add(bytes) <= self.limits.total_bytes;
        if fits {
            job.status.lock().unwrap().bytes = bytes;
        }
        fits
    }

    /// Reads the span of every camera and writes the files. Answers what is to be said about
    /// files that are complete (nothing, as a rule), or why there are none. With one camera what
    /// keeps it from being exported ends the export; with more, the others go on and it is said.
    async fn write(&self, job: &Job, dir: &Path) -> Result<String, String> {
        if job.format == Format::XProtect {
            return xprotect::write(self, job, dir).await;
        }
        tokio::fs::create_dir_all(dir).await.map_err(|e| format!("The files could not be made: {e}"))?;
        let single = job.cameras.len() == 1;
        let names = labels(&job.cameras);
        let mut said: Vec<String> = vec![];
        let mut stopped: Option<String> = None;
        let mut missed: Vec<(usize, String)> = vec![];
        // The moments of a time-lapse, once for all cameras: their films stay in step.
        let sampled = match &job.lapse {
            Some(timelapse) => Some(self.moments(job, timelapse).await?),
            None => None,
        };
        for (index, ((camera, name), label)) in job.cameras.iter().zip(&names).enumerate() {
            let before = {
                let mut status = job.status.lock().unwrap();
                (status.camera, status.at) = (index, job.from);
                status.before()
            };
            let had = before.files;
            let ended = match (job.format, &sampled) {
                (Format::Stills { every_ms }, _) => self.stills(job, camera, label, every_ms, dir).await,
                (_, Some(moments)) => match moments.unread.get(index).and_then(Option::as_ref) {
                    Some(why) => Err(Fault::Camera(why.clone())),
                    None => self.film(job, camera, label, moments, dir).await,
                },
                _ => self.video(job, index, label, dir).await,
            };
            match ended {
                Ok(None) => {}
                Ok(Some(why)) => {
                    stopped = Some(if single { why.clone() } else { format!("{why} (with {name})") });
                    // It has nothing when its first pictures did not fit; the cameras after it are not read at all.
                    let mut status = job.status.lock().unwrap();
                    if status.files.len() == had {
                        status.back_to(&before);
                        missed.push((index, why.clone()));
                    } else {
                        status.flaws.extend(stopped.clone());
                    }
                    drop(status);
                    missed.extend((index + 1..job.cameras.len()).map(|i| (i, "the export stopped before it".to_string())));
                    break;
                }
                Err(Fault::Export(why)) => return Err(why),
                Err(Fault::Camera(why)) if single => return Err(why),
                Err(Fault::Camera(why)) => {
                    // What it had written goes: a camera is exported as far as it was asked, or not at all.
                    let written = {
                        let mut status = job.status.lock().unwrap();
                        let written = status.files.len();
                        status.back_to(&before);
                        written
                    };
                    // With the file that was being written when it failed, which is not in the list.
                    for n in had..=written {
                        let _ = tokio::fs::remove_file(dir.join(n.to_string())).await;
                    }
                    said.push(format!("{name}: {why}"));
                    missed.push((index, why));
                }
            }
        }
        job.status.lock().unwrap().missed = missed;
        let made = job.status.lock().unwrap().files.len();
        if made == 0 {
            return Err(match (stopped, said.is_empty()) {
                (Some(why), true) => format!("Nothing was exported: {why}"),
                (Some(why), false) => format!("Nothing was exported: {why} {}", said.join(" ")),
                (None, _) => format!("Nothing was exported. {}", said.join(" ")),
            });
        }
        let notes = job.status.lock().unwrap().notes.clone();
        Ok(stopped.into_iter().chain(said).chain(notes).collect::<Vec<_>>().join(" "))
    }

    /// Where the cameras of a time-lapse were recorded, and the moments it shows of that.
    async fn moments(&self, job: &Job, timelapse: &Timelapse) -> Result<Moments, String> {
        let ask = job.token.lock().unwrap().clone().ok_or("The export has ended.")?;
        let read = lapse::read(&self.live, &ask, job.cameras.iter().map(|c| c.0.clone()).collect(), job.from, job.to).await;
        let segments = lapse::segments(read.iter().filter_map(|r| r.as_ref().ok()).flatten());
        let (times, cut) = lapse::times(&segments, job.from, job.to, &timelapse.sampling, &chrono::Local);
        if cut {
            return Err(lapse::TOO_MANY.into());
        }
        Ok(Moments { timelapse: *timelapse, times, grain: lapse::grain_ms(job.from, job.to), unread: read.into_iter().map(Result::err).collect() })
    }

    /// The time-lapse of one camera: `goto` every moment, the key frame of the group answered
    /// goes into the file as the next picture. A moment without a new one (a gap of this camera,
    /// or the group that was taken before) makes the picture before last longer; moments before
    /// the first picture show that one, so the files of all cameras are equally long.
    async fn film(&self, job: &Job, camera: &str, label: &str, moments: &Moments, dir: &Path) -> Ended {
        let mut open = self.open(job, camera, Picture::Raw).await.map_err(Fault::Camera)?;
        let nothing = || format!("This camera has no recordings between {} and {}.", moment(job.from), moment(job.to));
        let title = format!("{} {}", label, job.span());
        let (base, first_file) = {
            let status = job.status.lock().unwrap();
            (status.pictures, status.files.len())
        };
        let mut film = Film { mux: job.format.mux(&title), title, label, dir, step: moments.timelapse.step_ms(), writing: None, last: None, parts: 0, earlier: 0, base, zero: 0, looked: std::time::Instant::now(), reel: vec![], reeled: 0 };
        let events = matches!(moments.timelapse.sampling.mode, lapse::Mode::Events { .. });
        let every = moments.timelapse.sampling.every_ms;
        // The picture that waits to be written until it is known how long it lasts.
        let mut pending: Option<Still> = None;
        let mut full: Option<String> = None;
        // The time of the last picture taken, and how far an event's recordings begin after its first moment.
        let (mut taken, mut shift, mut before) = (None::<i64>, 0i64, None::<i64>);
        let total = moments.times.len();
        for (i, &time) in moments.times.iter().enumerate() {
            // A mark of the timeline begins before the recording does: the moments of an event follow its first picture.
            let new_event = before.is_none_or(|b| time - b != every);
            before = Some(time);
            if new_event {
                shift = 0;
            }
            let mut asked = if events { time.saturating_add(shift).min(job.to) } else { time };
            let mut answer = self.ask(job, &mut open, camera, asked, i == 0, nothing()).await?;
            let next = answer.next as i64;
            if covers(&answer) < asked - 2000 && next > asked && next - asked <= moments.grain && next <= job.to {
                if events && new_event {
                    shift = next - time;
                }
                asked = next;
                answer = self.ask(job, &mut open, camera, asked, false, nothing()).await?;
            }
            let covered = covers(&answer);
            if let Some((codec, shots, at)) = key_frame(answer)? {
                if new_picture(job, asked, moments.grain, covered, at, taken) {
                    taken = Some(at);
                    if let Some(still) = pending.replace(Still { codec, shots, at, slot: i }) {
                        full = self.picture(job, &mut film, still, i, false).await?;
                    }
                }
            }
            let mut status = job.status.lock().unwrap();
            status.at = job.from + ((job.to - job.from) as f64 * (i + 1) as f64 / total as f64) as i64;
            drop(status);
            if full.is_some() {
                break;
            }
        }
        if let (Some(still), None) = (pending, &full) {
            full = self.picture(job, &mut film, still, total, true).await?;
        } else if full.is_none() {
            full = self.reel(job, &mut film).await?;
        }
        self.end_part(job, &mut film, false).await?;
        match (job.status.lock().unwrap().files.len() - first_file, full) {
            (0, None) => Err(Fault::Camera(nothing())),
            (0, Some(why)) => Ok(Some(format!("{why}, and the first pictures of this span do not fit."))),
            (_, None) => Ok(None),
            (_, Some(why)) => Ok(Some(format!("The export stopped: {why}. It has the pictures up to {}.", film.last.map(moment).unwrap_or_default()))),
        }
    }

    /// `goto` a time, with what keeps a picture of it out of an export.
    async fn ask(&self, job: &Job, open: &mut Opened, camera: &str, at: i64, first: bool, nothing: String) -> Result<imageserver::Group, Fault> {
        let answer = self.fetch(job, open, Wanted { camera, picture: Picture::Raw, at, next: false, first }, nothing).await.map_err(Fault::Camera)?;
        if answer.mask.as_deref().is_some_and(|m| crate::privacy::from_header(m) != Ok(None)) {
            return Err(Fault::Camera(MASKED.into()));
        }
        if answer.locked && answer.current as i64 <= job.to && answer.current as i64 >= job.from {
            return Err(Fault::Camera(LOCKED.into()));
        }
        Ok(answer)
    }

    /// Takes one picture of a time-lapse, shown from its moment to the moment `until`, and writes
    /// those taken when they are a reel (or at the `end`). Answers why no more fits, when it does not.
    async fn picture(&self, job: &Job, film: &mut Film<'_>, still: Still, until: usize, end: bool) -> Result<Option<String>, Fault> {
        if film.reel.first().is_some_and(|(first, _)| first.codec != still.codec) {
            if let Some(why) = self.reel(job, film).await? {
                return Ok(Some(why));
            }
        }
        film.reeled += still.shots.iter().map(|shot| shot.2.len()).sum::<usize>();
        film.reel.push((still, until));
        if end || film.reel.len() >= REEL_PICTURES || film.reeled >= REEL_BYTES {
            return self.reel(job, film).await;
        }
        Ok(None)
    }

    /// Writes the pictures taken since the last time as one fragment: a browser asks for every
    /// fragment of a file by itself before it plays, so a fragment a picture keeps it waiting.
    async fn reel(&self, job: &Job, film: &mut Film<'_>) -> Result<Option<String>, Fault> {
        let reel = std::mem::take(&mut film.reel);
        let held = std::mem::take(&mut film.reeled);
        // Near the end of a file the pictures go in one by one: each that still fits stays in this part.
        if reel.len() > 1 && film.mux.takes().saturating_add((held + reel.len() * 1024) as u64) > self.limits.bytes {
            for one in reel {
                film.reel = vec![one];
                if let Some(why) = Box::pin(self.reel(job, film)).await? {
                    return Ok(Some(why));
                }
            }
            return Ok(None);
        }
        let (Some((first, _)), Some((last, until))) = (reel.first(), reel.last()) else { return Ok(None) };
        self.disk_low(&mut film.looked)?;
        let (codec, last_at, until) = (first.codec, last.at, *until);
        // The first picture of a camera stands for the moments before it too.
        let begins = film.last.is_none();
        if begins {
            film.zero = first.at;
        }
        // The times of the film, one step a moment from the first picture's own time.
        let (zero, step) = (film.zero, film.step);
        let time = |slot: usize| zero.saturating_add(slot as i64 * step);
        let mut shots: Vec<Shot> = vec![];
        let mut start = time(0);
        for (n, (still, _)) in reel.into_iter().enumerate() {
            start = time(if begins && n == 0 { 0 } else { still.slot });
            shots.extend(still.shots.into_iter().map(|(_, key, data)| (start, key, data)));
        }
        let end = time(until);
        let mut mark = film.mux.mark();
        film.mux.paced(film.step);
        let mut bytes = film.mux.group(codec, &shots, Some(end)).map_err(Fault::Camera)?;
        if film.mux.takes() > self.limits.bytes && mark.started() {
            film.mux.rewind(mark);
            self.end_part(job, film, true).await?;
            film.mux = film.mux.follow(&film.title);
            mark = film.mux.mark();
            film.mux.paced(film.step);
            bytes = film.mux.group(codec, &shots, Some(end)).map_err(Fault::Camera)?;
        }
        if film.mux.takes() > self.limits.bytes {
            film.mux.rewind(mark);
            return Ok(Some(format!("a picture is larger than a file may be ({})", size_text(self.limits.bytes))));
        }
        let made = job.status.lock().unwrap().made();
        if !self.book(job, made + film.mux.takes()) {
            film.mux.rewind(mark);
            return Ok(Some(format!("the exports of everyone together hold at most {}", size_text(self.limits.total_bytes))));
        }
        if bytes.is_empty() {
            return Ok(None);
        }
        // A Matroska file ends one step after its last picture: that step is how long it is shown.
        film.mux.paced(end - start);
        if film.writing.is_none() {
            let n = job.status.lock().unwrap().files.len();
            let file = tokio::fs::File::create(film.dir.join(n.to_string())).await.map_err(|e| Fault::Export(format!("The file could not be made: {e}")))?;
            film.writing = Some((n, file));
        }
        if let Some((_, file)) = film.writing.as_mut() {
            file.write_all(&bytes).await.map_err(|e| Fault::Export(format!("The file could not be written: {e}")))?;
        }
        film.last = Some(last_at);
        let mut status = job.status.lock().unwrap();
        status.pictures = film.base + film.earlier + film.mux.pictures();
        let codec = codec.name();
        if !status.codec.split(", ").any(|c| c == codec) {
            status.codec = if status.codec.is_empty() { codec } else { format!("{}, {codec}", status.codec) };
        }
        Ok(None)
    }

    /// Ends the file of a time-lapse that is being written. `more` follows when the next picture
    /// found no room in it: a file that is not the only one of its camera is a part.
    async fn end_part(&self, job: &Job, film: &mut Film<'_>, more: bool) -> Result<(), Fault> {
        let Some((n, file)) = film.writing.take() else { return Ok(()) };
        film.parts += 1;
        let stem = if film.parts == 1 && !more { film.label.to_string() } else { format!("{} part {}", film.label, film.parts) };
        self.close(job, &mut film.mux, file, &film.dir.join(n.to_string()), format!("{stem}.{}", job.format.extension())).await?;
        film.earlier += film.mux.pictures();
        Ok(())
    }

    /// Opens a connection for recordings of a camera.
    async fn open(&self, job: &Job, camera: &str, picture: Picture) -> Result<Opened, String> {
        let live = &self.live;
        // Without the capability `privacymask` a recording server says nothing of a mask and sends
        // a picture of a lock in its place ([M] 2026 R2), so Config REST is asked first.
        match live.stored_mask(camera).await {
            Ok(None) => {}
            Ok(Some(_)) => return Err(MASKED.into()),
            Err(why) => return Err(why),
        }
        let place = live.place(camera).await.map_err(|(_, text)| text)?;
        self.connect(job, place.recorder, "camera", |io| Client::export(io, camera, picture)).await
    }

    /// A connection to a recording server for what was recorded of a device, with the login of the export's owner.
    async fn connect(&self, job: &Job, r: crate::recorders::Recorder, what: &str, client: impl FnOnce(Box<dyn imageserver::Io>) -> Client) -> Result<Opened, String> {
        let live = &self.live;
        let ask = job.token.lock().unwrap().clone().ok_or("The export has ended.")?;
        let own = OwnToken::get(&ask).await?;
        let (addresses, _) = live.recorders.addresses(&r).await?;
        match crate::recorders::open_recordings(&r, &addresses, live.recorders.trust(), live.pace.dial, &own, what, client).await {
            Ok(client) => Ok(Opened { client, own, recorder: r }),
            Err(NotOpened::Unreached(text) | NotOpened::Refused(text) | NotOpened::Silent(text)) => Err(text),
            Err(NotOpened::Closed) => Err(format!("The recording server has no recordings of this {what}: the {what} is disabled, or it closed the connection.")),
        }
    }

    /// One read of the pictures of a camera. A connection that broke is opened again, as the object search does
    /// (`Tries`), and asked by `goto`: a new one has no place for `next`.
    async fn fetch(&self, job: &Job, open: &mut Opened, wanted: Wanted<'_>, nothing: String) -> Result<imageserver::Group, String> {
        let Wanted { camera, picture, at, next, first } = wanted;
        let (mut tries, mut broken) = (Tries::default(), false);
        loop {
            let got: Result<imageserver::Group, String> = async {
                if broken {
                    *open = self.open(job, camera, picture).await?;
                } else {
                    open.renew().await?;
                }
                let request = if next && !broken { open.client.following().await? } else { open.client.goto(at.max(0) as u64).await? };
                self.answer(open, request, first, camera, job.from, nothing.clone()).await
            }
            .await;
            match got {
                Ok(answer) => return Ok(answer),
                Err(why) => {
                    // No recordings is an answer, not a break.
                    if why == nothing || !tries.again(false).await {
                        return Err(why);
                    }
                    broken = true;
                }
            }
        }
    }

    /// The answer to a request, or why there is none. The first request of a camera that gets
    /// no answer is told apart: a recording server says nothing at all for a camera without
    /// recordings, and nothing when it is too busy, and its list of recordings tells the two apart.
    async fn answer(&self, open: &mut Opened, request: u32, first: bool, camera: &str, from: i64, nothing: String) -> Result<imageserver::Group, String> {
        // The limit is the silence allowed (`Client::group`): a long group that is still coming is waited for.
        match open.client.group(request, self.limits.answer).await {
            Ok(Some(answer)) => Ok(answer),
            Err(why) => Err(why),
            Ok(None) if first => {
                let listed = tokio::time::timeout(self.limits.answer, self.live.recorders.sequences_around(&open.recorder, open.own.ask(), camera, from, 1, 1)).await.ok().and_then(Result::ok);
                Err(silence(&open.recorder.name, self.limits.answer, listed.as_deref(), nothing))
            }
            Ok(None) => Err(format!("{} stopped answering in the middle of the export.", open.recorder.name)),
        }
    }

    /// Whether the disk of the exports has too little room left, looked at once a second.
    pub(crate) fn disk_low(&self, looked: &mut std::time::Instant) -> Result<(), Fault> {
        if looked.elapsed() >= Duration::from_secs(1) {
            *looked = std::time::Instant::now();
            if free_space(&self.folder).is_some_and(|free| free < self.limits.free_bytes) {
                return Err(Fault::Export(format!("The export was stopped: the disk of the service has less than {} free.", size_text(self.limits.free_bytes))));
            }
        }
        Ok(())
    }

    /// A file of the export is complete: read back for its checksums and put in the list.
    async fn made(&self, job: &Job, path: &Path, name: String) -> Result<(), Fault> {
        let (sha256, crc, size) = digest(path).await.map_err(|e| Fault::Export(format!("The file could not be read back: {e}")))?;
        let mut status = job.status.lock().unwrap();
        status.files.push(Made { name, size, sha256, crc });
        status.bytes = status.made();
        Ok(())
    }

    /// Ends the video file that is being written: its end, what is filled in further up, and its checksums.
    async fn close(&self, job: &Job, mux: &mut Mux, file: tokio::fs::File, path: &Path, name: String) -> Result<(), Fault> {
        let io = |e: std::io::Error| Fault::Export(format!("The file could not be written: {e}"));
        let mut file = file;
        if let Some((tail, patches)) = mux.finish() {
            file.write_all(&tail).await.map_err(io)?;
            for (at, bytes) in patches {
                file.seek(std::io::SeekFrom::Start(at)).await.map_err(io)?;
                file.write_all(&bytes).await.map_err(io)?;
            }
        }
        file.flush().await.map_err(io)?;
        file.sync_all().await.map_err(io)?;
        drop(file);
        self.made(job, path, name).await
    }

    /// The video of one camera: one file, or more when it passes the size of a file.
    async fn video(&self, job: &Job, index: usize, label: &str, dir: &Path) -> Ended {
        let (camera, name) = job.cameras.get(index).ok_or_else(|| Fault::Export("The export has ended.".into()))?;
        let missing = |why: &str| job.status.lock().unwrap().notes.push(format!("{name} has no sound: {why}"));
        let mut open = self.open(job, camera, Picture::Raw).await.map_err(Fault::Camera)?;
        let nothing = || format!("This camera has no recordings between {} and {}.", moment(job.from), moment(job.to));
        let title = format!("{name} {}", job.span());
        let extension = job.format.extension();
        let first_file = job.status.lock().unwrap().files.len();
        let mut mux = job.format.mux(&title);
        // The sound beside the pictures. What keeps it out is said, and the video is exported without it.
        let mut ear = match job.sound.get(camera) {
            None => None,
            Some(Err(why)) => {
                missing(why);
                None
            }
            Some(Ok(microphone)) => match self.listen(job, microphone).await {
                Ok((ear, track)) => {
                    *mux.sound() = Some(track);
                    Some(ear)
                }
                Err(why) => {
                    missing(&why);
                    None
                }
            },
        };
        let (mut sounding, mut other) = (false, false);
        // The file being written: its place among the files of the export, and the file.
        let mut writing: Option<(usize, tokio::fs::File)> = None;
        // Where the next read begins: `goto` the span's begin, then `next` from the group that is at `at`.
        let (mut at, mut next_group) = (job.from, false);
        let mut before: Option<u64> = None;
        // Why the export ends before the span does, when it does.
        let mut full: Option<String> = None;
        let mut looked = std::time::Instant::now();
        let mut codecs: Vec<String> = vec![];
        // The pictures of the export before this camera, and of the parts of this camera that are complete.
        let (base, mut earlier) = (job.status.lock().unwrap().pictures, 0u64);
        loop {
            let wanted = Wanted { camera, picture: Picture::Raw, at, next: next_group, first: before.is_none() };
            let answer = self.fetch(job, &mut open, wanted, nothing()).await.map_err(Fault::Camera)?;
            if answer.mask.as_deref().is_some_and(|m| crate::privacy::from_header(m) != Ok(None)) {
                return Err(Fault::Camera(MASKED.into()));
            }
            if answer.locked && answer.current as i64 <= job.to && answer.current as i64 >= job.from {
                return Err(Fault::Camera(LOCKED.into()));
            }
            // The same group again, or one before: the recordings end here.
            if before.is_some_and(|b| answer.current <= b) {
                break;
            }
            before = Some(answer.current);
            (at, next_group) = (answer.next as i64, true);
            let follows = answer.next > answer.current;
            let mut codec = None;
            let mut shots: Vec<Shot> = vec![];
            for picture in answer.pictures {
                match picture {
                    Event::Frame { codec: c @ (Codec::H264 | Codec::H265 | Codec::Av1), key, timestamp_ms, data } => {
                        codec = Some(c);
                        shots.push((timestamp_ms as i64, key, data));
                    }
                    Event::Frame { codec: c, .. } => return Err(Fault::Camera(format!("This camera records {}. Only H.264, H.265 and AV1 are exported as video: export it as still images.", c.name()))),
                    Event::Jpeg { .. } => return Err(Fault::Camera("This camera records JPEG pictures. Export it as still images.".into())),
                    _ => {}
                }
            }
            if answer.current as i64 > job.to {
                break;
            }
            // `goto` answers the last group before the time when nothing was recorded at it.
            let whole_before = shots.last().is_none_or(|last| last.0 < job.from);
            let cut = shots.iter().position(|s| s.0 > job.to);
            if let Some(at) = cut {
                shots.truncate(at);
            }
            // Where the next group begins, when it belongs to the span.
            let next = (follows && (answer.next as i64) <= job.to).then_some(answer.next as i64);
            if let (Some(codec), false) = (codec, whole_before || shots.is_empty()) {
                self.disk_low(&mut looked)?;
                // What was heard before the first picture is not in the file, and is not read.
                if let Some(listening) = ear.as_mut().filter(|_| !mux.started()) {
                    listening.skip_to(shots[0].0);
                }
                // Where the sound of this group ends, and how far it is read with the group itself.
                let end = next.unwrap_or(job.to + 1);
                let mut until = end.min(shots.last().map_or(end, |s| s.0.saturating_add(SOUND_PIECE_MS)));
                let rest = |until: i64| (until < end).then_some(until);
                // A group that would not fit is not begun: the file ends before it, whole. The
                // muxer is marked first and taken back when the group is not written after all.
                let sounds = match ear.as_mut() {
                    Some(listening) => match self.heard_until(job, listening, until).await {
                        Ok(sounds) => sounds,
                        Err(why) => {
                            let from = moment(shots.first().map_or(job.from, |s| s.0));
                            job.status.lock().unwrap().notes.push(format!("{name} has no sound from {from} on: {why}"));
                            other |= ear.take().is_some_and(|e| e.other);
                            vec![]
                        }
                    },
                    None => vec![],
                };
                let mut mark = mux.mark();
                mux.hear(&sounds, rest(until));
                let mut bytes = mux.group(codec, &shots, next).map_err(Fault::Camera)?;
                if mux.takes() > self.limits.bytes && mark.started() {
                    // The file is as large as a file may be: it ends here, and the next part begins with this group.
                    mux.rewind(mark);
                    if let Some((n, file)) = writing.take() {
                        let part = n - first_file + 1;
                        self.close(job, &mut mux, file, &dir.join(n.to_string()), format!("{label} part {part}.{extension}")).await?;
                    }
                    earlier += mux.pictures();
                    sounding |= mux.sounding();
                    mux = mux.follow(&title);
                    mark = mux.mark();
                    mux.hear(&sounds, rest(until));
                    bytes = mux.group(codec, &shots, next).map_err(Fault::Camera)?;
                }
                if mux.takes() > self.limits.bytes {
                    mux.rewind(mark);
                    full = Some(format!("a group of pictures is larger than a file may be ({})", size_text(self.limits.bytes)));
                    break;
                }
                let made = job.status.lock().unwrap().made();
                if !self.book(job, made + mux.takes()) {
                    mux.rewind(mark);
                    full = Some(format!("the exports of everyone together hold at most {}", size_text(self.limits.total_bytes)));
                    break;
                }
                if writing.is_none() && !bytes.is_empty() {
                    let n = job.status.lock().unwrap().files.len();
                    let file = tokio::fs::File::create(dir.join(n.to_string())).await.map_err(|e| Fault::Export(format!("The file could not be made: {e}")))?;
                    writing = Some((n, file));
                }
                if let Some((_, file)) = writing.as_mut() {
                    file.write_all(&bytes).await.map_err(|e| Fault::Export(format!("The file could not be written: {e}")))?;
                }
                // A long time without pictures: its sound follows in pieces.
                while until < end && mux.started() && ear.as_ref().is_some_and(|e| !e.ended || !e.held.is_empty()) {
                    self.disk_low(&mut looked)?;
                    open.renew().await.map_err(Fault::Camera)?;
                    let Some(listening) = ear.as_mut() else { break };
                    let from = until;
                    until = end.min(until.saturating_add(SOUND_PIECE_MS));
                    let sounds = match self.heard_until(job, listening, until).await {
                        Ok(sounds) => sounds,
                        Err(why) => {
                            job.status.lock().unwrap().notes.push(format!("{name} has no sound from {} on: {why}", moment(from)));
                            other |= ear.take().is_some_and(|e| e.other);
                            break;
                        }
                    };
                    let mark = mux.mark();
                    mux.hear(&sounds, rest(until));
                    let bytes = mux.pause(next);
                    let made = job.status.lock().unwrap().made();
                    if mux.takes() > self.limits.bytes || !self.book(job, made + mux.takes()) {
                        // No room for it: the pictures go on, in the next file when this one is full.
                        mux.rewind(mark);
                        listening.skip_to(end);
                        job.status.lock().unwrap().notes.push(format!("{name} has no sound between {} and {}, where no pictures were recorded: there was no room for it.", moment(from), moment(end)));
                        break;
                    }
                    if let Some((_, file)) = writing.as_mut() {
                        file.write_all(&bytes).await.map_err(|e| Fault::Export(format!("The file could not be written: {e}")))?;
                    }
                }
                let mut status = job.status.lock().unwrap();
                status.pictures = base + earlier + mux.pictures();
                status.at = shots.last().map_or(status.at, |s| s.0);
                if mux.started() && !codecs.contains(&codec.name()) {
                    codecs.push(codec.name());
                    if !status.codec.split(", ").any(|c| c == codec.name()) {
                        status.codec = if status.codec.is_empty() { codec.name() } else { format!("{}, {}", status.codec, codec.name()) };
                    }
                }
            }
            if cut.is_some() || !follows {
                break;
            }
        }
        // Said to have sound is what has some.
        if sounding || mux.sounding() {
            job.status.lock().unwrap().heard.push(index);
        } else if ear.is_some() {
            missing("Its microphone recorded nothing while the camera recorded pictures.");
        }
        if other || ear.is_some_and(|e| e.other) {
            job.status.lock().unwrap().notes.push(format!("{name}: the microphone changed its sound format inside this span. The sound in the second format is missing."));
        }
        // The files of this camera are named as they are closed: one is the camera's, more are its parts.
        if let Some((n, file)) = writing.take() {
            let name = if n == first_file { format!("{label}.{extension}") } else { format!("{label} part {}.{extension}", n - first_file + 1) };
            self.close(job, &mut mux, file, &dir.join(n.to_string()), name).await?;
        }
        let at = {
            let status = job.status.lock().unwrap();
            (status.files.len() - first_file, status.at)
        };
        match (at.0, full) {
            (0, None) => Err(Fault::Camera(nothing())),
            (0, Some(why)) => Ok(Some(format!("{why}, and the first pictures of this span do not fit."))),
            (_, None) => Ok(None),
            (_, Some(why)) => Ok(Some(format!("The export stopped at {}: {why}. It has the recordings up to {}.", size_text(job.status.lock().unwrap().bytes), moment(at.1)))),
        }
    }

    /// Opens the recordings of a microphone at the begin of the span. Answers them with the track
    /// for what it sends, or why there is none.
    async fn listen(&self, job: &Job, microphone: &str) -> Result<(Ear, Track), String> {
        let place = self.live.place_of("microphones", microphone).await.map_err(|(_, text)| text)?;
        let open = self.connect(job, place.recorder, "microphone", |io| Client::sound(io, microphone, true)).await?;
        let mut ear = Ear { open, microphone: microphone.to_string(), at: job.from, asked: false, last: job.from.saturating_sub(1000), ended: false, held: VecDeque::new(), track: None, other: false };
        while ear.held.is_empty() && !ear.ended {
            self.hear_on(job, &mut ear).await?;
        }
        let track = Track::of(ear.held.front().ok_or_else(|| no_sound(job))?)?;
        ear.track = Some(track.clone());
        Ok((ear, track))
    }

    /// The next piece of what a microphone recorded.
    async fn hear_on(&self, job: &Job, ear: &mut Ear) -> Result<(), String> {
        ear.open.renew().await?;
        let request = ear.open.client.goto(ear.at.max(0) as u64).await?;
        let first = !std::mem::replace(&mut ear.asked, true);
        let answer = self.answer(&mut ear.open, request, first, &ear.microphone, job.from, no_sound(job)).await?;
        let (current, next) = (answer.current as i64, answer.next as i64);
        if answer.locked && (job.from..=job.to).contains(&current) {
            return Err(LOCKED.into());
        }
        for piece in answer.pictures {
            let Event::Sound(sound) = piece else { continue };
            let time = i64::try_from(sound.timestamp_ms).unwrap_or(i64::MAX);
            if time > ear.last && time <= job.to {
                ear.last = time;
                ear.held.push_back(sound);
            }
        }
        // The next is asked for by the time the recording server names for it: none after the last piece.
        ear.ended = next <= ear.at || next > job.to;
        ear.at = ear.at.max(next);
        Ok(())
    }

    /// What a microphone recorded before a time and was not handed out yet.
    async fn heard_until(&self, job: &Job, ear: &mut Ear, time: i64) -> Result<Vec<imageserver::Sound>, String> {
        while !ear.ended && ear.at < time {
            self.hear_on(job, ear).await?;
        }
        let n = ear.held.iter().position(|s| s.timestamp_ms as i64 >= time).unwrap_or(ear.held.len());
        let mut sounds: Vec<_> = ear.held.drain(..n).collect();
        sounds.retain(|s| ear.track.as_ref().is_some_and(|t| t.takes(s)));
        ear.other |= sounds.len() < n;
        Ok(sounds)
    }

    /// The size of the pictures a camera recorded around a time: from the parameter sets of a
    /// key frame, or the JPEG itself. One request on a connection of its own. None where nothing says it (nothing
    /// recorded at that time); the error is an answer that began and broke off, which is said, not passed over.
    async fn size_of(&self, job: &Job, camera: &str, at: i64) -> Result<Option<(u32, u32)>, String> {
        let mut tries = Tries::default();
        loop {
            let Ok(mut open) = self.open(job, camera, Picture::Raw).await else { return Ok(None) };
            let Ok(request) = open.client.goto(at.max(0) as u64).await else { return Ok(None) };
            match open.client.group(request, self.limits.answer).await {
                Ok(answer) => return Ok(answer.and_then(|answer| live::recorded_size(&answer.pictures))),
                Err(why) => {
                    if !tries.again(false).await {
                        return Err(why);
                    }
                }
            }
        }
    }

    /// Still images of one camera: the recording server converts the picture at every interval
    /// of the span to JPEG. Where nothing was recorded the next picture is asked for where the
    /// recordings go on.
    async fn stills(&self, job: &Job, camera: &str, label: &str, every: i64, dir: &Path) -> Ended {
        // As large as the camera recorded it. Measured on 2026 R2: the recording server enlarges a
        // picture to the size asked for, `allowupsizing` or not, so the size is read first.
        let (width, height) = self.size_of(job, camera, job.from).await.map_err(Fault::Camera)?.unwrap_or((1920, 1080));
        let mut open = self.open(job, camera, Picture::Jpeg { width, height }).await.map_err(Fault::Camera)?;
        let nothing = || format!("This camera has no recordings between {} and {}.", moment(job.from), moment(job.to));
        let mut looked = std::time::Instant::now();
        let mut at = job.from;
        let mut last: Option<i64> = None;
        let mut first = true;
        let mut mine = 0u64;
        let mut full: Option<String> = None;
        while at <= job.to {
            let wanted = Wanted { camera, picture: Picture::Jpeg { width, height }, at, next: false, first };
            let answer = self.fetch(job, &mut open, wanted, nothing()).await.map_err(Fault::Camera)?;
            first = false;
            if answer.mask.as_deref().is_some_and(|m| crate::privacy::from_header(m) != Ok(None)) {
                return Err(Fault::Camera(MASKED.into()));
            }
            if answer.locked && answer.current as i64 <= job.to && answer.current as i64 >= job.from {
                return Err(Fault::Camera(LOCKED.into()));
            }
            crate::debug!("export still asked={at} prev={} current={} next={} pictures={}", answer.prev, answer.current, answer.next, answer.pictures.len());
            let picture = answer.pictures.into_iter().find_map(|p| match p {
                Event::Jpeg { timestamp_ms, data } => Some((timestamp_ms as i64, data)),
                _ => None,
            });
            // Measured on 2026 R2: `goto` answers the picture at or just before the time asked
            // (one picture earlier, some 15 ms): that is the picture of the moment, also at the
            // begin of the span. One from further back is of a gap, and is not taken.
            let of_now = |time: i64| time <= job.to && (time >= job.from || at - time <= 1000);
            if let Some((time, data)) = picture.filter(|(time, _)| of_now(*time) && last != Some(*time)) {
                self.disk_low(&mut looked)?;
                let (made, pictures) = {
                    let status = job.status.lock().unwrap();
                    (status.made(), status.pictures)
                };
                if pictures >= self.limits.stills {
                    full = Some(format!("an export holds at most {} still images", self.limits.stills));
                    break;
                }
                if !self.book(job, made + data.len() as u64) {
                    full = Some(format!("the exports of everyone together hold at most {}", size_text(self.limits.total_bytes)));
                    break;
                }
                let n = job.status.lock().unwrap().files.len();
                let path = dir.join(n.to_string());
                tokio::fs::write(&path, &data).await.map_err(|e| Fault::Export(format!("The file could not be written: {e}")))?;
                let mut sha = ring::digest::Context::new(&ring::digest::SHA256);
                sha.update(&data);
                let mut crc = flate2::Crc::new();
                crc.update(&data);
                let mut status = job.status.lock().unwrap();
                status.files.push(Made { name: format!("{label}/{label} {}.jpg", local(time, "%Y-%m-%d %H.%M.%S.%3f %z")), size: data.len() as u64, sha256: hex(sha.finish().as_ref()), crc: crc.sum() });
                status.bytes = status.made();
                (status.pictures, status.at) = (status.pictures + 1, time);
                if status.codec.is_empty() {
                    status.codec = "JPEG".into();
                }
                last = Some(time);
                mine += 1;
            }
            let (current, next) = (answer.current as i64, answer.next as i64);
            if current < at && next <= current {
                // Before the time asked for, and nothing after it: the recordings end here.
                break;
            }
            // Where nothing was recorded: on where the recordings go on.
            at = if current < at && next > at { (at + every).max(next) } else { at + every };
            open.renew().await.map_err(Fault::Camera)?;
        }
        match (mine, full) {
            (0, None) => Err(Fault::Camera(nothing())),
            (0, Some(why)) => Ok(Some(why)),
            (_, None) => Ok(None),
            (_, Some(why)) => Ok(Some(format!("The export stopped at {} still images: {why}.", job.status.lock().unwrap().pictures))),
        }
    }
}

/// The moments of a time-lapse and what they were read from.
struct Moments {
    timelapse: Timelapse,
    times: Vec<i64>,
    /// How long one mark of the timelines was.
    grain: i64,
    /// For each camera of the export, why its timeline could not be read.
    unread: Vec<Option<String>>,
}

/// A key frame taken for a time-lapse: with what came before it in its group, its time, and the
/// moment (by its number) it was first asked for.
struct Still {
    codec: Codec,
    shots: Vec<Shot>,
    at: i64,
    slot: usize,
}

/// The file of a camera's time-lapse that is being written.
struct Film<'a> {
    mux: Mux,
    title: String,
    label: &'a str,
    dir: &'a Path,
    /// How long one moment is shown.
    step: i64,
    writing: Option<(usize, tokio::fs::File)>,
    /// The time of the last picture written.
    last: Option<i64>,
    /// Files of this camera that are complete, and their pictures.
    parts: usize,
    earlier: u64,
    /// The pictures of the export before this camera.
    base: u64,
    /// The time in the film of the first moment.
    zero: i64,
    looked: std::time::Instant,
    /// The pictures taken and not written yet, each with the moment it is shown until, and their bytes.
    reel: Vec<(Still, usize)>,
    reeled: usize,
}

/// A fragment of a time-lapse holds at most this many pictures and about this many bytes.
const REEL_PICTURES: usize = 250;
const REEL_BYTES: usize = 8 * 1024 * 1024;

/// The time of the last picture of an answered group: how far it reaches.
fn covers(answer: &imageserver::Group) -> i64 {
    let times = answer.pictures.iter().filter_map(|p| match p {
        Event::Frame { timestamp_ms, .. } => Some(*timestamp_ms as i64),
        _ => None,
    });
    times.max().unwrap_or(answer.current as i64)
}

/// The first key frame of an answered group, with what came before it (parameter sets sent on
/// their own). None for a group without one.
fn key_frame(answer: imageserver::Group) -> Result<Option<(Codec, Vec<Shot>, i64)>, Fault> {
    let mut shots: Vec<Shot> = vec![];
    for picture in answer.pictures {
        match picture {
            Event::Frame { codec: c @ (Codec::H264 | Codec::H265 | Codec::Av1), key, timestamp_ms, data } => {
                let found = key && h26x::has_picture(&data, c);
                shots.push((timestamp_ms as i64, key, data));
                if found {
                    return Ok(Some((c, shots, timestamp_ms as i64)));
                }
            }
            Event::Frame { codec: c, .. } => return Err(Fault::Camera(format!("This camera records {}. Only H.264, H.265 and AV1 are exported as video: export it as still images.", c.name()))),
            Event::Jpeg { .. } => return Err(Fault::Camera("This camera records JPEG pictures. Export it as still images.".into())),
            _ => {}
        }
    }
    Ok(None)
}

/// Whether the key frame at `at`, of a group that reaches to `covered`, is a new picture for the
/// moment asked for: of the span, not of a gap (further from the moment than a mark of the
/// timeline and 2 s), and after the one taken before.
fn new_picture(job: &Job, asked: i64, grain: i64, covered: i64, at: i64, taken: Option<i64>) -> bool {
    let near = grain.saturating_add(2000);
    at <= job.to && covered >= job.from - 1000 && asked.saturating_sub(covered) <= near && at.saturating_sub(asked) <= near && taken.is_none_or(|t| at > t)
}

/// What is said when a recording server sent nothing for the first request of an export.
/// `listed` is its list of the recordings around the span, when it gave one.
fn silence(recorder: &str, waited: Duration, listed: Option<&[(i64, i64)]>, nothing: String) -> String {
    let seconds = waited.as_secs().max(1);
    match listed {
        Some([]) => nothing,
        Some(_) => format!("{recorder} has recordings of this camera but did not send them within {seconds} s. It may be busy: try again in a moment."),
        None => format!("{recorder} did not answer the request for recordings within {seconds} s. It may be busy: try again in a moment."),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::h26x::samples::{annex_b, h264_delta, h264_key, h264_pps, h264_sps, h265_pps, h265_sps, h265_vps};
    use crate::live::tests::{bench, own, CAMERA};

    /// One camera's recordings as Matroska, as an export was before there were more ways.
    pub(crate) fn one(camera: &str, name: &str, from: i64, to: i64) -> Order {
        Order { cameras: vec![(camera.into(), name.into())], from, to, format: Format::Mkv, reason: None, sound: Default::default(), lapse: None, xprotect: None }
    }

    /// The bytes of the nth file of a finished export.
    fn file_of(exports: &Exports, job: &Job, n: usize) -> Vec<u8> {
        std::fs::read(exports.files_of(job.id).join(n.to_string())).unwrap()
    }

    // ---------- reading a file back

    /// One element of a Matroska file: where its content is, and what is in it.
    #[derive(Debug, Clone)]
    pub struct Element {
        pub id: u32,
        /// Where the element begins (its id).
        pub at: usize,
        pub data: std::ops::Range<usize>,
        pub children: Vec<Element>,
    }

    const MASTERS: [u32; 12] = [EBML, SEGMENT, SEEK_HEAD, 0x4DBB, INFO, TRACKS, 0xAE, 0xE0, CLUSTER, CUES, 0xBB, 0xB7];

    fn read_vint(b: &[u8], at: usize, keep_marker: bool) -> (u64, usize) {
        let first = b[at];
        assert!(first != 0, "a length of more than eight bytes at {at}");
        let length = first.leading_zeros() as usize + 1;
        let mut value = if keep_marker { first as u64 } else { (first as u64) & ((1u64 << (8 - length)) - 1) };
        for byte in &b[at + 1..at + length] {
            value = value << 8 | *byte as u64;
        }
        (value, length)
    }

    /// Walks the elements in a range; every one must end exactly where the next begins and the
    /// last where the range ends.
    pub fn walk(b: &[u8], range: std::ops::Range<usize>) -> Vec<Element> {
        let mut out = vec![];
        let mut at = range.start;
        while at < range.end {
            let (id, id_len) = read_vint(b, at, true);
            let (size, size_len) = read_vint(b, at + id_len, false);
            let from = at + id_len + size_len;
            let to = from + size as usize;
            assert!(to <= range.end, "element {id:X} at {at} runs to {to}, past the end of what holds it ({})", range.end);
            let children = if MASTERS.contains(&(id as u32)) { walk(b, from..to) } else { vec![] };
            out.push(Element { id: id as u32, at, data: from..to, children });
            at = to;
        }
        assert_eq!(at, range.end);
        out
    }

    impl Element {
        pub fn child(&self, id: u32) -> &Element {
            self.children.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no element {id:X} in {:X}", self.id))
        }
        pub fn all(&self, id: u32) -> Vec<&Element> {
            self.children.iter().filter(|c| c.id == id).collect()
        }
        pub fn number(&self, b: &[u8]) -> u64 {
            b[self.data.clone()].iter().fold(0, |n, byte| n << 8 | *byte as u64)
        }
    }

    /// What a file holds, checked on the way: (codec id, codec private, width, height, duration in
    /// ms, the blocks as (time in ms, key frame, bytes), the times of the cues).
    pub struct Read {
        pub codec: String,
        pub private: Vec<u8>,
        pub size: (u64, u64),
        pub duration: f64,
        pub date_ms: i64,
        pub blocks: Vec<(i64, bool, Vec<u8>)>,
        pub cues: Vec<u64>,
    }

    /// Parses a file from its first to its last byte and checks what a player relies on.
    pub fn read_back(b: &[u8]) -> Read {
        let top = walk(b, 0..b.len());
        assert_eq!(top.iter().map(|e| e.id).collect::<Vec<_>>(), [EBML, SEGMENT], "an EBML header and one Segment, which runs to the end of the file");
        assert_eq!(&b[top[0].child(0x4282).data.clone()], b"matroska");
        let segment = &top[1];
        let base = segment.data.start;
        assert_eq!(segment.children.iter().map(|e| e.id).take(3).collect::<Vec<_>>(), [SEEK_HEAD, INFO, TRACKS]);
        assert_eq!(segment.children.last().unwrap().id, CUES);
        // The SeekHead points at Info, Tracks and the Cues.
        for seek in segment.child(SEEK_HEAD).all(0x4DBB) {
            let wanted = seek.child(0x53AB).number(b) as u32;
            let at = base + seek.child(0x53AC).number(b) as usize;
            assert_eq!(segment.child(wanted).at, at, "the SeekHead's place of {wanted:X}");
        }
        let info = segment.child(INFO);
        assert_eq!(info.child(0x2A_D7B1).number(b), 1_000_000);
        let duration = f64::from_be_bytes(b[info.child(0x4489).data.clone()].try_into().unwrap());
        let date_ms = i64::from_be_bytes(b[info.child(0x4461).data.clone()].try_into().unwrap()) / 1_000_000 + 978_307_200_000;
        let tracks = segment.child(TRACKS).all(0xAE);
        assert_eq!(tracks.len(), 1, "video only: one track");
        let track = tracks[0];
        assert_eq!((track.child(0xD7).number(b), track.child(0x83).number(b)), (1, 1));
        let mut blocks = vec![];
        let mut cluster_at = HashMap::new();
        for cluster in segment.all(CLUSTER) {
            let began = cluster.child(0xE7).number(b) as i64;
            cluster_at.insert(cluster.at - base, began);
            for block in cluster.all(0xA3) {
                let d = &b[block.data.clone()];
                assert_eq!(d[0], 0x81, "a block of track 1");
                let time = began + i16::from_be_bytes([d[1], d[2]]) as i64;
                assert!(d[3] == 0x80 || d[3] == 0, "no lacing, key frame or not");
                // The picture: NAL units behind their lengths, which add up to all of it.
                let mut at = if &b[track.child(0x86).data.clone()] == b"V_AV1" { d.len() } else { 4 };
                while at < d.len() {
                    let length = u32::from_be_bytes(d[at..at + 4].try_into().unwrap()) as usize;
                    assert!(length > 0 && at + 4 + length <= d.len(), "a NAL unit of {length} bytes at {at} in a block of {}", d.len());
                    at += 4 + length;
                }
                blocks.push((time, d[3] == 0x80, d[4..].to_vec()));
            }
        }
        assert!(blocks.windows(2).all(|w| w[1].0 > w[0].0), "the times only go forward");
        assert!(blocks.first().is_some_and(|first| first.0 == 0 && first.1), "the file begins with a key frame at zero");
        // Every cue points at a cluster that begins with a key frame at that time.
        let mut cues = vec![];
        for point in segment.child(CUES).all(0xBB) {
            let time = point.child(0xB3).number(b);
            let place = point.child(0xB7);
            assert_eq!(place.child(0xF7).number(b), 1);
            assert_eq!(cluster_at.get(&(place.child(0xF1).number(b) as usize)), Some(&(time as i64)), "a cue at {time} points at its cluster");
            assert!(blocks.iter().any(|block| block.0 == time as i64 && block.1));
            cues.push(time);
        }
        let video = track.child(0xE0);
        Read { codec: String::from_utf8(b[track.child(0x86).data.clone()].to_vec()).unwrap(), private: b[track.child(0x63A2).data.clone()].to_vec(), size: (video.child(0xB0).number(b), video.child(0xBA).number(b)), duration, date_ms, blocks, cues }
    }

    fn written(mkv: &mut Mkv, groups: Vec<Vec<u8>>) -> Vec<u8> {
        let mut file = groups.concat();
        let (tail, patches) = mkv.finish().expect("pictures were written");
        file.extend(tail);
        for (at, bytes) in patches {
            file[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
        }
        assert_eq!(file.len() as u64, mkv.pos);
        file
    }

    fn h264_group(start: i64, pictures: i64, step: i64) -> Vec<Shot> {
        (0..pictures).map(|i| (start + i * step, i == 0, Bytes::from(if i == 0 { h264_key(1280, 720, 400) } else { h264_delta(100) }))).collect()
    }

    #[test]
    fn av1_is_written_into_both_kinds_of_file_with_its_own_record() {
        use crate::av1::samples::{bytes, DELTA, KEY};
        let group = |start: i64| -> Vec<Shot> { vec![(start, true, bytes(KEY).into()), (start + 50, false, bytes(DELTA).into())] };
        let record = av1::head(&av1::sequence(&bytes(KEY)).unwrap()).unwrap().record(&av1::sequence(&bytes(KEY)).unwrap());
        for format in [Format::Mkv, Format::Mp4] {
            let mut mux = format.mux("Gate");
            let mut file = mux.group(Codec::Av1, &group(1000), Some(2000)).unwrap();
            // The second key frame came without its sequence header: it gets the one seen before.
            let key = bytes(KEY);
            let bare: Bytes = [&key[..2], &key[16..]].concat().into();
            file.extend(mux.group(Codec::Av1, &[(2000, true, bare), (2050, false, bytes(DELTA).into())], None).unwrap());
            let (end, patches) = mux.finish().unwrap();
            file.extend(end);
            for (at, bytes) in patches {
                file[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
            }
            let read = if format == Format::Mkv { read_back(&file) } else { read_mp4(&file) };
            assert_eq!((read.codec.as_str(), read.size, &read.private), (if format == Format::Mkv { "V_AV1" } else { "av01" }, (64, 48), &record));
            let pictures: Vec<(i64, bool, &[u8])> = read.blocks.iter().map(|b| (b.0, b.1, &b.2[..])).collect();
            assert_eq!(pictures, [(0, true, &key[2..]), (50, false, &bytes(DELTA)[2..]), (1000, true, &key[2..]), (1050, false, &bytes(DELTA)[2..])]);
        }
    }

    #[test]
    fn lengths_are_written_in_as_few_bytes_as_they_need() {
        assert_eq!((vint(0), vint(126), vint(127), vint(16382), vint(16383)), (vec![0x80], vec![0xFE], vec![0x40, 0x7F], vec![0x7F, 0xFE], vec![0x20, 0x3F, 0xFF]));
        assert_eq!(vint8(5), [1, 0, 0, 0, 0, 0, 0, 5]);
        assert_eq!((id_bytes(0xA3), id_bytes(0x4489), id_bytes(SEGMENT)), (vec![0xA3], vec![0x44, 0x89], vec![0x18, 0x53, 0x80, 0x67]));
        assert_eq!(uint(0xE7, 0), [0xE7, 0x81, 0]);
        assert_eq!(uint(0xE7, 0x1234), [0xE7, 0x82, 0x12, 0x34]);
        for n in [0u64, 1, 126, 127, 128, 16382, 16383, 2_000_000, 1 << 40] {
            assert_eq!(read_vint(&vint(n), 0, false), (n, vint(n).len()));
        }
    }

    #[test]
    fn nal_units_go_behind_their_lengths() {
        let picture = [&[0, 0, 0, 1, 0x67, 1, 2][..], &[0, 0, 1, 0x68, 3], &[0, 0, 0, 1, 0x65, 9, 0, 0, 3, 0, 0x80]].concat();
        assert_eq!(length_prefixed(&picture), [&[0, 0, 0, 3, 0x67, 1, 2][..], &[0, 0, 0, 2, 0x68, 3], &[0, 0, 0, 7, 0x65, 9, 0, 0, 3, 0, 0x80]].concat());
        assert!(length_prefixed(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn the_pictures_keep_their_own_times_unless_those_jump_about() {
        // Steady, and steady enough (a camera at 25 pictures a second is not a clock).
        assert_eq!(stamps(&[0, 40, 80, 120], None), [0, 40, 80, 120]);
        assert_eq!(stamps(&[0, 38, 81, 119, 161], Some(200)), [0, 38, 81, 119, 161]);
        assert_eq!((stamps(&[5], None), stamps(&[], None)), (vec![5], vec![]));
        // Times that stand still, go back or leap: spread by the median step.
        assert_eq!(stamps(&[0, 40, 40, 120, 160], None), [0, 40, 80, 120, 160]);
        assert_eq!(stamps(&[1000, 1040, 1020, 1120, 1160, 1200], None), [1000, 1040, 1080, 1120, 1160, 1200]);
        assert_eq!(stamps(&[0, 40, 80, 900, 940], None), [0, 40, 80, 120, 160]);
        // And closer together when the next group begins before they would end.
        assert_eq!(stamps(&[0, 40, 80, 900, 940], Some(100)), [0, 20, 40, 60, 80]);
    }

    #[test]
    fn a_file_of_h264_reads_back_as_it_was_written() {
        let mut mkv = Mkv::new("Front door 10.12.2026 10:00:00 to 10:00:03");
        let start = 1_796_900_000_000;
        // Three groups a second apart, then a gap of a minute, then one more.
        let groups: Vec<Vec<Shot>> = vec![h264_group(start, 5, 40), h264_group(start + 1000, 5, 40), h264_group(start + 2000, 5, 40), h264_group(start + 62_000, 3, 40)];
        let pieces: Vec<Vec<u8>> = groups.iter().enumerate().map(|(i, g)| mkv.group(Codec::H264, g, groups.get(i + 1).map(|n| n[0].0)).unwrap()).collect();
        let file = written(&mut mkv, pieces);
        let read = read_back(&file);
        assert_eq!((read.codec.as_str(), read.size, read.date_ms), ("V_MPEG4/ISO/AVC", (1280, 720), start));
        // The decoder set-up is the avcC record of the stream's parameter sets.
        let mut sets = Sets::default();
        sets.take(&h264_key(1280, 720, 400), Codec::H264);
        assert_eq!(read.private, sets.build(Codec::H264).unwrap().description());
        assert_eq!(read.private[0], 1);
        // Every picture at its own time from the first, the key frames marked, a cue to each of them.
        assert_eq!(read.blocks.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 40, 80, 120, 160, 1000, 1040, 1080, 1120, 1160, 2000, 2040, 2080, 2120, 2160, 62_000, 62_040, 62_080]);
        assert_eq!(read.blocks.iter().filter(|b| b.1).map(|b| b.0 as u64).collect::<Vec<_>>(), read.cues);
        assert_eq!((read.cues.clone(), read.duration), (vec![0, 1000, 2000, 62_000], 62_120.0));
        // The pictures are the camera's own bytes, behind lengths instead of start codes.
        assert_eq!(read.blocks[0].2, length_prefixed(&h264_key(1280, 720, 400)));
        assert_eq!(read.blocks[1].2, length_prefixed(&h264_delta(100)));
        assert_eq!(mkv.pictures, 18);
    }

    #[test]
    fn a_file_of_h265_carries_the_hvcc_record_and_key_frames_get_missing_parameter_sets() {
        let (vps, sps, pps) = (h265_vps(), h265_sps(1920, 1080), h265_pps());
        // An IDR slice (type 19) and a trailing picture (type 1), as NAL units with two header bytes.
        let idr = [0x26u8, 0x01, 0xAF, 0x11, 0x22, 0x80];
        let trail = [0x02u8, 0x01, 0xD0, 0x33, 0x80];
        let first = annex_b(&[&vps, &sps, &pps, &idr]);
        let bare_key = annex_b(&[&idr]);
        let delta = annex_b(&[&trail]);
        let mut mkv = Mkv::new("Yard");
        let one = mkv.group(Codec::H265, &[(5000, true, first.clone().into()), (5033, false, delta.clone().into())], Some(6000)).unwrap();
        // The second key frame comes without its parameter sets: they are put in front of it.
        let two = mkv.group(Codec::H265, &[(6000, true, bare_key.into()), (6033, false, delta.clone().into())], None).unwrap();
        let file = written(&mut mkv, vec![one, two]);
        let read = read_back(&file);
        assert_eq!((read.codec.as_str(), read.size), ("V_MPEGH/ISO/HEVC", (1920, 1080)));
        let mut sets = Sets::default();
        sets.take(&first, Codec::H265);
        assert_eq!(read.private, sets.build(Codec::H265).unwrap().description());
        assert_eq!(read.blocks.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(0, true), (33, false), (1000, true), (1033, false)]);
        assert_eq!(read.blocks[2].2, read.blocks[0].2, "the key frame without parameter sets got them");
        assert_eq!(read.blocks[1].2, length_prefixed(&delta));
        // Another codec in the middle cannot go into the same track.
        assert!(mkv.group(Codec::H264, &h264_group(9000, 2, 40), None).unwrap_err().contains("changed from H.265 to H.264"));
    }

    #[test]
    fn the_next_file_of_a_camera_begins_with_the_parameter_sets_the_camera_sent_only_once() {
        let idr = annex_b(&[&[0x65u8, 0x88, 0x84, 0x5A, 0x5A][..]]);
        let mut mux = Format::Mkv.mux("Yard");
        // The sets come once, with the first key frame; the key frames after it come without them.
        assert!(!mux.group(Codec::H264, &h264_group(1000, 3, 40), Some(2000)).unwrap().is_empty());
        let mut next = mux.follow("Yard");
        let Mux::Mkv(m) = &mut next else { unreachable!() };
        let piece = m.group(Codec::H264, &[(2000, true, idr.clone().into()), (2040, false, h264_delta(100).into())], None).unwrap();
        let read = read_back(&written(m, vec![piece]));
        assert_eq!((read.codec.as_str(), read.size, read.blocks.len()), ("V_MPEG4/ISO/AVC", (1280, 720), 2));
        assert_eq!(read.blocks[0].2, length_prefixed(&annex_b(&[&h264_sps(1280, 720), &h264_pps(), &[0x65u8, 0x88, 0x84, 0x5A, 0x5A][..]])), "the key frame got the sets of the file before");
        // A muxer that starts anew without them writes nothing of it.
        let Mux::Mkv(mut fresh) = Format::Mkv.mux("Yard") else { unreachable!() };
        assert!(fresh.group(Codec::H264, &[(2000, true, idr.into())], None).unwrap().is_empty());
    }

    #[test]
    fn a_group_that_is_not_written_takes_the_muxer_back_to_where_it_was() {
        for format in [Format::Mkv, Format::Mp4] {
            let mut mux = format.mux("Gate");
            let first = mux.group(Codec::H264, &h264_group(1000, 5, 40), Some(2000)).unwrap();
            let (takes, pictures) = (mux.takes(), mux.pictures());
            let mark = mux.mark();
            assert!(mark.started());
            mux.group(Codec::H264, &h264_group(2000, 5, 40), Some(3000)).unwrap();
            assert!(mux.takes() > takes);
            mux.rewind(mark);
            assert_eq!((mux.takes(), mux.pictures()), (takes, pictures));
            // Written on from there, the file is the same as one that never saw the group.
            let mut plain = format.mux("Gate");
            let again = plain.group(Codec::H264, &h264_group(1000, 5, 40), Some(2000)).unwrap();
            let (a, b) = (mux.group(Codec::H264, &h264_group(3000, 5, 40), None).unwrap(), plain.group(Codec::H264, &h264_group(3000, 5, 40), None).unwrap());
            assert_eq!(a, b, "{format:?}");
            assert_eq!(first, again);
            assert_eq!(mux.finish(), plain.finish());
        }
    }

    #[test]
    fn pictures_before_the_first_key_frame_are_left_out_and_long_groups_are_cut_into_clusters() {
        let mut mkv = Mkv::new("Gate");
        // A group that begins in its middle: nothing can be decoded from it, nothing is written.
        assert!(mkv.group(Codec::H264, &[(100, false, h264_delta(100).into()), (140, false, h264_delta(100).into())], None).unwrap().is_empty());
        assert!(mkv.finish().is_none(), "no picture, no file");
        // A group of 80 seconds at one picture a second: a block's time has 16 bits from its cluster's.
        let long: Vec<Shot> = (0..80).map(|i| (10_000 + i * 1000, i == 0, Bytes::from(if i == 0 { h264_key(640, 360, 50) } else { h264_delta(20) }))).collect();
        let piece = mkv.group(Codec::H264, &long, None).unwrap();
        let file = written(&mut mkv, vec![piece]);
        let read = read_back(&file);
        assert_eq!(read.blocks.len(), 80);
        assert_eq!(read.blocks.last().unwrap().0, 79_000);
        assert_eq!(read.cues, [0], "only the cluster that begins with the key frame is a place to start from");
        let top = walk(&file, 0..file.len());
        assert_eq!(top[1].all(CLUSTER).len(), 3);
        // Times that stand still across groups still only go forward in the file.
        let mut mkv = Mkv::new("Gate");
        let pieces = vec![mkv.group(Codec::H264, &h264_group(1000, 3, 40), Some(1080)).unwrap(), mkv.group(Codec::H264, &h264_group(1080, 3, 40), None).unwrap()];
        let file = written(&mut mkv, pieces);
        assert_eq!(read_back(&file).blocks.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 40, 80, 81, 120, 160]);
    }

    #[test]
    fn a_span_is_checked_before_anything_is_started() {
        let now = Utc::now().timestamp_millis();
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let b = bench(crate::live::Limits::default()).await;
            let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
            let refused = |from: i64, to: i64| exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", from, to)).err().map(|r| (r.conflict, r.sentence)).unwrap();
            assert_eq!(refused(now - 1000, now - 2000), (false, "The end of the span must be after its begin".into()));
            assert_eq!(refused(now - 1000, now - 500), (false, "The span is shorter than a second".into()));
            assert_eq!(refused(now - 86_400_001 - 60_000, now - 60_000), (false, "One export holds at most 24 hours. Choose a shorter span.".into()));
            assert_eq!(refused(now + 60_000, now + 120_000), (false, "This span has not happened yet".into()));
            assert!(exports.list("ann").is_empty());
        });
        let _ = std::fs::remove_dir_all(folder);
    }

    // ---------- the whole way: a job, this service, a stand-in recording server

    async fn finished(job: &Job) -> Status {
        let began = std::time::Instant::now();
        loop {
            let status = job.status.lock().unwrap().clone();
            if status.state != "running" {
                return status;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "the export did not end: {status:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_reason_given_for_an_export_is_in_its_entry() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder, Limits { answer: Duration::from_millis(500), ..Limits::default() });
        let of_ann: UserToken = Arc::new(|_| Box::pin(async { Ok("TOKEN#of-ann#".to_string()) }));
        let job = exports.start("ann", of_ann, Order { reason: Some("Asked by the police".into()), ..one(CAMERA, "Gate", 10_000, 12_500) }).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&job).await.state, "done");
        // With the token of who exports, never that of the service; the login is let go at the end.
        let connects = b.fake.get(|s| s.connects.clone());
        assert!(!connects.is_empty() && connects.iter().all(|c| c.contains("connectiontoken=TOKEN#of-ann#")), "{connects:?}");
        for _ in 0..200 {
            if b.store.audit_page("Export created", 0, 10).1 > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.detail.starts_with("Gate: Matroska, recordings from ") && created.detail.ends_with("; reason: \"Asked by the police\""), "{}", created.detail);
        // Activity finds it by its words.
        assert_eq!(b.store.audit_page("police", 0, 10).1, 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_that_takes_long_is_exported_and_one_that_stops_in_the_middle_fails_the_export_with_its_sentence() {
        let b = bench(crate::live::Limits::default()).await;
        // Five pictures, 150 ms apart: a group takes longer than the recording server may say nothing.
        b.fake.set(|s| (s.recorded, s.slowly) = (vec![10_000, 11_000, 12_000], Some(Duration::from_millis(150))));
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder, Limits { answer: Duration::from_millis(400), per_user: 3, ..Limits::default() });
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Gate", 10_000, 11_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str()), ("done", ""));
        // After two pictures nothing more comes: said as that, for the video and for still images.
        b.fake.set(|s| (s.slowly, s.stalls_at) = (None, Some(2)));
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Gate", 10_000, 11_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert!(status.state == "failed" && status.text.ends_with(imageserver::SILENT), "{status:?}");
        let job = exports.start("ann", own(&b.live.recorders), Order { format: Format::Stills { every_ms: 1000 }, ..one(CAMERA, "Gate", 10_000, 11_500) }).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert!(status.state == "failed" && status.text.ends_with(imageserver::SILENT), "{status:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_span_is_read_group_after_group_and_written_as_a_file_that_reads_back() {
        let b = bench(crate::live::Limits::default()).await;
        // A group every second from 10 s to 15 s, nothing until 60 s, then two more.
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000, 14_000, 15_000, 60_000, 61_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), ..Limits::default() });

        // From the middle of the second group to the middle of the fifth.
        let job = exports.start("Ann", own(&b.live.recorders), one(CAMERA, "Front: door?", 11_090, 14_100)).map_err(|r| r.sentence).unwrap();
        assert_eq!(exports.list("ann")[0]["state"], "running");
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str(), status.codec.as_str()), ("done", "", "H.264"));
        // One connection for recordings: `goto` the begin, then `next`, and it is closed afterwards.
        assert_eq!(b.fake.get(|s| s.asked.clone()), ["goto 11090", "next", "next", "next"]);
        assert!(b.fake.get(|s| s.connects.len() == 1 && s.connects[0].contains("<multipartdata>yes</multipartdata>")));
        b.fake.until("the connection for recordings is closed", |s| s.playing == 0).await;

        let of = exports.file("ann", &job.id.to_string()).expect("the file of a finished export");
        assert_eq!(of.id, job.id);
        let bytes = file_of(&exports, &job, 0);
        assert_eq!(bytes.len() as u64, status.bytes);
        let read = read_back(&bytes);
        // The group that holds the begin goes in from its key frame; the last one up to the end of the span.
        assert_eq!(read.blocks.iter().map(|b| b.0 + 11_000).collect::<Vec<_>>(), [11_000, 11_040, 11_080, 11_120, 11_160, 12_000, 12_040, 12_080, 12_120, 12_160, 13_000, 13_040, 13_080, 13_120, 13_160, 14_000, 14_040, 14_080]);
        assert_eq!((read.cues.clone(), read.codec.as_str(), read.size, read.date_ms, status.pictures), (vec![0, 1000, 2000, 3000], "V_MPEG4/ISO/AVC", (1280, 720), 11_000, 18));
        assert_eq!(read.blocks[0].2, length_prefixed(&h264_key(1280, 720, 400)));
        // The name of the download holds nothing a file name may not.
        assert!(job.file_name().starts_with("Front_ door_ 19") && job.file_name().ends_with(".zip"), "{}", job.file_name());
        // Written down, with the camera, the span and the size (a moment after the file is done).
        for _ in 0..200 {
            if b.store.audit_page("Export created", 0, 10).1 > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.user == "Ann" && created.detail.starts_with("Front: door?: Matroska, recordings from ") && created.detail.ends_with(&format!(", {}; SHA-256: {}", size_text(status.bytes), sha(&bytes))), "{}", created.detail);
        // Who holds the file finds its export by the sum, in either case of the letters (PowerShell writes capitals).
        assert_eq!(b.store.audit_page(&sha(&bytes).to_uppercase(), 0, 10).1, 1);

        // It is the user's own: nobody else lists, downloads or removes it.
        assert!(exports.list("bob").is_empty() && exports.file("bob", &job.id.to_string()).is_none() && exports.remove("bob", &job.id.to_string()).await.is_none());
        // Over the gap: the groups on both sides, with the gap between their times.
        let gap = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 15_000, 60_500)).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&gap).await.state, "done");
        let read = read_back(&file_of(&exports, &gap, 0));
        assert_eq!(read.blocks.iter().map(|b| b.0).filter(|t| t % 1000 == 0 || *t == 45_000).collect::<Vec<_>>(), [0, 45_000]);
        // A span in which nothing was recorded: said, and no file is left.
        let empty = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 20_000, 50_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&empty).await;
        assert_eq!(status.state, "failed");
        assert!(status.text.starts_with("This camera has no recordings between "), "{}", status.text);
        assert!(!folder.join(empty.id.to_string()).exists() && !folder.join(format!("{}.part", empty.id)).exists());
        for _ in 0..200 {
            if b.store.audit_page("Export failed", 0, 10).1 > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(b.store.audit_page("Export failed", 0, 10).0.len(), 1);

        // What is kept survives a restart of the service; files nobody knows of do not.
        std::fs::write(folder.join(format!("{}.mkv", Uuid::new_v4())), b"left over").unwrap();
        std::fs::create_dir_all(folder.join(format!("{}.part", Uuid::new_v4()))).unwrap();
        let again = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let kept: Vec<Value> = again.list("ANN");
        assert_eq!(kept.iter().map(|j| j["state"].as_str().unwrap()).collect::<Vec<_>>(), ["done", "done"]);
        assert_eq!(std::fs::read_dir(&folder).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir()).count(), 2);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4, "two folders and their notes");
        // After a day it goes, with its file.
        again.tidy(Utc::now() + chrono::Duration::hours(25)).await;
        assert!(again.list("ann").is_empty() && std::fs::read_dir(&folder).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Waits until something holds, for up to 5 s: the files of a download that ended are deleted on a thread of their own.
    async fn until(what: &str, mut holds: impl FnMut() -> bool) {
        for _ in 0..500 {
            if holds() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("this did not come to pass: {what}");
    }

    async fn all_of(reading: Reading) -> Vec<u8> {
        use futures::StreamExt;
        reading.pieces().fold(vec![], |mut all, piece| async move { all.extend_from_slice(&piece.unwrap()); all }).await
    }

    /// Reads a download up to the first piece of its video, 256 KB; answers how much went out.
    async fn begun(reading: &mut Reading) -> u64 {
        let mut out = 0;
        // The head of export.txt, export.txt, and the head of the video.
        for _ in 0..3 {
            out += reading.piece().await.unwrap().unwrap().len() as u64;
        }
        assert_eq!(reading.piece().await.unwrap().unwrap().len(), 256 * 1024);
        out + 256 * 1024
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_export_stays_ten_minutes_after_the_download_that_took_the_whole_file_and_one_that_stopped_keeps_it() {
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let bytes: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
        let job = exports.plant("Ann", CAMERA, "Front door", &bytes);
        let id = job.id.to_string();
        let files = |id: &Uuid| [folder.join(id.to_string()), folder.join(format!("{id}.json"))].iter().filter(|p| p.exists()).count();
        let entries = || b.store.audit_page("Export downloaded", 0, 10).0;
        let open = |who: &'static str, job: &Arc<Job>| { let (exports, job) = (exports.clone(), job.clone()); async move { exports.read(who, &job).await } };

        // A download that stops after the first piece of its video: the export stays as it was, and the entry says so.
        let mut half = open("Ann", &job).await.unwrap();
        let (length, out) = (half.length(), begun(&mut half).await);
        let size = size_text(length);
        drop(half);
        assert_eq!((exports.list("ann").len(), files(&job.id), exports.file("ann", &id).is_some()), (1, 2, true));
        let said = entries();
        assert!(said.len() == 1 && !said[0].success && said[0].detail == format!("Front door: the download stopped after {} of {size}; the export is kept", size_text(out)), "{said:?}");

        // One that was never downloaded whole is not touched by what follows.
        let waiting = exports.plant("ann", CAMERA, "Back door", b"0123456789");
        assert!(job.json()["downloaded"].is_null());

        // The whole file, twice: the export stays in the list with its files, and can be downloaded again. One entry a download.
        let zip = all_of(open("Ann", &job).await.unwrap()).await;
        assert!(zip.len() as u64 == length && unzip(&zip)[1].1 == bytes);
        let first = DateTime::from_timestamp_millis(job.json()["downloaded"].as_i64().unwrap()).unwrap();
        assert_eq!((exports.list("ann").len(), files(&job.id), exports.file("ann", &id).is_some()), (2, 2, true));
        assert!(all_of(open("Ann", &job).await.unwrap()).await == zip);
        let said = entries();
        assert_eq!(said.len(), 3);
        assert_eq!(said.iter().filter(|e| e.success && e.detail == format!("Front door: {size}; the export is deleted 10 minutes after its first download")).count(), 2, "{said:?}");
        // The ten minutes count from the first of them, and a second download does not begin them anew.
        assert_eq!(job.json()["downloaded"].as_i64(), Some(first.timestamp_millis()));
        exports.tidy(first + chrono::Duration::seconds(599)).await;
        assert_eq!((exports.list("ann").len(), files(&job.id)), (2, 2));
        // A download that is on its way when they are over is finished first; then the export goes, with its files.
        let mut late = open("Ann", &job).await.unwrap();
        begun(&mut late).await;
        exports.tidy(first + chrono::Duration::seconds(601)).await;
        assert_eq!((exports.list("ann").len(), files(&job.id)), (2, 2));
        while let Some(piece) = late.piece().await { piece.unwrap(); }
        drop(late);
        exports.tidy(first + chrono::Duration::seconds(601)).await;
        assert_eq!((exports.list("ann").len(), files(&job.id), exports.file("ann", &id).is_none()), (1, 0, true));
        assert!(open("Ann", &job).await.is_none());
        // The one that waits for its download is still there; it goes as it did, after its day.
        assert!(exports.file("ann", &waiting.id.to_string()).is_some() && files(&waiting.id) == 2);
        // Going by itself is no entry "Export deleted", as an export that goes after its day has none.
        assert!(!b.store.audit_page("", 0, 50).0.iter().any(|e| e.action == "Export deleted"));

        // Downloaded and then deleted by hand: gone at once.
        assert_eq!(unzip(&all_of(open("Ann", &waiting).await.unwrap()).await)[1].1, b"0123456789");
        assert!(exports.remove("ann", &waiting.id.to_string()).await.is_some());
        assert!(exports.list("ann").is_empty() && files(&waiting.id) == 0);

        // Deleted by its owner while it is downloaded: the download gets all of it, and nothing is left.
        let going = exports.plant("ann", CAMERA, "Side door", &bytes);
        let mut reading = open("Ann", &going).await.unwrap();
        let mut got = reading.piece().await.unwrap().unwrap().to_vec();
        assert!(exports.remove("ann", &going.id.to_string()).await.is_some());
        while let Some(piece) = reading.piece().await { got.extend_from_slice(&piece.unwrap()); }
        drop(reading);
        until("the files of the export deleted while it was downloaded are deleted", || files(&going.id) == 0).await;
        assert!(unzip(&got)[1].1 == bytes && exports.list("ann").is_empty());
        // And one that was deleted before the download began has nothing to hand out.
        assert!(open("Ann", &going).await.is_none());

        // Deleted by its owner while a download of it stopped half way: the entry says that it is gone, not that it is kept.
        let gate = exports.plant("ann", CAMERA, "Gate", &bytes);
        let mut reading = open("Ann", &gate).await.unwrap();
        let (size, out) = (size_text(reading.length()), begun(&mut reading).await);
        assert!(exports.remove("ann", &gate.id.to_string()).await.is_some());
        assert_eq!(files(&gate.id), 2, "not deleted under the download");
        drop(reading);
        until("the files of the export its owner deleted are deleted", || files(&gate.id) == 0).await;
        let said = entries();
        assert!(said.iter().any(|e| !e.success && e.detail == format!("Gate: the download stopped after {} of {size}; the export was deleted by its owner meanwhile", size_text(out))), "{said:?}");
        assert!(!said.iter().any(|e| e.detail.starts_with("Gate: ") && e.detail.ends_with("the export is kept")), "{said:?}");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_limits_hold_and_an_export_can_be_stopped() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = (10..40).map(|i| i * 1000).collect());
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        // A file of at most 4000 bytes: about four of the stand-in's groups.
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { bytes: 4000, per_user: 3, ..Limits::default() });
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        // The span does not fit one file: it is split into parts, each a whole file of whole groups, which go together into a ZIP.
        assert_eq!((status.state, status.text.as_str()), ("done", ""));
        assert!(status.files.len() >= 5, "{} files", status.files.len());
        let mut blocks = 0;
        for (n, made) in status.files.iter().enumerate() {
            let bytes = file_of(&exports, &job, n);
            assert!(bytes.len() <= 4000 && bytes.len() as u64 == made.size && made.name == format!("Front door part {}.mkv", n + 1), "{made:?}");
            let read = read_back(&bytes);
            // Whole groups of five; the last group of the span ends with it, at 39 s, after its first picture.
            let last = n + 1 == status.files.len();
            assert!(read.blocks.len() % 5 == usize::from(last) && read.blocks[0].1, "whole groups only, from a key frame: {} pictures", read.blocks.len());
            blocks += read.blocks.len();
        }
        assert_eq!((blocks as u64, status.pictures, status.bytes), (status.pictures, 29 * 5 + 1, status.files.iter().map(|f| f.size).sum::<u64>()));
        assert!(job.file_name().ends_with(".zip"));

        // Two at once; a third is told to wait. (A stand-in that never answers keeps them running.)
        b.fake.set(|s| s.recorded = vec![]);
        let slow = Exports::with(b.live.clone(), folder.join("slow"), Limits { answer: Duration::from_secs(30), per_user: 3, ..Limits::default() });
        let first = slow.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        let two = slow.start("bob", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        let third = slow.start("cat", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).err().unwrap();
        assert_eq!((third.conflict, third.sentence.as_str()), (true, "2 exports are being written already. Try again when one of them is done."));
        b.fake.until("both exports have their connection", |s| s.playing == 2).await;
        // Stopped: out of the list, the connection closed, no file left.
        let (stopped, was_running) = slow.remove("ANN", &first.id.to_string()).await.unwrap();
        assert!(was_running && stopped.id == first.id && slow.list("ann").is_empty());
        b.fake.until("the stopped export let go of its connection", |s| s.playing == 1).await;
        assert!(slow.remove("bob", &two.id.to_string()).await.unwrap().1);
        b.fake.until("the other one too", |s| s.playing == 0).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(std::fs::read_dir(folder.join("slow")).unwrap().next().is_none(), "nothing of a stopped export stays");
        // So many in the list per user, and no more.
        b.fake.set(|s| s.recorded = vec![10_000]);
        for _ in 0..2 {
            let more = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 11_000)).map_err(|r| r.sentence).unwrap();
            finished(&more).await;
        }
        assert_eq!(exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 11_000)).err().unwrap().sentence, "You have 3 exports in the list. Delete one you no longer need.");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_user_has_one_export_running_and_the_exports_of_everyone_have_a_size_together() {
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        // A stand-in that never answers keeps an export running.
        let slow = Exports::with(b.live.clone(), folder.join("slow"), Limits { answer: Duration::from_secs(30), ..Limits::default() });
        let first = slow.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        let second = slow.start("ANN", own(&b.live.recorders), one(CAMERA, "Front door", 30_000, 40_000)).err().unwrap();
        assert_eq!((second.conflict, second.sentence.as_str()), (true, "An export of yours is being written already. Wait until it is done, or stop it."));
        // Somebody else still has the other place, and after the stop it is free for the user again.
        let other = slow.start("bob", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        assert!(slow.remove("ann", &first.id.to_string()).await.unwrap().1);
        let again = slow.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        assert!(slow.remove("ann", &again.id.to_string()).await.unwrap().1 && slow.remove("bob", &other.id.to_string()).await.unwrap().1);
        // Stopped by the user: that is written down by who stopped it (the route), not here.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!((b.store.audit_page("Export failed", 0, 10).1, b.store.audit_page("Export created", 0, 10).1), (0, 0));

        // All exports together hold 6000 bytes: the one that reaches that ends there, whole.
        b.fake.set(|s| s.recorded = (10..40).map(|i| i * 1000).collect());
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { total_bytes: 6000, ..Limits::default() });
        let first = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&first).await;
        assert_eq!(status.state, "done");
        assert!(status.text.contains(": the exports of everyone together hold at most 6 KB. It has the recordings up to "), "{}", status.text);
        let said = status.text.clone();
        assert!(status.bytes > 2000 && status.bytes <= 6000 && read_back(&file_of(&exports, &first, 0)).blocks.len().is_multiple_of(5), "{} bytes", status.bytes);
        // The next one gets what is left, if a group fits into it at all.
        let next = exports.start("bob", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&next).await;
        assert!(status.state == "done" || status.text.starts_with("Nothing was exported: the exports of everyone together hold at most 6 KB"), "{status:?}");
        // Each is written down after it has ended, and an export is known to the next service by that.
        until("both are written down", || b.store.audit_page("Export created", 0, 10).1 + b.store.audit_page("Export failed", 0, 10).1 == 2).await;
        // The entry says that it ended before its span did, as the export and its `export.txt` do.
        let entries = b.store.audit_page("Export created", 0, 10).0;
        let created = entries.iter().find(|e| e.user == "ann").unwrap();
        assert!(created.detail.contains(&format!("; note: {}; SHA-256: ", said.trim_end_matches('.'))), "{}", created.detail);
        let on_disk = |folder: &Path| std::fs::read_dir(folder).unwrap().flatten().filter(|e| e.path().is_dir()).flat_map(|e| std::fs::read_dir(e.path()).unwrap().flatten()).map(|e| e.metadata().unwrap().len()).sum::<u64>();
        assert!(on_disk(&folder) <= 6000, "{} bytes on the disk", on_disk(&folder));
        // When they are full, nothing is started; so it is when the disk has too little room.
        let full = Exports::with(b.live.clone(), folder.clone(), Limits { total_bytes: 1000, ..Limits::default() });
        let refused = full.start("cat", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).err().unwrap();
        assert!(refused.conflict && refused.sentence.starts_with("The exports of everyone together take ") && refused.sentence.contains(", and 1 KB is the most. Delete exports you no longer need"), "{}", refused.sentence);
        assert!(free_space(&folder).is_some_and(|free| free > 0) && free_space(&folder.join("not there")).is_none());
        let tight = Exports::with(b.live.clone(), folder.join("tight"), Limits { free_bytes: u64::MAX, ..Limits::default() });
        let refused = tight.start("cat", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).err().unwrap();
        assert!(refused.conflict && refused.sentence.starts_with("The disk of the service has less than ") && refused.sentence.ends_with(" free, so nothing is exported now."), "{}", refused.sentence);
        let _ = std::fs::remove_dir_all(folder);
    }

    // ---------- reading an MP4 file and a ZIP back

    /// One box: its kind, where it begins, its body, and the boxes in it.
    #[derive(Debug, Clone)]
    pub struct Mp4Box {
        pub kind: [u8; 4],
        pub at: usize,
        pub body: std::ops::Range<usize>,
        pub children: Vec<Mp4Box>,
    }

    /// Boxes that hold boxes, and where in their body the boxes begin.
    fn inner_at(kind: &[u8; 4]) -> Option<usize> {
        match kind {
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"dinf" | b"mvex" | b"moof" | b"traf" | b"mfra" => Some(0),
            b"stsd" | b"dref" => Some(8),
            b"avc1" | b"hev1" | b"av01" => Some(78),
            _ => None,
        }
    }

    pub fn boxes(b: &[u8], range: std::ops::Range<usize>) -> Vec<Mp4Box> {
        let mut out = vec![];
        let mut at = range.start;
        while at < range.end {
            let size = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
            assert!(size >= 8 && at + size <= range.end, "a box of {size} bytes at {at} runs past {}", range.end);
            let kind: [u8; 4] = b[at + 4..at + 8].try_into().unwrap();
            let body = at + 8..at + size;
            let children = inner_at(&kind).map(|skip| boxes(b, body.start + skip..body.end)).unwrap_or_default();
            out.push(Mp4Box { kind, at, body, children });
            at += size;
        }
        assert_eq!(at, range.end);
        out
    }

    impl Mp4Box {
        pub fn child(&self, kind: &[u8; 4]) -> &Mp4Box {
            self.children.iter().find(|c| &c.kind == kind).unwrap_or_else(|| panic!("no {} in {}", String::from_utf8_lossy(kind), String::from_utf8_lossy(&self.kind)))
        }
    }

    fn be(b: &[u8], at: usize, n: usize) -> u64 {
        b[at..at + n].iter().fold(0, |v, x| v << 8 | *x as u64)
    }

    /// Parses an MP4 file from its first to its last byte and checks what a player relies on:
    /// the boxes and their sizes, the durations, every fragment beginning where the one before
    /// ended, the data where `trun` says, and `mfra` pointing at every fragment.
    pub fn read_mp4(b: &[u8]) -> Read {
        let top = boxes(b, 0..b.len());
        let kinds: Vec<&[u8; 4]> = top.iter().map(|x| &x.kind).collect();
        assert_eq!((kinds[0], kinds[1], *kinds.last().unwrap()), (b"ftyp", b"moov", b"mfra"));
        assert!(kinds[2..kinds.len() - 1].chunks(2).all(|pair| pair == [b"moof", b"mdat"]), "a moof and its mdat for every group");
        let moov = &top[1];
        let mvhd = moov.child(b"mvhd");
        assert_eq!((b[mvhd.body.start], be(b, mvhd.body.start + 20, 4)), (1, 1000), "mvhd version 1, milliseconds");
        let duration = be(b, mvhd.body.start + 24, 8);
        let trak = moov.child(b"trak");
        let tkhd = trak.child(b"tkhd");
        assert_eq!((be(b, tkhd.body.start + 20, 4), be(b, tkhd.body.start + 28, 8)), (1, duration), "track 1 lasts as long as the film");
        let size = (be(b, tkhd.body.start + 88, 4) >> 16, be(b, tkhd.body.start + 92, 4) >> 16);
        let mdia = trak.child(b"mdia");
        assert_eq!(be(b, mdia.child(b"mdhd").body.start + 24, 8), duration);
        assert_eq!(&b[mdia.child(b"hdlr").body.start + 8..mdia.child(b"hdlr").body.start + 12], b"vide");
        let stsd = mdia.child(b"minf").child(b"stbl").child(b"stsd");
        let entry = &stsd.children[0];
        let config = &entry.children[0];
        assert_eq!((be(b, entry.body.start + 24, 2), be(b, entry.body.start + 26, 2)), size);
        let codec = String::from_utf8_lossy(&entry.kind).to_string();
        assert_eq!(&config.kind, match codec.as_str() { "hev1" => b"hvcC", "av01" => b"av1C", _ => b"avcC" });
        let mvex = moov.child(b"mvex");
        assert_eq!(be(b, mvex.child(b"mehd").body.start + 4, 8), duration);
        let date_ms = (be(b, mvhd.body.start + 4, 8) as i64 - MP4_EPOCH_S) * 1000;
        let mut blocks = vec![];
        let mut fragments = vec![];
        let mut end = 0u64;
        for (n, pair) in top[2..top.len() - 1].chunks(2).enumerate() {
            let (moof, mdat) = (&pair[0], &pair[1]);
            assert_eq!(be(b, moof.child(b"mfhd").body.start + 4, 4), n as u64 + 1, "the fragments are counted");
            let traf = moof.child(b"traf");
            assert_eq!(be(b, traf.child(b"tfhd").body.start, 4), 0x02_0000, "the data is counted from the moof");
            let time = be(b, traf.child(b"tfdt").body.start + 4, 8);
            assert_eq!(time, end, "a fragment begins where the one before ended");
            let trun = traf.child(b"trun");
            let at = trun.body.start;
            assert_eq!(be(b, at, 4), 0x0701);
            let count = be(b, at + 4, 4) as usize;
            let mut data = moof.at + be(b, at + 8, 4) as usize;
            assert_eq!(data, mdat.body.start, "the data begins at the mdat's");
            let mut t = time;
            for i in 0..count {
                let (d, len, flags) = (be(b, at + 12 + i * 12, 4), be(b, at + 16 + i * 12, 4) as usize, be(b, at + 20 + i * 12, 4) as u32);
                assert!(d >= 1 && (flags == SYNC || flags == NOT_SYNC));
                let picture = &b[data..data + len];
                let mut k = 0;
                while codec != "av01" && k < picture.len() {
                    let l = u32::from_be_bytes(picture[k..k + 4].try_into().unwrap()) as usize;
                    assert!(l > 0 && k + 4 + l <= picture.len());
                    k += 4 + l;
                }
                blocks.push((t as i64, flags == SYNC, picture.to_vec()));
                t += d;
                data += len;
            }
            assert_eq!(data, mdat.body.end, "the samples fill their mdat");
            assert!(blocks[blocks.len() - count].1, "a fragment begins with a key frame");
            fragments.push((time, moof.at as u64));
            end = t;
        }
        assert_eq!(duration, end, "the duration is the end of the last picture");
        // mfra: a place for every fragment, and its own size at its end.
        let mfra = top.last().unwrap();
        let tfra = mfra.child(b"tfra");
        let count = be(b, tfra.body.start + 12, 4) as usize;
        let listed: Vec<(u64, u64)> = (0..count).map(|i| (be(b, tfra.body.start + 16 + i * 19, 8), be(b, tfra.body.start + 24 + i * 19, 8))).collect();
        assert_eq!(listed, fragments);
        assert_eq!(be(b, mfra.child(b"mfro").body.start + 4, 4) as usize, mfra.body.end - mfra.at);
        Read { codec, private: b[config.body.clone()].to_vec(), size, duration: duration as f64, date_ms, cues: fragments.iter().map(|f| f.0).collect(), blocks }
    }

    #[tokio::test]
    async fn an_export_in_the_xprotect_format_is_downloaded_with_the_player_when_one_is_there() {
        assert_eq!(Format::parse("xprotect", None), Ok(Format::XProtect));
        assert_eq!((Format::XProtect.word(), Format::XProtect.said()), ("xprotect", "XProtect format".to_string()));
        let b = bench(Default::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let client = crate::xprotect::tests::smart_client_stand_in();
        b.store.set_setting(xprotect::SETTING, &client.to_string_lossy());
        let files: [(&str, &[u8]); 2] = [("Client Files/Data/a/1.blk", b"block"), ("Client Files/Exported Project.scp", b"project")];
        let options = xprotect::Options { sign: true, protected: true, no_re_export: true, player: true };
        let job = exports.plant_xprotect("ann", options, &files);
        assert_eq!(job.said(), "XProtect format, signed, with a password, re-export prevented, with the Smart Client Player");
        // The Player's files are read when the export is ready, not when the first download asks for it.
        assert!(!exports.player.read());
        exports.warm(&job);
        assert!(exports.player.read());
        assert!(exports.video_file(&job).is_none());
        let kept = job.sidecar();
        assert_eq!(kept["xprotect"], json!({ "sign": true, "noReExport": true, "player": true, "protected": true }));
        assert_eq!(Job::kept(&kept).unwrap().xprotect, Some(options));

        let zip = |exports: &Arc<Exports>, job: &Arc<Job>| {
            let (exports, job) = (exports.clone(), job.clone());
            async move {
                let mut reading = exports.read("ann", &job).await.unwrap();
                let (mut all, length) = (vec![], reading.length());
                while let Some(piece) = reading.piece().await {
                    all.extend_from_slice(&piece.unwrap());
                }
                assert_eq!(all.len() as u64, length);
                unzip(&all)
            }
        };
        let with = zip(&exports, &job).await;
        let names: Vec<&str> = with.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["export.txt", "Client Files/Data/a/1.blk", "Client Files/Exported Project.scp", "SmartClient-Player.exe", "Client Files/Client/Client.exe", "Client Files/Client/Player/SmartClient-Player.exe", "Client Files/Client/Resources/a b.txt", "Client Files/Client/Resources/plugin/z.dll", "autorun.inf"]);
        assert!(with[1].1 == b"block" && with[3].1 == b"player" && with[8].1.starts_with(b"[autorun]\r\nopen=SmartClient-Player.exe\r\n"));
        let note = String::from_utf8(with[0].1.clone()).unwrap();
        assert!(note.contains("Format: XProtect format (Milestone's database), written by Milestone's library, signed, with a password, re-export prevented\r\n") && note.contains("The Smart Client Player is in this download"), "{note}");

        // A password is in nothing that is kept, said or printed of an order or its job.
        let token: UserToken = Arc::new(|_| Box::pin(async { Ok("user-token".to_string()) }));
        let order = Order { format: Format::XProtect, xprotect: Some(XProtect { options, login: Some(xprotect::Login { token, password: Some(zeroize::Zeroizing::new("Kept-Nowhere-7731".to_string())) }) }), ..one(CAMERA, "Gate", 10_000, 12_500) };
        let secret = exports.planted("ann", &order);
        for text in [secret.sidecar().to_string(), secret.note(true), secret.said(), secret.json().to_string(), format!("{order:?}")] {
            assert!(!text.contains("Kept-Nowhere-7731"), "{text}");
        }
        // A time-lapse is not written in this format.
        let lapse = Some(Timelapse { sampling: crate::lapse::Lapse { every_ms: 60_000, mode: crate::lapse::Mode::Continuous, daily: None }, fps: 10 });
        let refused = exports.start("ann", own(&b.live.recorders), Order { lapse, ..order }).err().unwrap();
        assert_eq!(refused.sentence, XPROTECT_NO_LAPSE);

        // The Smart Client is gone: the export is handed out without the Player, and says so.
        std::fs::remove_dir_all(&client).unwrap();
        let without = zip(&exports, &job).await;
        assert_eq!(without.len(), 3);
        assert!(String::from_utf8(without[0].1.clone()).unwrap().contains("The Smart Client Player is not in this download"));
        // Asked without the Player: nothing of it is said.
        let plain = exports.plant_xprotect("ann", xprotect::Options::default(), &files);
        assert!(plain.note(false).contains("Open it with XProtect Smart Client") && !plain.note(false).contains("is not in this download"), "{}", plain.note(false));
        let _ = std::fs::remove_dir_all(folder);
    }

    /// The files of a ZIP, each checked: the local header matches the central list, the CRC
    /// matches the data, and the list ends where the end record says (ZIP64 included).
    pub fn unzip(b: &[u8]) -> Vec<(String, Vec<u8>)> {
        let n = |at: usize, k: usize| b[at..at + k].iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
        let mut end = b.len() - 22;
        while n(end, 4) != 0x0605_4b50 {
            end -= 1;
        }
        let (mut count, mut list_size, mut list_at) = (n(end + 10, 2), n(end + 12, 4), n(end + 16, 4));
        if list_at == 0xFFFF_FFFF || count == 0xFFFF {
            let locator = end - 20;
            assert_eq!(n(locator, 4), 0x0706_4b50);
            let record = n(locator + 8, 8) as usize;
            assert_eq!(n(record, 4), 0x0606_4b50);
            (count, list_size, list_at) = (n(record + 32, 8), n(record + 40, 8), n(record + 48, 8));
        }
        let mut out = vec![];
        let mut at = list_at as usize;
        for _ in 0..count {
            assert_eq!(n(at, 4), 0x0201_4b50);
            let (method, crc, small, name_len, extra_len, offset) = (n(at + 10, 2), n(at + 16, 4) as u32, n(at + 24, 4), n(at + 28, 2) as usize, n(at + 30, 2) as usize, n(at + 42, 4));
            let name = String::from_utf8(b[at + 46..at + 46 + name_len].to_vec()).unwrap();
            let mut extra = at + 46 + name_len + 4;
            let size = if small == 0xFFFF_FFFF { let v = n(extra, 8); extra += 16; v } else { small };
            let offset = if offset == 0xFFFF_FFFF { n(extra, 8) } else { offset } as usize;
            assert_eq!((method, n(offset, 4)), (0, 0x0403_4b50), "{name}: stored, and its local header where the list says");
            let (local_name_len, local_extra) = (n(offset + 26, 2) as usize, n(offset + 28, 2) as usize);
            assert_eq!((&b[offset + 30..offset + 30 + local_name_len], n(offset + 14, 4) as u32), (name.as_bytes(), crc));
            let data = &b[offset + 30 + local_name_len + local_extra..][..size as usize];
            let mut sum = flate2::Crc::new();
            sum.update(data);
            assert_eq!(sum.sum(), crc, "{name}: the CRC of its data");
            out.push((name, data.to_vec()));
            at += 46 + name_len + extra_len;
        }
        assert_eq!(at as u64, list_at + list_size);
        out
    }

    fn sha(data: &[u8]) -> String {
        hex(ring::digest::digest(&ring::digest::SHA256, data).as_ref())
    }

    #[test]
    fn an_mp4_file_reads_back_as_it_was_written_and_a_gap_shows_the_last_picture() {
        let mut mp4 = Mux::Mp4(Mp4::default());
        let start = 1_796_900_000_000;
        let groups: Vec<Vec<Shot>> = vec![h264_group(start, 5, 40), h264_group(start + 1000, 5, 40), h264_group(start + 62_000, 3, 40)];
        let pieces: Vec<Vec<u8>> = groups.iter().enumerate().map(|(i, g)| mp4.group(Codec::H264, g, groups.get(i + 1).map(|n| n[0].0)).unwrap()).collect();
        let mut file = pieces.concat();
        let promised = mp4.takes();
        let (tail, patches) = mp4.finish().unwrap();
        file.extend(tail);
        for (at, bytes) in patches {
            file[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
        }
        assert_eq!(file.len() as u64, promised, "the end takes what it said it would");
        let read = read_mp4(&file);
        assert_eq!((read.codec.as_str(), read.size, read.date_ms / 1000), ("avc1", (1280, 720), start / 1000));
        let mut sets = Sets::default();
        sets.take(&h264_key(1280, 720, 400), Codec::H264);
        assert_eq!(read.private, sets.build(Codec::H264).unwrap().description());
        assert_eq!(read.blocks.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 40, 80, 120, 160, 1000, 1040, 1080, 1120, 1160, 62_000, 62_040, 62_080]);
        assert_eq!(read.blocks.iter().filter(|b| b.1).map(|b| b.0 as u64).collect::<Vec<_>>(), read.cues);
        // The last picture before the gap lasts until the recordings go on; the very last one a usual step.
        assert_eq!(read.duration, 62_120.0);
        assert_eq!(read.blocks[0].2, length_prefixed(&h264_key(1280, 720, 400)));
        assert_eq!((mp4.pictures(), read.cues), (13, vec![0, 1000, 62_000]));
    }

    #[test]
    fn an_mp4_file_of_h265_has_the_hev1_entry_with_its_hvcc_record() {
        let (vps, sps, pps) = (h265_vps(), h265_sps(1920, 1080), h265_pps());
        let idr = [0x26u8, 0x01, 0xAF, 0x11, 0x22, 0x80];
        let trail = [0x02u8, 0x01, 0xD0, 0x33, 0x80];
        let first = annex_b(&[&vps, &sps, &pps, &idr]);
        let mut mp4 = Mp4::default();
        let one = mp4.group(Codec::H265, &[(5000, true, first.clone().into()), (5033, false, annex_b(&[&trail]).into())], Some(6000)).unwrap();
        let two = mp4.group(Codec::H265, &[(6000, true, annex_b(&[&idr]).into())], None).unwrap();
        let mut file = [one, two].concat();
        let (tail, patches) = mp4.finish().unwrap();
        file.extend(tail);
        for (at, bytes) in patches {
            file[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
        }
        let read = read_mp4(&file);
        let mut sets = Sets::default();
        sets.take(&first, Codec::H265);
        assert_eq!((read.codec.as_str(), read.size, read.private), ("hev1", (1920, 1080), sets.build(Codec::H265).unwrap().description()));
        assert_eq!(read.blocks.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(0, true), (33, false), (1000, true)]);
        assert_eq!(read.blocks[2].2, read.blocks[0].2, "the key frame without parameter sets got them");
    }

    #[test]
    fn a_stored_zip_is_laid_out_around_the_files_and_uses_zip64_where_the_old_fields_end() {
        use crate::api::support::{stored_layout, Stored};
        let files: Vec<(&str, Vec<u8>)> = vec![("export.txt", b"note".to_vec()), ("Front door/Front door 2026-12-10 10.00.00.000.jpg", vec![7u8; 3000]), ("Gate.mp4", (0..5000u32).map(|i| i as u8).collect())];
        let entries: Vec<Stored> = files.iter().map(|(name, data)| { let mut c = flate2::Crc::new(); c.update(data); Stored { name: name.to_string(), size: data.len() as u64, crc: c.sum() } }).collect();
        let (heads, end) = stored_layout(&entries, (0, 0x5B8A));
        let zip: Vec<u8> = heads.iter().zip(&files).flat_map(|(h, (_, d))| [h.clone(), d.clone()].concat()).chain(end).collect();
        assert_eq!(unzip(&zip), files.iter().map(|(n, d)| (n.to_string(), d.clone())).collect::<Vec<_>>());
        // A file of 5 GB: its sizes are in a ZIP64 field, and so is the place of what follows it and of the list.
        let big = vec![Stored { name: "a.mp4".into(), size: 5 << 30, crc: 1 }, Stored { name: "b.mp4".into(), size: 10, crc: 2 }];
        let (heads, end) = stored_layout(&big, (0, 0));
        assert_eq!((&heads[0][18..26], u16::from_le_bytes([heads[0][28], heads[0][29]])), (&[0xFF; 8][..], 20), "the local header of the large one");
        assert_eq!(u64::from_le_bytes(heads[0][39..47].try_into().unwrap()), 5 << 30);
        assert_eq!(heads[1].len(), 30 + 5, "the small one needs no ZIP64 field");
        let second = end.windows(4).enumerate().filter(|(_, w)| *w == [0x50, 0x4b, 0x01, 0x02]).nth(1).unwrap().0;
        assert_eq!(&end[second + 42..second + 46], &[0xFF; 4], "the place of the second is past 4 GB");
        assert!(end.windows(4).any(|w| w == [0x50, 0x4b, 0x06, 0x06]) && end.windows(4).any(|w| w == [0x50, 0x4b, 0x06, 0x07]), "the ZIP64 end record and its locator");
    }

    async fn download(exports: &Arc<Exports>, who: &str, job: &Arc<Job>) -> Vec<u8> {
        all_of(exports.read(who, job).await.expect("a download")).await
    }

    /// The sound track of a file: what its codec is called, and its frames as (begin in samples, samples, bytes).
    fn sound_of_mp4(b: &[u8]) -> (String, Vec<(u64, u64, Vec<u8>)>) {
        let top = boxes(b, 0..b.len());
        let traks: Vec<&Mp4Box> = top[1].children.iter().filter(|c| &c.kind == b"trak").collect();
        assert_eq!((traks.len(), be(b, top[1].child(b"mvhd").body.end - 4, 4)), (2, 3));
        let mdia = traks[1].child(b"mdia");
        let entry = &mdia.child(b"minf").child(b"stbl").child(b"stsd").body;
        let kind = String::from_utf8(b[entry.start + 12..entry.start + 16].to_vec()).unwrap();
        let mut frames = vec![];
        for pair in top[2..top.len() - 1].chunks(2) {
            let trafs: Vec<&Mp4Box> = pair[0].children.iter().filter(|c| &c.kind == b"traf").collect();
            let Some(traf) = trafs.iter().find(|t| be(b, t.child(b"tfhd").body.start + 4, 4) == 2) else { continue };
            let (mut at, run) = (be(b, traf.child(b"tfdt").body.start + 4, 8), traf.child(b"trun").body.start);
            let mut data = pair[0].at + be(b, run + 8, 4) as usize;
            for i in 0..be(b, run + 4, 4) as usize {
                let (samples, length) = (be(b, run + 12 + i * 8, 4), be(b, run + 16 + i * 8, 4) as usize);
                frames.push((at, samples, b[data..data + length].to_vec()));
                at += samples;
                data += length;
            }
            assert_eq!(data, pair[1].body.end, "the sound ends its mdat");
        }
        let end = frames.last().map_or(0, |f| f.0 + f.1);
        assert_eq!(be(b, mdia.child(b"mdhd").body.start + 24, 8), end, "the length of the track in samples");
        (kind, frames)
    }

    #[test]
    fn sound_is_a_second_track_of_both_kinds_of_file_at_the_time_of_the_pictures() {
        use crate::soundtrack::tests::{aac, packet};
        let start = 1_796_900_000_000u64;
        let groups: Vec<Vec<Shot>> = [0, 1000, 5000].map(|at| h264_group(start as i64 + at, 5, 40)).into();
        // Sound in the first second and, after the pause, from a quarter of a second into the last group.
        let spoken: Vec<imageserver::Sound> = (0..50).map(|i| packet(start + i * 20)).chain((0..10).map(|i| packet(start + 5250 + i * 20))).collect();
        for (format, sounds, codec) in [(Format::Mp4, spoken.clone(), "fLaC"), (Format::Mkv, spoken, "A_FLAC"), (Format::Mp4, vec![aac(start, &[1, 2, 3])], "mp4a"), (Format::Mkv, vec![aac(start, &[1, 2, 3])], "A_AAC")] {
            let mut mux = format.mux("Gate");
            *mux.sound() = Some(Track::of(&sounds[0]).unwrap());
            let mut file = vec![];
            for (i, group) in groups.iter().enumerate() {
                let next = groups.get(i + 1).map(|n| n[0].0);
                let of_group: Vec<_> = sounds.iter().filter(|s| s.timestamp_ms as i64 >= group[0].0 && next.is_none_or(|n| (s.timestamp_ms as i64) < n)).cloned().collect();
                // A group that is taken back leaves nothing of its sound behind.
                let mark = mux.mark();
                mux.hear(&of_group, None);
                mux.group(Codec::H264, group, next).unwrap();
                mux.rewind(mark);
                mux.hear(&of_group, None);
                file.extend(mux.group(Codec::H264, group, next).unwrap());
            }
            let (tail, patches) = mux.finish().unwrap();
            file.extend(tail);
            for (at, bytes) in patches {
                file[at as usize..at as usize + bytes.len()].copy_from_slice(&bytes);
            }
            let (rate, kind, frames) = if format == Format::Mp4 {
                let (kind, frames) = sound_of_mp4(&file);
                (if codec == "fLaC" { 8000 } else { 48_000 }, kind, frames.into_iter().map(|f| (f.0, f.2)).collect::<Vec<_>>())
            } else {
                let segment = &walk(&file, 0..file.len())[1];
                let track = segment.child(TRACKS).all(0xAE)[1].clone();
                assert_eq!((track.child(0xD7).number(&file), track.child(0x83).number(&file)), (2, 2));
                let mut frames = vec![];
                for cluster in segment.all(CLUSTER) {
                    for block in cluster.all(0xA3) {
                        let d = &file[block.data.clone()];
                        if d[0] == 0x82 {
                            frames.push(((cluster.child(0xE7).number(&file) as i64 + i64::from(i16::from_be_bytes([d[1], d[2]]))) as u64, d[4..].to_vec()));
                        }
                    }
                }
                (1000, String::from_utf8(file[track.child(0x86).data.clone()].to_vec()).unwrap(), frames)
            };
            assert_eq!(kind, codec);
            if codec.ends_with("AAC") || codec == "mp4a" {
                assert_eq!(frames[0], (0, vec![1, 2, 3]));
                continue;
            }
            assert!(frames.iter().all(|f| f.1[..2] == [0xFF, 0xF9]));
            let loud: Vec<u64> = frames.iter().filter(|f| f.1.len() > 30).map(|f| f.0 * 1000 / rate).collect();
            assert_eq!(loud, [0, 512, 5250], "{format:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_sound_of_a_camera_goes_into_its_file_and_what_keeps_it_out_is_said() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let order = |sound: Result<String, String>| Order { format: Format::Mp4, sound: [(CAMERA.to_string(), sound)].into(), ..one(CAMERA, "Front door", 10_000, 13_500) };
        let job = exports.start("ann", own(&b.live.recorders), order(Ok(crate::live::tests::MICROPHONE.into()))).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str(), status.heard.clone()), ("done", "", vec![0]));
        let (kind, frames) = sound_of_mp4(&file_of(&exports, &job, 0));
        // Two samples at every one of the four times, made whole to the least a frame has, and silence between them.
        assert_eq!((kind.as_str(), frames.iter().map(|f| f.0).filter(|at| at % 8000 == 0).collect::<Vec<_>>()), ("fLaC", vec![0, 8000, 16_000, 24_000]));
        assert!(job.note(false).contains("Sound: of the microphones of Front door\r\n"), "{}", job.note(false));
        assert_eq!(job.microphones(), [(crate::live::tests::MICROPHONE.to_string(), "Front door".to_string())]);
        until("the entry is written", || b.store.audit_page("Export created", 0, 10).1 > 0).await;
        assert!(b.store.audit_page("Export created", 0, 10).0[0].detail.starts_with("Front door: MP4 with sound, recordings from "));
        // After a restart the export still knows whose sound it has.
        assert_eq!(Job::kept(&job.sidecar()).unwrap().microphones(), job.microphones());

        // Without it the video is exported all the same: not allowed, or a microphone that cannot be read.
        for (sound, why) in [(Err("Not allowed.".to_string()), "Front door has no sound: Not allowed."), (Ok(Uuid::new_v4().to_string()), "Front door has no sound: ")] {
            let job = exports.start("ann", own(&b.live.recorders), order(sound)).map_err(|r| r.sentence).unwrap();
            let status = finished(&job).await;
            assert!(status.state == "done" && status.text.starts_with(why) && status.heard.is_empty(), "{status:?}");
            assert_eq!(read_mp4(&file_of(&exports, &job, 0)).blocks.len(), 20);
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn hours_of_sound_between_two_pictures_are_written_in_pieces_and_never_stop_the_video() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| (s.recorded, s.heard) = (vec![10_000, 200_000], (10..=200).map(|i| i * 1000).collect()));
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let order = |format: Format, from: i64, to: i64| Order { format, sound: [(CAMERA.to_string(), Ok(crate::live::tests::MICROPHONE.to_string()))].into(), ..one(CAMERA, "Front door", from, to) };
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        for format in [Format::Mp4, Format::Mkv] {
            let job = exports.start("ann", own(&b.live.recorders), order(format, 10_000, 200_500)).map_err(|r| r.sentence).unwrap();
            let status = finished(&job).await;
            assert_eq!((status.state, status.text.as_str(), status.heard.clone(), status.pictures), ("done", "", vec![0], 10));
            let file = file_of(&exports, &job, 0);
            if format == Format::Mp4 {
                let (_, frames) = sound_of_mp4(&file);
                assert!(frames.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0), "no holes");
                let loud: Vec<u64> = frames.iter().filter(|f| f.2.len() > 30).map(|f| f.0).collect();
                assert_eq!(loud, (0..=190).map(|s| s * 8000).collect::<Vec<u64>>());
                // Two groups of pictures, and the three minutes between them in pieces of at most one.
                assert_eq!(boxes(&file, 0..file.len()).iter().filter(|x| &x.kind == b"moof").count(), 5);
            } else {
                let segment = &walk(&file, 0..file.len())[1];
                let loud = segment.all(CLUSTER).iter().flat_map(|c| c.all(0xA3)).filter(|x| file[x.data.start] == 0x82 && x.data.len() > 34).count();
                assert_eq!(loud, 191);
            }
        }
        // A microphone that stops long before the next pictures: the silence up to them stands before them, at its own times.
        b.fake.set(|s| (s.recorded, s.heard) = (vec![10_000, 200_000, 201_000], vec![10_000, 11_000, 12_000]));
        let job = exports.start("ann", own(&b.live.recorders), order(Format::Mkv, 10_000, 201_500)).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&job).await.heard, [0]);
        let file = file_of(&exports, &job, 0);
        let mut times: Vec<i64> = vec![];
        for cluster in walk(&file, 0..file.len())[1].all(CLUSTER) {
            let began = cluster.child(0xE7).number(&file) as i64;
            times.extend(cluster.all(0xA3).iter().map(|x| &file[x.data.clone()]).filter(|d| d[0] == 0x82).map(|d| began + i64::from(i16::from_be_bytes([d[1], d[2]]))));
        }
        assert!(times.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] < 600) && times.last().is_some_and(|t| *t > 189_000), "{times:?}");
        b.fake.set(|s| (s.recorded, s.heard) = (vec![10_000, 200_000], (10..=200).map(|i| i * 1000).collect()));
        // No room for all of the sound: the video is whole all the same, and what is missing is said.
        let small = Exports::with(b.live.clone(), folder.clone(), Limits { bytes: 12_000, ..Limits::default() });
        let job = small.start("bea", own(&b.live.recorders), order(Format::Mp4, 10_000, 200_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.pictures, status.files.len(), status.heard.clone()), ("done", 10, 2, vec![0]));
        assert!(status.text.starts_with("Front door has no sound between ") && status.text.ends_with("there was no room for it."), "{}", status.text);
        // A microphone that only recorded before the pictures: the file has no sound, and nothing says it had.
        b.fake.set(|s| (s.recorded, s.heard) = (vec![100_000], vec![10_000, 11_000]));
        let job = exports.start("ann", own(&b.live.recorders), order(Format::Mp4, 10_000, 100_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.heard.clone()), ("done", vec![]));
        assert!(status.text.contains("recorded nothing while the camera recorded pictures") && job.microphones().is_empty() && !job.note(false).contains("Sound: of"), "{}", status.text);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn one_video_file_comes_with_who_why_and_its_checksum_too() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let job = exports.start("ann", own(&b.live.recorders), Order { reason: Some("Incident 42".into()), ..one(CAMERA, "Front door", 10_000, 13_500) }).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&job).await.state, "done");
        assert!(job.file_name().starts_with("Front door ") && job.file_name().ends_with(".zip"), "{}", job.file_name());
        let inside = unzip(&download(&exports, "ann", &job).await);
        assert_eq!(inside.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["export.txt", "Front door.mkv"]);
        let note = String::from_utf8(inside[0].1.clone()).unwrap();
        assert!(note.contains("Exported by: ann\r\n") && note.contains("Reason: Incident 42\r\n") && note.contains(&format!("{}  Front door.mkv\r\n", sha(&inside[1].1))), "{note}");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn several_cameras_go_into_one_zip_with_their_checksums_and_one_that_cannot_be_read_is_said_as_not_exported() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), ..Limits::default() });
        // The camera of the far recording server cannot be reached; the other two are the same camera under two names that clash.
        let cameras = vec![(CAMERA.to_string(), "Front door".to_string()), (crate::live::tests::FAR_CAMERA.to_string(), "Far camera".to_string()), (CAMERA.to_string(), "front door".to_string())];
        let job = exports.start("ann", own(&b.live.recorders), Order { cameras, from: 10_000, to: 13_500, format: Format::Mp4, reason: Some("Incident 42".into()), sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        assert_eq!(job.name, "Front door and 2 more");
        let status = finished(&job).await;
        assert_eq!(status.state, "done", "{status:?}");
        assert!(status.text.starts_with("Far camera: ") && status.text.contains("Far recorder"), "{}", status.text);
        assert_eq!(status.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Front door.mp4", "front door (2).mp4"]);
        // Named by the cameras that are in it: the one that could not be read is not.
        assert_eq!(job.exported().iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), ["Front door", "front door"]);
        assert!(job.file_name().starts_with("2 cameras ") && job.file_name().ends_with(".zip"), "{}", job.file_name());
        let package = exports.package(&job).await.unwrap();
        assert_eq!(package.kind, "application/zip");
        let zip = download(&exports, "ann", &job).await;
        assert_eq!(zip.len() as u64, package.length);
        let inside = unzip(&zip);
        assert_eq!(inside.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["export.txt", "Front door.mp4", "front door (2).mp4"]);
        let note = String::from_utf8(inside[0].1.clone()).unwrap();
        for (name, data) in &inside[1..] {
            let read = read_mp4(data);
            assert_eq!((read.blocks.len(), read.cues.len()), (20, 4));
            assert!(note.contains(&format!("{}  {name}\r\n", sha(data))), "{note}");
        }
        assert!(note.contains("Cameras: Front door, front door\r\n") && note.contains("Reason: Incident 42\r\n") && note.contains("Exported by: ann\r\n") && note.contains("Format: MP4, the cameras' own video (H.264), not coded again"), "{note}");
        // Activity names the format and the cameras; the download took everything, and the export stays for its ten minutes.
        until("the download is written down", || exports.list("ann").first().is_some_and(|j| j["downloaded"].is_i64())).await;
        assert!(folder.join(job.id.to_string()).exists());
        // The entry is written after the export says it is done.
        until("the entry is written", || b.store.audit_page("Export created", 0, 10).1 > 0).await;
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        // The camera that could not be read is not among the exported ones: it is named with why.
        assert!(created.detail.starts_with("Front door, front door: MP4, recordings from ") && created.detail.contains("; not exported: Far camera (Far recorder ") && created.detail.ends_with(&format!("on this port); SHA-256: {}, {}; reason: \"Incident 42\"", sha(&inside[1].1), sha(&inside[2].1))), "{}", created.detail);

        // Of two cameras one is left: the ZIP is named by its camera and says which one is missing; after a restart too.
        let alone = exports.start("ann", own(&b.live.recorders), Order { cameras: vec![(crate::live::tests::FAR_CAMERA.to_string(), "Far camera".to_string()), (CAMERA.to_string(), "Front door".to_string())], from: 10_000, to: 13_500, format: Format::Mp4, reason: None, sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&alone).await.state, "done");
        let note = folder.join(format!("{}.json", alone.id));
        until("the note of the export is written", || std::fs::read_to_string(&note).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| Job::kept(&v)).is_some()).await;
        let again = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let kept = again.job("ann", &alone.id.to_string()).expect("kept over a restart");
        for job in [&alone, &kept] {
            assert_eq!(job.exported(), [(CAMERA.to_string(), "Front door".to_string())]);
            assert!(job.file_name().starts_with("Front door ") && job.file_name().ends_with(".zip"), "{}", job.file_name());
        }
        let inside = unzip(&download(&again, "ann", &kept).await);
        assert_eq!(inside.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["export.txt", "Front door.mp4"]);
        let note = String::from_utf8(inside[0].1.clone()).unwrap();
        assert!(note.contains("Cameras: Front door\r\n") && note.contains("Note: Far camera: ") && note.contains(&format!("{}  Front door.mp4\r\n", sha(&inside[1].1))), "{note}");

        // Nothing of any camera: the export fails and says why for each.
        let none = exports.start("ann", own(&b.live.recorders), Order { cameras: vec![(crate::live::tests::FAR_CAMERA.to_string(), "Far camera".to_string()), (CAMERA.to_string(), "Front door".to_string())], from: 30_000, to: 40_000, format: Format::Mp4, reason: None, sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        let status = finished(&none).await;
        assert!(status.state == "failed" && status.text.starts_with("Nothing was exported. Far camera: ") && status.text.contains("Front door: This camera has no recordings between "), "{}", status.text);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_camera_that_fails_after_its_file_was_split_leaves_nothing_and_is_named_as_not_exported() {
        let b = bench(crate::live::Limits::default()).await;
        // 30 groups; the first camera asks for all of them (a `goto` and 29 `next`), the second gets eight answers and then none.
        b.fake.set(|s| (s.recorded, s.silent_after) = ((10..40).map(|i| i * 1000).collect(), Some(38)));
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        // A file of at most 4000 bytes: about four of the stand-in's groups, so both cameras are split into parts.
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { bytes: 4000, answer: Duration::from_millis(300), ..Limits::default() });
        let cameras = vec![(CAMERA.to_string(), "Front door".to_string()), (CAMERA.to_string(), "Back door".to_string())];
        let job = exports.start("ann", own(&b.live.recorders), Order { cameras, from: 10_000, to: 39_000, format: Format::Mkv, reason: None, sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!(status.state, "done", "{status:?}");
        assert!(status.files.len() >= 5);
        // Every part is named as it is closed; nothing of the camera that failed is left, in the list or on the disk.
        for (n, made) in status.files.iter().enumerate() {
            assert_eq!(made.name, format!("Front door part {}.mkv", n + 1));
        }
        assert_eq!((status.pictures, status.bytes), (29 * 5 + 1, status.files.iter().map(|f| f.size).sum::<u64>()));
        let on_disk = std::fs::read_dir(exports.files_of(job.id)).unwrap().count();
        assert_eq!(on_disk, status.files.len());
        assert_eq!(status.missed.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1]);
        assert!(status.text.starts_with("Back door: ") && status.text.contains("stopped answering in the middle"), "{}", status.text);
        // Activity names the camera that was exported, and the one that was not with why.
        for _ in 0..200 {
            if b.store.audit_page("Export created", 0, 10).1 > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.detail.starts_with("Front door: Matroska, recordings from ") && created.detail.contains("; not exported: Back door (") && created.detail.ends_with(&format!("stopped answering in the middle of the export); SHA-256: {}", status.files.iter().map(|f| f.sha256.as_str()).collect::<Vec<_>>().join(", "))), "{}", created.detail);
        assert!(!created.detail.contains("Back door, ") && !created.detail.contains("Front door, Back door"), "{}", created.detail);
        let inside = unzip(&download(&exports, "ann", &job).await);
        assert!(inside.iter().all(|(name, _)| !name.is_empty() && !name.ends_with('/')));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn an_export_that_is_downloaded_is_not_tidied_away_and_files_that_cannot_be_deleted_are_tried_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        runtime.block_on(async {
            let b = bench(crate::live::Limits::default()).await;
            let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
            let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
            let (read, held) = (exports.plant("ann", CAMERA, "Front door", b"one"), exports.plant("ann", CAMERA, "Gate", b"two"));
            let later = Utc::now() + chrono::Duration::hours(25);
            // One being downloaded stays, with its files.
            let reading = exports.read("ann", &read).await.unwrap();
            // One whose file something else holds open goes from the list, and its files go when they can.
            let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(exports.files_of(held.id).join("0")).unwrap();
            exports.tidy(later).await;
            assert!(exports.job("ann", &read.id.to_string()).is_some() && exports.job("ann", &held.id.to_string()).is_none());
            assert_eq!(*exports.left.lock().unwrap(), [held.id]);
            assert!(exports.files_of(held.id).exists());
            drop(lock);
            exports.tidy(later).await;
            assert!(exports.left.lock().unwrap().is_empty() && !exports.files_of(held.id).exists());
            drop(reading);
            let _ = std::fs::remove_dir_all(folder);
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn still_images_are_asked_for_at_every_interval_and_over_a_gap_where_the_recordings_go_on() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000, 14_000, 15_000, 60_000, 61_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), ..Limits::default() });
        let job = exports.start("ann", own(&b.live.recorders), Order { cameras: vec![(CAMERA.into(), "Front door".into())], from: 10_000, to: 61_500, format: Format::Stills { every_ms: 1000 }, reason: None, sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str(), status.codec.as_str(), status.pictures), ("done", "", "JPEG", 8));
        // The size of the camera's pictures is read first (one group of its video), then a JPEG connection of that size, one `goto` a picture;
        // after 15 s the recording server says where the recordings go on.
        assert!(b.fake.get(|s| s.connects.iter().any(|c| c.contains("<alwaysstdjpeg>yes</alwaysstdjpeg><transcode><allframes>yes</allframes><width>1280</width><height>720</height>"))));
        assert_eq!(b.fake.get(|s| s.asked.clone()), ["goto 10000", "goto 10000", "goto 11000", "goto 12000", "goto 13000", "goto 14000", "goto 15000", "goto 16000", "goto 60000", "goto 61000"]);
        // The offset is in the name: the hour the clocks go back does not give two pictures one name.
        assert!(status.files.iter().all(|f| f.name.starts_with("Front door/Front door ") && f.name.ends_with(".jpg") && f.name[f.name.len() - 10..f.name.len() - 4].starts_with([' ']) && f.name[f.name.len() - 9..f.name.len() - 8].starts_with(['+', '-'])), "{:?}", status.files[0].name);
        let inside = unzip(&download(&exports, "ann", &job).await);
        assert_eq!(inside.len(), 9);
        assert!(inside[1..].iter().all(|(_, data)| data.starts_with(&[0xFF, 0xD8])));
        assert!(String::from_utf8(inside[0].1.clone()).unwrap().contains("Format: still images (JPEG), one every 1 s, converted by the recording server"));
        // There may be thousands of them: their checksums are in `export.txt` only.
        until("the entry is written", || b.store.audit_page("Export created", 0, 10).1 > 0).await;
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.detail.ends_with(&size_text(status.bytes)), "{}", created.detail);

        // So many still images in an export, and no more.
        let few = Exports::with(b.live.clone(), folder.join("few"), Limits { stills: 3, ..Limits::default() });
        let job = few.start("ann", own(&b.live.recorders), Order { cameras: vec![(CAMERA.into(), "Front door".into())], from: 10_000, to: 61_500, format: Format::Stills { every_ms: 1000 }, reason: None, sound: Default::default(), lapse: None, xprotect: None }).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str(), status.files.len()), ("done", "The export stopped at 3 still images: an export holds at most 3 still images.", 3));
        until("the entry is written", || b.store.audit_page("Export created", 0, 10).1 > 1).await;
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.detail.ends_with("; note: The export stopped at 3 still images: an export holds at most 3 still images"), "{}", created.detail);
        // The first camera has all of its pictures and the second has none: it is named once, as not exported.
        let cameras = vec![(CAMERA.into(), "Front door".into()), (CAMERA.into(), "Yard".into())];
        let job = few.start("ann", own(&b.live.recorders), Order { cameras, format: Format::Stills { every_ms: 1000 }, ..one(CAMERA, "Front door", 10_000, 12_500) }).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.files.len()), ("done", 3), "{status:?}");
        until("the entry is written", || b.store.audit_page("Export created", 0, 10).1 > 2).await;
        let created = &b.store.audit_page("Export created", 0, 10).0[0];
        assert!(created.detail.ends_with("; not exported: Yard (an export holds at most 3 still images)"), "{}", created.detail);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_connection_that_breaks_while_pictures_are_read_is_opened_again() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), per_user: 10, ..Limits::default() });
        let video = one(CAMERA, "Front door", 10_000, 12_500);
        let stills = Order { format: Format::Stills { every_ms: 1000 }, ..one(CAMERA, "Front door", 10_000, 12_500) };
        for (order, pictures) in [(video, 15), (stills, 3), (lapsed(Format::Mkv, 10_000, 12_500, 1000), 3)] {
            // The second and the third request find their connection closed.
            b.fake.set(|s| (s.asked, s.broken_at) = (vec![], vec![2, 3]));
            let job = exports.start("ann", own(&b.live.recorders), order).map_err(|r| r.sentence).unwrap();
            let status = finished(&job).await;
            assert_eq!((status.state, status.text.as_str(), status.pictures), ("done", "", pictures), "{status:?}");
            assert!(b.fake.get(|s| s.asked.len() > 3), "the broken requests were asked again");
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    // ---------- time-lapse

    fn lapsed(format: Format, from: i64, to: i64, every_ms: i64) -> Order {
        let sampling = lapse::Lapse { every_ms, mode: lapse::Mode::Continuous, daily: None };
        Order { format, lapse: Some(Timelapse { sampling, fps: 10 }), ..one(CAMERA, "Front door", from, to) }
    }

    async fn entry(b: &crate::live::tests::Bench, action: &str) -> String {
        for _ in 0..200 {
            if b.store.audit_page(action, 0, 10).1 > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        b.store.audit_page(action, 0, 10).0[0].detail.clone()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_time_lapse_has_one_key_frame_a_moment_at_the_times_of_the_film() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000, 14_000, 15_000, 60_000, 61_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), per_user: 10, ..Limits::default() });
        for format in [Format::Mkv, Format::Mp4] {
            // Sound asked for is not part of a time-lapse.
            let order = Order { sound: [(CAMERA.to_string(), Err("no microphone".to_string()))].into(), ..lapsed(format, 10_000, 61_500, 2000) };
            let job = exports.start("ann", own(&b.live.recorders), order).map_err(|r| r.sentence).unwrap();
            let status = finished(&job).await;
            assert_eq!((status.state, status.text.as_str(), status.pictures, status.files.len()), ("done", "", 4, 1), "{status:?}");
            let bytes = file_of(&exports, &job, 0);
            let read = if format == Format::Mkv { read_back(&bytes) } else { read_mp4(&bytes) };
            assert_eq!(read.blocks.iter().map(|b| (b.0, b.1)).collect::<Vec<_>>(), [(0, true), (100, true), (200, true), (300, true)]);
            assert_eq!((read.duration, read.date_ms), (400.0, 10_000), "{format:?}");
            // The pictures are in one fragment, not one each: a browser asks for every fragment before it plays.
            if format == Format::Mp4 {
                assert_eq!(bytes.windows(4).filter(|w| w == b"moof").count(), 1);
            }
            let note = job.note(false);
            assert!(note.contains("time-lapse: a picture every 2 seconds, 10 pictures a second") && !note.contains("Sound") && !note.contains("no microphone"), "{note}");
            assert_eq!(job.json()["lapse"], json!({ "every": 2, "mode": "continuous", "most": null, "daily": null, "fps": 10 }));
        }
        assert!(entry(&b, "Export created").await.contains("time-lapse: a picture every 2 seconds"));

        // Two moments in one group of pictures: one picture, which lasts longer.
        let job = exports.start("ann", own(&b.live.recorders), lapsed(Format::Mp4, 10_000, 11_500, 500)).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&job).await.state, "done");
        let read = read_mp4(&file_of(&exports, &job, 0));
        assert_eq!((read.blocks.iter().map(|b| b.0).collect::<Vec<_>>(), read.duration), (vec![0, 200], 300.0));

        // A span of two days has marks of 7.2 s: a moment before the recording of its mark takes the picture that follows.
        b.fake.set(|s| s.recorded = vec![10_000, 3_613_000]);
        let job = exports.start("ann", own(&b.live.recorders), lapsed(Format::Mkv, 10_000, 172_810_000, 3_600_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.pictures), ("done", 2), "{status:?}");

        // Events: the moments of one that began inside its mark follow its first picture, so none of it is missed.
        b.fake.set(|s| s.recorded = vec![10_000, 3_613_000, 3_615_000, 3_617_000]);
        let mut order = lapsed(Format::Mkv, 10_000, 172_810_000, 2000);
        order.lapse.as_mut().unwrap().sampling.mode = lapse::Mode::Events { most: 5 };
        let job = exports.start("ann", own(&b.live.recorders), order).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.pictures), ("done", 4), "{status:?}");

        // More moments than a time-lapse holds: nothing is exported.
        b.fake.set(|s| s.recorded = (10..21).map(|n| n * 1000).collect());
        let job = exports.start("ann", own(&b.live.recorders), lapsed(Format::Mp4, 10_000, 25_000, 1)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.text.as_str(), status.files.len()), ("failed", lapse::TOO_MANY, 0));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_time_lapse_larger_than_a_file_is_split_into_parts() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000, 13_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(500), bytes: 1800, ..Limits::default() });
        let job = exports.start("ann", own(&b.live.recorders), lapsed(Format::Mkv, 10_000, 13_500, 1000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert_eq!((status.state, status.pictures), ("done", 4), "{status:?}");
        assert!(status.files.len() > 1 && status.files.iter().enumerate().all(|(n, f)| f.name == format!("Front door part {}.mkv", n + 1)), "{:?}", status.files);
        let pictures: usize = (0..status.files.len()).map(|n| read_back(&file_of(&exports, &job, n)).blocks.len()).sum();
        assert_eq!(pictures, 4);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_time_lapse_is_video_of_at_most_31_days_and_one_kept_without_it_is_read() {
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let now = Utc::now().timestamp_millis();
        let refused = |order: Order| exports.start("ann", own(&b.live.recorders), order).err().map(|r| r.sentence).unwrap();
        assert_eq!(refused(lapsed(Format::Stills { every_ms: 1000 }, now - 60_000, now, 600_000)), "Still images have their own interval.");
        assert_eq!(refused(lapsed(Format::Mp4, now - 31 * 86_400_000 - 1000, now, 600_000)), "A time-lapse holds at most 31 days. Choose a shorter span.");

        let planted = exports.plant("ann", CAMERA, "Gate", b"a film");
        let mut note = planted.sidecar();
        assert_eq!(Job::kept(&note).unwrap().lapse, None);
        note.as_object_mut().unwrap().remove("lapse");
        assert!(Job::kept(&note).is_some_and(|j| j.lapse.is_none()));
        let timelapse = lapsed(Format::Mp4, 0, 1, 600_000).lapse;
        note["lapse"] = json!(timelapse);
        assert_eq!(Job::kept(&note).unwrap().lapse, timelapse);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_pictures_of_a_time_lapse_keep_their_times_where_moments_brought_no_new_one() {
        // Three key frames in one fragment, the third four moments after the second: a video's group would be spread evenly.
        let shots: Vec<Shot> = [0, 100, 500].iter().map(|t| (*t, true, Bytes::from(h264_key(1280, 720, 400)))).collect();
        for format in [Format::Mkv, Format::Mp4] {
            let mut mux = format.mux("Gate");
            mux.paced(100);
            let mut bytes = mux.group(Codec::H264, &shots, Some(600)).unwrap();
            mux.paced(100); // as `reel` does: a Matroska file ends one step after its last picture
            if let Some((tail, patches)) = mux.finish() {
                bytes.extend(tail);
                for (at, patch) in patches {
                    bytes[at as usize..at as usize + patch.len()].copy_from_slice(&patch);
                }
            }
            let read = if format == Format::Mkv { read_back(&bytes) } else { read_mp4(&bytes) };
            assert_eq!((read.blocks.iter().map(|b| b.0).collect::<Vec<_>>(), read.duration), (vec![0, 100, 500], 600.0), "{format:?}");
        }
    }

    #[test]
    fn a_picture_of_a_gap_or_one_taken_before_is_not_taken_again() {
        let job = Job::new("ann", &one(CAMERA, "Gate", 100_000, 200_000));
        // Asked for 150 s with marks of 1 s: a group that ends 3 s before is of now, one that ended earlier is of a gap.
        assert!(new_picture(&job, 150_000, 1000, 147_000, 146_000, None));
        assert!(!new_picture(&job, 150_000, 1000, 146_999, 146_000, None));
        assert!(!new_picture(&job, 150_000, 1000, 150_000, 149_000, Some(149_000)));
        // Nor one from long after the moment, from after the span, or of a group that ends before it.
        assert!(!new_picture(&job, 150_000, 1000, 153_002, 153_001, None));
        assert!(!new_picture(&job, 200_000, 1000, 200_500, 200_001, None));
        assert!(!new_picture(&job, 100_000, 1000, 98_000, 97_000, None));
    }

    #[test]
    fn a_format_is_one_of_three_and_still_images_have_their_intervals() {
        assert_eq!((Format::parse("mp4", None), Format::parse("mkv", Some(5.0)), Format::parse("jpeg", None), Format::parse("jpeg", Some(60.0))), (Ok(Format::Mp4), Ok(Format::Mkv), Ok(Format::Stills { every_ms: 10_000 }), Ok(Format::Stills { every_ms: 60_000 })));
        assert!(Format::parse("avi", None).is_err() && Format::parse("jpeg", Some(2.0)).is_err() && Format::parse("jpeg", Some(1.5)).is_err() && Format::parse("jpeg", Some(f64::NAN)).is_err());
        assert_eq!(labels(&[("a".into(), "Gate".into()), ("b".into(), "gate".into()), ("c".into(), "Ga:te".into()), ("d".into(), "Gate".into()), ("e".into(), " ".into())]), ["Gate", "gate (2)", "Ga_te", "Gate (3)", "Camera"]);
    }

    #[test]
    fn a_camera_that_is_not_exported_leaves_nothing_in_the_status_not_even_its_codec() {
        let made = |size: u64| Made { name: format!("{size}.mkv"), size, sha256: String::new(), crc: 0 };
        let mut status = Status::new(0);
        (status.codec, status.pictures) = ("H.264".into(), 5);
        status.files.push(made(10));
        status.bytes = status.made();
        let before = status.before();
        // The next camera records H.265, writes a file, and then fails.
        (status.codec, status.pictures) = ("H.264, H.265".into(), 9);
        status.files.push(made(20));
        status.bytes = status.made();
        status.back_to(&before);
        assert_eq!((status.codec.as_str(), status.files.len(), status.pictures, status.bytes), ("H.264", 1, 5, 10));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_export_leaves_no_part_behind_even_when_a_write_lands_after_the_stop() {
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let job = Arc::new(Job::new("ann", &one(CAMERA, "Front door", 10_000, 11_000)));
        exports.jobs.lock().unwrap().insert(job.id, job.clone());
        let part = exports.path(job.id, "part");
        let late = part.clone();
        // A write that is on its way on a thread for blocking work when the export is stopped: it lands after the stop.
        let work = async move {
            std::fs::create_dir_all(&late).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                let _ = std::fs::create_dir_all(&late);
                std::fs::write(late.join("0"), b"late").unwrap();
            });
            futures::future::pending::<Result<String, String>>().await
        };
        let running = { let (exports, job, part) = (exports.clone(), job.clone(), part.clone()); tokio::spawn(async move { exports.ended(&job, &part, work).await }) };
        until("the export writes", || part.exists()).await;
        assert!(exports.remove("ann", &job.id.to_string()).await.unwrap().1);
        tokio::time::timeout(Duration::from_secs(10), running).await.expect("the job ends").unwrap();
        // Looked at when the late write has surely landed.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!part.exists() && exports.left.lock().unwrap().is_empty(), "the late write's part is deleted");
        // A write that lands later still (a large group on a slow disk): the next tidy deletes what it left.
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("0"), b"later still").unwrap();
        exports.tidy(Utc::now()).await;
        assert!(!part.exists(), "the tidy deletes what a later write left");
        // And keeps looking for a while, but not for ever.
        assert_eq!(exports.stopped.lock().unwrap().len(), 1);
        exports.stopped.lock().unwrap()[0].1 = std::time::Instant::now().checked_sub(WATCH_STOPPED * 2).expect("a moment long enough ago");
        exports.tidy(Utc::now()).await;
        assert!(exports.stopped.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_milestone_says_of_a_finished_export_is_in_its_entry_too() {
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        let order = Order { format: Format::XProtect, reason: Some("Incident 42".into()), xprotect: Some(XProtect { options: xprotect::Options { sign: true, ..Default::default() }, login: None }), ..one(CAMERA, "Front door", 10_000, 11_000) };
        let job = Arc::new(Job::new("ann", &order));
        exports.jobs.lock().unwrap().insert(job.id, job.clone());
        let part = exports.path(job.id, "part");
        std::fs::create_dir_all(&part).unwrap();
        // As `xprotect::run` leaves them when the library ends with a warning and a signature fault. A word of a server stays out.
        {
            let mut status = job.status.lock().unwrap();
            status.flaws = vec!["Not everything of the span was exported.".into(), "Milestone found a signature fault in the recordings.".into()];
            status.notes = vec!["Front door has no sound: Pine Annex refused the sound: password=example.".into()];
            status.notes.extend(status.flaws.clone());
        }
        exports.ended(&job, &part, async { Ok("said".to_string()) }).await;
        let created = entry(&b, "Export created").await;
        assert!(created.starts_with("Front door: XProtect format, signed, recordings from ") && created.ends_with("; note: Not everything of the span was exported. Milestone found a signature fault in the recordings; reason: \"Incident 42\""), "{created}");
        let _ = std::fs::remove_dir_all(folder);
    }

    async fn faulty() -> Result<String, String> {
        panic!("the stand-in of a fault in an export")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_job_that_panics_ends_as_failed_and_frees_its_place() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { running: 1, ..Limits::default() });
        let job = Arc::new(Job::new("ann", &one(CAMERA, "Front door", 10_000, 11_000)));
        exports.jobs.lock().unwrap().insert(job.id, job.clone());
        let part = exports.path(job.id, "part");
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("0"), b"half a file").unwrap();
        assert_eq!(exports.start("bob", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 11_000)).err().unwrap().sentence, "1 exports are being written already. Try again when one of them is done.");
        exports.ended(&job, &part, faulty()).await;
        let status = job.status.lock().unwrap().clone();
        assert_eq!((status.state, status.text.as_str(), status.ended.is_some()), ("failed", "The export stopped unexpectedly: the service ran into a fault.", true));
        assert!(!part.exists() && exports.file("ann", &job.id.to_string()).is_none());
        // Written down once, as failed; and the place for writing is free again.
        let (failed, count) = b.store.audit_page("Export failed", 0, 10);
        assert!(count == 1 && failed[0].user == "ann" && failed[0].detail.ends_with(": The export stopped unexpectedly: the service ran into a fault"), "{:?}", failed.iter().map(|f| &f.detail).collect::<Vec<_>>());
        assert_eq!(b.store.audit_page("Export created", 0, 10).1, 0);
        let next = exports.start("bob", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 11_000)).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&next).await.state, "done");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_recording_server_that_says_nothing_is_told_from_a_camera_without_recordings() {
        let none = || "This camera has no recordings.".to_string();
        let wait = Duration::from_secs(10);
        assert_eq!(silence("Recorder", wait, Some(&[]), none()), "This camera has no recordings.");
        assert_eq!(silence("Recorder", wait, Some(&[(1, 2)]), none()), "Recorder has recordings of this camera but did not send them within 10 s. It may be busy: try again in a moment.");
        assert_eq!(silence("Recorder", wait, None, none()), "Recorder did not answer the request for recordings within 10 s. It may be busy: try again in a moment.");
        // The whole way: the stand-in has nothing recorded, says nothing, and lists no recordings.
        let b = bench(crate::live::Limits::default()).await;
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(300), ..Limits::default() });
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 20_000)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert!(status.state == "failed" && status.text.starts_with("This camera has no recordings between "), "{}", status.text);
        assert!(b.fake.get(|s| s.commands.iter().any(|c| c.starts_with("SequencesGetAround "))));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn a_camera_with_a_privacy_mask_is_not_exported_and_never_asked_for_unmasked_pictures() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = vec![10_000, 11_000, 12_000]);
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits { answer: Duration::from_millis(300), ..Limits::default() });
        // Config REST names a mask: refused before the recording server is asked.
        b.fake.set(|s| s.stored = Some("<mask><methods><solid id=\"0\" removable=\"false\" /></methods><grid size=\"8x8\"><cells><cell x=\"0\" y=\"0\" methodId=\"0\" /></cells></grid></mask>".into()));
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 12_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert!(status.state == "failed" && status.text.contains(MASKED), "{}", status.text);
        assert!(b.fake.get(|s| s.connects.is_empty()));
        // Nobody can say whether it has one: refused too.
        b.live.masks.forget_all();
        b.fake.set(|s| (s.stored, s.rest_fails) = (None, true));
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 12_500)).map_err(|r| r.sentence).unwrap();
        let status = finished(&job).await;
        assert!(status.state == "failed" && status.text.contains(crate::privacy::NOT_KNOWN), "{}", status.text);
        // Without a mask it is exported, over a connection that does not say it masks pictures itself.
        b.live.masks.forget_all();
        b.fake.set(|s| s.rest_fails = false);
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 12_500)).map_err(|r| r.sentence).unwrap();
        assert_eq!(finished(&job).await.state, "done");
        assert!(b.fake.get(|s| !s.connects.is_empty() && s.connects.iter().all(|c| !c.contains("privacymask"))));
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn an_export_deleted_right_after_its_start_is_never_written() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| s.recorded = (10..40).map(|i| i * 1000).collect());
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder.clone(), Limits::default());
        // One thread: the job has not run a single step when it is deleted.
        let job = exports.start("ann", own(&b.live.recorders), one(CAMERA, "Front door", 10_000, 39_000)).map_err(|r| r.sentence).unwrap();
        assert!(exports.remove("ann", &job.id.to_string()).await.unwrap().1);
        until("the job ended", || Arc::strong_count(&job) == 1).await;
        assert_eq!(b.fake.get(|s| s.asked.len()), 0, "no recording is asked for");
        assert_ne!(job.status.lock().unwrap().state, "done");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_name_that_is_cut_does_not_end_with_a_space_or_a_dot() {
        // A folder of still images with such a name cannot be unpacked on Windows.
        assert_eq!(clean(&format!("{} . tail", "x".repeat(78))), "x".repeat(78));
        assert_eq!((clean(" Door. . "), clean(" ... ")), ("Door".to_string(), "Camera".to_string()));
    }

    #[test]
    fn a_camera_with_the_name_of_a_windows_device_gets_a_file_that_can_be_unpacked() {
        assert_eq!(["AUX", "nul", "Con.1", "COM1", "lpt9 ", "COM¹", "LPT³"].map(clean), ["_AUX", "_nul", "_Con.1", "_COM1", "_lpt9", "_COM¹", "_LPT³"]);
        assert_eq!(["Auxiliary", "COM10", "Gate COM1", "COM"].map(clean), ["Auxiliary", "COM10", "Gate COM1", "COM"]);
    }

    #[tokio::test]
    async fn a_span_the_role_may_not_play_whole_is_not_exported() {
        let b = bench(crate::live::Limits::default()).await;
        b.fake.set(|s| (s.recorded, s.locked_before) = (vec![10_000, 11_000, 12_000], 11_000));
        let folder = std::env::temp_dir().join(format!("oxc-export-{}", Uuid::new_v4().simple()));
        let exports = Exports::with(b.live.clone(), folder, Limits { answer: Duration::from_millis(500), ..Limits::default() });
        for format in [Format::Mp4, Format::Stills { every_ms: 1000 }] {
            let job = exports.start("ann", own(&b.live.recorders), Order { format, ..one(CAMERA, "Gate", 10_000, 12_500) }).map_err(|r| r.sentence).unwrap();
            let end = finished(&job).await;
            assert!(end.state == "failed" && end.text.contains("does not allow you to play all of this time"), "{} {}", end.state, end.text);
            assert!(end.files.is_empty());
        }
    }
}
