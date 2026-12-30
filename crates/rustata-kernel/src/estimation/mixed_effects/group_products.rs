//! `mixed` with many groups or regressors, from products that no parameter changes.
//!
//! The likelihood needs `[X y]' V^{-1} [X y]`, summed over the top-level groups, where a group has
//! `V = I + Z T T' Z'` and only `T` changes. With `Z'Z = C C'` and `W = C^{-1} Z'[X y]`, which is
//! `[X y]` in terms of an orthonormal basis of the columns of `Z`, a group adds
//!
//! `[X y]'[X y] - W'W + W' A^{-1} W`, where `A = I + C'T T'C` and `|A| = |V|`.
//!
//! The first two terms are added up once for all groups. The last one has as many rows as a group
//! has random effects, not as many as it has observations, and nothing cancels. Where many groups
//! have the same `Z'Z`, as in balanced panels, their products are added up once as well.
//!
//! The sums run in another order than in [`MixedModelData::add_plain_cluster`], which changes the
//! last bits, so only models that take long go this way.

use std::collections::HashMap;
use std::ops::Range;

use super::{ClusterEval, MixedLevelDesign, MixedModelData, add_scaled, dot};
use crate::estimation::design_rows::balanced_ranges;
use crate::estimation::ordered_products::{Cells, Products, Table};
use crate::parallel::for_each_task;

/// Models that take less work, which is a few tenths of a second, stay with the matrices of each
/// group: products of two numbers in one evaluation of the likelihood times
/// [`MixedModelData::evaluations`].
pub(super) const WORK_MIN: f64 = 3e6;

/// Most random effects of a group: their matrices are dense.
const MOST_EFFECTS: usize = 64;

/// Most numbers in the sums of groups with the same `Z'Z`, and in the sums of the shares (64 MiB).
const MOST_NUMBERS: usize = 1 << 23;

/// Rows of `W` that are added up at once.
const BLOCK_ROWS: usize = 64;

/// What a group costs beside its products, in products.
const GROUP_WORK: usize = 200;

/// Products that are worth a share of their own, and most shares.
const SHARE_WORK: usize = 2_000_000;
const MOST_SHARES: usize = 32;

/// `Z'Z` of one or more groups.
struct Pattern {
    /// Random effects, and how many of them are linearly independent within the group.
    q: usize,
    rank: usize,
    /// Where `C` starts: `q` rows of `rank` numbers.
    root: usize,
    /// Groups that have it.
    groups: usize,
}

struct Group {
    pattern: usize,
    /// Where its rows of `W` start.
    start: usize,
}

/// Buffers for `A = L L'` of a pattern.
#[derive(Default)]
struct Factor {
    /// `C'T`, by columns.
    root: Vec<f64>,
    /// `L` with the inverse of its diagonal.
    lower: Vec<f64>,
}

pub(super) struct GroupProducts {
    threads: usize,
    /// Columns of `[X y]`.
    p1: usize,
    /// `[X y]'[X y] - sum W'W`, the upper triangle in rows of `p1` numbers.
    within: Vec<f64>,
    patterns: Vec<Pattern>,
    /// `C` of the patterns, and how many subgroups each level has in their groups.
    roots: Vec<f64>,
    counts: Vec<usize>,
    /// For every pattern and the pairs `a <= b` of rows of `W`: the sum of `w_a' w_b`, or of
    /// `w_a' w_b + w_b' w_a`, over its groups. Empty if the groups are added up one by one.
    sums: Vec<Vec<Vec<f64>>>,
    groups: Vec<Group>,
    w: Vec<f64>,
    shares: Vec<Range<usize>>,
}

/// `C` with `m = C C'` for a positive semidefinite matrix of order `q`, by Cholesky with the
/// largest remaining pivot first, and the rows of the pivots. `None` if a number is not finite.
fn pivoted_root(m: &[f64], q: usize) -> Option<(Vec<f64>, Vec<usize>)> {
    if m.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut left: Vec<f64> = (0..q).map(|i| m[i * q + i]).collect();
    let largest = left.iter().copied().fold(0.0, f64::max);
    // What is left of a column that the others span.
    let nothing = 8.0 * q as f64 * f64::EPSILON * largest;
    let mut full = vec![0.0; q * q];
    let mut pivots: Vec<usize> = Vec::new();
    while pivots.len() < q {
        let k = pivots.len();
        let free = (0..q).filter(|i| !pivots.contains(i));
        let at = free.reduce(|best, i| if left[i] > left[best] { i } else { best })?;
        if left[at] <= nothing {
            break;
        }
        let pivot = left[at].sqrt();
        for i in (0..q).filter(|i| !pivots.contains(i)) {
            let known: f64 = (0..k).map(|j| full[i * q + j] * full[at * q + j]).sum();
            let value = if i == at {
                pivot
            } else {
                (m[i * q + at] - known) / pivot
            };
            full[i * q + k] = value;
            left[i] -= value * value;
        }
        pivots.push(at);
    }
    let rank = pivots.len();
    let root = full.chunks_exact(q.max(1)).flat_map(|row| &row[..rank]);
    Some((root.copied().collect(), pivots))
}

/// `L^{-1} rows` in place, where `lower` holds `L` with the inverse of its diagonal.
fn solve_lower(lower: &[f64], rank: usize, rows: &mut [f64], width: usize) {
    for i in 0..rank {
        let (solved, rest) = rows.split_at_mut(i * width);
        let row = &mut rest[..width];
        for (k, above) in solved.chunks_exact(width).enumerate() {
            add_scaled(row, -lower[i * rank + k], above);
        }
        let scale = lower[i * rank + i];
        row.iter_mut().for_each(|v| *v *= scale);
    }
}

/// `A^{-1} = L^{-1}' L^{-1}`.
fn invert(lower: &[f64], rank: usize, inverse: &mut Vec<f64>) {
    let mut own = vec![0.0; rank * rank];
    for a in 0..rank {
        own[a * rank + a] = 1.0;
    }
    solve_lower(lower, rank, &mut own, rank.max(1));
    inverse.clear();
    inverse.resize(rank * rank, 0.0);
    for row in own.chunks_exact(rank.max(1)) {
        for (out, &r) in inverse.chunks_exact_mut(rank).zip(row) {
            add_scaled(out, r, row);
        }
    }
}

/// `y - x b`
fn residual(x: &[f64], y: f64, b: &[f64]) -> f64 {
    let products = x.iter().zip(b).map(|(x, b)| x * b);
    products.fold(y, |left, product| left - product)
}

/// Adds `x'y` to the upper triangle `out`, for rows of `p` numbers.
fn add_upper(out: &mut [f64], p: usize, x: &[f64], y: &[f64]) {
    let products = Products {
        rows: x.len() / p,
        x: Table::rows(x, p),
        f: |_| 1.0,
        y: Table::rows(y, p),
        cells: Cells::Upper,
    };
    products.add_to(out, p, 1);
}

impl GroupProducts {
    /// `None` if the model takes fewer than `least` products for an evaluation, or has groups with
    /// many random effects.
    pub(super) fn of(data: &MixedModelData, threads: usize, least: f64) -> Option<Self> {
        let clusters = &data.hierarchy.top_clusters;
        let designs = &data.level_designs;
        let p1 = data.px + 1;
        let effects = |counts: &[usize]| -> usize {
            designs.iter().zip(counts).map(|(ld, &m)| ld.q * m).sum()
        };
        let sizes: Vec<usize> = clusters.iter().map(|c| effects(&c.local_counts)).collect();
        let all_effects: usize = sizes.iter().sum();
        let triangle = p1 * (p1 + 1) / 2;
        let per_row = p1 * designs.iter().map(|ld| ld.q).sum::<usize>();
        let work = (all_effects + clusters.len()) as f64 * triangle as f64
            + data.n as f64 * per_row as f64;
        if !data.is_plain()
            || data.hierarchy.crossed
            || work < least
            || sizes.iter().any(|&q| q > MOST_EFFECTS)
        {
            return None;
        }
        let mut within = Self::total_products(data, threads);
        if within.iter().any(|v| !v.is_finite()) {
            return None;
        }

        // `Z'Z` and `Z'[X y]` of one group after the other.
        let mut known: HashMap<Vec<u64>, usize> = HashMap::new();
        let mut patterns: Vec<Pattern> = Vec::new();
        let (mut roots, mut counts, mut pivots) = (Vec::new(), Vec::new(), Vec::new());
        let mut groups = Vec::with_capacity(clusters.len());
        let ranks = clusters
            .iter()
            .zip(&sizes)
            .map(|(c, &q)| q.min(c.obs.len()));
        let mut w: Vec<f64> = Vec::with_capacity(ranks.sum::<usize>() * p1);
        let (mut zz, mut zw, mut row) = (Vec::new(), Vec::new(), Vec::new());
        for (cl, &q) in clusters.iter().zip(&sizes) {
            zz.clear();
            zz.resize(q * q, 0.0);
            zw.clear();
            zw.resize(q * p1, 0.0);
            for (k, &i) in cl.obs.iter().enumerate() {
                row.clear();
                let mut offset = 0;
                for (l, ld) in designs.iter().enumerate() {
                    let own = offset + cl.local_ids[l][k] * ld.q;
                    let z = &ld.z_mat[i * ld.q..(i + 1) * ld.q];
                    row.extend(z.iter().enumerate().map(|(c, &z)| (own + c, z)));
                    offset += cl.local_counts[l] * ld.q;
                }
                let x = &data.x_mat[i * data.px..(i + 1) * data.px];
                for &(a, za) in &row {
                    for &(c, zc) in &row {
                        zz[a * q + c] += za * zc;
                    }
                    let out = &mut zw[a * p1..(a + 1) * p1];
                    add_scaled(&mut out[..data.px], za, x);
                    out[data.px] += za * data.y[i];
                }
            }
            let subgroups = cl.local_counts.iter().map(|&m| m as u64);
            let key: Vec<u64> = subgroups.chain(zz.iter().map(|v| v.to_bits())).collect();
            let pattern = match known.get(&key) {
                Some(&at) => at,
                None => {
                    let (root, rows) = pivoted_root(&zz, q)?;
                    patterns.push(Pattern {
                        q,
                        rank: rows.len(),
                        root: roots.len(),
                        groups: 0,
                    });
                    roots.extend(root);
                    counts.extend_from_slice(&cl.local_counts);
                    pivots.push(rows);
                    known.insert(key, patterns.len() - 1);
                    patterns.len() - 1
                }
            };
            patterns[pattern].groups += 1;
            let rank = patterns[pattern].rank;
            let root = &roots[patterns[pattern].root..];
            let start = w.len();
            for (i, &at) in pivots[pattern].iter().enumerate() {
                w.extend_from_slice(&zw[at * p1..(at + 1) * p1]);
                let (solved, row) = w[start..].split_at_mut(i * p1);
                let own = &root[at * rank..(at + 1) * rank];
                for (above, l) in solved.chunks_exact(p1).zip(own) {
                    add_scaled(row, -l, above);
                }
                row.iter_mut().for_each(|v| *v /= own[i]);
            }
            groups.push(Group { pattern, start });
        }
        if w.iter().any(|v| !v.is_finite()) {
            return None;
        }

        let costs: Vec<usize> = groups
            .iter()
            .map(|g| patterns[g.pattern].rank * triangle + GROUP_WORK)
            .collect();
        let parts = (costs.iter().sum::<usize>() / SHARE_WORK)
            .clamp(1, MOST_SHARES)
            .min((MOST_NUMBERS / (p1 * p1)).max(1));
        let mut products = Self {
            threads,
            p1,
            within: Vec::new(),
            patterns,
            roots,
            counts,
            sums: Vec::new(),
            groups,
            w,
            shares: balanced_ranges(&costs, parts),
        };
        let (projected, _) = products.sum_of_shares(|_, _, _| Some(0.0))?;
        for (all, own) in within.iter_mut().zip(projected) {
            *all -= own;
        }
        products.within = within;
        products.add_up_patterns();
        Some(products)
    }

    /// `[X y]'[X y]` of all observations.
    fn total_products(data: &MixedModelData, threads: usize) -> Vec<f64> {
        let (px, p1) = (data.px, data.px + 1);
        let mut all = vec![0.0; p1 * p1];
        if px > 0 {
            let x = Table::rows(&data.x_mat, px);
            let (rows, f, cells) = (data.n, |_| 1.0, Cells::Upper);
            let y = x;
            Products {
                rows,
                x,
                f,
                y,
                cells,
            }
            .add_to(&mut all, p1, threads);
            let (y, cells) = (Table::rows(&data.y, 1), Cells::All);
            Products {
                rows,
                x,
                f,
                y,
                cells,
            }
            .add_to(&mut all[px..], p1, 1);
        }
        all[p1 * p1 - 1] = data.y.iter().fold(0.0, |sum, y| sum + y * y);
        all
    }

    /// The rows of `W` of a group.
    fn rows(&self, group: &Group) -> &[f64] {
        &self.w[group.start..][..self.patterns[group.pattern].rank * self.p1]
    }

    /// Calls `f` for all shares, on several threads. The shares do not depend on their number, so the
    /// bits of a sum over the results do not either.
    fn for_shares<R: Send>(&self, f: impl Fn(&[Group]) -> Option<R> + Sync) -> Option<Vec<R>> {
        let mut results: Vec<Option<R>> = self.shares.iter().map(|_| None).collect();
        let tasks = self.shares.iter().zip(&mut results).collect();
        for_each_task(self.threads, tasks, |(share, result)| {
            *result = f(&self.groups[Range::clone(share)]);
        });
        results.into_iter().collect()
    }

    /// The sum of `U'U` over all groups, where `change` makes the rows `U` of a group from its `W`,
    /// and the sum of what it returns.
    fn sum_of_shares(
        &self,
        change: impl Fn(&Group, &mut [f64], &mut Factor) -> Option<f64> + Sync,
    ) -> Option<(Vec<f64>, f64)> {
        let p1 = self.p1;
        let sums = self.for_shares(|groups| {
            let mut sum = vec![0.0; p1 * p1];
            let (mut total, mut factor) = (0.0, Factor::default());
            let mut rows: Vec<f64> = Vec::with_capacity((BLOCK_ROWS + MOST_EFFECTS) * p1);
            for group in groups {
                let from = rows.len();
                rows.extend_from_slice(self.rows(group));
                total += change(group, &mut rows[from..], &mut factor)?;
                if rows.len() >= BLOCK_ROWS * p1 {
                    add_upper(&mut sum, p1, &rows, &rows);
                    rows.clear();
                }
            }
            add_upper(&mut sum, p1, &rows, &rows);
            Some((sum, total))
        })?;
        let sums = sums.into_iter().reduce(|(mut all, total), (own, more)| {
            all.iter_mut().zip(own).for_each(|(all, own)| *all += own);
            (all, total + more)
        });
        Some(sums.unwrap_or_else(|| (vec![0.0; p1 * p1], 0.0)))
    }

    /// Adds up the groups with the same `Z'Z` if that saves half of the work or more.
    fn add_up_patterns(&mut self) {
        let p1 = self.p1;
        let pairs = |p: &Pattern| p.rank * (p.rank + 1) / 2;
        let tables: usize = self.patterns.iter().map(pairs).sum();
        let rows: usize = self.patterns.iter().map(|p| p.rank * p.groups).sum();
        if 2 * tables > rows || tables * p1 * p1 > MOST_NUMBERS {
            return;
        }
        let mut members = vec![Vec::new(); self.patterns.len()];
        for group in &self.groups {
            members[group.pattern].push(group.start);
        }
        let mut sums: Vec<Vec<Vec<f64>>> = (self.patterns.iter())
            .map(|p| vec![Vec::new(); pairs(p)])
            .collect();
        let mut tasks = Vec::with_capacity(tables);
        for ((pattern, starts), sums) in self.patterns.iter().zip(&members).zip(&mut sums) {
            let pairs = (0..pattern.rank).flat_map(|a| (a..pattern.rank).map(move |b| (a, b)));
            tasks.extend(pairs.zip(sums).map(|(pair, sum)| (pair, starts, sum)));
        }
        let w = &self.w;
        for_each_task(self.threads, tasks, |((a, b), starts, sum)| {
            *sum = vec![0.0; p1 * p1];
            let (mut x, mut y) = (Vec::new(), Vec::new());
            for starts in starts.chunks(BLOCK_ROWS) {
                x.clear();
                y.clear();
                for start in starts {
                    x.extend_from_slice(&w[start + a * p1..][..p1]);
                    y.extend_from_slice(&w[start + b * p1..][..p1]);
                }
                add_upper(sum, p1, &x, &y);
                if a != b {
                    add_upper(sum, p1, &y, &x);
                }
            }
        });
        self.sums = sums;
    }

    /// Factors `A` of a pattern for the Cholesky factors `l_rel` of the levels: `log|A|`, or `None`
    /// if it is not positive definite.
    fn factor(
        &self,
        data: &MixedModelData,
        l_rel: &[Vec<f64>],
        pattern: usize,
        Factor { root, lower }: &mut Factor,
    ) -> Option<f64> {
        let levels = l_rel.len();
        let counts = &self.counts[pattern * levels..][..levels];
        let Pattern { q, rank, .. } = self.patterns[pattern];
        let own = &self.roots[self.patterns[pattern].root..][..q * rank];
        root.clear();
        root.resize(q * rank, 0.0);
        let mut offset = 0;
        for ((ld, l), &count) in data.level_designs.iter().zip(l_rel).zip(counts) {
            for _ in 0..count {
                for c in 0..ld.q {
                    let out = &mut root[(offset + c) * rank..][..rank];
                    for r in c..ld.q {
                        add_scaled(out, l[r * ld.q + c], &own[(offset + r) * rank..][..rank]);
                    }
                }
                offset += ld.q;
            }
        }
        lower.clear();
        lower.resize(rank * rank, 0.0);
        for a in 0..rank {
            lower[a * rank + a] = 1.0;
        }
        for column in root.chunks_exact(rank.max(1)) {
            for a in 0..rank {
                add_scaled(&mut lower[a * rank..=a * rank + a], column[a], column);
            }
        }
        let mut logdet = 0.0;
        for i in 0..rank {
            for j in 0..=i {
                let known = (0..j).map(|k| lower[i * rank + k] * lower[j * rank + k]);
                let left = lower[i * rank + j] - known.sum::<f64>();
                if j < i {
                    lower[i * rank + j] = left * lower[j * rank + j];
                } else if left.is_finite() && left > 0.0 {
                    logdet += left.ln();
                    lower[i * rank + i] = 1.0 / left.sqrt();
                } else {
                    return None;
                }
            }
        }
        Some(logdet)
    }

    /// The sum of the [`ClusterEval`]s of all groups.
    pub(super) fn eval(&self, data: &MixedModelData, l_rel: &[Vec<f64>]) -> Option<ClusterEval> {
        let p1 = self.p1;
        let mut all = self.within.clone();
        let mut out = ClusterEval::zeroed(data.px);
        if self.sums.is_empty() {
            let (rows, logdet) = self.sum_of_shares(|group, rows, factor| {
                let logdet = self.factor(data, l_rel, group.pattern, factor)?;
                let rank = self.patterns[group.pattern].rank;
                solve_lower(&factor.lower, rank, rows, p1);
                Some(logdet)
            })?;
            all.iter_mut().zip(rows).for_each(|(all, own)| *all += own);
            out.logdet_v = logdet;
        } else {
            let (mut factor, mut inverse) = (Factor::default(), Vec::new());
            for (at, (pattern, sums)) in self.patterns.iter().zip(&self.sums).enumerate() {
                let logdet = self.factor(data, l_rel, at, &mut factor)?;
                out.logdet_v += pattern.groups as f64 * logdet;
                let rank = pattern.rank;
                invert(&factor.lower, rank, &mut inverse);
                let pairs = (0..rank).flat_map(|a| (a..rank).map(move |b| (a, b)));
                for ((a, b), sum) in pairs.zip(sums) {
                    add_scaled(&mut all, inverse[a * rank + b], sum);
                }
            }
        }
        for j in 0..data.px {
            for m in j..data.px {
                out.xvx[j * data.px + m] = all[j * p1 + m];
                out.xvx[m * data.px + j] = all[j * p1 + m];
            }
            out.xvy[j] = all[j * p1 + data.px];
        }
        out.yvy = all[p1 * p1 - 1];
        out.eff_n = data.n as f64;
        Some(out)
    }

    /// Whether [`Self::variance_slopes`] costs less than evaluations at other parameters.
    pub(super) fn has_slopes(&self) -> bool {
        self.sums.is_empty()
    }

    /// The derivatives of `-(log|V| + r'V^{-1}r inv_sig2) / 2` with respect to `T T'` of every level,
    /// where `r` are the residuals at the coefficients `beta`. With the Cholesky factor `chol` of
    /// `X'V^{-1}X`, the log likelihood has `-log|X'V^{-1}X| / 2` as well.
    pub(super) fn variance_slopes(
        &self,
        data: &MixedModelData,
        l_rel: &[Vec<f64>],
        beta: &[f64],
        inv_sig2: f64,
        chol: Option<&[f64]>,
    ) -> Option<Vec<Vec<f64>>> {
        let (px, levels) = (data.px, data.level_designs.len());
        let sums = self.for_shares(|groups| {
            let zero = |ld: &MixedLevelDesign| vec![0.0; ld.q * ld.q];
            let mut slopes: Vec<Vec<f64>> = data.level_designs.iter().map(zero).collect();
            let (mut factor, mut inverse) = (Factor::default(), Vec::new());
            let (mut left, mut m, mut rows) = (Vec::new(), Vec::new(), Vec::new());
            for group in groups {
                self.factor(data, l_rel, group.pattern, &mut factor)?;
                let Pattern { rank, root, .. } = self.patterns[group.pattern];
                if rank == 0 {
                    // Its random effects are all times 0.
                    continue;
                }
                let own = self.rows(group);
                invert(&factor.lower, rank, &mut inverse);
                // `A^{-1} W (-beta, 1)`
                left.clear();
                left.resize(rank, 0.0);
                for (b, row) in own.chunks_exact(self.p1).enumerate() {
                    let r = residual(&row[..px], row[px], beta);
                    let column = inverse.iter().skip(b).step_by(rank);
                    left.iter_mut().zip(column).for_each(|(l, a)| *l += a * r);
                }
                m.clear();
                for a in 0..rank {
                    let inverse = &inverse[a * rank..][..rank];
                    let cells = left.iter().zip(inverse);
                    m.extend(cells.map(|(l, inv)| 0.5 * (left[a] * l * inv_sig2 - inv)));
                }
                if let Some(chol) = chol {
                    // `A^{-1} W_x L^{-1}'`
                    rows.clear();
                    rows.resize(rank * px, 0.0);
                    for a in 0..rank {
                        let out = &mut rows[a * px..][..px];
                        for (b, row) in own.chunks_exact(self.p1).enumerate() {
                            add_scaled(out, inverse[a * rank + b], &row[..px]);
                        }
                        for j in 0..px {
                            let known = dot(&chol[j * px..][..j], &out[..j]);
                            out[j] = (out[j] - known) / chol[j * px + j];
                        }
                    }
                    for a in 0..rank {
                        for b in 0..rank {
                            let product = dot(&rows[a * px..][..px], &rows[b * px..][..px]);
                            m[a * rank + b] += 0.5 * product;
                        }
                    }
                }
                let mut c = self.roots[root..].chunks_exact(rank);
                let counts = &self.counts[group.pattern * levels..][..levels];
                for ((ld, slopes), &count) in data.level_designs.iter().zip(&mut slopes).zip(counts)
                {
                    // A level may have no random effects left.
                    for _ in 0..if ld.q > 0 { count } else { 0 } {
                        let effects: Vec<&[f64]> = c.by_ref().take(ld.q).collect();
                        for (effect, slopes) in effects.iter().zip(slopes.chunks_exact_mut(ld.q)) {
                            left.clear();
                            left.extend(m.chunks_exact(rank).map(|row| dot(row, effect)));
                            let cells = slopes.iter_mut().zip(&effects);
                            cells.for_each(|(slope, effect)| *slope += dot(&left, effect));
                        }
                    }
                }
            }
            Some(slopes)
        })?;
        sums.into_iter().reduce(|mut all, own| {
            for (all, own) in all.iter_mut().flatten().zip(own.iter().flatten()) {
                *all += own;
            }
            all
        })
    }

    /// Hands over, for every group: its number, its residuals at the coefficients `beta`, `W` times
    /// `(-beta, 1)`, `L` and `log|A|`.
    fn for_each_residual(
        &self,
        data: &MixedModelData,
        l_rel: &[Vec<f64>],
        beta: &[f64],
        mut take: impl FnMut(usize, &[f64], &[f64], &[f64], f64),
    ) -> Option<()> {
        let px = data.px;
        let (mut own, mut projected) = (Vec::new(), Vec::new());
        let mut factor = Factor::default();
        let clusters = data.hierarchy.top_clusters.iter().zip(&self.groups);
        for (c, (cl, group)) in clusters.enumerate() {
            let logdet = self.factor(data, l_rel, group.pattern, &mut factor)?;
            own.clear();
            let rows = cl.obs.iter();
            own.extend(rows.map(|&i| residual(&data.x_mat[i * px..(i + 1) * px], data.y[i], beta)));
            projected.clear();
            let rows = self.rows(group).chunks_exact(self.p1);
            projected.extend(rows.map(|row| residual(&row[..px], row[px], beta)));
            take(c, &own, &projected, &factor.lower, logdet);
        }
        Some(())
    }

    /// Log likelihood of every group, as [`ClusterEval::loglik`] gives it.
    pub(super) fn group_lls(
        &self,
        data: &MixedModelData,
        l_rel: &[Vec<f64>],
        beta: &[f64],
        lnsig_e: f64,
    ) -> Option<Vec<f64>> {
        let inv_sig2 = 1.0 / (2.0 * lnsig_e).exp();
        let two_pi_ln = (2.0 * std::f64::consts::PI).ln();
        let squares = |v: &[f64]| v.iter().map(|v| v * v).sum::<f64>();
        let mut lls = Vec::with_capacity(self.groups.len());
        self.for_each_residual(data, l_rel, beta, |_, own, projected, lower, logdet| {
            let mut solved = projected.to_vec();
            solve_lower(lower, projected.len(), &mut solved, 1);
            let form = squares(own) - squares(projected) + squares(&solved);
            let n = own.len() as f64;
            lls.push(-0.5 * (n * (two_pi_ln + 2.0 * lnsig_e) + logdet + form * inv_sig2));
        })?;
        Some(lls)
    }

    /// Writes the derivatives of the groups' log likelihoods with respect to the coefficients into
    /// the first columns of `scores`, which has `width` columns.
    pub(super) fn beta_scores(
        &self,
        data: &MixedModelData,
        l_rel: &[Vec<f64>],
        beta: &[f64],
        lnsig_e: f64,
        (scores, width): (&mut [f64], usize),
    ) -> Option<()> {
        let inv_sig2 = 1.0 / (2.0 * lnsig_e).exp();
        let px = data.px;
        self.for_each_residual(data, l_rel, beta, |c, own, projected, lower, _| {
            let out = &mut scores[c * width..][..px];
            // `X'r - W_x' (I - A^{-1}) W_r`
            for (&i, r) in data.hierarchy.top_clusters[c].obs.iter().zip(own) {
                add_scaled(out, r * inv_sig2, &data.x_mat[i * px..(i + 1) * px]);
            }
            let rank = projected.len();
            let mut solved = projected.to_vec();
            solve_lower(lower, rank, &mut solved, 1);
            for i in (0..rank).rev() {
                let known: f64 = (i + 1..rank).map(|k| lower[k * rank + i] * solved[k]).sum();
                solved[i] = (solved[i] - known) * lower[i * rank + i];
            }
            let rows = self.rows(&self.groups[c]).chunks_exact(self.p1);
            for ((row, all), kept) in rows.zip(projected).zip(&solved) {
                add_scaled(out, (kept - all) * inv_sig2, &row[..px]);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::plain_cluster_tests::{Draws, bits, model, theta};
    use super::super::{DENSE_WORK_MAX, ReCovType, exec_mixed_inner, mixed_cluster_scores};
    use super::*;
    use crate::session::StataSession;

    /// Like [`model`], with regressors and random effects as in a balanced panel.
    fn balanced(seed: u64, groups: usize, px: usize, qs: &[usize]) -> MixedModelData {
        let mut data = model(seed, groups, px, qs, false);
        let (per, mut rng) = (6, Draws(seed));
        let n = groups * per;
        data.n = n;
        data.x_mat = (0..n * px).map(|_| rng.value()).collect();
        data.y = (0..n).map(|_| rng.value()).collect();
        for (g, cl) in data.hierarchy.top_clusters.iter_mut().enumerate() {
            cl.obs = (0..per).map(|k| k * groups + g).collect();
            for (l, ids) in cl.local_ids.iter_mut().enumerate() {
                cl.local_counts[l] = if l == 0 { 1 } else { 2 };
                *ids = (0..per).map(|k| k % cl.local_counts[l]).collect();
            }
        }
        for ld in &mut data.level_designs {
            let value = |i: usize, c: usize| ((i / groups) as f64 - 2.5).powi(c as i32);
            let rows = (0..n).flat_map(|i| (0..ld.q).map(move |c| value(i, c)));
            ld.z_mat = rows.collect();
        }
        data
    }

    fn close(a: &[f64], b: &[f64], most: f64) {
        assert_eq!(a.len(), b.len());
        let size = b.iter().fold(1.0, |m: f64, v| m.max(v.abs()));
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() <= most * size, "{a} {b} of {size}");
        }
    }

    const SHAPES: [&[usize]; 8] = [
        &[1],
        &[2],
        &[3],
        &[1, 1],
        &[2, 1],
        &[1, 2, 1],
        &[0, 2],
        &[1, 0],
    ];

    /// The random effects of some groups are all times 0.
    fn without_effects(data: &mut MixedModelData) {
        for cl in data.hierarchy.top_clusters.iter().step_by(7) {
            for ld in &mut data.level_designs {
                for &i in &cl.obs {
                    ld.z_mat[i * ld.q..(i + 1) * ld.q].fill(0.0);
                }
            }
        }
    }

    fn models() -> impl Iterator<Item = (MixedModelData, bool)> {
        SHAPES.iter().enumerate().flat_map(|(s, qs)| {
            [0, 1, 4, 9].into_iter().flat_map(move |px| {
                let seed = 5 + 13 * s as u64 + px as u64;
                let mut some = model(seed, 90, px, qs, false);
                without_effects(&mut some);
                [(some, false), (balanced(seed, 90, px, qs), true)]
            })
        })
    }

    #[test]
    fn products_of_groups_give_the_sums_of_the_dense_matrices() {
        for (mut data, same) in models() {
            let mut rng = Draws(3);
            let products = GroupProducts::of(&data, 1, 0.0).unwrap();
            let added_up = !products.sums.is_empty();
            assert!(!same || added_up, "groups with the same Z'Z");
            for scale in [0.0, 1.0, 4.0] {
                let th: Vec<f64> = theta(&data, &mut rng).iter().map(|t| t * scale).collect();
                let l_rel = data.level_choleskys(&th).unwrap();
                let want = data.eval_all_clusters(&l_rel, None);
                let got = products.eval(&data, &l_rel);
                // The dense matrices of a group can stop being positive definite earlier.
                let Some(want) = want else { continue };
                let got = got.unwrap();
                close(&got.xvx, &want.xvx, 1e-10);
                close(&got.xvy, &want.xvy, 1e-10);
                close(&[got.yvy], &[want.yvy], 1e-10);
                close(&[got.logdet_v], &[want.logdet_v], 1e-10);
                assert_eq!(got.eff_n, want.eff_n);
            }
            data.products = Some(products);
            let th: Vec<f64> = theta(&data, &mut rng);
            let beta: Vec<f64> = (0..data.px).map(|_| rng.value()).collect();
            let (lls, xvx) = data
                .cluster_lls_at(std::slice::from_ref(&beta), &th, 0.3)
                .unwrap();
            let scores = mixed_cluster_scores(&data, &beta, &th, 0.3);
            data.products = None;
            let (want_lls, want_xvx) = data
                .cluster_lls_at(std::slice::from_ref(&beta), &th, 0.3)
                .unwrap();
            close(
                lls[0].as_ref().unwrap(),
                want_lls[0].as_ref().unwrap(),
                1e-11,
            );
            close(&xvx, &want_xvx, 1e-11);
            // The old ones are differences of log likelihoods.
            close(&scores, &mixed_cluster_scores(&data, &beta, &th, 0.3), 1e-6);
        }
    }

    #[test]
    fn threads_change_no_bit() {
        for qs in [&[2usize][..], &[1, 1]] {
            for px in [3, 30] {
                for data in [model(9, 7_000, px, qs, false), balanced(9, 7_000, px, qs)] {
                    let l_rel = data.level_choleskys(&theta(&data, &mut Draws(4))).unwrap();
                    let eval = |threads| {
                        let products = GroupProducts::of(&data, threads, 0.0).unwrap();
                        assert!(px == 3 || products.shares.len() > 1);
                        let ev = products.eval(&data, &l_rel).unwrap();
                        let all = [ev.xvx, ev.xvy, vec![ev.yvy, ev.logdet_v]].concat();
                        bits(&all)
                    };
                    let one = eval(1);
                    for threads in [2, 3, 8] {
                        assert_eq!(eval(threads), one, "{threads} threads");
                    }
                }
            }
        }
    }

    #[test]
    fn models_that_stay_with_the_dense_matrices() {
        let data = model(2, 30, 3, &[1], false);
        assert!(GroupProducts::of(&data, 1, 1e9).is_none());
        let mut weighted = model(2, 30, 3, &[1], false);
        weighted.obs_weights = Some(vec![1.0; weighted.n]);
        assert!(GroupProducts::of(&weighted, 1, 0.0).is_none());
        let mut crossed = model(2, 30, 3, &[1], false);
        crossed.hierarchy.crossed = true;
        assert!(GroupProducts::of(&crossed, 1, 0.0).is_none());
        for bad in [f64::NAN, f64::INFINITY, 1e200] {
            let mut data = model(2, 30, 3, &[2], false);
            data.level_designs[0].z_mat[5] = bad;
            let l_rel = data.level_choleskys(&[0.1, 0.2, 0.3]).unwrap();
            assert!(data.eval_all_clusters(&l_rel, None).is_none());
            let products = GroupProducts::of(&data, 1, 0.0);
            assert!(products.is_none_or(|p| p.eval(&data, &l_rel).is_none()));
        }
    }

    #[test]
    fn roots_leave_out_columns_that_the_others_span() {
        // The effect of a group, and those of its three subgroups
        let zz = [
            9.0, 4.0, 3.0, 2.0, 4.0, 4.0, 0.0, 0.0, 3.0, 0.0, 3.0, 0.0, 2.0, 0.0, 0.0, 2.0,
        ];
        let (root, pivots) = pivoted_root(&zz, 4).unwrap();
        assert_eq!(pivots.len(), 3);
        for a in 0..4 {
            for b in 0..4 {
                let row = |a: usize| &root[a * 3..(a + 1) * 3];
                let product: f64 = row(a).iter().zip(row(b)).map(|(a, b)| a * b).sum();
                assert!((product - zz[a * 4 + b]).abs() < 1e-13);
            }
        }
        assert_eq!(pivoted_root(&[0.0; 4], 2).unwrap().1.len(), 0);
        assert!(pivoted_root(&[1.0, f64::NAN, f64::NAN, 1.0], 2).is_none());
    }

    #[test]
    fn slopes_are_those_of_the_log_likelihood() {
        let kinds = [
            ReCovType::Unstructured,
            ReCovType::Independent,
            ReCovType::Exchangeable,
            ReCovType::Identity,
        ];
        for (s, qs) in SHAPES.iter().enumerate() {
            for (k, &cov) in kinds.iter().enumerate() {
                for (px, reml) in [(0, false), (4, false), (5, true)] {
                    let mut data = model(77 + (s + 7 * k) as u64, 90, px, qs, reml);
                    data.level_designs.iter_mut().for_each(|ld| ld.cov = cov);
                    without_effects(&mut data);
                    let mut products = GroupProducts::of(&data, 1, 0.0).unwrap();
                    products.sums.clear();
                    data.products = Some(products);
                    let at: Vec<f64> = theta(&data, &mut Draws(8))
                        .iter()
                        .map(|t| t / 2.0)
                        .collect();
                    let (ll, grad) = data.profile_ll_and_grad(&at).unwrap().unwrap();
                    assert_eq!(ll.to_bits(), data.profile_ll(&at).unwrap().0.to_bits());
                    for (j, slope) in grad.iter().enumerate() {
                        let moved = |h: f64| {
                            let mut to = at.clone();
                            to[j] += h;
                            data.profile_ll(&to).unwrap().0
                        };
                        let want = (moved(1e-5) - moved(-1e-5)) / 2e-5;
                        let size = 1.0 + want.abs();
                        assert!(
                            (slope - want).abs() < 1e-5 * size,
                            "{qs:?} {cov:?} {px} {j}: {slope} {want}"
                        );
                    }
                }
            }
        }
    }

    /// Whole commands, with the products of groups and with the matrices of each group.
    #[test]
    fn fits_end_at_the_same_results() {
        let mut s = StataSession::new(std::env::temp_dir());
        s.run_script(
            "
            clear
            set seed 4
            set obs 600
            gen id = ceil(_n / 6 * (.7 + .3 * runiform()))
            sort id, stable
            by id: gen wave = _n
            by id: gen mid = ceil(_n / 3)
            gen g = mod(_n * 7, 11)
            gen double x = rnormal()
            by id: gen double a = rnormal() if _n == 1
            by id: replace a = a[1]
            by id: gen double b = rnormal() if _n == 1
            by id: replace b = b[1]
            bysort id mid: gen double c = 2 * rnormal() if _n == 1
            by id mid: replace c = c[1]
            gen double y = x / 2 + a + b * x / 2 + b * wave / 3 + c + rnormal()
            gen double z = x * (mod(id, 4) > 0)
            gen none = 0
            ",
        )
        .unwrap();
        for (command, converges) in [
            ("y x i.g || id:", true),
            ("y x i.g || id:, reml", true),
            ("y x || id: x, covariance(unstructured)", true),
            ("y x || id: x wave, reml", true),
            ("y x || id: x, covariance(exchangeable) vce(robust)", true),
            ("y x || id: wave || mid:, vce(cluster id)", true),
            ("y x || id: z, noconstant", true),
            ("y x || id: none, noconstant || mid: x", true),
            ("y x || id: x, iterate(1)", false),
        ] {
            let mut run = |least| {
                exec_mixed_inner(&mut s, "mixed", command, DENSE_WORK_MAX, least).unwrap();
                s.run_script("capture drop r*\npredict double r*, reffects reses(se*)")
                    .unwrap();
                s.run_script(&format!(
                    "assert e(converged) == {}
                    if {least} > 0 {{
                        matrix b = e(b)
                        matrix V = e(V)
                        scalar ll = e(ll)
                        capture drop old*
                        rename r* old*
                    }}
                    else {{
                        assert mreldif(e(b), b) < 1e-6 & mreldif(e(V), V) < 1e-5
                        assert reldif(e(ll), ll) < 1e-11
                        assert abs(r1 - old1) < 1e-5
                    }}
                    drop se*",
                    u8::from(converges)
                ))
                .unwrap_or_else(|e| panic!("{command}: {e}"));
            };
            run(1e300);
            run(0.0);
        }
    }
}
