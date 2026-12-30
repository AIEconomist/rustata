//! `tabulate, summarize()`: a table of means, standard deviations and frequencies.
//!
//! Most goldens hold what StataNow/SE 19.5 prints, line by line. One holds the return codes of the
//! options and names that it accepts or refuses.

use std::fmt::Write as _;

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::data_glue_fn_parity::{run, scalar_case};

const DATA: &str = r#"clear
set obs 40
gen g = 1 + mod(_n - 1, 3)
gen h = 1 + mod(_n, 2)
gen many = mod(_n, 7)
gen x = mod(_n * 7, 11)
gen part = x if g < 3
gen neg = -x * 12.3456
gen cost = x * 1234.5
format cost %12.2fc
gen w = 1 + mod(_n, 4) / 2
gen fw = mod(_n, 4)
gen str30 long_text = cond(g == 1, "a long value of a string", cond(g == 2, "short", ""))
gen gaps = g
replace gaps = .a in 3
gen day = mdy(1, g, 2020)
format day %td
gen thirds = g / 7
label variable x "Hours of work"
clonevar labeled = x
label variable labeled "A long label of a variable that takes much more than one line"
clonevar group = g
label variable group "Group of the person"
label define groups 1 "one" 2 "a label of twenty characters" 3 "third"
label values group groups
"#;

#[track_caller]
fn printed(id: &str, calls: &str) {
    printed_for(DATA, id, calls);
}

/// Both engines must print the same for `calls`.
#[track_caller]
pub(crate) fn printed_for(data: &str, id: &str, calls: &str) {
    let show = format!("{data}\nprogram show\nset linesize 80\n{calls}\nend\n");
    let case = DiffCase::new(id, "run show.do\nshow\n* @OBSERVE\n")
        .with_input_file("show.do", show.into_bytes())
        .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: Stata and Rustata must print the same: {err}"));
}

#[test]
fn tables_of_one_variable() {
    let calls = r#"
tabulate g, summarize(x)
tabulate group, summarize(labeled) nomean
tabulate group, sum(labeled) means nolabel
tabulate group, su(labeled) obs
tabulate g, s(neg) nofreq
tabulate g, sum(cost) nomeans nost
tabulate g, sum(x) nof obs
tabulate g [aw=w], sum(x)
tabulate g [aw=w], sum(x) noobs mean st
tabulate g [fw=fw], sum(x)
tabulate gaps if h == 1, sum(x) missing
tabulate gaps in 1/3, sum(x)
tabulate g, sum(part)
tabulate long_text, sum(x)
tabulate day, sum(x)
tabulate thirds, sum(x) freq
tabulate g if g > 9, sum(x)
tabulate g, sum(long_text)
tabulate g, sum(x) nomeans nostandard nofreq
"#;
    printed("tabulate_summarize_one", calls);
}

#[test]
fn tables_of_two_variables() {
    let calls = r#"
tabulate g h, summarize(x)
tabulate group h, summarize(labeled) nomean
tabulate h group, sum(labeled) mean
tabulate h group, sum(cost) nofreq nolabel
tabulate g h [aw=w], sum(x)
tabulate g h [fw=fw], sum(neg) mean
tabulate gaps h, sum(x) missing mean
tabulate g many, sum(x) mean
tabulate g many if many > 1, sum(x) nost
tabulate long_text many, sum(x) mean
tabulate h long_text, sum(x) mean
tabulate g g, sum(x) mean
tabulate h day, sum(x) mean
"#;
    printed("tabulate_summarize_two", calls);
}

/// A fractional or negative weight is an error only in a row that counts.
#[test]
fn weights_of_rows_that_do_not_count() {
    let calls = r#"
gen part_time = cond(_n == 3, 1.5, 2)
gen below = cond(_n == 3, -1.5, 2)
quietly gen late = x if _n != 3
tabulate gaps [fw=part_time], sum(x)
tabulate g gaps [iw=part_time], sum(x) mean
tabulate g [fw=part_time], sum(late)
tabulate g [fw=part_time], sum(long_text)
tabulate g [iw=below], sum(x)
tabulate g h [fw=below], sum(x)
tabulate g [fw=below], sum(x) missing
tabulate g if _n != 3 [fw=part_time], sum(x)
tabulate g [aw=part_time], sum(x)
capture tabulate gaps [fw=part_time], sum(x) missing
display _rc
capture tabulate g [fw=part_time], sum(x)
display _rc
capture tabulate g [fw=long_text], sum(long_text)
display _rc
capture tabulate g if g > 9 [aw=nosuch], sum(x)
display _rc
"#;
    printed("tabulate_summarize_weights", calls);
}

/// An empty cell adds nothing to a total, also if the mean of its column is infinite.
#[test]
fn tables_of_huge_values_and_of_nothing() {
    let calls = r#"
generate double huge = cond(h == 1, 1e155, 1)
generate double corner = cond(g == 1, 1, 3 * (h == 2) + (h == 1))
format neg %12,2fc
tabulate g h if g != 2 | h != 1, sum(huge) mean
tabulate g h if !(g == 2 & h == 1), sum(corner)
tabulate g, sum(neg)
tabulate g h, sum(neg) mean
tabulate g, sum(x) nomeans nostandard nofreq noobs
tabulate g, sum(x) nomeans nostandard nofreq obs
tabulate g h, sum(x) nomeans nostandard nofreq
tabulate g if g > 9, sum(x) nomeans nostandard nofreq
"#;
    printed("tabulate_summarize_huge", calls);
}

/// Every table of `tab1` and `tab2` starts with its own command, and all read the same `r()`.
#[test]
fn several_tables() {
    let calls = r#"
quietly summarize x
quietly tab1 g h if x > r(mean)
display r(N) " " r(r)
quietly summarize x
quietly tab2 g h gaps if x > r(mean) in 3/20, missing
display r(N) " " r(r) " " r(c)
quietly summarize x
tab1 g h if x  >  r(mean), summarize(x)
quietly summarize x
tab2 g h many if x > r(mean) in 3/l, summarize(x) mean
tab1 g h in -5/l [fw=fw], summarize(x)
quietly summarize fw
quietly tab1 g h [fw=r(max)]
display r(N) " " r(r)
quietly summarize fw
quietly tab1 g h [fw=cond(missing(r(N)), 2, r(N))] if x > 3
display r(N) " " r(r)
tab2 g h many, firstonly summarize(x) mean
"#;
    printed("tabulate_several_tables", calls);
}

#[test]
fn accepted_and_refused_words() {
    let of_x = "nom|nome|m|me|nos|nost|s|st|std|no|nof|f|frequency|o|noo|l|nol|mi|nomi|w|now|MEAN|\
                chi2|gen(q)|sum(neg)|mean nomean|obs noobs|mean nofreq|mean mean|nof nof|NOF|obs obs";
    let with_words = of_x.split('|');
    let with_words = with_words.map(|words| format!("tabulate g, sum(x) {words}"));
    let mut calls: Vec<String> = with_words.collect();
    calls.extend(
        [
            "tabulate g h many, sum(x)",
            "tabulate g, sum(x neg)",
            "tabulate g, sum(x*)",
            "tabulate g, sum(nosuch)",
            "tabulate g, sum(_all)",
            "tabulate nosuch, sum(x)",
            "tabulate g [pw=w], sum(x)",
            "tabulate g [fw=w], sum(x)",
            "tabulate g [aw=-w], sum(x)",
            "tabulate g if g > 9, sum(x)",
            "tabulate wide in 1/375, sum(h)",
            "tabulate wide in 1/376, sum(h)",
            "tabulate wide h in 1/376, sum(h)",
            "tabulate h wide in 1/376, sum(h)",
        ]
        .map(String::from),
    );
    let mut script = format!("{DATA}set obs 400\ngen wide = _n\nreplace h = 1 in 41/400\n");
    for (i, call) in calls.iter().enumerate() {
        let _ = write!(
            script,
            "count if x > 1\ncapture {call}\nscalar code{i} = _rc\nscalar kept{i} = r(N) < .\n"
        );
    }
    run(&scalar_case(
        "tabulate_summarize_words",
        2 * calls.len(),
        &script,
    ));
}
