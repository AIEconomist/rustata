//! `mi impute`: `mvn` by data augmentation, `chained` by one model per variable in turn, and these
//! models (`regress`, `pmm`, `logit`, `ologit`, `mlogit`) for a single variable.
//!
//! The random numbers are drawn in the order of black-box Stata 19.5, so the same seed gives the same
//! imputations. Other methods and options are r(199).

use super::super::bootstrap::{bits, from_bits};
use super::super::ivregress::cholesky;
use super::super::ml_common::{invert_sym, matmul, sym_eigen, sym_invsym_pivoted, transpose};
use super::super::rolling::f64_to_column;
use super::*;
use crate::dataset::cast_column;
use crate::runtime::expr::{Expr, checked_draw, expr_mentions_ident, parse_expr};
use StataStorageType::{Byte, Double, Float, Int, Long};
use std::collections::BTreeMap;

/// The variables that a run needs in its copy of the data.
const USE: &str = "__mi_use";
const SCORE: &str = "__mi_xb";
const VARIES: &str = "an imputation sample that varies across imputations";
const COMMON: &str = "add/3 replace/3 rseed/5 force/5 double/6 noisily/3 dots/3";

type Settings = HashMap<&'static str, String>;

/// The options with their arguments, by their full names in `lists`.
fn settings(text: &str, lists: [&'static str; 2]) -> Outcome<Settings> {
    let mut found = HashMap::new();
    for option in parse_options(text)? {
        let raw = &option.raw_name;
        let name = lists.iter().find_map(|list| full_name(list, raw));
        let name = name.ok_or_else(|| absent(format!("mi impute, {raw}")))?;
        let arg = option.arg.unwrap_or_default().trim().to_string();
        let fits = match name {
            "add" | "knn" | "burnin" | "burnbetween" => arg.parse::<usize>().is_ok(),
            "prior" if arg != "uniform" => return Err(absent("mi impute, prior()")),
            "prior" | "rseed" => !arg.is_empty(),
            _ => arg.is_empty(),
        };
        if !fits || found.insert(name, arg).is_some() {
            return Err(fail(198, format!("option {name} invalid")));
        }
    }
    Ok(found)
}

fn number(o: &Settings, name: &str) -> Option<usize> {
    o.get(name)?.parse().ok()
}

fn model(name: &str) -> Outcome<&'static str> {
    let full = full_name("regress/3 pmm/3 logit/4 ologit/4 mlogit/4", name);
    full.ok_or_else(|| absent(format!("mi impute {name}")))
}

/// One variable to impute, with the rows in use where it has a value and those where it gets one.
struct Target {
    name: String,
    model: &'static str,
    donors: usize,
    known: Vec<usize>,
    missing: Vec<usize>,
    /// The types for the original data and for each imputation.
    kinds: Vec<StataStorageType>,
}

/// Values by imputation, variable and observation.
type Filled = Vec<Vec<Vec<f64>>>;

struct Job {
    /// From the fewest missing values to the most.
    targets: Vec<Target>,
    covariates: String,
    /// The observations in the sample.
    used: Vec<f64>,
    first: usize,
    count: usize,
    burnin: usize,
    between: usize,
    /// Whether each variable is missing wherever the one before it is.
    nested: bool,
    chained: bool,
    /// The covariates of the old imputations.
    own: Vec<Vec<(String, ColumnData)>>,
    force: bool,
    augment: bool,
}

pub(super) fn impute(session: &mut StataSession, args: &str, run: &Repeat<'_>) -> Outcome {
    // The condition does not see the results of the command before.
    session.r_returns_mut().clear();
    let mut mi = Mi::of(session.dataset())?;
    let (main, options) = split_options(args);
    let (method, rest) = main.split_once(char::is_whitespace).unwrap_or((main, ""));
    let method = full_name("mvn/3 chained/7", method).map_or_else(|| model(method), Ok)?;
    let (joint, chained) = (method == "mvn", method == "chained");
    let own = match method {
        "mvn" => "burnin/6 burnbetween/5 prior/5 nolog/5",
        "chained" => "burnin/6 augment/3",
        "pmm" => "knn/3",
        "regress" => "",
        _ => "augment/3",
    };
    let o = settings(options, [COMMON, own])?;
    let (body, weight) = extract_raw_weight_clause(rest);
    let (body, condition, range) = extract_if_in(&body)?;
    if range.is_some() || joint && weight.is_some() {
        return Err(fail(101, "weights and in range not allowed"));
    } else if weight.is_some() {
        return Err(absent("mi impute with weights"));
    }
    let body = body.trim();
    let equal = find_top_level(body, '=').map(|at| (&body[..at], &body[at + 1..]));
    let (left, covariates) = equal.unwrap_or(match joint || chained {
        true => (body, ""),
        false => body.split_once(char::is_whitespace).unwrap_or((body, "")),
    });
    let data = session.dataset().clone();
    let mut sets = mi.sets(&data)?;
    // Stata would run `mi update` first. Data that it changes are refused, and stay as they are.
    let new = unregister(session, &[], false)
        .and_then(|()| Mi::of(session.dataset())?.sets(session.dataset()));
    session.set_dataset(data.clone());
    let fresh = |(old, new): (&StataDataset, &StataDataset)| {
        old.variables().iter().all(|var| {
            let new = new.variable(&var.name).map(StataVariable::data);
            new.is_some_and(|new| (0..old.n_obs()).all(|row| new.get(row) == var.data().get(row)))
        })
    };
    if !sets.iter().zip(&new?).all(fresh) {
        return Err(absent("mi impute with data that need mi update"));
    }
    // The variables with their models and numbers of donors.
    let mut plan = Vec::new();
    let mut left = left.trim();
    if !chained {
        let single = if joint { "regress" } else { method };
        plan.push((left, single, number(&o, "knn").unwrap_or(0)));
    }
    while chained && !left.is_empty() {
        let closes = |at: &usize| {
            let part = &left[..=*at];
            part.matches('(').count() == part.matches(')').count()
        };
        let mut ends = left.match_indices(')').map(|(at, _)| at);
        let close = ends.find(closes).filter(|_| left.starts_with('('));
        let close = close.ok_or_else(|| fail(198, "(method) variables expected"))?;
        let next = left[close..].find('(').map_or(left.len(), |at| close + at);
        let (name, options) = split_options(&left[1..close]);
        let name = model(name.trim())?;
        let own = settings(options, ["", if name == "pmm" { "knn/3" } else { "" }])?;
        let donors = number(&own, "knn").unwrap_or(0);
        plan.push((&left[close + 1..next], name, donors));
        left = &left[next..];
    }
    let condition = condition.unwrap_or_else(|| "1".to_string());
    // Stata evaluates it again after commands of its own, which replace the results of the last one.
    if !joint && parse_expr(&format!("({condition})")).is_ok_and(|expr| of_results(&expr)) {
        return Err(absent("mi impute with e() or r() in the condition"));
    }
    let mut work = marked(session, run, &sets[0], &condition)?;
    let mut used = column_of(&work, USE);
    // An observation with `.a` in one of the variables does not count for their order, and is not in
    // the sample of `mvn`.
    let mut hard = vec![false; used.len()];
    for (list, ..) in &plan {
        for name in resolve_varlist(&sets[0], list, false)? {
            let (values, var) = (column_of(&sets[0], &name), sets[0].variable(&name));
            let soft = |row| var.is_some_and(|var| is_dot(var, row));
            (0..used.len()).for_each(|row| hard[row] |= values[row].is_nan() && !soft(row));
        }
    }
    let out = (0..used.len()).filter(|row| joint && hard[*row]);
    out.for_each(|row| used[row] = 0.0);
    work.replace_variable_data(USE, f64_to_column(Byte, &used))?;
    if !used.contains(&1.0) {
        return Err(fail(2000, "no observations"));
    }
    let (old, add) = (mi.count, number(&o, "add").unwrap_or(0));
    let mut targets = Vec::new();
    for (list, model, donors) in plan {
        if model == "pmm" && donors == 0 {
            return Err(fail(198, "pmm needs the option knn()"));
        }
        for name in resolve_varlist(&sets[0], list, false)? {
            let values = column_of(&sets[0], &name);
            let var = sets[0].variable(&name);
            let Some(var) = var.filter(|_| mi.lists[0].contains(&name)) else {
                return Err(fail(198, format!("{name} is not registered as imputed")));
            };
            let rows = || (0..values.len()).filter(|row| used[*row] == 1.0);
            let small = kind_of(&values, var.storage_type());
            let missing: Vec<usize> = rows().filter(|row| is_dot(var, *row)).collect();
            // `mvn` makes a variable `float`, if that keeps every digit. In the long styles it has the
            // imputations too.
            let fits = |x: &f64| x.is_nan() || f64::from(*x as f32) == *x;
            let exact = |set| column_of(set, &name).iter().all(fits);
            let exact = joint && (mi.wide() && exact(&sets[0]) || sets.iter().all(exact));
            let double = o.contains_key("double");
            let [base, new] = match (model, if exact { small } else { var.storage_type() }) {
                _ if double && joint && missing.is_empty() => [Double; 2],
                _ if double => [kind_of(&values, Double), Double],
                (_, Long | Double) if exact => [Float, Float],
                (_, Long | Double) if joint && missing.is_empty() => [var.storage_type(); 2],
                (_, own) if missing.is_empty() && own != Double => [Float, Float],
                ("regress", Double | Long) => [small, Double],
                ("regress", _) => [small, Float],
                (_, own) => [small, own],
            };
            let mut kinds = vec![new; 1 + old + add.min(1000)];
            kinds[0] = base;
            // In the wide style an old copy keeps the digits for which it has room.
            let copies = mi.wide() && !double;
            for (kind, set) in kinds.iter_mut().zip(&sets).skip(1).filter(|_| copies) {
                let own = set.variable(&name).map(StataVariable::storage_type);
                *kind = if matches!(own, Some(Long | Double)) {
                    Double
                } else {
                    Float
                };
            }
            targets.push(Target {
                known: rows().filter(|row| values[*row].is_finite()).collect(),
                missing,
                name,
                model,
                donors,
                kinds,
            });
        }
    }
    let names: Vec<String> = targets.iter().map(|target| target.name.clone()).collect();
    let mut words = Vec::new();
    if !covariates.trim().is_empty() {
        run(session, &format!("fvrevar {covariates}, list"))?;
        let list = session.r_returns().get_macro("varlist").unwrap_or_default();
        words.extend(list.split_whitespace().map(str::to_string));
        session.r_returns_mut().clear();
    }
    let once: HashSet<&String> = names.iter().collect();
    let fine = joint || chained || names.len() == 1;
    let fine = fine && !names.is_empty() && names.len() == once.len();
    if !fine || words.iter().any(|word| once.contains(word)) {
        return Err(fail(198, "too many variables, or one more than once"));
    }
    let first = 1 + if o.contains_key("replace") { 0 } else { old };
    let burnin = number(&o, "burnin").unwrap_or(if joint { 100 } else { 10 });
    let between = number(&o, "burnbetween").unwrap_or(100);
    if first > old + add || old + add > 1000 {
        return Err(fail(198, "add() or replace required"));
    } else if joint && burnin.min(between) == 0 {
        return Err(fail(198, "burnin() and burnbetween() must be positive"));
    }
    let lacks = |target: &Target| -> Vec<usize> {
        let missing = target.missing.iter().copied();
        missing.filter(|row| !hard[*row]).collect()
    };
    // Without missing values nothing is added.
    let some = targets.iter().any(|target| !target.missing.is_empty());
    // Stata tests this in the order of the command, and without the covariates.
    if joint && some {
        let of = |target: &Target| column_of(&sets[0], &target.name);
        let values: Vec<Vec<f64>> = targets.iter().map(of).collect();
        let whole = |row: &usize| used[*row] == 1.0 && values.iter().all(|x| x[*row].is_finite());
        let whole: Vec<usize> = (0..used.len()).filter(whole).collect();
        let sum = |a: &[f64], b: &[f64]| whole.iter().map(|row| a[*row] * b[*row]).sum();
        let cross = values.iter().flat_map(|a| values.iter().map(|b| sum(a, b)));
        let cross: Vec<f64> = cross.collect();
        if whole.len() > 1 && distinct(&cross, values.len()).is_none() {
            return Err(fail(498, "the variables are collinear"));
        }
    }
    targets.sort_by_key(|target| lacks(target).len());
    let nested = |pair: &[Target]| {
        let more = lacks(&pair[1]);
        (lacks(&pair[0]).iter()).all(|row| more.binary_search(row).is_ok())
    };
    let nested = !joint && targets.windows(2).all(nested);
    let total = if some { old + add } else { old };
    // Stata evaluates the condition again in the chain. So it cannot name what the chain changes.
    if chained {
        let mut others = sets[0].clone();
        for Target { name, .. } in targets.iter().filter(|target| !target.missing.is_empty()) {
            others.remove_variable(name)?;
            // An abbreviation names it too, before a scalar with that name.
            let named = |expr| {
                let words = (1..=name.len()).filter_map(|end| name.get(..end));
                let mut free = words.filter(|word| others.variable(word).is_none());
                free.any(|word| expr_mentions_ident(&expr, word))
            };
            if parse_expr(&condition).is_ok_and(named) {
                return Err(absent(VARIES));
            }
        }
        marked(session, run, &others, &condition).map_err(|_| absent(VARIES))?;
    }
    // The condition can give other observations when it is evaluated again, and with the values of an
    // imputation that is replaced. One that leaves gets no value, one that enters keeps its own.
    let replaced = sets[..=old].iter().skip(first).filter(|_| !joint);
    let (var, force) = (sets[0].variable(&names[0]), o.contains_key("force"));
    for set in sets[..1].iter().chain(replaced).filter(|_| some) {
        // A single variable to impute has no values yet when the condition is evaluated.
        let (values, mut set) = (column_of(set, &names[0]), set.clone());
        if let Some(own) = var.filter(|_| !chained) {
            set.replace_variable_data(&own.name, own.data().clone())?;
        }
        let now = column_of(&marked(session, run, &set, &condition)?, USE);
        let other = |row: &usize| now[*row] != used[*row] && !(joint && hard[*row]);
        for row in (0..used.len()).filter(other) {
            let gone = var.is_some_and(|var| is_dot(var, row));
            let leaves = gone && used[row] == 1.0;
            if chained || method == "pmm" && !gone || leaves && force {
                return Err(absent(VARIES));
            } else if leaves || gone && values[row].is_nan() && !force {
                return Err(fail(498, VARIES));
            }
        }
    }
    // The imputations that are replaced have their own values of the covariates.
    let own = |set: &StataDataset| -> Vec<_> {
        let column = |name: &String| Some((name.clone(), set.variable(name)?.data().clone()));
        words.iter().filter_map(column).collect()
    };
    // The first imputation of `mvn` has the covariates of the original data.
    let olds = (first..=total).map(|at| sets.get(at).filter(|_| !joint || at > first));
    let job = Job {
        targets,
        covariates: covariates.to_string(),
        used,
        first,
        count: if some { total + 1 - first } else { 0 },
        // Nested missing values need only the first pass.
        burnin: if nested { 0 } else { burnin },
        between,
        nested,
        chained,
        own: olds.map(|set| own(set.unwrap_or(&sets[0]))).collect(),
        force: o.contains_key("force"),
        augment: o.contains_key("augment"),
    };
    if let Some(seed) = o.get("rseed") {
        run(session, &format!("set seed {seed}"))?;
    }

    let mut order = mi.refresh(session, &sets[0])?;
    let before = session.estimation_snapshot();
    let output = session.output_enabled();
    session.set_output_enabled(false);
    session.set_dataset(work);
    let filled = job.fill(session, run, joint);
    session.set_dataset(data.clone());
    session.restore_estimation_snapshot(before);
    session.set_output_enabled(output);
    session.r_returns_mut().clear();
    let filled = filled?;

    sets.resize(total + 1, sets[0].clone());
    for (at, target) in job.targets.iter().enumerate() {
        // A complete variable keeps its type, but not beside others in `mvn`.
        let whole = target.missing.is_empty();
        if !some || whole && !joint {
            continue;
        }
        if let Some(var) = sets[0].variable(&target.name) {
            let data = cast_column(var.data(), target.kinds[0])?;
            sets[0].replace_variable_data(&target.name, data)?;
        }
        // In the long styles the old imputations get the type too. In the wide style the old copies
        // of a complete variable stay as they are.
        let from = match (mi.wide(), whole) {
            (true, true) => old + 1,
            (true, false) => first,
            _ => 1,
        };
        for (m, set) in sets.iter_mut().enumerate().skip(from) {
            // The observations that are left out keep the imputations that they have.
            let new = m.checked_sub(first).map(|new| &filled[new][at]);
            let new = |row: usize| new.filter(|_| job.used[row] == 1.0);
            let own = column_of(set, &target.name).into_iter().enumerate();
            let values = own.map(|(row, x)| new(row).map_or(x, |new| new[row]));
            let values: Vec<f64> = values.collect();
            let kind = target.kinds[m];
            let kind = if whole { kind } else { kind_of(&values, kind) };
            set.replace_variable_data(&target.name, f64_to_column(kind, &values))?;
            // A value that this command does not draw never changes.
            let now = column_of(set, &target.name);
            let kept = |row: usize| values[row].is_nan() || now[row] == values[row];
            if !(0..now.len()).all(|row| new(row).is_some() || kept(row)) {
                return Err(absent("an imputation that loses digits"));
            }
        }
    }
    if mi.style == "flong" && total > old {
        renew(session.dataset_mut(), &mut order, "_mi_m")?;
    }
    mi.count = total;
    let copies = mi.copies(&sets[0]);
    mi.write(session, sets, &order, true)?;
    if mi.wide() {
        let out = session.dataset_mut();
        out.set_sort_keys(Vec::new());
        // New copies have nothing of the variable but the values.
        for name in copies {
            let (old, new) = (data.variable(&name), out.variable(&name));
            let format = new.map(|new| new.data().storage_type().default_format());
            let format = old.map(|old| old.display_format.clone()).or(format);
            out.set_variable_format(&name, format.unwrap_or_default())?;
            out.set_variable_value_label(&name, old.and_then(|old| old.value_label_name.clone()))?;
            out.set_variable_label(&name, old.and_then(|old| old.label.clone()))?;
        }
    }

    let title = ["Univariate imputation", "Multivariate imputation"][usize::from(joint || chained)];
    session.write_output_line(&format!("\n{title}: {method}, m={first} through m={total}"));
    let head = "          Variable |      Total     Complete   Incomplete      Imputed";
    session.write_output_line(head);
    let mut sizes = Vec::new();
    for name in &names {
        let of = |target: &Target| target.name == *name;
        let at = job.targets.iter().position(of).unwrap_or(0);
        let Target { known, missing, .. } = &job.targets[at];
        let new = |set: &Vec<Vec<f64>>| missing.iter().filter(|x| set[at][**x].is_finite()).count();
        let new = filled.iter().map(new).min().unwrap_or(0);
        let size = [known.len() + missing.len(), known.len(), missing.len(), new];
        let cells = size.map(|size| format!("{size:>13}")).concat();
        session.write_output_line(&format!("{name:>18} |{}", &cells[2..]));
        sizes.push(size);
    }

    let r = session.r_returns_mut();
    let new = total - old;
    let mut scalars = vec![("N_g", 1), ("M", total), ("M_add", new)];
    scalars.extend([("M_update", job.count - new), ("k_ivars", names.len())]);
    scalars.extend((joint || chained).then_some(("burnin", job.burnin)));
    scalars.extend(joint.then_some(("burnbetween", between)));
    for (name, value) in scalars {
        r.set_scalar(name, StataScalar::from_f64(value as f64));
    }
    let stripe = |name: &str| (String::new(), name.to_string());
    for (at, name) in "N N_complete N_incomplete N_imputed".split(' ').enumerate() {
        let values = sizes.iter().map(|size| cell(size[at] as f64)).collect();
        let columns = names.iter().map(|name| stripe(name)).collect();
        let row = vec![stripe("r1")];
        r.set_matrix(name, StataMatrix::new(1, names.len(), row, columns, values));
    }
    r.set_macro("title", title);
    r.set_macro("method", method);
    r.set_macro("ivars", names.join(" "));
    if joint {
        let sorted: Vec<&str> = job.targets.iter().map(|target| &*target.name).collect();
        r.set_macro("ivarsorder", sorted.join(" "));
    }
    Ok(())
}

/// `set` with the variable `USE`, which is 1 where the condition holds.
fn marked(
    session: &mut StataSession,
    run: &Repeat<'_>,
    set: &StataDataset,
    condition: &str,
) -> Outcome<StataDataset> {
    let command = format!("generate byte {USE} = ({condition}) != 0");
    let mut work = set.clone();
    std::mem::swap(session.dataset_mut(), &mut work);
    let done = run(session, &command);
    std::mem::swap(session.dataset_mut(), &mut work);
    done.map(|()| work)
}

/// Whether an expression reads the results of a command.
fn of_results(expr: &Expr) -> bool {
    match expr {
        // `e(b)[1, 2]`, but not `M[1, 2]`.
        Expr::Call { name, args } if name == "__stata_matrix_element" => {
            let own = |arg: &Expr| matches!(arg, Expr::Coef(name) if !name.contains('('));
            !args.first().is_some_and(own) || args[1..].iter().any(of_results)
        }
        // `"text":label`
        Expr::Call { name, .. } if name == "__stata_label_code" => false,
        Expr::Call { name, args } => {
            ["e", "r", "return"].contains(&&**name) || args.iter().any(of_results)
        }
        Expr::Subscript { index: expr, .. } | Expr::Unary { expr, .. } => of_results(expr),
        Expr::Binary { left, right, .. } => of_results(left) || of_results(right),
        // `_b[x]`, `_se[x]`
        Expr::Coef(_) => true,
        Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) | Expr::TsVar { .. } => false,
    }
}

/// The numbers of a variable, NaN for a missing value.
fn column_of(data: &StataDataset, name: &str) -> Vec<f64> {
    let value = |var: &StataVariable, row| match var.data().get_num(row) {
        Some(StataNum::Finite(x)) => x,
        _ => f64::NAN,
    };
    let rows = 0..data.n_obs();
    data.variable(name)
        .map_or(Vec::new(), |var| rows.map(|row| value(var, row)).collect())
}

/// The smallest integer type that holds the known `values`, or `kind`.
fn kind_of(values: &[f64], kind: StataStorageType) -> StataStorageType {
    let known = || values.iter().filter(|value| value.is_finite());
    let within = |least: f64, most: f64| known().all(|x| *x >= least && *x <= most);
    match known().all(|x| x.fract() == 0.0) {
        true if within(-127.0, 100.0) => Byte,
        true if within(-32_767.0, 32_740.0) => Int,
        true if within(-2_147_483_647.0, 2_147_483_620.0) => Long,
        _ => kind,
    }
}

/// `x b` in all observations for each equation of `b`, NaN with a missing value. An ordered model
/// without covariates has only cut points, and no equation.
fn scores(session: &mut StataSession, run: &Repeat<'_>, b: &StataMatrix) -> Outcome<Vec<Vec<f64>>> {
    let mut equations: Vec<&str> = b.col_stripes.iter().map(|(name, _)| &**name).collect();
    equations.retain(|name| *name != "/");
    equations.dedup();
    let mut found = Vec::new();
    for number in 1..=equations.len() {
        session.set_matrix(SCORE, b.clone());
        let command = format!("matrix score double {SCORE} = {SCORE}, equation(#{number})");
        let result = run(session, &command);
        session.remove_matrix(SCORE);
        result?;
        found.push(column_of(session.dataset(), SCORE));
        session.dataset_mut().remove_variable(SCORE)?;
    }
    Ok(found)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The columns `x b`, for `b` with one row per column of `x`.
fn mix(x: &[Vec<f64>], b: &[f64]) -> Vec<Vec<f64>> {
    let q = b.len() / x.len();
    let mut out = vec![vec![0.0; x[0].len()]; q];
    for (x, b) in x.iter().zip(b.chunks(q)) {
        for (out, b) in out.iter_mut().zip(b) {
            (out.iter_mut().zip(x)).for_each(|(out, x)| *out += b * x);
        }
    }
    out
}

/// The regressions of `mvn`. Orthonormal covariates change no draw, if they are made from the last
/// one, the constant, to the first.
struct Normal {
    x: Vec<Vec<f64>>,
    /// The orthonormal covariates, which are `x` times `turn`.
    z: Vec<Vec<f64>>,
    turn: Vec<f64>,
    y: Vec<Vec<f64>>,
    /// The rows by which variables are missing.
    patterns: BTreeMap<Vec<bool>, Vec<usize>>,
    fits: Vec<Vec<f64>>,
    /// The drawn coefficients of `z`.
    b: Vec<f64>,
    sigma: Vec<f64>,
}

/// The Cholesky factor of a covariance matrix. None if a variable is close to a sum of the others,
/// or if a sum of them has a variance below 1e-10.
fn spread(sigma: &[f64], q: usize) -> Option<Vec<f64>> {
    let inverse = invert_sym(sigma, q)?;
    distinct(&inverse, q)?;
    let (values, _) = sym_eigen(&inverse, q);
    cholesky(sigma, q).filter(|_| values.iter().all(|value| *value <= 1e10))
}

/// The Cholesky factor. None if a variable is close to a sum of those before it.
fn distinct(cross: &[f64], q: usize) -> Option<Vec<f64>> {
    let own = |root: &Vec<f64>, i: usize| root[i].powi(2) > 1e-9 * cross[i];
    cholesky(cross, q).filter(|root| (0..q).all(|i| own(root, i * (q + 1))))
}

impl Normal {
    /// `rows` of the columns `x` and `y`. None if the covariates are collinear there. The others of
    /// `all`, without covariates, take draws too, which are lost.
    fn new(x: &[Vec<f64>], y: &[Vec<f64>], rows: &[usize], all: &[usize]) -> Option<Self> {
        let (n, p) = (rows.len(), x.len());
        let mut patterns: BTreeMap<Vec<bool>, Vec<usize>> = BTreeMap::new();
        for row in all {
            let flags = y.iter().map(|y| y[*row].is_nan()).collect();
            let place = rows.binary_search(row).unwrap_or(n);
            patterns.entry(flags).or_default().push(place);
        }
        let of = |x: &Vec<f64>| rows.iter().map(|row| x[*row]).collect::<Vec<_>>();
        let (x, y): (Vec<_>, Vec<_>) = (x.iter().map(of).collect(), y.iter().map(of).collect());
        let mut z = x.clone();
        for (j, z) in z.iter_mut().enumerate() {
            // Below the columns stands the identity, which becomes `turn`.
            z.extend((0..p).map(|i| f64::from(u8::from(i == j))));
        }
        for j in (0..p).rev() {
            let (left, right) = z.split_at_mut(j + 1);
            let own = &mut left[j];
            let least = 1e-9 * dot(&own[..n], &own[..n]).sqrt();
            // Twice, because rounding leaves a rest.
            for other in right.iter().chain(right.iter()) {
                let along = dot(&own[..n], &other[..n]);
                (own.iter_mut().zip(other)).for_each(|(own, other)| *own -= along * other);
            }
            let length = dot(&own[..n], &own[..n]).sqrt();
            if length <= least || n <= p {
                return None;
            }
            own.iter_mut().for_each(|own| *own /= length);
        }
        let turn: Vec<f64> = z.iter_mut().flat_map(|z| z.split_off(n)).collect();
        let turn = transpose(&turn, p, p);
        Some(Self {
            x,
            z,
            turn,
            y,
            patterns,
            fits: Vec::new(),
            b: Vec::new(),
            sigma: Vec::new(),
        })
    }

    /// The model with the covariates and the `rows` of another imputation. As in Stata, the inverse of
    /// `x'x`, which `turn` has, stays that of the original data.
    fn next(self, x: &[Vec<f64>], y: &[Vec<f64>], rows: &[usize], all: &[usize]) -> Option<Self> {
        let mut new = Self::new(x, y, rows, all)?;
        (new.z, new.turn, new.sigma) = (mix(&new.x, &self.turn), self.turn, self.sigma);
        new.fits = mix(&new.z, &self.b);
        Some(new)
    }

    /// The imputation step with random numbers. Without them the expectation step, which gives the sum
    /// of the variances that it leaves out.
    fn fill(&mut self, random: Option<&StataSession>) -> Option<Vec<f64>> {
        let q = self.y.len();
        let mut left_out = vec![0.0; q * q];
        for (flags, rows) in &self.patterns {
            let of = |missing| (0..q).filter(|j| flags[*j] == missing).collect::<Vec<_>>();
            let (gone, seen) = (of(true), of(false));
            if gone.is_empty() {
                continue;
            }
            let part = |a: &[usize], b: &[usize]| -> Vec<f64> {
                let cells = a.iter().flat_map(|i| b.iter().map(move |j| i * q + j));
                cells.map(|at| self.sigma[at]).collect()
            };
            let (g, s) = (gone.len(), seen.len());
            let inverse = invert_sym(&part(&seen, &seen), s)?;
            let slope = matmul(&part(&gone, &seen), &inverse, g, s, s);
            let known = matmul(&slope, &part(&seen, &gone), g, s, g);
            let mut rest = part(&gone, &gone);
            (rest.iter_mut().zip(known)).for_each(|(rest, known)| *rest -= known);
            let root = cholesky(&rest, g)?;
            for row in rows {
                let normal = |_: &usize| random.map_or(0.0, |session| session.rng_normal());
                let normals: Vec<f64> = gone.iter().map(normal).collect();
                if *row == self.y[0].len() {
                    continue;
                }
                let gap = |j: &usize| self.y[*j][*row] - self.fits[*j][*row];
                let gaps: Vec<f64> = seen.iter().map(gap).collect();
                for (i, j) in gone.iter().enumerate() {
                    let known = dot(&slope[i * s..(i + 1) * s], &gaps);
                    let new = dot(&root[i * g..(i + 1) * g], &normals);
                    self.y[*j][*row] = self.fits[*j][*row] + known + new;
                }
            }
            for (at, rest) in rest.iter().enumerate() {
                left_out[gone[at / g] * q + gone[at % g]] += rows.len() as f64 * rest;
            }
        }
        Some(left_out)
    }

    /// The regressions of the variables: the coefficients of `z`, and the cross products of the
    /// residuals.
    fn fit(&mut self) -> (Vec<f64>, Vec<f64>) {
        let b = self.z.iter().flat_map(|z| self.y.iter().map(|y| dot(z, y)));
        let b: Vec<f64> = b.collect();
        self.fits = mix(&self.z, &b);
        let mut gaps = self.y.clone();
        for (gaps, fits) in gaps.iter_mut().zip(&self.fits) {
            (gaps.iter_mut().zip(fits)).for_each(|(gap, fit)| *gap -= fit);
        }
        let cross = gaps.iter().flat_map(|a| gaps.iter().map(|b| dot(a, b)));
        (b, cross.collect())
    }

    /// The parameter step: a draw of the variance and of the coefficients, given all values.
    fn draw(&mut self, session: &StataSession) -> Option<()> {
        let (p, q) = (self.z.len(), self.y.len());
        let (b, rest) = self.fit();
        let root = cholesky(&invert_sym(&rest, q)?, q)?;
        let mut squares = vec![0.0; q * q];
        for _ in 0..self.y[0].len() - p - q - 1 {
            let normals: Vec<f64> = (0..q).map(|_| session.rng_normal()).collect();
            for (at, square) in squares.iter_mut().enumerate() {
                *square += normals[at / q] * normals[at % q];
            }
        }
        let half = matmul(&root, &squares, q, q, q);
        self.sigma = invert_sym(&matmul(&half, &transpose(&root, q, q), q, q, q), q)?;
        // Stata stops at a drawn variance above 1e19.
        if (0..q).any(|i| self.sigma[i * (q + 1)] > 1e19) {
            return None;
        }
        // One equation after the other.
        let normals: Vec<f64> = (0..p * q).map(|_| session.rng_normal()).collect();
        let root = transpose(&spread(&self.sigma, q)?, q, q);
        let moved = matmul(&transpose(&normals, q, p), &root, p, q, q);
        let b: Vec<f64> = b.iter().zip(moved).map(|(b, moved)| b + moved).collect();
        self.fits = mix(&self.z, &b);
        self.b = b;
        Some(())
    }

    /// The model for `rows` with the maximum of the likelihood, which the EM algorithm finds from
    /// separate regressions as closely as in Stata.
    fn start(x: &[Vec<f64>], y: &[Vec<f64>], rows: &[usize], all: &[usize]) -> Option<Self> {
        let (p, q) = (x.len(), y.len());
        let (mut b, mut sigma) = (vec![0.0; p * q], vec![0.0; q * q]);
        let known = |y: &[Vec<f64>]| -> Vec<usize> {
            let any = |row: &usize| y.iter().any(|y| y[*row].is_finite());
            rows.iter().copied().filter(any).collect()
        };
        for j in 0..q {
            let own = &y[j..=j];
            let mut one = Self::new(x, own, &known(own), &[])?;
            let (raw, rest) = one.fit();
            for (i, plain) in matmul(&one.turn, &raw, p, p, 1).into_iter().enumerate() {
                b[i * q + j] = plain;
            }
            sigma[j * (q + 1)] = rest[0] / (one.y[0].len() - p) as f64;
        }
        let mut model = Self::new(x, y, &known(y), &known(y))?;
        (model.fits, model.sigma) = (mix(&model.x, &b), sigma);
        for _ in 0..=100 {
            let left_out = model.fill(None)?;
            let (raw, mut sigma) = model.fit();
            let new = matmul(&model.turn, &raw, p, p, q);
            for (sigma, more) in sigma.iter_mut().zip(left_out) {
                *sigma = (*sigma + more) / model.y[0].len() as f64;
            }
            let mut pairs = new.iter().zip(&b).chain(sigma.iter().zip(&model.sigma));
            // Like Stata, without a look at what is close to 0.
            let near = |new: &f64, old: &f64| (new - old).abs() <= 1e-5 * old.abs();
            let done = pairs.all(|(new, old)| old.abs() <= 1e-4 || near(new, old));
            (b, model.sigma) = (new, sigma);
            if done {
                break;
            }
        }
        spread(&model.sigma, q)?;
        let mut all = Self::new(x, y, rows, all)?;
        (all.fits, all.sigma) = (mix(&all.x, &b), model.sigma);
        Some(all)
    }
}

impl Job {
    /// The imputations from the data of the session, which have the variable `USE`.
    fn fill(&self, session: &mut StataSession, run: &Repeat<'_>, joint: bool) -> Outcome<Filled> {
        if joint && self.count > 0 {
            return self.augmentation(session, run);
        }
        let work = SharedData::new(session.dataset().clone());
        let fill = |session: &mut StataSession, number: usize| {
            session.set_dataset(work.copy());
            if self.chained {
                self.complete(session, number)?;
            }
            // Each variable on those before it, and then in each cycle on all others.
            for cycle in 0..=self.burnin {
                for at in 0..self.targets.len() {
                    session.check_cancelled()?;
                    self.draw(session, run, at, cycle > 0, number)?;
                }
            }
            let of = |target: &Target| column_of(session.dataset(), &target.name);
            let columns = self
                .targets
                .iter()
                .map(|target| bits(of(target).into_iter()));
            Ok(columns.collect::<Vec<_>>())
        };
        let mut filled = Vec::with_capacity(self.count);
        repeat_all(session, self.count, false, fill, &mut filled)?;
        let set = |columns: Vec<_>| columns.into_iter().map(from_bits).collect();
        Ok(filled.into_iter().map(set).collect())
    }

    /// Give the covariates the values that they have in an old imputation.
    fn complete(&self, session: &mut StataSession, number: usize) -> Outcome {
        for (name, own) in self.own.get(number).into_iter().flatten() {
            (session.dataset_mut()).replace_variable_data(name, own.clone())?;
        }
        Ok(())
    }

    /// The imputations of `mvn` by data augmentation.
    fn augmentation(&self, session: &mut StataSession, run: &Repeat<'_>) -> Outcome<Filled> {
        let singular = || fail(498, "the variables or the covariates are collinear");
        run(session, &format!("generate byte {SCORE} = 1"))?;
        let used = column_of(session.dataset(), USE);
        let of = |target: &Target| column_of(session.dataset(), &target.name);
        let old: Vec<Vec<f64>> = self.targets.iter().map(of).collect();
        let (work, mut filled, mut kept) = (session.dataset().clone(), Vec::new(), Vec::new());
        let mut before: Option<Normal> = None;
        for number in 0..self.count {
            session.set_dataset(work.clone());
            self.complete(session, number)?;
            // The covariates with a dummy for each level of a factor, and the constant.
            let command = format!("fvrevar {} {SCORE} if {USE} == 1", self.covariates);
            run(session, &command)?;
            let list = session.r_returns().get_macro("varlist").unwrap_or(SCORE);
            let values = |name| column_of(session.dataset(), name);
            let mut x: Vec<Vec<f64>> = list.split(' ').map(values).collect();
            let (mut rows, mut all) = (Vec::new(), Vec::new());
            for row in (0..used.len()).filter(|row| used[*row] == 1.0) {
                let gone = |target: &Target| target.missing.binary_search(&row).is_ok();
                let covered = x.iter().all(|x| x[row].is_finite());
                if !covered && !self.force && self.targets.iter().any(gone) {
                    return Err(fail(498, "missing imputed values produced"));
                }
                rows.extend(covered.then_some(row));
                all.push(row);
            }
            if number == 0 {
                // Of collinear ones those stay that `invsym()` keeps, even without the constant.
                let sum = |a: &[f64], b: &[f64]| rows.iter().map(|row| a[*row] * b[*row]).sum();
                let squares = x.iter().flat_map(|a| x.iter().map(|b| sum(a, b)));
                let (inverse, _) = sym_invsym_pivoted(&squares.collect::<Vec<f64>>(), x.len());
                kept = inverse.into_iter().step_by(x.len() + 1).collect();
                // The factors must have as many levels in the fit, and later in each imputation.
                let mut fit = vec![0; used.len()];
                rows.iter().for_each(|row| fit[*row] = 1);
                (session.dataset_mut()).replace_variable_data(USE, column(Byte, &fit))?;
                run(session, &command)?;
                let list = session.r_returns().get_macro("varlist").unwrap_or(SCORE);
                kept.truncate(list.split(' ').count());
            }
            if x.len() != kept.len() {
                return Err(fail(3200, "the levels of a factor vary"));
            }
            let mut own = kept.iter();
            x.retain(|_| own.next().is_some_and(|own| *own > 0.0));
            let seen = |row: &&usize| old.iter().any(|old| old[**row].is_finite());
            if x.is_empty() || rows.iter().filter(seen).count() < x.len() + 2 * old.len() + 1 {
                return Err(fail(498, "too few observations"));
            }
            let model = match before {
                Some(model) => model.next(&x, &old, &rows, &all),
                None => Normal::start(&x, &old, &rows, &all),
            };
            let mut model = model.ok_or_else(singular)?;
            for _ in 0..[self.burnin, self.between][number.min(1)] {
                session.check_cancelled()?;
                model.fill(Some(session)).ok_or_else(singular)?;
                model.draw(session).ok_or_else(singular)?;
            }
            let mut columns = old.clone();
            for (column, y) in columns.iter_mut().zip(&model.y) {
                (rows.iter().zip(y)).for_each(|(row, y)| column[*row] = *y);
            }
            filled.push(columns);
            before = Some(model);
        }
        Ok(filled)
    }

    /// Fit the target `at` where it is known, on the targets before it or on `all` others. Then draw
    /// the coefficients and the values that are missing in the imputation `number`.
    fn draw(
        &self,
        session: &mut StataSession,
        run: &Repeat<'_>,
        at: usize,
        all: bool,
        number: usize,
    ) -> Outcome {
        let target = &self.targets[at];
        if target.missing.is_empty() {
            return Ok(());
        }
        let is_linear = |model| ["regress", "pmm"].contains(&model);
        let linear = is_linear(target.model);
        let command = if linear { "regress" } else { target.model };
        let mut command = format!("{command} {}", target.name);
        let mut others: Vec<_> = self.targets.iter().enumerate().collect();
        others.retain(|(other, _)| *other < at || all && *other != at);
        if self.nested {
            others.reverse();
        }
        for (_, target) in others {
            command += if is_linear(target.model) { " " } else { " i." };
            command += &target.name;
        }
        command += &format!(" {} if {USE} == 1", self.covariates);
        let mut values = column_of(session.dataset(), &target.name);
        if target.model == "logit" && target.known.iter().any(|row| values[*row] < 0.0) {
            return Err(fail(2000, "outcome does not vary"));
        }
        let mut levels = vec![0.0, 1.0];
        let mut inside = vec![0; values.len()];
        target.known.iter().for_each(|row| inside[*row] = 1);
        let inside = column(Byte, &inside);
        session.dataset_mut().replace_variable_data(USE, inside)?;
        run(session, &command)?;

        let e = session.e_returns();
        let (b, v) = (e.get_matrix("b").cloned(), e.get_matrix("V").map(floats));
        let none = || fail(498, "the model has no estimates");
        let (b, v) = b.zip(v).ok_or_else(none)?;
        let of = |name| scalar(e, name).unwrap_or(0.0);
        let [size, df, rss, mss] = ["N", "df_r", "rss", "mss"].map(of);
        let determined = of("N_cdf") + of("N_cds");
        let (mut sigma, mut rmse) = (1.0, 1.0);
        if linear {
            if df < 1.0 || rss <= 1e-14 * (rss + mss) {
                return Err(fail(498, "too few observations, or a perfect fit"));
            }
            rmse = (rss / df).sqrt();
            sigma = rmse * (df / (2.0 * gamma(session, df / 2.0)?)).sqrt();
        }
        let k = b.cols;
        let cut = |(equation, name): &(String, String)| equation == "/" || name.starts_with("/cut");
        let cuts: Vec<usize> = (0..k).filter(|j| cut(&b.col_stripes[*j])).collect();
        // The probabilities of the categories up to each one.
        let up_to = |scores: &[Vec<f64>], b: &[f64], row: usize| -> Vec<f64> {
            let logistic = |x: f64| 1.0 / (1.0 + (-x).exp());
            let x = scores.first().map_or(0.0, |score| score[row]);
            match target.model {
                "logit" => vec![1.0 - logistic(x)],
                "ologit" => cuts.iter().map(|j| logistic(b[*j] - x)).collect(),
                _ => {
                    let powers = || scores.iter().map(|score| score[row].exp());
                    let sum: f64 = powers().sum();
                    let upto = |at| powers().take(at).sum::<f64>() / sum;
                    (1..scores.len()).map(upto).collect()
                }
            }
        };
        if !linear {
            // The variables predict perfectly if the model leaves out observations or determines all,
            // or if a category is almost certain or almost impossible.
            let (scores, plain) = (scores(session, run, &b)?, floats(&b));
            let known = |row: &&usize| scores.iter().all(|score| score[**row].is_finite());
            let known: Vec<&usize> = target.known.iter().filter(known).collect();
            let sure = |row: &&usize| {
                let ends = [vec![0.0], up_to(&scores, &plain, **row), vec![1.0]].concat();
                ends.windows(2).any(|pair| match target.model {
                    "ologit" => pair[1] - pair[0] > 1.0 - 1e-6,
                    "mlogit" => pair[1] - pair[0] < 1e-7,
                    _ => false,
                })
            };
            if target.model != "logit" {
                levels = known.iter().map(|row| values[**row]).collect();
                levels.sort_by(f64::total_cmp);
                levels.dedup();
            }
            if known.len() as f64 != size || determined == size || known.iter().any(sure) {
                return Err(match self.augment {
                    true => absent("mi impute, augment with perfect predictors"),
                    false => fail(498, format!("{}: perfect predictors", target.name)),
                });
            }
        }
        let live: Vec<usize> = (0..k).filter(|j| v[j * (k + 1)] > 0.0).collect();
        let cells = (live.iter()).flat_map(|i| live.iter().map(move |j| i * k + j));
        let root = cholesky(&cells.map(|at| v[at]).collect::<Vec<_>>(), live.len());
        let root = root.ok_or_else(|| fail(498, "the variance of the estimates is singular"))?;
        let normals: Vec<f64> = live.iter().map(|_| session.rng_normal()).collect();
        let mut drawn = floats(&b);
        // In this order of operations, on which ties between the donors of `pmm` depend.
        let root: Vec<f64> = root.iter().map(|x| sigma * (x / rmse)).collect();
        for (j, row) in live.iter().zip(root.chunks(live.len().max(1))) {
            drawn[*j] += dot(row, &normals);
        }
        let mut new = b.clone();
        new.values = drawn.iter().map(|x| cell(*x)).collect();
        // The fit is that of the original data, the predictions are for this imputation.
        if !self.chained {
            self.complete(session, number)?;
        }
        let scores = scores(session, run, &new)?;
        let xb = |row| scores.iter().map(|score| score[row]).sum();
        let xb: Vec<f64> = (0..values.len()).map(xb).collect();
        if target.missing.iter().any(|row| xb[*row].is_nan()) && !self.force {
            return Err(fail(498, "missing imputed values produced"));
        }
        let donors = (target.known.iter()).map(|row| (xb[*row], *row, values[*row]));
        let mut donors: Vec<_> = donors.filter(|donor| !donor.0.is_nan()).collect();
        donors.sort_by(|a, b| a.0.total_cmp(&b.0));
        if target.donors > donors.len() {
            return Err(fail(198, "knn() is larger than the number of donors"));
        }
        for &row in &target.missing {
            let x = xb[row];
            values[row] = match target.model {
                // With `force` they stay missing. Only `pmm` and `ologit` do not draw for them.
                "pmm" | "ologit" if x.is_nan() => x,
                "regress" => x + sigma * session.rng_normal(),
                "pmm" => donor(session, &donors, x, target.donors),
                model => {
                    // One is the first category of `logit`.
                    let u = session.rng_uniform();
                    let u = if model == "logit" { 1.0 - u } else { u };
                    let shares = up_to(&scores, &drawn, row);
                    let below = shares.iter().filter(|share| u > **share).count();
                    if x.is_nan() { x } else { levels[below] }
                }
            };
        }
        let values = f64_to_column(target.kinds[self.first + number], &values);
        (session.dataset_mut()).replace_variable_data(&target.name, values)
    }
}

/// The value of one of the `count` donors with the nearest predictions. `donors` have a prediction,
/// their place in the data and the value, and are sorted. The smallest uniform decides, first among
/// those that are tied at the largest distance, and then among all.
fn donor(session: &StataSession, donors: &[(f64, usize, f64)], x: f64, count: usize) -> f64 {
    let far = |at: usize| donors.get(at).map_or(f64::INFINITY, |d| (d.0 - x).abs());
    let count = count.min(donors.len());
    let mut low = donors.partition_point(|donor| donor.0 < x);
    let (mut high, mut edge) = (low, 0.0);
    loop {
        let (left, right) = (far(low.wrapping_sub(1)), far(high));
        if high - low >= count && left.min(right) > edge {
            break;
        }
        edge = left.min(right);
        match left <= right {
            true => low -= 1,
            false => high += 1,
        }
    }
    let gap = |d: &(f64, usize, f64)| ((d.0 - x).abs(), d.1, d.2);
    let mut near: Vec<_> = donors[low..high].iter().map(gap).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let shuffled = |of: &[(f64, usize, f64)]| {
        let mut drawn: Vec<_> = of.iter().map(|d| (session.rng_uniform(), *d)).collect();
        drawn.sort_by(|a, b| a.0.total_cmp(&b.0));
        drawn.into_iter().map(|(_, d)| d).collect::<Vec<_>>()
    };
    if near.len() > count {
        let tied = near.split_off(near.partition_point(|d| d.0 < edge));
        near.extend(shuffled(&tied));
        near.truncate(count);
        if count == 1 {
            return near[0].2;
        }
    }
    shuffled(&near)[0].2
}

/// A gamma draw as `rgamma(shape, 1)`.
fn gamma(session: &StataSession, shape: f64) -> Outcome<f64> {
    let drawn = session.rng_variate("rgamma", &[shape, 1.0]);
    drawn.map_or_else(|| checked_draw(f64::NAN), Ok)
}
