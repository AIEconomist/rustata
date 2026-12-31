//! The command at which a run stopped, for a host that wants to name it.
//!
//! It is the command in the user's own code: inside a program defined in a do-file it is the line
//! that failed, but for an installed program (`winsor2`) it is that program and not a line of its
//! `.ado` file.

use std::cell::RefCell;

use super::{peel_prefixes, split_command_word};
use crate::session::{SessionError, StataSession};

/// The word of a command and the error with which it stopped.
struct Failed {
    word: String,
    error: SessionError,
}

thread_local! {
    /// Kept beside the session, not in it: a repetition on another thread
    /// ([`super::repetitions`]) must not change the session where `capture` catches an error.
    static FAILED: RefCell<Option<Failed>> = const { RefCell::new(None) };
}

/// Forgets a command whose error was caught.
pub(super) fn forget() {
    FAILED.with_borrow_mut(|failed| {
        if failed.is_some() {
            *failed = None;
        }
    });
}

/// Notes the command word of `body` if `result` is an error. A command inside it that stopped
/// with this very error keeps its place, unless the word names an installed program. One that
/// stopped with another error was caught: `bootstrap` goes on after a repetition that failed.
pub(super) fn note<T>(session: &StataSession, body: &str, result: &Result<T, SessionError>) {
    let Err(error) = result else {
        return;
    };
    let (word, rest) = split_command_word(body);
    FAILED.with_borrow_mut(|failed| {
        let inside = failed.as_ref().is_some_and(|inner| inner.error == *error);
        if !inside || session.ado_provenance(word).is_some() {
            // `income = 5` starts with the name of a variable.
            let is_command = !rest.trim_start().starts_with('=');
            *failed = Some(Failed {
                word: if is_command { word } else { "" }.to_string(),
                error: error.clone(),
            });
        }
    });
}

/// [`note`] for a statement as written, with its prefixes: what fails before a command runs.
pub(super) fn note_statement<T>(
    session: &StataSession,
    raw: &str,
    result: &Result<T, SessionError>,
) {
    match result {
        Ok(_) => forget(),
        Err(_) => note(session, peel_prefixes(raw.trim()).1, result),
    }
}

impl StataSession {
    /// The word of the command at which the last run on this thread stopped with an error, as
    /// typed (`reg`), and `None` if no command was reached. Empty for a line that starts with a
    /// name but not with a command.
    pub fn take_failed_command(&mut self) -> Option<String> {
        FAILED.take().map(|failed| failed.word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(session: &mut StataSession, code: &str) -> Option<String> {
        let result = session.run_script(code);
        assert!(result.is_err(), "{code}: {result:?}");
        session.take_failed_command()
    }

    #[test]
    fn a_run_names_the_command_that_stopped_it() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(folder.path());
        session.run_script("set obs 5\ngen x = _n").unwrap();
        for (code, command) in [
            ("summarize x\nreg y x\nsummarize x", "reg"),
            ("quietly noisily regress y x", "regress"),
            ("bysort x: summarize y", "summarize"),
            ("if 1 summarize y", "summarize"),
            ("if 1 {\n summarize y\n}", "summarize"),
            ("foreach v in x y {\n summarize `v'\n}", "summarize"),
            ("forvalues i = 1/3 {\n reg x x if x > 10\n}", "reg"),
            ("foreach v of nothing x {\n display 1\n}", "foreach"),
            ("local a = 1 +\ndisplay 1", "local"),
            ("nosuchcommand x", "nosuchcommand"),
            ("x = 5", ""),
            ("display 1\nexit 9", "exit"),
            ("mata: nothing()", "mata"),
            ("do nosuchfile", "do"),
            ("xi: regress y x", "regress"),
            (
                "program define mine\nend\nprogram define mine\nend",
                "program",
            ),
            ("if 1 {\n program define mine\n end\n}", "program"),
            (
                "if 1 {\n foreach v of nothing x {\n  display 1\n }\n}",
                "foreach",
            ),
            ("if 1 {\n if nosuch == 1 {\n  display 1\n }\n}", "if"),
            (
                "forvalues i = 1/2 {\n if 1 {\n  program define mine\n  end\n }\n}",
                "program",
            ),
        ] {
            let name = failed(&mut session, code);
            assert_eq!(name.as_deref(), Some(command), "{code}");
        }
    }

    #[test]
    fn a_caught_error_names_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(folder.path());
        session.run_script("capture summarize y").unwrap();
        // The statement after it stops before a command runs.
        assert_eq!(failed(&mut session, "}"), None);
        let code = "capture summarize y\nforvalues i = 1/2 {\n capture summarize y\n drop z\n}";
        assert_eq!(failed(&mut session, code).as_deref(), Some("drop"));
        assert_eq!(session.take_failed_command(), None);
    }

    #[test]
    fn an_error_behind_a_caught_one_has_its_own_name() {
        let folder = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(folder.path());
        let setup = "set obs 20\ngen x = _n\ngen y = mod(x, 7)\ngen g = x > 10\n\
                     replace y = . if g == 0\nsort g x\n\
                     program define once, rclass\n if x[1] != 1 | x[20] != 20 drop z\n\
                      return scalar m = 1\nend\n";
        session.run_script(setup).unwrap();
        for (code, command) in [
            // The condition fails after the last command of the block.
            (
                "local c 1\nwhile `c' {\n local c z\n capture summarize y2\n}",
                "while",
            ),
            ("rcof \"summarize z\" == 198", "rcof"),
            ("rcof \"summarize x\" == 111", "rcof"),
            ("for num 1/2: capture summarize y2 \\ drop z", "drop"),
            ("for num 1/2: capture summarize z \\ drop z", "drop"),
            (
                "for num 1/1: rcof \"summarize y2\" == 111 \\ drop z",
                "drop",
            ),
            ("for num 1/1: by g, rc0: regress y x \\ drop z", "drop"),
            ("for num 1/1: by g: correlate y x \\ drop z", "drop"),
            ("bootstrap r(m), reps(3): once", "bootstrap"),
            ("by g, rc0: summarize y2\nassert 1 == 2", "assert"),
        ] {
            let name = failed(&mut session, code);
            assert_eq!(name.as_deref(), Some(command), "{code}");
        }
    }

    #[test]
    fn a_program_in_the_code_names_its_line_and_an_installed_one_itself() {
        let folder = tempfile::tempdir().unwrap();
        let ado = "program define installed\n syntax varname\n summarize `varlist'\nend\n";
        std::fs::write(folder.path().join("installed.ado"), ado).unwrap();
        let mut session = StataSession::new(folder.path());
        session.run_script("set obs 5\ngen x = _n").unwrap();
        let own = "program define own\n version 17\n `0'\nend\n";
        session.run_script(own).unwrap();
        for (code, command) in [
            ("own drop y", "drop"),
            ("own exit 7", "exit"),
            ("installed y", "installed"),
            ("own installed y", "installed"),
        ] {
            let name = failed(&mut session, code);
            assert_eq!(name.as_deref(), Some(command), "{code}");
        }
    }
}
