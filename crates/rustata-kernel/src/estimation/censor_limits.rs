//! The options `ll` and `ul` of `tobit`, `metobit` and `xttobit`.

use std::collections::BTreeMap;

use crate::dataset::StataNum;
use crate::estimation::fixreg_bridge::extract_numeric_vec;
use crate::estimation::result::EstimationResult;
use crate::estimation::sample::{SampleIndexMap, SampleRoleSpec, build_estimation_sample};
use crate::runtime::expr::eval_scalar_expr;
use crate::session::{SessionError, StataScalar, StataSession, format_macro_number};

/// What `ll` or `ul` asks for.
#[derive(Debug, Clone, Default)]
pub(super) enum LimitOption {
    /// The option is not there.
    #[default]
    None,
    /// `ll()`, which is no limit.
    Empty,
    /// `ll(.)`, which is no limit either.
    Open,
    /// `ll` alone, the least outcome, or `ul` alone, the largest; `ll()` can stand next to it.
    Outcome {
        with_empty: bool,
    },
    /// A number, as `e()` shows it.
    Number(String),
    Variable(String),
}

impl LimitOption {
    /// Read option `name`. Black-box: anything but a number or the name of a variable is an
    /// expression that is worked out once, such as `ln(2)`, `r(min)` or `x + 1` in the first row.
    pub(super) fn read(
        &mut self,
        session: &StataSession,
        name: &str,
        arg: Option<&str>,
    ) -> Result<(), SessionError> {
        let text = match (&*self, arg.map(str::trim)) {
            (Self::Empty, None) | (Self::Outcome { with_empty: false }, Some("")) => {
                *self = Self::Outcome { with_empty: true };
                return Ok(());
            }
            (Self::None, None) => {
                *self = Self::Outcome { with_empty: false };
                return Ok(());
            }
            (Self::None, Some("")) => {
                *self = Self::Empty;
                return Ok(());
            }
            (Self::None, Some(".")) => {
                *self = Self::Open;
                return Ok(());
            }
            (Self::None, Some(text)) => text,
            _ => {
                let text = format!("option {name}() not allowed twice");
                return Err(SessionError::runtime(198, text));
            }
        };
        let invalid = || SessionError::runtime(198, format!("{name}({text}) invalid"));
        if text.parse::<f64>().is_ok_and(f64::is_finite) {
            *self = Self::Number(text.to_string());
            return Ok(());
        }
        let ds = session.dataset();
        if text.chars().all(|c| c.is_alphanumeric() || c == '_')
            && let Ok([var]) = crate::commands::resolve_varlist(ds, text, false).as_deref()
        {
            let data = ds.variable(var).filter(|v| v.storage_type().is_numeric());
            *self = Self::Variable(data.ok_or_else(invalid)?.name.clone());
            return Ok(());
        }
        match eval_scalar_expr(session, text) {
            Ok(StataScalar::Float(value)) => {
                *self = Self::Number(format_macro_number(value));
                Ok(())
            }
            _ => Err(invalid()),
        }
    }
}

/// The least and the largest outcome in the rows of `spec`, as numbers of a macro.
///
/// Black-box: they pass through a macro with 16 digits, so a limit can lie just outside the data
/// and censor nothing.
pub(super) fn outcome_range(
    session: &StataSession,
    depvar: &str,
    spec: &SampleRoleSpec,
) -> Result<[String; 2], SessionError> {
    let sample = build_estimation_sample(session, spec)?;
    let y = extract_numeric_vec(session.dataset(), depvar, sample.kept_rows())?;
    let least = y.iter().copied().fold(f64::INFINITY, f64::min);
    let largest = y.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Ok([least, largest].map(format_macro_number))
}

/// A limit: one number, or a number for every row.
#[derive(Debug, Clone)]
enum Limit {
    Number(f64),
    Rows(Vec<f64>),
}

impl Limit {
    fn at(&self, i: usize) -> f64 {
        match self {
            Self::Number(value) => *value,
            Self::Rows(values) => values[i],
        }
    }
}

/// On which side of the limits an outcome is, with the limit.
#[derive(Debug, Clone, Copy)]
pub(super) enum TobitCensor {
    Uncensored,
    Left(f64),
    Right(f64),
}

/// The two limits for a set of rows.
#[derive(Debug, Clone)]
pub(super) struct CensorLimits {
    limits: [Limit; 2],
    texts: [Option<String>; 2],
}

impl CensorLimits {
    /// The limits in the rows of `sample`. `range` gives the least and the largest outcome.
    pub(super) fn new(
        session: &StataSession,
        options: [&LimitOption; 2],
        sample: &SampleIndexMap,
        range: impl FnOnce() -> Result<[String; 2], SessionError>,
    ) -> Result<Self, SessionError> {
        let outcomes = match options
            .iter()
            .any(|o| matches!(o, LimitOption::Outcome { .. }))
        {
            true => range()?.map(Some),
            false => [None, None],
        };
        let mut texts = outcomes;
        for (text, option) in texts.iter_mut().zip(options) {
            match option {
                LimitOption::Outcome { .. } => {}
                LimitOption::None | LimitOption::Empty | LimitOption::Open => *text = None,
                LimitOption::Number(name) | LimitOption::Variable(name) => {
                    *text = Some(name.clone());
                }
            }
        }
        let limits = Self::read(session, texts.clone(), sample.kept_rows())?;
        for i in 0..sample.n_kept() {
            let [lower, upper] = [limits[0].at(i), limits[1].at(i)];
            // A missing value is above every number.
            if lower > upper || lower.is_nan() && upper.is_finite() {
                let text = "lower censoring limit must be less than upper limit";
                return Err(SessionError::runtime(198, text));
            }
            // Black-box: every outcome is below a lower limit that is missing.
            if lower.is_nan() {
                return Err(infeasible());
            }
        }
        Ok(Self { limits, texts })
    }

    /// The limits of a fit in every row of the data.
    pub(super) fn of_fit(
        session: &StataSession,
        est: &EstimationResult,
    ) -> Result<Self, SessionError> {
        let texts = ["limit_l", "limit_u"].map(|name| est.macros.get(name).cloned());
        if texts.contains(&None) {
            let text = "the limits of the fit are not stored; fit the model again";
            return Err(SessionError::runtime(301, text));
        }
        let rows: Vec<usize> = (0..session.dataset().n_obs()).collect();
        let limits = Self::read(session, texts.clone(), &rows)?;
        Ok(Self { limits, texts })
    }

    fn read(
        session: &StataSession,
        texts: [Option<String>; 2],
        rows: &[usize],
    ) -> Result<[Limit; 2], SessionError> {
        let read = |text: Option<String>, open: f64, if_missing: f64| -> Result<_, SessionError> {
            match text {
                None => Ok(Limit::Number(open)),
                // A variable can be called `inf`.
                Some(text) => match session.dataset().variable(&text) {
                    None => match text.parse::<f64>() {
                        Ok(value) if value.is_finite() => Ok(Limit::Number(value)),
                        _ if text == "-inf" => Ok(Limit::Number(f64::NEG_INFINITY)),
                        _ if text == "+inf" => Ok(Limit::Number(f64::INFINITY)),
                        _ => {
                            let text = format!("variable {text} not found");
                            Err(SessionError::runtime(111, text))
                        }
                    },
                    Some(data) if data.storage_type().is_string() => {
                        Err(SessionError::runtime(109, format!("{text} is a string")))
                    }
                    Some(data) => {
                        let value = |&row: &usize| match data.data().get_num(row) {
                            Some(StataNum::Finite(value)) => value,
                            // Black-box: no outcome is above an upper limit that is missing.
                            _ => if_missing,
                        };
                        Ok(Limit::Rows(rows.iter().map(value).collect()))
                    }
                },
            }
        };
        let [lower, upper] = texts;
        Ok([
            read(lower, f64::NEG_INFINITY, f64::NAN)?,
            read(upper, f64::INFINITY, f64::INFINITY)?,
        ])
    }

    /// Where outcome `y` of row `i` is; `None` if the lower limit is missing there.
    pub(super) fn side(&self, i: usize, y: f64) -> Option<TobitCensor> {
        let [lower, upper] = [self.limits[0].at(i), self.limits[1].at(i)];
        if lower.is_nan() {
            None
        } else if y <= lower {
            Some(TobitCensor::Left(lower))
        } else if y >= upper {
            Some(TobitCensor::Right(upper))
        } else {
            Some(TobitCensor::Uncensored)
        }
    }

    /// Whether both limits are the same number.
    pub(super) fn meet(&self) -> bool {
        matches!(self.limits, [Limit::Number(lower), Limit::Number(upper)] if lower == upper)
    }

    pub(super) fn put_macros(&self, macros: &mut BTreeMap<String, String>) {
        let [lower, upper] = self.texts.each_ref();
        for (option, limit, text, open) in [
            ("llopt", "limit_l", lower, "-inf"),
            ("ulopt", "limit_u", upper, "+inf"),
        ] {
            let shown = text.as_deref().unwrap_or(open);
            macros.insert(limit.to_string(), shown.to_string());
            macros.extend(text.as_ref().map(|text| (option.to_string(), text.clone())));
        }
    }
}

/// Black-box: the search has no start where all outcomes are censored on one side.
pub(super) fn infeasible() -> SessionError {
    SessionError::runtime(1400, "initial values not feasible")
}
