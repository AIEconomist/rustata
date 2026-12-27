//! Date and clock functions against StataNow 19.5, in expressions and in Mata.

use rustata_stata_test::{
    DiffCase, GoldenStore, run_case_from_env, run_workflow_from_env, scalar_key,
};

/// Evaluate every line of `calls` for each row of `rows` (the variables `vars`), in an expression
/// and in Mata. The data in the end have one row for each call: its text and all its values as
/// `%21x`, because a tolerance would hide whole seconds. `differ` counts the values where Mata and
/// the expression disagree.
fn check(id: &str, vars: &str, rows: &str, calls: &str) {
    let mut script = format!(
        "clear all\ninput double({vars})\n{}\nend\ngenerate double v = .\nmata:\n\
         differ = 0\nseen = J(0, 2, \"\")\n",
        rows.replace(';', "\n")
    );
    for name in vars.split(' ') {
        script += &format!("{name} = st_data(., \"{name}\")\n");
    }
    script += "end\n";
    for call in calls.lines().map(str::trim) {
        // Stata's `mdyhms()` repeats the column when the seconds are a column.
        script += &format!(
            "quietly replace v = {call}\ngenerate str21 t = string(v, \"%21x\")\nmata:\n\
             differ = differ + sum(({call})[., 1] :!= st_data(., \"v\"))\n\
             seen = seen \\ (`\"{call}\"', invtokens(st_sdata(., \"t\")'))\nend\ndrop t\n"
        );
    }
    script += "clear\nmata:\nst_numscalar(\"differ\", differ)\nst_addobs(rows(seen))\n\
        (void) st_addvar(\"str80\", \"call\")\n(void) st_addvar(\"str1800\", \"values\")\n\
        st_sstore(., (\"call\", \"values\"), seen)\nend\n* @OBSERVE\n";
    let case = DiffCase::new(format!("wave2j_m23_dates_{id}"), script)
        .multi_checkpoint(true)
        .compare_dataset(true)
        .require_scalars([scalar_key::scalar("differ")]);
    let run = run_workflow_from_env(&case, &GoldenStore::workspace_default());
    run.unwrap();
}

/// `call` once for each word of `words`, in place of `@`.
fn each(call: &str, words: &str) -> String {
    let one = |word| call.replace('@', word) + "\n";
    words.split(' ').map(one).collect()
}

/// `%tc` and `%tC` values: before 1960, at both ends of the calendar, around the leap seconds of
/// June 1972 and December 2016, with fractions, and missing.
const CLOCKS: &str = "0;1.9;-0.5;-1;1281;2001;30673;44708009848989;3723004.75;1500000000000;\
    -58695840000000;-58695840000001;253717919999999;253717920000000;253717920026999;253717920027000;394415999999;394416000000;\
    394416000500;394416000999;394416001000;1798847999999;1798848000000;1798848026000;\
    1798848026999.5;1798848027000;1e300;.;.b";

#[test]
fn parts_of_clock_values() {
    let one = "dofc dofC hh mm ss hhC mmC ssC Cofc cofC isleapsecond hours minutes seconds \
        msofhours msofminutes msofseconds";
    let units = "year mon d H minute S ms";
    let calls = each("@(a)", one)
        + &each("clockpart(a, \"@\")", units)
        + &each("Clockpart(a, \"@\")", units)
        + &each("clockpart(a, \" @ \")", "Millisecond m years");
    check("clock_parts", "a", CLOCKS, &calls);
}

#[test]
fn days_periods_and_years() {
    let rows = "0;0.5;-0.5;59;60;365;366;20000;-679350;-679350.5;-138040;2936549;2936549.5;2936550;\
        99;100.5;1000;1582;1583;1584;1900.9;2000;2004;9996;9999;9999.5;10000;-1;51;52;-53;-3720;\
        -3721;16079;16080;-96720;-96721;418079;418080;1e300;.;.z";
    let one = "doy halfyear hofd dofw dofh dofy isleapyear nextleapyear previousleapyear cofd Cofd \
        daysinmonth firstdayofmonth lastdayofmonth year month day dow week quarter mofd qofd yofd \
        dofm dofq";
    let calls = each("@(a)", one)
        + &each("datepart(a, \"@\")", "y month m DAY hour")
        // `mdy()` keeps to the calendar, outside which Stata's `wofd()` gives garbage.
        + "wofd(mdy(month(a), day(a), year(a)))";
    check("days", "a", rows, &calls);
}

#[test]
fn values_from_their_parts() {
    // Day, hour, minute, second. Day 4564 (30 June 1972) ends with a leap second, day 4565 does not.
    let rows = "0 1 2 3;4564 23 59 59.999;4564 23 59 60;4564.5 23.5 59.5 60.999;4564 23 59 61;\
        4564 22 59 60;4565 23 59 60;20819 23 59 60.25;20820 0 0 0;-0.5 0 0 1.001;1 24 0 0;1 0 60 0;\
        1 -0.5 0 0;1 0 0 -0.0001;-679350 0 0 0;-679350.5 0 0 0;2936549 23 59 59.999;\
        2936549.5 0 0 0;20000 7 8 1.2345;20000 7 8 59.9999;20000 .a 8 9;20000 7 8 .";
    let calls = "hms(b, c, d)\nChms(b, c, d)\ndhms(a, b, c, d)\nCdhms(a, b, c, d)\n\
        mdyhms(month(a), day(a), year(a), b, c, d)\nCmdyhms(month(a), day(a), year(a), b, c, d)";
    check("builders", "a b c d", rows, calls);
    let rows = "2000 0 5;2000 1 5;2000.5 1.5 60;1972.5 2 59.9;1900 4 0;1977 6 -1;1980 12.9 1;\
        999 2 0;1000 1 0;999.9 1 0;9999 2 0;9999 52 0;10000 1 0;1995 52 0;1995 52.5 0;1995 53 0;\
        100 6 0;99 6 0;-1 1 0;. 1 0;2004 .b 0";
    let calls = "yw(y, n)\nym(y, n)\nyq(y, n)\nyh(y, n)\ndmy(29, 2, y)\ndmy(n, 6, y)\nmdy(n, 30, y)\n\
        mdyhms(2, 29, y, 23.9, 59, s)\nCmdyhms(6.5, 30.5, y, 23, 59, s)";
    check("periods", "y n s", rows, calls);
    // Seconds since midnight in parts, as in an event log: `mod()` leaves them a little below or
    // above the decimal value. The last rows are one to three steps below a whole second.
    let rows = "430.07 60;3661.001 60.001;86399.999 60.00099999999999;40146.987 60.07;\
        5025.6 60.06999999999999;32767.123 60.12;75599.5 60.119999999999976;119.998 60.5;\
        12345.678 60.499999999999986;66113.018 60.678;59.001 60.67799999999999;\
        179.049 60.98;48.999 60.97999999999998;7199.999 60.999;\
        0.999999999999999 60.99899999999999;1.9999999999999998 60.99899999999998;\
        2.999999999999999 60.99999999999999;48.99999999999999 60.99999999999998;\
        47.99999999999998 60.99999999999997;59.99999999999999 59.999;59.99999999999998 61;\
        59.99999999999997 60.018;50400.36 60.049;28800.064 60.36;71999.512 60.512";
    let calls = "Chms(floor(z/3600), floor(mod(z, 3600)/60), mod(z, 60))\n\
        hms(floor(z/3600), floor(mod(z, 3600)/60), mod(z, 60))\n\
        Cdhms(21915, floor(z/3600), floor(mod(z, 3600)/60), mod(z, 60))\n\
        Cmdyhms(6, 30, 1972, 23, 59, mod(z, 60))\nCdhms(4564, 23, 59, w)\n\
        dofC(Cdhms(4564, 23, 59, w))\nCdhms(2936549, 23, 59, mod(z, 60))\n\
        dhms(4564, 23, 59, mod(z, 60))";
    check("seconds", "z w", rows, calls);
}

#[test]
fn ages_and_differences() {
    // 59 is 29 February 1960; 424 and 425 are 28 February and 1 March 1961.
    let rows = "59 423;59 424;59 425;59 1519;59 1520;425 59;59 -1402;-1402 59;30 58;30 59;30 60;\
        395 423;395 424;395 425;90 120;90 121;89.9 60.2;59.9 59;59 59.9;59.5 59.5;\
        -0.5 0;59.5 800.25;800.25 59.5;13271 13271.5;10000 20000;20000 10000;\
        -138305 60000;59 -138640;-678985 -678985;-678986 0;2936184 2936184;2936184 2936185;\
        -679350 2936549;0 1e12;59 .;.a 59";
    let calls = each(
        "age(a, b@)",
        " ,\"28feb\" ,\"01mar\" ,\"Feb_28\" ,\"1mar\" ,\"29feb\"",
    )
    .replace('_', " ")
        + &each("age_frac(a, b@)", " ,\"28feb\"")
        + &each("nextbirthday(a, b@)", " ,\"28feb\"")
        + &each("previousbirthday(a, b@)", " ,\"28feb\"")
        + &each("birthday(a, year(b)@)", " ,\"28feb\"")
        + &each("birthday(a, @)", "99 100 1961.9 9999 9999.5")
        + &each("datediff(a, b, \"@\")", "day MONTH year mon y years hour")
        + &each("datediff_frac(a, b, \"@\")", "d m Year")
        + &each("clockdiff(1e8*a, 1e9*b, \"@\")", "d hour m min s ms month")
        + &each("clockdiff_frac(1e8*a, 1e9*b, \"@\")", "day h m s ms");
    check("ages", "a b", rows, &calls);
}

/// The leap-day text after a unit, wrong arguments, names in the wrong case, and shapes in Mata.
#[test]
fn return_codes_and_shapes() {
    let expressions = "dofc();dofc(1, 2);dofc(\"a\");clockpart(1);clockpart(1, 2);\
        clockpart(\"a\", \"year\");datediff(1, 2);datediff(1, 2, 3);datediff(1, 2, \"d\", 1);\
        datediff(59, 424, \"m\", \"28feb\");datediff(59, 424, \"m\", \"01mar\");\
        datediff(59, 424, \"m\", \"x\");datediff_frac(59, 440, \"y\", \"28feb\");age(1);age(1, 2, 3);\
        birthday(1, 2, \"28feb\", 4);mdyhms(1, 2, 2003, 4, 5);hms(1, 2, \"3\");\
        Clock(\"30jun1972 23:59:59\", \"DMYhms\");Clock(\"1jul1972\", \"DMY\");Clock(\"x\", \"DMY\");\
        dofC(Clock(\"1jan2020 00:00\", \"DMYhm\"));dofc(clock(\"1jan2020 00:00\", \"DMYhm\"))";
    let mut script = "clear all\n".to_string();
    for call in expressions.split(';') {
        script += &format!(
            "scalar x = -1\ncapture scalar x = {call}\nmatrix codes = nullmat(codes) \\ (_rc, x)\n"
        );
    }
    let mata = "dofC();hh(\"a\");hh(1i);clockpart(1, 2);datediff(1, 2, 3);age((1, 2), (3, 4, 5));\
        age((59, 60), J(1, 0, .));rows(isleapyear(J(0, 3, .)));cols(isleapyear(J(0, 3, .)));\
        sum(age((59 \\ 60), (424, 425, 800)));sum(datediff(59, (425, 800), (\"y\", \"d\")));\
        rowsum(clockpart(1e12, (\"year\", \"day\")));sum(dhms(1, (2 \\ 3), (4, 5), 6));\
        rows(msofhours((1, 2 \\ 3, 4)))";
    for call in mata.split(';') {
        script += &format!(
            "scalar x = -1\ncapture mata: st_numscalar(\"x\", {call})\n\
             matrix mata = nullmat(mata) \\ (_rc, x)\n"
        );
    }
    // Stata knows these names in one spelling only.
    script += "capture display DOFC(1)\nscalar upper = _rc != 0\n\
        capture display Hh(1)\nscalar mixed = _rc != 0\n";
    let case = DiffCase::new("wave2j_m23_dates_codes", script)
        .require_matrices(["codes", "mata"])
        .require_scalars(["upper", "mixed"].map(scalar_key::scalar));
    run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap();
}

/// The steps after `import spss` or `import excel`: days, hours and weeks from date-times.
#[test]
fn a_dataset_of_visits() {
    let script = r#"
clear all
set obs 40
generate double start = clock("28feb2019 21:15:30", "DMYhms") + 9.5*3600000*(_n - 1) in 1/36
format start %tc
generate long day = dofc(start)
format day %td
generate byte night = hh(start) >= 22 | hh(start) < 6 if !missing(start)
generate week = wofd(dofc(start))
format week %tw
generate double back = dhms(day, hh(start), mm(start), ss(start))
bysort day (start): generate gap = hours(start - start[_n-1])
egen last = max(doy(day)), by(week)
generate str part = string(clockpart(start, "hour")) + ":" + string(clockpart(start, "min"))
count if dofc(start) == td(2mar2019) & mm(start) > 14
scalar visits = r(N)
summarize gap if inrange(start, cofd(td(3mar2019)), cofd(td(8mar2019)))
scalar gap = r(mean)
local age = age(td(29feb1996), td(28feb2019))
scalar age = `age' + `=halfyear(td(1jul2019))'/10
* @OBSERVE
collapse (count) visits = start (max) latest = start, by(week night)
* @OBSERVE
"#;
    let case = DiffCase::new("wave2j_m23_dates_visits", script)
        .multi_checkpoint(true)
        .compare_dataset(true)
        .require_scalars(["visits", "gap", "age"].map(scalar_key::scalar));
    run_workflow_from_env(&case, &GoldenStore::workspace_default()).unwrap();
}
