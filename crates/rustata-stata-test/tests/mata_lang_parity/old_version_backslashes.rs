//! Below version 9 Stata reads each pair of backslashes in the text of a program as one.
//!
//! Every form leaves its text in the global `R`, which Mata stores as it is in the next row.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DEFINITIONS: &str = r#"
clear all
set obs 400
generate str110 text = ""
scalar row = 0
mata:
void kept(string scalar form) {
    real scalar row
    row = st_numscalar("row") + 1
    st_numscalar("row", row)
    st_sstore(row, "text", form + ": " + st_global("R") + " rc" + strofreal(st_numscalar("rc")))
}
end
global g G
"#;

/// Compare what each of the `forms`, a name and its lines, leaves in the global `R`. They may run the
/// `files`.
fn check(name: &'static str, forms: &[(String, String)], files: &[(&str, &str)]) {
    let mut script = DEFINITIONS.to_string();
    for (form, lines) in forms {
        script += &format!(
            "version 19.5\nglobal R unset\ncapture program drop p\ncapture program drop called\n{lines}\nversion 19.5\n\
             mata: kept(\"{form}\")\n"
        );
    }
    script += "drop if text == \"\"\n* @OBSERVE\n";
    let mut case = DiffCase::new(name, script).compare_dataset(true);
    for (file, lines) in files {
        case = case.with_input_file(*file, lines.as_bytes().to_vec());
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// `body` in a program of that `version`, and a call with `args`.
fn program(version: &str, body: &str, args: &str) -> String {
    format!(
        "program define p\nversion {version}\nlocal k K\nlocal i 1\n{body}\nend\n\
         capture noisily p {args}\nscalar rc = _rc"
    )
}

/// The same `forms` in a program of each of the `versions`.
fn in_programs(versions: &[&str], forms: &[(String, String)]) -> Vec<(String, String)> {
    let of = |version| {
        let name = move |form: &str| format!("{version} {form}");
        (forms.iter()).map(move |(form, body)| (name(form), program(version, body, "")))
    };
    versions.iter().flat_map(|version| of(version)).collect()
}

fn forms(list: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(form, text): &(&str, &str)| (form.to_string(), text.to_string());
    list.iter().map(owned).collect()
}

/// Runs of 1 to 5 backslashes in a line and in the contents of a macro, which is made by a function
/// so that only the reference to it is read.
#[test]
fn old_version_backslashes_in_lines_and_macros() {
    let mut list = Vec::new();
    for n in 1..=5 {
        let run = "\\".repeat(n);
        let made = format!("local m = \"p\" + {n} * char(92)\nlocal s = {n} * char(92) + \"q\"");
        for (form, line) in [
            ("bare", "global R a@b"),
            ("quoted", "global R \"a@b\""),
            ("compound", "global R `\"a@\"'"),
            ("before local", "global R a@`k'b"),
            ("before global", "global R a@$g b"),
            ("before braces", "global R a@${g}b"),
            ("before plain dollar", "global R a@$ 1"),
            ("before open tick", "global R a@`b"),
            ("before quote", "global R a@`\"x\"'"),
            ("= text", "global R = \"a@b\""),
            ("length", "global R = length(\"@\")"),
            ("subinstr", "global R = subinstr(\"a/b\", \"/\", \"@\", .)"),
            ("inside =exp", "global R `=length(\"@a\")'"),
            ("inside :function", "global R `: word 1 of `k'@a'"),
            ("contents", "global R `m'x`s'"),
            ("contents and run", "global R `m'@x"),
            ("run and contents", "global R a@`s'"),
            ("contents and local", "global R `m'`k'"),
            ("macval", "global R `macval(m)'@`macval(s)'"),
            ("empty", "global R a`e'@`k'`macval(e)'@$g"),
            ("nested", "local o m\nglobal R ``o'' `macval(`o')'"),
            ("increment", "global R a@`i++'@`i'"),
        ] {
            let lines = if line.contains("(m)") || line.contains("m'") || line.contains("s'") {
                format!("{made}\n{line}")
            } else {
                line.to_string()
            };
            list.push((format!("{form} {n}"), lines.replace('@', &run)));
        }
    }
    check(
        "old_version_backslashes_in_lines_and_macros",
        &in_programs(&["8.2"], &list),
        &[],
    );
}

/// The last old version and the first new one, and where the version comes from.
#[test]
fn old_version_backslashes_by_version() {
    let line = forms(&[(
        "line",
        r#"global R \\server\share `=length("\\\\")' a\\\`k'"#,
    )]);
    let versions = ["6", "7", "8", "8.2", "9", "9.2", "10", "14", "19.5"];
    let mut list = in_programs(&versions, &line);
    let bare = r"program define p
global R a\\\\b
end
program define called
version 9
global R a\\\\b `macval(0)' `0'
end
";
    list.extend(forms(&[
        ("do-file", "version 8.2\nglobal R a\\\\\\\\b"),
        ("prefix", "version 8.2: global R a\\\\\\\\b"),
        (
            "new prefix in old",
            "version 8.2\nversion 19.5: global R a\\\\\\\\b",
        ),
        ("old runs program", &format!("{bare}version 8.2\np")),
        ("prefix runs program", &format!("{bare}version 8.2: p")),
        ("old runs new", &format!("{bare}version 8.2\ncalled c\\\\\\\\d")),
        ("new runs new", &format!("{bare}called c\\\\\\\\d")),
        (
            "new runs old",
            "program define p\nversion 8.2\nargs x y\nglobal R `1' `macval(2)' `y'\nend\n\
             p a\\\\\\\\b c\\\\\\\\d",
        ),
        (
            "changes inside",
            "program define p\nversion 8.2\nlocal a \\\\\\\\\nversion 9\nlocal b \\\\\\\\\n\
             version 7\nlocal c \\\\\\\\\nglobal R `macval(a)'a`macval(b)'b`macval(c)'\nend\np",
        ),
        (
            "call in turn",
            "program define p\nlocal z \"\\\\\\\\\"\nlocal w \\\\\\\\`z'\n\
             if length(\"\\\\\\\\\") == 2 local z `macval(z)'old\nglobal R `macval(z)'`macval(w)'\n\
             end\nforvalues i = 1/9 {\nversion 8.2: p\nlocal all `macval(all)' $R\n\
             version 19.5: p\n}\nmata: st_global(\"R\", substr(st_local(\"all\"), -70))",
        ),
        (
            "line in turn",
            "forvalues i = 1/12 {\nif mod(`i', 2) version 8.2\nelse version 19.5\n\
             local z \"\\\\\\\\\"\nlocal w = length(\"\\\\\\\\\")\nlocal o `o'`w'`=length(`\"`z'\"')'\n\
             }\nglobal R `o'",
        ),
    ]));
    for (_, lines) in &mut list {
        if !lines.contains("scalar rc") {
            lines.push_str("\nscalar rc = 0");
        }
    }
    check("old_version_backslashes_by_version", &list, &[]);
}

/// Blocks, loops, prefixes, one-line `if`, which reads its command once more, and comments.
#[test]
fn old_version_backslashes_in_blocks_and_loops() {
    let text = r"a\\\\\\\\b\\\`k'";
    let mut list = Vec::new();
    for (form, around) in [
        ("if block", "if 1 {\n@\n}"),
        ("nested", "if 1 {\nquietly {\ncapture noisily {\n@\n}\n}\n}"),
        ("else block", "if 0 {\n}\nelse {\n@\n}"),
        ("one-line if", "if 1 @"),
        ("one-line if twice", "if 1 if 1 @"),
        ("one-line if quietly", "quietly if 1 capture @"),
        ("else", "if 0 display 1\nelse @"),
        ("else if", "if 0 display 1\nelse if 1 @"),
        ("prefixes", "quietly capture noisily @"),
        ("foreach", "foreach x in 1 2 3 4 5 6 {\n@\n}"),
        (
            "one-line if in loop",
            "forvalues j = 1/9 {\nif `j' > 2 @\n}",
        ),
        ("while", "while `i' < 9 {\nlocal i = `i' + 1\n@`i'\n}"),
        ("comments", "* \\\\\\\n@ // \\\\\\\n/* \\\\ */"),
        ("continued", "@ ///\n\\\\x"),
    ] {
        list.push((
            form.to_string(),
            around.replace('@', &format!("global R {text}")),
        ));
    }
    list.extend(forms(&[
        ("loop rereads", "local z \\\\\\\\\\\\\\\\x\nforvalues j = 1/3 {\nlocal z a`z'\n}\nglobal R `macval(z)'"),
        ("loop adds", "forvalues j = 1/9 {\nlocal z `z'\\\\\\\n}\nglobal R `macval(z)'"),
        ("loop keeps", "forvalues j = 1/9 {\nlocal y = 4 * char(92)\nlocal z \"`y'`j'\"\n}\nglobal R `macval(z)'"),
        ("foreach words", "foreach x in \"a\\\\\\\\b\" c\\\\d {\nlocal z `macval(z)' `macval(x)'\n}\nglobal R `macval(z)'"),
        ("conditions", "if length(\"\\\\\\\\\") == 2 {\nlocal z two\n}\nwhile length(\"\\\\\\\\\") == 2 & `i' < 9 {\nlocal i = `i' + 1\n}\nglobal R `z'`i'"),
        ("gettoken", "local z = \"a\" + 4*char(92) + \"b c\" + 2*char(92)\ngettoken x y : z\nglobal R `macval(x)'|`macval(y)'"),
        ("tokenize", "tokenize \"a\\\\b\", parse(\"\\\\\")\nglobal R `1'|`2'|`3'"),
        ("functions", "local z = \"a\" + 4*char(92) + \"b\"\nlocal x : subinstr local z \"\\\\\" \"/\", all\nlocal y : list z | k\nglobal R `x' `macval(y)'"),
        ("matrix", "matrix A = (1, 2) \\ (3, 4)\nmatrix B = (1, 2) \\\\ (3, 4)\nmatrix C = A\\B\nglobal R = rowsof(C)"),
        ("regexm", "global R = regexm(\"a.b\", \"a\\.b\") + 2 * regexm(\"axb\", \"a\\\\.b\")"),
        ("replace", "generate str40 s = \"\"\nforvalues j = 1/6 {\nquietly replace s = s + \"\\\\\\\\\" in 1\n}\nglobal R = s[1]\ndrop s"),
        ("mata", "mata: st_global(\"R\", \"a\\\\\\\\b\\\\\\`k'\")"),
        ("mata stata()", "mata: stata(\"global R a\\\\\\\\\\\\\\\\b\")"),
        ("mata _stata()", "mata: (void) _stata(\"global R a\\\\\\\\\\\\\\\\b\", 0, 1)"),
    ]));
    check(
        "old_version_backslashes_in_blocks_and_loops",
        &in_programs(&["8.2"], &list),
        &[],
    );
}

/// A block header behind an `if exp` is read once more: `#` is a run of 64 backslashes, which each
/// reading halves.
#[test]
fn old_version_backslashes_behind_headers() {
    let run = "\\".repeat(64);
    let mut list = forms(&[
        ("foreach", "if 1 foreach x in # {\nglobal R `macval(x)'\n}"),
        (
            "contents",
            "local w = 64 * char(92)\nif 1 foreach x in `w' {\nglobal R `macval(x)'\n}",
        ),
        (
            "reference",
            "if 1 foreach x in a\\\\\\`k' {\nglobal R `macval(x)'\n}",
        ),
        (
            "quietly foreach",
            "if 1 quietly foreach x in # {\nglobal R `macval(x)'\n}",
        ),
        (
            "else if",
            "if 0 {\n}\nelse if 1 foreach x in # {\nglobal R `macval(x)'\n}",
        ),
        (
            "else",
            "if 0 {\n}\nelse foreach x in # {\nglobal R `macval(x)'\n}",
        ),
        ("if", "if 1 if length(\"#\") < 20 {\nglobal R small\n}"),
        (
            "if if",
            "if 1 if 1 if length(\"#\") < 10 {\nglobal R small\n}",
        ),
        (
            "capture if",
            "if 1 capture if length(\"#\") < 20 {\nglobal R small\n}",
        ),
        (
            "while",
            "if 1 while length(\"#\") < 20 & `i' < 3 {\nlocal i = `i' + 1\nglobal R `i'\n}",
        ),
        ("dollar", "global R x$`e'# $`e'\\`k' $`e'\\\\`k'"),
        ("dollar contents", "local b = 8 * char(92)\nglobal R x$`b'y"),
    ]);
    for (_, lines) in &mut list {
        *lines = lines.replace('#', &run);
    }
    check(
        "old_version_backslashes_behind_headers",
        &in_programs(&["8.2"], &list),
        &[],
    );
}

/// A Mata block, and files that a program of another version runs.
#[test]
fn old_version_backslashes_in_files_and_mata() {
    let files = [
        ("sub.do", "global R a\\\\\\\\b\n"),
        ("old.do", "version 8.2\nglobal R a\\\\\\\\b\n"),
    ];
    let mut list = forms(&[
        ("do", "version 8.2\ndo sub.do"),
        ("do old", "do old.do"),
        ("after do old", "do old.do\nglobal R a\\\\\\\\b"),
        (
            "include",
            "program define p\nversion 8.2\ninclude sub.do\nend\np",
        ),
        (
            "mata block",
            "version 8.2\nlocal k K\nmata:\nvoid slashes() {\nst_global(\"R\", \"a\\\\\\\\b\\\\\\\\`k'\" + \
             strofreal(rows(1\\2\\3)))\n}\nend\nversion 19.5\nmata: slashes()",
        ),
        (
            "mata stata() later",
            "version 19.5\nmata:\nvoid later() {\nstata(\"global R a\\\\\\\\b\")\n}\nend\n\
             program define p\nversion 8.2\nmata: later()\nend\np",
        ),
        (
            "label",
            "version 8.2\nlabel define old 1 \"a\\\\\\\\b\", replace\nlabel variable text \"c\\\\\\\\d\"\n\
             global R : label old 1\nlocal l : variable label text\nglobal R `macval(l)'",
        ),
        (
            "delimit",
            "#delimit ;\nprogram define p;\nversion 8.2;\nglobal R a\\\\\\\\\nb\\\\;\nend;\np;\n#delimit cr",
        ),
    ]);
    for (_, lines) in &mut list {
        lines.push_str("\nscalar rc = 0");
    }
    check("old_version_backslashes_in_files_and_mata", &list, &files);
}

/// A line with a `version` prefix is read under the version in front of it, and what an `if` reads
/// once more under that of the prefix.
#[test]
fn old_version_backslashes_behind_version_prefixes() {
    let run = "\\".repeat(32);
    let mut list = Vec::new();
    for (outer, inner) in [("8.2", "19.5"), ("19.5", "8.2"), ("8.2", "8.2")] {
        for (form, line) in [
            ("line", "@global R #"),
            ("reference", "@global R a\\\\\\`k'"),
            ("if", "@if 1 global R #"),
            ("else", "if 0 local z 1\n@else global R #"),
            ("else if", "if 0 local z 1\n@else if 1 global R #"),
            ("behind if", "if 1 @global R #"),
            ("if twice", "if 1 @if 1 global R #"),
            ("foreach", "@foreach x in # {\nglobal R `macval(x)'\n}"),
            (
                "if foreach",
                "@if 1 foreach x in # {\nglobal R `macval(x)'\n}",
            ),
            ("block", "@quietly {\nglobal R #\n}"),
        ] {
            let line = line.replace('@', &format!("version {inner}: "));
            let body = line.replace('#', &run);
            list.push((format!("{outer} {inner} {form}"), program(outer, &body, "")));
        }
    }
    check(
        "old_version_backslashes_behind_version_prefixes",
        &list,
        &[],
    );
}
