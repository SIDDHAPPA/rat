//! Finds out which functions a `Callable` can be.
//!
//! In `for row in rows: f(row)`, whether the item changes depends on the function in `f`. This
//! follows every function used as a value through variables, fields, arguments and results until
//! nothing new turns up. A list, dict or tuple counts as one place for all its items.
//!
//! What a function does with its own `Callable` parameter is kept apart for each call, so
//! `apply(row, show)` is fine although there is an `apply(other, grow)` as well.

use crate::ast::*;
use crate::check::calls::bodies;
use crate::check::{CallInfo, CallKind, ParamMode, Typed};
use crate::constants::assigned_names;
use crate::parser::YIELD;
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Keys of functions, and the names that `lambda_key` gives.
type Targets = HashSet<String>;

/// The functions used as values, and the ones that change an argument.
#[derive(Clone, Debug, Default)]
pub struct Callables {
    /// What can be in an expression that is called or given to a function.
    targets: HashMap<NodeId, Targets>,
    /// What each parameter can be, over all calls.
    params: HashMap<(String, usize), Targets>,
    /// Expressions that are just a parameter of the function around them, and its number.
    own_params: HashMap<NodeId, usize>,
    /// The functions that change the argument with this number.
    changing: HashSet<(String, usize)>,
    /// For each function: this parameter (or `self`) changes if the function in the parameter
    /// with the first number changes its argument with the second one.
    conditional: HashMap<String, HashSet<(String, usize, usize)>>,
}

/// Does a call change an argument?
#[derive(Clone, Copy, PartialEq)]
pub enum Change {
    No,
    Yes,
    /// Only if the function in this parameter of the function around the call changes the
    /// argument with the second number.
    If(usize, usize),
}

impl Callables {
    /// Does calling the `Callable` in `callee` change its argument number `i`?
    pub fn change(&self, callee: &Expr, i: usize) -> Change {
        match self.own_params.get(&callee.id) {
            Some(param) => Change::If(*param, i),
            None if self.may_change(callee, i) => Change::Yes,
            None => Change::No,
        }
    }

    /// Like `change`, taking all calls of the function around it together.
    pub fn may_change(&self, callee: &Expr, i: usize) -> bool {
        self.targets.get(&callee.id).is_some_and(|t| self.any_changes(t, i))
    }

    fn any_changes(&self, targets: &Targets, i: usize) -> bool {
        targets.iter().any(|t| self.changing.contains(&(t.clone(), i)))
    }

    /// The arguments and receiver that a call of the function `key` changes by calling the
    /// functions it is given, with the expression each of those comes from.
    pub fn changed_by_given<'e>(
        &self,
        typed: &'e Typed,
        key: &str,
        info: &CallInfo,
        callee: &'e Expr,
        args: &'e [CallArg],
    ) -> Vec<(&'e Expr, &'e Expr, usize)> {
        let (Some(found), Some(sig)) = (self.conditional.get(key), typed.func_sigs.get(key)) else {
            return Vec::new();
        };
        let arg = |i: usize| info.arg_map.get(i).copied().flatten().map(|a| &args[a].value);
        let changed = found.iter().filter_map(|(name, param, i)| {
            let place = match &callee.kind {
                ExprKind::Attr { value, .. } if name == "self" => &**value,
                _ => arg(sig.params.iter().position(|p| p.name == *name)?)?,
            };
            let given = arg(*param).or(sig.params[*param].default.as_ref())?;
            Some((place, given, *i))
        });
        changed.collect()
    }

    /// Notes that `key` changes `root` if the function in its parameter `param` changes its
    /// argument `i`. A `root` that isn't a parameter has no callers to tell apart. Returns whether
    /// it counts as changed because of that, and whether something new was noted.
    pub fn add_conditional(&mut self, typed: &Typed, key: &str, root: &str, param: usize, i: usize) -> (bool, bool) {
        let is_param = root == "self" || typed.func_sigs[key].params.iter().any(|p| p.name == root);
        if is_param {
            let all = self.conditional.entry(key.to_string()).or_default();
            return (false, all.insert((root.to_string(), param, i)));
        }
        let given = self.params.get(&(key.to_string(), param));
        (given.is_some_and(|t| self.any_changes(t, i)), false)
    }

    /// Notes that `key` changes its argument `i`. Returns whether that is new.
    pub fn add_changing(&mut self, key: String, i: usize) -> bool {
        self.changing.insert((key, i))
    }

    /// Adds the functions whose modes or given functions say that they change an argument.
    pub fn add_from_modes(&mut self, typed: &Typed) -> bool {
        let mut found = Vec::new();
        for (key, sig) in &typed.func_sigs {
            let modes = sig.param_modes.iter().enumerate();
            found.extend(modes.filter(|(_, m)| **m == ParamMode::BorrowMut).map(|(i, _)| (key.clone(), i)));
            for (name, param, i) in self.conditional.get(key).into_iter().flatten() {
                let given = self.params.get(&(key.clone(), *param));
                if let Some(n) = sig.params.iter().position(|p| p.name == *name) {
                    if given.is_some_and(|t| self.any_changes(t, *i)) {
                        found.push((key.clone(), n));
                    }
                }
            }
        }
        found.into_iter().fold(false, |new, (key, i)| self.add_changing(key, i) | new)
    }
}

pub fn lambda_key(id: NodeId) -> String {
    format!("<lambda {}>", id.0)
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Place {
    /// A variable of the function with this key. Shared variables and those of top-level code
    /// have an empty key.
    Var(String, String),
    /// A field of a class, given by the class it comes from.
    Field(String, String),
    Param(String, usize),
    Result(String),
    /// Everything that isn't told apart.
    Other,
}

struct Tracer<'a> {
    typed: &'a Typed,
    places: HashMap<Place, Targets>,
    out: Callables,
    is_new: bool,
    /// The function that is being read.
    key: String,
    in_lambda: bool,
    /// The parameters of `key` that always are what the caller gave.
    plain_params: HashMap<String, usize>,
}

/// Follows all functions that are used as values.
pub fn trace(program: &Program, typed: &Typed) -> Callables {
    let is_call = |c: &CallInfo| matches!(c.kind, CallKind::CallableValue);
    let mut t = Tracer {
        typed,
        places: HashMap::new(),
        out: Callables::default(),
        is_new: typed.call_info.values().any(is_call),
        key: String::new(),
        in_lambda: false,
        plain_params: HashMap::new(),
    };
    let fns = bodies(program, typed);
    while std::mem::take(&mut t.is_new) {
        for item in &program.items {
            match item {
                TopItem::Stmt(s) => t.stmt(s),
                TopItem::Class(c) => {
                    for f in &c.fields {
                        let set = f.default.as_ref().map(|d| t.expr(d)).unwrap_or_default();
                        t.add(Place::Field(t.first_class(&c.name), f.name.clone()), &set);
                    }
                }
                _ => {}
            }
        }
        for (key, f) in &fns {
            t.function(key, f);
        }
    }
    for (place, targets) in t.places {
        if let Place::Param(key, i) = place {
            t.out.params.insert((key, i), targets);
        }
    }
    t.out
}

impl Tracer<'_> {
    fn add(&mut self, place: Place, targets: &Targets) {
        if targets.is_empty() {
            return;
        }
        let known = self.places.entry(place).or_default();
        for t in targets {
            self.is_new |= known.insert(t.clone());
        }
    }

    fn get(&self, place: &Place) -> Targets {
        self.places.get(place).cloned().unwrap_or_default()
    }

    /// Both places hold the same value, or changes to one reach the other.
    fn join(&mut self, a: Place, b: Place) {
        let (in_a, in_b) = (self.get(&a), self.get(&b));
        self.add(a, &in_b);
        self.add(b, &in_a);
    }

    fn var(&self, name: &str) -> Place {
        let key = if is_global(name) { String::new() } else { self.key.clone() };
        Place::Var(key, name.to_string())
    }

    /// The class at the start of the line that `class` inherits from.
    fn first_class(&self, class: &str) -> String {
        let mut class = class;
        while let Some(base) = self.typed.classes.get(class).and_then(|c| c.base.as_deref()) {
            class = base;
        }
        class.to_string()
    }

    /// Can more than one method run when `class::method` is called?
    fn has_overrides(&self, class: &str) -> bool {
        self.typed.classes.get(class).is_some_and(|c| c.base.is_some())
            || self.typed.class_descendants.get(class).is_some_and(|d| !d.is_empty())
            || self.typed.protocol_impls.values().flatten().any(|c| c == class)
    }

    fn function(&mut self, key: &str, f: &FnDef) {
        let typed = self.typed;
        let Some(sig) = typed.func_sigs.get(key) else {
            return;
        };
        for (i, p) in sig.params.iter().enumerate() {
            // Default values belong to the code around the function.
            self.key.clear();
            let default = p.default.as_ref().map(|d| self.expr(d)).unwrap_or_default();
            self.key = key.to_string();
            self.add(Place::Param(key.to_string(), i), &default);
            self.join(Place::Param(key.to_string(), i), self.var(&p.name));
        }
        self.key = key.to_string();
        for s in &f.shares {
            if let Some(param) = &s.param {
                self.join(self.var(param), self.var(&s.name));
            }
        }
        let mut assigned = HashSet::new();
        for s in &f.body {
            assigned_names(s, &mut |n| {
                assigned.insert(n.to_string());
            });
        }
        let params = sig.params.iter().enumerate().filter(|(_, p)| !assigned.contains(&p.name));
        self.plain_params = params.map(|(i, p)| (p.name.clone(), i)).collect();
        if key.split_once("::").is_some_and(|(class, _)| self.has_overrides(class)) {
            self.plain_params.clear();
        }
        self.block(&f.body);
        self.plain_params.clear();
        self.key.clear();
    }

    fn block(&mut self, stmts: &[Stmt]) {
        stmts.iter().for_each(|s| self.stmt(s));
    }

    fn assign(&mut self, target: &Expr, targets: &Targets) {
        match &target.kind {
            ExprKind::Name(n) => self.add(self.var(n), targets),
            ExprKind::Attr { value, name } => match self.class_of(value) {
                Some(class) => self.add(Place::Field(class, name.clone()), targets),
                None => {
                    self.add(Place::Other, targets);
                    self.assign(value, targets);
                }
            },
            ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => self.assign(value, targets),
            ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().for_each(|t| self.assign(t, targets)),
            // `d.setdefault(k, []).append(f)`
            ExprKind::Call { callee, .. } => {
                if let ExprKind::Attr { value, .. } = &callee.kind {
                    self.assign(value, targets);
                }
            }
            _ => {}
        }
    }

    /// The class whose field `value.name` is, if that is certain.
    fn class_of(&self, value: &Expr) -> Option<String> {
        let ty = self.typed.node_types.get(&value.id)?;
        match ty.not_none() {
            Type::Class(c) | Type::GenericClass(c, _) => Some(self.first_class(c)),
            _ => None,
        }
    }

    fn loop_target(&mut self, target: &ForTarget, targets: &Targets) {
        match target {
            ForTarget::Name(n, _, _) => self.add(self.var(n), targets),
            ForTarget::Tuple(items) => items.iter().for_each(|(n, _, _)| self.add(self.var(n), targets)),
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Assign { target, value, .. } => match (&target.kind, &value.kind) {
                (ExprKind::Tuple(to), ExprKind::Tuple(from)) if to.len() == from.len() => {
                    let sets: Vec<Targets> = from.iter().map(|e| self.expr(e)).collect();
                    to.iter().zip(&sets).for_each(|(t, set)| self.assign(t, set));
                }
                _ => {
                    let set = self.expr(value);
                    self.expr(target);
                    self.assign(target, &set);
                }
            },
            StmtKind::AugAssign { target, value, .. } => {
                let set = self.expr(value);
                self.expr(target);
                self.assign(target, &set);
            }
            StmtKind::Return(Some(e)) => {
                let set = self.expr(e);
                self.add(Place::Result(self.key.clone()), &set);
            }
            StmtKind::For { target, iter, .. } => {
                let set = self.expr(iter);
                self.loop_target(target, &set);
            }
            StmtKind::With { ctx_expr, var, .. } => {
                let mut set = self.expr(ctx_expr);
                if let Some(class) = self.typed.node_types.get(&ctx_expr.id).and_then(class_name) {
                    set.extend(self.get(&Place::Result(format!("{}::__enter__", class))));
                }
                if let Some((n, _, _)) = var {
                    // Changes to what is in a `Mutex` stay there.
                    set.extend(self.get(&self.var(n)));
                    self.add(self.var(n), &set);
                    self.assign(ctx_expr, &set);
                }
            }
            StmtKind::Match { subject, arms } => {
                // The names in a pattern can be any part of the value.
                let mut set = self.expr(subject);
                set.extend(self.get(&Place::Other));
                for (place, targets) in &self.places {
                    if matches!(place, Place::Field(_, _)) {
                        set.extend(targets.iter().cloned());
                    }
                }
                for arm in arms {
                    let mut names = HashSet::new();
                    super::modes::collect_pat_rebound(&arm.pattern, &mut names);
                    names.iter().for_each(|n| self.add(self.var(n), &set));
                    arm.guard.iter().for_each(|g| {
                        self.expr(g);
                    });
                }
            }
            _ => s.own_exprs().into_iter().for_each(|e| {
                self.expr(e);
            }),
        }
        s.blocks().into_iter().for_each(|b| self.block(b));
    }

    fn all(&mut self, exprs: Vec<&Expr>) -> Targets {
        exprs.into_iter().flat_map(|e| self.expr(e)).collect()
    }

    /// The functions that can be in the value of `e`.
    fn expr(&mut self, e: &Expr) -> Targets {
        if let Some(f) = self.typed.fn_values.get(&e.id) {
            let targets = Targets::from([f.clone()]);
            self.out.targets.insert(e.id, targets.clone());
            return targets;
        }
        let targets = match &e.kind {
            ExprKind::Name(n) => {
                if let Some(i) = self.plain_params.get(n).filter(|_| !self.in_lambda) {
                    self.out.own_params.insert(e.id, *i);
                }
                self.get(&self.var(n))
            }
            ExprKind::Lambda { params, body } => {
                let key = lambda_key(e.id);
                for (i, p) in params.iter().enumerate() {
                    self.join(Place::Param(key.clone(), i), self.var(&p.name));
                }
                let outside = std::mem::replace(&mut self.in_lambda, true);
                let result = self.expr(body);
                self.in_lambda = outside;
                self.add(Place::Result(key.clone()), &result);
                Targets::from([key])
            }
            ExprKind::Attr { value, name } => {
                let inside = self.expr(value);
                match self.class_of(value) {
                    Some(class) => self.get(&Place::Field(class, name.clone())),
                    None => &inside | &self.get(&Place::Other),
                }
            }
            ExprKind::ListComp { elt, target, iter, cond }
            | ExprKind::SetComp { elt, target, iter, cond }
            | ExprKind::DictComp { elt, target, iter, cond }
            | ExprKind::Generator { elt, target, iter, cond } => {
                let set = self.expr(iter);
                self.loop_target(target, &set);
                cond.iter().for_each(|c| {
                    self.expr(c);
                });
                self.expr(elt)
            }
            ExprKind::Call { callee, args } => self.call(e, callee, args),
            _ => self.all(e.children()),
        };
        if !targets.is_empty() {
            self.out.targets.insert(e.id, targets.clone());
        }
        targets
    }

    /// The methods that can run for `class::method`.
    fn methods(&self, class: &str, method: &str) -> Vec<String> {
        let below = self.typed.class_descendants.get(class).into_iter().flatten();
        let mut keys: Vec<String> =
            std::iter::once(class).chain(below.map(|c| c.as_str())).map(|c| format!("{}::{}", c, method)).collect();
        keys.retain(|k| self.typed.func_sigs.contains_key(k));
        if keys.is_empty() {
            return self.any_method(method);
        }
        keys
    }

    fn any_method(&self, method: &str) -> Vec<String> {
        let is_it = |k: &&String| k.split_once("::").is_some_and(|(_, m)| m == method);
        self.typed.func_sigs.keys().filter(is_it).cloned().collect()
    }

    fn call(&mut self, e: &Expr, callee: &Expr, args: &[CallArg]) -> Targets {
        let typed = self.typed;
        let sets: Vec<Targets> = args.iter().map(|a| self.expr(&a.value)).collect();
        let receiver = match &callee.kind {
            ExprKind::Attr { value, .. } => Some(&**value),
            _ => None,
        };
        let Some(info) = typed.call_info.get(&e.id) else {
            return self.all(vec![callee]).into_iter().chain(sets.into_iter().flatten()).collect();
        };
        let of_receiver = receiver.map(|r| self.expr(r)).unwrap_or_default();
        let keys = match &info.kind {
            CallKind::UserFn(f) | CallKind::Spawn(f) => vec![f.clone()],
            CallKind::ClassInit(c) => vec![format!("{}::__init__", c)],
            CallKind::ClassMethod { class_name, method } => self.methods(class_name, method),
            CallKind::EnumMethod { enum_name, method } => vec![format!("{}::{}", enum_name, method)],
            CallKind::ProtocolMethod { method, .. } => self.any_method(method),
            CallKind::CallableValue => self.expr(callee).into_iter().collect(),
            CallKind::ClassFieldInit(c) => {
                let fields = typed.classes.get(c).map(|c| c.fields.as_slice()).unwrap_or_default();
                for (i, arg) in info.arg_map.iter().enumerate() {
                    if let (Some(field), Some(arg)) = (fields.get(i), arg) {
                        self.add(Place::Field(self.first_class(c), field.name.clone()), &sets[*arg]);
                    }
                }
                return Targets::new();
            }
            CallKind::Builtin(f) if f == YIELD => {
                let set = sets.into_iter().flatten().collect();
                self.add(Place::Result(self.key.clone()), &set);
                return Targets::new();
            }
            _ => {
                // Built-in code can store what it gets in the object, give it back, and call it
                // with any of the rest.
                let given: Targets = sets.into_iter().flatten().collect();
                if let Some(r) = receiver {
                    self.assign(r, &given);
                }
                if matches!(info.kind, CallKind::EnumVariant { .. }) {
                    self.add(Place::Other, &given);
                }
                let mut all = &given | &of_receiver;
                for f in &given {
                    for i in 0..2 {
                        self.add(Place::Param(f.clone(), i), &all);
                    }
                }
                for f in &given {
                    all.extend(self.get(&Place::Result(f.clone())));
                }
                return all;
            }
        };
        let is_direct = matches!(info.kind, CallKind::CallableValue);
        let arg_map: Vec<Option<usize>> =
            if is_direct { (0..args.len()).map(Some).collect() } else { info.arg_map.clone() };
        let mut result = Targets::new();
        for key in keys {
            for (i, arg) in arg_map.iter().enumerate() {
                let Some(arg) = arg.filter(|a| *a < args.len()) else {
                    continue;
                };
                let param = Place::Param(key.clone(), i);
                self.add(param.clone(), &sets[arg]);
                // The function may have put something into a list that it got.
                let set = self.get(&param);
                if !matches!(typed.node_types.get(&args[arg].value.id), Some(Type::Fn(_, _))) {
                    self.assign(&args[arg].value, &set);
                }
            }
            result.extend(self.get(&Place::Result(key)));
        }
        result
    }
}

fn class_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Class(c) | Type::GenericClass(c, _) => Some(c),
        _ => None,
    }
}
