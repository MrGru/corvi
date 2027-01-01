# Corvi — design notes

## Thesis

A quiet writing surface over plain Markdown files. The note is the page; everything
around it (sidebar, inspector, status) is secondary, muted, and can be hidden.
Lavender/periwinkle accents come from the raven icon; ink-dark text in light mode,
soft lavender-on-night in dark mode.

## Targets

| Family | Layout | Input |
|---|---|---|
| Desktop (macOS reference, Windows, Linux) | Sidebar 240 pt · tab bar over each pane (at least 240 × 160 pt), split to the right or down · details 272 pt (closed until asked for, ≥ 980 pt wide). The tab bar and the heads of the sidebar, every pane and the details are the title bar (`ui::top_bar`, 40 pt) | Pointer, full keyboard, menu bar with the same commands |
| Mobile (iOS, Android), compact width < 600 pt | One page at a time: list → note, “‹ Danh sách” back, palette button | Touch, 44 pt rows; double tap follows a `[[link]]` |

## Tokens

- Colors: `theme.json` only (light/dark), warm neutrals with one violet
  primary; `scrim` is the dimming under every dialog (`ui::scrim`).
  App roles beyond the base set: `success` (saved), `pending` (the unsaved dot), `warning` (favourite star),
  `mark` / `mark-foreground` (search hits), `*-surface` / `*-foreground` pairs for status
  pills (`ui::status_pill`: kanban columns), `ink-*` / `tint-*` for the nine text and
  background colors of table cells (`ui::paint`). Selected navigation uses `sidebar-accent`. No raw colors in feature code.
- Themes: `themes.json` lists the color themes (Corvi, Giấy, Bắc cực, Rừng, Hoa hồng), each
  only what it changes of `theme.json`, light and dark. `ui::themes` merges them; a test
  holds text to 4.5 : 1 in every one.
- Settings (`settings.rs`): 720 × 460, a 176 pt sidebar (Chung, Giao diện, Soạn thảo) and one
  section beside it; compact, tabs over it. Rows of name, a muted line and the control at the end,
  a hairline between them. Every change is in use and kept at once: no save button, no notice.
  Themes are shown as the app in miniature, in their own colors and the appearance in use.
- Languages: Vietnamese is the source text, `src/lang/en.json` the English. Every text shown
  goes through `tr("…")` or `tf!("… {n} …", n = …)`; a test fails for one without English.
- Radius `0.375rem` (6); popups `rounded_lg`; rows use the theme radius.
- Icons: `ui::Icon` / `ui::icon` — 18 pt outline SVGs in `assets/icons/`, stroke 1.65,
  `currentColor`, so they take the text color of their control. No emoji as control icons.
- App icon: `icon.png` fills its canvas to the edges (Windows, Linux, the logo in the app);
  `icon-macos.png` is the same art in Apple's shape (824 of 1024, continuous 185.4 corners). macOS 26
  and later put any other outline on a gray plate.
- Type: 16 pt note text (user setting 11–28), line height 1.6×; UI text `text_sm`;
  section headers `text_xs` medium, muted.
- Tree: 26 pt rows, 12 pt indent per level, one 16 pt slot for the chevron or the file icon.
- Reading width: the whole pane, or 46 em of the note font in its middle (“Vừa đọc”). Either
  way the editor fills the pane, with its scroll bar at the pane's edge (`side_room`).
- Line numbers (“Số dòng”, shown unless hidden): 0.75× the note text, muted, right-aligned in the
  room left of the text, before the block grip. The Markdown source counts the file's lines, the
  visual editor the lines as they read (`rich::lines`); a line a fold hides keeps its number.
- Motion (`ui::motion`): `INSTANT` 120 ms (hover, press), `FAST` 180 ms (popups, state
  dots), `BASE` 240 ms (notices); press scale 0.97, icon press 0.95. Ease-out in.
  With reduced motion: fades only, no scale or travel.

## The `ui` layer (`src/ui/mod.rs`)

`btn` / `btn_icon` (Primary, Secondary, Ghost, Outline × Sm, Md), `icon_btn` (icon or
text glyph, with tooltip), `tab`, `nav_row`, `inline_field`, `tip`, `check`, `field`,
`cell_field`, `row`, `row_label`, `muted`, `section`, `title`, `badge`, `kbd`,
`dot`, `add_bar`, `veil`, `popup_surface`, `top_bar`, `scrim`, `empty`, `banner`, `marked`; for settings
(`ui/form.rs`) `settings_list`, `setting`, `toggle`, `segmented`, `stepper`, `theme_picker`. Features never style `nsh_base`
controls directly; palettes and menus get their classes from one place
(`overlays.rs` `ITEM_CLASS`, `views_ui.rs` `item`).

## Motion inventory

| Screen | State change | Tool | Tokens |
|---|---|---|---|
| All buttons | hover wash in / out | style transition (`transition_all`) | `INSTANT`, ease-out |
| All buttons | press | `active` scale + opacity | `PRESS_SCALE` / `ICON_PRESS_SCALE`; opacity only with reduced motion |
| Sidebar, lists | row hover / selected fill | `transition_colors` | `INSTANT` |
| Sidebar | nav row selected (icon tints, label semibold); one active item at a time | `transition_colors` | `INSTANT` |
| Sidebar | folder expand / collapse (chevron ↔ down) | glyph swap, rows inserted | instant |
| Sidebar | folder `+` appears on row hover or keyboard focus | `group_hover` / `focus_within` opacity | `INSTANT` |
| Sidebar | a folder or a collection renamed (its row's menu → dialog) or moved to the trash | row re-keyed or removed; open tabs follow or close; notice | instant |
| Note header | More menu: mode, details, settings, find, file actions | `nsh_base::menu` popup; a tick marks what is on | platform |
| Collection | view tab selected | 2 pt primary underline, `transition_colors` | `INSTANT` |
| All icon buttons | tooltip | native hover card delay | — |
| Inspector outline | row tools (fold, extract, star) fade in on row hover or keyboard focus; stay shown when folded or starred | `group_hover` / `focus_within` opacity, `transition_opacity` | `INSTANT` |
| Kanban | status columns as tinted pills (Cần làm / Đang làm / Xong); the file keeps the raw value | static | — |
| Settings | section chosen (sidebar; tabs over the page when compact) | row fill `transition_colors`; the page swaps at once, from its top | `INSTANT` / instant |
| Settings | language chosen (menu) | every window's content is made again in it; note, caret and dialog stay | instant |
| Settings | light / dark / system chosen | one fill slides to the choice (`follow_transition`), the app changes at once | `FAST`, ease-in-out; jumps with reduced motion |
| Settings | color theme chosen | tokens swap everywhere at once; primary frame and tick on its miniature (`transition_colors`), press scale | `INSTANT`, `PRESS_SCALE`; no scale with reduced motion |
| Settings | a switch flips | the thumb travels, the track takes `primary`; a wash on the track while its row is hovered | `FAST`, ease-out; the thumb jumps with reduced motion |
| Settings | text size stepped | the number swaps (tabular figures) and the note behind follows | instant |
| Every dialog | open: the scrim covers the whole window from its first frame | `ModalAnimation::Fade` (never `Slide`, which carried the backdrop up with it) | platform fade |
| Overlays (search, switcher, palette, new folder, move, history, trash, rename, templates, settings) | open: the panel | `bind_motion` entering: opacity 0→1, scale 0.97→1 | `FAST`, ease-out; fade preset with reduced motion |
| Overlays | close | removed with the dialog layer (native dismissal) | — |
| Notice bar | appears | `bind_motion` entering: opacity, translate Y 12→0 | `BASE`; fade with reduced motion |
| Notice bar | leaves | timeout removes it (4 s, 8 s for errors) | — |
| Status line | Saved (green) ↔ Unsaved / Saving (yellow) ↔ Error, Conflict (red) | `ui::dot` colour swap, no pulse; the words are its tooltip and spoken name, polite live region | instant |
| Status line | word count changes | digits swap in a fixed width (tabular figures, right-aligned): nothing beside it moves | instant |
| Sidebar footer | vault selector (icon, folder name, chevron) opens its menu | `nsh_base::menu` popup; row hover wash | platform / `INSTANT` |
| Sidebar footer | update button, hidden until `Store::updates` found a version; a press downloads it, then its icon is a restart arrow and a press restarts into it | inserted left of Settings, in `primary`; the selector gives the room; the icon swaps | instant |
| Sidebar footer | update downloading | its percent on a line above the footer (tabular figures), the button disabled meanwhile | instant |
| Sidebar footer | indexing progress | its own line above the footer, which stays put | instant |
| Note pane | note switch / reading ↔ editing | instant swap: the text is the content, a fade would delay reading | — |
| Note pane | line numbers shown / hidden (Settings), a line added or removed | keyed rows in the layer that scrolls with the text; the text moves over to make room | instant |
| Note pane | WYSIWYG ↔ Markdown source (⌘⇧M, or find) | instant swap, same reason | — |
| Tab bar | pin / unpin (pin ↔ close, tab moves to the pinned group at the front) | glyph swap + keyed re-order, instant: the tab's place is the feedback | — |
| Tab bar | a note only looked at (one press in the sidebar, a link) has its title in italics and gives its tab to the next note; double press, typing, dragging or pinning keeps it | title italic ↔ upright, same box | instant |
| Tab bar | a tab comes or goes | every tab is `TAB_WIDTH` (176 pt), so `+`, right after the last, moves only then, never with a title; `TAB_BAR_END` (40 pt) stays free after it | instant |
| Tab bar | the strip gets wider or loses a tab while scrolled to its end | it scrolls back with its end: no gap before `+` | instant |
| Tab bar | tab dragged among its own | `bind_translate_x` follows the pointer 1:1, lifted fill + `shadow_md`; on drop the tabs re-order | direct manipulation |
| Tab bar, panes | tab dragged away from its own: a pill with its title follows the pointer in whichever window it is over; the tab it came from fades to 40 % | position bound to the pointer | direct manipulation |
| Panes | dragged tab over the edge / middle of a pane → the half or the whole it would take; over a row of tabs → a 2 pt line where it goes; outside every window → “Thả để mở trong cửa sổ riêng” | `ring` frame and wash, `bind_motion` entering (`popup_enter`), then it jumps with the pointer | `FAST`, ease-out; fade with reduced motion |
| Panes | dragged tab let go, or Escape | pill and marks removed; the tab is where it was dropped, or back | instant |
| Tab bar | tab hover / selected: full-height, square, a hairline between tabs; the open one takes the page's background and covers the bar's bottom line. Only colors change, never the box | `transition_colors` | `INSTANT` |
| Tab bar | another note opens, its tab moves, the strip narrows | strip scrolls just enough to show the tab; one in sight does not move | instant |
| Tab bar | tabs hide past an edge (no scrollbar) | that edge fades over `TAB_FADE` (44 pt), `mask_linear` | instant |
| Tab bar | title follows the first line typed | text swap | instant |
| Tab bar | close refused on a pinned tab | notice bar (above) | as notice bar |
| Note pane | file dropped / pasted into a note | link inserted at the caret (notice only on failure); no drop-zone animation | — |
| Note pane | image or video in the text (`media.rs`): at its own size, never wider than the text or taller than 560 pt unless `\|300` asks | `muted` box until it loads, then `fade_duration`; the box takes its shape at once | 150 ms fade / instant |
| Note pane | image pressed in the editor, or an image or video reached with ← → (selected; Backspace takes it out) | `primary` frame | instant |
| Note pane | video played, sought, muted | the system's own controls; never plays by itself | platform |
| Note pane | image or video missing, or in a format the system cannot show | a line with its name instead, with “Mở bằng app khác” when the file is there | instant |
| Kanban / calendar | card moves after “Chuyển sang…” / “Dời…” | list re-keys; the card appears in its new column | instant (keyed `each`) |
| Inspector | property edited / added / removed | row re-keyed by its value; instant, the field is the feedback | — |
| Inspector | invalid value | field returns to the file's value + notice bar | as notice bar |
| Table | cell hover / focus | `cell_field`: border fades in (`transition_colors`), ring on focus | `INSTANT` |
| Table | cell written | the cell keeps the typed value; totals row recomputes | instant |
| View toolbar | filter / sort chip added, removed, sort direction flipped | keyed chips re-render; the chip (↑/↓ glyph) is the feedback | instant |
| View toolbar, header, kanban, tasks | menu opens (op, column, limit, cover, snooze) | `nsh_base::menu` popup, native presentation | platform |
| Table | rows selected → bulk bar | bar inserted above the header; checks flip | instant |
| Kanban | card drag | `pan_values` + `bind_translate_x/_y` follow the pointer 1:1; lifted card gets `shadow_lg`, opacity 0.92, `z_index` 10 | direct manipulation, no easing |
| Kanban | card dropped | translate reset to 0, card re-keys into the column it was dropped on (one field written); cancelled drag snaps back | instant |
| Kanban | column goes over its limit | border muted → destructive, `n/limit` badge, “Quá giới hạn” text | `transition_colors`, `FAST` |
| Calendar | Month ↔ Week ↔ Day, ‹ › | grid swaps; the range title is the feedback | instant |
| Calendar | card dragged to another day | as Kanban card drag; day found from the grid measured by `on_layout` | direct manipulation |
| Inspector | local graph depth 1 ↔ 2 | canvas redrawn, name buttons re-positioned | instant |
| Properties page | rename preview → confirm → undo banner | inline field, preview text, banner inserted | instant; banner as notice |
| `corvi://` link that writes | confirm dialog opens | as Overlays | `FAST` |
| Note pane | `/` typed → block menu by the caret (above it when there is no room below); ↑↓ move the choice and keep it in view | `bind_motion` entering (`ui::motion::popup_enter`), selected row `transition_colors` | `FAST` / `INSTANT`; fade with reduced motion |
| Note pane | block chosen / Escape | menu removed; the block's new look is the feedback | instant |
| Note pane | caret in a table, or its right / bottom edge hovered → `ui::add_bar` | bar fades in and out; `accent` wash on hover | `INSTANT` |
| Note pane | caret or selection moves between table cells → `primary` frame | the frame moves at once: it follows the caret | instant |
| Note pane | table grip pressed → the row's or column's menu | grip turns `primary`; menu grows from it (`popup`), colors and Align open as submenus | the menu's own |
| Note pane | text selected, or cells of a table → `format_bar` over it once the selection rests 180 ms (under it on touch, where the system's menu is above); hidden under a dialog | enters with `popup_enter`, leaves instantly | `FAST` |
| Note pane | format bar: block name pressed → what it turns into; link → its field; a mark on | menu grows from it (`popup`); field in a popup; glyph turns `primary` | the menu's own / `INSTANT` |
| Note pane | pointer over a code block → its language (menu to change it) and copy at the corner | opacity 0 → 1 with `group_hover`; also shown by keyboard focus, while the menu is open, and always on touch | `INSTANT` |
| Note pane | spoiler `\|\|text\|\|` (format bar, ⌘⇧P, or typed) pressed open; pressed again, hidden; also shown while the caret is in it. The reader draws its paragraph with the editor, so it does the same | `ui::veil`, an `accent` pill per line with a blurred smudge per word, laid over transparent text (nothing reflows): opacity 1 ↔ 0, the text staying until it is covered; `input` wash on hover and press | `BASE` / `INSTANT`; instant with reduced motion |
| Note pane | callout `> [!kind]`, `==highlight==`, footnote `[^1]` | styled by node / mark classes as typed; footnote press scrolls to its note and back | instant (scroll is the feedback) |
| Note pane | `[[note#heading]]`, `[[note#^id]]` followed; bookmark `note#heading` opened | note opens, then caret + scroll to the heading or block (120 ms after it shows) | the scroll is the feedback |
| Reading mode | `![[note#section]]`, `![[view:Name]]`, `![[query:…]]` | quoted block filled in when read off the UI thread (text first, embeds a moment later) | instant swap |
| Note header | lock ↔ unlock (`locked: true`) | lock icon before the path; the reader replaces the editor | instant |
| Note toolbar, outline | favorite / heading bookmark ☆ ↔ ★ | `ui::star` glyph swap, warning colour; press scale | `ICON_PRESS_SCALE` |
| Sidebar | bookmark added / removed (★ note, § heading, ⌕ query) | keyed row inserted / removed | instant |
| Search popup | results follow the typing after 120 ms; star saves the query | rows re-keyed; `ui::star` glyph swap | instant |
| Inspector | unlinked mention → Liên kết | row leaves when the line becomes a link; backlinks gain it | instant |
| View toolbar | + Hoặc → filter in a new OR group | chip shows “hoặc ·”; keyed chips | instant |
| Table | title column pinned (TÊN 📌) and scrolled sideways | pinned cells follow the scroll with `translate_x` = scroll offset, on a background fill over the rest | direct manipulation |
| Overlays (split section, merge, shortcuts) | open / close | as Overlays | `FAST` |
| Shortcuts dialog | key taken by another command | red banner under the field; nothing saved | instant |
| Outline | section fold ▸ ↔ ▾ | `ui::fold` glyph swap; the folded heading gets a dashed underline and the blocks after it are hidden (decorations) | instant: the hidden text is the feedback |
| Note pane | ⠿ block grip follows the caret's block; drag moves the block | grip repositioned per transaction; the editor's own drag preview follows the pointer | direct manipulation |
| Note pane | block moved with ⌥⇧↑/↓ | blocks swap in one step (one undo) | instant |
| Sidebar, backlinks | pointer rests on a note → preview card | `nsh_base::tooltip`: opens after 600 ms, closes on leaving, a press or a right click (which opens the row's menu at once) | platform; keyboard users get the same text by opening the note |
| Panes | pane opens / closes, all evened out | neighbors slide to their new places, `animate_layout` on the panes' view | `FAST`, ease-in-out; jumps with reduced motion |
| Panes | line between two panes hovered / dragged | 2 pt `ring` line fades in (`transition_opacity`); the panes follow the pointer 1:1 | `INSTANT` / direct manipulation |
| Panes | another pane is in use | open tab's title `foreground` in it, `muted_foreground` in the others | instant |
| Panes | the note is typed in another pane or window | the words change in place, caret and scroll stay | instant |
| Note pane | `cover:` band | `image` `fade_duration(150)` as the picture arrives | 150 ms fade |
| Desktop | vault / note in a new window | native window open | platform |
| Note pane | `[[` typed → note menu by the caret; ↑↓ move the choice; Enter/Tab links | as the `/` menu (`popup_enter`, row `transition_colors`) | `FAST` / `INSTANT` |
| Note pane | `![[query:…]]` line → results box under it, refreshed when the index changes | box inserted; contents swap in place | instant |
| Note pane | `![[view:…]]` line (`/kanban`, `/calendar`, `/database`) → the view itself under it, over the note's subpages: cards drag, “+ Note mới” adds one and stays in the note | box inserted; the rest as Kanban / Calendar / Table | instant; as those rows |
| Sidebar | block (¶) / folder (▤) bookmark added | keyed row inserted; a folder bookmark opens the tree to it | instant |

Verified in the running app: the M5/M6 rows above were checked on macOS screenshots in
light and dark (table filter form + bulk bar, Kanban at its limit, calendar week, tasks,
Properties rename, inspector choices and graph); drag motion is covered by the headless
`kanban_drags_a_card_and_keeps_column_limits` test, not by eye. Reduced motion changes
nothing here: none of these rows animate except colour.

## Accessibility

Every icon button has a spoken name (`accessibility_label`), toggles report `selected`,
section titles are headers, the notice bar and save state are polite live regions,
and every action is reachable from the menu bar / command palette with a shortcut.
Drag-and-drop is never the only way: Kanban and calendar moves are menu items, and
splitting, moving a tab to the next pane or to a window of its own are commands.
