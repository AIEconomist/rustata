//! Clean-room synthetic parity tests for `vce(bootstrap)` and `stsum`.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const HEAD: &str = r#"
clear all
set seed 279
set obs 240
generate int id = ceil(_n / 4)
generate byte tt = mod(_n - 1, 4) + 1
generate byte g = mod(id, 12)
generate byte st = id > 30
generate double u = rnormal()
bysort id (tt): replace u = u[1]
foreach v in x z e {
    generate double `v' = rnormal()
}
generate double y = 1 + .6 * x - .3 * z + .5 * u + e
generate byte b = .9 * x + .2 * z + .4 * u + e > 0
generate byte o = 1 + (y > 0) + (y > 1.5)
generate int cnt = floor(-ln(runiform()) * exp(.5 + .4 * x))
generate double en = .7 * z + .5 * e + rnormal()
generate double yen = .5 * en + .4 * x + e
generate double dur = -ln(runiform()) * exp(-.4 * x) + .01
generate byte died = runiform() < .7
generate byte w = 1 + mod(_n, 3)
xtset id tt
stset dur, failure(died)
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
        .require_addons(["estout"])
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}

/// Every command is one row of `F`: its return code, the numbers a user reads, and a checksum of
/// the names in `e()`. `setup` commands stand in front of a `;`.
fn fits(name: &str, commands: &[&str]) {
    let mut body = format!("matrix F = J({}, 13, .)\n", commands.len());
    for (row, command) in (1..).zip(commands) {
        let (setup, command) = command.rsplit_once("; ").unwrap_or(("", command));
        let setup = setup.replace("; ", "\n");
        body += &format!(
            r#"{setup}
capture {command}
matrix F[{row}, 1] = _rc
if !_rc {{
    matrix F[{row}, 2] = (e(N), e(N_reps), e(N_clust), e(N_strata), e(chi2), e(df_m), e(rank), e(df_r))
    mata: k = 1::cols(st_matrix("e(b)"))
    mata: st_matrix("all", (st_matrix("e(b)") * k, k' * st_matrix("e(V)") * k))
    matrix F[{row}, 10] = all, r(table)[1, 1]
    digest F {row} 13 "`: colnames e(b)'|`: coleq e(b)'|`e(cmdline)'|`e(cmd)'|`e(prefix)'|`e(vce)'|`e(vcetype)'|`e(clustvar)'|`e(cluster)'|`e(strata)'|`e(chi2type)'|`e(cmdname)'"
}}
"#
        );
    }
    run(name, &body, "F");
}

#[test]
fn aie279_m26_vce_bootstrap_cross_section_parity() {
    fits(
        "aie279_m26_vce_bootstrap_cross_section",
        &[
            "regress y x z i.st, vce(bootstrap)",
            "reg y x z if g < 9, vce(boot, reps(6) seed(5)) level(90)",
            "areg y x z, absorb(g) vce(bootstrap, reps(6) strata(st) nodots)",
            "logit b x z, or vce(bs, reps(6) mse)",
            "logistic b x z in 5/220, vce(bstrap, reps(6))",
            "ologit o x z, vce(bootstrap, reps(6)) or",
            "mlogit o x z, baseoutcome(1) rrr vce(bootstrap, reps(6))",
            "poisson cnt x z, irr vce(bootstrap, reps(6) seed(4))",
            "nbreg cnt x z, vce(bootstrap, reps(6))",
            "glm cnt x z, family(poisson) efo vce(bootstrap, reps(6))",
            "ivregress 2sls yen x (en = z), vce(bootstrap, reps(6))",
            "nl (y = {a} + {b} * x), vce(bootstrap, reps(6))",
            "xtset, clear; regress y x z, vce(bootstrap, reps(6) cluster(g))",
            "regress y x z, cluster(g) vce(bootstrap, reps(6))",
            "generate byte r = _n == 3; replace x = 0 if r; bootstrap, reps(9): mean x, over(r)",
        ],
    );
}

#[test]
fn aie279_m26_vce_bootstrap_panels_parity() {
    fits(
        "aie279_m26_vce_bootstrap_panels",
        &[
            "xtreg y x z, fe vce(bootstrap, reps(6) seed(3))",
            "xtreg y x z if g > 2, re vce(bootstrap, reps(6) strata(st))",
            "xtreg y L.x z, fe vce(bootstrap, reps(6))",
            "replace yen = . if id == 3; xtivreg yen x (en = z), fd vce(bootstrap, reps(6))",
            "xtset id; xtlogit b x z, fe or vce(bootstrap, reps(6))",
            "clogit b x z, group(id) vce(bootstrap, reps(6))",
            "xtset, clear; xtreg y x z, fe i(id) vce(bootstrap, reps(6))",
            "generate byte rare = id == 3; xtreg y x i.rare, fe vce(bootstrap, reps(6))",
            "xtset id; bootstrap, reps(9) cluster(id) idcluster(i2): xtreg y x i.rare, fe i(i2)",
            "stcox x z, vce(bootstrap, reps(6))",
            "streg x z, distribution(weibull) vce(bootstrap, reps(6))",
            "bysort id (tt): generate double upto = sum(dur); stset upto, id(id) failure(died) \
             exit(time .); stcox x z, vce(bootstrap, reps(6))",
            "xtset id tt; xtnbreg cnt x z, fe irr vce(bootstrap, reps(6) strata(st))",
            "xtreg y x i.st##c.x i.rare, fe vce(bootstrap, reps(9))",
            "logit b x x i.rare if sqrt(abs(x)) < 1.5 & x > x[1] - 9, vce(bootstrap, reps(9))",
            "stset dur, f(died); streg x, distribution(exponential) time trat vce(boot, reps(6))",
            "generate a_n = g; gsort -y; xtreg y x if a_n < 9, fe vce(bootstrap, reps(6))",
        ],
    );
}

#[test]
fn aie279_m26_vce_bootstrap_refusals_parity() {
    let refusals = "\
        regress y x, vce(boo, reps(3)); regress y x, vce(BOOTSTRAP); regress y x, @ robust; \
        regress y x, vce(bootstrap, reps(1)); regress y x, vce(bootstrap) vce(robust); \
        regress y x [fw = w], @; regress y x if g > 99, @; regress y L.x, @; mlogit o x, @; \
        regress y x, vce(bootstrap, reps(3) cluster(g)); bysort st: regress y x, @; \
        regress y x, vce(bootstrap, reps(3) cluster(g)) cluster(id); clogit b x, group(id) @; \
        clogit b x, group(s) @; regress y x, vce(bootstrap, reps(3) foo); regress y x, @ foo; regress y x, @ level(5); \
        xtreg y x, fe vce(bootstrap, reps(3) cluster(id)); rreg y x, @; \
        xtreg y x, fe vce(bootstrap, reps(3) strata(tt)); qreg y x, vce(bootstrap, reps(3) foo)";
    let mut body = String::from("generate str4 s = string(id)\n");
    let full = |call: &str| call.trim().replace('@', "vce(bootstrap, reps(3))");
    for call in refusals.split("; ") {
        body += &format!("codes R {}\n", full(call));
    }
    body += r#"
stset dur [pw = w], failure(died)
codes R stcox x, vce(bootstrap, reps(3))
tempfile draws
quietly logit b x z, vce(bootstrap, reps(5) seed(2) saving("`draws'"))
matrix P = e(rank), e(ci_percentile)[1, 1], e(se)[1, 1], e(b_bs)[1, 2]
test x = z
matrix P = P, r(chi2), r(p)
predict double hat
summarize hat
matrix P = P, r(mean), r(sd)
quietly count if e(sample)
matrix P = P, r(N)
quietly ologit o x i.st, vce(bootstrap, reps(6) seed(2))
margins, dydx(x) predict(outcome(1))
matrix P = P, r(b), r(V), e(cat)
quietly esttab using t.csv, se replace
mata: st_matrix("T", sum(strpos(cat("t.csv"), "(0)") :> 0))
use "`draws'", clear
summarize b_b_x
matrix P = P, r(N), r(mean)
"#;
    run("aie279_m26_vce_bootstrap_refusals", &body, "R P T");
    // Refused here on purpose: the numbers would differ from Stata's.
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(HEAD).unwrap();
    for command in "xtnbreg cnt x z, re @; xtreg y L.x if g < 9, fe @; regress y ib(freq).g, @; \
        regress y x, vce(bootstrap, reps(3) cluster(g) idcluster(id)); \
        regress y x if e(sample), @; logit b x if z < r(mean), @; \
        regress y x\nregress y x if x < _b[x], @; xtreg y x if runiform() < .7, fe @; \
        gsort -y\nxtreg y x in 9/200, fe @; xtreg y x if x > x[1], fe @"
        .split("; ")
    {
        let refusal = session.run_script(&full(command)).unwrap_err();
        assert_eq!(refusal.rc(), 199, "{command}");
    }
    // Two groups whose names read the same.
    let names = "generate p = cond(st, \"a b\", \"a\")\ngenerate q = cond(st, \"c\", \"b c\")\n";
    session
        .run_script(&format!("{names}stsum, by(p q)"))
        .unwrap();
    assert_eq!(session.output().matches("a b c | ").count(), 2);
}

#[test]
fn aie279_m26_stsum_parity() {
    let settings = [
        ("stset dur, failure(died)", "g < 9"),
        ("stset dur [fw = w], f(died) enter(time dur / 3)", "tt > 1"),
        ("stset cnt [pw = w], failure(died) scale(2)", "x < 1"),
        ("stset upto, id(id) failure(died) exit(time .)", "id < 40"),
        ("stset id", "_n < 3"),
    ];
    let mut body = String::from(
        r#"
bysort id (tt): generate double upto = sum(dur)
generate str2 word = cond(g < 4, "a", cond(g < 11, "bb", ""))
generate wave = cond(tt == 4, .a, tt / 10)
program take
    capture `0'
    matrix S = nullmat(S) \ (_rc, r(N_sub), r(risk), r(ir), r(p25), r(p50), r(p75), `: word count `: r(scalars)'')
end
"#,
    );
    for (setting, condition) in settings {
        body += &format!("quietly {setting}\n");
        for call in ";if @;, by(st) nosh;if @, by(word);in 7/90, by(wave st) show".split(';') {
            body += &format!("take stsum {}\n", call.replace('@', condition));
        }
    }
    body += "take bysort st: stsum if !st\ntake by st, rc0: stsum if !st\n";
    let refusals = "stsum x; stsum [fw = w]; stsum, by(st) by(st); stsum, by(nosuch); stsum, nos; \
        stsum, noshow show; stsum, level(90); stsum if g > 99; stsu; STSUM; by st: stsum; \
        bysort st: stsum, by(tt); quietly stsum, by(g)";
    for call in refusals.split("; ") {
        body += &format!("codes R {}\n", call.trim());
    }
    body += "drop _all\nset obs 3\ngenerate x = 1\ncodes R stsum\n";
    run("aie279_m26_stsum", &body, "S R");
}
