pub mod assign;
pub mod builtins;
pub mod callables;
pub mod calls;
pub mod changes;
pub mod infer;
pub mod modes;
pub mod moves;
pub mod rewrite;

use crate::scope::original_names;
use crate::ast::{BinOp, CrateSpec, Expr, ExprKind, NodeId, Program, Stmt, TypeParam};
use crate::diagnostics::{Diagnostic, Span};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

pub const TOPLEVEL_ID: NodeId = NodeId(u32::MAX);
/// Where `Typed::locals` has the top-level variables that functions use too.
pub const GLOBALS_ID: NodeId = NodeId(u32::MAX - 1);

pub const BUILTIN_EXCEPTIONS: &[&str] = &[
    "Exception",
    "ArithmeticError",
    "ZeroDivisionError",
    "OverflowError",
    "LookupError",
    "IndexError",
    "KeyError",
    "ValueError",
    "TypeError",
    "RuntimeError",
    "NameError",
    "AssertionError",
    "NotImplementedError",
    "RecursionError",
    "OSError",
    "IOError",
    "FileNotFoundError",
    "EOFError",
    "StopIteration",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamMode {
    Owned,
    Borrow,
    BorrowMut,
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct FuncSig {
    pub key: String,
    pub name: String,
    pub is_async: bool,
    /// Has it a `yield`? Then `ret` is the `Type::Gen` that a call gives.
    pub is_generator: bool,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<ParamInfo>, // excludes `self`
    pub ret: Type,
    pub ret_annotated: bool,
    pub param_modes: Vec<ParamMode>,
    pub is_method: bool,
    pub has_self: bool,
    pub self_mut: bool,
    pub class_name: Option<String>,
    pub extern_rust_path: Option<String>,
    /// For a function that was inside another one: the shared variables and type parameters that
    /// come from there.
    pub needs: Vec<String>,
    pub outer_type_params: Vec<TypeParam>,
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct ClassInfo {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub base: Option<String>,
    pub fields: Vec<FieldInfo>,
    pub methods: Vec<String>,
    pub has_init: bool,
    pub has_str: bool,
}

#[derive(Clone, Debug)]
pub struct ProtocolMethodInfo {
    pub name: String,
    pub params: Vec<ParamInfo>,
    pub ret: Type,
    pub self_mut: bool,
    pub param_modes: Vec<ParamMode>,
}

#[derive(Clone, Debug)]
pub struct ProtocolInfo {
    pub name: String,
    pub methods: Vec<ProtocolMethodInfo>,
}

#[derive(Clone, Debug)]
pub struct EnumVariantInfo {
    pub name: String,
    pub fields: Vec<(String, Type, bool)>, // (field_name, ty, is_boxed)
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<EnumVariantInfo>,
    /// The variant for values that aren't set yet; making it needs no other value of this enum.
    pub default_variant: usize,
    pub methods: Vec<String>,
    pub has_str: bool,
}

#[derive(Clone, Debug)]
pub enum CallKind {
    UserFn(String),
    ExternFn { rust_path: String },
    ClassInit(String),     // has __init__
    ClassFieldInit(String), // direct field construction
    ClassMethod { class_name: String, method: String },
    EnumVariant { enum_name: String, variant: String },
    EnumMethod { enum_name: String, method: String },
    ProtocolMethod { protocol: String, method: String },
    BuiltinMethod { method: String },
    Builtin(String),
    CallableValue,
    /// `isinstance` with these classes and built-in types.
    IsInstance { targets: Vec<String> },
    Spawn(String),
    TaskJoin,
    MutexNew,
    MutexGet,
    MutexSet,
    MathFn(String),
    FileMethod(String),
    OsFn(String),
    SysFn(String),
}

#[derive(Clone, Debug)]
pub struct CallInfo {
    pub kind: CallKind,
    /// Maps each callee parameter index to an index in `Call.args` (None => use default).
    pub arg_map: Vec<Option<usize>>,
}

#[derive(Clone, Debug)]
pub enum AttrKind {
    Field,
    MathConst(String),
    SysArgv,
    EnumUnitVariant { enum_name: String, variant: String },
}

impl CallKind {
    /// The key of the function of the program that this calls.
    pub fn function_key(&self) -> Option<String> {
        match self {
            CallKind::UserFn(f) => Some(f.clone()),
            CallKind::ClassInit(c) => Some(format!("{}::__init__", c)),
            CallKind::ClassMethod { class_name: c, method } | CallKind::EnumMethod { enum_name: c, method } => {
                Some(format!("{}::{}", c, method))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ImportInfo {
    pub math_alias: Option<String>,
    pub math_from: HashMap<String, String>, // local name -> math item name
    pub os_alias: Option<String>,
    pub os_from: HashMap<String, String>,
    pub sys_alias: Option<String>,
    pub sys_from: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Typed {
    pub node_types: HashMap<NodeId, Type>,
    pub func_sigs: HashMap<String, FuncSig>,
    pub classes: HashMap<String, ClassInfo>,
    pub enums: HashMap<String, EnumInfo>,
    pub locals: HashMap<NodeId, HashMap<String, Type>>,
    pub call_info: HashMap<NodeId, CallInfo>,
    /// The type each call argument is passed as. In generic calls, `T` is filled in.
    pub arg_types: HashMap<NodeId, Type>,
    pub attr_info: HashMap<NodeId, AttrKind>,
    /// Uses of a `T | None` variable or field where it can't be None.
    pub narrowed: HashSet<NodeId>,
    /// Uses of a variable after `isinstance`: its own type (without `| None`) and the class.
    pub narrowed_class: HashMap<NodeId, (Type, String)>,
    /// Uses of a variable or field of type `int | str` and so on where it can only be one of these:
    /// the whole type (without `| None`) and the one.
    pub narrowed_union: HashMap<NodeId, (Type, Type)>,
    pub moved_nodes: HashSet<NodeId>,
    pub fn_values: HashMap<NodeId, String>,
    /// Parameters that functions inside this one change, and that also get a new value.
    pub unclear_params: HashMap<String, Span>,
    pub lambda_captures: HashMap<NodeId, Vec<(String, Type)>>,
    /// None means that any `Callable` might change its arguments, which is how calls are written.
    pub callables: Option<callables::Callables>,
    /// Keys of functions that might call themselves (see `calls::find_recursive`).
    pub recursive_fns: HashSet<String>,
    /// Keys of methods whose every `return` is `return self`.
    pub returns_self: HashSet<String>,
    /// Parameters, by function, that are changed in place and also given new values.
    pub rebound_params: HashMap<String, HashSet<String>>,
    pub user_exceptions: Vec<(String, String)>,
    pub dyn_classes: HashSet<String>,
    pub class_descendants: HashMap<String, Vec<String>>,
    pub class_bases: HashMap<String, Option<String>>,
    pub protocols: HashMap<String, ProtocolInfo>,
    pub protocol_impls: HashMap<String, Vec<String>>,
    pub imports: ImportInfo,
    pub crate_deps: Vec<(String, CrateSpec)>,
    pub has_toplevel_stmts: bool,
    pub toplevel_vars: HashSet<String>,
    /// `a + b` on classes: the method call it stands for (see `rewrite`).
    pub operator_calls: HashMap<NodeId, Expr>,
    /// Reads of a property, and its name.
    pub property_reads: HashMap<NodeId, String>,
    /// `a += b` on classes: the assignment it stands for.
    pub operator_stmts: HashMap<NodeId, Stmt>,
    /// Calls of `__iadd__` and the like that stand for `a += b`.
    pub in_place_calls: Vec<(NodeId, Span)>,
    /// The parsed template of each `"...".format(...)` call.
    pub formats: HashMap<NodeId, Vec<FormatPart>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FormatPart {
    Text(String),
    /// `{}`, `{0}` or `{name:>5}`: which argument of the call, and the format spec.
    Arg(usize, String),
}

/// The methods for `a op b`: the one of `a`, and the one of `b` that is asked if `a` has none.
pub fn operator_methods(op: BinOp) -> Option<(&'static str, &'static str)> {
    Some(match op {
        BinOp::Add => ("__add__", "__radd__"),
        BinOp::Sub => ("__sub__", "__rsub__"),
        BinOp::Mul => ("__mul__", "__rmul__"),
        BinOp::Div => ("__truediv__", "__rtruediv__"),
        BinOp::FloorDiv => ("__floordiv__", "__rfloordiv__"),
        BinOp::Mod => ("__mod__", "__rmod__"),
        BinOp::Pow => ("__pow__", "__rpow__"),
        BinOp::BitOr => ("__or__", "__ror__"),
        BinOp::BitXor => ("__xor__", "__rxor__"),
        BinOp::BitAnd => ("__and__", "__rand__"),
        BinOp::Shl => ("__lshift__", "__rlshift__"),
        BinOp::Shr => ("__rshift__", "__rrshift__"),
        BinOp::Or | BinOp::And => return None,
    })
}

/// Methods that decide how values of a class compare.
pub const COMPARE_METHODS: &[&str] = &["__eq__", "__ne__", "__lt__", "__le__", "__gt__", "__ge__"];

/// Methods that Rat calls by itself, through a shared reference: they can't modify `self`.
pub fn is_read_only_method(name: &str) -> bool {
    matches!(name, "__str__" | "__repr__" | "__len__") || COMPARE_METHODS.contains(&name)
}

/// The methods that can answer `a < b` and so on: the operator's own one, and the one that
/// is asked with the operands swapped.
pub fn order_methods(op: crate::ast::CmpOp) -> Option<(&'static str, &'static str)> {
    use crate::ast::CmpOp;
    match op {
        CmpOp::Lt => Some(("__lt__", "__gt__")),
        CmpOp::Gt => Some(("__gt__", "__lt__")),
        CmpOp::LtEq => Some(("__le__", "__ge__")),
        CmpOp::GtEq => Some(("__ge__", "__le__")),
        _ => None,
    }
}

/// The types stored directly inside a value of type `ty`, as names of the Rust types.
fn direct_parts(ty: &Type, typed: &Typed, out: &mut Vec<String>) {
    match ty {
        Type::Class(c) if typed.dyn_classes.contains(c) => out.push(format!("{}Dyn", c)),
        Type::Protocol(p) => out.push(format!("{}ProtoDyn", p)),
        Type::Class(c) => out.push(c.clone()),
        Type::GenericClass(n, args) | Type::Enum(n, args) => {
            out.push(n.clone());
            args.iter().for_each(|t| direct_parts(t, typed, out));
        }
        Type::Tuple(ts) => ts.iter().for_each(|t| direct_parts(t, typed, out)),
        Type::Optional(t) if !matches!(**t, Type::Class(_) | Type::GenericClass(_, _)) => {
            direct_parts(t, typed, out)
        }
        _ => {}
    }
}

/// Does a value of type `outer` hold one of type `inner` inside itself, not behind a pointer?
/// `parts` comes from `Typed::by_value_parts`.
pub fn holds_by_value(parts: &HashMap<String, Vec<String>>, outer: &str, inner: &str) -> bool {
    let mut seen = HashSet::new();
    let mut todo = vec![outer];
    while let Some(t) = todo.pop() {
        for part in parts.get(t).into_iter().flatten() {
            if part == inner {
                return true;
            }
            if seen.insert(part) {
                todo.push(part);
            }
        }
    }
    false
}

impl Typed {
    /// Is the variable or field `id` used here as something more specific than its own type?
    pub fn is_specific(&self, id: &NodeId) -> bool {
        self.narrowed_class.contains_key(id) || self.narrowed_union.contains_key(id)
    }

    fn implements(&self, class: &str, protocol: &str) -> bool {
        self.protocol_impls.get(protocol).is_some_and(|v| v.iter().any(|c| c == class))
    }

    /// Can `isinstance(x, target)` be true for an `x` of type `ty`, and must it be?
    pub fn instance_of(&self, ty: &Type, target: &str) -> (bool, bool) {
        let is_it = |c: &str| self.is_subtype(c, target) || self.implements(c, target);
        let all_of = |classes: Vec<&String>| {
            let some = classes.iter().any(|c| is_it(c));
            (some, some && classes.iter().all(|c| is_it(c)))
        };
        match ty {
            Type::Class(c) | Type::GenericClass(c, _) => {
                let subclasses = self.class_descendants.get(c).into_iter().flatten();
                all_of(std::iter::once(c).chain(subclasses).collect())
            }
            Type::Protocol(p) if p == target => (true, true),
            Type::Protocol(p) => all_of(self.protocol_impls.get(p).into_iter().flatten().collect()),
            Type::Enum(e, _) => (e == target, e == target),
            Type::Union(ts) => {
                let each: Vec<_> = ts.iter().map(|t| self.instance_of(t, target)).collect();
                (each.iter().any(|e| e.0), each.iter().all(|e| e.1))
            }
            t => (t.is_builtin(target), t.is_builtin(target)),
        }
    }

    /// Which of the types `members` does a value of type `got` get in their union?
    pub fn member_for<'t>(&self, members: &'t [Type], got: &Type) -> Option<&'t Type> {
        let find = |fits: &dyn Fn(&Type) -> bool| members.iter().find(|m| fits(m));
        find(&|m| m == got)
            .or_else(|| {
                find(&|m| matches!((m, got), (Type::Class(m), Type::Class(c)) if self.is_subtype(c, m)))
            })
            .or_else(|| {
                find(&|m| matches!((m, got), (Type::Protocol(p), Type::Class(c)) if self.implements(c, p)))
            })
            .or_else(|| find(&|m| *m == Type::Float && *got == Type::Int))
            .or_else(|| {
                let kind = got.builtin_name().filter(|_| got.has_unresolved_var())?;
                find(&|m| m.builtin_name() == Some(kind))
            })
    }

    /// Can a value of type `got` be used where a `want` is needed?
    pub fn converts(&self, got: &Type, want: &Type) -> bool {
        match (got, want) {
            (Type::Union(ts), _) => ts.iter().all(|t| self.converts(t, want)),
            (_, Type::Union(ts)) => self.member_for(ts, got).is_some(),
            _ => self.member_for(std::slice::from_ref(want), got).is_some(),
        }
    }

    /// The generated enums for "a class or its subclasses" and for protocols, and their classes.
    pub fn holders(&self) -> Vec<(String, Vec<String>)> {
        let mut holders: Vec<(String, Vec<String>)> = Vec::new();
        for c in &self.dyn_classes {
            let mut classes = self.class_descendants.get(c).cloned().unwrap_or_default();
            classes.push(c.clone());
            holders.push((format!("{}Dyn", c), classes));
        }
        for p in self.protocols.keys() {
            let classes = self.protocol_impls.get(p).cloned().unwrap_or_default();
            holders.push((format!("{}ProtoDyn", p), classes));
        }
        holders
    }

    /// The types that each generated type holds inside itself.
    pub fn by_value_parts(&self) -> HashMap<String, Vec<String>> {
        let mut parts: HashMap<String, Vec<String>> = HashMap::new();
        for (name, class) in &self.classes {
            let out = parts.entry(name.clone()).or_default();
            class.fields.iter().for_each(|f| direct_parts(&f.ty, self, out));
        }
        for (name, e) in &self.enums {
            let out = parts.entry(name.clone()).or_default();
            for (_, ty, is_boxed) in e.variants.iter().flat_map(|v| &v.fields) {
                if !is_boxed {
                    direct_parts(ty, self, out);
                }
            }
        }
        parts.extend(self.holders());
        parts
    }

    fn methods_of(&self, type_name: &str) -> &[String] {
        if let Some(c) = self.classes.get(type_name) {
            &c.methods
        } else if let Some(e) = self.enums.get(type_name) {
            &e.methods
        } else {
            &[]
        }
    }

    pub fn has_method(&self, type_name: &str, method: &str) -> bool {
        self.methods_of(type_name).iter().any(|m| m == method)
    }

    /// The comparison methods that a class or enum defines.
    pub fn compare_methods(&self, type_name: &str) -> HashSet<&'static str> {
        COMPARE_METHODS
            .iter()
            .copied()
            .filter(|m| self.has_method(type_name, m))
            .collect()
    }

    /// `c.add(1)` gives back `c` itself if `add` ends in `return self`: the receiver `c`.
    pub fn returned_receiver<'e>(&self, expr: &'e Expr) -> Option<&'e Expr> {
        let ExprKind::Call { callee, .. } = &expr.kind else {
            return None;
        };
        let ExprKind::Attr { value, .. } = &callee.kind else {
            return None;
        };
        match &self.call_info.get(&expr.id)?.kind {
            CallKind::ClassMethod { class_name, method }
                if self.returns_self.contains(&format!("{}::{}", class_name, method)) =>
            {
                Some(value)
            }
            _ => None,
        }
    }

    /// The variable that changes when the object `expr` is modified in place.
    pub fn place_root<'e>(&self, expr: &'e Expr) -> Option<&'e str> {
        match &expr.kind {
            ExprKind::Name(n) => Some(n.as_str()),
            ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => self.place_root(value),
            ExprKind::Call { .. } => self.place_root(self.returned_receiver(expr)?),
            _ => None,
        }
    }

    pub fn is_subtype(&self, sub: &str, sup: &str) -> bool {
        let mut cur = Some(sub.to_string());
        while let Some(c) = cur {
            if c == sup {
                return true;
            }
            cur = self.class_bases.get(&c).and_then(|b| b.clone());
        }
        false
    }
}

/// Functions, classes and enums need different names.
fn check_unique_items(program: &Program) -> Result<(), Vec<Diagnostic>> {
    use crate::ast::TopItem;
    let mut seen = HashSet::new();
    let mut diags = Vec::new();
    for item in &program.items {
        let (kind, name, span) = match item {
            TopItem::Func(f) => ("function", &f.name, f.name_span),
            TopItem::ExternFunc(f) => ("function", &f.name, f.name_span),
            TopItem::Class(c) => ("class", &c.name, c.span),
            TopItem::Enum(e) => ("enum", &e.name, e.name_span),
            _ => continue,
        };
        if !seen.insert(name) {
            let shown = crate::types::unmangle_display(name);
            let msg = format!("{} `{}` is defined more than once", kind, shown);
            diags.push(Diagnostic::new(msg, span));
        }
    }
    if diags.is_empty() {
        Ok(())
    } else {
        Err(diags)
    }
}

pub fn check(program: &mut Program) -> Result<Typed, Vec<Diagnostic>> {
    check_program(program).map_err(|mut diags| {
        for d in &mut diags {
            d.message = original_names(&d.message);
            d.help = d.help.take().map(|h| original_names(&h));
        }
        // The value of a constant is checked where it is and again for the functions that read it.
        let mut seen = HashSet::new();
        diags.retain(|d| seen.insert((d.span.file, d.span.line, d.span.col, d.message.clone())));
        diags
    })
}

fn check_program(program: &mut Program) -> Result<Typed, Vec<Diagnostic>> {
    check_unique_items(program)?;
    let mut typed = infer::infer_program(program)?;
    rewrite::apply_operators(program, &typed);
    let program = &*program;
    typed.returns_self = calls::find_returns_self(program, &typed);
    // What the program really changes, as far as that can be known.
    let mut lost_changes = Vec::new();
    typed.callables = Some(callables::trace(program, &typed));
    modes::analyze_modes(program, &mut typed);
    calls::check_lost_changes(program, &typed, &mut lost_changes);
    typed.callables = None;
    typed.unclear_params.clear();
    modes::analyze_modes(program, &mut typed);
    moves::analyze_moves(program, &mut typed);
    typed.recursive_fns = calls::find_recursive(program, &typed);

    // Definite assignment checks for every function, method, and top-level script.
    let mut diags = Vec::new();
    for (id, span) in &typed.in_place_calls {
        let key = match typed.call_info.get(id).map(|c| &c.kind) {
            Some(
                CallKind::ClassMethod {
                    class_name: owner,
                    method,
                }
                | CallKind::EnumMethod {
                    enum_name: owner,
                    method,
                },
            ) => format!("{}::{}", owner, method),
            _ => continue,
        };
        if !typed.returns_self.contains(&key) {
            let method = key.rsplit("::").next().unwrap_or_default();
            diags.push(
                Diagnostic::new(format!("`{}` must always end with `return self`", method), *span)
                    .with_help("to make a new value instead, define the method without the `i`"),
            );
        }
    }
    calls::check_mutation(program, &typed, &mut diags);
    diags.extend(lost_changes);
    calls::check_async_changes(program, &typed, &mut diags);
    calls::check_shared_changes(program, &typed, &mut diags);
    for item in &program.items {
        let (owner, fns) = match item {
            crate::ast::TopItem::Func(f) => (None, std::slice::from_ref(f)),
            crate::ast::TopItem::Class(c) if typed.classes.contains_key(&c.name) => {
                (Some(&c.name), c.methods.as_slice())
            }
            crate::ast::TopItem::Enum(e) => (Some(&e.name), e.methods.as_slice()),
            _ => continue,
        };
        for f in fns {
            let init: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
            let reaches_end = assign::check_definite_assignment(&f.body, init, &mut diags);
            let key = match owner {
                Some(o) => format!("{}::{}", o, f.name),
                None => f.name.clone(),
            };
            let Some(sig) = typed.func_sigs.get(&key) else {
                continue;
            };
            let returns_value =
                !sig.is_generator && !matches!(sig.ret, Type::None | Type::Unknown | Type::Optional(_) | Type::Var(_));
            if reaches_end && returns_value && !f.name.starts_with("__rat_super_") {
                diags.push(
                    Diagnostic::new(
                        format!("`{}` can reach its end without returning a value", f.name),
                        f.name_span,
                    )
                    .with_help(format!(
                        "return a value of type `{}` there, or raise an error",
                        sig.ret.display()
                    )),
                );
            }
        }
    }
    let top_stmts: Vec<crate::ast::Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            crate::ast::TopItem::Stmt(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        assign::check_definite_assignment(&top_stmts, HashSet::new(), &mut diags);
    }

    if diags.is_empty() {
        Ok(typed)
    } else {
        Err(diags)
    }
}
