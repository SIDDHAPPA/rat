//! Functions that make one number of many: sums, means, the largest item and so on.

use crate::*;

/// Which dimensions go away, from an `axis=` argument.
pub fn axes(v: &V, ndim: usize) -> Res<Vec<usize>> {
    Ok(match v {
        V::None => (0..ndim).collect(),
        V::Tuple(vs) => {
            let mut out = Vec::new();
            for v in vs {
                let i = axis_in(call::int(v, "axis")?, ndim)?;
                if out.contains(&i) {
                    fail!("ValueError", "duplicate value in 'axis'");
                }
                out.push(i);
            }
            out.sort();
            out
        }
        v => vec![axis_in(call::int(v, "axis")?, ndim)?],
    })
}

/// The array with the dimensions `gone` at the end, and the shape without them.
pub fn split(a: &Arr, gone: &[usize]) -> (Arr, Vec<usize>, usize) {
    let kept: Vec<usize> = (0..a.ndim()).filter(|i| !gone.contains(i)).collect();
    let order: Vec<usize> = kept.iter().chain(gone).copied().collect();
    let shape: Vec<usize> = kept.iter().map(|i| a.shape[*i]).collect();
    let n = gone.iter().map(|i| a.shape[*i]).product();
    (shape::permute(a, &order), shape, n)
}

pub fn keep(shape: &[usize], gone: &[usize]) -> Vec<usize> {
    let mut left = shape.iter();
    (0..shape.len() + gone.len()).map(|i| if gone.contains(&i) { 1 } else { *left.next().unwrap_or(&1) }).collect()
}

/// Sums as NumPy does: in pairs, which keeps the error small.
pub fn pairwise(xs: &[f64], single: bool) -> f64 {
    #[inline(always)]
    fn go<const S: bool>(xs: &[f64]) -> f64 {
        let r = |x: f64| if S { x as f32 as f64 } else { x };
        let n = xs.len();
        if n < 8 {
            return xs.iter().fold(-0.0, |s, x| r(s + x));
        }
        if n <= 128 {
            let mut t = [0.0; 8];
            t.copy_from_slice(&xs[..8]);
            let whole = n - n % 8;
            for c in xs[8..whole].chunks_exact(8) {
                for k in 0..8 {
                    t[k] = r(t[k] + c[k]);
                }
            }
            let s = r(r(r(t[0] + t[1]) + r(t[2] + t[3])) + r(r(t[4] + t[5]) + r(t[6] + t[7])));
            return xs[whole..].iter().fold(s, |s, x| r(s + x));
        }
        let half = n / 2 - (n / 2) % 8;
        r(two::<S>(&xs[..half]) + two::<S>(&xs[half..]))
    }
    fn two<const S: bool>(xs: &[f64]) -> f64 { go::<S>(xs) }
    if single { go::<true>(xs) } else { go::<false>(xs) }
}

/// Reduces floats along `gone` to one number each. `rows` says that `f` may be done row by row.
fn reduce_f(a: &Arr, gone: &[usize], f: impl Fn(&[f64]) -> f64) -> (Vec<f64>, Vec<usize>) {
    let (a, shape, n) = split(a, gone);
    let d = a.read();
    let xs = a.f_in(&d);
    let many: usize = shape.iter().product();
    let out = if n == 0 { (0..many).map(|_| f(&[])).collect() } else { xs.chunks_exact(n).map(f).collect() };
    (out, shape)
}

fn reduce_i(a: &Arr, gone: &[usize], f: impl Fn(&[i64]) -> i64) -> (Vec<i64>, Vec<usize>) {
    let (a, shape, n) = split(a, gone);
    let d = a.read();
    let xs = a.i_in(&d);
    let many: usize = shape.iter().product();
    let out = if n == 0 { (0..many).map(|_| f(&[])).collect() } else { xs.chunks_exact(n).map(f).collect() };
    (out, shape)
}

/// Is the last dimension, whose items are next to each other, among those that go away?
fn is_inner(a: &Arr, gone: &[usize]) -> bool {
    let closest = (0..a.ndim()).filter(|i| a.shape[*i] > 1).min_by_key(|i| (a.strides[*i].unsigned_abs(), usize::MAX - i));
    closest.is_none_or(|i| gone.contains(&i))
}

pub fn sum_f(a: &Arr, gone: &[usize]) -> (Vec<f64>, Vec<usize>) {
    let single = a.dt == DT::F32;
    if is_inner(a, gone) {
        return reduce_f(a, gone, |xs| 0.0 + pairwise(xs, single));
    }
    if gone == [0] && a.is_contiguous() {
        // Row after row, which reads the memory in order.
        let shape = a.shape[1..].to_vec();
        let d = a.read();
        let xs = a.f_in(&d);
        let n: usize = shape.iter().product();
        let mut out = vec![0.0; n];
        for row in xs.chunks_exact(n.max(1)) {
            if single {
                out.iter_mut().zip(row).for_each(|(o, x)| *o = (*o + x) as f32 as f64);
            } else {
                out.iter_mut().zip(row).for_each(|(o, x)| *o += x);
            }
        }
        return (out, shape);
    }
    reduce_f(a, gone, |xs| xs.iter().fold(0.0, |s, x| if single { (s + x) as f32 as f64 } else { s + x }))
}

fn result(dt: DT, xs: Vec<f64>, shape: Vec<usize>) -> Arr {
    let xs = if dt == DT::F32 { xs.into_iter().map(|x| x as f32 as f64).collect() } else { xs };
    Arr::floats(xs, dt, shape)
}

/// `a` where `f` is false is left out, for the `nan...` functions.
fn without_nan(xs: &[f64]) -> Vec<f64> { xs.iter().copied().filter(|x| !x.is_nan()).collect() }

/// `name` along the dimensions `gone`. `dt` is a type that the program asks for.
pub fn reduce(name: &str, a: &Arr, gone: &[usize], dt: Option<DT>, ddof: f64) -> Res<Arr> {
    if a.dt.is_str() && !matches!(name, "max" | "min") {
        fail!("TypeError", "`np.{}` isn't there for arrays of text", name);
    }
    let n: usize = gone.iter().map(|i| a.shape[*i]).product();
    let sums = |dt: Option<DT>| dt.unwrap_or(match a.dt {
        DT::Bool | DT::I8 | DT::I16 | DT::I32 => DT::I64,
        DT::U8 | DT::U16 | DT::U32 => DT::I64,
        d => d,
    });
    let float = |dt: Option<DT>| dt.unwrap_or(if a.dt.is_float() { a.dt } else { DT::F64 });
    Ok(match name {
        "sum" | "nansum" => {
            let dt = sums(dt);
            let a = if name == "nansum" && a.dt.is_float() { math::map_f(a, a.dt, |x| if x.is_nan() { 0.0 } else { x }) } else { a.clone() };
            if dt.is_float() {
                let (xs, shape) = sum_f(&a.to(dt), gone);
                result(dt, xs, shape)
            } else {
                let (xs, shape) = reduce_i(&a.to(dt), gone, |xs| xs.iter().fold(0, |s, x| s.wrapping_add(*x)));
                Arr::ints(xs.into_iter().map(|x| dt.wrap(x)).collect(), dt, shape)
            }
        }
        "prod" | "nanprod" => {
            let dt = sums(dt);
            if dt.is_float() {
                let skip = name == "nanprod";
                let (xs, shape) = reduce_f(&a.to(dt), gone, |xs| xs.iter().filter(|x| !skip || !x.is_nan()).fold(1.0, |s, x| s * x));
                result(dt, xs, shape)
            } else {
                let (xs, shape) = reduce_i(&a.to(dt), gone, |xs| xs.iter().fold(1, |s, x| s.wrapping_mul(*x)));
                Arr::ints(xs.into_iter().map(|x| dt.wrap(x)).collect(), dt, shape)
            }
        }
        "mean" => {
            let dt = float(dt);
            if n == 0 { warn("Mean of empty slice.".to_string()); }
            let (xs, shape) = sum_f(&a.to(dt), gone);
            result(dt, xs.into_iter().map(|x| x / n as f64).collect(), shape)
        }
        "var" | "std" => {
            let dt = float(dt);
            let a = a.to(dt);
            let single = dt == DT::F32;
            let r = |x: f64| if single { x as f32 as f64 } else { x };
            if n as f64 <= ddof { warn("Degrees of freedom <= 0 for slice.".to_string()); }
            let (sums, shape) = sum_f(&a, gone);
            let means = Arr::floats(sums.into_iter().map(|x| r(x / n as f64)).collect(), dt, keep(&shape, gone));
            let off = ops::two("subtract", V::Arr(a), V::Arr(means))?;
            let (xs, shape) = sum_f(&math::map_f(&array(&off, None)?, dt, |x| x * x), gone);
            let left = (n as f64 - ddof).max(0.0);
            result(dt, xs.into_iter().map(|x| if name == "std" { r(x / left).sqrt() } else { x / left }).collect(), shape)
        }
        "max" | "min" => {
            let largest = name == "max";
            if n == 0 {
                fail!("ValueError", "zero-size array to reduction operation {} which has no identity", if largest { "maximum" } else { "minimum" });
            }
            if a.dt.is_str() {
                let (b, shape, n) = split(a, gone);
                let xs = b.vs().chunks(n).map(|c| (if largest { c.iter().max() } else { c.iter().min() }).cloned().unwrap_or_default()).collect();
                return Ok(Arr::new(Data::S(xs), a.dt, shape));
            }
            if a.dt.is_float() {
                let (xs, shape) = reduce_f(a, gone, |xs| if largest { largest_f(xs) } else { -largest_of(xs, |x| -x) });
                Arr::floats(xs, a.dt, shape)
            } else {
                let (xs, shape) = reduce_i(a, gone, |xs| (if largest { xs.iter().max() } else { xs.iter().min() }).copied().unwrap_or(0));
                Arr::ints(xs, a.dt, shape)
            }
        }
        "ptp" => {
            let (hi, lo) = (reduce("max", a, gone, None, 0.0)?, reduce("min", a, gone, None, 0.0)?);
            array(&ops::two("subtract", V::Arr(hi), V::Arr(lo))?, None)?
        }
        "any" | "all" => {
            let any = name == "any";
            let (xs, shape) = reduce_i(&math::truths(a), gone, |xs| if any { xs.contains(&1) } else { !xs.contains(&0) } as i64);
            Arr::ints(xs, DT::Bool, shape)
        }
        "count_nonzero" => {
            let (xs, shape) = reduce_i(&math::truths(a), gone, |xs| xs.iter().sum());
            Arr::ints(xs, DT::I64, shape)
        }
        "nanmean" | "nanvar" | "nanstd" | "nanmax" | "nanmin" | "nanmedian" => {
            let plain = match name { "nanmean" => "mean", "nanvar" => "var", "nanstd" => "std", "nanmax" => "max", "nanmin" => "min", _ => "median" };
            if !a.dt.is_float() {
                return if plain == "median" { Ok(median(a, gone)) } else { reduce(plain, a, gone, dt, ddof) };
            }
            let (b, shape, n) = split(a, gone);
            let mut out = Vec::new();
            for c in b.vf().chunks(n.max(1)) {
                let c = without_nan(c);
                if c.is_empty() {
                    warn(if plain == "max" || plain == "min" { "All-NaN slice encountered" } else { "Mean of empty slice" }.to_string());
                    out.push(f64::NAN);
                    continue;
                }
                let n = c.len();
                let c = Arr::floats(c, a.dt, vec![n]);
                out.push(if plain == "median" { median(&c, &[0]) } else { reduce(plain, &c, &[0], dt, ddof)? }.vf()[0]);
            }
            Arr::floats(out, a.dt, shape)
        }
        _ => fail!("AttributeError", "Rat's own numpy has no `{}`", name),
    })
}

fn largest_f(xs: &[f64]) -> f64 { largest_of(xs, |x| x) }

fn largest_of(xs: &[f64], f: impl Fn(f64) -> f64) -> f64 {
    let mut t = [f64::NEG_INFINITY; 8];
    let mut odd = [false; 8];
    let chunks = xs.chunks_exact(8);
    let rest = chunks.remainder();
    for c in chunks {
        for k in 0..8 {
            let x = f(c[k]);
            t[k] = if x > t[k] { x } else { t[k] };
            odd[k] |= x.is_nan();
        }
    }
    let mut out = t.iter().fold(f64::NEG_INFINITY, |a, b| if *b > a { *b } else { a });
    for x in rest {
        let x = f(*x);
        out = if x > out { x } else { out };
        odd[0] |= x.is_nan();
    }
    if odd.contains(&true) { f64::NAN } else { out }
}

/// Smaller first, and NaN at the end.
pub fn order(a: &f64, b: &f64) -> std::cmp::Ordering {
    a.partial_cmp(b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()))
}

pub fn median(a: &Arr, gone: &[usize]) -> Arr {
    let dt = if a.dt.is_float() { a.dt } else { DT::F64 };
    let (xs, shape) = reduce_f(a, gone, |xs| {
        if xs.is_empty() || xs.iter().any(|x| x.is_nan()) {
            return f64::NAN;
        }
        let mut xs = xs.to_vec();
        let half = xs.len() / 2;
        let (low, mid, _) = xs.select_nth_unstable_by(half, order);
        let mid = *mid;
        if low.len() == half && a_is_odd(gone, a) { mid } else { (low.iter().copied().fold(f64::NEG_INFINITY, f64::max) + mid) / 2.0 }
    });
    result(dt, xs, shape)
}

fn a_is_odd(gone: &[usize], a: &Arr) -> bool { gone.iter().map(|i| a.shape[*i]).product::<usize>() % 2 == 1 }

/// `np.quantile` of sorted numbers.
pub fn quantile(sorted: &[f64], q: f64, method: &str) -> Res<f64> {
    let n = sorted.len();
    if n == 0 || sorted[n - 1].is_nan() {
        return Ok(f64::NAN);
    }
    let at = q * (n - 1) as f64;
    let (low, high) = (at.floor() as usize, (at.floor() as usize + 1).min(n - 1));
    let t = at - at.floor();
    let (a, b) = (sorted[low], sorted[high]);
    Ok(match method {
        "linear" => {
            let d = b - a;
            if t >= 0.5 { b - d * (1.0 - t) } else { a + d * t }
        }
        "lower" => a,
        "higher" => if t > 0.0 { b } else { a },
        "nearest" => sorted[at.round_ties_even() as usize],
        "midpoint" => if t > 0.0 { a + (b - a) / 2.0 } else { a },
        m => fail!("ValueError", "Rat's own numpy has no method '{}' here, only linear, lower, higher, nearest and midpoint", m),
    })
}

/// `argmax` and `argmin`.
pub fn arg_best(a: &Arr, axis: &V, largest: bool, skip_nan: bool) -> Res<Arr> {
    let gone = axes(axis, a.ndim())?;
    let name = if largest { "argmax" } else { "argmin" };
    let (b, shape, n) = split(a, &gone);
    if n == 0 {
        fail!("ValueError", "attempt to get {} of an empty sequence", name);
    }
    let out = if a.dt.is_str() {
        b.vs().chunks(n).map(|c| {
            (1..n).fold(0, |best, i| if (c[i] > c[best]) == largest && c[i] != c[best] { i } else { best }) as i64
        }).collect()
    } else if a.dt.is_float() {
        let mut out = Vec::new();
        for c in b.vf().chunks(n) {
            if skip_nan && c.iter().all(|x| x.is_nan()) {
                fail!("ValueError", "All-NaN slice encountered");
            }
            // The first NaN wins, as in NumPy.
            let nan = c.iter().position(|x| x.is_nan()).filter(|_| !skip_nan);
            out.push(nan.unwrap_or_else(|| {
                let mut best = c.iter().position(|x| !x.is_nan()).unwrap_or(0);
                for (i, x) in c.iter().enumerate() {
                    if if largest { *x > c[best] } else { *x < c[best] } { best = i; }
                }
                best
            }) as i64);
        }
        out
    } else {
        b.vi().chunks(n).map(|c| (1..n).fold(0, |best, i| if if largest { c[i] > c[best] } else { c[i] < c[best] } { i } else { best }) as i64).collect()
    };
    Ok(Arr::ints(out, DT::I64, shape))
}

/// `cumsum` and the like: `f` of the result so far and the next item.
pub fn running(a: &Arr, axis: &V, ff: impl Fn(f64, f64) -> f64, fi: impl Fn(i64, i64) -> i64) -> Res<Arr> {
    let flat = if matches!(axis, V::None) { shape::reshape(a, vec![a.size()])? } else { a.clone() };
    let axis = if matches!(axis, V::None) { 0 } else { flat.axis(call::int(axis, "axis")?)? };
    let new = flat.copy();
    if new.size() == 0 {
        return Ok(new);
    }
    let (n, step) = (new.shape[axis], new.strides[axis] as usize);
    let mut starts = new.shape.clone();
    starts[axis] = 1;
    let starts = new.view(starts, new.strides.clone(), 0).places();
    let single = new.dt == DT::F32;
    match &mut *new.write() {
        Data::F(d) => for s in starts {
            let s = s as usize;
            for i in 1..n {
                let x = ff(d[s + (i - 1) * step], d[s + i * step]);
                d[s + i * step] = if single { x as f32 as f64 } else { x };
            }
        },
        Data::I(d) => for s in starts {
            let s = s as usize;
            for i in 1..n {
                d[s + i * step] = new.0.dt.wrap(fi(d[s + (i - 1) * step], d[s + i * step]));
            }
        },
        Data::S(_) => {}
    }
    Ok(new)
}
