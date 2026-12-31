//! Makes names stand for places, where a copy would differ from Python.
//!
//! In `p = people[0]` and `for p in people:`, a change of `p` has to change `people`. If `p`
//! always means the same item while it is used, the program can use `people[0]` or `people[i]`
//! instead of `p`. `plan` finds these statements in a program where changes would be lost, and
//! `apply` rewrites them. The result is checked like any other program.

use super::calls::{bodies, changed_places};
use super::copies::{place_of, Place};
use super::moves::read_after;
use super::{CallKind, Typed};
use crate::ast::*;
use crate::constants::constant_read;
use crate::diagnostics::Span;
use crate::inherit::clone_expr_fresh;
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// The variables that stand for the number or the key of an item.
const ITEM: &str = "__rat_item";

/// The statements to rewrite.
pub type Plan = HashSet<NodeId>;

pub fn plan(program: &Program, typed: &Typed) -> Plan {
    let mut out = Plan::new();
    for (_, f) in bodies(program, typed) {
        let shared = f.shares.iter().map(|s| s.name.clone()).chain(f.needs.iter().cloned()).collect();
        let mut finder = Finder { typed, shared, body: f.body.iter().collect(), out: &mut out };
        finder.block(&f.body, &mut Vec::new());
    }
    let top: Vec<Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    let mut finder = Finder { typed, shared: HashSet::new(), body: top.iter().collect(), out: &mut out };
    finder.block(&top, &mut Vec::new());
    out
}

/// Finds statements such as `row = grid[i]` where the name can be a reference instead of a copy:
/// neither what it stands for nor the variable that holds that changes while the name is used.
pub fn borrows(program: &Program, typed: &Typed) -> HashSet<NodeId> {
    let mut out = HashSet::new();
    for (_, f) in bodies(program, typed).into_iter().filter(|(_, f)| !f.is_async && !f.is_generator) {
        let shared = f.shares.iter().map(|s| s.name.clone()).chain(f.needs.iter().cloned()).collect();
        let mut finder = Finder { typed, shared, body: f.body.iter().collect(), out: &mut out };
        finder.borrow_in(&f.body, &read_after(&f.body));
    }
    let top: Vec<Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    let mut finder = Finder { typed, shared: HashSet::new(), body: top.iter().collect(), out: &mut out };
    finder.borrow_in(&top, &read_after(&top));
    out
}

/// The variable that the place `e` is a part of, if it is written with names, fields and indexes
/// only. The variable of a constant is one too.
pub fn simple_root<'e>(e: &'e Expr, typed: &Typed) -> Option<&'e str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } if !typed.is_handle_expr(value) => simple_root(value, typed),
        _ => constant_read(e),
    }
}

/// A name that a statement gives to a place, and that place.
struct Alias<'a> {
    name: &'a str,
    place: &'a Expr,
    /// Is it an item of the place?
    is_item: bool,
    /// Is it `place.keys()` or another view of a dict?
    is_view: bool,
}

/// Finds out what `s` gives a name to.
fn alias_of(s: &Stmt) -> Option<Alias<'_>> {
    match &s.kind {
        StmtKind::Assign { target, value, .. } => {
            let ExprKind::Name(name) = &target.kind else { return None };
            match &value.kind {
                ExprKind::Attr { .. } | ExprKind::Index { .. } => Some(Alias { name, place: value, is_item: false, is_view: false }),
                ExprKind::Call { callee, args } if args.is_empty() => match &callee.kind {
                    ExprKind::Attr { value: dict, name: view } if matches!(view.as_str(), "keys" | "values" | "items") => {
                        Some(Alias { name, place: dict, is_item: false, is_view: true })
                    }
                    _ => None,
                },
                _ => None,
            }
        }
        StmtKind::For { target, iter, .. } => {
            let call = match &iter.kind {
                ExprKind::Call { callee, args } => match &callee.kind {
                    ExprKind::Name(f) if f == "enumerate" && args.len() == 1 => Some(("enumerate", &args[0].value)),
                    ExprKind::Attr { value, name } if args.is_empty() => Some((name.as_str(), value.as_ref())),
                    _ => return None,
                },
                _ => None,
            };
            let (name, place) = match (target, call) {
                (ForTarget::Name(n, ..), None) => (n, iter),
                (ForTarget::Name(n, ..), Some(("values", d))) => (n, d),
                (ForTarget::Tuple(ns), Some(("enumerate" | "items", d))) if ns.len() == 2 && ns[0].0 != ns[1].0 => (&ns[1].0, d),
                _ => return None,
            };
            Some(Alias { name, place, is_item: true, is_view: false })
        }
        _ => None,
    }
}

struct Finder<'a> {
    typed: &'a Typed,
    /// Variables that inner functions use too.
    shared: HashSet<String>,
    body: Vec<&'a Stmt>,
    out: &'a mut Plan,
}

impl<'a> Finder<'a> {
    fn borrow_in(&mut self, stmts: &'a [Stmt], read_after: &HashMap<NodeId, HashSet<String>>) {
        for (i, s) in stmts.iter().enumerate() {
            // The reference only exists in this block.
            let is_read_outside = |name: &str| stmts.last().and_then(|s| read_after.get(&s.id)).is_none_or(|names| names.contains(name));
            if self.can_borrow(s, &stmts[i + 1..]).is_some_and(|name| !is_read_outside(name)) {
                self.out.insert(s.id);
            }
            s.blocks().into_iter().for_each(|b| self.borrow_in(b, read_after));
        }
    }

    /// The name that `s` gives to something that doesn't change in `scope`.
    fn can_borrow(&self, s: &'a Stmt, scope: &[Stmt]) -> Option<&'a str> {
        let StmtKind::Assign { target, value, .. } = &s.kind else { return None };
        let ExprKind::Name(name) = &target.kind else { return None };
        let ty = self.type_of(value);
        let is_long = matches!(ty, Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Items(_));
        if !is_long || self.type_of(target) != ty || is_global(name) || name == "self" || self.shared.contains(name) {
            return None;
        }
        let root = simple_root(value, self.typed)?;
        let is_constant = is_constant_place(value);
        // Moving it is free.
        if self.typed.moved_nodes.contains(&value.id) || root == name && !is_constant {
            return None;
        }
        let mut names = vec![name.as_str()];
        if !is_constant {
            names.push(root);
        }
        let is_part = |e: &Expr| self.typed.place_root(e).is_some_and(|r| names.contains(&r));
        let mut ok = true;
        each_stmt(scope, &mut |s| {
            ok &= bound_names(s).iter().all(|n| !names.contains(&n.as_str()));
            match &s.kind {
                StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => ok &= !parts(target).into_iter().any(is_part),
                StmtKind::Delete(targets) => ok &= !targets.iter().any(is_part),
                _ => {}
            }
        });
        walk_stmts(scope, &mut |e| {
            // These have copies of what they use.
            let is_later = matches!(e.kind, ExprKind::Lambda { .. } | ExprKind::Generator { .. });
            ok &= !(is_later && names.iter().any(|n| mentions(e, n)));
            ok &= !changed_places(e, self.typed).into_iter().any(is_part);
        });
        ok.then_some(name)
    }

    /// `loops` are the bodies of the loops around the block.
    fn block(&mut self, stmts: &'a [Stmt], loops: &mut Vec<&'a [Stmt]>) {
        for (i, s) in stmts.iter().enumerate() {
            if let Some(alias) = alias_of(s) {
                let scope = match &s.kind {
                    StmtKind::For { body, .. } => body,
                    _ => &stmts[i + 1..],
                };
                if self.can_stand_for(&alias, scope) && !self.is_used_elsewhere(alias.name, s, scope, loops) {
                    self.out.insert(s.id);
                }
            }
            let is_loop = matches!(s.kind, StmtKind::For { .. } | StmtKind::While { .. });
            for b in s.blocks() {
                if is_loop {
                    loops.push(b);
                }
                self.block(b, loops);
                if is_loop {
                    loops.pop();
                }
            }
        }
    }

    fn type_of(&self, e: &Expr) -> &Type {
        self.typed.node_types.get(&e.id).unwrap_or(&Type::Unknown)
    }

    fn can_stand_for(&self, alias: &Alias, scope: &[Stmt]) -> bool {
        let item = match self.type_of(alias.place) {
            t if alias.is_view && !matches!(t, Type::Dict(..)) => return false,
            Type::List(t) | Type::Dict(_, t) if alias.is_item => t,
            t if !alias.is_item => t,
            _ => return false,
        };
        let Some(place) = place_of(alias.place, self.typed) else { return false };
        // Everything that the place depends on.
        let mut names = vec![alias.name.to_string(), place.root.clone()];
        // Only as long as the variable holds the same object.
        if let Some((object, ..)) = self.typed.shared_part(alias.place) {
            match &object.kind {
                ExprKind::Name(n) if !is_global(n) => names.push(n.clone()),
                _ => return false,
            }
        }
        if !item.is_mutable_value() || !is_simple_place(alias.place, &mut names) {
            return false;
        }
        if names.iter().any(|n| self.shared.contains(n)) || is_global(alias.name) || !alias.is_view && !self.is_changed(alias.name, scope) {
            return false;
        }
        let place = if alias.is_item { place.item() } else { place };
        let mut ok = true;
        each_stmt(scope, &mut |s| {
            ok &= bound_names(s).iter().all(|n| !names.contains(n));
            match &s.kind {
                StmtKind::Assign { target, .. } => ok &= self.keeps(target, &place, &names),
                StmtKind::AugAssign { target, op, .. } => {
                    let in_place = self.type_of(target).changes_in_place(*op);
                    ok &= in_place || self.keeps(target, &place, &names);
                }
                StmtKind::Delete(targets) => ok &= targets.iter().all(|t| self.keeps(t, &place, &names)),
                _ => {}
            }
        });
        walk_stmts(scope, &mut |e| match &e.kind {
            ExprKind::Lambda { body, .. } => ok &= !names.iter().any(|n| mentions(body, n)),
            ExprKind::ListComp { target, .. }
            | ExprKind::SetComp { target, .. }
            | ExprKind::DictComp { target, .. }
            | ExprKind::Generator { target, .. } => ok &= target_names(target).iter().all(|n| !names.contains(n)),
            ExprKind::Call { callee, .. } => {
                let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
                let is_append = matches!(kind, Some(CallKind::BuiltinMethod { method }) if method == "append");
                for changed in changed_places(e, self.typed) {
                    let other = place_of(changed, self.typed);
                    ok &= is_append || other.is_none_or(|p| p == place || !p.contains(&place));
                }
                // Another function can change a global variable.
                let on_alias = matches!(&callee.kind, ExprKind::Attr { value, .. } if mentions(value, alias.name));
                let is_own = kind.is_some_and(|k| k.function_key().is_some() && !matches!(k, CallKind::ClassInit(_)));
                ok &= !((is_global(&place.root) || place.is_in_object()) && is_own && !on_alias);
            }
            _ => {}
        });
        ok
    }

    /// Does `place` stay where it is if `target` gets another value?
    fn keeps(&self, target: &Expr, place: &Place, names: &[String]) -> bool {
        match &target.kind {
            ExprKind::Name(n) => !names.contains(n),
            ExprKind::Tuple(ts) => ts.iter().all(|t| self.keeps(t, place, names)),
            _ => place_of(target, self.typed).is_none_or(|t| !t.contains(place)),
        }
    }

    /// Is there a change of `name` in `scope`?
    fn is_changed(&self, name: &str, scope: &[Stmt]) -> bool {
        let is_part = |e: &Expr| self.typed.place_root(e) == Some(name);
        let mut found = false;
        each_stmt(scope, &mut |s| match &s.kind {
            StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => found |= is_part(target),
            StmtKind::Delete(targets) => found |= targets.iter().any(is_part),
            _ => {}
        });
        walk_stmts(scope, &mut |e| found |= changed_places(e, self.typed).into_iter().any(is_part));
        found
    }

    /// Can a use of `name` outside of `scope` see the value that `s` gives it?
    fn is_used_elsewhere(&self, name: &str, s: &Stmt, scope: &[Stmt], loops: &[&'a [Stmt]]) -> bool {
        let mut events = Vec::new();
        self.body.iter().for_each(|b| uses(b, name, &mut events));
        let inside = events_in(scope, name);
        let own = |id: NodeId| id == s.id || inside.contains(&id);
        let after = events.iter().skip_while(|(id, _)| *id != s.id).find(|(id, _)| !own(*id));
        if after.is_some_and(|(_, is_read)| *is_read) {
            return true;
        }
        loops.iter().any(|body| {
            let mut events = Vec::new();
            body.iter().for_each(|b| uses(b, name, &mut events));
            events.first().is_some_and(|(id, is_read)| *is_read && !own(*id))
        })
    }
}

fn parts(target: &Expr) -> Vec<&Expr> {
    match &target.kind {
        ExprKind::Tuple(items) => items.iter().flat_map(parts).collect(),
        _ => vec![target],
    }
}

/// Is `e` a constant that a function reads, or a part of one?
fn is_constant_place(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => is_constant_place(value),
        _ => constant_read(e).is_some(),
    }
}

fn events_in(scope: &[Stmt], name: &str) -> HashSet<NodeId> {
    let mut events = Vec::new();
    scope.iter().for_each(|s| uses(s, name, &mut events));
    events.into_iter().map(|(id, _)| id).collect()
}

/// The uses of `name` in the order of the program: the statement, and whether that reads it.
fn uses(s: &Stmt, name: &str, out: &mut Vec<(NodeId, bool)>) {
    let reads = match &s.kind {
        StmtKind::Assign { target, value, .. } => {
            mentions(value, name) || !matches!(target.kind, ExprKind::Name(_) | ExprKind::Tuple(_)) && mentions(target, name)
        }
        _ => s.own_exprs().into_iter().any(|e| mentions(e, name)),
    };
    if reads {
        out.push((s.id, true));
    }
    let binds = match &s.kind {
        StmtKind::Assign { target, .. } => match &target.kind {
            ExprKind::Name(n) => n == name,
            ExprKind::Tuple(ts) => ts.iter().any(|t| matches!(&t.kind, ExprKind::Name(n) if n == name)),
            _ => false,
        },
        _ => bound_names(s).iter().any(|n| n == name),
    };
    if binds {
        out.push((s.id, false));
    }
    s.blocks().into_iter().flatten().for_each(|s| uses(s, name, out));
}

fn target_names(target: &ForTarget) -> Vec<String> {
    match target {
        ForTarget::Name(n, ..) => vec![n.clone()],
        ForTarget::Tuple(items) => items.iter().map(|(n, ..)| n.clone()).collect(),
    }
}

/// The variables that a statement other than an assignment gives a value.
fn bound_names(s: &Stmt) -> Vec<String> {
    match &s.kind {
        StmtKind::For { target, .. } => target_names(target),
        StmtKind::With { var, .. } => var.iter().map(|(n, ..)| n.clone()).collect(),
        StmtKind::Try { handlers, .. } => handlers.iter().filter_map(|h| Some(h.name.as_ref()?.0.clone())).collect(),
        StmtKind::Match { arms, .. } => {
            let mut names = HashSet::new();
            arms.iter().for_each(|a| super::calls::pattern_names(&a.pattern, &mut names));
            names.into_iter().collect()
        }
        _ => Vec::new(),
    }
}

fn mentions(e: &Expr, name: &str) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if n == name) || e.children().into_iter().any(|c| mentions(c, name))
}

/// Can the place be written again with the same meaning? Adds the variables that it uses.
fn is_simple_place(e: &Expr, names: &mut Vec<String>) -> bool {
    fn is_simple_index(e: &Expr, names: &mut Vec<String>) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Str(_) | ExprKind::Bool(_) => true,
            ExprKind::Name(n) => {
                names.push(n.clone());
                !is_global(n)
            }
            ExprKind::Unary { expr, .. } => is_simple_index(expr, names),
            ExprKind::Binary { op: BinOp::Add | BinOp::Sub, left, right } => {
                is_simple_index(left, names) && is_simple_index(right, names)
            }
            _ => false,
        }
    }
    match &e.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { value, .. } => is_simple_place(value, names),
        ExprKind::Index { value, index } => is_simple_place(value, names) && is_simple_index(index, names),
        _ => false,
    }
}

pub fn each_stmt(stmts: &[Stmt], visit: &mut dyn FnMut(&Stmt)) {
    for s in stmts {
        visit(s);
        s.blocks().into_iter().for_each(|b| each_stmt(b, visit));
    }
}

pub fn apply(program: &mut Program, plan: &Plan) {
    let mut next_id = program.next_id;
    let mut top = Vec::new();
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => rewrite(&mut f.body, plan, &mut next_id),
            TopItem::Class(ClassDef { methods, .. }) | TopItem::Enum(EnumDef { methods, .. }) => {
                methods.iter_mut().for_each(|m| rewrite(&mut m.body, plan, &mut next_id));
            }
            // The statements that follow at the top level belong together.
            TopItem::Stmt(s) => top.push(s.clone()),
            _ => {}
        }
    }
    rewrite(&mut top, plan, &mut next_id);
    let mut top = top.into_iter();
    for item in &mut program.items {
        if let TopItem::Stmt(s) = item {
            *s = top.next().expect("as many statements as before");
        }
    }
    program.next_id = next_id;
}

fn rewrite(stmts: &mut [Stmt], plan: &Plan, next_id: &mut u32) {
    for i in 0..stmts.len() {
        let (before, rest) = stmts.split_at_mut(i + 1);
        let s = &mut before[i];
        if plan.contains(&s.id) {
            let mut fresh = || {
                *next_id += 1;
                NodeId(*next_id - 1)
            };
            let item_id = fresh();
            let alias = alias_of(s).map(|a| {
                let place = match &s.kind {
                    StmtKind::Assign { value, .. } if a.is_view => value,
                    _ => a.place,
                };
                (a.name.to_string(), place.clone())
            });
            let (Some((name, place)), kind) = (alias, &mut s.kind) else { continue };
            match kind {
                StmtKind::For { target, iter, body } => {
                    let hidden = format!("{}{}", ITEM, item_id.0);
                    let (var, new_iter) = match (&*target, &iter.kind) {
                        (ForTarget::Name(..), ExprKind::Call { .. }) => (hidden, keys(&place, &mut fresh)),
                        (ForTarget::Name(..), _) => (hidden, numbers(&place, &mut fresh)),
                        (ForTarget::Tuple(ns), ExprKind::Call { callee, .. }) => {
                            let is_dict = matches!(callee.kind, ExprKind::Attr { .. });
                            let new = if is_dict { keys(&place, &mut fresh) } else { numbers(&place, &mut fresh) };
                            // `_` can't be read.
                            (if ns[0].0 == "_" { hidden } else { ns[0].0.clone() }, new)
                        }
                        _ => continue,
                    };
                    *target = ForTarget::Name(var.clone(), fresh(), iter.span);
                    *iter = new_iter;
                    let index = Box::new(Expr { id: fresh(), kind: ExprKind::Name(var), span: place.span });
                    let span = place.span;
                    let item = Expr { id: fresh(), kind: ExprKind::Index { value: Box::new(place), index }, span };
                    replace(body, &name, &item, next_id);
                }
                kind => {
                    *kind = StmtKind::Expr(place.clone());
                    replace(rest, &name, &place, next_id);
                }
            }
        }
        stmts[i].blocks_mut().into_iter().for_each(|b| rewrite(b, plan, next_id));
    }
}

fn call(callee: Expr, args: Vec<Expr>, fresh: &mut dyn FnMut() -> NodeId, span: Span) -> Expr {
    let args = args.into_iter().map(|value| CallArg { name: None, value, span }).collect();
    Expr { id: fresh(), kind: ExprKind::Call { callee: Box::new(callee), args }, span }
}

fn copy_of(e: &Expr, fresh: &mut dyn FnMut() -> NodeId) -> Expr {
    let mut e = e.clone();
    fn renew(e: &mut Expr, fresh: &mut dyn FnMut() -> NodeId) {
        e.id = fresh();
        e.children_mut().into_iter().for_each(|c| renew(c, fresh));
    }
    renew(&mut e, fresh);
    e
}

/// `range(len(place))`
fn numbers(place: &Expr, fresh: &mut dyn FnMut() -> NodeId) -> Expr {
    let span = place.span;
    let list = copy_of(place, fresh);
    let len = Expr { id: fresh(), kind: ExprKind::Name("len".to_string()), span };
    let len = call(len, vec![list], fresh, span);
    let range = Expr { id: fresh(), kind: ExprKind::Name("range".to_string()), span };
    call(range, vec![len], fresh, span)
}

/// `list(place.keys())`
fn keys(place: &Expr, fresh: &mut dyn FnMut() -> NodeId) -> Expr {
    let span = place.span;
    let value = Box::new(copy_of(place, fresh));
    let method = Expr { id: fresh(), kind: ExprKind::Attr { value, name: "keys".to_string() }, span };
    let keys = call(method, Vec::new(), fresh, span);
    let list = Expr { id: fresh(), kind: ExprKind::Name("list".to_string()), span };
    call(list, vec![keys], fresh, span)
}

/// Puts `place` where `name` is used.
fn replace(stmts: &mut [Stmt], name: &str, place: &Expr, next_id: &mut u32) {
    fn in_expr(e: &mut Expr, name: &str, place: &Expr, next_id: &mut u32) {
        if matches!(&e.kind, ExprKind::Name(n) if n == name) {
            let span = e.span;
            *e = clone_expr_fresh(place, next_id);
            set_span(e, span);
            return;
        }
        e.children_mut().into_iter().for_each(|c| in_expr(c, name, place, next_id));
    }
    for s in stmts {
        s.own_exprs_mut().into_iter().for_each(|e| in_expr(e, name, place, next_id));
        s.blocks_mut().into_iter().for_each(|b| replace(b, name, place, next_id));
    }
}

/// Errors are shown where the name was.
fn set_span(e: &mut Expr, span: Span) {
    e.span = span;
    e.children_mut().into_iter().for_each(|c| set_span(c, span));
}
