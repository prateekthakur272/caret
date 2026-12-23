//! Polished IDE-style Settings modal for managing:
//! 1. `~/.zshrc` PATH exports
//! 2. Reusable Caret command scripts
//! 3. Appearance & intelligence preferences (`config.toml`)

use std::ops::Range;

use gpui::{
    Context, HighlightStyle, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, ScrollHandle, StatefulInteractiveElement, Styled, StyledText,
    Window, div, prelude::FluentBuilder, px, rgb, rgba, transparent_black,
};

use crate::engine::{
    CommandHighlighter, CursorStyleConfig, CustomScript, PRESET_THEMES, SshEntry, TokenKind,
    ZshrcPathEntry, add_zshrc_path, config_path, is_valid_script_name, load_zshrc_paths,
    parse_hex_color, remove_zshrc_path, sync_caret_scripts_zsh, zshrc_path,
};
use crate::ui::components::{Button, Field, ListRow, Panel, RADIUS, Segmented, Toggle};
use crate::ui::icons::Icon;
use crate::ui::workspace::{CaretWorkspace, display_path};

/// Active category inside the Settings modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Paths,
    Scripts,
    Ssh,
    Appearance,
}

/// Which text input inside the Settings modal currently has focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsField {
    #[default]
    PathInput,
    ScriptName,
    ScriptCommand,
    ScriptDescription,
    SshName,
    SshHost,
    SshUser,
    SshPort,
    SshIdentity,
}

/// Mutable state for the in-app Settings modal.
#[derive(Debug, Default)]
pub struct SettingsState {
    pub open: bool,
    pub tab: SettingsTab,
    pub active_field: SettingsField,
    pub zshrc_paths: Vec<ZshrcPathEntry>,
    pub path_input: String,
    pub script_name: String,
    pub script_command: String,
    pub script_description: String,
    pub ssh_name: String,
    pub ssh_host: String,
    pub ssh_user: String,
    pub ssh_port: String,
    pub ssh_identity: String,
    /// Byte offset of the caret within the currently focused field.
    pub cursor: usize,
    /// True when the user pressed Cmd/Ctrl+A in the active field.
    pub select_all: bool,
    /// Column that up/down try to return to across shorter lines.
    goal_column: Option<usize>,
    /// Scroll position of the script editor, so the caret can be kept in view.
    script_scroll: ScrollHandle,
    pub(crate) content_scroll: ScrollHandle,
    pub message: Option<(String, bool)>, // (text, is_error)
}

impl SettingsState {
    pub fn open_modal(&mut self, tab: SettingsTab) {
        self.content_scroll.set_offset(Default::default());
        self.open = true;
        self.tab = tab;
        self.zshrc_paths = load_zshrc_paths();
        self.active_field = match tab {
            SettingsTab::Paths => SettingsField::PathInput,
            SettingsTab::Scripts => SettingsField::ScriptName,
            SettingsTab::Ssh => SettingsField::SshName,
            SettingsTab::Appearance => SettingsField::PathInput,
        };
        self.select_all = false;
        self.cursor = self.active_input_len();
        self.message = None;
    }

    pub fn focus_field(&mut self, field: SettingsField) {
        self.active_field = field;
        self.select_all = false;
        self.cursor = self.active_input_len();
    }

    pub fn active_input(&self) -> &str {
        match self.active_field {
            SettingsField::PathInput => &self.path_input,
            SettingsField::ScriptName => &self.script_name,
            SettingsField::ScriptCommand => &self.script_command,
            SettingsField::ScriptDescription => &self.script_description,
            SettingsField::SshName => &self.ssh_name,
            SettingsField::SshHost => &self.ssh_host,
            SettingsField::SshUser => &self.ssh_user,
            SettingsField::SshPort => &self.ssh_port,
            SettingsField::SshIdentity => &self.ssh_identity,
        }
    }

    pub fn active_input_len(&self) -> usize {
        self.active_input().len()
    }

    fn clamped_cursor(&self) -> usize {
        let s = self.active_input();
        let mut c = self.cursor.min(s.len());
        while c > 0 && !s.is_char_boundary(c) {
            c -= 1;
        }
        c
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.select_all {
            self.active_input_mut().clear();
            self.cursor = 0;
            self.select_all = false;
        }
        let pos = self.clamped_cursor();
        self.active_input_mut().insert_str(pos, text);
        self.cursor = pos + text.len();
    }

    pub fn backspace(&mut self) {
        if self.select_all {
            self.active_input_mut().clear();
            self.cursor = 0;
            self.select_all = false;
            return;
        }
        let pos = self.clamped_cursor();
        if pos == 0 {
            return;
        }
        let s = self.active_input_mut();
        let mut prev = pos - 1;
        while prev > 0 && !s.is_char_boundary(prev) {
            prev -= 1;
        }
        s.drain(prev..pos);
        self.cursor = prev;
    }

    pub fn delete_word_back(&mut self) {
        if self.select_all {
            self.active_input_mut().clear();
            self.cursor = 0;
            self.select_all = false;
            return;
        }
        let pos = self.clamped_cursor();
        if pos == 0 {
            return;
        }
        let s = self.active_input();
        let before = &s[..pos];
        let trimmed = before.trim_end();
        let new_pos = trimmed
            .rfind(|c: char| c.is_whitespace() || matches!(c, '/' | '-' | '_' | '.'))
            .map(|i| i + before[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1))
            .unwrap_or(0);
        self.active_input_mut().drain(new_pos..pos);
        self.cursor = new_pos;
    }

    /// Byte offset where the line containing `pos` begins.
    fn line_start(&self, pos: usize) -> usize {
        self.active_input()[..pos].rfind('\n').map_or(0, |i| i + 1)
    }

    /// Byte offset of the newline (or end of text) closing the line at `pos`.
    fn line_end(&self, pos: usize) -> usize {
        let s = self.active_input();
        s[pos..].find('\n').map_or(s.len(), |i| pos + i)
    }

    /// Zero-based line the caret is on.
    fn cursor_line(&self) -> usize {
        self.active_input()[..self.clamped_cursor()].matches('\n').count()
    }

    /// Delete back to the start of the line, or join lines if already there.
    pub fn delete_to_start(&mut self) {
        if self.select_all {
            self.backspace();
            return;
        }
        let pos = self.clamped_cursor();
        let start = self.line_start(pos);
        if start == pos {
            self.backspace();
            return;
        }
        self.active_input_mut().drain(start..pos);
        self.cursor = start;
    }

    pub fn move_up(&mut self) {
        self.move_vertical(true);
    }

    pub fn move_down(&mut self) {
        self.move_vertical(false);
    }

    fn move_vertical(&mut self, up: bool) {
        self.select_all = false;
        let pos = self.clamped_cursor();
        let start = self.line_start(pos);
        let end = self.line_end(pos);
        let column = self.active_input()[start..pos].chars().count();
        let goal = *self.goal_column.get_or_insert(column);

        let target = if up {
            if start == 0 {
                self.cursor = 0;
                return;
            }
            self.line_start(start - 1)..start - 1
        } else {
            if end == self.active_input_len() {
                self.cursor = end;
                return;
            }
            end + 1..self.line_end(end + 1)
        };
        let line = &self.active_input()[target.clone()];
        self.cursor = target.start + line.char_indices().nth(goal).map_or(line.len(), |(i, _)| i);
    }

    pub fn delete_forward(&mut self) {
        if self.select_all {
            self.active_input_mut().clear();
            self.cursor = 0;
            self.select_all = false;
            return;
        }
        let pos = self.clamped_cursor();
        let len = self.active_input_len();
        if pos >= len {
            return;
        }
        let s = self.active_input_mut();
        let ch_len = s[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        s.drain(pos..(pos + ch_len).min(len));
    }

    pub fn move_left(&mut self) {
        self.select_all = false;
        let pos = self.clamped_cursor();
        if pos == 0 {
            return;
        }
        let s = self.active_input();
        let mut prev = pos - 1;
        while prev > 0 && !s.is_char_boundary(prev) {
            prev -= 1;
        }
        self.cursor = prev;
    }

    pub fn move_right(&mut self) {
        self.select_all = false;
        let pos = self.clamped_cursor();
        let s = self.active_input();
        if pos >= s.len() {
            return;
        }
        let ch_len = s[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        self.cursor = (pos + ch_len).min(s.len());
    }

    pub fn move_home(&mut self) {
        self.select_all = false;
        self.cursor = self.line_start(self.clamped_cursor());
    }

    pub fn move_end(&mut self) {
        self.select_all = false;
        self.cursor = self.line_end(self.clamped_cursor());
    }

    pub fn move_to_start(&mut self) {
        self.select_all = false;
        self.cursor = 0;
    }

    pub fn move_to_end(&mut self) {
        self.select_all = false;
        self.cursor = self.active_input_len();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.message = None;
    }

    pub fn active_input_mut(&mut self) -> &mut String {
        match self.active_field {
            SettingsField::PathInput => &mut self.path_input,
            SettingsField::ScriptName => &mut self.script_name,
            SettingsField::ScriptCommand => &mut self.script_command,
            SettingsField::ScriptDescription => &mut self.script_description,
            SettingsField::SshName => &mut self.ssh_name,
            SettingsField::SshHost => &mut self.ssh_host,
            SettingsField::SshUser => &mut self.ssh_user,
            SettingsField::SshPort => &mut self.ssh_port,
            SettingsField::SshIdentity => &mut self.ssh_identity,
        }
    }

    pub fn cycle_field(&mut self) {
        self.active_field = match (self.tab, self.active_field) {
            (SettingsTab::Paths, _) => SettingsField::PathInput,
            (SettingsTab::Scripts, SettingsField::ScriptName) => SettingsField::ScriptCommand,
            (SettingsTab::Scripts, SettingsField::ScriptCommand) => {
                SettingsField::ScriptDescription
            }
            (SettingsTab::Scripts, _) => SettingsField::ScriptName,
            (SettingsTab::Ssh, SettingsField::SshName) => SettingsField::SshHost,
            (SettingsTab::Ssh, SettingsField::SshHost) => SettingsField::SshUser,
            (SettingsTab::Ssh, SettingsField::SshUser) => SettingsField::SshPort,
            (SettingsTab::Ssh, SettingsField::SshPort) => SettingsField::SshIdentity,
            (SettingsTab::Ssh, _) => SettingsField::SshName,
            (SettingsTab::Appearance, f) => f,
        };
        self.select_all = false;
        self.cursor = self.active_input_len();
    }
}

impl CaretWorkspace {
    pub fn open_settings(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.split_menu_open = false;
        self.tabs_grid_open = false;
        self.settings.open_modal(tab);
        cx.notify();
    }

    pub fn handle_settings_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(event.keystroke.key.as_str(), "up" | "down") {
            self.settings.goal_column = None;
        }
        self.apply_settings_key(event, window, cx);
        if self.settings.active_field == SettingsField::ScriptCommand {
            self.settings
                .script_scroll
                .scroll_to_item(self.settings.cursor_line());
        }
    }

    fn apply_settings_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        #[cfg(target_os = "macos")]
        let cmd = mods.platform;
        #[cfg(not(target_os = "macos"))]
        let cmd = mods.control;

        // Clipboard & Select-All shortcuts
        if self.settings.tab != SettingsTab::Appearance && cmd {
            match key {
                "a" => {
                    self.settings.select_all = true;
                    cx.notify();
                    return;
                }
                "c" => {
                    let text = self.settings.active_input().to_string();
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    return;
                }
                "x" => {
                    let text = self.settings.active_input().to_string();
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    self.settings.active_input_mut().clear();
                    self.settings.cursor = 0;
                    self.settings.select_all = false;
                    cx.notify();
                    return;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.settings.insert_text(text.trim_end_matches('\r'));
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    self.settings.move_home();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.settings.move_end();
                    cx.notify();
                    return;
                }
                "up" => {
                    self.settings.move_to_start();
                    cx.notify();
                    return;
                }
                "down" => {
                    self.settings.move_to_end();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    self.settings.delete_to_start();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        match key {
            "escape" => {
                self.settings.close();
                self.refocus_active(window, cx);
                cx.notify();
            }
            "tab" => {
                if self.settings.tab == SettingsTab::Scripts
                    && self.settings.active_field == SettingsField::ScriptCommand
                    && !mods.shift
                {
                    self.settings.insert_text("  ");
                } else {
                    self.settings.cycle_field();
                }
                cx.notify();
            }
            "enter" => match self.settings.tab {
                SettingsTab::Paths => self.submit_new_path(cx),
                SettingsTab::Scripts => {
                    if self.settings.active_field == SettingsField::ScriptCommand
                        && !(mods.platform || mods.control)
                    {
                        self.settings.insert_text("\n");
                        cx.notify();
                    } else {
                        self.submit_new_script(cx);
                    }
                }
                SettingsTab::Ssh => self.submit_new_ssh(cx),
                SettingsTab::Appearance => {}
            },
            "left" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_left();
                    cx.notify();
                }
            }
            "right" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_right();
                    cx.notify();
                }
            }
            "up" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_up();
                    cx.notify();
                }
            }
            "down" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_down();
                    cx.notify();
                }
            }
            "home" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_home();
                    cx.notify();
                }
            }
            "end" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.move_end();
                    cx.notify();
                }
            }
            "backspace" => {
                if self.settings.tab != SettingsTab::Appearance {
                    if mods.alt {
                        self.settings.delete_word_back();
                    } else {
                        self.settings.backspace();
                    }
                    cx.notify();
                }
            }
            "delete" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.delete_forward();
                    cx.notify();
                }
            }
            "space" => {
                if self.settings.tab != SettingsTab::Appearance {
                    self.settings.insert_text(" ");
                    cx.notify();
                }
            }
            _ => {
                if self.settings.tab == SettingsTab::Appearance {
                    return;
                }
                if !mods.control
                    && !mods.platform
                    && let Some(ch) = &event.keystroke.key_char
                {
                    self.settings.insert_text(ch);
                    cx.notify();
                }
            }
        }
    }

    fn submit_new_path(&mut self, cx: &mut Context<Self>) {
        let value = self.settings.path_input.trim().to_string();
        if value.is_empty() {
            self.settings.message = Some(("Enter a directory path to export.".into(), true));
            cx.notify();
            return;
        }
        match add_zshrc_path(&value) {
            Ok(p) => {
                self.settings.path_input.clear();
                self.settings.zshrc_paths = load_zshrc_paths();
                self.settings.message = Some((
                    format!("Exported to {} — click Reload Shell to apply in this tab.", p.display()),
                    false,
                ));
            }
            Err(err) => {
                self.settings.message = Some((format!("Failed: {err}"), true));
            }
        }
        cx.notify();
    }

    fn remove_path_entry(&mut self, raw_line: String, cx: &mut Context<Self>) {
        match remove_zshrc_path(&raw_line) {
            Ok(()) => {
                self.settings.zshrc_paths = load_zshrc_paths();
                self.settings.message = Some(("Removed PATH entry from ~/.zshrc.".into(), false));
            }
            Err(err) => {
                self.settings.message = Some((format!("Failed: {err}"), true));
            }
        }
        cx.notify();
    }

    fn submit_new_script(&mut self, cx: &mut Context<Self>) {
        let name = self.settings.script_name.trim().to_string();
        let command = self.settings.script_command.trim().to_string();
        let description = self.settings.script_description.trim().to_string();

        if !is_valid_script_name(&name) {
            self.settings.message = Some((
                "Script name must start with a letter or _ (allowed: letters, numbers, _, -).".into(),
                true,
            ));
            cx.notify();
            return;
        }
        if command.is_empty() {
            self.settings.message = Some(("Command cannot be empty.".into(), true));
            cx.notify();
            return;
        }

        self.config.scripts.retain(|s| s.name != name);
        self.config.scripts.push(CustomScript {
            name: name.clone(),
            command,
            description,
        });

        let _ = self.config.save();
        match sync_caret_scripts_zsh(&self.config.scripts, &self.config.ssh_hosts) {
            Ok(path) => {
                self.sync_scripts_to_sessions(cx);
                if let Some(session) = self.active_session() {
                    let cmd = format!("source \"{}\"\r", path.display());
                    session.update(cx, |s, _| s.send_bytes(cmd.as_bytes()));
                }
                self.settings.script_name.clear();
                self.settings.script_command.clear();
                self.settings.script_description.clear();
                self.settings.active_field = SettingsField::ScriptName;
                self.settings.message = Some((
                    format!("Saved '{name}' — run it below or type `{name}` directly."),
                    false,
                ));
            }
            Err(err) => {
                self.settings.message =
                    Some((format!("Saved config, script sync failed: {err}"), true));
            }
        }
        cx.notify();
    }

    fn delete_script(&mut self, name: String, cx: &mut Context<Self>) {
        self.config.scripts.retain(|s| s.name != name);
        let _ = self.config.save();
        let _ = sync_caret_scripts_zsh(&self.config.scripts, &self.config.ssh_hosts);
        self.sync_scripts_to_sessions(cx);
        self.settings.message = Some((format!("Deleted script '{name}'."), false));
        cx.notify();
    }

    fn submit_new_ssh(&mut self, cx: &mut Context<Self>) {
        let name = self.settings.ssh_name.trim().to_string();
        let host = self.settings.ssh_host.trim().to_string();
        let user = self.settings.ssh_user.trim().to_string();
        let identity_file = self.settings.ssh_identity.trim().to_string();
        let port_str = self.settings.ssh_port.trim();
        let port = if port_str.is_empty() {
            22
        } else {
            match port_str.parse::<u16>() {
                Ok(p) if p > 0 => p,
                _ => {
                    self.settings.message = Some(("Port must be a number between 1 and 65535.".into(), true));
                    cx.notify();
                    return;
                }
            }
        };

        if host.is_empty() {
            self.settings.message = Some(("Host cannot be empty.".into(), true));
            cx.notify();
            return;
        }
        let final_name = if name.is_empty() { host.clone() } else { name };

        self.config.ssh_hosts.retain(|h| h.name != final_name);
        self.config.ssh_hosts.push(SshEntry {
            name: final_name.clone(),
            host,
            user,
            port,
            identity_file,
        });
        let _ = self.config.save();
        match sync_caret_scripts_zsh(&self.config.scripts, &self.config.ssh_hosts) {
            Ok(path) => {
                self.sync_ssh_to_sessions(cx);
                if let Some(session) = self.active_session() {
                    let cmd = format!("source \"{}\"\r", path.display());
                    session.update(cx, |s, _| s.send_bytes(cmd.as_bytes()));
                }
                self.settings.ssh_name.clear();
                self.settings.ssh_host.clear();
                self.settings.ssh_user.clear();
                self.settings.ssh_port.clear();
                self.settings.ssh_identity.clear();
                self.settings.active_field = SettingsField::SshName;
                self.settings.message = Some((
                    format!(
                        "Saved '{final_name}' — connect from sidebar or type `{final_name}`!"
                    ),
                    false,
                ));
            }
            Err(err) => {
                self.settings.message =
                    Some((format!("Saved config, shell sync failed: {err}"), true));
            }
        }
        cx.notify();
    }

    fn delete_ssh(&mut self, name: String, cx: &mut Context<Self>) {
        self.config.ssh_hosts.retain(|h| h.name != name);
        let _ = self.config.save();
        let _ = sync_caret_scripts_zsh(&self.config.scripts, &self.config.ssh_hosts);
        self.sync_ssh_to_sessions(cx);
        self.settings.message = Some((format!("Deleted SSH host '{name}'."), false));
        cx.notify();
    }

    fn run_script(
        &mut self,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.close();
        if let Some(session) = self.active_session() {
            let line = format!("{}\r", command.trim());
            session.update(cx, |s, cx| {
                s.send_bytes(line.as_bytes());
                cx.notify();
            });
        }
        self.refocus_active(window, cx);
        cx.notify();
    }

    fn save_preferences(&mut self, note: &str) {
        match self.config.save() {
            Ok(_) => {
                self.settings.message = Some((format!("{note} (saved to config.toml)"), false));
            }
            Err(err) => {
                self.settings.message = Some((format!("Failed to save config: {err}"), true));
            }
        }
    }

    pub fn render_settings_modal(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active_tab = self.settings.tab;
        let path_count = self.settings.zshrc_paths.len();
        let script_count = self.config.scripts.len();

        let theme = self.app_theme();
        let nav_item = |id: &'static str,
                        label: &'static str,
                        badge: Option<String>,
                        tab: SettingsTab| {
            let row = ListRow::new(id, label, theme)
                .selected(active_tab == tab)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.tab = tab;
                    this.settings.content_scroll.set_offset(Default::default());
                    this.settings.active_field = match tab {
                        SettingsTab::Paths => SettingsField::PathInput,
                        SettingsTab::Scripts => SettingsField::ScriptName,
                        SettingsTab::Ssh => SettingsField::SshName,
                        SettingsTab::Appearance => SettingsField::PathInput,
                    };
                    this.settings.message = None;
                    cx.notify();
                }));
            match badge {
                Some(count) => row.meta(count),
                None => row,
            }
        };

        let t = self.app_theme();
        let left_nav = div()
            .w(px(190.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .py(px(14.0))
            .rounded_l(px(RADIUS))
            .bg(t.chrome_bg)
            .border_r_1()
            .border_color(t.border_subtle)
            .child(
                div()
                    .px(px(10.0))
                    .pb(px(10.0))
                    .text_size(px(15.0))
                    .text_color(self.app_theme().text)
                    .child("Settings"),
            )
            .child(
                div()
                    .px(px(10.0))
                    .pb(px(2.0))
                    .text_size(px(10.0))
                    .text_color(self.app_theme().text_dim)
                    .child("SHELL"),
            )
            .child(nav_item(
                "cfg-nav-paths",
                "PATH Exports",
                Some(path_count.to_string()),
                SettingsTab::Paths,
            ))
            .child(nav_item(
                "cfg-nav-scripts",
                "Reusable Scripts",
                Some(script_count.to_string()),
                SettingsTab::Scripts,
            ))
            .child(nav_item(
                "cfg-nav-ssh",
                "SSH Hosts",
                Some(self.config.ssh_hosts.len().to_string()),
                SettingsTab::Ssh,
            ))
            .child(
                div()
                    .px(px(10.0))
                    .pt(px(10.0))
                    .pb(px(2.0))
                    .text_size(px(10.0))
                    .text_color(self.app_theme().text_dim)
                    .child("TERMINAL"),
            )
            .child(nav_item(
                "cfg-nav-appearance",
                "Appearance",
                None,
                SettingsTab::Appearance,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.0))
                    .text_size(px(10.0))
                    .text_color(self.app_theme().text_dim)
                    .child("Local-first · no telemetry"),
            );

        let content_body = match active_tab {
            SettingsTab::Paths => self.render_paths_tab(cx).into_any_element(),
            SettingsTab::Scripts => self.render_scripts_tab(cx).into_any_element(),
            SettingsTab::Ssh => self.render_ssh_tab(cx).into_any_element(),
            SettingsTab::Appearance => self.render_appearance_tab(cx).into_any_element(),
        };

        let mut right_pane = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded_r(px(RADIUS))
            .bg(t.canvas_bg)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .px(px(16.0))
                    .pt(px(12.0))
                    .child(
                        Button::new("cfg-close", "close", t)
                            .shortcut("esc")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.close();
                                this.refocus_active(window, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("cfg-content-scroll")
                    .track_scroll(&self.settings.content_scroll)
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .px(px(22.0))
                    .pb(px(22.0))
                    .pt(px(4.0))
                    .overflow_y_scroll()
                    .child(content_body),
            );

        if let Some((msg, is_err)) = &self.settings.message {
            let tone = if *is_err { t.danger } else { t.success };
            right_pane = right_pane.child(
                div()
                    .px(px(22.0))
                    .py(px(9.0))
                    .bg(tone.opacity(0.12))
                    .border_t_1()
                    .border_color(tone.opacity(0.45))
                    .text_size(px(11.5))
                    .text_color(tone)
                    .child(msg.clone()),
            );
        }

        let card = div()
            .w(px(820.0))
            .max_w(gpui::relative(0.94))
            .h(px(580.0))
            .max_h(gpui::relative(0.90))
            .rounded(px(RADIUS))
            .overflow_hidden()
            .bg(t.canvas_bg)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .flex()
            .flex_row()
            .child(left_nav)
            .child(right_pane);

        div()
            .id("settings-backdrop")
            .occlude()
            .absolute()
            .inset_0()
            .bg(rgba(0x05080db8))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }

    fn render_input_contents(
        &self,
        value: &str,
        placeholder: &'static str,
        focused: bool,
    ) -> impl IntoElement {
        let t = self.app_theme();
        let cursor_bar = || div().w(px(1.5)).h(px(14.0)).flex_shrink_0().bg(t.accent);

        if value.is_empty() {
            return div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .min_w_0()
                .when(focused, |d| d.child(cursor_bar()))
                .child(div().text_color(t.text_dim).child(placeholder));
        }

        if focused && self.settings.select_all {
            return div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .bg(t.accent_soft)
                        .rounded(px(2.0))
                        .px(px(2.0))
                        .text_color(t.text)
                        .child(value.to_string()),
                );
        }

        if focused {
            let pos = self.settings.clamped_cursor().min(value.len());
            let before = &value[..pos];
            let after = &value[pos..];
            let mut row = div().flex().flex_row().items_center().w_full().min_w_0();
            if !before.is_empty() {
                row = row.child(div().text_color(t.text).child(before.to_string()));
            }
            row = row.child(cursor_bar());
            if !after.is_empty() {
                row = row.child(div().text_color(t.text).child(after.to_string()));
            }
            row
        } else {
            div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .min_w_0()
                .child(div().text_color(t.text).child(value.to_string()))
        }
    }

    fn section_header(&self, title: &'static str, subtitle: String) -> impl IntoElement {
        let t = self.app_theme();
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pb(px(4.0))
            .child(div().text_size(px(14.0)).text_color(t.text).child(title))
            .child(div().text_size(px(11.0)).text_color(t.text_dim).child(subtitle))
    }

    /// Placeholder line for a list with nothing in it.
    fn empty_note(&self, text: &'static str) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(3.0))
            .text_size(px(11.5))
            .text_color(self.app_theme().text_dim)
            .child(text)
    }

    /// A labelled, clickable settings input bound to `field`.
    fn input_field(
        &self,
        id: &'static str,
        field: SettingsField,
        value: &str,
        placeholder: &'static str,
        cx: &mut Context<Self>,
    ) -> Field {
        let focused = self.settings.active_field == field;
        Field::new(
            id,
            self.render_input_contents(value, placeholder, focused),
            self.app_theme(),
        )
        .focused(focused)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.settings.focus_field(field);
            cx.notify();
        }))
    }

    fn render_paths_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();

        let add_panel = Panel::new("ADD TO PATH", t).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(self.input_field(
                    "cfg-path-input",
                    SettingsField::PathInput,
                    &self.settings.path_input,
                    "/opt/homebrew/bin  or  $HOME/my-sdk/bin",
                    cx,
                )))
                .child(
                    Button::new("cfg-path-add", "Export", t)
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_new_path(cx);
                        })),
                )
                .child(Button::new("cfg-path-reload", "Reload", t).on_click(cx.listener(
                    |this, _, window, cx| {
                        if let Some(session) = this.active_session() {
                            let cmd = format!("source \"{}\"\r", zshrc_path().display());
                            session.update(cx, |s, _| s.send_bytes(cmd.as_bytes()));
                        }
                        this.settings.close();
                        this.refocus_active(window, cx);
                        cx.notify();
                    },
                ))),
        );

        let mut list = Panel::new("ACTIVE EXPORTS", t);
        if self.settings.zshrc_paths.is_empty() {
            list = list.child(
                self.empty_note("No PATH exports found in ~/.zshrc yet. Add one above."),
            );
        }
        for (idx, entry) in self.settings.zshrc_paths.iter().enumerate() {
            let raw = entry.raw_line.clone();
            let (source, color) = if entry.managed {
                ("caret", t.accent)
            } else {
                ("zshrc", t.text_dim)
            };
            list = list.child(
                ListRow::new(("cfg-path-row", idx), entry.value.clone(), t)
                    .glyph(source, color)
                    .glyph_width(40.0)
                    .trailing(
                        Button::new(("cfg-rm-path", idx), "Remove", t)
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_path_entry(raw.clone(), cx);
                            })),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "PATH Exports",
                format!("Applies directly to {}", display_path(&zshrc_path())),
            ))
            .child(add_panel)
            .child(list)
    }

    /// Multi-line editor with bash highlighting, a block caret and click-to-place.
    fn render_script_editor(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.app_theme();
        let focused = self.settings.active_field == SettingsField::ScriptCommand;
        let script = self.settings.script_command.as_str();
        let caret = (focused && !self.settings.select_all).then(|| self.settings.clamped_cursor());
        let mut highlighter = CommandHighlighter::new();

        let mut editor = div()
            .id("cfg-script-cmd")
            .w_full()
            .min_w_0()
            .min_h(px(108.0))
            .max_h(px(180.0))
            .overflow_y_scroll()
            .track_scroll(&self.settings.script_scroll)
            .flex()
            .flex_col()
            .py(px(6.0))
            .rounded(px(RADIUS))
            .bg(t.chrome_bg)
            .border_1()
            .border_color(if focused { t.accent } else { t.border })
            .text_size(px(12.0))
            .line_height(px(18.0))
            .cursor_text()
            // Clicks below the last line land here and put the caret at the end.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.settings.goal_column = None;
                    this.settings.focus_field(SettingsField::ScriptCommand);
                    cx.notify();
                }),
            );

        let mut line_start = 0;
        for (line_idx, line) in script.split('\n').enumerate() {
            let line_end = line_start + line.len();
            let caret_col = caret
                .filter(|pos| (line_start..=line_end).contains(pos))
                .map(|pos| pos - line_start);

            let mut text = line.to_string();
            let mut spans: Vec<(Range<usize>, Hsla)> = Vec::new();
            if script.is_empty() {
                text = "# Write shell commands here".to_string();
                spans.push((0..text.len(), t.text_dim));
            } else {
                for tok in highlighter.tokenize(line) {
                    let color = match tok.kind {
                        TokenKind::Command => t.accent,
                        TokenKind::Flag => t.git,
                        TokenKind::StringLiteral => t.success,
                        TokenKind::Operator | TokenKind::Redirect => t.danger,
                        TokenKind::Variable => t.warning,
                        TokenKind::Comment => t.text_dim,
                        TokenKind::Argument => t.text,
                    };
                    spans.push((tok.start..tok.end, color));
                }
            }

            let caret_range = caret_col.map(|col| {
                let width = text[col..].chars().next().map(char::len_utf8);
                if width.is_none() {
                    text.push(' ');
                }
                col..col + width.unwrap_or(1)
            });

            // Highlight ranges must not overlap, so cut syntax spans around the caret.
            let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
            for (span, color) in spans {
                let style = HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                };
                match &caret_range {
                    Some(c) if c.start < span.end && span.start < c.end => {
                        if span.start < c.start {
                            highlights.push((span.start..c.start, style));
                        }
                        if c.end < span.end {
                            highlights.push((c.end..span.end, style));
                        }
                    }
                    _ => highlights.push((span, style)),
                }
            }
            if let Some(range) = caret_range {
                highlights.push((
                    range,
                    HighlightStyle {
                        color: Some(t.canvas_bg),
                        background_color: Some(t.accent),
                        ..Default::default()
                    },
                ));
                highlights.sort_by_key(|(range, _)| range.start);
            }

            let styled = StyledText::new(text).with_highlights(highlights);
            let layout = styled.layout().clone();
            let selected = focused && self.settings.select_all;

            editor = editor.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .child(
                        div()
                            .w(px(30.0))
                            .flex_shrink_0()
                            .pr(px(8.0))
                            .flex()
                            .justify_end()
                            .text_color(if caret_col.is_some() {
                                t.text_muted
                            } else {
                                t.text_dim
                            })
                            .child(format!("{}", line_idx + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h(px(18.0))
                            .pr(px(8.0))
                            .when(selected, |el| el.bg(t.accent_soft))
                            .child(styled),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            let col = layout
                                .index_for_position(event.position)
                                .unwrap_or_else(|nearest| nearest);
                            // The placeholder and the end-of-line caret cell are not text.
                            let end = line_end.min(this.settings.script_command.len());
                            this.settings.focus_field(SettingsField::ScriptCommand);
                            this.settings.cursor = (line_start + col).min(end);
                            this.settings.goal_column = None;
                            cx.notify();
                        }),
                    ),
            );
            line_start = line_end + 1;
        }

        editor
    }

    fn render_scripts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();

        let code_editor = self.render_script_editor(cx);

        let editor_panel = Panel::new("SCRIPT EDITOR (sh/zsh)", t)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(div().w(px(160.0)).flex_shrink_0().child(
                        self.input_field(
                            "cfg-script-name",
                            SettingsField::ScriptName,
                            &self.settings.script_name,
                            "e.g. devup",
                            cx,
                        )
                        .label("command name"),
                    ))
                    .child(div().flex_1().min_w_0().child(
                        self.input_field(
                            "cfg-script-desc",
                            SettingsField::ScriptDescription,
                            &self.settings.script_description,
                            "e.g. Build and start app",
                            cx,
                        )
                        .label("description (optional)"),
                    )),
            )
            .child(code_editor)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(t.text_dim)
                            .child("⇥ indent · ⏎ newline"),
                    )
                    .child(
                        Button::new("cfg-script-save", "Save Script", t)
                            .primary()
                            .shortcut("⌘⏎")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_new_script(cx);
                            })),
                    ),
            );

        let mut list = Panel::new("SAVED SCRIPTS", t);
        if self.config.scripts.is_empty() {
            list = list.child(self.empty_note(
                "No scripts yet. Save one above to run it from the sidebar.",
            ));
        }
        for (idx, script) in self.config.scripts.iter().enumerate() {
            let name_del = script.name.clone();
            let cmd_run = script.command.clone();
            let script_edit = script.clone();
            let title = div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().text_color(t.cyan).child(script.name.clone()))
                .child(div().text_color(t.text_muted).child(script.description.clone()));
            let command = div()
                .w_full()
                .overflow_hidden()
                .text_size(px(11.0))
                .text_color(t.text_dim)
                .child(script.command.clone());

            list = list.child(
                ListRow::new(("cfg-script-row", idx), title, t)
                    .icon(Icon::Play, t.cyan)
                    .detail(command)
                    .trailing(Button::new(("cfg-run-script", idx), "Run", t).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.run_script(cmd_run.clone(), window, cx);
                        }),
                    ))
                    .trailing(
                        Button::new(("cfg-edit-script", idx), "Edit", t)
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.script_name = script_edit.name.clone();
                                this.settings.script_command = script_edit.command.clone();
                                this.settings.script_description =
                                    script_edit.description.clone();
                                this.settings.focus_field(SettingsField::ScriptCommand);
                                cx.notify();
                            })),
                    )
                    .trailing(
                        Button::new(("cfg-del-script", idx), "Delete", t)
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_script(name_del.clone(), cx);
                            })),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "Reusable Scripts",
                "Callable as shell commands and from the sidebar · Tab cycles fields, Enter saves."
                    .into(),
            ))
            .child(editor_panel)
            .child(list)
    }

    fn render_ssh_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let form_panel = Panel::new("HOST", t)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(div().w(px(160.0)).flex_shrink_0().child(
                        self.input_field(
                            "cfg-ssh-name",
                            SettingsField::SshName,
                            &self.settings.ssh_name,
                            "e.g. prod",
                            cx,
                        )
                        .label("label"),
                    ))
                    .child(div().flex_1().min_w_0().child(
                        self.input_field(
                            "cfg-ssh-host",
                            SettingsField::SshHost,
                            &self.settings.ssh_host,
                            "e.g. server.example.com",
                            cx,
                        )
                        .label("host / ip"),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(div().w(px(130.0)).flex_shrink_0().child(
                        self.input_field(
                            "cfg-ssh-user",
                            SettingsField::SshUser,
                            &self.settings.ssh_user,
                            "e.g. root",
                            cx,
                        )
                        .label("user"),
                    ))
                    .child(div().w(px(84.0)).flex_shrink_0().child(
                        self.input_field(
                            "cfg-ssh-port",
                            SettingsField::SshPort,
                            &self.settings.ssh_port,
                            "22",
                            cx,
                        )
                        .label("port"),
                    ))
                    .child(div().flex_1().min_w_0().child(
                        self.input_field(
                            "cfg-ssh-id",
                            SettingsField::SshIdentity,
                            &self.settings.ssh_identity,
                            "~/.ssh/id_ed25519",
                            cx,
                        )
                        .label("identity file (optional)"),
                    )),
            )
            .child(
                div().flex().flex_row().justify_end().child(
                    Button::new("cfg-ssh-save", "Save Host", t)
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_new_ssh(cx);
                        })),
                ),
            );

        let mut list = Panel::new("SAVED CONNECTIONS", t);
        if self.config.ssh_hosts.is_empty() {
            list = list.child(self.empty_note(
                "No SSH hosts yet. Save one above for one-click connections.",
            ));
        }
        for (idx, host) in self.config.ssh_hosts.iter().enumerate() {
            let entry_conn = host.clone();
            let entry_edit = host.clone();
            let name_del = host.name.clone();
            let title = div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().text_color(t.accent).child(host.name.clone()))
                .child(div().child(host.display_target()));
            let command = div()
                .w_full()
                .overflow_hidden()
                .text_size(px(10.5))
                .text_color(t.text_dim)
                .child(host.ssh_command());

            list = list.child(
                ListRow::new(("cfg-ssh-row", idx), title, t)
                    .icon(Icon::Ssh, t.warning)
                    .detail(command)
                    .trailing(Button::new(("cfg-ssh-conn", idx), "Connect", t).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.settings.close();
                            this.connect_ssh(entry_conn.clone(), window, cx);
                        }),
                    ))
                    .trailing(
                        Button::new(("cfg-ssh-edit", idx), "Edit", t)
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.ssh_name = entry_edit.name.clone();
                                this.settings.ssh_host = entry_edit.host.clone();
                                this.settings.ssh_user = entry_edit.user.clone();
                                this.settings.ssh_port = if entry_edit.port == 22 {
                                    String::new()
                                } else {
                                    entry_edit.port.to_string()
                                };
                                this.settings.ssh_identity = entry_edit.identity_file.clone();
                                this.settings.focus_field(SettingsField::SshHost);
                                cx.notify();
                            })),
                    )
                    .trailing(
                        Button::new(("cfg-ssh-del", idx), "Delete", t)
                            .danger()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_ssh(name_del.clone(), cx);
                            })),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "SSH Hosts",
                format!(
                    "Saved locally in {} · Tab cycles fields, Enter saves.",
                    display_path(&config_path())
                ),
            ))
            .child(form_panel)
            .child(list)
    }

    fn render_appearance_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.app_theme();
        let pref_row = |id: &'static str,
                        title: &'static str,
                        desc: &'static str,
                        control: gpui::AnyElement| {
            ListRow::new(id, title, t)
                .detail(div().text_size(px(10.5)).text_color(t.text_dim).child(desc))
                .trailing(control)
        };

        let font_ctrl = Segmented::new(t)
            .option(
                "cfg-font-dec",
                "−",
                false,
                cx.listener(|this, _, _, cx| {
                    this.config.font.size = (this.config.font.size - 0.5).max(9.0);
                    this.save_preferences("Updated font size");
                    this.apply_font_to_sessions(cx);
                    cx.notify();
                }),
            )
            .value(format!("{:.1}", self.config.font.size))
            .option(
                "cfg-font-inc",
                "+",
                false,
                cx.listener(|this, _, _, cx| {
                    this.config.font.size = (this.config.font.size + 0.5).min(28.0);
                    this.save_preferences("Updated font size");
                    this.apply_font_to_sessions(cx);
                    cx.notify();
                }),
            )
            .into_any_element();

        let lh_ctrl = Segmented::new(t)
            .option(
                "cfg-lh-dec",
                "−",
                false,
                cx.listener(|this, _, _, cx| {
                    this.config.font.line_height = (this.config.font.line_height - 0.05).max(1.0);
                    this.save_preferences("Updated line height");
                    this.apply_font_to_sessions(cx);
                    cx.notify();
                }),
            )
            .value(format!("{:.2}", self.config.font.line_height))
            .option(
                "cfg-lh-inc",
                "+",
                false,
                cx.listener(|this, _, _, cx| {
                    this.config.font.line_height = (this.config.font.line_height + 0.05).min(2.0);
                    this.save_preferences("Updated line height");
                    this.apply_font_to_sessions(cx);
                    cx.notify();
                }),
            )
            .into_any_element();

        let cur_style = self.config.terminal.cursor_style;
        let mut cursor_ctrl = Segmented::new(t);
        for (id, label, style) in [
            ("cfg-cur-beam", "beam", CursorStyleConfig::Beam),
            ("cfg-cur-block", "block", CursorStyleConfig::Block),
            ("cfg-cur-under", "underline", CursorStyleConfig::Underline),
        ] {
            cursor_ctrl = cursor_ctrl.option(
                id,
                label,
                cur_style == style,
                cx.listener(move |this, _, _, cx| {
                    this.config.terminal.cursor_style = style;
                    this.save_preferences("Updated cursor style");
                    cx.notify();
                }),
            );
        }

        let ghost_ctrl = Toggle::new("cfg-toggle-ghost", self.config.intel.enable_ghost_text, t)
            .on_click(cx.listener(|this, _, _, cx| {
                this.config.intel.enable_ghost_text = !this.config.intel.enable_ghost_text;
                this.save_preferences("Updated ghost text preference");
                cx.notify();
            }))
            .into_any_element();

        let sugg_ctrl = Toggle::new(
            "cfg-toggle-sugg",
            self.config.intel.enable_history_suggestions,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.config.intel.enable_history_suggestions =
                !this.config.intel.enable_history_suggestions;
            this.save_preferences("Updated suggestions preference");
            cx.notify();
        }))
        .into_any_element();

        // Predefined Color Theme Gallery (8 Dark + 8 Light)
        let cur_bg = self.config.theme.background.to_lowercase();
        let grid = || div().flex().flex_row().flex_wrap().gap(px(4.0));
        let mut dark_grid = grid();
        let mut light_grid = grid();
        for (idx, preset) in PRESET_THEMES.iter().enumerate() {
            let is_active = preset.background.to_lowercase() == cur_bg;
            let hex = |value: &str| rgb(parse_hex_color(value).unwrap_or(0x808080));
            let theme_cfg = preset.to_theme_config();
            let preset_name = preset.name;

            let mut swatches = div().flex().flex_row().h(px(6.0));
            for color in &preset.ansi[1..7] {
                swatches = swatches.child(div().flex_1().h_full().bg(hex(color)));
            }

            let preview = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(8.0))
                .rounded(px(RADIUS))
                .border_1()
                .border_color(t.border)
                .bg(hex(preset.background))
                .text_size(px(10.5))
                .text_color(hex(preset.foreground))
                .child(preset.name)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(5.0))
                        .child(div().text_color(hex(preset.accent)).child("❯"))
                        .child("ls")
                        .child(div().text_color(hex(preset.ansi[2])).child("run.sh")),
                )
                .child(swatches);

            // The ring is always laid out, so selecting a theme shifts nothing.
            let card = div()
                .id(("cfg-theme", idx))
                .w(px(134.0))
                .p(px(1.0))
                .rounded(px(RADIUS + 2.0))
                .border_2()
                .border_color(if is_active { t.accent } else { transparent_black() })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.border_color(t.text_dim) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.config.theme = theme_cfg.clone();
                    this.apply_theme_to_sessions(cx);
                    this.save_preferences(&format!("Applied theme '{preset_name}'"));
                    cx.notify();
                }))
                .child(preview);

            if preset.is_light {
                light_grid = light_grid.child(card);
            } else {
                dark_grid = dark_grid.child(card);
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "Appearance & Themes",
                format!(
                    "16 predefined themes (8 dark, 8 light) · saved to {}",
                    display_path(&config_path())
                ),
            ))
            .child(Panel::new("DARK THEMES", t).child(dark_grid))
            .child(Panel::new("LIGHT THEMES", t).child(light_grid))
            .child(
                Panel::new("TERMINAL", t)
                    .child(pref_row(
                        "cfg-row-font",
                        "Font size",
                        "Cell text size in points",
                        font_ctrl,
                    ))
                    .child(pref_row(
                        "cfg-row-lh",
                        "Line height",
                        "Vertical spacing between rows",
                        lh_ctrl,
                    ))
                    .child(pref_row(
                        "cfg-row-cursor",
                        "Cursor style",
                        "Shape of the focused cursor",
                        cursor_ctrl.into_any_element(),
                    ))
                    .child(pref_row(
                        "cfg-row-ghost",
                        "Inline ghost text",
                        "Grey completion hint after the cursor",
                        ghost_ctrl,
                    ))
                    .child(pref_row(
                        "cfg-row-sugg",
                        "Autocomplete popover",
                        "Ranked suggestions while typing",
                        sugg_ctrl,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str, cursor: usize) -> SettingsState {
        SettingsState {
            active_field: SettingsField::ScriptCommand,
            script_command: text.to_string(),
            cursor,
            ..Default::default()
        }
    }

    #[test]
    fn up_and_down_keep_the_column_across_a_short_line() {
        let mut state = editor("abcdef\nx\nabcdef", 4);
        state.move_down();
        assert_eq!(state.cursor, 8);
        state.move_down();
        assert_eq!(state.cursor, 13);
        state.move_up();
        state.move_up();
        assert_eq!(state.cursor, 4);
    }

    #[test]
    fn home_end_and_delete_work_on_the_current_line() {
        let mut state = editor("one\ntwo words\nthree", 7);
        state.move_home();
        assert_eq!(state.cursor, 4);
        state.move_end();
        assert_eq!(state.cursor, 13);
        state.delete_to_start();
        assert_eq!(state.script_command, "one\n\nthree");
        state.delete_to_start();
        assert_eq!(state.script_command, "one\nthree");
    }

    #[test]
    fn vertical_movement_respects_multibyte_characters() {
        let mut state = editor("héllo\nwörld", 3);
        state.move_down();
        assert_eq!(&state.script_command[..state.cursor], "héllo\nwö");
    }
}
