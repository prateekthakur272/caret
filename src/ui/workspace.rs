//! Caret workspace view: tabs, split panes, command palette, and status bar.

use std::sync::Arc;

use gpui::{
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, actions, div, px, rgba,
};

actions!(
    caret,
    [
        Quit,
        OpenSettings,
        OpenCommandPalette,
        NewTab,
        SplitRight,
        SplitDown,
        ClearScreen,
        ClosePane,
        ToggleSidebar,
        ToggleHistory,
        ToggleTabsGrid,
        CopySelection,
        PasteClipboard,
        MinimizeWindow,
        ZoomWindow,
    ]
);

use crate::engine::{CaretConfig, IntelEngine, PromptState, config_path};
use crate::ui::element::TerminalElement;
use crate::ui::popover::render_autocomplete_popover;
use crate::ui::session::TerminalSession;
use crate::ui::settings::{SettingsState, SettingsTab};
use crate::ui::theme::AppTheme;

/// Split axis for terminal panes inside a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

/// Binary layout tree for split panes within a single tab.
enum PaneNode {
    Leaf(Entity<TerminalSession>),
    Split {
        axis: SplitAxis,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    fn first_session(&self) -> Entity<TerminalSession> {
        match self {
            PaneNode::Leaf(s) => s.clone(),
            PaneNode::Split { first, .. } => first.first_session(),
        }
    }

    fn find_session(&self, id: u64) -> Option<Entity<TerminalSession>> {
        match self {
            PaneNode::Leaf(s) => (s_id(s) == id).then_some(s.clone()),
            PaneNode::Split { first, second, .. } => {
                first.find_session(id).or_else(|| second.find_session(id))
            }
        }
    }

    fn split_pane(
        &mut self,
        target_id: u64,
        axis: SplitAxis,
        new_session: Entity<TerminalSession>,
    ) -> bool {
        match self {
            PaneNode::Leaf(s) => {
                if s_id(s) == target_id {
                    let old = PaneNode::Leaf(s.clone());
                    let new_leaf = PaneNode::Leaf(new_session);
                    *self = PaneNode::Split {
                        axis,
                        first: Box::new(old),
                        second: Box::new(new_leaf),
                    };
                    true
                } else {
                    false
                }
            }
            PaneNode::Split { first, second, .. } => {
                first.split_pane(target_id, axis, new_session.clone())
                    || second.split_pane(target_id, axis, new_session)
            }
        }
    }

    fn remove_pane(self, target_id: u64) -> Option<PaneNode> {
        match self {
            PaneNode::Leaf(s) => {
                if s_id(&s) == target_id {
                    None
                } else {
                    Some(PaneNode::Leaf(s))
                }
            }
            PaneNode::Split {
                axis,
                first,
                second,
            } => {
                let f = first.remove_pane(target_id);
                let s = second.remove_pane(target_id);
                match (f, s) {
                    (Some(f), Some(s)) => Some(PaneNode::Split {
                        axis,
                        first: Box::new(f),
                        second: Box::new(s),
                    }),
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (None, None) => None,
                }
            }
        }
    }

    fn collect_sessions(&self, out: &mut Vec<Entity<TerminalSession>>) {
        match self {
            PaneNode::Leaf(s) => out.push(s.clone()),
            PaneNode::Split { first, second, .. } => {
                first.collect_sessions(out);
                second.collect_sessions(out);
            }
        }
    }
}

fn s_id(entity: &Entity<TerminalSession>) -> u64 {
    entity.entity_id().as_u64()
}

struct Tab {
    root: PaneNode,
    active_pane_id: u64,
}

#[derive(Debug, Clone, Copy)]
enum PaletteAction {
    NewTab,
    SplitRight,
    SplitDown,
    ClosePane,
    ToggleSuggestions,
    ToggleSidebar,
    ToggleTabsGrid,
    OpenPathsConfig,
    OpenScriptsConfig,
    OpenSshConfig,
    ShowConfigPath,
}

struct PaletteItem {
    label: &'static str,
    shortcut: &'static str,
    action: PaletteAction,
}

const PALETTE_ITEMS: &[PaletteItem] = &[
    PaletteItem {
        label: "New Tab",
        shortcut: "⌘T",
        action: PaletteAction::NewTab,
    },
    PaletteItem {
        label: "Split Pane Right",
        shortcut: "⌘D",
        action: PaletteAction::SplitRight,
    },
    PaletteItem {
        label: "Split Pane Down",
        shortcut: "⌘⇧D",
        action: PaletteAction::SplitDown,
    },
    PaletteItem {
        label: "Close Active Pane",
        shortcut: "⌘W",
        action: PaletteAction::ClosePane,
    },
    PaletteItem {
        label: "Toggle History Suggestions",
        shortcut: "⌃Space",
        action: PaletteAction::ToggleSuggestions,
    },
    PaletteItem {
        label: "Toggle Sidebar",
        shortcut: "⌘B",
        action: PaletteAction::ToggleSidebar,
    },
    PaletteItem {
        label: "Show All Tabs Grid",
        shortcut: "⌘⇧O",
        action: PaletteAction::ToggleTabsGrid,
    },
    PaletteItem {
        label: "Manage PATH Exports (.zshrc)",
        shortcut: "⌘,",
        action: PaletteAction::OpenPathsConfig,
    },
    PaletteItem {
        label: "Manage Reusable Scripts",
        shortcut: "",
        action: PaletteAction::OpenScriptsConfig,
    },
    PaletteItem {
        label: "Manage SSH Hosts",
        shortcut: "",
        action: PaletteAction::OpenSshConfig,
    },
    PaletteItem {
        label: "Show Config File Path",
        shortcut: "",
        action: PaletteAction::ShowConfigPath,
    },
];

/// Top-level Caret application view.
pub struct CaretWorkspace {
    pub(crate) config: CaretConfig,
    intel: Arc<IntelEngine>,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_session_id: u64,
    sidebar_open: bool,
    history_open: bool,
    history_query: String,
    history_entries: Vec<crate::engine::HistoryEntry>,
    pub(crate) split_menu_open: bool,
    pub(crate) tabs_grid_open: bool,
    hovered_tab: Option<usize>,
    hovered_tooltip: Option<(&'static str, &'static str, f32, bool)>, // (label, shortcut, top_px, is_right_rail)
    pub(crate) palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    pub(crate) settings: SettingsState,
    status_toast: Option<String>,
    last_saved_window_size: Option<(f32, f32)>,
}

impl CaretWorkspace {
    pub fn new(
        config: CaretConfig,
        intel: Arc<IntelEngine>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let init_size = (config.window.width, config.window.height);
        let mut ws = Self {
            config,
            intel,
            tabs: Vec::new(),
            active_tab: 0,
            next_session_id: 1,
            sidebar_open: true,
            history_open: false,
            history_query: String::new(),
            history_entries: Vec::new(),
            split_menu_open: false,
            tabs_grid_open: false,
            hovered_tab: None,
            hovered_tooltip: None,
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            settings: SettingsState::default(),
            status_toast: None,
            last_saved_window_size: Some(init_size),
        };
        ws.new_tab(window, cx);
        ws
    }

    fn spawn_session(&mut self, cwd: Option<std::path::PathBuf>, cx: &mut App) -> Entity<TerminalSession> {
        let id = self.next_session_id;
        self.next_session_id += 1;
        let cfg = self.config.clone();
        let intel = Arc::clone(&self.intel);
        cx.new(|cx| {
            TerminalSession::spawn(id, cfg, intel, cwd, cx).expect("failed to spawn terminal session")
        })
    }

    pub(crate) fn app_theme(&self) -> AppTheme {
        AppTheme::from_config(&self.config.theme)
    }

    fn has_modal_open(&self) -> bool {
        self.settings.open || self.palette_open || self.tabs_grid_open || self.split_menu_open
    }

    fn refresh_history(&mut self) {
        self.history_entries = crate::engine::HistoryStore::open_default()
            .and_then(|s| s.search(&self.history_query, 30))
            .unwrap_or_default();
    }

    pub(crate) fn refocus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active) = self.active_session() {
            let focus = active.read(cx).focus_handle().clone();
            focus.focus(window, cx);
        }
    }

    pub(crate) fn sync_scripts_to_sessions(&mut self, cx: &mut Context<Self>) {
        let mut sessions = Vec::new();
        for tab in &self.tabs {
            tab.root.collect_sessions(&mut sessions);
        }
        let scripts = self.config.scripts.clone();
        for session in sessions {
            session.update(cx, |s, _| s.update_scripts(scripts.clone()));
        }
    }

    pub(crate) fn sync_ssh_to_sessions(&mut self, cx: &mut Context<Self>) {
        let mut sessions = Vec::new();
        for tab in &self.tabs {
            tab.root.collect_sessions(&mut sessions);
        }
        let ssh_hosts = self.config.ssh_hosts.clone();
        for session in sessions {
            session.update(cx, |s, _| s.update_ssh_hosts(ssh_hosts.clone()));
        }
    }

    pub(crate) fn apply_theme_to_sessions(&mut self, cx: &mut Context<Self>) {
        let mut sessions = Vec::new();
        for tab in &self.tabs {
            tab.root.collect_sessions(&mut sessions);
        }
        let theme = self.config.theme.clone();
        for session in sessions {
            session.update(cx, |s, cx| {
                s.set_theme(theme.clone());
                cx.notify();
            });
        }
    }

    pub(crate) fn connect_ssh(
        &mut self,
        entry: crate::engine::SshEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_tab(window, cx);
        let cmd = format!("{}\r", entry.ssh_command());
        if let Some(session) = self.active_session() {
            session.update(cx, |s, cx| {
                s.send_bytes(cmd.as_bytes());
                cx.notify();
            });
        }
        self.status_toast = Some(format!("connecting to {}…", entry.display_target()));
        cx.notify();
    }

    pub fn active_session(&self) -> Option<Entity<TerminalSession>> {
        let tab = self.tabs.get(self.active_tab)?;
        tab.root
            .find_session(tab.active_pane_id)
            .or_else(|| Some(tab.root.first_session()))
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self
            .active_session()
            .and_then(|s| s.read(cx).cwd().cloned())
            .or_else(dirs::home_dir);
        let session = self.spawn_session(cwd, cx);
        let pane_id = s_id(&session);
        let focus = session.read(cx).focus_handle().clone();
        self.tabs.push(Tab {
            root: PaneNode::Leaf(session),
            active_pane_id: pane_id,
        });
        self.active_tab = self.tabs.len() - 1;
        focus.focus(window, cx);
        cx.notify();
    }

    fn split_active(&mut self, axis: SplitAxis, window: &mut Window, cx: &mut Context<Self>) {
        let cwd = self
            .active_session()
            .and_then(|s| s.read(cx).cwd().cloned())
            .or_else(dirs::home_dir);
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let target_id = tab.active_pane_id;
        let new_session = self.spawn_session(cwd, cx);
        let new_id = s_id(&new_session);
        let focus = new_session.read(cx).focus_handle().clone();

        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.root.split_pane(target_id, axis, new_session);
            tab.active_pane_id = new_id;
        }
        focus.focus(window, cx);
        cx.notify();
    }

    fn close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let target_id = self.tabs[self.active_tab].active_pane_id;
        let tab = self.tabs.remove(self.active_tab);
        if let Some(remaining) = tab.root.remove_pane(target_id) {
            let next_id = s_id(&remaining.first_session());
            self.tabs.insert(
                self.active_tab,
                Tab {
                    root: remaining,
                    active_pane_id: next_id,
                },
            );
        } else if !self.tabs.is_empty() && self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }

        if let Some(active) = self.active_session() {
            let focus = active.read(cx).focus_handle().clone();
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn filtered_palette(&self) -> Vec<&'static PaletteItem> {
        let q = self.palette_query.trim().to_lowercase();
        if q.is_empty() {
            return PALETTE_ITEMS.iter().collect();
        }
        PALETTE_ITEMS
            .iter()
            .filter(|item| item.label.to_lowercase().contains(&q))
            .collect()
    }

    fn execute_palette_action(
        &mut self,
        action: PaletteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_selected = 0;

        match action {
            PaletteAction::NewTab => self.new_tab(window, cx),
            PaletteAction::SplitRight => self.split_active(SplitAxis::Horizontal, window, cx),
            PaletteAction::SplitDown => self.split_active(SplitAxis::Vertical, window, cx),
            PaletteAction::ClosePane => self.close_active_pane(window, cx),
            PaletteAction::ToggleSuggestions => {
                if let Some(session) = self.active_session() {
                    session.update(cx, |s, cx| s.toggle_suggestions(cx));
                }
            }
            PaletteAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
            }
            PaletteAction::ToggleTabsGrid => {
                self.tabs_grid_open = !self.tabs_grid_open;
            }
            PaletteAction::OpenPathsConfig => {
                self.settings.open_modal(SettingsTab::Paths);
                cx.notify();
                return;
            }
            PaletteAction::OpenScriptsConfig => {
                self.settings.open_modal(SettingsTab::Scripts);
                cx.notify();
                return;
            }
            PaletteAction::OpenSshConfig => {
                self.settings.open_modal(SettingsTab::Ssh);
                cx.notify();
                return;
            }
            PaletteAction::ShowConfigPath => {
                self.status_toast = Some(format!("config: {}", config_path().display()));
            }
        }
        if let Some(active) = self.active_session() {
            let focus = active.read(cx).focus_handle().clone();
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn handle_workspace_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();

        #[cfg(target_os = "macos")]
        let cmd = mods.platform;
        #[cfg(not(target_os = "macos"))]
        let cmd = mods.control && mods.shift;

        // Settings modal shortcut (Cmd+, on macOS, Ctrl+Shift+, elsewhere)
        if cmd && key == "," {
            if self.settings.open {
                self.settings.close();
                self.refocus_active(window, cx);
            } else {
                self.open_settings(SettingsTab::Paths, cx);
            }
            cx.notify();
            return;
        }

        if self.settings.open {
            self.handle_settings_key_down(event, window, cx);
            return;
        }

        if cmd && !mods.shift && key == "y" {
            self.history_open = !self.history_open;
            if self.history_open {
                self.refresh_history();
            }
            cx.notify();
            return;
        }

        if self.history_open && !self.palette_open {
            match key {
                "escape" => {
                    self.history_open = false;
                    self.refocus_active(window, cx);
                    cx.notify();
                    return;
                }
                "backspace" => {
                    self.history_query.pop();
                    self.refresh_history();
                    cx.notify();
                    return;
                }
                "space" => {
                    self.history_query.push(' ');
                    self.refresh_history();
                    cx.notify();
                    return;
                }
                "enter" => {
                    if let Some(first) = self.history_entries.first() {
                        let cmd_line = format!("{}\r", first.command.trim());
                        if let Some(session) = self.active_session() {
                            session.update(cx, |s, cx| {
                                s.send_bytes(cmd_line.as_bytes());
                                cx.notify();
                            });
                        }
                        self.history_open = false;
                        self.refocus_active(window, cx);
                        cx.notify();
                    }
                    return;
                }
                _ => {
                    if !mods.control
                        && !mods.platform
                        && let Some(ch) = &event.keystroke.key_char
                    {
                        self.history_query.push_str(ch);
                        self.refresh_history();
                        cx.notify();
                        return;
                    }
                }
            }
        }

        // Command palette shortcuts
        if cmd && mods.shift && key == "p" {
            self.palette_open = !self.palette_open;
            self.palette_query.clear();
            self.palette_selected = 0;
            cx.notify();
            return;
        }

        if self.palette_open {
            let items = self.filtered_palette();
            match key {
                "escape" => {
                    self.palette_open = false;
                    self.palette_query.clear();
                    cx.notify();
                }
                "down" if !items.is_empty() => {
                    self.palette_selected = (self.palette_selected + 1) % items.len();
                    cx.notify();
                }
                "up" if !items.is_empty() => {
                    self.palette_selected = if self.palette_selected == 0 {
                        items.len() - 1
                    } else {
                        self.palette_selected - 1
                    };
                    cx.notify();
                }
                "enter" => {
                    if let Some(item) = items.get(self.palette_selected) {
                        let action = item.action;
                        self.execute_palette_action(action, window, cx);
                    }
                }
                "backspace" => {
                    self.palette_query.pop();
                    self.palette_selected = 0;
                    cx.notify();
                }
                _ => {
                    if let Some(ch) = &event.keystroke.key_char {
                        self.palette_query.push_str(ch);
                        self.palette_selected = 0;
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Workspace shortcuts
        if cmd && !mods.shift && key == "t" {
            self.new_tab(window, cx);
            return;
        }
        if cmd && mods.shift && key == "o" {
            self.tabs_grid_open = !self.tabs_grid_open;
            self.palette_open = false;
            self.split_menu_open = false;
            cx.notify();
            return;
        }
        if key == "escape" && self.tabs_grid_open {
            self.tabs_grid_open = false;
            self.refocus_active(window, cx);
            cx.notify();
            return;
        }
        if cmd && !mods.shift && key == "b" {
            self.sidebar_open = !self.sidebar_open;
            cx.notify();
            return;
        }
        if cmd && !mods.shift && key == "d" {
            self.split_active(SplitAxis::Horizontal, window, cx);
            return;
        }
        if cmd && mods.shift && key == "d" {
            self.split_active(SplitAxis::Vertical, window, cx);
            return;
        }
        if cmd && !mods.shift && key == "w" {
            self.close_active_pane(window, cx);
            return;
        }
        if cmd && !mods.shift && key.len() == 1 {
            let b = key.as_bytes()[0];
            if (b'1'..=b'9').contains(&b) {
                let target = (b - b'1') as usize;
                if target < self.tabs.len() {
                    self.active_tab = target;
                    if let Some(active) = self.active_session() {
                        let focus = active.read(cx).focus_handle().clone();
                        focus.focus(window, cx);
                    }
                    cx.notify();
                    return;
                }
            }
        }

        // Forward all other keys to the active terminal session
        if let Some(session) = self.active_session() {
            session.update(cx, |s, cx| s.handle_key_down(event, cx));
        }
    }

    fn render_pane_node(
        &self,
        node: &PaneNode,
        active_pane_id: u64,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match node {
            PaneNode::Leaf(session_entity) => {
                let pane_id = s_id(session_entity);
                let is_active = pane_id == active_pane_id;
                let t_pane = self.app_theme();
                let border_color = if is_active {
                    t_pane.border
                } else {
                    t_pane.border_subtle
                };

                let (snapshot, font_family, font_size, line_height, pad_x, pad_y, ghost, metrics_cell, copy_regions_cell, on_resize, popover_el) = {
                    let s = session_entity.clone();
                    let metrics_cell = s.read(cx).metrics_cell();
                    let copy_regions_cell = s.read(cx).copy_regions_cell();
                    let on_resize = s.read(cx).on_resize_callback();
                    let cfg = s.read(cx).config().clone();
                    let snapshot = s.update(cx, |sess, _| sess.snapshot(is_active));
                    let ghost = s.read(cx).ghost_text();
                    let metrics = metrics_cell.get();
                    let (suggestions, sel_idx, show_popover, input_len) = {
                        let r = s.read(cx);
                        let (items, idx, show) = r.popover_suggestions();
                        (items.to_vec(), idx, show, r.input_len_chars())
                    };
                    let t_pop = self.app_theme();
                    let popover_el = if is_active && show_popover {
                        metrics.and_then(|m| {
                            let anchor_x = (f32::from(m.cursor_origin.x)
                                - f32::from(m.cell_width) * (input_len as f32))
                                .max(cfg.window.padding_x);
                            render_autocomplete_popover(
                                &suggestions,
                                sel_idx,
                                anchor_x,
                                f32::from(m.cursor_origin.y),
                                f32::from(m.cell_height),
                                f32::from(m.pane_size.width),
                                f32::from(m.pane_size.height),
                                &cfg.font.family,
                                &t_pop,
                            )
                            .map(IntoElement::into_any_element)
                        })
                    } else {
                        None
                    };
                    (
                        snapshot,
                        cfg.font.family,
                        cfg.font.size,
                        cfg.font.line_height,
                        cfg.window.padding_x,
                        cfg.window.padding_y,
                        ghost,
                        metrics_cell,
                        copy_regions_cell,
                        on_resize,
                        popover_el,
                    )
                };

                let element = TerminalElement::new(
                    snapshot,
                    font_family,
                    font_size,
                    line_height,
                    pad_x,
                    pad_y,
                    ghost,
                    true,
                    metrics_cell,
                    copy_regions_cell,
                    on_resize,
                );

                let s_click = session_entity.clone();
                let s_move = session_entity.clone();
                let s_up = session_entity.clone();
                let s_scroll = session_entity.clone();

                let mut container = div()
                    .relative()
                    .flex_1()
                    .size_full()
                    .overflow_hidden()
                    .border_1()
                    .border_color(border_color)
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, ev, window, cx| {
                        if this.has_modal_open() {
                            return;
                        }
                        if let Some(tab) = this.tabs.get_mut(this.active_tab) {
                            tab.active_pane_id = pane_id;
                        }
                        let focus = s_click.read(cx).focus_handle().clone();
                        focus.focus(window, cx);
                        let copied = s_click.update(cx, |s, cx| s.handle_mouse_down(ev, cx));
                        if copied {
                            this.status_toast = Some("copied command output".to_string());
                        }
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(move |this, ev, _window, cx| {
                        if this.has_modal_open() {
                            return;
                        }
                        s_move.update(cx, |s, cx| s.handle_mouse_move(ev, cx));
                    }))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(move |this, ev, _window, cx| {
                        if this.has_modal_open() {
                            return;
                        }
                        s_up.update(cx, |s, cx| s.handle_mouse_up(ev, cx));
                    }))
                    .on_scroll(cx.listener(move |this, ev, _window, cx| {
                        if this.has_modal_open() {
                            return;
                        }
                        s_scroll.update(cx, |s, cx| s.handle_scroll_wheel(ev, cx));
                    }))
                    .child(element);

                if let Some(popover) = popover_el {
                    container = container.child(popover);
                }

                container.into_any_element()
            }
            PaneNode::Split {
                axis,
                first,
                second,
            } => {
                let first_el = self.render_pane_node(first, active_pane_id, cx);
                let second_el = self.render_pane_node(second, active_pane_id, cx);
                let container = match axis {
                    SplitAxis::Horizontal => div().flex().flex_row().flex_1().size_full(),
                    SplitAxis::Vertical => div().flex().flex_col().flex_1().size_full(),
                };
                container.child(first_el).child(second_el).into_any_element()
            }
        }
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        let left_pad = px(84.0);
        #[cfg(not(target_os = "macos"))]
        let left_pad = px(12.0);

        let t = self.app_theme();
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(38.0))
            .pl(left_pad)
            .pr(px(12.0))
            .gap(px(6.0))
            .bg(t.chrome_bg)
            .border_b_1()
            .border_color(t.border_subtle);

        let toolbar_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(if active { t.accent_soft } else { t.surface_bg })
                .border_1()
                .border_color(if active { t.accent } else { t.border })
                .text_size(px(11.0))
                .text_color(if active { t.accent } else { t.text_muted })
                .hover(|s| s.bg(t.surface_hover).border_color(t.accent).text_color(t.text))
                .child(label)
        };

        // Left-side sidebar icon button (next to macOS traffic lights)
        bar = bar.child(
            div()
                .id("sidebar-btn")
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .rounded(px(6.0))
                .bg(if self.sidebar_open {
                    t.accent_soft
                } else {
                    t.surface_bg
                })
                .border_1()
                .border_color(if self.sidebar_open {
                    t.accent
                } else {
                    t.border
                })
                .text_size(px(13.0))
                .text_color(if self.sidebar_open {
                    t.accent
                } else {
                    t.text_muted
                })
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hovered_tooltip = Some(("Toggle Sidebar", "⌘B", 42.0, false));
                    } else if this.hovered_tooltip.is_some_and(|t| t.0 == "Toggle Sidebar") {
                        this.hovered_tooltip = None;
                    }
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar_open = !this.sidebar_open;
                    cx.notify();
                }))
                .child("◧"),
        );

        // Right-side IDE toolbar (with draggable / double-click-to-zoom spacer)
        bar = bar
            .child(
                div()
                    .id("titlebar-drag-area")
                    .flex_1()
                    .h_full()
                    .on_mouse_down(gpui::MouseButton::Left, |ev, window, _cx| {
                        if ev.click_count == 2 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        toolbar_btn("palette-btn", "⌘⇧P", self.palette_open).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.palette_open = !this.palette_open;
                                this.palette_query.clear();
                                this.palette_selected = 0;
                                cx.notify();
                            }),
                        ),
                    ),
            );

        bar
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let section_label = |title: &'static str| {
            div()
                .text_size(px(10.0))
                .text_color(t.text_dim)
                .px(px(6.0))
                .pb(px(4.0))
                .child(title)
        };

        // TABS section (vertical sidebar tabs)
        let mut tabs_section = div().flex().flex_col().gap(px(3.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_label("TABS"))
                .child(
                    div()
                        .id("sb-new-tab-top")
                        .px(px(5.0))
                        .rounded(px(3.0))
                        .text_size(px(10.0))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().accent_soft).text_color(self.app_theme().accent))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_tab(window, cx);
                        }))
                        .child("+ New"),
                ),
        );

        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab;
            let is_hovered = self.hovered_tab == Some(idx);
            let title = tab
                .root
                .find_session(tab.active_pane_id)
                .map(|s| s.read(cx).tab_title())
                .unwrap_or_else(|| "shell".to_string());

            tabs_section = tabs_section.child(
                div()
                    .id(("sb-tab", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(if is_active {
                        t.surface_active
                    } else {
                        gpui::Hsla::from(rgba(0x00000000)).into()
                    })
                    .border_1()
                    .border_color(if is_active {
                        t.accent
                    } else {
                        gpui::Hsla::from(rgba(0x00000000)).into()
                    })
                    .hover(|s| s.bg(t.surface_hover))
                    .text_size(px(12.0))
                    .text_color(if is_active {
                        t.text
                    } else {
                        t.text_muted
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.hovered_tab = Some(idx);
                        } else if this.hovered_tab == Some(idx) {
                            this.hovered_tab = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active_tab = idx;
                        if let Some(active) = this.active_session() {
                            let focus = active.read(cx).focus_handle().clone();
                            focus.focus(window, cx);
                        }
                        cx.notify();
                    }))
                    .child(title)
                    .child(
                        div()
                            .id(("sb-tab-close", idx))
                            .px(px(3.0))
                            .rounded(px(3.0))
                            .text_size(px(11.0))
                            .text_color(if is_hovered {
                                self.app_theme().text_muted
                            } else {
                                gpui::Hsla::from(rgba(0x00000000))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.active_tab = idx;
                                this.close_active_pane(window, cx);
                            }))
                            .child(if is_hovered { "×" } else { "" }),
                    ),
            );
        }

        // SCRIPTS section
        let mut scripts_section = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_label("SCRIPTS"))
                .child(
                    div()
                        .id("sb-new-script")
                        .px(px(5.0))
                        .rounded(px(3.0))
                        .text_size(px(10.0))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().accent_soft).text_color(self.app_theme().accent))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings(SettingsTab::Scripts, cx);
                        }))
                        .child("+ New"),
                ),
        );

        if self.config.scripts.is_empty() {
            scripts_section = scripts_section.child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(self.app_theme().text_dim)
                    .child("No scripts yet"),
            );
        } else {
            for (idx, script) in self.config.scripts.iter().enumerate() {
                let cmd = script.command.clone();
                scripts_section = scripts_section.child(
                    div()
                        .id(("sb-script", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .bg(self.app_theme().surface_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .text_size(px(11.5))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().surface_hover).border_color(self.app_theme().border))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(session) = this.active_session() {
                                let line = format!("{}\r", cmd.trim());
                                session.update(cx, |s, cx| {
                                    s.send_bytes(line.as_bytes());
                                    cx.notify();
                                });
                            }
                            this.refocus_active(window, cx);
                            cx.notify();
                        }))
                        .child(script.name.clone())
                        .child(div().text_size(px(10.0)).text_color(self.app_theme().accent).child("▶")),
                );
            }
        }

        // SSH quick-connect section
        let mut ssh_section = div().flex().flex_col().gap(px(3.0)).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_label("SSH"))
                .child(
                    div()
                        .id("sb-new-ssh")
                        .px(px(5.0))
                        .rounded(px(3.0))
                        .text_size(px(10.0))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().accent_soft).text_color(self.app_theme().accent))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_settings(SettingsTab::Ssh, cx);
                        }))
                        .child("+ New"),
                ),
        );

        if self.config.ssh_hosts.is_empty() {
            ssh_section = ssh_section.child(
                div()
                    .px(px(6.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(self.app_theme().text_dim)
                    .child("No hosts yet"),
            );
        } else {
            for (idx, host) in self.config.ssh_hosts.iter().enumerate() {
                let entry_conn = host.clone();
                ssh_section = ssh_section.child(
                    div()
                        .id(("sb-ssh", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(4.0))
                        .bg(self.app_theme().surface_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .text_size(px(11.5))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().surface_hover).border_color(self.app_theme().border))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.connect_ssh(entry_conn.clone(), window, cx);
                        }))
                        .child(host.name.clone())
                        .child(div().text_size(px(10.0)).text_color(self.app_theme().text_muted).child("↗")),
                );
            }
        }

        // Bottom-docked sidebar footer: New Tab & Settings
        let docked_footer = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .pt(px(10.0))
            .border_t_1()
            .border_color(t.border_subtle)
            .child(
                div()
                    .id("sb-dock-new-tab")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(t.surface_bg)
                    .border_1()
                    .border_color(t.border)
                    .text_size(px(12.0))
                    .text_color(t.text)
                    .hover(|s| s.bg(t.surface_hover).border_color(t.accent))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_tab(window, cx);
                    }))
                    .child("+ New Tab")
                    .child(div().text_size(px(10.0)).text_color(t.text_muted).child("⌘T")),
            )
            .child(
                div()
                    .id("sb-dock-settings")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if self.settings.open {
                        t.accent_soft
                    } else {
                        gpui::Hsla::from(rgba(0x00000000)).into()
                    })
                    .border_1()
                    .border_color(if self.settings.open {
                        t.accent
                    } else {
                        gpui::Hsla::from(rgba(0x00000000)).into()
                    })
                    .text_size(px(12.0))
                    .text_color(if self.settings.open {
                        t.accent
                    } else {
                        t.text_muted
                    })
                    .hover(|s| s.bg(t.surface_hover).text_color(t.text))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_settings(SettingsTab::Paths, cx);
                    }))
                    .child("Settings")
                    .child(div().text_size(px(10.0)).text_color(t.text_dim).child("⌘,")),
            );

        div()
            .w(px(212.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(10.0))
            .bg(t.chrome_bg)
            .border_r_1()
            .border_color(t.border_subtle)
            .child(tabs_section)
            .child(scripts_section)
            .child(ssh_section)
            .child(div().flex_1())
            .child(docked_footer)
    }

    fn render_history_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let search_display = if self.history_query.is_empty() {
            "Search history...".to_string()
        } else {
            self.history_query.clone()
        };

        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .flex_1()
            .overflow_hidden();

        if self.history_entries.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(10.0))
                    .text_size(px(11.5))
                    .text_color(self.app_theme().text_dim)
                    .child("No history entries found."),
            );
        } else {
            for (idx, entry) in self.history_entries.iter().enumerate() {
                let cmd_run = entry.command.clone();
                let cmd_copy = entry.command.clone();
                let exit_badge = entry.exit_code.map(|code| {
                    let ok = code == 0;
                    div()
                        .px(px(4.5))
                        .py(px(0.5))
                        .rounded_full()
                        .bg(if ok { self.app_theme().surface_bg } else { self.app_theme().surface_hover })
                        .text_size(px(9.5))
                        .text_color(if ok { self.app_theme().success } else { self.app_theme().danger })
                        .child(format!("{code}"))
                });

                let mut meta = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0));
                let mut left_meta = div().flex().flex_row().items_center().gap(px(5.0));
                if let Some(badge) = exit_badge {
                    left_meta = left_meta.child(badge);
                }
                if let Some(cwd) = &entry.cwd {
                    let short = std::path::Path::new(cwd)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(cwd.as_str())
                        .to_string();
                    left_meta = left_meta.child(
                        div().text_size(px(10.0)).text_color(self.app_theme().text_dim).child(short),
                    );
                }
                meta = meta.child(left_meta).child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id(("hp-run", idx))
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(self.app_theme().accent_soft)
                                .text_size(px(10.0))
                                .text_color(self.app_theme().accent)
                                .hover(|s| s.bg(self.app_theme().surface_active))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let line = format!("{}\r", cmd_run.trim());
                                    if let Some(session) = this.active_session() {
                                        session.update(cx, |s, cx| {
                                            s.send_bytes(line.as_bytes());
                                            cx.notify();
                                        });
                                    }
                                    this.refocus_active(window, cx);
                                    cx.notify();
                                }))
                                .child("▶ Run"),
                        )
                        .child(
                            div()
                                .id(("hp-copy", idx))
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(self.app_theme().surface_bg)
                                .text_size(px(10.0))
                                .text_color(self.app_theme().text_muted)
                                .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        cmd_copy.clone(),
                                    ));
                                    this.status_toast = Some("copied command".to_string());
                                    cx.notify();
                                }))
                                .child("Copy"),
                        ),
                );

                list = list.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(self.app_theme().surface_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .hover(|s| s.border_color(self.app_theme().border))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(self.app_theme().text)
                                .child(entry.command.clone()),
                        )
                        .child(meta),
                );
            }
        }

        let t = self.app_theme();
        div()
            .w(px(268.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(10.0))
            .bg(t.chrome_bg)
            .border_l_1()
            .border_color(t.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("HISTORY"),
                    )
                    .child(
                        div()
                            .id("hp-close")
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .text_size(px(11.0))
                            .text_color(self.app_theme().text_muted)
                            .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.history_open = false;
                                this.refocus_active(window, cx);
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            .child(
                div()
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(self.app_theme().canvas_bg)
                    .border_1()
                    .border_color(self.app_theme().accent)
                    .text_size(px(11.5))
                    .text_color(if self.history_query.is_empty() {
                        self.app_theme().text_dim
                    } else {
                        self.app_theme().text
                    })
                    .child(search_display),
            )
            .child(list)
    }

    fn render_right_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let hovered_label = self.hovered_tooltip.map(|t| t.0);
        let icon_color = |active: bool, is_hov: bool| {
            if active {
                t.accent
            } else if is_hov {
                t.text
            } else {
                t.text_muted
            }
        };

        let icon_btn = |id: &'static str,
                        content: gpui::AnyElement,
                        active: bool,
                        label: &'static str,
                        shortcut: &'static str,
                        top_px: f32| {
            let is_hov = hovered_label == Some(label);
            div()
                .id(id)
                .w(px(28.0))
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(if active {
                    self.app_theme().accent_soft
                } else if is_hov {
                    self.app_theme().surface_hover
                } else {
                    gpui::Hsla::from(rgba(0x00000000))
                })
                .border_1()
                .border_color(if active {
                    self.app_theme().accent
                } else if is_hov {
                    self.app_theme().border
                } else {
                    gpui::Hsla::from(rgba(0x00000000))
                })
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        this.hovered_tooltip = Some((label, shortcut, top_px, true));
                    } else if this.hovered_tooltip.is_some_and(|t| t.0 == label) {
                        this.hovered_tooltip = None;
                    }
                    cx.notify();
                }))
                .child(content)
        };

        // Crisp 2×2 vector grid icon for Tabs Grid
        let c_tabs = icon_color(self.tabs_grid_open, hovered_label == Some("Tabs Grid"));
        let tabs_icon = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.0))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.2)).border_1().border_color(c_tabs))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.2)).border_1().border_color(c_tabs)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(2.0))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.2)).border_1().border_color(c_tabs))
                    .child(div().w(px(5.0)).h(px(5.0)).rounded(px(1.2)).border_1().border_color(c_tabs)),
            )
            .into_any_element();

        // Crisp vertical split-pane vector icon (side-by-side)
        let c_sr = icon_color(false, hovered_label == Some("Split Right"));
        let split_right_icon = div()
            .w(px(13.5))
            .h(px(12.5))
            .rounded(px(2.0))
            .border_1()
            .border_color(c_sr)
            .flex()
            .flex_row()
            .child(div().flex_1().h_full().border_r_1().border_color(c_sr))
            .child(div().flex_1().h_full())
            .into_any_element();

        // Crisp horizontal split-pane vector icon (top/bottom)
        let c_sd = icon_color(false, hovered_label == Some("Split Down"));
        let split_down_icon = div()
            .w(px(13.5))
            .h(px(12.5))
            .rounded(px(2.0))
            .border_1()
            .border_color(c_sd)
            .flex()
            .flex_col()
            .child(div().flex_1().w_full().border_b_1().border_color(c_sd))
            .child(div().flex_1().w_full())
            .into_any_element();

        // Crisp clear-lines vector icon
        let c_cl = icon_color(false, hovered_label == Some("Clear Screen"));
        let clear_icon = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.5))
            .child(div().w(px(12.0)).h(px(1.3)).rounded_full().bg(c_cl))
            .child(div().w(px(8.5)).h(px(1.3)).rounded_full().bg(c_cl))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(1.5))
                    .child(div().w(px(6.0)).h(px(1.3)).rounded_full().bg(c_cl))
                    .child(div().text_size(px(8.0)).text_color(c_cl).child("×")),
            )
            .into_any_element();

        // Crisp clock vector icon for History
        let c_hi = icon_color(self.history_open, hovered_label == Some("History"));
        let history_icon = div()
            .w(px(13.5))
            .h(px(13.5))
            .rounded_full()
            .border_1()
            .border_color(c_hi)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(div().w(px(1.3)).h(px(4.2)).bg(c_hi))
                    .child(div().w(px(3.8)).h(px(1.3)).bg(c_hi)),
            )
            .into_any_element();

        // Balanced Command Palette icon
        let c_pal = icon_color(self.palette_open, hovered_label == Some("Command Palette"));
        let palette_icon = div()
            .text_size(px(14.5))
            .text_color(c_pal)
            .child("⌘")
            .into_any_element();

        div()
            .w(px(40.0))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .py(px(8.0))
            .gap(px(5.0))
            .bg(t.chrome_bg)
            .border_l_1()
            .border_color(t.border_subtle)
            .child(
                icon_btn("rail-tabs", tabs_icon, self.tabs_grid_open, "Tabs Grid", "⌘⇧O", 46.0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tabs_grid_open = !this.tabs_grid_open;
                        this.split_menu_open = false;
                        this.palette_open = false;
                        cx.notify();
                    })),
            )
            .child(
                icon_btn("rail-split-r", split_right_icon, false, "Split Right", "⌘D", 79.0)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_active(SplitAxis::Horizontal, window, cx);
                    })),
            )
            .child(
                icon_btn("rail-split-d", split_down_icon, false, "Split Down", "⌘⇧D", 112.0)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_active(SplitAxis::Vertical, window, cx);
                    })),
            )
            .child(
                icon_btn("rail-clear", clear_icon, false, "Clear Screen", "⌘K", 145.0).on_click(
                    cx.listener(|this, _, window, cx| {
                        if let Some(session) = this.active_session() {
                            session.update(cx, |s, cx| {
                                s.clear_screen();
                                cx.notify();
                            });
                        }
                        this.refocus_active(window, cx);
                        cx.notify();
                    }),
                ),
            )
            .child(
                icon_btn("rail-history", history_icon, self.history_open, "History", "⌘Y", 178.0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history_open = !this.history_open;
                        if this.history_open {
                            this.refresh_history();
                        }
                        cx.notify();
                    })),
            )
            .child(
                icon_btn(
                    "rail-palette",
                    palette_icon,
                    self.palette_open,
                    "Command Palette",
                    "⌘⇧P",
                    211.0,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.palette_open = !this.palette_open;
                    this.palette_query.clear();
                    this.palette_selected = 0;
                    cx.notify();
                })),
            )
    }

    fn render_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let (cwd_text, git_branch, dims_text, state_text, state_color) = if let Some(session) = self.active_session() {
            let s = session.read(cx);
            let branch = s
                .cwd()
                .and_then(|p| crate::engine::read_git_branch(p));
            let cwd = s
                .cwd()
                .map(|p| {
                    let full = p.display().to_string();
                    if let Some(home) = dirs::home_dir() {
                        let home_str = home.display().to_string();
                        if full == home_str {
                            return "~".to_string();
                        }
                        if let Some(rest) = full.strip_prefix(&home_str) {
                            return format!("~{rest}");
                        }
                    }
                    full
                })
                .unwrap_or_else(|| "~".to_string());
            let (cols, rows) = s.dimensions();
            let (st, sc) = if !s.alive() {
                ("exited", self.app_theme().danger)
            } else {
                match s.prompt_state() {
                    PromptState::CommandRunning => ("running", self.app_theme().warning),
                    PromptState::CommandFinished(Some(0)) => ("ok", self.app_theme().success),
                    PromptState::CommandFinished(Some(_)) => ("error", self.app_theme().danger),
                    _ => ("ready", self.app_theme().success),
                }
            };
            (cwd, branch, format!("{cols}×{rows}"), st, sc)
        } else {
            ("~".to_string(), None, "0×0".to_string(), "idle", self.app_theme().text_muted)
        };

        let left_text = self.status_toast.clone().unwrap_or(cwd_text);

        let mut left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(div().text_color(state_color).child(format!("● {state_text}")))
            .child(left_text);

        if let Some(branch) = git_branch {
            left_group = left_group.child(
                div()
                    .text_color(self.app_theme().git)
                    .child(format!("⎇ {branch}")),
            );
        }

        let t = self.app_theme();
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(26.0))
            .px(px(12.0))
            .bg(t.chrome_bg)
            .border_t_1()
            .border_color(t.border_subtle)
            .text_size(px(11.0))
            .text_color(t.text_muted)
            .child(left_group)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().text_color(t.text_dim).child("⌘B sidebar"))
                    .child(div().text_color(t.text_dim).child("⌘K clear"))
                    .child("local-only")
                    .child(dims_text),
            )
    }

    fn render_split_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let menu_item = |id: &'static str, label: &'static str, shortcut: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(4.0))
                .text_size(px(12.0))
                .text_color(self.app_theme().text)
                .hover(|s| s.bg(self.app_theme().accent_soft))
                .child(label)
                .child(div().text_size(px(10.5)).text_color(self.app_theme().text_muted).child(shortcut))
        };

        div()
            .absolute()
            .top(px(42.0))
            .right(px(108.0))
            .w(px(196.0))
            .p(px(4.0))
            .rounded(px(7.0))
            .bg(self.app_theme().surface_bg)
            .border_1()
            .border_color(self.app_theme().border)
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                menu_item("split-menu-right", "Split Right", "⌘D").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.split_menu_open = false;
                        this.split_active(SplitAxis::Horizontal, window, cx);
                    },
                )),
            )
            .child(
                menu_item("split-menu-down", "Split Down", "⌘⇧D").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.split_menu_open = false;
                        this.split_active(SplitAxis::Vertical, window, cx);
                    },
                )),
            )
            .child(div().h(px(1.0)).my(px(2.0)).bg(self.app_theme().border_subtle))
            .child(
                menu_item("split-menu-close", "Close Active Pane", "⌘W").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.split_menu_open = false;
                        this.close_active_pane(window, cx);
                    },
                )),
            )
    }

    fn render_tabs_grid(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut cards = Vec::with_capacity(self.tabs.len());
        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab;
            let session_opt = tab.root.find_session(tab.active_pane_id);
            let (title, cwd_label, branch, preview) = if let Some(s) = session_opt {
                let title = s.read(cx).tab_title();
                let cwd_opt = s.read(cx).cwd().cloned();
                let branch = cwd_opt.as_deref().and_then(crate::engine::read_git_branch);
                let cwd_label = cwd_opt
                    .map(|p| {
                        let full = p.display().to_string();
                        if let Some(home) = dirs::home_dir() {
                            let hs = home.display().to_string();
                            if full == hs {
                                return "~".to_string();
                            }
                            if let Some(rest) = full.strip_prefix(&hs) {
                                return format!("~{rest}");
                            }
                        }
                        full
                    })
                    .unwrap_or_else(|| "~".to_string());
                let preview = s.update(cx, |sess, _| sess.preview_lines(10));
                (title, cwd_label, branch, preview)
            } else {
                ("shell".to_string(), "~".to_string(), None, Vec::new())
            };

            let mut preview_box = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(10.0))
                .h(px(152.0))
                .overflow_hidden()
                .bg(self.app_theme().canvas_bg)
                .font_family(self.config.font.family.clone())
                .text_size(px(10.0))
                .text_color(self.app_theme().text);

            if preview.is_empty() {
                preview_box = preview_box.child(
                    div().text_color(self.app_theme().text_dim).child("(empty terminal)"),
                );
            } else {
                for line in preview {
                    let color = if line.starts_with("❯ ") {
                        self.app_theme().accent
                    } else if line.to_ascii_lowercase().contains("error") {
                        self.app_theme().danger
                    } else {
                        self.app_theme().text_muted
                    };
                    preview_box = preview_box.child(div().text_color(color).child(line));
                }
            }

            let header = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(7.0))
                .bg(self.app_theme().surface_bg)
                .border_b_1()
                .border_color(self.app_theme().border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded_full()
                                .bg(if is_active {
                                    self.app_theme().accent
                                } else {
                                    self.app_theme().text_dim
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(self.app_theme().text)
                                .child(title),
                        ),
                )
                .child(
                    div()
                        .id(("grid-tab-close", idx))
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .text_size(px(11.0))
                        .text_color(self.app_theme().text_muted)
                        .hover(|s| s.bg(self.app_theme().surface_hover).text_color(self.app_theme().danger))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.active_tab = idx;
                            this.close_active_pane(window, cx);
                        }))
                        .child("×"),
                );

            let mut footer = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(5.0))
                .bg(self.app_theme().chrome_bg)
                .border_t_1()
                .border_color(self.app_theme().border_subtle)
                .text_size(px(10.0))
                .text_color(self.app_theme().text_dim)
                .child(cwd_label);

            if let Some(b) = branch {
                footer = footer.child(div().text_color(self.app_theme().git).child(format!("⎇ {b}")));
            }

            let card = div()
                .id(("grid-tab-card", idx))
                .w(px(280.0))
                .rounded(px(9.0))
                .overflow_hidden()
                .bg(self.app_theme().canvas_bg)
                .border_1()
                .border_color(if is_active {
                    self.app_theme().accent
                } else {
                    self.app_theme().border
                })
                .shadow_md()
                .flex()
                .flex_col()
                .hover(|s| s.border_color(self.app_theme().accent))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.active_tab = idx;
                    this.tabs_grid_open = false;
                    this.refocus_active(window, cx);
                    cx.notify();
                }))
                .child(header)
                .child(preview_box)
                .child(footer);

            cards.push(card);
        }

        let mut grid = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(14.0))
            .justify_center();

        for card in cards {
            grid = grid.child(card);
        }

        // "+ New Tab" card at the end of the grid
        grid = grid.child(
            div()
                .id("grid-new-tab-card")
                .w(px(280.0))
                .h(px(214.0))
                .rounded(px(9.0))
                .bg(self.app_theme().surface_bg.opacity(0.65))
                .border_1()
                .border_color(self.app_theme().border)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .text_color(self.app_theme().text_muted)
                .hover(|s| s.bg(self.app_theme().surface_hover).border_color(self.app_theme().accent).text_color(self.app_theme().text))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.tabs_grid_open = false;
                    this.new_tab(window, cx);
                }))
                .child(div().text_size(px(24.0)).child("+"))
                .child(div().text_size(px(12.0)).child("New Terminal Tab")),
        );

        let top_bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .max_w(px(920.0))
            .pb(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .text_color(self.app_theme().text)
                            .child("Open Terminal Tabs"),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded_full()
                            .bg(self.app_theme().border_subtle)
                            .text_size(px(11.0))
                            .text_color(self.app_theme().text_muted)
                            .child(format!("{}", self.tabs.len())),
                    ),
            )
            .child(
                div()
                    .id("grid-close-btn")
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(self.app_theme().border_subtle)
                    .border_1()
                    .border_color(self.app_theme().border)
                    .text_size(px(11.0))
                    .text_color(self.app_theme().text_muted)
                    .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.tabs_grid_open = false;
                        this.refocus_active(window, cx);
                        cx.notify();
                    }))
                    .child("Esc"),
            );

        div()
            .id("tabs-grid-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(self.app_theme().shell_bg.opacity(0.92))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .child(top_bar)
            .child(grid)
    }

    fn render_command_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.filtered_palette();
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (idx, item) in items.iter().enumerate() {
            let selected = idx == self.palette_selected;
            let action = item.action;
            list = list.child(
                div()
                    .id(("palette-item", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(if selected {
                        self.app_theme().accent_soft
                    } else {
                        gpui::Hsla::from(rgba(0x00000000))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_palette_action(action, window, cx);
                    }))
                    .child(div().text_size(px(13.0)).text_color(self.app_theme().text).child(item.label))
                    .child(div().text_size(px(11.0)).text_color(self.app_theme().text_muted).child(item.shortcut)),
            );
        }

        let query_display = if self.palette_query.is_empty() {
            "Type a command...".to_string()
        } else {
            self.palette_query.clone()
        };

        div()
            .id("palette-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(0x00000066))
            .flex()
            .justify_center()
            .pt(px(54.0))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.palette_open = false;
                this.palette_query.clear();
                this.refocus_active(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .w(px(460.0))
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(self.app_theme().surface_bg.opacity(0.97))
                    .border_1()
                    .border_color(self.app_theme().border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(self.app_theme().canvas_bg)
                            .border_1()
                            .border_color(self.app_theme().accent)
                            .text_size(px(13.0))
                            .text_color(if self.palette_query.is_empty() {
                                self.app_theme().text_dim
                            } else {
                                self.app_theme().text
                            })
                            .child(query_display),
                    )
                    .child(list),
            )
    }
}

impl Render for CaretWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_size = window.bounds().size;
        let w = f32::from(win_size.width);
        let h = f32::from(win_size.height);
        if w >= 300.0 && h >= 200.0 {
            let changed = match self.last_saved_window_size {
                Some((lw, lh)) => (w - lw).abs() >= 2.0 || (h - lh).abs() >= 2.0,
                None => true,
            };
            if changed {
                self.last_saved_window_size = Some((w, h));
                self.config.window.width = w.round();
                self.config.window.height = h.round();
                let _ = self.config.save();
            }
        }

        let active_focus = self
            .active_session()
            .map(|s| s.read(cx).focus_handle().clone());

        let body = if let Some(tab) = self.tabs.get(self.active_tab) {
            self.render_pane_node(&tab.root, tab.active_pane_id, cx)
        } else {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(10.0))
                .bg(self.app_theme().canvas_bg)
                .child(
                    div()
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(10.0))
                        .bg(self.app_theme().surface_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(18.0))
                        .text_color(self.app_theme().accent)
                        .child("▸_"),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .text_color(self.app_theme().text)
                        .child("No terminal open"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(self.app_theme().text_muted)
                        .child("Press ⌘T or click below to start a new session."),
                )
                .child(
                    div()
                        .id("empty-new-tab-btn")
                        .mt(px(4.0))
                        .px(px(14.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(self.app_theme().accent_soft)
                        .border_1()
                        .border_color(self.app_theme().accent)
                        .text_size(px(12.0))
                        .text_color(self.app_theme().accent)
                        .hover(|s| s.bg(self.app_theme().surface_active).border_color(self.app_theme().accent))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_tab(window, cx);
                        }))
                        .child("+ New Terminal"),
                )
                .into_any_element()
        };

        let mut main_area = div().flex().flex_row().flex_1().min_h_0();
        if self.sidebar_open {
            main_area = main_area.child(self.render_sidebar(cx));
        }
        let t = self.app_theme();
        main_area = main_area
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .bg(t.shell_bg)
                    .child(body),
            );
        if self.history_open {
            main_area = main_area.child(self.render_history_panel(cx));
        }
        main_area = main_area.child(self.render_right_rail(cx));

        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.shell_bg)
            .text_color(t.text)
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.open_settings(SettingsTab::Paths, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenCommandPalette, _, cx| {
                this.palette_open = !this.palette_open;
                this.palette_query.clear();
                this.palette_selected = 0;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewTab, window, cx| {
                this.new_tab(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SplitRight, window, cx| {
                this.split_active(SplitAxis::Horizontal, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| {
                this.split_active(SplitAxis::Vertical, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearScreen, window, cx| {
                if let Some(session) = this.active_session() {
                    session.update(cx, |s, cx| {
                        s.clear_screen();
                        cx.notify();
                    });
                }
                this.refocus_active(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                this.close_active_pane(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.sidebar_open = !this.sidebar_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleHistory, _, cx| {
                this.history_open = !this.history_open;
                if this.history_open {
                    this.refresh_history();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleTabsGrid, _, cx| {
                this.tabs_grid_open = !this.tabs_grid_open;
                this.split_menu_open = false;
                this.palette_open = false;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                if let Some(session) = this.active_session() {
                    session.update(cx, |s, cx| {
                        s.copy_selection_to_clipboard(cx);
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &PasteClipboard, _, cx| {
                if let Some(session) = this.active_session() {
                    session.update(cx, |s, cx| {
                        s.paste_from_clipboard(cx);
                    });
                }
            }))
            .on_action(cx.listener(|_this, _: &MinimizeWindow, window, _cx| {
                window.minimize_window();
            }))
            .on_action(cx.listener(|_this, _: &ZoomWindow, window, _cx| {
                window.zoom_window();
            }))
            .on_key_down(cx.listener(Self::handle_workspace_key_down))
            .child(self.render_tab_bar(cx))
            .child(main_area)
            .child(self.render_status_bar(cx));

        if let Some(fh) = active_focus {
            root = root.track_focus(&fh);
        }

        if self.split_menu_open {
            root = root.child(self.render_split_menu(cx));
        }

        if self.tabs_grid_open {
            root = root.child(self.render_tabs_grid(cx));
        }

        if self.palette_open {
            root = root.child(self.render_command_palette(cx));
        }

        if self.settings.open {
            root = root.child(self.render_settings_modal(cx));
        }

        if let Some((label, shortcut, top_px, is_right_rail)) = self.hovered_tooltip
            && !self.has_modal_open()
        {
            let mut tip = div()
                .absolute()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(9.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(self.app_theme().surface_bg)
                .border_1()
                .border_color(self.app_theme().border)
                .shadow_md()
                .text_size(px(11.0))
                .text_color(self.app_theme().text)
                .child(label)
                .child(div().text_size(px(10.0)).text_color(self.app_theme().text_muted).child(shortcut));

            if is_right_rail {
                tip = tip.right(px(46.0));
                if top_px < 0.0 {
                    tip = tip.bottom(px(34.0));
                } else {
                    tip = tip.top(px(top_px));
                }
            } else {
                tip = tip.left(px(84.0)).top(px(top_px));
            }
            root = root.child(tip);
        }

        root
    }
}
