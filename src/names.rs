//! Tells a function from a variable that has the same name.
//!
//! In Python, `def foo` and `foo = 5` set the same name, so what `foo` means depends on what
//! ran last. This follows the top-level code in order and gives the function a name of its own
//! wherever `foo` means the function. No later pass has to know that they shared a name.

use crate::ast::*;
use crate::constants::assigned_names;
use crate::diagnostics::Diagnostic;
use crate::scope::{function_name, original_names};
use std::collections::{HashMap, HashSet};

/// What a name can stand for at some point: `FUNCTION`, `VARIABLE`, both, or 0 if that point
/// can't be reached.
type Meaning = u8;
const FUNCTION: Meaning = 1;
const VARIABLE: Meaning = 2;

pub fn separate(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let clashes = clashes(program);
    let diags = rename_uses(&mut program.items, &clashes);
    let rust_paths: HashMap<String, String> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::RustUse { path, alias, .. } => {
                let last = path.rsplit("::").next().unwrap_or(path);
                Some((alias.clone().unwrap_or_else(|| last.to_string()), path.clone()))
            }
            _ => None,
        })
        .collect();
    for item in &mut program.items {
        match item {
            TopItem::Func(f) if clashes.contains(&f.name) => f.name = function_name(&f.name),
            TopItem::ExternFunc(f) if clashes.contains(&f.name) => {
                let target = || rust_paths.get(&f.name).unwrap_or(&f.name).clone();
                f.rust_target.get_or_insert_with(target);
                f.name = function_name(&f.name);
            }
            _ => {}
        }
    }
    if diags.is_empty() { Ok(()) } else { Err(diags) }
}

/// Does the same for what a file imports: `imported` gives the full names of modules or of the
/// things in them, and gets the names made here.
pub fn separate_imported(
    items: &mut [TopItem],
    imported: &mut HashMap<String, String>,
    is_class: &dyn Fn(&str) -> bool,
) -> Result<(), Vec<Diagnostic>> {
    let mut clashes = Vec::new();
    let mut diags = Vec::new();
    for item in items.iter() {
        let TopItem::Stmt(s) = item else { continue };
        assigned_names(s, &mut |n| {
            let Some(full) = imported.get(n) else { return };
            if is_class(full) {
                let message = format!("`{}` is an imported class, so a variable can't have that name", n);
                diags.push(Diagnostic::new(message, s.span).with_help("pick another name"));
            } else if !clashes.iter().any(|c| c == n) {
                clashes.push(n.to_string());
            }
        });
    }
    diags.extend(rename_uses(items, &clashes));
    for name in clashes {
        if let Some(full) = imported.remove(&name) {
            imported.insert(function_name(&name), full);
        }
    }
    if diags.is_empty() { Ok(()) } else { Err(diags) }
}

/// Renames each of `clashes` wherever it means the function.
fn rename_uses(items: &mut [TopItem], clashes: &[String]) -> Vec<Diagnostic> {
    let mut diags = Vec::new();
    for name in clashes {
        Walk::new(name, Mode::Rename).items(items);
    }
    for name in clashes {
        let mut walk = Walk::new(name, Mode::Note);
        walk.items(items);
        let (uses, end) = (walk.uses, walk.now);
        let seen = meanings_in_functions(items, clashes, uses);
        for_each_function(items, &mut |key, f| {
            if locals(f).contains(name) {
                return;
            }
            let meaning = match seen.get(&key) {
                // It only runs after everything else, if at all.
                None => end,
                Some(&(true, true)) => {
                    if let Some(span) = first_read(&f.body, name) {
                        let shown = original_names(name);
                        let message = format!(
                            "`{}` is a function when some calls of `{}` run, and a variable when others do",
                            shown, f.name
                        );
                        let help = format!("give the variable `{}` another name", shown);
                        diags.push(Diagnostic::new(message, span).with_help(help));
                    }
                    return;
                }
                Some(&(_, is_variable)) => if is_variable { VARIABLE } else { FUNCTION },
            };
            let mut walk = Walk::new(name, Mode::Rename);
            walk.now = meaning;
            walk.block(&mut f.body);
        });
    }
    diags
}

/// The functions that share their name with a variable.
fn clashes(program: &mut Program) -> Vec<String> {
    let mut variables = HashSet::new();
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            assigned_names(s, &mut |n| {
                variables.insert(n.to_string());
            });
        }
    }
    let mut in_functions = HashSet::new();
    for_each_function(&mut program.items, &mut |_, f| in_functions.extend(locals(f)));
    // `rat test` shows these names.
    in_functions.retain(|n| !n.starts_with("test_"));
    variables.extend(in_functions);
    let mut out = Vec::new();
    for item in &program.items {
        let name = match item {
            TopItem::Func(f) => &f.name,
            TopItem::ExternFunc(f) => &f.name,
            _ => continue,
        };
        if variables.remove(name) {
            out.push(name.clone());
        }
    }
    out
}

fn locals(f: &FnDef) -> HashSet<String> {
    let mut names: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
    for s in &f.body {
        assigned_names(s, &mut |n| {
            names.insert(n.to_string());
        });
    }
    names
}

/// How `meanings_in_functions` names a method.
fn method_key(name: &str) -> String {
    format!(".{}", name)
}

/// Calls `visit` with every function and method. Methods with the same name share a key.
fn for_each_function(items: &mut [TopItem], visit: &mut dyn FnMut(String, &mut FnDef)) {
    for item in items {
        match item {
            TopItem::Func(f) => visit(f.name.clone(), f),
            TopItem::Class(ClassDef { methods, .. }) | TopItem::Enum(EnumDef { methods, .. }) => {
                methods.iter_mut().for_each(|m| visit(method_key(&m.name), m));
            }
            _ => {}
        }
    }
}

fn first_read(body: &[Stmt], name: &str) -> Option<crate::diagnostics::Span> {
    let mut found = None;
    walk_stmts(body, &mut |e| {
        if found.is_none() && matches!(&e.kind, ExprKind::Name(n) if n == name) {
            found = Some(e.span);
        }
    });
    found
}

/// For each function that top-level code can reach: does it run while the name is a function,
/// and does it run while it is a variable?
fn meanings_in_functions(
    items: &mut [TopItem],
    clashes: &[String],
    uses: Vec<(String, Meaning)>,
) -> HashMap<String, (bool, bool)> {
    let mut calls: HashMap<String, Vec<String>> = HashMap::new();
    for item in items.iter() {
        if let TopItem::Class(c) = item {
            // Making an object runs `__init__`, and operators and `print` run the others.
            let special = c.methods.iter().filter(|m| m.name.starts_with("__"));
            let used = calls.entry(c.name.clone()).or_default();
            used.extend(special.map(|m| method_key(&m.name)));
            used.extend(c.base.iter().map(|(base, _)| base.clone()));
        }
    }
    for_each_function(items, &mut |key, f| {
        let local = locals(f);
        let used = calls.entry(key).or_default();
        walk_stmts(&f.body, &mut |e| match &e.kind {
            ExprKind::Name(n) if !local.contains(n) => used.push(original_names(n)),
            ExprKind::Attr { name, .. } => used.push(method_key(name)),
            _ => {}
        });
    });
    let mut seen: HashMap<String, (bool, bool)> = HashMap::new();
    // At the top level, a name that can be both is the variable unless it was renamed.
    let mut todo: Vec<(String, Meaning)> =
        uses.into_iter().filter(|(n, _)| !clashes.contains(n)).collect();
    while let Some((key, meaning)) = todo.pop() {
        let key = original_names(&key);
        let state = seen.entry(key.clone()).or_default();
        let before = *state;
        if meaning & VARIABLE == 0 {
            state.0 = true;
        } else {
            state.1 = true;
        }
        if *state != before {
            todo.extend(calls.get(&key).into_iter().flatten().map(|n| (n.clone(), meaning)));
        }
    }
    seen
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// Only follow what the name means.
    Follow,
    /// Rename it where it means the function.
    Rename,
    /// Note every name that is used, and what this one means there.
    Note,
}

/// Follows what one name means through top-level code.
struct Walk<'a> {
    name: &'a str,
    mode: Mode,
    now: Meaning,
    /// What it can mean at the `break`s and `continue`s of the innermost loop.
    at_break: Meaning,
    at_continue: Meaning,
    uses: Vec<(String, Meaning)>,
}

impl<'a> Walk<'a> {
    fn new(name: &'a str, mode: Mode) -> Walk<'a> {
        // Functions can be called above their `def`.
        Walk { name, mode, now: FUNCTION, at_break: 0, at_continue: 0, uses: Vec::new() }
    }

    fn items(&mut self, items: &mut [TopItem]) {
        for item in items {
            match item {
                TopItem::Func(f) => {
                    f.params.iter_mut().filter_map(|p| p.default.as_mut()).for_each(|d| self.expr(d));
                    if f.name == self.name {
                        self.now = FUNCTION;
                    }
                }
                TopItem::ExternFunc(f) if f.name == self.name => self.now = FUNCTION,
                TopItem::Class(c) => {
                    c.fields.iter_mut().filter_map(|f| f.default.as_mut()).for_each(|d| self.expr(d));
                    let params = c.methods.iter_mut().flat_map(|m| m.params.iter_mut());
                    params.filter_map(|p| p.default.as_mut()).for_each(|d| self.expr(d));
                }
                TopItem::Stmt(s) => self.stmt(s),
                _ => {}
            }
        }
    }

    fn block(&mut self, stmts: &mut [Stmt]) {
        stmts.iter_mut().for_each(|s| self.stmt(s));
    }

    fn set<'n>(&mut self, mut names: impl Iterator<Item = &'n String>) {
        if self.now != 0 && names.any(|n| n == self.name) {
            self.now = VARIABLE;
        }
    }

    fn set_loop_target(&mut self, target: &ForTarget) {
        match target {
            ForTarget::Name(n, _, _) => self.set(std::iter::once(n)),
            ForTarget::Tuple(items) => self.set(items.iter().map(|(n, _, _)| n)),
        }
    }

    /// The parts of an assignment's target that are read: `xs` and `i` in `xs[i] = 1`.
    fn read_target(&mut self, target: &mut Expr) {
        match &mut target.kind {
            ExprKind::Name(_) => {}
            ExprKind::Tuple(items) => items.iter_mut().for_each(|t| self.read_target(t)),
            _ => self.expr(target),
        }
    }

    fn looped(&mut self, body: &mut [Stmt], target: Option<&ForTarget>, is_endless: bool) {
        let outer = (self.at_break, self.at_continue);
        (self.at_break, self.at_continue) = (0, 0);
        let start = self.now;
        let mode = std::mem::replace(&mut self.mode, Mode::Follow);
        let mut round = |w: &mut Self| {
            target.iter().for_each(|t| w.set_loop_target(t));
            w.block(body);
        };
        round(self);
        // Later rounds start with what the round before left.
        let next = start | self.now | self.at_continue;
        self.now = next;
        self.mode = mode;
        round(self);
        self.now = self.at_break | if is_endless { 0 } else { next };
        (self.at_break, self.at_continue) = outer;
    }

    fn stmt(&mut self, s: &mut Stmt) {
        let mut names = Vec::new();
        if matches!(s.kind, StmtKind::Assign { .. } | StmtKind::AugAssign { .. }) {
            assigned_names(s, &mut |n| names.push(n.to_string()));
        }
        match &mut s.kind {
            StmtKind::Assign { target, value, .. } => {
                // `foo = lambda: foo()` calls itself.
                if matches!(value.kind, ExprKind::Lambda { .. }) {
                    self.set(names.iter());
                }
                self.expr(value);
                self.read_target(target);
                self.set(names.iter());
            }
            StmtKind::AugAssign { target, value, .. } => {
                self.expr(value);
                self.read_target(target);
                self.set(names.iter());
            }
            StmtKind::Expr(e) => self.expr(e),
            StmtKind::Return(e) => {
                e.iter_mut().for_each(|e| self.expr(e));
                self.now = 0;
            }
            StmtKind::Raise(e, cause) => {
                e.iter_mut().chain(cause).for_each(|e| self.expr(e));
                self.now = 0;
            }
            StmtKind::If { branches, else_body } => {
                let mut after = 0;
                for (cond, body) in branches {
                    self.expr(cond);
                    let otherwise = self.now;
                    self.block(body);
                    after |= self.now;
                    self.now = otherwise;
                }
                self.block(else_body.as_deref_mut().unwrap_or_default());
                self.now |= after;
            }
            StmtKind::While { cond, body } => {
                // The condition is read before every round.
                let start = self.now;
                let mode = std::mem::replace(&mut self.mode, Mode::Follow);
                self.looped(body, None, false);
                self.mode = mode;
                self.now |= start;
                self.expr(cond);
                self.now = start;
                let is_endless = matches!(cond.kind, ExprKind::Bool(true));
                self.looped(body, None, is_endless);
            }
            StmtKind::For { target, iter, body } => {
                self.expr(iter);
                self.looped(body, Some(target), false);
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                let start = self.now;
                self.block(body);
                let failed = start | self.now;
                self.block(else_body.as_deref_mut().unwrap_or_default());
                let mut after = self.now;
                let mut anywhere = failed | after;
                for h in handlers {
                    self.now = failed;
                    self.set(h.name.iter().map(|(n, _, _)| n));
                    self.block(&mut h.body);
                    after |= self.now;
                    anywhere |= self.now;
                }
                if let Some(body) = finally_body {
                    self.now = anywhere;
                    self.block(body);
                    let sets = self.now & !anywhere != 0 || self.now == VARIABLE;
                    self.now = if self.now == 0 || sets { self.now } else { after };
                } else {
                    self.now = after;
                }
            }
            StmtKind::Match { subject, arms } => {
                self.expr(subject);
                let start = self.now;
                // Patterns that don't cover everything are an error.
                let mut after = 0;
                for a in arms {
                    self.now = start;
                    let mut binds = false;
                    crate::constants::pattern_names(&a.pattern, &mut |n| binds |= n == self.name);
                    if binds {
                        self.now = VARIABLE;
                    }
                    a.guard.iter_mut().for_each(|g| self.expr(g));
                    self.block(&mut a.body);
                    after |= self.now;
                }
                self.now = after;
            }
            StmtKind::With { ctx_expr, var, body } => {
                self.expr(ctx_expr);
                self.set(var.iter().map(|(n, _, _)| n));
                self.block(body);
            }
            StmtKind::Assert { cond, msg } => {
                self.expr(cond);
                msg.iter_mut().for_each(|m| self.expr(m));
            }
            StmtKind::Delete(targets) => targets.iter_mut().for_each(|t| self.expr(t)),
            StmtKind::Break => {
                self.at_break |= self.now;
                self.now = 0;
            }
            StmtKind::Continue => {
                self.at_continue |= self.now;
                self.now = 0;
            }
            StmtKind::Pass => {}
        }
    }

    fn expr(&mut self, e: &mut Expr) {
        if self.mode == Mode::Follow {
            return;
        }
        match &mut e.kind {
            ExprKind::Name(n) => match self.mode {
                Mode::Rename if n == self.name && self.now & VARIABLE == 0 => *n = function_name(n),
                Mode::Note => self.uses.push((n.clone(), self.now)),
                _ => {}
            },
            ExprKind::Attr { value, name, .. } => {
                if self.mode == Mode::Note {
                    self.uses.push((method_key(name), self.now));
                }
                self.expr(value);
            }
            ExprKind::Lambda { params, body } => {
                if self.mode == Mode::Note || params.iter().all(|p| p.name != self.name) {
                    self.expr(body);
                }
            }
            ExprKind::ListComp { elt, target, iter, cond }
            | ExprKind::SetComp { elt, target, iter, cond }
            | ExprKind::DictComp { elt, target, iter, cond }
            | ExprKind::Generator { elt, target, iter, cond } => {
                self.expr(iter);
                let hides = match target {
                    ForTarget::Name(n, _, _) => n == self.name,
                    ForTarget::Tuple(items) => items.iter().any(|(n, _, _)| n == self.name),
                };
                if self.mode == Mode::Note || !hides {
                    cond.iter_mut().for_each(|c| self.expr(c));
                    self.expr(elt);
                }
            }
            _ => e.children_mut().into_iter().for_each(|c| self.expr(c)),
        }
    }
}
