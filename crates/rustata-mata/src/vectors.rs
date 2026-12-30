//! Loops over one or two vectors that the estimators of the kernel call very often.
//!
//! The browser build compiles this crate for speed and the kernel for size, so there each loop is a
//! function of this crate. Elsewhere it becomes part of the caller, which may be compiled for the
//! instruction set of the processor.

/// `sum(a b)`, in four sums that a processor adds up at once.
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
#[must_use]
pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<4>(), b.as_chunks::<4>());
    let mut sums = [0.0; 4];
    for (a, b) in a.iter().zip(b) {
        for lane in 0..4 {
            sums[lane] += a[lane] * b[lane];
        }
    }
    let rest: f64 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    (sums[0] + sums[1]) + (sums[2] + sums[3]) + rest
}

/// `sums[j] += f * x[j]`. Taking a table of dot products row by row with this adds the same terms in
/// the same order as one loop per dot product, so the bits are the same, but memory is read in order.
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
pub fn add_scaled(sums: &mut [f64], f: f64, x: &[f64]) {
    for (sum, x) in sums.iter_mut().zip(x) {
        *sum += f * x;
    }
}

/// `out[j] = a[j] * b[j]`
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
pub fn set_products(out: &mut Vec<f64>, a: &[f64], b: &[f64]) {
    out.clear();
    out.extend(a.iter().zip(b).map(|(a, b)| a * b));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_length_has_the_numbers_of_a_plain_loop() {
        // Whole numbers, so that every order of the terms gives the same sum.
        let number = |k: usize| ((k * 7919) % 101) as f64 - 50.0;
        for n in 0..20 {
            let a: Vec<f64> = (0..n).map(number).collect();
            let b: Vec<f64> = (0..n).map(|k| number(k + 40)).collect();
            let sum: f64 = (0..n).map(|k| a[k] * b[k]).sum();
            assert_eq!(dot(&a, &b), sum);

            let mut sums = a.clone();
            add_scaled(&mut sums, 3.0, &b);
            let mut products = vec![1.0; 3];
            set_products(&mut products, &a, &b);
            for k in 0..n {
                assert_eq!(sums[k], a[k] + 3.0 * b[k]);
                assert_eq!(products[k], a[k] * b[k]);
            }
            assert_eq!(products.len(), n);
        }
    }
}
