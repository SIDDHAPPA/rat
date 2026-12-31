//! Decorators, and what else Python programs write around classes and functions: the arguments of
//! `@dataclass`, `@cache`, abstract methods and functions with a decorator of their own.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};

/// The name of `f` itself in `@decorator def f()`.
pub const PLAIN: &str = "__rat_plain_";
const CACHE: &str = "__rat_cache_";
/// The results that `lru_cache` keeps.
const RECENT: &str = "functools__Recent";
/// The message of the error in the body of an abstract method.
pub const ABSTRACT: &str = "__rat_abstract";

pub struct Decorator {
    /// Without the module: `cache` for `@functools.cache`.
    pub name: String,
    /// Is it `@area.setter`?
    pub is_setter: bool,
    pub args: Vec<CallArg>,
    pub expr: Expr,
    pub span: Span,
}

impl Decorator {
    pub fn new(expr: Expr, span: Span) -> Result<Decorator, Diagnostic> {
        let (callee, args) = match &expr.kind {
            ExprKind::Call { callee, args } => (callee.as_ref(), args.clone()),
            _ => (&expr, Vec::new()),
        };
        let (name, is_setter) = match &callee.kind {
            ExprKind::Name(n) => (n.clone(), false),
            ExprKind::Attr { value, name } => match &value.kind {
                ExprKind::Name(n) if name == "setter" => (n.clone(), true),
                _ => (name.clone(), false),
            },
            _ => return Err(Diagnostic::new("expected the name of a decorator", span)),
        };
        Ok(Decorator { name, is_setter, args, expr, span })
    }
}

pub struct Maker<'a> {
    pub next_id: &'a mut u32,
    pub span: Span,
}

impl Maker<'_> {
    pub fn id(&mut self) -> NodeId {
        *self.next_id += 1;
        NodeId(*self.next_id - 1)
    }

    pub fn expr(&mut self, kind: ExprKind) -> Expr {
        Expr { id: self.id(), kind, span: self.span }
    }

    pub fn stmt(&mut self, kind: StmtKind) -> Stmt {
        Stmt { id: self.id(), kind, span: self.span }
    }

    pub fn name(&mut self, name: &str) -> Expr {
        self.expr(ExprKind::Name(name.to_string()))
    }

    pub fn call(&mut self, function: &str, args: Vec<Expr>) -> Expr {
        let callee = Box::new(self.name(function));
        let span = self.span;
        let args = args.into_iter().map(|value| CallArg { name: None, value, span }).collect();
        self.expr(ExprKind::Call { callee, args })
    }

    pub fn assign(&mut self, target: Expr, ann: Option<TypeAnn>, value: Expr) -> Stmt {
        self.stmt(StmtKind::Assign { target, ann, value })
    }

    fn named(&self, name: &str) -> TypeAnn {
        TypeAnn { kind: TypeAnnKind::Named(name.to_string()), span: self.span }
    }

    fn generic(&self, name: &str, args: Vec<TypeAnn>) -> TypeAnn {
        TypeAnn { kind: TypeAnnKind::Generic(name.to_string(), args), span: self.span }
    }

    fn method(&mut self, like: &ClassDef, name: &str, other: &str, ret: &str, value: Expr) -> FnDef {
        let args: Vec<TypeAnn> = like.type_params.iter().map(|p| self.named(&p.name)).collect();
        let own = if args.is_empty() { self.named(&like.name) } else { self.generic(&like.name, args) };
        let span = self.span;
        let body = vec![self.stmt(StmtKind::Return(Some(value)))];
        FnDef {
            id: self.id(),
            name: name.to_string(),
            is_async: false,
            is_generator: false,
            type_params: Vec::new(),
            params: vec![
                Param { id: self.id(), name: "self".to_string(), ann: None, default: None, span },
                Param { id: self.id(), name: other.to_string(), ann: Some(own), default: None, span },
            ],
            ret_ann: Some(self.named(ret)),
            body,
            span,
            name_span: span,
            shares: Vec::new(),
            needs: Vec::new(),
            outer_type_params: Vec::new(),
        }
    }
}

fn flag(a: &CallArg) -> Option<bool> {
    match a.value.kind {
        ExprKind::Bool(b) => Some(b),
        _ => None,
    }
}

/// `@dataclass(order=True)` and fields like `tags: list[str] = field(default_factory=list)`.
pub fn dataclass(c: &mut ClassDef, d: &Decorator, next_id: &mut u32) -> Result<(), Diagnostic> {
    let mut m = Maker { next_id, span: d.span };
    let mut is_ordered = false;
    for a in &d.args {
        match (a.name.as_deref(), flag(a)) {
            (Some("frozen"), Some(on)) => c.is_frozen = on,
            (Some("order"), Some(on)) => is_ordered = on,
            (Some("slots" | "kw_only" | "unsafe_hash"), Some(_)) | (Some("eq" | "repr" | "init"), Some(true)) => {}
            _ => {
                return Err(Diagnostic::new("this argument of `@dataclass` isn't supported in Rat yet", a.span)
                    .with_help("it can have `frozen=True` and `order=True`"));
            }
        }
    }
    let mut compared = Vec::new();
    for f in &mut c.fields {
        let mut is_compared = true;
        if let Some(ExprKind::Call { callee, args }) = f.default.as_ref().map(|d| &d.kind) {
            let is_field = match &callee.kind {
                ExprKind::Name(n) => n == "field",
                ExprKind::Attr { value, name } => {
                    name == "field" && matches!(&value.kind, ExprKind::Name(n) if n == "dataclasses")
                }
                _ => false,
            };
            if is_field {
                let args = args.clone();
                f.default = None;
                for a in args {
                    match (a.name.as_deref(), flag(&a)) {
                        (Some("default"), _) => f.default = Some(a.value),
                        (Some("default_factory"), _) => {
                            f.default = Some(made_by(a.value, &mut m));
                            f.is_made_each = true;
                        }
                        (Some("compare"), Some(on)) => is_compared = on,
                        (Some("init"), Some(false)) => {
                            let zero = zero(&f.ann, &mut m).ok_or_else(|| {
                                Diagnostic::new("`init=False` needs a `default` or `default_factory` here", a.span)
                            })?;
                            f.default.get_or_insert(zero);
                        }
                        (Some("repr" | "init" | "hash" | "kw_only"), Some(true)) => {}
                        _ => {
                            return Err(Diagnostic::new("this argument of `field` isn't supported in Rat yet", a.span)
                                .with_help("it can have `default`, `default_factory` and `compare`"));
                        }
                    }
                }
            }
        }
        if is_compared {
            compared.push(f.name.clone());
        }
    }
    let tuple = |m: &mut Maker, object: &str| {
        let items = compared
            .iter()
            .map(|name| {
                let value = Box::new(m.name(object));
                m.expr(ExprKind::Attr { value, name: name.clone() })
            })
            .collect::<Vec<_>>();
        match items.len() {
            1 => items.into_iter().next().unwrap_or_else(|| m.expr(ExprKind::None)),
            _ => m.expr(ExprKind::Tuple(items)),
        }
    };
    if compared.is_empty() {
        return Ok(());
    }
    let fields = c.fields.clone();
    add_init(c, &fields, &mut m);
    let mut methods = Vec::new();
    if is_ordered {
        methods.extend([
            ("__lt__", CmpOp::Lt),
            ("__le__", CmpOp::LtEq),
            ("__gt__", CmpOp::Gt),
            ("__ge__", CmpOp::GtEq),
        ]);
    }
    if compared.len() < c.fields.len() {
        methods.push(("__eq__", CmpOp::Eq));
    }
    for (name, op) in methods {
        if c.methods.iter().any(|f| f.name == name) {
            continue;
        }
        let left = Box::new(tuple(&mut m, "self"));
        let right = tuple(&mut m, "other");
        let value = m.expr(ExprKind::Compare { left, ops: vec![(op, right)] });
        let method = m.method(c, name, "other", "bool", value);
        c.methods.push(method);
    }
    Ok(())
}

/// Makes the `__init__` that calls `__post_init__`, for a class with one of its own.
fn add_init(c: &mut ClassDef, fields: &[FieldDef], m: &mut Maker) {
    let has = |name: &str| c.methods.iter().any(|f| f.name == name);
    if has("__post_init__") && !has("__init__") {
        make_init(c, fields, m);
    }
}

/// Makes an `__init__` that sets `fields` and calls `__post_init__`.
pub fn make_init(c: &mut ClassDef, fields: &[FieldDef], m: &mut Maker) {
    let mut body = Vec::new();
    let mut params = vec![Param { id: m.id(), name: "self".to_string(), ann: None, default: None, span: m.span }];
    for f in fields {
        params.push(Param {
            id: m.id(),
            name: f.name.clone(),
            ann: Some(f.ann.clone()),
            default: f.default.as_ref().map(|d| crate::inherit::clone_expr_fresh(d, m.next_id)),
            span: f.span,
        });
        let value = Box::new(m.name("self"));
        let target = m.expr(ExprKind::Attr { value, name: f.name.clone() });
        let value = m.name(&f.name);
        body.push(m.assign(target, None, value));
    }
    let value = Box::new(m.name("self"));
    let callee = Box::new(m.expr(ExprKind::Attr { value, name: "__post_init__".to_string() }));
    let call = m.expr(ExprKind::Call { callee, args: Vec::new() });
    body.push(m.stmt(StmtKind::Expr(call)));
    let none = m.expr(ExprKind::None);
    let mut init = m.method(c, "__init__", "", "None", none);
    init.params = params;
    init.body = body;
    c.methods.insert(0, init);
}

/// Was `f` made by `make_init`?
pub fn is_made_init(f: &FnDef) -> bool {
    let calls_post = |e: &Expr| match &e.kind {
        ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Attr { name, .. } if name == "__post_init__"),
        _ => false,
    };
    // Written code isn't in the place of the whole function.
    f.name == "__init__" && f.body.last().is_some_and(|s| s.span == f.span && matches!(&s.kind, StmtKind::Expr(e) if calls_post(e)))
}

/// What `default_factory=factory` gives.
fn made_by(factory: Expr, m: &mut Maker) -> Expr {
    match factory.kind {
        ExprKind::Lambda { params, body } if params.is_empty() => *body,
        ExprKind::Name(n) if n == "list" => m.expr(ExprKind::List(Vec::new())),
        ExprKind::Name(n) if n == "dict" => m.expr(ExprKind::Dict(Vec::new())),
        _ => {
            let kind = ExprKind::Call { callee: Box::new(factory), args: Vec::new() };
            m.expr(kind)
        }
    }
}

fn zero(ann: &TypeAnn, m: &mut Maker) -> Option<Expr> {
    let kind = match &ann.kind {
        TypeAnnKind::Named(n) => match n.as_str() {
            "int" => ExprKind::Int(0),
            "float" => ExprKind::Float(0.0),
            "str" => ExprKind::Str(String::new()),
            "bool" => ExprKind::Bool(false),
            _ => return None,
        },
        TypeAnnKind::Generic(n, _) => match n.as_str() {
            "list" | "List" => ExprKind::List(Vec::new()),
            "dict" | "Dict" => ExprKind::Dict(Vec::new()),
            "set" | "Set" => return Some(m.call("set", Vec::new())),
            "Optional" => ExprKind::None,
            _ => return None,
        },
        _ => return None,
    };
    Some(m.expr(kind))
}

/// Makes `f` raise an error that `is_abstract` finds.
pub fn make_abstract(f: &mut FnDef, next_id: &mut u32) {
    let mut m = Maker { next_id, span: f.name_span };
    let message = m.expr(ExprKind::Str(ABSTRACT.to_string()));
    let error = m.call("NotImplementedError", vec![message]);
    f.body = vec![m.stmt(StmtKind::Raise(Some(error), None))];
    f.is_generator = false;
}

pub fn is_abstract(f: &FnDef) -> bool {
    let [Stmt { kind: StmtKind::Raise(Some(e), _), .. }] = f.body.as_slice() else { return false };
    let ExprKind::Call { args, .. } = &e.kind else { return false };
    matches!(args.as_slice(), [a] if matches!(&a.value.kind, ExprKind::Str(s) if s == ABSTRACT))
}

/// What stands for a decorated function, in this order.
pub struct Decorated {
    pub before: Vec<Stmt>,
    pub functions: Vec<FnDef>,
    pub after: Vec<Stmt>,
    /// Does it use the module `functools`?
    pub needs_functools: bool,
}

pub fn function(mut f: FnDef, decorators: Vec<Decorator>, next_id: &mut u32) -> Result<Decorated, Diagnostic> {
    let mut all = Decorated { before: Vec::new(), functions: Vec::new(), after: Vec::new(), needs_functools: false };
    let mut own = Vec::new();
    for d in decorators {
        match d.name.as_str() {
            "wraps" => {}
            "cache" | "lru_cache" if own.is_empty() => {
                f = cached(f, &d, &mut all, next_id)?;
            }
            _ => own.push(d),
        }
    }
    if own.is_empty() {
        all.functions.push(f);
        return Ok(all);
    }
    let mut m = Maker { next_id, span: own[0].span };
    let name = f.name.clone();
    f.name = format!("{}{}", PLAIN, name);
    let mut value = m.name(&f.name);
    for d in own.into_iter().rev() {
        let span = d.span;
        let args = vec![CallArg { name: None, value, span }];
        value = m.expr(ExprKind::Call { callee: Box::new(d.expr), args });
    }
    let target = m.name(&name);
    let assign = m.assign(target, None, value);
    all.functions.push(f);
    all.after.push(assign);
    Ok(all)
}

/// ```python
/// cache_f: dict[tuple[int, int], int] = {}
/// def plain_f(a, b): ...
/// def f(a: int, b: int) -> int:
///     if (a, b) not in cache_f:
///         cache_f[(a, b)] = plain_f(a, b)
///     return cache_f[(a, b)]
/// ```
fn cached(f: FnDef, d: &Decorator, all: &mut Decorated, next_id: &mut u32) -> Result<FnDef, Diagnostic> {
    let mut m = Maker { next_id, span: d.span };
    let types: Option<Vec<TypeAnn>> = f.params.iter().map(|p| p.ann.clone()).collect();
    let (Some(mut types), Some(ret)) = (types, f.ret_ann.clone()) else {
        return Err(Diagnostic::new(format!("`@{}` needs the types of the parameters and the result", d.name), d.span)
            .with_help(format!("write them, e.g. `def {}(n: int) -> int:`", f.name)));
    };
    if f.is_async || f.is_generator || !f.type_params.is_empty() {
        return Err(Diagnostic::new(format!("`@{}` only works for ordinary functions", d.name), d.span));
    }
    let can_change = |t: &&TypeAnn| {
        matches!(&t.kind, TypeAnnKind::Generic(n, _) if matches!(n.as_str(), "list" | "List" | "dict" | "Dict" | "set" | "Set"))
    };
    if let Some(t) = types.iter().find(can_change) {
        return Err(Diagnostic::new(format!("`@{}` can't remember results for a list, dict or set", d.name), t.span)
            .with_help("use a tuple instead, e.g. `tuple[int, int]`"));
    }
    let key_type = match types.len() {
        0 => m.named("int"),
        1 => types.remove(0),
        _ => m.generic("tuple", types),
    };
    let key = |m: &mut Maker| {
        let mut names: Vec<Expr> = f.params.iter().map(|p| m.name(&p.name)).collect();
        match names.len() {
            0 => m.expr(ExprKind::Int(0)),
            1 => names.remove(0),
            _ => m.expr(ExprKind::Tuple(names)),
        }
    };
    let cache = format!("{}{}", CACHE, f.name);
    let plain = format!("{}{}", PLAIN, f.name);
    let at = |m: &mut Maker| {
        let (value, index) = (Box::new(m.name(&cache)), Box::new(key(m)));
        m.expr(ExprKind::Index { value, index })
    };

    if let Some(size) = most_results(d, &mut m)? {
        all.needs_functools = true;
        return Ok(recent(&f, size, vec![key_type, ret], key, all, m));
    }

    let target = m.name(&cache);
    let empty = m.expr(ExprKind::Dict(Vec::new()));
    let ann = m.generic("dict", vec![key_type, ret]);
    all.before.push(m.assign(target, Some(ann), empty));

    let left = Box::new(key(&mut m));
    let right = m.name(&cache);
    let is_new = m.expr(ExprKind::Compare { left, ops: vec![(CmpOp::NotIn, right)] });
    let args = f.params.iter().map(|p| m.name(&p.name)).collect();
    let value = m.call(&plain, args);
    let target = at(&mut m);
    let store = m.assign(target, None, value);
    let check = m.stmt(StmtKind::If { branches: vec![(is_new, vec![store])], else_body: None });
    let value = at(&mut m);
    let give = m.stmt(StmtKind::Return(Some(value)));
    let params = f.params.iter().map(|p| Param { id: m.id(), ..p.clone() }).collect();
    let outer = FnDef { id: m.id(), params, body: vec![check, give], ..f.clone() };
    all.functions.push(FnDef { name: plain, ..f });
    Ok(outer)
}

/// How many results `@lru_cache` keeps, or None for all.
fn most_results(d: &Decorator, m: &mut Maker) -> Result<Option<Expr>, Diagnostic> {
    if d.name == "cache" {
        return Ok(None);
    }
    let mut size = None;
    for (i, a) in d.args.iter().enumerate() {
        match (i, a.name.as_deref()) {
            (0, None) | (_, Some("maxsize")) => size = Some(a.value.clone()),
            // Arguments of different types can't be mixed up in Rat.
            (1, None) | (_, Some("typed")) => {}
            _ => {
                return Err(Diagnostic::new("`lru_cache` has no such argument", a.span)
                    .with_help("it can have `maxsize` and `typed`"));
            }
        }
    }
    Ok(match size {
        Some(Expr { kind: ExprKind::None, .. }) => None,
        Some(size) => Some(size),
        None => Some(m.expr(ExprKind::Int(128))),
    })
}

/// ```python
/// cache_f: Recent[tuple[int, int], int] = Recent(size)
/// def plain_f(a, b): ...
/// def f(a: int, b: int) -> int:
///     found_f = cache_f.find((a, b))
///     if found_f is not None:
///         return found_f[0]
///     value_f = plain_f(a, b)
///     cache_f.keep((a, b), value_f)
///     return value_f
/// ```
fn recent(
    f: &FnDef,
    size: Expr,
    types: Vec<TypeAnn>,
    key: impl Fn(&mut Maker) -> Expr,
    all: &mut Decorated,
    mut m: Maker,
) -> FnDef {
    let cache = format!("{}{}", CACHE, f.name);
    let plain = format!("{}{}", PLAIN, f.name);
    let found = format!("{}found_{}", CACHE, f.name);
    let result = format!("{}value_{}", CACHE, f.name);
    let on_cache = |m: &mut Maker, method: &str, args: Vec<Expr>| {
        let value = Box::new(m.name(&cache));
        let callee = Box::new(m.expr(ExprKind::Attr { value, name: method.to_string() }));
        let span = m.span;
        let args = args.into_iter().map(|value| CallArg { name: None, value, span }).collect();
        m.expr(ExprKind::Call { callee, args })
    };

    let target = m.name(&cache);
    let ann = m.generic(RECENT, types);
    let empty = m.call(RECENT, vec![size]);
    all.before.push(m.assign(target, Some(ann), empty));

    let mut body = Vec::new();
    let wanted = key(&mut m);
    let value = on_cache(&mut m, "find", vec![wanted]);
    let target = m.name(&found);
    body.push(m.assign(target, None, value));
    let (left, right) = (Box::new(m.name(&found)), m.expr(ExprKind::None));
    let is_known = m.expr(ExprKind::Compare { left, ops: vec![(CmpOp::IsNot, right)] });
    let (value, index) = (Box::new(m.name(&found)), Box::new(m.expr(ExprKind::Int(0))));
    let known = m.expr(ExprKind::Index { value, index });
    let give = m.stmt(StmtKind::Return(Some(known)));
    body.push(m.stmt(StmtKind::If { branches: vec![(is_known, vec![give])], else_body: None }));
    let args = f.params.iter().map(|p| m.name(&p.name)).collect();
    let value = m.call(&plain, args);
    let target = m.name(&result);
    body.push(m.assign(target, None, value));
    let args = vec![key(&mut m), m.name(&result)];
    let keep = on_cache(&mut m, "keep", args);
    body.push(m.stmt(StmtKind::Expr(keep)));
    let value = m.name(&result);
    body.push(m.stmt(StmtKind::Return(Some(value))));

    let params = f.params.iter().map(|p| Param { id: m.id(), ..p.clone() }).collect();
    let outer = FnDef { id: m.id(), params, body, ..f.clone() };
    all.functions.push(FnDef { name: plain, ..f.clone() });
    outer
}
