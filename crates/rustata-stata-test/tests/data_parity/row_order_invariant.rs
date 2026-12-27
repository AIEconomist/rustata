//! Row-order-invariant outputs, offline.
//!
//! A locked output written right after an unstable sort (W3-3 `regressors.csv` / `IFbounds.csv`,
//! W3-4 `attrition_check.dta` / `main_reg_data.dta`) has a row order set by the engine's tie
//! stream, not by the replication code. Such an output, once flagged, compares as its exact
//! schema (CSV header / `.dta` variables, types, labels, formats, sort keys and `_N`) in place
//! plus a 1-to-1, tolerance-robust row multiset; every unflagged output stays row-ordered.
//! These tests pin both directions: a permutation passes only when flagged, and a changed,
//! duplicated or dropped row, a moved missing value, or reordered columns fail even when flagged.
//! The multiset digests and the order-invariant semantic aggregates that bind Rustata's
//! benchmark repetitions to the live stata-se run are permutation-invariant and change-sensitive.

use std::collections::BTreeMap;
use std::fs;

use rustata_kernel::StataSession;
use rustata_stata_test::bundles::{
    self, ExpectedOutput, FrozenCandidate, LockedExpectedOutput, LockedWorkflow, MultisetDigests,
    SemanticReference, multiset_digests, quantize_cell, quantize_value, semantic_reference,
    verify_multiset_digests, verify_semantic_reference, verify_semantic_reference_order_invariant,
};
use rustata_stata_test::report::{BenchEngine, LiveMultisetDigests, verify_bench_outputs};
use rustata_stata_test::{
    CapturedObservation, DiffCase, OutputDecoder, ParityReport, compare_observations,
    read_dta_snapshot,
};

const CSV: &str = "out.csv";
const DTA: &str = "out.dta";
const ABS: f64 = 0.0;
const REL: f64 = 1e-6;

fn case(path: &str, decoder: OutputDecoder, flagged: bool) -> DiffCase {
    let mut case = DiffCase::new("row_multiset", "display 1\n* @OBSERVE\n")
        .capture_output_files([path])
        .with_output_decoder(path, decoder)
        .with_output_tolerance(path, ABS, REL);
    if flagged {
        case = case.with_row_order_invariant_output(path);
    }
    case.validate().expect("valid case");
    case
}

fn observe(path: &str, bytes: &[u8]) -> CapturedObservation {
    let mut observation = CapturedObservation::empty_completed(0);
    observation
        .output_files
        .insert(path.to_string(), bytes.to_vec());
    observation
}

fn parity(case: &DiffCase, path: &str, reference: &[u8], candidate: &[u8]) -> Result<(), String> {
    compare_observations(case, &observe(path, reference), &observe(path, candidate))
        .map_err(|report: ParityReport| report.to_string())
}

fn csv_parity(flagged: bool, reference: &str, candidate: &str) -> Result<(), String> {
    let case = case(CSV, OutputDecoder::CsvTable, flagged);
    parity(&case, CSV, reference.as_bytes(), candidate.as_bytes())
}

fn dta_parity(flagged: bool, reference: &[u8], candidate: &[u8]) -> Result<(), String> {
    let case = case(DTA, OutputDecoder::Dta, flagged);
    parity(&case, DTA, reference, candidate)
}

const REF_CSV: &str = "id,group,value,label\n\
1,1,0.5,a\n\
2,1,0.25,b\n\
3,2,1.75,c\n\
4,2,1.75,c\n\
5,3,-2,\n\
6,3,,d\n";

/// `REF_CSV` with its data rows in another order (the header stays first).
const PERMUTED_CSV: &str = "id,group,value,label\n\
4,2,1.75,c\n\
6,3,,d\n\
1,1,0.5,a\n\
5,3,-2,\n\
3,2,1.75,c\n\
2,1,0.25,b\n";

#[test]
fn csv_permutation_passes_only_when_flagged() {
    csv_parity(true, REF_CSV, REF_CSV).expect("identical");
    csv_parity(true, REF_CSV, PERMUTED_CSV).expect("a flagged output accepts a row permutation");
    let err = csv_parity(false, REF_CSV, PERMUTED_CSV)
        .expect_err("an unflagged output stays row-ordered");
    assert!(err.contains("output_files[out.csv]"), "{err}");
}

#[test]
fn csv_row_multiset_rejects_changed_duplicated_dropped_rows_and_moved_columns() {
    let cases = [
        // A changed cell beyond the tolerance.
        ("changed cell", PERMUTED_CSV.replace("2,1,0.25,b", "2,1,0.26,b")),
        // A changed string cell.
        ("changed label", PERMUTED_CSV.replace("1,1,0.5,a", "1,1,0.5,z")),
        // One row duplicated in place of another (same row count).
        ("duplicated row", PERMUTED_CSV.replace("2,1,0.25,b", "1,1,0.5,a")),
        // A row dropped.
        ("dropped row", PERMUTED_CSV.replace("5,3,-2,\n", "")),
        // A row added.
        ("added row", format!("{PERMUTED_CSV}7,4,1,e\n")),
        // A missing value moved to another row (same multiset of columns, different rows).
        (
            "moved missing",
            PERMUTED_CSV
                .replace("6,3,,d", "6,3,-2,d")
                .replace("5,3,-2,", "5,3,,"),
        ),
        // Two values swapped between rows (column sums / min / max unchanged).
        (
            "swapped values",
            PERMUTED_CSV
                .replace("1,1,0.5,a", "1,1,0.25,a")
                .replace("2,1,0.25,b", "2,1,0.5,b"),
        ),
        // Columns reordered consistently in the header and every row.
        (
            "reordered columns",
            "group,id,value,label\n2,4,1.75,c\n3,6,,d\n1,1,0.5,a\n3,5,-2,\n2,3,1.75,c\n1,2,0.25,b\n"
                .to_string(),
        ),
        // The header changed.
        ("renamed column", PERMUTED_CSV.replace("value,label", "val,label")),
        // A number where the reference has text.
        ("text vs number", PERMUTED_CSV.replace("4,2,1.75,c", "4,2,1.75,1")),
    ];
    for (what, candidate) in cases {
        assert_ne!(candidate, PERMUTED_CSV, "{what}: the edit applies");
        let err = csv_parity(true, REF_CSV, &candidate)
            .expect_err(&format!("{what} must fail a flagged output"));
        assert!(err.contains("out.csv"), "{what}: {err}");
    }
}

#[test]
fn csv_row_multiset_pairs_within_tolerance_without_a_greedy_trap() {
    // Within tolerance after a permutation.
    let nudged = PERMUTED_CSV.replace("2,1,0.25,b", "2,1,0.2500000001,b");
    csv_parity(true, REF_CSV, &nudged).expect("within-tolerance cells pair");
    // Greedy trap: pairing the exact `1` first leaves 1.0000008 vs 0.9999992 (1.6e-6 apart,
    // beyond rel 1e-6); the maximum matching pairs 1 <-> 0.9999992 and 1.0000008 <-> 1.
    let reference = "x\n1\n1.0000008\n";
    let candidate = "x\n0.9999992\n1\n";
    csv_parity(true, reference, candidate).expect("augmenting paths find the 1-to-1 pairing");
    // ... but there is no 1-to-1 pairing once both candidates sit on the same side.
    csv_parity(true, reference, "x\n0.9999992\n0.9999991\n")
        .expect_err("two candidates cannot share one reference row");
    // Identical rows pair one-to-one: two copies never cover three.
    csv_parity(true, "x,y\n1,a\n1,a\n2,b\n", "x,y\n1,a\n2,b\n2,b\n")
        .expect_err("row multiplicities must match");
    csv_parity(true, "x,y\n1,a\n1,a\n2,b\n", "x,y\n2,b\n1,a\n1,a\n")
        .expect("duplicate rows permute");
}

fn kernel_dta(script: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(&format!("clear\n{script}\nsave \"d.dta\", replace\n"))
        .unwrap();
    fs::read(dir.path().join("d.dta")).unwrap()
}

/// Six rows keyed by `id` (the given expression of `_n`), with a tied `grp`, a double with one
/// missing value (at `missing_id`), a labelled string, and a per-row `extra` adjustment.
fn dta(id: &str, missing_id: u32, extra: &str) -> Vec<u8> {
    kernel_dta(&format!(
        "set obs 6\n\
         gen long id = {id}\n\
         gen byte grp = ceil(id/2)\n\
         gen double value = id/4 + {extra}\n\
         replace value = . if id == {missing_id}\n\
         gen str3 label = \"g\" + string(grp)\n\
         label variable value \"the value\"\n"
    ))
}

fn ref_dta() -> Vec<u8> {
    dta("_n", 3, "0")
}

fn permuted_dta() -> Vec<u8> {
    dta("7 - _n", 3, "0")
}

#[test]
fn dta_permutation_passes_only_when_flagged() {
    let (reference, permuted) = (ref_dta(), permuted_dta());
    assert_ne!(reference, permuted, "the permutation changes the bytes");
    dta_parity(true, &reference, &reference).expect("identical");
    dta_parity(true, &reference, &permuted).expect("a flagged .dta accepts a row permutation");
    let err =
        dta_parity(false, &reference, &permuted).expect_err("an unflagged .dta stays row-ordered");
    assert!(err.contains("output_files[out.dta]"), "{err}");
}

#[test]
fn dta_row_multiset_rejects_changed_duplicated_dropped_rows_and_schema_drift() {
    let reference = ref_dta();
    let cases = [
        ("changed cell", dta("7 - _n", 3, "(id == 2) * 0.01")),
        ("cell changed by 1e-3", dta("7 - _n", 3, "(id == 2) * 1e-3")),
        ("moved missing", dta("7 - _n", 4, "0")),
        ("duplicated row", dta("cond(_n == 1, 2, 7 - _n)", 3, "0")),
        (
            "dropped row",
            kernel_dta(
                "set obs 5\ngen long id = 7 - _n\ngen byte grp = ceil(id/2)\n\
                 gen double value = id/4\nreplace value = . if id == 3\n\
                 gen str3 label = \"g\" + string(grp)\nlabel variable value \"the value\"\n",
            ),
        ),
        (
            "reordered columns",
            kernel_dta(
                "set obs 6\ngen byte grp = ceil((7 - _n)/2)\ngen long id = 7 - _n\n\
                 gen double value = id/4\nreplace value = . if id == 3\n\
                 gen str3 label = \"g\" + string(grp)\nlabel variable value \"the value\"\n",
            ),
        ),
        (
            "changed storage type",
            kernel_dta(
                "set obs 6\ngen double id = 7 - _n\ngen byte grp = ceil(id/2)\n\
                 gen double value = id/4\nreplace value = . if id == 3\n\
                 gen str3 label = \"g\" + string(grp)\nlabel variable value \"the value\"\n",
            ),
        ),
        (
            "changed variable label",
            kernel_dta(
                "set obs 6\ngen long id = 7 - _n\ngen byte grp = ceil(id/2)\n\
                 gen double value = id/4\nreplace value = . if id == 3\n\
                 gen str3 label = \"g\" + string(grp)\nlabel variable value \"a value\"\n",
            ),
        ),
    ];
    for (what, candidate) in cases {
        let err = dta_parity(true, &reference, &candidate)
            .expect_err(&format!("{what} must fail a flagged .dta"));
        assert!(err.contains("out.dta"), "{what}: {err}");
    }
    // A nudge inside the tolerance (rel 1e-6) still pairs.
    dta_parity(true, &reference, &dta("7 - _n", 3, "(id == 2) * 1e-9"))
        .expect("within-tolerance .dta cells pair");
}

#[test]
fn row_order_invariant_dataset_pairs_e_sample_with_its_row() {
    let snapshot = |bytes: &[u8]| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.dta");
        fs::write(&path, bytes).unwrap();
        read_dta_snapshot(&path).unwrap()
    };
    let observation = |bytes: &[u8], sample: Vec<bool>| {
        let mut o = CapturedObservation::empty_completed(0);
        o.dataset = Some(snapshot(bytes));
        o.sample = Some(sample);
        o
    };
    let dataset_case = |flagged: bool| {
        let case = DiffCase::new("row_multiset_dataset", "display 1\n* @OBSERVE\n")
            .compare_dataset(true)
            .require_sample(true)
            .tolerances(ABS, REL)
            .row_order_invariant_dataset(flagged);
        case.validate().expect("valid case");
        case
    };
    // Reference rows id 1..6 with e(sample) on ids 1, 2, 5; the permutation lists ids 6..1.
    let reference = observation(&ref_dta(), vec![true, true, false, false, true, false]);
    let moved = observation(&permuted_dta(), vec![false, true, false, false, true, true]);
    compare_observations(&dataset_case(true), &reference, &moved)
        .expect("rows permute together with their e(sample) flags");
    compare_observations(&dataset_case(false), &reference, &moved)
        .expect_err("an unflagged dataset stays row-ordered");
    let fixed = observation(&permuted_dta(), vec![true, true, false, false, true, false]);
    let err = compare_observations(&dataset_case(true), &reference, &fixed)
        .expect_err("e(sample) left in place no longer pairs with its rows");
    assert!(err.to_string().contains("dataset.rows"), "{err}");
}

#[test]
fn row_order_flags_are_validated() {
    let base = || {
        DiffCase::new("row_multiset", "display 1\n* @OBSERVE\n")
            .capture_output_files([CSV, "out.txt"])
            .with_output_decoder(CSV, OutputDecoder::CsvTable)
    };
    base()
        .with_row_order_invariant_output(CSV)
        .validate()
        .expect("csv_table");
    let err = base()
        .with_row_order_invariant_output("missing.csv")
        .validate()
        .unwrap_err();
    assert!(err.contains("not in capture_output_files"), "{err}");
    let err = base()
        .with_row_order_invariant_output("out.txt")
        .validate()
        .unwrap_err();
    assert!(err.contains("dta or csv_table"), "{err}");
    let err = base()
        .row_order_invariant_dataset(true)
        .validate()
        .unwrap_err();
    assert!(err.contains("requires compare_dataset"), "{err}");
    let err = base()
        .compare_dataset(true)
        .unordered_tie_keys(["id"])
        .row_order_invariant_dataset(true)
        .validate()
        .unwrap_err();
    assert!(err.contains("mutually exclusive"), "{err}");
}

fn digests(decoder: OutputDecoder, bytes: &[u8]) -> MultisetDigests {
    multiset_digests(decoder, bytes, ABS, REL).expect("multiset digests")
}

#[test]
fn multiset_digests_are_permutation_invariant_and_change_sensitive() {
    let csv = |text: &str| digests(OutputDecoder::CsvTable, text.as_bytes());
    let reference = csv(REF_CSV);
    assert_eq!(reference.rows, 6);
    assert_eq!(
        reference,
        csv(PERMUTED_CSV),
        "a permutation keeps every digest"
    );
    verify_multiset_digests(&reference, &csv(PERMUTED_CSV)).expect("permutation");
    for (what, changed) in [
        ("changed cell", PERMUTED_CSV.replace("2,1,0.25,b", "2,1,0.26,b")),
        ("dropped row", PERMUTED_CSV.replace("5,3,-2,\n", "")),
        ("duplicated row", PERMUTED_CSV.replace("2,1,0.25,b", "1,1,0.5,a")),
        (
            "swapped values",
            PERMUTED_CSV
                .replace("1,1,0.5,a", "1,1,0.25,a")
                .replace("2,1,0.25,b", "2,1,0.5,b"),
        ),
        (
            "reordered columns",
            "group,id,value,label\n2,4,1.75,c\n3,6,,d\n1,1,0.5,a\n3,5,-2,\n2,3,1.75,c\n1,2,0.25,b\n"
                .to_string(),
        ),
    ] {
        verify_multiset_digests(&reference, &csv(&changed))
            .expect_err(&format!("{what} changes the multiset digests"));
    }

    let reference = digests(OutputDecoder::Dta, &ref_dta());
    assert_eq!(reference, digests(OutputDecoder::Dta, &permuted_dta()));
    for (what, changed) in [
        ("changed cell", dta("7 - _n", 3, "(id == 2) * 0.01")),
        ("moved missing", dta("7 - _n", 4, "0")),
        ("duplicated row", dta("cond(_n == 1, 2, 7 - _n)", 3, "0")),
    ] {
        verify_multiset_digests(&reference, &digests(OutputDecoder::Dta, &changed))
            .expect_err(&format!("{what} changes the .dta multiset digests"));
    }
    multiset_digests(OutputDecoder::Bytes, b"x", ABS, REL)
        .expect_err("rows are only defined for dta / csv_table");
}

#[test]
fn order_invariant_semantic_aggregates_skip_only_the_ordered_digests() {
    let sem = |text: &str| {
        semantic_reference(OutputDecoder::CsvTable, text.as_bytes(), ABS, REL).expect("semantic")
    };
    let reference = sem(REF_CSV);
    let permuted = sem(PERMUTED_CSV);
    verify_semantic_reference(&reference, &permuted, ABS, REL)
        .expect_err("the frozen ordered digests pin the row order");
    verify_semantic_reference_order_invariant(&reference, &permuted, ABS, REL)
        .expect("the order-invariant aggregates accept a permutation");
    verify_semantic_reference_order_invariant(
        &reference,
        &sem(&PERMUTED_CSV.replace("2,1,0.25,b", "2,1,0.26,b")),
        ABS,
        REL,
    )
    .expect_err("a changed value moves the numeric sum");
    verify_semantic_reference_order_invariant(
        &reference,
        &sem(&PERMUTED_CSV.replace("5,3,-2,\n", "")),
        ABS,
        REL,
    )
    .expect_err("a dropped row changes the dims");
    // Values swapped between rows keep every aggregate: the multiset digests and the 1-to-1 row
    // match against the live reference engine are what reject them.
    let swapped = PERMUTED_CSV
        .replace("1,1,0.5,a", "1,1,0.25,a")
        .replace("2,1,0.25,b", "2,1,0.5,b");
    verify_semantic_reference_order_invariant(&reference, &sem(&swapped), ABS, REL)
        .expect("aggregates alone cannot see a swap");
    csv_parity(true, REF_CSV, &swapped).expect_err("the row multiset does");
}

// ---------------------------------------------------------------------------------------------
// Benchmark output verification
// ---------------------------------------------------------------------------------------------

/// Staging path of the synthetic `.dta` output the bench fixtures declare.
const BENCH_DTA: &str = "replication_package/data/temp/bench_fixture.dta";

/// The locked W3-4 workflow and its frozen candidate re-declared to ONE synthetic `.dta` output
/// at the locked W3-4 `attrition_check.dta` declaration (tolerance included), with the frozen
/// semantic reference and the live stata-se row multiset computed from `reference`, exactly as
/// `evaluate_workflow_parity` hands them to `verify_bench_outputs`.
struct BenchFixture {
    candidate: FrozenCandidate,
    locked: LockedWorkflow,
    case: DiffCase,
    live: LiveMultisetDigests,
}

fn bench_fixture(reference: &[u8], flagged: bool) -> BenchFixture {
    let frozen = bundles::load_frozen().expect("candidates_frozen.json");
    let manifest = bundles::load_locked_manifest().expect("manifest.json");
    let mut locked = manifest
        .workflows
        .iter()
        .find(|w| w.slot == "W3-4")
        .expect("W3-4")
        .clone();
    let template = locked
        .expected_outputs
        .iter()
        .find(|o| o.relative_staging_path.ends_with("/attrition_check.dta"))
        .expect("W3-4 attrition_check.dta")
        .clone();
    let mut candidate = frozen
        .candidate(&locked.workflow_id)
        .expect("W3-4 frozen candidate")
        .clone();
    let declared = candidate
        .expected_outputs
        .iter()
        .find(|o| o.relative_staging_path == template.relative_staging_path)
        .expect("frozen attrition_check.dta")
        .clone();
    let (abs, rel) = (template.tolerance.abs, template.tolerance.rel);
    candidate.expected_outputs = vec![ExpectedOutput {
        relative_staging_path: BENCH_DTA.to_string(),
        ..declared
    }];
    locked.expected_outputs = vec![LockedExpectedOutput {
        relative_staging_path: BENCH_DTA.to_string(),
        semantic_reference: Some(
            semantic_reference(OutputDecoder::Dta, reference, abs, rel).expect("frozen reference"),
        ),
        row_order_invariant: flagged,
        ..template
    }];
    let mut case = DiffCase::new("bench_fixture", "display 1\n* @OBSERVE\n")
        .capture_output_files([BENCH_DTA])
        .with_output_decoder(BENCH_DTA, OutputDecoder::Dta)
        .with_output_tolerance(BENCH_DTA, abs, rel);
    let mut live = LiveMultisetDigests::new();
    if flagged {
        case = case.with_row_order_invariant_output(BENCH_DTA);
        live.insert(
            BENCH_DTA.to_string(),
            multiset_digests(OutputDecoder::Dta, reference, abs, rel).expect("live multiset"),
        );
    }
    case.validate().expect("valid bench case");
    BenchFixture {
        candidate,
        locked,
        case,
        live,
    }
}

/// `verify_bench_outputs` of one benchmark repetition of `engine` that wrote `produced`.
fn bench_verify(
    reference: &[u8],
    produced: &[u8],
    flagged: bool,
    engine: BenchEngine,
) -> Result<(), String> {
    let fixture = bench_fixture(reference, flagged);
    let outputs = BTreeMap::from([(BENCH_DTA.to_string(), produced.to_vec())]);
    verify_bench_outputs(
        &fixture.candidate,
        &fixture.locked,
        &fixture.case,
        engine,
        &fixture.live,
        &outputs,
    )
}

/// Parity (`compare_observations`) of `produced` against `reference` under the bench case.
fn bench_parity(reference: &[u8], produced: &[u8], flagged: bool) -> Result<(), String> {
    let fixture = bench_fixture(reference, flagged);
    parity(&fixture.case, BENCH_DTA, reference, produced)
}

/// Two IDs (`cond(_n == 1, <ids>)`) of the given storage type as a one-variable `.dta`.
fn two_ids(storage: &str, ids: &str) -> Vec<u8> {
    kernel_dta(&format!(
        "set obs 2\ngen {storage} id = cond(_n == 1, {ids})\n"
    ))
}

/// Integer-storage cells are compared EXACTLY by parity, so no benchmark digest may
/// quantize them. At the locked W3-4 tolerance (rel 1e-6) `100000001` and `100000002` share a
/// quantization bucket, so a quantized integer cell would let a duplicated ID through.
#[test]
fn bench_digests_pin_integer_storage_cells_exactly() {
    let reference = two_ids("long", "100000001, 100000002");
    let duplicated = two_ids("long", "100000001, 100000001");
    let permuted = two_ids("long", "100000002, 100000001");
    let (abs, rel) = bench_fixture(&reference, true)
        .case
        .output_tolerance(BENCH_DTA);
    assert!(
        rel > 0.0 && abs > 0.0,
        "the locked W3-4 tolerance is not zero"
    );
    assert_eq!(
        quantize_value(100_000_001.0, abs, rel),
        quantize_value(100_000_002.0, abs, rel),
        "the hazard: as doubles the two IDs quantize to the same bucket"
    );

    for flagged in [true, false] {
        bench_parity(&reference, &duplicated, flagged)
            .expect_err("parity rejects the duplicated long ID");
        for engine in [BenchEngine::Rustata, BenchEngine::StataSe] {
            bench_verify(&reference, &reference, flagged, engine)
                .unwrap_or_else(|e| panic!("{engine:?} flagged={flagged}: identical: {e}"));
            let err = bench_verify(&reference, &duplicated, flagged, engine).expect_err(&format!(
                "{engine:?} flagged={flagged}: the duplicated long ID must fail the bench"
            ));
            assert!(err.contains(BENCH_DTA), "{err}");
        }
    }
    // A permutation passes only when the output is row-order-invariant (Rustata vs the live
    // stata-se row multiset); a row-ordered output pins the order exactly.
    bench_parity(&reference, &permuted, true).expect("flagged parity accepts the permutation");
    bench_verify(&reference, &permuted, true, BenchEngine::Rustata)
        .expect("a flagged output accepts a row permutation");
    bench_parity(&reference, &permuted, false).expect_err("row-ordered parity pins the order");
    for engine in [BenchEngine::Rustata, BenchEngine::StataSe] {
        bench_verify(&reference, &permuted, false, engine)
            .expect_err("a row-ordered output rejects the permutation");
    }
    bench_verify(&reference, &permuted, true, BenchEngine::StataSe)
        .expect_err("stata-se reproduces even a flagged output row for row");

    // Integer-storage cells change every digest; `double` storage keeps its tolerance: parity
    // accepts the 1e-8 relative drift, and so does the benchmark.
    let multiset = |bytes: &[u8]| multiset_digests(OutputDecoder::Dta, bytes, abs, rel).unwrap();
    verify_multiset_digests(&multiset(&reference), &multiset(&duplicated))
        .expect_err("integer multiset digests");
    let semantic = |bytes: &[u8]| semantic_reference(OutputDecoder::Dta, bytes, abs, rel).unwrap();
    verify_semantic_reference(&semantic(&reference), &semantic(&duplicated), abs, rel)
        .expect_err("integer ordered digests");
    let doubles = two_ids("double", "100000001, 100000002");
    let nudged = two_ids("double", "100000001, 100000001");
    for flagged in [true, false] {
        bench_parity(&doubles, &nudged, flagged).expect("double storage within tolerance");
        bench_verify(&doubles, &nudged, flagged, BenchEngine::Rustata)
            .expect("the benchmark keeps the double tolerance");
    }
    assert_ne!(
        quantize_cell(100_000_001.0, "1.00000001e8", true, abs, rel),
        quantize_cell(100_000_002.0, "1.00000002e8", true, abs, rel),
        "integer storage is quantized at zero tolerance"
    );
}

/// A `.dta` carrying every kind of metadata parity compares exactly. `edit` replaces one
/// snippet (it must apply exactly once) before the script runs.
fn metadata_dta(edit: Option<(&str, &str)>) -> Vec<u8> {
    let base = "set obs 3\n\
                gen long id = _n\n\
                gen byte _merge = _n\n\
                gen double value = _n / 4\n\
                label define _merge 1 \"Master only (1)\" 2 \"Using only (2)\" 3 \"Matched (3)\"\n\
                label values _merge _merge\n\
                label variable value \"the value\"\n\
                format value %9.0g\n\
                label data \"W3-4 bench fixture\"\n\
                char _dta[source] \"fixture\"\n\
                char value[unit] \"points\"\n\
                sort id\n";
    let script = match edit {
        Some((from, to)) => {
            assert_eq!(base.matches(from).count(), 1, "edit {from:?} applies once");
            base.replacen(from, to, 1)
        }
        None => base.to_string(),
    };
    kernel_dta(&script)
}

fn dta_snapshot_of(bytes: &[u8]) -> rustata_stata_test::DatasetSnapshot {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.dta");
    fs::write(&path, bytes).unwrap();
    read_dta_snapshot(&path).unwrap()
}

/// The benchmark never accepts a `.dta` whose metadata parity rejects: value-label
/// mappings (W3-4 `_merge` text changed at the same width), the dataset label, characteristics,
/// sort keys, and the per-variable storage type / format / label / value-label attachment.
#[test]
fn bench_digests_pin_every_dta_metadata_parity_compares() {
    let reference = metadata_dta(None);
    let snapshot = dta_snapshot_of(&reference);
    assert_eq!(
        snapshot.dataset_label.as_deref(),
        Some("W3-4 bench fixture")
    );
    assert_eq!(snapshot.sort_keys, ["id"]);
    assert_eq!(
        snapshot.value_labels["_merge"].get(&1).map(String::as_str),
        Some("Master only (1)")
    );
    assert_eq!(
        snapshot
            .characteristics
            .get(&("_dta".to_string(), "source".to_string()))
            .map(String::as_str),
        Some("fixture")
    );
    for flagged in [true, false] {
        for engine in [BenchEngine::Rustata, BenchEngine::StataSe] {
            bench_verify(&reference, &reference, flagged, engine)
                .unwrap_or_else(|e| panic!("{engine:?} flagged={flagged}: identical: {e}"));
        }
    }
    let edits = [
        (
            "value-label text at the same width",
            "1 \"Master only (1)\"",
            "1 \"MASTER ONLY (1)\"",
        ),
        (
            "a value-label code added",
            "3 \"Matched (3)\"",
            "3 \"Matched (3)\" 4 \"Extra (4)\"",
        ),
        (
            "dataset label",
            "label data \"W3-4 bench fixture\"",
            "label data \"W3-4 bench fixturE\"",
        ),
        (
            "dataset characteristic",
            "char _dta[source] \"fixture\"",
            "char _dta[source] \"fixturE\"",
        ),
        (
            "variable characteristic",
            "char value[unit] \"points\"",
            "char value[unit] \"pointS\"",
        ),
        ("sort keys", "sort id\n", "sort id value\n"),
        ("no sort keys", "sort id\n", ""),
        ("display format", "format value %9.0g", "format value %9.3f"),
        ("value-label attachment", "label values _merge _merge\n", ""),
        (
            "variable label",
            "label variable value \"the value\"",
            "label variable value \"the valuE\"",
        ),
        ("storage type", "gen byte _merge", "gen int _merge"),
    ];
    let (abs, rel) = bench_fixture(&reference, true)
        .case
        .output_tolerance(BENCH_DTA);
    for (what, from, to) in edits {
        let mutated = metadata_dta(Some((from, to)));
        assert_ne!(
            dta_snapshot_of(&mutated),
            snapshot,
            "{what}: the edit changes the dataset"
        );
        for flagged in [true, false] {
            bench_parity(&reference, &mutated, flagged)
                .expect_err(&format!("{what}: parity rejects it (flagged={flagged})"));
            for engine in [BenchEngine::Rustata, BenchEngine::StataSe] {
                let err = bench_verify(&reference, &mutated, flagged, engine).expect_err(&format!(
                    "{what}: {engine:?} flagged={flagged}: the benchmark must reject it"
                ));
                assert!(err.contains(BENCH_DTA), "{what}: {err}");
            }
        }
        verify_multiset_digests(
            &multiset_digests(OutputDecoder::Dta, &reference, abs, rel).unwrap(),
            &multiset_digests(OutputDecoder::Dta, &mutated, abs, rel).unwrap(),
        )
        .expect_err(&format!("{what}: row-multiset digests"));
        let frozen = semantic_reference(OutputDecoder::Dta, &reference, abs, rel).unwrap();
        let actual = semantic_reference(OutputDecoder::Dta, &mutated, abs, rel).unwrap();
        let err = verify_semantic_reference_order_invariant(&frozen, &actual, abs, rel)
            .expect_err(&format!("{what}: order-invariant frozen metadata digest"));
        assert!(err.contains(".dta metadata"), "{what}: {err}");
    }
}

/// A frozen `.dta` reference recorded before the metadata digest existed still deserializes,
/// re-serializes unchanged and verifies on its digests; the next refresh pins the metadata.
#[test]
fn legacy_dta_references_without_a_metadata_digest_still_verify() {
    let reference = metadata_dta(None);
    let (abs, rel) = (1e-8, 1e-6);
    let current = semantic_reference(OutputDecoder::Dta, &reference, abs, rel).unwrap();
    assert!(current.dta_metadata_digest.is_some());
    let mut json = serde_json::to_value(&current).unwrap();
    json.as_object_mut()
        .unwrap()
        .remove("dta_metadata_digest")
        .expect("serialized when present");
    let legacy: SemanticReference = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(legacy.dta_metadata_digest, None);
    assert_eq!(
        serde_json::to_value(&legacy).unwrap(),
        json,
        "a legacy reference re-serializes unchanged"
    );
    verify_semantic_reference(&legacy, &current, abs, rel).expect("legacy reference verifies");
    let csv = semantic_reference(OutputDecoder::CsvTable, REF_CSV.as_bytes(), abs, rel).unwrap();
    assert_eq!(csv.dta_metadata_digest, None, "only .dta outputs carry it");
}
