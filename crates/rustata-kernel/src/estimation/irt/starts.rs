//! Where the fit starts.
//!
//! [IRT] irt 1pl, `startvalues(ivloadings)`: "instrumental-variable methods with the generalized
//! residuals from the fixed-effects models". The rest is from black-box runs of Stata 19.5 with
//! `noestimate`, to all digits:
//!
//! - The residual of a response `y` to an item that a share `p` got right is
//!   `(y - p) / (p (1 - p))^1.5`. That of a missing response is 0.
//! - The loading of an item comes from two-stage least squares with a constant, of its residuals on
//!   those of the first item, with the other items as instruments. Where there is no other item, it
//!   is that of least squares.
//! - An item that does not vary in a group has the loading 0 there, and where the first item does
//!   not vary, so have all others.
//! - The discrimination starts at the mean of the loadings.

use crate::estimation::ml_common::{mat_vec, sym_invsym_pivoted};

use super::model::{Layout, Model};

/// Responses by person, then by item.
pub(super) struct Responses {
    pub items: usize,
    pub cells: Vec<Option<bool>>,
    /// The group of each person.
    pub groups: Vec<usize>,
}

impl Responses {
    pub(super) fn of(&self, person: usize) -> &[Option<bool>] {
        &self.cells[person * self.items..(person + 1) * self.items]
    }

    /// The group and the responses of each person.
    pub(super) fn persons(&self) -> impl Iterator<Item = (usize, &[Option<bool>])> {
        let groups = self.groups.iter().enumerate();
        groups.map(|(person, group)| (*group, self.of(person)))
    }

    /// The share of the answers to each item that are 1.
    fn shares(&self) -> Vec<f64> {
        let mut counts = vec![(0.0, 0.0); self.items];
        for (_, answers) in self.persons() {
            for ((ones, all), answer) in counts.iter_mut().zip(answers) {
                if let Some(answer) = answer {
                    *ones += f64::from(u8::from(*answer));
                    *all += 1.0;
                }
            }
        }
        counts.into_iter().map(|(ones, all)| ones / all).collect()
    }
}

/// Sums of squares and products of the residuals in `group`, less their means.
fn products(responses: &Responses, shares: &[f64], group: usize) -> Vec<f64> {
    let k = shares.len();
    let (mut sums, mut products) = (vec![0.0; k], vec![0.0; k * k]);
    let (mut n, mut row) = (0.0, vec![0.0; k]);
    let (mut least, mut most) = (vec![f64::INFINITY; k], vec![f64::NEG_INFINITY; k]);
    let own = responses.persons().filter(|(own, _)| *own == group);
    for (_, answers) in own {
        for ((cell, p), answer) in row.iter_mut().zip(shares).zip(answers) {
            let scale = (p * (1.0 - p)).powf(-1.5);
            *cell = answer.map_or(0.0, |y| (f64::from(u8::from(y)) - p) * scale);
        }
        n += 1.0;
        for i in 0..k {
            sums[i] += row[i];
            (least[i], most[i]) = (least[i].min(row[i]), most[i].max(row[i]));
            for j in i..k {
                products[i * k + j] += row[i] * row[j];
            }
        }
    }
    for i in 0..k {
        for j in i..k {
            // Exactly 0, and not what rounding leaves, for a residual that does not vary.
            let varies = least[i] < most[i] && least[j] < most[j];
            let cell = products[i * k + j] - sums[i] * sums[j] / n;
            let cell = if varies { cell } else { 0.0 };
            (products[i * k + j], products[j * k + i]) = (cell, cell);
        }
    }
    products
}

/// The loading of each item. That of the first one is 1.
fn loadings(products: &[f64], k: usize) -> Vec<f64> {
    let loading = |item: usize| {
        let instruments: Vec<usize> = (1..k).filter(|at| *at != item).collect();
        let q = instruments.len();
        let among = instruments
            .iter()
            .flat_map(|a| instruments.iter().map(move |b| products[a * k + b]));
        let among: Vec<f64> = among.collect();
        let with = |own: usize| instruments.iter().map(move |i| products[i * k + own]);
        let on_first: Vec<f64> = with(0).collect();
        let weights = mat_vec(&sym_invsym_pivoted(&among, q).0, &on_first, q);
        let fitted = |own: usize| {
            let terms = weights.iter().zip(with(own)).map(|(w, c)| w * c);
            terms.sum::<f64>()
        };
        let ratio = if q == 0 {
            products[item * k] / products[0]
        } else {
            fitted(item) / fitted(0)
        };
        if ratio.is_finite() { ratio } else { 0.0 }
    };
    std::iter::once(1.0).chain((1..k).map(loading)).collect()
}

/// The numbers that the fit chooses, where it starts.
pub(super) fn starts(model: &Model, layout: &Layout, responses: &Responses) -> Vec<f64> {
    let shares = responses.shares();
    let groups = model.group_count();
    let all = (0..groups).flat_map(|group| {
        let products = products(responses, &shares, group);
        loadings(&products, shares.len())
    });
    let mut b = vec![all.sum::<f64>() / (shares.len() * groups) as f64];
    b.extend(shares.iter().map(|p| (p / (1.0 - p)).ln()));
    // The mean and the variance of each other group.
    b.extend([0.0, 1.0].into_iter().cycle().take(layout.free - b.len()));
    b
}
