//! `predict` after `irt`: the mean and the standard deviation of the trait given the answers, on the
//! grids of the fit ([IRT] irt 1pl postestimation, empirical Bayes means), and the probability of
//! an answer 1 to each item at that mean.

use crate::commands::split_options;
use crate::dataset::{StataNum, StataStorageType};
use crate::estimation::ml_common::abbrev;
use crate::estimation::predict::{
    add_prediction_variable, parse_predict_targets, predict_head_and_mask,
};
use crate::estimation::result::EstimationResult;
use crate::runtime::ado_loader::split_option_tokens;
use crate::session::{SessionError, StataSession};

use super::kernel::{Kernel, Posterior, chances};
use super::model::TRAIT;
use super::{Fitted, invalid};

/// Options of Stata's `predict` after `irt` that are not here yet, with the letters that they need.
const MISSING: [(&str, usize); 9] = [
    ("xb", 2),
    ("scores", 2),
    ("ebmodes", 6),
    ("marginal", 3),
    ("conditional", 4),
    ("outcome", 3),
    ("intpoints", 4),
    ("iterate", 4),
    ("tolerance", 3),
];

pub(crate) fn predict_irt(
    session: &mut StataSession,
    est: &EstimationResult,
    rest: &str,
) -> Result<(), SessionError> {
    let fitted = Fitted::from_results(est);
    let fitted = fitted.ok_or_else(|| SessionError::runtime(301, "last estimates not found"))?;
    let (main, options) = split_options(rest);
    let (mut latent, mut is_probability, mut has_means) = (false, false, false);
    let mut se_name = None;
    for option in split_option_tokens(options) {
        let (name, arg) = (option.name.as_str(), option.arg.as_deref().map(str::trim));
        if abbrev(name, "latent", 3) {
            option.no_arg()?;
            latent = true;
        } else if name == "se" {
            let arg = arg.filter(|arg| !arg.is_empty());
            let arg = arg.ok_or_else(|| invalid("option se() needs a new variable"))?;
            se_name = Some(arg.to_string());
        } else if abbrev(name, "ebmeans", 6) || name == "pr" {
            option.no_arg()?;
            is_probability |= name == "pr";
            has_means |= name != "pr";
        } else if MISSING
            .iter()
            .any(|(full, least)| abbrev(name, full, *least))
        {
            let text = format!("predict, {name} after irt");
            return Err(SessionError::not_implemented(text));
        } else {
            return Err(SessionError::option_not_allowed(name));
        }
    }
    if latent && is_probability {
        return Err(invalid("only one statistic may be specified"));
    }
    if se_name.is_some() && !latent {
        return Err(invalid("option se() requires option latent"));
    }
    let (head, mask) = predict_head_and_mask(session, main)?;
    let float = StataStorageType::Float;
    let items = &fitted.model.items;
    let most = if latent { 1 } else { items.len() };
    let targets = parse_predict_targets(session, &head, most, float)?.vars;
    let too_many = || SessionError::runtime(103, "too many variables specified");
    if targets.len() > most {
        return Err(too_many());
    }
    if targets.len() != 1 && targets.len() != most {
        return Err(SessionError::runtime(102, "too few variables specified"));
    }
    let se = match &se_name {
        None => None,
        Some(text) => {
            let mut all = parse_predict_targets(session, text, 1, float)?.vars;
            if all.len() > 1 {
                return Err(too_many());
            }
            all.pop()
        }
    };
    if let Some((se, _)) = se.as_ref().filter(|(se, _)| *se == targets[0].0) {
        let text = format!("variable {se} already defined");
        return Err(SessionError::runtime(110, text));
    }
    for (is_assumed, what) in [
        (!latent && !is_probability, "pr"),
        (!latent && !has_means, "conditional(ebmeans)"),
        (latent && !has_means, "ebmeans"),
    ] {
        if is_assumed {
            session.write_output_line(&format!("(option {what} assumed)"));
        }
    }
    let text = format!("(using {} quadrature points)", fitted.points);
    session.write_output_line(&text);
    let b = fitted.layout.free_of(&fitted.b);
    if fitted.layout.all_of(&b) != fitted.b {
        let text = "predict after irt where e(b) is not that of the model";
        return Err(SessionError::not_implemented(text));
    }
    let posteriors = posteriors(session, &fitted, &b, &mask, latent)?;
    let mean = |own: &Option<Posterior>| own.map(|own| own.mean);
    if !latent {
        for (i, ((name, storage), item)) in targets.iter().zip(items).enumerate() {
            let chance = |mean: f64| chances(b[0] * mean + b[1 + i]).1;
            let values = posteriors.iter().map(|own| mean(own).map(chance));
            let values: Vec<_> = values.collect();
            let label = format!("Predicted probability ({item})");
            add_prediction_variable(session, name, *storage, &values, &label)?;
        }
        return Ok(());
    }
    // Black-box Stata 19.5: `se()` comes first in the dataset.
    let label = format!("empirical Bayes means for {TRAIT}");
    if let Some((se, storage)) = se {
        let sds: Vec<_> = posteriors.iter().map(|own| own.map(|own| own.sd)).collect();
        let label = format!("S.E. of {label}");
        add_prediction_variable(session, &se, storage, &sds, &label)?;
    }
    let (name, storage) = &targets[0];
    let means: Vec<_> = posteriors.iter().map(mean).collect();
    add_prediction_variable(session, name, *storage, &means, &label)?;
    Ok(())
}

/// The trait for the rows in `mask`, at the numbers `b` that the fit chose. Rows where the group is
/// missing have it only with `latent`, and those of a group that no one in the sample has do not.
fn posteriors(
    session: &StataSession,
    fitted: &Fitted,
    b: &[f64],
    mask: &[bool],
    latent: bool,
) -> Result<Vec<Option<Posterior>>, SessionError> {
    let data = session.dataset();
    let column = |name: &String| {
        let var = data.variable(name).map(|var| var.data());
        var.ok_or_else(|| SessionError::runtime(111, format!("variable {name} not found")))
    };
    let model = &fitted.model;
    let (k, groups) = (model.items.len(), model.group_count());
    let columns = model.items.iter().map(column);
    let columns = columns.collect::<Result<Vec<_>, _>>()?;
    let group_column = model.groups.as_ref().map(|groups| column(&groups.var));
    let group_column = group_column.transpose()?;
    // Black-box Stata 19.5: only the group has to be numeric. A string item counts as missing.
    if group_column.is_some_and(|column| !column.is_numeric()) {
        return Err(SessionError::type_mismatch("type mismatch"));
    }
    let mut all = vec![None; mask.len()];
    // For each group its rows, and their answers.
    let mut persons = vec![(Vec::new(), Vec::new()); groups];
    for row in (0..data.n_obs()).filter(|row| mask[*row]) {
        let mut group = Some(0);
        if let (Some(own), Some(column)) = (&model.groups, group_column) {
            let level = column.get_num(row).and_then(StataNum::finite);
            let Some(level) = level else {
                // Black-box Stata 19.5: the mean and the standard deviation of the last group,
                // whatever the answers.
                if let Some((mean, var)) = fitted.layout.latents.last().filter(|_| latent) {
                    all[row] = Some(Posterior {
                        mean: mean.map_or(0.0, |at| fitted.b[at]),
                        sd: fitted.b[*var].sqrt(),
                    });
                }
                continue;
            };
            group = own.levels.iter().position(|own| *own as f64 == level);
        }
        let Some((rows, answers)) = group.map(|group| &mut persons[group]) else {
            continue;
        };
        for column in &columns {
            let code = column.get_num(row).and_then(StataNum::finite);
            // Black-box Stata 19.5: in new data also other numbers than 1 count as 1.
            answers.push(code.map(|code| code != 0.0));
        }
        rows.push(row);
    }
    // Black-box Stata 19.5: each group stops moving its grids by itself.
    for (group, (rows, answers)) in persons.iter().enumerate() {
        let kernel = Kernel::new(
            k,
            groups,
            answers.chunks_exact(k).map(|own| (group, own)),
            fitted.points,
            session.processors(),
        );
        let posteriors = kernel.posteriors(b).ok_or_else(|| {
            SessionError::runtime(430, "the quadrature does not settle at these estimates")
        })?;
        for (row, bucket) in rows.iter().zip(kernel.bucket_of()) {
            all[*row] = Some(posteriors[*bucket]);
        }
    }
    Ok(all)
}
