//! `local`, `scalar`, `if`, `else` and `while` within loops whose macros change their kind from pass
//! to pass: numbers, signs, missing values, names, expressions, text and nothing at all.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Compares the text of every value that `script` posts.
fn check(case_id: &str, script: String) {
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

/// What the macros hold on each pass.
const CONTENTS: &str = r#"local contents `" "3" "3" "3" "3" "3" "-3" "-.5" ".25" "1.5e-07" "." ".b" "-." "1 + 2" "2 * (3 - 1)" "zed" "_N" "zed" "if" "in" "e" "1e" "" "(4)" "3" "-3" "007" "123456789012345678" "3 4" "-(2)" "zed[2]" "3""'"#;

#[test]
fn expressions_with_macros_of_every_kind() {
    let script = format!(
        r#"clear
set obs 3
generate zed = _n * 10
{CONTENTS}
tempname out
tempfile posted
postfile `out' str40 (x plain power negative call text scalar) int (rc1 rc2 rc3 rc4 rc5 rc6) using `posted'
foreach x of local contents {{
    foreach name in plain power negative call text {{
        local `name' "none"
    }}
    scalar s = -1
    capture local plain = `x' + 1
    local rc1 = _rc
    capture local power = -`x'^2
    local rc2 = _rc
    capture local negative = 2 - `x' * 3
    local rc3 = _rc
    capture local call = min(`x', 7) + cond(`x' > 2, 100, 200)
    local rc4 = _rc
    capture local text = "`x'" == "3" | "a `x'" == "a zed"
    local rc5 = _rc
    local rc6 = 0
    if !inlist("`x'", "if", "in", "") {{
        capture scalar s = `x' / 4
        local rc6 = _rc
    }}
    local s = string(s, "%21x")
    post `out' ("`x'") ("`plain'") ("`power'") ("`negative'") ("`call'") ("`text'") ("`s'") (`rc1') (`rc2') (`rc3') (`rc4') (`rc5') (`rc6')
}}
postclose `out'
use `posted', clear
* @OBSERVE
"#
    );
    check("loop_lines_expressions_with_macros_of_every_kind", script);
}

#[test]
fn conditions_with_macros_of_every_kind() {
    let script = format!(
        r#"clear
set obs 3
generate zed = _n * 10
{CONTENTS}
tempname out
tempfile posted
postfile `out' str40 (x way word) int (rc turns) using `posted'
foreach x of local contents {{
    * An invalid condition in front of a block ends the program, also under `capture'.
    if inlist("`x'", "if", "in", "e", "1e", "", "3 4") continue
    local way "none"
    local word "none"
    local turns 0
    capture {{
        if `x' > 2 {{
            local way "more"
        }}
        else if `x' == -3 {{
            local way "minus three"
        }}
        else {{
            local way "less"
        }}
    }}
    local rc = _rc
    if "`x'" == "zed" {{
        local word "name"
    }}
    else if "`x'" == "" {{
        local word "nothing"
    }}
    else if strpos("`x'", "-") {{
        local word "minus"
    }}
    capture {{
        while `turns' < `x' & `turns' < 5 {{
            local ++turns
        }}
    }}
    post `out' ("`x'") ("`way'") ("`word'") (`rc') (`turns')
}}
postclose `out'
use `posted', clear
* @OBSERVE
"#
    );
    check("loop_lines_conditions_with_macros_of_every_kind", script);
}

#[test]
fn commands_behind_an_if_with_macros_of_every_kind() {
    let script = format!(
        r#"clear
set obs 3
generate zed = _n * 10
{CONTENTS}
tempname out
tempfile posted
postfile `out' str40 (x way word last) int (rc1 rc2 turns) using `posted'
local turns 0
foreach x of local contents {{
    local way "none"
    local word "none"
    local last "none"
    capture {{
        if `x' > 2 local way "more"
        else if `x' == -3 local way "minus three"
        else local way = "less than " + "`x'"
    }}
    local rc1 = _rc
    if "`x'" == "zed" local word "name"
    else if "`x'" == "" local word "nothing"
    else if strpos("`x'", "-") local word "minus `x'"
    else quietly replace zed = zed + 1 in 1
    capture if `turns' > 4 local last = `x' * 2
    local rc2 = _rc
    if mod(`turns', 3) == 1 if `turns' > 3 local last "third `last'"
    post `out' ("`x'") ("`way'") ("`word'") ("`last'") (`rc1') (`rc2') (`turns')
    local ++turns
    if `turns' < 12 continue
    if `turns' == 26 continue, break
    local ++turns
}}
postclose `out'
local sum = zed[1]
use `posted', clear
generate double sum = `sum'
* @OBSERVE
"#
    );
    check("loop_lines_commands_behind_an_if", script);
}

#[test]
fn text_and_names_with_macros_of_every_kind() {
    let script = r#"clear
tempname out
tempfile posted
postfile `out' str60 (x list quoted joined counter scalar) int (rc1 rc2) using `posted'
local list
local counter 5
local names one two three four Five _six seven 8 a_b one two three
foreach x of local names {
    local list `list' `x'
    local quoted "<`x'>  "
    capture local value_`x' `x' `counter'
    local rc1 = _rc
    local joined `value_`x''
    capture scalar s_`x' = `counter' * 2
    local rc2 = _rc
    capture local s = s_`x'
    local ++counter
    if mod(`counter', 3) == 0 {
        local --counter
        local list
    }
    post `out' ("`x'") ("`list'") ("`quoted'") ("`joined'") ("`counter'") ("`s'") (`rc1') (`rc2')
}
postclose `out'
use `posted', clear
* @OBSERVE
"#;
    check(
        "loop_lines_text_and_names_with_macros_of_every_kind",
        script.to_string(),
    );
}

/// The macros in the condition of an `else if` are expanded even if nobody reads the condition.
#[test]
fn conditions_that_nobody_reads() {
    let script = r#"clear
tempname out
tempfile posted
postfile `out' int (pass number text one_line count) using `posted'
local number 0
local text 0
local one_line 0
local count 0
local letters "aaa"
forvalues i = 1/14 {
    local a "1"
    local b "1"
    local c "1"
    local d "1"
    if `i' > 6 {
        local a "\`++number'"
        local b "\`++text'"
        local c "\`++one_line'"
        local d "\`: subinstr local letters "a" "b", all count(local count)'"
    }
    if 1 {
        local z = `i'
    }
    else if `a' > 0 {
        local z = 99
    }
    if 1 {
        local z = `i'
    }
    else if "`b'" == "x" {
        local z = 99
    }
    if 1 local z = `i'
    else if `c' > 0 local z = 99
    if 1 {
        local z = `i'
    }
    else if "`d'" == "1" {
        local z = 99
    }
    post `out' (`i') (`number') (`text') (`one_line') (`count')
}
postclose `out'
use `posted', clear
* @OBSERVE
"#;
    check(
        "loop_lines_conditions_that_nobody_reads",
        script.to_string(),
    );
}
