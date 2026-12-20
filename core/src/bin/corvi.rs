//! `corvi`: notes from a terminal, through the same safe writes as the app.
//! When the app holds the vault, writes are refused (one writer at a time).

use std::{path::PathBuf, process::ExitCode};

use corvi_core::{Index, Vault};

const USAGE: &str = "corvi — ghi chú từ dòng lệnh

  corvi new <kho> <tiêu đề> [nội dung]   tạo note ở gốc kho
  corvi capture <kho> <nội dung>         ghi nhanh vào Inbox
  corvi daily <kho>                      tạo/mở note hôm nay, in đường dẫn
  corvi append <kho> <note.md> <nội dung> nối thêm vào cuối note
  corvi search <kho> <truy vấn>          tìm toàn văn (bỏ dấu được)
  corvi backup <kho> <thư mục đích>      sao lưu và kiểm tra lại
  corvi verify <thư mục sao lưu>         kiểm tra một bản sao lưu
  corvi compare <kho nguồn> <bản sao>    đối chiếu danh sách tệp và nội dung (vd. vault Obsidian ↔ bản xuất)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn open(path: &str) -> Result<Vault, String> {
    let v = Vault::open(PathBuf::from(path)).map_err(|e| format!("không mở được kho {path}: {e}"))?;
    Ok(v)
}

fn writable(v: &Vault) -> Result<(), String> {
    if v.read_only() { Err("kho đang mở trong Corvi; đóng app hoặc dùng app để ghi".into()) } else { Ok(()) }
}

fn run(args: &[String]) -> Result<String, String> {
    let a = |i: usize| args.get(i).map(String::as_str).ok_or_else(|| USAGE.to_owned());
    match a(0)? {
        "new" => {
            let v = open(a(1)?)?;
            writable(&v)?;
            v.create_note("", a(2)?, args.get(3).map_or("", String::as_str)).map_err(|e| e.to_string())
        }
        "capture" => {
            let v = open(a(1)?)?;
            writable(&v)?;
            v.capture(&args[2..].join(" ")).map_err(|e| e.to_string())
        }
        "daily" => {
            let v = open(a(1)?)?;
            writable(&v)?;
            v.daily(chrono::Local::now().date_naive()).map_err(|e| e.to_string())
        }
        "append" => {
            let v = open(a(1)?)?;
            writable(&v)?;
            let rel = a(2)?;
            let doc = v.read(rel).map_err(|e| format!("{rel}: {e}"))?;
            let mut text = doc.text.clone();
            if !text.ends_with('\n') && !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&args[3..].join(" "));
            text.push('\n');
            v.save(rel, &text, Some(doc.rev)).map_err(|e| e.to_string())?;
            Ok(rel.to_owned())
        }
        "search" => {
            let v = open(a(1)?)?;
            let mut index = Index::open_in_memory().map_err(|e| e.to_string())?;
            index.sync(&v, |_, _| {}).map_err(|e| e.to_string())?;
            let hits = index.search(&v, &args[2..].join(" "), 20).map_err(|e| e.to_string())?;
            Ok(hits.iter().map(|h| format!("{}\t{}\n  {}", h.path, h.title, h.snippet.replace('\n', " "))).collect::<Vec<_>>().join("\n"))
        }
        "backup" => {
            let v = open(a(1)?)?;
            let r = v.backup(&PathBuf::from(a(2)?)).map_err(|e| e.to_string())?;
            if r.mismatched.is_empty() {
                Ok(format!("{} tệp, {} KB → {} (đã kiểm tra)", r.files, r.bytes / 1024, r.dir.display()))
            } else {
                Err(format!("sao lưu có tệp không khớp: {:?}", r.mismatched))
            }
        }
        "verify" => {
            let bad = corvi_core::vault::verify_backup(&PathBuf::from(a(1)?)).map_err(|e| e.to_string())?;
            if bad.is_empty() { Ok("bản sao lưu khớp manifest".into()) } else { Err(format!("không khớp: {bad:?}")) }
        }
        "compare" => {
            let (src, copy) = (PathBuf::from(a(1)?), PathBuf::from(a(2)?));
            let r = corvi_core::vault::compare(&src, &copy).map_err(|e| e.to_string())?;
            // Links that do not resolve in the copy, as Corvi reads it.
            let v = open(a(2)?)?;
            let mut index = Index::open_in_memory().map_err(|e| e.to_string())?;
            index.sync(&v, |_, _| {}).map_err(|e| e.to_string())?;
            let unresolved = index.unresolved().map_err(|e| e.to_string())?.len();
            let list = |name: &str, v: &[String]| {
                if v.is_empty() { String::new() } else { format!("\n{name} ({}):\n  {}", v.len(), v.join("\n  ")) }
            };
            let out = format!(
                "Giống nhau: {} tệp ({} note, {} tệp khác)\nLiên kết chưa phân giải trong bản sao: {unresolved}{}{}{}",
                r.same,
                r.notes,
                r.assets,
                list("Chỉ có ở nguồn", &r.only_in_source),
                list("Chỉ có ở bản sao", &r.only_in_copy),
                list("Khác nội dung", &r.changed),
            );
            if r.matches() { Ok(format!("{out}\nKhớp hoàn toàn.")) } else { Err(out) }
        }
        _ => Err(USAGE.to_owned()),
    }
}
