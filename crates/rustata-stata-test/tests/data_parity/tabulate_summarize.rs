//! `tabulate, summarize()`: a table of means, standard deviations and frequencies.
//!
//! Two goldens hold what StataNow/SE 19.5 prints, line by line. The third holds the return codes of
//! the options and names that it accepts or refuses.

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

/// Both engines must print the same for `calls`.
#[track_caller]
fn printed(id: &str, calls: &str) {
    let show = format!("{DATA}\nprogram show\nset linesize 80\n{calls}\nend\n");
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

#[test]
fn accepted_and_refused_words() {
    let of_x = "nom|nome|m|me|nos|nost|s|st|std|no|nof|f|frequency|o|noo|l|nol|mi|nomi|w|now|MEAN|\
                chi2|gen(q)|sum(neg)|mean nomean|obs noobs|mean nofreq";
    let with_words = of_x.split('|');
    let with_words = with_words.map(|words| format!("tabulate g, sum(x) {words}"));
    let mut calls: Vec<String> = with_words.collect();
    calls.extend(
        [
            "tabulate g h many, sum(x)",
            "tabulate g, sum(x neg)",
            "tabulate g, sum(x*)",
            "tabulate g, sum(nosuch)",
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
