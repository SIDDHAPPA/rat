//! Finds functions inside functions that can still be called after the function around them ended.
//!
//! ```python
//! def counter(state: dict[str, int]) -> Callable[[], None]:
//!     def add() -> None:
//!         state["n"] += 1
//!     return add
//! ```
//!
//! Such a function keeps the variables around it. If one of them is a parameter, it has a copy of
//! what the caller gave, so `copies` has to know about it.

use super::calls::{bodies, changed_places};
use super::{CallKind, Typed};
use crate::ast::*;
use crate::diagnostics::Span;
use crate::parser::YIELD;
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{BTreeSet, HashMap, HashSet};

/// A parameter that a function inside keeps.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub param: String,
    /// Where that function changes it, if it does.
    pub changed: Option<Span>,
    /// The other parameters that have the function afterwards.
    pub holders: BTreeSet<String>,
    /// Does the result have it?
    pub is_returned: bool,
}

/// Where a function goes that is used as a value.
#[derive(Clone, Debug, Default, PartialEq)]
struct Ways {
    is_returned: bool,
    /// Into a variable that others can use.
    is_outside: bool,
    /// Into these parameters.
    holders: BTreeSet<String>,
}

/// Inner functions, and parameters with a `Callable` in them.
type Sources = BTreeSet<String>;

/// The parameters that functions inside the functions of the program keep, by function.
pub fn kept_params(program: &Program, typed: &Typed) -> HashMap<String, Vec<Kept>> {
    let fns = bodies(program, typed);
    let mut out = HashMap::new();
    if fns.iter().all(|(_, f)| f.shares.iter().all(|s| s.param.is_none())) {
        return out;
    }
    let inner: HashMap<&str, &FnDef> = fns.iter().filter(|(_, f)| crate::nest::is_inner(&f.name)).map(|(k, f)| (k.as_str(), *f)).collect();
    let mut all: HashMap<String, HashMap<String, Ways>> = HashMap::new();
    // A function can call others that come later.
    for _ in 0..20 {
        let mut changed = false;
        for (key, f) in &fns {
            let mut finder = Finder { typed, inner: &inner, all: &all, f, has: HashMap::new(), ways: HashMap::new(), grew: true };
            while std::mem::take(&mut finder.grew) {
                f.body.iter().for_each(|s| finder.stmt(s));
            }
            let ways = finder.ways;
            changed |= all.get(key) != Some(&ways);
            all.insert(key.clone(), ways);
        }
        if !changed {
            break;
        }
    }
    for (key, f) in &fns {
        let mut kept: Vec<Kept> = Vec::new();
        let mut ways: Vec<(&String, &Ways)> = all[key].iter().collect();
        ways.sort_by_key(|(name, _)| *name);
        for (name, ways) in ways {
            let Some(g) = inner.get(name.as_str()) else { continue };
            for s in f.shares.iter().filter(|s| g.needs.contains(&s.name)) {
                let Some(param) = &s.param else { continue };
                let changed = change_in(g, &s.name, &inner, typed, &mut HashSet::new());
                let new = Kept { param: param.clone(), changed, holders: ways.holders.clone(), is_returned: ways.is_returned };
                if !kept.contains(&new) {
                    kept.push(new);
                }
            }
        }
        if !kept.is_empty() {
            out.insert(key.clone(), kept);
        }
    }
    out
}

/// Where `g`, or an inner function that it uses, changes the variable `name` in place.
fn change_in(g: &FnDef, name: &str, inner: &HashMap<&str, &FnDef>, typed: &Typed, seen: &mut HashSet<String>) -> Option<Span> {
    if !seen.insert(g.name.clone()) {
        return None;
    }
    let is_part = |e: &Expr| typed.place_root(e) == Some(name);
    let mut found = None;
    each_stmt(&g.body, &mut |s| {
        let is_changed = match &s.kind {
            StmtKind::Assign { target, .. } => parts(target).into_iter().any(|t| !matches!(t.kind, ExprKind::Name(_)) && is_part(t)),
            StmtKind::AugAssign { target, op, .. } => {
                let in_place = typed.node_types.get(&target.id).is_some_and(|t| t.changes_in_place(*op));
                is_part(target) && (in_place || !matches!(target.kind, ExprKind::Name(_)))
            }
            StmtKind::Delete(targets) => targets.iter().any(|t| !matches!(t.kind, ExprKind::Name(_)) && is_part(t)),
            _ => false,
        };
        if is_changed && found.is_none() {
            found = Some(s.span);
        }
    });
    let mut used = Vec::new();
    walk_stmts(&g.body, &mut |e| {
        if found.is_none() && changed_places(e, typed).into_iter().any(is_part) {
            found = Some(e.span);
        }
        if let ExprKind::Name(n) = &e.kind {
            used.extend(inner.get(n.as_str()));
        }
    });
    found.or_else(|| used.into_iter().find_map(|h| change_in(h, name, inner, typed, seen)))
}

fn parts(target: &Expr) -> Vec<&Expr> {
    match &target.kind {
        ExprKind::Tuple(items) => items.iter().flat_map(parts).collect(),
        _ => vec![target],
    }
}

fn each_stmt<'a>(stmts: &'a [Stmt], visit: &mut dyn FnMut(&'a Stmt)) {
    for s in stmts {
        visit(s);
        s.blocks().into_iter().for_each(|b| each_stmt(b, visit));
    }
}

/// The variable that a place starts with. A method that gives a part of its object counts as one.
fn root(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => root(value),
        ExprKind::Call { callee, .. } if matches!(callee.kind, ExprKind::Attr { .. }) => root(callee),
        _ => None,
    }
}

/// Can there be a function in a value of the type `ty`?
pub fn can_hold_function(ty: &Type, typed: &Typed, seen: &mut HashSet<String>) -> bool {
    match ty {
        Type::Fn(..) | Type::Any | Type::Unknown | Type::Var(_) | Type::Param(_) => true,
        Type::Class(c) | Type::GenericClass(c, _) => {
            if typed.protocol_impls.contains_key(c) {
                return true;
            }
            seen.insert(c.clone()) && typed.classes.get(c).is_some_and(|c| c.fields.iter().any(|f| can_hold_function(&f.ty, typed, seen)))
        }
        Type::List(t) | Type::Set(t) | Type::Items(t) | Type::Optional(t) | Type::Gen(t) | Type::Dict(_, t) => can_hold_function(t, typed, seen),
        Type::Tuple(ts) | Type::Union(ts) => ts.iter().any(|t| can_hold_function(t, typed, seen)),
        // The items of a text are texts.
        Type::Str => false,
        _ => ty.iter_item_type().is_some_and(|t| can_hold_function(&t, typed, seen)),
    }
}

struct Finder<'a> {
    typed: &'a Typed,
    inner: &'a HashMap<&'a str, &'a FnDef>,
    all: &'a HashMap<String, HashMap<String, Ways>>,
    f: &'a FnDef,
    /// What the variables have.
    has: HashMap<String, Sources>,
    ways: HashMap<String, Ways>,
    grew: bool,
}

impl<'a> Finder<'a> {
    /// The parameter that `name` is, if it is one.
    fn param(&self, name: &str) -> Option<&'a str> {
        let shared = self.f.shares.iter().find(|s| s.name == name).and_then(|s| s.param.as_deref());
        shared.or_else(|| self.f.params.iter().map(|p| p.name.as_str()).find(|p| *p == name)).or((name == "self").then_some("self"))
    }

    fn can_hold(&self, e: &Expr) -> bool {
        self.typed.node_types.get(&e.id).is_none_or(|t| can_hold_function(t, self.typed, &mut HashSet::new()))
    }

    /// The functions that can be in the value of `e`.
    fn sources(&self, e: &Expr) -> Sources {
        let mut out = Sources::new();
        match &e.kind {
            ExprKind::Name(n) => {
                if self.inner.contains_key(n.as_str()) {
                    out.insert(n.clone());
                } else if self.can_hold(e) {
                    out.extend(self.has.get(n).into_iter().flatten().cloned());
                    out.extend(self.param(n).map(str::to_string));
                }
            }
            // It can call them later.
            ExprKind::Lambda { body, .. } => body.walk(&mut |e| {
                if matches!(e.kind, ExprKind::Name(_)) {
                    out.extend(self.sources(e));
                }
            }),
            _ if !self.can_hold(e) => {}
            ExprKind::Call { callee, args } => {
                args.iter().for_each(|a| out.extend(self.sources(&a.value)));
                if let ExprKind::Attr { value, .. } = &callee.kind {
                    out.extend(self.sources(value));
                }
                for key in self.called(e) {
                    let ways = self.all.get(&key).into_iter().flatten();
                    out.extend(ways.filter(|(n, w)| w.is_returned && self.inner.contains_key(n.as_str())).map(|(n, _)| n.clone()));
                }
            }
            _ => e.children().into_iter().for_each(|c| out.extend(self.sources(c))),
        }
        out
    }

    /// The functions that the call `e` may run.
    fn called(&self, e: &Expr) -> Vec<String> {
        let Some(info) = self.typed.call_info.get(&e.id) else { return Vec::new() };
        let mut keys: Vec<String> = info.kind.function_key().into_iter().collect();
        let (classes, method) = match &info.kind {
            CallKind::ClassMethod { class_name, method } => (self.typed.class_descendants.get(class_name), method.as_str()),
            CallKind::ProtocolMethod { protocol, method } => (self.typed.protocol_impls.get(protocol), method.as_str()),
            _ => (None, ""),
        };
        keys.extend(classes.into_iter().flatten().map(|c| format!("{}::{}", c, method)));
        keys
    }

    fn way(&mut self, source: &str, add: impl FnOnce(&mut Ways)) {
        let ways = self.ways.entry(source.to_string()).or_default();
        let before = ways.clone();
        add(ways);
        self.grew |= *ways != before;
    }

    fn keep(&mut self, sources: &Sources, add: impl Fn(&mut Ways)) {
        sources.iter().for_each(|s| self.way(s, &add));
    }

    /// The functions are put into the variable `name`, or into something in it.
    fn put(&mut self, sources: &Sources, name: &str, is_part: bool) {
        if sources.is_empty() {
            return;
        }
        let is_own = self.f.shares.iter().any(|s| s.name == name);
        if let Some(param) = self.param(name).filter(|_| is_part) {
            let others: Sources = sources.iter().filter(|s| *s != param).cloned().collect();
            self.keep(&others, |w| {
                w.holders.insert(param.to_string());
            });
        } else if is_global(name) && !is_own {
            self.keep(sources, |w| w.is_outside = true);
        }
        let has = self.has.entry(name.to_string()).or_default();
        let before = has.len();
        has.extend(sources.iter().cloned());
        self.grew |= has.len() != before;
    }

    fn assign(&mut self, target: &Expr, sources: &Sources) {
        for t in parts(target) {
            match root(t) {
                Some(n) => self.put(sources, n, !matches!(t.kind, ExprKind::Name(_))),
                None => self.keep(sources, |w| w.is_outside = true),
            }
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        for e in s.own_exprs() {
            let mut calls = Vec::new();
            e.walk(&mut |e| if matches!(e.kind, ExprKind::Call { .. }) { calls.push(e) });
            calls.into_iter().for_each(|c| self.call(c));
        }
        match &s.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                let sources = self.sources(value);
                self.assign(target, &sources);
            }
            StmtKind::Return(Some(e)) => {
                let sources = self.sources(e);
                self.keep(&sources, |w| w.is_returned = true);
            }
            StmtKind::For { target, iter, .. } => {
                let sources = self.sources(iter);
                match target {
                    ForTarget::Name(n, ..) => self.put(&sources, n, false),
                    ForTarget::Tuple(items) => items.iter().for_each(|(n, ..)| self.put(&sources, n, false)),
                }
            }
            StmtKind::With { ctx_expr, var: Some((n, ..)), .. } => {
                let sources = self.sources(ctx_expr);
                self.put(&sources, n, false);
            }
            _ => {}
        }
        s.blocks().into_iter().flatten().for_each(|s| self.stmt(s));
    }

    fn call(&mut self, e: &Expr) {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let Some(info) = self.typed.call_info.get(&e.id) else { return };
        let given: Vec<Sources> = args.iter().map(|a| self.sources(&a.value)).collect();
        if given.iter().all(|s| s.is_empty()) {
            return;
        }
        let receiver = match &callee.kind {
            ExprKind::Attr { value, .. } => Some(value.as_ref()),
            _ => None,
        };
        match &info.kind {
            CallKind::Builtin(f) if f == YIELD => given.iter().for_each(|s| self.keep(s, |w| w.is_returned = true)),
            CallKind::BuiltinMethod { .. } => {
                let Some(list) = receiver else { return };
                // `xs.sort(key=f)` only uses it.
                let stored = args.iter().zip(&given).filter(|(a, _)| a.name.is_none()).flat_map(|(_, s)| s.iter().cloned());
                let stored: Sources = stored.collect();
                match root(list) {
                    Some(n) => self.put(&stored, n, true),
                    None => self.keep(&stored, |w| w.is_outside = true),
                }
            }
            _ => {
                for key in self.called(e) {
                    let (Some(sig), Some(ways)) = (self.typed.func_sigs.get(&key), self.all.get(&key).cloned()) else { continue };
                    for (p, arg) in sig.params.iter().zip(&info.arg_map) {
                        let Some(sources) = arg.and_then(|i| given.get(i)) else { continue };
                        let Some(ways) = ways.get(&p.name) else { continue };
                        if ways.is_outside {
                            self.keep(sources, |w| w.is_outside = true);
                        }
                        for holder in &ways.holders {
                            let place = match holder == "self" {
                                true => receiver,
                                false => {
                                    let i = sig.params.iter().position(|p| p.name == *holder);
                                    i.and_then(|i| *info.arg_map.get(i)?).and_then(|i| args.get(i)).map(|a| &a.value)
                                }
                            };
                            match place.map(root) {
                                Some(Some(n)) => self.put(sources, n, true),
                                Some(None) => self.keep(sources, |w| w.is_outside = true),
                                None => {}
                            }
                        }
                    }
                }
            }
        }
    }
}
