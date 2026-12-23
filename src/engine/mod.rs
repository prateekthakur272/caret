//! Headless terminal engine — strictly free of any `gpui` imports.

pub mod core;
pub mod git;
pub mod intel;
pub mod shell;
pub mod storage;
pub mod transport;

pub use git::GitStatus;
#[allow(unused_imports)]
pub use core::{
    CursorShape, CursorSnapshot, GridSnapshot, RenderCell, RenderColor, TerminalCore,
};
#[allow(unused_imports)]
pub use intel::{
    CommandHighlighter, CompletionRequest, FuzzyRanker, IntelEngine, Suggestion,
    SuggestionSource, SyntaxToken, TokenKind,
};
#[allow(unused_imports)]
pub use shell::{OscParser, PromptState, ShellEvent, read_git_branch};
#[allow(unused_imports)]
pub use storage::{
    CaretConfig, CursorStyleConfig, CustomScript, FontConfig, HistoryEntry, HistoryStore,
    IntelConfig, PRESET_THEMES, SshEntry, TerminalConfig, ThemeConfig, ThemePreset, WindowConfig,
    ZshrcPathEntry, add_zshrc_path, caret_scripts_zsh_path, config_path, history_db_path,
    is_valid_script_name, load_zshrc_paths, parse_hex_color, remove_zshrc_path,
    sync_caret_scripts_zsh, zshrc_path,
};
#[allow(unused_imports)]
pub use transport::{
    LocalPtyTransport, SpawnConfig, TerminalSize, Transport, TransportEvent,
    default_shell_program,
};
