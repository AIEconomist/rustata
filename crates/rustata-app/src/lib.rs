//! Rustata desktop workbench: a Tauri v2 shell around the `ui/` workbench and an in-process
//! `rustata-protocol` session.
//!
//! The webview is the same build (`ui/dist`) that `rustata-cli serve` hands to browsers. Instead
//! of HTTP and WebSocket it talks to the shell over Tauri IPC with the names in
//! `ui/src/protocol/tauri.ts` ([`commands`]), and the shell runs every request on one
//! [`rustata_protocol::ProtocolSession`] in this process. The shell adds what a browser cannot:
//! a native menu bar ([`menu`]), native open and save dialogs, files opened from the OS (launch
//! arguments, a second launch, macOS open events, drag and drop), and updates of the app itself
//! ([`update`]).
//!
//! See `docs/adr/2026-12-07-desktop-workbench-tauri.md`. This crate is its own Cargo workspace,
//! excluded from the root one, and needs `ui/dist` built before it compiles.

pub mod commands;
pub mod menu;
pub mod telemetry;
pub mod terminal;
pub mod update;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Builder, DragDropEvent, Manager, RunEvent, Runtime, Theme, WindowEvent};

use crate::commands::{
    DesktopConfig, DesktopState, EventSink, MENU_ACTION_EVENT, OpenFileError,
    parse_launch_open_files,
};

/// Label of the workbench window (`app.windows[0].label` in `tauri.conf.json`).
pub const MAIN_WINDOW: &str = "main";

/// The app context compiled from `tauri.conf.json`, `capabilities/` and `ui/dist`, for any
/// runtime (tests build it on the mock runtime to exercise the real ACL).
#[must_use]
pub fn context<R: Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

/// Register the IPC commands of `ui/src/protocol/tauri.ts` (plus telemetry).
/// The caller manages a [`DesktopState`].
pub fn register_ipc<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.invoke_handler(tauri::generate_handler![
        commands::rustata_rpc,
        commands::rustata_pending_open_files,
        commands::rustata_menu_state,
        commands::rustata_quit,
        commands::rustata_telemetry_state,
        commands::rustata_telemetry_set,
        commands::rustata_telemetry_emit,
        update::rustata_update_state,
        update::rustata_update_start,
        update::rustata_update_restart,
        update::rustata_update_automatic,
    ])
}

/// Hand `paths` to the workbench (off the main thread: a file on a server may take a while to
/// answer). Paths that are not `.dta` or do-files are ignored.
pub fn open_paths<R: Runtime>(app: &AppHandle<R>, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let Some(state) = handle.try_state::<DesktopState>() else {
            return;
        };
        for path in paths {
            match commands::handle_open_file_event(&state, &path, &handle) {
                Ok(_) | Err(OpenFileError::Unsupported(_)) => {}
                Err(err) => eprintln!("rustata-app: cannot open {}: {err}", path.display()),
            }
        }
    });
}

/// Show the window, painted in the OS theme's background so neither theme flashes white.
fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if window.theme().is_ok_and(|theme| theme == Theme::Dark) {
        let _ = window.set_background_color(Some(menu::DARK_BACKGROUND));
    }
    // Shown now, not when the page reports ready: a page that fails must not leave the app
    // running with no window.
    let _ = window.show();
}

fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The AppImage's launcher script sets `GTK_THEME` to GTK's built-in theme, in the light or the dark
/// variant the desktop had at launch, because a theme installed on the system does not fit the GTK
/// inside the package. The variable also overrules the window's own theme: with the other one chosen
/// in the app, the menu's dark letters stand on a dark window. Naming the built-in theme in GTK's
/// settings instead keeps the system's themes out and lets the menu follow the app.
#[cfg(target_os = "linux")]
mod appimage {
    use std::ffi::OsString;

    use gtk::prelude::GtkSettingsExt;

    /// Whether `GTK_THEME` is the launcher's doing, given a way to read the environment. A theme
    /// that the user picked with `APPIMAGE_GTK_THEME` stays.
    fn theme_is_pinned(var: impl Fn(&str) -> Option<OsString>) -> bool {
        var("APPDIR").is_some()
            && var("APPIMAGE_GTK_THEME").is_none()
            && var("GTK_THEME")
                .is_some_and(|theme| theme == "Adwaita:light" || theme == "Adwaita:dark")
    }

    /// Take the launcher's `GTK_THEME` away. Only for the very start of the program.
    pub(crate) fn unpin_theme() -> bool {
        let pinned = theme_is_pinned(|name| std::env::var_os(name));
        if pinned {
            // SAFETY: `run` calls this first, while the process has a single thread.
            unsafe { std::env::remove_var("GTK_THEME") };
        }
        pinned
    }

    /// Once GTK has started, and before the window shows.
    pub(crate) fn use_builtin_theme() {
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_theme_name(Some("Adwaita"));
        }
    }

    #[cfg(test)]
    mod tests {
        use super::theme_is_pinned;

        #[test]
        fn only_the_launchers_own_theme_is_taken_away() {
            let pinned = |vars: &[(&str, &str)]| {
                theme_is_pinned(|name| {
                    let found = vars.iter().find(|(key, _)| *key == name);
                    found.map(|(_, value)| value.into())
                })
            };
            let package = ("APPDIR", "/tmp/.mount_Rustat");
            assert!(pinned(&[package, ("GTK_THEME", "Adwaita:light")]));
            assert!(pinned(&[package, ("GTK_THEME", "Adwaita:dark")]));
            // Chosen by the user: through the launcher, directly, or outside of the AppImage.
            let chosen = ("APPIMAGE_GTK_THEME", "Adwaita:dark");
            assert!(!pinned(&[package, chosen, ("GTK_THEME", "Adwaita:dark")]));
            assert!(!pinned(&[package, ("GTK_THEME", "Yaru")]));
            assert!(!pinned(&[package]));
            assert!(!pinned(&[("GTK_THEME", "Adwaita:dark")]));
        }
    }
}

/// Whether the app may close, or has to finish installing an update first.
fn may_exit<R: Runtime>(app: &AppHandle<R>, code: Option<i32>) -> bool {
    app.try_state::<DesktopState>()
        .is_none_or(|state| state.updates().may_exit(code))
}

/// Quitting, or closing the window, would lose unsaved changes in the do-file or the dataset, or
/// stop a running command: let the workbench ask, and return true. It calls `rustata_quit` when
/// that is settled.
pub fn ask_before_quitting<R: Runtime>(app: &AppHandle<R>) -> bool {
    let asks = app
        .try_state::<DesktopState>()
        .is_some_and(|state| state.would_lose_on_quit());
    if asks {
        focus_main_window(app);
        app.emit_json(
            MENU_ACTION_EVENT,
            menu::menu_action_payload(menu::ids::FILE_QUIT, None),
        );
    }
    asks
}

/// A second launch (`rustata-app file.dta` while the app runs) hands its arguments here.
fn second_instance<R: Runtime>(app: &AppHandle<R>, argv: Vec<String>, cwd: String) {
    let files = parse_launch_open_files(argv.iter().skip(1), Path::new(&cwd));
    open_paths(
        app,
        files.iter().map(|file| file.path().to_path_buf()).collect(),
    );
    focus_main_window(app);
}

/// Start the desktop app (the binary's `main`).
pub fn run() {
    #[cfg(target_os = "linux")]
    let unpinned = appimage::unpin_theme();
    let state = match DesktopState::start(DesktopConfig::from_process()) {
        Ok(state) => state,
        Err(err) => {
            eprintln!("rustata-app: cannot start the Rustata session: {err}");
            std::process::exit(1);
        }
    };
    let builder = Builder::default()
        // First, so a second launch hands over its files before any other plugin starts.
        .plugin(tauri_plugin_single_instance::init(second_instance))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .menu(|handle| {
            let (bar, handles) = menu::build_menu(handle)?;
            handle.manage(handles);
            Ok(bar)
        })
        .on_menu_event(menu::on_menu_event)
        .on_page_load(|webview, payload| {
            if payload.event() == PageLoadEvent::Started
                && let Some(state) = webview.try_state::<DesktopState>()
            {
                state.pending().reset_listener();
                state.forget_menu_state();
            }
        })
        .on_window_event(|window, event| match event {
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                open_paths(window.app_handle(), paths.clone());
            }
            WindowEvent::CloseRequested { api, .. } => {
                let app = window.app_handle();
                if !may_exit(app, None) || ask_before_quitting(app) {
                    api.prevent_close();
                }
            }
            _ => {}
        })
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            if unpinned {
                appimage::use_builtin_theme();
            }
            let handle = app.handle().clone();
            let state = app.state::<DesktopState>();
            state.start_event_pump(Arc::new(handle.clone()))?;
            show_main_window(&handle);
            state.updates().start_checks(&handle);
            Ok(())
        });
    let app = register_ipc(builder)
        .build(context())
        .expect("error while building the Rustata desktop app");
    app.run(|handle, event| match event {
        RunEvent::ExitRequested { code, api, .. } if !may_exit(handle, code) => {
            api.prevent_exit();
        }
        RunEvent::Exit => {
            if let Some(state) = handle.try_state::<DesktopState>() {
                state.updates().finish_replacing();
                state.shutdown();
            }
        }
        // macOS delivers double-clicked and "Open With" files, at launch and later, as events.
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            let paths = urls
                .iter()
                .filter_map(|url| url.to_file_path().ok())
                .collect();
            open_paths(handle, paths);
        }
        _ => {}
    });
}
