use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::RADIUS;
use crate::ui::theme::AppTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

enum Segment {
    Option {
        id: ElementId,
        label: SharedString,
        selected: bool,
        on_click: ClickHandler,
    },
    /// Read-only text, such as the number in a stepper.
    Value(SharedString),
}

/// Joined choices in one frame. Also serves as a stepper.
#[derive(IntoElement)]
pub struct Segmented {
    theme: AppTheme,
    segments: Vec<Segment>,
}

impl Segmented {
    pub fn new(theme: AppTheme) -> Self {
        Self { theme, segments: Vec::new() }
    }

    pub fn option(
        mut self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.segments.push(Segment::Option {
            id: id.into(),
            label: label.into(),
            selected,
            on_click: Box::new(on_click),
        });
        self
    }

    pub fn value(mut self, text: impl Into<SharedString>) -> Self {
        self.segments.push(Segment::Value(text.into()));
        self
    }
}

impl RenderOnce for Segmented {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        let mut group = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(t.border)
            .text_size(px(11.5));

        for (index, segment) in self.segments.into_iter().enumerate() {
            let cell = div()
                .flex()
                .justify_center()
                .min_w(px(28.0))
                .px(px(10.0))
                .py(px(2.0))
                .border_color(t.border);
            let cell = if index > 0 { cell.border_l_1() } else { cell };

            group = match segment {
                Segment::Value(text) => group.child(cell.text_color(t.text).child(text)),
                Segment::Option { id, label, selected, on_click } => {
                    let cell = cell.id(id).cursor_pointer().child(label).on_click(on_click);
                    group.child(if selected {
                        cell.bg(t.text).text_color(t.canvas_bg)
                    } else {
                        cell.text_color(t.text_muted)
                            .hover(move |s| s.bg(t.surface_hover).text_color(t.text))
                    })
                }
            };
        }
        group
    }
}
