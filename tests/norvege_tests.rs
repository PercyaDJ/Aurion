//! The trip itself: every night from 19 to 30 March 2027 between Tromsø and
//! Senja, on Norwegian time (its own program: the time zone is global). The
//! clock goes from 02:00 to 03:00 in the night of 27 to 28 March.

use std::path::Path;
use std::sync::Arc;

use aurion::adapters::pc::{CameraMock, NetworkMock, SkyPattern, StorageMock, SystemMock, TokioClock};
use aurion::core::config::{AppConfig, LocationConfig};
use aurion::core::models::{OutputFormat, Phase};
use aurion::core::orchestrator::Orchestrator;
use aurion::core::sky::{night_between, sky_state};
use aurion::core::time::{hm, local_earliest, local_tz, reset_local_tz, secs_between, CivilDateTime, ZonedDateTime};
use aurion::ports::storage::StoragePort;
use aurion::web::{AppState, Paths};

const PLACES: [(&str, f64, f64); 2] = [("Tromsø", 69.65, 18.96), ("Senja", 69.30, 17.00)];

fn norwegian_time() {
    std::env::set_var("TZ", "Europe/Oslo");
    reset_local_tz();
}

fn local(day: i8, hour: i8, minute: i8) -> ZonedDateTime {
    local_earliest(jiff::civil::date(2027, 3, day).at(hour, minute, 0, 0), &local_tz()).unwrap()
}

/// A night started from the phone at `from`: hours of its photos.
async fn night(from: &ZonedDateTime, configure: impl FnOnce(&mut AppConfig)) -> Vec<ZonedDateTime> {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("key");
    std::fs::create_dir_all(&key).unwrap();
    let mut c = AppConfig::default();
    c.storage.mount_point = key.to_string_lossy().into();
    c.capture.output_format = OutputFormat::Jpg;
    c.capture.capture_interval_secs = 300;
    c.capture.watch_interval_secs = 300;
    c.time_range.duration_hours = None;
    configure(&mut c);
    c.validate().unwrap();
    let state = AppState::with_paths(c, Paths::from_config_dir(&dir.path().join("config"))).with_system_actions(false);
    *state.phase.write().await = Phase::Disconnect;
    let (storage, system) = (StorageMock::new(key.clone()), SystemMock::new());
    storage.mount().await.unwrap();
    let orch = Orchestrator::new(state, CameraMock::with_pattern(SkyPattern::Dark), storage, system.clone())
        .with_network(Box::new(NetworkMock::new()))
        .with_clock(Arc::new(TokioClock::new(from.timestamp())));
    tokio::time::timeout(std::time::Duration::from_secs(24 * 3600), orch.run()).await.expect("the night ends").unwrap();
    assert_eq!(system.shutdown_count(), 1);
    photos(&key)
}

fn photos(key: &Path) -> Vec<ZonedDateTime> {
    let nights: Vec<_> = std::fs::read_dir(key.join("sessions")).unwrap().flatten().collect();
    assert_eq!(nights.len(), 1, "one folder for the night");
    let mut names: Vec<String> = std::fs::read_dir(nights[0].path().join("JPG")).unwrap().flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("aurora_")).collect();
    names.sort();
    // The order of the names is the order of the photos
    let numbers: Vec<u64> = names.iter().map(|n| aurion::core::layout::parse_frame_number(n).unwrap()).collect();
    assert!(numbers.windows(2).all(|w| w[1] == w[0] + 1), "{:?}", numbers);
    names.iter()
        .map(|n| local_earliest(CivilDateTime::strptime("%Y%m%d_%H%M%S", &n[7..22]).unwrap(), &local_tz()).expect("an hour that exists"))
        .collect()
}

/// Within the photo interval; dusk and dawn are known to 2 minutes.
fn check_whole_night(at: &[ZonedDateTime], from: &ZonedDateTime, to: &ZonedDateTime) {
    let (first, last) = (at.first().unwrap(), at.last().unwrap());
    assert!((-130..=400).contains(&secs_between(from, first)), "first photo {} for {}", first, from);
    assert!((-400..=130).contains(&secs_between(to, last)), "last photo {} for {}", last, to);
    assert!(at.windows(2).all(|w| secs_between(&w[0], &w[1]) <= 330), "no hole in the night");
}

#[tokio::test(start_paused = true)]
async fn every_night_of_the_trip_from_dusk_to_dawn() {
    norwegian_time();
    for day in 19..=30 {
        let (name, latitude, longitude) = PLACES[day as usize % 2];
        let place = LocationConfig { name: name.into(), latitude, longitude };
        let from = local(day, 17, 30);
        let (dusk, dawn) = night_between(&from, place.place(), -12.0).expect("a real night");
        let hours = secs_between(&dusk, &dawn) as f64 / 3600.0;
        println!("{day} mars, {name} : {} -> {} ({hours:.1} h)", dusk.strftime("%H:%M"), dawn.strftime("%H:%M"));
        let at = night(&from, |c| {
            c.time_range.auto_twilight = true;
            c.location = Some(place.clone());
        })
        .await;
        check_whole_night(&at, &dusk, &dawn);
        assert!(at.iter().all(|t| sky_state(t.timestamp(), place.place()).sun_alt_deg < -11.5), "dark sky only");
    }
}

/// 27 to 28 March: the hour that does not exist is neither lost nor added.
#[tokio::test(start_paused = true)]
async fn the_night_the_clock_changes() {
    norwegian_time();
    let from = local(27, 20, 0);
    let at = night(&from, |c| c.time_range.duration_hours = Some(8.0)).await;
    let end = local(28, 5, 0);
    assert_eq!(secs_between(&from, &end), 8 * 3600);
    check_whole_night(&at, &from, &end);

    let at = night(&from, |c| {
        c.time_range.start = hm(21, 0);
        c.time_range.end = hm(5, 0);
    })
    .await;
    check_whole_night(&at, &local(27, 21, 0), &end);
}
