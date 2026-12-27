//! Offline pure-Rust regression tests for kernel/runtime/graphics capabilities added to achieve
//! 100% unmodified parity across Michael Stepner's Stata software suite + `binscatter2`.

use rustata_kernel::session::{StataScalar, StataSession};

fn scalar_f64(session: &StataSession, name: &str) -> f64 {
    match session.scalar(name) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("expected finite scalar `{name}`, got {other:?}"),
    }
}

#[test]
fn aie124_parsewt_rcof_program_list_and_novarabbrev() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(1).unwrap();
    s.eval(
        r#"
        clear
        set obs 5
        gen double x = _n
        gen double w = _n + 1

        _parsewt "aweight fweight pweight" q = x [aw=w], nq(4)
        local wt1 `"`s(weight)'"'
        local cmd1 `"`s(newcmd)'"'
        assert `"`wt1'"' == "[aweight= w]"
        assert strpos(`"`cmd1'"', "nq(4)") > 0

        _parsewt "aweight fweight" q = x [w=w], nq(4)
        assert `"`s(weight)'"' == "[aweight= w]"

        _parsewt "aweight fweight" q = x, nq(4)
        assert `"`s(weight)'"' == ""

        rcof `"_parsewt "aweight fweight" q = x [pw=w], nq(4)"' == 101
        rcof `"_parsewt "aweight fweight" q = x [aw=nosuch], nq(4)"' == 111
        rcof "display 1" == 0
        rcof "error 198" == 198
        rcof "error 198" != 0
        capture rcof "display 1" == 198
        scalar rcof_fail = _rc

        program define _stepner_demo
            display "hi"
        end
        capture program list _stepner_demo
        scalar prog_found = _rc
        rcof "program list _stepner_missing" == 111

        gen double long_var_name = _n
        novarabbrev capture confirm variable long_var
        scalar novar_rc = _rc
        varabbrev capture confirm variable long_var
        scalar var_rc = _rc
        assert c(varabbrev) == "on"
    "#,
    )
    .unwrap();
    assert_eq!(scalar_f64(&s, "rcof_fail"), 9.0);
    assert_eq!(scalar_f64(&s, "prog_found"), 0.0);
    assert_eq!(scalar_f64(&s, "novar_rc"), 111.0);
    assert_eq!(scalar_f64(&s, "var_rc"), 0.0);
}

#[test]
fn aie124_if_else_trailing_prefixes_and_syntax_glued_exp_and_typed_options() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(1).unwrap();
    s.eval(
        r#"
        clear
        set obs 10
        gen double x = _n
        gen str4 st = "abc"

        scalar hit = 0
        if (1 == 1) quietly {
            scalar hit = 10
            display "suppressed"
        }
        else quietly {
            scalar hit = 99
        }
        if (0 == 1) quietly {
            scalar hit = 50
        }
        else quietly {
            scalar hit = hit + 5
        }

        program define _my_glued_cmd, rclass
            syntax newvarname=/exp [if] [in], [CASEvar(varname numeric) CUTs(numlist ascending >0) OPTv(varname numeric)]
            gen double `varlist' = `exp' `if' `in'
            return local case "`casevar'"
            return local cuts "`cuts'"
            return local optv "`optv'"
        end

        _my_glued_cmd y = x * 2, casevar(x) cuts(1 3 5) optv()
        scalar y5 = y[5]
        assert "`r(case)'" == "x"
        assert "`r(optv)'" == ""

        rcof "_my_glued_cmd y2 = x, casevar(st)" == 109
        rcof "_my_glued_cmd y3 = x, cuts(5 3 1)" == 124
        rcof "_my_glued_cmd y4 = x, cuts(0 2)" == 125
    "#,
    )
    .unwrap();
    assert_eq!(scalar_f64(&s, "hit"), 15.0);
    assert_eq!(scalar_f64(&s, "y5"), 10.0);
}

#[test]
fn aie124_weighted_ts_correlate_pctile_legacy_merge_nested_matrix_and_scatteri() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = StataSession::new(dir.path());
    s.set_processors(1).unwrap();
    s.eval(
        r#"
        clear
        set obs 10
        gen int t = _n
        tsset t
        gen double x = _n + sin(_n)
        gen double w = mod(_n, 3) + 1
        corr x f1.x [aw=w + f1.w], cov
        scalar c_n = r(N)
        scalar c_cov12 = r(cov_12)
        scalar c_v1 = r(Var_1)
        rcof "corr x f1.x [iw=w]" == 101
        rcof "corr x f1.x [pw=w]" == 101

        _pctile x [aw=w], nq(4)
        scalar p_aw1 = r(r1)
        _pctile x, nq(4) altdef
        scalar p_alt1 = r(r1)
        rcof "_pctile x [aw=w], nq(4) altdef" == 198

        matrix idx = (2 \ 4)
        matrix dest = J(5, 1, 0)
        matrix dest[idx[2,1], 1] = 77
        scalar m_val = dest[4, 1]

        twoway scatteri 1 2 3 4 5 6, title("Immediate")
        graph export "sc.svg", replace
        scalar sc_ok = fileexists("sc.svg")

        * Legacy Stata 9/10 merge syntax
        clear
        set obs 3
        gen long id = _n
        gen double u = id * 10
        sort id
        save "u.dta", replace
        clear
        set obs 4
        gen long id = cond(_n <= 2, 1, _n)
        sort id
        merge id using "u.dta"
        scalar lm_n = _N
        scalar lm_u2 = u[2]
        scalar lm_m5 = _merge[5]
    "#,
    )
    .unwrap();
    assert_eq!(scalar_f64(&s, "c_n"), 9.0);
    assert!((scalar_f64(&s, "c_cov12") - 7.812369834095).abs() < 1e-10);
    assert!((scalar_f64(&s, "c_v1") - 7.987884357496).abs() < 1e-10);
    assert!(scalar_f64(&s, "p_aw1").is_finite());
    assert!(scalar_f64(&s, "p_alt1").is_finite());
    assert_eq!(scalar_f64(&s, "m_val"), 77.0);
    assert_eq!(scalar_f64(&s, "sc_ok"), 1.0);
    assert_eq!(scalar_f64(&s, "lm_n"), 5.0);
    assert_eq!(scalar_f64(&s, "lm_u2"), 10.0);
    assert_eq!(scalar_f64(&s, "lm_m5"), 2.0);
    let svg = std::fs::read_to_string(dir.path().join("sc.svg")).unwrap();
    assert!(svg.contains("<svg") && svg.contains("<circle"));
}
