//! Measurements B and C on the real engine, headless.
//!
//!   cargo test -p nsh-app-corvi --release --test perf -- --ignored --nocapture --test-threads=1
//!
//! What these numbers are: wall-clock time for the engine to take a step
//! (a key, a press, a scroll frame) and finish the batch it makes, with the
//! headless text measure and no native views. They are proxies for "key to
//! frame": they leave out the platform's layout, drawing and presentation,
//! which `nsh run --fps` on the real window measures. Counts (rows created
//! while scrolling) are exact.
//!
//! B: an editor and a virtual list over data in RAM, no parser, index or disk.
//! C: the whole app on the seed-42 fixtures (`fixtures/S`, `fixtures/M`,
//!    `fixtures/long`; make them with corvi-bench first).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use nsh_base::editor;
use nsh_core::{
    MountItem,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_engine::{EngineConfig, Points, Root, Size};
use nsh_testing::{Headless, MemoryStorage};
use serde_json::{Value, json};

const LONG: Duration = Duration::from_secs(120);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn stats(mut ms: Vec<f64>) -> Value {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let at = |p: f64| ms[((ms.len() as f64 * p).ceil() as usize).clamp(1, ms.len()) - 1];
    let mut v = json!({ "n": ms.len(), "p50": at(0.50), "p95": at(0.95), "max": ms[ms.len() - 1] });
    if ms.len() >= 100 {
        v["p99"] = json!(at(0.99));
    }
    v
}

fn timed(f: impl FnOnce() -> Result<(), String>) -> Result<f64, String> {
    let t = Instant::now();
    f()?;
    Ok(t.elapsed().as_secs_f64() * 1000.0)
}

fn sh(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

fn machine() -> Value {
    json!({
        "model": sh("sysctl", &["-n", "hw.model"]),
        "cpu": sh("sysctl", &["-n", "machdep.cpu.brand_string"]),
        "ram_gib": sh("sysctl", &["-n", "hw.memsize"]).parse::<f64>().unwrap_or(0.0) / 1073741824.0,
        "os": format!("macOS {}", sh("sw_vers", &["-productVersion"])),
        "rustc": sh("rustc", &["--version"]),
        "nsh": "0.9.0",
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "corvi": env!("CARGO_PKG_VERSION"),
    })
}

fn write_result(name: &str, mut v: Value) {
    v["schema"] = json!(1);
    v["seed"] = json!(42);
    v["machine"] = machine();
    v["what"] = json!(
        "engine step to applied batch, headless (proxy: no native layout, drawing or presentation)"
    );
    let out = root()
        .join("bench-results")
        .join(format!("{name}-mac-m1.json"));
    fs::write(&out, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    println!(
        "{} → {}",
        serde_json::to_string_pretty(&v).unwrap(),
        out.display()
    );
}

fn rss_mib() -> f64 {
    sh("ps", &["-o", "rss=", "-p", &std::process::id().to_string()])
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}

/// Counts the native views created from now on.
fn creates(app: &mut Headless) -> Arc<AtomicU64> {
    let n = Arc::new(AtomicU64::new(0));
    let c = n.clone();
    app.observe(move |_, batch| {
        let k = batch
            .items
            .iter()
            .filter(|i| matches!(i, MountItem::Create { .. }))
            .count();
        c.fetch_add(k as u64, Ordering::Relaxed);
    });
    n
}

fn desktop(viewport: (f32, f32)) -> EngineConfig {
    EngineConfig {
        viewport: Size::new(Points(viewport.0), Points(viewport.1)),
        environment: nsh_engine::Environment {
            os: Os::MacOs,
            idiom: Idiom::Desktop,
            ..Default::default()
        },
        ..EngineConfig::new(Root::of::<BenchB>())
    }
}

// -- B -------------------------------------------------------------------

static B_DOC: Mutex<String> = Mutex::new(String::new());
static B_ROWS: Mutex<usize> = Mutex::new(0);

/// B: what NSH alone costs. A list of rows of two heights and an editor,
/// both over strings in RAM.
#[component]
fn BenchB() -> impl IntoElement {
    let rows = *B_ROWS.lock().unwrap();
    let doc = B_DOC.lock().unwrap().clone();
    let content = move || {
        view()
            .flex_1()
            .flex_row()
            .child(
                list(
                    move || rows,
                    |at| {
                        let tall = move || at.index() % 7 == 0;
                        view()
                            .px_3()
                            .justify_center()
                            .h(move || px(if tall() { 52.0 } else { 28.0 }))
                            .child(
                                text(move || format!("Dòng {} · ghi chú tiếng Việt", at.index()))
                                    .number_of_lines(1),
                            )
                    },
                )
                .estimated_item_size(px(31.0))
                .test_id("b-list")
                .w(px(280.0)),
            )
            .child(
                editor()
                    .default_value(Some(SharedString::from(doc.clone())))
                    .language("md")
                    .soft_wrap(true)
                    .test_id("b-editor")
                    .flex_1(),
            )
    };
    nsh_core::element::desktop::window()
        .id("main")
        .title("B")
        .content(content)
}

fn doc_of(bytes: usize) -> String {
    let line = "Tôi đang ghi chú tiếng Việt, kèm [[liên kết]] và #thẻ trong Markdown.\n";
    line.repeat(bytes / line.len() + 1)
}

/// 3 warm-up keys, then `n` keys, each timed.
fn keys(app: &mut Headless, sel: &str, n: usize) -> Result<Vec<f64>, String> {
    for _ in 0..3 {
        app.type_text(sel, "a")?;
    }
    (0..n)
        .map(|i| timed(|| app.type_text(sel, if i % 10 == 9 { " " } else { "â" })))
        .collect()
}

/// Scrolls `sel` down `frames` display frames (10 pt each) in steps of 30.
fn scroll_frames(
    app: &mut Headless,
    sel: &str,
    frames: usize,
) -> Result<(Vec<f64>, usize), String> {
    let mut per_frame = Vec::new();
    let mut done = 0;
    while done < frames {
        let ms = timed(|| app.scroll(sel, Points(300.0)))?;
        per_frame.push(ms / 30.0);
        done += 30;
    }
    Ok((per_frame, done))
}

#[test]
#[ignore = "measurement: run with --release --ignored"]
fn measure_b() -> Result<(), String> {
    let mut out = json!({ "measurement": "B (NSH, input + virtual list, data in RAM; no parser, index or disk)" });

    // Typing, by document size.
    *B_ROWS.lock().unwrap() = 1000;
    for (label, bytes) in [("10KB", 10_000), ("100KB", 100_000), ("1000KB", 1_000_000)] {
        *B_DOC.lock().unwrap() = doc_of(bytes);
        let mut app = None;
        let open = timed(|| {
            let mut a = Headless::start(desktop((1280.0, 800.0))).map_err(|e| e.to_string())?;
            a.wait_for_within("id:b-editor", LONG)?;
            app = Some(a);
            Ok(())
        })?;
        let mut app = app.unwrap();
        let k = keys(&mut app, "id:b-editor", 200)?;
        out["open_ms"][label] = json!(open);
        out["keystroke_ms"][label] = stats(k);
    }

    // Scrolling, by list size: the rows made should not grow with it.
    *B_DOC.lock().unwrap() = doc_of(10_000);
    for rows in [1_000usize, 10_000, 100_000] {
        *B_ROWS.lock().unwrap() = rows;
        let mut app = Headless::start(desktop((1280.0, 800.0))).map_err(|e| e.to_string())?;
        app.wait_for_within("text:Dòng 0 · ghi chú tiếng Việt", LONG)?;
        let made = creates(&mut app);
        let (per_frame, frames) = scroll_frames(&mut app, "id:b-list", 600)?;
        let slow = per_frame.iter().filter(|&&f| f > 16.7).count();
        out["scroll"][rows.to_string()] = json!({
            "frames": frames,
            "frame_ms": stats(per_frame),
            "frames_over_16_7ms": slow,
            "views_created_while_scrolling": made.load(Ordering::Relaxed),
        });
    }
    out["rss_mib_end"] = json!(rss_mib());
    write_result("B", out);
    Ok(())
}

// -- C -------------------------------------------------------------------

/// C measures NSH's standard input (the plan's choice to test first): the
/// Markdown source editor, not the WYSIWYG one the app opens by default.
fn source_mode(app: &mut Headless) -> Result<(), String> {
    app.press("label:Thêm")?;
    app.press("role:menuitem >> text:Markdown")?;
    app.wait_for("id:note-editor")?;
    Ok(())
}

fn start_app(vault: &Path) -> Result<Headless, String> {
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
    .map_err(|e| e.to_string())
}

/// Where the app keeps the index of `vault` (see `Store::index_path`): the
/// engine has no cache dir here, so the temp dir.
fn drop_index(vault: &Path) {
    let key = corvi_core::text::fnv64(vault.to_string_lossy().as_bytes());
    for base in [
        std::env::temp_dir().join("corvi"),
        nsh_core::cache_dir().unwrap_or_default(),
    ] {
        let _ = fs::remove_file(base.join(format!("index-{key:016x}.sqlite")));
    }
}

fn title_of(path: &str) -> String {
    path.rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".md")
        .to_owned()
}

/// Where the note is, as its header says.
fn crumbs(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((folder, _)) => format!("{} / {}", folder.replace('/', " / "), title_of(path)),
        None => title_of(path),
    }
}

/// Opens a note through Quick Open; times from choosing it to its path on screen.
fn open_note(app: &mut Headless, path: &str) -> Result<f64, String> {
    let result = (|| {
        app.press_key("Meta+O")?;
        app.type_text("text:/^Mở note…/", &title_of(path))?;
        let row = format!("role:option[{}] >> nth=0", title_of(path));
        app.wait_for_within(&row, Duration::from_secs(10))?;
        timed(|| {
            app.press(&row)?;
            app.wait_for_within(&format!("text:{}", crumbs(path)), Duration::from_secs(10))
        })
    })();
    if result.is_err() {
        // Leave the field, then close Quick Open, so it covers nothing after.
        let _ = app.press_key("Escape");
        let _ = app.press_key("Escape");
    }
    result
}

fn measure_c_vault(size: &str) -> Result<Value, String> {
    let vault = root().join("fixtures").join(size);
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(root().join(format!("fixtures/{size}.manifest.json")))
            .map_err(|e| e.to_string())?,
    )
    .unwrap();
    let mut out = json!({});

    // First open: no index yet. The list shows at once; the editor once indexed.
    drop_index(&vault);
    let t = Instant::now();
    let mut app = start_app(&vault)?;
    app.wait_for_within("text:Ghi chú", LONG)?;
    let list_ms = t.elapsed().as_secs_f64() * 1000.0;

    // Typing while the index is being built (plan M0 step 4).
    let first = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .find(|p| p.starts_with("Archive/"))
        .unwrap();
    let busy_seen = app.shows("text:/Đang lập chỉ mục/");
    app.press(&format!("text:{} >> nth=0", title_of(&first)))
        .ok();
    let mut typing_busy = Vec::new();
    if app
        .wait_for_within("id:note-editor", Duration::from_secs(5))
        .is_ok()
    {
        source_mode(&mut app)?;
        for _ in 0..50 {
            typing_busy.push(timed(|| app.type_text("id:note-editor", "x"))?);
        }
    }
    app.wait_for_gone("text:/Đang lập chỉ mục/", LONG)?;
    let indexed_ms = t.elapsed().as_secs_f64() * 1000.0;
    drop(app);
    out["first_open"] =
        json!({ "list_shown_ms": list_ms, "indexed_ms": indexed_ms, "indexing_seen": busy_seen });
    if !typing_busy.is_empty() {
        out["keystroke_while_indexing_ms"] = stats(typing_busy);
    }

    // Reopen with the index: 1 warm-up, then 10 starts to the editor.
    let mut starts = Vec::new();
    for i in 0..11 {
        let mut app = None;
        let ms = timed(|| {
            let mut a = start_app(&vault)?;
            a.wait_for_within("id:note-editor", LONG)?;
            app = Some(a);
            Ok(())
        })?;
        if i > 0 {
            starts.push(ms);
        }
    }
    out["start_with_index_to_editor_ms"] = stats(starts);

    let mut app = start_app(&vault)?;
    app.wait_for_within("id:note-editor", LONG)?;

    // Open 8 KiB notes (the 18% class: 8 KiB ± a little).
    let eight: Vec<String> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| (7_000..10_000).contains(&f["len"].as_u64().unwrap()))
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .take(12)
        .collect();
    let mut opens = Vec::new();
    for p in &eight {
        // Duplicate titles show twice in Quick Open; those are skipped.
        match open_note(&mut app, p) {
            Ok(ms) => opens.push(ms),
            Err(e) => eprintln!("open {p}: {}", e.chars().take(300).collect::<String>()),
        }
    }
    if !opens.is_empty() {
        out["open_8k_ms"] = stats(opens);
    }

    // Full-text search: from the last key to the expected note listed (120 ms debounce included).
    app.press("label:Tìm kiếm")?;
    let mut search = Vec::new();
    for q in manifest["queries"].as_array().unwrap().iter().take(20) {
        let (query, expect) = (q["q"].as_str().unwrap(), q["expect"].as_str().unwrap());
        app.clear("label:Tìm trong kho")?;
        let (head, last) = query.split_at(query.len() - 1);
        app.type_text("label:Tìm trong kho", head)?;
        // The heading as the file spells it: some are NFD on disk.
        let text = fs::read_to_string(vault.join(expect)).unwrap();
        let hit = text.lines().find_map(|l| l.strip_prefix("# ")).unwrap();
        search.push(timed(|| {
            app.type_text("label:Tìm trong kho", last)?;
            // The hit, not the row of the tree under the popup.
            app.wait_for_within(&format!("role:option[{hit}]"), LONG)
        })?);
    }
    out["search_ms"] = stats(search);
    app.press_key("Escape")?;

    // The note tree: scroll it; count the views made.
    let made = creates(&mut app);
    let (per_frame, frames) = scroll_frames(&mut app, "text:Ghi chú", 300)?;
    let slow = per_frame.iter().filter(|&&f| f > 16.7).count();
    out["tree_scroll"] = json!({
        "rows": manifest["notes"],
        "frames": frames,
        "frame_ms": stats(per_frame),
        "frames_over_16_7ms": slow,
        "views_created_while_scrolling": made.load(Ordering::Relaxed),
    });
    out["rss_mib_end"] = json!(rss_mib());
    Ok(out)
}

/// `source`: type in the Markdown source editor, else in the WYSIWYG one.
fn measure_c_long(source: bool) -> Result<Value, String> {
    let vault = root().join("fixtures/long");
    let mut out = json!({});
    for (label, file) in [
        ("10KB", "long-10KB.md"),
        ("100KB", "long-100KB.md"),
        ("1000KB", "long-1MB.md"),
    ] {
        // A copy, so the fixture stays as generated.
        let dir =
            std::env::temp_dir().join(format!("corvi-perf-long-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::copy(vault.join(file), dir.join(file)).unwrap();
        let mut app = start_app(&dir)?;
        app.wait_for_within("id:note-editor", LONG)?;
        if source {
            source_mode(&mut app)?;
        }
        let k = keys(&mut app, "id:note-editor", 200)?;
        // Save: from the last key to the text on disk (300 ms debounce included).
        let mut saves = Vec::new();
        for i in 0..10 {
            let mark = format!("lưu{i}");
            let path = dir.join(file);
            saves.push(timed(|| {
                app.type_text("id:note-editor", &mark)?;
                app.wait_until("saved", LONG, |_| {
                    fs::read_to_string(&path).is_ok_and(|t| t.contains(&mark))
                })
            })?);
        }
        out["keystroke_ms"][label] = stats(k);
        out["save_ms"][label] = stats(saves);
        let _ = fs::remove_dir_all(&dir);
    }
    Ok(out)
}

#[test]
#[ignore = "measurement: run with --release --ignored"]
fn measure_c() -> Result<(), String> {
    let mut out = json!({ "measurement": "C (the whole app: vault, index, parser, inspector, disk)", "editor": "Markdown source (NSH standard input); long_wysiwyg: the WYSIWYG editor" });
    out["long"] = measure_c_long(true)?;
    out["long_wysiwyg"] = measure_c_long(false)?;
    for size in ["S", "M"] {
        if root().join("fixtures").join(size).is_dir() {
            out[size] = measure_c_vault(size)?;
        }
    }
    write_result("C", out);
    Ok(())
}
