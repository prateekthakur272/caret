use gpui::{
    App, AppContext, ClickEvent, Context, ElementId, Hsla, InteractiveElement, IntoElement,
    ParentElement, Render, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px, transparent_black,
};

use super::{Kbd, RADIUS, SHORTCUT_FONT};
use crate::ui::icons::Icon;
use crate::ui::theme::AppTheme;

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Variant {
    /// Outlined, raised surface.
    #[default]
    Default,
    /// Accent fill. One per surface.
    Primary,
    /// No chrome until hovered.
    Ghost,
    /// Destructive action.
    Danger,
}

/// Hover label for buttons that show only an icon.
struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
    theme: AppTheme,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(self.theme.border)
            .bg(self.theme.surface_bg)
            .text_size(px(11.0))
            .text_color(self.theme.text)
            .child(self.text.clone())
            .children(
                self.shortcut
                    .clone()
                    .map(|keys| Kbd::new(keys, self.theme)),
            )
    }
}

enum Content {
    Text(SharedString),
    Icon(Icon),
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    content: Content,
    /// Colour of an icon, when it should differ from the button's text colour.
    tint: Option<Hsla>,
    tooltip: Option<SharedString>,
    theme: AppTheme,
    variant: Variant,
    shortcut: Option<SharedString>,
    selected: bool,
    shortcut_label: bool,
    large: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, theme: AppTheme) -> Self {
        Self {
            id: id.into(),
            content: Content::Text(label.into()),
            tint: None,
            tooltip: None,
            theme,
            variant: Variant::Default,
            shortcut: None,
            selected: false,
            shortcut_label: false,
            large: false,
            on_click: None,
        }
    }

    /// A square, borderless button.
    pub fn icon(id: impl Into<ElementId>, icon: Icon, theme: AppTheme) -> Self {
        let mut button = Self::new(id, "", theme).ghost();
        button.content = Content::Icon(icon);
        button
    }

    /// Hover text, for buttons whose icon needs naming.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn tint(mut self, color: Hsla) -> Self {
        self.tint = Some(color);
        self
    }

    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }

    pub fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self
    }

    pub fn danger(mut self) -> Self {
        self.variant = Variant::Danger;
        self
    }

    /// A toolbar-sized icon button.
    pub fn large(mut self) -> Self {
        self.large = true;
        self
    }

    /// The label is itself a key combination, such as `⌘⇧P`.
    pub fn shortcut_label(mut self) -> Self {
        self.shortcut_label = true;
        self
    }

    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// Marks a button that toggles something currently open.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = self.theme;
        let clear = transparent_black();
        let (mut bg, border, mut fg) = match self.variant {
            Variant::Default => (t.surface_bg, t.border, t.text),
            Variant::Primary => (t.accent, t.accent, t.canvas_bg),
            Variant::Ghost => (clear, clear, t.text_muted),
            Variant::Danger => (clear, t.danger.opacity(0.45), t.danger),
        };
        if self.selected {
            bg = t.surface_active;
            fg = t.accent;
        }
        let variant = self.variant;
        let icon_only = matches!(self.content, Content::Icon(_));
        let (cap_keys, tip_keys) = if icon_only {
            (None, self.shortcut)
        } else {
            (self.shortcut, None)
        };
        let icon_size = if self.large { 16.0 } else { 14.0 };

        div()
            .id(self.id)
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .map(|el| match self.content {
                Content::Text(_) => el.px(px(10.0)).py(px(2.0)),
                Content::Icon(_) if self.large => el.w(px(30.0)).h(px(28.0)),
                Content::Icon(_) => el.w(px(24.0)).h(px(20.0)),
            })
            .rounded(px(RADIUS))
            .border_1()
            .border_color(border)
            .bg(bg)
            .text_size(px(11.5))
            .when(self.shortcut_label, |el| el.font_family(SHORTCUT_FONT))
            .text_color(fg)
            .cursor_pointer()
            .hover(move |s| match variant {
                Variant::Primary => s.opacity(0.88),
                Variant::Danger => s.bg(t.danger.opacity(0.14)),
                Variant::Default => s.bg(t.surface_hover).border_color(t.text_dim),
                Variant::Ghost => s.bg(t.surface_hover).text_color(t.text),
            })
            .map(|el| match self.content {
                Content::Text(label) => el.child(label),
                Content::Icon(icon) => el.child(icon.view(icon_size, self.tint.unwrap_or(fg))),
            })
            .when_some(cap_keys, |el, keys| {
                let cap = if variant == Variant::Primary {
                    AppTheme {
                        border: t.canvas_bg.opacity(0.45),
                        text_muted: t.canvas_bg,
                        ..t
                    }
                } else {
                    t
                };
                el.child(Kbd::new(keys, cap))
            })
            .when_some(self.tooltip, |el, text| {
                el.tooltip(move |_, cx| {
                    let text = text.clone();
                    let shortcut = tip_keys.clone();
                    cx.new(|_| Tooltip {
                        text,
                        shortcut,
                        theme: t,
                    })
                    .into()
                })
            })
            .when_some(self.on_click, |el, f| el.on_click(f))
    }
}
