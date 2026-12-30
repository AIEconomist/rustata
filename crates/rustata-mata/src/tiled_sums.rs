//! Sums of outer products `f d d'` over many rows `d`.
//!
//! A pass over the records of a survival model changes all `p (p + 1) / 2` cells of such sums at every
//! record and at every failure time. For many columns the sums do not fit into the cache any more.
//! [`OuterSums`] writes the changes down and makes hundreds of them at once, one small tile of cells
//! after the other, on several threads. Every cell still gets the same changes in the same order, so it
//! ends with the same bits.
//!
//! `(f d_a) d_b` and `(f d_b) d_a` round differently, so the cells below the diagonal are sums of their
//! own. Most callers do not need them.

use std::ops::Range;

use faer::traits::pulp::{Arch, Simd, WithSimd};

/// With fewer columns, every change is made at once.
pub const FEW_COLUMNS: usize = 16;

/// Cells per side of a tile.
const SIDE: usize = 32;
const LANE: usize = 8;

/// `SIDE` cells of one row.
type Cells = [[f64; LANE]; SIDE / LANE];

/// Bytes of rows `d` per thread that are written down before the changes are made. They stay in the
/// cache of the processor, and several threads have enough to do.
const ROOM: usize = 128 << 10;

/// One of the sums. `TOTAL` is the result.
pub type Sum = usize;
pub const TOTAL: Sum = 0;

#[derive(Clone, Copy)]
pub enum Change {
    Clear(Sum),
    /// `sum *= f`
    Scale(Sum, f64),
    Copy {
        to: Sum,
        from: Sum,
    },
    /// `to = a + f b`
    Combine {
        to: Sum,
        a: Sum,
        b: Sum,
        f: f64,
    },
    /// `sum += (f d) d'` with the next row `d`
    Add(Sum, f64),
    /// `TOTAL += (f_1 sum_1 + f_2 sum_2) + (f d) d'` with the next row `d`; a sum that is zero can be
    /// left out.
    Collect {
        sums: [Option<(Sum, f64)>; 2],
        f: f64,
    },
}

/// Does the work for each tile, on at most that many threads.
pub type ForEachTile = fn(usize, Vec<&mut Tile>, &(dyn Fn(&mut Tile) + Sync));

pub struct OuterSums {
    p: usize,
    threads: usize,
    for_each_tile: ForEachTile,
    /// Whether the cells below the diagonal are wanted, too.
    square: bool,
    /// `[sum][a][b]`, if there are few columns.
    cells: Vec<f64>,
    /// The same cells, if there are many.
    tiles: Vec<Tile>,
    changes: Vec<Change>,
    /// `[k][row]`: the columns `k SIDE ..` of the rows of `changes`.
    rows: Vec<Vec<Cells>>,
    /// The next row.
    next: Vec<f64>,
}

impl OuterSums {
    /// The upper triangles of `sums` sums of `p x p` cells, all of them zero.
    #[must_use]
    pub fn new(p: usize, sums: usize, threads: usize, for_each_tile: ForEachTile) -> Self {
        Self::with_cells(p, sums, (threads, for_each_tile), false)
    }

    /// All `p x p` cells of [`TOTAL`].
    #[must_use]
    pub fn square(p: usize, threads: usize, for_each_tile: ForEachTile) -> Self {
        Self::with_cells(p, 1, (threads, for_each_tile), true)
    }

    fn with_cells(
        p: usize,
        sums: usize,
        (threads, for_each_tile): (usize, ForEachTile),
        square: bool,
    ) -> Self {
        let few = p < FEW_COLUMNS;
        let sides = if few { 0 } else { p.div_ceil(SIDE) };
        let tiles = (0..sides).flat_map(|line| {
            let first = if square { 0 } else { line };
            (first..sides).map(move |column| (line, column))
        });
        Self {
            p,
            threads,
            for_each_tile,
            square,
            cells: vec![0.0; if few { sums * p * p } else { 0 }],
            tiles: tiles
                .map(|(line, column)| Tile::new(line, column, p, sums))
                .collect(),
            changes: Vec::new(),
            rows: vec![Vec::new(); sides],
            next: vec![0.0; p.max(sides * SIDE)],
        }
    }

    /// `TOTAL += (f d) d'`
    #[inline(never)]
    pub fn add(&mut self, f: f64, d: &[f64]) {
        if self.p < FEW_COLUMNS {
            return add_now(&mut self.cells, self.square, f, d);
        }
        self.next_row().copy_from_slice(d);
        self.change(Change::Add(TOTAL, f));
    }

    /// Room for the row `d` of the next change that has one.
    pub fn next_row(&mut self) -> &mut [f64] {
        &mut self.next[..self.p]
    }

    #[inline(never)]
    pub fn change(&mut self, change: Change) {
        if self.p < FEW_COLUMNS {
            return self.change_now(change);
        }
        self.changes.push(change);
        if change.has_row() {
            for (part, d) in self.rows.iter_mut().zip(self.next.chunks_exact(SIDE)) {
                part.push(std::array::from_fn(|q| {
                    std::array::from_fn(|c| d[q * LANE + c])
                }));
            }
        }
        let bytes = self.rows.len() * self.rows[0].len() * size_of::<Cells>();
        let bytes = bytes.max(self.changes.len() * size_of::<Change>());
        if bytes >= ROOM * self.threads.max(1) {
            self.make_changes();
        }
    }

    /// The `p x p` cells of [`TOTAL`]. Those below the diagonal are not set, except after
    /// [`Self::square`].
    #[must_use]
    pub fn finish(mut self) -> Vec<f64> {
        let p = self.p;
        if p < FEW_COLUMNS {
            self.cells.truncate(p * p);
            return self.cells;
        }
        self.make_changes();
        let mut total = vec![0.0; p * p];
        for tile in &self.tiles {
            for (a, cells) in tile.cells[..tile.lines].iter().enumerate() {
                let cells = cells.as_flattened();
                let row = &mut total[(tile.line * SIDE + a) * p..][..p];
                let row = &mut row[tile.column * SIDE..];
                let len = row.len().min(SIDE);
                row[..len].copy_from_slice(&cells[..len]);
            }
        }
        total
    }

    fn change_now(&mut self, change: Change) {
        let (p, d) = (self.p, &self.next);
        let first = |a: usize| if self.square { 0 } else { a };
        let square = p * p;
        let cells = |sum: Sum| sum * square..(sum + 1) * square;
        match change {
            Change::Clear(sum) => self.cells[cells(sum)].fill(0.0),
            Change::Scale(sum, f) => self.cells[cells(sum)].iter_mut().for_each(|c| *c *= f),
            Change::Copy { to, from } => self.cells.copy_within(cells(from), to * square),
            Change::Combine { to, a, b, f } => {
                for c in 0..square {
                    let sum = self.cells[a * square + c] + f * self.cells[b * square + c];
                    self.cells[to * square + c] = sum;
                }
            }
            Change::Add(sum, f) => {
                add_now(&mut self.cells[cells(sum)], self.square, f, &d[..p]);
            }
            Change::Collect { sums, f } => {
                let (total, others) = self.cells.split_at_mut(square);
                for a in 0..p {
                    let f = f * d[a];
                    let line = a * p + first(a)..(a + 1) * p;
                    let sum = |s: Option<(Sum, f64)>| {
                        s.map(|(sum, f)| (&others[(sum - 1) * square..][line.clone()], f))
                    };
                    let total = total[line.clone()].iter_mut().zip(&d[first(a)..p]);
                    match sums.map(sum) {
                        [Some((s1, f1)), Some((s2, f2))] => {
                            for (((c, d), s1), s2) in total.zip(s1).zip(s2) {
                                *c += f1 * s1 + f2 * s2 + f * d;
                            }
                        }
                        [Some((s, fs)), None] | [None, Some((s, fs))] => {
                            for ((c, d), s) in total.zip(s) {
                                *c += fs * s + f * d;
                            }
                        }
                        [None, None] => total.for_each(|(c, d)| *c += f * d),
                    }
                }
            }
        }
    }

    fn make_changes(&mut self) {
        let (changes, rows, square) = (&self.changes[..], &self.rows[..], self.square);
        // Less work takes about as long as waking up other threads.
        let threads = if self.tiles.len() * rows[0].len() >= 2_000 {
            self.threads
        } else {
            1
        };
        (self.for_each_tile)(threads, self.tiles.iter_mut().collect(), &|tile| {
            let (a, b) = (&rows[tile.line][..], &rows[tile.column][..]);
            if !square && tile.line == tile.column {
                Arch::new().dispatch(TileChanges::<true> {
                    changes,
                    a,
                    b,
                    tile,
                });
            } else {
                Arch::new().dispatch(TileChanges::<false> {
                    changes,
                    a,
                    b,
                    tile,
                });
            }
        });
        self.changes.clear();
        self.rows.iter_mut().for_each(Vec::clear);
    }
}

/// `sum += (f d) d'`
#[inline]
fn add_now(sum: &mut [f64], square: bool, f: f64, d: &[f64]) {
    for (a, (line, da)) in sum.chunks_exact_mut(d.len().max(1)).zip(d).enumerate() {
        let f = f * da;
        let first = if square { 0 } else { a };
        for (c, d) in line[first..].iter_mut().zip(&d[first..]) {
            *c += f * d;
        }
    }
}

impl Change {
    fn has_row(self) -> bool {
        matches!(self, Self::Add(..) | Self::Collect { .. })
    }
}

/// The cells with rows `line SIDE ..` and columns `column SIDE ..`.
pub struct Tile {
    line: usize,
    column: usize,
    lines: usize,
    /// Lanes that hold columns of the matrix.
    lanes: usize,
    /// `[sum][a]`
    cells: Vec<Cells>,
}

impl Tile {
    fn new(line: usize, column: usize, p: usize, sums: usize) -> Self {
        let lines = (p - line * SIDE).min(SIDE);
        Self {
            line,
            column,
            lines,
            lanes: (p - column * SIDE).min(SIDE).div_ceil(LANE),
            cells: vec![[[0.0; LANE]; SIDE / LANE]; lines * sums],
        }
    }

    #[inline(always)]
    fn sum(&mut self, sum: Sum) -> &mut [Cells] {
        &mut self.cells[sum * self.lines..][..self.lines]
    }
}

/// `TRIANGLE`: the cells left of the diagonal of the tile are not needed.
struct TileChanges<'a, const TRIANGLE: bool> {
    changes: &'a [Change],
    /// The rows in the columns that belong to the lines, and to the columns, of the tile.
    a: &'a [Cells],
    b: &'a [Cells],
    tile: &'a mut Tile,
}

/// The lanes of line `a` that are needed in a tile that has `lanes`.
#[inline(always)]
fn needed<const TRIANGLE: bool>(a: usize, lanes: usize) -> Range<usize> {
    (if TRIANGLE { a / LANE } else { 0 })..lanes
}

/// Lanes as vectors: they hold a whole number of them for every `S`.
#[inline(always)]
fn vectors<S: Simd>(cells: &Cells, lanes: Range<usize>) -> &[S::f64s] {
    S::as_simd_f64s(cells[lanes].as_flattened()).0
}

#[inline(always)]
fn vectors_mut<S: Simd>(cells: &mut Cells, lanes: Range<usize>) -> &mut [S::f64s] {
    S::as_mut_simd_f64s(cells[lanes].as_flattened_mut()).0
}

/// One change after the other, each to the whole tile, which fits into the fastest cache.
///
/// Closures would be compiled without the instruction set, so there is none in here.
impl<const TRIANGLE: bool> WithSimd for TileChanges<'_, TRIANGLE> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let Self {
            changes,
            a,
            b,
            tile,
        } = self;
        let (lines, lanes) = (tile.lines, tile.lanes);
        let mut rows = a.iter().zip(b);
        for change in changes {
            match *change {
                Change::Clear(sum) => tile.sum(sum).fill([[0.0; LANE]; SIDE / LANE]),
                Change::Scale(sum, f) => {
                    let f = simd.splat_f64s(f);
                    for (a, sum) in tile.sum(sum).iter_mut().enumerate() {
                        for c in vectors_mut::<S>(sum, needed::<TRIANGLE>(a, lanes)) {
                            *c = simd.mul_f64s(*c, f);
                        }
                    }
                }
                Change::Copy { to, from } => {
                    let from = from * lines;
                    tile.cells.copy_within(from..from + lines, to * lines);
                }
                Change::Combine { to, a, b, f } => {
                    let f = simd.splat_f64s(f);
                    for line in 0..lines {
                        let (a, b) = (tile.cells[a * lines + line], tile.cells[b * lines + line]);
                        let a = vectors::<S>(&a, needed::<TRIANGLE>(line, lanes));
                        let b = vectors::<S>(&b, needed::<TRIANGLE>(line, lanes));
                        let to = &mut tile.cells[to * lines + line];
                        let to = vectors_mut::<S>(to, needed::<TRIANGLE>(line, lanes)).iter_mut();
                        for ((c, a), b) in to.zip(a).zip(b) {
                            *c = simd.add_f64s(*a, simd.mul_f64s(f, *b));
                        }
                    }
                }
                Change::Add(sum, f) => {
                    let Some((da, d)) = rows.next() else { return };
                    let sum = tile.sum(sum).iter_mut().zip(da.as_flattened());
                    for (a, (sum, da)) in sum.enumerate() {
                        let f = simd.splat_f64s(f * da);
                        let sum = vectors_mut::<S>(sum, needed::<TRIANGLE>(a, lanes)).iter_mut();
                        for (c, d) in sum.zip(vectors::<S>(d, needed::<TRIANGLE>(a, lanes))) {
                            *c = simd.add_f64s(*c, simd.mul_f64s(f, *d));
                        }
                    }
                }
                Change::Collect { sums, f } => {
                    let Some((da, d)) = rows.next() else { return };
                    let (total, others) = tile.cells.split_at_mut(lines);
                    let total = total.iter_mut().zip(da.as_flattened()).enumerate();
                    match sums {
                        [Some((s1, f1)), Some((s2, f2))] => {
                            let (f1, f2) = (simd.splat_f64s(f1), simd.splat_f64s(f2));
                            let s1 = &others[(s1 - 1) * lines..][..lines];
                            let s2 = &others[(s2 - 1) * lines..][..lines];
                            for (((a, (total, da)), s1), s2) in total.zip(s1).zip(s2) {
                                let f = simd.splat_f64s(f * da);
                                let total = vectors_mut::<S>(total, needed::<TRIANGLE>(a, lanes))
                                    .iter_mut();
                                let total =
                                    total.zip(vectors::<S>(d, needed::<TRIANGLE>(a, lanes)));
                                let s1 = vectors::<S>(s1, needed::<TRIANGLE>(a, lanes));
                                let s2 = vectors::<S>(s2, needed::<TRIANGLE>(a, lanes));
                                for (((c, d), s1), s2) in total.zip(s1).zip(s2) {
                                    let s1 = simd.mul_f64s(f1, *s1);
                                    let s = simd.add_f64s(s1, simd.mul_f64s(f2, *s2));
                                    let new = simd.add_f64s(s, simd.mul_f64s(f, *d));
                                    *c = simd.add_f64s(*c, new);
                                }
                            }
                        }
                        [Some((s, fs)), None] | [None, Some((s, fs))] => {
                            let fs = simd.splat_f64s(fs);
                            let s = &others[(s - 1) * lines..][..lines];
                            for ((a, (total, da)), s) in total.zip(s) {
                                let f = simd.splat_f64s(f * da);
                                let total = vectors_mut::<S>(total, needed::<TRIANGLE>(a, lanes))
                                    .iter_mut();
                                let total =
                                    total.zip(vectors::<S>(d, needed::<TRIANGLE>(a, lanes)));
                                for ((c, d), s) in
                                    total.zip(vectors::<S>(s, needed::<TRIANGLE>(a, lanes)))
                                {
                                    let s = simd.mul_f64s(fs, *s);
                                    let new = simd.add_f64s(s, simd.mul_f64s(f, *d));
                                    *c = simd.add_f64s(*c, new);
                                }
                            }
                        }
                        [None, None] => {
                            for (a, (total, da)) in total {
                                let f = simd.splat_f64s(f * da);
                                let total = vectors_mut::<S>(total, needed::<TRIANGLE>(a, lanes))
                                    .iter_mut();
                                for (c, d) in
                                    total.zip(vectors::<S>(d, needed::<TRIANGLE>(a, lanes)))
                                {
                                    *c = simd.add_f64s(*c, simd.mul_f64s(f, *d));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_threads(threads: usize, tiles: Vec<&mut Tile>, work: &(dyn Fn(&mut Tile) + Sync)) {
        let mut tiles = tiles.into_iter();
        std::thread::scope(|scope| {
            for part in 1..threads {
                let some: Vec<_> = tiles.by_ref().take(part).collect();
                scope.spawn(|| some.into_iter().for_each(work));
            }
            tiles.for_each(work);
        });
    }

    /// The changes, one cell after the other.
    fn plain(sums: &mut [Vec<f64>], change: Change, d: &[f64]) {
        let p = d.len();
        for c in 0..p * p {
            let row = |f: f64| (f * d[c / p]) * d[c % p];
            match change {
                Change::Clear(sum) => sums[sum][c] = 0.0,
                Change::Scale(sum, f) => sums[sum][c] *= f,
                Change::Copy { to, from } => sums[to][c] = sums[from][c],
                Change::Combine { to, a, b, f } => sums[to][c] = sums[a][c] + f * sums[b][c],
                Change::Add(sum, f) => sums[sum][c] += row(f),
                Change::Collect { sums: from, f } => {
                    let part = |s: Option<(Sum, f64)>| s.map(|(s, f)| f * sums[s][c]);
                    let new = match from.map(part) {
                        [Some(s1), Some(s2)] => s1 + s2 + row(f),
                        [Some(s), None] | [None, Some(s)] => s + row(f),
                        [None, None] => row(f),
                    };
                    sums[TOTAL][c] += new;
                }
            }
        }
    }

    #[test]
    fn tiles_hold_the_same_bits_as_single_cells() {
        const SUMS: usize = 5;
        let mut state = 20_261_226_u64;
        let mut draw = |m: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % m
        };
        // One case needs several rounds, see `ROOM`.
        let cases = [
            (1, 90),
            (5, 90),
            (15, 90),
            (16, 90),
            (31, 90),
            (32, 90),
            (33, 1_500),
            (70, 90),
        ];
        for (p, changes) in cases {
            for (threads, square) in [(1, false), (3, false), (3, true)] {
                let mut new = if square {
                    OuterSums::square(p, threads, on_threads)
                } else {
                    OuterSums::new(p, SUMS, threads, on_threads)
                };
                let mut old = vec![vec![0.0; p * p]; SUMS];
                for _ in 0..changes {
                    let mut f = || (draw(2_001) as f64 - 1e3) / 1e3;
                    let (f1, f2, f3) = (f(), f(), f());
                    let d: Vec<f64> = (0..p).map(|_| f() * 3.0).collect();
                    let (s1, s2) = (1 + draw(SUMS - 1), 1 + draw(SUMS - 1));
                    let change = match draw(12) {
                        _ if square => Change::Add(TOTAL, f1),
                        0 => Change::Clear(s1),
                        1 => Change::Scale(s1, f1),
                        2 => Change::Copy { to: s1, from: s2 },
                        3 => Change::Combine {
                            to: s1,
                            a: 1 + s1 % (SUMS - 1),
                            b: s2,
                            f: f1,
                        },
                        4..8 => Change::Add([TOTAL, s1, s1][draw(3)], f1),
                        _ => Change::Collect {
                            sums: [
                                (draw(3) > 0).then_some((s1, f2)),
                                (draw(3) > 0).then_some((s2, f3)),
                            ],
                            f: f1,
                        },
                    };
                    if change.has_row() {
                        new.next_row().copy_from_slice(&d);
                    }
                    new.change(change);
                    plain(&mut old, change, &d);
                }
                let new = new.finish();
                for a in 0..p {
                    for b in if square { 0 } else { a }..p {
                        let (old, new) = (old[TOTAL][a * p + b], new[a * p + b]);
                        assert_eq!(
                            old.to_bits(),
                            new.to_bits(),
                            "{p} {threads} {square} {a} {b}"
                        );
                    }
                }
            }
        }
    }
}
