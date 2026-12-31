//! `MataHost` bridge on `StataSession`: dataset reads and stores, views, storage
//! coercion, revision-based view invalidation, matrices and stripes, scalars and macros,
//! variable metadata, re-entrant `stata()`, and the Mata function trace.
//!
//! Expected values for Stata-specific behavior (coercion, `selectvar`, return codes) come from
//! black-box probes of StataNow/SE 19.5 that observed only values and return codes.

use rustata_kernel::{StataSession, StataValue, TraceKind};
use rustata_mata::{
    AddVarType, ExecStataOptions, MataError, MataHost, MataReal, MataString, MataValue, Matrix,
    MissingTag, ObsSpec, RealMatrix, SelectVar, StringMatrix, VarRef, VarSpec, ViewHandle,
    ViewKind, ViewRows,
};

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn session(script: &str) -> StataSession {
    let mut s = StataSession::new(std::env::temp_dir());
    run(&mut s, script);
    s
}

fn run(s: &mut StataSession, script: &str) {
    let outcome = s
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script:?} failed: {err}"));
    assert_eq!(outcome.rc, 0, "{script:?}");
}

fn host(s: &mut StataSession) -> &mut dyn MataHost {
    s
}

fn names(list: &str) -> VarSpec {
    VarSpec::Names(vec![list.to_string()])
}

fn r(v: f64) -> MataReal {
    MataReal::new(v)
}

fn m(tag: MissingTag) -> MataReal {
    MataReal::missing(tag)
}

fn col(values: &[MataReal]) -> RealMatrix {
    Matrix::col_vector(values.to_vec())
}

fn reals(values: &[f64]) -> RealMatrix {
    Matrix::col_vector(values.iter().map(|&v| MataReal::new(v)).collect())
}

fn strings(values: &[&str]) -> StringMatrix {
    Matrix::col_vector(values.iter().map(|s| MataString::from(*s)).collect())
}

/// Finite values of a real matrix, `None` for missing cells, row-major.
fn finite(matrix: &RealMatrix) -> Vec<Option<f64>> {
    matrix.as_slice().iter().map(|c| c.value()).collect()
}

/// Missing tags of a real matrix, `None` for finite cells, row-major.
fn tags(matrix: &RealMatrix) -> Vec<Option<MissingTag>> {
    matrix.as_slice().iter().map(|c| c.missing_tag()).collect()
}

fn read_real(h: &dyn MataHost, view: &ViewHandle) -> RealMatrix {
    match h.view_read(view, None, None).unwrap() {
        MataValue::RealMatrix(matrix) => matrix,
        other => panic!("expected a real matrix, got {other:?}"),
    }
}

fn read_string(h: &dyn MataHost, view: &ViewHandle) -> StringMatrix {
    match h.view_read(view, None, None).unwrap() {
        MataValue::StringMatrix(matrix) => matrix,
        other => panic!("expected a string matrix, got {other:?}"),
    }
}

fn data(s: &mut StataSession, vars: &str) -> RealMatrix {
    host(s).st_data(&ObsSpec::All, &names(vars), None).unwrap()
}

fn sdata(s: &mut StataSession, vars: &str) -> Vec<String> {
    host(s)
        .st_sdata(&ObsSpec::All, &names(vars), None)
        .unwrap()
        .into_vec()
        .into_iter()
        .map(|s| s.to_str_lossy().into_owned())
        .collect()
}

fn revisions(s: &mut StataSession) -> (u64, u64) {
    let h = host(s);
    (h.dataset_revision(), h.structural_revision())
}

fn assert_rc<T: std::fmt::Debug>(result: Result<T, MataError>, rc: i32) {
    let err = result.expect_err("expected a Mata error");
    assert_eq!(err.stata_rc(), rc, "{err}");
}

fn stripe(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(e, t)| ((*e).to_string(), (*t).to_string()))
        .collect()
}

/// `n` = 1..5, `x` with `.a` / `.z`, `y` with `.`, string `s` with an empty cell, byte `flag`.
const BASE: &str = r#"
set obs 5
gen double n = _n
gen double x = 10 * _n
replace x = .a in 2
replace x = .z in 4
gen double y = -_n
replace y = . in 5
gen str5 s = "s" + string(_n)
replace s = "" in 3
gen byte flag = mod(_n, 2)
"#;

// ---------------------------------------------------------------------------------------------
// st_data / st_sdata
// ---------------------------------------------------------------------------------------------

#[test]
fn st_data_copies_observations_and_variables_preserving_missing_tags() {
    let mut s = session(BASE);
    let h = host(&mut s);

    let all = h.st_data(&ObsSpec::All, &names("x y"), None).unwrap();
    assert_eq!(all.shape(), (5, 2));
    assert_eq!(
        finite(&all),
        [
            Some(10.0),
            Some(-1.0),
            None,
            Some(-2.0),
            Some(30.0),
            Some(-3.0),
            None,
            Some(-4.0),
            Some(50.0),
            None
        ]
    );
    let t = tags(&all);
    assert_eq!(t[2], Some(MissingTag::A));
    assert_eq!(t[6], Some(MissingTag::Z));
    assert_eq!(t[9], Some(MissingTag::Dot));

    // Observation lists keep order and repeats; variable numbers address columns.
    let picked = h
        .st_data(
            &ObsSpec::List(vec![5, 1, 1]),
            &VarSpec::Indices(vec![2, 1]),
            None,
        )
        .unwrap();
    assert_eq!(
        finite(&picked),
        [
            Some(50.0),
            Some(5.0),
            Some(10.0),
            Some(1.0),
            Some(10.0),
            Some(1.0)
        ]
    );

    // One or several inclusive ranges.
    let ranged = h
        .st_data(&ObsSpec::Ranges(vec![(2, 3), (5, 5)]), &names("n"), None)
        .unwrap();
    assert_eq!(finite(&ranged), [Some(2.0), Some(3.0), Some(5.0)]);

    // Varlists: ranges, wildcards, and abbreviations expand like Stata's.
    assert_eq!(
        h.st_data(&ObsSpec::List(vec![1]), &names("n-y"), None)
            .unwrap()
            .shape(),
        (1, 3)
    );
    assert_eq!(
        h.st_data(&ObsSpec::List(vec![1]), &names("fl"), None)
            .unwrap()
            .as_slice(),
        [r(1.0)]
    );
    assert_eq!(
        h.st_data(
            &ObsSpec::List(vec![1]),
            &VarSpec::Names(vec!["n".into(), "f*".into()]),
            None
        )
        .unwrap()
        .as_slice(),
        [r(1.0), r(1.0)]
    );

    // Empty shapes.
    assert_eq!(
        h.st_data(&ObsSpec::List(vec![]), &names("x y"), None)
            .unwrap()
            .shape(),
        (0, 2)
    );
    assert_eq!(
        h.st_data(&ObsSpec::All, &VarSpec::Indices(vec![]), None)
            .unwrap()
            .shape(),
        (5, 0)
    );
    assert_eq!(
        h.st_data(&ObsSpec::Ranges(vec![]), &VarSpec::Names(vec![]), None)
            .unwrap()
            .shape(),
        (0, 0)
    );
}

#[test]
fn st_data_reads_strings_as_missing_and_st_sdata_reads_numbers_as_empty() {
    let mut s = session(BASE);
    let h = host(&mut s);
    // Stata parity: no type-mismatch error, the cells read as `.` / `""`.
    let as_real = h.st_data(&ObsSpec::All, &names("s"), None).unwrap();
    assert!(
        as_real
            .as_slice()
            .iter()
            .all(|c| c.missing_tag() == Some(MissingTag::Dot))
    );
    let as_string = h.st_sdata(&ObsSpec::All, &names("n s"), None).unwrap();
    assert_eq!(as_string.shape(), (5, 2));
    assert_eq!(
        as_string.into_vec(),
        ["", "s1", "", "s2", "", "", "", "s4", "", "s5"]
    );
}

#[test]
fn st_sdata_keeps_full_strl_payloads() {
    let long = "z".repeat(5000);
    let mut s = session(&format!(
        "set obs 2\ngen strL big = \"{long}\"\nreplace big = \"tail\" in 2\n"
    ));
    assert_eq!(sdata(&mut s, "big"), [long, "tail".to_string()]);
}

/// What Mata hands to Stata ends at a zero byte (black-box Stata 19.5); a string scalar keeps it.
#[test]
fn texts_for_stata_end_at_a_zero_byte() {
    let mut s = session("");
    let h = host(&mut s);
    let options = ExecStataOptions::default;
    assert_eq!(h.exec_stata("local a x\0y", options()).unwrap(), 0);
    assert_eq!(h.exec_stata("\0local a z", options()).unwrap(), 0);
    h.st_local_set("b", b"p\0q").unwrap();
    h.st_strscalar_set("c", Some(b"p\0q")).unwrap();
    assert_eq!(h.st_local("a").unwrap(), b"x");
    assert_eq!(h.st_local("b").unwrap(), b"p");
    run(&mut s, "assert strlen(c) == 3");
}

#[test]
fn selectvar_follows_stata_semantics() {
    let mut s = session(&format!(
        "{BASE}gen double sel = 0\nreplace sel = 1 in 2\nreplace sel = . in 3\nreplace sel = .a in 4\nreplace sel = -1 in 5\n"
    ));
    let h = host(&mut s);
    let kept = |h: &dyn MataHost, select: SelectVar| {
        finite(
            &h.st_data(&ObsSpec::All, &names("n"), Some(&select))
                .unwrap(),
        )
    };

    // A variable selects where it is nonzero; missing values are nonzero and select.
    let expected = vec![Some(2.0), Some(3.0), Some(4.0), Some(5.0)];
    assert_eq!(kept(h, SelectVar::Name("sel".into())), expected);
    assert_eq!(kept(h, SelectVar::Index(6)), expected);
    // A string selectvar reads as `.` and keeps every observation.
    assert_eq!(kept(h, SelectVar::Name("s".into())).len(), 5);

    // Real 0: drop observations with any missing value among the addressed variables.
    let complete = h
        .st_data(
            &ObsSpec::All,
            &names("n x y"),
            Some(&SelectVar::ExcludeMissing),
        )
        .unwrap();
    assert_eq!(
        finite(&complete),
        [
            Some(1.0),
            Some(10.0),
            Some(-1.0),
            Some(3.0),
            Some(30.0),
            Some(-3.0)
        ]
    );
    // An empty string is a missing string.
    let nonblank = h
        .st_sdata(&ObsSpec::All, &names("s"), Some(&SelectVar::ExcludeMissing))
        .unwrap();
    assert_eq!(nonblank.into_vec(), ["s1", "s2", "s4", "s5"]);

    // The observation list is applied first, then the selection.
    let listed = h
        .st_data(
            &ObsSpec::List(vec![1, 2, 4]),
            &names("n"),
            Some(&SelectVar::Name("sel".into())),
        )
        .unwrap();
    assert_eq!(finite(&listed), [Some(2.0), Some(4.0)]);

    // Unknown selectvar names and numbers.
    assert_rc(
        h.st_data(
            &ObsSpec::All,
            &names("n"),
            Some(&SelectVar::Name("nosuch".into())),
        ),
        3500,
    );
    assert_rc(
        h.st_data(&ObsSpec::All, &names("n"), Some(&SelectVar::Index(99))),
        3300,
    );
}

#[test]
fn selectvar_e_sample_uses_the_active_estimation_sample() {
    let mut s = session(&format!("{BASE}gen double z = n * n\n"));
    // Without estimation results nothing is in e(sample).
    let none = host(&mut s)
        .st_data(&ObsSpec::All, &names("n"), Some(&SelectVar::ESample))
        .unwrap();
    assert_eq!(none.shape(), (0, 1));

    run(&mut s, "quietly regress z y if n != 2");
    let h = host(&mut s);
    // n != 2 keeps 1, 3, 4, 5; y is missing in 5.
    let sample = h
        .st_data(&ObsSpec::All, &names("n"), Some(&SelectVar::ESample))
        .unwrap();
    assert_eq!(finite(&sample), [Some(1.0), Some(3.0), Some(4.0)]);
    let view = h
        .st_view(&ObsSpec::All, &names("n"), Some(&SelectVar::ESample))
        .unwrap();
    assert_eq!(view.row_map(), &ViewRows::Selected(vec![0, 2, 3]));
}

#[test]
fn st_data_rejects_out_of_range_observations_and_unknown_variables() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let x = names("x");
    assert_rc(h.st_data(&ObsSpec::List(vec![6]), &x, None), 3300);
    assert_rc(h.st_data(&ObsSpec::List(vec![0]), &x, None), 3300);
    // Stata 19.5 sizes a range as `last - first + 1`: `(4, 3)` selects no observations (rc 0),
    // a more reversed range such as `(4, 2)` is r(3300) in every accessor; endpoints are still
    // checked.
    assert_eq!(
        h.st_data(&ObsSpec::Ranges(vec![(4, 3)]), &x, None)
            .unwrap()
            .shape(),
        (0, 1)
    );
    assert_rc(h.st_data(&ObsSpec::Ranges(vec![(4, 2)]), &x, None), 3300);
    assert_rc(
        h.st_data(&ObsSpec::Ranges(vec![(1, 2), (4, 2)]), &x, None),
        3300,
    );
    assert_rc(h.st_view(&ObsSpec::Ranges(vec![(4, 2)]), &x, None), 3300);
    assert_rc(
        h.st_sview(&ObsSpec::Ranges(vec![(4, 2)]), &names("s"), None),
        3300,
    );
    assert_eq!(
        h.st_view(&ObsSpec::Ranges(vec![(4, 3)]), &x, None)
            .unwrap()
            .rows(),
        0
    );
    assert_rc(h.st_data(&ObsSpec::Ranges(vec![(4, 0)]), &x, None), 3300);
    assert_rc(h.st_data(&ObsSpec::Ranges(vec![(2, 6)]), &x, None), 3300);
    assert_rc(h.st_data(&ObsSpec::All, &names("nosuch"), None), 3598);
    assert_rc(h.st_sdata(&ObsSpec::All, &names("nosuch"), None), 3598);
    assert_rc(
        h.st_data(&ObsSpec::All, &VarSpec::Indices(vec![99]), None),
        3300,
    );
    assert_rc(
        h.st_data(&ObsSpec::All, &VarSpec::Indices(vec![0]), None),
        3300,
    );
    assert_rc(h.st_view(&ObsSpec::All, &names("nosuch"), None), 3598);
    assert_rc(h.st_sview(&ObsSpec::List(vec![9]), &names("s"), None), 3300);
}

#[test]
fn time_series_operators_read_through_tsset_and_ignore_writes() {
    let mut s = session("set obs 4\ngen double t = _n\ngen double x = 10 * _n\ntsset t\n");
    let h = host(&mut s);
    let lagged = h.st_data(&ObsSpec::All, &names("L.x"), None).unwrap();
    assert_eq!(finite(&lagged), [None, Some(10.0), Some(20.0), Some(30.0)]);

    let view = h.st_view(&ObsSpec::All, &names("x L.x"), None).unwrap();
    assert_eq!(view.col_names(), ["x", "L.x"]);
    let before = read_real(h, &view);
    assert_eq!(
        finite(&before)[..4],
        [Some(10.0), None, Some(20.0), Some(10.0)]
    );
    // Black-box Stata 19.5: writing to a view containing any TS/FV column returns r(3206) and
    // leaves the dataset unchanged.
    assert_rc(
        h.view_write(&view, Some(&[1]), Some(&[1]), &MataValue::real(99.0)),
        3206,
    );
    assert_eq!(read_real(h, &view), before);
}

// ---------------------------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------------------------

#[test]
fn views_read_live_values_and_write_full_and_sub_selections() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("n y"), None).unwrap();
    assert_eq!(view.kind(), ViewKind::Numeric);
    assert_eq!((view.rows(), view.cols()), (5, 2));
    assert_eq!(view.col_indices(), [0, 2]);
    assert_eq!(view.row_map(), &ViewRows::All(5));
    assert_eq!(view.structural_revision(), h.structural_revision());

    // Submatrix read with view-local 0-based indices.
    let sub = h.view_read(&view, Some(&[4, 0]), Some(&[1])).unwrap();
    let sub = sub.as_real().unwrap();
    assert_eq!(sub.shape(), (2, 1));
    assert_eq!(sub.as_slice()[0].missing_tag(), Some(MissingTag::Dot));
    assert_eq!(sub.as_slice()[1].value(), Some(-1.0));

    // A sibling view over the same column sees every write immediately.
    let sibling = h
        .st_view(&ObsSpec::List(vec![2, 3]), &names("y"), None)
        .unwrap();
    let (rev0, srev0) = (h.dataset_revision(), h.structural_revision());
    let block = Matrix::from_rows(vec![
        vec![r(100.0), r(200.0)],
        vec![r(300.0), m(MissingTag::B)],
    ])
    .unwrap();
    h.view_write(&view, Some(&[1, 2]), None, &MataValue::RealMatrix(block))
        .unwrap();
    assert!(h.dataset_revision() > rev0);
    assert_eq!(h.structural_revision(), srev0);
    let seen = read_real(h, &sibling);
    assert_eq!(seen.as_slice()[0].value(), Some(200.0));
    assert_eq!(seen.as_slice()[1].missing_tag(), Some(MissingTag::B));

    // A full overwrite through the sibling is visible through the first view.
    h.view_write(
        &sibling,
        None,
        None,
        &MataValue::RealMatrix(reals(&[-7.0, -8.0])),
    )
    .unwrap();
    let full = read_real(h, &view);
    assert_eq!(
        finite(&full),
        [
            Some(1.0),
            Some(-1.0),
            Some(100.0),
            Some(-7.0),
            Some(300.0),
            Some(-8.0),
            Some(4.0),
            Some(-4.0),
            Some(5.0),
            None
        ]
    );
    // The same writes are visible to fresh copies.
    assert_eq!(
        finite(
            &h.st_data(&ObsSpec::List(vec![2]), &names("n"), None)
                .unwrap()
        ),
        [Some(100.0)]
    );
}

#[test]
fn view_selection_and_value_errors() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("n y"), None).unwrap();
    assert_rc(h.view_read(&view, Some(&[5]), None), 3301);
    assert_rc(h.view_read(&view, None, Some(&[2])), 3301);
    assert_rc(
        h.view_write(&view, Some(&[0]), Some(&[0]), &MataValue::string("a")),
        3250,
    );
    assert_rc(
        h.view_write(
            &view,
            None,
            None,
            &MataValue::RealMatrix(reals(&[1.0, 2.0])),
        ),
        3200,
    );
    let sview = h.st_sview(&ObsSpec::All, &names("s"), None).unwrap();
    assert_rc(
        h.view_write(&sview, Some(&[0]), None, &MataValue::real(1.0)),
        3250,
    );
}

#[test]
fn views_with_selectvar_fix_their_rows_at_creation() {
    let mut s = session(BASE);
    let view = host(&mut s)
        .st_view(
            &ObsSpec::All,
            &names("n x"),
            Some(&SelectVar::ExcludeMissing),
        )
        .unwrap();
    assert_eq!(view.row_map(), &ViewRows::Selected(vec![0, 2, 4]));
    // A later in-place change to a selected row is visible; the row set does not change.
    run(&mut s, "replace x = . in 1");
    let values = read_real(host(&mut s), &view);
    assert_eq!(values.shape(), (3, 2));
    assert_eq!(values.as_slice()[1].missing_tag(), Some(MissingTag::Dot));
    assert_eq!(values.as_slice()[5].value(), Some(50.0));
}

#[test]
fn string_views_read_and_write_live_strings() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h
        .st_sview(&ObsSpec::Ranges(vec![(1, 3)]), &names("s"), None)
        .unwrap();
    assert_eq!(view.kind(), ViewKind::String);
    assert_eq!(read_string(h, &view).into_vec(), ["s1", "s2", ""]);
    h.view_write(&view, Some(&[2]), None, &MataValue::string("new"))
        .unwrap();
    assert_eq!(sdata(&mut s, "s")[2], "new");
}

#[test]
fn mismatched_kinds_read_as_missing_and_ignore_writes() {
    let mut s = session(BASE);
    let h = host(&mut s);
    // Numeric view over a string variable: reads `.`, writes are ignored (Stata parity).
    let view = h.st_view(&ObsSpec::All, &names("s"), None).unwrap();
    assert!(
        read_real(h, &view)
            .as_slice()
            .iter()
            .all(|c| c.is_missing())
    );
    h.view_write(&view, Some(&[0]), None, &MataValue::real(7.0))
        .unwrap();
    // String view over a numeric variable: reads `""`, writes are ignored.
    let sview = h.st_sview(&ObsSpec::All, &names("n"), None).unwrap();
    assert!(
        read_string(h, &sview)
            .into_vec()
            .iter()
            .all(MataString::is_empty)
    );
    h.view_write(&sview, Some(&[0]), None, &MataValue::string("q"))
        .unwrap();
    // Direct stores behave the same way.
    h.st_store(&ObsSpec::All, &names("s"), None, &reals(&[1.0; 5]))
        .unwrap();
    h.st_sstore(&ObsSpec::All, &names("n"), None, &strings(&["z"; 5]))
        .unwrap();
    assert_eq!(sdata(&mut s, "s"), ["s1", "s2", "", "s4", "s5"]);
    assert_eq!(
        finite(&data(&mut s, "n")),
        [Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)]
    );
}

// ---------------------------------------------------------------------------------------------
// Storage-type coercion
// ---------------------------------------------------------------------------------------------

const TYPED: &str = r#"
set obs 6
gen byte b = 0
gen int i = 0
gen long l = 0
gen float f = 0
gen double d = 0
gen str3 s3 = ""
gen strL sl = ""
"#;

/// Values probed against Stata 19.5 `st_store` (identical through views).
fn numeric_cases() -> [(&'static str, Vec<MataReal>, Vec<MataReal>); 5] {
    let dot = m(MissingTag::Dot);
    [
        (
            "b",
            vec![
                r(2.7),
                r(-2.7),
                r(100.5),
                r(101.0),
                r(-127.5),
                m(MissingTag::A),
            ],
            vec![r(2.0), r(-2.0), r(100.0), dot, r(-127.0), m(MissingTag::A)],
        ),
        (
            "i",
            vec![
                r(2.5),
                r(-128.0),
                r(32740.9),
                r(32741.0),
                r(-32767.5),
                m(MissingTag::Z),
            ],
            vec![
                r(2.0),
                r(-128.0),
                r(32740.0),
                dot,
                r(-32767.0),
                m(MissingTag::Z),
            ],
        ),
        (
            "l",
            vec![
                r(2.7),
                r(-2.7),
                r(2_147_483_620.0),
                r(2_147_483_621.0),
                r(-2_147_483_648.0),
                m(MissingTag::B),
            ],
            vec![
                r(2.0),
                r(-2.0),
                r(2_147_483_620.0),
                dot,
                dot,
                m(MissingTag::B),
            ],
        ),
        (
            "f",
            vec![
                r(0.1),
                r(1e39),
                r(1.7014117e38),
                r(1.7014118e38),
                r(16_777_217.0),
                m(MissingTag::C),
            ],
            vec![
                r(f64::from(0.1_f32)),
                dot,
                r(1.701_411_733_192_644_3e38),
                dot,
                r(16_777_216.0),
                m(MissingTag::C),
            ],
        ),
        (
            "d",
            vec![
                r(0.1),
                r(1e300),
                r(-0.0),
                r(8e307),
                r(1.0),
                m(MissingTag::D),
            ],
            vec![r(0.1), r(1e300), r(0.0), r(8e307), r(1.0), m(MissingTag::D)],
        ),
    ]
}

#[test]
fn st_store_coerces_to_each_storage_type_without_retyping() {
    let mut s = session(TYPED);
    for (var, input, expected) in numeric_cases() {
        let (rev, srev) = revisions(&mut s);
        host(&mut s)
            .st_store(&ObsSpec::All, &names(var), None, &col(&input))
            .unwrap();
        let (rev2, srev2) = revisions(&mut s);
        assert!(rev2 > rev, "{var}: st_store must bump the dataset revision");
        assert_eq!(srev2, srev, "{var}: st_store must not be structural");
        assert_eq!(data(&mut s, var).into_vec(), expected, "{var}");
    }
    let h = host(&mut s);
    for (var, ty) in [
        ("b", "byte"),
        ("i", "int"),
        ("l", "long"),
        ("f", "float"),
        ("d", "double"),
    ] {
        assert_eq!(h.st_vartype(&VarRef::Name(var.into())).unwrap(), ty);
    }
}

#[test]
fn view_writes_coerce_like_st_store() {
    let mut s = session(TYPED);
    for (var, input, expected) in numeric_cases() {
        let h = host(&mut s);
        let view = h.st_view(&ObsSpec::All, &names(var), None).unwrap();
        h.view_write(&view, None, None, &MataValue::RealMatrix(col(&input)))
            .unwrap();
        assert_eq!(read_real(h, &view).into_vec(), expected, "{var}");
    }
    // A scalar element write into a byte view (`V[2] = 101`).
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("b"), None).unwrap();
    h.view_write(&view, Some(&[1]), Some(&[0]), &MataValue::real(-0.5))
        .unwrap();
    assert_eq!(
        h.view_read(&view, Some(&[1]), None)
            .unwrap()
            .as_real()
            .unwrap()
            .as_slice(),
        [r(0.0)]
    );
}

#[test]
fn string_stores_cut_str_widths_by_bytes_and_keep_strl_payloads() {
    let mut s = session(TYPED);
    let long = "abcdefghijklmnopqrstuvwxyz".repeat(100);
    let h = host(&mut s);
    h.st_sstore(
        &ObsSpec::All,
        &names("s3 sl"),
        None,
        &Matrix::from_rows(vec![
            vec!["abcdef".into(), (&long).into()],
            vec!["ab".into(), MataString::new()],
            vec!["\u{e9}\u{e9}".into(), "x".into()],
            vec!["a\u{e9}x".into(), "y".into()],
            vec![MataString::new(), "z".into()],
            vec!["xyz".into(), "w".into()],
        ])
        .unwrap(),
    )
    .unwrap();
    assert_eq!(h.st_vartype(&VarRef::Name("s3".into())).unwrap(), "str3");
    let byte_lengths: Vec<usize> = (0..6)
        .map(
            |row| match s.dataset().variable("s3").unwrap().data().get(row).unwrap() {
                StataValue::Str(text) => text.len(),
                StataValue::StrBytes(bytes) => bytes.len(),
                other => panic!("unexpected {other:?}"),
            },
        )
        .collect();
    // Stata 19.5: "éé" keeps 3 bytes (a raw byte cut), "aéx" keeps "aé".
    assert_eq!(byte_lengths, [3, 2, 3, 3, 0, 3]);
    let s3 = sdata(&mut s, "s3");
    assert_eq!(s3[0], "abc");
    assert_eq!(s3[3], "a\u{e9}");
    assert_eq!(sdata(&mut s, "sl")[0], long);
    assert_eq!(sdata(&mut s, "sl")[0].len(), 2600);

    // Through a view as well.
    let h = host(&mut s);
    let view = h
        .st_sview(&ObsSpec::List(vec![2]), &names("s3 sl"), None)
        .unwrap();
    h.view_write(
        &view,
        None,
        None,
        &MataValue::StringMatrix(Matrix::row_vector(vec!["wxyz".into(), (&long).into()])),
    )
    .unwrap();
    assert_eq!(read_string(h, &view).into_vec(), ["wxy".to_string(), long]);
}

#[test]
fn st_store_selects_rows_and_checks_conformability() {
    let mut s =
        session("set obs 4\ngen double x = 10 * _n\ngen double sel = 1\nreplace sel = 0 in 2\n");
    let h = host(&mut s);
    let sel = SelectVar::Name("sel".into());
    h.st_store(
        &ObsSpec::All,
        &names("x"),
        Some(&sel),
        &reals(&[100.0, 300.0, 400.0]),
    )
    .unwrap();
    assert_eq!(
        finite(&h.st_data(&ObsSpec::All, &names("x"), None).unwrap()),
        [Some(100.0), Some(20.0), Some(300.0), Some(400.0)]
    );
    assert_rc(
        h.st_store(
            &ObsSpec::All,
            &names("x"),
            Some(&sel),
            &reals(&[1.0, 2.0, 3.0, 4.0]),
        ),
        3200,
    );
    assert_rc(
        h.st_store(&ObsSpec::All, &names("x"), None, &reals(&[1.0])),
        3200,
    );
    // Real 0 is not a variable number for a store.
    assert_rc(
        h.st_store(
            &ObsSpec::All,
            &names("x"),
            Some(&SelectVar::ExcludeMissing),
            &reals(&[1.0; 4]),
        ),
        3300,
    );
    assert_rc(
        h.st_store(&ObsSpec::All, &names("nosuch"), None, &reals(&[1.0; 4])),
        3500,
    );
    assert_rc(
        h.st_sstore(&ObsSpec::All, &names("nosuch"), None, &strings(&["a"; 4])),
        3500,
    );
    assert_rc(
        h.st_store(&ObsSpec::List(vec![5]), &names("x"), None, &reals(&[1.0])),
        3300,
    );

    // A bulk store (more cells than the cell-by-cell path handles) coerces identically.
    run(&mut s, "set obs 100\ngen byte small = 0");
    let input: Vec<f64> = (0..100).map(|k| 2.0 * f64::from(k) + 0.9).collect();
    host(&mut s)
        .st_store(&ObsSpec::All, &names("small"), None, &reals(&input))
        .unwrap();
    let stored = data(&mut s, "small");
    // 0.9 -> 0, 100.9 -> 100 (the byte maximum), 102.9 -> `.`.
    assert_eq!(stored.as_slice()[0].value(), Some(0.0));
    assert_eq!(stored.as_slice()[50].value(), Some(100.0));
    assert_eq!(stored.as_slice()[51].missing_tag(), Some(MissingTag::Dot));
    assert_eq!(stored.as_slice()[99].missing_tag(), Some(MissingTag::Dot));
}

// ---------------------------------------------------------------------------------------------
// Revisions and view invalidation
// ---------------------------------------------------------------------------------------------

#[test]
fn in_place_stata_changes_refresh_live_views_without_structural_bumps() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("n"), None).unwrap();
    let (rev, srev) = (h.dataset_revision(), h.structural_revision());
    assert_eq!(
        h.exec_stata("replace n = 50 in 1", ExecStataOptions::default())
            .unwrap(),
        0
    );
    assert!(h.dataset_revision() > rev);
    assert_eq!(h.structural_revision(), srev);
    assert_eq!(read_real(h, &view).as_slice()[0].value(), Some(50.0));

    // View writes are visible to Stata commands run through stata().
    h.view_write(&view, Some(&[1]), None, &MataValue::real(-9.0))
        .unwrap();
    assert_eq!(
        h.exec_stata("assert n[2] == -9", ExecStataOptions::default())
            .unwrap(),
        0
    );
    assert_eq!(h.structural_revision(), srev);
}

/// A labelled change applied through the bridge.
type HostChange = (&'static str, fn(&mut dyn MataHost));

#[test]
fn structural_changes_follow_stata_index_view_bounds() {
    // 1. Structural changes that keep all referenced variable & observation indices in range
    //    preserve live views (matching Stata 19.5), while still bumping structural_revision.
    let surviving: [HostChange; 5] = [
        ("sort", |h| {
            assert_eq!(
                h.exec_stata("sort y", ExecStataOptions::default()).unwrap(),
                0
            );
        }),
        ("st_addobs", |h| h.st_addobs(2, false).unwrap()),
        ("st_addvar", |h| {
            h.st_addvar(
                &[AddVarType::Named("double".into())],
                &["fresh".into()],
                false,
            )
            .unwrap();
        }),
        ("drop trailing variable", |h| {
            assert_eq!(
                h.exec_stata("drop flag", ExecStataOptions::default())
                    .unwrap(),
                0
            );
        }),
        ("recast", |h| {
            assert_eq!(
                h.exec_stata("recast double flag", ExecStataOptions::default())
                    .unwrap(),
                0
            );
        }),
    ];
    for (label, change) in surviving {
        let mut s = session(BASE);
        let h = host(&mut s);
        let view = h.st_view(&ObsSpec::All, &names("n y"), None).unwrap();
        let sview = h
            .st_sview(&ObsSpec::List(vec![1]), &names("s"), None)
            .unwrap();
        let (rev, srev) = (h.dataset_revision(), h.structural_revision());
        change(h);
        assert!(h.structural_revision() > srev, "{label}");
        assert!(h.dataset_revision() > rev, "{label}");
        assert!(h.view_read(&view, None, None).is_ok(), "{label}");
        assert!(h.view_read(&sview, None, None).is_ok(), "{label}");
        assert!(
            h.view_write(&view, Some(&[0]), Some(&[0]), &MataValue::real(1.0))
                .is_ok(),
            "{label}"
        );
        assert!(
            h.view_write(&sview, None, None, &MataValue::string("q"))
                .is_ok(),
            "{label}"
        );
    }

    // 2. Structural changes that shrink observations or variables below the view's indices report
    //    exact Stata 19.5 codes: r(3214) obs, r(3213) vars, r(3212) both.
    type OobCase = (&'static str, fn(&mut dyn MataHost), i32, i32);
    let oob_cases: [OobCase; 4] = [
        (
            "drop obs",
            |h| {
                assert_eq!(
                    h.exec_stata("drop in 1", ExecStataOptions::default())
                        .unwrap(),
                    0
                );
            },
            3214,
            0, // sview maps only obs 1, which still exists when N shrinks from 5 to 4
        ),
        (
            "keep obs",
            |h| {
                assert_eq!(
                    h.exec_stata("keep if n < 4", ExecStataOptions::default())
                        .unwrap(),
                    0
                );
            },
            3214,
            0,
        ),
        (
            "drop vars below sview",
            |h| {
                assert_eq!(
                    h.exec_stata("drop s flag", ExecStataOptions::default())
                        .unwrap(),
                    0
                );
            },
            0,    // view maps cols 1 & 3, both <= 3 remaining vars
            3213, // sview maps col 4 > 3 remaining vars
        ),
        (
            "clear",
            |h| {
                assert_eq!(
                    h.exec_stata("clear", ExecStataOptions::default()).unwrap(),
                    0
                );
            },
            3212,
            3212,
        ),
    ];
    for (label, change, exp_view_rc, exp_sview_rc) in oob_cases {
        let mut s = session(BASE);
        let h = host(&mut s);
        let view = h.st_view(&ObsSpec::All, &names("n y"), None).unwrap();
        let sview = h
            .st_sview(&ObsSpec::List(vec![1]), &names("s"), None)
            .unwrap();
        change(h);
        if exp_view_rc == 0 {
            assert!(h.view_read(&view, None, None).is_ok(), "{label}");
        } else {
            assert_rc(h.view_read(&view, None, None), exp_view_rc);
            assert_rc(
                h.view_write(&view, Some(&[0]), Some(&[0]), &MataValue::real(1.0)),
                exp_view_rc,
            );
        }
        if exp_sview_rc == 0 {
            assert!(h.view_read(&sview, None, None).is_ok(), "{label}");
        } else {
            assert_rc(h.view_read(&sview, None, None), exp_sview_rc);
            assert_rc(
                h.view_write(&sview, None, None, &MataValue::string("q")),
                exp_sview_rc,
            );
        }
    }
}

#[test]
fn stata_reentry_while_holding_views() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("n x"), None).unwrap();
    let sibling = view.subview(Some(&[0, 1]), Some(&[0])).unwrap();

    // Non-structural re-entry: both views stay valid and see the fresh values.
    assert_eq!(
        h.exec_stata("replace n = n * 100", ExecStataOptions::default())
            .unwrap(),
        0
    );
    assert_eq!(read_real(h, &sibling).as_slice(), [r(100.0), r(200.0)]);
    assert_eq!(read_real(h, &view).as_slice()[8].value(), Some(500.0));

    // A failing command returns its code without disturbing the views.
    assert_eq!(
        h.exec_stata("drop nosuchvar", ExecStataOptions::default())
            .unwrap(),
        111
    );
    assert!(h.view_read(&view, None, None).is_ok());

    // `sort y` reorders observations in place: both views stay valid and see the reordered rows.
    assert_eq!(
        h.exec_stata("sort y", ExecStataOptions::default()).unwrap(),
        0
    );
    assert!(h.view_read(&view, None, None).is_ok());
    assert!(h.view_read(&sibling, None, None).is_ok());
    // Dropping observation 5 invalidates `view` (rows 1..=5 -> r(3214)), while `sibling` (rows 1..=2) stays valid.
    assert_eq!(
        h.exec_stata("drop in 5", ExecStataOptions::default())
            .unwrap(),
        0
    );
    assert_rc(h.view_read(&view, None, None), 3214);
    assert!(h.view_read(&sibling, None, None).is_ok());
}

// ---------------------------------------------------------------------------------------------
// Variables and observations
// ---------------------------------------------------------------------------------------------

#[test]
fn st_addvar_and_st_addobs_create_missing_cells_structurally() {
    let mut s = session("set obs 3\ngen double n = _n\n");
    let h = host(&mut s);
    let srev = h.structural_revision();
    assert_eq!(
        h.st_addvar(&[AddVarType::Named("byte".into())], &["nb".into()], false)
            .unwrap(),
        [2]
    );
    assert!(h.structural_revision() > srev);
    assert_eq!(
        h.st_addvar(
            &[
                AddVarType::Named("str5".into()),
                AddVarType::Named("int".into())
            ],
            &["ns5".into(), "ni".into()],
            false
        )
        .unwrap(),
        [3, 4]
    );
    assert_eq!(
        h.st_addvar(
            &[AddVarType::StrWidth(7)],
            &["ns7".into(), "ns8".into()],
            true
        )
        .unwrap(),
        [5, 6]
    );
    assert_eq!(
        h.st_addvar(&[AddVarType::Named("strL".into())], &["nl".into()], false)
            .unwrap(),
        [7]
    );
    for (var, ty) in [
        ("nb", "byte"),
        ("ns5", "str5"),
        ("ni", "int"),
        ("ns7", "str7"),
        ("nl", "strL"),
    ] {
        assert_eq!(h.st_vartype(&VarRef::Name(var.into())).unwrap(), ty);
    }
    assert_eq!(h.st_varformat(&VarRef::Name("nl".into())).unwrap(), "%9s");
    assert!(
        h.st_data(&ObsSpec::All, &names("nb ni"), None)
            .unwrap()
            .as_slice()
            .iter()
            .all(|c| c.missing_tag() == Some(MissingTag::Dot))
    );
    assert!(
        h.st_sdata(&ObsSpec::All, &names("ns5 nl"), None)
            .unwrap()
            .as_slice()
            .iter()
            .all(MataString::is_empty)
    );

    // Errors add nothing.
    let nvar = h.st_nvar();
    let double = [AddVarType::Named("double".into())];
    assert_rc(h.st_addvar(&double, &["n".into()], false), 110);
    assert_rc(h.st_addvar(&double, &["q".into(), "q".into()], false), 110);
    assert_rc(h.st_addvar(&double, &["1bad".into()], false), 3300);
    assert_rc(h.st_addvar(&double, &["_n".into()], false), 3300);
    assert_rc(h.st_addvar(&double, &["str5".into()], false), 3300);
    assert_rc(h.st_addvar(&double, &["double".into()], false), 3300);
    assert_rc(
        h.st_addvar(&[AddVarType::Named("foo".into())], &["q".into()], false),
        3300,
    );
    assert_rc(
        h.st_addvar(&[AddVarType::Named("str2046".into())], &["q".into()], false),
        3300,
    );
    assert_rc(
        h.st_addvar(&[AddVarType::StrWidth(0)], &["q".into()], false),
        3300,
    );
    assert_rc(
        h.st_addvar(
            &[double[0].clone(), double[0].clone()],
            &["q".into()],
            false,
        ),
        3200,
    );
    assert_eq!(h.st_nvar(), nvar);

    // st_addobs appends missing observations; adding none changes nothing.
    let srev = h.structural_revision();
    h.st_addobs(0, false).unwrap();
    assert_eq!(h.structural_revision(), srev);
    h.st_addobs(2, false).unwrap();
    assert!(h.structural_revision() > srev);
    assert_eq!(h.st_nobs(), 5);
    let added = h
        .st_data(&ObsSpec::Ranges(vec![(4, 5)]), &names("n"), None)
        .unwrap();
    assert!(
        added
            .as_slice()
            .iter()
            .all(|c| c.missing_tag() == Some(MissingTag::Dot))
    );
    assert_eq!(
        h.st_sdata(&ObsSpec::List(vec![5]), &names("ns5"), None)
            .unwrap()
            .into_vec(),
        [""]
    );
}

#[test]
fn variable_metadata_and_lookups() {
    let mut s = session(&format!(
        "{BASE}label variable x \"the x\"\nlabel define yes 1 \"yes\"\nlabel values flag yes\nformat y %9.2f\n"
    ));
    let h = host(&mut s);
    assert_eq!((h.st_nobs(), h.st_nvar()), (5, 5));
    assert_eq!(h.st_varindex("x", false).unwrap(), Some(2));
    assert_eq!(h.st_varindex("nosuch", false).unwrap(), None);
    assert_eq!(h.st_varindex("fl", false).unwrap(), None);
    assert_eq!(h.st_varindex("fl", true).unwrap(), Some(5));
    // Once `fl` is ambiguous, abbreviation lookup finds nothing.
    run(&mut s, "gen double flux = 1");
    let h = host(&mut s);
    assert_eq!(h.st_varindex("fl", true).unwrap(), None);
    assert_eq!(h.st_varname(3).unwrap(), "y");
    assert_rc(h.st_varname(0), 3300);
    assert_rc(h.st_varname(99), 3300);

    let x = VarRef::Name("x".into());
    let s_var = VarRef::Index(4);
    assert!(h.st_isnumvar(&x).unwrap());
    assert!(!h.st_isstrvar(&x).unwrap());
    assert!(h.st_isstrvar(&s_var).unwrap());
    assert!(!h.st_isnumvar(&s_var).unwrap());
    assert_eq!(h.st_vartype(&s_var).unwrap(), "str5");
    assert_eq!(h.st_varformat(&VarRef::Name("y".into())).unwrap(), "%9.2f");
    assert_eq!(h.st_varformat(&VarRef::Name("n".into())).unwrap(), "%10.0g");
    assert_eq!(h.st_varlabel(&x).unwrap(), "the x");
    assert_eq!(h.st_varlabel(&VarRef::Name("n".into())).unwrap(), "");
    assert_eq!(
        h.st_varvaluelabel(&VarRef::Name("flag".into())).unwrap(),
        "yes"
    );
    assert_eq!(h.st_varvaluelabel(&x).unwrap(), "");
    // Single-variable lookups take exact names.
    assert_rc(h.st_isnumvar(&VarRef::Name("nosuch".into())), 3500);
    assert_rc(h.st_isnumvar(&VarRef::Name("fla".into())), 3500);
    assert_rc(h.st_vartype(&VarRef::Name("nosuch".into())), 3500);
    assert_rc(h.st_isstrvar(&VarRef::Index(99)), 3300);

    // Temporary names and files are fresh and session-owned.
    let (a, b) = (h.st_tempname().unwrap(), h.st_tempname().unwrap());
    assert_ne!(a, b);
    assert!(a.starts_with("__"));
    let file = h.st_tempfilename().unwrap();
    assert!(file.starts_with(std::env::temp_dir()));
}

// ---------------------------------------------------------------------------------------------
// Matrices and stripes
// ---------------------------------------------------------------------------------------------

#[test]
fn matrices_round_trip_with_stripes_and_missing_tags() {
    let mut s = StataSession::new(std::env::temp_dir());
    let h = host(&mut s);
    assert_eq!(h.st_matrix("A").unwrap(), None);
    assert_eq!(h.st_matrixrowstripe("A").unwrap(), None);

    let a = Matrix::from_rows(vec![
        vec![r(1.0), m(MissingTag::A)],
        vec![m(MissingTag::Z), r(-0.0)],
    ])
    .unwrap();
    h.st_matrix_set("A", Some(&a)).unwrap();
    let back = h.st_matrix("A").unwrap().unwrap();
    assert_eq!(back.shape(), (2, 2));
    assert_eq!(back.as_slice()[1].missing_tag(), Some(MissingTag::A));
    assert_eq!(back.as_slice()[2].missing_tag(), Some(MissingTag::Z));
    assert_eq!(back.as_slice()[3].value(), Some(0.0));
    assert_eq!(
        h.st_matrixrowstripe("A").unwrap().unwrap(),
        stripe(&[("", "r1"), ("", "r2")])
    );
    assert_eq!(
        h.st_matrixcolstripe("A").unwrap().unwrap(),
        stripe(&[("", "c1"), ("", "c2")])
    );

    // (equation, term) stripes are kept faithfully and survive st_replacematrix.
    let cols = stripe(&[("eq1", "a"), ("eq2", "b")]);
    h.st_matrixcolstripe_set("A", Some(&cols)).unwrap();
    h.st_matrixrowstripe_set("A", Some(&stripe(&[("", "x"), ("", "y")])))
        .unwrap();
    let replacement = Matrix::from_rows(vec![vec![r(5.0), r(6.0)], vec![r(7.0), r(8.0)]]).unwrap();
    h.st_replacematrix("A", &replacement).unwrap();
    assert_eq!(h.st_matrix("A").unwrap().unwrap(), replacement);
    assert_eq!(h.st_matrixcolstripe("A").unwrap().unwrap(), cols);
    run(&mut s, "local cn : colfullnames A\nlocal rn : rownames A");
    assert_eq!(s.local_macro("cn"), Some("eq1:a eq2:b"));
    assert_eq!(s.local_macro("rn"), Some("x y"));

    // `None` restores default stripes; nonconformable stripes and values fail with r(3200).
    let h = host(&mut s);
    h.st_matrixcolstripe_set("A", None).unwrap();
    assert_eq!(
        h.st_matrixcolstripe("A").unwrap().unwrap(),
        stripe(&[("", "c1"), ("", "c2")])
    );
    assert_rc(
        h.st_matrixrowstripe_set("A", Some(&stripe(&[("", "a")]))),
        3200,
    );
    assert_rc(
        h.st_replacematrix("A", &Matrix::row_vector(vec![r(1.0)])),
        3200,
    );
    assert_rc(
        h.st_replacematrix("nosuch", &Matrix::row_vector(vec![r(1.0)])),
        3200,
    );
    assert_rc(h.st_matrixcolstripe_set("nosuch", None), 3200);

    // Dropping with `None`.
    h.st_matrix_set("A", None).unwrap();
    assert_eq!(h.st_matrix("A").unwrap(), None);
    assert!(s.matrix("A").is_none());
}

#[test]
fn estimation_and_return_matrices_are_readable() {
    let mut s = session(&format!("{BASE}quietly regress n y\n"));
    let h = host(&mut s);
    let b = h.st_matrix("e(b)").unwrap().unwrap();
    assert_eq!(b.shape(), (1, 2));
    assert_eq!(
        h.st_matrixcolstripe("e(b)").unwrap().unwrap(),
        stripe(&[("", "y"), ("", "_cons")])
    );
    let v = h.st_matrix("e(V)").unwrap().unwrap();
    assert_eq!(v.shape(), (2, 2));
    assert_eq!(
        h.st_matrixrowstripe("e(V)").unwrap().unwrap(),
        stripe(&[("", "y"), ("", "_cons")])
    );
    assert_eq!(h.st_numscalar("e(N)").unwrap(), Some(r(4.0)));

    // r() matrices: written and read back through the r() namespace.
    h.st_matrix_set("r(M)", Some(&Matrix::row_vector(vec![r(1.0), r(2.0)])))
        .unwrap();
    assert_eq!(
        h.st_matrix("r(M)").unwrap().unwrap().as_slice(),
        [r(1.0), r(2.0)]
    );
    h.st_matrixcolstripe_set("r(M)", Some(&stripe(&[("", "u"), ("", "v")])))
        .unwrap();
    assert_eq!(
        s.r_returns().get_matrix("M").unwrap().col_stripes,
        stripe(&[("", "u"), ("", "v")])
    );
}

// ---------------------------------------------------------------------------------------------
// Scalars and macros
// ---------------------------------------------------------------------------------------------

#[test]
fn numeric_and_string_scalars_in_every_namespace() {
    let mut s = session(&format!(
        "{BASE}scalar strsc = \"hello\"\nscalar numsc = 5\nquietly summarize n\n"
    ));
    let h = host(&mut s);
    assert_eq!(h.st_numscalar("numsc").unwrap(), Some(r(5.0)));
    assert_eq!(h.st_numscalar("nosuch").unwrap(), None);
    // A string scalar is not numeric (and vice versa): Stata returns J(0, 0, .).
    assert_eq!(h.st_numscalar("strsc").unwrap(), None);
    assert_eq!(
        h.st_strscalar("strsc").unwrap().as_deref(),
        Some(&b"hello"[..])
    );
    assert_eq!(h.st_strscalar("numsc").unwrap(), None);
    assert_eq!(h.st_numscalar("r(N)").unwrap(), Some(r(5.0)));
    assert_eq!(h.st_numscalar("r(mean)").unwrap(), Some(r(3.0)));
    assert_eq!(h.st_numscalar("c(N)").unwrap(), Some(r(5.0)));
    assert_eq!(h.st_numscalar("c(k)").unwrap(), Some(r(5.0)));
    assert_eq!(h.st_numscalar("c(maxbyte)").unwrap(), Some(r(100.0)));

    // Setting: named scalars keep missing tags; r()/e() scalars land in their stores.
    h.st_numscalar_set("sca", Some(m(MissingTag::B))).unwrap();
    h.st_numscalar_set("r(foo)", Some(r(7.5))).unwrap();
    h.st_numscalar_set("e(bar)", Some(r(-1.0))).unwrap();
    h.st_strscalar_set("txt", Some("w\u{f6}rld".as_bytes()))
        .unwrap();
    assert_eq!(h.st_numscalar("sca").unwrap(), Some(m(MissingTag::B)));
    assert_eq!(h.st_numscalar("r(foo)").unwrap(), Some(r(7.5)));
    assert_eq!(h.st_numscalar("e(bar)").unwrap(), Some(r(-1.0)));
    assert_eq!(
        h.st_strscalar("txt").unwrap().as_deref(),
        Some("w\u{f6}rld".as_bytes())
    );
    assert_rc(h.st_numscalar_set("c(N)", Some(r(1.0))), 3300);
    run(&mut s, "scalar is_b = (sca == .b)\nscalar r_foo = r(foo)");
    assert_eq!(s.scalar("is_b").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("r_foo").unwrap().to_stata_string(), "7.5");

    // Dropping.
    let h = host(&mut s);
    h.st_numscalar_set("sca", None).unwrap();
    h.st_strscalar_set("txt", None).unwrap();
    h.st_numscalar_set("r(foo)", None).unwrap();
    assert_eq!(h.st_numscalar("sca").unwrap(), None);
    assert_eq!(h.st_strscalar("txt").unwrap(), None);
    assert_eq!(h.st_numscalar("r(foo)").unwrap(), None);
}

#[test]
fn string_scalars_macros_and_characteristics_round_trip_exact_bytes() {
    // Stata 19.5 keeps any bytes (a lone UTF-8 lead byte, 0xFF) in string scalars, macros, and
    // characteristics; reading them back returns the same bytes. Only a scalar keeps a NUL and
    // what follows it.
    let mut s = session(BASE);
    let h = host(&mut s);
    let lead: &[u8] = &[0xC3];
    let mixed: &[u8] = &[65, 200, 0, 66, 0xC3, 0xA9, 0xFF];
    h.st_strscalar_set("sc", Some(lead)).unwrap();
    h.st_strscalar_set("sm", Some(mixed)).unwrap();
    h.st_local_set("lc", lead).unwrap();
    h.st_global_set("gc", mixed).unwrap();
    h.st_global_set("n[raw]", &[0xFF, 0xFE]).unwrap();
    assert_eq!(h.st_strscalar("sc").unwrap().as_deref(), Some(lead));
    assert_eq!(h.st_strscalar("sm").unwrap().as_deref(), Some(mixed));
    assert_eq!(h.st_local("lc").unwrap(), lead);
    assert_eq!(h.st_global("gc").unwrap(), mixed[..2]);
    assert_eq!(h.st_global("n[raw]").unwrap(), [0xFF, 0xFE]);
    // The Stata side sees the same bytes.
    run(
        &mut s,
        "scalar n1 = strlen(sc)\nscalar n2 = strlen(sm)\nscalar e3 = (sc == char(195))\nscalar n4 = strlen(\"`lc'\")",
    );
    for (name, want) in [("n1", "1"), ("n2", "7"), ("e3", "1"), ("n4", "1")] {
        assert_eq!(s.scalar(name).unwrap().to_stata_string(), want, "{name}");
    }
}

#[test]
fn locals_globals_return_macros_and_characteristics() {
    let mut s = session(&format!(
        "{BASE}local lx \"abc\"\nglobal gg \"hi\"\nquietly regress n y\n"
    ));
    s.dataset_mut().set_characteristic("n", "note", "mynote");
    let h = host(&mut s);
    assert_eq!(h.st_local("lx").unwrap(), b"abc");
    assert_eq!(h.st_local("nosuch").unwrap(), b"");
    h.st_local_set("ly", b"def").unwrap();
    assert_eq!(h.st_global("gg").unwrap(), b"hi");
    h.st_global_set("gg2", b"val").unwrap();
    // e()/r() macros; an e() scalar is not a macro.
    assert_eq!(h.st_global("e(cmd)").unwrap(), b"regress");
    assert_eq!(h.st_global("e(N)").unwrap(), b"");
    h.st_global_set("e(myglob)", b"abc").unwrap();
    h.st_global_set("r(rmac)", b"xyz").unwrap();
    assert_eq!(h.st_global("e(myglob)").unwrap(), b"abc");
    assert_eq!(h.st_global("r(rmac)").unwrap(), b"xyz");
    // c() values and characteristics.
    assert_eq!(h.st_global("c(version)").unwrap(), b"");
    assert_eq!(h.st_global("c(dirsep)").unwrap(), b"/");
    assert!(!h.st_global("c(pwd)").unwrap().is_empty());
    assert_eq!(h.st_global("n[note]").unwrap(), b"mynote");
    h.st_global_set("n[note2]", b"hello").unwrap();
    h.st_global_set("_dta[about]", b"data").unwrap();
    assert_rc(h.st_global_set("nosuch[x]", b"y"), 3500);
    assert_rc(h.st_global_set("c(pwd)", b"/"), 3300);
    run(
        &mut s,
        "assert \"`ly'\" == \"def\"\nassert \"$gg2\" == \"val\"",
    );
    assert_eq!(s.dataset().characteristic("n", "note2"), Some("hello"));
    assert_eq!(s.dataset().characteristic("_dta", "about"), Some("data"));

    // Empty values clear.
    let h = host(&mut s);
    h.st_local_set("ly", b"").unwrap();
    h.st_global_set("gg2", b"").unwrap();
    h.st_global_set("n[note2]", b"").unwrap();
    h.st_global_set("e(myglob)", b"").unwrap();
    assert_eq!(h.st_local("ly").unwrap(), b"");
    assert_eq!(h.st_global("gg2").unwrap(), b"");
    assert_eq!(h.st_global("n[note2]").unwrap(), b"");
    assert_eq!(h.st_global("e(myglob)").unwrap(), b"");
    assert!(s.global_macro("gg2").is_none());
}

#[test]
fn c_values_are_typed() {
    let mut s = session(BASE);
    let h = host(&mut s);
    assert_eq!(h.c_value("N").unwrap(), MataValue::real(5.0));
    // Black-box Stata 19.5: `c("version")` / `c("stata_version")` are real scalars (`eltype == "real"`),
    // while `c("os")` is a string scalar.
    assert_eq!(h.c_value("version").unwrap(), MataValue::real(19.5));
    assert_eq!(h.c_value("stata_version").unwrap(), MataValue::real(19.5));
    assert!(matches!(
        h.c_value("os").unwrap(),
        MataValue::StringMatrix(_)
    ));
    assert_eq!(
        h.c_value("nosuch_value").unwrap(),
        MataValue::missing(MissingTag::Dot)
    );
}

// ---------------------------------------------------------------------------------------------
// Re-entrant stata()
// ---------------------------------------------------------------------------------------------

#[test]
fn exec_stata_returns_codes_and_honors_output_and_local_options() {
    let mut s = session(BASE);
    s.clear_output();
    let h = host(&mut s);
    let default = ExecStataOptions::default();
    assert_eq!(h.exec_stata("display \"shown\"", default).unwrap(), 0);
    let quiet = ExecStataOptions {
        nooutput: true,
        nomacrolocal: false,
    };
    assert_eq!(h.exec_stata("display \"hidden\"", quiet).unwrap(), 0);
    // Nonzero codes come back as values; the message shows unless nooutput.
    assert_eq!(h.exec_stata("drop nosuchvar", default).unwrap(), 111);
    assert_eq!(h.exec_stata("summarize nosuchvar2", quiet).unwrap(), 111);
    // `capture` inside the command succeeds.
    assert_eq!(h.exec_stata("capture drop nosuchvar", default).unwrap(), 0);
    let out = s.take_output();
    assert!(out.contains("shown"), "{out}");
    assert!(!out.contains("hidden"), "{out}");
    assert!(out.contains("nosuchvar"), "{out}");
    assert!(!out.contains("nosuchvar2"), "{out}");
    assert!(s.output_enabled());

    // By default the command shares the caller's locals; nomacrolocal isolates them. (`_rc`
    // is still 111 from the captured `drop`, as in Stata, so the outcome is not checked.)
    s.run_script("local who \"caller\"").unwrap();
    let h = host(&mut s);
    assert_eq!(h.exec_stata("local seen \"`who'\"", default).unwrap(), 0);
    assert_eq!(h.st_local("seen").unwrap(), b"caller");
    let isolated = ExecStataOptions {
        nooutput: false,
        nomacrolocal: true,
    };
    assert_eq!(
        h.exec_stata("local seen2 \"`who'\"\nlocal leaked 1", isolated)
            .unwrap(),
        0
    );
    assert_eq!(h.st_local("leaked").unwrap(), b"");
    assert_eq!(h.st_local("who").unwrap(), b"caller");
}

#[test]
fn exec_stata_state_changes_are_visible_to_the_bridge() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let default = ExecStataOptions::default();
    assert_eq!(h.exec_stata("gen double w = n * 2", default).unwrap(), 0);
    assert_eq!(h.st_varindex("w", false).unwrap(), Some(6));
    assert_eq!(h.exec_stata("scalar k = 42", default).unwrap(), 0);
    assert_eq!(h.st_numscalar("k").unwrap(), Some(r(42.0)));
    assert_eq!(
        h.exec_stata("matrix Z = (1, 2 \\ 3, 4)", default).unwrap(),
        0
    );
    assert_eq!(h.st_matrix("Z").unwrap().unwrap().shape(), (2, 2));
    // Stores made through the bridge are visible to Stata code.
    h.st_store(&ObsSpec::List(vec![1]), &names("w"), None, &reals(&[-5.0]))
        .unwrap();
    assert_eq!(h.exec_stata("assert w[1] == -5", default).unwrap(), 0);
    assert_eq!(h.exec_stata("assert w[1] == 0", default).unwrap(), 9);
}

// ---------------------------------------------------------------------------------------------
// Trace
// ---------------------------------------------------------------------------------------------

#[test]
fn record_mata_fn_trace_records_name_and_source_sha() {
    let mut s = StataSession::new(std::env::temp_dir());
    let sha = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    let h = host(&mut s);
    h.record_mata_fn_trace("mymean", sha);
    h.record_mata_fn_trace("helper", "00ff");
    let trace = s.execution_trace();
    assert_eq!(trace.len(), 2);
    assert_eq!(trace[0].kind, TraceKind::MataFn);
    assert_eq!(trace[0].name, "mymean");
    assert_eq!(trace[0].source_sha256, sha);
    assert_eq!(trace[0].source_path, None);
    assert_eq!(trace[1].name, "helper");
}

// ---------------------------------------------------------------------------------------------
// String `J()` under an address-space limit
// ---------------------------------------------------------------------------------------------

/// Set when this test binary re-executes itself as the rlimited child.
const RLIMIT_CHILD_ENV: &str = "RUSTATA_MATA_HOST_RLIMIT_CHILD";

/// Child half of [`string_j_never_aborts_under_an_address_space_limit`]; a no-op unless
/// re-executed with [`RLIMIT_CHILD_ENV`]. Replicates 20,000-byte strings (built by repetition
/// and by concatenation) 30,000 times, which needs ~600 MB if each copy owned its bytes.
#[test]
fn string_j_rlimit_child() {
    if std::env::var_os(RLIMIT_CHILD_ENV).is_none() {
        return;
    }
    #[cfg(target_os = "macos")]
    macos_heap_limit::set(384 << 20);
    let mut s = StataSession::new(std::env::temp_dir());
    let outcome = s
        .run_script(
            "mata: s = \"x\" * 20000\n\
             capture mata: n1 = rows(J(30000, 1, s))\n\
             scalar rc1 = _rc\n\
             mata: t = \"\"\n\
             mata: for (i = 1; i <= 20000; i++) t = t + \"y\"\n\
             capture mata: n2 = rows(J(30000, 1, t))\n\
             scalar rc2 = _rc\n\
             capture mata: X = J(3000, 10, (s, t))\n\
             scalar rc3 = _rc\n\
             capture mata: st_numscalar(\"n1\", n1)\n\
             capture mata: st_numscalar(\"n2\", n2)\n\
             capture mata: st_numscalar(\"len3\", strlen(X[3000, 20]))\n",
        )
        .expect("child script runs");
    assert_eq!(outcome.rc, 0);
    let get = |name: &str| {
        s.scalar(name)
            .map_or_else(|| "absent".to_string(), |v| v.to_stata_string())
    };
    println!(
        "RLIMIT_CHILD rc1={} n1={} rc2={} n2={} rc3={} len3={}",
        get("rc1"),
        get("n1"),
        get("rc2"),
        get("n2"),
        get("rc3"),
        get("len3")
    );
}

/// `J(30000, 1, s)` of a 20,000-byte string under a 384 MiB address-space limit either succeeds
/// or fails with the recoverable `r(3900)`; it never aborts the process (SIGABRT, status 134).
#[cfg(unix)]
#[test]
fn string_j_never_aborts_under_an_address_space_limit() {
    use std::os::unix::process::ExitStatusExt;
    let exe = std::env::current_exe().expect("test binary path");
    // Darwin uses the child-side live heap limit in macos_heap_limit.
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new(&exe);
    #[cfg(not(target_os = "macos"))]
    let mut command = {
        let mut shell = std::process::Command::new("sh");
        shell
            .args(["-c", "ulimit -v 393216 && exec \"$0\" \"$@\""])
            .arg(&exe);
        shell
    };
    let output = command
        .args([
            "--exact",
            "string_j_rlimit_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(RLIMIT_CHILD_ENV, "1")
        .env("MALLOC_ARENA_MAX", "1")
        .output()
        .expect("spawn rlimited child");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.signal(),
        None,
        "child killed by a signal: {:?}\n{stdout}",
        output.status
    );
    assert!(
        output.status.success(),
        "child failed: {:?}\n{stdout}",
        output.status
    );
    // libtest may print `test string_j_rlimit_child ... ` on the same line as the report.
    let line = stdout
        .lines()
        .find_map(|l| l.find("RLIMIT_CHILD ").map(|at| &l[at..]))
        .unwrap_or_else(|| panic!("no child report in {stdout}"));
    for (rc, n) in [("rc1", "n1"), ("rc2", "n2"), ("rc3", "len3")] {
        let field = |key: &str| {
            line.split_whitespace()
                .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
                .unwrap_or_else(|| panic!("{key} missing from {line}"))
                .to_string()
        };
        match field(rc).as_str() {
            "0" => {
                let expected = if n == "len3" { "20000" } else { "30000" };
                assert_eq!(field(n), expected, "{line}");
            }
            "3900" => {}
            other => panic!("{rc} = {other}: expected 0 or 3900 in {line}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Byte-exact macro expansion into Mata, `///` in block comments
// ---------------------------------------------------------------------------------------------

/// #6 a byte stored in a macro is one byte wherever the macro expands into a Mata string
/// literal (one-line statement, block, compound string, `stata()` command), and a genuine
/// `U+10FF41` in caller source is its own four bytes through scalars, macros, Mata, and
/// `stata()`, never the escaped byte "A". Values probe-verified against Stata 19.5.
#[test]
fn macro_bytes_reach_mata_exactly_and_escape_block_characters_never_collide() {
    let mut s = session(
        "clear\nset obs 1\ngen str1 s = \"\u{e9}\"\n\
         mata: st_local(\"lc\", st_sdata(1, \"s\")); st_global(\"gc\", st_sdata(1, \"s\"))\n\
         mata: a = \"`lc'\"; st_numscalar(\"n1\", strlen(a)); st_numscalar(\"a1\", ascii(a))\n\
         mata: a = \"$gc\"; st_numscalar(\"n2\", strlen(a)); st_numscalar(\"a2\", ascii(a))\n\
         mata: a = `\"`lc'\"'; st_numscalar(\"n3\", strlen(a))\n\
         mata:\nb = \"x`lc'y\"\nst_numscalar(\"n4\", strlen(b))\nend\n\
         mata: stata(\"scalar s5 = \" + char(34) + st_local(\"lc\") + char(34))\n\
         scalar n5 = strlen(s5)\n\
         local u \"\u{10FF41}\"\n\
         scalar s7 = \"\u{10FF41}\"\n\
         scalar n7 = strlen(s7)\n\
         scalar e7 = (s7 == \"A\")\n\
         scalar n8 = strlen(\"`u'\")\n\
         mata: a = \"`u'\"; st_numscalar(\"n9\", strlen(a)); st_numscalar(\"e9\", a == \"A\")\n\
         mata: a = st_strscalar(\"s7\"); st_numscalar(\"n10\", strlen(a))\n\
         mata: stata(`\"scalar s11 = \"\u{10FF41}\"\"')\n\
         scalar n11 = strlen(s11)\n\
         scalar e11 = (s11 == \"A\")\n",
    );
    for (name, want) in [
        ("n1", "1"),
        ("a1", "195"),
        ("n2", "1"),
        ("a2", "195"),
        ("n3", "1"),
        ("n4", "3"),
        ("n5", "1"),
        ("n7", "4"),
        ("e7", "0"),
        ("n8", "4"),
        ("n9", "4"),
        ("e9", "0"),
        ("n10", "4"),
        ("n11", "4"),
        ("e11", "0"),
    ] {
        assert_eq!(s.scalar(name).unwrap().to_stata_string(), want, "{name}");
    }
    // Display decodes the escapes: the genuine character is shown as itself.
    s.clear_output();
    run(&mut s, "display \"`u'\"");
    assert!(s.output().contains('\u{10FF41}'), "{:?}", s.output());
    assert!(!s.output().contains('\u{10FFF4}'), "{:?}", s.output());
}

/// #6 do-files are read as bytes: a Latin-1 byte inside a string literal is one byte (it used
/// to be replaced by U+FFFD), and a genuine `U+10FF41` stays four bytes.
#[test]
fn do_file_source_is_byte_exact() {
    let dir = tempfile::tempdir().unwrap();
    let mut src = b"scalar n1 = strlen(\"".to_vec();
    src.push(0xE9);
    src.extend_from_slice(b"\")\nmata: st_numscalar(\"n2\", strlen(\"");
    src.push(0xE9);
    src.extend_from_slice(b"\"))\n");
    src.extend_from_slice("scalar n3 = strlen(\"\u{10FF41}\")\n".as_bytes());
    std::fs::write(dir.path().join("bytes.do"), &src).unwrap();
    let mut s = StataSession::new(dir.path());
    s.run_do_file("bytes.do").unwrap();
    assert_eq!(s.scalar("n1").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("n2").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("n3").unwrap().to_stata_string(), "4");
}

/// #7 `//` and `///` count only outside block comments and strings: a block comment holding
/// `///` between `}` and `else` (or before a later statement) is just a comment, and `///`
/// inside a string is text.
#[test]
fn continuation_markers_inside_block_comments_and_strings_are_text() {
    let s = session(
        "mata:\nx = 0\nif (x) {\n    a = 1\n}\n/* disabled: x = a /// comment */\nelse {\n    a = 2\n}\n\
         st_numscalar(\"a\", a)\n\
         b = 1\n/* outer /* inner */ still /// comment */\nb = b + 5\nst_numscalar(\"b\", b)\n\
         s = \"/// not a continuation\"\nst_numscalar(\"n\", strlen(s))\n\
         c = 4 /* it\"s */ ///\n + 6\nst_numscalar(\"c\", c)\nend\n",
    );
    for (name, want) in [("a", "2"), ("b", "6"), ("n", "22"), ("c", "10")] {
        assert_eq!(s.scalar(name).unwrap().to_stata_string(), want, "{name}");
    }
}

/// Literal `U+10FF41` must survive variable/data/value labels, filenames (`file
/// open`, `file write`, `use`/`save`, `mata: fileexists()`), and Mata `display()` without
/// leaking escape sequences or double-decoding to ASCII `"A"`.
#[test]
fn literal_pua_survives_labels_filenames_and_mata_display() {
    let dir = tempfile::tempdir().unwrap();
    let pua = "\u{10FF41}";
    let fname = format!("file_{pua}.txt");
    std::fs::write(dir.path().join(&fname), format!("hello_{pua}\n")).unwrap();

    let mut s = StataSession::new(dir.path());
    let script = format!(
        "clear\n\
         set obs 1\n\
         gen x = 1\n\
         label variable x \"{pua}\"\n\
         label data \"data_{pua}\"\n\
         label define vl 1 \"val_{pua}\"\n\
         label values x vl\n\
         local vlab : variable label x\n\
         local flab : label vl 1\n\
         mata: st_numscalar(\"lbl_len\", strlen(st_varlabel(1)))\n\
         mata: st_numscalar(\"lbl_eq\", st_varlabel(1) == \"{pua}\")\n\
         mata: st_numscalar(\"mac_eq\", \"`vlab'\" == \"{pua}\")\n\
         mata: st_numscalar(\"val_eq\", \"`flab'\" == \"val_{pua}\")\n\
         file open fh using \"{fname}\", read text\n\
         file read fh line\n\
         file close fh\n\
         mata: st_numscalar(\"read_eq\", \"`line'\" == \"hello_{pua}\")\n\
         mata: st_numscalar(\"exists\", fileexists(\"{fname}\"))\n\
         file open out using \"out_{pua}.txt\", write replace\n\
         file write out \"{pua}\"\n\
         file close out\n"
    );
    run(&mut s, &script);
    assert_eq!(s.scalar("lbl_len").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("lbl_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("mac_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("val_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("read_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("exists").unwrap().to_stata_string(), "1");
    assert_eq!(
        std::fs::read(dir.path().join(format!("out_{pua}.txt"))).unwrap(),
        pua.as_bytes()
    );

    // Mata `display()` and Stata `display` both print literal `U+10FF41`, never `"A"`.
    s.clear_output();
    run(&mut s, &format!("mata: display(\"{pua}\")"));
    assert_eq!(s.output().trim(), pua, "{:?}", s.output());
    s.clear_output();
    run(&mut s, &format!("display \"{pua}\""));
    assert_eq!(s.output().trim(), pua, "{:?}", s.output());

    // P1 #1: `: display` preserves literal `U+10FF41` (4 bytes) and lone byte 0xC3.
    run(
        &mut s,
        "local u_disp : display uchar(1113921)\n\
         local b_disp : display char(195)\n\
         mata: st_numscalar(\"u_disp_len\", strlen(st_local(\"u_disp\")))\n\
         mata: st_numscalar(\"u_disp_eq\", st_local(\"u_disp\") == uchar(1113921))\n\
         mata: st_numscalar(\"b_disp_len\", strlen(st_local(\"b_disp\")))\n\
         mata: st_numscalar(\"b_disp_b\", ascii(st_local(\"b_disp\")))\n",
    );
    assert_eq!(s.scalar("u_disp_len").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("u_disp_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("b_disp_len").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("b_disp_b").unwrap().to_stata_string(), "195");

    // Variable labels preserve truncated non-UTF-8 byte 0xC3 through both
    // `: variable label` and `st_varlabel()`.
    run(
        &mut s,
        "gen str1 s = \"é\"\n\
         mata: st_local(\"cut\", st_sdata(1, \"s\"))\n\
         label variable s \"`cut'\"\n\
         local recovered : variable label s\n\
         mata: st_numscalar(\"rec_len\", strlen(st_local(\"recovered\")))\n\
         mata: st_numscalar(\"rec_eq\", st_local(\"recovered\") == char(195))\n\
         mata: st_numscalar(\"vlab_len\", strlen(st_varlabel(\"s\")))\n\
         mata: st_numscalar(\"vlab_b\", ascii(st_varlabel(\"s\")))\n",
    );
    assert_eq!(s.scalar("rec_len").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("rec_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("vlab_len").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("vlab_b").unwrap().to_stata_string(), "195");

    // `display char(195) char(169)` joins raw bytes before UTF-8 decode ("é"),
    // and `scalar list txt` decodes kernel escapes to literal `U+10FF41`.
    s.clear_output();
    run(&mut s, "display char(195) char(169)");
    assert_eq!(s.output().trim(), "é", "{:?}", s.output());
    s.clear_output();
    run(&mut s, "scalar txt = uchar(1113921)\nscalar list txt");
    assert!(s.output().contains(pua), "{:?}", s.output());
    assert!(!s.output().contains('\u{10FFF4}'), "{:?}", s.output());

    // P1 #1: `.dta` save/use preserves literal `U+10FF41` (4 bytes) in variable,
    // dataset, value labels, and characteristics without PUA escape corruption.
    run(
        &mut s,
        &format!(
            "clear\n\
             set obs 1\n\
             gen double x = 1\n\
             label data \"{pua}\"\n\
             label variable x \"{pua}\"\n\
             label define vlp 1 \"{pua}\"\n\
             label values x vlp\n\
             mata: st_global(\"x[pua_note]\", \"{pua}\")\n\
             save \"pua_roundtrip.dta\", replace\n\
             clear\n\
             use \"pua_roundtrip.dta\", clear\n\
             local dl : data label\n\
             local vl : variable label x\n\
             local el : label vlp 1\n\
             mata: st_numscalar(\"dta_vlen\", strlen(st_varlabel(1)))\n\
             mata: st_numscalar(\"dta_veq\", st_varlabel(1) == \"{pua}\")\n\
             mata: st_numscalar(\"dta_dlen\", strlen(st_local(\"dl\")))\n\
             mata: st_numscalar(\"dta_vmeq\", st_local(\"vl\") == \"{pua}\")\n\
             mata: st_numscalar(\"dta_eleq\", st_local(\"el\") == \"{pua}\")\n\
             mata: st_numscalar(\"dta_chlen\", strlen(st_global(\"x[pua_note]\")))\n\
             mata: st_numscalar(\"dta_cheq\", st_global(\"x[pua_note]\") == \"{pua}\")\n"
        ),
    );
    assert_eq!(
        s.dataset().variable("x").unwrap().label.as_deref(),
        Some(pua)
    );
    assert_eq!(s.dataset().dataset_label(), Some(pua));
    assert_eq!(s.dataset().characteristic("x", "pua_note"), Some(pua));
    assert_eq!(s.scalar("dta_vlen").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("dta_veq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("dta_dlen").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("dta_vmeq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("dta_eleq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("dta_chlen").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("dta_cheq").unwrap().to_stata_string(), "1");

    // 78 ASCII `'a'` + literal `U+10FF41` (79 Unicode chars, 82 bytes) is NOT
    // truncated at 80 bytes; truncation counts 80 Unicode characters.
    let lbl79 = format!("{}{pua}", "a".repeat(78));
    let lbl81 = format!("{}{pua}", "a".repeat(80));
    run(
        &mut s,
        &format!(
            "label variable x \"{lbl79}\"\n\
             mata: st_numscalar(\"l79_bytes\", strlen(st_varlabel(1)))\n\
             mata: st_numscalar(\"l79_eq\", st_varlabel(1) == \"{lbl79}\")\n\
             label variable x \"{lbl81}\"\n\
             mata: st_numscalar(\"l81_bytes\", strlen(st_varlabel(1)))\n"
        ),
    );
    assert_eq!(s.scalar("l79_bytes").unwrap().to_stata_string(), "82");
    assert_eq!(s.scalar("l79_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("l81_bytes").unwrap().to_stata_string(), "80");

    // Adjacent `char(195)` + `char(169)` locals form 2-byte `"é"` in a value
    // label so `decode` and `encode ..., noextend` agree, and lone `char(195)` also round-trips.
    run(
        &mut s,
        "clear\n\
         set obs 1\n\
         mata: st_local(\"b1\", char(195))\n\
         mata: st_local(\"b2\", char(169))\n\
         label define lb 7 \"`b1'`b2'\" 8 \"`b1'\"\n\
         gen int g = 7\n\
         label values g lb\n\
         decode g, gen(dg)\n\
         gen str2 e = \"é\"\n\
         encode e, gen(enc_e) label(lb) noextend\n\
         mata: st_numscalar(\"dec_len\", strlen(st_sdata(1, \"dg\")))\n\
         mata: st_numscalar(\"dec_eq\", st_sdata(1, \"dg\") == \"é\")\n\
         mata: st_numscalar(\"enc_val\", st_data(1, \"enc_e\"))\n\
         replace g = 8\n\
         decode g, gen(dg8)\n\
         encode dg8, gen(enc8) label(lb) noextend\n\
         local l8 : label lb 8\n\
         mata: st_numscalar(\"dec8_len\", strlen(st_sdata(1, \"dg8\")))\n\
         mata: st_numscalar(\"dec8_b\", ascii(st_sdata(1, \"dg8\")))\n\
         mata: st_numscalar(\"enc8_val\", st_data(1, \"enc8\"))\n\
         mata: st_numscalar(\"mac8_b\", ascii(st_local(\"l8\")))\n",
    );
    assert_eq!(s.scalar("dec_len").unwrap().to_stata_string(), "2");
    assert_eq!(s.scalar("dec_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("enc_val").unwrap().to_stata_string(), "7");
    assert_eq!(s.scalar("dec8_len").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("dec8_b").unwrap().to_stata_string(), "195");
    assert_eq!(s.scalar("enc8_val").unwrap().to_stata_string(), "8");
    assert_eq!(s.scalar("mac8_b").unwrap().to_stata_string(), "195");

    // `list s, noobs clean` prints literal `U+10FF41`, NOT `"A"`, and
    // `levelsof` keeps literal `U+10FF41` in both screen output and `r(levels)`.
    s.clear_output();
    run(
        &mut s,
        &format!(
            "clear\n\
             set obs 1\n\
             gen str4 s = \"{pua}\"\n\
             list s, noobs clean\n"
        ),
    );
    let lines: Vec<&str> = s.output().lines().collect();
    assert_eq!(
        lines.last().copied().map(str::trim),
        Some(pua),
        "{:?}",
        s.output()
    );
    s.clear_output();
    run(
        &mut s,
        &format!(
            "levelsof s, local(lv) clean\n\
             mata: st_numscalar(\"lv_len\", strlen(st_local(\"lv\")))\n\
             mata: st_numscalar(\"lv_eq\", st_local(\"lv\") == \"{pua}\")\n"
        ),
    );
    assert_eq!(s.output().trim(), pua, "{:?}", s.output());
    assert_eq!(s.scalar("lv_len").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("lv_eq").unwrap().to_stata_string(), "1");

    // Lone non-UTF-8 byte 0xC3 survives `.dta` save/use across variable label,
    // dataset label, value label, and characteristics without becoming U+FFFD.
    run(
        &mut s,
        "clear\n\
         set obs 1\n\
         gen str1 raw_s = \"é\"\n\
         mata: st_local(\"b1\", st_sdata(1, \"raw_s\"))\n\
         gen double x = 7\n\
         label data \"`b1'\"\n\
         label variable x \"`b1'\"\n\
         label define lk 7 \"`b1'\"\n\
         label values x lk\n\
         mata: st_global(\"x[note1]\", char(195))\n\
         save \"raw_c3_meta.dta\", replace\n\
         clear\n\
         use \"raw_c3_meta.dta\", clear\n\
         local dl : data label\n\
         local vl : variable label x\n\
         local el : label lk 7\n\
         mata: st_numscalar(\"c3_dl_len\", strlen(st_local(\"dl\")))\n\
         mata: st_numscalar(\"c3_dl_b\", ascii(st_local(\"dl\")))\n\
         mata: st_numscalar(\"c3_vl_len\", strlen(st_varlabel(\"x\")))\n\
         mata: st_numscalar(\"c3_vl_b\", ascii(st_varlabel(\"x\")))\n\
         mata: st_numscalar(\"c3_vm_b\", ascii(st_local(\"vl\")))\n\
         mata: st_numscalar(\"c3_el_len\", strlen(st_local(\"el\")))\n\
         mata: st_numscalar(\"c3_el_b\", ascii(st_local(\"el\")))\n\
         mata: st_numscalar(\"c3_ch_len\", strlen(st_global(\"x[note1]\")))\n\
         mata: st_numscalar(\"c3_ch_b\", ascii(st_global(\"x[note1]\")))\n",
    );
    for (k, want) in [
        ("c3_dl_len", "1"),
        ("c3_dl_b", "195"),
        ("c3_vl_len", "1"),
        ("c3_vl_b", "195"),
        ("c3_vm_b", "195"),
        ("c3_el_len", "1"),
        ("c3_el_b", "195"),
        ("c3_ch_len", "1"),
        ("c3_ch_b", "195"),
    ] {
        assert_eq!(s.scalar(k).unwrap().to_stata_string(), want, "scalar {k}");
    }

    // `collapse`, `tostring, generate()`, `recode, generate()`, and
    // `order` preserve raw 0xC3 bytes in variable labels, value labels, dataset labels, and
    // characteristics.
    run(
        &mut s,
        "clear\n\
         set obs 2\n\
         gen double x = 7\n\
         gen double y = _n\n\
         mata: st_local(\"b1\", char(195))\n\
         label data \"`b1'\"\n\
         label variable x \"`b1'\"\n\
         label define lk 7 \"`b1'\"\n\
         label values x lk\n\
         mata: st_global(\"x[note1]\", char(195))\n\
         tostring x, generate(sx) force\n\
         order sx x y\n\
         mata: st_numscalar(\"ts_len\", strlen(st_varlabel(\"sx\")))\n\
         mata: st_numscalar(\"ts_b\", ascii(st_varlabel(\"sx\")))\n\
         mata: st_numscalar(\"ord_ch_b\", ascii(st_global(\"x[note1]\")))\n\
         collapse (mean) y, by(x)\n\
         local cl_el : label lk 7\n\
         local cl_dl : data label\n\
         mata: st_numscalar(\"cl_el_len\", strlen(st_local(\"cl_el\")))\n\
         mata: st_numscalar(\"cl_el_b\", ascii(st_local(\"cl_el\")))\n\
         mata: st_numscalar(\"cl_vl_b\", ascii(st_varlabel(\"x\")))\n\
         mata: st_numscalar(\"cl_dl_b\", ascii(st_local(\"cl_dl\")))\n\
         mata: st_numscalar(\"cl_ch_b\", ascii(st_global(\"x[note1]\")))\n",
    );
    for (k, want) in [
        ("ts_len", "1"),
        ("ts_b", "195"),
        ("ord_ch_b", "195"),
        ("cl_el_len", "1"),
        ("cl_el_b", "195"),
        ("cl_vl_b", "195"),
        ("cl_dl_b", "195"),
        ("cl_ch_b", "195"),
    ] {
        assert_eq!(s.scalar(k).unwrap().to_stata_string(), want, "scalar {k}");
    }

    // `tabulate, generate()` and `egen group(), label` preserve mixed UTF-8 + raw
    // non-UTF-8 bytes (`"ét"` + `0xC3` from `gen str4 s = "été"`) after `.dta` save/use.
    run(
        &mut s,
        "clear\n\
         set obs 1\n\
         gen str4 s = \"été\"\n\
         mata: st_local(\"mix\", st_sdata(1, \"s\"))\n\
         gen double x = 7\n\
         label define lk 7 \"`mix'\"\n\
         label values x lk\n\
         save \"mixed_vl.dta\", replace\n\
         clear\n\
         use \"mixed_vl.dta\", clear\n\
         tabulate x, generate(tx)\n\
         egen g = group(x), label\n\
         local gl : label g 1\n\
         mata: st_numscalar(\"tx_len\", strlen(st_varlabel(\"tx1\")))\n\
         mata: st_numscalar(\"tx_eq\", st_varlabel(\"tx1\") == \"x==\" + \"ét\" + char(195))\n\
         mata: st_numscalar(\"gl_len\", strlen(st_local(\"gl\")))\n\
         mata: st_numscalar(\"gl_eq\", st_local(\"gl\") == \"ét\" + char(195))\n",
    );
    assert_eq!(s.scalar("tx_len").unwrap().to_stata_string(), "7");
    assert_eq!(s.scalar("tx_eq").unwrap().to_stata_string(), "1");
    assert_eq!(s.scalar("gl_len").unwrap().to_stata_string(), "4");
    assert_eq!(s.scalar("gl_eq").unwrap().to_stata_string(), "1");
}

// ---------------------------------------------------------------------------------------------
// Findfile, paths, dataset mutation, st_updata, timers, source-backed libraries
// ---------------------------------------------------------------------------------------------

/// A session working in `dir`, with no `PERSONAL` / `PLUS` / `OLDPLACE` directories.
fn session_in(dir: &std::path::Path) -> StataSession {
    let mut s = StataSession::new(std::fs::canonicalize(dir).unwrap());
    s.set_ado_sysdirs(rustata_kernel::session::AdoSysdirs::from_home(None));
    s
}

/// `_rc` of `line` run under `capture`.
fn rc_of(s: &mut StataSession, line: &str) -> i32 {
    // The final `capture` resets `_rc`, so later scripts start from `_rc == 0`.
    let script = format!("capture {line}\ncapture scalar __rc = _rc\n");
    s.run_script(&script)
        .unwrap_or_else(|err| panic!("{script:?} failed: {err}"));
    scalar(s, "__rc") as i32
}

fn scalar(s: &StataSession, name: &str) -> f64 {
    match s.scalar(name) {
        Some(rustata_kernel::StataScalar::Float(v)) => *v,
        other => panic!("scalar {name}: {other:?}"),
    }
}

/// The string a Mata expression evaluates to (through a global macro).
fn mata_text(s: &mut StataSession, expr: &str) -> String {
    run(s, &format!("mata: st_global(\"__aie113\", {expr})\n"));
    s.global_macro("__aie113").unwrap_or_default().to_string()
}

fn mata_real(s: &mut StataSession, expr: &str) -> f64 {
    run(s, &format!("mata: st_numscalar(\"__aie113r\", {expr})\n"));
    scalar(s, "__aie113r")
}

fn write(path: &std::path::Path, text: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, text).unwrap();
}

/// `findfile(name [, path])` (black-box Stata 19.5): the ado-path's working-directory entry
/// reports `./name`; an explicit `;` path (quotes stripped, blanks kept, missing entries
/// skipped) reports `pathjoin(dir, name)`, also in the letter subdirectory; absolute names,
/// directories, case mismatches, and an empty path find nothing; `adopath +` extends the
/// default search; `PLUS` and absolute directories join like any other entry.
#[test]
fn findfile_searches_the_adopath_and_explicit_paths_like_stata() {
    let root = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    write(&wd.join("zzff.txt"), "a");
    write(&wd.join("sub1/zzsub.txt"), "b");
    write(&wd.join("sub1/z/zzlet.txt"), "c");
    write(&wd.join("sub1/_/1num.txt"), "d");
    std::fs::create_dir_all(wd.join("dd")).unwrap();
    let mut s = session_in(&wd);
    let ff = |s: &mut StataSession, name: &str, path: Option<&str>| {
        host(s).find_file(name, path).unwrap().unwrap_or_default()
    };
    assert_eq!(ff(&mut s, "zzff.txt", None), "./zzff.txt");
    assert_eq!(ff(&mut s, "nosuch.txt", None), "");
    assert_eq!(ff(&mut s, "zzsub.txt", None), "");
    assert_eq!(ff(&mut s, "zzsub.txt", Some("sub1")), "sub1/zzsub.txt");
    assert_eq!(ff(&mut s, "zzsub.txt", Some("sub1/")), "sub1/zzsub.txt");
    assert_eq!(ff(&mut s, "zzlet.txt", Some("sub1")), "sub1/z/zzlet.txt");
    assert_eq!(ff(&mut s, "1num.txt", Some("sub1")), "sub1/_/1num.txt");
    assert_eq!(
        ff(&mut s, "zzsub.txt", Some("nosuch;sub1")),
        "sub1/zzsub.txt"
    );
    assert_eq!(ff(&mut s, "zzsub.txt", Some("\"sub1\"")), "sub1/zzsub.txt");
    assert_eq!(ff(&mut s, "zzff.txt", Some(".")), "./zzff.txt");
    assert_eq!(ff(&mut s, "zzff.txt", Some("")), "");
    assert_eq!(ff(&mut s, "zzff.txt", Some(";")), "");
    assert_eq!(ff(&mut s, "zzsub.txt", Some(" sub1")), "");
    assert_eq!(ff(&mut s, "sub1/zzsub.txt", None), "./sub1/zzsub.txt");
    assert_eq!(ff(&mut s, "./zzff.txt", None), "././zzff.txt");
    let absolute = wd.join("zzff.txt").display().to_string();
    assert_eq!(ff(&mut s, &absolute, None), "");
    assert_eq!(ff(&mut s, "dd", None), "");
    assert_eq!(ff(&mut s, "ZZFF.txt", None), "");
    assert_eq!(ff(&mut s, "", None), "");
    let abs_dir = wd.join("sub1").display().to_string();
    assert_eq!(
        ff(&mut s, "zzsub.txt", Some(&abs_dir)),
        format!("{abs_dir}/zzsub.txt")
    );

    // Through Mata, and after `adopath +`.
    assert_eq!(mata_text(&mut s, "findfile(\"zzff.txt\")"), "./zzff.txt");
    run(&mut s, "adopath + sub1\n");
    assert_eq!(
        mata_text(&mut s, "findfile(\"zzlet.txt\")"),
        "sub1/z/zzlet.txt"
    );

    // `PLUS` (as a codeword in a path, and on the default ado-path).
    let home = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(home.path()).unwrap();
    write(&home.join("ado/plus/z/zzplus.ado"), "*");
    s.set_ado_sysdirs(rustata_kernel::session::AdoSysdirs::from_home(Some(&home)));
    let plus = format!("{}/ado/plus/z/zzplus.ado", home.display());
    assert_eq!(ff(&mut s, "zzplus.ado", Some("PLUS")), plus);
    assert_eq!(ff(&mut s, "zzplus.ado", None), plus);
    assert_eq!(ff(&mut s, "zzplus.ado", Some("BASE;SITE")), "");
}

/// `findfile()` and the Mata file services stay inside a confined session's workspace root (a
/// symlink escaping it is never found or opened) and never reach into a StataCorp installation
/// directory (a folder holding a Stata executable), whatever path names it.
#[cfg(unix)]
#[test]
fn findfile_and_file_services_respect_confinement_and_the_clean_room_guard() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    let out = std::fs::canonicalize(outside.path()).unwrap();
    write(&out.join("secret.txt"), "s");
    write(&wd.join("inside.txt"), "i");
    std::os::unix::fs::symlink(out.join("secret.txt"), wd.join("link.txt")).unwrap();
    // A fake installation: a folder holding a Stata executable marker.
    write(&wd.join("stata19/stata-se"), "");
    write(&wd.join("stata19/zzinst.txt"), "x");
    write(&wd.join("stata19/ado/base/z/zzbase.ado"), "x");

    let mut s = session_in(&wd);
    // Unconfined: the symlink is an ordinary file; the installation never is.
    assert_eq!(
        host(&mut s).find_file("link.txt", None).unwrap().as_deref(),
        Some("./link.txt")
    );
    assert_eq!(
        host(&mut s)
            .find_file("zzinst.txt", Some("stata19"))
            .unwrap(),
        None
    );
    assert_eq!(
        host(&mut s)
            .find_file("zzbase.ado", Some("stata19/ado/base"))
            .unwrap(),
        None
    );
    assert_rc(host(&mut s).resolve_path("stata19/zzinst.txt"), 603);
    assert_eq!(
        rc_of(&mut s, "mata: fh = fopen(\"stata19/zzinst.txt\", \"r\")"),
        603
    );
    assert_eq!(mata_real(&mut s, "fileexists(\"stata19/zzinst.txt\")"), 0.0);

    // Confined: nothing outside the root, not even through a symlink inside it.
    s.set_workspace_policy(rustata_kernel::WorkspaceRootPolicy::confined(&wd).unwrap());
    let h = host(&mut s);
    assert_eq!(
        h.find_file("inside.txt", None).unwrap().as_deref(),
        Some("./inside.txt")
    );
    assert_eq!(h.find_file("link.txt", None).unwrap(), None);
    let out_dir = out.display().to_string();
    assert_eq!(h.find_file("secret.txt", Some(&out_dir)).unwrap(), None);
    assert!(h.resolve_path("link.txt").is_err());
    assert_eq!(
        rc_of(&mut s, "mata: fh = fopen(\"link.txt\", \"r\")"),
        rustata_kernel::WORKSPACE_DENIED_RC
    );
}

/// `pathjoin()` and `dir()` (black-box Stata 19.5; `dir()` lists in directory order, so the
/// results are compared sorted).
#[test]
fn pathjoin_and_dir_follow_stata() {
    let root = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    write(&wd.join("sub1/a.txt"), "a");
    write(&wd.join("sub1/b.csv"), "b");
    write(&wd.join("sub1/.hidden"), "h");
    std::fs::create_dir_all(wd.join("sub1/inner")).unwrap();
    let mut s = session_in(&wd);
    for (expr, want) in [
        ("pathjoin(\"a\", \"b\")", "a/b"),
        ("pathjoin(\"a/\", \"b\")", "a/b"),
        ("pathjoin(\"\", \"b\")", "b"),
        ("pathjoin(\"a\", \"\")", "a"),
        ("pathjoin(\"a\", \"/b\")", "a/b"),
        ("pathjoin(\"a\", \"/\")", "a/"),
        ("pathjoin(\"a\", \"//b\")", "a//b"),
        ("pathjoin(\"a//\", \"b\")", "a//b"),
        ("pathjoin(\"a\", char(92) + \"b\")", "a/b"),
        ("pathjoin(\"/x\", \"y/z.txt\")", "/x/y/z.txt"),
    ] {
        assert_eq!(mata_text(&mut s, expr), want, "{expr}");
    }
    assert_eq!(rc_of(&mut s, "mata: pathjoin((\"a\", \"b\"), \"c\")"), 3204);
    let listing = |s: &mut StataSession, expr: &str| {
        mata_text(s, &format!("invtokens(sort({expr}, 1)', \"|\")"))
    };
    assert_eq!(
        listing(&mut s, "dir(\"sub1\", \"files\", \"*\")"),
        ".hidden|a.txt|b.csv"
    );
    assert_eq!(
        listing(&mut s, "dir(\"sub1\", \"files\", \"\")"),
        ".hidden|a.txt|b.csv"
    );
    assert_eq!(
        listing(&mut s, "dir(\"sub1\", \"files\", \"?.txt\")"),
        "a.txt"
    );
    assert_eq!(listing(&mut s, "dir(\"sub1\", \"dirs\", \"*\")"), "inner");
    assert_eq!(
        listing(&mut s, "dir(\"sub1\", \"files\", \"*.txt\", 1)"),
        "sub1/a.txt"
    );
    assert_eq!(listing(&mut s, "dir(\"\", \"dirs\", \"*\")"), "sub1");
    assert_eq!(listing(&mut s, "dir(\"\", \"dirs\", \"*\", .)"), "./sub1");
    for empty in [
        "dir(\"sub1\", \"Files\", \"*\")",
        "dir(\"nosuchdir\", \"files\", \"*\")",
        "dir(\"sub1\", \"other\", \"*\")",
    ] {
        assert_eq!(mata_real(&mut s, &format!("rows({empty})")), 0.0, "{empty}");
        assert_eq!(mata_real(&mut s, &format!("cols({empty})")), 1.0, "{empty}");
    }
    assert_eq!(rc_of(&mut s, "mata: dir(1, \"files\", \"*\")"), 3254);
}

/// `st_dropvar()` / `st_keepvar()` / `st_dropobsin()` / `st_varrename()` change the dataset
/// natively with Stata's return codes (exact names only, unknown names `r(3300)` before
/// anything changes; renames `r(3500)` / `r(3300)`), and views follow Stata 19.5's index-based
/// bounds contract (`r(3213)` / `r(3214)` when a referenced index no longer exists).
#[test]
fn dataset_mutations_use_stata_return_codes_and_view_bounds() {
    let mut s = session(BASE);
    let h = host(&mut s);
    let view = h.st_view(&ObsSpec::All, &names("n x"), None).unwrap();
    let tail_view = h.st_view(&ObsSpec::All, &names("flag"), None).unwrap();
    assert_rc(h.st_dropvar(&["nosuch".into()]), 3300);
    assert_rc(h.st_dropvar(&["y".into(), "nosuch".into()]), 3300);
    assert_rc(h.st_dropvar(&["fla".into()]), 3300);
    assert_eq!(h.st_nvar(), 5, "a failed drop changes nothing");
    assert_eq!(read_real(h, &view).rows(), 5, "nothing changed yet");
    h.st_dropvar(&["y".into(), "y".into()]).unwrap();
    assert_eq!(h.st_nvar(), 4);
    assert!(h.view_read(&view, None, None).is_ok());
    assert_rc(h.view_read(&tail_view, None, None), 3213);

    let view = h.st_view(&ObsSpec::All, &names("n"), None).unwrap();
    h.st_dropobs(&[2, 4]).unwrap();
    assert_rc(h.view_read(&view, None, None), 3214);
    assert_eq!(
        finite(&h.st_data(&ObsSpec::All, &names("n"), None).unwrap()),
        [Some(1.0), Some(3.0), Some(5.0)]
    );
    assert_rc(h.st_dropobs(&[9]), 3300);

    assert_rc(h.st_varrename("nosuch", "q"), 3500);
    assert_rc(h.st_varrename("n", "1bad"), 3500);
    assert_rc(h.st_varrename("n", &"a".repeat(33)), 3500);
    assert_rc(h.st_varrename("n", "x"), 3300);
    assert_rc(h.st_varrename("n", "n"), 3300);
    let view = h.st_view(&ObsSpec::All, &names("n"), None).unwrap();
    h.st_varrename("n", "id").unwrap();
    assert!(h.view_read(&view, None, None).is_ok());
    assert_eq!(h.st_varindex("id", false).unwrap(), Some(1));

    assert_rc(h.st_keepvar(&["id".into(), "nosuch".into()]), 3300);
    let before = h.structural_revision();
    h.st_keepvar(&["s".into(), "id".into()]).unwrap();
    assert!(h.structural_revision() > before);
    assert_eq!(h.st_varname(1).unwrap(), "id");
    assert_eq!(h.st_varname(2).unwrap(), "s");
    assert_eq!(h.st_nvar(), 2);
    h.st_keepvar(&[]).unwrap();
    assert_eq!((h.st_nobs(), h.st_nvar()), (0, 0));

    // Through Mata: `st_dropvar()` by number, `st_keepobsif()`.
    let mut s = session(BASE);
    run(
        &mut s,
        "mata: st_dropvar((2, 3))\nmata: st_keepobsif(st_data(., \"flag\"))\n",
    );
    let h = host(&mut s);
    assert_eq!(h.st_nvar(), 3);
    assert_eq!(h.st_varname(2).unwrap(), "s");
    assert_eq!(h.st_nobs(), 3);
}

/// `st_updata()` is `c(changed)`: Stata commands and Mata's structural changes set it,
/// `save` and `st_updata(0)` clear it, and Mata's value stores (`st_store()`, `st_sstore()`,
/// view writes) and `st_addobs()` keep it (black-box Stata 19.5).
#[test]
fn st_updata_tracks_changes_and_mata_value_stores_keep_it() {
    let root = tempfile::tempdir().unwrap();
    let mut s = session_in(root.path());
    run(&mut s, "set obs 3\ngen double x = _n\ngen str3 t = \"a\"\n");
    assert!(host(&mut s).st_updata().unwrap());
    assert_eq!(mata_real(&mut s, "st_updata()"), 1.0);
    assert_eq!(mata_real(&mut s, "c(\"changed\")"), 1.0);
    run(&mut s, "mata: st_updata(0)\n");
    assert_eq!(mata_real(&mut s, "st_updata()"), 0.0);
    run(
        &mut s,
        "mata: st_store(1, \"x\", 9)\nmata: st_sstore(1, \"t\", \"z\")\n\
         mata: V = .\nmata: st_view(V, ., \"x\")\nmata: V[2] = 8\nmata: st_addobs(2)\n",
    );
    assert_eq!(mata_real(&mut s, "st_updata()"), 0.0);
    assert_eq!(mata_real(&mut s, "st_data(1, \"x\") + st_nobs()"), 14.0);
    run(&mut s, "mata: st_updata(1)\n");
    assert_eq!(mata_real(&mut s, "st_updata()"), 1.0);
    assert_eq!(rc_of(&mut s, "use nosuch_aie113.dta"), 4);
    run(&mut s, "save upd_aie113.dta, replace\n");
    assert_eq!(mata_real(&mut s, "st_updata()"), 0.0);
    run(&mut s, "mata: st_dropvar(\"t\")\n");
    assert_eq!(mata_real(&mut s, "c(\"changed\")"), 1.0);
}

/// Timers 1-100 are shared by Mata and the `timer` command: a period counts when it starts,
/// `on` of a running timer and `off` of a stopped one change nothing, `timer list` posts
/// `r(t#)` / `r(nt#)`, and `clear` resets to `(0, 0)`.
#[test]
fn timers_are_shared_between_mata_and_the_timer_command() {
    let mut s = session("");
    run(
        &mut s,
        "mata: timer_clear()\nmata: timer_on(3)\nmata: timer_on(3)\nmata: timer_off(3)\n\
         timer on 3\ntimer off 3\nmata: timer_off(7)\n",
    );
    assert_eq!(mata_real(&mut s, "timer_value(3)[2]"), 2.0);
    assert!(mata_real(&mut s, "timer_value(3)[1]") >= 0.0);
    assert_eq!(
        mata_text(&mut s, "invtokens(strofreal(timer_value(7)))"),
        "0 0"
    );
    assert_eq!(mata_real(&mut s, "timer_value(7)[2]"), 0.0);
    run(&mut s, "timer on 5\ntimer list 3\n");
    assert_eq!(
        s.r_returns().get_scalar("nt3").map(|v| v.to_stata_string()),
        Some("2".to_string())
    );
    assert!(s.r_returns().get_scalar("t3").is_some());
    run(&mut s, "timer list\n");
    let listed: Vec<&str> = ["nt3", "nt5", "nt7"]
        .into_iter()
        .filter(|k| s.r_returns().get_scalar(k).is_some())
        .collect();
    assert_eq!(listed, ["nt3", "nt5"]);
    assert_eq!(mata_real(&mut s, "timer_value(5)[2]"), 1.0);
    run(&mut s, "timer clear 3\n");
    assert_eq!(mata_real(&mut s, "timer_value(3)[2]"), 0.0);
    assert_eq!(mata_real(&mut s, "timer_value(5)[2]"), 1.0);
    run(&mut s, "timer clear\n");
    assert_eq!(mata_real(&mut s, "timer_value(5)[2]"), 0.0);
    for bad in [
        "timer on 0",
        "timer on 101",
        "timer off",
        "timer bogus",
        "timer on 1 2",
    ] {
        assert_eq!(rc_of(&mut s, bad), 198, "{bad}");
    }
}

const LIBRARY_SETUP: &str = "mata:\n\
real scalar aie113f(real scalar x) return(2 * x)\n\
real scalar aie113g(real scalar x) return(3 * x)\n\
real scalar aie113h1(real scalar x) return(x + 1)\n\
real scalar aie113h2(real scalar x) return(x + 2)\n\
struct aie113_s {\n\
    real scalar a, b\n\
}\n\
real scalar aie113_ssum(real scalar a, real scalar b)\n\
{\n\
    struct aie113_s scalar s\n\
    s.a = a\n\
    s.b = b\n\
    return(s.a + s.b)\n\
}\n\
class aie113_C {\n\
    real scalar v\n\
    real scalar get()\n\
}\n\
real scalar aie113_C::get() return(v + 100)\n\
real scalar aie113_cuse()\n\
{\n\
    class aie113_C scalar c\n\
    c.v = 5\n\
    return(c.get())\n\
}\n\
end\n";

/// `mata mosave` / `mata mlib create|add|index` write Rustata's source-backed `.mo` / `.mlib`
/// files, which survive `mata clear` and serve fresh sessions: a `.mo` on the ado-path loads
/// with no index; a library is searched once indexed (a fresh session indexes on its first Mata
/// statement), including the structs and classes its functions use and a class constructed
/// at the interactive level. Return codes follow Stata 19.5.
#[test]
fn mosave_and_mlib_persist_across_mata_clear_and_fresh_sessions() {
    let root = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    std::fs::create_dir_all(wd.join("subm")).unwrap();
    let mut s = session_in(&wd);
    run(&mut s, LIBRARY_SETUP);

    for (line, rc) in [
        ("mata: mata mosave aie113f()", 0),
        ("mata: mata mosave aie113f()", 602),
        ("mata: mata mosave aie113f(), replace", 0),
        ("mata: mata mosave nosuch_aie113()", 111),
        ("mata: mata mosave aie113g(), dir(subm)", 0),
        ("mata: mata mosave aie113g(), dir(nosuchdir)", 603),
        ("mata: mata mosave 1abc()", 198),
        ("mata: mata mosave", 198),
        ("mata: mata mlib create laie113", 0),
        ("mata: mata mlib create laie113", 602),
        ("mata: mata mlib create laie113, replace", 0),
        ("mata: mata mlib create aie113bad", 198),
        ("mata: mata mlib create Laie113U", 198),
        ("mata: mata mlib create laie113.mlib", 198),
        ("mata: mata mlib create laie113d laie113e", 101),
        ("mata: mata mlib create", 198),
        ("mata: mata mlib create lsub, dir(subm) size(10)", 0),
        ("mata: mata mlib add laie113 aie113g()", 0),
        ("mata: mata mlib add laie113 aie113g()", 110),
        ("mata: mata mlib add laie113 nosuch_aie113()", 111),
        ("mata: mata mlib add lnosuch_aie113 aie113g()", 601),
        ("mata: mata mlib add laie113 aie113h*()", 0),
        ("mata: mata mlib add laie113 aie113zz*()", 0),
        (
            "mata: mata mlib add laie113 aie113_ssum() aie113_ssum()",
            602,
        ),
        ("mata: mata mlib add laie113 aie113_ssum() aie113_s()", 0),
        (
            "mata: mata mlib add laie113 aie113_cuse() aie113_C(), complete",
            0,
        ),
        ("mata: mata mlib add laie113 aie113g", 198),
        ("mata: mata mlib add lsub aie113f(), dir(subm)", 0),
        ("mata: mata mlib query", 0),
        ("mata: mata mlib q", 0),
        ("mata: mata mlib cr lx", 198),
        ("mata: mata mlib index lx", 198),
        ("mata: mata mlib bogus", 198),
        ("mata: mata mlib", 198),
        // At the Stata level `mata mlib ...` is not a Mata statement.
        ("mata mlib index", 3000),
    ] {
        assert_eq!(rc_of(&mut s, line), rc, "{line}");
    }
    let text = std::fs::read_to_string(wd.join("laie113.mlib")).unwrap();
    assert!(
        text.starts_with("RUSTATA-MATA-SOURCE-LIBRARY v1\n"),
        "{text}"
    );
    assert!(text.contains("\"aie113h2\""), "{text}");
    assert!(
        std::fs::read_to_string(wd.join("aie113f.mo"))
            .unwrap()
            .starts_with("RUSTATA-MATA-SOURCE-LIBRARY v1\n")
    );

    // Before `mata mlib index` the new library is not searched; `.mo` files need no index.
    run(&mut s, "mata: mata clear\n");
    assert_eq!(rc_of(&mut s, "mata: aie113g(1)"), 3499);
    assert_eq!(mata_real(&mut s, "aie113f(4)"), 8.0);
    run(&mut s, "mata: mata mlib index\n");
    assert_eq!(mata_real(&mut s, "aie113g(4)"), 12.0);
    assert_eq!(mata_real(&mut s, "aie113h2(4)"), 6.0);
    assert_eq!(mata_real(&mut s, "aie113_ssum(3, 4)"), 7.0);
    assert_eq!(mata_real(&mut s, "aie113_cuse()"), 105.0);
    // An autoloaded function is in memory: it can be saved again.
    assert_eq!(rc_of(&mut s, "mata: mata mosave aie113g(), replace"), 0);
    // A directory added to the ado-path is searched after re-indexing.
    run(&mut s, "adopath + subm\nmata: mata mlib index\n");
    assert_eq!(rc_of(&mut s, "mata: mata drop aie113f()"), 0);
    std::fs::remove_file(wd.join("aie113f.mo")).unwrap();
    assert_eq!(mata_real(&mut s, "aie113f(5)"), 10.0, "from subm/lsub.mlib");

    // `clear all` forgets definitions; the libraries stay on disk.
    run(&mut s, "clear all\n");
    assert_eq!(rc_of(&mut s, "mata: mata mosave aie113h1()"), 111);
    assert_eq!(mata_real(&mut s, "aie113h1(1)"), 2.0);

    // A fresh session indexes the libraries on its ado-path when it first runs Mata.
    let mut fresh = session_in(&wd);
    assert_eq!(mata_real(&mut fresh, "aie113h1(10)"), 11.0);
    assert_eq!(mata_real(&mut fresh, "aie113_ssum(1, 2)"), 3.0);
    run(&mut fresh, "mata: c2 = aie113_C()\nmata: c2.v = 1\n");
    assert_eq!(mata_real(&mut fresh, "c2.get()"), 101.0);
    // As in Stata, struct declarations belong in function bodies.
    assert_eq!(rc_of(&mut fresh, "mata: struct aie113_s scalar zz"), 3000);
    assert_eq!(
        rc_of(&mut fresh, "mata: aie113f(1)"),
        3499,
        "subm is not on this ado-path"
    );
}

/// Opaque compiled libraries are never indexed, extended, or executed: a function a compiled
/// `.mo` provides is `r(199)` with its own diagnostic, `mata mlib add` to a compiled `.mlib` is
/// `r(199)`, and `mata mlib index` skips compiled (and malformed) libraries.
#[test]
fn opaque_compiled_libraries_are_refused_with_rc_199() {
    let root = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    std::fs::write(wd.join("aie113_bin_fn.mo"), b"\0\x01compiled aie113_bin_fn").unwrap();
    std::fs::write(wd.join("lbin.mlib"), b"\0\x01compiled aie113_bin_g").unwrap();
    std::fs::write(
        wd.join("lbad.mlib"),
        b"RUSTATA-MATA-SOURCE-LIBRARY v1\n{not json",
    )
    .unwrap();
    let mut s = session_in(&wd);
    let err = s.run_script("mata: aie113_bin_fn()\n").unwrap_err();
    assert_eq!(err.rc(), 199, "{err}");
    assert!(err.to_string().contains("aie113_bin_fn.mo"), "{err}");
    assert!(err.to_string().contains("compiled Mata library"), "{err}");
    assert_eq!(rc_of(&mut s, "mata: mata mlib index"), 0);
    assert_eq!(rc_of(&mut s, "mata: aie113_bin_g()"), 3499);
    run(&mut s, "mata: real scalar aie113_new() return(1)\n");
    let err = s
        .run_script("mata: mata mlib add lbin aie113_new()\n")
        .unwrap_err();
    assert_eq!(err.rc(), 199, "{err}");
    assert!(err.to_string().contains("lbin.mlib"), "{err}");
    assert_eq!(rc_of(&mut s, "mata: mata mlib add lbad aie113_new()"), 603);
    // `, replace` never overwrites a compiled library with a source-backed one.
    assert_eq!(rc_of(&mut s, "mata: mata mlib create lbin, replace"), 199);
    run(&mut s, "mata: real scalar aie113_bin_fn() return(2)\n");
    assert_eq!(
        rc_of(&mut s, "mata: mata mosave aie113_bin_fn(), replace"),
        199
    );
    assert_eq!(
        std::fs::read(wd.join("lbin.mlib")).unwrap(),
        b"\0\x01compiled aie113_bin_g",
        "never rewritten"
    );
    assert_eq!(
        std::fs::read(wd.join("aie113_bin_fn.mo")).unwrap(),
        b"\0\x01compiled aie113_bin_fn",
        "never rewritten"
    );
    // A source-backed library is still replaceable.
    assert_eq!(rc_of(&mut s, "mata: mata mlib create lsrc"), 0);
    assert_eq!(rc_of(&mut s, "mata: mata mlib create lsrc, replace"), 0);
    // A source-backed `.mo` is never mistaken for a compiled one.
    run(
        &mut s,
        "mata: mata mosave aie113_new()\nmata: mata drop aie113_new()\n",
    );
    assert_eq!(mata_real(&mut s, "aie113_new()"), 1.0);
}

/// Under a restricted execution policy (the differential harness), only libraries this session
/// wrote, or admitted sources pinned by SHA-256, load.
#[test]
fn restricted_policy_loads_only_session_written_or_admitted_libraries() {
    use rustata_kernel::session::RestrictedExecutionPolicy;
    let root = tempfile::tempdir().unwrap();
    let wd = std::fs::canonicalize(root.path()).unwrap();
    let restricted = |admitted: std::collections::BTreeMap<String, String>| {
        let mut s = session_in(&wd);
        s.set_execution_policy(Some(RestrictedExecutionPolicy::new(wd.clone(), admitted)));
        s
    };
    let mut s = restricted(Default::default());
    run(
        &mut s,
        "mata: real scalar aie113r(real scalar x) return(x * 4)\n\
         mata: mata mlib create lrestr\n\
         mata: mata mlib add lrestr aie113r()\n\
         mata: mata mlib index\n\
         mata: mata clear\n",
    );
    assert_eq!(mata_real(&mut s, "aie113r(2)"), 8.0);

    let mut other = restricted(Default::default());
    assert_eq!(rc_of(&mut other, "mata: aie113r(2)"), 3499, "not admitted");

    let bytes = std::fs::read(wd.join("lrestr.mlib")).unwrap();
    let sha = rustata_kernel::ado_loader::source_sha256_hex(&bytes);
    let mut admitted = restricted([("lrestr.mlib".to_string(), sha)].into());
    assert_eq!(mata_real(&mut admitted, "aie113r(3)"), 12.0);
}

/// Native `_st_data`/`_st_sdata`/`_st_store`/`_st_sstore` intrinsics cover every
/// storage type, all 27 missing tags, untruncated boundary checks before truncation, revision and
/// `c(changed)` semantics, view visibility, and `mata clear` persistence, StataNow/SE 19.5 argument
/// validation precedence (`r(3103)` > `r(3204)` > `r(3253)`/`r(3254)`).
#[test]
fn underscore_data_and_store_intrinsics_cover_all_types_boundaries_and_errors() {
    use rustata_mata::MataEngineMode;

    // 1. Direct `StataSession` `MataHost` method coverage across all 7 storage types.
    let mut s = session(
        "clear\n\
         set obs 5\n\
         gen byte b = _n\n\
         gen int i = _n * 10\n\
         gen long l = _n * 100\n\
         gen float f = _n + 0.5\n\
         gen double d = _n * 1.25\n\
         gen str3 s3 = \"abc\"\n\
         gen strL sl = \"init\"\n\
         sort b\n",
    );
    s.dataset_mut().mark_clean();

    // Untruncated float boundary checks BEFORE truncation (`_N = 5`, `K = 7`).
    assert_eq!(host(&mut s)._st_data(r(1.0), r(1.0)).unwrap(), r(1.0));
    assert_eq!(host(&mut s)._st_data(r(1.9999), r(1.9999)).unwrap(), r(1.0));
    assert_eq!(host(&mut s)._st_data(r(5.0), r(5.0)).unwrap(), r(6.25));
    for (obs, var) in [
        (r(0.0), r(1.0)),
        (r(-0.0), r(1.0)),
        (r(0.9999), r(1.0)),
        (r(-1.0), r(1.0)),
        (r(5.0001), r(1.0)),
        (r(5.1), r(1.0)),
        (r(5.9), r(1.0)),
        (r(1.0), r(7.1)),
        (r(1e20), r(1.0)),
        (MataReal::MISSING, r(1.0)),
        (m(MissingTag::A), r(1.0)),
        (r(1.0), m(MissingTag::Z)),
    ] {
        assert_eq!(
            host(&mut s)._st_data(obs, var).unwrap(),
            MataReal::MISSING,
            "expected missing for _st_data({obs:?}, {var:?})"
        );
        assert_eq!(
            host(&mut s)._st_sdata(obs, var).unwrap(),
            MataString::new(),
            "expected empty string for _st_sdata({obs:?}, {var:?})"
        );
    }

    // Mismatched variable kind returns `.` / `""` and silently no-ops without bumping revisions.
    assert_eq!(
        host(&mut s)._st_data(r(1.0), r(6.0)).unwrap(),
        MataReal::MISSING
    );
    assert_eq!(
        host(&mut s)._st_sdata(r(1.0), r(1.0)).unwrap(),
        MataString::new()
    );
    let (rev0, srev0) = revisions(&mut s);
    host(&mut s)._st_store(r(1.0), r(6.0), r(99.0)).unwrap();
    host(&mut s)._st_store(r(5.1), r(1.0), r(99.0)).unwrap();
    host(&mut s)
        ._st_sstore(r(1.0), r(1.0), &MataString::from("nope"))
        .unwrap();
    host(&mut s)
        ._st_sstore(r(1.0), r(7.5), &MataString::from("nope"))
        .unwrap();
    assert_eq!(revisions(&mut s), (rev0, srev0));
    assert_eq!(s.dataset().sort_keys(), &["b".to_string()]);
    assert!(!s.dataset().is_dirty());

    // Live view sees `_st_store` writes immediately without structural invalidation; `c(changed)`
    // stays clean; sort key `b` clears when written.
    let view = host(&mut s)
        .st_view(&ObsSpec::All, &names("b i l f d"), None)
        .unwrap();
    host(&mut s)._st_store(r(1.9), r(1.9), r(100.9)).unwrap();
    host(&mut s)._st_store(r(2.0), r(1.0), r(101.0)).unwrap(); // byte overflow -> `.`
    host(&mut s)
        ._st_store(r(3.0), r(1.0), m(MissingTag::C))
        .unwrap();
    host(&mut s)._st_store(r(1.0), r(2.0), r(32740.9)).unwrap();
    host(&mut s)._st_store(r(2.0), r(2.0), r(32741.0)).unwrap(); // int overflow -> `.`
    host(&mut s)
        ._st_store(r(3.0), r(2.0), m(MissingTag::Z))
        .unwrap();
    host(&mut s)
        ._st_store(r(1.0), r(3.0), r(2_147_483_620.9))
        .unwrap();
    host(&mut s)
        ._st_store(r(2.0), r(3.0), r(2_147_483_621.0))
        .unwrap(); // long overflow -> `.`
    host(&mut s)._st_store(r(1.0), r(4.0), r(1.5)).unwrap();
    host(&mut s)
        ._st_store(r(2.0), r(4.0), m(MissingTag::A))
        .unwrap();
    host(&mut s)._st_store(r(1.0), r(5.0), r(-0.0)).unwrap();
    host(&mut s)
        ._st_store(r(2.0), r(5.0), m(MissingTag::M))
        .unwrap();
    assert!(s.dataset_revision() > rev0);
    assert_eq!(s.structural_revision(), srev0);
    assert!(!s.dataset().is_dirty());
    // Black-box Stata 19.5: `: sortedby` stays as it was.
    assert_eq!(s.dataset().sort_keys(), ["b"]);

    let vmat = read_real(host(&mut s), &view);
    assert_eq!(vmat.get(0, 0).copied(), Some(r(100.0)));
    assert_eq!(vmat.get(1, 0).copied(), Some(MataReal::MISSING));
    assert_eq!(vmat.get(2, 0).copied(), Some(m(MissingTag::C)));
    assert_eq!(vmat.get(0, 1).copied(), Some(r(32740.0)));
    assert_eq!(vmat.get(1, 1).copied(), Some(MataReal::MISSING));
    assert_eq!(vmat.get(2, 1).copied(), Some(m(MissingTag::Z)));
    assert_eq!(vmat.get(0, 2).copied(), Some(r(2_147_483_620.0)));
    assert_eq!(vmat.get(1, 2).copied(), Some(MataReal::MISSING));
    assert_eq!(vmat.get(0, 3).copied(), Some(r(1.5)));
    assert_eq!(vmat.get(1, 3).copied(), Some(m(MissingTag::A)));
    assert_eq!(
        vmat.get(0, 4).unwrap().value().unwrap().to_bits(),
        0.0f64.to_bits()
    );
    assert_eq!(vmat.get(1, 4).copied(), Some(m(MissingTag::M)));

    // All 27 missing tags round-trip bit-for-bit via `_st_store` / `_st_data`.
    for tag in MissingTag::ALL {
        let mv = MataReal::missing(tag);
        host(&mut s)._st_store(r(5.0), r(5.0), mv).unwrap();
        assert_eq!(host(&mut s)._st_data(r(5.0), r(5.0)).unwrap(), mv);
    }

    // String stores: `str#` byte cut + `strL` text and binary (with embedded NUL).
    let bin = MataString::from(vec![b'a', 0, b'b', 0xff]);
    host(&mut s)
        ._st_sstore(r(1.0), r(6.0), &MataString::from("abcdef"))
        .unwrap();
    host(&mut s)._st_sstore(r(1.0), r(7.0), &bin).unwrap();
    assert_eq!(
        host(&mut s)._st_sdata(r(1.0), r(6.0)).unwrap(),
        MataString::from("abc")
    );
    assert_eq!(host(&mut s)._st_sdata(r(1.0), r(7.0)).unwrap(), bin);
    assert!(!s.dataset().is_dirty());

    // Empty datasets (`N = 0, K = 1` and `N = 0, K = 0`).
    let mut empty = session("clear\nset obs 0\ngen double x = .\n");
    assert_eq!(
        host(&mut empty)._st_data(r(1.0), r(1.0)).unwrap(),
        MataReal::MISSING
    );
    assert_eq!(
        host(&mut empty)._st_sdata(r(1.0), r(1.0)).unwrap(),
        MataString::new()
    );
    host(&mut empty)._st_store(r(1.0), r(1.0), r(5.0)).unwrap();
    let mut bare = session("clear\n");
    assert_eq!(
        host(&mut bare)._st_data(r(1.0), r(1.0)).unwrap(),
        MataReal::MISSING
    );

    // 2. End-to-end Mata AST & Bytecode validation precedence, `mata clear`, and function pointer.
    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = session(
            "clear\n\
             set obs 2\n\
             gen double x = _n * 10\n\
             gen str4 s = \"hi\"\n",
        );
        s.mata_vm_mut().set_engine_mode(engine);

        // Native builtins survive `mata clear` and work via function pointers.
        run(&mut s, "mata: mata clear\n");
        assert_eq!(mata_real(&mut s, "_st_data(2, 1)"), 20.0);
        assert_eq!(
            mata_real(&mut s, "(*(&_st_data()))(1, 1)"),
            10.0,
            "{engine:?}"
        );

        // 1x1 matrix expressions and scalar view reads succeed.
        run(
            &mut s,
            "mata:\n\
             A = (1)\n\
             B = (\"ok\")\n\
             st_view(V = ., 1, \"x\")\n\
             st_sview(SV = \"\", 1, \"s\")\n\
             _st_store(A, A, 1)\n\
             st_numscalar(\"d_v11\", _st_data(V[1, 1], 1))\n\
             _st_sstore(A, 2, B)\n\
             st_strscalar(\"s_ok\", _st_sdata(1, 2))\n\
             end\n",
        );
        assert_eq!(
            s.scalar("d_v11"),
            Some(&rustata_kernel::StataScalar::Float(1.0)),
            "{engine:?}"
        );
        assert_eq!(
            s.scalar("s_ok"),
            Some(&rustata_kernel::StataScalar::String("ok".into())),
            "{engine:?}"
        );

        // Exact precedence: View (`3103`) > Non-scalar (`3204`) > Element type (`3253`/`3254`).
        for (expr, expected_rc) in [
            ("_st_data(V, 1)", 3103),
            ("_st_data(1, V)", 3103),
            ("_st_data(V, (1, 2))", 3103),
            ("_st_data((1, 2), V)", 3103),
            ("_st_data(\"a\", V)", 3103),
            ("_st_data(SV, 1)", 3103),
            ("_st_store(1, 1, V)", 3103),
            ("_st_sstore(1, 2, SV)", 3103),
            ("_st_data(\"a\", (1, 2))", 3204),
            ("_st_data((1, 2), \"a\")", 3204),
            ("_st_data(J(0, 0, \"\"), 1)", 3204),
            ("_st_data((1+0i, 2+0i), 1)", 3204),
            ("_st_store(\"a\", 1, (1, 2))", 3204),
            ("_st_store(1, \"a\", (1, 2))", 3204),
            ("_st_sstore(\"a\", 2, (1, 2))", 3204),
            ("_st_sstore(1, 2, J(0, 0, .))", 3204),
            ("_st_sstore(1, 2, (\"a\", \"b\"))", 3204),
            ("_st_data(1, \"x\")", 3253),
            ("_st_data(1+0i, 1)", 3253),
            ("_st_store(1, 1, \"a\")", 3253),
            ("_st_sstore(1, \"a\", 5)", 3253),
            ("_st_sstore(\"a\", 2, 5)", 3253),
            ("_st_sstore(1, 2, 5)", 3254),
            ("_st_sstore(1, 2, 1+0i)", 3254),
            ("_st_data(1)", 3001),
            ("_st_data(1, 1, 1)", 3001),
            ("_st_store(1, 1)", 3001),
            ("_st_sstore(1, 2)", 3001),
        ] {
            assert_eq!(
                rc_of(&mut s, &format!("mata: {expr}")),
                expected_rc,
                "{engine:?}: {expr}"
            );
        }
    }
}

/// `V[i, .]` and `V[i, (3, 1)]` are the row of a copy, whatever the storage types, for computed
/// columns too, and today's data is what counts.
#[test]
fn a_row_of_a_view_is_the_row_of_its_copy() {
    use rustata_mata::MataEngineMode;

    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = session(BASE);
        s.mata_vm_mut().set_engine_mode(engine);
        run(
            &mut s,
            r#"
gen int i = 30000 + _n
gen long l = 7 * _n
replace l = .b in 1
gen float f = _n / 3
mata: st_view(A = ., ., "n x y flag i l f")
mata: st_view(B = ., ., "f x l", "flag")
mata: st_view(C = ., (2, 5), "x i n")
mata: st_view(D = ., (4 \ 1 \ 4), (1, 2, 1))
mata: st_view(E = ., ., "x s n")
mata: st_view(F = ., ., "n i.flag c.n#c.y")
mata: st_view(N = ., ., J(1, 0, .))
"#,
        );
        for change in ["", "replace x = n / 7\n", "sort y\n", "recast double l\n"] {
            run(&mut s, change);
            for view in ["A", "B", "C", "D", "E", "F"] {
                run(&mut s, &format!("mata: R = {view}[., .]\n"));
                for row in 1..=mata_real(&mut s, "rows(R)") as usize {
                    for cols in [".", "(3, 1)", "(2, 2, 3, 1)", "(1 .. 3)"] {
                        let same = format!("{view}[{row}, {cols}] == R[{row}, {cols}]");
                        assert_eq!(mata_real(&mut s, &same), 1.0, "{engine:?}: {same}");
                    }
                    let missing = format!("missing({view}[{row}, .]) == missing(R[{row}, .])");
                    assert_eq!(mata_real(&mut s, &missing), 1.0, "{engine:?}: {missing}");
                }
            }
        }
        assert_eq!(mata_real(&mut s, "cols(N[2, .])"), 0.0);
        for (expr, rc) in [("A[6, .]", 3301), ("B[1, (1, 4)]", 3301), ("A[0, .]", 3301)] {
            let line = format!("mata: {expr}");
            assert_eq!(rc_of(&mut s, &line), rc, "{engine:?}: {expr}");
        }
        run(&mut s, "drop in 5\n");
        assert_eq!(rc_of(&mut s, "mata: A[1, .]"), 3214, "{engine:?}");
        run(&mut s, "drop f\n");
        assert_eq!(rc_of(&mut s, "mata: B[1, .]"), 3212, "{engine:?}");
    }
}

/// `panelsubmatrix()` of a view reads only the rows of its panel. Those are the rows a copy of the
/// view has there, and a view or a panel that does not fit the data is an error as before.
#[test]
fn panelsubmatrix_of_a_view_is_the_panel_of_its_copy() {
    use rustata_mata::MataEngineMode;

    for engine in [MataEngineMode::Ast, MataEngineMode::Bytecode] {
        let mut s = session(BASE);
        s.mata_vm_mut().set_engine_mode(engine);
        run(
            &mut s,
            r#"
mata: info = (1, 1 \ 1, 2 \ 2, 3)
mata: st_view(A = ., ., "n x y")
mata: st_view(B = ., ., "n x y", "flag")
mata: st_view(C = ., (2, 5), "x n")
mata: st_view(D = ., (4 \ 1 \ 4), "y")
mata: st_sview(T = ., ., "s", "flag")
mata: st_view(N = ., ., J(1, 0, .), "flag")
"#,
        );
        for view in ["A", "B", "C", "D", "T", "N"] {
            for panel in 1..=3 {
                let of = |v: &str| format!("panelsubmatrix({v}, {panel}, info)");
                let same = format!("{} == {}", of(view), of(&format!("{view}[., .]")));
                assert_eq!(mata_real(&mut s, &same), 1.0, "{engine:?}: {same}");
                let cols = format!("cols({}) == cols({view})", of(view));
                assert_eq!(mata_real(&mut s, &cols), 1.0, "{engine:?}: {cols}");
            }
        }
        for (expr, rc) in [
            ("panelsubmatrix(B, 1, (3, 4))", 3301),
            ("panelsubmatrix(B, 1, (4, 9))", 3301),
            ("panelsubmatrix(B, 1, (2, 1))", 3300),
            ("panelsubmatrix(B, 4, info)", 3300),
        ] {
            assert_eq!(
                rc_of(&mut s, &format!("mata: {expr}")),
                rc,
                "{engine:?}: {expr}"
            );
        }
        run(&mut s, "replace n = -n\n");
        assert_eq!(mata_real(&mut s, "panelsubmatrix(B, 3, info)[1, 1]"), -3.0);
        run(&mut s, "drop in 5\n");
        for (view, rc) in [("A", 3214), ("B", 3214), ("D", 0)] {
            let line = format!("mata: panelsubmatrix({view}, 1, info)");
            assert_eq!(rc_of(&mut s, &line), rc, "{engine:?}: {line}");
        }
    }
}

#[cfg(target_os = "macos")]
#[path = "../../../tests/macos_heap_limit.rs"]
mod macos_heap_limit;
