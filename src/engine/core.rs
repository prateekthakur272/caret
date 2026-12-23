//! Headless terminal emulation wrapper around `alacritty_terminal`.
//!
//! Tracks dirty generations, OSC 7 / OSC 133 semantic shell state, and builds compact
//! owned [`GridSnapshot`] frames so the GPU renderer can paint without holding locks.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{Config as TermConfig, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    Color, CursorShape as AlacrittyCursorShape, NamedColor, Processor, Rgb, StdSyncHandler,
};

use crate::engine::shell::{OscParser, PromptState, ShellEvent};
use crate::engine::storage::{CursorStyleConfig, ThemeConfig, parse_hex_color};
use crate::engine::transport::TerminalSize;

/// Concrete RGB color used in rendered grid snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RenderColor {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub const fn from_u32(rgb: u32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xff) as u8,
            g: ((rgb >> 8) & 0xff) as u8,
            b: (rgb & 0xff) as u8,
        }
    }

    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }
}

/// Cursor shape for rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Beam,
    Underline,
    Hidden,
}

/// Cursor state in a [`GridSnapshot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorSnapshot {
    pub col: usize,
    pub row: usize,
    pub shape: CursorShape,
}

/// A single resolved terminal cell ready for GPU painting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderCell {
    pub c: char,
    pub fg: RenderColor,
    pub bg: RenderColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub dim: bool,
    pub wide: bool,
    pub wide_spacer: bool,
    pub selected: bool,
}

/// Immutable, owned snapshot of the visible terminal grid.
#[derive(Debug, Clone)]
pub struct GridSnapshot {
    pub generation: u64,
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<RenderCell>,
    pub cursor: CursorSnapshot,
    pub default_fg: RenderColor,
    pub default_bg: RenderColor,
    pub cursor_color: RenderColor,
    pub selection_color: RenderColor,
    pub title: Option<String>,
    pub cwd: Option<PathBuf>,
    pub prompt_state: PromptState,
    pub display_offset: usize,
    pub alternate_screen: bool,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse_reporting: bool,
    pub dirty_rows: Vec<bool>,
}

/// Palette resolved from [`ThemeConfig`] for fast cell color lookup.
#[derive(Debug, Clone)]
pub struct ResolvedPalette {
    pub fg: RenderColor,
    pub bg: RenderColor,
    pub cursor: RenderColor,
    pub selection: RenderColor,
    pub ansi: [RenderColor; 16],
}

impl ResolvedPalette {
    pub fn from_theme(theme: &ThemeConfig) -> Self {
        let fg = parse_hex_color(&theme.foreground)
            .map(RenderColor::from_u32)
            .unwrap_or(RenderColor::new(0xe6, 0xed, 0xf3));
        let bg = parse_hex_color(&theme.background)
            .map(RenderColor::from_u32)
            .unwrap_or(RenderColor::new(0x0d, 0x11, 0x17));
        let cursor = parse_hex_color(&theme.cursor)
            .map(RenderColor::from_u32)
            .unwrap_or(RenderColor::new(0x58, 0xa6, 0xff));
        let selection = parse_hex_color(&theme.selection)
            .map(RenderColor::from_u32)
            .unwrap_or(RenderColor::new(0x26, 0x4f, 0x78));

        let fallback_ansi = [
            0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4,
            0x6e7681, 0xffa198, 0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xf0f6fc,
        ];
        let mut ansi = [fg; 16];
        for i in 0..16 {
            ansi[i] = parse_hex_color(&theme.ansi[i])
                .map(RenderColor::from_u32)
                .unwrap_or_else(|| RenderColor::from_u32(fallback_ansi[i]));
        }

        Self {
            fg,
            bg,
            cursor,
            selection,
            ansi,
        }
    }

    pub fn resolve(&self, color: Color, _is_fg: bool) -> RenderColor {
        match color {
            Color::Spec(Rgb { r, g, b }) => RenderColor::new(r, g, b),
            Color::Indexed(idx) => self.resolve_indexed(idx),
            Color::Named(named) => match named {
                NamedColor::Black => self.ansi[0],
                NamedColor::Red => self.ansi[1],
                NamedColor::Green => self.ansi[2],
                NamedColor::Yellow => self.ansi[3],
                NamedColor::Blue => self.ansi[4],
                NamedColor::Magenta => self.ansi[5],
                NamedColor::Cyan => self.ansi[6],
                NamedColor::White => self.ansi[7],
                NamedColor::BrightBlack => self.ansi[8],
                NamedColor::BrightRed => self.ansi[9],
                NamedColor::BrightGreen => self.ansi[10],
                NamedColor::BrightYellow => self.ansi[11],
                NamedColor::BrightBlue => self.ansi[12],
                NamedColor::BrightMagenta => self.ansi[13],
                NamedColor::BrightCyan => self.ansi[14],
                NamedColor::BrightWhite => self.ansi[15],
                NamedColor::Foreground | NamedColor::BrightForeground => self.fg,
                NamedColor::DimForeground => self.dim_color(self.fg),
                NamedColor::Background => self.bg,
                NamedColor::Cursor => self.cursor,
                NamedColor::DimBlack => self.dim_color(self.ansi[0]),
                NamedColor::DimRed => self.dim_color(self.ansi[1]),
                NamedColor::DimGreen => self.dim_color(self.ansi[2]),
                NamedColor::DimYellow => self.dim_color(self.ansi[3]),
                NamedColor::DimBlue => self.dim_color(self.ansi[4]),
                NamedColor::DimMagenta => self.dim_color(self.ansi[5]),
                NamedColor::DimCyan => self.dim_color(self.ansi[6]),
                NamedColor::DimWhite => self.dim_color(self.ansi[7]),
            },
        }
    }

    fn resolve_indexed(&self, idx: u8) -> RenderColor {
        if idx < 16 {
            return self.ansi[idx as usize];
        }
        if idx < 232 {
            // 6x6x6 color cube
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            let to_v = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            return RenderColor::new(to_v(r), to_v(g), to_v(b));
        }
        // Grayscale ramp 232..=255
        let gray = 8 + (idx - 232) * 10;
        RenderColor::new(gray, gray, gray)
    }

    pub fn dim_color(&self, c: RenderColor) -> RenderColor {
        RenderColor::new(
            ((c.r as u16 * 2) / 3) as u8,
            ((c.g as u16 * 2) / 3) as u8,
            ((c.b as u16 * 2) / 3) as u8,
        )
    }
}

/// Event queue populated by `alacritty_terminal` when emitting PTY replies or UI signals.
#[derive(Clone, Default)]
pub struct CaretEventListener {
    pending_pty_writes: Arc<Mutex<Vec<Vec<u8>>>>,
    pending_clipboard_store: Arc<Mutex<Option<String>>>,
}

impl CaretEventListener {
    pub fn drain_pty_writes(&self) -> Vec<Vec<u8>> {
        self.pending_pty_writes
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    pub fn take_clipboard_store(&self) -> Option<String> {
        self.pending_clipboard_store
            .lock()
            .ok()
            .and_then(|mut c| c.take())
    }
}

impl EventListener for CaretEventListener {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => {
                if let Ok(mut q) = self.pending_pty_writes.lock() {
                    q.push(text.into_bytes());
                }
            }
            Event::ClipboardStore(_, text) => {
                if let Ok(mut c) = self.pending_clipboard_store.lock() {
                    *c = Some(text);
                }
            }
            _ => {}
        }
    }
}

struct SimpleDimensions {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for SimpleDimensions {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// Headless terminal state machine wrapping `alacritty_terminal::Term`.
pub struct TerminalCore {
    term: Term<CaretEventListener>,
    listener: CaretEventListener,
    parser: Processor<StdSyncHandler>,
    osc_parser: OscParser,
    palette: ResolvedPalette,
    default_cursor_style: CursorStyleConfig,
    generation: u64,
    dirty_all: bool,
    cwd: Option<PathBuf>,
    title: Option<String>,
    prompt_state: PromptState,
    last_exit_code: Option<i32>,
}

impl TerminalCore {
    pub fn new(
        size: TerminalSize,
        scrollback_lines: usize,
        theme: &ThemeConfig,
        default_cursor_style: CursorStyleConfig,
    ) -> Self {
        let listener = CaretEventListener::default();
        let mut config = TermConfig::default();
        config.scrolling_history = scrollback_lines;
        let dims = SimpleDimensions {
            columns: size.cols.max(1) as usize,
            screen_lines: size.rows.max(1) as usize,
        };
        let term = Term::new(config, &dims, listener.clone());
        Self {
            term,
            listener,
            parser: Processor::new(),
            osc_parser: OscParser::new(),
            palette: ResolvedPalette::from_theme(theme),
            default_cursor_style,
            generation: 1,
            dirty_all: true,
            cwd: None,
            title: None,
            prompt_state: PromptState::Unknown,
            last_exit_code: None,
        }
    }

    /// Process a chunk of raw bytes from the transport and return semantic shell events.
    pub fn process_bytes(&mut self, bytes: &[u8]) -> Vec<ShellEvent> {
        let shell_events = self.osc_parser.feed(bytes);
        for ev in &shell_events {
            match ev {
                ShellEvent::CwdChanged(path) => self.cwd = Some(path.clone()),
                ShellEvent::TitleChanged(t) => self.title = Some(t.clone()),
                ShellEvent::PromptTransition(s) => self.prompt_state = *s,
                ShellEvent::CommandFinished { exit_code } => {
                    self.last_exit_code = *exit_code;
                    self.prompt_state = PromptState::CommandFinished(*exit_code);
                }
            }
        }

        self.parser.advance(&mut self.term, bytes);
        self.generation = self.generation.wrapping_add(1);
        shell_events
    }

    /// Drain any VT responses (e.g. DA1, DSR, CPR) that must be echoed back to the PTY.
    pub fn drain_pty_writes(&self) -> Vec<Vec<u8>> {
        self.listener.drain_pty_writes()
    }

    /// Resize the terminal grid.
    pub fn resize(&mut self, size: TerminalSize) {
        let dims = SimpleDimensions {
            columns: size.cols.max(1) as usize,
            screen_lines: size.rows.max(1) as usize,
        };
        self.term.resize(dims);
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Scroll the viewport by `delta` lines (positive scrolls up into history).
    pub fn scroll(&mut self, delta: i32) {
        self.term.scroll_display(Scroll::Delta(delta));
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn scroll_to_top(&mut self) {
        self.scroll_to(Scroll::Top);
    }

    pub fn scroll_to_bottom(&mut self) {
        self.scroll_to(Scroll::Bottom);
    }

    fn scroll_to(&mut self, to: Scroll) {
        self.term.scroll_display(to);
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn scroll_page(&mut self, up: bool) {
        self.scroll_to(if up { Scroll::PageUp } else { Scroll::PageDown });
    }

    /// Put the previous or next command at the top of the view.
    pub fn jump_to_prompt(&mut self, up: bool) {
        let grid = self.term.grid();
        let offset = grid.display_offset() as i32;
        let is_command = |line: &i32| {
            grid[Line(*line)][Column(0)].c == '❯'
                && (2..grid.columns()).any(|col| grid[Line(*line)][Column(col)].c != ' ')
        };
        let mut lines = -(grid.history_size() as i32)..grid.screen_lines() as i32;
        let target = if up {
            lines.rev().filter(|&line| line < -offset).find(is_command)
        } else {
            lines.find(|line| *line > -offset && is_command(line))
        };
        match target {
            Some(line) => {
                let wanted = (-line).max(0);
                self.scroll(wanted - offset);
            }
            // Nothing further down: return to the live prompt.
            None if !up => self.scroll_to_bottom(),
            None => {}
        }
    }

    /// Select everything, scrollback included.
    pub fn select_all(&mut self) {
        use alacritty_terminal::index::Side;
        let grid = self.term.grid();
        let start = Point::new(Line(-(grid.history_size() as i32)), Column(0));
        let end = Point::new(
            Line(grid.screen_lines() as i32 - 1),
            Column(grid.columns() - 1),
        );
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        self.term.selection = Some(selection);
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Columns used by the widest line currently in view.
    pub fn content_width(&self) -> usize {
        let grid = self.term.grid();
        let top = -(grid.display_offset() as i32);
        (top..top + grid.screen_lines() as i32)
            .map(|line| {
                (0..grid.columns())
                    .rev()
                    .find(|&col| grid[Line(line)][Column(col)].c != ' ')
                    .map_or(0, |col| col + 1)
            })
            .max()
            .unwrap_or(0)
    }

    /// Output of the most recent command that printed anything, including
    /// lines that have scrolled out of view. Soft-wrapped rows are rejoined.
    pub fn last_command_output(&self) -> Option<String> {
        let grid = self.term.grid();
        let last_column = Column(grid.columns() - 1);
        let mut lines: Vec<String> = Vec::new();
        let mut continues = false;
        for line in -(grid.history_size() as i32)..grid.screen_lines() as i32 {
            let row = &grid[Line(line)];
            let text: String = (0..grid.columns())
                .map(|col| &row[Column(col)])
                .filter(|cell| !cell.flags.contains(CellFlags::WIDE_CHAR_SPACER))
                .map(|cell| cell.c)
                .collect();
            match lines.last_mut() {
                Some(previous) if continues => previous.push_str(&text),
                _ => lines.push(text),
            }
            continues = row[last_column].flags.contains(CellFlags::WRAPLINE);
        }

        let mut end = lines.len();
        for start in (0..lines.len()).rev() {
            let line = lines[start].trim_end();
            if line != "❯" && !line.starts_with("❯ ") {
                continue;
            }
            let output = lines[start + 1..end]
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>()
                .join("\n");
            let output = output.trim_matches('\n');
            // A bare prompt ran nothing, so whatever follows it is not output.
            if line != "❯" && !output.is_empty() {
                return Some(output.to_string());
            }
            end = start;
        }
        None
    }

    /// Start or update a text selection.
    pub fn start_selection(&mut self, col: usize, row: usize) {
        let line = Line(row as i32 - self.term.grid().display_offset() as i32);
        let point = Point::new(line, Column(col));
        self.term.selection = Some(Selection::new(SelectionType::Simple, point, alacritty_terminal::index::Side::Left));
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn update_selection(&mut self, col: usize, row: usize) {
        let line = Line(row as i32 - self.term.grid().display_offset() as i32);
        let point = Point::new(line, Column(col));
        if let Some(ref mut selection) = self.term.selection {
            selection.update(point, alacritty_terminal::index::Side::Right);
        }
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Truly wipe the visible screen AND all scrollback history, placing the cursor at (0, 0).
    pub fn clear_screen_and_scrollback(&mut self) {
        // Order matters in alacritty_terminal: `\x1b[2J` moves the current viewport into
        // scrollback, so `\x1b[3J` MUST run *after* `\x1b[2J` (and we also reset directly).
        self.parser.advance(&mut self.term, b"\x1b[2J\x1b[3J\x1b[H");
        self.term.grid_mut().reset_region(..);
        self.term.grid_mut().clear_history();
        self.term.scroll_display(Scroll::Bottom);
        self.term.selection = None;
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn clear_selection(&mut self) {
        if self.term.selection.take().is_some() {
            self.dirty_all = true;
            self.generation = self.generation.wrapping_add(1);
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term.selection_to_string()
    }

    pub fn cwd(&self) -> Option<&PathBuf> {
        self.cwd.as_ref()
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn prompt_state(&self) -> PromptState {
        self.prompt_state
    }

    pub fn last_exit_code(&self) -> Option<i32> {
        self.last_exit_code
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set_theme(&mut self, theme: &ThemeConfig) {
        self.palette = ResolvedPalette::from_theme(theme);
        self.dirty_all = true;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    /// Returns `true` when the active cursor line looks like a password / secret / OTP prompt,
    /// so suggestions, ghost text, and local history recording are strictly suppressed.
    pub fn is_secret_prompt(&self) -> bool {
        let cursor_line = self.term.grid().cursor.point.line;
        let cols = self.term.columns();
        let mut line = String::with_capacity(cols);
        for col in 0..cols {
            let cell = &self.term.grid()[cursor_line][Column(col)];
            let ch = if cell.c == '\0' { ' ' } else { cell.c };
            line.push(ch);
        }
        let lower = line.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        // Prompt-style markers commonly used by ssh, sudo, su, passwd, gpg, git, npm, read -s, etc.
        const SECRET_MARKERS: &[&str] = &[
            "password:",
            "password for",
            "passphrase",
            "enter pin",
            "pin:",
            "otp",
            "totp",
            "verification code",
            "one-time",
            "secret:",
            "api key",
            "access token",
            "private key",
            "passcode",
            "[sudo]",
        ];
        SECRET_MARKERS.iter().any(|m| lower.contains(m))
    }

    pub fn cols(&self) -> usize {
        self.term.columns()
    }

    pub fn rows(&self) -> usize {
        self.term.screen_lines()
    }

    /// Build a compact owned snapshot of the visible grid for GPU rendering.
    pub fn snapshot(&mut self, focused: bool) -> GridSnapshot {
        let content = self.term.renderable_content();
        let cols = self.term.columns();
        let rows = self.term.screen_lines();
        let mode = content.mode;
        let display_offset = content.display_offset;
        let selection_range = content.selection;

        let default_cell = RenderCell {
            c: ' ',
            fg: self.palette.fg,
            bg: self.palette.bg,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            dim: false,
            wide: false,
            wide_spacer: false,
            selected: false,
        };
        let mut cells = vec![default_cell; cols * rows];

        for indexed in content.display_iter {
            let line = indexed.point.line.0 + display_offset as i32;
            let col = indexed.point.column.0;
            if line < 0 || line >= rows as i32 || col >= cols {
                continue;
            }
            let row = line as usize;
            let idx = row * cols + col;
            let cell = indexed.cell;
            let flags = cell.flags;

            let mut fg = self.palette.resolve(cell.fg, true);
            let mut bg = self.palette.resolve(cell.bg, false);
            if flags.contains(CellFlags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let dim = flags.contains(CellFlags::DIM);
            if dim {
                fg = self.palette.dim_color(fg);
            }

            let selected = selection_range
                .as_ref()
                .is_some_and(|sel| sel.contains(indexed.point));

            let ch = if cell.c == '\0' { ' ' } else { cell.c };
            cells[idx] = RenderCell {
                c: ch,
                fg,
                bg,
                bold: flags.contains(CellFlags::BOLD),
                italic: flags.contains(CellFlags::ITALIC),
                underline: flags.intersects(
                    CellFlags::UNDERLINE
                        | CellFlags::DOUBLE_UNDERLINE
                        | CellFlags::UNDERCURL
                        | CellFlags::DOTTED_UNDERLINE
                        | CellFlags::DASHED_UNDERLINE,
                ),
                strikethrough: flags.contains(CellFlags::STRIKEOUT),
                dim,
                wide: flags.contains(CellFlags::WIDE_CHAR),
                wide_spacer: flags.contains(CellFlags::WIDE_CHAR_SPACER),
                selected,
            };
        }

        let cursor_point = content.cursor.point;
        let cursor_row_i32 = cursor_point.line.0 + display_offset as i32;
        let cursor_shape = if !mode.contains(TermMode::SHOW_CURSOR)
            || cursor_row_i32 < 0
            || cursor_row_i32 >= rows as i32
        {
            CursorShape::Hidden
        } else if !focused {
            CursorShape::HollowBlock
        } else {
            match content.cursor.shape {
                AlacrittyCursorShape::Block => match self.default_cursor_style {
                    CursorStyleConfig::Beam => CursorShape::Beam,
                    CursorStyleConfig::Underline => CursorShape::Underline,
                    CursorStyleConfig::Block => CursorShape::Block,
                },
                AlacrittyCursorShape::Beam => CursorShape::Beam,
                AlacrittyCursorShape::Underline => CursorShape::Underline,
                AlacrittyCursorShape::HollowBlock => CursorShape::HollowBlock,
                AlacrittyCursorShape::Hidden => CursorShape::Hidden,
            }
        };

        let dirty_rows = vec![self.dirty_all; rows];
        self.dirty_all = false;
        self.term.reset_damage();

        GridSnapshot {
            generation: self.generation,
            cols,
            rows,
            cells,
            cursor: CursorSnapshot {
                col: cursor_point.column.0.min(cols.saturating_sub(1)),
                row: cursor_row_i32.clamp(0, rows.saturating_sub(1) as i32) as usize,
                shape: cursor_shape,
            },
            default_fg: self.palette.fg,
            default_bg: self.palette.bg,
            cursor_color: self.palette.cursor,
            selection_color: self.palette.selection,
            title: self.title.clone(),
            cwd: self.cwd.clone(),
            prompt_state: self.prompt_state,
            display_offset,
            alternate_screen: mode.contains(TermMode::ALT_SCREEN),
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            mouse_reporting: mode.intersects(
                TermMode::MOUSE_REPORT_CLICK
                    | TermMode::MOUSE_DRAG
                    | TermMode::MOUSE_MOTION
                    | TermMode::SGR_MOUSE,
            ),
            dirty_rows,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_text_and_tracks_osc7() {
        let mut core = TerminalCore::new(
            TerminalSize {
                cols: 40,
                rows: 10,
                pixel_width: 0,
                pixel_height: 0,
            },
            1000,
            &ThemeConfig::default(),
            CursorStyleConfig::Beam,
        );
        let events = core.process_bytes(b"\x1b]7;file://local/home/dev\x07hello caret");
        assert_eq!(events.len(), 1);
        let snap = core.snapshot(true);
        let line: String = snap.cells[..11].iter().map(|c| c.c).collect();
        assert_eq!(line, "hello caret");
        assert_eq!(snap.cwd, Some(PathBuf::from("/home/dev")));
    }

    fn core_with(cols: u16, rows: u16, bytes: &str) -> TerminalCore {
        let mut core = TerminalCore::new(
            TerminalSize {
                cols,
                rows,
                pixel_width: 0,
                pixel_height: 0,
            },
            1000,
            &ThemeConfig::default(),
            CursorStyleConfig::Beam,
        );
        core.process_bytes(bytes.as_bytes());
        core
    }

    #[test]
    fn last_output_reaches_into_scrollback_and_rejoins_wrapped_lines() {
        let core = core_with(
            10,
            3,
            "❯ old\r\nstale\r\n\r\n❯ run\r\nabcdefghijklmno\r\ntwo\r\nthree\r\n\r\n❯ ",
        );
        assert_eq!(
            core.last_command_output().as_deref(),
            Some("abcdefghijklmno\ntwo\nthree")
        );
    }

    #[test]
    fn last_output_skips_commands_that_printed_nothing() {
        let core = core_with(20, 10, "❯ ls\r\na.rs\r\n\r\n❯ true\r\n\r\n❯ ");
        assert_eq!(core.last_command_output().as_deref(), Some("a.rs"));
        assert_eq!(core_with(20, 5, "❯ ").last_command_output(), None);
    }

    #[test]
    fn jumps_between_commands_in_scrollback() {
        let mut core = core_with(
            20,
            3,
            "❯ one\r\na\r\nb\r\n\r\n❯ two\r\nc\r\nd\r\n\r\n❯ ",
        );
        let top = |core: &mut TerminalCore| {
            core.snapshot(false).cells[..5]
                .iter()
                .map(|c| c.c)
                .collect::<String>()
        };
        core.jump_to_prompt(true);
        assert_eq!(top(&mut core), "❯ two");
        core.jump_to_prompt(true);
        assert_eq!(top(&mut core), "❯ one");
        core.jump_to_prompt(false);
        assert_eq!(top(&mut core), "❯ two");
        core.jump_to_prompt(false);
        assert_eq!(core.snapshot(false).display_offset, 0);
    }

    #[test]
    fn select_all_includes_scrollback() {
        let mut core = core_with(10, 2, "first\r\nsecond\r\nthird");
        core.select_all();
        let text = core.selected_text().unwrap_or_default();
        assert!(text.starts_with("first") && text.trim_end().ends_with("third"), "{text:?}");
    }

    #[test]
    fn widening_the_grid_unwraps_long_lines() {
        let mut core = core_with(10, 4, "abcdefghijklmnop");
        assert_eq!(core.content_width(), 10);
        core.resize(TerminalSize {
            cols: 40,
            rows: 4,
            pixel_width: 0,
            pixel_height: 0,
        });
        assert_eq!(core.content_width(), 16);
    }
}
