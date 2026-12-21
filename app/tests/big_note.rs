//! A 1 MB note in the WYSIWYG editor, typed into while a save runs: every
//! keystroke must still reach the disk. Slow in debug builds:
//! `cargo test -p nsh-app-corvi --release --test big_note -- --ignored`.

use nsh_core::platform::{Idiom, Os};
use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage};
use std::{fs, path::Path, time::Duration};

fn start_app(vault: &Path) -> Headless {
    let storage = vec![(
        "corvi.last-vault".to_owned(),
        vault.to_string_lossy().into_owned(),
    )];
    Headless::start(EngineConfig {
        viewport: Size::new(Points(1280.0), Points(800.0)),
        storage: Some(MemoryStorage::new(storage)),
        environment: nsh_engine::Environment {
            os: Os::MacOs,
            idiom: Idiom::Desktop,
            ..Default::default()
        },
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>())
    })
    .unwrap()
}

#[test]
#[ignore = "slow: a 1 MB note; run with --release --ignored"]
fn typing_during_a_save_still_saves() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("corvi-big-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let file = "long-1MB.md";
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fixtures/long")
            .join(file),
        dir.join(file),
    )
    .unwrap();
    let mut app = start_app(&dir);
    app.wait_for_within("id:note-editor", Duration::from_secs(20))?;
    for i in 0..203 {
        app.type_text(
            "id:note-editor",
            if i < 3 {
                "a"
            } else if i % 10 == 9 {
                " "
            } else {
                "â"
            },
        )?;
    }
    app.type_text("id:note-editor", "lưu0")?;
    let r = app.wait_until("saved", Duration::from_secs(15), |_| {
        fs::read_to_string(dir.join(file)).is_ok_and(|t| t.contains("lưu0"))
    });
    let _ = fs::remove_dir_all(&dir);
    r
}
