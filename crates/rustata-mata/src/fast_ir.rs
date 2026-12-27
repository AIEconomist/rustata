//! Allocation-free dimension selection (`DimSel`) and shared subscripting helpers for Mata.

use crate::error::{MataError, MataResult};
use crate::host::MataHost;
use crate::scratch_pool::ScratchPool;
use crate::value::{
    MataComplex, MataReal, MataValue, Matrix, MissingState, RealMatrix, ViewHandle, ViewKind,
};
use crate::vm::{
    RC_VECTOR_REQUIRED, conformability, map_matrix, real_required, scalar_required, string_required,
};

/// Compact 0-based selection along one matrix dimension (rows or columns).
/// Avoids allocating `Vec<usize>` for the common `.` (all), scalar `[i]`, and `a..b` range cases.
#[derive(Debug, Clone)]
pub(crate) enum DimSel {
    All,
    One(usize),
    Range(usize, usize),
    List(Vec<usize>),
}

impl DimSel {
    #[inline]
    pub(crate) fn len(&self, dim: usize) -> usize {
        match self {
            Self::All => dim,
            Self::One(_) => 1,
            Self::Range(a, b) => b - a,
            Self::List(v) => v.len(),
        }
    }

    #[inline]
    pub(crate) fn contains(&self, idx: usize, dim: usize) -> bool {
        match self {
            Self::All => idx < dim,
            Self::One(i) => *i == idx,
            Self::Range(a, b) => idx >= *a && idx < *b,
            Self::List(v) => v.contains(&idx),
        }
    }

    /// Borrow or fallibly materialize as `Option<&[usize]>` for host view calls (`None` = all).
    /// Callers MUST validate bounds via [`validate_dimsel_bounds`] first so an out-of-range
    /// `Range` fails with `r(3301)` before attempting to materialize indices.
    pub(crate) fn try_to_view_indices<'a>(
        &'a self,
        scratch: &'a mut Vec<usize>,
    ) -> MataResult<Option<&'a [usize]>> {
        match self {
            Self::All => Ok(None),
            Self::One(i) => Ok(Some(std::slice::from_ref(i))),
            Self::List(v) => Ok(Some(v.as_slice())),
            Self::Range(a, b) => {
                let len = b.saturating_sub(*a);
                let mut buf = crate::value::alloc_elements(1, len)?;
                buf.extend(*a..*b);
                *scratch = buf;
                Ok(Some(scratch.as_slice()))
            }
        }
    }

    /// Zero-allocation iterator over the 0-based indices selected along a dimension of size `dim`.
    #[inline]
    pub(crate) fn iter(&self, dim: usize) -> DimSelIter<'_> {
        match self {
            Self::All => DimSelIter::Range(0..dim),
            Self::One(i) => DimSelIter::One(Some(*i)),
            Self::Range(a, b) => DimSelIter::Range(*a..*b),
            Self::List(v) => DimSelIter::List(v.iter()),
        }
    }
}

/// Allocation-free iterator returned by [`DimSel::iter`].
#[derive(Clone)]
pub(crate) enum DimSelIter<'a> {
    Range(std::ops::Range<usize>),
    One(Option<usize>),
    List(std::slice::Iter<'a, usize>),
}

impl Iterator for DimSelIter<'_> {
    type Item = usize;

    #[inline]
    fn next(&mut self) -> Option<usize> {
        match self {
            Self::Range(r) => r.next(),
            Self::One(o) => o.take(),
            Self::List(it) => it.next().copied(),
        }
    }
}

/// Validate that every index in `sel` lies within `0..dim`, returning `r(3301)` if the target
/// matrix was resized during subscript evaluation (e.g. `A[1, shrink(A)]`).
#[inline]
pub(crate) fn validate_dimsel_bounds(sel: &DimSel, dim: usize, axis: &str) -> MataResult<()> {
    match sel {
        DimSel::All => Ok(()),
        DimSel::One(i) => {
            if *i >= dim {
                return Err(MataError::IndexOutOfBounds(format!(
                    "{axis} {} of dimension {dim}",
                    i + 1
                )));
            }
            Ok(())
        }
        DimSel::Range(a, b) => {
            if *a > *b || *b > dim {
                return Err(MataError::IndexOutOfBounds(format!(
                    "{axis} {}..{b} of dimension {dim}",
                    a + 1
                )));
            }
            Ok(())
        }
        DimSel::List(list) => {
            for &i in list {
                if i >= dim {
                    return Err(MataError::IndexOutOfBounds(format!(
                        "{axis} {} of dimension {dim}",
                        i + 1
                    )));
                }
            }
            Ok(())
        }
    }
}

#[inline(always)]
pub(crate) fn validate_dimsel_with_hint(
    sel: &DimSel,
    dim: usize,
    validated_dim: usize,
    axis: &str,
) -> MataResult<()> {
    if validated_dim <= dim {
        return Ok(());
    }
    validate_dimsel_bounds(sel, dim, axis)
}

#[inline]
fn take_or_alloc_idx_buf(
    idx_pool: Option<&mut Vec<Vec<usize>>>,
    len: usize,
) -> MataResult<Vec<usize>> {
    if let Some(pool) = idx_pool
        && let Some(pos) = pool.iter().position(|b| b.capacity() >= len)
    {
        let mut buf = pool.swap_remove(pos);
        buf.clear();
        return Ok(buf);
    }
    crate::value::alloc_elements(1, len)
}

/// Truncate a finite Mata subscript `f` into a 0-based index `0..dim`, using hardware `f as usize`
/// whenever `dim < 2^52` (exact match with `f.trunc()`, avoiding libm `trunc()` calls on SSE2).
#[inline(always)]
fn finite_subscript_to_index(f: f64, dim: usize) -> MataResult<usize> {
    if (dim as u64) < (1u64 << 52) {
        let upper = (dim as f64) + 1.0;
        if f >= 1.0 && f < upper {
            return Ok((f as i64) as usize - 1);
        }
        let k = f.trunc();
        return Err(MataError::IndexOutOfBounds(format!("{k} of {dim}")));
    }
    let k = f.trunc();
    if k < 1.0 || k > dim as f64 {
        return Err(MataError::IndexOutOfBounds(format!("{k} of {dim}")));
    }
    Ok(k as usize - 1)
}

/// Length of a leading part of `fs`, in whole blocks, that is exactly `first + 1, first + 2, ...`
/// and stays below `upper` (the caller scans the rest element by element).
fn contiguous_run_len(fs: &[f64], first: usize, upper: f64) -> usize {
    const STEPS: [f64; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let (blocks, _) = fs.as_chunks::<8>();
    let matching = blocks.iter().enumerate().take_while(|(b, block)| {
        let base = (first + b * 8) as f64;
        let hits = block.iter().zip(&STEPS);
        base + 8.0 < upper && hits.fold(true, |ok, (&f, &step)| ok & (f == base + step))
    });
    8 * matching.count()
}

/// Append the `N`-cell rows `rows` of row-major `src` to `out` as fixed-size moves rather than one
/// `memcpy` call per row.
#[inline]
fn extend_narrow_rows<const N: usize>(out: &mut Vec<MataReal>, src: &[MataReal], rows: &[usize]) {
    let (src_rows, _) = src.as_chunks::<N>();
    out.extend(rows.iter().flat_map(|&r| src_rows[r]));
}

/// Fast, zero-copy-input conversion of a subscript [`MataValue`] into [`DimSel`].
///
/// Matches [`crate::vm::dim_sel_from_value`] error codes and validation precedence identically,
/// while avoiding `Vec<usize>` allocation for empty vectors and contiguous ascending runs
/// (`k, k+1, ..., k+len-1` -> [`DimSel::Range`]) so downstream slicing hits contiguous `memcpy`.
pub(crate) fn dim_sel_from_value_fast(v: &MataValue, dim: usize) -> MataResult<DimSel> {
    dim_sel_from_value_fast_with_pool(v, dim, None)
}

/// Pooled variant of [`dim_sel_from_value_fast`] reusing an optional `Vec<usize>` buffer from
/// `idx_pool` only when a non-contiguous [`DimSel::List`] must be materialized.
pub(crate) fn dim_sel_from_value_fast_with_pool(
    v: &MataValue,
    dim: usize,
    idx_pool: Option<&mut Vec<Vec<usize>>>,
) -> MataResult<DimSel> {
    let MataValue::RealMatrix(m) = v else {
        return Err(real_required("subscript"));
    };
    if let Some(x) = m.as_scalar_copy() {
        let Some(f) = x.value() else {
            return Ok(DimSel::All);
        };
        return Ok(DimSel::One(finite_subscript_to_index(f, dim)?));
    }
    if m.rows() > 1 && m.cols() > 1 {
        return Err(MataError::runtime(
            RC_VECTOR_REQUIRED,
            "subscript must be a vector",
        ));
    }
    if m.is_empty() {
        return Ok(DimSel::Range(0, 0));
    }
    if let Some(fs) = m.as_finite_f64_slice() {
        let first = finite_subscript_to_index(fs[0], dim)?;
        if (dim as u64) < (1u64 << 52) {
            let upper = (dim as f64) + 1.0;
            // The block scan only pays off on a run, so look at the second subscript first.
            let run = if fs.len() >= 8 && fs[1] == (first + 2) as f64 {
                contiguous_run_len(fs, first, upper)
            } else {
                0
            };
            for (i, &f) in fs.iter().enumerate().skip(run.max(1)) {
                if !(f >= 1.0 && f < upper) {
                    let k = f.trunc();
                    return Err(MataError::IndexOutOfBounds(format!("{k} of {dim}")));
                }
                let idx = (f as i64) as usize - 1;
                if idx != first + i {
                    let mut out = take_or_alloc_idx_buf(idx_pool, fs.len())?;
                    out.extend(first..first + i);
                    out.push(idx);
                    // Process remaining indices in L1-cache-resident 1024-element (8 KiB) blocks:
                    // uses single-pass SIMD exact-integer bounds+conversion (`v + 2^52`) with
                    // rollback fallback to exact left-to-right scalar handling for fractional or
                    // out-of-bounds indices.
                    let rem = &fs[i + 1..];
                    for chunk in rem.chunks(1024) {
                        if !crate::simd_kernels::dim_sel_chunk_to_indices_simd(chunk, dim, &mut out)
                        {
                            for &v in chunk {
                                out.push(finite_subscript_to_index(v, dim)?);
                            }
                        }
                    }
                    return Ok(DimSel::List(out));
                }
            }
            return Ok(DimSel::Range(first, first + fs.len()));
        }
        for (i, &f) in fs.iter().enumerate().skip(1) {
            let idx = finite_subscript_to_index(f, dim)?;
            if idx != first + i {
                let mut out = take_or_alloc_idx_buf(idx_pool, fs.len())?;
                out.extend(first..first + i);
                out.push(idx);
                for &rem in &fs[i + 1..] {
                    out.push(finite_subscript_to_index(rem, dim)?);
                }
                return Ok(DimSel::List(out));
            }
        }
        return Ok(DimSel::Range(first, first + fs.len()));
    }
    // Missing-present vector: validate left-to-right to preserve exact error precedence.
    let mut out = take_or_alloc_idx_buf(idx_pool, m.len())?;
    for x in m.as_slice() {
        let Some(f) = x.value() else {
            return Err(MataError::IndexOutOfBounds("missing subscript".into()));
        };
        out.push(finite_subscript_to_index(f, dim)?);
    }
    Ok(DimSel::List(out))
}

/// Specialized [`RealMatrix`] submatrix selection with [`ScratchPool`] buffer reuse,
/// `MissingState::None` preservation, and zero-`DimSelIter` inner loops across all `(rows, cols)`
/// combinations (including strided single-column copies without per-row `memcpy`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn select_real_matrix_dimsel_with_scratch(
    m: &RealMatrix,
    rows: &DimSel,
    cols: &DimSel,
    scratch: Option<&mut ScratchPool>,
) -> MataResult<RealMatrix> {
    select_real_matrix_dimsel_with_validated_bounds(m, rows, usize::MAX, cols, usize::MAX, scratch)
}

/// Variant of [`select_real_matrix_dimsel_with_scratch`] accepting fail-closed `validated_dim`
/// bounds hints (`validated_dim <= actual_dim` skips the redundant `O(N)` `DimSel::List` scan).
pub(crate) fn select_real_matrix_dimsel_with_validated_bounds(
    m: &RealMatrix,
    rows: &DimSel,
    rows_validated_dim: usize,
    cols: &DimSel,
    cols_validated_dim: usize,
    scratch: Option<&mut ScratchPool>,
) -> MataResult<RealMatrix> {
    let (mr, mc) = m.shape();
    match (rows, cols) {
        (DimSel::All, DimSel::All) => return Ok(m.clone()),
        (DimSel::One(r), DimSel::One(c)) => {
            if *r >= mr {
                return Err(MataError::IndexOutOfBounds(format!(
                    "row {} of a {mr} x {mc} matrix",
                    r + 1
                )));
            }
            if *c >= mc {
                return Err(MataError::IndexOutOfBounds(format!(
                    "column {} of a {mr} x {mc} matrix",
                    c + 1
                )));
            }
            return Ok(Matrix::scalar(m.as_slice()[*r * mc + *c]));
        }
        _ => {}
    }

    validate_dimsel_with_hint(rows, mr, rows_validated_dim, "row")?;
    validate_dimsel_with_hint(cols, mc, cols_validated_dim, "column")?;
    let nr = rows.len(mr);
    let nc = cols.len(mc);
    if nr == 0 || nc == 0 {
        return Matrix::empty(nr, nc);
    }
    let src = m.as_slice();
    if nr == 1 && nc == 1 {
        let r = rows.iter(mr).next().expect("nr == 1");
        let c = cols.iter(mc).next().expect("nc == 1");
        return Ok(Matrix::scalar(src[r * mc + c]));
    }
    if nr == mr
        && nc == mc
        && matches!(rows, DimSel::All | DimSel::Range(0, _))
        && matches!(cols, DimSel::All | DimSel::Range(0, _))
    {
        return Ok(m.clone());
    }

    let mut out: Vec<MataReal> = match scratch {
        Some(pool) => pool.take_reals(nr, nc)?.0,
        None => crate::value::alloc_elements(nr, nc)?,
    };

    match (rows, cols) {
        (DimSel::One(r), DimSel::All) => {
            out.extend_from_slice(&src[*r * mc..(*r + 1) * mc]);
        }
        (DimSel::Range(r1, r2), DimSel::All) => {
            out.extend_from_slice(&src[*r1 * mc..*r2 * mc]);
        }
        (DimSel::All, DimSel::One(c)) => {
            let c = *c;
            out.extend(src.chunks_exact(mc).map(move |row| row[c]));
        }
        (DimSel::Range(r1, r2), DimSel::One(c)) => {
            let c = *c;
            out.extend(
                src[*r1 * mc..*r2 * mc]
                    .chunks_exact(mc)
                    .map(move |row| row[c]),
            );
        }
        (DimSel::One(r), DimSel::Range(c1, c2)) => {
            out.extend_from_slice(&src[*r * mc + *c1..*r * mc + *c2]);
        }
        (DimSel::All, DimSel::Range(c1, c2)) => {
            if *c2 - *c1 == 1 {
                let c = *c1;
                out.extend(src.chunks_exact(mc).map(move |row| row[c]));
            } else {
                for r in 0..mr {
                    out.extend_from_slice(&src[r * mc + *c1..r * mc + *c2]);
                }
            }
        }
        (DimSel::Range(r1, r2), DimSel::Range(c1, c2)) => {
            if *c1 == 0 && *c2 == mc {
                out.extend_from_slice(&src[*r1 * mc..*r2 * mc]);
            } else if *c2 - *c1 == 1 {
                let c = *c1;
                out.extend(
                    src[*r1 * mc..*r2 * mc]
                        .chunks_exact(mc)
                        .map(move |row| row[c]),
                );
            } else {
                for r in *r1..*r2 {
                    out.extend_from_slice(&src[r * mc + *c1..r * mc + *c2]);
                }
            }
        }
        (DimSel::List(rs), DimSel::One(c)) => {
            let c = *c;
            out.extend(rs.iter().map(move |&r| src[r * mc + c]));
        }
        (DimSel::One(r), DimSel::List(cs)) => {
            let row = &src[*r * mc..(*r + 1) * mc];
            out.extend(cs.iter().map(move |&c| row[c]));
        }
        (DimSel::List(rs), DimSel::All) => match mc {
            1 => out.extend(rs.iter().map(move |&r| src[r])),
            2 => extend_narrow_rows::<2>(&mut out, src, rs),
            3 => extend_narrow_rows::<3>(&mut out, src, rs),
            4 => extend_narrow_rows::<4>(&mut out, src, rs),
            5 => extend_narrow_rows::<5>(&mut out, src, rs),
            6 => extend_narrow_rows::<6>(&mut out, src, rs),
            7 => extend_narrow_rows::<7>(&mut out, src, rs),
            8 => extend_narrow_rows::<8>(&mut out, src, rs),
            _ => {
                for &r in rs {
                    out.extend_from_slice(&src[r * mc..(r + 1) * mc]);
                }
            }
        },
        (DimSel::List(rs), DimSel::Range(c1, c2)) => {
            if *c2 - *c1 == 1 {
                let c = *c1;
                out.extend(rs.iter().map(move |&r| src[r * mc + c]));
            } else {
                for &r in rs {
                    out.extend_from_slice(&src[r * mc + *c1..r * mc + *c2]);
                }
            }
        }
        (DimSel::All, DimSel::List(cs)) => {
            for r in 0..mr {
                let row = &src[r * mc..(r + 1) * mc];
                out.extend(cs.iter().map(move |&c| row[c]));
            }
        }
        (DimSel::Range(r1, r2), DimSel::List(cs)) => {
            for r in *r1..*r2 {
                let row = &src[r * mc..(r + 1) * mc];
                out.extend(cs.iter().map(move |&c| row[c]));
            }
        }
        (DimSel::List(rs), DimSel::List(cs)) => {
            for &r in rs {
                let row = &src[r * mc..(r + 1) * mc];
                out.extend(cs.iter().map(move |&c| row[c]));
            }
        }
        (DimSel::All, DimSel::All) | (DimSel::One(_), DimSel::One(_)) => unreachable!(),
    }

    if m.missing_state() == MissingState::None {
        RealMatrix::from_certified_vec(nr, nc, out, false)
    } else {
        Matrix::from_vec(nr, nc, out)
    }
}

/// Select a submatrix using [`DimSel`] with zero index-list allocation for `.`, `[i]`, and `a..b`.
pub(crate) fn select_matrix_dimsel<T: Clone>(
    m: &Matrix<T>,
    rows: &DimSel,
    cols: &DimSel,
) -> MataResult<Matrix<T>> {
    let (mr, mc) = m.shape();
    match (rows, cols) {
        (DimSel::All, DimSel::All) => Ok(m.clone()),
        (DimSel::One(r), DimSel::One(c)) => {
            if *r >= mr {
                return Err(MataError::IndexOutOfBounds(format!(
                    "row {} of a {mr} x {mc} matrix",
                    r + 1
                )));
            }
            if *c >= mc {
                return Err(MataError::IndexOutOfBounds(format!(
                    "column {} of a {mr} x {mc} matrix",
                    c + 1
                )));
            }
            Ok(Matrix::scalar(m.as_slice()[*r * mc + *c].clone()))
        }
        (DimSel::One(r), DimSel::All) => m.select_range(*r, *r + 1, 0, mc),
        (DimSel::All, DimSel::One(c)) => m.select_range(0, mr, *c, *c + 1),
        (DimSel::Range(r1, r2), DimSel::Range(c1, c2)) => m.select_range(*r1, *r2, *c1, *c2),
        (DimSel::Range(r1, r2), DimSel::All) => m.select_range(*r1, *r2, 0, mc),
        (DimSel::All, DimSel::Range(c1, c2)) => m.select_range(0, mr, *c1, *c2),
        (DimSel::One(r), DimSel::Range(c1, c2)) => m.select_range(*r, *r + 1, *c1, *c2),
        (DimSel::Range(r1, r2), DimSel::One(c)) => m.select_range(*r1, *r2, *c, *c + 1),
        _ => {
            validate_dimsel_bounds(rows, mr, "row")?;
            validate_dimsel_bounds(cols, mc, "column")?;
            let nr = rows.len(mr);
            let nc = cols.len(mc);
            if nr == 0 || nc == 0 {
                return Matrix::empty(nr, nc);
            }
            let src = m.as_slice();
            if nr == 1 && nc == 1 {
                let r = rows.iter(mr).next().expect("nr == 1");
                let c = cols.iter(mc).next().expect("nc == 1");
                return Ok(Matrix::scalar(src[r * mc + c].clone()));
            }
            let mut data = crate::value::alloc_elements(nr, nc)?;
            for r in rows.iter(mr) {
                let row_off = r * mc;
                for c in cols.iter(mc) {
                    data.push(src[row_off + c].clone());
                }
            }
            Matrix::from_vec(nr, nc, data)
        }
    }
}

/// Select rows and columns of any [`MataValue`] using [`DimSel`].
pub(crate) fn select_value_dimsel(
    v: &MataValue,
    rows: &DimSel,
    cols: &DimSel,
) -> MataResult<MataValue> {
    select_value_dimsel_with_validated_bounds(v, rows, usize::MAX, cols, usize::MAX, None)
}

/// Variant of [`select_value_dimsel`] accepting fail-closed `validated_dim` bounds hints and an
/// optional [`ScratchPool`] for [`RealMatrix`] output reuse.
pub(crate) fn select_value_dimsel_with_validated_bounds(
    v: &MataValue,
    rows: &DimSel,
    rows_validated_dim: usize,
    cols: &DimSel,
    cols_validated_dim: usize,
    scratch: Option<&mut ScratchPool>,
) -> MataResult<MataValue> {
    if let MataValue::RealMatrix(m) = v {
        return Ok(MataValue::RealMatrix(
            select_real_matrix_dimsel_with_validated_bounds(
                m,
                rows,
                rows_validated_dim,
                cols,
                cols_validated_dim,
                scratch,
            )?,
        ));
    }
    let mut picked = map_matrix!(v, m => select_matrix_dimsel(m, rows, cols)?, {
        return Err(MataError::type_mismatch(format!(
            "{} cannot be subscripted",
            v.type_name()
        )));
    });
    if let MataValue::Struct(m) = &mut picked {
        if m.is_scalar() {
            crate::stdlib::refuse_handle_copy(&m.as_slice()[0])?;
        }
        // `s[., .]` is a new matrix
        m.try_make_mut()?;
    }
    Ok(picked)
}

/// Single 0-based `(row, col)` element picked by `(rows, cols)` on a struct matrix.
pub(crate) fn single_element_dimsel(
    rows: &DimSel,
    cols: &DimSel,
    shape: (usize, usize),
) -> MataResult<(usize, usize)> {
    let r = match rows {
        DimSel::One(r) => *r,
        DimSel::All if shape.0 == 1 => 0,
        DimSel::Range(a, b) if *b == *a + 1 => *a,
        DimSel::List(v) if v.len() == 1 => v[0],
        _ => return Err(scalar_required("struct subscript")),
    };
    let c = match cols {
        DimSel::One(c) => *c,
        DimSel::All if shape.1 == 1 => 0,
        DimSel::Range(a, b) if *b == *a + 1 => *a,
        DimSel::List(v) if v.len() == 1 => v[0],
        _ => return Err(scalar_required("struct subscript")),
    };
    if r >= shape.0 || c >= shape.1 {
        return Err(MataError::IndexOutOfBounds(format!(
            "[{}, {}] of a {} x {} matrix",
            r + 1,
            c + 1,
            shape.0,
            shape.1
        )));
    }
    Ok((r, c))
}

/// Bounds-checked, fallibly-materialized read through a host dataset view.
pub(crate) fn view_read_dimsel(
    host: &mut dyn MataHost,
    view: &ViewHandle,
    rows: &DimSel,
    cols: &DimSel,
) -> MataResult<MataValue> {
    validate_dimsel_bounds(rows, view.rows(), "row")?;
    validate_dimsel_bounds(cols, view.cols(), "column")?;
    let mut rb = Vec::new();
    let mut cb = Vec::new();
    host.view_read_mut(
        view,
        rows.try_to_view_indices(&mut rb)?,
        cols.try_to_view_indices(&mut cb)?,
    )
}

/// The shape a subscripted assignment fills, which `value` must have. Black-box StataNow/SE
/// 19.5: another shape is `r(3200)` where both subscripts are a scalar or missing, and
/// `r(3301)` where one lists elements or the subscript is a range.
pub(crate) fn check_assigned_shape(
    rows: &DimSel,
    cols: &DimSel,
    (tr, tc): (usize, usize),
    value: &MataValue,
) -> MataResult<(usize, usize)> {
    let (nr, nc) = (rows.len(tr), cols.len(tc));
    let (vr, vc) = value.shape();
    if (vr, vc) == (nr, nc) {
        return Ok((nr, nc));
    }
    let message = format!("assignment of {vr} x {vc} into {nr} x {nc}");
    let whole = |sel: &DimSel| matches!(sel, DimSel::All | DimSel::One(_));
    Err(if whole(rows) && whole(cols) {
        conformability(message)
    } else {
        MataError::IndexOutOfBounds(message)
    })
}

/// Bounds-checked, fallibly-materialized write through a host dataset view.
pub(crate) fn view_write_dimsel(
    host: &mut dyn MataHost,
    view: &ViewHandle,
    rows: &DimSel,
    cols: &DimSel,
    value: &MataValue,
) -> MataResult<()> {
    if view.is_read_only() {
        return Err(MataError::host(
            3206,
            "cannot modify a view containing time-series or factor variables",
        ));
    }
    validate_dimsel_bounds(rows, view.rows(), "row")?;
    validate_dimsel_bounds(cols, view.cols(), "column")?;
    check_assigned_shape(rows, cols, (view.rows(), view.cols()), value)?;
    match (view.kind(), value) {
        (ViewKind::Numeric, MataValue::RealMatrix(_))
        | (ViewKind::String, MataValue::StringMatrix(_)) => {}
        (ViewKind::Numeric, _) => return Err(real_required("view assignment")),
        (ViewKind::String, _) => return Err(string_required("view assignment")),
    }
    let mut rb = Vec::new();
    let mut cb = Vec::new();
    host.view_write(
        view,
        rows.try_to_view_indices(&mut rb)?,
        cols.try_to_view_indices(&mut cb)?,
        value,
    )
}

/// Preflight a subscripted assignment into a `MataValue::Struct` matrix BEFORE detaching live
/// member-argument aliases: validates bounds, conformability, and type match, and performs the
/// fallible copy-on-write `try_make_mut()` allocation so an OOM (`r(3900)`) or type/shape error
/// leaves all live aliases attached. Returns `Ok(true)` iff at least one struct element will be
/// overwritten.
pub(crate) fn preflight_struct_subassign(
    target: &mut MataValue,
    rows: &DimSel,
    cols: &DimSel,
    value: &MataValue,
) -> MataResult<bool> {
    let (tr, tc) = target.shape();
    validate_dimsel_bounds(rows, tr, "row")?;
    validate_dimsel_bounds(cols, tc, "column")?;
    let (nr, nc) = check_assigned_shape(rows, cols, (tr, tc), value)?;
    match (target, value) {
        (MataValue::Struct(t), MataValue::Struct(_)) => {
            if nr == 0 || nc == 0 {
                return Ok(false);
            }
            let _ = t.try_make_mut()?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Write `value` into the elements of `target` selected by `(rows, cols)` with zero
/// index-list allocation for any combination of [`DimSel`]s.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn assign_elements_dimsel(
    target: &mut MataValue,
    rows: &DimSel,
    cols: &DimSel,
    value: MataValue,
) -> MataResult<()> {
    assign_elements_dimsel_with_validated_bounds(target, rows, usize::MAX, cols, usize::MAX, value)
}

/// Variant of [`assign_elements_dimsel`] accepting fail-closed `validated_dim` hints and using
/// `copy_from_slice` + `chunks_exact_mut` (zero `step_by` division) for `Copy` matrices.
pub(crate) fn assign_elements_dimsel_with_validated_bounds(
    target: &mut MataValue,
    rows: &DimSel,
    rows_validated_dim: usize,
    cols: &DimSel,
    cols_validated_dim: usize,
    value: MataValue,
) -> MataResult<()> {
    let (tr, tc) = target.shape();
    validate_dimsel_with_hint(rows, tr, rows_validated_dim, "row")?;
    validate_dimsel_with_hint(cols, tc, cols_validated_dim, "column")?;
    check_assigned_shape(rows, cols, (tr, tc), &value)?;
    fn put_copy<T: Copy>(
        t: &mut Matrix<T>,
        rows: &DimSel,
        cols: &DimSel,
        v: &Matrix<T>,
    ) -> MataResult<()> {
        let (tr, tc) = t.shape();
        let vs = v.as_slice();
        if vs.is_empty() {
            return Ok(());
        }
        let ts = t.try_make_mut()?;
        match (rows, cols) {
            (DimSel::One(r), DimSel::One(c)) => {
                ts[*r * tc + *c] = vs[0];
            }
            (DimSel::One(r), DimSel::All) => {
                ts[*r * tc..(*r + 1) * tc].copy_from_slice(vs);
            }
            (DimSel::One(r), DimSel::Range(c1, c2)) => {
                ts[*r * tc + *c1..*r * tc + *c2].copy_from_slice(vs);
            }
            (DimSel::All, DimSel::One(c)) => {
                let c = *c;
                for (row, &val) in ts.chunks_exact_mut(tc).zip(vs) {
                    row[c] = val;
                }
            }
            (DimSel::Range(r1, r2), DimSel::One(c)) => {
                let c = *c;
                for (row, &val) in ts[*r1 * tc..*r2 * tc].chunks_exact_mut(tc).zip(vs) {
                    row[c] = val;
                }
            }
            (DimSel::Range(r1, r2), DimSel::All) => {
                ts[*r1 * tc..*r2 * tc].copy_from_slice(vs);
            }
            (DimSel::All, DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if nc == 1 {
                    let c = *c1;
                    for (row, &val) in ts.chunks_exact_mut(tc).zip(vs) {
                        row[c] = val;
                    }
                } else {
                    for r in 0..tr {
                        ts[r * tc + *c1..r * tc + *c2].copy_from_slice(&vs[r * nc..(r + 1) * nc]);
                    }
                }
            }
            (DimSel::Range(r1, r2), DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if *c1 == 0 && *c2 == tc {
                    ts[*r1 * tc..*r2 * tc].copy_from_slice(vs);
                } else if nc == 1 {
                    let c = *c1;
                    for (row, &val) in ts[*r1 * tc..*r2 * tc].chunks_exact_mut(tc).zip(vs) {
                        row[c] = val;
                    }
                } else {
                    for (a, r) in (*r1..*r2).enumerate() {
                        ts[r * tc + *c1..r * tc + *c2].copy_from_slice(&vs[a * nc..(a + 1) * nc]);
                    }
                }
            }
            (DimSel::All, DimSel::All) => {
                ts.copy_from_slice(vs);
            }
            (DimSel::List(rs), DimSel::One(c)) => {
                let c = *c;
                for (&r, &val) in rs.iter().zip(vs) {
                    ts[r * tc + c] = val;
                }
            }
            (DimSel::One(r), DimSel::List(cs)) => {
                let row = &mut ts[*r * tc..(*r + 1) * tc];
                for (&c, &val) in cs.iter().zip(vs) {
                    row[c] = val;
                }
            }
            (DimSel::List(rs), DimSel::All) => {
                if tc == 1 {
                    for (&r, &val) in rs.iter().zip(vs) {
                        ts[r] = val;
                    }
                } else {
                    for (a, &r) in rs.iter().enumerate() {
                        ts[r * tc..(r + 1) * tc].copy_from_slice(&vs[a * tc..(a + 1) * tc]);
                    }
                }
            }
            (DimSel::List(rs), DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if nc == 1 {
                    let c = *c1;
                    for (&r, &val) in rs.iter().zip(vs) {
                        ts[r * tc + c] = val;
                    }
                } else {
                    for (a, &r) in rs.iter().enumerate() {
                        ts[r * tc + *c1..r * tc + *c2].copy_from_slice(&vs[a * nc..(a + 1) * nc]);
                    }
                }
            }
            (DimSel::All, DimSel::List(cs)) => {
                let nc = cs.len();
                for r in 0..tr {
                    let row = &mut ts[r * tc..(r + 1) * tc];
                    for (&c, &val) in cs.iter().zip(&vs[r * nc..(r + 1) * nc]) {
                        row[c] = val;
                    }
                }
            }
            (DimSel::Range(r1, r2), DimSel::List(cs)) => {
                let nc = cs.len();
                for (a, r) in (*r1..*r2).enumerate() {
                    let row = &mut ts[r * tc..(r + 1) * tc];
                    for (&c, &val) in cs.iter().zip(&vs[a * nc..(a + 1) * nc]) {
                        row[c] = val;
                    }
                }
            }
            (DimSel::List(rs), DimSel::List(cs)) => {
                let nc = cs.len();
                for (a, &r) in rs.iter().enumerate() {
                    let row = &mut ts[r * tc..(r + 1) * tc];
                    for (&c, &val) in cs.iter().zip(&vs[a * nc..(a + 1) * nc]) {
                        row[c] = val;
                    }
                }
            }
        }
        Ok(())
    }
    fn put<T: Clone>(
        t: &mut Matrix<T>,
        rows: &DimSel,
        cols: &DimSel,
        v: &Matrix<T>,
        mut transform: impl FnMut(&T) -> T,
    ) -> MataResult<()> {
        let (tr, tc) = t.shape();
        let vs = v.as_slice();
        if vs.is_empty() {
            return Ok(());
        }
        let ts = t.try_make_mut()?;
        match (rows, cols) {
            (DimSel::One(r), DimSel::One(c)) => {
                ts[*r * tc + *c] = transform(&vs[0]);
            }
            (DimSel::One(r), DimSel::All) => {
                for (dst, src) in ts[*r * tc..(*r + 1) * tc].iter_mut().zip(vs) {
                    *dst = transform(src);
                }
            }
            (DimSel::One(r), DimSel::Range(c1, c2)) => {
                for (dst, src) in ts[*r * tc + *c1..*r * tc + *c2].iter_mut().zip(vs) {
                    *dst = transform(src);
                }
            }
            (DimSel::All, DimSel::One(c)) => {
                let c = *c;
                for (row, src) in ts.chunks_exact_mut(tc).zip(vs) {
                    row[c] = transform(src);
                }
            }
            (DimSel::Range(r1, r2), DimSel::One(c)) => {
                let c = *c;
                for (row, src) in ts[*r1 * tc..*r2 * tc].chunks_exact_mut(tc).zip(vs) {
                    row[c] = transform(src);
                }
            }
            (DimSel::Range(r1, r2), DimSel::All) => {
                for (dst, src) in ts[*r1 * tc..*r2 * tc].iter_mut().zip(vs) {
                    *dst = transform(src);
                }
            }
            (DimSel::All, DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if nc == 1 {
                    let c = *c1;
                    for (row, src) in ts.chunks_exact_mut(tc).zip(vs) {
                        row[c] = transform(src);
                    }
                } else {
                    for r in 0..tr {
                        for (dst, src) in ts[r * tc + *c1..r * tc + *c2]
                            .iter_mut()
                            .zip(&vs[r * nc..(r + 1) * nc])
                        {
                            *dst = transform(src);
                        }
                    }
                }
            }
            (DimSel::Range(r1, r2), DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if nc == 1 {
                    let c = *c1;
                    for (row, src) in ts[*r1 * tc..*r2 * tc].chunks_exact_mut(tc).zip(vs) {
                        row[c] = transform(src);
                    }
                } else {
                    for (a, r) in (*r1..*r2).enumerate() {
                        for (dst, src) in ts[r * tc + *c1..r * tc + *c2]
                            .iter_mut()
                            .zip(&vs[a * nc..(a + 1) * nc])
                        {
                            *dst = transform(src);
                        }
                    }
                }
            }
            (DimSel::All, DimSel::All) => {
                for (dst, src) in ts.iter_mut().zip(vs) {
                    *dst = transform(src);
                }
            }
            (DimSel::List(rs), DimSel::One(c)) => {
                let c = *c;
                for (&r, val) in rs.iter().zip(vs) {
                    ts[r * tc + c] = transform(val);
                }
            }
            (DimSel::One(r), DimSel::List(cs)) => {
                let row = &mut ts[*r * tc..(*r + 1) * tc];
                for (&c, val) in cs.iter().zip(vs) {
                    row[c] = transform(val);
                }
            }
            (DimSel::List(rs), DimSel::All) => {
                if tc == 1 {
                    for (&r, val) in rs.iter().zip(vs) {
                        ts[r] = transform(val);
                    }
                } else {
                    for (a, &r) in rs.iter().enumerate() {
                        for (dst, src) in ts[r * tc..(r + 1) * tc]
                            .iter_mut()
                            .zip(&vs[a * tc..(a + 1) * tc])
                        {
                            *dst = transform(src);
                        }
                    }
                }
            }
            (DimSel::List(rs), DimSel::Range(c1, c2)) => {
                let nc = c2 - c1;
                if nc == 1 {
                    let c = *c1;
                    for (&r, val) in rs.iter().zip(vs) {
                        ts[r * tc + c] = transform(val);
                    }
                } else {
                    for (a, &r) in rs.iter().enumerate() {
                        for (dst, src) in ts[r * tc + *c1..r * tc + *c2]
                            .iter_mut()
                            .zip(&vs[a * nc..(a + 1) * nc])
                        {
                            *dst = transform(src);
                        }
                    }
                }
            }
            (DimSel::All, DimSel::List(cs)) => {
                let nc = cs.len();
                for r in 0..tr {
                    let row = &mut ts[r * tc..(r + 1) * tc];
                    for (&c, val) in cs.iter().zip(&vs[r * nc..(r + 1) * nc]) {
                        row[c] = transform(val);
                    }
                }
            }
            (DimSel::Range(r1, r2), DimSel::List(cs)) => {
                let nc = cs.len();
                for (a, r) in (*r1..*r2).enumerate() {
                    let row = &mut ts[r * tc..(r + 1) * tc];
                    for (&c, val) in cs.iter().zip(&vs[a * nc..(a + 1) * nc]) {
                        row[c] = transform(val);
                    }
                }
            }
            _ => {
                let vcols = cols.len(tc);
                for (a, r) in rows.iter(tr).enumerate() {
                    let row_off = r * tc;
                    let v_off = a * vcols;
                    for (b, c) in cols.iter(tc).enumerate() {
                        ts[row_off + c] = transform(&vs[v_off + b]);
                    }
                }
            }
        }
        Ok(())
    }
    match (target, &value) {
        (MataValue::RealMatrix(t), MataValue::RealMatrix(v)) => put_copy(t, rows, cols, v),
        (MataValue::StringMatrix(t), MataValue::StringMatrix(v)) => {
            put(t, rows, cols, v, Clone::clone)
        }
        (MataValue::ComplexMatrix(t), MataValue::ComplexMatrix(v)) => put_copy(t, rows, cols, v),
        (MataValue::ComplexMatrix(t), MataValue::RealMatrix(v)) => {
            put_copy(t, rows, cols, &v.try_map(|x| MataComplex::from_real(*x))?)
        }
        (MataValue::Pointer(t), MataValue::Pointer(v)) => put(t, rows, cols, v, Clone::clone),
        (MataValue::Struct(t), MataValue::Struct(v)) => put(t, rows, cols, v, Clone::clone),
        (MataValue::RealMatrix(_), _) => Err(real_required("subscripted assignment")),
        (MataValue::StringMatrix(_), _) => Err(string_required("subscripted assignment")),
        (t, _) => Err(MataError::type_mismatch(format!(
            "subscripted assignment into {}",
            t.type_name()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::dim_sel_from_value;

    #[test]
    fn aie279_m9_contiguous_runs_agree_with_elementwise_subscripts() {
        let subscript = |fs: &[f64]| {
            let cells = fs.iter().map(|&f| MataReal::new(f)).collect();
            MataValue::RealMatrix(Matrix::from_vec(fs.len(), 1, cells).unwrap())
        };
        let check = |fs: &[f64], dim: usize| {
            let v = subscript(fs);
            let fast = dim_sel_from_value_fast(&v, dim);
            match (fast, dim_sel_from_value(&v, dim)) {
                (Ok(a), Ok(b)) => assert!(a.iter(dim).eq(b.iter(dim)), "{fs:?} of {dim}"),
                (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
                (a, b) => panic!("{fs:?} of {dim}: {a:?} vs {b:?}"),
            }
        };
        for start in [1usize, 4] {
            for len in 2..=26usize {
                let run: Vec<f64> = (start..start + len).map(|k| k as f64).collect();
                let last = start + len - 1;
                assert!(matches!(
                    dim_sel_from_value_fast(&subscript(&run), last).unwrap(),
                    DimSel::Range(a, b) if a == start - 1 && b == last
                ));
                for dim in [last - 1, last, last + 9] {
                    check(&run, dim);
                    // A jump, repeat, fraction, zero or out-of-range value at every position.
                    for at in 0..len {
                        for v in [run[at] + 3.0, run[at] - 1.0, run[at] + 0.5, 0.0, 1e9] {
                            let mut broken = run.clone();
                            broken[at] = v;
                            check(&broken, dim);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn aie279_m9_list_row_selection_matches_reference_for_every_width() {
        let rows = 41usize;
        let picks: Vec<usize> = (0..150).map(|i| (i * 23 + i / 7) % rows).collect();
        let mut pool = ScratchPool::default();
        for cols in 1..=10usize {
            for missing in [false, true] {
                let mut data: Vec<MataReal> = (0..rows * cols)
                    .map(|i| MataReal::new(i as f64 / 7.0 - 9.0))
                    .collect();
                if missing {
                    data[5 * cols] = MataReal::MISSING;
                }
                let m = Matrix::from_vec(rows, cols, data).unwrap();
                for take in [0, 1, 63, 64, 65, 150] {
                    let list = DimSel::List(picks[..take].to_vec());
                    let want = select_matrix_dimsel(&m, &list, &DimSel::All).unwrap();
                    let got = select_real_matrix_dimsel_with_scratch(
                        &m,
                        &list,
                        &DimSel::All,
                        Some(&mut pool),
                    )
                    .unwrap();
                    assert_eq!(got.shape(), want.shape(), "cols={cols} take={take}");
                    assert_eq!(got.as_slice(), want.as_slice(), "cols={cols} take={take}");
                    assert_eq!(got.has_missing(), want.has_missing());
                    pool.recycle_real_matrix(got);
                }
            }
        }
    }

    #[test]
    fn aie279_m9_pooled_buffers_expose_stale_cells_only_where_promised() {
        let mut pool = ScratchPool::default();
        let stale = |len: usize| vec![MataReal::new(7.0); len];
        assert!(pool.recycle_vec(stale(64)));
        let (empty, hit) = pool.take_reals(8, 8).unwrap();
        assert!(hit && empty.is_empty());
        assert!(pool.recycle_vec(stale(64)));
        let filled = pool.take_filled_reals(6, 10, MataReal::ONE).unwrap();
        assert_eq!(filled, vec![MataReal::ONE; 60]);
        // Shorter and longer than the recycled contents, but within its capacity.
        let mut short = Vec::with_capacity(64);
        short.extend(stale(10));
        assert!(pool.recycle_vec(short));
        assert_eq!(pool.take_overwritten_reals(6, 10).unwrap().len(), 60);
        assert!(pool.recycle_vec(stale(64)));
        assert_eq!(pool.take_overwritten_reals(6, 10).unwrap().len(), 60);
    }

    #[test]
    fn aie279_m5_dimsel_fast_and_select_real_matrix_parity() {
        // 1. Contiguous ascending index vector collapses to `DimSel::Range` without Vec alloc.
        let contig = MataValue::RealMatrix(
            Matrix::from_vec(1, 5, (3..=7).map(|i| MataReal::new(i as f64)).collect()).unwrap(),
        );
        assert!(matches!(
            dim_sel_from_value_fast(&contig, 10).unwrap(),
            DimSel::Range(2, 7)
        ));

        // 2. Non-contiguous list, duplicate, descending, empty, scalar, missing, OOB precedence.
        let noncontig = MataValue::RealMatrix(
            Matrix::from_vec(
                1,
                5,
                [2.0, 3.0, 3.0, 1.0, 5.0]
                    .into_iter()
                    .map(MataReal::new)
                    .collect(),
            )
            .unwrap(),
        );
        assert!(matches!(
            dim_sel_from_value_fast(&noncontig, 10).unwrap(),
            DimSel::List(ref v) if v == &[1, 2, 2, 0, 4]
        ));
        let empty = MataValue::RealMatrix(Matrix::empty(0, 1).unwrap());
        assert!(matches!(
            dim_sel_from_value_fast(&empty, 0).unwrap(),
            DimSel::Range(0, 0)
        ));
        // OOB before missing preserves exact error precedence of `dim_sel_from_value`.
        let oob_then_miss = MataValue::RealMatrix(
            Matrix::from_vec(1, 2, vec![MataReal::new(0.0), MataReal::MISSING]).unwrap(),
        );
        assert_eq!(
            dim_sel_from_value_fast(&oob_then_miss, 5)
                .unwrap_err()
                .to_string(),
            dim_sel_from_value(&oob_then_miss, 5)
                .unwrap_err()
                .to_string()
        );
        let miss_then_oob = MataValue::RealMatrix(
            Matrix::from_vec(1, 2, vec![MataReal::MISSING, MataReal::new(99.0)]).unwrap(),
        );
        assert_eq!(
            dim_sel_from_value_fast(&miss_then_oob, 5)
                .unwrap_err()
                .to_string(),
            dim_sel_from_value(&miss_then_oob, 5)
                .unwrap_err()
                .to_string()
        );
        // Fractional truncation & exact boundary values (0.999..., 1.9, dim + 0.99, dim + 1.0, dim=0).
        for &(val, dim) in &[
            (1.9, 5usize),
            (5.999_999_999_999_999, 5),
            (0.999_999_999_999_999_9, 5),
            (6.0, 5),
            (-0.5, 5),
            (1.0, 0),
        ] {
            let mv = MataValue::RealMatrix(Matrix::scalar(MataReal::new(val)));
            let r_ref = dim_sel_from_value(&mv, dim);
            let r_fast = dim_sel_from_value_fast(&mv, dim);
            assert_eq!(r_fast.is_ok(), r_ref.is_ok(), "val={val} dim={dim}");
            match (r_fast, r_ref) {
                (Ok(a), Ok(b)) => assert_eq!(format!("{a:?}"), format!("{b:?}")),
                (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
                _ => unreachable!(),
            }
        }
        let frac_vec = MataValue::RealMatrix(
            Matrix::from_vec(
                1,
                4,
                [2.9, 3.1, 1.5, 5.99]
                    .into_iter()
                    .map(MataReal::new)
                    .collect(),
            )
            .unwrap(),
        );
        assert!(matches!(
            dim_sel_from_value_fast(&frac_vec, 5).unwrap(),
            DimSel::List(ref v) if v == &[1, 2, 0, 4]
        ));
        let frac_oob_vec = MataValue::RealMatrix(
            Matrix::from_vec(
                1,
                4,
                [2.0, 4.0, 6.0, 1.0]
                    .into_iter()
                    .map(MataReal::new)
                    .collect(),
            )
            .unwrap(),
        );
        assert_eq!(
            dim_sel_from_value_fast(&frac_oob_vec, 5)
                .unwrap_err()
                .to_string(),
            dim_sel_from_value(&frac_oob_vec, 5)
                .unwrap_err()
                .to_string()
        );

        // 3. Exhaustive `(rows, cols)` parity against `select_matrix_dimsel` + `MissingState::None`.
        let mut pool = ScratchPool::default();
        let data: Vec<MataReal> = (0..42)
            .map(|i| MataReal::new(i as f64 * 0.5 - 3.0))
            .collect();
        let m_fin = RealMatrix::from_certified_vec(7, 6, data, false).unwrap();
        let mut m_miss_data = m_fin.as_slice().to_vec();
        m_miss_data[11] = MataReal::MISSING;
        let m_miss = Matrix::from_vec(7, 6, m_miss_data).unwrap();

        let row_sels = [
            DimSel::All,
            DimSel::One(3),
            DimSel::Range(1, 5),
            DimSel::Range(2, 2),
            DimSel::Range(0, 7),
            DimSel::List(vec![6, 0, 3, 3]),
            DimSel::List(vec![4]),
        ];
        let col_sels = [
            DimSel::All,
            DimSel::One(2),
            DimSel::Range(2, 3),
            DimSel::Range(1, 5),
            DimSel::Range(0, 6),
            DimSel::Range(3, 3),
            DimSel::List(vec![5, 1, 1, 0]),
            DimSel::List(vec![0]),
        ];

        for m in [&m_fin, &m_miss] {
            for rs in &row_sels {
                for cs in &col_sels {
                    let ref_m = select_matrix_dimsel(m, rs, cs).unwrap();
                    let fast_m =
                        select_real_matrix_dimsel_with_scratch(m, rs, cs, Some(&mut pool)).unwrap();
                    assert_eq!(fast_m.shape(), ref_m.shape());
                    assert_eq!(fast_m.as_slice(), ref_m.as_slice());
                    if m.missing_state() == MissingState::None && !fast_m.is_empty() {
                        assert_eq!(fast_m.missing_state(), MissingState::None);
                    }
                    pool.recycle_real_matrix(fast_m);
                }
            }
        }

        // 4. Pooled `Vec<usize>` index reuse, shrinking-matrix `validate_dimsel_with_hint` OOB
        // catch, and exhaustive `assign_elements_dimsel` `put_copy` parity vs reference loop.
        let mut idx_pool: Vec<Vec<usize>> = vec![Vec::with_capacity(16)];
        let pooled_sel =
            dim_sel_from_value_fast_with_pool(&noncontig, 10, Some(&mut idx_pool)).unwrap();
        assert!(idx_pool.is_empty());
        assert!(matches!(pooled_sel, DimSel::List(ref v) if v == &[1, 2, 2, 0, 4]));
        // Validated at dim=10: passes when actual dim >= 10, fails when shrunk to dim=4.
        assert!(validate_dimsel_with_hint(&pooled_sel, 10, 10, "row").is_ok());
        assert!(validate_dimsel_with_hint(&pooled_sel, 12, 10, "row").is_ok());
        assert!(validate_dimsel_with_hint(&pooled_sel, 4, 10, "row").is_err());

        for rs in &row_sels {
            for cs in &col_sels {
                let nr = rs.len(7);
                let nc = cs.len(6);
                let rhs = Matrix::from_vec(
                    nr,
                    nc,
                    (0..nr * nc)
                        .map(|i| MataReal::new(100.0 + i as f64))
                        .collect(),
                )
                .unwrap();
                let mut fast_t = MataValue::RealMatrix(m_fin.clone());
                assign_elements_dimsel_with_validated_bounds(
                    &mut fast_t,
                    rs,
                    7,
                    cs,
                    6,
                    MataValue::RealMatrix(rhs.clone()),
                )
                .unwrap();
                let mut ref_data = m_fin.as_slice().to_vec();
                for (a, r) in rs.iter(7).enumerate() {
                    for (b, c) in cs.iter(6).enumerate() {
                        ref_data[r * 6 + c] = rhs.as_slice()[a * nc + b];
                    }
                }
                let MataValue::RealMatrix(fast_rm) = fast_t else {
                    unreachable!()
                };
                assert_eq!(fast_rm.as_slice(), ref_data.as_slice());
            }
        }
    }
}
