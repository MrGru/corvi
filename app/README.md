# Corvi app

The NSH app (Rust mode): `nsh.json` names the root, `App` in `src/lib.rs`.

| File | What |
|---|---|
| `src/store.rs` | All state, and the only code that talks to `corvi-core` (on blocking threads) |
| `src/commands.rs` | Every command once: menu bar, palette and shortcuts run them by id |
| `src/shell.rs` | Wide (sidebar · note · inspector) and narrow (one page) layouts, notices |
| `src/editor_pane.rs` | Tab bar, note header and its More menu, find/replace, WYSIWYG and source editors, reader, status line, inspector |
| `src/rich.rs` | Markdown ↔ the WYSIWYG editor's document (frontmatter kept aside, wikilinks as `wiki:` links) |
| `src/pages.rs` | Welcome, tasks, properties, broken links |
| `src/views_ui.rs` | Saved views: table, list, gallery, Kanban, calendar |
| `src/overlays.rs` | Search, switcher, palette, new folder, move, history (diff), trash, rename, templates, settings |
| `src/ui/` | The styled controls every screen is built from, and the color themes (`themes.json`) |
| `src/updates.rs` | Looks for a newer Corvi, downloads it, restarts into it |
| `src/lang/` | The interface's languages: Vietnamese in the source, English in `en.json` |
| `DESIGN.md` | Tokens, targets and the motion inventory |

```bash
cargo test
```

```bash
nsh run
```
