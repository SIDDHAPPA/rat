//! Classes whose objects are shared, as in Python.
//!
//! Rat holds objects by value, so `b = a` makes a copy. That can't work for the nodes of linked
//! lists, trees and graphs, where a second name for a node is how one gets around:
//!
//! ```python
//! cur = self.head
//! while cur.next:
//!     cur = cur.next
//! cur.next = Node(v)
//! ```
//!
//! So a value of a class that can contain itself is a counted pointer to its object. Changing the
//! object through one of them changes no variable of the function, which is why `place_root` ends
//! there.
//!
//! Rust can't tell that two of these are the same object. While a function runs that was given a
//! reference into one, it could change the object through another. `Writes` says which fields a
//! function may change like that, so that it can be given a copy instead.

use super::calls::{bodies, changed_places};
use super::modes::is_init;
use super::{is_read_only_method, CallInfo, CallKind, Typed};
use crate::ast::*;
use crate::diagnostics::Diagnostic;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Fields of shared objects that some code may change: the class and the name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writes {
    pub fields: HashSet<(String, String)>,
    /// Those whose list, dict or object is changed itself, instead of only getting another one.
    in_place: HashSet<(String, String)>,
}

impl Writes {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn add(&mut self, other: &Writes) {
        self.fields.extend(other.fields.iter().cloned());
        self.in_place.extend(other.in_place.iter().cloned());
    }
}

/// What the functions of the program may change in shared objects.
#[derive(Clone, Debug, Default)]
pub struct Effects {
    functions: HashMap<String, Writes>,
    /// Any function that is used as a value, and any lambda.
    values: Writes,
    /// Any generator, which can run whenever something asks for the next item.
    generators: Writes,
    /// Everything that is changed somewhere.
    pub all: Writes,
    /// Methods that run without a call, such as `__str__`.
    implicit: Writes,
}

/// The names of all classes and enums in the type `ty`.
fn names_in(ty: &Type, out: &mut HashSet<String>) {
    match ty {
        Type::Class(c) => {
            out.insert(c.clone());
        }
        Type::GenericClass(c, args) | Type::Enum(c, args) => {
            out.insert(c.clone());
            args.iter().for_each(|t| names_in(t, out));
        }
        Type::List(t) | Type::Set(t) | Type::Items(t) | Type::Optional(t) | Type::Gen(t) | Type::Mutex(t) | Type::Task(t) => {
            names_in(t, out)
        }
        Type::Dict(k, v) => {
            names_in(k, out);
            names_in(v, out);
        }
        Type::Tuple(ts) | Type::Union(ts) => ts.iter().for_each(|t| names_in(t, out)),
        _ => {}
    }
}

/// Can parts of the program run at the same time?
fn has_tasks(typed: &Typed) -> bool {
    typed.func_sigs.values().any(|s| s.is_async)
        || typed.call_info.values().any(|c| matches!(c.kind, CallKind::Spawn(_) | CallKind::MutexNew))
}

/// Reports `isinstance(x, SomeClass)` for an `Any` in a program with threads or tasks: two of them
/// could change the object at the same time.
pub fn check_objects_in_any(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    if !typed.has_any_type || !has_tasks(typed) {
        return;
    }
    let mut check = |e: &Expr| {
        let found = typed.narrowed_class.get(&e.id);
        if found.is_some_and(|(t, c)| *t == Type::Any && typed.classes.contains_key(c)) && !diags.iter().any(|d| d.span == e.span) {
            let d = Diagnostic::new("an object in an `Any` can't be used in a program with threads or `async`", e.span);
            diags.push(d.with_help("give the variable the type of the object instead of `Any`"));
        }
    };
    for (_, f) in super::calls::bodies(program, typed) {
        walk_stmts(&f.body, &mut |e| check(e));
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut |e| check(e));
        }
    }
}

/// Finds the classes whose objects can hold others of the same class, in any way.
pub fn find_shared(program: &Program, typed: &Typed) -> HashSet<String> {
    // Counting isn't safe if several threads do it.
    if has_tasks(typed) {
        return HashSet::new();
    }
    let mut parts: HashMap<&String, HashSet<String>> = HashMap::new();
    for (name, class) in &typed.classes {
        let out = parts.entry(name).or_default();
        class.fields.iter().for_each(|f| names_in(&f.ty, out));
    }
    for (name, e) in &typed.enums {
        let out = parts.entry(name).or_default();
        e.variants.iter().flat_map(|v| &v.fields).for_each(|(_, ty, _)| names_in(ty, out));
    }
    let holds_itself = |class: &String| {
        let mut seen: HashSet<&String> = HashSet::new();
        let mut todo = vec![class];
        while let Some(name) = todo.pop() {
            for part in parts.get(name).into_iter().flatten() {
                if part == class {
                    return true;
                }
                if seen.insert(part) {
                    todo.push(part);
                }
            }
        }
        false
    };
    // Rust code of the user knows classes as plain structs.
    let mut in_rust = HashSet::new();
    for item in &program.items {
        if let TopItem::ExternFunc(f) = item {
            if let Some(sig) = typed.func_sigs.get(&f.name).filter(|_| !crate::modules::is_bundled_name(&f.name)) {
                sig.params.iter().map(|p| &p.ty).chain([&sig.ret]).for_each(|t| names_in(t, &mut in_rust));
            }
        }
    }
    let is_alone = |class: &String| {
        typed.class_bases.get(class).is_none_or(|b| b.is_none())
            && typed.class_descendants.get(class).is_none_or(|d| d.is_empty())
            && !typed.dyn_classes.contains(class)
            && !typed.protocol_impls.values().any(|v| v.contains(class))
    };
    let classes = typed.classes.iter();
    classes
        .filter(|(name, class)| {
            !class.is_frozen && !in_rust.contains(*name) && is_alone(name) && holds_itself(name)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

impl Typed {
    /// Is a value of this type, or one that isn't None, a pointer to a shared object?
    pub fn is_handle(&self, ty: &Type) -> bool {
        *ty == Type::Any || matches!(ty.not_none(), Type::Class(c) | Type::GenericClass(c, _) if self.shared.contains(c))
    }

    pub fn is_handle_expr(&self, e: &Expr) -> bool {
        self.node_types.get(&e.id).is_some_and(|t| self.is_handle(t))
    }

    /// Does `ty | None` hold its value in a box?
    pub fn is_boxed(&self, ty: &Type) -> bool {
        matches!(ty, Type::Class(c) | Type::GenericClass(c, _) if !self.shared.contains(c))
    }

    /// The shared object that `e` is a part of, its class and the field.
    pub fn shared_part<'e>(&self, e: &'e Expr) -> Option<(&'e Expr, &str, &'e str)> {
        if self.shared.is_empty() {
            return None;
        }
        match &e.kind {
            ExprKind::Attr { value, name } => match self.node_types.get(&value.id) {
                Some(Type::Class(c) | Type::GenericClass(c, _)) if self.shared.contains(c) => {
                    Some((value, c.as_str(), name.as_str()))
                }
                _ => self.shared_part(value),
            },
            ExprKind::Index { value, .. } => self.shared_part(value),
            ExprKind::Call { .. } => self.shared_part(self.returned_receiver(e)?),
            _ => None,
        }
    }
}

/// What the program may change, by function.
pub fn find_effects(program: &Program, typed: &Typed) -> Effects {
    let mut effects = Effects::default();
    if typed.shared.is_empty() {
        return effects;
    }
    let fns = bodies(program, typed);
    loop {
        let mut new = Effects::default();
        for (key, f) in &fns {
            let mut writes = Writes::default();
            for s in &f.body {
                effects.add_stmt(typed, s, true, &mut writes);
            }
            if is_init(&f.name) {
                // Nobody else has the new object yet. Other objects of its class are changed
                // through other names than `self`.
                writes = Writes::default();
                for s in &f.body {
                    effects.add_init_stmt(typed, s, &mut writes);
                }
            }
            if typed.func_sigs.get(key).is_some_and(|s| s.is_generator) {
                new.generators.add(&writes);
            }
            if is_read_only_method(&f.name) || f.name == "__hash__" {
                new.implicit.add(&writes);
            }
            if typed.fn_values.values().any(|v| v == key) {
                new.values.add(&writes);
            }
            new.all.add(&writes);
            new.functions.insert(key.clone(), writes);
        }
        let mut lambdas = Writes::default();
        let mut look = |e: &Expr| {
            if let ExprKind::Lambda { body, .. } = &e.kind {
                effects.add_expr(typed, body, &mut lambdas);
            }
        };
        fns.iter().for_each(|(_, f)| walk_stmts(&f.body, &mut look));
        for item in &program.items {
            if let TopItem::Stmt(s) = item {
                walk_stmts(std::slice::from_ref(s), &mut look);
            }
        }
        new.values.add(&lambdas);
        let is_same = new.functions == effects.functions
            && new.values == effects.values
            && new.generators == effects.generators
            && new.implicit == effects.implicit;
        effects = new;
        if is_same {
            return effects;
        }
    }
}

impl Effects {
    /// What may change while Rust holds references that were made for `e`. Built-in methods
    /// change their object at the very end.
    pub fn during(&self, typed: &Typed, e: &Expr, out: &mut Writes) {
        out.add(&self.implicit);
        e.walk(&mut |e| {
            let ExprKind::Call { callee, args } = &e.kind else { return };
            out.add(&self.called(typed, e));
            if typed.call_info.get(&e.id).is_some_and(|c| c.kind.function_key().is_some()) {
                changed_places(e, typed).into_iter().for_each(|p| self.add_place(typed, p, out));
            }
            let is_gen = |e: &Expr| matches!(typed.node_types.get(&e.id), Some(Type::Gen(_)));
            let on_gen = matches!(&callee.kind, ExprKind::Attr { value, .. } if is_gen(value));
            if on_gen || args.iter().any(|a| is_gen(&a.value)) {
                out.add(&self.generators);
            }
        });
    }

    /// What calls in `e` may change. Changes of `e` itself count too.
    pub fn add_expr(&self, typed: &Typed, e: &Expr, out: &mut Writes) {
        out.add(&self.implicit);
        e.walk(&mut |e| self.add_call(typed, e, out));
    }

    fn add_call(&self, typed: &Typed, e: &Expr, out: &mut Writes) {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        for place in changed_places(e, typed) {
            self.add_place(typed, place, out);
        }
        out.add(&self.called(typed, e));
        let is_gen = |e: &Expr| matches!(typed.node_types.get(&e.id), Some(Type::Gen(_)));
        if args.iter().any(|a| is_gen(&a.value)) || matches!(&callee.kind, ExprKind::Attr { value, .. } if is_gen(value)) {
            out.add(&self.generators);
        }
    }

    /// What the function called in `e` may change by itself, apart from its arguments.
    fn called(&self, typed: &Typed, e: &Expr) -> Writes {
        let mut out = Writes::default();
        let Some(info) = typed.call_info.get(&e.id) else { return out };
        match &info.kind {
            CallKind::CallableValue => out.add(&self.values),
            CallKind::ProtocolMethod { protocol, method } => {
                for c in typed.protocol_impls.get(protocol).into_iter().flatten() {
                    self.add_function(&format!("{}::{}", c, method), &mut out);
                }
            }
            kind => {
                let Some(key) = kind.function_key() else {
                    // `sorted(xs, key=f)`
                    let ExprKind::Call { args, .. } = &e.kind else { return out };
                    if args.iter().any(|a| matches!(typed.node_types.get(&a.value.id), Some(Type::Fn(..)))) {
                        out.add(&self.values);
                    }
                    return out;
                };
                self.add_function(&key, &mut out);
                if let CallKind::ClassMethod { class_name, method } = kind {
                    for c in typed.class_descendants.get(class_name).into_iter().flatten() {
                        self.add_function(&format!("{}::{}", c, method), &mut out);
                    }
                }
            }
        }
        out
    }

    fn add_function(&self, key: &str, out: &mut Writes) {
        if let Some(w) = self.functions.get(key) {
            out.add(w);
        }
    }

    fn add_place(&self, typed: &Typed, place: &Expr, out: &mut Writes) {
        if let Some((_, class, field)) = typed.shared_part(place) {
            out.fields.insert((class.to_string(), field.to_string()));
            out.in_place.insert((class.to_string(), field.to_string()));
        }
    }

    fn add_target(&self, typed: &Typed, target: &Expr, out: &mut Writes) {
        match &target.kind {
            ExprKind::Tuple(ts) => ts.iter().for_each(|t| self.add_target(typed, t, out)),
            _ => {
                match (&target.kind, typed.shared_part(target)) {
                    // `node.items = xs`
                    (ExprKind::Attr { value, .. }, Some((object, class, field))) if value.id == object.id => {
                        out.fields.insert((class.to_string(), field.to_string()));
                    }
                    _ => self.add_place(typed, target, out),
                }
                self.add_expr(typed, target, out);
            }
        }
    }

    /// What `s` may change, with the statements in it if `inside` is set.
    pub fn add_stmt(&self, typed: &Typed, s: &Stmt, inside: bool, out: &mut Writes) {
        match &s.kind {
            StmtKind::Assign { target, .. } => self.add_target(typed, target, out),
            StmtKind::AugAssign { target, .. } => {
                self.add_target(typed, target, out);
                self.add_place(typed, target, out);
            }
            StmtKind::Delete(targets) => targets.iter().for_each(|t| self.add_target(typed, t, out)),
            StmtKind::For { iter, .. } if matches!(typed.node_types.get(&iter.id), Some(Type::Gen(_))) => {
                out.add(&self.generators);
            }
            StmtKind::With { ctx_expr, .. } => {
                if let Some(Type::Class(c) | Type::GenericClass(c, _)) = typed.node_types.get(&ctx_expr.id) {
                    self.add_function(&format!("{}::__enter__", c), out);
                    self.add_function(&format!("{}::__exit__", c), out);
                }
            }
            _ => {}
        }
        s.own_exprs().into_iter().for_each(|e| self.add_expr(typed, e, out));
        if inside {
            for b in s.blocks() {
                b.iter().for_each(|s| self.add_stmt(typed, s, true, out));
            }
        }
    }

    /// Like `add_stmt`, for an `__init__`: `self.x = y` changes an object that is still new.
    fn add_init_stmt(&self, typed: &Typed, s: &Stmt, out: &mut Writes) {
        let is_own = |e: &Expr| {
            typed.shared_part(e).is_some_and(|(object, ..)| matches!(&object.kind, ExprKind::Name(n) if n == "self"))
        };
        match &s.kind {
            StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } if is_own(target) => {
                s.own_exprs().into_iter().for_each(|e| self.add_expr(typed, e, out));
            }
            _ => self.add_stmt(typed, s, false, out),
        }
        for b in s.blocks() {
            b.iter().for_each(|s| self.add_init_stmt(typed, s, out));
        }
    }
}

/// Finds which parameters a function reads after it may have changed parts of shared objects.
struct LateReads<'a> {
    typed: &'a Typed,
    /// By function and parameter: what may have changed before.
    found: HashMap<(String, String), Writes>,
    /// The function that is looked at, its parameters, and what it may have changed so far.
    key: String,
    params: HashSet<String>,
    written: Writes,
}

impl LateReads<'_> {
    fn read(&mut self, name: &str, before: &Writes) {
        if self.params.contains(name) {
            self.found.entry((self.key.clone(), name.to_string())).or_default().add(before);
        }
    }

    fn expr(&mut self, e: &Expr) {
        if let ExprKind::Name(n) = &e.kind {
            let written = self.written.clone();
            return self.read(n, &written);
        }
        e.children().into_iter().for_each(|c| self.expr(c));
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let Some(info) = self.typed.call_info.get(&e.id) else { return };
        // What it is given is read in there.
        for (param, value) in given_params(self.typed, info, callee, args) {
            let Some(before) = self.found.get(&param).cloned() else { continue };
            for part in alternatives(value) {
                if let ExprKind::Name(n) = &part.kind {
                    self.read(n, &before);
                }
            }
        }
        let effects = &self.typed.effects;
        let mut written = Writes::default();
        effects.add_call(self.typed, e, &mut written);
        self.written.add(&written);
    }

    fn block(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            // What is in a loop also comes before it.
            let times = if matches!(s.kind, StmtKind::While { .. } | StmtKind::For { .. }) { 2 } else { 1 };
            if let StmtKind::For { iter, .. } = &s.kind {
                self.expr(iter);
            }
            for _ in 0..times {
                if !matches!(s.kind, StmtKind::For { .. }) {
                    s.own_exprs().into_iter().for_each(|e| self.expr(e));
                }
                self.typed.effects.add_stmt(self.typed, s, false, &mut self.written);
                s.blocks().into_iter().for_each(|b| self.block(b));
            }
        }
    }
}

/// The values that `e` can be.
fn alternatives(e: &Expr) -> Vec<&Expr> {
    match &e.kind {
        ExprKind::IfElse { then, other, .. } => [alternatives(then), alternatives(other)].concat(),
        ExprKind::Binary { op: BinOp::And | BinOp::Or, left, right } => [alternatives(left), alternatives(right)].concat(),
        _ => vec![e],
    }
}

/// The parameters of the called function, with the values they get. `self` is one of them.
fn given_params<'e>(
    typed: &Typed,
    info: &CallInfo,
    callee: &'e Expr,
    args: &'e [CallArg],
) -> Vec<((String, String), &'e Expr)> {
    let Some(key) = info.kind.function_key() else { return Vec::new() };
    let Some(sig) = typed.func_sigs.get(&key) else { return Vec::new() };
    let mut out = Vec::new();
    if let (ExprKind::Attr { value, .. }, CallKind::ClassMethod { .. } | CallKind::EnumMethod { .. }) = (&callee.kind, &info.kind) {
        out.push(((key.clone(), "self".to_string()), &**value));
    }
    for (p, arg) in sig.params.iter().zip(&info.arg_map) {
        if let Some(arg) = arg.and_then(|i| args.get(i)) {
            out.push(((key.clone(), p.name.clone()), &arg.value));
        }
    }
    out
}

fn find_late_reads(program: &Program, typed: &Typed) -> HashMap<(String, String), Writes> {
    let fns = bodies(program, typed);
    let mut finder = LateReads {
        typed,
        found: HashMap::new(),
        key: String::new(),
        params: HashSet::new(),
        written: Writes::default(),
    };
    loop {
        let before = finder.found.clone();
        for (key, f) in &fns {
            finder.key.clone_from(key);
            finder.params = f.params.iter().map(|p| p.name.clone()).collect();
            finder.written = Writes::default();
            finder.block(&f.body);
        }
        if finder.found == before {
            return before;
        }
    }
}

/// Reports calls like `f(node.items)` where `f` may use or change `node.items` through another
/// name too, after it was changed.
pub fn check_given(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    if typed.shared.is_empty() {
        return;
    }
    let late = find_late_reads(program, typed);
    let mut look = |e: &Expr| {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let Some(info) = typed.call_info.get(&e.id) else { return };
        // The arguments of built-in functions and methods are worked out before.
        if matches!(info.kind, CallKind::BuiltinMethod { .. } | CallKind::Builtin(_)) {
            return;
        }
        let writes = typed.effects.called(typed, e);
        for place in changed_places(e, typed) {
            if let Some((_, class, field)) = typed.shared_part(place) {
                if writes.fields.contains(&(class.to_string(), field.to_string())) {
                    let msg = format!("this call may change `{}` through two names at once", field);
                    let help = "give the function the whole object, or put the list in a variable and store it back";
                    diags.push(Diagnostic::new(msg, e.span).with_help(help));
                    return;
                }
            }
        }
        for (param, value) in given_params(typed, info, callee, args) {
            let Some(before) = late.get(&param) else { continue };
            for part in alternatives(value) {
                let is_mutable = typed.node_types.get(&part.id).is_some_and(|t| t.is_mutable_value() && !typed.is_handle(t));
                let Some((_, class, field)) = typed.shared_part(part).filter(|_| is_mutable) else { continue };
                if before.in_place.contains(&(class.to_string(), field.to_string())) {
                    let msg = format!("this call may change `{}` while it still uses it as `{}`", field, param.1);
                    let help = "give the function the whole object, or a copy such as `xs[:]`";
                    diags.push(Diagnostic::new(msg, e.span).with_help(help));
                    return;
                }
            }
        }
    };
    bodies(program, typed).iter().for_each(|(_, f)| walk_stmts(&f.body, &mut look));
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut look);
        }
    }
}
