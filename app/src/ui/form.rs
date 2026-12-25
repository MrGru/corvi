//! The controls of a settings page: rows with a hairline between them, a
//! switch, a segmented choice, a stepper and the color themes in miniature.

use nsh_base::{number_input, radio, radio_group, switch, theme};
use nsh_core::{
    element::{ElementRef, LayoutCurve, LayoutTransition},
    geometry::Axis,
    prelude::*,
};

use super::{Icon, icon, motion, muted, themes};

/// Touch screens get taller controls; the drawing stays the same.
fn tall(pointer: f32, touch: f32) -> AbsoluteLength {
    px(if is_desktop() { pointer } else { touch }).into()
}

/// What a setting is called and, under it, what it does.
fn words(label: &'static str, about: &'static str) -> View {
    view()
        .flex_1()
        .min_w(px(0.0))
        .gap_0p5()
        .child(text(label).text_sm().text_color(move || theme().foreground))
        .children((!about.is_empty()).then(|| muted(about)))
}

/// Settings under each other, a hairline between them.
pub fn settings_list(rows: Vec<AnyElement>) -> View {
    view().children(rows.into_iter().enumerate().map(|(i, row)| {
        view()
            .when(i > 0, |v| {
                v.border_t_1().border_color(move || theme().border)
            })
            .child(row)
    }))
}

/// A setting: its words, and `control` at the end of the row.
pub fn setting(label: &'static str, about: &'static str, control: impl IntoElement) -> View {
    view()
        .flex_row()
        .items_center()
        .gap_4()
        .py_3()
        .min_h(px(52.0))
        .child(words(label, about))
        .child(control)
}

/// A setting that is on or off. The whole row is the switch.
pub fn toggle(
    label: &'static str,
    about: &'static str,
    on: impl Fn() -> bool + Copy + 'static,
    set: impl Fn(bool) + 'static,
) -> impl IntoElement {
    // The thumb stands out of the track in both appearances.
    let thumb = || AdaptiveColor {
        light: theme().background.light,
        dark: theme().foreground.dark,
    };
    switch()
        .checked(on)
        .on_change(move |next: &bool| set(*next))
        .accessibility_label(label)
        .group()
        .flex_row_reverse()
        .items_center()
        .gap_4()
        .py_3()
        .min_h(px(52.0))
        .rounded(move || theme().radius)
        .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
        .track_style(move |s| {
            s.w(px(34.0))
                .p(px(2.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(move || theme().input)
                .transition_colors()
                .duration(motion::FAST)
                .ease_out()
                .group_hover(|s| s.bg(move || theme().muted_foreground.opacity(0.45)))
                .checked(|s| s.bg(move || theme().primary))
        })
        .thumb_style(move |s| {
            s.size(px(16.0))
                .rounded_full()
                .bg(thumb)
                .shadow_sm()
                .transition_transform()
                .duration(if reduce_motion() { 0.0 } else { motion::FAST })
                .ease_out()
                .checked(|s| {
                    s.translate_x(px(14.0))
                        .bg(move || theme().primary_foreground)
                })
        })
        .child(words(label, about))
}

/// One of a few choices, side by side; the fill slides to the chosen one.
pub fn segmented<const N: usize>(
    label: &'static str,
    choices: [(&'static str, &'static str); N],
    chosen: impl Fn(&str) -> bool + Copy + 'static,
    choose: impl Fn(&'static str) + Copy + 'static,
) -> impl IntoElement {
    let places: [ElementRef; N] = std::array::from_fn(|_| element_ref());
    let current = move || (0..N).find(|&i| chosen(choices[i].0)).map(|i| places[i]);
    // A raised fill: the page's white in light, the selected fill in dark.
    let fill = || AdaptiveColor {
        light: theme().background.light,
        dark: theme().sidebar_accent.dark,
    };
    radio_group()
        .axis(Axis::Horizontal)
        .accessibility_label(label)
        .flex_row()
        .p(px(2.0))
        .rounded(move || theme().radius)
        .bg(move || theme().secondary)
        .child(
            view()
                .absolute()
                .top(px(2.0))
                .bottom(px(2.0))
                .rounded_sm()
                .bg(fill)
                .shadow_sm()
                .pointer_events(PointerEvents::None)
                .follow(current)
                .follow_transition(|| {
                    (!reduce_motion())
                        .then(|| LayoutTransition::new(LayoutCurve::EaseInEaseOut, motion::FAST))
                }),
        )
        .children((0..N).map(move |i| {
            let (id, name) = choices[i];
            view().element_ref(&places[i]).child(
                radio()
                    .checked(move || chosen(id))
                    .on_change(move |_: &bool| choose(id))
                    .min_h(tall(26.0, 40.0))
                    .px_3()
                    .items_center()
                    .justify_center()
                    .rounded_sm()
                    .transition_colors()
                    .duration(motion::INSTANT)
                    .style_with(move |s| {
                        s.text_color(if chosen(id) {
                            theme().foreground
                        } else {
                            theme().muted_foreground
                        })
                    })
                    .hover(|s| s.text_color(move || theme().foreground))
                    .active(|s| s.opacity(0.7))
                    .focus_visible(|s| s.outline(px(2.0)).outline_color(move || theme().ring))
                    .child(
                        text(name)
                            .text_sm()
                            .number_of_lines(1)
                            .font_weight(FontWeight::MEDIUM),
                    ),
            )
        }))
}

/// A whole number to type, or to step with − and + or ↑ and ↓.
pub fn stepper(
    label: &'static str,
    (min, max): (f32, f32),
    value: impl Fn() -> f32 + Copy + 'static,
    set: impl Fn(f32) + 'static,
) -> impl IntoElement {
    // Hover and press reach these parts by class only.
    let end = if is_desktop() {
        "w-7 items-center justify-center transition-colors duration-[120ms] hover:bg-accent active:bg-sidebar-accent disabled:opacity-40"
    } else {
        "w-11 items-center justify-center active:bg-sidebar-accent disabled:opacity-40"
    };
    let sign = |s: &'static str| {
        text(s)
            .text_sm()
            .text_color(move || theme().muted_foreground)
    };
    number_input()
        .accessibility_label(label)
        .value(move || Some(f64::from(value())))
        .min(f64::from(min))
        .max(f64::from(max))
        // On the way to a number ("2" of "20") it is out of range: wait.
        .on_change(move |v: &Option<f64>| {
            if let Some(v) = v
                .map(|v| v.round() as f32)
                .filter(|v| (min..=max).contains(v))
            {
                set(v);
            }
        })
        .flex_row()
        .h(tall(30.0, 44.0))
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().input)
        .overflow_hidden()
        .transition_colors()
        .duration(motion::INSTANT)
        .focus_within(|s| s.border_color(move || theme().ring))
        .decrement_button_class(end)
        .increment_button_class(end)
        .decrement_button(sign("−"))
        .increment_button(sign("+"))
        .input_style(|s| {
            s.w(px(40.0))
                .text_center()
                .text_sm()
                .tabular_nums()
                .text_color(move || theme().foreground)
        })
}

/// The color themes, each the app in miniature in its own colors and in the
/// appearance in use.
pub fn theme_picker(
    label: &'static str,
    chosen: impl Fn(&str) -> bool + Copy + 'static,
    choose: impl Fn(&'static str) + Copy + 'static,
) -> impl IntoElement {
    radio_group()
        .accessibility_label(label)
        .grid()
        .grid_cols(move || if window().width.0 < 480.0 { 2_u16 } else { 3 })
        .gap_3()
        // The frame of a chosen one stands outside: the pictures keep to the
        // edges of the text above.
        .mx(px(-4.0))
        .children(themes::all().iter().map(move |t| {
            let on = move || chosen(&t.id);
            let name = crate::lang::tr(&t.name);
            radio()
                .checked(on)
                .on_change(move |_: &bool| choose(&t.id))
                .accessibility_label(name)
                .group()
                .gap_1p5()
                .rounded_lg()
                .when(!reduce_motion(), |v| {
                    v.transition_transform()
                        .duration(motion::INSTANT)
                        .active(|s| s.scale(motion::PRESS_SCALE))
                })
                .focus_visible(|s| {
                    s.outline(px(2.0))
                        .outline_offset(px(2.0))
                        .outline_color(move || theme().ring)
                })
                .child(
                    view()
                        .p(px(2.0))
                        .rounded_lg()
                        .border_2()
                        .transition_colors()
                        .duration(motion::INSTANT)
                        .style_with(move |s| {
                            s.border_color(if on() {
                                theme().primary
                            } else {
                                theme().primary.opacity(0.0)
                            })
                        })
                        .child(miniature(&t.theme)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .min_h(px(18.0))
                        .child(
                            text(name)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .style_with(move |s| {
                                    s.text_color(if on() {
                                        theme().foreground
                                    } else {
                                        theme().muted_foreground
                                    })
                                }),
                        )
                        .child(when(on, || {
                            icon(Icon::Tick)
                                .size(px(14.0))
                                .text_color(move || theme().primary)
                        })),
                )
        }))
}

/// The app drawn small in `t`'s colors: the sidebar with its open note, the
/// tabs, and a note with a heading, a mark, a task and a link. A picture, so
/// its lengths are its own, not the spacing scale's.
fn miniature(t: &'static nsh_base::Theme) -> View {
    let line = |w: f32, h: f32, c: AdaptiveColor| {
        view()
            .w(percentage(w))
            .h(px(h))
            .rounded_full()
            .flex_shrink_0()
            .bg(c)
    };
    let quiet = t.muted_foreground.opacity(0.45);
    let entry = move |w: f32| {
        view()
            .h(px(9.0))
            .px(px(4.0))
            .justify_center()
            .child(line(w, 3.0, quiet))
    };
    let sidebar = view()
        .w(percentage(0.32))
        .p(px(5.0))
        .gap(px(2.0))
        .bg(t.sidebar)
        .border_r_1()
        .border_color(t.sidebar_border)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .h(px(10.0))
                .px(px(3.0))
                .child(view().size(px(6.0)).rounded_full().bg(t.primary))
                .child(line(0.5, 3.0, t.sidebar_foreground)),
        )
        .child(entry(0.7))
        .child(
            view()
                .h(px(10.0))
                .px(px(4.0))
                .justify_center()
                .rounded(px(2.0))
                .bg(t.sidebar_accent)
                .child(line(0.8, 3.0, t.sidebar_accent_foreground)),
        )
        .child(entry(0.55))
        .child(entry(0.75));
    let tabs = view()
        .flex_row()
        .h(px(12.0))
        .bg(t.sidebar)
        .border_b_1()
        .border_color(t.border)
        .child(
            view()
                .w(percentage(0.45))
                .px(px(5.0))
                .justify_center()
                .bg(t.background)
                .child(line(0.8, 3.0, t.foreground)),
        );
    let note = view()
        .flex_1()
        .px(px(9.0))
        .pt(px(8.0))
        .gap(px(5.0))
        .child(line(0.55, 5.0, t.foreground))
        .child(line(1.0, 3.0, quiet))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .child(line(0.3, 3.0, quiet))
                .child(line(0.35, 6.0, t.color("mark").unwrap_or(t.accent)).rounded(px(2.0)))
                .child(line(0.2, 3.0, quiet)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .child(view().size(px(6.0)).rounded(px(1.5)).bg(t.primary))
                .child(line(0.5, 3.0, quiet)),
        )
        .child(line(0.4, 3.0, t.primary));
    view()
        .flex_row()
        .h(px(84.0))
        .rounded(move || theme().radius)
        .overflow_hidden()
        .border_1()
        .border_color(t.border)
        .bg(t.background)
        .accessibility_elements_hidden(true)
        .child(sidebar)
        .child(view().flex_1().child(tabs).child(note))
}
