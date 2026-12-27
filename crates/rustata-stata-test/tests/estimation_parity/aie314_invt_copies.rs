//! Confidence limits at large degrees of freedom in the commands that had their own critical value
//! of Student's t.
//!
//! `outreg` and `outreg2` are not in the default reference install. To record this golden, set
//! `RUSTATA_REFERENCE_PLUS_DIR` to a `PLUS` folder with estout, outreg and outreg2.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn table_commands_at_large_df() {
    // The layout of the `etable` file differs from Stata's, so only its numbers are compared.
    let script = r#"
clear
set obs 8
gen double x = _n
gen double y = _n + mod(_n * 3, 5)
gen long w = 1
program define diparm, eclass
    args d
    matrix b = (1, 2)
    matrix V = (1, .5 \ .5, 2)
    matrix colnames b = eqa:_cons eqb:_cons
    matrix colnames V = eqa:_cons eqb:_cons
    matrix rownames V = eqa:_cons eqb:_cons
    ereturn post b V, dof(`d')
    ereturn display, level(90)
    matrix T = r(table)
    matrix row = T[5, 1], T[6, 2]
    _diparm eqa, level(99)
    matrix row = row, r(lb), r(ub)
    _diparm eqa, dof(`d') exp
    matrix L = nullmat(L) \ (row, r(lb), r(ub))
end
foreach d in 5 99999 1e6 1e7 1e8 {
    diparm `d'
}
local how replace
foreach n in 1 100000 1000000 {
    replace w = `n'
    regress y x [fw = w]
    outreg2 using o2.txt, `how' ci dec(7) noaster
    outreg using o`n'.tex, replace tex stats(b ci) bdec(7)
    esttab using es.txt, ci(%12.8f) plain `how'
    etable, cstat(_r_lb, nformat(%12.8f)) cstat(_r_ub, nformat(%12.8f)) export(et.txt, replace)
    file open limits using et.txt, read
    file read limits line
    while r(eof) == 0 {
        local last = real(word("`line'", -1))
        if `last' < . matrix E = nullmat(E) \ `last'
        file read limits line
    }
    file close limits
    local how append
}
* @OBSERVE
"#;
    let files = ["o2.txt", "o1000000.tex", "es.txt"];
    let mut case = DiffCase::new("aie314_invt_copies", script)
        .with_reference_ssc_packages(["estout", "outreg", "outreg2"])
        .require_matrices(["L", "E"])
        .capture_output_files(files);
    if let Some(dir) = std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        case = case.with_reference_plus_dir(dir);
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}
