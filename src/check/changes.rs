//! Which functions may change their arguments, judged by their code alone.
//!
//! Parameter modes say this exactly, but they are computed from the inferred types. While types
//! are being inferred, this decides whether `self.left` can still be known not to be None after
//! a call. Methods with the same name count as one, so the answer may be "yes" too often.

use crate::ast::*;
use crate::check::builtins::{
    BUILTIN_NAMES, DICT_MUTATING_METHODS, LIST_MUTATING_METHODS, SET_MUTATING_METHODS,
};
use crate::constants::{assigned_names, functions};
use crate::check::{CallKind, Typed};
use crate::scope::is_global;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Changes {
    /// Names of methods that may change `self`.
    pub changes_self: HashSet<String>,
    /// Names of functions, methods and classes that may change an argument.
    pub changes_args: HashSet<String>,
    /// Names of all functions and classes that can be called by name.
    functions: HashSet<String>,
}

/// The name of a variable or of a field reached through fields only: `x` or `self.left.next`.
pub fn field_path(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { value, name } => Some(format!("{}.{}", field_path(value)?, name)),
        _ => None,
    }
}

/// Is `path` a field inside of `outer`?
pub fn is_inside(path: &str, outer: &str) -> bool {
    path.strip_prefix(outer).is_some_and(|rest| rest.starts_with('.'))
}

/// The variable at the start of `x.a[i].b`. A method may return the object it is called on.
fn root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => root(value),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { value, .. } => root(value),
            _ => None,
        },
        _ => None,
    }
}

fn is_mutating_method(name: &str) -> bool {
    [LIST_MUTATING_METHODS, DICT_MUTATING_METHODS, SET_MUTATING_METHODS]
        .iter()
        .any(|names| names.contains(&name))
}

/// Everything that `stmts` assign to in place, such as `x.a` and `x[i]`.
fn stored_places<'a>(stmts: &'a [Stmt], out: &mut Vec<&'a Expr>) {
    fn target<'a>(t: &'a Expr, out: &mut Vec<&'a Expr>) {
        match &t.kind {
            ExprKind::Tuple(items) => items.iter().for_each(|t| target(t, out)),
            ExprKind::Name(_) => {}
            _ => out.push(t),
        }
    }
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { target: t, .. } => target(t, out),
            // `x += y` can be a call of `x.__iadd__(y)`.
            StmtKind::AugAssign { target: t, .. } => out.push(t),
            StmtKind::Delete(targets) => out.extend(targets),
            // `__enter__` and `__exit__` may change the object.
            StmtKind::With { ctx_expr, .. } => out.push(ctx_expr),
            _ => {}
        }
        for b in s.blocks() {
            stored_places(b, out);
        }
    }
}

fn visit_replaced(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        // `self.items += [1]` changes the list in place.
        if !matches!(s.kind, StmtKind::AugAssign { .. }) {
            let mut places = Vec::new();
            stored_places(std::slice::from_ref(s), &mut places);
            out.extend(places.into_iter().filter_map(|e| match &e.kind {
                ExprKind::Attr { name, .. } => Some(name.clone()),
                _ => None,
            }));
        }
    }
}

/// For each function, the names of the fields and global variables that a call of it can give a
/// new value.
pub fn replaced_in_calls(program: &Program, typed: &Typed) -> HashMap<String, HashSet<String>> {
    let any = replaced_fields(program);
    let mut out = HashMap::new();
    let mut calls = Vec::new();
    for (key, f) in super::calls::bodies(program, typed) {
        let mut names = HashSet::new();
        visit_replaced(&f.body, &mut names);
        for s in &f.body {
            assigned_names(s, &mut |n| {
                if is_global(n) {
                    names.insert(n.to_string());
                }
            });
        }
        walk_stmts(&f.body, &mut |e| {
            let Some(info) = typed.call_info.get(&e.id) else { return };
            match (&info.kind, info.kind.function_key()) {
                (CallKind::CallableValue | CallKind::ProtocolMethod { .. }, _) => names.extend(any.iter().cloned()),
                (CallKind::ClassMethod { class_name, .. }, _) if typed.dyn_classes.contains(class_name) => {
                    names.extend(any.iter().cloned());
                }
                (_, Some(callee)) => calls.push((key.clone(), callee)),
                _ => {}
            }
        });
        out.insert(key, names);
    }
    loop {
        let mut changed = false;
        for (caller, callee) in &calls {
            let new = out.get(callee).cloned().unwrap_or_default();
            if let Some(names) = out.get_mut(caller) {
                let before = names.len();
                names.extend(new);
                changed |= names.len() != before;
            }
        }
        if !changed {
            return out;
        }
    }
}

/// Names of fields that some function other than `__init__` gives a new value.
pub fn replaced_fields(program: &Program) -> HashSet<String> {
    let visit = visit_replaced;
    let mut out = HashSet::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) => visit(&f.body, &mut out),
            TopItem::Class(c) => {
                c.methods.iter().filter(|m| m.name != "__init__").for_each(|m| visit(&m.body, &mut out));
            }
            TopItem::Enum(e) => e.methods.iter().for_each(|m| visit(&m.body, &mut out)),
            TopItem::Stmt(s) => visit(std::slice::from_ref(s), &mut out),
            _ => {}
        }
    }
    out
}

/// The global and shared variables that a call can give a new value. That a function sets a
/// variable of its own doesn't count: only the functions inside it can do that during a call.
pub fn set_by_functions(program: &Program) -> HashSet<String> {
    let is_task = |e: &Expr| {
        matches!(&e.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(n) if n == "spawn"))
    };
    let mut has_tasks = false;
    for f in functions(program) {
        has_tasks |= f.is_async;
        walk_stmts(&f.body, &mut |e| has_tasks |= is_task(e));
    }
    let mut out = HashSet::new();
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut |e| has_tasks |= is_task(e));
        }
    }
    for f in functions(program) {
        let is_own = |n: &str| !has_tasks && f.shares.iter().any(|s| s.name == n);
        for s in &f.body {
            assigned_names(s, &mut |n| {
                if is_global(n) && !is_own(n) {
                    out.insert(n.to_string());
                }
            });
        }
    }
    out
}

impl Changes {
    pub fn find(program: &Program) -> Changes {
        let mut out = Changes::default();
        let mut fns: Vec<(&str, &FnDef)> = Vec::new();
        for item in &program.items {
            match item {
                TopItem::Func(f) => {
                    out.functions.insert(f.name.clone());
                    fns.push((&f.name, f));
                }
                TopItem::ExternFunc(f) => {
                    out.functions.insert(f.name.clone());
                }
                TopItem::Class(c) => {
                    out.functions.insert(c.name.clone());
                    for m in &c.methods {
                        fns.push((&m.name, m));
                        if m.name == "__init__" {
                            fns.push((&c.name, m));
                        }
                    }
                }
                TopItem::Enum(e) => fns.extend(e.methods.iter().map(|m| (m.name.as_str(), m))),
                _ => {}
            }
        }
        // A function changes what the functions it calls change.
        loop {
            let before = out.changes_self.len() + out.changes_args.len();
            for (name, f) in &fns {
                let changed = out.changed_roots(&f.body);
                if changed.contains("self") {
                    out.changes_self.insert(name.to_string());
                }
                if f.params.iter().any(|p| p.name != "self" && changed.contains(p.name.as_str())) {
                    out.changes_args.insert(name.to_string());
                }
            }
            if out.changes_self.len() + out.changes_args.len() == before {
                return out;
            }
        }
    }

    /// The variables that `stmts` may change in place.
    pub fn changed_roots<'a>(&self, stmts: &'a [Stmt]) -> HashSet<&'a str> {
        let mut places = Vec::new();
        stored_places(stmts, &mut places);
        let mut changed: HashSet<&str> = places.into_iter().filter_map(root).collect();
        walk_stmts(stmts, &mut |e| {
            let ExprKind::Call { callee, args } = &e.kind else {
                return;
            };
            if let ExprKind::Attr { value, name } = &callee.kind {
                if is_mutating_method(name) || self.changes_self.contains(name) {
                    changed.extend(root(value));
                }
            }
            if self.call_changes_args(callee) {
                changed.extend(args.iter().filter_map(|a| root(&a.value)));
            }
        });
        changed
    }

    /// May a call of `callee` change its arguments?
    pub fn call_changes_args(&self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::Name(n) if self.functions.contains(n) => self.changes_args.contains(n),
            ExprKind::Name(n) => n == "spawn" || !BUILTIN_NAMES.contains(&n.as_str()),
            // A `list` method stores a copy.
            ExprKind::Attr { name, .. } => self.changes_args.contains(name),
            // `Box[int](x)`
            ExprKind::Index { value, .. } => self.call_changes_args(value),
            _ => true,
        }
    }
}
