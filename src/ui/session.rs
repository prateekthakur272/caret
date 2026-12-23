//! `Entity<TerminalSession>` bridging bounded PTY wakeups to `cx.notify()`.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::term::TermMode;
use std::task::Poll;
use gpui::{
    ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ScrollEvent,
};

use crate::engine::{
    CaretConfig, CompletionRequest, GitStatus, GridSnapshot, IntelEngine, LocalPtyTransport, PromptState,
    ShellEvent, SpawnConfig, Suggestion, TerminalCore, TerminalSize, Transport, TransportEvent,
};
use crate::ui::element::{CellMetrics, CopyBlockRegion};

/// Give other tasks on this thread a turn.
async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

/// Add `delta` to `rest` and take out the whole steps, so that slow trackpad
/// movement adds up instead of rounding away.
fn take_whole(rest: &mut f32, delta: f32) -> i32 {
    // A change of direction starts over.
    if *rest * delta < 0.0 {
        *rest = 0.0;
    }
    *rest += delta;
    let whole = rest.trunc();
    *rest -= whole;
    whole as i32
}

/// What a wheel movement of `lines` (positive is up) sends to the program, or
/// `None` when it should move the scrollback instead.
fn wheel_bytes(mode: TermMode, lines: i32, col: usize, row: usize) -> Option<Vec<u8>> {
    let up = lines > 0;
    let one = if mode.intersects(TermMode::MOUSE_MODE) {
        let button = if up { 64 } else { 65 };
        if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes()
        } else {
            let byte = |n: usize| (32 + n).min(255) as u8;
            vec![0x1b, b'[', b'M', byte(button), byte(col + 1), byte(row + 1)]
        }
    } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let lead = if mode.contains(TermMode::APP_CURSOR) { b'O' } else { b'[' };
        vec![0x1b, lead, if up { b'A' } else { b'B' }]
    } else {
        return None;
    };
    Some(one.repeat(lines.unsigned_abs() as usize))
}

fn editing_sequence(
    key: &str,
    cmd: bool,
    alt: bool,
    ctrl: bool,
    shift: bool,
    full_screen: bool,
) -> Option<Vec<u8>> {
    let arrow = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        _ => None,
    };
    if full_screen {
        // Editors read xterm's modifier encoding and bind the keys themselves.
        let code = 1 + u8::from(shift) + 2 * u8::from(alt) + 4 * u8::from(ctrl);
        return arrow
            .filter(|_| !cmd && code > 1)
            .map(|a| format!("\x1b[1;{code}{a}").into_bytes());
    }
    let bytes: &[u8] = match key {
        "left" if cmd => b"\x01",       // start of line
        "right" if cmd => b"\x05",      // end of line
        "backspace" if cmd => b"\x15",  // delete the line
        "left" if alt || ctrl => b"\x1bb",  // back a word
        "right" if alt || ctrl => b"\x1bf", // forward a word
        "backspace" if alt => b"\x1b\x7f",  // delete a word back
        "delete" if alt => b"\x1bd",     // delete a word forward
        _ => return None,
    };
    Some(bytes.to_vec())
}

/// Grid width used while line wrapping is off.
const UNWRAPPED_COLS: u16 = 400;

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
    /// Size of the area on screen, which may be narrower than the grid.
    visible_size: Option<TerminalSize>,
    wrap: bool,
    /// First grid column on screen. Non-zero only while wrapping is off.
    h_offset: usize,
    /// Wheel movement not yet worth a whole column or line.
    wheel_rest: (f32, f32),
    last_cursor_col: usize,
    input_buffer: String,
    suggestions: Vec<Suggestion>,
    selected_suggestion: usize,
    show_popover: bool,
    command_started_at: Option<Instant>,
    git: Option<GitStatus>,
    git_stale: bool,
    _git_task: Option<gpui::Task<()>>,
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
                // Wakeups are coalesced, so one may stand for more output than a
                // single batch takes. Stopping early would leave the rest unseen.
                let mut pending = true;
                while pending {
                    let Ok(more) = this.update(cx, |session, cx| {
                        let more = session.drain_events();
                        session.refresh_git(cx);
                        cx.notify();
                        more
                    }) else {
                        return;
                    };
                    pending = more;
                    if pending {
                        // Let input and painting run between batches.
                        yield_now().await;
                    }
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
            visible_size: None,
            wrap: true,
            h_offset: 0,
            wheel_rest: (0.0, 0.0),
            last_cursor_col: 0,
            git: None,
            git_stale: false,
            _git_task: None,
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
            self.visible_size = Some(size);
        }
        let Some(mut size) = self.visible_size else {
            return;
        };
        // Full-screen programs draw to the window, so they are always fitted to it.
        if !self.wrap && !self.alternate_screen() {
            size.cols = size.cols.max(UNWRAPPED_COLS);
        }
        if size.cols as usize != self.core.cols() || size.rows as usize != self.core.rows() {
            self.core.resize(size);
            let _ = self.transport.resize(size);
        }
    }

    fn alternate_screen(&self) -> bool {
        self.core
            .mode()
            .contains(TermMode::ALT_SCREEN)
    }

    fn visible_cols(&self) -> usize {
        self.visible_size
            .map_or_else(|| self.core.cols(), |size| size.cols as usize)
    }

    pub fn wraps(&self) -> bool {
        self.wrap
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.h_offset = 0;
        self.apply_pending_resize();
    }

    pub fn h_offset(&self) -> usize {
        self.h_offset
    }

    pub fn scroll_to_top(&mut self) {
        self.core.scroll_to_top();
    }

    /// Back to the live prompt.
    pub fn scroll_to_end(&mut self) {
        self.core.scroll_to_bottom();
        self.h_offset = 0;
        self.last_cursor_col = usize::MAX; // bring the cursor back into view
    }

    pub fn scroll_page(&mut self, up: bool) {
        self.core.scroll_page(up);
    }

    pub fn jump_to_prompt(&mut self, up: bool) {
        self.core.jump_to_prompt(up);
    }

    pub fn select_all(&mut self) {
        self.core.select_all();
    }

    /// Modified arrows and delete keys, as macOS terminals send them.
    /// Returns `true` when the key was consumed.
    fn handle_editing_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        let Some(bytes) = editing_sequence(
            key,
            mods.platform,
            mods.alt,
            mods.control,
            mods.shift,
            self.alternate_screen(),
        ) else {
            return false;
        };
        // Keep the tracked command line roughly in step for suggestions and history.
        if key == "backspace" {
            if mods.alt {
                let kept = self.input_buffer.trim_end();
                let cut = kept.rfind(char::is_whitespace).map_or(0, |i| i + 1);
                self.input_buffer.truncate(cut);
            } else {
                self.input_buffer.clear();
            }
        }
        self.show_popover = false;
        self.suggestions.clear();
        self.send_bytes(&bytes);
        cx.notify();
        true
    }

    pub fn last_command_output(&self) -> Option<String> {
        self.core.last_command_output()
    }

    pub fn set_font(&mut self, font: crate::engine::FontConfig) {
        self.config.font = font;
    }

    /// Process one batch of output. Returns `true` if more is already waiting.
    pub fn drain_events(&mut self) -> bool {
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
        self.alive && !self.event_rx.is_empty()
    }

    fn handle_shell_events(&mut self, events: Vec<ShellEvent>) {
        for ev in events {
            match ev {
                ShellEvent::PromptTransition(PromptState::CommandRunning) => {
                    self.command_started_at = Some(Instant::now());
                    self.suggestions.clear();
                    self.show_popover = false;
                }
                ShellEvent::CwdChanged(_) => self.git_stale = true,
                ShellEvent::CommandFinished { exit_code } => {
                    self.git_stale = true;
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
        let snapshot = self.core.snapshot(focused);
        let visible = self.visible_cols();
        if snapshot.cols <= visible {
            self.h_offset = 0;
        } else {
            // Follow the cursor when it moves; otherwise leave a manual scroll alone.
            let col = snapshot.cursor.col;
            if col != self.last_cursor_col {
                if col < self.h_offset {
                    self.h_offset = col.saturating_sub(visible / 2);
                } else if col >= self.h_offset + visible {
                    self.h_offset = col + 1 - visible;
                }
                self.last_cursor_col = col;
            }
            self.h_offset = self.h_offset.min(snapshot.cols - visible);
        }
        snapshot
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

    pub fn git(&self) -> Option<&GitStatus> {
        self.git.as_ref()
    }

    fn refresh_git(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.git_stale) {
            return;
        }
        let Some(cwd) = self.core.cwd().cloned() else {
            return;
        };
        let read = cx
            .background_executor()
            .spawn(async move { GitStatus::read(&cwd) });
        self._git_task = Some(cx.spawn(async move |this, cx| {
            let git = read.await;
            let _ = this.update(cx, |session, cx| {
                session.git = git;
                cx.notify();
            });
        }));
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
            || self.core.mode().contains(TermMode::ALT_SCREEN)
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
            if mode.contains(TermMode::BRACKETED_PASTE) {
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
                if mode.contains(TermMode::BRACKETED_PASTE) {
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

        if self.handle_editing_key(event, cx) {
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
            .contains(TermMode::APP_CURSOR);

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

    /// Scrollback for the shell; mouse reports or arrow keys for programs that
    /// draw their own screen.
    pub fn handle_scroll_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let (cell_width, cell_height) = self.metrics.get().map_or((8.0, 18.0), |m| {
            (
                f32::from(m.cell_width).max(1.0),
                f32::from(m.cell_height).max(1.0),
            )
        });
        let (delta_x, delta_y) = match event.delta {
            gpui::ScrollDelta::Lines(p) => (p.x * 3.0, p.y),
            gpui::ScrollDelta::Pixels(p) => (
                f32::from(p.x) / cell_width,
                f32::from(p.y) / cell_height,
            ),
        };
        let lines = take_whole(&mut self.wheel_rest.1, delta_y);
        if lines != 0 {
            let (col, row) = self.point_to_cell(event.position).unwrap_or((0, 0));
            // Shift always reaches the scrollback, as in other terminals.
            let bytes = (!event.modifiers.shift)
                .then(|| wheel_bytes(self.core.mode(), lines, col, row))
                .flatten();
            match bytes {
                Some(bytes) => self.send_bytes(&bytes),
                None => self.core.scroll(lines),
            }
            cx.notify();
        }

        if self.core.cols() > self.visible_cols() {
            let columns = -take_whole(&mut self.wheel_rest.0, delta_x) as isize;
            if columns != 0 {
                let max = self.core.content_width().saturating_sub(self.visible_cols());
                self.h_offset = self.h_offset.saturating_add_signed(columns).min(max);
                cx.notify();
            }
        }
    }

    fn point_to_cell(&self, pos: gpui::Point<gpui::Pixels>) -> Option<(usize, usize)> {
        let metrics = self.metrics.get()?;
        let cw = f32::from(metrics.cell_width).max(1.0);
        let ch = f32::from(metrics.cell_height).max(1.0);
        let x = (f32::from(pos.x) - f32::from(metrics.pane_origin.x) - self.config.window.padding_x).max(0.0);
        let y = (f32::from(pos.y) - f32::from(metrics.pane_origin.y) - self.config.window.padding_y).max(0.0);
        let col = (x / cw) as usize + self.h_offset;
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

#[cfg(test)]
mod tests {
    use super::{TermMode, editing_sequence, take_whole, wheel_bytes};

    #[test]
    fn small_wheel_movements_add_up() {
        let mut rest = 0.0;
        let steps: Vec<i32> = (0..6).map(|_| take_whole(&mut rest, 0.4)).collect();
        assert_eq!(steps.iter().sum::<i32>(), 2);
        assert_eq!(take_whole(&mut rest, -1.0), -1);
    }

    #[test]
    fn wheel_goes_to_whoever_owns_the_screen() {
        assert_eq!(wheel_bytes(TermMode::ALTERNATE_SCROLL, 3, 0, 0), None);
        let pager = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel_bytes(pager, 2, 0, 0), Some(b"\x1b[A\x1b[A".to_vec()));
        assert_eq!(
            wheel_bytes(pager | TermMode::APP_CURSOR, -1, 0, 0),
            Some(b"\x1bOB".to_vec())
        );
        let mouse = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(wheel_bytes(mouse, -1, 4, 9), Some(b"\x1b[<65;5;10M".to_vec()));
    }

    #[test]
    fn line_editing_keys_in_the_shell() {
        let seq = |key, cmd, alt| editing_sequence(key, cmd, alt, false, false, false);
        assert_eq!(seq("left", true, false), Some(vec![0x01]));
        assert_eq!(seq("right", false, true), Some(b"\x1bf".to_vec()));
        assert_eq!(seq("backspace", true, false), Some(vec![0x15]));
        assert_eq!(seq("left", false, false), None);
    }

    #[test]
    fn full_screen_programs_get_modified_arrows() {
        let seq = |cmd, alt, ctrl| editing_sequence("left", cmd, alt, ctrl, false, true);
        assert_eq!(seq(false, true, false), Some(b"\x1b[1;3D".to_vec()));
        assert_eq!(seq(false, false, true), Some(b"\x1b[1;5D".to_vec()));
        assert_eq!(seq(true, false, false), None);
        assert_eq!(seq(false, false, false), None);
    }
}
