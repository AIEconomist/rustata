//! Deserializes and executes every versioned wire fixture in `tests/protocol_fixtures/`
//! against a live [`ProtocolSession`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustata_kernel::PlotSpec;
use rustata_kernel::session::AdoSysdirs;
use rustata_protocol::fixture::match_value;
use rustata_protocol::rpc::parse_request_value;
use rustata_protocol::{EventKind, PROTOCOL_VERSION, ProtocolConfig, ProtocolSession, auth};
use serde::Deserialize;
use serde_json::{Map, Value};

const FIXTURE_VERSION: u64 = 1;

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/protocol_fixtures")
}

fn load(name: &str) -> Value {
    let path = fixtures_dir().join(name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("cannot read fixture {}: {err}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|err| panic!("fixture {name} is not valid JSON: {err}"))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    fixture_version: u64,
    protocol_version: String,
    description: String,
    matching: Map<String, Value>,
    fixtures: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestEntry {
    file: String,
    kind: String,
    covers: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    #[serde(default)]
    workspace_dirs: Vec<String>,
    #[serde(default)]
    workspace_files: Map<String, Value>,
    #[serde(default)]
    outside_files: Map<String, Value>,
    #[serde(default)]
    symlinks: Vec<Symlink>,
    #[serde(default)]
    eval: Vec<String>,
    #[serde(default)]
    plots: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Symlink {
    link: String,
    target: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    name: String,
    #[serde(default)]
    request: Option<Value>,
    #[serde(default)]
    raw: Option<String>,
    response: Value,
    #[serde(default)]
    cancel_after_ms: Option<u64>,
    #[serde(default)]
    cancel_response: Option<Value>,
    #[serde(default)]
    files_after: Map<String, Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RpcFixture {
    fixture_version: u64,
    protocol_version: String,
    name: String,
    description: String,
    #[serde(default)]
    setup: Setup,
    #[serde(default)]
    round_trip: Vec<Value>,
    steps: Vec<Step>,
}

struct Harness {
    session: ProtocolSession,
    workspace: tempfile::TempDir,
    outside: tempfile::TempDir,
}

impl Harness {
    fn workspace_path(&self) -> PathBuf {
        fs::canonicalize(self.workspace.path()).unwrap()
    }

    fn outside_path(&self) -> PathBuf {
        fs::canonicalize(self.outside.path()).unwrap()
    }

    fn substitute(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(
                text.replace("{workspace}", &self.workspace_path().display().to_string())
                    .replace("{outside}", &self.outside_path().display().to_string()),
            ),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.substitute(v)).collect()),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(k, v)| (k.clone(), self.substitute(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
}

fn write_tree(root: &Path, files: &Map<String, Value>) {
    for (rel, content) in files {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = content
            .as_str()
            .unwrap_or_else(|| panic!("file content for {rel} must be a string"));
        fs::write(&path, text).unwrap();
    }
}

fn start(setup: &Setup, fixture: &str) -> Harness {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    for dir in &setup.workspace_dirs {
        fs::create_dir_all(workspace.path().join(dir)).unwrap();
    }
    write_tree(workspace.path(), &setup.workspace_files);
    write_tree(outside.path(), &setup.outside_files);
    let mut config = ProtocolConfig::new(workspace.path());
    config.session_id = format!("fixture-{fixture}");
    config.ado_sysdirs = Some(AdoSysdirs::default());
    let session = ProtocolSession::start(config).expect("start protocol session");
    let harness = Harness {
        session,
        workspace,
        outside,
    };
    for link in &setup.symlinks {
        let target = harness.substitute(&Value::String(link.target.clone()));
        let path = harness.workspace_path().join(&link.link);
        #[cfg(unix)]
        std::os::unix::fs::symlink(target.as_str().unwrap(), &path).unwrap();
        #[cfg(windows)]
        {
            let raw = target.as_str().unwrap();
            let normalized = raw.strip_prefix(r"\\?\").unwrap_or(raw).replace('/', "\\");
            let target_path = PathBuf::from(&normalized);
            let resolved = if target_path.is_absolute() {
                target_path.clone()
            } else {
                path.parent().unwrap_or(Path::new(".")).join(&target_path)
            };
            if resolved.is_dir() {
                std::os::windows::fs::symlink_dir(&target_path, &path).unwrap();
            } else {
                std::os::windows::fs::symlink_file(&target_path, &path).unwrap();
            }
        }
        #[cfg(not(any(unix, windows)))]
        let _ = (target, path);
    }
    // All setup runs as ONE session task, so it publishes at most one `state_changed` event
    // (seq 1, request_id null) plus one `plot_added` event per setup plot.
    let codes = setup.eval.clone();
    let plots: Vec<PlotSpec> = setup
        .plots
        .iter()
        .map(|plot| {
            let plot: PlotSpec = serde_json::from_value(plot.clone())
                .unwrap_or_else(|err| panic!("{fixture}: setup plot does not deserialize: {err}"));
            plot.validate()
                .unwrap_or_else(|err| panic!("{fixture}: setup plot is invalid: {err}"));
            plot
        })
        .collect();
    let failures = harness
        .session
        .run_on_session(move |session| {
            // Setup output is not part of the fixture's event stream.
            let sink = session.output_sink().cloned();
            session.set_output_sink(None);
            let mut failures = Vec::new();
            for code in &codes {
                let rc = match session.eval(code) {
                    Ok(outcome) => outcome.rc,
                    Err(err) => err.rc(),
                };
                if rc != 0 {
                    failures.push(format!("{code:?} -> r({rc})"));
                }
            }
            for plot in plots {
                session.push_plot(plot);
            }
            session.set_output_sink(sink);
            failures
        })
        .unwrap();
    assert!(failures.is_empty(), "{fixture}: setup failed: {failures:?}");
    harness
}

fn run_rpc_fixture(name: &str) {
    let raw = load(name);
    let fixture: RpcFixture = serde_json::from_value(raw)
        .unwrap_or_else(|err| panic!("{name}: fixture does not match the runner schema: {err}"));
    assert_eq!(fixture.fixture_version, FIXTURE_VERSION, "{name}");
    assert_eq!(fixture.protocol_version, PROTOCOL_VERSION, "{name}");
    assert!(!fixture.description.is_empty(), "{name}: description");
    assert!(!fixture.steps.is_empty(), "{name}: no steps");
    for value in &fixture.round_trip {
        let plot: PlotSpec = serde_json::from_value(value.clone()).unwrap_or_else(|err| {
            panic!("{name}: round_trip PlotSpec does not deserialize: {err}")
        });
        plot.validate()
            .unwrap_or_else(|err| panic!("{name}: round_trip PlotSpec invalid: {err}"));
        let back = serde_json::to_value(&plot).unwrap();
        if let Err(diff) = match_value(value, &back) {
            panic!("{name}: PlotSpec does not round-trip exactly: {diff}");
        }
    }
    let harness = start(&fixture.setup, &fixture.name);
    let mut failures = Vec::new();
    for step in &fixture.steps {
        let actual = match (&step.request, &step.raw) {
            (Some(request), None) => {
                let request = harness.substitute(request);
                match step.cancel_after_ms {
                    None => harness.session.handle_value(request),
                    Some(delay) => {
                        let parsed = parse_request_value(request).expect("cancel step request");
                        let mut pending = harness.session.submit(parsed);
                        std::thread::sleep(Duration::from_millis(delay));
                        let cancel = harness.session.handle_value(serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": format!("cancel-{}", step.name),
                            "method": "session.cancel",
                        }));
                        if let Some(expected) = &step.cancel_response
                            && let Err(diff) = match_value(expected, &cancel)
                        {
                            failures.push(format!("{name} / {} (cancel): {diff}", step.name));
                        }
                        let response = pending
                            .wait_timeout(Duration::from_secs(120))
                            .expect("cancelled request did not finish within 120s");
                        response.to_value()
                    }
                }
            }
            (None, Some(raw)) => {
                serde_json::from_str(&harness.session.handle_json(raw)).expect("response JSON")
            }
            _ => panic!("{name} / {}: exactly one of request/raw", step.name),
        };
        if let Err(diff) = match_value(&step.response, &actual) {
            failures.push(format!(
                "{name} / {}: {diff}\n  actual: {}",
                step.name,
                serde_json::to_string(&actual).unwrap()
            ));
        }
        for (rel, expected) in &step.files_after {
            let path = harness.workspace_path().join(rel);
            let ok = match expected {
                Value::Bool(exists) => path.exists() == *exists,
                Value::String(content) => {
                    fs::read_to_string(&path).ok().as_deref() == Some(content)
                }
                other => panic!("{name}: files_after value {other} must be a bool or string"),
            };
            if !ok {
                failures.push(format!(
                    "{name} / {}: files_after {rel} != {expected}",
                    step.name
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "fixture failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn manifest_lists_every_fixture_exactly_once() {
    let manifest: Manifest =
        serde_json::from_value(load("manifest.json")).expect("manifest schema");
    assert_eq!(manifest.fixture_version, FIXTURE_VERSION);
    assert_eq!(manifest.protocol_version, PROTOCOL_VERSION);
    assert!(!manifest.description.is_empty());
    assert!(manifest.matching.contains_key("sentinels"));
    let listed: BTreeSet<String> = manifest.fixtures.iter().map(|f| f.file.clone()).collect();
    assert_eq!(
        listed.len(),
        manifest.fixtures.len(),
        "duplicate manifest entries"
    );
    let on_disk: BTreeSet<String> = fs::read_dir(fixtures_dir())
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            (name.ends_with(".json") && name != "manifest.json").then_some(name)
        })
        .collect();
    assert_eq!(listed, on_disk, "manifest and fixture files differ");
    for entry in &manifest.fixtures {
        assert!(
            matches!(entry.kind.as_str(), "rpc" | "auth_contract"),
            "{}: unknown kind {}",
            entry.file,
            entry.kind
        );
        assert!(!entry.covers.is_empty(), "{}: covers", entry.file);
    }
}

#[test]
fn auth_contract_matches_protocol_constants_and_probe_executes() {
    let contract = load("auth_contract.json");
    assert_eq!(contract["fixture_version"], FIXTURE_VERSION);
    assert_eq!(contract["protocol_version"], PROTOCOL_VERSION);
    let cookie = &contract["cookie"];
    assert_eq!(cookie["name"], auth::SESSION_COOKIE_NAME);
    assert_eq!(cookie["max_age_secs"], auth::SESSION_COOKIE_MAX_AGE_SECS);
    assert_eq!(
        cookie["attributes"],
        serde_json::json!(auth::SESSION_COOKIE_ATTRIBUTES)
    );
    assert_eq!(
        cookie["set_cookie_example"],
        auth::session_cookie_header("{session_id}")
    );
    let endpoints = &contract["endpoints"];
    assert_eq!(endpoints["auth_session"], auth::AUTH_SESSION_PATH);
    assert_eq!(endpoints["rpc"], auth::RPC_PATH);
    assert_eq!(endpoints["ws"], auth::WS_PATH);
    let limits = &contract["limits"];
    assert_eq!(limits["max_rpc_body_bytes"], auth::MAX_RPC_BODY_BYTES);
    assert_eq!(limits["max_ws_message_bytes"], auth::MAX_WS_MESSAGE_BYTES);
    assert_eq!(
        limits["ws_close_message_too_big"],
        auth::WS_CLOSE_MESSAGE_TOO_BIG
    );
    assert_eq!(limits["min_token_bytes"], auth::MIN_TOKEN_BYTES);
    let cases = contract["cases"].as_array().expect("cases");
    assert!(
        cases.len() >= 12,
        "auth contract must enumerate the transport cases"
    );
    let mut names = BTreeSet::new();
    for case in cases {
        let name = case["name"].as_str().expect("case name");
        assert!(names.insert(name.to_string()), "duplicate case {name}");
        let request = &case["request"];
        assert!(request["method"].is_string(), "{name}: request.method");
        assert!(
            request["path"].as_str().is_some_and(|p| p.starts_with('/')),
            "{name}: request.path"
        );
        assert!(request["headers"].is_object(), "{name}: request.headers");
        let expect = &case["expect"];
        assert!(
            expect["status"].is_u64() || expect["ws_close_code"].is_u64(),
            "{name}: expect.status or expect.ws_close_code"
        );
    }
    // The probe request the transport tests send through the authenticated endpoints executes
    // against a live session with the response shape pinned here.
    let harness = start(&Setup::default(), "auth-probe");
    let probe = &contract["rpc_probe"];
    let actual = harness.session.handle_value(probe["request"].clone());
    if let Err(diff) = match_value(&probe["response"], &actual) {
        panic!("auth_contract rpc_probe: {diff}\n  actual: {actual}");
    }
}

macro_rules! rpc_fixture {
    ($test:ident, $file:literal) => {
        #[test]
        fn $test() {
            run_rpc_fixture($file);
        }
    };
}

rpc_fixture!(fixture_session_eval, "session_eval.json");
rpc_fixture!(fixture_session_run_file, "session_run_file.json");
rpc_fixture!(fixture_session_cancel, "session_cancel.json");
rpc_fixture!(fixture_session_inspect, "session_inspect.json");
rpc_fixture!(fixture_dataset_meta, "dataset_meta.json");
rpc_fixture!(fixture_dataset_page, "dataset_page.json");
rpc_fixture!(fixture_dataset_summary, "dataset_summary.json");
rpc_fixture!(fixture_dataset_diagnostics, "dataset_diagnostics.json");
rpc_fixture!(fixture_files, "files.json");
rpc_fixture!(fixture_estimation_card, "estimation_card.json");
rpc_fixture!(fixture_plot_spec, "plot_spec.json");
rpc_fixture!(fixture_events, "events.json");
rpc_fixture!(fixture_errors, "errors.json");

#[test]
fn every_rpc_fixture_in_manifest_has_a_test() {
    let manifest: Manifest = serde_json::from_value(load("manifest.json")).unwrap();
    let source = include_str!("protocol_fixtures.rs");
    for entry in manifest.fixtures.iter().filter(|f| f.kind == "rpc") {
        assert!(
            source.contains(&format!("\"{}\")", entry.file)),
            "{} has no rpc_fixture! test",
            entry.file
        );
    }
}

/// One event per line would overrun the ring long before 20,000 lines are printed, so a reader
/// that comes late (here: after the command) would lose most of them.
#[test]
fn a_command_that_prints_a_lot_loses_no_output() {
    let harness = start(&Setup::default(), "flood");
    let response = harness.session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": "flood",
        "method": "session.eval",
        "params": { "code": "forvalues i = 1/20000 {\ndisplay \"line `i' of a loop\"\n}\nerror 459" }
    }));
    assert_eq!(response["result"]["rc"], 459);
    let batch = harness.session.events().since(0, usize::MAX);
    assert!(!batch.dropped);
    let (last, outputs) = batch.events.split_last().unwrap();
    assert_eq!(last.kind, EventKind::Error);
    let text: String = outputs
        .iter()
        .map(|event| {
            assert_eq!(
                (event.kind, &event.request_id),
                (EventKind::Output, &Value::from("flood"))
            );
            event.data["text"].as_str().unwrap()
        })
        .collect();
    let expected: String = (1..=20_000)
        .map(|i| format!("line {i} of a loop\n"))
        .collect();
    assert!(
        text == expected,
        "{} of {} bytes",
        text.len(),
        expected.len()
    );
}

#[test]
fn files_save_and_open_dta_ignore_stale_rc_after_failed_eval() {
    let harness = start(&Setup::default(), "stale-rc");
    let session = &harness.session;
    let setup = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session.eval",
        "params": { "code": "clear all\nset obs 3\ngen x = _n" }
    }));
    assert_eq!(setup["result"]["rc"], 0);
    // Trigger an uncaught Stata error that leaves `_rc` non-zero in the session.
    let err_eval = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "session.eval",
        "params": { "code": "save \"../escape.dta\"" }
    }));
    assert_eq!(err_eval["result"]["rc"], 603);
    // Subsequent valid `files.save_dta` and `files.open_dta` must succeed despite stale `_rc`.
    let saved = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "files.save_dta",
        "params": { "path": "saved.dta", "replace": true }
    }));
    assert!(
        saved.get("error").is_none(),
        "files.save_dta failed after prior error: {saved}"
    );
    let opened = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "files.open_dta",
        "params": { "path": "saved.dta" }
    }));
    assert!(
        opened.get("error").is_none(),
        "files.open_dta failed after prior error: {opened}"
    );
    assert_eq!(opened["result"]["n_obs"], 3);
}

#[test]
fn files_import_data_loads_spaced_csv_confines_paths_and_scrubs_host_errors() {
    let harness = start(&Setup::default(), "import-data");
    let ws = harness.workspace_path();
    fs::write(
        ws.join("My Data (Final v2).csv"),
        "id,wage\n1,52000\n2,68500\n3,\n",
    )
    .unwrap();
    fs::write(ws.join("corrupt.dta"), [0xde, 0xad, 0xbe, 0xef, 0x00, 0x01]).unwrap();
    fs::write(harness.outside_path().join("secret.csv"), "a,b\n1,2\n").unwrap();

    let session = &harness.session;
    // Import spaced/parenthesized CSV directly via files.import_data (immune to `cd`).
    let imported = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "files.import_data",
        "params": { "path": "My Data (Final v2).csv" }
    }));
    assert!(
        imported.get("error").is_none(),
        "files.import_data failed: {imported}"
    );
    assert_eq!(imported["result"]["path"], "My Data (Final v2).csv");
    assert_eq!(imported["result"]["n_obs"], 3);
    assert_eq!(imported["result"]["n_vars"], 2);

    // Confinement denial for outside CSV.
    let escaped = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "files.import_data",
        "params": { "path": "../secret.csv" }
    }));
    assert_eq!(escaped["error"]["code"], -32001);

    // Reject non-tabular extensions cleanly.
    let bad_ext = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "files.import_data",
        "params": { "path": "notes.txt" }
    }));
    assert_eq!(bad_ext["error"]["code"], -32602);

    // Corrupt .dta errors must never leak the canonical host workspace directory path.
    let corrupt = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 4,
        "method": "files.open_dta",
        "params": { "path": "corrupt.dta" }
    }));
    assert_eq!(corrupt["error"]["code"], -32002);
    let msg = corrupt["error"]["message"].as_str().unwrap_or("");
    let ws_str = ws.display().to_string();
    assert!(
        !msg.contains(&ws_str),
        "corrupt.dta error leaked host path {ws_str:?}: {msg:?}"
    );
    assert!(
        msg.contains("corrupt.dta"),
        "expected relative display path in error message: {msg:?}"
    );
}

#[test]
fn direct_session_supports_locals_missing_tags_merge_counts_and_panel_gaps_without_mutation() {
    use rustata_kernel::MemoryFs;
    use rustata_protocol::DirectProtocolSession;

    let mut direct = DirectProtocolSession::new("direct-diag", MemoryFs::new(), None);
    let setup = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session.eval",
        "params": {
            "code": "set obs 5\n\
                     generate int firm = cond(_n <= 2, 1, 2)\n\
                     generate int year = cond(_n == 1, 2018, cond(_n == 2, 2019, cond(_n == 3, 2018, cond(_n == 4, 2020, 2021))))\n\
                     generate double wage = _n * 10\n\
                     replace wage = . in 2\n\
                     replace wage = .a in 3\n\
                     replace wage = .b in 4\n\
                     generate byte _merge = cond(_n == 1, 1, 3)\n\
                     label variable _merge \"Matching result from merge\"\n\
                     label define _merge 1 \"Master only (1)\" 3 \"Matched (3)\"\n\
                     label values _merge _merge\n\
                     xtset firm year\n\
                     summarize wage\n\
                     local controls \"wage\""
        }
    }));
    assert_eq!(setup["result"]["rc"], 0, "setup failed: {setup}");

    let before_inspect = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "session.inspect"
    }));
    assert_eq!(
        before_inspect["result"]["local_names"],
        serde_json::json!(["controls"])
    );

    let meta = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 3, "method": "dataset.meta"
    }));
    assert_eq!(
        meta["result"]["panel"],
        serde_json::json!({ "panel_var": "firm", "time_var": "year", "delta": 1.0 })
    );
    let wage = meta["result"]["variables"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "wage")
        .unwrap();
    assert_eq!(
        wage["summary"]["missing_tags"],
        serde_json::json!([
            { "tag": ".", "count": 1 },
            { "tag": ".a", "count": 1 },
            { "tag": ".b", "count": 1 }
        ])
    );

    let merge = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 4, "method": "dataset.merge_counts", "params": { "var": "_merge" }
    }));
    assert_eq!(merge["result"]["counts"].as_array().unwrap().len(), 2);
    assert_eq!(merge["result"]["counts"][0]["first_obs"], 1);
    assert_eq!(merge["result"]["counts"][1]["first_obs"], 2);

    let gap = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 5, "method": "dataset.first_panel_gap"
    }));
    assert_eq!(gap["result"]["found"], true);
    assert_eq!(gap["result"]["row_1based"], 4);
    assert_eq!(gap["result"]["panel_value"], 2.0);
    assert_eq!(gap["result"]["prev_time"], 2018.0);
    assert_eq!(gap["result"]["next_time"], 2020.0);

    // None of these read-only diagnostics mutate dataset revision, r(), e(), or locals.
    let after_inspect = direct.handle_value(serde_json::json!({
        "jsonrpc": "2.0", "id": 6, "method": "session.inspect"
    }));
    assert_eq!(
        before_inspect["result"]["dataset"],
        after_inspect["result"]["dataset"]
    );
    assert_eq!(before_inspect["result"]["r"], after_inspect["result"]["r"]);
    assert_eq!(before_inspect["result"]["e"], after_inspect["result"]["e"]);
    assert_eq!(
        before_inspect["result"]["local_names"],
        after_inspect["result"]["local_names"]
    );
}

#[test]
fn binary_only_package_refusal_attaches_structured_privacy_safe_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let ws = fs::canonicalize(dir.path()).unwrap();
    let pkg_dir = ws.join("pkgsrc");
    fs::create_dir_all(&pkg_dir).unwrap();
    fs::write(
        pkg_dir.join("ranktest.ado"),
        b"program define ranktest\nend\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("ranktest.pkg"),
        b"d 'RANKTEST': synthetic plugin pkg\nf ranktest.ado\nf ranktest.plugin\ne\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("custombin.ado"),
        b"program define custombin\nend\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("custombin.pkg"),
        b"d 'CUSTOMBIN': synthetic mlib pkg\nf custombin.ado\nf lcustombin.mlib\ne\n",
    )
    .unwrap();

    let session = ProtocolSession::start(ProtocolConfig::new(&ws)).unwrap();

    // 1. Plugin package with native equivalent (`ranktest`): attaches structured diagnostic to
    //    both the RPC result and the `error` event, preserving r(199) and leaking zero host paths.
    let resp = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "session.eval",
        "params": { "code": "net install ranktest, from(\"pkgsrc\")" }
    }));
    assert_eq!(resp["result"]["rc"], 199);
    assert_eq!(resp["result"]["ok"], false);
    let err_obj = &resp["result"]["error"];
    assert_eq!(err_obj["rc"], 199);
    let diag = &err_obj["diagnostic"];
    assert_eq!(diag["kind"], "binary_only_package");
    assert_eq!(diag["package"], "ranktest");
    assert_eq!(diag["binary_kind"], "plugin");
    assert_eq!(
        diag["binary_members"],
        serde_json::json!(["ranktest.plugin"])
    );
    assert!(
        diag["native_equivalent"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "ranktest")
    );
    assert_eq!(
        diag["source_install_hint"],
        "net install ranktest, from(\"<source_url>\")"
    );
    let ws_str = ws.display().to_string();
    assert!(!err_obj.to_string().contains(&ws_str));

    // Verify `events.poll` carried the same diagnostic on EventKind::Error.
    let polled = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "events.poll",
        "params": { "after": 0, "timeout_ms": 0 }
    }));
    let err_event = polled["result"]["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ev| ev["kind"] == "error" && ev["request_id"] == 10)
        .expect("error event must be emitted");
    assert_eq!(err_event["data"]["diagnostic"], *diag);

    // 2. Pure `.mlib` binary-only package without native equivalent (`custombin`).
    let mlib_resp = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 12,
        "method": "session.eval",
        "params": { "code": "net install custombin, from(\"pkgsrc\")" }
    }));
    assert_eq!(mlib_resp["result"]["rc"], 199);
    let mlib_diag = &mlib_resp["result"]["error"]["diagnostic"];
    assert_eq!(mlib_diag["kind"], "binary_only_package");
    assert_eq!(mlib_diag["package"], "custombin");
    assert_eq!(mlib_diag["binary_kind"], "mlib");
    assert_eq!(
        mlib_diag["binary_members"],
        serde_json::json!(["lcustombin.mlib"])
    );
    assert!(mlib_diag.get("native_equivalent").is_none());

    // 3. Runtime compiled `.mo` lookup and `.mlib` replacement refusal both emit structured
    //    `context = "runtime_library"` diagnostics and scrub host paths from RPC + events.
    fs::write(ws.join("rtfoo.mo"), b"\x00\x01opaque synthetic mo").unwrap();
    let rt_resp = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 14,
        "method": "session.eval",
        "params": { "code": "mata: rtfoo()" }
    }));
    assert_eq!(rt_resp["result"]["rc"], 199);
    let rt_err = &rt_resp["result"]["error"];
    let rt_diag = &rt_err["diagnostic"];
    assert_eq!(rt_diag["kind"], "binary_only_package");
    assert_eq!(rt_diag["context"], "runtime_library");
    assert_eq!(rt_diag["function"], "rtfoo");
    assert_eq!(rt_diag["binary_members"], serde_json::json!(["rtfoo.mo"]));
    assert!(
        !rt_err["message"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase()
            .contains("nothing was installed")
    );
    assert!(!rt_err.to_string().contains(&ws_str));

    fs::write(ws.join("lrepl.mlib"), b"\x00\x01opaque synthetic mlib").unwrap();
    let repl_resp = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 15,
        "method": "session.eval",
        "params": { "code": "mata: mata mlib create lrepl, replace" }
    }));
    assert_eq!(repl_resp["result"]["rc"], 199);
    let repl_err = &repl_resp["result"]["error"];
    let repl_diag = &repl_err["diagnostic"];
    assert_eq!(repl_diag["kind"], "binary_only_package");
    assert_eq!(repl_diag["context"], "runtime_library");
    assert_eq!(
        repl_diag["binary_members"],
        serde_json::json!(["lrepl.mlib"])
    );
    assert!(!repl_err.to_string().contains(&ws_str));

    let polled_rt = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 16,
        "method": "events.poll",
        "params": { "after": 0, "timeout_ms": 0 }
    }));
    for (req_id, expected_diag) in [(14, rt_diag), (15, repl_diag)] {
        let ev = polled_rt["result"]["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|ev| ev["kind"] == "error" && ev["request_id"] == req_id)
            .expect("runtime error event must be emitted");
        assert_eq!(ev["data"]["diagnostic"], *expected_diag);
        assert!(!ev["data"].to_string().contains(&ws_str));
    }

    // 4. Ordinary `r(199)` error omits `diagnostic` completely (wire backward compatibility).
    let plain_resp = session.handle_value(serde_json::json!({
        "jsonrpc": "2.0",
        "id": 13,
        "method": "session.eval",
        "params": { "code": "nosuchcommand" }
    }));
    assert_eq!(plain_resp["result"]["rc"], 199);
    assert!(plain_resp["result"]["error"].get("diagnostic").is_none());
}

/// A client that names the variable list it holds, as the workbench does after every command.
#[derive(Default)]
struct ListHolder {
    token: String,
    variables: Value,
    left_out: usize,
}

impl ListHolder {
    /// `dataset.meta` as this client sees it, compared with what a client that holds nothing gets.
    fn refresh(&mut self, session: &mut rustata_protocol::DirectProtocolSession, after: &str) {
        let mut meta = |params: Value| {
            let mut reply = session.handle_value(serde_json::json!({
                "jsonrpc": "2.0", "id": 1, "method": "dataset.meta", "params": params
            }));
            let mut result = reply["result"].take();
            result["cached"].take();
            result
        };
        let mut mine = meta(serde_json::json!({ "variables_token": self.token }));
        let whole = meta(serde_json::json!({}));
        let token = mine.as_object_mut().unwrap().remove("variables_token");
        let token = token.expect("a request with a token gets one back");
        if mine["variables"].is_null() {
            assert_eq!(token, self.token, "after {after}");
            mine["variables"] = self.variables.clone();
            self.left_out += 1;
        } else {
            assert_ne!(
                token, self.token,
                "after {after}: the same list was sent again"
            );
            self.variables = mine["variables"].clone();
            self.token = token.as_str().unwrap().to_string();
        }
        assert_eq!(mine, whole, "after {after}");
    }
}

/// Restoring a checkpoint sets the revisions back, so they come up again for other data.
#[test]
fn a_variable_list_is_not_kept_for_other_data_at_the_same_revision() {
    use rustata_kernel::MemoryFs;
    use rustata_protocol::DirectProtocolSession;

    let mut session = DirectProtocolSession::new("list-restore", MemoryFs::new(), None);
    let mut holder = ListHolder::default();
    let mut eval = |session: &mut DirectProtocolSession, code: &str| {
        let reply = session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "session.eval", "params": { "code": code }
        }));
        assert_eq!(reply["result"]["rc"], 0, "{code}: {reply}");
        holder.refresh(session, code);
        (reply["result"]["dataset_revision"].clone(), holder.left_out)
    };
    eval(&mut session, "set obs 4\ngenerate x = _n");
    let (state, parts) = session.export_checkpoint_json().unwrap();
    let parts: std::collections::BTreeMap<String, Vec<u8>> = parts
        .into_iter()
        .map(|part| (part.clone(), session.export_checkpoint_part(&part).unwrap()))
        .collect();
    let (first, _) = eval(&mut session, "replace x = 10 * _n");
    session
        .restore_checkpoint_json(&state, |part| Ok(parts[part].clone()), None)
        .unwrap();
    let (second, left_out) = eval(&mut session, "replace x = 20 * _n");
    assert_eq!(first, second, "this test needs one revision for two states");
    assert_eq!(left_out, 0);
    let (_, left_out) = eval(&mut session, "display 1");
    assert_eq!(left_out, 1);
}

/// The list with column summaries and the one without have tokens of their own, in any order of
/// questions, and a client that names neither gets the list and no token.
#[test]
fn lists_with_and_without_summaries_are_told_apart() {
    use rustata_kernel::MemoryFs;
    use rustata_protocol::DirectProtocolSession;

    let mut session = DirectProtocolSession::new("list-kinds", MemoryFs::new(), None);
    let mut ask = |method: &str, params: Value| {
        let mut reply = session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": method, "params": params
        }));
        reply["result"].take()
    };
    let code = "set obs 4\ngenerate x = _n";
    assert_eq!(
        ask("session.eval", serde_json::json!({ "code": code }))["rc"],
        0
    );
    let mut meta = |summaries: bool, token: &str| {
        let params = serde_json::json!({ "summaries": summaries, "variables_token": token });
        let reply = ask("dataset.meta", params);
        let token = reply["variables_token"].as_str().unwrap().to_string();
        (token, reply["variables"].clone())
    };
    let (with, whole) = meta(true, "");
    let (without, short) = meta(false, &with);
    assert_ne!(with, without);
    assert!(whole[0]["summary"].is_object() && short[0]["summary"].is_null());
    for _ in 0..2 {
        assert_eq!(meta(true, &with), (with.clone(), Value::Null));
        assert_eq!(meta(true, &without), (with.clone(), whole.clone()));
        assert_eq!(meta(false, &without), (without.clone(), Value::Null));
        assert_eq!(meta(false, &with), (without.clone(), short.clone()));
    }
    let plain = ask("dataset.meta", serde_json::json!({}));
    assert_eq!(plain["variables"], whole);
    assert!(plain.get("variables_token").is_none());
}

/// Whatever ran in between, a client that keeps its list ends with the list of the session.
#[test]
fn a_kept_variable_list_is_right_after_random_commands() {
    use rustata_kernel::MemoryFs;
    use rustata_protocol::DirectProtocolSession;

    const COMMANDS: &[&str] = &[
        "display 1",
        "summarize v#",
        "regress v# v~",
        "count if v# > 1",
        "generate v# = _n + ~",
        "generate str4 v# = \"s~\"",
        "replace v# = ~ in 1/2",
        "replace v# = .a in 2",
        "drop v#",
        "rename v# v~",
        "order v#",
        "sort v#",
        "gsort -v#",
        "set obs 1~",
        "drop in 1",
        "compress",
        "recast double v#",
        "format v# %1~.2f",
        "label variable v# \"label ~\"",
        "label variable v#",
        "label define lbl# ~ \"text\", replace",
        "label values v# lbl~",
        "label drop _all",
        "label data \"data ~\"",
        "notes v#: note ~",
        "char v#[c] ~",
        "xtset v#",
        "preserve",
        "restore",
        "restore, preserve",
        "capture noisily { \nreplace v# = ~\nerror 9\n}",
        "replace v# = v# in 1",
        "mata: st_store(1, 1, ~)",
        "mata: st_view(X=., ., 1); X[1,1] = ~",
        "mata: st_varlabel(1, \"mata ~\")",
        "mata: st_varrename(1, \"v#\")",
        "egen v# = mean(v~)",
        "frame create f#",
        "frame change f#",
        "frame change default",
        "frame drop f#",
        "keep v#",
        "clear\nset obs ~\ngenerate v# = _n",
    ];
    let mut state = 20_261_226_u64;
    let mut random = |below: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % below
    };
    let mut session = DirectProtocolSession::new("list-random", MemoryFs::new(), None);
    let mut holder = ListHolder::default();
    let mut ran = 0;
    for step in 0..1_500 {
        let code = COMMANDS[random(COMMANDS.len())]
            .replace('#', &(1 + random(6)).to_string())
            .replace('~', &(1 + random(6)).to_string());
        let reply = session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": 1, "method": "session.eval", "params": { "code": code }
        }));
        ran += usize::from(reply["result"]["rc"] == 0);
        holder.refresh(&mut session, &format!("step {step}: {code}"));
    }
    // The commands must do something, and both kinds of answer must come up.
    assert!(ran > 500, "only {ran} commands ran");
    assert!(
        (400..1_300).contains(&holder.left_out),
        "{}",
        holder.left_out
    );
}

#[test]
fn batch_retains_each_visible_regression_in_execution_order() {
    let harness = start(&Setup::default(), "batch");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "batch", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let result = eval(
        "set obs 20\ngen x = _n\ngen y = mod(x, 7)\nquietly regress y x\nforvalues i = 1/3 {\nregress y x if x <= 10 + `i'\n}\nerror 459",
    );
    assert_eq!(result["rc"], 459, "{result}");
    let earlier = result["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(earlier.len(), 2);
    assert_eq!(earlier[0]["n_obs"], 11.0);
    assert_eq!(earlier[1]["n_obs"], 12.0);
    assert_eq!(result["estimation_card"]["n_obs"], 13.0);
    assert!(eval("display 42").get("earlier_estimation_cards").is_none());

    let pair = eval("regress y x\nregress x y");
    assert_eq!(pair["rc"], 0);
    assert_eq!(pair["earlier_estimation_cards"][0]["depvar"], "y");
    assert_eq!(pair["estimation_card"]["depvar"], "x");
}

#[test]
fn batch_caps_earlier_estimation_cards_by_count_and_bytes() {
    let harness = start(&Setup::default(), "batch-cap");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "batch-cap", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let many =
        eval("set obs 20\ngen x = _n\ngen y = mod(x, 7)\nforvalues i = 1/65 {\nregress y x\n}");
    assert_eq!(many["rc"], 0, "{many}");
    let earlier = many["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(earlier.len(), 50);
    assert!(
        serde_json::to_vec(&many["earlier_estimation_cards"])
            .unwrap()
            .len()
            <= 256 * 1024
    );
    assert_eq!(many["estimation_card"]["cmd"], "regress");
    assert!(
        many["estimation_card"]["estimation_generation"]
            .as_u64()
            .unwrap()
            > earlier.last().unwrap()["estimation_generation"]
                .as_u64()
                .unwrap()
    );

    let wide = eval(
        "clear\nset seed 1\nset obs 90\nforvalues j = 1/35 {\ngen x`j' = rnormal()\n}\ngen y = x1 + rnormal()\nforvalues i = 1/45 {\nregress y x1-x35\n}",
    );
    assert_eq!(wide["rc"], 0, "{wide}");
    let wide_earlier = wide["earlier_estimation_cards"].as_array().unwrap();
    assert!(!wide_earlier.is_empty());
    assert!(wide_earlier.len() < 44);
    assert!(
        serde_json::to_vec(&wide["earlier_estimation_cards"])
            .unwrap()
            .len()
            <= 256 * 1024
    );
    assert_eq!(wide["estimation_card"]["cmd"], "regress");
}

#[test]
fn non_fitting_estimation_commands_do_not_duplicate_or_emit_cards() {
    let harness = start(&Setup::default(), "non-fit");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "non-fit", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let setup = eval(
        "set obs 24\ngen x = _n\ngen y = mod(x, 7)\ngen g = cond(_n <= 12, 1, 2)\ngen g3 = mod(_n - 1, 3) + 1\ngen y_sw = 10 * (g3 == 2) + 20 * (g3 == 3) + 0.1 * x + mod(_n * 5, 7)",
    );
    assert_eq!(setup["rc"], 0, "{setup}");

    let eststo = eval("eststo clear\neststo m1: regress y x\neststo m2: regress x y");
    assert_eq!(eststo["rc"], 0, "{eststo}");
    let earlier = eststo["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(earlier.len(), 1);
    assert_eq!(earlier[0]["depvar"], "y");
    assert_eq!(eststo["estimation_card"]["depvar"], "x");

    for tail in [
        "estimates store s1",
        "quietly estimates store s2",
        "estadd local fe \"Yes\"",
        "estadd scalar s_add = 1",
    ] {
        let res = eval(&format!("regress y x\n{tail}"));
        assert_eq!(res["rc"], 0, "{tail}: {res}");
        assert!(
            res.get("earlier_estimation_cards").is_none(),
            "{tail} should not duplicate active fit: {res}"
        );
        assert_eq!(res["estimation_card"]["depvar"], "y");
    }

    let by_eststo = eval("eststo clear\nbysort g: eststo: regress y x");
    assert_eq!(by_eststo["rc"], 0, "{by_eststo}");
    let by_earlier = by_eststo["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(by_earlier.len(), 1);
    assert_eq!(by_earlier[0]["n_obs"], 12.0);
    assert_eq!(by_eststo["estimation_card"]["n_obs"], 12.0);

    let replay = eval("regress y x\nestimates store r1\nregress x y\nestimates replay r1");
    assert_eq!(replay["rc"], 0, "{replay}");
    let replay_earlier = replay["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(replay_earlier.len(), 1);
    assert_eq!(replay_earlier[0]["depvar"], "y");
    assert_eq!(replay["estimation_card"]["depvar"], "x");

    let restore_and_use = eval(
        "regress y x\nestimates store k1\nestimates save \"k1.ster\", replace\nregress x y\nestimates restore k1\nestimates use \"k1.ster\"\nregress y x if x > 4",
    );
    assert_eq!(restore_and_use["rc"], 0, "{restore_and_use}");
    let ru_earlier = restore_and_use["earlier_estimation_cards"]
        .as_array()
        .unwrap();
    assert_eq!(ru_earlier.len(), 2);
    assert_eq!(ru_earlier[0]["depvar"], "y");
    assert_eq!(ru_earlier[1]["depvar"], "x");
    assert_eq!(restore_and_use["estimation_card"]["n_obs"], 20.0);

    let held =
        eval("regress y x\n_est hold h1, copy\nquietly regress x y\n_est unhold h1\nregress x y");
    assert_eq!(held["rc"], 0, "{held}");
    let held_earlier = held["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(held_earlier.len(), 1);
    assert_eq!(held_earlier[0]["depvar"], "y");
    assert_eq!(held["estimation_card"]["depvar"], "x");

    let sw = eval("stepwise, pr(.2): regress y_sw (i.g3) x");
    assert_eq!(sw["rc"], 0, "{sw}");
    assert!(
        sw.get("earlier_estimation_cards").is_none(),
        "stepwise should not duplicate its final fit: {sw}"
    );
    assert_eq!(sw["estimation_card"]["depvar"], "y_sw");
}

#[test]
fn quiet_fits_in_wrappers_do_not_leak_into_earlier_cards() {
    let mut setup = Setup::default();
    setup.workspace_files.insert(
        "silent.do".to_string(),
        Value::String("regress y x\n".to_string()),
    );
    let harness = start(&setup, "quiet-wrappers");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "quiet-wrappers", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let init = eval(
        "set obs 20\ngen x = _n\ngen y = mod(x, 7)\nprogram define helper\n    quietly regress y x\nend",
    );
    assert_eq!(init["rc"], 0, "{init}");

    for case in [
        "helper\nregress x y",
        "eststo clear\neststo m1: quietly regress y x\nregress x y",
        "version 18: quietly regress y x\nregress x y",
        "if 1 quietly regress y x\nregress x y",
        "novarabbrev: quietly regress y x\nregress x y",
        "run silent.do\nregress x y",
    ] {
        let res = eval(case);
        assert_eq!(res["rc"], 0, "{case}: {res}");
        assert!(
            res.get("earlier_estimation_cards").is_none(),
            "quiet fit leaked in `{case}`: {res}"
        );
        assert_eq!(res["estimation_card"]["depvar"], "x");
    }

    let bs = eval("bootstrap, reps(6) seed(1) nodots: regress y x\nregress x y");
    assert_eq!(bs["rc"], 0, "{bs}");
    let bs_earlier = bs["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(bs_earlier.len(), 1, "quiet bootstrap reps leaked: {bs}");
    assert_eq!(bs_earlier[0]["depvar"], "y");
    assert_eq!(bs["estimation_card"]["depvar"], "x");
}

#[test]
fn earlier_cards_preserve_fe_cluster_and_iv_extras() {
    let harness = start(&Setup::default(), "extras");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "extras", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let res = eval(
        "set seed 202603\n\
         set obs 120\n\
         gen int state = ceil(_n / 12)\n\
         gen int year = 2000 + mod(_n - 1, 12)\n\
         replace state = 999 in 120\n\
         gen double z = rnormal()\n\
         gen double x_ctrl = rnormal()\n\
         gen double x_endog = 0.8 * z + rnormal()\n\
         gen double y = 2 * x_endog + 0.5 * x_ctrl + state * 0.3 + year * 0.1 + rnormal()\n\
         reghdfe y x_endog, absorb(state year) vce(cluster state)\n\
         ivreghdfe y x_ctrl (x_endog = z), absorb(state year) cluster(state)\n\
         reghdfe y x_endog x_ctrl, absorb(state year) vce(cluster state)",
    );
    assert_eq!(res["rc"], 0, "{res}");
    let earlier = res["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(earlier.len(), 2);
    assert_eq!(earlier[0]["extras"]["absorbed"], "state year");
    assert_eq!(earlier[0]["extras"]["clustvar"], "state");
    assert_eq!(earlier[0]["extras"]["num_singletons"], 1.0);
    assert_eq!(earlier[1]["extras"]["absorbed"], "state year");
    assert_eq!(earlier[1]["extras"]["clustvar"], "state");
    assert!(
        earlier[1]["extras"]["rkf"].is_number() || earlier[1]["extras"]["widstat"].is_number(),
        "IV weak-id stat missing: {}",
        earlier[1]
    );
    assert_eq!(res["estimation_card"]["extras"]["absorbed"], "state year");
    assert_eq!(res["estimation_card"]["extras"]["clustvar"], "state");
}

#[test]
fn nested_execution_commands_do_not_leak_internal_or_replicate_cards() {
    let harness = start(&Setup::default(), "nested-guards");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "nested-guards", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let setup = eval(
        "set obs 20\n\
         gen t = _n\n\
         gen x = _n\n\
         gen y = 2 * x + mod(x, 3)\n\
         gen g = cond(_n <= 10, 1, 2)\n\
         tsset t",
    );
    assert_eq!(setup["rc"], 0, "{setup}");

    let lt = eval("regress y x\nlinktest");
    assert_eq!(lt["rc"], 0, "{lt}");
    assert!(
        lt.get("earlier_estimation_cards").is_none(),
        "linktest leaked auxiliary or duplicate card: {lt}"
    );
    assert_eq!(lt["estimation_card"]["depvar"], "y");

    let lt_only = eval("linktest");
    assert_eq!(lt_only["rc"], 0, "{lt_only}");
    assert_eq!(lt_only["estimation_changed"], false);
    assert!(lt_only["estimation_card"].is_null());
    assert!(
        lt_only.get("earlier_estimation_cards").is_none(),
        "standalone linktest leaked auxiliary card: {lt_only}"
    );

    for code in [
        "bootstrap, noisily reps(5) seed(1): regress y x",
        "regress y x, vce(bootstrap, noisily reps(5) seed(1))",
        "jackknife, noisily: regress y x",
    ] {
        let res = eval(code);
        assert_eq!(res["rc"], 0, "{code}: {res}");
        assert!(
            res.get("earlier_estimation_cards").is_none(),
            "noisily replicates leaked in `{code}`: {res}"
        );
        assert_eq!(res["estimation_card"]["depvar"], "y");
    }

    let perm = eval("permute x _b[x], reps(5) seed(1) noisily: regress y x");
    assert_eq!(perm["rc"], 0, "{perm}");
    assert!(
        perm.get("earlier_estimation_cards").is_none(),
        "permute leaked replicate cards: {perm}"
    );
    assert!(perm["estimation_card"].is_null());

    let roll = eval("preserve\nrolling, window(5) noisily clear: regress y x\nrestore");
    assert_eq!(roll["rc"], 0, "{roll}");
    assert!(
        roll.get("earlier_estimation_cards").is_none(),
        "rolling leaked window cards: {roll}"
    );
    assert!(roll["estimation_card"].is_null());

    let sb = eval("preserve\nstatsby, by(g) noisily clear: regress y x\nrestore");
    assert_eq!(sb["rc"], 0, "{sb}");
    assert!(
        sb.get("earlier_estimation_cards").is_none(),
        "statsby leaked group cards: {sb}"
    );

    let sim = eval(
        "program define sim_est\n\
         clear\n\
         set obs 15\n\
         gen x = _n\n\
         gen y = 2 * x + rnormal()\n\
         regress y x\n\
         end\n\
         simulate _b[x], reps(4) seed(1) noisily: sim_est",
    );
    assert_eq!(sim["rc"], 0, "{sim}");
    assert!(
        sim.get("earlier_estimation_cards").is_none(),
        "simulate leaked replicate cards: {sim}"
    );

    let mi_setup = eval(
        "clear\n\
         set seed 1\n\
         set obs 20\n\
         gen double x = _n\n\
         gen double y = 2 * x + mod(x, 3)\n\
         gen double miss = x if mod(_n, 5) != 0\n\
         mi set wide\n\
         mi register imputed miss\n\
         mi impute regress miss y, add(3)",
    );
    assert_eq!(mi_setup["rc"], 0, "{mi_setup}");

    let mi = eval("mi estimate, noisily: regress y miss");
    assert_eq!(mi["rc"], 0, "{mi}");
    assert!(
        mi.get("earlier_estimation_cards").is_none(),
        "mi estimate leaked per-imputation cards: {mi}"
    );
    assert!(mi["estimation_card"].is_null());

    let mi_post = eval("mi estimate, post noisily: regress y miss");
    assert_eq!(mi_post["rc"], 0, "{mi_post}");
    assert!(
        mi_post.get("earlier_estimation_cards").is_none(),
        "mi estimate, post leaked per-imputation cards: {mi_post}"
    );
    assert_eq!(mi_post["estimation_card"]["depvar"], "y");
}

#[test]
fn cached_program_and_ereturn_loops_emit_every_visible_card() {
    let harness = start(&Setup::default(), "cached-loops");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "cached-loops", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let setup = eval(
        "set obs 20\n\
         gen x = _n\n\
         gen y = mod(x, 7)\n\
         program define myest, eclass\n\
         args i\n\
         matrix b = (`i', 1)\n\
         matrix colnames b = x _cons\n\
         matrix V = (0.01, 0 \\ 0, 0.01)\n\
         matrix colnames V = x _cons\n\
         matrix rownames V = x _cons\n\
         ereturn post b V\n\
         ereturn scalar N = 20 + `i'\n\
         ereturn local cmd \"myest\"\n\
         ereturn display\n\
         end\n\
         program define myquiet\n\
         quietly regress y x\n\
         end",
    );
    assert_eq!(setup["rc"], 0, "{setup}");

    let prog_loop = eval("forvalues i = 1/6 {\nmyest `i'\n}");
    assert_eq!(prog_loop["rc"], 0, "{prog_loop}");
    let earlier = prog_loop["earlier_estimation_cards"].as_array().unwrap();
    let n_obs: Vec<f64> = earlier
        .iter()
        .map(|card| card["n_obs"].as_f64().unwrap())
        .collect();
    assert_eq!(n_obs, vec![21.0, 22.0, 23.0, 24.0, 25.0]);
    assert_eq!(prog_loop["estimation_card"]["cmd"], "myest");
    assert_eq!(prog_loop["estimation_card"]["n_obs"], 26.0);

    let quiet_loop = eval("forvalues i = 1/6 {\nmyquiet\n}\nregress x y");
    assert_eq!(quiet_loop["rc"], 0, "{quiet_loop}");
    assert!(
        quiet_loop.get("earlier_estimation_cards").is_none(),
        "cached quiet program leaked cards: {quiet_loop}"
    );
    assert_eq!(quiet_loop["estimation_card"]["depvar"], "x");

    let post_loop = eval(
        "regress y x\n\
         forvalues i = 1/6 {\n\
         matrix b = (`i', 1)\n\
         matrix colnames b = x _cons\n\
         matrix V = (0.01, 0 \\ 0, 0.01)\n\
         matrix colnames V = x _cons\n\
         matrix rownames V = x _cons\n\
         local n = 20 + `i'\n\
         ereturn post b V, noclear obs(`n')\n\
         }",
    );
    assert_eq!(post_loop["rc"], 0, "{post_loop}");
    let post_earlier = post_loop["earlier_estimation_cards"].as_array().unwrap();
    let post_n: Vec<f64> = post_earlier
        .iter()
        .map(|card| card["n_obs"].as_f64().unwrap())
        .collect();
    assert_eq!(post_n, vec![20.0, 21.0, 22.0, 23.0, 24.0, 25.0]);
    assert_eq!(post_loop["estimation_card"]["n_obs"], 26.0);
}

#[test]
fn restoring_or_unholding_estimates_at_end_of_run_does_not_duplicate_cards() {
    let harness = start(&Setup::default(), "tail-restore");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "tail-restore", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let meta = || {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "tail-restore-meta", "method": "dataset.meta",
            "params": {}
        }))["result"]
            .clone()
    };
    let setup = eval(
        "set obs 20\n\
         gen x = _n\n\
         gen y = mod(x, 7)\n\
         program define hold_restore\n\
         _est hold h2, copy restore\n\
         regress x y\n\
         end",
    );
    assert_eq!(setup["rc"], 0, "{setup}");

    let restored = eval(
        "regress y x\nestimates store m1\nregress x y\nestimates store m2\nestimates restore m1",
    );
    assert_eq!(restored["rc"], 0, "{restored}");
    assert_eq!(restored["estimation_changed"], true);
    assert!(
        restored["estimation_card"].is_null(),
        "estimates restore should not duplicate an earlier card: {restored}"
    );
    let restored_earlier = restored["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(restored_earlier.len(), 2);
    assert_eq!(restored_earlier[0]["depvar"], "y");
    assert_eq!(restored_earlier[1]["depvar"], "x");
    let restored_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(
        restored_earlier[0]["estimation_generation"]
            .as_u64()
            .unwrap(),
        restored_gen
    );
    assert_ne!(
        restored_earlier[1]["estimation_generation"]
            .as_u64()
            .unwrap(),
        restored_gen
    );

    let used = eval(
        "regress y x\n\
         estimates store k1\n\
         estimates save \"k1.ster\", replace\n\
         regress x y\n\
         estimates use \"k1.ster\"",
    );
    assert_eq!(used["rc"], 0, "{used}");
    assert_eq!(used["estimation_changed"], true);
    let used_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(used["estimation_card"]["depvar"], "y");
    assert_eq!(
        used["estimation_card"]["estimation_generation"]
            .as_u64()
            .unwrap(),
        used_gen
    );
    let used_earlier = used["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(used_earlier.len(), 2);
    assert_eq!(used_earlier[0]["depvar"], "y");
    assert_eq!(used_earlier[1]["depvar"], "x");
    assert_ne!(
        used_earlier[0]["estimation_generation"].as_u64().unwrap(),
        used_gen
    );
    assert_ne!(
        used_earlier[1]["estimation_generation"].as_u64().unwrap(),
        used_gen
    );

    let used_prior = eval("regress x y\nestimates use \"k1.ster\"");
    assert_eq!(used_prior["rc"], 0, "{used_prior}");
    let used_prior_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(used_prior["estimation_card"]["depvar"], "y");
    assert_eq!(
        used_prior["estimation_card"]["estimation_generation"]
            .as_u64()
            .unwrap(),
        used_prior_gen
    );
    let used_prior_earlier = used_prior["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(used_prior_earlier.len(), 1);
    assert_eq!(used_prior_earlier[0]["depvar"], "x");
    assert_ne!(
        used_prior_earlier[0]["estimation_generation"]
            .as_u64()
            .unwrap(),
        used_prior_gen
    );

    let restored_prior = eval("regress y x\nestimates restore m2");
    assert_eq!(restored_prior["rc"], 0, "{restored_prior}");
    let restored_prior_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(restored_prior["estimation_card"]["depvar"], "x");
    assert_eq!(
        restored_prior["estimation_card"]["estimation_generation"]
            .as_u64()
            .unwrap(),
        restored_prior_gen
    );
    let restored_prior_earlier = restored_prior["earlier_estimation_cards"]
        .as_array()
        .unwrap();
    assert_eq!(restored_prior_earlier.len(), 1);
    assert_eq!(restored_prior_earlier[0]["depvar"], "y");
    assert_ne!(
        restored_prior_earlier[0]["estimation_generation"]
            .as_u64()
            .unwrap(),
        restored_prior_gen
    );

    let unheld = eval("regress y x\n_est hold h1, copy\nregress x y\n_est unhold h1");
    assert_eq!(unheld["rc"], 0, "{unheld}");
    assert_eq!(unheld["estimation_changed"], true);
    assert!(
        unheld["estimation_card"].is_null(),
        "_est unhold should not duplicate an earlier card: {unheld}"
    );
    let unheld_earlier = unheld["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(unheld_earlier.len(), 2);
    assert_eq!(unheld_earlier[0]["depvar"], "y");
    assert_eq!(unheld_earlier[1]["depvar"], "x");
    let unheld_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(
        unheld_earlier[0]["estimation_generation"].as_u64().unwrap(),
        unheld_gen
    );
    assert_ne!(
        unheld_earlier[1]["estimation_generation"].as_u64().unwrap(),
        unheld_gen
    );

    let auto_restored = eval("regress y x\nhold_restore");
    assert_eq!(auto_restored["rc"], 0, "{auto_restored}");
    assert_eq!(auto_restored["estimation_changed"], true);
    assert!(
        auto_restored["estimation_card"].is_null(),
        "program-exit restore should not duplicate an earlier card: {auto_restored}"
    );
    let auto_earlier = auto_restored["earlier_estimation_cards"]
        .as_array()
        .unwrap();
    assert_eq!(auto_earlier.len(), 2);
    assert_eq!(auto_earlier[0]["depvar"], "y");
    assert_eq!(auto_earlier[1]["depvar"], "x");
    let auto_gen = meta()["estimation_generation"].as_u64().unwrap();
    assert_eq!(
        auto_earlier[0]["estimation_generation"].as_u64().unwrap(),
        auto_gen
    );
    assert_ne!(
        auto_earlier[1]["estimation_generation"].as_u64().unwrap(),
        auto_gen
    );

    let solo = eval("estimates restore m2");
    assert_eq!(solo["rc"], 0, "{solo}");
    assert_eq!(solo["estimation_changed"], true);
    assert!(solo.get("earlier_estimation_cards").is_none());
    assert_eq!(solo["estimation_card"]["depvar"], "x");

    let after_unhold =
        eval("regress y x\n_est hold h3, copy\nregress x y\n_est unhold h3\nregress y x if x > 4");
    assert_eq!(after_unhold["rc"], 0, "{after_unhold}");
    let after_earlier = after_unhold["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(after_earlier.len(), 2);
    assert_eq!(after_earlier[0]["depvar"], "y");
    assert_eq!(after_earlier[1]["depvar"], "x");
    assert_eq!(after_unhold["estimation_card"]["depvar"], "y");
    assert_eq!(after_unhold["estimation_card"]["n_obs"], 16.0);
    let after_gen = meta()["estimation_generation"].as_u64().unwrap();
    let g0 = after_earlier[0]["estimation_generation"].as_u64().unwrap();
    let g1 = after_earlier[1]["estimation_generation"].as_u64().unwrap();
    let g2 = after_unhold["estimation_card"]["estimation_generation"]
        .as_u64()
        .unwrap();
    assert_eq!(g2, after_gen);
    assert_ne!(g0, g1);
    assert_ne!(g0, g2);
    assert_ne!(g1, g2);
}

#[test]
fn dropping_stored_estimates_keeps_single_active_card() {
    let harness = start(&Setup::default(), "drop-stored");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "drop-stored", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let meta = || {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "drop-stored-meta", "method": "dataset.meta",
            "params": {}
        }))["result"]
            .clone()
    };
    let setup = eval("set obs 20\ngen x = _n\ngen y = mod(x, 7)");
    assert_eq!(setup["rc"], 0, "{setup}");

    for code in [
        "eststo m1: regress y x\neststo clear",
        "regress y x\nestimates store m1\nestimates drop m1",
        "regress y x\nestimates store m1\nestimates clear",
        "regress y x\nestimates store m1\nestimates drop _all",
    ] {
        let res = eval(code);
        assert_eq!(res["rc"], 0, "{code}: {res}");
        assert!(
            res.get("earlier_estimation_cards").is_none(),
            "drop/clear duplicated or suppressed active card in `{code}`: {res}"
        );
        let active_gen = meta()["estimation_generation"].as_u64().unwrap();
        assert_eq!(res["estimation_card"]["depvar"], "y", "{code}: {res}");
        assert_eq!(
            res["estimation_card"]["estimation_generation"]
                .as_u64()
                .unwrap(),
            active_gen,
            "{code}: {res}"
        );
    }
}

#[test]
fn eclass_repost_and_quiet_display_capture_final_cards() {
    let harness = start(&Setup::default(), "eclass-repost");
    let eval = |code: &str| {
        harness.session.handle_value(serde_json::json!({
            "jsonrpc": "2.0", "id": "eclass-repost", "method": "session.eval",
            "params": { "code": code }
        }))["result"]
            .clone()
    };
    let setup = eval(
        "set obs 20\n\
         gen x = _n\n\
         gen y = mod(x, 7)\n\
         program define myse, eclass\n\
             regress y x\n\
             matrix V2 = e(V) * 4\n\
             ereturn repost V = V2\n\
             ereturn local clustvar \"state\"\n\
         end\n\
         program define adjust_se, eclass\n\
             matrix V2 = e(V) * 4\n\
             ereturn repost V = V2\n\
         end\n\
         program define myest_q, eclass\n\
             quietly regress y x\n\
             ereturn display\n\
         end",
    );
    assert_eq!(setup["rc"], 0, "{setup}");

    let baseline = eval("regress y x");
    assert_eq!(baseline["rc"], 0, "{baseline}");
    let ols_se = baseline["estimation_card"]["coefficients"][0]["std_error"]
        .as_f64()
        .unwrap();

    let solo = eval("myse");
    assert_eq!(solo["rc"], 0, "{solo}");
    let expected_se = solo["estimation_card"]["coefficients"][0]["std_error"]
        .as_f64()
        .unwrap();
    assert!((expected_se - 2.0 * ols_se).abs() < 1e-12);

    let multi = eval("myse\nregress x y");
    assert_eq!(multi["rc"], 0, "{multi}");
    let multi_earlier = multi["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(multi_earlier.len(), 1);
    let captured_se = multi_earlier[0]["coefficients"][0]["std_error"]
        .as_f64()
        .unwrap();
    assert!(
        (captured_se - expected_se).abs() < 1e-12,
        "reposted SE mismatch: captured={captured_se}, expected={expected_se}"
    );
    assert_eq!(multi_earlier[0]["extras"]["clustvar"], "state");
    assert_eq!(multi["estimation_card"]["depvar"], "x");

    let post_adjust = eval("regress y x\nadjust_se\nregress x y");
    assert_eq!(post_adjust["rc"], 0, "{post_adjust}");
    let adj_earlier = post_adjust["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(adj_earlier.len(), 1);
    let adj_se = adj_earlier[0]["coefficients"][0]["std_error"]
        .as_f64()
        .unwrap();
    assert!(
        (adj_se - expected_se).abs() < 1e-12,
        "standalone repost SE mismatch: captured={adj_se}, expected={expected_se}"
    );

    let quiet_disp = eval("myest_q\nregress x y");
    assert_eq!(quiet_disp["rc"], 0, "{quiet_disp}");
    let qd_earlier = quiet_disp["earlier_estimation_cards"].as_array().unwrap();
    assert_eq!(qd_earlier.len(), 1);
    assert_eq!(qd_earlier[0]["depvar"], "y");
    assert_eq!(quiet_disp["estimation_card"]["depvar"], "x");

    let silent = eval("quietly myest_q\nregress x y");
    assert_eq!(silent["rc"], 0, "{silent}");
    assert!(
        silent.get("earlier_estimation_cards").is_none(),
        "quietly eclass estimator leaked card: {silent}"
    );
    assert_eq!(silent["estimation_card"]["depvar"], "x");
}
