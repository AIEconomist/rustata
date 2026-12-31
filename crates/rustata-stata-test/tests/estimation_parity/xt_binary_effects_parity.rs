//! Clean-room synthetic parity tests for `xtlogit, re` and `xtprobit, re` from no panel effect to a
//! large one, and for the names of the variance parameters in `esttab`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{} parity failed: {e:?}", case.case_id));
}

/// Without a panel effect `lnsig2u` goes down until the likelihood stops to change, and it has a
/// standard error there. The steps to it are the same, so are the iterations and every variance.
#[test]
fn effects_next_to_zero() {
    let runs = "foreach seed in 16 40 {";
    let case = DiffCase::new("xt_binary_effects_next_to_zero", fits(runs, ZERO))
        .require_matrices(["FITS", "V"])
        .tolerances(1e-7, 1e-6);
    compare(case);
}

/// The fit starts at a share of the variance of .1 to .7.
#[test]
fn effects_of_all_sizes() {
    let runs = "foreach seed in 32 41 {";
    let case = DiffCase::new("xt_binary_effects_of_all_sizes", fits(runs, SIZES))
        .require_matrices(["FITS", "V"])
        .tolerances(1e-7, 1e-6);
    compare(case);
}

/// `eqlabels()` names the constants that are alone in their equations also with `none`, and a label
/// for a full name counts under the heading of the equation.
#[test]
fn labels_of_lone_constants() {
    let script = LABELS.replace("DATA", DATA);
    let case = DiffCase::new("esttab_labels_of_lone_constants", script)
        .with_reference_ssc_packages(["estout"])
        .compare_dataset(true);
    compare(case);
}

/// If a coefficient has no maximum, the fit depends on where `logit` alone gives up on it. A fit
/// that does not converge is posted without an error, and only `e(rc)` tells.
#[test]
fn separated_outcomes() {
    let case = DiffCase::new("xt_binary_effects_separated_outcomes", SEPARATED)
        .require_matrices(["FITS"])
        .tolerances(1e-7, 1e-6);
    compare(case);
}

const SEPARATED: &str = r#"
matrix FITS = J(1, 11, .)
foreach seed in 1 24 {
    clear
    set seed `seed'
    quietly set obs 120
    generate id = _n
    generate double u = rnormal() * cond(mod(`seed', 3), 1.2, 2.5)
    generate region = ceil(runiform() * 4)
    quietly expand 1 + ceil(runiform() * 8)
    sort id, stable
    quietly xtset id
    generate double x = rnormal()
    generate byte rare = runiform() < .04
    generate byte rarer = rare & runiform() < .7
    generate byte y = .5 * x + u + rlogistic() > 0
    quietly replace y = 1 if rare & !rarer
    foreach c in xtlogit xtprobit {
        foreach options in "" "iterate(0)" "ltolerance(.01) nrtolerance(10)" "nonrtolerance tolerance(.1)" {
            quietly capture `c' y x rare rarer i.region, `options'
            local rc = _rc
            matrix b = e(b)
            matrix FITS = FITS \ (`rc', e(rc), e(converged), e(ic), e(rank), e(ll), e(ll_c), ///
                b[1, 1], b[1, 2], b[1, 3], b[1, colsof(b)])
        }
    }
}
"#;

const DATA: &str = r#"
clear
set seed `seed'
local n = 100 + 50 * mod(`seed', 5)
set obs `n'
generate id = ceil(_n / (2 + mod(`seed', 4) * 3))
sort id, stable
xtset id
generate double u = rnormal() * cond(`seed' <= 25, 0, cond(`seed' <= 35, .4, cond(`seed' <= 43, 1.5, 4)))
by id: replace u = u[1]
generate double x = rnormal()
generate double z = runiform() > .5
generate byte y = (.3 + .5 * x - .4 * z + u + rlogistic()) > 0
generate double w = 1 + mod(id, 3)
generate double off = .2 * runiform()
generate c = ceil(id / 2)
"#;

/// Every case of `cases` (a list of `weight|options`) for both commands in each of the `runs`.
fn fits(runs: &str, cases: &str) -> String {
    let data = DATA.replace('\n', "\n    quietly ");
    let data = data.trim_end_matches("quietly ");
    format!(
        r#"
matrix FITS = J(1, 9, .)
matrix V = J(1, 5, .)
{runs}{data}
    foreach c in xtlogit xtprobit {{
        foreach case in {cases} {{
            gettoken weight options : case, parse("|")
            local options = substr("`options'", 2, .)
            if "`weight'" == "-" local weight
            quietly capture `c' y x z `weight', `options'
            local rc = _rc
            matrix B = J(1, 4, .)
            matrix L = J(1, 5, .)
            if `rc' == 0 {{
                matrix b = e(b)
                matrix S = e(V)
                forvalues i = 1/`= colsof(b)' {{
                    matrix B[1, `i'] = b[1, `i']
                    matrix L[1, `i'] = S[`i', `i']
                }}
                matrix L[1, 5] = S[4, 1]
            }}
            matrix FITS = FITS \ (`rc', e(ic), e(rank), e(ll), e(chi2), B)
            matrix V = V \ L
        }}
    }}
}}
"#
    )
}

const ZERO: &str = r#""-|" "-|offset(off)" "-|vce(cluster c)""#;

const SIZES: &str = r#""-|" "[iw = w]|" "-|vce(robust)" "-|intmethod(ghermite)""#;

const LABELS: &str = r#"
clear all
local seed 36
DATA
quietly mixed off x z || id:, iterate(3)
estimates store m1
quietly xtlogit y x
estimates store m2
clear
generate strL line = ""
local at 0
foreach options in `"eqlabels("" "var(cons)" "var(e)", none)"' ///
    `"eqlabels("" "V", none) varlabels(lns1_1_1:_cons "full")"' `"eqlabels("A" "" "E", none)"' ///
    `"coeflabels(off:x "o x" x "x")"' ///
    `"coeflabels(lns1_1_1:_cons "full" _cons "C")"' {
    foreach kind in txt rtf {
        local ++at
        quietly esttab m1 m2 using t`at'.`kind', cells(none) nonotes `options'
        quietly esttab m1 using t`at'.`kind', keep(x _cons) b(1) not nonotes nostar append `options'
        file open in using t`at'.`kind', read text
        file read in line
        while !r(eof) {
            quietly set obs `= _N + 1'
            quietly replace line = `"`macval(line)'"' in L
            file read in line
        }
        quietly drop if strpos(line, "creatim")
        file close in
    }
}
"#;
