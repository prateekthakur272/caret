//! The UI icon set: SVGs on a shared 16px grid, embedded in the binary.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, SharedString, Styled, Svg, px, svg};

macro_rules! icons {
    ($($variant:ident => $name:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            const fn path(self) -> &'static str {
                match self {
                    $(Icon::$variant => concat!("icons/", $name, ".svg"),)*
                }
            }
        }

        const FILES: &[(&str, &[u8])] = &[
            $((
                concat!("icons/", $name, ".svg"),
                include_bytes!(concat!("../../assets/icons/", $name, ".svg")),
            ),)*
        ];
    };
}

icons! {
    Sidebar => "sidebar",
    Grid => "grid",
    SplitRight => "split-right",
    SplitDown => "split-down",
    Wrap => "wrap",
    ScrollTop => "scroll-top",
    ScrollEnd => "scroll-end",
    Copy => "copy",
    Clear => "clear",
    ZoomIn => "zoom-in",
    ZoomOut => "zoom-out",
    History => "history",
    Command => "command",
    Plus => "plus",
    Close => "close",
    Play => "play",
    Ssh => "ssh",
    Settings => "settings",
    Branch => "branch",
}

impl Icon {
    /// The icon at `size` pixels square. SVGs do not inherit text colour.
    pub fn view(self, size: f32, color: Hsla) -> Svg {
        svg()
            .path(self.path())
            .w(px(size))
            .h(px(size))
            .flex_shrink_0()
            .text_color(color)
    }
}

/// Serves the embedded icons to GPUI.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}
