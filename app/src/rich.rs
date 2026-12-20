//! The WYSIWYG note: the file's Markdown read into a rich editor's document
//! and written back. The frontmatter never enters the document; wikilinks
//! travel as `wiki:` links (`md::to_rich` / `md::from_rich`).

use std::sync::{Arc, OnceLock};

use nsh_base::rich_editor::{
    extensions::{
        ExtensionManager, kit,
        link::{LinkOptions, link},
        markdown::markdown,
    },
    formats::{DocFormat, MarkdownFormat},
    model::{Node, Schema, Slice},
    state::{EditorState, EditorStateConfig, TextSelection},
    view::{EditorSession, NodeViews},
};
use serde_json::json;

use corvi_core::md;

/// The starter kit without what Markdown cannot store (underline, colors,
/// alignment, sub/superscript) or would rewrite as typed (smart quotes),
/// plus tables.
fn manager() -> &'static ExtensionManager {
    static M: OnceLock<ExtensionManager> = OnceLock::new();
    M.get_or_init(|| {
        let starter = kit::starter_kit().configure(json!({
            "underline": false, "highlight": false, "subscript": false, "superscript": false,
            "textStyle": false, "textAlign": false, "typography": false,
        }));
        ExtensionManager::with_core(vec![starter, kit::table_kit()]).expect("the kits resolve")
    })
}

fn schema() -> &'static Schema {
    manager().schema()
}

fn parse(body: &str) -> Node {
    let src = md::to_rich(body);
    MarkdownFormat::default()
        .parse(schema(), &src)
        .unwrap_or_else(|e| {
            log::warn!("Markdown not read: {e}");
            MarkdownFormat::default()
                .parse(schema(), "")
                .expect("an empty document")
        })
}

/// An editor over the body of `text`. `open` gets a link's target when one
/// is pressed with Mod held (or read-only).
pub fn session(text: &str, open: impl Fn(String) + Send + Sync + 'static) -> EditorSession {
    let mut links = LinkOptions::default();
    links.is_allowed_uri = Some(Arc::new(|_| true));
    links.open = Some(Arc::new(move |p| {
        open(p.href.clone());
        true
    }));
    let mut plugins = markdown(Default::default());
    plugins.extend(manager().plugins());
    plugins.extend(link(links));
    let config = EditorStateConfig::new(schema().clone())
        .doc(parse(md::split_frontmatter(text).1))
        .plugins(plugins);
    EditorSession::new(
        EditorState::create(config).expect("valid plugins and document"),
        NodeViews::new(),
    )
}

/// The document as the note's Markdown body, ending in one newline (the
/// editor keeps an empty paragraph last to type into).
pub fn body(session: &EditorSession) -> String {
    let md = md::from_rich(
        &MarkdownFormat::default()
            .serialize(session.state().doc())
            .unwrap_or_default(),
    );
    let md = md.trim_end();
    if md.is_empty() {
        String::new()
    } else {
        format!("{md}\n")
    }
}

/// Replaces the document with `body`, as one change undo takes back.
pub fn set_body(session: &EditorSession, body: &str) {
    let state = session.state();
    let mut tr = state.tr();
    if tr
        .replace_with(
            0,
            state.doc().content().size(),
            parse(body).content().clone(),
        )
        .is_ok()
    {
        let _ = session.dispatch(tr);
    }
}

/// Inserts Markdown at the selection (a template, links to attachments).
pub fn insert(session: &EditorSession, markdown: &str) {
    let state = session.state();
    let Ok(content) = MarkdownFormat::default().parse_fragment(schema(), &md::to_rich(markdown))
    else {
        return;
    };
    let mut tr = state.tr();
    tr.replace_selection(Slice::new(content, 0, 0))
        .scroll_into_view();
    let _ = session.dispatch(tr);
    session.focus();
}

/// Puts the caret in the `nth` heading (from 0) and scrolls to it.
pub fn go_to_heading(session: &EditorSession, nth: usize) {
    let state = session.state();
    let doc = state.doc();
    let mut seen = 0;
    let mut at = None;
    doc.descendants(&mut |n, pos, _, _| {
        if at.is_some() {
            return false;
        }
        if n.ty().name() == "heading" {
            if seen == nth {
                at = Some(pos + 1);
            }
            seen += 1;
            return false;
        }
        true
    });
    let Some(at) = at else { return };
    let mut tr = state.tr();
    tr.set_selection(TextSelection::create(doc, at, None))
        .scroll_into_view();
    let _ = session.dispatch(tr);
    session.focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a note looks like after a trip through the editor: the syntax
    /// Corvi relies on (frontmatter aside) comes back as it was.
    #[test]
    fn a_note_survives_the_editor() {
        let body = "# Đo bộ nhập liệu\n\n- [ ] Thử gõ #telex 📅 2027-01-10\n- [x] Xong\n\nXem [[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]], ![[ảnh.png]]\ndòng hai snake_case\n\n#tag ở đầu\n\n```rust\nlet x = [[1]];\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n";
        let s = session(&format!("---\nstatus: doing\n---\n{body}"), |_| {});
        let out = body_of(&s);
        assert!(
            out.contains("[[Kịch bản benchmark]] và [[Dự án#Mục tiêu|đây]], ![[ảnh.png]]"),
            "{out}"
        );
        assert!(out.contains("snake_case\n\n#tag ở đầu"), "{out}");
        assert!(
            out.contains("- [ ] Thử gõ #telex 📅 2027-01-10\n- [x] Xong"),
            "{out}"
        );
        assert!(out.contains("let x = [[1]];"), "{out}");
        assert!(out.contains("| a | b |"), "a table stays a table: {out}");
        assert!(!out.contains("status"), "the frontmatter stays out: {out}");

        set_body(&s, "- [x] một\n");
        assert_eq!(body_of(&s), "- [x] một\n");
        insert(&s, "Xem [[A]]");
        assert!(body_of(&s).contains("[[A]]"));
    }

    fn body_of(s: &EditorSession) -> String {
        body(s)
    }
}
