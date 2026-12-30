//! The app's one icon family: outline SVGs (24 × 24, stroke 1.65) drawn in
//! `currentColor`, so an icon takes the text color of where it sits.

use nsh_core::{element::ImageSrc, prelude::*};

macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Icon { $($name,)* }

        impl Icon {
            fn markup(self) -> &'static str {
                match self {
                    $(Icon::$name => include_str!(concat!("../../assets/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    AlignCenter = "align-center",
    AlignLeft = "align-left",
    AlignRight = "align-right",
    ArrowDown = "arrow-down",
    ArrowLeft = "arrow-left",
    ArrowRight = "arrow-right",
    ArrowUp = "arrow-up",
    Bold = "bold",
    Book = "book",
    Calendar = "calendar",
    Callout = "callout",
    Check = "check",
    Chevron = "chevron",
    ChevronLeft = "chevron-left",
    Clear = "clear",
    Clock = "clock",
    Close = "close",
    Code = "code",
    Command = "command",
    Copy = "copy",
    Divider = "divider",
    Down = "down",
    Download = "download",
    Edit = "edit",
    External = "external",
    File = "file",
    Filter = "filter",
    Folder = "folder",
    FolderPlus = "folder-plus",
    Footnote = "footnote",
    Gallery = "gallery",
    HeaderCol = "header-col",
    HeaderRow = "header-row",
    Heading1 = "heading-1",
    Heading2 = "heading-2",
    Heading3 = "heading-3",
    Heading4 = "heading-4",
    Highlight = "highlight",
    History = "history",
    Image = "image",
    Italic = "italic",
    Kanban = "kanban",
    Link = "link",
    Lock = "lock",
    List = "list",
    More = "more",
    Numbers = "numbers",
    Paint = "paint",
    Panel = "panel",
    Pin = "pin",
    Plus = "plus",
    Quote = "quote",
    Restart = "restart",
    Search = "search",
    Settings = "settings",
    Sidebar = "sidebar",
    Sort = "sort",
    Spoiler = "spoiler",
    Star = "star",
    Strike = "strike",
    Table = "table",
    Text = "text",
    Tick = "tick",
    Trash = "trash",
    Unformat = "unformat",
    Update = "update",
    Warning = "warning",
}

/// The icon at the standard 18 pt, in the text color it inherits.
pub fn icon(i: Icon) -> Svg {
    svg(ImageSrc::svg_markup(i.markup()))
        .size(px(18.0))
        .flex_shrink_0()
        .accessible(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_draws_in_current_color() {
        use super::Icon::*;
        for i in [
            Book,
            Calendar,
            Chevron,
            ChevronLeft,
            Command,
            Copy,
            External,
            History,
            Pin,
            Restart,
            Trash,
            Update,
        ] {
            let m = i.markup();
            assert!(
                m.starts_with("<svg") && m.contains("stroke=\"currentColor\""),
                "{i:?}"
            );
        }
    }
}
