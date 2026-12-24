//! The app's languages. The source text is Vietnamese; `en.json` holds the
//! English of each. [`tr`] gives the text of the language in use, [`tf!`]
//! the same with values in its `{name}`s.
//!
//! A text is read once, where it is shown: changing the language makes the
//! windows' contents afresh (`lib.rs`), so labels need no binding.

use std::{
    collections::HashMap,
    fmt::Display,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// The languages, by id and by the name each calls itself.
pub const LANGUAGES: [(&str, &str); 2] = [("vi", "Tiếng Việt"), ("en", "English")];

/// Read by background work too (sample notes, import reports).
static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Uses `language` ("vi" or "en") from now on.
pub fn set(language: &str) {
    ENGLISH.store(language == "en", Ordering::Relaxed);
}

pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

fn english() -> &'static HashMap<String, String> {
    static MAP: OnceLock<HashMap<String, String>> = OnceLock::new();
    MAP.get_or_init(|| serde_json::from_str(include_str!("en.json")).unwrap_or_default())
}

/// `vi` in the language in use; as it is where English lacks it.
pub fn tr(vi: &'static str) -> &'static str {
    if is_english() {
        english().get(vi).map_or(vi, String::as_str)
    } else {
        vi
    }
}

/// [`tr`] for a message `corvi-core` gives: whole, or the part before its
/// `: detail`.
pub fn tr_message(vi: &str) -> String {
    let known = |s: &str| english().get(s).filter(|_| is_english()).cloned();
    known(vi)
        .or_else(|| {
            let (head, detail) = vi.split_once(": ")?;
            Some(format!("{}: {detail}", known(head)?))
        })
        .unwrap_or_else(|| vi.to_owned())
}

/// `text` with each `{name}` replaced by its value; the values are not read
/// for more of them.
pub fn fill(text: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let found = after
            .split_once('}')
            .and_then(|(name, tail)| Some((args.iter().find(|(n, _)| *n == name)?.1, tail)));
        if let Some((value, tail)) = found {
            out.push_str(&value.to_string());
            rest = tail;
        } else {
            out.push('{');
            rest = after;
        }
    }
    out + rest
}

/// `tf!("Đã nhập {n} note", n = count)`: [`tr`], then the values.
macro_rules! tf {
    ($text:literal $(, $name:ident = $value:expr)+ $(,)?) => {
        $crate::lang::fill(
            $crate::lang::tr($text),
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts given to `tr(…)` and `tf!(…)` in the sources.
    fn used() -> Vec<String> {
        let mut dirs = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        let mut out = Vec::new();
        while let Some(dir) = dirs.pop() {
            for p in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()) {
                if p.is_dir() {
                    dirs.push(p);
                    continue;
                }
                let Ok(src) = std::fs::read_to_string(&p) else {
                    continue;
                };
                if p.ends_with("lang/mod.rs") {
                    continue;
                }
                for call in ["tr(", "tf!("] {
                    for (at, _) in src.match_indices(call) {
                        if src[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                            continue;
                        }
                        let rest = src[at + call.len()..].trim_start();
                        let mut texts = serde_json::Deserializer::from_str(rest).into_iter();
                        if let (true, Some(Ok(t))) = (rest.starts_with('"'), texts.next()) {
                            out.push(t);
                        }
                    }
                }
            }
        }
        out
    }

    /// Every text has its English, with the same values in it.
    #[test]
    fn english_is_complete() {
        let mut texts = used();
        assert!(texts.len() > 400, "found {}", texts.len());
        for c in crate::commands::ALL {
            texts.extend([c.label.to_owned(), c.group.to_owned()]);
        }
        for (_, label, _, about) in crate::rich::BLOCKS {
            texts.extend([label.to_owned(), about.to_owned()]);
        }
        texts.extend(crate::tables::COLORS.map(|c| c.1.to_owned()));
        texts.extend(
            crate::ui::themes::all()
                .iter()
                .skip(1)
                .map(|t| t.name.clone()),
        );
        texts.extend(corvi_core::views::OPS.map(|o| corvi_core::views::op_label(o).to_owned()));
        let values = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| Some(p.split_once('}')?.0.to_owned()))
                .collect();
            v.sort();
            v
        };
        let missing: Vec<&String> = texts
            .iter()
            .filter(|t| !english().get(*t).is_some_and(|e| values(e) == values(t)))
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }

    #[test]
    fn values_fill_their_places_once() {
        assert_eq!(
            fill("{a} – {b} {c}", &[("a", &"{b}"), ("b", &2)]),
            "{b} – 2 {c}"
        );
    }
}
