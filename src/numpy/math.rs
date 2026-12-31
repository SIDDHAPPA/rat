//! Functions of one array, item by item.

use crate::*;

pub fn truths(a: &Arr) -> Arr {
    let xs = match a.dt {
        DT::Bool => return a.clone(),
        DT::Str(_) => a.vs().iter().map(|s| !s.is_empty() as i64).collect(),
        d if d.is_float() => a.f_in(&a.read()).iter().map(|x| (*x != 0.0) as i64).collect(),
        _ => a.i_in(&a.read()).iter().map(|x| (*x != 0) as i64).collect(),
    };
    Arr::ints(xs, DT::Bool, a.shape.clone())
}

fn function(name: &str) -> Option<fn(f64) -> f64> {
    Some(match name {
        "sqrt" => f64::sqrt,
        "cbrt" => f64::cbrt,
        "exp" => f64::exp,
        "exp2" => f64::exp2,
        "expm1" => f64::exp_m1,
        "log" => f64::ln,
        "log2" => f64::log2,
        "log10" => f64::log10,
        "log1p" => f64::ln_1p,
        "sin" => f64::sin,
        "cos" => f64::cos,
        "tan" => f64::tan,
        "arcsin" | "asin" => f64::asin,
        "arccos" | "acos" => f64::acos,
        "arctan" | "atan" => f64::atan,
        "sinh" => f64::sinh,
        "cosh" => f64::cosh,
        "tanh" => f64::tanh,
        "arcsinh" | "asinh" => |x| unsafe { asinh(x) },
        "arccosh" | "acosh" => |x| unsafe { acosh(x) },
        "arctanh" | "atanh" => |x| unsafe { atanh(x) },
        "deg2rad" | "radians" => |x| x * (std::f64::consts::PI / 180.0),
        "rad2deg" | "degrees" => |x| x * (180.0 / std::f64::consts::PI),
        "fabs" => f64::abs,
        "rint" => f64::round_ties_even,
        "reciprocal" => |x| 1.0 / x,
        "sinc" => |x| { let y = std::f64::consts::PI * if x == 0.0 { 1.0e-20 } else { x }; y.sin() / y },
        "spacing" => |x| f64::from_bits(x.abs().to_bits() + 1) - x.abs(),
        _ => return None,
    })
}

// The ones of the C library, whose last digits are those of NumPy. SAFETY of the calls: they only
// take and give a number.
#[cfg_attr(target_os = "linux", link(name = "m"))]
extern "C" {
    fn asinh(x: f64) -> f64;
    fn acosh(x: f64) -> f64;
    fn atanh(x: f64) -> f64;
}

/// `f` of all items, as a new array of the type `dt`.
pub fn map_f(a: &Arr, dt: DT, f: impl Fn(f64) -> f64) -> Arr {
    let d = a.read();
    let xs = a.f_in(&d);
    let mut out = room(xs.len());
    if dt == DT::F32 { out.extend(xs.iter().map(|x| f(*x) as f32 as f64)) } else { out.extend(xs.iter().map(|x| f(*x))) }
    Arr::floats(out, dt, a.shape.clone())
}

fn map_i(a: &Arr, dt: DT, f: impl Fn(i64) -> i64) -> Arr {
    let d = a.read();
    Arr::ints(a.i_in(&d).iter().map(|x| dt.wrap(f(*x))).collect(), dt, a.shape.clone())
}

/// A function of one array. Gives nothing if there is none with this name.
pub fn single(name: &str, v: &V) -> Option<Res<Arr>> {
    let is_ours = function(name).is_some() || matches!(
        name,
        "abs" | "absolute" | "negative" | "positive" | "sign" | "square" | "floor" | "ceil" | "trunc" | "fix" | "isnan" | "isinf"
            | "isfinite" | "signbit" | "logical_not" | "invert" | "bitwise_not" | "bitwise_invert" | "bitwise_count"
    );
    is_ours.then(|| single_of(name, &array(v, None)?))
}

fn single_of(name: &str, a: &Arr) -> Res<Arr> {
    let none = || -> Res<Arr> {
        fail!("TypeError", "ufunc '{}' not supported for the input types, and the inputs could not be safely coerced to any supported types according to the casting rule ''safe''", name)
    };
    if a.dt.is_str() {
        return none();
    }
    if name == "reciprocal" && !a.dt.is_float() {
        return Ok(map_i(a, a.dt, |x| match x { 1 => 1, -1 => -1, 0 => i64::MIN, _ => 0 }));
    }
    if let Some(f) = function(name) {
        let dt = match a.dt {
            d if d.is_float() => d,
            DT::I16 | DT::U16 => DT::F32,
            DT::Bool | DT::I8 | DT::U8 => fail!("TypeError", "`np.{}` of {} gives float16, which Rat's own numpy doesn't have. Write `.astype(float)` first", name, a.dt.name()),
            _ => DT::F64,
        };
        let out = if name == "sqrt" { map_f(a, dt, |x| x.sqrt()) } else { map_f(a, dt, f) };
        look_one(name, &out, a);
        return Ok(out);
    }
    let bools = |f: fn(f64) -> bool| {
        let d = a.read();
        Arr::ints(a.f_in(&d).iter().map(|x| f(*x) as i64).collect(), DT::Bool, a.shape.clone())
    };
    let is_float = a.dt.is_float();
    Ok(match name {
        "abs" | "absolute" if is_float => map_f(a, a.dt, f64::abs),
        "abs" | "absolute" => map_i(a, a.dt, i64::wrapping_abs),
        "negative" if is_float => map_f(a, a.dt, |x| -x),
        "negative" if a.dt == DT::Bool => fail!("TypeError", "The numpy boolean negative, the `-` operator, is not supported, use the `~` operator or the logical_not function instead."),
        "negative" => map_i(a, a.dt, i64::wrapping_neg),
        "positive" if a.dt == DT::Bool => return none(),
        "positive" => a.copy(),
        "sign" if is_float => map_f(a, a.dt, |x| if x.is_nan() { x } else if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }),
        "sign" if a.dt == DT::Bool => return none(),
        "sign" => map_i(a, a.dt, i64::signum),
        "square" if is_float => map_f(a, a.dt, |x| x * x),
        "square" => map_i(a, if a.dt == DT::Bool { DT::I8 } else { a.dt }, |x| x.wrapping_mul(x)),
        "floor" | "ceil" | "trunc" | "fix" if !is_float => a.copy(),
        "floor" => map_f(a, a.dt, f64::floor),
        "ceil" => map_f(a, a.dt, f64::ceil),
        "trunc" | "fix" => map_f(a, a.dt, f64::trunc),
        "isnan" => bools(f64::is_nan),
        "isinf" => bools(f64::is_infinite),
        "isfinite" => bools(f64::is_finite),
        "signbit" => bools(f64::is_sign_negative),
        "logical_not" => map_i(&truths(a), DT::Bool, |x| 1 - x),
        "bitwise_count" if !is_float => map_i(a, DT::U8, |x| x.unsigned_abs().count_ones() as i64),
        _ if is_float => return none(),
        _ if a.dt == DT::Bool => map_i(a, DT::Bool, |x| 1 - x),
        _ => map_i(a, a.dt, |x| !x),
    })
}

fn look_one(name: &str, out: &Arr, from: &Arr) {
    if let Data::F(xs) = &*out.read() {
        if ops::all_finite(xs) {
            return;
        }
        let from = from.vf();
        for (is_nan, what) in [(true, "invalid value"), (false, if name.starts_with("log") || name == "reciprocal" || name.ends_with("tanh") { "divide by zero" } else { "overflow" })] {
            if xs.iter().zip(&from).any(|(y, x)| if is_nan { y.is_nan() && !x.is_nan() } else { y.is_infinite() && x.is_finite() }) {
                warn(format!("{} encountered in {}", what, name));
            }
        }
    }
}

/// `np.round(a, decimals)`
pub fn round(a: &Arr, decimals: i64) -> Arr {
    if !a.dt.is_float() {
        if decimals >= 0 {
            return a.copy();
        }
        let p = 10f64.powi(-decimals as i32);
        return map_i(a, a.dt, |x| ((x as f64 / p).round_ties_even() * p) as i64);
    }
    let p = 10f64.powi(decimals.unsigned_abs() as i32);
    match decimals {
        0 => map_f(a, a.dt, f64::round_ties_even),
        d if d > 0 => map_f(a, a.dt, |x| if a.dt == DT::F32 { ((x * p) as f32).round_ties_even() as f64 / p } else { (x * p).round_ties_even() / p }),
        _ => map_f(a, a.dt, |x| (x / p).round_ties_even() * p),
    }
}
