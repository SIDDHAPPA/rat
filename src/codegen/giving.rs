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
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::calls::may_use_global;
use crate::check::modes::{collect_pat_rebound, is_init};
use crate::check::{AttrKind, CallKind, ParamMode};
use crate::codegen::Codegen;
use crate::scope::is_global;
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
    /// Statements `x.right = y` that move `y`, but give it back if there is an exception later.
    /// Holds both places.
    pub put_back: HashMap<NodeId, (Expr, Expr)>,
    /// Statements `self.next = next` after which `next` is read from `self.next`. A call of
    /// `super().__init__` can store more than one.
    pub stored: HashMap<NodeId, Vec<(String, Expr)>>,
    /// In an `__init__` that is lent a parameter: how to give it back after an exception.
    pub guard: Option<Guard>,
    /// Statements `self.next = next` that have to wait until after another statement, because
    /// the ones in between lend `next` to methods of `self`.
    pub delayed: HashMap<NodeId, Vec<Delayed>>,
}

#[derive(Clone)]
pub struct Delayed {
    /// The parameter is stored after this statement.
    pub after: NodeId,
    pub param: Expr,
    pub field: Expr,
    /// Has `super().__init__` stored it? Then take it out of the field until then.
    pub is_lent: bool,
}

/// How an `__init__` gives back the parameter `param` if there is an exception in the statement
/// `start` or after it.
#[derive(Clone)]
pub struct Guard {
    pub start: NodeId,
    pub param: Expr,
    pub stores: Vec<GuardedStore>,
    /// `super().__init__` tells its caller how to undo what it did, for exceptions after it.
    pub gives_undo: bool,
}

/// A statement that moves the parameter into `field`, and what may be changed there later.
#[derive(Clone)]
pub struct GuardedStore {
    pub stmt: NodeId,
    /// None if `super().__init__` moved it, which then knows how to undo that.
    pub field: Option<Expr>,
    pub is_lent: bool,
    pub saves: Vec<Save>,
}

/// What is enough to save of a value.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    /// The length: the list only gets longer.
    Len,
    /// The length and the order: the list is sorted or reversed too.
    Order,
    Copy,
}

/// A part of the stored value whose old value is saved before the first statement that may
/// change it.
#[derive(Clone)]
pub struct Save {
    pub place: Expr,
    pub how: How,
    /// The statements that may change it. True if the statement replaces the value, so that the
    /// old one can be moved.
    pub at: Vec<(NodeId, bool)>,
}

#[derive(Default)]
pub struct Giving {
    /// What can be moved in all versions.
    pub everywhere: Moves,
    pub versions: HashMap<Version, Moves>,
}

/// What `emit_block` has to do for the `Guard` of the `__init__` that it writes.
#[derive(Default)]
pub struct Guarded {
    /// Statements that store the parameter, and the variable that says so.
    pub moved: HashMap<NodeId, String>,
    /// What to save before a statement: the variable of the store, the variable for the old
    /// value, what to save, and whether to move it.
    pub saves: HashMap<NodeId, Vec<(String, String, Save, bool)>>,
}

/// A parameter of `__init__` that is stored after the statement `after`.
pub struct Waiting {
    pub after: NodeId,
    pub param: String,
    /// The lines that store it.
    pub lines: Vec<String>,
}

pub fn version_suffix(param: usize) -> String {
    format!("__rat_give{}", param)
}

struct Finder<'c, 'a> {
    cg: &'c Codegen<'a>,
    program: &'a Program,
    fns: HashMap<String, &'a FnDef>,
    /// Functions with exceptions that can be caught. Then the program goes on, and may see what
    /// was moved before the exception.
    caught: HashSet<String>,
    /// Can other tasks see global variables while they are changed?
    has_tasks: bool,
    found: Giving,
}

/// Where an `__init__` stores a parameter.
struct Store<'a> {
    stmt: &'a Stmt,
    /// The fields that can have the value after `stmt`.
    fields: Vec<&'a Expr>,
    value: &'a Expr,
    /// The call of another `__init__` that stores it, and the version of that to lend it to.
    lent: Option<(NodeId, Version)>,
    /// Is the parameter read after `stmt`?
    is_read: bool,
    /// Is the value certainly in the field when the `__init__` is done, and unchanged?
    is_certain: bool,
    /// The statement that `stmt` has to wait for.
    after: Option<NodeId>,
}

impl Store<'_> {
    /// Notes how to read the parameter `param` after it was stored.
    fn add_reads(&self, param: &str, moves: &mut Moves) {
        if let Some(after) = self.after {
            let field = self.fields[0].clone();
            let delayed = Delayed { after, param: self.value.clone(), field, is_lent: self.lent.is_some() };
            moves.delayed.entry(self.stmt.id).or_default().push(delayed);
        }
        if self.is_read {
            let stored = moves.stored.entry(self.stmt.id).or_default();
            stored.push((param.to_string(), self.fields[0].clone()));
        }
    }
}

/// A statement that may change a stored value.
struct Change<'a> {
    stmt: NodeId,
    /// The part that changes.
    place: &'a Expr,
    how: How,
    replaces: bool,
}

pub fn is_init_key(key: &str) -> bool {
    key.split_once("::").is_some_and(|(_, method)| is_init(method))
}

/// Is this the copy of an `__init__` that `super().__init__()` calls?
pub fn is_super_init_key(key: &str) -> bool {
    is_init_key(key) && !key.ends_with("::__init__")
}

/// What is around the statements of an `__init__` that are looked at.
#[derive(Clone, Copy)]
struct Around {
    /// Are they the body itself?
    is_top: bool,
    /// Can nobody see in which order fields get their values, if there is an exception?
    can_wait: bool,
}

/// A parameter that is looked at.
struct Param<'p> {
    key: &'p str,
    name: &'p str,
    /// Can exceptions of the function be caught?
    caught: bool,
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

/// The expressions of `s` itself, without those in its blocks.
fn own_exprs(s: &Stmt) -> Vec<&Expr> {
    match &s.kind {
        StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => vec![value, target],
        StmtKind::Expr(e) => vec![e],
        StmtKind::Return(e) => e.iter().collect(),
        StmtKind::Raise(e, cause) => e.iter().chain(cause).collect(),
        StmtKind::If { branches, .. } => branches.iter().map(|(c, _)| c).collect(),
        StmtKind::While { cond, .. } => vec![cond],
        StmtKind::For { iter, .. } => vec![iter],
        StmtKind::With { ctx_expr, .. } => vec![ctx_expr],
        StmtKind::Match { subject, arms } => {
            std::iter::once(subject).chain(arms.iter().filter_map(|a| a.guard.as_ref())).collect()
        }
        StmtKind::Assert { cond, msg } => std::iter::once(cond).chain(msg).collect(),
        StmtKind::Delete(targets) => targets.iter().collect(),
        StmtKind::Try { .. } | StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => Vec::new(),
    }
}

/// Does `s` give the variable `var` another value? Leaves out the statements in its blocks.
fn binds(s: &Stmt, var: &str) -> bool {
    fn assigns(t: &Expr, var: &str) -> bool {
        match &t.kind {
            ExprKind::Name(n) => n == var,
            ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().any(|t| assigns(t, var)),
            _ => false,
        }
    }
    match &s.kind {
        StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => assigns(target, var),
        StmtKind::Delete(targets) => targets.iter().any(|t| assigns(t, var)),
        StmtKind::For { target: ForTarget::Name(n, _, _), .. } => n == var,
        StmtKind::For { target: ForTarget::Tuple(items), .. } => items.iter().any(|(n, _, _)| n == var),
        StmtKind::Try { handlers, .. } => {
            handlers.iter().any(|h| h.name.as_ref().is_some_and(|(n, _, _)| n == var))
        }
        StmtKind::With { var: name, .. } => name.as_ref().is_some_and(|(n, _, _)| n == var),
        StmtKind::Match { arms, .. } => {
            let mut names = HashSet::new();
            arms.iter().for_each(|a| collect_pat_rebound(&a.pattern, &mut names));
            names.contains(var)
        }
        _ => false,
    }
}

/// Is `e` the test `var is not None`?
fn is_none_test(e: &Expr, var: &str) -> bool {
    matches!(&e.kind, ExprKind::Compare { left, ops }
        if matches!(&left.kind, ExprKind::Name(n) if n == var)
            && matches!(ops.as_slice(), [(CmpOp::IsNot | CmpOp::NotEq, e)] if e.kind == ExprKind::None))
}

fn root_of(path: &str) -> &str {
    path.split('.').next().unwrap_or(path)
}

fn overlaps(a: &str, b: &str) -> bool {
    a == b || is_inside(a, b) || is_inside(b, a)
}

fn any_stmt(stmts: &[Stmt], test: &dyn Fn(&Stmt) -> bool) -> bool {
    stmts.iter().any(|s| test(s) || s.blocks().into_iter().any(|b| any_stmt(b, test)))
}

/// Does working out `e` read or change `path`, or something in it?
fn touches(e: &Expr, path: &str) -> bool {
    if let Some(p) = field_path(e) {
        return overlaps(&p, path);
    }
    match &e.kind {
        // `self.f()` reads all of `self`.
        ExprKind::Call { callee, args } => {
            let of_receiver = match &callee.kind {
                ExprKind::Attr { value, .. } => touches(value, path),
                _ => touches(callee, path),
            };
            of_receiver || args.iter().any(|a| touches(&a.value, path))
        }
        _ => e.children().into_iter().any(|c| touches(c, path)),
    }
}

/// The variable that the place `e` is in, and the field of it. No field if `e` is the variable,
/// or one of its items.
fn access(e: &Expr) -> Option<(&str, Option<&str>)> {
    match &e.kind {
        ExprKind::Name(n) => Some((n, None)),
        ExprKind::Attr { value, name } => {
            let (root, field) = access(value)?;
            Some((root, field.or(Some(name))))
        }
        ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => access(value),
        // A method may return its object.
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { value, .. } => access(value),
            _ => None,
        },
        _ => None,
    }
}

/// Finds the functions that can run while a `try` or a context manager waits for their
/// exceptions. Goes by names alone, so it can find too many.
fn find_caught(cg: &Codegen, program: &Program) -> HashSet<String> {
    let typed = cg.typed;
    let mut bodies: HashMap<String, &FnDef> = HashMap::new();
    let mut script = Vec::new();
    for item in &program.items {
        let (owner, methods) = match item {
            TopItem::Func(f) => {
                bodies.insert(f.name.clone(), f);
                continue;
            }
            TopItem::Stmt(s) => {
                script.push(s);
                continue;
            }
            TopItem::Class(c) => (&c.name, &c.methods),
            TopItem::Enum(e) => (&e.name, &e.methods),
            _ => continue,
        };
        bodies.extend(methods.iter().map(|m| (format!("{}::{}", owner, m.name), m)));
    }

    fn waiting<'s>(cg: &Codegen, s: &'s Stmt, out: &mut Vec<&'s Expr>) {
        if waits(cg, s) {
            walk_stmts(std::slice::from_ref(s), &mut |e| out.push(e));
        } else {
            s.blocks().into_iter().flatten().for_each(|s| waiting(cg, s, out));
        }
    }
    let mut next = Vec::new();
    let all = bodies.values().flat_map(|f| &f.body).chain(script.iter().copied());
    all.clone().for_each(|s| waiting(cg, s, &mut next));
    if next.is_empty() {
        return HashSet::new();
    }
    // These can be called where no name tells it.
    for s in all {
        walk_stmts(std::slice::from_ref(s), &mut |e| {
            if let ExprKind::Lambda { body, .. } = &e.kind {
                body.walk(&mut |e| next.push(e));
            }
        });
    }
    let mut found: HashSet<String> = typed.fn_values.values().cloned().collect();
    found.extend(bodies.keys().filter(|k| k.contains("::__") && !k.ends_with("::__init__")).cloned());
    for sig in typed.func_sigs.values() {
        sig.params.iter().filter_map(|p| p.default.as_ref()).for_each(|d| d.walk(&mut |e| next.push(e)));
    }
    for class in typed.classes.values() {
        class.fields.iter().filter_map(|f| f.default.as_ref()).for_each(|d| d.walk(&mut |e| next.push(e)));
    }

    let mut methods: HashMap<&str, Vec<&String>> = HashMap::new();
    for key in bodies.keys() {
        if let Some((_, m)) = key.split_once("::") {
            methods.entry(m).or_default().push(key);
        }
    }
    let mut to_read: Vec<String> = found.iter().cloned().collect();
    loop {
        for e in std::mem::take(&mut next) {
            let mut keys: Vec<String> = Vec::new();
            match &e.kind {
                ExprKind::Name(n) => keys.extend([n.clone(), format!("{}::__init__", n)]),
                ExprKind::Attr { name, .. } => {
                    keys.extend(methods.get(name.as_str()).into_iter().flatten().map(|k| k.to_string()))
                }
                ExprKind::Call { .. } => match typed.call_info.get(&e.id).map(|c| &c.kind) {
                    Some(CallKind::UserFn(f) | CallKind::Spawn(f)) => keys.push(f.clone()),
                    Some(CallKind::ClassInit(c)) => keys.push(format!("{}::__init__", c)),
                    _ => {}
                },
                _ => {}
            }
            for key in keys {
                if bodies.contains_key(&key) && found.insert(key.clone()) {
                    to_read.push(key);
                }
            }
        }
        if to_read.is_empty() {
            return found;
        }
        for f in std::mem::take(&mut to_read).iter().filter_map(|k| bodies.get(k)) {
            walk_stmts(&f.body, &mut |e| next.push(e));
        }
    }
}

/// Can the program go on after an exception in this statement? Closing a file or releasing a
/// `Mutex` doesn't show what the exception left behind.
fn waits(cg: &Codegen, s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Try { .. } => true,
        StmtKind::With { ctx_expr, .. } => !matches!(cg.node_type(ctx_expr), Type::File | Type::BinaryFile | Type::Mutex(_)),
        _ => false,
    }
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
    let bodies: Vec<(String, &FnDef)> = fns.iter().map(|(k, f)| (k.clone(), *f)).collect();
    let has_tasks = cg.typed.func_sigs.values().any(|s| s.is_async)
        || cg.typed.call_info.values().any(|c| matches!(c.kind, CallKind::Spawn(_)));
    let mut finder = Finder { cg, program, fns, caught: find_caught(cg, program), has_tasks, found: Giving::default() };
    let inits: Vec<String> = finder.fns.keys().filter(|k| is_init_key(k)).cloned().collect();
    for key in inits {
        finder.stored_params(&key);
    }
    finder.block(&script, &[], None, false, false);
    for (key, f) in bodies {
        let body: Vec<&Stmt> = f.body.iter().collect();
        let caught = finder.caught.contains(&key);
        finder.block(&body, &[], Some(&key), caught, false);
    }
    finder.found
}

impl<'a> Finder<'_, 'a> {
    /// Finds what can be moved in `stmts` of the function `key`, whichever version runs.
    /// `caught` says if the program can go on after an exception here, and then see what was
    /// moved before it.
    /// `in_try` says if that can happen in the function itself, which then also sees its variables.
    /// `after` are the statements that run after `stmts`, if that is certain.
    fn block(&mut self, stmts: &[&'a Stmt], after: &[&'a Stmt], key: Option<&str>, caught: bool, in_try: bool) {
        for (i, s) in stmts.iter().enumerate() {
            let next = || stmts[i + 1..].iter().chain(after).copied().collect::<Vec<_>>();
            if let StmtKind::Assign { target, value, .. } = &s.kind {
                let is_quiet = self.is_quiet(value);
                if self.is_replaced_next(target, value, &next(), key, caught, in_try) {
                    self.found.everywhere.taken.insert(value.id);
                } else if let Some(part) = self.part_replaced_next(target, value, &next(), key, caught, in_try) {
                    self.found.everywhere.taken.insert(part);
                } else if self.is_replaceable(target, key) {
                    let path = field_path(target);
                    // `t = Tree(t.items)` ends the life of `t.items` too.
                    let is_target = |p: &str| path.as_ref().is_some_and(|t| p == t || is_inside(p, t));
                    let is_free = |p: &str| is_target(p) && (is_quiet || !is_global(root_of(p)));
                    if let Some(part) = self.constructor_part(value, &is_free, caught) {
                        self.found.everywhere.taken.insert(part);
                    } else if let Some(p) = self
                        .given_param(value, &is_target)
                        .or_else(|| self.lent_to_constructor(value, &is_free))
                    {
                        self.found.everywhere.calls.insert(value.id, p);
                    }
                }
            }
            let in_try = in_try || waits(self.cg, s);
            // `if self.head is not None: n.next = self.head` goes on after the `if`.
            let after = if matches!(s.kind, StmtKind::If { .. }) { next() } else { Vec::new() };
            for b in s.blocks() {
                let b: Vec<&Stmt> = b.iter().collect();
                self.block(&b, &after, key, caught || in_try, in_try);
            }
        }
    }

    /// Does working out `e` run no other code of the program? That could read a global variable.
    fn is_quiet(&self, e: &Expr) -> bool {
        fn is_plain(ty: &Type) -> bool {
            match ty {
                Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::None => true,
                Type::List(t) | Type::Set(t) | Type::Items(t) | Type::Optional(t) => is_plain(t),
                Type::Dict(k, v) => is_plain(k) && is_plain(v),
                Type::Tuple(ts) | Type::Union(ts) => ts.iter().all(is_plain),
                _ => false,
            }
        }
        let has_plain_parts = |e: &Expr| e.children().into_iter().all(|c| is_plain(&self.cg.node_type(c)));
        let mut ok = true;
        e.walk(&mut |e| {
            ok &= match &e.kind {
                ExprKind::Name(_) | ExprKind::Attr { .. } => true,
                ExprKind::Lambda { .. } | ExprKind::Await(_) => false,
                ExprKind::Call { callee, args } => {
                    let is_method_ok = match &callee.kind {
                        ExprKind::Attr { value, .. } => is_plain(&self.cg.node_type(value)),
                        _ => true,
                    };
                    match self.cg.typed.call_info.get(&e.id).map(|c| &c.kind) {
                        Some(CallKind::ClassFieldInit(_)) => true,
                        Some(CallKind::ClassInit(_)) => self.is_safe_constructor(e),
                        Some(CallKind::Builtin(_) | CallKind::BuiltinMethod { .. } | CallKind::MathFn(_)) => {
                            is_method_ok && args.iter().all(|a| is_plain(&self.cg.node_type(&a.value)))
                        }
                        _ => false,
                    }
                }
                _ => has_plain_parts(e),
            }
        });
        ok
    }

    /// `rest = cur.next` where one of the next statements is `cur.next = other`.
    fn is_replaced_next(
        &self,
        target: &Expr,
        value: &Expr,
        next: &[&Stmt],
        key: Option<&str>,
        caught: bool,
        in_try: bool,
    ) -> bool {
        field_path(value).is_some_and(|from| {
            self.can_take(value) && self.is_path_replaced(target, &from, next, key, caught, in_try)
        })
    }

    /// `n = Node(v, self.head)` where one of the next statements is `self.head = n`. Gives the
    /// argument that can be moved.
    fn part_replaced_next(
        &self,
        target: &Expr,
        value: &Expr,
        next: &[&Stmt],
        key: Option<&str>,
        caught: bool,
        in_try: bool,
    ) -> Option<NodeId> {
        let ExprKind::Call { args, .. } = &value.kind else {
            return None;
        };
        let is_quiet = self.is_quiet(value);
        let mut parts = args.iter().filter_map(|a| field_path(&a.value).filter(|_| self.can_take(&a.value)));
        parts.find_map(|from| {
            let is_free = (is_quiet || !is_global(root_of(&from)))
                && self.is_path_replaced(target, &from, next, key, caught, in_try);
            is_free.then(|| self.constructor_part(value, &|p| p == from, caught || in_try)).flatten()
        })
    }

    /// Is `from` given a new value in one of the next statements after an assignment to `target`,
    /// before anything can notice that its value was moved?
    fn is_path_replaced(
        &self,
        target: &Expr,
        from: &str,
        next: &[&Stmt],
        key: Option<&str>,
        caught: bool,
        in_try: bool,
    ) -> bool {
        let Some(to) = field_path(target) else {
            return false;
        };
        let var = root_of(from);
        if root_of(&to) == var {
            return false;
        }
        let is_seen = in_try || caught && !self.is_local(var, key);
        let is_free = |e: &Expr| {
            !touches(e, from) && (!is_global(var) || self.is_quiet(e)) && (!is_seen || self.is_safe(e))
        };
        let leaves = |s: &Stmt| matches!(s.kind, StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue);
        for s in next {
            match &s.kind {
                StmtKind::Assign { target, value, .. } if field_path(target).as_deref() == Some(from) => {
                    return self.is_replaceable(target, key) && is_free(value);
                }
                // This has nothing to do with it.
                StmtKind::Assign { target, value, .. }
                    if field_path(target).is_some_and(|p| !overlaps(&p, from)) && is_free(value) => {}
                StmtKind::AugAssign { target, value, .. }
                    if !is_seen
                        && field_path(target).is_some_and(|p| !overlaps(&p, from))
                        && is_free(value)
                        && self.cg.node_type(target).is_copy() => {}
                _ if !is_global(var)
                    && !stmts_read(std::slice::from_ref(*s), var)
                    && !any_stmt(std::slice::from_ref(*s), &leaves)
                    && (!is_seen || matches!(&s.kind, StmtKind::Assign { target, value, .. }
                        if field_path(target).is_some() && self.is_safe(value))) => {}
                // If `rest` is None, then `cur.next` is None, also after taking it.
                StmtKind::If { branches, else_body: None } if branches.len() == 1 => {
                    let is_none = match &branches[0].0.kind {
                        ExprKind::Compare { left, ops } => {
                            matches!(ops.as_slice(), [(CmpOp::Is | CmpOp::Eq, e)] if e.kind == ExprKind::None)
                                && field_path(left).as_ref() == Some(&to)
                        }
                        ExprKind::Unary { op: UnaryOp::Not, expr } => self.is_object_test(expr, &to),
                        _ => false,
                    };
                    if !is_none {
                        return false;
                    }
                }
                _ => return false,
            }
        }
        false
    }

    fn is_local(&self, var: &str, key: Option<&str>) -> bool {
        let sig = key.and_then(|k| self.cg.typed.func_sigs.get(k));
        var != "self" && !is_global(var) && sig.is_some_and(|s| !s.params.iter().any(|p| p.name == var))
    }

    /// Is `e` just `path`, which holds an object or None? Then `if path:` is false only for None.
    fn is_object_test(&self, e: &Expr, path: &str) -> bool {
        field_path(e).as_deref() == Some(path)
            && matches!(self.cg.node_type(e), Type::Optional(t)
                if matches!(*t, Type::Class(_) | Type::GenericClass(_, _)))
    }

    /// Is it certain that working out `e` raises no exception?
    fn is_safe(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::Bool(_) | ExprKind::None => true,
            ExprKind::List(items) => items.is_empty(),
            ExprKind::Dict(items) => items.is_empty(),
            ExprKind::Call { args, .. } => {
                self.is_safe_constructor(e) && args.iter().all(|a| self.is_safe(&a.value))
            }
            _ => field_path(e).is_some(),
        }
    }

    /// Does `call` make an object without running code that can raise an exception, apart from
    /// its arguments?
    fn is_safe_constructor(&self, call: &Expr) -> bool {
        let typed = self.cg.typed;
        let Some(info) = typed.call_info.get(&call.id) else {
            return false;
        };
        let is_plain = |e: &Expr| !matches!(e.kind, ExprKind::Call { .. }) && self.is_safe(e);
        let given = |i: usize| info.arg_map.get(i).is_some_and(|ai| ai.is_some());
        match &info.kind {
            CallKind::ClassFieldInit(class) => {
                let fields = typed.classes[class].fields.iter().enumerate();
                fields.filter(|(i, _)| !given(*i)).all(|(_, f)| f.default.as_ref().is_none_or(is_plain))
            }
            CallKind::ClassInit(class) => {
                let key = format!("{}::__init__", class);
                let (Some(f), Some(sig)) = (self.fns.get(&key), typed.func_sigs.get(&key)) else {
                    return false;
                };
                let defaults = typed.classes[class].fields.iter().map(|f| f.default.as_ref());
                sig.param_modes.iter().all(|m| *m == ParamMode::Owned)
                    && sig.params.iter().map(|p| p.default.as_ref()).chain(defaults).flatten().all(is_plain)
                    && f.body.iter().all(|s| match &s.kind {
                        StmtKind::Assign { target, value, .. } => field_path(target).is_some() && is_plain(value),
                        StmtKind::Expr(e) => matches!(e.kind, ExprKind::Str(_)),
                        StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => true,
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    /// Can `s` surely not raise an exception?
    fn is_safe_stmt(&self, s: &Stmt) -> bool {
        match &s.kind {
            StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => true,
            StmtKind::Assign { target, value, .. } => field_path(target).is_some() && self.is_safe(value),
            StmtKind::Expr(e) => match &e.kind {
                ExprKind::Str(_) => true,
                ExprKind::Call { callee, args } => {
                    let ExprKind::Attr { value: list, name } = &callee.kind else {
                        return false;
                    };
                    let Type::List(item) = self.cg.node_type(list) else {
                        return false;
                    };
                    let is_known = match name.as_str() {
                        "append" | "reverse" | "clear" => true,
                        // A key can fail, and so can comparing objects.
                        "sort" => {
                            matches!(*item, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes)
                                && args.iter().all(|a| a.name.as_deref() == Some("reverse"))
                        }
                        _ => false,
                    };
                    is_known && field_path(list).is_some() && args.iter().all(|a| self.is_safe(&a.value))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Do `stmts` return a value, without any chance of an exception?
    fn is_safe_tail(&self, stmts: &[Stmt]) -> bool {
        for s in stmts {
            match &s.kind {
                StmtKind::Assign { target, value, .. } if field_path(target).is_some() && self.is_safe(value) => {}
                StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
                StmtKind::Return(e) => return e.as_ref().is_none_or(|e| self.is_safe(e)),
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
            | Type::Set(_)
            | Type::Str
            | Type::Bytes => true,
            Type::Class(c) | Type::GenericClass(c, _) => {
                typed.classes.contains_key(&c) && !typed.dyn_classes.contains(&c)
            }
            _ => false,
        };
        is_place
            && has_default
            // Others can see a shared object, and copying a pointer to one is cheap.
            && !typed.is_handle_expr(e)
            && typed.shared_part(e).is_none()
            && field_path(e).is_some_and(|p| !self.has_tasks || !is_global(root_of(&p)))
            && !self.cg.gives_unboxed(e)
            && !typed.is_specific(&e.id)
    }

    /// In `Node(v, self.head)`, finds the argument that `matches`, if it can be moved into the
    /// new object.
    fn constructor_part(&self, call: &Expr, matches: &dyn Fn(&str) -> bool, caught: bool) -> Option<NodeId> {
        let ExprKind::Call { args, .. } = &call.kind else {
            return None;
        };
        let typed = self.cg.typed;
        let info = typed.call_info.get(&call.id)?;
        let is_part = |a: &CallArg| field_path(&a.value).is_some_and(|p| matches(&p));
        let at = args.iter().position(is_part)?;
        match &info.kind {
            CallKind::ClassFieldInit(_) => {}
            CallKind::ClassInit(class) => {
                // `__init__` may only borrow it.
                let sig = typed.func_sigs.get(&format!("{}::__init__", class))?;
                let param = info.arg_map.iter().position(|ai| *ai == Some(at))?;
                if sig.param_modes[param] != ParamMode::Owned {
                    return None;
                }
            }
            _ => return None,
        }
        let part = &args[at].value;
        let path = field_path(part)?;
        // Without `__init__`, it is moved after everything else is worked out.
        if matches!(info.kind, CallKind::ClassFieldInit(_)) {
            let is_apart = args.iter().enumerate().all(|(i, a)| i == at || !self.may_change_path(&a.value, &path));
            return (is_apart && self.can_take(part)).then_some(part.id);
        }
        let is_apart = args.iter().enumerate().all(|(i, a)| i == at || !touches(&a.value, &path));
        // Arguments before it are worked out before it is moved.
        let is_safe = || self.is_safe_constructor(call) && args[at..].iter().all(|a| self.is_safe(&a.value));
        (is_apart && self.can_take(part) && (!caught || is_safe())).then_some(part.id)
    }

    /// Can working out `e` change `path`, or something in it? May say yes too often.
    fn may_change_path(&self, e: &Expr, path: &str) -> bool {
        if !touches(e, path) {
            return false;
        }
        let var = root_of(path);
        let field = path.split('.').nth(1);
        let hits = |e: &Expr| {
            access(e).is_some_and(|(v, f)| v == var && (f.is_none() || field.is_none() || f == field))
        };
        let mut found = false;
        e.walk(&mut |e| {
            found = found
                || match (&e.kind, field) {
                    (ExprKind::Lambda { .. }, _) => true,
                    (_, Some(field)) => self.call_may_change(e, &hits, field, &mut HashSet::new()),
                    (ExprKind::Call { .. }, None) => {
                        let kind = self.cg.typed.call_info.get(&e.id).map(|c| &c.kind);
                        touches(e, path) && !matches!(kind, Some(CallKind::Builtin(_)))
                    }
                    _ => self.cg.has_changing_operators() && touches(e, path),
                }
        });
        found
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
        if sig.is_async || sig.is_generator || !self.fns.contains_key(&key) {
            return None;
        }
        let given = |mode: ParamMode| {
            info.arg_map.iter().enumerate().filter_map(move |(pi, ai)| {
                let arg = &args[(*ai)?].value;
                (sig.param_modes[pi] == mode && matches(&field_path(arg)?)).then_some((pi, arg))
            })
        };
        let mut changed = given(ParamMode::BorrowMut);
        let Some((pi, arg)) = changed.next() else {
            // `h = push(h, 1)` where `push` only stores `h` in its result.
            let found = given(ParamMode::Borrow).find(|(pi, arg)| {
                let root = field_path(arg).map(|p| root_of(&p).to_string()).unwrap_or_default();
                self.can_take(arg)
                    && Codegen::fits(&sig.params[*pi].ty, &self.cg.declared_type(arg))
                    && !(is_global(&root) && may_use_global(self.program, typed, &key, &root))
                    && self.has_version(&key, *pi)
            });
            return found.map(|(pi, _)| pi);
        };
        if changed.next().is_some()
            || !self.can_take(arg)
            || (!Codegen::fits(&sig.params[pi].ty, &self.cg.declared_type(arg))
                && !Codegen::fits(&sig.params[pi].ty, &self.cg.node_type(arg)))
        {
            return None;
        }
        self.has_version(&key, pi).then_some(pi)
    }

    /// The statements of an `__init__` that can move its parameter `param` into the object, like
    /// `self.next = next`. At most one of them runs. Later reads of `next` can read `self.next`.
    fn storing(&self, key: &str, param: &str) -> Vec<Store<'a>> {
        let mut found = Vec::new();
        if let Some(f) = self.fns.get(key) {
            if !any_stmt(&f.body, &|s| binds(s, param)) {
                self.find_stores(&f.body, param, Around { is_top: true, can_wait: true }, &mut found);
            }
        }
        found
    }

    fn find_stores(&self, stmts: &'a [Stmt], param: &str, around: Around, found: &mut Vec<Store<'a>>) {
        for (i, s) in stmts.iter().enumerate() {
            let rest = &stmts[i + 1..];
            if let Some(mut store) = self.stores(s, param) {
                let field = store.fields[0];
                store.is_read = stmts_read(rest, param);
                if store.lent.is_some() && !(around.is_top && self.changes(&stmts[..i], field, None).is_empty()) {
                    store.is_certain = false;
                }
                if store.is_read && !(store.is_certain && self.can_read_field(rest, field, param)) {
                    store.after = self.can_wait(rest, field, param).filter(|_| around.can_wait && store.is_certain);
                    store.is_read = false;
                    if store.after.is_none() {
                        return;
                    }
                }
                let returns = |s: &Stmt| matches!(s.kind, StmtKind::Return(_));
                store.is_certain &= around.is_top
                    && !any_stmt(stmts, &returns)
                    && self.changes(stmts, field, Some(s.id)).is_empty();
                found.push(store);
                return;
            }
            let before = found.len();
            let blocks = s.blocks();
            let can_look = !stmts_read(rest, param)
                && match &s.kind {
                    StmtKind::If { .. } | StmtKind::Match { .. } => true,
                    StmtKind::With { ctx_expr, .. } => !reads(ctx_expr, param),
                    // Another block may run after the one that stores it.
                    StmtKind::Try { .. } => blocks.iter().filter(|b| stmts_read(b, param)).count() == 1,
                    _ => false,
                };
            if can_look {
                let can_wait = around.can_wait && !matches!(s.kind, StmtKind::Try { .. } | StmtKind::With { .. });
                for b in blocks {
                    self.find_stores(b, param, Around { is_top: false, can_wait }, found);
                }
                // `if next is not None: self.next = next` leaves None there otherwise.
                if let ([store], true) = (&mut found[before..], around.is_top) {
                    let field = store.fields[0];
                    let (_, name) = access(field).unwrap_or_default();
                    let starts_as_none = self.cg.typed.classes.values().all(|c| {
                        let mut same = c.fields.iter().filter(|f| Some(f.name.as_str()) == name);
                        same.all(|f| f.default.as_ref().is_none_or(|d| d.kind == ExprKind::None))
                    });
                    store.is_certain = store.lent.is_none()
                        && starts_as_none
                        && matches!(self.cg.declared_type(field), Type::Optional(_))
                        && matches!(&s.kind, StmtKind::If { branches, else_body: None }
                            if branches.len() == 1
                                && (is_none_test(&branches[0].0, param) || self.is_object_test(&branches[0].0, param))
                                && branches[0].1.iter().any(|s| s.id == store.stmt.id))
                        && !any_stmt(stmts, &|s| matches!(s.kind, StmtKind::Return(_)))
                        && self.changes(stmts, field, Some(store.stmt.id)).is_empty();
                }
            }
            if found.len() > before {
                return;
            }
        }
    }

    /// Finds how `s` itself stores the parameter.
    fn stores(&self, s: &'a Stmt, param: &str) -> Option<Store<'a>> {
        let found = |fields, value, lent, is_certain| Store {
            stmt: s,
            fields,
            value,
            lent,
            is_certain,
            is_read: false,
            after: None,
        };
        let typed = self.cg.typed;
        match &s.kind {
            StmtKind::Assign { target, value, .. } => {
                let fits = matches!(&value.kind, ExprKind::Name(n) if n == param)
                    && matches!(&target.kind, ExprKind::Attr { value, .. }
                        if matches!(&value.kind, ExprKind::Name(n) if n == "self"))
                    && self.can_take(target)
                    && self.can_take(value)
                    && self.cg.declared_type(target) == self.cg.declared_type(value);
                fits.then(|| found(vec![target], value, None, true))
            }
            // `super().__init__(next)` stores it.
            StmtKind::Expr(call) => {
                let ExprKind::Call { args, .. } = &call.kind else {
                    return None;
                };
                let info = typed.call_info.get(&call.id)?;
                let CallKind::ClassMethod { class_name, method } = &info.kind else {
                    return None;
                };
                let callee = format!("{}::{}", class_name, method);
                if !is_init(method) {
                    return None;
                }
                let is_param = |a: &CallArg| matches!(&a.value.kind, ExprKind::Name(n) if n == param);
                let at = args.iter().position(is_param)?;
                let pi = info.arg_map.iter().position(|ai| *ai == Some(at))?;
                let sig = typed.func_sigs.get(&callee)?;
                // Arguments before it may read it too, if they are done with it then.
                let is_free = info.arg_map.iter().zip(&sig.params).zip(&sig.param_modes).all(|((ai, p), mode)| {
                    let Some(ai) = ai.filter(|ai| *ai != at && reads(&args[*ai].value, param)) else {
                        return true;
                    };
                    ai < at && (p.ty.is_copy() || *mode == ParamMode::Owned && sig.param_modes[pi] == ParamMode::Owned)
                });
                let is_in_order = info.arg_map.iter().flatten().zip(info.arg_map.iter().flatten().skip(1)).all(|(a, b)| a < b);
                if !is_free || !is_in_order {
                    return None;
                }
                let value = &args[at].value;
                let fits = sig.param_modes[pi] != ParamMode::BorrowMut
                    && self.can_take(value)
                    && self.cg.declared_type(value) == sig.params[pi].ty;
                let inner = self.storing(&callee, &sig.params[pi].name);
                let is_certain = inner.len() == 1 && inner[0].is_certain;
                let mut fields: Vec<&Expr> = Vec::new();
                for f in inner.iter().flat_map(|s| &s.fields) {
                    if !fields.iter().any(|other| field_path(other) == field_path(f)) {
                        fields.push(f);
                    }
                }
                (fits && !fields.is_empty()).then(|| found(fields, value, Some((call.id, (callee, pi))), is_certain))
            }
            _ => None,
        }
    }

    /// Can `stmts` read the parameter from `field`, where it was stored just before? Not after
    /// something has changed there.
    fn can_read_field(&self, stmts: &'a [Stmt], field: &'a Expr, param: &str) -> bool {
        let mut is_shared = any_stmt(stmts, &|s| {
            matches!(&s.kind, StmtKind::With { ctx_expr, .. } if reads(ctx_expr, param))
        });
        walk_stmts(stmts, &mut |e| {
            is_shared |= match &e.kind {
                ExprKind::Lambda { .. } => reads(e, param),
                // The call may borrow all of `self`.
                ExprKind::Call { callee, args } => {
                    reads(callee, "self")
                        && args.iter().any(|a| reads(&a.value, param))
                        && !self.only_looks(e, callee)
                }
                _ => false,
            }
        });
        !is_shared && self.reads_before_changes(stmts, field, param, &mut false)
    }

    /// Does the method call `call` leave the fields of `self` free to be looked at, other than
    /// the one it is called on?
    fn only_looks(&self, call: &Expr, callee: &Expr) -> bool {
        let typed = self.cg.typed;
        let ExprKind::Attr { value: receiver, .. } = &callee.kind else {
            return false;
        };
        match typed.call_info.get(&call.id).map(|c| &c.kind) {
            Some(CallKind::ClassMethod { class_name, method }) => {
                let sig = typed.func_sigs.get(&format!("{}::{}", class_name, method));
                field_path(receiver).is_some() && sig.is_some_and(|s| !s.self_mut && !s.is_async)
            }
            Some(CallKind::BuiltinMethod { .. }) => {
                field_path(receiver).is_some_and(|p| p.starts_with("self."))
                    && !typed.is_specific(&receiver.id)
            }
            _ => false,
        }
    }

    /// If nothing uses `field` up to the last read of the parameter in `stmts`, the parameter can
    /// be stored after that. Gives the statement with the last read.
    fn can_wait(&self, stmts: &[Stmt], field: &Expr, param: &str) -> Option<NodeId> {
        let (_, name) = access(field)?;
        let last = stmts.iter().rposition(|s| stmts_read(std::slice::from_ref(s), param))?;
        let stmts = &stmts[..=last];
        // Counts the uses of `self`, and those that surely are of something else in it.
        let (mut uses, mut known) = (0, 0);
        let is_self = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == "self");
        walk_stmts(stmts, &mut |e| match &e.kind {
            ExprKind::Name(_) if is_self(e) => uses += 1,
            ExprKind::Attr { value, name: other } if is_self(value) => {
                let is_field = matches!(self.cg.typed.attr_info.get(&e.id), Some(AttrKind::Field));
                known += usize::from(is_field && Some(other.as_str()) != name);
            }
            ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Attr { value, .. } if is_self(value)) => {
                if let Some(CallKind::ClassMethod { class_name, method }) =
                    self.cg.typed.call_info.get(&e.id).map(|c| &c.kind)
                {
                    let used = self.cg.self_reads.get(&format!("{}::{}", class_name, method));
                    let is_apart = used.and_then(|u| u.as_ref()).is_some_and(|u| !name.is_some_and(|n| u.contains(n)));
                    known += usize::from(is_apart);
                }
            }
            _ => {}
        });
        // It is stored before a `return` too, but nothing may run after that.
        let returns = |s: &Stmt| matches!(s.kind, StmtKind::Return(_));
        let waits = |s: &Stmt| matches!(s.kind, StmtKind::Try { .. } | StmtKind::With { .. });
        let can_return = !any_stmt(stmts, &returns) || !any_stmt(stmts, &waits);
        (uses == known && can_return).then(|| stmts[last].id)
    }

    fn reads_before_changes(&self, stmts: &'a [Stmt], field: &'a Expr, param: &str, changed: &mut bool) -> bool {
        stmts.iter().all(|s| {
            let is_read = own_exprs(s).into_iter().any(|e| reads(e, param));
            let changes_first = self.expr_changes(s, field);
            let changes = !self.changes(std::slice::from_ref(s), field, None).is_empty();
            let ok = match &s.kind {
                // The new value is worked out before the change.
                StmtKind::Assign { .. } | StmtKind::AugAssign { .. } => !is_read || !*changed && !changes_first,
                StmtKind::If { .. } => {
                    *changed |= changes_first;
                    let blocks = s.blocks();
                    (!is_read || !*changed)
                        && blocks.into_iter().all(|b| self.reads_before_changes(b, field, param, &mut changed.clone()))
                }
                _ => !stmts_read(std::slice::from_ref(s), param) || !*changed && !changes,
            };
            *changed |= changes;
            ok
        })
    }

    /// Can a call or an operator in `s`, outside its blocks, change `field` of `self`?
    fn expr_changes(&self, s: &Stmt, field: &Expr) -> bool {
        let Some((_, Some(name))) = access(field) else {
            return true;
        };
        let hits = |e: &Expr| access(e).is_some_and(|(v, f)| v == "self" && f.is_none_or(|f| f == name));
        let mut found = false;
        for e in own_exprs(s) {
            e.walk(&mut |e| found = found || self.call_may_change(e, &hits, name, &mut HashSet::new()));
        }
        found
    }

    /// Finds statements that may change `field` of `self`, or something in it. May find too many.
    fn changes(&self, stmts: &'a [Stmt], field: &'a Expr, except: Option<NodeId>) -> Vec<Change<'a>> {
        let mut found = Vec::new();
        self.add_changes(stmts, field, except, &mut found);
        found
    }

    fn add_changes(&self, stmts: &'a [Stmt], field: &'a Expr, except: Option<NodeId>, found: &mut Vec<Change<'a>>) {
        let Some((_, Some(name))) = access(field) else {
            return;
        };
        let hits = |e: &Expr| access(e).is_some_and(|(v, f)| v == "self" && f.is_none_or(|f| f == name));
        for s in stmts.iter().filter(|s| Some(s.id) != except) {
            let mut add = |place: &'a Expr, how, replaces| {
                found.push(Change { stmt: s.id, place, how, replaces });
            };
            let part = |e: &'a Expr| self.plain_part(e).unwrap_or(field);
            let is_list = |e: &Expr| matches!(self.cg.declared_type(e), Type::List(_)) && field_path(e).is_some();
            match &s.kind {
                StmtKind::Assign { target, value, .. } => match &target.kind {
                    ExprKind::Tuple(items) if items.iter().any(|t| access(t).is_none() || hits(t)) => {
                        add(field, How::Copy, false)
                    }
                    _ if hits(target) => {
                        let replaces = self.can_take(target)
                            && self.is_safe(value)
                            && field_path(target).is_some_and(|p| !touches(value, &p));
                        add(part(target), How::Copy, replaces);
                    }
                    _ => {}
                },
                StmtKind::AugAssign { target, op, .. } if hits(target) => {
                    let grows = *op == AugOp::Add && is_list(target);
                    add(part(target), if grows { How::Len } else { How::Copy }, false)
                }
                StmtKind::Delete(targets) => {
                    targets.iter().filter(|t| hits(t)).for_each(|t| add(part(t), How::Copy, false))
                }
                StmtKind::With { ctx_expr, .. } if hits(ctx_expr) => add(field, How::Copy, false),
                StmtKind::Expr(Expr { id, kind: ExprKind::Call { callee, args }, .. }) => {
                    if let (Some(CallKind::BuiltinMethod { method }), ExprKind::Attr { value, .. }) =
                        (self.cg.typed.call_info.get(id).map(|c| &c.kind), &callee.kind)
                    {
                        if self.is_mutating(value, method) && hits(value) {
                            // The order of numbers takes as much space as the numbers.
                            let has_big_items = matches!(self.cg.node_type(value), Type::List(t) if !t.is_copy());
                            let how = match method.as_str() {
                                "append" | "extend" if is_list(value) => How::Len,
                                "sort" | "reverse" if is_list(value) && has_big_items => How::Order,
                                _ => How::Copy,
                            };
                            add(part(value), how, false);
                        }
                        // Only the rest of the statement is left to look at.
                        let mut found = false;
                        let mut look = |e: &Expr| {
                            e.walk(&mut |e| {
                                found = found || self.call_may_change(e, &hits, name, &mut HashSet::new())
                            })
                        };
                        look(value);
                        args.iter().for_each(|a| look(&a.value));
                        if found {
                            add(field, How::Copy, false);
                        }
                        continue;
                    }
                }
                _ => {}
            }
            if self.expr_changes(s, field) {
                add(field, How::Copy, false);
            }
            s.blocks().into_iter().for_each(|b| self.add_changes(b, field, except, found));
        }
    }

    /// The longest start of `e` that is a field of a field, without items or calls. It is found
    /// before a statement just as in it.
    fn plain_part(&self, e: &'a Expr) -> Option<&'a Expr> {
        let is_field = |e: &Expr| {
            let mut ok = field_path(e).is_some_and(|p| p.starts_with("self."));
            e.walk(&mut |e| {
                ok &= !self.cg.typed.is_specific(&e.id)
                    && (!matches!(e.kind, ExprKind::Attr { .. })
                        || matches!(self.cg.typed.attr_info.get(&e.id), Some(AttrKind::Field)))
            });
            ok
        };
        match &e.kind {
            ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => self.plain_part(value),
            ExprKind::Attr { value, .. } => is_field(e).then_some(e).or_else(|| self.plain_part(value)),
            _ => None,
        }
    }

    fn is_mutating(&self, receiver: &Expr, method: &str) -> bool {
        let ty = self.cg.node_type(receiver);
        let is_dict = matches!(ty, Type::Dict(_, _));
        is_mutating_builtin_method(matches!(ty, Type::List(_)), is_dict, method)
    }

    /// What to save of `field` before it changes: as few and as small parts as possible, none
    /// inside another one. Nothing can go wrong in `safe`, the last ones of `stmts`, or after them.
    fn saves(&self, stmts: &'a [Stmt], safe: &[Stmt], store: &Store<'a>) -> Vec<Save> {
        let of_field = |f: &&'a Expr| self.changes(stmts, f, Some(store.stmt.id));
        let mut changes: Vec<Change> = store.fields.iter().flat_map(of_field).collect();
        changes.retain(|c| !safe.iter().any(|s| s.id == c.stmt));
        let path = |e: &Expr| field_path(e).unwrap_or_default();
        changes.sort_by_key(|c| path(c.place).len());
        let mut saves: Vec<Save> = Vec::new();
        for c in changes {
            let p = path(c.place);
            match saves.iter_mut().find(|s| overlaps(&p, &path(&s.place))) {
                Some(save) => {
                    let is_same = path(&save.place) == p;
                    save.how = if is_same { save.how.max(c.how) } else { How::Copy };
                    save.at.push((c.stmt, is_same && c.replaces));
                }
                None => saves.push(Save {
                    place: c.place.clone(),
                    how: c.how,
                    at: vec![(c.stmt, c.replaces)],
                }),
            }
        }
        saves
    }

    /// Finds parameters of `__init__` that can be moved into the object.
    fn stored_params(&mut self, key: &str) {
        let Some(sig) = self.cg.typed.func_sigs.get(key) else {
            return;
        };
        for (p, mode) in sig.params.iter().zip(&sig.param_modes) {
            if *mode != ParamMode::Owned {
                continue;
            }
            for s in self.storing(key, &p.name) {
                let is_moved = s.lent.as_ref().is_none_or(|(_, (callee, pi))| {
                    self.cg.typed.func_sigs[callee].param_modes[*pi] == ParamMode::Owned
                });
                if is_moved {
                    self.found.everywhere.taken.insert(s.value.id);
                    s.add_reads(&p.name, &mut self.found.everywhere);
                }
            }
        }
    }

    /// `Node(v, self.head)` where `__init__` can raise an exception: finds the parameter that can
    /// be lent. The version of `__init__` for it gives the value back after an exception.
    fn lent_to_constructor(&mut self, call: &Expr, matches: &dyn Fn(&str) -> bool) -> Option<usize> {
        let ExprKind::Call { args, .. } = &call.kind else {
            return None;
        };
        let typed = self.cg.typed;
        let info = typed.call_info.get(&call.id)?;
        let CallKind::ClassInit(class) = &info.kind else {
            return None;
        };
        let key = format!("{}::__init__", class);
        let sig = typed.func_sigs.get(&key)?;
        let at = args.iter().position(|a| field_path(&a.value).is_some_and(|p| matches(&p)))?;
        let pi = info.arg_map.iter().position(|ai| *ai == Some(at))?;
        let arg = &args[at].value;
        let path = field_path(arg)?;
        let is_apart = info.arg_map.iter().zip(&sig.param_modes).all(|(ai, mode)| match ai {
            Some(ai) if *ai != at => {
                let other = &args[*ai].value;
                match mode {
                    ParamMode::BorrowMut => !reads(other, root_of(&path)),
                    _ => !self.may_change_path(other, &path),
                }
            }
            _ => true,
        });
        let ty = &sig.params[pi].ty;
        if !is_apart
            || sig.param_modes[pi] == ParamMode::BorrowMut
            || !self.can_take(arg)
            || (!Codegen::fits(ty, &self.cg.declared_type(arg)) && !Codegen::fits(ty, &self.cg.node_type(arg)))
        {
            return None;
        }
        self.lend_to_init((key, pi))?;
        Some(pi)
    }

    /// Adds the version of an `__init__` that gives a parameter back after an exception.
    fn lend_to_init(&mut self, version: Version) -> Option<()> {
        if self.found.versions.contains_key(&version) {
            return Some(());
        }
        let (key, pi) = &version;
        let name = &self.cg.typed.func_sigs.get(key)?.params[*pi].name;
        let stores = self.storing(key, name);
        let param = stores.first()?.value.clone();
        let body = &self.fns.get(key)?.body;
        let mut moves = Moves::default();
        for store in &stores {
            store.add_reads(name, &mut moves);
            match &store.lent {
                Some((call, callee)) => {
                    moves.calls.insert(*call, callee.1);
                    self.lend_to_init(callee.clone())?;
                }
                None => {
                    moves.taken.insert(store.value.id);
                }
            }
        }
        let has_store = |s: &Stmt| stores.iter().any(|store| store.stmt.id == s.id);
        let start = body.iter().position(|s| any_stmt(std::slice::from_ref(s), &has_store))?;
        let gives_undo = is_super_init_key(key);
        // Nothing can go wrong from here on, unless a child class goes on after it.
        let safe_from = match gives_undo {
            true => body.len(),
            false => body.iter().rposition(|s| !self.is_safe_stmt(s)).map_or(0, |i| i + 1),
        };
        let is_safe = safe_from <= start || safe_from == start + 1 && has_store(&body[start]);
        if gives_undo || !is_safe {
            let stores = stores.iter().map(|store| GuardedStore {
                stmt: store.stmt.id,
                field: (store.lent.is_none() || store.after.is_some()).then(|| store.fields[0].clone()),
                is_lent: store.lent.is_some(),
                saves: self.saves(&body[start..], &body[safe_from..], store),
            });
            moves.guard = Some(Guard { start: body[start].id, param, stores: stores.collect(), gives_undo });
        }
        self.found.versions.insert(version, moves);
        Some(())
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
        let caught = self.caught.contains(key);
        self.last_uses(&f.body, &Param { key, name: param, caught }, false, &mut moves);
        let found = !moves.taken.is_empty() || !moves.calls.is_empty();
        if found {
            self.found.versions.insert(version, moves);
        } else {
            self.found.versions.remove(&version);
        }
        found
    }

    /// Finds the last uses of `param`. `later` says if it can be read after `stmts`.
    fn last_uses(&mut self, stmts: &'a [Stmt], param: &Param, later: bool, moves: &mut Moves) {
        for (i, s) in stmts.iter().enumerate() {
            let rest = &stmts[i + 1..];
            match &s.kind {
                StmtKind::Return(Some(e)) => self.moved_part(e, param, moves),
                StmtKind::Assign { target, value, .. } => {
                    let is_last = !later
                        && !stmts_read(rest, param.name)
                        && !reads(target, param.name)
                        && field_path(target).is_some();
                    if !is_last {
                        continue;
                    }
                    if !param.caught || self.is_safe_tail(rest) {
                        self.moved_part(value, param, moves);
                    } else if self.can_put_back(target, value, rest, param) {
                        moves.taken.insert(value.id);
                        moves.put_back.insert(s.id, (target.clone(), value.clone()));
                    }
                }
                StmtKind::If { branches, else_body } => {
                    let later = later || stmts_read(rest, param.name);
                    for (_, b) in branches {
                        self.last_uses(b, param, later, moves);
                    }
                    self.last_uses(else_body.as_deref().unwrap_or_default(), param, later, moves);
                }
                StmtKind::While { body, .. } => self.last_uses(body, param, true, moves),
                // The loop, or the match, may still borrow it.
                StmtKind::For { iter, .. } if reads(iter, param.name) => {}
                StmtKind::Match { subject, .. } if reads(subject, param.name) => {}
                StmtKind::For { body, .. } => self.last_uses(body, param, true, moves),
                StmtKind::Match { arms, .. } => {
                    let later = later || stmts_read(rest, param.name);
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
    fn moved_part(&mut self, value: &Expr, param: &Param, moves: &mut Moves) {
        let is_part = |p: &str| root_of(p) == param.name;
        if field_path(value).is_some_and(|p| is_part(&p)) {
            if self.can_take(value) {
                moves.taken.insert(value.id);
            }
        } else if let Some(part) = self.constructor_part(value, &is_part, param.caught) {
            moves.taken.insert(part);
        } else if let Some(p) = self
            .given_param(value, &is_part)
            .or_else(|| self.lent_to_constructor(value, &is_part))
        {
            moves.calls.insert(value.id, p);
        }
    }

    /// `x.right = y` where an exception in `rest` could show the caller that `y` was moved. Then
    /// `y` gets its value back from `x.right`, so nothing in `rest` may change that.
    fn can_put_back(&self, target: &Expr, value: &Expr, rest: &[Stmt], param: &Param) -> bool {
        let typed = self.cg.typed;
        let (Some((var, Some(field))), Some((root, _))) = (access(target), access(value)) else {
            return false;
        };
        let (to, from) = (self.cg.declared_type(target), self.cg.declared_type(value));
        let rebound = typed.rebound_params.get(param.key);
        if root != param.name
            || field_path(value).is_none()
            || !self.can_take(target)
            || !self.can_take(value)
            || (to != from && to != Type::Optional(Box::new(from)))
            || rebound.is_some_and(|r| r.contains(var))
            || !matches!(rest.last().map(|s| &s.kind), Some(StmtKind::Return(Some(_))))
            || any_stmt(rest, &|s| matches!(s.kind, StmtKind::Try { .. } | StmtKind::With { .. }))
        {
            return false;
        }
        // The variable may only be moved where nothing can go wrong any more.
        let mut returned = HashSet::new();
        let returns_safely = self.returns_safely(rest, &mut returned);
        let mut moved_early = false;
        walk_stmts(rest, &mut |e| {
            moved_early |= matches!(&e.kind, ExprKind::Name(n) if n == var)
                && (typed.moved_nodes.contains(&e.id) || self.found.everywhere.taken.contains(&e.id))
                && !returned.contains(&e.id);
        });
        returns_safely && !moved_early && !self.may_change(rest, var, field, &mut HashSet::new())
    }

    fn returns_safely(&self, stmts: &[Stmt], returned: &mut HashSet<NodeId>) -> bool {
        stmts.iter().all(|s| match &s.kind {
            StmtKind::Return(Some(e)) => {
                e.walk(&mut |e| {
                    returned.insert(e.id);
                });
                self.is_safe(e)
            }
            _ => s.blocks().into_iter().all(|b| self.returns_safely(b, returned)),
        })
    }

    /// Can `stmts` change the field `field` of the variable `var`? May say yes too often.
    fn may_change(&self, stmts: &[Stmt], var: &str, field: &str, seen: &mut HashSet<(String, String)>) -> bool {
        let hits = |e: &Expr| access(e).is_some_and(|(v, f)| v == var && f.is_none_or(|f| f == field));
        fn assigns(t: &Expr, hits: &dyn Fn(&Expr) -> bool) -> bool {
            match &t.kind {
                ExprKind::Tuple(items) => items.iter().any(|t| assigns(t, hits)),
                _ => hits(t),
            }
        }
        for s in stmts {
            let changes = match &s.kind {
                StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => assigns(target, &hits),
                StmtKind::Delete(targets) => targets.iter().any(hits),
                StmtKind::With { ctx_expr, .. } => hits(ctx_expr) || binds(s, var),
                _ => binds(s, var),
            };
            if changes || s.blocks().into_iter().any(|b| self.may_change(b, var, field, seen)) {
                return true;
            }
        }
        let mut found = false;
        // Nested blocks are searched too, more than once.
        walk_stmts(stmts, &mut |e| found = found || self.call_may_change(e, &hits, field, seen));
        found
    }

    fn call_may_change(
        &self,
        e: &Expr,
        hits: &dyn Fn(&Expr) -> bool,
        field: &str,
        seen: &mut HashSet<(String, String)>,
    ) -> bool {
        let typed = self.cg.typed;
        let ExprKind::Call { callee, args } = &e.kind else {
            // Operators may be methods that change their object.
            return self.cg.has_changing_operators() && e.children().into_iter().any(hits);
        };
        let receiver = match &callee.kind {
            ExprKind::Attr { value, .. } => Some(value.as_ref()),
            _ => None,
        };
        let any_hit = receiver.is_some_and(hits) || args.iter().any(|a| hits(&a.value));
        let Some(info) = typed.call_info.get(&e.id).filter(|_| any_hit) else {
            return any_hit;
        };
        let key = match &info.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassInit(c) => format!("{}::__init__", c),
            CallKind::ClassMethod { class_name, method } if !typed.dyn_classes.contains(class_name) => {
                format!("{}::{}", class_name, method)
            }
            CallKind::BuiltinMethod { method } => {
                return receiver.is_some_and(|r| hits(r) && self.is_mutating(r, method));
            }
            CallKind::Builtin(_) | CallKind::ClassFieldInit(_) | CallKind::EnumVariant { .. } => return false,
            _ => return true,
        };
        let (Some(f), Some(sig)) = (self.fns.get(&key), typed.func_sigs.get(&key)) else {
            return true;
        };
        let mut lent: Vec<(&Expr, &str)> = Vec::new();
        if let Some(r) = receiver.filter(|_| sig.has_self && sig.self_mut) {
            lent.push((r, "self"));
        }
        for ((p, mode), ai) in sig.params.iter().zip(&sig.param_modes).zip(&info.arg_map) {
            if let (ParamMode::BorrowMut, Some(ai)) = (mode, ai) {
                lent.push((&args[*ai].value, &p.name));
            }
        }
        lent.into_iter().filter(|(arg, _)| hits(arg)).any(|(arg, name)| {
            // A function that gets the whole object may change other fields only.
            !matches!(arg.kind, ExprKind::Name(_))
                || seen.insert((key.clone(), name.to_string())) && self.may_change(&f.body, name, field, seen)
        })
    }
}

impl Codegen<'_> {
    /// Can an operator, as a method of a class, change its object?
    pub fn has_changing_operators(&self) -> bool {
        let known = [
            "__init__", "__enter__", "__exit__", "__iadd__", "__isub__", "__imul__", "__itruediv__",
            "__ifloordiv__", "__imod__", "__ipow__", "__ior__", "__ixor__",
            "__iand__", "__ilshift__", "__irshift__",
        ];
        self.typed.func_sigs.iter().any(|(key, sig)| {
            let method = key.split_once("::").map_or("", |(_, m)| m);
            let is_operator = method.starts_with("__") && !method.starts_with("__rat_") && method.ends_with("__") && !known.contains(&method);
            is_operator && (sig.self_mut || sig.param_modes.contains(&ParamMode::BorrowMut))
        })
    }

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

    /// If `s` moves a value that has to be given back after an exception, gives both places.
    pub fn put_back(&self, s: &Stmt) -> Option<(Expr, Expr)> {
        self.version_moves()?.put_back.get(&s.id).cloned()
    }

    /// The parameters that `s` stores and that are read from their fields after it.
    pub fn stored(&self, s: &Stmt) -> Vec<(String, Expr)> {
        let mut found = self.giving.everywhere.stored.get(&s.id).cloned().unwrap_or_default();
        for other in self.version_moves().and_then(|m| m.stored.get(&s.id)).into_iter().flatten() {
            if !found.iter().any(|(param, _)| *param == other.0) {
                found.push(other.clone());
            }
        }
        found
    }

    /// How the version of `__init__` that is written gives its parameter back.
    /// The parameters that `s` stores, but only after another statement.
    pub fn delayed(&self, s: &Stmt) -> Vec<Delayed> {
        let mut found = self.giving.everywhere.delayed.get(&s.id).cloned().unwrap_or_default();
        for other in self.version_moves().and_then(|m| m.delayed.get(&s.id)).into_iter().flatten() {
            if !found.iter().any(|d| d.param.id == other.param.id) {
                found.push(other.clone());
            }
        }
        found
    }

    pub fn guard(&self) -> Option<Guard> {
        self.version_moves()?.guard.clone()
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
