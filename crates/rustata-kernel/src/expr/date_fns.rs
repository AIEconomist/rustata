//! The date and clock functions that Stata expressions share with Mata:
//! `dofc()`, `hh()`, `mdyhms()`, `nextdow()` and the rest of [`MataReal::date_function`],
//! `Clock()`, `weekly()`, `halfyearly()`, `yearly()`, `today()` and `now()`.

#[cfg(not(target_arch = "wasm32"))]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
use web_time::{SystemTime, UNIX_EPOCH};

use rustata_mata::MataReal;

use super::{arity, num, opt_num, sysmiss, text};
use crate::dataset::StataValue;
use crate::runtime::ado_spine::c_value;
use crate::session::{SessionError, StataSession};

/// Value of the function called `name`, or `None` when it is not a date function. Case matters:
/// `dofc()` reads `%tc` values and `dofC()` reads `%tC` values.
pub(super) fn eval(
    session: &StataSession,
    name: &str,
    vals: &[StataValue],
) -> Option<Result<StataValue, SessionError>> {
    let f = MataReal::date_function(name);
    if f.is_none() && !["now", "today", "Clock", "weekly", "halfyearly", "yearly"].contains(&name) {
        return None;
    }
    let value = || match f {
        None if ["now", "today"].contains(&name) => {
            arity(name, vals, 0, 0)?;
            Ok(present(session, name == "now"))
        }
        None => {
            arity(name, vals, 2, 3)?;
            let (s, mask) = (text(&vals[0])?, text(&vals[1])?);
            let topyear = vals.get(2).map(opt_num).transpose()?;
            let topyear = topyear.map(|y| y.map_or(MataReal::MISSING, MataReal::new));
            Ok(MataReal::date_text(name, s, mask, topyear).map_or_else(sysmiss, num))
        }
        Some(f) => {
            arity(name, vals, f.numbers + f.texts.0, f.numbers + f.texts.1)?;
            let (numbers, texts) = vals.split_at(f.numbers);
            let number = |(i, val): (usize, &StataValue)| match val.as_bytes_if_string() {
                Some(day) if f.weekday && i + 1 == f.numbers => Ok(MataReal::weekday(day)),
                _ => opt_num(val),
            };
            let numbers: Vec<_> =
                (numbers.iter().enumerate().map(number)).collect::<Result<_, _>>()?;
            let texts: Vec<_> = texts.iter().map(text).collect::<Result<_, _>>()?;
            // A missing argument, `.a` too, gives `.`.
            let numbers: Option<Vec<f64>> = numbers.into_iter().collect();
            Ok(numbers
                .and_then(|x| (f.value)(&x, &texts))
                .map_or_else(sysmiss, num))
        }
    };
    Some(value())
}

/// `now()` and `today()`: the local time of `c(current_time)`, with the milliseconds of the clock.
fn present(session: &StataSession, clock: bool) -> StataValue {
    let part = |name: &str| match c_value(session, name) {
        Some(StataValue::Str(part)) => part,
        _ => String::new(),
    };
    let millis = || {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        now.map_or(0, |now| i64::from(now.subsec_millis()))
    };
    let ms = millis();
    let text = part("current_date") + " " + &part("current_time");
    if millis() < ms {
        // A new second began in between.
        return present(session, clock);
    }
    let start = super::parse_clock(text.as_bytes(), b"DMYhms", None);
    start.map_or_else(sysmiss, |start| match clock {
        true => num((start + ms) as f64),
        false => num(start.div_euclid(86_400_000) as f64),
    })
}
