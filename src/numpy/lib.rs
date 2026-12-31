//! Rat's own `numpy`: arrays without Python. Programs that import `numpy` are linked with it. It
//! knows nothing of the rest of Rat: `src/runtime/numpy.rs` gives it values and gets values.

mod call;
mod index;
mod linalg;
mod math;
mod ops;
mod print;
mod random;
mod reduce;
mod shape;
mod ziggurat;

pub use call::{as_kind, attr, call, class_name, known, method, op, quick, set_attr, truth, unary};
pub use print::{format_value, repr, text};
pub use random::Rng;

use std::borrow::Cow;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The kind of a Python exception, and its message.
#[derive(Debug)]
pub struct Error(pub &'static str, pub String);
pub type Res<T = V> = Result<T, Error>;

#[macro_export]
macro_rules! fail {
    ($kind:expr, $($t:tt)*) => { return Err($crate::Error($kind, format!($($t)*))) };
}

/// The type of the items of an array.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DT { Bool, I8, I16, I32, I64, U8, U16, U32, F32, F64, Str(u32) }

impl DT {
    pub fn name(self) -> String {
        match self {
            DT::Bool => "bool",
            DT::I8 => "int8",
            DT::I16 => "int16",
            DT::I32 => "int32",
            DT::I64 => "int64",
            DT::U8 => "uint8",
            DT::U16 => "uint16",
            DT::U32 => "uint32",
            DT::F32 => "float32",
            DT::F64 => "float64",
            DT::Str(n) => return format!("<U{}", n),
        }.to_string()
    }
    pub fn parse(name: &str) -> Option<DT> {
        Some(match name {
            "bool" | "bool_" | "?" => DT::Bool,
            "int8" | "byte" | "i1" | "b" => DT::I8,
            "int16" | "short" | "i2" | "h" => DT::I16,
            "int32" | "intc" | "i4" | "i" => DT::I32,
            "int64" | "int" | "int_" | "intp" | "long" | "longlong" | "i8" | "l" | "q" => DT::I64,
            "uint8" | "ubyte" | "u1" | "B" => DT::U8,
            "uint16" | "ushort" | "u2" | "H" => DT::U16,
            "uint32" | "uintc" | "u4" | "I" => DT::U32,
            "float32" | "single" | "f4" | "f" => DT::F32,
            "float64" | "double" | "float" | "f8" | "d" => DT::F64,
            "str" | "str_" | "U" => DT::Str(0),
            _ => return name.strip_prefix("<").and_then(|n| match n.strip_prefix('U') {
                Some(n) => n.parse().ok().map(DT::Str),
                None => DT::parse(n),
            }),
        })
    }
    #[inline(always)]
    pub fn is_int(self) -> bool { !matches!(self, DT::Bool | DT::F32 | DT::F64 | DT::Str(_)) }
    #[inline(always)]
    pub fn is_float(self) -> bool { matches!(self, DT::F32 | DT::F64) }
    pub fn is_str(self) -> bool { matches!(self, DT::Str(_)) }
    pub fn size(self) -> usize {
        match self {
            DT::Bool | DT::I8 | DT::U8 => 1,
            DT::I16 | DT::U16 => 2,
            DT::I32 | DT::U32 | DT::F32 => 4,
            DT::I64 | DT::F64 => 8,
            DT::Str(n) => 4 * n as usize,
        }
    }
    pub fn range(self) -> (i64, i64) {
        match self {
            DT::Bool => (0, 1),
            DT::I8 => (-128, 127),
            DT::I16 => (-32768, 32767),
            DT::I32 => (i32::MIN as i64, i32::MAX as i64),
            DT::U8 => (0, 255),
            DT::U16 => (0, 65535),
            DT::U32 => (0, u32::MAX as i64),
            _ => (i64::MIN, i64::MAX),
        }
    }
    /// `x` as it is after it was stored with this type.
    #[inline(always)]
    pub fn wrap(self, x: i64) -> i64 {
        match self {
            DT::Bool => (x != 0) as i64,
            DT::I8 => x as i8 as i64,
            DT::I16 => x as i16 as i64,
            DT::I32 => x as i32 as i64,
            DT::U8 => x as u8 as i64,
            DT::U16 => x as u16 as i64,
            DT::U32 => x as u32 as i64,
            _ => x,
        }
    }
    /// The type that can hold both.
    pub fn join(self, other: DT) -> Res<DT> {
        use DT::*;
        if self == other {
            return Ok(self);
        }
        Ok(match (self, other) {
            (Str(a), Str(b)) => Str(a.max(b)),
            (Str(_), _) | (_, Str(_)) => fail!("TypeError", "arrays of text and of numbers can't be used together"),
            (Bool, x) | (x, Bool) => x,
            (F64, _) | (_, F64) => F64,
            (F32, x) | (x, F32) => if x.size() <= 2 { F32 } else { F64 },
            (a, b) => {
                let signed = |d: DT| d.range().0 < 0;
                if signed(a) == signed(b) {
                    return Ok(if a.size() > b.size() { a } else { b });
                }
                let (s, u) = if signed(a) { (a, b) } else { (b, a) };
                if s.size() > u.size() { s } else { [I16, I32, I64][u.size().trailing_zeros() as usize] }
            }
        })
    }
}

/// One number out of an array, such as `np.int64(3)`.
#[derive(Clone, Copy)]
pub struct Num { pub dt: DT, bits: u64 }

impl Num {
    #[inline(always)]
    pub fn int(dt: DT, x: i64) -> Num { Num { dt, bits: x as u64 } }
    #[inline(always)]
    pub fn float(dt: DT, x: f64) -> Num { Num { dt, bits: x.to_bits() } }
    #[inline(always)]
    pub fn bool(x: bool) -> Num { Num::int(DT::Bool, x as i64) }
    #[inline(always)]
    pub fn f(self) -> f64 { if self.dt.is_float() { f64::from_bits(self.bits) } else { self.bits as i64 as f64 } }
    #[inline(always)]
    pub fn i(self) -> i64 { if self.dt.is_float() { f64::from_bits(self.bits) as i64 } else { self.bits as i64 } }
    /// The float in here, if the type is `float64`.
    pub fn as_float(&self) -> Option<&f64> {
        // SAFETY: both have 64 bits, and any of them make a float.
        (self.dt == DT::F64).then(|| unsafe { &*(&self.bits as *const u64 as *const f64) })
    }
    /// The plain Python value.
    pub fn item(self) -> V {
        match self.dt {
            DT::Bool => V::Bool(self.bits != 0),
            d if d.is_float() => V::Float(self.f()),
            _ => V::Int(self.i()),
        }
    }
}

pub enum Data { I(Vec<i64>), F(Vec<f64>), S(Vec<String>) }

impl Data {
    pub fn zeros(dt: DT, n: usize) -> Data {
        match dt {
            DT::F32 | DT::F64 => Data::F(vec![0.0; n]),
            DT::Str(_) => Data::S(vec![String::new(); n]),
            _ => Data::I(vec![0; n]),
        }
    }
}

pub struct Inner {
    pub buf: Arc<RwLock<Data>>,
    pub dt: DT,
    pub shape: Vec<usize>,
    /// How far apart neighbours are in each direction, in items.
    pub strides: Vec<isize>,
    pub offset: isize,
    pub is_view: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Nobody else has these numbers.
        if let Some(Data::F(xs)) = Arc::get_mut(&mut self.buf).and_then(|b| b.get_mut().ok()) {
            if xs.capacity() >= POOLED { give_back(std::mem::take(xs)); }
        }
    }
}

/// From this size on, the memory of an array that is gone serves for the next one: getting new
/// memory from the system takes longer than the calculation.
const POOLED: usize = 8192;
/// How many numbers are kept for that at most.
const KEPT: usize = 8 << 20;

std::thread_local! {
    static POOL: std::cell::RefCell<Vec<Vec<f64>>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn give_back(mut xs: Vec<f64>) {
    let _ = POOL.try_with(|pool| {
        let mut pool = pool.borrow_mut();
        xs.clear();
        pool.push(xs);
        while pool.len() > 4 || pool.iter().map(|x| x.capacity()).sum::<usize>() > KEPT { pool.remove(0); }
    });
}

/// An empty list with room for `n` numbers.
pub fn room(n: usize) -> Vec<f64> {
    let found = if n < POOLED { None } else {
        POOL.try_with(|pool| {
            let mut pool = pool.borrow_mut();
            let at = pool.iter().rposition(|x| x.capacity() >= n && x.capacity() <= 2 * n)?;
            Some(pool.remove(at))
        }).ok().flatten()
    };
    found.unwrap_or_else(|| Vec::with_capacity(n))
}

/// An array. Copies are other names for the same one.
#[derive(Clone)]
pub struct Arr(pub Arc<Inner>);

impl std::ops::Deref for Arr {
    type Target = Inner;
    fn deref(&self) -> &Inner { &self.0 }
}

/// A value that goes in or comes out.
#[derive(Clone)]
pub enum V {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Tuple(Vec<V>),
    List(Vec<V>),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
    Num(Num),
    /// One text out of an array.
    Text(String),
    Arr(Arr),
    DType(DT),
    Slice(Box<[V; 3]>),
    Dots,
    /// Something in the module: a function, a type, or a module in it.
    Name(&'static str),
    Rng(Arc<std::sync::Mutex<Rng>>),
    /// A tuple whose items have names: the name, those of the items, and the items.
    Named(&'static str, &'static [&'static str], Vec<V>),
}

pub fn strides_of(shape: &[usize]) -> Vec<isize> {
    let mut out = vec![1isize; shape.len()];
    for i in (0..shape.len().saturating_sub(1)).rev() {
        out[i] = out[i + 1] * shape[i + 1].max(1) as isize;
    }
    out
}

pub fn shape_text(shape: &[usize]) -> String {
    match shape {
        [one] => format!("({},)", one),
        _ => format!("({})", shape.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(", ")),
    }
}

/// A count of items that fits in memory.
pub fn count(shape: &[usize]) -> Res<usize> {
    match shape.iter().try_fold(1usize, |n, s| n.checked_mul(*s)).filter(|n| *n < 1 << 40) {
        Some(n) => Ok(n),
        None => fail!("MemoryError", "Unable to allocate an array with shape {}", shape_text(shape)),
    }
}

impl Arr {
    pub fn new(data: Data, dt: DT, shape: Vec<usize>) -> Arr {
        let strides = strides_of(&shape);
        Arr(Arc::new(Inner { buf: Arc::new(RwLock::new(data)), dt, shape, strides, offset: 0, is_view: false }))
    }
    pub fn floats(xs: Vec<f64>, dt: DT, shape: Vec<usize>) -> Arr { Arr::new(Data::F(xs), dt, shape) }
    pub fn ints(xs: Vec<i64>, dt: DT, shape: Vec<usize>) -> Arr { Arr::new(Data::I(xs), dt, shape) }
    pub fn list_f(xs: Vec<f64>) -> Arr { let n = xs.len(); Arr::floats(xs, DT::F64, vec![n]) }
    pub fn list_i(xs: Vec<i64>) -> Arr { let n = xs.len(); Arr::ints(xs, DT::I64, vec![n]) }
    pub fn texts(xs: Vec<String>, shape: Vec<usize>) -> Arr {
        let width = xs.iter().map(|s| s.chars().count()).max().unwrap_or(0).max(1) as u32;
        Arr::new(Data::S(xs), DT::Str(width), shape)
    }
    pub fn num(x: Num) -> Arr {
        if x.dt.is_float() { Arr::floats(vec![x.f()], x.dt, vec![]) } else { Arr::ints(vec![x.i()], x.dt, vec![]) }
    }
    pub fn view(&self, shape: Vec<usize>, strides: Vec<isize>, offset: isize) -> Arr {
        Arr(Arc::new(Inner { buf: self.buf.clone(), dt: self.dt, shape, strides, offset, is_view: true }))
    }
    pub fn size(&self) -> usize { self.shape.iter().product() }
    pub fn ndim(&self) -> usize { self.shape.len() }
    pub fn read(&self) -> RwLockReadGuard<'_, Data> { self.buf.read().unwrap_or_else(|e| e.into_inner()) }
    pub fn write(&self) -> RwLockWriteGuard<'_, Data> { self.buf.write().unwrap_or_else(|e| e.into_inner()) }
    pub fn is_contiguous(&self) -> bool {
        let mut want = 1isize;
        for (n, s) in self.shape.iter().zip(&self.strides).rev() {
            if *n != 1 && *s != want {
                return self.size() == 0;
            }
            want *= *n as isize;
        }
        true
    }
    /// Calls `f` with the place of the first item, the step and the length of each innermost row.
    pub fn rows(&self, mut f: impl FnMut(isize, isize, usize)) {
        if self.size() == 0 {
            return;
        }
        let d = self.ndim();
        if d == 0 {
            return f(self.offset, 1, 1);
        }
        if self.is_contiguous() {
            return f(self.offset, 1, self.size());
        }
        let (n, step) = (self.shape[d - 1], self.strides[d - 1]);
        let (mut at, mut place) = (vec![0usize; d - 1], self.offset);
        loop {
            f(place, step, n);
            let mut k = d - 1;
            loop {
                if k == 0 {
                    return;
                }
                k -= 1;
                at[k] += 1;
                place += self.strides[k];
                if at[k] < self.shape[k] {
                    break;
                }
                place -= self.strides[k] * at[k] as isize;
                at[k] = 0;
            }
        }
    }
    /// The places of all items, in order.
    pub fn places(&self) -> Vec<isize> {
        let mut out = Vec::with_capacity(self.size());
        self.rows(|at, step, n| out.extend((0..n as isize).map(|i| at + i * step)));
        out
    }
    fn gather<T: Clone, U>(&self, xs: &[T], f: impl Fn(&T) -> U) -> Vec<U> {
        let mut out = Vec::with_capacity(self.size());
        self.rows(|at, step, n| {
            if step == 1 {
                out.extend(xs[at as usize..at as usize + n].iter().map(&f));
            } else {
                out.extend((0..n as isize).map(|i| f(&xs[(at + i * step) as usize])));
            }
        });
        out
    }
    /// All items as floats, in order. `d` is what `read` gives.
    pub fn f_in<'d>(&self, d: &'d Data) -> Cow<'d, [f64]> {
        match d {
            Data::F(xs) if self.is_contiguous() => {
                let at = if self.size() == 0 { 0 } else { self.offset as usize };
                Cow::Borrowed(&xs[at..at + self.size()])
            }
            Data::F(xs) => Cow::Owned(self.gather(xs, |x| *x)),
            Data::I(xs) => Cow::Owned(self.gather(xs, |x| *x as f64)),
            Data::S(_) => Cow::Owned(Vec::new()),
        }
    }
    pub fn i_in<'d>(&self, d: &'d Data) -> Cow<'d, [i64]> {
        match d {
            Data::I(xs) if self.is_contiguous() => {
                let at = if self.size() == 0 { 0 } else { self.offset as usize };
                Cow::Borrowed(&xs[at..at + self.size()])
            }
            Data::I(xs) => Cow::Owned(self.gather(xs, |x| *x)),
            Data::F(xs) => Cow::Owned(self.gather(xs, |x| *x as i64)),
            Data::S(_) => Cow::Owned(Vec::new()),
        }
    }
    pub fn vf(&self) -> Vec<f64> { self.f_in(&self.read()).into_owned() }
    pub fn vi(&self) -> Vec<i64> { self.i_in(&self.read()).into_owned() }
    pub fn vs(&self) -> Vec<String> {
        match &*self.read() {
            Data::S(xs) => self.gather(xs, |x| x.clone()),
            _ => Vec::new(),
        }
    }
    pub fn copy(&self) -> Arr { self.cast(self.dt) }
    /// A new array with the same items as `dt`.
    pub fn cast(&self, dt: DT) -> Arr {
        let shape = self.shape.clone();
        if let DT::Str(width) = dt {
            if self.dt.is_str() {
                let xs = self.vs().into_iter().map(|s| if width == 0 { s } else { s.chars().take(width as usize).collect() }).collect();
                let new = Arr::texts(xs, shape);
                return if width == 0 { new } else { new.with_type(dt) };
            }
            let xs = match self.dt.is_float() {
                true => self.vf().into_iter().map(|x| print::scalar_text(Num::float(self.dt, x))).collect(),
                false => self.vi().into_iter().map(|x| print::scalar_text(Num::int(self.dt, x))).collect(),
            };
            // NumPy makes room for the longest number.
            let least = match self.dt { DT::Bool => 5, DT::I64 => 21, DT::I32 => 11, DT::F64 | DT::F32 => 32, _ => 6 };
            return Arr::texts(xs, shape).with_type(DT::Str(least));
        }
        let d = self.read();
        match (dt.is_float(), &*d) {
            (true, _) => {
                let mut xs = self.f_in(&d).into_owned();
                if dt == DT::F32 && self.dt != DT::F32 {
                    xs.iter_mut().for_each(|x| *x = *x as f32 as f64);
                }
                Arr::floats(xs, dt, shape)
            }
            (false, Data::F(_)) => {
                let xs = self.f_in(&d);
                Arr::ints(xs.iter().map(|x| float_to_int(*x, dt)).collect(), dt, shape)
            }
            _ => {
                let mut xs = self.i_in(&d).into_owned();
                if dt != self.dt && dt != DT::I64 {
                    xs.iter_mut().for_each(|x| *x = dt.wrap(*x));
                }
                Arr::ints(xs, dt, shape)
            }
        }
    }
    /// The same data under another type that is stored in the same way.
    pub fn with_type(&self, dt: DT) -> Arr {
        Arr(Arc::new(Inner {
            buf: self.buf.clone(), dt, shape: self.shape.clone(), strides: self.strides.clone(), offset: self.offset, is_view: self.is_view,
        }))
    }
    pub fn to(&self, dt: DT) -> Arr { if self.dt == dt { self.clone() } else { self.cast(dt) } }
    pub fn at(&self, place: isize) -> V {
        match &*self.read() {
            Data::F(xs) => V::Num(Num::float(self.dt, xs[place as usize])),
            Data::I(xs) => V::Num(Num::int(self.dt, xs[place as usize])),
            Data::S(xs) => V::Text(xs[place as usize].clone()),
        }
    }
    /// The array, or its item if it has no dimensions.
    pub fn out(self) -> V { if self.shape.is_empty() { self.at(self.offset) } else { V::Arr(self) } }
    /// A view with this shape, where dimensions of 1 are repeated.
    pub fn broadcast(&self, shape: &[usize]) -> Res<Arr> {
        if self.shape == shape {
            return Ok(self.clone());
        }
        let more = shape.len().checked_sub(self.ndim());
        let fits = more.is_some_and(|m| self.shape.iter().zip(&shape[m..]).all(|(a, b)| a == b || *a == 1));
        let Some(more) = more.filter(|_| fits) else {
            fail!("ValueError", "could not broadcast input array from shape {} into shape {}", shape_text(&self.shape).replace(' ', ""), shape_text(shape).replace(' ', ""))
        };
        let strides = (0..shape.len()).map(|i| match i.checked_sub(more) {
            Some(j) if self.shape[j] == shape[i] => self.strides[j],
            _ => 0,
        }).collect();
        Ok(self.view(shape.to_vec(), strides, self.offset))
    }
    pub fn scalar(&self) -> Option<V> { (self.size() == 1).then(|| self.at(self.offset)) }
    pub fn axis(&self, axis: i64) -> Res<usize> { axis_in(axis, self.ndim()) }
    /// Puts the items of `from`, which has the same shape or can be repeated, into this array.
    pub fn assign(&self, from: &Arr) -> Res<()> {
        // `a[...] = b` drops extra dimensions of 1 in front.
        let mut from = from.clone();
        while from.ndim() > self.ndim() && from.shape[0] == 1 {
            from = from.view(from.shape[1..].to_vec(), from.strides[1..].to_vec(), from.offset);
        }
        let from = if from.size() == 1 && from.ndim() <= self.ndim() { from } else { from.broadcast(&self.shape)? };
        self.put_all(&from)
    }
    fn put_all(&self, from: &Arr) -> Res<()> {
        if self.dt.is_str() != from.dt.is_str() {
            if self.dt.is_str() {
                return self.put_all(&from.cast(DT::Str(0)));
            }
            fail!("ValueError", "a text can't be put into an array of numbers");
        }
        // Read first: both can be views of one array.
        if self.dt.is_float() {
            let mut xs = from.vf();
            if self.dt == DT::F32 { xs.iter_mut().for_each(|x| *x = *x as f32 as f64); }
            if let Data::F(d) = &mut *self.write() { self.scatter(d, &xs) }
        } else if let DT::Str(width) = self.dt {
            let xs: Vec<String> = from.vs().into_iter().map(|s| s.chars().take(width as usize).collect()).collect();
            if let Data::S(d) = &mut *self.write() { self.scatter(d, &xs) }
        } else {
            let xs = match from.dt.is_float() {
                true => from.vf().into_iter().map(|x| float_to_int(x, self.dt)).collect(),
                false => { let mut xs = from.vi(); if self.dt != from.dt { xs.iter_mut().for_each(|x| *x = self.dt.wrap(*x)); } xs }
            };
            if let Data::I(d) = &mut *self.write() { self.scatter(d, &xs) }
        }
        Ok(())
    }
    fn scatter<T: Clone>(&self, d: &mut [T], xs: &[T]) {
        let mut k = 0;
        self.rows(|at, step, n| {
            if xs.len() == 1 {
                (0..n as isize).for_each(|i| d[(at + i * step) as usize] = xs[0].clone());
            } else if step == 1 {
                d[at as usize..at as usize + n].clone_from_slice(&xs[k..k + n]);
            } else {
                (0..n).for_each(|i| d[(at + i as isize * step) as usize] = xs[k + i].clone());
            }
            k += n;
        });
    }
}

pub fn float_to_int(x: f64, dt: DT) -> i64 {
    match dt {
        DT::Bool => (x != 0.0) as i64,
        // As on the processors of Macs: numbers that are too large become the nearest one.
        DT::I64 => x as i64,
        DT::I32 => x as i32 as i64,
        DT::U32 => x as u32 as i64,
        _ => dt.wrap(x as i32 as i64),
    }
}

pub fn axis_in(axis: i64, ndim: usize) -> Res<usize> {
    let at = if axis < 0 { axis + ndim as i64 } else { axis };
    if at < 0 || at >= ndim as i64 {
        fail!("ValueError", "axis {} is out of bounds for array of dimension {}", axis, ndim);
    }
    Ok(at as usize)
}

/// Reads two arrays at once. All readers take the locks in the same order, so none waits forever.
pub fn read_two<R>(a: &Arr, b: &Arr, f: impl FnOnce(&Data, &Data) -> R) -> R {
    let (pa, pb) = (Arc::as_ptr(&a.buf) as usize, Arc::as_ptr(&b.buf) as usize);
    if pa == pb {
        let d = a.read();
        f(&d, &d)
    } else if pa < pb {
        let x = a.read();
        let y = b.read();
        f(&x, &y)
    } else {
        let y = b.read();
        let x = a.read();
        f(&x, &y)
    }
}

/// The shape of what comes out of arrays with these shapes.
pub fn common_shape(shapes: &[&[usize]]) -> Res<Vec<usize>> {
    let d = shapes.iter().map(|s| s.len()).max().unwrap_or(0);
    let mut out = vec![1; d];
    for s in shapes {
        for (i, n) in s.iter().enumerate() {
            let o = &mut out[d - s.len() + i];
            if *o == 1 {
                *o = *n;
            } else if *n != 1 && *n != *o {
                let all: Vec<String> = shapes.iter().map(|s| shape_text(s).replace(' ', "")).collect();
                fail!("ValueError", "operands could not be broadcast together with shapes {} ", all.join(" "));
            }
        }
    }
    Ok(out)
}

/// Makes an array of nested lists. `want` is the type that the program asks for.
pub fn array(v: &V, want: Option<DT>) -> Res<Arr> {
    let plain = |a: Arr| match want { Some(dt) if dt != a.dt => a.cast(dt), _ => a };
    Ok(match v {
        V::Arr(a) => plain(a.clone()),
        V::Num(x) => plain(Arr::num(*x)),
        V::Bool(x) => plain(Arr::num(Num::bool(*x))),
        V::Int(x) => match want {
            Some(dt) if dt.is_int() => Arr::ints(vec![int_in(*x, dt)?], dt, vec![]),
            _ => plain(Arr::num(Num::int(DT::I64, *x))),
        },
        V::Float(x) => plain(Arr::num(Num::float(DT::F64, *x))),
        V::Str(s) | V::Text(s) => {
            let a = Arr::texts(vec![s.clone()], vec![]);
            match want {
                Some(dt) if !dt.is_str() => parse_texts(&a, dt)?,
                _ => plain(a),
            }
        }
        V::Ints(xs) => match want {
            Some(dt) if dt.is_int() && dt != DT::I64 => {
                Arr::ints(xs.iter().map(|x| int_in(*x, dt)).collect::<Res<_>>()?, dt, vec![xs.len()])
            }
            _ => plain(Arr::list_i(xs.clone())),
        },
        V::Floats(xs) => plain(Arr::list_f(xs.clone())),
        V::List(xs) | V::Tuple(xs) | V::Named(_, _, xs) => {
            if xs.is_empty() {
                return Ok(Arr::new(Data::zeros(want.unwrap_or(DT::F64), 0), want.unwrap_or(DT::F64), vec![0]));
            }
            let parts = xs.iter().map(|x| array(x, want)).collect::<Res<Vec<Arr>>>()?;
            if parts.iter().any(|p| p.shape != parts[0].shape) {
                fail!("ValueError", "setting an array element with a sequence. The requested array has an inhomogeneous shape after 1 dimensions. The detected shape was ({},) + inhomogeneous part.", parts.len());
            }
            let has_text = parts.iter().any(|p| p.dt.is_str());
            let parts: Vec<Arr> = match has_text && parts.iter().any(|p| !p.dt.is_str()) {
                true => parts.iter().map(|p| p.cast(DT::Str(0))).collect(),
                false => parts,
            };
            let mut shape = vec![parts.len()];
            shape.extend(&parts[0].shape);
            let mut dt = parts[0].dt;
            for p in &parts[1..] {
                dt = dt.join(p.dt)?;
            }
            shape::join(&parts, dt, shape)
        }
        V::None => fail!("TypeError", "Rat's own numpy has no arrays with None in them"),
        other => fail!("TypeError", "Rat's own numpy can't make an array of a '{}'", class_name(other)),
    })
}

pub fn int_in(x: i64, dt: DT) -> Res<i64> {
    let (least, most) = dt.range();
    if x < least || x > most {
        fail!("OverflowError", "Python integer {} out of bounds for {}", x, dt.name());
    }
    Ok(x)
}

/// The numbers in an array of texts.
pub fn parse_texts(a: &Arr, dt: DT) -> Res<Arr> {
    let xs = a.vs();
    if dt.is_float() {
        let xs = xs.iter().map(|s| match s.trim().replace('_', "").parse::<f64>() {
            Ok(x) => Ok(if dt == DT::F32 { x as f32 as f64 } else { x }),
            Err(_) => fail!("ValueError", "could not convert string to float: '{}'", s),
        }).collect::<Res<_>>()?;
        return Ok(Arr::floats(xs, dt, a.shape.clone()));
    }
    let xs = xs.iter().map(|s| match s.trim().replace('_', "").parse::<i64>() {
        Ok(x) => int_in(x, dt),
        Err(_) => fail!("ValueError", "invalid literal for int() with base 10: '{}'", s),
    }).collect::<Res<_>>()?;
    Ok(Arr::ints(xs, dt, a.shape.clone()))
}

/// Tells once on the error output about a result such as `inf`.
pub fn warn(message: String) {
    if call::MUTED.load(std::sync::atomic::Ordering::Relaxed) > 0 {
        return;
    }
    static TOLD: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if !told.contains(&message) {
        eprintln!("RuntimeWarning: {}", message);
        told.push(message);
    }
}
