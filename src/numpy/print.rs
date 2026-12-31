//! The text of arrays, which is the same as in NumPy.

use crate::*;
use std::sync::Mutex;

#[derive(Clone)]
pub struct Options { pub precision: usize, pub threshold: usize, pub edge: usize, pub width: usize, pub suppress: bool, pub mode: String }

pub static OPTIONS: Mutex<Options> = Mutex::new(Options { precision: 8, threshold: 1000, edge: 3, width: 75, suppress: false, mode: String::new() });

pub fn options() -> Options { OPTIONS.lock().unwrap_or_else(|e| e.into_inner()).clone() }

/// The digits of a number that isn't negative, and the power of ten of the first one: the fewest
/// digits that give the number again, or `most` digits after the first or after the point.
struct Digits { digits: Vec<u8>, exponent: i32 }

fn shortest(x: f64, dt: DT) -> Digits {
    let text = if dt == DT::F32 { format!("{:e}", x as f32) } else { format!("{:e}", x) };
    let (front, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    Digits { digits: front.bytes().filter(|b| *b != b'.').collect(), exponent: exponent.parse().unwrap_or(0) }
}

fn exact(x: f64, after_first: usize) -> Digits {
    let text = format!("{:.*e}", after_first, x);
    let (front, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    Digits { digits: front.bytes().filter(|b| *b != b'.').collect(), exponent: exponent.parse().unwrap_or(0) }
}

/// `x` without an exponent: at most `most` digits after the point, and at least `least`.
fn positional(x: f64, dt: DT, most: Option<usize>, unique: bool, least: usize, keep: bool) -> String {
    let a = x.abs();
    let mut text = if unique {
        let d = if a == 0.0 { Digits { digits: vec![b'0'], exponent: 0 } } else { shortest(a, dt) };
        let after = (d.digits.len() as i32 - 1 - d.exponent).max(0) as usize;
        match most {
            // Rounded from the exact value, not from the short one.
            Some(most) if after > most => format!("{:.*}", most, a),
            _ => {
                let mut s = String::new();
                if d.exponent < 0 { s.push('0') } else { (0..=d.exponent as usize).for_each(|i| s.push(d.digits.get(i).copied().unwrap_or(b'0') as char)) }
                s.push('.');
                (0..after).for_each(|i| {
                    let k = d.exponent + 1 + i as i32;
                    s.push(if k < 0 { '0' } else { d.digits.get(k as usize).copied().unwrap_or(b'0') as char });
                });
                s
            }
        }
    } else {
        format!("{:.*}", most.unwrap_or(0), a)
    };
    if !text.contains('.') { text.push('.'); }
    if !keep {
        while text.ends_with('0') { text.pop(); }
    }
    let after = text.len() - 1 - text.find('.').unwrap_or(0);
    text.extend(std::iter::repeat_n('0', least.saturating_sub(after)));
    if x.is_sign_negative() { format!("-{}", text) } else { text }
}

/// `x` with an exponent, as (part before the point, part after it, exponent).
fn scientific(x: f64, dt: DT, most: Option<usize>, unique: bool, keep: bool) -> (String, String, i32) {
    let a = x.abs();
    let mut d = if a == 0.0 { Digits { digits: vec![b'0'], exponent: 0 } } else if unique { shortest(a, dt) } else { exact(a, most.unwrap_or(0)) };
    if let Some(most) = most.filter(|m| d.digits.len() > m + 1) {
        d = exact(a, most);
    }
    let mut after = String::from_utf8_lossy(&d.digits[1..]).into_owned();
    if !keep {
        while after.ends_with('0') { after.pop(); }
    }
    (format!("{}{}", if x.is_sign_negative() { "-" } else { "" }, d.digits[0] as char), after, d.exponent)
}

fn exponent_text(e: i32, least: usize) -> String { format!("e{}{:0>w$}", if e < 0 { '-' } else { '+' }, e.abs(), w = least) }

/// How all items of one array of floats are written.
struct Floats { dt: DT, exp: Option<usize>, left: usize, right: usize, precision: Option<usize>, unique: bool, least: usize, keep: bool }

impl Floats {
    fn new(xs: &[f64], dt: DT, o: &Options) -> Floats {
        let finite: Vec<f64> = xs.iter().copied().filter(|x| x.is_finite()).collect();
        let sizes = finite.iter().map(|x| x.abs()).filter(|x| *x != 0.0);
        let (most, least) = sizes.fold((0.0, f64::INFINITY), |(a, b): (f64, f64), x| (a.max(x), b.min(x)));
        let limit = if dt == DT::F32 { 1e6 } else { 1e8 };
        let is_exp = most != 0.0 && (most >= limit || !o.suppress && (least < 0.0001 || most / least > 1000.0));
        let is_fixed = o.mode == "fixed";
        let precision = if o.mode == "unique" { None } else { Some(o.precision) };
        let mut f = Floats { dt, exp: None, left: 0, right: 0, precision, unique: !is_fixed, least: 0, keep: false };
        let widest = |all: &[String]| all.iter().map(|s| s.len()).max().unwrap_or(0);
        if finite.is_empty() {
            f.unique = true;
        } else if is_exp {
            let all: Vec<_> = finite.iter().map(|x| scientific(*x, dt, precision, !is_fixed, is_fixed)).collect();
            let size = all.iter().map(|p| p.2.abs().to_string().len().max(2)).max().unwrap_or(2);
            f.exp = Some(size);
            f.keep = true;
            f.least = all.iter().map(|p| p.1.len()).max().unwrap_or(0);
            f.precision = Some(f.least);
            f.left = all.iter().map(|p| p.0.len()).max().unwrap_or(0);
            f.right = size + 2 + f.least;
        } else {
            let all: Vec<String> = finite.iter().map(|x| positional(*x, dt, precision, !is_fixed, 0, is_fixed)).collect();
            let (front, back): (Vec<String>, Vec<String>) = all.iter().filter_map(|s| s.split_once('.')).map(|(a, b)| (a.to_string(), b.to_string())).unzip();
            (f.left, f.right) = (widest(&front), widest(&back));
            if is_fixed || o.mode == "maxprec_equal" {
                (f.precision, f.least, f.keep) = (Some(f.right), f.right, true);
            }
        }
        if finite.len() != xs.len() {
            let minus = xs.contains(&f64::NEG_INFINITY) as usize;
            f.left = f.left.max(3usize.saturating_sub(f.right + 1)).max((3 + minus).saturating_sub(f.right + 1));
        }
        f
    }
    fn text(&self, x: f64) -> String {
        if !x.is_finite() {
            let s = if x.is_nan() { "nan" } else if x < 0.0 { "-inf" } else { "inf" };
            return format!("{:>w$}", s, w = self.left + self.right + 1);
        }
        if let Some(size) = self.exp {
            let (front, mut after, e) = scientific(x, self.dt, self.precision, self.unique, true);
            after.extend(std::iter::repeat_n('0', self.least.saturating_sub(after.len())));
            return format!("{:>w$}.{}{}", front, after, exponent_text(e, size), w = self.left);
        }
        let s = positional(x, self.dt, self.precision, self.unique, self.least, self.keep);
        let (front, back) = s.split_once('.').unwrap_or((&s, ""));
        format!("{:>l$}.{:<r$}", front, back, l = self.left, r = self.right)
    }
}

/// The text of a float as `str` gives it.
pub fn scalar_text(x: Num) -> String {
    match x.dt {
        DT::Bool => if x.i() != 0 { "True" } else { "False" }.to_string(),
        dt if dt.is_float() => {
            let v = x.f();
            if v.is_nan() { return "nan".to_string(); }
            if v.is_infinite() { return if v > 0.0 { "inf" } else { "-inf" }.to_string(); }
            let a = v.abs();
            if a != 0.0 && !(1e-4..1e16).contains(&a) {
                let (front, after, e) = scientific(v, dt, None, true, false);
                let point = if after.is_empty() { "" } else { "." };
                return format!("{}{}{}{}", front, point, after, exponent_text(e, 2));
            }
            let mut s = positional(v, dt, None, true, 0, false);
            if s.ends_with('.') { s.push('0'); }
            s
        }
        _ => x.i().to_string(),
    }
}

pub fn dtype_repr(dt: DT) -> String { format!("dtype('{}')", dt.name()) }

/// The items at the edges only, if there are too many.
fn corners(a: &Arr, edge: usize, axis: usize) -> Arr {
    if axis == a.ndim() {
        return a.clone();
    }
    let n = a.shape[axis];
    let a = if n > 2 * edge {
        let at: Vec<i64> = (0..edge as i64).chain((n - edge) as i64..n as i64).collect();
        shape::take(a, &at, axis).unwrap_or_else(|_| a.clone())
    } else {
        a.clone()
    };
    corners(&a, edge, axis + 1)
}

pub fn quoted(s: &str) -> String {
    let q = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(q);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == q => { out.push('\\'); out.push(c) }
            c if (c as u32) < 32 || c as u32 == 127 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(q);
    out
}

struct Writer<'a> { a: &'a Arr, texts: Vec<String>, places: Vec<usize>, short: bool, separator: &'a str, edge: usize }

impl Writer<'_> {
    fn add(&self, s: &mut String, line: &mut String, word: &str, width: usize, indent: &str) {
        if line.chars().count() + word.chars().count() > width && line.chars().count() > indent.len() {
            s.push_str(line.trim_end());
            s.push('\n');
            *line = indent.to_string();
        }
        line.push_str(word);
    }
    /// `at` is the place of the part in the texts.
    fn write(&self, axis: usize, at: usize, indent: &str, width: usize) -> String {
        let left = self.a.ndim() - axis;
        if left == 0 {
            return self.texts[at].clone();
        }
        let n = self.a.shape[axis];
        let short = self.short && n > 2 * self.edge;
        // The texts have only the corners.
        let count = if short { 2 * self.edge } else { n };
        let deeper = format!("{} ", indent);
        let mut s = String::new();
        let item = |i: usize| self.write(axis + 1, at + i * self.places[axis], &deeper, width - 1);
        let bare = self.separator.trim_end();
        if left == 1 {
            let width = width - bare.len().max(1);
            let mut line = indent.to_string();
            for i in 0..count {
                if short && i == self.edge {
                    self.add(&mut s, &mut line, "...", width, indent);
                    line.push_str(self.separator);
                }
                self.add(&mut s, &mut line, &item(i), width, indent);
                if i + 1 < count { line.push_str(self.separator); }
            }
            s.push_str(&line);
        } else {
            let end = format!("{}{}", bare, "\n".repeat(left - 1));
            for i in 0..count {
                if short && i == self.edge {
                    s.push_str(&format!("{}...{}", indent, end));
                }
                s.push_str(indent);
                s.push_str(&item(i));
                if i + 1 < count { s.push_str(&end); }
            }
        }
        format!("[{}]", s.get(indent.len()..).unwrap_or(""))
    }
}

pub fn array_text(a: &Arr, separator: &str, prefix: &str, o: &Options) -> String {
    if a.size() == 0 {
        // NumPy writes the empty dimensions, too.
        return "[]".to_string();
    }
    let short = a.size() > o.threshold;
    let data = if short { corners(a, o.edge, 0) } else { a.clone() };
    let texts: Vec<String> = match a.dt {
        DT::Bool => data.vi().iter().map(|x| if *x != 0 { if a.ndim() == 0 { "True" } else { " True" } } else { "False" }.to_string()).collect(),
        DT::Str(_) => data.vs().iter().map(|s| quoted(s)).collect(),
        dt if dt.is_float() => {
            let xs = data.vf();
            let f = Floats::new(&xs, dt, o);
            xs.iter().map(|x| f.text(*x)).collect()
        }
        _ => {
            let all: Vec<String> = data.vi().iter().map(|x| x.to_string()).collect();
            let width = all.iter().map(|s| s.len()).max().unwrap_or(0);
            all.into_iter().map(|s| format!("{:>width$}", s)).collect()
        }
    };
    let places = strides_of(&data.shape).into_iter().map(|s| s as usize).collect();
    Writer { a, texts, places, short, separator, edge: o.edge }.write(0, 0, &" ".repeat(prefix.len() + 1), o.width)
}

fn array_repr(a: &Arr) -> String {
    let o = options();
    let text = array_text(a, ", ", "array(", &o);
    let mut more = Vec::new();
    if a.size() == 0 && a.shape != [0] || a.size() > o.threshold {
        more.push(format!("shape={}", shape_text(&a.shape)));
    }
    if !matches!(a.dt, DT::Bool | DT::I64 | DT::F64) || a.size() == 0 {
        more.push(match a.dt { DT::Str(_) => format!("dtype='{}'", a.dt.name()), dt => format!("dtype={}", dt.name()) });
    }
    if more.is_empty() {
        return format!("array({})", text);
    }
    let (text, more) = (format!("array({},", text), format!("{})", more.join(", ")));
    let last = text.len() - text.rfind('\n').map_or(0, |i| i + 1);
    let space = if last + more.len() + 1 > o.width { "\n      " } else { " " };
    format!("{}{}{}", text, space, more)
}

fn joined(vs: &[V]) -> String { vs.iter().map(repr).collect::<Vec<_>>().join(", ") }

pub fn repr(v: &V) -> String {
    match v {
        V::None => "None".to_string(),
        V::Bool(b) => scalar_text(Num::bool(*b)),
        V::Int(n) => n.to_string(),
        V::Float(x) => scalar_text(Num::float(DT::F64, *x)),
        V::Str(s) => quoted(s),
        V::Text(s) => format!("np.str_({})", quoted(s)),
        V::Tuple(vs) if vs.len() == 1 => format!("({},)", repr(&vs[0])),
        V::Tuple(vs) => format!("({})", joined(vs)),
        V::List(vs) => format!("[{}]", joined(vs)),
        V::Ints(xs) => format!("{:?}", xs),
        V::Floats(xs) => format!("[{}]", xs.iter().map(|x| scalar_text(Num::float(DT::F64, *x))).collect::<Vec<_>>().join(", ")),
        V::Num(x) if x.dt == DT::Bool => format!("np.{}_", scalar_text(*x)),
        V::Num(x) => format!("np.{}({})", x.dt.name(), scalar_text(*x)),
        V::Arr(a) => array_repr(a),
        V::DType(dt) => dtype_repr(*dt),
        V::Slice(s) => format!("slice({})", joined(&s[..])),
        V::Dots => "Ellipsis".to_string(),
        V::Name(n) => match (*n, DT::parse(n)) {
            ("numpy" | "numpy.linalg" | "numpy.random", _) => format!("<module '{}'>", n),
            (n, Some(_)) | (n @ ("ndarray" | "generic" | "number" | "integer" | "floating" | "signedinteger" | "unsignedinteger"), _) => format!("<class 'numpy.{}'>", n),
            (n, _) => format!("<function {}>", n),
        },
        V::Rng(r) => if r.lock().unwrap_or_else(|e| e.into_inner()).is_old() { "RandomState(MT19937)" } else { "Generator(PCG64)" }.to_string(),
        V::Named(name, names, vs) => {
            let all: Vec<String> = names.iter().zip(vs).map(|(n, v)| format!("{}={}", n, repr(v))).collect();
            format!("{}({})", name, all.join(", "))
        }
    }
}

pub fn text(v: &V) -> String {
    match v {
        V::Str(s) | V::Text(s) => s.clone(),
        V::Num(x) => scalar_text(*x),
        V::Arr(a) if a.ndim() == 0 => text(&a.at(a.offset)),
        V::Arr(a) => array_text(a, " ", "", &options()),
        V::DType(dt) => dt.name(),
        v => repr(v),
    }
}

/// What `format(v, spec)` is for a number: the plain value, for Rat's own formatting.
pub fn format_value(v: &V) -> Option<V> {
    match v {
        V::Num(x) => Some(x.item()),
        V::Text(s) => Some(V::Str(s.clone())),
        V::Arr(a) if a.ndim() == 0 => format_value(&a.at(a.offset)),
        _ => None,
    }
}
