//! Worker-side method dispatch: everything here runs on the session's worker thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use rustata_kernel::session::cancel::EstimationEvent;
use rustata_kernel::{
    ExecutionOutcome, OutputSink, PlotSpec, SessionError, StataScalar, StataSession, WindowRequest,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::card::{EstimationCard, ExportFormat};
use crate::events::EventKind;
use crate::rpc::{Params, RpcError, RpcRequest};
use crate::worker::Shared;
use crate::{codes, dataset_view, files, inspect, paths};

/// Methods executed (serially) on the worker thread.
pub(crate) const WORKER_METHODS: [&str; 18] = [
    "session.eval",
    "session.run_file",
    "session.inspect",
    "dataset.meta",
    "dataset.page",
    "dataset.summary",
    "dataset.merge_counts",
    "dataset.first_panel_gap",
    "estimation.card",
    "estimation.export",
    "plots.list",
    "plots.get",
    "files.list",
    "files.read_do",
    "files.write_do",
    "files.open_dta",
    "files.import_data",
    "files.save_dta",
];

/// Methods answered immediately on the caller's thread (never queued behind running work).
pub(crate) const OUT_OF_BAND_METHODS: [&str; 3] = ["session.cancel", "session.info", "events.poll"];

/// Observable session state compared before and after each job.
pub(crate) struct StateMark {
    dataset_revision: u64,
    structural_revision: u64,
    estimation_generation: u64,
    working_directory: std::path::PathBuf,
    plot_ids: Vec<String>,
}

impl StateMark {
    pub(crate) fn take(session: &StataSession) -> Self {
        Self {
            dataset_revision: session.dataset_revision(),
            structural_revision: session.structural_revision(),
            estimation_generation: session.estimation_generation(),
            working_directory: session.working_directory().to_path_buf(),
            plot_ids: session.plots().iter().map(|plot| plot.id.clone()).collect(),
        }
    }

    fn new_plots<'a>(&self, session: &'a StataSession) -> Vec<&'a PlotSpec> {
        session
            .plots()
            .iter()
            .filter(|plot| !self.plot_ids.contains(&plot.id))
            .collect()
    }

    /// Push `plot_added` and `state_changed` events for what changed since `self`.
    pub(crate) fn publish_changes(&self, session: &StataSession, shared: &Shared, id: &Value) {
        for plot in self.new_plots(session) {
            shared
                .events
                .push(EventKind::PlotAdded, id.clone(), json!({ "plot": plot }));
        }
        let mut changes = Vec::new();
        if session.dataset_revision() != self.dataset_revision {
            changes.push("dataset");
        }
        if session.structural_revision() != self.structural_revision {
            changes.push("structure");
        }
        if session.estimation_generation() != self.estimation_generation {
            changes.push("estimation");
        }
        if session.working_directory() != self.working_directory {
            changes.push("working_directory");
        }
        if !changes.is_empty() {
            shared.events.push(
                EventKind::StateChanged,
                id.clone(),
                json!({
                    "changes": changes,
                    "dataset_revision": session.dataset_revision(),
                    "structural_revision": session.structural_revision(),
                    "n_obs": session.dataset().n_obs(),
                    "n_vars": session.dataset().n_vars(),
                    "estimation_generation": session.estimation_generation(),
                    "working_directory": working_directory_display(session, shared),
                }),
            );
        }
    }
}

fn working_directory_display(session: &StataSession, shared: &Shared) -> String {
    path_display(session, shared, session.working_directory())
}

/// `path` as the `files.*` methods write it and take it.
fn path_display(session: &StataSession, shared: &Shared, path: &Path) -> String {
    if let Some(root) = shared.open_root() {
        return paths::display(root, &paths::locate(root, path));
    }
    let relative = match session.memory_fs() {
        Some(mem_fs) => mem_fs.display_relative(path),
        None => session.workspace_policy().display_relative(path),
    };
    relative.unwrap_or_else(|| path.display().to_string())
}

/// What `browse`, `edit` and `doedit` ask the workbench to bring into view.
fn window_json(session: &StataSession, shared: &Shared, request: WindowRequest) -> Value {
    match request {
        WindowRequest::Data {
            variable,
            observation,
            value_labels,
        } => json!({
            "window": "data",
            "variable": variable,
            "observation": observation,
            "value_labels": value_labels,
        }),
        WindowRequest::Editor { path } => json!({
            "window": "editor",
            "path": path.map(|path| path_display(session, shared, &path)),
        }),
    }
}

/// The diagnostic text of a kernel error, without the `(r(#))` suffix.
pub(crate) fn error_text(err: &SessionError) -> String {
    match err {
        SessionError::NotImplemented { command, .. } => format!("not implemented: {command}"),
        SessionError::SyntaxError { message, .. }
        | SessionError::TypeMismatch { message, .. }
        | SessionError::MacroError { message, .. }
        | SessionError::ProgramError { message, .. }
        | SessionError::IoError { message, .. }
        | SessionError::RuntimeError { message, .. } => message.clone(),
    }
}

/// Truncate `text` to at most `max` bytes on a character boundary.
fn truncate_output(mut text: String, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let mut cut = max;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    (text, true)
}

/// Maximum number of earlier estimation cards retained per execution.
const MAX_EARLIER_ESTIMATION_CARDS: usize = 50;

/// Serialized JSON byte budget for `earlier_estimation_cards` (matching the default output cap).
const MAX_EARLIER_ESTIMATION_CARDS_BYTES: usize = 256 * 1024;

/// Conservative minimum JSON bytes per coefficient row, to skip wide cards that cannot fit.
const MIN_COEF_JSON_BYTES: usize = 100;

/// Estimator-specific details captured alongside a regression card while its `e()` is active.
#[derive(Serialize)]
struct WireCardExtras {
    #[serde(skip_serializing_if = "Option::is_none")]
    absorbed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    clustvar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_singletons: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rkf: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    widstat: Option<f64>,
}

impl WireCardExtras {
    fn from_session(session: &StataSession) -> Option<Self> {
        let e = session.e_returns();
        let nonempty = |name: &str| {
            e.macros
                .get(name)
                .filter(|value| !value.trim().is_empty())
                .cloned()
        };
        let finite = |name: &str| match e.scalars.get(name) {
            Some(StataScalar::Float(v)) if v.is_finite() => Some(*v),
            _ => None,
        };
        let absorbed = nonempty("absvars")
            .or_else(|| nonempty("absvar"))
            .or_else(|| nonempty("extended_absvars"));
        let clustvar = nonempty("clustvar");
        let num_singletons = finite("num_singletons");
        let rkf = finite("rkf");
        let widstat = finite("widstat");
        if absorbed.is_none()
            && clustvar.is_none()
            && num_singletons.is_none()
            && rkf.is_none()
            && widstat.is_none()
        {
            return None;
        }
        Some(Self {
            absorbed,
            clustvar,
            num_singletons,
            rkf,
            widstat,
        })
    }
}

/// An [`EstimationCard`] together with the `e()` extras that disappear once a later fit runs.
#[derive(Serialize)]
struct CapturedCard {
    #[serde(flatten)]
    card: EstimationCard,
    #[serde(skip_serializing_if = "Option::is_none")]
    extras: Option<WireCardExtras>,
    #[serde(skip)]
    encoded_bytes: usize,
}

impl CapturedCard {
    fn from_session(session: &StataSession) -> Option<Self> {
        let card = EstimationCard::from_session(session, None)?;
        let extras = WireCardExtras::from_session(session);
        Some(Self {
            card,
            extras,
            encoded_bytes: 0,
        })
    }
}

struct CapturedCards {
    cards: Vec<CapturedCard>,
    bytes: usize,
    capped: bool,
    generation_before: u64,
    active_captured_gen: Option<u64>,
    suppressed_gen: Option<u64>,
    gen_to_card: HashMap<u64, usize>,
    stored_cards: HashMap<String, usize>,
}

impl CapturedCards {
    fn new(generation_before: u64) -> Self {
        Self {
            cards: Vec::new(),
            // Reserve 2 bytes for the JSON array brackets `[]`.
            bytes: 2,
            capped: false,
            generation_before,
            active_captured_gen: None,
            suppressed_gen: None,
            gen_to_card: HashMap::new(),
            stored_cards: HashMap::new(),
        }
    }
}

struct RestoreSink<'a> {
    session: &'a mut StataSession,
    previous: Option<OutputSink>,
}

impl Drop for RestoreSink<'_> {
    fn drop(&mut self) {
        self.session.set_output_sink(self.previous.take());
    }
}

fn session_has_estimation_card(session: &StataSession) -> bool {
    let e = session.e_returns();
    e.macros.get("cmd").is_some_and(|c| !c.trim().is_empty())
        && e.matrices
            .get("b")
            .is_some_and(|b| b.rows == 1 && b.cols > 0)
}

fn observe_estimation(
    session: &StataSession,
    event: EstimationEvent,
    cards: &Mutex<CapturedCards>,
) {
    match event {
        EstimationEvent::Restored => {
            let current = session.estimation_generation();
            let stored_name = session
                .e_returns()
                .macros
                .get("_estimates_name")
                .filter(|name| !name.is_empty())
                .cloned();
            let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
            let matched = state
                .gen_to_card
                .get(&current)
                .copied()
                .or_else(|| {
                    stored_name
                        .as_deref()
                        .and_then(|name| state.stored_cards.get(name).copied())
                })
                .filter(|&idx| idx < state.cards.len());
            if let Some(idx) = matched {
                state.cards[idx].card.estimation_generation = current;
                state.gen_to_card.insert(current, idx);
                state.active_captured_gen = Some(current);
                state.suppressed_gen = Some(current);
            } else {
                state.active_captured_gen = None;
                state.suppressed_gen = None;
            }
        }
        EstimationEvent::Retagged {
            previous,
            stored_name,
        } => {
            let current = session.estimation_generation();
            let has_card = session_has_estimation_card(session);
            let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
            let matched = state
                .gen_to_card
                .get(&previous)
                .copied()
                .filter(|&idx| idx < state.cards.len());
            if let Some(name) = stored_name {
                if let Some(idx) = matched {
                    state.stored_cards.insert(name, idx);
                } else {
                    state.stored_cards.remove(&name);
                }
            }
            if current == previous {
                return;
            }
            if !has_card {
                if state.suppressed_gen == Some(previous) {
                    state.suppressed_gen = None;
                }
                if state.active_captured_gen == Some(previous) {
                    state.active_captured_gen = None;
                }
                return;
            }
            if state.suppressed_gen == Some(previous) {
                state.suppressed_gen = Some(current);
            }
            if state.active_captured_gen == Some(previous) {
                state.active_captured_gen = Some(current);
            }
            if let Some(idx) = matched {
                state.cards[idx].card.estimation_generation = current;
                state.gen_to_card.insert(current, idx);
            }
        }
        EstimationEvent::Updated => {
            let generation = session.estimation_generation();
            let idx = {
                let state = cards.lock().unwrap_or_else(PoisonError::into_inner);
                if state.active_captured_gen != Some(generation) {
                    return;
                }
                let Some(idx) = state
                    .gen_to_card
                    .get(&generation)
                    .copied()
                    .filter(|&i| i < state.cards.len())
                else {
                    return;
                };
                idx
            };
            let Some(mut captured) = CapturedCard::from_session(session) else {
                return;
            };
            let Ok(encoded) = serde_json::to_vec(&captured) else {
                return;
            };
            let added_bytes = encoded.len().saturating_add(20);
            let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
            if state.active_captured_gen != Some(generation)
                || idx >= state.cards.len()
                || state.cards[idx].card.estimation_generation != generation
            {
                return;
            }
            let next_bytes = state
                .bytes
                .saturating_sub(state.cards[idx].encoded_bytes)
                .saturating_add(added_bytes);
            if next_bytes > MAX_EARLIER_ESTIMATION_CARDS_BYTES {
                return;
            }
            state.bytes = next_bytes;
            captured.encoded_bytes = added_bytes;
            state.cards[idx] = captured;
        }
        EstimationEvent::Fit => {
            let generation = session.estimation_generation();
            let remaining = {
                let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
                if generation == state.generation_before
                    || state.active_captured_gen == Some(generation)
                    || state.gen_to_card.contains_key(&generation)
                {
                    return;
                }
                state.suppressed_gen = None;
                state.active_captured_gen = None;
                if state.capped {
                    return;
                }
                if state.cards.len() >= MAX_EARLIER_ESTIMATION_CARDS {
                    state.capped = true;
                    return;
                }
                MAX_EARLIER_ESTIMATION_CARDS_BYTES.saturating_sub(state.bytes)
            };
            if session.e_returns().matrices.get("b").is_some_and(|b| {
                b.rows == 1 && b.cols.saturating_mul(MIN_COEF_JSON_BYTES) > remaining
            }) {
                cards.lock().unwrap_or_else(PoisonError::into_inner).capped = true;
                return;
            }
            let Some(mut captured) = CapturedCard::from_session(session) else {
                return;
            };
            let Ok(encoded) = serde_json::to_vec(&captured) else {
                return;
            };
            let stored_name = session
                .e_returns()
                .macros
                .get("_estimates_name")
                .filter(|name| !name.is_empty())
                .cloned();
            // Reserve comma plus headroom for `u64` generation digit growth on retag.
            let added_bytes = encoded.len().saturating_add(20);
            let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
            if state.capped
                || state.active_captured_gen == Some(generation)
                || state.gen_to_card.contains_key(&generation)
            {
                return;
            }
            if state.cards.len() >= MAX_EARLIER_ESTIMATION_CARDS
                || state.bytes.saturating_add(added_bytes) > MAX_EARLIER_ESTIMATION_CARDS_BYTES
            {
                state.capped = true;
                return;
            }
            state.bytes = state.bytes.saturating_add(added_bytes);
            captured.encoded_bytes = added_bytes;
            let idx = state.cards.len();
            state.cards.push(captured);
            state.gen_to_card.insert(generation, idx);
            if let Some(name) = stored_name {
                state.stored_cards.insert(name, idx);
            }
            state.active_captured_gen = Some(generation);
        }
    }
}

/// Execute code through `run` and build the `session.eval` / `session.run_file` result.
fn execute(
    session: &mut StataSession,
    shared: &Shared,
    id: &Value,
    run: impl FnOnce(&mut StataSession) -> Result<ExecutionOutcome, SessionError>,
) -> Value {
    let generation_before = session.estimation_generation();
    let plots_before: Vec<String> = session.plots().iter().map(|p| p.id.clone()).collect();
    session.take_failed_command();
    let started = Instant::now();
    let cards = Arc::new(Mutex::new(CapturedCards::new(generation_before)));
    let result = {
        let sink = session.output_sink().cloned();
        if let Some(output) = sink.clone() {
            let cards = Arc::clone(&cards);
            session.set_output_sink(Some(output.with_estimation(move |session, event| {
                observe_estimation(session, event, &cards);
            })));
        }
        let guard = RestoreSink {
            session,
            previous: sink,
        };
        run(guard.session)
    };
    let (mut earlier, active_captured_gen, suppressed_gen) = {
        let mut state = cards.lock().unwrap_or_else(PoisonError::into_inner);
        (
            std::mem::take(&mut state.cards),
            state.active_captured_gen,
            state.suppressed_gen,
        )
    };
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (output, output_truncated) =
        truncate_output(session.take_output(), shared.max_output_bytes);
    // `Ok` means the code ran to completion (`capture` may have left `_rc` non-zero, which is
    // not a failure of the request); `exit #` with a non-zero code and errors arrive as `Err`.
    let (rc, error) = match &result {
        Ok(_) => (0, None),
        Err(err) => (err.rc(), Some(err)),
    };
    let cancelled = error.is_some_and(SessionError::is_interrupted);
    let command = session.take_failed_command();
    let error_json = error.map(|err| {
        let raw_message = error_text(err);
        let mut obj = json!({ "rc": err.rc(), "message": raw_message, "command": command });
        if let Some(diag) = rustata_kernel::commands::pkg_mirror::parse_binary_package_diagnostic(
            err.rc(),
            &raw_message,
        ) {
            if !raw_message.contains("\nWhy: ") {
                obj["message"] = json!(diag.format_cli_message());
            }
            if let Ok(val) = serde_json::to_value(diag) {
                obj["diagnostic"] = val;
            }
        }
        obj
    });
    if cancelled {
        shared.events.push(
            EventKind::Cancelled,
            id.clone(),
            json!({ "rc": rc, "message": rustata_kernel::session::INTERRUPTED_MESSAGE }),
        );
    } else if rc != 0 {
        shared.events.push(
            EventKind::Error,
            id.clone(),
            error_json
                .clone()
                .unwrap_or_else(|| json!({ "rc": rc, "message": "", "command": command })),
        );
    }
    let current_generation = session.estimation_generation();
    let estimation_changed = current_generation != generation_before;
    let active_is_last_earlier = active_captured_gen == Some(current_generation)
        && earlier
            .last()
            .is_some_and(|c| c.card.estimation_generation == current_generation);
    let final_suppressed = suppressed_gen == Some(current_generation)
        && !earlier.is_empty()
        && !active_is_last_earlier;
    let estimation_card = if estimation_changed && !final_suppressed {
        CapturedCard::from_session(session)
            .and_then(|card| serde_json::to_value(card).ok())
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    // Keep the existing final card, including any subsequent changes to e().
    if !estimation_card.is_null() && active_is_last_earlier {
        earlier.pop();
    }
    let plots_added: Vec<String> = session
        .plots()
        .iter()
        .filter(|plot| !plots_before.contains(&plot.id))
        .map(|plot| plot.id.clone())
        .collect();
    let windows: Vec<Value> = session
        .take_window_requests()
        .into_iter()
        .map(|request| window_json(session, shared, request))
        .collect();
    let mut response = json!({
        "rc": rc,
        "ok": rc == 0,
        "cancelled": cancelled,
        "output": output,
        "output_truncated": output_truncated,
        "error": error_json,
        "dataset_revision": session.dataset_revision(),
        "structural_revision": session.structural_revision(),
        "n_obs": session.dataset().n_obs(),
        "n_vars": session.dataset().n_vars(),
        "estimation_changed": estimation_changed,
        "estimation_card": estimation_card,
        "plots_added": plots_added,
        "windows": windows,
        "duration_ms": duration_ms,
    });
    if !earlier.is_empty() {
        response["earlier_estimation_cards"] = json!(earlier);
    }
    response
}

fn level_param(params: &Params<'_>) -> Result<Option<f64>, RpcError> {
    let level = params.u64_or("level", 0)?;
    match level {
        0 => Ok(None),
        10..=99 => Ok(Some(level as f64)),
        _ => Err(RpcError::invalid_params(
            "params.level must be an integer between 10 and 99",
        )),
    }
}

fn card(session: &StataSession, params: &Params<'_>) -> Result<EstimationCard, RpcError> {
    EstimationCard::from_session(session, level_param(params)?).ok_or_else(|| {
        RpcError::new(
            codes::NO_ESTIMATES,
            "no estimation results with e(b) are active",
        )
        .with_data(json!({ "rc": 301 }))
    })
}

/// Run one worker method.
pub(crate) fn dispatch(
    session: &mut StataSession,
    shared: &Shared,
    request: &RpcRequest,
) -> Result<Value, RpcError> {
    let id = &request.id;
    let raw_params = &request.params;
    let params = Params::new(raw_params);
    match request.method.as_str() {
        "session.eval" => {
            let code = params.required_str("code")?.to_string();
            // Lines from an editor, where several commands restore what they preserve.
            let selection = params.bool_or("selection", false)?;
            Ok(execute(session, shared, id, |session| match selection {
                true => session.eval_selection(&code),
                false => session.eval(&code),
            }))
        }
        "session.run_file" => {
            let raw = params.required_str("path")?;
            let resolved = files_run_path(session, shared.open_root(), raw)?;
            Ok(execute(session, shared, id, |session| {
                session.run_do_file(&resolved)
            }))
        }
        "session.inspect" => Ok(inspect::inspect(
            session,
            &working_directory_display(session, shared),
        )),
        "dataset.meta" => dataset_view::meta(session, raw_params),
        "dataset.page" => dataset_view::page(session, raw_params),
        "dataset.summary" => dataset_view::summary(session, raw_params),
        "dataset.merge_counts" => dataset_view::merge_counts(session, raw_params),
        "dataset.first_panel_gap" => dataset_view::first_panel_gap_rpc(session),
        "estimation.card" => {
            let card = card(session, &params)?;
            serde_json::to_value(card).map_err(|err| RpcError::internal(err.to_string()))
        }
        "estimation.export" => {
            let format_name = params.required_str("format")?;
            let format = ExportFormat::parse(format_name).ok_or_else(|| {
                RpcError::invalid_params(
                    "params.format must be one of \"latex\", \"markdown\", \"csv\"",
                )
            })?;
            let card = card(session, &params)?;
            Ok(json!({ "format": format, "content": card.export(format) }))
        }
        "plots.list" => Ok(json!({ "plots": session.plots() })),
        "plots.get" => {
            let plot_id = params.optional_str("id")?;
            let plot = match plot_id {
                Some(plot_id) => session.plots().iter().find(|plot| plot.id == plot_id),
                None => session.latest_plot(),
            };
            plot.map(|plot| json!({ "plot": plot })).ok_or_else(|| {
                RpcError::invalid_params(format!(
                    "plot {} not found",
                    plot_id.unwrap_or("(latest)")
                ))
            })
        }
        "files.list" => files::list(session, shared.open_root(), raw_params),
        "files.read_do" => files::read_do(session, shared.open_root(), raw_params),
        "files.write_do" => files::write_do(session, shared.open_root(), raw_params),
        "files.open_dta" => files::open_dta(session, shared.open_root(), raw_params),
        "files.import_data" => files::import_data(session, shared.open_root(), raw_params),
        "files.save_dta" => files::save_dta(session, shared.open_root(), raw_params),
        other => Err(RpcError::new(
            codes::METHOD_NOT_FOUND,
            format!("method not found: {other}"),
        )),
    }
}

/// `session.run_file` path: a workspace do-file (missing extension means `.do`).
fn files_run_path(
    session: &StataSession,
    open_root: Option<&Path>,
    raw: &str,
) -> Result<PathBuf, RpcError> {
    let value = json!({ "path": raw });
    let read = files::read_do_path(session, open_root, &value)?;
    Ok(read)
}
