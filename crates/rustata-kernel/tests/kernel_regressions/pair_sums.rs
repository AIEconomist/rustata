//! `matrix accum`, `mean`, `total`, `alpha` and the statistics of `predict` with a quadratic form
//! take many sums of products at a time. Each sum must keep the bits of a plain loop over the rows
//! in their order, for every number of rows and columns.

use rustata_kernel::dataset::StataNum;
use rustata_kernel::session::{MatrixCell, StataMatrix, StataScalar, StataSession};

const ROWS: usize = 300;
const COLUMNS: usize = 11;

/// `x3` is zero and `x4` negative, so that the sum of their products is a zero.
const DATA: &str = "set seed 5
set obs 300
forvalues j = 1/11 {
    gen double x`j' = rnormal() + `j'
}
replace x3 = 0
replace x4 = -runiform()
replace x5 = runiform() < 0.3
replace x6 = x6 * 1e9
gen double w = 0.2 + runiform()
gen byte g = 1 + mod(_n, 3)
gen long id = ceil(_n / 4)
gen double y = x1 + x2 + g + rnormal()
";

fn session() -> StataSession {
    let mut session = StataSession::new(std::env::temp_dir());
    run(&mut session, DATA);
    session
}

fn run(session: &mut StataSession, script: &str) {
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{script}: {err}"));
}

fn column(session: &StataSession, name: &str) -> Vec<f64> {
    let variable = session.dataset().variable(name).unwrap();
    (0..ROWS)
        .map(|row| match variable.data().get_num(row) {
            Some(StataNum::Finite(v)) => v,
            other => panic!("{name}[{row}] is {other:?}"),
        })
        .collect()
}

fn columns(session: &StataSession) -> Vec<Vec<f64>> {
    (1..=COLUMNS)
        .map(|j| column(session, &format!("x{j}")))
        .collect()
}

fn cells(matrix: Option<&StataMatrix>) -> Vec<f64> {
    let cells = &matrix.expect("matrix").values;
    cells
        .iter()
        .map(|cell| match cell {
            MatrixCell::Finite(v) => *v,
            MatrixCell::Missing(_) => panic!("missing"),
        })
        .collect()
}

fn assert_bits(name: &str, found: &[f64], expected: &[f64]) {
    assert_eq!(found.len(), expected.len(), "{name}");
    for (i, (found, expected)) in found.iter().zip(expected).enumerate() {
        assert_eq!(
            found.to_bits(),
            expected.to_bits(),
            "{name}, cell {i}: {found:e} instead of {expected:e}"
        );
    }
}

#[test]
fn matrix_accum_adds_row_after_row() {
    let mut session = session();
    let (x, w) = (columns(&session), column(&session, "w"));
    for k in 1..=COLUMNS {
        for n in [1, 2, 127, 128, 129, ROWS] {
            for deviations in [false, true] {
                let option = if deviations { ", deviations" } else { "" };
                let command = format!("matrix accum A = x1-x{k} [iw = w] in 1/{n}{option}");
                run(&mut session, &command);
                let mut used: Vec<Vec<f64>> = x[..k].iter().map(|x| x[..n].to_vec()).collect();
                used.push(vec![1.0; n]);
                let raw: Vec<f64> = (used.iter())
                    .map(|x| x.iter().zip(&w).map(|(x, w)| x * w).sum())
                    .collect();
                if deviations {
                    for (x, sum) in used[..k].iter_mut().zip(&raw) {
                        let mean = sum / raw[k];
                        x.iter_mut().for_each(|x| *x -= mean);
                    }
                }
                let mut expected = Vec::new();
                for a in 0..=k {
                    for b in 0..=k {
                        let rows = used[a].iter().zip(&used[b]).zip(&w);
                        expected.push(match (a == k, b == k) {
                            (true, _) => raw[b],
                            (_, true) => raw[a],
                            _ => rows.map(|((x, y), w)| x * y * w).sum(),
                        });
                    }
                }
                // The command stores every zero as `0.0`.
                expected.iter_mut().for_each(|sum| *sum += 0.0);
                assert_bits(&command, &cells(session.matrix("A")), &expected);
            }
        }
    }
}

#[test]
fn mean_adds_the_rows_of_each_group_in_their_order() {
    let mut session = session();
    let (x, w, g) = (
        columns(&session),
        column(&session, "w"),
        column(&session, "g"),
    );
    for k in 1..=COLUMNS {
        for (over, groups) in [("", 1), (" over(g)", 3)] {
            for robust in [false, true] {
                let kind = if robust { "pw" } else { "aw" };
                let command = format!("mean x1-x{k} [{kind} = w],{over}");
                run(&mut session, &command);
                let p = k * groups;
                let (mut variances, mut deviations) = (vec![0.0; p * p], vec![0.0; p]);
                for group in 0..groups {
                    let of_group = |&i: &usize| groups == 1 || g[i] == (group + 1) as f64;
                    let rows: Vec<usize> = (0..ROWS).filter(of_group).collect();
                    let n = rows.len() as f64;
                    let sum_w: f64 = rows.iter().map(|&i| w[i]).sum();
                    let mean = |a: usize| {
                        let products = rows.iter().map(|&i| w[i] * x[a][i]);
                        products.sum::<f64>() / sum_w
                    };
                    for a in 0..k {
                        for b in 0..=a {
                            let (mean_a, mean_b) = (mean(a), mean(b));
                            let mut sum = if robust { 0.0 } else { -0.0 };
                            for &i in &rows {
                                let (da, db) = (x[a][i] - mean_a, x[b][i] - mean_b);
                                sum += if robust {
                                    (w[i] * da / sum_w) * (w[i] * db / sum_w)
                                } else {
                                    (w[i] * (n / sum_w)) * da * db
                                };
                            }
                            let (row, col) = (a * groups + group, b * groups + group);
                            let v = if robust {
                                sum * (ROWS as f64 / (ROWS - 1) as f64)
                            } else {
                                sum / (n * (n - 1.0))
                            };
                            variances[row * p + col] = v;
                            variances[col * p + row] = v;
                            if row == col {
                                deviations[row] = (sum / (n - 1.0)).sqrt();
                            }
                        }
                    }
                }
                let e = session.e_returns();
                assert_bits(&command, &cells(e.get_matrix("V")), &variances);
                if !robust {
                    assert_bits(&command, &cells(e.get_matrix("sd")), &deviations);
                }
            }
        }
    }
}

#[test]
fn alpha_takes_the_rows_that_two_items_share() {
    let mut session = session();
    // The last two items have missing values in different rows.
    run(
        &mut session,
        "replace x10 = . if mod(_n, 7) == 0
replace x11 = . if mod(_n, 11) == 0",
    );
    let x: Vec<Vec<Option<f64>>> = (1..=COLUMNS)
        .map(|j| {
            let variable = session.dataset().variable(&format!("x{j}")).unwrap();
            let cells = (0..ROWS).map(|row| match variable.data().get_num(row) {
                Some(StataNum::Finite(v)) => Some(v),
                _ => None,
            });
            cells.collect()
        })
        .collect();
    for k in 2..=COLUMNS {
        let command = format!("alpha x1-x{k}, asis");
        run(&mut session, &command);
        let (mut total, mut count) = (0.0, 0.0);
        for a in 0..k {
            for b in a + 1..k {
                let pairs: Vec<(f64, f64)> = (x[a].iter().zip(&x[b]))
                    .filter_map(|(a, b)| Some(((*a)?, (*b)?)))
                    .collect();
                let n = pairs.len() as f64;
                let mean_a = pairs.iter().map(|p| p.0).sum::<f64>() / n;
                let mean_b = pairs.iter().map(|p| p.1).sum::<f64>() / n;
                let products = pairs.iter().map(|p| (p.0 - mean_a) * (p.1 - mean_b));
                total += n * (products.sum::<f64>() / (n - 1.0));
                count += n;
            }
        }
        match session.r_returns().get_scalar("cov") {
            Some(StataScalar::Float(cov)) => assert_bits(&command, &[*cov], &[total / count]),
            other => panic!("{command}: r(cov) is {other:?}"),
        }
    }
}

#[test]
fn predict_adds_the_columns_of_the_covariance_matrix_in_their_order() {
    let mut session = session();
    let (x, g) = (columns(&session), column(&session, "g"));
    for (regressors, k) in [("x1", 1), ("x1 x2 x3 x4", 4), ("x1-x11", COLUMNS)] {
        run(
            &mut session,
            &format!(
                "regress y {regressors} i.g
matrix V = e(V)
scalar s2 = e(rss) / e(df_r)
capture drop p h
predict double p, stdp
predict double h, hat"
            ),
        );
        let v = cells(session.matrix("V"));
        let (p, h) = (column(&session, "p"), column(&session, "h"));
        let s2 = match session.scalar("s2") {
            Some(StataScalar::Float(s2)) => *s2,
            other => panic!("{other:?}"),
        };
        let columns = k + 4;
        assert_eq!(v.len(), columns * columns, "{regressors}");
        for row in 0..ROWS {
            let mut values: Vec<f64> = x[..k].iter().map(|x| x[row]).collect();
            values.extend([2.0, 3.0].map(|level| f64::from(u8::from(g[row] == level))));
            values.insert(k, 0.0);
            values.push(1.0);
            let mut q = 0.0;
            for (a, xa) in values.iter().enumerate().filter(|(_, x)| **x != 0.0) {
                let mut sum = 0.0;
                for (b, xb) in values.iter().enumerate().filter(|(_, x)| **x != 0.0) {
                    sum += v[a * columns + b] * xb;
                }
                q += xa * sum;
            }
            let name = format!("{regressors}, row {row}");
            assert_bits(&name, &[p[row], h[row]], &[q.sqrt(), (q / s2).max(0.0)]);
        }
    }
}
