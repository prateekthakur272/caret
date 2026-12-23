//! OSC 7 (current working directory) and OSC 133 (prompt/command lifecycle) parser.
//!
//! Operates as a lightweight, zero-allocation-in-steady-state streaming scanner over
//! raw PTY output bytes before/alongside `alacritty_terminal`.

use std::path::PathBuf;

/// Current shell prompt/command lifecycle state from OSC 133 sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PromptState {
    #[default]
    Unknown,
    /// Prompt rendering started (`OSC 133 ; A`).
    PromptStart,
    /// User input area started (`OSC 133 ; B`).
    CommandInput,
    /// Command execution started (`OSC 133 ; C`).
    CommandRunning,
    /// Command finished (`OSC 133 ; D [; exit_code]`).
    CommandFinished(Option<i32>),
}

/// High-level semantic events extracted from OSC 7 / OSC 133 / OSC 0/2 sequences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    /// Current working directory updated via `OSC 7 ; file://host/path`.
    CwdChanged(PathBuf),
    /// Window/tab title updated via `OSC 0` or `OSC 2`.
    TitleChanged(String),
    /// Shell prompt/command lifecycle transition via `OSC 133`.
    PromptTransition(PromptState),
    /// Command finished with an optional exit code (`OSC 133 ; D ; code`).
    CommandFinished { exit_code: Option<i32> },
}

/// Streaming state machine that extracts OSC 7, OSC 133, and OSC 0/2 events.
#[derive(Debug, Default)]
pub struct OscParser {
    state: ScanState,
    buf: Vec<u8>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ScanState {
    #[default]
    Ground,
    Esc,
    Osc,
    OscEsc,
}

const MAX_OSC_LEN: usize = 4096;

impl OscParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of raw PTY bytes and return any decoded [`ShellEvent`]s.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<ShellEvent> {
        let mut events = Vec::new();
        for &b in bytes {
            match self.state {
                ScanState::Ground => {
                    if b == 0x1b {
                        self.state = ScanState::Esc;
                    }
                }
                ScanState::Esc => {
                    if b == b']' {
                        self.buf.clear();
                        self.state = ScanState::Osc;
                    } else if b == 0x1b {
                        self.state = ScanState::Esc;
                    } else {
                        self.state = ScanState::Ground;
                    }
                }
                ScanState::Osc => match b {
                    0x07 => {
                        // BEL terminator
                        if let Some(ev) = self.dispatch_osc() {
                            events.push(ev);
                        }
                        self.buf.clear();
                        self.state = ScanState::Ground;
                    }
                    0x1b => {
                        self.state = ScanState::OscEsc;
                    }
                    _ => {
                        if self.buf.len() < MAX_OSC_LEN {
                            self.buf.push(b);
                        } else {
                            // Guard against runaway/unterminated OSC sequences.
                            self.buf.clear();
                            self.state = ScanState::Ground;
                        }
                    }
                },
                ScanState::OscEsc => {
                    if b == b'\\' {
                        // ST (ESC \) terminator
                        if let Some(ev) = self.dispatch_osc() {
                            events.push(ev);
                        }
                        self.buf.clear();
                        self.state = ScanState::Ground;
                    } else {
                        // Not ST; discard current OSC and resume from ESC target.
                        self.buf.clear();
                        if b == b']' {
                            self.state = ScanState::Osc;
                        } else if b == 0x1b {
                            self.state = ScanState::Esc;
                        } else {
                            self.state = ScanState::Ground;
                        }
                    }
                }
            }
        }
        events
    }

    fn dispatch_osc(&self) -> Option<ShellEvent> {
        let s = std::str::from_utf8(&self.buf).ok()?;
        let (code, payload) = s.split_once(';')?;
        match code {
            "0" | "2" => {
                let title = payload.trim();
                if title.is_empty() {
                    None
                } else {
                    Some(ShellEvent::TitleChanged(title.to_string()))
                }
            }
            "7" => parse_osc7_cwd(payload).map(ShellEvent::CwdChanged),
            "133" => parse_osc133(payload),
            _ => None,
        }
    }
}

/// Parse `file://hostname/encoded/path` from OSC 7.
pub fn parse_osc7_cwd(payload: &str) -> Option<PathBuf> {
    let rest = payload.strip_prefix("file://")?;
    // Skip hostname up to the first '/'
    let path_start = rest.find('/')?;
    let raw_path = &rest[path_start..];
    let decoded = percent_decode(raw_path);
    if decoded.is_empty() {
        return None;
    }
    Some(PathBuf::from(decoded))
}

/// Parse OSC 133 FinalTerm shell integration markers.
fn parse_osc133(payload: &str) -> Option<ShellEvent> {
    let mut parts = payload.split(';');
    let marker = parts.next()?.trim();
    match marker {
        "A" => Some(ShellEvent::PromptTransition(PromptState::PromptStart)),
        "B" => Some(ShellEvent::PromptTransition(PromptState::CommandInput)),
        "C" => Some(ShellEvent::PromptTransition(PromptState::CommandRunning)),
        "D" => {
            let exit_code = parts.next().and_then(|s| s.trim().parse::<i32>().ok());
            Some(ShellEvent::CommandFinished { exit_code })
        }
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Fast, allocation-light git branch reader that walks parent directories for `.git/HEAD`.
///
/// Returns `Some("main")` for attached branches, `Some("abc1234")` for detached HEAD,
/// or `None` when `cwd` is not inside a git repository.
pub fn read_git_branch(cwd: &std::path::Path) -> Option<String> {
    let mut dir = cwd;
    loop {
        let dot_git = dir.join(".git");
        let head_path = if dot_git.is_dir() {
            dot_git.join("HEAD")
        } else if dot_git.is_file() {
            // Support git worktrees / submodules where `.git` is a file containing `gitdir: ...`
            let content = std::fs::read_to_string(&dot_git).ok()?;
            let gitdir = content.trim().strip_prefix("gitdir:")?.trim();
            let resolved = if std::path::Path::new(gitdir).is_absolute() {
                PathBuf::from(gitdir)
            } else {
                dir.join(gitdir)
            };
            resolved.join("HEAD")
        } else {
            dir = dir.parent()?;
            continue;
        };

        let head = std::fs::read_to_string(head_path).ok()?;
        let trimmed = head.trim();
        if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
            return Some(branch.to_string());
        }
        if let Some(rest) = trimmed.strip_prefix("ref: ") {
            return rest.rsplit('/').next().map(ToOwned::to_owned);
        }
        if trimmed.len() >= 7 {
            return Some(trimmed[..7].to_string());
        }
        return None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osc7_bel_and_st() {
        let mut p = OscParser::new();
        let evs = p.feed(b"prefix\x1b]7;file://host/Users/dev/my%20app\x07mid\x1b]7;file://host/tmp\x1b\\");
        assert_eq!(
            evs,
            vec![
                ShellEvent::CwdChanged(PathBuf::from("/Users/dev/my app")),
                ShellEvent::CwdChanged(PathBuf::from("/tmp")),
            ]
        );
    }

    #[test]
    fn parses_osc133_lifecycle() {
        let mut p = OscParser::new();
        let evs = p.feed(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;0\x07");
        assert_eq!(
            evs,
            vec![
                ShellEvent::PromptTransition(PromptState::PromptStart),
                ShellEvent::PromptTransition(PromptState::CommandInput),
                ShellEvent::PromptTransition(PromptState::CommandRunning),
                ShellEvent::CommandFinished { exit_code: Some(0) },
            ]
        );
    }
}
