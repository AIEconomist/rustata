//! Clean-room synthetic parity tests for `jackknife` and for what `vce(bootstrap)` draws from.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const HEAD: &str = r#"
clear all
set seed 27
set obs 60
generate int id = ceil(_n / 4)
generate byte tt = mod(_n - 1, 4) + 1
generate byte g = 1 + mod(id, 3)
generate double x = rnormal()
generate double z = rnormal()
generate double y = 1 + .6 * x - .3 * z + rnormal()
generate double m = cond(_n == 4, ., 1e6 * x)
generate byte b = .9 * x + .2 * z + rnormal() > 0
generate int cnt = floor(-ln(runiform()) * exp(.5 + .4 * x))
generate double dur = -ln(runiform()) * exp(-.4 * x) + .01
generate byte died = runiform() < .7
generate byte rare = _n == 7
generate byte late = id > 10
generate int first = id
xtset id tt
stset dur, failure(died)
program fit, eclass
    syntax varlist [if] [in] [, by(string)]
    tempvar w
    generate `w' = _n^2
    quietly regress `varlist' `by'`w' `if' `in'
    quietly summarize `varlist' `if' `in'
end
program sorted, rclass
    syntax [if] [in]
    gsort -z
    quietly summarize y `if' `in'
    return scalar m = r(mean)
    return scalar N = r(N)
end
program record
    args row
    matrix F[`row', 1] = _rc
    capture matrix F[`row', 14] = (r(table)[1, 1], r(table)[5, 1], r(table)[9, 1])
    capture correlate row id if e(sample), covariance
    matrix F[`row', 17] = r(cov_12)
    quietly count if row != _n
    matrix F[`row', 18] = r(N)
    sort row
    if F[`row', 1] | "`e(cmd)'" == "" exit
    matrix F[`row', 2] = (e(N), e(N_reps), e(N_misreps), e(N_clust), e(df_r), e(df_m), e(rank), e(F))
    mata: k = 1::cols(st_matrix("e(b)"))
    mata: st_matrix("all", (st_matrix("e(b)") * k, k' * st_matrix("e(V)") * k, sum(st_matrix("e(b_jk)"))))
    matrix F[`row', 10] = all
    local ran = cond("`e(prefix)'" == "jackknife", `"`e(command)'"', "")
    local text `"`: colfullnames e(b)'|`e(cmdline)'|`e(cmd)'|`e(cmdname)'|`ran'|`e(vcetype)'|`e(title)'|`e(exp1)'|`e(nfunction)'"'
    if "`e(wtype)'" != "" local text `"`text'|`e(wtype)'|`e(wexp)'|`e(missing)'|`=e(singleton)'"'
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix F[`row', 13] = digest
end
"#;

/// Every command is one row of `F`: its return code, the numbers a user reads, and a checksum of
/// the names. `setup` commands stand in front of a `;`.
fn check(name: &str, commands: &[&str]) {
    let mut body = format!(
        "{HEAD}generate int row = _n\nmatrix F = J({}, 18, .)\n",
        commands.len()
    );
    for (row, command) in (1..).zip(commands) {
        let (setup, command) = command.rsplit_once("; ").unwrap_or(("", command));
        let setup = setup.replace("; ", "\n");
        body += &format!("ereturn clear\n{setup}\ncapture {command}\nrecord {row}\n");
    }
    let case = DiffCase::new(name, body)
        .require_matrices(["F"])
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}

/// As [`check`], with a second row in `G` for what `saving()` and `keep` leave: the size of the
/// file, sums over its numbers and a checksum of its names, labels and characteristics.
fn check_files(name: &str, commands: &[&str]) {
    let mut body = format!(
        r#"{HEAD}{}generate int row = _n
save base
matrix F = J({n}, 18, .)
matrix G = J({n}, 6, .)
"#,
        r#"generate n = _n
program weigh, rclass
    syntax [anything] [if] [in] [fw pw aw] [, title(string) by(string)]
    if "`weight'" == "pweight" local weight aweight
    quietly summarize x [`weight'`exp'] `if' `in'
    return scalar mean = r(mean) `by'
    return scalar N = r(N)
end
program gone, rclass
    syntax [if] [in]
    quietly count `if' `in'
    local all = r(N) == 60
    if `all' quietly drop if n < 4
    summarize x `if' `in', meanonly
    return scalar first = r(mean)
    return scalar N = r(N)
    return scalar never = cond(`all', 2, .)
    quietly count if n == 7 `=cond("`if'" == "", "", "& " + substr("`if'", 3, .))'
    return scalar late = cond(r(N), 2, .)
end
program wide, eclass
    syntax [if] [in]
    marksample touse
    quietly replace `touse' = 1 if n < 4
    regress y x if `touse'
end
program tell
    args row column first
    local text "`: data label'"
    foreach name in command cmdname names nfunction cluster N_cluster N version {
        local text "`text'|`: char _dta[jk_`name']'"
    }
    foreach name in wtype wexp multiplier {
        local text "`text'`: char _dta[jk_`name']'"
    }
    scalar total = 0
    foreach name of varlist `first'-_last {
        local text "`text'|`name'|`: type `name''|`: format `name''|`: variable label `name''"
        foreach about in expression coleq colname is_eexp {
            local text "`text'|`: char `name'[`about']'"
        }
        generate double part = `name' * _n
        summarize part, meanonly
        scalar total = total + r(sum) + r(N)
        local seen: char `name'[observed]
        if "`seen'" != "" scalar total = total + `seen'
        drop part
    }
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix G[`row', `column'] = (_N, total, digest)
end
"#,
        n = commands.len()
    );
    for (row, command) in (1..).zip(commands) {
        let (setup, command) = command.rsplit_once("; ").unwrap_or(("", command));
        let setup = setup.replace("; ", "\n");
        body += &format!(
            r#"use base, clear
ereturn clear
{setup}
capture {command}
record {row}
quietly ds row, not
generate _last = 1
capture noisily tell {row} 1 row
capture use rep.x, clear
if _rc capture use rep, clear
if !_rc {{
    generate _last = 1
    unab all: _all
    tell {row} 4 `:word 1 of `all''
}}
capture erase rep.dta
capture erase rep.x
"#
        );
    }
    body += "capture display\n";
    let case = DiffCase::new(name, body)
        .require_matrices(["F", "G"])
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e:?}"));
}

#[test]
fn jackknife_prefix_parity() {
    check(
        "jackknife_prefix",
        &[
            "jackknife: regress y x z i.g if x < 2, vce(robust) level(90)",
            "jackknife _b[x] t=(_b[x] / _se[x]), mse: reg y x z",
            "jackknife _b r2=e(r2), cluster(id): regress y x",
            "jackknife, or: logit b x z, vce(cluster id)",
            "jackknife r(mean) sd=r(sd): summarize m in 1/40, detail",
            "jackknife (one: r(rho)) (two: r(N)), n(r(N) / 2): correlate x m",
            "jackknife, eform: poisson cnt x",
            "jackknife: stcox x z",
            "jackknife: regress y x i.rare",
            "jackknife: regress y L.x",
            "jknife, cluster(id): xtreg y x, fe",
            "jackknife e(r2) r(mean), title(Both): fit y x",
            "jackknife _b[x]: fit y x",
            "jackknife: fit y x",
            "jackknife: anova y g",
            "quietly regress y z x; jackknife _b[x]: regress y x if x < _b[x]",
            "quietly summarize z; jackknife r(mean) if z < r(mean): summarize x in 3/l",
            "jackknife a=r(mean) a=r(sd): summarize x",
            "jackknife (m: r(mean)) (m: r(sd)): summarize x",
            "jackknife (m: _b): regress y x",
            "jackknife: summarize x",
            "jackknife r(nosuch): summarize x",
            "jackknife, cluster(late): regress y x",
            "jackknife, irr: logit b x",
            "jackknife, cluster(id): regress y x, vce(cluster g)",
            "jackknife r(mean): summarize x [aw = dur]",
            "jackknife r(mean)*2: summarize x",
            "jackknife r(m) if x > 0, cluster(id): sorted",
            "sort x; jackknife r(m): sorted in 5/50",
            "jackknife r(m), cluster(row nosuch): sorted",
            "jackknife, eform() cluster(g): logit b x",
            "jackknife, cluster(id) cluster(g): regress y x",
            "jackknife, dots(-1): regress y x",
            "jackknife (1: r(mean)): summarize x",
            "jackknife: proportion b g, level(90)",
            "generate double __0q = y; jackknife: tobit __0q x, ll(-99)",
            "quietly jackknife: streg x, dist(weibull); jackknife e(N) if g == 2: streg, dist(weibull)",
            "quietly jackknife r(N_sub): stdes; jackknife r(N_sub) if g == 2: stdes",
            "jackknife: gmm (y - {a} - {b} * x), instruments(x) derivative(/a = -1) derivative(/b = -1 * x)",
            "quietly jackknife r(p50): stsum; drop in 1/9; jackknife r(p50): stsum",
            "quietly regress y x z; capture jackknife _b _b: regress y x; regress",
            "jackknife: fit y x, by(c.x#c.)",
            "jackknife, eform() eform(): logit b x",
            "jackknife, table notable: logit b x",
            "jackknife, dots(0) nodots l(90) cformat(%21x): logit b x",
            "jackknife, cformat(%9.2ec): logit b x",
            "bysort g (row): jackknife r(mean): summarize x",
            "jackknife",
            "jackknif r(mean): summarize x",
            "jackknife, hr: stcox x",
        ],
    );
}

#[test]
fn jackknife_saving_and_keep_parity() {
    let commands = [
        "jackknife, saving(rep): regress y x z i.g in 1/20",
        "jackknife, saving(rep, double) keep cluster(id): regress y x",
        "jackknife a=r(mean) r(N), double saving(rep, every(5) replace) keep: summarize m in 1/20",
        "jackknife _bs_1=r(m), saving(\"rep\") keep cluster(g): sorted in 5/50",
        "sort x; jackknife r(m), saving(rep) keep: sorted in 5/50",
        "jackknife _b[x] _se[x] (e(r2) / 2), sa(rep, replace) keep mse doub: regress y x",
        "jackknife _b _se, saving(rep) keep cluster(id): ologit tt x",
        "jackknife (a: _b[x]) (b: c=(e(r2))), saving(rep.x) keep: regress y L.x",
        "jackknife r(first) r(late), saving(rep) keep: gone",
        "jackknife r(first) r(never), saving(rep) keep: gone",
        "jackknife r(first), saving(rep) keep: gone if n > 9",
        "generate rep = 1; save rep; jackknife r(mean), saving(rep): summarize x",
        "generate rep = 1; save rep; jackknife r(mean), saving(rep, replace): summarize x",
        "generate _jk_1 = 1; jackknife r(mean), saving(rep) keep: summarize x",
        "jackknife, saving(rep) saving(rep): regress y x",
        "jackknife, saving(rep, Replace): regress y x",
        "jackknife, saving(rep, replace, double): regress y x",
        "jackknife, saving(, replace): regress y x",
        "jackknife, saving(\"\"): regress y x",
        "jackknife, saving(nowhere/rep): regress y x",
        "jackknife _b[x], saving(nowhere/rep, replace) keep: regress y x",
        "jackknife _b[x] if id > 3, saving(rep): wide",
        "jackknife, saving(): regress y x",
        "jackknife, saving: regress y x",
        "jackknife, title(SUR) saving(rep) keep double: sureg (long: y x) (str8: z x)",
        "jackknife _n=r(mean), saving(rep): summarize x",
        "jackknife r(mean), saving(rep): summarize x if x > 99",
        "jackknife (a: b_c=r(mean)) (a_b: c=r(sd) c2=r(N)), saving(rep) keep: summarize x",
        "jackknife (a: b_c=r(mean) b_c3=r(max)) (a_b: c=r(sd)), saving(rep) keep: summarize x",
        "save rep; jackknife (a: b_c=r(sd) b_c3=r(N)) (a_b: c=r(N)), saving(rep, replace): summarize x",
        "save rep; rename z _x; jackknife, saving(rep, replace) keep: regress y x _x",
        "rename (x z) (v23456789012345678901234567890 é2345678901234567890123456789); \
         jackknife, saving(rep) keep: regress y v* é*",
        "jackknife (an_equation_name: a_statistic_name=r(mean)), saving(rep) keep: summarize x",
        "jackknife (_cons: _se=r(mean) r(sd)), saving(rep, doub every(2147483647)) keep: summarize x",
        "quietly regress y x; jackknife (a: in=r(mean)): summarize x",
        "quietly regress y x; jackknife (_n: r(mean)), saving(rep) keep: summarize x",
        "jackknife, saving(rep, every(2147483648)): regress y x",
        "jackknife, saving(  ): regress y x",
        "mkdir rep.d; jackknife, saving(rep.d, replace) keep: regress y x",
        "jackknife, saving(rep.d): regress y x",
        "jackknife a=(2e38 + r(mean)), saving(rep) keep: summarize x",
        "jackknife a=(2e38 + r(mean)), saving(rep) keep double: summarize x",
    ];
    check_files("jackknife_saving_and_keep", &commands);
}

#[test]
fn jackknife_weights_and_reject_parity() {
    let commands = [
        "jackknife: regress y x z [pw = dur] if x < 2",
        "jackknife _b _se r2=e(r2) [fw = tt] in 1/20, mse saving(rep) keep: regress y x",
        "jackknife r(mean), saving(rep) keep: summarize m [w = tt] in 1/20",
        "jackknife r(mean) [pw = dur], cluster(id) saving(rep) keep double: weigh",
        "jackknife, cluster(id) keep: logit b x [fweight = first]",
        "jackknife, mse saving(rep): poisson cnt x [pw = dur], vce(cluster id) irr",
        "jackknife, reject(_b[x] > .8) cluster(id) saving(rep) keep: regress y x [pw = dur]",
        "jackknife r(mean) [pw = z], saving(rep) keep: weigh",
        "jackknife r(mean) [pw = cond(_n == 4, ., dur)] in 1/20, keep: weigh",
        "jackknife r(mean) [fw = cnt] in 1/20, saving(rep) keep: weigh",
        "jackknife r(mean) [pw = dur] in 1/2, reject(reldif(r(mean), x[1]) < 1e-9) saving(rep) keep: weigh",
        "jackknife r(mean) [pw = dur] in 1/2, reject(reldif(r(mean), x[1]) < 1e-9) mse: weigh",
        "jackknife, saving(rep) keep cluster(id): mean y [pw = dur], over(b)",
        "jackknife, saving(rep): mean y [fw = tt], over(late b)",
        "jackknife, cluster(id): regress y x [fw = tt]",
        "jackknife [pw = dur]: regress y x [pw = 1 * dur]",
        "jackknife, keep: regress y x [pw = dur[1] + dur[_n]] in 1/20",
        "jackknife: regress y x [pw = dur if x > 0]",
        "jackknife [pw = dur]: regress y x [pw = dur]",
        "jackknife r(mean), reject(1): summarize x [aw = dur]",
        "jackknife __jk_multiplier=r(mean) [pw = dur]: weigh",
        "jackknife r(mean), reject(r(mean) < -.18 | r(N) == 60 & id == 3) saving(rep) keep: \
         summarize x",
        "jackknife r(mean), reject(x > -100): summarize x",
        "jackknife r(mean), reject(r(N) == 59): summarize x",
        "jackknife r(mean), reject(nosuch): summarize x",
        "jackknife r(rho), reject(r(C)): correlate x y",
        "jackknife r(mean), idcluster(new) cluster(id): summarize x",
        "jackknife r(mean) [pw = dur], idc(new) cluster(tt id) keep: weigh if x > 0 in 3/40",
        "jackknife r(mean), idcluster(new): summarize x",
        "jackknife r(mean), force: summarize x",
        "jackknife r(mean), force noforce: summarize x",
        "jackknife r(C)[1,2]: correlate x y",
        "jackknife a=r(N) (b: r(C) [1,2]), saving(rep) keep: correlate x y",
        "jackknife (r(C)[1,2]) c=el(r(C), 1, 2), keep: correlate x y",
        "jackknife _b[x]/_se[x], keep: regress y x",
        "jackknife r(mean): weigh y x, title(\"a, b\")",
        "jackknife r(mean), cluster(tt id) idcluster(tt) keep: summarize x in 3/40",
    ];
    check_files("jackknife_weights_and_reject", &commands);
}

#[test]
fn vce_bootstrap_conditions_and_base_levels_parity() {
    let commands = [
        "fvset base frequent g; regress y x i.g, @",
        "bootstrap, reps(8) seed(3): regress y x ib(freq).g",
        "fvset base last g; xtreg y x i.g#c.x i.late, fe @",
        "fvset base 9 g; regress y i.g, @",
        "fvset base none g; regress y i.g, @",
        "fvset base FIRST g",
        "fvset base freque g",
        "fvset base default g; logit b x ib(freq).g, @",
        "regress y x if x < _pi & abs(z) < c(pi) & _n < c(N), @",
        "regress y x if x < c(maxbyte) & \"a[1]\" != \"_b\", @",
        "matrix m = (.5, 1); regress y x if z < m[1, 1] & x < invttail(9, .2), @",
        "matrix m = (.5, 1); regress y x if z < el(m, 1, 1), @",
        "matrix m = (.5, 1); bootstrap, reps(5) seed(1): regress y x if z < el(m, 1, 1)",
        "gsort -y; stcox x in 1/50, vce(bootstrap, reps(5) seed(1))",
        "bootstrap _se (_se: e(r2)), reps(5) seed(1): regress y x",
        "bootstrap a=r(mean) a=r(sd), reps(5): summarize x",
        "quietly summarize z; bootstrap r(mean) if z < r(mean), reps(5) seed(1): summarize x",
        "quietly regress y x; bootstrap, reps(5) seed(1): regress y z if e(sample)",
        "areg y x i.tt, absorb(first) @",
        "zip cnt x, inflate(ib(freq).g z) @",
        "xtreg y ib(freq).L.g x, fe @",
        "fvset base last g; xtreg y i.L.g x i.g, re @",
        "quietly eivreg y x z, reliab(x .9); set level 90; eivreg, level(95) level(80)",
        "quietly regress y x z; capture bootstrap, reps(5): nosuchcmd; regress",
    ];
    let commands = commands.map(|c| c.replace('@', "vce(bootstrap, reps(8) seed(3))"));
    let commands: Vec<&str> = commands.iter().map(String::as_str).collect();
    check("vce_bootstrap_conditions_and_base_levels", &commands);
}

/// Behind a weight, `if~x` is a condition and `if*`, `in~x` or a name are errors, whatever variables
/// they could stand for.
#[test]
fn prefix_conditions_behind_weights_parity() {
    let forms = [
        "jackknife _b: regress y x [pw=dur]@",
        "jackknife _b [pw=dur]@: regress y x",
        "bootstrap _b, reps(5) seed(1) force: regress y x [fw=tt]@",
        "bootstrap m=r(mean), reps(5) seed(1) force: summarize y [fw=tt]@",
    ];
    let conditions = "if~treated| if~treated in 5/50|if~(treated) & x > -1| if*| in~sample| if_treated\
        | if~treated x";
    let calls = forms.iter().flat_map(|form| {
        let conditions = conditions.split('|');
        conditions.map(move |condition| form.replace('@', condition))
    });
    let mut calls: Vec<String> = calls.collect();
    let new = "generate treated = g == 2; generate if_treated = z; generate in_sample = z";
    calls[0] = format!("{new}; {}", calls[0]);
    let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
    check("prefix_conditions_behind_weights", &calls);
}

/// `e(N)` follows the weight of the prefix, whatever kind of weight the program makes of it. A matrix
/// element in a weight is no other row, and a weight in quotes is none. `hide` leaves out `e(wexp)`,
/// which has a matrix element in other words here.
#[test]
fn bootstrap_own_weights_parity() {
    let turns = "program turns, eclass; syntax varlist [fw iw pw aw] [if] [in], how(string); \
        regress `varlist' [`how'`exp'] `if' `in'; end; matrix M = (2, 1 \\ 3, 1 \\ 4, 1); \
        generate str9 text = \"[fw=tt]\"; replace text = \"a\" if tt < 4; xtset, clear; \
        program hide, eclass; `0'; ereturn local wexp; end; \
        program tagged, eclass; gettoken tag 0 : 0; syntax varlist [aw fw] [if] [in]; \
        assert inlist(\"`tag'\", \"a[w=tt]\", \"b[fweight= tt]\"); \
        regress `varlist' [`weight'`exp'] `if' `in'; end; ";
    let prefix = "bootstrap _b, reps(5) seed(1) force";
    let calls = [
        ": turns y x [iw=tt], how(aw)",
        ": turns y x [iw=dur], how(pw)",
        ": turns y x [fw=tt], how(pw)",
        ": turns y x [pw=tt], how(iw)",
        ": turns y x [aw=tt], how(fw)",
        " strata(g): turns y x if z > -1 [iw=tt], how(pw)",
        " bca: turns y x [pw=tt], how(fw)",
        ": regress y x if text != \"[fw=tt]\" [fw=tt]",
        ": regress y x [fw=tt] if text != \"[fw=tt]\"",
        ": tagged \"a[w=tt]\" y x [w=tt]",
        " bca: tagged \"b[fweight= tt]\" y x [fw=tt]",
    ];
    let mut calls: Vec<String> = calls.iter().map(|call| format!("{prefix}{call}")).collect();
    let matrix_weights = [
        " cluster(id): regress y x [pw=tt * M[1,1]]",
        " cluster(id): regress y x [pw=M[g, 1] + dur]",
        " bca strata(g): regress y x [pw=M[g, M[1, 2]]]",
    ];
    calls.extend(matrix_weights.map(|call| format!("hide {prefix}{call}")));
    calls.push("jackknife _b: regress y x if text != \"[pw=dur]\" [pw=dur]".to_string());
    // `el()` gives every row its own weight, and without `force` no weight is allowed.
    for kind in ["iw", "fw"] {
        calls.push(format!("hide {prefix}: regress y x [{kind}=el(M, g, 1)]"));
    }
    calls.push("bootstrap _b, reps(5) seed(1): regress y x [pw=tt]".to_string());
    calls[0] = format!("{turns}{}", calls[0]);
    let calls: Vec<&str> = calls.iter().map(String::as_str).collect();
    check("bootstrap_own_weights", &calls);
}

/// `stepwise` hands its condition and its weight to the command, which must not have a condition of the
/// same kind or another weight. `[w=...]` is a frequency weight. `hide` leaves out `e(missing)`, which
/// `bootstrap` posts in Stata if `stepwise` has a weight.
#[test]
fn stepwise_conditions_and_weights_parity() {
    let calls = [
        "generate str3 text = cond(tt < 4, \"a:b\", \"c,d\"); \
            stepwise if text == \"a:b\", pr(.9): regress y x z",
        "stepwise if text != \"c,d\" in 5/l, pe(.9): regress y x z",
        "stepwise if x > -1, pr(.9): regress y x z in 3/50",
        "stepwise in 3/50, pr(.3): regress y (x z) i.g if z > -1, vce(robust)",
        "sw if x > -1 in 3/50, pr(.9): logit b x z, vce(cluster id)",
        "stepwise if x > -1, pr(.9): regress y x z if z > -1",
        "stepwise [fw=tt], pr(.9): regress y x z",
        "stepwise [w=tt] if x > -1, pr(.9): logit b x z [fw = tt]",
        "stepwise x [fw=tt], pr(.9): regress y x z",
        "stepwise if x > 90, pr(.9): regress y x z",
        "stepwise if z > -1, pr(.9): regress y x z [weight=tt * 2]",
        "stepwise, pr(.9): regress y x z [w=dur]",
        "stepwise if z > -1, pr(.9): regress y x z [iw=dur]",
        "program hide, eclass; `0'; ereturn local missing; end; \
            hide bootstrap _b, reps(5) seed(1) force: stepwise if x > -1, pr(.9): regress y x z [w=tt]",
        "hide bootstrap _b, reps(5) seed(1) force: stepwise if x > -1 [w=tt], pr(.9): regress y x z",
        "bootstrap _b, reps(5) seed(1) force bca: sw, pr(.9): regress y x z",
    ];
    check("stepwise_conditions_and_weights", &calls);
}

/// The return code, the next random number, `e(N)`, `e(N_reps)` and `e(accel)` with weights. In the
/// jackknife of `bca` the weights are read once and grow by n / (n - 1), and only the runs count
/// whose number of observations fits.
#[test]
fn bootstrap_bca_weights_parity() {
    let calls = [
        "_b: logit b x [iw=half], vce(cluster id)",
        "_b: logit b x [iw=1]",
        "_b: checks b x [iw=half]",
        "_b: survives x [iw=half]",
        "_b: logit b x if z > -1 [iw=_n]",
        "_b, nodrop: logit b x if z > -1 [iw=_n]",
        "_b, nodrop: regress y x if z > -1 [fw=1 + mod(_n, 3)]",
        "_b, double: regress y x [fw=90000 + 7000 * mod(_n, 3)]",
        "_b, strata(g): regress y x [pw=_n]",
        "_b, strata(b g) nodrop: regress y x if z > -1 [fw=_n]",
        "_b: logit b x [iw=x[_n - 1] + 9]",
        "l=exp(e(ll) / 100): logit b x [pw=half]",
        "l=exp(e(ll) / 100), cluster(un): poisson cnt x [iw=half]",
        "a=r(mean) s=r(sd) v=r(Var): summarize y [iw=half / 9]",
        "a=r(mean) s=r(sd): summarize m [iw=tt - 1]",
        "a=r(mean) s=r(sd), strata(gone) cluster(id): summarize hole [iw=tt]",
        "a=r(mean) s=r(sd), nodrop: summarize y if x > -1 [iw=tt]",
        "a=r(m): inside y",
        "m=r(m): inside y",
        "a=r(m): fixed y [pw=tt], n(100000)",
        "a=r(m): fixed y [pw=tt], n(99999)",
        "a=r(m): fixed y, n(100001)",
        "a=r(m): cuts y [fw=tt]",
        "_b: stepwise, pr(.9): regress y x z [fw=tt]",
        "_b if z > -1: stepwise, pr(.9): regress y x z",
        "_b if z > -1, nodrop: stepwise, pr(.9): regress y x z",
        "_b: version 18, missing: regress y x [fw=tt]",
        "_b: version 18, missing: regress y x [aw=tt]",
        "_b, cluster(id): version 18, missing: regress y x [fw=tt]",
        "_b, cluster(id): quietly version 18, missing: logit b x [iw=half]",
        "_b: regress y x if runiform() > 1",
        "a=r(m): plain y",
        "a=r(m): deaf y",
        "a=r(m), cluster(id): deaf y count",
        "a=r(m), strata(g): above y",
        "a=r(m), nodrop: above y if x > -1",
    ];
    let mut body = format!(
        r#"{HEAD}
xtset, clear
stset, clear
generate byte un = 1 + (_n > 1) + (_n > 3) + (_n > 9) + (_n > 20) + (_n > 40) + (_n > 57)
generate double half = .5 + .7 * mod(_n, 4)
generate byte gone = cond(id < 3, ., g)
generate double hole = cond(inlist(id, 4, 5), ., y)
program checks, eclass
    syntax varlist [if] [in] [iw]
    gettoken equal weights : exp
    confirm numeric variable `weights'
    logit `varlist' `if' `in' [iw=`weights']
end
program survives, eclass
    syntax varlist [if] [in] [iw]
    stset dur [iw`exp'], failure(died)
    streg `varlist' `if' `in', distribution(weibull)
end
program cuts, rclass
    syntax varname [if] [in] [fw]
    summarize `varlist' `if' `in' [`weight'`exp']
    return scalar m = r(mean)
    return scalar N = r(sum_w) + cond(r(sum_w) == 150, 0, .4)
end
program inside, rclass
    syntax varname [if] [in]
    summarize `varlist' `if' `in' [iw=half]
    return scalar m = r(mean)
    return scalar N = r(N)
end
program fixed, rclass
    syntax varname [if] [in] [pw], n(real)
    summarize `varlist' `if' `in'
    return scalar m = r(mean)
    return scalar N = `n'
end
program plain, rclass
    syntax varname
    summarize `varlist'
    return scalar m = r(mean)
end
program deaf, rclass
    summarize `1'
    return scalar m = r(mean)
    if "`2'" == "count" return scalar N = r(N)
end
program above, rclass
    syntax varname [if] [in]
    tempvar step
    generate double `step' = `varlist' - `varlist'[_n - 1]
    summarize `step' `if' `in'
    return scalar m = r(mean) * _N
end
program note
    args row
    matrix A[`row', 1] = _rc
    matrix A[`row', 2] = runiform()
    if A[`row', 1] exit
    matrix A[`row', 3] = (e(N), e(N_reps))
    matrix b = e(b)
    matrix a = e(accel)
    matrix A[`row', 5] = b[1, 1]
    forvalues j = 1/`=min(3, colsof(a))' {{
        matrix A[`row', 5 + `j'] = a[1, `j']
    }}
end
matrix A = J({}, 8, .)
"#,
        calls.len()
    );
    for (row, call) in (1..).zip(calls) {
        let (list, command) = call.split_once(": ").expect("a list and a command");
        let (list, options) = list.split_once(", ").unwrap_or((list, ""));
        body += &format!(
            "set seed 11\ncapture bootstrap {list}, reps(4) seed(2) force bca {options}: {command}\nnote {row}\n"
        );
    }
    let case = DiffCase::new("bootstrap_bca_weights", body)
        .require_matrices(["A"])
        .tolerances(1e-7, 3e-5);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("bootstrap_bca_weights failed: {e:?}"));
}

/// Panels that the prefix numbers anew keep the order of `xtset`, so weights may read other rows.
/// The numbers are those of Stata.
#[test]
fn bootstrap_weights_of_other_rows() {
    let script = r#"
generate id2 = id
local L "L.dur 45 1.2fe2c07dcf19aX-007"
local F "F.dur 45 1.0c8651b76d1a6X-005"
local above "dur[_n-1] 59 1.ad16d23119b34X-006"
local row "_n 60 1.31e41508c4d33X-006"
foreach name in L F above row {
    gettoken w numbers : `name'
    gettoken n v : numbers
    foreach o in "" nodrop {
        xtset id2 tt
        quietly bootstrap _b, reps(5) seed(1) force cluster(id) idcluster(id2) `o': regress y x [pw = `w']
        assert e(N) == cond("`o'" == "", `n', 60) & reldif(el(e(V), 1, 1), `v') < 1e-9
    }
    xtset id2 tt
    capture bootstrap _b, reps(5) force bca cluster(id) idcluster(id2): regress y x [pw = `w']
    assert _rc == cond(strpos("`w'", "."), 5, 199)
}
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the results of Stata");
}

/// Weights with which Stata's jackknife of `bca` counts other runs, or that depend on the unknown
/// order of the drawn rows: an error, never other numbers.
#[test]
fn bootstrap_bca_refusals() {
    let script = r#"
foreach w in "iw = tt" "fw = tt" {
    stset dur [`w'], failure(died)
    capture bootstrap _b, reps(5) force bca: stcox x
    assert _rc == 199
}
capture bootstrap _b, reps(5) force bca: streg x, distribution(weibull)
assert _rc == 199
gsort -y
matrix M = J(60, 1, 2)
foreach w in "pw = _n" "pw = x[_n - 1] + 9" "iw = 1 + sum(1)" "pw = 1 + (g == g[1])" "pw = 1 + runiform()" "pw = 9 + x[M[1, 1]]" "pw = M[_n, 1]" "pw = M[g[1], 1]" "pw = M[g, 1] + e(sample)" "pw = M[g, 1] + c(k)" "pw = M[g, 1] + _rc" {
    regress y x
    capture bootstrap _b, reps(5) force cluster(id): regress y x [`w']
    assert _rc == 199
}
generate byte gone = cond(id < 3, ., g)
capture bootstrap _b, reps(5) force bca strata(gone): regress y x [pw = _n]
assert _rc == 199
program mean_one, eclass
    syntax varlist [iw] [if] [in]
    tempvar w
    generate double `w' `exp' `if' `in'
    summarize `w'
    replace `w' = `w' / r(mean)
    regress `varlist' [iw = `w']
end
program floors, rclass
    syntax varname [iw] [if] [in]
    summarize `varlist' `if' `in' [`weight'`exp']
    return scalar m = r(mean)
    return scalar N = floor(r(sum_w))
end
program ratio, eclass
    syntax [iw] [if] [in]
    ivregress liml y (x = z) `if' `in' [`weight'`exp']
    nlcom (ratio: _b[x] / _b[_cons]), post
end
logit b x
foreach c in "total y [iw = tt]" "proportion b [iw = tt]" "regress y x [iw = tt]" "mean_one y x [iw = tt]" "floors y [iw = tt]" "ratio [iw = tt]" "tabulate g [iw = tt]" "ivregress liml y (x = z) [iw = tt]" "gmm (y - {a} - {b} * x) [iw = dur / 9], instruments(x)" "summarize y [fw = cond(_n == 4, ., 1)]" "stepwise, pr(.9): regress y x z [iw = tt]" {
    local word = word("`c'", 1)
    local list = cond(inlist("`word'", "summarize", "tabulate"), "r(N)", cond("`word'" == "floors", "r(m)", "_b"))
    capture bootstrap `list', reps(5) force bca: `c'
    assert _rc == 199
}
capture bootstrap _b, reps(5) or: stepwise, pr(.9): logit b x z
assert _rc
capture bootstrap _b if z > -1, reps(5) nodrop: stepwise, pr(.9): logit b x z, nolog
assert _rc == 198
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the refusals");
}

/// With `bca`, Stata stops if `r(N)` is no whole number, and for estimates without `e(sample)`.
#[test]
fn bootstrap_bca_errors_of_programs() {
    let script = r#"
program adds, rclass
    syntax varname [pw] [if] [in]
    tempvar w
    generate double `w' `exp'
    summarize `w' `if' `in'
    return scalar N = r(sum)
    summarize `varlist' `if' `in'
    return scalar m = r(mean)
end
program posts, eclass
    syntax varname [pw] [if] [in]
    summarize `varlist' `if' `in'
    tempname b
    matrix `b' = r(mean)
    matrix colnames `b' = m
    local n = r(N)
    ereturn post `b'
    ereturn scalar N = `n'
end
capture bootstrap r(m), reps(5) force bca: adds y [pw = .51 + .7 * mod(_n, 4)]
assert _rc == 322
foreach w in "" "[pw = tt]" {
    capture bootstrap _b, reps(5) force bca: posts y `w'
    assert _rc == 459
}
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the errors");
}

/// A refusal comes before `saving()` writes to its file and before `keep` adds to the data.
#[test]
fn jackknife_refusals_write_nothing() {
    let script = r#"
program shows, eclass
    syntax [if] [in]
    regress y x `if' `in'
    ereturn local cmd shows
end
program later, rclass
    syntax [if] [in], do(string)
    summarize y `if' `in'
    local n = r(N)
    return add
    if `n' < 60 capture `do'
end
unab all : _all
tempfile old
save `old'
foreach c in ", @: shows" " (a: _b[x]) (b: _b[z]), eform @: regress y x z" " r(mean), @: later, do(set obs 61)" " made=r(mean), @: later, do(generate made = 1)" ", saving(.rep) keep: regress y x" `", saving("rep ") keep: regress y x"' {
    use `old', clear
    local c = subinstr(`"`c'"', "@", `"saving("`old'", replace) keep"', 1)
    capture jackknife`c'
    assert _rc == cond(strpos(`"`c'"', "made"), 110, 199) & "`e(cmd)'" == ""
    unab now : _all
    assert subinstr("`now'", " made", "", 1) == "`all'"
    describe using `old', varlist
    assert r(varlist) == "`all'"
}
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the refusals");
}

/// `double` keeps the digits of large numbers. The numbers are those of Stata.
#[test]
fn jackknife_double_of_large_numbers() {
    let script = r#"
set obs 30
generate double x = sqrt(_n)
jackknife a=(1e12 + r(mean)), keep double: summarize x
assert a[1] == 1.d1a94a2001ffdX+027 & a[4] == 1.d1a94a2003fefX+027 & a[7] == 1.d1a94a20054aaX+027
assert abs(el(e(V), 1, 1) / .0531572674711545 - 1) < 1e-6
assert reldif(el(e(b_jk), 1, 1), 1.d1a94a2007760X+027) < 1e-13
jackknife b=(1e307 + r(mean)) in 1/7, keep double: summarize x
assert b == cond(_n < 8, 1.c7b1f3cac7433X+3fb, .) & el(e(V), 1, 1) == 0
assert reldif(el(e(b_jk), 1, 1), 1e307) < 1e-14
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(script).expect("the numbers of Stata");
}

/// Which results of the first run an error leaves. All of it holds in Stata too.
#[test]
fn jackknife_errors_leave_the_first_results() {
    let script = r#"
generate byte part = cond(id == 3, ., id)
capture jackknife, cluster(late): regress y x
assert _rc == 459 & r(N) == 2 & e(N) == 60
capture jackknife r(mean), cluster(part): summarize x
assert _rc == 459 & r(N) == 60 & r(max) < .
capture jackknife r(mean) in 1: summarize x
assert _rc == 459 & r(N) == 1 & r(mean) == x[1]
capture jackknife, cluster(id): regress y x [fw = tt]
assert _rc == 198 & r(N) == 15 & e(N) == 150
capture jackknife r(C)[1,2]: correlate x y
assert _rc == 109 & r(N) == 60 & r(rho) < .
capture jackknife r(mean), reject(1): summarize x [aw = tt]
assert _rc == 9 & r(N) == 60 & r(sum_w) == 150
capture jackknife: regress y x [aw = tt]
assert _rc == 101 & e(N) == 60
capture jackknife, reject(nosuch): regress y x
assert _rc == 198 & e(N) == 60
program stops
    syntax [if]
    quietly count `if'
    error 2000
end
program returns, rclass
    syntax [if]
    quietly count `if'
    error 459
end
quietly regress y x
capture jackknife r(N): stops
assert _rc == 2000 & r(N) == 60 & e(N) == .
capture jackknife r(N): returns
assert _rc == 459 & r(N) == .
capture jackknife r(mean) [aw = tt]: summarize x if x > 99, detail
assert _rc == 322 & r(N) == 0
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the results of Stata");
}

/// Statistics with an equation, weights and names that are there before. All of it holds in Stata
/// too.
#[test]
fn jackknife_lists_weights_and_names() {
    let script = r#"
quietly jackknife a=(e(ll)) b=([2]_b[x]): mlogit g x, baseoutcome(1)
matrix v = e(V)
foreach list in "e(ll) [2]_b[x]" "e(ll)[2]_b[x]" "a=e(ll) [2]_b[x]" "(e(ll)) [2]x" "(a: e(ll)[2]_b[x])" {
    quietly jackknife `list': mlogit g x, baseoutcome(1)
    assert mreldif(v, e(V)) < 1e-12 & colsof(e(b)) == 2
}
quietly jackknife r(mean)[1] [_N]: summarize x
assert el(e(b), 1, 2) == 1 & el(e(b), 1, 3) == 60 & el(e(V), 3, 3) == 0
quietly jackknife a=strpos(")[x", ")[") (g: r(mean) strpos("a)[", ")[")): summarize x
assert el(e(b), 1, 2) == 2 & el(e(b), 1, 3) == 1 & colsof(e(b)) == 3
quietly jackknife a=(_b[/var(e.y)] / 2): tobit y x, ll(-1)
matrix v = e(V)
quietly jackknife _b[/var(e.y)]/2: tobit y x, ll(-1)
assert mreldif(v, e(V)) < 1e-12
generate in_x = z
foreach c in "r(mean) [_N - 7]: summarize x" "_b[x]/(_se[x]): regress y x" "[pw = dur] _b[x]: regress y x" "_b[x]: regress y [pw = dur] x" "_b[x]: regress y x [pw = dur] in_x" {
    capture jackknife `c'
    assert _rc == 198
}

program weigh, rclass
    syntax [if] [in] [pw] [, by(real 1)]
    if "`weight'" != "" local weight aweight
    quietly summarize x [`weight'`exp'] `if' `in'
    return scalar mean = r(mean) * `by'
    return scalar N = r(N)
end
quietly jackknife a=(2 * r(mean)): weigh
quietly jackknife a=(2 * r(mean)): weigh [pw = dur]
scalar twice = el(e(V), 1, 1)
quietly jackknife r(mean): weigh [pw = dur], by(2)
assert reldif(twice, el(e(V), 1, 1)) < 1e-6 & "`e(wtype)'" == "pweight"

generate n = _n
generate str4 name = "c" + string(id)
label variable id "old"
egen number = group(name) if n > 4
quietly jackknife r(mean), cluster(name) idcluster(name) keep: summarize x if n > 4
assert name == number & "`:type name'" == "float"
drop _jk_1
quietly jackknife r(mean), cluster(id) idcluster(x) keep double: summarize x
assert x == id & "`:type x'" == "double" & "`:type _jk_1'" == "double"
drop _jk_1
set type double
quietly jackknife r(mean), cluster(id) idcluster(id) keep: summarize z
assert "`:type id' `:type _jk_1'`:variable label id'" == "double float"
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the results of Stata");
}

/// A `*` in an option of a program could find the temporary variables of the prefix, whatever the
/// program does with the text.
#[test]
fn jackknife_wildcards_in_options_of_programs() {
    let script = r#"
program inner, eclass
    syntax varlist [if] [in] [, controls(varlist)]
    regress `varlist' `controls' `if' `in'
end
program forwards, eclass
    * controls(string) goes to inner
    syntax varlist [if] [in] [, *]
    inner `varlist' `if' `in', `options'
end
program posts, eclass
    syntax varlist [if] [in] [, controls(string)]
    ereturn clear
    ereturn local controls "`controls'"
    inner `varlist' `if' `in', controls(`e(controls)')
end
program reads, eclass
    syntax varlist [if] [in] [, controls(string)]
    display "`controls'"
    syntax varlist [if] [in] [, *]
    inner `varlist' `if' `in', `options'
end
program shows, eclass
    syntax varlist [if] [in] [, controls(string)]
    display "`controls'"
    regress `varlist' z `if' `in'
end
quietly jackknife _b[x]: regress y x z
matrix v = e(V)
foreach name in forwards posts reads shows {
    foreach list in "z _*" "x * z" "*" {
        capture jackknife _b[x]: `name' y x, controls(`list')
        assert _rc == 199
    }
    quietly jackknife _b[x]: `name' y x, controls(z)
    assert mreldif(v, e(V)) == 0
}
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the refusals and the results");
}

/// Forms that Stata has and Rustata does not compute: an error, never other numbers.
#[test]
fn jackknife_refusals() {
    let script = r#"
program own, rclass
    syntax varlist [if] [in] [, more(varlist) *]
    return scalar k = c(k)
end
foreach c in "" ": logistic" ", eform: stcox x" " _b _se, eform: regress y x" ", eform: newey y x, lag(1) force" " r(mean): summarize x _all" " r(mean): ameans" " r(Var): ci var" " r(N_unique): insp" " r(rho): correlate" ": mean y *" " r(k): own * x" " r(k): own x, more(_all)" " r(k): own x, more(x * z)" " r(k): own x, other(x _*)" " r(mean) [iw = g]: summarize x" " r(mean) [fw = cond(_n == 4, ., 1)]: summarize x" " [pw = runiform()]: regress y x" ", force: regress y x [aw = tt]" ": mean x [fw = tt - 1]" ", reject(_se[x] > 9): mean x" ", reject(e( V )[1, 1] > 9): mean x" ", reject(e(sd)[1, 1] > 9): mean x" ", reject(r(level) > 99): regress y x" {
    quietly jackknife: logistic b x
    capture jackknife`c'
    assert _rc == 199
}
foreach c in "gmm (y - {a} - {b} * x), inst(*)" "gmm (y - {b} * x), deriv(/b = -1 * x)instruments(x _*)" "zip g x, inflate(*)" "stcox x, tvc(z _*)" "streg x, distribution(weibull) ancillary(_all)" "heckman y x, select(b = z *)" "mean x, over(*)" "nbreg g x, e(_*)" {
    foreach list in "" " _b" {
        capture jackknife`list': `c'
        assert _rc == 199
    }
}
quietly jackknife r(area): roctab b x
matrix v = e(V)
quietly jackknife r(area): roctab b x, graph xtitle("A * B") note(* p < 0.05)
assert mreldif(v, e(V)) == 0
foreach c in "stcox x" "streg x, dist(weibull)" "regress y x" {
    foreach list in "" " _b[x]" {
        quietly jackknife`list': `c'
        foreach again in "" ", level(80)" "`list' if g == 2: `=word("`c'", 1)'" {
            capture jackknife`again'
            assert _rc == 199 & "`e(prefix)'" == "jackknife"
        }
    }
}
foreach c in olog ologit {
    quietly jackknife: `c' g x
    foreach name in olog ologit {
        capture jackknife: `name'
        assert _rc == 199 & "`e(prefix)'" == "jackknife"
    }
}
capture bootstrap if x < 9, reps(5): nosuchcmd
assert !e(sample)
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{HEAD}{script}"));
    result.expect("the refusals");
}
