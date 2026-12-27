//! `*` follows the positional macros `1`, `2`, ... without being joined at every write to one of
//! them, and a new temporary name is not compared with all earlier ones.

use rustata_kernel::StataSession;

use super::checkpoint_parts::save;

fn session() -> (tempfile::TempDir, StataSession) {
    let dir = tempfile::tempdir().unwrap();
    let session = StataSession::new(dir.path());
    (dir, session)
}

/// `*` after each step, black-box Stata 19.5.
#[test]
fn star_follows_the_positional_macros() {
    let (_dir, mut session) = session();
    for (step, star) in [
        ("tokenize a b c d", "a b c d"),
        ("macro shift", "b c d"),
        ("local 2 \"x  y\"", "b x  y d"),
        ("local 2", "b"),
        ("local 2 again", "b again d"),
        ("macro shift 2", "d"),
        ("local 3 far", "d"),
        ("local 2 near", "d near far"),
        ("local 1", ""),
        ("tokenize `\"p \"q r\" s\"'", "p q r s"),
        ("macro shift 0", "p q r s"),
        ("macro drop _2", "p"),
        ("local 2 \" \"", "p   s"),
        ("tokenize", ""),
    ] {
        session.run_script(step).unwrap();
        // The macro is read by its name and among all others.
        assert_eq!(session.local_macro("*").unwrap_or_default(), star, "{step}");
        let listed = session.local_macro_names().iter().any(|name| name == "*");
        assert_eq!(listed, !star.is_empty(), "{step}");
    }
}

/// The caller keeps its own positional macros and `*`, `0` stays as typed, `c_local` reaches the
/// caller. (Only Rustata lets Mata store a text in `*`; it lasts until a positional macro changes.)
#[test]
fn star_belongs_to_the_frame_of_its_positional_macros() {
    let (_dir, mut session) = session();
    session
        .run_script(
            "program define zchild\n c_local 2 changed\n macro shift\n global child `*' / `0'\nend\n\
             program define zparent\n zchild p \"q r\" s\n global parent `*' / `0'\nend\n\
             tokenize one two three\nzparent a  b c\nlocal caller `*'\n\
             mata: st_local(\"*\", \"own text\")\nlocal own `*'\nlocal 3 last\nlocal later `*'\n",
        )
        .unwrap();
    assert_eq!(session.global_macro("child"), Some("q r s / p \"q r\" s"));
    assert_eq!(session.global_macro("parent"), Some("a changed c / a  b c"));
    assert_eq!(session.local_macro("caller"), Some("one two three"));
    assert_eq!(session.local_macro("own"), Some("own text"));
    assert_eq!(session.local_macro("later"), Some("one two last"));

    // A checkpoint carries `*` with the other macros.
    let (checkpoint, parts) = save(&session);
    assert_eq!(
        checkpoint.top_locals.get("*").map(String::as_str),
        Some("one two last")
    );
    session.run_script("tokenize x y").unwrap();
    session
        .restore_checkpoint(checkpoint, |name| Ok(parts[name].clone()))
        .unwrap();
    assert_eq!(session.local_macro("*"), Some("one two last"));
    session.run_script("macro shift").unwrap();
    assert_eq!(session.local_macro("*"), Some("two last"));
}

/// `macro shift` moves the texts up to the first gap. A name like `10` stands before `2` in the
/// table of the macros, and `1a` or `01` is none of them.
#[test]
fn shift_moves_the_positional_macros_up_to_the_first_gap() {
    let (_dir, mut session) = session();
    session
        .run_script(
            "tokenize a b c d e f g h i j k l\nlocal 14 far\nlocal 1a own\nlocal 01 zero\n\
             macro shift 2\n",
        )
        .unwrap();
    assert_eq!(session.local_macro("*"), Some("c d e f g h i j k l"));
    for (name, text) in [
        ("1", Some("c")),
        ("9", Some("k")),
        ("10", Some("l")),
        ("11", None),
        ("12", None),
        ("14", Some("far")),
        ("1a", Some("own")),
        ("01", Some("zero")),
    ] {
        assert_eq!(session.local_macro(name), text, "{name}");
    }
    session
        .run_script("local 3\nmacro shift\nmacro shift 9")
        .unwrap();
    assert_eq!(session.local_macro("*"), None);
    assert_eq!(session.local_macro("4"), Some("f"));
}

/// 3,000 words, shifted one by one, and 3,000 numbered macros: hopeless when each write to a
/// positional macro joins them all.
#[test]
fn shifting_a_long_list_does_not_join_it_at_every_write() {
    let (_dir, mut session) = session();
    session
        .run_script(
            "mata: st_local(\"list\", invtokens(\"v\" :+ strofreal(1..3000)))\n\
             tokenize `list'\nlocal n 0\nwhile \"`1'\" != \"\" {\n local ++n\n local last `1'\n macro shift\n}\n\
             forvalues i = 1/3000 {\n local `i' = `i'\n}\nlocal words : word count `*'\n",
        )
        .unwrap();
    assert_eq!(session.local_macro("n"), Some("3000"));
    assert_eq!(session.local_macro("last"), Some("v3000"));
    assert_eq!(session.local_macro("words"), Some("3000"));
}

/// Names in use are skipped, also after a checkpoint, and 100,000 names in one frame are hopeless
/// when each is compared with all earlier ones.
#[test]
fn temporary_names_skip_those_in_use() {
    let (_dir, mut session) = session();
    session
        .run_script(
            "scalar __000001 = 1\ntempvar a b\ntempname c\n\
             program define znames\n tempvar x\n tempname y\n global inner `x' `y'\nend\nznames\nznames\ntempvar d\n",
        )
        .unwrap();
    let names = |session: &StataSession, names: &[&str]| -> Vec<String> {
        let text = |name: &&str| session.local_macro(name).unwrap_or_default().to_string();
        names.iter().map(text).collect()
    };
    assert_eq!(
        names(&session, &["a", "b", "c", "d"]),
        ["__000000", "__000002", "__000003", "__000004"]
    );
    assert_eq!(session.global_macro("inner"), Some("__000004 __000005"));

    // The names of a restored frame are taken even when the counter starts below them.
    let (mut checkpoint, parts) = save(&session);
    checkpoint.temp_counter = 0;
    session
        .restore_checkpoint(checkpoint, |name| Ok(parts[name].clone()))
        .unwrap();
    session.run_script("tempvar e\ntempname f").unwrap();
    assert_eq!(names(&session, &["e", "f"]), ["__000005", "__000006"]);

    session
        .run_script("forvalues i = 1/50000 {\n tempvar v\n tempname s\n}")
        .unwrap();
    assert_eq!(names(&session, &["v", "s"]), ["__00255X", "__00255Y"]);
}
