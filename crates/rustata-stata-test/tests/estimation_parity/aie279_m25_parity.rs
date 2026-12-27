//! Clean-room synthetic parity tests for `eivreg`, `vif` after commands other than `regress`,
//! `estat eqgof` after `sem`, and `estat` with a renamed instrument.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Every call is one row of a matrix: its return code, numbers, and a checksum of the texts.
const HEAD: &str = r#"
clear all
set seed 279
set obs 90
generate id = _n
tsset id
generate g = mod(_n, 3)
generate p = ceil(_n / 9)
generate t = mod(_n, 9)
generate double f = rnormal()
foreach v in x1 x2 x3 z1 z2 {
    generate double `v' = .6 * f + rnormal()
}
generate double x2long = 5000 + x2 + .2 * x1
generate double e1 = z1 - z2 + rnormal()
generate double y = 1 + x1 - x2 + .5 * x3 + e1 + rnormal()
generate double y2 = .5 * y - x3 + 2 * rnormal()
generate byte d = y > 1
generate int fw = mod(_n, 4)
generate double aw = 1 / (1 + mod(_n, 7))
generate double twice = 2 * x1
generate double near = x1 + 1e-6 * x2
generate str1 s = "a"
generate double gap = x1 if t != 5
program digest
    args into row column text
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix `into'[`row', `column'] = digest
end
program codes
    gettoken into 0 : 0
    capture `0'
    matrix `into' = nullmat(`into') \ _rc
end
"#;

fn run(name: &str, body: &str, matrices: &str) {
    let case = DiffCase::new(name, format!("{HEAD}{body}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}

#[test]
fn aie279_m25_eivreg_parity() {
    let fits = [
        "y x1 x2 x3, reliab(x1 .85)",
        "y x1 x2long x3 [aw=aw], r(x2l .9 x1, .85) level(90)",
        "y x1 x2long x3 [fw=fw] if id > 9, rel(x1 9e-1 x3 +.95)",
        "y i.g##c.x3 gap, r(gap .8) coeflegend",
        "y x3 i.g x1 [w=fw] in 2/80, r() level()",
        "L.y x1",
        "y x1 x2, r(x1 .1)",
        "y x1 x2, r(x1 1.1)",
        "y x1 twice",
        "y x1 near, r(x1 .9)",
        "y x1 s",
        "y 0b.g, level(90) level(80)",
        "y x2 o.x1 x3, r(x1 .9 x3 9d-1)",
        "y x1, level() level(80)",
    ];
    let refusals = "y; y, r(x1 .8); y x1, r(x1); y x1, r(.8); y x1, r(x2 .8); y x1, r(no .8); \
        y x1, r(c.x1 .8); y x1 x2, r(x1 .9, x2 .8); y c.x1##c.x2, r(x1 .9); y x* x1, r(x3 .9); \
        y i.g x1, r(g .9); y x1 [pw=aw]; y x1 [fw=aw]; \
        y x1, vce(robust); y x1, noconstant; y x1, r(x1 .8) r(x1 .8); y x1 if id > 900; y x1 in 1/2; \
        y ibn.g; y x1 twice, r(x1 foo); y x1, r(x2 .8 x1 foo); \
        y x1 g#c.x2, r(g .9); y x1, noci nopvalues; y x1, cformat(foo); y x1, level(5); \
        y x1, level(80) level(80) level(80); y x1, level( )";
    let mut body = String::from("matrix F = J(14, 14, .)\n");
    for (row, fit) in (1..).zip(fits) {
        body += &format!(
            r#"ereturn clear
capture eivreg {fit}
matrix F[{row}, 1] = _rc
if !_rc {{
    matrix F[{row}, 2] = (e(N), e(df_m), e(df_r), e(F), e(r2), e(rmse), e(rank))
    mata: k = 1::cols(st_matrix("e(b)"))
    mata: st_matrix("all", (st_matrix("e(b)") * k, k' * st_matrix("e(V)") * k, trace(st_matrix("e(V)"))))
    matrix F[{row}, 9] = (all, r(table)["ul", 1], r(level))
    digest F {row} 14 "`e(rellist)'|`: colfullnames e(b)'|`e(cmdline)'|`e(depvar)'|`e(wtype)'|`e(wexp)'|`e(predict)'|`e(marginsok)'|`: colfullnames e(V)'"
}}
"#
        );
    }
    for call in refusals.split("; ") {
        body += &format!("quietly regress y x1\ncodes R eivreg {}\n", call.trim());
    }
    body += r#"
quietly eivreg y x1 i.g x3, r(x1 .9)
predict double hat if id < 50
quietly summarize hat
matrix P = (r(N), r(mean), r(sd))
test x1 = x3
matrix P = P, r(F), r(p), r(df_r)
lincom x1 - 2 * x3
matrix P = P, r(estimate), r(se)
eivreg, level(80)
matrix P = P, r(table)["ll", 1], r(level)
codes R eivreg, foo
codes R eivreg, r(x1 .8)
codes R eivreg if g
codes R linktest
foreach call in "x1, r(x1 1.1)" "x1 x1" "nothere" "x1, r(x1 .9) foo" {
    quietly summarize x1
    capture eivreg y `call'
    matrix P = P, r(N)
}
quietly regress y x1
codes R eivreg
"#;
    run("aie279_m25_eivreg", &body, "F R P");
}

#[test]
fn aie279_m25_vif_parity() {
    let fits = "regress y x1 x2 x3; regress y; regress y x1 x2 x3, noconstant; anova y g c.x1 c.x2; \
        logit d x1 x2 x3 [pw=aw]; logit d; probit d i.g c.x1##c.x2; poisson fw x1 x2 twice x3, vce(cluster p); \
        areg y x1 x2 i.t [aw=aw], absorb(p); xtreg y L.x1 x2 x3, fe; xtreg y x1 x2 x3, re; \
        ivregress 2sls y x1 x2 (e1 = z1 z2) if t < 7; glm y x1 gap x3; qreg y x1 x2 x3; \
        newey y x1 x2 x3, lag(1) force; nbreg fw x1 x2 x3; ologit g x1 x2 x3; svy: regress y x1 x2; \
        regress y x1 x2, vce(jackknife); eivreg y x1 x2 x3 [fw=fw], r(x1 .9)";
    let mut body = String::from("xtset p t\nsvyset p\nmatrix V = J(80, 6, .)\n");
    let calls = ["estat vif", "estat vif, uncentered", "vif", "vif, unc"];
    for (i, fit) in fits.split("; ").enumerate() {
        body += &format!("quietly {}\n", fit.trim());
        for (j, call) in calls.iter().enumerate() {
            let row = 4 * i + j + 1;
            body += &format!(
                r#"capture {call}
matrix V[{row}, 1] = _rc
if !_rc {{
    forvalues j = 1/4 {{
        matrix V[{row}, 1 + `j'] = r(vif_`j')
    }}
    digest V {row} 6 "|`r(name_1)'|`r(name_2)'|`r(name_3)'|`r(name_4)'|`r(name_5)'|`r(name_9)'"
}}
"#
            );
        }
    }
    body += "quietly logit d x1 x2\n";
    for call in ["vif, un", "vif, UNC", "vif, unc unc", "vif x1"] {
        body += &format!("codes R {call}\n");
    }
    body += "drop d\ncodes R vif, uncentered\ndrop x1\ncodes R vif, uncentered\n";
    run("aie279_m25_vif", &body, "V R");
}

#[test]
fn aie279_m25_eqgof_and_renamed_instrument_parity() {
    let models = [
        "(y <- x1 x2) (y2 <- y x3)",
        "(y <- x1 y2) (y2 <- y x2) [fw=fw], nomeans",
        "(F -> x1@1 x2@1 x3@1) (F <- z1)",
        "(y <- x1@0) (y2 <- x2@0), cov(e.y*e.y2)",
        "(y <- y2@.5) (y2 <- ), vce(robust)",
        "(gap <- x2 x3) (y <- gap) (y2 <- x2@0), method(mlmv)",
    ];
    let mut body = String::new();
    for (i, model) in models.iter().enumerate() {
        body += &format!(
            "quietly sem {model}\nestat eqgof\nmatrix E{i} = r(eqfit)\nmatrix C = nullmat(C) \\ (r(CD), r(N_groups), r(nobs)[1, 1])\n"
        );
    }
    for call in [
        "eqgof, format(%5.2f)",
        "eqg, for()",
        "eq",
        "EQGOF",
        "eqgof y",
        "eqgof, foo",
        "eqgof, format(foo)",
    ] {
        body += &format!("codes R estat {call}\n");
    }
    body += "quietly regress y x1\ncodes R estat eqgof\n";
    // Stata reads the old name of an instrument as an abbreviation of the new one.
    for change in [
        "rename z1 z1_new",
        "rename z1 k1",
        "set varabbrev off",
        "drop z1",
    ] {
        body += &format!(
            "preserve\nquietly ivregress 2sls y x1 (e1 = z1 z2)\n{change}\nforeach s in overid endogenous firststage {{\ncodes R estat `s'\n}}\nrestore\nset varabbrev on\n"
        );
    }
    let matrices = "E0 E1 E2 E3 E4 E5 C R";
    run("aie279_m25_eqgof", &body, matrices);
}
