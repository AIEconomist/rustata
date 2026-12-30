//! [`tiled_sums::OuterSums`] on the threads of the kernel.

use rustata_mata::tiled_sums::{self, Tile};

pub(crate) use rustata_mata::tiled_sums::{Change, FEW_COLUMNS, Sum, TOTAL};

use crate::parallel::for_each_task;

pub(crate) struct OuterSums(tiled_sums::OuterSums);

fn for_each_tile(threads: usize, tiles: Vec<&mut Tile>, work: &(dyn Fn(&mut Tile) + Sync)) {
    for_each_task(threads, tiles, work);
}

impl OuterSums {
    /// The upper triangles of `sums` sums of `p x p` cells, all of them zero.
    pub(crate) fn new(p: usize, sums: usize, threads: usize) -> Self {
        Self(tiled_sums::OuterSums::new(p, sums, threads, for_each_tile))
    }

    /// All `p x p` cells of [`TOTAL`].
    pub(crate) fn square(p: usize, threads: usize) -> Self {
        Self(tiled_sums::OuterSums::square(p, threads, for_each_tile))
    }

    /// `TOTAL += (f d) d'`
    pub(crate) fn add(&mut self, f: f64, d: &[f64]) {
        self.0.add(f, d);
    }

    /// Room for the row `d` of the next change that has one.
    pub(crate) fn next_row(&mut self) -> &mut [f64] {
        self.0.next_row()
    }

    pub(crate) fn change(&mut self, change: Change) {
        self.0.change(change);
    }

    /// The `p x p` cells of [`TOTAL`]. Those below the diagonal are not set, except after
    /// [`Self::square`].
    pub(crate) fn finish(self) -> Vec<f64> {
        self.0.finish()
    }
}
