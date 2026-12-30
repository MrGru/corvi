//! Corvi's styled layer over `nsh_base`: every control a feature uses comes
//! from here, with its look, states and motion from the theme's tokens.
//! Features pass layout (width, flex, margins), never colors or radii.

use crate::lang::tr;
use nsh_base::{TooltipEvent, button, input, theme, tooltip};
use nsh_core::prelude::*;

mod form;
mod icons;
pub mod themes;
pub use form::{segmented, setting, settings_list, stepper, theme_picker, toggle};
pub use icons::{Icon, icon};

/// Motion tokens (ms). Leaving is faster than entering.
pub mod motion {
    pub const INSTANT: f32 = 120.0;
    pub const FAST: f32 = 180.0;
    pub const BASE: f32 = 240.0;
    pub const PRESS_SCALE: f32 = 0.97;
    pub const ICON_PRESS_SCALE: f32 = 0.95;

    use nsh_core::prelude::*;

    /// A popup or panel arriving: fades in from 97% (`FAST`, ease-out);
    /// a fade only with reduced motion.
    pub fn popup_enter() -> MotionSpec {
        if reduce_motion() {
            MotionSpec::from(MotionPreset::FadeIn)
        } else {
            MotionSpec::new(KeyframeTiming::new(FAST).easing(Easing::EaseOut))
                .values(MotionChannel::Opacity, [0.0, 1.0])
                .values(MotionChannel::Scale, [PRESS_SCALE, 1.0])
        }
    }
}

/// The app's own color roles (theme.json), with a visible fallback.
pub fn success() -> AdaptiveColor {
    theme().color("success").unwrap_or(theme().chart_3)
}
pub fn warning() -> AdaptiveColor {
    theme().color("warning").unwrap_or(theme().chart_4)
}
/// Not saved yet: a yellow for marks, where `warning` is dark enough for text.
pub fn pending() -> AdaptiveColor {
    theme().color("pending").unwrap_or(theme().chart_4)
}
pub fn mark() -> AdaptiveColor {
    theme().color("mark").unwrap_or(theme().accent)
}
pub fn mark_foreground() -> AdaptiveColor {
    theme()
        .color("mark-foreground")
        .unwrap_or(theme().foreground)
}

/// A table color by name (`tables::COLORS`): its text (`ink`) or background
/// (`tint`) token.
pub fn paint(kind: &str, name: &str) -> AdaptiveColor {
    theme()
        .color(&format!("{kind}-{name}"))
        .unwrap_or(theme().foreground)
}

/// What dims the window behind a dialog.
pub fn scrim() -> AdaptiveColor {
    theme()
        .color("scrim")
        .unwrap_or(theme().foreground)
        .opacity(0.4)
}

/// The height of the row at the top of the window: tabs, the sidebar's head.
pub const TOP_BAR: f32 = 40.0;

/// A row at the top of the window. On the desktops it is the window's title
/// bar: it drags the window and keeps clear of the system's buttons.
pub fn top_bar(children: impl IntoElement) -> View {
    let row = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap_0p5()
        .px_2()
        .child(children);
    if is_desktop() {
        view().child(
            nsh_base::title_bar()
                .h(px(TOP_BAR))
                .w_full()
                .items_center()
                .child(row),
        )
    } else {
        view().h(px(TOP_BAR)).child(row)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
    Outline,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Sm,
    Md,
}

/// The app's button. `label` may change; the look comes from `variant` and `size`.
pub fn btn(
    label: impl IntoReactive<SharedString>,
    variant: Variant,
    size: Size,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    make_btn(None, label, variant, size, on_press)
}

/// [`btn`] with an icon before its label.
pub fn btn_icon(
    glyph: Icon,
    label: impl IntoReactive<SharedString>,
    variant: Variant,
    size: Size,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    make_btn(Some(glyph), label, variant, size, on_press)
}

fn make_btn(
    glyph: Option<Icon>,
    label: impl IntoReactive<SharedString>,
    variant: Variant,
    size: Size,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let (bg, fg, hover) = colors(variant);
    let b = button()
        .on_press(on_press)
        .flex_row()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded(move || theme().radius)
        .bg(bg)
        .hover(move |s| s.bg(hover))
        .transition_all()
        .duration(motion::INSTANT)
        .ease_out()
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.45))
        .when(!reduce_motion(), |b| {
            b.active(|s| s.scale(motion::PRESS_SCALE).opacity(0.9))
        })
        .when(reduce_motion(), |b| b.active(|s| s.opacity(0.8)));
    let b = match variant {
        Variant::Outline => b.border_1().border_color(move || theme().input),
        _ => b,
    };
    let b = match size {
        Size::Sm => b.h_7().px_2p5().gap_1p5(),
        Size::Md => b.h_9().px_3p5(),
    };
    let t = text(label)
        .number_of_lines(1)
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg);
    let b = match glyph {
        Some(i) => b.child(icon(i).size(px(16.0)).text_color(fg)),
        None => b,
    };
    b.child(t.text_sm())
}

fn colors(
    v: Variant,
) -> (
    impl Fn() -> AdaptiveColor + Copy,
    impl Fn() -> AdaptiveColor + Copy,
    impl Fn() -> AdaptiveColor + Copy,
) {
    let bg = move || match v {
        Variant::Primary => theme().primary,
        Variant::Secondary => theme().secondary,
        Variant::Ghost | Variant::Outline => theme().background.opacity(0.0),
    };
    let fg = move || match v {
        Variant::Primary => theme().primary_foreground,
        Variant::Secondary => theme().secondary_foreground,
        Variant::Ghost | Variant::Outline => theme().foreground,
    };
    let hover = move || match v {
        Variant::Primary => theme().primary.opacity(0.88),
        Variant::Secondary | Variant::Ghost | Variant::Outline => theme().accent,
    };
    (bg, fg, hover)
}

/// What an icon button shows: an icon of the family, or a text glyph for
/// the few marks it has no icon for (arrows, ±).
#[derive(Clone, Copy)]
pub enum Glyph {
    Icon(Icon),
    Text(&'static str),
}

impl From<Icon> for Glyph {
    fn from(i: Icon) -> Self {
        Glyph::Icon(i)
    }
}

impl From<&'static str> for Glyph {
    fn from(t: &'static str) -> Self {
        Glyph::Text(t)
    }
}

/// A square button with an icon, a spoken name and that name as its tooltip.
pub fn icon_btn(
    glyph: impl Into<Glyph>,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let label = label.into();
    let shown = match glyph.into() {
        Glyph::Icon(i) => icon(i).into_element(),
        Glyph::Text(t) => text(t).text_sm().into_element(),
    };
    button()
        .on_press(on_press)
        .accessibility_label(label.clone())
        .tooltip(tip(label))
        .size(px(28.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .text_color(move || theme().muted_foreground)
        .hover(|s| {
            s.bg(move || theme().accent)
                .text_color(move || theme().foreground)
        })
        .transition_all()
        .duration(motion::INSTANT)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .disabled_style(|s| s.opacity(0.4))
        .when(!reduce_motion(), |b| {
            b.active(|s| s.scale(motion::ICON_PRESS_SCALE))
        })
        .child(shown)
}

/// The bar along a table's edge that adds a row or column: drawn while
/// `shown`, hovered or focused.
pub fn add_bar(
    label: &'static str,
    shown: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .on_press(on_press)
        .accessibility_label(label)
        .tooltip(tip(label))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .text_color(move || theme().muted_foreground)
        .opacity(move || if shown() { 1.0_f32 } else { 0.0 })
        .transition_all()
        .duration(motion::INSTANT)
        .ease_out()
        .hover(|s| {
            s.opacity(1.0)
                .bg(move || theme().accent)
                .text_color(move || theme().foreground)
        })
        .focus_visible(|s| {
            s.opacity(1.0)
                .outline(px(2.0))
                .outline_color(move || theme().ring)
        })
        .child(icon(Icon::Plus).size(px(12.0)))
}

/// The veil over a line of hidden text, a soft smudge for each of its
/// `words` (from the veil's left, and how wide): `on` or faded away, when
/// presses go through it. It takes no part in the text's layout.
pub fn veil(
    label: &'static str,
    on: impl Fn() -> bool + Copy + 'static,
    words: Memo<Vec<(f32, f32)>>,
    on_press: impl Fn() + 'static,
) -> View {
    let count = computed(move || (0..words.with(Vec::len)).collect::<Vec<_>>());
    let smudge = move |i: usize| {
        let word = move || words.with(|w| w.get(i).copied().unwrap_or_default());
        // Only its shadow is seen: it lies outside the veil, which clips it.
        view()
            .absolute()
            .left(move || px(word().0 - 2000.0))
            .w(move || px(word().1))
            .top(percentage(0.3))
            .bottom(percentage(0.26))
            .rounded_full()
            .app_class("shadow-[2000px_0_8px_#000] shadow-muted-foreground/60")
            .pointer_events(PointerEvents::None)
    };
    view()
        .opacity(move || if on() { 1.0_f32 } else { 0.0 })
        .transition_opacity()
        .duration(motion::BASE)
        .ease_out()
        .pointer_events(move || {
            if on() {
                PointerEvents::Auto
            } else {
                PointerEvents::None
            }
        })
        .accessibility_elements_hidden(move || !on())
        .child(
            button()
                .on_press(on_press)
                .accessibility_label(label)
                .focusable(on)
                .size_full()
                .cursor_pointer()
                .overflow_hidden()
                .rounded(move || theme().radius)
                .bg(move || theme().accent)
                .transition_colors()
                .duration(motion::INSTANT)
                .ease_out()
                .hover(|s| s.bg(move || theme().input.opacity(0.6)))
                .active(|s| s.bg(move || theme().input))
                .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                .child(each(count, |i| *i, move |i, _| smudge(i.get_untracked()))),
        )
}

/// The box of a [`veil`] over text whose line is `line`: a little wider than
/// the text, and lower than the line, so that lines stay apart.
pub fn veil_box(line: Bounds<Points>) -> Bounds<Points> {
    let (x, y) = (px(2.0), line.size.height * 0.09);
    Bounds::new(
        Point::new(line.origin.x - x, line.origin.y + y),
        nsh_core::prelude::Size::new(line.size.width + x * 2.0, line.size.height - y * 2.0),
    )
}

/// The hint over an icon-only control (desktops, after the pointer rests).
pub fn tip(label: impl IntoReactive<SharedString>) -> View {
    view()
        .px_2()
        .py_1()
        .rounded(move || theme().radius)
        .bg(move || theme().foreground)
        .child(text(label).text_xs().text_color(move || theme().background))
}

/// A state as a small colored dot; what it means is its tooltip and its
/// spoken name.
pub fn dot(
    color: impl Fn() -> AdaptiveColor + 'static,
    label: impl Fn() -> SharedString + Copy + 'static,
) -> View {
    view()
        .size(px(20.0))
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .accessible(true)
        .role(AccessibilityRole::Image)
        .label(label)
        .accessibility_live_region(|| nsh_core::LiveRegion::Polite)
        .tooltip(tip(label))
        .child(view().size(px(8.0)).rounded_full().bg(color))
}

/// A tab of a page's tab row: icon and label, underlined in the accent
/// while it is the one shown.
pub fn tab(
    glyph: Icon,
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .on_press(on_press)
        .selected(selected)
        .flex_row()
        .items_center()
        .gap_2()
        .h_10()
        .px_3()
        .border_b(px(2.0))
        .transition_colors()
        .duration(motion::INSTANT)
        .ease_out()
        .style_with(move |s| {
            if selected() {
                s.border_color(theme().primary).text_color(theme().primary)
            } else {
                s.border_color(theme().background.opacity(0.0))
                    .text_color(theme().muted_foreground)
            }
        })
        .hover(|s| s.text_color(move || theme().foreground))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .child(icon(glyph).size(px(16.0)))
        .child(text(label).text_sm().font_weight(FontWeight::MEDIUM))
}

/// A sidebar destination: icon, label and an optional trailing hint, in
/// the accent while it is the current route.
pub fn nav_row(
    glyph: Icon,
    label: impl IntoReactive<SharedString>,
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    let label = label.into_reactive();
    let spoken = label.clone();
    row(selected, on_press)
        .accessibility_label(move || Some(spoken.get()))
        .min_h(px(28.0))
        .child(icon(glyph).size(px(16.0)).text_color(move || {
            if selected() {
                theme().sidebar_accent_foreground
            } else {
                theme().muted_foreground
            }
        }))
        .child(row_label(label).style_with(move |s| {
            if selected() {
                s.font_weight(FontWeight::MEDIUM)
            } else {
                s
            }
        }))
}

/// A checkbox: a glyph that follows `checked`, with its name for screen readers.
pub fn check(
    checked: impl Fn() -> bool + Copy + 'static,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    toggle_glyph(checked, label, on_press, ("☑".into(), "☐".into()), success)
}

/// A star that marks a favorite or bookmark: ★ in the warning role when on.
pub fn star(
    on: impl Fn() -> bool + Copy + 'static,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    toggle_glyph(
        on,
        label,
        on_press,
        (Icon::Star.into(), Icon::Star.into()),
        warning,
    )
}

/// A section's fold: ▸ while folded, ▾ while open.
pub fn fold(
    folded: impl Fn() -> bool + Copy + 'static,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    toggle_glyph(
        folded,
        label,
        on_press,
        (Icon::Chevron.into(), Icon::Down.into()),
        || theme().muted_foreground,
    )
}

fn toggle_glyph(
    checked: impl Fn() -> bool + Copy + 'static,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
    (yes, no): (Glyph, Glyph),
    on_color: fn() -> AdaptiveColor,
) -> nsh_base::ButtonElement {
    button()
        .on_press(on_press)
        .accessibility_label(label.into())
        .selected(checked)
        .size(px(28.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .hover(|s| s.bg(move || theme().accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .when(!reduce_motion(), |b| {
            b.active(|s| s.scale(motion::ICON_PRESS_SCALE))
        })
        .text_color(move || {
            if checked() {
                on_color()
            } else {
                theme().muted_foreground
            }
        })
        .child(dynamic(move || match if checked() { yes } else { no } {
            Glyph::Icon(i) => icon(i).size(px(16.0)).into_element(),
            Glyph::Text(t) => text(t).text_base().into_element(),
        }))
}

/// A single-line text field, controlled by `value`.
pub fn field(placeholder: &'static str, value: Signal<String>) -> Input {
    input()
        .value(move || value.get())
        .on_change(move |t: &str| value.set(t.to_owned()))
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().primary))
        .selection_color(|| color(theme().primary.opacity(0.25)))
        .h_8()
        .px_3()
        .text_sm()
        .text_color(move || theme().foreground)
        .bg(move || theme().background)
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .focus(|s| s.border_color(move || theme().ring))
}

/// A field that reads as text until hovered or focused (inspector values).
pub fn inline_field(placeholder: &'static str, value: Signal<String>) -> Input {
    field(placeholder, value)
        .h_8()
        .px_2()
        .border_color(move || theme().background.opacity(0.0))
        .transition_colors()
        .duration(motion::INSTANT)
        .hover(|s| s.border_color(move || theme().input))
        .focus(|s| s.border_color(move || theme().ring))
}

/// An inline field in a table cell: no frame until hovered or focused.
pub fn cell_field(value: impl IntoReactive<String>) -> Input {
    input()
        .value(value)
        .caret_color(|| color(theme().primary))
        .selection_color(|| color(theme().primary.opacity(0.25)))
        .h_7()
        .px_2()
        .text_sm()
        .text_color(move || theme().foreground)
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().background.opacity(0.0))
        .transition_colors()
        .duration(motion::INSTANT)
        .hover(|s| s.border_color(move || theme().input))
        .focus(|s| {
            s.border_color(move || theme().ring)
                .bg(move || theme().background)
        })
}

/// A list row: a full-width pressable with hover wash and a selected fill.
pub fn row(
    selected: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .on_press(on_press)
        .selected(selected)
        .flex_row()
        .items_center()
        .gap_2()
        .min_h(px(32.0))
        .px_2()
        .rounded(move || theme().radius)
        .transition_colors()
        .duration(motion::INSTANT)
        .ease_out()
        .hover(|s| s.bg(move || theme().accent))
        .style_with(move |s| {
            if selected() {
                s.bg(theme().sidebar_accent)
                    .text_color(theme().sidebar_accent_foreground)
            } else {
                s.text_color(theme().foreground)
            }
        })
        .active(|s| s.bg(move || theme().sidebar_accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
}

/// Body text of a row: one line, truncated, in the color of where it sits
/// (a selected row tints it).
pub fn row_label(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .flex_1()
        .min_w(px(0.0))
        .number_of_lines(1)
        .text_sm()
}

/// Secondary text.
pub fn muted(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

/// A section heading inside a panel.
pub fn section(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || theme().muted_foreground)
        .role(AccessibilityRole::Header)
        .px_2()
        .pt_5()
        .pb_1p5()
}

/// A page title.
pub fn title(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .text_lg()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().foreground)
        .role(AccessibilityRole::Header)
}

/// A short state or count.
pub fn badge(label: impl IntoReactive<SharedString>) -> View {
    view()
        .px_1p5()
        .rounded_sm()
        .bg(move || theme().secondary)
        .child(
            text(label)
                .text_xs()
                .tabular_nums()
                .text_color(move || theme().secondary_foreground),
        )
}

/// How a status value reads and which tone it takes; unknown values stay as typed.
pub fn status_word(raw: &str) -> (String, &'static str) {
    let k = raw.trim().to_lowercase();
    let (label, tone) = match k.as_str() {
        "" => ("(trống)", "accent"),
        "todo" | "to do" | "open" | "cần làm" => ("Cần làm", "accent"),
        "doing" | "in progress" | "in-progress" | "wip" | "đang làm" => ("Đang làm", "warning"),
        "review" | "đang xem" => ("Đang xem", "warning"),
        "blocked" | "bị chặn" => ("Bị chặn", "warning"),
        "done" | "xong" | "completed" | "closed" => ("Xong", "success"),
        _ => return (raw.trim().to_owned(), "accent"),
    };
    (tr(label).to_owned(), tone)
}

/// A status value as a tinted pill (accent, warning or success).
pub fn status_pill(raw: impl Fn() -> String + Clone + 'static) -> View {
    let tone = {
        let raw = raw.clone();
        move || status_word(&raw()).1
    };
    let role = move |tone: &str, part: &str, fallback: AdaptiveColor| {
        theme().color(&format!("{tone}-{part}")).unwrap_or(fallback)
    };
    let t2 = tone.clone();
    view()
        .flex_row()
        .self_start()
        .px_2()
        .py_0p5()
        .rounded_md()
        .bg(move || role(tone(), "surface", theme().secondary))
        .child(
            text(move || SharedString::from(status_word(&raw()).0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || role(t2(), "surface-foreground", theme().secondary_foreground)),
        )
}

/// A keyboard shortcut as the platform writes it.
pub fn kbd(keys: &str) -> Text {
    text(key_label(keys))
        .text_xs()
        .text_color(move || theme().muted_foreground)
}

/// The one surface of every floating panel (switcher, palette, dialogs).
pub fn popup_surface() -> View {
    view()
        .bg(move || theme().popover)
        .text_color(move || theme().popover_foreground)
        .rounded_lg()
        .border_1()
        .border_color(move || theme().border)
        .shadow_lg()
        .overflow_hidden()
}

/// What a region shows when it has nothing.
pub fn empty(message: impl IntoReactive<SharedString>) -> View {
    view().flex_1().items_center().justify_center().p_8().child(
        text(message)
            .text_sm()
            .text_center()
            .text_color(move || theme().muted_foreground),
    )
}

/// A banner across a pane: a message and its actions.
pub fn banner(message: impl IntoReactive<SharedString>, danger: bool) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_4()
        .py_2()
        .bg(move || {
            if danger {
                theme().destructive.opacity(0.12)
            } else {
                theme().accent
            }
        })
        .border_b_1()
        .border_color(move || theme().border)
        .child(
            text(message)
                .flex_1()
                .text_sm()
                .text_color(move || theme().foreground),
        )
}

/// Text with byte ranges marked (search results).
pub fn marked(snippet: String, marks: Vec<std::ops::Range<usize>>) -> impl IntoElement {
    let mut parts = Vec::new();
    let mut at = 0;
    for m in marks {
        if m.start < at || m.end > snippet.len() {
            continue;
        }
        if m.start > at {
            parts.push((snippet[at..m.start].to_owned(), false));
        }
        parts.push((snippet[m.clone()].to_owned(), true));
        at = m.end;
    }
    parts.push((snippet[at..].to_owned(), false));
    // One text of many runs: apart, each would lose the spaces at its ends.
    text("")
        .text_xs()
        .text_color(move || theme().muted_foreground)
        .children(
            parts
                .into_iter()
                .filter(|(s, _)| !s.is_empty())
                .map(|(s, hit)| {
                    let t = text(s);
                    if hit {
                        t.bg(mark).text_color(mark_foreground)
                    } else {
                        t
                    }
                }),
        )
}

/// A preview of what `trigger` points at, while the pointer rests on it
/// (desktops). `content` is made on each opening. A tooltip, not a hover
/// card: a card watches presses outside it, so a right click on the trigger
/// would only close it and never reach the trigger's context menu.
/// The trigger keeps its own role and press, so the keyboard loses nothing.
pub fn hover_preview<E: IntoElement>(
    trigger: impl IntoElement,
    enabled: impl Fn() -> bool + 'static,
    content: impl Fn() -> E + Clone + 'static,
) -> impl IntoElement {
    let shown = signal(false);
    view().child(trigger).tooltip(
        tooltip()
            .delay(600.0)
            .disabled(move || !enabled())
            .placement(Placement::Right)
            .offset(px(8.0))
            .on_open_change(move |e: &TooltipEvent| {
                shown.set(matches!(e, TooltipEvent::OpenChange(true, _)))
            })
            .w(px(320.0))
            .max_h(px(260.0))
            .p_3()
            .gap_1()
            .rounded_lg()
            .bg(move || theme().popover)
            .border_1()
            .border_color(move || theme().border)
            .shadow_md()
            .child(when(move || shown.get(), content)),
    )
}
