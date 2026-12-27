//! Nonsymmetric real eigensystems, following the LAPACK 3.0 `dgeev` path step by step
//! (`dgebal` balancing, `dgehd2` Hessenberg reduction, `dorghr`, `dlahqr` Francis double-shift
//! QR, `dtrevc` eigenvectors with back-transformation, `dgebak`, unit-norm normalization).
//!
//! Black-box probes of StataNow/SE 19.5 show Mata's `eigensystem()` returns eigenvectors with
//! exactly LAPACK's signs and phases (each vector has unit length; a complex vector's largest
//! component is real), so the same algorithm is reproduced here rather than an arbitrary
//! eigen solver: signs, and the order `_eigen_la()` returns, are properties of the algorithm, not
//! of the matrix. They are those of LAPACK 3.0: balancing in powers of 8 by 1-norms, its plain
//! deflation test and its shifts. Mata scales but never permutes.
//!
//! Matrices are column-major `n x n` slices, indices 0-based.

// LAPACK's licence is in LICENSE-LAPACK. Loops keep its explicit index ranges so each step can be
// checked against the reference routine line by line.
#![allow(clippy::needless_range_loop)]

/// `dlamch('S')`: safe minimum.
const SAFMIN: f64 = f64::MIN_POSITIVE;
/// `dlamch('P')`: precision (`eps * base`).
const ULP: f64 = f64::EPSILON;

/// The eigenvalues `(wr, wi)` and requested eigenvectors (column-major; a complex pair `j`,
/// `j + 1` stores the real part in column `j` and the imaginary part in column `j + 1`).
pub(crate) struct Dgeev {
    pub wr: Vec<f64>,
    pub wi: Vec<f64>,
    pub vl: Option<Vec<f64>>,
    pub vr: Option<Vec<f64>>,
}

#[derive(Clone)]
struct Mat {
    n: usize,
    d: Vec<f64>,
}

impl Mat {
    fn try_zeros(n: usize) -> crate::error::MataResult<Self> {
        Ok(Self {
            n,
            d: crate::value::alloc_filled(n, n, 0.0)?,
        })
    }
    #[inline]
    fn g(&self, i: usize, j: usize) -> f64 {
        self.d[i + j * self.n]
    }
    #[inline]
    fn s(&mut self, i: usize, j: usize, v: f64) {
        self.d[i + j * self.n] = v;
    }
}

fn dnrm2(v: impl Iterator<Item = f64>) -> f64 {
    let mut scale = 0.0f64;
    let mut ssq = 1.0f64;
    for x in v {
        if x != 0.0 {
            let a = x.abs();
            if scale < a {
                ssq = 1.0 + ssq * (scale / a) * (scale / a);
                scale = a;
            } else {
                ssq += (a / scale) * (a / scale);
            }
        }
    }
    scale * ssq.sqrt()
}

fn dlapy2(x: f64, y: f64) -> f64 {
    let (xa, ya) = (x.abs(), y.abs());
    let w = xa.max(ya);
    let z = xa.min(ya);
    if z == 0.0 || w > f64::MAX {
        w
    } else {
        w * (1.0 + (z / w) * (z / w)).sqrt()
    }
}

fn sign(a: f64, b: f64) -> f64 {
    if b >= 0.0 { a.abs() } else { -a.abs() }
}

/// `dlarfg`: an elementary reflector `H` with `H * (alpha; x) = (beta; 0)`. Returns `tau`;
/// `alpha` becomes `beta` and `x` the reflector's tail.
fn dlarfg(alpha: &mut f64, x: &mut [f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let xnorm = dnrm2(x.iter().copied());
    if xnorm == 0.0 {
        return 0.0;
    }
    let mut beta = -sign(dlapy2(*alpha, xnorm), *alpha);
    let safmin = SAFMIN / (f64::EPSILON / 2.0);
    let mut knt = 0;
    if beta.abs() < safmin {
        let rsafmn = 1.0 / safmin;
        loop {
            knt += 1;
            for v in x.iter_mut() {
                *v *= rsafmn;
            }
            beta *= rsafmn;
            *alpha *= rsafmn;
            if beta.abs() >= safmin || knt >= 20 {
                break;
            }
        }
        let xnorm = dnrm2(x.iter().copied());
        beta = -sign(dlapy2(*alpha, xnorm), *alpha);
    }
    let tau = (beta - *alpha) / beta;
    let scal = 1.0 / (*alpha - beta);
    for v in x.iter_mut() {
        *v *= scal;
    }
    for _ in 0..knt {
        beta *= safmin;
    }
    *alpha = beta;
    tau
}

/// Apply `H = I - tau v v'` from the left to rows `r0..r0+len(v)`, columns `c0..c1` of `a`.
fn dlarf_left(a: &mut Mat, v: &[f64], tau: f64, r0: usize, c0: usize, c1: usize) {
    if tau == 0.0 {
        return;
    }
    for j in c0..c1 {
        let mut w = 0.0;
        for (k, vk) in v.iter().enumerate() {
            w += a.g(r0 + k, j) * vk;
        }
        for (k, vk) in v.iter().enumerate() {
            let x = a.g(r0 + k, j) - vk * (tau * w);
            a.s(r0 + k, j, x);
        }
    }
}

/// Apply `H = I - tau v v'` from the right to rows `r0..r1`, columns `c0..c0+len(v)`, using
/// caller-provided scratch `w` (length `>= r1 - r0`).
fn dlarf_right(a: &mut Mat, v: &[f64], tau: f64, r0: usize, r1: usize, c0: usize, w: &mut [f64]) {
    if tau == 0.0 {
        return;
    }
    let w = &mut w[..(r1 - r0)];
    w.fill(0.0);
    for (k, vk) in v.iter().enumerate() {
        for i in r0..r1 {
            w[i - r0] += a.g(i, c0 + k) * vk;
        }
    }
    for (k, vk) in v.iter().enumerate() {
        let tv = tau * vk;
        for i in r0..r1 {
            let x = a.g(i, c0 + k) - w[i - r0] * tv;
            a.s(i, c0 + k, x);
        }
    }
}

/// `dgebal('S')`: scale rows and columns by powers of 8. Returns the scale factors.
fn dgebal(a: &mut Mat) -> crate::error::MataResult<Vec<f64>> {
    let n = a.n;
    let mut scale = crate::value::alloc_filled(1, n, 1.0)?;
    let radix = 8.0f64;
    let sfmin1 = SAFMIN / ULP;
    let sfmax1 = 1.0 / sfmin1;
    let sfmin2 = sfmin1 * radix;
    let sfmax2 = 1.0 / sfmin2;
    let mut noconv = true;
    while noconv {
        noconv = false;
        for i in 0..n {
            let others = || (0..n).filter(|&j| j != i);
            let mut c = others().map(|r| a.g(r, i).abs()).sum::<f64>();
            let mut r = others().map(|c| a.g(i, c).abs()).sum::<f64>();
            let mut ca = others().map(|r| a.g(r, i).abs()).fold(0.0, f64::max);
            let mut ra = others().map(|c| a.g(i, c).abs()).fold(0.0, f64::max);
            if c == 0.0 || r == 0.0 {
                continue;
            }
            if (c + ca + r + ra).is_nan() {
                return Ok(scale);
            }
            let mut g = r / radix;
            let mut f = 1.0f64;
            let s = c + r;
            while c < g && f.max(c).max(ca) < sfmax2 && r.min(g).min(ra) > sfmin2 {
                f *= radix;
                c *= radix;
                ca *= radix;
                r /= radix;
                g /= radix;
                ra /= radix;
            }
            g = c / radix;
            while g >= r && r.max(ra) < sfmax2 && f.min(c).min(g).min(ca) > sfmin2 {
                f /= radix;
                c /= radix;
                g /= radix;
                ca /= radix;
                r *= radix;
                ra *= radix;
            }
            if c + r >= 0.95 * s {
                continue;
            }
            if f < 1.0 && scale[i] < 1.0 && f * scale[i] <= sfmin1 {
                continue;
            }
            if f > 1.0 && scale[i] > 1.0 && scale[i] >= sfmax1 / f {
                continue;
            }
            let g = 1.0 / f;
            scale[i] *= f;
            noconv = true;
            for cc in 0..n {
                let x = a.g(i, cc) * g;
                a.s(i, cc, x);
            }
            for rr in 0..n {
                let x = a.g(rr, i) * f;
                a.s(rr, i, x);
            }
        }
    }
    Ok(scale)
}

/// `dgehd2`: reduce rows/columns `ilo..=ihi` to upper Hessenberg form; returns `tau`.
fn dgehd2(a: &mut Mat, ilo: usize, ihi: usize) -> crate::error::MataResult<Vec<f64>> {
    let n = a.n;
    let mut tau = crate::value::alloc_filled(1, n.saturating_sub(1), 0.0)?;
    if ihi == 0 {
        return Ok(tau);
    }
    let mut v = crate::value::alloc_elements(1, n)?;
    let mut w = crate::value::alloc_filled(1, n, 0.0)?;
    for i in ilo..ihi {
        // Reflector annihilating A(i+2:ihi, i).
        let mut alpha = a.g(i + 1, i);
        v.clear();
        v.push(1.0);
        for r in (i + 2)..=ihi {
            v.push(a.g(r, i));
        }
        let t = dlarfg(&mut alpha, &mut v[1..]);
        tau[i] = t;
        for (k, r) in ((i + 2)..=ihi).enumerate() {
            a.s(r, i, v[k + 1]);
        }
        // From the right to A(0:ihi, i+1:ihi), from the left to A(i+1:ihi, i+1:n).
        dlarf_right(a, &v, t, 0, ihi + 1, i + 1, &mut w);
        dlarf_left(a, &v, t, i + 1, i + 1, n);
        a.s(i + 1, i, alpha);
    }
    Ok(tau)
}

/// `dorghr` (+ `dorg2r`): the orthogonal `Q` of the Hessenberg reduction.
fn dorghr(h: &Mat, ilo: usize, ihi: usize, tau: &[f64]) -> crate::error::MataResult<Mat> {
    let n = h.n;
    let mut q = Mat::try_zeros(n)?;
    for j in 0..n {
        q.s(j, j, 1.0);
    }
    let nh = ihi.saturating_sub(ilo);
    if nh == 0 {
        return Ok(q);
    }
    // Reflector k (k = ilo..ihi-1) has v = (1, H(k+2..=ihi, k)) acting on rows k+1..=ihi.
    // dorg2r on the nh x nh block at (ilo+1, ilo+1), applied in reverse order.
    let m = nh;
    let off = ilo + 1;
    let mut b = Mat::try_zeros(m)?;
    // Initial: columns become the reflector vectors (shifted).
    for jj in 0..m {
        let k = ilo + jj;
        for ii in (jj + 1)..m {
            b.s(ii, jj, h.g(off + ii, k));
        }
    }
    let mut v = crate::value::alloc_elements(1, m)?;
    for i in (0..m).rev() {
        let t = tau[ilo + i];
        if i + 1 < m {
            b.s(i, i, 1.0);
            v.clear();
            for r in i..m {
                v.push(b.g(r, i));
            }
            dlarf_left(&mut b, &v, t, i, i + 1, m);
        }
        for r in (i + 1)..m {
            let x = b.g(r, i) * -t;
            b.s(r, i, x);
        }
        b.s(i, i, 1.0 - t);
        for r in 0..i {
            b.s(r, i, 0.0);
        }
    }
    for jj in 0..m {
        for ii in 0..m {
            q.s(off + ii, off + jj, b.g(ii, jj));
        }
    }
    Ok(q)
}

/// `dlanv2`: standardized Schur factorization of a real 2 x 2 block. Returns
/// `(a, b, c, d, rt1r, rt1i, rt2r, rt2i, cs, sn)`.
#[allow(clippy::many_single_char_names)]
fn dlanv2(
    mut a: f64,
    mut b: f64,
    mut c: f64,
    mut d: f64,
) -> (f64, f64, f64, f64, f64, f64, f64, f64, f64, f64) {
    let multpl = 4.0;
    let eps = ULP;
    // base ** int(log(safmin / eps) / log(base) / 2) = 2 ** int(-970 / 2).
    let safmn2 = 2f64.powi(-485);
    let safmx2 = 1.0 / safmn2;
    let (mut cs, mut sn);
    if c == 0.0 {
        cs = 1.0;
        sn = 0.0;
    } else if b == 0.0 {
        cs = 0.0;
        sn = 1.0;
        std::mem::swap(&mut a, &mut d);
        b = -c;
        c = 0.0;
    } else if a - d == 0.0 && sign(1.0, b) != sign(1.0, c) {
        cs = 1.0;
        sn = 0.0;
    } else {
        let mut temp = a - d;
        let mut p = 0.5 * temp;
        let bcmax = b.abs().max(c.abs());
        let bcmis = b.abs().min(c.abs()) * sign(1.0, b) * sign(1.0, c);
        let mut scale = p.abs().max(bcmax);
        let mut z = (p / scale) * p + (bcmax / scale) * bcmis;
        if z >= multpl * eps {
            // Real eigenvalues.
            z = p + sign(scale.sqrt() * z.sqrt(), p);
            a = d + z;
            d -= (bcmax / z) * bcmis;
            let tau = dlapy2(c, z);
            cs = z / tau;
            sn = c / tau;
            b -= c;
            c = 0.0;
        } else {
            // Complex or nearly equal real eigenvalues: make the diagonal equal.
            let mut count = 0;
            let mut sigma = b + c;
            loop {
                count += 1;
                scale = temp.abs().max(sigma.abs());
                if scale >= safmx2 {
                    sigma *= safmn2;
                    temp *= safmn2;
                    if count <= 20 {
                        continue;
                    }
                }
                if scale <= safmn2 {
                    sigma *= safmx2;
                    temp *= safmx2;
                    if count <= 20 {
                        continue;
                    }
                }
                break;
            }
            p = 0.5 * temp;
            let mut tau = dlapy2(sigma, temp);
            cs = (0.5 * (1.0 + sigma.abs() / tau)).sqrt();
            sn = -(p / (tau * cs)) * sign(1.0, sigma);
            let aa = a * cs + b * sn;
            let bb = -a * sn + b * cs;
            let cc = c * cs + d * sn;
            let dd = -c * sn + d * cs;
            a = aa * cs + cc * sn;
            b = bb * cs + dd * sn;
            c = -aa * sn + cc * cs;
            d = -bb * sn + dd * cs;
            temp = 0.5 * (a + d);
            a = temp;
            d = temp;
            if c != 0.0 {
                if b != 0.0 {
                    if sign(1.0, b) == sign(1.0, c) {
                        // Real eigenvalues: reduce to upper triangular form.
                        let sab = b.abs().sqrt();
                        let sac = c.abs().sqrt();
                        p = sign(sab * sac, c);
                        tau = 1.0 / (b + c).abs().sqrt();
                        a = temp + p;
                        d = temp - p;
                        b -= c;
                        c = 0.0;
                        let cs1 = sab * tau;
                        let sn1 = sac * tau;
                        let t = cs * cs1 - sn * sn1;
                        sn = cs * sn1 + sn * cs1;
                        cs = t;
                    }
                } else {
                    b = -c;
                    c = 0.0;
                    let t = cs;
                    cs = -sn;
                    sn = t;
                }
            }
        }
    }
    let rt1r = a;
    let rt2r = d;
    let (rt1i, rt2i) = if c == 0.0 {
        (0.0, 0.0)
    } else {
        let v = b.abs().sqrt() * c.abs().sqrt();
        (v, -v)
    };
    (a, b, c, d, rt1r, rt1i, rt2r, rt2i, cs, sn)
}

/// Zero-allocation `drot` across two rows `r1, r2` over columns `cols`.
fn drot_rows(h: &mut Mat, r1: usize, r2: usize, cols: impl Iterator<Item = usize>, c: f64, s: f64) {
    for j in cols {
        let x = h.g(r1, j);
        let y = h.g(r2, j);
        h.s(r1, j, c * x + s * y);
        h.s(r2, j, c * y - s * x);
    }
}

/// Zero-allocation `drot` across two columns `c1, c2` over rows `rows`.
fn drot_cols(h: &mut Mat, c1: usize, c2: usize, rows: impl Iterator<Item = usize>, c: f64, s: f64) {
    for r in rows {
        let x = h.g(r, c1);
        let y = h.g(r, c2);
        h.s(r, c1, c * x + s * y);
        h.s(r, c2, c * y - s * x);
    }
}

/// `dlahqr`: eigenvalues (and with `wantt` the Schur form, with `z` the Schur vectors) of
/// the Hessenberg matrix `h` in rows/columns `ilo..=ihi`. `Err(info)` when QR fails.
#[allow(clippy::too_many_lines)]
fn dlahqr(
    wantt: bool,
    h: &mut Mat,
    ilo: usize,
    ihi: usize,
    wr: &mut [f64],
    wi: &mut [f64],
    mut z: Option<&mut Mat>,
) -> Result<(), usize> {
    let n = h.n;
    if n == 0 {
        return Ok(());
    }
    if ilo == ihi {
        wr[ilo] = h.g(ilo, ilo);
        wi[ilo] = 0.0;
        return Ok(());
    }
    for j in ilo..ihi.saturating_sub(2) {
        h.s(j + 2, j, 0.0);
        h.s(j + 3, j, 0.0);
    }
    if ilo + 2 <= ihi {
        h.s(ihi, ihi - 2, 0.0);
    }
    let nh = ihi - ilo + 1;
    let smlnum = SAFMIN * (nh as f64 / ULP);
    let (mut i1, mut i2) = (0usize, n - 1);
    let itmax = 30 * nh.max(10);
    let (dat1, dat2) = (0.75f64, -0.4375f64);
    let mut i = ihi as isize;
    loop {
        if i < ilo as isize {
            return Ok(());
        }
        let iu = i as usize;
        let mut l = ilo;
        let mut converged = false;
        for its in 0..=itmax {
            // Look for a single small subdiagonal element.
            let mut k = iu;
            while k > l {
                let mut tst = h.g(k - 1, k - 1).abs() + h.g(k, k).abs();
                if tst == 0.0 {
                    // The 1-norm of the active block.
                    let column = |j: usize| (l..=(j + 1).min(iu)).map(move |r| (r, j));
                    tst = (l..=iu)
                        .map(|j| column(j).map(|(r, j)| h.g(r, j).abs()).sum::<f64>())
                        .fold(0.0, f64::max);
                }
                if h.g(k, k - 1).abs() <= smlnum.max(ULP * tst) {
                    break;
                }
                k -= 1;
            }
            l = k;
            if l > ilo {
                h.s(l, l - 1, 0.0);
            }
            if l + 1 >= iu {
                converged = true;
                break;
            }
            if !wantt {
                i1 = l;
                i2 = iu;
            }
            // The shifts: the last 2 x 2 block, with Wilkinson's shift twice for real roots.
            let mut h44 = h.g(iu, iu);
            let mut h33 = h.g(iu - 1, iu - 1);
            let mut h43h34 = h.g(iu, iu - 1) * h.g(iu - 1, iu);
            if its == 10 || its == 20 {
                let s = h.g(iu, iu - 1).abs() + h.g(iu - 1, iu - 2).abs();
                h44 += dat1 * s;
                h33 = h44;
                h43h34 = dat2 * s * s;
            } else {
                let half = (h33 - h44) * 0.5;
                let disc = half * half + h43h34;
                if disc > 0.0 {
                    let ave = 0.5 * (h33 + h44);
                    let far = sign(disc.sqrt(), ave) + ave;
                    h44 = if h33.abs() > h44.abs() {
                        (h33 * h44 - h43h34) / far
                    } else {
                        far
                    };
                    h33 = h44;
                    h43h34 = 0.0;
                }
            }
            // Look for two consecutive small subdiagonal elements.
            let mut v = [0.0f64; 3];
            let mut m = iu - 2;
            loop {
                let (h11, h22) = (h.g(m, m), h.g(m + 1, m + 1));
                let (h33s, h44s) = (h33 - h11, h44 - h11);
                v[0] = (h33s * h44s - h43h34) / h.g(m + 1, m) + h.g(m, m + 1);
                v[1] = h22 - h11 - h33s - h44s;
                v[2] = h.g(m + 2, m + 1);
                let s = v[0].abs() + v[1].abs() + v[2].abs();
                v = v.map(|x| x / s);
                if m == l {
                    break;
                }
                let tst = v[0].abs() * (h.g(m - 1, m - 1).abs() + h11.abs() + h22.abs());
                if h.g(m, m - 1).abs() * (v[1].abs() + v[2].abs()) <= ULP * tst {
                    break;
                }
                m -= 1;
            }
            // Double-shift QR step.
            for k in m..iu {
                let nr = 3.min(iu - k + 1);
                if k > m {
                    for (t, vt) in v.iter_mut().enumerate().take(nr) {
                        *vt = h.g(k + t, k - 1);
                    }
                }
                let (head, tail) = v.split_at_mut(1);
                let t1 = dlarfg(&mut head[0], &mut tail[..nr - 1]);
                if k > m {
                    h.s(k, k - 1, v[0]);
                    h.s(k + 1, k - 1, 0.0);
                    if k + 1 < iu {
                        h.s(k + 2, k - 1, 0.0);
                    }
                } else if m > l {
                    let x = h.g(k, k - 1) * (1.0 - t1);
                    h.s(k, k - 1, x);
                }
                let v2 = v[1];
                let t2 = t1 * v2;
                if nr == 3 {
                    let v3 = v[2];
                    let t3 = t1 * v3;
                    for j in k..=i2 {
                        let sum = h.g(k, j) + v2 * h.g(k + 1, j) + v3 * h.g(k + 2, j);
                        h.s(k, j, h.g(k, j) - sum * t1);
                        h.s(k + 1, j, h.g(k + 1, j) - sum * t2);
                        h.s(k + 2, j, h.g(k + 2, j) - sum * t3);
                    }
                    for j in i1..=(k + 3).min(iu) {
                        let sum = h.g(j, k) + v2 * h.g(j, k + 1) + v3 * h.g(j, k + 2);
                        h.s(j, k, h.g(j, k) - sum * t1);
                        h.s(j, k + 1, h.g(j, k + 1) - sum * t2);
                        h.s(j, k + 2, h.g(j, k + 2) - sum * t3);
                    }
                    if let Some(z) = z.as_deref_mut() {
                        for j in ilo..=ihi {
                            let sum = z.g(j, k) + v2 * z.g(j, k + 1) + v3 * z.g(j, k + 2);
                            z.s(j, k, z.g(j, k) - sum * t1);
                            z.s(j, k + 1, z.g(j, k + 1) - sum * t2);
                            z.s(j, k + 2, z.g(j, k + 2) - sum * t3);
                        }
                    }
                } else if nr == 2 {
                    for j in k..=i2 {
                        let sum = h.g(k, j) + v2 * h.g(k + 1, j);
                        h.s(k, j, h.g(k, j) - sum * t1);
                        h.s(k + 1, j, h.g(k + 1, j) - sum * t2);
                    }
                    for j in i1..=iu {
                        let sum = h.g(j, k) + v2 * h.g(j, k + 1);
                        h.s(j, k, h.g(j, k) - sum * t1);
                        h.s(j, k + 1, h.g(j, k + 1) - sum * t2);
                    }
                    if let Some(z) = z.as_deref_mut() {
                        for j in ilo..=ihi {
                            let sum = z.g(j, k) + v2 * z.g(j, k + 1);
                            z.s(j, k, z.g(j, k) - sum * t1);
                            z.s(j, k + 1, z.g(j, k + 1) - sum * t2);
                        }
                    }
                }
            }
        }
        if !converged {
            return Err(iu + 1);
        }
        if l == iu {
            wr[iu] = h.g(iu, iu);
            wi[iu] = 0.0;
        } else if l + 1 == iu {
            let (a, b, c, d, rt1r, rt1i, rt2r, rt2i, cs, sn) = dlanv2(
                h.g(iu - 1, iu - 1),
                h.g(iu - 1, iu),
                h.g(iu, iu - 1),
                h.g(iu, iu),
            );
            h.s(iu - 1, iu - 1, a);
            h.s(iu - 1, iu, b);
            h.s(iu, iu - 1, c);
            h.s(iu, iu, d);
            wr[iu - 1] = rt1r;
            wi[iu - 1] = rt1i;
            wr[iu] = rt2r;
            wi[iu] = rt2i;
            if wantt {
                if i2 > iu {
                    drot_rows(h, iu - 1, iu, (iu + 1)..=i2, cs, sn);
                }
                drot_cols(h, iu - 1, iu, i1..(iu - 1), cs, sn);
            }
            if let Some(z) = z.as_deref_mut() {
                drot_cols(z, iu - 1, iu, ilo..=ihi, cs, sn);
            }
        }
        i = l as isize - 1;
    }
}

/// `dladiv`: `(a + ib) / (c + id)`.
fn dladiv(a: f64, b: f64, c: f64, d: f64) -> (f64, f64) {
    if d.abs() < c.abs() {
        let e = d / c;
        let f = c + d * e;
        ((a + b * e) / f, (b - a * e) / f)
    } else {
        let e = c / d;
        let f = d + c * e;
        ((b + a * e) / f, (-a + b * e) / f)
    }
}

/// `dlaln2` with `ca = d1 = d2 = 1`: solve `(A - (wr + i wi)) X = s B` (or with `A'`) for a
/// 1 x 1 or 2 x 2 `A`. `b` and the result are `[re1, re2, im1, im2]` (column-major 2 x 2,
/// the second column being the imaginary part when `nw == 2`). Returns `(x, scale, xnorm)`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn dlaln2(
    ltrans: bool,
    na: usize,
    nw: usize,
    smin: f64,
    a: [[f64; 2]; 2],
    b: [f64; 4],
    wr: f64,
    wi: f64,
) -> ([f64; 4], f64, f64) {
    let zswap = [false, false, true, true];
    let rswap = [false, true, false, true];
    // IPIVOT(4,4), column-major DATA.
    let ipivot: [[usize; 4]; 4] = [[0, 1, 2, 3], [1, 0, 3, 2], [2, 3, 0, 1], [3, 2, 1, 0]];
    let smlnum = 2.0 * SAFMIN;
    let bignum = 1.0 / smlnum;
    let smini = smin.max(smlnum);
    let mut scale = 1.0;
    let mut x = [0.0f64; 4];
    if na == 1 {
        if nw == 1 {
            let mut csr = a[0][0] - wr;
            let mut cnorm = csr.abs();
            if cnorm < smini {
                csr = smini;
                cnorm = smini;
            }
            let bnorm = b[0].abs();
            if cnorm < 1.0 && bnorm > 1.0 && bnorm > bignum * cnorm {
                scale = 1.0 / bnorm;
            }
            x[0] = (b[0] * scale) / csr;
            return (x, scale, x[0].abs());
        }
        let mut csr = a[0][0] - wr;
        let mut csi = -wi;
        let mut cnorm = csr.abs() + csi.abs();
        if cnorm < smini {
            csr = smini;
            csi = 0.0;
            cnorm = smini;
        }
        let bnorm = b[0].abs() + b[2].abs();
        if cnorm < 1.0 && bnorm > 1.0 && bnorm > bignum * cnorm {
            scale = 1.0 / bnorm;
        }
        let (xr, xi) = dladiv(scale * b[0], scale * b[2], csr, csi);
        x[0] = xr;
        x[2] = xi;
        return (x, scale, xr.abs() + xi.abs());
    }
    // 2 x 2: C = A - w (or A' - w), CRV column-major.
    let mut cr = [[0.0f64; 2]; 2];
    cr[0][0] = a[0][0] - wr;
    cr[1][1] = a[1][1] - wr;
    if ltrans {
        cr[0][1] = a[1][0];
        cr[1][0] = a[0][1];
    } else {
        cr[1][0] = a[1][0];
        cr[0][1] = a[0][1];
    }
    let crv = [cr[0][0], cr[1][0], cr[0][1], cr[1][1]];
    if nw == 1 {
        let mut cmax = 0.0;
        let mut icmax = usize::MAX;
        for (j, c) in crv.iter().enumerate() {
            if c.abs() > cmax {
                cmax = c.abs();
                icmax = j;
            }
        }
        if cmax < smini {
            let bnorm = b[0].abs().max(b[1].abs());
            if smini < 1.0 && bnorm > 1.0 && bnorm > bignum * smini {
                scale = 1.0 / bnorm;
            }
            let temp = scale / smini;
            x[0] = temp * b[0];
            x[1] = temp * b[1];
            return (x, scale, temp * bnorm);
        }
        let ur11 = crv[icmax];
        let cr21 = crv[ipivot[icmax][1]];
        let ur12 = crv[ipivot[icmax][2]];
        let cr22 = crv[ipivot[icmax][3]];
        let ur11r = 1.0 / ur11;
        let lr21 = ur11r * cr21;
        let mut ur22 = cr22 - ur12 * lr21;
        if ur22.abs() < smini {
            ur22 = smini;
        }
        let (br1, mut br2) = if rswap[icmax] {
            (b[1], b[0])
        } else {
            (b[0], b[1])
        };
        br2 -= lr21 * br1;
        let bbnd = (br1 * (ur22 * ur11r)).abs().max(br2.abs());
        if bbnd > 1.0 && ur22.abs() < 1.0 && bbnd >= bignum * ur22.abs() {
            scale = 1.0 / bbnd;
        }
        let xr2 = (br2 * scale) / ur22;
        let xr1 = (scale * br1) * ur11r - xr2 * (ur11r * ur12);
        if zswap[icmax] {
            x[0] = xr2;
            x[1] = xr1;
        } else {
            x[0] = xr1;
            x[1] = xr2;
        }
        let mut xnorm = xr1.abs().max(xr2.abs());
        if xnorm > 1.0 && cmax > 1.0 && xnorm > bignum / cmax {
            let temp = cmax / bignum;
            x[0] *= temp;
            x[1] *= temp;
            xnorm *= temp;
            scale *= temp;
        }
        return (x, scale, xnorm);
    }
    // Complex 2 x 2.
    let civ = [-wi, 0.0, 0.0, -wi];
    let mut cmax = 0.0;
    let mut icmax = usize::MAX;
    for j in 0..4 {
        if crv[j].abs() + civ[j].abs() > cmax {
            cmax = crv[j].abs() + civ[j].abs();
            icmax = j;
        }
    }
    if cmax < smini {
        let bnorm = (b[0].abs() + b[2].abs()).max(b[1].abs() + b[3].abs());
        if smini < 1.0 && bnorm > 1.0 && bnorm > bignum * smini {
            scale = 1.0 / bnorm;
        }
        let temp = scale / smini;
        for k in 0..4 {
            x[k] = temp * b[k];
        }
        return (x, scale, temp * bnorm);
    }
    let ur11 = crv[icmax];
    let ui11 = civ[icmax];
    let cr21 = crv[ipivot[icmax][1]];
    let ci21 = civ[ipivot[icmax][1]];
    let ur12 = crv[ipivot[icmax][2]];
    let ui12 = civ[ipivot[icmax][2]];
    let cr22 = crv[ipivot[icmax][3]];
    let ci22 = civ[ipivot[icmax][3]];
    let (ur11r, ui11r, lr21, li21, ur12s, ui12s, mut ur22, mut ui22);
    if icmax == 0 || icmax == 3 {
        if ur11.abs() > ui11.abs() {
            let temp = ui11 / ur11;
            ur11r = 1.0 / (ur11 * (1.0 + temp * temp));
            ui11r = -temp * ur11r;
        } else {
            let temp = ur11 / ui11;
            ui11r = -1.0 / (ui11 * (1.0 + temp * temp));
            ur11r = -temp * ui11r;
        }
        lr21 = cr21 * ur11r;
        li21 = cr21 * ui11r;
        ur12s = ur12 * ur11r;
        ui12s = ur12 * ui11r;
        ur22 = cr22 - ur12 * lr21;
        ui22 = ci22 - ur12 * li21;
    } else {
        ur11r = 1.0 / ur11;
        ui11r = 0.0;
        lr21 = cr21 * ur11r;
        li21 = ci21 * ur11r;
        ur12s = ur12 * ur11r;
        ui12s = ui12 * ur11r;
        ur22 = cr22 - ur12 * lr21 + ui12 * li21;
        ui22 = -ur12 * li21 - ui12 * lr21;
    }
    let u22abs = ur22.abs() + ui22.abs();
    if u22abs < smini {
        ur22 = smini;
        ui22 = 0.0;
    }
    let (mut br1, mut br2, mut bi1, mut bi2) = if rswap[icmax] {
        (b[1], b[0], b[3], b[2])
    } else {
        (b[0], b[1], b[2], b[3])
    };
    br2 = br2 - lr21 * br1 + li21 * bi1;
    bi2 = bi2 - li21 * br1 - lr21 * bi1;
    let bbnd = ((br1.abs() + bi1.abs()) * (u22abs * (ur11r.abs() + ui11r.abs())))
        .max(br2.abs() + bi2.abs());
    if bbnd > 1.0 && u22abs < 1.0 && bbnd >= bignum * u22abs {
        scale = 1.0 / bbnd;
        br1 *= scale;
        bi1 *= scale;
        br2 *= scale;
        bi2 *= scale;
    }
    let (xr2, xi2) = dladiv(br2, bi2, ur22, ui22);
    let xr1 = ur11r * br1 - ui11r * bi1 - ur12s * xr2 + ui12s * xi2;
    let xi1 = ui11r * br1 + ur11r * bi1 - ui12s * xr2 - ur12s * xi2;
    if zswap[icmax] {
        x = [xr2, xr1, xi2, xi1];
    } else {
        x = [xr1, xr2, xi1, xi2];
    }
    let mut xnorm = (xr1.abs() + xi1.abs()).max(xr2.abs() + xi2.abs());
    if xnorm > 1.0 && cmax > 1.0 && xnorm > bignum / cmax {
        let temp = cmax / bignum;
        for v in &mut x {
            *v *= temp;
        }
        xnorm *= temp;
        scale *= temp;
    }
    (x, scale, xnorm)
}

fn block2(t: &Mat, j: usize) -> [[f64; 2]; 2] {
    [
        [t.g(j, j), t.g(j, j + 1)],
        [t.g(j + 1, j), t.g(j + 1, j + 1)],
    ]
}

/// `dgemv('N')`: `y = beta * y + A[:, cols] * x` where `y` is column `yc` of `v`.
fn back_transform(v: &mut Mat, cols: std::ops::Range<usize>, x: &[f64], beta: f64, yc: usize) {
    let n = v.n;
    for i in 0..n {
        let y = beta * v.g(i, yc);
        v.s(i, yc, y);
    }
    for (k, j) in cols.enumerate() {
        let temp = x[k];
        if temp != 0.0 {
            for i in 0..n {
                let y = v.g(i, yc) + temp * v.g(i, j);
                v.s(i, yc, y);
            }
        }
    }
}

/// `dtrevc` right eigenvectors with back-transformation into `vr` (initially the Schur
/// vectors).
#[allow(clippy::too_many_lines)]
fn dtrevc_right(t: &Mat, vr: &mut Mat) -> crate::error::MataResult<()> {
    let n = t.n;
    let smlnum = SAFMIN * (n as f64 / ULP);
    let mut wre = crate::value::alloc_filled(1, n, 0.0f64)?;
    let mut wim = crate::value::alloc_filled(1, n, 0.0f64)?;
    let mut ip: i32 = 0;
    let mut ki = n;
    while ki > 0 {
        ki -= 1;
        if ki > 0 && t.g(ki, ki - 1) != 0.0 {
            ip = -1;
        }
        let wr = t.g(ki, ki);
        let wi = if ip != 0 {
            t.g(ki, ki - 1).abs().sqrt() * t.g(ki - 1, ki).abs().sqrt()
        } else {
            0.0
        };
        let smin = (ULP * (wr.abs() + wi.abs())).max(smlnum);
        if ip == 0 {
            let w = &mut wre;
            w.fill(0.0);
            w[ki] = 1.0;
            for k in 0..ki {
                w[k] = -t.g(k, ki);
            }
            let mut jnxt: isize = ki as isize - 1;
            let mut j: isize = ki as isize - 1;
            while j >= 0 {
                if j > jnxt {
                    j -= 1;
                    continue;
                }
                let ju = j as usize;
                let mut j1 = ju;
                jnxt = j - 1;
                if ju > 0 && t.g(ju, ju - 1) != 0.0 {
                    j1 = ju - 1;
                    jnxt = j - 2;
                }
                if j1 == ju {
                    let (x, scale, _) = dlaln2(
                        false,
                        1,
                        1,
                        smin,
                        [[t.g(ju, ju), 0.0], [0.0, 0.0]],
                        [w[ju], 0.0, 0.0, 0.0],
                        wr,
                        0.0,
                    );
                    if scale != 1.0 {
                        for v in w.iter_mut().take(ki + 1) {
                            *v *= scale;
                        }
                    }
                    w[ju] = x[0];
                    for r in 0..ju {
                        w[r] -= x[0] * t.g(r, ju);
                    }
                } else {
                    let (x, scale, _) = dlaln2(
                        false,
                        2,
                        1,
                        smin,
                        block2(t, ju - 1),
                        [w[ju - 1], w[ju], 0.0, 0.0],
                        wr,
                        0.0,
                    );
                    if scale != 1.0 {
                        for v in w.iter_mut().take(ki + 1) {
                            *v *= scale;
                        }
                    }
                    w[ju - 1] = x[0];
                    w[ju] = x[1];
                    for r in 0..(ju - 1) {
                        w[r] -= x[0] * t.g(r, ju - 1);
                    }
                    for r in 0..(ju - 1) {
                        w[r] -= x[1] * t.g(r, ju);
                    }
                }
                j = jnxt;
            }
            if ki > 0 {
                back_transform(vr, 0..ki, &w[..ki], w[ki], ki);
            }
            let mut imax = 0;
            for r in 0..n {
                if vr.g(r, ki).abs() > vr.g(imax, ki).abs() {
                    imax = r;
                }
            }
            let remax = 1.0 / vr.g(imax, ki).abs();
            for r in 0..n {
                let x = vr.g(r, ki) * remax;
                vr.s(r, ki, x);
            }
        } else {
            // Complex pair (ki-1, ki).
            wre.fill(0.0);
            wim.fill(0.0);
            if t.g(ki - 1, ki).abs() >= t.g(ki, ki - 1).abs() {
                wre[ki - 1] = 1.0;
                wim[ki] = wi / t.g(ki - 1, ki);
            } else {
                wre[ki - 1] = -wi / t.g(ki, ki - 1);
                wim[ki] = 1.0;
            }
            wre[ki] = 0.0;
            wim[ki - 1] = 0.0;
            for k in 0..(ki - 1) {
                wre[k] = -wre[ki - 1] * t.g(k, ki - 1);
                wim[k] = -wim[ki] * t.g(k, ki);
            }
            let mut jnxt: isize = ki as isize - 2;
            let mut j: isize = ki as isize - 2;
            while j >= 0 {
                if j > jnxt {
                    j -= 1;
                    continue;
                }
                let ju = j as usize;
                let mut j1 = ju;
                jnxt = j - 1;
                if ju > 0 && t.g(ju, ju - 1) != 0.0 {
                    j1 = ju - 1;
                    jnxt = j - 2;
                }
                if j1 == ju {
                    let (x, scale, _) = dlaln2(
                        false,
                        1,
                        2,
                        smin,
                        [[t.g(ju, ju), 0.0], [0.0, 0.0]],
                        [wre[ju], 0.0, wim[ju], 0.0],
                        wr,
                        wi,
                    );
                    if scale != 1.0 {
                        for k in 0..=ki {
                            wre[k] *= scale;
                            wim[k] *= scale;
                        }
                    }
                    wre[ju] = x[0];
                    wim[ju] = x[2];
                    for r in 0..ju {
                        wre[r] -= x[0] * t.g(r, ju);
                    }
                    for r in 0..ju {
                        wim[r] -= x[2] * t.g(r, ju);
                    }
                } else {
                    let (x, scale, _) = dlaln2(
                        false,
                        2,
                        2,
                        smin,
                        block2(t, ju - 1),
                        [wre[ju - 1], wre[ju], wim[ju - 1], wim[ju]],
                        wr,
                        wi,
                    );
                    if scale != 1.0 {
                        for k in 0..=ki {
                            wre[k] *= scale;
                            wim[k] *= scale;
                        }
                    }
                    wre[ju - 1] = x[0];
                    wre[ju] = x[1];
                    wim[ju - 1] = x[2];
                    wim[ju] = x[3];
                    for r in 0..(ju - 1) {
                        wre[r] -= x[0] * t.g(r, ju - 1);
                    }
                    for r in 0..(ju - 1) {
                        wre[r] -= x[1] * t.g(r, ju);
                    }
                    for r in 0..(ju - 1) {
                        wim[r] -= x[2] * t.g(r, ju - 1);
                    }
                    for r in 0..(ju - 1) {
                        wim[r] -= x[3] * t.g(r, ju);
                    }
                }
                j = jnxt;
            }
            if ki > 1 {
                back_transform(vr, 0..(ki - 1), &wre[..ki - 1], wre[ki - 1], ki - 1);
                back_transform(vr, 0..(ki - 1), &wim[..ki - 1], wim[ki], ki);
            } else {
                for r in 0..n {
                    let a = vr.g(r, ki - 1) * wre[ki - 1];
                    vr.s(r, ki - 1, a);
                    let b = vr.g(r, ki) * wim[ki];
                    vr.s(r, ki, b);
                }
            }
            let mut emax = 0.0f64;
            for r in 0..n {
                emax = emax.max(vr.g(r, ki - 1).abs() + vr.g(r, ki).abs());
            }
            let remax = 1.0 / emax;
            for r in 0..n {
                let a = vr.g(r, ki - 1) * remax;
                vr.s(r, ki - 1, a);
                let b = vr.g(r, ki) * remax;
                vr.s(r, ki, b);
            }
            // The pair's first column (ki - 1) is done too.
            ki -= 1;
            ip = 0;
        }
    }
    Ok(())
}

/// `dtrevc` left eigenvectors with back-transformation into `vl` (initially the Schur
/// vectors).
#[allow(clippy::too_many_lines)]
fn dtrevc_left(t: &Mat, vl: &mut Mat) -> crate::error::MataResult<()> {
    let n = t.n;
    let smlnum = SAFMIN * (n as f64 / ULP);
    let mut wre = crate::value::alloc_filled(1, n, 0.0f64)?;
    let mut wim = crate::value::alloc_filled(1, n, 0.0f64)?;
    let mut ki = 0usize;
    while ki < n {
        let pair = ki + 1 < n && t.g(ki + 1, ki) != 0.0;
        let wr = t.g(ki, ki);
        let wi = if pair {
            t.g(ki, ki + 1).abs().sqrt() * t.g(ki + 1, ki).abs().sqrt()
        } else {
            0.0
        };
        let smin = (ULP * (wr.abs() + wi.abs())).max(smlnum);
        if !pair {
            let w = &mut wre;
            w.fill(0.0);
            w[ki] = 1.0;
            for k in (ki + 1)..n {
                w[k] = -t.g(ki, k);
            }
            let mut jnxt = ki + 1;
            let mut j = ki + 1;
            while j < n {
                if j < jnxt {
                    j += 1;
                    continue;
                }
                let mut j2 = j;
                jnxt = j + 1;
                if j + 1 < n && t.g(j + 1, j) != 0.0 {
                    j2 = j + 1;
                    jnxt = j + 2;
                }
                if j2 == j {
                    let mut dot = 0.0;
                    for r in (ki + 1)..j {
                        dot += t.g(r, j) * w[r];
                    }
                    w[j] -= dot;
                    let (x, scale, _) = dlaln2(
                        false,
                        1,
                        1,
                        smin,
                        [[t.g(j, j), 0.0], [0.0, 0.0]],
                        [w[j], 0.0, 0.0, 0.0],
                        wr,
                        0.0,
                    );
                    if scale != 1.0 {
                        for v in w.iter_mut().skip(ki) {
                            *v *= scale;
                        }
                    }
                    w[j] = x[0];
                } else {
                    let mut d1 = 0.0;
                    let mut d2 = 0.0;
                    for r in (ki + 1)..j {
                        d1 += t.g(r, j) * w[r];
                        d2 += t.g(r, j + 1) * w[r];
                    }
                    w[j] -= d1;
                    w[j + 1] -= d2;
                    let (x, scale, _) = dlaln2(
                        true,
                        2,
                        1,
                        smin,
                        block2(t, j),
                        [w[j], w[j + 1], 0.0, 0.0],
                        wr,
                        0.0,
                    );
                    if scale != 1.0 {
                        for v in w.iter_mut().skip(ki) {
                            *v *= scale;
                        }
                    }
                    w[j] = x[0];
                    w[j + 1] = x[1];
                }
                j = jnxt;
            }
            if ki + 1 < n {
                back_transform(vl, (ki + 1)..n, &w[ki + 1..], w[ki], ki);
            }
            let mut imax = 0;
            for r in 0..n {
                if vl.g(r, ki).abs() > vl.g(imax, ki).abs() {
                    imax = r;
                }
            }
            let remax = 1.0 / vl.g(imax, ki).abs();
            for r in 0..n {
                let x = vl.g(r, ki) * remax;
                vl.s(r, ki, x);
            }
            ki += 1;
        } else {
            wre.fill(0.0);
            wim.fill(0.0);
            if t.g(ki, ki + 1).abs() >= t.g(ki + 1, ki).abs() {
                wre[ki] = wi / t.g(ki, ki + 1);
                wim[ki + 1] = 1.0;
            } else {
                wre[ki] = 1.0;
                wim[ki + 1] = -wi / t.g(ki + 1, ki);
            }
            wre[ki + 1] = 0.0;
            wim[ki] = 0.0;
            for k in (ki + 2)..n {
                wre[k] = -wre[ki] * t.g(ki, k);
                wim[k] = -wim[ki + 1] * t.g(ki + 1, k);
            }
            let mut jnxt = ki + 2;
            let mut j = ki + 2;
            while j < n {
                if j < jnxt {
                    j += 1;
                    continue;
                }
                let mut j2 = j;
                jnxt = j + 1;
                if j + 1 < n && t.g(j + 1, j) != 0.0 {
                    j2 = j + 1;
                    jnxt = j + 2;
                }
                if j2 == j {
                    let mut dr = 0.0;
                    let mut di = 0.0;
                    for r in (ki + 2)..j {
                        dr += t.g(r, j) * wre[r];
                        di += t.g(r, j) * wim[r];
                    }
                    wre[j] -= dr;
                    wim[j] -= di;
                    let (x, scale, _) = dlaln2(
                        false,
                        1,
                        2,
                        smin,
                        [[t.g(j, j), 0.0], [0.0, 0.0]],
                        [wre[j], 0.0, wim[j], 0.0],
                        wr,
                        -wi,
                    );
                    if scale != 1.0 {
                        for k in ki..n {
                            wre[k] *= scale;
                            wim[k] *= scale;
                        }
                    }
                    wre[j] = x[0];
                    wim[j] = x[2];
                } else {
                    let (mut d1, mut d2, mut d3, mut d4) = (0.0, 0.0, 0.0, 0.0);
                    for r in (ki + 2)..j {
                        d1 += t.g(r, j) * wre[r];
                        d2 += t.g(r, j) * wim[r];
                        d3 += t.g(r, j + 1) * wre[r];
                        d4 += t.g(r, j + 1) * wim[r];
                    }
                    wre[j] -= d1;
                    wim[j] -= d2;
                    wre[j + 1] -= d3;
                    wim[j + 1] -= d4;
                    let (x, scale, _) = dlaln2(
                        true,
                        2,
                        2,
                        smin,
                        block2(t, j),
                        [wre[j], wre[j + 1], wim[j], wim[j + 1]],
                        wr,
                        -wi,
                    );
                    if scale != 1.0 {
                        for k in ki..n {
                            wre[k] *= scale;
                            wim[k] *= scale;
                        }
                    }
                    wre[j] = x[0];
                    wim[j] = x[2];
                    wre[j + 1] = x[1];
                    wim[j + 1] = x[3];
                }
                j = jnxt;
            }
            if ki + 2 < n {
                back_transform(vl, (ki + 2)..n, &wre[ki + 2..], wre[ki], ki);
                back_transform(vl, (ki + 2)..n, &wim[ki + 2..], wim[ki + 1], ki + 1);
            } else {
                for r in 0..n {
                    let a = vl.g(r, ki) * wre[ki];
                    vl.s(r, ki, a);
                    let b = vl.g(r, ki + 1) * wim[ki + 1];
                    vl.s(r, ki + 1, b);
                }
            }
            let mut emax = 0.0f64;
            for r in 0..n {
                emax = emax.max(vl.g(r, ki).abs() + vl.g(r, ki + 1).abs());
            }
            let remax = 1.0 / emax;
            for r in 0..n {
                let a = vl.g(r, ki) * remax;
                vl.s(r, ki, a);
                let b = vl.g(r, ki + 1) * remax;
                vl.s(r, ki + 1, b);
            }
            ki += 2;
        }
    }
    Ok(())
}

/// `dgebak`: undo the balancing on eigenvector rows.
fn dgebak(v: &mut Mat, scale: &[f64], right: bool) {
    for (i, &scale) in scale.iter().enumerate() {
        let s = if right { scale } else { 1.0 / scale };
        for j in 0..v.n {
            let x = v.g(i, j) * s;
            v.s(i, j, x);
        }
    }
}

/// Unit 2-norm per eigenvector; a complex vector rotated so its largest component is real.
fn normalize(v: &mut Mat, wi: &[f64]) {
    let n = v.n;
    let mut i = 0;
    while i < n {
        if wi[i] == 0.0 {
            let scl = 1.0 / dnrm2((0..n).map(|r| v.g(r, i)));
            for r in 0..n {
                let x = v.g(r, i) * scl;
                v.s(r, i, x);
            }
            i += 1;
        } else if wi[i] > 0.0 {
            let scl = 1.0
                / dlapy2(
                    dnrm2((0..n).map(|r| v.g(r, i))),
                    dnrm2((0..n).map(|r| v.g(r, i + 1))),
                );
            for r in 0..n {
                let a = v.g(r, i) * scl;
                v.s(r, i, a);
                let b = v.g(r, i + 1) * scl;
                v.s(r, i + 1, b);
            }
            let mut k = 0;
            let mut best = -1.0;
            for r in 0..n {
                let w = v.g(r, i) * v.g(r, i) + v.g(r, i + 1) * v.g(r, i + 1);
                if w > best {
                    best = w;
                    k = r;
                }
            }
            let (cs, sn, _) = dlartg(v.g(k, i), v.g(k, i + 1));
            for r in 0..n {
                let x = v.g(r, i);
                let y = v.g(r, i + 1);
                v.s(r, i, cs * x + sn * y);
                v.s(r, i + 1, cs * y - sn * x);
            }
            v.s(k, i + 1, 0.0);
            i += 2;
        } else {
            i += 1;
        }
    }
}

/// `dlartg`: plane rotation with `[cs sn; -sn cs] [f; g] = [r; 0]`.
fn dlartg(f: f64, g: f64) -> (f64, f64, f64) {
    if g == 0.0 {
        return (1.0, 0.0, f);
    }
    if f == 0.0 {
        return (0.0, 1.0, g);
    }
    let r = (f * f + g * g).sqrt();
    let r = if f.abs() > g.abs() { sign(r, f) } else { r };
    (f / r, g / r, r)
}

/// `dgeev` on the column-major `n x n` matrix `a`.
///
/// Returns `Err(MataError)` on OOM (`r(3900)`) and `Ok(Err(info))` if QR fails to converge or an
/// entry is infinite.
pub(crate) fn dgeev(
    a: &[f64],
    n: usize,
    want_vl: bool,
    want_vr: bool,
    balance: bool,
) -> crate::error::MataResult<Result<Dgeev, usize>> {
    let mut hd = crate::value::alloc_elements(n, n)?;
    hd.extend_from_slice(a);
    let mut h = Mat { n, d: hd };
    let mut wr = crate::value::alloc_filled(1, n, 0.0)?;
    let mut wi = crate::value::alloc_filled(1, n, 0.0)?;
    if n == 0 {
        return Ok(Ok(Dgeev {
            wr,
            wi,
            vl: want_vl.then(Vec::new),
            vr: want_vr.then(Vec::new),
        }));
    }
    // Entries whose products could overflow or underflow are scaled first.
    let largest = a.iter().fold(0.0, |m: f64, x| m.max(x.abs()));
    if largest.is_infinite() {
        return Ok(Err(n));
    }
    let small = SAFMIN.sqrt() / ULP;
    let target = largest.clamp(small, 1.0 / small);
    let rescale = largest > 0.0 && target != largest;
    if rescale {
        h.d.iter_mut().for_each(|x| *x *= target / largest);
    }
    let (ilo, ihi) = (0, n - 1);
    let scale = if balance {
        dgebal(&mut h)?
    } else {
        crate::value::alloc_filled(1, n, 1.0)?
    };
    let tau = dgehd2(&mut h, ilo, ihi)?;
    let want_vectors = want_vl || want_vr;
    let mut z = if want_vectors {
        Some(dorghr(&h, ilo, ihi, &tau)?)
    } else {
        None
    };
    // Zero the reflector storage below the subdiagonal.
    for j in 0..n {
        for i in (j + 2)..n {
            h.s(i, j, 0.0);
        }
    }
    if ilo == ihi {
        wr[ilo] = h.g(ilo, ilo);
        wi[ilo] = 0.0;
    } else if let Err(info) = dlahqr(want_vectors, &mut h, ilo, ihi, &mut wr, &mut wi, z.as_mut()) {
        return Ok(Err(info));
    }
    if want_vectors && n > 2 {
        for j in 0..n {
            for i in (j + 2)..n {
                h.s(i, j, 0.0);
            }
        }
    }
    let mut vl = None;
    let mut vr = None;
    if let Some(z) = z {
        if want_vl && want_vr {
            let mut vd = crate::value::alloc_elements(n, n)?;
            vd.extend_from_slice(&z.d);
            let mut v = Mat { n: z.n, d: vd };
            dtrevc_left(&h, &mut v)?;
            dgebak(&mut v, &scale, false);
            normalize(&mut v, &wi);
            vl = Some(v.d);

            let mut v = z;
            dtrevc_right(&h, &mut v)?;
            dgebak(&mut v, &scale, true);
            normalize(&mut v, &wi);
            vr = Some(v.d);
        } else if want_vl {
            let mut v = z;
            dtrevc_left(&h, &mut v)?;
            dgebak(&mut v, &scale, false);
            normalize(&mut v, &wi);
            vl = Some(v.d);
        } else if want_vr {
            let mut v = z;
            dtrevc_right(&h, &mut v)?;
            dgebak(&mut v, &scale, true);
            normalize(&mut v, &wi);
            vr = Some(v.d);
        }
    }
    if rescale {
        for x in wr.iter_mut().chain(&mut wi) {
            *x *= largest / target;
        }
    }
    Ok(Ok(Dgeev { wr, wi, vl, vr }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colmajor(rows: &[&[f64]]) -> Vec<f64> {
        let n = rows.len();
        let mut out = vec![0.0; n * n];
        for (i, r) in rows.iter().enumerate() {
            for (j, x) in r.iter().enumerate() {
                out[i + j * n] = *x;
            }
        }
        out
    }

    #[test]
    fn rotation_has_conjugate_pair_with_positive_imaginary_first() {
        let a = colmajor(&[&[0.0, -1.0], &[1.0, 0.0]]);
        let r = dgeev(&a, 2, false, true, true).unwrap().unwrap();
        assert_eq!(r.wr, vec![0.0, 0.0]);
        assert_eq!(r.wi, vec![1.0, -1.0]);
    }

    #[test]
    fn eigenvectors_satisfy_the_definition() {
        let a = colmajor(&[&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0], &[7.0, 8.0, 10.0]]);
        let r = dgeev(&a, 3, true, true, true).unwrap().unwrap();
        let vr = r.vr.unwrap();
        for k in 0..3 {
            for i in 0..3 {
                let mut av = 0.0;
                for j in 0..3 {
                    av += a[i + j * 3] * vr[j + k * 3];
                }
                assert!((av - r.wr[k] * vr[i + k * 3]).abs() < 1e-12);
            }
        }
    }
}
