//! Custom GPUI [`Element`] (`TerminalElement`) for high-FPS cell grid rendering.
//!
//! Batches contiguous background runs into single GPU quads and shapes each visible
//! row as a single `ShapedLine` with coalesced `TextRun`s.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Bounds, Element, ElementId, Font, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, LayoutId, Pixels, Point, ShapedLine, StrikethroughStyle,
    Style, TextRun, UnderlineStyle, Window, fill, point, px, rgb, size,
};

use crate::engine::{CommandHighlighter, CursorShape, GridSnapshot, RenderColor, TerminalSize, TokenKind};

/// Layout metrics shared back to [`TerminalSession`] after each layout pass.
#[derive(Debug, Clone, Copy)]
pub struct CellMetrics {
    pub cell_width: Pixels,
    pub cell_height: Pixels,
    pub cols: u16,
    pub rows: u16,
    pub pane_origin: Point<Pixels>,
    pub pane_size: gpui::Size<Pixels>,
    /// Cursor top-left in **pane-local** coordinates (relative to the pane container).
    pub cursor_origin: Point<Pixels>,
}

/// Clickable `Copy` button region for a single command output block.
#[derive(Debug, Clone)]
pub struct CopyBlockRegion {
    /// Button bounds in window coordinates (matches `MouseDownEvent::position`).
    pub bounds: Bounds<Pixels>,
    /// Extracted plain-text output of the command block.
    pub text: String,
}

/// Custom element that paints a [`GridSnapshot`] onto the GPU canvas.
pub struct TerminalElement {
    snapshot: GridSnapshot,
    font_family: String,
    font_size: f32,
    line_height: f32,
    padding_x: f32,
    padding_y: f32,
    ghost_text: Option<String>,
    cursor_visible: bool,
    metrics_out: Rc<Cell<Option<CellMetrics>>>,
    copy_regions_out: Rc<RefCell<Vec<CopyBlockRegion>>>,
    on_resize: Rc<dyn Fn(TerminalSize)>,
}

impl TerminalElement {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        snapshot: GridSnapshot,
        font_family: String,
        font_size: f32,
        line_height: f32,
        padding_x: f32,
        padding_y: f32,
        ghost_text: Option<String>,
        cursor_visible: bool,
        metrics_out: Rc<Cell<Option<CellMetrics>>>,
        copy_regions_out: Rc<RefCell<Vec<CopyBlockRegion>>>,
        on_resize: Rc<dyn Fn(TerminalSize)>,
    ) -> Self {
        Self {
            snapshot,
            font_family,
            font_size,
            line_height,
            padding_x,
            padding_y,
            ghost_text,
            cursor_visible,
            metrics_out,
            copy_regions_out,
            on_resize,
        }
    }

    fn base_font(&self) -> Font {
        Font {
            family: self.font_family.clone().into(),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        }
    }

    fn measure_cell(&self, window: &Window) -> (Pixels, Pixels) {
        let font = self.base_font();
        let font_size = px(self.font_size);
        let run = TextRun {
            len: 1,
            font,
            color: hsla_from_rgb(self.snapshot.default_fg),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line("M".into(), font_size, &[run], None);
        let cell_width = shaped.width.max(px(6.0));
        let cell_height = px((self.font_size * self.line_height).round().max(10.0));
        (cell_width, cell_height)
    }
}

/// Prepaint payload holding computed cell metrics and shaped rows.
pub struct TerminalPrepaint {
    cell_width: Pixels,
    cell_height: Pixels,
    shaped_rows: Vec<ShapedLine>,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let (cell_width, cell_height) = self.measure_cell(window);
        let inner_w = (f32::from(bounds.size.width) - self.padding_x * 2.0).max(1.0);
        let inner_h = (f32::from(bounds.size.height) - self.padding_y * 2.0).max(1.0);
        let cols = (inner_w / f32::from(cell_width)).floor().max(1.0) as u16;
        let rows = (inner_h / f32::from(cell_height)).floor().max(1.0) as u16;

        // Popover is rendered inside the pane's `relative()` container, so use pane-local coords.
        let cursor_origin = point(
            px(self.padding_x) + cell_width * (self.snapshot.cursor.col as f32),
            px(self.padding_y) + cell_height * (self.snapshot.cursor.row as f32),
        );

        self.metrics_out.set(Some(CellMetrics {
            cell_width,
            cell_height,
            cols,
            rows,
            pane_origin: bounds.origin,
            pane_size: bounds.size,
            cursor_origin,
        }));

        if cols as usize != self.snapshot.cols || rows as usize != self.snapshot.rows {
            (self.on_resize)(TerminalSize {
                cols,
                rows,
                pixel_width: inner_w as u16,
                pixel_height: inner_h as u16,
            });
        }

        let font_size = px(self.font_size);
        let base_font = self.base_font();
        let snap = &self.snapshot;
        let mut shaped_rows = Vec::with_capacity(snap.rows);

        for row in 0..snap.rows {
            let row_start = row * snap.cols;
            let row_cells = &snap.cells[row_start..row_start + snap.cols];

            // Trim trailing blank default cells to avoid shaping unnecessary whitespace.
            let last_non_blank = row_cells
                .iter()
                .rposition(|c| c.c != ' ' || c.underline || c.strikethrough)
                .map(|i| i + 1)
                .unwrap_or(0);

            if last_non_blank == 0 {
                shaped_rows.push(window.text_system().shape_line(
                    "".into(),
                    font_size,
                    &[],
                    None,
                ));
                continue;
            }

            let mut text = String::with_capacity(last_non_blank);
            let mut cell_is_default_fg: Vec<bool> = Vec::with_capacity(last_non_blank);
            let mut runs: Vec<TextRun> = Vec::with_capacity(16);

            // Build row plain text once when highlighting is active (skipped in TUI alt screen).
            let row_text = if !snap.alternate_screen {
                let mut s = String::with_capacity(last_non_blank);
                for cell in &row_cells[..last_non_blank] {
                    if cell.wide_spacer {
                        continue;
                    }
                    let ch = if cell.c == '\n' || cell.c == '\r' || cell.c == '\0' {
                        ' '
                    } else {
                        cell.c
                    };
                    s.push(ch);
                }
                Some(s)
            } else {
                None
            };
            let hl_colors = row_text
                .as_deref()
                .map(compute_row_highlights)
                .unwrap_or_default();

            let mut byte_pos = 0usize;
            for cell in &row_cells[..last_non_blank] {
                if cell.wide_spacer {
                    continue;
                }
                let ch = if cell.c == '\n' || cell.c == '\r' || cell.c == '\0' {
                    ' '
                } else {
                    cell.c
                };
                let ch_len = ch.len_utf8();
                text.push(ch);
                let is_default = !cell.selected && cell.fg == snap.default_fg;
                cell_is_default_fg.push(is_default);

                let color = if cell.selected {
                    hsla_from_rgb(snap.default_fg)
                } else if is_default
                    && let Some(override_rgb) = hl_colors.get(byte_pos).copied().flatten()
                {
                    rgb(override_rgb).into()
                } else {
                    hsla_from_rgb(cell.fg)
                };
                byte_pos += ch_len;
                let weight = if cell.bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                };
                let style = if cell.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                };
                let underline = cell.underline.then_some(UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(color),
                    wavy: false,
                });
                let strikethrough = cell.strikethrough.then_some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(color),
                });

                let can_merge = runs.last().is_some_and(|r| {
                    r.color == color
                        && r.font.weight == weight
                        && r.font.style == style
                        && r.underline == underline
                        && r.strikethrough == strikethrough
                });

                if can_merge {
                    if let Some(last) = runs.last_mut() {
                        last.len += ch_len;
                    }
                } else {
                    let mut font = base_font.clone();
                    font.weight = weight;
                    font.style = style;
                    runs.push(TextRun {
                        len: ch_len,
                        font,
                        color,
                        background_color: None,
                        underline,
                        strikethrough,
                    });
                }
            }

            shaped_rows.push(window.text_system().shape_line(
                text.into(),
                font_size,
                &runs,
                None,
            ));
        }

        TerminalPrepaint {
            cell_width,
            cell_height,
            shaped_rows,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let snap = &self.snapshot;
        let origin_x = bounds.origin.x + px(self.padding_x);
        let origin_y = bounds.origin.y + px(self.padding_y);
        let cw = prepaint.cell_width;
        let ch = prepaint.cell_height;

        // 1. Terminal canvas background
        window.paint_quad(fill(bounds, hsla_from_rgb(snap.default_bg)));

        // 2. Batched non-default cell background quads & selection highlights
        for row in 0..snap.rows {
            let row_start = row * snap.cols;
            let row_cells = &snap.cells[row_start..row_start + snap.cols];
            let y = origin_y + ch * (row as f32);

            let mut col = 0;
            while col < snap.cols {
                let cell = &row_cells[col];
                let effective_bg = if cell.selected {
                    snap.selection_color
                } else {
                    cell.bg
                };
                if effective_bg == snap.default_bg {
                    col += 1;
                    continue;
                }
                let run_start = col;
                col += 1;
                while col < snap.cols {
                    let next = &row_cells[col];
                    let next_bg = if next.selected {
                        snap.selection_color
                    } else {
                        next.bg
                    };
                    if next_bg != effective_bg {
                        break;
                    }
                    col += 1;
                }
                let is_caret_path_pill = effective_bg.to_u32() == 0x303030;
                let is_caret_git_pill = effective_bg.to_u32() == 0x5f005f;
                let is_selected_run = row_cells[run_start].selected;

                let bg_u32 = snap.default_bg.to_u32();
                let luma = 0.299 * (((bg_u32 >> 16) & 0xff) as f32)
                    + 0.587 * (((bg_u32 >> 8) & 0xff) as f32)
                    + 0.114 * ((bg_u32 & 0xff) as f32);
                let is_light_bg = luma > 140.0;

                if !is_selected_run && (is_caret_path_pill || is_caret_git_pill) {
                    // Subtle 1px divider centered in the breathing row above each prompt block.
                    if is_caret_path_pill && run_start == 0 && row > 0 && !snap.alternate_screen {
                        let divider_w = (bounds.size.width - px(self.padding_x * 2.0)).max(px(0.0));
                        let divider_bounds = Bounds::new(
                            point(origin_x, y - ch * 0.5),
                            size(divider_w, px(1.0)),
                        );
                        let div_color = if is_light_bg {
                            rgb(0xd6ceb8)
                        } else {
                            rgb(0x1f252e)
                        };
                        window.paint_quad(fill(divider_bounds, div_color));
                    }

                    let inset_y = px(0.5);
                    let extra_x = if is_caret_git_pill { px(5.0) } else { px(3.0) };
                    let pill_h = (ch - inset_y * 2.0).max(px(6.0));
                    let quad_bounds = Bounds::new(
                        point(origin_x + cw * (run_start as f32) - extra_x, y + inset_y),
                        size(cw * ((col - run_start) as f32) + extra_x * 2.0, pill_h),
                    );
                    let (fill_c, border_c) = if is_light_bg {
                        if is_caret_path_pill {
                            (rgb(0xe8e1cf), rgb(0xd0c7b0))
                        } else {
                            (rgb(0xeadfee), rgb(0xcbb9d6))
                        }
                    } else if is_caret_path_pill {
                        (rgb(0x21262d), rgb(0x30363d))
                    } else {
                        (rgb(0x251d33), rgb(0x533f7a))
                    };
                    let mut quad = fill(quad_bounds, fill_c);
                    quad.corner_radii = gpui::Corners::all(pill_h * 0.5);
                    quad.border_widths = gpui::Edges::all(px(1.0));
                    quad.border_color = border_c.into();
                    window.paint_quad(quad);
                } else {
                    let quad_bounds = Bounds::new(
                        point(origin_x + cw * (run_start as f32), y),
                        size(cw * ((col - run_start) as f32), ch),
                    );
                    window.paint_quad(fill(quad_bounds, hsla_from_rgb(effective_bg)));
                }
            }
        }

        // 3. Shaped text rows
        for (row, shaped) in prepaint.shaped_rows.iter().enumerate() {
            if shaped.len() == 0 {
                continue;
            }
            let pos = point(origin_x, origin_y + ch * (row as f32));
            let _ = shaped.paint(pos, ch, gpui::TextAlign::Left, None, window, cx);
        }

        // 3.5. Per-command output `Copy` buttons (right-aligned on each command row with output)
        let mut regions = Vec::new();
        if !snap.alternate_screen {
            let cmd_blocks = extract_command_blocks(snap);
            let btn_w = px(48.0);
            let btn_h = (ch - px(3.0)).max(px(14.0));
            let btn_x = (bounds.origin.x + bounds.size.width - px(self.padding_x) - btn_w).max(origin_x);

            for (cmd_row, output_text) in cmd_blocks {
                let btn_y = origin_y + ch * (cmd_row as f32) + (ch - btn_h) * 0.5;
                let btn_bounds = Bounds::new(point(btn_x, btn_y), size(btn_w, btn_h));

                let mut btn_quad = fill(btn_bounds, rgb(0x21262d));
                btn_quad.corner_radii = gpui::Corners::all(px(5.0));
                btn_quad.border_widths = gpui::Edges::all(px(1.0));
                btn_quad.border_color = rgb(0x30363d).into();
                window.paint_quad(btn_quad);

                let label = "Copy";
                let label_size = px(10.5);
                let run = TextRun {
                    len: label.len(),
                    font: self.base_font(),
                    color: rgb(0x8b949e).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped_label = window.text_system().shape_line(
                    label.into(),
                    label_size,
                    &[run],
                    None,
                );
                let lx = btn_x + (btn_w - shaped_label.width) * 0.5;
                let _ = shaped_label.paint(point(lx, btn_y), btn_h, gpui::TextAlign::Left, None, window, cx);

                regions.push(CopyBlockRegion {
                    bounds: btn_bounds,
                    text: output_text,
                });
            }
        }
        *self.copy_regions_out.borrow_mut() = regions;

        // 4. Inline ghost text right after the cursor
        if let Some(ghost) = &self.ghost_text
            && !ghost.is_empty()
        {
            let ghost_color: Hsla = rgb(0x6e7681).into();
            let run = TextRun {
                len: ghost.len(),
                font: self.base_font(),
                color: ghost_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped_ghost = window.text_system().shape_line(
                ghost.clone().into(),
                px(self.font_size),
                &[run],
                None,
            );
            let gx = origin_x + cw * (snap.cursor.col as f32);
            let gy = origin_y + ch * (snap.cursor.row as f32);
            let _ = shaped_ghost.paint(point(gx, gy), ch, gpui::TextAlign::Left, None, window, cx);
        }

        // 5. Cursor
        if self.cursor_visible && snap.cursor.shape != CursorShape::Hidden {
            let cx_pos = origin_x + cw * (snap.cursor.col as f32);
            let cy_pos = origin_y + ch * (snap.cursor.row as f32);
            let cursor_hsla = hsla_from_rgb(snap.cursor_color);

            match snap.cursor.shape {
                CursorShape::Beam => {
                    let b = Bounds::new(point(cx_pos, cy_pos), size(px(2.0), ch));
                    window.paint_quad(fill(b, cursor_hsla));
                }
                CursorShape::Underline => {
                    let b = Bounds::new(point(cx_pos, cy_pos + ch - px(2.0)), size(cw, px(2.0)));
                    window.paint_quad(fill(b, cursor_hsla));
                }
                CursorShape::Block => {
                    let mut semi = cursor_hsla;
                    semi.a = 0.55;
                    let b = Bounds::new(point(cx_pos, cy_pos), size(cw, ch));
                    window.paint_quad(fill(b, semi));
                }
                CursorShape::HollowBlock => {
                    let b = Bounds::new(point(cx_pos, cy_pos), size(cw, ch));
                    window.paint_quad(gpui::outline(b, cursor_hsla, gpui::BorderStyle::Solid));
                }
                CursorShape::Hidden => {}
            }
        }
    }
}

/// Convert a [`RenderColor`] to GPUI [`Hsla`].
pub fn hsla_from_rgb(c: RenderColor) -> Hsla {
    rgb(c.to_u32()).into()
}

thread_local! {
    static ROW_HIGHLIGHTER: RefCell<CommandHighlighter> = RefCell::new(CommandHighlighter::new());
}

/// Compute per-byte RGB highlight overrides for a visible terminal row.
///
/// - Prompt command lines (starting with `❯ `) are tokenized with `tree-sitter-bash`.
/// - Output lines receive lightweight semantic coloring (errors, warnings, success, URLs, diffs).
/// - Existing ANSI colors emitted by programs are never overridden by the caller.
fn compute_row_highlights(row: &str) -> Vec<Option<u32>> {
    let mut colors = vec![None; row.len()];

    // 1. Command line syntax highlighting via tree-sitter-bash
    if let Some(after) = row.strip_prefix("❯ ") {
        let offset = "❯ ".len();
        if !after.trim().is_empty() {
            ROW_HIGHLIGHTER.with(|hl| {
                let tokens = hl.borrow_mut().tokenize(after);
                for tok in tokens {
                    let c = match tok.kind {
                        TokenKind::Command => 0x79c0ff,       // sky blue
                        TokenKind::Flag => 0xd2a8ff,          // soft purple
                        TokenKind::StringLiteral => 0xa5d6ff, // ice blue
                        TokenKind::Operator | TokenKind::Redirect => 0xff7b72, // coral
                        TokenKind::Variable => 0xffa657,      // amber
                        TokenKind::Comment => 0x6e7681,       // muted slate
                        TokenKind::Argument => continue,
                    };
                    let start = (offset + tok.start).min(colors.len());
                    let end = (offset + tok.end).min(colors.len());
                    for slot in &mut colors[start..end] {
                        *slot = Some(c);
                    }
                }
            });
            return colors;
        }
        return colors;
    }

    // 2. Semantic output highlighting for plain (uncolored) lines
    let trimmed = row.trim_start();
    if trimmed.starts_with("@@ ") {
        fill_range(&mut colors, 0, row.len(), 0x79c0ff);
        return colors;
    }
    if trimmed.starts_with("+++ ") || trimmed.starts_with("+") && !trimmed.starts_with("++") {
        fill_range(&mut colors, 0, row.len(), 0x3fb950);
        return colors;
    }
    if trimmed.starts_with("--- ") || trimmed.starts_with("-") && !trimmed.starts_with("--") {
        fill_range(&mut colors, 0, row.len(), 0xff7b72);
        return colors;
    }

    let lower = row.to_ascii_lowercase();
    for (needle, color) in [
        ("error:", 0xff7b72),
        ("error[e", 0xff7b72),
        ("fatal:", 0xff7b72),
        ("panic", 0xff7b72),
        ("failed", 0xff7b72),
        ("exception", 0xff7b72),
        ("permission denied", 0xff7b72),
        ("command not found", 0xff7b72),
        ("no such file", 0xff7b72),
        ("warning:", 0xd29922),
        ("warn:", 0xd29922),
        ("deprecated", 0xd29922),
        ("passed", 0x3fb950),
        ("success", 0x3fb950),
        ("ok", 0x3fb950),
    ] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(needle) {
            let start = search_from + pos;
            let end = start + needle.len();
            // For very short tokens like "ok", require word boundaries.
            let left_ok = needle.len() > 3
                || start == 0
                || !lower.as_bytes()[start - 1].is_ascii_alphanumeric();
            let right_ok = needle.len() > 3
                || end == lower.len()
                || !lower.as_bytes()[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                fill_range(&mut colors, start, end, color);
            }
            search_from = end;
        }
    }

    // Highlight http:// and https:// URLs
    for scheme in ["https://", "http://"] {
        let mut search_from = 0;
        while let Some(pos) = row[search_from..].find(scheme) {
            let start = search_from + pos;
            let rest = &row[start..];
            let len = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '"' | '\'' | ',' | '>'))
                .unwrap_or(rest.len());
            fill_range(&mut colors, start, start + len, 0x58a6ff);
            search_from = start + len;
        }
    }

    colors
}

fn fill_range(colors: &mut [Option<u32>], start: usize, end: usize, color: u32) {
    let end = end.min(colors.len());
    for slot in &mut colors[start.min(end)..end] {
        if slot.is_none() {
            *slot = Some(color);
        }
    }
}

/// Extract `(command_row, output_text)` for each visible command block that has output.
fn extract_command_blocks(snap: &GridSnapshot) -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let is_pill_row = |row: usize| -> bool {
        let idx = row * snap.cols;
        snap.cells.get(idx).is_some_and(|c| c.bg.to_u32() == 0x303030)
    };
    let row_to_string = |row: usize| -> String {
        let start = row * snap.cols;
        let end = (start + snap.cols).min(snap.cells.len());
        let mut s = String::with_capacity(snap.cols);
        for cell in &snap.cells[start..end] {
            if cell.wide_spacer {
                continue;
            }
            s.push(if cell.c == '\0' { ' ' } else { cell.c });
        }
        s.trim_end().to_string()
    };

    let mut row = 0;
    while row < snap.rows {
        let line = row_to_string(row);
        if line.starts_with("❯ ") && line[("❯ ".len())..].trim().is_empty() == false {
            let cmd_row = row;
            let mut end_row = row + 1;
            while end_row < snap.rows {
                if is_pill_row(end_row) {
                    break;
                }
                end_row += 1;
            }
            // Don't attach a Copy button to an empty/still-unrun bottom prompt with no output.
            let mut out_lines: Vec<String> = ((cmd_row + 1)..end_row)
                .map(row_to_string)
                .collect();
            while out_lines.last().is_some_and(|l| l.is_empty()) {
                out_lines.pop();
            }
            while out_lines.first().is_some_and(|l| l.is_empty()) {
                out_lines.remove(0);
            }
            if !out_lines.is_empty() {
                blocks.push((cmd_row, out_lines.join("\n")));
            }
            row = end_row;
        } else {
            row += 1;
        }
    }
    blocks
}
