//! Clean-room synthetic parity tests for `nl` with `version 19` (N) and `version 14` (O),
//! which are two estimators.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn wave2c_m29_parity() {
    let case = DiffCase::new("wave2c_m29_nl", format!("{DATA}{COMMANDS}"))
        .require_matrices("FN FO AN AO CN CO LAST".split(' '))
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m29 parity failed: {e:?}"));
}

/// `fitit` stores the results of a fit, `after` those of a command after it, `digest` a checksum.
const DATA: &str = r#"
clear all
set seed 2029
set obs 80
generate int t = 2 * _n
tsset t, delta(2)
foreach v in z w x {
    generate double `v' = rnormal()
}
generate double c = exp(.2 + .3 * z) + .1 * w
generate double q = 2 * exp(-exp(1 - .8 * z)) + .1 * x
generate double xm = x if !inrange(_n, 5, 9)
generate byte g = 1 + mod(_n, 4)
generate byte f = 1 + mod(_n, 3)
generate int id = ceil(_n / 8)
generate str1 s = "a"
scalar half = .5
matrix start = (.2, .3)
matrix colnames start = b:_cons a:_cons
matrix slash = start
matrix colnames slash = /b /a
matrix under = (.1, .2, .3, .7, .8, .9)
matrix colnames under = _x:z _x:w _x:_cons __x:z __x:w __x:_cons
program digest
    args into row column text
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix `into'[`row', `column'] = digest
end
program fitit
    gettoken into 0 : 0
    gettoken row 0 : 0
    ereturn clear
    capture nl `0'
    matrix `into'[`row', 1] = _rc
    if "`e(cmd)'" != "nl" exit
    mata: k = 1::cols(st_matrix("e(b)"))
    mata: st_matrix("all", (st_matrix("e(b)") * k, k' * st_matrix("e(V)") * k))
    matrix `into'[`row', 2] = (all, e(rss), e(tss), e(ll), e(dev), e(r2_a), e(msr))
    digest `into' `row' 10 "`e(N)'|`e(ic)'|`e(cj)'|`e(df_m)'|`e(df_r)'|`e(df_t)'|`e(rank)'|`e(converged)'|`e(k_aux)'|`e(k_eq)'|`e(sum_w)'|`e(N_clust)'|`: colnames e(b)'|`: coleq e(b)'|`e(params)'|`e(sexp)'|`e(expr_xb)'|`e(rhs)'|`e(covariates)'|`e(vce)'|`e(vcetype)'|`e(clustvar)'|`e(hac_kernel)'|`e(hac_lag)'|`e(wtype)'|`e(wexp)'|`e(type)'|`e(title)'"
    capture matrix `into'[`row', 11] = trace(e(V_modelbased))
end
program after
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture drop P*
    return clear
    capture `0'
    matrix `into'[`row', 1] = _rc
    capture unab all : P*
    if !_rc {
        quietly summarize `all'
        matrix `into'[`row', 2] = (r(N), r(mean), r(sd))
        digest `into' `row' 5 "`all'|`: type `all''|`: variable label `all''"
        exit
    }
    capture confirm matrix r(table)
    if !_rc matrix `into'[`row', 2] = trace(r(table) * r(table)')
    matrix `into'[`row', 3] = (r(F), r(estimate))
end
"#;

const COMMANDS: &str = r#"
local e "(c = exp({a} + {b} * z))"
local l "(c = {k} + {a} * z)"
foreach m in N O {
    version `=cond("`m'" == "N", 19.5, 14)'
    matrix F`m' = J(38, 11, .z)
    matrix A`m' = J(16, 5, .z)
    matrix C`m' = J(33, 1, .z)
    local row 0
    foreach c in "`e'" "`l'" "(c = exp({xb: z w}))" "(c = {k=1} + exp({xb: z w}))" "(q = {b1=2} * exp(-exp({b2=1} - {b3=1} * z)))" "(c = {a=1} + {b=half} * z + {d} * 0)" "`e' [fw=f]" "`e' [aw=f]" "`l' [aw=f]" "`l' [iw=f/2]" "`l' [pw=f], noconstant" "`l' [aw=f], noconstant" "`e', robust" "`l' [fw=f], robust" "`l' [iw=f], vce(robust)" "`e', vce(cluster id)" "`l' [pw=f], cluster(id)" "`l', vce(hc2)" "`l' [aw=f], vce(hc3)" "`l' [fw=f], vce(hc2)" "`l' [pw=f], vce(hc2)" "`l' if mod(_n, 3), vce(hac nwest 2)" "`e', vce(hac gallant 90)" "`e' if z > -1 in 3/70, title(One) variables(xm)" "`e', initial(a .1 b half)" "`e', initial(start)" "`e', iterate(2)" "`e', iterate(0) initial(a .2 b .3)" "`l', eps(1e-3) hasconstant(a)" "(c = {xb: z w} * x + {yb: z w} * w)" "(c = {xb: w z} * {k=1}), iterate(3)" "(c = {k} + {a} * L.z + {d} * (g == 2)) in 2/80" "(q = {k=1} + 2 ^ {xb: z, xb noconstant})" "(c = exp({a} + {b} * z) + {d} * 0) [aw=f], iterate(1)" "`e', initial(slash) iterate(1)" "`l', eps(0)" "`l', tolerance(0)" {
        fitit F`m' `++row' `c'
    }
    quietly nl (c = {a} * exp({b} * z)) if t < 120, initial(a 1) vce(robust)
    local row 0
    foreach c in "nl" "nl, level(90)" "predict P" "predict double P if g > 1, residuals" "predict double P in 50/80, yhat" "predict P1 P2" "predict P, stdp" "predict P, xb" "test _b[/a] = 1" "test _b[/a] = _b[/b]" "lincom _b[/a] - 1" "nlcom _b[/b] / _b[/a]" {
        after A`m' `++row' `c'
    }
    estimates store E
    quietly nl (c = exp({xb: z w} + {b} * L.w)) in 2/80
    after A`m' `++row' predict double P
    quietly estimates restore E
    after A`m' `++row' predict double P, r
    rename c d
    after A`m' `++row' predict double P
    after A`m' `++row' predict double P, r
    rename d c
    local row 0
    foreach c in "c = {a} + {b} * z" "(c = z)" ", robust" "(L.c = {a})" "(s = {a})" "(nosuch = {a})" "(c = {a} + {b} * nosuch)" "(c = {} + z)" "(c = {xb: z*} + {k})" "(c = {xb: i.g})" "(c = {xb: L.z})" "(c = {a} * ln(z))" "`l' if z > 9" "`l' in 1/1" "(c = {a} * z) in 1/1" "`l' garbage" "`l', nosuch" "`l', noheader" "`l', vce(ols)" "`l', vce(robust) robust" "`l' [aw=f], vce(cluster id)" "`l' [fw=f], vce(hac nwest 2)" "`l' [pw=f], vce(hc3)" "`l' [iw=f], cluster(id)" "`l' [fw=z]" "(c = {a=half*2} + {b} * z)" "`l', initial(a 1 k)" "`l', initial(b 1)" "`l', initial(nosuch)" "`l', hasconstant(b)" "`l', iterate(1)" "`l', iterate(1.5)" "`l', cluster(nosuch)" {
        capture nl `c'
        matrix C`m'[`++row', 1] = _rc
    }
}
set maxiter 0
version 19.5: fitit FN 38 `l'
version 14: fitit FO 38 `l'
set maxiter 300
version 19.5
matrix LAST = J(6, 5, .z)
local row 0
local two "(c = exp({p:a} + {p:b} * z) + {r:a} * w)"
foreach c in "(c = {xb: i.g, noconstant} + {a} * z), tolerance(0)" "(c = {xb: o.w z, noconstant}), eps(0)" "(c = {k} + {xb: i.g, noconstant}) [aw=f], tolerance(0)" "`two', initial(/a .2 /b .3)" "`two', initial(slash) iterate(0)" "(c = exp({__x: z w}) + {_x: z w}), initial(under) iterate(0)" {
    ereturn clear
    capture nl `c'
    matrix LAST[`++row', 1] = (_rc, e(rss), e(df_m), e(r2_a), e(tss))
}
"#;

/// What is not implemented stops, and leaves the results of the last model.
#[test]
fn wave2c_m29_refusals() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(DATA).unwrap();
    session.run_script("nl (c = {k} + {a} * z)").unwrap();
    for command in [
        "nl exp3: c z",
        "nl mine @ c z, parameters(a b)",
        "nl (c = {k} + {a} * z), vce(jackknife)",
        "nl (c = {k} + {a} * z), vce(hac anderson 2)",
        "nl (c = {k} + {a} * z), lnlsq(0)",
        "nl (c = {k} + {a} * z), hc3",
        "nl (c = {xb: z w} + {xb: z} * x)",
        "nl (c = {k} + {a} * sum(z))",
        "nl (c = {k} + {a} * z) [iw=1 / 80]",
        "version 14: nl (c = {k} + {a} * z[_n - 1]) if t > 1",
        "predict P, scores",
        "margins, dydx(z)",
    ] {
        let wrong = session.run_script(command).unwrap_err();
        assert_eq!(wrong.rc(), 199, "{command}: {wrong:?}");
        let last = session.e_returns().get_macro("cmdline");
        assert_eq!(last, Some("nl (c = {k} + {a} * z)"), "{command}");
    }
}
