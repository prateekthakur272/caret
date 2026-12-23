use gpui::{
    AnyElement, App, ClickEvent, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, transparent_black,
};

use crate::ui::icons::Icon;
use crate::ui::theme::AppTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// The one selectable row used by sidebars, menus, palettes and lists.
///
/// Selection is always the same: tinted background plus an accent bar on the left.
#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    theme: AppTheme,
    label: AnyElement,
    leading: Option<AnyElement>,
    glyph_width: f32,
    detail: Option<AnyElement>,
    trailing: Vec<AnyElement>,
    selected: bool,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl ListRow {
    pub fn new(id: impl Into<ElementId>, label: impl IntoElement, theme: AppTheme) -> Self {
        Self {
            id: id.into(),
            theme,
            label: label.into_any_element(),
            leading: None,
            glyph_width: 14.0,
            detail: None,
            trailing: Vec::new(),
            selected: false,
            on_click: None,
            on_hover: None,
        }
    }

    /// Leading status character or short word.
    pub fn glyph(mut self, glyph: impl Into<SharedString>, color: Hsla) -> Self {
        self.leading = Some(div().text_color(color).child(glyph.into()).into_any_element());
        self
    }

    /// Leading icon.
    pub fn icon(mut self, icon: Icon, color: Hsla) -> Self {
        self.leading = Some(icon.view(14.0, color).into_any_element());
        self
    }

    /// Widen the glyph column when it holds a short word.
    pub fn glyph_width(mut self, width: f32) -> Self {
        self.glyph_width = width;
        self
    }

    /// Second line under the label.
    pub fn detail(mut self, detail: impl IntoElement) -> Self {
        self.detail = Some(detail.into_any_element());
        self
    }

    /// Right-aligned metadata, shortcut or action. May be called repeatedly.
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    /// Right-aligned dim text.
    pub fn meta(self, text: impl Into<SharedString>) -> Self {
        let color = self.theme.text_dim;
        self.trailing(div().text_size(px(10.0)).text_color(color).child(text.into()))
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub fn on_hover(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(f));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        let selected = self.selected;
        let clickable = self.on_click.is_some();

        div()
            .id(self.id)
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(3.0))
            // One height whether or not the row carries a shortcut or a button.
            .min_h(px(27.0))
            .border_l_2()
            .border_color(if selected { t.accent } else { transparent_black() })
            .bg(if selected { t.surface_active } else { transparent_black() })
            .text_size(px(12.0))
            .text_color(t.text)
            .when(!selected, |el| el.hover(move |s| s.bg(t.surface_hover)))
            .when(clickable, |el| el.cursor_pointer())
            .when_some(self.leading, |el, leading| {
                el.child(
                    div()
                        .flex()
                        .w(px(self.glyph_width))
                        .flex_shrink_0()
                        .child(leading),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(div().w_full().overflow_hidden().whitespace_nowrap().child(self.label))
                    .when_some(self.detail, |el, detail| el.child(detail)),
            )
            .children(self.trailing)
            .when_some(self.on_click, |el, f| el.on_click(f))
            .when_some(self.on_hover, |el, f| el.on_hover(f))
    }
}
