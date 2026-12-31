//! `statsby` and `rolling` without an expression list refuse the results of a program, also one
//! that its first call loads from a file. Stata runs it on all of the data with an `if`, which it
//! may ignore; the rows of a group alone would then give other numbers without a message.

use rustata_kernel::StataSession;

const DATA: &str = "set obs 60\ngen id = ceil(_n/15)\ngen x = _n\ngen t = _n\ntsset t\n";
const SHARE: &str = "program share, rclass\n syntax [if] [in]\n quietly summarize x `if' `in'\n \
                     return scalar share = r(N)/_N\nend\n";
const FIT: &str = "program myfit, eclass\n syntax [if] [in]\n quietly regress x t `if' `in'\nend\n";
const BEFORE: &str = "program before\n gettoken colon 0 : 0, parse(\":\")\n `0'\nend\n";

#[test]
fn results_of_a_program_need_an_expression_list() {
    let dir = tempfile::tempdir().unwrap();
    for (name, text) in [("share", SHARE), ("myfit", FIT), ("before", BEFORE)] {
        std::fs::write(dir.path().join(format!("{name}.ado")), text).unwrap();
    }
    let in_memory = format!("{SHARE}{FIT}{BEFORE}");
    for programs in ["", in_memory.as_str()] {
        for (command, rc) in [
            ("share", 198),
            ("version 18: quietly share", 198),
            ("capture noisily share", 198),
            ("before: summarize x", 198),
            ("myfit", 0),
            ("summarize x", 0),
        ] {
            for prefix in ["statsby, by(id) clear", "rolling, window(20) clear"] {
                let mut session = StataSession::new(dir.path());
                let script = format!("{DATA}{programs}{prefix}: {command}\n");
                let code = session.run_script(&script).err().map_or(0, |err| err.rc());
                assert_eq!(code, rc, "{prefix}: {command}");
                if rc != 0 {
                    let kept = session.run_script("assert _N == 60\n");
                    assert!(kept.is_ok(), "{prefix}: {command} changed the data");
                }
            }
        }
    }
}
