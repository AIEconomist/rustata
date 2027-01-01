//! `statsby` and `rolling` with a program of the user, in memory or in a file: Stata runs it on all
//! of the data with an `if`, which it may ignore.

use rustata_kernel::StataSession;

const DATA: &str = "set obs 60\ngen id = ceil(_n/15)\ngen x = _n\ngen t = _n\ntsset t\n";
const SHARE: &str = "program share, rclass\n syntax [if] [in]\n quietly summarize x `if' `in'\n \
                     return scalar share = r(N)/_N\nend\n";
const FIT: &str = "program myfit, eclass\n syntax [if] [in]\n quietly regress x t `if' `in'\nend\n";
const BEFORE: &str = "program before\n gettoken colon 0 : 0, parse(\":\")\n `0'\nend\n";

fn code(session: &mut StataSession, script: &str) -> i32 {
    session.run_script(script).err().map_or(0, |err| err.rc())
}

#[test]
fn programs_get_all_of_the_data() {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [("share", SHARE), ("myfit", FIT), ("before", BEFORE)] {
        std::fs::write(dir.path().join(format!("{name}.ado")), text).unwrap();
    }
    let in_memory = format!("{SHARE}{FIT}{BEFORE}");
    for programs in ["", in_memory.as_str()] {
        for (prefix, rows) in [
            ("statsby, by(id) clear", 15),
            ("rolling, window(20) clear", 20),
        ] {
            let part = format!("share == float({rows}/60)");
            for (command, check) in [
                ("share", part.as_str()),
                ("version 18: quietly share", &part),
                ("before: share", "share >= ."),
                ("myfit", "abs(_b_t - 1) < 1e-6"),
            ] {
                let mut session = StataSession::new(dir.path());
                let script = format!("{DATA}{programs}{prefix}: {command}\nassert {check}\n");
                assert_eq!(code(&mut session, &script), 0, "{prefix}: {command}");
            }
        }
    }
}

/// Black-box Stata 19.5: whether it takes the coefficients of the older model here depends on what
/// the program accepts. That is refused.
#[test]
fn an_older_model_needs_an_expression_list() {
    let dir = tempfile::tempdir().unwrap();
    for command in [
        "share",
        "eststo: share",
        "quietly eststo: share",
        "eststo: summarize x",
    ] {
        for (list, rc) in [("", 198), ("_b", 198), ("m=r(N)", 0)] {
            let mut session = StataSession::new(dir.path());
            let before = format!("{DATA}{SHARE}regress x t\n");
            assert_eq!(code(&mut session, &before), 0);
            let script = format!("statsby {list}, by(id) clear: {command}\n");
            assert_eq!(code(&mut session, &script), rc, "{list}: {command}");
            if rc != 0 {
                let kept = "assert _N == 60 & abs(_b[t] - 1) < 1e-9\n";
                assert_eq!(code(&mut session, kept), 0, "{command} changed the data");
            }
        }
    }
}

/// Every value is from Stata 19.5. The command runs on the data as they are until it is known what
/// it accepts; then they are sorted by the group, and sorted back unless it takes an `in`.
#[test]
fn programs_see_the_order_of_the_data() {
    let dir = tempfile::tempdir().unwrap();
    let data = "set obs 60\ngen g = 1 + mod(_n*7, 3)\ngen id = _n\ngen h = 1\n\
                gen str1 s = cond(mod(_n, 4) == 0, \"\", \"b\")\ngen m = 1 if mod(_n, 5) > 0\nsort id\n";
    let program = |syntax: &str| {
        format!(
            "program p, rclass\n {syntax}\n return scalar f = \"`if'\" != \"\"\n \
             return scalar n = \"`in'\" != \"\"\n return scalar second = id[2]\nend\n"
        )
    };
    for (syntax, prefix, check) in [
        (
            "syntax [if] [in]",
            "by(g) clear total",
            "f == 0 & n == (g < .) & second == cond(g < ., 6, 2)",
        ),
        (
            "syntax [if]",
            "by(g) clear total",
            "f == (g < .) & second == 2",
        ),
        (
            "syntax [if]",
            "by(g) saving(s, replace)",
            "id == _n & \"`: sortedby'\" == \"id\"",
        ),
        (
            "syntax varlist",
            "by(g) saving(s, replace)",
            "id == _n & \"`: sortedby'\" == \"id\"",
        ),
        (
            "syntax [if] [in]",
            "by(g) saving(s, replace)",
            "g[1] == g[20] & \"`: sortedby'\" == \"\"",
        ),
        ("syntax if", "by(h) clear", "f == 1 & n == 0"),
        ("syntax in", "by(h) clear", "f == 0 & n == 1"),
        // Missing values of `by()` in front of others
        ("syntax in", "by(s, missing) clear", "_N == 2 & n == 1"),
        ("syntax in", "by(g m, missing) clear", "_N == 6 & n == 1"),
        (
            "syntax [if] [in]",
            "by(g s, missing) clear",
            "_N == 6 & f == 0 & n == 1",
        ),
    ] {
        let command = if syntax == "syntax varlist" {
            "p id"
        } else {
            "p"
        };
        let mut session = StataSession::new(dir.path());
        let list = "f=r(f) n=r(n) second=r(second)";
        let program = program(syntax);
        let script =
            format!("{data}{program}statsby {list}, {prefix}: {command}\nassert {check}\n");
        assert_eq!(code(&mut session, &script), 0, "{syntax}, {prefix}");
    }
    // Rows with ties are in another order after they were sorted back.
    for (condition, first) in [
        ("", "id[1] == 55 & id[2] == 11 & id[3] == 33"),
        ("if x > 2", "id[1] == 44 & id[2] == 33 & id[3] == 11"),
    ] {
        let mut session = StataSession::new(dir.path());
        let script = format!(
            "{data}gen x = mod(_n*7, 11)\nset sortseed 9\nsort x\nset sortseed 5\n{}\
             statsby f=r(f) {condition}, by(g) saving(s, replace): p\nassert {first}\n",
            program("syntax [if]")
        );
        assert_eq!(code(&mut session, &script), 0, "{condition}");
    }
    // The total gets the `if` and `in` that were typed.
    for typed in ["if id > 2", "in 5/45", "if id > 2 in 5/45"] {
        let mut session = StataSession::new(dir.path());
        let has = |word: &str| i32::from(typed.contains(word));
        let (f, n) = (has("if"), has("in"));
        let script = format!(
            "{data}{}statsby f=r(f) n=r(n) {typed}, by(g) clear total: p\n\
             assert f == {f} & n == {n} if g >= .\n",
            program("syntax [if] [in]")
        );
        assert_eq!(code(&mut session, &script), 0, "{typed}");
    }
}

/// Every value is from Stata 19.5: `if` and `in` count on the data sorted by time, which stay so.
#[test]
fn rolling_selects_from_the_sorted_data() {
    let dir = tempfile::tempdir().unwrap();
    let data =
        "set obs 60\ngen t = _n\ngen x = mod(_n*7, 11)\ntsset t\ngen order = -_n\nsort order\n";
    for (prefix, own, check) in [
        (
            "",
            "in 5/50",
            "_N == 3 & start == 5 + 15*(_n-1) & mean == start + 7",
        ),
        (
            "in 5/50",
            "",
            "_N == 3 & start == 5 + 15*(_n-1) & mean == start + 7",
        ),
        (
            "",
            "if _n > 10",
            "_N == 3 & start == 11 + 15*(_n-1) & mean == start + 7",
        ),
        (
            "if L.t > 2 & t > 1",
            "",
            "_N == 3 & start == 4 + 15*(_n-1) & mean == start + 7",
        ),
        (
            "",
            "if L.t > 2 & t > 1",
            "_N == 3 & start == 4 + 15*(_n-1) & mean == start + 7",
        ),
    ] {
        let mut session = StataSession::new(dir.path());
        let script = format!(
            "{data}rolling mean=r(mean) {prefix}, window(15) stepsize(15) clear: summarize t {own}\n\
             assert {check}\n"
        );
        assert_eq!(code(&mut session, &script), 0, "{prefix}: {own}");
    }
    for (command, rc) in [("summarize t", 0), ("summarize nosuch", 111)] {
        let mut session = StataSession::new(dir.path());
        let script =
            format!("{data}rolling mean=r(mean), window(15) saving(s, replace): {command}\n");
        assert_eq!(code(&mut session, &script), rc, "{command}");
        let sorted = "assert t == _n & \"`: sortedby'\" == \"t\"\n";
        assert_eq!(code(&mut session, sorted), 0, "{command}");
    }
}

/// Every code and name is from Stata 19.5.
#[test]
fn equations_that_are_no_expression_list() {
    let dir = tempfile::tempdir().unwrap();
    let program = "program posts, eclass\n syntax [if] [in]\n tempname b\n matrix `b' = (1, 2, 3)\n \
                   matrix colnames `b' = a c d\n matrix coleq `b' = q w q\n ereturn post `b'\nend\n";
    let two = "sureg (w t) (z t)";
    for (command, rc) in [
        ("statsby _se, by(id) clear: posts", 111),
        ("rolling [q]_se, window(20) clear: posts", 111),
        ("simulate [q]_b, reps(2): posts\nconfirm variable q_b_a", 0),
        (
            "simulate [q]_b, reps(2): posts\nconfirm variable q_b_d",
            111,
        ),
        (&format!("statsby [#+1]_b, by(id) clear: {two}"), 198),
        (&format!("statsby [# 1]_b, by(id) clear: {two}"), 0),
        (&format!("simulate \"[w]_b\", reps(2): {two}"), 198),
        (&format!("bootstrap \"[w]_b\", reps(2): {two}"), 198),
        (&format!("jackknife \"[w]_b\": {two}"), 198),
        (&format!("bootstrap \"_b\", reps(2): {two}"), 0),
    ] {
        let mut session = StataSession::new(dir.path());
        let script =
            format!("{DATA}gen z = mod(_n*7, 11)\ngen w = mod(_n*5, 7)\n{program}{command}\n");
        assert_eq!(code(&mut session, &script), rc, "{command}");
    }
}
