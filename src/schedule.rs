//! The schedule engine: a week of `HH:MM-HH:MM` ranges plus dated and yearly exceptions in one
//! time zone.

use std::collections::BTreeMap;

use laravel::time::civil::{Date, DateTime};
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

/// The week keys, Monday first, as the PHP package stores them.
pub const DAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// Replaces the hours of one date (`2026-12-25`) or of a date every year (`12-25`). No hours =
/// closed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exception {
    pub date: String,
    #[serde(default)]
    pub hours: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
}

/// A range of minutes from midnight; `end <= start` runs overnight into the next day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: i64,
    end: i64,
}

impl Span {
    const fn overnight(self) -> bool {
        self.end <= self.start
    }
}

fn invalid(message: String) -> laravel::Error {
    laravel::abort_with(422, message)
}

fn parse_spans(ranges: &[String]) -> laravel::Result<Vec<Span>> {
    let mut out = Vec::new();
    for range in ranges.iter().map(|r| r.trim()).filter(|r| !r.is_empty()) {
        let bad = || invalid(format!("Range {range:?} is not HH:MM-HH:MM"));
        let bytes = range.as_bytes();
        if bytes.len() != 11 || bytes[2] != b':' || bytes[5] != b'-' || bytes[8] != b':' {
            return Err(bad());
        }
        let n = |i: usize| range[i..i + 2].parse::<i64>().map_err(|_| bad());
        let (sh, sm, eh, em) = (n(0)?, n(3)?, n(6)?, n(9)?);
        let (start, end) = (sh * 60 + sm, eh * 60 + em);
        if sh > 23 || sm > 59 || em > 59 || end > 24 * 60 {
            return Err(invalid(format!("Range {range:?} has an invalid time")));
        }
        out.push(Span { start, end });
    }
    out.sort_by_key(|s| s.start);
    for pair in out.windows(2) {
        if pair[0].overnight() || pair[0].end > pair[1].start {
            return Err(invalid(format!(
                "Ranges {} and {} overlap",
                clock(pair[0].start),
                clock(pair[1].start)
            )));
        }
    }
    Ok(out)
}

fn clock(minutes: i64) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Answers open/closed questions for a week and its exceptions in one time zone.
#[derive(Debug, Clone)]
pub struct Schedule {
    tz: TimeZone,
    week: [Vec<Span>; 7], // Monday first
    dates: BTreeMap<Date, Vec<Span>>,
    yearly: BTreeMap<(i8, i8), Vec<Span>>,
    notes: BTreeMap<String, String>,
}

/// How many days `next_open` / `next_close` look ahead.
const WINDOW_DAYS: i64 = 400;

impl Schedule {
    /// Validates and builds a schedule. `week` maps `monday`..`sunday` to `HH:MM-HH:MM` ranges; a
    /// range ending at or before it starts runs overnight (`22:00-02:00`), and `24:00` closes at
    /// midnight.
    ///
    /// # Errors
    ///
    /// `422` for an unknown day, a bad or overlapping range, or an exception date that isn't
    /// `YYYY-MM-DD` or `MM-DD`.
    pub fn new(
        tz: TimeZone,
        week: &BTreeMap<String, Vec<String>>,
        exceptions: &[Exception],
    ) -> laravel::Result<Self> {
        if let Some(day) = week.keys().find(|d| !DAYS.contains(&d.as_str())) {
            return Err(invalid(format!("Unknown day {day:?}")));
        }
        let mut schedule = Self {
            tz,
            week: Default::default(),
            dates: BTreeMap::new(),
            yearly: BTreeMap::new(),
            notes: BTreeMap::new(),
        };
        for (i, day) in DAYS.iter().enumerate() {
            schedule.week[i] = parse_spans(week.get(*day).map_or(&[][..], Vec::as_slice))?;
        }
        for exception in exceptions {
            let spans = parse_spans(&exception.hours)?;
            let key = exception.date.as_str();
            if key.len() == 10
                && let Ok(date) = key.parse::<Date>()
            {
                schedule.dates.insert(date, spans);
            } else if key.len() == 5
                && let Ok(date) = format!("2000-{key}").parse::<Date>()
            {
                // 2000 is a leap year, so 02-29 is accepted.
                schedule.yearly.insert((date.month(), date.day()), spans);
            } else {
                return Err(invalid(format!(
                    "Exception date {key:?} is not YYYY-MM-DD or MM-DD"
                )));
            }
            if let Some(note) = exception.note.as_ref().filter(|n| !n.is_empty()) {
                schedule.notes.insert(key.to_owned(), note.clone());
            }
        }
        Ok(schedule)
    }

    #[must_use]
    pub const fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    fn spans_on(&self, date: Date) -> (&[Span], Option<&str>) {
        if let Some(spans) = self.dates.get(&date) {
            return (spans, self.notes.get(&date.to_string()).map(String::as_str));
        }
        if let Some(spans) = self.yearly.get(&(date.month(), date.day())) {
            let key = format!("{:02}-{:02}", date.month(), date.day());
            return (spans, self.notes.get(&key).map(String::as_str));
        }
        let index = usize::try_from(date.weekday().to_monday_zero_offset()).unwrap_or(0);
        (&self.week[index], None)
    }

    fn date_of(&self, at: Timestamp) -> Date {
        at.to_zoned_datetime(self.tz.clone()).date()
    }

    /// The note of the exception that applies on `at`'s date.
    #[must_use]
    pub fn note(&self, at: Timestamp) -> Option<String> {
        self.spans_on(self.date_of(at)).1.map(str::to_owned)
    }

    /// The ranges of `at`'s date (`09:00-18:00`), after exceptions.
    #[must_use]
    pub fn hours_on(&self, at: Timestamp) -> Vec<String> {
        self.spans_on(self.date_of(at))
            .0
            .iter()
            .map(|s| format!("{}-{}", clock(s.start), clock(s.end)))
            .collect()
    }

    fn instant(&self, day: Date, minutes: i64) -> Option<Timestamp> {
        let civil: DateTime = day.at(0, 0, 0, 0).checked_add(minutes.minutes()).ok()?;
        Some(civil.to_zoned_datetime(self.tz.clone()).ok()?.timestamp())
    }

    /// The open intervals from the day before `at` to `days` after it, merged when they touch
    /// (22:00-24:00 then 00:00-02:00).
    fn intervals(&self, at: Timestamp, days: i64) -> Vec<(Timestamp, Timestamp)> {
        let today = self.date_of(at);
        let mut out: Vec<(Timestamp, Timestamp)> = Vec::new();
        for offset in -1..=days {
            let Ok(day) = today.checked_add(offset.days()) else {
                continue;
            };
            for span in self.spans_on(day).0 {
                let end = if span.overnight() {
                    span.end + 24 * 60
                } else {
                    span.end
                };
                let (Some(from), Some(to)) =
                    (self.instant(day, span.start), self.instant(day, end))
                else {
                    continue;
                };
                match out.last_mut() {
                    Some(last) if from <= last.1 => last.1 = last.1.max(to),
                    _ => out.push((from, to)),
                }
            }
        }
        out
    }

    /// Whether `at` falls in an open range, overnight ranges of the day before included.
    #[must_use]
    pub fn is_open_at(&self, at: Timestamp) -> bool {
        self.intervals(at, 1)
            .iter()
            .any(|(from, to)| *from <= at && at < *to)
    }

    /// When the next open range after `at` starts; `None` when it never opens again (within
    /// about a year).
    #[must_use]
    pub fn next_open(&self, at: Timestamp) -> Option<Timestamp> {
        self.intervals(at, WINDOW_DAYS)
            .into_iter()
            .map(|(from, _)| from)
            .find(|from| *from > at)
    }

    /// When the open range holding `at` (or the next one) ends; `None` when it doesn't end within
    /// about a year (open 24/7) or never opens.
    #[must_use]
    pub fn next_close(&self, at: Timestamp) -> Option<Timestamp> {
        let limit = self.instant(self.date_of(at).checked_add(WINDOW_DAYS.days()).ok()?, 0)?;
        self.intervals(at, WINDOW_DAYS)
            .into_iter()
            .map(|(_, to)| to)
            .find(|to| *to > at)
            .filter(|to| *to < limit)
    }
}
