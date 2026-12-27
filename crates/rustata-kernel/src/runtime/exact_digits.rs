//! The first digits of a double in exact integer arithmetic.

/// `a > 0` rounded to 19 significant digits, ties to even: the digits as one number, and the power
/// of ten of the first one. `None` for numbers below about 1e-23 and from 2^63.
///
/// Nothing is estimated: the fraction of `a` is a multiple of 2^-128, and so is what remains of it
/// when its next digits are taken off.
pub(crate) fn nineteen_digits(a: f64) -> Option<(u64, i32)> {
    const HALF: u128 = 1 << 127;
    let bits = a.to_bits();
    let mantissa = (bits & ((1 << 52) - 1)) | (1 << 52);
    // a = mantissa × 2^shift = number + fraction / 2^128
    let shift = (bits >> 52) as i32 - 1075;
    let (mut number, mut fraction) = match shift {
        0..=10 => (mantissa << shift, 0),
        -128..=-1 => (
            mantissa.checked_shr(shift.unsigned_abs()).unwrap_or(0),
            u128::from(mantissa) << (128 + shift),
        ),
        _ => return None,
    };
    let mut exp = 18;
    loop {
        // The next digits, as many as `number` has room for.
        let missing = 19 - number.checked_ilog10().map_or(0, |log| log + 1);
        if missing == 0 {
            break;
        }
        let scale = 10_u64.pow(missing);
        let low = u128::from(fraction as u64) * u128::from(scale);
        let high = (fraction >> 64) * u128::from(scale) + (low >> 64);
        number = number * scale + (high >> 64) as u64;
        fraction = (high << 64) | u128::from(low as u64);
        exp -= missing as i32;
    }
    // This stays below 10^19: no double is that close to the next power of ten (see the tests).
    number += u64::from(fraction > HALF || (fraction == HALF && number % 2 == 1));
    Some((number, exp))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_same_as_library(a: f64) {
        if let Some((number, exp)) = nineteen_digits(a) {
            let digits = number.to_string();
            let text = format!("{}.{}e{exp}", &digits[..1], &digits[1..]);
            assert_eq!(text, format!("{a:.18e}"));
        }
    }

    #[test]
    fn neighbours_of_powers_of_ten_keep_nineteen_digits() {
        for power in -30..=30 {
            let ten: f64 = format!("1e{power}").parse().unwrap();
            for a in [
                ten.next_down().next_down(),
                ten.next_down(),
                ten,
                ten.next_up(),
            ] {
                assert_same_as_library(a);
            }
        }
    }

    #[test]
    fn nineteen_digits_are_those_of_the_library() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = move |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((u128::from(state) * u128::from(below)) >> 64) as u64
        };
        let tails = ["", "5", "49999999999", "999999999999"];
        for i in 0..200_000 {
            let (first, tail) = (1 + random(999_999_999), tails[random(4) as usize]);
            let text = format!("{first}{tail}e{}", random(44) as i32 - 34);
            let near: f64 = text.parse().unwrap();
            let a = match i % 4 {
                // any positive number, a decimal, its neighbours, and a binary fraction (exact ties)
                0 => f64::from_bits(1 + random((0x7ff << 52) - 1)),
                1 => near,
                2 => f64::from_bits(near.to_bits() - 2 + random(5)),
                _ => (random(1 << 53) | 1) as f64 / (1_u64 << random(60)) as f64,
            };
            assert_same_as_library(a);
        }
    }

    #[test]
    fn ordinary_numbers_do_not_need_the_library() {
        for i in 1..50_000 {
            let i = f64::from(i);
            let (money, small) = (i / 100.0, i.sqrt() / 1e6);
            for a in [money, i / 7.0, i.powi(3) * 1.1, small, (-i / 1000.0).exp()] {
                assert!(nineteen_digits(a).is_some(), "{a:?}");
            }
        }
    }
}
