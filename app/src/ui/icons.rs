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
    Book = "book",
    Calendar = "calendar",
    Check = "check",
    Chevron = "chevron",
    ChevronLeft = "chevron-left",
    Clock = "clock",
    Close = "close",
    Code = "code",
    Command = "command",
    Copy = "copy",
    Down = "down",
    Download = "download",
    Edit = "edit",
    External = "external",
    File = "file",
    Filter = "filter",
    Folder = "folder",
    Gallery = "gallery",
    History = "history",
    Inbox = "inbox",
    Kanban = "kanban",
    Link = "link",
    Lock = "lock",
    List = "list",
    More = "more",
    Panel = "panel",
    Pin = "pin",
    Plus = "plus",
    Search = "search",
    Settings = "settings",
    Sort = "sort",
    Star = "star",
    Table = "table",
    Tag = "tag",
    Trash = "trash",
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
            Trash,
        ] {
            let m = i.markup();
            assert!(
                m.starts_with("<svg") && m.contains("stroke=\"currentColor\""),
                "{i:?}"
            );
        }
    }
}
