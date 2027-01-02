//! Cooperative cancellation ([`CancelToken`]) and streaming output ([`OutputSink`]).
//!
//! A [`CancelToken`] is shared between a session and whoever may cancel it (a protocol worker's
//! `session.cancel` handler, a UI thread). It is polled at every statement and loop-iteration
//! boundary of the runtime, inside the `fixreg-core` solvers (`Ctx.interrupt`), on every Mata
//! loop back-edge and function call (`MataHost::is_interrupted`), and in the kernel's own
//! iterative estimators. A cancelled command fails with [`SessionError::interrupted`]
//! (`_rc = 1`, Stata's `--Break--`). The token stays set until [`CancelToken::reset`], so a
//! `capture` cannot swallow a cancellation: the next boundary re-raises it.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::SessionError;
use super::held::Held;

/// Stata's return code for a user break.
pub const INTERRUPTED_RC: i32 = 1;

/// Diagnostic text of a cancelled command (Stata's `--Break--`).
pub const INTERRUPTED_MESSAGE: &str = "--Break--";

type PollFn = dyn Fn() -> bool + Send + Sync;

/// Shared cancellation flag (`Arc<AtomicBool>`); clones observe and set the same flag.
#[derive(Clone)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
    /// Calls of the solver poll ([`Self::as_poll`]) so far.
    solver_polls: Arc<AtomicU64>,
    /// The same flag as a `Fn() -> bool`, so solver contexts can borrow it as their interrupt
    /// poll (`fixreg_core::api::Ctx::interrupt`).
    poll: Arc<PollFn>,
}

impl CancelToken {
    /// A fresh, uncancelled token.
    #[must_use]
    pub fn new() -> Self {
        Self::with_trip(None)
    }

    /// A token that cancels itself on the `polls`-th call of its solver poll
    /// ([`Self::as_poll`], i.e. `fixreg_core::api::Ctx::interrupt`), exactly as if
    /// [`Self::cancel`] had been called from another thread at that moment. The trip fires once:
    /// after a [`Self::reset`] the token behaves like [`Self::new`].
    ///
    /// Statement boundaries and the Mata VM read the flag without consuming polls, so this makes
    /// a cancellation that lands strictly inside a solver deterministic (tests, diagnostics).
    /// `polls == 0` never trips.
    #[must_use]
    pub fn cancelling_after_solver_polls(polls: u64) -> Self {
        Self::with_trip((polls > 0).then_some(polls))
    }

    fn with_trip(trip_at: Option<u64>) -> Self {
        let flag = Arc::new(AtomicBool::new(false));
        let solver_polls = Arc::new(AtomicU64::new(0));
        let (polled, counted) = (Arc::clone(&flag), Arc::clone(&solver_polls));
        // `u64::MAX` = disarmed (the trip already fired, or there is none).
        let armed = AtomicU64::new(trip_at.unwrap_or(u64::MAX));
        Self {
            flag,
            solver_polls,
            poll: Arc::new(move || {
                let n = counted.fetch_add(1, Ordering::AcqRel) + 1;
                let trip = armed.load(Ordering::Acquire);
                if n >= trip
                    && armed
                        .compare_exchange(trip, u64::MAX, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    polled.store(true, Ordering::Release);
                }
                polled.load(Ordering::Acquire)
            }),
        }
    }

    /// How many times the solver poll ([`Self::as_poll`]) has been called on this token (or a
    /// clone of it).
    #[must_use]
    pub fn solver_polls(&self) -> u64 {
        self.solver_polls.load(Ordering::Acquire)
    }

    /// Request cancellation of whatever runs under this token.
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    /// Clear a cancellation request (before the next command runs).
    pub fn reset(&self) {
        self.flag.store(false, Ordering::Release);
    }

    /// Whether cancellation has been requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    /// `Err(SessionError::interrupted())` once cancellation has been requested.
    pub fn check(&self) -> Result<(), SessionError> {
        if self.is_cancelled() {
            Err(SessionError::interrupted())
        } else {
            Ok(())
        }
    }

    /// The flag as an interrupt poll (`true` = cancelled), borrowed for the token's lifetime.
    pub fn as_poll(&self) -> &(dyn Fn() -> bool + Send + Sync) {
        &*self.poll
    }

    /// Whether `other` shares this token's flag.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.flag, &other.flag)
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

/// Notification delivered to an [`OutputSink`] estimation observer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EstimationEvent {
    /// A visible estimation finished and produced active `e(b)` results.
    Fit,
    /// Active `e()` results were mutated in place (for example by `ereturn repost`,
    /// `ereturn local|scalar|matrix`, or `estadd`) without changing `estimation_generation`.
    Updated,
    /// A non-fitting command (such as `estimates store`, `eststo`, `estadd`, `estimates drop`,
    /// `estimates clear`, or `estimates replay`) updated `estimation_generation` from `previous`
    /// and/or associated the active fit with a stored estimate name.
    Retagged {
        previous: u64,
        stored_name: Option<String>,
    },
    /// A non-fitting command (such as `estimates restore`, `estimates use`, `_estimates unhold`,
    /// or a program-exit restore) changed `estimation_generation` without fitting a new model.
    Restored,
}

type EstimationObserver = Arc<dyn Fn(&super::StataSession, EstimationEvent) + Send + Sync>;

/// Streaming output callback: receives every chunk of visible session output (each
/// `write_output_line` line with its trailing newline, and every `write_output_text` chunk) as
/// it is produced, in addition to the session's output buffer.
#[derive(Clone)]
pub struct OutputSink {
    text: Arc<dyn Fn(&str) + Send + Sync>,
    estimation: Option<EstimationObserver>,
}

impl OutputSink {
    /// Wrap `callback`.
    #[must_use]
    pub fn new(callback: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            text: Arc::new(callback),
            estimation: None,
        }
    }

    /// Observe visible estimates before another command can replace the active results.
    #[must_use]
    pub fn with_estimation(
        mut self,
        callback: impl Fn(&super::StataSession, EstimationEvent) + Send + Sync + 'static,
    ) -> Self {
        self.estimation = Some(Arc::new(callback));
        self
    }

    pub(crate) fn observes_estimation(&self) -> bool {
        self.estimation.is_some()
    }

    pub(crate) fn emit_estimation(&self, session: &super::StataSession, event: EstimationEvent) {
        if let Some(callback) = &self.estimation {
            callback(session, event);
        }
    }

    /// Deliver one output chunk.
    pub fn emit(&self, text: &str) {
        (self.text)(text);
    }
}

impl super::StataSession {
    /// Whether this session's output sink observes estimations, without noting a read of
    /// `output_sink` for parallel-repetition or kept-fit tracking.
    pub(crate) fn observes_estimation_unnoted(&self) -> bool {
        let touched = self.output_sink.was_touched();
        let observes = self
            .output_sink
            .as_ref()
            .is_some_and(OutputSink::observes_estimation);
        self.output_sink.note(touched);
        observes
    }

    /// Whether active `e()` carries a non-empty `e(cmd)` and 1xK `e(b)` vector, without noting
    /// a read of `e()` for parallel-repetition or kept-fit tracking.
    pub(crate) fn has_estimation_card_unnoted(&self) -> bool {
        let e = &self.e_returns;
        e.macros.get("cmd").is_some_and(|c| !c.trim().is_empty())
            && e.matrices
                .get("b")
                .is_some_and(|b| b.rows == 1 && b.cols > 0)
    }

    /// Deliver an estimation observer event when an estimation observer is installed.
    ///
    /// Reading `output_sink` (a `Kept` field) happens only when an observer is actually
    /// notified, so quiet fits and sessions without an observer never refuse parallel
    /// repetitions or kept fits.
    pub(crate) fn emit_estimation_event(&self, event: EstimationEvent) {
        if !self.observes_estimation_unnoted() {
            return;
        }
        if let Some(sink) = self.output_sink() {
            sink.emit_estimation(self, event);
        }
    }
}

impl fmt::Debug for OutputSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OutputSink(..)")
    }
}

impl SessionError {
    /// A cancelled command: `_rc = 1`, Stata's `--Break--`.
    #[must_use]
    pub fn interrupted() -> Self {
        Self::RuntimeError {
            message: INTERRUPTED_MESSAGE.to_string(),
            rc: INTERRUPTED_RC,
        }
    }

    /// Whether this is a cancellation (`_rc = 1` with the `--Break--` diagnostic; an `exit 1`
    /// or `error 1` is not).
    #[must_use]
    pub fn is_interrupted(&self) -> bool {
        matches!(
            self,
            Self::RuntimeError { rc: INTERRUPTED_RC, message } if message == INTERRUPTED_MESSAGE
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_the_flag_and_reset_clears_it() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        assert!(token.check().is_ok());
        token.cancel();
        assert!(clone.is_cancelled());
        assert!((clone.as_poll())());
        let err = clone.check().unwrap_err();
        assert_eq!(err.rc(), 1);
        assert!(err.is_interrupted());
        assert!(err.to_string().contains("Break"));
        clone.reset();
        assert!(!token.is_cancelled());
        assert!(token.same_as(&clone));
        assert!(!token.same_as(&CancelToken::default()));
    }

    #[test]
    fn solver_poll_budget_trips_once_and_counts_polls() {
        let token = CancelToken::cancelling_after_solver_polls(3);
        let poll = token.as_poll();
        assert!(!poll());
        assert!(!poll());
        // Reading the flag directly (statement boundaries, Mata) consumes no polls.
        assert!(!token.is_cancelled());
        assert!(poll(), "the third solver poll trips the cancellation");
        assert!(token.is_cancelled() && token.check().unwrap_err().is_interrupted());
        assert_eq!(token.solver_polls(), 3);
        token.reset();
        assert!(!poll() && !poll(), "the trip fires once");
        assert_eq!(token.solver_polls(), 5);

        let never = CancelToken::cancelling_after_solver_polls(0);
        assert!(!(never.as_poll())());
        assert_eq!(never.solver_polls(), 1);
        never.cancel();
        assert!((never.as_poll())());
    }

    #[test]
    fn output_sink_forwards_chunks() {
        let seen = Arc::new(std::sync::Mutex::new(String::new()));
        let sink = {
            let seen = Arc::clone(&seen);
            OutputSink::new(move |text| seen.lock().unwrap().push_str(text))
        };
        sink.emit("a\n");
        sink.clone().emit("b");
        assert_eq!(*seen.lock().unwrap(), "a\nb");
        assert_eq!(format!("{sink:?}"), "OutputSink(..)");
    }
}
