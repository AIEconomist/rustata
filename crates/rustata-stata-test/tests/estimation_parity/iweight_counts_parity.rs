//! How many observations the instrumental-variables commands count with importance weights: the sum of
//! the weights, cut or rounded to a whole number or not, and what is divided by it.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// The sums over the 60 rows: 39.6 for `up`, 39.3 for `down` and 60 for `scaled`, which has the mean 1.
const HEAD: &str = r#"
clear all
set seed 32
set obs 60
generate int id = ceil(_n / 4)
generate double z = rnormal()
generate double z2 = rnormal()
generate double x = .7 * z + .4 * z2 + rnormal()
generate double y = 1 + .6 * x + rnormal()
generate double up = .21 + .3 * mod(_n, 4)
generate double down = .205 + .3 * mod(_n, 4)
generate double scaled = 1.2
quietly summarize scaled
quietly replace scaled = scaled / r(mean)
generate time = _n
tsset time
program record
    args row
    matrix F[`row', 1] = _rc
    if F[`row', 1] exit
    * With any weight, ivreg with noconstant has no e(F) in Stata. That is not compared here.
    local no_f = "`e(cmd)'" == "ivreg" & missing(e(r2_a)) & "`e(vcetype)'" == ""
    local f = cond(`no_f', ., e(F))
    local f = cond(missing(e(chi2)), `f', e(chi2))
    local fit = cond(missing(e(J)), e(ll), e(J))
    matrix V = e(V)
    matrix F[`row', 2] = (e(N), e(df_r), e(r2_a), e(rmse), e(mss), e(rss), `f', `fit', V[1, 1])
    capture matrix W = e(W)
    if !_rc matrix F[`row', 11] = W[1, 1]
end
"#;

/// Every command is one row of `F`, once for each weight. The `refused` ones run with the first
/// weight only.
fn check(name: &str, weights: &[&str], commands: &[&str], refused: &[&str]) {
    let rows = weights.len() * commands.len() + refused.len();
    let mut body = format!("{HEAD}matrix F = J({rows}, 11, .)\n");
    let calls = weights
        .iter()
        .flat_map(|weight| commands.iter().map(move |command| (weight, command)))
        .chain(refused.iter().map(|command| (&weights[0], command)));
    for (row, (weight, command)) in (1..).zip(calls) {
        let (main, options) = command.split_once(", ").unwrap_or((command, ""));
        body += &format!(
            "ereturn clear\ncapture {main} [iweight = {weight}], {options}\nrecord {row}\n"
        );
    }
    let case = DiffCase::new(name, body)
        .require_matrices(["F"])
        .tolerances(1e-9, 1e-9);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}

/// `2sls` divides by the sum itself, `liml` and `gmm` by the rounded one, and none of them takes
/// importance weights with robust standard errors.
#[test]
fn iweight_counts_of_ivregress_parity() {
    check(
        "iweight_counts_ivregress",
        &["up", "down"],
        &[
            "ivregress 2sls y (x = z z2)",
            "ivregress 2sls y (x = z z2), noconstant",
            "ivregress liml y (x = z z2)",
            "ivregress liml y (x = z z2), small",
            "ivregress liml y (x = z z2), noconstant",
            "ivregress gmm y (x = z z2), wmatrix(unadjusted)",
            "ivregress gmm y (x = z z2), vce(unadjusted) noconstant",
            "ivregress gmm y (x = z z2), wmatrix(cluster id) vce(unadjusted)",
        ],
        &[
            "ivregress 2sls y z (x = z2), robust",
            "ivregress liml y (x = z z2), vce(cluster id)",
            "ivregress gmm y (x = z z2)",
            "ivregress gmm y (x = z z2), wmatrix(hac nwest 1)",
        ],
    );
}

/// The old `ivreg` cuts the sum, and with robust standard errors it takes the weights for sampling
/// weights.
#[test]
fn iweight_counts_of_ivreg_parity() {
    check(
        "iweight_counts_ivreg",
        &["up", "scaled"],
        &[
            "ivreg y (x = z z2)",
            "ivreg y (x = z z2), noconstant",
            "ivreg y (x = z z2), robust",
            "ivreg y (x = z z2), robust noconstant",
            "ivreg y (x = z z2), cluster(id)",
        ],
        &[],
    );
}

/// `estat firststage` divides by the sum itself, also where the command rounds it. Only Shea's adjusted
/// partial R-squared knows the cut sum. `liml` and `gmm` stop if the rounded sum is 0, and have no
/// `e(mss)` if the weights add up to 1.
#[test]
fn iweight_first_stage_and_small_sums_parity() {
    let body = r#"generate double x2 = z2 - z + cos(_n)
matrix F = J(10, 7, .)
local row = 0
foreach weight in up down {
    foreach model in "2sls y (x = z z2)" "liml y (x = z z2)" "gmm y (x = z z2) , wmatrix(unadjusted)" {
        local ++row
        gettoken main options : model, parse(",")
        quietly ivregress `main' [iw = `weight'] `options'
        quietly estat firststage
        matrix S = r(singleresults)
        matrix F[`row', 1] = (S[1, 2], S[1, 3], S[1, 4], S[1, 6], S[1, 7])
        local main = subinstr("`main'", "(x = z z2)", "(x x2 = z z2 time)", 1)
        quietly ivregress `main' [iw = `weight'] `options'
        quietly estat firststage
        matrix S = r(multiresults)
        matrix F[`row', 6] = (S[1, 2], S[2, 2])
    }
}
foreach weight in "up / 99" "1 / 60" {
    foreach model in "liml y (x = z z2)" "gmm y (x = z z2) , wmatrix(unadjusted)" {
        local ++row
        gettoken main options : model, parse(",")
        ereturn clear
        capture ivregress `main' [iw = `weight'] `options'
        matrix F[`row', 1] = (_rc, e(N), e(mss), e(rmse), e(rss))
    }
}
* The other tests divide by the rounded sum.
matrix T = J(2, 4, .)
local row = 0
foreach weight in up down {
    local ++row
    quietly ivregress liml y (x = z z2) [iw = `weight']
    quietly estat overid, forceweights
    matrix T[`row', 1] = (r(basmann), r(basmann_df_d))
    quietly ivregress gmm y (x x2 = z z2 time) [iw = `weight'], wmatrix(unadjusted)
    quietly estat endogenous, forceweights
    matrix T[`row', 3] = r(C)
    quietly estat endogenous x2, forceweights
    matrix T[`row', 4] = r(C)
}
"#;
    let name = "iweight_first_stage";
    let case = DiffCase::new(name, format!("{HEAD}{body}"))
        .require_matrices(["F", "T"])
        .tolerances(1e-9, 1e-9);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}
