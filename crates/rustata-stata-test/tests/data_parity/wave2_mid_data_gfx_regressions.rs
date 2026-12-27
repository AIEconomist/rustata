//! Data, `gtools` and graphics-export P1 findings
//! #11-#16.
//!
//! - #11 `insheet` keeps integers beyond the `long` range exactly (`double`), so distinct
//!   account IDs such as `12345678901` / `12345678902` stay distinct;
//! - #12 `insheet` reads the first row as variable names only when Stata 19.5 does (some column
//!   has text there over numeric data), so an all-text headerless file keeps every row;
//! - #13 an explicit `insheet` varlist of the wrong width fails (`r(102)` / `r(103)`) instead of
//!   silently dropping columns, and `clear` has already emptied memory;
//! - #14 `contract [fw=]` drops zero-weight observations before forming groups (and before
//!   `zero`'s cross product);
//! - #15 `gstats winsor ..., gen() replace` keeps an existing target's storage type;
//! - #16 PNG export draws distinct glyphs for mathematical, Greek and currency symbols, and
//!   PDF / EPS encode them distinctly (Symbol-font runs).
//!
//! Adversarial review #2, track B adds:
//!
//! - #3 `insheet` reads the extended missing values `.a`-`.z` as numeric missing values with
//!   their exact tags, so a header over `1` / `.a` stays the variable name (two `byte`
//!   observations `1` and `.a`, not three string rows);
//! - #9 (this file's half) a live run never falls back to a golden: under
//!   `RUSTATA_STATA_MODE=live` a case fails when the Stata binary or the `gtools` reference
//!   install is missing, and an explicit `RUSTATA_GTOOLS_REFERENCE_HOME` that is not a usable
//!   install fails every case in every mode.
//!
//! Adds:
//!
//! - #5 `insheet` trims only ASCII spaces from unquoted fields, so CSV keys that differ by
//!   U+00A0 (or a tab, another control byte or other Unicode space) stay distinct;
//! - #6 (this file's half) a usable reference install is a complete one: its `stata.trk` must
//!   list `gtools` member files, every one present and non-empty, or every case fails closed in
//!   golden mode too.
//!
//! Adds:
//!
//! - #6 (this file's half) every listed member must also be a regular file (not a symlink) that
//!   the test user can open and read, so a non-empty member with mode `0o004` fails closed.
//!
//! #11-#15 and #3 are differential cases recorded black-box from Stata/SE 19.5
//! (`RUSTATA_STATA_MODE=live`; goldens `tests/differential/golden/w2mid_data_*.json`, re-recorded
//! with `RUSTATA_UPDATE_GOLDEN=1`). Only return codes, scalars and the final dataset are
//! compared. The `gstats winsor` case runs the SSC `gtools` package from the private reference
//! install `$RUSTATA_GTOOLS_REFERENCE_HOME` (default `$HOME/.cache/rustata-wave2-ado/gtools`),
//! never from the host `~/ado/plus`. Offline (golden) runs compare against the recorded goldens;
//! that is the offline mode itself, never a fallback of a live run.
//! #16 compares Rustata's own exported files in-process (decoded PNG pixels, PDF / EPS text
//! operators): the reference renderer's pixels are not comparable with Rustata's.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use rustata_kernel::StataSession;
use rustata_stata_test::{
    DiffCase, ENV_STATA_BIN, ENV_STATA_MODE, ENV_UPDATE_GOLDEN, ExecutionMode, GoldenStore,
    run_case_from_env, scalar_key, verify_tracked_package,
};

const REFERENCE_HOME_ENV: &str = "RUSTATA_GTOOLS_REFERENCE_HOME";
const REFERENCE_HOME_DEFAULT: &str = ".cache/rustata-wave2-ado/gtools";

// =============================================================================================
// Harness
// =============================================================================================

/// The private `gtools` reference install this test binary runs `stata-se` against.
#[derive(Debug, Clone, PartialEq, Eq)]
enum GtoolsReference {
    /// A usable install (`<home>/ado/plus/stata.trk` tracks `gtools` and every member file it
    /// lists is a present, non-empty, readable regular file); once resolved for the process, `HOME` points at it.
    Ready(PathBuf),
    /// No usable install at the DEFAULT location: a live case that needs `gtools` fails closed;
    /// offline cases compare against their goldens as usual.
    Absent(String),
    /// An explicit `RUSTATA_GTOOLS_REFERENCE_HOME` that is not a usable install: every case
    /// fails closed, in every mode (an explicit override never falls back or skips).
    Invalid(String),
}

/// Why `home` is not a usable `gtools` reference install (`Ok`: usable). A `stata.trk` entry
/// alone is not enough: it must list at least one member file, and every listed member must be
/// a non-empty regular file (see [`verify_tracked_package`]).
fn gtools_install_problem(home: &Path) -> Result<(), String> {
    if !home.is_dir() {
        return Err("is not a directory".to_string());
    }
    verify_tracked_package(&home.join("ado").join("plus"), "gtools")
}

/// Resolve the reference install from the explicit `RUSTATA_GTOOLS_REFERENCE_HOME` value
/// (`explicit`, which never falls back) or, without one, `<home>/.cache/rustata-wave2-ado/gtools`.
/// Pure: reads the file system only.
fn resolve_gtools_reference(explicit: Option<OsString>, home: Option<OsString>) -> GtoolsReference {
    if let Some(value) = explicit {
        if value.is_empty() {
            return GtoolsReference::Invalid(format!(
                "{REFERENCE_HOME_ENV} is set but empty: an explicit reference install never \
                 falls back to a golden (fail closed)"
            ));
        }
        let dir = PathBuf::from(value);
        return match gtools_install_problem(&dir) {
            Ok(()) => GtoolsReference::Ready(dir),
            Err(why) => GtoolsReference::Invalid(format!(
                "{REFERENCE_HOME_ENV}={} {why}: an explicit reference install never falls back \
                 to a golden (fail closed)",
                dir.display()
            )),
        };
    }
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return GtoolsReference::Absent(format!(
            "HOME is unset and {REFERENCE_HOME_ENV} is not set"
        ));
    };
    let dir = PathBuf::from(home).join(REFERENCE_HOME_DEFAULT);
    match gtools_install_problem(&dir) {
        Ok(()) => GtoolsReference::Ready(dir),
        Err(why) => GtoolsReference::Absent(format!(
            "the default reference install {} {why} (set {REFERENCE_HOME_ENV})",
            dir.display()
        )),
    }
}

/// The process-wide reference install resolved once without mutating process `HOME`; attached
/// per case via [`DiffCase::with_reference_plus_dir`].
fn reference_state() -> &'static GtoolsReference {
    static STATE: OnceLock<GtoolsReference> = OnceLock::new();
    STATE.get_or_init(|| {
        resolve_gtools_reference(env::var_os(REFERENCE_HOME_ENV), env::var_os("HOME"))
    })
}

/// Run `case` under `RUSTATA_STATA_MODE`: live against stata-se, else against its golden. Never
/// a silent golden fallback: an invalid explicit `RUSTATA_GTOOLS_REFERENCE_HOME` fails every
/// case, and a live case fails when its reference package or the Stata binary is missing.
fn run(mut case: DiffCase) {
    let reference = reference_state();
    if let GtoolsReference::Invalid(why) = reference {
        panic!("{}: {why}", case.case_id);
    }
    let mode = ExecutionMode::from_env()
        .unwrap_or_else(|err| panic!("{}: invalid {ENV_STATA_MODE}: {err}", case.case_id));
    if mode == ExecutionMode::Live && !case.reference_ssc_packages.is_empty() {
        match reference {
            GtoolsReference::Ready(home) => {
                case = case.with_reference_plus_dir(home.join("ado").join("plus"));
            }
            GtoolsReference::Absent(why) => {
                panic!(
                    "{}: {ENV_STATA_MODE}=live requires the gtools reference install, but {why}: a live \
                     run never falls back to its golden (fail closed)",
                    case.case_id
                );
            }
            GtoolsReference::Invalid(why) => panic!("{}: {why}", case.case_id),
        }
    }
    if let Err(err) = run_case_from_env(&case, &GoldenStore::workspace_default()) {
        panic!(
            "{}: Stata/SE 19.5 and Rustata must agree: {err}",
            case.case_id
        );
    }
}

/// Names of every `scalar NAME = ...` assignment in `script` (in order, deduplicated).
fn assigned_scalars(script: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in script.lines() {
        let Some(rest) = line.trim_start().strip_prefix("scalar ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_string());
        }
    }
    names
}

/// Case comparing the final dataset (data, types, formats, labels, value labels,
/// characteristics, sort order) plus every assigned scalar.
fn data_case(case_id: &str, script: &str) -> DiffCase {
    let names = assigned_scalars(script);
    assert!(
        names.len() <= 140,
        "{case_id}: {} scalars; split the case",
        names.len()
    );
    DiffCase::new(case_id, script)
        .require_scalars(names.iter().map(|n| scalar_key::scalar(n)))
        .compare_dataset(true)
}

/// Stata lines writing `lines` (one per text line) to `file`.
fn write_file(file: &str, lines: &[&str]) -> String {
    let mut s = format!("file open fh using \"{file}\", write replace text\n");
    for line in lines {
        s.push_str(&format!("file write fh `\"{line}\"' _n\n"));
    }
    s.push_str("file close fh\n");
    s
}

/// Stata lines importing `file` with `options` into a cleared dataset and recording the return
/// code, `_N`, `c(k)`, the variable list, and the first variable's type and label as
/// `<stat>_<tag>` scalars.
fn import_and_grab(tag: &str, file: &str, options: &str) -> String {
    format!(
        r#"clear
cap noisily insheet using "{file}", clear {options}
scalar rc_{tag} = _rc
scalar N_{tag} = _N
scalar K_{tag} = c(k)
local vl ""
capture unab vl : _all
scalar V_{tag} = "`vl'"
local v1 : word 1 of `vl'
scalar T_{tag} = ""
scalar L_{tag} = ""
if "`v1'" != "" {{
    local t : type `v1'
    scalar T_{tag} = "`t'"
    local l : variable label `v1'
    scalar L_{tag} = `"`l'"'
}}
"#
    )
}

/// A header-inference case: each `(tag, lines)` file is written and imported without
/// `names` / `nonames`; the final dataset is the import of `last`.
fn header_case(case_id: &str, files: &[(&str, &[&str])], last: &str) -> DiffCase {
    let mut script = String::from("clear\n");
    for (tag, lines) in files {
        script.push_str(&write_file(&format!("{tag}.csv"), lines));
        script.push_str(&import_and_grab(tag, &format!("{tag}.csv"), ""));
    }
    script.push_str(&format!("clear\ninsheet using \"{last}.csv\", clear\n"));
    data_case(case_id, &script)
}

// =============================================================================================
// #11 insheet storage types
// =============================================================================================

/// Columns of `num.csv`: integers inside and beyond each integer type's range, fractions,
/// exponents, values beyond the `float` range, and mixtures of these.
const NUM_HEADER: &str = "a,b,c,d,e,f,g,h,i,j,k,l,m,n,o,p,q,r,s,t,u,v,w,x,y,z";
const NUM_ROW1: &str = "12345678901,16777216,2147483620,2147483621,-2147483647,-2147483648,1.5,\
0.1,1.23456789,16777217.5,1e10,1e39,16777217,100,-127,32740,1.0,123456789012345678,0.30000001,\
-12345678901,1e-5,9007199254740993,3.4e38,16777218,123456.7,1234567.8";
const NUM_ROW2: &str = "12345678902,16777217,1,1,1,1,2.25,0.2,2,1,1,1,0.5,101,-128,32741,2.0,1,1,\
1,1,1,1,0.5,1,1";
/// `num2.csv`: huge integers next to fractions, huge fractions, `d` exponents and other number
/// spellings.
const NUM2_HEADER: &str = "a,b,c,d,e,f,g,h,i,j,k,l,m,n,o,p";
const NUM2_ROW1: &str = "12345678901,1e39,12345678901.5,-12345678901.5,1e2,-0,1.5e3,.5,+5,5., 7 ,\
3.4e38,1e40,0x10,1d2,2147483620.5";
const NUM2_ROW2: &str = "0.5,0.5,1,1,1,1,1,1,1,1,1,0.5,1,1,1,1";

#[test]
fn insheet_keeps_integers_beyond_long_exact() {
    let mut script = String::from("clear\n");
    // The review's repro: two account IDs that differ only in the last digit.
    script.push_str(&write_file(
        "accounts.csv",
        &["account", "12345678901", "12345678902"],
    ));
    script.push_str(
        r#"insheet using "accounts.csv", clear
local t : type account
scalar acct_type = "`t'"
scalar acct_1 = account[1]
scalar acct_2 = account[2]
scalar acct_gap = account[2] - account[1]
"#,
    );
    script.push_str(&write_file("num.csv", &[NUM_HEADER, NUM_ROW1, NUM_ROW2]));
    script.push_str(&write_file(
        "num2.csv",
        &[NUM2_HEADER, NUM2_ROW1, NUM2_ROW2],
    ));
    script.push_str(
        r#"insheet using "num.csv", clear double
local types ""
foreach v of varlist _all {
    local t : type `v'
    local types "`types' `t'"
}
scalar dbl_types = "`types'"
insheet using "num2.csv", clear
"#,
    );
    for c in "abcdefghijklmnop".chars() {
        script.push_str(&format!(
            "local t : type {c}\nscalar n2t_{c} = \"`t'\"\nscalar n2v_{c} = -999\n\
             capture confirm numeric variable {c}\nif _rc == 0 {{\n    scalar n2v_{c} = {c}[1]\n}}\n"
        ));
    }
    // The final dataset (types and values) is the plain import of `num.csv`.
    script.push_str("insheet using \"num.csv\", clear\n");
    run(data_case("w2mid_data_insheet_storage", &script));
}

// =============================================================================================
// #12 insheet header inference
// =============================================================================================

#[test]
fn insheet_header_inference_matches_stata() {
    let files: &[(&str, &[&str])] = &[
        // The review's repro: an all-text headerless file keeps all three rows.
        ("names", &["Boston,MA", "Newark,NJ", "Miami,FL"]),
        ("h2", &["name,age", "Alice,30", "Bob,40"]),
        ("h3", &["city,state", "Boston,MA", "Miami,FL"]),
        ("h4", &["x", "1", "2"]),
        ("h6", &["1,2", "3,4"]),
        ("h7", &["Boston,MA"]),
        ("h8", &["New York,NY", "Boston,MA"]),
        ("h9", &[r#""city","state""#, r#""Boston","MA""#]),
        ("h10", &["a,a", "b,c"]),
        ("h11", &["city,n", "Boston,1", "Miami,2"]),
        ("h13", &["x,y", "1,b", "2,c"]),
        ("h14", &["a,,c", "1,2,3"]),
        ("h15", &["1,a", "2,b"]),
        ("h16", &["name,age", "Alice,thirty"]),
        ("h17", &["name", "Alice"]),
        ("h19", &["x,y", "1,2", "a,b"]),
        ("h20", &["a,1", "b,2", "c,3"]),
    ];
    run(header_case("w2mid_data_insheet_header", files, "names"));
}

#[test]
fn insheet_header_edge_rows_match_stata() {
    let files: &[(&str, &[&str])] = &[
        ("h21", &["name,age", "Alice,", "Bob,"]),
        ("h22", &["_x,y2", "a,b"]),
        ("h24", &["name,age"]),
        ("h25", &["x,y", ",", "1,2"]),
        ("h26", &["x,y", "a,2", "b,c"]),
        ("h29", &["x,y", "1,", ",2"]),
        ("h30", &["name,1", "Alice,2"]),
        ("h31", &["x,y", ".,."]),
        ("h32", &["x,y", "NA,1"]),
        ("h33", &["city,state", "Boston,MA", "1,2"]),
        ("h34", &["Boston,MA", "Newark,1"]),
        ("h36", &["x", ""]),
        ("g1", &["1,2"]),
        ("g2", &["a,1"]),
        ("g3", &[",y", "1,2"]),
        ("g4", &[",", "1,2"]),
        ("g5", &["x,y", "1,2", "", "3,4"]),
        ("g8", &[".,y", "1,2"]),
        ("g12", &["x,y", " ,2"]),
        ("m12", &["x,1", "2,3"]),
        ("d2", &["v,w", "1d2,2"]),
    ];
    run(header_case("w2mid_data_insheet_header_edges", files, "h34"));
}

#[test]
fn insheet_header_names_match_stata() {
    let files: &[(&str, &[&str])] = &[
        ("m1", &["#x,y", "1,2"]),
        ("m2", &["x-y,y", "1,2"]),
        ("m3", &["if,y", "1,2"]),
        ("m4", &["_n,y", "1,2"]),
        ("m5", &["byte,y", "1,2"]),
        ("m6", &["abcdefghijklmnopqrstuvwxyzabcdefghij,y", "1,2"]),
        ("m7", &["a b,ab", "1,2"]),
        ("m8", &["X,x", "1,2"]),
        ("m9", &["x,v1", "1,2"]),
        ("m11", &["x,x", "1,2"]),
        ("m13", &["in,y", "1,2"]),
        ("m14", &["_all,y", "1,2"]),
        ("m15", &["12ab3,y", "1,2"]),
        ("m16", &["Name,y", "1,2"]),
        ("m17", &["2x,y", "1,2"]),
        ("m18", &["1x,2y", "1,2"]),
    ];
    let mut script = String::from("clear\n");
    for (tag, lines) in files {
        script.push_str(&write_file(&format!("{tag}.csv"), lines));
        script.push_str(&import_and_grab(tag, &format!("{tag}.csv"), ""));
    }
    // Forced names / no names on the all-text file, and `case`.
    script.push_str(&write_file(
        "names.csv",
        &["Boston,MA", "Newark,NJ", "Miami,FL"],
    ));
    script.push_str(&import_and_grab("fn", "names.csv", "names"));
    script.push_str(&import_and_grab("fx", "names.csv", "nonames"));
    script.push_str(&import_and_grab("fc", "m16.csv", "case"));
    script.push_str("clear\ninsheet using \"m15.csv\", clear\n");
    run(data_case("w2mid_data_insheet_header_names", &script));
}

// =============================================================================================
// #13 insheet varlist width
// =============================================================================================

#[test]
fn insheet_varlist_width_must_match_the_file() {
    let mut script = String::from("clear\n");
    script.push_str(&write_file("two.csv", &["1,5", "2,6"]));
    script.push_str(&write_file("hdr.csv", &["x,y", "1,2"]));
    script.push_str(&write_file("rag.csv", &["1,2", "3,4,5"]));
    let attempts: &[(&str, bool, &str)] = &[
        // (tag, start with data in memory, command)
        ("a", false, "insheet a using \"two.csv\", nonames clear"),
        ("b", true, "insheet a using \"two.csv\", nonames clear"),
        ("c", false, "insheet a b c using \"two.csv\", nonames clear"),
        ("d", false, "insheet a using \"two.csv\", clear"),
        ("e", false, "insheet a using \"hdr.csv\", clear"),
        ("f", false, "insheet a b c using \"hdr.csv\", clear"),
        ("g", false, "insheet a b using \"hdr.csv\", clear"),
        ("h", true, "insheet a using \"two.csv\", nonames"),
        ("i", false, "insheet a a using \"two.csv\", nonames clear"),
        ("j", true, "insheet 1a b using \"two.csv\", nonames clear"),
        ("k", false, "insheet using \"rag.csv\", nonames clear"),
        ("l", false, "insheet a b using \"rag.csv\", nonames clear"),
        ("m", false, "insheet a b c using \"rag.csv\", nonames clear"),
        ("n", true, "insheet a b c using \"two.csv\", nonames clear"),
        ("o", false, "insheet a b using \"hdr.csv\", clear names"),
        ("p", false, "insheet a using \"hdr.csv\", clear nonames"),
        ("q", true, "insheet a-c using \"two.csv\", nonames clear"),
        ("r", true, "insheet using \"nosuch.csv\", clear"),
        (
            "s",
            true,
            "insheet a b using \"two.csv\", nonames clear bogus",
        ),
        (
            "t",
            true,
            "insheet a b using \"two.csv\", nonames clear delimiter(\"ab\")",
        ),
        ("u", true, "insheet if b using \"two.csv\", nonames clear"),
        ("v", true, "insheet using \"two.csv\""),
        ("w", true, "insheet in b using \"two.csv\", nonames clear"),
        ("x", true, "insheet using \"two.csv\" if 1, nonames clear"),
        ("y", true, "insheet using \"two.csv\" in 1/2, nonames clear"),
        ("z", true, "insheet a if b using \"two.csv\", nonames clear"),
        ("aa", true, "insheet a b, nonames clear"),
        (
            "ab",
            true,
            "insheet byte b using \"two.csv\", nonames clear",
        ),
        (
            "ac",
            true,
            "insheet a b using \"two.csv\" extra, nonames clear",
        ),
    ];
    for (tag, with_data, command) in attempts {
        script.push_str("clear\n");
        if *with_data {
            script.push_str("set obs 3\ngen z = 1\n");
        }
        script.push_str(&format!(
            "cap noisily {command}\nscalar rc_{tag} = _rc\nscalar n_{tag} = _N\nscalar k_{tag} = c(k)\n"
        ));
    }
    script.push_str(
        r#"clear
insheet a b using "two.csv", nonames clear
scalar ok_a2 = a[2]
scalar ok_b2 = b[2]
"#,
    );
    run(data_case("w2mid_data_insheet_varlist_width", &script));
}

// =============================================================================================
// insheet extended missing values
// =============================================================================================

/// Stata lines importing `file` with `options` and recording its return code as `rc_<tag>` and
/// the whole result as the string scalar `D_<tag>`: `_N`, `c(k)`, then every variable's name,
/// type, label and values (numbers through `string()`, which spells `.a` as `.a`; strings in
/// `<>`), so a lost or retagged extended missing value shows.
fn import_and_describe(tag: &str, file: &str, options: &str) -> String {
    const TEMPLATE: &str = r#"clear
cap noisily insheet using "FILE", clear OPTIONS
scalar rc_TAG = _rc
local d "N=`=_N' K=`=c(k)'"
if c(k) > 0 {
    foreach v of varlist _all {
        local t : type `v'
        local l : variable label `v'
        local d `"`d' | `v' `t' [`l']:"'
        forvalues i = 1/`=_N' {
            cap confirm numeric variable `v'
            if _rc == 0 {
                local d `"`d' `=string(`v'[`i'], "%21.0g")'"'
            }
            else {
                local s = `v'[`i']
                local d `"`d' <`s'>"'
            }
        }
    }
}
scalar D_TAG = `"`d'"'
"#;
    TEMPLATE
        .replace("FILE", file)
        .replace("OPTIONS", options)
        .replace("TAG", tag)
}

/// An extended-missing case: each `(tag, lines, options)` file is written, imported and
/// described ([`import_and_describe`]); `tail` (Stata lines) ends the script, and the final
/// dataset is compared too.
fn ext_missing_case(case_id: &str, files: &[(&str, &[&str], &str)], tail: &str) -> DiffCase {
    let mut script = String::from("clear\n");
    for (tag, lines, options) in files {
        let file = format!("{tag}.csv");
        script.push_str(&write_file(&file, lines));
        script.push_str(&import_and_describe(tag, &file, options));
    }
    script.push_str(tail);
    data_case(case_id, &script)
}

/// The review's repro: `x` over `1` / `.a` reads as two `byte` observations, `1` and `.a`
/// (Rustata read three `str` rows), plus every numeric reading of `.`, `.a`-`.z` and blanks:
/// header inference (`.` and `.a` in the first row are values, a blank there is text), the
/// storage type next to integers, fractions, huge numbers and the `double` option, all-missing
/// columns and the `names` option.
#[test]
fn insheet_extended_missing_values_match_stata() {
    let files: &[(&str, &[&str], &str)] = &[
        ("p1", &["x", "1", ".a"], ""),
        ("p2", &["x", ".a"], ""),
        ("p4", &["x", " .b ", "1"], ""),
        ("p5", &["x", ".z", "1.5"], ""),
        ("p6", &["x", ".a", "12345678901"], ""),
        ("p7", &["x", ".a", ".b", "."], ""),
        ("p9", &[".a,y", "1,2"], ""),
        ("p10", &[".a", "1"], ""),
        ("p11", &[".a,.b", "1,2"], ""),
        ("p12", &[".a", ".b"], ""),
        ("q17", &["x", ".a", "100", "101"], ""),
        ("q20", &["x", "1", ".a"], "double"),
        ("q23", &["1", ".a"], ""),
        ("q25", &["x", ".a"], "names"),
        ("r27", &["1,2", ".a,.b"], ""),
        ("r28", &["x,y", ".a,", ",.b"], ""),
        ("r29", &[".,y", ".a,1"], ""),
        ("r32", &["x", ".a", "1.5"], "double"),
        ("r33", &["x", ".a", "-128"], ""),
        ("r34", &["x", ".a", "1e39"], ""),
        ("t1", &[".", "1"], ""),
        ("t2", &[".,.", "1,2"], ""),
        ("t12", &["x,y", ".a,b", ".b,c"], ""),
        ("w1", &[" .a", "1"], ""),
        ("w4", &["x,y", ".a,.b"], ""),
        ("w5", &["x,y", ".a,.b"], "double"),
        ("w6", &["x", ".a", "32741"], ""),
        ("w7", &["x", ".a", "2147483621"], ""),
        ("w9", &["x", ".", ".a", ""], ""),
        ("v12", &["x,y", "1,.y", "2,.x"], "case"),
        ("v13", &["x", ".a", "1"], "double"),
        (
            "az",
            &[
                "a,b,c,d,e,f,g,h,i,j,k,l,m,n,o,p,q,r,s,t,u,v,w,x,y,z",
                ".a,.b,.c,.d,.e,.f,.g,.h,.i,.j,.k,.l,.m,.n,.o,.p,.q,.r,.s,.t,.u,.v,.w,.x,.y,.z",
                "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26",
            ],
            "",
        ),
    ];
    let mut tail = write_file("accounts.csv", &["x", "1", ".a"]);
    tail.push_str(
        r#"insheet using "accounts.csv", clear
scalar acct_n = _N
local t : type x
scalar acct_type = "`t'"
scalar acct_1 = x[1]
scalar acct_2 = x[2]
scalar acct_is_a = x[2] == .a
"#,
    );
    run(ext_missing_case(
        "w2mid_data_insheet_ext_missing",
        files,
        &tail,
    ));
}

/// Fields that only look like missing values stay text (`.A`, `.aa`, `-.a`, `._`, `.a1`, `. a`,
/// `..`), and in a string column a missing cell does not widen the column: its `.a` is cut to
/// the width the other cells set (`b` / `.a` is `str1` `"b"` / `"."`), while number cells keep
/// their text (`1.50`, `1e3`, `007`).
#[test]
fn insheet_extended_missing_text_and_string_columns_match_stata() {
    let files: &[(&str, &[&str], &str)] = &[
        ("p3", &["x", ".A", "1"], ""),
        ("p8", &["x,y", "1,.a", "2,b"], ""),
        ("q13", &["x", ".aa", "1"], ""),
        ("q14", &["x", "-.a", "1"], ""),
        ("q16", &["x", "._", "1"], ""),
        ("q18", &["x", ".a1", "1"], ""),
        ("q21", &["x", ". a", "1"], ""),
        ("q24", &[".a", "x"], ""),
        ("q26", &["x", ".a"], "nonames"),
        ("r30", &["x", ".a.", "1"], ""),
        ("r31", &["x", "+.a", "1"], ""),
        ("r35", &["x", ".a", "abc"], ""),
        ("r36", &[".A,y", "1,2"], ""),
        ("r37", &["x", ".Z", ".z"], ""),
        ("r38", &["x", "..", "1"], ""),
        ("s1", &["x,y", "1,12345", "2,b"], ""),
        ("s2", &["x,y", "1,1.50", "2,b"], ""),
        ("s3", &["x,y", "1,.", "2,b"], ""),
        ("s4", &["x,y", "1,.a", "2,bb"], ""),
        ("s5", &["x,y", "1,b", "2,.a"], ""),
        ("s6", &["x,y", "1,1e3", "2,b"], ""),
        ("s8", &["x", ".a", "abc"], "nonames"),
        ("s10", &["x,y", "1,.abc", "2,b"], ""),
        ("s12", &["x,y", "1,-5", "2,b"], ""),
        ("s13", &["x,y", "1,", "2,b"], ""),
        ("t5", &[".b", "abc"], ""),
        ("t11", &["x", "1", ".a"], "nonames"),
        ("t13", &["x", "1.5", ".a", "abcd"], "nonames"),
        ("t14", &["x", "007", "b"], ""),
        ("t15", &["7,y", "1,2"], ""),
        ("t16", &["x,y", "1,0x10", "2,b"], ""),
        ("t17", &["x,y", "1,1d2", "2,b"], ""),
        ("t18", &["x,y", "1,.z", "2,b", "3,.a"], ""),
        ("w10", &["x,y", "1,.a", "2,b"], "nonames"),
    ];
    let mut tail = write_file("last.csv", &["x,y", "1,.z", "2,b", "3,.a"]);
    tail.push_str("insheet using \"last.csv\", clear\n");
    run(ext_missing_case(
        "w2mid_data_insheet_ext_missing_text",
        files,
        &tail,
    ));
}

/// Blanks and quotes: an unquoted field loses its surrounding blanks (` .b ` is `.b`, ` b` is
/// `b`, though `b  ` still makes the column `str3`); a quoted field keeps them, so `" .a"`,
/// `"7 "` and `"  "` are text while `".a"` and `" 7"` are values; a quoted header keeps its
/// blanks in the label; tab and `delimiter()` files read `.a` alike.
#[test]
fn insheet_extended_missing_quotes_and_blanks_match_stata() {
    let files: &[(&str, &[&str], &str)] = &[
        ("q15", &["x", r#"".a""#, "1"], ""),
        ("t10", &["x", r#"" .a""#, "1"], ""),
        ("u1", &["x,y", "1, b", "2,c"], ""),
        ("u2", &["x,y", "1,b  ", "2,c"], ""),
        ("u3", &["x,y", r#"1," b""#, "2,c"], ""),
        ("u4", &["x", r#"" 7""#, "1"], ""),
        ("u5", &["x", r#""7""#, "1"], ""),
        ("u6", &["x,y", "1, 7", "2,bbbb"], ""),
        ("u7", &["x", " .a ", "abc"], "nonames"),
        ("u10", &["x,y", "1, . ", "2,bb"], ""),
        ("u11", &["x,y", "1,.a", "2,b", "3,cc"], ""),
        ("u12", &["x", r#"".a ""#, "1"], ""),
        ("u13", &["x,y", r#"1,".a""#, "2,b"], ""),
        ("u14", &["x", "  .z", "2"], ""),
        ("s9", &["x,y", "1, .a", "2,bbb"], ""),
        ("w2", &[". ,y", "1,2"], ""),
        ("w3", &[r#"".""#, "1"], ""),
        ("w8", &[r#"".a",y"#, "1,2"], ""),
        ("v1", &["x", r#"" .""#, "1"], ""),
        ("v2", &["x", r#""7 ""#, "1"], ""),
        ("v3", &["x", r#""  ""#, "1"], ""),
        ("v5", &["x,y", r#".a,"b""#, ".b,c"], ""),
        ("v6", &[r#"" .a",y"#, "1,2"], ""),
        ("v8", &["x;y", ".a;1", ".q;2"], r#"delimiter(";")"#),
        ("v9", &["x", r#"".a""#, r#"".b""#], ""),
        ("v10", &[r#""x""#, r#""1""#, r#"".z""#], ""),
        ("v11", &["x", ".a", r#"" 7""#, "abcdef"], ""),
        ("v14", &["x", r#""""#, "1"], ""),
    ];
    let tail = r#"file open fh using "tab.csv", write replace text
file write fh "x" _tab "y" _n
file write fh ".a" _tab "1" _n
file write fh " .b " _tab ".z" _n
file close fh
clear
insheet using "tab.csv", clear
scalar tab_n = _N
scalar tab_x1 = x[1]
scalar tab_x2 = x[2]
scalar tab_y2 = y[2]
"#;
    run(ext_missing_case(
        "w2mid_data_insheet_ext_missing_quotes",
        files,
        tail,
    ));
}

// =============================================================================================
// #14 contract with zero frequency weights
// =============================================================================================

#[test]
fn contract_drops_zero_frequency_weights() {
    let script = r#"clear
set obs 4
gen g1 = cond(_n<=2,1,2)
gen g2 = cond(mod(_n,2),1,2)
gen w = cond(_n==2|_n==3,0,1)
preserve
contract g1 g2 [fw=w], zero percent(p) cpercent(cp) cfreq(cf)
scalar b_n = _N
scalar b_f1 = _freq[1]
scalar b_f2 = _freq[2]
scalar b_f3 = _freq[3]
scalar b_f4 = _freq[4]
scalar b_p1 = p[1]
scalar b_cp4 = cp[4]
scalar b_cf4 = cf[4]
restore, preserve
contract g1 g2 [fw=w]
scalar c_n = _N
scalar c_g1_2 = g1[2]
scalar c_g2_2 = g2[2]
scalar c_f2 = _freq[2]
restore
clear
set obs 3
gen g1 = _n
gen g2 = cond(_n==3, 2, 1)
gen w = cond(_n==2,0,1)
preserve
contract g1 g2 [fw=w], zero
scalar d_n = _N
scalar d_g1_2 = g1[2]
scalar d_g1_3 = g1[3]
scalar d_g2_2 = g2[2]
scalar d_f2 = _freq[2]
restore, preserve
contract g1 g2 [fw=w]
scalar e_n = _N
restore, preserve
cap noisily contract g1, zero
scalar e1_rc = _rc
scalar e1_n = _N
restore
replace w = 0
preserve
cap noisily contract g1 g2 [fw=w]
scalar f_rc = _rc
scalar f_n = _N
restore, preserve
cap noisily contract g1 g2 [fw=w], zero
scalar g_rc = _rc
scalar g_n = _N
restore
replace w = -1 in 2
replace w = 1 in 1
replace w = 1 in 3
preserve
cap noisily contract g1 g2 [fw=w]
scalar h_rc = _rc
restore
replace w = 1.5 in 2
preserve
cap noisily contract g1 g2 [fw=w]
scalar i_rc = _rc
restore
replace w = . in 2
preserve
contract g1 g2 [fw=w]
scalar j_n = _N
restore, preserve
contract g1 g2 [fw=w], zero
scalar k_n = _N
restore
replace w = 0 in 2
replace g2 = . in 2
preserve
contract g1 g2 [fw=w], nomiss
scalar l_n = _N
restore, preserve
contract g1 g2 [fw=w], zero nomiss
scalar m_n = _N
restore, preserve
contract g1 g2 [fw=w] if g1 > 1
scalar n_n = _N
restore, preserve
contract g1 [fw=w], freq(n) percent(pc)
scalar o_n = _N
scalar o_pc1 = pc[1]
scalar o_n2 = n[2]
restore
replace w = -1 in 3
preserve
contract g1 g2 [fw=w] in 1/2
scalar q_n = _N
restore
clear
set obs 3
gen grp = _n
gen w = cond(_n==2,0,1)
preserve
cap noisily contract grp [fw=w], zero
scalar z_rc = _rc
restore
contract grp [fw=w]
scalar a_n = _N
scalar a_g1 = grp[1]
scalar a_g2 = grp[2]
scalar a_f1 = _freq[1]
scalar a_f2 = _freq[2]
"#;
    run(data_case("w2mid_data_contract_zero_weights", script));
}

// =============================================================================================
// #15 gstats winsor target storage type
// =============================================================================================

#[test]
fn gstats_winsor_replace_keeps_the_target_type() {
    let script = r#"clear
set obs 10
gen byte x = _n
gen x2 = x
gen int x3 = x * 1000
gen double y = 100
cap noisily gstats winsor x if x<6, gen(y) replace cuts(20 80)
scalar b_rc = _rc
local t : type y
scalar b_t = "`t'"
scalar b_1 = y[1]
scalar b_5 = y[5]
scalar b_6 = y[6]
drop y
gen byte y = 100
cap noisily gstats winsor x if x<6, gen(y) replace cuts(20 80)
local t : type y
scalar c_t = "`t'"
scalar c_1 = y[1]
scalar c_5 = y[5]
scalar c_6 = y[6]
drop y
gen int y = 100
cap noisily gstats winsor x if x<6, gen(y) replace cuts(20 80)
local t : type y
scalar d_t = "`t'"
scalar d_5 = y[5]
drop y
cap noisily gstats winsor x if x<6, gen(y) cuts(20 80)
local t : type y
scalar e_t = "`t'"
scalar e_1 = y[1]
scalar e_5 = y[5]
scalar e_6 = y[6]
drop y
cap noisily gstats winsor x if x<6, replace cuts(20 80)
scalar f_rc = _rc
scalar f_5 = x[5]
local l : variable label x
scalar f_l = "`l'"
label variable x ""
cap noisily gstats winsor x in 1/5, replace cuts(20 80)
scalar f2_rc = _rc
scalar f2_5 = x[5]
local l : variable label x
scalar f2_l = "`l'"
label variable x2 "orig"
format x2 %6.2f
cap noisily gstats winsor x2 if x<6, replace cuts(20 80) label
scalar f3_rc = _rc
scalar f3_5 = x2[5]
local l : variable label x2
scalar f3_l = "`l'"
local f : format x2
scalar f3_f = "`f'"
label variable x ""
label variable x2 ""
format x2 %9.0g
cap noisily gstats winsor x x2 if x<6, replace cuts(20 80)
scalar f4_rc = _rc
local l : variable label x
scalar f4_lx = "`l'"
local l : variable label x2
scalar f4_lx2 = "`l'"
gen str3 y = "a"
cap noisily gstats winsor x if x<6, gen(y) replace cuts(20 80)
scalar g_rc = _rc
local t : type y
scalar g_t = "`t'"
scalar g_1 = y[1]
drop y
gen float x_w = 7
cap noisily gstats winsor x, replace cuts(20 80) suffix(_w)
scalar h_rc = _rc
local t : type x_w
scalar h_t = "`t'"
scalar h_1 = x_w[1]
scalar h_10 = x_w[10]
drop x_w
gen long y = 100
cap noisily gstats winsor x, gen(y) replace cuts(15 85)
local t : type y
scalar i_t = "`t'"
scalar i_1 = y[1]
scalar i_10 = y[10]
drop y
gen float y = 100
cap noisily gstats winsor x if x<6, gen(y) replace cuts(20 80) trim
local t : type y
scalar j_t = "`t'"
scalar j_1 = y[1]
scalar j_3 = y[3]
scalar j_6 = y[6]
drop y
gen byte y = 100
cap noisily gstats winsor x2 if x<6, gen(y) replace cuts(20 80)
local t : type y
scalar k_t = "`t'"
scalar k_1 = y[1]
scalar k_5 = y[5]
drop y
gen float y = 100
gen int z = 5
cap noisily gstats winsor x x2 if x<6, gen(y z) replace cuts(20 80)
local t : type y
scalar l_ty = "`t'"
local t : type z
scalar l_tz = "`t'"
scalar l_y5 = y[5]
scalar l_z5 = z[5]
scalar l_z1 = z[1]
drop y z
gen byte y = 1
cap noisily gstats winsor x3, gen(y) replace cuts(20 80)
local t : type y
scalar m_t = "`t'"
scalar m_1 = y[1]
scalar m_10 = y[10]
drop y
gen byte xb = _n
cap noisily gstats winsor xb, replace cuts(20 80)
scalar n_rc = _rc
local t : type xb
scalar n_t = "`t'"
scalar n_1 = xb[1]
scalar n_10 = xb[10]
drop xb
* The review's repro: replacing a float target keeps the fractional cutoff.
gen y = 100
label variable y "ylab"
format y %5.1f
gstats winsor x if x<6, gen(y) replace cuts(20 80)
local t : type y
scalar a_t = "`t'"
scalar a_1 = y[1]
scalar a_5 = y[5]
scalar a_6 = y[6]
scalar a_10 = y[10]
"#;
    run(data_case("w2mid_data_gstats_winsor_target_type", script)
        .with_reference_ssc_packages(["gtools"]));
}

// =============================================================================================
// insheet trims only ASCII spaces from unquoted fields
// =============================================================================================

/// The whitespace-like bytes around unquoted `insheet` fields, by tag: Stata trims only the
/// ASCII space, so CSV keys differing by any other of these stay distinct.
const INSHEET_PADS: &[(&str, &[u8])] = &[
    ("sp", b" "),
    ("tab", b"\t"),
    ("vt", b"\x0b"),
    ("ff", b"\x0c"),
    ("nb", b"\xc2\xa0"),
    ("em", b"\xe2\x80\x83"),
    ("nel", b"\xc2\x85"),
    ("ide", b"\xe3\x80\x80"),
    ("nul", b"\x00"),
    ("ctl", b"\x01"),
    ("x1f", b"\x1f"),
];

/// The review's repro (`Paris` and `Paris` + U+00A0 are two keys in Stata), imported last so it
/// is the compared dataset.
const INSHEET_NBSP_REPRO: &[u8] = b"city,n\nParis,1\nParis\xc2\xa0,2\n";

/// An `insheet` case over the `pads`: per pad, a string column (`s_`), a numeric field (`n_`), a
/// quoted numeric field (`q_`) and a header (`h_`) padded by it, observing the return code, the
/// storage type, the string lengths and the variable names; then the repro, `contract`ed.
fn insheet_pad_case(case_id: &str, pads: &[(&str, &[u8])]) -> DiffCase {
    let mut script = String::from("clear\n");
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for (tag, c) in pads {
        let c = *c;
        let file = |parts: &[&[u8]]| parts.concat();
        files.push((
            format!("s_{tag}.csv"),
            file(&[
                b"city,n\nParis",
                c,
                b",1\n",
                c,
                b"Paris,2\nParis,3\n",
                c,
                b"P",
                c,
                b"x",
                c,
                b",4\n",
            ]),
        ));
        files.push((
            format!("n_{tag}.csv"),
            file(&[b"a,b\n1,x\n", c, b"7", c, b",y\n"]),
        ));
        files.push((
            format!("q_{tag}.csv"),
            file(&[b"a,b\n1,x\n\"", c, b"7\",y\n"]),
        ));
        files.push((format!("h_{tag}.csv"), file(&[c, b"aa", c, b",b\n1,2\n"])));
        script.push_str(&format!(
            "clear\ncapture noisily insheet using \"s_{tag}.csv\", clear comma names\n\
             scalar rc_s_{tag} = _rc\nscalar ty_s_{tag} = \"\"\n\
             scalar l1_s_{tag} = .\nscalar l2_s_{tag} = .\nscalar l3_s_{tag} = .\n\
             scalar l4_s_{tag} = .\ncapture confirm variable city\nif _rc == 0 {{\n\
             local ty : type city\nscalar ty_s_{tag} = \"`ty'\"\n\
             scalar l1_s_{tag} = strlen(city[1])\nscalar l2_s_{tag} = strlen(city[2])\n\
             scalar l3_s_{tag} = strlen(city[3])\nscalar l4_s_{tag} = strlen(city[4])\n}}\n"
        ));
        for kind in ["n", "q"] {
            script.push_str(&format!(
                "clear\ncapture noisily insheet using \"{kind}_{tag}.csv\", clear comma names\n\
                 scalar rc_{kind}_{tag} = _rc\nscalar ty_{kind}_{tag} = \"\"\n\
                 capture confirm variable a\nif _rc == 0 {{\nlocal ty : type a\n\
                 scalar ty_{kind}_{tag} = \"`ty'\"\n}}\n"
            ));
        }
        script.push_str(&format!(
            "clear\ncapture noisily insheet using \"h_{tag}.csv\", clear comma names\n\
             scalar rc_h_{tag} = _rc\nlocal vl \"\"\ncapture unab vl : _all\n\
             scalar v_h_{tag} = \"`vl'\"\n"
        ));
    }
    script.push_str(
        "clear\ninsheet using \"r.csv\", clear comma names\ncontract city\nscalar n_r = _N\n\
         scalar f1_r = _freq[1]\nscalar f2_r = _freq[_N]\nscalar l1_r = strlen(city[1])\n\
         scalar l2_r = strlen(city[_N])\n",
    );
    let mut case =
        data_case(case_id, &script).with_input_file("r.csv", INSHEET_NBSP_REPRO.to_vec());
    for (name, bytes) in files {
        case = case.with_input_file(name, bytes);
    }
    case
}

#[test]
fn insheet_trims_only_ascii_spaces() {
    // The review's repro (Stata: `contract city` gives 2 groups of frequency 1) with the pads
    // of the first half; the second half (C1 controls, NUL, U+0085, U+3000) runs separately to
    // keep each case under the scalar budget.
    let (first, second) = INSHEET_PADS.split_at(6);
    run(insheet_pad_case("w2mid_data_insheet_ascii_trim_a", first));
    run(insheet_pad_case("w2mid_data_insheet_ascii_trim_b", second));
}

// =============================================================================================
// A live run never falls back to a golden
// =============================================================================================

/// The member files a fake `stata.trk` lists for `pkg` (relative to `PLUS`).
fn fake_members(pkg: &str) -> [String; 2] {
    let dir = &pkg[..1];
    [format!("{dir}/{pkg}.ado"), format!("{dir}/{pkg}.sthlp")]
}

/// A `stata.trk` listing `packages`, each with its [`fake_members`].
fn fake_trk(packages: &[&str]) -> String {
    let mut trk = String::from("* 00000000\n");
    for pkg in packages {
        let dir = &pkg[..1];
        trk.push_str(&format!(
            "S http://fmwww.bc.edu/repec/bocode/{dir}\nN {pkg}.pkg\n"
        ));
        for member in fake_members(pkg) {
            trk.push_str(&format!("f {member}\n"));
        }
        trk.push_str("e\n");
    }
    trk
}

/// A temporary, complete reference home: `ado/plus/stata.trk` lists `packages` and every listed
/// member is a non-empty placeholder file (never executed).
fn fake_reference_home(root: &Path, name: &str, packages: &[&str]) -> PathBuf {
    let home = root.join(name);
    let plus = home.join("ado").join("plus");
    fs::create_dir_all(&plus).expect("mkdir reference PLUS");
    fs::write(plus.join("stata.trk"), fake_trk(packages)).expect("write stata.trk");
    for pkg in packages {
        for member in fake_members(pkg) {
            let path = plus.join(member);
            fs::create_dir_all(path.parent().expect("member dir")).expect("mkdir member dir");
            fs::write(&path, b"* placeholder member\n").expect("write member");
        }
    }
    home
}

/// How [`incomplete_gtools_home`] breaks an otherwise complete `gtools` install.
#[derive(Debug, Clone, Copy)]
enum Incomplete {
    /// `stata.trk` lists a member file that is absent.
    MissingMember,
    /// A listed member file is empty.
    EmptyMember,
    /// `stata.trk` tracks `gtools` but lists no `f` member lines.
    NoMembers,
    /// A listed member escapes `PLUS` (`../`).
    EscapingMember,
    /// A listed member is a non-empty regular file the test user cannot read (mode `0o004`).
    #[cfg(unix)]
    UnreadableMember,
    /// A listed member is a symlink to a readable file outside `PLUS`.
    #[cfg(unix)]
    SymlinkMember,
}

impl Incomplete {
    const ALL: &'static [Self] = &[
        Self::MissingMember,
        Self::EmptyMember,
        Self::NoMembers,
        Self::EscapingMember,
        #[cfg(unix)]
        Self::UnreadableMember,
        #[cfg(unix)]
        Self::SymlinkMember,
    ];

    /// The diagnostic `verify_tracked_package` gives for this install.
    fn needle(self) -> &'static str {
        match self {
            Self::MissingMember => "is missing gtools member",
            Self::EmptyMember => "has an empty gtools member",
            Self::NoMembers => "lists no member files for gtools",
            Self::EscapingMember => "which is not a plain relative path",
            #[cfg(unix)]
            Self::UnreadableMember => "has an unreadable gtools member",
            #[cfg(unix)]
            Self::SymlinkMember => "that is not a regular file",
        }
    }

    /// Whether `home` (from [`incomplete_gtools_home`]) is broken for this user: a privileged
    /// user reads a mode `0o004` member anyway, so that variant needs an ordinary test user.
    fn applies(self, home: &Path) -> bool {
        #[cfg(unix)]
        if matches!(self, Self::UnreadableMember) {
            let [ado, _] = fake_members("gtools");
            let readable = fs::File::open(home.join("ado").join("plus").join(ado)).is_ok();
            if readable {
                eprintln!("skipping {self:?}: this user can read a mode 0o004 member anyway");
            }
            return !readable;
        }
        let _ = home;
        true
    }
}

/// Restores mode `0o644` on every file under its directory when dropped (declared after the
/// `TempDir`, so it runs first and the cleanup never meets an unreadable member).
#[cfg(unix)]
struct RestoreModes(PathBuf);

#[cfg(unix)]
impl Drop for RestoreModes {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        fn walk(dir: &Path) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => walk(&entry.path()),
                    Ok(kind) if kind.is_file() => {
                        let _ =
                            fs::set_permissions(entry.path(), fs::Permissions::from_mode(0o644));
                    }
                    _ => {}
                }
            }
        }
        walk(&self.0);
    }
}

/// A reference home whose `stata.trk` tracks `gtools` but whose install is `how` incomplete.
fn incomplete_gtools_home(root: &Path, how: Incomplete) -> PathBuf {
    let home = fake_reference_home(root, &format!("{how:?}"), &["gtools"]);
    let plus = home.join("ado").join("plus");
    let [ado, _] = fake_members("gtools");
    match how {
        Incomplete::MissingMember => fs::remove_file(plus.join(ado)).expect("remove member"),
        Incomplete::EmptyMember => fs::write(plus.join(ado), b"").expect("truncate member"),
        Incomplete::NoMembers => fs::write(
            plus.join("stata.trk"),
            "* 00000000\nS http://fmwww.bc.edu/repec/bocode/g\nN gtools.pkg\ne\n",
        )
        .expect("write stata.trk"),
        Incomplete::EscapingMember => fs::write(
            plus.join("stata.trk"),
            fake_trk(&["gtools"]).replace("f g/gtools.ado", "f ../gtools.ado"),
        )
        .expect("write stata.trk"),
        #[cfg(unix)]
        Incomplete::UnreadableMember => {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(plus.join(ado), fs::Permissions::from_mode(0o004))
                .expect("chmod 0o004")
        }
        #[cfg(unix)]
        Incomplete::SymlinkMember => {
            let target = home.join("outside.ado");
            fs::rename(plus.join(&ado), &target).expect("move member out of PLUS");
            std::os::unix::fs::symlink(&target, plus.join(ado)).expect("symlink member")
        }
    }
    home
}

#[test]
fn gtools_reference_resolution_never_falls_back() {
    let tmp = tempfile::tempdir().expect("tempdir");
    #[cfg(unix)]
    let _restore = RestoreModes(tmp.path().to_path_buf());
    let good = fake_reference_home(tmp.path(), "good", &["gtools", "ftools"]);
    let other = fake_reference_home(tmp.path(), "other", &["ftools"]);
    let bare = tmp.path().join("bare");
    fs::create_dir_all(&bare).expect("mkdir");
    let file = tmp.path().join("file");
    fs::write(&file, b"not a directory").expect("write");
    let home = tmp.path().join("home");
    let default = home.join(REFERENCE_HOME_DEFAULT);
    let os = |p: &Path| Some(p.as_os_str().to_os_string());

    // An explicit override is used as given, and never falls back, even to a usable default.
    assert_eq!(
        resolve_gtools_reference(os(&good), None),
        GtoolsReference::Ready(good.clone())
    );
    let invalid = |explicit: Option<OsString>, needle: &str| match resolve_gtools_reference(
        explicit,
        os(&home),
    ) {
        GtoolsReference::Invalid(why) => assert!(
            why.contains(REFERENCE_HOME_ENV) && why.contains(needle) && why.contains("fail closed"),
            "{why}"
        ),
        other => panic!("an unusable explicit override must be invalid, got {other:?}"),
    };
    let cache = default.parent().expect("default parent");
    assert_eq!(fake_reference_home(cache, "gtools", &["gtools"]), default);
    assert_eq!(
        resolve_gtools_reference(None, os(&home)),
        GtoolsReference::Ready(default.clone())
    );
    invalid(
        os(&tmp.path().join("nonexistent/gtools")),
        "is not a directory",
    );
    invalid(Some(OsString::new()), "set but empty");
    invalid(os(&file), "is not a directory");
    invalid(os(&bare), "has no readable");
    invalid(os(&other), "does not track gtools");
    // A `stata.trk` entry over an incomplete or unreadable install is no
    // reference install.
    for &how in Incomplete::ALL {
        let broken = incomplete_gtools_home(tmp.path(), how);
        if how.applies(&broken) {
            invalid(os(&broken), how.needle());
        }
    }

    // Without an override, a missing default is `Absent` (a live gtools case then fails closed).
    fs::remove_dir_all(&default).expect("remove the default install");
    for home in [os(&home), None, Some(OsString::new())] {
        assert!(
            matches!(
                resolve_gtools_reference(None, home.clone()),
                GtoolsReference::Absent(_)
            ),
            "{home:?}"
        );
    }
}

/// Re-run this binary's test `name` alone as a child process with `vars` set (`None` removes
/// one) and `RUSTATA_UPDATE_GOLDEN` removed; returns its exit code and its output.
fn run_child(name: &str, vars: &[(&str, Option<&Path>)]) -> (Option<i32>, String) {
    // Keep the binary's environment invariant: resolved (and settled) before any child spawns.
    let _ = reference_state();
    let exe = env::current_exe().expect("test binary");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env_remove(ENV_UPDATE_GOLDEN);
    for (var, value) in vars {
        match value {
            Some(value) => cmd.env(var, value),
            None => cmd.env_remove(var),
        };
    }
    let out = cmd.output().expect("run the child test");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code(), text)
}

/// The child run of `name` FAILED (test-harness exit code 101, never `1 passed`) with `needles`
/// in its diagnostic.
fn assert_child_fails(what: &str, name: &str, vars: &[(&str, Option<&Path>)], needles: &[&str]) {
    let (code, text) = run_child(name, vars);
    assert_eq!(
        code,
        Some(101),
        "{what}: the child must fail its test (exit 101):\n{text}"
    );
    assert!(
        text.contains(&format!("test {name} ... FAILED")) && !text.contains("1 passed"),
        "{what}: the case must be reported FAILED, never passed:\n{text}"
    );
    for needle in needles {
        assert!(
            text.contains(needle),
            "{what}: missing {needle:?} in:\n{text}"
        );
    }
}

/// The review's repro and its variants: with no Stata executable and no usable `gtools`
/// reference install, a live run of the `gstats winsor` case FAILS (it reported `1 passed`
/// after a golden-fallback notice); an explicit unusable reference install fails offline too;
/// and a live case without its reference package or Stata binary never passes.
#[test]
fn a_live_run_without_stata_or_gtools_fails_closed() {
    const WINSOR: &str =
        "wave2_mid_data_gfx_regressions::gstats_winsor_replace_keeps_the_target_type";
    const INSHEET: &str =
        "wave2_mid_data_gfx_regressions::insheet_extended_missing_values_match_stata";
    let tmp = tempfile::tempdir().expect("tempdir");
    let no_stata = Path::new("/nonexistent/stata-se");
    let no_gtools = Path::new("/nonexistent/gtools");
    let live = Some(Path::new("live"));

    assert_child_fails(
        "live, no Stata binary, explicit missing gtools install (the review's command)",
        WINSOR,
        &[
            (ENV_STATA_MODE, live),
            (ENV_STATA_BIN, Some(no_stata)),
            (REFERENCE_HOME_ENV, Some(no_gtools)),
        ],
        &[
            "RUSTATA_GTOOLS_REFERENCE_HOME=/nonexistent/gtools is not a directory",
            "fail closed",
        ],
    );
    assert_child_fails(
        "offline, explicit missing gtools install",
        WINSOR,
        &[
            (ENV_STATA_MODE, None),
            (REFERENCE_HOME_ENV, Some(no_gtools)),
        ],
        &[
            "RUSTATA_GTOOLS_REFERENCE_HOME=/nonexistent/gtools",
            "fail closed",
        ],
    );
    let other = fake_reference_home(tmp.path(), "other", &["ftools"]);
    assert_child_fails(
        "offline, explicit install without gtools",
        WINSOR,
        &[
            (ENV_STATA_MODE, None),
            (REFERENCE_HOME_ENV, Some(other.as_path())),
        ],
        &["does not track gtools", "fail closed"],
    );
    assert_child_fails(
        "offline, an explicit missing gtools install fails every case of the binary",
        INSHEET,
        &[
            (ENV_STATA_MODE, None),
            (REFERENCE_HOME_ENV, Some(no_gtools)),
        ],
        &[
            "RUSTATA_GTOOLS_REFERENCE_HOME=/nonexistent/gtools",
            "fail closed",
        ],
    );
    let empty_home = tmp.path().join("empty-home");
    fs::create_dir_all(&empty_home).expect("mkdir home");
    assert_child_fails(
        "live, no Stata binary, default gtools install absent",
        WINSOR,
        &[
            (ENV_STATA_MODE, live),
            (ENV_STATA_BIN, Some(no_stata)),
            (REFERENCE_HOME_ENV, None),
            ("HOME", Some(empty_home.as_path())),
        ],
        &[
            "RUSTATA_STATA_MODE=live requires the gtools reference install",
            "fail closed",
        ],
    );
    let good = fake_reference_home(tmp.path(), "good", &["gtools"]);
    assert_child_fails(
        "live, no Stata binary, usable gtools install",
        WINSOR,
        &[
            (ENV_STATA_MODE, live),
            (ENV_STATA_BIN, Some(no_stata)),
            (REFERENCE_HOME_ENV, Some(good.as_path())),
        ],
        &["points to missing Stata binary /nonexistent/stata-se"],
    );
    assert_child_fails(
        "live, no Stata binary, a case without reference packages",
        INSHEET,
        &[
            (ENV_STATA_MODE, live),
            (ENV_STATA_BIN, Some(no_stata)),
            (REFERENCE_HOME_ENV, Some(good.as_path())),
        ],
        &["points to missing Stata binary /nonexistent/stata-se"],
    );
}

/// An explicit `RUSTATA_GTOOLS_REFERENCE_HOME` whose `stata.trk` tracks
/// `gtools` over an incomplete install (a listed member missing, empty, unreadable (mode
/// `0o004`) or a symlink, no member lines, a member outside `PLUS`) fails the `gstats winsor`
/// case in golden mode (it passed against its golden on the `stata.trk` entry alone); the
/// complete install still passes.
#[test]
fn an_incomplete_gtools_reference_install_fails_closed() {
    const WINSOR: &str =
        "wave2_mid_data_gfx_regressions::gstats_winsor_replace_keeps_the_target_type";
    let tmp = tempfile::tempdir().expect("tempdir");
    #[cfg(unix)]
    let _restore = RestoreModes(tmp.path().to_path_buf());
    for &how in Incomplete::ALL {
        let home = incomplete_gtools_home(tmp.path(), how);
        if !how.applies(&home) {
            continue;
        }
        assert_child_fails(
            &format!("golden mode, explicit gtools install {how:?}"),
            WINSOR,
            &[
                (ENV_STATA_MODE, None),
                (REFERENCE_HOME_ENV, Some(home.as_path())),
            ],
            &[REFERENCE_HOME_ENV, how.needle(), "fail closed"],
        );
    }
    let good = fake_reference_home(tmp.path(), "complete", &["gtools"]);
    let (code, text) = run_child(
        WINSOR,
        &[
            (ENV_STATA_MODE, None),
            (REFERENCE_HOME_ENV, Some(good.as_path())),
        ],
    );
    assert!(
        code == Some(0) && text.contains("1 passed"),
        "golden mode, complete explicit gtools install must pass:\n{text}"
    );
}

// =============================================================================================
// #16 graphics export glyphs
// =============================================================================================

/// A decoded 8-bit RGBA PNG: `(width, height, pixels)`.
type Image = (usize, usize, Vec<u8>);

/// Decode an 8-bit RGBA PNG.
fn decode_png(bytes: &[u8]) -> Image {
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
    let (mut w, mut h) = (0usize, 0usize);
    let mut idat: Vec<u8> = Vec::new();
    let mut at = 8;
    while at + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = &bytes[at + 4..at + 8];
        let body = &bytes[at + 8..at + 8 + len];
        match kind {
            b"IHDR" => {
                w = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                h = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                assert_eq!((body[8], body[9]), (8, 6), "8-bit RGBA");
            }
            b"IDAT" => idat.extend_from_slice(body),
            _ => {}
        }
        at += 12 + len;
    }
    let mut raw = Vec::new();
    std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&idat[..]), &mut raw)
        .expect("a complete zlib stream");
    let stride = w * 4;
    assert_eq!(raw.len(), h * (stride + 1), "scanline bytes");
    let mut px = vec![0u8; h * stride];
    for r in 0..h {
        let filter = raw[r * (stride + 1)];
        let line = &raw[r * (stride + 1) + 1..(r + 1) * (stride + 1)];
        for c in 0..stride {
            let a = if c >= 4 { px[r * stride + c - 4] } else { 0 };
            let b = if r > 0 { px[(r - 1) * stride + c] } else { 0 };
            let cc = if r > 0 && c >= 4 {
                px[(r - 1) * stride + c - 4]
            } else {
                0
            };
            let pred = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(b) - i16::from(cc);
                    let (pa, pb, pc) = (
                        (p - i16::from(a)).abs(),
                        (p - i16::from(b)).abs(),
                        (p - i16::from(cc)).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        cc
                    }
                }
                other => panic!("filter {other}"),
            };
            px[r * stride + c] = line[c].wrapping_add(pred);
        }
    }
    (w, h, px)
}

/// Number of pixels whose RGB differs between two decoded images of one size.
fn changed_pixels(a: &Image, b: &Image) -> usize {
    assert_eq!((a.0, a.1), (b.0, b.1), "image sizes");
    a.2.chunks(4)
        .zip(b.2.chunks(4))
        .filter(|(p, q)| p[..3] != q[..3])
        .count()
}

/// A session with the review's 5-point scatter data.
fn scatter_session() -> (tempfile::TempDir, StataSession) {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script("clear\nset obs 5\ngen x = _n\ngen y = x^2\n")
        .unwrap_or_else(|err| panic!("setup: {err}"));
    (dir, session)
}

/// Export the scatter titled `title` as `file` and return the file's bytes.
fn export_titled(
    session: &mut StataSession,
    dir: &std::path::Path,
    title: &str,
    file: &str,
) -> Vec<u8> {
    let options = if file.ends_with(".png") {
        ", width(640) replace"
    } else {
        ", replace"
    };
    let code =
        format!("twoway scatter y x, title(\"{title}\")\ngraph export \"{file}\"{options}\n");
    session
        .run_script(&code)
        .unwrap_or_else(|err| panic!("{code}: {err}"));
    fs::read(dir.join(file)).unwrap()
}

#[test]
fn png_export_draws_times_and_plus_minus_differently() {
    let (dir, mut s) = scatter_session();
    // The review's repro: Stata's two PNGs differ in 118 pixels; Rustata drew both as `?`.
    let times = decode_png(&export_titled(&mut s, dir.path(), "A × B", "fig1.png"));
    let plus_minus = decode_png(&export_titled(&mut s, dir.path(), "A ± B", "fig2.png"));
    assert_eq!((times.0, plus_minus.0), (640, 640));
    let changed = changed_pixels(&times, &plus_minus);
    eprintln!("A × B vs A ± B: {changed} changed RGB pixels");
    assert!(
        changed >= 20,
        "A × B vs A ± B: only {changed} pixels differ"
    );
    // Look-alikes stay apart: the letter x, the hyphen-minus, and the unknown-glyph fallback.
    for (a, b) in [
        ("A × B", "A x B"),
        ("A − B", "A - B"),
        ("A – B", "A − B"),
        ("A — B", "A – B"),
        ("A α B", "A a B"),
        ("A µ B", "A u B"),
    ] {
        let pa = decode_png(&export_titled(&mut s, dir.path(), a, "a.png"));
        let pb = decode_png(&export_titled(&mut s, dir.path(), b, "b.png"));
        let changed = changed_pixels(&pa, &pb);
        assert!(changed > 0, "{a} and {b} export identical PNGs");
    }
}

#[test]
fn png_export_has_a_glyph_for_every_econometrics_symbol() {
    let (dir, mut s) = scatter_session();
    let symbols = "×±÷−–—·°≤≥≠≈²³µμαβγδΔστρλθπΣ€£";
    let fallback = decode_png(&export_titled(&mut s, dir.path(), "A ? B", "q.png"));
    let mut seen: Vec<(char, Image)> = Vec::new();
    for ch in symbols.chars() {
        let png = decode_png(&export_titled(
            &mut s,
            dir.path(),
            &format!("A {ch} B"),
            "s.png",
        ));
        assert!(
            changed_pixels(&png, &fallback) > 0,
            "{ch} (U+{:04X}) renders as the ? fallback",
            ch as u32
        );
        for (other, prev) in &seen {
            // The micro sign and the Greek small mu are the same letter.
            if matches!((ch, *other), ('μ', 'µ') | ('µ', 'μ')) {
                continue;
            }
            assert!(
                changed_pixels(&png, prev) > 0,
                "{ch} and {other} export identical PNGs"
            );
        }
        seen.push((ch, png));
    }
}

#[test]
fn pdf_and_eps_export_encode_math_symbols_distinctly() {
    let (dir, mut s) = scatter_session();
    let pdf_times = export_titled(&mut s, dir.path(), "A × B", "t.pdf");
    let pdf_pm = export_titled(&mut s, dir.path(), "A ± B", "pm.pdf");
    let as_text = |bytes: &[u8]| -> String { bytes.iter().map(|&b| char::from(b)).collect() };
    let (pt, pp) = (as_text(&pdf_times), as_text(&pdf_pm));
    // WinAnsi 0xD7 (multiply) and 0xB1 (plusminus), written as octal escapes.
    assert!(pt.contains("(A \\327 B) Tj"), "PDF A × B text");
    assert!(pp.contains("(A \\261 B) Tj"), "PDF A ± B text");
    let eps_times = fs::read_to_string({
        export_titled(&mut s, dir.path(), "A × B", "t.eps");
        dir.path().join("t.eps")
    })
    .unwrap();
    let eps_pm = fs::read_to_string({
        export_titled(&mut s, dir.path(), "A ± B", "pm.eps");
        dir.path().join("pm.eps")
    })
    .unwrap();
    assert!(eps_times.contains("(A \\327 B)"), "EPS A × B text");
    assert!(eps_pm.contains("(A \\261 B)"), "EPS A ± B text");
    assert_ne!(eps_times, eps_pm);
    // Greek letters and operators outside WinAnsi are Symbol-font runs, not `?`.
    let pdf_greek = as_text(&export_titled(&mut s, dir.path(), "σ ≤ Δ", "g.pdf"));
    assert!(
        pdf_greek.contains("/BaseFont /Symbol"),
        "Symbol font resource"
    );
    assert!(
        pdf_greek.contains("/F3 ") && pdf_greek.contains("(s) Tj"),
        "sigma as Symbol s"
    );
    assert!(
        pdf_greek.contains("(\\243) Tj"),
        "less-or-equal as Symbol 0xA3"
    );
    assert!(pdf_greek.contains("(D) Tj"), "Delta as Symbol D");
    assert!(!pdf_greek.contains("(? ? ?) Tj"), "no ? fallback");
    let eps_greek = fs::read_to_string({
        export_titled(&mut s, dir.path(), "σ ≤ Δ", "g.eps");
        dir.path().join("g.eps")
    })
    .unwrap();
    assert!(eps_greek.contains("/Symbol findfont"), "EPS Symbol run");
    assert!(eps_greek.contains("(\\243) show"), "EPS less-or-equal");
    assert_eq!(
        eps_greek.matches("gsave").count(),
        eps_greek.matches("grestore").count()
    );
    // Euro and en dash come from the re-encoded Helvetica in both formats.
    let pdf_euro = as_text(&export_titled(&mut s, dir.path(), "€5 – £3", "e.pdf"));
    assert!(
        pdf_euro.contains("(\\2005 \\226 \\2433) Tj"),
        "PDF euro text"
    );
    let eps_euro = fs::read_to_string({
        export_titled(&mut s, dir.path(), "€5 – £3", "e.eps");
        dir.path().join("e.eps")
    })
    .unwrap();
    assert!(eps_euro.contains("16#80 /Euro put"), "EPS euro encoding");
    assert!(eps_euro.contains("(\\2005 \\226 \\2433)"), "EPS euro text");
}
