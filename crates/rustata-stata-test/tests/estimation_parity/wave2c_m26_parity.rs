//! Clean-room synthetic parity tests for `xttobit` and `xtologit`: estimates, `e()`,
//! single steps of the optimizer, an effect that starts at 0 (`TS`), a likelihood that falls when
//! the nodes move (`OS`), `predict`, tests, replay, and return codes but for the forms that Rustata
//! refuses on purpose.

use std::sync::Mutex;

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn check(case_id: &str, script: &str, matrices: &str) {
    let case = DiffCase::new(case_id, format!("{DATA}{script}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    let _guard = live_engine_lock(&ENGINE_LOCK);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m26 parity failed for {}: {e:?}", case.case_id));
}

/// `y` is censored at 0, `yy` at 0 and 2, and `o` has four categories. The panels `id` have one to
/// five rows. `fitit MATRIX ROW COMMAND` stores the results of a fit, `guess MATRIX ROW OPTIONS` a
/// prediction, `code MATRIX ROW COMMAND` the return code and, where there is room, a test.
const DATA: &str = r#"
clear all
set seed 2026
set obs 300
generate int id = 1 + int((_n - 1) / 5)
generate int t = 1 + mod(_n - 1, 5)
generate double x = rnormal()
generate double z = rnormal() + .3 * x
generate double u0 = rnormal()
bysort id (t): generate double u = .9 * u0[1]
generate byte f = 1 + mod(_n, 3)
generate byte g = mod(id, 12)
generate byte post = t > 2
generate byte treat = mod(id, 2)
generate byte few = mod(id, 4)
generate byte did = post * treat
generate byte one = 1
generate double off = runiform() / 2
generate double y = max(.3 + .7 * x - .2 * z + .3 * did + u + rnormal(), 0)
generate double yy = min(y, 2)
generate double ly = ln(y + 7)
generate double r1 = runiform()
generate double latent = .8 * x - .3 * z + u + ln(r1 / (1 - r1))
generate byte o = (latent > -1) + (latent > .5) + (latent > 2)
generate double half = cond(o == 0, -1.5, o)
drop if id > 40 & t > 3 | id > 55 & t > 1
replace x = . in 7
xtset id t
program code
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
    if colsof(`into') == 4 matrix `into'[`row', 2] = (r(chi2), r(p), r(df))
end
program fitit
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
    if !inlist(_rc, 0, 430) exit
    local j 1
    foreach e in N N_g g_min g_avg g_max N_lc N_unc N_rc k k_eq k_autoCns rank df_m ic converged consonly noconstant N_clust n_quad k_cat ll ll_c chi2 p chi2_c p_c sigma_u sigma_e rho {
        local ++j
        capture matrix `into'[`row', `j'] = e(`e')
    }
    quietly count if e(sample)
    matrix `into'[`row', 31] = r(N)
    matrix b = e(b)
    matrix V = e(V)
    local last = colsof(b)
    forvalues i = 1/`=min(4, `last')' {
        matrix `into'[`row', 31 + `i'] = b[1, `i']
        matrix `into'[`row', 35 + `i'] = V[`i', `i']
    }
    matrix `into'[`row', 40] = (b[1, `last' - 1], b[1, `last'], V[`last', `last'], V[1, `last'])
end
program guess
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture drop P
    capture predict double P in 3/200, `0'
    matrix `into'[`row', 1] = _rc
    if _rc exit
    quietly summarize P
    matrix `into'[`row', 2] = (r(N), r(mean), r(sd), P[3])
    local label : variable label P
    matrix `into'[`row', 6] = strlen("`label'")
end
"#;

const TOBIT: &str = r#"
matrix TE = J(31, 43, .z)
local row 0
foreach c in "y x z, ll(0)" "y x z, ll" "y x z did, ll(0) offset(off)" "yy x z, ll(0) ul(2)" "yy x z, ll ul nolog" "yy x z, ul(2)" "yy x z" "yy x z, ll(.5) ul(1.5) intpoints(20)" "y x, ll(0) noconstant" "y, ll(0)" "y i.f x i.post##i.treat, ll(0)" "y did i.post##i.treat x, ll(0)" "y i.post##i.treat did x, ll(0)" "y x i.t L.z, ll(0)" "y c.x##c.z x one, ll(0)" "y c.x##i.f if f != 2, ll(0)" "y x z, ll(0) intmethod(ghermite)" "y x z, ll(0) intmethod(gh) quad(30)" "y x z, ll(0) iterate(0)" "y x z, ll(0) iterate(1)" "y x z, ll(0) iterate(2)" "y x z, ll(0) tolerance(1e-2) ltolerance(1e-2)" "y x z, ll(0) nrtolerance(1e-12)" "y x z, ll(0) difficult" "y x z in 11/90, ll(0) tobit re" "y x z if t > 1, ll(0)" "yy x, ll(-1.5) ul(9) level(90)" "y x z, ll(0) offset(off) noconstant" "yy x z, ll(0) ul(2) offset(off) iterate(0)" "ly x, ll" {
    quietly xtset id t
    fitit TE `++row' xttobit `c'
}
quietly bysort treat: xttobit y x, ll(0)
matrix TE[31, 1] = (e(N), e(ll))
sort id t
quietly xttobit yy x z, ll(0) ul(1.5) iterate(2)
matrix TG = e(gradient)
matrix TI = e(ilog)
matrix TT = J(6, 4, .z)
matrix TT[6, 1] = (strlen("`e(title)'`e(depvar)'`e(ivar)'"), strlen("`e(predict)'`e(marginsok)'"), strlen("`e(limit_l)'`e(limit_u)'`e(llopt)'`e(ulopt)'"), strlen("`e(chi2_ct)'`e(chi2type)'`e(vce)'`e(distrib)'`e(intmethod)'"))
matrix TP = J(51, 6, .z)
local row 0
foreach c in "yy x i.f, ll(0) ul(2)" "y x z if t > 1, ll(0) offset(off)" "y x, ll(0) noconstant" {
    quietly xttobit `c'
    foreach o in "" "xb" "stdp" "stdf" "xb nooffset" "pr(0, 1)" "pr(., 1)" "pr(1, .)" "e(0, 1)" "e(0, .)" "ystar(0, .)" "ystar(0, 1)" "ystar(., 1) nooffset" "pr(z, .)" "xb stdp" "pu0" "residuals" {
        guess TP `++row' `o'
    }
}
quietly xttobit y x z i.f, ll(0)
estimates store full
local row 0
foreach t in "test x" "testparm i.f" "test x = -z" "test _b[/sigma_u] = _b[/sigma_e]" {
    code TT `++row' `t'
}
quietly xttobit y x z, ll(0)
code TT 5 lrtest full .
quietly xttobit, level(90)
matrix TR = r(table)
matrix TC = J(80, 1, .z)
local row 0
foreach c in "y x if 0" "one x, ll(0)" "y nosuch, ll(0)" "nosuch x, ll(0)" "yy x, ll(2) ul(0)" "yy x, ll(3)" "y, noconstant" "y x [aw=t], ll(0)" "y x [fw=t], ll(0)" "y x [pw=t], ll(0)" "y x in 13/24, ll(0)" "y x in 13/23, ll(0)" "y x in 1/20, ll(9) intpoints(21)" "y nosuch, ll(0) i(few)" "y x if 0, ll(0) i(few)" "y x in 13/23, ll(0) i(few)" "y x [aw=t], ll(0) i(few)" "y L.x, ll(0) i(few)" "y L.x, ll(0) i(id)" "y x, ll(0) i(few) nosuch" "y x, ll(0) i(few) offset(nosuch)" "y x, ll(0) i(few)" {
    quietly xtset id t
    code TC `++row' xttobit `c'
    capture xttobit y x, ll(0) iterate(0)
    quietly xtset
    matrix TC[`++row', 1] = strlen("`r(panelvar)'`r(timevar)'")
}
quietly xtset id t
foreach o in "fe" "pa" "robust" "cluster(id)" "vce(robust)" "vce(cluster id)" "vce(conventional)" "vce(opg)" "vce(oim)" "intpoints(4)" "intpoints(196)" "intmethod(laplace)" "or" "eform" "irr" "noheader" "notable" "nolrtest" "offset(nosuch)" "i(nosuch)" "exposure(t)" "level(5)" "nolog" "coeflegend" "vsquish" "nocnsreport" "nosuch" {
    code TC `++row' xttobit y x, ll(0) iterate(0) `o'
}
quietly regress y x
code TC `++row' xttobit
quietly xttobit y x, ll(0)
code TC `++row' xttobit, level(90)
xtset, clear
code TC `++row' xttobit y x, ll(0)
code TC `++row' xttobit y x, ll(0) i(id)
quietly replace t = _n
quietly xtset id t
code TC `++row' xttobit y L.x, ll(0) i(few)
quietly bysort x: replace t = 1
quietly xttobit yy x z if _n > 61, ll(0) ul(2) i(few)
quietly xtset
matrix TS = (round(e(ll), 1e-4), round(e(sigma_u), 1e-3), strlen("`r(panelvar)'`r(timevar)'"))
"#;

#[test]
fn wave2c_m26_xttobit_parity() {
    check("wave2c_m26_xttobit", TOBIT, "TE TG TI TP TT TR TC TS");
}

const OLOGIT: &str = r#"
matrix OE = J(33, 43, .z)
local row 0
foreach c in "o x z" "o x z did, offset(off)" "half x z, or" "o i.f x i.post##i.treat" "o did i.post##i.treat x" "o x x z one" "o x z, vce(robust)" "o x z, vce(cluster id)" "o x z, vce(cluster g)" "o" "o, offset(off)" "o x, intpoints(5)" "o x z, intmethod(ghermite)" "o x if o != 1" "o x if o > 0" "o x L.z" "o c.x##i.f if f != 2" "o x z, iterate(0)" "o x z, iterate(1)" "o x z, iterate(2) vce(robust)" "o x z, tolerance(1e-2) ltolerance(1e-2)" "o x z, nrtolerance(1e-12)" "o x z, difficult nolog" "o x z, i(g)" "o x z in 11/90" "o one" "o one, offset(off)" "o x z if t > 1, vce(cluster treat)" "o x z, level(90)" "f x, iterate(4)" "o x if t > 1, intmethod(gh) intpoints(30)" {
    fitit OE `++row' xtologit `c'
}
quietly bysort treat: xtologit o x
matrix OE[32, 1] = (e(N), e(ll))
sort x
fitit OE 33 xtologit o x in 1/99
matrix OX = (x[1], x[2])
sort id t
quietly xtologit half x z, vce(robust) iterate(2)
matrix OG = e(gradient)
matrix OB = e(V_modelbased)
matrix OI = e(ilog)
matrix OK = e(cat)
matrix OT = J(6, 4, .z)
matrix OT[6, 1] = (strlen("`e(title)'`e(cmd)'`e(cmd2)'`e(depvar)'`e(ivar)'"), strlen("`e(predict)'`e(marginsok)'`e(marginsdefault)'"), strlen("`e(vcetype)'`e(clustvar)'`e(crittype)'"), strlen("`e(model)'`e(family)'`e(link)'`e(chi2type)'`e(distrib)'`e(intmethod)'"))
matrix OP = J(42, 6, .z)
local row 0
foreach c in "o x i.f" "half x z if t > 1, offset(off) intpoints(7)" "o x if o < 2, vce(robust)" {
    quietly xtologit `c'
    foreach o in "" "xb" "stdp" "pr" "pu0" "pr outcome(#2)" "pu0 outcome(#2)" "pr outcome(1)" "pr outcome(7)" "outcome(1)" "xb outcome(1)" "pr pu0" "mu" "scores" {
        guess OP `++row' `o'
    }
}
quietly xtologit o x z
predict double q1 q2 q3 q4 if t > 1, pr
quietly summarize q3
matrix OP2 = (q1[2], q2[2], q3[2], q4[2], r(N))
quietly xtologit o x z i.f
estimates store full
local row 0
foreach t in "test x" "testparm i.f" "test x = -z" "test [cut1]_cons = [cut2]_cons" {
    code OT `++row' `t'
}
quietly xtologit o x z
code OT 5 lrtest full .
quietly xtologit, or level(90)
matrix OR = r(table)
matrix OC = J(80, 1, .z)
local row 0
foreach c in "o x if 0" "one x" "o o" "o x i.o" "o nosuch" "nosuch x" "o x [aw=t]" "o x, vce(cluster t)" "o x, vce(cluster nosuch)" "o x in 1/9" "o x, i(nosuch)" {
    code OC `++row' xtologit `c'
}
foreach o in "re" "fe" "pa" "robust" "cluster(id)" "vce(conventional)" "vce(opg)" "intpoints(1)" "intpoints(196)" "quad(12)" "intmethod(aghermite)" "intmethod(laplace)" "noconstant" "irr" "eform" "exposure(t)" "noheader" "notable" "nolrtest" "offset(nosuch)" "i(nosuch)" "level(5)" "coeflegend" "nosuch" {
    code OC `++row' xtologit o x, iterate(0) `o'
}
quietly regress y x
code OC `++row' xtologit
xtset, clear
code OC `++row' xtologit o x
code OC `++row' xtologit o x, i(id)
generate byte steep = (3 * u0[1 + g] + .5 * x + z > 0) + (3 * u0[1 + g] + .5 * x + z > 2)
quietly xtset g
quietly xtologit steep x
matrix OS = (e(ic), e(ll), e(sigma_u))
"#;

#[test]
fn wave2c_m26_xtologit_parity() {
    let matrices = "OE OG OB OI OK OP OP2 OT OR OC OS OX";
    check("wave2c_m26_xtologit", OLOGIT, matrices);
}

/// Stata estimates other columns for these lists, and has more rows in these tables.
#[test]
fn wave2c_m26_refusals() {
    let script = r#"
putdocx begin
fvset base last few
foreach c in "xtologit o 2.f 3.f" "xtologit o x 1.f#0.treat" "xtologit o ib1.f x 1.f#0.treat" "xtologit o 3.few#0.treat x" "xtologit o i.few#c.x 3.few" "xtologit o ib3.f 1.f" "xtologit o o.x x" "xtologit o 1.f io2.f" "xtologit o io(2 3).f i.f#i.treat x" "xtologit o c.x#co.x" "xttobit y o.x i.f#c.x, ll(0)" "xttobit y o.x 1b.f#c.x 2.f#c.x, ll(0)" "xttobit y io(2 3).f i.f#i.treat, ll(0)" "etable" "putdocx table t = etable" {
    xtologit o x 1b.f 2.f 3.f 3.f#1.treat, or
    capture `c'
    assert _rc == 199
    xttobit y x 1.f#0.treat, ll(0)
    capture `c'
    assert _rc == 199
}
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{DATA}{script}"));
    result.expect("the refusals");
}
