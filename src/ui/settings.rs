//! Polished IDE-style Settings modal for managing:
//! 1. `~/.zshrc` PATH exports
//! 2. Reusable Caret command scripts
//! 3. Appearance & intelligence preferences (`config.toml`)

use gpui::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb, rgba,
};

use crate::engine::{
    CommandHighlighter, CursorStyleConfig, CustomScript, PRESET_THEMES, SshEntry, TokenKind,
    ZshrcPathEntry, add_zshrc_path, config_path, is_valid_script_name, load_zshrc_paths,
    parse_hex_color, remove_zshrc_path, sync_caret_scripts_zsh, zshrc_path,
};
use crate::ui::workspace::CaretWorkspace;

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
    pub message: Option<(String, bool)>, // (text, is_error)
}

impl SettingsState {
    pub fn open_modal(&mut self, tab: SettingsTab) {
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

    pub fn delete_to_start(&mut self) {
        let pos = self.clamped_cursor();
        self.active_input_mut().drain(0..pos);
        self.cursor = 0;
        self.select_all = false;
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
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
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

        let nav_item = |id: &'static str,
                        label: &'static str,
                        badge: Option<String>,
                        tab: SettingsTab| {
            let selected = active_tab == tab;
            let mut row = div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .bg(if selected {
                    self.app_theme().surface_active
                } else {
                    gpui::Hsla::from(rgba(0x00000000))
                })
                .border_1()
                .border_color(if selected {
                    self.app_theme().border
                } else {
                    gpui::Hsla::from(rgba(0x00000000))
                })
                .text_size(px(12.5))
                .text_color(if selected {
                    self.app_theme().text
                } else {
                    self.app_theme().text_muted
                })
                .hover(|s| s.bg(self.app_theme().surface_hover).text_color(self.app_theme().text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.settings.tab = tab;
                    this.settings.active_field = match tab {
                        SettingsTab::Paths => SettingsField::PathInput,
                        SettingsTab::Scripts => SettingsField::ScriptName,
                        SettingsTab::Ssh => SettingsField::SshName,
                        SettingsTab::Appearance => SettingsField::PathInput,
                    };
                    this.settings.message = None;
                    cx.notify();
                }))
                .child(label);

            if let Some(b) = badge {
                row = row.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded_full()
                        .bg(if selected {
                            self.app_theme().accent_soft
                        } else {
                            self.app_theme().border_subtle
                        })
                        .text_size(px(10.0))
                        .text_color(if selected {
                            self.app_theme().accent
                        } else {
                            self.app_theme().text_muted
                        })
                        .child(b),
                );
            }
            row
        };

        let t = self.app_theme();
        let left_nav = div()
            .w(px(190.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(14.0))
            .rounded_l(px(11.0))
            .bg(t.chrome_bg)
            .border_r_1()
            .border_color(t.border_subtle)
            .child(
                div()
                    .px(px(6.0))
                    .pb(px(10.0))
                    .text_size(px(15.0))
                    .text_color(self.app_theme().text)
                    .child("Settings"),
            )
            .child(
                div()
                    .px(px(6.0))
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
                    .px(px(6.0))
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
                    .px(px(6.0))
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
            .rounded_r(px(11.0))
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
                        div()
                            .id("cfg-close")
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(px(5.0))
                            .bg(self.app_theme().surface_bg)
                            .border_1()
                            .border_color(self.app_theme().border)
                            .text_size(px(11.0))
                            .text_color(self.app_theme().text_muted)
                            .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.close();
                                this.refocus_active(window, cx);
                                cx.notify();
                            }))
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .id("cfg-content-scroll")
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
            right_pane = right_pane.child(
                div()
                    .px(px(22.0))
                    .py(px(9.0))
                    .bg(if *is_err {
                        rgba(0x3a1f24cc)
                    } else {
                        rgba(0x142b1dcc)
                    })
                    .border_t_1()
                    .border_color(if *is_err {
                        rgb(0x6e2c33)
                    } else {
                        rgb(0x235232)
                    })
                    .text_size(px(11.5))
                    .text_color(if *is_err {
                        rgb(0xffa198)
                    } else {
                        rgb(0x7ee787)
                    })
                    .child(msg.clone()),
            );
        }

        let card = div()
            .w(px(820.0))
            .max_w(gpui::relative(0.94))
            .h(px(580.0))
            .max_h(gpui::relative(0.90))
            .rounded(px(12.0))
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
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(self.app_theme().border_subtle)
            .child(
                div()
                    .text_size(px(16.0))
                    .text_color(self.app_theme().text)
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(self.app_theme().text_muted)
                    .child(subtitle),
            )
    }

    fn render_paths_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let input_focused = self.settings.active_field == SettingsField::PathInput;
        let path_display = if self.settings.path_input.is_empty() {
            "/opt/homebrew/bin  or  $HOME/my-sdk/bin".to_string()
        } else {
            self.settings.path_input.clone()
        };

        let add_card = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(self.app_theme().surface_bg)
            .border_1()
            .border_color(self.app_theme().border_subtle)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(self.app_theme().text_muted)
                    .child("Add new directory to PATH"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("cfg-path-input")
                            .flex_1()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(self.app_theme().canvas_bg)
                            .border_1()
                            .border_color(if input_focused {
                                self.app_theme().accent
                            } else {
                                self.app_theme().border
                            })
                            .text_size(px(12.0))
                            .text_color(if self.settings.path_input.is_empty() {
                                self.app_theme().text_dim
                            } else {
                                self.app_theme().text
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.focus_field(SettingsField::PathInput);
                                cx.notify();
                            }))
                            .child(self.render_input_contents(
                                &self.settings.path_input,
                                "/opt/homebrew/bin  or  $HOME/my-sdk/bin",
                                input_focused,
                            )),
                    )
                    .child(
                        div()
                            .id("cfg-path-add")
                            .px(px(12.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x238636))
                            .text_size(px(12.0))
                            .text_color(rgb(0xffffff))
                            .hover(|s| s.bg(rgb(0x2ea043)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_new_path(cx);
                            }))
                            .child("Export"),
                    )
                    .child(
                        div()
                            .id("cfg-path-reload")
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(6.0))
                            .bg(self.app_theme().border_subtle)
                            .border_1()
                            .border_color(self.app_theme().border)
                            .text_size(px(12.0))
                            .text_color(self.app_theme().text)
                            .hover(|s| s.bg(self.app_theme().border))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(session) = this.active_session() {
                                    let cmd = format!("source \"{}\"\r", zshrc_path().display());
                                    session.update(cx, |s, _| s.send_bytes(cmd.as_bytes()));
                                }
                                this.settings.close();
                                this.refocus_active(window, cx);
                                cx.notify();
                            }))
                            .child("↻ Reload"),
                    ),
            );

        let mut list = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(5.0));

        if self.settings.zshrc_paths.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .rounded(px(8.0))
                    .bg(self.app_theme().chrome_bg)
                    .border_1()
                    .border_color(self.app_theme().border_subtle)
                    .text_size(px(12.0))
                    .text_color(self.app_theme().text_dim)
                    .child("No PATH exports found in ~/.zshrc yet. Add one above."),
            );
        } else {
            for (idx, entry) in self.settings.zshrc_paths.iter().enumerate() {
                let raw = entry.raw_line.clone();
                let (badge, badge_bg, badge_fg) = if entry.managed {
                    ("caret", self.app_theme().accent_soft, self.app_theme().accent)
                } else {
                    ("zshrc", self.app_theme().border_subtle, self.app_theme().text_muted)
                };
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(7.0))
                        .bg(self.app_theme().chrome_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded_full()
                                        .bg(badge_bg)
                                        .text_size(px(10.0))
                                        .text_color(badge_fg)
                                        .child(badge),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(self.app_theme().text)
                                        .child(entry.value.clone()),
                                ),
                        )
                        .child(
                            div()
                                .id(("cfg-rm-path", idx))
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(5.0))
                                .bg(self.app_theme().surface_bg)
                                .text_size(px(11.0))
                                .text_color(rgb(0xff7b72))
                                .hover(|s| s.bg(rgb(0x3a1f24)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_path_entry(raw.clone(), cx);
                                }))
                                .child("Remove"),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "PATH Exports",
                format!("Applies directly to {}", zshrc_path().display()),
            ))
            .child(add_card)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("ACTIVE EXPORTS"),
                    )
                    .child(list),
            )
    }

    fn render_scripts_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let field_box = |id: &'static str,
                         field: SettingsField,
                         label: &'static str,
                         value: &str,
                         placeholder: &'static str,
                         active_field: SettingsField| {
            let focused = active_field == field;
            let text = if value.is_empty() {
                placeholder.to_string()
            } else {
                value.to_string()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(self.app_theme().text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .id(id)
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(self.app_theme().canvas_bg)
                        .border_1()
                        .border_color(if focused {
                            self.app_theme().accent
                        } else {
                            self.app_theme().border
                        })
                        .text_size(px(12.0))
                        .text_color(if value.is_empty() {
                            self.app_theme().text_dim
                        } else {
                            self.app_theme().text
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.focus_field(field);
                            cx.notify();
                        }))
                        .child(self.render_input_contents(value, placeholder, focused)),
                )
        };

        let active = self.settings.active_field;
        let cmd_focused = active == SettingsField::ScriptCommand;

        // Multi-line syntax-highlighted code editor using tree-sitter-bash
        let mut highlighter = CommandHighlighter::new();
        let raw_lines: Vec<&str> = if self.settings.script_command.is_empty() {
            Vec::new()
        } else {
            self.settings.script_command.split('\n').collect()
        };

        let mut gutter = div()
            .flex()
            .flex_col()
            .items_end()
            .w(px(28.0))
            .pr(px(8.0))
            .py(px(8.0))
            .bg(self.app_theme().chrome_bg)
            .border_r_1()
            .border_color(self.app_theme().border_subtle)
            .font_family(self.config.font.family.clone())
            .text_size(px(11.5))
            .text_color(self.app_theme().text_dim);

        let mut code_area = div()
            .flex()
            .flex_col()
            .flex_1()
            .px(px(10.0))
            .py(px(8.0))
            .font_family(self.config.font.family.clone())
            .text_size(px(12.0));

        if raw_lines.is_empty() {
            gutter = gutter.child(div().h(px(18.0)).child("1"));
            code_area = code_area.child(
                div()
                    .h(px(18.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .text_color(self.app_theme().text_dim)
                            .child("# Write shell commands here (Enter = newline, ⌘Enter = save)"),
                    ),
            );
        } else {
            let last_idx = raw_lines.len() - 1;
            for (line_idx, line) in raw_lines.iter().enumerate() {
                gutter = gutter.child(
                    div()
                        .h(px(18.0))
                        .flex()
                        .items_center()
                        .child(format!("{}", line_idx + 1)),
                );

                let mut line_row = div()
                    .h(px(18.0))
                    .flex()
                    .flex_row()
                    .items_center();

                let tokens = highlighter.tokenize(line);
                if tokens.is_empty() {
                    if !line.is_empty() {
                        line_row = line_row.child(
                            div().text_color(self.app_theme().text).child((*line).to_string()),
                        );
                    }
                } else {
                    let mut cursor = 0usize;
                    for tok in tokens {
                        if tok.start > cursor {
                            line_row = line_row.child(
                                div()
                                    .text_color(self.app_theme().text_muted)
                                    .child(line[cursor..tok.start].to_string()),
                            );
                        }
                        let color = match tok.kind {
                            TokenKind::Command => self.app_theme().accent,
                            TokenKind::Flag => self.app_theme().git,
                            TokenKind::StringLiteral => self.app_theme().success,
                            TokenKind::Operator | TokenKind::Redirect => self.app_theme().danger,
                            TokenKind::Variable => self.app_theme().warning,
                            TokenKind::Comment => self.app_theme().text_dim,
                            TokenKind::Argument => self.app_theme().text,
                        };
                        line_row = line_row.child(
                            div()
                                .text_color(color)
                                .child(line[tok.start..tok.end].to_string()),
                        );
                        cursor = tok.end;
                    }
                    if cursor < line.len() {
                        line_row = line_row.child(
                            div()
                                .text_color(self.app_theme().text)
                                .child(line[cursor..].to_string()),
                        );
                    }
                }

                if cmd_focused && line_idx == last_idx {
                    line_row = line_row.child(div().text_color(self.app_theme().accent).child("▎"));
                }

                code_area = code_area.child(line_row);
            }
        }

        let code_editor = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_muted)
                            .child("Script Editor (sh/zsh)"),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(self.app_theme().text_dim)
                            .child("Tab = indent · Enter = newline · ⌘Enter = save"),
                    ),
            )
            .child(
                div()
                    .id("cfg-script-cmd")
                    .w_full()
                    .min_w_0()
                    .min_h(px(108.0))
                    .max_h(px(180.0))
                    .overflow_y_scroll()
                    .rounded(px(6.0))
                    .bg(self.app_theme().canvas_bg)
                    .border_1()
                    .border_color(if cmd_focused {
                        self.app_theme().accent
                    } else {
                        self.app_theme().border
                    })
                    .flex()
                    .flex_row()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.settings.active_field = SettingsField::ScriptCommand;
                        cx.notify();
                    }))
                    .child(gutter)
                    .child(code_area),
            );

        let form_card = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(self.app_theme().surface_bg)
            .border_1()
            .border_color(self.app_theme().border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(div().w(px(155.0)).flex_shrink_0().child(field_box(
                        "cfg-script-name",
                        SettingsField::ScriptName,
                        "Command Name",
                        &self.settings.script_name,
                        "e.g. devup",
                        active,
                    )))
                    .child(div().flex_1().min_w_0().child(field_box(
                        "cfg-script-desc",
                        SettingsField::ScriptDescription,
                        "Description (optional)",
                        &self.settings.script_description,
                        "e.g. Build and start app",
                        active,
                    ))),
            )
            .child(code_editor)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("cfg-script-save")
                            .px(px(14.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(rgb(0x238636))
                            .text_size(px(12.0))
                            .text_color(rgb(0xffffff))
                            .hover(|s| s.bg(rgb(0x2ea043)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_new_script(cx);
                            }))
                            .child("Save Script"),
                    ),
            );

        let mut list = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.0));

        if self.config.scripts.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .rounded(px(8.0))
                    .bg(self.app_theme().chrome_bg)
                    .border_1()
                    .border_color(self.app_theme().border_subtle)
                    .text_size(px(12.0))
                    .text_color(self.app_theme().text_dim)
                    .child("No reusable scripts yet. Save one above to run it from the sidebar or type its name like a command."),
            );
        } else {
            for (idx, script) in self.config.scripts.iter().enumerate() {
                let name_del = script.name.clone();
                let cmd_run = script.command.clone();
                let script_edit = script.clone();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(7.0))
                        .bg(self.app_theme().chrome_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(rgb(0x132b32))
                                                .text_size(px(11.5))
                                                .text_color(rgb(0x39c5cf))
                                                .child(script.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(self.app_theme().text_muted)
                                                .child(script.description.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(self.app_theme().text_dim)
                                        .child(script.command.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id(("cfg-run-script", idx))
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().accent_soft)
                                        .text_size(px(11.0))
                                        .text_color(self.app_theme().accent)
                                        .hover(|s| s.bg(self.app_theme().surface_active))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.run_script(cmd_run.clone(), window, cx);
                                        }))
                                        .child("▶ Run"),
                                )
                                .child(
                                    div()
                                        .id(("cfg-edit-script", idx))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().surface_bg)
                                        .text_size(px(11.0))
                                        .text_color(self.app_theme().text)
                                        .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.script_name = script_edit.name.clone();
                                            this.settings.script_command = script_edit.command.clone();
                                            this.settings.script_description =
                                                script_edit.description.clone();
                                            this.settings.active_field =
                                                SettingsField::ScriptCommand;
                                            cx.notify();
                                        }))
                                        .child("Edit"),
                                )
                                .child(
                                    div()
                                        .id(("cfg-del-script", idx))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().surface_bg)
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xff7b72))
                                        .hover(|s| s.bg(rgb(0x3a1f24)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_script(name_del.clone(), cx);
                                        }))
                                        .child("Delete"),
                                ),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "Reusable Scripts",
                "Callable as shell commands and from the sidebar · Tab cycles fields, Enter saves.".into(),
            ))
            .child(form_card)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("SAVED SCRIPTS"),
                    )
                    .child(list),
            )
    }

    fn render_ssh_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let field_box = |id: &'static str,
                         field: SettingsField,
                         label: &'static str,
                         value: &str,
                         placeholder: &'static str,
                         active_field: SettingsField| {
            let focused = active_field == field;
            let text = if value.is_empty() {
                placeholder.to_string()
            } else {
                value.to_string()
            };
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(self.app_theme().text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .id(id)
                        .px(px(10.0))
                        .py(px(6.5))
                        .rounded(px(6.0))
                        .bg(self.app_theme().canvas_bg)
                        .border_1()
                        .border_color(if focused {
                            self.app_theme().accent
                        } else {
                            self.app_theme().border
                        })
                        .text_size(px(12.0))
                        .text_color(if value.is_empty() {
                            self.app_theme().text_dim
                        } else {
                            self.app_theme().text
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.settings.focus_field(field);
                            cx.notify();
                        }))
                        .child(self.render_input_contents(value, placeholder, focused)),
                )
        };

        let active = self.settings.active_field;
        let form_card = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(self.app_theme().surface_bg)
            .border_1()
            .border_color(self.app_theme().border_subtle)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(div().w(px(150.0)).child(field_box(
                        "cfg-ssh-name",
                        SettingsField::SshName,
                        "Label",
                        &self.settings.ssh_name,
                        "e.g. prod",
                        active,
                    )))
                    .child(div().flex_1().child(field_box(
                        "cfg-ssh-host",
                        SettingsField::SshHost,
                        "Host / IP",
                        &self.settings.ssh_host,
                        "e.g. server.example.com",
                        active,
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap(px(8.0))
                    .child(div().w(px(130.0)).child(field_box(
                        "cfg-ssh-user",
                        SettingsField::SshUser,
                        "User",
                        &self.settings.ssh_user,
                        "e.g. root",
                        active,
                    )))
                    .child(div().w(px(74.0)).child(field_box(
                        "cfg-ssh-port",
                        SettingsField::SshPort,
                        "Port",
                        &self.settings.ssh_port,
                        "22",
                        active,
                    )))
                    .child(div().flex_1().child(field_box(
                        "cfg-ssh-id",
                        SettingsField::SshIdentity,
                        "Identity File (optional)",
                        &self.settings.ssh_identity,
                        "~/.ssh/id_ed25519",
                        active,
                    )))
                    .child(
                        div()
                            .id("cfg-ssh-save")
                            .px(px(12.0))
                            .py(px(6.5))
                            .rounded(px(6.0))
                            .bg(rgb(0x238636))
                            .text_size(px(12.0))
                            .text_color(rgb(0xffffff))
                            .hover(|s| s.bg(rgb(0x2ea043)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_new_ssh(cx);
                            }))
                            .child("Save Host"),
                    ),
            );

        let mut list = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.0));

        if self.config.ssh_hosts.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .rounded(px(8.0))
                    .bg(self.app_theme().chrome_bg)
                    .border_1()
                    .border_color(self.app_theme().border_subtle)
                    .text_size(px(12.0))
                    .text_color(self.app_theme().text_dim)
                    .child("No SSH hosts saved yet. Add one above for one-click connections."),
            );
        } else {
            for (idx, host) in self.config.ssh_hosts.iter().enumerate() {
                let entry_conn = host.clone();
                let entry_edit = host.clone();
                let name_del = host.name.clone();
                list = list.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(7.0))
                        .bg(self.app_theme().chrome_bg)
                        .border_1()
                        .border_color(self.app_theme().border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(self.app_theme().surface_active)
                                                .text_size(px(11.5))
                                                .text_color(self.app_theme().accent)
                                                .child(host.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(self.app_theme().text)
                                                .child(host.display_target()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(self.app_theme().text_dim)
                                        .child(host.ssh_command()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id(("cfg-ssh-conn", idx))
                                        .px(px(10.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().accent_soft)
                                        .text_size(px(11.0))
                                        .text_color(self.app_theme().accent)
                                        .hover(|s| s.bg(self.app_theme().surface_active))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.settings.close();
                                            this.connect_ssh(entry_conn.clone(), window, cx);
                                        }))
                                        .child("Connect"),
                                )
                                .child(
                                    div()
                                        .id(("cfg-ssh-edit", idx))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().surface_bg)
                                        .text_size(px(11.0))
                                        .text_color(self.app_theme().text)
                                        .hover(|s| s.bg(self.app_theme().border).text_color(self.app_theme().text))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.ssh_name = entry_edit.name.clone();
                                            this.settings.ssh_host = entry_edit.host.clone();
                                            this.settings.ssh_user = entry_edit.user.clone();
                                            this.settings.ssh_port = if entry_edit.port == 22 {
                                                String::new()
                                            } else {
                                                entry_edit.port.to_string()
                                            };
                                            this.settings.ssh_identity =
                                                entry_edit.identity_file.clone();
                                            this.settings.active_field = SettingsField::SshHost;
                                            cx.notify();
                                        }))
                                        .child("Edit"),
                                )
                                .child(
                                    div()
                                        .id(("cfg-ssh-del", idx))
                                        .px(px(9.0))
                                        .py(px(4.0))
                                        .rounded(px(5.0))
                                        .bg(self.app_theme().surface_bg)
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xff7b72))
                                        .hover(|s| s.bg(rgb(0x3a1f24)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.delete_ssh(name_del.clone(), cx);
                                        }))
                                        .child("Delete"),
                                ),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.section_header(
                "SSH Hosts",
                format!(
                    "Saved locally in {} · Tab cycles fields, Enter saves.",
                    config_path().display()
                ),
            ))
            .child(form_card)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("SAVED CONNECTIONS"),
                    )
                    .child(list),
            )
    }

    fn render_appearance_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pref_row = |title: &'static str, desc: &'static str, control: gpui::AnyElement| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(11.0))
                .rounded(px(8.0))
                .bg(self.app_theme().chrome_bg)
                .border_1()
                .border_color(self.app_theme().border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(div().text_size(px(12.5)).text_color(self.app_theme().text).child(title))
                        .child(div().text_size(px(11.0)).text_color(self.app_theme().text_muted).child(desc)),
                )
                .child(control)
        };

        let cur_font = self.config.font.size;
        let font_ctrl = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .id("cfg-font-dec")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(self.app_theme().border_subtle)
                    .text_color(self.app_theme().text)
                    .hover(|s| s.bg(self.app_theme().border))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.font.size = (this.config.font.size - 0.5).max(9.0);
                        this.save_preferences("Updated font size");
                        cx.notify();
                    }))
                    .child("−"),
            )
            .child(
                div()
                    .w(px(46.0))
                    .flex()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(self.app_theme().text)
                    .child(format!("{cur_font:.1}")),
            )
            .child(
                div()
                    .id("cfg-font-inc")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(self.app_theme().border_subtle)
                    .text_color(self.app_theme().text)
                    .hover(|s| s.bg(self.app_theme().border))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.font.size = (this.config.font.size + 0.5).min(28.0);
                        this.save_preferences("Updated font size");
                        cx.notify();
                    }))
                    .child("+"),
            )
            .into_any_element();

        let cur_lh = self.config.font.line_height;
        let lh_ctrl = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .id("cfg-lh-dec")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(self.app_theme().border_subtle)
                    .text_color(self.app_theme().text)
                    .hover(|s| s.bg(self.app_theme().border))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.font.line_height =
                            (this.config.font.line_height - 0.05).max(1.0);
                        this.save_preferences("Updated line height");
                        cx.notify();
                    }))
                    .child("−"),
            )
            .child(
                div()
                    .w(px(46.0))
                    .flex()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(self.app_theme().text)
                    .child(format!("{cur_lh:.2}")),
            )
            .child(
                div()
                    .id("cfg-lh-inc")
                    .w(px(26.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .bg(self.app_theme().border_subtle)
                    .text_color(self.app_theme().text)
                    .hover(|s| s.bg(self.app_theme().border))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.font.line_height =
                            (this.config.font.line_height + 0.05).min(2.0);
                        this.save_preferences("Updated line height");
                        cx.notify();
                    }))
                    .child("+"),
            )
            .into_any_element();

        let cur_style = self.config.terminal.cursor_style;
        let seg_btn = |id: &'static str, label: &'static str, style: CursorStyleConfig| {
            let active = cur_style == style;
            div()
                .id(id)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(if active { self.app_theme().accent_soft } else { self.app_theme().surface_bg })
                .border_1()
                .border_color(if active {
                    self.app_theme().accent
                } else {
                    self.app_theme().border
                })
                .text_size(px(11.5))
                .text_color(if active {
                    self.app_theme().accent
                } else {
                    self.app_theme().text_muted
                })
                .hover(|s| s.bg(self.app_theme().surface_hover).text_color(self.app_theme().text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.config.terminal.cursor_style = style;
                    this.save_preferences("Updated cursor style");
                    cx.notify();
                }))
                .child(label)
        };
        let cursor_ctrl = div()
            .flex()
            .flex_row()
            .gap(px(5.0))
            .child(seg_btn("cfg-cur-beam", "Beam", CursorStyleConfig::Beam))
            .child(seg_btn("cfg-cur-block", "Block", CursorStyleConfig::Block))
            .child(seg_btn("cfg-cur-under", "Underline", CursorStyleConfig::Underline))
            .into_any_element();

        let ghost_on = self.config.intel.enable_ghost_text;
        let ghost_ctrl = div()
            .id("cfg-toggle-ghost")
            .px(px(11.0))
            .py(px(4.0))
            .rounded_full()
            .bg(if ghost_on { gpui::Hsla::from(rgb(0x238636)) } else { self.app_theme().border_subtle })
            .text_size(px(11.0))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(if ghost_on { gpui::Hsla::from(rgb(0x2ea043)) } else { self.app_theme().border }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.config.intel.enable_ghost_text = !this.config.intel.enable_ghost_text;
                this.save_preferences("Updated ghost text preference");
                cx.notify();
            }))
            .child(if ghost_on { "On" } else { "Off" })
            .into_any_element();

        let sugg_on = self.config.intel.enable_history_suggestions;
        let sugg_ctrl = div()
            .id("cfg-toggle-sugg")
            .px(px(11.0))
            .py(px(4.0))
            .rounded_full()
            .bg(if sugg_on { gpui::Hsla::from(rgb(0x238636)) } else { self.app_theme().border_subtle })
            .text_size(px(11.0))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(if sugg_on { gpui::Hsla::from(rgb(0x2ea043)) } else { self.app_theme().border }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.config.intel.enable_history_suggestions =
                    !this.config.intel.enable_history_suggestions;
                this.save_preferences("Updated suggestions preference");
                cx.notify();
            }))
            .child(if sugg_on { "On" } else { "Off" })
            .into_any_element();

        // Predefined Color Theme Gallery (8 Dark + 8 Light)
        let cur_bg = self.config.theme.background.to_lowercase();
        let mut dark_grid = div().flex().flex_row().flex_wrap().gap(px(8.0));
        let mut light_grid = div().flex().flex_row().flex_wrap().gap(px(8.0));
        for (idx, preset) in PRESET_THEMES.iter().enumerate() {
            let is_active = preset.background.to_lowercase() == cur_bg;
            let bg_hex = parse_hex_color(preset.background).unwrap_or(0x0d1117);
            let fg_hex = parse_hex_color(preset.foreground).unwrap_or(0xe6edf3);
            let red_hex = parse_hex_color(preset.ansi[1]).unwrap_or(0xff7b72);
            let grn_hex = parse_hex_color(preset.ansi[2]).unwrap_or(0x3fb950);
            let ylw_hex = parse_hex_color(preset.ansi[3]).unwrap_or(0xd29922);
            let blu_hex = parse_hex_color(preset.ansi[4]).unwrap_or(0x58a6ff);
            let mag_hex = parse_hex_color(preset.ansi[5]).unwrap_or(0xbc8cff);
            let theme_cfg = preset.to_theme_config();
            let preset_name = preset.name;

            let card = div()
                .id(("cfg-theme", idx))
                .w(px(132.0))
                .p(px(8.0))
                .rounded(px(7.0))
                .bg(rgb(bg_hex))
                .border_1()
                .border_color(if is_active {
                    self.app_theme().accent
                } else {
                    self.app_theme().border
                })
                .flex()
                .flex_col()
                .gap(px(6.0))
                .hover(|s| s.border_color(self.app_theme().accent))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.config.theme = theme_cfg.clone();
                    this.apply_theme_to_sessions(cx);
                    this.save_preferences(&format!("Applied theme '{preset_name}'"));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(3.5))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(red_hex)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(ylw_hex)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(grn_hex)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(blu_hex)))
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(rgb(mag_hex))),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(fg_hex))
                        .child(preset.name),
                );

            if preset.is_light {
                light_grid = light_grid.child(card);
            } else {
                dark_grid = dark_grid.child(card);
            }
        }

        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.section_header(
                "Appearance & Themes",
                format!(
                    "16 predefined themes (8 dark, 8 light) · saved to {}",
                    config_path().display()
                ),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("DARK THEMES (8)"),
                    )
                    .child(dark_grid),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(self.app_theme().text_dim)
                            .child("LIGHT THEMES (8)"),
                    )
                    .child(light_grid),
            )
            .child(pref_row("Font Size", "Monospace cell text size in points", font_ctrl))
            .child(pref_row("Line Height", "Vertical spacing multiplier between rows", lh_ctrl))
            .child(pref_row("Cursor Style", "Default shape for focused terminal cursor", cursor_ctrl))
            .child(pref_row("Inline Ghost Text", "Show grey completion hints after the cursor", ghost_ctrl))
            .child(pref_row("Autocomplete Popover", "Show fuzzy-ranked suggestions while typing", sugg_ctrl))
    }
}
