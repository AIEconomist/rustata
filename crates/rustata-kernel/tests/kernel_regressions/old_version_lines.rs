//! Lines of ado files that are read under an old version, where a pair of backslashes becomes one.

use rustata_kernel::StataSession;

/// How many backslashes are left of 32 in the global `R`, once a file with `lines` has run behind its
/// program. The file is under version `outer`, `@` is a prefix with version `inner`.
fn left_by(outer: &str, inner: &str, lines: &str) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let lines = lines.replace('@', &format!("version {inner}: "));
    let lines = lines.replace('#', &"\\".repeat(32));
    let code = format!("program define made_up\nend\nversion {outer}\n{lines}\n");
    std::fs::write(dir.path().join("made_up.ado"), code).unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script("adopath ++ .\nmade_up\n").unwrap();
    let left = session.global_macro("R").expect("the line ran");
    left.matches('\\').count()
}

/// The values of live Stata 19.5. The words `drop` and `include` send such a line another way here.
#[test]
fn one_line_branches_of_ado_files_are_read_as_often_as_in_stata() {
    for (lines, old, to_new, to_old, new) in [
        ("@if 1 global R #", 8, 16, 16, 32),
        ("@if 1 global R drop #", 8, 16, 16, 32),
        ("@if 1 global R include #", 8, 16, 16, 32),
        ("@if 1 if 1 global R drop #", 4, 16, 8, 32),
        ("if 0 local z 1\n@else global R drop #", 16, 16, 32, 32),
        ("if 0 local z 1\n@else if 1 global R drop #", 8, 16, 16, 32),
    ] {
        let left = [
            ("8.2", "8.2"),
            ("8.2", "19.5"),
            ("19.5", "8.2"),
            ("19.5", "19.5"),
        ]
        .map(|(outer, inner)| left_by(outer, inner, lines));
        assert_eq!(left, [old, to_new, to_old, new], "{lines}");
    }
}

/// The condition of a `while` that stands behind a brace of an old version is read in each pass,
/// as in live Stata 19.5.
#[test]
fn a_while_behind_an_old_brace_ends() {
    for head in ["if 1", "quietly", "capture", ""] {
        let code = format!(
            "program define p\nversion 7\nlocal j 0\n{head} {{ while `j' < 3 {{\n\
             local j = `j' + 1\nglobal R $R `j'\nif `j' > 9 {{\nexit 9\n}}\n}}\n}}\nend\np\n"
        );
        let mut session = StataSession::new(".");
        session.run_script(&code).unwrap();
        assert_eq!(session.global_macro("R"), Some("1 2 3"), "{head}");
    }
}
