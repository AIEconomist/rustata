//! Clean-room synthetic parity tests for `mi estimate` with variances of zero, the rows that count as
//! units in survey means, the categories of `svy: proportion`, and the words of `svyset` and `tsset`.

use super::wave2c_m30_parity::compare_with;

/// `cell M # code text` puts the return code of a call in the millions, and a number for the text it
/// left. `row M # numbers` fills a row of `M`.
const START: &str = r#"clear all
mata: real scalar digest(string scalar s) return(mod(sum(ascii(s) :* (1..strlen(s)) :^ 2), 1e6))
program cell
    args into at code text
    mata: st_local("sum", strofreal(digest(" " + st_local("text")), "%14.0g"))
    matrix `into'[1 + int((`at' - 1) / 10), 1 + mod(`at' - 1, 10)] = `code' * 1e6 + `sum'
end
program row
    gettoken into 0 : 0
    gettoken at 0 : 0
    local j 0
    foreach x of local 0 {
        matrix `into'[`at', `++j'] = `x'
    }
end
"#;

#[test]
fn wave2c_m35_no_variance() {
    compare_with(
        START,
        "wave2c_m35_no_variance",
        NO_VARIANCE,
        "FIT FIRST SECOND",
    );
}

#[test]
fn wave2c_m35_units() {
    compare_with(START, "wave2c_m35_units", UNITS, "MEANS OTHERS");
}

#[test]
fn wave2c_m35_categories() {
    compare_with(START, "wave2c_m35_categories", CATEGORIES, "SHARES TABLES");
}

#[test]
fn wave2c_m35_designs() {
    compare_with(START, "wave2c_m35_designs", DESIGNS, "WORDS TIME");
}

/// `alone` has one row in the group 1, `every` one unit in each stratum. `c` is one number in each
/// imputation, `n` the same in all, and `v` has a group that not all imputations have. With a `rate`
/// of 1 the sample is the whole population.
const NO_VARIANCE: &str = r#"
matrix FIT = J(20, 7, .)
matrix FIRST = J(20, 6, .)
matrix SECOND = J(20, 6, .)
local at 0
#delimit ;
foreach c in "mean y, over(alone)" "regress y i.alone x" "regress y ibn.alone, noconstant" "regress y ibn.alone x, noconstant vce(robust)"
    "total c x" "mean x n" "poisson v x y, constraints(1)" "regress y x i.v" "every: mean y" "every: proportion g"
    "every: regress y x z" "every singleunit(certainty): mean y" "every singleunit(centered): mean y x"
    "every singleunit(centered): regress y x" "lone: mean y x" "none: mean y, over(alone)" "none fpc(rate): mean y n" "none fpc(rate): regress y x"
    "none fpc(rate): logit b x y" "none fpc(rate): mean y zero, over(rate)" {;
    clear;
    quietly set obs 40;
    set seed 5;
    constraint 1 x = 1;
    generate strat = 1 + mod(_n, 5);
    generate none = 1 + mod(int(_n / 5), 4);
    generate lone = cond(strat == 2, 1, none);
    generate every = 1;
    generate alone = cond(_n == 3, 1, 2 + mod(_n, 2));
    generate g = int(3 * runiform());
    generate b = runiform() < .5;
    generate x = rnormal();
    generate z = rnormal();
    generate y = x + rnormal();
    generate w = 1 + runiform();
    generate n = 3;
    generate zero = 0;
    generate rate = 1;
    generate a = .;
    quietly replace y = . in 3/9;
    quietly mi set wide;
    quietly mi register imputed y a;
    quietly mi set M = 4;
    forvalues m = 1/4 {;
        quietly replace _`m'_y = sin(_n * `m') + `m' / 5 in 3/9;
        quietly replace _`m'_a = `m' * 1.5;
    };
    quietly mi passive: generate c = a;
    quietly mi passive: generate v = cond(a > 5 & _n < 4, 2, mod(_n, 2));
    gettoken unit rest : c, parse(" :");
    local call `c';
    if inlist("`unit'", "none", "lone", "every") {;
        gettoken options call : rest, parse(":");
        if "`options'" == ":" local options;
        else gettoken colon call : call, parse(":");
        quietly mi svyset `unit' [pw = w], strata(strat) `options';
        local call svy: `call';
    };
    capture mi estimate: `call';
    local rc = _rc;
    row FIT `++at' `rc';
    if `rc' continue;
    row FIT `at' `rc' e(F_mi) e(df_m_mi) e(rvi_avg_mi) e(fmi_max_mi) e(df_min_mi) e(df_avg_mi);
    matrix T = r(table);
    foreach j in 1 2 {;
        if `j' > colsof(T) continue;
        local values;
        foreach m in V_mi rvi_mi fmi_mi {;
            matrix M = e(`m');
            local values `values' `=M[cond("`m'" == "V_mi", `j', 1), `j']';
        };
        foreach i in 2 5 8 {;
            local values `values' `=T[`i', `j']';
        };
        row `=word("FIRST SECOND", `j')' `at' `values';
    };
};
"#;

const UNITS: &str = r#"
matrix MEANS = J(45, 4, .)
matrix OTHERS = J(18, 4, .)
local at 0
local other 0
foreach design in "_n [pw = w]" "_n [pw = w], strata(strat)" "_n [pw = w], strata(strat) fpc(rate)" "_n [pw = w], strata(strat) singleunit(centered)" "id [pw = w], strata(strat)" {
    foreach zero in some block most {
        clear
        quietly set obs 40
        set seed 3
        generate id = ceil(_n / 2)
        generate strat = 1 + mod(id, 4)
        generate rate = .2
        generate x = rnormal()
        generate g = int(3 * runiform())
        generate b = runiform() < .5
        generate y = x + rnormal()
        generate w = 1 + runiform()
        if "`zero'" == "some" quietly replace w = 0 if mod(_n, 5) == 1
        if "`zero'" == "block" quietly replace w = 0 if id < 5
        * One row of the stratum 2 has a weight.
        if "`zero'" == "most" quietly replace w = 0 if strat == 2 & id > 1 | _n == 1
        quietly svyset `design'
        foreach c in ": mean y" ", subpop(b): total y" ": proportion g" {
            capture svy`c'
            row MEANS `++at' _rc
            if !_rc row MEANS `at' 0 e(V)[1,1] e(N_psu) e(df_r)
        }
        if `at' > 18 continue
        foreach c in "regress y x" "logit b x" "tabulate g b" {
            capture svy: `c'
            row OTHERS `++other' _rc
            if !_rc row OTHERS `other' 0 e(V)[1,1] e(N_psu) e(df_r)
        }
    }
}
"#;

/// The value 7 of `g` is only in the row 2, which `where` leaves out of the estimate.
const CATEGORIES: &str = r#"
matrix SHARES = J(4, 10, .)
matrix TABLES = J(8, 5, .)
local at 0
local table 0
foreach value in 7 1.5 -1 . {
    foreach where in outside weight stratum if {
        clear
        quietly set obs 24
        set seed 3
        generate strat = 1 + mod(_n, 3)
        generate g = 1 + int(3 * runiform())
        generate h = 1 + int(2 * runiform())
        generate sub = _n > 6
        generate w = 1 + runiform()
        quietly replace g = `value' in 2
        if "`where'" == "weight" quietly replace w = 0 in 2
        if "`where'" == "stratum" quietly replace sub = strat != 3
        quietly svyset _n [pw = w], strata(strat)
        local subpop = cond(inlist("`where'", "outside", "stratum"), ", subpop(sub)", "")
        local if = cond("`where'" == "if", "if _n > 2", "")
        foreach c in "g" "h g" {
            capture svy`subpop': proportion `c' `if'
            local rc = _rc
            local text
            if !`rc' {
                matrix B = e(b)
                local text : colfullnames B
                forvalues j = 1/`=colsof(B)' {
                    local text `text' `=string(B[1, `j'], "%7.4f")'
                }
                local text `text' `e(N)' `e(N_psu)' `e(N_strata)' `e(N_strata_omit)'
            }
            cell SHARES `++at' `rc' "`text'"
            if `value' != 7 | "`c'" != "g" | `rc' | "`subpop'" == "" continue
            matrix T = r(table)
            forvalues j = 1/`=colsof(T)' {
                row TABLES `++table' T[1,`j'] T[2,`j'] T[3,`j'] T[5,`j'] T[8,`j']
            }
        }
    }
}
"#;

const DESIGNS: &str = r#"
matrix WORDS = J(7, 10, .)
matrix TIME = J(4, 10, .)
program fresh
    clear
    quietly set obs 12
    generate id = 1 + int((_n - 1) / 4)
    generate u = _n
    generate u2 = int(_n / 2)
    generate w = 2
    generate w2 = 3
    generate one = 1
    generate str text = "a"
    generate y = cond(_n < 4, ., _n)
    if "`1'" == "mi" {
        quietly mi set wide
        quietly mi register imputed y
        quietly mi set M = 1
    }
end
local at 0
#delimit ;
foreach first in "" "u [pw = w], strata(id)" {;
    foreach c in "" "," ", clear" "_n" "[pw = w2]" ", strata(id)" "u, singleunit(centered)" "u, dof(5)" "u, dof(5) singleunit(scaled) fpc(one) strata(id)" "u, clear"
        "u, strata(i~)" "u, strata(u*)" "u [w = w2]" "u [weight = w]" "u [aw = w2]" "u [pw = text]" "u [w = nope]" "u u2" "nope" "u, strata(id) strata(id)" "u, fpc(one) fpc(one)"
        "u, strata()" "u, singleunit()" "u, dof(0)" "u, dof(x)" "u, singleunit(sca)" "u, singleunit(c)" "u, STRATA(id)" "u, fpc(text)" "u if id == 1" "u in 1/5" "text"
        "u, vce(lin)" "u, foo" "u~" {;
        local ++at;
        foreach m in mi plain {;
            fresh `m';
            local pre = cond("`m'" == "mi", "mi ", "");
            if "`first'" != "" quietly `pre'svyset `first';
            capture `pre'svyset `c';
            local rc = _rc;
            local `m' `rc';
            if `rc' continue;
            local own : char _dta[_svy_su1];
            local `m' `r(stages)' | `r(settings)' | `r(su1)' | `r(strata1)' | `r(wvar)' | `r(wexp)' | `r(singleunit)' | `r(dof)' | `own';
        };
        cell WORDS `at' `rc' "`plain' || `mi'";
    };
};
local at 0;
foreach c in "tsset u" "xtset id u" {;
    foreach o in "f(%td)" "fo(%tq)" "form(%tm)" "format(%9.2f)" "FORMAT(%td)" "formats(%td)" "f(%zz)" "f(%10s)" "f(9.2f)" "f()" "f(%td) f(%td)" "f(%tdD_m_Y)" "f(%tq) delta(2)" "f( %ty )"
        "daily" "f(%td) daily" "f(%td) noquery" "d(1)" "f" "f() f(%td)" {;
        local ++at;
        foreach m in mi plain {;
            fresh `m';
            capture `=cond("`m'" == "mi", "mi ", "")'`c', `o';
            local rc = _rc;
            local `m' `rc';
            if !`rc' local `m' `: format u' `: char _dta[_TStvar]' `: char _dta[_TSdelta]';
        };
        cell TIME `at' `rc' "`plain' || `mi'";
    };
};
"#;
