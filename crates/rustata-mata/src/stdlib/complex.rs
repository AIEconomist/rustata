//! Functions of complex numbers.
//!
//! Most built-ins take only reals and refuse a complex argument with a type error. [`instead_of`] then
//! gives the result of the functions that take complex numbers too.

use std::f64::consts::{FRAC_PI_2, LN_10};

use super::*;
use crate::vm::{c_mul, c_sub, try_complex_of};

fn parts(z: MataComplex) -> Option<(f64, f64)> {
    Some((z.re.value()?, z.im.value()?))
}

fn abs(z: MataComplex) -> MataReal {
    parts(z).map_or(MataReal::MISSING, |(a, b)| MataReal::new(a.hypot(b)))
}

/// Exact at whole multiples of pi/2, so `exp(C(0, pi()))` is -1 and not -1 + 1.2e-16i.
fn exp(z: MataComplex) -> MataComplex {
    let Some((a, b)) = parts(z) else {
        return MataComplex::MISSING;
    };
    let quarter = b / FRAC_PI_2;
    let (cos, sin) = if quarter.fract() == 0.0 {
        [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][quarter.rem_euclid(4.0) as usize]
    } else {
        (b.cos(), b.sin())
    };
    MataComplex::new(a.exp() * cos, a.exp() * sin)
}

/// The principal value; missing for zero.
fn ln(z: MataComplex) -> MataComplex {
    let log = |(a, b): (f64, f64)| MataComplex::new(a.hypot(b).ln(), b.atan2(a));
    parts(z).map_or(MataComplex::MISSING, log)
}

/// `z :^ w` is `exp(w :* ln(z))`. Zero to any power but zero is zero.
pub(crate) fn pow(z: MataComplex, w: MataComplex) -> MataComplex {
    match (parts(z), parts(w)) {
        (Some((0.0, 0.0)), Some(w)) => {
            MataComplex::new(if w == (0.0, 0.0) { 1.0 } else { 0.0 }, 0.0)
        }
        (Some(_), Some(_)) => exp(c_mul(w, ln(z))),
        _ => MataComplex::MISSING,
    }
}

pub(super) fn conj(z: MataComplex) -> MataComplex {
    MataComplex::from_parts(z.re, unary_real(z.im, |b| -b))
}

/// Hermitian: the matrix is its own conjugate transpose, and so its diagonal is real.
pub(super) fn is_symmetric(m: &ComplexMatrix) -> bool {
    let n = m.rows();
    let same = |a: MataComplex, b: MataComplex| match (parts(a), parts(b)) {
        (Some(a), Some(b)) => a == (b.0, -b.1),
        _ => a.re.stata_cmp(b.re) == Ordering::Equal,
    };
    (0..n).all(|i| (0..=i).all(|j| same(m.as_slice()[i * n + j], m.as_slice()[j * n + i])))
}

fn reldif(x: MataComplex, y: MataComplex) -> MataReal {
    if x.is_missing() || y.is_missing() {
        return reldif_cell(x.re, y.re);
    }
    arith(abs(c_sub(x, y)), abs(y), |d, y| d / (y + 1.0))
}

fn require_square(c: &Call<'_>, m: &ComplexMatrix) -> MataResult<()> {
    if m.rows() == m.cols() {
        return Ok(());
    }
    let message = format!("{}: square matrix required", c.what());
    Err(MataError::runtime(3205, message))
}

/// What a function that has refused its arguments with `refusal` gives for complex ones.
pub(super) fn instead_of(c: &mut Call<'_>, refusal: MataError) -> MataResult<MataValue> {
    if !matches!(refusal, MataError::TypeMismatch { .. }) {
        return Err(refusal);
    }
    let Ok(a) = c.value(0).map(Cow::into_owned) else {
        return Err(refusal);
    };
    if let "reldif" | "mreldif" = c.name {
        let b = c.value(1)?;
        let (Some(a), Some(b)) = (try_complex_of(&a)?, try_complex_of(&b)?) else {
            return Err(refusal);
        };
        let cells = relative_differences(c, &a, &b, |x, y| reldif(*x, *y))?;
        return Ok(rv(if c.name == "reldif" {
            cells
        } else {
            Matrix::scalar(largest(&cells))
        }));
    }
    if c.name == "lusolve" {
        let b = c.value(1)?;
        let (Some(a), Some(b)) = (try_complex_of(&a)?, try_complex_of(&b)?) else {
            return Err(refusal);
        };
        require_square(c, &a)?;
        if a.rows() != b.rows() {
            return Err(MataError::Conformability(c.what()));
        }
        let x = linalg::complex_lusolve(&a, Some(&b), c.opt_f64(2)?)?;
        return Ok(MataValue::ComplexMatrix(x));
    }
    let MataValue::ComplexMatrix(z) = a else {
        return Err(refusal);
    };
    let each = |f: fn(MataComplex) -> MataComplex| -> MataResult<MataValue> {
        Ok(MataValue::ComplexMatrix(z.try_map(|z| f(*z))?))
    };
    match c.name {
        "exp" => each(exp),
        "ln" | "log" => each(ln),
        "log10" => each(|z| {
            let part = |x: MataReal| unary_real(x, |x| x / LN_10);
            let z = ln(z);
            MataComplex::from_parts(part(z.re), part(z.im))
        }),
        "sqrt" => each(|z| pow(z, MataComplex::new(0.5, 0.0))),
        "luinv" => {
            require_square(c, &z)?;
            let inverse = linalg::complex_lusolve(&z, None, c.opt_f64(1)?)?;
            Ok(MataValue::ComplexMatrix(inverse))
        }
        "det" => {
            require_square(c, &z)?;
            let det = Matrix::scalar(linalg::complex_det(&z));
            Ok(MataValue::ComplexMatrix(det))
        }
        "isdiagonal" => {
            let on_diagonal = |i: usize| i / z.cols() == i % z.cols();
            let zero = |z: &MataComplex| parts(*z) == Some((0.0, 0.0));
            let mut cells = z.as_slice().iter().enumerate();
            Ok(bool_value(cells.all(|(i, z)| on_diagonal(i) || zero(z))))
        }
        "makesymmetric" if z.rows() == z.cols() => {
            let mut out = z.clone();
            for i in 0..z.rows() {
                for j in 0..i {
                    out.set(j, i, conj(z.as_slice()[i * z.rows() + j]))?;
                }
                let re = z.as_slice()[i * z.rows() + i].re;
                out.set(i, i, MataComplex::from_real(re))?;
            }
            Ok(MataValue::ComplexMatrix(out))
        }
        "editmissing" => {
            let to = c.value(1)?;
            let Some(to) = try_complex_of(&to)? else {
                return Err(refusal);
            };
            let to = to.as_scalar_copy();
            let to = to.ok_or_else(|| scalar_required(&c.what()))?;
            let edited = z.try_map(|z| if z.is_missing() { to } else { *z })?;
            Ok(MataValue::ComplexMatrix(edited))
        }
        "sum" | "quadsum" | "colsum" | "quadcolsum" | "rowsum" | "quadrowsum" | "runningsum"
        | "quadrunningsum" => by_parts(c, &z),
        "diag" | "vech" | "lowertriangle" | "uppertriangle" | "makesymmetric" if !c.has(1) => {
            by_parts(c, &z)
        }
        _ => Err(refusal),
    }
}

/// The real function of the real parts and of the imaginary parts.
fn by_parts(c: &mut Call<'_>, z: &ComplexMatrix) -> MataResult<MataValue> {
    let (re, im) = (z.try_map(|z| z.re)?, z.try_map(|z| z.im)?);
    let mut call = |m: RealMatrix| {
        let mut args = vec![Arg::Temp(rv(m))];
        if c.has(1) {
            args.push(Arg::Temp(c.value(1)?.into_owned()));
        }
        c.call(c.name, &args)
    };
    let (MataValue::RealMatrix(re), MataValue::RealMatrix(im)) = (call(re)?, call(im)?) else {
        return Err(real_required(&c.what()));
    };
    let joined = crate::vm::colon_map(&re, &im, |a, b| MataComplex::from_parts(*a, *b))?;
    Ok(MataValue::ComplexMatrix(joined))
}
