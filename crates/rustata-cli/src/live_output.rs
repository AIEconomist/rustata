//! Prints the text output of `run` and `eval` while the commands run.
//!
//! What reaches standard output is what a single print at the end would give: after a run without
//! an error the line ends after the last text shrink to one, after an error everything is printed
//! as it is. Line ends whose fate is open are therefore held back.

use std::io::{self, Write as _};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use rustata_kernel::{OutputSink, StataSession};

use crate::output::{CliResult, OutputMode, emit_error};

/// How long output may wait before it is printed. A line costs no system call.
const PRINT_DELAY: Duration = Duration::from_millis(150);

/// The output of a run that could not be printed. A reader that has gone away (`| head`) ends the
/// program as it does for `println!`: quietly, with the code of a closed pipe.
pub fn emit_unprinted(operation: &'static str, err: &io::Error, mode: OutputMode) -> CliResult {
    if err.kind() == io::ErrorKind::BrokenPipe {
        panic!("failed printing to stdout: {err}");
    }
    let message = format!("output could not be written: {err}");
    emit_error(operation, 603, message, mode)
}

/// The printer of one session. Dropping it, as a panic does, prints what is left.
pub struct LiveOutput {
    shared: Arc<Shared>,
    printer: Option<JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Signals the printer: the first text after a pause, or the end.
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Text to print.
    pending: String,
    /// Line ends that follow, once more text does.
    held: usize,
    /// The last printed line has text and no end yet.
    line_open: bool,
    /// The printer waits for the next text.
    idle: bool,
    ended: bool,
    error: Option<io::Error>,
}

impl LiveOutput {
    /// Print everything `session` outputs from now on.
    pub fn attach(session: &mut StataSession) -> Self {
        let shared = Arc::new(Shared::default());
        let sink = Arc::clone(&shared);
        session.set_output_sink(Some(OutputSink::new(move |text| sink.push(text))));
        let printer = Arc::clone(&shared);
        Self {
            shared,
            // Without a thread `end` prints everything.
            printer: std::thread::Builder::new()
                .name("rustata-output".to_string())
                .stack_size(256 * 1024)
                .spawn(move || printer.print())
                .ok(),
        }
    }

    /// Print the rest of a run that ended `without_error` or with one. The first error of printing
    /// comes back only here, also that a reader has gone away (`| head`): the do-file has run to its
    /// end for its other results.
    pub fn finish(mut self, without_error: bool) -> io::Result<()> {
        {
            let mut state = self.shared.lock();
            if without_error {
                state.held = usize::from(std::mem::take(&mut state.line_open));
            }
        }
        self.end();
        self.shared.lock().error.take().map_or(Ok(()), Err)
    }

    fn end(&mut self) {
        {
            let mut state = self.shared.lock();
            if state.ended {
                return;
            }
            state.release_held();
            state.ended = true;
        }
        self.shared.changed.notify_all();
        match self.printer.take() {
            Some(printer) => drop(printer.join()),
            None => self.shared.print(),
        }
    }
}

impl Drop for LiveOutput {
    fn drop(&mut self) {
        self.end();
    }
}

impl State {
    fn push(&mut self, text: &str) {
        let body = text.trim_end_matches('\n');
        let mut line_ends = text.len() - body.len();
        if !body.is_empty() {
            self.release_held();
            self.pending.push_str(body);
            self.line_open = true;
        }
        if line_ends > 0 && self.line_open {
            self.pending.push('\n');
            self.line_open = false;
            line_ends -= 1;
        }
        self.held += line_ends;
    }

    fn release_held(&mut self) {
        let held = std::mem::take(&mut self.held);
        self.pending.extend(std::iter::repeat_n('\n', held));
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, text: &str) {
        let mut state = self.lock();
        state.push(text);
        if state.idle && !state.pending.is_empty() {
            state.idle = false;
            self.changed.notify_all();
        }
    }

    /// Print the text of each [`PRINT_DELAY`] until the end.
    fn print(&self) {
        let mut out = io::stdout();
        loop {
            let mut state = self.lock();
            state.idle = state.pending.is_empty();
            state = self
                .changed
                .wait_while(state, |s| s.idle && !s.ended)
                .unwrap_or_else(PoisonError::into_inner);
            state = self
                .changed
                .wait_timeout_while(state, PRINT_DELAY, |s| !s.ended)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            let text = std::mem::take(&mut state.pending);
            let (ended, failed) = (state.ended, state.error.is_some());
            drop(state);
            if !failed
                && !text.is_empty()
                && let Err(err) = out.write_all(text.as_bytes()).and_then(|()| out.flush())
            {
                self.lock().error = Some(err);
            }
            if ended {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a run that outputs `chunks` prints, split anywhere.
    fn printed(chunks: &[&str], without_error: bool) -> String {
        let mut state = State::default();
        for chunk in chunks {
            state.push(chunk);
        }
        if without_error {
            state.held = usize::from(state.line_open);
        }
        state.release_held();
        state.pending
    }

    #[test]
    fn output_in_pieces_is_the_output_printed_at_the_end() {
        let pieces = ["", "\n", "a", "b\n", "\n\n", " \n", "é\nc", "\nd\n\n"];
        for a in pieces {
            for b in pieces {
                for c in pieces {
                    let whole = [a, b, c].concat();
                    let trimmed = whole.trim_end_matches('\n');
                    let line_end = if trimmed.is_empty() { "" } else { "\n" };
                    assert_eq!(printed(&[a, b, c], true), format!("{trimmed}{line_end}"));
                    assert_eq!(printed(&[a, b, c], false), whole);
                }
            }
        }
    }
}
