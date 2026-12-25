//! The settings: a small sidebar of sections and the open one beside it (on
//! a phone, tabs over it). A change is in use and kept at once
//! (`Store::set_settings`); nothing here is to be saved.

use nsh_base::theme;
use nsh_core::prelude::*;

use crate::{
    lang::{self, tr},
    store::{Overlay, store},
    ui::{self, Icon, Size, Variant},
    views_ui::{pick_item, popup},
};

#[derive(Clone, Copy, PartialEq)]
enum Section {
    General,
    Look,
    Writing,
}

impl Section {
    const ALL: [Section; 3] = [Section::General, Section::Look, Section::Writing];

    fn title(self) -> &'static str {
        match self {
            Section::General => tr("Chung"),
            Section::Look => tr("Giao diện"),
            Section::Writing => tr("Soạn thảo"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Section::General => Icon::Settings,
            Section::Look => Icon::Paint,
            Section::Writing => Icon::Edit,
        }
    }

    fn page(self) -> AnyElement {
        match self {
            Section::General => general().into_element(),
            Section::Look => look().into_element(),
            Section::Writing => writing().into_element(),
        }
    }
}

/// Beside each other from the width at which the dialog floats
/// (`overlays`), under each other below it.
pub fn settings() -> impl IntoElement {
    let section = signal(Section::General);
    let wide = computed(|| is_desktop() && window().width.0 >= 640.0);
    dynamic(move || {
        if wide.get() {
            beside(section).into_element()
        } else {
            under(section).into_element()
        }
    })
}

fn close() -> impl IntoElement {
    let store = store();
    ui::icon_btn(Icon::Close, tr("Đóng"), move || {
        store.overlay.set(Overlay::None)
    })
}

/// The open section, scrolled on its own; each starts at its top.
fn page(section: Signal<Section>) -> impl IntoElement {
    dynamic(move || {
        scroll()
            .flex_1()
            .child(view().px_6().pb_6().child(section.get().page()))
            .into_element()
    })
}

fn beside(section: Signal<Section>) -> impl IntoElement {
    view()
        .flex_row()
        // One height for every section: the dialog does not jump.
        .h(px(460.0))
        .flex_shrink(1.0)
        .child(
            view()
                .w(px(176.0))
                .p_2()
                .gap_0p5()
                .bg(move || theme().sidebar)
                .border_r_1()
                .border_color(move || theme().sidebar_border)
                .child(ui::section(tr("Cài đặt")).pt_2())
                .children(Section::ALL.map(|s| {
                    ui::nav_row(
                        s.icon(),
                        s.title(),
                        move || section.get() == s,
                        move || section.set(s),
                    )
                })),
        )
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .ps_6()
                        .pe_3()
                        .pt_4()
                        .pb_2()
                        .child(
                            ui::title(move || SharedString::from(section.get().title())).flex_1(),
                        )
                        .child(close()),
                )
                .child(page(section)),
        )
}

fn under(section: Signal<Section>) -> impl IntoElement {
    view()
        .flex_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .ps_6()
                .pe_3()
                .pt_3()
                .pb_1()
                .child(ui::title(tr("Cài đặt")).flex_1())
                .child(close()),
        )
        .child(
            view()
                .flex_row()
                .px_3()
                .mb_2()
                .border_b_1()
                .border_color(move || theme().border)
                .children(Section::ALL.map(|s| {
                    ui::tab(
                        s.icon(),
                        s.title(),
                        move || section.get() == s,
                        move || section.set(s),
                    )
                })),
        )
        .child(page(section))
}

fn general() -> impl IntoElement {
    let store = store();
    let s = store.settings;
    let name = move || {
        let named = |id: &str| lang::LANGUAGES.iter().find(|l| l.0 == id).map(|l| l.1);
        SharedString::from(s.with(|s| named(&s.language)).unwrap_or_default())
    };
    let languages = popup(nsh_base::menu())
        .align(Align::End)
        .trigger(
            ui::btn(name, Variant::Outline, Size::Sm, || {})
                .accessibility_label(move || {
                    SharedString::from(format!("{}: {}", tr("Ngôn ngữ"), name()))
                })
                .when(!is_desktop(), |b| b.h_11())
                .child(
                    ui::icon(Icon::Down)
                        .size(px(14.0))
                        .text_color(move || theme().muted_foreground),
                ),
        )
        .children(lang::LANGUAGES.map(|(id, name)| {
            pick_item(
                name,
                move || s.with(|s| s.language == id),
                move || store.set_settings(|s| s.language = id.into()),
            )
            .into_element()
        }));
    ui::settings_list(vec![
        ui::setting(
            tr("Ngôn ngữ"),
            tr("Chữ của giao diện. Note của bạn giữ nguyên."),
            languages,
        )
        .into_element(),
    ])
}

fn look() -> impl IntoElement {
    let store = store();
    let s = store.settings;
    ui::settings_list(vec![
        ui::setting(
            tr("Chế độ"),
            "",
            ui::segmented(
                tr("Chế độ"),
                [
                    ("light", tr("Sáng")),
                    ("dark", tr("Tối")),
                    ("system", tr("Hệ thống")),
                ],
                move |id| s.with(|s| s.appearance == id),
                move |id| store.set_settings(|s| s.appearance = id.into()),
            ),
        )
        .into_element(),
        view()
            .py_4()
            .gap_3()
            .child(text(tr("Bảng màu")).text_sm())
            .child(ui::theme_picker(
                tr("Bảng màu"),
                move |id| s.with(|s| s.theme == id),
                move |id| store.set_settings(|s| s.theme = id.into()),
            ))
            .into_element(),
    ])
}

fn writing() -> impl IntoElement {
    let store = store();
    let s = store.settings;
    ui::settings_list(vec![
        ui::setting(
            tr("Cỡ chữ"),
            tr("Chữ trong note, từ 11 đến 28 pt."),
            ui::stepper(
                tr("Cỡ chữ"),
                (11.0, 28.0),
                move || s.with(|s| s.font_size),
                move |size| store.set_settings(|s| s.font_size = size),
            ),
        )
        .into_element(),
        ui::toggle(
            tr("Toàn khung"),
            tr("Chữ trải hết bề ngang. Tắt để có một cột hẹp, dễ đọc hơn."),
            move || s.with(|s| s.wide),
            move |on| store.set_settings(|s| s.wide = on),
        )
        .into_element(),
        ui::toggle(
            tr("Số dòng"),
            tr("Số ở bên trái mỗi dòng."),
            move || s.with(|s| s.line_numbers),
            move |on| store.set_settings(|s| s.line_numbers = on),
        )
        .into_element(),
        ui::toggle(
            tr("Tự xuống dòng"),
            tr("Trong Markdown nguồn, dòng dài gập lại thay vì cuộn ngang."),
            move || s.with(|s| s.wrap),
            move |on| store.set_settings(|s| s.wrap = on),
        )
        .into_element(),
        ui::toggle(
            tr("Tự sửa chính tả"),
            tr("Dùng bộ sửa chính tả của hệ thống khi soạn trực quan; luôn tắt trong khối code và Markdown nguồn. Có thể vướng bộ gõ tiếng Việt, nên mặc định tắt."),
            move || s.with(|s| s.spellcheck),
            move |on| store.set_settings(|s| s.spellcheck = on),
        )
        .into_element(),
    ])
}
