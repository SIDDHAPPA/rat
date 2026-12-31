
/// A value of any type. Lists, dicts and sets are shared, as in Python: a change through one name
/// is seen through all.
enum RatAny {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(RatBytes),
    Tuple(std::sync::Arc<Vec<RatAny>>),
    List(RatAnyCell<Vec<RatAny>>),
    Dict(RatAnyCell<RatDict<RatAny, RatAny>>),
    Set(RatAnyCell<std::collections::BTreeSet<RatAny>>),
    Object(std::sync::Arc<dyn RatAnyObject>),
    /// A number out of an array of Rat's own `numpy`, such as `np.int64(3)`.
    Num(RatNum),
}

impl Clone for RatAny {
    fn clone(&self) -> Self {
        if RAT_ANY_DEEPCOPY && RAT_ANY_COPIED.with(|c| c.borrow().is_some()) {
            return self.deep_clone();
        }
        match self {
            RatAny::None => RatAny::None,
            RatAny::Bool(x) => RatAny::Bool(*x),
            RatAny::Int(x) => RatAny::Int(*x),
            RatAny::Float(x) => RatAny::Float(*x),
            RatAny::Str(x) => RatAny::Str(x.clone()),
            RatAny::Bytes(x) => RatAny::Bytes(x.clone()),
            RatAny::Tuple(x) => RatAny::Tuple(x.clone()),
            RatAny::List(x) => RatAny::List(x.clone()),
            RatAny::Dict(x) => RatAny::Dict(x.clone()),
            RatAny::Set(x) => RatAny::Set(x.clone()),
            RatAny::Object(x) => RatAny::Object(x.clone()),
            RatAny::Num(x) => RatAny::Num(*x),
        }
    }
}

std::thread_local! {
    /// During `copy.deepcopy`: the copies of the values that are copied already.
    static RAT_ANY_COPIED: std::cell::RefCell<Option<std::collections::HashMap<usize, RatAny>>> = const { std::cell::RefCell::new(None) };
}

/// `copy.deepcopy(x)`: runs `copy` so that what is in a `RatAny` is copied too.
fn rat_any_deepcopy<T>(copy: impl FnOnce() -> T) -> T {
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            let copies = RAT_ANY_COPIED.with(|c| c.borrow_mut().take());
            drop(copies);
        }
    }
    RAT_ANY_COPIED.with(|c| *c.borrow_mut() = Some(Default::default()));
    let _done = Done;
    copy()
}

impl RatAny {
    #[inline(never)]
    fn deep_clone(&self) -> RatAny {
        rat_stack_check();
        fn address<T: ?Sized>(x: &std::sync::Arc<T>) -> usize {
            std::sync::Arc::as_ptr(x) as *const () as usize
        }
        let own = match self {
            RatAny::List(x) => address(&x.0),
            RatAny::Dict(x) => address(&x.0),
            RatAny::Set(x) => address(&x.0),
            RatAny::Object(x) => address(x),
            RatAny::Tuple(x) => return RatAny::Tuple(std::sync::Arc::new(x.to_vec())),
            RatAny::None => return RatAny::None,
            RatAny::Bool(x) => return RatAny::Bool(*x),
            RatAny::Int(x) => return RatAny::Int(*x),
            RatAny::Float(x) => return RatAny::Float(*x),
            RatAny::Str(x) => return RatAny::Str(x.clone()),
            RatAny::Bytes(x) => return RatAny::Bytes(x.clone()),
            RatAny::Num(x) => return RatAny::Num(*x),
        };
        // Another name for the same value. The copies are looked at without a normal `clone`.
        let known = RAT_ANY_COPIED.with(|c| {
            c.borrow().as_ref().and_then(|m| m.get(&own)).map(|v| v.same_value())
        });
        if let Some(copy) = known {
            return copy;
        }
        let keep = |copy: &RatAny| {
            RAT_ANY_COPIED.with(|c| c.borrow_mut().as_mut().map(|m| m.insert(own, copy.same_value())));
        };
        match self {
            RatAny::List(x) => {
                let new = RatAnyCell::new(Vec::new());
                keep(&RatAny::List(new.clone()));
                let items = x.read().clone();
                *new.write() = items;
                RatAny::List(new)
            }
            RatAny::Dict(x) => {
                let new = RatAnyCell::new(RatDict::default());
                keep(&RatAny::Dict(new.clone()));
                let items = x.read().clone();
                *new.write() = items;
                RatAny::Dict(new)
            }
            RatAny::Set(x) => {
                let new = RatAny::Set(RatAnyCell::new(x.read().clone()));
                keep(&new);
                new
            }
            RatAny::Object(x) => {
                let new = RatAny::Object(x.copied());
                keep(&new);
                new
            }
            _ => RatAny::None,
        }
    }

    /// The same list, dict, set or object under another name.
    fn same_value(&self) -> RatAny {
        match self {
            RatAny::List(x) => RatAny::List(x.clone()),
            RatAny::Dict(x) => RatAny::Dict(x.clone()),
            RatAny::Set(x) => RatAny::Set(x.clone()),
            RatAny::Object(x) => RatAny::Object(x.clone()),
            _ => RatAny::None,
        }
    }
}

struct RatAnyCell<T>(std::sync::Arc<std::sync::RwLock<T>>);

impl<T> Clone for RatAnyCell<T> {
    fn clone(&self) -> Self {
        RatAnyCell(self.0.clone())
    }
}

impl<T> RatAnyCell<T> {
    fn new(value: T) -> Self {
        RatAnyCell(std::sync::Arc::new(std::sync::RwLock::new(value)))
    }
    fn read(&self) -> std::sync::RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, T> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }
    fn is(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// An object of a class or enum of the program.
trait RatAnyObject: Send + Sync {
    fn object(&self) -> *mut ();
    fn id(&self) -> std::any::TypeId;
    fn class(&self) -> &'static str;
    fn is_a(&self, name: &str) -> bool;
    fn repr(&self) -> String;
    fn text(&self) -> String;
    fn same(&self, other: &RatAny) -> bool;
    fn truth(&self) -> bool;
    fn copied(&self) -> std::sync::Arc<dyn RatAnyObject>;
}

struct RatAnyHeld<T>(std::cell::UnsafeCell<T>);
// SAFETY: programs with threads have no objects that count their users without a lock.
unsafe impl<T> Send for RatAnyHeld<T> {}
unsafe impl<T> Sync for RatAnyHeld<T> {}

/// What the program says about each class that a `RatAny` can hold.
trait RatAnyClass: RatShow + Clone + 'static {
    fn class(&self) -> &'static str;
    fn is_a(&self, name: &str) -> bool;
    fn same(&self, other: &Self) -> bool;
    fn truth(&self) -> bool;
}

impl<T: RatAnyClass> RatAnyObject for RatAnyHeld<T> {
    fn object(&self) -> *mut () {
        self.0.get() as *mut ()
    }
    fn id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<T>()
    }
    fn class(&self) -> &'static str {
        unsafe { &*self.0.get() }.class()
    }
    fn is_a(&self, name: &str) -> bool {
        unsafe { &*self.0.get() }.is_a(name)
    }
    fn repr(&self) -> String {
        unsafe { &*self.0.get() }.rat_repr()
    }
    fn text(&self) -> String {
        unsafe { &*self.0.get() }.rat_str()
    }
    fn truth(&self) -> bool {
        unsafe { &*self.0.get() }.truth()
    }
    fn copied(&self) -> std::sync::Arc<dyn RatAnyObject> {
        let copy = unsafe { &*self.0.get() }.clone();
        std::sync::Arc::new(RatAnyHeld(std::cell::UnsafeCell::new(copy)))
    }
    fn same(&self, other: &RatAny) -> bool {
        other.object::<T>().is_some_and(|o| unsafe { &*self.0.get() }.same(o))
    }
}

/// A type whose values can become a `RatAny` and come out of one again.
trait RatAnyValue: Sized {
    fn into_any(self) -> RatAny;
    /// The value, or nothing if it has another type.
    fn from_any(v: &RatAny) -> Option<Self>;
}

fn rat_any<T: RatAnyValue>(v: T) -> RatAny {
    v.into_any()
}

/// The value of `v` where the program says that it has the type `wanted`.
fn rat_any_to<T: RatAnyValue>(v: &RatAny, wanted: &str) -> T {
    match T::from_any(v) {
        Some(x) => x,
        None => rat_raise("TypeError", format!("expected {}, got {}", wanted, v.shape())),
    }
}

#[inline]
fn rat_any_as_int(v: &RatAny) -> i64 { if let RatAny::Int(n) = v { *n } else { rat_any_to(v, "int") } }
#[inline]
fn rat_any_as_float(v: &RatAny) -> f64 { if let RatAny::Float(x) = v { *x } else { rat_any_to(v, "float") } }
fn rat_any_as_str(v: &RatAny) -> String { rat_any_to(v, "str") }
fn rat_any_as_bool(v: &RatAny) -> bool { rat_any_to(v, "bool") }

/// The value of a Python object where the program says that it has the type `kind`.
fn rat_any_plain<T: RatAnyValue>(v: &RatAny, kind: &str) -> Option<T> {
    if !rat_any_is_python(v) {
        return None;
    }
    T::from_any(&rat_python_as(v, kind)?)
}

fn rat_any_is_python(v: &RatAny) -> bool {
    RAT_PYTHON && v.is_python()
}

impl RatAnyValue for RatAny {
    fn into_any(self) -> RatAny { self }
    fn from_any(v: &RatAny) -> Option<Self> { Some(v.clone()) }
}
impl RatAnyValue for () {
    fn into_any(self) -> RatAny { RatAny::None }
    fn from_any(v: &RatAny) -> Option<Self> { matches!(v, RatAny::None).then_some(()) }
}
impl RatAnyValue for bool {
    fn into_any(self) -> RatAny { RatAny::Bool(self) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::Bool(b) = v { Some(*b) } else { rat_any_plain(v, "bool") } }
}
impl RatAnyValue for i64 {
    fn into_any(self) -> RatAny { RatAny::Int(self) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::Int(n) = v { Some(*n) } else { rat_any_plain(v, "int") } }
}
impl RatAnyValue for f64 {
    fn into_any(self) -> RatAny { RatAny::Float(self) }
    fn from_any(v: &RatAny) -> Option<Self> {
        match v {
            RatAny::Float(x) => Some(*x),
            RatAny::Int(n) => Some(*n as f64),
            _ => rat_any_plain(v, "float"),
        }
    }
}
impl RatAnyValue for String {
    fn into_any(self) -> RatAny { RatAny::Str(self) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::Str(s) = v { Some(s.clone()) } else { rat_any_plain(v, "str") } }
}
impl RatAnyValue for RatBytes {
    fn into_any(self) -> RatAny { RatAny::Bytes(self) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::Bytes(s) = v { Some(s.clone()) } else { rat_any_plain(v, "bytes") } }
}
impl<T: RatAnyValue> RatAnyValue for Option<T> {
    fn into_any(self) -> RatAny { self.map_or(RatAny::None, |x| x.into_any()) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::None = v { Some(None) } else { T::from_any(v).map(Some) } }
}
impl<T: RatAnyValue> RatAnyValue for std::boxed::Box<T> {
    fn into_any(self) -> RatAny { (*self).into_any() }
    fn from_any(v: &RatAny) -> Option<Self> { T::from_any(v).map(std::boxed::Box::new) }
}
impl<T: RatAnyValue> RatAnyValue for Vec<T> {
    fn into_any(self) -> RatAny { RatAny::List(RatAnyCell::new(self.into_iter().map(rat_any).collect())) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::List(xs) = v { xs.read().iter().map(T::from_any).collect() } else { rat_any_plain(v, "list") } }
}
impl<T: RatAnyValue> RatAnyValue for RatTuple<T> {
    fn into_any(self) -> RatAny { RatAny::Tuple(std::sync::Arc::new(self.tuple_items.into_iter().map(rat_any).collect())) }
    fn from_any(v: &RatAny) -> Option<Self> {
        let RatAny::Tuple(xs) = v else { return rat_any_plain(v, "tuple") };
        Some(RatTuple { tuple_items: xs.iter().map(T::from_any).collect::<Option<_>>()? })
    }
}
impl<T: RatAnyValue + Ord> RatAnyValue for std::collections::BTreeSet<T> {
    fn into_any(self) -> RatAny { RatAny::Set(RatAnyCell::new(self.into_iter().map(rat_any).collect())) }
    fn from_any(v: &RatAny) -> Option<Self> { if let RatAny::Set(xs) = v { xs.read().iter().map(T::from_any).collect() } else { rat_any_plain(v, "set") } }
}
impl<K: RatAnyValue + Eq + std::hash::Hash, V: RatAnyValue> RatAnyValue for RatDict<K, V> {
    fn into_any(self) -> RatAny {
        let mut out = RatDict::default();
        for (k, v) in self {
            out.insert(k.into_any(), v.into_any());
        }
        RatAny::Dict(RatAnyCell::new(out))
    }
    fn from_any(v: &RatAny) -> Option<Self> {
        let RatAny::Dict(d) = v else { return rat_any_plain(v, "dict") };
        let mut out = RatDict::default();
        for (k, v) in d.read().iter() {
            out.insert(K::from_any(k)?, V::from_any(v)?);
        }
        Some(out)
    }
}
macro_rules! rat_any_tuple {
    ($n:expr; $($t:ident $i:tt),+) => {
        impl<$($t: RatAnyValue),+> RatAnyValue for ($($t,)+) {
            fn into_any(self) -> RatAny { RatAny::Tuple(std::sync::Arc::new(vec![$(self.$i.into_any()),+])) }
            fn from_any(v: &RatAny) -> Option<Self> {
                let RatAny::Tuple(xs) = v else { return rat_any_plain(v, "tuple") };
                if xs.len() != $n { return None; }
                Some(($($t::from_any(&xs[$i])?,)+))
            }
        }
    };
}
rat_any_tuple!(1; A 0);
rat_any_tuple!(2; A 0, B 1);
rat_any_tuple!(3; A 0, B 1, C 2);
rat_any_tuple!(4; A 0, B 1, C 2, D 3);
rat_any_tuple!(5; A 0, B 1, C 2, D 3, E 4);
rat_any_tuple!(6; A 0, B 1, C 2, D 3, E 4, F 5);
rat_any_tuple!(7; A 0, B 1, C 2, D 3, E 4, F 5, G 6);
rat_any_tuple!(8; A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
impl RatAnyValue for RatEmptyTuple {
    fn into_any(self) -> RatAny { RatAny::Tuple(Default::default()) }
    fn from_any(v: &RatAny) -> Option<Self> { matches!(v, RatAny::Tuple(xs) if xs.is_empty()).then_some(RatEmptyTuple) }
}

fn rat_any_object<T: RatAnyClass>(v: T) -> RatAny {
    RatAny::Object(std::sync::Arc::new(RatAnyHeld(std::cell::UnsafeCell::new(v))))
}

/// The type error of an operation that these values don't have.
fn rat_any_wrong(what: &str, a: &RatAny, b: &RatAny) -> ! {
    rat_raise("TypeError", format!("unsupported operand type(s) for {}: '{}' and '{}'", what, a.type_name(), b.type_name()))
}

impl RatAny {
    fn type_name(&self) -> &'static str {
        match self {
            RatAny::None => "NoneType",
            RatAny::Bool(_) => "bool",
            RatAny::Int(_) => "int",
            RatAny::Float(_) => "float",
            RatAny::Str(_) => "str",
            RatAny::Bytes(_) => "bytes",
            RatAny::Tuple(_) => "tuple",
            RatAny::List(_) => "list",
            RatAny::Dict(_) => "dict",
            RatAny::Set(_) => "set",
            RatAny::Object(o) => o.class(),
            RatAny::Num(x) => rat_num_class(x),
        }
    }
    /// The type with those of the first items, for errors.
    fn shape(&self) -> String {
        match self {
            RatAny::None => "None".to_string(),
            RatAny::List(xs) => {
                let mut kinds: Vec<_> = xs.read().iter().map(|x| x.type_name()).collect();
                kinds.sort();
                kinds.dedup();
                if kinds.is_empty() { "list".to_string() } else { format!("list[{}]", kinds.join(" | ")) }
            }
            v if rat_any_is_python(v) => format!("a {} `{}`", RAT_OBJECT_OWNER, v.type_name()),
            v => v.type_name().to_string(),
        }
    }
    fn is_a(&self, name: &str) -> bool {
        match self {
            RatAny::Object(o) => o.is_a(name),
            RatAny::Bool(_) if name == "int" => true,
            RatAny::Num(x) if rat_num_is_a(x, name) => true,
            v => v.type_name() == name,
        }
    }
    fn number(&self) -> Option<f64> {
        match self {
            RatAny::Bool(b) => Some(f64::from(u8::from(*b))),
            RatAny::Int(n) => Some(*n as f64),
            RatAny::Float(x) => Some(*x),
            RatAny::Num(x) => rat_num_number(x),
            _ => None,
        }
    }
    fn whole(&self) -> Option<i64> {
        match self {
            RatAny::Bool(b) => Some(i64::from(*b)),
            RatAny::Int(n) => Some(*n),
            RatAny::Num(x) => rat_num_whole(x),
            _ => None,
        }
    }
    fn object<T: 'static>(&self) -> Option<&T> {
        match self {
            // SAFETY: the object is a `T`, and lives as long as `self` holds it.
            RatAny::Object(o) if o.id() == std::any::TypeId::of::<T>() => Some(unsafe { &*(o.object() as *const T) }),
            _ => None,
        }
    }
    fn object_ptr<T: 'static>(&self) -> Option<*mut T> {
        match self {
            RatAny::Object(o) if o.id() == std::any::TypeId::of::<T>() => Some(o.object() as *mut T),
            _ => None,
        }
    }
}

macro_rules! rat_any_view {
    ($get:ident, $get_mut:ident, $variant:ident, $t:ty) => {
        impl RatAny {
            fn $get(&self) -> &$t { if let RatAny::$variant(x) = self { x } else { rat_raise("TypeError", format!("not expected: {}", self.shape())) } }
            fn $get_mut(&mut self) -> &mut $t { if let RatAny::$variant(x) = self { x } else { rat_raise("TypeError", "not expected".to_string()) } }
        }
    };
}
rat_any_view!(__rat_as_int, __rat_as_int_mut, Int, i64);
rat_any_view!(__rat_as_bool, __rat_as_bool_mut, Bool, bool);
rat_any_view!(__rat_as_str, __rat_as_str_mut, Str, String);
rat_any_view!(__rat_as_bytes, __rat_as_bytes_mut, Bytes, RatBytes);

impl RatAny {
    fn __rat_as_float(&self) -> &f64 {
        let found = match self {
            RatAny::Float(x) => Some(x),
            RatAny::Num(x) => rat_num_float(x),
            _ => None,
        };
        found.unwrap_or_else(|| rat_raise("TypeError", format!("not expected: {}", self.shape())))
    }
    fn __rat_as_float_mut(&mut self) -> &mut f64 {
        *self = RatAny::Float(*self.__rat_as_float());
        if let RatAny::Float(x) = self { x } else { rat_raise("TypeError", "not expected".to_string()) }
    }
}

impl Default for RatAny {
    fn default() -> Self {
        RatAny::None
    }
}
impl std::fmt::Debug for RatAny {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.rat_repr())
    }
}

impl PartialEq for RatAny {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (RatAny::None, RatAny::None) => true,
            (RatAny::Int(a), RatAny::Int(b)) => a == b,
            (RatAny::Str(a), RatAny::Str(b)) => a == b,
            (RatAny::Bytes(a), RatAny::Bytes(b)) => a == b,
            (RatAny::Tuple(a), RatAny::Tuple(b)) => a == b,
            (RatAny::List(a), RatAny::List(b)) => a.is(b) || *a.read() == *b.read(),
            (RatAny::Dict(a), RatAny::Dict(b)) => a.is(b) || *a.read() == *b.read(),
            (RatAny::Set(a), RatAny::Set(b)) => a.is(b) || *a.read() == *b.read(),
            (RatAny::Object(a), _) => a.same(other),
            (_, RatAny::Object(b)) if rat_any_is_python(other) => b.same(self),
            _ => match (self.whole(), other.whole()) {
                (Some(a), Some(b)) => a == b,
                _ => self.number().is_some() && self.number() == other.number(),
            },
        }
    }
}
impl Eq for RatAny {}

impl PartialOrd for RatAny {
    // Rust uses this one to make sets, where any order will do. `partial_cmp` is Python's `<`.
    fn lt(&self, other: &Self) -> bool {
        self.cmp(other).is_lt()
    }
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        if rat_any_is_python(self) || rat_any_is_python(other) {
            let is = |sign: &str| rat_any_truth(&rat_python(sign, &[self, other]));
            return Some(if is("<") {
                std::cmp::Ordering::Less
            } else if is("==") {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Greater
            });
        }
        match (self, other) {
            (RatAny::Int(a), RatAny::Int(b)) => a.partial_cmp(b),
            (RatAny::Str(a), RatAny::Str(b)) => a.partial_cmp(b),
            (RatAny::Bytes(a), RatAny::Bytes(b)) => a.partial_cmp(b),
            (RatAny::Tuple(a), RatAny::Tuple(b)) => rat_any_order(a, b),
            (RatAny::List(a), RatAny::List(b)) => rat_any_order(&a.read(), &b.read()),
            _ => match (self.number(), other.number()) {
                (Some(a), Some(b)) => a.partial_cmp(&b),
                _ => rat_raise("TypeError", format!("'<' not supported between instances of '{}' and '{}'", self.type_name(), other.type_name())),
            },
        }
    }
}
fn rat_any_order(a: &[RatAny], b: &[RatAny]) -> Option<std::cmp::Ordering> {
    match a.iter().zip(b).find(|(x, y)| x != y) {
        Some((x, y)) => x.partial_cmp(y),
        None => a.len().partial_cmp(&b.len()),
    }
}
// Only sets of a dict or set need an order, where any will do.
impl Ord for RatAny {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self.number(), other.number()) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ if self == other => std::cmp::Ordering::Equal,
            _ => self.type_name().cmp(other.type_name()).then_with(|| self.rat_repr().cmp(&other.rat_repr())),
        }
    }
}
impl std::hash::Hash for RatAny {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        match self {
            RatAny::None => 0u8.hash(h),
            RatAny::Str(s) => s.hash(h),
            RatAny::Bytes(b) => b.hash(h),
            RatAny::Tuple(xs) => xs.iter().for_each(|x| x.hash(h)),
            v if rat_any_is_python(v) => rat_python("hash", &[v]).hash(h),
            RatAny::Object(o) => o.class().hash(h),
            RatAny::List(_) | RatAny::Dict(_) | RatAny::Set(_) => {
                rat_raise("TypeError", format!("unhashable type: '{}'", self.type_name()))
            }
            v => match v.whole() {
                Some(n) => n.hash(h),
                // `1.0` is the same key as `1`.
                None => match v.number().unwrap_or(0.0) {
                    x if x.fract() == 0.0 && x.abs() < 9.0e18 => (x as i64).hash(h),
                    x => x.to_bits().hash(h),
                },
            },
        }
    }
}

/// The text of the list or dict at `address`, or `again` if that text is being made already.
fn rat_any_once(address: usize, again: &str, text: impl FnOnce() -> String) -> String {
    std::thread_local! {
        static SHOWN: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    if SHOWN.with(|s| s.borrow().contains(&address)) {
        return again.to_string();
    }
    rat_stack_check();
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            SHOWN.with(|s| s.borrow_mut().pop());
        }
    }
    SHOWN.with(|s| s.borrow_mut().push(address));
    let _done = Done;
    text()
}

impl RatShow for RatAny {
    fn rat_repr(&self) -> String {
        match self {
            RatAny::None => "None".to_string(),
            RatAny::Bool(x) => x.rat_repr(),
            RatAny::Int(x) => x.rat_repr(),
            RatAny::Float(x) => x.rat_repr(),
            RatAny::Str(x) => x.rat_repr(),
            RatAny::Bytes(x) => x.rat_repr(),
            RatAny::Tuple(xs) => {
                let items: Vec<String> = xs.iter().map(|x| x.rat_repr()).collect();
                format!("({}{})", items.join(", "), if items.len() == 1 { "," } else { "" })
            }
            RatAny::List(xs) => rat_any_once(std::sync::Arc::as_ptr(&xs.0) as usize, "[...]", || xs.read().rat_repr()),
            RatAny::Dict(d) => rat_any_once(std::sync::Arc::as_ptr(&d.0) as usize, "{...}", || d.read().rat_repr()),
            RatAny::Set(s) => s.read().rat_repr(),
            RatAny::Object(o) => o.repr(),
            RatAny::Num(x) => rat_num_repr(x),
        }
    }
    fn rat_str(&self) -> String {
        match self {
            RatAny::Str(s) => s.clone(),
            RatAny::Object(o) => o.text(),
            RatAny::Num(x) => rat_num_text(x),
            v => v.rat_repr(),
        }
    }
}

fn rat_any_type_name(v: &RatAny) -> String { v.type_name().to_string() }
fn rat_any_none(v: &RatAny) -> bool { matches!(v, RatAny::None) }
fn rat_any_eq(a: &RatAny, b: &RatAny) -> bool { a == b }
fn rat_any_lt(a: &RatAny, b: &RatAny) -> bool { a.partial_cmp(b).is_some_and(|o| o.is_lt()) }
fn rat_any_le(a: &RatAny, b: &RatAny) -> bool { a <= b }
fn rat_any_gt(a: &RatAny, b: &RatAny) -> bool { a > b }
fn rat_any_ge(a: &RatAny, b: &RatAny) -> bool { a >= b }

fn rat_any_truth(v: &RatAny) -> bool {
    match v {
        RatAny::None => false,
        RatAny::Str(s) => !s.is_empty(),
        RatAny::Object(o) => o.truth(),
        v => match v.number() {
            Some(x) => x != 0.0,
            None => rat_any_len(v) != 0,
        },
    }
}

fn rat_any_len(v: &RatAny) -> i64 {
    if rat_any_is_python(v) {
        return rat_python("len", &[v]).whole().unwrap_or(0);
    }
    match v {
        RatAny::Str(s) => s.chars().count() as i64,
        RatAny::Bytes(b) => b.len() as i64,
        RatAny::Tuple(xs) => xs.len() as i64,
        RatAny::List(xs) => xs.read().len() as i64,
        RatAny::Dict(d) => d.read().len() as i64,
        RatAny::Set(s) => s.read().len() as i64,
        v => rat_raise("TypeError", format!("object of type '{}' has no len()", v.type_name())),
    }
}

/// The items that a loop over `v` gives.
fn rat_any_items(v: &RatAny) -> Vec<RatAny> {
    if rat_any_is_python(v) {
        return rat_any_items(&rat_python("items", &[v]));
    }
    match v {
        RatAny::Str(s) => s.chars().map(|c| RatAny::Str(c.to_string())).collect(),
        RatAny::Bytes(b) => b.iter().map(|b| RatAny::Int(i64::from(*b))).collect(),
        RatAny::Tuple(xs) => xs.to_vec(),
        RatAny::List(xs) => xs.read().clone(),
        RatAny::Dict(d) => d.read().keys().cloned().collect(),
        RatAny::Set(s) => s.read().iter().cloned().collect(),
        v => rat_raise("TypeError", format!("'{}' object is not iterable", v.type_name())),
    }
}

fn rat_any_contains(v: &RatAny, x: &RatAny) -> bool {
    if rat_any_is_python(v) {
        return rat_any_truth(&rat_python("contains", &[v, x]));
    }
    match (v, x) {
        (RatAny::Str(s), RatAny::Str(x)) => s.contains(x.as_str()),
        (RatAny::Str(_), x) => {
            rat_raise("TypeError", format!("'in <string>' requires string as left operand, not {}", x.type_name()))
        }
        (RatAny::Dict(d), x) => d.read().contains_key(x),
        (RatAny::Set(s), x) => s.read().contains(x),
        (RatAny::List(xs), x) => xs.read().contains(x),
        (RatAny::Tuple(xs), x) => xs.contains(x),
        (v, x) => match v {
            RatAny::Bytes(_) => rat_any_items(v).contains(x),
            v => rat_raise("TypeError", format!("argument of type '{}' is not iterable", v.type_name())),
        },
    }
}

fn rat_any_place(v: &RatAny, k: &RatAny, len: usize, what: &str) -> usize {
    let Some(i) = k.whole() else {
        rat_raise("TypeError", format!("{} indices must be integers or slices, not {}", v.type_name(), k.type_name()))
    };
    rat_norm_index(len, i).unwrap_or_else(|| rat_raise("IndexError", format!("{} index out of range", what)))
}

fn rat_any_index(v: &RatAny, k: &RatAny) -> RatAny {
    if rat_any_is_python(v) {
        return rat_python("index", &[v, k]);
    }
    match v {
        RatAny::Dict(d) => match d.read().get(k) {
            Some(x) => x.clone(),
            None => rat_raise("KeyError", k.rat_repr()),
        },
        RatAny::List(xs) => {
            let xs = xs.read();
            xs[rat_any_place(v, k, xs.len(), "list")].clone()
        }
        RatAny::Tuple(xs) => xs[rat_any_place(v, k, xs.len(), "tuple")].clone(),
        RatAny::Str(s) => {
            let n = s.chars().count();
            let at = rat_any_place(v, k, n, "string");
            RatAny::Str(s.chars().nth(at).map(|c| c.to_string()).unwrap_or_default())
        }
        RatAny::Bytes(b) => RatAny::Int(i64::from(b[rat_any_place(v, k, b.len(), "index")])),
        v => rat_raise("TypeError", format!("'{}' object is not subscriptable", v.type_name())),
    }
}

fn rat_any_slice(v: &RatAny, start: &RatAny, stop: &RatAny, step: &RatAny) -> RatAny {
    if rat_any_is_python(v) {
        return rat_python("slice", &[v, start, stop, step]);
    }
    let part = |x: &RatAny| match x {
        RatAny::None => None,
        x => Some(x.whole().unwrap_or_else(|| {
            rat_raise("TypeError", "slice indices must be integers or None or have an __index__ method".to_string())
        })),
    };
    let (start, stop, step) = (part(start), part(stop), part(step));
    match v {
        RatAny::List(xs) => RatAny::List(RatAnyCell::new(rat_slice_list(&xs.read(), start, stop, step))),
        RatAny::Tuple(xs) => RatAny::Tuple(std::sync::Arc::new(rat_slice_list(xs, start, stop, step))),
        RatAny::Str(s) => RatAny::Str(rat_slice_str(s, start, stop, step)),
        v => rat_raise("TypeError", format!("'{}' object is not subscriptable", v.type_name())),
    }
}

fn rat_any_set(v: &RatAny, k: &RatAny, x: &RatAny) {
    if rat_any_is_python(v) {
        rat_python("set", &[v, k, x]);
        return;
    }
    match v {
        RatAny::Dict(d) => {
            d.write().insert(k.clone(), x.clone());
        }
        RatAny::List(xs) => {
            let n = xs.read().len();
            let at = rat_any_place(v, k, n, "list assignment");
            xs.write()[at] = x.clone();
        }
        v => rat_raise("TypeError", format!("'{}' object does not support item assignment", v.type_name())),
    }
}

fn rat_any_del(v: &RatAny, k: &RatAny) {
    if rat_any_is_python(v) {
        rat_python("del", &[v, k]);
        return;
    }
    match v {
        RatAny::Dict(d) => {
            let found = d.write().remove(k);
            if found.is_none() {
                rat_raise("KeyError", k.rat_repr());
            }
        }
        RatAny::List(xs) => {
            let n = xs.read().len();
            let at = rat_any_place(v, k, n, "list assignment");
            xs.write().remove(at);
        }
        v => rat_raise("TypeError", format!("'{}' object doesn't support item deletion", v.type_name())),
    }
}

fn rat_any_too_large<T>(x: Option<T>) -> T {
    x.unwrap_or_else(|| rat_raise("OverflowError", "the number does not fit in 64 bits".to_string()))
}

/// `a op b` with two numbers.
fn rat_any_math(a: &RatAny, b: &RatAny, op: &str) -> Option<RatAny> {
    if let (Some(x), Some(y)) = (a.whole(), b.whole()) {
        return Some(match op {
            "+" => RatAny::Int(rat_any_too_large(x.checked_add(y))),
            "-" => RatAny::Int(rat_any_too_large(x.checked_sub(y))),
            "*" => RatAny::Int(rat_any_too_large(x.checked_mul(y))),
            "//" => RatAny::Int(rat_floordiv(x, y)),
            "%" => RatAny::Int(rat_mod(x, y)),
            "/" => RatAny::Float(rat_div(x as f64, y as f64)),
            _ if y >= 0 => RatAny::Int(rat_any_too_large(x.checked_pow(y.try_into().unwrap_or(u32::MAX)))),
            _ if x == 0 => rat_raise("ZeroDivisionError", "zero to a negative power".to_string()),
            _ => RatAny::Float((x as f64).powf(y as f64)),
        });
    }
    let (x, y) = (a.number()?, b.number()?);
    Some(RatAny::Float(match op {
        "+" => x + y,
        "-" => x - y,
        "*" => x * y,
        "//" => rat_floordiv_f(x, y),
        "%" => rat_mod_f(x, y),
        "/" => rat_div(x, y),
        _ => x.powf(y),
    }))
}

fn rat_any_add(a: &RatAny, b: &RatAny) -> RatAny {
    if rat_any_is_python(a) || rat_any_is_python(b) {
        return rat_python("+", &[a, b]);
    }
    match (a, b) {
        (RatAny::Str(x), RatAny::Str(y)) => RatAny::Str(format!("{}{}", x, y)),
        (RatAny::List(x), RatAny::List(y)) => {
            let mut all = x.read().clone();
            all.extend(y.read().iter().cloned());
            RatAny::List(RatAnyCell::new(all))
        }
        (RatAny::Tuple(x), RatAny::Tuple(y)) => RatAny::Tuple(std::sync::Arc::new(x.iter().chain(y.iter()).cloned().collect())),
        _ => rat_any_math(a, b, "+").unwrap_or_else(|| rat_any_wrong("+", a, b)),
    }
}
/// `a += b`, which changes a list itself.
fn rat_any_iadd(a: &RatAny, b: &RatAny) -> RatAny {
    if rat_any_is_python(a) || rat_any_is_python(b) {
        return rat_python("+=", &[a, b]);
    }
    if let RatAny::List(x) = a {
        let more = rat_any_items(b);
        x.write().extend(more);
        return a.clone();
    }
    rat_any_add(a, b)
}
fn rat_any_sub(a: &RatAny, b: &RatAny) -> RatAny {
    if let (RatAny::Set(x), RatAny::Set(y)) = (a, b) {
        let (x, y) = (x.read(), y.read());
        return RatAny::Set(RatAnyCell::new(x.difference(&y).cloned().collect()));
    }
    rat_any_math(a, b, "-").unwrap_or_else(|| rat_any_wrong("-", a, b))
}
fn rat_any_mul(a: &RatAny, b: &RatAny) -> RatAny {
    let (many, n) = if a.whole().is_none() { (a, b.whole()) } else { (b, a.whole()) };
    let times = n.unwrap_or(0).max(0) as usize;
    match many {
        RatAny::Str(s) if n.is_some() => RatAny::Str(s.repeat(times)),
        RatAny::List(xs) if n.is_some() => {
            let xs = xs.read();
            RatAny::List(RatAnyCell::new((0..times).flat_map(|_| xs.iter().cloned()).collect()))
        }
        RatAny::Tuple(xs) if n.is_some() => {
            RatAny::Tuple(std::sync::Arc::new((0..times).flat_map(|_| xs.iter().cloned()).collect()))
        }
        _ => rat_any_math(a, b, "*").unwrap_or_else(|| rat_any_wrong("*", a, b)),
    }
}
fn rat_any_div(a: &RatAny, b: &RatAny) -> RatAny { rat_any_math(a, b, "/").unwrap_or_else(|| rat_any_wrong("/", a, b)) }
fn rat_any_floordiv(a: &RatAny, b: &RatAny) -> RatAny { rat_any_math(a, b, "//").unwrap_or_else(|| rat_any_wrong("//", a, b)) }
fn rat_any_mod(a: &RatAny, b: &RatAny) -> RatAny { rat_any_math(a, b, "%").unwrap_or_else(|| rat_any_wrong("%", a, b)) }
fn rat_any_pow(a: &RatAny, b: &RatAny) -> RatAny { rat_any_math(a, b, "**").unwrap_or_else(|| rat_any_wrong("** or pow()", a, b)) }
fn rat_any_neg(a: &RatAny) -> RatAny {
    if rat_any_is_python(a) {
        return rat_python("neg", &[a]);
    }
    match a {
        RatAny::Float(x) => RatAny::Float(-x),
        a => match a.whole() {
            Some(n) => RatAny::Int(rat_any_too_large(n.checked_neg())),
            None => rat_raise("TypeError", format!("bad operand type for unary -: '{}'", a.type_name())),
        },
    }
}
fn rat_any_sum(xs: &RatAny, start: &RatAny) -> RatAny {
    rat_any_items(xs).iter().fold(start.clone(), |all, x| rat_any_add(&all, x))
}

fn rat_any_int(v: &RatAny) -> i64 {
    if rat_any_is_python(v) {
        return rat_python("int", &[v]).whole().unwrap_or_else(|| rat_raise("OverflowError", "this Python int needs more than 64 bits".to_string()));
    }
    match v {
        RatAny::Str(s) => rat_parse_int(s),
        RatAny::Float(x) => rat_float_to_int(*x),
        v => v.whole().unwrap_or_else(|| {
            rat_raise("TypeError", format!("int() argument must be a string, a bytes-like object or a real number, not '{}'", v.type_name()))
        }),
    }
}
fn rat_any_float(v: &RatAny) -> f64 {
    if rat_any_is_python(v) {
        return rat_python("float", &[v]).number().unwrap_or(0.0);
    }
    match v {
        RatAny::Str(s) => rat_parse_float(s),
        v => v.number().unwrap_or_else(|| {
            rat_raise("TypeError", format!("float() argument must be a string or a real number, not '{}'", v.type_name()))
        }),
    }
}
/// The text of `v`, for a method that only `str` has.
fn rat_any_text(v: &RatAny, method: &RatAny) -> String {
    match v {
        RatAny::Str(s) => s.clone(),
        v if rat_any_is_python(v) => match rat_python_as(v, "str") {
            Some(s) => s.rat_str(),
            None => rat_any_no_method(v, &method.rat_str()),
        },
        v => rat_any_no_method(v, &method.rat_str()),
    }
}
fn rat_any_no_method(v: &RatAny, method: &str) -> ! {
    rat_raise("AttributeError", format!("'{}' object has no attribute '{}'", v.type_name(), method))
}

/// `v.method(args)` for the methods of lists, dicts and sets.
fn rat_any_call(v: &RatAny, method: &RatAny, args: &RatAny) -> RatAny {
    let RatAny::Str(name) = method else { return RatAny::None };
    let RatAny::Tuple(args) = args else { return RatAny::None };
    let list = |xs: Vec<RatAny>| RatAny::List(RatAnyCell::new(xs));
    let arg = |i: usize| -> RatAny {
        match args.get(i) {
            Some(x) => x.clone(),
            None => rat_raise("TypeError", format!("{}() needs {} argument{}, got {}", name, i + 1, if i == 0 { "" } else { "s" }, args.len())),
        }
    };
    let find = |xs: &[RatAny], what: &str| {
        let x = arg(0);
        let at = xs.iter().position(|y| *y == x);
        at.unwrap_or_else(|| rat_raise("ValueError", what.replace("{}", &x.rat_repr())))
    };
    match (v, name.as_str()) {
        (RatAny::Dict(d), "get") => d.read().get(&arg(0)).or(args.get(1)).cloned().unwrap_or_default(),
        (RatAny::Dict(d), "keys") => list(d.read().keys().cloned().collect()),
        (RatAny::Dict(d), "values") => list(d.read().values().cloned().collect()),
        (RatAny::Dict(d), "items") => {
            list(d.read().iter().map(|(k, v)| RatAny::Tuple(std::sync::Arc::new(vec![k.clone(), v.clone()]))).collect())
        }
        (RatAny::Dict(d), "setdefault") => {
            let found = d.read().get(&arg(0)).cloned();
            found.unwrap_or_else(|| {
                let new = args.get(1).cloned().unwrap_or_default();
                d.write().insert(arg(0), new.clone());
                new
            })
        }
        (RatAny::Dict(d), "pop") => {
            let found = d.write().remove(&arg(0));
            found.or(args.get(1).cloned()).unwrap_or_else(|| rat_raise("KeyError", arg(0).rat_repr()))
        }
        (RatAny::Dict(d), "update") => {
            let RatAny::Dict(more) = arg(0) else { rat_raise("TypeError", "update() needs a dict".to_string()) };
            let more = more.read().clone();
            let mut d = d.write();
            for (k, v) in more {
                d.insert(k, v);
            }
            RatAny::None
        }
        (RatAny::Dict(d), "clear") => { *d.write() = RatDict::default(); RatAny::None }
        (RatAny::Dict(d), "copy") => { let new = d.read().clone(); RatAny::Dict(RatAnyCell::new(new)) }
        (RatAny::List(xs), "append") => { xs.write().push(arg(0)); RatAny::None }
        (RatAny::List(xs), "extend") => { let more = rat_any_items(&arg(0)); xs.write().extend(more); RatAny::None }
        (RatAny::List(xs), "insert") => {
            let Some(at) = arg(0).whole() else { rat_raise("TypeError", "insert() needs an int as the place".to_string()) };
            let mut xs = xs.write();
            let n = xs.len() as i64;
            let at = if at < 0 { (n + at).max(0) } else { at.min(n) };
            xs.insert(at as usize, arg(1));
            RatAny::None
        }
        (RatAny::List(xs), "pop") => {
            let n = xs.read().len();
            if n == 0 {
                rat_raise("IndexError", "pop from empty list".to_string());
            }
            let at = args.first().map_or(n - 1, |k| rat_any_place(v, k, n, "pop"));
            xs.write().remove(at)
        }
        (RatAny::List(xs), "remove") => {
            let at = find(&xs.read(), "list.remove(x): x not in list");
            xs.write().remove(at);
            RatAny::None
        }
        (RatAny::List(xs), "index") => RatAny::Int(find(&xs.read(), "{} is not in list") as i64),
        (RatAny::Tuple(xs), "index") => RatAny::Int(find(xs, "tuple.index(x): x not in tuple") as i64),
        (RatAny::List(xs), "count") => { let x = arg(0); RatAny::Int(xs.read().iter().filter(|y| **y == x).count() as i64) }
        (RatAny::Tuple(xs), "count") => { let x = arg(0); RatAny::Int(xs.iter().filter(|y| **y == x).count() as i64) }
        (RatAny::Str(s), "count") => match arg(0) {
            RatAny::Str(x) if x.is_empty() => RatAny::Int(s.chars().count() as i64 + 1),
            RatAny::Str(x) => RatAny::Int(s.matches(x.as_str()).count() as i64),
            x => rat_raise("TypeError", format!("must be str, not {}", x.type_name())),
        },
        (RatAny::Str(s), "index") => match arg(0) {
            RatAny::Str(x) => match s.find(x.as_str()) {
                Some(at) => RatAny::Int(s[..at].chars().count() as i64),
                None => rat_raise("ValueError", "substring not found".to_string()),
            },
            x => rat_raise("TypeError", format!("must be str, not {}", x.type_name())),
        },
        (RatAny::List(xs), "reverse") => { xs.write().reverse(); RatAny::None }
        (RatAny::List(xs), "sort") => {
            let mut new = xs.read().clone();
            new.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            *xs.write() = new;
            RatAny::None
        }
        (RatAny::List(xs), "clear") => { xs.write().clear(); RatAny::None }
        (RatAny::List(xs), "copy") => { let new = xs.read().clone(); RatAny::List(RatAnyCell::new(new)) }
        (RatAny::Set(s), "add") => { s.write().insert(arg(0)); RatAny::None }
        (RatAny::Set(s), "discard") => { s.write().remove(&arg(0)); RatAny::None }
        (RatAny::Set(s), "remove") => {
            let found = s.write().remove(&arg(0));
            if !found { rat_raise("KeyError", arg(0).rat_repr()) }
            RatAny::None
        }
        (RatAny::Set(s), "clear") => { s.write().clear(); RatAny::None }
        (RatAny::Set(s), "copy") => { let new = s.read().clone(); RatAny::Set(RatAnyCell::new(new)) }
        (v, name) => rat_any_no_method(v, name),
    }
}

/// An object seen as "its class or a subclass", to change it.
struct RatAnyViewMut<T> {
    value: std::mem::ManuallyDrop<T>,
    back: std::boxed::Box<dyn Fn(T)>,
}
impl<T> std::ops::Deref for RatAnyViewMut<T> {
    type Target = T;
    fn deref(&self) -> &T { &self.value }
}
impl<T> std::ops::DerefMut for RatAnyViewMut<T> {
    fn deref_mut(&mut self) -> &mut T { &mut self.value }
}
impl<T> Drop for RatAnyViewMut<T> {
    fn drop(&mut self) {
        // SAFETY: `value` was read out of the object, and goes back only here.
        (self.back)(unsafe { std::mem::ManuallyDrop::take(&mut self.value) });
    }
}

fn rat_any_abs(a: &RatAny) -> RatAny {
    if rat_any_is_python(a) {
        return rat_python("abs", &[a]);
    }
    match a {
        RatAny::Float(x) => RatAny::Float(x.abs()),
        a => match a.whole() {
            Some(n) => RatAny::Int(rat_any_too_large(n.checked_abs())),
            None => rat_raise("TypeError", format!("bad operand type for abs(): '{}'", a.type_name())),
        },
    }
}
fn rat_any_wrap(a: &RatAny) -> RatAny {
    a.clone()
}
