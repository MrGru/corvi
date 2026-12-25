//! The settings that change the whole app. In a process of its own: the
//! language is the process's, and `app.rs` runs many apps side by side.

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use nsh_core::platform::{Idiom, Os};
use nsh_engine::{EngineConfig, Environment, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage};

const LONG: Duration = Duration::from_secs(10);

fn vault() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("corvi-language-{}", std::process::id()));
    nsh_app_corvi::sample::write(&dir).unwrap();
    dir
}

fn start(vault: &std::path::Path) -> (Headless, Arc<MemoryStorage>) {
    let storage = MemoryStorage::new([(
        "corvi.last-vault".to_owned(),
        vault.to_string_lossy().into_owned(),
    )]);
    let app = Headless::start(EngineConfig {
        viewport: Size::new(Points(1280.0), Points(800.0)),
        storage: Some(storage.clone()),
        environment: Environment {
            os: Os::MacOs,
            idiom: Idiom::Desktop,
            ..Default::default()
        },
        ..EngineConfig::new(Root::of::<nsh_app_corvi::App>())
    })
    .unwrap();
    (app, storage)
}

/// English in the settings: every label changes at once, what was typed
/// stays, and the choice outlives the run. So does the color theme.
#[test]
fn the_language_and_the_theme_are_settings() -> Result<(), String> {
    // The engine logs a binding that panics and goes on: count them here.
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        PANICS.fetch_add(1, Ordering::Relaxed);
        hook(info);
    }));
    let vault = vault();
    let (mut app, storage) = start(&vault);
    app.wait_for_within("id:note-editor", LONG)?;
    app.press_key("Meta+N")?;
    app.wait_for_within("text:/Viết gì đó, hoặc gõ/", LONG)?;
    app.type_text("id:note-editor", "Chữ của tôi")?;
    app.press_key("Meta+Comma")
        .or_else(|_| app.press("label:Cài đặt"))?;
    app.wait_for_within("text:Giao diện", LONG)?;
    app.press("text:Giao diện")?;
    app.wait_for_within("text:Giấy", LONG)?;
    app.press("text:Giấy")?;
    app.press("text:Chung")?;
    app.wait_for_within("label:Ngôn ngữ: Tiếng Việt", LONG)?;
    app.press("label:Ngôn ngữ: Tiếng Việt")?;
    app.wait_for_within("text:English", LONG)?;
    app.press("text:English")?;
    app.wait_for_within("label:Language: English", LONG)?;
    app.press("label:Close")?;
    app.wait_for_gone("label:Language: English", LONG)?;
    app.wait_for("text:Search")?;
    app.wait_for("text:Collections")?;
    app.wait_until("typed text stays", LONG, |s| {
        s.count("text:Chữ của tôi").unwrap_or(0) >= 3
    })?;
    let typed = |v: &PathBuf| {
        fs::read_dir(v)
            .unwrap()
            .flatten()
            .any(|e| fs::read_to_string(e.path()).is_ok_and(|t| t.contains("Chữ của tôi")))
    };
    app.wait_until("saved", LONG, |_| typed(&vault))?;
    app.press("label:More")?;
    app.wait_for_within("text:Details & properties", LONG)?;
    app.press_key("Escape")?;
    let kept = storage.entries()["corvi.settings"].clone();
    assert!(
        kept.contains("\"language\":\"en\"") && kept.contains("\"theme\":\"paper\""),
        "{kept}"
    );
    let panics = PANICS.load(Ordering::Relaxed);
    assert_eq!(panics, 0, "what the old contents left behind still ran");
    Ok(())
}
