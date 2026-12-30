//! The encrypted file of a backup (docs\plans\backup-plan.md, "The file"). It knows nothing of the product.
//!
//! The magic, the length of the head, the head as JSON, then pieces of 1 MiB plain text (the last one 0 to 1 MiB),
//! each sealed with AES-256-GCM. The nonce names the piece and says whether it is the last, and the magic and head are
//! additional data of every piece: a file that was changed, cut, put in another order or added to does not open.
//! The plain text is a row of entries: length of the name, name, size, bytes.

use std::io::{Read, Write};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub const MAGIC: &[u8] = b"OXCBACKUP1\n";
/// Plain text of a piece.
const CHUNK: usize = 1 << 20;
const TAG: usize = 16;
const HEAD_AT_MOST: usize = 64 * 1024;
/// The work of PBKDF2 of a new file.
pub const ITERATIONS: u32 = 600_000;
const ITERATIONS_AT_LEAST: u32 = 100_000;
const ITERATIONS_AT_MOST: u32 = 5_000_000;
/// The manifest and the secrets are held in memory.
pub const SMALL_AT_MOST: u64 = 16 * 1024 * 1024;

pub const MANIFEST: &str = "manifest.json";
pub const SECRETS: &str = "secrets.json";
pub const DATABASE: &str = "openxclient.db";
pub const MODEL: &str = "model.onnx";
pub const STATISTICS: &str = "statistics.db";
pub const MAP: &str = "local.mbtiles";
const NAMES: [&str; 6] = [MANIFEST, SECRETS, DATABASE, MODEL, STATISTICS, MAP];

pub const WRONG: &str = "The password is wrong, or the file is damaged.";
pub const DAMAGED: &str = "The backup file is damaged.";
const NOT_ONE: &str = "This is not a backup of OpenXClient.";

#[derive(Debug, Serialize, Deserialize)]
pub struct Head {
    pub format: u32,
    pub version: String,
    pub created: String,
    pub iterations: u32,
    pub salt: String,
    pub prefix: String,
}

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn key(password: &str, salt: &[u8], iterations: u32) -> Result<LessSafeKey, String> {
    let rounds = NonZeroU32::new(iterations).ok_or(DAMAGED)?;
    let mut bytes = Zeroizing::new([0u8; 32]);
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, rounds, salt, password.as_bytes(), bytes.as_mut());
    let unbound = UnboundKey::new(&AES_256_GCM, bytes.as_ref()).map_err(|_| "The key of the backup could not be made.")?;
    Ok(LessSafeKey::new(unbound))
}

fn nonce(prefix: [u8; 7], number: u32, last: bool) -> Nonce {
    let mut bytes = [0u8; 12];
    bytes[..7].copy_from_slice(&prefix);
    bytes[7..11].copy_from_slice(&number.to_be_bytes());
    bytes[11] = u8::from(last);
    Nonce::assume_unique_for_key(bytes)
}

fn additional(head: &[u8]) -> Vec<u8> {
    [MAGIC, &(head.len() as u32).to_le_bytes()[..], head].concat()
}

// ---------- writing

pub struct Writer<W: Write> {
    out: W,
    key: LessSafeKey,
    aad: Vec<u8>,
    prefix: [u8; 7],
    number: u32,
    /// Plain text that waits for its piece to be full; secrets pass through it.
    held: Zeroizing<Vec<u8>>,
}

fn not_written(e: std::io::Error) -> String {
    format!("The backup could not be written: {e}")
}

impl<W: Write> Writer<W> {
    pub fn new(mut out: W, password: &str, version: &str, created: &str, iterations: u32) -> Result<Writer<W>, String> {
        let random = SystemRandom::new();
        let (mut salt, mut prefix) = ([0u8; 16], [0u8; 7]);
        random.fill(&mut salt).and_then(|()| random.fill(&mut prefix)).map_err(|_| "Windows gave no random numbers for the backup.")?;
        let head = Head { format: 1, version: version.into(), created: created.into(), iterations, salt: B64.encode(salt), prefix: B64.encode(prefix) };
        let head = serde_json::to_vec(&head).map_err(|e| format!("The backup could not be written: {e}"))?;
        let key = key(password, &salt, iterations)?;
        let aad = additional(&head);
        out.write_all(&aad).map_err(not_written)?;
        Ok(Writer { out, key, aad, prefix, number: 0, held: Zeroizing::new(Vec::with_capacity(CHUNK + TAG)) })
    }

    fn seal(&mut self, last: bool) -> Result<(), String> {
        let nonce = nonce(self.prefix, self.number, last);
        self.key.seal_in_place_append_tag(nonce, Aad::from(self.aad.as_slice()), &mut *self.held).map_err(|_| "The backup could not be encrypted.")?;
        self.out.write_all(&self.held).map_err(not_written)?;
        self.held.clear();
        self.number = self.number.checked_add(1).ok_or("The backup is too large.")?;
        Ok(())
    }

    /// A full piece is sealed only when more follows it, so that the last one is known to be the last.
    fn push(&mut self, mut bytes: &[u8]) -> Result<(), String> {
        while !bytes.is_empty() {
            if self.held.len() == CHUNK {
                self.seal(false)?;
            }
            let (now, later) = bytes.split_at(bytes.len().min(CHUNK - self.held.len()));
            self.held.extend_from_slice(now);
            bytes = later;
        }
        Ok(())
    }

    /// One entry of `size` bytes read from `from`; a source that has another size is an error.
    pub fn entry(&mut self, name: &str, size: u64, from: &mut impl Read, done: &AtomicU64) -> Result<(), String> {
        let length = u16::try_from(name.len()).map_err(|_| "The name of an entry is too long.")?;
        self.push(&length.to_le_bytes())?;
        self.push(name.as_bytes())?;
        self.push(&size.to_le_bytes())?;
        let mut buffer = Zeroizing::new(vec![0u8; 256 * 1024]);
        let mut left = size;
        while left > 0 {
            let want = buffer.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            let got = from.read(&mut buffer[..want]).map_err(|e| format!("{name} could not be read: {e}"))?;
            if got == 0 {
                return Err(format!("{name} became shorter while it was read."));
            }
            self.push(&buffer[..got])?;
            left -= got as u64;
            done.fetch_add(got as u64, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<W, String> {
        self.seal(true)?;
        self.out.flush().map_err(not_written)?;
        Ok(self.out)
    }
}

// ---------- reading

pub struct Reader<R: Read> {
    from: R,
    key: LessSafeKey,
    aad: Vec<u8>,
    prefix: [u8; 7],
    number: u32,
    /// The piece in hand: its plain text is `piece[at..len]`.
    piece: Zeroizing<Vec<u8>>,
    at: usize,
    len: usize,
    /// The byte read ahead to tell whether a full piece is the last.
    carry: Option<u8>,
    ended: bool,
    seen: Vec<&'static str>,
    pub head: Head,
}

/// Fills `buffer` as far as the source goes.
fn fill(from: &mut impl Read, buffer: &mut [u8]) -> Result<usize, String> {
    let mut got = 0;
    while got < buffer.len() {
        match from.read(&mut buffer[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("The backup could not be read: {e}")),
        }
    }
    Ok(got)
}

impl<R: Read> Reader<R> {
    /// Reads the head and opens the first piece: a wrong password is told here.
    pub fn open(mut from: R, password: &str) -> Result<Reader<R>, String> {
        let mut magic = [0u8; MAGIC.len()];
        if fill(&mut from, &mut magic)? != magic.len() || magic != MAGIC {
            return Err(NOT_ONE.into());
        }
        let mut length = [0u8; 4];
        if fill(&mut from, &mut length)? != 4 {
            return Err(DAMAGED.into());
        }
        let length = u32::from_le_bytes(length) as usize;
        if length > HEAD_AT_MOST {
            return Err(DAMAGED.into());
        }
        let mut raw = vec![0u8; length];
        if fill(&mut from, &mut raw)? != length {
            return Err(DAMAGED.into());
        }
        let head: Head = serde_json::from_slice(&raw).map_err(|_| DAMAGED)?;
        if head.format != 1 {
            return Err("This backup was made by a newer version of OpenXClient. Update first.".into());
        }
        if !(ITERATIONS_AT_LEAST..=ITERATIONS_AT_MOST).contains(&head.iterations) {
            return Err(DAMAGED.into());
        }
        let salt: [u8; 16] = B64.decode(&head.salt).ok().and_then(|b| b.try_into().ok()).ok_or(DAMAGED)?;
        let prefix: [u8; 7] = B64.decode(&head.prefix).ok().and_then(|b| b.try_into().ok()).ok_or(DAMAGED)?;
        let key = key(password, &salt, head.iterations)?;
        let mut reader = Reader { from, key, aad: additional(&raw), prefix, number: 0, piece: Zeroizing::new(Vec::with_capacity(CHUNK + TAG)), at: 0, len: 0, carry: None, ended: false, seen: vec![], head };
        reader.next_piece()?;
        Ok(reader)
    }

    /// False after the last piece.
    fn next_piece(&mut self) -> Result<bool, String> {
        if self.ended {
            return Ok(false);
        }
        self.piece.clear();
        self.piece.resize(CHUNK + TAG, 0);
        let mut got = 0;
        if let Some(byte) = self.carry.take() {
            self.piece[0] = byte;
            got = 1;
        }
        got += fill(&mut self.from, &mut self.piece[got..])?;
        if got == CHUNK + TAG {
            let mut next = [0u8; 1];
            if fill(&mut self.from, &mut next)? == 1 {
                self.carry = Some(next[0]);
            }
        }
        let last = self.carry.is_none();
        let wrong = if self.number == 0 { WRONG } else { DAMAGED };
        self.piece.truncate(got);
        let plain = self.key.open_in_place(nonce(self.prefix, self.number, last), Aad::from(self.aad.as_slice()), &mut self.piece).map_err(|_| wrong)?;
        self.len = plain.len();
        self.at = 0;
        self.ended = last;
        self.number = self.number.checked_add(1).ok_or(DAMAGED)?;
        Ok(true)
    }

    /// Up to `most` bytes of the plain text; none at its end.
    fn take(&mut self, most: usize) -> Result<&[u8], String> {
        while self.at == self.len {
            if !self.next_piece()? {
                break;
            }
        }
        let from = self.at;
        self.at += most.min(self.len - self.at);
        Ok(&self.piece[from..self.at])
    }

    /// Fills `into`, as far as the plain text goes.
    fn fill_plain(&mut self, into: &mut [u8]) -> Result<usize, String> {
        let mut got = 0;
        while got < into.len() {
            let part = self.take(into.len() - got)?;
            if part.is_empty() {
                break;
            }
            into[got..got + part.len()].copy_from_slice(part);
            got += part.len();
        }
        Ok(got)
    }

    /// The name and size of the next entry, whose bytes `body` reads next; none after the last one.
    pub fn entry(&mut self) -> Result<Option<(&'static str, u64)>, String> {
        let mut length = [0u8; 2];
        match self.fill_plain(&mut length)? {
            0 => return Ok(None),
            2 => {}
            _ => return Err(DAMAGED.into()),
        }
        let mut name = vec![0u8; usize::from(u16::from_le_bytes(length)).min(64)];
        if usize::from(u16::from_le_bytes(length)) != name.len() || self.fill_plain(&mut name)? != name.len() {
            return Err(DAMAGED.into());
        }
        let name = NAMES.into_iter().find(|n| n.as_bytes() == name.as_slice()).ok_or(DAMAGED)?;
        if self.seen.contains(&name) || (self.seen.is_empty() && name != MANIFEST) {
            return Err(DAMAGED.into());
        }
        self.seen.push(name);
        let mut size = [0u8; 8];
        if self.fill_plain(&mut size)? != 8 {
            return Err(DAMAGED.into());
        }
        let size = u64::from_le_bytes(size);
        if (name == MANIFEST || name == SECRETS) && size > SMALL_AT_MOST {
            return Err(DAMAGED.into());
        }
        Ok(Some((name, size)))
    }

    /// Writes the bytes of the entry to `to`.
    pub fn body(&mut self, size: u64, to: &mut impl Write, done: &AtomicU64) -> Result<(), String> {
        let mut left = size;
        while left > 0 {
            let part = self.take(usize::try_from(left).unwrap_or(usize::MAX))?;
            if part.is_empty() {
                return Err(DAMAGED.into());
            }
            let got = part.len() as u64;
            to.write_all(part).map_err(not_written_out)?;
            left -= got;
            done.fetch_add(got, Ordering::Relaxed);
        }
        Ok(())
    }
}

fn not_written_out(e: std::io::Error) -> String {
    format!("The content of the backup could not be written: {e}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(body: &[u8]) -> Vec<u8> {
        let mut writer = Writer::new(Vec::new(), "a long password", "1.0.0", "2026-12-30T00:00:00Z", ITERATIONS_AT_LEAST).unwrap();
        let done = AtomicU64::new(0);
        writer.entry(MANIFEST, 2, &mut &b"{}"[..], &done).unwrap();
        writer.entry(DATABASE, body.len() as u64, &mut &body[..], &done).unwrap();
        writer.finish().unwrap()
    }

    fn read(file: &[u8], password: &str) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
        let mut reader = Reader::open(file, password)?;
        let done = AtomicU64::new(0);
        let mut all = vec![];
        while let Some((name, size)) = reader.entry()? {
            let mut bytes = vec![];
            reader.body(size, &mut bytes, &done)?;
            all.push((name, bytes));
        }
        Ok(all)
    }

    /// Bytes of the plain text before those of the body: the two heads of entries and the manifest.
    const BEFORE: usize = 2 + MANIFEST.len() + 8 + 2 + 2 + DATABASE.len() + 8;

    fn body_of(length: usize) -> Vec<u8> {
        (0..length).map(|i| (i % 251) as u8).collect()
    }

    fn head_length(file: &[u8]) -> usize {
        MAGIC.len() + 4 + u32::from_le_bytes(file[MAGIC.len()..MAGIC.len() + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn what_was_written_is_read_back_at_the_borders_of_a_piece() {
        for size in [0, 1, CHUNK, CHUNK + 1, CHUNK - BEFORE, CHUNK - BEFORE + 1] {
            let body = body_of(size);
            let back = read(&made(&body), "a long password").unwrap();
            assert_eq!((back.len(), back[0].0, back[1].0, back[1].1 == body), (2, MANIFEST, DATABASE, true), "{size}");
        }
        // Exactly one piece of 1 MiB of plain text, and one byte more.
        assert_eq!(made(&body_of(CHUNK - BEFORE)).len() - head_length(&made(&[])), CHUNK + TAG);
        assert_eq!(made(&body_of(CHUNK - BEFORE + 1)).len() - head_length(&made(&[])), CHUNK + TAG + 1 + TAG);
    }

    #[test]
    fn a_file_that_was_changed_cut_reordered_or_added_to_is_refused() {
        let body = body_of(2 * CHUNK + 100);
        let good = made(&body);
        let start = head_length(&good);
        let piece = CHUNK + TAG;
        let flipped = |at: usize| {
            let mut file = good.clone();
            file[at] ^= 1;
            file
        };
        // The head is additional data of every piece, the first and the last piece are sealed.
        for at in [MAGIC.len() + 6, start + 5] {
            assert!(read(&flipped(at), "a long password").is_err(), "{at}");
        }
        assert_eq!(read(&flipped(good.len() - 1), "a long password").unwrap_err(), DAMAGED);
        let mut swapped = good.clone();
        let (first, second) = (good[start..start + piece].to_vec(), good[start + piece..start + 2 * piece].to_vec());
        swapped[start..start + piece].copy_from_slice(&second);
        swapped[start + piece..start + 2 * piece].copy_from_slice(&first);
        assert!(read(&swapped, "a long password").is_err());
        for cut in [start + piece, start + 2 * piece, good.len() - 1] {
            assert!(read(&good[..cut], "a long password").is_err(), "{cut}");
        }
        for more in [1, 40] {
            let mut file = good.clone();
            file.extend(std::iter::repeat_n(0, more));
            assert_eq!(read(&file, "a long password").unwrap_err(), DAMAGED, "{more}");
        }
        assert_eq!(read(&good, "another password").unwrap_err(), WRONG);
        assert_eq!(read(b"not a backup at all", "a long password").unwrap_err(), NOT_ONE);
    }

    #[test]
    fn a_number_of_iterations_outside_the_range_is_refused_before_it_is_worked() {
        for iterations in [1, ITERATIONS_AT_LEAST - 1, ITERATIONS_AT_MOST + 1, u32::MAX] {
            let head = serde_json::to_vec(&Head { format: 1, version: "1".into(), created: "x".into(), iterations, salt: B64.encode([0; 16]), prefix: B64.encode([0; 7]) }).unwrap();
            let file = [additional(&head), vec![0; 100]].concat();
            assert_eq!(read(&file, "a long password").unwrap_err(), DAMAGED, "{iterations}");
        }
    }

    #[test]
    fn an_entry_of_an_unknown_name_or_one_twice_is_refused() {
        for names in [[MANIFEST, "other.bin"], [MANIFEST, MANIFEST], [DATABASE, MANIFEST]] {
            let mut writer = Writer::new(Vec::new(), "a long password", "1.0.0", "x", ITERATIONS_AT_LEAST).unwrap();
            for name in names {
                writer.entry(name, 1, &mut &b"x"[..], &AtomicU64::new(0)).unwrap();
            }
            assert_eq!(read(&writer.finish().unwrap(), "a long password").unwrap_err(), DAMAGED, "{names:?}");
        }
    }
}
