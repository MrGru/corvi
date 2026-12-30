//! Ways in and out: CSV, HTML, a Notion export and `corvi://` links. Imports
//! write new files only; nothing here edits a note that is already there.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::Path,
};

use crate::{
    md::{self, Value},
    vault::Vault,
    views::{self, Layout, Record, ViewDef},
};

// -- CSV --------------------------------------------------------------------

/// Reads CSV (RFC 4180: quotes, doubled quotes, CRLF, a BOM) into rows.
pub fn parse_csv(src: &str) -> Vec<Vec<String>> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let (mut rows, mut row, mut cell) = (Vec::new(), Vec::new(), String::new());
    let mut chars = src.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => cell.push(c),
            (false, '"') if cell.is_empty() => quoted = true,
            (false, ',') => row.push(std::mem::take(&mut cell)),
            (false, '\r') if chars.peek() == Some(&'\n') => {}
            (false, '\n') => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    rows
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// A view's rows as CSV: the title, then its columns.
pub fn records_to_csv(columns: &[String], records: &[Record]) -> String {
    let mut out = std::iter::once("title")
        .chain(columns.iter().map(String::as_str))
        .map(csv_cell)
        .collect::<Vec<_>>()
        .join(",");
    out.push_str("\r\n");
    for r in records {
        let row: Vec<String> = std::iter::once(r.title.as_str())
            .chain(columns.iter().map(|c| r.get(c)))
            .map(csv_cell)
            .collect();
        out.push_str(&row.join(","));
        out.push_str("\r\n");
    }
    out
}

/// Reads an exported cell as a property value: ISO and English month dates,
/// numbers, Yes/No checkboxes; anything else stays text.
fn typed(s: &str) -> Value {
    let s = s.trim();
    if s.is_empty() {
        return Value::Null;
    }
    if let Some(d) = english_date(s) {
        return Value::Date(d);
    }
    match s {
        "Yes" | "yes" | "true" | "TRUE" => return Value::Bool(true),
        "No" | "no" | "false" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    match md::parse_input("null", s) {
        Some(v @ (Value::Date(_) | Value::Number(_))) => v,
        _ => Value::Text(s.to_owned()),
    }
}

/// "January 5, 2024" → "2024-01-05".
fn english_date(s: &str) -> Option<String> {
    chrono::NaiveDate::parse_from_str(s, "%B %d, %Y")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// The columns whose cells did not all read as one kind: kept as text.
fn untyped_columns(header: &[String], rows: &[Vec<String>]) -> Vec<String> {
    (1..header.len())
        .filter(|&c| {
            let kinds: Vec<&str> = rows
                .iter()
                .filter_map(|r| r.get(c))
                .map(|v| typed(v))
                .filter(|v| *v != Value::Null)
                .map(|v| v.kind())
                .collect();
            kinds.contains(&"text") && kinds.iter().any(|k| *k != "text")
        })
        .map(|c| header[c].clone())
        .collect()
}

fn note_text(title: &str, props: &[(String, Value)], body: &str) -> String {
    let mut text = String::new();
    let props: Vec<_> = props
        .iter()
        .filter(|(k, v)| md::is_key(k) && *v != Value::Null)
        .collect();
    if !props.is_empty() {
        text.push_str("---\n");
        for (k, v) in props {
            text.push_str(&format!("{k}: {}\n", md::render(v)));
        }
        text.push_str("---\n");
    }
    text.push_str(&format!("# {}\n", title.trim()));
    if !body.trim().is_empty() {
        text.push('\n');
        text.push_str(body.trim_start_matches('\n'));
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    text
}

/// The row's properties: every column but the first (the title).
fn row_props(header: &[String], row: &[String]) -> Vec<(String, Value)> {
    header
        .iter()
        .zip(row)
        .skip(1)
        .map(|(k, v)| (k.trim().to_owned(), typed(v)))
        .collect()
}

#[derive(Debug, Default, PartialEq)]
pub struct CsvReport {
    pub created: Vec<String>,
    /// Columns that mixed kinds and were kept as text.
    pub untyped: Vec<String>,
}

/// One new note per row in `folder`: the first column is its title, the
/// others its properties. Existing notes are never overwritten.
pub fn import_csv(
    vault: &Vault,
    csv: &str,
    folder: &str,
) -> Result<CsvReport, crate::vault::SaveError> {
    let rows = parse_csv(csv);
    let Some((header, rows)) = rows.split_first() else {
        return Ok(CsvReport::default());
    };
    let mut report = CsvReport {
        untyped: untyped_columns(header, rows),
        ..CsvReport::default()
    };
    for row in rows {
        let title = row
            .first()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .unwrap_or("Không tên");
        let rel = vault.unique_path(folder, &crate::vault::sanitize_name(title));
        vault.save(&rel, &note_text(title, &row_props(header, row), ""), None)?;
        report.created.push(rel);
    }
    Ok(report)
}

// -- HTML -------------------------------------------------------------------

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A picture or a video of the page.
fn media_tag(src: &str, alt: &str) -> String {
    let (caption, width) = md::media_width(alt);
    let width = width.map_or(String::new(), |w| format!(" width=\"{w}\""));
    let (src, caption) = (esc(src), esc(caption));
    if md::media(&src) == Some(md::Media::Video) {
        format!("<video controls src=\"{src}\" aria-label=\"{caption}\"{width}></video>")
    } else {
        format!("<img src=\"{src}\" alt=\"{caption}\"{width}>")
    }
}

/// Inline Markdown to HTML: code, bold, italic, strike, highlight, spoilers,
/// links, images and wikilinks (to `name.html`).
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let wrap = |out: &mut String, tag: &str, inner: &str| {
        out.push_str(&format!("<{tag}>{}</{tag}>", inline(inner)))
    };
    while let Some(c) = rest.chars().next() {
        let next = |n: usize| &rest[n..];
        if c == '`'
            && let Some(end) = rest[1..].find('`')
        {
            out.push_str(&format!("<code>{}</code>", esc(&rest[1..1 + end])));
            rest = next(end + 2);
            continue;
        }
        if rest.starts_with("||")
            && let Some(r) = md::spoilers(rest, "||").first().filter(|r| r.start == 2)
        {
            out.push_str(&format!(
                "<span class=\"spoiler\" tabindex=\"0\">{}</span>",
                inline(&rest[r.clone()])
            ));
            rest = next(r.end + 2);
            continue;
        }
        for (mark, tag) in [
            ("**", "strong"),
            ("__", "strong"),
            ("~~", "del"),
            ("==", "mark"),
        ] {
            if let Some(body) = rest.strip_prefix(mark)
                && let Some(end) = body.find(mark).filter(|e| *e > 0)
            {
                wrap(&mut out, tag, &body[..end]);
                rest = &body[end + mark.len()..];
                break;
            }
        }
        if !rest.starts_with(c) {
            continue;
        }
        if (c == '*' || c == '_')
            && let Some(end) = rest[1..].find(c).filter(|e| *e > 0)
        {
            wrap(&mut out, "em", &rest[1..1 + end]);
            rest = next(end + 2);
            continue;
        }
        let embed = rest.starts_with("![[");
        if embed || rest.starts_with("[[") {
            let start = if embed { 3 } else { 2 };
            if let Some(end) = rest[start..].find("]]") {
                let inner = &rest[start..start + end];
                let (target, label) = inner.split_once('|').unwrap_or((inner, inner));
                let target = target.split('#').next().unwrap_or(target);
                if embed && md::media(target).is_some() {
                    out.push_str(&media_tag(target, label));
                } else {
                    let stem = target
                        .rsplit('/')
                        .next()
                        .unwrap_or(target)
                        .trim_end_matches(".md");
                    out.push_str(&format!(
                        "<a href=\"{}.html\">{}</a>",
                        esc(stem),
                        esc(label)
                    ));
                }
                rest = next(start + end + 2);
                continue;
            }
        }
        let image = rest.starts_with("![");
        if image || c == '[' {
            let start = if image { 2 } else { 1 };
            if let Some(close) = rest[start..].find("](") {
                let label = &rest[start..start + close];
                let url_at = start + close + 2;
                // `(<a path (1).png>)` may hold spaces and brackets.
                let (open, close) = match rest[url_at..].starts_with('<') {
                    true => (1, ">)"),
                    false => (0, ")"),
                };
                if let Some(end) = rest[url_at..].find(close) {
                    let url = &rest[url_at + open..url_at + end];
                    let end = end + close.len() - 1;
                    if image {
                        out.push_str(&media_tag(url, label));
                    } else {
                        out.push_str(&format!("<a href=\"{}\">{}</a>", esc(url), inline(label)));
                    }
                    rest = next(url_at + end + 1);
                    continue;
                }
            }
        }
        out.push_str(&esc(&c.to_string()));
        rest = next(c.len_utf8());
    }
    out
}

/// A note as a standalone HTML page, styled for screen and print.
pub fn note_to_html(src: &str, fallback_title: &str) -> String {
    let note = md::parse(src, fallback_title);
    // ponytail: the page keeps a table's cells, not its colors.
    let body = md::without_table_looks(md::split_frontmatter(src).1);
    let mut out = String::new();
    let mut list: Option<&str> = None;
    let mut para: Vec<&str> = Vec::new();
    let mut lines = body.lines().peekable();
    let flush = |out: &mut String, para: &mut Vec<&str>| {
        if !para.is_empty() {
            out.push_str(&format!(
                "<p>{}</p>\n",
                para.iter()
                    .map(|l| inline(l.trim()))
                    .collect::<Vec<_>>()
                    .join("<br>\n")
            ));
            para.clear();
        }
    };
    let close = |out: &mut String, list: &mut Option<&str>| {
        if let Some(tag) = list.take() {
            out.push_str(&format!("</{tag}>\n"));
        }
    };
    while let Some(line) = lines.next() {
        let t = line.trim_start();
        let item = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .or_else(|| t.strip_prefix("+ "))
            .map(|r| ("ul", r))
            .or_else(|| {
                let d = t.bytes().take_while(u8::is_ascii_digit).count();
                (d > 0)
                    .then(|| t[d..].strip_prefix(". "))
                    .flatten()
                    .map(|r| ("ol", r))
            });
        if t.starts_with("```") || t.starts_with("~~~") {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
            let fence = &t[..3];
            let mut code = Vec::new();
            for l in lines.by_ref() {
                if l.trim_start().starts_with(fence) {
                    break;
                }
                code.push(esc(l));
            }
            out.push_str(&format!("<pre><code>{}</code></pre>\n", code.join("\n")));
        } else if let Some((tag, rest)) = item {
            flush(&mut out, &mut para);
            if list != Some(tag) {
                close(&mut out, &mut list);
                out.push_str(&format!("<{tag}>\n"));
                list = Some(tag);
            }
            let (check, rest) = match rest.get(..4) {
                Some("[ ] ") => ("<input type=\"checkbox\" disabled> ", &rest[4..]),
                Some("[x] " | "[X] ") => {
                    ("<input type=\"checkbox\" checked disabled> ", &rest[4..])
                }
                _ => ("", rest),
            };
            out.push_str(&format!("<li>{check}{}</li>\n", inline(rest)));
        } else if t.is_empty() {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
        } else if let Some(level) = (1..=6).find(|&n| t.starts_with(&format!("{} ", "#".repeat(n))))
        {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
            out.push_str(&format!(
                "<h{level}>{}</h{level}>\n",
                inline(t[level + 1..].trim())
            ));
        } else if let Some(q) = t.strip_prefix('>') {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
            out.push_str(&format!("<blockquote>{}</blockquote>\n", inline(q.trim())));
        } else if matches!(t.trim_end(), "---" | "***" | "___") {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
            out.push_str("<hr>\n");
        } else if t.starts_with('|') && md::spoilers(t, "||").first().is_none_or(|r| r.start != 2) {
            flush(&mut out, &mut para);
            close(&mut out, &mut list);
            let mut rows = vec![t];
            while let Some(l) = lines.peek().filter(|l| l.trim_start().starts_with('|')) {
                rows.push(l.trim_start());
                lines.next();
            }
            out.push_str("<table>\n");
            for (i, r) in rows.iter().enumerate() {
                // `\|` is a cell's own bar.
                let r = r.replace("\\|", "\u{E002}");
                let cells: Vec<&str> = r
                    .trim()
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .collect();
                if cells
                    .iter()
                    .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':')))
                {
                    continue;
                }
                let tag = if i == 0 { "th" } else { "td" };
                out.push_str("<tr>");
                for c in cells {
                    out.push_str(&format!(
                        "<{tag}>{}</{tag}>",
                        inline(&c.replace('\u{E002}', "|"))
                    ));
                }
                out.push_str("</tr>\n");
            }
            out.push_str("</table>\n");
        } else {
            close(&mut out, &mut list);
            para.push(line);
        }
    }
    flush(&mut out, &mut para);
    close(&mut out, &mut list);
    let props: String = note
        .frontmatter
        .fields
        .iter()
        .filter(|(k, v)| k != "note_id" && *v != Value::Null)
        .map(|(k, v)| format!("<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(&v.display())))
        .collect();
    let props = if props.is_empty() {
        String::new()
    } else {
        format!("<table class=\"props\">{props}</table>\n")
    };
    format!(
        "<!DOCTYPE html>\n<html lang=\"vi\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>\n{CSS}</style>\n</head>\n<body>\n{props}{out}</body>\n</html>\n",
        esc(&note.title)
    )
}

const CSS: &str = "body{font:16px/1.6 -apple-system,system-ui,sans-serif;max-width:42rem;margin:2rem auto;padding:0 1rem;color:#1c1c1e}
pre{background:#f4f4f5;padding:.75rem;overflow:auto;border-radius:6px}code{font-family:ui-monospace,monospace;font-size:.9em}
blockquote{border-left:3px solid #d4d4d8;margin:0;padding-left:1rem;color:#52525b}table{border-collapse:collapse}
th,td{border:1px solid #e4e4e7;padding:.25rem .5rem;text-align:left}table.props{font-size:.85em;margin-bottom:1rem}
img{max-width:100%}li{list-style-position:outside}
.spoiler{border-radius:6px;background:#f7f7f5;cursor:pointer;transition:background .24s ease-out}.spoiler:not(:hover,:focus){background:#efefed}
.spoiler,.spoiler *{transition:color .24s ease-out,text-shadow .24s ease-out}.spoiler:not(:hover,:focus),.spoiler:not(:hover,:focus) *{color:transparent;text-shadow:0 0 .6em #6b6a66}.spoiler:not(:hover,:focus) *{background:none;text-decoration:none}.spoiler:not(:hover,:focus) img{visibility:hidden}
@media (prefers-reduced-motion:reduce){.spoiler,.spoiler *{transition:none}}
@media print{body{margin:0;max-width:none}a{color:inherit}pre{white-space:pre-wrap}}
";

/// Turns an HTML page into Markdown: headings, paragraphs, line breaks,
/// emphasis, code, links, images, lists and quotes. Scripts, styles and
/// other tags are dropped; their text is kept.
pub fn html_to_md(html: &str) -> String {
    let mut out = String::new();
    let mut lists: Vec<(bool, usize)> = Vec::new();
    let mut href: Vec<String> = Vec::new();
    let mut skip = 0usize;
    let mut pre = false;
    let mut rest = html;
    let block = |out: &mut String| {
        let t = out.trim_end_matches([' ', '\t']).len();
        out.truncate(t);
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
    };
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            if skip == 0 {
                text_into(&mut out, rest, pre);
            }
            break;
        };
        if skip == 0 {
            text_into(&mut out, &rest[..lt], pre);
        }
        if rest[lt..].starts_with("<!--") {
            rest = rest[lt..].find("-->").map_or("", |e| &rest[lt + e + 3..]);
            continue;
        }
        let Some(gt) = rest[lt..].find('>') else {
            break;
        };
        let tag = &rest[lt + 1..lt + gt];
        rest = &rest[lt + gt + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let attr = |a: &str| -> Option<String> {
            let at = tag.to_ascii_lowercase().find(&format!("{a}="))? + a.len() + 1;
            let v = &tag[at..];
            let q = v.chars().next()?;
            let v = if q == '"' || q == '\'' {
                v[1..].split(q).next()?
            } else {
                v.split(char::is_whitespace).next()?
            };
            Some(decode_entities(v))
        };
        match (name.as_str(), closing) {
            ("script" | "style" | "head" | "title", false) => skip += 1,
            ("script" | "style" | "head" | "title", true) => skip = skip.saturating_sub(1),
            _ if skip > 0 => {}
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", false) => {
                block(&mut out);
                out.push_str(&"#".repeat((name.as_bytes()[1] - b'0') as usize));
                out.push(' ');
            }
            ("blockquote", false) => {
                block(&mut out);
                out.push_str("> ");
            }
            (
                "p" | "div" | "section" | "article" | "table" | "h1" | "h2" | "h3" | "h4" | "h5"
                | "h6" | "blockquote",
                _,
            ) => block(&mut out),
            ("br", _) => out.push('\n'),
            ("tr", true) => out.push('\n'),
            ("td" | "th", true) => out.push_str(" | "),
            ("hr", _) => {
                block(&mut out);
                out.push_str("---\n\n");
            }
            ("strong" | "b", _) => out.push_str("**"),
            ("em" | "i", _) => out.push('*'),
            ("del" | "s", _) => out.push_str("~~"),
            ("code", _) if !pre => out.push('`'),
            ("pre", false) => {
                block(&mut out);
                out.push_str("```\n");
                pre = true;
            }
            ("pre", true) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push_str("```\n\n");
                pre = false;
            }
            ("ul" | "ol", false) => {
                if lists.is_empty() {
                    block(&mut out);
                }
                lists.push((name == "ol", 0));
            }
            ("ul" | "ol", true) => {
                lists.pop();
                if lists.is_empty() {
                    block(&mut out);
                }
            }
            ("li", false) => {
                if !out.ends_with('\n') && !out.is_empty() {
                    out.push('\n');
                }
                let depth = lists.len().saturating_sub(1);
                out.push_str(&"  ".repeat(depth));
                match lists.last_mut() {
                    Some((true, n)) => {
                        *n += 1;
                        out.push_str(&format!("{n}. "));
                    }
                    _ => out.push_str("- "),
                }
            }
            ("a", false) => {
                href.push(attr("href").unwrap_or_default());
                out.push('[');
            }
            ("a", true) => {
                let h = href.pop().unwrap_or_default();
                out.push_str(&format!("]({})", h.replace(' ', "%20")));
            }
            ("img", _) => {
                let src = attr("src").unwrap_or_default();
                out.push_str(&format!(
                    "![{}]({})",
                    attr("alt").unwrap_or_default(),
                    src.replace(' ', "%20")
                ));
            }
            _ => {}
        }
    }
    let mut md: String = out
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    while md.contains("\n\n\n") {
        md = md.replace("\n\n\n", "\n\n");
    }
    format!("{}\n", md.trim())
}

fn text_into(out: &mut String, text: &str, pre: bool) {
    let t = decode_entities(text);
    if pre {
        out.push_str(&t);
        return;
    }
    let mut last_space = out.is_empty() || out.ends_with([' ', '\n']);
    for c in t.chars() {
        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
    }
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix("#x")
                .or_else(|| name.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match c {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

// -- Notion -----------------------------------------------------------------

#[derive(Debug, Default, PartialEq)]
pub struct NotionReport {
    pub notes: usize,
    pub files: usize,
    pub views: usize,
    /// Links to pages the export does not have: (note, target).
    pub missing: Vec<(String, String)>,
    /// Links to other files the export does not have: (note, target).
    pub broken: Vec<(String, String)>,
    /// Database rows that had no page, made from the CSV alone.
    pub rows_without_page: Vec<String>,
    /// Columns kept as text because their cells mixed kinds: (database, column).
    pub untyped: Vec<(String, String)>,
}

/// "Page 0123…cdef.md" → "Page.md": Notion's 32-hex ids leave the names.
fn clean_segment(seg: &str) -> String {
    let (stem, ext) = match seg.rfind('.') {
        Some(i) if i > 0 => (&seg[..i], &seg[i..]),
        _ => (seg, ""),
    };
    let bare = match stem.rsplit_once(' ') {
        Some((head, id)) if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => head,
        _ => stem,
    };
    format!("{bare}{ext}")
}

fn clean_path(rel: &str) -> String {
    rel.split('/')
        .map(clean_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

/// Imports a Notion "Markdown & CSV" export (unzipped) into `dest`: ids
/// leave file and folder names, links follow, each database's CSV gives its
/// pages their properties and becomes a table view. Missing pages, broken
/// links and columns that lost their kind are reported, not fatal.
pub fn import_notion(vault: &Vault, src: &Path, dest: &str) -> io::Result<NotionReport> {
    let dest = dest.trim_matches('/');
    let mut files = Vec::new();
    collect(src, "", &mut files)?;
    let in_export: std::collections::HashSet<String> = files.iter().cloned().collect();
    let target = |rel: &str| {
        let c = clean_path(rel);
        if dest.is_empty() {
            c
        } else {
            format!("{dest}/{c}")
        }
    };
    let mut report = NotionReport::default();
    // Database rows by their page's export path: properties from the CSV.
    let mut page_props: HashMap<String, Vec<(String, Value)>> = HashMap::new();
    for csv_rel in files.iter().filter(|f| f.ends_with(".csv")) {
        let db_dir = csv_rel.trim_end_matches(".csv").trim_end_matches("_all");
        let db_name = clean_segment(db_dir.rsplit('/').next().unwrap_or(db_dir));
        let rows = parse_csv(&fs::read_to_string(src.join(csv_rel))?);
        let Some((header, rows)) = rows.split_first() else {
            continue;
        };
        report.untyped.extend(
            untyped_columns(header, rows)
                .into_iter()
                .map(|c| (db_name.clone(), c)),
        );
        for row in rows {
            let title = row.first().map(|t| t.trim()).unwrap_or("");
            if title.is_empty() {
                continue;
            }
            let props = row_props(header, row);
            let page = files.iter().find(|f| {
                f.ends_with(".md")
                    && f.rsplit_once('/').map(|(d, _)| d) == Some(db_dir)
                    && clean_segment(f.rsplit('/').next().unwrap_or(f)).trim_end_matches(".md")
                        == title
            });
            match page {
                Some(p) => {
                    page_props.insert(p.clone(), props);
                }
                None => {
                    let folder = target(db_dir);
                    let rel = vault.unique_path(&folder, &crate::vault::sanitize_name(title));
                    vault
                        .save(&rel, &note_text(title, &props, ""), None)
                        .map_err(io::Error::other)?;
                    report.rows_without_page.push(rel);
                    report.notes += 1;
                }
            }
        }
        let columns: Vec<String> = header
            .iter()
            .skip(1)
            .map(|h| h.trim().to_owned())
            .filter(|h| md::is_key(h))
            .collect();
        let view = ViewDef {
            version: views::VERSION,
            name: db_name.clone(),
            layout: Layout::Table,
            folder: Some(target(db_dir)),
            columns,
            ..ViewDef::default()
        };
        views::save(vault, &format!("Notion - {db_name}"), &view)?;
        report.views += 1;
    }
    for rel in &files {
        let out = target(rel);
        if rel.ends_with(".csv") {
            continue;
        }
        if !rel.ends_with(".md") {
            let abs = vault.abs(&out)?;
            if let Some(dir) = abs.parent() {
                fs::create_dir_all(dir)?;
            }
            crate::vault::write_atomic(&abs, &fs::read(src.join(rel))?)?;
            report.files += 1;
            continue;
        }
        let text = fs::read_to_string(src.join(rel))?;
        let dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
        let mut body = rewrite_targets(&text, |t| {
            if t.contains("://") || t.starts_with('#') || t.starts_with("mailto:") {
                return None;
            }
            let decoded = md::percent_decode(t);
            let resolved = normalize(&if dir.is_empty() {
                decoded.clone()
            } else {
                format!("{dir}/{decoded}")
            });
            if resolved.as_ref().is_some_and(|r| in_export.contains(r)) {
                Some(clean_path(&decoded).replace(' ', "%20"))
            } else {
                let list = if decoded.ends_with(".md") {
                    &mut report.missing
                } else {
                    &mut report.broken
                };
                list.push((out.clone(), decoded));
                None
            }
        });
        if let Some(props) = page_props.get(rel) {
            body = with_properties(&body, props);
        }
        vault.save(&out, &body, None).map_err(io::Error::other)?;
        report.notes += 1;
    }
    Ok(report)
}

/// Puts `props` in frontmatter and drops Notion's "Key: value" lines under
/// the title, which say the same.
fn with_properties(text: &str, props: &[(String, Value)]) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    let title_at = lines.iter().position(|l| l.starts_with("# "));
    if let Some(t) = title_at {
        let mut i = t + 1;
        while i < lines.len() && lines[i].trim().is_empty() {
            i += 1;
        }
        let start = i;
        while i < lines.len()
            && lines[i]
                .split_once(": ")
                .is_some_and(|(k, _)| props.iter().any(|(p, _)| p == k.trim()))
        {
            i += 1;
        }
        lines.drain(start..i);
    }
    match title_at {
        Some(t) => note_text(
            lines[t].trim_start_matches("# "),
            props,
            &lines[t + 1..].join("\n"),
        ),
        None => {
            let head = note_text("", props, "");
            format!("{}{text}", head.trim_end_matches("# \n"))
        }
    }
}

/// Rewrites Markdown link targets `](target)` where `map` says so.
fn rewrite_targets(text: &str, mut map: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        out.push_str(&rest[..at + 2]);
        rest = &rest[at + 2..];
        let Some(end) = rest.find(')') else { break };
        let t = &rest[..end];
        out.push_str(&map(t).unwrap_or_else(|| t.to_owned()));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn collect(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if e.file_type()?.is_dir() {
            collect(&e.path(), &rel, out)?;
        } else {
            out.push(rel);
        }
    }
    Ok(())
}

// -- corvi:// links -----------------------------------------------------------

/// What a `corvi://` link asks for. Anyone can make one: writes are
/// confirmed by the person before they happen.
#[derive(Debug, Clone, PartialEq)]
pub enum DeepLink {
    /// `corvi://open?path=…` or `?title=…`.
    Open {
        path: Option<String>,
        title: Option<String>,
    },
    /// `corvi://search?q=…`.
    Search(String),
    /// `corvi://new?title=…&text=…&folder=…`.
    New {
        folder: String,
        title: String,
        text: String,
    },
    /// `corvi://append?path=…&text=…`.
    Append { path: String, text: String },
}

impl DeepLink {
    pub fn writes(&self) -> bool {
        matches!(self, DeepLink::New { .. } | DeepLink::Append { .. })
    }
}

/// A vault path from outside: relative, no `..`, no hidden folders.
fn safe_rel(p: &str) -> Result<String, String> {
    let p = p.trim().trim_start_matches('/');
    if p.is_empty()
        || p.split('/').any(|s| s == ".." || s.starts_with('.'))
        || p.contains('\\')
        || p.contains(':')
    {
        return Err(format!("đường dẫn không hợp lệ: {p}"));
    }
    Ok(p.to_owned())
}

pub fn parse_deep_link(url: &str) -> Result<DeepLink, String> {
    let rest = url
        .strip_prefix("corvi://")
        .ok_or("không phải liên kết corvi://")?;
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    let q: BTreeMap<String, String> = query
        .split('&')
        .filter_map(|kv| kv.split_once('=').or(Some((kv, ""))))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_owned(), md::percent_decode(&v.replace('+', " "))))
        .collect();
    let get = |k: &str| {
        q.get(k)
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    match action.trim_end_matches('/') {
        "open" => {
            let path = get("path").map(|p| safe_rel(&p)).transpose()?;
            let title = get("title");
            if path.is_none() && title.is_none() {
                return Err("thiếu path hoặc title".into());
            }
            Ok(DeepLink::Open { path, title })
        }
        "search" => Ok(DeepLink::Search(get("q").ok_or("thiếu q")?)),
        "new" => Ok(DeepLink::New {
            folder: get("folder")
                .map(|f| safe_rel(&f))
                .transpose()?
                .unwrap_or_default(),
            title: get("title").ok_or("thiếu title")?,
            text: q.get("text").cloned().unwrap_or_default(),
        }),
        "append" => {
            let path = safe_rel(&get("path").ok_or("thiếu path")?)?;
            if !path.ends_with(".md") {
                return Err("chỉ nối vào tệp .md".into());
            }
            Ok(DeepLink::Append {
                path,
                text: q.get("text").cloned().ok_or("thiếu text")?,
            })
        }
        other => Err(format!("không biết lệnh: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;

    fn vault(name: &str) -> Vault {
        let dir = std::env::temp_dir().join(format!(
            "corvi-conv-{name}-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        Vault::open(dir).unwrap()
    }

    #[test]
    fn csv_round_trip_and_import() {
        let rows = parse_csv("\u{feff}a,\"b, c\",\"say \"\"hi\"\"\"\r\n1,\"two\nlines\",3\r\n\r\n");
        assert_eq!(
            rows,
            [
                vec!["a", "b, c", "say \"hi\""],
                vec!["1", "two\nlines", "3"]
            ]
        );

        let v = vault("csv");
        let r = import_csv(
            &v,
            "Name,due,hours,done,note\nA,2027-01-02,2,Yes,x\nB,January 5, 2027,,No,\n",
            "Imp",
        )
        .unwrap();
        // "January 5, 2027" has a comma: unquoted, it splits; that row shifts.
        assert_eq!(r.created, ["Imp/A.md", "Imp/B.md"]);
        assert_eq!(
            v.read("Imp/A.md").unwrap().text,
            "---\ndue: 2027-01-02\nhours: 2\ndone: true\nnote: x\n---\n# A\n"
        );
        let r = import_csv(&v, "Name,due\nC,\"January 5, 2027\"\nD,soon\n", "Imp").unwrap();
        assert_eq!(
            v.read("Imp/C.md").unwrap().text,
            "---\ndue: 2027-01-05\n---\n# C\n"
        );
        assert_eq!(r.untyped, ["due"]);

        let mut idx = Index::open_in_memory().unwrap();
        idx.sync(&v, |_, _| {}).unwrap();
        let def = ViewDef {
            folder: Some("Imp".into()),
            columns: vec!["due".into()],
            ..ViewDef::default()
        };
        let recs = views::records(&idx, &def).unwrap();
        let csv = records_to_csv(&def.columns, &recs);
        assert!(csv.starts_with("title,due\r\nA,2027-01-02\r\n"));
        assert_eq!(parse_csv(&csv).len(), recs.len() + 1);
    }

    #[test]
    fn html_hides_spoilers_in_text_and_tables() {
        let html = note_to_html(
            "||**a** `b`|| x || y || z\n\n| a | b |\n|---|---|\n| \\|\\|c\\|\\| | d\\|e |\n",
            "x",
        );
        let hidden = |s: &str| format!("<span class=\"spoiler\" tabindex=\"0\">{s}</span>");
        for want in [
            format!(
                "<p>{} x || y || z</p>",
                hidden("<strong>a</strong> <code>b</code>")
            ),
            format!("<tr><td>{}</td><td>d|e</td></tr>", hidden("c")),
        ] {
            assert!(html.contains(&want), "missing {want} in\n{html}");
        }
    }

    #[test]
    fn markdown_to_html_and_back() {
        let src = "---\nstatus: doing\n---\n# Tiêu đề\n\nĐoạn **đậm** và *nghiêng* `a<b` [[Dự án|DA]] [web](https://x.y)\n\n- [x] xong\n- [ ] chưa\n\n1. một\n2. hai\n\n```\nlet x = 1 < 2;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let html = note_to_html(src, "x");
        for want in [
            "<title>Tiêu đề</title>",
            "<tr><th>status</th><td>doing</td></tr>",
            "<h1>Tiêu đề</h1>",
            "<strong>đậm</strong>",
            "<em>nghiêng</em>",
            "<code>a&lt;b</code>",
            "<a href=\"Dự án.html\">DA</a>",
            "<a href=\"https://x.y\">web</a>",
            "<li><input type=\"checkbox\" checked disabled> xong</li>",
            "<ol>\n<li>một</li>",
            "<pre><code>let x = 1 &lt; 2;</code></pre>",
            "<tr><th>a</th><th>b</th></tr>",
            "@media print",
        ] {
            assert!(html.contains(want), "missing {want} in\n{html}");
        }
        let md = html_to_md(
            "<html><head><title>t</title><style>p{}</style></head><body><h2>Hi &amp; bye</h2><p>One <b>two</b>\n  <a href=\"a b.html\">link</a><br>next</p><ul><li>x</li><li>y<ol><li>z</li></ol></li></ul><pre>a  &lt;b\n</pre><script>bad()</script></body></html>",
        );
        assert_eq!(
            md,
            "## Hi & bye\n\nOne **two** [link](a%20b.html)\nnext\n\n- x\n- y\n  1. z\n\n```\na  <b\n```\n"
        );
    }

    #[test]
    fn imports_a_notion_export() {
        let src = std::env::temp_dir().join(format!(
            "corvi-notion-{}-{}",
            std::process::id(),
            crate::vault::now_ms()
        ));
        let id = |c: char| c.to_string().repeat(32);
        let a = id('a');
        let b = id('b');
        let c = id('c');
        fs::create_dir_all(src.join(format!("Home {a}/Tasks {b}"))).unwrap();
        fs::write(
            src.join(format!("Home {a}.md")),
            format!("# Home\n\nSee [Tasks](Home%20{a}/Tasks%20{b}.csv), [Write](Home%20{a}/Tasks%20{b}/Write%20{c}.md), [gone](Gone%20{a}.md), ![p](Home%20{a}/pic.png), [web](https://notion.so)\n"),
        )
        .unwrap();
        fs::write(src.join(format!("Home {a}/pic.png")), [0u8, 1, 2]).unwrap();
        fs::write(
            src.join(format!("Home {a}/Tasks {b}.csv")),
            "\u{feff}Name,Status,Due,Mixed\nWrite,Done,\"January 5, 2024\",3\nOrphan,Todo,,soon\n",
        )
        .unwrap();
        fs::write(
            src.join(format!("Home {a}/Tasks {b}/Write {c}.md")),
            "# Write\n\nStatus: Done\nDue: January 5, 2024\nMixed: 3\n\nBody [home](../../Home%20aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.md)\n",
        )
        .unwrap();
        let v = vault("notion");
        let r = import_notion(&v, &src, "Notion").unwrap();
        assert_eq!(r.notes, 3);
        assert_eq!((r.files, r.views), (1, 1));
        assert_eq!(
            r.missing,
            [("Notion/Home.md".into(), format!("Gone {a}.md"))]
        );
        assert!(r.broken.is_empty());
        assert_eq!(r.rows_without_page, ["Notion/Home/Tasks/Orphan.md"]);
        assert_eq!(r.untyped, [("Tasks".into(), "Mixed".into())]);
        let home = v.read("Notion/Home.md").unwrap().text;
        assert!(home.contains("[Write](Home/Tasks/Write.md)"), "{home}");
        assert!(home.contains("![p](Home/pic.png)"));
        assert!(home.contains(&format!("[gone](Gone%20{a}.md)")));
        assert_eq!(
            v.read("Notion/Home/Tasks/Write.md").unwrap().text,
            "---\nStatus: Done\nDue: 2024-01-05\nMixed: 3\n---\n# Write\n\nBody [home](../../Home.md)\n"
        );
        assert_eq!(
            fs::read(v.abs("Notion/Home/pic.png").unwrap()).unwrap(),
            [0, 1, 2]
        );
        let views = views::load(&v);
        let def = views[0].1.clone().unwrap();
        assert_eq!(
            (def.folder.as_deref(), def.columns.len()),
            (Some("Notion/Home/Tasks"), 3)
        );
    }

    #[test]
    fn deep_links_are_checked() {
        assert_eq!(
            parse_deep_link("corvi://open?path=Projects/K%E1%BA%BF.md").unwrap(),
            DeepLink::Open {
                path: Some("Projects/Kế.md".into()),
                title: None
            }
        );
        assert_eq!(
            parse_deep_link("corvi://search?q=a+b").unwrap(),
            DeepLink::Search("a b".into())
        );
        let n = parse_deep_link("corvi://new?title=Hi&text=line%0Atwo&folder=Inbox").unwrap();
        assert_eq!(
            n,
            DeepLink::New {
                folder: "Inbox".into(),
                title: "Hi".into(),
                text: "line\ntwo".into()
            }
        );
        assert!(n.writes());
        for bad in [
            "corvi://open?path=../etc/passwd",
            "corvi://open?path=.notes/views/x.json",
            "corvi://append?path=a.txt&text=x",
            "corvi://append?path=a.md",
            "corvi://delete?path=a.md",
            "https://x",
            "corvi://open",
        ] {
            assert!(parse_deep_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_page_shows_pictures_and_videos() {
        let html = note_to_html("![a](<../attachments/x (1).png>)\n\n![[c.mp4|300]]\n", "T");
        assert!(html.contains("<img src=\"../attachments/x (1).png\" alt=\"a\">"));
        assert!(html.contains("<video controls src=\"c.mp4\" aria-label=\"\" width=\"300\">"));
    }
}
