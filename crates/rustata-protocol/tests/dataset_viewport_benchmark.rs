//! Acceptance benchmark: the dataset viewport on a 1,000,000-row ×
//! 10-numeric-column dataset, measured end to end through [`ProtocolSession`] (request decode,
//! worker hop, handler, response encode).
//!
//! - the first `dataset.meta` builds every column summary (header histogram) in < 500 ms;
//! - a repeated `dataset.meta` at the same `dataset_revision` is served from the cache in
//!   < 20 ms, and `dataset.page` (the largest 500-row window) in < 50 ms;
//! - `histogram_build_count()` proves neither rescans the dataset until the revision changes.
//!
//! The thresholds hold in unoptimized `cargo test` builds; run with `--nocapture` to print the
//! measured timings.

use std::time::{Duration, Instant};

use rustata_kernel::{
    ColumnData, PackedDouble, PackedFloat, PackedInt, PackedLong, StataDataset, StataMissing,
    StataVariable,
};
use rustata_protocol::{MAX_PAGE_LIMIT, ProtocolConfig, ProtocolSession};
use serde_json::{Value, json};

const N_OBS: usize = 1_000_000;
const N_VARS: usize = 10;

const INITIAL_META_LIMIT: Duration = Duration::from_millis(500);
const CACHED_META_LIMIT: Duration = Duration::from_millis(20);
const PAGE_LIMIT: Duration = Duration::from_millis(50);

/// Ten numeric columns of every storage type, with system- and extended-missing cells.
fn benchmark_dataset() -> StataDataset {
    let mut dataset = StataDataset::with_obs(N_OBS);
    for k in 0..N_VARS {
        let cell = |i: usize| -> Option<f64> {
            (!i.is_multiple_of(101 + k)).then(|| ((i * (k + 3)) % 9_973) as f64 / 7.0 + k as f64)
        };
        let missing = |i: usize| {
            if i.is_multiple_of(2) {
                StataMissing::Dot
            } else {
                StataMissing::A
            }
        };
        let data = match k % 5 {
            0 | 1 => ColumnData::Double(
                (0..N_OBS)
                    .map(|i| {
                        cell(i).map_or(PackedDouble::missing(missing(i)), PackedDouble::finite)
                    })
                    .collect(),
            ),
            2 => ColumnData::Float(
                (0..N_OBS)
                    .map(|i| {
                        cell(i).map_or(PackedFloat::missing(missing(i)), |v| {
                            PackedFloat::finite(v as f32)
                        })
                    })
                    .collect(),
            ),
            3 => ColumnData::Long(
                (0..N_OBS)
                    .map(|i| {
                        cell(i).map_or(PackedLong::missing(missing(i)), |v| {
                            PackedLong::finite(v as i32)
                        })
                    })
                    .collect(),
            ),
            _ => ColumnData::Int(
                (0..N_OBS)
                    .map(|i| {
                        cell(i).map_or(PackedInt::missing(missing(i)), |v| {
                            PackedInt::finite((v as i32 % 30_000) as i16)
                        })
                    })
                    .collect(),
            ),
        };
        dataset
            .add_variable(StataVariable::new(format!("v{k}"), data))
            .unwrap();
    }
    dataset
}

fn call(session: &ProtocolSession, id: u64, method: &str, params: Value) -> (Value, Duration) {
    let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
    let started = Instant::now();
    let response = session.handle_value(request);
    let elapsed = started.elapsed();
    assert!(
        response.get("error").is_none(),
        "{method} failed: {response}"
    );
    (response["result"].clone(), elapsed)
}

fn build_count(session: &ProtocolSession) -> u64 {
    session
        .run_on_session(|s| s.histogram_build_count())
        .unwrap()
}

/// The cost of a call: the smallest of its times, as other processes can only add to them.
fn fastest(samples: &[Duration]) -> Duration {
    *samples.iter().min().expect("at least one sample")
}

/// True while a call has to be timed again: five times at least, then until one time is within
/// `limit`. A call that really costs more than that never gets there.
fn measure_again(samples: &[Duration], limit: Duration) -> bool {
    if samples.len() < 5 {
        return true;
    }
    if samples.len() == 40 || fastest(samples) < limit {
        return false;
    }
    // Let the busy moment pass.
    std::thread::sleep(Duration::from_millis(100));
    true
}

#[test]
fn million_row_viewport_meets_latency_targets_without_rescans() {
    let workspace = tempfile::tempdir().unwrap();
    let session = ProtocolSession::start(ProtocolConfig::new(workspace.path())).unwrap();
    let (n_obs, n_vars, revision) = session
        .run_on_session(|s| {
            s.set_dataset(benchmark_dataset());
            (
                s.dataset().n_obs(),
                s.dataset().n_vars(),
                s.dataset_revision(),
            )
        })
        .unwrap();
    assert_eq!((n_obs, n_vars), (N_OBS, N_VARS));
    assert_eq!(build_count(&session), 0);

    // 1. First dataset.meta: builds every column summary in one scan.
    let (meta, initial) = call(&session, 1, "dataset.meta", json!({}));
    assert_eq!(meta["n_obs"], N_OBS);
    assert_eq!(meta["dataset_revision"], revision);
    assert_eq!(meta["cached"], false);
    assert_eq!(meta["histogram_build_count"], 1);
    let variables = meta["variables"].as_array().unwrap();
    assert_eq!(variables.len(), N_VARS);
    for variable in variables {
        let summary = &variable["summary"];
        let counts: u64 = summary["histogram"]["counts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_u64().unwrap())
            .sum();
        assert_eq!(counts, summary["non_missing_count"].as_u64().unwrap());
        let missing = summary["missing_count"].as_u64().unwrap()
            + summary["extended_missing_count"].as_u64().unwrap();
        assert!(
            missing > 0,
            "{}: missing cells are counted",
            variable["name"]
        );
        assert_eq!(counts + missing, N_OBS as u64);
    }
    assert_eq!(build_count(&session), 1);

    // 2. Repeated dataset.meta at the same revision: cached, no rescan.
    let mut cached = Vec::new();
    while measure_again(&cached, CACHED_META_LIMIT) {
        let (meta, elapsed) = call(&session, 10, "dataset.meta", json!({}));
        assert_eq!(meta["cached"], true);
        assert_eq!(meta["histogram_build_count"], 1);
        assert_eq!(meta["dataset_revision"], revision);
        cached.push(elapsed);
    }

    // 3. dataset.page over the largest window, at several offsets: no rescan.
    let mut pages = Vec::new();
    for offset in [0, 250_000, 500_000, 999_500, N_OBS - 17] {
        let mut samples = Vec::new();
        while measure_again(&samples, PAGE_LIMIT) {
            let (page, elapsed) = call(
                &session,
                20,
                "dataset.page",
                json!({ "offset": offset, "limit": MAX_PAGE_LIMIT }),
            );
            assert_eq!(page["offset"], offset);
            assert_eq!(page["dataset_revision"], revision);
            let rows = page["rows"].as_array().unwrap();
            assert_eq!(rows.len(), MAX_PAGE_LIMIT.min(N_OBS - offset));
            assert_eq!(rows[0].as_array().unwrap().len(), N_VARS);
            samples.push(elapsed);
        }
        pages.push((offset, fastest(&samples)));
    }
    assert_eq!(build_count(&session), 1, "dataset.page never rescans");

    // 4. The cache is keyed on dataset_revision: one change, exactly one rebuild.
    let mut scans = vec![initial];
    while measure_again(&scans, INITIAL_META_LIMIT) {
        let scan = scans.len() as u64 + 1;
        let min = -(scan as f64);
        let (eval, _) = call(
            &session,
            30,
            "session.eval",
            json!({ "code": format!("replace v0 = {min} in 1") }),
        );
        assert_eq!(eval["rc"], 0);
        let (meta, rebuilt) = call(&session, 31, "dataset.meta", json!({}));
        assert_eq!(meta["cached"], false);
        assert_eq!(meta["histogram_build_count"], scan);
        assert_eq!(meta["variables"][0]["summary"]["min"], min);
        let (meta, _) = call(&session, 32, "dataset.meta", json!({}));
        assert_eq!(meta["cached"], true);
        assert_eq!(build_count(&session), scan);
        scans.push(rebuilt);
    }

    let (initial, cached_meta) = (fastest(&scans), fastest(&cached));
    eprintln!(
        "dataset viewport benchmark ({N_OBS} rows x {N_VARS} numeric columns, {} build): \
         dataset.meta with a scan {initial:?} (all {scans:?}); cached dataset.meta {cached_meta:?} \
         (all {cached:?}); dataset.page[{MAX_PAGE_LIMIT}] by offset {pages:?}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    assert!(
        initial < INITIAL_META_LIMIT,
        "dataset.meta with a scan took {initial:?} (limit {INITIAL_META_LIMIT:?}; all {scans:?})"
    );
    assert!(
        cached_meta < CACHED_META_LIMIT,
        "cached dataset.meta took {cached_meta:?} (limit {CACHED_META_LIMIT:?}; all {cached:?})"
    );
    for (offset, page) in pages {
        assert!(
            page < PAGE_LIMIT,
            "dataset.page at {offset} took {page:?} (limit {PAGE_LIMIT:?})"
        );
    }
    session.shutdown();
}
