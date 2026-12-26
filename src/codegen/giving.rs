//! Finds values that can be moved out of an object, because nobody reads them there again.
//!
//! Values are copied when they are assigned or returned. For trees and linked lists that would
//! copy everything below a node, so building one would take quadratic time:
//!
//! ```python
//! def insert(node: Node | None, v: int) -> Node:
//!     if node is None:
//!         return Node(v)
//!     node.left = insert(node.left, v)
//!     return node
//! ```
//!
//! The assignment replaces `node.left`, so `insert` may give back the very node it was given.
//! For such calls there is a second version of the function, which moves the value of that
//! parameter into its result.

use crate::ast::*;
use crate::check::changes::{field_path, is_inside};
use crate::check::{AttrKind, CallKind, ParamMode};
use crate::codegen::Codegen;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// A function and the parameter whose value it may move into its result.
pub type Version = (String, usize);

/// What can be moved in one version of a function.
#[derive(Default, Clone)]
pub struct Moves {
    /// Reads of variables and fields that can take the value.
    pub taken: HashSet<NodeId>,
    /// Calls that can use the version of the function for this parameter.
    pub calls: HashMap<NodeId, usize>,
}

#[derive(Default)]
pub struct Giving {
    /// What can be moved in all versions.
    pub everywhere: Moves,
    pub versions: HashMap<Version, Moves>,
}

pub fn version_suffix(param: usize) -> String {
    format!("__rat_give{}", param)
}

struct Finder<'c, 'a> {
    cg: &'c Codegen<'a>,
    fns: HashMap<String, &'a FnDef>,
    /// Can the program go on after an exception? Then it may see what was moved before it.
    can_catch: bool,
    found: Giving,
}

fn reads(e: &Expr, var: &str) -> bool {
    let mut found = false;
    e.walk(&mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == var));
    found
}

fn stmts_read(stmts: &[Stmt], var: &str) -> bool {
    let mut found = false;
    walk_stmts(stmts, &mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == var));
    found
}

fn root_of(path: &str) -> &str {
    path.split('.').next().unwrap_or(path)
}

fn overlaps(a: &str, b: &str) -> bool {
    a == b || is_inside(a, b) || is_inside(b, a)
}

/// Can working out `e` raise no exception?
fn is_simple(e: &Expr) -> bool {
    field_path(e).is_some()
        || matches!(
            e.kind,
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::None
        )
}

fn any_stmt(stmts: &[Stmt], test: &dyn Fn(&Stmt) -> bool) -> bool {
    stmts.iter().any(|s| test(s) || s.blocks().into_iter().any(|b| any_stmt(b, test)))
}

pub fn find_giving<'a>(cg: &Codegen<'a>, program: &'a Program) -> Giving {
    let mut fns = HashMap::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) => {
                fns.insert(f.name.clone(), f);
            }
            TopItem::Class(c) => {
                fns.extend(c.methods.iter().map(|m| (format!("{}::{}", c.name, m.name), m)));
            }
            _ => {}
        }
    }
    let script: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    let catches = |s: &Stmt| matches!(s.kind, StmtKind::Try { .. } | StmtKind::With { .. });
    let can_catch = fns.values().any(|f| any_stmt(&f.body, &catches))
        || script.iter().any(|s| any_stmt(std::slice::from_ref(*s), &catches));
    let bodies: Vec<(String, &FnDef)> = fns.iter().map(|(k, f)| (k.clone(), *f)).collect();
    let mut finder = Finder { cg, fns, can_catch, found: Giving::default() };
    finder.block(&script, None);
    for (key, f) in bodies {
        let body: Vec<&Stmt> = f.body.iter().collect();
        finder.block(&body, Some(&key));
    }
    finder.found
}

impl<'a> Finder<'_, 'a> {
    /// Finds what can be moved in `stmts` of the function `key`, whichever version runs.
    fn block(&mut self, stmts: &[&'a Stmt], key: Option<&str>) {
        for (i, s) in stmts.iter().enumerate() {
            if let StmtKind::Assign { target, value, .. } = &s.kind {
                if self.is_replaced_next(target, value, &stmts[i + 1..]) {
                    self.found.everywhere.taken.insert(value.id);
                } else if self.is_replaceable(target, key) {
                    let path = field_path(target);
                    if let Some(p) = self.given_param(value, &|p| Some(p) == path.as_deref()) {
                        self.found.everywhere.calls.insert(value.id, p);
                    }
                }
            }
            for b in s.blocks() {
                let b: Vec<&Stmt> = b.iter().collect();
                self.block(&b, key);
            }
        }
    }

    /// `rest = cur.next` where one of the next statements is `cur.next = other`.
    fn is_replaced_next(&self, target: &Expr, value: &Expr, next: &[&Stmt]) -> bool {
        let (Some(to), Some(from)) = (field_path(target), field_path(value)) else {
            return false;
        };
        if !matches!(value.kind, ExprKind::Attr { .. })
            || !self.can_take(value)
            || root_of(&to) == root_of(&from)
        {
            return false;
        }
        for s in next {
            match &s.kind {
                StmtKind::Assign { target, value, .. } => {
                    return field_path(target).as_ref() == Some(&from)
                        && !reads(value, root_of(&from))
                        && (!self.can_catch || is_simple(value));
                }
                // If `rest` is None, then `cur.next` is None, also after taking it.
                StmtKind::If { branches, else_body: None } if branches.len() == 1 => {
                    let ExprKind::Compare { left, ops } = &branches[0].0.kind else {
                        return false;
                    };
                    let is_none = matches!(ops.as_slice(), [(CmpOp::Is, e)] if e.kind == ExprKind::None);
                    if !is_none || field_path(left).as_ref() != Some(&to) {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        false
    }

    /// Does an assignment to `target` end the life of its old value? Giving a parameter a new
    /// value doesn't change what the caller has.
    fn is_replaceable(&self, target: &Expr, key: Option<&str>) -> bool {
        match &target.kind {
            ExprKind::Name(n) => {
                let Some(sig) = key.and_then(|k| self.cg.typed.func_sigs.get(k)) else {
                    return true;
                };
                let mut params = sig.params.iter().zip(&sig.param_modes);
                !params.any(|(p, mode)| p.name == *n && *mode != ParamMode::Owned)
            }
            ExprKind::Attr { .. } => self.can_take(target),
            _ => false,
        }
    }

    /// Can the value of this variable or field be moved out, leaving a default value?
    fn can_take(&self, e: &Expr) -> bool {
        let typed = self.cg.typed;
        let is_place = match &e.kind {
            ExprKind::Name(_) => !typed.fn_values.contains_key(&e.id),
            ExprKind::Attr { .. } => matches!(typed.attr_info.get(&e.id), Some(AttrKind::Field)),
            _ => false,
        };
        let has_default = match self.cg.declared_type(e) {
            Type::Optional(_)
            | Type::List(_)
            | Type::Dict(_, _)
            | Type::HashDict(_, _)
            | Type::Set(_)
            | Type::Str => true,
            Type::Class(c) => typed.classes.contains_key(&c) && !typed.dyn_classes.contains(&c),
            _ => false,
        };
        is_place
            && has_default
            && field_path(e).is_some()
            && !self.cg.gives_unboxed(e)
            && !typed.narrowed_class.contains_key(&e.id)
    }

    /// If `call` changes an argument that `matches`, and there is a version of the function that
    /// moves it into the result, gives the number of the parameter.
    fn given_param(&mut self, call: &Expr, matches: &dyn Fn(&str) -> bool) -> Option<usize> {
        let ExprKind::Call { args, .. } = &call.kind else {
            return None;
        };
        let typed = self.cg.typed;
        let info = typed.call_info.get(&call.id)?;
        let key = match &info.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassMethod { class_name, method } if !typed.dyn_classes.contains(class_name) => {
                format!("{}::{}", class_name, method)
            }
            _ => return None,
        };
        let sig = typed.func_sigs.get(&key)?;
        if sig.is_async || !self.fns.contains_key(&key) {
            return None;
        }
        let mut given = info.arg_map.iter().enumerate().filter_map(|(pi, ai)| {
            let arg = &args[(*ai)?].value;
            let fits = sig.param_modes[pi] == ParamMode::BorrowMut && matches(&field_path(arg)?);
            fits.then_some((pi, arg))
        });
        let (pi, arg) = given.next()?;
        if given.next().is_some()
            || !self.can_take(arg)
            || self.cg.declared_type(arg) != sig.params[pi].ty
        {
            return None;
        }
        self.has_version(&key, pi).then_some(pi)
    }

    /// Looks for what the version of `key` for the parameter `pi` can move.
    fn has_version(&mut self, key: &str, pi: usize) -> bool {
        let version = (key.to_string(), pi);
        if let Some(moves) = self.found.versions.get(&version) {
            return !moves.taken.is_empty() || !moves.calls.is_empty();
        }
        let typed = self.cg.typed;
        let param = &typed.func_sigs[key].params[pi].name;
        if typed.rebound_params.get(key).is_some_and(|r| r.contains(param)) {
            return false;
        }
        // While looking, a recursive call counts as one that can move it.
        let mut moves = Moves::default();
        moves.calls.insert(NodeId(u32::MAX), pi);
        self.found.versions.insert(version.clone(), moves);
        let mut moves = Moves::default();
        let f = self.fns[key];
        self.last_uses(&f.body, param, false, &mut moves);
        let found = !moves.taken.is_empty() || !moves.calls.is_empty();
        if found {
            self.found.versions.insert(version, moves);
        } else {
            self.found.versions.remove(&version);
        }
        found
    }

    /// Finds the last uses of `param`. `later` says if it can be read after `stmts`.
    fn last_uses(&mut self, stmts: &'a [Stmt], param: &str, later: bool, moves: &mut Moves) {
        for (i, s) in stmts.iter().enumerate() {
            let rest = &stmts[i + 1..];
            match &s.kind {
                StmtKind::Return(Some(e)) => self.moved_part(e, param, moves),
                StmtKind::Assign { target, value, .. } => {
                    let is_last = match rest.first().map(|s| &s.kind) {
                        _ if later || stmts_read(rest, param) || reads(target, param) => false,
                        Some(StmtKind::Return(Some(e))) if is_simple(value) => is_simple(e) || !self.can_catch,
                        _ => !self.can_catch,
                    };
                    if is_last && field_path(target).is_some() {
                        self.moved_part(value, param, moves);
                    }
                }
                StmtKind::If { branches, else_body } => {
                    let later = later || stmts_read(rest, param);
                    for (_, b) in branches {
                        self.last_uses(b, param, later, moves);
                    }
                    self.last_uses(else_body.as_deref().unwrap_or_default(), param, later, moves);
                }
                StmtKind::While { body, .. } => self.last_uses(body, param, true, moves),
                // The loop, or the match, may still borrow it.
                StmtKind::For { iter, .. } if reads(iter, param) => {}
                StmtKind::Match { subject, .. } if reads(subject, param) => {}
                StmtKind::For { body, .. } => self.last_uses(body, param, true, moves),
                StmtKind::Match { arms, .. } => {
                    let later = later || stmts_read(rest, param);
                    for arm in arms {
                        self.last_uses(&arm.body, param, later, moves);
                    }
                }
                _ => {}
            }
        }
    }

    /// Finds the part of `value` that can take `param` or a field of it, if that isn't used
    /// after `value`.
    fn moved_part(&mut self, value: &Expr, param: &str, moves: &mut Moves) {
        let is_part = |e: &Expr| field_path(e).is_some_and(|p| root_of(&p) == param);
        if is_part(value) {
            if self.can_take(value) {
                moves.taken.insert(value.id);
            }
            return;
        }
        let ExprKind::Call { args, .. } = &value.kind else {
            return;
        };
        let users = args.iter().filter(|a| reads(&a.value, param)).count();
        match self.cg.typed.call_info.get(&value.id).map(|c| &c.kind) {
            Some(CallKind::ClassFieldInit(_) | CallKind::ClassInit(_)) => {
                let is_init = matches!(
                    self.cg.typed.call_info.get(&value.id).map(|c| &c.kind),
                    Some(CallKind::ClassInit(_))
                );
                let can_raise = is_init || !args.iter().all(|a| is_simple(&a.value));
                let part = args.iter().map(|a| &a.value).find(|a| is_part(a));
                // `__init__` may borrow it only.
                let is_owned = !is_init || part.is_some_and(|p| self.is_owned_arg(value, p));
                if let Some(part) = part.filter(|p| {
                    users == 1 && is_owned && !(can_raise && self.can_catch) && self.can_take(p)
                }) {
                    moves.taken.insert(part.id);
                }
            }
            _ => {
                if let Some(p) = self.given_param(value, &|p| root_of(p) == param) {
                    moves.calls.insert(value.id, p);
                }
            }
        }
    }

    fn is_owned_arg(&self, call: &Expr, arg: &Expr) -> bool {
        let typed = self.cg.typed;
        let (Some(info), ExprKind::Call { args, .. }) = (typed.call_info.get(&call.id), &call.kind) else {
            return false;
        };
        let CallKind::ClassInit(class) = &info.kind else {
            return false;
        };
        let Some(sig) = typed.func_sigs.get(&format!("{}::__init__", class)) else {
            return false;
        };
        let at = info.arg_map.iter().position(|ai| ai.is_some_and(|ai| args[ai].value.id == arg.id));
        at.is_some_and(|pi| sig.param_modes[pi] == ParamMode::Owned)
    }
}

impl Codegen<'_> {
    /// Can the value be moved out of the variable or field that `e` reads?
    pub fn is_taken(&self, e: &Expr) -> bool {
        let id = &e.id;
        self.taken == Some(*id)
            || self.giving.everywhere.taken.contains(id)
            || self.version_moves().is_some_and(|m| m.taken.contains(id))
    }

    /// The parameter whose value the function called here may move into its result.
    pub fn given_param(&self, call_id: NodeId) -> Option<usize> {
        let here = self.version_moves().and_then(|m| m.calls.get(&call_id));
        here.or_else(|| self.giving.everywhere.calls.get(&call_id)).copied()
    }

    fn version_moves(&self) -> Option<&Moves> {
        self.giving.versions.get(self.version.as_ref()?)
    }

    /// The object to call `key` on while one of its fields is lent to the call: a copy of the
    /// fields that the method reads. None if the object itself can be used.
    pub fn receiver_copy(
        &self,
        recv: &Expr,
        recv_ref: &str,
        key: &str,
        arg_map: &[Option<usize>],
        args: &[CallArg],
        modes: &[ParamMode],
    ) -> Option<String> {
        let root = self.typed.place_root(recv)?;
        let is_lent = arg_map.iter().zip(modes).any(|(ai, mode)| {
            let Some(arg) = ai.map(|ai| &args[ai].value).filter(|_| *mode == ParamMode::BorrowMut) else {
                return false;
            };
            self.typed.place_root(arg) == Some(root)
                && match (field_path(recv), field_path(arg)) {
                    (Some(r), Some(a)) => overlaps(&r, &a),
                    _ => true,
                }
        });
        if !is_lent {
            return None;
        }
        let class = key.split("::").next().unwrap_or(key);
        let is_plain = matches!(self.node_type(recv), Type::Class(_))
            && self.typed.classes.contains_key(class)
            && !self.typed.dyn_classes.contains(class);
        let fields = self.self_reads.get(key).cloned().flatten().filter(|_| is_plain);
        Some(match fields {
            Some(fields) => {
                let copies: String = fields
                    .iter()
                    .map(|f| {
                        let f = crate::types::escape_rust_ident(f);
                        format!("{}: (({}).{}).clone(), ", f, recv_ref, f)
                    })
                    .collect();
                let class = crate::types::escape_rust_type_name(class);
                format!("&{} {{ {}..Default::default() }}", class, copies)
            }
            None => format!("&({}).clone()", recv_ref),
        })
    }
}

/// The fields of `self` that each method reads, also in the methods it calls. None if it uses
/// `self` in another way.
pub fn find_self_reads(cg: &Codegen, program: &Program) -> HashMap<String, Option<HashSet<String>>> {
    let mut reads: HashMap<String, Option<HashSet<String>>> = HashMap::new();
    let mut calls: HashMap<String, Vec<String>> = HashMap::new();
    for item in &program.items {
        let TopItem::Class(c) = item else {
            continue;
        };
        for m in &c.methods {
            let mut fields = HashSet::new();
            let mut called = Vec::new();
            let (mut uses, mut known) = (0, 0);
            walk_stmts(&m.body, &mut |e| {
                let is_self = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == "self");
                match &e.kind {
                    ExprKind::Name(_) if is_self(e) => uses += 1,
                    ExprKind::Attr { value, name } if is_self(value) => {
                        if let Some(AttrKind::Field) = cg.typed.attr_info.get(&e.id) {
                            known += 1;
                            fields.insert(name.clone());
                        }
                    }
                    ExprKind::Call { callee, .. } => {
                        let on_self = matches!(&callee.kind, ExprKind::Attr { value, .. } if is_self(value));
                        if let (true, Some(CallKind::ClassMethod { class_name, method })) =
                            (on_self, cg.typed.call_info.get(&e.id).map(|c| &c.kind))
                        {
                            known += 1;
                            called.push(format!("{}::{}", class_name, method));
                        }
                    }
                    _ => {}
                }
            });
            let key = format!("{}::{}", c.name, m.name);
            reads.insert(key.clone(), (uses == known).then_some(fields));
            calls.insert(key, called);
        }
    }
    loop {
        let mut changed = false;
        for (key, called) in &calls {
            for other in called {
                let theirs = reads.get(other).cloned().flatten();
                let Some(mine) = reads.get_mut(key).filter(|m| m.is_some()) else {
                    break;
                };
                match (mine.as_mut(), theirs) {
                    (Some(m), Some(t)) => {
                        let before = m.len();
                        m.extend(t);
                        changed |= m.len() > before;
                    }
                    _ => {
                        *mine = None;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return reads;
        }
    }
}
