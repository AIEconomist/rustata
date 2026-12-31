//! `c(pwd)`, `c(tmpdir)` and `c(dirsep)` in expressions hold what their macro form holds
//! (GitHub #33). Paths differ between machines, so the cases compare truth values, never a path.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[track_caller]
fn check(name: &str, script: &str, scalars: &[&str]) {
    let case = DiffCase::new(name, script)
        .require_scalars(scalars.iter().map(|name| format!("scalar({name})")))
        .compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// Every reader of an expression sees the text of the macro form.
#[test]
fn c_paths_in_expressions_equal_their_macros() {
    let script = r#"
clear all
set obs 3
generate str10 name = ""
generate byte same = .
generate byte shown = .
generate byte rows = .
generate byte kept = .
generate byte joined = .
generate byte mata = .
local i = 0
foreach v in pwd tmpdir dirsep {
    local ++i
    local m "`c(`v')'"
    quietly replace name = "`v'" in `i'
    quietly replace same = c(`v') == "`m'" & "`m'" != "" in `i'
    local text : display c(`v')
    quietly replace shown = "`text'" == "`m'" in `i'
    generate copy = c(`v')
    quietly count if copy == "`m'" & copy == c(`v')
    quietly replace rows = r(N) in `i'
    drop copy
    local e = c(`v')
    scalar s = c(`v')
    quietly replace kept = "`e'" == "`m'" & s == "`m'" & "`=c(`v')'" == "`m'" in `i'
    local e = c(`v') + "/a"
    quietly replace joined = "`e'" == "`m'/a" & length(c(`v')) == length("`m'") in `i'
    mata: st_numscalar("k", c("`v'") == st_global("c(`v')"))
    quietly replace mata = k in `i'
}
scalar drop s
scalar slash = c(dirsep) == "/"
scalar branch = 0
if c(pwd) != "" & c(dirsep) == "/" {
    scalar branch = 1
}
* @OBSERVE
"#;
    check(
        "c_paths_in_expressions_equal_their_macros",
        script,
        &["slash", "branch"],
    );
}

/// Settings that nobody has set are empty text, not a missing number.
#[test]
fn c_settings_in_expressions_equal_their_macros() {
    let script = r#"
clear all
set obs 7
generate str20 name = ""
generate byte empty = .
generate byte kept = .
generate byte mata = .
local i = 0
foreach v in copycolor locale_ui lstretch showbaselevels showemptycells showomitted tracehilite {
    local ++i
    quietly replace name = "`v'" in `i'
    quietly replace empty = c(`v') == "" & "`c(`v')'" == "" in `i'
    local e = c(`v') + "x"
    quietly replace kept = "`e'" == "x" in `i'
    mata: st_numscalar("k", c("`v'") == "")
    quietly replace mata = k in `i'
}
scalar rng = c(version_rng)
scalar rng_macro = `c(version_rng)'
mata: st_numscalar("rng_mata", c("version_rng"))
* @OBSERVE
"#;
    check(
        "c_settings_in_expressions_equal_their_macros",
        script,
        &["rng", "rng_macro", "rng_mata"],
    );
}

/// The way back from a `cd`, with the folder kept by an expression: the file lands there.
#[test]
fn c_pwd_expression_returns_from_cd() {
    let script = r#"
clear all
set obs 4
generate x = _n
mkdir sub
mkdir "two words"
local here = c(pwd)
scalar start = c(pwd)
quietly cd sub
scalar moved = c(pwd) == "`here'" + c(dirsep) + "sub" & c(pwd) == "`c(pwd)'"
quietly cd "`here'"
scalar back = c(pwd) == start
quietly save out
capture confirm file sub/out.dta
scalar rc_sub = _rc
capture confirm file "`here'/out.dta"
scalar rc_here = _rc
quietly cd "two words"
scalar blank = c(pwd) == start + "/two words"
quietly cd ..
quietly save "`=c(pwd) + "/sub/two"'"
capture confirm file sub/two.dta
scalar rc_two = _rc
scalar drop start
* @OBSERVE
"#;
    check(
        "c_pwd_expression_returns_from_cd",
        script,
        &["moved", "back", "rc_sub", "rc_here", "blank", "rc_two"],
    );
}

/// A folder whose name holds one of the last characters of Unicode, which Rustata also uses to
/// mark single bytes in its own text.
#[test]
fn c_pwd_with_a_rare_character_in_the_folder() {
    let script = r#"
clear all
set obs 1
local here = c(pwd)
local odd = "d_" + uchar(1114001)
mkdir "`odd'"
quietly cd "`odd'"
local m "`c(pwd)'"
local e = c(pwd)
generate cell = c(pwd)
scalar bytes_macro = strlen("`m'") - strlen("`here'")
scalar bytes_local = strlen("`e'") - strlen("`here'")
scalar bytes_cell = strlen(cell[1]) - strlen("`here'")
drop cell
quietly cd "`here'"
capture cd "`m'"
scalar rc_macro = _rc
quietly cd "`here'"
capture cd "`e'"
scalar rc_local = _rc
quietly cd "`here'"
* @OBSERVE
"#;
    check(
        "c_pwd_with_a_rare_character_in_the_folder",
        script,
        &[
            "bytes_macro",
            "bytes_local",
            "bytes_cell",
            "rc_macro",
            "rc_local",
        ],
    );
}

/// `TMPDIR=.` is a folder, not a missing value: Stata shows `.` in both forms. The harness sets
/// its own `TMPDIR`, so the test runs itself again with this one.
#[test]
fn c_tmpdir_that_is_a_dot_keeps_its_macro() {
    if std::env::var_os("TMPDIR").is_none_or(|folder| folder != ".") {
        let name = "c_values_in_expressions::c_tmpdir_that_is_a_dot_keeps_its_macro";
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name])
            .env("TMPDIR", ".")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && text.contains("1 passed"), "{text}");
        return;
    }
    let mut session = rustata_kernel::StataSession::new(".");
    session
        .run_script("assert \"`c(tmpdir)'\" == \".\"\nassert c(tmpdir) == \"`c(tmpdir)'\"\n")
        .unwrap();
}

/// A confined session shows in an expression what `pwd` and the macro form show, also after a
/// `cd` that it refuses.
#[test]
fn c_pwd_of_a_confined_session_is_the_same_in_every_form() {
    let outside = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("sub")).unwrap();
    let mut session = rustata_kernel::StataSession::new(root.path());
    session.set_workspace_policy(
        rustata_kernel::session::WorkspaceRootPolicy::confined(root.path()).unwrap(),
    );
    let outside = outside.path().display().to_string();
    let script = r#"
program same
    assert c(pwd) == "`c(pwd)'" & c(pwd) != ""
    assert "`: pwd'" == c(pwd)
    display "expression " c(pwd)
    display "macro `c(pwd)'"
    pwd
end
same
quietly cd sub
same
capture cd "OUTSIDE"
assert _rc == 603
same
capture cd "../.."
assert _rc == 603
same
"#;
    let output = session
        .run_script(&script.replace("OUTSIDE", &outside))
        .unwrap()
        .output;
    let shown: Vec<&str> = output.lines().filter(|line| line.contains('/')).collect();
    assert_eq!(shown.len(), 12, "{output}");
    for forms in shown.chunks(3) {
        let expression = forms[0].strip_prefix("expression ").unwrap();
        assert_eq!(forms[1].strip_prefix("macro ").unwrap(), expression);
        assert_eq!(forms[2], expression);
    }
}
