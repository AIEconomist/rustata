//! `simulate` and `permute` with a program of the user: the results, and what the last repetition
//! leaves for the commands after it (data, `r()`, `e()`, scalars, globals, the random numbers and
//! the order of ties). Enough repetitions that Rustata runs them side by side.

use std::fmt::Write as _;

use crate::data_glue_fn_parity::{run, scalar_case};

/// The data before each command: 60 rows, 12 groups. Stata/SE has one processor only.
const DATA: &str = "\
capture set processors 4
clear
macro drop kept
scalar drop _all
set obs 60
set seed 31
generate g = ceil(_n / 5)
generate byte d = runiform() < .5
generate double z = rnormal()
generate double x = .5 * z + rnormal()
generate double y = 1 + x + .4 * d + rnormal()
quietly save base, replace
";

const PROGRAMS: &str = "\
program ols, rclass
    drop _all
    set obs 50
    generate z = rnormal()
    generate u = rnormal()
    generate x = .3 * z + .5 * u + rnormal()
    generate y = 1 + x + u
    ivregress 2sls y (x = z), vce(robust)
    return scalar iv = _b[x]
    regress y x
    return scalar ols = _b[x]
end
program panel, rclass
    syntax [, groups(integer 8) sigma(real 1)]
    clear
    set obs `groups'
    generate id = _n
    generate a = rnormal(0, `sigma')
    expand 4
    bysort id: generate t = _n
    generate x = a + rnormal()
    generate y = 1 + x + a + rnormal()
    xtset id t
    xtreg y x, fe
    return scalar fe = _b[x]
    return scalar z = (_b[x] - 1) / _se[x]
end
program wild, rclass
    preserve
    tempvar fit res star
    tempname V
    regress y x d
    predict double `fit', xb
    predict double `res', residuals
    generate double `star' = `fit' + `res' * cond(runiform() < .5, 1, -1)
    regress `star' x d, vce(cluster g)
    matrix `V' = e(V)
    return scalar t = _b[d] / sqrt(`V'[2,2])
    restore
end
program ties, rclass
    sort g
    generate double first = z[1]
    bysort d (g): generate double low = z[1]
    summarize low
    return scalar low = r(mean)
    return scalar first = first[1]
    drop first low
end
program often, rclass
    drop _all
    set obs 20
    generate w = rnormal()
    summarize w
    if r(mean) > .2 error 459
    if r(mean) < -.3 exit
    return scalar mean = r(mean)
end
program walk, rclass
    replace y = y + rnormal() / 10
    summarize y
    return scalar mean = r(mean)
    scalar steps = steps + 1
    global kept $kept `=steps'
end
program effect, rclass
    capture drop e
    regress y z
    predict e, residuals
    regress e d, vce(cluster g)
    return scalar t = _b[d] / _se[d]
end
program gap, rclass
    summarize y if d == 1
    local one = r(mean)
    summarize y if d == 0
    return scalar gap = `one' - r(mean)
    return scalar n = r(N)
end
";

/// What each of the `commands` leaves, as 14 scalars with its number in their names.
fn compare(case_id: &str, commands: &[&str]) {
    let mut script = format!("{DATA}{PROGRAMS}");
    for (i, command) in commands.iter().enumerate() {
        let _ = write!(
            script,
            "\
use base, clear
scalar steps = 0
global kept
summarize z
regress y z
set seed 7
set sortseed 99
capture quietly {command}
scalar code{i} = _rc
scalar rn{i} = cond(missing(r(N)), -1, r(N))
scalar en{i} = cond(missing(e(N)), -1, e(N))
scalar rss{i} = cond(missing(e(rss)), -1, e(rss))
scalar steps{i} = steps
scalar kept{i} = strlen(\"$kept\")
scalar rows{i} = _N
scalar sum{i} = 0
scalar gone{i} = 0
quietly ds, has(type numeric)
foreach v in `r(varlist)' {{
    quietly generate double at = `v' * (2 + cos(_n))
    quietly summarize at
    scalar sum{i} = sum{i} + r(sum)
    scalar gone{i} = gone{i} + _N - r(N)
    drop at
}}
scalar next{i} = rnormal()
scalar sort{i} = real(substr(\"`c(sortseed)'\", 1, strpos(\"`c(sortseed)'\", \"X\") - 1))
quietly generate row = _n
quietly generate half = mod(_n, 2)
sort half
scalar tie{i} = row[1]
scalar tied{i} = row[2]
scalar width{i} = c(k)
"
        );
    }
    run(&scalar_case(case_id, 14 * commands.len() + 1, &script));
}

#[test]
fn simulate_with_programs_that_make_their_own_data() {
    compare(
        "repeated_programs_simulate",
        &[
            "simulate iv=r(iv) ols=r(ols), reps(150): ols",
            "simulate iv=r(iv) ols=r(ols), reps(12) seed(5): ols",
            "simulate _b _se, reps(100) nodots: ols",
            "simulate fe=r(fe) z=r(z), reps(120): panel",
            "simulate fe=r(fe) z=r(z), reps(20): panel, groups(15) sigma(.5)",
            "simulate t=r(t), reps(150): wild",
            "simulate low=r(low) first=r(first), reps(200) nodots: ties",
        ],
    );
}

#[test]
fn simulate_with_programs_that_fail_or_go_on_from_the_last_run() {
    compare(
        "repeated_programs_simulate_order",
        &[
            "simulate mean=r(mean), reps(300): often",
            "simulate mean=r(mean), reps(150): walk",
            "simulate mean=r(mean) steps=steps, reps(9): walk",
        ],
    );
}

#[test]
fn permute_with_programs() {
    compare(
        "repeated_programs_permute",
        &[
            "permute d t=r(t), reps(150) strata(g): effect",
            "permute d gap=r(gap) n=r(n), reps(250) strata(g): gap",
            "permute y gap=r(gap), reps(20) seed(3): gap",
            "permute z t=r(t), reps(150): effect",
            "permute y t=r(t), reps(100): wild",
            "permute z low=r(low) first=r(first), reps(200): ties",
            "permute z mean=r(mean), reps(9): walk",
        ],
    );
}
