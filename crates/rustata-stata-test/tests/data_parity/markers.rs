//! `mark`, `markout` and `marksample`: which observations stay marked, for every storage type, every
//! kind of missing value, lags across gaps and panels, factor terms, weights and options.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 45
generate int id = ceil(_n / 15)
generate int t = _n + 3 * (mod(_n - 1, 15) > 6) + (mod(_n - 1, 15) > 10)
xtset id t
generate byte b = mod(_n, 5) - 1
generate int i = _n - 40
generate long l = _n * 1000
generate float f = _n / 7
generate double d = 1 / (_n + 1)
generate double whole = _n
replace b = . in 4
replace b = .a in 9
replace i = .z in 11
replace i = . in 35
replace l = .c in 1
replace l = . in 45
replace f = . in 14
replace f = .b in 41
replace d = . in 30
replace d = .y in 31
generate str3 s = cond(mod(_n, 8), "ab", "")
generate str1 empty = ""
generate strL note = cond(mod(_n, 9), "text", "")
generate byte g = mod(_n, 4)
replace g = . in 19
"#;

/// Compares every value and type of the data that `script` leaves.
fn check(case_id: &str, script: String) {
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn markout_of_every_kind_of_term() {
    let script = format!(
        r#"{DATA}
local k 0
foreach terms in "b" "i l" "f d" "whole" "s" "note" "empty" "b s" "L.b" "L.whole" "L2.i" "F.l" "D.f" "D2.d" "S2.whole" "L(0/2).i" "F(1/2).f d" "LD.whole" "i.g" "i.g#c.f" "c.L.f#c.d" "cL(1/2).i#i.g" "L.i.g" "" {{
    local ++k
    generate byte m`k' = 0
    foreach options in "" ", strok" ", sysmissok" ", strok sysmissok" {{
        generate byte mark = mod(_n, 13) != 0
        markout mark `terms' `options'
        replace m`k' = 2 * m`k' + mark
        drop mark
    }}
}}
* @OBSERVE
"#
    );
    check("markout_of_every_kind_of_term", script);
}

#[test]
fn marksample_with_weights_lags_and_groups() {
    let script = format!(
        r#"{DATA}
program keep_marks, byable(recall)
    syntax [varlist(default=none ts fv)] [if] [in] [aw fw iw pw], Name(name) [*]
    marksample touse, `options'
    capture generate byte `name' = 0
    replace `name' = 2 * `name' + `touse'
end
generate double negative = whole - 5
generate double part = whole / 2
generate str rc = ""
local k 0
foreach call in "b i" "b i if whole > 20" "f d in 10/40" "L.b D.i" "L.b if L.whole > 3" "i.g c.f#c.d" "s b" "note" "" {{
    foreach weight in "" "[aw = i]" "[aw = whole]" "[fw = g]" "[iw = negative]" "[pw = L.whole]" "[fw = part]" "[aw = negative]" "[aw = f * 2]" {{
        local ++k
        foreach options in "" "strok" "novarlist" "zeroweight" {{
            capture keep_marks `call' `weight', name(n`k') `options'
            replace rc = rc + " " + string(_rc) in `=mod(`k', 45) + 1'
        }}
    }}
    local ++k
    capture by id: keep_marks `call' [aw = whole], name(by`k')
    capture by id: keep_marks `call', name(all`k') strok
}}
* @OBSERVE
"#
    );
    check("marksample_with_weights_lags_and_groups", script);
}
