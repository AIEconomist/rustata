//! Log likelihoods of logit, probit and Poisson models for many observations at a time.
//!
//! Every result has the bits of the function for one observation (`ln_norm_cdf` and its relatives):
//! the same operations in the same order. The branches of those functions are computed side by side,
//! and each observation takes the result of its own.

use std::cell::RefCell;
use std::f64::consts::FRAC_1_SQRT_2;
use std::ops::{Add, Div, Mul, Sub};

use faer::traits::pulp::{Arch, Simd, WithSimd, bytemuck};
use rustata_mata::vmath;

use crate::estimation::heavy_math::{
    INV_SQRT_2PI, LN_SQRT_2PI, MILLS_FROM, Real, SQRT_PI_2, erf_small_parts, erfcx_far, erfcx_mid,
    ln_norm_cdf_inv_mills_and_deriv,
};

/// Observations at a time, so few that all buffers stay in the first cache. A multiple of 4.
pub(crate) const ROWS: usize = 128;

type Buffer = [f64; ROWS];

// Panels can be so small that clearing the buffers for each of them would take a good part of the
// time.
thread_local! {
    static BINARY_ROWS: RefCell<BinaryRows> = const { RefCell::new(BinaryRows::new()) };
    static ETA_ROWS: RefCell<EtaRows> = const { RefCell::new(EtaRows::new()) };
}

#[derive(Clone, Copy)]
pub(crate) enum Link {
    Logit,
    Probit,
}

/// The observations of a panel: 1 for a success and -1 for a failure, and the linear index without
/// the effect of the panel.
#[derive(Clone, Copy)]
pub(crate) struct PanelRows<'a> {
    pub(crate) link: Link,
    pub(crate) signs: &'a [f64],
    pub(crate) index: &'a [f64],
}

/// Buffers for [`ROWS`] observations.
pub(crate) struct BinaryRows {
    /// Index of a success.
    pub(crate) z: Buffer,
    /// Its log likelihood, with two derivatives.
    pub(crate) ll: Buffer,
    pub(crate) d1: Buffer,
    pub(crate) d2: Buffer,
    ratio: Buffer,
    pdf: Buffer,
    other: Buffer,
    /// The vectors with a lane that takes some branch.
    list: [u8; ROWS],
    other_list: [u8; ROWS],
}

impl PanelRows<'_> {
    /// Adds the log likelihood of the panel with each effect of `effects` to `sums`.
    pub(crate) fn add_lls(self, effects: &[f64], sums: &mut [f64]) {
        BINARY_ROWS.with_borrow_mut(|buffers| {
            Arch::new().dispatch(Effects::<false> {
                buffers,
                panel: self,
                effects,
                sums,
                derivs: [&mut [], &mut []],
            });
        });
    }

    /// [`Self::add_lls`], and the first two derivatives in the effect of each observation: those with
    /// the first effect, then those with the second one, and so on.
    pub(crate) fn add_lls_with_derivs(
        self,
        effects: &[f64],
        sums: &mut [f64],
        derivs: [&mut [f64]; 2],
    ) {
        BINARY_ROWS.with_borrow_mut(|buffers| {
            Arch::new().dispatch(Effects::<true> {
                buffers,
                panel: self,
                effects,
                sums,
                derivs,
            });
        });
    }

    /// Adds log likelihood and first derivative of the panel with one effect to the first two of
    /// `sums`, and takes the second derivative from the third.
    pub(crate) fn add_derivs(self, effect: f64, sums: &mut [f64; 3]) {
        BINARY_ROWS.with_borrow_mut(|buffers| {
            Arch::new().dispatch(OneEffect {
                buffers,
                panel: self,
                effect,
                sums,
            });
        });
    }
}

impl BinaryRows {
    const fn new() -> Self {
        Self {
            z: [0.0; ROWS],
            ll: [0.0; ROWS],
            d1: [0.0; ROWS],
            d2: [0.0; ROWS],
            ratio: [0.0; ROWS],
            pdf: [0.0; ROWS],
            other: [0.0; ROWS],
            list: [0; ROWS],
            other_list: [0; ROWS],
        }
    }

    /// Hands the buffers of this thread to `f`.
    pub(crate) fn with<T>(f: impl FnOnce(&mut Self) -> T) -> T {
        BINARY_ROWS.with_borrow_mut(f)
    }

    /// The first `n` results.
    #[inline(always)]
    pub(crate) fn compute<S: Simd, const DERIVS: bool>(&mut self, simd: S, link: Link, n: usize) {
        // Whole vectors only: the rest would take as long one by one.
        let filled = n.next_multiple_of(if S::F64_LANES > 4 { S::F64_LANES } else { 4 });
        self.z[n..filled].fill(1.0);
        match link {
            Link::Logit => logit::<DERIVS>(self, filled),
            Link::Probit => probit::<S, DERIVS>(simd, self, filled),
        }
    }
}

struct Effects<'a, const DERIVS: bool> {
    buffers: &'a mut BinaryRows,
    panel: PanelRows<'a>,
    effects: &'a [f64],
    sums: &'a mut [f64],
    derivs: [&'a mut [f64]; 2],
}

impl<const DERIVS: bool> WithSimd for Effects<'_, DERIVS> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let PanelRows { link, signs, index } = self.panel;
        let (buffers, rows, [d1, d2]) = (self.buffers, index.len(), self.derivs);
        let signs = &signs[..rows];
        let blocks = self.effects.chunks(ROWS).zip(self.sums.chunks_mut(ROWS));
        for (first, (effects, sums)) in blocks.enumerate() {
            let wide = effects.len();
            let at_a_time = ROWS / wide;
            for start in (0..rows).step_by(at_a_time) {
                let own = start..rows.min(start + at_a_time);
                let n = own.len() * wide;
                for (z, i) in buffers.z.chunks_exact_mut(wide).zip(own.clone()) {
                    let (sign, index) = (signs[i], index[i]);
                    for (z, effect) in z.iter_mut().zip(effects) {
                        *z = sign * (index + effect);
                    }
                }
                buffers.compute::<S, DERIVS>(simd, link, n);
                for lls in buffers.ll[..n].chunks_exact(wide) {
                    for (sum, ll) in sums.iter_mut().zip(lls) {
                        *sum += ll;
                    }
                }
                if DERIVS {
                    let found = buffers.d1.chunks_exact(wide);
                    let found = found.zip(buffers.d2.chunks_exact(wide)).zip(own);
                    for ((found_1, found_2), i) in found {
                        for (j, (v1, v2)) in found_1.iter().zip(found_2).enumerate() {
                            let at = (first * ROWS + j) * rows + i;
                            d1[at] = signs[i] * v1;
                            d2[at] = *v2;
                        }
                    }
                }
            }
        }
    }
}

struct OneEffect<'a> {
    buffers: &'a mut BinaryRows,
    panel: PanelRows<'a>,
    effect: f64,
    sums: &'a mut [f64; 3],
}

impl WithSimd for OneEffect<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let PanelRows { link, signs, index } = self.panel;
        let (buffers, [ll, d1, minus_d2]) = (self.buffers, self.sums);
        for (signs, index) in signs.chunks(ROWS).zip(index.chunks(ROWS)) {
            let n = index.len();
            for ((z, sign), index) in buffers.z.iter_mut().zip(signs).zip(index) {
                *z = sign * (index + self.effect);
            }
            buffers.compute::<S, true>(simd, link, n);
            for (i, sign) in signs.iter().enumerate() {
                *ll += buffers.ll[i];
                *d1 += sign * buffers.d1[i];
                *minus_d2 -= buffers.d2[i];
            }
        }
    }
}

/// `ln(1 / (1 + exp(-z)))`.
#[inline(always)]
fn logit<const DERIVS: bool>(rows: &mut BinaryRows, n: usize) {
    let (z, ll) = (&rows.z[..n], &mut rows.ll[..n]);
    let (d1, d2, exps) = (&mut rows.d1[..n], &mut rows.d2[..n], &mut rows.pdf[..n]);
    for i in 0..n {
        exps[i] = -z[i].abs();
    }
    vmath::exp(exps);
    ll.copy_from_slice(exps);
    vmath::ln_1p(ll);
    if DERIVS {
        for i in 0..n {
            // The probability of the other outcome.
            let other = if z[i] >= 0.0 { exps[i] } else { 1.0 } / (1.0 + exps[i]);
            d1[i] = other;
            d2[i] = -(1.0 - other) * other;
        }
    }
    for i in 0..n {
        ll[i] = if z[i] >= 0.0 { -ll[i] } else { z[i] - ll[i] };
    }
}

/// The numbers in the lanes of a vector, with the operations of one number.
#[derive(Clone, Copy)]
struct Lanes<S: Simd> {
    simd: S,
    v: S::f64s,
}

macro_rules! lane_operator {
    ($trait:ident, $name:ident, $lanes:ident) => {
        impl<S: Simd> $trait for Lanes<S> {
            type Output = Self;
            #[inline(always)]
            fn $name(self, other: Self) -> Self {
                let v = self.simd.$lanes(self.v, other.v);
                Self { v, ..self }
            }
        }
        impl<S: Simd> $trait<f64> for Lanes<S> {
            type Output = Self;
            #[inline(always)]
            fn $name(self, other: f64) -> Self {
                $trait::$name(self, self.like(other))
            }
        }
    };
}
lane_operator!(Add, add, add_f64s);
lane_operator!(Sub, sub, sub_f64s);
lane_operator!(Mul, mul, mul_f64s);
lane_operator!(Div, div, div_f64s);

impl<S: Simd> Real for Lanes<S> {
    #[inline(always)]
    fn like(self, value: f64) -> Self {
        let v = self.simd.splat_f64s(value);
        Self { v, ..self }
    }
}

impl<S: Simd> Lanes<S> {
    #[inline(always)]
    fn abs(self) -> Self {
        let v = self.simd.abs_f64s(self.v);
        Self { v, ..self }
    }
    #[inline(always)]
    fn negate(self) -> Self {
        let v = self.simd.neg_f64s(self.v);
        Self { v, ..self }
    }
    #[inline(always)]
    fn below(self, other: Self) -> S::m64s {
        self.simd.less_than_f64s(self.v, other.v)
    }
    #[inline(always)]
    fn at_most(self, other: Self) -> S::m64s {
        self.simd.less_than_or_equal_f64s(self.v, other.v)
    }
    /// `self` where `mask` is set, else `other`.
    #[inline(always)]
    fn only(self, mask: S::m64s, other: Self) -> Self {
        let v = self.simd.select_f64s(mask, self.v, other.v);
        Self { v, ..self }
    }
    /// The whole part of numbers from 0 to 2^51.
    #[inline(always)]
    fn whole(self) -> Self {
        const ONES: f64 = 4_503_599_627_370_496.0; // 2^52
        let near = (self + ONES) - ONES;
        (near - 1.0).only(self.below(near), near)
    }
}

/// Whether a lane is set.
#[inline(always)]
fn any<S: Simd>(simd: S, mask: S::m64s) -> bool {
    let flags = simd.select_f64s(mask, simd.splat_f64s(1.0), simd.splat_f64s(0.0));
    let flags: &[u64] = bytemuck::cast_slice(std::slice::from_ref(&flags));
    flags.iter().fold(0, |sum, flag| sum | flag) != 0
}

/// `ln_norm_cdf(z)`. Neighbours are often close to each other: the points of one observation. So a
/// branch that no lane of a vector takes is left out, and what the others need goes into a list.
#[inline(always)]
fn probit<S: Simd, const DERIVS: bool>(simd: S, rows: &mut BinaryRows, n: usize) {
    let any = |mask| any(simd, mask);
    let lanes = |v| Lanes { simd, v };
    let all = |v| lanes(simd.splat_f64s(v));
    let zs = S::as_simd_f64s(&rows.z[..n]).0;
    let ratios = S::as_mut_simd_f64s(&mut rows.ratio[..n]).0;
    let (list, others) = (&mut rows.list, &mut rows.other_list);

    // The ratio is Phi(z) for an index near zero, and the Mills ratio of |z| for all others.
    let (mut special, mut split) = (false, 0);
    let pdfs = S::as_mut_simd_f64s(&mut rows.pdf[..n]).0;
    let rests = S::as_mut_simd_f64s(&mut rows.other[..n]).0;
    for (g, z) in zs.iter().enumerate() {
        let z = lanes(*z);
        let (a, x) = (z.abs(), z.abs() * FRAC_1_SQRT_2);
        let near = a.at_most(all(MILLS_FROM));
        let far = all(4.0).below(x);
        let (mut num, mut den) = (x, all(1.0));
        if any(simd.not_m64s(simd.or_m64s(near, far))) {
            (num, den) = erfcx_mid(x);
        }
        if any(near) {
            let (small, small_by) = erf_small_parts(z * FRAC_1_SQRT_2);
            (num, den) = (small.only(near, num), small_by.only(near, den));
        }
        let quotient = num / den;
        let mut ratio = ((quotient + 1.0) * 0.5).only(near, quotient * SQRT_PI_2);
        if any(far) {
            ratio = (erfcx_far(x) * SQRT_PI_2).only(far, ratio);
        }
        ratios[g] = ratio.v;

        // Nobody asks for the density of an index far below zero.
        let usual = simd.and_m64s(all(f64::MIN).at_most(z), z.at_most(all(38.5)));
        let wanted = simd.and_m64s(all(-MILLS_FROM).at_most(z), usual);
        let mut exponent = (a * -0.5 * a).only(wanted, all(0.0));
        let in_two = simd.and_m64s(all(6.0).below(z), usual);
        if any(in_two) {
            let head = (a * 16.0).whole() * (1.0 / 16.0);
            exponent = (head * -0.5 * head).only(in_two, exponent);
            let rest = (a - head) * -0.5 * (a + head);
            rests[split] = rest.only(in_two, all(0.0)).v;
            list[split] = g as u8;
            split += 1;
        }
        pdfs[g] = exponent.v;
        special |= any(simd.not_m64s(usual));
    }
    vmath::exp(&mut rows.pdf[..n]);
    vmath::exp(&mut rows.other[..split * S::F64_LANES]);
    let pdfs = S::as_mut_simd_f64s(&mut rows.pdf[..n]).0;
    let rests = S::as_simd_f64s(&rows.other[..n]).0;
    for (g, rest) in list[..split].iter().zip(rests) {
        let pdf = &mut pdfs[usize::from(*g)];
        *pdf = simd.mul_f64s(*pdf, *rest);
    }

    // An index above 1.5 takes `ln_1p`, all others `ln`.
    let (mut high, mut low) = (0, 0);
    let tails = S::as_mut_simd_f64s(&mut rows.other[..n]).0;
    let probs = S::as_mut_simd_f64s(&mut rows.ll[..n]).0;
    let d1 = S::as_mut_simd_f64s(&mut rows.d1[..n]).0;
    let d2 = S::as_mut_simd_f64s(&mut rows.d2[..n]).0;
    for (g, z) in zs.iter().enumerate() {
        let (z, ratio) = (lanes(*z), lanes(ratios[g]));
        let pdf = lanes(pdfs[g]) * INV_SQRT_2PI;
        let tail = pdf * ratio;
        let near = z.abs().at_most(all(MILLS_FROM));
        let is_low = z.below(all(-MILLS_FROM));
        let p = ratio.only(near, all(1.0) - tail);
        let p = ratio.only(is_low, p);
        if DERIVS {
            let lam = all(1.0).only(is_low, pdf) / p;
            let mut slope = lam.negate() * (z + lam);
            let very_low = z.below(all(-20.0));
            if any(very_low) {
                let u = all(1.0) / (z * z);
                let limit = [518.0, 50.0, 6.0, 1.0, 1.0]
                    .into_iter()
                    .fold(all(6354.0), |sum, term| all(term) - u * sum);
                slope = limit.negate().only(very_low, slope);
            }
            (d1[g], d2[g]) = (lam.v, slope.v);
        }
        let above = all(1.5).below(z);
        if any(above) {
            tails[high] = tail.negate().only(above, all(0.0)).v;
            list[high] = g as u8;
            high += 1;
        }
        if any(simd.not_m64s(above)) {
            probs[low] = all(2.0).only(above, p).v;
            others[low] = g as u8;
            low += 1;
        }
    }
    vmath::ln_1p(&mut rows.other[..high * S::F64_LANES]);
    vmath::ln(&mut rows.ll[..low * S::F64_LANES]);
    let logs = ratios;
    for (g, log) in others[..low].iter().zip(S::as_simd_f64s(&rows.ll[..n]).0) {
        logs[usize::from(*g)] = *log;
    }
    for (g, log) in list[..high].iter().zip(S::as_simd_f64s(&rows.other[..n]).0) {
        let g = usize::from(*g);
        let above = all(1.5).below(lanes(zs[g]));
        logs[g] = lanes(*log).only(above, lanes(logs[g])).v;
    }
    let lls = S::as_mut_simd_f64s(&mut rows.ll[..n]).0;
    for ((ll, log), z) in lls.iter_mut().zip(logs).zip(zs) {
        let (z, log) = (lanes(*z), lanes(*log));
        let is_low = z.below(all(-MILLS_FROM));
        *ll = (z * -0.5 * z - LN_SQRT_2PI + log).only(is_low, log).v;
    }
    if special {
        for i in 0..n {
            let z = rows.z[i];
            if !(f64::MIN..=38.5).contains(&z) {
                (rows.ll[i], rows.d1[i], rows.d2[i]) = ln_norm_cdf_inv_mills_and_deriv(z);
            }
        }
    }
}

/// Buffers for [`ROWS`] observations of a mixed-effects logit or Poisson model.
pub(crate) struct EtaRows {
    /// Outcome and linear predictor.
    pub(crate) y: Buffer,
    pub(crate) eta: Buffer,
    /// The part of a Poisson log likelihood that does not change, `ln(y!)`.
    pub(crate) ln_factorial: Buffer,
    /// The log likelihood, with two derivatives by `eta`.
    pub(crate) ll: Buffer,
    pub(crate) d1: Buffer,
    pub(crate) d2: Buffer,
    exps: Buffer,
}

impl EtaRows {
    /// The buffers of this thread.
    pub(crate) fn with<T>(f: impl FnOnce(&mut Self) -> T) -> T {
        ETA_ROWS.with_borrow_mut(f)
    }

    const fn new() -> Self {
        Self {
            y: [0.0; ROWS],
            eta: [0.0; ROWS],
            ln_factorial: [0.0; ROWS],
            ll: [0.0; ROWS],
            d1: [0.0; ROWS],
            d2: [0.0; ROWS],
            exps: [0.0; ROWS],
        }
    }

    /// The first `n` results, of a Poisson model if `counts`.
    pub(crate) fn compute(&mut self, counts: bool, n: usize) {
        // Whole vectors only: the rest would take as long one by one.
        let filled = n.next_multiple_of(4);
        self.eta[n..filled].fill(1.0);
        Arch::new().dispatch(Etas(self, counts, filled));
    }
}

struct Etas<'a>(&'a mut EtaRows, bool, usize);

/// `WithSimd` only selects the instruction set that everything inlined here is compiled for.
impl WithSimd for Etas<'_> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, _simd: S) {
        let Self(rows, counts, n) = self;
        let (y, eta) = (&rows.y[..n], &rows.eta[..n]);
        let (d1, d2) = (&mut rows.d1[..n], &mut rows.d2[..n]);
        let (ll, exps) = (&mut rows.ll[..n], &mut rows.exps[..n]);
        if counts {
            for i in 0..n {
                exps[i] = eta[i].clamp(-30.0, 30.0);
            }
            vmath::exp(exps);
            let ln_factorial = &rows.ln_factorial[..n];
            for i in 0..n {
                let mu = exps[i];
                ll[i] = y[i] * eta[i].clamp(-30.0, 30.0) - mu - ln_factorial[i];
                d1[i] = y[i] - mu;
                d2[i] = if eta[i].abs() < 30.0 { -mu } else { 0.0 };
            }
            return;
        }
        for i in 0..n {
            exps[i] = -eta[i].abs();
        }
        vmath::exp(exps);
        ll.copy_from_slice(exps);
        vmath::ln_1p(ll);
        for i in 0..n {
            let above = eta[i] >= 0.0;
            // The probabilities of the outcome that `eta` speaks for, and of the other one.
            let likely = 1.0 / (1.0 + exps[i]);
            let unlikely = exps[i] * likely;
            let (one, zero) = if above {
                (likely, unlikely)
            } else {
                (unlikely, likely)
            };
            let line = y[i] * eta[i];
            ll[i] = if above { line - eta[i] } else { line } - ll[i];
            d1[i] = y[i] - one;
            d2[i] = -one * zero;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimation::heavy_math::{ln_norm_cdf, ln_norm_cdf_and_inv_mills};

    /// Indices of all sizes, and those where a formula ends.
    fn indices(n: usize) -> Vec<f64> {
        const ENDS: [f64; 14] = [
            0.0,
            -0.0,
            MILLS_FROM,
            1.5,
            6.0,
            20.0,
            30.0,
            38.5,
            5.656_854_249_492_381,
            1e-300,
            1e200,
            710.0,
            f64::INFINITY,
            f64::NAN,
        ];
        let mut state = 9_u64;
        let mut next = || {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(11);
            state >> 33
        };
        (0..n)
            .map(|_| {
                let sign = if next() % 2 == 0 { 1.0 } else { -1.0 };
                let end = ENDS[next() as usize % ENDS.len()];
                let unit = next() as f64 / 2f64.powi(31);
                sign * match next() % 12 {
                    0 => end,
                    1 => f64::from_bits(end.to_bits() ^ 1),
                    2 => 60.0 * unit,
                    3 => 1e-6 * unit,
                    _ => 4.0 * unit,
                }
            })
            .collect()
    }

    /// Where a result is not a number, its bits say nothing.
    fn bits(v: f64) -> u64 {
        if v.is_nan() { 0 } else { v.to_bits() }
    }

    fn one(link: Link, z: f64) -> (f64, f64, f64) {
        match link {
            Link::Probit => ln_norm_cdf_inv_mills_and_deriv(z),
            Link::Logit => {
                let (ll, other) = if z >= 0.0 {
                    let e = (-z).exp();
                    (-e.ln_1p(), e / (1.0 + e))
                } else {
                    let e = z.exp();
                    (z - e.ln_1p(), 1.0 / (1.0 + e))
                };
                (ll, other, -(1.0 - other) * other)
            }
        }
    }

    #[test]
    fn every_observation_has_the_bits_of_its_own_function() {
        for z in indices(20_000) {
            // Three functions share the parts of `ln Phi`.
            let (ll, lam, _) = ln_norm_cdf_inv_mills_and_deriv(z);
            assert_eq!(bits(ln_norm_cdf(z)), bits(ll), "{z}");
            let both = ln_norm_cdf_and_inv_mills(z);
            assert_eq!([bits(both.0), bits(both.1)], [bits(ll), bits(lam)], "{z}");
        }
        for link in [Link::Logit, Link::Probit] {
            for (rows, nodes) in [
                (1, 1),
                (3, 7),
                (10, 12),
                (130, 1),
                (200, 5),
                (2, 150),
                (900, 12),
            ] {
                let index = indices(rows);
                // The first effect leaves the ends where they are.
                let effects: Vec<f64> = [0.0]
                    .into_iter()
                    .chain(indices(nodes + 90))
                    .filter(|v| v.abs() < 5.0)
                    .take(nodes)
                    .collect();
                let signs: Vec<f64> = (0..rows).map(|i| [1.0, -1.0][i * i % 3 % 2]).collect();
                let panel = PanelRows {
                    link,
                    signs: &signs,
                    index: &index,
                };
                let mut lls = vec![0.25; nodes];
                panel.add_lls(&effects, &mut lls);
                let mut sums = vec![0.25; nodes];
                let (mut d1, mut d2) = (vec![0.0; nodes * rows], vec![0.0; nodes * rows]);
                panel.add_lls_with_derivs(&effects, &mut sums, [&mut d1, &mut d2]);
                for (j, &effect) in effects.iter().enumerate() {
                    let mut at_once = [0.25, 0.5, 0.75];
                    panel.add_derivs(effect, &mut at_once);
                    let mut plain = [0.25, 0.5, 0.75];
                    for i in 0..rows {
                        let (ll, first, second) = one(link, signs[i] * (index[i] + effect));
                        plain[0] += ll;
                        plain[1] += signs[i] * first;
                        plain[2] -= second;
                        assert_eq!(bits(d1[j * rows + i]), bits(signs[i] * first));
                        assert_eq!(bits(d2[j * rows + i]), bits(second));
                    }
                    assert_eq!(at_once.map(bits), plain.map(bits));
                    assert_eq!([lls[j], sums[j]].map(bits), [bits(plain[0]); 2]);
                }
            }
        }
    }

    #[test]
    fn mixed_effects_rows_have_the_bits_of_the_plain_formulas() {
        let etas = indices(6_000);
        for (part, etas) in etas.chunks(97).enumerate() {
            for counts in [false, true] {
                EtaRows::with(|rows| {
                    for (j, &eta) in etas.iter().enumerate() {
                        rows.eta[j] = eta;
                        rows.y[j] = ((part + j) % if counts { 7 } else { 2 }) as f64;
                        rows.ln_factorial[j] = 0.3 * j as f64;
                    }
                    rows.compute(counts, etas.len());
                    for (j, &eta) in etas.iter().enumerate() {
                        let y = rows.y[j];
                        let plain = if counts {
                            let mu = eta.clamp(-30.0, 30.0).exp();
                            [
                                y * eta.clamp(-30.0, 30.0) - mu - rows.ln_factorial[j],
                                y - mu,
                                if eta.abs() < 30.0 { -mu } else { 0.0 },
                            ]
                        } else if eta >= 0.0 {
                            let e = (-eta).exp();
                            let p = 1.0 / (1.0 + e);
                            [y * eta - eta - e.ln_1p(), y - p, -p * (e * p)]
                        } else {
                            let e = eta.exp();
                            let p = e * (1.0 / (1.0 + e));
                            [y * eta - e.ln_1p(), y - p, -p * (1.0 / (1.0 + e))]
                        };
                        let found = [rows.ll[j], rows.d1[j], rows.d2[j]];
                        assert_eq!(found.map(bits), plain.map(bits), "{eta}, {counts}");
                    }
                });
            }
        }
    }
}
