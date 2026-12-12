use std::collections::BTreeMap;

use laravel::config::Env;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel::time::tz::TimeZone;
use laravel_rust_open_hours::{
    Exception, OpenHoursServiceProvider, Schedule, is_open, save, settings, status, status_text,
};
use laravel_rust_settings::SettingsServiceProvider;

fn sp() -> TimeZone {
    TimeZone::get("America/Sao_Paulo").unwrap()
}

fn at(s: &str) -> Timestamp {
    format!("{s}:00[America/Sao_Paulo]")
        .replace(' ', "T")
        .parse::<laravel::time::ZonedDateTime>()
        .unwrap()
        .timestamp()
}

fn week(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    pairs
        .iter()
        .map(|(d, h)| ((*d).to_owned(), h.iter().map(|s| (*s).to_owned()).collect()))
        .collect()
}

#[test]
fn schedule_engine() {
    let s = Schedule::new(
        sp(),
        &week(&[
            ("monday", &["09:00-12:00", "13:00-18:00"]),
            ("friday", &["22:00-02:00"]), // overnight into Saturday
            ("sunday", &["00:00-24:00"]),
        ]),
        &[
            Exception {
                date: "12-25".into(),
                note: Some("Christmas".into()),
                ..Exception::default()
            },
            Exception {
                date: "2026-12-14".into(), // a Monday
                hours: vec!["10:00-11:00".into()],
                note: None,
            },
        ],
    )
    .unwrap();
    for (when, want) in [
        ("2026-12-07 08:59", false),
        ("2026-12-07 09:00", true),
        ("2026-12-07 12:30", false),
        ("2026-12-07 17:59", true),
        ("2026-12-07 18:00", false),
        ("2026-12-11 23:00", true),
        ("2026-12-12 01:59", true),
        ("2026-12-12 02:00", false),
        ("2026-12-13 12:00", true),
        ("2026-12-14 09:30", false),
        ("2026-12-14 10:30", true),
        ("2028-12-25 10:00", false), // yearly exception on a Monday
        ("2028-12-18 10:00", true),
    ] {
        assert_eq!(s.is_open_at(at(when)), want, "{when}");
    }
    assert_eq!(s.note(at("2030-12-25 10:00")).as_deref(), Some("Christmas"));
    assert_eq!(
        s.hours_on(at("2026-12-07 10:00")),
        ["09:00-12:00", "13:00-18:00"]
    );

    assert_eq!(
        s.next_open(at("2026-12-07 12:30")),
        Some(at("2026-12-07 13:00"))
    );
    assert_eq!(
        s.next_open(at("2026-12-07 18:30")),
        Some(at("2026-12-11 22:00"))
    );
    assert_eq!(
        s.next_close(at("2026-12-11 23:00")),
        Some(at("2026-12-12 02:00"))
    );
    assert_eq!(
        s.next_close(at("2026-12-13 10:00")),
        Some(at("2026-12-14 00:00"))
    );

    let all_days: Vec<(&str, &[&str])> = laravel_rust_open_hours::DAYS
        .iter()
        .map(|d| (*d, &["00:00-24:00"][..]))
        .collect();
    let always = Schedule::new(TimeZone::UTC, &week(&all_days), &[]).unwrap();
    assert_eq!(always.next_close(Timestamp::now()), None);
    let never = Schedule::new(TimeZone::UTC, &BTreeMap::new(), &[]).unwrap();
    assert_eq!(never.next_open(Timestamp::now()), None);
}

#[test]
fn invalid_definitions() {
    for bad in [
        week(&[("monday", &["9-18"])]),
        week(&[("monday", &["25:00-26:00"])]),
        week(&[("monday", &["09:00-12:00", "11:00-13:00"])]),
        week(&[("funday", &["09:00-12:00"])]),
    ] {
        assert!(Schedule::new(TimeZone::UTC, &bad, &[]).is_err(), "{bad:?}");
    }
    let date = |d: &str| Exception {
        date: d.into(),
        ..Exception::default()
    };
    assert!(Schedule::new(TimeZone::UTC, &BTreeMap::new(), &[date("25/12")]).is_err());
    assert!(Schedule::new(TimeZone::UTC, &BTreeMap::new(), &[date("02-29")]).is_ok());
}

#[tokio::test]
async fn stored_settings_and_status() -> laravel::Result<()> {
    let app = Application::configure()
        .replace_env(Env::from_iter([
            ("APP_ENV", "testing"),
            ("DB_CONNECTION", "primary"),
            ("DATABASE_URL", "sqlite://target/open-hours.sqlite?mode=rwc"),
            ("OPEN_HOURS_TIMEZONE", "America/Sao_Paulo"),
        ]))
        .with_providers(|providers| {
            providers.add(SettingsServiceProvider);
            providers.add(OpenHoursServiceProvider);
        })
        .refresh_database()
        .create();
    app.travel_to(at("2026-12-07 10:00"));
    app.scope(async || status_text().await).await.map(|t| {
        assert_eq!(t, "Open now · closes at 18:00");
    })?;
    app.travel_to(at("2026-12-11 19:00")); // Friday evening
    assert_eq!(
        app.scope(async || status_text().await).await?,
        "Closed · opens Monday at 09:00"
    );

    app.scope(async || {
        let mut s = settings().await;
        s.week.insert("saturday".into(), vec!["10:00-14:00".into()]);
        s.exceptions = vec![Exception {
            date: "2026-12-12".into(),
            ..Exception::default()
        }];
        save(&s).await?;
        let mut bad = s.clone();
        bad.week = BTreeMap::from([("monday".into(), vec!["x".into()])]);
        assert!(save(&bad).await.is_err());
        assert_eq!(settings().await, s);
        Ok::<(), laravel::Error>(())
    })
    .await?;

    app.travel_to(at("2026-12-12 11:00")); // Saturday, closed by exception
    assert!(!app.scope(async || is_open().await).await?);
    app.travel_to(at("2026-12-19 11:00"));
    let st = app.scope(async || status().await).await?;
    assert!(st.open);
    assert_eq!(st.text(), "Open now · closes at 14:00");
    Ok(())
}
