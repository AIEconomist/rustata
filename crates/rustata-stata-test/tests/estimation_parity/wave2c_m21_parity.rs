//! Clean-room synthetic differential parity tests:
//! `meta meregress` and the `meta forestplot` return codes.
//!
//! - Return codes of the equation grammar, the options, and replay.
//! - `e()`, `r(table)`, and the log likelihood of models with two to four levels, every
//!   covariance structure, REML and ML, and every reporting metric. The data keep the estimates
//!   inside the parameter space: at its boundary the digits of Stata's estimates are those of its
//!   optimizer. A separate case covers what does not depend on them there.
//! - `_meta_mereg_se`, `predict`, and the postestimation commands.
//! - `meta forestplot` after a source variable is gone; `mask()` and `format()` of `columnopts()`.

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{StataScalar, StataSession};
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m21 parity failed for {}: {e:?}", case.case_id));
}

// =============================================================================================
// Data
// =============================================================================================

/// Effect sizes in 4 schools of each of 6 districts of 10 regions, two per school, with random
/// intercepts at every level and random slopes of `x` and `w` by district. `es0` varies only by
/// sampling.
const NESTED: &str = r#"
clear all
set more off
set seed 20
set obs 10
generate region = _n
generate double ar = 0.5 * rnormal()
expand 6
bysort region: generate dis = _n
generate double ad = 0.4 * rnormal()
generate double bx = 0.3 * ad + 0.35 * rnormal()
generate double bw = 0.3 * ad + 0.3 * rnormal()
expand 4
bysort region dis: generate sch = _n
generate double as = 0.3 * rnormal()
expand 2
sort region dis sch
generate long district = 10 * region + dis
generate str8 name = "d" + string(district)
generate byte g = 1 + mod(_n, 3)
generate double x = round(rnormal(), .01)
generate double w = round(rnormal(), .01)
generate double se = round(.1 + .15 * runiform(), .001)
generate double vr = se^2
generate double es = round(.3 + (.2 + bx) * x + (bw - .1) * w + ar + ad + as + se * rnormal(), .001)
generate double es0 = round(.3 + .1 * x + .5 * se * rnormal(), .001)
drop ar ad bx bw as
"#;

/// A small dataset with every kind of unusable variable.
const SMALL: &str = r#"
clear all
set more off
set seed 101
set obs 12
generate district = _n
expand 5
bysort district: generate school = _n
generate double x = round(rnormal(), .01)
generate double z = round(10 * runiform(), .1)
generate double se = round(.1 + .2 * runiform(), .001)
generate double vr = se^2
generate double es = round(.2 + .15 * x + (district - 6) * (.1 + .1 * x) + .3 * rnormal() + se * rnormal(), .001)
generate g = 1 + mod(_n, 3)
generate str4 sd = string(district)
generate double neg = cond(_n == 3, -.1, se)
generate double nul = cond(_n == 3, 0, se)
generate double mis = cond(inrange(_n, 3, 5), ., se)
generate double md = cond(_n < 5, ., district)
generate double x2 = 2 * x
generate double one = 1
generate double y3 = 2 * x + 1
"#;

// =============================================================================================
// Return codes
// =============================================================================================

/// What follows `meta`, and the return code.
const GRAMMAR_RC: &[(&str, i32)] = &[
    ("meregress", 301),
    ("meregress, variance", 301),
    ("meregress, bogus", 301),
    ("meregress es x || district:, essevariable(se)", 0),
    ("mereg es x || district:, esse(se)", 0),
    ("meregress es x || distr:, esvar(vr)", 0),
    ("meregress es x, essevariable(se) || district:", 0),
    (
        "meregress es x || district: || school: ||, essevariable(se)",
        0,
    ),
    ("meregress es x ||district:x, essevariable(se)", 0),
    ("meregress es x || district :x, essevariable(se)", 0),
    ("meregress es (x) || district:, essevariable(se)", 0),
    ("meregress es x-z || district: x*, essevariable(se)", 0),
    ("meregress es || sd:, essevariable(se)", 0),
    ("meregress es x || _all:, essevariable(se)", 0),
    (
        "meregress es x || district: || district: x, noconstant essevariable(se)",
        0,
    ),
    (
        "meregress es x || district: || school:, noconstant essevariable(se)",
        0,
    ),
    ("meregress es x || district:", 100),
    ("meregress es x, essevariable(se)", 100),
    ("meregress || district:, essevariable(se)", 100),
    (
        "meregress es, noconstant || district:, essevariable(se)",
        100,
    ),
    ("meregress es x || district:, essevariable()", 100),
    (
        "meregress es x || district:, essevariable() esvarvariable(vr)",
        0,
    ),
    (
        "meregress es x || district:, essevariable(se) essevariable(se)",
        198,
    ),
    (
        "meregress es x || district:, essevariable(se) esvarvariable(vr)",
        198,
    ),
    ("meregress es x || district:, essevariable(se school)", 103),
    ("meregress es x || district:, ESSEvariable(se)", 198),
    ("meregress es x || district, essevariable(se)", 198),
    (
        "meregress es x || district school: x, essevariable(se)",
        198,
    ),
    (
        "meregress es x if g < 3 || district: if g < 2, essevariable(se)",
        198,
    ),
    (
        "meregress es x || district: if g < 3 in 1/50, essevariable(se)",
        0,
    ),
    ("meregress es x [aw=se] || district:, essevariable(se)", 101),
    ("meregress es x [fw=g] || district:, essevariable(se)", 101),
    ("meregress nope x || district:, essevariable(se)", 111),
    ("meregress es nope || district:, essevariable(se)", 111),
    ("meregress es x || nope:, essevariable(se)", 111),
    ("meregress es x || nope: nope, essevariable(se)", 111),
    ("meregress es x || district: nope, essevariable(nope)", 111),
    // Any unusable variable in a random-effects equation.
    ("meregress es x || district: nope, essevariable(se)", 198),
    ("meregress es x || district: i.nope, essevariable(se)", 198),
    ("meregress es x || district: sd, essevariable(se)", 198),
    ("meregress es x || district: L.x, essevariable(se)", 198),
    ("meregress es x || district: nope", 198),
    (
        "meregress es x || district: nope, essevariable(se) cformat(abc)",
        198,
    ),
    (
        "meregress es x if g > 9 || district: nope, essevariable(se)",
        198,
    ),
    (
        "meregress es x if nope > 2 || district: nope, essevariable(se)",
        111,
    ),
    (
        "meregress es nope || district: x, essevariable(se) covariance(bogus)",
        111,
    ),
    (
        "meregress es nope || district:, essevariable(se) reml mle",
        111,
    ),
    ("meregress es nope || district:", 111),
    ("meregress es nope", 100),
    ("meregress es x || district:, essevariable(nope)", 111),
    ("meregress es x || district:, essevariable(s*)", 103),
    ("meregress es x || district:, essevariable(c.se)", 101),
    ("meregress es x || i.district:, essevariable(se)", 101),
    ("meregress es x || :x, essevariable(se)", 101),
    // Equations of one level are adjacent and share no effect; the last has the constant.
    (
        "meregress es || district: || district:, essevariable(se)",
        0,
    ),
    (
        "meregress es || district: x || district: x2, noconstant essevariable(se)",
        0,
    ),
    (
        "meregress es || district: x || district: x, essevariable(se)",
        198,
    ),
    (
        "meregress es || district: x z || district: z, covariance(uns) essevariable(se)",
        198,
    ),
    (
        "meregress es || district:, collinear || district:, essevariable(se)",
        0,
    ),
    (
        "meregress es || district:, collinear || district:, collinear essevariable(se)",
        198,
    ),
    (
        "meregress es || district: || school: || district:, essevariable(se)",
        198,
    ),
    ("meregress es L.x || district:, essevariable(se)", 111),
    ("meregress sd x || district:, essevariable(se)", 109),
    ("meregress es sd || district:, essevariable(se)", 109),
    // Standard errors must be positive in the whole dataset, but may be missing.
    (
        "meregress es x in 10/60 || district:, essevariable(neg)",
        459,
    ),
    ("meregress es x || district:, essevariable(nul)", 459),
    ("meregress es x || district:, essevariable(mis)", 0),
    ("meregress es x || md:, essevariable(se)", 0),
    (
        "meregress es x || district:, noconstant essevariable(se)",
        503,
    ),
    (
        "meregress es x || district: one, covariance(exchangeable) essevariable(se)",
        3301,
    ),
    (
        "meregress es x if g > 9 || district:, essevariable(se)",
        2001,
    ),
    ("meregress es x in 1/2 || district:, essevariable(se)", 2001),
    (
        "meregress es x in 1/2, noconstant || district:, essevariable(se)",
        2001,
    ),
    ("meregress x2 x || district:, essevariable(se)", 459),
    ("meregress y3 x || district:, essevariable(se)", 459),
    ("meregress one x || district:, essevariable(se)", 459),
    // The outcome is not among the variables that moderators are looked up in.
    ("meregress es es || district:, essevariable(se)", 111),
    ("meregress es c.es#c.x || district:, essevariable(se)", 111),
    ("meregress es || district: es, essevariable(se)", 0),
    ("meregress es x || district:, essevariable(se)", 0),
    ("meregress", 0),
    ("meregress, variance level(99)", 0),
    ("meregress, estmetric", 0),
    ("meregress, estmetric nofetable", 198),
    ("meregress, estmetric noretable", 198),
    ("meregress, nofetable noretable", 0),
    ("meregress, level()", 0),
    ("meregress, level(200)", 198),
    ("meregress, cformat(abc)", 7),
    ("meregress if x > 0", 100),
    ("meregress, bogus", 198),
    ("meregress, mle", 198),
    ("meregress, essevariable(se)", 198),
];

/// After `SMALL`: time-series data, and variables near the thresholds of the numerical checks.
const EDGES: &str = r#"
xtset district school
generate double e = rnormal()
generate double far = 1e5 + es
generate double near = x + 3e-5 * e
generate double apart = x + 1e-4 * e
generate double sum = x + .01 * z + 1e-5 * e
generate double tiny = 1e-11 * es
generate double small = 1e-9 * es
generate double zero = 0
generate double s0 = cond(_n == 3, 1e-7, se)
generate double s1 = cond(_n == 3, 2e-7, se)
generate double v0 = cond(_n == 3, 1e-14, vr)
generate double v1 = cond(_n == 3, 2e-14, vr)
generate double vn = cond(_n == 3, -1, vr)
"#;

/// What follows `meta meregress`, and the return code.
const EDGE_RC: &[(&str, i32)] = &[
    // Time-series operators: in the random effects only.
    ("es x || district: L.x, essevariable(se)", 0),
    ("es x || district: L(1/2).z D.x, essevariable(se)", 0),
    ("es x || district: i.L.g, essevariable(se)", 0),
    ("es x || district: c.x#c.L.z, essevariable(se)", 0),
    ("es x if L.x < . || district: x, essevariable(se)", 0),
    ("es x || district: L.nope, essevariable(se)", 198),
    ("es x || district: L.sd, essevariable(se)", 198),
    ("es L.x || district:, essevariable(se)", 101),
    ("es c.x#c.L.z || district:, essevariable(se)", 101),
    ("L.es x || district:, essevariable(se)", 101),
    ("es x || L.district:, essevariable(se)", 101),
    ("es x || district:, essevariable(L.se)", 101),
    ("es L.nope || district:, essevariable(se)", 111),
    ("es L.sd || district:, essevariable(se)", 109),
    ("es L.x || nope:, essevariable(se)", 111),
    ("es L.x || district: nope, essevariable(se)", 198),
    ("es L.x || district:", 100),
    // The outcome is screened ahead of the moderators, for collinearity with the constant too.
    ("far x || district:, essevariable(se)", 459),
    ("far x, noconstant || district:, essevariable(se)", 0),
    ("far || district:, essevariable(se)", 0),
    ("near x || district:, essevariable(se)", 459),
    ("apart x || district:, essevariable(se)", 0),
    ("sum x z || district:, essevariable(se)", 0),
    ("sum z x || district:, essevariable(se)", 459),
    ("tiny x || district:, essevariable(se)", 459),
    ("tiny || district:, essevariable(se)", 0),
    ("small x || district:, essevariable(se)", 0),
    ("zero x || district:, essevariable(se)", 459),
    ("zero || district:, essevariable(se)", 430),
    // Sampling errors that are zero in single precision.
    ("es x || district:, essevariable(s0)", 459),
    ("es x if _n > 3 || district:, essevariable(s0)", 0),
    ("es x || district:, essevariable(s1)", 0),
    ("es x || district:, esvarvariable(v0)", 459),
    ("es x || district:, esvarvariable(v1)", 0),
    ("es x || district:, esvarvariable(vn)", 459),
    ("es x if _n > 3 || district:, esvarvariable(vn)", 0),
    // Options, `if`, and `in` of equations without a level.
    (
        "es x || district: x || , covariance(unstructured) essevariable(se)",
        0,
    ),
    ("es x || district: x || , noconstant essevariable(se)", 0),
    ("es x || , cov(un) || district: x, essevariable(se)", 0),
    (
        "es x || , noconstant collinear || district: x, essevariable(se)",
        0,
    ),
    (
        "es x || district: x, cov(un) || , cov(ind) essevariable(se)",
        198,
    ),
    (
        "es x || district: x, noconstant || , cov(id) essevariable(se)",
        198,
    ),
    (
        "es x || , noconstant || district: x, cov(id) essevariable(se)",
        198,
    ),
    (
        "es x || district: x || , cov(ex) || , cov(un) essevariable(se)",
        198,
    ),
    (
        "es x || district: x || , cov(un) || school:, essevariable(se)",
        0,
    ),
    ("es x || district: x || z, essevariable(se)", 198),
    ("es x || district: x || if g < 3, essevariable(se)", 0),
    ("es x || district: x || if nope > 0, essevariable(se)", 111),
    ("es x || district: x || if g < 3", 100),
    ("es x || district: || in 1/3, essevariable(se)", 0),
    ("es x || district: || in 1/2, essevariable(se)", 2001),
    ("es x || district: || if zero, essevariable(se)", 2001),
    ("es x x2, collinear || district:, essevariable(se)", 0),
    ("es x, collinear || district: x x2, essevariable(se)", 0),
    (
        "es x || district: x x2, collinear || , covariance(un) essevariable(se)",
        0,
    ),
    (
        "es x, collinear || district: x, collinear essevariable(se)",
        198,
    ),
    ("es x || district: x x, essevariable(se)", 0),
    ("es x || district: x x, collinear essevariable(se)", 198),
    ("es x || district: c.x x, collinear essevariable(se)", 198),
    (
        "es x || district: x x || school:, collinear essevariable(se)",
        0,
    ),
    ("es x || district: i.g i.g, collinear essevariable(se)", 0),
    ("es x || district: zero, collinear essevariable(se)", 3498),
    ("es x || district: x zero, collinear essevariable(se)", 3498),
    ("es x || district: zero, essevariable(se)", 0),
];

/// Options of `meta meregress es x || district: x, essevariable(se)`.
const OPTION_RC: &[(&str, i32)] = &[
    ("reml", 0),
    ("mle", 0),
    ("ml", 0),
    ("reml mle", 198),
    ("covariance(independent)", 0),
    ("cov(ind)", 0),
    ("cov(exch)", 0),
    ("cov(id)", 0),
    ("cov(uns)", 0),
    ("cov(bogus)", 198),
    ("cov()", 0),
    ("cov(un) cov(id)", 198),
    ("collinear", 0),
    ("level(99.99)", 0),
    ("level(5)", 198),
    ("level()", 0),
    ("level(90) level(95)", 198),
    ("stddeviations", 0),
    ("variance", 0),
    ("estmetric", 0),
    ("stddeviations variance", 184),
    ("estmetric variance", 198),
    ("noretable", 0),
    ("nofetable", 0),
    ("noheader", 0),
    ("nogroup", 0),
    ("nohomtest", 0),
    ("coeflegend", 0),
    ("noci", 0),
    ("nopvalues", 0),
    ("vsquish", 0),
    ("baselevels", 0),
    ("nolstretch", 0),
    ("nocnsreport", 0),
    ("cformat(%9.3f)", 0),
    ("cformat(abc)", 7),
    ("cformat()", 0),
    ("sformat(%s)", 7),
    ("technique(bfgs)", 0),
    ("technique(bhhh)", 198),
    ("technique(bogus)", 198),
    ("technique(nr 5 bfgs 10)", 198),
    ("technique()", 0),
    ("difficult", 0),
    ("log", 0),
    ("nolog", 0),
    ("tolerance(1e-8)", 0),
    ("iterate(50)", 0),
    ("iterate(-1)", 0),
    ("iterate(abc)", 198),
    ("iterate(1.5)", 198),
    ("iterate()", 198),
    ("tolerance(abc)", 198),
    ("ltolerance()", 198),
    ("emiterate(1.5)", 198),
    ("emtolerance(abc)", 198),
    ("emiterate(5)", 0),
    ("matsqrt", 0),
    ("matlog", 0),
    ("matsqrt matlog", 198),
    ("eform", 198),
    ("or", 198),
    ("small", 198),
    ("notable", 198),
    ("nolrtest", 198),
    ("from(1)", 198),
    ("vce(robust)", 198),
    ("dfmethod(kroger)", 198),
    ("residuals(independent)", 198),
    ("bogus", 198),
    // Shortest abbreviations.
    ("stderr", 0),
    ("nostderr", 0),
    ("nostde", 198),
    ("nostderr variance", 0),
    ("nostderr estmetric", 0),
    ("noh", 198),
    ("nohom", 198),
    ("nohomt", 0),
    ("homt", 0),
    ("hom", 198),
    ("lo", 0),
    ("nolo", 0),
    ("nol", 198),
    ("emlo", 198),
    ("emdot", 0),
    ("emdots", 0),
    ("coefl", 0),
    ("coeflegend", 0),
    ("selegend", 0),
    ("sele", 198),
    ("fvlabel", 198),
    ("fvlab", 198),
    ("nofvla", 198),
    ("nofvlab", 198),
    ("lstretch", 198),
    ("nolstretc", 198),
    ("header", 198),
    ("head", 198),
    ("retable", 198),
    ("ret", 198),
    ("group", 198),
    ("gr", 198),
    ("omit", 0),
    ("omitted", 0),
    ("noomit", 0),
    ("noomitted", 0),
    ("emptyc", 0),
    ("noemptycells", 0),
    ("dots", 0),
    ("trace", 0),
    ("gradient", 0),
    ("showstep", 0),
    ("hessian", 0),
    ("showtolerance", 0),
    ("nonrtolerance", 0),
    ("fvwrap(2)", 0),
    ("fvwrap(-1)", 198),
    ("fvwrap(1.5)", 198),
    ("fvwrapon(width)", 0),
    ("fvwrapon(x)", 198),
    ("cformat(%td)", 0),
    ("cformat(9.2f)", 7),
    // Repeated options, and pairs.
    ("mle mle", 198),
    ("reml reml", 198),
    ("variance variance", 0),
    ("stddeviations stddeviations", 0),
    ("nolog nolog", 0),
    ("log log", 198),
    ("nohomtest nohomtest", 0),
    ("difficult difficult", 198),
    ("vsquish vsquish", 198),
    ("noheader noheader", 198),
    ("collinear collinear", 198),
    ("iterate(5) iterate(5)", 198),
    ("cformat(%9.2f) cformat(%9.2f)", 198),
    ("header noheader", 198),
    ("homtest nohomtest", 0),
    ("log nolog", 198),
    ("omitted noomitted", 198),
    ("noci nopvalues", 198),
    ("coeflegend selegend", 198),
    ("emlog emdots", 198),
    ("cov(custom)", 198),
    ("cov(ind un)", 198),
];

/// Options of `meta meregress` that replays the results.
const REPLAY_RC: &[(&str, i32)] = &[
    ("hom", 198),
    ("homt", 0),
    ("nohomtest nohomtest", 198),
    ("homtest nohomtest", 198),
    ("variance variance", 198),
    ("stddeviations variance", 198),
    ("stddeviations stddeviations", 198),
    ("level(80) level(90)", 198),
    ("header noheader", 198),
    ("noheader noheader", 198),
    ("nofvlabel nofvlabel", 0),
    ("noci nopvalues", 198),
    ("coeflegend selegend", 198),
    ("fvwrap(-1)", 198),
    ("fvwrapon(x)", 198),
    ("cformat(%td)", 0),
    ("sformat(abc)", 7),
    ("nolog", 198),
    ("nostderr", 198),
    ("trace", 198),
    ("or", 198),
];

const OPTIONS_HEAD: &str = "meregress es x || district: x, essevariable(se)";

/// Meta-analysis data with a study label, a size, and variables of other types to list.
const PLOTTED: &str = r#"
clear all
set more off
set graphics off
set seed 7
set obs 10
generate str8 nm = "s" + string(_n)
generate g = 1 + mod(_n, 2)
generate yr = 2000 + _n
generate ss = 40 + _n
generate double e = rnormal()
generate double s = .2 + .1 * runiform()
generate double lo = e - 2 * s
generate double hi = e + 2 * s
generate n1 = 20 + _n
generate double m1 = 1 + rnormal()
generate double sd1 = 1 + .2 * runiform()
generate n2 = 25 + _n
generate double m2 = .5 + rnormal()
generate double sd2 = 1 + .2 * runiform()
generate a = 5 + _n
generate b = 12
generate c = 9 - mod(_n, 4)
generate d = 11
quietly save plotted, replace
"#;

const LABELLED: &str = "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)";
const MEANS: &str = "use plotted, clear\nquietly meta esize n1 m1 sd1 n2 m2 sd2, studylabel(nm)";

/// A declared data variable that is gone, a label or size variable that is gone (needed
/// to sort only), and the commands that do not need them.
const DROPPED_RC: &[(&str, &[(&str, i32)])] = &[
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm)\ndrop e",
        &[
            ("forestplot", 111),
            ("forestplot _id _plot", 111),
            ("forestplot, subgroup(g)", 111),
            ("forestplot, cumulative(yr)", 111),
            ("forestplot nope", 111),
            ("forestplot, bogus", 111),
            ("funnelplot", 0),
            ("summarize", 0),
            ("regress yr", 0),
            ("bias, egger", 0),
            ("trimfill", 0),
            ("query", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e lo hi\ndrop hi",
        &[("forestplot", 111), ("summarize", 0)],
    ),
    (
        "use plotted, clear\nquietly meta set e s\nrename e e2",
        // `e` abbreviates the new name.
        &[
            ("forestplot", 0),
            ("forestplot, sort(yr)", 0),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta esize n1 m1 sd1 n2 m2 sd2\ndrop sd2",
        &[
            ("forestplot", 111),
            ("forestplot, sort(yr)", 111),
            ("funnelplot", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta esize a b c d\ndrop d",
        &[("forestplot", 111), ("summarize", 0)],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm)\ndrop nm",
        &[
            ("forestplot", 0),
            ("forestplot, sort(yr)", 111),
            ("forestplot, sort(_meta_es)", 111),
            ("forestplot, cumulative(yr)", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studysize(ss)\ndrop ss",
        &[("forestplot", 0), ("forestplot, sort(yr)", 111)],
    ),
];

/// Declared variables that are strings.
const DECLARE_RC: &[(&str, i32)] = &[
    ("set nm s", 7),
    ("set e nm", 7),
    ("set nm lo hi", 7),
    ("set nm s, studylabel(nope)", 111),
    ("set nm s, studysize(nope)", 111),
    ("set nm s, studysize(nm)", 109),
    ("set nm s, bogus", 198),
    ("set nm nope", 111),
    ("set e s in 1/100", 198),
    ("esize nm b c d", 109),
    ("esize nm b c d, studylabel(nope)", 109),
    ("esize nm b c d, bogus", 109),
];

/// Forest plots after the values of the declared variables changed: studies without a value are
/// left out; `sort()` declares the data anew.
const CHANGED_RC: &[(&str, &[(&str, i32)])] = &[
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)\ndrop e\ngenerate str1 e = \"a\"",
        &[
            ("forestplot", 2000),
            ("forestplot, bogus", 2000),
            ("forestplot, subgroup(g)", 2000),
            ("forestplot, sort(yr)", 7),
            ("forestplot, sort(yr) bogus", 7),
            ("forestplot if _n < 4", 2000),
            ("summarize", 0),
            ("update", 7),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)\ndrop ss\ngenerate str1 ss = \"a\"",
        &[
            ("forestplot", 0),
            ("forestplot, bogus", 198),
            ("forestplot, subgroup(g)", 0),
            ("forestplot, sort(yr)", 109),
            ("forestplot, sort(yr) bogus", 109),
            ("forestplot if _n < 4", 0),
            ("summarize", 0),
            ("update", 109),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)\ndrop nm\ngenerate nm = _n",
        &[
            ("forestplot", 0),
            ("forestplot, bogus", 198),
            ("forestplot, subgroup(g)", 0),
            ("forestplot, sort(yr)", 0),
            ("forestplot, sort(yr) bogus", 198),
            ("forestplot if _n < 4", 0),
            ("summarize", 0),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)\nreplace e = . in 1/4",
        &[
            ("forestplot", 0),
            ("forestplot, bogus", 198),
            ("forestplot, subgroup(g)", 0),
            ("forestplot, sort(yr)", 0),
            ("forestplot, sort(yr) bogus", 198),
            ("forestplot if _n < 4", 2000),
            ("summarize", 0),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s, studylabel(nm) studysize(ss)\nreplace e = .",
        &[
            ("forestplot", 2000),
            ("forestplot, bogus", 2000),
            ("forestplot, subgroup(g)", 2000),
            ("forestplot, sort(yr)", 2000),
            ("forestplot, sort(yr) bogus", 2000),
            ("forestplot if _n < 4", 2000),
            ("summarize", 0),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta esize a b c d\ndrop a\ngenerate str1 a = \"a\"",
        &[
            ("forestplot", 2000),
            ("forestplot, bogus", 2000),
            ("forestplot, subgroup(g)", 2000),
            ("forestplot, sort(yr)", 109),
            ("forestplot, sort(yr) bogus", 109),
            ("forestplot if _n < 4", 2000),
            ("summarize", 0),
            ("update", 109),
        ],
    ),
    (
        "use plotted, clear\nquietly meta esize a b c d\nreplace a = .",
        &[
            ("forestplot", 2000),
            ("forestplot, bogus", 2000),
            ("forestplot, subgroup(g)", 2000),
            ("forestplot, sort(yr)", 2000),
            ("forestplot, sort(yr) bogus", 2000),
            ("forestplot if _n < 4", 2000),
            ("summarize", 0),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s\ndrop _meta_id",
        &[
            ("forestplot, sort(yr)", 111),
            ("forestplot, sort(yr) bogus", 111),
            ("update", 0),
        ],
    ),
    (
        "use plotted, clear\nquietly meta set e s\ndrop _meta_studylabel",
        &[
            ("forestplot, sort(yr)", 111),
            ("forestplot, sort(yr) bogus", 111),
            ("update", 0),
        ],
    ),
];

/// `(column, mask, return code)` of `columnopts(<column>, mask("<mask>"))`.
const MASK_RC: &[(&str, &str, i32)] = &[
    ("_es", "%9.2f", 0),
    ("_es", "(%9.2f)", 0),
    ("_es", "%5.0f%%", 0),
    ("_es", "%%%8.2f", 0),
    ("_es", "%-9.2f", 0),
    ("_es", "%9.2fc", 0),
    ("_es", "", 0),
    ("_es", "%", 198),
    ("_es", "%%", 198),
    ("_es", "%s", 198),
    ("_es", "%9", 198),
    ("_es", "%9.2q", 198),
    ("_es", "%9.2f%", 198),
    ("_es", "%9.2f %9.2f", 198),
    ("_es", "abc", 198),
    ("_es", "a%", 198),
    ("_weight", "%", 198),
    ("_se", "%", 198),
    ("yr", "%", 198),
    // Text is not formatted.
    ("nm", "%", 0),
    ("_id", "%", 0),
    ("_plot", "%", 0),
];

/// `(column, format, return code)` of `columnopts(<column>, format(<format>))`.
const FORMAT_RC: &[(&str, &str, i32)] = &[
    ("_es", "%9.3f", 0),
    ("_es", "\"%9.3f\"", 0),
    ("_es", "%9.0gc", 0),
    ("_es", "%td", 0),
    ("_es", "%", 7),
    ("_es", "%9", 7),
    ("_es", "%s", 7),
    ("_es", "abc", 7),
    ("_es", "%9.2f%", 7),
    ("yr", "%9.2q", 7),
    ("_id", "%9s", 0),
    ("_id", "%-9s", 0),
    ("_id", "%9.2f", 7),
];

/// Run every table (`(data, commands)`), check it against Stata and against the table itself.
fn return_codes(id: &str, head: &str, tables: &[(&str, Vec<(String, i32)>)]) {
    let _guard = engine_lock();
    let mut script = String::from(head);
    let mut matrices = Vec::new();
    let mut scalars = Vec::new();
    for (t, (data, table)) in tables.iter().enumerate() {
        writeln!(script, "{data}\nmatrix RC{t} = J({}, 2, .)", table.len()).unwrap();
        for (i, (command, rc)) in table.iter().enumerate() {
            let k = i + 1;
            writeln!(
                script,
                "capture noisily meta {command}\nmatrix RC{t}[{k}, 1] = _rc\n\
                 matrix RC{t}[{k}, 2] = {rc}"
            )
            .unwrap();
        }
        writeln!(
            script,
            "mata: st_numscalar(\"bad{t}\", sum(st_matrix(\"RC{t}\")[., 1] :!= \
             st_matrix(\"RC{t}\")[., 2]))"
        )
        .unwrap();
        matrices.push(format!("RC{t}"));
        scalars.push(scalar_key::scalar(&format!("bad{t}")));
    }
    let case = DiffCase::new(id, script)
        .require_scalars(scalars)
        .require_matrices(matrices);
    run(&case);
}

fn rows(table: &[(&str, i32)], head: &str) -> Vec<(String, i32)> {
    let row = |&(tail, rc): &(&str, i32)| (format!("{head}{tail}"), rc);
    table.iter().map(row).collect()
}

#[test]
fn wave2c_m21_meta_meregress_return_codes_parity() {
    return_codes(
        "wave2c_m21_meta_meregress_return_codes",
        SMALL,
        &[
            ("", rows(GRAMMAR_RC, "")),
            ("", rows(OPTION_RC, &format!("{OPTIONS_HEAD} "))),
            (
                "quietly meta meregress es x || district:, essevariable(se)",
                rows(REPLAY_RC, "meregress, "),
            ),
            (EDGES, rows(EDGE_RC, "meregress ")),
        ],
    );
}

#[test]
fn wave2c_m21_meta_forestplot_return_codes_parity() {
    let mut tables: Vec<(&str, Vec<(String, i32)>)> = (DROPPED_RC.iter().chain(CHANGED_RC))
        .map(|(data, t)| (*data, rows(t, "")))
        .collect();
    let columns = |col: &str| match col {
        "_id" | "_plot" => "_id _plot".to_string(),
        _ => format!("_id {col} _plot"),
    };
    let option = |col: &str, option: String, rc: i32| {
        (
            format!("forestplot {}, columnopts({col}, {option})", columns(col)),
            rc,
        )
    };
    let mask = |&(col, mask, rc): &(&str, &str, i32)| option(col, format!("mask(\"{mask}\")"), rc);
    let format =
        |&(col, format, rc): &(&str, &str, i32)| option(col, format!("format({format})"), rc);
    tables.push(("use plotted, clear", rows(DECLARE_RC, "")));
    tables.push((LABELLED, MASK_RC.iter().map(mask).collect()));
    tables.push((MEANS, FORMAT_RC.iter().map(format).collect()));
    return_codes("wave2c_m21_meta_forestplot_return_codes", PLOTTED, &tables);
}

/// What the `meta` commands leave in `r()`, and in the data.
#[test]
fn wave2c_m21_meta_returned_results_parity() {
    let _guard = engine_lock();
    let commands = [
        "set e nope",
        "set e s",
        "clear",
        "esize n1 m1 sd1 n2 m2 sd2",
        "clear",
        "summarize",
        "set e s if yr > r(mean)",
        "summarize if yr > r(mean)",
        "set e s",
        "query",
        "query, bogus",
        "update, fixed",
        "update, bogus",
        "summarize, bogus",
        "regress yr, bogus",
        "regress yr",
        "regress yr if yr > r(mean)",
        "forestplot, bogus",
        "forestplot",
        "forestplot if yr > r(mean)",
        "funnelplot, bogus",
        "bias, bogus",
        "bias, egger",
        "trimfill, bogus",
        "meregress e yr || g:, essevariable(s)",
        "meregress e yr if yr > r(mean) || g:, essevariable(s)",
        "meregress, bogus",
        "nope",
    ];
    let mut script = format!("{PLOTTED}matrix kept = J({}, 3, .)\n", commands.len());
    for (i, command) in commands.iter().enumerate() {
        let k = i + 1;
        writeln!(
            script,
            "quietly summarize yr\ncapture noisily meta {command}\nlocal rc = _rc\n\
             matrix kept[{k}, 1] = (`rc', r(N), r(mean))"
        )
        .unwrap();
    }
    script.push_str(
        r#"
use plotted, clear
quietly meta set e s, studylabel(nm)
gsort -yr
replace e = 10 in 1
replace e = . in 2
meta forestplot, sort(yr)
mkmat _meta_id _meta_es _meta_cil yr e, matrix(data)
scalar sorted = "`: sortedby'/`: char _dta[_meta_setcmdline]'"
"#,
    );
    let case = DiffCase::new("wave2c_m21_meta_returned_results", script)
        .require_scalars([scalar_key::scalar("sorted")])
        .require_matrices(["kept", "data"]);
    run(&case);
}

/// Stata fits these; they are not implemented, and nothing is posted.
#[test]
fn wave2c_m21_meta_meregress_not_implemented() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(SMALL).expect("the data");
    session
        .run_script("matrix A = (., .6 \\ .6, .2)\nconstraint 1 x = .2\ngenerate study = _n")
        .expect("the inputs");
    let commands = [
        "meta meregress es x || _all: R.district, essevariable(se)",
        "meta meregress es x || district: x, covariance(custom A) essevariable(se)",
        "meta meregress es x, constraints(1) || district:, essevariable(se)",
        "meta meregress es x || district:, essevariable(se) emonly",
        // Too many second derivatives to hold.
        "meta meregress es x || _all: i.study, covariance(unstructured) essevariable(se)",
        "meta multilevel es x, relevels(district) essevariable(se)",
    ];
    let mut code = |command: &str| {
        session
            .run_script(&format!("capture {command}\nscalar code = _rc"))
            .expect(command);
        match session.scalar("code") {
            Some(StataScalar::Float(rc)) => *rc,
            other => panic!("{command}: {other:?}"),
        }
    };
    for command in commands {
        assert_eq!(code(command), 199.0, "{command}");
    }
    code("meta meregress es x || district: || school:, essevariable(se)");
    for stat in ["fitted", "residuals", "rstandard", "reffects"] {
        let command = format!("predict double p*, {stat}");
        assert_eq!(code(&command), 199.0, "{command}");
    }
    assert_eq!(code("confirm variable p1"), 111.0);
}

// =============================================================================================
// Results
// =============================================================================================

/// `keepm tag`: the names and macros of `e()` and `r(table)` as the string scalar `s_<tag>`; the
/// counts as `n_<tag>`; the log likelihood and the homogeneity test as `f_<tag>`; `e(b)`, `e(V)`,
/// and `r(table)` as `b_<tag>`, `v_<tag>`, and `t_<tag>`.
const KEEP: &str = r#"
program define keepm
    args tag
    tempname B V T
    matrix `T' = r(table)
    local level = r(level)
    matrix `B' = e(b)
    matrix `V' = e(V)
    local text "`: colfullnames `B''/`: rowfullnames `V''/`: colfullnames `V''"
    local text `"`text'/`: rowfullnames `T''/`: colfullnames `T''"'
    foreach m in cmd cmdline method title depvar indepvars ivars redim vartypes revars essevariable esvarvariable technique ml_method opt optmetric chi2type properties predict {
        local text `"`text'; `m'=`e(`m')'"'
    }
    scalar s_`tag' = `"`text'"'
    matrix n_`tag' = (e(N), e(k), e(k_f), e(k_r), e(k_rs), e(k_rc), e(rank), e(df_m), e(converged), e(rc), e(df_Q_M), `level', e(nostderr), e(se_failed))
    foreach m in N_g g_min g_avg g_max {
        matrix n_`tag' = n_`tag', e(`m')
    }
    matrix f_`tag' = (e(ll), e(Q_M), e(p_Q_M))
    matrix b_`tag' = `B'
    matrix v_`tag' = `V'
    matrix t_`tag' = `T'
end
program define keepb
    args tag
    keepm `tag'
    * At a boundary only the fixed portion is defined; the rank counts the other parameters.
    matrix n_`tag'[1, 7] = -1
    local k = e(k_f)
    matrix b_`tag' = b_`tag'[1, 1..`k']
    matrix v_`tag' = v_`tag'[1..`k', 1..`k']
    matrix t_`tag' = t_`tag'[1..9, 1..`k']
end
"#;

/// `(tag, commands before, what follows "meta meregress")`.
type Model = (&'static str, &'static str, &'static str);

const MODELS: &[Model] = &[
    ("two", "", "es x || district:, essevariable(se)"),
    ("only", "", "es || region:, essevariable(se) mle"),
    (
        "three",
        "",
        "es x w || region: || district:, essevariable(se)",
    ),
    (
        "four",
        "",
        "es x || region: || district: || sch:, essevariable(se) mle variance",
    ),
    (
        "ind",
        "",
        "es x w || region: || district: x w, essevariable(se)",
    ),
    (
        "un",
        "",
        "es x || district: x, covariance(unstructured) essevariable(se) level(90)",
    ),
    (
        "unv",
        "",
        "es x w || region: || district: x w, covariance(unstructured) essevariable(se) variance",
    ),
    (
        "une",
        "",
        "es x w || district: x w, covariance(unstructured) essevariable(se) estmetric mle",
    ),
    (
        "ex",
        "",
        "es x w || district: x w, covariance(exchangeable) essevariable(se)",
    ),
    (
        "exv",
        "",
        "es x || district: x, covariance(exchangeable) essevariable(se) variance",
    ),
    (
        "id",
        "",
        "es x w || district: x w, covariance(identity) essevariable(se)",
    ),
    // Two equations for one level, and options in the equations.
    (
        "same",
        "",
        "es x, essevariable(se) || district: || district: x w, noconstant cov(un) || sch:, mle",
    ),
    (
        "nocons",
        "",
        "es x w, noconstant || district: x, noconstant essevariable(se)",
    ),
    (
        "string",
        "",
        "es x if g < 3 in 9/400 || name: x, essevariable(se)",
    ),
    ("factor", "", "es i.g##c.x || district:, essevariable(se)"),
    (
        "refac",
        "",
        "es || district: i.g, covariance(identity) essevariable(se)",
    ),
    // `o.x2` in the fixed portion; of the random slopes the one with the larger variance stays.
    (
        "coll",
        "generate double x2 = 2 * x",
        "es x x2 w || district: x x2, essevariable(se)",
    ),
    ("var", "", "es x || district:, esvarvariable(vr)"),
    // Of the equations of a level the last has the constant.
    (
        "last",
        "",
        "es x || district: x, cov(un) || district: w || sch: || sch:, essevariable(se)",
    ),
    // Rows without a value are dropped; sampling errors of very different size.
    (
        "scale",
        "replace x = . in 7\nreplace se = . in 50/52\nreplace se = 5 in 100/140\n\
         generate double w4 = w + 4",
        "es x || district: w4, essevariable(se)",
    ),
    // `L.lead` is `w`; `far` is constant and `tiny` is zero to working precision.
    (
        "ts",
        "generate t = _n\ntsset t\ngenerate double lead = F.w",
        "es x || district: L.lead, essevariable(se)",
    ),
    (
        "drop",
        "generate double far = 1e5 + w\ngenerate double tiny = 1e-12 * x",
        "es tiny w || district: far, essevariable(se)",
    ),
    // Without standard errors of the random portion.
    (
        "noerr",
        "",
        "es w || district: w, covariance(unstructured) essevariable(se) nostderr",
    ),
    (
        "noerrv",
        "",
        "es w || district: w, covariance(exchangeable) essevariable(se) nostderr variance mle",
    ),
    (
        "keep",
        "",
        "es w || district: x w, collinear essevariable(se)",
    ),
    // The last `if` selects rows of the homogeneity test only.
    (
        "pool",
        "",
        "es x || district: x || if g < 3, covariance(unstructured) essevariable(se)",
    ),
    // Next to factor variables the first random slopes stay.
    (
        "first",
        "",
        "es w || district: x2 i.g x, covariance(identity) essevariable(se)",
    ),
    // Lists of three names or more are shortened, and numbered when still long.
    (
        "long",
        "generate double slope_of_x = x\ngenerate double slope_of_w = w\n\
         generate double other_one = x * w",
        "es w || district: slope_of_x slope_of_w, noconstant cov(ex) \
         || sch: slope_of_x slope_of_w other_one, cov(ex) essevariable(se)",
    ),
    (
        "longv",
        "",
        "es w || region: slope_of_x slope_of_w other_one, cov(id) \
         || district: other_one slope_of_x, cov(id) essevariable(se) variance",
    ),
];

/// Estimates at the boundary of the parameter space, and others that Stata has to few digits.
const BOUNDARY: &[Model] = &[
    ("one", "", "es0 x || district:, essevariable(se)"),
    ("two", "", "es0 x || region: || district:, essevariable(se)"),
    (
        "twov",
        "",
        "es0 x || region: || district:, essevariable(se) variance mle",
    ),
    // One group at the outer level.
    (
        "all",
        "",
        "es x || _all: || district:, essevariable(se) mle iterate(100)",
    ),
    // Sampling errors over six powers of ten.
    (
        "ratio",
        "replace se = 1000 in 1/60\nreplace se = 1e-3 in 200/230",
        "es w || district: w, covariance(unstructured) essevariable(se)",
    ),
];

/// Stata's estimates to more digits.
const CLOSE: &str = "tolerance(1e-12) nrtolerance(1e-12)";

fn models_script(models: &[Model], keep: &str, close: &str) -> String {
    let mut script = format!("{NESTED}{KEEP}");
    for (tag, data, command) in models {
        writeln!(
            script,
            "{data}\nmeta meregress {command} {close}\n{keep} {tag}"
        )
        .unwrap();
    }
    script
}

fn names(models: &[Model], prefix: &str) -> Vec<String> {
    let name = |(tag, _, _): &Model| format!("{prefix}_{tag}");
    models.iter().map(name).collect()
}

fn require(case: DiffCase, models: &[Model], strings: bool, matrices: &[&str]) -> DiffCase {
    let scalars = names(if strings { models } else { &[] }, "s");
    case.require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)))
        .require_matrices(matrices.iter().flat_map(|m| names(models, m)))
}

#[test]
fn wave2c_m21_meta_meregress_estimates_parity() {
    let _guard = engine_lock();
    let script = models_script(MODELS, "keepm", CLOSE);
    let case = DiffCase::new("wave2c_m21_meta_meregress_estimates", script.as_str());
    run(&require(case, MODELS, true, &["n", "f"]).tolerances(1e-9, 1e-9));
    let case = DiffCase::new("wave2c_m21_meta_meregress_coefficients", script.as_str());
    run(&require(case, MODELS, false, &["b"]).tolerances(1e-7, 1e-6));
    // Stata differentiates the likelihood numerically.
    let case = DiffCase::new("wave2c_m21_meta_meregress_variances", script);
    run(&require(case, MODELS, false, &["v", "t"]).tolerances(1e-6, 1e-4));
}

#[test]
fn wave2c_m21_meta_meregress_boundary_parity() {
    let _guard = engine_lock();
    let script = models_script(BOUNDARY, "keepb", "");
    let case = DiffCase::new("wave2c_m21_meta_meregress_boundary", script);
    let parts = ["n", "f", "b", "v", "t"];
    run(&require(case, BOUNDARY, true, &parts).tolerances(1e-6, 1e-5));
}

// =============================================================================================
// After estimation
// =============================================================================================

/// `keepv tag varlist`: storage type, format, and label as `s_<tag>`; some values as `m_<tag>`.
const AFTER: &str = r#"
program define keepv
    gettoken tag names : 0
    local text
    matrix m_`tag' = J(1, 5, .)
    foreach v of local names {
        capture confirm variable `v'
        if _rc {
            local text `"`text' `v' none;"'
            continue
        }
        local text `"`text' `v' `: type `v'' `: format `v'' `: variable label `v'';"'
        matrix m_`tag' = m_`tag' \ (`v'[1], `v'[2], `v'[7], `v'[51], `v'[480])
    }
    scalar s_`tag' = `"`text'"'
end
replace x = . in 2
generate double noise = es
quietly meta meregress es c.x##i.g if _n > 5 || region: || district: x, essevariable(se)
predict p1
predict double p2, xb
predict double p3 if x > 0, stdp
capture predict double p4 p5
scalar rc_two = _rc
capture predict
scalar rc_none = _rc
capture predict double p1
scalar rc_exists = _rc
capture predict double p6, xb stdp
scalar rc_both = _rc
capture predict double p6, bogus
scalar rc_bogus = _rc
capture predict double p6, XB
scalar rc_case = _rc
capture predict double p6, nooffset
scalar rc_offset = _rc
capture predict double p6, equation(es)
scalar rc_equation = _rc
keepv pred p1 p2 p3 p6
testparm i.g#c.x
matrix w_test = (r(chi2), r(df), r(p))
test x = 0.2
matrix w_test = w_test, (r(chi2), r(df), r(p))
lincom x + 2.g#c.x
matrix w_lincom = (r(estimate), r(se), r(z), r(p), r(lb), r(ub))
nlcom exp(_b[x])
matrix w_nlcom = r(b), r(V)
quietly estat vce
matrix w_vce = r(V)
matrix w_vce = w_vce[1..8, 1..8]
estimates store full
quietly meta meregress es x if _n > 5 || region: || district: x, essevariable(se) mle
estimates store small
quietly meta meregress es c.x##i.g if _n > 5 || region: || district: x, essevariable(se) mle
quietly estat ic
matrix w_ic = r(S)
estimates store large
lrtest small large
matrix w_lr = (r(chi2), r(df), r(p))
quietly estimates restore full
scalar s_restored = "`e(cmd)' `e(method)'"
matrix w_se = (_b[x], _se[x], _b[es:_cons], exp(_b[/lns1_1_1]))
set level 90
meta meregress
matrix w_replay = r(table)
scalar w_level = r(level)
meta meregress, level(80) variance
matrix w_variance = r(table)
set level 95
drop x
capture predict double p7
scalar rc_dropped = _rc

* The standard errors that esvarvariable() makes.
clear programs
"#;

const STANDARD_ERRORS: &str = r#"
program define keepv
    args tag
    scalar s_`tag' = "none"
    capture confirm variable _meta_mereg_se
    if _rc exit
    scalar s_`tag' = "`: type _meta_mereg_se' `: format _meta_mereg_se' `: variable label _meta_mereg_se'"
    matrix m_`tag' = (_meta_mereg_se[1], _meta_mereg_se[3], _meta_mereg_se[480])
end
capture meta meregress es w || nope:, esvarvariable(vr)
keepv failed
replace vr = . in 3
quietly meta meregress es w in 1/400 || district:, esvarvariable(vr)
keepv made
replace vr = 2 * vr
quietly meta meregress es w || district:, essevariable(se)
keepv kept
quietly meta meregress es w || district:, esvarvariable(vr)
keepv again
"#;

#[test]
fn wave2c_m21_meta_meregress_postestimation_parity() {
    let _guard = engine_lock();
    let codes = [
        "rc_two",
        "rc_none",
        "rc_exists",
        "rc_both",
        "rc_bogus",
        "rc_case",
        "rc_offset",
        "rc_equation",
        "rc_dropped",
        "s_pred",
        "s_restored",
        "w_level",
        "s_failed",
        "s_made",
        "s_kept",
        "s_again",
    ];
    let matrices = [
        "m_pred",
        "w_test",
        "w_lincom",
        "w_nlcom",
        "w_vce",
        "w_ic",
        "w_lr",
        "w_se",
        "w_replay",
        "w_variance",
        "m_made",
        "m_kept",
        "m_again",
    ];
    let script = format!("{NESTED}{AFTER}{STANDARD_ERRORS}");
    let case = DiffCase::new("wave2c_m21_meta_meregress_postestimation", script)
        .require_scalars(codes.map(scalar_key::scalar))
        .require_matrices(matrices)
        .tolerances(1e-6, 1e-5);
    run(&case);
}

/// The parts of the output that the display options leave out.
#[test]
fn wave2c_m21_meta_meregress_display_options() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(NESTED).expect("the data");
    session
        .run_script("quietly meta meregress es x || region: || district: x, essevariable(se)")
        .expect("the model");
    let mut shown = |options: &str| {
        session.clear_output();
        session
            .run_script(&format!("meta meregress{options}"))
            .expect(options);
        let text = session.output().to_string();
        let parts = [
            "Multilevel REML meta-regression",
            "Group variable: region",
            "_cons |",
            "sd(x) |",
            "var(x) |",
            "lns1_1_1",
            "Test of homogeneity",
        ];
        parts.map(|part| text.contains(part))
    };
    let yes = true;
    let all = [yes, yes, yes, yes, false, false, yes];
    assert_eq!(shown(""), all);
    assert_eq!(
        shown(", noheader"),
        [false, false, yes, yes, false, false, yes]
    );
    assert_eq!(
        shown(", nogroup"),
        [yes, false, yes, yes, false, false, yes]
    );
    assert_eq!(
        shown(", nofetable"),
        [yes, yes, false, yes, false, false, yes]
    );
    assert_eq!(
        shown(", noretable"),
        [yes, yes, yes, false, false, false, yes]
    );
    assert_eq!(
        shown(", nohomtest"),
        [yes, yes, yes, yes, false, false, false]
    );
    assert_eq!(shown(", variance"), [yes, yes, yes, false, yes, false, yes]);
    assert_eq!(
        shown(", estmetric"),
        [yes, yes, yes, false, false, yes, yes]
    );
}
