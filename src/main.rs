mod engine;
mod ui;

use std::sync::{Arc, Mutex};

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, TaskExt,
    TitlebarOptions, WindowBounds, WindowOptions, point, px, size,
};
use gpui_platform::application;

use crate::engine::{CaretConfig, HistoryStore, IntelEngine, sync_caret_scripts_zsh};
use crate::ui::CaretWorkspace;
use crate::ui::workspace::{
    ClearScreen, ClosePane, CopySelection, MinimizeWindow, NewTab, OpenCommandPalette,
    OpenSettings, PasteClipboard, Quit, SplitDown, SplitRight, ToggleHistory, ToggleSidebar,
    ToggleTabsGrid, ZoomWindow,
};

fn open_caret_window(cx: &mut App, config: CaretConfig, intel: Arc<IntelEngine>) {
    let bounds = Bounds::centered(
        None,
        size(px(config.window.width), px(config.window.height)),
        cx,
    );

    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Caret".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.0), px(13.0))),
            }),
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| CaretWorkspace::new(config, intel, window, cx)),
    )
    .detach_and_log_err(cx);

    cx.activate(true);
}

fn main() {
    let config = CaretConfig::load_or_default();
    let _ = sync_caret_scripts_zsh(&config.scripts, &config.ssh_hosts);

    let history_store = HistoryStore::open_default()
        .or_else(|_| HistoryStore::open_in_memory())
        .expect("failed to initialize local SQLite FTS5 history store");
    let intel = Arc::new(
        IntelEngine::new(Arc::new(Mutex::new(history_store)))
            .expect("failed to start background intelligence runtime"),
    );

    let app = application().with_assets(crate::ui::icons::Assets);
    app.on_reopen({
        let reopen_intel = Arc::clone(&intel);
        move |cx: &mut App| {
            if cx.windows().is_empty() {
                open_caret_window(cx, CaretConfig::load_or_default(), Arc::clone(&reopen_intel));
            } else {
                cx.activate(true);
            }
        }
    });
    app.run(move |cx: &mut App| {
            cx.on_action(|_: &Quit, cx| cx.quit());

            cx.bind_keys([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new("cmd-,", OpenSettings, None),
                KeyBinding::new("cmd-shift-p", OpenCommandPalette, None),
                KeyBinding::new("cmd-t", NewTab, None),
                KeyBinding::new("cmd-d", SplitRight, None),
                KeyBinding::new("cmd-shift-d", SplitDown, None),
                KeyBinding::new("cmd-k", ClearScreen, None),
                KeyBinding::new("cmd-w", ClosePane, None),
                KeyBinding::new("cmd-b", ToggleSidebar, None),
                KeyBinding::new("cmd-y", ToggleHistory, None),
                KeyBinding::new("cmd-shift-o", ToggleTabsGrid, None),
                KeyBinding::new("cmd-m", MinimizeWindow, None),
            ]);

            cx.set_menus(vec![
                Menu::new("Caret").items(vec![
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::action("Command Palette…", OpenCommandPalette),
                    MenuItem::separator(),
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    MenuItem::separator(),
                    MenuItem::action("Quit Caret", Quit),
                ]),
                Menu::new("Shell").items(vec![
                    MenuItem::action("New Tab", NewTab),
                    MenuItem::separator(),
                    MenuItem::action("Split Right", SplitRight),
                    MenuItem::action("Split Down", SplitDown),
                    MenuItem::separator(),
                    MenuItem::action("Clear Screen", ClearScreen),
                    MenuItem::action("Close Active Pane", ClosePane),
                ]),
                Menu::new("Edit").items(vec![
                    MenuItem::os_action("Copy", CopySelection, OsAction::Copy),
                    MenuItem::os_action("Paste", PasteClipboard, OsAction::Paste),
                ]),
                Menu::new("View").items(vec![
                    MenuItem::action("Toggle Sidebar", ToggleSidebar),
                    MenuItem::action("Toggle History Panel", ToggleHistory),
                    MenuItem::separator(),
                    MenuItem::action("Tabs Grid Overview", ToggleTabsGrid),
                ]),
                Menu::new("Window").items(vec![
                    MenuItem::action("Minimize", MinimizeWindow),
                    MenuItem::action("Zoom", ZoomWindow),
                ]),
            ]);

            open_caret_window(cx, config, intel);
        });
}
