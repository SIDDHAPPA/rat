//! Matrices: products, equations, and what is built on them.

use crate::*;

#[cfg(target_os = "macos")]
mod blas {
    #[link(name = "Accelerate", kind = "framework")]
    extern "C" {
        #[allow(clippy::too_many_arguments)]
        pub fn cblas_dgemm(order: i32, ta: i32, tb: i32, m: i32, n: i32, k: i32, alpha: f64, a: *const f64, lda: i32, b: *const f64, ldb: i32, beta: f64, c: *mut f64, ldc: i32);
        pub fn cblas_ddot(n: i32, x: *const f64, dx: i32, y: *const f64, dy: i32) -> f64;
    }
}

/// `c += a @ b`, where `a` is m times k, and `b` is k times n.
fn multiply(a: &[f64], b: &[f64], c: &mut [f64], m: usize, k: usize, n: usize) {
    #[cfg(target_os = "macos")]
    if m.max(n).max(k) < i32::MAX as usize && m * n * k > 0 {
        assert!(a.len() >= m * k && b.len() >= k * n && c.len() >= m * n);
        // SAFETY: the sizes are checked above.
        unsafe {
            if m == 1 && n == 1 {
                c[0] += blas::cblas_ddot(k as i32, a.as_ptr(), 1, b.as_ptr(), 1);
            } else {
                blas::cblas_dgemm(101, 111, 111, m as i32, n as i32, k as i32, 1.0, a.as_ptr(), k as i32, b.as_ptr(), n as i32, 1.0, c.as_mut_ptr(), n as i32);
            }
        }
        return;
    }
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(m / 64 + 1);
    if threads < 2 || m * k * n < 4_000_000 {
        return multiply_part(a, b, c, k, n);
    }
    let rows = m.div_ceil(threads);
    std::thread::scope(|s| {
        for (a, c) in a.chunks(rows * k).zip(c.chunks_mut(rows * n)) {
            s.spawn(move || multiply_part(a, b, c, k, n));
        }
    });
}

/// Four rows of `b` at a time, in blocks that stay in the fast memory of the processor.
fn multiply_part(a: &[f64], b: &[f64], c: &mut [f64], k: usize, n: usize) {
    const DEEP: usize = 128;
    const WIDE: usize = 512;
    for from in (0..k).step_by(DEEP) {
        let to = (from + DEEP).min(k);
        for left in (0..n).step_by(WIDE) {
            let right = (left + WIDE).min(n);
            for (a, c) in a.chunks_exact(k).zip(c.chunks_exact_mut(n)) {
                let c = &mut c[left..right];
                let row = |p: usize| &b[p * n + left..p * n + right];
                let mut p = from;
                while p + 4 <= to {
                    let (w, x, y, z) = (a[p], a[p + 1], a[p + 2], a[p + 3]);
                    for ((((c, b0), b1), b2), b3) in c.iter_mut().zip(row(p)).zip(row(p + 1)).zip(row(p + 2)).zip(row(p + 3)) {
                        *c += w * b0 + x * b1 + y * b2 + z * b3;
                    }
                    p += 4;
                }
                for p in p..to {
                    let w = a[p];
                    c.iter_mut().zip(row(p)).for_each(|(c, b)| *c += w * b);
                }
            }
        }
    }
}

fn product(a: &Arr, b: &Arr, dt: DT, m: usize, k: usize, n: usize) -> Arr {
    if dt.is_float() {
        let mut c = vec![0.0; m * n];
        read_two(a, b, |da, db| multiply(&a.f_in(da), &b.f_in(db), &mut c, m, k, n));
        if dt == DT::F32 { c.iter_mut().for_each(|x| *x = *x as f32 as f64); }
        return Arr::floats(c, dt, vec![m, n]);
    }
    let mut c = vec![0i64; m * n];
    let (xs, ys) = (a.vi(), b.vi());
    if k > 0 && n > 0 {
        for (a, c) in xs.chunks_exact(k).zip(c.chunks_exact_mut(n)) {
            for (x, b) in a.iter().zip(ys.chunks_exact(n)) {
                c.iter_mut().zip(b).for_each(|(c, b)| *c = c.wrapping_add(x.wrapping_mul(*b)));
            }
        }
    }
    c.iter_mut().for_each(|x| *x = dt.wrap(*x));
    Arr::ints(c, dt, vec![m, n])
}

pub fn matmul(a: &Arr, b: &Arr) -> Res {
    if a.ndim() == 0 || b.ndim() == 0 {
        fail!("ValueError", "matmul: Input operand {} does not have enough dimensions (has 0, gufunc core with signature (n?,k),(k,m?)->(n?,m?) requires 1)", if a.ndim() == 0 { 0 } else { 1 });
    }
    let dt = a.dt.join(b.dt)?;
    if dt.is_str() {
        fail!("TypeError", "ufunc 'matmul' isn't there for arrays of text");
    }
    let (flat_a, flat_b) = (a.ndim() == 1, b.ndim() == 1);
    let x = if flat_a { shape::expand(a, 0) } else { a.clone() };
    let y = if flat_b { shape::expand(b, 1) } else { b.clone() };
    let (dx, dy) = (x.ndim(), y.ndim());
    let (m, k, k2, n) = (x.shape[dx - 2], x.shape[dx - 1], y.shape[dy - 2], y.shape[dy - 1]);
    if k != k2 {
        fail!("ValueError", "matmul: Input operand 1 has a mismatch in its core dimension 0, with gufunc signature (n?,k),(k,m?)->(n?,m?) (size {} is different from {})", k2, k);
    }
    let mut out = if dx == 2 && dy == 2 {
        product(&x, &y, dt, m, k, n)
    } else {
        // Many matrices: one product for each.
        let outer = common_shape(&[&x.shape[..dx - 2], &y.shape[..dy - 2]])?;
        let x = x.broadcast(&[&outer[..], &[m, k]].concat())?;
        let y = y.broadcast(&[&outer[..], &[k, n]].concat())?;
        let pick = |a: &Arr| {
            let d = outer.len();
            let (s, t) = (a.shape[d..].to_vec(), a.strides[d..].to_vec());
            a.view(outer.clone(), a.strides[..d].to_vec(), a.offset).places().into_iter().map(|p| a.view(s.clone(), t.clone(), p)).collect::<Vec<_>>()
        };
        let parts: Vec<Arr> = pick(&x).iter().zip(pick(&y).iter()).map(|(x, y)| product(x, y, dt, m, k, n)).collect();
        shape::join(&parts, dt, [&outer[..], &[m, n]].concat())
    };
    let d = out.ndim();
    if flat_b {
        let s = out.shape[..d - 1].to_vec();
        out = shape::reshape(&out, s)?;
    }
    if flat_a {
        let d = out.ndim();
        let mut s = out.shape.clone();
        s.remove(if flat_b { d - 1 } else { d - 2 });
        out = shape::reshape(&out, s)?;
    }
    Ok(out.out())
}

pub fn dot(a: &Arr, b: &Arr) -> Res {
    if a.ndim() == 0 || b.ndim() == 0 {
        return ops::two("multiply", V::Arr(a.clone()), V::Arr(b.clone()));
    }
    if a.ndim() <= 2 && b.ndim() <= 2 {
        let (k, k2) = (a.shape[a.ndim() - 1], b.shape[b.ndim().saturating_sub(2)]);
        if k != k2 {
            fail!("ValueError", "shapes {} and {} not aligned: {} (dim {}) != {} (dim {})", shape_text(&a.shape).replace(' ', ""), shape_text(&b.shape).replace(' ', ""), k, a.ndim() - 1, k2, b.ndim().saturating_sub(2));
        }
        return matmul(a, b);
    }
    fail!("NotImplementedError", "Rat's own numpy has `dot` for arrays with one or two dimensions. Use `@`")
}

/// A square or other matrix in one piece, row by row.
#[derive(Clone)]
pub struct Mat { pub m: usize, pub n: usize, pub x: Vec<f64> }

impl std::ops::Index<(usize, usize)> for Mat {
    type Output = f64;
    #[inline(always)]
    fn index(&self, (i, j): (usize, usize)) -> &f64 { &self.x[i * self.n + j] }
}
impl std::ops::IndexMut<(usize, usize)> for Mat {
    #[inline(always)]
    fn index_mut(&mut self, (i, j): (usize, usize)) -> &mut f64 { &mut self.x[i * self.n + j] }
}

impl Mat {
    pub fn of(a: &Arr) -> Res<Mat> {
        let [m, n] = a.shape[..] else {
            fail!("LinAlgError", "{}-dimensional array given. Array must be at least two-dimensional{}", a.ndim(), if a.ndim() > 2 { ", and Rat's own numpy takes one matrix at a time" } else { "" })
        };
        if a.dt.is_str() {
            fail!("TypeError", "this isn't there for arrays of text");
        }
        Ok(Mat { m, n, x: a.vf() })
    }
    fn square(a: &Arr) -> Res<Mat> {
        let m = Mat::of(a)?;
        if m.m != m.n {
            fail!("LinAlgError", "Last 2 dimensions of the array must be square");
        }
        Ok(m)
    }
    fn zeros(m: usize, n: usize) -> Mat { Mat { m, n, x: vec![0.0; m * n] } }
    fn eye(n: usize) -> Mat {
        let mut e = Mat::zeros(n, n);
        (0..n).for_each(|i| e[(i, i)] = 1.0);
        e
    }
    fn turned(&self) -> Mat {
        let mut t = Mat::zeros(self.n, self.m);
        for i in 0..self.m {
            for j in 0..self.n {
                t[(j, i)] = self[(i, j)];
            }
        }
        t
    }
    fn times(&self, b: &Mat) -> Mat {
        let mut c = Mat::zeros(self.m, b.n);
        multiply(&self.x, &b.x, &mut c.x, self.m, self.n, b.n);
        c
    }
    fn arr(self) -> V { V::Arr(Arr::floats(self.x, DT::F64, vec![self.m, self.n])) }
    fn swap_rows(&mut self, i: usize, j: usize) {
        if i != j {
            let n = self.n;
            let (a, b) = self.x.split_at_mut(i.max(j) * n);
            a[i.min(j) * n..][..n].swap_with_slice(&mut b[..n]);
        }
    }
    /// Takes `f` times row `from` away from row `to`, from column `start` on.
    fn take_row(&mut self, to: usize, from: usize, f: f64, start: usize) {
        let n = self.n;
        let (a, b) = self.x.split_at_mut(to.max(from) * n);
        let (t, s) = if to > from { (&mut b[..n], &a[from * n..][..n]) } else { (&mut a[to * n..][..n], &b[..n]) };
        t[start..].iter_mut().zip(&s[start..]).for_each(|(x, y)| *x -= f * y);
    }
}

/// Splits `a` into a lower and an upper triangle in place. Gives the order of the rows, and the
/// sign of that order.
fn lu(a: &mut Mat) -> (Vec<usize>, f64, bool) {
    let n = a.n;
    let (mut order, mut sign, mut is_singular) = ((0..n).collect::<Vec<_>>(), 1.0, false);
    for k in 0..n {
        let best = (k..n).fold(k, |b, i| if a[(i, k)].abs() > a[(b, k)].abs() { i } else { b });
        if a[(best, k)] == 0.0 {
            is_singular = true;
            continue;
        }
        if best != k {
            a.swap_rows(best, k);
            order.swap(best, k);
            sign = -sign;
        }
        for i in k + 1..n {
            let f = a[(i, k)] / a[(k, k)];
            a[(i, k)] = f;
            if f != 0.0 { a.take_row(i, k, f, k + 1); }
        }
    }
    (order, sign, is_singular)
}

fn solve_mat(mut a: Mat, b: &Mat) -> Res<Mat> {
    let n = a.n;
    let (order, _, is_singular) = lu(&mut a);
    if is_singular {
        fail!("LinAlgError", "Singular matrix");
    }
    let mut x = Mat { m: n, n: b.n, x: order.iter().flat_map(|i| b.x[i * b.n..(i + 1) * b.n].iter().copied()).collect() };
    for i in 0..n {
        for k in 0..i {
            let f = a[(i, k)];
            if f != 0.0 { x.take_row(i, k, f, 0); }
        }
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            let f = a[(i, k)];
            if f != 0.0 { x.take_row(i, k, f, 0); }
        }
        let d = a[(i, i)];
        x.x[i * b.n..(i + 1) * b.n].iter_mut().for_each(|v| *v /= d);
    }
    Ok(x)
}

pub fn solve(a: &Arr, b: &Arr) -> Res {
    let m = Mat::square(a)?;
    if b.ndim() == 0 || b.ndim() > 2 || b.shape[0] != m.n {
        fail!("ValueError", "{} (size {} is different from {})", if b.ndim() == 1 { "solve1: Input operand 1 has a mismatch in its core dimension 0, with gufunc signature (m,m),(m)->(m)" } else { "solve: Input operand 1 has a mismatch in its core dimension 0, with gufunc signature (m,m),(m,n)->(m,n)" }, b.shape.first().unwrap_or(&0), m.n);
    }
    let n = b.shape.get(1).copied().unwrap_or(1);
    let x = solve_mat(m, &Mat { m: b.shape[0], n, x: b.vf() })?;
    Ok(V::Arr(Arr::floats(x.x, DT::F64, b.shape.clone())))
}

pub fn inv(a: &Arr) -> Res {
    let m = Mat::square(a)?;
    let e = Mat::eye(m.n);
    Ok(solve_mat(m, &e)?.arr())
}

/// The sign and the logarithm of the size of the determinant, and the determinant.
pub fn det(a: &Arr) -> Res<(f64, f64, f64)> {
    let mut m = Mat::square(a)?;
    let (_, mut sign, _) = lu(&mut m);
    let (mut log, mut all) = (0.0, sign);
    for i in 0..m.n {
        let d = m[(i, i)];
        all *= d;
        log += d.abs().ln();
        sign *= if d == 0.0 { 0.0 } else { d.signum() };
    }
    Ok((sign, log, all))
}

pub fn cholesky(a: &Arr) -> Res {
    let m = Mat::square(a)?;
    let n = m.n;
    let mut l = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l[(i, k)] * l[(j, k)]).sum();
            if i == j {
                let d = m[(i, i)] - s;
                if d.is_nan() || d <= 0.0 {
                    fail!("LinAlgError", "Matrix is not positive definite");
                }
                l[(i, i)] = d.sqrt();
            } else {
                l[(i, j)] = (m[(i, j)] - s) / l[(j, j)];
            }
        }
    }
    Ok(l.arr())
}

/// `a = q @ r`, with the signs that LAPACK gives.
fn qr_mat(a: &Mat, full: bool) -> (Mat, Mat) {
    let (m, n) = (a.m, a.n);
    let k = m.min(n);
    let mut r = a.clone();
    let mut steps = Vec::new();
    for j in 0..k {
        let below: f64 = (j + 1..m).map(|i| r[(i, j)] * r[(i, j)]).sum();
        let x = r[(j, j)];
        let mut v = vec![0.0; m];
        if below == 0.0 {
            steps.push((v, 0.0));
            continue;
        }
        let beta = -(x * x + below).sqrt().copysign(x);
        let tau = (beta - x) / beta;
        v[j] = 1.0;
        for i in j + 1..m { v[i] = r[(i, j)] / (x - beta); }
        for c in j..n {
            let s: f64 = tau * (j..m).map(|i| v[i] * r[(i, c)]).sum::<f64>();
            for i in j..m { r[(i, c)] -= s * v[i]; }
        }
        steps.push((v, tau));
    }
    let wide = if full { m } else { k };
    let mut q = Mat::zeros(m, wide);
    (0..wide).for_each(|i| q[(i, i)] = 1.0);
    for (j, (v, tau)) in steps.iter().enumerate().rev() {
        for c in 0..wide {
            let s: f64 = tau * (j..m).map(|i| v[i] * q[(i, c)]).sum::<f64>();
            for i in j..m { q[(i, c)] -= s * v[i]; }
        }
    }
    let mut top = Mat::zeros(wide, n);
    for i in 0..k {
        for j in i..n { top[(i, j)] = r[(i, j)]; }
    }
    (q, top)
}

pub fn qr(a: &Arr, mode: &str) -> Res {
    let m = Mat::of(a)?;
    let (q, r) = qr_mat(&m, mode == "complete");
    Ok(match mode {
        "r" => r.arr(),
        "reduced" | "complete" => V::Named("QRResult", &["Q", "R"], vec![q.arr(), r.arr()]),
        _ => fail!("ValueError", "Unrecognized mode '{}'", mode),
    })
}

/// The eigenvalues of a symmetric matrix, smallest first, and the vectors as columns.
fn eigen(a: &Mat) -> Res<(Vec<f64>, Mat)> {
    let n = a.n;
    // Only the lower triangle counts.
    let mut a = a.clone();
    for i in 0..n {
        for j in 0..i { a[(j, i)] = a[(i, j)]; }
    }
    if a.x.iter().any(|x| !x.is_finite()) {
        fail!("LinAlgError", "Eigenvalues did not converge");
    }
    let mut v = Mat::eye(n);
    for _ in 0..100 {
        let off: f64 = (0..n).flat_map(|i| (0..i).map(move |j| (i, j))).map(|p| a[p] * a[p]).sum();
        let all: f64 = a.x.iter().map(|x| x * x).sum();
        if off <= all * 1e-34 {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                if a[(p, q)] == 0.0 {
                    continue;
                }
                let theta = (a[(q, q)] - a[(p, p)]) / (2.0 * a[(p, q)]);
                let t = 1f64.copysign(theta) / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (x, y) = (a[(k, p)], a[(k, q)]);
                    (a[(k, p)], a[(k, q)]) = (c * x - s * y, s * x + c * y);
                }
                for k in 0..n {
                    let (x, y) = (a[(p, k)], a[(q, k)]);
                    (a[(p, k)], a[(q, k)]) = (c * x - s * y, s * x + c * y);
                }
                for k in 0..n {
                    let (x, y) = (v[(k, p)], v[(k, q)]);
                    (v[(k, p)], v[(k, q)]) = (c * x - s * y, s * x + c * y);
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|i, j| a[(*i, *i)].total_cmp(&a[(*j, *j)]));
    let mut vectors = Mat::zeros(n, n);
    for (to, from) in order.iter().enumerate() {
        for k in 0..n { vectors[(k, to)] = v[(k, *from)]; }
    }
    Ok((order.iter().map(|i| a[(*i, *i)]).collect(), vectors))
}

pub fn eigh(a: &Arr, with_vectors: bool) -> Res {
    let (values, vectors) = eigen(&Mat::square(a)?)?;
    let values = V::Arr(Arr::list_f(values));
    Ok(if with_vectors { V::Named("EighResult", &["eigenvalues", "eigenvectors"], vec![values, vectors.arr()]) } else { values })
}

/// `a = u @ diag(s) @ vt`, for a matrix that isn't wider than high.
fn svd_tall(a: &Mat) -> (Mat, Vec<f64>, Mat) {
    let n = a.n;
    // Row i of `u` is column i of the matrix, which is faster to go through.
    let (mut u, mut v) = (a.turned(), Mat::eye(n));
    let m = a.m;
    for _ in 0..100 {
        let mut is_done = true;
        for p in 0..n {
            for q in p + 1..n {
                let (x, y) = (&u.x[p * m..(p + 1) * m], &u.x[q * m..(q + 1) * m]);
                let (mut alpha, mut beta, mut gamma) = (0.0, 0.0, 0.0);
                for (x, y) in x.iter().zip(y) {
                    alpha += x * x;
                    beta += y * y;
                    gamma += x * y;
                }
                if gamma == 0.0 || gamma.abs() <= 1e-16 * (alpha * beta).sqrt() {
                    continue;
                }
                is_done = false;
                let zeta = (beta - alpha) / (2.0 * gamma);
                let t = 1f64.copysign(zeta) / (zeta.abs() + (1.0 + zeta * zeta).sqrt());
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = c * t;
                for (w, len) in [(&mut u, m), (&mut v, n)] {
                    let (first, second) = w.x.split_at_mut(q * len);
                    for (x, y) in first[p * len..(p + 1) * len].iter_mut().zip(&mut second[..len]) {
                        (*x, *y) = (c * *x - s * *y, s * *x + c * *y);
                    }
                }
            }
        }
        if is_done {
            break;
        }
    }
    let sizes: Vec<f64> = (0..n).map(|i| u.x[i * m..(i + 1) * m].iter().map(|x| x * x).sum::<f64>().sqrt()).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|i, j| sizes[*j].total_cmp(&sizes[*i]));
    let (mut left, mut vt) = (Mat::zeros(m, n), Mat::zeros(n, n));
    let largest = order.first().map_or(0.0, |i| sizes[*i]);
    let mut missing = Vec::new();
    for (to, from) in order.iter().enumerate() {
        // Rounding leaves tiny columns where there should be none.
        if sizes[*from] > largest * 1e-15 {
            for k in 0..m { left[(k, to)] = u[(*from, k)] / sizes[*from]; }
        } else {
            missing.push(to);
        }
        for k in 0..n { vt[(to, k)] = v[(*from, k)]; }
    }
    complete(&mut left, &missing);
    (left, order.iter().map(|i| sizes[*i]).collect(), vt)
}

/// Fills the columns `missing` so that all columns are at right angles to each other.
fn complete(u: &mut Mat, missing: &[usize]) {
    let mut start = 0;
    let mut open: Vec<usize> = missing.to_vec();
    while let Some(to) = open.first().copied() {
        if start >= u.m { return; }
        let mut c = vec![0.0; u.m];
        c[start] = 1.0;
        start += 1;
        for _ in 0..2 {
            for j in (0..u.n).filter(|j| !open.contains(j)) {
                let s: f64 = (0..u.m).map(|i| c[i] * u[(i, j)]).sum();
                (0..u.m).for_each(|i| c[i] -= s * u[(i, j)]);
            }
        }
        let size = c.iter().map(|x| x * x).sum::<f64>().sqrt();
        if size > 1e-8 {
            (0..u.m).for_each(|i| u[(i, to)] = c[i] / size);
            open.remove(0);
        }
    }
}

fn svd_mat(a: &Mat) -> (Mat, Vec<f64>, Mat) {
    if a.m >= a.n {
        return svd_tall(a);
    }
    let (u, s, vt) = svd_tall(&a.turned());
    (vt.turned(), s, u.turned())
}

pub fn svd(a: &Arr, full: bool, with_vectors: bool) -> Res {
    let m = Mat::of(a)?;
    if m.x.iter().any(|x| !x.is_finite()) {
        fail!("LinAlgError", "SVD did not converge");
    }
    let (mut u, s, mut vt) = svd_mat(&m);
    let s = V::Arr(Arr::list_f(s));
    if !with_vectors {
        return Ok(s);
    }
    let square = |x: Mat| {
        let mut w = Mat::zeros(x.m, x.m);
        for i in 0..x.m {
            for j in 0..x.n { w[(i, j)] = x[(i, j)]; }
        }
        complete(&mut w, &(x.n..x.m).collect::<Vec<_>>());
        w
    };
    if full && u.m > u.n { u = square(u); }
    if full && vt.n > vt.m { vt = square(vt.turned()).turned(); }
    Ok(V::Named("SVDResult", &["U", "S", "Vh"], vec![u.arr(), s, vt.arr()]))
}

pub fn pinv(a: &Arr) -> Res {
    let (mut u, s, vt) = svd_mat(&Mat::of(a)?);
    let limit = s.first().copied().unwrap_or(0.0) * 1e-15;
    for i in 0..u.m {
        for (j, s) in s.iter().enumerate() { u[(i, j)] = if *s > limit { u[(i, j)] / s } else { 0.0 }; }
    }
    Ok(vt.turned().times(&u.turned()).arr())
}

pub fn rank(a: &Arr) -> Res<i64> {
    if a.ndim() < 2 {
        return Ok(a.vf().iter().any(|x| *x != 0.0) as i64);
    }
    let m = Mat::of(a)?;
    let most = m.m.max(m.n) as f64;
    let (_, s, _) = svd_mat(&m);
    let limit = s.first().copied().unwrap_or(0.0) * most * f64::EPSILON;
    Ok(s.iter().filter(|x| **x > limit).count() as i64)
}

pub fn singular(a: &Arr) -> Res<Vec<f64>> { Ok(svd_mat(&Mat::of(a)?).1) }

pub fn lstsq(a: &Arr, b: &Arr) -> Res {
    let m = Mat::of(a)?;
    if b.shape.first() != Some(&m.m) || b.ndim() > 2 {
        fail!("ValueError", "Incompatible dimensions");
    }
    let (u, s, vt) = svd_mat(&m);
    let limit = s.first().copied().unwrap_or(0.0) * m.m.max(m.n) as f64 * f64::EPSILON;
    let rank = s.iter().filter(|x| **x > limit).count();
    let y = Mat { m: m.m, n: b.shape.get(1).copied().unwrap_or(1), x: b.vf() };
    let mut c = u.turned().times(&y);
    for (i, s) in s.iter().enumerate() {
        (0..c.n).for_each(|j| c[(i, j)] = if *s > limit { c[(i, j)] / s } else { 0.0 });
    }
    let x = vt.turned().times(&c);
    let left = if rank == m.n && m.m > m.n {
        let fit = m.times(&x);
        (0..y.n).map(|j| (0..y.m).map(|i| (y[(i, j)] - fit[(i, j)]).powi(2)).sum()).collect()
    } else {
        Vec::new()
    };
    let shape = if b.ndim() == 1 { vec![m.n] } else { vec![m.n, y.n] };
    Ok(V::Tuple(vec![V::Arr(Arr::floats(x.x, DT::F64, shape)), V::Arr(Arr::list_f(left)), V::Num(Num::int(DT::I32, rank as i64)), V::Arr(Arr::list_f(s))]))
}

/// `np.linalg.norm`
pub fn norm(a: &Arr, ord: &V, axis: &V, keep: bool) -> Res {
    let a = if a.dt.is_float() { a.clone() } else { a.cast(DT::F64) };
    let gone = reduce::axes(axis, a.ndim())?;
    let abs = math::map_f(&a, a.dt, f64::abs);
    let kind = match ord {
        V::None => "fro".to_string(),
        V::Str(s) => s.clone(),
        v => {
            let p = call::float(v, "ord")?;
            if p.is_infinite() { if p > 0.0 { "inf" } else { "-inf" }.to_string() } else { p.to_string() }
        }
    };
    let is_plain = matches!(ord, V::None) || gone.len() == 1 && kind == "2";
    let finish = |out: Arr| -> Res {
        let out = if keep { shape::reshape(&out, reduce::keep(&out.shape, &gone))? } else { out };
        Ok(out.out())
    };
    if is_plain || gone.len() == 2 && kind == "fro" {
        // NumPy uses the product with itself for the whole array.
        if gone.len() == a.ndim() {
            let flat = Arr::floats(a.vf(), a.dt, vec![a.size()]);
            let s = array(&dot(&flat, &flat)?, None)?;
            return finish(math::map_f(&s, a.dt, f64::sqrt));
        }
        let squares = math::map_f(&a, a.dt, |x| x * x);
        return finish(math::map_f(&reduce::reduce("sum", &squares, &gone, None, 0.0)?, a.dt, f64::sqrt));
    }
    if gone.len() == 1 {
        return finish(match kind.as_str() {
            "inf" => reduce::reduce("max", &abs, &gone, None, 0.0)?,
            "-inf" => reduce::reduce("min", &abs, &gone, None, 0.0)?,
            "0" => reduce::reduce("count_nonzero", &a, &gone, None, 0.0)?.cast(a.dt),
            "1" => reduce::reduce("sum", &abs, &gone, None, 0.0)?,
            p => {
                let Ok(p) = p.parse::<f64>() else { fail!("ValueError", "Invalid norm order '{}' for vectors", p) };
                let s = reduce::reduce("sum", &math::map_f(&abs, a.dt, |x| x.powf(p)), &gone, None, 0.0)?;
                math::map_f(&s, a.dt, |x| x.powf(1.0 / p))
            }
        });
    }
    if gone.len() != 2 || a.ndim() != 2 {
        fail!("ValueError", "Improper number of dimensions to norm.");
    }
    let sides = |first: usize, name: &str| -> Res<Arr> {
        reduce::reduce(name, &reduce::reduce("sum", &abs, &[first], None, 0.0)?, &[0], None, 0.0)
    };
    finish(match kind.as_str() {
        "1" => sides(0, "max")?,
        "-1" => sides(0, "min")?,
        "inf" => sides(1, "max")?,
        "-inf" => sides(1, "min")?,
        "2" => Arr::num(Num::float(a.dt, singular(&a)?.first().copied().unwrap_or(0.0))),
        "-2" => Arr::num(Num::float(a.dt, singular(&a)?.last().copied().unwrap_or(0.0))),
        "nuc" => Arr::num(Num::float(a.dt, singular(&a)?.iter().sum())),
        _ => fail!("ValueError", "Invalid norm order for matrices."),
    })
}
