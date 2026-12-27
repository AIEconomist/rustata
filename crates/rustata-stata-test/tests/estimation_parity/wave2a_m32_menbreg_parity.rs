//! Clean-room synthetic parity tests for `menbreg`.

use std::fmt::Write;

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// `fit` runs a command and keeps what it leaves in `e()` and `r(table)`.
const DATA: &str = r#"
clear all
set seed 2032
set obs 320
generate int id = ceil(_n / 10)
generate int s = ceil(_n / 40)
foreach v in x z u {
    generate double `v' = rnormal()
}
generate byte d = runiform() > .5
generate double ex = 1 + 3 * runiform()
generate double lx = ln(ex)
bysort id (x): replace u = .5 * u[1]
bysort s (id x): replace u = u + .6 * z[1]
generate int y = floor(exp(.6 + .5 * x - .3 * d + u + .8 * u * z) * -ln(runiform()))
generate int cl = ceil(id / 2)
generate int w = 1 + mod(id, 3)
global tight nolog tolerance(1e-10) ltolerance(1e-12) nrtolerance(1e-10)
program fit
    gettoken i 0 : 0
    capture `0'
    scalar rc`i' = _rc
    if _rc exit
    matrix T`i' = r(table)
    matrix T`i' = T`i'[1..6, 1...]
    mata: weights = 1..cols(st_matrix("e(V)"))
    mata: st_numscalar("covariances", weights * st_matrix("e(V)") * weights')
    matrix S`i' = (e(N), e(ll), e(ll_c), e(chi2_c), e(p_c), e(df_c), e(chi2), e(p), e(df_m), e(k), e(rank), e(converged), covariances)
    local text "`e(cmd)'|`e(cmd2)'|`e(title)'|`e(dispersion)'|`e(family)'|`e(link)'|`e(offset)'|`e(ivars)'|`e(intmethod)'|`e(n_quad)'|`e(vce)'|`e(clustvar)'|`e(depvar)'|`: coleq e(b)'|`: colnames e(b)'"
    mata: st_numscalar("name`i'", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
end
"#;

/// Compares the return code of each command, and the results where Stata takes it.
fn check(case_id: &str, commands: &[(&str, bool)]) {
    let mut script = DATA.to_string();
    let (mut scalars, mut matrices) = (Vec::new(), Vec::new());
    for (i, (command, runs)) in commands.iter().enumerate() {
        writeln!(script, "fit {i} {command}").expect("write to a string");
        scalars.push(format!("scalar(rc{i})"));
        if *runs {
            scalars.push(format!("scalar(name{i})"));
            matrices.extend(["T", "S"].map(|matrix| format!("{matrix}{i}")));
        }
    }
    script.push_str("* @OBSERVE\n");
    let case = DiffCase::new(case_id, script)
        .require_scalars(scalars)
        .require_matrices(matrices)
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

#[test]
fn wave2a_m32_menbreg_mean_dispersion_parity() {
    check(
        "wave2a_m32_menbreg_mean",
        &[
            ("menbreg y x i.d || id:, $tight", true),
            ("menbreg y x, exposure(ex) irr || id:, $tight", true),
            ("menbreg y x, offset(lx) || id: z, $tight", true),
            ("menbreg y x || s: || id:, $tight dispersion(mean)", true),
            ("menbreg y x [fweight = w] || id:, $tight", true),
            ("menbreg y x || id:, $tight vce(robust) level(90)", true),
            ("menbreg y x || id:, $tight vce(cluster cl)", true),
            (
                "menbreg y x || id:, $tight intmethod(mcaghermite) intpoints(5)",
                true,
            ),
            ("menbreg y x if d, $tight", true),
        ],
    );
}

#[test]
fn wave2a_m32_menbreg_constant_dispersion_parity() {
    check(
        "wave2a_m32_menbreg_constant",
        &[
            ("menbreg y x i.d || id:, $tight dispersion(constant)", true),
            ("menbreg y x, exposure(ex) || id:, $tight d(cons) irr", true),
            ("menbreg y x || s: || id:, $tight disp(constant)", true),
            ("menbreg y x || id:, $tight dispersion(c) vce(robust)", true),
            (
                "menbreg y x, $tight dispersion(constant) vce(cluster id)",
                true,
            ),
        ],
    );
}

#[test]
fn wave2a_m32_menbreg_refusals_parity() {
    check(
        "wave2a_m32_menbreg_refusals",
        &[
            ("menbreg", false),
            ("menbreg y x || id:, dispersion(MEAN)", false),
            ("menbreg y x || id:, dispersion(foo)", false),
            ("menbreg y x || id:, dispersion", false),
            (
                "menbreg y x || id:, dispersion(mean) dispersion(constant)",
                false,
            ),
            ("menbreg x y || id:, nolog", false),
            ("menbreg y x || id:, or", false),
            ("menbreg y x, exposure(ex) offset(lx) || id:", false),
            ("menbreg y x [aweight = ex] || id:", false),
        ],
    );
}

/// Predictions in and out of the estimation sample, replays, and commands after the fit.
#[test]
fn wave2a_m32_menbreg_postestimation_parity() {
    let mut script = DATA.to_string();
    let mut matrices = Vec::new();
    for (i, model) in [
        "menbreg y x if id < 28, exposure(ex) || id:, $tight",
        "menbreg y x if id < 28 || s: || id:, $tight dispersion(constant)",
    ]
    .iter()
    .enumerate()
    {
        let steps = [
            "predict double p0",
            "predict double p1, eta",
            "predict double p2, xb",
            "predict double p3, mu fixedonly",
            "predict double p4, stdp",
            "predict double re*, reffects reses(se*)",
            "predict double mode*, reffects ebmodes reses(at*)",
            "tabstat p? re* se* mode* at*, statistics(sum sd) save",
            "matrix P@ = r(StatTotal)",
            "drop p? re* se* mode* at*",
            "noisily menbreg, irr level(90)",
            "matrix R@ = r(table)",
            "putdocx begin",
            "putdocx table t = etable",
            "putdocx describe t",
            "matrix X@ = (r(nrows), r(ncols))",
            "putdocx clear",
            "test x",
            "matrix W@ = (r(chi2), r(p), r(df))",
            "estat ic",
            "matrix I@ = r(S)",
            "estat sd",
            "matrix D@ = r(table)",
        ];
        writeln!(script, "quietly {{\n{model}").expect("write to a string");
        for step in steps {
            writeln!(script, "{}", step.replace('@', &i.to_string())).expect("write to a string");
        }
        script.push_str("}\n");
        matrices.extend(["P", "R", "X", "W", "I", "D"].map(|matrix| format!("{matrix}{i}")));
    }
    // The weights count in the posterior means, not in the modes. A missing one matters where the
    // group is known.
    script.push_str(
        "quietly {
menbreg y x [pw=1/ex] if id < 28 || id:, $tight
predict double w1, reffects
predict double w2, reffects ebmodes reses(w3)
mepoisson y x [fw=1+(s>3)] if id < 28 || id:, $tight
predict double w4, reffects reses(w5)
predict double w6, reffects ebmodes reses(w7)
tabstat w?, statistics(sum sd) save
matrix PW = r(StatTotal)
replace ex = . in 7
replace id = . in 7
menbreg y x [pw=ex] if id < 28 || id:, $tight
capture predict double v1, reffects
matrix RW = (_rc)
replace ex = . in 5
capture predict double v2, reffects
matrix RW = (RW, _rc)
capture predict double v3, reffects ebmodes
matrix RW = (RW, _rc)
}
* @OBSERVE
",
    );
    matrices.extend(["PW", "RW"].map(String::from));
    let case = DiffCase::new("wave2a_m32_menbreg_postestimation", script)
        .require_matrices(matrices)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// The curvature at the mode counts in the Laplace approximation, and with `dispersion(constant)`
/// single observations can have one of the wrong sign.
#[test]
fn wave2a_m32_menbreg_laplace_parity() {
    let commands = "quietly {
menbreg y x || id:, $tight dispersion(constant) intmethod(laplace)
matrix L1 = (e(ll), e(b))
generate int a = mod(_n, 6)
generate int ya = y + cond(mod(a, 2), floor(6 * runiform()), 0)
menbreg ya x || _all: R.a || s:, $tight dispersion(constant)
matrix L2 = (e(ll), e(b))
}
* @OBSERVE
";
    let case = DiffCase::new("wave2a_m32_menbreg_laplace", format!("{DATA}{commands}"))
        .require_matrices(["L1", "L2"])
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Without overdispersion the model is that of `mepoisson`, with one more parameter. Stata's own
/// result is not steady here: on some of these data it stops with r(430).
#[test]
fn wave2a_m32_menbreg_without_overdispersion() {
    let mut session = StataSession::new(std::env::temp_dir());
    let commands = "generate int even = round(exp(1 + .3 * x + u))
mepoisson even x || id:
scalar rank = e(rank)
matrix P = (_b[x], _se[x], _b[_cons], _se[_cons], el(e(b), 1, 3), e(ll))
foreach dispersion in mean constant {
    menbreg even x || id:, dispersion(`dispersion')
    assert e(converged) == 1 & e(rank) == rank + 1
    matrix N = (_b[x], _se[x], _b[_cons], _se[_cons], el(e(b), 1, 4), e(ll))
    assert mreldif(P, N) < 1e-6
}
";
    session.run_script(&format!("{DATA}{commands}")).unwrap();
}

/// What is not implemented stops.
#[test]
fn wave2a_m32_menbreg_not_implemented() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(DATA).unwrap();
    let command = "menbreg y x || id:, constraints(1)";
    let wrong = session.run_script(command).unwrap_err();
    assert_eq!(wrong.rc(), 199, "{wrong:?}");
}
