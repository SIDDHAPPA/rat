/// The program uses Rat's own `numpy`. Its values take the place of the objects of Python.
const RAT_PYTHON: bool = true;
const RAT_OBJECT_OWNER: &str = "NumPy";

type RatNum = rat_numpy::Num;
fn rat_num_repr(x: &RatNum) -> String { rat_numpy::repr(&rat_numpy::V::Num(*x)) }
fn rat_num_text(x: &RatNum) -> String { rat_numpy::text(&rat_numpy::V::Num(*x)) }
fn rat_num_class(x: &RatNum) -> &'static str { rat_numpy::class_name(&rat_numpy::V::Num(*x)) }
fn rat_num_is_a(x: &RatNum, name: &str) -> bool { name == "float" && x.dt == rat_numpy::DT::F64 }
fn rat_num_number(x: &RatNum) -> Option<f64> { Some(x.f()) }
fn rat_num_whole(x: &RatNum) -> Option<i64> { (!x.dt.is_float()).then(|| x.i()) }
fn rat_num_float(x: &RatNum) -> Option<&f64> { x.as_float() }

/// An array, a type, a function or another value of the module.
struct RatNp(rat_numpy::V);

fn rat_np_ok<T>(result: Result<T, rat_numpy::Error>) -> T {
    match result {
        Ok(v) => v,
        Err(rat_numpy::Error(kind, message)) => rat_raise(kind, message),
    }
}

impl RatAnyObject for RatNp {
    fn object(&self) -> *mut () { self as *const RatNp as *mut () }
    fn id(&self) -> std::any::TypeId { std::any::TypeId::of::<RatNp>() }
    fn class(&self) -> &'static str { rat_numpy::class_name(&self.0) }
    fn is_a(&self, name: &str) -> bool { matches!((name, &self.0), ("str", rat_numpy::V::Text(_)) | ("tuple", rat_numpy::V::Named(..))) }
    fn repr(&self) -> String { rat_numpy::repr(&self.0) }
    fn text(&self) -> String { rat_numpy::text(&self.0) }
    fn same(&self, other: &RatAny) -> bool {
        match other {
            RatAny::None | RatAny::Dict(_) | RatAny::Set(_) | RatAny::Bytes(_) => false,
            other => rat_np_ok(rat_numpy::op("==", &self.0, &rat_np_in(other)).and_then(|v| rat_numpy::truth(&v))),
        }
    }
    fn truth(&self) -> bool { rat_np_ok(rat_numpy::truth(&self.0)) }
    fn copied(&self) -> std::sync::Arc<dyn RatAnyObject> {
        std::sync::Arc::new(RatNp(rat_np_ok(rat_numpy::unary("copy", &self.0, &[]))))
    }
}

impl RatAny {
    fn __enter__(&self) -> RatAny { rat_python("enter", &[self]) }
    fn __exit__(&self, _: &Option<RatException>) -> bool { rat_any_truth(&rat_python("exit", &[self])) }
    #[inline]
    fn is_python(&self) -> bool {
        match self {
            RatAny::Num(_) => true,
            RatAny::Object(o) => o.id() == std::any::TypeId::of::<RatNp>(),
            _ => false,
        }
    }
}

/// The mark in front of a slice, `...` or a type.
fn rat_np_mark(xs: &[RatAny]) -> &str {
    match xs.first() {
        Some(RatAny::Str(s)) if s.starts_with('\0') => s,
        _ => "",
    }
}

fn rat_np_in(v: &RatAny) -> rat_numpy::V {
    use rat_numpy::V;
    rat_stack_check();
    match v {
        RatAny::None => V::None,
        RatAny::Bool(b) => V::Bool(*b),
        RatAny::Int(n) => V::Int(*n),
        RatAny::Float(x) => V::Float(*x),
        RatAny::Num(x) => V::Num(*x),
        RatAny::Str(s) => V::Str(s.clone()),
        RatAny::Tuple(xs) => match (rat_np_mark(xs), &xs[..]) {
            ("\0slice", [_, a, b, c]) => V::Slice(std::boxed::Box::new([rat_np_in(a), rat_np_in(b), rat_np_in(c)])),
            ("\0...", _) => V::Dots,
            ("\0type", [_, name]) => rat_np_in(name),
            _ => V::Tuple(xs.iter().map(rat_np_in).collect()),
        },
        RatAny::List(xs) => {
            let xs = xs.read();
            let floats = || xs.iter().map(|x| if let RatAny::Float(x) = x { Some(*x) } else { None }).collect::<Option<Vec<f64>>>();
            let ints = || xs.iter().map(|x| if let RatAny::Int(x) = x { Some(*x) } else { None }).collect::<Option<Vec<i64>>>();
            match xs.first() {
                Some(RatAny::Float(_)) => floats().map(V::Floats),
                Some(RatAny::Int(_)) => ints().map(V::Ints),
                _ => None,
            }.unwrap_or_else(|| V::List(xs.iter().map(rat_np_in).collect()))
        }
        v => match v.object::<RatNp>() {
            Some(np) => np.0.clone(),
            None => rat_raise("TypeError", format!("Rat's own numpy can't use a '{}'", v.type_name())),
        },
    }
}

fn rat_np_out(v: rat_numpy::V) -> RatAny {
    use rat_numpy::V;
    let list = |xs: Vec<RatAny>| RatAny::List(RatAnyCell::new(xs));
    match v {
        V::None => RatAny::None,
        V::Bool(b) => RatAny::Bool(b),
        V::Int(n) => RatAny::Int(n),
        V::Float(x) => RatAny::Float(x),
        V::Num(x) => RatAny::Num(x),
        V::Str(s) => RatAny::Str(s),
        V::Tuple(xs) => RatAny::Tuple(std::sync::Arc::new(xs.into_iter().map(rat_np_out).collect())),
        V::List(xs) => list(xs.into_iter().map(rat_np_out).collect()),
        V::Ints(xs) => list(xs.into_iter().map(RatAny::Int).collect()),
        V::Floats(xs) => list(xs.into_iter().map(RatAny::Float).collect()),
        v => RatAny::Object(std::sync::Arc::new(RatNp(v))),
    }
}

fn rat_np_place(k: &RatAny) -> Option<i64> {
    match k {
        RatAny::Int(n) => Some(*n),
        RatAny::Num(x) if x.dt.is_int() => Some(x.i()),
        _ => None,
    }
}

fn rat_np_index(v: &RatAny, k: &RatAny) -> RatAny {
    if let Some(RatNp(rat_numpy::V::Arr(a))) = v.object::<RatNp>() {
        let found = match k {
            RatAny::Tuple(ks) => match &ks[..] {
                [i, j] => rat_np_place(i).zip(rat_np_place(j)).and_then(|(i, j)| a.quick2(i, j)),
                _ => None,
            },
            k => rat_np_place(k).and_then(|i| a.quick(i)),
        };
        if let Some(x) = found {
            return RatAny::Num(x);
        }
    }
    rat_np_out(rat_np_ok(rat_numpy::unary("index", &rat_np_in(v), &[rat_np_in(k)])))
}

/// `v[i]`
#[inline]
fn rat_np_index1(v: &RatAny, i: i64) -> RatAny {
    if let Some(RatNp(rat_numpy::V::Arr(a))) = v.object::<RatNp>() {
        if let Some(x) = a.quick(i) {
            return RatAny::Num(x);
        }
    }
    rat_any_index(v, &RatAny::Int(i))
}

/// `v[i, j]`
#[inline]
fn rat_np_index2(v: &RatAny, i: i64, j: i64) -> RatAny {
    if let Some(RatNp(rat_numpy::V::Arr(a))) = v.object::<RatNp>() {
        if let Some(x) = a.quick2(i, j) {
            return RatAny::Num(x);
        }
    }
    rat_any_index(v, &RatAny::Tuple(std::sync::Arc::new(vec![RatAny::Int(i), RatAny::Int(j)])))
}

fn rat_np_set(v: &RatAny, k: &RatAny, x: &RatAny) {
    if let Some(RatNp(rat_numpy::V::Arr(a))) = v.object::<RatNp>() {
        if let Some(x) = rat_np_number(x) {
            let is_done = match k {
                RatAny::Tuple(ks) => match &ks[..] {
                    [i, j] => rat_np_place(i).zip(rat_np_place(j)).is_some_and(|(i, j)| a.quick_set2(i, j, x)),
                    _ => false,
                },
                k => rat_np_place(k).is_some_and(|i| a.quick_set(i, x)),
            };
            if is_done {
                return;
            }
        }
    }
    rat_np_ok(rat_numpy::unary("set", &rat_np_in(v), &[rat_np_in(k), rat_np_in(x)]));
}

/// What `rat_any_...` asks for a value that isn't one of Rat.
#[inline(always)]
fn rat_python(what: &str, args: &[&RatAny]) -> RatAny {
    match what {
        "index" => rat_np_index(args[0], args[1]),
        "set" => {
            rat_np_set(args[0], args[1], args[2]);
            RatAny::None
        }
        what => rat_np_do(what, args),
    }
}

fn rat_np_do(what: &str, args: &[&RatAny]) -> RatAny {
    match (what, args) {
        ("slice", [v, a, b, c]) => {
            let part = rat_numpy::V::Slice(std::boxed::Box::new([rat_np_in(a), rat_np_in(b), rat_np_in(c)]));
            rat_np_out(rat_np_ok(rat_numpy::unary("index", &rat_np_in(v), &[part])))
        }
        ("hash", [RatAny::Num(x)]) => rat_np_out(x.item()),
        ("hash", [v]) => match v.object::<RatNp>() {
            Some(RatNp(rat_numpy::V::Arr(_))) => rat_raise("TypeError", "unhashable type: 'numpy.ndarray'".to_string()),
            _ => RatAny::Str(v.rat_str()),
        },
        ("+" | "+=" | "<" | "==", [a, b]) => rat_np_op(what, a, b),
        (_, [v, more @ ..]) => {
            let more: Vec<_> = more.iter().map(|x| rat_np_in(x)).collect();
            rat_np_out(rat_np_ok(rat_numpy::unary(what, &rat_np_in(v), &more)))
        }
        _ => RatAny::None,
    }
}

/// The value as one of Rat, if it has the type `kind`.
fn rat_python_as(v: &RatAny, kind: &str) -> Option<RatAny> {
    rat_numpy::as_kind(&rat_np_in(v), kind).map(rat_np_out)
}

/// `import numpy`. `name` is what to take from the module: nothing for the first part of `a.b`,
/// `.` for the module itself.
fn rat_any_import(module: &RatAny, name: &RatAny, _: &RatAny, _: &RatAny) -> RatAny {
    let (module, name) = (module.rat_str(), name.rat_str());
    let mut parts: Vec<&str> = module.split('.').skip(1).collect();
    match name.as_str() {
        "" => parts.clear(),
        "." => {}
        name => parts.push(name),
    }
    let start = rat_numpy::V::Name("numpy");
    match parts.iter().try_fold(start, |v, name| rat_numpy::attr(&v, name)) {
        Ok(v) => rat_np_out(v),
        Err(rat_numpy::Error(_, message)) => rat_raise("ImportError", message),
    }
}

fn rat_np_class_attr(v: &RatAny, name: &str) -> ! {
    match v {
        RatAny::Object(o) => rat_raise("AttributeError", format!("the type of this '{}' isn't known where the program uses `{}`. Check it first: `if isinstance(x, {}):`", o.class(), name, o.class())),
        v => rat_any_no_method(v, name),
    }
}

fn rat_any_attr(v: &RatAny, name: &str) -> RatAny {
    if !v.is_python() {
        rat_np_class_attr(v, name);
    }
    rat_np_out(rat_np_ok(rat_numpy::attr(&rat_np_in(v), name)))
}
fn rat_any_setattr(v: &RatAny, name: &str, _: &RatAny) {
    if !v.is_python() {
        rat_np_class_attr(v, name);
    }
    rat_np_ok::<()>(Err(rat_numpy::set_attr(&rat_np_in(v), name)));
}

fn rat_any_isa(v: &RatAny, class: &RatAny) -> bool {
    match class {
        RatAny::Tuple(xs) if rat_np_mark(xs) == "\0type" => v.is_a(&xs[1].rat_str()),
        RatAny::Tuple(xs) => xs.iter().any(|c| rat_any_isa(v, c)),
        class if v.is_python() => rat_any_truth(&rat_np_do("isa", &[v, class])),
        _ => false,
    }
}

fn rat_any_format(v: &RatAny, spec: &str) -> String {
    let spec = spec.to_string();
    let number = |x: &RatNum, spec: String| match x.dt.is_float() {
        true => rat_format_any_float(x.f(), spec),
        false => rat_format_any_int(x.i(), spec),
    };
    match v {
        RatAny::Num(x) => number(x, spec),
        RatAny::Int(n) => rat_format_any_int(*n, spec),
        RatAny::Float(x) => rat_format_any_float(*x, spec),
        RatAny::Bool(b) => rat_format_any_int(i64::from(*b), spec),
        RatAny::Str(s) => rat_format_any_text(s.clone(), spec),
        v => match v.object::<RatNp>().map(|np| rat_numpy::format_value(&np.0)) {
            Some(Some(rat_numpy::V::Str(s))) => rat_format_any_text(s, spec),
            Some(Some(x)) => rat_any_format(&rat_np_out(x), &spec),
            _ => rat_raise("TypeError", format!("unsupported format string passed to {}.__format__", if v.type_name() == "ndarray" { "numpy.ndarray" } else { v.type_name() })),
        },
    }
}

fn rat_any_kind(name: &RatAny) -> RatAny { RatAny::Tuple(std::sync::Arc::new(vec![RatAny::Str("\0type".to_string()), name.clone()])) }
fn rat_any_dots(_: &RatAny) -> RatAny { RatAny::Tuple(std::sync::Arc::new(vec![RatAny::Str("\0...".to_string())])) }
fn rat_any_part(start: &RatAny, stop: &RatAny, step: &RatAny) -> RatAny {
    let mark = RatAny::Str("\0slice".to_string());
    RatAny::Tuple(std::sync::Arc::new(vec![mark, start.clone(), stop.clone(), step.clone()]))
}

fn rat_any_round(v: &RatAny, _: &str, args: &RatAny, _: &RatAny) -> RatAny {
    let digits = rat_any_items(args).first().cloned().unwrap_or_default();
    let places = digits.whole();
    match (v, places) {
        (RatAny::Float(x), None) => RatAny::Int(rat_float_to_int(rat_round_even(*x))),
        (RatAny::Float(x), Some(n)) => RatAny::Float(rat_round_digits(*x, n)),
        (RatAny::Num(x), None) if x.dt.is_float() => RatAny::Int(rat_float_to_int(rat_round_even(x.f()))),
        (RatAny::Num(x), None) => RatAny::Int(x.i()),
        (RatAny::Num(_), Some(_)) => rat_any_method(v, "round", args, &RatAny::Dict(RatAnyCell::new(RatDict::default()))),
        (v, None) if v.whole().is_some() => RatAny::Int(v.whole().unwrap_or(0)),
        (v, Some(n)) if v.whole().is_some() => RatAny::Int(rat_round_int_digits(v.whole().unwrap_or(0), n)),
        (v, _) => rat_raise("TypeError", format!("type {} doesn't define __round__ method", if v.type_name() == "ndarray" { "numpy.ndarray" } else { v.type_name() })),
    }
}

fn rat_np_named(named: &RatAny) -> Vec<(String, rat_numpy::V)> {
    match named {
        RatAny::Dict(d) => d.read().iter().map(|(k, v)| (k.rat_str(), rat_np_in(v))).collect(),
        _ => Vec::new(),
    }
}

fn rat_np_args(args: &RatAny) -> Vec<rat_numpy::V> {
    match args {
        RatAny::List(xs) => xs.read().iter().map(rat_np_in).collect(),
        args => rat_any_items(args).iter().map(rat_np_in).collect(),
    }
}

/// `f(*args, **named)`
fn rat_any_run(f: &RatAny, args: &RatAny, named: &RatAny) -> RatAny {
    if !f.is_python() {
        rat_raise("TypeError", format!("'{}' object is not callable", f.type_name()));
    }
    rat_np_out(rat_np_ok(rat_numpy::call(&rat_np_in(f), &rat_np_args(args), &rat_np_named(named))))
}

fn rat_any_method(v: &RatAny, name: &str, args: &RatAny, named: &RatAny) -> RatAny {
    if v.is_python() {
        return rat_np_out(rat_np_ok(rat_numpy::method(&rat_np_in(v), name, &rat_np_args(args), &rat_np_named(named))));
    }
    if matches!(v, RatAny::Object(_)) {
        rat_np_class_attr(v, name);
    }
    if rat_any_len(named) != 0 {
        rat_raise("TypeError", format!("`{}` of a {} whose type isn't known has no arguments with a name", name, v.type_name()));
    }
    let args = RatAny::Tuple(std::sync::Arc::new(rat_any_items(args)));
    rat_any_call(v, &RatAny::Str(name.to_string()), &args)
}

#[inline]
fn rat_np_number(v: &RatAny) -> Option<RatNum> {
    match v {
        RatAny::Num(x) => Some(*x),
        RatAny::Float(x) => Some(RatNum::float(rat_numpy::DT::F64, *x)),
        RatAny::Int(x) => Some(RatNum::int(rat_numpy::DT::I64, *x)),
        _ => None,
    }
}

#[inline(always)]
fn rat_any_op(sign: &str, a: &RatAny, b: &RatAny) -> RatAny {
    if matches!(a, RatAny::Num(_)) || matches!(b, RatAny::Num(_)) {
        if let (Some(x), Some(y)) = (rat_np_number(a), rat_np_number(b)) {
            if let Some(z) = rat_numpy::quick(sign, x, y) {
                return RatAny::Num(z);
            }
        }
    }
    rat_np_op(sign, a, b)
}

fn rat_np_op(sign: &str, a: &RatAny, b: &RatAny) -> RatAny {
    let is_compare = matches!(sign, "<=" | ">=" | "==" | "!=");
    let plain = if is_compare { sign } else { sign.strip_suffix('=').unwrap_or(sign) };
    let is_many = |v: &RatAny| matches!(v, RatAny::List(_) | RatAny::Tuple(_) | RatAny::Str(_));
    if plain == "*" && (is_many(a) && matches!(b, RatAny::Num(_)) || is_many(b) && matches!(a, RatAny::Num(_))) {
        let number = if is_many(a) { b } else { a };
        if number.whole().is_none() {
            rat_raise("TypeError", format!("can't multiply sequence by non-int of type 'numpy.{}'", number.type_name()));
        }
    }
    let is_times = |v: &RatAny| matches!(v, RatAny::Num(x) if x.dt.is_int());
    if plain == "*" && (is_many(a) && is_times(b) || is_times(a) && is_many(b)) {
        return rat_any_mul(a, b);
    }
    if a.is_python() || b.is_python() {
        if let ("==" | "!=", RatAny::Dict(_) | RatAny::Set(_) | RatAny::Bytes(_), _) | ("==" | "!=", _, RatAny::Dict(_) | RatAny::Set(_) | RatAny::Bytes(_)) = (sign, a, b) {
            return RatAny::Bool(sign == "!=");
        }
        // `a += b` changes the array `a` itself.
        if let (Some(RatNp(x @ rat_numpy::V::Arr(_))), true) = (a.object::<RatNp>(), sign != plain) {
            rat_np_ok(rat_numpy::op(sign, x, &rat_np_in(b)));
            return a.clone();
        }
        return rat_np_out(rat_np_ok(rat_numpy::op(plain, &rat_np_in(a), &rat_np_in(b))));
    }
    if matches!(a, RatAny::List(_) | RatAny::Dict(_) | RatAny::Set(_)) && sign != plain && sign != "+=" {
        rat_raise("TypeError", format!("`{}` for a {} needs a variable with its type", sign, a.type_name()));
    }
    match plain {
        "+" if sign == "+=" => return rat_any_iadd(a, b),
        "+" => return rat_any_add(a, b),
        "-" => return rat_any_sub(a, b),
        "*" => return rat_any_mul(a, b),
        "/" => return rat_any_div(a, b),
        "//" => return rat_any_floordiv(a, b),
        "%" => return rat_any_mod(a, b),
        "**" => return rat_any_pow(a, b),
        "==" => return RatAny::Bool(a == b),
        "!=" => return RatAny::Bool(a != b),
        "<" => return RatAny::Bool(rat_any_lt(a, b)),
        "<=" => return RatAny::Bool(a <= b),
        ">" => return RatAny::Bool(a > b),
        ">=" => return RatAny::Bool(a >= b),
        _ => {}
    }
    if let (RatAny::Set(x), RatAny::Set(y)) = (a, b) {
        let (x, y) = (x.read(), y.read());
        let set = |items: std::collections::BTreeSet<RatAny>| RatAny::Set(RatAnyCell::new(items));
        match plain {
            "&" => return set(x.intersection(&y).cloned().collect()),
            "|" => return set(x.union(&y).cloned().collect()),
            "^" => return set(x.symmetric_difference(&y).cloned().collect()),
            _ => {}
        }
    }
    if let (Some(x), Some(y)) = (a.whole(), b.whole()) {
        let both = matches!((a, b), (RatAny::Bool(_), RatAny::Bool(_)));
        let out = |n: i64| if both { RatAny::Bool(n != 0) } else { RatAny::Int(n) };
        match plain {
            "&" => return out(x & y),
            "|" => return out(x | y),
            "^" => return out(x ^ y),
            "<<" | ">>" if y < 0 => rat_raise("ValueError", "negative shift count".to_string()),
            "<<" if x == 0 => return RatAny::Int(0),
            "<<" => {
                let n = u32::try_from(y).ok().filter(|y| *y < 63).map(|y| i128::from(x) << y).and_then(|n| i64::try_from(n).ok());
                return RatAny::Int(rat_any_too_large(n));
            }
            ">>" => return RatAny::Int(x >> y.min(63)),
            _ => {}
        }
    }
    rat_any_wrong(plain, a, b)
}

fn rat_any_unary(sign: &str, a: &RatAny) -> RatAny {
    if a.is_python() {
        return rat_np_do(sign, &[a]);
    }
    match (sign, a) {
        ("pos", RatAny::Float(x)) => RatAny::Float(*x),
        ("pos", a) if a.whole().is_some() => RatAny::Int(a.whole().unwrap_or(0)),
        ("~", a) if a.whole().is_some() => RatAny::Int(!a.whole().unwrap_or(0)),
        (sign, a) => rat_raise("TypeError", format!("bad operand type for unary {}: '{}'", if sign == "pos" { "+" } else { sign }, a.type_name())),
    }
}
