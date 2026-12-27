//! `stcox` and its predictions with one failure time per record: seconds here, but minutes if every
//! step scans all records again for each distinct failure time.

use rustata_kernel::session::StataSession;

#[test]
fn stcox_handles_many_distinct_failure_times() {
    let mut s = StataSession::new(std::env::temp_dir());
    s.run_script(
        r#"
        clear
        set seed 12
        set obs 15000
        gen long id = _n
        gen double x = rnormal()
        gen byte z = runiform() < .4
        gen double T = 5 * -ln(runiform()) * exp(-.5*x + .3*z)
        gen byte fail = runiform() < .7
        qui stset T, failure(fail) id(id)
        qui stcox x z, vce(robust)
        assert e(converged) == 1 & e(N) == 15000
        scalar b = _b[x]
        scalar se = _se[x]
        scalar ll = e(ll)
        assert abs(b - .5) < .05
        predict double m, mgale
        predict double h, basechazard
        predict double sx sz, schoenfeld
        qui summarize m
        assert abs(r(mean)) < 1e-9
        qui summarize sx
        assert abs(r(mean)) < 1e-9

        // Every subject in two records: the second one enters late, the risk sets are the same.
        expand 2
        bysort id: gen byte part = _n
        replace T = T * (.2 + .6 * mod(id * .618, 1)) if part == 1
        replace fail = 0 if part == 1
        drop m h sx sz
        qui stset T, failure(fail) id(id)
        qui stcox x z, vce(robust)
        assert e(N) == 30000 & e(N_sub) == 15000
        assert reldif(_b[x], b) < 1e-9 & reldif(_se[x], se) < 1e-9 & reldif(e(ll), ll) < 1e-11

        // Ties: every failure time shared by about 13 records.
        qui replace T = ceil(T * 40) / 40 + (part == 2) * .025
        qui stset T, failure(fail) id(id)
        qui stcox x z, efron
        assert e(converged) == 1 & abs(_b[x] - .5) < .05
    "#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
}
