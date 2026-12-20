//! Corvi's styled layer over `nsh_base`: every control a feature uses comes
//! from here, with its look, states and motion from the theme's tokens.
//! Features pass layout (width, flex, margins), never colors or radii.

use nsh_base::{button, input, theme};
use nsh_core::prelude::*;

/// Motion tokens (ms). Leaving is faster than entering.
pub mod motion {
    pub const INSTANT: f32 = 120.0;
    pub const FAST: f32 = 180.0;
    pub const BASE: f32 = 240.0;
    pub const PRESS_SCALE: f32 = 0.97;
    pub const ICON_PRESS_SCALE: f32 = 0.95;
}

/// The app's own color roles (theme.json), with a visible fallback.
pub fn success() -> AdaptiveColor {
    theme().color("success").unwrap_or(theme().chart_3)
}
pub fn warning() -> AdaptiveColor {
    theme().color("warning").unwrap_or(theme().chart_4)
}
pub fn mark() -> AdaptiveColor {
    theme().color("mark").unwrap_or(theme().accent)
}
pub fn mark_foreground() -> AdaptiveColor {
    theme()
        .color("mark-foreground")
        .unwrap_or(theme().foreground)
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
        Size::Sm => b.h_7().px_2p5(),
        Size::Md => b.h_8().px_3(),
    };
    let t = text(label)
        .number_of_lines(1)
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg);
    b.child(match size {
        Size::Sm => t.text_xs(),
        Size::Md => t.text_sm(),
    })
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

/// A square button with a glyph and a spoken name.
pub fn icon_btn(
    glyph: &'static str,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
) -> nsh_base::ButtonElement {
    button()
        .on_press(on_press)
        .accessibility_label(label.into())
        .size(px(28.0))
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .hover(|s| s.bg(move || theme().accent))
        .transition_all()
        .duration(motion::INSTANT)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .when(!reduce_motion(), |b| {
            b.active(|s| s.scale(motion::ICON_PRESS_SCALE))
        })
        .child(
            text(glyph)
                .text_sm()
                .text_color(move || theme().muted_foreground),
        )
}

/// A checkbox: a glyph that follows `checked`, with its name for screen readers.
pub fn check(
    checked: impl Fn() -> bool + Copy + 'static,
    label: impl Into<SharedString>,
    on_press: impl Fn() + 'static,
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
        .child(
            text(move || if checked() { "☑" } else { "☐" })
                .text_base()
                .text_color(move || {
                    if checked() {
                        success()
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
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
        .focus(|s| s.border_color(move || theme().ring).bg(move || theme().background))
}

/// A multi-line field.
pub fn text_area(placeholder: &'static str, value: Signal<String>) -> Input {
    field(placeholder, value)
        .multiline(true)
        .h(px(140.0))
        .py_2()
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
        .min_h(px(30.0))
        .px_2()
        .rounded(move || theme().radius)
        .transition_colors()
        .duration(motion::INSTANT)
        .ease_out()
        .hover(|s| s.bg(move || theme().sidebar_accent.opacity(0.6)))
        .style_with(move |s| {
            if selected() {
                s.bg(theme().sidebar_accent)
            } else {
                s
            }
        })
        .active(|s| s.bg(move || theme().sidebar_accent))
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
}

/// Body text of a row: one line, truncated.
pub fn row_label(label: impl IntoReactive<SharedString>) -> Text {
    text(label)
        .flex_1()
        .min_w(px(0.0))
        .number_of_lines(1)
        .text_sm()
        .text_color(move || theme().foreground)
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
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || theme().muted_foreground)
        .role(AccessibilityRole::Header)
        .px_2()
        .pt_3()
        .pb_1()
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
pub fn marked(snippet: String, marks: Vec<std::ops::Range<usize>>) -> View {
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
    view()
        .flex_row()
        .flex_wrap()
        .children(
            parts
                .into_iter()
                .filter(|(s, _)| !s.is_empty())
                .map(|(s, hit)| {
                    let t = text(s).text_xs();
                    if hit {
                        t.bg(mark).text_color(mark_foreground).rounded_sm()
                    } else {
                        t.text_color(move || theme().muted_foreground)
                    }
                }),
        )
}
