//! Regenerates the images in `docs/screenshots/`.
//!
//! The real workspace is rendered offscreen against a throwaway home directory,
//! so nothing from the machine's own config or history can appear in an image.
//! No screen-recording permission is needed.
//!
//! ```bash
//! cargo test capture_docs_screenshots -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    AnyWindowHandle, AppContext, HeadlessAppContext, Keystroke, Modifiers, WindowHandle, px, size,
};

use super::{CaretWorkspace, SplitAxis};
use crate::engine::{
    CaretConfig, CustomScript, HistoryStore, IntelEngine, PRESET_THEMES, SshEntry,
    sync_caret_scripts_zsh,
};
use crate::ui::settings::SettingsTab;

const WIDTH: f32 = 1280.0;
const HEIGHT: f32 = 800.0;

/// Both tests change `HOME`, so they take turns.
static HOME_LOCK: Mutex<()> = Mutex::new(());

/// A home directory holding a small git project and a `.zshrc`.
fn demo_home() -> PathBuf {
    // The last component shows up as a tab title.
    let home = std::env::temp_dir().join("caret-docs/demo");
    let _ = std::fs::remove_dir_all(&home);
    let project = home.join("projects/petstore");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(
        home.join(".zshrc"),
        "export PATH=\"/opt/homebrew/bin:$PATH\"\nexport PATH=\"$HOME/.cargo/bin:$PATH\"\n",
    )
    .unwrap();

    // A pager would swallow every command typed after it.
    std::fs::write(home.join(".gitconfig"), "[core]\n\tpager = cat\n").unwrap();

    let write = |name: &str, text: &str| std::fs::write(project.join(name), text).unwrap();
    write("README.md", "# Pet Store\n\nA demo API.\n");
    write("Cargo.toml", "[package]\nname = \"petstore\"\n");
    write("src/main.rs", "fn main() {\n    println!(\"woof\");\n}\n");
    write("src/routes.rs", "// routes\n");
    git(&project, &["init", "-q", "-b", "main"]);
    git(&project, &["add", "."]);
    git(&project, &["commit", "-qm", "Add the pet routes"]);
    write("Dockerfile", "FROM rust\n");
    git(&project, &["add", "Dockerfile"]);
    git(&project, &["commit", "-qm", "Add a Dockerfile"]);
    // Leave the tree dirty so the pane header has something to show.
    write("src/main.rs", "fn main() {\n    println!(\"meow\");\n}\n");
    write("notes.txt", "todo\n");

    home.canonicalize().unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Demo", "-c", "user.email=demo@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .expect("git is required")
        .success();
    assert!(ok, "git {args:?} failed");
}

fn demo_config(theme: &str) -> CaretConfig {
    let mut config = CaretConfig::default();
    config.theme = PRESET_THEMES
        .iter()
        .find(|preset| preset.name == theme)
        .expect("unknown theme")
        .to_theme_config();
    config.window.width = WIDTH;
    config.window.height = HEIGHT;
    let script = |name: &str, command: &str, description: &str| CustomScript {
        name: name.into(),
        command: command.into(),
        description: description.into(),
    };
    config.scripts = vec![
        script("devup", "docker compose up -d\ncargo run", "Start the stack"),
        script("check", "cargo fmt --check && cargo test", "Before pushing"),
    ];
    let host = |name: &str, host: &str, port: u16| SshEntry {
        name: name.into(),
        host: host.into(),
        user: "deploy".into(),
        port,
        identity_file: String::new(),
    };
    config.ssh_hosts = vec![
        host("staging", "staging.example.com", 22),
        host("build-box", "10.0.0.12", 2222),
    ];
    config
}

struct Studio {
    cx: HeadlessAppContext,
    window: WindowHandle<CaretWorkspace>,
    out: PathBuf,
}

impl Studio {
    /// Let shells print, background work finish and the window repaint.
    fn settle(&mut self) {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(80));
            self.cx.run_until_parked();
        }
    }

    fn handle(&self) -> AnyWindowHandle {
        self.window.into()
    }

    fn with(
        &mut self,
        f: impl FnOnce(&mut CaretWorkspace, &mut gpui::Window, &mut gpui::Context<CaretWorkspace>),
    ) {
        let window = self.window;
        self.cx
            .update(|cx| {
                window.update(cx, |ws, window, cx| {
                    f(ws, window, cx);
                    cx.notify();
                })
            })
            .unwrap();
        self.settle();
    }

    fn run(&mut self, command: &str) {
        let line = format!("{command}\r");
        self.with(|ws, _, cx| {
            if let Some(session) = ws.active_session() {
                session.update(cx, |s, _| s.send_bytes(line.as_bytes()));
            }
        });
    }

    fn type_text(&mut self, text: &str) {
        let handle = self.handle();
        for ch in text.chars() {
            let key = if ch == ' ' { "space".into() } else { ch.to_string() };
            let keystroke = Keystroke {
                modifiers: Modifiers::default(),
                key,
                key_char: Some(ch.to_string()),
                ..Default::default()
            };
            self.cx
                .update_window(handle, |_, window, cx| {
                    window.dispatch_keystroke(keystroke, cx);
                })
                .unwrap();
            self.cx.run_until_parked();
        }
        self.settle();
    }

    /// A trackpad movement over `(x, y)`; negative `dy` scrolls down.
    fn wheel(&mut self, x: f32, y: f32, dy: f32) {
        let handle = self.handle();
        self.cx
            .update_window(handle, |_, window, cx| {
                window.draw(cx).clear(cx);
                let position = gpui::point(px(x), px(y));
                window.dispatch_event(
                    gpui::PlatformInput::MouseMove(gpui::MouseMoveEvent {
                        position,
                        ..Default::default()
                    }),
                    cx,
                );
                window.dispatch_event(
                    gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                        position,
                        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(dy))),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .unwrap();
        self.settle();
    }

    fn terminal_text(&mut self) -> String {
        let window = self.window;
        self.cx
            .update(|cx| {
                window.update(cx, |ws, _, cx| {
                    let session = ws.active_session().unwrap();
                    session.update(cx, |s, _| s.preview_lines(usize::MAX).join("\n"))
                })
            })
            .unwrap()
    }

    fn shot(&mut self, name: &str) {
        let handle = self.handle();
        self.cx
            .update_window(handle, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
        let image = self.cx.capture_screenshot(handle).expect("render failed");
        image.save(self.out.join(format!("{name}.png"))).unwrap();
        println!("wrote {name}.png");
    }
}

/// Every area that can overflow has to move under the wheel.
#[test]
#[ignore = "needs macOS text shaping; changes HOME, so run it on its own"]
fn scrolling_reaches_every_list() {
    let _turn = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = demo_home();
    // SAFETY: run on its own, before any other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("XDG_CONFIG_HOME");
        std::env::remove_var("ZDOTDIR");
    }
    let mut config = demo_config("Tokyo Night");
    let script = config.scripts[0].clone();
    for n in 0..30 {
        let mut extra = script.clone();
        extra.name = format!("job{n}");
        config.scripts.push(extra);
    }
    let history = HistoryStore::open_default().unwrap();
    for n in 0..30 {
        history.record(&format!("echo {n}"), None, Some(0), None).unwrap();
    }
    let intel = Arc::new(IntelEngine::new(Arc::new(Mutex::new(history))).unwrap());
    let text_system = Arc::new(gpui_platform_apple::AppleTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::ui::icons::Assets),
        || Ok(None),
    );
    cx.allow_parking();
    let window = cx
        .open_window(size(px(900.0), px(520.0)), |window, cx| {
            cx.new(|cx| CaretWorkspace::new(config, intel, window, cx))
        })
        .unwrap();
    let mut studio = Studio { cx, window, out: PathBuf::new() };
    studio.settle();

    // Scrollback, then a pager, which has to be driven with arrow keys.
    studio.run("seq 1 200");
    let bottom = studio.terminal_text();
    assert!(bottom.contains("\n200\n"), "output stopped early: {bottom}");
    studio.wheel(450.0, 250.0, 120.0);
    assert_ne!(studio.terminal_text(), bottom, "scrollback did not move");
    studio.wheel(450.0, 250.0, -4000.0);
    studio.run("clear && seq 1 500 | less");
    let before = studio.terminal_text();
    studio.wheel(450.0, 250.0, -180.0);
    assert_ne!(studio.terminal_text(), before, "less did not scroll");
    studio.run("q");

    let offset = |studio: &mut Studio, pick: fn(&CaretWorkspace) -> gpui::ScrollHandle| {
        let window = studio.window;
        let handle = studio
            .cx
            .update(|cx| window.read_with(cx, |ws, _| pick(ws)))
            .unwrap();
        f32::from(handle.offset().y)
    };

    studio.wheel(100.0, 250.0, -200.0);
    assert!(offset(&mut studio, |ws| ws.sidebar_scroll.clone()) < 0.0, "sidebar");

    studio.with(|ws, _, _| ws.history_open = true);
    studio.with(|ws, _, _| ws.refresh_history());
    studio.wheel(750.0, 300.0, -200.0);
    assert!(offset(&mut studio, |ws| ws.history_scroll.clone()) < 0.0, "history");

    studio.with(|ws, _, _| {
        ws.history_open = false;
        ws.palette_open = true;
    });
    studio.wheel(450.0, 300.0, -200.0);
    assert!(offset(&mut studio, |ws| ws.palette_scroll.clone()) < 0.0, "palette");

    studio.with(|ws, window, cx| {
        ws.palette_open = false;
        for _ in 0..7 {
            ws.new_tab(window, cx);
        }
        ws.tabs_grid_open = true;
    });
    studio.wheel(450.0, 300.0, -200.0);
    assert!(offset(&mut studio, |ws| ws.grid_scroll.clone()) < 0.0, "tabs grid");
    studio.with(|ws, _, _| ws.tabs_grid_open = false);

    for tab in [SettingsTab::Scripts, SettingsTab::Appearance] {
        studio.with(|ws, _, cx| ws.open_settings(tab, cx));
        studio.wheel(600.0, 420.0, -200.0);
        assert!(
            offset(&mut studio, |ws| ws.settings.content_scroll.clone()) < 0.0,
            "settings"
        );
    }
}

#[test]
#[ignore = "writes docs/screenshots; needs a Metal GPU"]
fn capture_docs_screenshots() {
    let _turn = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = demo_home();
    // SAFETY: this test is run on its own, before any other thread reads the
    // environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::remove_var("XDG_CONFIG_HOME");
        std::env::remove_var("ZDOTDIR");
    }
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/screenshots");
    std::fs::create_dir_all(&out).unwrap();

    let config = demo_config("Tokyo Night");
    config.save().unwrap();
    sync_caret_scripts_zsh(&config.scripts, &config.ssh_hosts).unwrap();

    let history = HistoryStore::open_default().unwrap();
    let project = home.join("projects/petstore");
    for (command, code) in [
        ("cargo build --release", 0),
        ("cargo test routes", 101),
        ("docker compose up -d", 0),
        ("git push origin main", 0),
        ("git checkout -b feature/search", 0),
        ("git commit --amend --no-edit", 0),
        ("ssh deploy@staging.example.com", 0),
    ] {
        history
            .record(command, project.to_str(), Some(code), Some(1200))
            .unwrap();
    }
    let intel = Arc::new(IntelEngine::new(Arc::new(Mutex::new(history))).unwrap());

    // Built directly: creating a whole platform is only allowed on the main
    // thread, and tests do not run there.
    let text_system = Arc::new(gpui_platform_apple::AppleTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::ui::icons::Assets),
        gpui_platform::current_headless_renderer,
    );
    cx.allow_parking();
    let window = cx
        .open_window(size(px(WIDTH), px(HEIGHT)), |window, cx| {
            cx.new(|cx| CaretWorkspace::new(config.clone(), intel, window, cx))
        })
        .unwrap();
    let mut studio = Studio { cx, window, out };
    studio.settle();

    studio.run("cd ~/projects/petstore && clear");
    studio.run("git log --oneline");
    studio.run("git status --short");
    studio.run("cat missing.txt");
    studio.run("ls src");
    studio.shot("main-window");

    studio.type_text("git c");
    studio.shot("autocomplete");
    studio.with(|ws, _, cx| {
        if let Some(session) = ws.active_session() {
            session.update(cx, |s, cx| {
                s.dismiss_popover(cx);
                s.send_bytes(b"\x15");
            });
        }
    });

    studio.with(|ws, _, _| ws.history_open = true);
    studio.with(|ws, _, _| ws.refresh_history());
    studio.shot("history");
    studio.with(|ws, _, _| {
        ws.history_open = false;
        ws.palette_open = true;
    });
    studio.shot("command-palette");
    studio.with(|ws, _, _| ws.palette_open = false);

    studio.with(|ws, window, cx| ws.split_active(SplitAxis::Horizontal, window, cx));
    studio.run("cd ~/projects/petstore && clear");
    studio.run("cat src/main.rs");
    studio.with(|ws, window, cx| ws.split_active(SplitAxis::Vertical, window, cx));
    studio.run("cd ~/projects/petstore && clear");
    studio.run("git diff --stat");
    studio.shot("split-panes");

    studio.with(|ws, window, cx| ws.new_tab(window, cx));
    studio.run("echo 'deploy log' && date +%Y");
    studio.with(|ws, window, cx| ws.new_tab(window, cx));
    studio.run("cd ~/projects/petstore && clear && ls");
    studio.with(|ws, _, _| ws.tabs_grid_open = true);
    studio.shot("tabs-grid");
    studio.with(|ws, _, _| ws.tabs_grid_open = false);

    for (tab, name) in [
        (SettingsTab::Paths, "settings-paths"),
        (SettingsTab::Scripts, "settings-scripts"),
        (SettingsTab::Ssh, "settings-ssh"),
        (SettingsTab::Appearance, "settings-appearance"),
        (SettingsTab::Developer, "settings-developer"),
        (SettingsTab::Report, "settings-report"),
    ] {
        studio.with(|ws, _, cx| ws.open_settings(tab, cx));
        studio.shot(name);
    }

    studio.with(|ws, window, cx| {
        ws.settings.close();
        ws.config.theme = demo_config("GitHub Light").theme;
        ws.apply_theme_to_sessions(cx);
        ws.active_tab = 0;
        ws.refocus_active(window, cx);
    });
    studio.shot("light-theme");
}
