//! Clean-room synthetic parity tests for `gmm`: estimates, variances and `e()` of
//! linear and nonlinear equations, weights, several equations, weight matrices, `derivative()`,
//! starting values, `predict`, tests, replay, and return codes; `deriv()` with bounds of the user.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn wave2c_m28_parity() {
    for (name, script, matrices) in [
        ("linear", LINEAR, "GL GL_init GL_W GL_S GL_V_modelbased"),
        ("nonlinear", NONLINEAR, "GN"),
        ("after", AFTER, "PG AG EG"),
        ("codes", CODES, "CG DG"),
    ] {
        let case = DiffCase::new(format!("wave2c_m28_{name}"), format!("{DATA}{script}"))
            .require_matrices(matrices.split(' '))
            .tolerances(1e-7, 1e-6);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("wave2c_m28 parity failed for {}: {e:?}", case.case_id));
    }
}

/// `x` is endogenous in `y`, with the instruments `z` and `z2`. `n` is a count, `d` is 0 or 1, and
/// `xm` has missing values. `fitit MATRIX ROW COMMAND` stores the results of a fit, `code MATRIX ROW
/// COMMAND` the return code, and `digest MATRIX ROW COLUMN TEXT` a checksum.
const DATA: &str = r#"
clear all
set seed 2028
set obs 160
generate int t = 100 + _n
tsset t
foreach v in z z2 w e {
    generate double `v' = rnormal()
}
generate double x = .6 * z + .3 * z2 + .5 * e
generate double y = 1 + .5 * x + .2 * w + e
generate double c = exp(.2 + .3 * z) + .5 * rnormal()
generate double n = max(0, floor(exp(.3 + .4 * z + .2 * w) + abs(e)))
generate double p = exp(.2 * x + .1 * w + .1 * e)
generate byte d = .4 + z + w + e > 0
generate byte g = 1 + mod(_n, 4)
generate byte f = 1 + mod(_n, 3)
generate int id = ceil(_n / 8)
generate byte era = ceil(_n / 40)
generate double xm = x
replace xm = . in 5/9
generate double x2 = 2 * x
generate str1 letter = "a"
program digest
    args into row column text
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix `into'[`row', `column'] = digest
end
program fitit
    gettoken into 0 : 0
    gettoken row 0 : 0
    ereturn clear
    capture gmm `0'
    matrix `into'[`row', 1] = _rc
    if _rc exit
    local j 1
    foreach e in N rank converged ic J J_df Q Q_criterion n_moments {
        local ++j
        matrix `into'[`row', `j'] = e(`e')
    }
    quietly count if e(sample)
    digest `into' `row' 11 "`r(N)'|`e(k)'|`e(k_1)'|`e(k_2)'|`e(k_eq)'|`e(k_eq_model)'|`e(k_aux)'|`e(n_eq)'|`e(N_clust)'|`e(has_xtinst)'|`e(type)'"
    matrix b = e(b)
    matrix V = e(V)
    forvalues i = 1/`=min(3, colsof(b))' {
        matrix `into'[`row', 11 + `i'] = b[1, `i']
        matrix `into'[`row', 14 + `i'] = V[`i', `i']
    }
    mata: k = 1::cols(st_matrix("b"))
    mata: st_matrix("all", (st_matrix("b") * k, k' * st_matrix("V") * k))
    matrix `into'[`row', 18] = all
    local names : colfullnames b
    digest `into' `row' 20 "`names'|`e(params)'|`e(params_1)'|`e(params_2)'|`e(eqnames)'"
    digest `into' `row' 21 "`e(sexp_1)'|`e(sexp_2)'|`e(inst_1)'|`e(inst_2)'|`e(title)'"
    digest `into' `row' 22 "`e(vce)'|`e(vcetype)'|`e(clustvar)'|`e(wmatrix)'|`e(winit)'|`e(winitname)'|`e(estimator)'|`e(technique)'|`e(wtype)'|`e(wexp)'"
    capture matrix `into'[`row', 23] = trace(e(V_modelbased))
end
program code
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
end
"#;

const LINEAR: &str = r#"
matrix WU = (2, .1, 0, 0 \ .1, 1, 0, 0 \ 0, 0, 1, 0 \ 0, 0, 0, 3)
matrix I0 = (1, 2, 3)
matrix GL = J(63, 23, .z)
local iv "instruments(z z2 w)"
local m "(y - {xb:x w _cons})"
local s "(one: y - {xb:x w _cons}) (c - {a} - {xb:}), `iv' winitial(unadjusted, independent)"
local row 0
foreach c in "(y - {b1}*x - {b0}), inst(z)" "(y - { b1 = 1e-1 }*x - {b0=1+1}), inst(z z2)" "(y - {xb:x w} - {b0}), `iv' twostep" "(y - {xb:x} - {b0}), inst(z z2) igmm" "`m', `iv' onestep" "`m', `iv' igmm" "`m', `iv' vce(unadjusted)" "`m', `iv' wmatrix(unadjusted) vce(robust)" "`m', `iv' wmat(robust) vce(un)" "`m', `iv' onestep vce(unadj)" "`m', `iv' vce(cluster id)" "`m', `iv' wmatrix(cluster id) vce(robust)" "`m', `iv' vce(cluster id) onestep winitial(identity)" "`m', `iv' winitial(identity) vce(unadjusted) onestep" "`m', `iv' winitial(WU) onestep" "`m', `iv' winitial(WU)" "`m', `iv' wmatrix(hac bartlett 3)" "`m', `iv' wmatrix(hac nw 2) vce(robust)" "`m', `iv' onestep vce(hac parzen 4)" "`m', `iv' wmatrix(hac bartlett)" "`m' [fw=g], `iv'" "`m' [aw=p], `iv'" "`m' [pw=p], `iv' vce(cluster id)" "`m' [iw=p], `iv' onestep" "`m' [w=p], `iv' vce(unadjusted)" "`m' [aw=g], `iv' igmm" "`m' if g > 1 in 5/150, `iv'" "(y - {xb:xm w _cons}), `iv'" "(y - {xb:i.g x _cons}), inst(i.g z z2)" "(y - {xb:ibn.g x}), inst(ibn.g z, noconstant)" "(y - {xb:i.f##c.x _cons}), inst(i.f##c.z z2)" "(y - {xb:x x2 _cons}), inst(z z2 w)" "(D.y - {rho}*LD.y - {xb:D.x _cons}), inst(L2.y L3.y D.x)" "(y - {b}*y[_n-1] - {a}), inst(L2.y z)" "(y - {xb:L.x x D.w _cons}), inst(L.x z D.w z2)" "(y - {xb:x _cons} - {xb:x}*w), inst(z w z2)" "`s'" "`s' wmatrix(robust, independent)" "`s' wmatrix(unadjusted, independent)" "`s' onestep vce(robust, independent)" "`s' igmm vce(unadjusted)" "(y - {xb:x _cons}) (c - {a}), inst(z) inst(2: z2, nocons) winitial(identity)" "(one: y - {xb:x _cons}) (c - {a}), inst(one 2: z z2) winit(identity) wmat(unadj)" "(y - {b1}*x - {b0}) (y - {b1}), inst(z) onestep" "(y - {m}) ((y - {m})^2 - {v}), winitial(identity) onestep" "`m', `iv' from(xb:x 1 xb:_cons 3) title(My title)" "`m', `iv' from(I0) level(90) nolog" "(y - {b}*ln(z) - {a}), inst(z)" "(y - {b0})" "(y - {b0}), inst(z z)" "(y - {xb:x _cons}), inst(z z2, noconstant)" "(1e4*y - {xb:x w _cons}), `iv'" "`m', `iv' conv_maxiter(0)" "`m', `iv' igmm igmmiterate(2)" "`m', `iv' igmm igmmeps(1e-12)" "(y - {xb:x w i.f _cons}), inst(z w i.f) vce(cluster era)" "(y - {xb:x w i.f _cons}), inst(z w z2 i.f) wmatrix(robust) vce(cluster era)" "(y - {xb:x w i.f _cons}), inst(z w z2 i.f) wmatrix(cluster era)" "(y - {xb:x x2 _cons}), `iv' from(I0)" "(n - exp({xb:o.x z _cons})), `iv' from(I0)" "(y - {xb:x _cons}) (0*w - {xz:z _cons}), inst(z) winit(unadj, indep)" {
    fitit GL `++row' `c'
}
quietly gmm (one: y - {xb:x w _cons}) (c - {a} - {xz:i.f}), instruments(one: z z2 w) instruments(2: z i.f) winitial(unadjusted, independent)
foreach e in init W S V_modelbased {
    matrix GL_`e' = e(`e')
}
quietly replace t = 2 * t
quietly tsset t, delta(2)
fitit GL `++row' `m', `iv' wmatrix(hac bartlett 3)
fitit GL `++row' `m', `iv' vce(hac parzen 5) onestep
"#;

const NONLINEAR: &str = r#"
matrix GN = J(30, 23, .z)
local e "(n - exp({xb:z w _cons}))"
local ces "(p - {a=1}*({s=.5}*exp(x/3)^{r=.5} + (1-{s})*exp(w/3)^{r})^(1/{r})), inst(z w z2 x)"
local row 0
foreach c in "`e', inst(z w)" "`e', inst(z w z2) onestep" "`e', inst(z w z2)" "`e', inst(z w z2) igmm" "`e', inst(z w z2) igmm igmmiterate(1)" "`e', inst(z w z2) igmm igmmweps(1e-3)" "`e', inst(z w z2) vce(unadjusted)" "`e' [pw=p], inst(z w z2) vce(cluster id)" "`e' [fw=f], inst(z w z2)" "`e', inst(z w z2) deriv(/xb = -exp({xb:}))" "`e', inst(z w z2) conv_maxiter(2)" "`e', inst(z w z2) conv_ptol(1e-3) conv_vtol(1e-3)" "`e', inst(z w z2) winitial(identity)" "(n/exp({xb:x w _cons}) - 1), inst(z w z2)" "(n - exp({xb:x w} + {b0})), inst(z w z2) deriv(/xb = -exp({xb:}+{b0})) deriv(/b0 = -exp({xb:}+{b0}))" "(d - normal({xb:z w _cons})), inst(z w z2)" "(d - invlogit({xb:z w _cons})), inst(z w z2) onestep" "((d - normal({xb:z w _cons}))*normalden({xb:})/(normal({xb:})*normal(-{xb:}))), inst(z w)" "(p - {a=1}*exp(x/3)^{g=.5}), inst(z w x)" "`ces'" "`ces' onestep" "({b=.9}*(1+x/50)*p^(-{g=1}) - 1), inst(z w) igmm" "(y - {b1}*x - {b0}) (two: c - exp({c0} + {c1}*z)), inst(z z2) winit(unadj, indep)" "(y - {b1}*x - {b0}) (two: c - exp({c0} + {c1}*z)), inst(z z2) winit(unadj, indep) deriv(1/b1 = -x) deriv(/b0 = -1) deriv(two/c0 = -exp({c0}+{c1}*z)) deriv(2/c1 = -z*exp({c0}+{c1}*z))" "(y - {b1}*x - {b0}) (c - exp({c0} + {b1}*z)), inst(z z2) winit(identity) vce(cluster id)" "(y - {m=1}) ((y - {m})^2 - {v=2}) (((y - {m})^3)/{v}^1.5 - {s}), winitial(identity) onestep" "(c - exp({xb:z} + {b0=1})), inst(z z2, noconstant) wmatrix(unadjusted) vce(robust)" "(y - 2^{xb:z}), inst(z) from(xb:z .3)" "(y - 5/{b=2}*x), inst(z)" "(cond(y > {b}*z, y, z) - {a}), inst(z z2)" {
    fitit GN `++row' `c'
}
"#;

const AFTER: &str = r#"
program guess
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture drop P*
    capture predict `0'
    matrix `into'[`row', 1] = _rc
    if _rc exit
    unab all : P*
    local last : word count `all'
    local last : word `last' of `all'
    quietly summarize `last'
    matrix `into'[`row', 2] = (r(N), r(mean), r(sd), `last'[1])
    local label : variable label `last'
    digest `into' `row' 6 "`all'|`: type `last''|`label'"
end
program after
    gettoken into 0 : 0
    gettoken row 0 : 0
    return clear
    capture `0'
    matrix `into'[`row', 1] = _rc
    local j 1
    foreach r in chi2 p df drop estimate se J J_df J_p {
        local ++j
        capture matrix `into'[`row', `j'] = r(`r')
    }
end
matrix PG = J(68, 6, .z)
matrix AG = J(38, 10, .z)
local row 0
local at 0
foreach c in "(y - {xb:xm w _cons}) if t < 240, instruments(z z2 w)" "(y - {b1}*x - {xb:w _cons}), instruments(z z2 w) onestep winitial(identity)" "(one: y - {xb:L.x w _cons}) (n - exp({eq:z i.f} + {b1})), instruments(z z2 w i.f) winitial(unadjusted, independent)" {
    quietly gmm `c'
    foreach o in "double P" "P, xb" "double P, residuals" "double P in 1/150 if g > 1, resid" "P*" "double P*, residuals" "double P1 P2, r" "P, equation(#1)" "double P, equation(#2)" "P, equation(xb)" "P, eq(eq)" "P, equation(#9)" "double P, residuals equation(#1)" "P, residuals equation(#2)" "P, residuals equation(one)" "P, residuals equation(2)" "P, residuals equation(nosuch)" "P, stdp" "P, xb residuals" "P*, xb" "P1 P2 P3" "P1 P2 P3, residuals" {
        guess PG `++row' `o'
    }
    foreach o in "estat overid" "test x" "test [xb]w = 0.5" "test _b[/b1] = 0.5" "testparm *" "lincom [xb]w - 1" "nlcom exp(_b[b1:_cons])" "nlcom _b[/b0]^2" "gmm, level(90)" "gmm" "gmm, onestep" "estimates replay" {
        after AG `++at' `o'
    }
}
quietly gmm (y - {b1}*x - {b0}), instruments(z z2) onestep
after AG `++at' estat overid
quietly gmm (y - {b1}*x - {b0}), instruments(z)
after AG `++at' estat overid
quietly bootstrap _b, reps(2) seed(1): gmm (y - {b1}*x - {b0}), instruments(z)
guess PG `++row' double P, residuals
quietly gmm (y - {xb:x xm w _cons}), instruments(z z2 w)
guess PG `++row' double P, residuals

program poster, eclass
    args b V
    ereturn post `b' `V'
end
matrix EG = J(50, 6, .z)
local row 0
quietly gmm (y - {xb:x w _cons}) (c - {xc:z _cons} - {a}*w), instruments(z z2 w) winitial(identity)
matrix b = e(b)
matrix V = e(V)
poster b V
foreach o in "double P" "double P, xb" "double P, eq(#1)" "double P in 1/50 if x > 0, eq(#2)" "P, eq(xc) xb" "P, eq(xc) stdp" "P, equation(a)" "double P, stdp eq(#3)" "P, eq()" "P, eq(#4)" "P, eq(nosuch)" "P, eq(#1, #2)" "P, eq(#1) eq(#2)" "P, eq(#1) xb stdp" "P, stdp" {
    guess EG `++row' `o'
}
matrix b = (1.5, 2.5)
matrix V = (.01, .002 \ .002, .04)
matrix colnames b = /:a /:b
matrix colnames V = /:a /:b
matrix rownames V = /:a /:b
poster b V
foreach o in "double P" "double P, stdp" "double P, stdp eq(#2)" {
    guess EG `++row' `o'
}
foreach c in "probit d w z" "poisson n w i.f, exposure(p)" "nbreg n w z" "tobit y x w, ll(0)" {
    quietly `c'
    foreach o in "double P" "double P, eq(#1)" "P if x > 0, xb equation(#1)" "double P, stdp eq()" "double P, eq(d)" "P, eq(#9)" "P, residuals eq(#1)" "P, eq(#1) nooffset" {
        guess EG `++row' `o'
    }
}
"#;

const CODES: &str = r#"
generate double zm = z
replace zm = . in 31/35
generate double neg = -1
generate double zero = 0
matrix W3 = I(3)
matrix I2 = (1, 2)
matrix CG = J(76, 1, .z)
local m "(y - {xb:x w _cons}), instruments(z z2 w)"
local e "(c - exp({b0} + {b1}*z)), inst(z z2)"
local row 0
foreach c in "(y - {b1:}*x - {b0}), inst(z)" "(y - {xb:x w _cons} - {xb:x w _cons}), inst(z w)" "(y - {xb:x w _cons} - {xb}), inst(z w)" "(y - {xb:x=2 w _cons}), inst(z w)" "(y - {1b}*x - {b0}), inst(z)" "(y - {b-1}*x - {b0}), inst(z)" "(y - {}*x - {b0}), inst(z)" "(y - {b1*x - {b0}), inst(z)" "(y - x), inst(z)" "(y - {b1}*x - {b0} + ), inst(z)" "(y - {b1}*nosuch - {b0}), inst(z)" "(y - {xb:nosuch}), inst(z)" "(y - {b1}*letter - {b0}), inst(z)" "(a b: y - {b1}*x - {b0}), inst(z)" "(q: y - {b1}*x) (q: y - {b0}), inst(z)" "(y - {b1}*x - {b0}" "`m' onestep twostep" "`m' onestep igmm" "`m' wmatrix(nosuch)" "`m' wmatrix(robust, nosuch)" "`m' vce(oim)" "`m' vce(ols)" "`m' vce(cluster nosuch)" "`m' robust" "`m' cluster(id)" "`m' winitial(nosuch)" "`m' winitial(W3)" "`m' from(nosuch 1)" "`m' from(xb:x)" "`m' from(I2)" "`m' level(5)" "`m' igmmiterate(2)" "`m' igmm igmmiterate(-1)" "`m' noheader" "`m' noconstant" "`m' eform" "`m' small" "`m' nosuchopt" "`m' wmatrix(robust, independent) vce(robust)" "`m' vce(cluster zm)" "(y - x^{b}), inst(z)" "(y - exp({b=800}*x)), inst(z)" "(y - ln({b=0}) - {a}), inst(z)" "(y - {xb:x w _cons}) if t < 0, inst(z z2 w)" "(y - {b0}), inst(z) inst(w)" "(y - {xb:x _cons}), inst(z, noconstant)" "(y - {xb:x _cons}), inst(z z2, foo)" "(y - {xb:x _cons}), inst(nosuch)" "(y - {xb:x w _cons}), inst(z)" "(y - {xb:x _cons}), inst(letter)" "(y - {xb:x _cons}), inst(z _cons)" "(y - {xb:x _cons}), inst(2: z)" "(y - {xb:x _cons}), inst(nosuch: z)" "(y - {xb:x _cons}) (c - {a}), inst(z)" "(y - {xb:x w _cons}) [fw=p], inst(z z2 w)" "(y - {xb:x w _cons}) [aw=neg], inst(z z2 w)" "(y - {xb:x w _cons}) [pw=zero], inst(z z2 w)" "(y - {xb:x w _cons}) [pw=g], inst(z z2 w) vce(unadjusted)" "(y - {xb:x w _cons}) nosuch, inst(z)" "(y - {xb:x w _cons}) [fw=g], inst(z z2 w) vce(hac nw 2)" "(y - {xb:x w _cons}) [pw=p], inst(z z2 w) wmatrix(hac nw 2)" "`m' wmatrix(cluster id) vce(cluster era)" "`m' wmatrix(cluster id) vce(cluster id)" "`e' deriv(/b0 = -exp({b0} + {b1}*z))" "`e' deriv(b0 = -exp({b0} + {b1}*z)) deriv(/b1 = -z)" "`e' deriv(/b0 = -1) deriv(/b1 = -z*exp({b0} + {b2}*z))" "`e' deriv(/b0 = -1) deriv(/b1 = -z) deriv(/b9 = 1)" "`e' deriv(/b0 = -1) deriv(/b1 = -z) deriv(/b1 = -z)" "`e' deriv(/b0 = ) deriv(/b1 = -z)" "`e' deriv(2/b0 = 1) deriv(/b1 = -z)" "`e' deriv(/b0 = -1) deriv(/b1 = -zm)" `"(y - {b0}*(letter != "a b")), inst(z)"' `"`m' from("xb:x 1")"' {
    code CG `++row' gmm `c'
}
ereturn clear
code CG `++row' gmm
code CG `++row' gmm, level(90)
quietly regress y x
code CG `++row' gmm
mata
void tiny(real rowvector p, real scalar v) v = 1 + 2e-6 * (p + p^3 / 1e6)
D = deriv_init()
deriv_init_evaluator(D, &tiny())
deriv_init_params(D, 0)
deriv_init_bounds(D, (1e-11, 1e-2))
st_matrix("DG", deriv(D, 1))
end
"#;

/// Forms that Stata has and Rustata does not estimate: an error, never other numbers.
#[test]
fn wave2c_m28_refusals() {
    let script = r#"
foreach c in "mine, nequations(1) parameters(b0) instruments(z)" "(y - {b0}), instruments(z) technique(nr)" "(y - {b0}), instruments(z) center" "(y - {b0}), instruments(z) quickderivatives" "(y - {b0}), instruments(z) variables(w)" "(y - {b0}), instruments(z) winitial(xt L)" "(y - {b0}), xtinstruments(y, lags(1/2))" "(y - {b0}), instruments(z) wmatrix(hac quadraticspectral 3)" "(sum(y) - {b0}), instruments(z)" "(y - {b0} - runiform()), instruments(z)" "(y - {b0}) [iw=p], instruments(z) vce(hac nw 2)" {
    capture gmm `c'
    assert _rc == 199
}
gmm (y - {b1}*x - {b0}), instruments(z z2)
capture predict s*, scores
assert _rc == 199
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{DATA}{script}"));
    result.expect("the refusals");
}
