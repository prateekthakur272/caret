//! Asynchronous command intelligence: fuzzy ranking (`nucleo`),
//! command syntax tokenization (`tree-sitter` + `tree-sitter-bash`),
//! cached `$PATH` executable discovery, and background completion providers (`tokio`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use nucleo::pattern::{CaseMatching, Normalization, Pattern};
use nucleo::{Config as NucleoConfig, Matcher, Utf32Str};
use tree_sitter::{Node, Parser};

use crate::engine::storage::HistoryStore;

/// Syntax classification for a slice of a command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Command,
    Flag,
    StringLiteral,
    Operator,
    Variable,
    Comment,
    Redirect,
    Argument,
}

/// A highlighted byte span within a command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxToken {
    pub start: usize,
    pub end: usize,
    pub kind: TokenKind,
}

/// Tree-sitter backed command syntax tokenizer for interactive prompts & overlays.
pub struct CommandHighlighter {
    parser: Parser,
}

impl CommandHighlighter {
    pub fn new() -> Self {
        let mut parser = Parser::new();
        let language = tree_sitter_bash::LANGUAGE.into();
        let _ = parser.set_language(&language);
        Self { parser }
    }

    /// Tokenize a shell command line into non-overlapping highlighted spans.
    pub fn tokenize(&mut self, input: &str) -> Vec<SyntaxToken> {
        let Some(tree) = self.parser.parse(input, None) else {
            return Vec::new();
        };
        let mut tokens = Vec::new();
        collect_tokens(tree.root_node(), input.as_bytes(), &mut tokens);
        tokens.sort_by_key(|t| (t.start, t.end));
        tokens
    }
}

impl Default for CommandHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

fn collect_tokens(node: Node<'_>, source: &[u8], out: &mut Vec<SyntaxToken>) {
    let kind = node.kind();
    let range = node.byte_range();
    if range.is_empty() {
        return;
    }

    match kind {
        "command_name" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::Command,
            });
            return;
        }
        "string" | "raw_string" | "ansi_c_string" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::StringLiteral,
            });
            return;
        }
        "comment" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::Comment,
            });
            return;
        }
        "simple_expansion" | "expansion" | "variable_name" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::Variable,
            });
            return;
        }
        "file_redirect" | "heredoc_redirect" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::Redirect,
            });
            return;
        }
        "|" | "&&" | "||" | ";" | "&" => {
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: TokenKind::Operator,
            });
            return;
        }
        "word" | "number" => {
            let text = std::str::from_utf8(&source[range.clone()]).unwrap_or("");
            let tok_kind = if text.starts_with('-') && text.len() > 1 {
                TokenKind::Flag
            } else {
                TokenKind::Argument
            };
            out.push(SyntaxToken {
                start: range.start,
                end: range.end,
                kind: tok_kind,
            });
            return;
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_tokens(child, source, out);
    }
}

/// Origin of a completion suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionSource {
    History,
    Filesystem,
    Command,
    Script,
    Ssh,
    Builtin,
}

/// A ranked completion item shown in the autocomplete popover or as ghost text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub text: String,
    pub detail: String,
    pub source: SuggestionSource,
    pub score: u32,
}

/// Request sent to background intelligence workers.
#[derive(Debug, Clone)]
pub struct CompletionRequest {
    pub input: String,
    pub cwd: Option<PathBuf>,
    pub max_results: usize,
    pub scripts: Vec<(String, String)>,
    pub ssh_hosts: Vec<(String, String)>,
}

/// High-performance fuzzy ranker powered by `nucleo`.
pub struct FuzzyRanker {
    matcher: Matcher,
}

impl FuzzyRanker {
    pub fn new() -> Self {
        Self {
            matcher: Matcher::new(NucleoConfig::DEFAULT),
        }
    }

    /// Rank candidate suggestions against `query` in descending score order.
    pub fn rank(&mut self, query: &str, candidates: Vec<Suggestion>, limit: usize) -> Vec<Suggestion> {
        let q = query.trim();
        if q.is_empty() {
            return candidates.into_iter().take(limit).collect();
        }

        let pattern = Pattern::parse(q, CaseMatching::Ignore, Normalization::Smart);
        let mut buf = Vec::new();
        let mut seen = HashSet::new();
        let mut scored: Vec<Suggestion> = candidates
            .into_iter()
            .filter(|item| item.text != q && seen.insert(item.text.clone()))
            .filter_map(|mut item| {
                let haystack = Utf32Str::new(&item.text, &mut buf);
                let mut score = pattern.score(haystack, &mut self.matcher)?;
                // Favor exact prefix matches and local history for snappy shell UX.
                if item.text.starts_with(q) {
                    score = score.saturating_add(50);
                }
                if item.source == SuggestionSource::Script
                    || item.source == SuggestionSource::Ssh
                {
                    score = score.saturating_add(60);
                }
                if item.source == SuggestionSource::History {
                    score = score.saturating_add(20);
                }
                item.score = score;
                Some(item)
            })
            .collect();

        scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.text.len().cmp(&b.text.len())));
        scored.truncate(limit);
        scored
    }
}

impl Default for FuzzyRanker {
    fn default() -> Self {
        Self::new()
    }
}

/// Lazily indexed list of executable binaries found on `$PATH`.
fn path_executables() -> &'static [String] {
    static CACHE: OnceLock<Vec<String>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let mut set = HashSet::new();
        let Some(path_var) = std::env::var_os("PATH") else {
            return Vec::new();
        };
        for dir in std::env::split_paths(&path_var) {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let Ok(meta) = entry.metadata() else {
                        continue;
                    };
                    if meta.permissions().mode() & 0o111 == 0 {
                        continue;
                    }
                }
                if let Some(name) = entry.file_name().to_str()
                    && !name.starts_with('.')
                    && name.len() <= 40
                {
                    set.insert(name.to_string());
                }
            }
        }
        let mut list: Vec<String> = set.into_iter().collect();
        list.sort();
        list
    })
}

/// Background intelligence coordinator running providers on a dedicated `tokio` runtime.
pub struct IntelEngine {
    runtime: tokio::runtime::Runtime,
    history: Arc<Mutex<HistoryStore>>,
}

impl IntelEngine {
    pub fn new(history: Arc<Mutex<HistoryStore>>) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("caret-intel")
            .enable_time()
            .build()?;

        // Warm up the $PATH index asynchronously in the background.
        runtime.spawn_blocking(|| {
            let _ = path_executables();
        });

        Ok(Self { runtime, history })
    }

    /// Record a finished command into the local SQLite FTS5 history store asynchronously.
    pub fn record_command(
        &self,
        command: String,
        cwd: Option<PathBuf>,
        exit_code: Option<i32>,
        duration_ms: Option<i64>,
    ) {
        let history = Arc::clone(&self.history);
        self.runtime.spawn(async move {
            let cwd_str = cwd.as_deref().and_then(|p| p.to_str()).map(ToOwned::to_owned);
            if let Ok(store) = history.lock() {
                let _ = store.record(&command, cwd_str.as_deref(), exit_code, duration_ms);
            }
        });
    }

    /// Query history + filesystem + `$PATH` binaries + dev subcommands asynchronously.
    pub fn request_completions(
        &self,
        req: CompletionRequest,
        reply_tx: async_channel::Sender<(String, Vec<Suggestion>)>,
    ) {
        let history = Arc::clone(&self.history);
        self.runtime.spawn(async move {
            let suggestions = compute_completions(&history, &req);
            let _ = reply_tx.send((req.input, suggestions)).await;
        });
    }
}

fn compute_completions(history: &Arc<Mutex<HistoryStore>>, req: &CompletionRequest) -> Vec<Suggestion> {
    let raw_query = req.input.as_str();
    let query = raw_query.trim_start();
    if query.is_empty() {
        return Vec::new();
    }

    let mut candidates = Vec::new();

    // 0. User-defined reusable scripts (highest priority)
    let q_lower_all = query.to_lowercase();
    for (name, desc) in &req.scripts {
        if name.to_lowercase().contains(&q_lower_all) {
            candidates.push(Suggestion {
                text: name.clone(),
                detail: if desc.trim().is_empty() {
                    "script".to_string()
                } else {
                    format!("script · {}", desc.trim())
                },
                source: SuggestionSource::Script,
                score: 0,
            });
        }
    }

    // 0b. User-defined saved SSH hosts (distinct SSH badge)
    for (name, target) in &req.ssh_hosts {
        if name.to_lowercase().contains(&q_lower_all)
            || target.to_lowercase().contains(&q_lower_all)
        {
            candidates.push(Suggestion {
                text: name.clone(),
                detail: format!("ssh · {}", target.trim()),
                source: SuggestionSource::Ssh,
                score: 0,
            });
        }
    }

    // 1. Local SQLite FTS5 history
    if let Ok(store) = history.lock()
        && let Ok(entries) = store.search(query.trim(), 48)
    {
        for entry in entries {
            let detail = entry
                .exit_code
                .map(|c| format!("history · exit {c}"))
                .unwrap_or_else(|| "history".to_string());
            candidates.push(Suggestion {
                text: entry.command,
                detail,
                source: SuggestionSource::History,
                score: 0,
            });
        }
    }

    // 2. Filesystem path completion (for paths containing '/' or '.', or after 'cd ')
    let is_cd = query.starts_with("cd ");
    let trailing_space = raw_query.ends_with(' ');
    let last_tok = if trailing_space {
        ""
    } else {
        query.split_whitespace().last().unwrap_or("")
    };
    let should_complete_path = is_cd
        || last_tok.contains('/')
        || last_tok.starts_with('.')
        || query.starts_with("cat ")
        || query.starts_with("open ")
        || query.starts_with("ls ")
        || query.starts_with("vim ")
        || query.starts_with("nvim ");

    if should_complete_path {
        let prefix_len = query.len().saturating_sub(last_tok.len());
        let base_cmd = &query[..prefix_len];
        let cwd = req.cwd.as_deref().unwrap_or_else(|| std::path::Path::new("."));
        let (dir_part, name_prefix) = match last_tok.rfind('/') {
            Some(idx) => (&last_tok[..=idx], &last_tok[idx + 1..]),
            None => ("", last_tok),
        };
        let search_dir = if dir_part.is_empty() {
            cwd.to_path_buf()
        } else if dir_part.starts_with('/') {
            PathBuf::from(dir_part)
        } else {
            cwd.join(dir_part)
        };

        if let Ok(entries) = std::fs::read_dir(&search_dir) {
            for entry in entries.flatten().take(96) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name_prefix.is_empty() && !name.to_lowercase().starts_with(&name_prefix.to_lowercase()) {
                    continue;
                }
                let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                if is_cd && !is_dir {
                    continue;
                }
                let suffix = if is_dir { "/" } else { "" };
                candidates.push(Suggestion {
                    text: format!("{base_cmd}{dir_part}{name}{suffix}"),
                    detail: if is_dir { "directory" } else { "file" }.to_string(),
                    source: SuggestionSource::Filesystem,
                    score: 0,
                });
            }
        }
    }

    // 3. Cached $PATH executables when completing the first token
    if !query.contains(' ') {
        let q_lower = query.to_lowercase();
        for exe in path_executables() {
            if exe.to_lowercase().starts_with(&q_lower) {
                candidates.push(Suggestion {
                    text: exe.clone(),
                    detail: "command".to_string(),
                    source: SuggestionSource::Command,
                    score: 0,
                });
            }
        }
    }

    // 4. Common dev subcommands
    const BUILTINS: &[(&str, &str)] = &[
        ("cargo build", "build Rust crate"),
        ("cargo build --release", "optimized release build"),
        ("cargo check", "typecheck Rust crate"),
        ("cargo test", "run unit & integration tests"),
        ("cargo run", "build and execute binary"),
        ("cargo clippy", "run Rust linter"),
        ("cargo fmt", "format Rust code"),
        ("git status", "show working tree status"),
        ("git diff", "show unstaged changes"),
        ("git add .", "stage all changes"),
        ("git commit -m \"\"", "commit staged changes"),
        ("git push", "push commits to remote"),
        ("git pull", "fetch and integrate remote changes"),
        ("git log --oneline -n 20", "compact commit history"),
        ("git branch -a", "list all branches"),
        ("git checkout -b ", "create and switch branch"),
        ("ls -la", "list all directory entries"),
        ("mkdir -p ", "create nested directories"),
        ("clear", "clear terminal screen"),
    ];
    for &(cmd, desc) in BUILTINS {
        if cmd.contains(query) || query.split_whitespace().next().is_some_and(|w| cmd.starts_with(w)) {
            candidates.push(Suggestion {
                text: cmd.to_string(),
                detail: desc.to_string(),
                source: SuggestionSource::Builtin,
                score: 0,
            });
        }
    }

    let mut ranker = FuzzyRanker::new();
    ranker.rank(query, candidates, req.max_results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_bash_command() {
        let mut h = CommandHighlighter::new();
        let toks = h.tokenize("git commit -m \"hello\" | cat");
        assert!(toks.iter().any(|t| t.kind == TokenKind::Command));
        assert!(toks.iter().any(|t| t.kind == TokenKind::Flag));
        assert!(toks.iter().any(|t| t.kind == TokenKind::StringLiteral));
        assert!(toks.iter().any(|t| t.kind == TokenKind::Operator));
    }

    #[test]
    fn fuzzy_ranker_orders_matches() {
        let mut ranker = FuzzyRanker::new();
        let items = vec![
            Suggestion {
                text: "echo cargo".into(),
                detail: "".into(),
                source: SuggestionSource::Builtin,
                score: 0,
            },
            Suggestion {
                text: "cargo test".into(),
                detail: "".into(),
                source: SuggestionSource::Builtin,
                score: 0,
            },
        ];
        let ranked = ranker.rank("cargo", items, 5);
        assert_eq!(ranked[0].text, "cargo test");
    }
}
