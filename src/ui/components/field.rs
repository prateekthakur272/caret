use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

use super::RADIUS;
use crate::ui::theme::AppTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A single-line input frame. The owner renders the text and caret as `content`.
#[derive(IntoElement)]
pub struct Field {
    id: ElementId,
    content: AnyElement,
    theme: AppTheme,
    label: Option<SharedString>,
    focused: bool,
    on_click: Option<ClickHandler>,
}

impl Field {
    pub fn new(id: impl Into<ElementId>, content: impl IntoElement, theme: AppTheme) -> Self {
        Self {
            id: id.into(),
            content: content.into_any_element(),
            theme,
            label: None,
            focused: false,
            on_click: None,
        }
    }

    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        let frame = div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .min_w_0()
            .h(px(28.0))
            .gap(px(8.0))
            .px(px(8.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(if self.focused { t.accent } else { t.border })
            .bg(t.chrome_bg)
            .text_size(px(12.0))
            .cursor_text()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(if self.focused { t.accent } else { t.text_dim })
                    .child("❯"),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().child(self.content))
            .when_some(self.on_click, |el, f| el.on_click(f));

        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(3.0))
            .when_some(self.label, |el, label| {
                el.child(div().text_size(px(10.5)).text_color(t.text_muted).child(label))
            })
            .child(frame)
    }
}
