//! Tier-1 regressions: Multi-core CPU parallelism (free Stata/MP).
//!
//! Covers:
//! - Single-owner processor state (`set processors`, clamping, validation, `c(processors*)`, `c(MP)`,
//!   Mata `c("processors")`, `creturn list`).
//! - Bit-for-bit deterministic parity between `threads=1` and `threads=4` for `sort`, `gsort`,
//!   `bysort`, `merge`, `collapse`, `egen`, `reghdfe`, `areg`, `ppmlhdfe`, and `ColumnSummary`.
//! - Tight numerical equivalence (`< 1e-11`) for `regress` (centered, `noconstant`, weighted,
//!   collinear, `vce(robust)`) across `threads=1` vs `threads=2` vs `threads=4`.
//! - Cooperative cancellation (`CancelToken`) rollback under `threads=4`.

use rustata_kernel::dataset::{
    ColumnData, PackedCol, PackedDouble, PackedLong, StataDataset, StataVariable,
};
use rustata_kernel::session::column_summary::summarize_dataset_with_threads;
use rustata_kernel::{StataMissing, StataNum, StataScalar, StataSession};

fn scalar_f64(session: &StataSession, name: &str) -> f64 {
    match session.scalars().get(name) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("expected numeric scalar `{name}`, got {other:?}"),
    }
}

fn mat_values(session: &StataSession, key: &str) -> Vec<f64> {
    let m = session
        .e_returns()
        .get_matrix(key)
        .unwrap_or_else(|| panic!("expected e({key}) matrix"));
    m.values
        .iter()
        .map(|cell| match cell {
            rustata_kernel::MatrixCell::Finite(v) => *v,
            rustata_kernel::MatrixCell::Missing(_) => f64::NAN,
        })
        .collect()
}

fn assert_vec_close(a: &[f64], b: &[f64], tol: f64, label: &str) {
    assert_eq!(a.len(), b.len(), "{label}: length mismatch");
    for (i, (&x, &y)) in a.iter().zip(b.iter()).enumerate() {
        if x.is_nan() && y.is_nan() {
            continue;
        }
        let diff = (x - y).abs();
        let scale = x.abs().max(y.abs()).max(1.0);
        assert!(
            diff <= tol * scale,
            "{label}[{i}]: {x} vs {y} (diff={diff:.3e}, tol={tol:.3e})"
        );
    }
}

fn extract_double_col(session: &StataSession, name: &str) -> Vec<StataNum> {
    let var = session
        .dataset()
        .variable(name)
        .unwrap_or_else(|| panic!("missing var {name}"));
    (0..session.dataset().n_obs())
        .map(|r| var.data().get_num(r).expect("numeric"))
        .collect()
}

#[test]
fn aie85_set_processors_and_creturn_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    let host_max = s.processors_max();
    assert!(host_max >= 1);

    s.eval(
        r#"
        scalar p_max = c(processors_max)
        scalar p_lic = c(processors_lic)
        scalar p_mach = c(processors_mach)
        scalar mp_flag = c(MP)
        set processors 1
        scalar p1 = c(processors)
        local p1_mac = c(processors)
        scalar p1_from_mac = real("`p1_mac'")
        set proc 999999, permanently
        scalar p_clamped = c(processors)
        mata: st_numscalar("p_mata", c("processors"))
        creturn list
    "#,
    )
    .unwrap();

    assert_eq!(scalar_f64(&s, "p_max") as usize, host_max);
    assert_eq!(scalar_f64(&s, "p_lic") as usize, host_max);
    assert_eq!(scalar_f64(&s, "p_mach") as usize, host_max);
    assert_eq!(
        scalar_f64(&s, "mp_flag"),
        if host_max > 1 { 1.0 } else { 0.0 }
    );
    assert_eq!(scalar_f64(&s, "p1"), 1.0);
    assert_eq!(scalar_f64(&s, "p1_from_mac"), 1.0);
    assert_eq!(scalar_f64(&s, "p_clamped") as usize, host_max);
    assert_eq!(scalar_f64(&s, "p_mata") as usize, host_max);
    assert!(s.output().contains("c(processors)"));

    // Validation: 0, negative, float, non-numeric, empty all reject with r(198).
    for bad in [
        "set processors 0",
        "set processors -2",
        "set processors 1.5",
        "set processors abc",
        "set processors",
    ] {
        let err = s
            .eval(bad)
            .expect_err(&format!("expected error for `{bad}`"));
        assert_eq!(err.rc(), 198, "expected r(198) for `{bad}`, got {err}");
    }
    // Failed set leaves previous valid setting untouched.
    assert_eq!(s.processors(), host_max);
}

#[test]
fn aie85_parallel_sort_gsort_bysort_bit_identical() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"
        clear
        set obs 45000
        gen long orig = _n
        gen long k1 = mod(_n * 7919 + 13, 1000)
        gen double k2 = mod(_n * 104729, 97) / 10.0
        gen str8 ks = "g" + string(mod(_n * 31, 500), "%04.0f")
        gen double val = sin(_n / 100.0)
        replace k1 = . if mod(_n, 1000) == 0

        * Single numeric key (exercises parallel sort_order_for_keys + parallel permute)
        sort k1, stable
        gen long ord1 = orig

        * Two numeric keys
        sort k1 k2, stable
        gen long ord2 = orig

        * String key
        sort ks, stable
        gen long ord3 = orig

        * General 3-key + descending gsort
        gsort -k1 +ks -k2
        gen long ord4 = orig

        * bysort + running sum
        bysort k1 (orig): gen double run_idx = _n
    "#;

    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(script).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(script).unwrap();

    for col in ["ord1", "ord2", "ord3", "ord4", "run_idx", "orig"] {
        assert_eq!(
            extract_double_col(&s1, col),
            extract_double_col(&s4, col),
            "column `{col}` must be bit-for-bit identical between threads=1 and threads=4"
        );
    }
}

#[test]
fn aie85_parallel_collapse_merge_egen_deterministic_parity() {
    let dir = tempfile::tempdir().unwrap();
    let using_path = dir.path().join("lookup.dta");
    let using_str = using_path.display().to_string();

    let script = format!(
        r#"
        clear
        set obs 50000
        gen long id = _n
        gen long g = mod(_n * 3571, 250)
        gen double x = mod(_n * 97, 1000) / 10.0 - 50.0
        gen double y = (mod(_n * 53, 500) - 250.0) / 17.0
        replace x = . if mod(_n, 997) == 0
        preserve
            collapse (mean) mx=x (sum) sx=x (sd) sdx=x (median) medx=x (min) minx=x (max) maxx=x (count) nx=x (percent) px=x (first) fx=y (last) lx=y, by(g)
            save "{using_str}", replace
        restore
        egen double eg_tot = total(x), by(g)
        egen double eg_mean = mean(x), by(g)
        egen double eg_min = min(x), by(g)
        egen double eg_max = max(x), by(g)
        egen double eg_sd = sd(x), by(g)
        egen double eg_med = median(x), by(g)
        egen long eg_cnt = count(x), by(g)
        merge m:1 g using "{using_str}", nogen
        sort id
    "#
    );

    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(&script).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(&script).unwrap();

    // Exact bit-for-bit columns (grouping, row-picking, min/max, counts, merge lookup).
    for exact_col in [
        "id", "g", "nx", "minx", "maxx", "fx", "lx", "eg_min", "eg_max", "eg_cnt", "medx", "eg_med",
    ] {
        assert_eq!(
            extract_double_col(&s1, exact_col),
            extract_double_col(&s4, exact_col),
            "exact column `{exact_col}` differed between threads=1 and threads=4"
        );
    }
    // Floating-point reduction columns within 1e-12 relative tolerance.
    for float_col in ["mx", "sx", "sdx", "px", "eg_tot", "eg_mean", "eg_sd"] {
        let a: Vec<f64> = extract_double_col(&s1, float_col)
            .into_iter()
            .map(|n| n.finite().unwrap_or(f64::NAN))
            .collect();
        let b: Vec<f64> = extract_double_col(&s4, float_col)
            .into_iter()
            .map(|n| n.finite().unwrap_or(f64::NAN))
            .collect();
        assert_vec_close(&a, &b, 1e-12, float_col);
    }
}

#[test]
fn aie85_parallel_regress_reghdfe_areg_ppmlhdfe_parity() {
    let dir = tempfile::tempdir().unwrap();
    let setup = r#"
        clear
        set seed 20261213
        set obs 45000
        gen long fe1 = mod(_n, 150) + 1
        gen long fe2 = mod(_n * 7, 60) + 1
        gen double x1 = rnormal() + 0.3 * sin(fe1)
        gen double x2 = rnormal() - 0.2 * cos(fe2)
        gen double x3 = rnormal()
        gen double x_dup = 2.0 * x1 - 3.0 * x2
        gen double w = 1.0 + mod(_n, 5)
        gen double y = 2.5 + 1.5 * x1 - 0.8 * x2 + 0.4 * x3 + 0.1 * fe1 - 0.05 * fe2 + rnormal()
        gen double y_pos = exp(0.2 + 0.15 * x1 - 0.1 * x2 + 0.02 * mod(fe1, 10))
    "#;

    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(setup).unwrap();

    let mut s2 = StataSession::new(dir.path());
    s2.set_processors(2).unwrap();
    s2.eval(setup).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(setup).unwrap();

    for cmd in [
        "regress y x1 x2 x3 x_dup",
        "regress y x1 x2 x3 [aw=w], vce(robust)",
        "regress y x1 x2 x3, noconstant",
        "areg y x1 x2 x3, absorb(fe1) vce(cluster fe1)",
        "reghdfe y x1 x2 x3, absorb(fe1 fe2) vce(cluster fe1)",
        "ppmlhdfe y_pos x1 x2, absorb(fe1)",
    ] {
        s1.eval(cmd).unwrap();
        s2.eval(cmd).unwrap();
        s4.eval(cmd).unwrap();

        let b1 = mat_values(&s1, "b");
        let b2 = mat_values(&s2, "b");
        let b4 = mat_values(&s4, "b");
        let v1 = mat_values(&s1, "V");
        let v2 = mat_values(&s2, "V");
        let v4 = mat_values(&s4, "V");

        assert_vec_close(&b1, &b4, 1e-11, &format!("{cmd} b(1 vs 4)"));
        assert_vec_close(&v1, &v4, 1e-11, &format!("{cmd} V(1 vs 4)"));
        // Deterministic chunk ordering: threads=2 and threads=4 match to machine precision.
        assert_vec_close(&b2, &b4, 1e-14, &format!("{cmd} b(2 vs 4)"));
        assert_vec_close(&v2, &v4, 1e-14, &format!("{cmd} V(2 vs 4)"));
    }
}

#[test]
fn likelihood_estimators_give_the_same_bits_on_several_threads() {
    let dir = tempfile::tempdir().unwrap();
    let setup = r#"
        clear
        set seed 4
        set obs 40000
        gen byte k = mod(_n * 7, 12)
        gen int g = mod(_n * 31, 900)
        gen double x = rnormal()
        gen float z = cond(mod(_n, 9), runiform(), 0)
        gen byte d = runiform() < invlogit(.4 * x - z + k / 20)
        gen byte certain = cond(k == 3, 1, d)
        gen int c = floor(-ln(runiform()) * exp(.3 * x + k / 30))
        gen double w = cond(mod(_n, 50), runiform(), 0)
    "#;
    let fits = [
        "logit d x z",
        "logit certain x i.k i.k#c.z, vce(robust)",
        "probit d x i.k [pw=w], vce(cluster g)",
        "poisson c x z",
        "poisson c x z i.k, vce(cluster g)",
        "glm d x i.k, family(binomial) link(cloglog) vce(robust)",
    ];
    let run = |threads| {
        let mut s = StataSession::new(dir.path());
        s.set_processors(threads).unwrap();
        s.eval(setup).unwrap();
        fits.map(|fit| {
            s.eval(fit).unwrap();
            ["b", "V"].map(|key| {
                let values = mat_values(&s, key);
                values.into_iter().map(f64::to_bits).collect::<Vec<u64>>()
            })
        })
    };
    let one = run(1);
    for threads in [2, 5] {
        for ((fit, one), several) in fits.iter().zip(&one).zip(&run(threads)) {
            assert_eq!(one, several, "`{fit}` on {threads} threads");
        }
    }
}

#[test]
fn aie85_parallel_column_summary_1m_parity() {
    let n = 300_000usize;
    let mut ds = StataDataset::with_obs(n);
    let mut col_a = PackedCol::with_capacity(n);
    let mut col_b = PackedCol::with_capacity(n);
    for i in 0..n {
        if i % 1000 == 0 {
            col_a.push(PackedDouble::MISSING_DOT);
            col_b.push(PackedLong::missing(StataMissing::A));
        } else {
            let v = ((i * 37) % 10_000) as f64 / 100.0 - 50.0;
            col_a.push(PackedDouble::finite(v));
            col_b.push(PackedLong::finite((i % 500) as i32));
        }
    }
    ds.add_variable(StataVariable::new("a", ColumnData::Double(col_a)))
        .unwrap();
    ds.add_variable(StataVariable::new("b", ColumnData::Long(col_b)))
        .unwrap();

    let s1 = summarize_dataset_with_threads(&ds, 1);
    let s4 = summarize_dataset_with_threads(&ds, 4);
    assert_eq!(s1.len(), s4.len());
    for (c1, c4) in s1.iter().zip(s4.iter()) {
        assert_eq!(c1.n_obs, c4.n_obs);
        assert_eq!(c1.non_missing_count, c4.non_missing_count);
        assert_eq!(c1.missing_count, c4.missing_count);
        assert_eq!(c1.extended_missing_count, c4.extended_missing_count);
        assert_eq!(c1.missing_tags, c4.missing_tags);
        assert_eq!(c1.min, c4.min);
        assert_eq!(c1.max, c4.max);
        assert_eq!(c1.histogram, c4.histogram);
        let m1 = c1.mean.unwrap();
        let m4 = c4.mean.unwrap();
        assert!(
            (m1 - m4).abs() <= 1e-12 * m1.abs().max(1.0),
            "col {}: mean {} vs {} (diff={:.3e})",
            c1.name,
            m1,
            m4,
            (m1 - m4).abs()
        );
        let sd1 = c1.sd.unwrap();
        let sd4 = c4.sd.unwrap();
        assert!(
            (sd1 - sd4).abs() <= 1e-12 * sd1.abs().max(1.0),
            "col {}: sd {} vs {} (diff={:.3e})",
            c1.name,
            sd1,
            sd4,
            (sd1 - sd4).abs()
        );
    }
}

#[test]
fn aie85_multithreaded_cancel_rolls_back_estimation_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(4).unwrap();
    s.eval(
        r#"
        clear
        set obs 100
        gen long g = mod(_n, 10) + 1
        gen double x = _n
        gen double y = 3 * x + 1
        regress y x
    "#,
    )
    .unwrap();
    let before_b = mat_values(&s, "b");

    s.cancel_token().cancel();
    let err = s
        .eval("reghdfe y x, absorb(g)")
        .expect_err("cancelled reghdfe must interrupt");
    assert_eq!(err.rc(), 1);
    s.cancel_token().reset();
    assert_eq!(mat_values(&s, "b"), before_b);
}

#[test]
fn aie85_round1_wide_qr_upper_triangular_r_and_se_parity() {
    let dir = tempfile::tempdir().unwrap();

    // Repro 1: N=1000, k=16 (`n*k^2 = 256_000 >= PARALLEL_FAER_QR_FLOPS`, `n < 32_768`).
    let script_16 = r#"
        clear
        set seed 42
        set obs 1000
        forvalues j = 1/16 {
            gen double x`j' = rnormal()
        }
        gen double y = x1 + rnormal()
        regress y x1-x16
        test x2 x3
        scalar f_stat = r(F)
    "#;
    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(script_16).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(script_16).unwrap();

    assert_vec_close(
        &mat_values(&s1, "b"),
        &mat_values(&s4, "b"),
        1e-12,
        "wide16 b",
    );
    assert_vec_close(
        &mat_values(&s1, "V"),
        &mat_values(&s4, "V"),
        1e-12,
        "wide16 V",
    );
    assert!(
        (scalar_f64(&s1, "f_stat") - scalar_f64(&s4, "f_stat")).abs() <= 1e-11,
        "wide16 test F mismatch"
    );

    // Repro 2: N=30_000, k=3 ill-scaled + `noconstant robust`.
    let script_30k = r#"
        clear
        set obs 30000
        gen double x = sin(_n)/100000
        gen double z = cos(_n)
        gen double w = sin(2*_n)
        gen double y = cos(2*_n) + .1*z
        regress y x z w
    "#;
    let mut a1 = StataSession::new(dir.path());
    a1.set_processors(1).unwrap();
    a1.eval(script_30k).unwrap();
    let mut a4 = StataSession::new(dir.path());
    a4.set_processors(4).unwrap();
    a4.eval(script_30k).unwrap();
    assert_vec_close(&mat_values(&a1, "b"), &mat_values(&a4, "b"), 1e-11, "30k b");
    assert_vec_close(&mat_values(&a1, "V"), &mat_values(&a4, "V"), 1e-11, "30k V");

    a1.eval("regress y x z w, noconstant robust").unwrap();
    a4.eval("regress y x z w, noconstant robust").unwrap();
    assert_vec_close(
        &mat_values(&a1, "b"),
        &mat_values(&a4, "b"),
        1e-11,
        "30k nocons robust b",
    );
    assert_vec_close(
        &mat_values(&a1, "V"),
        &mat_values(&a4, "V"),
        1e-11,
        "30k nocons robust V",
    );

    // Repro 3: N=3000, k=66 (`k >= 64` wide QR path).
    let script_66 = r#"
        clear
        set seed 99
        set obs 3000
        forvalues j = 1/66 {
            gen double x`j' = rnormal()
        }
        gen double y = 2*x1 - x2 + 0.5*x66 + rnormal()
        regress y x1-x66
    "#;
    let mut w1 = StataSession::new(dir.path());
    w1.set_processors(1).unwrap();
    w1.eval(script_66).unwrap();
    let mut w4 = StataSession::new(dir.path());
    w4.set_processors(4).unwrap();
    w4.eval(script_66).unwrap();
    assert_vec_close(
        &mat_values(&w1, "b"),
        &mat_values(&w4, "b"),
        1e-11,
        "wide66 b",
    );
    assert_vec_close(
        &mat_values(&w1, "V"),
        &mat_values(&w4, "V"),
        1e-11,
        "wide66 V",
    );
}

#[test]
fn aie85_round1_egen_cancellation_and_column_summary_thread_invariance() {
    let dir = tempfile::tempdir().unwrap();
    // Catastrophic cancellation across chunk boundary in `egen total()` / `mean()`.
    let script = r#"
        clear
        set obs 32768
        gen long g = mod(_n, 2)
        gen double x = 0
        replace x = 1e16 in 1
        replace x = -1e16 in 16385
        replace x = 1 in 16386
        egen double t_all = total(x)
        egen double m_all = mean(x)
        gen double y = 0
        replace y = 1e16 in 1
        replace y = -1e16 in 16385
        replace y = 1 in 16387
        egen double t_by = total(y), by(g)
        scalar s_tall = t_all[1]
        scalar s_mall = m_all[1]
        scalar s_tby = t_by[1]
    "#;
    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(script).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(script).unwrap();

    assert_eq!(scalar_f64(&s1, "s_tall"), 1.0);
    assert_eq!(scalar_f64(&s4, "s_tall"), 1.0);
    assert_eq!(scalar_f64(&s1, "s_mall"), scalar_f64(&s4, "s_mall"));
    assert_eq!(scalar_f64(&s1, "s_tby"), 1.0);
    assert_eq!(scalar_f64(&s4, "s_tby"), 1.0);

    // `ColumnSummary` must be bit-for-bit identical across threads=2,4,8
    // even when `variables.len() >= 2` and `variables.len() < 8`, AND preserve cancellation.
    let n = 262_144usize;
    let mut ds = StataDataset::with_obs(n);
    let mut cancel_col = vec![PackedDouble::finite(0.0f64); n];
    cancel_col[0] = PackedDouble::finite(1e16);
    cancel_col[16_384] = PackedDouble::finite(-1e16);
    cancel_col[16_385] = PackedDouble::finite(1.0);
    ds.add_variable(StataVariable::new(
        "c0",
        ColumnData::Double(cancel_col.into()),
    ))
    .unwrap();
    for j in 1..6 {
        let col: PackedCol<PackedDouble> = (0..n)
            .map(|i| PackedDouble::finite(((i * (j + 3)) % 1009) as f64 / 100.0 - 5.0))
            .collect();
        ds.add_variable(StataVariable::new(format!("c{j}"), ColumnData::Double(col)))
            .unwrap();
    }
    let sum1 = summarize_dataset_with_threads(&ds, 1);
    let sum2 = summarize_dataset_with_threads(&ds, 2);
    let sum4 = summarize_dataset_with_threads(&ds, 4);
    let sum8 = summarize_dataset_with_threads(&ds, 8);
    assert_eq!(
        sum1, sum2,
        "ColumnSummary must be bit-identical for 1 vs 2 threads"
    );
    assert_eq!(
        sum2, sum4,
        "ColumnSummary must be bit-identical for 2 vs 4 threads"
    );
    assert_eq!(
        sum2, sum8,
        "ColumnSummary must be bit-identical for 2 vs 8 threads"
    );
    assert!(
        (sum1[0].mean.unwrap() - (1.0 / n as f64)).abs() < 1e-18,
        "Neumaier chunked summary must preserve 1e16 - 1e16 + 1 = 1 across 1t and mt, got {:?}",
        sum1[0].mean
    );

    // Alternating `1.1, 2.1` tall column summary and weighted `collapse (percent)`
    // must be bit-for-bit identical between `threads == 1` and `threads > 1`.
    let mut alt_ds = StataDataset::with_obs(n);
    let alt_col: PackedCol<PackedDouble> = (0..n)
        .map(|i| PackedDouble::finite(if i % 2 == 0 { 1.1 } else { 2.1 }))
        .collect();
    alt_ds
        .add_variable(StataVariable::new("alt", ColumnData::Double(alt_col)))
        .unwrap();
    assert_eq!(
        summarize_dataset_with_threads(&alt_ds, 1),
        summarize_dataset_with_threads(&alt_ds, 4),
        "tall alternating column summary must be bit-identical across 1t vs 4t"
    );

    let pct_script = r#"
        clear
        set obs 262144
        gen long g = mod(_n, 2)
        gen double x = 1
        gen double w = 0.1
        collapse (percent) px=x [aw=w], by(g)
        scalar p1 = px[1]
        scalar p2 = px[2]
    "#;
    let mut sp1 = StataSession::new(dir.path());
    sp1.set_processors(1).unwrap();
    sp1.eval(pct_script).unwrap();

    let mut sp4 = StataSession::new(dir.path());
    sp4.set_processors(4).unwrap();
    sp4.eval(pct_script).unwrap();

    assert_eq!(
        scalar_f64(&sp1, "p1").to_bits(),
        scalar_f64(&sp4, "p1").to_bits(),
        "weighted collapse (percent) must be bit-identical for 1t vs 4t"
    );
    assert_eq!(
        scalar_f64(&sp1, "p2").to_bits(),
        scalar_f64(&sp4, "p2").to_bits(),
        "weighted collapse (percent) group 2 must be bit-identical for 1t vs 4t"
    );
}

#[test]
fn aie85_round1_concurrent_midflight_regress_cancel_preserves_prior_estimates() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(4).unwrap();
    s.eval(
        r#"
        clear
        set seed 7
        set obs 200000
        forvalues j = 1/12 {
            gen double x`j' = rnormal()
        }
        gen double y = 3.0 + 2.0*x1 + rnormal()
        regress y x1 in 1/1000
    "#,
    )
    .unwrap();
    let prior_b = mat_values(&s, "b");
    assert_eq!(prior_b.len(), 2);

    // Fire cancellation from a background thread while a multi-threaded `regress` is running.
    let token = s.cancel_token().clone();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(5));
        token.cancel();
    });
    let res = s.eval("regress y x1-x12");
    handle.join().unwrap();
    s.cancel_token().reset();

    // Whether the cancel landed mid-regress (expected) or right after completion, prior estimates
    // must NEVER be wiped out to empty `e()`.
    if let Err(err) = res {
        assert_eq!(err.rc(), 1, "expected interrupt r(1), got {err}");
        assert_eq!(
            mat_values(&s, "b"),
            prior_b,
            "interrupted regress must restore prior estimation snapshot"
        );
        assert_eq!(
            s.e_returns().get_macro("cmd"),
            Some("regress"),
            "prior e(cmd) must remain intact after cancel"
        );
    }

    // Also verify deterministic pre-flight cancel inside `exec_regress_from_parts` restores prior.
    s.eval("regress y x1 in 1/1000").unwrap();
    let prior_b2 = mat_values(&s, "b");
    s.cancel_token().cancel();
    let err = rustata_kernel::estimation::ols_direct::exec_regress(&mut s, "y x1-x12")
        .expect_err("direct exec_regress must interrupt when token is cancelled");
    assert_eq!(err.rc(), 1);
    s.cancel_token().reset();
    assert_eq!(
        mat_values(&s, "b"),
        prior_b2,
        "exec_regress interrupt must restore prior estimation snapshot"
    );
}

#[test]
fn aie166_csr_grouping_merge_collapse_egen_duplicates_mt_bit_identical() {
    // Exercise every parallel path (> 32_768 rows and > 200_000 merge cells) and verify
    // bit-identical datasets between `threads=1` and `threads=4` after EACH individual stage.
    let dir = tempfile::tempdir().unwrap();
    let using_path = dir.path().join("u166.dta");
    let using_str = using_path.display().to_string();

    let using_setup = format!(
        r#"
        clear
        set obs 5000
        gen long k = _n * 2
        gen double uval = sin(_n * 0.13)
        gen double shared = cos(_n * 0.19)
        replace shared = .b if mod(_n, 17) == 0
        gen str12 stag = "u_" + string(mod(_n, 97), "%02.0f")
        save "{using_str}", replace
    "#
    );
    let mut su = StataSession::new(dir.path());
    su.eval(&using_setup).unwrap();

    let master_setup = r#"
        clear
        set obs 40000
        gen long k = mod(_n * 7919 + 13, 10000) + 1
        gen int g2 = mod(_n * 31, 40)
        gen double x = sin(_n * 0.017) + 0.5 * cos(_n * 0.031)
        replace x = .a if mod(_n, 101) == 0
        gen double y = cos(_n * 0.023)
        gen float shared = sin(_n * 0.07)
        replace shared = . if mod(_n, 13) == 0
        replace shared = .a if mod(_n, 19) == 0
        gen str6 stag = "m_" + string(mod(_n, 29), "%02.0f")
        replace stag = "" if mod(_n, 11) == 0
        gen double w = mod(_n, 7) + 1
    "#;

    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.eval(master_setup).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.eval(master_setup).unwrap();

    // Stage 1: egen (plain column + expression + with/without if) + duplicates tag
    let stage_egen_dup = r#"
        egen double em_plain = mean(x), by(k)
        egen double em_expr = mean(ln(abs(y) + 1)), by(k g2)
        egen double esd = sd(y) if g2 < 25, by(k)
        egen long ecnt = count(x), by(k)
        egen byte etag = tag(k)
        duplicates tag k g2, gen(dup_n)
    "#;
    s1.eval(stage_egen_dup).unwrap();
    s4.eval(stage_egen_dup).unwrap();
    assert_eq!(
        s1.dataset(),
        s4.dataset(),
        "egen + duplicates dataset must be bit-identical across threads=1 and threads=4"
    );

    // Stage 2: unweighted collapse (all rows, zero-alloc path)
    let mut c1 = s1.clone();
    let mut c4 = s4.clone();
    let unweighted_collapse = "collapse (mean) x (sum) y (sd) sd_y=y (median) med_y=y (percent) pct_x=x (firstnm) s1=stag, by(g2)";
    c1.eval(unweighted_collapse).unwrap();
    c4.eval(unweighted_collapse).unwrap();
    assert_eq!(
        c1.dataset(),
        c4.dataset(),
        "unweighted collapse must be bit-identical across threads=1 and threads=4"
    );

    // Stage 3: weighted collapse (if + cw + p25 + iqr)
    let weighted_collapse =
        "collapse (mean) x (sum) y (p25) p25_y=y (iqr) iqr_y=y [aw=w] if g2 < 30, by(g2) cw";
    s1.eval(weighted_collapse).unwrap();
    s4.eval(weighted_collapse).unwrap();
    assert_eq!(
        s1.dataset(),
        s4.dataset(),
        "weighted collapse must be bit-identical across threads=1 and threads=4"
    );

    // Stage 4: merge m:1 plain, update replace, filtered keep(), and nogen
    for merge_cmd in [
        format!(r#"merge m:1 k using "{using_str}""#),
        format!(r#"merge m:1 k using "{using_str}", update replace"#),
        format!(
            r#"merge m:1 k using "{using_str}", update replace keep(match match_update match_conflict)"#
        ),
        format!(r#"merge m:1 k using "{using_str}", nogen"#),
    ] {
        let setup_and_merge = format!("{master_setup}\n{merge_cmd}");
        let mut m1 = StataSession::new(dir.path());
        m1.set_processors(1).unwrap();
        m1.eval(&setup_and_merge).unwrap();

        let mut m4 = StataSession::new(dir.path());
        m4.set_processors(4).unwrap();
        m4.eval(&setup_and_merge).unwrap();

        assert_eq!(
            m1.dataset(),
            m4.dataset(),
            "merge `{merge_cmd}` must be bit-identical across threads=1 and threads=4"
        );
    }
}

#[test]
fn m2_review_fixreg_bridge_permutation_oob_and_egen_row_restriction() {
    use rustata_kernel::estimation::fixreg_bridge::{
        extract_factor_values_borrowed, extract_numeric_vec,
    };

    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.eval(
        r#"
        clear
        set obs 3
        gen double x = _n
        gen str4 tag = "r" + string(_n)
    "#,
    )
    .unwrap();

    // Permuted kept_rows of length n_obs must honor permutation order, not borrow identity slice.
    let rev = extract_numeric_vec(s.dataset(), "x", &[2, 1, 0]).unwrap();
    assert_eq!(rev, vec![3.0, 2.0, 1.0]);

    // Out-of-bounds row indices must return r(198), never panic.
    let err_num = extract_numeric_vec(s.dataset(), "x", &[3]).unwrap_err();
    assert_eq!(err_num.rc(), 198);
    let err_str = extract_factor_values_borrowed(s.dataset(), "tag", &[3]).unwrap_err();
    assert_eq!(err_str.rc(), 198);

    // Active session row restriction must be honored by `egen` even without `if`/`in`.
    let prev = s.set_row_restriction(Some(rustata_kernel::session::RowRestriction::Mask(vec![
        true, true, false,
    ])));
    s.eval("egen double m = mean(x)").unwrap();
    s.set_row_restriction(prev);
    let col = s.dataset().variable("m").unwrap().data();
    assert_eq!(
        col.get_num(0),
        Some(rustata_kernel::dataset::StataNum::Finite(1.5))
    );
    assert_eq!(
        col.get_num(1),
        Some(rustata_kernel::dataset::StataNum::Finite(1.5))
    );
    assert!(col.get_num(2).unwrap().is_missing());
}

#[test]
fn aie167_by_many_groups_linear_scaling_and_esample() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_output_enabled(false);
    s.eval(
        r#"
        clear all
        set obs 200000
        gen long g = ceil(_n / 40)
        gen double x = mod(_n * 17, 97) / 97.0
        gen double y = 1.5 + 2.25 * x + 0.01 * g + 0.1 * sin(_n)
        bysort g: regress y x
        quietly count if e(sample)
        scalar n_es = r(N)
        quietly count if e(sample) & g == 5000
        scalar n_es_last = r(N)
        scalar b_last = _b[x]
        scalar n_e = e(N)
    "#,
    )
    .unwrap();
    let get_scalar = |sess: &StataSession, name: &str| match sess.scalar(name) {
        Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
        other => panic!("expected float scalar {name}, got {other:?}"),
    };
    assert_eq!(get_scalar(&s, "n_es"), 40.0);
    assert_eq!(get_scalar(&s, "n_es_last"), 40.0);
    assert_eq!(get_scalar(&s, "n_e"), 40.0);
    let b_by = get_scalar(&s, "b_last");
    // Compare against direct regression on group 5000 alone.
    s.eval("regress y x if g == 5000\nscalar b_direct = _b[x]")
        .unwrap();
    let b_direct = get_scalar(&s, "b_direct");
    assert!(
        (b_by - b_direct).abs() < 1e-12,
        "by: slope {b_by} != direct {b_direct}"
    );

    // Also verify `byable(recall)` + `marksample` + `if` on 500 groups × 50,000 rows.
    s.eval(
        r#"
        clear all
        set obs 50000
        gen long g = ceil(_n / 100)
        gen double x = mod(_n, 10)
        program define byrec_scale, byable(recall) rclass
            syntax varlist [if] [in]
            marksample touse
            quietly count if `touse'
            return scalar n_in = r(N)
            return scalar idx = _byindex()
            return scalar n1 = _byn1()
            return scalar n2 = _byn2()
        end
        bysort g: byrec_scale x if x >= 5
        scalar rec_n = r(n_in)
        scalar rec_idx = r(idx)
        scalar rec_n1 = r(n1)
        scalar rec_n2 = r(n2)
    "#,
    )
    .unwrap();
    assert_eq!(get_scalar(&s, "rec_n"), 50.0);
    assert_eq!(get_scalar(&s, "rec_idx"), 500.0);
    assert_eq!(get_scalar(&s, "rec_n1"), 49901.0);
    assert_eq!(get_scalar(&s, "rec_n2"), 50000.0);
}

#[test]
fn aie169_parallel_expr_gen_replace_egen_if_bit_identical_and_promotion_order() {
    let dir = tempfile::tempdir().unwrap();
    // 50,000 rows > PARALLEL_EXPR_THRESHOLD (32,768) so every parallel pure path triggers at 4t.
    let script = r#"
        clear all
        set obs 50000
        gen long g = mod(_n, 100)
        gen double x1 = sin(_n * 0.013) + 0.25 * cos(_n * 0.007)
        gen double x2 = cond(mod(_n, 17) == 0, .a, cos(_n * 0.011))
        gen double x3 = mod(_n, 97) / 97.0 - 0.5
        gen float f1 = x1 * 0.5

        // 1. Pure parallel `generate` (All, Range, Mask) with math/distribution/cond/clip/logit
        gen double g_all = ln(abs(x1) + 1) + cond(x2 > 0, exp(x3 * 0.2), sqrt(abs(x3) + 1))
        gen double g_math = log10(abs(x1) + 1) + invlogit(x1) + logit(clip(invlogit(x1), 0.01, 0.99)) + normal(x1) + invnormal(clip(invlogit(x1), 0.01, 0.99)) + normalden(x1) + lnnormal(x1) + sign(x3) + trunc(x2)
        gen double g_rng_in = x1 * 2 + x3 in 5000/45000
        gen double g_if = x1 + x3 if x1 > 0 & !missing(x2)

        // 2. Pure parallel `replace`:
        //    (a) Float/Double without self-ref (`SplitOmitted` in-place)
        gen double r_noref = 0
        replace r_noref = ln(abs(x1) + 1) + exp(x3 * 0.1)
        replace r_noref = -1.5 if x1 < -0.5
        replace r_noref = .b in 100/200
        //    (b) Float/Double WITH current-row self-ref (`Split`)
        replace f1 = f1 * 1.25 + x3
        replace r_noref = r_noref + 0.5 * x3 if x1 > 0
        //    (c) Self-subscript MUST stay sequential (cross-row dependence!)
        gen double r_sub = 1
        replace r_sub = r_sub[_n - 1] + 1 in 2/50000
        //    (d) Integer non-promoting parallel replace
        gen byte flag = 0
        replace flag = cond(x1 > 0, 1, -1)
        //    (e) Integer order-sensitive auto-promotion MUST match serial Stata ladder:
        //        byte + fractional first -> float (stays float even after 100000!)
        gen byte p_frac_first = 1
        replace p_frac_first = cond(_n == 10, 1.5, cond(_n == 40000, 100000, 2))
        //        byte + 100000 first -> long, then fractional -> double!
        gen byte p_long_first = 1
        replace p_long_first = cond(_n == 10, 100000, cond(_n == 40000, 1.5, 2))

        // 3. Seeded RNG MUST stay strictly sequential & bit-identical across thread counts!
        set seed 12345
        gen double u_rng = runiform()
        replace u_rng = rnormal(0, 1) if _n > 25000

        // 4. `egen` grouped & ungrouped math expressions (fused pure + parallel eval_pure_vec)
        egen double em_by = mean(ln(abs(x1) + 1)), by(g)
        egen double esd_by = sd(ln(abs(x1) + 1)), by(g)
        egen double em_all = mean(invlogit(x1))
        egen double em_if = total(abs(x3)) if x1 > 0, by(g)

        // 5. `count if` (exercises parallel BoundNumExpr `if`-mask scan)
        quietly count if x1 > 0 & x3 < 0.2 & !missing(x2)
        scalar c_if = r(N)
    "#;

    let mut s1 = StataSession::new(dir.path());
    s1.set_processors(1).unwrap();
    s1.set_output_enabled(false);
    s1.eval(script).unwrap();

    let mut s4 = StataSession::new(dir.path());
    s4.set_processors(4).unwrap();
    s4.set_output_enabled(false);
    s4.eval(script).unwrap();

    assert_eq!(
        s1.dataset(),
        s4.dataset(),
        "AIE-169 generate/replace/egen/if must be 100% bit-identical across threads=1 and threads=4"
    );
    assert_eq!(s1.scalar("c_if"), s4.scalar("c_if"));

    // Verify order-sensitive integer promotion types match Stata exactly.
    assert_eq!(
        s1.dataset()
            .variable("p_frac_first")
            .unwrap()
            .storage_type(),
        rustata_kernel::dataset::StataStorageType::Float
    );
    assert_eq!(
        s1.dataset()
            .variable("p_long_first")
            .unwrap()
            .storage_type(),
        rustata_kernel::dataset::StataStorageType::Double
    );
    // Verify recursive self-subscript accumulated sequentially to 50,000.
    assert_eq!(
        s1.dataset()
            .variable("r_sub")
            .unwrap()
            .data()
            .get_num(49_999),
        Some(rustata_kernel::dataset::StataNum::Finite(50_000.0))
    );
}

#[test]
fn aie167_by_recall_shrink_clamp_ts_aliases_vce_defer_and_marker_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_output_enabled(false);
    let get_scalar = |sess: &StataSession, name: &str| match sess.scalar(name) {
        Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
        other => panic!("expected float scalar {name}, got {other:?}"),
    };

    // 1. `byable(recall)` shrinking dataset via `preserve; keep in 1/5` must clamp
    // `by_group_range` to `0..n_obs` -> counts 4, 1, 0 across three groups of 4.
    s.eval(
        r#"
        clear all
        set obs 12
        gen byte g = ceil(_n / 4)
        gen double x = _n
        program define byrec_shrink, byable(recall)
            syntax varlist [if] [in]
            preserve
            keep in 1/5
            marksample touse
            quietly count if `touse'
            local idx = _byindex()
            scalar cnt_`idx' = r(N)
            restore
        end
        bysort g: byrec_shrink x
        "#,
    )
    .unwrap();
    assert_eq!(get_scalar(&s, "cnt_1"), 4.0);
    assert_eq!(get_scalar(&s, "cnt_2"), 1.0);
    assert_eq!(get_scalar(&s, "cnt_3"), 0.0);

    // 2. `by g: reg y L.x L.z` with collinear lagged regressor must preserve
    // `design.aliases` across deferred `e(sample)` materialization and `estimates save`.
    s.eval(
        r#"
        clear all
        set obs 40
        gen byte g = ceil(_n / 20)
        bysort g: gen int t = _n
        xtset g t
        gen double x = sin(_n) + 0.1 * _n
        gen double z = 2 * x
        gen double y = 1 + 3 * x + 0.05 * cos(_n)
        by g: regress y L.x L.z
        estimates save "ts_alias_defer.ster", replace
        "#,
    )
    .unwrap();
    let ster = std::fs::read_to_string(dir.path().join("ts_alias_defer.ster")).unwrap();
    assert!(
        !ster.contains("\"aliases\": null"),
        "expected non-null design.aliases after `by g: reg y L.x L.z`: {ster}"
    );
    let est = s.active_estimation().expect("active estimation");
    assert!(
        est.design.aliases.is_some() || est.design.alias_snapshot.is_some(),
        "deferred TS alias snapshot must remain available"
    );

    // 3. `vce(robust)` and `inrange(...)` must preserve exact `e(sample)` and `e(V)`
    // while using deferred `e(sample)`; explicit `if e(sample)` remains exact too.
    s.eval(
        r#"
        clear all
        set obs 200
        gen byte g = ceil(_n / 20)
        gen double x = mod(_n * 7, 19) / 19.0
        gen double y = 2 + 1.5 * x + 0.2 * sin(_n)
        bysort g: regress y x, vce(robust)
        scalar se_vce = _se[x]
        quietly count if e(sample)
        scalar n_vce = r(N)
        bysort g: regress y x, robust
        scalar se_rob = _se[x]
        quietly count if e(sample)
        scalar n_rob = r(N)
        "#,
    )
    .unwrap();
    assert_eq!(get_scalar(&s, "n_vce"), 20.0);
    assert_eq!(get_scalar(&s, "n_rob"), 20.0);
    assert!((get_scalar(&s, "se_vce") - get_scalar(&s, "se_rob")).abs() < 1e-12);

    // 4. `byable(recall)` with `marksample` + `markout` + mutated marker (`replace`)
    // must clear `nonzero_bound` on mutation so recycled buffers never leak stale `1`s.
    s.eval(
        r#"
        clear all
        set obs 100
        gen byte g = ceil(_n / 10)
        gen double x = cond(mod(_n, 5) == 0, ., _n)
        gen double z = mod(_n, 2)
        program define byrec_markout_and_mutate, byable(recall)
            syntax varlist [if] [in]
            marksample touse, novarlist
            markout `touse' `varlist'
            quietly count if `touse' & z == 1
            local idx = _byindex()
            scalar mo_`idx' = r(N)
            // Mutate `touse` outside its group bound to ensure `nonzero_bound` is invalidated.
            if `idx' == 1 {
                quietly replace `touse' = 1 in 95/100
                quietly count if `touse'
                scalar mut_1 = r(N)
            }
        end
        bysort g: byrec_markout_and_mutate x
        "#,
    )
    .unwrap();
    assert_eq!(get_scalar(&s, "mut_1"), 14.0);
    for idx in 1..=10 {
        // Each 10-row group has 2 missing x (rows 5, 10 -> one odd, one even) -> 4 odd non-missing.
        assert_eq!(get_scalar(&s, &format!("mo_{idx}")), 4.0);
    }
}
