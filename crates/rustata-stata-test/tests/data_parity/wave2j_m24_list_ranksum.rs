//! `list`, exact `ranksum` and the weekday functions against StataNow 19.5.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Both engines must print the same for `calls`, which run in a program after `setup`, so that the
/// recorded text is only what they print.
fn printed(id: &str, setup: &str, calls: &str) {
    let show = format!("{setup}\nprogram show\nset linesize 80\n{calls}\nend\n");
    let case = DiffCase::new(
        format!("wave2j_m24_{id}"),
        "run show.do\nshow\n* @OBSERVE\n",
    )
    .with_input_file("show.do", show.into_bytes())
    .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: Stata and Rustata must print the same: {err}"));
}

/// Fourteen people with labeled, extended-missing, date, string and wide variables.
const PEOPLE: &str = r#"
clear all
set obs 14
gen byte answer = mod(_n, 4) + 1
label define yn 1 "No" 2 "Unsure" 3 "Yes, definitely so" .a "refused" 7 "  seven "
label values answer yn
replace answer = cond(_n == 5, ., cond(_n == 6, .a, cond(_n == 7, .b, cond(_n == 8, 7, .z)))) in 5/9
gen int year = 1990 + _n
gen double income = (_n - 3) * 1234.5678
format income %12.2fc
gen date = mdy(1, 1, 2020) + _n * 40
format date %td
gen str6 id = substr("abcdefghij", 1, mod(_n, 7))
format id %-9s
gen str40 remark = "The quick brown fox " + string(_n) + " jumps"
gen byte group = ceil(_n / 4)
gen averyveryverylongname = _n / 3
gen byte one = 1
label define one 1 "one label"
label values one one
gen str12 city = word("東京 Zürich Oslo", mod(_n, 3) + 1)
gen byte region_code_2020 = mod(_n, 3) + 1
label define region 1 "Northern coast" 2 "東京都の西" 3 "  mid"
label values region_code_2020 region
format region_code_2020 %8.0g
gen x12345678901234 = _n
char income[varname] "Income in dollars"
"#;

#[test]
fn list_tables() {
    let calls = r#"
list answer year
list answer year in 1/12, nolabel separator(4)
list answer year if year > 1997, noobs nodotz sep(0)
list answer averyveryverylongname in 5/9, table abbreviate(12) divider
list id city income date in 1/3, clean
list id city income date in 1/3, clean noobs
list group year in 3/11, sepby(group)
list group year in 3/11, ds sepby(group) noheader
list remark answer in 1/3, string(9) header(2)
list averyveryverylongname date in 1/2, fast
list income averyveryverylongname in 1/2, subvarname ab(9)
list answer year income in 1/4, mean sum(income) N labvar(answer)
list answer income in 1/4, sum N(answer)
list one group id in 1/3, constant
list one year in 1/2, constant(one) t
list remark id city one in 1/2, linesize(60) table
list region_code_2020 x12345678901234 in 1/4, compress
list region_code_2020 x12345678901234 in 1/4, mean abbreviate(6)
list region_code_2020 in 1/2, abbreviate(5) string(3)
list region_code_2020 averyveryverylongname in 1/2, compress noheader display
list year in 1/6, ds
list if year < 0
sort group
quietly tsset year
list year L.answer D.income F2.year in 1/3
list L(0/1).income in 2/3, clean
quietly summarize year
quietly list
di r(N)
"#;
    printed("list_tables", PEOPLE, calls);
}

#[test]
fn list_records_and_refusals() {
    let calls = r#"
list in 5/6
list year answer remark income date id group in 2/3, noobs
list year answer in 1/2, display
list year answer remark averyveryverylongname income in 1/2, linesize(50) header
list year answer remark income date id in 1/2, notable noheader nolabel
list year remark income date answer in 1/2, mean labvar(remark) linesize(40) compress
local n 0
foreach options in "clean display" "table display" "notable display" "fast compress" "sep(2) sepby(year)" {
capture list year, `options'
di _rc _continue
}
foreach options in "cle" "header(x)" "ab(0)" "linesize(29)" "sep(-1)" "nolabel nolabel" "Clean" "foo" "ab" {
capture list year, `options'
di " " _rc _continue
}
foreach options in "mean(answer)" "labvar(answer)" "constant(year)" "nocompress fast" "sepby(nosuch)" "t" "di" "noo" "nol" "comp" {
capture list year in 1/2, `options'
di " " _rc _continue
}
capture list id in 1/2, sum(id)
di " " _rc
"#;
    printed("list_records", PEOPLE, calls);
}

#[test]
fn ranksum_exact() {
    let setup = r#"
clear all
set obs 1001
gen byte sex = mod(_n, 3) == 0
label define sex 0 "Men, all of them" 1 "女性の回答者"
label values sex sex
gen double y = mod(_n * 7919, 1009)
gen score = cond(sex, 4, 3) + mod(_n * 5, 4) + (_n == 9) * 2.5
gen str2 arm = cond(mod(_n, 5) < 2, "Rx", "C") if _n != 4
gen byte same = 3
gen byte three = mod(_n, 3)
replace y = . in 7
"#;
    let calls = r#"
ranksum y in 1/12, by(sex)
ranksum score in 1/25, by(sex) porder
ranksum score in 1/6, by(arm) exact
ranksum y in 1/202, by(sex)
ranksum y in 1/40, by(arm) noexact
ranksum same in 1/5, by(sex) porder
foreach cut in 3 4 5 8 13 24 200 {
foreach by in sex arm {
quietly ranksum score in 1/`cut', by(`by') porder
di r(N_1) " " r(sum_obs) " " %12.0g r(Var_a) " " %11.0g r(z) " " %10.0g r(p)
di "  " %11.0g r(p_exact) " " %11.0g r(p_l_exact) " " %11.0g r(p_u_exact) " " r(porder) " " r(group1)
}
}
quietly ranksum y in 1/230, by(sex) exact
di %10.0g r(p_exact) " " %10.0g r(p_l_exact) " " %10.0g r(p_u_exact)
quietly ranksum y in 1/230, by(sex)
di r(p_exact) " " %10.0g r(p)
foreach call in "y, by(three)" "y in 1, by(sex)" "y if y > 2000, by(sex)" "arm, by(sex)" "y y, by(sex)" "y" {
capture ranksum `call'
di _rc " " r(N) " " _continue
}
quietly set obs 1100
quietly replace sex = mod(_n, 2)
quietly replace y = _n
foreach options in "exact" "exact exact" "ex" "porder(1)" "foo" "noexact" {
capture ranksum y, by(sex) `options'
di _rc " " _continue
}
di ""
"#;
    printed("ranksum", setup, calls);
}

#[test]
fn weekdays_leap_second_differences_and_period_texts() {
    // Days with and without a fraction, both ends of the calendar, the leap second of 2016.
    let setup = r#"
clear all
input double(a b k)
0 78796800000 0
3.7 1798848025000.5 5
-3.7 1798848026000.25 6.9
21960 1798848026999 3
21963.25 1798848027000 1
2936542.5 1798848087000.75 5
2936549 253717920000000 5
-679350 -58695840000000 6
-679343.5 1656637224000.5 5
2 1451696423000 7
12.5 78883203000 -.5
. 1 2
4 . .
end
gen double c = cond(mod(_n, 2), b[_N - _n + 1], b + 86400000 * _n)
gen double y = 1900 + a
gen str12 t = word("2020w5 5_2020 2020h2 20h1 2020 99w52 1999w53", mod(_n, 7) + 1)
replace t = subinstr(t, "_", " ", .)
gen double v = .
mata: a = st_data(., "a"); b = st_data(., "b"); y = st_data(., "y"); c = st_data(., "c"); k = st_data(., "k"); t = st_sdata(., "t")
"#;
    let calls = r#"
foreach call in "nextdow(a, k)" "previousdow(a, k)" "dayssincedow(a, k)" "daysuntildow(a, k)" "nextweekday(a, 2)" "previousweekday(a, 2)" "dayssinceweekday(a, 1)" "daysuntilweekday(a, 1)" "firstdowofmonth(a, 2020, k)" "lastdowofmonth(a, 2020, k)" "firstweekdayofmonth(2, y, 3)" "lastweekdayofmonth(2, y, 3)" {
showcall "`call'"
}
foreach day in Mo sunday " TUE " "Thurs" m "" mondays 3 {
showcall `"nextdow(a, "`day'")"'
showcall `"lastdowofmonth(k, 2021, "`day'")"'
}
showcall `"Clockdiff(b, c, "year")"'
foreach unit in d hour m s ms {
showcall `"Clockdiff(b, c, "`unit'")"'
showcall `"Clockdiff_frac(b, c, "`unit'")"'
}
foreach mask in YW WY 20YW YH 20YH Y YM {
showcall `"weekly(t, "`mask'")"'
showcall `"halfyearly(t, "`mask'", 2050)"'
showcall `"yearly(t, "`mask'", .)"'
}
foreach time in "31dec2016 23:59:60" "31dec2016 23:59:60.5" "31dec2015 23:59:60" "23:59:60" "31dec16 1:2:3 pm" {
showcall `"Clock("`time'", "DMYhms")"'
showcall `"Clock("`time'", "DMYhms", 2050)"'
showcall `"Clock("`time'", "DMYhms", .)"'
}
di (now() > 2.1e12) (today() == dofc(now())) (today() == date(c(current_date), "DMY"))
foreach call in "now(1)" "nextdow(1)" "nextdow(1, 2, 3)" `"nextdow("a", 2)"' "Clockdiff(1, 2)" "Clockdiff(1, 2, 3)" "weekly(2020, 1)" {
capture di `call'
di _rc " " _continue
}
di ""
end
program showcall
quietly replace v = `1'
di `"`1'"' _continue
mata: printf(" %f\n", sum((`1' :!= st_data(., "v"))[., 1]))
forvalues i = 1(4)13 {
di %18.0g v[`i'] " " %18.0g v[`i' + 1] " " %18.0g v[`i' + 2] " " %18.0g v[`i' + 3]
}
"#;
    printed("weekdays", setup, calls);
}
