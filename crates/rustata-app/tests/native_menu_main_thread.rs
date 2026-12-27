//! Native menu construction test that MUST execute on the OS main thread.
//!
//! On macOS, AppKit / `muda::PlatformMenuItem` asserts `NSThread.isMainThread`. Standard Rust
//! `libtest` runs `#[test]` functions on a worker thread even under `--test-threads=1`, so this
//! integration target sets `harness = false` in `Cargo.toml` to execute directly on `main()`.

use rustata_app::commands::{DesktopConfig, DesktopState, TelemetryConfigStorage};
use rustata_app::menu::{self, ACTIONS, MenuState, ThemeChoice, ids};
use rustata_kernel::session::AdoSysdirs;
use tauri::test::mock_builder;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

fn native_menu_builds_with_every_item_for_this_platform() {
    let dir = tempfile::tempdir().expect("temp workspace");
    let mut config = DesktopConfig::new(dir.path());
    config.session_id = "fixture-menu".to_string();
    config.ado_sysdirs = Some(AdoSysdirs::default());
    config.telemetry_storage = TelemetryConfigStorage::MemoryOnly;
    let state = DesktopState::start(config).expect("desktop state");

    let app = rustata_app::register_ipc(mock_builder())
        .manage(state)
        .build(rustata_app::context())
        .expect("mock app with the real context");
    let _window = match app.get_webview_window(rustata_app::MAIN_WINDOW) {
        Some(window) => window,
        None => WebviewWindowBuilder::new(&app, rustata_app::MAIN_WINDOW, WebviewUrl::default())
            .build()
            .expect("main window"),
    };

    let (bar, handles) = menu::build_menu(app.handle()).expect("menu builds");
    let top: Vec<String> = bar
        .items()
        .unwrap()
        .iter()
        .map(|item| item.id().as_ref().to_string())
        .collect();
    let mut expected_top = Vec::new();
    if cfg!(target_os = "macos") {
        expected_top.push(ids::APP.to_string());
    }
    expected_top.extend([ids::FILE, ids::EDIT, ids::RUN, ids::VIEW].map(str::to_string));
    if cfg!(target_os = "macos") {
        expected_top.push(tauri::menu::WINDOW_SUBMENU_ID.to_string());
    }
    expected_top.push(tauri::menu::HELP_SUBMENU_ID.to_string());
    assert_eq!(top, expected_top);

    let mut expected: Vec<&str> = ACTIONS
        .iter()
        .filter(|action| action.platforms.current())
        .map(|action| action.id)
        .collect();
    expected.push(ids::FILE_EXPORT);
    expected.sort_unstable();
    assert_eq!(handles.ids(), expected);

    // Defaults before the webview reports: value labels on, system theme.
    assert_eq!(handles.is_checked(ids::VIEW_VALUE_LABELS), Some(true));
    assert_eq!(handles.is_checked(ids::VIEW_ESAMPLE), Some(false));
    assert_eq!(handles.is_checked(ids::VIEW_THEME_SYSTEM), Some(true));

    for update in menu::menu_updates(&MenuState {
        connected: true,
        running: false,
        can_save: true,
        unsaved: true,
        data_changed: true,
        doc_empty: false,
        has_estimates: true,
        has_esample: true,
        value_labels: false,
        esample_highlight: true,
        theme: ThemeChoice::Dark,
    }) {
        handles.apply(&update).unwrap();
    }
    assert_eq!(handles.is_checked(ids::VIEW_VALUE_LABELS), Some(false));
    assert_eq!(handles.is_checked(ids::VIEW_ESAMPLE), Some(true));
    assert_eq!(handles.is_checked(ids::VIEW_THEME_SYSTEM), Some(false));
    assert_eq!(handles.is_checked(ids::VIEW_THEME_DARK), Some(true));
    drop(app);
}

fn main() {
    if std::env::args().any(|arg| arg == "--list") {
        println!("native_menu_builds_with_every_item_for_this_platform: test");
        return;
    }
    native_menu_builds_with_every_item_for_this_platform();
    println!("test native_menu_builds_with_every_item_for_this_platform ... ok");
}
