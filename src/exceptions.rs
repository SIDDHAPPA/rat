//! Turns exception classes with fields or methods into ordinary classes.
//!
//! `class NotFound(Exception)` with an `__init__` becomes a class with the hidden fields `MESSAGE`,
//! the text that `str(e)` gives, and `ARGS`, what `repr(e)` shows in brackets. As in Python, they
//! are made of the arguments, until `super().__init__(...)` says otherwise. When such an object is
//! raised, the exception carries it, and `except NotFound as e` takes it out again.

use crate::ast::*;
use crate::check::is_exception;
use crate::diagnostics::{Diagnostic, Span};
use crate::inherit::{clone_expr_fresh, is_super_call};
use crate::parser::TYPE_NAME;
use crate::scope::{is_global, COMP_MARK};
use crate::types::unmangle_display;
use std::collections::{HashMap, HashSet};

const MESSAGE: &str = "__rat_exc_message";
const ARGS: &str = "__rat_exc_args";
/// Python's other names for `OSError`.
const OS_ERRORS: &[&str] = &["IOError", "EnvironmentError"];

struct Pass {
    next_id: u32,
    diags: Vec<Diagnostic>,
}

/// What a class with fields or methods has got.
struct Shape {
    fields: Vec<FieldDef>,
    has_repr: bool,
    /// Does its `__init__` get to that of `Exception`?
    sets_message: bool,
}

pub fn desugar(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let mut pass = Pass { next_id: program.next_id, diags: Vec::new() };
    let known: HashSet<String> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Class(c) => Some(c.name.clone()),
            _ => None,
        })
        .collect();
    let aliases: HashMap<String, String> = OS_ERRORS
        .iter()
        .filter(|n| !known.contains(**n))
        .map(|n| (n.to_string(), "OSError".to_string()))
        .collect();
    for item in &mut program.items {
        if let TopItem::Class(c) = item {
            c.methods.iter_mut().filter(|m| m.name == "__exit__").for_each(|m| pass.exit_params(m));
        }
    }
    let with_data = pass.classes(program, &aliases, &known);
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => pass.block(&mut f.body, &aliases, &with_data),
            TopItem::Class(ClassDef { methods, .. }) | TopItem::Enum(EnumDef { methods, .. }) => {
                methods.iter_mut().for_each(|m| pass.block(&mut m.body, &aliases, &with_data))
            }
            TopItem::Stmt(s) => pass.block(std::slice::from_mut(s), &aliases, &with_data),
            _ => {}
        }
    }
    program.next_id = pass.next_id;
    if pass.diags.is_empty() { Ok(()) } else { Err(pass.diags) }
}

impl Pass {
    fn id(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id - 1)
    }

    fn expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.id(), kind, span }
    }

    fn stmt(&mut self, kind: StmtKind, span: Span) -> Stmt {
        Stmt { id: self.id(), kind, span }
    }

    fn name(&mut self, name: &str, span: Span) -> Expr {
        self.expr(ExprKind::Name(name.to_string()), span)
    }

    fn field(&mut self, name: &str, span: Span) -> Expr {
        let value = Box::new(self.name("self", span));
        self.expr(ExprKind::Attr { value, name: name.to_string() }, span)
    }

    fn call(&mut self, name: &str, value: Expr) -> Expr {
        let span = value.span;
        let callee = Box::new(self.name(name, span));
        self.expr(ExprKind::Call { callee, args: vec![CallArg { name: None, value, span }] }, span)
    }

    fn method(&mut self, name: &str, mut params: Vec<Param>, ret: Option<&str>, body: Vec<Stmt>, span: Span) -> FnDef {
        params.insert(0, Param { id: self.id(), name: "self".to_string(), ann: None, default: None, span });
        FnDef {
            id: self.id(),
            name: name.to_string(),
            is_async: false,
            is_generator: false,
            type_params: Vec::new(),
            params,
            ret_ann: ret.map(|t| TypeAnn { kind: TypeAnnKind::Named(t.to_string()), span }),
            body,
            span,
            name_span: span,
            shares: Vec::new(),
            needs: Vec::new(),
            outer_type_params: Vec::new(),
        }
    }

    /// Gives the parameters of `__exit__` their types. All of them get the exception, if any. So
    /// the first one, its class in Python, and the last one can't be used as a value.
    fn exit_params(&mut self, f: &mut FnDef) {
        let span = f.name_span;
        if let [_, rest] = f.params.as_slice() {
            if rest.is_rest() {
                let name = rest.name.clone();
                let mut is_used = false;
                f.body.iter_mut().for_each(|s| is_used |= mentions(s, &name));
                if is_used {
                    let msg = format!("`{}` of `__exit__` can't be used", name);
                    let help = "write `def __exit__(self, exc_type, exc, tb)` and use `exc`";
                    self.diags.push(Diagnostic::new(msg, rest.span).with_help(help));
                }
                f.params.truncate(1);
                for name in ["__rat_exit_type", "__rat_exit_exc", "__rat_exit_tb"] {
                    f.params.push(Param { id: self.id(), name: name.to_string(), ann: None, default: None, span });
                }
            }
        }
        if f.params.len() != 4 {
            return;
        }
        for p in &mut f.params[1..] {
            let part = |kind| TypeAnn { kind, span: p.span };
            let kinds = vec![part(TypeAnnKind::Named("Exception".to_string())), part(TypeAnnKind::None)];
            p.ann = Some(part(TypeAnnKind::Union(kinds)));
            p.default = None;
        }
        let names = [f.params[1].name.clone(), f.params[3].name.clone()];
        for s in &mut f.body {
            self.exit_stmt(s, &names);
        }
    }

    fn exit_stmt(&mut self, s: &mut Stmt, names: &[String; 2]) {
        let is_condition = matches!(s.kind, StmtKind::If { .. } | StmtKind::While { .. });
        for e in s.own_exprs_mut() {
            self.exit_expr(e, names, is_condition);
        }
        s.blocks_mut().into_iter().flatten().for_each(|s| self.exit_stmt(s, names));
    }

    /// Reports uses of the class of the exception that need the class itself.
    fn exit_expr(&mut self, e: &mut Expr, names: &[String; 2], is_condition: bool) {
        let is_one = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if names.contains(n));
        match &mut e.kind {
            ExprKind::Name(n) if names.contains(n) && !is_condition => {
                let msg = format!("`{}` can only be compared with None here", n);
                let help = "use the second value, the exception itself: `isinstance(exc, ValueError)`";
                self.diags.push(Diagnostic::new(msg, e.span).with_help(help));
            }
            ExprKind::Compare { left, ops }
                if is_one(left) && ops.iter().all(|(_, r)| matches!(r.kind, ExprKind::None)) => {}
            ExprKind::Attr { value, name } if name == "__name__" && is_one(value) => {
                let callee = Expr { id: value.id, kind: ExprKind::Name(TYPE_NAME.to_string()), span: e.span };
                let value = Expr { id: self.id(), kind: value.kind.clone(), span: value.span };
                let args = vec![CallArg { name: None, span: value.span, value }];
                e.kind = ExprKind::Call { callee: Box::new(callee), args };
            }
            ExprKind::Call { callee, args } => {
                if let ExprKind::Name(n) = &mut callee.kind {
                    if n == "issubclass" && args.first().is_some_and(|a| is_one(&a.value)) {
                        *n = "isinstance".to_string();
                        return;
                    }
                }
                let is_exit = matches!(&callee.kind, ExprKind::Attr { name, .. } if name == "__exit__");
                args.iter_mut().for_each(|a| self.exit_expr(&mut a.value, names, is_exit));
                self.exit_expr(callee, names, false);
            }
            ExprKind::Binary { op: BinOp::And | BinOp::Or, .. } | ExprKind::Unary { op: UnaryOp::Not, .. } => {
                e.children_mut().into_iter().for_each(|c| self.exit_expr(c, names, true));
            }
            _ => e.children_mut().into_iter().for_each(|c| self.exit_expr(c, names, false)),
        }
    }

    /// Changes the exception classes, and returns those with fields or methods.
    fn classes(&mut self, program: &mut Program, aliases: &HashMap<String, String>, known: &HashSet<String>) -> HashSet<String> {
        let mut bases: HashMap<String, String> = HashMap::new();
        for item in &mut program.items {
            if let TopItem::Class(c) = item {
                if let Some((base, _)) = &mut c.base {
                    if let Some(new) = aliases.get(base) {
                        *base = new.clone();
                    }
                    bases.insert(c.name.clone(), base.clone());
                }
            }
        }
        // The built-in exception above a class, and how many classes are between them.
        let root = |name: &str| {
            let (mut at, mut depth) = (name, 0);
            while let Some(base) = bases.get(at).filter(|_| depth <= bases.len()) {
                (at, depth) = (base, depth + 1);
            }
            (is_exception(at) && !known.contains(at)).then_some((depth, at == "KeyError"))
        };
        let mut classes: Vec<(usize, bool, &mut ClassDef)> = Vec::new();
        for item in &mut program.items {
            if let TopItem::Class(c) = item {
                if let Some((depth, is_key)) = root(&c.name) {
                    classes.push((depth, is_key, c));
                }
            }
        }
        // Parents first.
        classes.sort_by_key(|(depth, ..)| *depth);
        let mut shapes: HashMap<String, Shape> = HashMap::new();
        for (_, is_key, c) in classes {
            let parent = c.base.as_ref().and_then(|(b, _)| shapes.get(b));
            if parent.is_some() || !c.fields.is_empty() || !c.methods.is_empty() {
                let shape = self.class(c, parent, is_key);
                shapes.insert(c.name.clone(), shape);
            }
        }
        shapes.into_keys().collect()
    }

    fn class(&mut self, c: &mut ClassDef, parent: Option<&Shape>, is_key: bool) -> Shape {
        let span = c.span;
        let base = c.base.take();
        c.exc_base = base.as_ref().map(|(b, _)| b.clone());
        if parent.is_some() {
            c.base = base;
        }
        let is_dataclass = c.is_dataclass || c.fields.iter().any(|f| f.default.is_none()) && !c.methods.iter().any(|m| m.name == "__init__");
        let mut fields = parent.map(|p| p.fields.clone()).unwrap_or_default();
        fields.extend(c.fields.iter().cloned());
        let mut has_repr = parent.is_some_and(|p| p.has_repr);
        let mut sets_message = parent.is_none_or(|p| p.sets_message);

        let own_init = c.methods.iter().position(|m| m.name == "__init__");
        if let Some(at) = own_init {
            let f = &mut c.methods[at];
            let mut body = std::mem::take(&mut f.body);
            let from_params = self.message_of_params(f, is_key);
            let again = (!sets_message).then(|| from_params.clone());
            let calls = self.super_calls(&mut body, parent.is_some(), again.as_deref().unwrap_or(&[]), is_key);
            sets_message &= calls > 0;
            let is_optional = |p: &Param| p.default.is_some() || p.is_rest() || p.is_named_rest();
            if !sets_message && f.params.iter().any(is_optional) && !c.methods.iter().any(|m| m.name == "__str__") {
                let name = unmangle_display(&c.name);
                let msg = format!("`{}.__init__` has to say what the text of the exception is", name);
                let help = "add `super().__init__(message)` to it, or write a `__str__`";
                self.diags.push(Diagnostic::new(msg, c.methods[at].name_span).with_help(help));
            }
            let f = &mut c.methods[at];
            f.body = from_params;
            f.body.append(&mut body);
        } else if is_dataclass {
            let mut params = Vec::new();
            let mut body = Vec::new();
            for field in &fields {
                let default = field.default.as_ref().map(|d| clone_expr_fresh(d, &mut self.next_id));
                let ann = Some(field.ann.clone());
                params.push(Param { id: self.id(), name: field.name.clone(), ann, default, span: field.span });
                let target = self.field(&field.name, field.span);
                let value = self.name(&field.name, field.span);
                body.push(self.stmt(StmtKind::Assign { target, ann: None, value }, field.span));
            }
            let mut f = self.method("__init__", params, None, Vec::new(), span);
            f.body = self.message_of_params(&f, is_key);
            f.body.append(&mut body);
            c.methods.push(f);
        } else if parent.is_none() {
            let ann = TypeAnn { kind: TypeAnnKind::Named("str".to_string()), span };
            let default = Some(self.expr(ExprKind::Str(NOTHING.to_string()), span));
            let param = Param { id: self.id(), name: "message".to_string(), ann: Some(ann), default, span };
            let mut f = self.method("__init__", vec![param], None, Vec::new(), span);
            let is_given = {
                let left = Box::new(self.name("message", span));
                let right = self.expr(ExprKind::Str(NOTHING.to_string()), span);
                self.expr(ExprKind::Compare { left, ops: vec![(CmpOp::NotEq, right)] }, span)
            };
            let value = self.name("message", span);
            let body = self.set_message(vec![value], is_key, span);
            f.body.push(self.stmt(StmtKind::If { branches: vec![(is_given, body)], else_body: None }, span));
            c.methods.push(f);
        }

        if parent.is_none() {
            for (name, text) in [(MESSAGE, ""), (ARGS, "()")] {
                let ann = TypeAnn { kind: TypeAnnKind::Named("str".to_string()), span };
                let default = Some(self.expr(ExprKind::Str(text.to_string()), span));
                c.fields.push(FieldDef { name: name.to_string(), ann, default, is_made_each: false, span });
            }
            if !c.methods.iter().any(|m| m.name == "__str__") {
                let value = self.field(MESSAGE, span);
                let body = vec![self.stmt(StmtKind::Return(Some(value)), span)];
                let f = self.method("__str__", Vec::new(), Some("str"), body, span);
                c.methods.push(f);
            }
        }
        if c.methods.iter().any(|m| m.name == "__repr__") {
            has_repr = true;
        } else if !has_repr {
            let mut parts = vec![FStringPart::Text(unmangle_display(&c.name).rsplit('.').next().unwrap_or_default().to_string())];
            if c.is_dataclass {
                for (i, f) in fields.iter().enumerate() {
                    parts.push(FStringPart::Text(format!("{}{}=", if i == 0 { "(" } else { ", " }, f.name)));
                    let value = self.field(&f.name, span);
                    parts.push(part(self.call("repr", value)));
                }
                parts.push(FStringPart::Text(if fields.is_empty() { "()" } else { ")" }.to_string()));
            } else {
                parts.push(part(self.field(ARGS, span)));
            }
            let value = self.expr(ExprKind::FString(parts), span);
            let body = vec![self.stmt(StmtKind::Return(Some(value)), span)];
            let f = self.method("__repr__", Vec::new(), Some("str"), body, span);
            c.methods.push(f);
        }
        Shape { fields, has_repr, sets_message }
    }

    /// The message that Python makes of the arguments of an exception.
    fn message_of_params(&mut self, f: &FnDef, is_key: bool) -> Vec<Stmt> {
        let is_callable = |p: &Param| {
            matches!(p.ann.as_ref().map(|a| &a.kind), Some(TypeAnnKind::Generic(n, _)) if n == "Callable")
        };
        let params: Vec<&Param> = f.params.iter().filter(|p| p.name != "self").collect();
        if params.iter().any(|p| p.is_rest() || p.is_named_rest() || is_callable(p)) {
            return Vec::new();
        }
        let values = params.iter().map(|p| self.name(&p.name, f.name_span)).collect();
        self.set_message(values, is_key, f.name_span)
    }

    /// Sets the hidden fields for the arguments `values`.
    fn set_message(&mut self, values: Vec<Expr>, is_key: bool, span: Span) -> Vec<Stmt> {
        let mut out = Vec::new();
        let mut names = Vec::new();
        for value in values {
            if matches!(value.kind, ExprKind::Name(_) | ExprKind::Str(_)) {
                names.push(value);
                continue;
            }
            let id = self.id();
            let name = format!("__rat_exc_arg{}", id.0);
            let target = self.name(&name, span);
            out.push(self.stmt(StmtKind::Assign { target, ann: None, value }, span));
            names.push(self.name(&name, span));
        }
        let mut parts = Vec::new();
        for (i, n) in names.iter().enumerate() {
            parts.push(FStringPart::Text(if i == 0 { "(" } else { ", " }.to_string()));
            let value = clone_expr_fresh(n, &mut self.next_id);
            parts.push(part(self.call("repr", value)));
        }
        parts.push(FStringPart::Text(if names.is_empty() { "()" } else { ")" }.to_string()));
        let shown = self.expr(ExprKind::FString(parts), span);
        let message = match names.as_slice() {
            [] => self.expr(ExprKind::Str(String::new()), span),
            [one] => {
                let value = clone_expr_fresh(one, &mut self.next_id);
                self.call(if is_key { "repr" } else { "str" }, value)
            }
            _ => clone_expr_fresh(&shown, &mut self.next_id),
        };
        for (name, value) in [(MESSAGE, message), (ARGS, shown)] {
            let target = self.field(name, span);
            out.push(self.stmt(StmtKind::Assign { target, ann: None, value }, span));
        }
        out
    }

    /// Finds `super().__init__(...)` in `body`, and returns how many there are. Without a parent
    /// of its own the class gets the message right there. Otherwise `again` follows the call.
    fn super_calls(&mut self, body: &mut Vec<Stmt>, has_parent: bool, again: &[Stmt], is_key: bool) -> usize {
        let mut count = 0;
        let mut out = Vec::new();
        for mut s in std::mem::take(body) {
            for b in s.blocks_mut() {
                count += self.super_calls(b, has_parent, again, is_key);
            }
            let Some(args) = init_args(&mut s) else {
                out.push(s);
                continue;
            };
            count += 1;
            if has_parent {
                out.push(s);
                out.extend(again.iter().map(|s| crate::inherit::clone_stmt_fresh(s, &mut self.next_id)));
                continue;
            }
            for a in &args {
                let is_star = matches!(&a.value.kind, ExprKind::Call { callee, .. }
                    if matches!(&callee.kind, ExprKind::Name(n) if n.starts_with("__rat_") || n == "**"));
                if a.name.is_some() || is_star {
                    let msg = "`super().__init__` of an exception only takes values without a name";
                    self.diags.push(Diagnostic::new(msg, a.span));
                }
            }
            let values = args.into_iter().map(|a| a.value).collect();
            out.extend(self.set_message(values, is_key, s.span));
        }
        *body = out;
        count
    }

    fn block(&mut self, stmts: &mut [Stmt], aliases: &HashMap<String, String>, with_data: &HashSet<String>) {
        for s in stmts {
            for e in s.own_exprs_mut() {
                rename_classes(e, aliases);
            }
            if let StmtKind::Raise(e, cause) = &mut s.kind {
                for e in e.iter_mut().chain(cause) {
                    // `raise NotFound` is `raise NotFound()`.
                    if matches!(&e.kind, ExprKind::Name(n) if with_data.contains(n)) {
                        let callee = Box::new(e.clone());
                        *e = self.expr(ExprKind::Call { callee, args: Vec::new() }, e.span);
                    }
                }
            }
            if let StmtKind::Try { handlers, .. } = &mut s.kind {
                for h in handlers {
                    for (t, _) in &mut h.types {
                        if let Some(new) = aliases.get(t) {
                            *t = new.clone();
                        }
                    }
                    // Each `e` has a type of its own.
                    let has_data = h.types.iter().any(|(t, _)| with_data.contains(t));
                    if let (true, Some((name, ..))) = (has_data, &mut h.name) {
                        if !is_global(name) {
                            let new = format!("{}{}{}", name, COMP_MARK, self.id().0);
                            rename_vars(&mut h.body, &HashMap::from([(name.clone(), new.clone())]));
                            *name = new;
                        }
                    }
                }
            }
            for b in s.blocks_mut() {
                self.block(b, aliases, with_data);
            }
        }
    }
}

/// Stands for no message. No program can write it.
const NOTHING: &str = "\u{0}rat";

/// Is the variable `name` in `s`?
fn mentions(s: &mut Stmt, name: &str) -> bool {
    fn in_expr(e: &mut Expr, name: &str) -> bool {
        matches!(&e.kind, ExprKind::Name(n) if n == name) || e.children_mut().into_iter().any(|c| in_expr(c, name))
    }
    s.own_exprs_mut().into_iter().any(|e| in_expr(e, name))
        || s.blocks_mut().into_iter().flatten().any(|s| mentions(s, name))
}

fn part(e: Expr) -> FStringPart {
    FStringPart::Expr { expr: Box::new(e), format_spec: None, spec_span: None }
}

fn rename_classes(e: &mut Expr, names: &HashMap<String, String>) {
    if let ExprKind::Name(n) = &mut e.kind {
        if let Some(new) = names.get(n) {
            *n = new.clone();
        }
    }
    e.children_mut().into_iter().for_each(|c| rename_classes(c, names));
}

/// The arguments of `super().__init__(...)` or `Exception.__init__(self, ...)`.
fn init_args(s: &mut Stmt) -> Option<Vec<CallArg>> {
    let StmtKind::Expr(Expr { kind: ExprKind::Call { callee, args }, .. }) = &mut s.kind else { return None };
    let ExprKind::Attr { value, name } = &callee.kind else { return None };
    if name != "__init__" {
        return None;
    }
    if is_super_call(value) {
        return Some(args.clone());
    }
    match &value.kind {
        ExprKind::Name(n) if is_exception(n) && !args.is_empty() => Some(args[1..].to_vec()),
        _ => None,
    }
}
