//! Functions that work item by item, on one or two arrays.

use crate::*;

/// A value as an array, and whether it is a plain Python number, which takes the type of the other.
pub fn operand(v: &V) -> Res<(Arr, bool)> {
    Ok((array(v, None)?, matches!(v, V::Int(_) | V::Float(_) | V::Bool(_))))
}

/// Both sides with the type that NumPy uses for them.
pub fn pair(a: &V, b: &V) -> Res<(Arr, Arr, DT)> {
    let ((x, weak_x), (y, weak_y)) = (operand(a)?, operand(b)?);
    let dt = match (weak_x, weak_y) {
        (true, false) => weak(&x, y.dt)?,
        (false, true) => weak(&y, x.dt)?,
        _ => x.dt.join(y.dt)?,
    };
    Ok((x, y, dt))
}

fn weak(number: &Arr, other: DT) -> Res<DT> {
    Ok(match (number.dt, other) {
        (DT::I64, dt) if dt.is_int() => {
            int_in(number.vi()[0], dt)?;
            dt
        }
        (DT::I64, DT::Bool) => DT::I64,
        (DT::F64, dt) if !dt.is_float() && !dt.is_str() => DT::F64,
        (_, dt) if dt.is_str() => return number.dt.join(dt),
        (DT::Bool | DT::I64 | DT::F64, dt) => dt,
        (a, b) => a.join(b)?,
    })
}

/// The items of an array for a loop: all of them, or one for all.
fn spread<T: Copy>(n: usize, xs: &[T]) -> Option<&[T]> { if xs.len() == n { Some(xs) } else { None } }

#[inline(always)]
fn zip<T: Copy, U>(a: &[T], b: &[T], n: usize, f: impl Fn(T, T) -> U) -> Vec<U> {
    match (spread(n, a), spread(n, b)) {
        (Some(a), Some(b)) => a.iter().zip(b).map(|(a, b)| f(*a, *b)).collect(),
        (Some(a), None) => { let b = b[0]; a.iter().map(|a| f(*a, b)).collect() }
        (None, Some(b)) => { let a = a[0]; b.iter().map(|b| f(a, *b)).collect() }
        (None, None) => vec![f(a[0], b[0])],
    }
}

/// The same for floats, in memory that is used again.
#[inline(always)]
fn zip_f(a: &[f64], b: &[f64], n: usize, f: impl Fn(f64, f64) -> f64, mut check: impl FnMut(&[f64])) -> Vec<f64> {
    let mut out = room(n.max(1));
    // In blocks that stay in the fast memory of the processor for `check`.
    const BLOCK: usize = 2048;
    let block = |xs: &[f64], i: usize| -> std::ops::Range<usize> { i * BLOCK..xs.len().min((i + 1) * BLOCK) };
    match (spread(n, a), spread(n, b)) {
        (Some(a), Some(b)) => for i in 0..n.div_ceil(BLOCK) {
            out.extend(a[block(a, i)].iter().zip(&b[block(b, i)]).map(|(a, b)| f(*a, *b)));
            check(&out[i * BLOCK..]);
        },
        (Some(a), None) => { let b = b[0]; for i in 0..n.div_ceil(BLOCK) {
            out.extend(a[block(a, i)].iter().map(|a| f(*a, b)));
            check(&out[i * BLOCK..]);
        } }
        (None, Some(b)) => { let a = a[0]; for i in 0..n.div_ceil(BLOCK) {
            out.extend(b[block(b, i)].iter().map(|b| f(a, *b)));
            check(&out[i * BLOCK..]);
        } }
        (None, None) => { out.push(f(a[0], b[0])); check(&out); }
    }
    out
}

/// Runs `f` with the items of both arrays, in the shape that both have together. An array with one
/// item stays as it is.
fn with_both<R>(x: &Arr, y: &Arr, f: impl FnOnce(&Data, &Data, &Arr, &Arr, usize) -> R) -> Res<(R, Vec<usize>)> {
    let shape = common_shape(&[&x.shape, &y.shape])?;
    let n = count(&shape)?;
    let fit = |a: &Arr| if a.size() == 1 && n != 0 { Ok(a.clone()) } else { a.broadcast(&shape) };
    let (x, y) = (fit(x)?, fit(y)?);
    Ok((read_two(&x, &y, |dx, dy| f(dx, dy, &x, &y, n)), shape))
}

#[inline(always)]
fn floats(x: &Arr, y: &Arr, dt: DT, f: impl Fn(f64, f64) -> f64) -> Res<Arr> { floats_with(x, y, dt, f, |_| ()) }

/// The same, with a warning if a result isn't finite although the values were.
#[inline(always)]
fn checked(name: &str, x: &Arr, y: &Arr, dt: DT, f: impl Fn(f64, f64) -> f64) -> Res<Arr> {
    let mut is_fine = true;
    let out = floats_with(x, y, dt, f, |xs| is_fine &= all_finite(xs))?;
    if !is_fine { look(name, &out, &[x, y], name == "divide"); }
    Ok(out)
}

#[inline(always)]
fn floats_with(x: &Arr, y: &Arr, dt: DT, f: impl Fn(f64, f64) -> f64, check: impl FnMut(&[f64])) -> Res<Arr> {
    let (xs, shape) = with_both(x, y, |dx, dy, x, y, n| match dt {
        DT::F32 => zip_f(&x.f_in(dx), &y.f_in(dy), n, |a, b| f(a as f32 as f64, b as f32 as f64) as f32 as f64, check),
        _ => zip_f(&x.f_in(dx), &y.f_in(dy), n, f, check),
    })?;
    Ok(Arr::floats(xs, dt, shape))
}

fn ints(x: &Arr, y: &Arr, dt: DT, f: impl Fn(i64, i64) -> i64) -> Res<Arr> {
    let (xs, shape) = with_both(x, y, |dx, dy, x, y, n| match dt {
        DT::I64 => zip(&x.i_in(dx), &y.i_in(dy), n, f),
        _ => zip(&x.i_in(dx), &y.i_in(dy), n, |a, b| dt.wrap(f(a, b))),
    })?;
    Ok(Arr::ints(xs, dt, shape))
}

fn compare(x: &Arr, y: &Arr, dt: DT, ff: impl Fn(f64, f64) -> bool, fi: impl Fn(i64, i64) -> bool, fs: impl Fn(&str, &str) -> bool) -> Res<Arr> {
    let (xs, shape) = with_both(x, y, |dx, dy, x, y, n| match dt {
        d if d.is_float() => zip(&x.f_in(dx), &y.f_in(dy), n, |a, b| ff(a, b) as i64),
        DT::Str(_) => {
            let (a, b) = (x.vs(), y.vs());
            (0..n).map(|i| fs(&a[if a.len() == 1 { 0 } else { i }], &b[if b.len() == 1 { 0 } else { i }]) as i64).collect()
        }
        _ => zip(&x.i_in(dx), &y.i_in(dy), n, |a, b| fi(a, b) as i64),
    })?;
    Ok(Arr::ints(xs, DT::Bool, shape))
}

pub fn all_finite(xs: &[f64]) -> bool {
    const BITS: u64 = 0x7ff0_0000_0000_0000;
    !xs.iter().fold(false, |found, x| found | (x.to_bits() & BITS == BITS))
}

/// Says it if a result isn't finite although the values were.
fn look(name: &str, out: &Arr, from: &[&Arr], divides: bool) {
    let d = out.read();
    let Data::F(xs) = &*d else { return };
    if all_finite(xs) {
        return;
    }
    drop(d);
    let (out, from) = (out.vf(), from.iter().map(|a| a.vf()).collect::<Vec<_>>());
    let mut told = [false; 2];
    for (i, x) in out.iter().enumerate().filter(|(_, x)| !x.is_finite()) {
        let mut values = from.iter().map(|a| if a.len() == out.len() { a[i] } else if a.len() == 1 { a[0] } else { f64::NAN });
        let is_new = if x.is_nan() { values.all(|v| !v.is_nan()) } else { values.all(|v| v.is_finite()) };
        let k = x.is_nan() as usize;
        if is_new && !told[k] {
            told[k] = true;
            let what = match (x.is_nan(), divides) {
                (true, _) => "invalid value",
                (_, true) if from.last().is_some_and(|b| b.contains(&0.0)) => "divide by zero",
                _ => "overflow",
            };
            warn(format!("{} encountered in {}", what, name));
        }
        if told == [true; 2] {
            break;
        }
    }
}

pub fn floor_div_f(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return a / b;
    }
    let m = a % b;
    let mut d = (a - m) / b;
    if m != 0.0 && (b < 0.0) != (m < 0.0) {
        d -= 1.0;
    }
    if d == 0.0 {
        return 0f64.copysign(a / b);
    }
    let f = d.floor();
    if d - f > 0.5 { f + 1.0 } else { f }
}

pub fn mod_f(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        return f64::NAN;
    }
    let m = a % b;
    if m == 0.0 { 0f64.copysign(b) } else if (b < 0.0) != (m < 0.0) { m + b } else { m }
}

fn floor_div_i(a: i64, b: i64) -> i64 {
    if b == 0 { 0 } else { let d = a.wrapping_div(b); if a.wrapping_rem(b) != 0 && (a < 0) != (b < 0) { d - 1 } else { d } }
}

fn mod_i(a: i64, b: i64) -> i64 {
    if b == 0 { 0 } else { let m = a.wrapping_rem(b); if m != 0 && (m < 0) != (b < 0) { m + b } else { m } }
}

fn pow_i(mut a: i64, mut n: i64) -> i64 {
    let mut out = 1i64;
    while n > 0 {
        if n & 1 == 1 { out = out.wrapping_mul(a); }
        a = a.wrapping_mul(a);
        n >>= 1;
    }
    out
}

fn pow_f(a: f64, b: f64) -> f64 {
    match b {
        2.0 => a * a,
        1.0 => a,
        0.5 => a.sqrt(),
        _ => a.powf(b),
    }
}

/// The name of the function for an operator.
pub fn sign_name(sign: &str) -> Option<&'static str> {
    Some(match sign {
        "+" => "add", "-" => "subtract", "*" => "multiply", "/" => "divide", "//" => "floor_divide", "%" => "remainder",
        "**" => "power", "@" => "matmul", "&" => "bitwise_and", "|" => "bitwise_or", "^" => "bitwise_xor",
        "<<" => "left_shift", ">>" => "right_shift", "<" => "less", "<=" => "less_equal", ">" => "greater",
        ">=" => "greater_equal", "==" => "equal", "!=" => "not_equal",
        _ => return None,
    })
}

fn no_loop(name: &str, a: DT, b: DT) -> Error {
    if a.is_str() || b.is_str() {
        return Error("TypeError", format!("ufunc '{}' did not contain a loop with signature matching types ({}, {}) -> None", name, print::dtype_repr(a), print::dtype_repr(b)));
    }
    Error("TypeError", format!("ufunc '{}' not supported for the input types, and the inputs could not be safely coerced to any supported types according to the casting rule ''safe''", name))
}

/// A function of two arrays. Gives nothing if there is none with this name.
pub fn binary(name: &str, a: &V, b: &V) -> Option<Res<Arr>> {
    let known = [
        "add", "subtract", "multiply", "divide", "true_divide", "floor_divide", "remainder", "mod", "fmod", "power", "pow", "float_power",
        "maximum", "minimum", "fmax", "fmin", "arctan2", "atan2", "hypot", "logaddexp", "logaddexp2", "copysign", "greater", "greater_equal",
        "less", "less_equal", "equal", "not_equal", "logical_and", "logical_or", "logical_xor", "bitwise_and", "bitwise_or", "bitwise_xor",
        "left_shift", "right_shift", "gcd", "lcm", "heaviside", "nextafter",
    ];
    known.contains(&name).then(|| binary_of(name, a, b))
}

fn binary_of(name: &str, a: &V, b: &V) -> Res<Arr> {
    if matches!(name, "equal" | "not_equal" | "less" | "less_equal" | "greater" | "greater_equal") {
        // Python numbers of any size can be compared.
        let ((x, wx), (y, wy)) = (operand(a)?, operand(b)?);
        if x.dt.is_str() != y.dt.is_str() {
            if matches!(name, "equal" | "not_equal") {
                let shape = common_shape(&[&x.shape, &y.shape])?;
                return Ok(Arr::ints(vec![(name == "not_equal") as i64; count(&shape)?], DT::Bool, shape));
            }
            return Err(no_loop(name, x.dt, y.dt));
        }
        let dt = if (wx || wy) && !x.dt.is_float() && !y.dt.is_float() { if x.dt.is_str() { x.dt } else { DT::I64 } } else { pair(a, b)?.2 };
        return match name {
            "equal" => compare(&x, &y, dt, |a, b| a == b, |a, b| a == b, |a, b| a == b),
            "not_equal" => compare(&x, &y, dt, |a, b| a != b, |a, b| a != b, |a, b| a != b),
            "less" => compare(&x, &y, dt, |a, b| a < b, |a, b| a < b, |a, b| a < b),
            "less_equal" => compare(&x, &y, dt, |a, b| a <= b, |a, b| a <= b, |a, b| a <= b),
            "greater" => compare(&x, &y, dt, |a, b| a > b, |a, b| a > b, |a, b| a > b),
            _ => compare(&x, &y, dt, |a, b| a >= b, |a, b| a >= b, |a, b| a >= b),
        };
    }
    if name.starts_with("logical_") {
        let truth = |v: &V| -> Res<Arr> { Ok(math::truths(&operand(v)?.0)) };
        let (x, y) = (truth(a)?, truth(b)?);
        return match name {
            "logical_and" => ints(&x, &y, DT::Bool, |a, b| a & b),
            "logical_or" => ints(&x, &y, DT::Bool, |a, b| a | b),
            _ => ints(&x, &y, DT::Bool, |a, b| a ^ b),
        };
    }
    let (x, y, dt) = pair(a, b)?;
    if dt.is_str() {
        if name != "add" {
            return Err(no_loop(name, x.dt, y.dt));
        }
        let (xs, shape) = with_both(&x, &y, |_, _, x, y, n| {
            let (a, b) = (x.vs(), y.vs());
            (0..n).map(|i| format!("{}{}", a[if a.len() == 1 { 0 } else { i }], b[if b.len() == 1 { 0 } else { i }])).collect::<Vec<_>>()
        })?;
        return Ok(Arr::texts(xs, shape));
    }
    let float = if dt.is_float() { dt } else if matches!(name, "divide" | "true_divide" | "float_power") || dt.size() > 2 { DT::F64 } else if dt.size() == 2 { DT::F32 } else { DT::F64 };
    let looked = |name: &str, out: Arr| { look(name, &out, &[&x, &y], matches!(name, "divide" | "floor_divide" | "power")); Ok(out) };
    if dt == DT::Bool && matches!(name, "subtract" | "floor_divide" | "remainder" | "mod" | "power" | "pow" | "left_shift" | "right_shift" | "fmod") {
        if name == "subtract" {
            fail!("TypeError", "numpy boolean subtract, the `-` operator, is not supported, use the bitwise_xor, the `^` operator, or the logical_xor function instead.");
        }
        // These give small numbers in NumPy, too.
        return binary_of(name, &V::Arr(x.cast(DT::I8)), &V::Arr(y.cast(DT::I8)));
    }
    let zero = |what: &str| if y.vi().contains(&0) { warn(format!("divide by zero encountered in {}", what)) };
    if dt.is_float() {
        let f = |f: fn(f64, f64) -> f64| floats(&x, &y, dt, f);
        match name {
            // Written out, so that each gets a fast loop of its own.
            "add" => return checked("add", &x, &y, dt, |a, b| a + b),
            "subtract" => return checked("subtract", &x, &y, dt, |a, b| a - b),
            "multiply" => return checked("multiply", &x, &y, dt, |a, b| a * b),
            "floor_divide" => return looked("floor_divide", f(floor_div_f)?),
            "remainder" | "mod" => return looked("remainder", f(mod_f)?),
            "fmod" => return looked("fmod", f(|a, b| a % b)?),
            "power" | "pow" => return looked("power", match operand(b)?.0.scalar() {
                Some(V::Num(n)) if n.f() == 2.0 => floats(&x, &y, dt, |a, _| a * a)?,
                _ => f(pow_f)?,
            }),
            "maximum" => return floats(&x, &y, dt, |a, b| if a.is_nan() || a >= b { a } else { b }),
            "minimum" => return floats(&x, &y, dt, |a, b| if a.is_nan() || a <= b { a } else { b }),
            "fmax" => return f(f64::max),
            "fmin" => return f(f64::min),
            _ => {}
        }
    } else {
        let f = |f: fn(i64, i64) -> i64| ints(&x, &y, dt, f);
        match name {
            "add" if dt == DT::Bool => return f(|a, b| a | b),
            "multiply" if dt == DT::Bool => return f(|a, b| a & b),
            "add" => return ints(&x, &y, dt, |a, b| a.wrapping_add(b)),
            "subtract" => return ints(&x, &y, dt, |a, b| a.wrapping_sub(b)),
            "multiply" => return ints(&x, &y, dt, |a, b| a.wrapping_mul(b)),
            "floor_divide" => { zero("floor_divide"); return f(floor_div_i) }
            "remainder" | "mod" => { zero("remainder"); return f(mod_i) }
            "fmod" => { zero("fmod"); return f(|a, b| if b == 0 { 0 } else { a.wrapping_rem(b) }) }
            "power" | "pow" => {
                if y.vi().iter().any(|n| *n < 0) {
                    fail!("ValueError", "Integers to negative integer powers are not allowed.");
                }
                return f(pow_i);
            }
            "maximum" | "fmax" => return ints(&x, &y, dt, |a, b| a.max(b)),
            "minimum" | "fmin" => return ints(&x, &y, dt, |a, b| a.min(b)),
            "bitwise_and" => return f(|a, b| a & b),
            "bitwise_or" => return f(|a, b| a | b),
            "bitwise_xor" => return f(|a, b| a ^ b),
            "left_shift" => {
                let bits = 8 * dt.size() as i64;
                return ints(&x, &y, dt, |a, b| if (0..bits).contains(&b) { a << b } else { 0 });
            }
            "right_shift" => return f(|a, b| if (0..64).contains(&b) { a >> b } else if a < 0 { -1 } else { 0 }),
            "gcd" => return f(gcd),
            "lcm" => return f(|a, b| if a == 0 || b == 0 { 0 } else { (a / gcd(a, b)).wrapping_mul(b).wrapping_abs() }),
            _ => {}
        }
    }
    let f = |f: fn(f64, f64) -> f64| floats(&x, &y, float, f);
    match name {
        "divide" | "true_divide" => checked("divide", &x, &y, float, |a, b| a / b),
        "float_power" => looked("float_power", floats(&x, &y, DT::F64, f64::powf)?),
        "arctan2" | "atan2" => f(f64::atan2),
        "hypot" => f(f64::hypot),
        "copysign" => f(f64::copysign),
        "heaviside" => f(|a, b| if a.is_nan() { a } else if a < 0.0 { 0.0 } else if a > 0.0 { 1.0 } else { b }),
        "logaddexp" => f(|a, b| if a == b { a + std::f64::consts::LN_2 } else { a.max(b) + (-(a - b).abs()).exp().ln_1p() }),
        "logaddexp2" => f(|a, b| if a == b { a + 1.0 } else { a.max(b) + (-(a - b).abs()).exp2().ln_1p() / std::f64::consts::LN_2 }),
        "nextafter" => f(|a, b| if a.is_nan() || b.is_nan() { f64::NAN } else if a == b { b } else if a == 0.0 { f64::from_bits(1).copysign(b) } else {
            f64::from_bits(if (b > a) == (a > 0.0) { a.to_bits() + 1 } else { a.to_bits() - 1 })
        }),
        _ => Err(no_loop(name, x.dt, y.dt)),
    }
}

pub fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a as i64
}

/// `a op= b`: changes the array itself.
pub fn in_place(name: &str, a: &Arr, b: &V) -> Res<()> {
    if name == "matmul" {
        let new = linalg::matmul(a, &array(b, None)?)?;
        return a.assign(&array(&new, None)?);
    }
    let (_, y, dt) = pair(&V::Arr(a.clone()), b)?;
    let dt = if matches!(name, "divide") && !dt.is_float() { DT::F64 } else { dt };
    let fits = dt == a.dt || a.dt.is_float() && !dt.is_str() || a.dt.is_int() && dt.is_int() && (a.dt.range().0 < 0 || dt.range().0 == 0);
    if !fits {
        fail!("TypeError", "Cannot cast ufunc '{}' output from {} to {} with casting rule 'same_kind'", name, print::dtype_repr(dt), print::dtype_repr(a.dt));
    }
    let is_apart = !std::sync::Arc::ptr_eq(&a.buf, &y.buf);
    let is_simple = a.dt == DT::F64 && a.is_contiguous() && is_apart && (y.size() == 1 || y.shape == a.shape) && y.ndim() <= a.ndim();
    if is_simple && matches!(name, "add" | "subtract" | "multiply" | "divide") {
        let ys = y.vf_or_borrow();
        let n = a.size();
        let at = if n == 0 { 0 } else { a.offset as usize };
        if let Data::F(d) = &mut *a.write() {
            let d = &mut d[at..at + n];
            match name {
                "add" => each(d, &ys, |x, y| x + y),
                "subtract" => each(d, &ys, |x, y| x - y),
                "multiply" => each(d, &ys, |x, y| x * y),
                _ => each(d, &ys, |x, y| x / y),
            }
        }
        if name == "divide" { look("divide", a, &[&y], false) }
        return Ok(());
    }
    let Some(new) = binary(name, &V::Arr(a.clone()), b) else { fail!("TypeError", "`{}=` isn't there for arrays", name) };
    let new = new?;
    if common_shape(&[&a.shape, &new.shape])? != a.shape {
        fail!("ValueError", "non-broadcastable output operand with shape {} doesn't match the broadcast shape {}", shape_text(&a.shape).replace(' ', ""), shape_text(&new.shape).replace(' ', ""));
    }
    a.assign(&new)
}

fn each(d: &mut [f64], ys: &[f64], f: impl Fn(f64, f64) -> f64) {
    if let [y] = ys {
        d.iter_mut().for_each(|x| *x = f(*x, *y));
    } else {
        d.iter_mut().zip(ys).for_each(|(x, y)| *x = f(*x, *y));
    }
}

impl Arr {
    fn vf_or_borrow(&self) -> Vec<f64> { self.vf() }
}

/// `name.reduce(...)` and so on use this: the function of two numbers.
pub fn two(name: &str, a: V, b: V) -> Res {
    match binary(name, &a, &b) {
        Some(r) => Ok(r?.out()),
        None => fail!("TypeError", "`{}` isn't a function of two arrays", name),
    }
}
