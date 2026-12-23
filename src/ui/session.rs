//! `Entity<TerminalSession>` bridging bounded PTY wakeups to `cx.notify()`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollEvent,
};

use crate::engine::{
    CaretConfig, CompletionRequest, GridSnapshot, IntelEngine, LocalPtyTransport, PromptState,
    ShellEvent, SpawnConfig, Suggestion, TerminalCore, TerminalSize, Transport, TransportEvent,
};
use crate::ui::element::{CellMetrics, CopyBlockRegion};

/// A live terminal session pairing a headless [`TerminalCore`] with a [`Transport`]
/// and asynchronous intelligence overlays.
pub struct TerminalSession {
    id: u64,
    core: TerminalCore,
    transport: Box<dyn Transport>,
    config: CaretConfig,
    intel: Arc<IntelEngine>,
    focus_handle: FocusHandle,
    event_rx: async_channel::Receiver<TransportEvent>,
    intel_tx: async_channel::Sender<(String, Vec<Suggestion>)>,
    intel_rx: async_channel::Receiver<(String, Vec<Suggestion>)>,
    metrics: Rc<Cell<Option<CellMetrics>>>,
    copy_regions: Rc<RefCell<Vec<CopyBlockRegion>>>,
    pending_resize: Rc<Cell<Option<TerminalSize>>>,
    input_buffer: String,
    suggestions: Vec<Suggestion>,
    selected_suggestion: usize,
    show_popover: bool,
    command_started_at: Option<Instant>,
    last_command_text: String,
    dragging_selection: bool,
    alive: bool,
    exit_code: Option<i32>,
    _wakeup_task: gpui::Task<()>,
    _intel_task: gpui::Task<()>,
}

impl TerminalSession {
    pub fn spawn(
        id: u64,
        config: CaretConfig,
        intel: Arc<IntelEngine>,
        cwd: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Self> {
        let initial_size = TerminalSize::default();
        let (event_tx, event_rx) = async_channel::bounded::<TransportEvent>(256);
        let (wakeup_tx, wakeup_rx) = async_channel::bounded::<()>(1);
        let (intel_tx, intel_rx) = async_channel::bounded::<(String, Vec<Suggestion>)>(8);

        let spawn_cfg = SpawnConfig {
            program: config.terminal.shell.clone(),
            args: Vec::new(),
            cwd,
            env: std::collections::HashMap::new(),
            size: initial_size,
        };

        let transport = Box::new(LocalPtyTransport::spawn(
            spawn_cfg,
            event_tx,
            Some(wakeup_tx),
        )?);

        let core = TerminalCore::new(
            initial_size,
            config.terminal.scrollback_lines,
            &config.theme,
            config.terminal.cursor_style,
        );

        let focus_handle = cx.focus_handle();

        // Coalesced PTY wakeup loop: wakes at most once per batch of output bytes.
        let wakeup_task = cx.spawn(async move |this, cx| {
            while wakeup_rx.recv().await.is_ok() {
                let should_continue = this
                    .update(cx, |session, cx| {
                        session.drain_events();
                        cx.notify();
                    })
                    .is_ok();
                if !should_continue {
                    break;
                }
            }
        });

        // Intelligence suggestions delivery loop.
        let intel_rx_task = intel_rx.clone();
        let intel_task = cx.spawn(async move |this, cx| {
            while let Ok((query, items)) = intel_rx_task.recv().await {
                let should_continue = this
                    .update(cx, |session, cx| {
                        if session.input_buffer.trim() == query.trim() {
                            session.suggestions = items;
                            session.selected_suggestion = 0;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !should_continue {
                    break;
                }
            }
        });

        Ok(Self {
            id,
            core,
            transport,
            config,
            intel,
            focus_handle,
            event_rx,
            intel_tx,
            intel_rx,
            metrics: Rc::new(Cell::new(None)),
            copy_regions: Rc::new(RefCell::new(Vec::new())),
            pending_resize: Rc::new(Cell::new(None)),
            input_buffer: String::new(),
            suggestions: Vec::new(),
            selected_suggestion: 0,
            show_popover: false,
            command_started_at: None,
            last_command_text: String::new(),
            dragging_selection: false,
            alive: true,
            exit_code: None,
            _wakeup_task: wakeup_task,
            _intel_task: intel_task,
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub fn config(&self) -> &CaretConfig {
        &self.config
    }

    pub fn update_scripts(&mut self, scripts: Vec<crate::engine::CustomScript>) {
        self.config.scripts = scripts;
    }

    pub fn update_ssh_hosts(&mut self, ssh_hosts: Vec<crate::engine::SshEntry>) {
        self.config.ssh_hosts = ssh_hosts;
    }

    pub fn set_theme(&mut self, theme: crate::engine::ThemeConfig) {
        self.core.set_theme(&theme);
        self.config.theme = theme;
    }

    pub fn metrics_cell(&self) -> Rc<Cell<Option<CellMetrics>>> {
        Rc::clone(&self.metrics)
    }

    pub fn copy_regions_cell(&self) -> Rc<RefCell<Vec<CopyBlockRegion>>> {
        Rc::clone(&self.copy_regions)
    }

    pub fn on_resize_callback(&self) -> Rc<dyn Fn(TerminalSize)> {
        let pending = Rc::clone(&self.pending_resize);
        Rc::new(move |new_size| {
            pending.set(Some(new_size));
        })
    }

    pub fn apply_pending_resize(&mut self) {
        if let Some(size) = self.pending_resize.take() {
            if size.cols as usize != self.core.cols() || size.rows as usize != self.core.rows() {
                self.core.resize(size);
                let _ = self.transport.resize(size);
            }
        }
    }

    pub fn drain_events(&mut self) {
        // Drain up to 64 chunks per frame to stay responsive at 120 FPS.
        for _ in 0..64 {
            match self.event_rx.try_recv() {
                Ok(TransportEvent::Output(bytes)) => {
                    let shell_events = self.core.process_bytes(&bytes);
                    self.handle_shell_events(shell_events);
                    for reply in self.core.drain_pty_writes() {
                        let _ = self.transport.write_bytes(&reply);
                    }
                }
                Ok(TransportEvent::Closed(code)) => {
                    self.alive = false;
                    self.exit_code = code;
                    break;
                }
                Ok(TransportEvent::Error(err)) => {
                    self.alive = false;
                    let msg = format!("\r\n[caret: transport error: {err}]\r\n");
                    self.core.process_bytes(msg.as_bytes());
                    break;
                }
                Err(_) => break,
            }
        }
    }

    fn handle_shell_events(&mut self, events: Vec<ShellEvent>) {
        for ev in events {
            match ev {
                ShellEvent::PromptTransition(PromptState::CommandRunning) => {
                    self.command_started_at = Some(Instant::now());
                    self.suggestions.clear();
                    self.show_popover = false;
                }
                ShellEvent::CommandFinished { exit_code } => {
                    self.exit_code = exit_code;
                    let duration_ms = self
                        .command_started_at
                        .take()
                        .map(|t| t.elapsed().as_millis() as i64);
                    let cmd = std::mem::take(&mut self.last_command_text);
                    if !cmd.trim().is_empty() {
                        self.intel.record_command(
                            cmd,
                            self.core.cwd().cloned(),
                            exit_code,
                            duration_ms,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    pub fn snapshot(&mut self, focused: bool) -> GridSnapshot {
        self.apply_pending_resize();
        self.core.snapshot(focused)
    }

    /// Extract a compact live text preview of the terminal's visible content for the tab grid.
    pub fn preview_lines(&mut self, max_lines: usize) -> Vec<String> {
        let snap = self.core.snapshot(false);
        let mut lines = Vec::new();
        for row in 0..snap.rows {
            let start = row * snap.cols;
            let end = (start + snap.cols).min(snap.cells.len());
            let mut s = String::with_capacity(snap.cols);
            for cell in &snap.cells[start..end] {
                if cell.wide_spacer {
                    continue;
                }
                s.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            let trimmed = s.trim_end().to_string();
            if !trimmed.is_empty() {
                lines.push(trimmed);
            }
        }
        let skip = lines.len().saturating_sub(max_lines);
        lines.into_iter().skip(skip).collect()
    }

    pub fn tab_title(&self) -> String {
        if let Some(title) = self.core.title() {
            return title.to_string();
        }
        if let Some(cwd) = self.core.cwd() {
            if let Some(name) = cwd.file_name().and_then(|n| n.to_str()) {
                return name.to_string();
            }
            return cwd.display().to_string();
        }
        "shell".to_string()
    }

    pub fn cwd(&self) -> Option<&PathBuf> {
        self.core.cwd()
    }

    pub fn prompt_state(&self) -> PromptState {
        self.core.prompt_state()
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.core.cols(), self.core.rows())
    }

    pub fn alive(&self) -> bool {
        self.alive
    }

    fn is_hidden_or_command_input(&self) -> bool {
        matches!(self.core.prompt_state(), PromptState::CommandRunning)
            || self.core.mode().contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
            || self.core.is_secret_prompt()
    }

    pub fn ghost_text(&self) -> Option<String> {
        if !self.config.intel.enable_ghost_text
            || self.input_buffer.is_empty()
            || self.is_hidden_or_command_input()
        {
            return None;
        }
        let first = self.suggestions.first()?;
        first
            .text
            .strip_prefix(&self.input_buffer)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    }

    pub fn popover_suggestions(&self) -> (&[Suggestion], usize, bool) {
        (&self.suggestions, self.selected_suggestion, self.show_popover)
    }

    pub fn input_len_chars(&self) -> usize {
        self.input_buffer.chars().count()
    }

    pub fn toggle_suggestions(&mut self, cx: &mut Context<Self>) {
        self.config.intel.enable_history_suggestions = !self.config.intel.enable_history_suggestions;
        if !self.config.intel.enable_history_suggestions {
            self.suggestions.clear();
            self.show_popover = false;
        }
        cx.notify();
    }

    pub fn dismiss_popover(&mut self, cx: &mut Context<Self>) {
        self.show_popover = false;
        self.suggestions.clear();
        cx.notify();
    }

    fn trigger_intel(&mut self) {
        if !self.config.intel.enable_history_suggestions || self.is_hidden_or_command_input() {
            self.suggestions.clear();
            self.show_popover = false;
            return;
        }
        let trimmed = self.input_buffer.trim();
        if trimmed.len() < 2 {
            self.suggestions.clear();
            self.show_popover = false;
            return;
        }
        let scripts: Vec<(String, String)> = self
            .config
            .scripts
            .iter()
            .map(|s| (s.name.clone(), s.description.clone()))
            .collect();
        let ssh_hosts: Vec<(String, String)> = self
            .config
            .ssh_hosts
            .iter()
            .map(|h| (h.name.clone(), h.display_target()))
            .collect();
        let req = CompletionRequest {
            input: self.input_buffer.clone(),
            cwd: self.core.cwd().cloned(),
            max_results: self.config.intel.max_suggestions,
            scripts,
            ssh_hosts,
        };
        let _ = self.intel_rx.try_recv(); // drop stale unread reply
        self.intel.request_completions(req, self.intel_tx.clone());
    }

    pub fn send_bytes(&mut self, data: &[u8]) {
        if !data.is_empty() {
            let _ = self.transport.write_bytes(data);
        }
    }

    pub fn clear_screen(&mut self) {
        self.core.clear_screen_and_scrollback();
        self.send_bytes(b"\x0c");
        self.input_buffer.clear();
        self.suggestions.clear();
        self.show_popover = false;
    }

    pub fn copy_selection_to_clipboard(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.core.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let mode = self.core.mode();
            if mode.contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE) {
                self.send_bytes(b"\x1b[200~");
                self.send_bytes(text.as_bytes());
                self.send_bytes(b"\x1b[201~");
            } else {
                self.send_bytes(text.as_bytes());
            }
            self.input_buffer.push_str(&text);
            self.trigger_intel();
            cx.notify();
        }
    }

    pub fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let mods = &keystroke.modifiers;
        let key = keystroke.key.as_str();

        // Accept inline ghost text on Right Arrow when visible
        if key == "right" && !mods.control && !mods.alt && !mods.platform {
            if let Some(ghost) = self.ghost_text() {
                self.input_buffer.push_str(&ghost);
                self.send_bytes(ghost.as_bytes());
                self.show_popover = false;
                self.suggestions.clear();
                cx.notify();
                return;
            }
        }

        // Accept ghost text / selected suggestion on Tab when popover is active
        if self.show_popover && !self.suggestions.is_empty() {
            match key {
                "escape" => {
                    self.dismiss_popover(cx);
                    return;
                }
                "down" => {
                    self.selected_suggestion =
                        (self.selected_suggestion + 1) % self.suggestions.len();
                    cx.notify();
                    return;
                }
                "up" => {
                    self.selected_suggestion = if self.selected_suggestion == 0 {
                        self.suggestions.len() - 1
                    } else {
                        self.selected_suggestion - 1
                    };
                    cx.notify();
                    return;
                }
                "tab" => {
                    if let Some(item) = self.suggestions.get(self.selected_suggestion)
                        && let Some(rest) = item.text.strip_prefix(&self.input_buffer)
                    {
                        let suffix = rest.to_string();
                        self.input_buffer.push_str(&suffix);
                        self.send_bytes(suffix.as_bytes());
                        self.show_popover = false;
                        self.suggestions.clear();
                        cx.notify();
                        return;
                    }
                }
                _ => {}
            }
        }

        // Toggle autocomplete popover explicitly with Ctrl+Space
        if mods.control && key == "space" {
            self.show_popover = !self.show_popover;
            if self.show_popover {
                self.trigger_intel();
            }
            cx.notify();
            return;
        }

        // Platform Copy / Paste
        #[cfg(target_os = "macos")]
        let copy_paste_mod = mods.platform;
        #[cfg(not(target_os = "macos"))]
        let copy_paste_mod = mods.control && mods.shift;

        if copy_paste_mod && key == "k" {
            self.core.clear_screen_and_scrollback();
            // Ask the shell to redraw the prompt cleanly at row 0.
            self.send_bytes(b"\x0c");
            self.input_buffer.clear();
            self.suggestions.clear();
            self.show_popover = false;
            cx.notify();
            return;
        }
        if copy_paste_mod && key == "c" {
            if let Some(text) = self.core.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return;
        }
        if copy_paste_mod && key == "v" {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                let mode = self.core.mode();
                if mode.contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE) {
                    self.send_bytes(b"\x1b[200~");
                    self.send_bytes(text.as_bytes());
                    self.send_bytes(b"\x1b[201~");
                } else {
                    self.send_bytes(text.as_bytes());
                }
                self.input_buffer.push_str(&text);
                self.trigger_intel();
            }
            return;
        }

        // Ctrl+<key> control sequences
        if mods.control && !mods.alt && !mods.platform {
            if key.len() == 1 {
                let ch = key.as_bytes()[0].to_ascii_lowercase();
                if ch.is_ascii_lowercase() {
                    let ctrl = ch - b'a' + 1;
                    self.send_bytes(&[ctrl]);
                    if ch == b'c' || ch == b'd' || ch == b'u' {
                        self.input_buffer.clear();
                        self.suggestions.clear();
                        self.show_popover = false;
                    }
                    cx.notify();
                    return;
                }
                let special = match ch {
                    b'[' => Some(0x1b),
                    b'\\' => Some(0x1c),
                    b']' => Some(0x1d),
                    b'^' => Some(0x1e),
                    b'_' => Some(0x1f),
                    _ => None,
                };
                if let Some(byte) = special {
                    self.send_bytes(&[byte]);
                    return;
                }
            }
        }

        let app_cursor = self
            .core
            .mode()
            .contains(alacritty_terminal::term::TermMode::APP_CURSOR);

        let seq: Option<&[u8]> = match key {
            "enter" => {
                let is_secret = self.is_hidden_or_command_input();
                let cmd = self.input_buffer.trim().to_string();
                if !is_secret && !cmd.is_empty() {
                    self.last_command_text = cmd;
                    if !matches!(self.core.prompt_state(), PromptState::CommandRunning) {
                        // Record immediately as a fallback when shell integration scripts aren't sourced.
                        self.intel.record_command(
                            self.last_command_text.clone(),
                            self.core.cwd().cloned(),
                            None,
                            None,
                        );
                    }
                } else if is_secret {
                    self.last_command_text.clear();
                }
                self.input_buffer.clear();
                self.suggestions.clear();
                self.show_popover = false;
                Some(b"\r")
            }
            "backspace" => {
                self.input_buffer.pop();
                self.trigger_intel();
                Some(b"\x7f")
            }
            "tab" => Some(b"\t"),
            "escape" => {
                self.show_popover = false;
                self.suggestions.clear();
                Some(b"\x1b")
            }
            "up" => Some(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }),
            "down" => Some(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }),
            "right" => Some(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }),
            "left" => Some(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }),
            "home" => Some(if app_cursor { b"\x1bOH" } else { b"\x1b[H" }),
            "end" => Some(if app_cursor { b"\x1bOF" } else { b"\x1b[F" }),
            "pageup" => Some(b"\x1b[5~"),
            "pagedown" => Some(b"\x1b[6~"),
            "insert" => Some(b"\x1b[2~"),
            "delete" => Some(b"\x1b[3~"),
            "f1" => Some(b"\x1bOP"),
            "f2" => Some(b"\x1bOQ"),
            "f3" => Some(b"\x1bOR"),
            "f4" => Some(b"\x1bOS"),
            "f5" => Some(b"\x1b[15~"),
            "f6" => Some(b"\x1b[17~"),
            "f7" => Some(b"\x1b[18~"),
            "f8" => Some(b"\x1b[19~"),
            "f9" => Some(b"\x1b[20~"),
            "f10" => Some(b"\x1b[21~"),
            "f11" => Some(b"\x1b[23~"),
            "f12" => Some(b"\x1b[24~"),
            _ => None,
        };

        if let Some(bytes) = seq {
            self.send_bytes(bytes);
            cx.notify();
            return;
        }

        // Ignore shortcut chords meant for the workspace
        if mods.platform {
            return;
        }

        // Alt / Option prefix for readline/TUI word movement
        if let Some(key_char) = &keystroke.key_char {
            if mods.alt {
                self.send_bytes(b"\x1b");
            }
            self.send_bytes(key_char.as_bytes());
            if self.is_hidden_or_command_input() {
                self.input_buffer.clear();
                self.suggestions.clear();
                self.show_popover = false;
            } else if !mods.alt {
                self.input_buffer.push_str(key_char);
                if self.input_buffer.len() >= 2 {
                    self.show_popover = self.config.intel.enable_history_suggestions;
                    self.trigger_intel();
                }
            }
            cx.notify();
        } else if key.len() == 1 {
            if mods.alt {
                self.send_bytes(b"\x1b");
            }
            self.send_bytes(key.as_bytes());
            cx.notify();
        } else if key == "space" {
            self.send_bytes(b" ");
            if self.is_hidden_or_command_input() {
                self.input_buffer.clear();
                self.suggestions.clear();
                self.show_popover = false;
            } else {
                self.input_buffer.push(' ');
                self.trigger_intel();
            }
            cx.notify();
        }
    }

    pub fn handle_scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let delta_y = match event.delta {
            gpui::ScrollDelta::Lines(p) => p.y,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / 18.0,
        };
        let lines = delta_y.round() as i32;
        if lines != 0 {
            self.core.scroll(lines);
            cx.notify();
        }
    }

    fn point_to_cell(&self, pos: gpui::Point<gpui::Pixels>) -> Option<(usize, usize)> {
        let metrics = self.metrics.get()?;
        let cw = f32::from(metrics.cell_width).max(1.0);
        let ch = f32::from(metrics.cell_height).max(1.0);
        let x = (f32::from(pos.x) - f32::from(metrics.pane_origin.x) - self.config.window.padding_x).max(0.0);
        let y = (f32::from(pos.y) - f32::from(metrics.pane_origin.y) - self.config.window.padding_y).max(0.0);
        let col = (x / cw) as usize;
        let row = (y / ch) as usize;
        Some((
            col.min(self.core.cols().saturating_sub(1)),
            row.min(self.core.rows().saturating_sub(1)),
        ))
    }

    /// Returns `true` if a per-command `Copy` button was clicked and output was copied.
    pub fn handle_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        if let Some(hit) = self
            .copy_regions
            .borrow()
            .iter()
            .find(|r| r.bounds.contains(&event.position))
            .cloned()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(hit.text));
            self.dragging_selection = false;
            return true;
        }
        if let Some((col, row)) = self.point_to_cell(event.position) {
            self.core.start_selection(col, row);
            self.dragging_selection = true;
            cx.notify();
        }
        false
    }

    pub fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.dragging_selection
            && let Some((col, row)) = self.point_to_cell(event.position)
        {
            self.core.update_selection(col, row);
            cx.notify();
        }
    }

    pub fn handle_mouse_up(&mut self, _event: &MouseUpEvent, _cx: &mut Context<Self>) {
        self.dragging_selection = false;
    }

    #[allow(dead_code)]
    pub fn idle_duration(&self) -> Duration {
        self.command_started_at
            .map(|t| t.elapsed())
            .unwrap_or(Duration::ZERO)
    }
}
