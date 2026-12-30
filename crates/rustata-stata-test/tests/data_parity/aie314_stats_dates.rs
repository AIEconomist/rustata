//! Silent wrong answers in weighted percentiles, `tab1`/`tab2` weights, `date()` and
//! `clock()` masks, and Mata's regular expressions.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn run(case: DiffCase, scalars: &[&str]) {
    let case = case.require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)));
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn aie314_summarize_detail_weighted_percentiles() {
    let script = r#"
clear
set obs 20
gen x = _n
gen double tenth = .1
gen double third = .7/3
gen double steps = 1 + mod(_n, 3)/10
gen double near = 1 + (_n == 1)*1e-6
gen double hole = cond(_n == 3, ., .1)
program define keep_p
    foreach p in 1 5 10 25 50 75 90 95 99 {
        matrix P = nullmat(P), r(p`p')
    }
end
foreach w in tenth third steps near hole {
    summarize x [aw=`w'], detail
    keep_p
}
summarize x [aw=tenth] if x > 4 in 1/18, detail
keep_p
summarize x [fw=x], detail
keep_p
summarize x if x < 0 [aw=tenth], detail
scalar none = r(N)
* a boundary missed by 1e-8 of the total counts as hit with any weight, and not without one
clear
set obs 100001
gen double x = _n
gen byte one = 1
summarize x, detail
keep_p
summarize x [fw=one], detail
keep_p
clear
set obs 9
gen double x = _n
egen double a = pctile(x), p(33.33333333333333)
egen double b = pctile(x), p(33.3333333)
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_summarize_detail_weighted_percentiles", script)
        .require_matrices(["P"])
        .compare_dataset(true);
    run(case, &["none"]);
}

#[test]
fn aie314_tab1_tab2_weights() {
    let script = r#"
clear
input a b w n g
1 1 20 .5 1
1 2 30 1.5 2
2 1 40 2 1
2 2 10 1 2
2 2 10 . 1
1 . 7 1 2
end
tab1 a b [w=w] if g == 1, missing
scalar n1 = r(N)
tab1 a [aw=n]
scalar n1_aw = r(N)
tab2 a b g [weight=w]
scalar n2_last = r(N)
capture tab1 a [w=n]
scalar rc1 = _rc
capture tab2 a b [w=n]
scalar rc2 = _rc
capture tab2 a b [aw=w]
scalar rc_aw = _rc
capture tab2 a b [iw=w]
scalar rc_iw = _rc
tab2 a b [w=w], chi2
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_tab1_tab2_weights", script)
        .require_scalars(["r(N)", "r(r)", "r(c)", "r(chi2)", "r(p)"]);
    run(
        case,
        &["n1", "n1_aw", "n2_last", "rc1", "rc2", "rc_aw", "rc_iw"],
    );
}

#[test]
fn aie314_date_and_clock_masks() {
    let script = r#"
clear
input str24 s str8 mask top
"2020-01" "YM" .
"mar2019" "MY" .
"1999" "Y" .
"15mar" "DM" .
"99" "19Y" .
"202001" "YM" .
"20-01" "YM" 2040
"1/2/2020" "MDY" 999
"1/2/20" "MDY" 2040
"15/01/99" "DM17Y" .
"001/02/2020" "MDY" .
"2020-01-15 pm" "YMD" .
"2020-01-15 junk 12" "YMD#" .
"2020-01-15" "ymd" .
"" "YM" .
"14:23" "hm" .
"5.25" "s" .
"1030" "hm" .
"2020-03 14:23" "YMhm" .
"3:04 PM 1/2/2020" "hmMDY" .
"3:04 p.m. 1/2/2020" "hmMDY" .
"p.m. 1/2/2020 3:04" "MDYhm" .
"12 a.m." "h" .
"3 P.M" "h" .
"3 p m" "h" .
"20200102030405.123" "YMDhms" .
"1/2/2020 3:04:05.5 P.M." "MDYhms" .
"2020-01-02 24:00" "YMDhm" .
"1/2/2020 3:04 PM EST" "MDYhm#" .
"3:04 PM x" "hm##" .
"1030pm" "hm" .
end
gen double d = cond(missing(top), date(s, mask), date(s, mask, top))
gen double c = clock(s, mask) if missing(top)
replace c = clock(s, mask, top) if !missing(top)
gen double dd = daily(s, "MY") in 1/3
gen double md = .
gen double mc = .
mata:
st_store(., "md", date(st_sdata(., "s"), st_sdata(., "mask"), st_data(., "top")))
st_store(., "mc", clock(st_sdata(., "s"), st_sdata(., "mask"), st_data(., "top")))
end
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_date_and_clock_masks", script).compare_dataset(true);
    run(case, &[]);
}

/// The number after a dot that follows the seconds is a fraction, whether or not other digits of the
/// string are glued: three digits count and the others are the next value. Only the first am/pm
/// marker of the string counts, also when letters follow it.
#[test]
fn aie314_clock_seconds_fraction() {
    let script = r#"
clear
input str40 s str8 mask top
"20200131 14:05:06.25" "YMDhms" .
"1405 06.25" "hms" .
"052020 20 57 15.996" "MYhms" .
"08/10/2045 1621-14.7" "MDYhms" .a
"2045.7, 0329 54.2" "YMhms" 2020
"2020/0717-54-49. 316 am" "YMhms" .
"1960/06/14 032048. a.m." "YMDhms" .
"2000 16:30:54.03122" "Yhms#" .
"2000 16:30:54.03122" "Yhms" .
"08.42.45.29856" "hms#" .
"081001:51:29.0706 EST" "MDhms#" 2050
"16, 0:44:47.0359" "YhmsM" 2050
"0102.1234" "msD" .
"0102.12345" "msD" .
" 201624." "Ys" 1999
"5 20061713." "Dhms" .
"123." "s" .
"123" "s" .
"1234.5" "s" .
"03 2016120232.124" "MYhms#" 2100
"15:40:03.+01:00" "hms#" .
"15:40:03 .5" "hms" .
"4119.pm" "ms#" .
"4119. pm 5" "ms" .
"4119. est 5" "ms#D" .
"3 am 30:15. pm 5 7" "hms#D" .
"10 pmjan" "hM" .
"10 pmt 05" "h#m" .
"10 pm pm 05" "h#m" .
"10 pm p.m. 05" "h#m" .
"1234 56" "h#m" .
"123 45 56" "h#m" .
end
gen double c = clock(s, mask, top)
gen double cc = Clock(s, mask, top)
gen double d = date(s, mask, top)
gen double c2 = clock(s, mask) if top == .
gen double c3 = clock(s, mask, .) if top == .
gen double mc = .
gen double mcc = .
gen double md = .
mata:
S = st_sdata(., "s")
M = st_sdata(., "mask")
T = st_data(., "top")
st_store(., "mc", clock(S, M, T))
st_store(., "mcc", Clock(S, M, T))
st_store(., "md", date(S, M, T))
end
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_clock_seconds_fraction", script).compare_dataset(true);
    run(case, &[]);
}

/// Digits without a separator: a year takes up to four digits whole; only a longer run is split,
/// after two digits if the mask or a top year gives the century, else after four.
#[test]
fn aie314_date_digit_runs() {
    let script = r#"
clear
input str16 s str16 t
"11" "111"
"2001" "2001"
"9901" "20011"
"0120" "200112"
"20011" "2001123"
"200102" "200112311"
"010220" "2001123112"
"2001123" "20011231121"
"20011231" "200112311213"
"01022001" "20011231121314"
"2001 12" "2001 11"
"12 2001" "200112 11"
"200112 5" "200112 1130"
"12 200105" "20011231 1130"
"2001 1 5" "2001 1 5"
"2001jan" "2001-12-31 10:30"
end
mata:
s = st_sdata(., "s")
t = st_sdata(., "t")
m = tokens("20YM 19YM 20YD YM D20Y M20Y MY 20Y Y YMD 20YMD D20YM DM20Y DMY")
top = tokens("YM YD MY YMD DYM DMY")
c = tokens("hm 20Yh h20Y Yhm 20YMDh 20YMDhm YMDhms hm20YM YM# 20YM# hm# D# h#m 20Y#M #DM")
st_matrix("DR", date(J(1, cols(m), s), J(rows(s), 1, m)))
st_matrix("DT", date(J(1, cols(top), s), J(rows(s), 1, top), 2050))
st_matrix("CR", clock(J(1, cols(c), t), J(rows(t), 1, c)))
st_matrix("CT", clock(J(1, 3, t), J(rows(t), 1, ("YMDh", "YMDhm", "YMh")), 2050))
end
matrix EX = J(16, 9, .)
forvalues i = 1/16 {
    local j 0
    foreach m in 20YM 19YM 20YD D20Y 20YMD {
        local ++j
        matrix EX[`i', `j'] = date(s[`i'], "`m'")
    }
    matrix EX[`i', 6] = date(s[`i'], "YM", 2050)
    matrix EX[`i', 7] = date(s[`i'], "YMD", 2050)
    matrix EX[`i', 8] = clock(t[`i'], "20YMDhm")
    matrix EX[`i', 9] = clock(t[`i'], "YMDh", 2050)
}
matrix TY = J(8, 4, .)
local i 0
foreach y in 9999.5 9999 10000 2050.9 1999.99 1000.5 999.5 100.5 {
    local ++i
    matrix TY[`i', 1] = date("1/2/20", "MDY", `y')
    matrix TY[`i', 2] = date("1/2/1999", "MDY", `y')
    matrix TY[`i', 3] = clock("1/2/20 11:00", "MDYhm", `y')
    mata: st_numscalar("m", date("1/2/20", "MDY", `y'))
    matrix TY[`i', 4] = m
}
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_date_digit_runs", script)
        .require_matrices(["DR", "DT", "CR", "CT", "EX", "TY"]);
    run(case, &[]);
}

#[test]
fn aie314_mata_regex_ignore_case_flag() {
    let script = r#"
clear
input str8 s
"foobar"
"FooBar"
"xyz"
""
end
gen byte hit = .
gen byte uhit = .
gen str12 one = ""
gen str12 all = ""
mata:
s = st_sdata(., "s")
st_store(., "hit", regexm(s, "(?i)^FOO|b"))
st_store(., "uhit", ustrregexm(s, "(?i)fo{2}[A-C]"))
st_sstore(., "one", regexr(s, "(?i)O+", "0"))
st_sstore(., "all", ustrregexra(s, "(?i)[oa]", "_"))
st_numscalar("byte_fold", regexm("é", "(?i)É") + 10*regexm("é", "(?i)é"))
st_numscalar("uni_fold", ustrregexm("é", "(?i)É", 0))
st_numscalar("back", regexm("aA", "(?i)(a)\1"))
st_numscalar("digit", regexm("7", "^[\d]$") + 10*regexm("d", "^[\d]$") + 100*regexm("]", "^[\]x]$"))
st_numscalar("bad", 10*ustrregexm("a", "(?z)a") + regexm("a", "(?z)a"))
st_numscalar("slash", regexm("a\b", "[/\]") + 10*regexm("a\b", "[/\\]") + 100*regexm("y", "\y"))
end
* @OBSERVE
"#;
    let case = DiffCase::new("aie314_mata_regex_ignore_case_flag", script).compare_dataset(true);
    run(
        case,
        &["byte_fold", "uni_fold", "back", "digit", "bad", "slash"],
    );
}

/// Rustata only: Stata matches these patterns; neither language may answer "no match" instead.
#[test]
fn regex_syntax_the_engines_lack_stops_with_r199() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = rustata_kernel::StataSession::new(dir.path());
    // Mata has a lookahead.
    for pattern in ["foo(?=bar)", "foo(?!x)"] {
        let line = format!(r#"display ustrregexm("foobar", "{pattern}")"#);
        let err = session.eval(&line).expect_err(&line);
        assert_eq!(err.rc(), 199, "{line}: {err}");
    }
    for pattern in [
        "(?<=o)bar",
        "(?<!x)bar",
        "(?>foo)",
        "(?#note)foo",
        r"bar\Z",
        r"\Qfoo\E",
    ] {
        for call in [
            format!(r#"regexm("foobar", "{pattern}")"#),
            format!(r#"ustrregexm("foobar", "{pattern}")"#),
            format!(r#"regexr("foobar", "{pattern}", "-")"#),
            format!(r#"ustrregexra("foobar", "{pattern}", "-")"#),
        ] {
            for line in [format!("display {call}"), format!("mata: {call}")] {
                let err = session.eval(&line).expect_err(&line);
                assert_eq!(err.rc(), 199, "{line}: {err}");
            }
        }
    }
    // Inline flags and Unicode classes work in do-file functions only.
    for pattern in [
        "foo(?i)BAR",
        "(?i:FOO)",
        "(?s)foo",
        r"\p{L}+",
        r"[\p{L}]",
        r"\x66",
        r"foo\h*",
    ] {
        let line = format!(r#"mata: ustrregexm("foobar", "{pattern}")"#);
        let err = session.eval(&line).expect_err(&line);
        assert_eq!(err.rc(), 199, "{line}: {err}");
    }
}
