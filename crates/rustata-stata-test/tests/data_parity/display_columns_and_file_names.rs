//! `udstrlen()`, `udsubstr()`, `match()` and `_getfilename`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(name: &'static str, script: String) {
    let case = DiffCase::new(name, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed: {e:?}"));
}

/// Wide, combining and control characters and bytes that are no character, from every position.
#[test]
fn display_columns_of_text() {
    let texts: [&[u8]; 16] = [
        b"abc",
        b"",
        "漢字".as_bytes(),
        "a漢b字c".as_bytes(),
        "e\u{301}x".as_bytes(),
        "a\tb\u{1}\u{7f}".as_bytes(),
        "x😀y".as_bytes(),
        "a\u{200b}\u{ad}b".as_bytes(),
        "ｱＡ".as_bytes(),
        "각±".as_bytes(),
        "\u{feff}a\u{3000}".as_bytes(),
        "ก\u{e34}\u{e000}".as_bytes(),
        b"a\xffb",
        b"a\xe6\xbcb\xe5",
        b"\xc0\x80a\x80",
        b"\xed\xa0\x80a",
    ];
    let mut script = format!(
        "clear all\nset obs {}\ngenerate str40 t = \"\"\n",
        texts.len()
    );
    for (i, text) in texts.iter().enumerate() {
        let bytes: Vec<String> = text.iter().map(|b| format!("char({b})")).collect();
        if !bytes.is_empty() {
            script += &format!("replace t = {} in {}\n", bytes.join(" + "), i + 1);
        }
    }
    script += r#"
generate columns = udstrlen(t)
generate fits = udstrlen(t) <= 3
quietly count if udstrlen(t) == 3
generate three = r(N)
generate shown = .
forvalues i = 1/16 {
    scalar piece = t[`i']
    quietly replace shown = `=udstrlen(piece)' + udstrlen(t[`i']) in `i'
}
generate parts = ""
foreach from in -3 -1 0 1 2 3 9 1.7 -1.7 . {
    foreach columns in 0 1 2 3 2.9 -1 . {
        quietly replace parts = parts + udsubstr(t, `from', `columns') + "|"
    }
}
generate from_end = udsubstr(t, -_n, _n)
generate in_mata = .
generate str40 cut_in_mata = ""
mata: st_store(., "in_mata", udstrlen(st_sdata(., "t")) + 100 * ustrlen(st_sdata(., "t")))
mata: st_sstore(., "cut_in_mata", udsubstr(st_sdata(., "t"), 2, 2) :+ "|" :+ usubstr(st_sdata(., "t"), 2, 2))
* @OBSERVE
"#;
    check("display_columns_of_text", script);
}

/// `match()` is `strmatch()`, and both take text only.
#[test]
fn match_and_argument_types() {
    let script = r#"
clear all
set obs 6
generate str9 s = word("abc a*c aXc x漢 漢 .", _n)
replace s = "" in 6
generate byte n = 1
generate matches = ""
foreach pattern in "a*" "*c" "a?c" "" "*" "?" "x?" "A*" "abc" "a*c*" {
    quietly replace matches = matches + string(match(s, `"`pattern'"'))
    assert match(s, `"`pattern'"') == strmatch(s, `"`pattern'"')
}
generate reversed = match("a*", s)
generate one = `=match("abc", "a*")'
generate match = 2
generate both = match + match(s, "a*")
generate rc = .
local j 0
foreach call in `"udstrlen(1)"' `"udstrlen(n)"' `"udstrlen()"' `"udstrlen(s, s)"' `"match(n, s)"' `"match(s, 1)"' {
    local j = `j' + 1
    capture generate bad = `call'
    quietly replace rc = _rc in `j'
}
generate rc2 = .
local j 0
foreach call in `"udsubstr(n, 1, 1)"' `"udsubstr(s, "1", 1)"' `"udsubstr(s, 1, s)"' `"udsubstr(s, 1)"' `"match(s)"' `"match(s, s, s)"' {
    local j = `j' + 1
    capture display `call'
    quietly replace rc2 = _rc in `j'
}
* @OBSERVE
"#;
    check("match_and_argument_types", script.to_string());
}

/// The last piece of a name cut at `/`, `\` and `:`, where quotes inside the name hold a piece
/// together.
#[test]
fn file_name_without_its_folder() {
    let mut names: Vec<String> = Vec::new();
    for name in [
        "/a/b.tex",
        "b.tex",
        "/a b/c d.tex",
        "a/",
        "/",
        " ",
        r"\a\b.tex",
        r"C:\x y\z",
        "C:b.tex",
        "a/ b",
        "a/b ",
        "a/b,c",
        "漢/字.tex",
        "a'b/c",
    ] {
        names.extend([
            name.to_string(),
            format!("\"{name}\""),
            format!("`\"{name}\"'"),
            format!("`\"\"{name}\"\"'"),
            format!("`\"`\"{name}\"'\"'"),
            format!("`\" \"{name}\"\"'"),
            format!("`\"{name}\"x\"\"'"),
            format!("`\"\"x\"{name}\"'"),
            format!("\"{name}\" x"),
        ]);
    }
    for name in [
        r#"`"/a/"b".tex"'"#,
        r#"`"a"b/c"d"'"#,
        r#"`""a"/b"'"#,
        r#"`""a/b" "c/d""'"#,
        r#"`"a/`"b"'/c"'"#,
        r#""a/b"#,
        "\"\"",
        "",
    ] {
        names.push(name.to_string());
    }
    let mut script = format!(
        "clear all\nset obs {}\ngenerate str24 name = \"\"\n",
        names.len()
    );
    for (i, name) in names.iter().enumerate() {
        let row = i + 1;
        script += &format!(
            "capture _getfilename {name}\nscalar rc = _rc\n\
             mata: st_sstore({row}, \"name\", st_global(\"r(filename)\") + \" rc\" + strofreal(st_numscalar(\"rc\")))\n"
        );
    }
    check("file_name_without_its_folder", script + "* @OBSERVE\n");
}
