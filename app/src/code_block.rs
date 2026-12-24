//! A code block in the editor: at its corner, while the pointer is over it,
//! the language its code is colored as, to see or change, and a copy button.

use nsh_base::{
    MenuEvent, menu,
    rich_editor::{
        model::Node,
        state::Decoration,
        view::{NodeView, NodeViewCx},
    },
    theme,
};
use nsh_core::prelude::*;

use corvi_core::code;

use crate::{
    lang::tr,
    rich,
    store::store,
    ui::{self, Size, Variant},
    views_ui::{menu_rule, pick_item, popup_look},
};

pub struct CodeBlock;

impl NodeView for CodeBlock {
    fn create(&self, cx: &NodeViewCx, _node: &Node) -> AnyElement {
        let store = store();
        let content = cx.take_content();
        let node = cx.node();
        let at = stored((cx.session.clone(), cx.get_pos()));
        let own = computed(move || node.with(rich::code_language));
        // What the block is colored as: its own language, else the guess.
        let shown = move || {
            let own = own.get();
            let id = own
                .as_deref()
                .or_else(|| node.with(|n| code::guess_language(&n.text_content())))
                .unwrap_or("text");
            name(id)
        };
        let set = move |language: Option<&'static str>| {
            let (session, pos) = at.get();
            if let Some(pos) = pos() {
                rich::set_code_language(&session, pos, language);
            }
            session.focus();
        };
        let open = signal(false);
        let bar = view()
            .test_id("code-bar")
            .absolute()
            .font_family("system-ui")
            .top(px(-6.0))
            .right(px(-10.0))
            .flex_row()
            .items_center()
            .rounded(move || theme().radius)
            .border_1()
            .border_color(move || theme().border)
            .bg(move || theme().popover)
            // Without a pointer nothing hovers: it stays.
            .opacity(move || {
                if open.get() || !is_desktop() {
                    1.0_f32
                } else {
                    0.0
                }
            })
            .group_hover(|s| s.opacity(1.0))
            .focus_within(|s| s.opacity(1.0))
            .transition_opacity()
            .duration(ui::motion::INSTANT)
            .child(when(
                move || store.read_only.get(),
                move || ui::muted(shown).px_2p5(),
            ))
            .child(when(
                move || !store.read_only.get(),
                move || {
                    // A height, as the menu sets `max_h` itself (to the room);
                    // it cuts a row in half, which tells the list scrolls.
                    popup_look!(
                        menu().align(Align::End).offset(px(4.0)),
                        h(px(336.0)),
                        font_family("system-ui")
                    )
                    .on_open_change(move |e: &MenuEvent| {
                        if let MenuEvent::OpenChange(o, _) = e {
                            open.set(*o);
                        }
                    })
                    .trigger(
                        ui::btn(shown, Variant::Ghost, Size::Sm, || {})
                            .accessibility_label(move || {
                                SharedString::from(format!("{}: {}", tr("Ngôn ngữ"), shown()))
                            })
                            .child(
                                ui::icon(ui::Icon::Down)
                                    .size(px(14.0))
                                    .text_color(move || theme().muted_foreground),
                            ),
                    )
                    .child(pick_item(
                        tr("Tự nhận diện"),
                        move || own.with(Option::is_none),
                        move || set(None),
                    ))
                    .child(menu_rule())
                    .children(code::NAMES.iter().map(|&(id, _)| {
                        pick_item(
                            name(id),
                            move || own.with(|o| o.as_deref().is_some_and(|o| code::same(o, id))),
                            move || set(Some(id)),
                        )
                        .into_element()
                    }))
                },
            ))
            .child(view().w(px(1.0)).h(px(16.0)).bg(move || theme().border))
            .child(ui::icon_btn(ui::Icon::Copy, tr("Chép mã"), move || {
                drop(set_clipboard_text(node.with_untracked(Node::text_content)));
                store.say(tr("Đã chép mã.").to_owned(), false);
            }));
        view()
            .test_id("code-block")
            .group()
            .relative()
            .flex_1()
            .children(content)
            .child(bar)
            .into_element()
    }

    fn update(&self, _node: &Node, _decorations: &[Decoration]) -> bool {
        true
    }

    fn editable_content_slot(&self) -> bool {
        true
    }
}

/// The name shown for a fence's language: its own word when it is not one of
/// the known.
fn name(language: &str) -> SharedString {
    match code::NAMES.iter().find(|(id, _)| code::same(language, id)) {
        Some(("text", _)) => tr("Văn bản").into(),
        Some((_, name)) => (*name).into(),
        None => language.to_owned().into(),
    }
}
