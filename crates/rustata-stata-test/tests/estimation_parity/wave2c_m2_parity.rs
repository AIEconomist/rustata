//! Differential parity suite:
//! 1. `xtreg, mle` — random-effects panel Gaussian ML (`vce(oim|robust|cluster)`, `noconstant`,
//!    `[iweight]`, TS ops, boundary `sigma_u = 0`, constant-only, replay, `by:`, `predict`,
//!    `margins`, `estpost margins`, `mfx`).
//! 2. `anova` — factorial/continuous/nested ANOVA (`#`, `##`, `|`, `/`, Type III `partial` and
//!    Type I `sequential`, empty cells, `[aw]`/`[fw]`, `noconstant`, `anova`/`regress` replay,
//!    `test`, `predict`, `margins`).
//! 3. `meta` core — `meta set`, `meta esize` (continuous & binary), `meta update`/`query`/`clear`,
//!    `meta summarize` (all 7 RE methods + `common`/`fixed` + `se(khartung[, truncated])` +
//!    `subgroup()` + `cumulative()` + `leaveoneout` + `eform`), `meta regress` (+ `predict` +
//!    `margins` + `test`), `meta bias` (`egger`/`begg`), `meta trimfill`, and `meta` plots.
//!
//! All tests are clean-room synthetic workflows verified black-box against StataNow/SE 19.5.

use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env};

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

fn packed_script(fixture: &str, bodies: &[(&str, &str)]) -> String {
    let mut script = format!("{fixture}\n");
    for (body, keep_vars) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\nkeep ");
        script.push_str(keep_vars);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

fn packed_r_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

const XTREG_MLE_FIXTURE: &str = r#"
clear all
set seed 20261219
set obs 180
gen int id = ceil(_n / 6)
bysort id: gen int t = _n
* Make panel unbalanced by dropping a few tail observations
drop if mod(id, 5) == 0 & t == 6
drop if mod(id, 7) == 0 & t >= 5
xtset id t
gen byte grp = mod(id, 3) + 1
gen int cl = ceil(id / 3)
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double iw_const = 1.0 + 0.5 * mod(id, 3)
gen double u_re = rnormal() * 0.9
bysort id (t): replace u_re = u_re[1]
sort id t
gen double e_err = rnormal() * 0.6
gen double y = 1.2 + 0.75*x1 - 0.45*x2 + 0.5*(grp==2) - 0.3*(grp==3) + u_re + e_err
* Boundary sigma_u = 0 outcome (pure white noise, zero panel component)
gen double y_zero = 0.5 + 0.6*x1 - 0.4*x2 + rnormal() * 1.2
gen double y_oos = y
replace y_oos = . if id == 2 & t == 2
"#;

#[test]
fn wave2c_m2_xtreg_mle_core() {
    let script = packed_script(
        XTREG_MLE_FIXTURE,
        &[
            (
                "xtreg y x1 x2 i.grp, mle\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double pu, u\n\
                 predict double pe, e\n\
                 predict double pue, ue\n\
                 predict double pxbu, xbu",
                "pxb psp pu pe pue pxbu",
            ),
            ("xtreg y x1 x2 i.grp, mle vce(robust)", "y"),
            ("xtreg y x1 x2 i.grp, mle vce(cluster cl)", "y"),
            ("xtreg y x1 x2, mle noconstant", "y"),
            ("xtreg y x1 x2 [iw=iw_const], mle", "y"),
            (
                "xtreg y x1 L.x1 x2, mle\n\
                 predict double pl_xb, xb",
                "pl_xb",
            ),
            ("xtreg y_zero x1 x2, mle", "y_zero"),
            ("xtreg y, mle", "y"),
            (
                "xtreg y_oos x1 x2, mle\n\
                 predict double po_ue, ue\n\
                 predict double po_xb, xb",
                "po_ue po_xb",
            ),
            (
                "qui xtreg y x1 x2, mle\n\
                 xtreg, level(90)",
                "y",
            ),
            ("bysort grp (id t): xtreg y x1 x2, mle", "y"),
            ("xtreg y x1 x2, re mle", "y"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_xtreg_mle_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_g)",
            "e(df_m)",
            "e(g_min)",
            "e(g_avg)",
            "e(g_max)",
            "e(ll)",
            "e(chi2_c)",
            "e(p)",
            "e(sigma_u)",
            "e(sigma_e)",
            "e(rho)",
            "e(cmd)",
            "e(model)",
            "e(vce)",
            "e(depvar)",
            "e(marginsprop)",
        ]))
        .optional_scalars(strings(&[
            "e(ll_0)",
            "e(ll_c)",
            "e(chi2)",
            "e(N_clust)",
            "e(vcetype)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m2_xtreg_mle_margins_mfx() {
    let script = packed_r_script(
        XTREG_MLE_FIXTURE,
        &[
            "qui xtreg y x1 x2 i.grp, mle\n\
             margins grp",
            "qui xtreg y x1 x2 i.grp, mle\n\
             margins, dydx(*)",
            "qui xtreg y x1 x2 i.grp, mle vce(robust)\n\
             margins grp, at(x1=(-0.5 0.5))",
            "qui xtreg y x1 x2 i.grp, mle\n\
             estpost margins, dydx(*)",
            "qui xtreg y x1 x2, mle\n\
             mfx",
            "qui xtreg y x1 x2 i.grp, mle\n\
             qui margins, at(x1=(-0.5 0.5)) post\n\
             nlcom (diff: _b[2._at] - _b[1._at])",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_xtreg_mle_margins_mfx", script)
        .with_reference_ssc_packages(["estout"])
        .optional_scalars(strings(&["r(N)", "r(k_margins)", "e(N)"]))
        .optional_matrices(strings(&[
            "r(b)",
            "r(V)",
            "r(table)",
            "e(b)",
            "e(V)",
            "e(Xmfx_dydx)",
            "e(Xmfx_se_dydx)",
            "e(Xmfx_X)",
        ]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

const ANOVA_FIXTURE: &str = r#"
clear all
set seed 20261220
set obs 72
gen int a = mod(_n - 1, 3) + 1
gen int b = mod(floor((_n - 1) / 3), 2) + 1
gen int c = mod(floor((_n - 1) / 6), 2) + 1
gen int blk = ceil(_n / 6)
gen double x = rnormal(0, 1)
gen int year = 1980 + mod(_n * 7, 40)
gen int year_k = year - 1000
gen double income = 60000 + 8000 * rnormal()
gen double aw = 0.6 + 0.3 * mod(_n, 4)
gen int fw = 1 + mod(_n, 3)
gen double y = 2.0 + 1.1*(a==2) - 0.6*(a==3) + 0.8*(b==2) + 0.5*(a==2)*(b==2) - 0.4*(c==2) + 0.7*x + 0.3*x*(a==2) + 0.00008*(income - 60000) + 0.05*(year - 2000) + 0.004*(year - 2000)^2 + rnormal(0, 0.5)
* Create unbalanced / missing-cell subsample indicator
gen byte keep_miss = !(a == 3 & b == 2 & _n > 20)
gen byte keep_empty = !(a == 3 & b == 2)
"#;

#[test]
fn wave2c_m2_anova_core() {
    let script = packed_script(
        ANOVA_FIXTURE,
        &[
            (
                "anova y a b a#b c.x\n\
                 predict double pxb, xb\n\
                 predict double pres, residuals\n\
                 predict double psp, stdp",
                "pxb pres psp",
            ),
            ("anova y a b a#b c.x, sequential", "y"),
            ("anova y a b a#b c.income", "y"),
            ("anova y a c.year_k c.year_k#c.year_k", "y"),
            ("anova y a##b c.x#a", "y"),
            ("anova y a b a#b if keep_empty", "y"),
            ("anova y a b c a#b a#c b#c if keep_empty", "y"),
            ("anova y a b, noconstant", "y"),
            ("anova y a##b, noconstant", "y"),
            ("anova y a##b##c, noconstant", "y"),
            ("anova y a##b if keep_empty, noconstant", "y"),
            ("anova y a#b, noconstant", "y"),
            ("anova y a#ibn.b, noconstant", "y"),
            ("anova y ib2.a b", "y"),
            ("anova y ibn.a b", "y"),
            (
                "fvset base 3 a\n\
                 anova y a b",
                "y",
            ),
            ("anova y", "y"),
            ("anova y a b a#b [aw=aw]", "y"),
            ("anova y a b a#b [fw=fw]", "y"),
            ("anova y a / b|a / c|b|a", "y"),
            ("anova y a b / c|a#b", "y"),
            (
                "qui anova y a b a#b\n\
                 regress",
                "y",
            ),
            (
                "qui anova y a b a#b\n\
                 anova",
                "y",
            ),
            ("anova y a b a#b if keep_empty, dropemptycells", "y"),
            ("anova y (a) (b)", "y"),
            ("anova y a#(b c)", "y"),
            ("anova y a / (b|a)", "y"),
            ("anova y a b, partial,", "y"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_anova_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(df_m)",
            "e(df_r)",
            "e(mss)",
            "e(rss)",
            "e(F)",
            "e(r2)",
            "e(r2_a)",
            "e(rmse)",
            "e(ll)",
            "e(cmd)",
            "e(depvar)",
            "e(sstype)",
        ]))
        .optional_scalars(strings(&[
            "e(ll_0)", "e(ss_1)", "e(df_1)", "e(F_1)", "e(ss_2)", "e(df_2)", "e(F_2)", "e(ss_3)",
            "e(df_3)", "e(F_3)", "e(ss_4)", "e(df_4)", "e(F_4)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m2_anova_test_and_margins() {
    let script = packed_r_script(
        ANOVA_FIXTURE,
        &[
            "qui anova y a b a#b c.x\n\
             test a",
            "qui anova y a b a#b c.x\n\
             test a#b",
            "qui anova y a b a#b c.x\n\
             test 2.a = 3.a",
            "qui anova y a b a#b if keep_miss, sequential\n\
             test a",
            "qui anova y a##b##c if keep_miss\n\
             test a b / a#b",
            "qui anova y a b c.income\n\
             test income",
            "qui anova y a / b|a / c|b|a\n\
             test a / b|a",
            "qui anova y a b c a#b a#c\n\
             test a b",
            "qui anova y a b c a#b a#c\n\
             test c a#c",
            "qui anova y a b a#b c.x\n\
             margins a",
            "qui anova y a b a#b c.x\n\
             margins, dydx(*)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_anova_test_and_margins", script)
        .optional_scalars(strings(&[
            "r(F)",
            "r(df)",
            "r(df_r)",
            "r(p)",
            "r(drop)",
            "r(ss)",
            "r(rss)",
            "r(N)",
            "r(k_margins)",
        ]))
        .optional_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

const META_FIXTURE: &str = r#"
clear all
set obs 12
gen str12 study = "S" + string(_n)
gen double es = .
gen double se = .
gen double x1 = .
gen int grp = .
replace es =  0.25 in 1
replace es =  0.48 in 2
replace es = -0.10 in 3
replace es =  0.62 in 4
replace es =  0.35 in 5
replace es =  0.80 in 6
replace es =  0.15 in 7
replace es =  0.52 in 8
replace es =  0.05 in 9
replace es =  0.71 in 10
replace es =  0.40 in 11
replace es =  0.90 in 12
replace se = 0.12 in 1
replace se = 0.15 in 2
replace se = 0.18 in 3
replace se = 0.11 in 4
replace se = 0.20 in 5
replace se = 0.14 in 6
replace se = 0.16 in 7
replace se = 0.13 in 8
replace se = 0.22 in 9
replace se = 0.10 in 10
replace se = 0.17 in 11
replace se = 0.19 in 12
replace x1 = 1.0 in 1
replace x1 = 2.0 in 2
replace x1 = 0.5 in 3
replace x1 = 3.0 in 4
replace x1 = 1.5 in 5
replace x1 = 4.0 in 6
replace x1 = 1.2 in 7
replace x1 = 2.5 in 8
replace x1 = 0.8 in 9
replace x1 = 3.5 in 10
replace x1 = 2.2 in 11
replace x1 = 4.5 in 12
replace grp = 1 in 1/4
replace grp = 2 in 5/8
replace grp = 3 in 9/12
meta set es se, studylabel(study)
"#;

// Good test, 2026-12-22: a rewritten tau-squared solver in meta summarize missed boundary cases
// where Stata's between-study variance is far smaller.
#[test]
fn wave2c_m2_meta_summarize_core() {
    let script = packed_r_script(
        META_FIXTURE,
        &[
            "meta summarize, random(reml) tolerance(1e-12)",
            "meta summarize, random(ml) tolerance(1e-12)",
            "meta summarize, random(dlaird)",
            "meta summarize, random(eb)",
            "meta summarize, random(hedges)",
            "meta summarize, random(sjonkman)",
            "meta summarize, random(hschmidt)",
            "meta summarize, common",
            "meta summarize, fixed",
            "meta summarize, random(reml) se(khartung) tolerance(1e-12)",
            "meta summarize, random(reml) se(khartung, truncated) tolerance(1e-12)",
            "meta summarize, random(reml) eform tolerance(1e-12)",
            "meta summarize, random(reml) transform(tanh) tolerance(1e-12)",
            "meta summarize, random(reml) transform(invlogit) tolerance(1e-12)",
            "meta summarize, random(dlaird) subgroup(grp)",
            "meta summarize, random(dlaird) subgroup(grp) eform",
            "meta summarize, random(dlaird) subgroup(grp) se(khartung)",
            "meta summarize, random(reml) cumulative(x1) tolerance(1e-12)",
            "meta summarize, random(dlaird) cumulative(x1, by(grp))",
            "meta summarize, random(dlaird) cumulative(x1, desc by(grp)) eform",
            "meta summarize, random(reml) leaveoneout eform tolerance(1e-12)",
            "gen double cil = es - invnormal(0.975)*se\n\
             gen double ciu = es + invnormal(0.975)*se\n\
             meta set es cil ciu, level(90)\n\
             meta summarize, random(dlaird)",
            "gen double cil90 = es - invnormal(0.95)*se\n\
             gen double ciu90 = es + invnormal(0.95)*se\n\
             meta set es cil90 ciu90, civarlevel(90) level(95)\n\
             meta update, random(dlaird) level(90)\n\
             meta summarize",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_meta_summarize_core", script)
        .optional_scalars(strings(&[
            "r(theta)",
            "r(se)",
            "r(ci_lb)",
            "r(ci_ub)",
            "r(tau2)",
            "r(I2)",
            "r(H2)",
            "r(Q)",
            "r(df_Q)",
            "r(p_Q)",
            "r(Q_b)",
            "r(df_Q_b)",
            "r(p_Q_b)",
            "r(qkh)",
            "r(z)",
            "r(t)",
            "r(p)",
            "r(N)",
            "r(ll)",
        ]))
        .optional_matrices(strings(&[
            "r(res)",
            "r(res_transf)",
            "r(esgroup)",
            "r(hetgroup)",
            "r(diffgroup)",
            "r(btwgrres)",
            "r(cumul)",
            "r(leaveoneout)",
        ]));
    run_bundle(&case);
}

#[test]
fn wave2c_m2_meta_binary_mh_and_edge_cases() {
    let fixture = r#"
clear all
set seed 5
set obs 12
gen a = 5 + floor(20 * runiform())
gen b = 30 + floor(40 * runiform())
gen c = 3 + floor(15 * runiform())
gen d = 30 + floor(40 * runiform())
gen byte grp = 1 + mod(_n, 2)
gen double x1 = rnormal()
"#;
    let script = packed_r_script(
        fixture,
        &[
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, fixed",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common(mhaenszel)",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common(invvariance)",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common subgroup(grp) eform",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common cumulative(x1, by(grp))",
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common leaveoneout",
            "qui meta esize a b c d, esize(lnrratio)\n\
             meta summarize, fixed",
            "qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, common",
            "qui meta esize a b c d, esize(lnorpeto)\n\
             meta summarize, common",
            "replace a = 0 in 1\n\
             replace c = 0 in 1\n\
             qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, common",
            "replace a = 0 in 1\n\
             replace c = 0 in 1\n\
             qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, common(invvariance)",
            "replace a = 0 in 1\n\
             replace c = 0 in 1\n\
             qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, random(reml) tolerance(1e-12)",
            "replace a = 0 in 1\n\
             replace c = 0 in 1\n\
             qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, random(dlaird)",
            "replace a = 0 in 1\n\
             replace c = 0 in 1\n\
             qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, random(hschmidt)",
            "replace grp = . in 12\n\
             qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, random(dlaird) cumulative(x1, by(grp))",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_meta_binary_mh_and_edge_cases", script)
        .optional_scalars(strings(&[
            "r(theta)",
            "r(se)",
            "r(ci_lb)",
            "r(ci_ub)",
            "r(tau2)",
            "r(I2)",
            "r(H2)",
            "r(Q)",
            "r(df_Q)",
            "r(p_Q)",
            "r(Q_b)",
            "r(df_Q_b)",
            "r(p_Q_b)",
            "r(z)",
            "r(p)",
            "r(N)",
            "r(model)",
            "r(method)",
            "r(byvar)",
            "r(ordervar)",
            "r(direction)",
        ]))
        .optional_matrices(strings(&[
            "r(res)",
            "r(res_transf)",
            "r(esgroup)",
            "r(hetgroup)",
            "r(diffgroup)",
            "r(grres)",
            "r(ores)",
            "r(btwgrres)",
            "r(cumul)",
            "r(leaveoneout)",
        ]));
    run_bundle(&case);
}

#[test]
fn wave2c_m2_meta_esize_core() {
    let fixture = r#"
clear all
set obs 6
gen double n1 = 30 in 1
replace n1 = 45 in 2
replace n1 = 25 in 3
replace n1 = 60 in 4
replace n1 = 35 in 5
replace n1 = 1 in 6
gen double m1 = 10.5 in 1
replace m1 = 11.0 in 2
replace m1 = 9.8 in 3
replace m1 = 12.2 in 4
replace m1 = 10.1 in 5
replace m1 = 11.5 in 6
gen double sd1 = 2.1 in 1
replace sd1 = 2.5 in 2
replace sd1 = 1.9 in 3
replace sd1 = 2.8 in 4
replace sd1 = 2.0 in 5
replace sd1 = 2.2 in 6
gen double n2 = 32 in 1
replace n2 = 40 in 2
replace n2 = 28 in 3
replace n2 = 58 in 4
replace n2 = 35 in 5
replace n2 = 12 in 6
gen double m2 = 9.2 in 1
replace m2 = 10.1 in 2
replace m2 = 8.5 in 3
replace m2 = 10.9 in 4
replace m2 = 9.6 in 5
replace m2 = 9.4 in 6
gen double sd2 = 2.4 in 1
replace sd2 = 2.2 in 2
replace sd2 = 2.0 in 3
replace sd2 = 2.7 in 4
replace sd2 = 2.3 in 5
replace sd2 = 2.5 in 6
gen double n11 = 12 in 1
replace n11 = 0 in 2
replace n11 = 18 in 3
replace n11 = 8 in 4
replace n11 = 22 in 5
replace n11 = 0 in 6
gen double n12 = 38 in 1
replace n12 = 25 in 2
replace n12 = 42 in 3
replace n12 = 32 in 4
replace n12 = 28 in 5
replace n12 = 30 in 6
gen double n21 = 6 in 1
replace n21 = 4 in 2
replace n21 = 10 in 3
replace n21 = 8 in 4
replace n21 = 11 in 5
replace n21 = 0 in 6
gen double n22 = 44 in 1
replace n22 = 21 in 2
replace n22 = 50 in 3
replace n22 = 32 in 4
replace n22 = 39 in 5
replace n22 = 28 in 6
gen double r_corr = -0.25 + 0.14 * _n
gen double n_corr = 25 + 10 * _n
"#;
    let script = packed_script(
        fixture,
        &[
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(hedgesg)",
                "_meta_es _meta_se _meta_cil _meta_ciu",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(hedgesg, exact)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(hedgesg, holkinse)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(cohend)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(cohend, holkinse)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(mdiff)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(mdiff, unequal)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(glassdelta)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n1 m1 sd1 n2 m2 sd2, esize(glassdelta1)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(lnoratio)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(lnoratio) zerocells(0.5, all)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(lnoratio) zerocells(0.5, allif0)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(lnrratio)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(rdiff)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize n11 n12 n21 n22, esize(lnorpeto)",
                "_meta_es _meta_se",
            ),
            (
                "meta esize r_corr n_corr, fisherz",
                "_meta_es _meta_se _meta_cil _meta_ciu",
            ),
            ("meta esize r_corr n_corr, esize(corr)", "_meta_es _meta_se"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_meta_esize_core", script).compare_dataset(true);
    run_bundle(&case);
}

// Good test, 2026-12-22: a rewritten tau-squared solver in meta gave clearly wrong heterogeneity
// estimates (I2_res) on boundary data where Stata's value is near zero.
#[test]
fn wave2c_m2_meta_regress_bias_trimfill() {
    let script = packed_script(
        META_FIXTURE,
        &[
            (
                "meta regress x1, tolerance(1e-12)\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double pfit, fitted\n\
                 predict double pres, residuals",
                "pxb psp pfit pres _meta_regweight",
            ),
            (
                "meta regress i.grp, tolerance(1e-12)\n\
                 predict double pfit, fitted\n\
                 predict double pfitfx, fitted fixedonly\n\
                 predict double pres, residuals\n\
                 predict double presfx, residuals fixedonly\n\
                 predict double pre, reffects\n\
                 predict double plev, leverage",
                "pfit pfitfx pres presfx pre plev",
            ),
            (
                "meta regress x1 i.grp, random(dlaird) se(khartung)\n\
                 predict double plev, leverage",
                "plev",
            ),
            (
                "meta regress x1 if _n <= 10, random(dlaird) se(khartung)\n\
                 predict double pfit_oos, fitted\n\
                 predict double pre_oos, reffects\n\
                 predict double plev_oos, leverage",
                "pfit_oos pre_oos plev_oos",
            ),
            ("meta regress x1, fixed", "_meta_es"),
            ("meta regress x1, random(sjonkman)", "_meta_es"),
            ("meta regress x1 i.grp, random(sjonkman)", "_meta_es"),
            (
                "meta regress x1, random(ml) noconstant tolerance(1e-12)",
                "_meta_es",
            ),
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_meta_regress_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(tau2)",
            "e(I2_res)",
            "e(H2_res)",
            "e(Q_res)",
            "e(df_Q_res)",
            "e(p_Q_res)",
            "e(df_m)",
            "e(p)",
            "e(cmd)",
            "e(model)",
            "e(method)",
            "e(depvar)",
        ]))
        .optional_scalars(strings(&[
            "e(R2)",
            "e(df_r)",
            "e(chi2)",
            "e(F)",
            "e(_meta_ll)",
            "e(_meta_ll_r)",
            "e(converged)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true);
    run_bundle(&case);

    // Margins, bias, trimfill, and plots r() checks.
    let r_script = packed_r_script(
        META_FIXTURE,
        &[
            "qui meta regress x1, tolerance(1e-12)\n\
             margins, at(x1=(1 3))",
            "qui meta regress x1 i.grp, random(dlaird) se(khartung)\n\
             margins grp",
            "qui meta regress i.grp, tolerance(1e-12)\n\
             test 2.grp = 3.grp",
            "meta bias, egger",
            "meta bias, egger random(sjonkman)",
            "meta bias, egger random(dlaird) se(khartung)",
            "meta bias, egger random(dlaird) se(khartung, truncated)",
            "meta bias x1, egger",
            "meta bias x1, egger random(dlaird) se(khartung)",
            "meta bias, egger traditional",
            "meta bias, begg",
            "replace es = -es\n\
             meta set es se\n\
             meta bias, begg",
            "meta trimfill",
            "meta trimfill, estimator(run) left",
            "meta trimfill, estimator(quadratic)",
            "meta trimfill, random(dlaird)",
            "meta trimfill, common",
            "meta trimfill, poolmethod(fixed)",
            "meta trimfill, itermethod(fixed)",
        ],
    );
    let r_case = DiffCase::workflow("wave2c_m2_meta_postest_bias_trimfill", r_script)
        .optional_scalars(strings(&[
            "r(beta1)",
            "r(se)",
            "r(z)",
            "r(t)",
            "r(p)",
            "r(score)",
            "r(se_score)",
            "r(K_observed)",
            "r(K_imputed)",
            "r(K_total)",
            "r(theta)",
            "r(chi2)",
            "r(df)",
            "r(N)",
            "r(side)",
            "r(predict_label)",
        ]))
        .optional_matrices(strings(&["r(b)", "r(V)", "r(table)"]));
    run_bundle(&r_case);
}

#[test]
fn wave2c_m2_error_and_fail_closed_contracts() {
    let mut sess = rustata_kernel::StataSession::new(std::env::temp_dir());

    // 1. `xtreg, mle` error & fail-closed contracts.
    sess.run_script(XTREG_MLE_FIXTURE).expect("xtreg fixture");
    sess.run_script("gen double iw_var = 1 + 0.1 * t\ngen int fw = 1 + mod(_n, 2)")
        .expect("weight vars");
    for (cmd, expected_rc) in [
        ("xtreg y x1 x2 [fw=fw], mle", 101),
        ("xtreg y x1 x2 [aw=iw_const], mle", 101),
        ("xtreg y x1 x2 [pw=iw_const], mle", 101),
        ("xtreg y x1 x2 [iw=iw_var], mle", 199),
        ("xtreg y x1 x2 [iw=iw_const], mle vce(robust)", 198),
        ("xtreg y x1 x2 [iw=iw_const], mle vce(cluster cl)", 198),
        ("xtreg y x1 x2, mle offset(x2)", 198),
        ("xtreg y x1 x2, mle vce(opg)", 198),
        ("xtreg y x1 x2, mle robust", 198),
        ("xtreg y x1 x2, mle cluster(cl)", 198),
        ("xtreg y x1 x2, mle mle", 198),
        ("xtreg y x1 x2, fe mle", 198),
        ("xtreg y x1 x2, mle pa", 198),
    ] {
        let err = sess
            .run_script(cmd)
            .expect_err(&format!("expected error for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "wrong rc for `{cmd}`");
    }
    sess.run_script("qui xtreg y x1 x2, mle vce(robust)")
        .expect("xtreg mle fit");
    sess.run_script(
        "scalar su_se = _se[/sigma_u]\nscalar se_se = _se[/sigma_e]\nnlcom _b[/sigma_u]^2",
    )
    .expect("slash ancillary coef/se lookup and nlcom");
    assert_eq!(
        sess.run_script("predict double p_bad, stdf")
            .expect_err("stdf")
            .rc(),
        198
    );
    assert_eq!(
        sess.run_script("predict double p_bad2, stdu")
            .expect_err("stdu")
            .rc(),
        198
    );
    assert_eq!(
        sess.run_script("margins, dydx(x1) vce(unconditional)")
            .expect_err("xtreg mle unconditional margins")
            .rc(),
        322
    );

    // 2. `anova` error & fail-closed contracts.
    sess.run_script(ANOVA_FIXTURE).expect("anova fixture");
    sess.run_script("gen double neg_a = a - 2\ngen double frac_a = a + 0.5")
        .expect("bad factor vars");
    for (cmd, expected_rc) in [
        ("anova y a b [pw=aw]", 101),
        ("anova y a b [iw=aw]", 101),
        ("anova y neg_a b", 452),
        ("anova y frac_a b", 452),
        ("anova y a x, continuous(x)", 198),
        ("anova y a b, repeated(b)", 199),
        ("anova y a b, bse(a)", 199),
        ("anova y a b, bseunit(blk)", 199),
        ("anova y a b, , partial", 198),
        ("anova y a b, level(90)", 198),
        ("anova y c.x|a", 198),
        ("anova y / a", 198),
    ] {
        let err = sess
            .run_script(cmd)
            .expect_err(&format!("expected error for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "wrong rc for `{cmd}`");
    }
    sess.run_script("qui anova y a b, ,")
        .expect("anova empty trailing comma returns rc 0");
    sess.run_script("qui anova y a b").expect("anova fit");
    assert_eq!(
        sess.run_script("margins a, vce(unconditional)")
            .expect_err("anova unconditional margins")
            .rc(),
        322
    );
    // Raw-year quadratic (year ~ 2000, year^2 ~ 4e6): verify Rustata preserves `_cons`,
    // `e(rss)`, `e(F)`, `e(df_m) == 4`, `e(df_3) == 1`, and matches `regress` exactly even in
    // the regime where Stata 19.5's own uncentered Type III Gram sweep drops `e(df_3) == 0`.
    sess.run_script(
        "clear all\n\
         set seed 11\n\
         set obs 120\n\
         gen byte a = 1 + mod(_n, 3)\n\
         gen byte b = 1 + mod(ceil(_n / 3), 2)\n\
         gen int year = 1980 + mod(_n * 7, 40)\n\
         gen double y = a + 0.1*(year - 2000) + 0.01*(year - 2000)^2 + b + rnormal()\n\
         qui regress y i.a c.year c.year#c.year\n\
         scalar r_rss = e(rss)\n\
         scalar r_F = e(F)\n\
         scalar r_cons = _b[_cons]\n\
         qui test c.year\n\
         scalar r_F2 = r(F)\n\
         qui test c.year#c.year\n\
         scalar r_F3 = r(F)\n\
         qui anova y a c.year c.year#c.year\n\
         assert e(df_m) == 4\n\
         assert e(df_3) == 1\n\
         assert reldif(e(rss), r_rss) < 1e-8\n\
         assert reldif(e(F), r_F) < 1e-8\n\
         assert reldif(_b[_cons], r_cons) < 1e-6\n\
         assert reldif(e(F_2), r_F2) < 1e-6\n\
         assert reldif(e(F_3), r_F3) < 1e-6",
    )
    .expect("raw-year quadratic anova matches regress");

    // Float shares summing to 1 and unit-conversion pair must omit the redundant
    // covariate identically to `regress`, preserving `e(df_m)` and every term `e(F_k)`.
    sess.run_script(
        "clear all\n\
         set seed 301\n\
         set obs 300\n\
         gen byte a = 1 + mod(_n, 3)\n\
         gen byte b = 1 + mod(ceil(_n / 3), 2)\n\
         gen float kg = 50 + 10 * rnormal()\n\
         gen float lbs = kg * 2.20462262\n\
         gen float s1 = runiform()\n\
         gen float s2 = (1 - s1) * runiform()\n\
         gen float s3 = 1 - s1 - s2\n\
         gen double y = 2 + a + 0.5*b + 0.1*kg + 3*s1 - 2*s2 + rnormal()\n\
         qui regress y i.a i.b c.kg c.lbs\n\
         scalar reg_df_kl = e(df_m)\n\
         qui test 2.a 3.a\n\
         scalar reg_fa_kl = r(F)\n\
         qui test 2.b\n\
         scalar reg_fb_kl = r(F)\n\
         qui test kg\n\
         scalar reg_fkg = r(F)\n\
         qui anova y a b c.kg c.lbs\n\
         assert e(df_m) == reg_df_kl\n\
         assert e(df_4) == 0\n\
         assert missing(e(F_4))\n\
         assert reldif(e(F_1), reg_fa_kl) < 1e-6\n\
         assert reldif(e(F_2), reg_fb_kl) < 1e-6\n\
         assert reldif(e(F_3), reg_fkg) < 1e-6\n\
         qui regress y i.a i.b c.s1 c.s2 c.s3\n\
         scalar reg_df_s = e(df_m)\n\
         qui test 2.a 3.a\n\
         scalar reg_fa_s = r(F)\n\
         qui test 2.b\n\
         scalar reg_fb_s = r(F)\n\
         qui test s1\n\
         scalar reg_fs1 = r(F)\n\
         qui test s2\n\
         scalar reg_fs2 = r(F)\n\
         qui anova y a b c.s1 c.s2 c.s3\n\
         assert e(df_m) == reg_df_s\n\
         assert e(df_5) == 0\n\
         assert missing(e(F_5))\n\
         assert reldif(e(F_1), reg_fa_s) < 1e-6\n\
         assert reldif(e(F_2), reg_fb_s) < 1e-6\n\
         assert reldif(e(F_3), reg_fs1) < 1e-6\n\
         assert reldif(e(F_4), reg_fs2) < 1e-6",
    )
    .expect("anova float-collinear shares and unit-conversion match regress");

    // `estimates save` / `estimates use` preserves `anova_state` for multi-term `test`.
    let ster_path = std::env::temp_dir().join(format!(
        "rustata_wave2c_m2_anova_{}.ster",
        std::process::id()
    ));
    let ster_str = ster_path.to_string_lossy().replace('\\', "/");
    sess.run_script(&format!(
        "clear all\n\
         set seed 302\n\
         set obs 120\n\
         gen byte a = 1 + mod(_n, 3)\n\
         gen byte b = 1 + mod(ceil(_n / 3), 2)\n\
         gen byte c = 1 + mod(ceil(_n / 6), 2)\n\
         gen double y = 1 + 1.2*(a==2) - 0.5*(a==3) + 0.9*(b==2) + 0.6*(a==2)*(b==2) - 0.7*(c==2) + rnormal()\n\
         qui anova y a b c a#b a#c\n\
         qui test a b\n\
         scalar f_orig = r(F)\n\
         scalar ss_orig = r(ss)\n\
         estimates save \"{ster_str}\", replace\n\
         clear\n\
         estimates clear\n\
         estimates use \"{ster_str}\"\n\
         qui test a b\n\
         assert reldif(r(F), f_orig) < 1e-10\n\
         assert reldif(r(ss), ss_orig) < 1e-10"
    ))
    .expect("estimates save/use preserves anova_state for test");
    let _ = std::fs::remove_file(&ster_path);

    // 3. `meta` error & fail-closed contracts.
    sess.run_script(META_FIXTURE).expect("meta fixture");
    sess.run_script(
        "gen double orr = exp(es)\n\
         gen double orl = exp(es - 1.96*se)\n\
         gen double oru = exp(es + 1.96*se)\n\
         gen double ba = 10\n\
         gen double bb = 20\n\
         gen double bc = 8\n\
         gen double bd = 22\n\
         gen double neg_a = ba\n\
         replace neg_a = -1 in 1\n\
         gen double cn1 = 20\n\
         gen double cm1 = 5\n\
         gen double csd1 = 2\n\
         gen double zero_sd = csd1\n\
         replace zero_sd = 0 in 1\n\
         gen double neg_n1 = cn1\n\
         replace neg_n1 = -5 in 1",
    )
    .expect("meta bad-study vars");
    for (cmd, expected_rc) in [
        ("meta set orr orl oru", 459),
        ("meta esize neg_a bb bc bd", 459),
        ("meta esize cn1 cm1 zero_sd cn1 cm1 csd1", 459),
        ("meta esize neg_n1 cm1 csd1 cn1 cm1 csd1", 459),
        (
            "meta esize ba bb bc bd, esize(lnorpeto) common(mhaenszel)",
            184,
        ),
        ("meta set es se, common(mhaenszel)", 198),
        ("meta summarize, common(mhaenszel)", 198),
        ("meta summarize, subgroup(grp) cumulative(x1)", 184),
        ("meta summarize, subgroup(grp) leaveoneout", 184),
        ("meta summarize, random(reml) common", 184),
        ("meta summarize, eform transform(tanh)", 184),
        ("meta summarize, cumulative(x1, bogusopt)", 198),
        ("meta regress x1, common", 498),
        ("meta regress x1, fixed se(khartung)", 184),
        ("meta summarize, transform(fisherz)", 198),
        ("meta summarize, predinterval", 199),
        ("meta bias", 198),
        ("meta bias, egger begg", 198),
        ("meta bias x1, egger traditional", 198),
        ("meta bias x1, begg", 198),
        ("meta trimfill, fixed poolmethod(reml)", 184),
        ("meta trimfill, estimator(bogus)", 198),
        ("meta trimfill, left right", 198),
        ("meta galbraithplot", 199),
        ("meta labbeplot", 198),
        ("meta multilevel", 199),
    ] {
        let err = sess
            .run_script(cmd)
            .expect_err(&format!("expected error for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "wrong rc for `{cmd}`");
    }
    sess.run_script("qui meta esize ba bb bc bd, esize(lnoratio)")
        .expect("binary meta esize");
    assert_eq!(
        sess.run_script("meta labbeplot")
            .expect_err("meta labbeplot fail closed on binary data")
            .rc(),
        199
    );
    sess.run_script(META_FIXTURE).expect("restore meta fixture");
    sess.run_script("qui meta regress x1")
        .expect("meta regress");
    assert_eq!(
        sess.run_script("predict double mbad, fixedonly")
            .expect_err("bare fixedonly")
            .rc(),
        184
    );
    assert_eq!(
        sess.run_script("margins, at(x1=2) vce(unconditional)")
            .expect_err("meta regress unconditional margins")
            .rc(),
        322
    );
    sess.run_script("meta clear").expect("meta clear");
    sess.run_script("meta query")
        .expect("meta query after clear returns rc 0");
    assert_eq!(
        sess.run_script("meta summarize")
            .expect_err("summarize after clear")
            .rc(),
        119
    );
}

#[test]
fn wave2c_m2_anova_r3_collinear_and_noconstant() {
    let fixture = r#"
clear all
set seed 20261221
set obs 240
gen byte a = 1 + mod(_n, 3)
gen byte b = 1 + mod(ceil(_n / 3), 2)
gen byte c = 1 + mod(ceil(_n / 6), 2)
gen float kg = 50 + 10 * rnormal()
gen float lbs = kg * 2.20462262
gen float inc = 60000 + 8000 * rnormal()
gen float incf = inc / 1000
gen float s1 = runiform()
gen float s2 = (1 - s1) * runiform()
gen float s3 = 1 - s1 - s2
gen float logi = ln(abs(inc) + 1)
gen float logik = ln(abs(incf) + 0.001)
gen double age = 20 + 10 * rnormal()
gen double sage = 0.01 * (age - 20)
gen double w = 1 + mod(_n, 4)
gen int fw = 1 + mod(_n, 3)
gen double y = 3.5 + 1.4*(a==2) - 0.8*(a==3) + 0.9*(b==2) + 0.6*(a==2)*(b==2) - 0.5*(c==2) + 0.4*(b==2)*(c==2) + 0.1*kg + 0.0001*inc + 3*s1 - 2*s2 + 0.7*age - 0.015*age*age + 0.3*(a==2)*age + rnormal()
gen byte keep_empty = !(a == 3 & b == 2 & c == 2)
"#;
    let script = packed_script(
        fixture,
        &[
            ("anova y a b c.kg c.lbs", "y"),
            ("anova y a b c.kg c.lbs, sequential", "y"),
            ("anova y a b c.kg c.lbs [aw=w]", "y"),
            ("anova y a b c.kg c.lbs [fw=fw]", "y"),
            ("anova y a b c.inc c.incf", "y"),
            ("anova y a b c.s1 c.s2 c.s3", "y"),
            ("anova y a b c.s1 c.s2 c.s3, sequential", "y"),
            ("anova y a b c.s1 c.s2 c.s3 [aw=w]", "y"),
            ("anova y a b c.s1 c.s2 c.s3, noconstant", "y"),
            ("anova y a b c.logi c.logik", "y"),
            ("anova y a c.age c.age#c.age, noconstant", "y"),
            ("anova y a b c.age c.age#c.age, noconstant", "y"),
            ("anova y a c.age a#c.age, noconstant", "y"),
            ("anova y a c.age c.age#c.age a#c.age, noconstant", "y"),
            ("anova y a c.sage c.sage#c.sage a#c.sage, noconstant", "y"),
            ("anova y a##b c.age a#c.age, noconstant", "y"),
            ("anova y a##b##c, noconstant", "y"),
            ("anova y a##b##c if keep_empty, noconstant", "y"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_anova_r3_collinear_and_noconstant", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(df_m)",
            "e(df_r)",
            "e(mss)",
            "e(rss)",
            "e(F)",
            "e(r2)",
            "e(rmse)",
            "e(ll)",
            "e(cmd)",
            "e(sstype)",
        ]))
        .optional_scalars(strings(&[
            "e(ss_1)", "e(df_1)", "e(F_1)", "e(ss_2)", "e(df_2)", "e(F_2)", "e(ss_3)", "e(df_3)",
            "e(F_3)", "e(ss_4)", "e(df_4)", "e(F_4)", "e(ss_5)", "e(df_5)", "e(F_5)", "e(ss_6)",
            "e(df_6)", "e(F_6)", "e(ss_7)", "e(df_7)", "e(F_7)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m2_anova_r3_test_persistence_and_terms() {
    let fixture = r#"
clear all
set seed 20261222
set obs 160
gen byte a = 1 + mod(_n, 3)
gen byte b = 1 + mod(ceil(_n / 3), 2)
gen byte c = 1 + mod(ceil(_n / 6), 2)
gen double age = 30 + 10 * rnormal()
gen double x = rnormal()
gen double y = 2.0 + 1.2*(a==2) - 0.5*(a==3) + 0.9*(b==2) + 0.6*(a==2)*(b==2) - 0.7*(c==2) + 0.4*(a==2)*(c==2) + 0.5*age + 0.4*(a==2)*age - 0.015*age*age + 0.6*x + 0.5*(a==2)*x + rnormal()
"#;
    let script = packed_r_script(
        fixture,
        &[
            // `test c.x` (ANOVA term test) vs bare `test x` (linear coefficient test)
            "qui anova y a c.age a#c.age\n\
             test c.age",
            "qui anova y a c.age a#c.age\n\
             test age",
            "qui anova y a b c.age c.x a#c.x\n\
             test c.x",
            "qui anova y a b c.age c.x a#c.x\n\
             test x",
            "qui anova y a b c.age c.x a#c.x\n\
             test c.age c.x",
            // `noconstant` multi-term & quadratic `test`
            "qui anova y a##b##c, noconstant\n\
             test b c",
            "qui anova y a##b##c, noconstant\n\
             test a b",
            "qui anova y a##b##c, noconstant\n\
             test b c b#c",
            "qui anova y a##b##c, noconstant\n\
             test a b / a#b",
            "qui anova y a c.age c.age#c.age, noconstant\n\
             test c.age",
            "qui anova y a c.age c.age#c.age, noconstant\n\
             test age",
            // `test a b` and post-`, sequential` `test a` after data mutations & `clear`
            "qui anova y a b c a#b a#c if _n <= 100\n\
             sort x\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             replace y = 999\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             drop in 1/40\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             expand 2\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             rename y y_renamed\n\
             rename a a_renamed\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             clear\n\
             test a b",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             clear\n\
             test b#a",
            "qui anova y a b c a#b a#c if _n <= 100\n\
             estimates store m_anv\n\
             clear\n\
             ereturn clear\n\
             estimates restore m_anv\n\
             test a b",
            "qui anova y a b a#b if _n <= 100, sequential\n\
             sort x\n\
             test a",
            "qui anova y a b a#b if _n <= 100, sequential\n\
             replace y = 0\n\
             test a",
            "qui anova y a b a#b if _n <= 100, sequential\n\
             drop in 1/40\n\
             test a",
            "qui anova y a b a#b if _n <= 100, sequential\n\
             expand 2\n\
             test a",
            "qui anova y a b a#b if _n <= 100, sequential\n\
             clear\n\
             test a",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_anova_r3_test_persistence_and_terms", script)
        .optional_scalars(strings(&[
            "r(F)", "r(df)", "r(df_r)", "r(ss)", "r(rss)", "r(p)", "r(drop)",
        ]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m2_meta_r3_ties_btwgrres_mh_zc() {
    let fixture = r#"
clear all
set seed 20261223
set obs 15
gen double es = 0.2 + 0.5 * rnormal()
gen double se = 0.1 + 0.15 * runiform()
gen int year = 2000 + floor((_n - 1) / 3)
gen byte grp = 1 + mod(_n, 3)
gen byte grp_sing = cond(_n == 1, 1, cond(_n <= 8, 2, 3))
gen a = 5 + floor(20 * runiform())
gen b = 30 + floor(40 * runiform())
gen c = 4 + floor(15 * runiform())
gen d = 30 + floor(40 * runiform())
"#;
    let script = packed_r_script(
        fixture,
        &[
            // `cumulative(year, descending)` with tied years (without & with `by()`)
            "qui meta set es se\n\
             meta summarize, random(dlaird) cumulative(year, descending)",
            "qui meta set es se\n\
             meta summarize, random(dlaird) cumulative(year, descending by(grp))",
            "qui meta set es se\n\
             meta summarize, random(dlaird) cumulative(year, descending by(grp)) eform",
            // Single-study subgroup under `se(khartung)` and `se(khartung, truncated)`
            "qui meta set es se\n\
             meta summarize, random(dlaird) subgroup(grp_sing) se(khartung)",
            "qui meta set es se\n\
             meta summarize, random(dlaird) subgroup(grp_sing) se(khartung, truncated)",
            // `r(btwgrres)` with 3 groups under binary Mantel-Haenszel (`common` / `fixed`)
            "qui meta esize a b c d, esize(lnoratio)\n\
             meta summarize, common subgroup(grp)",
            "qui meta esize a b c d, esize(lnrratio)\n\
             meta summarize, fixed subgroup(grp)",
            "qui meta esize a b c d, esize(rdiff)\n\
             meta summarize, common subgroup(grp)",
            // Mantel-Haenszel with `zerocells(0.5, all)` on no-zero & with-zero data
            "qui meta esize a b c d, esize(lnoratio) zerocells(0.5, all)\n\
             meta summarize, common",
            "qui meta esize a b c d, esize(lnrratio) zerocells(0.5, all)\n\
             meta summarize, fixed",
            "qui meta esize a b c d, esize(lnoratio) zerocells(0.5, all)\n\
             meta summarize, common subgroup(grp)",
            "replace a = 0 in 1\n\
             qui meta esize a b c d, esize(lnoratio) zerocells(0.5, all)\n\
             meta summarize, common",
            "replace a = 0 in 1\n\
             qui meta esize a b c d, esize(lnoratio) zerocells(0.5, all)\n\
             meta summarize if grp != 2, common",
            "replace a = 0 in 1\n\
             qui meta esize a b c d, esize(lnrratio) zerocells(0.5, all)\n\
             meta summarize, common",
        ],
    );
    let case = DiffCase::workflow("wave2c_m2_meta_r3_ties_btwgrres_mh_zc", script)
        .optional_scalars(strings(&[
            "r(theta)",
            "r(se)",
            "r(ci_lb)",
            "r(ci_ub)",
            "r(tau2)",
            "r(I2)",
            "r(H2)",
            "r(Q)",
            "r(df_Q)",
            "r(p_Q)",
            "r(Q_b)",
            "r(df_Q_b)",
            "r(p_Q_b)",
            "r(z)",
            "r(t)",
            "r(p)",
            "r(N)",
        ]))
        .optional_matrices(strings(&[
            "r(res)",
            "r(res_transf)",
            "r(esgroup)",
            "r(hetgroup)",
            "r(diffgroup)",
            "r(grres)",
            "r(ores)",
            "r(btwgrres)",
            "r(cumul)",
        ]));
    run_bundle(&case);
}

#[test]
fn wave2c_m2_r4_structural_alias_and_khartung() {
    // R4 ANOVA `e()` bundle: structural aliases (`arm##c.dose` with zero dose in control arm,
    // `arm##sex##c.yrs`, empty base cell `a##b##c.x`), rounded unit duplicates (`pop` vs
    // `round(pop/1000)` in factor and pure-continuous models), exact double duplicates
    // (`dose2 = 2*dose`, `x2 = 2*x`), and sequential interaction-before-main-effect ordering.
    let anova_fixture = r#"
clear all
set obs 48
gen int arm = 1 + mod(_n - 1, 3)
gen int sex = 1 + mod(int((_n - 1) / 3), 2)
gen int rep = 1 + int((_n - 1) / 6)
gen double dose = cond(arm == 1, 0, rep)
gen double dose2 = 2 * dose
gen double yrs = cond(arm == 1, 0, rep + 0.5 * sex)
gen double x = 20 + mod(_n * 11, 17)
gen double x2 = 2 * x
gen double pop = 200000 + mod(_n * 7919, 977) * 40000 + mod(_n * 37, 1000)
gen double popk = round(pop / 1000)
gen double y_dose = 5 + 0.4 * dose * (arm == 2) + 0.9 * dose * (arm == 3) + 0.3 * sex + mod(_n * 7, 5)
gen double y_x = 3 + 0.2 * x + 0.1 * x * (arm == 3) + 0.5 * (sex == 2) + mod(_n * 7, 5)
gen double y_pop = pop / 5e6 + 0.4 * (arm == 2) + mod(_n * 7, 5)
"#;
    let anova_script = packed_script(
        anova_fixture,
        &[
            ("anova y_dose arm##c.dose", "y_dose"),
            ("anova y_dose arm##c.dose c.dose2", "y_dose"),
            ("anova y_dose arm##sex##c.yrs", "y_dose"),
            ("anova y_x arm##sex##c.x if !(arm == 1 & sex == 1)", "y_x"),
            ("anova y_pop arm c.pop c.popk", "y_pop"),
            ("anova y_pop c.pop c.popk", "y_pop"),
            ("anova y_x arm sex c.x c.x2", "y_x"),
            ("anova y_x arm#sex arm, sequential", "y_x"),
            ("anova y_x arm#sex sex arm, sequential", "y_x"),
        ],
    );
    let anova_case = DiffCase::workflow("wave2c_m2_r4_anova_structural_alias", anova_script)
        .require_scalars(strings(&[
            "e(N)",
            "e(df_m)",
            "e(df_r)",
            "e(mss)",
            "e(rss)",
            "e(F)",
            "e(cmd)",
            "e(sstype)",
        ]))
        .optional_scalars(strings(&[
            "e(ss_1)", "e(df_1)", "e(F_1)", "e(ss_2)", "e(df_2)", "e(F_2)", "e(ss_3)", "e(df_3)",
            "e(F_3)", "e(ss_4)", "e(df_4)", "e(F_4)", "e(ss_5)", "e(df_5)", "e(F_5)", "e(ss_6)",
            "e(df_6)", "e(F_6)", "e(ss_7)", "e(df_7)", "e(F_7)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-4, 1e-4);
    run_bundle(&anova_case);

    // R4 `r()` bundle: `test c.dose` on structural alias + `meta summarize, se(khartung)`
    // `cumulative()` (row 1 finite z-based p) and `leaveoneout` (K=2 finite z-based p).
    let r_fixture = r#"
clear all
set obs 24
gen int arm = 1 + mod(_n - 1, 3)
gen int rep = 1 + int((_n - 1) / 3)
gen double dose = cond(arm == 1, 0, rep)
gen double y = 5 + 0.4 * dose * (arm == 2) + 0.9 * dose * (arm == 3) + mod(_n * 7, 5)
"#;
    let r_script = packed_r_script(
        r_fixture,
        &[
            "qui anova y arm##c.dose\n\
             test c.dose",
            "clear\n\
             set obs 6\n\
             gen double es = 0.1 * _n\n\
             gen double se = 0.1 + 0.02 * _n\n\
             gen int yr = 2000 + _n\n\
             qui meta set es se\n\
             meta summarize, random(dlaird) se(khartung) cumulative(yr)",
            "clear\n\
             set obs 6\n\
             gen double es = 0.1 * _n\n\
             gen double se = 0.1 + 0.02 * _n\n\
             gen int yr = 2000 + _n\n\
             qui meta set es se\n\
             meta summarize, random(dlaird) se(khartung, truncated) cumulative(yr)",
            "clear\n\
             set obs 2\n\
             gen double es = 0.1 * _n\n\
             gen double se = 0.1 + 0.02 * _n\n\
             qui meta set es se\n\
             meta summarize, random(dlaird) se(khartung) leaveoneout",
            "clear\n\
             set obs 6\n\
             gen double es = 0.1 * _n\n\
             gen double se = 0.1 + 0.02 * _n\n\
             gen byte grp = cond(_n == 1, 1, 2)\n\
             qui meta set es se\n\
             meta summarize, random(dlaird) se(khartung) subgroup(grp)",
        ],
    );
    let r_case = DiffCase::workflow("wave2c_m2_r4_test_and_khartung_p", r_script)
        .optional_scalars(strings(&[
            "r(F)", "r(df)", "r(df_r)", "r(ss)", "r(rss)", "r(theta)", "r(se)", "r(t)", "r(p)",
            "r(N)",
        ]))
        .optional_matrices(strings(&[
            "r(res)",
            "r(esgroup)",
            "r(cumul)",
            "r(leaveoneout)",
        ]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&r_case);
}

#[test]
fn wave2c_m2_r5_anova_panel_did_dose() {
    // R5 ANOVA panel/DiD/dose-response parity bundle: verifies that `before_cols` contains only
    // columns kept in the fit (`kept_raw_set`), preserving main-effect df/F and postestimation
    // `test` across DiD (`treat##post state year`, `treat##post year`, `treat##year state`),
    // nested region/state (`region##c.age state`, `region##female state`, `region##year state`),
    // and three-arm dose-response (`arm##c.mg` with placebo 0, fixed 10mg, flexible dose).
    let panel_fixture = r#"
clear all
set seed 20261217
set obs 12
gen int state = _n
gen int region = 1 + floor((_n - 1) / 4)
gen int treat = mod(_n, 2)
gen int adopt = cond(treat, 2013 + (_n > 6), 0)
expand 8
bysort state: gen int year = 2008 + _n
expand 2
gen int post = year >= 2013
gen int d = adopt > 0 & year >= adopt
gen double wage = 30 + 2*treat + 0.8*(year - 2008) + 1.5*treat*post + 0.3*state + 3*rnormal()
gen int school = 1 + floor((state - 1) / 2)
gen double age = 25 + floor(35 * runiform())
gen int female = runiform() > 0.5
gen int arm = 1 + floor(3 * runiform())
gen double mg = cond(arm == 1, 0, cond(arm == 2, 10, 5 + floor(30 * runiform())))
gen double out = 4 + 0.1*mg + 0.4*(arm == 3) + rnormal()
"#;
    let e_script = packed_script(
        panel_fixture,
        &[
            ("anova wage treat##post year", "wage"),
            ("anova wage post##treat year age", "wage"),
            ("anova wage treat##post i.year state", "wage"),
            ("anova wage treat##post state", "wage"),
            ("anova wage treat##post state year", "wage"),
            ("anova wage treat post treat#post state year", "wage"),
            ("anova wage region##female state", "wage"),
            ("anova wage region##c.age state", "wage"),
            ("anova wage region##year state", "wage"),
            ("anova wage treat##year state", "wage"),
            ("anova wage treat##c.age state", "wage"),
            ("anova wage treat##female school", "wage"),
            ("anova out arm##c.mg", "out"),
            ("anova out arm##c.mg female", "out"),
            ("anova out arm c.mg arm#c.mg age", "out"),
            ("anova out arm##c.mg age, sequential", "out"),
            ("anova out c.mg arm", "out"),
            ("anova out arm c.mg", "out"),
        ],
    );
    let e_case = DiffCase::workflow("wave2c_m2_r5_anova_panel_did_dose", e_script)
        .require_scalars(strings(&[
            "e(N)",
            "e(df_m)",
            "e(df_r)",
            "e(mss)",
            "e(rss)",
            "e(F)",
            "e(cmd)",
            "e(sstype)",
        ]))
        .optional_scalars(strings(&[
            "e(ss_1)", "e(df_1)", "e(F_1)", "e(ss_2)", "e(df_2)", "e(F_2)", "e(ss_3)", "e(df_3)",
            "e(F_3)", "e(ss_4)", "e(df_4)", "e(F_4)", "e(ss_5)", "e(df_5)", "e(F_5)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-4, 1e-4);
    run_bundle(&e_case);

    let r_script = packed_r_script(
        panel_fixture,
        &[
            "qui anova wage treat##post state year\n\
             test treat",
            "qui anova wage treat##post state year\n\
             test post",
            "qui anova wage treat##post state year\n\
             test treat post",
            "qui anova wage treat##post year\n\
             test post",
            "qui anova wage region##c.age state\n\
             test region",
            "qui anova wage treat##year state\n\
             test treat",
            "qui anova out arm##c.mg\n\
             test arm",
            "qui anova out arm##c.mg\n\
             test c.mg",
            "qui anova out arm##c.mg\n\
             test arm#c.mg",
        ],
    );
    let r_case = DiffCase::workflow("wave2c_m2_r5_anova_panel_did_dose_test", r_script)
        .optional_scalars(strings(&["r(F)", "r(df)", "r(df_r)", "r(ss)", "r(rss)"]))
        .tolerances(1e-4, 1e-4);
    run_bundle(&r_case);
}
