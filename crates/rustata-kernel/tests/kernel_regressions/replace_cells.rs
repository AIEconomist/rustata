//! `replace` in a few rows of a variable: the rows that change, and the undo after an error.

use rustata_kernel::session::StataSession;

/// 40 rows, so that `in 1/4` is a small part of them and `in 1/30` a large one.
const DATA: &str = r#"clear
quietly set obs 40
gen byte b = _n
gen str2 s = "s" + string(mod(_n, 7))
gen strL t = "text " + string(_n)
format s %-5s
sort b
"#;

fn session(script: &str) -> StataSession {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(DATA).expect("data");
    session.run_script(script).expect(script);
    session
}

/// The third changed row stops the command. Before it, one value fits the variable and one makes
/// it wider: nothing of that may stay.
#[test]
fn an_error_in_a_later_row_restores_values_type_format_and_sort_order() {
    let before = session("");
    for (var, fits, wider) in [
        ("b", "5", "1000"),
        ("s", "\"z\"", "\"a longer text\""),
        ("t", "\"\"", "\"another text\""),
    ] {
        for rows in ["in 1/4", "in 1/30", "if b < 5", "if b < 5 & s != \"\""] {
            let stops = if var == "b" { "\"text\"" } else { "7" };
            let after = session(&format!(
                "capture replace {var} = cond(_n == 1, {fits}, cond(_n == 2, {wider}, {stops})) {rows}
                 assert _rc == 109"
            ));
            assert_eq!(before.dataset(), after.dataset(), "{var} {rows}");
            assert_eq!(
                before.dataset().sort_keys(),
                after.dataset().sort_keys(),
                "{var} {rows}"
            );
        }
    }
}

#[test]
fn a_loop_over_the_rows_of_a_long_text_changes_each_row_once() {
    session(
        r#"
forvalues i = 1/40 {
    replace t = t + "/" + string(`i') in `i'
    replace t = t[_n-1] + "|" + t in `i' if mod(`i', 10) == 0
}
assert t == "text " + string(b) + "/" + string(b) if mod(b, 10)
assert t == "text " + string(b - 1) + "/" + string(b - 1) + "|text " + string(b) + "/" + string(b) if mod(b, 10) == 0
replace t = "" in 3
replace t = "x" * 3000 if b == 4
assert t[3] == "" & strlen(t[4]) == 3000 & t[5] == "text 5/5"
"#,
    );
}
