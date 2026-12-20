# Corvi — design notes

## Thesis

A quiet writing surface over plain Markdown files. The note is the page; everything
around it (sidebar, inspector, status) is secondary, muted, and can be hidden.
Lavender/periwinkle accents come from the raven icon; ink-dark text in light mode,
soft lavender-on-night in dark mode.

## Targets

| Family | Layout | Input |
|---|---|---|
| Desktop (macOS reference, Windows, Linux) | Sidebar 264 pt · note · inspector 280 pt (≥ 980 pt wide) | Pointer, full keyboard, menu bar with the same commands |
| Mobile (iOS, Android), compact width < 600 pt | One page at a time: list → note, “‹ Danh sách” back, palette button | Touch, 44 pt rows; double tap follows a `[[link]]` |

## Tokens

- Colors: `theme.json` only (light/dark). App roles beyond the base set:
  `success` (saved), `warning` (unsaved, favourite star), `mark` / `mark-foreground`
  (search hits). No raw colors in feature code.
- Radius `0.5rem`; popups `rounded_lg`; rows use the theme radius.
- Type: 15 pt note text (user setting 11–28), line height 1.6×; UI text `text_sm`;
  section headers `text_xs` semibold, muted.
- Reading width: 46 em of the note font unless “Toàn khung” is chosen.
- Motion (`ui::motion`): `INSTANT` 120 ms (hover, press), `FAST` 180 ms (popups, state
  dots), `BASE` 240 ms (notices); press scale 0.97, icon press 0.95. Ease-out in.
  With reduced motion: fades only, no scale or travel.

## The `ui` layer (`src/ui/mod.rs`)

`btn` (Primary, Secondary, Ghost, Outline × Sm, Md), `icon_btn`, `check`, `field`,
`text_area`, `row`, `row_label`, `muted`, `section`, `title`, `badge`, `kbd`,
`popup_surface`, `empty`, `banner`, `marked`. Features never style `nsh_base`
controls directly; palettes and menus get their classes from one place
(`overlays.rs` `ITEM_CLASS`, `views_ui.rs` `item`).

## Motion inventory

| Screen | State change | Tool | Tokens |
|---|---|---|---|
| All buttons | hover wash in / out | style transition (`transition_all`) | `INSTANT`, ease-out |
| All buttons | press | `active` scale + opacity | `PRESS_SCALE` / `ICON_PRESS_SCALE`; opacity only with reduced motion |
| Sidebar, lists | row hover / selected fill | `transition_colors` | `INSTANT` |
| Overlays (switcher, palette, capture, history, trash, rename, templates, settings) | open | `bind_motion` entering: opacity 0→1, scale 0.97→1 | `FAST`, ease-out; fade preset with reduced motion |
| Overlays | close | removed with the dialog layer (native dismissal) | — |
| Notice bar | appears | `bind_motion` entering: opacity, translate Y 12→0 | `BASE`; fade with reduced motion |
| Notice bar | leaves | timeout removes it (4 s, 8 s for errors) | — |
| Status line | save dot Saved ↔ Unsaved ↔ Error | `transition_colors` on the dot | `FAST` |
| Note pane | note switch / reading ↔ editing | instant swap: the text is the content, a fade would delay reading | — |
| Note pane | WYSIWYG ↔ Markdown source (⌘⇧M, or find) | instant swap, same reason | — |
| Tab bar | pin / unpin (📌 ↔ ✕, tab moves to the pinned group at the front) | glyph swap + keyed re-order, instant: the tab's place is the feedback | — |
| Tab bar | close refused on a pinned tab | notice bar (above) | as notice bar |
| Note pane | file dropped / pasted into a note | link inserted at the caret (notice only on failure); no drop-zone animation | — |
| Kanban / calendar | card moves after “Chuyển sang…” / “Dời…” | list re-keys; the card appears in its new column | instant (keyed `each`) |

Verified in the running app: not yet — headless tests cover behaviour only (see README,
“Kiểm chứng”).

## Accessibility

Every icon button has a spoken name (`accessibility_label`), toggles report `selected`,
section titles are headers, the notice bar and save state are polite live regions,
and every action is reachable from the menu bar / command palette with a shortcut.
Drag-and-drop is never the only way: Kanban and calendar moves are menu items.
