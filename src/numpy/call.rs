//! The functions, methods and attributes by their names.

use crate::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// All functions with the names of their arguments.
const FUNCTIONS: &str = "
array object dtype copy order ndmin|asarray a dtype|asanyarray a dtype|ascontiguousarray a dtype|copy a|zeros shape dtype|ones shape dtype|empty shape dtype|full shape fill_value dtype
zeros_like a dtype order subok shape|ones_like a dtype order subok shape|empty_like a dtype order subok shape|full_like a fill_value dtype order subok shape
eye N M k dtype|identity n dtype|arange start stop step dtype|linspace start stop num endpoint retstep dtype axis|logspace start stop num endpoint base dtype|geomspace start stop num endpoint dtype
diag v k|diagflat v k|diagonal a offset|tri N M k dtype|tril m k|triu m k|tril_indices n k m|triu_indices n k m|meshgrid * indexing|indices dimensions dtype|vander x N increasing|fromiter iter dtype count
sum a axis dtype out keepdims initial where|prod a axis dtype out keepdims initial where|mean a axis dtype out keepdims where|std a axis dtype out ddof keepdims where mean correction|var a axis dtype out ddof keepdims where mean correction
min a axis out keepdims initial where|max a axis out keepdims initial where|amin a axis out keepdims initial where|amax a axis out keepdims initial where|ptp a axis out keepdims
any a axis out keepdims where|all a axis out keepdims where|count_nonzero a axis keepdims|argmin a axis out keepdims|argmax a axis out keepdims|nanargmin a axis out keepdims|nanargmax a axis out keepdims
nansum a axis dtype out keepdims|nanprod a axis dtype out keepdims|nanmean a axis dtype out keepdims|nanstd a axis dtype out ddof keepdims|nanvar a axis dtype out ddof keepdims|nanmin a axis out keepdims|nanmax a axis out keepdims|nanmedian a axis out overwrite_input keepdims
median a axis out overwrite_input keepdims|percentile a q axis out overwrite_input method keepdims|quantile a q axis out overwrite_input method keepdims|nanpercentile a q axis out overwrite_input method keepdims|nanquantile a q axis out overwrite_input method keepdims|average a axis weights returned keepdims
cumsum a axis dtype out|cumprod a axis dtype out|nancumsum a axis dtype out|diff a n axis prepend append|ediff1d ary|gradient f * axis|trapezoid y x dx axis|cross a b|interp x xp fp left right period
round a decimals out|around a decimals out|clip a a_min a_max out min max|nan_to_num x copy nan posinf neginf|real a|imag a|trim_zeros filt trim|shares_memory a b|may_share_memory a b|conj a|conjugate a|divmod x1 x2|modf x
reshape a shape order copy|ravel a order|transpose a axes|permute_dims a axes|matrix_transpose x|swapaxes a axis1 axis2|moveaxis a source destination|expand_dims a axis|squeeze a axis|broadcast_to array shape|broadcast_arrays *|broadcast_shapes *|atleast_1d ary|atleast_2d ary|atleast_3d ary
concatenate arrays axis out dtype|concat arrays axis out dtype|stack arrays axis out dtype|vstack tup dtype|hstack tup dtype|dstack tup|column_stack tup|block arrays|append arr values axis|insert arr obj values axis|delete arr obj axis
split ary indices_or_sections axis|array_split ary indices_or_sections axis|hsplit ary indices_or_sections|vsplit ary indices_or_sections|dsplit ary indices_or_sections|unstack x axis
tile A reps|repeat a repeats axis|flip m axis|fliplr m|flipud m|roll a shift axis|rot90 m k|resize a new_shape|pad array pad_width mode constant_values
where condition x y|nonzero a|flatnonzero a|argwhere a|select condlist choicelist default|choose a choices|extract condition arr|take a indices axis out mode|take_along_axis arr indices axis|put_along_axis arr indices values axis|put a ind v|copyto dst src|ndindex *|ndenumerate arr|putmask a mask values|place arr mask vals|compress condition a axis
sort a axis kind order stable|argsort a axis kind order stable|lexsort keys axis|partition a kth axis|argpartition a kth axis|searchsorted a v side sorter|digitize x bins right|unique ar return_index return_inverse return_counts axis equal_nan|unique_values x|unique_counts x
isin element test_elements assume_unique invert|intersect1d ar1 ar2 assume_unique return_indices|union1d ar1 ar2|setdiff1d ar1 ar2 assume_unique|setxor1d ar1 ar2 assume_unique
bincount x weights minlength|histogram a bins range density weights|histogram_bin_edges a bins range weights|convolve a v mode|correlate a v mode|cov m y rowvar bias ddof|corrcoef x y rowvar
dot a b out|vdot a b|inner a b|outer a b out|matmul x1 x2|kron a b|tensordot a b axes|einsum subscripts * optimize|trace a offset|fill_diagonal a val wrap|diag_indices n ndim|vecdot x1 x2
allclose a b rtol atol equal_nan|isclose a b rtol atol equal_nan|array_equal a1 a2 equal_nan|array_equiv a1 a2|isscalar element|ndim a|shape a|size a axis|iterable y|unravel_index indices shape order|ravel_multi_index multi_index dims mode|ix_ *
polyfit x y deg rcond|polyval p x|polyadd a1 a2|polymul a1 a2|polyder p m|polyint p m k
set_printoptions precision threshold edgeitems linewidth suppress nanstr infstr formatter sign floatmode|array2string a max_line_width precision suppress_small separator prefix|array_str a max_line_width precision suppress_small|array_repr arr max_line_width precision suppress_small
finfo dtype|iinfo type|dtype dtype|result_type *|promote_types type1 type2|errstate divide invalid over under all|seterr all divide over under invalid|isposinf x|isneginf x|apply_along_axis func1d axis arr|vectorize pyfunc
linalg.norm x ord axis keepdims|linalg.inv a|linalg.solve a b|linalg.det a|linalg.slogdet a|linalg.cholesky a upper|linalg.qr a mode|linalg.eigh a UPLO|linalg.eigvalsh a UPLO|linalg.svd a full_matrices compute_uv hermitian|linalg.svdvals x|linalg.pinv a rcond|linalg.matrix_rank A tol|linalg.matrix_power a n|linalg.lstsq a b rcond|linalg.cond x p|linalg.multi_dot arrays|linalg.outer x1 x2|linalg.matmul x1 x2|linalg.trace x offset|linalg.vector_norm x axis keepdims ord|linalg.matrix_norm x axis keepdims ord|linalg.cross x1 x2
random.default_rng seed|random.Generator bit_generator|random.seed seed|random.rand *|random.randn *|random.random size|random.random_sample size|random.ranf size|random.sample size|random.randint low high size dtype|random.uniform low high size|random.normal loc scale size|random.standard_normal size|random.exponential scale size|random.standard_exponential size|random.choice a size replace p|random.shuffle x|random.permutation x|random.lognormal mean sigma size|random.RandomState seed|random.poisson lam size|random.binomial n p size|random.gamma shape scale size|random.standard_gamma shape size|random.beta a b size|random.chisquare df size|random.laplace loc scale size
";

/// What a generator has.
const GENERATOR: &str = "
random size dtype out|integers low high size dtype endpoint|uniform low high size|normal loc scale size|standard_normal size dtype out|exponential scale size|standard_exponential size dtype method out|choice a size replace p axis shuffle|shuffle x axis|permutation x axis|permuted x axis out|lognormal mean sigma size|poisson lam size|binomial n p size|gamma shape scale size|standard_gamma shape size|beta a b size|chisquare df size|laplace loc scale size|rand *|randn *|randint low high size dtype|random_sample size
";

const ONE: &str = "sqrt cbrt exp exp2 expm1 log log2 log10 log1p sin cos tan arcsin asin arccos acos arctan atan sinh cosh tanh arcsinh asinh arccosh acosh arctanh atanh deg2rad radians rad2deg degrees fabs rint reciprocal sinc spacing abs absolute negative positive sign square floor ceil trunc fix isnan isinf isfinite signbit logical_not invert bitwise_not bitwise_invert bitwise_count";
const TWO: &str = "add subtract multiply divide true_divide floor_divide remainder mod fmod power pow float_power maximum minimum fmax fmin arctan2 atan2 hypot logaddexp logaddexp2 copysign greater greater_equal less less_equal equal not_equal logical_and logical_or logical_xor bitwise_and bitwise_or bitwise_xor left_shift right_shift gcd lcm heaviside nextafter";
const TYPES: &str = "bool bool_ int8 int16 int32 int64 uint8 uint16 uint32 float32 float64 int_ intp intc short byte ubyte ushort uintc long longlong single double str_ ndarray generic number integer signedinteger unsignedinteger floating inexact character";
const PLACES: &str = "numpy linalg random pi e inf nan newaxis euler_gamma ndarray __version__ linalg.LinAlgError";

enum Kind { Function(Vec<&'static str>), Two, Reduce, Other }

fn all_names() -> &'static HashMap<&'static str, Kind> {
    static ALL: OnceLock<HashMap<&'static str, Kind>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = HashMap::new();
        for line in FUNCTIONS.split(['|', '\n']).filter(|l| !l.is_empty()) {
            let mut words = line.split(' ');
            all.insert(words.next().unwrap_or(""), Kind::Function(words.collect()));
        }
        for line in GENERATOR.split(['|', '\n']).filter(|l| !l.is_empty()) {
            let mut words = line.split(' ');
            let name: &'static str = format!("rng.{}", words.next().unwrap_or("")).leak();
            all.insert(name, Kind::Function(words.collect()));
        }
        ONE.split(' ').for_each(|n| { all.insert(n, Kind::Function(vec!["x", "out", "where", "dtype"])); });
        TWO.split(' ').for_each(|n| {
            all.insert(n, Kind::Two);
            for (m, _) in [("reduce", 0), ("accumulate", 0), ("outer", 0), ("at", 0)] {
                all.insert(format!("{}.{}", n, m).leak(), Kind::Reduce);
            }
        });
        TYPES.split(' ').chain(PLACES.split(' ')).for_each(|n| { all.insert(n, Kind::Other); });
        all
    })
}

/// Is there something with this name, such as `linalg.norm`, in the module?
pub fn known(name: &str) -> bool { all_names().contains_key(name) }

fn no_name(name: &str) -> Error {
    Error("AttributeError", format!("Rat's own numpy has no `{}`. To use the NumPy of Python instead: `rat add --python numpy`", name))
}

/// The arguments of a call by their names.
struct Args { name: &'static str, all: Vec<(&'static str, V)>, rest: Vec<V> }

static NOTHING: V = V::None;

impl Args {
    fn new(name: &'static str, names: &[&'static str], args: &[V], named: &[(String, V)]) -> Res<Args> {
        let short = name.rsplit('.').next().unwrap_or(name);
        let mut out = Args { name: short, all: Vec::with_capacity(args.len() + named.len()), rest: Vec::new() };
        let takes_all = names.iter().position(|n| *n == "*");
        for (i, a) in args.iter().enumerate() {
            match names.get(i) {
                Some(n) if takes_all.is_none_or(|t| i < t) => out.all.push((n, a.clone())),
                _ if takes_all.is_some() => out.rest.push(a.clone()),
                _ => fail!("TypeError", "{}() takes at most {} arguments ({} given)", short, names.len(), args.len()),
            }
        }
        for (n, v) in named {
            let Some(known) = names.iter().find(|k| *k == n && *n != "*") else {
                fail!("TypeError", "{}() got an unexpected keyword argument '{}'", short, n)
            };
            if out.has(known) {
                fail!("TypeError", "{}() got multiple values for argument '{}'", short, n);
            }
            let is_default = matches!(v, V::None) || n == "optimize" || n == "casting" || matches!((short, n.as_str()), ("reshape" | "ravel", "order")) || matches!((n.as_str(), v), ("order", V::Str(s)) if matches!(s.as_str(), "C" | "K" | "A"));
            if matches!(n.as_str(), "out" | "where" | "initial" | "order" | "subok" | "sorter" | "rcond" | "tol" | "period" | "formatter" | "nanstr" | "infstr") && !is_default {
                fail!("NotImplementedError", "Rat's own numpy doesn't have `{}=` for `{}`", n, short);
            }
            out.all.push((known, v.clone()));
        }
        Ok(out)
    }
    fn has(&self, name: &str) -> bool { self.all.iter().any(|(n, _)| *n == name) }
    fn get(&self, name: &str) -> &V { self.all.iter().find(|(n, _)| *n == name).map_or(&NOTHING, |(_, v)| v) }
    fn need(&self, name: &str) -> Res<&V> {
        match self.all.iter().find(|(n, _)| *n == name) {
            Some((_, v)) => Ok(v),
            None => fail!("TypeError", "{}() missing 1 required positional argument: '{}'", self.name, name),
        }
    }
    fn arr(&self, name: &str) -> Res<Arr> { array(self.need(name)?, None) }
    /// An array that the function changes.
    fn own(&self, name: &str) -> Res<Arr> {
        match self.need(name)? {
            V::Arr(a) => Ok(a.clone()),
            _ => fail!("TypeError", "`{}` changes its argument, and a list would only be copied. Give it an array", self.name),
        }
    }
    fn int(&self, name: &str, or: i64) -> Res<i64> { if matches!(self.get(name), V::None) { Ok(or) } else { int(self.get(name), name) } }
    fn float(&self, name: &str, or: f64) -> Res<f64> { if matches!(self.get(name), V::None) { Ok(or) } else { float(self.get(name), name) } }
    fn flag(&self, name: &str, or: bool) -> Res<bool> { if matches!(self.get(name), V::None) { Ok(or) } else { truth(self.get(name)) } }
    fn dtype(&self) -> Res<Option<DT>> { if matches!(self.get("dtype"), V::None) { Ok(None) } else { dtype(self.get("dtype")).map(Some) } }
    fn word(&self, name: &str, or: &str) -> Res<String> {
        match self.get(name) {
            V::None => Ok(or.to_string()),
            V::Str(s) | V::Text(s) => Ok(s.clone()),
            _ => fail!("TypeError", "`{}` of {}() must be a text", name, self.name),
        }
    }
}

pub fn int(v: &V, what: &str) -> Res<i64> {
    match v {
        V::Int(n) => Ok(*n),
        V::Bool(b) => Ok(*b as i64),
        V::Num(x) if !x.dt.is_float() => Ok(x.i()),
        V::Arr(a) if a.ndim() == 0 && a.dt.is_int() => Ok(a.vi()[0]),
        v => fail!("TypeError", "'{}' object cannot be interpreted as an integer (for `{}`)", class_name(v), what),
    }
}

pub fn float(v: &V, what: &str) -> Res<f64> {
    match v {
        V::Int(n) => Ok(*n as f64),
        V::Bool(b) => Ok(*b as i64 as f64),
        V::Float(x) => Ok(*x),
        V::Num(x) => Ok(x.f()),
        V::Arr(a) if a.ndim() == 0 && !a.dt.is_str() => Ok(a.vf()[0]),
        v => fail!("TypeError", "`{}` must be a real number, not {}", what, class_name(v)),
    }
}

pub fn dtype(v: &V) -> Res<DT> {
    let name = match v {
        V::DType(d) => return Ok(*d),
        V::Str(s) | V::Text(s) => s.as_str(),
        V::Name("integer" | "signedinteger") => "int64",
        V::Name("floating" | "number") => "float64",
        V::Name(n) => n,
        v => fail!("TypeError", "Cannot interpret '{}' as a data type", repr(v)),
    };
    if let Some(d) = DT::parse(name) {
        return Ok(d);
    }
    if ["float16", "half", "uint64", "complex", "complex64", "complex128", "object", "longdouble", "datetime64", "uint", "uintp", "ulonglong"].contains(&name) {
        fail!("TypeError", "Rat's own numpy has no arrays of {}. It has bool, int8 to int64, uint8 to uint32, float32, float64 and str", name);
    }
    fail!("TypeError", "data type '{}' not understood", name)
}

fn list(v: &V) -> Res<Vec<V>> {
    Ok(match v {
        V::List(xs) | V::Tuple(xs) | V::Named(_, _, xs) => xs.clone(),
        V::Ints(xs) => xs.iter().map(|x| V::Int(*x)).collect(),
        V::Floats(xs) => xs.iter().map(|x| V::Float(*x)).collect(),
        V::Arr(a) => a.items()?,
        v => fail!("TypeError", "'{}' object is not iterable", class_name(v)),
    })
}

fn whole_numbers(v: &V, what: &str) -> Res<Vec<i64>> {
    match v {
        V::List(_) | V::Tuple(_) | V::Ints(_) | V::Arr(_) if !matches!(v, V::Arr(a) if a.ndim() == 0) => list(v)?.iter().map(|x| int(x, what)).collect(),
        v => Ok(vec![int(v, what)?]),
    }
}

fn shape_of(v: &V) -> Res<Vec<usize>> {
    whole_numbers(v, "shape")?.into_iter().map(|n| {
        if n < 0 { fail!("ValueError", "negative dimensions are not allowed") }
        Ok(n as usize)
    }).collect::<Res<Vec<usize>>>().and_then(|s| count(&s).map(|_| s))
}

fn arrays(v: &V) -> Res<Vec<Arr>> { list(v)?.iter().map(|x| array(x, None)).collect() }
fn filled(shape: Vec<usize>, x: f64, dt: DT) -> Arr {
    let n = shape.iter().product();
    match dt {
        d if d.is_float() => Arr::floats(vec![x; n], d, shape),
        DT::Str(_) => Arr::new(Data::S(vec![if x == 0.0 { String::new() } else { "1".to_string() }; n]), DT::Str(1), shape),
        d => Arr::ints(vec![x as i64; n], d, shape),
    }
}
fn arr(a: Arr) -> Res { Ok(V::Arr(a)) }
fn do_two(name: &str, a: V, b: V) -> Res<Arr> { array(&ops::two(name, a, b)?, None) }
fn int_arr(xs: Vec<i64>) -> V { V::Arr(Arr::list_i(xs)) }

pub fn class_name(v: &V) -> &'static str {
    match v {
        V::None => "NoneType",
        V::Bool(_) => "bool",
        V::Int(_) => "int",
        V::Float(_) => "float",
        V::Str(_) => "str",
        V::Tuple(_) => "tuple",
        V::List(_) | V::Ints(_) | V::Floats(_) => "list",
        V::Num(x) => match x.dt {
            DT::Bool => "bool", DT::I8 => "int8", DT::I16 => "int16", DT::I32 => "int32", DT::I64 => "int64", DT::U8 => "uint8",
            DT::U16 => "uint16", DT::U32 => "uint32", DT::F32 => "float32", _ => "float64",
        },
        V::Text(_) => "str_",
        V::Arr(_) => "ndarray",
        V::DType(_) => "dtype",
        V::Slice(_) => "slice",
        V::Dots => "ellipsis",
        V::Name(n) => if TYPES.split(' ').any(|t| t == *n) { "type" } else if matches!(*n, "numpy" | "linalg" | "random") { "module" } else { "function" },
        V::Rng(r) => if r.lock().unwrap_or_else(|e| e.into_inner()).is_old() { "RandomState" } else { "Generator" },
        V::Named(n, _, _) => n,
    }
}

pub fn truth(v: &V) -> Res<bool> {
    Ok(match v {
        V::None => false,
        V::Bool(b) => *b,
        V::Int(n) => *n != 0,
        V::Float(x) => *x != 0.0,
        V::Str(s) | V::Text(s) => !s.is_empty(),
        V::Num(x) => x.f() != 0.0,
        V::Arr(a) => match a.scalar() {
            Some(x) => truth(&x)?,
            None if a.size() == 0 => fail!("ValueError", "The truth value of an empty array is ambiguous. Use `array.size > 0` to check that an array is not empty."),
            None => fail!("ValueError", "The truth value of an array with more than one element is ambiguous. Use a.any() or a.all()"),
        },
        V::List(xs) | V::Tuple(xs) => !xs.is_empty(),
        V::Ints(xs) => !xs.is_empty(),
        V::Floats(xs) => !xs.is_empty(),
        _ => true,
    })
}

/// The value as one of Rat, where the program says that it has the type `kind`.
pub fn as_kind(v: &V, kind: &str) -> Option<V> {
    let v = match v {
        V::Arr(a) if a.ndim() == 0 => a.at(a.offset),
        v => v.clone(),
    };
    match (kind, &v) {
        ("int", V::Num(x)) if x.dt.is_int() => Some(V::Int(x.i())),
        ("float", V::Num(x)) if x.dt != DT::Bool => Some(V::Float(x.f())),
        ("bool", V::Num(x)) if x.dt == DT::Bool => Some(V::Bool(x.i() != 0)),
        ("str", V::Text(s)) => Some(V::Str(s.clone())),
        ("tuple", V::Named(_, _, vs)) => Some(V::Tuple(vs.clone())),
        _ => None,
    }
}

fn isa(v: &V, class: &V) -> Res<bool> {
    Ok(match class {
        V::Tuple(cs) => { for c in cs { if isa(v, c)? { return Ok(true); } } false }
        V::Name("ndarray") => matches!(v, V::Arr(_)),
        V::Name(n) => {
            let dt = match v { V::Num(x) => x.dt, V::Text(_) => DT::Str(1), _ => return Ok(false) };
            match *n {
                "generic" => true,
                "number" => dt.is_int() || dt.is_float(),
                "integer" => dt.is_int(),
                "signedinteger" => dt.is_int() && dt.range().0 < 0,
                "unsignedinteger" => dt.is_int() && dt.range().0 == 0,
                "floating" | "inexact" => dt.is_float(),
                "character" => dt.is_str(),
                n => match DT::parse(n) { Some(DT::Str(_)) => dt.is_str(), Some(d) => d == dt, None => fail!("TypeError", "isinstance() arg 2 must be a type, a tuple of types, or a union") },
            }
        }
        _ => fail!("TypeError", "isinstance() arg 2 must be a type, a tuple of types, or a union"),
    })
}

pub fn attr(v: &V, name: &str) -> Res {
    let missing = || -> Res { Err(not_there(v, name)) };
    Ok(match v {
        V::Name(module) => {
            let full = if *module == "numpy" { name.to_string() } else { format!("{}.{}", module, name) };
            match full.as_str() {
                "pi" => V::Float(std::f64::consts::PI),
                "e" => V::Float(std::f64::consts::E),
                "inf" => V::Float(f64::INFINITY),
                "nan" => V::Float(f64::NAN),
                "euler_gamma" => V::Float(0.577_215_664_901_532_9),
                "newaxis" => V::None,
                "__version__" => V::Str("2.5.2".to_string()),
                _ => match all_names().get_key_value(full.as_str()) {
                    Some((n, _)) => V::Name(n),
                    None => return Err(no_name(&full)),
                },
            }
        }
        V::Arr(a) => match name {
            "shape" => V::Tuple(a.shape.iter().map(|n| V::Int(*n as i64)).collect()),
            "ndim" => V::Int(a.ndim() as i64),
            "size" => V::Int(a.size() as i64),
            "dtype" => V::DType(a.dt),
            "T" => V::Arr(shape::transpose(a)),
            "mT" => {
                if a.ndim() < 2 { fail!("ValueError", "matrix transpose with ndim < 2 is undefined"); }
                let mut order: Vec<usize> = (0..a.ndim()).collect();
                order.swap(a.ndim() - 1, a.ndim() - 2);
                V::Arr(shape::permute(a, &order))
            }
            "itemsize" => V::Int(a.dt.size() as i64),
            "nbytes" => V::Int((a.dt.size() * a.size()) as i64),
            "strides" => V::Tuple(a.strides.iter().map(|s| V::Int(*s as i64 * a.dt.size() as i64)).collect()),
            "flat" | "real" => V::Arr(if name == "flat" { shape::reshape(a, vec![a.size()])? } else { a.clone() }),
            _ => return missing(),
        },
        V::Num(_) | V::Text(_) => match name {
            "dtype" | "shape" | "ndim" | "size" | "itemsize" | "nbytes" => return attr(&V::Arr(array(v, None)?), name),
            "T" | "real" => v.clone(),
            _ => return missing(),
        },
        V::DType(d) => match name {
            "name" => V::Str(if d.is_str() { format!("str{}", 8 * d.size()) } else { d.name() }),
            "itemsize" => V::Int(d.size() as i64),
            "kind" => V::Str(match d { DT::Bool => "b", DT::Str(_) => "U", d if d.is_float() => "f", d if d.range().0 < 0 => "i", _ => "u" }.to_string()),
            "type" => V::Name(all_names().get_key_value(d.name().as_str()).map_or("str_", |(n, _)| n)),
            _ => return missing(),
        },
        V::Named(_, names, vs) => match names.iter().position(|n| *n == name) { Some(i) => vs[i].clone(), None => return missing() },
        _ => return missing(),
    })
}

pub fn set_attr(v: &V, name: &str) -> Error {
    match (v, name) {
        (V::Arr(_), "shape") => Error("NotImplementedError", "Rat's own numpy can't change the shape in place. Write `a = a.reshape(...)`".to_string()),
        (v, n) => Error("AttributeError", format!("attribute '{}' of '{}' objects is not writable", n, class_name(v))),
    }
}

/// `a sign b`, also with signs such as `+=`.
pub fn op(sign: &str, a: &V, b: &V) -> Res {
    let is_compare = matches!(sign, "<=" | ">=" | "==" | "!=");
    if let Some(sign) = sign.strip_suffix('=').filter(|_| !is_compare) {
        if let (V::Arr(x), Some(name)) = (a, ops::sign_name(sign)) {
            ops::in_place(name, x, b)?;
            return Ok(a.clone());
        }
        return op(sign, a, b);
    }
    if let (V::None, _) | (_, V::None) = (a, b) {
        let other = array(if matches!(a, V::None) { b } else { a }, None)?;
        if matches!(sign, "==" | "!=") {
            return Ok(filled(other.shape.clone(), (sign == "!=") as i64 as f64, DT::Bool).out());
        }
        fail!("TypeError", "unsupported operand type(s) for {}: '{}' and '{}'", sign, class_name(a), class_name(b));
    }
    if matches!(sign, "==" | "!=") && !matches!((a, b), (V::Arr(_), _) | (_, V::Arr(_)) | (V::Num(_) | V::Text(_), _) | (_, V::Num(_) | V::Text(_))) {
        // Types and modules.
        let same = match (a, b) {
            (V::DType(_), _) | (_, V::DType(_)) => dtype(a).ok().zip(dtype(b).ok()).is_some_and(|(x, y)| x == y),
            (V::Named(_, _, x), V::Named(_, _, y) | V::Tuple(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| op("==", x, y).and_then(|v| truth(&v)).unwrap_or(false)),
            (V::Name(x), V::Name(y)) => x == y || TYPES.split(' ').any(|t| t == *x) && DT::parse(x).is_some() && DT::parse(x) == DT::parse(y),
            _ => false,
        };
        return Ok(V::Bool(same == (sign == "==")));
    }
    if sign == "@" {
        return linalg::matmul(&array(a, None)?, &array(b, None)?);
    }
    match ops::sign_name(sign) {
        Some(name) => ops::two(name, a.clone(), b.clone()),
        None => fail!("TypeError", "unsupported operand type(s) for {}: '{}' and '{}'", sign, class_name(a), class_name(b)),
    }
}

/// Two single numbers, without making arrays of them. Gives nothing for what needs more care.
#[inline(always)]
pub fn quick(sign: &str, x: Num, y: Num) -> Option<Num> {
    let is_float = |x: Num| x.dt == DT::F64;
    let is_easy = |x: Num| matches!(x.dt, DT::F64 | DT::I64);
    if !is_easy(x) || !is_easy(y) {
        return None;
    }
    if is_float(x) || is_float(y) {
        let (x, y) = (x.f(), y.f());
        return Some(match sign {
            "+" | "+=" => Num::float(DT::F64, x + y),
            "-" | "-=" => Num::float(DT::F64, x - y),
            "*" | "*=" => Num::float(DT::F64, x * y),
            "/" | "/=" if y != 0.0 => Num::float(DT::F64, x / y),
            "<" => Num::bool(x < y),
            "<=" => Num::bool(x <= y),
            ">" => Num::bool(x > y),
            ">=" => Num::bool(x >= y),
            "==" => Num::bool(x == y),
            "!=" => Num::bool(x != y),
            _ => return None,
        });
    }
    let (x, y) = (x.i(), y.i());
    Some(match sign {
        "+" | "+=" => Num::int(DT::I64, x.checked_add(y)?),
        "-" | "-=" => Num::int(DT::I64, x.checked_sub(y)?),
        "*" | "*=" => Num::int(DT::I64, x.checked_mul(y)?),
        "<" => Num::bool(x < y),
        "<=" => Num::bool(x <= y),
        ">" => Num::bool(x > y),
        ">=" => Num::bool(x >= y),
        "==" => Num::bool(x == y),
        "!=" => Num::bool(x != y),
        _ => return None,
    })
}

/// What Rat does with a value that isn't its own: `len`, `items`, `neg` and so on.
pub fn unary(what: &str, v: &V, more: &[V]) -> Res {
    Ok(match (what, v) {
        ("len", V::Arr(a)) => match a.shape.first() { Some(n) => V::Int(*n as i64), None => fail!("TypeError", "len() of unsized object") },
        ("len", V::Named(_, _, vs)) => V::Int(vs.len() as i64),
        ("len", V::Text(s)) => V::Int(s.chars().count() as i64),
        ("items", V::Arr(a)) => V::List(a.items()?),
        ("items", V::Named(_, _, vs)) => V::List(vs.clone()),
        ("items", V::Text(s)) => V::List(s.chars().map(|c| V::Str(c.to_string())).collect()),
        ("neg", _) => return Ok(one("negative", v)?.out()),
        ("abs", _) => return Ok(one("abs", v)?.out()),
        ("pos", _) => return Ok(one("positive", v)?.out()),
        ("~", _) => return Ok(one("invert", v)?.out()),
        ("index", V::Arr(a)) => return a.get(&more[0]),
        ("index", V::Named(_, _, vs)) => return unary("index", &V::Arr(Arr::list_i((0..vs.len() as i64).collect())), more).and_then(|i| match i {
            V::Num(i) => Ok(vs[i.i() as usize].clone()),
            _ => fail!("TypeError", "tuple indices must be integers or slices"),
        }),
        ("index", V::Text(s)) => {
            let cs: Vec<V> = s.chars().map(|c| V::Str(c.to_string())).collect();
            return unary("index", &V::Named("str", &[], cs), more);
        }
        ("set", V::Arr(a)) => { a.set(&more[0], &more[1])?; V::None }
        ("contains", V::Arr(_)) => {
            let same = array(&op("==", v, &more[0])?, None)?;
            V::Bool(same.vi().contains(&1))
        }
        ("contains", V::Named(_, _, vs)) => V::Bool(vs.iter().any(|x| op("==", x, &more[0]).and_then(|v| truth(&v)).unwrap_or(false))),
        ("contains", V::Text(s)) => V::Bool(s.contains(&text(&more[0]))),
        ("isa", _) => V::Bool(isa(v, &more[0])?),
        ("int", _) => {
            let x = number(v, "int")?;
            match x {
                V::Text(s) => match s.trim().parse() { Ok(n) => V::Int(n), Err(_) => fail!("ValueError", "invalid literal for int() with base 10: '{}'", s) },
                V::Num(x) if x.dt.is_float() => {
                    let f = x.f();
                    if f.is_nan() { fail!("ValueError", "cannot convert float NaN to integer") }
                    if f.is_infinite() { fail!("OverflowError", "cannot convert float infinity to integer") }
                    if f.abs() >= 9.3e18 { fail!("OverflowError", "this int needs more than 64 bits") }
                    V::Int(f as i64)
                }
                V::Num(x) => V::Int(x.i()),
                _ => V::Int(0),
            }
        }
        ("float", _) => match number(v, "float")? {
            V::Text(s) => match s.trim().parse() { Ok(x) => V::Float(x), Err(_) => fail!("ValueError", "could not convert string to float: '{}'", s) },
            V::Num(x) => V::Float(x.f()),
            _ => V::None,
        },
        ("copy", V::Arr(a)) => V::Arr(a.copy()),
        ("copy", v) => v.clone(),
        ("enter", V::Name("errstate")) => { MUTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed); V::None }
        ("exit", V::Name("errstate")) => { MUTED.fetch_sub(1, std::sync::atomic::Ordering::Relaxed); V::Bool(false) }
        ("set" | "del", v) => fail!("TypeError", "'{}' object does not support item assignment or deletion", class_name(v)),
        ("index", v) => fail!("TypeError", "'{}' object is not subscriptable", class_name(v)),
        ("items", v) => fail!("TypeError", "'{}' object is not iterable", class_name(v)),
        ("len", v) => fail!("TypeError", "object of type '{}' has no len()", class_name(v)),
        ("contains", v) => fail!("TypeError", "argument of type '{}' is not iterable", class_name(v)),
        (what, v) => fail!("TypeError", "`{}` can't be used with a '{}'", what, class_name(v)),
    })
}

pub static MUTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn number(v: &V, what: &str) -> Res {
    match v {
        V::Arr(a) if a.ndim() == 0 => Ok(a.at(a.offset)),
        V::Arr(_) => fail!("TypeError", "only 0-dimensional arrays can be converted to Python scalars"),
        V::Num(_) | V::Text(_) => Ok(v.clone()),
        v => fail!("TypeError", "{}() argument must be a string or a real number, not '{}'", what, class_name(v)),
    }
}

fn one(name: &str, v: &V) -> Res<Arr> {
    match math::single(name, v) {
        Some(r) => r,
        None => Err(no_name(name)),
    }
}

fn plain(v: &V) -> V {
    match v {
        V::Arr(a) if a.ndim() == 0 => plain(&a.at(a.offset)),
        V::Arr(a) if a.ndim() == 1 => match a.dt {
            DT::Bool => V::List(a.vi().into_iter().map(|x| V::Bool(x != 0)).collect()),
            DT::Str(_) => V::List(a.vs().into_iter().map(V::Str).collect()),
            d if d.is_float() => V::Floats(a.vf()),
            _ => V::Ints(a.vi()),
        },
        V::Arr(a) => V::List((0..a.shape[0]).map(|i| plain(&V::Arr(a.row(i)))).collect()),
        V::Num(x) => x.item(),
        V::Text(s) => V::Str(s.clone()),
        v => v.clone(),
    }
}

pub fn method(v: &V, name: &str, args: &[V], named: &[(String, V)]) -> Res {
    let with_self = || [std::slice::from_ref(v), args].concat();
    let a = match v {
        V::Name(_) => return call(&attr(v, name)?, args, named),
        V::Rng(rng) => {
            let full = format!("rng.{}", name);
            let Some((full, Kind::Function(names))) = all_names().get_key_value(full.as_str()) else {
                fail!("AttributeError", "the generator of Rat's own numpy has no `{}`. To use the NumPy of Python instead: `rat add --python numpy`", name)
            };
            let mut rng = rng.lock().unwrap_or_else(|e| e.into_inner());
            let old = rng.is_old();
            if old && name == "integers" || !old && matches!(name, "rand" | "randn" | "randint" | "random_sample") {
                fail!("AttributeError", "'{}' object has no attribute '{}'", if old { "RandomState" } else { "numpy.random._generator.Generator" }, name)
            }
            let p = Args::new(full, names, args, named)?;
            return draw(&mut rng, name, &p, old);
        }
        V::Num(_) | V::Text(_) => {
            if name == "is_integer" { return Ok(V::Bool(float(v, "x")?.fract() == 0.0)); }
            if name == "item" || name == "tolist" { return Ok(plain(v)); }
            if let (V::Text(_), _) = (v, name) { fail!("AttributeError", "Rat's own numpy has no `{}` for a text out of an array. Write `str(x).{}(...)`", name, name) }
            array(v, None)?
        }
        V::Arr(a) => a.clone(),
        v => fail!("AttributeError", "'{}' object has no attribute '{}'", class_name(v), name),
    };
    let first = |names: &[&'static str]| Args::new("method", names, args, named).map(|mut p| { p.name = "method"; p });
    match name {
        "tolist" => Ok(plain(v)),
        "item" => match args {
            [] => match a.scalar() { Some(x) => Ok(plain(&x)), None => fail!("ValueError", "can only convert an array of size 1 to a Python scalar") },
            [V::Int(i)] => Ok(plain(&shape::reshape(&a, vec![a.size()])?.get(&V::Int(*i))?)),
            _ => Ok(plain(&a.get(&V::Tuple(args.to_vec()))?)),
        },
        "astype" => {
            let p = first(&["dtype", "order", "casting", "subok", "copy"])?;
            let dt = dtype(p.need("dtype")?)?;
            Ok(if a.dt.is_str() && !dt.is_str() { parse_texts(&a, dt)? } else { a.cast(dt) }.out_like(v))
        }
        "copy" | "__copy__" => Ok(a.copy().out_like(v)),
        "flatten" => {
            let p = first(&["order"])?;
            arr(shape::reshape(&in_order(a, p.word("order", "C")?)?, vec![count_of(v)])?.copy())
        }
        "fill" => {
            let p = first(&["value"])?;
            a.set(&V::Dots, p.need("value")?)?;
            Ok(V::None)
        }
        "sort" => {
            let p = first(&["axis", "kind", "order", "stable"])?;
            let sorted = call(&V::Name("sort"), &[v.clone(), V::Int(p.int("axis", -1)?)], &[])?;
            a.assign(&array(&sorted, None)?)?;
            Ok(V::None)
        }
        "partition" => {
            a.assign(&array(&call(&V::Name("sort"), std::slice::from_ref(v), &[])?, None)?)?;
            Ok(V::None)
        }
        "reshape" | "transpose" if args.len() != 1 => {
            let shape = if args.is_empty() { V::None } else { V::Tuple(args.to_vec()) };
            call(&V::Name(if name == "reshape" { "reshape" } else { "transpose" }), &[v.clone(), shape], named)
        }
        "view" => Ok(V::Arr(a.view(a.shape.clone(), a.strides.clone(), a.offset))),
        "clip" => {
            let p = first(&["min", "max", "out"])?;
            clip(&a, p.get("min"), p.get("max"))
        }
        "dot" | "round" | "sum" | "prod" | "mean" | "std" | "var" | "min" | "max" | "any" | "all" | "argmin" | "argmax" | "cumsum" | "cumprod"
        | "reshape" | "transpose" | "ravel" | "squeeze" | "swapaxes" | "repeat" | "take" | "argsort" | "searchsorted" | "nonzero" | "diagonal"
        | "trace" | "conj" | "conjugate" | "put" | "choose" | "argpartition" => {
            let (name, _) = all_names().get_key_value(name).ok_or_else(|| no_name(name))?;
            if *name == "std" || *name == "var" || *name == "sum" || *name == "mean" {
                return call(&V::Name(name), &with_self(), named);
            }
            call(&V::Name(name), &with_self(), named)
        }
        "compress" => fail!("AttributeError", "write `np.compress(condition, a)`"),
        _ => Err(not_there(v, name)),
    }
}

/// `a` with its dimensions the other way round for `order="F"`.
fn in_order(a: Arr, order: String) -> Res<Arr> {
    match order.as_str() {
        "F" => Ok(shape::transpose(&a)),
        "C" | "K" | "A" => Ok(a),
        o => fail!("ValueError", "order must be one of 'C', 'F', 'A', or 'K' (got '{}')", o),
    }
}
fn count_of(v: &V) -> usize { if let V::Arr(a) = v { a.size() } else { 1 } }

/// An attribute that NumPy may have, but this module doesn't.
fn not_there(v: &V, name: &str) -> Error {
    let what = match class_name(v) { "ndarray" => "arrays".to_string(), n => format!("`{}`", n) };
    Error("AttributeError", format!("Rat's own numpy has no `{}` for {}. To use the NumPy of Python instead: `rat add --python numpy`", name, what))
}

impl Arr {
    /// One number again if `v` was one.
    fn out_like(self, v: &V) -> V { if matches!(v, V::Arr(_)) { V::Arr(self) } else { self.out() } }
}

fn clip(a: &Arr, low: &V, high: &V) -> Res {
    let mut out = V::Arr(a.clone());
    if matches!((low, high), (V::None, V::None)) {
        fail!("ValueError", "One of max or min must be given");
    }
    if !matches!(low, V::None) { out = ops::two("maximum", out, low.clone())?; }
    if !matches!(high, V::None) { out = ops::two("minimum", out, high.clone())?; }
    Ok(out)
}

pub fn call(f: &V, args: &[V], named: &[(String, V)]) -> Res {
    let V::Name(name) = f else { fail!("TypeError", "'{}' object is not callable", class_name(f)) };
    let name: &'static str = name;
    match all_names().get(name) {
        Some(Kind::Function(names)) => {
            let p = Args::new(name, names, args, named)?;
            if ONE.split(' ').any(|n| n == name) {
                let out = one(name, p.need("x")?)?;
                return Ok(match p.dtype()? { Some(dt) => out.to(dt), None => out }.out());
            }
            if let Some(name) = name.strip_prefix("random.") {
                return old_random(name, &p);
            }
            if let Some(name) = name.strip_prefix("linalg.") {
                return algebra(name, &p);
            }
            function(name, &p)
        }
        Some(Kind::Two) => {
            let p = Args::new(name, &["x1", "x2", "out", "where", "dtype"], args, named)?;
            let out = ops::two(name, p.need("x1")?.clone(), p.need("x2")?.clone())?;
            Ok(match p.dtype()? { Some(dt) => array(&out, None)?.to(dt).out(), None => out })
        }
        Some(Kind::Reduce) => {
            let (of, how) = name.split_once('.').unwrap_or((name, ""));
            reduce_two(of, how, args, named)
        }
        Some(Kind::Other) if DT::parse(name).is_some() => {
            let dt = DT::parse(name).unwrap_or(DT::F64);
            let Some(v) = args.first() else { return Ok(filled(vec![], 0.0, dt).out()) };
            Ok(match v {
                V::Float(x) if dt.is_int() => {
                    if x.is_nan() { fail!("ValueError", "cannot convert float NaN to integer") }
                    if x.is_infinite() { fail!("OverflowError", "cannot convert float infinity to integer") }
                    Arr::ints(vec![int_in(*x as i64, dt)?], dt, vec![])
                }
                v => array(v, Some(dt))?,
            }.out())
        }
        _ => fail!("TypeError", "'{}' object is not callable", if known(name) { class_name(f) } else { name }),
    }
}

/// `np.add.reduce(...)` and so on.
fn reduce_two(of: &str, how: &str, args: &[V], named: &[(String, V)]) -> Res {
    match how {
        "outer" => {
            let p = Args::new("outer", &["a", "b"], args, named)?;
            let (a, b) = (p.arr("a")?, p.arr("b")?);
            let shape = [&a.shape[..], &vec![1; b.ndim()]].concat();
            ops::two(of, V::Arr(shape::reshape(&a, shape)?), V::Arr(b))
        }
        "at" => {
            let p = Args::new("at", &["a", "indices", "b"], args, named)?;
            let a = p.own("a")?;
            let (places, shape) = match index::find(&a, p.need("indices")?)? { index::Found::Places(ps, s) => (ps, s), index::Found::View(v) => (v.places(), v.shape.clone()) };
            let b = p.arr("b")?.broadcast(&shape)?;
            for (at, b) in places.iter().zip(b.places()) {
                let new = ops::two(of, a.at(*at), b_at(&p.arr("b")?, b))?;
                a.view(vec![], vec![], *at).assign(&array(&new, None)?)?;
            }
            Ok(V::None)
        }
        _ => {
            let p = Args::new("reduce", &["array", "axis", "dtype", "out", "keepdims"], args, named)?;
            let a = p.arr("array")?;
            let axis = if p.has("axis") { p.get("axis").clone() } else { V::Int(0) };
            let plain = match of { "add" => "sum", "multiply" => "prod", "maximum" => "max", "minimum" => "min", "logical_and" => "all", "logical_or" => "any", _ => "" };
            if how == "reduce" && !plain.is_empty() {
                let gone = reduce::axes(&axis, a.ndim())?;
                return finish(reduce::reduce(plain, &a, &gone, p.dtype()?, 0.0)?, &gone, p.flag("keepdims", false)?);
            }
            let at = a.axis(int(&axis, "axis")?)?;
            if a.shape[at] == 0 { fail!("ValueError", "zero-size array to reduction operation {} which has no identity", of) }
            let row = |i: usize| V::Arr(shape::part(&a, at, i, i + 1));
            let mut all = vec![row(0)];
            for i in 1..a.shape[at] {
                let new = ops::two(of, all[all.len() - 1].clone(), row(i))?;
                if how == "reduce" { all[0] = new; } else { all.push(new); }
            }
            let out = shape::concatenate(&all.iter().map(|v| array(v, None)).collect::<Res<Vec<_>>>()?, at as i64)?;
            if how == "accumulate" { return arr(out); }
            let mut s = out.shape.clone();
            s.remove(at);
            Ok(shape::reshape(&out, s)?.out())
        }
    }
}

fn b_at(b: &Arr, place: isize) -> V { b.at(place) }

/// Puts dimensions of 1 back if `keepdims` asks for it.
fn finish(out: Arr, gone: &[usize], keep: bool) -> Res {
    if !keep { return Ok(out.out()); }
    let shape = reduce::keep(&out.shape, gone);
    arr(shape::reshape(&out, shape)?)
}

fn linspace(start: f64, stop: f64, n: usize, endpoint: bool) -> (Vec<f64>, f64) {
    let parts = if endpoint { n.saturating_sub(1) } else { n };
    let step = (stop - start) / parts as f64;
    let mut xs: Vec<f64> = (0..n).map(|i| if parts == 0 { start } else if step == 0.0 { i as f64 / parts as f64 * (stop - start) + start } else { i as f64 * step + start }).collect();
    if endpoint && n > 1 { xs[n - 1] = stop; }
    (xs, if parts == 0 { f64::NAN } else { step })
}

fn sort_rows(a: &Arr, axis: &V) -> Res<(Arr, usize)> {
    if a.ndim() == 0 { fail!("ValueError", "axis -1 is out of bounds for array of dimension 0") }
    let (a, axis) = if matches!(axis, V::None) { (shape::reshape(a, vec![a.size()])?, 0) } else { (a.clone(), a.axis(int(axis, "axis")?)?) };
    Ok((a, axis))
}

/// The places of the items in order. Equal ones keep their order.
fn arg_order(a: &Arr) -> Vec<i64> {
    let mut at: Vec<i64> = (0..a.size() as i64).collect();
    match a.dt {
        DT::Str(_) => { let xs = a.vs(); at.sort_by(|i, j| xs[*i as usize].cmp(&xs[*j as usize])) }
        d if d.is_float() => { let xs = a.vf(); at.sort_by(|i, j| reduce::order(&xs[*i as usize], &xs[*j as usize])) }
        _ => { let xs = a.vi(); at.sort_by_key(|i| xs[*i as usize]) }
    }
    at
}

fn along(a: &Arr, axis: usize, f: impl Fn(Arr) -> Res<Arr>) -> Res<Arr> {
    // Each row along the axis goes to the end, is worked on, and goes back.
    let mut order: Vec<usize> = (0..a.ndim()).filter(|d| *d != axis).collect();
    order.push(axis);
    let moved = shape::permute(a, &order);
    let n = a.shape[axis];
    let rows = moved.size() / n.max(1);
    let flat = shape::reshape(&moved, vec![rows, n])?;
    let parts = (0..rows).map(|i| f(flat.row(i))).collect::<Res<Vec<_>>>()?;
    let Some(first) = parts.first() else { return Ok(a.copy()) };
    let mut shape = moved.shape.clone();
    *shape.last_mut().unwrap_or(&mut 0) = first.size();
    let joined = shape::join(&parts, first.dt, shape);
    let mut back: Vec<usize> = (0..a.ndim() - 1).collect();
    back.insert(axis, a.ndim() - 1);
    Ok(shape::permute(&joined, &back))
}

fn sorted(a: &Arr) -> Arr {
    match a.dt {
        DT::Str(_) => { let mut xs = a.vs(); xs.sort(); Arr::new(Data::S(xs), a.dt, vec![a.size()]) }
        d if d.is_float() => { let mut xs = a.vf(); xs.sort_unstable_by(reduce::order); Arr::floats(xs, d, vec![a.size()]) }
        d => { let mut xs = a.vi(); xs.sort_unstable(); Arr::ints(xs, d, vec![a.size()]) }
    }
}

/// Where items of the sorted `a` differ from the one before, which starts a group.
fn group_starts(a: &Arr) -> Vec<usize> {
    let n = a.size();
    let differs: Box<dyn Fn(usize) -> bool> = match a.dt {
        DT::Str(_) => { let xs = a.vs(); Box::new(move |i| xs[i] != xs[i - 1]) }
        d if d.is_float() => { let xs = a.vf(); Box::new(move |i| xs[i] != xs[i - 1] && !(xs[i].is_nan() && xs[i - 1].is_nan())) }
        _ => { let xs = a.vi(); Box::new(move |i| xs[i] != xs[i - 1]) }
    };
    (0..n).filter(|i| *i == 0 || differs(*i)).collect()
}

fn unique(a: &Arr) -> Res<Arr> {
    let s = sorted(&shape::reshape(a, vec![a.size()])?);
    let at: Vec<i64> = group_starts(&s).into_iter().map(|i| i as i64).collect();
    shape::take(&s, &at, 0)
}

fn search(a: &Arr, v: &Arr, right: bool) -> Res<Arr> {
    let dt = a.dt.join(v.dt)?;
    let find = |test: &dyn Fn(usize) -> bool| {
        let (mut low, mut high) = (0, a.size());
        while low < high {
            let mid = (low + high) / 2;
            if test(mid) { low = mid + 1 } else { high = mid }
        }
        low as i64
    };
    use std::cmp::Ordering::*;
    let before = |o: std::cmp::Ordering| o == Less || right && o == Equal;
    let out = if dt.is_str() {
        let xs = a.vs();
        v.vs().iter().map(|y| find(&|i| before(xs[i].cmp(y)))).collect()
    } else if dt.is_float() {
        let xs = a.vf();
        v.vf().iter().map(|y| find(&|i| before(reduce::order(&xs[i], y)))).collect()
    } else {
        let xs = a.vi();
        v.vi().iter().map(|y| find(&|i| before(xs[i].cmp(y)))).collect()
    };
    Ok(Arr::ints(out, DT::I64, v.shape.clone()))
}

fn close(p: &Args) -> Res<Arr> {
    let (a, b) = (p.arr("a")?, p.arr("b")?);
    let (rtol, atol, nan) = (p.float("rtol", 1e-5)?, p.float("atol", 1e-8)?, p.flag("equal_nan", false)?);
    let shape = common_shape(&[&a.shape, &b.shape])?;
    let (x, y) = (a.broadcast(&shape)?.vf(), b.broadcast(&shape)?.vf());
    let same = |(x, y): (&f64, &f64)| (x == y || nan && x.is_nan() && y.is_nan() || x.is_finite() && y.is_finite() && (x - y).abs() <= atol + rtol * y.abs()) as i64;
    Ok(Arr::ints(x.iter().zip(&y).map(same).collect(), DT::Bool, shape))
}

fn split(a: &Arr, v: &V, axis: i64, even: bool) -> Res {
    let axis = a.axis(axis)?;
    let n = a.shape[axis];
    let ends: Vec<usize> = if let Ok(k) = int(v, "sections") {
        if k <= 0 { fail!("ValueError", "number sections must be larger than 0.") }
        let k = k as usize;
        if even && n % k != 0 { fail!("ValueError", "array split does not result in an equal division") }
        (1..=k).map(|i| i * (n / k) + i.min(n % k)).collect()
    } else {
        whole_numbers(v, "indices")?.into_iter().map(|i| (if i < 0 { i + n as i64 } else { i }).clamp(0, n as i64) as usize).chain([n]).collect()
    };
    let mut from = 0;
    Ok(V::List(ends.into_iter().map(|to| { let p = shape::part(a, axis, from, to); from = to; V::Arr(p) }).collect()))
}

fn quantiles(p: &Args, scale: f64, skip_nan: bool) -> Res {
    let a = p.arr("a")?;
    let q = p.arr("q")?;
    let qs: Vec<f64> = q.vf().iter().map(|q| q / scale).collect();
    if qs.iter().any(|q| !(0.0..=1.0).contains(q)) {
        if scale == 1.0 { fail!("ValueError", "Quantiles must be in the range [0, 1]") }
        fail!("ValueError", "Percentiles must be in the range [0, 100]")
    }
    let how = p.word("method", "linear")?;
    let gone = reduce::axes(p.get("axis"), a.ndim())?;
    let (b, shape, n) = reduce::split(&a, &gone);
    let mut xs = b.vf();
    let mut out = vec![Vec::new(); qs.len()];
    for row in xs.chunks_mut(n.max(1)) {
        row.sort_unstable_by(reduce::order);
        let end = if skip_nan { row.iter().position(|x| x.is_nan()).unwrap_or(row.len()) } else { row.len() };
        for (o, q) in out.iter_mut().zip(&qs) { o.push(reduce::quantile(&row[..end], *q, &how)?); }
    }
    let shape = if p.flag("keepdims", false)? { reduce::keep(&shape, &gone) } else { shape };
    let is_item = matches!(how.as_str(), "lower" | "higher" | "nearest" | "inverted_cdf" | "closest_observation");
    let dt = if a.dt == DT::F32 || is_item { a.dt } else { DT::F64 };
    let all = [&q.shape[..], &shape].concat();
    Ok(Arr::floats(out.concat(), DT::F64, all).to(dt).out())
}

/// The mask of a triangle: `keep` gets how far right of the diagonal an item is.
fn triangle(a: &Arr, keep: impl Fn(i64) -> bool) -> Res<Arr> {
    if a.ndim() < 2 { fail!("ValueError", "the array needs at least two dimensions") }
    let (m, n) = (a.shape[a.ndim() - 2], a.shape[a.ndim() - 1]);
    let mask = Arr::ints((0..m as i64).flat_map(|i| (0..n as i64).map(move |j| (i, j))).map(|(i, j)| keep(j - i) as i64).collect(), a.dt, vec![m, n]);
    if a.dt.is_float() { do_two("multiply", V::Arr(a.clone()), V::Arr(mask.with_type(DT::Bool))) } else { do_two("multiply", V::Arr(a.clone()), V::Arr(mask)) }
}

fn diagonal(a: &Arr, k: i64) -> Res<Arr> {
    if a.ndim() < 2 { fail!("ValueError", "diag requires an array of at least two dimensions") }
    let (m, n) = (a.shape[0] as i64, a.shape[1] as i64);
    let size = if k >= 0 { m.min(n - k) } else { (m + k).min(n) }.max(0);
    let offset = a.offset + if k >= 0 { k as isize * a.strides[1] } else { -k as isize * a.strides[0] };
    let mut shape = a.shape[2..].to_vec();
    let mut strides = a.strides[2..].to_vec();
    shape.push(size as usize);
    strides.push(a.strides[0] + a.strides[1]);
    Ok(a.view(shape, strides, if size == 0 { 0 } else { offset }))
}

fn where_(c: &Arr, x: &V, y: &V) -> Res<Arr> {
    let c = math::truths(c);
    let (x, y, dt) = ops::pair(x, y)?;
    let shape = common_shape(&[&c.shape, &x.shape, &y.shape])?;
    let (c, x, y) = (c.broadcast(&shape)?.vi(), x.to(dt).broadcast(&shape)?, y.to(dt).broadcast(&shape)?);
    if dt.is_str() {
        let (x, y) = (x.vs(), y.vs());
        return Ok(Arr::texts(c.iter().enumerate().map(|(i, c)| if *c != 0 { x[i].clone() } else { y[i].clone() }).collect(), shape));
    }
    if dt.is_float() {
        let (x, y) = (x.vf(), y.vf());
        return Ok(Arr::floats(c.iter().zip(x.iter().zip(&y)).map(|(c, (x, y))| if *c != 0 { *x } else { *y }).collect(), dt, shape));
    }
    let (x, y) = (x.vi(), y.vi());
    Ok(Arr::ints(c.iter().zip(x.iter().zip(&y)).map(|(c, (x, y))| if *c != 0 { *x } else { *y }).collect(), dt, shape))
}

fn convolve(a: &Arr, v: &Arr, mode: &str) -> Res<Arr> {
    if a.size() == 0 || v.size() == 0 { fail!("ValueError", "a cannot be empty") }
    let dt = a.dt.join(v.dt)?;
    let (n, m) = (a.size().max(v.size()), a.size().min(v.size()));
    let (long, short) = if a.size() >= v.size() { (a, v) } else { (v, a) };
    let (from, len) = match mode { "full" => (0, n + m - 1), "same" => ((m - 1) / 2, n), "valid" => (m - 1, n - m + 1), _ => fail!("ValueError", "mode must be 'full', 'same' or 'valid'") };
    let range = |k: usize| k.saturating_sub(n - 1)..=k.min(m - 1);
    if dt.is_float() {
        let (x, y) = (long.vf(), short.vf());
        return Ok(Arr::floats((from..from + len).map(|k| range(k).map(|j| y[j] * x[k - j]).sum()).collect(), dt, vec![len]));
    }
    let (x, y) = (long.vi(), short.vi());
    Ok(Arr::ints((from..from + len).map(|k| range(k).fold(0i64, |s, j| s.wrapping_add(y[j].wrapping_mul(x[k - j])))).collect(), dt, vec![len]))
}

fn cov(m: &Arr, y: &V, rowvar: bool, ddof: f64) -> Res<Arr> {
    let two = |a: Arr| if a.ndim() < 2 { shape::expand(&a, 0) } else if rowvar { a } else { shape::transpose(&a) };
    let mut x = two(m.to(DT::F64));
    if !matches!(y, V::None) { x = shape::concatenate(&[x, two(array(y, Some(DT::F64))?)], 0)?; }
    let mean = shape::expand(&reduce::reduce("mean", &x, &[1], None, 0.0)?, 1);
    let x = do_two("subtract", V::Arr(x), V::Arr(mean))?;
    let c = array(&linalg::matmul(&x, &shape::transpose(&x))?, None)?;
    do_two("multiply", V::Arr(c), V::Float(1.0 / (x.shape[1] as f64 - ddof)))
}

fn einsum(p: &Args) -> Res {
    let text = p.word("subscripts", "")?.replace(' ', "");
    let ops = p.rest.iter().map(|v| array(v, None)).collect::<Res<Vec<_>>>()?;
    if text.contains('.') { fail!("NotImplementedError", "Rat's own numpy has no `...` in `einsum`") }
    let (left, right) = match text.split_once("->") {
        Some((l, r)) => (l.to_string(), r.to_string()),
        None => {
            let mut once: Vec<char> = text.chars().filter(|c| c.is_alphabetic() && text.matches(*c).count() == 1).collect();
            once.sort();
            (text.clone(), once.into_iter().collect())
        }
    };
    let terms: Vec<Vec<char>> = left.split(',').map(|t| t.chars().collect()).collect();
    if terms.len() != ops.len() { fail!("ValueError", "more operands provided to einstein sum function than specified in the subscripts string") }
    let mut sizes: Vec<(char, usize)> = Vec::new();
    for c in right.chars() { sizes.push((c, 0)); }
    for (t, a) in terms.iter().zip(&ops) {
        if t.len() != a.ndim() { fail!("ValueError", "einstein sum subscripts string contains too many subscripts for operand") }
        for (c, n) in t.iter().zip(&a.shape) {
            match sizes.iter_mut().find(|s| s.0 == *c) {
                Some(s) if s.1 == 0 || s.1 == 1 => s.1 = *n,
                Some(s) if s.1 != *n && *n != 1 => fail!("ValueError", "operands could not be broadcast together with remapped shapes"),
                Some(_) => {}
                None => sizes.push((*c, *n)),
            }
        }
    }
    let shape: Vec<usize> = sizes.iter().map(|s| s.1).collect();
    count(&shape)?;
    let dt = shape::common_type(&ops)?;
    // Each array as one with all letters, where letters that it lacks have a step of 0.
    let mut all: Option<Arr> = None;
    for (t, a) in terms.iter().zip(&ops) {
        let strides = sizes.iter().map(|s| t.iter().zip(a.strides.iter().zip(&a.shape)).filter(|(c, (_, n))| **c == s.0 && **n != 1).map(|(_, (x, _))| *x).sum()).collect();
        let v = a.view(shape.clone(), strides, a.offset);
        all = Some(match all { None => v, Some(b) => do_two("multiply", V::Arr(b), V::Arr(v))? });
    }
    let Some(all) = all else { fail!("ValueError", "must specify the einstein sum subscripts string and at least one operand") };
    let gone: Vec<usize> = (right.chars().count()..sizes.len()).collect();
    Ok(if gone.is_empty() { all.copy() } else { reduce::reduce("sum", &all, &gone, Some(dt), 0.0)? }.out())
}

fn polyval(p: &[f64], x: &V) -> Res {
    let mut y = V::Float(0.0);
    for c in p { y = op("+", &op("*", &y, x)?, &V::Float(*c))?; }
    Ok(y)
}

fn old_shared() -> &'static Mutex<Rng> {
    static SHARED: OnceLock<Mutex<Rng>> = OnceLock::new();
    SHARED.get_or_init(|| Mutex::new(Rng::old(None)))
}

fn old_random(name: &str, p: &Args) -> Res {
    match name {
        "default_rng" => {
            if let V::Rng(r) = p.get("seed") { return Ok(V::Rng(r.clone())); }
            let seeds = match p.get("seed") {
                V::None => None,
                v @ (V::List(_) | V::Ints(_) | V::Tuple(_) | V::Arr(_)) => Some(whole_numbers(v, "seed")?),
                v => Some(vec![int(v, "seed")?]),
            };
            if seeds.iter().flatten().any(|n| *n < 0) { fail!("ValueError", "expected non-negative integer") }
            let seeds = seeds.map(|s| s.into_iter().map(|n| n as u64).collect::<Vec<_>>());
            Ok(V::Rng(std::sync::Arc::new(Mutex::new(Rng::new(seeds.as_deref())))))
        }
        "Generator" => Err(no_name(&format!("random.{}", name))),
        "seed" | "RandomState" => {
            let seed = match p.get("seed") {
                V::None => None,
                v => match u32::try_from(int(v, "seed")?) { Ok(n) => Some(n), Err(_) => fail!("ValueError", "Seed must be between 0 and 2**32 - 1") },
            };
            if name == "RandomState" { return Ok(V::Rng(std::sync::Arc::new(Mutex::new(Rng::old(seed))))); }
            *old_shared().lock().unwrap_or_else(|e| e.into_inner()) = Rng::old(seed);
            Ok(V::None)
        }
        _ => draw(&mut old_shared().lock().unwrap_or_else(|e| e.into_inner()), name, p, true),
    }
}

fn or_one(v: &V) -> V { if matches!(v, V::None) { V::Float(1.0) } else { v.clone() } }

/// Drawn numbers as whole ones.
fn whole(v: V) -> Res {
    Ok(match v {
        V::Float(x) => V::Int(x as i64),
        v => V::Arr(array(&v, None)?.cast(DT::I64)),
    })
}

/// The sums up to each item, with 1 at the end.
fn sums(w: &[f64]) -> Vec<f64> {
    let mut sum = 0.0;
    let mut c: Vec<f64> = w.iter().map(|x| { sum += x; sum }).collect();
    let last = c.last().copied().unwrap_or(1.0);
    c.iter_mut().for_each(|x| *x /= last);
    c
}

/// What `choice` gives for the places `at`.
fn chosen(a: &Arr, at: &[i64], size: Option<Vec<usize>>, _old: bool, p: &Args) -> Res {
    match size {
        None => a.get(&V::Int(at[0])).map(|v| if matches!(p.get("a"), V::Int(_)) { plain(&v) } else { v }),
        Some(s) => {
            let out = shape::take(a, at, 0)?;
            let s = [&s[..], &a.shape[1..]].concat();
            arr(shape::reshape(&out, s)?)
        }
    }
}

/// Random numbers. `old` is for the functions of the module, which differ a little.
fn draw(rng: &mut Rng, name: &str, p: &Args, old: bool) -> Res {
    if let Some(dt) = p.dtype()? {
        if dt == DT::F32 || name != "integers" && name != "randint" && dt != DT::F64 { fail!("NotImplementedError", "Rat's own numpy has no random numbers of {} here. Use `.astype(...)`", dt.name()) }
    }
    let size = match (name, p.get("size")) {
        ("rand" | "randn", _) if p.rest.is_empty() => None,
        ("rand" | "randn", _) => Some(shape_of(&V::Tuple(p.rest.clone()))?),
        (_, V::None) => None,
        (_, v) => Some(shape_of(v)?),
    };
    // One number, or an array of them, where `a` and `b` can be arrays, too.
    let many = |rng: &mut Rng, a: &V, b: &V, or: (f64, f64), f: &dyn Fn(&mut Rng, f64, f64) -> f64| -> Res {
        let get = |v: &V, or: f64| if matches!(v, V::None) { array(&V::Float(or), None) } else { array(v, Some(DT::F64)) };
        let (a, b) = (get(a, or.0)?, get(b, or.1)?);
        if size.is_none() && a.ndim() == 0 && b.ndim() == 0 {
            return Ok(V::Float(f(rng, a.vf()[0], b.vf()[0])));
        }
        let shape = match &size { Some(s) => s.clone(), None => common_shape(&[&a.shape, &b.shape])? };
        let n = count(&shape)?;
        if a.size() == 1 && b.size() == 1 {
            let (a, b) = (a.vf()[0], b.vf()[0]);
            return arr(Arr::floats((0..n).map(|_| f(rng, a, b)).collect(), DT::F64, shape));
        }
        let (a, b) = (a.broadcast(&shape)?.vf(), b.broadcast(&shape)?.vf());
        arr(Arr::floats(a.iter().zip(&b).map(|(a, b)| f(rng, *a, *b)).collect(), DT::F64, shape))
    };
    let none = V::None;
    match name {
        "random" | "rand" | "random_sample" | "ranf" | "sample" => many(rng, &none, &none, (0.0, 0.0), &|r, _, _| r.float()),
        "randn" | "standard_normal" => many(rng, &none, &none, (0.0, 0.0), &|r, _, _| r.normal()),
        "uniform" => many(rng, p.get("low"), p.get("high"), (0.0, 1.0), &|r, a, b| a + (b - a) * r.float()),
        "normal" | "lognormal" => {
            let (a, b) = if name == "normal" { ("loc", "scale") } else { ("mean", "sigma") };
            if array(p.get(b), Some(DT::F64)).is_ok_and(|s| s.vf().iter().any(|x| *x < 0.0)) { fail!("ValueError", "{} < 0", b) }
            let out = many(rng, p.get(a), p.get(b), (0.0, 1.0), &|r, a, b| a + b * r.normal())?;
            if name == "normal" { return Ok(out); }
            Ok(match out { V::Float(x) => V::Float(x.exp()), v => V::Arr(one("exp", &v)?) })
        }
        "poisson" => {
            if array(&or_one(p.get("lam")), Some(DT::F64))?.vf().iter().any(|x| !(0.0..=9.2e18).contains(x)) { fail!("ValueError", "lam < 0 or lam is NaN") }
            whole(many(rng, p.get("lam"), &none, (1.0, 0.0), &|r, a, _| r.poisson(a) as f64)?)
        }
        "binomial" => {
            let (n, chance) = (array(p.need("n")?, Some(DT::F64))?.vf(), array(p.need("p")?, Some(DT::F64))?.vf());
            if n.iter().any(|x| *x < 0.0) { fail!("ValueError", "n < 0") }
            if chance.iter().any(|x| !(0.0..=1.0).contains(x)) { fail!("ValueError", "p < 0, p > 1 or p is NaN") }
            whole(many(rng, p.get("n"), p.get("p"), (0.0, 0.0), &|r, n, p| r.binomial(n as i64, p) as f64)?)
        }
        "gamma" | "standard_gamma" | "beta" | "chisquare" => {
            let (a, b) = match name { "beta" => ("a", "b"), "chisquare" => ("df", "df"), _ => ("shape", "scale") };
            for k in [a, b] {
                let xs = array(&or_one(p.get(k)), Some(DT::F64))?.vf();
                let is_zero_bad = name == "beta" || name == "chisquare";
                if xs.iter().any(|x| *x < 0.0 || is_zero_bad && *x == 0.0) { fail!("ValueError", "{} {} 0", k, if is_zero_bad { "<=" } else { "<" }) }
            }
            many(rng, p.need(a)?, p.get(b), (1.0, 1.0), &|r, a, b| match name {
                "beta" => r.beta(a, b),
                "chisquare" => 2.0 * r.gamma(a / 2.0),
                _ => b * r.gamma(a),
            })
        }
        "laplace" => many(rng, p.get("loc"), p.get("scale"), (0.0, 1.0), &|r, a, b| r.laplace(a, b)),
        "exponential" => many(rng, p.get("scale"), &none, (1.0, 0.0), &|r, a, _| a * r.exponential()),
        "standard_exponential" => many(rng, &none, &none, (0.0, 0.0), &|r, _, _| r.exponential()),
        "integers" | "randint" => {
            let dt = p.dtype()?.unwrap_or(DT::I64);
            let (low, high) = match p.get("high") { V::None => (0, int(p.need("low")?, "low")?), h => (int(p.need("low")?, "low")?, int(h, "high")?) };
            let high = if p.flag("endpoint", false)? { high } else { high.wrapping_sub(1) };
            if high < low { fail!("ValueError", "{}", if old && matches!(p.get("high"), V::None) { "high <= 0" } else { "low >= high" }) }
            if low < dt.range().0 || high > dt.range().1 { fail!("ValueError", "high is out of bounds for {}", dt.name()) }
            if dt.size() < 4 && size.is_some() { fail!("NotImplementedError", "Rat's own numpy draws no {} directly. Write `.astype(...)`", dt.name()) }
            let most = high.wrapping_sub(low) as u64;
            match size {
                None if old => Ok(V::Int(low.wrapping_add(rng.whole(most) as i64))),
                None => Ok(V::Num(Num::int(dt, low.wrapping_add(rng.whole(most) as i64)))),
                Some(s) => arr(Arr::ints((0..count(&s)?).map(|_| low.wrapping_add(rng.whole(most) as i64)).collect(), dt, s)),
            }
        }
        "permutation" => match p.need("x")? {
            V::Int(n) => Ok(int_arr(rng.order((*n).max(0) as usize))),
            v => { let a = array(v, None)?; let at = rng.order(*a.shape.first().unwrap_or(&0)); arr(shape::take(&a, &at, 0)?) }
        },
        "shuffle" => {
            let a = p.own("x")?;
            let at = rng.order(*a.shape.first().unwrap_or(&0));
            a.assign(&shape::take(&a, &at, 0)?)?;
            Ok(V::None)
        }
        "choice" => {
            let a = match p.need("a")? { V::Int(n) => Arr::list_i((0..*n).collect()), v => array(v, None)? };
            let n = *a.shape.first().unwrap_or(&0);
            let k = match &size { Some(s) => count(s)?, None => 1 };
            if n == 0 && k > 0 { fail!("ValueError", "a cannot be empty unless no samples are taken") }
            let replace = p.flag("replace", true)?;
            let at: Vec<i64> = if !matches!(p.get("p"), V::None) {
                let w = array(p.get("p"), Some(DT::F64))?.vf();
                if w.len() != n { fail!("ValueError", "a and p must have same size") }
                if w.iter().any(|x| *x < 0.0) { fail!("ValueError", "Probabilities are not non-negative") }
                if (w.iter().sum::<f64>() - 1.0).abs() > 1e-8 { fail!("ValueError", "Probabilities do not sum to 1") }
                if !replace {
                    if w.iter().filter(|x| **x > 0.0).count() < k { fail!("ValueError", "Fewer non-zero entries in p than size") }
                    let mut w = w;
                    let mut found: Vec<i64> = Vec::new();
                    while found.len() < k {
                        let us: Vec<f64> = (found.len()..k).map(|_| rng.float()).collect();
                        found.iter().for_each(|i| w[*i as usize] = 0.0);
                        let c = sums(&w);
                        for u in us {
                            let i = c.partition_point(|x| *x <= u) as i64;
                            if !found.contains(&i) { found.push(i); }
                        }
                    }
                    return chosen(&a, &found, size, old, p);
                }
                let c = sums(&w);
                (0..k).map(|_| { let u = rng.float(); c.partition_point(|x| *x <= u) as i64 }).collect()
            } else if replace {
                (0..k).map(|_| rng.whole(n as u64 - 1) as i64).collect()
            } else {
                if k > n { fail!("ValueError", "Cannot take a larger sample than population when {}", if old { "'replace=False'" } else { "replace is False" }) }
                rng.some(n, k, p.flag("shuffle", true)?)
            };
            chosen(&a, &at, size, old, p)
        }
        _ => Err(no_name(&format!("random.{}", name))),
    }
}

fn algebra(name: &str, p: &Args) -> Res {
    let a = || p.arr("a");
    match name {
        "norm" => linalg::norm(&p.arr("x")?, p.get("ord"), p.get("axis"), p.flag("keepdims", false)?),
        "vector_norm" if matches!(p.get("axis"), V::None) => linalg::norm(&{ let x = p.arr("x")?; shape::reshape(&x, vec![x.size()])? }, p.get("ord"), &V::None, false),
        "vector_norm" | "matrix_norm" => linalg::norm(&p.arr("x")?, p.get("ord"), p.get("axis"), p.flag("keepdims", false)?),
        "inv" => linalg::inv(&a()?),
        "solve" => linalg::solve(&a()?, &p.arr("b")?),
        "det" => Ok(V::Num(Num::float(DT::F64, linalg::det(&a()?)?.2))),
        "slogdet" => {
            let (sign, log, _) = linalg::det(&a()?)?;
            let f = |x| V::Num(Num::float(DT::F64, x));
            Ok(V::Named("SlogdetResult", &["sign", "logabsdet"], vec![f(sign), f(log)]))
        }
        "cholesky" => {
            let l = linalg::cholesky(&a()?)?;
            Ok(if p.flag("upper", false)? { V::Arr(shape::transpose(&array(&l, None)?)) } else { l })
        }
        "qr" => linalg::qr(&a()?, &p.word("mode", "reduced")?),
        "eigh" | "eigvalsh" => {
            let m = a()?;
            linalg::eigh(&if p.word("UPLO", "L")? == "U" { shape::transpose(&m) } else { m }, name == "eigh")
        }
        "svd" => linalg::svd(&a()?, p.flag("full_matrices", true)?, p.flag("compute_uv", true)?),
        "svdvals" => linalg::svd(&p.arr("x")?, false, false),
        "pinv" => linalg::pinv(&a()?),
        "matrix_rank" => Ok(V::Num(Num::int(DT::I64, linalg::rank(&p.arr("A")?)?))),
        "lstsq" => linalg::lstsq(&a()?, &p.arr("b")?),
        "cond" => {
            let x = p.arr("x")?;
            if matches!(p.get("p"), V::None) {
                let s = linalg::singular(&x)?;
                return Ok(V::Num(Num::float(DT::F64, s[0] / s[s.len() - 1])));
            }
            op("*", &linalg::norm(&x, p.get("p"), &V::None, false)?, &linalg::norm(&array(&linalg::inv(&x)?, None)?, p.get("p"), &V::None, false)?)
        }
        "matrix_power" => {
            let (mut m, mut n) = (a()?, p.int("n", 1)?);
            if m.ndim() != 2 || m.shape[0] != m.shape[1] { fail!("LinAlgError", "Last 2 dimensions of the array must be square") }
            if n < 0 { m = array(&linalg::inv(&m)?, None)?; n = -n; }
            let size = m.shape[0];
            let mut out: Option<Arr> = None;
            while n > 0 {
                if n & 1 == 1 { out = Some(match &out { None => m.clone(), Some(o) => array(&linalg::matmul(o, &m)?, None)? }); }
                n >>= 1;
                if n > 0 { m = array(&linalg::matmul(&m, &m)?, None)?; }
            }
            arr(out.map_or_else(|| diag_of(&filled(vec![size], 1.0, m.dt), 0), |o| o.copy()))
        }
        "multi_dot" => {
            let all = arrays(p.need("arrays")?)?;
            let mut out = all[0].clone();
            for m in &all[1..] { out = array(&linalg::matmul(&out, m)?, None)?; }
            Ok(out.out())
        }
        "outer" => ops_outer(&p.arr("x1")?, &p.arr("x2")?),
        "matmul" => linalg::matmul(&p.arr("x1")?, &p.arr("x2")?),
        "trace" => Ok(reduce::reduce("sum", &diagonal(&p.arr("x")?, p.int("offset", 0)?)?, &[0], None, 0.0)?.out()),
        "cross" => cross(&p.arr("x1")?, &p.arr("x2")?),
        _ => Err(no_name(&format!("linalg.{}", name))),
    }
}

fn ops_outer(a: &Arr, b: &Arr) -> Res {
    let (n, m) = (a.size(), b.size());
    ops::two("multiply", V::Arr(shape::reshape(a, vec![n, 1])?), V::Arr(shape::reshape(b, vec![m])?))
}

fn cross(a: &Arr, b: &Arr) -> Res {
    if a.shape.last() != Some(&3) || b.shape.last() != Some(&3) { fail!("ValueError", "Both input arrays must be (arrays of) 3-dimensional vectors") }
    let pick = |x: &Arr, i: usize| { let d = x.ndim(); V::Arr(x.view(x.shape[..d - 1].to_vec(), x.strides[..d - 1].to_vec(), x.offset + i as isize * x.strides[d - 1])) };
    let mut parts = Vec::new();
    for i in 0..3 {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        parts.push(do_two("subtract", ops::two("multiply", pick(a, j), pick(b, k))?, ops::two("multiply", pick(a, k), pick(b, j))?)?);
    }
    arr(shape::stack(&parts, -1)?)
}

fn diag_of(v: &Arr, k: i64) -> Arr {
    let n = v.size() + k.unsigned_abs() as usize;
    let out = Arr::new(Data::zeros(v.dt, n * n), v.dt, vec![n, n]);
    if let Ok(d) = diagonal(&out, k) { let _ = d.assign(v); }
    out
}

fn function(name: &'static str, p: &Args) -> Res {
    let a = || p.arr("a");
    let axis = p.get("axis");
    match name {
        "array" | "asarray" | "asanyarray" | "ascontiguousarray" => {
            let key = if name == "array" { "object" } else { "a" };
            let v = p.need(key)?;
            if let (V::Arr(x), true) = (v, name != "array") {
                return arr(match p.dtype()? { Some(d) => x.to(d), None => x.clone() });
            }
            let out = array(v, p.dtype()?)?;
            let out = if matches!(v, V::Arr(_)) && p.flag("copy", true)? { out.copy() } else { out };
            let least = p.int("ndmin", 0)? as usize;
            arr((out.ndim()..least).fold(out, |a, _| shape::expand(&a, 0)))
        }
        "copy" => arr(a()?.copy()),
        "zeros" | "empty" => arr(filled(shape_of(p.need("shape")?)?, 0.0, p.dtype()?.unwrap_or(DT::F64))),
        "ones" => arr(filled(shape_of(p.need("shape")?)?, 1.0, p.dtype()?.unwrap_or(DT::F64))),
        "full" => {
            let x = array(p.need("fill_value")?, p.dtype()?)?;
            arr(x.broadcast(&shape_of(p.need("shape")?)?)?.copy())
        }
        "zeros_like" | "ones_like" | "empty_like" | "full_like" => {
            let a = a()?;
            let dt = p.dtype()?.unwrap_or(a.dt);
            let shape = if matches!(p.get("shape"), V::None) { a.shape.clone() } else { shape_of(p.get("shape"))? };
            let out = filled(shape, (name == "ones_like") as i64 as f64, dt);
            if name == "full_like" { out.set(&V::Dots, p.need("fill_value")?)?; }
            arr(out)
        }
        "eye" | "identity" | "tri" => {
            let n = p.int(if name == "identity" { "n" } else { "N" }, 0)?;
            let m = p.int("M", n)?;
            let k = p.int("k", 0)?;
            let dt = p.dtype()?.unwrap_or(DT::F64);
            let xs = (0..n).flat_map(|i| (0..m).map(move |j| if if name == "tri" { j - i <= k } else { j - i == k } { 1 } else { 0 })).collect();
            arr(Arr::ints(xs, DT::I64, vec![n.max(0) as usize, m.max(0) as usize]).to(dt))
        }
        "arange" => {
            let (start, stop) = if p.has("stop") && !matches!(p.get("stop"), V::None) { (p.need("start")?.clone(), p.get("stop").clone()) } else { (V::Int(0), p.need("start")?.clone()) };
            let step = if matches!(p.get("step"), V::None) { V::Int(1) } else { p.get("step").clone() };
            let is_int = |v: &V| int(v, "").is_ok();
            let dt = p.dtype()?.unwrap_or(if is_int(&start) && is_int(&stop) && is_int(&step) { DT::I64 } else { DT::F64 });
            let (a, b, s) = (float(&start, "start")?, float(&stop, "stop")?, float(&step, "step")?);
            if s == 0.0 { fail!("ZeroDivisionError", "division by zero") }
            let n = ((b - a) / s).ceil().max(0.0) as usize;
            count(&[n])?;
            if dt.is_float() {
                let delta = (a + s) - a;
                return arr(Arr::floats((0..n).map(|i| if i == 1 { a + s } else { a + i as f64 * delta }).collect(), DT::F64, vec![n]).to(dt));
            }
            let (a, s) = (a as i64, s as i64);
            arr(Arr::ints((0..n as i64).map(|i| dt.wrap(a + i * s)).collect(), dt, vec![n]))
        }
        "linspace" | "logspace" | "geomspace" => {
            let n = p.int("num", 50)?;
            if n < 0 { fail!("ValueError", "Number of samples, {}, must be non-negative.", n) }
            let (start, stop) = (float(p.need("start")?, "start")?, float(p.need("stop")?, "stop")?);
            let end = p.flag("endpoint", true)?;
            let dt = p.dtype()?.unwrap_or(DT::F64);
            let make = |xs: Vec<f64>| { let a = Arr::list_f(xs); if dt.is_int() { math::map_f(&a, DT::F64, f64::floor).to(dt) } else { a.to(dt) } };
            if name == "linspace" {
                let (xs, step) = linspace(start, stop, n as usize, end);
                let out = V::Arr(make(xs));
                return Ok(if p.flag("retstep", false)? { V::Tuple(vec![out, V::Num(Num::float(DT::F64, step))]) } else { out });
            }
            if name == "logspace" {
                let base = p.float("base", 10.0)?;
                return arr(make(linspace(start, stop, n as usize, end).0.into_iter().map(|x| base.powf(x)).collect()));
            }
            if start == 0.0 || stop == 0.0 || (start < 0.0) != (stop < 0.0) { fail!("ValueError", "Geometric sequence cannot include zero") }
            let sign = start.signum();
            let mut xs: Vec<f64> = linspace(start.abs().log10(), stop.abs().log10(), n as usize, end).0.into_iter().map(|x| sign * 10f64.powf(x)).collect();
            if n > 0 { xs[0] = start; }
            if n > 1 && end { xs[n as usize - 1] = stop; }
            arr(make(xs))
        }
        "diag" | "diagflat" => {
            let v = p.arr("v")?;
            if name == "diag" && v.ndim() == 2 { return arr(diagonal(&v, p.int("k", 0)?)?); }
            if name == "diag" && v.ndim() != 1 { fail!("ValueError", "Input must be 1- or 2-d.") }
            arr(diag_of(&shape::reshape(&v, vec![v.size()])?, p.int("k", 0)?))
        }
        "diagonal" => arr(diagonal(&a()?, p.int("offset", 0)?)?),
        "tril" => { let k = p.int("k", 0)?; arr(triangle(&p.arr("m")?, |d| d <= k)?) }
        "triu" => { let k = p.int("k", 0)?; arr(triangle(&p.arr("m")?, |d| d >= k)?) }
        "tril_indices" | "triu_indices" => {
            let (n, k) = (p.int("n", 0)?, p.int("k", 0)?);
            let m = p.int("m", n)?;
            let at: Vec<(i64, i64)> = (0..n).flat_map(|i| (0..m).map(move |j| (i, j))).filter(|(i, j)| if name == "tril_indices" { j - i <= k } else { j - i >= k }).collect();
            Ok(V::Tuple(vec![int_arr(at.iter().map(|x| x.0).collect()), int_arr(at.iter().map(|x| x.1).collect())]))
        }
        "diag_indices" => { let n = p.int("n", 0)?; Ok(V::Tuple(vec![int_arr((0..n).collect()); p.int("ndim", 2)?.max(0) as usize])) }
        "meshgrid" => {
            let all = p.rest.iter().map(|v| array(v, None)).collect::<Res<Vec<_>>>()?;
            let is_xy = p.word("indexing", "xy")? == "xy" && all.len() > 1;
            let place = |i: usize| if is_xy && i < 2 { 1 - i } else { i };
            let mut shape = vec![0; all.len()];
            all.iter().enumerate().for_each(|(i, a)| shape[place(i)] = a.size());
            Ok(V::Tuple(all.iter().enumerate().map(|(i, a)| {
                let mut s = vec![1; all.len()];
                s[place(i)] = a.size();
                Ok(V::Arr(shape::reshape(a, s)?.broadcast(&shape)?.copy()))
            }).collect::<Res<_>>()?))
        }
        "indices" => {
            let shape = shape_of(p.need("dimensions")?)?;
            let parts = shape.iter().enumerate().map(|(i, n)| {
                let mut s = vec![1; shape.len()];
                s[i] = *n;
                shape::reshape(&Arr::list_i((0..*n as i64).collect()), s)?.broadcast(&shape)
            }).collect::<Res<Vec<_>>>()?;
            arr(shape::stack(&parts, 0)?)
        }
        "vander" => {
            let x = p.arr("x")?;
            let n = p.int("N", x.size() as i64)?;
            let up = p.flag("increasing", false)?;
            let parts = (0..n).map(|i| do_two("power", V::Arr(x.clone()), V::Int(if up { i } else { n - 1 - i }))).collect::<Res<Vec<_>>>()?;
            arr(shape::stack(&parts, 1)?)
        }
        "fromiter" => arr(array(&V::List(list(p.need("iter")?)?), p.dtype()?)?),
        "sum" | "prod" | "mean" | "std" | "var" | "min" | "max" | "amin" | "amax" | "ptp" | "any" | "all" | "count_nonzero" | "nansum" | "nanprod" | "nanmean"
        | "nanstd" | "nanvar" | "nanmin" | "nanmax" | "nanmedian" => {
            let a = a()?;
            let gone = reduce::axes(axis, a.ndim())?;
            let ddof = p.float("ddof", p.float("correction", 0.0)?)?;
            let plain = match name { "amin" => "min", "amax" => "max", n => n };
            finish(reduce::reduce(plain, &a, &gone, p.dtype()?, ddof)?, &gone, p.flag("keepdims", false)?)
        }
        "median" => { let a = a()?; let gone = reduce::axes(axis, a.ndim())?; finish(reduce::median(&a, &gone), &gone, p.flag("keepdims", false)?) }
        "percentile" => quantiles(p, 100.0, false),
        "quantile" => quantiles(p, 1.0, false),
        "nanpercentile" => quantiles(p, 100.0, true),
        "nanquantile" => quantiles(p, 1.0, true),
        "average" => {
            let a = a()?;
            let gone = reduce::axes(axis, a.ndim())?;
            let keep = p.flag("keepdims", false)?;
            if matches!(p.get("weights"), V::None) {
                return finish(reduce::reduce("mean", &a, &gone, None, 0.0)?, &gone, keep);
            }
            let mut w = p.arr("weights")?;
            if w.shape != a.shape {
                if w.ndim() != 1 || gone.len() != 1 || w.size() != a.shape[gone[0]] { fail!("ValueError", "Shape of weights must be consistent with shape of a along specified axis.") }
                let mut s = vec![1; a.ndim()];
                s[gone[0]] = w.size();
                w = shape::reshape(&w, s)?.broadcast(&a.shape)?;
            }
            let total = reduce::reduce("sum", &w.to(DT::F64), &gone, None, 0.0)?;
            if total.vf().contains(&0.0) { fail!("ZeroDivisionError", "Weights sum to zero, can't be normalized") }
            let sum = reduce::reduce("sum", &do_two("multiply", V::Arr(a.to(DT::F64)), V::Arr(w))?, &gone, None, 0.0)?;
            let out = finish(do_two("divide", V::Arr(sum), V::Arr(total.clone()))?, &gone, keep)?;
            Ok(if p.flag("returned", false)? { V::Tuple(vec![out, total.out()]) } else { out })
        }
        "argmin" | "argmax" | "nanargmin" | "nanargmax" => {
            let a = a()?;
            let gone = reduce::axes(axis, a.ndim())?;
            finish(reduce::arg_best(&a, axis, name.ends_with("max"), name.starts_with("nan"))?, &gone, p.flag("keepdims", false)?)
        }
        "cumsum" | "cumprod" | "nancumsum" => {
            let a = a()?;
            let a = if name == "nancumsum" { math::map_f(&a, DT::F64, |x| if x.is_nan() { 0.0 } else { x }) } else { a };
            let dt = p.dtype()?.unwrap_or(if a.dt.is_float() { a.dt } else { DT::I64 });
            let a = a.to(dt);
            arr(if name == "cumprod" { reduce::running(&a, axis, |s, x| s * x, i64::wrapping_mul)? } else { reduce::running(&a, axis, |s, x| s + x, i64::wrapping_add)? })
        }
        "diff" | "ediff1d" => {
            let mut a = p.arr(if name == "diff" { "a" } else { "ary" })?;
            if a.ndim() == 0 { fail!("ValueError", "diff requires input that is at least one dimensional") }
            let at = a.axis(p.int("axis", -1)?)?;
            let as_part = |v: &V| -> Res<Arr> { let x = array(v, None)?; if x.ndim() > 0 { return Ok(x); } let mut s = a.shape.clone(); s[at] = 1; x.broadcast(&s) };
            let mut parts = Vec::new();
            if !matches!(p.get("prepend"), V::None) { parts.push(as_part(p.get("prepend"))?); }
            parts.push(a.clone());
            if !matches!(p.get("append"), V::None) { parts.push(as_part(p.get("append"))?); }
            if parts.len() > 1 { a = shape::concatenate(&parts, at as i64)?; }
            for _ in 0..p.int("n", 1)? {
                let n = a.shape[at];
                let op = if a.dt == DT::Bool { "not_equal" } else { "subtract" };
                a = do_two(op, V::Arr(shape::part(&a, at, n.min(1), n)), V::Arr(shape::part(&a, at, 0, n.saturating_sub(1))))?;
            }
            arr(a)
        }
        "gradient" => {
            let f = p.arr("f")?.to(DT::F64);
            let axes: Vec<usize> = if matches!(axis, V::None) { (0..f.ndim()).collect() } else { vec![f.axis(int(axis, "axis")?)?] };
            let mut out = Vec::new();
            for (i, at) in axes.iter().enumerate() {
                let n = f.shape[*at];
                if n < 2 { fail!("ValueError", "Shape of array too small to calculate a numerical gradient, at least 2 elements are required.") }
                let h = match p.rest.get(if p.rest.len() == 1 { 0 } else { i }) { None => vec![1.0], Some(v) => array(v, Some(DT::F64))?.vf() };
                if h.len() != 1 && h.len() != n { fail!("ValueError", "when 1d, distances must match the length of the corresponding dimension") }
                out.push(V::Arr(along(&f, *at, |row| {
                    let y = row.vf();
                    let g = (0..n).map(|k| match (k, &h[..]) {
                        (0, [h]) => (y[1] - y[0]) / h,
                        (k, [h]) if k == n - 1 => (y[k] - y[k - 1]) / h,
                        (k, [h]) => (y[k + 1] - y[k - 1]) / (2.0 * h),
                        (0, x) => (y[1] - y[0]) / (x[1] - x[0]),
                        (k, x) if k == n - 1 => (y[k] - y[k - 1]) / (x[k] - x[k - 1]),
                        (k, x) => {
                            let (a, b) = (x[k] - x[k - 1], x[k + 1] - x[k]);
                            -b / (a * (a + b)) * y[k - 1] + (b - a) / (a * b) * y[k] + a / (b * (a + b)) * y[k + 1]
                        }
                    }).collect();
                    Ok(Arr::list_f(g))
                })?));
            }
            Ok(if out.len() == 1 { out.remove(0) } else { V::Tuple(out) })
        }
        "trapezoid" => {
            let y = p.arr("y")?;
            let at = y.axis(p.int("axis", -1)?)?;
            let n = y.shape[at];
            let d = if matches!(p.get("x"), V::None) { V::Float(p.float("dx", 1.0)?) } else {
                let x = p.arr("x")?;
                let d = do_two("subtract", V::Arr(shape::part(&x, x.ndim() - 1, 1, x.size())), V::Arr(shape::part(&x, x.ndim() - 1, 0, x.size() - 1)))?;
                let mut s = vec![1; y.ndim()];
                s[at] = d.size();
                V::Arr(shape::reshape(&d, s)?)
            };
            let sum = ops::two("add", V::Arr(shape::part(&y, at, 1, n)), V::Arr(shape::part(&y, at, 0, n - 1)))?;
            let all = do_two("divide", ops::two("multiply", d, sum)?, V::Float(2.0))?;
            Ok(reduce::reduce("sum", &all, &[at], None, 0.0)?.out())
        }
        "cross" => cross(&a()?, &p.arr("b")?),
        "interp" => {
            let (x, xp, fp) = (p.arr("x")?, p.arr("xp")?.vf(), p.arr("fp")?.vf());
            if xp.is_empty() { fail!("ValueError", "array of sample points is empty") }
            if xp.len() != fp.len() { fail!("ValueError", "fp and xp are not of the same length.") }
            let n = xp.len();
            let (left, right) = (p.float("left", fp[0])?, p.float("right", fp[n - 1])?);
            Ok(math::map_f(&x, DT::F64, |v| {
                if v.is_nan() { return v; }
                if v > xp[n - 1] { return right; }
                if v < xp[0] { return left; }
                let j = xp.partition_point(|p| *p <= v) - 1;
                if j == n - 1 || xp[j] == v { return fp[j]; }
                let slope = (fp[j + 1] - fp[j]) / (xp[j + 1] - xp[j]);
                slope * (v - xp[j]) + fp[j]
            }).out())
        }
        "round" | "around" => Ok(math::round(&a()?, p.int("decimals", 0)?).out()),
        "clip" => {
            let get = |x: &str, y: &str| if p.has(x) { p.get(x).clone() } else { p.get(y).clone() };
            clip(&a()?, &get("a_min", "min"), &get("a_max", "max"))
        }
        "nan_to_num" => {
            let x = p.arr("x")?;
            if !x.dt.is_float() { return Ok(x.copy().out()); }
            let most = if x.dt == DT::F32 { f32::MAX as f64 } else { f64::MAX };
            let (nan, pos, neg) = (p.float("nan", 0.0)?, p.float("posinf", most)?, p.float("neginf", -most)?);
            Ok(math::map_f(&x, x.dt, |v| if v.is_nan() { nan } else if v == f64::INFINITY { pos } else if v == f64::NEG_INFINITY { neg } else { v }).out())
        }
        "real" | "conj" | "conjugate" => Ok(a()?.out()),
        "divmod" => { let (x, y) = (p.need("x1")?, p.need("x2")?); Ok(V::Tuple(vec![ops::two("floor_divide", x.clone(), y.clone())?, ops::two("remainder", x.clone(), y.clone())?])) }
        "modf" => { let x = p.arr("x")?.to(DT::F64); Ok(V::Tuple(vec![math::map_f(&x, DT::F64, |x| if x.is_infinite() { 0f64.copysign(x) } else { x.fract().copysign(x) }).out(), math::map_f(&x, DT::F64, f64::trunc).out()])) }
        "isposinf" => Ok(ops::binary("equal", p.need("x")?, &V::Float(f64::INFINITY)).unwrap_or(Err(no_name(name)))?.out()),
        "isneginf" => Ok(ops::binary("equal", p.need("x")?, &V::Float(f64::NEG_INFINITY)).unwrap_or(Err(no_name(name)))?.out()),
        "reshape" => {
            let a = a()?;
            let mut shape = shape::full_shape(&whole_numbers(p.need("shape")?, "shape")?, a.size())?;
            if p.word("order", "C")? == "F" {
                shape.reverse();
                return arr(shape::transpose(&shape::reshape(&shape::transpose(&a), shape)?));
            }
            arr(shape::reshape(&a, shape)?)
        }
        "ravel" => { let a = in_order(a()?, p.word("order", "C")?)?; arr(shape::reshape(&a, vec![a.size()])?) }
        "copyto" => { p.own("dst")?.assign(&p.arr("src")?)?; Ok(V::None) }
        "ndindex" | "ndenumerate" => {
            let (shape, items) = match name {
                "ndindex" => (shape_of(&match &p.rest[..] { [one @ V::Tuple(_)] => one.clone(), all => V::Tuple(all.to_vec()) })?, None),
                _ => { let a = p.arr("arr")?; (a.shape.clone(), Some(shape::reshape(&a, vec![a.size()])?.items()?)) }
            };
            let n = count(&shape)?;
            Ok(V::List((0..n).map(|mut i| {
                let item = items.as_ref().map(|xs| xs[i].clone());
                let mut place: Vec<V> = shape.iter().rev().map(|n| { let k = i % n; i /= n; V::Int(k as i64) }).collect();
                place.reverse();
                match item { Some(x) => V::Tuple(vec![V::Tuple(place), x]), None => V::Tuple(place) }
            }).collect()))
        }
        "imag" => { let a = a()?; Ok(filled(a.shape.clone(), 0.0, a.dt).out()) }
        "shares_memory" | "may_share_memory" => {
            let (a, b) = (p.own("a")?, p.own("b")?);
            Ok(V::Bool(a.is_same_data(&b)))
        }
        "trim_zeros" => {
            let a = p.arr("filt")?;
            let how = p.word("trim", "fb")?.to_lowercase();
            if a.ndim() != 1 { fail!("NotImplementedError", "Rat's own numpy has `trim_zeros` only for one dimension") }
            let xs = a.vf();
            let end = if how.contains('b') { xs.iter().rposition(|x| *x != 0.0).map_or(0, |i| i + 1) } else { xs.len() };
            let start = if how.contains('f') { xs[..end].iter().position(|x| *x != 0.0).unwrap_or(end) } else { 0 };
            a.get(&V::Slice(Box::new([V::Int(start as i64), V::Int(end as i64), V::None])))
        }
        "transpose" | "permute_dims" => {
            let a = a()?;
            if matches!(p.get("axes"), V::None) { return arr(shape::transpose(&a)); }
            let order = whole_numbers(p.get("axes"), "axes")?.into_iter().map(|i| a.axis(i)).collect::<Res<Vec<_>>>()?;
            let mut seen = order.clone();
            seen.sort();
            if seen != (0..a.ndim()).collect::<Vec<_>>() { fail!("ValueError", "axes don't match array") }
            arr(shape::permute(&a, &order))
        }
        "matrix_transpose" => attr(&V::Arr(p.arr("x")?), "mT"),
        "swapaxes" => {
            let a = a()?;
            let (i, j) = (a.axis(p.int("axis1", 0)?)?, a.axis(p.int("axis2", 0)?)?);
            let mut order: Vec<usize> = (0..a.ndim()).collect();
            order.swap(i, j);
            arr(shape::permute(&a, &order))
        }
        "moveaxis" => {
            let a = a()?;
            let get = |k: &str| whole_numbers(p.need(k)?, k)?.into_iter().map(|i| a.axis(i)).collect::<Res<Vec<_>>>();
            let (from, to) = (get("source")?, get("destination")?);
            let mut order: Vec<usize> = (0..a.ndim()).filter(|d| !from.contains(d)).collect();
            let mut pairs: Vec<_> = to.into_iter().zip(from).collect();
            pairs.sort();
            pairs.into_iter().for_each(|(t, f)| order.insert(t.min(order.len()), f));
            arr(shape::permute(&a, &order))
        }
        "expand_dims" => {
            let mut a = a()?;
            let all = whole_numbers(p.need("axis")?, "axis")?;
            let d = a.ndim() + all.len();
            let mut at = all.into_iter().map(|i| axis_in(i, d)).collect::<Res<Vec<_>>>()?;
            at.sort();
            for i in at { a = shape::expand(&a, i); }
            arr(a)
        }
        "squeeze" => {
            let a = a()?;
            let gone = if matches!(axis, V::None) { (0..a.ndim()).filter(|d| a.shape[*d] == 1).collect() } else { reduce::axes(axis, a.ndim())? };
            if gone.iter().any(|d| a.shape[*d] != 1) { fail!("ValueError", "cannot select an axis to squeeze out which has size not equal to one") }
            let kept: Vec<usize> = (0..a.ndim()).filter(|d| !gone.contains(d)).collect();
            arr(shape::permute(&a, &kept))
        }
        "broadcast_to" => arr(p.arr("array")?.broadcast(&shape_of(p.need("shape")?)?)?.copy()),
        "broadcast_arrays" => {
            let all = p.rest.iter().map(|v| array(v, None)).collect::<Res<Vec<_>>>()?;
            let shape = common_shape(&all.iter().map(|a| a.shape.as_slice()).collect::<Vec<_>>())?;
            Ok(V::Tuple(all.iter().map(|a| Ok(V::Arr(a.broadcast(&shape)?.copy()))).collect::<Res<_>>()?))
        }
        "broadcast_shapes" => {
            let all = p.rest.iter().map(shape_of).collect::<Res<Vec<_>>>()?;
            Ok(V::Tuple(common_shape(&all.iter().map(|s| s.as_slice()).collect::<Vec<_>>())?.into_iter().map(|n| V::Int(n as i64)).collect()))
        }
        "atleast_1d" => arr(shape::at_least(&p.arr("ary")?, 1)),
        "atleast_2d" => arr(shape::at_least(&p.arr("ary")?, 2)),
        "atleast_3d" => arr(shape::at_least(&p.arr("ary")?, 3)),
        "concatenate" | "concat" | "stack" => {
            let all = arrays(p.need("arrays")?)?;
            let out = match (name, axis) {
                ("stack", _) => shape::stack(&all, p.int("axis", 0)?)?,
                (_, V::None) if p.has("axis") => shape::concatenate(&all.iter().map(|a| shape::reshape(a, vec![a.size()])).collect::<Res<Vec<_>>>()?, 0)?,
                _ => shape::concatenate(&all, p.int("axis", 0)?)?,
            };
            arr(match p.dtype()? { Some(d) => out.to(d), None => out })
        }
        "vstack" => arr(shape::concatenate(&arrays(p.need("tup")?)?.iter().map(|a| shape::at_least(a, 2)).collect::<Vec<_>>(), 0)?),
        "hstack" => {
            let all: Vec<Arr> = arrays(p.need("tup")?)?.iter().map(|a| shape::at_least(a, 1)).collect();
            let flat = all.first().is_some_and(|a| a.ndim() == 1);
            arr(shape::concatenate(&all, if flat { 0 } else { 1 })?)
        }
        "dstack" => arr(shape::concatenate(&arrays(p.need("tup")?)?.iter().map(|a| shape::at_least(a, 3)).collect::<Vec<_>>(), 2)?),
        "column_stack" => arr(shape::concatenate(&arrays(p.need("tup")?)?.iter().map(|a| if a.ndim() < 2 { shape::expand(&shape::at_least(a, 1), 1) } else { a.clone() }).collect::<Vec<_>>(), 1)?),
        "block" => {
            let rows = list(p.need("arrays")?)?.iter().map(|r| match r {
                V::List(xs) => shape::concatenate(&xs.iter().map(|x| Ok(shape::at_least(&array(x, None)?, 2))).collect::<Res<Vec<_>>>()?, 1),
                r => Ok(shape::at_least(&array(r, None)?, 1)),
            }).collect::<Res<Vec<_>>>()?;
            arr(shape::concatenate(&rows, 0)?)
        }
        "append" => {
            let (a, v) = (p.arr("arr")?, p.arr("values")?);
            if matches!(axis, V::None) { return arr(shape::concatenate(&[shape::reshape(&a, vec![a.size()])?, shape::reshape(&v, vec![v.size()])?], 0)?); }
            arr(shape::concatenate(&[a, v], int(axis, "axis")?)?)
        }
        "insert" | "delete" => {
            let a = p.arr("arr")?;
            let (a, at) = if matches!(axis, V::None) { (shape::reshape(&a, vec![a.size()])?, 0) } else { let i = a.axis(int(axis, "axis")?)?; (a, i) };
            let n = a.shape[at] as i64;
            let limit = if name == "insert" { n } else { n - 1 };
            let spots: Vec<i64> = match p.need("obj")? {
                V::Slice(_) => Arr::list_i((0..n).collect()).get(p.get("obj")).and_then(|v| Ok(array(&v, None)?.vi()))?,
                V::Arr(m) if m.dt == DT::Bool => index::nonzero(m)[0].vi(),
                v => whole_numbers(v, "obj")?,
            }.into_iter().map(|i| {
                let k = if i < 0 { i + n } else { i };
                if k < 0 || k > limit { fail!("IndexError", "index {} is out of bounds for axis {} with size {}", i, at, n) }
                Ok(k)
            }).collect::<Res<_>>()?;
            if name == "delete" {
                return arr(shape::take(&a, &(0..n).filter(|i| !spots.contains(i)).collect::<Vec<_>>(), at)?);
            }
            let v = p.arr("values")?.cast(a.dt);
            let count = if spots.len() == 1 { if v.ndim() == a.ndim() { v.shape[at] } else if a.ndim() == 1 { v.size() } else { 1 } } else { spots.len() };
            let mut s = a.shape.clone();
            s[at] = count;
            let v = if v.ndim() + 1 == a.ndim() { shape::expand(&v, at) } else { v }.broadcast(&s)?;
            // New items get numbers after the old ones, then all are taken in the new order.
            let all = shape::concatenate(&[a.clone(), v], at as i64)?;
            let mut order = Vec::new();
            for i in 0..=n {
                if spots.len() == 1 { if spots[0] == i { order.extend(n..n + count as i64); } } else { order.extend(spots.iter().enumerate().filter(|(_, s)| **s == i).map(|(k, _)| n + k as i64)); }
                if i < n { order.push(i); }
            }
            arr(shape::take(&all, &order, at)?)
        }
        "split" | "array_split" => split(&p.arr("ary")?, p.need("indices_or_sections")?, p.int("axis", 0)?, name == "split"),
        "hsplit" => { let a = p.arr("ary")?; split(&a, p.need("indices_or_sections")?, if a.ndim() > 1 { 1 } else { 0 }, true) }
        "vsplit" => split(&p.arr("ary")?, p.need("indices_or_sections")?, 0, true),
        "dsplit" => split(&p.arr("ary")?, p.need("indices_or_sections")?, 2, true),
        "unstack" => { let x = p.arr("x")?; let i = x.axis(p.int("axis", 0)?)?; let mut order: Vec<usize> = (0..x.ndim()).filter(|d| *d != i).collect(); order.insert(0, i); Ok(V::Tuple(shape::permute(&x, &order).items()?)) }
        "tile" => arr(shape::tile(&p.arr("A")?, &whole_numbers(p.need("reps")?, "reps")?)?),
        "repeat" => {
            let a = a()?;
            let (a, at) = if matches!(axis, V::None) { (shape::reshape(&a, vec![a.size()])?, 0) } else { let i = a.axis(int(axis, "axis")?)?; (a, i) };
            let times = whole_numbers(p.need("repeats")?, "repeats")?;
            if times.iter().any(|t| *t < 0) { fail!("ValueError", "repeats may not contain negative values.") }
            if times.len() != 1 && times.len() != a.shape[at] { fail!("ValueError", "operands could not be broadcast together with shape ({},) ({},)", a.shape[at], times.len()) }
            let order: Vec<i64> = (0..a.shape[at]).flat_map(|i| std::iter::repeat_n(i as i64, times[if times.len() == 1 { 0 } else { i }] as usize)).collect();
            arr(shape::take(&a, &order, at)?)
        }
        "flip" => { let m = p.arr("m")?; let gone = reduce::axes(axis, m.ndim())?; arr(shape::flip(&m, &gone)) }
        "fliplr" => arr(shape::flip(&p.arr("m")?, &[1])),
        "flipud" => arr(shape::flip(&p.arr("m")?, &[0])),
        "roll" => {
            let a = a()?;
            let by = whole_numbers(p.need("shift")?, "shift")?;
            if matches!(axis, V::None) {
                let s = a.shape.clone();
                return arr(shape::reshape(&shape::roll(&shape::reshape(&a, vec![a.size()])?, by.iter().sum(), 0)?, s)?);
            }
            let all = whole_numbers(axis, "axis")?;
            let mut out = a;
            for (i, d) in all.iter().enumerate() { let d = out.axis(*d)?; out = shape::roll(&out, by[if by.len() == 1 { 0 } else { i }], d)?; }
            arr(out)
        }
        "rot90" => {
            let m = p.arr("m")?;
            if m.ndim() < 2 { fail!("ValueError", "Axes=(0, 1) out of range for array of ndim={}.", m.ndim()) }
            let mut order: Vec<usize> = (0..m.ndim()).collect();
            order.swap(0, 1);
            arr(match p.int("k", 1)?.rem_euclid(4) {
                0 => m,
                1 => shape::flip(&shape::permute(&m, &order), &[0]),
                2 => shape::flip(&m, &[0, 1]),
                _ => shape::permute(&shape::flip(&m, &[0]), &order),
            })
        }
        "resize" => {
            let a = a()?;
            let s = shape_of(p.need("new_shape")?)?;
            let n = count(&s)?;
            if a.size() == 0 { return arr(filled(s, 0.0, a.dt)); }
            let at: Vec<i64> = (0..n).map(|i| (i % a.size()) as i64).collect();
            arr(shape::reshape(&shape::take(&shape::reshape(&a, vec![a.size()])?, &at, 0)?, s)?)
        }
        "pad" => {
            let mut a = p.arr("array")?;
            let w = p.arr("pad_width")?.to(DT::I64).broadcast(&[a.ndim(), 2])?.vi();
            let mode = p.word("mode", "constant")?;
            for d in 0..a.ndim() {
                let (before, after, n) = (w[2 * d], w[2 * d + 1], a.shape[d] as i64);
                if mode == "constant" {
                    let c = if matches!(p.get("constant_values"), V::None) { V::Int(0) } else { p.get("constant_values").clone() };
                    let c = array(&c, None)?.cast(a.dt).broadcast(&[a.ndim(), 2]).map_err(|_| Error("ValueError", "constant_values doesn't fit".to_string()))?;
                    let side = |k: usize, size: i64| -> Res<Arr> { let mut s = a.shape.clone(); s[d] = size as usize; c.view(vec![], vec![], c.places()[2 * d + k]).broadcast(&s) };
                    a = shape::concatenate(&[side(0, before)?, a.clone(), side(1, after)?], d as i64)?;
                    continue;
                }
                let round = 2 * (n - 1).max(1);
                let at: Vec<i64> = (-before..n + after).map(|i| Ok(match mode.as_str() {
                    "edge" => i.clamp(0, n - 1),
                    "wrap" => i.rem_euclid(n),
                    "reflect" => { let k = i.rem_euclid(round); if k < n { k } else { round - k } }
                    "symmetric" => { let k = i.rem_euclid(2 * n); if k < n { k } else { 2 * n - 1 - k } }
                    m => fail!("ValueError", "mode '{}' is not supported", m),
                })).collect::<Res<_>>()?;
                a = shape::take(&a, &at, d)?;
            }
            arr(a)
        }
        "where" => {
            let c = p.arr("condition")?;
            if !p.has("x") { return Ok(V::Tuple(index::nonzero(&c).into_iter().map(V::Arr).collect())); }
            arr(where_(&c, p.get("x"), p.need("y")?)?)
        }
        "nonzero" => Ok(V::Tuple(index::nonzero(&a()?).into_iter().map(V::Arr).collect())),
        "flatnonzero" => { let a = a()?; Ok(V::Arr(index::nonzero(&shape::reshape(&a, vec![a.size()])?).remove(0))) }
        "argwhere" => { let a = a()?; arr(shape::stack(&index::nonzero(&a), 1)?) }
        "select" => {
            let (cs, xs) = (list(p.need("condlist")?)?, list(p.need("choicelist")?)?);
            let mut out = if matches!(p.get("default"), V::None) { V::Int(0) } else { p.get("default").clone() };
            for (c, x) in cs.iter().zip(&xs).rev() { out = V::Arr(where_(&array(c, None)?, x, &out)?); }
            Ok(out)
        }
        "choose" => {
            let (at, xs) = (a()?.vi(), arrays(p.need("choices")?)?);
            let shape = a()?.shape.clone();
            let all = xs.iter().map(|x| x.broadcast(&shape)).collect::<Res<Vec<_>>>()?;
            let joined = shape::stack(&all, 0)?;
            let n = at.len() as i64;
            let flat = shape::reshape(&joined, vec![joined.size()])?;
            if at.iter().any(|k| *k < 0 || *k >= xs.len() as i64) { fail!("ValueError", "invalid entry in choice array") }
            arr(shape::reshape(&shape::take(&flat, &at.iter().enumerate().map(|(i, k)| k * n + i as i64).collect::<Vec<_>>(), 0)?, shape)?)
        }
        "extract" => { let a = p.arr("arr")?; let at = index::nonzero(&shape::reshape(&p.arr("condition")?, vec![a.size()])?).remove(0).vi(); arr(shape::take(&shape::reshape(&a, vec![a.size()])?, &at, 0)?) }
        "compress" => { let a = a()?; let (a, at) = if matches!(axis, V::None) { (shape::reshape(&a, vec![a.size()])?, 0) } else { let i = a.axis(int(axis, "axis")?)?; (a, i) }; arr(shape::take(&a, &index::nonzero(&p.arr("condition")?).remove(0).vi(), at)?) }
        "take" => {
            let a = a()?;
            let (a, at) = if matches!(axis, V::None) { (shape::reshape(&a, vec![a.size()])?, 0) } else { let i = a.axis(int(axis, "axis")?)?; (a, i) };
            let mut key = vec![V::Slice(Box::new([V::None, V::None, V::None])); at];
            key.push(V::Arr(p.arr("indices")?.to(DT::I64)));
            a.get(&V::Tuple(key))
        }
        "take_along_axis" | "put_along_axis" => {
            let (a, at) = (p.arr("arr")?, p.arr("indices")?);
            let d = a.axis(p.int("axis", -1)?)?;
            let mut key = Vec::new();
            for i in 0..a.ndim() {
                if i == d { key.push(V::Arr(at.clone())); continue; }
                let mut s = vec![1; a.ndim()];
                s[i] = a.shape[i];
                key.push(V::Arr(shape::reshape(&Arr::list_i((0..a.shape[i] as i64).collect()), s)?));
            }
            if name == "take_along_axis" { return a.get(&V::Tuple(key)); }
            p.own("arr")?.set(&V::Tuple(key), p.need("values")?)?;
            Ok(V::None)
        }
        "put" | "putmask" | "place" => {
            let (key, vals) = match name { "put" => ("ind", "v"), "putmask" => ("mask", "values"), _ => ("mask", "vals") };
            let a = p.own(if name == "place" { "arr" } else { "a" })?;
            let v = p.arr(vals)?.cast(a.dt);
            let mask = p.arr(key)?;
            let places = a.places();
            let at = if name == "put" { mask.vi() } else { index::nonzero(&shape::reshape(&mask, vec![mask.size()])?).remove(0).vi() };
            let vs = v.places();
            for (k, i) in at.iter().enumerate() {
                let i = if *i < 0 { i + places.len() as i64 } else { *i } as usize;
                if i >= places.len() { fail!("IndexError", "index {} is out of bounds for axis 0 with size {}", i, places.len()) }
                let from = if name == "putmask" { i } else { k } % vs.len();
                a.view(vec![], vec![], places[i]).assign(&v.view(vec![], vec![], vs[from]))?;
            }
            Ok(V::None)
        }
        "sort" | "partition" => { let (a, at) = sort_rows(&a()?, if p.has("axis") { axis } else { &V::Int(-1) })?; arr(along(&a, at, |r| Ok(sorted(&r)))?) }
        "argsort" | "argpartition" => { let (a, at) = sort_rows(&a()?, if p.has("axis") { axis } else { &V::Int(-1) })?; arr(along(&a, at, |r| Ok(Arr::list_i(arg_order(&r))))?) }
        "lexsort" => {
            let keys = arrays(p.need("keys")?)?;
            let mut at: Vec<i64> = (0..keys.first().map_or(0, |k| k.size()) as i64).collect();
            for k in &keys { let order = arg_order(&shape::take(k, &at, 0)?); at = order.into_iter().map(|i| at[i as usize]).collect(); }
            Ok(int_arr(at))
        }
        "searchsorted" => Ok(search(&a()?, &p.arr("v")?, p.word("side", "left")? == "right")?.out()),
        "digitize" => {
            let (x, bins) = (p.arr("x")?, p.arr("bins")?);
            let right = p.flag("right", false)?;
            let b = bins.vf();
            if b.len() > 1 && b[0] > b[b.len() - 1] {
                let out = search(&shape::flip(&bins, &[0]), &x, right)?;
                return ops::two("subtract", V::Int(b.len() as i64), V::Arr(out));
            }
            Ok(search(&bins, &x, !right)?.out())
        }
        "unique" | "unique_values" | "unique_counts" => {
            let a = p.arr(if name == "unique" { "ar" } else { "x" })?;
            if !matches!(axis, V::None) {
                // Rows, compared item by item.
                let at = a.axis(int(axis, "axis")?)?;
                let mut order: Vec<usize> = (0..a.ndim()).filter(|d| *d != at).collect();
                order.insert(0, at);
                let m = shape::permute(&a, &order);
                let rows: Vec<Vec<f64>> = (0..m.shape[0]).map(|i| m.row(i).vf()).collect();
                let mut keep: Vec<i64> = (0..rows.len() as i64).collect();
                let cmp = |i: &i64, j: &i64| rows[*i as usize].iter().zip(&rows[*j as usize]).map(|(x, y)| reduce::order(x, y)).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal);
                keep.sort_by(cmp);
                let sorted_rows = keep.clone();
                keep.dedup_by(|i, j| cmp(i, j).is_eq());
                let out = shape::take(&a, &keep, at)?;
                if p.flag("return_index", false)? || p.flag("return_inverse", false)? { fail!("NotImplementedError", "Rat's own numpy has only `return_counts` together with `axis` in `unique`") }
                if !p.flag("return_counts", false)? { return arr(out); }
                let counts = keep.iter().map(|k| sorted_rows.iter().filter(|r| cmp(k, r).is_eq()).count() as i64).collect();
                return Ok(V::Tuple(vec![V::Arr(out), int_arr(counts)]));
            }
            let flat = shape::reshape(&a, vec![a.size()])?;
            let (with_index, with_inverse, with_counts) = (p.flag("return_index", false)?, p.flag("return_inverse", false)?, p.flag("return_counts", false)? || name == "unique_counts");
            if !with_index && !with_inverse && !with_counts { return arr(unique(&a)?); }
            let order = arg_order(&flat);
            let sorted = shape::take(&flat, &order, 0)?;
            let starts = group_starts(&sorted);
            let mut out = vec![V::Arr(shape::take(&sorted, &starts.iter().map(|i| *i as i64).collect::<Vec<_>>(), 0)?)];
            if with_index { out.push(int_arr(starts.iter().map(|i| order[*i]).collect())); }
            if with_inverse {
                let mut inverse = vec![0; order.len()];
                let mut group = 0;
                for (k, i) in order.iter().enumerate() {
                    if group + 1 < starts.len() && starts[group + 1] == k { group += 1; }
                    inverse[*i as usize] = group as i64;
                }
                out.push(V::Arr(Arr::ints(inverse, DT::I64, a.shape.clone())));
            }
            if with_counts { out.push(int_arr(starts.iter().enumerate().map(|(k, s)| (starts.get(k + 1).unwrap_or(&order.len()) - s) as i64).collect())); }
            Ok(if name == "unique_counts" { V::Named("UniqueCountsResult", &["values", "counts"], out) } else { V::Tuple(out) })
        }
        "isin" => {
            let (e, t) = (p.arr("element")?, p.arr("test_elements")?);
            let t = unique(&t)?;
            let (low, high) = (search(&t, &e, false)?.vi(), search(&t, &e, true)?.vi());
            let invert = p.flag("invert", false)?;
            Ok(Arr::ints(low.iter().zip(&high).map(|(a, b)| ((a != b) != invert) as i64).collect(), DT::Bool, e.shape.clone()).out())
        }
        "intersect1d" | "union1d" | "setdiff1d" | "setxor1d" => {
            if p.flag("return_indices", false)? { fail!("NotImplementedError", "Rat's own numpy has no `return_indices` in `intersect1d`") }
            let (x, y) = (unique(&p.arr("ar1")?)?, unique(&p.arr("ar2")?)?);
            let all = |a: &Arr, b: &Arr| unique(&shape::concatenate(&[a.clone(), b.clone()], 0)?);
            let only = |a: &Arr, b: &Arr, is_in: bool| -> Res<Arr> {
                let (low, high) = (search(b, a, false)?.vi(), search(b, a, true)?.vi());
                shape::take(a, &(0..a.size()).filter(|i| (low[*i] != high[*i]) == is_in).map(|i| i as i64).collect::<Vec<_>>(), 0)
            };
            arr(match name { "union1d" => all(&x, &y)?, "intersect1d" => only(&x, &y, true)?.to(shape::common_type(&[x.clone(), y.clone()])?), "setdiff1d" => only(&x, &y, false)?, _ => all(&only(&x, &y, false)?, &only(&y, &x, false)?)? })
        }
        "bincount" => {
            let x = p.arr("x")?;
            if x.dt.is_float() && x.size() > 0 { fail!("TypeError", "Cannot cast array data from {} to dtype('int64') according to the rule 'safe'", print::dtype_repr(x.dt)) }
            let xs = x.vi();
            if xs.iter().any(|i| *i < 0) { fail!("ValueError", "'list' argument must have no negative elements") }
            let n = count(&[(xs.iter().max().map_or(0, |m| m + 1)).max(p.int("minlength", 0)?) as usize])?;
            if matches!(p.get("weights"), V::None) {
                let mut out = vec![0; n];
                xs.iter().for_each(|i| out[*i as usize] += 1);
                return Ok(int_arr(out));
            }
            let w = p.arr("weights")?.vf();
            if w.len() != xs.len() { fail!("ValueError", "The weights and list don't have the same length.") }
            let mut out = vec![0.0; n];
            xs.iter().zip(&w).for_each(|(i, w)| out[*i as usize] += w);
            arr(Arr::list_f(out))
        }
        "histogram" | "histogram_bin_edges" => {
            let a = a()?;
            let mut xs = a.vf();
            let (edges, is_even) = match p.get("bins") {
                V::Str(_) => fail!("NotImplementedError", "Rat's own numpy has no names for `bins` in `histogram`, only a number or the edges"),
                V::None | V::Int(_) | V::Num(_) => {
                    let n = p.int("bins", 10)?;
                    if n < 1 { fail!("ValueError", "`bins` must be positive, when an integer") }
                    let (mut low, mut high) = match p.get("range") {
                        V::None if xs.is_empty() => (0.0, 1.0),
                        V::None => (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
                        r => { let r = array(r, Some(DT::F64))?.vf(); (r[0], r[1]) }
                    };
                    if !low.is_finite() || !high.is_finite() { fail!("ValueError", "autodetected range of [{}, {}] is not finite", low, high) }
                    if low == high { low -= 0.5; high += 0.5; }
                    (linspace(low, high, n as usize + 1, true).0, true)
                }
                v => (array(v, Some(DT::F64))?.vf(), false),
            };
            if edges.windows(2).any(|w| w[0] > w[1]) { fail!("ValueError", "`bins` must increase monotonically, when an array") }
            if name == "histogram_bin_edges" { return arr(Arr::list_f(edges)); }
            let n = edges.len() - 1;
            let weights = if matches!(p.get("weights"), V::None) { None } else { Some(p.arr("weights")?) };
            let ws = weights.as_ref().map(|w| w.vf());
            let mut counts = vec![0.0; n];
            let (low, high) = (edges[0], edges[n]);
            for (k, x) in xs.iter_mut().enumerate().filter(|(_, x)| **x >= low && **x <= high) {
                let mut i = if is_even { (((*x - low) / (high - low)) * n as f64) as usize } else { edges.partition_point(|e| *e <= *x) - 1 }.min(n - 1);
                if is_even {
                    if *x < edges[i] { i -= 1 } else if i + 1 < n && *x >= edges[i + 1] { i += 1 }
                }
                counts[i] += ws.as_ref().map_or(1.0, |w| w[k]);
            }
            let out = if p.flag("density", false)? {
                let total: f64 = counts.iter().sum();
                Arr::list_f(counts.iter().zip(edges.windows(2)).map(|(c, e)| c / (e[1] - e[0]) / total).collect())
            } else {
                Arr::list_f(counts).to(weights.map_or(DT::I64, |w| if w.dt.is_float() { DT::F64 } else { DT::I64 }))
            };
            // The edges of a list of whole numbers stay whole.
            let edges = if is_even { V::Arr(Arr::list_f(edges)) } else { V::Arr(array(p.get("bins"), None)?) };
            Ok(V::Tuple(vec![V::Arr(out), edges]))
        }
        "convolve" => arr(convolve(&a()?, &p.arr("v")?, &p.word("mode", "full")?)?),
        "correlate" => {
            let (a, v) = (a()?, p.arr("v")?);
            if v.size() > a.size() { fail!("NotImplementedError", "Rat's own numpy needs the longer array first in `correlate`") }
            arr(convolve(&a, &shape::flip(&v, &[0]), &p.word("mode", "valid")?)?)
        }
        "cov" => {
            let ddof = p.float("ddof", if p.flag("bias", false)? { 0.0 } else { 1.0 })?;
            let c = cov(&p.arr("m")?, p.get("y"), p.flag("rowvar", true)?, ddof)?;
            Ok(if c.size() == 1 { V::Arr(shape::reshape(&c, vec![])?) } else { V::Arr(c) })
        }
        "corrcoef" => {
            let c = cov(&p.arr("x")?, p.get("y"), p.flag("rowvar", true)?, 1.0)?;
            if c.size() == 1 { return Ok(V::Num(Num::float(DT::F64, 1.0))); }
            let d = math::map_f(&diagonal(&c, 0)?, DT::F64, f64::sqrt);
            let c = do_two("divide", V::Arr(c), V::Arr(shape::expand(&d, 1)))?;
            clip(&do_two("divide", V::Arr(c), V::Arr(shape::expand(&d, 0)))?, &V::Float(-1.0), &V::Float(1.0))
        }
        "dot" => linalg::dot(&a()?, &p.arr("b")?),
        "vdot" => { let (a, b) = (a()?, p.arr("b")?); linalg::dot(&shape::reshape(&a, vec![a.size()])?, &shape::reshape(&b, vec![b.size()])?) }
        "inner" => {
            let (a, b) = (a()?, p.arr("b")?);
            if a.ndim() == 0 || b.ndim() == 0 { return ops::two("multiply", V::Arr(a), V::Arr(b)); }
            if a.ndim() > 2 || b.ndim() > 2 { fail!("NotImplementedError", "Rat's own numpy has `inner` for arrays with one or two dimensions") }
            linalg::matmul(&a, &if b.ndim() == 2 { shape::transpose(&b) } else { b })
        }
        "outer" => ops_outer(&a()?, &p.arr("b")?),
        "matmul" => linalg::matmul(&p.arr("x1")?, &p.arr("x2")?),
        "vecdot" => { let m = do_two("multiply", p.need("x1")?.clone(), p.need("x2")?.clone())?; let d = m.ndim() - 1; Ok(reduce::reduce("sum", &m, &[d], None, 0.0)?.out()) }
        "kron" => {
            let (a, b) = (a()?, p.arr("b")?);
            let d = a.ndim().max(b.ndim());
            let full = |x: &Arr| (x.ndim()..d).fold(x.clone(), |x, _| shape::expand(&x, 0));
            let (a, b) = (full(&a), full(&b));
            let mix = |x: &[usize], y: &[usize]| x.iter().zip(y).flat_map(|(x, y)| [*x, *y]).collect::<Vec<_>>();
            let m = do_two("multiply", V::Arr(shape::reshape(&a, mix(&a.shape, &vec![1; d]))?), V::Arr(shape::reshape(&b, mix(&vec![1; d], &b.shape))?))?;
            arr(shape::reshape(&m, a.shape.iter().zip(&b.shape).map(|(x, y)| x * y).collect())?)
        }
        "tensordot" => {
            let (a, b) = (a()?, p.arr("b")?);
            let (left, right): (Vec<usize>, Vec<usize>) = match p.get("axes") {
                V::None | V::Int(_) => { let k = p.int("axes", 2)?.max(0) as usize; if k > a.ndim() || k > b.ndim() { fail!("ValueError", "tuple index out of range") } ((a.ndim() - k..a.ndim()).collect(), (0..k).collect()) }
                v => {
                    let both = list(v)?;
                    if both.len() != 2 { fail!("ValueError", "`axes` needs one list for each array") }
                    let get = |v: &V, x: &Arr| whole_numbers(v, "axes")?.into_iter().map(|i| x.axis(i)).collect::<Res<Vec<_>>>();
                    (get(&both[0], &a)?, get(&both[1], &b)?)
                }
            };
            if left.len() != right.len() || left.iter().zip(&right).any(|(i, j)| a.shape[*i] != b.shape[*j]) { fail!("ValueError", "shape-mismatch for sum") }
            let (x, s, n) = reduce::split(&a, &left);
            let kept: Vec<usize> = (0..b.ndim()).filter(|d| !right.contains(d)).collect();
            let y = shape::permute(&b, &right.iter().chain(&kept).copied().collect::<Vec<_>>());
            let t: Vec<usize> = kept.iter().map(|d| b.shape[*d]).collect();
            let m = array(&linalg::matmul(&shape::reshape(&x, vec![s.iter().product(), n])?, &shape::reshape(&y, vec![n, t.iter().product()])?)?, None)?;
            Ok(V::Arr(shape::reshape(&m, [s, t].concat())?))
        }
        "einsum" => einsum(p),
        "trace" => Ok(reduce::reduce("sum", &diagonal(&a()?, p.int("offset", 0)?)?, &[0], None, 0.0)?.out()),
        "fill_diagonal" => { let a = p.own("a")?; diagonal(&a, 0)?.set(&V::Dots, p.need("val")?)?; Ok(V::None) }
        "isclose" => Ok(close(p)?.out()),
        "allclose" => Ok(V::Bool(!close(p)?.vi().contains(&0))),
        "array_equal" | "array_equiv" => {
            let (x, y) = (p.arr("a1")?, p.arr("a2")?);
            if name == "array_equal" && x.shape != y.shape || common_shape(&[&x.shape, &y.shape]).is_err() { return Ok(V::Bool(false)); }
            if p.flag("equal_nan", false)? && x.dt.is_float() && y.dt.is_float() { return Ok(V::Bool(x.vf().iter().zip(&y.vf()).all(|(a, b)| a == b || a.is_nan() && b.is_nan()))); }
            Ok(V::Bool(!do_two("equal", V::Arr(x), V::Arr(y))?.vi().contains(&0)))
        }
        "isscalar" => Ok(V::Bool(matches!(p.need("element")?, V::Int(_) | V::Float(_) | V::Bool(_) | V::Str(_) | V::Num(_) | V::Text(_)))),
        "iterable" => Ok(V::Bool(list(p.need("y")?).is_ok())),
        "ndim" | "shape" => attr(&V::Arr(a()?), name),
        "size" => { let a = a()?; if matches!(axis, V::None) { attr(&V::Arr(a), "size") } else { Ok(V::Int(a.shape[a.axis(int(axis, "axis")?)?] as i64)) } }
        "unravel_index" => {
            let (at, s) = (p.arr("indices")?, shape_of(p.need("shape")?)?);
            let (n, strides) = (count(&s)? as i64, strides_of(&s));
            if let Some(i) = at.vi().iter().find(|i| **i < 0 || **i >= n) { fail!("ValueError", "index {} is out of bounds for array with size {}", i, n) }
            Ok(V::Tuple(s.iter().zip(&strides).map(|(n, t)| Arr::ints(at.vi().iter().map(|i| i / *t as i64 % *n as i64).collect(), DT::I64, at.shape.clone()).out()).collect()))
        }
        "ravel_multi_index" => {
            let (at, s) = (list(p.need("multi_index")?)?, shape_of(p.need("dims")?)?);
            if at.len() != s.len() { fail!("ValueError", "parameter multi_index must be a sequence of length {}", s.len()) }
            let mut out = V::Int(0);
            for ((x, n), t) in at.iter().zip(&s).zip(strides_of(&s)) {
                if array(x, None)?.vi().iter().any(|i| *i < 0 || *i >= *n as i64) { fail!("ValueError", "invalid entry in coordinates array") }
                out = op("+", &out, &op("*", x, &V::Int(t as i64))?)?;
            }
            Ok(array(&out, None)?.out())
        }
        "ix_" => {
            let n = p.rest.len();
            Ok(V::Tuple(p.rest.iter().enumerate().map(|(i, v)| {
                let a = array(v, None)?;
                let a = if a.dt == DT::Bool { index::nonzero(&a).remove(0) } else { a };
                let mut s = vec![1; n];
                s[i] = a.size();
                Ok(V::Arr(shape::reshape(&a, s)?))
            }).collect::<Res<_>>()?))
        }
        "polyfit" => {
            let (x, y, deg) = (p.arr("x")?.vf(), p.arr("y")?.to(DT::F64), int(p.need("deg")?, "deg")?);
            if deg < 0 { fail!("ValueError", "expected deg >= 0") }
            if x.is_empty() { fail!("TypeError", "expected non-empty vector for x") }
            let k = deg as usize + 1;
            // All columns get the same size first, which keeps the errors small.
            let mut m: Vec<f64> = x.iter().flat_map(|x| (0..k).map(move |j| x.powi((k - 1 - j) as i32))).collect();
            let sizes: Vec<f64> = (0..k).map(|j| (0..x.len()).map(|i| m[i * k + j] * m[i * k + j]).sum::<f64>().sqrt()).collect();
            m.iter_mut().enumerate().for_each(|(i, v)| *v /= sizes[i % k]);
            let V::Tuple(all) = linalg::lstsq(&Arr::floats(m, DT::F64, vec![x.len(), k]), &y)? else { return Ok(V::None) };
            let s = Arr::list_f(sizes);
            ops::two("divide", all[0].clone(), V::Arr(if y.ndim() == 1 { s } else { shape::expand(&s, 1) }))
        }
        "polyval" => { let v = polyval(&p.arr("p")?.vf(), &V::Arr(p.arr("x")?))?; let is_int = !p.arr("p")?.dt.is_float() && !p.arr("x")?.dt.is_float(); Ok(if is_int { array(&v, None)?.to(DT::I64).out() } else { v }) }
        "polyadd" => {
            let (x, y) = (p.arr("a1")?, p.arr("a2")?);
            let n = x.size().max(y.size());
            let full = |a: &Arr| shape::concatenate(&[filled(vec![n - a.size()], 0.0, a.dt), a.clone()], 0);
            ops::two("add", V::Arr(full(&x)?), V::Arr(full(&y)?))
        }
        "polymul" => arr(convolve(&p.arr("a1")?, &p.arr("a2")?, "full")?),
        "polyder" => {
            let mut c = p.arr("p")?;
            for _ in 0..p.int("m", 1)? { let n = c.size() as i64; c = do_two("multiply", V::Arr(shape::part(&c, 0, 0, (n - 1).max(0) as usize)), int_arr((1..n).rev().collect()))?; }
            arr(c)
        }
        "polyint" => {
            let mut c = p.arr("p")?.to(DT::F64);
            for _ in 0..p.int("m", 1)? { let n = c.size() as i64; c = shape::concatenate(&[do_two("divide", V::Arr(c), int_arr((1..=n).rev().collect()))?, Arr::list_f(vec![p.float("k", 0.0)?])], 0)?; }
            arr(c)
        }
        "set_printoptions" => {
            let mut o = print::OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
            o.precision = p.int("precision", o.precision as i64)?.max(0) as usize;
            o.threshold = match p.get("threshold") { V::Float(_) => usize::MAX, _ => p.int("threshold", o.threshold as i64)?.max(0) as usize };
            o.edge = p.int("edgeitems", o.edge as i64)?.max(0) as usize;
            o.width = match p.get("linewidth") { V::Float(_) => usize::MAX / 2, _ => p.int("linewidth", o.width as i64)?.max(1) as usize };
            o.suppress = p.flag("suppress", o.suppress)?;
            o.mode = p.word("floatmode", &o.mode)?;
            if p.word("sign", "-")? != "-" { fail!("NotImplementedError", "Rat's own numpy doesn't have `sign=` for `set_printoptions`") }
            Ok(V::None)
        }
        "array2string" | "array_str" | "array_repr" => {
            let a = p.arr(if name == "array_repr" { "arr" } else { "a" })?;
            let mut o = print::options();
            o.precision = p.int("precision", o.precision as i64)?.max(0) as usize;
            o.width = p.int("max_line_width", o.width as i64)?.max(1) as usize;
            o.suppress = p.flag("suppress_small", o.suppress)?;
            if name == "array_repr" { return Ok(V::Str(repr(&V::Arr(a)))); }
            Ok(V::Str(print::array_text(&a, &p.word("separator", " ")?, &p.word("prefix", "")?, &o)))
        }
        "finfo" => {
            let dt = dtype(p.need("dtype")?)?;
            if !dt.is_float() { fail!("ValueError", "data type {} not inexact", print::dtype_repr(dt)) }
            let f = |a: f64, b: f64| V::Num(Num::float(dt, if dt == DT::F32 { a } else { b }));
            let e = f(f32::EPSILON as f64, f64::EPSILON);
            let t = f(f32::MIN_POSITIVE as f64, f64::MIN_POSITIVE);
            Ok(V::Named("finfo", &["eps", "max", "min", "tiny", "smallest_normal", "resolution", "bits", "precision", "dtype"], vec![
                e, f(f32::MAX as f64, f64::MAX), f(f32::MIN as f64, f64::MIN), t.clone(), t, f(1e-6f32 as f64, 1e-15),
                V::Int(8 * dt.size() as i64), V::Int(if dt == DT::F32 { 6 } else { 15 }), V::DType(dt),
            ]))
        }
        "iinfo" => {
            let dt = dtype(p.need("type")?)?;
            if !dt.is_int() { fail!("ValueError", "Invalid integer data type '{}'.", dt.name()) }
            Ok(V::Named("iinfo", &["min", "max", "bits", "dtype"], vec![V::Int(dt.range().0), V::Int(dt.range().1), V::Int(8 * dt.size() as i64), V::DType(dt)]))
        }
        "dtype" => Ok(V::DType(dtype(p.need("dtype")?)?)),
        "result_type" | "promote_types" => {
            let all: Vec<V> = if name == "result_type" { p.rest.clone() } else { vec![p.need("type1")?.clone(), p.need("type2")?.clone()] };
            let types = all.iter().map(|v| match v { V::Arr(a) => Ok(a.dt), V::Num(x) => Ok(x.dt), v => dtype(v) }).collect::<Res<Vec<_>>>()?;
            let Some(first) = types.first() else { fail!("ValueError", "at least one array or dtype is required") };
            Ok(V::DType(types.iter().try_fold(*first, |a, b| a.join(*b))?))
        }
        "errstate" => Ok(V::Name("errstate")),
        "seterr" => { MUTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed); Ok(V::None) }
        "apply_along_axis" | "vectorize" => fail!("NotImplementedError", "Rat's own numpy can't call functions of the program. Write a loop, or use `np.array([f(x) for x in xs])`"),
        _ => Err(no_name(name)),
    }
}
