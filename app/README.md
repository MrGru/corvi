# Corvi app

The NSH app (Rust mode): `nsh.json` names the root, `App` in `src/lib.rs`.

| File | What |
|---|---|
| `src/store.rs` | All state, and the only code that talks to `corvi-core` (on blocking threads) |
| `src/commands.rs` | Every command once: menu bar, palette and shortcuts run them by id |
| `src/shell.rs` | Wide (sidebar · note · inspector) and narrow (one page) layouts, notices |
| `src/editor_pane.rs` | Tab bar, note header and its More menu, find/replace, WYSIWYG and source editors, reader, status line, inspector |
| `src/media.rs` | Images and videos in a note, for the editor and the reader |
| `src/rich.rs` | Markdown ↔ the WYSIWYG editor's document (frontmatter kept aside, wikilinks as `wiki:` links) |
| `src/panes.rs` | Panes of a window, windows of a note's own, tabs dragged between them |
| `src/layout.rs` | How a window is split into panes: the tree, and where each pane is |
| `src/tables.rs` | Tables of the WYSIWYG document: colors and headers (kept in a `<!-- corvi:table … -->` comment after the table), and what their menus do |
| `src/table_ui.rs` | A table's add bars, row / column menu and toolbar; the same table for the reader |
| `src/pages.rs` | Welcome, tasks, properties, broken links |
| `src/views_ui.rs` | Saved views: table, list, gallery, Kanban, calendar |
| `src/overlays.rs` | Search, switcher, palette, new folder, move, history (diff), trash, rename, templates |
| `src/settings.rs` | The settings: sidebar of sections, one page each |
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
