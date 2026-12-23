use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px};

use super::{RADIUS, SHORTCUT_FONT};
use crate::ui::theme::AppTheme;

/// A keyboard shortcut cap.
#[derive(IntoElement)]
pub struct Kbd {
    keys: SharedString,
    theme: AppTheme,
}

impl Kbd {
    pub fn new(keys: impl Into<SharedString>, theme: AppTheme) -> Self {
        Self { keys: keys.into(), theme }
    }
}

impl RenderOnce for Kbd {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .font_family(SHORTCUT_FONT)
            .px(px(5.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_b_2()
            .border_color(self.theme.border)
            .text_size(px(10.0))
            .text_color(self.theme.text_muted)
            .child(self.keys)
    }
}
