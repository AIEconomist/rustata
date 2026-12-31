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
