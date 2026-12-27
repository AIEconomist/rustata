//! Sums of products over the rows of a table, for all pairs of its columns.

use faer::traits::pulp::{Arch, Simd, WithSimd};

/// Columns of a panel.
const WIDTH: usize = 8;
/// Columns of the left panel that a tile takes, few enough for its sums to stay in registers.
const HEIGHT: usize = 4;
/// Rows that are added to a tile at once: two panels of that length fit the first-level cache.
const ROWS: usize = 128;

/// Where the weight of a row goes in the product of a pair, which decides about its last bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WeightOrder {
    /// `(w * x_a) * x_b` with `b <= a`.
    First,
    /// `(x_a * x_b) * w`.
    Last,
}

/// The sums of all pairs of columns.
pub(crate) struct PairSums {
    /// The sums of each pair of panels `(p, q)` with `q <= p`.
    sums: Vec<[[f64; WIDTH]; WIDTH]>,
}

impl PairSums {
    /// Adds the products of the columns `0..k` over the rows to `start`; `column` gives the cells
    /// of a column and `w` the weights, one for each row. `Iterator::sum` starts at `-0.0`.
    ///
    /// Each sum takes the rows one after the other and so has the bits of a plain loop. It is
    /// faster because many sums take a row together.
    pub(crate) fn new<C: Iterator<Item = f64>>(
        k: usize,
        w: &[f64],
        order: WeightOrder,
        start: f64,
        column: impl Fn(usize) -> C,
    ) -> Self {
        let panels = k.div_ceil(WIDTH);
        let mut sums = vec![[[start; WIDTH]; WIDTH]; panels * (panels + 1) / 2];
        match k {
            0 => {}
            1 => add_few::<1, C>(&mut sums[0], w, order, column),
            2 => add_few::<2, C>(&mut sums[0], w, order, column),
            3 => add_few::<3, C>(&mut sums[0], w, order, column),
            4 => add_few::<4, C>(&mut sums[0], w, order, column),
            5 => add_few::<5, C>(&mut sums[0], w, order, column),
            6 => add_few::<6, C>(&mut sums[0], w, order, column),
            _ => add_many((0..k).map(column).collect(), w, order, &mut sums),
        }
        Self { sums }
    }

    /// The sum for the columns `a` and `b <= a`.
    pub(crate) fn get(&self, a: usize, b: usize) -> f64 {
        debug_assert!(b <= a);
        let (p, q) = (a / WIDTH, b / WIDTH);
        self.sums[p * (p + 1) / 2 + q][a % WIDTH][b % WIDTH]
    }
}

/// Few columns side by side: they need no copies, and the sums stay in registers.
fn add_few<const K: usize, C: Iterator<Item = f64>>(
    sums: &mut [[f64; WIDTH]; WIDTH],
    w: &[f64],
    order: WeightOrder,
    column: impl Fn(usize) -> C,
) {
    let mut columns: [C; K] = std::array::from_fn(column);
    let mut add = [[sums[0][0]; K]; K];
    for &w in w {
        let x = columns.each_mut().map(|x| x.next().unwrap_or(f64::NAN));
        for a in 0..K {
            for b in 0..=a {
                add[a][b] += match order {
                    WeightOrder::First => w * x[a] * x[b],
                    WeightOrder::Last => x[a] * x[b] * w,
                };
            }
        }
    }
    for (sums, add) in sums.iter_mut().zip(&add) {
        sums[..K].copy_from_slice(add);
    }
}

/// Copies blocks of rows, by panels, and adds them tile after tile.
fn add_many(
    mut columns: Vec<impl Iterator<Item = f64>>,
    w: &[f64],
    order: WeightOrder,
    sums: &mut [[[f64; WIDTH]; WIDTH]],
) {
    let k = columns.len();
    let rows = w.len().clamp(1, ROWS);
    let mut packed = vec![[0.0; WIDTH]; k.div_ceil(WIDTH) * rows];
    for w in w.chunks(rows) {
        for (columns, panel) in columns.chunks_mut(WIDTH).zip(packed.chunks_exact_mut(rows)) {
            for (lane, column) in columns.iter_mut().enumerate() {
                for (lanes, x) in panel.iter_mut().take(w.len()).zip(column) {
                    lanes[lane] = x;
                }
            }
        }
        Arch::new().dispatch(AddBlock {
            k,
            rows,
            packed: &packed,
            w,
            order,
            sums,
        });
    }
}

struct AddBlock<'a> {
    k: usize,
    /// Length of a panel; `w` has fewer rows in the last block.
    rows: usize,
    packed: &'a [[f64; WIDTH]],
    w: &'a [f64],
    order: WeightOrder,
    sums: &'a mut [[[f64; WIDTH]; WIDTH]],
}

/// `WithSimd` only selects the instruction set that everything inlined here is compiled for.
impl WithSimd for AddBlock<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _simd: S) {
        match self.order {
            WeightOrder::First => self.add::<false>(),
            WeightOrder::Last => self.add::<true>(),
        }
    }
}

impl AddBlock<'_> {
    #[inline(always)]
    fn add<const LAST: bool>(self) {
        let panels = || self.packed.chunks_exact(self.rows);
        let mut pairs = self.sums.iter_mut();
        for (p, left) in panels().enumerate() {
            let used = (self.k - p * WIDTH).min(WIDTH).div_ceil(HEIGHT);
            for (right, sums) in panels().take(p + 1).zip(&mut pairs) {
                let (tiles, _) = sums.as_chunks_mut::<HEIGHT>();
                for (t, tile) in tiles.iter_mut().take(used).enumerate() {
                    let mut sums = *tile;
                    for ((l, r), &w) in left.iter().zip(right).zip(self.w) {
                        let l: &[f64; HEIGHT] = &l.as_chunks().0[t];
                        for (sums, &l) in sums.iter_mut().zip(l) {
                            for (sum, &r) in sums.iter_mut().zip(r) {
                                *sum += if LAST { l * r * w } else { w * l * r };
                            }
                        }
                    }
                    *tile = sums;
                }
            }
        }
    }
}
