//! Text folding for search: lowercase, no diacritics, `đ` as `d`, with a map
//! back to the original bytes so a highlight lands on the text as written.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Folds one char into `out` (lowercase, accents dropped, đ → d).
fn fold_char(c: char, out: &mut String) {
    match c {
        'đ' | 'Đ' => out.push('d'),
        _ => {
            for d in std::iter::once(c).nfd() {
                if !is_combining_mark(d) {
                    out.extend(d.to_lowercase());
                }
            }
        }
    }
}

/// `"Tiếng Việt Đẹp"` → `"tieng viet dep"`.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        fold_char(c, &mut out);
    }
    out
}

/// Folds and returns, for each byte of the folded text, the byte offset of the
/// original char it came from (plus one trailing entry for `s.len()`).
pub fn fold_with_map(s: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.char_indices() {
        let before = out.len();
        fold_char(c, &mut out);
        map.extend(std::iter::repeat_n(i, out.len() - before));
    }
    map.push(s.len());
    (out, map)
}

/// NFC, the form shared files and the index use.
pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// NFD, for fixtures that must contain decomposed text.
pub fn nfd(s: &str) -> String {
    s.nfd().collect()
}

/// FNV-1a 64: a stable checksum for revisions and manifests (not security).
pub fn fnv64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Words of a folded string (letters and digits).
pub fn words(folded: &str) -> impl Iterator<Item = &str> {
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_vietnamese_in_nfc_and_nfd() {
        assert_eq!(
            fold("Tôi đang ghi chú tiếng Việt"),
            "toi dang ghi chu tieng viet"
        );
        let nfd: String = "Đồng hồ".nfd().collect();
        assert_eq!(fold(&nfd), "dong ho");
    }

    #[test]
    fn map_points_back_to_original_chars() {
        let s = "Việt Nam";
        let (f, map) = fold_with_map(s);
        let at = f.find("nam").unwrap();
        assert_eq!(&s[map[at]..map[at + 3]], "Nam");
        assert_eq!(&s[map[0]..map[4]], "Việt");
    }
}
