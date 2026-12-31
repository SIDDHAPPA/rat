use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Int,
    Float,
    Bool,
    Str,
    Bytes,
    None,
    List(Box<Type>),
    Set(Box<Type>),
    /// It keeps the order in which keys were added, and finds them by hash.
    Dict(Box<Type>, Box<Type>),
    Tuple(Vec<Type>),
    /// A tuple of any length: `tuple[int, ...]`.
    Items(Box<Type>),
    /// A value whose type is known only when the program runs.
    Any,
    Class(String),
    GenericClass(String, Vec<Type>),
    Enum(String, Vec<Type>),
    Protocol(String),
    Optional(Box<Type>),
    /// One of several types: at least two, without None, in the order of `Type::union`.
    Union(Vec<Type>),
    Task(Box<Type>),
    /// A generator, or another iterator that gives its items one by one.
    Gen(Box<Type>),
    Mutex(Box<Type>),
    File,
    /// A file opened with a mode such as `"rb"`.
    BinaryFile,
    Fn(Vec<Type>, Box<Type>),
    Param(String),
    Exception,
    Range,
    Enumerate(Box<Type>),
    Zip(Box<Type>, Box<Type>),
    Reversed(Box<Type>),
    DictKeys(Box<Type>),
    DictValues(Box<Type>),
    DictItems(Box<Type>, Box<Type>),
    Var(u32),
    Unknown,
}

impl Type {
    /// The type of a value that has one of the types `parts`.
    pub fn union(parts: Vec<Type>) -> Type {
        fn add(t: Type, out: &mut Vec<Type>, has_none: &mut bool) {
            match t {
                Type::None => *has_none = true,
                Type::Optional(t) => {
                    *has_none = true;
                    add(*t, out, has_none);
                }
                Type::Union(ts) => ts.into_iter().for_each(|t| add(t, out, has_none)),
                t if out.contains(&t) => {}
                t => out.push(t),
            }
        }
        let (mut out, mut has_none) = (Vec::new(), false);
        parts.into_iter().for_each(|t| add(t, &mut out, &mut has_none));
        out.sort_by_key(|t| t.display());
        let ty = match out.len() {
            0 => return Type::None,
            1 => out.remove(0),
            _ => Type::Union(out),
        };
        if has_none { Type::Optional(Box::new(ty)) } else { ty }
    }

    /// The types that a value of this type can have, if they are several.
    pub fn members(&self) -> Option<&[Type]> {
        match self {
            Type::Union(ts) => Some(ts),
            _ => None,
        }
    }

    /// This type without `| None`.
    pub fn not_none(&self) -> &Type {
        match self {
            Type::Optional(t) => t,
            t => t,
        }
    }

    /// The name that `isinstance` knows a built-in type by.
    pub fn builtin_name(&self) -> Option<&'static str> {
        Some(match self {
            Type::Int => "int",
            Type::Float => "float",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Bytes => "bytes",
            Type::List(_) => "list",
            Type::Set(_) => "set",
            Type::Dict(_, _) => "dict",
            Type::Tuple(_) | Type::Items(_) => "tuple",
            _ => return None,
        })
    }

    /// Is a value of this type an instance of the built-in type `name`? A `bool` is an `int` too.
    pub fn is_builtin(&self, name: &str) -> bool {
        self.builtin_name() == Some(name) || (*self == Type::Bool && name == "int")
    }

    /// The variant of `RatUnion` that holds a value of this type.
    pub fn variant(&self) -> String {
        let mut out = String::from("RatUnion::V_");
        for c in self.display().chars() {
            match c {
                c if c.is_alphanumeric() => out.push(c),
                c => out.push_str(&format!("_{:x}_", c as u32)),
            }
        }
        out
    }

    /// Does `RatUnion` hold this type in a box? A union may be inside of it again.
    pub fn is_boxed_member(&self) -> bool {
        !matches!(
            self,
            Type::Int
                | Type::Float
                | Type::Bool
                | Type::Str
                | Type::List(_)
                | Type::Set(_)
                | Type::Dict(_, _)
        )
    }

    /// Adds the members of every union inside this type.
    pub fn find_members<'t>(&'t self, out: &mut Vec<&'t Type>) {
        match self {
            Type::Union(ts) => {
                for t in ts {
                    out.push(t);
                    t.find_members(out);
                }
            }
            Type::List(t)
            | Type::Set(t)
            | Type::Items(t)
            | Type::Optional(t)
            | Type::Task(t)
            | Type::Gen(t)
            | Type::Mutex(t)
            | Type::Enumerate(t)
            | Type::Reversed(t)
            | Type::DictKeys(t)
            | Type::DictValues(t) => t.find_members(out),
            Type::Dict(k, v) | Type::Zip(k, v) | Type::DictItems(k, v) => {
                k.find_members(out);
                v.find_members(out);
            }
            Type::Tuple(ts) | Type::GenericClass(_, ts) | Type::Enum(_, ts) => {
                ts.iter().for_each(|t| t.find_members(out))
            }
            Type::Fn(ps, r) => {
                ps.iter().for_each(|t| t.find_members(out));
                r.find_members(out);
            }
            _ => {}
        }
    }

    /// Does `x op= y` change the value of `x` itself, which others may hold too?
    pub fn changes_in_place(&self, op: crate::ast::AugOp) -> bool {
        match self {
            Type::List(_) => op == crate::ast::AugOp::Add,
            Type::Set(_) => true,
            Type::Dict(_, _) => op == crate::ast::AugOp::BitOr,
            _ => false,
        }
    }

    /// Values a function can modify in place, so that its caller sees the change.
    pub fn is_mutable_value(&self) -> bool {
        match self {
            Type::List(_)
            | Type::Set(_)
            | Type::Dict(_, _)
            | Type::Class(_)
            | Type::GenericClass(_, _)
            | Type::Protocol(_)
            | Type::Any
            | Type::Param(_) => true,
            Type::Optional(t) | Type::Items(t) => t.is_mutable_value(),
            Type::Tuple(ts) | Type::Union(ts) => ts.iter().any(|t| t.is_mutable_value()),
            _ => false,
        }
    }

    pub fn is_copy(&self) -> bool {
        match self {
            // A number of any size has its digits elsewhere.
            Type::Int => !big_ints(),
            Type::Float | Type::Bool | Type::None => true,
            Type::Optional(inner) => inner.is_copy(),
            _ => false,
        }
    }

    /// Is it `int | float`?
    pub fn is_int_or_float(&self) -> bool {
        matches!(self, Type::Union(ts) if ts.len() == 2 && ts.iter().all(Type::is_numeric))
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Type::Int | Type::Float)
    }

    /// `is_hashable`: is this type parameter, class or enum one?
    pub fn is_valid_dict_key(&self, is_hashable: &dyn Fn(&Type) -> bool) -> bool {
        match self {
            Type::Int | Type::Str | Type::Bytes | Type::Bool | Type::Any => true,
            Type::Param(_) | Type::Class(_) | Type::Enum(..) => is_hashable(self),
            Type::Items(t) => t.is_valid_dict_key(is_hashable),
            Type::Tuple(ts) => !ts.is_empty() && ts.iter().all(|t| t.is_valid_dict_key(is_hashable)),
            _ => false,
        }
    }

    /// This type with every type parameter replaced by one called `name`.
    pub fn with_params_as(&self, name: &str) -> Type {
        self.replaced(&|t| matches!(t, Type::Param(_)).then(|| Type::Param(name.to_string())))
    }

    /// This type with new ones in place of those inside for which `new` gives one.
    pub fn replaced(&self, new: &dyn Fn(&Type) -> Option<Type>) -> Type {
        let f = |t: &Type| t.replaced(new);
        let all = |ts: &[Type]| ts.iter().map(f).collect::<Vec<_>>();
        if let Some(ty) = new(self) {
            return ty;
        }
        match self {
            Type::List(t) => Type::List(Box::new(f(t))),
            Type::Set(t) => Type::Set(Box::new(f(t))),
            Type::Items(t) => Type::Items(Box::new(f(t))),
            Type::Optional(t) => Type::Optional(Box::new(f(t))),
            Type::Task(t) => Type::Task(Box::new(f(t))),
            Type::Gen(t) => Type::Gen(Box::new(f(t))),
            Type::Mutex(t) => Type::Mutex(Box::new(f(t))),
            Type::Dict(k, v) => Type::Dict(Box::new(f(k)), Box::new(f(v))),
            Type::Tuple(ts) => Type::Tuple(all(ts)),
            Type::Union(ts) => Type::Union(all(ts)),
            Type::Fn(ps, r) => Type::Fn(all(ps), Box::new(f(r))),
            Type::GenericClass(n, ts) => Type::GenericClass(n.clone(), all(ts)),
            Type::Enum(n, ts) => Type::Enum(n.clone(), all(ts)),
            t => t.clone(),
        }
    }

    pub fn has_unresolved_var(&self) -> bool {
        match self {
            Type::Var(_) | Type::Unknown => true,
            Type::List(t)
            | Type::Set(t)
            | Type::Items(t)
            | Type::Optional(t)
            | Type::Task(t)
            | Type::Gen(t)
            | Type::Mutex(t)
            | Type::Enumerate(t)
            | Type::Reversed(t)
            | Type::DictKeys(t)
            | Type::DictValues(t) => t.has_unresolved_var(),
            Type::Dict(k, v) | Type::Zip(k, v) | Type::DictItems(k, v) => {
                k.has_unresolved_var() || v.has_unresolved_var()
            }
            Type::Tuple(ts) | Type::Union(ts) => ts.iter().any(|t| t.has_unresolved_var()),
            Type::Fn(ps, r) => ps.iter().any(|t| t.has_unresolved_var()) || r.has_unresolved_var(),
            Type::GenericClass(_, ts) | Type::Enum(_, ts) => {
                ts.iter().any(|t| t.has_unresolved_var())
            }
            _ => false,
        }
    }

    pub fn display(&self) -> String {
        match self {
            Type::Int => "int".into(),
            Type::Float => "float".into(),
            Type::Bool => "bool".into(),
            Type::Str => "str".into(),
            Type::Bytes => "bytes".into(),
            Type::Any => "Any".into(),
            Type::None => "None".into(),
            Type::List(t) => format!("list[{}]", t.display()),
            Type::Set(t) => format!("set[{}]", t.display()),
            Type::Items(t) => format!("tuple[{}, ...]", t.display()),
            Type::Dict(k, v) => format!("dict[{}, {}]", k.display(), v.display()),
            Type::Tuple(ts) => {
                let inner: Vec<String> = ts.iter().map(|t| t.display()).collect();
                format!("tuple[{}]", inner.join(", "))
            }
            Type::Class(name) => unmangle_display(name),
            Type::GenericClass(name, args) | Type::Enum(name, args) => {
                if args.is_empty() {
                    unmangle_display(name)
                } else {
                    let inner: Vec<String> = args.iter().map(|t| t.display()).collect();
                    format!("{}[{}]", unmangle_display(name), inner.join(", "))
                }
            }
            Type::Protocol(name) => unmangle_display(name),
            Type::Optional(inner) => format!("{} | None", inner.display()),
            Type::Union(ts) => ts.iter().map(|t| t.display()).collect::<Vec<_>>().join(" | "),
            Type::Task(inner) => format!("Task[{}]", inner.display()),
            Type::Gen(inner) => format!("Iterator[{}]", inner.display()),
            Type::Mutex(inner) => format!("Mutex[{}]", inner.display()),
            Type::File => "File".into(),
            Type::BinaryFile => "BinaryIO".into(),
            Type::Fn(ps, r) => {
                let inner: Vec<String> = ps.iter().map(|t| t.display()).collect();
                format!("Callable[[{}], {}]", inner.join(", "), r.display())
            }
            Type::Param(name) => name.clone(),
            Type::Exception => "Exception".into(),
            Type::Range => "range".into(),
            Type::Enumerate(t) => format!("enumerate[{}]", t.display()),
            Type::Zip(a, b) => format!("zip[{}, {}]", a.display(), b.display()),
            Type::Reversed(t) => format!("reversed[{}]", t.display()),
            Type::DictKeys(k) => format!("dict_keys[{}]", k.display()),
            Type::DictValues(v) => format!("dict_values[{}]", v.display()),
            Type::DictItems(k, v) => format!("dict_items[{}, {}]", k.display(), v.display()),
            Type::Var(_) | Type::Unknown => "?".into(),
        }
    }

    pub fn to_rust(&self) -> String {
        self.to_rust_with(&Default::default(), &Default::default())
    }

    /// `shared` has the classes whose values are pointers already.
    pub fn to_rust_with(
        &self,
        dyn_classes: &std::collections::HashSet<String>,
        shared: &std::collections::HashSet<String>,
    ) -> String {
        match self {
            Type::Int => "i64".into(),
            Type::Float => "f64".into(),
            Type::Bool => "bool".into(),
            Type::Str => "String".into(),
            Type::Bytes => "RatBytes".into(),
            Type::None => "()".into(),
            Type::List(t) => format!("Vec<{}>", t.to_rust_with(dyn_classes, shared)),
            Type::Items(t) => format!("RatTuple<{}>", t.to_rust_with(dyn_classes, shared)),
            Type::Set(t) => format!("std::collections::BTreeSet<{}>", t.to_rust_with(dyn_classes, shared)),
            Type::Dict(k, v) => format!(
                "RatDict<{}, {}>",
                k.to_rust_with(dyn_classes, shared),
                v.to_rust_with(dyn_classes, shared)
            ),
            Type::Tuple(ts) => {
                if ts.is_empty() {
                    "RatEmptyTuple".into()
                } else if ts.len() == 1 {
                    format!("({},)", ts[0].to_rust_with(dyn_classes, shared))
                } else {
                    let inner: Vec<String> = ts.iter().map(|t| t.to_rust_with(dyn_classes, shared)).collect();
                    format!("({})", inner.join(", "))
                }
            }
            Type::Class(name) => {
                if dyn_classes.contains(name) {
                    format!("{}Dyn", escape_rust_type_name(name))
                } else {
                    escape_rust_type_name(name)
                }
            }
            Type::GenericClass(name, args) | Type::Enum(name, args) => {
                if args.is_empty() {
                    escape_rust_type_name(name)
                } else {
                    let inner: Vec<String> =
                        args.iter().map(|t| t.to_rust_with(dyn_classes, shared)).collect();
                    format!("{}<{}>", escape_rust_type_name(name), inner.join(", "))
                }
            }
            Type::Protocol(name) => format!("{}ProtoDyn", escape_rust_type_name(name)),
            Type::Optional(inner) => match inner.as_ref() {
                Type::Class(c) | Type::GenericClass(c, _) if shared.contains(c) => {
                    format!("Option<{}>", inner.to_rust_with(dyn_classes, shared))
                }
                Type::Class(cn) => {
                    let cn_r = if dyn_classes.contains(cn) {
                        format!("{}Dyn", escape_rust_type_name(cn))
                    } else {
                        escape_rust_type_name(cn)
                    };
                    format!("Option<std::boxed::Box<{}>>", cn_r)
                }
                Type::GenericClass(cn, args) => {
                    let inner_s: Vec<String> =
                        args.iter().map(|t| t.to_rust_with(dyn_classes, shared)).collect();
                    format!(
                        "Option<std::boxed::Box<{}<{}>>>",
                        escape_rust_type_name(cn),
                        inner_s.join(", ")
                    )
                }
                other => format!("Option<{}>", other.to_rust_with(dyn_classes, shared)),
            },
            Type::Union(_) => "RatUnion".into(),
            Type::Any => "RatAny".into(),
            Type::Task(inner) => format!("RatTask<{}>", inner.to_rust_with(dyn_classes, shared)),
            Type::Gen(inner) => format!("RatGen<{}>", inner.to_rust_with(dyn_classes, shared)),
            Type::Mutex(inner) => format!("RatMutex<{}>", inner.to_rust_with(dyn_classes, shared)),
            Type::File | Type::BinaryFile => "RatFile".into(),
            Type::Fn(ps, r) => {
                let args_ty = if ps.is_empty() {
                    "()".to_string()
                } else if ps.len() == 1 {
                    format!("({},)", ps[0].to_rust_with(dyn_classes, shared))
                } else {
                    let inner: Vec<String> =
                        ps.iter().map(|t| t.to_rust_with(dyn_classes, shared)).collect();
                    format!("({})", inner.join(", "))
                };
                format!("RatFn<{}, {}>", args_ty, r.to_rust_with(dyn_classes, shared))
            }
            Type::Param(name) => name.clone(),
            Type::Exception => "RatException".into(),
            Type::Range => "RatRange".into(),
            Type::Enumerate(t) => format!("Vec<(i64, {})>", t.to_rust_with(dyn_classes, shared)),
            Type::Zip(a, b) => format!(
                "Vec<({}, {})>",
                a.to_rust_with(dyn_classes, shared),
                b.to_rust_with(dyn_classes, shared)
            ),
            Type::Reversed(t) => format!("Vec<{}>", t.to_rust_with(dyn_classes, shared)),
            Type::DictKeys(k) => format!("Vec<{}>", k.to_rust_with(dyn_classes, shared)),
            Type::DictValues(v) => format!("Vec<{}>", v.to_rust_with(dyn_classes, shared)),
            Type::DictItems(k, v) => format!(
                "Vec<({}, {})>",
                k.to_rust_with(dyn_classes, shared),
                v.to_rust_with(dyn_classes, shared)
            ),
            Type::Var(_) | Type::Unknown => "()".into(),
        }
    }

    /// The type of `list(d.keys())` for that of `d.keys()`, and the same for the other views.
    pub fn view_as_list(&self) -> Option<Type> {
        matches!(self, Type::DictKeys(_) | Type::DictValues(_) | Type::DictItems(..))
            .then(|| self.iter_item_type().map(|t| Type::List(Box::new(t))))
            .flatten()
    }

    pub fn iter_item_type(&self) -> Option<Type> {
        match self {
            Type::List(t)
            | Type::Set(t)
            | Type::Items(t)
            | Type::Gen(t)
            | Type::Reversed(t)
            | Type::DictKeys(t)
            | Type::DictValues(t) => {
                Some((**t).clone())
            }
            Type::Str | Type::File => Some(Type::Str),
            Type::Range | Type::Bytes => Some(Type::Int),
            Type::BinaryFile => Some(Type::Bytes),
            Type::Dict(k, _) => Some((**k).clone()),
            Type::Enumerate(t) => Some(Type::Tuple(vec![Type::Int, (**t).clone()])),
            Type::Zip(a, b) => Some(Type::Tuple(vec![(**a).clone(), (**b).clone()])),
            Type::Tuple(ts) if !ts.is_empty() && ts.iter().all(|t| *t == ts[0]) => {
                Some(ts[0].clone())
            }
            Type::DictItems(k, v) => Some(Type::Tuple(vec![(**k).clone(), (**v).clone()])),
            _ => None,
        }
    }
}

pub fn subst_type_params(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Param(name) => subst.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::List(t) => Type::List(Box::new(subst_type_params(t, subst))),
        Type::Items(t) => Type::Items(Box::new(subst_type_params(t, subst))),
        Type::Set(t) => Type::Set(Box::new(subst_type_params(t, subst))),
        Type::Dict(k, v) => Type::Dict(
            Box::new(subst_type_params(k, subst)),
            Box::new(subst_type_params(v, subst)),
        ),
        Type::Tuple(ts) => {
            Type::Tuple(ts.iter().map(|t| subst_type_params(t, subst)).collect())
        }
        Type::Union(ts) => Type::union(ts.iter().map(|t| subst_type_params(t, subst)).collect()),
        Type::GenericClass(n, ts) => Type::GenericClass(
            n.clone(),
            ts.iter().map(|t| subst_type_params(t, subst)).collect(),
        ),
        Type::Enum(n, ts) => Type::Enum(
            n.clone(),
            ts.iter().map(|t| subst_type_params(t, subst)).collect(),
        ),
        Type::Optional(t) => Type::Optional(Box::new(subst_type_params(t, subst))),
        Type::Task(t) => Type::Task(Box::new(subst_type_params(t, subst))),
        Type::Gen(t) => Type::Gen(Box::new(subst_type_params(t, subst))),
        Type::Mutex(t) => Type::Mutex(Box::new(subst_type_params(t, subst))),
        Type::Fn(ps, r) => Type::Fn(
            ps.iter().map(|t| subst_type_params(t, subst)).collect(),
            Box::new(subst_type_params(r, subst)),
        ),
        other => other.clone(),
    }
}

pub fn unmangle_display(name: &str) -> String {
    let name = crate::scope::original_names(name);
    if !name.starts_with("__") && name.contains("__") {
        name.replace("__", ".")
    } else {
        name
    }
}

thread_local! {
    static DEBUG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BIG_INTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Do programs get a debugger (`rat debug`)?
pub fn debugs() -> bool {
    DEBUG.get()
}

/// Chooses this for everything that the current thread compiles from now on.
pub fn set_debugs(on: bool) {
    DEBUG.set(on);
}

/// Does an `int` have any size (`--big-ints`), instead of 64 bits?
pub fn big_ints() -> bool {
    BIG_INTS.get()
}

/// Chooses this for everything that the current thread compiles from now on.
pub fn set_big_ints(on: bool) {
    BIG_INTS.set(on);
}

/// The Rust name for a Rat class, enum or protocol. Names that mean something else in the
/// generated program get a prefix.
pub fn escape_rust_type_name(name: &str) -> String {
    let is_std = matches!(
        name,
        "Box" | "Option" | "Result" | "Vec" | "String" | "Some" | "Ok" | "Err" | "Drop" | "Copy"
            | "Clone" | "Default" | "Send" | "Sync" | "Sized" | "Unpin" | "Fn" | "FnMut" | "FnOnce"
            | "From" | "Into" | "TryFrom" | "TryInto" | "AsRef" | "AsMut" | "ToString" | "ToOwned"
            | "Iterator" | "IntoIterator" | "FromIterator" | "Extend" | "DoubleEndedIterator"
            | "ExactSizeIterator" | "Eq" | "PartialEq" | "Ord" | "PartialOrd" | "Hash" | "Debug"
            | "i64" | "i128" | "u8" | "u32" | "u64" | "usize" | "f64" | "bool" | "char" | "str"
    );
    let is_generated = name.starts_with("Rat") || name.ends_with("Dyn") || name.ends_with("_Trait");
    match name {
        "Self" | "self" | "super" | "crate" => format!("rat_{}", name),
        _ if is_std || is_generated || used_by_prelude(name) => format!("Rat_{}", name),
        _ if is_rust_keyword(name) => format!("r#{}", name),
        _ => name.to_string(),
    }
}

/// Does the runtime import a type with this name?
fn used_by_prelude(name: &str) -> bool {
    matches!(name, "BTreeMap" | "BTreeSet" | "HashMap" | "HashSet" | "Arc" | "Rc" | "Ordering")
}

/// The Rust name for a Rat function, method, variable or field.
pub fn escape_rust_ident(name: &str) -> String {
    match name {
        "self" | "crate" | "super" | "Self" => format!("rat_{}", name),
        _ if is_taken_ident(name) => format!("u_{}", name),
        _ if is_rust_keyword(name) => format!("r#{}", name),
        _ => name.to_string(),
    }
}

/// Names used by the runtime, and methods that the generated code calls on every value.
fn is_taken_ident(name: &str) -> bool {
    let is_trait_method = matches!(
        name,
        "clone" | "default" | "from" | "into" | "drop" | "eq" | "ne" | "lt" | "le" | "gt" | "ge"
            | "cmp" | "partial_cmp" | "fmt" | "hash" | "to_string" | "borrow" | "as_ref"
    );
    is_trait_method
        || matches!(name, "_" | "Some" | "Ok" | "Err")
        || name.starts_with("rat_")
        || name.starts_with("RAT_")
        || name.strip_prefix("u_").is_some_and(is_taken_ident)
}

pub fn is_rust_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "static"
            | "struct"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
    )
}

#[derive(Clone, Default)]
pub struct TypeStore {
    next_var: u32,
    subs: HashMap<u32, Type>,
}

impl TypeStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn fresh_var(&mut self) -> Type {
        let id = self.next_var;
        self.next_var += 1;
        Type::Var(id)
    }

    pub fn resolve(&self, ty: &Type) -> Type {
        let mut cur = ty.clone();
        while let Type::Var(id) = cur {
            if let Some(next) = self.subs.get(&id) {
                cur = next.clone();
            } else {
                break;
            }
        }
        cur
    }

    pub fn deep_resolve(&self, ty: &Type) -> Type {
        match self.resolve(ty) {
            Type::List(t) => Type::List(Box::new(self.deep_resolve(&t))),
            Type::Set(t) => Type::Set(Box::new(self.deep_resolve(&t))),
            Type::Items(t) => Type::Items(Box::new(self.deep_resolve(&t))),
            Type::Optional(t) => Type::Optional(Box::new(self.deep_resolve(&t))),
            Type::Task(t) => Type::Task(Box::new(self.deep_resolve(&t))),
            Type::Gen(t) => Type::Gen(Box::new(self.deep_resolve(&t))),
            Type::Mutex(t) => Type::Mutex(Box::new(self.deep_resolve(&t))),
            Type::Fn(ps, r) => Type::Fn(
                ps.iter().map(|t| self.deep_resolve(t)).collect(),
                Box::new(self.deep_resolve(&r)),
            ),
            Type::Dict(k, v) => {
                Type::Dict(Box::new(self.deep_resolve(&k)), Box::new(self.deep_resolve(&v)))
            }
            Type::Tuple(ts) => Type::Tuple(ts.iter().map(|t| self.deep_resolve(t)).collect()),
            Type::Union(ts) => Type::Union(ts.iter().map(|t| self.deep_resolve(t)).collect()),
            Type::GenericClass(n, ts) => {
                Type::GenericClass(n, ts.iter().map(|t| self.deep_resolve(t)).collect())
            }
            Type::Enum(n, ts) => Type::Enum(n, ts.iter().map(|t| self.deep_resolve(t)).collect()),
            Type::Enumerate(t) => Type::Enumerate(Box::new(self.deep_resolve(&t))),
            Type::Zip(a, b) => {
                Type::Zip(Box::new(self.deep_resolve(&a)), Box::new(self.deep_resolve(&b)))
            }
            Type::Reversed(t) => Type::Reversed(Box::new(self.deep_resolve(&t))),
            Type::DictKeys(k) => Type::DictKeys(Box::new(self.deep_resolve(&k))),
            Type::DictValues(v) => Type::DictValues(Box::new(self.deep_resolve(&v))),
            Type::DictItems(k, v) => Type::DictItems(
                Box::new(self.deep_resolve(&k)),
                Box::new(self.deep_resolve(&v)),
            ),
            other => other,
        }
    }

    fn occurs(&self, var: u32, ty: &Type) -> bool {
        match self.resolve(ty) {
            Type::Var(id) => id == var,
            Type::List(t)
            | Type::Set(t)
            | Type::Items(t)
            | Type::Optional(t)
            | Type::Task(t)
            | Type::Gen(t)
            | Type::Mutex(t)
            | Type::Enumerate(t)
            | Type::Reversed(t)
            | Type::DictKeys(t)
            | Type::DictValues(t) => self.occurs(var, &t),
            Type::Dict(k, v) | Type::Zip(k, v) | Type::DictItems(k, v) => {
                self.occurs(var, &k) || self.occurs(var, &v)
            }
            Type::Tuple(ts) | Type::Union(ts) | Type::GenericClass(_, ts) | Type::Enum(_, ts) => {
                ts.iter().any(|t| self.occurs(var, t))
            }
            Type::Fn(ps, r) => ps.iter().any(|t| self.occurs(var, t)) || self.occurs(var, &r),
            _ => false,
        }
    }

    pub fn unify(&mut self, a: &Type, b: &Type) -> Result<Type, (Type, Type)> {
        let ra = self.resolve(a);
        let rb = self.resolve(b);
        if ra == rb {
            return Ok(ra);
        }
        match (&ra, &rb) {
            (Type::Unknown, _) => Ok(rb),
            (_, Type::Unknown) => Ok(ra),
            (Type::Var(id), _) => {
                if self.occurs(*id, &rb) {
                    return Err((ra, rb));
                }
                self.subs.insert(*id, rb.clone());
                Ok(rb)
            }
            (_, Type::Var(id)) => {
                if self.occurs(*id, &ra) {
                    return Err((ra, rb));
                }
                self.subs.insert(*id, ra.clone());
                Ok(ra)
            }
            (Type::List(x), Type::List(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::List(Box::new(inner)))
            }
            (Type::Set(x), Type::Set(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Set(Box::new(inner)))
            }
            (Type::Items(x), Type::Items(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Items(Box::new(inner)))
            }
            (Type::Optional(x), Type::Optional(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Optional(Box::new(inner)))
            }
            (Type::Task(x), Type::Task(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Task(Box::new(inner)))
            }
            (Type::Gen(x), Type::Gen(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Gen(Box::new(inner)))
            }
            (Type::Mutex(x), Type::Mutex(y)) => {
                let inner = self.unify(x, y)?;
                Ok(Type::Mutex(Box::new(inner)))
            }
            (Type::Dict(k1, v1), Type::Dict(k2, v2)) => {
                let k = self.unify(k1, k2)?;
                let v = self.unify(v1, v2)?;
                Ok(Type::Dict(Box::new(k), Box::new(v)))
            }
            (Type::GenericClass(n1, xs), Type::GenericClass(n2, ys))
                if n1 == n2 && xs.len() == ys.len() =>
            {
                let mut out = Vec::with_capacity(xs.len());
                for (x, y) in xs.iter().zip(ys.iter()) {
                    out.push(self.unify(x, y)?);
                }
                Ok(Type::GenericClass(n1.clone(), out))
            }
            (Type::Enum(n1, xs), Type::Enum(n2, ys)) if n1 == n2 && xs.len() == ys.len() => {
                let mut out = Vec::with_capacity(xs.len());
                for (x, y) in xs.iter().zip(ys.iter()) {
                    out.push(self.unify(x, y)?);
                }
                Ok(Type::Enum(n1.clone(), out))
            }
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                let mut out = Vec::with_capacity(xs.len());
                for (x, y) in xs.iter().zip(ys.iter()) {
                    out.push(self.unify(x, y)?);
                }
                Ok(Type::Tuple(out))
            }
            (Type::Fn(p1, r1), Type::Fn(p2, r2)) if p1.len() == p2.len() => {
                let mut out = Vec::with_capacity(p1.len());
                for (x, y) in p1.iter().zip(p2.iter()) {
                    out.push(self.unify(x, y)?);
                }
                let r = self.unify(r1, r2)?;
                Ok(Type::Fn(out, Box::new(r)))
            }
            _ => Err((ra, rb)),
        }
    }
}
