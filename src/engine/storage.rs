//! Local-first configuration (`config.toml`) and SQLite FTS5 command history (`history.db`).
//!
//! No telemetry or cloud sync. All user state lives in platform-standard local paths:
//! - Config: `~/.config/caret/config.toml` (macOS/Linux) or `%APPDATA%\caret\config.toml` (Windows)
//! - History DB: `<platform_data_dir>/caret/history.db`

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

/// Top-level local configuration for Caret.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CaretConfig {
    pub font: FontConfig,
    pub terminal: TerminalConfig,
    pub theme: ThemeConfig,
    pub window: WindowConfig,
    pub intel: IntelConfig,
    pub scripts: Vec<CustomScript>,
    pub ssh_hosts: Vec<SshEntry>,
}

/// A saved SSH connection entry for one-click connections in a new terminal tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshEntry {
    pub name: String,
    pub host: String,
    #[serde(default)]
    pub user: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub identity_file: String,
}

fn default_ssh_port() -> u16 {
    22
}

impl SshEntry {
    /// Build the shell command used to open this SSH connection.
    pub fn ssh_command(&self) -> String {
        let mut parts = vec!["ssh".to_string()];
        if self.port != 22 && self.port != 0 {
            parts.push("-p".to_string());
            parts.push(self.port.to_string());
        }
        let id = self.identity_file.trim();
        if !id.is_empty() {
            parts.push("-i".to_string());
            if id.contains(' ') {
                parts.push(format!("\"{id}\""));
            } else {
                parts.push(id.to_string());
            }
        }
        let target = if self.user.trim().is_empty() {
            self.host.trim().to_string()
        } else {
            format!("{}@{}", self.user.trim(), self.host.trim())
        };
        parts.push(target);
        parts.join(" ")
    }

    pub fn display_target(&self) -> String {
        let base = if self.user.trim().is_empty() {
            self.host.trim().to_string()
        } else {
            format!("{}@{}", self.user.trim(), self.host.trim())
        };
        if self.port != 22 && self.port != 0 {
            format!("{base}:{}", self.port)
        } else {
            base
        }
    }
}

/// A user-defined reusable script that can be run from the UI or typed like a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomScript {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FontConfig {
    pub family: String,
    pub size: f32,
    pub line_height: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalConfig {
    pub shell: Option<String>,
    pub scrollback_lines: usize,
    pub cursor_blink: bool,
    pub cursor_style: CursorStyleConfig,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorStyleConfig {
    Block,
    Beam,
    Underline,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeConfig {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub selection: String,
    pub accent: String,
    pub ansi: [String; 16],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub width: f32,
    pub height: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub opacity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IntelConfig {
    pub enable_history_suggestions: bool,
    pub enable_ghost_text: bool,
    pub max_suggestions: usize,
}

impl Default for CaretConfig {
    fn default() -> Self {
        Self {
            font: FontConfig::default(),
            terminal: TerminalConfig::default(),
            theme: ThemeConfig::default(),
            window: WindowConfig::default(),
            intel: IntelConfig::default(),
            scripts: Vec::new(),
            ssh_hosts: Vec::new(),
        }
    }
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            family: "Menlo".to_string(),
            #[cfg(target_os = "windows")]
            family: "Cascadia Mono".to_string(),
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            family: "DejaVu Sans Mono".to_string(),
            size: 13.5,
            line_height: 1.35,
        }
    }
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: None,
            scrollback_lines: 10_000,
            cursor_blink: true,
            cursor_style: CursorStyleConfig::Beam,
        }
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            background: "#0d1117".to_string(),
            foreground: "#e6edf3".to_string(),
            cursor: "#58a6ff".to_string(),
            selection: "#264f78".to_string(),
            accent: "#58a6ff".to_string(),
            ansi: [
                "#484f58".to_string(), // black
                "#ff7b72".to_string(), // red
                "#3fb950".to_string(), // green
                "#d29922".to_string(), // yellow
                "#58a6ff".to_string(), // blue
                "#bc8cff".to_string(), // magenta
                "#39c5cf".to_string(), // cyan
                "#b1bac4".to_string(), // white
                "#6e7681".to_string(), // bright black
                "#ffa198".to_string(), // bright red
                "#56d364".to_string(), // bright green
                "#e3b341".to_string(), // bright yellow
                "#79c0ff".to_string(), // bright blue
                "#d2a8ff".to_string(), // bright magenta
                "#56d4dd".to_string(), // bright cyan
                "#f0f6fc".to_string(), // bright white
            ],
        }
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 1120.0,
            height: 720.0,
            padding_x: 12.0,
            padding_y: 10.0,
            opacity: 1.0,
        }
    }
}

impl Default for IntelConfig {
    fn default() -> Self {
        Self {
            enable_history_suggestions: true,
            enable_ghost_text: true,
            max_suggestions: 8,
        }
    }
}

/// Returns `~/.config/caret/config.toml` (macOS/Linux) or `%APPDATA%\caret\config.toml` (Windows).
pub fn config_path() -> PathBuf {
    #[cfg(windows)]
    {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("caret")
            .join("config.toml")
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return PathBuf::from(xdg).join("caret").join("config.toml");
        }
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("caret")
            .join("config.toml")
    }
}

/// Returns `<platform_data_dir>/caret/history.db`.
pub fn history_db_path() -> PathBuf {
    dirs::data_local_dir()
        .or_else(dirs::data_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("caret")
        .join("history.db")
}

impl CaretConfig {
    /// Load configuration from disk, creating defaults if the file does not exist.
    pub fn load_or_default() -> Self {
        let path = config_path();
        if let Ok(contents) = fs::read_to_string(&path)
            && let Ok(cfg) = toml::from_str::<CaretConfig>(&contents)
        {
            return cfg;
        }
        Self::default()
    }

    /// Write the current configuration to disk (creating parent directories if needed).
    pub fn save(&self) -> Result<PathBuf> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create config dir {}", parent.display()))?;
        }
        let body = toml::to_string_pretty(self).context("failed to serialize config")?;
        fs::write(&path, body)
            .with_context(|| format!("failed to write config file {}", path.display()))?;
        Ok(path)
    }
}

/// A persisted command history entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: i64,
    pub command: String,
    pub cwd: Option<String>,
    pub exit_code: Option<i32>,
    pub timestamp: i64,
    pub duration_ms: Option<i64>,
}

/// Local SQLite FTS5 store for command history.
pub struct HistoryStore {
    conn: Connection,
}

impl HistoryStore {
    /// Open (or create) the history database at the platform default path.
    pub fn open_default() -> Result<Self> {
        let path = history_db_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create data dir {}", parent.display()))?;
        }
        Self::open(&path)
    }

    /// Open (or create) a history database at a specific file path.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open SQLite DB at {}", path.display()))?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    /// Open an in-memory history database (useful for tests or fallback).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("failed to open in-memory SQLite DB")?;
        let store = Self { conn };
        store.init_schema()?;
        Ok(store)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                command TEXT NOT NULL,
                cwd TEXT,
                exit_code INTEGER,
                timestamp INTEGER NOT NULL,
                duration_ms INTEGER
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
                command,
                content='history',
                content_rowid='id',
                tokenize='unicode61'
            );

            CREATE TRIGGER IF NOT EXISTS history_ai AFTER INSERT ON history BEGIN
                INSERT INTO history_fts(rowid, command) VALUES (new.id, new.command);
            END;

            CREATE TRIGGER IF NOT EXISTS history_ad AFTER DELETE ON history BEGIN
                INSERT INTO history_fts(history_fts, rowid, command) VALUES ('delete', old.id, old.command);
            END;
            "#,
        )?;
        Ok(())
    }

    /// Record a command execution in local history.
    pub fn record(
        &self,
        command: &str,
        cwd: Option<&str>,
        exit_code: Option<i32>,
        duration_ms: Option<i64>,
    ) -> Result<i64> {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return Ok(0);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        self.conn.execute(
            "INSERT INTO history (command, cwd, exit_code, timestamp, duration_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![trimmed, cwd, exit_code, now, duration_ms],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Return the most recent unique commands.
    pub fn recent(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, command, cwd, exit_code, timestamp, duration_ms
             FROM history
             GROUP BY command
             ORDER BY MAX(id) DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok(HistoryEntry {
                id: row.get(0)?,
                command: row.get(1)?,
                cwd: row.get(2)?,
                exit_code: row.get(3)?,
                timestamp: row.get(4)?,
                duration_ms: row.get(5)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// Search command history using SQLite FTS5 prefix/full-text matching.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        let q = query.trim();
        if q.is_empty() {
            return self.recent(limit);
        }

        // Convert plain terms into safe quoted FTS5 prefix queries.
        let fts_query = q
            .split_whitespace()
            .map(|tok| format!("\"{}\"*", tok.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" AND ");

        let mut stmt = self.conn.prepare(
            "SELECT h.id, h.command, h.cwd, h.exit_code, h.timestamp, h.duration_ms
             FROM history_fts f
             JOIN history h ON h.id = f.rowid
             WHERE history_fts MATCH ?1
             GROUP BY h.command
             ORDER BY MAX(h.id) DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_query, limit as i64], |row| {
            Ok(HistoryEntry {
                id: row.get(0)?,
                command: row.get(1)?,
                cwd: row.get(2)?,
                exit_code: row.get(3)?,
                timestamp: row.get(4)?,
                duration_ms: row.get(5)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }
}

/// Parse a `#RRGGBB` hex color string into `0xRRGGBB`.
pub fn parse_hex_color(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// A built-in predefined theme preset with full ANSI palette.
#[derive(Debug, Clone, Copy)]
pub struct ThemePreset {
    pub name: &'static str,
    pub is_light: bool,
    pub background: &'static str,
    pub foreground: &'static str,
    pub cursor: &'static str,
    pub selection: &'static str,
    pub accent: &'static str,
    pub ansi: [&'static str; 16],
}

impl ThemePreset {
    pub fn to_theme_config(self) -> ThemeConfig {
        ThemeConfig {
            background: self.background.to_string(),
            foreground: self.foreground.to_string(),
            cursor: self.cursor.to_string(),
            selection: self.selection.to_string(),
            accent: self.accent.to_string(),
            ansi: self.ansi.map(str::to_string),
        }
    }
}

pub const PRESET_THEMES: &[ThemePreset] = &[
    // ── Dark Mode (8) ───────────────────────────────────────────────────────
    ThemePreset {
        name: "GitHub Dark",
        is_light: false,
        background: "#0d1117",
        foreground: "#e6edf3",
        cursor: "#58a6ff",
        selection: "#264f78",
        accent: "#58a6ff",
        ansi: [
            "#484f58", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff", "#39c5cf", "#b1bac4",
            "#6e7681", "#ffa198", "#56d364", "#e3b341", "#79c0ff", "#d2a8ff", "#56d4dd", "#f0f6fc",
        ],
    },
    ThemePreset {
        name: "Tokyo Night",
        is_light: false,
        background: "#1a1b26",
        foreground: "#c0caf5",
        cursor: "#7aa2f7",
        selection: "#283457",
        accent: "#7aa2f7",
        ansi: [
            "#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6",
            "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5",
        ],
    },
    ThemePreset {
        name: "Catppuccin Mocha",
        is_light: false,
        background: "#1e1e2e",
        foreground: "#cdd6f4",
        cursor: "#f5e0dc",
        selection: "#313244",
        accent: "#89b4fa",
        ansi: [
            "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de",
            "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8",
        ],
    },
    ThemePreset {
        name: "Dracula",
        is_light: false,
        background: "#282a36",
        foreground: "#f8f8f2",
        cursor: "#ff79c6",
        selection: "#44475a",
        accent: "#bd93f9",
        ansi: [
            "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2",
            "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff",
        ],
    },
    ThemePreset {
        name: "Nord",
        is_light: false,
        background: "#2e3440",
        foreground: "#d8dee9",
        cursor: "#88c0d0",
        selection: "#434c5e",
        accent: "#88c0d0",
        ansi: [
            "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0",
            "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4",
        ],
    },
    ThemePreset {
        name: "Gruvbox Dark",
        is_light: false,
        background: "#282828",
        foreground: "#ebdbb2",
        cursor: "#fabd2f",
        selection: "#504945",
        accent: "#fe8019",
        ansi: [
            "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
            "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
        ],
    },
    ThemePreset {
        name: "One Dark Pro",
        is_light: false,
        background: "#21252b",
        foreground: "#abb2bf",
        cursor: "#528bff",
        selection: "#3e4451",
        accent: "#61afef",
        ansi: [
            "#282c34", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#abb2bf",
            "#5c6370", "#e06c75", "#98c379", "#e5c07b", "#61afef", "#c678dd", "#56b6c2", "#ffffff",
        ],
    },
    ThemePreset {
        name: "Rosé Pine",
        is_light: false,
        background: "#191724",
        foreground: "#e0def4",
        cursor: "#ebbcba",
        selection: "#403d52",
        accent: "#c4a7e7",
        ansi: [
            "#26233a", "#eb6f92", "#31748f", "#f6c177", "#9ccfd8", "#c4a7e7", "#ebbcba", "#e0def4",
            "#6e6a86", "#eb6f92", "#31748f", "#f6c177", "#9ccfd8", "#c4a7e7", "#ebbcba", "#e0def4",
        ],
    },
    // ── Light Mode (8) ──────────────────────────────────────────────────────
    ThemePreset {
        name: "Solarized Light",
        is_light: true,
        background: "#fdf6e3",
        foreground: "#586e75",
        cursor: "#268bd2",
        selection: "#eee8d5",
        accent: "#268bd2",
        ansi: [
            "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
            "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
        ],
    },
    ThemePreset {
        name: "GitHub Light",
        is_light: true,
        background: "#ffffff",
        foreground: "#1f2328",
        cursor: "#0969da",
        selection: "#ddf4ff",
        accent: "#0969da",
        ansi: [
            "#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df", "#1b7c83", "#6e7781",
            "#57606a", "#a40e26", "#1a7f37", "#633c01", "#218bff", "#a475f9", "#3192aa", "#8c959f",
        ],
    },
    ThemePreset {
        name: "Catppuccin Latte",
        is_light: true,
        background: "#eff1f5",
        foreground: "#4c4f69",
        cursor: "#dc8a78",
        selection: "#ccd0da",
        accent: "#1e66f5",
        ansi: [
            "#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be",
            "#6c6f85", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#bcc0cc",
        ],
    },
    ThemePreset {
        name: "Tokyo Night Day",
        is_light: true,
        background: "#e1e2e7",
        foreground: "#3760bf",
        cursor: "#2e7de9",
        selection: "#b7c1e3",
        accent: "#2e7de9",
        ansi: [
            "#e9e9ed", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#6172b0",
            "#a1a6c5", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#3760bf",
        ],
    },
    ThemePreset {
        name: "One Light",
        is_light: true,
        background: "#fafafa",
        foreground: "#383a42",
        cursor: "#526fff",
        selection: "#e5e5e6",
        accent: "#4078f2",
        ansi: [
            "#383a42", "#e45649", "#50a14f", "#c18401", "#4078f2", "#a626a4", "#0184bc", "#a0a1a7",
            "#4f525e", "#e45649", "#50a14f", "#c18401", "#4078f2", "#a626a4", "#0184bc", "#fafafa",
        ],
    },
    ThemePreset {
        name: "Gruvbox Light",
        is_light: true,
        background: "#fbf1c7",
        foreground: "#3c3836",
        cursor: "#af3a03",
        selection: "#d5c4a1",
        accent: "#d65d0e",
        ansi: [
            "#fbf1c7", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#7c6f64",
            "#928374", "#9d0006", "#79740e", "#b57614", "#076678", "#8f3f71", "#427b58", "#3c3836",
        ],
    },
    ThemePreset {
        name: "Nord Light",
        is_light: true,
        background: "#eceff4",
        foreground: "#2e3440",
        cursor: "#5e81ac",
        selection: "#d8dee9",
        accent: "#5e81ac",
        ansi: [
            "#3b4252", "#bf616a", "#a3be8c", "#d08770", "#5e81ac", "#b48ead", "#88c0d0", "#4c566a",
            "#434c5e", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#2e3440",
        ],
    },
    ThemePreset {
        name: "Rosé Pine Dawn",
        is_light: true,
        background: "#faf4ed",
        foreground: "#575279",
        cursor: "#b4637a",
        selection: "#dfdad9",
        accent: "#907aa9",
        ansi: [
            "#f2e9e1", "#b4637a", "#286983", "#ea9d34", "#56949f", "#907aa9", "#d7827e", "#575279",
            "#9893a5", "#b4637a", "#286983", "#ea9d34", "#56949f", "#907aa9", "#d7827e", "#575279",
        ],
    },
];

const CARET_PATHS_START: &str = "# >>> caret managed paths >>>";
const CARET_PATHS_END: &str = "# <<< caret managed paths <<<";

/// A single `export PATH=...` entry found in `~/.zshrc`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZshrcPathEntry {
    pub raw_line: String,
    pub value: String,
    pub managed: bool,
}

/// Returns the user's `~/.zshrc` path.
pub fn zshrc_path() -> PathBuf {
    if let Ok(zdotdir) = std::env::var("ZDOTDIR")
        && !zdotdir.is_empty()
        && !zdotdir.ends_with("/caret/zsh")
    {
        return PathBuf::from(zdotdir).join(".zshrc");
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".zshrc")
}

/// Read all `export PATH=...` entries currently present in `~/.zshrc`.
pub fn load_zshrc_paths() -> Vec<ZshrcPathEntry> {
    load_zshrc_paths_from(&zshrc_path())
}

pub fn load_zshrc_paths_from(path: &Path) -> Vec<ZshrcPathEntry> {
    let Ok(contents) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    let mut in_managed = false;
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed == CARET_PATHS_START {
            in_managed = true;
            continue;
        }
        if trimmed == CARET_PATHS_END {
            in_managed = false;
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("export PATH=") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            // Extract just the custom path portion (before `:$PATH` or after `$PATH:`).
            let value = unquoted
                .strip_suffix(":$PATH")
                .or_else(|| unquoted.strip_suffix(":${PATH}"))
                .or_else(|| unquoted.strip_prefix("$PATH:"))
                .or_else(|| unquoted.strip_prefix("${PATH}:"))
                .unwrap_or(unquoted)
                .to_string();
            if !value.is_empty() {
                entries.push(ZshrcPathEntry {
                    raw_line: trimmed.to_string(),
                    value,
                    managed: in_managed,
                });
            }
        }
    }
    entries
}

/// Append a new `export PATH="<entry>:$PATH"` line inside Caret's managed block in `~/.zshrc`.
pub fn add_zshrc_path(new_path: &str) -> Result<PathBuf> {
    let path = zshrc_path();
    add_zshrc_path_in(&path, new_path)?;
    Ok(path)
}

pub fn add_zshrc_path_in(zshrc: &Path, new_path: &str) -> Result<()> {
    let cleaned = new_path.trim().trim_matches('"').trim_matches('\'');
    if cleaned.is_empty() {
        anyhow::bail!("PATH entry cannot be empty");
    }
    let export_line = format!("export PATH=\"{cleaned}:$PATH\"");
    let contents = fs::read_to_string(zshrc).unwrap_or_default();

    let updated = if let (Some(start_idx), Some(end_idx)) = (
        contents.find(CARET_PATHS_START),
        contents.find(CARET_PATHS_END),
    ) && end_idx > start_idx
    {
        let before_end = &contents[..end_idx];
        let after_end = &contents[end_idx..];
        let block = &contents[start_idx..end_idx];
        if block.lines().any(|l| l.trim() == export_line) {
            return Ok(());
        }
        format!("{before_end}{export_line}\n{after_end}")
    } else {
        let sep = if contents.is_empty() || contents.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        format!("{contents}{sep}{CARET_PATHS_START}\n{export_line}\n{CARET_PATHS_END}\n")
    };

    if let Some(parent) = zshrc.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(zshrc, updated)
        .with_context(|| format!("failed to write {}", zshrc.display()))
}

/// Remove a Caret-managed or matching `export PATH=...` entry from `~/.zshrc`.
pub fn remove_zshrc_path(target_raw_line: &str) -> Result<()> {
    remove_zshrc_path_in(&zshrc_path(), target_raw_line)
}

pub fn remove_zshrc_path_in(zshrc: &Path, target_raw_line: &str) -> Result<()> {
    let contents = fs::read_to_string(zshrc)
        .with_context(|| format!("failed to read {}", zshrc.display()))?;
    let mut out_lines: Vec<&str> = contents
        .lines()
        .filter(|line| line.trim() != target_raw_line.trim())
        .collect();

    // Clean up an empty managed block if no entries remain inside it.
    if let (Some(s), Some(e)) = (
        out_lines.iter().position(|l| l.trim() == CARET_PATHS_START),
        out_lines.iter().position(|l| l.trim() == CARET_PATHS_END),
    ) && e == s + 1
    {
        out_lines.drain(s..=e);
    }

    let mut updated = out_lines.join("\n");
    if !updated.is_empty() {
        updated.push('\n');
    }
    fs::write(zshrc, updated)
        .with_context(|| format!("failed to write {}", zshrc.display()))
}

/// Returns the path where Caret writes generated shell functions for reusable scripts.
pub fn caret_scripts_zsh_path() -> PathBuf {
    dirs::cache_dir()
        .or_else(dirs::data_local_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("caret")
        .join("zsh")
        .join("caret_scripts.zsh")
}

/// Validate a script name so it is a safe shell function identifier.
pub fn is_valid_script_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

const CARET_CMDS_START: &str = "# >>> caret managed commands >>>";
const CARET_CMDS_END: &str = "# <<< caret managed commands <<<";

/// Write all configured reusable scripts and SSH hosts as zsh functions directly inside
/// a managed block in `~/.zshrc` so they work in Caret AND native terminals.
pub fn sync_caret_scripts_zsh(scripts: &[CustomScript], ssh_hosts: &[SshEntry]) -> Result<PathBuf> {
    let path = zshrc_path();
    let existing = fs::read_to_string(&path).unwrap_or_default();

    // Build managed block body
    let mut block_lines = Vec::new();
    for s in scripts {
        if !is_valid_script_name(&s.name) || s.command.trim().is_empty() {
            continue;
        }
        if !s.description.trim().is_empty() {
            block_lines.push(format!("# {}", s.description.trim()));
        }
        block_lines.push(format!("{}() {{\n  {}\n}}", s.name, s.command.trim()));
    }
    for h in ssh_hosts {
        if !is_valid_script_name(&h.name) || h.host.trim().is_empty() {
            continue;
        }
        block_lines.push(format!(
            "# SSH -> {}\n{}() {{\n  {} \"$@\"\n}}",
            h.display_target(),
            h.name,
            h.ssh_command()
        ));
    }

    // Strip any previous managed commands block while keeping everything else untouched.
    let without_old = if let (Some(start_idx), Some(end_idx)) = (
        existing.find(CARET_CMDS_START),
        existing.find(CARET_CMDS_END),
    ) && end_idx >= start_idx
    {
        let end_after = end_idx + CARET_CMDS_END.len();
        let before = existing[..start_idx].trim_end_matches('\n');
        let after = existing[end_after..].trim_start_matches('\n');
        match (before.is_empty(), after.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!("{before}\n"),
            (true, false) => format!("{after}\n"),
            (false, false) => format!("{before}\n\n{after}\n"),
        }
    } else {
        existing
    };

    let updated = if block_lines.is_empty() {
        without_old
    } else {
        let sep = if without_old.is_empty() {
            ""
        } else if without_old.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        format!(
            "{without_old}{sep}{CARET_CMDS_START}\n{}\n{CARET_CMDS_END}\n",
            block_lines.join("\n\n")
        )
    };

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, updated)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_fts5_roundtrip() {
        let store = HistoryStore::open_in_memory().unwrap();
        store
            .record("git status --short", Some("/tmp"), Some(0), Some(12))
            .unwrap();
        store
            .record("cargo build --release", Some("/tmp"), Some(0), Some(4200))
            .unwrap();
        store
            .record("git commit -m 'init'", Some("/tmp"), Some(0), Some(80))
            .unwrap();

        let hits = store.search("git", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[0].command.starts_with("git commit"));
    }
}
