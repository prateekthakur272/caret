use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::RADIUS;
use crate::ui::theme::AppTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A checkbox drawn as `[x] on` / `[ ] off`.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    on: bool,
    theme: AppTheme,
    on_click: Option<ClickHandler>,
}

impl Toggle {
    pub fn new(id: impl Into<ElementId>, on: bool, theme: AppTheme) -> Self {
        Self { id: id.into(), on, theme, on_click: None }
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        div()
            .id(self.id)
            .flex_shrink_0()
            // Fixed width, so switching state does not move anything.
            .w(px(64.0))
            .px(px(6.0))
            .rounded(px(RADIUS))
            .text_size(px(12.0))
            .text_color(if self.on { t.success } else { t.text_dim })
            .cursor_pointer()
            .hover(move |s| s.bg(t.surface_hover))
            .child(if self.on { "[x] on" } else { "[ ] off" })
            .when_some(self.on_click, |el, f| el.on_click(f))
    }
}
