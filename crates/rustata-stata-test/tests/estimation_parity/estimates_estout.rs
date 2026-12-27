use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn estimates_fixture_preamble() -> &'static str {
    r#"
clear all
set obs 40
gen int id = _n
gen byte firm = mod(_n - 1, 5) + 1
gen byte year = floor((_n - 1) / 5) + 1
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z1 = mod(3 * _n, 13) * 0.2 - 1.0
gen double z2 = mod(11 * _n, 17) * 0.15 - 1.0
gen double xe = 0.7 * z1 + 0.4 * z2 + 0.2 * x1 + 0.1 * mod(_n, 4)
gen double y = 1.5 + 1.8 * x1 - 0.7 * x2 + 0.5 * firm - 0.3 * year + 0.2 * mod(13 * _n, 7)
gen double y_iv = 1.2 + 2.0 * xe - 0.8 * x1 + 0.4 * firm + 0.2 * mod(11 * _n, 7)
gen double y_pois = floor(exp(0.5 + 0.6 * x1 - 0.4 * x2 + 0.2 * firm))
"#
}

#[test]
fn estimates_store_restore_preserves_esample_across_sort_and_drop() {
    // 1. Fit & store `m1` on strict subset `id <= 25`, fit & store `m2` on `id > 15`,
    //    `sort x2 id`, `drop` one row inside `m1` (`id == 10`) and one outside (`id == 30`),
    //    then `estimates restore m1` and verify `e(sample)` by stable `id`, `e(b)`, `e(V)`,
    //    `e()` scalars, `_est_m1`/`_est_m2` dataset vars, and post-restore `predict`.
    let script_restore = format!(
        r#"{}
regress y x1 x2 if id <= 25
estimates store m1
regress y x1 if id > 15
estimates store m2
sort x2 id
drop if id == 10 | id == 30
estimates restore m1
gen byte restored_samp = e(sample)
predict double p_restored
* @OBSERVE
"#,
        estimates_fixture_preamble()
    );
    let case_restore = DiffCase::new("estimates_restore_esample_after_sort_drop", script_restore)
        .require_scalars([
            "e(N)", "e(df_m)", "e(df_r)", "e(r2)", "e(r2_a)", "e(F)", "e(rmse)",
        ])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_restore, &GoldenStore::workspace_default()).unwrap_or_else(|e| {
        panic!("parity failed for estimates_restore_esample_after_sort_drop: {e:?}")
    });

    // 2. `estimates drop` and `estimates clear` clean up stored slots and `_est_*` variables,
    //    and restoring a dropped estimate returns `_rc = 111`.
    let script_drop_clear = format!(
        r#"{}
regress y x1 x2 if id <= 25
estimates store m1
regress y x1 if id > 15
estimates store m2
estimates drop m2
capture estimates restore m2
scalar rc_drop_m2 = _rc
estimates restore m1
scalar n_m1 = e(N)
estimates clear
capture estimates restore m1
scalar rc_clear_m1 = _rc
* @OBSERVE
"#,
        estimates_fixture_preamble()
    );
    let case_drop = DiffCase::new("estimates_drop_and_clear", script_drop_clear)
        .require_scalars([
            scalar_key::scalar("rc_drop_m2"),
            scalar_key::scalar("n_m1"),
            scalar_key::scalar("rc_clear_m1"),
        ])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_drop, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for estimates_drop_and_clear: {e:?}"));
}

#[test]
fn estout_and_esttab_multimodel_files_match_installed_estout() {
    // Fit all 5 estimator families (`regress`, `areg`, `reghdfe`, `ivreg2`, `ppmlhdfe`)
    // and compare exported tab, csv, tex, and fixed-width plain files byte-for-byte
    // against installed Stata `estout 3.34`.
    let script_files = format!(
        r#"{}
regress y x1 x2
estimates store m_ols
areg y x1 x2, absorb(firm)
estimates store m_areg
reghdfe y x1 x2, absorb(firm year)
estimates store m_hdfe
ivreg2 y_iv x1 (xe = z1 z2)
estimates store m_iv
ppmlhdfe y_pois x1 x2, absorb(firm)
estimates store m_ppml

estout m_ols m_hdfe using out_estout.txt, replace cells(b(star fmt(3)) se(par fmt(3))) stats(N r2)
esttab m_ols m_hdfe m_iv m_ppml using out_esttab.csv, replace b(3) se(3) starlevels(* 0.10 ** 0.05 *** 0.01) stats(N r2 r2_p)
esttab m_ols m_hdfe using out_esttab.tex, replace b(3) se(3) stats(N r2)
esttab m_ols m_areg m_hdfe using out_esttab.txt, replace b(3) se(3) nostar noconstant order(x2 x1) stats(N r2 r2_a F, fmt(0 3 3 2) labels("Observations" "R-squared" "Adj. R-sq" "F-stat"))
regress y x1 x2
esttab using out_active.txt, replace b(3) se(3)
* @OBSERVE
"#,
        estimates_fixture_preamble()
    );
    let case_files = DiffCase::new("estout_esttab_multimodel_files", script_files)
        .require_addons([
            "estout", "reghdfe", "ftools", "ivreg2", "ranktest", "ppmlhdfe",
        ])
        .capture_output_files([
            "out_estout.txt",
            "out_esttab.csv",
            "out_esttab.tex",
            "out_esttab.txt",
            "out_active.txt",
        ])
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_files, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for estout_esttab_multimodel_files: {e:?}"));
}

#[test]
fn estout_and_esttab_stdout_tables_match_installed_estout() {
    // Verify `estout` stdout with `cells(...)`, `stats(...)`, `keep(...)`, `order(...)`, `drop(...)`
    // and `esttab` stdout directly against Stata `estout 3.34` (silencing setup lines with `quietly`).
    let script_estout_stdout = r#"
quietly clear all
quietly set obs 40
quietly gen int id = _n
quietly gen byte firm = mod(_n - 1, 5) + 1
quietly gen byte year = floor((_n - 1) / 5) + 1
quietly gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
quietly gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
quietly gen double y = 1.5 + 1.8 * x1 - 0.7 * x2 + 0.5 * firm - 0.3 * year + 0.2 * mod(13 * _n, 7)
quietly regress y x1 x2
quietly estimates store m_ols
quietly areg y x1 x2, absorb(firm)
quietly estimates store m_areg
quietly reghdfe y x1 x2, absorb(firm year)
quietly estimates store m_hdfe
estout m_ols m_areg m_hdfe, cells(b(star fmt(3)) se(par fmt(3))) stats(N r2 r2_a F, fmt(0 3 3 2) labels("Observations" "R-squared" "Adj. R-sq" "F-stat")) order(x2 x1) drop(_cons)
* @OBSERVE
"#;
    let case_estout_stdout = DiffCase::new("estout_stdout_multimodel", script_estout_stdout)
        .require_addons(["estout", "reghdfe", "ftools"])
        .compare_stdout(true);
    run_case_from_env(&case_estout_stdout, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for estout_stdout_multimodel: {e:?}"));

    let script_esttab_stdout = r#"
quietly clear all
quietly set obs 40
quietly gen int id = _n
quietly gen byte firm = mod(_n - 1, 5) + 1
quietly gen byte year = floor((_n - 1) / 5) + 1
quietly gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
quietly gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
quietly gen double y = 1.5 + 1.8 * x1 - 0.7 * x2 + 0.5 * firm - 0.3 * year + 0.2 * mod(13 * _n, 7)
quietly regress y x1 x2
quietly estimates store m_ols
quietly reghdfe y x1 x2, absorb(firm year)
quietly estimates store m_hdfe
esttab m_ols m_hdfe, b(3) se(3) keep(x1 x2) stats(N r2)
* @OBSERVE
"#;
    let case_esttab_stdout = DiffCase::new("esttab_stdout_multimodel", script_esttab_stdout)
        .require_addons(["estout", "reghdfe", "ftools"])
        .compare_stdout(true);
    run_case_from_env(&case_esttab_stdout, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for esttab_stdout_multimodel: {e:?}"));
}

#[test]
fn milestone4_estimates_and_estout_edge_cases_match_stata() {
    // 1. Stored estimates edge cases: `drop _est_m`, `replace _est_m = 0`, `, nocopy`,
    //    `e(_estimates_name)`, insertion order on `estimates dir`, and wildcard `estimates drop m*`.
    let script_est = r#"
quietly clear
quietly set obs 40
quietly gen int id = _n
quietly gen byte g = mod(_n-1, 5) + 1
quietly gen double x = mod(7*_n, 11)
quietly gen double y = 1.5 + 2*x + .5*g + .2*mod(11*_n, 7)

quietly regress y x
quietly estimates store m
quietly regress y x if id < 8
quietly drop _est_m
quietly estimates restore m
quietly count if e(sample)
scalar n_after_drop = r(N)

quietly regress y x
quietly estimates store m2
quietly regress y x if id < 8
quietly replace _est_m2 = 0
quietly estimates restore m2
quietly count if e(sample)
scalar n_after_zero = r(N)

quietly regress y x
quietly estimates store m_nc, nocopy
capture predict double _p_nc
scalar rc_nocopy_pred = _rc

quietly estimates clear
quietly regress y x
quietly estimates store tmp1
quietly estimates store tmp2
quietly estimates drop tmp*
capture estimates restore tmp1
scalar rc_after_wild = _rc

quietly regress y x
quietly estimates store zfirst
quietly estimates store asecond
estimates dir
* @OBSERVE
"#;
    let case_est = DiffCase::new("estimates_milestone4_edge_cases", script_est)
        .require_scalars([
            "scalar(n_after_drop)",
            "scalar(n_after_zero)",
            "scalar(rc_nocopy_pred)",
            "scalar(rc_after_wild)",
            "r(names)",
        ])
        .compare_stdout(true);
    run_case_from_env(&case_est, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for estimates_milestone4_edge_cases: {e:?}"));

    // 2. `estout` / `esttab` edge cases: `esttab, se`, `keep`/`drop` 111 & order preservation,
    //    small-scale `a3` precision, `estout` `.csv`/`.tex` tab format, horizontal quoted `cells(...)`,
    //    `plain`, `tab`, custom `par([ ])`, factor/omitted label cleanup, and default LaTeX `\(N\)`.
    let script_tbl = r#"
clear
set obs 40
gen byte g = mod(_n-1, 5) + 1
gen double x = mod(7*_n, 11)
gen double y = 1.5 + 2*x + .5*g + .2*mod(11*_n, 7)
gen double ys = y * 0.000001
gen double xl = 2 * x

regress y x
estimates store m1
capture esttab, se
scalar rc_comma = _rc
capture esttab m1, keep(x typo)
scalar rc_keep_typo = _rc
capture esttab m1, drop(typo)
scalar rc_drop_typo = _rc

estout using out_estout_csv.csv, replace cells(b(fmt(2)))
estout using out_estout_tex.tex, replace cells(b(fmt(2)))
esttab m1 using out_keep_order.txt, replace keep(_cons x)
esttab m1 using out_par.txt, replace cells(b(fmt(2)) se(par([ ]) fmt(2)))

regress y x g
estimates store m2
estout m1 m2 using out_hcells.txt, replace cells("b(fmt(3)) se(fmt(3))")
esttab m1 m2 using out_hcells_tab.txt, replace cells("b(fmt(3)) se(fmt(3))")
esttab m1 m2 using out_plain.txt, replace plain
esttab m1 m2 using out_tab.txt, replace tab b(3) se(3)

regress ys x
esttab using out_scale_a3.txt, replace nonumbers nomtitles

regress y x i.g
esttab using out_factor.txt, replace b(3) se(3)

regress y x xl
esttab using out_collinear.txt, replace b(3) se(3)

regress y x
esttab using out_tex_default.tex, replace tex b(3) se(3)
* @OBSERVE
"#;
    let case_tbl = DiffCase::new("estout_esttab_milestone4_edge_cases", script_tbl)
        .require_addons(["estout"])
        .require_scalars([
            "scalar(rc_comma)",
            "scalar(rc_keep_typo)",
            "scalar(rc_drop_typo)",
        ])
        .capture_output_files([
            "out_estout_csv.csv",
            "out_estout_tex.tex",
            "out_keep_order.txt",
            "out_par.txt",
            "out_hcells.txt",
            "out_hcells_tab.txt",
            "out_plain.txt",
            "out_tab.txt",
            "out_scale_a3.txt",
            "out_factor.txt",
            "out_collinear.txt",
            "out_tex_default.tex",
        ]);
    run_case_from_env(&case_tbl, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for estout_esttab_milestone4_edge_cases: {e:?}"));
}
