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
use crate::check::modes::is_init;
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
    /// Statements `x.right = y` that move `y`, but give it back if there is an exception later.
    /// Holds both places.
    pub put_back: HashMap<NodeId, (Expr, Expr)>,
    /// Statements `self.next = next` after which `next` is read from `self.next`.
    pub stored: HashMap<NodeId, (String, Expr)>,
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
    /// Functions with exceptions that can be caught. Then the program goes on, and may see what
    /// was moved before the exception.
    caught: HashSet<String>,
    found: Giving,
}

/// Where an `__init__` stores a parameter.
struct Store<'a> {
    stmt: &'a Stmt,
    /// The field that has the value after `stmt`.
    field: &'a Expr,
    value: &'a Expr,
    /// The call of another `__init__` that stores it, and the version of that to lend it to.
    lent: Option<(NodeId, Version)>,
    rest: &'a [Stmt],
}

pub fn is_init_key(key: &str) -> bool {
    key.split_once("::").is_some_and(|(_, method)| is_init(method))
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
        StmtKind::With { ctx_expr, .. } => !matches!(cg.node_type(ctx_expr), Type::File | Type::Mutex(_)),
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
    let mut finder = Finder { cg, fns, caught: find_caught(cg, program), found: Giving::default() };
    let inits: Vec<String> = finder.fns.keys().filter(|k| is_init_key(k)).cloned().collect();
    for key in inits {
        finder.stored_params(&key);
    }
    finder.block(&script, None, false, false);
    for (key, f) in bodies {
        let body: Vec<&Stmt> = f.body.iter().collect();
        let caught = finder.caught.contains(&key);
        finder.block(&body, Some(&key), caught, false);
    }
    finder.found
}

impl<'a> Finder<'_, 'a> {
    /// Finds what can be moved in `stmts` of the function `key`, whichever version runs.
    /// `caught` says if the program can go on after an exception here, and then see what was
    /// moved before it.
    /// `in_try` says if that can happen in the function itself, which then also sees its variables.
    fn block(&mut self, stmts: &[&'a Stmt], key: Option<&str>, caught: bool, in_try: bool) {
        for (i, s) in stmts.iter().enumerate() {
            if let StmtKind::Assign { target, value, .. } = &s.kind {
                let is_seen = |var: &str| in_try || caught && !self.is_local(var, key);
                if self.is_replaced_next(target, value, &stmts[i + 1..], key, &is_seen) {
                    self.found.everywhere.taken.insert(value.id);
                } else if self.is_replaceable(target, key) {
                    let path = field_path(target);
                    let is_target = |p: &str| Some(p) == path.as_deref();
                    if let Some(part) = self.constructor_part(value, &is_target, caught) {
                        self.found.everywhere.taken.insert(part);
                    } else if let Some(p) = self
                        .given_param(value, &is_target)
                        .or_else(|| self.lent_to_constructor(value, &is_target))
                    {
                        self.found.everywhere.calls.insert(value.id, p);
                    }
                }
            }
            let in_try = in_try || waits(self.cg, s);
            for b in s.blocks() {
                let b: Vec<&Stmt> = b.iter().collect();
                self.block(&b, key, caught || in_try, in_try);
            }
        }
    }

    /// `rest = cur.next` where one of the next statements is `cur.next = other`.
    fn is_replaced_next(
        &self,
        target: &Expr,
        value: &Expr,
        next: &[&Stmt],
        key: Option<&str>,
        is_seen: &dyn Fn(&str) -> bool,
    ) -> bool {
        let (Some(to), Some(from)) = (field_path(target), field_path(value)) else {
            return false;
        };
        if !self.can_take(value) || root_of(&to) == root_of(&from) {
            return false;
        }
        let var = root_of(&from);
        let is_seen = is_seen(var);
        let leaves = |s: &Stmt| matches!(s.kind, StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue);
        for s in next {
            match &s.kind {
                StmtKind::Assign { target, value, .. } if field_path(target).as_ref() == Some(&from) => {
                    return self.is_replaceable(target, key)
                        && !reads(value, var)
                        && (!is_seen || self.is_safe(value));
                }
                // This has nothing to do with it.
                _ if !stmts_read(std::slice::from_ref(*s), var)
                    && !any_stmt(std::slice::from_ref(*s), &leaves)
                    && (!is_seen || matches!(&s.kind, StmtKind::Assign { target, value, .. }
                        if field_path(target).is_some() && self.is_safe(value))) => {}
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

    fn is_local(&self, var: &str, key: Option<&str>) -> bool {
        let sig = key.and_then(|k| self.cg.typed.func_sigs.get(k));
        var != "self" && sig.is_some_and(|s| !s.params.iter().any(|p| p.name == var))
    }

    /// Is it certain that working out `e` raises no exception?
    fn is_safe(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bool(_) | ExprKind::None => true,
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
                        StmtKind::Pass => true,
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    /// Do `stmts` return a value, without any chance of an exception?
    fn is_safe_tail(&self, stmts: &[Stmt]) -> bool {
        for s in stmts {
            match &s.kind {
                StmtKind::Assign { target, value, .. } if field_path(target).is_some() && self.is_safe(value) => {}
                StmtKind::Pass => {}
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
        let is_apart = args.iter().enumerate().all(|(i, a)| i == at || !touches(&a.value, &path));
        // Arguments before it are worked out before it is moved.
        let is_safe = || self.is_safe_constructor(call) && args[at..].iter().all(|a| self.is_safe(&a.value));
        (is_apart && self.can_take(part) && (!caught || is_safe())).then_some(part.id)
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
            || (self.cg.declared_type(arg) != sig.params[pi].ty && self.cg.node_type(arg) != sig.params[pi].ty)
        {
            return None;
        }
        self.has_version(&key, pi).then_some(pi)
    }

    /// The statement `self.next = next` of an `__init__` that can move its parameter `next` into
    /// the object. Later reads of `next` can read `self.next`.
    fn storing(&self, key: &str, param: &str) -> Option<Store<'a>> {
        let typed = self.cg.typed;
        let class = typed.classes.get(key.split("::").next()?)?;
        let body = &self.fns.get(key)?.body;
        if !class.type_params.is_empty() {
            return None;
        }
        let find = |s: &'a Stmt| match &s.kind {
            StmtKind::Assign { target, value, .. } => {
                let fits = matches!(&value.kind, ExprKind::Name(n) if n == param)
                    && matches!(&target.kind, ExprKind::Attr { value, .. }
                        if matches!(&value.kind, ExprKind::Name(n) if n == "self"))
                    && self.can_take(target)
                    && self.can_take(value)
                    && self.cg.declared_type(target) == self.cg.declared_type(value);
                fits.then_some((target, value, None))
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
                if !is_init(method) || args.iter().filter(|a| reads(&a.value, param)).count() != 1 {
                    return None;
                }
                let is_param = |a: &CallArg| matches!(&a.value.kind, ExprKind::Name(n) if n == param);
                let at = args.iter().position(is_param)?;
                let pi = info.arg_map.iter().position(|ai| *ai == Some(at))?;
                let sig = typed.func_sigs.get(&callee)?;
                let value = &args[at].value;
                let fits = sig.param_modes[pi] == ParamMode::Owned
                    && self.can_take(value)
                    && self.cg.declared_type(value) == sig.params[pi].ty;
                let inner = self.storing(&callee, &sig.params[pi].name).filter(|_| fits)?;
                Some((inner.field, value, Some((call.id, (callee, pi)))))
            }
            _ => None,
        };
        let (at, (target, value, lent)) = body.iter().enumerate().find_map(|(i, s)| Some((i, find(s)?)))?;
        let rest = &body[at + 1..];
        let (_, field) = access(target)?;
        // A new value for the parameter is not the one that was stored.
        let binds = |s: &Stmt| match &s.kind {
            StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => {
                let mut found = false;
                target.walk(&mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == param));
                found
            }
            StmtKind::For { target: ForTarget::Name(n, _, _), .. } => n == param,
            StmtKind::For { target: ForTarget::Tuple(items), .. } => items.iter().any(|(n, _, _)| n == param),
            StmtKind::Try { .. } | StmtKind::With { .. } | StmtKind::Match { .. } => true,
            _ => false,
        };
        let mut is_shared = false;
        walk_stmts(rest, &mut |e| {
            is_shared |= match &e.kind {
                ExprKind::Lambda { .. } => reads(e, param),
                // The call may borrow all of `self`.
                ExprKind::Call { callee, args } => {
                    reads(callee, "self") && args.iter().any(|a| reads(&a.value, param))
                }
                _ => false,
            }
        });
        let ok = !any_stmt(body, &binds)
            && !is_shared
            && !self.may_change(rest, "self", field?, &mut HashSet::new());
        ok.then_some(Store { stmt: &body[at], field: target, value, lent, rest })
    }

    /// Finds parameters of `__init__` that are stored and then read again.
    fn stored_params(&mut self, key: &str) {
        let Some(sig) = self.cg.typed.func_sigs.get(key) else {
            return;
        };
        for (p, mode) in sig.params.iter().zip(&sig.param_modes) {
            if *mode != ParamMode::Owned {
                continue;
            }
            if let Some(s) = self.storing(key, &p.name).filter(|s| stmts_read(s.rest, &p.name)) {
                self.found.everywhere.taken.insert(s.value.id);
                self.found.everywhere.stored.insert(s.stmt.id, (p.name.clone(), s.field.clone()));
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
                !touches(other, &path) && (*mode == ParamMode::Owned || !reads(other, root_of(&path)))
            }
            _ => true,
        });
        let ty = &sig.params[pi].ty;
        if !is_apart
            || sig.param_modes[pi] != ParamMode::Owned
            || !self.can_take(arg)
            || (self.cg.declared_type(arg) != *ty && self.cg.node_type(arg) != *ty)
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
        let store = self.storing(key, &self.cg.typed.func_sigs.get(key)?.params[*pi].name)?;
        let mut moves = Moves::default();
        match store.lent {
            Some((call, callee)) => {
                moves.calls.insert(call, callee.1);
                self.lend_to_init(callee)?;
            }
            None => {
                moves.taken.insert(store.value.id);
            }
        }
        if !store.rest.is_empty() {
            moves.put_back.insert(store.stmt.id, (store.field.clone(), store.value.clone()));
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
                StmtKind::For { target: ForTarget::Name(n, _, _), .. } => n == var,
                StmtKind::For { target: ForTarget::Tuple(items), .. } => items.iter().any(|(n, _, _)| n == var),
                StmtKind::Try { .. } | StmtKind::With { .. } | StmtKind::Match { .. } => true,
                _ => false,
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
            return self.has_changing_operators() && e.children().into_iter().any(hits);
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

    fn has_changing_operators(&self) -> bool {
        let known = [
            "__init__", "__enter__", "__exit__", "__iadd__", "__isub__", "__imul__", "__itruediv__",
            "__ifloordiv__", "__imod__",
        ];
        self.cg.typed.func_sigs.iter().any(|(key, sig)| {
            let method = key.split_once("::").map_or("", |(_, m)| m);
            let is_operator = method.starts_with("__") && !method.starts_with("__rat_") && method.ends_with("__") && !known.contains(&method);
            is_operator && (sig.self_mut || sig.param_modes.contains(&ParamMode::BorrowMut))
        })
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

    /// If `s` moves a value that has to be given back after an exception, gives both places.
    pub fn put_back(&self, s: &Stmt) -> Option<(Expr, Expr)> {
        self.version_moves()?.put_back.get(&s.id).cloned()
    }

    /// If `s` stores a parameter that is read from the field after it, gives both.
    pub fn stored(&self, s: &Stmt) -> Option<(String, Expr)> {
        self.giving.everywhere.stored.get(&s.id).cloned()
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
