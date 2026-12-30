//! Pictures and videos in a note, where the text has them: `![](file)` and
//! `![[file]]`, in the editor and while reading.

use nsh_base::{
    rich_editor::{
        model::Node,
        view::{NodeView, NodeViewCx},
    },
    text_view::{Image, TextViewImageContext},
    theme,
};
use nsh_core::prelude::*;

use corvi_core::md::{self, Media};

use crate::{
    lang::tr,
    store::{Store, store, walk_find},
    ui::{self, Variant},
};

/// The tallest one is shown unless it asks for a width: a phone's portrait
/// screenshot fills no more than the window.
const MAX_HEIGHT: f32 = 560.0;

/// How wide the text of the editor around is: a picture in a line of it
/// cannot tell (a percentage of a line is nothing).
#[derive(Clone, Copy)]
pub struct TextWidth(pub Memo<f32>);

/// An image node of the editor (`![](…)`, or `![[…]]` as `md::to_rich`
/// reads it). A press selects it, framed; Backspace takes it out.
pub struct MediaNode;

impl NodeView for MediaNode {
    fn create(&self, cx: &NodeViewCx, node: &Node) -> AnyElement {
        let attr = |k: &str| {
            let v = node.attrs().get(k).and_then(|v| v.as_str());
            v.unwrap_or_default().to_owned()
        };
        let selected = cx.selected();
        // In a list, a quote or a cell its block is narrower than the text:
        // asked for once laid out, and again when the text's width changes.
        let text = use_context::<TextWidth>();
        let block = signal(None::<f32>);
        effect(move || {
            text.map(|t| t.0.get());
            block.set(None);
        });
        let room = move || {
            let text = text.map(|t| t.0.get()).filter(|w| *w > 0.0);
            block.get().or(text).unwrap_or(f32::INFINITY)
        };
        let (session, pos) = (cx.session.clone(), cx.get_pos());
        let ask = move |_: &Bounds<Points>| {
            let state = session.state();
            let at = pos().and_then(|p| state.doc().resolve(p).ok());
            let width = at
                .and_then(|at| session.node_rect(at.before(at.depth)))
                .map(|b| b.size.width.0)
                .filter(|w| *w > 0.0);
            if width.is_some() && width != block.get_untracked() {
                block.set(width);
            }
        };
        view()
            .on_layout(ask)
            .child(media(
                store().open_path(),
                attr("src"),
                attr("alt"),
                room,
                move || selected.get(),
            ))
            .into_element()
    }
}

/// The reader's pictures, of the note at `from`.
pub fn in_reader(
    from: Option<String>,
) -> impl Fn(&InContext<Image, TextViewImageContext>) -> AnyElement + 'static {
    move |InContext(image, _)| {
        media(
            from.clone(),
            image.src.clone(),
            image.alt.clone(),
            || f32::INFINITY,
            || false,
        )
        .into_element()
    }
}

/// Whether `src` is loaded as it is written.
fn is_url(src: &str) -> bool {
    ["http://", "https://", "data:", "file:"]
        .iter()
        .any(|s| src.starts_with(s))
}

/// The file `src` names, as seen from the note at `from`; else one of that
/// name anywhere in the vault, so a picture stays when its note moves, and
/// `![[name.png]]` needs no folder.
async fn find(store: Store, from: Option<String>, src: String) -> Option<String> {
    let root = store.vault_root.get_untracked()?;
    blocking(move || {
        let path = std::path::PathBuf::from(match src.strip_prefix("wiki:") {
            Some(t) => t.trim_start_matches('!').to_owned(),
            None => md::percent_decode(&src),
        });
        let folder = from.and_then(|f| Some(root.join(&f).parent()?.to_owned()));
        folder
            .into_iter()
            .chain([root.clone(), root.join("attachments")])
            .map(|dir| dir.join(&path))
            .find(|p| p.is_file())
            .or_else(|| walk_find(&root, path.file_name()?))
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .ok()
    .flatten()
}

fn media(
    from: Option<String>,
    src: String,
    alt: String,
    room: impl Fn() -> f32 + Copy + 'static,
    selected: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    let store = store();
    let video_file = md::media(&src) == Some(Media::Video);
    let (caption, asked) = md::media_width(&alt);
    let name = src.rsplit(['/', '!']).next().unwrap_or(&src);
    let name = stored(md::percent_decode(name));
    let label = SharedString::from(if caption.is_empty() {
        name.get()
    } else {
        caption.to_owned()
    });
    // Where it is, `None` while looked for; its size once known.
    let found = signal(is_url(&src).then(|| Some(src.clone())));
    let natural = signal(None::<(f32, f32)>);
    let failed = signal(false);
    if found.get_untracked().is_none() {
        spawn(async move { found.set(Some(find(store, from, src).await)) });
    }
    let measured = move |s: Size<DevicePixels>| {
        if s.width.0 > 0 && s.height.0 > 0 {
            natural.set(Some((s.width.0 as f32, s.height.0 as f32)));
        }
    };
    let shape = move || natural.get().unwrap_or((640.0, 360.0));
    let width = move || {
        let (w, h) = shape();
        px(asked.unwrap_or(w.min(MAX_HEIGHT * w / h)).min(room()))
    };
    dynamic(move || {
        let at = found.get();
        if failed.get() || at == Some(None) {
            return missing(store, name.get(), at.flatten()).into_element();
        }
        let shown = at.flatten().map(|at| {
            if video_file {
                video(at)
                    .controls(true)
                    .paused(true)
                    .on_load(move |v: &VideoInfo| measured(v.size))
                    .on_error(move |_: &str| failed.set(true))
                    .label(label.clone())
                    .size_full()
                    .into_element()
            } else {
                image(at)
                    .object_fit(nsh_core::ResizeMode::Contain)
                    .fade_duration(150.0)
                    .on_load(move |s: &Size<DevicePixels>| measured(*s))
                    .on_error(move |_: &str| failed.set(true))
                    .label(label.clone())
                    .size_full()
                    .into_element()
            }
        });
        // Two boxes: the height follows the width the outer one ends up
        // with, not the one it asked for.
        view()
            .test_id(if video_file {
                "note-video"
            } else {
                "note-image"
            })
            .w(width)
            .max_w(relative(1.0))
            .child(
                view()
                    .w_full()
                    .aspect_ratio(move || shape().0 / shape().1)
                    .rounded(move || theme().radius)
                    .overflow_hidden()
                    .bg(move || theme().muted)
                    .children(shown)
                    // Over the picture: a border of its box would take room.
                    .child(
                        view()
                            .absolute()
                            .inset_0()
                            .pointer_events(PointerEvents::None)
                            .rounded(move || theme().radius)
                            .border_2()
                            .border_color(move || {
                                if selected() {
                                    theme().primary
                                } else {
                                    theme().primary.opacity(0.0)
                                }
                            }),
                    ),
            )
            .into_element()
    })
}

/// In place of one that is not there, or that the system cannot show.
fn missing(store: Store, name: String, at: Option<String>) -> impl IntoElement {
    let there = at.is_some();
    let says = if there {
        tf!("Không hiện được “{name}”.", name = name)
    } else {
        tf!("Không thấy tệp “{name}”.", name = name)
    };
    view()
        .test_id("note-media-missing")
        .flex_row()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .child(
            ui::icon(ui::Icon::Warning)
                .size(px(16.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(ui::muted(says))
        .children(at.map(|at| {
            ui::btn(
                tr("Mở bằng app khác"),
                Variant::Ghost,
                ui::Size::Sm,
                move || {
                    let url = if is_url(&at) {
                        at.clone()
                    } else {
                        nsh_core::platform::clipboard::file_url(&at)
                    };
                    store.spawn(async move {
                        let _ = open_url(url).await;
                    });
                },
            )
        }))
}
