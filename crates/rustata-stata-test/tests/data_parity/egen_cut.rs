//! `egen new = cut(x), at() | group()`: the values are compared as a variable of the default type
//! holds them, the cut points are the numbers of the list as it is written.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 61
generate double t = real(string(-3 + .1 * (_n - 1), "%4.1f"))
generate double near = t + 1e-12 * (mod(_n, 3) - 1)
generate double hundredths = _n / 100
generate double large = 16777200 + _n
generate long id = 1000000 * _n + 1
generate single = t
generate double holes = cond(_n < 5 | mod(_n, 7) == 0, .a, _n / 3)
generate few = mod(_n * 7, 5)
generate year = 1990 + mod(_n, 20)
generate str1 text = "a"
generate double huge = cond(_n < 9, _n * 5e37 - 2.2e38, cond(_n == 9, 1e100, _n))
generate double whole = 9007199254740970 + _n
generate double one = 1e20
generate time = _n
tsset time
"#;

/// Compares every value, type and value label of the data that `script` leaves.
fn check(case_id: &str, script: String) {
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn egen_cut_at_decimal_cut_points() {
    let script = format!(
        r#"{DATA}
local k 0
foreach call in "cut(t), at(-1(.1)2)" "cut(near), at(-1(.1)2)" "cut(single), at(-1(.1)2)" "cut(hundredths), at(0(.1).7)" "cut(t), at(-1 0 .1 .3 .7 1.1)" "cut(t), at(-1,0,.1,.3,.7)" "cut(t), at(-1 -.9 to 2)" "cut(t), at(-1[.1]2 5(.5)6)" "cut(t), at(0(.05)1) icodes" "cut(large), at(16777216(1)16777300)" "cut(id), at(1000001 5000001 40000001)" "cut(year), at(1990(5)2010)" "cut(t) if t > 0, at(-1(.1)2)" "cut(c.t), at(-1(.1)2)" "cut((t)), at(-1(.1)2)" "cut(c.t#c.t), at(0 .01 .49 9)" "cut(1.few), at(0 1 2)" "cut(hundr), at(0(.1).7)" "cut(L.t), at(-1(.1)2)" "cut(huge), at(-1e101 -1e38 0 1e38 1e101)" "cut(huge), group(3)" {{
    local ++k
    egen a`k' = `call'
    egen double b`k' = `call'
}}
set type double
egen c1 = cut(t), at(-1(.1)2)
egen float c2 = cut(t), at(-1(.1)2)
egen c3 = cut(large), group(10)
egen c4 = cut(huge), at(-1e101 -1e38 0 1e38 1e101)
egen c5 = cut(whole), group(4) label
egen c6 = cut(one), group(4)
set type float
* @OBSERVE
"#
    );
    check("egen_cut_at_decimal_cut_points", script);
}

#[test]
fn egen_cut_groups_and_labels() {
    let script = format!(
        r#"{DATA}
label define new 1 "old"
label define neb 1 "old"
local k 0
foreach call in "cut(t), group(7) label" "cut(t), group(62)" "cut(large), group(10)" "cut(large), group(2) label" "cut(holes), group(3) label" "cut(holes) if holes > 8, group(3) label" "cut(few) if few > 2, group(3) label" "cut(t), at(-1(.1)2) label" "cut(t), at(-1.10(.10)1.10) label" "cut(t), at(-1 .123456789 1e10) label" "cut(id), at(1000001 5000001 40000001) label" "cut(hundredths), group(4) label at()" {{
    local ++k
    egen new = `call'
    local name : value label new
    if "`name'" != "" {{
        label copy `name' own`k'
        label drop `name'
        label values new own`k'
    }}
    generate name`k' = "`name'"
    rename new g`k'
}}
* @OBSERVE
"#
    );
    check("egen_cut_groups_and_labels", script);
}

#[test]
fn egen_cut_refuses_what_stata_refuses() {
    let script = format!(
        r#"{DATA}
scalar number = 3
set seed 7
generate int code = .
generate str60 command = ""
local k 0
foreach call in "cut(t), at(1 -1 0)" "cut(t), at(0 0 1)" "cut(t), at(3/-3)" "cut(t), at(0 .)" "cut(t), at(1 0 .)" "cut(t), at(0 1 foo)" "cut(t), at(1,,2)" "cut(t), at()" "cut(t), at(0(1)2499)" "cut(t), at(0(1)2500)" "cut(t), at(5)" "cut(t)" "cut(t), group(1)" "cut(t), group(2)" "cut(t), group(62)" "cut(t), group(63)" "cut(t), group(2.5)" "cut(t), group(1e1)" "cut(t), at(0 1) group(3)" "cut(t) if 0, group(3)" "cut(t) if 0, at(0 1)" "cut(2 * t), at(0 1)" "cut(-t), at(0 1)" "cut(_n), at(0 10)" "cut(1), at(0 1)" "cut((t)), at(0 1)" "cut(t few), at(0 1)" "cut(nosuch), at(0 1)" "cut(text), at(0 1)" "cut(number), at(0 9)" "cut(_cons), at(0 9)" "cut(_n), at(1 0)" "cut(text), at(1 0)" "cut(L.text), at(0 1)" "cut(L.t few), at(0 1)" "cut(t[1]), at(0 1)" "cut(runiform()), at(0 1)" "cut(runiform()), at(1 0)" "cut(i.few), at(0 1)" "cut(t*), at(0 1)" "cut(nosuch + 1), at(1 0)" {{
    local ++k
    capture egen new = `call'
    quietly replace code = _rc in `k'
    quietly replace command = "`call'" in `k'
    capture drop new
}}
generate next = runiform()
* @OBSERVE
"#
    );
    check("egen_cut_refuses_what_stata_refuses", script);
}

/// `neZ` is dropped at the end: when no name is free, Stata leaves an entry in it.
#[test]
fn egen_cut_finds_a_free_name_for_its_labels() {
    let script = format!(
        r#"{DATA}
label define new 1 "old"
label define q 1 "old"
generate names = ""
local k 0
foreach letters in "a b c d e f g h i j k l m n o p q r s t u v w x y z" "0 1 2 3 4 5 6 7 8 9" "A B C D E F G H I J K L M" "N O P Q R S T U V W X Y Z" {{
    foreach letter in `letters' {{
        capture label define ne`letter' 1 "old"
        capture label define `letter' 1 "old"
    }}
    foreach name in new q {{
        local ++k
        capture egen `name' = cut(t), group(2) label
        quietly replace names = "`name' " + string(_rc) in `k'
        capture local label : value label `name'
        if _rc == 0 {{
            quietly replace names = names + " `label'" in `k'
            drop `name'
            label drop `label'
        }}
    }}
}}
label drop neZ
* @OBSERVE
"#
    );
    check("egen_cut_finds_a_free_name_for_its_labels", script);
}
