//! The update button: a packaged app (its `nsh-updater.json`) that asks a
//! stand-in for GitHub whether there is a newer version.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use nsh_core::{
    platform::{Idiom, Os},
    time::Clock,
};
use nsh_engine::{Assets, EngineConfig, Environment, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse, StubRoute};

const LONG: Duration = Duration::from_secs(10);

struct Package;

impl Assets for Package {
    fn read(&self, uri: &str) -> Result<Vec<u8>, String> {
        match uri {
            "asset:/nsh-updater.json" => Ok(br#"{"id":"dev.corvi.notes","version":"1.2.0",
                "github":"MrGru/corvi"}"#
                .to_vec()),
            _ => Err("none".into()),
        }
    }
}

/// What GitHub answers while the latest release is `latest`.
fn release(latest: &str) -> StubResponse {
    let asset = r#"{"url":"a.tar.gz","sha256":"00","size":1}"#;
    let mut manifest = StubResponse::default();
    manifest.status = 200;
    manifest.body = format!(
        r#"{{"id":"dev.corvi.notes","version":"{latest}","platforms":{{
            "macos-aarch64":{asset},"macos-x86_64":{asset},
            "linux-x86_64":{asset},"linux-aarch64":{asset},"windows-x86_64":{asset}}}}}"#
    )
    .into_bytes();
    manifest
}

fn vault(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("corvi-updates-{}-{name}", std::process::id()));
    nsh_app_corvi::sample::write(&dir).unwrap();
    dir
}

/// The app of version 1.2.0, while GitHub's latest release is `latest`.
fn start(latest: &str) -> Headless {
    start_with(latest, release(latest).into(), Clock::system())
}

fn start_with(name: &str, latest: StubRoute, clock: Clock) -> Headless {
    let dir = vault(name);
    Headless::start(EngineConfig {
        viewport: Size::new(Points(1280.0), Points(800.0)),
        storage: Some(MemoryStorage::new([(
            "corvi.last-vault".to_owned(),
            dir.to_string_lossy().into_owned(),
        )])),
        environment: Environment {
            os: Os::MacOs,
            idiom: Idiom::Desktop,
            ..Default::default()
        },
        network: Some(Arc::new(StubNetwork::new([(
            "GET https://github.com/MrGru/corvi/releases/latest/download/latest.json".to_owned(),
            latest,
        )]))),
        clock,
        assets: Some(Arc::new(Package)),
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>())
    })
    .unwrap()
}

#[test]
fn a_newer_version_shows_the_button() {
    let mut app = start("1.3.0");
    app.wait_for_within("label:Cập nhật lên Corvi 1.3.0", LONG)
        .unwrap();
}

#[test]
fn the_same_version_shows_none() {
    let mut app = start("1.2.0");
    app.wait_for_within("label:Cài đặt", LONG).unwrap();
    app.wait(Duration::from_secs(1)).unwrap();
    app.wait_for_gone("id:update", LONG).unwrap();
}

/// The computer slept (no timer came due) and a version came out meanwhile:
/// coming back to the app's window finds it, though not at once after a look.
#[test]
fn coming_back_to_the_app_looks_again() {
    let latest = Arc::new(Mutex::new("1.2.0"));
    let answer = latest.clone();
    let began = SystemTime::now();
    let mut app = start_with(
        "focus",
        StubRoute::Handler(Arc::new(move |_, reply| {
            reply.send(release(*answer.lock().unwrap()));
        })),
        Clock::manual(began),
    );
    app.wait_for_within("label:Cài đặt", LONG).unwrap();
    app.wait_for_gone("id:update", LONG).unwrap();
    *latest.lock().unwrap() = "1.3.0";

    let other = vault("other");
    let leave_and_return = |app: &mut Headless| {
        app.on_open_dialog(vec![other.clone()]).unwrap();
        app.press_key("Meta+P").unwrap();
        app.type_text("text:Gõ tên lệnh…", "cua so moi").unwrap();
        app.press("text:/Mở kho.*cửa sổ/").unwrap();
        app.wait_until("two windows", LONG, |s| s.count("id:note-editor") == Ok(2))
            .unwrap();
        let id = app
            .window_ids()
            .unwrap()
            .into_iter()
            .find(|id| id != "main")
            .unwrap();
        app.press_window_close(&id).unwrap();
        assert!(app.window_state("main").unwrap().unwrap().focused);
    };
    leave_and_return(&mut app);
    app.wait_for_gone("id:update", LONG).unwrap();

    app.set_system_time(began + Duration::from_secs(8 * 60 * 60))
        .unwrap();
    leave_and_return(&mut app);
    app.wait_for_within("label:Cập nhật lên Corvi 1.3.0", LONG)
        .unwrap();
}
