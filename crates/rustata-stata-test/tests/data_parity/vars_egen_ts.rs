//! Differential parity: `egen` (16 functions), variable/label commands (`encode`,
//! `decode`, `destring`, `tostring`, `recode`, `duplicates`, `label`, `order`, `format`,
//! `compress`), `tabulate`, `summarize, detail`, and time-series operators (`L.`/`F.`/`D.`/`S.`)
//! with a persisted `tsset ..., delta()` in expressions and estimator varlists.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|s| (*s).to_string()).collect()
}

// =============================================================================================
// egen
// =============================================================================================

/// `_n`, `_N`, `x[_n-1]` and `sum()` count the rows of the group, in the argument and in `if`, with
/// `by id:` as with `by(id)`. `median()`, `pctile()` and `rank()` count those of the dataset in
/// their argument.
#[test]
fn egen_counts_rows_within_groups() {
    let mut egen: Vec<String> = Vec::new();
    for f in [
        "total", "mean", "sd", "min", "max", "count", "std", "pc", "median", "pctile", "rank",
    ] {
        for argument in [
            "y * (_n == 1)",
            "y[_n-1] - y",
            "_n * _N",
            "y / (_n == _N)",
            "sum(y)",
        ] {
            // Stata: "too many SUMs", r(130).
            if matches!(f, "sd" | "std") && argument == "sum(y)" {
                continue;
            }
            egen.push(format!("by id: egen NEW = {f}({argument})"));
            egen.push(format!("egen NEW = {f}({argument}), by(id)"));
        }
        for condition in ["if _n > 1", "if y[_n+1] < 0", "if s[1] != s & _N == 5"] {
            egen.push(format!("by id: egen NEW = {f}(y) {condition}"));
            egen.push(format!("egen NEW = {f}(y) {condition}, by(id)"));
            egen.push(format!("egen NEW = {f}(y + 1) {condition} in 2/13, by(id)"));
        }
    }
    egen.extend(
        [
            "egen NEW = count(s[_n-1]), by(id)",
            "egen NEW = max(real(substr(s[_n+1], 2, .))), by(id) missing",
            "egen NEW = seq() if _n != 3, by(id)",
            "egen NEW = mode(year) if _n == _N, by(id)",
            // The data are not sorted by this group, and Stata draws the order within it.
            "egen NEW = total(y * _N), by(other)",
            "egen NEW = mean(y * e(sample)) if _N == 5 & e(sample), by(other)",
            "egen NEW = total(_N) in 3/12, by(other)",
            "egen NEW = total(yea * _N + (1.id == 1)), by(other)",
            "egen NEW = max(s[_N] <= s[1]), by(other s)",
            // These read the time variable, and the match that `if` found in the same row.
            "egen NEW = total(y * tin(2018, 2026) * _N), by(other)",
            "egen NEW = mean(y) if twithin(2017, 2028) & _N == 5, by(other)",
            r#"egen NEW = total(real(regexs(1)) * _N) if regexm(s, "a([0-9]+)"), by(other)"#,
            r#"egen NEW = total(real(regexs(1))) if regexm(s, "a([0-9]+)") & _N == 5, by(other)"#,
            r#"egen NEW = min(real(ustrregexs(1)) * _N) if ustrregexm(s, "a([0-9]+)"), by(other)"#,
            r#"egen NEW = max(real(ustrregexs(1))) if ustrregexm(s, "a(.)$") & _N > 4, by(other)"#,
            "bysort id (year): egen NEW = total(y * (_n == 1))",
        ]
        .map(String::from),
    );
    let mut script = String::from(
        r#"
clear all
set obs 14
gen byte id = ceil(_n / 5)
gen int year = 2030 - _n
gen double y = _n * _n - 40
replace y = . in 7
gen str3 s = cond(mod(_n, 4), "a" + string(_n), "")
gen byte other = mod(_n, 3)
regress y year if year > 2019
tsset year
sort id year
"#,
    );
    for (i, line) in egen.iter().enumerate() {
        script.push_str(&line.replace("NEW", &format!("double v{i}")));
        script.push('\n');
    }
    script.push_str(
        "local sorted : sortedby\nscalar by_id = \"`sorted'\"\nscalar first = year[1]\n* @OBSERVE\n",
    );
    run(&DiffCase::new("egen_counts_rows_within_groups", &script)
        .compare_dataset(true)
        .require_scalars(strings(&["scalar(by_id)", "scalar(first)"])));
}

#[test]
fn egen_sixteen_functions_with_by_if_in_and_types() {
    let script = r#"
clear all
set obs 12
gen int id = _n
gen byte g = mod(_n, 3)
replace g = . in 12
gen str2 s = cond(_n <= 6, "b", "a")
gen double x = _n * 1.5 - 4
replace x = . in 3
replace x = .a in 7
gen double w = mod(_n, 4)
gen double v = _n
replace v = . in 5
label define gl 0 "zero" 1 "one" 2 "two"
label values g gl

egen grp = group(g s)
egen grp_m = group(g s), missing label
egen tot = total(x), by(g)
egen sumx = sum(x)
egen tot_miss = total(x) if x > 100, missing
egen double mean_x = mean(x), by(g)
bysort g (id): egen sd_x = sd(x)
egen min_x = min(x) in 2/10
egen max_x = max(x) if g == 1
egen cnt = count(x), by(g)
egen tg = tag(g s)
egen tg_m = tag(g), missing
egen rk = rank(x)
egen rk_f = rank(x), field
egen rk_t = rank(x), track
egen rk_u = rank(x), unique
egen rk_by = rank(w), by(g)
egen rtot = rowtotal(x v w)
egen rtot_m = rowtotal(x v), missing
egen rmean = rowmean(x v)
egen rmiss = rowmiss(x v s)
egen rnon = rownonmiss(x v s), strok
egen p25 = pctile(x), p(25)
egen p75g = pctile(v), p(75) by(g)
egen med = median(x)
egen cut_at = cut(v), at(0 4 8 12)
egen cut_g = cut(v), group(3)
egen cut_ic = cut(v), at(0 4 8 12) icodes
egen cut_l = cut(w), at(0 2 4) label
egen int typed = count(v), by(s)
sort id
* @OBSERVE
"#;
    run(&DiffCase::new("vars_egen_sixteen_functions", script)
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6));
}

#[test]
fn egen_error_codes() {
    let script = r#"
clear all
set obs 4
gen x = _n
gen str1 s = "a"
capture egen bad = nosuchfn(x)
scalar rc_unknown = _rc
capture egen r1 = rowtotal(x), by(s)
scalar rc_row_by = _rc
capture egen r2 = rownonmiss(x s)
scalar rc_strok = _rc
capture egen x = mean(x)
scalar rc_exists = _rc
capture egen m = mean(s)
scalar rc_mean_str = _rc
* @OBSERVE
"#;
    run(&DiffCase::new("vars_egen_error_codes", script)
        .require_scalars(strings(&[
            "scalar(rc_unknown)",
            "scalar(rc_row_by)",
            "scalar(rc_strok)",
            "scalar(rc_exists)",
            "scalar(rc_mean_str)",
        ]))
        .compare_dataset(true));
}

// =============================================================================================
// label / encode / decode
// =============================================================================================

#[test]
fn label_encode_decode() {
    let script = r#"
clear all
set obs 6
gen byte a = mod(_n, 3)
gen str8 name = "beta"
replace name = "alpha" in 2
replace name = "Gamma" in 3
replace name = "alpha" in 4
replace name = "" in 6
label data "Synthetic labels"
label variable a "Category a"
label variable name "Name text"
label define al 0 "zero" 1 "one"
label define al 2 "two", add
capture label define al 2 "deux", add
scalar rc_add_dup = _rc
capture label define al 3 "three"
scalar rc_exists = _rc
label define al 2 "a much longer label for two", modify
label define al .a "not asked", add
label values a al
label list al
scalar k = r(k)
scalar mn = r(min)
scalar mx = r(max)
scalar hem = r(hasemiss)
label copy al bl
capture label copy al bl
scalar rc_copy = _rc
label define bl 9 "nine", replace
label define zl 1 "z"
label drop zl
capture label drop zl
scalar rc_drop = _rc
capture label values name al
scalar rc_str = _rc
capture label define ql 1.5 "half"
scalar rc_nonint = _rc
gen byte b = a
label values b al, nofix
gen byte c = a
label values c al
label values c
encode name, gen(name_n)
encode name, gen(name_n2) label(bl)
capture encode name, gen(name_n3) label(al) noextend
scalar rc_noext = _rc
capture encode a, gen(bad)
scalar rc_enc_num = _rc
capture encode name
scalar rc_enc_nogen = _rc
decode a, gen(a_s)
decode a, gen(a_s3) maxlength(3)
capture decode name, gen(bad)
scalar rc_dec_str = _rc
capture decode c, gen(bad)
scalar rc_dec_nolab = _rc
label variable name_n ""
* @OBSERVE
"#;
    run(&DiffCase::new("vars_label_encode_decode", script)
        .require_scalars(strings(&[
            "scalar(rc_add_dup)",
            "scalar(rc_exists)",
            "scalar(k)",
            "scalar(mn)",
            "scalar(mx)",
            "scalar(hem)",
            "scalar(rc_copy)",
            "scalar(rc_drop)",
            "scalar(rc_str)",
            "scalar(rc_nonint)",
            "scalar(rc_noext)",
            "scalar(rc_enc_num)",
            "scalar(rc_enc_nogen)",
            "scalar(rc_dec_str)",
            "scalar(rc_dec_nolab)",
        ]))
        .compare_dataset(true));
}

// =============================================================================================
// destring / tostring
// =============================================================================================

#[test]
fn destring_tostring_options() {
    let script = r#"
clear all
set obs 5
gen str8 a = string(_n)
gen str8 b = string(_n * 1.5)
gen str8 c = "1,000"
replace c = "2,500" in 2
gen str8 d = "x" + string(_n)
replace d = "7" in 1
gen str8 e = "12%"
replace e = "3.5%" in 2
gen str8 f = "3,5"
replace f = "" in 3
gen str8 g = "100000"
replace g = "1e10" in 2
gen str8 h = " 42 "
gen str8 i = "."
replace i = ".a" in 2
replace i = "5" in 3
gen str8 j = "70000"
label variable a "lab a"
destring a, replace
destring b, gen(b2)
destring c, gen(c2) ignore(",")
destring d, gen(d2)
destring d, gen(d3) force
destring e, gen(e2) percent
destring f, gen(f2) dpcomma
destring g, gen(g2)
destring h, gen(h2)
destring i, gen(i2)
destring j, gen(j2)
destring j, gen(j3) float
capture destring b, gen(zz) replace
scalar rc_both = _rc
capture destring b
scalar rc_neither = _rc
capture destring a, gen(a9)
scalar rc_ds_num = _rc
gen double t1 = _n / 3
gen t2 = _n * 1000000
gen byte t3 = _n
gen t4 = _n + 0.25
label variable t3 "the t3"
gen byte t5 = _n
label variable t5 "the t5"
tostring t3, replace
tostring t4, gen(t4s)
capture tostring t1, gen(t1s)
scalar rc_ts_noforce = _rc
tostring t1, gen(t1f) force
tostring t2, gen(t2s)
tostring t1, gen(t1g) format(%9.2f)
format t4 %6.1f
tostring t4, gen(t4u) usedisplayformat force
tostring t5, gen(t5s) force
* @OBSERVE
"#;
    run(&DiffCase::new("vars_destring_tostring", script)
        .require_scalars(strings(&[
            "scalar(rc_both)",
            "scalar(rc_neither)",
            "scalar(rc_ds_num)",
            "scalar(rc_ts_noforce)",
        ]))
        .compare_dataset(true));
}

// =============================================================================================
// recode / duplicates
// =============================================================================================

#[test]
fn recode_rules_labels_generate_prefix() {
    let script = r#"
clear all
set obs 8
gen byte x = _n
replace x = . in 7
replace x = .a in 8
gen y = _n * 1.5
gen byte z = _n
gen byte w = _n
gen int a = _n
replace a = 40000 in 1
gen long c = _n
label variable x "the x"
recode x (1 2 = 10) (3/5 = 20) (missing = 99), gen(x1)
recode x (min/3 = 1 "low") (4/max = 2 "high"), gen(x2)
recode x (1 = 1 "one") (else = 0 "other"), gen(x3) label(myl)
recode x (nonmissing = 1) (missing = 0), gen(x4)
recode y (0/4 = 1) (4/8 = 2) (else = .), gen(y1)
recode z (1 = 300), gen(z1)
recode z (2 = 2.5)
recode w (1/3 = 0), prefix(r_)
recode x z (1 = 100) (2 = 200), gen(m1 m2)
recode a (2 = 3)
scalar rec_n = r(N)
recode c (1 = 1.5)
gen str2 s = "a"
capture recode s (1 = 2)
scalar rc_rec_str = _rc
capture recode x z (1 = 2), gen(only1)
scalar rc_gen_n = _rc
capture recode x (else = 1) (missing = 2), gen(bad)
scalar rc_else_miss = _rc
recode x (5 = 50) (6 = 60) if y > 4, gen(xif)
* @OBSERVE
"#;
    run(&DiffCase::new("vars_recode_rules", script)
        .require_scalars(strings(&[
            "scalar(rec_n)",
            "scalar(rc_rec_str)",
            "scalar(rc_gen_n)",
            "scalar(rc_else_miss)",
        ]))
        .compare_dataset(true));
}

#[test]
fn duplicates_report_tag_drop() {
    let script = r#"
clear all
set obs 8
gen byte k1 = mod(_n, 3)
gen byte k2 = mod(_n, 2)
gen int id = _n
duplicates report k1
scalar rep_N = r(N)
scalar rep_unique = r(unique_value)
duplicates report k1 k2 if id > 2
scalar rep2_N = r(N)
scalar rep2_unique = r(unique_value)
duplicates tag k1 k2, gen(dt)
capture duplicates tag k1, gen(dt)
scalar rc_tag_exists = _rc
capture duplicates drop k1
scalar rc_noforce = _rc
duplicates list k1 k2
duplicates drop k1 if id > 1, force
scalar drop_N = r(N_drop)
* @OBSERVE
"#;
    run(&DiffCase::new("vars_duplicates", script)
        .require_scalars(strings(&[
            "scalar(rep_N)",
            "scalar(rep_unique)",
            "scalar(rep2_N)",
            "scalar(rep2_unique)",
            "scalar(rc_tag_exists)",
            "scalar(rc_noforce)",
            "scalar(drop_N)",
        ]))
        .compare_dataset(true));
}

// =============================================================================================
// order / format / compress
// =============================================================================================

#[test]
fn order_format_compress() {
    let script = r#"
clear all
set obs 3
gen double zz = _n
gen float bb = _n * 1.5
gen long aa = _n
gen str10 s = "ab"
gen double big = 1e10 * _n
gen int ii = 200
gen float ff = 2
gen double dd = 0.1
gen str20 s2 = "abc" in 1/2
gen x10 = 4
gen x2 = 5
order s
order zz, last
order bb, before(s)
order big, after(aa)
order x10 x2, sequential after(bb)
format bb %6.2f
format aa ii %9.0fc
format s %-10s
format dd %tdCCYY-NN-DD
format %10.3f x10
capture format bb %junk
scalar rc_fmt_bad = _rc
capture format s %9.2f
scalar rc_fmt_strnum = _rc
capture format bb %9s
scalar rc_fmt_str = _rc
capture order s, before(aa) after(bb)
scalar rc_ord_both = _rc
compress
* @OBSERVE
"#;
    run(&DiffCase::new("vars_order_format_compress", script)
        .require_scalars(strings(&[
            "scalar(rc_fmt_bad)",
            "scalar(rc_fmt_strnum)",
            "scalar(rc_fmt_str)",
            "scalar(rc_ord_both)",
        ]))
        .compare_dataset(true));

    let script_alpha = r#"
clear all
set obs 4
gen b = 1
gen c = 2
gen a = 3
gen x10 = 4
gen x2 = 5
order x10 x2 a b c, alphabetic
order c, first
order a, last
* @OBSERVE
"#;
    run(&DiffCase::new("vars_order_alphabetic", script_alpha).compare_dataset(true));
}

// =============================================================================================
// tabulate
// =============================================================================================

#[test]
fn tabulate_oneway_twoway_generate_and_statistics() {
    let script = r#"
clear all
set obs 12
gen x = mod(_n, 3)
replace x = . in 12
gen y = mod(_n, 2) + 10
gen str3 s = cond(_n < 4, "b", "a")
label define xl 0 "zero" 1 "one"
label values x xl
tab x
scalar t1_N = r(N)
scalar t1_r = r(r)
tab x, missing gen(xd)
scalar t1m_N = r(N)
scalar t1m_r = r(r)
tab x, matcell(cell) matrow(row) nolabel
tab x y, chi2 V gamma taub exact lrchi2 row col cell matcell(c2) matrow(r2) matcol(c2c)
scalar t2_N = r(N)
scalar t2_r = r(r)
scalar t2_c = r(c)
scalar t2_chi2 = r(chi2)
scalar t2_p = r(p)
scalar t2_V = r(CramersV)
scalar t2_gam = r(gamma)
scalar t2_asegam = r(ase_gam)
scalar t2_taub = r(taub)
scalar t2_asetaub = r(ase_taub)
scalar t2_pex = r(p_exact)
scalar t2_lr = r(chi2_lr)
scalar t2_plr = r(p_lr)
capture tab x y s
scalar rc_tab3 = _rc
capture tab x, gen(xd)
scalar rc_gen_exists = _rc
tab s, gen(sd)
scalar ts_N = r(N)
gen w = _n
tab y [fw=w]
scalar tw_N = r(N)
tab x y if x < 2, missing
* @OBSERVE
"#;
    run(&DiffCase::new("vars_tabulate_oneway_twoway", script)
        .require_scalars(strings(&[
            "r(N)",
            "r(r)",
            "r(c)",
            "scalar(t1_N)",
            "scalar(t1_r)",
            "scalar(t1m_N)",
            "scalar(t1m_r)",
            "scalar(t2_N)",
            "scalar(t2_r)",
            "scalar(t2_c)",
            "scalar(t2_chi2)",
            "scalar(t2_p)",
            "scalar(t2_V)",
            "scalar(t2_gam)",
            "scalar(t2_asegam)",
            "scalar(t2_taub)",
            "scalar(t2_asetaub)",
            "scalar(t2_pex)",
            "scalar(t2_lr)",
            "scalar(t2_plr)",
            "scalar(rc_tab3)",
            "scalar(rc_gen_exists)",
            "scalar(ts_N)",
            "scalar(tw_N)",
        ]))
        .require_matrices(["cell", "row", "c2", "r2", "c2c"])
        .compare_dataset(true));
}

#[test]
fn tabulate_two_by_two_exact_and_gen_labels() {
    let script = r#"
clear all
set obs 10
gen x = 12.5
replace x = -3 in 2
replace x = 1000000 in 3
replace x = 0.25 in 4
replace x = .a in 5
replace x = 123456.789 in 6
tab x, missing gen(g)
gen byte a = _n <= 6
gen byte b = _n <= 3 | _n == 9
tab a b, exact V
scalar p1 = r(p1_exact)
scalar p = r(p_exact)
scalar V = r(CramersV)
gen byte b2 = _n > 4
tab a b2, exact V chi2
scalar p1b = r(p1_exact)
scalar pb = r(p_exact)
scalar Vb = r(CramersV)
scalar chi2b = r(chi2)
* @OBSERVE
"#;
    run(&DiffCase::new("vars_tabulate_2x2_exact", script)
        .require_scalars(strings(&[
            "scalar(p1)",
            "scalar(p)",
            "scalar(V)",
            "scalar(p1b)",
            "scalar(pb)",
            "scalar(Vb)",
            "scalar(chi2b)",
        ]))
        .compare_dataset(true));
}

/// Asymmetric 2x3 table (row totals 3/8, column totals 4/3/4): each requested measure renders
/// on its own line per cell with its own denominator, and `nofreq` drops the counts.
const TAB_PERCENT_PREAMBLE: &str = r#"
clear all
set obs 11
gen a = cond(_n <= 3, 1, 2)
gen b = 1
replace b = 2 in 2/3
replace b = 2 in 7
replace b = 3 in 8/11
"#;

#[test]
fn tabulate_twoway_row_column_cell_percentages_stdout() {
    let script = format!(
        "{TAB_PERCENT_PREAMBLE}tab a b\ntab a b, row\ntab a b, col\ntab a b, cell\n\
         tab a b, nofreq row\ntab a b, row col cell\ntab a b, nofreq col cell\n\
         tab a b, column nofreq\n* @OBSERVE\n"
    );
    run(&DiffCase::new("vars_tabulate_twoway_percent_stdout", script).compare_stdout(true));
}

#[test]
fn tabulate_twoway_percentages_weights_labels_stdout() {
    let script = format!(
        "{TAB_PERCENT_PREAMBLE}gen w = 1000 * _n\nlabel define al 1 \"one\" 2 \"second row\"\n\
         label values a al\ntab a b [fw=w], row\ntab a b, cell\ntab a b, nolabel col nofreq\n\
         tab a b, nofreq\ntab a b, row chi2\ntab a b, nofreq chi2\n* @OBSERVE\n"
    );
    run(
        &DiffCase::new("vars_tabulate_twoway_percent_weights_labels_stdout", script)
            .compare_stdout(true),
    );
}

#[test]
fn tabulate_twoway_percentages_r_results() {
    let script = format!(
        "{TAB_PERCENT_PREAMBLE}tab a b, nofreq row\nscalar n1 = r(N)\nscalar r1 = r(r)\n\
         scalar c1 = r(c)\ntab a b, row col cell chi2 matcell(F)\n* @OBSERVE\n"
    );
    run(&DiffCase::new("vars_tabulate_twoway_percent_r", script)
        .require_scalars(strings(&[
            "r(N)",
            "r(r)",
            "r(c)",
            "r(chi2)",
            "r(p)",
            "scalar(n1)",
            "scalar(r1)",
            "scalar(c1)",
        ]))
        .require_matrices(["F"]));
}

// =============================================================================================
// summarize, detail
// =============================================================================================

const SUMMARIZE_DETAIL_SCALARS: &[&str] = &[
    "r(N)",
    "r(sum_w)",
    "r(mean)",
    "r(Var)",
    "r(sd)",
    "r(min)",
    "r(max)",
    "r(sum)",
    "r(skewness)",
    "r(kurtosis)",
    "r(p1)",
    "r(p5)",
    "r(p10)",
    "r(p25)",
    "r(p50)",
    "r(p75)",
    "r(p90)",
    "r(p95)",
    "r(p99)",
];

#[test]
fn summarize_detail_weights_if_in() {
    let preamble = r#"
clear all
set obs 23
gen double x = mod(_n * 7, 13) + _n / 4
replace x = . in 4
gen int fw = 1 + mod(_n, 3)
gen double aw = 0.5 + mod(_n, 4) * 0.25
gen byte grp = mod(_n, 2)
"#;
    let specs: &[(&str, &str)] = &[
        ("summarize_detail_unweighted", "summarize x, detail"),
        ("summarize_detail_fw", "summarize x [fw=fw], detail"),
        ("summarize_detail_aw", "summarize x [aw=aw], detail"),
        (
            "summarize_detail_if_in",
            "summarize x if grp == 1 in 3/20, detail",
        ),
        (
            "summarize_detail_aw_if",
            "summarize x [aweight=aw] if grp == 0, d",
        ),
    ];
    for &(case_id, cmd) in specs {
        let script = format!("{preamble}\n{cmd}\n* @OBSERVE\n");
        run(&DiffCase::new(case_id, script)
            .require_scalars(strings(SUMMARIZE_DETAIL_SCALARS))
            .tolerances(1e-9, 1e-9));
    }

    let script_aw_plain = format!("{preamble}\nsummarize x [aw=aw]\n* @OBSERVE\n");
    run(&DiffCase::new("summarize_aw_plain", script_aw_plain)
        .require_scalars(strings(&[
            "r(N)", "r(sum_w)", "r(mean)", "r(Var)", "r(sd)", "r(min)", "r(max)", "r(sum)",
        ]))
        .tolerances(1e-9, 1e-9));

    let script_err = r#"
clear all
set obs 5
gen x = _n
gen w = _n
capture summarize x [pw=w], detail
scalar rc_pw = _rc
capture summarize x [iw=w], detail
scalar rc_iw = _rc
summarize x in 1, detail
scalar one_var = r(Var)
scalar one_n = r(N)
* @OBSERVE
"#;
    run(
        &DiffCase::new("summarize_detail_errors_and_single_obs", script_err).require_scalars(
            strings(&[
                "scalar(rc_pw)",
                "scalar(rc_iw)",
                "scalar(one_var)",
                "scalar(one_n)",
            ]),
        ),
    );
}

// =============================================================================================
// Time-series operators and delta()
// =============================================================================================

#[test]
fn ts_operators_with_delta_and_dta_round_trip() {
    let script = r#"
clear all
set obs 3
gen int t = 2
replace t = 4 in 2
replace t = 8 in 3
gen double x = 1
replace x = 3 in 2
replace x = 10 in 3
tsset t, delta(2)
scalar tdelta = r(tdelta)
gen double s2x = S2.x
gen double l2x = L2.x
gen double d2x = D2.x
gen double lx = L.x
gen double fx = F.x
gen double dx = D.x
gen double ldx = L.D.x
gen double flx = F.L.x
gen double expr = x - L.x + 2 * F1.x
tempfile tf
save "`tf'"
clear
use "`tf'"
gen double l2x_rt = L2.x
gen double s2x_rt = s2.x
* @OBSERVE
"#;
    run(&DiffCase::new("ts_delta_expressions_roundtrip", script)
        .require_scalars(strings(&["scalar(tdelta)"]))
        .compare_dataset(true));
}

#[test]
fn ts_high_order_differences_gaps_delta_and_panel_bounds() {
    // Two 40-period panels with delta(2) and one calendar gap each. `D20.x` is the largest order
    // Stata evaluates (naive recursion reads 2^20 leaves per observation); a single `D21` token
    // is r(198), and a chain whose D orders sum past 20 keeps only its net shift. Gaps blank
    // every window that spans them, and panel edges bound every window.
    let script = r#"
clear all
set obs 80
gen byte id = cond(_n <= 40, 1, 2)
gen int t = 2 * (mod(_n - 1, 40) + 1)
drop if id == 1 & t == 30
drop if id == 2 & t == 70
gen double x = mod(_n * 7, 13) + 0.125 * _n + 0.01 * _n^2
xtset id t, delta(2)
gen double d5_x = D5.x
gen double d12_x = D12.x
gen double d20_x = D20.x
gen double d10d10_x = D10.D10.x
gen double ld4_x = LD4.x
gen double f2d3_x = F2D3.x
gen double d3s2_x = D3S2.x
gen double d2s3s2_x = D2.S3.S2.x
gen double s4d2_x = S4.D2.x
gen double s1x5_x = S1.S1.S1.S1.S1.x
gen double d11d10_x = D11.D10.x
gen double d5x5_x = D5.D5.D5.D5.D5.x
gen double l2d11d10_x = L2.D11.D10.x
gen double s2d11d10_x = S2.D11.D10.x
gen double f3d12d12_x = F3.D12.D12.x
capture gen double bad1 = D21.x
scalar rc_d21 = _rc
capture gen double bad2 = LD21.x
scalar rc_ld21 = _rc
capture gen double bad3 = d21.x
scalar rc_lower_d21 = _rc
count if d20_x < .
scalar n_d20 = r(N)
count if d10d10_x != d20_x
scalar n_d10d10_ne = r(N)
count if d11d10_x != x
scalar n_collapse_ne = r(N)
count if l2d11d10_x != L2.x
scalar n_shift_ne = r(N)
summarize d20_x
scalar mean_d20 = r(mean)
* @OBSERVE
"#;
    run(&DiffCase::new("ts_high_order_differences", script)
        .require_scalars(strings(&[
            "scalar(rc_d21)",
            "scalar(rc_ld21)",
            "scalar(rc_lower_d21)",
            "scalar(n_d20)",
            "scalar(n_d10d10_ne)",
            "scalar(n_collapse_ne)",
            "scalar(n_shift_ne)",
            "scalar(mean_d20)",
        ]))
        .compare_dataset(true));
}

#[test]
fn ts_high_order_difference_columns_in_varlists_match_across_panels_gaps_and_delta() {
    // `summarize` and estimation varlists evaluate time-series terms as whole columns (layered
    // `D^d`, one subtraction per observation per layer) rather than per observation as
    // `generate` does. Two 40-period panels with delta(2), one calendar gap each, and a missing
    // value in panel 2: every statistic must match Stata, and the column summaries must equal
    // the summaries of the per-observation `generate` results exactly.
    let script = r#"
clear all
set obs 80
gen byte id = cond(_n <= 40, 1, 2)
gen int t = 2 * (mod(_n - 1, 40) + 1)
drop if id == 1 & t == 30
drop if id == 2 & t == 70
gen double x = mod(_n * 7, 13) + 0.125 * _n + 0.01 * _n^2
replace x = . if id == 2 & t == 6
gen double z = mod(_n * 5, 11) - 0.3 * _n + 0.002 * _n^3
xtset id t, delta(2)
summarize D20.x
scalar n_d20 = r(N)
scalar mean_d20 = r(mean)
scalar sd_d20 = r(sd)
scalar min_d20 = r(min)
scalar max_d20 = r(max)
summarize D10.D10.S1.x
scalar n_d20s1 = r(N)
scalar mean_d20s1 = r(mean)
summarize FD20.x
scalar n_fd20 = r(N)
scalar mean_fd20 = r(mean)
summarize L2D3S4.z
scalar n_l2d3s4 = r(N)
scalar mean_l2d3s4 = r(mean)
gen double g_d20 = D20.x
gen double g_d20s1 = D10.D10.S1.x
gen double g_fd20 = FD20.x
summarize g_d20
scalar mean_g_d20 = r(mean)
scalar same_d20 = r(N) == n_d20 & r(mean) == mean_d20 & r(sd) == sd_d20
summarize g_d20s1
scalar same_d20s1 = r(N) == n_d20s1 & r(mean) == mean_d20s1
summarize g_fd20
scalar same_fd20 = r(N) == n_fd20 & r(mean) == mean_fd20
regress D5.x L2D3.z D3S2.x FD2.z
scalar r_N = e(N)
scalar r_rss = e(rss)
* @OBSERVE
"#;
    run(&DiffCase::new("ts_high_order_difference_columns", script)
        .require_scalars(strings(&[
            "scalar(n_d20)",
            "scalar(mean_d20)",
            "scalar(sd_d20)",
            "scalar(min_d20)",
            "scalar(max_d20)",
            "scalar(n_d20s1)",
            "scalar(mean_d20s1)",
            "scalar(n_fd20)",
            "scalar(mean_fd20)",
            "scalar(n_l2d3s4)",
            "scalar(mean_l2d3s4)",
            "scalar(mean_g_d20)",
            "scalar(same_d20)",
            "scalar(same_d20s1)",
            "scalar(same_fd20)",
            "scalar(r_N)",
            "scalar(r_rss)",
        ]))
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-9, 1e-9));
}

/// Five panels whose times reach 2^53 and beyond (where `t - k*delta` rounds), with every
/// operator family generated per observation. Panel 1 starts the dataset at -2^53 (whose lag
/// rounds back to it: the first observation is its own lag), panel 2 is ordinary (gap at t = 10,
/// missing x at t = 4), panel 3 reaches 2^53 with a gap at 2^53 - 12 and continues past it in
/// steps of 2 (`t - 1` rounds to an even neighbour or to `t` itself), panel 4 sits beyond 2^54
/// (spacing 4), and panel 5 ends the dataset at 2^53 + 8 (whose lead rounds back to it: the last
/// observation is its own lead).
fn ts_two_pow_53_preamble() -> &'static str {
    r#"
clear all
set obs 88
gen byte id = 1 in 1/25
replace id = 2 in 26/49
replace id = 3 in 50/80
replace id = 4 in 81/84
replace id = 5 in 85/88
gen double t = -(2^53) + (_n - 1) in 1/25
replace t = (_n - 25) + ((_n - 25) >= 10) in 26/49
replace t = 2^53 - 24 + (_n - 50) + ((_n - 50) >= 12) in 50/73
replace t = 2^53 + 2 in 74
replace t = 2^53 + 4 in 75
replace t = 2^53 + 6 in 76
replace t = 2^53 + 8 in 77
replace t = 2^53 + 10 in 78
replace t = 2^53 + 16 in 79
replace t = 2^53 + 18 in 80
replace t = 2^54 in 81
replace t = 2^54 + 4 in 82
replace t = 2^54 + 8 in 83
replace t = 2^54 + 16 in 84
replace t = 2^53 in 85
replace t = 2^53 + 2 in 86
replace t = 2^53 + 4 in 87
replace t = 2^53 + 8 in 88
gen double x = mod(_n * 7, 13) + 0.125 * _n + 0.01 * _n^2
replace x = . if id == 2 & t == 4
xtset id t
gen double lt = L.t
gen double ft = F.t
gen double l2t = L2.t
gen double f2t = F2.t
gen double l3t = L3.t
gen double lx = L.x
gen double fx = F.x
gen double dx = D.x
gen double d2x = D2.x
gen double d3x = D3.x
gen double d20x = D20.x
gen double d10d10x = D10.D10.x
gen double ldx = LD.x
gen double fdx = FD.x
gen double l2dx = L2D.x
gen double f2dx = F2D.x
gen double fd20x = FD20.x
gen double ds2x = DS2.x
gen double d2s2x = D2S2.x
gen double d3s2x = D3S2.x
gen double s2s3x = S2.S3.x
gen double s3s2x = S3.S2.x
gen double s1s3s2x = S1.S3.S2.x
gen double s2s1s3x = S2.S1.S3.x
gen double ls2x = L.S2.x
gen double fs2x = F.S2.x
"#
}

#[test]
fn ts_operators_with_times_at_and_beyond_two_pow_53_match_exactly() {
    // Time columns containing 2^53 evaluate exactly as Stata does. Every
    // generated operator column must match bit for bit (zero tolerance).
    let script = format!("{}* @OBSERVE\n", ts_two_pow_53_preamble());
    run(&DiffCase::new("ts_operators_two_pow_53_times", script)
        .compare_dataset(true)
        .tolerances(0.0, 0.0));
}

#[test]
fn ts_operator_columns_with_times_at_and_beyond_two_pow_53_match_generate() {
    // `summarize` evaluates the same terms as whole columns (layered, at most
    // one subtraction per observation per layer, no per-row fallback even with 2^53 present).
    // The column values equal the generated ones exactly in each engine (`same_*` compares the
    // sums of identical values in the same order), and the statistics match Stata.
    let mut script = ts_two_pow_53_preamble().to_string();
    let mut scalars = Vec::new();
    for (key, term, generated) in [
        ("d20", "D20.x", "d20x"),
        ("fd20", "FD20.x", "fd20x"),
        ("l2d", "L2D.x", "l2dx"),
        ("ds2", "DS2.x", "ds2x"),
        ("s1s3s2", "S1.S3.S2.x", "s1s3s2x"),
        ("f", "F.x", "fx"),
        ("l", "L.x", "lx"),
    ] {
        script.push_str(&format!(
            "summarize {term}\nscalar n_{key} = r(N)\nscalar sum_{key} = r(sum)\n\
             summarize {generated}\nscalar same_{key} = r(N) == n_{key} & r(sum) == sum_{key}\n"
        ));
        scalars.extend([
            format!("scalar(n_{key})"),
            format!("scalar(sum_{key})"),
            format!("scalar(same_{key})"),
        ]);
    }
    script.push_str("* @OBSERVE\n");
    run(
        &DiffCase::new("ts_operator_columns_two_pow_53_times", script)
            .require_scalars(scalars)
            .tolerances(1e-12, 1e-12),
    );
}

#[test]
fn ts_operators_panel_gaps_unsorted_input() {
    let script = r#"
clear all
set obs 14
gen byte id = cond(_n <= 7, 1, 2)
gen int t = mod(_n - 1, 7) + 2001
drop if id == 1 & t == 2004
gen double x = mod(_n * 7, 11) + 0.25 * _n
gen float xf = x / 3
gen str3 s = "abc"
sort t id
xtset id t
gen double l_x = L.x
gen double l2_x = L2.x
gen double f_x = F.x
gen double f2_x = F2.x
gen double d_x = D.x
gen double d2_x = D2.x
gen double s_x = S.x
gen double s2_x = S2.x
gen double ld_x = LD.x
gen double ds2_x = D.S2.x
gen double lower_x = l.x
gen dxf = D.xf
gen ls = L.s
count if L.x < .
scalar n_lx = r(N)
summarize D.x
scalar mean_dx = r(mean)
scalar n_dx = r(N)
replace x = L.x if id == 2
* @OBSERVE
"#;
    run(&DiffCase::new("ts_panel_gaps_operators", script)
        .require_scalars(strings(&[
            "scalar(n_lx)",
            "scalar(mean_dx)",
            "scalar(n_dx)",
        ]))
        .compare_dataset(true));
}

#[test]
fn ts_errors_unset_unsorted_and_delta() {
    let script = r#"
clear all
set obs 5
gen t = _n
gen x = _n^2
capture gen bad1 = L.x
scalar rc_notset = _rc
capture regress x L.t
scalar rc_reg_notset = _rc
capture regress L.x t
scalar rc_reg_dep_notset = _rc
tsset t
gen double negt = -t
sort negt
capture gen bad2 = L.x
scalar rc_unsorted = _rc
capture regress x L.t
scalar rc_reg_unsorted = _rc
sort t
capture tsset t, delta(0)
scalar rc_delta0 = _rc
capture tsset t, delta(1.5)
scalar rc_delta_frac = _rc
capture tsset t, delta(2)
scalar rc_delta_451 = _rc
gen double lx = L.x
* @OBSERVE
"#;
    run(&DiffCase::new("ts_errors_rc", script)
        .require_scalars(strings(&[
            "scalar(rc_notset)",
            "scalar(rc_reg_notset)",
            "scalar(rc_reg_dep_notset)",
            "scalar(rc_unsorted)",
            "scalar(rc_reg_unsorted)",
            "scalar(rc_delta0)",
            "scalar(rc_delta_frac)",
            "scalar(rc_delta_451)",
        ]))
        .compare_dataset(true));
}

fn ts_panel_preamble() -> &'static str {
    r#"
clear all
set obs 40
gen byte id = ceil(_n / 10)
gen int t = mod(_n - 1, 10) + 1
drop if id == 2 & t == 4
drop if id == 3 & t == 7
gen byte g = mod(_n, 2)
gen double x = mod(_n * 7, 11) + 0.5 * t
gen double z = mod(_n * 5, 13) - 3
gen double y = 1 + 0.6 * x + 0.3 * z + mod(_n * 3, 7) + 0.2 * id
gen byte yb = y > 9
xtset id t
"#
}

const REGRESS_SCALARS: &[&str] = &[
    "e(N)", "e(df_m)", "e(df_r)", "e(r2)", "e(rmse)", "e(rss)", "e(mss)", "e(F)",
];

#[test]
fn ts_regress_sample_exact_and_predict() {
    let specs: &[(&str, &str, &[&str])] = &[
        (
            "ts_regress_lag_diff",
            "regress y L.x D.x z\npredict double yhat\npredict double res, residuals",
            &[],
        ),
        (
            "ts_regress_lagged_depvar",
            "regress L.y x F.z",
            &["e(depvar)"],
        ),
        ("ts_regress_lag_list", "regress y L(1/2).x D.L.z", &[]),
        (
            "ts_regress_factor_interaction",
            "regress y i.g#c.L.x S2.z",
            &[],
        ),
    ];
    for &(case_id, cmd, extra) in specs {
        let script = format!("{}\n{cmd}\n* @OBSERVE\n", ts_panel_preamble());
        let mut req = strings(REGRESS_SCALARS);
        req.extend(strings(extra));
        run(&DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .compare_dataset(true)
            .tolerances(1e-7, 1e-7));
    }
}

#[test]
fn ts_areg_logit_varlists() {
    let specs: &[(&str, &str, &[&str])] = &[
        (
            "ts_areg_lags",
            "areg y L.x D.z, absorb(id)\npredict double xb_a, xb",
            &["e(N)", "e(df_m)", "e(df_r)", "e(r2)", "e(rmse)"],
        ),
        (
            "ts_logit_lags",
            "logit yb L.x z",
            &["e(N)", "e(ll)", "e(ll_0)", "e(df_m)", "e(chi2)"],
        ),
    ];
    for &(case_id, cmd, scalars) in specs {
        let script = format!("{}\n{cmd}\n* @OBSERVE\n", ts_panel_preamble());
        run(&DiffCase::new(case_id, script)
            .require_scalars(strings(scalars))
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .compare_dataset(true)
            .tolerances(1e-6, 1e-6));
    }
}

#[test]
fn ts_reghdfe_varlists() {
    let script = format!(
        "{}\nreghdfe y L.x D.z, absorb(id)\n* @OBSERVE\n",
        ts_panel_preamble()
    );
    run(&DiffCase::new("ts_reghdfe_lags", script)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars(strings(&["e(N)", "e(df_r)", "e(r2)", "e(rmse)", "e(rss)"]))
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6));
}

#[test]
fn ts_ivreg2_varlists() {
    let script = format!(
        "{}\nivreg2 y z (x = L.z L2.z)\n* @OBSERVE\n",
        ts_panel_preamble()
    );
    run(&DiffCase::new("ts_ivreg2_lagged_instruments", script)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars(strings(&["e(N)", "e(rss)", "e(r2)", "e(rmse)"]))
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6));
}
