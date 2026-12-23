//! Caret workspace view: tabs, split panes, command palette, and status bar.

use std::sync::Arc;

use gpui::{
    ScrollHandle,
    App, AppContext, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, StatefulInteractiveElement, Styled, Window, actions, div,
    prelude::FluentBuilder, px, rgba,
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

use crate::engine::{CaretConfig, GitStatus, IntelEngine, PromptState, config_path};
use crate::ui::components::{Button, Kbd, ListRow, RADIUS};
use crate::ui::element::TerminalElement;
use crate::ui::icons::Icon;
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
    Tool(ToolAction),
}

/// Commands offered by both the right toolbar and the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolAction {
    ToggleWrap,
    ScrollTop,
    ScrollEnd,
    CopyOutput,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PreviousPrompt,
    NextPrompt,
    PageUp,
    PageDown,
    SelectAll,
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
        label: "Toggle Line Wrap",
        shortcut: "⌘⇧L",
        action: PaletteAction::Tool(ToolAction::ToggleWrap),
    },
    PaletteItem {
        label: "Scroll to Top",
        shortcut: "⌘Home",
        action: PaletteAction::Tool(ToolAction::ScrollTop),
    },
    PaletteItem {
        label: "Scroll to End",
        shortcut: "⌘End",
        action: PaletteAction::Tool(ToolAction::ScrollEnd),
    },
    PaletteItem {
        label: "Copy Last Output",
        shortcut: "⌘⇧C",
        action: PaletteAction::Tool(ToolAction::CopyOutput),
    },
    PaletteItem {
        label: "Increase Font Size",
        shortcut: "⌘+",
        action: PaletteAction::Tool(ToolAction::ZoomIn),
    },
    PaletteItem {
        label: "Decrease Font Size",
        shortcut: "⌘−",
        action: PaletteAction::Tool(ToolAction::ZoomOut),
    },
    PaletteItem {
        label: "Reset Font Size",
        shortcut: "⌘0",
        action: PaletteAction::Tool(ToolAction::ZoomReset),
    },
    PaletteItem {
        label: "Previous Command",
        shortcut: "⌘↑",
        action: PaletteAction::Tool(ToolAction::PreviousPrompt),
    },
    PaletteItem {
        label: "Next Command",
        shortcut: "⌘↓",
        action: PaletteAction::Tool(ToolAction::NextPrompt),
    },
    PaletteItem {
        label: "Select All",
        shortcut: "⌘A",
        action: PaletteAction::Tool(ToolAction::SelectAll),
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

/// `path` with the home directory written as `~`.
pub(crate) fn display_path(path: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Bar docked above a pane: working directory and git state.
fn render_pane_header(
    cwd: Option<&std::path::Path>,
    git: Option<&GitStatus>,
    active: bool,
    t: AppTheme,
) -> impl IntoElement {
    let path = cwd.map_or_else(|| "shell".to_string(), display_path);
    let mut bar = div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(px(12.0))
        .w_full()
        .h(px(26.0))
        .px(px(10.0))
        .bg(if active { t.surface_bg } else { t.chrome_bg })
        .border_b_1()
        .border_color(t.border_subtle)
        .text_size(px(11.5))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if active { t.text } else { t.text_muted })
                .child(path),
        );

    if let Some(git) = git {
        let mut info = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_color(t.git)
                    .child(Icon::Branch.view(12.0, t.git))
                    .child(git.branch.clone()),
            );
        for (mark, count, color) in [
            ("↑", git.ahead, t.text_muted),
            ("↓", git.behind, t.text_muted),
            ("●", git.staged, t.success),
            ("~", git.modified, t.warning),
            ("?", git.untracked, t.text_dim),
            ("!", git.conflicted, t.danger),
        ] {
            if count > 0 {
                info = info.child(div().text_color(color).child(format!("{mark}{count}")));
            }
        }
        if git.is_clean() {
            info = info.child(div().text_color(t.success).child("✓"));
        }
        bar = bar.child(info);
    }
    bar
}

#[cfg(all(test, target_os = "macos"))]
#[path = "screenshots.rs"]
mod screenshots;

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
    pub(crate) palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    pub(crate) palette_scroll: ScrollHandle,
    pub(crate) sidebar_scroll: ScrollHandle,
    pub(crate) grid_scroll: ScrollHandle,
    pub(crate) history_scroll: ScrollHandle,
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
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            palette_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            grid_scroll: ScrollHandle::new(),
            history_scroll: ScrollHandle::new(),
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
        self.history_scroll.set_offset(Default::default());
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
        // A new tab is a fresh start. Splits keep the current directory instead.
        let session = self.spawn_session(dirs::home_dir(), cx);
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

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = index;
        self.refocus_active(window, cx);
        cx.notify();
    }

    /// Move to the next or previous tab, wrapping around.
    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        if count > 1 {
            let step = if forward { 1 } else { count - 1 };
            self.select_tab((self.active_tab + step) % count, window, cx);
        }
    }

    /// Move to the next or previous split pane in the current tab.
    fn cycle_pane(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let mut panes = Vec::new();
        tab.root.collect_sessions(&mut panes);
        let Some(current) = panes.iter().position(|p| s_id(p) == tab.active_pane_id) else {
            return;
        };
        let step = if forward { 1 } else { panes.len() - 1 };
        tab.active_pane_id = s_id(&panes[(current + step) % panes.len()]);
        self.refocus_active(window, cx);
        cx.notify();
    }

    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab < self.tabs.len() {
            self.tabs.remove(self.active_tab);
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
            self.refocus_active(window, cx);
            cx.notify();
        }
    }

    /// Terminal shortcuts that are not menu actions. Returns `true` when handled.
    fn handle_terminal_shortcut(
        &mut self,
        event: &KeyDownEvent,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = &event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();

        if mods.control && key == "tab" {
            self.cycle_tab(!mods.shift, window, cx);
            return true;
        }
        if mods.shift && !cmd && matches!(key, "pageup" | "pagedown") {
            let tool = if key == "pageup" {
                ToolAction::PageUp
            } else {
                ToolAction::PageDown
            };
            self.run_tool(tool, cx);
            return true;
        }
        if !cmd {
            return false;
        }

        // Shifted punctuation can arrive as either the base or the shifted key.
        match (key, mods.shift) {
            ("{", _) | ("[", true) => self.cycle_tab(false, window, cx),
            ("}", _) | ("]", true) => self.cycle_tab(true, window, cx),
            ("[", false) => self.cycle_pane(false, window, cx),
            ("]", false) => self.cycle_pane(true, window, cx),
            ("w", true) => self.close_tab(window, cx),
            ("=" | "+", _) => self.run_tool(ToolAction::ZoomIn, cx),
            ("-", false) => self.run_tool(ToolAction::ZoomOut, cx),
            ("0", false) => self.run_tool(ToolAction::ZoomReset, cx),
            ("up", false) => self.run_tool(ToolAction::PreviousPrompt, cx),
            ("down", false) => self.run_tool(ToolAction::NextPrompt, cx),
            ("home", _) => self.run_tool(ToolAction::ScrollTop, cx),
            ("end", _) => self.run_tool(ToolAction::ScrollEnd, cx),
            ("c", true) if cfg!(target_os = "macos") => {
                self.run_tool(ToolAction::CopyOutput, cx)
            }
            ("l", true) => self.run_tool(ToolAction::ToggleWrap, cx),
            ("a", false) => self.run_tool(ToolAction::SelectAll, cx),
            // ⌘1–8 pick a tab, ⌘9 the last one.
            (digit @ ("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"), false) => {
                let index = if digit == "9" {
                    self.tabs.len().saturating_sub(1)
                } else {
                    digit.parse::<usize>().unwrap_or(1) - 1
                };
                if index < self.tabs.len() {
                    self.select_tab(index, window, cx);
                }
            }
            _ => return false,
        }
        true
    }

    fn run_tool(&mut self, tool: ToolAction, cx: &mut Context<Self>) {
        match tool {
            ToolAction::ZoomIn | ToolAction::ZoomOut | ToolAction::ZoomReset => {
                let size = match tool {
                    ToolAction::ZoomIn => self.config.font.size + 1.0,
                    ToolAction::ZoomOut => self.config.font.size - 1.0,
                    _ => crate::engine::FontConfig::default().size,
                };
                self.config.font.size = size.clamp(9.0, 28.0);
                self.status_toast = Some(match self.config.save() {
                    Ok(_) => format!("font size {}", self.config.font.size),
                    Err(err) => format!("failed to save font size: {err}"),
                });
                self.apply_font_to_sessions(cx);
            }
            _ => {
                let Some(session) = self.active_session() else {
                    return;
                };
                let toast = session.update(cx, |s, cx| {
                    cx.notify();
                    match tool {
                        ToolAction::ToggleWrap => {
                            s.toggle_wrap();
                            Some(if s.wraps() {
                                "line wrap on"
                            } else {
                                "line wrap off · scroll sideways for long lines"
                            })
                        }
                        ToolAction::ScrollTop => {
                            s.scroll_to_top();
                            None
                        }
                        ToolAction::ScrollEnd => {
                            s.scroll_to_end();
                            None
                        }
                        ToolAction::CopyOutput => Some(match s.last_command_output() {
                            Some(output) => {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(output));
                                "copied last output"
                            }
                            None => "no output to copy",
                        }),
                        ToolAction::PreviousPrompt | ToolAction::NextPrompt => {
                            s.jump_to_prompt(tool == ToolAction::PreviousPrompt);
                            None
                        }
                        ToolAction::PageUp | ToolAction::PageDown => {
                            s.scroll_page(tool == ToolAction::PageUp);
                            None
                        }
                        ToolAction::SelectAll => {
                            s.select_all();
                            None
                        }
                        ToolAction::ZoomIn | ToolAction::ZoomOut | ToolAction::ZoomReset => None,
                    }
                });
                if let Some(toast) = toast {
                    self.status_toast = Some(toast.to_string());
                }
            }
        }
        cx.notify();
    }

    /// Open sessions hold their own config, so font changes are pushed to them.
    pub(crate) fn apply_font_to_sessions(&mut self, cx: &mut Context<Self>) {
        let mut sessions = Vec::new();
        for tab in &self.tabs {
            tab.root.collect_sessions(&mut sessions);
        }
        for session in sessions {
            let font = self.config.font.clone();
            session.update(cx, |s, cx| {
                s.set_font(font);
                cx.notify();
            });
        }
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
            PaletteAction::Tool(tool) => self.run_tool(tool, cx),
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
                    self.palette_scroll.scroll_to_item(self.palette_selected);
                    cx.notify();
                }
                "up" if !items.is_empty() => {
                    self.palette_selected = if self.palette_selected == 0 {
                        items.len() - 1
                    } else {
                        self.palette_selected - 1
                    };
                    self.palette_scroll.scroll_to_item(self.palette_selected);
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
                    self.palette_scroll.scroll_to_item(0);
                    cx.notify();
                }
                _ => {
                    if let Some(ch) = &event.keystroke.key_char {
                        self.palette_query.push_str(ch);
                        self.palette_selected = 0;
                        self.palette_scroll.scroll_to_item(0);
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
        if self.handle_terminal_shortcut(event, cmd, window, cx) {
            return;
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
                )
                .scrolled_to(session_entity.read(cx).h_offset());

                let s_click = session_entity.clone();
                let s_move = session_entity.clone();
                let s_up = session_entity.clone();
                let s_scroll = session_entity.clone();

                let mut container = div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .min_h_0()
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

                let session = session_entity.read(cx);
                let header = render_pane_header(
                    session.cwd().map(|p| p.as_path()),
                    session.git(),
                    is_active,
                    t_pane,
                );

                // The header sits outside `container`, so pane-local coordinates
                // (popover, mouse, grid size) are unaffected by it.
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .child(header)
                    .child(container)
                    .into_any_element()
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

        // Left-side sidebar icon button (next to macOS traffic lights)
        bar = bar.child(
            Button::icon("sidebar-btn", Icon::Sidebar, t)
                .selected(self.sidebar_open)
                .tooltip("Toggle sidebar")
                .shortcut("⌘B")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sidebar_open = !this.sidebar_open;
                    cx.notify();
                })),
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
                        Button::new("palette-btn", "⌘⇧P", t)
                            .shortcut_label()
                            .selected(self.palette_open)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.palette_open = !this.palette_open;
                                this.palette_query.clear();
                                this.palette_selected = 0;
                                cx.notify();
                            })),
                    ),
            );

        bar
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let section = |title: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .pb(px(2.0))
                .child(div().text_size(px(10.0)).text_color(t.text_dim).child(title))
        };
        let empty = |text: &'static str| {
            div()
                .px(px(10.0))
                .py(px(3.0))
                .text_size(px(11.0))
                .text_color(t.text_dim)
                .child(text)
        };

        // TABS section (vertical sidebar tabs)
        let mut tabs_section = div().flex().flex_col().child(section("TABS").child(
            Button::icon("sb-new-tab-top", Icon::Plus, t)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.new_tab(window, cx);
                })),
        ));

        for (idx, tab) in self.tabs.iter().enumerate() {
            let title = tab
                .root
                .find_session(tab.active_pane_id)
                .map(|s| s.read(cx).tab_title())
                .unwrap_or_else(|| "shell".to_string());

            let row = ListRow::new(("sb-tab", idx), title, t)
                .glyph(format!("{}", idx + 1), t.text_dim)
                .selected(idx == self.active_tab)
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
                // Always laid out, so hovering only reveals it and nothing shifts.
                .trailing(
                    div()
                        .when(self.hovered_tab != Some(idx), |el| el.invisible())
                        .child(
                            Button::icon(("sb-tab-close", idx), Icon::Close, t)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    // Keep the row's own click from reselecting a closed tab.
                                    cx.stop_propagation();
                                    this.active_tab = idx;
                                    this.close_active_pane(window, cx);
                                })),
                        ),
                );
            tabs_section = tabs_section.child(row);
        }

        // SCRIPTS section
        let mut scripts_section = div().flex().flex_col().child(section("SCRIPTS").child(
            Button::icon("sb-new-script", Icon::Plus, t)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_settings(SettingsTab::Scripts, cx);
                })),
        ));

        if self.config.scripts.is_empty() {
            scripts_section = scripts_section.child(empty("No scripts yet"));
        }
        for (idx, script) in self.config.scripts.iter().enumerate() {
            let cmd = script.command.clone();
            scripts_section = scripts_section.child(
                ListRow::new(("sb-script", idx), script.name.clone(), t)
                    .icon(Icon::Play, t.cyan)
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
                    })),
            );
        }

        // SSH quick-connect section
        let mut ssh_section = div().flex().flex_col().child(section("SSH").child(
            Button::icon("sb-new-ssh", Icon::Plus, t)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_settings(SettingsTab::Ssh, cx);
                })),
        ));

        if self.config.ssh_hosts.is_empty() {
            ssh_section = ssh_section.child(empty("No hosts yet"));
        }
        for (idx, host) in self.config.ssh_hosts.iter().enumerate() {
            let entry_conn = host.clone();
            ssh_section = ssh_section.child(
                ListRow::new(("sb-ssh", idx), host.name.clone(), t)
                    .icon(Icon::Ssh, t.warning)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.connect_ssh(entry_conn.clone(), window, cx);
                    })),
            );
        }

        // Bottom-docked sidebar footer: New Tab & Settings
        let docked_footer = div()
            .flex()
            .flex_col()
            .pt(px(6.0))
            .border_t_1()
            .border_color(t.border_subtle)
            .child(
                ListRow::new("sb-dock-new-tab", "New tab", t)
                    .icon(Icon::Plus, t.text_dim)
                    .trailing(Kbd::new("⌘T", t))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.new_tab(window, cx);
                    })),
            )
            .child(
                ListRow::new("sb-dock-settings", "Settings", t)
                    .icon(Icon::Settings, t.text_dim)
                    .trailing(Kbd::new("⌘,", t))
                    .selected(self.settings.open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_settings(SettingsTab::Paths, cx);
                    })),
            );

        div()
            .w(px(212.0))
            .h_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .py(px(8.0))
            .bg(t.chrome_bg)
            .border_r_1()
            .border_color(t.border_subtle)
            .child(
                // The lists scroll together; the footer stays docked.
                div()
                    .id("sb-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(12.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.sidebar_scroll)
                    .child(tabs_section)
                    .child(scripts_section)
                    .child(ssh_section),
            )
            .child(docked_footer)
    }

    fn render_history_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let search_display = if self.history_query.is_empty() {
            "Search history...".to_string()
        } else {
            self.history_query.clone()
        };

        let t = self.app_theme();
        // `min_h_0` lets the list be shorter than its rows, so it can scroll.
        let mut list = div()
            .id("hp-list")
            .track_scroll(&self.history_scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();

        if self.history_entries.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(10.0))
                    .text_size(px(11.5))
                    .text_color(t.text_dim)
                    .child("No history entries found."),
            );
        }
        for (idx, entry) in self.history_entries.iter().enumerate() {
            let cmd_run = entry.command.clone();
            let cmd_copy = entry.command.clone();
            let (glyph, color) = match entry.exit_code {
                Some(0) => ("✓", t.success),
                Some(_) => ("✗", t.danger),
                None => ("·", t.text_dim),
            };

            let mut context = Vec::new();
            if let Some(code) = entry.exit_code.filter(|&code| code != 0) {
                context.push(format!("exit {code}"));
            }
            if let Some(cwd) = &entry.cwd {
                let short = std::path::Path::new(cwd)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(cwd.as_str());
                context.push(short.to_string());
            }

            let actions = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(t.text_dim)
                        .child(context.join(" · ")),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .child(
                            Button::icon(("hp-run", idx), Icon::Play, t)
                                .tint(t.success)
                                .tooltip("Run")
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
                            })),
                        )
                        .child(
                            Button::icon(("hp-copy", idx), Icon::Copy, t)
                                .tooltip("Copy")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        cmd_copy.clone(),
                                    ));
                                    this.status_toast = Some("copied command".to_string());
                                    cx.notify();
                                })),
                        ),
                );

            list = list.child(
                ListRow::new(("hp-row", idx), entry.command.clone(), t)
                    .glyph(glyph, color)
                    .detail(actions),
            );
        }

        let t = self.app_theme();
        div()
            .w(px(268.0))
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .py(px(10.0))
            .bg(t.chrome_bg)
            .border_l_1()
            .border_color(t.border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("HISTORY"),
                    )
                    .child(
                        Button::icon("hp-close", Icon::Close, t)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.history_open = false;
                                this.refocus_active(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .mx(px(10.0))
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(RADIUS))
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

    /// The right toolbar: icon groups split by rules, with the panel toggles pinned below.
    fn render_right_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let wraps = self
            .active_session()
            .is_none_or(|session| session.read(cx).wraps());

        let group = || {
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .items_center()
                .w_full()
                .gap(px(2.0))
                .py(px(6.0))
                .border_color(t.border)
        };
        let button = |id: &'static str, icon: Icon, name: &'static str| {
            Button::icon(id, icon, t).large().tooltip(name)
        };
        let tool = |id: &'static str,
                    icon: Icon,
                    name: &'static str,
                    shortcut: &'static str,
                    action: ToolAction| {
            let mut button = button(id, icon, name).on_click(cx.listener(
                move |this, _, window, cx| {
                    this.run_tool(action, cx);
                    this.refocus_active(window, cx);
                },
            ));
            if !shortcut.is_empty() {
                button = button.shortcut(shortcut);
            }
            button
        };

        let layout = group()
            .border_b_1()
            .child(
                button("rail-tabs", Icon::Grid, "Tabs grid")
                    .shortcut("⌘⇧O")
                    .selected(self.tabs_grid_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tabs_grid_open = !this.tabs_grid_open;
                        this.split_menu_open = false;
                        this.palette_open = false;
                        cx.notify();
                    })),
            )
            .child(
                button("rail-split-r", Icon::SplitRight, "Split right")
                    .shortcut("⌘D")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_active(SplitAxis::Horizontal, window, cx);
                    })),
            )
            .child(
                button("rail-split-d", Icon::SplitDown, "Split down")
                    .shortcut("⌘⇧D")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_active(SplitAxis::Vertical, window, cx);
                    })),
            );

        let view = group()
            .border_b_1()
            .child(
                tool("rail-wrap", Icon::Wrap, "Wrap lines", "⌘⇧L", ToolAction::ToggleWrap)
                    .selected(wraps),
            )
            .child(tool(
                "rail-top",
                Icon::ScrollTop,
                "Scroll to top",
                "⌘Home",
                ToolAction::ScrollTop,
            ))
            .child(tool(
                "rail-end",
                Icon::ScrollEnd,
                "Scroll to end",
                "⌘End",
                ToolAction::ScrollEnd,
            ));

        let output = group()
            .border_b_1()
            .child(tool(
                "rail-copy",
                Icon::Copy,
                "Copy last output",
                "⌘⇧C",
                ToolAction::CopyOutput,
            ))
            .child(
                button("rail-clear", Icon::Clear, "Clear screen")
                    .shortcut("⌘K")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(session) = this.active_session() {
                            session.update(cx, |s, cx| {
                                s.clear_screen();
                                cx.notify();
                            });
                        }
                        this.refocus_active(window, cx);
                        cx.notify();
                    })),
            );

        let text = group()
            .border_b_1()
            .child(tool(
                "rail-zoom-in",
                Icon::ZoomIn,
                "Bigger text",
                "⌘+",
                ToolAction::ZoomIn,
            ))
            .child(tool(
                "rail-zoom-out",
                Icon::ZoomOut,
                "Smaller text",
                "⌘−",
                ToolAction::ZoomOut,
            ));

        let panels = group()
            .border_t_1()
            .child(
                button("rail-history", Icon::History, "History")
                    .shortcut("⌘Y")
                    .selected(self.history_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history_open = !this.history_open;
                        if this.history_open {
                            this.refresh_history();
                        }
                        cx.notify();
                    })),
            )
            .child(
                button("rail-palette", Icon::Command, "Command palette")
                    .shortcut("⌘⇧P")
                    .selected(self.palette_open)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.palette_open = !this.palette_open;
                        this.palette_query.clear();
                        this.palette_selected = 0;
                        cx.notify();
                    })),
            );

        div()
            .id("right-rail")
            .flex_shrink_0()
            .w(px(40.0))
            .h_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(t.chrome_bg)
            .border_l_1()
            .border_color(t.border_subtle)
            .child(layout)
            .child(view)
            .child(output)
            .child(text)
            .child(div().flex_1())
            .child(panels)
    }

    fn render_status_bar(&self, cx: &Context<Self>) -> impl IntoElement {
        let (dims_text, state_text, state_color) = if let Some(session) = self.active_session() {
            let s = session.read(cx);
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
            (format!("{cols}×{rows}"), st, sc)
        } else {
            ("0×0".to_string(), "idle", self.app_theme().text_muted)
        };

        let left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(div().text_color(state_color).child(format!("● {state_text}")))
            .children(self.status_toast.clone());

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
        let t = self.app_theme();
        div()
            .absolute()
            .top(px(42.0))
            .right(px(108.0))
            .w(px(220.0))
            .py(px(4.0))
            .rounded(px(RADIUS))
            .bg(t.surface_bg)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .flex()
            .flex_col()
            .child(
                ListRow::new("split-menu-right", "Split right", t)
                    .trailing(Kbd::new("⌘D", t))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_menu_open = false;
                        this.split_active(SplitAxis::Horizontal, window, cx);
                    })),
            )
            .child(
                ListRow::new("split-menu-down", "Split down", t)
                    .trailing(Kbd::new("⌘⇧D", t))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_menu_open = false;
                        this.split_active(SplitAxis::Vertical, window, cx);
                    })),
            )
            .child(div().h(px(1.0)).my(px(4.0)).bg(t.border_subtle))
            .child(
                ListRow::new("split-menu-close", "Close pane", t)
                    .trailing(Kbd::new("⌘W", t))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.split_menu_open = false;
                        this.close_active_pane(window, cx);
                    })),
            )
    }

    fn render_tabs_grid(&self, max_height: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let mut cards = Vec::with_capacity(self.tabs.len());
        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab;
            let session_opt = tab.root.find_session(tab.active_pane_id);
            let (title, cwd_label, branch, preview) = if let Some(s) = session_opt {
                let title = s.read(cx).tab_title();
                let cwd_opt = s.read(cx).cwd().cloned();
                let branch = cwd_opt.as_deref().and_then(crate::engine::read_git_branch);
                let cwd_label = cwd_opt
                    .map_or_else(|| "~".to_string(), |p| display_path(&p));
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
                    Button::icon(("grid-tab-close", idx), Icon::Close, self.app_theme())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.active_tab = idx;
                            this.close_active_pane(window, cx);
                        })),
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
                let color = self.app_theme().git;
                footer = footer.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_color(color)
                        .child(Icon::Branch.view(11.0, color))
                        .child(b),
                );
            }

            let card = div()
                .id(("grid-tab-card", idx))
                .w(px(280.0))
                .rounded(px(RADIUS))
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
                .rounded(px(RADIUS))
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
                .child(Icon::Plus.view(20.0, self.app_theme().text_muted))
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
                Button::new("grid-close-btn", "close", self.app_theme())
                    .shortcut("esc")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.tabs_grid_open = false;
                        this.refocus_active(window, cx);
                        cx.notify();
                    })),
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
            .child(
                div()
                    .id("grid-scroll")
                    .w_full()
                    .min_h_0()
                    .max_h(px(max_height))
                    .overflow_y_scroll()
                    .track_scroll(&self.grid_scroll)
                    .child(grid),
            )
    }

    fn render_command_palette(
        &self,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = self.filtered_palette();
        let t = self.app_theme();
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(px(max_height))
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll);
        for (idx, item) in items.iter().enumerate() {
            let action = item.action;
            let mut row = ListRow::new(("palette-item", idx), item.label, t)
                .selected(idx == self.palette_selected)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.execute_palette_action(action, window, cx);
                }));
            if !item.shortcut.is_empty() {
                row = row.trailing(Kbd::new(item.shortcut, t));
            }
            list = list.child(row);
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
            // Without this the dialog stretches to the backdrop's full height.
            .items_start()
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
                    .py(px(8.0))
                    .rounded(px(RADIUS))
                    .bg(self.app_theme().surface_bg.opacity(0.97))
                    .border_1()
                    .border_color(self.app_theme().border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .mx(px(8.0))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(RADIUS))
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

        // Closed overlays reopen at the top.
        if !self.palette_open {
            self.palette_scroll.set_offset(Default::default());
        }
        if !self.tabs_grid_open {
            self.grid_scroll.set_offset(Default::default());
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
                    div().mt(px(4.0)).child(
                        Button::new("empty-new-tab-btn", "New tab", self.app_theme())
                            .primary()
                            .shortcut("⌘T")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_tab(window, cx);
                            })),
                    ),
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
            .font_family(self.config.font.family.clone())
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
            root = root.child(self.render_tabs_grid((h - 110.0).max(120.0), cx));
        }

        if self.palette_open {
            root = root.child(self.render_command_palette((h - 160.0).max(120.0), cx));
        }

        if self.settings.open {
            root = root.child(self.render_settings_modal(cx));
        }

        root
    }
}
