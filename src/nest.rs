//! Turns functions inside functions into functions of their own.
//!
//! In
//!
//! ```python
//! def outer():
//!     n = 0
//!     def add():
//!         nonlocal n
//!         n += 1
//!     add()
//! ```
//!
//! `add` becomes `__rat_inner_7_add`, and `n` is called `__rat_shared_7_n` in both. The checker
//! treats such a variable like a global one. A new one is made for each call of `outer`, which
//! passes it on to the functions that use it.

use crate::ast::*;
use crate::constants::{assigned_names, local_names};
use crate::diagnostics::{Diagnostic, Span};
use crate::modules::{rewrite_fn, rewrite_items};
use std::collections::{HashMap, HashSet};

const INNER: &str = "__rat_inner_";
pub const SHARED: &str = "__rat_shared_";

/// Is this a variable that a function shares with those inside it?
pub fn is_shared(name: &str) -> bool {
    name.starts_with(SHARED)
}

pub fn is_inner(function: &str) -> bool {
    function.contains(INNER)
}

/// Turns the names made here back into what the user wrote.
pub fn original_names(text: &str) -> String {
    let mut out = text.to_string();
    for prefix in [INNER, SHARED, crate::decorators::PLAIN] {
        while let Some(i) = out.find(prefix) {
            let rest = out[i + prefix.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
            out = format!("{}{}", &out[..i], rest.strip_prefix('_').unwrap_or(rest));
        }
    }
    out
}

/// Functions that were found in the code of others. Each has a `pass` where it was.
pub type Inner = Vec<(NodeId, FnDef)>;

/// Moves the functions inside `f` out of it, and returns them.
pub fn flatten(f: &mut FnDef, inner: &mut Inner, class_type_params: &[TypeParam]) -> Result<Vec<FnDef>, Diagnostic> {
    let mut nest = Nest { inner, done: Vec::new() };
    nest.function(f, &HashMap::new(), &HashMap::new(), class_type_params)?;
    let mut done = nest.done;
    find_needs(&mut done);
    Ok(done)
}

/// A class or enum in a function or in a block outside of functions.
pub struct InnerClass {
    /// Of the `pass` where it was.
    pub id: NodeId,
    pub item: TopItem,
    pub name_span: Span,
    /// Has it got the name that it keeps?
    pub is_named: bool,
}

impl InnerClass {
    fn name(&mut self) -> Option<&mut String> {
        match &mut self.item {
            TopItem::Class(c) => Some(&mut c.name),
            TopItem::Enum(e) => Some(&mut e.name),
            _ => None,
        }
    }

    fn methods(&self) -> &[FnDef] {
        match &self.item {
            TopItem::Class(c) => &c.methods,
            TopItem::Enum(e) => &e.methods,
            _ => &[],
        }
    }
}

/// What the parser found in the body of a function.
pub struct Inside<'a> {
    pub functions: &'a mut [(NodeId, FnDef)],
    /// Functions from inside the methods of `classes`.
    pub moved_out: &'a mut [FnDef],
    pub classes: &'a mut [InnerClass],
}

/// Gives the classes right inside `f` names of their own: `A` becomes `__rat_inner_7_A`. That lets
/// them stand outside of `f`, like any other class.
pub fn name_classes(f: &mut FnDef, inside: Inside) -> Result<(), Diagnostic> {
    let Inside { functions, moved_out, classes } = inside;
    let mut ids = HashSet::new();
    pass_ids(&f.body, &mut ids);
    let mut others = local_names(f);
    others.extend(functions.iter().filter(|(id, _)| ids.contains(id)).map(|(_, g)| g.name.clone()));
    let mut names = HashMap::new();
    for c in classes.iter_mut().filter(|c| !c.is_named) {
        c.is_named = true;
        let span = c.name_span;
        let Some(name) = c.name() else { continue };
        if others.contains(name) || names.contains_key(name) {
            let msg = format!("`{}` is already the name of something else in `{}`", name, f.name);
            return Err(Diagnostic::new(msg, span).with_help("pick another name"));
        }
        let new = format!("{}{}_{}", INNER, f.id.0, name);
        names.insert(std::mem::replace(name, new.clone()), new);
    }

    // A method can run after `f` is done, so it can't use the variables of `f`.
    let methods = classes.iter().flat_map(|c| c.methods()).chain(moved_out.iter());
    let defaults = classes.iter().flat_map(|c| match &c.item {
        TopItem::Class(c) => c.fields.iter().filter_map(|f| f.default.as_ref()).collect(),
        _ => Vec::new(),
    });
    let mut parts: Vec<(HashSet<String>, Vec<&Expr>)> = Vec::new();
    for m in methods {
        let mut used = HashSet::new();
        used_names(&m.body, &mut used);
        let mut own = local_names(m);
        own.extend(global_names(&m.body).into_iter().map(|(n, _)| n));
        used.retain(|n| !own.contains(n));
        let mut exprs = Vec::new();
        all_exprs(&m.body, &mut exprs);
        parts.push((used, exprs));
        parts.extend(m.params.iter().filter_map(|p| p.default.as_ref()).map(used_by));
    }
    parts.extend(defaults.map(used_by));
    for (used, exprs) in parts {
        let mut found: Vec<&String> = used.iter().filter(|n| others.contains(*n)).collect();
        found.sort();
        let Some(n) = found.first() else { continue };
        let mut span = f.name_span;
        for e in exprs.iter().rev() {
            e.walk(&mut |e| {
                if matches!(&e.kind, ExprKind::Name(m) if m == *n) {
                    span = e.span;
                }
            });
        }
        return Err(Diagnostic::new(format!("a class inside a function can't use `{}` of that function", n), span)
            .with_help("pass it to `__init__` and store it in a field"));
    }

    // The parameters of `f` are outside of its body, so they can't mean a class in there.
    let head = (f.type_params.clone(), f.params.clone(), f.ret_ann.clone());
    let none = HashMap::new();
    let outer = HashSet::new();
    let inner = functions.iter_mut().map(|(_, g)| g);
    for g in inner.chain(moved_out).chain([&mut *f]) {
        rewrite_fn(g, &outer, &names, &none, &none);
    }
    (f.type_params, f.params, f.ret_ann) = head;
    for c in classes {
        rewrite_items(std::slice::from_mut(&mut c.item), &names, &none, &none);
    }
    Ok(())
}

fn used_by(e: &Expr) -> (HashSet<String>, Vec<&Expr>) {
    let mut used = HashSet::new();
    used_in_expr(e, &mut Vec::new(), &mut used);
    (used, vec![e])
}

fn all_exprs<'a>(stmts: &'a [Stmt], out: &mut Vec<&'a Expr>) {
    for s in stmts {
        out.extend(s.own_exprs());
        s.blocks().into_iter().for_each(|b| all_exprs(b, out));
    }
}

struct Nest<'a> {
    inner: &'a mut Inner,
    done: Vec<FnDef>,
}

impl Nest<'_> {
    /// `variables` and `functions` are the new names of those that `f` can use from outside.
    fn function(
        &mut self,
        f: &mut FnDef,
        variables: &HashMap<String, String>,
        functions: &HashMap<String, String>,
        type_params: &[TypeParam],
    ) -> Result<(), Diagnostic> {
        let nonlocal = nonlocal_names(&f.body);
        for (n, span) in &nonlocal {
            if f.params.iter().any(|p| p.name == *n) {
                return Err(Diagnostic::new(format!("`{}` is a parameter, so it can't be `nonlocal` too", n), *span));
            }
            if !variables.contains_key(n) {
                return Err(Diagnostic::new(format!("no function around this one has a variable `{}`", n), *span)
                    .with_help("use `global` for a variable outside of functions"));
            }
        }
        let mut inside = Vec::new();
        take_inner(&f.body, self.inner, &mut inside);
        let mut local = local_names(f);
        for (n, _) in &nonlocal {
            local.remove(n);
        }
        for (i, g) in inside.iter().enumerate() {
            let is_taken = local.contains(&g.name) || inside[..i].iter().any(|other| other.name == g.name);
            if is_taken {
                let msg = format!("`{}` is already the name of something else in `{}`", g.name, f.name);
                return Err(Diagnostic::new(msg, g.name_span).with_help("pick another name"));
            }
        }
        // Names that `f` has for itself hide those from outside.
        let globals = global_names(&f.body);
        let hides = |n: &String| {
            local.contains(n) || globals.iter().any(|(g, _)| g == n) || inside.iter().any(|g| g.name == *n)
        };
        let visible = |names: &HashMap<String, String>| -> HashMap<String, String> {
            names.iter().filter(|(n, _)| !hides(n)).map(|(a, b)| (a.clone(), b.clone())).collect()
        };
        let mut variables = visible(variables);
        let mut functions = visible(functions);
        if !inside.is_empty() {
            let mut used = HashSet::new();
            inside.iter().for_each(|g| self.used_from_outside(g, &mut used));
            for d in inside.iter().flat_map(|g| &g.params).filter_map(|p| p.default.as_ref()) {
                let mut used = HashSet::new();
                used_in_expr(d, &mut Vec::new(), &mut used);
                if let Some(n) = used.iter().find(|n| local.contains(*n) || variables.contains_key(*n)) {
                    let msg = format!("a default value can only use global constants, and `{}` isn't one", n);
                    return Err(Diagnostic::new(msg, d.span)
                        .with_help(format!("use `{}` in the function, without a parameter for it", n)));
                }
            }
            let mut shared: Vec<&String> = used.iter().filter(|n| local.contains(*n)).collect();
            shared.sort();
            for n in shared {
                let name = format!("{}{}_{}", SHARED, f.id.0, n);
                let param = f.params.iter().any(|p| p.name == *n).then(|| n.clone());
                f.shares.push(Shared { name: name.clone(), param });
                variables.insert(n.clone(), name);
            }
            for g in &inside {
                functions.insert(g.name.clone(), format!("{}{}_{}", INNER, f.id.0, g.name));
            }
        }
        let mut names = variables.clone();
        names.extend(functions.clone());
        if !names.is_empty() {
            rename_vars(&mut f.body, &names);
        }
        let mut type_params = type_params.to_vec();
        type_params.extend(f.type_params.iter().cloned());
        for mut g in inside {
            let mut used = HashSet::new();
            used_names(&g.body, &mut used);
            if used.contains("super") {
                let msg = "`super()` can't be used in a function inside a method";
                return Err(Diagnostic::new(msg, g.name_span).with_help("add a method that calls it"));
            }
            self.function(&mut g, &variables, &functions, &type_params)?;
            g.name = functions[&g.name].clone();
            g.outer_type_params = type_params.clone();
            self.done.push(g);
        }
        Ok(())
    }

    /// The names that `g` and the functions in it use, without their own.
    fn used_from_outside(&self, g: &FnDef, out: &mut HashSet<String>) {
        let mut used = HashSet::new();
        used_names(&g.body, &mut used);
        let mut ids = HashSet::new();
        pass_ids(&g.body, &mut ids);
        let mut local = local_names(g);
        for (id, h) in self.inner.iter() {
            if ids.contains(id) {
                self.used_from_outside(h, &mut used);
                local.insert(h.name.clone());
            }
        }
        for (n, _) in nonlocal_names(&g.body) {
            local.remove(&n);
            used.insert(n);
        }
        local.extend(global_names(&g.body).into_iter().map(|(n, _)| n));
        out.extend(used.into_iter().filter(|n| !local.contains(n)));
    }
}

/// Finds the shared variables that each function needs from the one that calls it.
fn find_needs(done: &mut [FnDef]) {
    let mut needs: HashMap<String, HashSet<String>> = HashMap::new();
    let used: Vec<HashSet<String>> = done
        .iter()
        .map(|f| {
            let mut used = HashSet::new();
            used_names(&f.body, &mut used);
            used
        })
        .collect();
    loop {
        let mut changed = false;
        for (f, used) in done.iter().zip(&used) {
            let mut now: HashSet<String> = used.iter().filter(|n| is_shared(n)).cloned().collect();
            for g in used.iter().filter_map(|n| needs.get(n)) {
                now.extend(g.iter().cloned());
            }
            now.retain(|n| f.shares.iter().all(|s| s.name != *n));
            changed |= needs.get(&f.name) != Some(&now);
            needs.insert(f.name.clone(), now);
        }
        if !changed {
            break;
        }
    }
    for f in done {
        f.needs = needs.remove(&f.name).unwrap_or_default().into_iter().collect();
        f.needs.sort();
    }
}

/// Copies the functions that were inside `f`, a copy of a method for a subclass, so that it has
/// its own. `all` has the functions of the program by name.
pub fn copy_inner(
    f: &mut FnDef,
    all: &HashMap<String, FnDef>,
    copy: &mut dyn FnMut(&FnDef) -> FnDef,
) -> Vec<FnDef> {
    let mut found: Vec<&FnDef> = Vec::new();
    let mut todo = HashSet::new();
    used_names(&f.body, &mut todo);
    while let Some(name) = todo.iter().next().cloned() {
        todo.remove(&name);
        let Some(g) = all.get(&name).filter(|g| is_inner(&g.name)) else { continue };
        if found.iter().all(|other| other.name != g.name) {
            found.push(g);
            used_names(&g.body, &mut todo);
        }
    }
    if found.is_empty() {
        return Vec::new();
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out: Vec<FnDef> = found.into_iter().map(&mut *copy).collect();
    // `__rat_inner_7_add` becomes `__rat_inner_52_7_add`.
    let id = f.id.0;
    let mut names = HashMap::new();
    let numbered = |n: &str, prefix: &str| {
        let i = n.find(prefix).unwrap_or_default() + prefix.len();
        format!("{}{}0{}", &n[..i], id, &n[i..])
    };
    for g in out.iter() {
        names.insert(g.name.clone(), numbered(&g.name, INNER));
    }
    for s in out.iter().chain([&*f]).flat_map(|g| &g.shares) {
        names.insert(s.name.clone(), numbered(&s.name, SHARED));
    }
    for g in out.iter_mut().chain([f]) {
        rename_vars(&mut g.body, &names);
        g.shares.iter_mut().for_each(|s| s.name = names[&s.name].clone());
        g.needs.iter_mut().for_each(|n| *n = names[n].clone());
        if let Some(new) = names.get(&g.name) {
            g.name = new.clone();
        }
    }
    out
}

fn nonlocal_names(stmts: &[Stmt]) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    for s in stmts {
        if let StmtKind::Nonlocal(names) = &s.kind {
            out.extend(names.iter().cloned());
        }
        s.blocks().into_iter().for_each(|b| out.extend(nonlocal_names(b)));
    }
    out
}

fn pass_ids(stmts: &[Stmt], out: &mut HashSet<NodeId>) {
    for s in stmts {
        if matches!(s.kind, StmtKind::Pass) {
            out.insert(s.id);
        }
        s.blocks().into_iter().for_each(|b| pass_ids(b, out));
    }
}

fn take_inner(body: &[Stmt], inner: &mut Inner, out: &mut Vec<FnDef>) {
    let mut ids = HashSet::new();
    pass_ids(body, &mut ids);
    let (mine, others) = std::mem::take(inner).into_iter().partition(|(id, _)| ids.contains(id));
    *inner = others;
    let mine: Inner = mine;
    out.extend(mine.into_iter().map(|(_, f)| f));
}

/// Every name that is read or set, without the variables of lambdas and comprehensions.
fn used_names(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        assigned_names(s, &mut |n| {
            out.insert(n.to_string());
        });
        s.own_exprs().into_iter().for_each(|e| used_in_expr(e, &mut Vec::new(), out));
        s.blocks().into_iter().for_each(|b| used_names(b, out));
    }
}

fn used_in_expr(e: &Expr, hidden: &mut Vec<String>, out: &mut HashSet<String>) {
    let before = hidden.len();
    match &e.kind {
        ExprKind::Name(n) => {
            if !hidden.contains(n) {
                out.insert(n.clone());
            }
        }
        ExprKind::Lambda { params, body } => {
            hidden.extend(params.iter().map(|p| p.name.clone()));
            used_in_expr(body, hidden, out);
        }
        ExprKind::ListComp { elt, target, iter, cond }
        | ExprKind::SetComp { elt, target, iter, cond }
        | ExprKind::DictComp { elt, target, iter, cond }
        | ExprKind::Generator { elt, target, iter, cond } => {
            used_in_expr(iter, hidden, out);
            match target {
                ForTarget::Name(n, _, _) => hidden.push(n.clone()),
                ForTarget::Tuple(items) => hidden.extend(items.iter().map(|(n, _, _)| n.clone())),
            }
            cond.iter().for_each(|c| used_in_expr(c, hidden, out));
            used_in_expr(elt, hidden, out);
        }
        _ => e.children().into_iter().for_each(|c| used_in_expr(c, hidden, out)),
    }
    hidden.truncate(before);
}
