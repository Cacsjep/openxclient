//! Sounds of XRules: short sounds administrators upload, and their playing on speakers of Milestone for the
//! action "Play a sound". A sound is kept as it is sent to a speaker: PCM, 16 bits little-endian, one channel, 8000
//! samples a second. The page makes it so of whatever file was chosen; the service never reads a sound file.
//!
//! Playing is one connection to each recording server of the speakers (speak.rs), with the service's token, and the
//! sound sent no faster than it sounds. It goes on after its action is over, and ends with the stop of the service.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::future::join_all;
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep_until, Instant};
use uuid::Uuid;

use crate::live::{Door, Live, Sockets};
use crate::ptz::UserToken;
use crate::recorders::{OwnToken, Recorder};
use crate::speak::{self, Count, Ended, Wire};

pub const SOUNDS_AT_MOST: usize = 50;
pub const SECONDS_AT_MOST: usize = 30;
pub const NAME_MOST: usize = 60;
const SAMPLES_A_SECOND: usize = 8000;
pub const BYTES_A_SECOND: usize = SAMPLES_A_SECOND * 2;
pub const BYTES_AT_MOST: usize = SECONDS_AT_MOST * BYTES_A_SECOND;
/// Sounds that play at once in the whole service.
const AT_ONCE: usize = 4;
/// One packet of sound: 320 samples, 40 ms.
const PIECE: usize = 640;
const PIECE_TIME: Duration = Duration::from_millis(40);
/// Pieces that wait for the recording server.
const WAITING: usize = 4;

const TOO_MANY: &str = "Too many sounds are playing at once";

/// A stored sound without its samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub id: Uuid,
    pub name: String,
    pub bytes: u64,
    pub modified: DateTime<Utc>,
}

/// The sound as a WAV file: the 44 bytes of its header, then the samples (at most `BYTES_AT_MOST`).
pub fn wav(pcm: &[u8]) -> Vec<u8> {
    let length = u32::try_from(pcm.len()).unwrap_or(u32::MAX);
    let rate = SAMPLES_A_SECOND as u32;
    let mut file = Vec::with_capacity(pcm.len().saturating_add(44));
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&length.saturating_add(36).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    // PCM, one channel.
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes());
    file.extend_from_slice(&rate.to_le_bytes());
    file.extend_from_slice(&(rate * 2).to_le_bytes());
    // Bytes of one sample, bits of one sample.
    file.extend_from_slice(&2u16.to_le_bytes());
    file.extend_from_slice(&16u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&length.to_le_bytes());
    file.extend_from_slice(pcm);
    file
}

/// Who waits to hear whether a recording server takes the sound.
type Answer = oneshot::Sender<Result<(), String>>;

pub struct Player {
    live: Arc<Live>,
    /// The service's own login at a recording server.
    token: UserToken,
    /// Those of XRules: what plays hears the stop of the service and is waited for.
    sockets: Sockets,
    playing: Arc<Semaphore>,
}

impl Player {
    pub fn new(live: Arc<Live>, token: UserToken, sockets: Sockets) -> Player {
        Player { live, token, sockets, playing: Arc::new(Semaphore::new(AT_ONCE)) }
    }

    /// Begins to play `pcm` on the speakers (ids), and answers once every recording server took it or did not: for each
    /// speaker, in their order, why it is not played on. What was taken plays on. A busy speaker is not waited for.
    pub(crate) async fn play(&self, pcm: Vec<u8>, speakers: &[String], deadline: Instant) -> Result<Vec<Result<(), String>>, String> {
        let permit = Arc::new(self.playing.clone().try_acquire_owned().map_err(|_| TOO_MANY.to_string())?);
        let places = join_all(speakers.iter().map(|id| tokio::time::timeout_at(deadline, self.live.place_of("speakers", id)))).await;
        let mut said: Vec<Result<(), String>> = vec![];
        // Each recording server with where its speakers stand in the list, and their ids.
        let mut servers: Vec<(Recorder, Vec<usize>, Vec<String>)> = vec![];
        for (at, (id, place)) in speakers.iter().zip(places).enumerate() {
            said.push(match place {
                Ok(Ok(place)) => {
                    match servers.iter_mut().find(|(r, ..)| r.id == place.recorder.id) {
                        Some((_, stands, ids)) => {
                            stands.push(at);
                            ids.push(id.clone());
                        }
                        None => servers.push((place.recorder, vec![at], vec![id.clone()])),
                    }
                    Ok(())
                }
                Ok(Err((_, why))) => Err(why),
                Err(_) => Err("Milestone did not answer in time. Nothing was sent".to_string()),
            });
        }
        let pcm: Arc<[u8]> = pcm.into();
        let waiting: Vec<_> = servers
            .into_iter()
            .map(|(recorder, stands, ids)| {
                let (answer, answered) = oneshot::channel();
                let name = recorder.name.clone();
                // Entered here, so that a stop of the service from now on waits for the speakers to be freed.
                crate::log::spawn(on_server(self.live.clone(), self.token.clone(), recorder, ids, pcm.clone(), answer, self.sockets.enter(), permit.clone()));
                async move {
                    let outcome = match tokio::time::timeout_at(deadline, answered).await {
                        Ok(Ok(outcome)) => outcome,
                        Ok(Err(_)) => Err(format!("The sound could not be played through {name}.")),
                        // Who hears nobody waiting any more does not play.
                        Err(_) => Err(format!("{name} did not answer in time.")),
                    };
                    (stands, outcome)
                }
            })
            .collect();
        for (stands, outcome) in join_all(waiting).await {
            for at in stands {
                if let Some(one) = said.get_mut(at) {
                    *one = outcome.clone();
                }
            }
        }
        Ok(said)
    }
}

/// The sound on the speakers of one recording server. A token it does not take is renewed once, as for any command.
#[allow(clippy::too_many_arguments)] // a task of its own owns what it needs
async fn on_server(live: Arc<Live>, token: UserToken, r: Recorder, speakers: Vec<String>, pcm: Arc<[u8]>, mut answer: Answer, mut door: Door, _place: Arc<OwnedSemaphorePermit>) {
    for again in [true, false] {
        let opened = match OwnToken::get(&token).await {
            Ok(own) => speak::dial(&live, &r).await.map(|wire| (own, wire)),
            Err(why) => Err(why),
        };
        let (own, mut wire) = match opened {
            Ok(opened) => opened,
            Err(why) => {
                speakers.iter().for_each(|speaker| live.forget(speaker));
                // Nobody waits any more: the line of the action says so already.
                let _ = answer.send(Err(why));
                return;
            }
        };
        let (ended, unheard) = over(&mut wire, &r.name, &speakers, &own.token, &pcm, answer, &mut door).await;
        let why = match ended {
            Ok(()) => return,
            Err(Ended::Token(_)) => {
                own.refused().await;
                match unheard {
                    Some(unheard) if again => {
                        answer = unheard;
                        continue;
                    }
                    _ => format!("{} did not take the token of the service.", r.name),
                }
            }
            Err(Ended::Refused(why) | Ended::Lost(why)) => why,
        };
        match unheard {
            Some(unheard) => {
                let _ = unheard.send(Err(why));
            }
            None => crate::warn!("a sound did not play to its end speakers={} {}", speakers.join(","), crate::log::kv("said", &why)),
        }
        return;
    }
}

/// Everything over one open connection. `answer` is told once the recording server takes sound; where it never does,
/// it is given back for the reason to be told.
async fn over(wire: &mut Wire, recorder: &str, speakers: &[String], token: &str, pcm: &[u8], answer: Answer, door: &mut Door) -> (Result<(), Ended>, Option<Answer>) {
    let (sound, mut sounds) = mpsc::channel::<Bytes>(WAITING);
    let (ready, mut readied) = mpsc::channel::<()>(1);
    let sent = Count::default();
    let session = async {
        let ended = speak::session(wire, recorder, speakers, token, &mut sounds, ready, &sent).await;
        // Who still hands in sound learns that nobody takes it.
        sounds.close();
        ended
    };
    // Dropping `sound`, which this does on every way out, is what frees the speakers.
    let feed = async move {
        if readied.recv().await.is_none() {
            return Some(answer);
        }
        if answer.send(Ok(())).is_ok() {
            tokio::select! {
                _ = paced(pcm, sound) => {}
                _ = door.stopping() => {}
            }
        }
        None
    };
    tokio::join!(session, feed)
}

/// Hands the sound on in pieces, each not before its time, and returns when the last has sounded.
async fn paced(pcm: &[u8], sound: mpsc::Sender<Bytes>) {
    let began = Instant::now();
    let mut due = began;
    for piece in pcm.chunks(PIECE) {
        sleep_until(due).await;
        if sound.send(Bytes::copy_from_slice(piece)).await.is_err() {
            return;
        }
        due += PIECE_TIME;
    }
    // 125 µs a sample.
    sleep_until(began + Duration::from_micros(pcm.len() as u64 / 2 * 125)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speak::tests::{methods, recorder};

    const ONE: &str = "7a1b2c3d-4e5f-4a6b-8c9d-0e1f2a3b4c5d";
    const TWO: &str = "8b2c3d4e-5f6a-4b7c-9d0e-1f2a3b4c5d6e";

    /// `pcm` over a connection to a recording server that answers as `answer`: how it ended, what who waits was told,
    /// what was asked, and how long it took.
    async fn played(answer: fn(&str) -> (u16, &'static str), pcm: &[u8]) -> (Result<(), Ended>, Option<Result<(), String>>, Vec<(String, Vec<u8>)>, Duration) {
        let (mut wire, server) = recorder(answer).await;
        let (told, mut hears) = oneshot::channel();
        let sockets = Sockets::default();
        let speakers = [ONE.to_string(), TWO.to_string()];
        let began = Instant::now();
        let (ended, _) = over(&mut wire, "Recorder", &speakers, "TOKEN", pcm, told, &mut sockets.enter()).await;
        let took = began.elapsed();
        drop(wire);
        (ended, hears.try_recv().ok(), server.await.unwrap(), took)
    }

    #[tokio::test]
    async fn a_sound_goes_to_every_speaker_in_pieces_in_its_own_time_and_frees_them() {
        let pcm = vec![5u8; 4 * PIECE + 440];
        let (ended, told, asked, took) = played(|_| (200, ""), &pcm).await;
        assert_eq!((ended, told), (Ok(()), Some(Ok(()))));
        assert_eq!(methods(&asked), ["connect", "initialize", "beginspeak", "speak", "speak", "speak", "speak", "speak", "endspeak", "uninitialize"]);
        let list = |exclusive: &str| format!("<devices><device><id>{ONE}</id>{exclusive}</device><device><id>{TWO}</id>{exclusive}</device></devices>");
        assert!(String::from_utf8_lossy(&asked[1].1).contains(&list("")));
        assert!(String::from_utf8_lossy(&asked[2].1).contains(&list("<exclusive>yes</exclusive>")));
        // 42 bytes of header before the samples; the times go on by 40 ms without a gap.
        let packets: Vec<&Vec<u8>> = asked[3..8].iter().map(|(_, body)| body).collect();
        assert_eq!(packets.iter().map(|p| p.len() - 42).collect::<Vec<_>>(), [PIECE, PIECE, PIECE, PIECE, 440]);
        let times: Vec<u64> = packets.iter().map(|p| u64::from_be_bytes(p[12..20].try_into().unwrap())).collect();
        assert!(times.windows(2).all(|w| w[1] - w[0] == 40), "{times:?}");
        // 1500 samples sound for 187.5 ms.
        assert!(took >= Duration::from_micros(187_500), "{took:?}");
    }

    #[tokio::test]
    async fn a_refused_speaker_is_said_and_a_stop_ends_the_sound() {
        let (ended, told, asked, _) = played(|method| if method == "beginspeak" { (409, "") } else { (200, "") }, &[0; PIECE]).await;
        assert_eq!((ended, told), (Err(Ended::Refused("Recorder cannot use this speaker now: somebody else may be talking through it.".into())), None));
        assert_eq!(methods(&asked), ["connect", "initialize", "beginspeak", "endspeak", "uninitialize"]);

        let (mut wire, server) = recorder(|_| (200, "")).await;
        let (told, hears) = oneshot::channel::<Result<(), String>>();
        let sockets = Sockets::default();
        let mut door = sockets.enter();
        let speakers = [ONE.to_string()];
        let pcm = vec![0; BYTES_AT_MOST];
        let stop = async {
            hears.await.unwrap().unwrap();
            sockets.close_all("test", Duration::ZERO, None).await;
        };
        let began = Instant::now();
        let ((ended, _), ()) = tokio::join!(over(&mut wire, "Recorder", &speakers, "TOKEN", &pcm, told, &mut door), stop);
        drop(wire);
        assert!(ended == Ok(()) && began.elapsed() < Duration::from_secs(5));
        assert_eq!(methods(&server.await.unwrap()).iter().rev().take(2).collect::<Vec<_>>(), [&"uninitialize", &"endspeak"]);
    }

    #[test]
    fn a_wav_says_8000_samples_a_second_of_16_bits_of_one_channel() {
        let file = wav(&[1, 0, 2, 0]);
        let header = [&b"RIFF"[..], &40u32.to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &[1, 0, 1, 0], &8000u32.to_le_bytes(), &16000u32.to_le_bytes(), &[2, 0, 16, 0], b"data", &4u32.to_le_bytes()].concat();
        assert_eq!((file.len(), &file[..44], &file[44..]), (48, &header[..], &[1u8, 0, 2, 0][..]));
    }
}
