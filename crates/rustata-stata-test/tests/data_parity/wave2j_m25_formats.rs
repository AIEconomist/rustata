//! Number and date formats, `abbrev()`, `strreverse()`, `tostring, format()`, and `outreg2` with
//! `e(p)` or `sideway stats()` against StataNow 19.5.
//!
//! Live runs take `outreg2` from `~/ado/plus`, or from the `ado/plus` folder named in
//! `RUSTATA_REFERENCE_PLUS_DIR`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// A case that prints `calls`, which run in a program after `setup`. Stata wraps lines at 80.
fn case(id: &str, setup: &str, calls: &str) -> DiffCase {
    let show = format!("{setup}\nprogram show\nset linesize 80\n{calls}\nend\n");
    DiffCase::new(
        format!("wave2j_m25_{id}"),
        "run show.do\nshow\n* @OBSERVE\n",
    )
    .with_input_file("show.do", show.into_bytes())
    .compare_stdout(true)
}

/// Both engines must print the same for `case`.
fn printed(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap_or_else(|err| {
        panic!(
            "{}: Stata and Rustata must print the same: {err}",
            case.case_id
        )
    });
}

/// `row FORMAT...` prints every value of `$values` in the formats, `|` between them.
const ROW: &str = r#"
program row
    foreach v of global values {
        local line
        foreach f of local 0 {
            local cell = string(`v', "`f'")
            local line `"`line'|`cell'"'
        }
        display `"`v'`line'"'
    }
end
"#;

#[test]
fn general_formats() {
    let setup = format!(
        "{ROW}\nglobal values 0 1 -1 12 999 1000 -1000 99999 123456 1234567 12345678 \
         -123456789 1234567890123 999999999999999 1000000000000000 9007199254740993 \
         1e20 .5 .3333333333333333 .05 .00012345 .000099999996 -.0000001234 1e-120 \
         9.5 99.96 999.96 999.99999 9999.995 1234.5678 -1234.5678 99999.95 123456.789 \
         999999.96 -1234567.891 12345678.9 123456789.0123 1.5e14 1.23456789e300 .1 2.675"
    );
    let calls = r#"
row %9.0g %9.0gc %8.0g %8.0gc %7.0gc %6.0gc
row %5.0g %5.0gc %4.0gc %3.0g %3.0gc %2.0gc
row %10.0gc %11.0gc %12.0gc %14.0gc
row %18.0g %18.0gc %20.0g
row %21.0g %24.0g
row %30.0g %40.0gc
row %9.3gc %12.6gc %14.12gc
"#;
    printed(case("general_formats", &setup, calls));
}

#[test]
fn fixed_and_exponential_formats() {
    let setup = format!(
        "{ROW}\nglobal values 0 1 -1 .5 1.5 2.5 -.0000428 .00000001 .125 .375 9.995 \
         99.5 999.95 -999.95 4345 -736.5 9999.999999 99999.9999999 999999.999999 \
         -9999999.99 9999999.99 99999999.4 123456789 -1234567.125 999999999.9999 \
         261296734402938.2 95924753547734592 34554780093069049856 1e30 1e-200 -1.5e150"
    );
    let calls = r#"
row %9.2f %4.2f %2.0f %8.0f %9.0f %9.7f
row %9.2fc %8.0fc %9.0fc %6.2fc %15.2fc
row %24.0fc %30.2fc %20.5f
row %30.20f %40.8fc
row %9.2e %8.1e %9.0e %12.5e %6.2e %12.0e
row %12.3e %25.18e %10,2f %09.2f
"#;
    printed(case("fixed_formats", &setup, calls));
}

/// Widths over 25, more than 19 digits, and exponents of two digits that become three.
#[test]
fn wide_formats_and_long_exponents() {
    let setup = format!(
        "{ROW}\nglobal values 0 .00002 -.000009999999 .000001 -2e-6 1e-10 1/3 123.456 1e15/7 \
         1e18 1.5e19 -1.5e20 1.5e21 1.5e22 1.5e23 1.5e24 9.96e-100 -9.996e-100 9.94e-100 \
         9.95e99 -9.995e99 9.94e99 1e-99 1e100"
    );
    let calls = r#"
row %25.4g %26.4g
row %30.4gc %30.10g
row %30.18gc %22.4g
row %23.4g %24.21g
row %27.4g %40.30g
row %9.2e %10.3e %8.1e %9.0g
row %9.2f %10.0gc %7.0g %9.4g
"#;
    printed(case("wide_formats", &setup, calls));
}

#[test]
fn years_before_1000() {
    let setup = r#"
set obs 7
gen double day = cond(_n < 4, mdy(8, 29, 0678) + (_n - 1) * 90000, mdy(1, 1, 100) + _n)
gen double clock = day * 86400000 + 3723000
gen week = -52 * 1655 + _n
gen month = -12 * 1667 + _n
gen quarter = -4 * 1625 + _n
gen half = -2 * 1650 + _n
gen year = 97 + _n
foreach v in day clock week month quarter half year {
    format `v' %t`=substr("`v'", 1, 1)'
}
"#;
    let calls = r#"
list day week month quarter half year
list clock in 1/4
foreach f in %td %-td %d %tdCCYY-NN-DD %tdMon_dd,_CCYY {
    display string(day[1], "`f'") "|" string(day[7], "`f'") "|" string(-800000, "`f'")
}
foreach v in 99 100 999 1000 9999 10000 {
    display string(`v', "%ty") "|" string((`v' - 1960) * 12, "%tm")
}
"#;
    printed(case("old_years", setup, calls));
}

#[test]
fn abbreviated_names() {
    let setup = r#"
set obs 6
gen income2010s = _n
gen total_population_1990b = _n / 2
gen x1234567890123 = 1
gen group_y2010s = _n > 3
"#;
    let calls = r#"
foreach s in total_income2020 z97z0751x income2010s 99999999999999 abcdefghijklmnop ///
    v123456789012345 L2.total_income2020 total.income2020 abcdefghijklmnopqrstuvwxy.z01 ///
    1b.group abcdef.b .abcdefghij1234 año_de_nacimiento2020 日本語テキスト変数12 " a b1 c d1 " {
    foreach widths in "0 5 6.5 7" "8 9 10" "12 14 28" {
        local line
        foreach n of local widths {
            local line `"`line'|`=abbrev("`s'", `n')'"'
        }
        display `"`line'|"'
    }
}
foreach s in 売上2020年 aa123日 1b.aaa12日 L.売日65月 {
    local line
    forvalues n = 5/10 {
        local line `"`line'|`=abbrev("`s'", `n')'"'
    }
    display `"`line'|"'
}
display abbrev("total_income2020", .) "|" abbrev("a" * 60, 40)
display abbrev("x" * 30 + "123", 50)
display strreverse("abc 12") "|" strreverse("") "|" ustrreverse("año 12") "|" reverse("ab")
display strreverse(strreverse("naïve")) "|" strreverse("a" * 40 + "b")
foreach call in strreverse(12) strreverse() ustrreverse(.) {
    capture display `call'
    display _rc
}
gen str back = strreverse(string(income2010s) + "x") if strreverse("ab") == "ba"
list
list, abbreviate(10)
ranksum income2010s, by(group_y2010s)
rename income2010s 売上2020年
list 売上2020年 in 1/2, abbreviate(7)
"#;
    printed(case("names", setup, calls));
}

#[test]
fn tostring_formats() {
    let setup = r#"
set obs 3
gen double z = 1234.567 * _n
gen year = 1990 + _n
gen byte month = _n * 4
"#;
    let calls = r#"
foreach f in `"%9.0gc"' `""%9.0gc""' `""%2.0f""' `" "%9.2f" "' `""""' `""%td""' {
    tostring z, gen(q) force format(`f')
    list q in 1/2, clean
    drop q
}
tostring z, gen(q) format(`"%9.3f"')
tostring z, gen(r) format("%2.0f")
tostring month, gen(m) format("%02.0f")
tostring year month, replace format("%2.0f")
list year month m
foreach f in `""9.2f""' `"9.2f"' `""%9s""' {
    capture tostring z, gen(q2) force format(`f')
    display _rc
}
capture tostring z, gen(q2) force format("%9.2f") usedisplayformat
display _rc
tostring z, replace force
"#;
    printed(case("tostring", setup, calls));
}

/// A small table of cars, `tab2 NAME ...` to run `outreg2 ... using NAME` and print its table with
/// `|` for the tabs, and `results NAME VALUE ...` to post an estimate with these scalars.
const CARS: &str = r#"
set obs 60
gen weight = 2000 + mod(_n * 37, 23) * 100
gen length = 150 + mod(_n * 11, 17) * 5
gen mpg = 45 - weight / 150 + mod(_n * 7, 5) - 2 + (length - 190) / 40
gen byte foreign = mpg + mod(_n, 7) > 26
gen byte class = 1 + mod(_n, 3) + (mpg > 27)
label variable weight "Weight (lbs.)"
label variable mpg "Mileage"
program tab2
    gettoken name 0 : 0
    capture outreg2 `0'
    display "`name': " _rc
    if _rc == 0 {
        file open f using `name'.txt, read text
        file read f line
        while r(eof) == 0 {
            display subinstr(`"`line'"', char(9), "|", .)
            file read f line
        }
        file close f
    }
end
program results, eclass
    tempname b V
    matrix `b' = 1.5
    matrix `V' = .25
    matrix colnames `b' = weight
    matrix colnames `V' = weight
    matrix rownames `V' = weight
    ereturn post `b' `V', obs(30)
    while "`1'" != "" {
        ereturn scalar `1' = `2'
        macro shift 2
    }
    ereturn local cmd "results"
end
"#;

fn outreg2(id: &str, calls: &str) {
    let case = case(id, CARS, calls).with_reference_ssc_packages(["outreg2"]);
    printed(match std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        Some(dir) => case.with_reference_plus_dir(dir),
        None => case,
    });
}

#[test]
fn outreg2_computed_p() {
    let calls = r#"
quietly regress mpg weight length
tab2 t1 using t1, replace addstat(F, e(F), Prob > F, e(p))
tab2 t2 using t2, replace addstat(Prob > F, e(p), RMSE, e(rmse)) adec(3) nocons
tab2 t3 using t3, replace addstat("P", "e(p)", "N", "e(N)") nocons
tab2 t4 using t4, replace e(p rmse) nocons
tab2 t5 using t5, replace addstat(P, 1-e(p)) nocons
tab2 t6 using t6, replace e(all) nocons
estimates store m1
quietly probit foreign mpg
estimates store m2
tab2 t7 [m1 m2] using t7, replace addstat(P, e(p)) nocons
tab2 t8 [m1 m2] using t8, replace e(p) nocons
local n 10
foreach e in "F 3.5 df_m 2 df_r 20" "chi2 7 df_m 2" "F 3.5 chi2 9 df_m 2" ///
    "F 3.5 chi2 9 df_m 2 df_r 20" "F 3.5" "F . df_m 2 df_r 20" "F 3 df_m 0 df_r 20" "p .2 F 9" {
    results `e'
    display "== `e'"
    foreach o in "addstat(P, e(p))" "addstat(P, e(p)) adec(2)" "e(p)" {
        local ++n
        tab2 t`n' using t`n', replace `o' nor2 noobs nonotes nodepvar
    }
    display "p after it: " e(p)
}
"#;
    outreg2("outreg2_e_p", calls);
}

#[test]
fn outreg2_sideway_stats_lists() {
    let calls = r#"
quietly regress mpg weight length
estimates store m1
tab2 s1 using s1, replace sideway stats(coef se pval)
tab2 s2 using s2, replace sideway stats(coef se tstat pval) noparen dec(3) label
tab2 s3 using s3, replace sideway stats(coef pval ci) bracket noaster nocons
tab2 s4 using s4, replace sideway stats(pval se coef) ctitle(A, B) addstat(P, e(p))
tab2 s5 using s5, replace sideway stats(tstat) nonotes
tab2 s6 using s6, replace sideway stats(coef ci_low ci_high) nodepvar
quietly probit foreign mpg
estimates store m2
tab2 s7 [m1 m2] using s7, replace sideway stats(coef se pval) nor2
tab2 s1 using s1, append sideway stats(coef se pval)
quietly ologit class mpg
tab2 s9 using s9, replace sideway stats(coef se tstat)
quietly heckman mpg weight, select(foreign = length) twostep
tab2 s10 using s10, replace sideway stats(coef se pval)
"#;
    outreg2("outreg2_sideway_stats", calls);
}

/// `/lnsigma` and the like belong to no equation: every column of the result brings its own.
#[test]
fn outreg2_sideway_ancillary_rows() {
    let calls = r#"
quietly tobit mpg weight, ll(18)
estimates store m1
tab2 a1 using a1, replace sideway onecol stats(coef se tstat)
tab2 a2 using a2, replace sideway onecol stats(coef se tstat pval) label dec(3)
tab2 a3 using a3, replace sideway onecol stats(coef se)
quietly truncreg mpg weight length, ll(15)
estimates store m2
tab2 a1 using a1, append sideway onecol stats(coef se tstat)
tab2 a5 [m1 m2] using a5, replace sideway onecol stats(coef pval ci)
quietly regress mpg weight length
estimates store m3
tab2 a6 [m3 m1] using a6, replace sideway onecol stats(coef se pval)
tab2 a1 using a1, append sideway onecol stats(coef se tstat)
"#;
    outreg2("outreg2_sideway_ancillary", calls);
}
