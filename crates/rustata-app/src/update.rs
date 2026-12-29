//! Updates of the desktop app.
//!
//! Shortly after launch and every few hours the app asks `rustata.org` whether a newer version
//! exists (`plugins.updater.endpoints` in `tauri.conf.json`). The question holds this version,
//! the operating system and the chip type: no name, no ID. When there is one, the workbench
//! shows a button; nothing is downloaded until it is clicked, and nothing is replaced until the
//! user restarts.
//!
//! Everything happens here, in Rust: the webview has no updater permission and its CSP stays
//! closed. It calls four commands and hears one event:
//!
//! | Name | Direction | Payload |
//! |---|---|---|
//! | [`UPDATE_STATE_COMMAND`] | webview → shell | none; returns an [`UpdateSnapshot`] |
//! | [`UPDATE_START_COMMAND`] | webview → shell | none; downloads the update (or opens the downloads page) |
//! | [`UPDATE_RESTART_COMMAND`] | webview → shell | none; installs the downloaded update and restarts |
//! | [`UPDATE_AUTOMATIC_COMMAND`] | webview → shell | `{ automatic }`; returns an [`UpdateSnapshot`] |
//! | [`UPDATE_EVENT`] | shell → webview | an [`UpdateSnapshot`], after every change |
//!
//! A package is installed only when it carries a signature by the key in `tauri.conf.json` for
//! exactly the announced version (`requireSignedVersion`), so neither the site nor the storage
//! behind it can hand the app other software, or an older one.
//!
//! What this copy can do is its [`UpdateSupport`]: the macOS app and the AppImage replace
//! themselves; a `.deb` belongs to the package manager, so that app only says that a newer version
//! exists; so does the Windows app, until an update has been tried on a real Windows computer (it
//! replaces itself when [`UPDATE_URL_ENV`] is set, to try that); a build from source never asks.
//! `RUSTATA_UPDATES=0` and `RUSTATA_OFFLINE=1` turn all of it off, and a switch in the workbench's
//! settings turns off the checks nobody asked for.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;
use tauri::{AppHandle, Manager, Runtime, State, Url};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogBuilder, MessageDialogButtons, MessageDialogKind,
};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::MAIN_WINDOW;
use crate::commands::{DesktopState, EventSink};

/// Tauri command returning what the workbench shows about updates.
pub const UPDATE_STATE_COMMAND: &str = "rustata_update_state";
/// Tauri command downloading the update, after a click on the button.
pub const UPDATE_START_COMMAND: &str = "rustata_update_start";
/// Tauri command installing the downloaded update and restarting the app.
pub const UPDATE_RESTART_COMMAND: &str = "rustata_update_restart";
/// Tauri command turning the checks nobody asked for on or off.
pub const UPDATE_AUTOMATIC_COMMAND: &str = "rustata_update_automatic";
/// Tauri event carrying an [`UpdateSnapshot`] after every change.
pub const UPDATE_EVENT: &str = "rustata://update";

/// Where a copy that cannot replace itself is replaced by hand.
pub const DOWNLOADS_URL: &str = "https://rustata.org/downloads";

/// Where problems are reported.
pub const ISSUES_URL: &str = "https://github.com/AIEconomist/rustata/issues";
/// Another update address, for trying a release before everyone gets it.
pub const UPDATE_URL_ENV: &str = "RUSTATA_UPDATE_URL";
/// `0`, `false`, `off` or `no` turns updates off, checks from the menu included.
pub const UPDATES_ENV: &str = "RUSTATA_UPDATES";

/// The first check waits until the workbench is up.
pub const FIRST_CHECK_AFTER: Duration = Duration::from_secs(15);
pub const CHECK_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A download that receives nothing for this long has stalled.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const IDLE_POLL: Duration = Duration::from_millis(200);

const DOWNLOAD_FAILED: &str =
    "The update couldn’t be downloaded. Check your internet connection and try again.";
const PACKAGE_REFUSED: &str =
    "The update didn’t pass its security check, so it was thrown away. Try again later.";
const INSTALL_FAILED: &str =
    "Rustata couldn’t replace itself. Download the new version from rustata.org instead.";
/// Windows closes the session before it starts the installer, so that nothing is left behind when
/// this process ends. If the installer then doesn't start, the app opens again with a new session.
const INSTALLER_NOT_STARTED: &str = "Windows didn’t start the installer, so Rustata is still the \
     version you had. It will now open again. You can also download the new version from rustata.org.";
const STILL_RUNNING: &str = "A command is still running. Restart when it has finished.";
const NOT_READY: &str = "There is no downloaded update to install.";
/// The answer to a request that arrives while the app is being replaced.
pub const INSTALLING: &str = "Rustata is installing an update.";
/// How long a quit waits for the new version to be in place. Long enough to copy the app; short
/// enough that a macOS password prompt, which needs the thread that waits, doesn't hold it up.
const EXIT_WAIT: Duration = Duration::from_secs(10);

/// Why this copy never looks for updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatesOff {
    /// Not one of our packages: built from source, or run without its package.
    SourceBuild,
    /// `RUSTATA_UPDATES=0` or `RUSTATA_OFFLINE=1`.
    Environment,
}

/// What this copy of the app can do about a newer version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSupport {
    /// Download it and replace itself.
    Installs,
    /// Say that it exists; the user installs it.
    Announces,
    Off(UpdatesOff),
}

impl UpdateSupport {
    /// What the running copy can do.
    #[must_use]
    pub fn of_process() -> Self {
        let turned_off =
            crate::telemetry::env_disables_telemetry(std::env::var(UPDATES_ENV).ok().as_deref())
                || rustata_kernel::session::env_offline_enabled();
        if turned_off {
            return Self::Off(UpdatesOff::Environment);
        }
        Self::of_package(
            bundle_type(),
            std::env::current_exe().ok().as_deref(),
            std::env::var_os("APPIMAGE").as_deref(),
            endpoint_from_env().is_some(),
        )
    }

    /// What a copy packaged as `package`, running from `executable`, can do. `appimage` is the
    /// `APPIMAGE` variable an AppImage's own launcher sets; `trial` says that this copy asks
    /// another address than ours ([`UPDATE_URL_ENV`]).
    #[must_use]
    pub fn of_package(
        package: Option<BundleType>,
        executable: Option<&Path>,
        appimage: Option<&OsStr>,
        trial: bool,
    ) -> Self {
        match package {
            // Tauri answers `App` for every macOS build, so look for the bundle itself.
            Some(BundleType::App) => match executable.and_then(app_bundle) {
                None => Self::Off(UpdatesOff::SourceBuild),
                // Opened from the disk image, or moved aside by Gatekeeper: both are read-only.
                Some(bundle) if read_only_place(bundle) => Self::Announces,
                Some(_) => Self::Installs,
            },
            // Never tried on a real Windows computer: only a trial replaces the app there.
            Some(BundleType::Msi | BundleType::Nsis) if trial => Self::Installs,
            Some(BundleType::AppImage) if appimage.is_some_and(|path| !path.is_empty()) => {
                Self::Installs
            }
            Some(_) => Self::Announces,
            None => Self::Off(UpdatesOff::SourceBuild),
        }
    }
}

/// The `.app` folder `executable` lies in.
fn app_bundle(executable: &Path) -> Option<&Path> {
    executable
        .ancestors()
        .find(|dir| dir.extension() == Some(OsStr::new("app")))
}

fn read_only_place(bundle: &Path) -> bool {
    bundle.starts_with("/Volumes")
        || bundle
            .components()
            .any(|part| part.as_os_str() == "AppTranslocation")
}

/// Where the update is on its way into the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdatePhase {
    /// Nothing newer is known.
    #[default]
    None,
    Available,
    Downloading,
    /// Downloaded and verified; installed on restart.
    Ready,
    Installing,
}

/// What the workbench shows about updates (`rustata_update_state`, [`UPDATE_EVENT`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSnapshot {
    pub phase: UpdatePhase,
    /// The newer version, in every phase but `none`.
    pub version: Option<String>,
    /// The running version.
    pub current: String,
    /// Share downloaded, while downloading and when the size is known.
    pub percent: Option<u8>,
    /// False when this copy cannot replace itself: the button opens the downloads page.
    pub installs: bool,
    /// Why the last download or installation did not finish.
    pub error: Option<String>,
    /// Whether the app looks for updates on its own.
    pub automatic: bool,
    /// Why this copy never looks for updates, so that `automatic` cannot be turned on.
    pub off: Option<String>,
}

#[derive(Default)]
struct Progress {
    phase: UpdatePhase,
    version: Option<String>,
    percent: Option<u8>,
    error: Option<String>,
    /// Replacing the app failed once: from then on the button opens the downloads page.
    install_failed: bool,
    package: Option<Package>,
}

/// A downloaded, verified update.
#[derive(Clone)]
struct Package {
    update: Update,
    bytes: Arc<Vec<u8>>,
}

impl Progress {
    /// A check found `version`. An update already on its way is left alone.
    fn found(&mut self, version: &str) {
        if matches!(self.phase, UpdatePhase::None | UpdatePhase::Available) {
            if self.version.as_deref() != Some(version) {
                self.error = None;
            }
            self.phase = UpdatePhase::Available;
            self.version = Some(version.to_string());
        }
    }

    /// A check found nothing newer: an update that was withdrawn is no longer offered.
    fn found_nothing(&mut self) {
        if matches!(self.phase, UpdatePhase::None | UpdatePhase::Available) {
            self.phase = UpdatePhase::None;
            self.version = None;
            self.error = None;
        }
    }

    /// Take the update for downloading. False when one is on its way, or none is known.
    fn start_download(&mut self) -> bool {
        if self.phase != UpdatePhase::Available {
            return false;
        }
        self.phase = UpdatePhase::Downloading;
        self.percent = None;
        self.error = None;
        true
    }

    /// Record how much arrived. True when that changes what is shown.
    fn received(&mut self, so_far: u64, total: Option<u64>) -> bool {
        let percent = total
            .filter(|total| *total > 0)
            .map(|total| (so_far.min(total) * 100 / total) as u8);
        if self.phase != UpdatePhase::Downloading || percent == self.percent {
            return false;
        }
        self.percent = percent;
        true
    }

    fn downloaded(&mut self, package: Package) {
        self.phase = UpdatePhase::Ready;
        self.version = Some(package.update.version.clone());
        self.percent = None;
        self.package = Some(package);
    }

    fn download_failed(&mut self, reason: &str) {
        self.phase = UpdatePhase::Available;
        self.percent = None;
        self.error = Some(reason.to_string());
    }

    /// Take the downloaded package for installing.
    fn start_install(&mut self) -> Option<Package> {
        if self.phase != UpdatePhase::Ready {
            return None;
        }
        let package = self.package.clone()?;
        self.phase = UpdatePhase::Installing;
        Some(package)
    }

    /// Something runs after all: the update stays downloaded.
    fn postpone_install(&mut self) {
        self.phase = UpdatePhase::Ready;
    }

    fn install_failed(&mut self) {
        self.phase = UpdatePhase::Available;
        self.error = Some(INSTALL_FAILED.to_string());
        self.install_failed = true;
        self.package = None;
    }
}

/// What is kept between launches.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Settings {
    automatic: bool,
}

/// How the app looks for updates.
#[derive(Debug, Clone)]
pub struct UpdateOptions {
    pub support: UpdateSupport,
    /// Where the setting is kept (`None`: in memory only).
    pub settings: Option<PathBuf>,
    /// The update address, instead of the one in `tauri.conf.json`.
    pub endpoint: Option<Url>,
    /// The key updates are signed with, instead of the one in `tauri.conf.json`.
    pub pubkey: Option<String>,
    /// The file an update replaces, instead of the running app.
    pub executable: Option<PathBuf>,
}

impl UpdateOptions {
    /// Never look for updates (tests and embedders).
    #[must_use]
    pub const fn off() -> Self {
        Self {
            support: UpdateSupport::Off(UpdatesOff::SourceBuild),
            settings: None,
            endpoint: None,
            pubkey: None,
            executable: None,
        }
    }

    /// The running copy: its package, its settings folder, and [`UPDATE_URL_ENV`].
    #[must_use]
    pub fn from_process() -> Self {
        Self {
            support: UpdateSupport::of_process(),
            settings: crate::telemetry::config_dir().map(|dir| dir.join("updates.json")),
            endpoint: endpoint_from_env(),
            ..Self::off()
        }
    }
}

/// The update address in [`UPDATE_URL_ENV`].
fn endpoint_from_env() -> Option<Url> {
    std::env::var(UPDATE_URL_ENV)
        .ok()
        .and_then(|raw| endpoint_override(&raw))
}

/// An `https://` update address from the environment. Signatures are checked whatever it is.
fn endpoint_override(raw: &str) -> Option<Url> {
    Url::parse(raw.trim())
        .ok()
        .filter(|url| url.scheme() == "https")
}

enum Wake {
    /// Check now.
    Check,
    Stop,
}

/// A check, a download or an installation that did not work, for the log on stderr.
pub type UpdateError = tauri_plugin_updater::Error;

/// Why [`DesktopUpdates::install`] did not install the update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotInstalled {
    /// Said to the user; the app goes on as before.
    Refused(&'static str),
    /// The session was closed for an installer that did not start: the app has to open again.
    SessionClosed,
}

/// Looks for updates, downloads them and keeps what the workbench shows about them.
pub struct DesktopUpdates {
    options: UpdateOptions,
    automatic: Mutex<bool>,
    progress: Mutex<Progress>,
    /// The app's files are being replaced right now.
    replacing: AtomicBool,
    /// The session was closed so that the Windows installer can take over.
    closed_for_installer: AtomicBool,
    wake: Mutex<Option<Sender<Wake>>>,
    checks: Mutex<Option<JoinHandle<()>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DesktopUpdates {
    #[must_use]
    pub fn new(options: UpdateOptions) -> Self {
        let automatic = options
            .settings
            .as_deref()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .is_none_or(|settings| settings.automatic);
        Self {
            options,
            automatic: Mutex::new(automatic),
            progress: Mutex::new(Progress::default()),
            replacing: AtomicBool::new(false),
            closed_for_installer: AtomicBool::new(false),
            wake: Mutex::new(None),
            checks: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn support(&self) -> UpdateSupport {
        self.options.support
    }

    /// Whether the app looks for updates on its own.
    #[must_use]
    pub fn automatic(&self) -> bool {
        !matches!(self.options.support, UpdateSupport::Off(_)) && *lock(&self.automatic)
    }

    /// Turn the checks nobody asked for on or off, and remember it.
    pub fn set_automatic(&self, automatic: bool) {
        *lock(&self.automatic) = automatic;
        if let Some(path) = self.options.settings.as_deref()
            && let Err(err) = save_settings(path, Settings { automatic })
        {
            eprintln!("rustata-app: cannot save the update setting: {err}");
        }
        if automatic && let Some(wake) = &*lock(&self.wake) {
            let _ = wake.send(Wake::Check);
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> UpdateSnapshot {
        let progress = lock(&self.progress);
        UpdateSnapshot {
            phase: progress.phase,
            version: progress.version.clone(),
            current: env!("CARGO_PKG_VERSION").to_string(),
            percent: progress.percent,
            installs: self.options.support == UpdateSupport::Installs && !progress.install_failed,
            error: progress.error.clone(),
            automatic: self.automatic(),
            off: match self.options.support {
                UpdateSupport::Off(reason) => Some(off_message(reason).to_string()),
                UpdateSupport::Installs | UpdateSupport::Announces => None,
            },
        }
    }

    /// Whether an update is being installed, up to the restart. Nothing new may start then.
    #[must_use]
    pub fn installing(&self) -> bool {
        lock(&self.progress).phase == UpdatePhase::Installing
    }

    /// Whether the app may close now, for `code` of `RunEvent::ExitRequested`. Closing while the
    /// files are being replaced would leave half an app behind.
    #[must_use]
    pub fn may_exit(&self, code: Option<i32>) -> bool {
        code == Some(tauri::RESTART_EXIT_CODE) || !self.installing()
    }

    /// The process is about to end, asked or not (Quit in the macOS Dock and logging out cannot
    /// be refused): let a replacement under way finish first.
    pub fn finish_replacing(&self) {
        let started = Instant::now();
        while self.replacing.load(Ordering::SeqCst) && started.elapsed() < EXIT_WAIT {
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Change the progress, and tell the workbench when that changes what it shows.
    fn change<T>(&self, sink: &dyn EventSink, change: impl FnOnce(&mut Progress) -> T) -> T {
        let before = self.snapshot();
        let result = change(&mut lock(&self.progress));
        let after = self.snapshot();
        if after != before {
            sink.emit_json(UPDATE_EVENT, json!(after));
        }
        result
    }

    /// Ask whether a newer version exists, and offer it.
    pub async fn check<R: Runtime>(
        &self,
        app: &AppHandle<R>,
    ) -> Result<UpdateSnapshot, UpdateError> {
        let found = self.ask(app).await?;
        self.change(app, |progress| match &found {
            Some(update) => progress.found(&update.version),
            None => progress.found_nothing(),
        });
        Ok(self.snapshot())
    }

    async fn ask<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Option<Update>, UpdateError> {
        let mut updater = app
            .updater_builder()
            .timeout(CHECK_TIMEOUT)
            .configure_client(|client| {
                client
                    .connect_timeout(CONNECT_TIMEOUT)
                    .read_timeout(READ_TIMEOUT)
            });
        if let Some(endpoint) = &self.options.endpoint {
            updater = updater.endpoints(vec![endpoint.clone()])?;
        }
        if let Some(pubkey) = &self.options.pubkey {
            updater = updater.pubkey(pubkey);
        }
        if let Some(executable) = &self.options.executable {
            updater = updater.executable_path(executable);
        }
        let handle = app.clone();
        // Windows: the installer starts and this process ends without `RunEvent::Exit`. The window
        // stays: the installer may not start (blocked by a policy, say), and then we say so in it.
        updater = updater.on_before_exit(move || {
            if let Some(state) = handle.try_state::<DesktopState>() {
                state.close_for_installer();
            }
        });
        updater.build()?.check().await
    }

    /// Download the offered update. The address is asked for again first: download links expire
    /// after a few minutes, and the update may have been withdrawn or followed by a newer one.
    pub async fn download<R: Runtime>(&self, app: &AppHandle<R>) -> UpdateSnapshot {
        if !self.change(app, Progress::start_download) {
            return self.snapshot();
        }
        match self.fetch(app).await {
            Ok(Some(package)) => self.change(app, |progress| progress.downloaded(package)),
            Ok(None) => self.change(app, |progress| {
                progress.phase = UpdatePhase::Available;
                progress.found_nothing();
            }),
            Err(err) => {
                eprintln!("rustata-app: cannot download the update: {err}");
                self.change(app, |progress| {
                    progress.download_failed(failure_reason(&err))
                });
            }
        }
        self.snapshot()
    }

    async fn fetch<R: Runtime>(&self, app: &AppHandle<R>) -> Result<Option<Package>, UpdateError> {
        let Some(update) = self.ask(app).await? else {
            return Ok(None);
        };
        let mut so_far = 0u64;
        // `download` checks the signature, and that it was made for this version.
        let bytes = update
            .download(
                |chunk, total| {
                    so_far += chunk as u64;
                    let changed = lock(&self.progress).received(so_far, total);
                    if changed {
                        app.emit_json(UPDATE_EVENT, json!(self.snapshot()));
                    }
                },
                || {},
            )
            .await?;
        Ok(Some(Package {
            update,
            bytes: Arc::new(bytes),
        }))
    }

    /// Replace the app with the downloaded update. On Windows the installer takes over and this
    /// process ends here; elsewhere the caller restarts the app.
    pub async fn install<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        busy: impl Fn() -> bool,
    ) -> Result<(), NotInstalled> {
        if busy() {
            return Err(NotInstalled::Refused(STILL_RUNNING));
        }
        let Some(package) = self.change(app, Progress::start_install) else {
            return Err(NotInstalled::Refused(NOT_READY));
        };
        // From here on nothing new starts (`rustata_rpc`). A command that slipped in just before
        // is not cut off.
        if busy() {
            self.change(app, Progress::postpone_install);
            return Err(NotInstalled::Refused(STILL_RUNNING));
        }
        self.replacing.store(true, Ordering::SeqCst);
        let installed = tauri::async_runtime::spawn_blocking(move || {
            package.update.install(package.bytes.as_slice())
        })
        .await;
        self.replacing.store(false, Ordering::SeqCst);
        let failure = match installed {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(err)) => err.to_string(),
            Err(err) => err.to_string(),
        };
        eprintln!("rustata-app: cannot install the update: {failure}");
        if self.closed_for_installer.load(Ordering::SeqCst) {
            // Still "installing" for the workbench: it has no session to go back to.
            return Err(NotInstalled::SessionClosed);
        }
        self.change(app, Progress::install_failed);
        Err(NotInstalled::Refused(INSTALL_FAILED))
    }

    /// The session is being closed for the installer ([`DesktopState::close_for_installer`]).
    pub(crate) fn closing_for_installer(&self) {
        self.closed_for_installer.store(true, Ordering::SeqCst);
    }

    /// Check shortly after launch, then every [`CHECK_EVERY`], while the setting is on.
    pub fn start_checks<R: Runtime>(self: &Arc<Self>, app: &AppHandle<R>) {
        if matches!(self.options.support, UpdateSupport::Off(_)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let updates = Arc::clone(self);
        let app = app.clone();
        let thread = thread::Builder::new()
            .name("rustata-updates".into())
            .spawn(move || {
                let mut wait = FIRST_CHECK_AFTER;
                loop {
                    match rx.recv_timeout(wait) {
                        Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                        Ok(Wake::Check) | Err(RecvTimeoutError::Timeout) => {}
                    }
                    wait = CHECK_EVERY;
                    // Offline, or the site is down: nobody asked, so say nothing and try later.
                    if updates.automatic() {
                        let _ = tauri::async_runtime::block_on(updates.check(&app));
                    }
                }
            });
        match thread {
            Ok(thread) => {
                *lock(&self.wake) = Some(tx);
                *lock(&self.checks) = Some(thread);
            }
            Err(err) => eprintln!("rustata-app: cannot look for updates: {err}"),
        }
    }

    /// Stop looking for updates. A check under way is not waited for: it ends with the process.
    pub fn stop(&self) {
        if let Some(wake) = lock(&self.wake).take() {
            let _ = wake.send(Wake::Stop);
        }
        drop(lock(&self.checks).take());
    }
}

/// What to say about a failed download: the connection broke, or we refused what arrived.
fn failure_reason(err: &UpdateError) -> &'static str {
    match err {
        UpdateError::Reqwest(_) | UpdateError::Network(_) | UpdateError::ReleaseNotFound => {
            DOWNLOAD_FAILED
        }
        _ => PACKAGE_REFUSED,
    }
}

fn save_settings(path: &Path, settings: Settings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(&settings)?)
}

/// Open `url` in the user's browser.
fn open_page(url: &str) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(target_os = "windows") {
        Command::new("explorer")
    } else {
        Command::new("xdg-open")
    };
    #[cfg(target_os = "linux")]
    crate::terminal::outside_appimage(&mut command);
    let mut child = command.arg(url).spawn()?;
    // Reap it whenever it ends; `xdg-open` may live as long as the browser it starts.
    thread::spawn(move || child.wait());
    Ok(())
}

/// Open `url` in the user's browser, or name it where no browser can be started.
pub fn open_page_or_tell<R: Runtime>(app: &AppHandle<R>, url: &str) {
    if open_page(url).is_err() {
        let message = format!("Open {url} in your browser.");
        dialog(app, message, MessageDialogKind::Info)
            .title("Open in Browser")
            .show(|_| {});
    }
}

// --- commands ------------------------------------------------------------------------------------

/// `invoke("rustata_update_state")`: what to show about updates.
#[tauri::command]
pub fn rustata_update_state(desktop: State<'_, DesktopState>) -> UpdateSnapshot {
    desktop.updates().snapshot()
}

/// `invoke("rustata_update_start")`: download the offered update; the promise settles when it is
/// ready or failed. A copy that cannot replace itself opens the downloads page instead.
#[tauri::command]
pub async fn rustata_update_start<R: Runtime>(
    app: AppHandle<R>,
    desktop: State<'_, DesktopState>,
) -> Result<UpdateSnapshot, String> {
    let updates = Arc::clone(desktop.updates());
    let shown = updates.snapshot();
    if shown.phase == UpdatePhase::None {
        return Ok(shown);
    }
    if !shown.installs {
        open_page(DOWNLOADS_URL).map_err(|_| format!("Open {DOWNLOADS_URL} in your browser."))?;
        return Ok(shown);
    }
    Ok(updates.download(&app).await)
}

/// `invoke("rustata_update_restart")`: install the downloaded update and start the new version.
/// Refused while a command runs. The webview has settled unsaved changes before it asks. When the
/// Windows installer does not start, the app says so and opens again as it was.
#[tauri::command]
pub async fn rustata_update_restart<R: Runtime>(
    app: AppHandle<R>,
    desktop: State<'_, DesktopState>,
) -> Result<(), String> {
    let updates = Arc::clone(desktop.updates());
    let session = Arc::clone(desktop.session());
    let blocked = match updates.install(&app, || session.is_busy()).await {
        Ok(()) => false,
        Err(NotInstalled::Refused(reason)) => return Err(reason.to_string()),
        Err(NotInstalled::SessionClosed) => true,
    };
    thread::spawn(move || {
        if blocked {
            dialog(&app, INSTALLER_NOT_STARTED, MessageDialogKind::Error)
                .title("Rustata wasn’t updated")
                .blocking_show();
        }
        // A file handed over while the app was being replaced is still being taken in.
        while session.is_busy() {
            thread::sleep(IDLE_POLL);
        }
        app.request_restart();
    });
    Ok(())
}

/// `invoke("rustata_update_automatic", { automatic })`: look for updates every few hours, or only
/// when asked from the menu.
#[tauri::command]
pub fn rustata_update_automatic(
    desktop: State<'_, DesktopState>,
    automatic: bool,
) -> UpdateSnapshot {
    desktop.updates().set_automatic(automatic);
    desktop.updates().snapshot()
}

// --- the menu ------------------------------------------------------------------------------------

/// "Check for Updates…": check now and answer in a dialog, whatever the answer is.
pub fn check_from_menu<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    thread::spawn(move || {
        let Some(state) = app.try_state::<DesktopState>() else {
            return;
        };
        let updates = Arc::clone(state.updates());
        if let UpdateSupport::Off(reason) = updates.support() {
            tell(&app, off_message(reason), MessageDialogKind::Info);
            return;
        }
        // Already on its way: a check would change nothing, and could only fail.
        let shown = updates.snapshot();
        if !matches!(shown.phase, UpdatePhase::None | UpdatePhase::Available) {
            tell(&app, check_message(&shown), MessageDialogKind::Info);
            return;
        }
        let Ok(found) = tauri::async_runtime::block_on(updates.check(&app)) else {
            let message =
                "Couldn’t check for updates. Check your internet connection and try again.";
            tell(&app, message, MessageDialogKind::Error);
            return;
        };
        let message = check_message(&found);
        if found.phase != UpdatePhase::Available {
            tell(&app, message, MessageDialogKind::Info);
            return;
        }
        let accept = if found.installs {
            "Download Update"
        } else {
            "Open Downloads Page"
        };
        let mut dialog = app
            .dialog()
            .message(message)
            .title("Check for Updates")
            .buttons(MessageDialogButtons::OkCancelCustom(
                accept.to_string(),
                "Not Now".to_string(),
            ));
        if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
            dialog = dialog.parent(&window);
        }
        let handle = app.clone();
        dialog.show(move |accepted| {
            if !accepted {
                return;
            }
            if found.installs {
                tauri::async_runtime::spawn(async move {
                    updates.download(&handle).await;
                });
            } else {
                open_page_or_tell(&handle, DOWNLOADS_URL);
            }
        });
    });
}

fn off_message(reason: UpdatesOff) -> &'static str {
    match reason {
        UpdatesOff::SourceBuild => {
            "This copy of Rustata was built from source, so it doesn’t update itself."
        }
        UpdatesOff::Environment => {
            "Updates are turned off on this computer: RUSTATA_UPDATES or RUSTATA_OFFLINE is set."
        }
    }
}

/// The answer to "Check for Updates…".
fn check_message(found: &UpdateSnapshot) -> String {
    let version = found.version.as_deref().unwrap_or_default();
    let current = &found.current;
    match found.phase {
        UpdatePhase::None => {
            format!("You’re up to date. Rustata {current} is the newest version.")
        }
        UpdatePhase::Available => {
            format!("Rustata {version} is available. You have {current}.")
        }
        UpdatePhase::Downloading => format!("Rustata {version} is downloading."),
        UpdatePhase::Ready => format!(
            "Rustata {version} is ready. Choose Restart to Update at the top of the window."
        ),
        UpdatePhase::Installing => format!("Rustata {version} is being installed."),
    }
}

fn tell<R: Runtime>(app: &AppHandle<R>, message: impl Into<String>, kind: MessageDialogKind) {
    dialog(app, message, kind)
        .title("Check for Updates")
        .show(|_| {});
}

/// A dialog of the system over the main window.
pub(crate) fn dialog<R: Runtime>(
    app: &AppHandle<R>,
    message: impl Into<String>,
    kind: MessageDialogKind,
) -> MessageDialogBuilder<R> {
    let dialog = app.dialog().message(message).kind(kind);
    match app.get_webview_window(MAIN_WINDOW) {
        Some(window) => dialog.parent(&window),
        None => dialog,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_the_process_waits_until_the_app_is_replaced() {
        let updates = Arc::new(DesktopUpdates::new(UpdateOptions::off()));
        updates.replacing.store(true, Ordering::SeqCst);
        let installer = Arc::clone(&updates);
        let started = Instant::now();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            installer.replacing.store(false, Ordering::SeqCst);
        });
        updates.finish_replacing();
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(started.elapsed() < EXIT_WAIT);
        thread.join().unwrap();
    }

    fn support(package: Option<BundleType>, exe: &str, appimage: Option<&str>) -> UpdateSupport {
        UpdateSupport::of_package(
            package,
            Some(Path::new(exe)),
            appimage.map(OsStr::new),
            false,
        )
    }

    #[test]
    fn a_copy_replaces_itself_only_where_it_can() {
        let off = UpdateSupport::Off(UpdatesOff::SourceBuild);
        let mac = "Rustata.app/Contents/MacOS/rustata-app";
        for (exe, expected) in [
            (format!("/Applications/{mac}"), UpdateSupport::Installs),
            (format!("/Users/a/Apps/{mac}"), UpdateSupport::Installs),
            (format!("/Volumes/Rustata/{mac}"), UpdateSupport::Announces),
            (
                format!("/private/var/folders/x/AppTranslocation/1B/d/{mac}"),
                UpdateSupport::Announces,
            ),
            ("/src/target/release/rustata-app".to_string(), off),
        ] {
            assert_eq!(
                support(Some(BundleType::App), &exe, None),
                expected,
                "{exe}"
            );
        }
        let linux = "/usr/bin/rustata-app";
        let appimage = Some("/home/a/Rustata.AppImage");
        assert_eq!(
            support(Some(BundleType::AppImage), linux, appimage),
            UpdateSupport::Installs
        );
        // Unpacked with --appimage-extract, there is no AppImage file to replace.
        for missing in [None, Some("")] {
            assert_eq!(
                support(Some(BundleType::AppImage), linux, missing),
                UpdateSupport::Announces
            );
        }
        // The package manager owns a .deb, also when an AppImage started this process.
        assert_eq!(
            support(Some(BundleType::Deb), linux, appimage),
            UpdateSupport::Announces
        );
        // Windows only announces, unless someone tries an update from another address.
        let windows = Path::new(r"C:\Program Files\Rustata\rustata-app.exe");
        for (trial, expected) in [
            (false, UpdateSupport::Announces),
            (true, UpdateSupport::Installs),
        ] {
            let msi = Some(BundleType::Msi);
            assert_eq!(
                UpdateSupport::of_package(msi, Some(windows), None, trial),
                expected
            );
        }
        // A trial doesn't make a copy replace itself where it can't.
        let deb = Some(BundleType::Deb);
        assert_eq!(
            UpdateSupport::of_package(deb, Some(Path::new(linux)), None, true),
            UpdateSupport::Announces
        );
        assert_eq!(support(None, linux, appimage), off);
    }

    #[test]
    fn only_https_addresses_replace_the_built_in_one() {
        assert!(endpoint_override(" https://example.org/u/{{target}} ").is_some());
        for refused in [
            "http://example.org/u",
            "file:///tmp/u.json",
            "example.org",
            "",
        ] {
            assert!(endpoint_override(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn checks_offer_and_withdraw_an_update_but_never_disturb_one_on_its_way() {
        let mut progress = Progress::default();
        assert!(!progress.start_download(), "nothing to download yet");
        progress.found("1.0.1");
        assert_eq!(progress.phase, UpdatePhase::Available);
        progress.found_nothing();
        assert_eq!(
            (progress.phase, progress.version.as_deref()),
            (UpdatePhase::None, None)
        );

        progress.found("1.0.1");
        assert!(progress.start_download());
        assert!(!progress.start_download(), "one download at a time");
        progress.found("1.0.2");
        progress.found_nothing();
        assert_eq!(progress.phase, UpdatePhase::Downloading);
        assert_eq!(progress.version.as_deref(), Some("1.0.1"));
        assert!(progress.start_install().is_none(), "not downloaded yet");

        progress.download_failed(DOWNLOAD_FAILED);
        assert_eq!(progress.phase, UpdatePhase::Available);
        assert_eq!(progress.error.as_deref(), Some(DOWNLOAD_FAILED));
        // The reason stays until the user tries again or another version comes.
        progress.found("1.0.1");
        assert!(progress.error.is_some());
        progress.found("1.0.2");
        assert!(progress.error.is_none());
    }

    #[test]
    fn progress_is_told_once_per_percent() {
        let mut progress = Progress::default();
        progress.found("1.0.1");
        progress.start_download();
        let shown: Vec<Option<u8>> = (1..=1000)
            .filter_map(|part| {
                progress
                    .received(part, Some(1000))
                    .then_some(progress.percent)
            })
            .collect();
        assert_eq!(shown, (0..=100).map(Some).collect::<Vec<_>>());
        assert!(!progress.received(2000, Some(1000)), "never above 100");
        assert!(progress.received(1, None), "a size that went missing");
        assert_eq!(progress.percent, None);
        assert!(!progress.received(2, Some(0)));
    }

    #[test]
    fn the_setting_is_remembered_and_off_copies_never_check() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/updates.json");
        let options = |support| UpdateOptions {
            support,
            settings: Some(path.clone()),
            ..UpdateOptions::off()
        };
        let updates = DesktopUpdates::new(options(UpdateSupport::Installs));
        assert!(updates.automatic(), "on until turned off");
        updates.set_automatic(false);
        assert!(!DesktopUpdates::new(options(UpdateSupport::Installs)).automatic());
        updates.set_automatic(true);
        assert!(DesktopUpdates::new(options(UpdateSupport::Announces)).automatic());
        for reason in [UpdatesOff::SourceBuild, UpdatesOff::Environment] {
            let off = DesktopUpdates::new(options(UpdateSupport::Off(reason))).snapshot();
            assert!(!off.automatic);
            assert_eq!(off.off.as_deref(), Some(off_message(reason)));
        }
        fs::write(&path, "not json").unwrap();
        assert!(DesktopUpdates::new(options(UpdateSupport::Installs)).automatic());
    }

    #[test]
    fn a_failed_installation_sends_the_user_to_the_downloads_page() {
        let updates = DesktopUpdates::new(UpdateOptions {
            support: UpdateSupport::Installs,
            ..UpdateOptions::off()
        });
        lock(&updates.progress).found("9.9.9");
        assert!(updates.snapshot().installs);
        lock(&updates.progress).install_failed();
        let shown = updates.snapshot();
        assert_eq!(shown.phase, UpdatePhase::Available);
        assert!(!shown.installs);
        assert_eq!(shown.error.as_deref(), Some(INSTALL_FAILED));
    }

    #[test]
    fn the_menu_answers_in_every_phase() {
        let mut shown = DesktopUpdates::new(UpdateOptions::off()).snapshot();
        assert!(check_message(&shown).contains("up to date"));
        shown.version = Some("9.9.9".into());
        for phase in [
            UpdatePhase::Available,
            UpdatePhase::Downloading,
            UpdatePhase::Ready,
            UpdatePhase::Installing,
        ] {
            shown.phase = phase;
            assert!(check_message(&shown).contains("9.9.9"), "{phase:?}");
        }
    }
}
