//! Time-lapse of recordings: which moments it shows. The moments come from the timelines of the
//! recording servers (where something was recorded), sampled at an interval; the page previews them
//! (`GET /api/archive/lapse`) and an export writes one key frame for each (export.rs).

use std::sync::Arc;

use chrono::{DateTime, Days, Duration, NaiveDate, TimeZone};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::command::Timeline;
use crate::live::Live;
use crate::ptz::UserToken;

/// A timeline is asked for in at most this many marks a call.
pub const MARKS_AT_MOST: u32 = 4000;
/// And a camera's span in at most this many calls.
const CALLS_AT_MOST: i64 = 6;
/// The most pictures of a time-lapse.
pub const PICTURES_AT_MOST: usize = 10_000;
/// The longest span of a time-lapse.
pub const SPAN_AT_MOST_MS: i64 = 31 * 86_400_000;
/// What is said of a time-lapse that would hold more.
pub const TOO_MANY: &str = "More than 10,000 pictures: choose a longer interval or a shorter span.";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Every so often, wherever something was recorded.
    Continuous,
    /// Every recorded stretch is an event: its first moment and then every so often, `most` pictures at most.
    Events { most: u32 },
}

/// Which moments of the recordings are shown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Lapse {
    pub every_ms: i64,
    pub mode: Mode,
    /// Only between these minutes of the day, on the clock of the service; an end not after the start is of the next day.
    pub daily: Option<(u16, u16)>,
}

/// A time-lapse as an export writes it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Timelapse {
    pub sampling: Lapse,
    /// Pictures a second of the film.
    pub fps: u32,
}

/// A time-lapse as a request names it: seconds, "continuous" or "events", and "<start>-<end>" in minutes of the day.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Asked {
    pub every: Option<f64>,
    pub mode: Option<String>,
    pub most: Option<f64>,
    pub daily: Option<String>,
    pub fps: Option<f64>,
}

fn one_of(value: f64, allowed: &[u32]) -> Option<u32> {
    allowed.iter().copied().find(|a| f64::from(*a) == value)
}

impl Asked {
    /// The sampling asked for, or the sentence why there is none.
    pub fn sampling(&self) -> Result<Lapse, String> {
        let (mode, every) = match self.mode.as_deref() {
            Some("continuous") => (Mode::Continuous, self.every.and_then(|e| one_of(e, &[5, 10, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14_400, 28_800, 86_400])).ok_or("A time-lapse takes a picture every 5 seconds at least and every day at most, at one of the intervals offered")?),
            Some("events") => {
                let every = self.every.and_then(|e| one_of(e, &[1, 2, 5, 10, 30, 60])).ok_or("A time-lapse of events takes a picture every 1, 2, 5, 10, 30 or 60 seconds")?;
                let most = one_of(self.most.unwrap_or(10.0), &[5, 10, 20]).ok_or("A time-lapse takes 5, 10 or 20 pictures of an event at most")?;
                (Mode::Events { most }, every)
            }
            _ => return Err("A time-lapse is continuous or of events".into()),
        };
        let daily = match self.daily.as_deref().filter(|d| !d.is_empty()) {
            None => None,
            Some(text) => {
                let minute = |t: &str| t.parse::<u16>().ok().filter(|m| *m < 1440);
                let both = text.split_once('-').and_then(|(a, b)| Some((minute(a)?, minute(b)?))).filter(|(a, b)| a != b);
                Some(both.ok_or("The daily hours are two different times of the day")?)
            }
        };
        Ok(Lapse { every_ms: i64::from(every) * 1000, mode, daily })
    }

    /// The sampling and the pictures a second (10 when not said).
    pub fn timelapse(&self) -> Result<Timelapse, String> {
        let sampling = self.sampling()?;
        let fps = one_of(self.fps.unwrap_or(10.0), &[5, 10, 25]).ok_or("A time-lapse shows 5, 10 or 25 pictures a second")?;
        Ok(Timelapse { sampling, fps })
    }
}

fn clock(minute: u16) -> String {
    format!("{:02}:{:02}", minute / 60, minute % 60)
}

impl Timelapse {
    /// How long one picture is shown, in milliseconds.
    pub fn step_ms(&self) -> i64 {
        i64::from(1000 / self.fps.max(1))
    }

    /// As a request names it, for the list of exports.
    pub fn json(&self) -> Value {
        let l = &self.sampling;
        let (mode, most) = match l.mode {
            Mode::Continuous => ("continuous", None),
            Mode::Events { most } => ("events", Some(most)),
        };
        json!({ "every": l.every_ms / 1000, "mode": mode, "most": most, "daily": l.daily.map(|(a, b)| format!("{a}-{b}")), "fps": self.fps })
    }

    /// How it is said in Activity and in the note of an export.
    pub fn said(&self) -> String {
        let l = &self.sampling;
        let every = match l.every_ms / 1000 {
            60 => "every minute".to_string(),
            3600 => "every hour".to_string(),
            86_400 => "every day".to_string(),
            s if s > 3600 && s % 3600 == 0 => format!("every {} hours", s / 3600),
            s if s > 60 && s % 60 == 0 => format!("every {} minutes", s / 60),
            s => format!("every {s} seconds"),
        };
        let what = match l.mode {
            Mode::Continuous => format!("a picture {every}"),
            Mode::Events { most } => format!("up to {most} pictures of each event, one {every}"),
        };
        let daily = l.daily.map(|(a, b)| format!(", only between {} and {}", clock(a), clock(b))).unwrap_or_default();
        format!("time-lapse: {what}, {} pictures a second{daily}", self.fps)
    }
}

/// How long one mark of the timelines of a span is.
pub fn grain_ms(from: i64, to: i64) -> i64 {
    let marks = i64::from(MARKS_AT_MOST) * CALLS_AT_MOST;
    let span = to.saturating_sub(from).max(0);
    (span / marks + i64::from(span % marks != 0)).max(1000)
}

/// The timelines of each camera over a span, in marks of `grain_ms`, or why a camera has none.
/// Four cameras are read at a time, the calls for one camera one after the other. Whether the
/// asker may is decided before.
pub async fn read(live: &Arc<Live>, ask: &UserToken, cameras: Vec<String>, from: i64, to: i64) -> Vec<Result<Vec<Timeline>, String>> {
    let grain = grain_ms(from, to);
    let reads = cameras.into_iter().map(|id| {
        let (live, ask) = (live.clone(), ask.clone());
        async move {
            let place = live.place(&id).await.map_err(|(_, text)| if text == crate::live::NO_SUCH_CAMERA { "This camera no longer exists".to_string() } else { text })?;
            let mut all = vec![];
            let mut at = from;
            for _ in 0..CALLS_AT_MOST {
                if at >= to {
                    break;
                }
                let left = (to - at) / grain + i64::from((to - at) % grain != 0);
                let count = u32::try_from(left).unwrap_or(MARKS_AT_MOST).min(MARKS_AT_MOST);
                all.push(live.recorders.timeline(&place.recorder, &ask, &id, at, grain, count).await?);
                at = at.saturating_add(i64::from(count).saturating_mul(grain));
            }
            Ok(all)
        }
    });
    futures::stream::iter(reads).buffered(4).collect().await
}

/// Where any of these timelines has recordings: (begin, end) by begin, what overlaps or touches joined.
pub fn segments<'a>(timelines: impl IntoIterator<Item = &'a Timeline>) -> Vec<(i64, i64)> {
    let mut all: Vec<(i64, i64)> = vec![];
    for t in timelines {
        let mut at = t.begin_ms;
        let mut since = None;
        for mark in t.recorded.bytes().chain(*b"0") {
            match (mark, since) {
                (b'1', None) => since = Some(at),
                (b'1', Some(_)) | (_, None) => {}
                (_, Some(begin)) => {
                    all.push((begin, at));
                    since = None;
                }
            }
            at = at.saturating_add(t.interval_ms);
        }
    }
    all.sort_unstable();
    let mut merged: Vec<(i64, i64)> = vec![];
    for (begin, end) in all {
        match merged.last_mut() {
            Some(last) if begin <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((begin, end)),
        }
    }
    merged
}

/// The parts of a span that are inside the daily hours, day by day on the clock of `zone`.
fn windows<Z: TimeZone>(from: i64, to: i64, daily: Option<(u16, u16)>, zone: &Z) -> Vec<(i64, i64)> {
    let Some((start, end)) = daily else { return vec![(from, to)] };
    let date = |ms: i64| DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(zone).date_naive());
    let (Some(first), Some(last)) = (date(from), date(to)) else { return vec![] };
    // A time the clocks skip is taken an hour later; of one they show twice, the window takes both.
    let at = |day: NaiveDate, minute: u16, late: bool| {
        let local = day.and_hms_opt(u32::from(minute / 60), u32::from(minute % 60), 0)?;
        let found = zone.from_local_datetime(&local);
        let found = if late { found.latest() } else { found.earliest() };
        found.or_else(|| zone.from_local_datetime(&local.checked_add_signed(Duration::hours(1))?).earliest()).map(|t| t.timestamp_millis())
    };
    let mut out = vec![];
    // From the day before: its window may run over midnight.
    let mut day = first.checked_sub_days(Days::new(1)).unwrap_or(first);
    for _ in 0..SPAN_AT_MOST_MS / 86_400_000 + 4 {
        if day > last {
            break;
        }
        let Some(next) = day.checked_add_days(Days::new(1)) else { break };
        if let (Some(a), Some(b)) = (at(day, start, false), at(if end <= start { next } else { day }, end, true)) {
            let (a, b) = (a.max(from), b.min(to));
            if a < b {
                out.push((a, b));
            }
        }
        day = next;
    }
    out
}

/// The moments a time-lapse shows of these recorded stretches, and whether there would be more
/// than `PICTURES_AT_MOST` (the first of them are kept). What is left of a stretch inside the span
/// and the daily hours is walked from its begin; for events it is one event.
pub fn times<Z: TimeZone>(segments: &[(i64, i64)], from: i64, to: i64, lapse: &Lapse, zone: &Z) -> (Vec<i64>, bool) {
    let every = lapse.every_ms.max(1);
    let most = match lapse.mode {
        Mode::Continuous => usize::MAX,
        Mode::Events { most } => most as usize,
    };
    let mut out: Vec<i64> = vec![];
    for (start, end) in windows(from, to, lapse.daily, zone) {
        for &(begin, stop) in segments {
            let (mut at, stop) = (begin.max(start), stop.min(end));
            let mut taken = 0;
            while at < stop && taken < most {
                if out.last().is_none_or(|last| *last < at) {
                    if out.len() == PICTURES_AT_MOST {
                        return (out, true);
                    }
                    out.push(at);
                }
                taken += 1;
                let Some(next) = at.checked_add(every) else { break };
                at = next;
            }
        }
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, Utc};

    use super::*;

    fn lapse(every_ms: i64, mode: Mode, daily: Option<(u16, u16)>) -> Lapse {
        Lapse { every_ms, mode, daily }
    }

    fn marks(begin_ms: i64, interval_ms: i64, recorded: &str) -> Timeline {
        Timeline { begin_ms, interval_ms, recorded: recorded.into(), motion: String::new() }
    }

    #[test]
    fn the_recorded_marks_of_all_cameras_are_joined() {
        let one = marks(0, 1000, "1100001");
        let other = marks(0, 1000, "0111000");
        assert_eq!(segments([&one, &other]), [(0, 4000), (6000, 7000)]);
        // Two calls of one camera that touch are one stretch.
        assert_eq!(segments([&marks(0, 1000, "01"), &marks(2000, 1000, "10")]), [(1000, 3000)]);
        assert!(segments([&marks(0, 1000, "000")]).is_empty() && segments([]).is_empty());
    }

    #[test]
    fn a_grain_is_a_second_at_least_and_six_calls_hold_a_span() {
        assert_eq!(grain_ms(0, 60_000), 1000);
        assert_eq!(grain_ms(0, 24_000_000), 1000);
        assert_eq!(grain_ms(0, 24_000_001), 1001);
        assert!(grain_ms(0, SPAN_AT_MOST_MS) * 24_000 >= SPAN_AT_MOST_MS);
    }

    #[test]
    fn moments_step_inside_the_stretches_and_skip_the_gaps() {
        let all = [(1000, 4500), (10_000, 11_000)];
        let every = lapse(1000, Mode::Continuous, None);
        assert_eq!(times(&all, 0, 20_000, &every, &Utc), (vec![1000, 2000, 3000, 4000, 10_000], false));
        // Clipped to the span, which does not hold its end.
        assert_eq!(times(&all, 2500, 10_000, &every, &Utc), (vec![2500, 3500], false));
        assert_eq!(times(&[], 0, 20_000, &every, &Utc), (vec![], false));
        assert_eq!(times(&all, 5000, 5000, &every, &Utc), (vec![], false));
        assert_eq!(times(&[(i64::MAX - 5, i64::MAX)], 0, i64::MAX, &every, &Utc), (vec![i64::MAX - 5], false));
    }

    #[test]
    fn each_stretch_is_an_event_of_most_pictures() {
        let all = [(1000, 60_000), (100_000, 101_000)];
        let events = lapse(5000, Mode::Events { most: 3 }, None);
        assert_eq!(times(&all, 0, 200_000, &events, &Utc), (vec![1000, 6000, 11_000, 100_000], false));
    }

    #[test]
    fn only_the_daily_hours_are_taken_also_over_midnight() {
        let zone = FixedOffset::east_opt(3600).unwrap();
        let ms = |text: &str| DateTime::parse_from_rfc3339(text).unwrap().timestamp_millis();
        let (from, to) = (ms("2026-12-01T00:00:00+01:00"), ms("2026-12-03T00:00:00+01:00"));
        let hourly = lapse(3_600_000, Mode::Continuous, Some((8 * 60, 10 * 60)));
        let expect = ["2026-12-01T08:00:00+01:00", "2026-12-01T09:00:00+01:00", "2026-12-02T08:00:00+01:00", "2026-12-02T09:00:00+01:00"].map(ms);
        assert_eq!(times(&[(from, to)], from, to, &hourly, &zone).0, expect);
        let night = lapse(3_600_000, Mode::Continuous, Some((23 * 60, 60)));
        let expect = ["2026-12-01T00:00:00+01:00", "2026-12-01T23:00:00+01:00", "2026-12-02T00:00:00+01:00", "2026-12-02T23:00:00+01:00"].map(ms);
        assert_eq!(times(&[(from, to)], from, to, &night, &zone).0, expect);
    }

    #[test]
    fn no_more_than_the_most_pictures_are_taken() {
        let every = lapse(1, Mode::Continuous, None);
        let (all, cut) = times(&[(0, 20_000)], 0, 20_000, &every, &Utc);
        assert_eq!((all.len(), all.last().copied(), cut), (PICTURES_AT_MOST, Some(9999), true));
        assert!(!times(&[(0, 10_000)], 0, 20_000, &every, &Utc).1);
    }

    #[test]
    fn a_request_names_only_what_is_offered() {
        let asked = |every: f64, mode: &str, most: Option<f64>, daily: Option<&str>| Asked { every: Some(every), mode: Some(mode.into()), most, daily: daily.map(str::to_string), fps: None };
        assert_eq!(asked(600.0, "continuous", None, Some("480-1020")).sampling(), Ok(lapse(600_000, Mode::Continuous, Some((480, 1020)))));
        assert_eq!(asked(5.0, "events", None, None).timelapse(), Ok(Timelapse { sampling: lapse(5000, Mode::Events { most: 10 }, None), fps: 10 }));
        for wrong in [asked(7.0, "continuous", None, None), asked(45.0, "events", None, None), asked(5.0, "events", Some(7.0), None), asked(60.0, "often", None, None), asked(60.0, "continuous", None, Some("5-5")), asked(60.0, "continuous", None, Some("1-1440")), asked(60.0, "continuous", None, Some("1")), Asked { fps: Some(30.0), ..asked(60.0, "continuous", None, None) }] {
            assert!(wrong.timelapse().is_err(), "{wrong:?}");
        }
        let said = asked(600.0, "continuous", None, Some("480-1020")).timelapse().unwrap().said();
        assert_eq!(said, "time-lapse: a picture every 10 minutes, 10 pictures a second, only between 08:00 and 17:00");
        assert!(asked(86_400.0, "continuous", None, None).timelapse().unwrap().said().contains("a picture every day"));
        assert!(asked(7200.0, "continuous", None, None).timelapse().unwrap().said().contains("a picture every 2 hours"));
        assert!(asked(60.0, "events", None, None).timelapse().unwrap().said().contains("one every minute"));
    }
}
