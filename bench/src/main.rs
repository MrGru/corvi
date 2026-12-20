//! Corvi's bench: a fixed fixture generator and measurement A (Rust, no UI).
//!
//!   corvi-bench gen S|M|L <dir>        write a vault + manifest.json (seed 42)
//!   corvi-bench long <dir>             write the long-document set
//!   corvi-bench run <vault> [out.json] index, verify against the manifest, time the trace

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use corvi_core::{Index, Vault, md, text};
use serde_json::{Value, json};

/// splitmix64: tiny, fixed across platforms and Rust versions.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

const VI: &[&str] = &[
    "ghi", "chú", "tiếng", "Việt", "dự", "án", "ý", "tưởng", "nghiên", "cứu", "kế", "hoạch", "đọc", "sách", "học",
    "lập", "trình", "bộ", "gõ", "đồng", "bộ", "lưu", "trữ", "liên", "kết", "tìm", "kiếm", "nhanh", "chậm", "mượt",
    "phục", "hồi", "sao", "lưu", "người", "dùng", "giao", "diện", "khung", "hình", "đo", "đạc", "kiểm", "thử", "đường",
    "dẫn", "thư", "mục", "nhật", "ký", "hôm", "nay", "tuần", "tháng", "mục", "tiêu", "rủi", "ro", "quyết", "định",
];
const EN: &[&str] = &[
    "note", "index", "search", "latency", "frame", "render", "buffer", "editor", "vault", "backup", "restore", "link",
    "graph", "query", "table", "board", "calendar", "native", "shell", "rust", "input", "method", "cursor", "scroll",
    "memory", "budget", "trace", "parser", "markdown", "sync", "offline", "local", "first", "design", "review",
];
const TAGS: &[&str] = &[
    "rust", "nsh", "ý-tưởng", "dự-án", "đọc", "học", "công-việc", "cá-nhân", "nghiên-cứu", "bench", "ui", "dữ-liệu",
    "project/active", "project/done", "area/health", "area/money",
];
const FOLDERS: &[&str] =
    &["Projects", "Areas", "Resources", "Archive", "Research/AI", "Research/Rust", "Journal", "Reading", "Work", "Notes"];

fn words(rng: &mut Rng, n: usize) -> String {
    (0..n).map(|_| if rng.below(10) < 6 { rng.pick(VI) } else { rng.pick(EN) }).collect::<Vec<_>>().join(" ")
}

/// A word no other note contains: syllables with accents, e.g. "quỳnhđăxôm".
fn rare_word(rng: &mut Rng) -> String {
    const SYL: &[&str] =
        &["quỳnh", "đăx", "ôm", "khươ", "nghiêng", "thuỷ", "rạ", "giữ", "phư", "lẫm", "xoắ", "tròm", "vẹt", "bủng", "khởx"];
    (0..4).map(|_| rng.pick(SYL)).collect()
}

fn generate(size: &str, dir: &Path) {
    let count = match size {
        "S" => 1_000,
        "M" => 10_000,
        "L" => 100_000,
        other => panic!("size must be S, M or L, not {other}"),
    };
    let _ = fs::remove_dir_all(dir);
    fs::create_dir_all(dir).unwrap();
    let mut rng = Rng(42);
    // Titles first, so links can point at notes that exist.
    let mut notes: Vec<(String, String)> = Vec::with_capacity(count); // (folder, title)
    for i in 0..count {
        let folder = FOLDERS[rng.below(FOLDERS.len())];
        if i >= 10 && rng.below(10) == 0 {
            // 10%: a title that already exists, in another folder.
            let (f0, t0) = notes[rng.below(notes.len())].clone();
            let folder = FOLDERS.iter().find(|f| **f != f0).copied().unwrap_or("Notes");
            notes.push((folder.to_owned(), t0));
            continue;
        }
        let n = 2 + rng.below(3);
        let mut t = words(&mut rng, n);
        let first = t.chars().next().unwrap();
        t = first.to_uppercase().collect::<String>() + &t[first.len_utf8()..];
        notes.push((folder.to_owned(), format!("{t} {i:05}")));
    }
    let mut paths: Vec<String> = Vec::with_capacity(count);
    let mut seen = std::collections::HashSet::new();
    for (f, t) in &notes {
        let mut p = format!("{f}/{t}.md");
        let mut n = 2;
        while !seen.insert(text::fold(&p)) {
            p = format!("{f}/{t} {n}.md");
            n += 1;
        }
        paths.push(p);
    }
    let mut dup_titles = std::collections::HashMap::new();
    for (_, t) in &notes {
        *dup_titles.entry(t.clone()).or_insert(0usize) += 1;
    }

    let mut queries = Vec::new();
    let mut rare: Vec<String> = Vec::new();
    let mut total_links = 0;
    let mut total_tasks = 0;
    let mut files = Vec::new();
    for i in 0..count {
        let (folder, title) = &notes[i];
        let target_len = match i % 100 {
            0 | 1 => 64 * 1024,
            2..=19 => 8 * 1024,
            _ => 2 * 1024,
        };
        let mut body = String::with_capacity(target_len + 512);
        body.push_str("---\n");
        body.push_str(&format!("note_id: \"{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}\"\n", rng.next() as u32, rng.below(65536), rng.below(4096), rng.below(4096), rng.next() & 0xffff_ffff_ffff));
        if folder == "Projects" {
            body.push_str(&format!("status: {}\n", ["todo", "doing", "done"][rng.below(3)]));
            body.push_str(&format!("due: 2027-{:02}-{:02}\n", 1 + rng.below(12), 1 + rng.below(28)));
        }
        let tags: Vec<&str> = (0..3).map(|_| rng.pick(TAGS)).collect();
        body.push_str(&format!("tags: [{}]\n---\n", tags.join(", ")));
        body.push_str(&format!("# {title}\n\n"));
        // Five links, each to a note that resolves unambiguously.
        let mut links = Vec::new();
        for _ in 0..5 {
            let j = rng.below(count);
            let t = &notes[j].1;
            let stem = paths[j].rsplit('/').next().unwrap().trim_end_matches(".md");
            if dup_titles[t] == 1 && stem == t {
                links.push(format!("[[{t}]]"));
            } else {
                links.push(format!("[[{}|{t}]]", paths[j].trim_end_matches(".md")));
            }
        }
        total_links += 5;
        body.push_str(&format!("Liên quan: {} và {}.\n\n", links[..3].join(", "), links[3]));
        body.push_str(&format!("- [ ] {}\n- [x] {}\n\n", words(&mut rng, 5), words(&mut rng, 4)));
        total_tasks += 2;
        if i % 3 == 0 {
            body.push_str("```rust\nfn main() { println!(\"[[không phải link]] #khongphaitag\"); }\n```\n\n");
        }
        if i % 7 == 0 {
            let mut w = rare_word(&mut rng);
            // Unique, and no planted word is a prefix of another.
            while rare.iter().any(|r: &String| r.starts_with(&w) || w.starts_with(r.as_str())) {
                w = rare_word(&mut rng);
            }
            rare.push(w.clone());
            body.push_str(&format!("Mã riêng: {w}.\n\n"));
            if queries.len() < 100 {
                queries.push(json!({ "q": text::fold(&w), "accented": w, "expect": paths[i] }));
            }
        }
        body.push_str(&format!("Xem thêm {} #{}\n\n", links[4], tags[0]));
        while body.len() < target_len {
            body.push_str(&words(&mut rng, 12));
            body.push_str(".\n");
            if rng.below(8) == 0 {
                body.push_str(&format!("\n## {}\n\n", words(&mut rng, 3)));
            }
        }
        if i % 10 == 5 {
            body = text::nfd(&body);
        }
        let path = dir.join(&paths[i]);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, &body).unwrap();
        files.push(json!({ "path": paths[i], "len": body.len(), "fnv64": format!("{:016x}", text::fnv64(body.as_bytes())) }));
    }
    let manifest = json!({
        "seed": 42, "size": size, "notes": count, "links": total_links, "tasks": total_tasks,
        "queries": queries, "files": files,
    });
    fs::write(dir.join("../").join(format!("{}.manifest.json", dir.file_name().unwrap().to_string_lossy())), serde_json::to_string(&manifest).unwrap()).unwrap();
    println!("wrote {count} notes to {}", dir.display());
}

fn long_docs(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let mut rng = Rng(42);
    for (name, size) in [("10KB", 10_000), ("100KB", 100_000), ("1MB", 1_000_000), ("5MB", 5_000_000)] {
        let mut s = format!("# Tài liệu dài {name}\n\n");
        while s.len() < size {
            s.push_str(&words(&mut rng, 14));
            s.push_str(".\n");
        }
        fs::write(dir.join(format!("long-{name}.md")), s).unwrap();
    }
    let line: String = (0..20_000).map(|_| rng.pick(VI)).collect::<Vec<_>>().join(" ");
    fs::write(dir.join("long-one-line.md"), format!("# Một dòng\n{line}\n")).unwrap();
    println!("wrote long documents to {}", dir.display());
}

fn pct(mut xs: Vec<f64>) -> Value {
    xs.sort_by(f64::total_cmp);
    let at = |p: f64| xs[((xs.len() as f64 - 1.0) * p).round() as usize];
    let mut v = json!({ "n": xs.len(), "p50": at(0.5), "p95": at(0.95), "max": xs[xs.len() - 1] });
    if xs.len() >= 100 {
        v["p99"] = json!(at(0.99));
    }
    v
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn sh(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

fn rss_mib() -> f64 {
    sh("ps", &["-o", "rss=", "-p", &std::process::id().to_string()]).parse::<f64>().unwrap_or(0.0) / 1024.0
}

fn run(vault_dir: &Path, out: Option<PathBuf>) {
    let manifest_path = vault_dir.parent().unwrap().join(format!("{}.manifest.json", vault_dir.file_name().unwrap().to_string_lossy()));
    let manifest: Value = serde_json::from_str(&fs::read_to_string(&manifest_path).expect("manifest next to the vault")).unwrap();
    let cache = std::env::temp_dir().join(format!("corvi-bench-{}.sqlite", std::process::id()));
    let _ = fs::remove_file(&cache);
    let vault = Vault::open(vault_dir).unwrap();
    let mut failures: Vec<String> = Vec::new();

    // First open: no index.
    let t = Instant::now();
    let mut index = Index::open(&cache).unwrap();
    let stats = index.sync(&vault, |_, _| {}).unwrap();
    let index_cold_ms = ms(t);
    drop(index);
    // Reopen with an index: what a second launch pays before the editor.
    let mut reopen = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let v = Vault::open(vault_dir).unwrap();
        let mut i = Index::open(&cache).unwrap();
        i.sync(&v, |_, _| {}).unwrap();
        reopen.push(ms(t));
    }
    let mut index = Index::open(&cache).unwrap();

    // Manifest checks.
    let n = index.count().unwrap();
    if n != manifest["notes"].as_u64().unwrap() as usize {
        failures.push(format!("notes {n} != {}", manifest["notes"]));
    }
    let links = index.link_count().unwrap();
    if links != manifest["links"].as_u64().unwrap() as usize {
        failures.push(format!("links {links} != {}", manifest["links"]));
    }
    let tasks = index.task_count().unwrap();
    if tasks != manifest["tasks"].as_u64().unwrap() as usize {
        failures.push(format!("tasks {tasks} != {}", manifest["tasks"]));
    }
    let unresolved = index.unresolved().unwrap().len();
    if unresolved != 0 {
        failures.push(format!("{unresolved} unresolved links"));
    }
    let mut bad_sums = 0;
    for f in manifest["files"].as_array().unwrap() {
        let bytes = fs::read(vault_dir.join(f["path"].as_str().unwrap())).unwrap_or_default();
        if format!("{:016x}", text::fnv64(&bytes)) != f["fnv64"].as_str().unwrap() {
            bad_sums += 1;
        }
    }
    if bad_sums > 0 {
        failures.push(format!("{bad_sums} files differ from the manifest"));
    }

    // Search: folded and accented, both must find the answer first.
    let mut search = Vec::new();
    let mut wrong = 0;
    for q in manifest["queries"].as_array().unwrap() {
        for form in ["q", "accented"] {
            let t = Instant::now();
            let hits = index.search(&vault, q[form].as_str().unwrap(), 20).unwrap();
            search.push(ms(t));
            if hits.first().map(|h| h.path.as_str()) != q["expect"].as_str() {
                wrong += 1;
            }
        }
    }
    if wrong > 0 {
        failures.push(format!("{wrong} search answers wrong"));
    }
    let mut broad = Vec::new();
    for q in ["tieng viet", "rust", "ghi chu du an", "kế hoạch", "search latency", "phuc hoi"] {
        let t = Instant::now();
        index.search(&vault, q, 20).unwrap();
        broad.push(ms(t));
    }
    let mut switch = Vec::new();
    for q in ["ghi", "du an", "Rust", "note 001", "tim kiem nhanh", "z"] {
        for _ in 0..10 {
            let t = Instant::now();
            index.switch(q, 20).unwrap();
            switch.push(ms(t));
        }
    }

    // Open an 8 KiB note: read + parse + backlinks.
    let eight: Vec<String> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| (8000..9500).contains(&f["len"].as_u64().unwrap()))
        .take(200)
        .map(|f| f["path"].as_str().unwrap().to_owned())
        .collect();
    let mut open = Vec::new();
    for p in &eight {
        let t = Instant::now();
        let d = vault.read(p).unwrap();
        let note = md::parse(&d.text, p);
        let _ = index.backlinks(p).unwrap();
        std::hint::black_box(note);
        open.push(ms(t));
    }

    // Save: a 100 KB note, write + reindex.
    let long = std::env::temp_dir().join(format!("corvi-bench-long-{}", std::process::id()));
    let _ = fs::remove_dir_all(&long);
    let lv = Vault::open(&long).unwrap();
    let mut rng = Rng(7);
    let mut doc = String::from("# 100KB\n");
    while doc.len() < 100_000 {
        doc.push_str(&words(&mut rng, 14));
        doc.push('\n');
    }
    let mut rev = lv.save("long.md", &doc, None).unwrap();
    let mut li = Index::open_in_memory().unwrap();
    let mut save = Vec::new();
    for k in 0..50 {
        doc.push_str(&format!("dòng {k}\n"));
        let t = Instant::now();
        rev = lv.save("long.md", &doc, Some(rev)).unwrap();
        li.update(&lv, "long.md").unwrap();
        save.push(ms(t));
    }

    // Keystroke cost in the core: insert a char and reparse, per document size.
    let mut typing = serde_json::Map::new();
    for size in [10_000usize, 100_000, 1_000_000] {
        let mut d = String::new();
        while d.len() < size {
            d.push_str(&words(&mut rng, 14));
            d.push('\n');
        }
        let mut xs = Vec::new();
        for (k, at) in [0.0, 0.5, 1.0].iter().flat_map(|f| std::iter::repeat_n(*f, 67)).enumerate() {
            let mut pos = ((d.len() as f64) * at) as usize;
            while !d.is_char_boundary(pos) {
                pos -= 1;
            }
            let t = Instant::now();
            d.insert(pos, if k % 2 == 0 { 'ệ' } else { 'a' });
            std::hint::black_box(md::parse(&d, "x"));
            xs.push(ms(t));
        }
        typing.insert(format!("{}KB", size / 1000), pct(xs));
    }
    let _ = fs::remove_dir_all(&long);

    // Updating one note in the big index.
    let mut update = Vec::new();
    for p in eight.iter().take(50) {
        let t = Instant::now();
        index.update(&vault, p).unwrap();
        update.push(ms(t));
    }

    let report = json!({
        "schema": 1,
        "measurement": "A (Rust core, no UI)",
        "vault": vault_dir.display().to_string(),
        "size": manifest["size"],
        "seed": manifest["seed"],
        "machine": {
            "os": format!("{} {}", sh("sw_vers", &["-productName"]), sh("sw_vers", &["-productVersion"])),
            "model": sh("sysctl", &["-n", "hw.model"]),
            "cpu": sh("sysctl", &["-n", "machdep.cpu.brand_string"]),
            "ram_gib": sh("sysctl", &["-n", "hw.memsize"]).parse::<f64>().unwrap_or(0.0) / 1073741824.0,
            "rustc": sh("rustc", &["--version"]),
            "corvi": env!("CARGO_PKG_VERSION"),
            "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        },
        "index": { "cold_ms": index_cold_ms, "scanned": stats.scanned, "reopen_ms": pct(reopen), "update_one_ms": pct(update) },
        "open_8k_ms": pct(open),
        "search_ms": { "answers": pct(search), "broad": pct(broad), "switcher": pct(switch) },
        "save_100k_ms": pct(save),
        "keystroke_insert_and_parse_ms": typing,
        "rss_mib": rss_mib(),
        "checks": { "passed": failures.is_empty(), "failures": failures },
    });
    let s = serde_json::to_string_pretty(&report).unwrap();
    match out {
        Some(p) => {
            fs::write(&p, &s).unwrap();
            println!("wrote {}", p.display());
        }
        None => println!("{s}"),
    }
    let _ = fs::remove_file(&cache);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("gen") => generate(&args[2], Path::new(&args[3])),
        Some("long") => long_docs(Path::new(&args[2])),
        Some("run") => run(Path::new(&args[2]), args.get(3).map(PathBuf::from)),
        _ => eprintln!("usage: corvi-bench gen S|M|L <dir> | long <dir> | run <vault> [out.json]"),
    }
}
