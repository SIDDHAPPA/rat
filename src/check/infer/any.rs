//! `Any`: values whose type is known only when the program runs.
//!
//! An operation on such a value becomes a call of a hidden built-in function, which looks at the
//! type of the value and does what Python does. See `runtime/any.rs`.

use super::operators::has_call;
use super::*;
use crate::parser::{ANY, DOTS, PART, SET_SLICE};

/// Methods that only `str` has. They run on the text inside.
const TEXT_METHODS: &[&str] = &[
    "upper", "lower", "strip", "lstrip", "rstrip", "split", "rsplit", "splitlines", "join", "replace", "startswith",
    "endswith", "find", "rfind", "rindex", "isdigit", "isalpha", "isalnum", "isspace", "isupper", "islower", "title",
    "capitalize", "swapcase", "center", "ljust", "rjust", "zfill", "encode", "format", "partition", "rpartition",
    "removeprefix", "removesuffix", "isnumeric", "isdecimal", "casefold", "expandtabs", "translate",
];

/// Methods of lists, dicts and sets.
const METHODS: &[&str] = &[
    "get", "keys", "values", "items", "setdefault", "pop", "update", "clear", "copy", "append", "extend", "insert",
    "remove", "index", "count", "reverse", "sort", "add", "discard",
];

/// Does `ty` have an `Any` somewhere inside?
pub(super) fn has_any(ty: &Type) -> bool {
    ty.replaced(&|t| (*t == Type::Any).then_some(Type::Unknown)) != *ty
}

/// Is this a class that a Python function can get as an argument?
fn is_python_type(name: &str) -> bool {
    matches!(name, "int" | "float" | "str" | "bool" | "bytes" | "list" | "dict" | "set" | "tuple" | "object")
}

/// The name of the function for `op`.
fn operator(op: BinOp) -> Option<&'static str> {
    Some(match op {
        BinOp::Add => "add",
        BinOp::Sub => "sub",
        BinOp::Mul => "mul",
        BinOp::Div => "div",
        BinOp::FloorDiv => "floordiv",
        BinOp::Mod => "mod",
        BinOp::Pow => "pow",
        _ => return None,
    })
}

impl Checker<'_> {
    /// Makes `e`, which has the type `ty`, an `Any` if a key or an item has to be one.
    pub(super) fn wrap_any(&mut self, e: &Expr, wanted: &Type, ty: Type) -> Type {
        if !self.has_any_type || !self.is_any(wanted) || matches!(self.store.deep_resolve(&ty), Type::Any | Type::Unknown) {
            return ty;
        }
        let copy = self.copy_expr(e);
        let new = self.any_call("wrap", vec![copy], e.span);
        self.put_instead(e.id, new)
    }

    /// Takes the value out of `e` if it is an `Any` where a plain value is needed: the index of a
    /// list, an argument of `range`. Gives the type that `e` has then.
    pub(super) fn out_of_any(&mut self, e: &Expr, wanted: &Type, ty: Type) -> Type {
        if !self.has_any_type || !self.is_any(&ty) {
            return ty;
        }
        let name = match self.store.deep_resolve(wanted) {
            Type::Int => "as_int",
            Type::Float => "as_float",
            Type::Str => "as_str",
            Type::Bool => "as_bool",
            _ => return ty,
        };
        // `ty` can be the type of a part of `e`.
        if !self.typed.node_types.get(&e.id).is_some_and(|t| self.is_any(t)) {
            return ty;
        }
        let copy = self.copy_expr(e);
        let new = self.any_call(name, vec![copy], e.span);
        let new = self.put_instead(e.id, new);
        self.typed.node_types.insert(e.id, new.clone());
        new
    }

    pub(super) fn is_any(&self, ty: &Type) -> bool {
        self.store.deep_resolve(ty) == Type::Any
    }

    /// A call of the hidden function `name`.
    pub(super) fn any_call(&mut self, name: &str, args: Vec<Expr>, span: Span) -> Expr {
        let mut call = self.hidden_call(&format!("{}{}", ANY, name), args);
        call.span = span;
        call
    }

    fn text(&mut self, text: &str, span: Span) -> Expr {
        self.new_expr(ExprKind::Str(text.to_string()), span)
    }

    /// Checks a call of a hidden function: all arguments are values of any type.
    pub(super) fn check_any_call(&mut self, call_id: NodeId, name: &str, args: &[CallArg]) -> Type {
        if matches!(name, PART | DOTS) && !self.has_python {
            let sign = if name == PART { "`:` and `,` together" } else { "`...`" };
            let d = Diagnostic::new(format!("an index with {} is only for objects of Python packages", sign), args[0].span);
            self.diags.push(d);
            return Type::Unknown;
        }
        for a in args {
            let ty = self.check_expr(&a.value, Some(&Type::Any), false);
            self.check_assign_compat(&Type::Any, &ty, &a.value, None);
        }
        let kind = CallKind::Builtin(name.to_string());
        self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: (0..args.len()).map(Some).collect() });
        match &name[ANY.len()..] {
            "type_name" | "text" | "format" | "as_str" => Type::Str,
            "none" | "eq" | "lt" | "le" | "gt" | "ge" | "truth" | "contains" | "isa" => Type::Bool,
            "len" | "int" | "as_int" => Type::Int,
            "float" | "as_float" => Type::Float,
            "as_bool" => Type::Bool,
            "set" | "del" | "setattr" => Type::None,
            "items" => Type::List(Box::new(Type::Any)),
            _ => Type::Any,
        }
    }

    /// Can a value of type `ty` be an `Any`, and the other way round if it `comes_out`?
    fn fits_any(&self, ty: &Type, comes_out: bool) -> bool {
        match ty {
            Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::None | Type::Any | Type::Unknown => true,
            Type::Var(_) => true,
            Type::List(t) | Type::Set(t) | Type::Items(t) | Type::Optional(t) => self.fits_any(t, comes_out),
            Type::Dict(k, v) => self.fits_any(k, comes_out) && self.fits_any(v, comes_out),
            Type::Tuple(ts) => ts.len() <= 8 && ts.iter().all(|t| self.fits_any(t, comes_out)),
            Type::Union(ts) => ts.iter().all(|t| self.fits_any(t, comes_out)),
            Type::Class(_) | Type::Protocol(_) => !comes_out,
            Type::Enum(_, args) => args.is_empty(),
            _ => false,
        }
    }

    /// Is a value of type `got` fine where a `want` is needed, as one of them has an `Any`?
    pub(super) fn any_compat(&self, want: &Type, got: &Type) -> bool {
        match (want, got) {
            (Type::Any, got) => self.fits_any(got, false),
            (want, Type::Any) => self.fits_any(want, true),
            (Type::Optional(w), Type::Optional(g)) => self.any_compat(w, g),
            (Type::Optional(w), g) => self.any_compat(w, g),
            (Type::List(w), Type::List(g)) | (Type::Set(w), Type::Set(g)) | (Type::Items(w), Type::Items(g)) => {
                self.any_compat(w, g)
            }
            (Type::Items(w), Type::Tuple(ts)) => ts.iter().all(|g| self.any_compat(w, g)),
            (Type::Dict(a, b), Type::Dict(c, d)) => self.any_compat(a, c) && self.any_compat(b, d),
            (Type::Tuple(a), Type::Tuple(b)) => a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.any_compat(a, b)),
            (a, b) => a == b || matches!((a, b), (Type::Float, Type::Int)),
        }
    }

    /// The type that a literal gets where an `Any` is needed.
    pub(super) fn literal_for_any(&mut self, e: &Expr) -> Option<Type> {
        let any = || Box::new(Type::Any);
        match e.kind {
            ExprKind::List(_) | ExprKind::ListComp { .. } => Some(Type::List(any())),
            ExprKind::Dict(ref entries) if entries.is_empty() => Some(Type::Dict(any(), any())),
            ExprKind::Dict(_) | ExprKind::DictComp { .. } => Some(Type::Dict(Box::new(self.store.fresh_var()), any())),
            _ => None,
        }
    }

    pub(super) fn check_any_items(&mut self, value: &Expr, ty: &Type) -> Option<Type> {
        if !self.is_any(ty) {
            return None;
        }
        let copy = self.copy_expr(value);
        let new = self.any_call("items", vec![copy], value.span);
        Some(self.put_instead(value.id, new))
    }

    pub(super) fn check_any_index(&mut self, e: &Expr, value: &Expr, index: &Expr, ty: &Type) -> Option<Type> {
        if *ty != Type::Any {
            return None;
        }
        let args = vec![self.copy_expr(value), self.copy_expr(index)];
        let new = self.any_call("index", args, e.span);
        Some(self.put_instead(e.id, new))
    }

    pub(super) fn check_any_slice(&mut self, e: &Expr, ty: &Type) -> Option<Type> {
        let ExprKind::Slice { value, start, stop, step } = &e.kind else { return None };
        if !self.is_any(ty) {
            return None;
        }
        let mut args = vec![self.copy_expr(value)];
        for part in [start, stop, step] {
            let part = match part {
                Some(p) => self.copy_expr(p),
                None => self.new_expr(ExprKind::None, e.span),
            };
            args.push(part);
        }
        let new = self.any_call("slice", args, e.span);
        Some(self.put_instead(e.id, new))
    }

    pub(super) fn check_any_operator(&mut self, id: NodeId, op: BinOp, (left, lt): (&Expr, &Type), (right, rt): (&Expr, &Type), span: Span) -> Option<Type> {
        if let (Type::List(a), Type::List(b), BinOp::Add) = (lt, rt, op) {
            // `list[Any] + list[int]`
            if (**a == Type::Any) == (**b == Type::Any) {
                return None;
            }
            let sides = [(left, a), (right, b)].map(|(e, t)| {
                let copy = self.copy_expr(e);
                if **t == Type::Any { copy } else { self.any_call("items", vec![copy], e.span) }
            });
            let [left, right] = sides.map(Box::new);
            let new = self.new_expr(ExprKind::Binary { op, left, right }, span);
            return Some(self.put_instead(id, new));
        }
        if *lt != Type::Any && *rt != Type::Any || matches!(op, BinOp::And | BinOp::Or) {
            return None;
        }
        if self.has_python && !(op == BinOp::Mod && *lt == Type::Str) {
            return Some(self.put_op(id, super::helpers::bin_op_str(op), left, right, span));
        }
        let Some(name) = operator(op) else {
            self.diags.push(self.any_help(format!("can't use this operator on `{}` and `{}`", lt.display(), rt.display()), span));
            return Some(Type::Unknown);
        };
        // `text % values`
        if op == BinOp::Mod && *lt == Type::Str {
            return None;
        }
        let args = vec![self.copy_expr(left), self.copy_expr(right)];
        let new = self.any_call(name, args, span);
        Some(self.put_instead(id, new))
    }

    fn any_help(&self, message: String, span: Span) -> Diagnostic {
        Diagnostic::new(message, span)
            .with_help("say what type it has: `n: int = x`, or check it with `if isinstance(x, int):`")
    }

    pub(super) fn check_any_compare(&mut self, e: &Expr, left: &Expr, op: CmpOp, right: &Expr) -> Option<Type> {
        if !self.has_any_type {
            return None;
        }
        let errors = self.diags.len();
        let tys = [left, right].map(|e| {
            let ty = self.check_expr(e, None, false);
            self.store.deep_resolve(&ty)
        });
        self.diags.truncate(errors);
        let is_in = matches!(op, CmpOp::In | CmpOp::NotIn);
        let in_any = |t: &Type| match t {
            Type::List(t) | Type::Set(t) | Type::Items(t) | Type::Dict(t, _) => **t == Type::Any,
            _ => false,
        };
        let is_any = |t: &Type| if matches!(op, CmpOp::Is | CmpOp::IsNot) { *t == Type::Any } else { has_any(t) };
        let is_ours = match is_in {
            true => tys[1] == Type::Any || in_any(&tys[1]) && tys[0] != Type::Any || tys[0] == Type::Any && !in_any(&tys[1]),
            false => tys.iter().any(is_any) && tys[0] != tys[1] || tys[0] == Type::Any,
        };
        if !is_ours || tys.contains(&Type::Unknown) {
            return None;
        }
        let is_none = [left, right].map(|e| e.kind == ExprKind::None);
        let (name, is_not) = match op {
            CmpOp::Is | CmpOp::IsNot if !is_none.contains(&true) => {
                self.diags.push(super::cant_compare_identity(e.span));
                return Some(Type::Bool);
            }
            _ if is_none.contains(&true) && !is_in => ("none", matches!(op, CmpOp::IsNot | CmpOp::NotEq)),
            CmpOp::Eq => ("eq", false),
            CmpOp::NotEq => ("eq", true),
            CmpOp::Lt => ("lt", false),
            CmpOp::LtEq => ("le", false),
            CmpOp::Gt => ("gt", false),
            CmpOp::GtEq => ("ge", false),
            _ => ("contains", op == CmpOp::NotIn),
        };
        let (l, r) = (self.copy_expr(left), self.copy_expr(right));
        let args = match name {
            "none" => vec![if is_none[0] { r } else { l }],
            "contains" => vec![r, l],
            _ => vec![l, r],
        };
        if let ("eq" | "lt" | "le" | "gt" | "ge", true) = (name, self.has_python && tys.contains(&Type::Any)) {
            // Two arrays give an array.
            let sign = match op {
                CmpOp::Eq => "==",
                CmpOp::NotEq => "!=",
                CmpOp::Lt => "<",
                CmpOp::LtEq => "<=",
                CmpOp::Gt => ">",
                _ => ">=",
            };
            return Some(self.put_op(e.id, sign, left, right, e.span));
        }
        let mut new = self.any_call(name, args, e.span);
        if is_not {
            new = self.new_expr(ExprKind::Unary { op: UnaryOp::Not, expr: Box::new(new) }, e.span);
        }
        Some(self.put_instead(e.id, new))
    }

    pub(super) fn check_any_negative(&mut self, e: &Expr, inner: &Expr, ty: &Type) -> Option<Type> {
        if !self.is_any(ty) {
            return None;
        }
        let copy = self.copy_expr(inner);
        let new = self.any_call("neg", vec![copy], e.span);
        Some(self.put_instead(e.id, new))
    }

    pub(super) fn any_condition(&mut self, value: &Expr) -> Expr {
        let copy = self.copy_expr(value);
        self.any_call("truth", vec![copy], value.span)
    }

    /// Checks `value.method(args)`.
    pub(super) fn check_any_method(&mut self, id: NodeId, (value, ty): (&Expr, &Type), method: &str, args: &[CallArg], span: Span) -> Option<Type> {
        if *ty != Type::Any {
            return None;
        }
        let object = self.copy_expr(value);
        let name = self.text(method, span);
        if self.has_python {
            if method == SET_SLICE {
                let part = |c: &mut Self, a: &CallArg| match &a.value.kind {
                    ExprKind::Int(0 | i64::MIN | i64::MAX) => c.new_expr(ExprKind::None, span),
                    _ => c.copy_expr(&a.value),
                };
                let mut parts: Vec<Expr> = args[1..].iter().map(|a| part(self, a)).collect();
                parts.resize_with(3, || self.new_expr(ExprKind::None, span));
                let parts = self.any_call("part", parts, span);
                let new = self.copy_expr(&args[0].value);
                let new = self.any_call("set", vec![object, parts, new], span);
                return Some(self.put_instead(id, new));
            }
            let [args, named] = self.python_args(args, span);
            let new = self.any_call("method", vec![object, name, args, named], span);
            return Some(self.put_instead(id, new));
        }
        if TEXT_METHODS.contains(&method) {
            let text = self.any_call("text", vec![object, name], value.span);
            let mut call = self.method_call(text, method, Vec::new(), span);
            if let ExprKind::Call { args: new, .. } = &mut call.kind {
                *new = args.iter().map(|a| CallArg { value: self.copy_expr(&a.value), ..a.clone() }).collect();
            }
            return Some(self.put_instead(id, call));
        }
        if !METHODS.contains(&method) || args.iter().any(|a| a.name.is_some()) {
            let what = match METHODS.contains(&method) {
                true => format!("`{}` of an `Any` has no arguments with a name", method),
                false => format!("can't tell what `{}` is, as the type is `Any`", method),
            };
            let d = Diagnostic::new(what, span).with_help("check the type first: `if isinstance(x, SomeClass):`");
            self.diags.push(d);
            return Some(Type::Unknown);
        }
        let values = args.iter().map(|a| self.copy_expr(&a.value)).collect();
        let values = self.new_expr(ExprKind::Tuple(values), span);
        let new = self.any_call("call", vec![object, name, values], span);
        Some(self.put_instead(id, new))
    }

    /// Checks `len(x)`, `int(x)`, `float(x)` and `sum(xs)` for an `Any`.
    pub(super) fn check_any_builtin(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Option<Type> {
        if self.has_any_type && matches!(name, "any" | "all") && args.len() == 1 {
            let ty = self.quiet_type(&args[0].value);
            if ty != Type::Any && ty.iter_item_type() != Some(Type::Any) {
                return None;
            }
            let copy = self.copy_as_list(&args[0].value);
            let truths = self.list_from(copy, |c, x| c.any_call("truth", vec![x], span));
            let new = self.hidden_call(name, vec![truths]);
            return Some(self.put_instead(id, new));
        }
        if self.has_any_type && matches!(name, "min" | "max" | "divmod") && args.len() > 1 && args.iter().all(|a| a.name.is_none()) {
            if args.iter().any(|a| super::star::operand(&a.value).is_some()) || !args.iter().any(|a| self.quiet_type(&a.value) == Type::Any) {
                return None;
            }
            if name != "divmod" {
                // `max(a, b)` is `max([a, b])`.
                let items = args.iter().map(|a| self.copy_expr(&a.value)).collect::<Vec<_>>();
                let items = items.into_iter().map(|x| self.any_call("wrap", vec![x], span)).collect();
                let items = self.new_expr(ExprKind::List(items), span);
                let new = self.hidden_call(name, vec![items]);
                return Some(self.put_instead(id, new));
            }
            if args.len() != 2 || args.iter().any(|a| has_call(&a.value)) {
                return None;
            }
            let parts = [BinOp::FloorDiv, BinOp::Mod].map(|op| {
                let [left, right] = [0, 1].map(|i| Box::new(self.copy_expr(&args[i].value)));
                self.new_expr(ExprKind::Binary { op, left, right }, span)
            });
            let new = self.new_expr(ExprKind::Tuple(parts.into()), span);
            return Some(self.put_instead(id, new));
        }
        if !self.has_any_type || !matches!(name, "len" | "int" | "float" | "sum" | "abs" | "round") {
            return None;
        }
        let first = args.first().filter(|a| a.name.is_none())?;
        let ty = self.quiet_type(&first.value);
        let is_sum = name == "sum" && (ty == Type::Any || ty.iter_item_type() == Some(Type::Any));
        if ty != Type::Any && !is_sum {
            return None;
        }
        if name == "round" && self.has_python {
            let args = args.iter().skip(1).cloned().collect::<Vec<_>>();
            let name = self.text("__round__", span);
            let object = self.copy_expr(&first.value);
            let [args, named] = self.python_args(&args, span);
            let new = self.any_call("round", vec![object, name, args, named], span);
            return Some(self.put_instead(id, new));
        }
        if name == "round" {
            self.diags.push(self.any_help(format!("`{}` needs a number, not `Any`", name), span));
            return Some(Type::Unknown);
        }
        let mut new = vec![self.copy_as_list(&first.value)];
        if is_sum {
            let start = match args.get(1) {
                Some(a) => self.copy_expr(&a.value),
                None => self.new_expr(ExprKind::Int(0), span),
            };
            new.push(start);
        } else if args.len() != 1 {
            return None;
        }
        let new = self.any_call(name, new, span);
        Some(self.put_instead(id, new))
    }

    /// Checks `a < b < c` if there is an `Any`: `a < b and b < c`.
    pub(super) fn check_any_chain(&mut self, e: &Expr, left: &Expr, ops: &[(CmpOp, Expr)]) -> Option<Type> {
        if !self.has_any_type || ops.len() < 2 {
            return None;
        }
        let values: Vec<&Expr> = std::iter::once(left).chain(ops.iter().map(|(_, e)| e)).collect();
        if !values.iter().any(|e| self.quiet_type(e) == Type::Any) {
            return None;
        }
        if let Some(call) = values[1..values.len() - 1].iter().find(|e| has_call(e)) {
            let d = Diagnostic::new("this would run twice", call.span);
            self.diags.push(d.with_help("store what the call gives in a variable first"));
            return Some(Type::Bool);
        }
        let mut all: Option<Expr> = None;
        for (pair, (op, _)) in values.windows(2).zip(ops) {
            let (left, right) = (self.copy_expr(pair[0]), self.copy_expr(pair[1]));
            let part = self.new_expr(ExprKind::Compare { left: Box::new(left), ops: vec![(*op, right)] }, e.span);
            all = Some(match all {
                None => part,
                Some(all) => {
                    let kind = ExprKind::Binary { op: BinOp::And, left: Box::new(all), right: Box::new(part) };
                    self.new_expr(kind, e.span)
                }
            });
        }
        all.map(|new| self.put_instead(e.id, new))
    }

    /// Checks a `match` of an `Any`: an `if` with an `elif` for each `case`.
    pub(super) fn check_any_match(&mut self, stmt: &Stmt, subject: &Expr, arms: &[MatchArm]) {
        let ExprKind::Name(name) = &subject.kind else {
            let d = Diagnostic::new("`match` of an `Any` needs a variable", subject.span);
            self.diags.push(d.with_help("store the value in a variable first: `x = ...`, then `match x:`"));
            return;
        };
        let (mut branches, mut else_body) = (Vec::new(), None);
        for arm in arms {
            let mut names = Vec::new();
            let test = match self.any_pattern(subject, &arm.pattern, &mut names) {
                Ok(test) => test,
                Err(span) => {
                    let d = Diagnostic::new("this pattern can't be used for an `Any`", span);
                    self.diags.push(d.with_help("use values, `None`, `int()`, `str()` and the like here, or `if isinstance(x, SomeClass):`"));
                    return;
                }
            };
            let mut body = arm.body.clone();
            for n in names.iter().filter(|n| *n != name) {
                let target = self.new_expr(ExprKind::Name(n.clone()), arm.pattern.span);
                let value = self.copy_expr(subject);
                let kind = StmtKind::Assign { target, ann: None, value };
                body.insert(0, Stmt { id: self.synthetic_id(), kind, span: arm.pattern.span });
            }
            let guard = arm.guard.as_ref().map(|g| {
                let mut g = self.copy_expr(g);
                rename_vars_in(&mut g, &names.iter().map(|n| (n.clone(), name.clone())).collect());
                g
            });
            let test = match (test, guard) {
                (Some(test), Some(guard)) => {
                    let kind = ExprKind::Binary { op: BinOp::And, left: Box::new(test), right: Box::new(guard) };
                    Some(self.new_expr(kind, arm.span))
                }
                (test, guard) => test.or(guard),
            };
            match test {
                Some(test) => branches.push((test, body)),
                None => {
                    else_body = Some(body);
                    break;
                }
            }
        }
        if branches.is_empty() {
            branches.push((self.new_expr(ExprKind::Bool(false), stmt.span), Vec::new()));
        }
        self.put_stmt(stmt, StmtKind::If { branches, else_body });
    }

    /// The test that `pattern` does with `subject`, or nothing if it always fits.
    fn any_pattern(&mut self, subject: &Expr, pattern: &Pattern, names: &mut Vec<String>) -> Result<Option<Expr>, Span> {
        let span = pattern.span;
        let value = match &pattern.kind {
            PatternKind::Wildcard => return Ok(None),
            PatternKind::Bind(n) => {
                names.push(n.clone());
                return Ok(None);
            }
            PatternKind::Or(all) => {
                let mut out: Option<Expr> = None;
                for p in all {
                    let Some(test) = self.any_pattern(subject, p, names)? else { return Ok(None) };
                    out = Some(match out {
                        None => test,
                        Some(out) => {
                            let kind = ExprKind::Binary { op: BinOp::Or, left: Box::new(out), right: Box::new(test) };
                            self.new_expr(kind, span)
                        }
                    });
                }
                return Ok(out);
            }
            PatternKind::Class { class_name, args } => {
                match args.as_slice() {
                    [] => {}
                    [(None, Pattern { kind: PatternKind::Bind(n), .. })] if !self.typed.classes.contains_key(class_name) => {
                        names.push(n.clone());
                    }
                    [(None, Pattern { kind: PatternKind::Wildcard, .. })] if !self.typed.classes.contains_key(class_name) => {}
                    _ => return Err(span),
                }
                let class = self.new_expr(ExprKind::Name(class_name.clone()), span);
                let value = self.copy_expr(subject);
                return Ok(Some(self.hidden_call("isinstance", vec![value, class])));
            }
            PatternKind::Variant { enum_path, variant, args, .. } if args.is_empty() => {
                let value = Box::new(self.new_expr(ExprKind::Name(enum_path.clone()), span));
                ExprKind::Attr { value, name: variant.clone() }
            }
            PatternKind::Int(n) => ExprKind::Int(*n),
            PatternKind::Float(x) => ExprKind::Float(*x),
            PatternKind::Str(s) => ExprKind::Str(s.clone()),
            PatternKind::Bytes(b) => ExprKind::Bytes(b.clone()),
            PatternKind::Bool(b) => ExprKind::Bool(*b),
            PatternKind::None => ExprKind::None,
            _ => return Err(span),
        };
        let op = if value == ExprKind::None { CmpOp::Is } else { CmpOp::Eq };
        let is_bool = matches!(value, ExprKind::Bool(_));
        let value = self.new_expr(value, span);
        let left = Box::new(self.copy_expr(subject));
        let test = self.new_expr(ExprKind::Compare { left, ops: vec![(op, value)] }, span);
        if !is_bool {
            return Ok(Some(test));
        }
        // `case True` isn't for a 1.
        let class = self.new_expr(ExprKind::Name("bool".to_string()), span);
        let value = self.copy_expr(subject);
        let left = Box::new(self.hidden_call("isinstance", vec![value, class]));
        Ok(Some(self.new_expr(ExprKind::Binary { op: BinOp::And, left, right: Box::new(test) }, span)))
    }

    /// Checks `x[k] = v` for an `Any`.
    pub(super) fn check_any_set(&mut self, stmt: &Stmt, target: &Expr, new: &Expr) -> bool {
        let Some((value, index)) = self.any_target(target) else { return false };
        let args = vec![self.copy_expr(value), self.copy_expr(index), self.copy_expr(new)];
        let call = self.any_call("set", args, stmt.span);
        self.put_stmt(stmt, StmtKind::Expr(call));
        true
    }

    fn any_target<'e>(&mut self, target: &'e Expr) -> Option<(&'e Expr, &'e Expr)> {
        let ExprKind::Index { value, index } = &target.kind else { return None };
        (self.has_any_type && self.quiet_type(value) == Type::Any).then_some((value, index))
    }

    pub(super) fn check_any_delete(&mut self, stmt: &Stmt, targets: &[Expr]) -> bool {
        let [target] = targets else { return false };
        let Some((value, index)) = self.any_target(target) else { return false };
        let args = vec![self.copy_expr(value), self.copy_expr(index)];
        let call = self.any_call("del", args, stmt.span);
        self.put_stmt(stmt, StmtKind::Expr(call));
        true
    }

    /// Checks `x op= v` if one of them is an `Any`: `x = x op v`.
    pub(super) fn check_any_assign(&mut self, stmt: &Stmt, op: AugOp, target: &Expr, value: &Expr) -> bool {
        if !self.has_any_type {
            return false;
        }
        if let ExprKind::Slice { value: object, start, stop, step } = &target.kind {
            // `a[1:3] += b` changes the array that `a[1:3]` gives, and puts it there again.
            if !self.has_python || self.quiet_type(object) != Type::Any {
                return false;
            }
            if has_call(target) {
                let d = Diagnostic::new("the target of this would run twice", target.span);
                self.diags.push(d.with_help("store what the call gives in a variable first"));
                return true;
            }
            let parts = [start, stop, step].map(|part| match part {
                Some(p) => self.copy_expr(p),
                None => self.new_expr(ExprKind::None, stmt.span),
            });
            let parts = self.any_call("part", parts.into(), stmt.span);
            let old = self.copy_expr(target);
            let sign = self.text(&format!("{}=", super::helpers::bin_op_str(op.binary())), stmt.span);
            let new = self.copy_expr(value);
            let new = self.any_call("op", vec![sign, old, new], stmt.span);
            let object = self.copy_expr(object);
            let call = self.any_call("set", vec![object, parts, new], stmt.span);
            self.put_stmt(stmt, StmtKind::Expr(call));
            return true;
        }
        let tys = [target, value].map(|e| self.quiet_type(e));
        if !tys.contains(&Type::Any) {
            return false;
        }
        if let (Type::List(_), AugOp::Add) = (&tys[0], op) {
            let copy = self.copy_expr(value);
            let value = self.any_call("items", vec![copy], value.span);
            let target = self.copy_expr(target);
            self.put_stmt(stmt, StmtKind::AugAssign { target, op, value });
            return true;
        }
        if has_call(target) {
            let d = Diagnostic::new("the target of this would run twice", target.span);
            self.diags.push(d.with_help("store what the call gives in a variable first"));
            return true;
        }
        let (left, right) = (self.copy_expr(target), self.copy_expr(value));
        let new = match op {
            _ if tys[0] == Type::Any && self.has_python => {
                let sign = self.text(&format!("{}=", super::helpers::bin_op_str(op.binary())), stmt.span);
                self.any_call("op", vec![sign, left, right], stmt.span)
            }
            AugOp::Add if tys[0] == Type::Any => self.any_call("iadd", vec![left, right], stmt.span),
            _ => self.new_expr(ExprKind::Binary { op: op.binary(), left: Box::new(left), right: Box::new(right) }, stmt.span),
        };
        let target = self.copy_expr(target);
        self.put_stmt(stmt, StmtKind::Assign { target, ann: None, value: new });
        true
    }

    /// A copy of `e`, which is a list if `e` is a generator.
    fn copy_as_list(&mut self, e: &Expr) -> Expr {
        let mut copy = self.copy_expr(e);
        copy.kind = match copy.kind {
            ExprKind::Generator { elt, target, iter, cond } => ExprKind::ListComp { elt, target, iter, cond },
            kind => kind,
        };
        copy
    }

    // ---------- Python objects ----------

    fn put_op(&mut self, id: NodeId, sign: &str, left: &Expr, right: &Expr, span: Span) -> Type {
        let args = vec![self.text(sign, span), self.copy_expr(left), self.copy_expr(right)];
        let new = self.any_call("op", args, span);
        self.put_instead(id, new)
    }

    /// The list of the arguments without a name, and the dict of the others.
    fn python_args(&mut self, args: &[CallArg], span: Span) -> [Expr; 2] {
        let (mut plain, mut named) = (Vec::new(), Vec::new());
        for a in args {
            let ty = if matches!(a.value.kind, ExprKind::Lambda { .. } | ExprKind::Name(_)) { self.quiet_type(&a.value) } else { Type::Unknown };
            if matches!(a.value.kind, ExprKind::Lambda { .. }) || matches!(ty, Type::Fn(..)) {
                let (what, help) = match self.typed.own_numpy {
                    true => ("Rat's own `numpy` can't call a function of the program", "calculate with whole arrays, or write a loop over the items"),
                    false => ("Python can't call a function of the Rat program", "write this function in a `.py` file, add it with `rat add --python`, and import it"),
                };
                self.diags.push(Diagnostic::new(what, a.value.span).with_help(help));
                continue;
            }
            let value = match &a.value.kind {
                // `dtype=float`
                ExprKind::Name(n) if is_python_type(n) && self.lookup_declared(n).is_none() => {
                    let name = self.text(n, a.span);
                    self.any_call("kind", vec![name], a.span)
                }
                _ => self.copy_as_list(&a.value),
            };
            match &a.name {
                Some(n) => named.push((self.text(n, a.span), value)),
                None => plain.push(value),
            }
        }
        let named = self.new_expr(ExprKind::Dict(named), span);
        // `*[a, b]` is `a, b`.
        let mut all = Vec::new();
        for a in args {
            match super::star::operand(&a.value).map(|v| &v.kind) {
                Some(ExprKind::Tuple(items) | ExprKind::List(items)) => {
                    all.extend(items.iter().map(|e| CallArg { name: None, value: e.clone(), span: e.span }));
                }
                _ => all.push(a.clone()),
            }
        }
        let positional: Vec<&CallArg> = all.iter().filter(|a| a.name.is_none()).collect();
        if positional.iter().any(|a| super::star::operand(&a.value).is_some()) {
            let all = self.all_items(&positional, |c, x| {
                let span = x.span;
                c.any_call("wrap", vec![x], span)
            });
            return [all, named];
        }
        if all.len() != args.len() {
            plain = positional.iter().map(|a| self.copy_as_list(&a.value)).collect();
        }
        [self.new_expr(ExprKind::List(plain), span), named]
    }

    /// Checks a call of a Python function or class that is in a variable.
    pub(super) fn check_python_call(&mut self, id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        if !self.has_python || matches!(&callee.kind, ExprKind::Attr { .. }) {
            return None;
        }
        if let ExprKind::Name(n) = &callee.kind {
            if n.starts_with(ANY) || self.typed.func_sigs.contains_key(n) || self.typed.classes.contains_key(n) {
                return None;
            }
        }
        if self.quiet_type(callee) != Type::Any {
            return None;
        }
        let object = self.copy_expr(callee);
        let [args, named] = self.python_args(args, span);
        let new = self.any_call("run", vec![object, args, named], span);
        Some(self.put_instead(id, new))
    }

    /// Checks a call of something in Python with `*values`.
    pub(super) fn check_python_star(&mut self, id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        if !self.has_python {
            return None;
        }
        let ExprKind::Attr { value, name } = &callee.kind else { return self.check_python_call(id, callee, args, span) };
        let ty = self.quiet_type(value);
        self.check_any_method(id, (value, &ty), name, args, span)
    }

    /// Checks `value.name`.
    pub(super) fn check_python_attr(&mut self, e: &Expr, value: &Expr, name: &str, ty: &Type) -> Option<Type> {
        if !self.has_python || *ty != Type::Any {
            return None;
        }
        let args = vec![self.copy_expr(value), self.text(name, e.span)];
        let new = self.any_call("attr", args, e.span);
        Some(self.put_instead(e.id, new))
    }

    /// Checks `value.name = new`.
    pub(super) fn check_python_setattr(&mut self, stmt: &Stmt, target: &Expr, new: &Expr) -> bool {
        let ExprKind::Attr { value, name } = &target.kind else { return false };
        if !self.has_python || self.quiet_type(value) != Type::Any {
            return false;
        }
        let args = vec![self.copy_expr(value), self.text(name, target.span), self.copy_expr(new)];
        let call = self.any_call("setattr", args, stmt.span);
        self.put_stmt(stmt, StmtKind::Expr(call));
        true
    }

    /// Checks `isinstance(x, C)` where `C` is a Python class.
    pub(super) fn check_python_isinstance(&mut self, id: NodeId, args: &[CallArg], span: Span) -> Option<Type> {
        let [value, class] = args else { return None };
        if !self.has_python || self.quiet_type(&class.value) != Type::Any {
            return None;
        }
        let args = vec![self.copy_expr(&value.value), self.copy_expr(&class.value)];
        let new = self.any_call("isa", args, span);
        Some(self.put_instead(id, new))
    }

    /// Checks `+x` and `~x`.
    pub(super) fn check_python_sign(&mut self, e: &Expr, inner: &Expr, sign: &str, ty: &Type) -> Option<Type> {
        if !self.has_python || *ty != Type::Any {
            return None;
        }
        let args = vec![self.text(sign, e.span), self.copy_expr(inner)];
        let new = self.any_call("unary", args, e.span);
        Some(self.put_instead(e.id, new))
    }

    /// The text of `value` in the format `spec`, if it can be a Python object.
    pub(super) fn python_format(&mut self, value: &Expr, spec: &str, ty: &Type) -> Option<Expr> {
        if !self.has_python || *ty != Type::Any || spec.is_empty() {
            return None;
        }
        let args = vec![self.copy_expr(value), self.text(spec, value.span)];
        Some(self.any_call("format", args, value.span))
    }
}
