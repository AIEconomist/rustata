//! `foreach ... of local|global` reads its macro again before each pass, by element number, but
//! splits it only when the text changed.

use rustata_kernel::StataSession;

/// The elements that `foreach v of <list>` visits when `body` runs in each pass, joined by `|`.
/// The macros `L` and `G` hold `start`; `k` is the number of the pass.
fn visited(list: &str, start: &str, body: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.set_local_macro("L", start);
    session.set_global_macro("G", start);
    let script = format!(
        "program define zset\n c_local L `0'\nend\nprogram define zglo\n global G `0'\nend\n\
         local k 0\nforeach v of {list} {{\n local ++k\n mata: st_local(\"seen\", \
         st_local(\"seen\") + st_local(\"v\") + \"|\")\n {body}\n if `k' == 20 continue, break\n}}\n"
    );
    session.run_script(&script).unwrap();
    session.local_macro("seen").unwrap_or_default().to_string()
}

/// A list of more than 4,096 bytes, whose changes the loop sees without comparing the text.
fn long_list() -> String {
    (1..=1500)
        .map(|i| format!("w{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Black-box Stata 19.5 for each of these bodies.
#[test]
fn a_body_that_changes_the_list_changes_the_passes_to_come() {
    let short = "a b c";
    for (body, seen) in [
        ("", "a|b|c|"),
        ("if `k' == 2 local L `L' d e", "a|b|c|d|e|"),
        ("if `k' == 2 local L x", "a|b|"),
        ("if `k' == 2 local L", "a|b|"),
        ("if `k' == 1 local L x y z", "a|y|z|"),
        ("if `k' == 1 local L `L'", "a|b|c|"),
        (
            "if `k' == 1 local L p `\"q r\"' `\"s \"t\" u\"'",
            "a|q r|s \"t\" u|",
        ),
        ("if `k' == 1 zset x y z zz", "a|y|z|zz|"),
        ("if `k' == 2 zset", "a|b|"),
        ("if `k' == 1 mata: st_local(\"L\", \"x y z\")", "a|y|z|"),
        ("gettoken first L : L", "a|c|"),
        ("if `k' == 1 macro drop _L", "a|"),
        (
            "foreach v of local L {\n if `k' == 1 & \"`v'\" != \"d\" local L `L' d\n }",
            "a|b|c|d|d|d|",
        ),
    ] {
        assert_eq!(visited("local L", short, body), seen, "{body}");
        let global = body
            .replace("local L", "global G")
            .replace("`L'", "$G")
            .replace("zset", "zglo")
            .replace("st_local(\"L\"", "st_global(\"G\"")
            .replace("_L", "G");
        if !global.contains("gettoken") && !global.contains("foreach") {
            assert_eq!(visited("global G", short, &global), seen, "{global}");
        }
    }
}

/// The same changes to a list that is long enough for the loop to watch it instead of comparing
/// it, among them one that leaves the length of the text as it was.
#[test]
fn a_long_list_that_changes_changes_the_passes_to_come() {
    let long = long_list();
    let swap = "mata: st_local(\"L\", subinstr(st_local(\"L\"), \"w3 \", \"q3 \"))";
    let through_a_local = format!("{swap}\n global G `L'");
    for (list, body, seen) in [
        ("local L", "if `k' == 3 local L x1 y1 z1 u1", "w1|w2|w3|u1|"),
        ("local L", "if `k' == 2 local L x1 y1 z1", "w1|w2|z1|"),
        ("local L", "if `k' == 2 zset", "w1|w2|"),
        (
            "local L",
            "if `k' == 2 zset x1 y1 z1 `L'",
            "w1|w2|z1|w1|w2|w3|",
        ),
        ("local L", "if `k' == 2 macro drop _L", "w1|w2|"),
        ("local L", swap, "w1|w2|q3|w4|w5|w6|"),
        ("global G", "if `k' == 2 zglo x1 y1 z1", "w1|w2|z1|"),
        ("global G", "if `k' == 2 macro drop G", "w1|w2|"),
        ("global G", &through_a_local, "w1|w2|q3|w4|w5|w6|"),
    ] {
        let body = format!("{body}\n if `k' == 6 continue, break");
        assert_eq!(visited(list, &long, &body), seen, "{list}: {body}");
    }
    // Rustata also takes `*`, which Stata refuses here; it follows the positional macros.
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(&format!(
            "tokenize {long}\nlocal k 0\nforeach v of local * {{\n local ++k\n local seen `seen' `v'\n \
             if `k' == 1 local 2 changed\n if `k' == 2 macro shift\n if `k' == 4 local 5\n}}\n"
        ))
        .unwrap();
    assert_eq!(session.local_macro("seen"), Some("w1 changed w4 w5"));
}

/// 60,000 elements: hopeless when each pass splits the whole list.
#[test]
fn a_loop_over_a_long_list_is_not_quadratic() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(
            "mata: st_local(\"L\", invtokens(strofreal(1..60000)))\nglobal G `L'\nlocal n 0\n\
             foreach v of local L {\n local ++n\n}\nforeach v of global G {\n local ++n\n local last `v'\n}\n",
        )
        .unwrap();
    assert_eq!(session.local_macro("n"), Some("120000"));
    assert_eq!(session.local_macro("last"), Some("60000"));
}
