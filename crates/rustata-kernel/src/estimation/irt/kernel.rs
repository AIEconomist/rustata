//! The likelihood of `irt 1pl`, by mean-variance adaptive Gauss-Hermite quadrature.
//!
//! From the published formulas: [IRT] irt hybrid, Methods and formulas. Given the trait `theta`, the
//! answer to item `i` is 1 with the logit `a theta + c_i`, with one discrimination `a` for all items.
//!
//! Given the items that persons answered, their answers enter in two ways only: each answer 1 adds
//! its `c_i`, which does not depend on `theta`, and `a theta`. So all persons of a group with the
//! same items and the same number of answers 1 have one integral in common. Without missing answers,
//! 20 items take at most 21 integrals for each group, however many persons there are.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::estimation::ml_common::{MlDerivs, MlProblem};
use crate::estimation::panel_sums::PanelShares;

/// Mean and standard deviation of a posterior are settled once a pass changes them by less, in
/// standard deviations of the posterior itself.
const SETTLED: f64 = 1e-11;

/// The smallest part of a grid's width that the next one keeps. Where a posterior is much narrower
/// than the first grid, one node can have nearly all of it, and the next grid would have no width.
const LEAST_SHRINK: f64 = 0.1;

/// Passes after which a grid goes only a part of the way to the next one, and a smaller one each time.
/// With few points and very steep items the grids go round in a circle: no grid has the moments of
/// its own posterior. This leads to one in the middle of the circle.
const WHOLE_PASSES: usize = 50;

/// Passes after which such a grid is taken as it is.
const ALL_PASSES: usize = 200;

/// Passes of `predict`. Black-box Stata 19.5: `e(adapt_maxiter)`.
pub(super) const MOST_PASSES: usize = 1001;

/// The relative change of the log likelihood that ends the passes of `predict`: `e(adapt_tol)`.
pub(super) const PREDICTED: f64 = 1e-8;

/// The parameter with the discrimination. The intercepts follow, and then the mean and the variance of
/// each group after the first one.
const SLOPE: usize = 0;

/// Persons with the same integral.
#[derive(Debug)]
struct Bucket {
    group: usize,
    /// Its place in [`Kernel::sets`].
    set: usize,
    persons: f64,
    /// How many answers of each person are 1.
    sum: f64,
}

pub(super) struct Kernel {
    items: usize,
    /// Number of parameters.
    dim: usize,
    /// Different sets of items that a person answered.
    sets: Vec<Vec<usize>>,
    buckets: Vec<Bucket>,
    /// The bucket of each person.
    bucket_of: Vec<usize>,
    /// How many answers to each item are 1.
    ones: Vec<f64>,
    nodes: Vec<f64>,
    /// `ln w + x^2 / 2`.
    ln_weights: Vec<f64>,
    shares: PanelShares,
    /// The grids of the last derivatives, which [`MlProblem::loglik`] keeps.
    grids: Mutex<Vec<Posterior>>,
}

/// Mean and standard deviation of a posterior. A grid has its nodes around this mean, this standard
/// deviation apart, in terms of the trait less the mean of the group over its standard deviation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Posterior {
    pub mean: f64,
    pub sd: f64,
}

const FIRST_GRID: Posterior = Posterior { mean: 0.0, sd: 1.0 };

/// What a share of the buckets adds up.
struct Sums {
    ll: f64,
    grad: Vec<f64>,
    neg_h: Vec<f64>,
    grids: Vec<Posterior>,
}

/// Memory for the nodes of a bucket.
#[derive(Default)]
struct Scratch {
    /// The trait less the mean of the group, over its standard deviation.
    z: Vec<f64>,
    /// Log of the joint density, then the share of the node in the posterior.
    post: Vec<f64>,
    /// The parameters that the bucket depends on: the discrimination, the intercepts of its items, and
    /// those of the group.
    places: Vec<usize>,
    /// For each node the derivative in each of them, without what does not depend on the node.
    dev: Vec<f64>,
    mean: Vec<f64>,
    /// The upper triangle of the information in them.
    neg_h: Vec<f64>,
}

/// The log of a product of sums `1 + exp(logit)`. A logarithm takes as long as several items, so it
/// waits for many of them.
struct LnProduct {
    ln: f64,
    product: f64,
}

impl LnProduct {
    /// Far from the largest number: a factor is at most 2.
    const FULL: f64 = 1e250;

    fn of(logits: impl Iterator<Item = f64>) -> f64 {
        let start = Self {
            ln: 0.0,
            product: 1.0,
        };
        let all = logits.fold(start, |mut all, logit| {
            all.ln += logit.max(0.0);
            all.product *= 1.0 + (-logit.abs()).exp();
            if all.product > Self::FULL {
                all.ln += all.product.ln();
                all.product = 1.0;
            }
            all
        });
        all.ln + all.product.ln()
    }
}

/// The probabilities of the answers 0 and 1. Neither is 1 less the other, which would cancel.
pub(super) fn chances(logit: f64) -> (f64, f64) {
    let less = (-logit.abs()).exp();
    let (small, large) = (less / (1.0 + less), 1.0 / (1.0 + less));
    if logit > 0.0 {
        (small, large)
    } else {
        (large, small)
    }
}

impl Kernel {
    /// `persons` have a group and for each of the `items` the answer, or `None`. Every person has
    /// answered something.
    pub(super) fn new<'a>(
        items: usize,
        groups: usize,
        persons: impl Iterator<Item = (usize, &'a [Option<bool>])>,
        points: usize,
        threads: usize,
    ) -> Self {
        let (nodes, ln_w) = crate::estimation::heavy_math::gauss_hermite_normal_log(points);
        let ln_weights = nodes
            .iter()
            .zip(&ln_w)
            .map(|(x, w)| w + 0.5 * x * x)
            .collect();
        let mut sets: Vec<Vec<usize>> = Vec::new();
        let mut set_numbers: HashMap<Vec<u64>, usize> = HashMap::new();
        let mut buckets: Vec<Bucket> = Vec::new();
        let mut bucket_numbers: HashMap<(usize, usize, usize), usize> = HashMap::new();
        let mut bucket_of = Vec::new();
        let mut ones = vec![0.0; items];
        for (group, answers) in persons {
            let mut answered = vec![0u64; items.div_ceil(64)];
            let mut sum = 0;
            for (i, answer) in answers.iter().enumerate() {
                if let Some(answer) = answer {
                    answered[i / 64] |= 1 << (i % 64);
                    sum += usize::from(*answer);
                    ones[i] += f64::from(u8::from(*answer));
                }
            }
            let set = *set_numbers.entry(answered).or_insert_with(|| {
                sets.push((0..items).filter(|i| answers[*i].is_some()).collect());
                sets.len() - 1
            });
            let bucket = *bucket_numbers.entry((group, set, sum)).or_insert_with(|| {
                buckets.push(Bucket {
                    group,
                    set,
                    persons: 0.0,
                    sum: sum as f64,
                });
                buckets.len() - 1
            });
            buckets[bucket].persons += 1.0;
            bucket_of.push(bucket);
        }
        let dim = 1 + items + 2 * (groups - 1);
        let sizes = buckets.iter().map(|bucket| sets[bucket.set].len());
        let shares = PanelShares::fixed(threads, sizes, points, dim * dim);
        Self {
            items,
            dim,
            sets,
            buckets,
            bucket_of,
            ones,
            nodes,
            ln_weights,
            shares,
            grids: Mutex::default(),
        }
    }

    /// The bucket of each person.
    pub(super) fn bucket_of(&self) -> &[usize] {
        &self.bucket_of
    }

    /// Where the mean of a group is, if it is a parameter. Its variance follows.
    fn latent(&self, group: usize) -> Option<usize> {
        Some(1 + self.items + 2 * group.checked_sub(1)?)
    }

    fn mean_and_sd(&self, group: usize, b: &[f64]) -> (f64, f64) {
        self.latent(group)
            .map_or((0.0, 1.0), |at| (b[at], b[at + 1].sqrt()))
    }

    fn is_possible(&self, b: &[f64]) -> bool {
        let mut variances = b[1 + self.items..].iter().skip(1).step_by(2);
        b.iter().all(|v| v.is_finite()) && variances.all(|v| *v > 0.0)
    }

    /// Fills `s` for the grid `at`, and returns the log likelihood without the intercepts that the
    /// answers add.
    fn weigh(&self, bucket: &Bucket, b: &[f64], at: Posterior, s: &mut Scratch) -> f64 {
        let set = &self.sets[bucket.set];
        let (mean, sd) = self.mean_and_sd(bucket.group, b);
        s.z.clear();
        s.z.extend(self.nodes.iter().map(|x| at.mean + at.sd * x));
        s.post.clear();
        let scale = at.sd.ln();
        for (&z, ln_w) in s.z.iter().zip(&self.ln_weights) {
            let by_trait = b[SLOPE] * (mean + sd * z);
            let of_items = LnProduct::of(set.iter().map(|i| by_trait + b[1 + i]));
            s.post
                .push(ln_w + scale - 0.5 * z * z + bucket.sum * by_trait - of_items);
        }
        let top = s.post.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mut sum = 0.0;
        for p in &mut s.post {
            *p = (*p - top).exp();
            sum += *p;
        }
        for p in &mut s.post {
            *p /= sum;
        }
        top + sum.ln()
    }

    /// The grid that has the mean and the standard deviation of the posterior it gives: as in the
    /// manual, the moments are updated "starting with a zero mean and unit variance" of the
    /// standardized trait. `None` where the likelihood is not finite.
    fn settle(&self, bucket: &Bucket, b: &[f64], s: &mut Scratch) -> Option<(f64, Posterior)> {
        let mut at = FIRST_GRID;
        for pass in 0..ALL_PASSES {
            let ll = self.weigh(bucket, b, at, s);
            let mut next = s.moments(at);
            if !(ll.is_finite() && next.sd.is_finite()) {
                return None;
            }
            let change = (next.mean - at.mean).abs().max((next.sd - at.sd).abs());
            if change <= SETTLED * at.sd {
                return Some((ll, at));
            }
            if pass >= WHOLE_PASSES {
                let part = 1.0 / (pass - WHOLE_PASSES + 2) as f64;
                next.mean = at.mean + part * (next.mean - at.mean);
                next.sd = at.sd + part * (next.sd - at.sd);
            }
            at = next;
        }
        let ll = self.weigh(bucket, b, at, s);
        ll.is_finite().then_some((ll, at))
    }

    /// The log likelihood that the answers add by themselves.
    fn of_intercepts(&self, b: &[f64]) -> f64 {
        self.ones.iter().zip(&b[1..]).map(|(n, c)| n * c).sum()
    }

    /// Means and standard deviations of the trait, given the answers of each bucket.
    ///
    /// Black-box Stata 19.5: `predict` moves the grids of all persons of a group together, and stops
    /// at the first pass that changes their log likelihood by less than [`PREDICTED`]. With few
    /// points the numbers then differ from those of settled grids in the seventh digit.
    pub(super) fn posteriors(&self, b: &[f64]) -> Option<Vec<Posterior>> {
        if !self.is_possible(b) {
            return None;
        }
        let of_trait = |(bucket, at): (&Bucket, Posterior)| {
            let (mean, sd) = self.mean_and_sd(bucket.group, b);
            Posterior {
                mean: mean + sd * at.mean,
                sd: sd * at.sd,
            }
        };
        let mut grids = vec![FIRST_GRID; self.buckets.len()];
        let mut before = f64::INFINITY;
        for _ in 0..MOST_PASSES {
            let (mut ll, mut next) = (self.of_intercepts(b), Vec::with_capacity(grids.len()));
            self.shares.for_each_group(
                |share| {
                    let mut s = Scratch::default();
                    let own = self.buckets[share.clone()].iter().zip(&grids[share]);
                    let own = own.map(|(bucket, &at)| {
                        let ll = bucket.persons * self.weigh(bucket, b, at, &mut s);
                        let moments = s.moments(at);
                        (ll.is_finite() && moments.sd.is_finite()).then_some((ll, moments))
                    });
                    own.collect::<Option<Vec<_>>>()
                },
                |group| {
                    for (own, moments) in group.into_iter().flatten() {
                        ll += own;
                        next.push(moments);
                    }
                },
            )?;
            grids = next;
            if (ll - before).abs() < PREDICTED * (ll.abs() + 1.0) {
                return Some(self.buckets.iter().zip(grids).map(of_trait).collect());
            }
            before = ll;
        }
        // Grids that go round in a circle.
        let mut s = Scratch::default();
        let all = self.buckets.iter().map(|bucket| {
            let (_, at) = self.settle(bucket, b, &mut s)?;
            Some(of_trait((bucket, s.moments(at))))
        });
        all.collect()
    }

    /// The log likelihood at the grids of the last derivatives.
    fn at_last_grids(&self, b: &[f64]) -> Option<f64> {
        if !self.is_possible(b) {
            return None;
        }
        let grids = self.grids.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ll = self.of_intercepts(b);
        self.shares.for_each_group(
            |share| {
                let mut s = Scratch::default();
                let own = self.buckets[share.clone()].iter().zip(grids.get(share)?);
                let lls =
                    own.map(|(bucket, &at)| bucket.persons * self.weigh(bucket, b, at, &mut s));
                Some(lls.sum::<f64>())
            },
            |group| group.iter().for_each(|one| ll += one),
        )?;
        Some(ll)
    }

    /// Log likelihood, gradient and observed information on the grids that `grid` chooses and fills,
    /// and these grids. `None` where a variance is not positive or the likelihood is not finite. The
    /// derivatives hold the grid (black-box Stata 19.5: so `e(V)` agrees to all digits at the same
    /// estimates).
    fn derivs_on(
        &self,
        b: &[f64],
        grid: impl Fn(&Bucket, &mut Scratch) -> Option<(f64, Posterior)> + Sync,
    ) -> Option<(MlDerivs, Vec<Posterior>)> {
        if !self.is_possible(b) {
            return None;
        }
        let k = self.dim;
        let mut all = MlDerivs {
            ll: self.of_intercepts(b),
            grad: vec![0.0; k],
            neg_h: vec![0.0; k * k],
        };
        all.grad[1..=self.items].copy_from_slice(&self.ones);
        let mut grids = Vec::with_capacity(self.buckets.len());
        self.shares.for_each_group(
            |share| {
                let mut s = Scratch::default();
                let mut sums = Sums {
                    ll: 0.0,
                    grad: vec![0.0; k],
                    neg_h: vec![0.0; k * k],
                    grids: Vec::with_capacity(share.len()),
                };
                for bucket in &self.buckets[share] {
                    let (ll, at) = grid(bucket, &mut s)?;
                    sums.grids.push(at);
                    sums.ll += bucket.persons * ll;
                    self.add_derivs(bucket, b, &mut s, &mut sums);
                }
                Some(sums)
            },
            |group| {
                let add = |all: &mut [f64], own: &[f64]| {
                    all.iter_mut().zip(own).for_each(|(a, v)| *a += v);
                };
                for own in group {
                    all.ll += own.ll;
                    add(&mut all.grad, &own.grad);
                    add(&mut all.neg_h, &own.neg_h);
                    grids.extend(own.grids);
                }
            },
        )?;
        for row in 0..k {
            for col in 0..row {
                all.neg_h[row * k + col] = all.neg_h[col * k + row];
            }
        }
        Some((all, grids))
    }

    /// Adds the derivatives of a bucket at the grid in `s`: for `l = ln sum_q exp(t_q)` the gradient
    /// is the posterior mean of `t'`, and the information that of `-t''` less the posterior variance
    /// of `t'`. Only the upper triangle is complete.
    fn add_derivs(&self, bucket: &Bucket, b: &[f64], s: &mut Scratch, sums: &mut Sums) {
        let set = &self.sets[bucket.set];
        let (mean, sd) = self.mean_and_sd(bucket.group, b);
        let a = b[SLOPE];
        s.places.clear();
        s.places.push(SLOPE);
        s.places.extend(set.iter().map(|i| 1 + i));
        let latent = s.places.len();
        if let Some(at) = self.latent(bucket.group) {
            s.places.extend([at, at + 1]);
        }
        let width = s.places.len();
        s.dev.clear();
        s.dev.resize(width * self.nodes.len(), 0.0);
        s.neg_h.clear();
        s.neg_h.resize(width * width, 0.0);
        for ((dev, z), p) in s.dev.chunks_exact_mut(width).zip(&s.z).zip(&s.post) {
            let theta = mean + sd * z;
            // The derivatives of the trait in the mean and the variance of the group.
            let of_group = [1.0, z / (2.0 * sd)];
            // The answers less their expectation, and the variance of their sum.
            let (mut rest, mut variance) = (bucket.sum, 0.0);
            for (j, i) in (1..).zip(set) {
                let (no, yes) = chances(a * theta + b[1 + i]);
                let own = no * yes;
                dev[j] = -yes;
                rest -= yes;
                variance += own;
                s.neg_h[j] += p * theta * own;
                s.neg_h[j * width + j] += p * own;
                for (at, by) in (latent..width).zip(of_group) {
                    s.neg_h[j * width + at] += p * a * own * by;
                }
            }
            dev[0] = theta * rest;
            s.neg_h[0] += p * theta * theta * variance;
            for (at, by) in (latent..width).zip(of_group) {
                dev[at] = a * rest * by;
                s.neg_h[at] += p * (a * theta * variance - rest) * by;
                for (other, by_other) in (at..width).zip(&of_group[at - latent..]) {
                    s.neg_h[at * width + other] += p * a * a * variance * by * by_other;
                }
            }
            if latent < width {
                // The trait is not linear in the variance.
                let at = latent + 1;
                s.neg_h[at * width + at] += p * a * rest * z / (4.0 * sd * sd * sd);
            }
        }
        s.mean.clear();
        s.mean.resize(width, 0.0);
        for (dev, p) in s.dev.chunks_exact(width).zip(&s.post) {
            s.mean.iter_mut().zip(dev).for_each(|(m, d)| *m += p * d);
        }
        for (dev, p) in s.dev.chunks_exact_mut(width).zip(&s.post) {
            dev.iter_mut().zip(&s.mean).for_each(|(d, m)| *d -= m);
            for (i, di) in dev.iter().enumerate() {
                let row = &mut s.neg_h[i * width + i..(i + 1) * width];
                let by = p * di;
                row.iter_mut()
                    .zip(&dev[i..])
                    .for_each(|(h, dj)| *h -= by * dj);
            }
        }
        // The places ascend, so the upper triangle stays one.
        for (i, (&row, m)) in s.places.iter().zip(&s.mean).enumerate() {
            sums.grad[row] += bucket.persons * m;
            let own = &s.neg_h[i * width + i..(i + 1) * width];
            for (&col, h) in s.places[i..].iter().zip(own) {
                sums.neg_h[row * self.dim + col] += bucket.persons * h;
            }
        }
    }
}

impl MlProblem for Kernel {
    fn dim(&self) -> usize {
        self.dim
    }

    /// Black-box Stata 19.5 (`e(ilog)` with 7 points): a step is chosen with the grids where it
    /// starts.
    fn loglik(&self, b: &[f64]) -> f64 {
        self.at_last_grids(b).unwrap_or(f64::NEG_INFINITY)
    }

    fn derivs(&self, b: &[f64]) -> MlDerivs {
        let Some((all, grids)) = self.derivs_on(b, |bucket, s| self.settle(bucket, b, s)) else {
            return MlDerivs {
                ll: f64::NEG_INFINITY,
                grad: vec![f64::NAN; self.dim],
                neg_h: vec![f64::NAN; self.dim * self.dim],
            };
        };
        *self.grids.lock().unwrap_or_else(PoisonError::into_inner) = grids;
        all
    }
}

impl Scratch {
    /// Mean and standard deviation of the posterior on the grid `at`.
    fn moments(&self, at: Posterior) -> Posterior {
        let on_grid = || self.post.iter().zip(&self.z);
        let mean: f64 = on_grid().map(|(p, t)| p * t).sum();
        let variance: f64 = on_grid().map(|(p, t)| p * (t - mean) * (t - mean)).sum();
        let sd = variance.sqrt();
        Posterior {
            mean,
            // And not the larger one of both, which would hide what is not a number.
            sd: if sd < LEAST_SHRINK * at.sd {
                LEAST_SHRINK * at.sd
            } else {
                sd
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three items in two groups. Some answers are missing.
    fn kernel(points: usize, threads: usize, persons: usize) -> Kernel {
        let answers: Vec<Vec<Option<bool>>> = (0..persons)
            .map(|i| {
                let answer = |k: usize| Some((i / k) % 2 == 1).filter(|_| i % 7 != k);
                vec![answer(1), answer(2), answer(4)]
            })
            .collect();
        let rows = answers.iter().enumerate();
        let rows = rows.map(|(i, own)| (usize::from(i % 3 == 0), &own[..]));
        Kernel::new(3, 2, rows, points, threads)
    }

    const AT: [f64; 6] = [1.3, 0.4, -0.7, 0.2, 0.25, 1.4];

    /// The derivatives are those of the likelihood on grids that stay where they are.
    #[test]
    fn derivatives_are_those_of_a_fixed_grid() {
        let kernel = kernel(7, 1, 200);
        let at = kernel.derivs(&AT);
        let plain = |b: &[f64]| {
            let all = kernel.derivs_on(b, |bucket, s| {
                Some((kernel.weigh(bucket, b, FIRST_GRID, s), FIRST_GRID))
            });
            all.unwrap().0
        };
        let (h, k) = (1e-5, AT.len());
        for i in 0..k {
            let moved = |by: f64| {
                let mut b = AT;
                b[i] += by;
                b
            };
            // With the grids of the call of `derivs` above.
            let slope = (kernel.loglik(&moved(h)) - kernel.loglik(&moved(-h))) / (2.0 * h);
            assert!((slope - at.grad[i]).abs() < 1e-5, "{i}: {slope}");
            let (up, down, here) = (plain(&moved(h)), plain(&moved(-h)), plain(&AT));
            for j in 0..k {
                let second = (down.grad[j] - up.grad[j]) / (2.0 * h);
                let own = here.neg_h[i * k + j];
                assert!((second - own).abs() < 1e-5, "{i} {j}: {second}, {own}");
            }
        }
    }

    #[test]
    fn threads_do_not_change_a_bit() {
        let bits = |threads: usize| {
            let kernel = kernel(50, threads, 5000);
            let at = kernel.derivs(&AT);
            let all = at.grad.iter().chain(&at.neg_h).chain([&at.ll]);
            let mut bits: Vec<u64> = all.map(|v| v.to_bits()).collect();
            let posteriors = kernel.posteriors(&AT).unwrap();
            bits.extend(posteriors.iter().map(|one| one.sd.to_bits()));
            bits
        };
        assert_eq!(bits(1), bits(4));
    }

    /// Where the posterior is much narrower than the first grid, one node has nearly all of it. The
    /// grid must not shrink to a point.
    #[test]
    fn steep_items_keep_a_grid() {
        let mut b = AT;
        b[SLOPE] = 60.0;
        let few = kernel(7, 1, 200).derivs(&b).ll;
        let many = kernel(61, 1, 200).derivs(&b).ll;
        assert!(few.is_finite() && many.is_finite());
        assert!((few - many).abs() < 0.02 * many.abs(), "{few} {many}");
    }

    /// Also where the grids go round in a circle there is an end.
    #[test]
    fn grids_in_a_circle_come_to_an_end() {
        for slope in [20.0, 100.0, 500.0] {
            let mut b = AT;
            b[SLOPE] = slope;
            for points in [2, 3, 7] {
                let kernel = kernel(points, 1, 200);
                assert!(kernel.derivs(&b).ll.is_finite(), "{slope} {points}");
                assert!(kernel.posteriors(&b).is_some(), "{slope} {points}");
            }
        }
    }
}
