//! Factors that are numbers in the same model (`i.g c.g#c.x`) in `margins`, and the base level that
//! `melogit` and its relatives add to a list of single levels.

use super::me_margins_parity::{DATA, check};
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// `fit` prints the log likelihood of a model and the names of its coefficients. `line` prints
/// margins with their standard errors (`x` if not estimable), or the return code.
const PRINT: &str = r#"
bysort id (x): generate int t = _n
xtset id t
label variable g "Group"
program fit
    quietly `0'
    local names : colnames e(b)
    display %9.3f e(ll) " `names'"
end
program line
    capture margins `0'
    if _rc {
        display "r(" _rc ")"
        exit
    }
    tempname b v e n
    matrix `b' = r(b)
    matrix `v' = r(V)
    matrix `e' = r(error)
    matrix `n' = r(_N)
    local shown ""
    forvalues j = 1/`=colsof(`b')' {
        local value : display %8.3f `b'[1, `j'] %8.3f sqrt(`v'[`j', `j'])
        if `e'[1, `j'] == 8 local value "x"
        local shown "`shown'`value';"
    }
    local names : colnames `b'
    local first : colnames `n'
    local first : word 1 of `first'
    display "`names': `shown' `first'"
end
"#;

/// Compares what the `commands` print.
fn check_printed(case_id: &str, commands: &[&str]) {
    let commands = commands.join("\n");
    let script = format!("quietly {{\n{DATA}{PRINT}}}\n{commands}\n* @OBSERVE\n");
    let case = DiffCase::new(case_id, script).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

/// `c.g` is a covariate beside `i.g`, with a mean, a value and a slope of its own.
#[test]
fn margins_of_a_factor_that_is_a_number_parity() {
    check(
        "factor_as_number_margins",
        &[
            "generate int year = 2000 + g",
            "poisson y x i.g c.g#c.x i.half",
            "margins g",
            "margins, atmeans",
            "margins g, atmeans",
            "margins, asbalanced",
            "margins g, asbalanced",
            "margins, at((median) _continuous)",
            "margins g, at((median) _continuous)",
            "margins, dydx(_continuous)",
            "margins, dydx(2.g) at((median) _continuous)",
            "margins, expression(g * predict(xb)) atmeans",
            "no margins, at(g = 2)",
            "no margins, at((mean) g)",
            "no margins, atmeans saving(never_written, replace)",
            "no margins, dydx(g)",
            "no margins, dydx(*)",
            // One indicator without its base level: a slope, for which `2.g` stays in the data.
            "regress c x 2.g 2.g#c.x c.g#c.x",
            "margins, dydx(2.g) at((median) _continuous)",
            "margins, atmeans",
            "margins, at((mean) _continuous)",
            "regress c c.g i.g#c.x",
            "margins, at((median) _continuous)",
            "margins if x > 0, dydx(i.g) at((mean) _continuous)",
            // Between two levels `i.g` has the lower one in an interaction, and none alone. The
            // derivative by `x` leaves it alone.
            "margins if x > 0, at((mean) _continuous)",
            "margins if x > 0, dydx(x) at((mean) _continuous)",
            "margins if x > 0, dydx(x) at((mean) _continuous) nochainrule",
            "regress c c.g i.g#c.x#c.z",
            "margins if x > 0, dydx(x) at((mean) _continuous)",
            "logit yb c.x##c.g i.g#c.z i.g#i.half",
            "margins if x > 0, dydx(_continuous) at((mean) _continuous)",
            "margins half if x > 0, at((mean) _continuous)",
            "margins if x > 0, dydx(half) at((mean) _continuous) predict(xb)",
            "regress c i.g##c.x c.g#c.z",
            "margins g if x > 0, atmeans noestimcheck",
            "logit yb i.half i.year##c.year##c.x",
            "margins, dydx(_continuous) atmeans",
            "margins year, asbalanced",
            "ologit yo x i.g c.g#c.x",
            "margins g, asbalanced predict(outcome(2))",
            "ologit yo c.g i.g#c.x",
            "margins if x > 0, dydx(x) at((mean) _continuous) predict(xb)",
            "mlogit yo x i.g c.g#c.x",
            "margins, at((median) _continuous) predict(outcome(3))",
            "mlogit yo c.g i.g#c.x",
            "margins if x > 0, at((mean) _continuous) predict(outcome(2))",
        ],
        1e-6,
    );
}

/// The multilevel and random-effects commands do not predict at a value that is no level.
#[test]
fn margins_of_a_factor_that_is_a_number_after_me_parity() {
    check(
        "factor_as_number_me",
        &[
            "mepoisson y x i.g c.g#c.x || id:, $tight",
            "margins g",
            "margins, atmeans",
            "margins g, asbalanced",
            "margins, dydx(_continuous) asbalanced",
            "margins, dydx(2.g) atmeans",
            "margins g if x > 0, dydx(2.g) at((mean) _continuous)",
            "margins, dydx(_continuous) predict(xb)",
            "no margins, dydx(_continuous)",
            "no margins, at(g = 2) predict(eta)",
            // Random slopes of the factor.
            "generate int count = floor(exp(.6 + .4 * x + u + 3 * v * (g == 2)) * -ln(runiform()))",
            "mepoisson count x i.g c.g#c.x || id: 2.g, intpoints(11) $tight",
            "margins g",
            "margins g, atmeans",
            "margins, dydx(2.g) atmeans",
            "margins, at((median) _continuous) predict(eta)",
            "no margins if x > 0, atmeans predict(eta)",
            "mepoisson y x 2.g c.g#c.x || id:, $tight",
            "margins if x > 0, dydx(2.g) at((mean) _continuous)",
            "margins if x > 0, at((mean) _continuous) predict(xb)",
            "no margins if x > 0, at((mean) _continuous)",
            "xtset id",
            "xtlogit yb x 2.g c.g#c.x, re $tight",
            "margins if x > 0, dydx(x) at((mean) _continuous) predict(pu0)",
            "no margins if x > 0, at((mean) _continuous)",
        ],
        1e-5,
    );
}

/// Where the marginlist sets the number with the factor, and models with a lag or lead.
#[test]
fn margins_of_a_factor_that_is_a_number_printed_parity() {
    check_printed(
        "factor_as_number_printed",
        &[
            // One row where all is fixed, as `z` shows.
            "quietly regress c i.g c.g#c.x",
            "line g, at(x = 1) expression(z * predict(xb))",
            "line g, at(x = 1) dydx(x) expression(z * predict(xb))",
            "line g, at(x = 1)",
            "quietly regress c i.g c.g",
            "line g, expression(z * predict(xb))",
            "line g",
            // Beside a lag or lead: margins that name no term of `g`, and hold none or all of them.
            "quietly regress c i.g c.g#c.x F.g i.half",
            "line",
            "line half, dydx(x) at(x = 1)",
            "line half, atmeans",
            "quietly logit yb x i.L.g c.L.g#c.x i.half",
            "line, dydx(half) at(x = 1)",
            "line, dydx(x) atmeans",
            "quietly xtlogit yb x i.g i.F.g c.F.g#c.x, re",
            "line, dydx(x)",
            "line, atmeans",
            // A contrast leaves a lag of the marginlist where it is.
            "quietly logit yb x i.g i.L.g",
            "line L.g, dydx(2.g)",
            // The treatment is a factor that the command adds.
            "quietly etregress c c.g i.g#c.x, treat(half = z)",
            "line, dydx(x) at((mean) _continuous)",
            "quietly etregress c x c.half#c.x, treat(half = z)",
            "line, predict(cte)",
            "quietly etregress c x i.half#c.z c.half#c.x, treat(half = z)",
            "line, predict(yctrt) at((mean) _continuous)",
            // The names in the saved results.
            "quietly regress c i.g c.g#c.x",
            "tempfile saved",
            "quietly margins g, dydx(_continuous) saving(`saved')",
            "quietly use `saved', clear",
            "label list _deriv _derivl",
        ],
    );
}

/// `2.g 3.g` has the base level 1 in these commands, and level 2 in `logit`.
#[test]
fn added_base_level_parity() {
    check_printed(
        "me_added_base_level",
        &[
            "fit melogit yb x 2.g 3.g || id:, $tight",
            "fit mepoisson y x 1.h 2.h 3.g 1.g || id:, $tight",
            "fit menbreg y x 2.g 3.g 2.g#c.x 3.g#c.x || id:, $tight",
            "fit meologit yo x 1.g 2.g 3.g",
            "fit meoprobit yo x 2.g 3.g if g > 1",
            "fit metobit c x 3.h 2.h, ll(1)",
            "fit logit yb x 2.g 3.g",
            // An interaction with the factor makes the lowest level the base, named or not.
            "fit melogit yb x 2.g 1.g 2.g#c.x || id:, $tight",
            "fit melogit yb x 3.g 2.g 2.g#c.x if g > 1",
            "fit melogit yb x 2.g i.g 3.g",
            "fit melogit yb x 1.g 3.g i.g",
            // One mark omits every repeat of the level.
            "fit melogit yb 2.g x 2.g 3.g 2o.g",
            "fit melogit yb x 3.g 2.g 2o.g",
            "fit melogit yb 2bn.g 2o.g 1.g z 2.g",
            // With an operator, only beside an interaction or `i.g`.
            "fit melogit yb x 2.L.g 3.L.g",
            "fit melogit yb x 2.L.g 3.L.g i.L.g",
            "fit mepoisson y x 2.F.g 3.F.g 2o.F.g",
            "fit melogit yb x 2.L.g 3.L.g 2.L.g#c.x",
            "fit melogit yb 2.L.g 3.L.g i.g#c.x",
            "fit melogit yb 1.g 3.g i.L.g",
            "fit melogit yb 2.g 3.g L.g",
            "fvset base 3 g",
            "fit melogit yb x 2.g",
            "fit melogit yb x 1.g 2.g",
            "fit melogit yb x 2.L.g 1.L.g",
        ],
    );
}
