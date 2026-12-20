# Corvi app

The NSH app (Rust mode): `nsh.json` names the root, `App` in `src/lib.rs`.

| File | What |
|---|---|
| `src/store.rs` | All state, and the only code that talks to `corvi-core` (on blocking threads) |
| `src/commands.rs` | Every command once: menu bar, palette and shortcuts run them by id |
| `src/shell.rs` | Wide (sidebar · note · inspector) and narrow (one page) layouts, notices |
| `src/editor_pane.rs` | Tabs, note bar, find/replace, WYSIWYG and source editors, reader, status line, inspector |
| `src/rich.rs` | Markdown ↔ the WYSIWYG editor's document (frontmatter kept aside, wikilinks as `wiki:` links) |
| `src/pages.rs` | Welcome, search, tasks, broken links |
| `src/views_ui.rs` | Saved views: table, list, gallery, Kanban, calendar |
| `src/overlays.rs` | Switcher, palette, capture, history (diff), trash, rename, templates, settings |
| `src/ui/` | The styled controls every screen is built from |
| `DESIGN.md` | Tokens, targets and the motion inventory |

```bash
cargo test
```

```bash
nsh run
```
