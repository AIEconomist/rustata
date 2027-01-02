//! The persons of `irt` and their answers.

use std::collections::BTreeSet;

use crate::dataset::StataNum;
use crate::estimation::sample::{SampleRoleSpec, build_estimation_sample};
use crate::session::{SessionError, StataSession};

use super::invalid;
use super::model::Groups;
use super::parse::Command;
use super::starts::Responses;

pub(super) struct Sample {
    pub responses: Responses,
    pub esample: Vec<bool>,
    pub groups: Option<Groups>,
}

/// The answer that a value of an item stands for.
fn answer(value: f64) -> Option<bool> {
    (value == 0.0 || value == 1.0).then_some(value == 1.0)
}

pub(super) fn read_sample(
    session: &StataSession,
    command: &Command,
) -> Result<Sample, SessionError> {
    let (items, options) = (&command.items, &command.options);
    let mut required: Vec<String> = options.group.iter().cloned().collect();
    if options.listwise {
        required.extend(items.iter().cloned());
    }
    let data = session.dataset();
    let columns = items.iter().map(|item| {
        let var = data.variable(item);
        let var =
            var.ok_or_else(|| SessionError::runtime(111, format!("variable {item} not found")))?;
        // Black-box Stata 19.5: `r(198)`, not `r(109)`.
        let error = || invalid(format!("item {item} is a string variable"));
        let column = var.data();
        column.is_numeric().then_some(column).ok_or_else(error)
    });
    let columns = columns.collect::<Result<Vec<_>, _>>()?;
    let sample = build_estimation_sample(
        session,
        &SampleRoleSpec {
            if_expr: command.if_expr.clone(),
            in_range: command.in_range.clone(),
            required_numeric_vars: required,
            required_any_type_vars: Vec::new(),
            weight: None,
        },
    )?;
    for (column, item) in columns.iter().zip(items) {
        let values = sample.kept_rows().iter();
        let values = values.filter_map(|row| column.get_num(*row)?.finite());
        let (mut zeros, mut ones) = (false, false);
        for value in values {
            let error = || invalid(format!("item {item} is not coded 0 and 1"));
            let is_one = answer(value).ok_or_else(error)?;
            zeros |= !is_one;
            ones |= is_one;
        }
        // Black-box Stata 19.5: `r(2000)` for an item that nobody answered.
        if !(zeros || ones) {
            return Err(SessionError::runtime(2000, "an item has no observations"));
        }
        if !(zeros && ones) {
            let text = format!("item {item} does not vary");
            return Err(SessionError::runtime(459, text));
        }
    }
    // Who answered nothing is not in the sample.
    let mut cells = Vec::with_capacity(sample.n_kept() * items.len());
    let mut rows = Vec::with_capacity(sample.n_kept());
    for &row in sample.kept_rows() {
        let start = cells.len();
        let answers = columns.iter();
        cells.extend(answers.map(|column| answer(column.get_num(row)?.finite()?)));
        if cells[start..].iter().all(Option::is_none) {
            cells.truncate(start);
        } else {
            rows.push(row);
        }
    }
    let mut esample = vec![false; data.n_obs()];
    rows.iter().for_each(|row| esample[*row] = true);
    let groups = options.group.as_ref();
    let groups = groups.map(|name| read_groups(session, name, &rows));
    let (groups, of_persons) = match groups.transpose()? {
        None => (None, vec![0; rows.len()]),
        Some((groups, of_persons)) => (Some(groups), of_persons),
    };
    Ok(Sample {
        responses: Responses {
            items: items.len(),
            cells,
            groups: of_persons,
        },
        esample,
        groups,
    })
}

/// The groups in `rows`, and the group of each of them.
fn read_groups(
    session: &StataSession,
    name: &str,
    rows: &[usize],
) -> Result<(Groups, Vec<usize>), SessionError> {
    let column = session.dataset().variable(name).map(|var| var.data());
    if column.is_some_and(|column| !column.is_numeric()) {
        let text = format!("{name}: string variables not allowed in group()");
        return Err(SessionError::type_mismatch(text));
    }
    let level = |row: &usize| match column?.get_num(*row)? {
        StataNum::Finite(v) if v.fract() == 0.0 && (0.0..2_147_483_648.0).contains(&v) => {
            Some(v as i64)
        }
        _ => None,
    };
    let of_rows = rows.iter().map(level).collect::<Option<Vec<i64>>>();
    let of_rows = of_rows.ok_or_else(|| {
        let text = format!("{name}: group() needs nonnegative integers");
        SessionError::runtime(459, text)
    })?;
    let levels: BTreeSet<i64> = of_rows.iter().copied().collect();
    let levels: Vec<i64> = levels.into_iter().collect();
    if levels.len() < 2 {
        return Err(invalid(format!("group variable {name} has only one level")));
    }
    let place = |level: &i64| levels.partition_point(|other| other < level);
    let of_persons = of_rows.iter().map(place).collect();
    let var = name.to_string();
    Ok((Groups { var, levels }, of_persons))
}
