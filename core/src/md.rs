//! What Corvi reads out of a Markdown note: frontmatter, title, headings,
//! links, tags and checkboxes. Markdown stays the source; nothing here rewrites
//! a byte the caller did not ask to change.

use std::ops::Range;

/// A frontmatter value. Unknown YAML shapes are kept as `Raw` and never edited.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Date(String),
    Text(String),
    List(Vec<String>),
    Raw(String),
}

impl Value {
    /// The value as one line of text (lists joined by ", ").
    pub fn display(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::Date(s) | Value::Text(s) | Value::Raw(s) => s.clone(),
            Value::List(l) => l.join(", "),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "checkbox",
            Value::Number(_) => "number",
            Value::Date(_) => "date",
            Value::Text(_) => "text",
            Value::List(_) => "list",
            Value::Raw(_) => "raw",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frontmatter {
    /// Byte range of the whole block, fences included.
    pub range: Option<Range<usize>>,
    pub fields: Vec<(String, Value)>,
    /// Set when the block could not be read; the note stays editable as text.
    pub error: Option<String>,
}

impl Frontmatter {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The target as written, without `#anchor` or `|alias`.
    pub target: String,
    pub anchor: Option<String>,
    pub embed: bool,
    /// The line it is on, 0-based, and that line's text.
    pub line: usize,
    pub context: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub line: usize,
    pub done: bool,
    pub text: String,
    /// A `📅 YYYY-MM-DD` or `due:YYYY-MM-DD` in the task's text.
    pub due: Option<String>,
    /// 1 (🔺 highest) to 5 (⏬ lowest); `None` is normal (3).
    pub priority: Option<u8>,
    /// A `⏰ YYYY-MM-DD HH:MM` (local wall-clock time; 09:00 when no time).
    pub remind: Option<String>,
}

/// The task priority markers, highest first, and their level.
pub const PRIORITIES: [(&str, u8); 5] = [("🔺", 1), ("⏫", 2), ("🔼", 3), ("🔽", 4), ("⏬", 5)];

#[derive(Debug, Clone, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Note {
    pub frontmatter: Frontmatter,
    /// The first H1, else `fallback` (the file name).
    pub title: String,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub tags: Vec<String>,
    pub tasks: Vec<Task>,
}

/// Reads a note. `fallback` is the title when the note has no H1.
pub fn parse(src: &str, fallback: &str) -> Note {
    let frontmatter = frontmatter(src);
    let body_start = frontmatter.range.as_ref().map_or(0, |r| r.end);
    let mut note = Note { frontmatter, ..Note::default() };
    let first_line = src[..body_start].lines().count();

    let mut fence: Option<&str> = None;
    for (i, raw) in src[body_start..].lines().enumerate() {
        let line_no = first_line + i;
        let trimmed = raw.trim_start();
        if let Some(open) = fence {
            if trimmed.starts_with(open) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some("```");
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some("~~~");
            continue;
        }
        if raw.starts_with("    ") || raw.starts_with('\t') {
            // An indented code block unless it is a nested list item.
            let t = raw.trim_start();
            if !(t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || starts_numbered(t)) {
                continue;
            }
        }
        let line = strip_inline_code(raw);

        if let Some((level, text)) = heading(&line) {
            if level == 1 && note.title.is_empty() {
                note.title = text.clone();
            }
            note.headings.push(Heading { level, text, line: line_no });
        }
        if let Some((done, text)) = task(&line) {
            let due = find_due(&text);
            let priority = PRIORITIES.iter().find(|(m, _)| text.contains(m)).map(|(_, p)| *p);
            let remind = find_remind(&text);
            note.tasks.push(Task { line: line_no, done, text, due, priority, remind });
        }
        scan_links(&line, line_no, raw.trim(), &mut note.links);
        scan_tags(&line, &mut note.tags);
    }
    match note.frontmatter.get("tags") {
        Some(Value::List(l)) => note.tags.extend(l.iter().map(|t| t.trim_start_matches('#').to_owned())),
        Some(Value::Text(t)) => note.tags.extend(t.split([',', ' ']).filter(|t| !t.is_empty()).map(|t| t.trim_start_matches('#').to_owned())),
        _ => {}
    }
    note.tags.sort();
    note.tags.dedup();
    if note.title.is_empty() {
        note.title = fallback.to_owned();
    }
    note
}

fn starts_numbered(t: &str) -> bool {
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && t[digits..].starts_with(". ")
}

fn heading(line: &str) -> Option<(u8, String)> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        Some((hashes as u8, line[hashes..].trim().trim_end_matches('#').trim().to_owned()))
    } else {
        None
    }
}

fn task(line: &str) -> Option<(bool, String)> {
    let t = line.trim_start();
    let rest = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")).or_else(|| {
        let d = t.bytes().take_while(u8::is_ascii_digit).count();
        (d > 0).then(|| t[d..].strip_prefix(". ")).flatten()
    })?;
    let done = if rest.starts_with("[ ] ") || rest == "[ ]" {
        false
    } else if rest.starts_with("[x] ") || rest.starts_with("[X] ") || rest == "[x]" || rest == "[X]" {
        true
    } else {
        return None;
    };
    Some((done, rest.get(4..).unwrap_or("").trim().to_owned()))
}

fn find_due(text: &str) -> Option<String> {
    for marker in ["📅 ", "📅", "due:", "due::"] {
        if let Some(at) = text.find(marker) {
            let d = text[at + marker.len()..].trim_start();
            if d.len() >= 10 && is_date(&d[..10]) {
                return Some(d[..10].to_owned());
            }
        }
    }
    None
}

/// `⏰ YYYY-MM-DD[ HH:MM]` as `YYYY-MM-DD HH:MM`.
fn find_remind(text: &str) -> Option<String> {
    let at = text.find('⏰')?;
    let d = text[at + '⏰'.len_utf8()..].trim_start();
    let date = d.get(..10).filter(|d| is_date(d))?;
    let time = d[10..].trim_start().get(..5).filter(|t| is_time(t)).unwrap_or("09:00");
    Some(format!("{date} {time}"))
}

/// `HH:MM`, 24-hour.
fn is_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5 && b[2] == b':' && s[..2].parse::<u8>().is_ok_and(|h| h < 24) && s[3..].parse::<u8>().is_ok_and(|m| m < 60)
}

/// Sets (or with `None` removes) the `⏰` reminder of the task on `line`,
/// keeping the rest of the line. `None` when that line is not a task.
pub fn set_task_remind(src: &str, line: usize, at: Option<&str>) -> Option<String> {
    let mut start = 0;
    for (i, l) in src.split_inclusive('\n').enumerate() {
        if i == line {
            let body = l.trim_end_matches(['\n', '\r']);
            task(body)?;
            let mut new = body.to_owned();
            if let Some(p) = new.find('⏰') {
                // The marker, its date and its time if any.
                let rest = &new[p + '⏰'.len_utf8()..];
                let lead = rest.len() - rest.trim_start().len();
                let mut end = p + '⏰'.len_utf8() + lead;
                if new.get(end..end + 10).is_some_and(is_date) {
                    end += 10;
                    let r = &new[end..];
                    let sp = r.len() - r.trim_start().len();
                    if r.trim_start().get(..5).is_some_and(is_time) {
                        end += sp + 5;
                    }
                }
                let cut_start = if new[..p].ends_with(' ') { p - 1 } else { p };
                new.replace_range(cut_start..end, "");
            }
            if let Some(at) = at {
                new = format!("{} ⏰ {at}", new.trim_end());
            }
            let mut out = src.to_owned();
            out.replace_range(start..start + body.len(), &new);
            return Some(out);
        }
        start += l.len();
    }
    None
}

/// `YYYY-MM-DD`.
pub fn is_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() && s.len() == 10
}

/// Replaces inline code spans with spaces, keeping byte offsets.
fn strip_inline_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        let ticks = rest[start..].bytes().take_while(|b| *b == b'`').count();
        let open = &rest[start..start + ticks];
        let after = &rest[start + ticks..];
        match after.find(open) {
            Some(end) => {
                out.push_str(&rest[..start]);
                out.extend(std::iter::repeat_n(' ', ticks * 2 + end));
                rest = &after[end + ticks..];
            }
            None => {
                out.push_str(&rest[..start + ticks]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn scan_links(line: &str, line_no: usize, context: &str, out: &mut Vec<Link>) {
    // [[target#anchor|alias]] and ![[embed]]
    let mut i = 0;
    while let Some(at) = line[i..].find("[[") {
        let start = i + at;
        let Some(len) = line[start + 2..].find("]]") else { break };
        let inner = &line[start + 2..start + 2 + len];
        let embed = start > 0 && line.as_bytes()[start - 1] == b'!';
        let target_part = inner.split('|').next().unwrap_or("");
        let (target, anchor) = match target_part.split_once('#') {
            Some((t, a)) => (t, Some(a.trim().to_owned())),
            None => (target_part, None),
        };
        if !target.trim().is_empty() || anchor.is_some() {
            out.push(Link { target: target.trim().to_owned(), anchor, embed, line: line_no, context: context.to_owned() });
        }
        i = start + 2 + len + 2;
    }
    // [text](relative.md)
    let mut i = 0;
    while let Some(at) = line[i..].find("](") {
        let open = i + at + 2;
        let Some(len) = line[open..].find(')') else { break };
        let dest = line[open..open + len].trim();
        let dest = dest.trim_start_matches('<').trim_end_matches('>');
        i = open + len;
        if dest.contains("://") || dest.starts_with("mailto:") || dest.starts_with('#') || dest.is_empty() {
            continue;
        }
        let (path, anchor) = match dest.split_once('#') {
            Some((p, a)) => (p, Some(a.to_owned())),
            None => (dest, None),
        };
        let path = percent_decode(path);
        if path.ends_with(".md") || !path.contains('.') {
            let embed = line[..open - 2].rfind('[').is_some_and(|b| b > 0 && line.as_bytes()[b - 1] == b'!');
            out.push(Link { target: path, anchor, embed, line: line_no, context: context.to_owned() });
        }
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

fn scan_tags(line: &str, out: &mut Vec<String>) {
    let bytes = line.as_bytes();
    for (i, c) in line.char_indices() {
        if c != '#' || (i > 0 && !matches!(bytes[i - 1], b' ' | b'\t' | b'(' | b',')) {
            continue;
        }
        let tag: String =
            line[i + 1..].chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/')).collect();
        let tag = tag.trim_end_matches('/');
        if !tag.is_empty() && tag.chars().any(|c| !c.is_ascii_digit()) {
            out.push(tag.to_owned());
        }
    }
}

// ---------------------------------------------------------------------------
// Frontmatter: a small, byte-preserving reader for top-level YAML scalars and
// lists. Anything else becomes `Value::Raw` and is never rewritten.

fn frontmatter(src: &str) -> Frontmatter {
    let s = src.strip_prefix('\u{feff}').unwrap_or(src);
    let offset = src.len() - s.len();
    let Some(first_end) = s.find('\n') else { return Frontmatter::default() };
    if s[..first_end].trim_end() != "---" {
        return Frontmatter::default();
    }
    let mut pos = first_end + 1;
    let mut lines = Vec::new();
    let end = loop {
        if pos >= s.len() {
            return Frontmatter { error: Some("Frontmatter has no closing ---".into()), ..Frontmatter::default() };
        }
        let next = s[pos..].find('\n').map_or(s.len(), |n| pos + n + 1);
        let line = s[pos..next].trim_end_matches(['\n', '\r']);
        if line == "---" || line == "..." {
            break next;
        }
        lines.push(line);
        pos = next;
    };
    let mut fm = Frontmatter { range: Some(offset..offset + end), ..Frontmatter::default() };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t', '-']) {
            fm.error.get_or_insert_with(|| format!("Unexpected line: {line}"));
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            fm.error.get_or_insert_with(|| format!("Expected key: value, got: {line}"));
            continue;
        };
        let key = key.trim().trim_matches('"').to_owned();
        let rest = rest.trim();
        let value = if rest.is_empty() {
            let mut items = Vec::new();
            let mut raw = false;
            while i < lines.len() && (lines[i].starts_with([' ', '\t', '-']) || lines[i].trim().is_empty()) {
                let t = lines[i].trim();
                if let Some(item) = t.strip_prefix("- ").or_else(|| (t == "-").then_some("")) {
                    items.push(unquote(item.trim()));
                } else if !t.is_empty() {
                    raw = true;
                }
                i += 1;
            }
            if raw {
                Value::Raw(String::new())
            } else if items.is_empty() {
                Value::Null
            } else {
                Value::List(items)
            }
        } else {
            scalar(rest)
        };
        fm.fields.push((key, value));
    }
    fm
}

fn unquote(s: &str) -> String {
    let s = s.split(" #").next().unwrap_or(s).trim();
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2) || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2) {
        s[1..s.len() - 1].replace("\\\"", "\"").replace("''", "'")
    } else {
        s.to_owned()
    }
}

fn scalar(s: &str) -> Value {
    if s.starts_with('[') {
        return match s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            Some(inner) => {
                Value::List(inner.split(',').map(|v| unquote(v.trim())).filter(|v| !v.is_empty()).collect())
            }
            None => Value::Raw(s.to_owned()),
        };
    }
    if s.starts_with('{') || s.starts_with('|') || s.starts_with('>') || s.starts_with('&') || s.starts_with('*') {
        return Value::Raw(s.to_owned());
    }
    let quoted = s.starts_with('"') || s.starts_with('\'');
    let v = unquote(s);
    if quoted {
        return Value::Text(v);
    }
    match v.as_str() {
        "" | "~" | "null" => Value::Null,
        "true" | "True" => Value::Bool(true),
        "false" | "False" => Value::Bool(false),
        _ if is_date(&v) => Value::Date(v),
        _ => match v.parse::<f64>() {
            Ok(n) if n.is_finite() => Value::Number(n),
            _ => Value::Text(v),
        },
    }
}

/// Renders a value as a YAML scalar or flow list.
pub fn render(value: &Value) -> String {
    fn text(s: &str) -> String {
        let plain = !s.is_empty()
            && !s.starts_with([' ', '-', '[', '{', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
            && !s.contains(": ")
            && !s.contains(" #")
            && !s.ends_with([' ', ':'])
            && !matches!(s, "true" | "false" | "null" | "~" | "True" | "False")
            && s.parse::<f64>().is_err()
            && !s.contains(['\n', ',', ']']);
        if plain { s.to_owned() } else { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) }
    }
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Date(d) => d.clone(),
        Value::Text(s) => text(s),
        Value::List(l) => format!("[{}]", l.iter().map(|s| text(s)).collect::<Vec<_>>().join(", ")),
        Value::Raw(s) => s.clone(),
    }
}

/// Sets one top-level key, keeping every other byte. Adds a frontmatter block
/// when there is none. Refuses when the block cannot be read or the key holds
/// a shape this reader does not understand.
pub fn set_field(src: &str, key: &str, value: &Value) -> Result<String, String> {
    edit_field(src, key, Some(value))
}

/// Removes one top-level key (and its indented lines), keeping every other
/// byte. A missing key or a note without frontmatter is left as it is.
pub fn remove_field(src: &str, key: &str) -> Result<String, String> {
    edit_field(src, key, None)
}

/// Renames one top-level key, keeping its value's bytes. Refuses when the
/// block cannot be read, `from` is missing or `to` is already there.
pub fn rename_field(src: &str, from: &str, to: &str) -> Result<String, String> {
    let fm = frontmatter(src);
    if let Some(e) = fm.error {
        return Err(e);
    }
    if !is_key(to) {
        return Err(format!("“{to}” is not a valid key"));
    }
    if fm.get(to).is_some() {
        return Err(format!("“{to}” is already set"));
    }
    let range = fm.range.clone().filter(|_| fm.get(from).is_some()).ok_or_else(|| format!("“{from}” is not set"))?;
    let mut at = range.start;
    for l in src[range.clone()].split_inclusive('\n') {
        if !l.starts_with([' ', '\t', '-']) && l.split_once(':').is_some_and(|(k, _)| k.trim().trim_matches('"') == from) {
            let colon = l.find(':').unwrap_or(0);
            let mut out = src.to_owned();
            out.replace_range(at..at + colon, to);
            return Ok(out);
        }
        at += l.len();
    }
    Err(format!("“{from}” is not set"))
}

/// Where a text property points when it is a web address, an email
/// address or a phone number: the URL to open it with.
pub fn link_of(value: &str) -> Option<String> {
    let v = value.trim();
    if v.starts_with("http://") || v.starts_with("https://") {
        return (!v.contains(char::is_whitespace)).then(|| v.to_owned());
    }
    if let Some((user, host)) = v.split_once('@') {
        let plain = !user.is_empty()
            && !host.is_empty()
            && host.contains('.')
            && !host.starts_with('.')
            && !host.ends_with('.')
            && !host.contains('@')
            && !v.contains(char::is_whitespace);
        return plain.then(|| format!("mailto:{v}"));
    }
    let digits = v.chars().filter(char::is_ascii_digit).count();
    let phone = digits >= 7 && v.chars().all(|c| c.is_ascii_digit() || " +-.()".contains(c)) && !v[1..].contains('+');
    phone.then(|| format!("tel:{}", v.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>()))
}

/// Whether `key` can be written as a plain top-level YAML key.
pub fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key.trim() == key
        && !key.starts_with(['-', '#', '[', '{', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '?'])
        && !key.contains([':', '\n', '\r', '\t'])
}

/// Reads what a person typed for a property shown as `kind` (see
/// [`Value::kind`]). Blank is `Null`, which is not 0 or false. `None` when the
/// text does not fit the kind; a new or empty property (`"null"`) is inferred.
pub fn parse_input(kind: &str, input: &str) -> Option<Value> {
    let s = input.trim();
    if s.is_empty() {
        return Some(Value::Null);
    }
    Some(match kind {
        "number" => match s.replace(',', ".").parse::<f64>() {
            Ok(n) if n.is_finite() => Value::Number(n),
            _ => return None,
        },
        "date" => Value::Date(is_date(s).then(|| s.to_owned())?),
        "checkbox" => match s {
            "true" | "True" => Value::Bool(true),
            "false" | "False" => Value::Bool(false),
            _ => return None,
        },
        "list" => Value::List(s.split(',').map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned).collect()),
        "text" => Value::Text(s.to_owned()),
        "raw" => return None,
        _ => match scalar(s) {
            Value::Raw(_) => Value::Text(s.to_owned()),
            v => v,
        },
    })
}

fn edit_field(src: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    let fm = frontmatter(src);
    if let Some(e) = fm.error {
        return Err(e);
    }
    // Removing a shape this reader does not understand is safe: its indented lines go with it.
    if value.is_some() && matches!(fm.get(key), Some(Value::Raw(_))) {
        return Err(format!("“{key}” has a YAML shape Corvi does not edit; change it in the source"));
    }
    if value.is_none() && fm.get(key).is_none() {
        return Ok(src.to_owned());
    }
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let line = value.map(|v| format!("{key}: {}", render(v)).trim_end().to_owned()).unwrap_or_default();
    let Some(range) = fm.range else {
        let (bom, rest) = src.strip_prefix('\u{feff}').map_or(("", src), |r| ("\u{feff}", r));
        return Ok(format!("{bom}---{nl}{line}{nl}---{nl}{rest}"));
    };
    let block = &src[range.clone()];
    let mut out = String::with_capacity(src.len() + line.len());
    out.push_str(&src[..range.start]);
    let mut lines = block.split_inclusive('\n').peekable();
    // The opening fence (and BOM) pass through.
    out.push_str(lines.next().unwrap_or(""));
    let mut done = false;
    let mut body: Vec<&str> = lines.collect();
    let closing = body.pop().unwrap_or("---\n");
    let mut i = 0;
    while i < body.len() {
        let l = body[i];
        let is_key = !l.starts_with([' ', '\t', '-']) && l.split_once(':').is_some_and(|(k, _)| k.trim().trim_matches('"') == key);
        if is_key && !done {
            if value.is_some() {
                out.push_str(&line);
                out.push_str(nl);
            }
            done = true;
            i += 1;
            while i < body.len() && (body[i].starts_with([' ', '\t', '-'])) {
                i += 1;
            }
            continue;
        }
        out.push_str(l);
        i += 1;
    }
    if !done {
        if !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(&line);
        out.push_str(nl);
    }
    out.push_str(closing);
    out.push_str(&src[range.end..]);
    Ok(out)
}

/// Toggles the checkbox on `line` (0-based). `None` when that line has none.
pub fn toggle_task(src: &str, line: usize) -> Option<String> {
    let mut start = 0;
    for (i, l) in src.split_inclusive('\n').enumerate() {
        if i == line {
            let open = l.find("[ ]").or_else(|| l.find("[x]")).or_else(|| l.find("[X]"))?;
            task(l.trim_end_matches(['\n', '\r']))?;
            let mut out = src.to_owned();
            let at = start + open + 1;
            let new = if &src[at..at + 1] == " " { "x" } else { " " };
            out.replace_range(at..at + 1, new);
            return Some(out);
        }
        start += l.len();
    }
    None
}


/// The byte offset of UTF-16 column `col` in `line` (clamped to its end).
pub fn utf16_to_byte(line: &str, col: usize) -> usize {
    let mut units = 0;
    for (i, c) in line.char_indices() {
        if units >= col {
            return i;
        }
        units += c.len_utf16();
    }
    line.len()
}

/// The `[[target]]` under byte offset `at` of `line`, without anchor or alias.
pub fn link_at(line: &str, at: usize) -> Option<String> {
    let start = line[..at.min(line.len())].rfind("[[")?;
    let end = start + 2 + line[start + 2..].find("]]")?;
    if at > end + 2 {
        return None;
    }
    let inner = &line[start + 2..end];
    let target = inner.split(['|', '#']).next().unwrap_or("").trim();
    (!target.is_empty()).then(|| target.to_owned())
}

/// What is typed after an unclosed `[[` before the caret: the completion query.
pub fn open_wikilink(before_caret: &str) -> Option<&str> {
    let start = before_caret.rfind("[[")?;
    let q = &before_caret[start + 2..];
    (!q.contains("]]") && !q.contains('[')).then_some(q)
}

/// The note as plain Markdown for a reader: `[[t|a]]` becomes a link to
/// `wiki:t` (and `![[x]]` one to `x`); code blocks stay as they are.
pub fn for_reading(src: &str) -> String {
    wiki_to_links(src, false)
}

/// The frontmatter block (with its closing `---` line) and the body after it.
pub fn split_frontmatter(src: &str) -> (&str, &str) {
    src.split_at(frontmatter(src).range.map_or(0, |r| r.end))
}

/// A note body as the WYSIWYG editor reads it: wikilinks become links to
/// `wiki:target` (`wiki:!target` for embeds), so they show as links and
/// [`from_rich`] can write them back.
pub fn to_rich(body: &str) -> String {
    wiki_to_links(body, true)
}

/// What the WYSIWYG editor wrote, back in the note's own syntax: `wiki:`
/// links become `[[target|alias]]` again, a `[[...]]` typed by hand and a
/// `#tag` at a line's start lose the escapes the writer gave them, and so
/// does `_` inside a word. Code blocks stay as they are.
// ponytail: line-based, ignores inline code spans; a `](<wiki:` typed inside
// backticks would be rewritten.
pub fn from_rich(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut fence: Option<&str> = None;
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            out.push_str(line);
            continue;
        }
        let line = links_to_wiki(line);
        let line = typed_wikilinks(&line);
        let line = match line.strip_prefix("\\#") {
            Some(rest) if rest.starts_with(|c: char| !c.is_whitespace() && c != '#') => format!("#{rest}"),
            _ => line,
        };
        out.push_str(&intraword_underscores(&empty_task(&line)));
    }
    out
}

/// `- \[ \]` (an empty task, which Markdown reads as a list item of text
/// `[ ]`) → `- [ ]` again.
fn empty_task(line: &str) -> String {
    let body = line.trim_start();
    let marker = body.find(' ').filter(|&i| matches!(&body[..i], "-" | "*" | "+") || (body[..i].ends_with('.') && body[..i - 1].chars().all(|c| c.is_ascii_digit())));
    let Some(i) = marker else { return line.to_owned() };
    let after = &body[i + 1..];
    for b in ["\\[ \\]", "\\[x\\]", "\\[X\\]"] {
        if let Some(rest) = after.strip_prefix(b).filter(|r| r.trim().is_empty()) {
            let indent = &line[..line.len() - body.len()];
            return format!("{indent}{} [{}]{rest}", &body[..i], &b[2..3]);
        }
    }
    line.to_owned()
}

/// Removes Markdown backslash escapes (`\[` → `[`).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            continue;
        }
        out.push(c);
    }
    out
}

/// `[alias](<wiki:target>)` → `[[target]]` or `[[target|alias]]`.
fn links_to_wiki(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        let found = ["](<wiki:", "](wiki:"].iter().filter_map(|p| rest.find(p).map(|i| (i, *p))).min();
        let Some((k, pat)) = found else { break };
        let close = if pat.contains('<') { ">)" } else { ")" };
        let open = rest[..k].char_indices().rev().find(|&(i, c)| c == '[' && !rest[..i].ends_with('\\')).map(|(i, _)| i);
        let (Some(open), Some(end)) = (open, rest[k + pat.len()..].find(close)) else {
            out.push_str(&rest[..k + pat.len()]);
            rest = &rest[k + pat.len()..];
            continue;
        };
        let alias = unescape(&rest[open + 1..k]);
        let target = &rest[k + pat.len()..k + pat.len() + end];
        let (embed, target) = match target.strip_prefix('!') {
            Some(t) => ("!", t),
            None => ("", target),
        };
        let default = if embed.is_empty() { target.split('#').next().unwrap_or(target).trim() } else { target };
        out.push_str(&rest[..open]);
        if alias == default {
            out.push_str(&format!("{embed}[[{target}]]"));
        } else {
            out.push_str(&format!("{embed}[[{target}|{alias}]]"));
        }
        rest = &rest[k + pat.len() + end + close.len()..];
    }
    out.push_str(rest);
    out
}

/// `\[\[x\]\]` (a wikilink typed by hand, escaped by the writer) → `[[x]]`.
fn typed_wikilinks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find("\\[\\[") {
        let Some(j) = rest[i + 4..].find("\\]\\]") else { break };
        out.push_str(&rest[..i]);
        out.push_str(&format!("[[{}]]", unescape(&rest[i + 4..i + 4 + j])));
        rest = &rest[i + 4 + j + 4..];
    }
    out.push_str(rest);
    out
}

/// `snake\_case` → `snake_case`: `_` inside a word never makes emphasis.
fn intraword_underscores(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    for (i, &c) in chars.iter().enumerate() {
        let drop = c == '\\'
            && chars.get(i + 1) == Some(&'_')
            && i > 0
            && chars[i - 1].is_alphanumeric()
            && chars.get(i + 2).is_some_and(|c| c.is_alphanumeric());
        if !drop {
            out.push(c);
        }
    }
    out
}

fn wiki_to_links(src: &str, keep_embeds: bool) -> String {
    let mut out = String::with_capacity(src.len() + 64);
    let mut fence: Option<&str> = None;
    for line in src.split_inclusive('\n') {
        let t = line.trim_start();
        if let Some(f) = fence {
            if t.starts_with(f) {
                fence = None;
            }
            out.push_str(line);
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(&t[..3]);
            out.push_str(line);
            continue;
        }
        // Inline code (between backticks) stays as it is.
        // ponytail: counts single backticks; a ``double`` span with one ` inside is misread.
        for (k, seg) in line.split('`').enumerate() {
            if k > 0 {
                out.push('`');
            }
            if k % 2 == 1 {
                out.push_str(seg);
            } else {
                wiki_segment(&mut out, seg, keep_embeds);
            }
        }
    }
    out
}

fn wiki_segment(out: &mut String, mut rest: &str, keep_embeds: bool) {
    while let Some(i) = rest.find("[[") {
        let Some(j) = rest[i + 2..].find("]]") else { break };
        let inner = &rest[i + 2..i + 2 + j];
        let embed = rest[..i].ends_with('!');
        let before = if embed { &rest[..i - 1] } else { &rest[..i] };
        out.push_str(before);
        let (target, alias) = match inner.split_once('|') {
            Some((t, a)) => (t.trim(), a.trim()),
            None => (inner.trim(), inner.split('#').next().unwrap_or(inner).trim()),
        };
        if embed && keep_embeds {
            out.push_str(&format!("[{target}](<wiki:!{target}>)"));
        } else {
            out.push_str(&format!("[{alias}](<wiki:{target}>)"));
        }
        rest = &rest[i + 2 + j + 2..];
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_turns_wikilinks_into_links() {
        let src = "Xem [[Kế hoạch|đây]] và ![[ảnh.png]]\n```\n[[giữ]]\n```\n[[A#B]]\n";
        assert_eq!(
            for_reading(src),
            "Xem [đây](<wiki:Kế hoạch>) và [ảnh.png](<wiki:ảnh.png>)\n```\n[[giữ]]\n```\n[A](<wiki:A#B>)\n"
        );
    }

    #[test]
    fn rich_round_trip_keeps_note_syntax() {
        let body = "Xem [[Kế hoạch|đây]], [[A#B]], [[X]] và ![[ảnh.png]]\n```\n[[giữ]]\n```\nviết `[[Tên]]` nhé\n";
        let rich = to_rich(body);
        assert_eq!(rich, "Xem [đây](<wiki:Kế hoạch>), [A](<wiki:A#B>), [X](<wiki:X>) và [ảnh.png](<wiki:!ảnh.png>)\n```\n[[giữ]]\n```\nviết `[[Tên]]` nhé\n");
        assert_eq!(from_rich(&rich), body);
        // What the Markdown writer escapes.
        assert_eq!(from_rich("\\#tag và snake\\_case, \\_nghiêng\\_\n"), "#tag và snake_case, \\_nghiêng\\_\n");
        assert_eq!(from_rich("\\# không phải tag\n"), "\\# không phải tag\n");
        assert_eq!(from_rich("- \\[ \\]\n  1. \\[x\\]\n- \\[ \\] chữ\n"), "- [ ]\n  1. [x]\n- \\[ \\] chữ\n");
        assert_eq!(from_rich("Gõ \\[\\[Dự án\\]\\] nhé, [a\\_b](wiki:a_b)\n"), "Gõ [[Dự án]] nhé, [[a_b]]\n");
        let (fm, rest) = split_frontmatter(NOTE);
        assert!(fm.starts_with("---\n") && fm.ends_with("---\n"));
        assert!(rest.starts_with("# Đo bộ nhập liệu"));
        assert_eq!(split_frontmatter("# x\n"), ("", "# x\n"));
    }

    #[test]
    fn finds_links_under_the_caret() {
        let line = "Xem [[Dự án#Mục|đây]] nhé";
        let col = "Xem [[Dự".encode_utf16().count();
        assert_eq!(link_at(line, utf16_to_byte(line, col)).as_deref(), Some("Dự án"));
        assert_eq!(link_at(line, 1), None);
        assert_eq!(open_wikilink("abc [[Kế ho"), Some("Kế ho"));
        assert_eq!(open_wikilink("abc [[x]] y"), None);
    }

    const NOTE: &str = "---\nnote_id: \"5b23\"\nstatus: doing\ndue: 2027-01-12\ntags: [rust, nsh]\nweird:\n  nested: 1\n---\n# Đo bộ nhập liệu\n- [ ] Thử gõ Telex 📅 2027-01-10\n- [x] Xong #done\nXem thêm [[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]]\n```\n[[not a link]] #notatag\n```\n`[[also not]]` #real/tag và #123\n[rel](Projects/Plan.md) [web](https://x.y)\n";

    #[test]
    fn reads_a_note() {
        let n = parse(NOTE, "fallback");
        assert_eq!(n.title, "Đo bộ nhập liệu");
        assert_eq!(n.frontmatter.get("status"), Some(&Value::Text("doing".into())));
        assert_eq!(n.frontmatter.get("due"), Some(&Value::Date("2027-01-12".into())));
        assert!(matches!(n.frontmatter.get("weird"), Some(Value::Raw(_))));
        assert_eq!(n.tasks.len(), 2);
        assert_eq!(n.tasks[0].due.as_deref(), Some("2027-01-10"));
        assert!(n.tasks[1].done);
        let targets: Vec<_> = n.links.iter().map(|l| l.target.as_str()).collect();
        assert_eq!(targets, ["Kịch bản benchmark", "Dự án", "Projects/Plan.md"]);
        assert_eq!(n.links[1].anchor.as_deref(), Some("Mục tiêu"));
        assert_eq!(n.tags, ["done", "nsh", "real/tag", "rust"]);
    }

    #[test]
    fn set_field_keeps_other_bytes() {
        let out = set_field(NOTE, "status", &Value::Text("done".into())).unwrap();
        assert_eq!(out, NOTE.replace("status: doing", "status: done"));
        let added = set_field(NOTE, "priority", &Value::Number(2.0)).unwrap();
        assert!(added.contains("  nested: 1\npriority: 2\n---\n"));
        assert!(set_field(NOTE, "weird", &Value::Null).is_err());
        let fresh = set_field("# Hi\n", "status", &Value::Text("todo".into())).unwrap();
        assert_eq!(fresh, "---\nstatus: todo\n---\n# Hi\n");
        let crlf = "---\r\na: 1\r\n---\r\nx\r\n";
        assert_eq!(set_field(crlf, "a", &Value::Number(2.0)).unwrap(), "---\r\na: 2\r\n---\r\nx\r\n");
    }

    #[test]
    fn removes_a_field_and_its_lines() {
        assert_eq!(remove_field(NOTE, "status").unwrap(), NOTE.replace("status: doing\n", ""));
        assert_eq!(remove_field(NOTE, "weird").unwrap(), NOTE.replace("weird:\n  nested: 1\n", ""));
        assert_eq!(remove_field(NOTE, "nope").unwrap(), NOTE);
        assert_eq!(remove_field("# Hi\n", "a").unwrap(), "# Hi\n");
        assert_eq!(remove_field("---\r\na: 1\r\nb: 2\r\n---\r\n", "a").unwrap(), "---\r\nb: 2\r\n---\r\n");
    }

    #[test]
    fn reads_typed_property_values() {
        assert_eq!(parse_input("number", " 3,5 "), Some(Value::Number(3.5)));
        assert_eq!(parse_input("number", "ba"), None);
        assert_eq!(parse_input("number", ""), Some(Value::Null));
        assert_eq!(parse_input("date", "2027-02-30x"), None);
        assert_eq!(parse_input("date", "2027-02-03"), Some(Value::Date("2027-02-03".into())));
        assert_eq!(parse_input("text", "42"), Some(Value::Text("42".into())));
        assert_eq!(parse_input("list", "a, b,,c"), Some(Value::List(vec!["a".into(), "b".into(), "c".into()])));
        assert_eq!(parse_input("null", "false"), Some(Value::Bool(false)));
        assert_eq!(parse_input("null", "{x"), Some(Value::Text("{x".into())));
        assert_eq!(parse_input("raw", "x"), None);
        // A text that looks like a number is written quoted, and reads back as text.
        let out = set_field("# T\n", "code", &Value::Text("007".into())).unwrap();
        assert_eq!(parse(&out, "f").frontmatter.get("code"), Some(&Value::Text("007".into())));
        assert!(is_key("trạng thái") && !is_key("a: b") && !is_key("") && !is_key("-x") && !is_key(" a"));
    }

    #[test]
    fn broken_yaml_is_reported_not_fatal() {
        let n = parse("---\nfoo bar\n---\n# T\n", "f");
        assert!(n.frontmatter.error.is_some());
        assert_eq!(n.title, "T");
        assert!(set_field("---\nfoo bar\n---\n", "a", &Value::Null).is_err());
    }

    #[test]
    fn toggles_a_checkbox_in_place() {
        let src = "a\n- [ ] one\n- [x] two\n";
        assert_eq!(toggle_task(src, 1).unwrap(), "a\n- [x] one\n- [x] two\n");
        assert_eq!(toggle_task(src, 2).unwrap(), "a\n- [ ] one\n- [ ] two\n");
        assert!(toggle_task(src, 0).is_none());
    }

    #[test]
    fn renames_a_key_and_keeps_its_value() {
        let src = "---\nstatus: doing # now\ntags:\n  - a\n---\nbody status: x\n";
        assert_eq!(rename_field(src, "status", "state").unwrap(), src.replacen("status:", "state:", 1));
        assert_eq!(rename_field(src, "tags", "labels").unwrap(), src.replace("tags:", "labels:"));
        assert!(rename_field(src, "status", "tags").is_err());
        assert!(rename_field(src, "missing", "x").is_err());
        assert!(rename_field("# no fm\n", "a", "b").is_err());
    }

    #[test]
    fn reads_priority_and_reminders_and_moves_a_reminder() {
        let n = parse("- [ ] call ⏫ ⏰ 2027-01-02 14:30\n- [ ] pay 🔽 ⏰ 2027-01-03\n- [ ] plain\n", "x");
        let got: Vec<_> = n.tasks.iter().map(|t| (t.priority, t.remind.clone())).collect();
        assert_eq!(
            got,
            [(Some(2), Some("2027-01-02 14:30".into())), (Some(4), Some("2027-01-03 09:00".into())), (None, None)]
        );
        let src = "a\n- [ ] call ⏰ 2027-01-02 14:30 #work\n";
        assert_eq!(set_task_remind(src, 1, Some("2027-01-05 08:00")).unwrap(), "a\n- [ ] call #work ⏰ 2027-01-05 08:00\n");
        assert_eq!(set_task_remind(src, 1, None).unwrap(), "a\n- [ ] call #work\n");
        assert_eq!(set_task_remind("- [ ] x\r\n", 0, Some("2027-01-01 09:00")).unwrap(), "- [ ] x ⏰ 2027-01-01 09:00\r\n");
        assert!(set_task_remind(src, 0, None).is_none());
    }

    #[test]
    fn text_properties_that_are_links() {
        assert_eq!(link_of("https://corvi.dev/a?b=1").as_deref(), Some("https://corvi.dev/a?b=1"));
        assert_eq!(link_of("an@corvi.dev").as_deref(), Some("mailto:an@corvi.dev"));
        assert_eq!(link_of("+84 (28) 3822-1234").as_deref(), Some("tel:+842838221234"));
        for no in ["doing", "a@b", "@x.y", "an @x.y", "123", "12-2027", "https://a b", "1+2345678"] {
            assert_eq!(link_of(no), None, "{no}");
        }
    }
}
