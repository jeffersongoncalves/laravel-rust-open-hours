![Laravel Rust Open Hours](banners/laravel-rust-open-hours.png)

# Laravel Rust Open Hours

[![Release](https://img.shields.io/github/v/release/jeffersongoncalves/laravel-rust-open-hours?style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-open-hours/releases)
[![Tests](https://img.shields.io/github/actions/workflow/status/jeffersongoncalves/laravel-rust-open-hours/tests.yml?branch=main&label=tests&style=flat-square)](https://github.com/jeffersongoncalves/laravel-rust-open-hours/actions/workflows/tests.yml)
[![License](https://img.shields.io/github/license/jeffersongoncalves/laravel-rust-open-hours?style=flat-square)](LICENSE.md)

A business's opening hours for a [Laravel for Rust](https://laravel.com/rust/docs) app: a weekly schedule, holidays and special dates (once or every year) and a timezone, stored as a settings group, with open/closed answers, the next opening or closing time and a status line.

A Rust take on [jeffersongoncalves/laravel-open-hours](https://github.com/jeffersongoncalves/laravel-open-hours), the base of [filament-open-hours](https://github.com/jeffersongoncalves/filament-open-hours). Its own schedule engine replaces spatie/opening-hours; the settings rows are the PHP package's (group `open-hours`), read and written with [laravel-rust-settings](https://github.com/jeffersongoncalves/laravel-rust-settings), so a PHP app and a Rust app can share them. Same design as [laravel-go-open-hours](https://github.com/jeffersongoncalves/laravel-go-open-hours).

> Laravel for Rust is in beta (0.x). This crate follows it and may break with it until 1.0.

## Installation

```toml
[dependencies]
jeffersongoncalves-laravel-rust-open-hours = "0.1"
```

```rust
providers.add(laravel_rust_settings::SettingsServiceProvider); // unless the PHP app created `settings`
providers.add(laravel_rust_open_hours::OpenHoursServiceProvider);
```

| Env | Default | |
|---|---|---|
| `OPEN_HOURS_TIMEZONE` | `UTC` | used when the settings leave `timezone` empty |
| `OPEN_HOURS_TIME_FORMAT` | `%H:%M` | strftime format of the status line |

While nothing is stored, the schedule is Monday to Friday 09:00-18:00.

## Usage

```rust
use laravel_rust_open_hours::*;

let mut s = settings().await;                              // stored, or the defaults
s.week.insert("saturday".into(), vec!["10:00-14:00".into()]);
s.week.insert("friday".into(), vec!["09:00-12:00".into(), "22:00-02:00".into()]); // overnight
s.exceptions.push(Exception { date: "12-25".into(), note: Some("Christmas".into()), ..Default::default() }); // every year, closed
s.exceptions.push(Exception { date: "2026-12-31".into(), hours: vec!["09:00-13:00".into()], note: None });
save(&s).await?;                                           // validates first

is_open().await?;
let st = status().await?;   // Status { open, at, next, note }
st.text();                  // "Open now · closes at 18:00", "Closed · opens Monday at 09:00"
status_text().await?;
status_at(timestamp).await?;

let schedule = schedule().await?;
schedule.is_open_at(t); schedule.next_open(t); schedule.next_close(t); schedule.hours_on(t);
```

Ranges are `HH:MM-HH:MM`; one that ends at or before its start runs overnight, and `24:00` closes at midnight. Exceptions take `YYYY-MM-DD` (once) or `MM-DD` (every year); no hours = closed. `next_open` / `next_close` look about a year ahead and return `None` past that (open 24/7, never open). `status()` uses the app clock, so tests can `travel_to`.

## Errors

Invalid settings (unknown day, bad or overlapping range, bad exception date, unknown time zone) are a `422` error; `save` refuses them. `settings()` falls back to the defaults when the table can't be read, like the PHP package.

## Testing

```bash
cargo test
```

## License

MIT. See [LICENSE.md](LICENSE.md).
