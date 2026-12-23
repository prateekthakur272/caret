use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

use super::RADIUS;
use crate::ui::theme::AppTheme;

/// A hairline frame with its title set into the top border, as in a TUI.
#[derive(IntoElement)]
pub struct Panel {
    title: SharedString,
    theme: AppTheme,
    children: Vec<AnyElement>,
}

impl Panel {
    pub fn new(title: impl Into<SharedString>, theme: AppTheme) -> Self {
        Self { title: title.into(), theme, children: Vec::new() }
    }
}

impl ParentElement for Panel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Panel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .mt(px(6.0))
            .px(px(10.0))
            .pt(px(14.0))
            .pb(px(10.0))
            .gap(px(8.0))
            .border_1()
            .border_color(t.border)
            .rounded(px(RADIUS))
            .child(
                div()
                    .absolute()
                    .top(px(-8.0))
                    .left(px(8.0))
                    .px(px(6.0))
                    // Masks the border behind the title.
                    .bg(t.canvas_bg)
                    .text_size(px(10.0))
                    .text_color(t.text_muted)
                    .child(self.title),
            )
            .children(self.children)
    }
}
