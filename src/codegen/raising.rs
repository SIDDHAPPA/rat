//! Fast exceptions. Unwinding the stack takes much longer than an exception does in Python, so
//! an exception that is raised where Rust code can return is passed on as a return value:
//! inside a `try`, and in a second version of the functions that a `try` calls. Anything else,
//! such as a `raise` in a function that a lambda calls, still unwinds. Both can be mixed freely.

use crate::ast::*;
use crate::check::{CallKind, Typed};
use crate::codegen::{Codegen, Frame};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// How many calls deep a `try` uses the second version of functions.
const MAX_DEPTH: usize = 4;

/// Added to the name of the version of a function that returns its exceptions.
pub const RETURNS_ERR: &str = "__rat_try";

/// What `find_raising` found out about a program.
#[derive(Default)]
pub struct Raising {
    /// Expressions that aren't inside a Rust closure of their own, so they can `return`.
    direct: HashSet<NodeId>,
    /// Functions and `Class::method`s that need a version that returns its exceptions.
    pub fns: HashSet<String>,
}

pub fn find_raising(program: &Program, typed: &Typed) -> Raising {
    let mut bodies: Vec<(Option<String>, &[Stmt])> = Vec::new();
    for item in &program.items {
        let (owner, methods) = match item {
            TopItem::Func(f) => {
                bodies.push((Some(f.name.clone()), &f.body));
                continue;
            }
            TopItem::Stmt(s) => {
                bodies.push((None, std::slice::from_ref(s)));
                continue;
            }
            TopItem::Class(c) => (&c.name, &c.methods),
            TopItem::Enum(e) => (&e.name, &e.methods),
            _ => continue,
        };
        for m in methods {
            bodies.push((Some(format!("{}::{}", owner, m.name)), &m.body));
        }
    }

    let mut found = Raising::default();
    let mut calls: HashMap<String, Vec<String>> = HashMap::new();
    let mut raising: HashSet<String> = HashSet::new();
    let mut next: Vec<String> = Vec::new();
    for (key, body) in bodies {
        let mut scan = Scan { typed, direct: Vec::new(), in_try: Vec::new(), raises: false };
        scan.stmts(body, false);
        next.extend(scan.in_try.iter().filter_map(|e| called_fn(e, typed)));
        if let Some(key) = key {
            if scan.raises {
                raising.insert(key.clone());
            }
            calls.insert(key, scan.direct.iter().filter_map(|e| called_fn(e, typed)).collect());
        }
        found.direct.extend(scan.direct.iter().map(|e| e.id));
    }

    loop {
        let more: Vec<String> = calls
            .iter()
            .filter(|(f, called)| !raising.contains(*f) && called.iter().any(|c| raising.contains(c)))
            .map(|(f, _)| f.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        raising.extend(more);
    }

    for _ in 0..MAX_DEPTH {
        let mut deeper = Vec::new();
        for f in std::mem::take(&mut next) {
            if raising.contains(&f) && found.fns.insert(f.clone()) {
                deeper.extend(calls.get(&f).into_iter().flatten().cloned());
            }
        }
        next = deeper;
    }
    found
}

/// The function that `call` runs, if a version that returns its exceptions can exist.
fn called_fn(call: &Expr, typed: &Typed) -> Option<String> {
    if !matches!(call.kind, ExprKind::Call { .. }) {
        return None;
    }
    let key = match &typed.call_info.get(&call.id)?.kind {
        CallKind::UserFn(f) => f.clone(),
        // Objects of classes with subclasses are an enum, which has only the normal methods.
        CallKind::ClassMethod { class_name, .. } if typed.dyn_classes.contains(class_name) => {
            return None
        }
        CallKind::ClassMethod { class_name: owner, method }
        | CallKind::EnumMethod { enum_name: owner, method } => format!("{}::{}", owner, method),
        _ => return None,
    };
    typed.func_sigs.get(&key).filter(|sig| !sig.is_async).map(|_| key)
}

struct Scan<'a> {
    typed: &'a Typed,
    direct: Vec<&'a Expr>,
    /// The part of `direct` that is in a `try`.
    in_try: Vec<&'a Expr>,
    raises: bool,
}

impl<'a> Scan<'a> {
    fn stmts(&mut self, body: &'a [Stmt], in_try: bool) {
        for s in body {
            self.stmt(s, in_try);
        }
    }

    fn stmt(&mut self, s: &'a Stmt, in_try: bool) {
        match &s.kind {
            StmtKind::Assign { value: e, .. }
            | StmtKind::AugAssign { value: e, .. }
            | StmtKind::Expr(e)
            | StmtKind::Return(Some(e)) => self.root(e, in_try),
            StmtKind::Raise(_) => self.raises = true,
            StmtKind::Assert { cond, .. } => {
                self.raises = true;
                self.root(cond, in_try);
            }
            StmtKind::If { branches, else_body } => {
                for (cond, body) in branches {
                    self.root(cond, in_try);
                    self.stmts(body, in_try);
                }
                self.stmts(else_body.as_deref().unwrap_or_default(), in_try);
            }
            StmtKind::While { cond, body } => {
                self.root(cond, in_try);
                self.stmts(body, in_try);
            }
            StmtKind::For { body, .. } | StmtKind::With { body, .. } => self.stmts(body, in_try),
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                self.stmts(body, true);
                for h in handlers {
                    self.stmts(&h.body, true);
                }
                self.stmts(else_body.as_deref().unwrap_or_default(), true);
                self.stmts(finally_body.as_deref().unwrap_or_default(), in_try);
            }
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    self.stmts(&arm.body, in_try);
                }
            }
            _ => {}
        }
    }

    fn root(&mut self, e: &'a Expr, in_try: bool) {
        let start = self.direct.len();
        self.expr(e);
        if in_try {
            self.in_try.extend_from_slice(&self.direct[start..]);
        }
    }

    fn type_of(&self, e: &Expr) -> &Type {
        self.typed.node_types.get(&e.id).unwrap_or(&Type::Unknown)
    }

    /// Adds `e`, and the parts of it that are evaluated outside of any closure.
    fn expr(&mut self, e: &'a Expr) {
        self.direct.push(e);
        match &e.kind {
            ExprKind::Index { value, .. } => {
                self.raises |= matches!(self.type_of(value), Type::Dict(_, _));
            }
            ExprKind::Compare { left, ops } => {
                // Comparing other types can put an operand in a closure.
                let is_plain = |e: &Expr| {
                    matches!(self.type_of(e), Type::Int | Type::Float | Type::Str | Type::Bool)
                };
                if !is_plain(left) || !ops.iter().all(|(_, e)| is_plain(e)) {
                    return;
                }
            }
            ExprKind::Call { callee, args } => {
                let Some(info) = self.typed.call_info.get(&e.id) else {
                    return;
                };
                match &info.kind {
                    CallKind::ClassMethod { .. }
                    | CallKind::EnumMethod { .. }
                    | CallKind::BuiltinMethod { .. } => {
                        if let ExprKind::Attr { value, .. } = &callee.kind {
                            self.expr(value);
                        }
                    }
                    CallKind::UserFn(_)
                    | CallKind::ClassInit(_)
                    | CallKind::ClassFieldInit(_)
                    | CallKind::EnumVariant { .. } => {}
                    CallKind::Builtin(name) => {
                        if !matches!(name.as_str(), "print" | "len" | "str" | "int" | "float" | "abs") {
                            return;
                        }
                        self.raises |= matches!(name.as_str(), "int" | "float")
                            && args.first().is_some_and(|a| *self.type_of(&a.value) == Type::Str);
                    }
                    _ => return,
                }
                for a in args {
                    self.expr(&a.value);
                }
                return;
            }
            ExprKind::Unary { .. }
            | ExprKind::Binary { .. }
            | ExprKind::Attr { .. }
            | ExprKind::Slice { .. }
            | ExprKind::FString(_)
            | ExprKind::List(_)
            | ExprKind::Tuple(_)
            | ExprKind::Dict(_)
            | ExprKind::IfElse { .. } => {}
            _ => return,
        }
        for child in e.children() {
            self.expr(child);
        }
    }
}

impl Codegen<'_> {
    /// Code that returns the exception `payload` to the `try` around it, or to the caller.
    /// None if the code here can only unwind.
    fn return_exception(&self, payload: &str) -> Option<String> {
        if self.frames.contains(&Frame::TryClosure) {
            Some(format!("return RatFlow::Raise({})", payload))
        } else if self.returns_err {
            Some(format!("return Err({})", payload))
        } else {
            None
        }
    }

    pub fn raise_new(&self, kind: &str, msg: &str) -> String {
        self.return_exception(&format!("rat_payload({:?}, {})", kind, msg))
            .unwrap_or_else(|| format!("rat_raise({:?}, {})", kind, msg))
    }

    pub fn raise_again(&self, exc: &str) -> String {
        self.return_exception(&format!("Box::new({})", exc))
            .unwrap_or_else(|| format!("rat_raise_exc({})", exc))
    }

    pub fn raise_payload(&self, payload: &str) -> String {
        self.return_exception(payload)
            .unwrap_or_else(|| format!("std::panic::resume_unwind({})", payload))
    }

    /// Can the code of `expr` return an exception?
    pub fn can_return_from(&self, expr: NodeId) -> bool {
        self.raising.direct.contains(&expr) && self.return_exception("").is_some()
    }

    /// The value of `result`, a `Result<_, RatPayload>`, or else returns its exception.
    pub fn or_return(&self, result: &str) -> String {
        let ret = self.return_exception("__rat_p").unwrap_or_default();
        format!("(match {} {{ Ok(__rat_v) => __rat_v, Err(__rat_p) => {} }})", result, ret)
    }

    /// Calls the runtime function `name`, or its `_or` version if `expr` can return the
    /// exception.
    pub fn emit_checked(&self, expr: NodeId, name: &str, args: &str) -> String {
        if self.can_return_from(expr) {
            self.or_return(&format!("{}_or({})", name, args))
        } else {
            format!("{}({})", name, args)
        }
    }
}
