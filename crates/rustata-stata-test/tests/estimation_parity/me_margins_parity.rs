//! `margins` after multilevel models of counts, and what `margins` posts and labels.

use std::fmt::Write;

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// `grab` runs a command and keeps its return code and what it leaves in `r()`.
pub(super) const DATA: &str = r#"
clear all
set seed 3307
set obs 360
generate int id = ceil(_n / 12)
generate int s = ceil(id / 5)
foreach v in x z u {
    generate double `v' = rnormal()
}
generate byte g = 1 + mod(_n, 3)
generate byte h = 1 + mod(floor(_n / 3), 4)
replace h = 1 if g == 3 & h == 4
generate byte part = mod(_n, 4) == 0
generate gm = g if _n > 9
generate byte quarter = mod(_n, 4)
generate byte half = _n > 120
generate byte w = 2 - half
generate byte block = mod(floor(_n / 4), 2) + (quarter > 1)
generate byte wz = mod(_n, 5)
generate wm = mod(_n, 4) if mod(_n, 9) > 0
generate double ex = 1 + 2 * runiform()
generate double lx = ln(ex)
bysort id (x): replace u = .6 * u[1]
bysort id (x): generate double v = .3 * z[1]
generate int y = floor(exp(.6 + .4 * x - .2 * (g == 3) + u + v * x) * -ln(runiform()))
generate byte yb = runiform() < invlogit(-.2 + .5 * x + .3 * (g == 2) + 2 * u)
generate byte yo = 1 + (y > 0) + (y > 2)
generate double c = 2 + x + .3 * g + rnormal()
generate double réel = x
global tight nolog tolerance(1e-10) ltolerance(1e-12) nrtolerance(1e-10)
program grab
    gettoken i 0 : 0
    capture `0'
    scalar rc`i' = _rc
    if _rc exit
    matrix B`i' = r(b)
    matrix C`i' = vecdiag(r(V))
    matrix S`i' = (r(N), r(k_margins), r(k_predict), r(balanced))
    local text "`r(expression)'|`r(predict1_label)'|`r(predict_label)'|`r(emptycells)'|`r(derivatives)'|`r(xvars)'|`: colfullnames r(b)'"
    mata: st_numscalar("name`i'", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
end
"#;

/// Compares the return code of every command that starts with `margins`, and the results where
/// Stata takes it. The other lines run as they are.
pub(super) fn check(case_id: &str, commands: &[&str], tolerance: f64) {
    let mut script = format!("{DATA}quietly {{\n");
    let (mut scalars, mut matrices) = (Vec::new(), Vec::new());
    let mut i = 0;
    for command in commands {
        let Some((words, refused)) = command
            .strip_prefix("no ")
            .map(|words| (words, true))
            .or(command.starts_with("margins").then_some((*command, false)))
        else {
            writeln!(script, "{command}").expect("write to a string");
            continue;
        };
        writeln!(script, "grab {i} {words}").expect("write to a string");
        scalars.push(format!("scalar(rc{i})"));
        if !refused {
            scalars.push(format!("scalar(name{i})"));
            matrices.extend(["B", "C", "S"].map(|matrix| format!("{matrix}{i}")));
        }
        i += 1;
    }
    script.push_str("}\n* @OBSERVE\n");
    let case = DiffCase::new(case_id, script)
        .require_scalars(scalars)
        .require_matrices(matrices)
        .tolerances(tolerance, tolerance);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

/// The mean of a count is averaged over the random effects.
#[test]
fn margins_after_mepoisson_parity() {
    check(
        "me_margins_mepoisson",
        &[
            "mepoisson y x i.g || s: || id:, $tight",
            "margins",
            "margins g, at(x = (0 1))",
            "margins, dydx(*)",
            "margins g, predict(mu fixedonly)",
            "margins g, predict(xb)",
            "margins, predict(eta) over(h)",
            "margins, expression(ln(predict(mu))) subpop(part)",
            "margins g, pwcompare",
            "margins r.g",
            "no margins, predict(n)",
            "no margins, predict(reffects)",
            "mepoisson y x i.g, offset(lx) || id: x, covariance(unstructured) $tight",
            "margins",
            "margins, dydx(x) at(x = (-1 1))",
            "margins, eyex(x)",
            "margins g, predict(mu nooffset)",
            "margins g, predict(eta nooffset)",
            "estimates store fit",
            "regress y x",
            "estimates restore fit",
            "margins g",
            // The variance of the slope counts, but there is no margin at values of `z`.
            "mepoisson y x i.g || id: z, $tight",
            "margins g, dydx(x)",
            "no margins, dydx(z)",
            "no margins, at(z = 0)",
            "mepoisson y réel i.g if x < 2 || id: réel, vce(cluster id) $tight",
            "margins, dydx(réel)",
        ],
        1e-6,
    );
}

#[test]
fn margins_after_menbreg_and_melogit_parity() {
    check(
        "me_margins_menbreg_melogit",
        &[
            "menbreg y x i.g, exposure(ex) || id: x, $tight",
            "margins",
            "margins g, dydx(x)",
            "margins, predict(mu nooffset) at(x = 0)",
            "margins g, predict(xb)",
            "no margins, predict(pr(0))",
            "menbreg y x i.g || id:, dispersion(constant) $tight",
            "margins g",
            "margins, dydx(*)",
            "melogit yb x i.g || id: x, covariance(unstructured) intpoints(5) $tight",
            "margins g",
            "margins, dydx(x)",
            "margins g, predict(eta)",
            "margins, at(x = 0) predict(mu fixedonly)",
            "melogit yb x i.g || s: || id:, $tight",
            "margins g, dydx(x)",
        ],
        1e-5,
    );
}

/// A factor of the fixed part keeps its values in the random part under `at()`, `atmeans` and
/// `asbalanced`.
#[test]
fn margins_with_random_slopes_of_levels_parity() {
    check(
        "me_margins_levels",
        &[
            "generate int count = floor(exp(.6 + .4 * x + u + 3 * v * (g == 2)) * -ln(runiform()))",
            "mepoisson count x i.g i.part || id: 2.g, intpoints(11) $tight",
            "margins",
            "margins g",
            "margins, at(g = 2)",
            "margins part, at(g = (1 2))",
            "margins g, at(x = 0 part = 1)",
            "margins, at(g = 2 x = 0 part = 1)",
            "margins, atmeans",
            "margins part, asbalanced",
            "margins, dydx(g) at(x = 1)",
            "margins, dydx(x) at(g = 2)",
            "margins, expression(ln(predict(mu))) at(g = 2)",
            "replace count = floor(exp(.6 + .4 * x + u + 3 * v * part) * -ln(runiform()))",
            "mepoisson count x i.part, offset(lx) || id: part, intpoints(11) $tight",
            "margins, atmeans",
            "margins, at(part = 1 x = 0)",
            "margins, at(part = 1 x = 0) predict(mu nooffset)",
            "replace count = floor(exp(.6 + .4 * x + u + 3 * v * (g == 2)) * -ln(runiform()))",
            "mepoisson count x g || id: 2.g, intpoints(11) $tight",
            "margins, at(g = (0 2 5))",
            "margins, dydx(x) at(g = 2)",
            "margins, at(g = 1.5) predict(xb)",
            "margins, dydx(g) expression(2 * predict(xb))",
            "no margins, at(g = 1.5)",
            "no margins, at(g = -1)",
            "no margins, dydx(g)",
            "no margins, dydx(*) predict(eta)",
            "no margins, at(g = 1.5) predict(mu fixedonly)",
            "no margins, at(g = 2) at(g = 2.5) expression(2 * predict(mu))",
            // The slope of one indicator is that of the fixed part.
            "mepoisson count x 2.g || id: 2.g, intpoints(11) $tight",
            "margins, dydx(*)",
            "margins, dydx(2.g) at(g = 2)",
            "margins g",
            "mepoisson count x i.g || id: 2.g, intpoints(11) $tight",
            "margins, dydx(2.g)",
            "margins, dydx(g) continuous",
            // A factor and a number in the fixed part.
            "mepoisson count x i.g c.g#c.x in 1/359 || id: 2.g, intpoints(11) $tight",
            "margins, dydx(x)",
            "margins g, predict(eta)",
            "margins, atmeans predict(xb)",
            "generate year = 2000 + g",
            "generate byte bin = runiform() < invlogit(-.3 + .5 * x + 2 * u + 5 * v * (g == 2))",
            "melogit bin x i.year c.year#c.x || id: 2002.year, intpoints(11) $tight",
            "margins, atmeans predict(eta)",
            "margins, atmeans predict(mu fixedonly)",
            "margins, over(part) atmeans predict(eta)",
        ],
        1e-5,
    );
}

/// The size of a random slope's variable does not matter.
#[test]
fn margins_with_large_random_slopes_parity() {
    check(
        "me_margins_large_slopes",
        &[
            "clear",
            "set type double",
            "set seed 9901",
            "set obs 200",
            "generate int id = ceil(_n / 10)",
            "generate x = rnormal()",
            "generate unused = rnormal()",
            "bysort id (x): generate u = .6 * rnormal() if _n == 1",
            "bysort id (x): replace u = u[1]",
            "bysort id (x): generate v = .5 * rnormal() if _n == 1",
            "bysort id (x): replace v = v[1]",
            "generate byte yb = runiform() < invlogit(.2 + .9 * x + 1.2 * u + v * x)",
            "generate big = 1e5 * x",
            "generate huge = 1e6 * x",
            "melogit yb big || id: big, intpoints(5) nolog",
            "margins",
            "margins, at(big = 1e5)",
            "melogit yb huge || id: huge, intpoints(5) nolog",
            "margins",
            "margins, at(huge = (-1e6 1e6))",
        ],
        1e-5,
    );
}

/// Without random effects, `predict(xb nooffset)` leaves out the offset.
#[test]
fn margins_without_offset_parity() {
    check(
        "me_margins_nooffset",
        &[
            "melogit yb x, offset(lx) $tight",
            "margins, predict(xb nooffset)",
            "margins, at(x = 0) predict(xb nooffset)",
            "margins, predict(xb nooffset) predict(xb)",
            "mepoisson y x i.g, exposure(ex) $tight",
            "margins g, predict(xb nooffset)",
            "margins, dydx(x) predict(mu nooffset)",
        ],
        1e-6,
    );
}

/// `margins, post` marks the rows it used, and `r(balanced)` compares the levels of each factor.
#[test]
fn margins_posted_sample_and_balance_parity() {
    let posts = [
        ("regress c x i.gm", "margins, noesample post"),
        ("regress c x i.g in 1/200", "margins if x > 0, post"),
        (
            "regress c x i.g in 1/200",
            "margins if x > 0, noesample post",
        ),
        ("regress c x i.g in 1/200", "margins r.g, noesample post"),
        ("regress c x i.g in 1/200", "margins g, pwcompare post"),
        ("regress c x i.g in 1/200", "margins g, over(gm) post"),
        (
            "regress c x i.g in 1/200",
            "margins, noesample subpop(part) over(gm) post",
        ),
        ("regress c x i.g in 1/200", "margins g [fw = wz], post"),
        (
            "regress c x i.g in 1/200",
            "margins g [pw = wz], noesample post",
        ),
        (
            "svyset [pw = wz]\nsvy: regress c x i.g in 1/200",
            "margins g, subpop(part) over(gm) post",
        ),
        ("svy: regress c x i.g in 1/200", "margins g, over(gm) post"),
        (
            "regress c x i.g in 1/200",
            "margins g [iw = wz], subpop(part) post",
        ),
        ("regress c x i.g in 1/200", "margins g [iw = wz], post"),
        ("regress c x i.g in 1/200", "margins g [iw = wm], post"),
        ("regress c x i.g [iw = wm]", "margins, over(gm) post"),
        (
            "ologit yo x i.g in 1/200",
            "margins g [iw = wm], predict(outcome(2)) post",
        ),
        (
            "logit yb x i.g in 1/200",
            "margins, dydx(*) subpop(if e(sample) & x > _b[x]) post",
        ),
        (
            "ologit yo x i.g in 1/200",
            "margins g if part, predict(outcome(1)) post",
        ),
        (
            "mlogit yo x i.g in 1/200",
            "margins, noesample subpop(part) predict(outcome(1)) post",
        ),
        (
            "mepoisson y x i.g in 1/200 || id:, $tight",
            "margins g, noesample post",
        ),
    ];
    // `part` has 90 of 360 rows in each group of `quarter`; `half` is unbalanced, `w` balances it.
    let balance = [
        ("regress c i.g##i.part", "margins g#part"),
        ("regress c x i.g##i.part", "margins g part"),
        ("regress c x i.h", "margins h"),
        ("regress c x i.h", "margins h, asbalanced"),
        ("regress c x i.quarter", "margins quarter"),
        ("regress c x i.quarter", "margins quarter, over(g)"),
        ("regress c x i.quarter", "margins quarter, over(h)"),
        ("regress c x i.quarter [pw = ex]", "margins quarter"),
        ("regress c x i.half [pw = w]", "margins half"),
        ("regress c x i.half [pw = w]", "margins half, noweights"),
        ("regress c x i.half", "margins half [fw = w]"),
        ("regress c x i.half", "margins half [fw = w], at(x = 0)"),
        ("regress c x i.half", "margins half [fw = w], atmeans"),
        (
            "regress c x i.half",
            "margins half [fw = w], at(x = 0) at((mean) x)",
        ),
        (
            "regress c x i.part i.half",
            "margins half [fw = w], at(x = 0)",
        ),
        (
            "regress c x i.block##i.quarter",
            "margins block, over(quarter)",
        ),
        ("regress c x i.h", "margins i(2 3).h"),
        ("regress c x i.h", "margins i(1 2).h"),
        (
            "ologit yo x i.half [pw = w]",
            "margins half, predict(outcome(2))",
        ),
        (
            "mlogit yo x i.half [fw = w]",
            "margins half, predict(outcome(2))",
        ),
        (
            "mlogit yo i.half [fw = w]",
            "margins half, predict(outcome(2))",
        ),
        ("mepoisson y x i.g || id:, $tight", "margins g, dydx(x)"),
        (
            "mepoisson y x i.half [fw = w] || id:, $tight",
            "margins half",
        ),
    ];
    let mut script = format!("{DATA}quietly {{\n");
    let mut matrices = Vec::new();
    for (i, (model, margins)) in posts.iter().enumerate() {
        writeln!(script, "{model}\n{margins}\ncount if e(sample)").expect("write to a string");
        writeln!(script, "matrix E{i} = (r(N), e(N), e(b))").expect("write to a string");
        matrices.push(format!("E{i}"));
    }
    for (i, (model, margins)) in balance.iter().enumerate() {
        let comma = if margins.contains(',') { "" } else { "," };
        writeln!(script, "{model}\n{margins}{comma} pwcompare").expect("write to a string");
        writeln!(script, "matrix A{i} = r(balanced)").expect("write to a string");
        matrices.push(format!("A{i}"));
    }
    script.push_str("}\n* @OBSERVE\n");
    let case = DiffCase::new("margins_posted_sample_and_balance", script)
        .require_matrices(matrices)
        .tolerances(1e-7, 1e-7);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Cells without observations stay "not estimable" after the results are read from a file, and
/// `emptycells(reweight)` is taken where it changes nothing.
#[test]
fn margins_empty_cells_parity() {
    check(
        "margins_empty_cells",
        &[
            "ologit yo x i.g##i.h",
            "tempfile a b",
            "estimates save `a'",
            "mlogit yo x i.g##i.h if x > -1.5, tolerance(1e-10)",
            "estimates save `b'",
            "estimates use `a'",
            "margins g#h, noesample predict(outcome(1))",
            "margins g, noesample predict(outcome(2))",
            "estimates use `b'",
            "margins g, noesample predict(outcome(2))",
            "regress c x i.g##i.h",
            "margins g, emptycells(reweight)",
            "margins g, emptycells(strict)",
            "margins, dydx(x) emptycells(reweight)",
            "regress c x i.g##i.part",
            "margins g, asbalanced emptycells(reweight)",
        ],
        1e-6,
    );
}

/// `margins` averages over `e(sample)`. When the data are read again it is lost, and only
/// `noesample` works.
#[test]
fn margins_without_a_sample_parity() {
    check(
        "margins_without_a_sample",
        &[
            "tempfile data",
            "save `data'",
            "regress c c.x##i.g if quarter",
            "estimates store one",
            "save `data', replace",
            "margins g",
            "use `data', clear",
            "no margins",
            "no margins g",
            "no margins r.g",
            "no margins if half",
            "no margins in 1/20",
            "no margins, at(x = 1 g = 2)",
            "no margins, dydx(*) atmeans",
            "no margins, dydx(x) subpop(half)",
            "no margins, over(g) post",
            "no margins nosuch",
            "no margins, nosuch",
            "margins g, noesample",
            "margins, dydx(*) noesample",
            "estimates restore one",
            "no margins, dydx(x)",
            "logit yb x i.g",
            "drop if _n < 9",
            "margins, dydx(x)",
            "preserve",
            "drop if e(sample)",
            "no margins, dydx(x)",
            "restore",
            "margins g",
            "poisson y x",
            "drop _all",
            "no margins",
            "use `data', clear",
            "no margins, dydx(x)",
            "margins, dydx(x) noesample",
            "ologit yo x",
            "use `data', clear",
            "no margins, dydx(x)",
            "mlogit yo x",
            "use `data', clear",
            "no margins, dydx(x)",
        ],
        1e-6,
    );
}

/// `margins, noesample` on other data, or after the data changed: which cells can be estimated is
/// settled by the fit, and `vce(unconditional)` needs the sample of the fit.
#[test]
fn margins_noesample_on_other_data_parity() {
    check(
        "margins_noesample_on_other_data",
        &[
            "generate byte seen = z + rnormal() > -.7",
            "generate double cs = c if seen",
            "generate double fr = invlogit(-.2 + .5 * x + .3 * (g == 2) + .2 * u)",
            "generate double x2 = 2 * x",
            "tempfile fitted other",
            "preserve",
            "keep in 1/250",
            "replace x2 = 3 * x",
            "save `other'",
            "restore",
            "drop if g == 3 & part",
            "save `fitted'",
            "heckman cs x i.g##i.part, select(seen = z) $tight",
            "use `other', clear",
            "margins g, noesample",
            "margins g#part, noesample",
            "use `fitted', clear",
            "biprobit (yb = x i.g##i.part) (seen = z), $tight",
            "replace part = 1 if g == 3 & mod(id, 2)",
            "margins g#part",
            "use `other', clear",
            "margins g#part, noesample",
            "use `fitted', clear",
            "fracreg probit fr x i.g##i.part, het(z) $tight",
            "use `other', clear",
            "margins g#part, noesample",
            "use `fitted', clear",
            "clogit yb x x2 i.g, group(id) $tight",
            "use `other', clear",
            "margins g, at(x = 1 x2 = 2) noesample",
            "margins g, at(x = 1 x2 = 3) noesample",
            "use `fitted', clear",
            "stset ex",
            "stcox x i.g##i.part, $tight",
            "use `other', clear",
            "no margins g#part",
            "no margins g#part, noesample",
            "margins g#part, predict(xb) noesample",
            "stset ex",
            "margins g#part, noesample",
            "streg x i.g, distribution(exponential) $tight",
            "stset, clear",
            "no margins g",
            "margins, expression(_b[x] * x)",
            "use `fitted', clear",
            "regress c c.x##i.g, vce(robust)",
            "margins g, noesample vce(unconditional)",
            "expand 3",
            "drop if e(sample)",
            "no margins g, noesample vce(unconditional)",
            "no margins g [aweight = ex], noesample vce(unconditional)",
            "no margins if nosuch",
            "no margins in 1/99999",
            "no margins [aweight = nosuch]",
            "no margins, over(nosuch)",
            "margins g, noesample",
            "use `fitted', clear",
            "preserve",
            "logit yb x i.g, vce(cluster id)",
            "restore",
            "no margins g, noesample vce(unconditional)",
            "margins g, noesample",
            "set seed 77777",
            "margins g if runiform() < .5, noesample",
            "margins g if runiform() < .7, noesample",
        ],
        1e-6,
    );
}

#[test]
fn margins_printed_text_parity() {
    let commands = "mepoisson y x i.g || id: x, $tight
}
margins, cformat(%8.3f)
margins g, dydx(x) at(x = 1) cformat(%8.3f)
margins, dydx(x) at(x = (0 1)) predict(mu fixedonly) cformat(%8.3f)
quietly regress c c.x##i.g
margins, dydx(x) at((mean) x) cformat(%8.3f)
margins, dydx(g) at(g = 2 x = 1) cformat(%8.3f)
margins g, emptycells(reweight) cformat(%8.3f)
margins, dydx(x) over(g) emptycells(reweight) cformat(%8.3f)
quietly regress c i.g c.g#c.x
margins g, atmeans cformat(%8.3f)
* @OBSERVE
";
    let case = DiffCase::new(
        "me_margins_printed_text",
        format!("{DATA}quietly {{\n{commands}"),
    )
    .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Large counts without overdispersion: the model is that of `mepoisson`, down to a dispersion that
/// adds nothing to the variance of the counts.
#[test]
fn menbreg_large_counts_without_overdispersion() {
    let mut session = StataSession::new(std::env::temp_dir());
    let commands = "bysort id (x): generate double effect = u[2]
generate double large = round(exp(10 + .3 * x + effect))
mepoisson large x || id:
matrix P = (_b[x], _se[x], _b[_cons], e(ll))
menbreg large x || id:
assert e(converged) == 1
matrix N = (_b[x], _se[x], _b[_cons], e(ll))
assert mreldif(P, N) < 2e-6
";
    session.run_script(&format!("{DATA}{commands}")).unwrap();
}

/// Five large counts and a zero whose curvatures cancel where the search for the mode starts. The
/// expected numbers are Stata's.
#[test]
fn menbreg_constant_dispersion_mode_far_from_zero() {
    let mut session = StataSession::new(std::env::temp_dir());
    let script = r"
clear all
set seed 1001
set obs 400
generate int id = ceil(_n / 10)
generate double x = rnormal()
generate double e = rnormal()
bysort id (x): generate double u = e[1]
generate double mu = exp(3.5 + 0.5 * x + u)
generate long y = max(0, round(mu + sqrt(2.5 * mu) * rnormal()))
menbreg y x if id <= 30 || id:, dispersion(constant)
local delta = exp(el(e(b), 1, 3))
local steep = (5e-4 - 1) / el(e(b), 1, 4) + 5 * 105.3574351
local at = (ln(`steep' * `delta' / ln(1 + `delta')) - el(e(b), 1, 2)) / el(e(b), 1, 1)
replace x = 0 in 321/325
replace y = 50000 in 321/325
replace x = `at' in 326
replace y = 0 in 326
replace x = . in 327/330
predict double mode, reffects ebmodes reses(mode_se)
predict double mean, reffects reses(mean_se)
assert abs(mode[321] - 1.01746) < 5e-5 & abs(mode_se[321] - .06376) < 5e-5
assert abs(mean[321] - 1.01341) < 5e-5 & abs(mean_se[321] - .06408) < 5e-5
";
    session.run_script(script).unwrap();
}

/// What is not implemented stops, and does not print other numbers than Stata.
#[test]
fn margins_after_me_models_not_implemented() {
    for case in [
        "mepoisson y x || id: z; margins, at(x = 0)",
        "mepoisson y x || id: z; margins, atmeans",
        "mepoisson y x || _all: R.s || id:; margins",
        "mepoisson y x || id: || id: x; margins",
        "mepoisson y x i.gm || id: 2.gm; margins, at(x = 0 gm = 1)",
        "mepoisson y x, offset(lx) || id:; margins, predict(xb nooffset)",
        "mepoisson y x, offset(lx) || id:; margins, predict(xb outcome(#1) nooffset)",
        "mepoisson y x, offset(lx); margins, expression(predict(xb nooffset))",
        "streg i.g c.g#c.x, distribution(weibull); margins, dydx(_continuous)",
        "melogit yb i.g##c.x c.g#c.z || id:; margins, dydx(_continuous) predict(xb)",
        "regress c i.g##c.x c.g#c.z; margins, dydx(_continuous) nochainrule",
        "regress c x i.g c.g#c.x; margins, eydx(_continuous) nochainrule",
        "xtlogit yb x i.g c.g#c.x, re; margins, dydx(_continuous) predict(pu0)",
        "ivprobit yb i.g c.g#c.z (x = lx); margins, dydx(_continuous) predict(pr)",
        "mepoisson y x i.g c.g#c.x || id: z; margins g, at(x = 1)",
        "melogit yb x i.L.g c.L.g#c.x || id:; margins, at((median) _continuous)",
        "xtlogit yb x i.g i.F.g c.F.g#c.x, re; margins F.g, dydx(2.g)",
        "logit yb x i.g c.g#c.x i.F.g; margins g, at((median) _continuous)",
        "regress c i.g c.g#c.x F.g; margins g",
        "regress c i.g c.g#c.x F.g; margins, asbalanced",
        "regress c x i.L.g c.L.g#c.x; margins, dydx(2.L.g)",
        "regress c x i.L.g c.L.g#c.x; margins, dydx(_continuous)",
        "ologit yo x i.g c.g F.g; margins, dydx(2.g) atmeans",
        "mlogit yo x i.g c.g F.g; margins g, atmeans",
        "etregress c x c.half#c.x, treat(half = z) poutcomes; margins, predict(cte) at((mean) _continuous)",
        "etregress c x i.g#c.z c.g#c.x, treat(half = z); margins, dydx(_continuous)",
        "mprobit yo x i.g c.g#c.x; margins, dydx(_continuous) nochainrule",
        "metobit c x || id:, ll(0); margins",
        "meologit yo x || id:; margins",
        "regress c x i.g##i.h; margins g, asbalanced emptycells(reweight)",
    ] {
        let (model, margins) = case.split_once("; ").unwrap();
        let mut session = StataSession::new(std::env::temp_dir());
        session
            .run_script(&format!(
                "{DATA}stset ex\nbysort id: generate t = _n\nxtset id t\n{model}\n"
            ))
            .unwrap();
        let wrong = session.run_script(margins).unwrap_err();
        assert_eq!(wrong.rc(), 199, "{model}: {margins}: {wrong:?}");
    }
}
