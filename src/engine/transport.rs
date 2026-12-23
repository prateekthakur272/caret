//! Headless terminal transport abstraction.
//!
//! All PTY and future remote transports (SSH, WSL, containers) implement [`Transport`]
//! so the terminal engine and UI remain completely decoupled from the underlying I/O.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Terminal dimensions in character cells and optional pixel geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalSize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self {
            cols: 120,
            rows: 36,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl From<TerminalSize> for PtySize {
    fn from(s: TerminalSize) -> Self {
        Self {
            rows: s.rows.max(1),
            cols: s.cols.max(1),
            pixel_width: s.pixel_width,
            pixel_height: s.pixel_height,
        }
    }
}

/// Configuration for spawning a shell or command over a [`Transport`].
#[derive(Debug, Clone)]
pub struct SpawnConfig {
    pub program: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: HashMap<String, String>,
    pub size: TerminalSize,
}

impl Default for SpawnConfig {
    fn default() -> Self {
        Self {
            program: None,
            args: Vec::new(),
            cwd: None,
            env: HashMap::new(),
            size: TerminalSize::default(),
        }
    }
}

/// Events emitted by a transport reader thread.
#[derive(Debug, Clone)]
pub enum TransportEvent {
    /// Raw bytes received from the PTY or remote stream.
    Output(Vec<u8>),
    /// The underlying process or connection closed.
    Closed(Option<i32>),
    /// An unrecoverable I/O error occurred.
    Error(String),
}

/// Abstract bidirectional byte-stream transport for terminal sessions.
///
/// Implementations must be `Send` so sessions can manage transports across threads.
pub trait Transport: Send {
    /// Write raw bytes (keyboard input, paste data, terminal responses) to the transport.
    fn write_bytes(&mut self, data: &[u8]) -> Result<()>;

    /// Notify the remote end / PTY of a window resize.
    fn resize(&mut self, size: TerminalSize) -> Result<()>;

    /// Returns `true` if the transport is still active.
    fn is_alive(&self) -> bool;

    /// Cleanly shut down the transport and terminate the child process if applicable.
    fn shutdown(&mut self) -> Result<()>;
}

/// Local PTY transport backed by `portable-pty`.
///
/// Spawns dedicated OS threads for non-blocking reads and writes, pushing output
/// chunks onto a bounded `async_channel::Sender` for backpressure-friendly wakeup
/// coalescing on the UI side.
pub struct LocalPtyTransport {
    master: Box<dyn MasterPty + Send>,
    writer_tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    child: Box<dyn Child + Send + Sync>,
    alive: Arc<AtomicBool>,
    reader_thread: Option<JoinHandle<()>>,
    writer_thread: Option<JoinHandle<()>>,
}

impl LocalPtyTransport {
    /// Spawn a local PTY running the configured shell/command.
    ///
    /// Output bytes and lifecycle events are sent through `event_tx`.
    /// When `wakeup_tx` is provided, a coalesced `()` signal is sent via `try_send`
    /// so the UI wakes up at most once per batch without stalling the PTY reader.
    pub fn spawn(
        config: SpawnConfig,
        event_tx: async_channel::Sender<TransportEvent>,
        wakeup_tx: Option<async_channel::Sender<()>>,
    ) -> Result<Self> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(config.size.into())
            .context("failed to open local PTY")?;

        let mut cmd = build_shell_command(&config);
        for (k, v) in &config.env {
            cmd.env(k, v);
        }
        // Inherited when Caret is launched from a Caret shell; it would make the
        // new shell skip integration.
        cmd.env_remove("CARET_SHELL_INTEGRATION");
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "caret");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));

        if let Some(cwd) = &config.cwd
            && cwd.is_dir()
        {
            cmd.cwd(cwd);
        }

        // Auto-inject Caret's bundled zsh integration via a temporary ZDOTDIR wrapper
        // while preserving the user's real ~/.zshrc (PATH exports, etc.) untouched.
        if let Some((zdotdir, orig_zdotdir)) = prepare_zsh_integration(&config) {
            cmd.env("ZDOTDIR", zdotdir);
            if let Some(orig) = orig_zdotdir {
                cmd.env("CARET_ORIG_ZDOTDIR", orig);
            }
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell process in PTY")?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let mut writer = pair
            .master
            .take_writer()
            .context("failed to take PTY writer")?;

        let alive = Arc::new(AtomicBool::new(true));
        let reader_alive = Arc::clone(&alive);

        let reader_thread = thread::Builder::new()
            .name("caret-pty-reader".to_string())
            .spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => {
                            reader_alive.store(false, Ordering::Release);
                            let _ = event_tx.send_blocking(TransportEvent::Closed(None));
                            if let Some(wake) = &wakeup_tx {
                                let _ = wake.try_send(());
                            }
                            break;
                        }
                        Ok(n) => {
                            let chunk = buf[..n].to_vec();
                            if event_tx
                                .send_blocking(TransportEvent::Output(chunk))
                                .is_err()
                            {
                                break;
                            }
                            if let Some(wake) = &wakeup_tx {
                                let _ = wake.try_send(());
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            reader_alive.store(false, Ordering::Release);
                            let _ = event_tx.send_blocking(TransportEvent::Error(e.to_string()));
                            if let Some(wake) = &wakeup_tx {
                                let _ = wake.try_send(());
                            }
                            break;
                        }
                    }
                }
            })
            .context("failed to spawn PTY reader thread")?;

        let (writer_tx, writer_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(256);
        let writer_thread = thread::Builder::new()
            .name("caret-pty-writer".to_string())
            .spawn(move || {
                while let Ok(bytes) = writer_rx.recv() {
                    if writer.write_all(&bytes).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            })
            .context("failed to spawn PTY writer thread")?;

        Ok(Self {
            master: pair.master,
            writer_tx,
            child,
            alive,
            reader_thread: Some(reader_thread),
            writer_thread: Some(writer_thread),
        })
    }
}

impl Transport for LocalPtyTransport {
    fn write_bytes(&mut self, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        self.writer_tx
            .try_send(data.to_vec())
            .map_err(|e| anyhow::anyhow!("PTY write queue error: {e}"))
    }

    fn resize(&mut self, size: TerminalSize) -> Result<()> {
        self.master
            .resize(size.into())
            .context("failed to resize PTY")
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }

    fn shutdown(&mut self) -> Result<()> {
        self.alive.store(false, Ordering::Release);
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(handle) = self.writer_thread.take() {
            drop(handle);
        }
        if let Some(handle) = self.reader_thread.take() {
            drop(handle);
        }
        Ok(())
    }
}

impl Drop for LocalPtyTransport {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

/// Resolve the default login shell for the current platform.
pub fn default_shell_program() -> String {
    #[cfg(windows)]
    {
        if let Ok(pwsh) = std::env::var("CARET_SHELL") {
            return pwsh;
        }
        "pwsh.exe".to_string()
    }

    #[cfg(not(windows))]
    {
        if let Ok(shell) = std::env::var("SHELL")
            && !shell.is_empty()
        {
            return shell;
        }
        if std::path::Path::new("/bin/zsh").exists() {
            "/bin/zsh".to_string()
        } else {
            "/bin/sh".to_string()
        }
    }
}

fn build_shell_command(config: &SpawnConfig) -> CommandBuilder {
    let program = config
        .program
        .clone()
        .unwrap_or_else(default_shell_program);
    let mut cmd = CommandBuilder::new(&program);

    if config.args.is_empty() {
        #[cfg(not(windows))]
        {
            // Launch as a login shell so user profiles load cleanly.
            let lower = program.to_lowercase();
            if lower.ends_with("zsh") || lower.ends_with("bash") || lower.ends_with("fish") {
                cmd.arg("-l");
            }
        }
    } else {
        for arg in &config.args {
            cmd.arg(arg);
        }
    }

    cmd
}

/// Embedded zsh integration script so Caret stays self-contained regardless of CWD.
const EMBEDDED_CARET_ZSH: &str = include_str!("../../shells/caret.zsh");

fn prepare_zsh_integration(config: &SpawnConfig) -> Option<(PathBuf, Option<String>)> {
    #[cfg(windows)]
    {
        let _ = config;
        None
    }

    #[cfg(not(windows))]
    {
        let program = config
            .program
            .clone()
            .unwrap_or_else(default_shell_program);
        if !program.to_lowercase().ends_with("zsh") {
            return None;
        }

        let dir = dirs::cache_dir()
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("caret")
            .join("zsh");
        std::fs::create_dir_all(&dir).ok()?;

        let integration_path = dir.join("caret.zsh");
        std::fs::write(&integration_path, EMBEDDED_CARET_ZSH).ok()?;

        let zshrc_wrapper = r#"
__caret_real_zdotdir="${CARET_ORIG_ZDOTDIR:-$HOME}"
if [[ -f "${__caret_real_zdotdir}/.zshrc" ]]; then
  source "${__caret_real_zdotdir}/.zshrc"
fi
unset __caret_real_zdotdir
if [[ -f "${ZDOTDIR}/caret.zsh" ]]; then
  source "${ZDOTDIR}/caret.zsh"
fi
if [[ -f "${ZDOTDIR}/caret_scripts.zsh" ]]; then
  source "${ZDOTDIR}/caret_scripts.zsh"
fi
# Restore original ZDOTDIR for any nested subshells
if [[ -n "${CARET_ORIG_ZDOTDIR:-}" ]]; then
  export ZDOTDIR="${CARET_ORIG_ZDOTDIR}"
  unset CARET_ORIG_ZDOTDIR
else
  unset ZDOTDIR
fi
"#;
        std::fs::write(dir.join(".zshrc"), zshrc_wrapper).ok()?;

        let zprofile_wrapper = r#"
__caret_real_zdotdir="${CARET_ORIG_ZDOTDIR:-$HOME}"
if [[ -f "${__caret_real_zdotdir}/.zprofile" ]]; then
  source "${__caret_real_zdotdir}/.zprofile"
fi
unset __caret_real_zdotdir
"#;
        std::fs::write(dir.join(".zprofile"), zprofile_wrapper).ok()?;

        let orig = std::env::var("ZDOTDIR").ok().filter(|s| !s.is_empty());
        Some((dir, orig))
    }
}
