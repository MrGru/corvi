//! The update button: a packaged app (its `nsh-updater.json`) that asks a
//! stand-in for GitHub whether there is a newer version.

use std::{sync::Arc, time::Duration};

use nsh_core::platform::{Idiom, Os};
use nsh_engine::{Assets, EngineConfig, Environment, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubResponse};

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

/// The app of version 1.2.0, while GitHub's latest release is `latest`.
fn start(latest: &str) -> Headless {
    let dir = std::env::temp_dir().join(format!("corvi-updates-{}-{latest}", std::process::id()));
    nsh_app_corvi::sample::write(&dir).unwrap();
    let asset = r#"{"url":"a.tar.gz","sha256":"00","size":1}"#;
    let mut manifest = StubResponse::default();
    manifest.status = 200;
    manifest.body = format!(
        r#"{{"id":"dev.corvi.notes","version":"{latest}","platforms":{{
            "macos-aarch64":{asset},"macos-x86_64":{asset},
            "linux-x86_64":{asset},"linux-aarch64":{asset},"windows-x86_64":{asset}}}}}"#
    )
    .into_bytes();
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
            manifest,
        )]))),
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
