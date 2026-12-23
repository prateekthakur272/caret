//! Cursor-anchored autocomplete popover and syntax-highlighted preview overlays.

use gpui::{IntoElement, ParentElement, Styled, div, px};

use crate::engine::{CommandHighlighter, Suggestion, SuggestionSource, TokenKind};
use crate::ui::components::{ListRow, RADIUS};
use crate::ui::theme::AppTheme;

/// Render a cursor-anchored autocomplete popover positioned in pane-local coordinates.
///
/// Aligns horizontally with the start of the active command input (`anchor_x`)
/// and flips above the cursor line when near the bottom of the pane.
#[allow(clippy::too_many_arguments)]
pub fn render_autocomplete_popover(
    suggestions: &[Suggestion],
    selected_index: usize,
    anchor_x: f32,
    cursor_y: f32,
    line_height: f32,
    pane_width: f32,
    pane_height: f32,
    font_family: &str,
    t: &AppTheme,
) -> Option<impl IntoElement> {
    if suggestions.is_empty() {
        return None;
    }

    let mut highlighter = CommandHighlighter::new();
    let max_items = suggestions.len().min(7);
    let est_height = (max_items as f32) * 24.0 + 10.0;
    let below_top = cursor_y + line_height + 2.0;
    let top = if below_top + est_height > pane_height && cursor_y > est_height + 4.0 {
        cursor_y - est_height - 2.0
    } else {
        below_top
    };
    let max_left = (pane_width - 300.0).max(8.0);
    let left = (anchor_x - 62.0).clamp(8.0, max_left);

    let mut list = div().flex().flex_col();

    for (idx, item) in suggestions.iter().take(max_items).enumerate() {
        let (tag_color, tag) = match item.source {
            SuggestionSource::History => (t.accent, "hist"),
            SuggestionSource::Filesystem => (t.success, "file"),
            SuggestionSource::Command => (t.warning, "cmd"),
            SuggestionSource::Script => (t.cyan, "script"),
            SuggestionSource::Ssh => (t.accent, "ssh"),
            SuggestionSource::Builtin => (t.git, "shell"),
        };

        let tokens = highlighter.tokenize(&item.text);
        let mut cmd_row = div()
            .flex()
            .flex_row()
            .items_center()
            .font_family(font_family.to_string())
            .text_size(px(12.0));

        if tokens.is_empty() {
            cmd_row = cmd_row.child(div().text_color(t.text).child(item.text.clone()));
        } else {
            let mut cursor = 0usize;
            for tok in tokens {
                if tok.start > cursor {
                    cmd_row = cmd_row.child(
                        div()
                            .text_color(t.text_muted)
                            .child(item.text[cursor..tok.start].to_string()),
                    );
                }
                let color = match tok.kind {
                    TokenKind::Command => t.accent,
                    TokenKind::Flag => t.git,
                    TokenKind::StringLiteral => t.success,
                    TokenKind::Operator | TokenKind::Redirect => t.danger,
                    TokenKind::Variable => t.warning,
                    TokenKind::Comment => t.text_dim,
                    TokenKind::Argument => t.text,
                };
                cmd_row = cmd_row.child(
                    div()
                        .text_color(color)
                        .child(item.text[tok.start..tok.end].to_string()),
                );
                cursor = tok.end;
            }
            if cursor < item.text.len() {
                cmd_row = cmd_row.child(
                    div()
                        .text_color(t.text)
                        .child(item.text[cursor..].to_string()),
                );
            }
        }

        let row = ListRow::new(("suggestion", idx), cmd_row, *t)
            .glyph(tag, tag_color)
            .glyph_width(44.0)
            .meta(item.detail.clone())
            .selected(idx == selected_index);

        list = list.child(row);
    }

    Some(
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .min_w(px(280.0))
            .max_w(px(540.0))
            .py(px(4.0))
            .rounded(px(RADIUS))
            .bg(t.surface_bg)
            .border_1()
            .border_color(t.border)
            .shadow_md()
            .child(list),
    )
}
