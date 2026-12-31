//! The order that `sort()` and `order()` give to equal rows.
//!
//! Neither Stata's `sort` nor the two functions are stable. They shuffle the rows with random
//! numbers of their own (`set sortseed`) and then run a quicksort, so that both decide which of two
//! equal rows comes first.
//!
//! Black-box Stata 19.5: the functions share the numbers and the shuffle with `sort`, but have
//! another quicksort. It was found from the orders of 875 matrices with up to 30,000 rows.

/// The random numbers of `sort`: a stream that only sorting moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortStream(u32);

impl Default for SortStream {
    fn default() -> Self {
        Self(Self::START)
    }
}

impl SortStream {
    /// The state of a new session.
    const START: u32 = 1001;
    const STEP: u32 = 68_969;
    /// States are below 2^31.
    const MASK: u32 = u32::MAX >> 1;

    /// `set sortseed number`; `None` where Stata refuses the number.
    #[must_use]
    pub fn from_seed(seed: f64) -> Option<Self> {
        let valid = (0.0..=f64::from(Self::MASK)).contains(&seed);
        valid.then(|| match seed as u32 {
            0 => Self::default(),
            seed => Self(seed),
        })
    }

    /// The stream with the state of a `c(sortseed)` code.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        let (seed, state) = code.split_once("XZA")?;
        let digits = !seed.is_empty() && seed.bytes().all(|b| b.is_ascii_digit());
        let hex = !state.is_empty() && state.bytes().all(|b| b.is_ascii_hexdigit());
        (digits && hex).then(|| Self::from_seed(seed.parse().ok()?))?
    }

    /// `c(sortseed)`.
    #[must_use]
    pub fn code(self) -> String {
        format!("{0}XZA{0:016x}", self.0)
    }

    /// One of the places `0..n`.
    #[inline]
    fn place(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(Self::STEP) & Self::MASK;
        let share = f64::from(self.0) / f64::from(Self::MASK - 1);
        ((share * (n - 1) as f64 + 0.5) as usize).min(n - 1)
    }

    /// The shuffle in front of a sort.
    pub fn shuffle<T: Copy>(&mut self, rows: &mut [T]) {
        let n = rows.len();
        // More rows than the first caches hold: the places are drawn ahead of the swaps, so that
        // the processor can fetch many rows at once.
        let ahead = if size_of_val(rows) < 1 << 18 { 1 } else { 256 };
        let mut places = [(0, 0); 256];
        let mut left = n;
        while left > 0 {
            let places = &mut places[..left.min(ahead)];
            for (a, b) in &mut *places {
                (*a, *b) = (self.place(n), self.place(n));
            }
            if ahead > 1 {
                for &(a, b) in &*places {
                    std::hint::black_box((rows[a], rows[b]));
                }
            }
            for &(a, b) in &*places {
                rows.swap(a, b);
            }
            left -= places.len();
        }
    }

    /// This place of a stream, moved as far as from the place `from` of the same stream to `to`.
    #[must_use]
    pub fn moved_as(self, from: Self, to: Self) -> Self {
        // Every step is a product modulo 2^31, and so are all steps together. The common power of
        // two is out of the way first: only odd numbers have an inverse.
        let twos = from.0.trailing_zeros();
        let (from, to) = (from.0 >> twos, to.0 >> twos);
        // Each round doubles the number of right bits; an odd number is its own inverse in three.
        let inverse = (0..4).fold(from, |inverse, _| {
            inverse.wrapping_mul(2u32.wrapping_sub(from.wrapping_mul(inverse)))
        });
        Self(self.0.wrapping_mul(inverse.wrapping_mul(to)) & Self::MASK)
    }

    /// As if `n` rows had been shuffled.
    pub fn skip_rows(&mut self, n: usize) {
        let (mut draws, mut step) = (2 * n as u64, Self::STEP);
        while draws > 0 {
            if draws % 2 == 1 {
                self.0 = self.0.wrapping_mul(step) & Self::MASK;
            }
            step = step.wrapping_mul(step);
            draws /= 2;
        }
    }
}

/// Puts equal rows in the order of Stata. `order` holds the rows sorted, equal ones as they were;
/// `group[place]` numbers the groups of equal rows from 0 on.
pub fn place_ties(order: &mut [usize], group: &[u32], mut stream: SortStream) {
    let mut keys = vec![0u32; order.len()];
    for (&row, &group) in order.iter().zip(group) {
        keys[row] = group;
    }
    let mut rows: Vec<(u32, usize)> = keys.into_iter().zip(0..).collect();
    stream.shuffle(&mut rows);
    quicksort(&mut rows);
    for (place, (_, row)) in order.iter_mut().zip(rows) {
        *place = row;
    }
}

/// Sorts by the first part. The last row is the pivot, and rows equal to it change sides.
fn quicksort(rows: &mut [(u32, usize)]) {
    let mut parts = vec![(0, rows.len())];
    while let Some((start, end)) = parts.pop() {
        if end - start < 2 {
            continue;
        }
        let part = &mut rows[start..end];
        let last = part.len() - 1;
        let pivot = part[last].0;
        let (mut i, mut j) = (0, last);
        loop {
            while part[i].0 < pivot {
                i += 1;
            }
            j -= 1;
            while j > 0 && pivot < part[j].0 {
                j -= 1;
            }
            if i >= j {
                break;
            }
            part.swap(i, j);
            i += 1;
        }
        part.swap(i, last);
        parts.push((start, start + i));
        parts.push((start + i + 1, end));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_moves_as_far_as_another() {
        for seed in [0.0, 1.0, 12.0, 48.0, 1_073_741_824.0, 2_147_483_647.0] {
            for steps in [0, 1, 2, 77, 100_000] {
                let from = SortStream::from_seed(seed).unwrap();
                let (mut to, mut far) = (from, from);
                to.skip_rows(steps);
                // Any place in the same stream.
                far.skip_rows(12_345);
                let mut expected = far;
                expected.skip_rows(steps);
                assert_eq!(far.moved_as(from, to), expected, "{seed} {steps}");
            }
        }
    }

    fn order(keys: &[u32], seed: f64) -> Vec<usize> {
        let mut order: Vec<usize> = (0..keys.len()).collect();
        order.sort_by_key(|&row| keys[row]);
        let mut group: Vec<u32> = keys.to_vec();
        group.sort_unstable();
        place_ties(&mut order, &group, SortStream::from_seed(seed).unwrap());
        order.iter().map(|row| row + 1).collect()
    }

    #[test]
    fn equal_rows_come_in_the_order_of_stata() {
        // `set sortseed 1001`, then `order(J(n, 1, 1), 1)`.
        assert_eq!(order(&[1; 2], 1001.0), [2, 1]);
        assert_eq!(order(&[1; 3], 1001.0), [1, 2, 3]);
        assert_eq!(order(&[1; 4], 1001.0), [3, 1, 2, 4]);
        assert_eq!(order(&[1; 7], 1001.0), [6, 4, 5, 1, 3, 2, 7]);
        assert_eq!(
            order(&[1; 12], 1002.0),
            [2, 9, 4, 3, 10, 12, 8, 6, 7, 5, 1, 11]
        );
        // `order((3\1\3\1\1\3), 1)`
        assert_eq!(order(&[3, 1, 3, 1, 1, 3], 777.0), [5, 2, 4, 3, 6, 1]);
        assert!(order(&[], 777.0).is_empty());
    }

    #[test]
    fn many_rows_are_shuffled_like_few() {
        let n = (1 << 22) + 3;
        let mut rows: Vec<u64> = (0..n as u64).collect();
        let (mut stream, mut one_by_one) = (SortStream(777), SortStream(777));
        stream.shuffle(&mut rows);
        let mut expected: Vec<u64> = (0..n as u64).collect();
        for _ in 0..n {
            let (a, b) = (one_by_one.place(n), one_by_one.place(n));
            expected.swap(a, b);
        }
        assert!(rows == expected);
        assert_eq!(stream, one_by_one);
    }

    #[test]
    fn skipped_rows_move_the_stream_like_a_shuffle() {
        for n in [0, 1, 2, 7, 1000] {
            let (mut shuffled, mut skipped) = (SortStream::default(), SortStream::default());
            shuffled.shuffle(&mut vec![0; n]);
            skipped.skip_rows(n);
            assert_eq!(shuffled, skipped);
        }
    }
}
