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
    /// What the note is called: see [`parse`].
    pub title: String,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub tags: Vec<String>,
    pub tasks: Vec<Task>,
}

/// The file name of a note nobody has named: `Untitled`, then digits. Its
/// title follows its first line; the name itself never changes, so links to
/// it hold while the title does.
pub const UNTITLED: &str = "Untitled";

/// Whether a file named `stem` is a note nobody has named.
pub fn is_untitled(stem: &str) -> bool {
    stem.strip_prefix(UNTITLED).is_some_and(|rest| {
        rest.is_empty()
            || (rest.starts_with(' ')
                && rest
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-')))
    })
}

/// The first line of `body` with any text, as a title: Markdown's markers
/// taken off, at most 80 characters.
pub fn line_title(body: &str) -> Option<String> {
    body.lines().find_map(|l| {
        let mut t = l.trim();
        // Block markers can stack: `> - [ ] text`.
        loop {
            let bare = t.trim_start_matches('#');
            let next = if bare.len() < t.len() && (bare.is_empty() || bare.starts_with(' ')) {
                bare
            } else if let Some(r) = ["> ", "- ", "* ", "+ ", "[ ] ", "[x] ", "[X] "]
                .iter()
                .find_map(|m| t.strip_prefix(m))
            {
                r
            } else if starts_numbered(t) {
                t.split_once(". ").map_or("", |(_, r)| r)
            } else {
                break;
            };
            t = next.trim_start();
        }
        let mut s = plain_links(&unescape(&link_labels(t)));
        for m in ["**", "__", "~~", "==", "||", "`"] {
            s = s.replace(m, "");
        }
        let s = s.trim().trim_matches(|c| matches!(c, '*' | '_')).trim();
        // A rule, a fence or a bare marker names nothing.
        if !s.chars().any(char::is_alphanumeric) {
            return None;
        }
        Some(if s.chars().count() > 80 {
            format!("{}…", s.chars().take(79).collect::<String>().trim_end())
        } else {
            s.to_owned()
        })
    })
}

/// `[label](url)` and `![alt](url)` as their label.
fn link_labels(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(mid) = rest.find("](") {
        let (Some(open), Some(len)) = (rest[..mid].rfind('['), rest[mid + 2..].find(')')) else {
            break;
        };
        out.push_str(rest[..open].strip_suffix('!').unwrap_or(&rest[..open]));
        out.push_str(&rest[open + 1..mid]);
        rest = &rest[mid + 2 + len + 1..];
    }
    out.push_str(rest);
    out
}

/// Reads a note. `fallback` is its file name without `.md`. The title is the
/// frontmatter's `title` (a name the person gave); for a note nobody named,
/// its first line; else its first H1, else `fallback`.
pub fn parse(src: &str, fallback: &str) -> Note {
    let frontmatter = frontmatter(src);
    let body_start = frontmatter.range.as_ref().map_or(0, |r| r.end);
    let mut note = Note {
        frontmatter,
        ..Note::default()
    };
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
            if !(t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("+ ")
                || starts_numbered(t))
            {
                continue;
            }
        }
        let line = strip_inline_code(raw);

        if let Some((level, text)) = heading(&line) {
            if level == 1 && note.title.is_empty() {
                note.title = plain_links(&text);
            }
            note.headings.push(Heading {
                level,
                text,
                line: line_no,
            });
        }
        // An empty checkbox (a template's `- [ ] `) is a place to write, not a task.
        if let Some((done, text)) = task(&line).filter(|(_, t)| !t.trim().is_empty()) {
            let due = find_due(&text);
            let priority = PRIORITIES
                .iter()
                .find(|(m, _)| text.contains(m))
                .map(|(_, p)| *p);
            let remind = find_remind(&text);
            note.tasks.push(Task {
                line: line_no,
                done,
                text,
                due,
                priority,
                remind,
            });
        }
        scan_links(&line, line_no, raw.trim(), &mut note.links);
        scan_tags(&line, &mut note.tags);
    }
    match note.frontmatter.get("tags") {
        Some(Value::List(l)) => note
            .tags
            .extend(l.iter().map(|t| t.trim_start_matches('#').to_owned())),
        Some(Value::Text(t)) => note.tags.extend(
            t.split([',', ' '])
                .filter(|t| !t.is_empty())
                .map(|t| t.trim_start_matches('#').to_owned()),
        ),
        _ => {}
    }
    note.tags.sort();
    note.tags.dedup();
    let given = match note.frontmatter.get("title") {
        Some(Value::Raw(_) | Value::List(_)) | None => String::new(),
        Some(v) => v.display().trim().to_owned(),
    };
    if !given.is_empty() {
        note.title = given;
    } else if is_untitled(fallback) {
        note.title = line_title(&src[body_start..]).unwrap_or_else(|| UNTITLED.to_owned());
    } else if note.title.is_empty() {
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
        Some((
            hashes as u8,
            line[hashes..]
                .trim()
                .trim_end_matches('#')
                .trim()
                .to_owned(),
        ))
    } else {
        None
    }
}

fn task(line: &str) -> Option<(bool, String)> {
    let t = line.trim_start();
    let rest = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .or_else(|| t.strip_prefix("+ "))
        .or_else(|| {
            let d = t.bytes().take_while(u8::is_ascii_digit).count();
            (d > 0).then(|| t[d..].strip_prefix(". ")).flatten()
        })?;
    let done = if rest.starts_with("[ ] ") || rest == "[ ]" {
        false
    } else if rest.starts_with("[x] ") || rest.starts_with("[X] ") || rest == "[x]" || rest == "[X]"
    {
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
    let time = d[10..]
        .trim_start()
        .get(..5)
        .filter(|t| is_time(t))
        .unwrap_or("09:00");
    Some(format!("{date} {time}"))
}

/// `HH:MM`, 24-hour.
fn is_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && s[..2].parse::<u8>().is_ok_and(|h| h < 24)
        && s[3..].parse::<u8>().is_ok_and(|m| m < 60)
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
        let Some(len) = line[start + 2..].find("]]") else {
            break;
        };
        let inner = &line[start + 2..start + 2 + len];
        let embed = start > 0 && line.as_bytes()[start - 1] == b'!';
        let target_part = inner.split('|').next().unwrap_or("");
        let (target, anchor) = match target_part.split_once('#') {
            Some((t, a)) => (t, Some(a.trim().to_owned())),
            None => (target_part, None),
        };
        if !target.trim().is_empty() || anchor.is_some() {
            out.push(Link {
                target: target.trim().to_owned(),
                anchor,
                embed,
                line: line_no,
                context: context.to_owned(),
            });
        }
        i = start + 2 + len + 2;
    }
    // [text](relative.md)
    let mut i = 0;
    while let Some(at) = line[i..].find("](") {
        let open = i + at + 2;
        let Some(len) = line[open..].find(')') else {
            break;
        };
        let dest = line[open..open + len].trim();
        let dest = dest.trim_start_matches('<').trim_end_matches('>');
        i = open + len;
        if dest.contains("://")
            || dest.starts_with("mailto:")
            || dest.starts_with('#')
            || dest.is_empty()
        {
            continue;
        }
        let (path, anchor) = match dest.split_once('#') {
            Some((p, a)) => (p, Some(a.to_owned())),
            None => (dest, None),
        };
        let path = percent_decode(path);
        if path.ends_with(".md") || !path.contains('.') {
            let embed = line[..open - 2]
                .rfind('[')
                .is_some_and(|b| b > 0 && line.as_bytes()[b - 1] == b'!');
            out.push(Link {
                target: path,
                anchor,
                embed,
                line: line_no,
                context: context.to_owned(),
            });
        }
    }
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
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
        let tag: String = line[i + 1..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))
            .collect();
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
    let Some(first_end) = s.find('\n') else {
        return Frontmatter::default();
    };
    if s[..first_end].trim_end() != "---" {
        return Frontmatter::default();
    }
    let mut pos = first_end + 1;
    let mut lines = Vec::new();
    let end = loop {
        if pos >= s.len() {
            return Frontmatter {
                error: Some("Frontmatter has no closing ---".into()),
                ..Frontmatter::default()
            };
        }
        let next = s[pos..].find('\n').map_or(s.len(), |n| pos + n + 1);
        let line = s[pos..next].trim_end_matches(['\n', '\r']);
        if line == "---" || line == "..." {
            break next;
        }
        lines.push(line);
        pos = next;
    };
    let mut fm = Frontmatter {
        range: Some(offset..offset + end),
        ..Frontmatter::default()
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t', '-']) {
            fm.error
                .get_or_insert_with(|| format!("Unexpected line: {line}"));
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            fm.error
                .get_or_insert_with(|| format!("Expected key: value, got: {line}"));
            continue;
        };
        let key = key.trim().trim_matches('"').to_owned();
        let rest = rest.trim();
        let value = if rest.is_empty() {
            let mut items = Vec::new();
            let mut raw = false;
            while i < lines.len()
                && (lines[i].starts_with([' ', '\t', '-']) || lines[i].trim().is_empty())
            {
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
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s[1..s.len() - 1].replace("\\\"", "\"").replace("''", "'")
    } else {
        s.to_owned()
    }
}

fn scalar(s: &str) -> Value {
    if s.starts_with('[') {
        return match s.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            Some(inner) => Value::List(
                inner
                    .split(',')
                    .map(|v| unquote(v.trim()))
                    .filter(|v| !v.is_empty())
                    .collect(),
            ),
            None => Value::Raw(s.to_owned()),
        };
    }
    if s.starts_with('{')
        || s.starts_with('|')
        || s.starts_with('>')
        || s.starts_with('&')
        || s.starts_with('*')
    {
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
            && !s.starts_with([
                ' ', '-', '[', '{', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`',
            ])
            && !s.contains(": ")
            && !s.contains(" #")
            && !s.ends_with([' ', ':'])
            && !matches!(s, "true" | "false" | "null" | "~" | "True" | "False")
            && s.parse::<f64>().is_err()
            && !s.contains(['\n', ',', ']']);
        if plain {
            s.to_owned()
        } else {
            format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
        }
    }
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Date(d) => d.clone(),
        Value::Text(s) => text(s),
        Value::List(l) => format!(
            "[{}]",
            l.iter().map(|s| text(s)).collect::<Vec<_>>().join(", ")
        ),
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
    let range = fm
        .range
        .clone()
        .filter(|_| fm.get(from).is_some())
        .ok_or_else(|| format!("“{from}” is not set"))?;
    let mut at = range.start;
    for l in src[range.clone()].split_inclusive('\n') {
        if !l.starts_with([' ', '\t', '-'])
            && l.split_once(':')
                .is_some_and(|(k, _)| k.trim().trim_matches('"') == from)
        {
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
    // A file in the vault: `[[name.pdf]]`, or a path with a file's extension.
    if let Some(inner) = v.strip_prefix("[[").and_then(|r| r.strip_suffix("]]")) {
        let t = inner.split('|').next().unwrap_or(inner).trim();
        return (!t.is_empty() && !t.contains("]]")).then(|| format!("vault:{t}"));
    }
    const FILES: [&str; 22] = [
        "pdf", "png", "jpg", "jpeg", "gif", "webp", "svg", "heic", "mp3", "m4a", "wav", "mp4",
        "mov", "zip", "docx", "xlsx", "pptx", "csv", "txt", "md", "epub", "json",
    ];
    if !v.contains("://") && !v.contains('\n') {
        if let Some((_, ext)) = v.rsplit_once('.') {
            if FILES.contains(&ext.to_lowercase().as_str()) {
                return Some(format!("vault:{v}"));
            }
        }
    }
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
    let phone = digits >= 7
        && v.chars()
            .all(|c| c.is_ascii_digit() || " +-.()".contains(c))
        && !v[1..].contains('+');
    phone.then(|| {
        format!(
            "tel:{}",
            v.chars()
                .filter(|c| c.is_ascii_digit() || *c == '+')
                .collect::<String>()
        )
    })
}

/// Whether `key` can be written as a plain top-level YAML key.
pub fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key.trim() == key
        && !key.starts_with([
            '-', '#', '[', '{', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '?',
        ])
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
        "list" => Value::List(
            s.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
                .collect(),
        ),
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
        return Err(format!(
            "“{key}” has a YAML shape Corvi does not edit; change it in the source"
        ));
    }
    if value.is_none() && fm.get(key).is_none() {
        return Ok(src.to_owned());
    }
    let nl = if src.contains("\r\n") { "\r\n" } else { "\n" };
    let line = value
        .map(|v| format!("{key}: {}", render(v)).trim_end().to_owned())
        .unwrap_or_default();
    let Some(range) = fm.range else {
        let (bom, rest) = src
            .strip_prefix('\u{feff}')
            .map_or(("", src), |r| ("\u{feff}", r));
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
        let is_key = !l.starts_with([' ', '\t', '-'])
            && l.split_once(':')
                .is_some_and(|(k, _)| k.trim().trim_matches('"') == key);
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
            let open = l
                .find("[ ]")
                .or_else(|| l.find("[x]"))
                .or_else(|| l.find("[X]"))?;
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

/// `text` with each `[[target|label]]` shown as its label (`[[target]]` as
/// its target), as a title reads.
fn plain_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let Some(len) = rest[start + 2..].find("]]") else {
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &rest[start + 2..start + 2 + len];
        out.push_str(inner.rsplit_once('|').map_or(inner, |(_, l)| l));
        rest = &rest[start + 2 + len + 2..];
    }
    out.push_str(rest);
    out
}

/// The texts `line` hides between two `bar`s (`||text||`), as byte ranges.
/// `a || b || c` (spaces inside) hides nothing.
pub fn spoilers(line: &str, bar: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = line[at..].find(bar) {
        let start = at + i + bar.len();
        let text = line[start..].find(bar).map(|len| &line[start..start + len]);
        at = match text.filter(|t| !t.is_empty() && t.trim().len() == t.len()) {
            Some(t) => {
                out.push(start..start + t.len());
                start + t.len() + bar.len()
            }
            None => start,
        };
    }
    out
}

/// `src` with an asterisk for each byte its spoilers hide, for the places
/// that show a piece of a note as it is written: every position stays.
// ponytail: `a||b||c` in code is starred there too.
pub fn hide_spoilers(src: &str) -> std::borrow::Cow<'_, str> {
    // In a table the bars are escaped: a bare one ends the cell.
    let bars = ["||", "\\|\\|"];
    if !bars.iter().any(|b| src.contains(b)) {
        return src.into();
    }
    let mut out = String::with_capacity(src.len());
    for line in src.split_inclusive('\n') {
        let mut line = line.to_owned();
        for bar in bars {
            for r in spoilers(&line, bar) {
                line.replace_range(r.clone(), &"*".repeat(r.len()));
            }
        }
        out.push_str(&line);
    }
    out.into()
}

/// The block id a line ends with (`text ^id`), as `[[note#^id]]` finds it.
pub fn block_id(line: &str) -> Option<&str> {
    let (before, id) = line.trim_end().rsplit_once(" ^")?;
    (!before.is_empty()
        && !id.is_empty()
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .then_some(id)
}

/// The note as plain Markdown for a reader: `[[t|a]]` becomes a link to
/// `wiki:t` (and `![[x]]` one to `x`); code blocks stay as they are, but one
/// that names no language gets the one its code seems to be in, to be colored.
/// The frontmatter is left out: the properties panel shows it.
pub fn for_reading(src: &str) -> String {
    wiki_to_links(split_frontmatter(src).1, false)
}

/// What Markdown cannot say of a table (colors, a header column) is kept in a
/// comment after it, which other apps ignore:
/// `<!-- corvi:table header-col c2:bg=red r1:text=blue -->`.
const TABLE_LOOK: &str = "<!-- corvi:table ";

/// Around a table's look while it travels at the start of the table's first
/// cell (private-use characters, so never a note's own text).
pub const LOOK_MARKS: (char, char) = ('\u{E000}', '\u{E001}');

/// A line's quote marks and indent, and the rest.
fn quoted(line: &str) -> (&str, &str) {
    let body = line.trim_start_matches([' ', '\t', '>']);
    (&line[..line.len() - body.len()], body)
}

/// The look a comment line holds.
fn table_look(line: &str) -> Option<&str> {
    let look = quoted(line)
        .1
        .trim_end()
        .strip_prefix(TABLE_LOOK)?
        .strip_suffix("-->")?
        .trim();
    look.chars()
        .all(|c| c.is_ascii_alphanumeric() || " :=-".contains(c))
        .then_some(look)
}

/// Moves each table's look from the comment after it into its first cell
/// (between [`LOOK_MARKS`]), so whoever reads the table has it at hand.
pub fn fold_table_looks(src: &str) -> String {
    if !src.contains(TABLE_LOOK) {
        return src.to_owned();
    }
    let mut out: Vec<String> = Vec::new();
    let mut fence: Option<&str> = None;
    // The first line of the table just above, and whether it has ended.
    let mut table: Option<(usize, bool)> = None;
    for line in src.split_inclusive('\n') {
        let body = quoted(line).1;
        if let Some(f) = fence {
            if body.starts_with(f) {
                fence = None;
            }
        } else if body.starts_with("```") || body.starts_with("~~~") {
            (fence, table) = (Some(&body[..3]), None);
        } else if let (Some(look), Some((at, _))) = (table_look(line), table) {
            let bar = out[at].find('|').map_or(0, |i| i + 1);
            out[at].insert_str(bar, &format!(" {}{look}{} ", LOOK_MARKS.0, LOOK_MARKS.1));
            table = None;
            continue;
        } else if body.starts_with('|') {
            table = match table {
                Some((at, false)) => Some((at, false)),
                _ => Some((out.len(), false)),
            };
        } else if body.trim().is_empty() {
            table = table.map(|(at, _)| (at, true));
        } else {
            table = None;
        }
        out.push(line.to_owned());
    }
    out.concat()
}

/// Writes the looks [`fold_table_looks`] moved back as comments.
pub fn unfold_table_looks(src: &str) -> String {
    if !src.contains(LOOK_MARKS.0) {
        return src.to_owned();
    }
    let mut out = String::with_capacity(src.len() + 64);
    let mut pending: Option<(String, String)> = None;
    let write = |out: &mut String, (quote, look): (String, String)| {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!(
            "{}\n{quote}{TABLE_LOOK}{look} -->\n",
            quote.trim_end()
        ));
    };
    for line in src.split_inclusive('\n') {
        let (quote, body) = quoted(line);
        if !body.starts_with('|') {
            if let Some(p) = pending.take() {
                write(&mut out, p);
            }
        }
        let marks = line
            .split_once(LOOK_MARKS.0)
            .and_then(|(a, b)| b.split_once(LOOK_MARKS.1).map(|(look, b)| (a, look, b)));
        match marks {
            Some((before, look, after)) => {
                out.push_str(before);
                out.push_str(after.strip_prefix(' ').unwrap_or(after));
                if body.starts_with('|') {
                    pending = Some((quote.to_owned(), look.to_owned()));
                }
            }
            None => out.push_str(line),
        }
    }
    if let Some(p) = pending {
        write(&mut out, p);
    }
    out
}

/// `src` without the tables' look comments: what a person reads or searches.
pub fn without_table_looks(src: &str) -> std::borrow::Cow<'_, str> {
    if !src.contains(TABLE_LOOK) {
        return src.into();
    }
    src.split_inclusive('\n')
        .filter(|l| table_look(l).is_none())
        .collect::<String>()
        .into()
}

/// The frontmatter block (with its closing `---` line) and the body after it.
pub fn split_frontmatter(src: &str) -> (&str, &str) {
    src.split_at(frontmatter(src).range.map_or(0, |r| r.end))
}

/// What an embedded file is shown as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Image,
    Video,
}

pub const IMAGES: [&str; 11] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic", "tif", "tiff", "bmp",
];
pub const VIDEOS: [&str; 6] = ["mp4", "m4v", "mov", "webm", "mkv", "ogv"];

/// What `target` (a path or a web address) is, by its extension.
pub fn media(target: &str) -> Option<Media> {
    let path = target.split(['?', '#']).next().unwrap_or(target);
    let ext = path.rsplit_once('.')?.1.trim().to_lowercase();
    if IMAGES.contains(&ext.as_str()) {
        Some(Media::Image)
    } else {
        VIDEOS.contains(&ext.as_str()).then_some(Media::Video)
    }
}

/// An embed's caption and the width it asks for, as Obsidian writes it:
/// `caption|300`, `300` or `300x200` (the height follows the picture).
pub fn media_width(alt: &str) -> (&str, Option<f32>) {
    let (caption, size) = alt.rsplit_once('|').unwrap_or(("", alt));
    let width = size.split('x').next().unwrap_or(size).trim();
    let number = size.trim().chars().all(|c| c.is_ascii_digit() || c == 'x');
    match width.parse::<u16>() {
        Ok(w) if number && w > 0 => (caption.trim(), Some(f32::from(w))),
        _ => (alt, None),
    }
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
        let line = callout_marker(&html_tags(&line));
        let line = match line.strip_prefix("\\#") {
            Some(rest) if rest.starts_with(|c: char| !c.is_whitespace() && c != '#') => {
                format!("#{rest}")
            }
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
    let marker = body.find(' ').filter(|&i| {
        matches!(&body[..i], "-" | "*" | "+")
            || (body[..i].ends_with('.') && body[..i - 1].chars().all(|c| c.is_ascii_digit()))
    });
    let Some(i) = marker else {
        return line.to_owned();
    };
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

/// `> \\[!note\\] Title` (a callout's marker, escaped by the writer) → `> [!note] Title`.
fn callout_marker(line: &str) -> String {
    let body = line.trim_start_matches(|c: char| c == '>' || c == ' ');
    let quoted = &line[..line.len() - body.len()];
    if !quoted.contains('>') {
        return line.to_owned();
    }
    match body.strip_prefix("\\[!").and_then(|r| r.split_once("\\]")) {
        Some((kind, rest))
            if !kind.is_empty() && kind.chars().all(|c| c.is_alphanumeric() || c == '-') =>
        {
            format!("{quoted}[!{kind}]{rest}")
        }
        _ => line.to_owned(),
    }
}

/// `\\<details>` → `<details>`: HTML in a note is the note's, not text to escape.
// ponytail: a `<` typed as text before a letter is written back raw too, as
// Obsidian writes it; code spans on the line are not told apart.
fn html_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(i) = rest.find("\\<") {
        let tag =
            rest[i + 2..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        out.push_str(&rest[..i]);
        if !tag {
            out.push('\\');
        }
        out.push('<');
        rest = &rest[i + 2..];
    }
    out.push_str(rest);
    out
}

/// `[alias](<wiki:target>)` → `[[target]]` or `[[target|alias]]`; and the
/// other links [`to_rich`] makes: `fn:`/`fnd:` → `[^id]`, `hl:` → `==text==`.
fn links_to_wiki(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        let found = [
            "](<wiki:", "](wiki:", "](<fn:", "](fn:", "](<fnd:", "](fnd:", "](<hl:", "](hl:",
        ]
        .iter()
        .filter_map(|p| rest.find(p).map(|i| (i, *p)))
        .min();
        let Some((k, pat)) = found else { break };
        let close = if pat.contains('<') { ">)" } else { ")" };
        let open = rest[..k]
            .char_indices()
            .rev()
            .find(|&(i, c)| c == '[' && !rest[..i].ends_with('\\'))
            .map(|(i, _)| i);
        let (Some(open), Some(end)) = (open, rest[k + pat.len()..].find(close)) else {
            out.push_str(&rest[..k + pat.len()]);
            rest = &rest[k + pat.len()..];
            continue;
        };
        let target = &rest[k + pat.len()..k + pat.len() + end];
        if !pat.contains("wiki:") {
            let text = &rest[open + 1..k];
            out.push_str(&rest[..open]);
            if pat.contains("hl:") {
                out.push_str(&format!("=={text}=="));
            } else {
                let id = unescape(text);
                out.push_str(&format!("[^{}]", id.trim_start_matches('^')));
            }
            rest = &rest[k + pat.len() + end + close.len()..];
            continue;
        }
        let alias = unescape(&rest[open + 1..k]);
        let (embed, target) = match target.strip_prefix('!') {
            Some(t) => ("!", t),
            None => ("", target),
        };
        let default = if embed.is_empty() {
            target.split('#').next().unwrap_or(target).trim()
        } else {
            target
        };
        // A picture's own `!` (`wiki_segment`) is the embed's.
        let before = &rest[..open];
        out.push_str(match before.strip_suffix('!') {
            Some(b) if !embed.is_empty() && media(target).is_some() => b,
            _ => before,
        });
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
        let Some(j) = rest[i + 4..].find("\\]\\]") else {
            break;
        };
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
    let mut next = 0;
    for line in src.split_inclusive('\n') {
        next += line.len();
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
            let named = line.trim_end();
            out.push_str(named);
            // Never for the editor: it would write the guess to the file.
            if !keep_embeds && t[3..].trim().is_empty() {
                let code: String = src[next..]
                    .split_inclusive('\n')
                    .take_while(|l| !l.trim_start().starts_with(&t[..3]))
                    .collect();
                out.push_str(crate::code::guess_language(&code).unwrap_or_default());
            }
            out.push_str(&line[named.len()..]);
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
                let seg = highlights(seg);
                let seg = if keep_embeds {
                    footnotes(&seg, k == 0)
                } else {
                    seg
                };
                wiki_segment(&mut out, &seg, keep_embeds);
            }
        }
    }
    out
}

/// `==text==` → `[text](<hl:>)`: Markdown has no highlight, so it travels as
/// a link the editor styles and [`from_rich`] turns back. A setext underline
/// (`===`) and `a == b` (spaces inside) stay as they are.
fn highlights(seg: &str) -> String {
    if seg.trim().chars().all(|c| c == '=') {
        return seg.to_owned();
    }
    let mut out = String::with_capacity(seg.len());
    let mut rest = seg;
    while let Some(i) = rest.find("==") {
        let after = &rest[i + 2..];
        let close = after.find("==").filter(|&j| {
            j > 0
                && !after[..j].starts_with(char::is_whitespace)
                && !after[..j].ends_with(char::is_whitespace)
        });
        let Some(j) = close else {
            out.push_str(&rest[..i + 2]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..i]);
        out.push_str(&format!("[{}](<hl:>)", &after[..j]));
        rest = &after[j + 2..];
    }
    out.push_str(rest);
    out
}

/// A footnote id: `[^id]` with no space or bracket in `id`.
fn footnote_id(s: &str) -> Option<(&str, usize)> {
    let inner = s.strip_prefix("[^")?;
    let end = inner.find(']')?;
    let id = &inner[..end];
    (!id.is_empty() && !id.contains(|c: char| c.is_whitespace() || c == '['))
        .then_some((id, end + 3))
}

/// `[^id]` → `[^id](<fn:>)` and a definition line's `[^id]:` →
/// `[^id](<fnd:>):` (one href each, so the editor can style them; the id is
/// the link's text). The editor's Markdown has no footnotes and would drop
/// both; as links they show, jump (`fn:` → its definition and back) and come
/// back through [`from_rich`].
fn footnotes(seg: &str, line_start: bool) -> String {
    let mut out = String::with_capacity(seg.len() + 16);
    let mut rest = seg;
    if line_start {
        if let Some((id, len)) = footnote_id(seg).filter(|(_, len)| seg[*len..].starts_with(':')) {
            out.push_str(&format!("[^{id}](<fnd:>)"));
            rest = &seg[len..];
        }
    }
    while let Some(i) = rest.find("[^") {
        match footnote_id(&rest[i..]).filter(|(_, len)| !rest[i + len..].starts_with('(')) {
            Some((id, len)) => {
                out.push_str(&rest[..i]);
                out.push_str(&format!("[^{id}](<fn:>)"));
                rest = &rest[i + len..];
            }
            None => {
                out.push_str(&rest[..i + 2]);
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn wiki_segment(out: &mut String, mut rest: &str, keep_embeds: bool) {
    while let Some(i) = rest.find("[[") {
        let Some(j) = rest[i + 2..].find("]]") else {
            break;
        };
        let inner = &rest[i + 2..i + 2 + j];
        let embed = rest[..i].ends_with('!');
        let before = if embed { &rest[..i - 1] } else { &rest[..i] };
        out.push_str(before);
        let (target, alias) = match inner.split_once('|') {
            Some((t, a)) => (t.trim(), a.trim()),
            None => (
                inner.trim(),
                inner.split('#').next().unwrap_or(inner).trim(),
            ),
        };
        if embed && media(target).is_some() {
            // Drawn where it is, by the editor and the reader alike.
            let alt = inner.split_once('|').map_or(target, |_| alias);
            out.push_str(&format!("![{alt}](<wiki:!{target}>)"));
        } else if embed && keep_embeds {
            out.push_str(&format!("[{target}](<wiki:!{target}>)"));
        } else {
            out.push_str(&format!("[{alias}](<wiki:{target}>)"));
        }
        rest = &rest[i + 2 + j + 2..];
    }
    out.push_str(rest);
}

/// The line (0-based, in `text`) an anchor names: `^id` is the line ending
/// in ` ^id`, anything else the heading whose text matches (accents aside).
pub fn anchor_line(text: &str, anchor: &str) -> Option<usize> {
    let anchor = anchor.trim();
    if let Some(id) = anchor.strip_prefix('^') {
        let tail = format!(" ^{id}");
        return text.lines().position(|l| l.trim_end().ends_with(&tail));
    }
    let want = crate::text::fold(anchor);
    parse(text, "")
        .headings
        .into_iter()
        .find(|h| crate::text::fold(&h.text) == want)
        .map(|h| h.line)
}

/// Cuts the section under the heading on `line` (to the next heading as
/// high) out of `text`, `link` left in its place: (what is left, the
/// section's body under its heading, the heading's text).
pub fn cut_section(text: &str, line: usize, link: &str) -> Option<(String, String, String)> {
    let headings = parse(text, "").headings;
    let h = headings.iter().find(|h| h.line == line)?;
    let end = headings
        .iter()
        .find(|o| o.line > line && o.level <= h.level)
        .map_or(usize::MAX, |o| o.line);
    let (mut rest, mut cut) = (String::new(), String::new());
    for (i, l) in text.split_inclusive('\n').enumerate() {
        if i == line {
            rest.push_str(link);
            rest.push('\n');
        } else if (line + 1..end).contains(&i) {
            cut.push_str(l);
        } else {
            rest.push_str(l);
        }
    }
    Some((rest, format!("{}\n", cut.trim()), h.text.clone()))
}

/// What `![[note#anchor]]` shows: the heading's section (to the next
/// heading as high), the `^id` block's line, or the body without anchor.
pub fn section(text: &str, anchor: Option<&str>) -> Option<String> {
    let body = split_frontmatter(text).1;
    let Some(anchor) = anchor.filter(|a| !a.trim().is_empty()) else {
        return Some(body.trim().to_owned());
    };
    let at = anchor_line(body, anchor)?;
    let lines: Vec<&str> = body.lines().collect();
    if anchor.starts_with('^') {
        let l = lines[at].trim_end();
        return Some(l[..l.rfind(" ^").unwrap_or(l.len())].trim().to_owned());
    }
    let level = |l: &str| l.bytes().take_while(|b| *b == b'#').count();
    let own = level(lines[at]);
    let end = lines[at + 1..]
        .iter()
        .position(|l| (1..=own).contains(&level(l)) && l.as_bytes().get(level(l)) == Some(&b' '))
        .map_or(lines.len(), |p| at + 1 + p);
    Some(lines[at..end].join("\n").trim().to_owned())
}

/// For reading: a line that is only `![[note]]` or `![[note#anchor]]`
/// shows that note's text (its [`section`]) as a quote, embeds inside it
/// too, up to three deep. A note already on the way is left a link, so two
/// notes that embed each other end. `read(target)` gives a note's text, or
/// `None` (missing, or not a note) to leave the line as it is.
pub fn expand_embeds(src: &str, read: &dyn Fn(&str) -> Option<String>) -> String {
    fn go(src: &str, read: &dyn Fn(&str) -> Option<String>, seen: &mut Vec<String>) -> String {
        let mut out = String::with_capacity(src.len());
        let mut fence = false;
        for line in src.split_inclusive('\n') {
            let t = line.trim();
            if t.starts_with("```") || t.starts_with("~~~") {
                fence = !fence;
            }
            let embed = (!fence)
                .then(|| t.strip_prefix("![[")?.strip_suffix("]]"))
                .flatten()
                .filter(|inner| !inner.contains("]]"));
            let Some(inner) = embed else {
                out.push_str(line);
                continue;
            };
            let target = inner.split('|').next().unwrap_or(inner);
            let (name, anchor) = match target.split_once('#') {
                Some((n, a)) => (n, Some(a)),
                None => (target, None),
            };
            let key = crate::text::fold(target);
            let text = (seen.len() < 3 && !seen.contains(&key))
                .then(|| read(name))
                .flatten();
            let Some(part) = text.as_deref().and_then(|t| section(t, anchor)) else {
                out.push_str(line);
                continue;
            };
            seen.push(key);
            let inner = go(&part, read, seen);
            seen.pop();
            out.push_str(&format!("> **{target}**\n>\n"));
            for l in inner.lines() {
                out.push_str(if l.is_empty() { ">" } else { "> " });
                out.push_str(l);
                out.push('\n');
            }
            if !line.ends_with('\n') {
                out.pop();
            }
        }
        out
    }
    go(src, read, &mut Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unnamed_note_is_called_by_its_first_line() {
        let t = |src: &str| parse(src, "Untitled 2027-01-02 030405").title;
        assert_eq!(t(""), "Untitled");
        assert_eq!(
            t("---\nnote_id: \"x\"\n---\n\n  \nMua sữa\nvà bánh\n"),
            "Mua sữa"
        );
        assert_eq!(t("Dòng đầu\n# Mục\n"), "Dòng đầu");
        assert_eq!(t("---\n# \n## Kế **hoạch** quý\n"), "Kế hoạch quý");
        assert_eq!(
            t("- [ ] Gọi [An](tel:1) về [[a/b|dự án]]\n"),
            "Gọi An về dự án"
        );
        assert_eq!(t("\\#tag và snake\\_case\n"), "#tag và snake_case");
        assert_eq!(t(&"dài ".repeat(60)).chars().count(), 80);
        // A name the person gave stays, whatever the first line says.
        assert_eq!(t("---\ntitle: Tên tôi đặt\n---\nKhác\n"), "Tên tôi đặt");
        assert_eq!(parse("Dòng đầu\n", "Họp nhóm").title, "Họp nhóm");
        assert_eq!(parse("chữ\n# Mục\n", "Untitled plan").title, "Mục");
    }

    #[test]
    fn embedded_media_travel_as_images_and_come_back() {
        let src = "Xem ![[ảnh 1.png]] và ![[clip.mp4|300]], ![[note]]\n";
        let rich = to_rich(src);
        assert_eq!(
            rich,
            "Xem ![ảnh 1.png](<wiki:!ảnh 1.png>) và ![300](<wiki:!clip.mp4>), [note](<wiki:!note>)\n"
        );
        assert_eq!(from_rich(&rich), src);
        assert!(for_reading(src).contains("![300](<wiki:!clip.mp4>)"));
        assert_eq!(media("https://x.y/a.MOV?t=1"), Some(Media::Video));
        assert_eq!(media("a/b.JPG"), Some(Media::Image));
        assert_eq!(media("Báo cáo.pdf"), None);
        assert_eq!(media_width("Sơ đồ|300"), ("Sơ đồ", Some(300.0)));
        assert_eq!(media_width("300x200"), ("", Some(300.0)));
        assert_eq!(media_width("Hình 3"), ("Hình 3", None));
        assert_eq!(media_width("a|b"), ("a|b", None));
    }

    #[test]
    fn a_section_is_cut_out_with_a_link_in_its_place() {
        let text =
            "# A\n\nintro\n\n## B\n\nb text\n\n### B1\n\ndeep\n\n```\n## not\n```\n\n## C\n\nc\n";
        let (rest, note, title) = cut_section(text, 4, "[[B]]").unwrap();
        assert_eq!(title, "B");
        assert_eq!(rest, "# A\n\nintro\n\n[[B]]\n## C\n\nc\n");
        assert!(note.starts_with("b text"));
        assert!(note.contains("### B1") && note.contains("## not"));
        assert_eq!(cut_section(text, 1, "x"), None);
    }

    #[test]
    fn anchors_sections_and_embeds_without_loops() {
        let note = "---\na: 1\n---\n# Đầu\nmở\n## Mục tiêu\nmột\n### Con\nhai\n## Khác\nba ^blk1\n";
        assert_eq!(anchor_line(note, "muc tieu"), Some(5));
        assert_eq!(anchor_line(note, "^blk1"), Some(10));
        assert_eq!(anchor_line(note, "không có"), None);
        assert_eq!(
            section(note, Some("Mục tiêu")).unwrap(),
            "## Mục tiêu\nmột\n### Con\nhai"
        );
        assert_eq!(section(note, Some("^blk1")).unwrap(), "ba");
        assert_eq!(section(note, None).unwrap().lines().next(), Some("# Đầu"));
        let read = |t: &str| match t {
            "A" => Some("chữ A\n![[B]]\n".to_owned()),
            "B" => Some("chữ B\n![[A]]\n".to_owned()),
            "N" => Some(note.to_owned()),
            _ => None,
        };
        let out = expand_embeds("trước\n![[A]]\nsau\n", &read);
        // A shows B, B would show A again: that one stays a link.
        assert_eq!(
            out,
            "trước\n> **A**\n>\n> chữ A\n> > **B**\n> >\n> > chữ B\n> > ![[A]]\nsau\n"
        );
        assert_eq!(
            expand_embeds("![[N#^blk1]]", &read),
            "> **N#^blk1**\n>\n> ba"
        );
        // Images, missing notes and code stay.
        for s in ["![[ảnh.png]]\n", "x ![[A]] y\n", "```\n![[A]]\n```\n"] {
            assert_eq!(expand_embeds(s, &read), s);
        }
    }

    #[test]
    fn spoilers_are_starred_byte_for_byte() {
        for (src, want) in [
            ("a ||mật|| b ||x||\n", "a ||*****|| b ||*||\n"),
            ("| \\|\\|x y\\|\\| | b |", "| \\|\\|***\\|\\| | b |"),
            ("a || b || c", "a || b || c"),
            ("a || b ||c||", "a || b ||*||"),
            ("||một\nhai||", "||một\nhai||"),
            ("||||", "||||"),
        ] {
            assert_eq!(hide_spoilers(src), want);
        }
        assert_eq!(line_title("||Bí mật||").as_deref(), Some("Bí mật"));
    }

    #[test]
    fn footnotes_and_highlights_travel_as_links() {
        assert_eq!(
            to_rich("Có ==tô== và[^a].\n[^a]: Ghi.\n"),
            "Có [tô](<hl:>) và[^a](<fn:>).\n[^a](<fnd:>): Ghi.\n"
        );
        // Not highlights or footnotes: spaced `==`, setext underlines, code, links.
        for same in [
            "a == b == c\n",
            "Tiêu đề\n===\n",
            "`==x==` và `[^1]`\n",
            "[^x](https://x)\n",
        ] {
            assert_eq!(to_rich(same), same);
        }
        assert_eq!(
            from_rich("Có [tô](<hl:>) và[\\^a](<fn:>).\n[^a](<fnd:>): Ghi.\n"),
            "Có ==tô== và[^a].\n[^a]: Ghi.\n"
        );
        assert_eq!(
            from_rich("> \\[!tip\\] Mẹo\n\\<br> 1 \\< 2\n"),
            "> [!tip] Mẹo\n<br> 1 \\< 2\n"
        );
    }

    #[test]
    fn an_empty_checkbox_is_not_a_task() {
        let note = parse("- [ ] \n- [ ]\n- [ ] Viết\n- [x] Xong\n", "x");
        let texts: Vec<_> = note
            .tasks
            .iter()
            .map(|t| (t.line, t.text.as_str()))
            .collect();
        assert_eq!(texts, [(2, "Viết"), (3, "Xong")]);
    }

    #[test]
    fn reading_turns_wikilinks_into_links() {
        let src = "Xem [[Kế hoạch|đây]] và ![[ảnh.png]]\n```\n[[giữ]]\n```\n[[A#B]]\n";
        assert_eq!(
            for_reading(src),
            "Xem [đây](<wiki:Kế hoạch>) và ![ảnh.png](<wiki:!ảnh.png>)\n```\n[[giữ]]\n```\n[A](<wiki:A#B>)\n"
        );
        assert_eq!(for_reading("---\nicon: x\n---\n# T\n"), "# T\n");
        // A guessed language is for reading only, and never over a named one.
        let code = "```\nfn a() {}\n```\n~~~js\nfn a() {}\n~~~\n";
        assert_eq!(for_reading(code), code.replacen("```", "```rust", 1));
        assert_eq!(to_rich(code), code);
        assert_eq!(block_id("Một ý ^ab-12"), Some("ab-12"));
        assert_eq!(
            parse("# Tin [[Kế hoạch]] và [[a/b|B]]\n", "x").title,
            "Tin Kế hoạch và B"
        );
        assert_eq!(block_id("^ab"), None);
        assert_eq!(block_id("giá 2^3"), None);
    }

    #[test]
    fn rich_round_trip_keeps_note_syntax() {
        let body = "Xem [[Kế hoạch|đây]], [[A#B]], [[X]] và ![[ảnh.png]]\n```\n[[giữ]]\n```\nviết `[[Tên]]` nhé\n";
        let rich = to_rich(body);
        assert_eq!(
            rich,
            "Xem [đây](<wiki:Kế hoạch>), [A](<wiki:A#B>), [X](<wiki:X>) và ![ảnh.png](<wiki:!ảnh.png>)\n```\n[[giữ]]\n```\nviết `[[Tên]]` nhé\n"
        );
        assert_eq!(from_rich(&rich), body);
        // What the Markdown writer escapes.
        assert_eq!(
            from_rich("\\#tag và snake\\_case, \\_nghiêng\\_\n"),
            "#tag và snake_case, \\_nghiêng\\_\n"
        );
        assert_eq!(from_rich("\\# không phải tag\n"), "\\# không phải tag\n");
        assert_eq!(
            from_rich("- \\[ \\]\n  1. \\[x\\]\n- \\[ \\] chữ\n"),
            "- [ ]\n  1. [x]\n- \\[ \\] chữ\n"
        );
        assert_eq!(
            from_rich("Gõ \\[\\[Dự án\\]\\] nhé, [a\\_b](wiki:a_b)\n"),
            "Gõ [[Dự án]] nhé, [[a_b]]\n"
        );
        let (fm, rest) = split_frontmatter(NOTE);
        assert!(fm.starts_with("---\n") && fm.ends_with("---\n"));
        assert!(rest.starts_with("# Đo bộ nhập liệu"));
        assert_eq!(split_frontmatter("# x\n"), ("", "# x\n"));
    }

    #[test]
    fn finds_links_under_the_caret() {
        let line = "Xem [[Dự án#Mục|đây]] nhé";
        let col = "Xem [[Dự".encode_utf16().count();
        assert_eq!(
            link_at(line, utf16_to_byte(line, col)).as_deref(),
            Some("Dự án")
        );
        assert_eq!(link_at(line, 1), None);
        assert_eq!(open_wikilink("abc [[Kế ho"), Some("Kế ho"));
        assert_eq!(open_wikilink("abc [[x]] y"), None);
    }

    const NOTE: &str = "---\nnote_id: \"5b23\"\nstatus: doing\ndue: 2027-01-12\ntags: [rust, nsh]\nweird:\n  nested: 1\n---\n# Đo bộ nhập liệu\n- [ ] Thử gõ Telex 📅 2027-01-10\n- [x] Xong #done\nXem thêm [[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]]\n```\n[[not a link]] #notatag\n```\n`[[also not]]` #real/tag và #123\n[rel](Projects/Plan.md) [web](https://x.y)\n";

    #[test]
    fn reads_a_note() {
        let n = parse(NOTE, "fallback");
        assert_eq!(n.title, "Đo bộ nhập liệu");
        assert_eq!(
            n.frontmatter.get("status"),
            Some(&Value::Text("doing".into()))
        );
        assert_eq!(
            n.frontmatter.get("due"),
            Some(&Value::Date("2027-01-12".into()))
        );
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
        assert_eq!(
            set_field(crlf, "a", &Value::Number(2.0)).unwrap(),
            "---\r\na: 2\r\n---\r\nx\r\n"
        );
    }

    #[test]
    fn removes_a_field_and_its_lines() {
        assert_eq!(
            remove_field(NOTE, "status").unwrap(),
            NOTE.replace("status: doing\n", "")
        );
        assert_eq!(
            remove_field(NOTE, "weird").unwrap(),
            NOTE.replace("weird:\n  nested: 1\n", "")
        );
        assert_eq!(remove_field(NOTE, "nope").unwrap(), NOTE);
        assert_eq!(remove_field("# Hi\n", "a").unwrap(), "# Hi\n");
        assert_eq!(
            remove_field("---\r\na: 1\r\nb: 2\r\n---\r\n", "a").unwrap(),
            "---\r\nb: 2\r\n---\r\n"
        );
    }

    #[test]
    fn reads_typed_property_values() {
        assert_eq!(parse_input("number", " 3,5 "), Some(Value::Number(3.5)));
        assert_eq!(parse_input("number", "ba"), None);
        assert_eq!(parse_input("number", ""), Some(Value::Null));
        assert_eq!(parse_input("date", "2027-02-30x"), None);
        assert_eq!(
            parse_input("date", "2027-02-03"),
            Some(Value::Date("2027-02-03".into()))
        );
        assert_eq!(parse_input("text", "42"), Some(Value::Text("42".into())));
        assert_eq!(
            parse_input("list", "a, b,,c"),
            Some(Value::List(vec!["a".into(), "b".into(), "c".into()]))
        );
        assert_eq!(parse_input("null", "false"), Some(Value::Bool(false)));
        assert_eq!(parse_input("null", "{x"), Some(Value::Text("{x".into())));
        assert_eq!(parse_input("raw", "x"), None);
        // A text that looks like a number is written quoted, and reads back as text.
        let out = set_field("# T\n", "code", &Value::Text("007".into())).unwrap();
        assert_eq!(
            parse(&out, "f").frontmatter.get("code"),
            Some(&Value::Text("007".into()))
        );
        assert!(
            is_key("trạng thái")
                && !is_key("a: b")
                && !is_key("")
                && !is_key("-x")
                && !is_key(" a")
        );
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
        assert_eq!(
            rename_field(src, "status", "state").unwrap(),
            src.replacen("status:", "state:", 1)
        );
        assert_eq!(
            rename_field(src, "tags", "labels").unwrap(),
            src.replace("tags:", "labels:")
        );
        assert!(rename_field(src, "status", "tags").is_err());
        assert!(rename_field(src, "missing", "x").is_err());
        assert!(rename_field("# no fm\n", "a", "b").is_err());
    }

    #[test]
    fn reads_priority_and_reminders_and_moves_a_reminder() {
        let n = parse(
            "- [ ] call ⏫ ⏰ 2027-01-02 14:30\n- [ ] pay 🔽 ⏰ 2027-01-03\n- [ ] plain\n",
            "x",
        );
        let got: Vec<_> = n
            .tasks
            .iter()
            .map(|t| (t.priority, t.remind.clone()))
            .collect();
        assert_eq!(
            got,
            [
                (Some(2), Some("2027-01-02 14:30".into())),
                (Some(4), Some("2027-01-03 09:00".into())),
                (None, None)
            ]
        );
        let src = "a\n- [ ] call ⏰ 2027-01-02 14:30 #work\n";
        assert_eq!(
            set_task_remind(src, 1, Some("2027-01-05 08:00")).unwrap(),
            "a\n- [ ] call #work ⏰ 2027-01-05 08:00\n"
        );
        assert_eq!(
            set_task_remind(src, 1, None).unwrap(),
            "a\n- [ ] call #work\n"
        );
        assert_eq!(
            set_task_remind("- [ ] x\r\n", 0, Some("2027-01-01 09:00")).unwrap(),
            "- [ ] x ⏰ 2027-01-01 09:00\r\n"
        );
        assert!(set_task_remind(src, 0, None).is_none());
    }

    #[test]
    fn text_properties_that_are_links() {
        assert_eq!(
            link_of("https://corvi.dev/a?b=1").as_deref(),
            Some("https://corvi.dev/a?b=1")
        );
        assert_eq!(
            link_of("an@corvi.dev").as_deref(),
            Some("mailto:an@corvi.dev")
        );
        assert_eq!(
            link_of("+84 (28) 3822-1234").as_deref(),
            Some("tel:+842838221234")
        );
        assert_eq!(
            link_of("[[Báo cáo.pdf|bản in]]").as_deref(),
            Some("vault:Báo cáo.pdf")
        );
        assert_eq!(link_of("[[Dự án]]").as_deref(), Some("vault:Dự án"));
        assert_eq!(
            link_of("attachments/ảnh 1.PNG").as_deref(),
            Some("vault:attachments/ảnh 1.PNG")
        );
        for no in [
            "doing",
            "a@b",
            "@x.y",
            "an @x.y",
            "123",
            "12-2027",
            "https://a b",
            "1+2345678",
            "v1.2",
            "corvi.dev",
        ] {
            assert_eq!(link_of(no), None, "{no}");
        }
    }

    #[test]
    fn a_tables_look_travels_in_its_first_cell() {
        let src = "> | a | b |\n> | --- | --- |\n> | c | d |\n>\n> <!-- corvi:table header-col c2:bg=red -->\n\nsau\n";
        let folded = fold_table_looks(src);
        assert!(!folded.contains("<!--"), "{folded}");
        assert!(folded.starts_with("> | \u{E000}header-col c2:bg=red\u{E001}  a | b |"));
        // What the writer gives back: one space after the marks.
        let written = folded
            .replace("\u{E001}  a", "\u{E001} a")
            .replace("|\n>\n", "|\n");
        assert_eq!(unfold_table_looks(&written), src);
        assert_eq!(
            without_table_looks(src),
            "> | a | b |\n> | --- | --- |\n> | c | d |\n>\n\nsau\n"
        );
        // No table above, or shown as code: left as it is.
        for s in [
            "x\n\n<!-- corvi:table c1:bg=red -->\n",
            "| a |\n| - |\n\n```\n<!-- corvi:table c1:bg=red -->\n```\n",
        ] {
            assert_eq!(fold_table_looks(s), s);
        }
    }
}
