//! The sums of `rustata_mata::pairwise` on several threads.

use rustata_mata::pairwise::{self, Both, LANES, Pairwise, place_of_pair};

use crate::parallel::for_each_task;

/// The sums of all pairs of `columns` over the rows where both have a number, in the order of
/// [`place_of_pair`]. NaN stands for a missing value.
pub(crate) fn sums_of_pairs(
    threads: usize,
    columns: &[Vec<f64>],
    weights: Option<&[f64]>,
) -> Vec<Both> {
    let pairs = Pairwise::new(columns, weights);
    let parts = pairs.parts();
    let mut found = vec![Vec::new(); parts.len()];
    for_each_task(
        threads,
        parts.iter().zip(&mut found).collect(),
        |(part, found)| *found = pairs.sums(part),
    );
    let mut sums = vec![Both::default(); columns.len() * (columns.len() + 1) / 2];
    for (a, b, both) in found.into_iter().flatten() {
        sums[place_of_pair(a, b)] = both;
    }
    sums
}

/// The sums of each column in `xs` with the one at its place in `ys`.
pub(crate) fn sums_side_by_side(threads: usize, xs: &[&[f64]], ys: &[&[f64]]) -> Vec<Both> {
    let mut sums = vec![Both::default(); xs.len()];
    let panels = xs.chunks(LANES).zip(ys.chunks(LANES));
    let tasks = panels.zip(sums.chunks_mut(LANES)).collect();
    for_each_task(threads, tasks, |((xs, ys), sums)| {
        let found = pairwise::sums_side_by_side(xs, ys);
        sums.copy_from_slice(&found[..xs.len()]);
    });
    sums
}
