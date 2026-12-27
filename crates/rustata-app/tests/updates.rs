//! Updating the app, against a local update server and a signed package.
//!
//! The package's signature was made once with a throwaway key (`fixtures/update/`), for version
//! 99.0.0. The app under test trusts that key instead of the release key; everything else,
//! `requireSignedVersion` included, is the real `tauri.conf.json`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rustata_app::commands::{DesktopConfig, DesktopState, RPC_COMMAND, TelemetryConfigStorage};
use rustata_app::update::{
    DesktopUpdates, INSTALLING, NotInstalled, UPDATE_AUTOMATIC_COMMAND, UPDATE_EVENT,
    UPDATE_RESTART_COMMAND, UPDATE_START_COMMAND, UPDATE_STATE_COMMAND, UpdateOptions, UpdatePhase,
    UpdateSnapshot, UpdateSupport,
};
use rustata_kernel::session::AdoSysdirs;
use serde_json::{Value, json};
use tauri::async_runtime::block_on;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

const SIGNED_VERSION: &str = "99.0.0";

/// The signed bytes: an ELF magic number, as an AppImage starts with, and a pattern.
fn package() -> Vec<u8> {
    let mut bytes = b"\x7fELF".to_vec();
    bytes.extend((0..300_000u32).map(|i| (i * 7 % 251) as u8));
    bytes
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/update")
        .join(name);
    fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
        .trim()
        .to_string()
}

/// What the update server answers.
#[derive(Clone)]
struct Release {
    /// The announced version; `None` answers `204 No Content`.
    version: Option<&'static str>,
    /// Empty: the package cannot be downloaded.
    package: Vec<u8>,
}

struct Server {
    address: SocketAddr,
    release: Arc<Mutex<Release>>,
    /// The paths asked for, in order.
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(version: Option<&'static str>, package: Vec<u8>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let release = Arc::new(Mutex::new(Release { version, package }));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (shared, log) = (Arc::clone(&release), Arc::clone(&asked));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let release = shared.lock().unwrap().clone();
                answer(stream, address, &release, &log);
            }
        });
        Self {
            address,
            release,
            asked,
        }
    }

    fn announce(&self, version: Option<&'static str>) {
        self.release.lock().unwrap().version = version;
    }
}

fn answer(mut stream: TcpStream, address: SocketAddr, release: &Release, log: &Mutex<Vec<String>>) {
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    let request = lines.next().unwrap().unwrap();
    while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
    let path = request.split(' ').nth(1).unwrap().to_string();
    let (status, body) = if path == "/package" && release.package.is_empty() {
        ("404 Not Found", Vec::new())
    } else if path == "/package" {
        ("200 OK", release.package.clone())
    } else if let Some(version) = release.version {
        let body = json!({
            "version": version,
            "url": format!("http://{address}/package"),
            "signature": fixture("package-99.0.0.sig"),
        });
        ("200 OK", body.to_string().into_bytes())
    } else {
        ("204 No Content", Vec::new())
    };
    log.lock().unwrap().push(path);
    // The client may hang up on a package it refuses.
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

struct Harness {
    app: App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
    server: Server,
    /// The file an update replaces.
    installed: PathBuf,
    events: Arc<Mutex<Vec<UpdateSnapshot>>>,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn start(server: Server) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("Rustata.AppImage");
        fs::write(&installed, "the old version").unwrap();
        let mut config = DesktopConfig::new(dir.path());
        config.ado_sysdirs = Some(AdoSysdirs::default());
        config.telemetry_storage = TelemetryConfigStorage::MemoryOnly;
        config.updates = UpdateOptions {
            support: UpdateSupport::Installs,
            endpoint: Some(
                format!(
                    "http://{}/{{{{target}}}}/{{{{arch}}}}/{{{{current_version}}}}",
                    server.address
                )
                .parse()
                .unwrap(),
            ),
            pubkey: Some(fixture("test-key.pub")),
            executable: Some(installed.clone()),
            settings: Some(dir.path().join("updates.json")),
        };
        let app = rustata_app::register_ipc(mock_builder())
            .plugin(tauri_plugin_updater::Builder::new().build())
            .manage(DesktopState::start(config).unwrap())
            .build(rustata_app::context())
            .unwrap();
        let window = match app.get_webview_window(rustata_app::MAIN_WINDOW) {
            Some(window) => window,
            None => {
                WebviewWindowBuilder::new(&app, rustata_app::MAIN_WINDOW, WebviewUrl::default())
                    .build()
                    .unwrap()
            }
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&events);
        app.listen_any(UPDATE_EVENT, move |event| {
            heard
                .lock()
                .unwrap()
                .push(serde_json::from_str(event.payload()).unwrap());
        });
        Self {
            app,
            window,
            server,
            installed,
            events,
            _dir: dir,
        }
    }

    fn updates(&self) -> Arc<DesktopUpdates> {
        Arc::clone(self.app.state::<DesktopState>().updates())
    }

    fn check(&self) -> UpdateSnapshot {
        block_on(self.updates().check(self.app.handle())).unwrap()
    }

    fn invoke(&self, cmd: &str) -> Result<Value, Value> {
        self.invoke_with(cmd, json!({}))
    }

    fn invoke_with(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        let url = if cfg!(windows) {
            "http://tauri.localhost"
        } else {
            "tauri://localhost"
        };
        get_ipc_response(
            &self.window,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: url.parse().unwrap(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|body| body.deserialize::<Value>().unwrap())
    }

    /// One request of the workbench to the session, and the answer.
    fn request(&self, method: &str, params: Value) -> Value {
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.invoke_with(RPC_COMMAND, json!({ "request": request }))
            .unwrap()
    }

    fn invoke_snapshot(&self, cmd: &str) -> UpdateSnapshot {
        serde_json::from_value(self.invoke(cmd).unwrap()).unwrap()
    }

    fn installed(&self) -> Vec<u8> {
        fs::read(&self.installed).unwrap()
    }
}

#[test]
fn an_update_is_offered_downloaded_and_installed() {
    let harness = Harness::start(Server::start(Some(SIGNED_VERSION), package()));
    assert_eq!(
        harness.invoke_snapshot(UPDATE_STATE_COMMAND).phase,
        UpdatePhase::None
    );
    // Without an offer there is nothing to download, and nobody is asked.
    assert_eq!(
        harness.invoke_snapshot(UPDATE_START_COMMAND).phase,
        UpdatePhase::None
    );
    assert!(harness.server.asked.lock().unwrap().is_empty());

    let offered = harness.check();
    assert_eq!(offered.phase, UpdatePhase::Available);
    assert_eq!(offered.version.as_deref(), Some(SIGNED_VERSION));
    assert_eq!(offered.current, env!("CARGO_PKG_VERSION"));
    assert!(offered.installs);
    // The question holds the platform and this version, and nothing else.
    let asked = harness.server.asked.lock().unwrap()[0].clone();
    let parts: Vec<&str> = asked.split('/').collect();
    assert_eq!(parts.len(), 4, "{asked}");
    assert!(
        ["linux", "darwin", "windows"].contains(&parts[1]),
        "{asked}"
    );
    assert_eq!(parts[2], std::env::consts::ARCH);
    assert_eq!(parts[3], env!("CARGO_PKG_VERSION"));

    // Not downloaded yet: a restart has nothing to install.
    assert!(harness.invoke(UPDATE_RESTART_COMMAND).is_err());

    let ready = harness.invoke_snapshot(UPDATE_START_COMMAND);
    assert_eq!(ready.phase, UpdatePhase::Ready);
    assert_eq!(ready.error, None);
    assert_eq!(
        harness.installed(),
        b"the old version",
        "not before a restart"
    );
    let events = harness.events.lock().unwrap().clone();
    let phases: Vec<UpdatePhase> = events.iter().map(|event| event.phase).collect();
    assert_eq!(phases.first(), Some(&UpdatePhase::Available));
    assert_eq!(phases.last(), Some(&UpdatePhase::Ready));
    let percents: Vec<u8> = events.iter().filter_map(|event| event.percent).collect();
    assert_eq!(percents.last(), Some(&100));
    assert!(percents.is_sorted());
    // A later check leaves the downloaded update alone, whatever it finds.
    harness.server.announce(None);
    assert_eq!(harness.check().phase, UpdatePhase::Ready);

    // Never while a command runs; the download is kept.
    let refused = block_on(harness.updates().install(harness.app.handle(), || true));
    assert!(refusal(refused).contains("still running"));
    assert_eq!(harness.updates().snapshot().phase, UpdatePhase::Ready);
    // Nor when the command slips in just before the installation starts.
    let asked = AtomicUsize::new(0);
    let slipped_in = || asked.fetch_add(1, Ordering::SeqCst) == 1;
    let refused = block_on(harness.updates().install(harness.app.handle(), slipped_in));
    assert!(refusal(refused).contains("still running"));
    assert_eq!(harness.updates().snapshot().phase, UpdatePhase::Ready);
    assert_eq!(harness.installed(), b"the old version");

    // The other systems replace an app bundle or start an installer.
    if cfg!(target_os = "linux") {
        block_on(harness.updates().install(harness.app.handle(), || false)).unwrap();
        assert_eq!(harness.installed(), package());
        assert_eq!(harness.updates().snapshot().phase, UpdatePhase::Installing);
        // Everything stands still until the restart: no new work, and no way out but that.
        let updates = harness.updates();
        assert!(!updates.may_exit(None) && !updates.may_exit(Some(0)));
        assert!(updates.may_exit(Some(tauri::RESTART_EXIT_CODE)));
        let answer = harness.request("session.eval", json!({ "code": "display 1" }));
        assert_eq!(answer["error"]["message"], INSTALLING, "{answer}");
        let answer = harness.request("session.info", json!({}));
        assert!(answer["error"].is_null(), "{answer}");
        // The files are in place, so ending the process waits for nothing.
        let started = Instant::now();
        updates.finish_replacing();
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}

fn refusal(answer: Result<(), NotInstalled>) -> &'static str {
    match answer {
        Err(NotInstalled::Refused(reason)) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_settings_turn_the_checks_off_and_on() {
    let harness = Harness::start(Server::start(None, package()));
    let shown = harness.invoke_snapshot(UPDATE_STATE_COMMAND);
    assert!(shown.automatic, "on until turned off");
    assert_eq!(shown.off, None);
    for automatic in [false, true] {
        let answer = harness
            .invoke_with(UPDATE_AUTOMATIC_COMMAND, json!({ "automatic": automatic }))
            .unwrap();
        assert_eq!(answer["automatic"], json!(automatic));
        assert_eq!(harness.updates().automatic(), automatic);
        // Remembered for the next launch.
        let kept = fs::read_to_string(harness.installed.with_file_name("updates.json")).unwrap();
        let kept: Value = serde_json::from_str(&kept).unwrap();
        assert_eq!(kept, json!({ "automatic": automatic }));
    }
    assert!(harness.invoke(UPDATE_AUTOMATIC_COMMAND).is_err());
}

#[test]
fn nothing_newer_is_not_an_update_and_a_withdrawn_one_goes_away() {
    let harness = Harness::start(Server::start(None, package()));
    assert_eq!(harness.check().phase, UpdatePhase::None);
    harness.server.announce(Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(harness.check().phase, UpdatePhase::None);
    harness.server.announce(Some("0.0.1"));
    assert_eq!(harness.check().phase, UpdatePhase::None);
    assert!(harness.events.lock().unwrap().is_empty());

    harness.server.announce(Some(SIGNED_VERSION));
    assert_eq!(harness.check().phase, UpdatePhase::Available);
    // Withdrawn between the offer and the click.
    harness.server.announce(None);
    let withdrawn = harness.invoke_snapshot(UPDATE_START_COMMAND);
    assert_eq!(withdrawn.phase, UpdatePhase::None);
    assert_eq!(withdrawn.error, None);
}

/// There is no update to install, the app stays as it is, and the user can try again.
fn assert_fails(server: Server, reason: &str) {
    let harness = Harness::start(server);
    assert_eq!(harness.check().phase, UpdatePhase::Available);
    let refused = harness.invoke_snapshot(UPDATE_START_COMMAND);
    assert_eq!(refused.phase, UpdatePhase::Available);
    let error = refused.error.unwrap();
    assert!(error.contains(reason), "{error}");
    assert!(harness.invoke(UPDATE_RESTART_COMMAND).is_err());
    assert_eq!(harness.installed(), b"the old version");
}

#[test]
fn a_download_that_does_not_arrive_can_be_tried_again() {
    assert_fails(
        Server::start(Some(SIGNED_VERSION), Vec::new()),
        "Check your internet connection",
    );
}

#[test]
fn a_changed_package_is_refused() {
    let mut changed = package();
    changed[1000] ^= 1;
    assert_fails(
        Server::start(Some(SIGNED_VERSION), changed),
        "security check",
    );
}

/// An older release, correctly signed, announced under a newer number.
#[test]
fn a_package_signed_for_another_version_is_refused() {
    assert_fails(Server::start(Some("99.0.1"), package()), "security check");
}

#[test]
fn a_package_the_release_key_did_not_sign_is_refused() {
    let server = Server::start(Some(SIGNED_VERSION), package());
    let harness = Harness::start(server);
    let updates = DesktopUpdates::new(UpdateOptions {
        support: UpdateSupport::Installs,
        endpoint: Some(
            format!("http://{}/any", harness.server.address)
                .parse()
                .unwrap(),
        ),
        executable: Some(harness.installed.clone()),
        ..UpdateOptions::off()
    });
    let handle = harness.app.handle();
    assert_eq!(
        block_on(updates.check(handle)).unwrap().phase,
        UpdatePhase::Available
    );
    let refused = block_on(updates.download(handle));
    assert_eq!(refused.phase, UpdatePhase::Available);
    assert!(refused.error.is_some());
}

#[test]
#[cfg(target_os = "linux")]
fn an_app_that_cannot_be_replaced_sends_the_user_to_the_downloads_page() {
    let harness = Harness::start(Server::start(Some(SIGNED_VERSION), package()));
    harness.check();
    assert_eq!(
        harness.invoke_snapshot(UPDATE_START_COMMAND).phase,
        UpdatePhase::Ready
    );
    fs::remove_file(&harness.installed).unwrap();
    let failed = block_on(harness.updates().install(harness.app.handle(), || false));
    assert!(refusal(failed).contains("rustata.org"));
    let shown = harness.updates().snapshot();
    assert_eq!(shown.phase, UpdatePhase::Available);
    assert!(!shown.installs);
    // The app goes on: it takes work again, and it can be closed.
    assert!(harness.updates().may_exit(None));
    let answer = harness.request("session.eval", json!({ "code": "display 1" }));
    assert!(answer["error"].is_null(), "{answer}");
}

/// Windows closes the session before it starts the installer. When that doesn't start, there is no
/// session to go back to: the app stays "installing" until it opens again.
#[test]
#[cfg(target_os = "linux")]
fn an_installer_that_does_not_start_opens_the_app_again() {
    let harness = Harness::start(Server::start(Some(SIGNED_VERSION), package()));
    harness.check();
    harness.invoke_snapshot(UPDATE_START_COMMAND);
    fs::remove_file(&harness.installed).unwrap();
    let state = harness.app.state::<DesktopState>();
    state.close_for_installer();
    assert!(state.session().is_closed());
    let failed = block_on(harness.updates().install(harness.app.handle(), || false));
    assert_eq!(failed, Err(NotInstalled::SessionClosed));
    let shown = harness.updates().snapshot();
    assert_eq!((shown.phase, shown.error), (UpdatePhase::Installing, None));
    assert!(harness.updates().may_exit(Some(tauri::RESTART_EXIT_CODE)));
    state.shutdown();
}
