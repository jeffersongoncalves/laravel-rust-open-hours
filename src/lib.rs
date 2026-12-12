//! A business's opening hours in a Laravel for Rust app: a weekly schedule, holidays and special
//! dates (once or every year) and a timezone, stored as a settings group, with open/closed
//! answers, the next opening or closing time and a status line.
//!
//! A Rust take on jeffersongoncalves/laravel-open-hours. Its own [`Schedule`] engine replaces
//! spatie/opening-hours; the settings rows are the PHP package's (group `open-hours`), read and
//! written with `laravel-rust-settings`.

mod schedule;

use std::collections::BTreeMap;

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;
use laravel::time::tz::TimeZone;
use laravel::time::{Timestamp, Weekday};
use laravel_rust_settings::Settings;
use serde::{Deserialize, Serialize};

pub use schedule::{DAYS, Exception, Schedule};

/// The `open-hours` settings group, same properties as the PHP package. The default is the PHP
/// config default: Monday to Friday 09:00-18:00.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenHoursSettings {
    /// Empty = `OPEN_HOURS_TIMEZONE`.
    #[serde(default)]
    pub timezone: String,
    pub week: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub exceptions: Vec<Exception>,
}

impl Default for OpenHoursSettings {
    fn default() -> Self {
        let week = DAYS
            .iter()
            .enumerate()
            .map(|(i, day)| {
                let hours = if i < 5 {
                    vec!["09:00-18:00".to_owned()]
                } else {
                    Vec::new()
                };
                ((*day).to_owned(), hours)
            })
            .collect();
        Self {
            timezone: String::new(),
            week,
            exceptions: Vec::new(),
        }
    }
}

impl Settings for OpenHoursSettings {
    const GROUP: &'static str = "open-hours";
}

impl OpenHoursSettings {
    /// Validates the settings and builds their schedule; `fallback_tz` is used when `timezone` is
    /// empty. It doubles as validation before [`save`].
    ///
    /// # Errors
    ///
    /// `422` for an unknown time zone or an invalid week or exception.
    pub fn schedule(&self, fallback_tz: &str) -> laravel::Result<Schedule> {
        let name = if self.timezone.is_empty() {
            fallback_tz
        } else {
            &self.timezone
        };
        let tz = TimeZone::get(name)
            .map_err(|_| laravel::abort_with(422, format!("Unknown time zone {name:?}")))?;
        Schedule::new(tz, &self.week, &self.exceptions)
    }
}

/// The package configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenHoursConfig {
    /// `OPEN_HOURS_TIMEZONE`, default `UTC`; used when the settings leave it empty.
    pub timezone: String,
    /// `OPEN_HOURS_TIME_FORMAT` (strftime), default `%H:%M`.
    pub time_format: String,
}

impl Default for OpenHoursConfig {
    fn default() -> Self {
        Self {
            timezone: "UTC".to_owned(),
            time_format: "%H:%M".to_owned(),
        }
    }
}

fn config() -> OpenHoursConfig {
    laravel::config::config()
        .section::<OpenHoursConfig>()
        .clone()
}

/// The stored settings, or the defaults while none are stored or the settings table can't be
/// read (migrations pending), like the PHP package.
pub async fn settings() -> OpenHoursSettings {
    laravel_rust_settings::get::<OpenHoursSettings>()
        .await
        .unwrap_or_default()
}

/// Validates and stores the settings.
///
/// # Errors
///
/// `422` for invalid settings, or a database failure.
pub async fn save(settings: &OpenHoursSettings) -> laravel::Result<()> {
    settings.schedule(&config().timezone)?;
    laravel_rust_settings::save(settings).await
}

/// The schedule of the stored settings.
///
/// # Errors
///
/// `422` when the stored settings are invalid.
pub async fn schedule() -> laravel::Result<Schedule> {
    settings().await.schedule(&config().timezone)
}

/// Whether the business is open at a moment and when that changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub open: bool,
    /// The moment asked.
    pub at: Timestamp,
    /// The next close when open, the next opening when closed; `None` when it never changes.
    pub next: Option<Timestamp>,
    /// The note of the exception that applies today.
    pub note: Option<String>,
    tz: TimeZone,
    time_format: String,
}

/// The status at `at`.
///
/// # Errors
///
/// As [`schedule`].
pub async fn status_at(at: Timestamp) -> laravel::Result<Status> {
    let schedule = schedule().await?;
    let open = schedule.is_open_at(at);
    Ok(Status {
        open,
        at,
        next: if open {
            schedule.next_close(at)
        } else {
            schedule.next_open(at)
        },
        note: schedule.note(at),
        tz: schedule.time_zone().clone(),
        time_format: config().time_format,
    })
}

/// The status now (the app clock, so tests can travel).
///
/// # Errors
///
/// As [`schedule`].
pub async fn status() -> laravel::Result<Status> {
    status_at(laravel::now().timestamp()).await
}

/// Whether the business is open now.
///
/// # Errors
///
/// As [`schedule`].
pub async fn is_open() -> laravel::Result<bool> {
    Ok(status().await?.open)
}

const fn day_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "Monday",
        Weekday::Tuesday => "Tuesday",
        Weekday::Wednesday => "Wednesday",
        Weekday::Thursday => "Thursday",
        Weekday::Friday => "Friday",
        Weekday::Saturday => "Saturday",
        Weekday::Sunday => "Sunday",
    }
}

impl Status {
    /// The status line: `Open now · closes at 18:00`, `Closed · opens Monday at 09:00`.
    #[must_use]
    pub fn text(&self) -> String {
        let Some(next) = self.next else {
            return if self.open { "Open now" } else { "Closed" }.to_owned();
        };
        let next = next.to_zoned_datetime(self.tz.clone());
        let at = self.at.to_zoned_datetime(self.tz.clone());
        let clock = next.strftime(&self.time_format).to_string();
        let same_day = next.date() == at.date();
        match (self.open, same_day) {
            (true, true) => format!("Open now · closes at {clock}"),
            (true, false) => format!("Open now · closes {} at {clock}", day_name(next.weekday())),
            (false, true) => format!("Closed · opens at {clock}"),
            (false, false) => format!("Closed · opens {} at {clock}", day_name(next.weekday())),
        }
    }
}

/// The status line now.
///
/// # Errors
///
/// As [`schedule`].
pub async fn status_text() -> laravel::Result<String> {
    Ok(status().await?.text())
}

/// Reads `OPEN_HOURS_*`. Register `SettingsServiceProvider` too for the `settings` table,
/// unless a PHP app already created it.
pub struct OpenHoursServiceProvider;

impl ServiceProvider for OpenHoursServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        let defaults = OpenHoursConfig::default();
        config.set(OpenHoursConfig {
            timezone: env.get("OPEN_HOURS_TIMEZONE").unwrap_or(defaults.timezone),
            time_format: env
                .get("OPEN_HOURS_TIME_FORMAT")
                .unwrap_or(defaults.time_format),
        });
    }

    fn register(&self, _app: &mut Registrar) {}
}
