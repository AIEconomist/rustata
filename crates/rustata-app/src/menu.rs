//! The native menu bar (File, Edit, Run, View, Help; on macOS also the application and Window
//! menus) and its routing.
//!
//! Item ids double as the `action` of the `rustata://menu-action` event, so the webview and the
//! shell share one vocabulary. Items are [`ACTIONS`] (custom and check items, with their
//! accelerators and routes) plus platform-predefined items (About, Services, Cut, Copy, ...).
//! A click on a [`Route::Shell`] item is handled here (native dialogs, export, updates, quit); a
//! click on a [`Route::Webview`] item is emitted to the webview as `{ action, checked? }`, where
//! `checked` is a check item's state after the click.
//!
//! The webview reports its state with `rustata_menu_state` ([`MenuState`]);
//! [`menu_updates`] maps it onto the items. Until it first does, every item is enabled and the
//! webview ignores actions it cannot perform.
//!
//! Help > Keyboard Shortcuts (`help.shortcuts`, `F1`) ships with its sheet in the webview.

use std::collections::BTreeMap;
use std::fs;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::image::Image;
use tauri::menu::{
    AboutMetadata, AboutMetadataBuilder, CheckMenuItem, CheckMenuItemBuilder, HELP_SUBMENU_ID,
    Menu, MenuBuilder, MenuEvent, MenuItem, MenuItemBuilder, Submenu, SubmenuBuilder,
    WINDOW_SUBMENU_ID,
};
use tauri::window::Color;
use tauri::{AppHandle, Manager, Runtime, Theme};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::MAIN_WINDOW;
use crate::commands::{DesktopState, EventSink, MENU_ACTION_EVENT, OpenFileKind, handle_rpc};
use crate::{terminal, update};

/// Menu item ids (also the `action` strings of `rustata://menu-action`).
pub mod ids {
    pub const FILE: &str = "file";
    pub const FILE_OPEN_DTA: &str = "file.open_dta";
    pub const FILE_OPEN_DO: &str = "file.open_do";
    pub const FILE_SAVE: &str = "file.save";
    pub const FILE_EXPORT: &str = "file.export";
    pub const FILE_EXPORT_LATEX: &str = "file.export.latex";
    pub const FILE_EXPORT_MARKDOWN: &str = "file.export.markdown";
    pub const FILE_EXPORT_CSV: &str = "file.export.csv";
    pub const FILE_QUIT: &str = "file.quit";
    pub const EDIT: &str = "edit";
    pub const EDIT_UNDO: &str = "edit.undo";
    pub const EDIT_REDO: &str = "edit.redo";
    pub const RUN: &str = "run";
    pub const RUN_SELECTION: &str = "run.selection";
    pub const RUN_FILE: &str = "run.file";
    pub const RUN_CANCEL: &str = "run.cancel";
    pub const VIEW: &str = "view";
    pub const VIEW_VALUE_LABELS: &str = "view.value_labels";
    pub const VIEW_ESAMPLE: &str = "view.esample";
    pub const VIEW_THEME: &str = "view.theme";
    pub const VIEW_THEME_SYSTEM: &str = "view.theme.system";
    pub const VIEW_THEME_LIGHT: &str = "view.theme.light";
    pub const VIEW_THEME_DARK: &str = "view.theme.dark";
    pub const APP: &str = "app";
    /// In the application menu on macOS, in File elsewhere.
    pub const APP_SETTINGS: &str = "app.settings";
    /// In the application menu on macOS, in Help elsewhere (as About).
    pub const HELP_CHECK_UPDATES: &str = "help.check_updates";
    /// Beside [`HELP_CHECK_UPDATES`]. On Windows the installer has done it.
    pub const HELP_COMMAND_LINE: &str = "help.command_line";
    /// Always in Help: the page where problems are reported, in the browser.
    pub const HELP_REPORT_PROBLEM: &str = "help.report_problem";
}

/// Who handles a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The shell (native dialogs, export, updates, quit).
    Shell,
    /// The webview, through `rustata://menu-action`.
    Webview,
}

/// A custom menu item's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Action,
    Check,
}

/// Which platforms show an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platforms {
    All,
    /// Windows and Linux, where the predefined item does not exist.
    NotMacos,
    NotWindows,
}

impl Platforms {
    #[must_use]
    pub const fn current(self) -> bool {
        match self {
            Self::All => true,
            Self::NotMacos => !cfg!(target_os = "macos"),
            Self::NotWindows => !cfg!(target_os = "windows"),
        }
    }
}

/// One custom or check item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuAction {
    pub id: &'static str,
    pub label: &'static str,
    /// A muda accelerator (`CmdOrCtrl` is Cmd on macOS, Ctrl elsewhere).
    pub accelerator: Option<&'static str>,
    pub kind: ItemKind,
    pub route: Route,
    pub platforms: Platforms,
}

const fn action(
    id: &'static str,
    label: &'static str,
    accelerator: Option<&'static str>,
    route: Route,
    platforms: Platforms,
) -> MenuAction {
    MenuAction {
        id,
        label,
        accelerator,
        kind: ItemKind::Action,
        route,
        platforms,
    }
}

const fn check(id: &'static str, label: &'static str) -> MenuAction {
    MenuAction {
        id,
        label,
        accelerator: None,
        kind: ItemKind::Check,
        route: Route::Webview,
        platforms: Platforms::All,
    }
}

/// Every custom and check item. Escape is deliberately not an accelerator: a native Escape
/// would swallow the key the file panel, the save-name field and autocomplete close on.
pub const ACTIONS: &[MenuAction] = &[
    action(
        ids::FILE_OPEN_DTA,
        "Open Dataset…",
        Some("CmdOrCtrl+O"),
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::FILE_OPEN_DO,
        "Open Do-File…",
        Some("CmdOrCtrl+Shift+O"),
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::FILE_SAVE,
        "Save",
        Some("CmdOrCtrl+S"),
        Route::Webview,
        Platforms::All,
    ),
    action(
        ids::FILE_EXPORT_LATEX,
        "LaTeX…",
        None,
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::FILE_EXPORT_MARKDOWN,
        "Markdown…",
        None,
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::FILE_EXPORT_CSV,
        "CSV…",
        None,
        Route::Shell,
        Platforms::All,
    ),
    // Never the predefined item: it ends the app without asking, with unsaved changes in the
    // do-file and in the middle of installing an update. In the application menu on macOS.
    action(
        ids::FILE_QUIT,
        if cfg!(target_os = "windows") {
            "Exit"
        } else if cfg!(target_os = "macos") {
            "Quit Rustata"
        } else {
            "Quit"
        },
        if cfg!(target_os = "windows") {
            None
        } else {
            Some("CmdOrCtrl+Q")
        },
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::EDIT_UNDO,
        "Undo",
        Some("CmdOrCtrl+Z"),
        Route::Webview,
        Platforms::NotMacos,
    ),
    action(
        ids::EDIT_REDO,
        "Redo",
        Some("CmdOrCtrl+Shift+Z"),
        Route::Webview,
        Platforms::NotMacos,
    ),
    action(
        ids::RUN_SELECTION,
        "Run Selection or Line",
        Some("CmdOrCtrl+Enter"),
        Route::Webview,
        Platforms::All,
    ),
    action(
        ids::RUN_FILE,
        "Run Do-File",
        Some("CmdOrCtrl+Shift+Enter"),
        Route::Webview,
        Platforms::All,
    ),
    action(
        ids::RUN_CANCEL,
        "Cancel Execution",
        Some("CmdOrCtrl+."),
        Route::Webview,
        Platforms::All,
    ),
    check(ids::VIEW_VALUE_LABELS, "Value Labels"),
    check(ids::VIEW_ESAMPLE, "Highlight e(sample)"),
    check(ids::VIEW_THEME_SYSTEM, "Match System"),
    check(ids::VIEW_THEME_LIGHT, "Paper"),
    check(ids::VIEW_THEME_DARK, "Dark"),
    action(
        ids::APP_SETTINGS,
        "Settings…",
        Some("CmdOrCtrl+,"),
        Route::Webview,
        Platforms::All,
    ),
    action(
        ids::HELP_CHECK_UPDATES,
        "Check for Updates…",
        None,
        Route::Shell,
        Platforms::All,
    ),
    action(
        ids::HELP_COMMAND_LINE,
        "Install Command Line Tool…",
        None,
        Route::Shell,
        Platforms::NotWindows,
    ),
    action(
        ids::HELP_REPORT_PROBLEM,
        "Report a Problem",
        None,
        Route::Shell,
        Platforms::All,
    ),
];

/// The [`ACTIONS`] entry for `id`.
#[must_use]
pub fn find_action(id: &str) -> Option<&'static MenuAction> {
    ACTIONS.iter().find(|action| action.id == id)
}

/// The `rustata://menu-action` payload.
#[must_use]
pub fn menu_action_payload(action: &str, checked: Option<bool>) -> Value {
    match checked {
        Some(checked) => json!({ "action": action, "checked": checked }),
        None => json!({ "action": action }),
    }
}

/// The workbench's theme choice (`ThemeChoice` in `ui/src/lib/browser.ts`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    /// The View > Theme item checked for this choice.
    #[must_use]
    pub const fn item_id(self) -> &'static str {
        match self {
            Self::System => ids::VIEW_THEME_SYSTEM,
            Self::Light => ids::VIEW_THEME_LIGHT,
            Self::Dark => ids::VIEW_THEME_DARK,
        }
    }

    /// The choice a View > Theme item selects.
    #[must_use]
    pub fn from_item_id(id: &str) -> Option<Self> {
        [Self::System, Self::Light, Self::Dark]
            .into_iter()
            .find(|choice| choice.item_id() == id)
    }

    /// The native window theme (`None` follows the OS).
    #[must_use]
    pub const fn native(self) -> Option<Theme> {
        match self {
            Self::System => None,
            Self::Light => Some(Theme::Light),
            Self::Dark => Some(Theme::Dark),
        }
    }
}

/// What the webview reports with `rustata_menu_state` (field names as in the webview).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuState {
    pub connected: bool,
    /// A command is executing.
    pub running: bool,
    /// The do-file is unnamed or has unsaved changes.
    pub can_save: bool,
    /// The do-file has unsaved changes.
    pub unsaved: bool,
    /// The dataset in memory has unsaved changes.
    pub data_changed: bool,
    pub doc_empty: bool,
    /// Estimation results are in memory.
    pub has_estimates: bool,
    pub has_esample: bool,
    pub value_labels: bool,
    pub esample_highlight: bool,
    pub theme: ThemeChoice,
}

/// A change to one item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemUpdate {
    pub id: &'static str,
    pub enabled: Option<bool>,
    pub checked: Option<bool>,
}

const fn enable(id: &'static str, enabled: bool) -> ItemUpdate {
    ItemUpdate {
        id,
        enabled: Some(enabled),
        checked: None,
    }
}

const fn mark(id: &'static str, checked: bool) -> ItemUpdate {
    ItemUpdate {
        id,
        enabled: None,
        checked: Some(checked),
    }
}

/// The item states `state` implies.
#[must_use]
pub fn menu_updates(state: &MenuState) -> Vec<ItemUpdate> {
    let idle = state.connected && !state.running;
    let theme = state.theme.item_id();
    vec![
        enable(ids::FILE_OPEN_DTA, idle),
        enable(ids::FILE_SAVE, state.connected && state.can_save),
        enable(ids::FILE_EXPORT, state.connected && state.has_estimates),
        enable(ids::RUN_SELECTION, idle),
        enable(ids::RUN_FILE, idle && !state.doc_empty),
        enable(ids::RUN_CANCEL, state.running),
        mark(ids::VIEW_VALUE_LABELS, state.value_labels),
        ItemUpdate {
            id: ids::VIEW_ESAMPLE,
            enabled: Some(state.has_esample),
            checked: Some(state.esample_highlight),
        },
        mark(ids::VIEW_THEME_SYSTEM, theme == ids::VIEW_THEME_SYSTEM),
        mark(ids::VIEW_THEME_LIGHT, theme == ids::VIEW_THEME_LIGHT),
        mark(ids::VIEW_THEME_DARK, theme == ids::VIEW_THEME_DARK),
    ]
}

/// The paper background (`--rs-bg-app`, light).
pub const LIGHT_BACKGROUND: Color = Color(0xF7, 0xF6, 0xF2, 0xFF);
/// The dark background (`--rs-bg-app`, dark).
pub const DARK_BACKGROUND: Color = Color(0x0E, 0x10, 0x14, 0xFF);

/// About box text. It must not name StataCorp or imply endorsement.
pub const ABOUT_COMMENTS: &str = "A Stata-compatible workbench, written in Rust.";

/// Handles to the items whose state changes after the menu is built.
pub struct MenuHandles<R: Runtime> {
    items: BTreeMap<&'static str, MenuItem<R>>,
    checks: BTreeMap<&'static str, CheckMenuItem<R>>,
    submenus: BTreeMap<&'static str, Submenu<R>>,
}

impl<R: Runtime> MenuHandles<R> {
    fn new() -> Self {
        Self {
            items: BTreeMap::new(),
            checks: BTreeMap::new(),
            submenus: BTreeMap::new(),
        }
    }

    /// Ids of every handled item and submenu.
    #[must_use]
    pub fn ids(&self) -> Vec<&'static str> {
        let mut ids: Vec<&'static str> = self
            .items
            .keys()
            .chain(self.checks.keys())
            .chain(self.submenus.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids
    }

    /// A check item's state.
    #[must_use]
    pub fn is_checked(&self, id: &str) -> Option<bool> {
        self.checks.get(id).and_then(|item| item.is_checked().ok())
    }

    /// Apply one update.
    pub fn apply(&self, update: &ItemUpdate) -> tauri::Result<()> {
        if let Some(enabled) = update.enabled {
            if let Some(item) = self.items.get(update.id) {
                item.set_enabled(enabled)?;
            } else if let Some(item) = self.checks.get(update.id) {
                item.set_enabled(enabled)?;
            } else if let Some(submenu) = self.submenus.get(update.id) {
                submenu.set_enabled(enabled)?;
            }
        }
        if let (Some(checked), Some(item)) = (update.checked, self.checks.get(update.id)) {
            item.set_checked(checked)?;
        }
        Ok(())
    }

    fn select_theme(&self, choice: ThemeChoice) -> tauri::Result<()> {
        for other in [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark] {
            self.apply(&mark(other.item_id(), other == choice))?;
        }
        Ok(())
    }
}

fn custom_item<R: Runtime, M: Manager<R>>(
    manager: &M,
    handles: &mut MenuHandles<R>,
    id: &'static str,
) -> tauri::Result<MenuItem<R>> {
    let spec = find_action(id).expect("menu item listed in ACTIONS");
    let mut builder = MenuItemBuilder::with_id(spec.id, spec.label);
    if let Some(accelerator) = spec.accelerator {
        builder = builder.accelerator(accelerator);
    }
    let item = builder.build(manager)?;
    handles.items.insert(spec.id, item.clone());
    Ok(item)
}

fn check_item<R: Runtime, M: Manager<R>>(
    manager: &M,
    handles: &mut MenuHandles<R>,
    id: &'static str,
    checked: bool,
) -> tauri::Result<CheckMenuItem<R>> {
    let spec = find_action(id).expect("check item listed in ACTIONS");
    let item = CheckMenuItemBuilder::with_id(spec.id, spec.label)
        .checked(checked)
        .build(manager)?;
    handles.checks.insert(spec.id, item.clone());
    Ok(item)
}

fn about_metadata() -> AboutMetadata<'static> {
    let icon = Image::from_bytes(include_bytes!("../icons/128x128.png")).ok();
    AboutMetadataBuilder::new()
        .name(Some("Rustata"))
        .version(Some(env!("CARGO_PKG_VERSION")))
        .comments(Some(ABOUT_COMMENTS))
        .icon(icon)
        .build()
}

/// Build the menu bar for the current platform, with handles to its stateful items.
pub fn build_menu<R: Runtime, M: Manager<R>>(
    manager: &M,
) -> tauri::Result<(Menu<R>, MenuHandles<R>)> {
    let macos = cfg!(target_os = "macos");
    let mut handles = MenuHandles::new();
    let mut bar = MenuBuilder::new(manager);

    let settings = custom_item(manager, &mut handles, ids::APP_SETTINGS)?;
    let check_updates = custom_item(manager, &mut handles, ids::HELP_CHECK_UPDATES)?;
    let quit = custom_item(manager, &mut handles, ids::FILE_QUIT)?;

    if macos {
        let command_line = custom_item(manager, &mut handles, ids::HELP_COMMAND_LINE)?;
        let app_menu = SubmenuBuilder::with_id(manager, ids::APP, "Rustata")
            .about(Some(about_metadata()))
            .item(&check_updates)
            .item(&command_line)
            .separator()
            .item(&settings)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .item(&quit)
            .build()?;
        bar = bar.item(&app_menu);
    }

    let export = SubmenuBuilder::with_id(manager, ids::FILE_EXPORT, "Export Active Table")
        .item(&custom_item(manager, &mut handles, ids::FILE_EXPORT_LATEX)?)
        .item(&custom_item(
            manager,
            &mut handles,
            ids::FILE_EXPORT_MARKDOWN,
        )?)
        .item(&custom_item(manager, &mut handles, ids::FILE_EXPORT_CSV)?)
        .build()?;
    handles.submenus.insert(ids::FILE_EXPORT, export.clone());
    let mut file = SubmenuBuilder::with_id(manager, ids::FILE, "File")
        .item(&custom_item(manager, &mut handles, ids::FILE_OPEN_DTA)?)
        .item(&custom_item(manager, &mut handles, ids::FILE_OPEN_DO)?)
        .separator()
        .item(&custom_item(manager, &mut handles, ids::FILE_SAVE)?)
        .separator()
        .item(&export)
        .separator();
    if !macos {
        file = file.item(&settings).separator();
    }
    file = if macos {
        file.close_window()
    } else {
        file.item(&quit)
    };
    bar = bar.item(&file.build()?);

    let mut edit = SubmenuBuilder::with_id(manager, ids::EDIT, "Edit");
    edit = if macos {
        edit.undo().redo()
    } else {
        edit.item(&custom_item(manager, &mut handles, ids::EDIT_UNDO)?)
            .item(&custom_item(manager, &mut handles, ids::EDIT_REDO)?)
    };
    let edit = edit.separator().cut().copy().paste().select_all().build()?;
    bar = bar.item(&edit);

    let run = SubmenuBuilder::with_id(manager, ids::RUN, "Run")
        .item(&custom_item(manager, &mut handles, ids::RUN_SELECTION)?)
        .item(&custom_item(manager, &mut handles, ids::RUN_FILE)?)
        .separator()
        .item(&custom_item(manager, &mut handles, ids::RUN_CANCEL)?)
        .build()?;
    bar = bar.item(&run);

    // Defaults match the workbench before it reports its state: value labels on, no
    // e(sample) highlight, theme following the system.
    let theme = SubmenuBuilder::with_id(manager, ids::VIEW_THEME, "Theme")
        .item(&check_item(
            manager,
            &mut handles,
            ids::VIEW_THEME_SYSTEM,
            true,
        )?)
        .item(&check_item(
            manager,
            &mut handles,
            ids::VIEW_THEME_LIGHT,
            false,
        )?)
        .item(&check_item(
            manager,
            &mut handles,
            ids::VIEW_THEME_DARK,
            false,
        )?)
        .build()?;
    let mut view = SubmenuBuilder::with_id(manager, ids::VIEW, "View")
        .item(&check_item(
            manager,
            &mut handles,
            ids::VIEW_VALUE_LABELS,
            true,
        )?)
        .item(&check_item(
            manager,
            &mut handles,
            ids::VIEW_ESAMPLE,
            false,
        )?)
        .separator()
        .item(&theme);
    if macos {
        view = view.separator().fullscreen();
    }
    bar = bar.item(&view.build()?);

    if macos {
        let window = SubmenuBuilder::with_id(manager, WINDOW_SUBMENU_ID, "Window")
            .minimize()
            .maximize()
            .separator()
            .bring_all_to_front()
            .build()?;
        bar = bar.item(&window);
    }

    let report = custom_item(manager, &mut handles, ids::HELP_REPORT_PROBLEM)?;
    let mut help = SubmenuBuilder::with_id(manager, HELP_SUBMENU_ID, "Help").item(&report);
    if !macos {
        help = help.item(&check_updates);
        if Platforms::NotWindows.current() {
            help = help.item(&custom_item(manager, &mut handles, ids::HELP_COMMAND_LINE)?);
        }
        help = help.separator().about(Some(about_metadata()));
    }
    bar = bar.item(&help.build()?);

    Ok((bar.build()?, handles))
}

/// Apply the webview's reported state to the menu and the window theme.
pub fn apply_menu_state<R: Runtime>(app: &AppHandle<R>, state: &MenuState) -> tauri::Result<()> {
    if let Some(handles) = app.try_state::<MenuHandles<R>>() {
        for update in menu_updates(state) {
            handles.apply(&update)?;
        }
    }
    apply_window_theme(app, state.theme);
    Ok(())
}

/// Follow `choice` in the native title bar and the window background.
pub fn apply_window_theme<R: Runtime>(app: &AppHandle<R>, choice: ThemeChoice) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let _ = window.set_theme(choice.native());
    let dark = match choice {
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
        ThemeChoice::System => window.theme().is_ok_and(|theme| theme == Theme::Dark),
    };
    let _ = window.set_background_color(Some(if dark {
        DARK_BACKGROUND
    } else {
        LIGHT_BACKGROUND
    }));
}

/// `Builder::on_menu_event` handler.
pub fn on_menu_event<R: Runtime>(app: &AppHandle<R>, event: MenuEvent) {
    let Some(spec) = find_action(event.id().as_ref()) else {
        return; // a predefined item, handled by the OS
    };
    // The workbench stands still while an update is being installed, so its menu does too. A check
    // item has already changed its mark, and changes nothing else.
    if spec.kind == ItemKind::Action
        && let Some(state) = app.try_state::<DesktopState>()
        && state.updates().installing()
    {
        return;
    }
    match spec.route {
        Route::Shell => shell_action(app, spec.id),
        Route::Webview => {
            let checked = match spec.kind {
                ItemKind::Action => None,
                ItemKind::Check => checked_after_click(app, spec.id),
            };
            app.emit_json(MENU_ACTION_EVENT, menu_action_payload(spec.id, checked));
        }
    }
}

/// A check item's state after a click. The theme items act as one radio group: the clicked
/// one is always selected and the window follows it at once.
fn checked_after_click<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<bool> {
    let handles = app.try_state::<MenuHandles<R>>();
    if let Some(choice) = ThemeChoice::from_item_id(id) {
        if let Some(handles) = &handles {
            let _ = handles.select_theme(choice);
        }
        apply_window_theme(app, choice);
        return Some(true);
    }
    handles.and_then(|handles| handles.is_checked(id))
}

fn shell_action<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        ids::FILE_OPEN_DTA => pick_and_open(app, OpenFileKind::Dta),
        ids::FILE_OPEN_DO => pick_and_open(app, OpenFileKind::Do),
        ids::FILE_EXPORT_LATEX => export_table(app, "latex", "table.tex", "LaTeX", "tex"),
        ids::FILE_EXPORT_MARKDOWN => export_table(app, "markdown", "table.md", "Markdown", "md"),
        ids::FILE_EXPORT_CSV => export_table(app, "csv", "table.csv", "CSV", "csv"),
        ids::FILE_QUIT => {
            if !crate::ask_before_quitting(app) {
                app.exit(0);
            }
        }
        ids::HELP_CHECK_UPDATES => update::check_from_menu(app),
        ids::HELP_COMMAND_LINE => terminal::install_from_menu(app),
        ids::HELP_REPORT_PROBLEM => update::open_page_or_tell(app, update::ISSUES_URL),
        _ => {}
    }
}

/// File > Open Dataset… / Open Do-File…: a native dialog, then the ordinary open-file path.
fn pick_and_open<R: Runtime>(app: &AppHandle<R>, kind: OpenFileKind) {
    let (title, filter, extensions): (&str, &str, &[&str]) = match kind {
        OpenFileKind::Dta => ("Open Dataset", "Stata Dataset", &["dta"]),
        OpenFileKind::Do => ("Open Do-File", "Stata Do-File", &["do", "ado", "doh"]),
    };
    let mut dialog = app
        .dialog()
        .file()
        .set_title(title)
        .add_filter(filter, extensions);
    if let Some(state) = app.try_state::<DesktopState>() {
        dialog = dialog.set_directory(state.workspace_root());
    }
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        dialog = dialog.set_parent(&window);
    }
    let handle = app.clone();
    dialog.pick_file(move |picked| {
        if let Some(path) = picked.and_then(|file| file.into_path().ok()) {
            crate::open_paths(&handle, vec![path]);
        }
    });
}

/// File > Export Active Table: `estimation.export`, a native save dialog, then the write.
fn export_table<R: Runtime>(
    app: &AppHandle<R>,
    format: &'static str,
    default_name: &'static str,
    filter: &'static str,
    extension: &'static str,
) {
    let handle = app.clone();
    // The export queues behind a running command, so never wait on the main thread.
    std::thread::spawn(move || {
        let Some(state) = handle.try_state::<DesktopState>() else {
            return;
        };
        let response = handle_rpc(
            state.session(),
            json!({
                "jsonrpc": "2.0",
                "id": format!("menu-export-{format}"),
                "method": "estimation.export",
                "params": { "format": format },
            }),
        );
        let content = response["result"]["content"].as_str().map(str::to_string);
        let Some(content) = content else {
            let message = response["error"]["message"]
                .as_str()
                .unwrap_or("The table could not be exported.")
                .to_string();
            show_message(
                &handle,
                "Export Active Table",
                message,
                MessageDialogKind::Info,
            );
            return;
        };
        let mut dialog = handle
            .dialog()
            .file()
            .set_title("Export Active Table")
            .set_file_name(default_name)
            .add_filter(filter, &[extension]);
        if let Some(window) = handle.get_webview_window(MAIN_WINDOW) {
            dialog = dialog.set_parent(&window);
        }
        let writer = handle.clone();
        dialog.save_file(move |target| {
            let Some(path) = target.and_then(|file| file.into_path().ok()) else {
                return;
            };
            if let Err(err) = fs::write(&path, content) {
                show_message(
                    &writer,
                    "Export Active Table",
                    format!("Cannot write {}: {err}", path.display()),
                    MessageDialogKind::Error,
                );
            }
        });
    });
}

fn show_message<R: Runtime>(
    app: &AppHandle<R>,
    title: &str,
    message: String,
    kind: MessageDialogKind,
) {
    app.dialog()
        .message(message)
        .title(title)
        .kind(kind)
        .show(|_| {});
}
