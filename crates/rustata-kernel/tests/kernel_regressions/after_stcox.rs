//! `estat phtest` and `stcurve` after `stcox`: one pass over the risk sets of a stratum gives what a
//! scan of all its records for each failure time gives.

use rustata_kernel::session::StataSession;

/// Records that leave before the first failure are in no risk set, but they lift the sample above
/// the size up to which the records are scanned.
#[test]
fn tests_and_curves_after_stcox_do_not_depend_on_records_in_no_risk_set() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path().to_path_buf());
    s.run_script(
        r#"
        capture program drop gather
        program gather
            args to ties rest
            qui stcox x z, `ties' `rest'
            local at = 0
            foreach g in "" log rank km {
                qui estat phtest, detail `g'
                local at = `at' + 1
                matrix `to' = nullmat(`to') \ (r(chi2), r(df), r(p), 0) \ r(phtest)
            }
            if "`rest'" == "strata(s)" exit
            foreach what in survival hazard cumhaz {
                qui stcurve, `what' at1(x=0 z=0) at2(x=1 z=1) range(5 20) outfile(c, replace) nodraw
                preserve
                use c, clear
                qui collapse (count) n=_t (mean) _t (sum) *1 *2
                rename *1 a
                rename *2 b
                matrix `to' = `to' \ (n[1], _t[1], a[1], b[1])
                restore
            }
        end
        clear
        set seed 5
        set obs 28
        gen double x = rnormal()
        gen byte z = runiform() < .5
        gen byte s = 1 + (runiform() < .4)
        gen double T = 4 + ceil(12 * -ln(runiform()) * exp(-.4*x + .3*z))
        gen double T0 = cond(runiform() < .4, T * runiform(), 0)
        gen byte fail = runiform() < .8
        qui stset T, failure(fail) time0(T0)
        foreach ties in breslow efron {
            gather small_`ties' `ties'
            gather strata_`ties' `ties' strata(s)
        }
        set obs 60
        replace x = rnormal() if T == .
        replace z = 1 if z == .
        replace s = 1 if s == .
        replace T0 = 0 if T == .
        replace fail = 0 if T == .
        replace T = runiform() if T == .
        qui stset T, failure(fail) time0(T0)
        foreach ties in breslow efron {
            gather small2_`ties' `ties'
            gather strata2_`ties' `ties' strata(s)
            assert mreldif(small_`ties', small2_`ties') < 1e-7
            assert mreldif(strata_`ties', strata2_`ties') < 1e-7
        }
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}

/// Seconds here, but minutes if every step scans all records again for each distinct failure time.
#[test]
fn tests_and_curves_after_stcox_handle_many_distinct_failure_times() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path().to_path_buf());
    s.run_script(
        r#"
        clear
        set seed 12
        set obs 15000
        gen double x = rnormal()
        gen double T = 5 * -ln(runiform()) * exp(-.5*x)
        gen byte fail = runiform() < .7
        qui stset T, failure(fail)
        qui stcox x
        scalar v = _se[x]^2
        predict double r, schoenfeld
        predict double S, basesurv
        predict double H, basechazard

        // The test is the covariance of the residuals with the time.
        gen double g = ln(_t) if _d
        qui correlate r g, covariance
        scalar chi2 = (r(cov_12) * (r(N) - 1))^2 * v * r(N) / (r(Var_2) * (r(N) - 1))
        qui estat phtest, log
        assert reldif(r(chi2), chi2) < 1e-8
        qui estat phtest, km detail
        assert r(df) == 1 & reldif(el(r(phtest), 1, 2), r(chi2)) < 1e-8

        // At x = 0 the curves are the baseline.
        sort _t
        foreach what in survival cumhaz {
            qui stcurve, `what' at(x=0) outfile(`what', replace) nodraw
        }
        qui stcurve, hazard nodraw
        rename _t t
        qui merge 1:1 _n using survival, nogenerate
        assert reldif(S, surv1) < 1e-6
        drop _t
        qui merge 1:1 _n using cumhaz, nogenerate
        assert reldif(H, cumha1) < 1e-6
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}

/// All records of one level fail before the others. The level then holds all weight but 1e-20 of
/// it, and its residuals are 0, not a rounding error of 1e-16.
#[test]
fn residuals_of_a_level_that_fails_first_are_zero() {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(
        r#"
        clear
        set seed 3
        set obs 400
        gen byte first = _n <= 150
        gen double x = rnormal()
        gen double T = cond(first, runiform(), 1 + runiform())
        gen byte fail = first | runiform() < .7
        qui stset T, failure(fail)
        qui stcox i.first x
        assert _b[1.first] > 30
        predict double r*, schoenfeld
        assert r2 == 0 if first
        // Only the last of them is alone at the end of its level.
        qui count if abs(r3) > 1e-6 & first
        assert r(N) == 149
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}

/// Relative hazards of `exp(695)` are finite, but their products with twice the digits are not.
#[test]
fn tests_and_curves_after_stcox_survive_huge_relative_hazards() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path().to_path_buf());
    s.run_script(
        r#"
        capture program drop fit
        program fit
            args mean chi2 options
            clear
            set seed 720
            set obs 80
            gen double z = rnormal()
            gen double x = `mean' + 0.01*z
            gen double T = 5 * -ln(runiform()) * exp(-1.0*z)
            gen byte fail = runiform() < 0.8
            gen double T0 = cond(_n > 40, T*0.2, 0)
            qui stset T, failure(fail) `options'
            qui stcox x
            qui summarize x
            assert inrange(_b[x] * r(max), 690, 700)
            qui estat phtest
            assert r(df) == 1 & reldif(r(chi2), `chi2') < 1e-8
            qui stcurve, survival outfile(curve, replace) nodraw
        end
        // From Stata 19.5.
        fit 8.45 .016631680103354
        fit 9.93 .0403412276837862 time0(T0)
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
