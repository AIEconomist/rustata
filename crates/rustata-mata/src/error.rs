//! Mata errors and their exact Stata return codes.
//!
//! Every [`MataError`] maps to the `_rc` the kernel reports to Stata code through
//! [`MataError::stata_rc`], so `capture mata: ...` and `_stata()` callers observe the same
//! return codes as StataNow/SE.

use std::error::Error;
use std::fmt;

/// Result alias used throughout `rustata-mata` and by [`crate::MataHost`] implementations.
pub type MataResult<T> = Result<T, MataError>;

/// Mata compile-time and run-time errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MataError {
    /// Malformed Mata source or a compile-time error (`_rc = 3000`).
    Syntax(String),
    /// A call to a Mata function that is neither built in nor user defined (`_rc = 3499`).
    UnresolvedFunction(String),
    /// A positively identified compiled `.mlib` library, which Rustata never executes
    /// (`_rc = 199`, with its own diagnostic so it is never confused with an unresolved
    /// function).
    UnsupportedBinaryMlib(String),
    /// Execution was cancelled (`_rc = 1`, Stata's "--Break--").
    Interrupted,
    /// A dataset view used after a structural dataset change (`drop`, `keep`, `sort`, `use`,
    /// `clear`, `set obs`, variable add/drop/rename/retype, ...) made its row or column
    /// mapping stale (`_rc = 3498`).
    InvalidatedView(String),
    /// Nonconformable operands (`_rc = 3200`).
    Conformability(String),
    /// Element-type or organisation mismatch. `rc` is in Stata's `3250..=3259` family
    /// (`3250` is the generic "type mismatch"); see [`MataError::type_mismatch`].
    TypeMismatch { rc: i32, message: String },
    /// Subscript out of range (`_rc = 3301`).
    IndexOutOfBounds(String),
    /// Dereference of a `NULL` pointer (`_rc = 3010`).
    NullPointer(String),
    /// Mata `exit(rc)`: unwinds every active Mata function and ends with `rc`.
    Exit(i32),
    /// Any other run-time error with an explicit Stata return code (`error(rc)`,
    /// `_error(rc, msg)`, `3300` argument out of range, `3351` missing values, ...).
    Runtime { rc: i32, message: String },
    /// An error raised by the [`crate::MataHost`] while serving a request (for example a
    /// variable that is not found), carrying the Stata return code to report.
    Host { rc: i32, message: String },
    /// A Mata feature Rustata does not implement yet (`_rc = 199`).
    NotImplemented(String),
    /// Internal runtime contract violation (e.g. a built-in attempting to mutate an
    /// `Arg::ReadOnlyRef` argument in release builds; `_rc = 3498`).
    Internal(String),
}

impl MataError {
    /// Generic type mismatch (`_rc = 3250`).
    #[must_use]
    pub fn type_mismatch(message: impl Into<String>) -> Self {
        Self::TypeMismatch {
            rc: 3250,
            message: message.into(),
        }
    }

    /// Run-time error with an explicit Stata return code.
    #[must_use]
    pub fn runtime(rc: i32, message: impl Into<String>) -> Self {
        Self::Runtime {
            rc,
            message: message.into(),
        }
    }

    /// Host-side error with an explicit Stata return code.
    #[must_use]
    pub fn host(rc: i32, message: impl Into<String>) -> Self {
        Self::Host {
            rc,
            message: message.into(),
        }
    }

    /// The Stata return code (`_rc`) this error produces.
    #[must_use]
    pub const fn stata_rc(&self) -> i32 {
        match self {
            Self::Interrupted => 1,
            Self::UnsupportedBinaryMlib(_) | Self::NotImplemented(_) => 199,
            Self::Syntax(_) => 3000,
            Self::NullPointer(_) => 3010,
            Self::Conformability(_) => 3200,
            Self::IndexOutOfBounds(_) => 3301,
            Self::InvalidatedView(_) | Self::Internal(_) => 3498,
            Self::UnresolvedFunction(_) => 3499,
            Self::Exit(rc) => *rc,
            Self::TypeMismatch { rc, .. } | Self::Runtime { rc, .. } | Self::Host { rc, .. } => *rc,
        }
    }
}

impl MataError {
    /// The diagnostic text, without the `(r(#))` suffix that [`fmt::Display`] appends.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Syntax(message) | Self::Runtime { message, .. } | Self::Host { message, .. } => {
                message.clone()
            }
            Self::UnresolvedFunction(name) => format!("{name}() not found"),
            Self::UnsupportedBinaryMlib(what) => format!(
                "compiled Mata library {what} is not supported: Rustata executes Mata source only"
            ),
            Self::Interrupted => "--Break--".to_string(),
            Self::InvalidatedView(message) => {
                format!("view invalidated by a structural dataset change: {message}")
            }
            Self::Conformability(message) => format!("conformability error: {message}"),
            Self::TypeMismatch { message, .. } => format!("type mismatch: {message}"),
            Self::IndexOutOfBounds(message) => format!("subscript invalid: {message}"),
            Self::NullPointer(message) => {
                format!("attempt to dereference NULL pointer: {message}")
            }
            Self::Exit(_) => "exit".to_string(),
            Self::NotImplemented(what) => format!("not implemented: {what}"),
            Self::Internal(message) => format!("internal Mata error: {message}"),
        }
    }
}

impl fmt::Display for MataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (r({}))", self.message(), self.stata_rc())
    }
}

impl Error for MataError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stata_rc_maps_every_variant_to_its_contract_code() {
        let cases = [
            (MataError::UnresolvedFunction("foo".into()), 3499),
            (MataError::UnsupportedBinaryMlib("lfoo.mlib".into()), 199),
            (MataError::Interrupted, 1),
            (MataError::InvalidatedView("V".into()), 3498),
            (MataError::Internal("ReadOnlyRef mutation".into()), 3498),
            (MataError::Conformability("A + B".into()), 3200),
            (MataError::type_mismatch("real + string"), 3250),
            (
                MataError::TypeMismatch {
                    rc: 3253,
                    message: "nonreal".into(),
                },
                3253,
            ),
            (MataError::IndexOutOfBounds("X[3,1]".into()), 3301),
            (MataError::Syntax("unexpected end of line".into()), 3000),
            (MataError::NullPointer("*p".into()), 3010),
            (MataError::Exit(459), 459),
            (MataError::runtime(3300, "argument out of range"), 3300),
            (MataError::host(111, "variable x not found"), 111),
            (MataError::NotImplemented("svd".into()), 199),
        ];
        for (err, rc) in cases {
            assert_eq!(err.stata_rc(), rc, "{err:?}");
            assert!(err.to_string().ends_with(&format!("(r({rc}))")), "{err}");
        }
    }

    #[test]
    fn unresolved_function_and_binary_mlib_are_distinct_diagnostics() {
        let unresolved = MataError::UnresolvedFunction("myfn".into());
        let mlib = MataError::UnsupportedBinaryMlib("lmylib.mlib".into());
        assert_ne!(unresolved.stata_rc(), mlib.stata_rc());
        assert!(unresolved.to_string().contains("myfn() not found"));
        assert!(
            mlib.to_string()
                .contains("compiled Mata library lmylib.mlib")
        );
    }
}
