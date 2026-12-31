//! `unzipfile`, `copy, text` and `import delimited, maxquotedrows()`. All files are made up here.

use std::io::Write as _;

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};
use zip::CompressionMethod::{self, Deflated, Stored};

/// A name that ends with a slash is a folder.
fn archive(files: &[(&str, &str)], method: CompressionMethod) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(zip::DateTime::default());
    for (name, text) in files {
        if name.ends_with('/') {
            zip.add_directory(*name, options).unwrap();
        } else {
            zip.start_file(*name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
    }
    zip.finish().unwrap().into_inner()
}

/// Runs `show` with each line of `lines`, whose answers go to standard output.
#[track_caller]
fn check(name: &str, show: &str, lines: &str, files: Vec<(&str, Vec<u8>)>) {
    let mut script = format!("clear all\nset linesize 200\n{show}program every\n");
    for line in lines.lines() {
        script += &format!("show {line}\n");
    }
    script += "end\n";
    let mut case = DiffCase::new(name, "run show.do\nevery\n* @OBSERVE\n")
        .with_input_file("show.do", script.into_bytes())
        .compare_stdout(true);
    for (file, bytes) in files {
        case = case.with_input_file(file, bytes);
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// The return code of a command, `r()` behind it, and the bytes of the files it may have written.
const SHOW_FILES: &str = r#"program setr, rclass
    return scalar before = 1
end
program show
    setr
    capture `0'
    local rc = _rc
    display `"`0' | "' `rc' " " r(total) " " r(extracted) " " r(skipped) " " r(before)
    foreach f in a.csv sub/b.txt sub/deep/c.txt old.txt new.txt {
        capture confirm file "`f'"
        if _rc continue
        mata: h = fopen("`f'", "r"); s = fread(h, 1000); fclose(h)
        mata: st_local("s", s == J(0, 0, "") ? "" : invtokens(strofreal(ascii(s))))
        display `"    `f': `s'"'
    }
end
"#;

#[test]
fn unzipfile_parity() {
    let first = [
        ("a.csv", "x,y\n1,2\n"),
        ("sub/b.txt", "hello"),
        ("empty/", ""),
        ("sub/deep/c.txt", ""),
    ];
    let second = [("new.txt", "new"), ("old.txt", "changed")];
    let blocked = [("new.txt", "newer"), ("sub", "a folder"), ("old.txt", "?")];
    check(
        "unzipfile_files_counts_and_errors",
        SHOW_FILES,
        r#"unzipfile first.zip
unzipfile first.zip
unzipfile "first", replace
unzipfile second.zip
unzipfile second.zip, replace
unzipfile `"my files.zip"'
unzipfile my files.zip
unzipfile blocked.zip, replace
unzipfile none.zip
unzipfile dotted.v1
unzipfile text.zip
unzipfile nothing.zip
unzipfile
unzipfile, replace
unzipfile first.zip, rep
unzipfile first.zip, Replace
unzipfile first.zip second.zip
noisily unzipfile first.zip
noisily unzipfile first, replace
noisily unzipfile second.zip
noisily unzipfile nothing.zip"#,
        vec![
            ("first.zip", archive(&first, Deflated)),
            ("second.zip", archive(&second, Stored)),
            ("my files.zip", archive(&second[..1], Stored)),
            ("blocked.zip", archive(&blocked, Stored)),
            ("dotted.v1.zip", archive(&second, Stored)),
            ("nothing.zip", archive(&[], Stored)),
            ("text.zip", b"this is not a zip archive".to_vec()),
            ("old.txt", b"old".to_vec()),
        ],
    );
}

#[test]
fn copy_text_parity() {
    check(
        "copy_text_line_ends",
        SHOW_FILES,
        r#"copy cr.txt new.txt, text
copy cr.txt new.txt, text replace
copy cr.txt new.txt, replace
copy cr.txt new.txt, public t replace
copy cr.txt new.txt, pu replace
copy cr.txt new.txt
copy cr.txt http://127.0.0.1/new.txt"#,
        vec![("cr.txt", b"a\r\nb\nc\rd\r\r\n\n\r\ne".to_vec())],
    );
}

/// How many rows quotes may bind together.
#[test]
fn import_delimited_maxquotedrows_parity() {
    let show = r#"program show
    gettoken file opts : 0
    clear
    quietly set obs 7
    capture import delimited using `file'.csv, clear `opts'
    local rc = _rc
    display `"`0' | "' `rc' " " _N " " c(k) _continue
    if `rc' == 0 {
        capture confirm string variable b
        if !_rc display " " length(b[1]) " " length(b[_N]) _continue
    }
    display ""
end
"#;
    let padding = "7,padding text,8\n".repeat(12);
    let lines = |n: usize| {
        let cell: Vec<String> = (1..=n).map(|i| format!("L{i}")).collect();
        let cell = cell.join("\n");
        format!("a,b,c\n2,\"{cell}\",4\n{padding}").into_bytes()
    };
    let text = |row: &str| format!("a,b,c\n{padding}{row}5,y,6\n").into_bytes();
    let mut commands = Vec::new();
    for file in ["l3", "l20", "l21"] {
        for limit in [
            "",
            "2",
            "3",
            "20",
            "21",
            "0",
            "-1",
            "unlimited",
            "99999999999999999999",
        ] {
            let option = if limit.is_empty() {
                String::new()
            } else {
                format!("maxquotedrows({limit})")
            };
            commands.push(format!("{file} bindquotes(strict) {option}"));
        }
    }
    commands.extend(
        "l21 bindquotes(strict) maxquotedrows()
l21 maxquotedrows(2)
l21 bindquotes(loose) maxquotedrows(2)
l21 bindquotes(nobind) maxquotedrows(2)
l3 bindquotes(strict) maxquotedr(2)
l3 bindquotes(strict) maxquoted(2)
l3 bindquotes(strict) maxquotedrows
l3 bindquotes(strict) maxquotedrows(1.5)
l3 bindquotes(strict) maxquotedrows(all)
l3 bindquotes(strict) maxquotedrows(UNLIMITED)
l3 bindquotes(strict) maxquotedrows(2) maxquotedrows(3)
l3 bindquotes(strict) stripquotes(no) maxquotedrows(2)
l3 bindquotes(strict) stripquotes(no) maxquotedrows(3)
l3 bindquotes(strict) rowrange(5:) maxquotedrows(2)
l3 bindquotes(strict) varnames(5) maxquotedrows(2)
none bindquotes(strict)
two bindquotes(strict) maxquotedrows(4)
two bindquotes(strict) maxquotedrows(5)
crlf bindquotes(strict) maxquotedrows(2)
crlf bindquotes(strict) maxquotedrows(3)
blank bindquotes(strict) maxquotedrows(3)
blank bindquotes(strict) maxquotedrows(4)
doubled bindquotes(strict) maxquotedrows(2)
doubled bindquotes(strict) maxquotedrows(3)
inside bindquotes(strict) maxquotedrows(1)
inch bindquotes(strict)
open bindquotes(strict) maxquotedrows(2)
open bindquotes(strict) maxquotedrows(3)"
            .lines()
            .map(String::from),
    );
    check(
        "import_delimited_maxquotedrows",
        show,
        &commands.join("\n"),
        vec![
            ("l3.csv", lines(3)),
            ("l20.csv", lines(20)),
            ("l21.csv", lines(21)),
            ("two.csv", text("2,\"p\nq\nr\",\"s\nt\nu\"\n")),
            ("crlf.csv", text("2,\"p\r\nq\r\nr\",4\r\n")),
            ("blank.csv", text("2,\"p\n\n\nr\",4\n")),
            ("doubled.csv", text("2,\"p\"\"\nq\"\"\nr\",4\n")),
            ("inside.csv", text("2,p\"q\nr\",4\n")),
            // An inch mark binds everything behind it.
            (
                "inch.csv",
                format!("a,b,c\n2,5\" pipe,4\n{padding}{padding}").into_bytes(),
            ),
            ("open.csv", text("2,\"open,4\n")),
        ],
    );
}
