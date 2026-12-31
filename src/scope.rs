//! Gives every comprehension variable its own name.
//!
//! In `[x * 2 for x in xs]`, `x` exists only inside the brackets and never touches another
//! `x` in the function. Renaming it here means that no later pass has to know that.
//!
//! It also turns a built-in function that is passed on, as in `sorted(xs, key=len)`, into a
//! lambda that calls it, and puts the values of global constants where functions read them.

use crate::ast::*;
use crate::constants::{self, Constant};
use crate::diagnostics::{Diagnostic, Span};
use crate::inherit::clone_expr_fresh;
use std::collections::{HashMap, HashSet};

const MARK: &str = COMP_MARK;
/// In the names of the variables of comprehensions, in front of a number.
pub const COMP_MARK: &str = "__rat_comp";

/// Built-in functions that can be written where a function of one argument is needed.
const ONE_ARG_BUILTINS: &[&str] = &[
    "len", "str", "int", "float", "bool", "abs", "sum", "min", "max", "any", "all", "sorted",
    "list", "set", "repr", "ord", "chr", "bin", "oct", "hex",
];

/// Starts the name of a top-level variable that functions use. Those are shared by the whole
/// program, while other top-level variables are like the ones of a function.
pub const GLOBAL: &str = "__rat_global_";

/// Is this a variable that several functions use? See also `nest`.
pub fn is_global(name: &str) -> bool {
    name.starts_with(GLOBAL) || crate::nest::is_shared(name)
}

pub fn resolve_names(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let mut top_names = HashSet::new();
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            constants::assigned_names(s, &mut |n| {
                top_names.insert(n.to_string());
            });
        }
    }
    for f in constants::functions(program) {
        top_names.extend(global_names(&f.body).into_iter().map(|(n, _)| n));
    }
    let mut r = Renamer {
        next: 0,
        next_id: program.next_id,
        names: Vec::new(),
        constants: constants::find(program).constants,
        in_script: false,
        in_later: false,
        runs_now: false,
        locals: HashSet::new(),
        used: Vec::new(),
        top_names,
        shared: HashMap::new(),
        in_default: false,
        diags: Vec::new(),
    };
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => r.func(f),
            TopItem::Class(c) => {
                for d in c.fields.iter_mut().filter_map(|f| f.default.as_mut()) {
                    r.default(d);
                }
                c.methods.iter_mut().for_each(|m| r.func(m));
            }
            TopItem::Enum(e) => e.methods.iter_mut().for_each(|m| r.func(m)),
            TopItem::Stmt(s) => {
                r.in_script = true;
                r.stmt(s);
                r.in_script = false;
            }
            _ => {}
        }
    }
    // Making one constant's function can need another one.
    let mut done = 0;
    while let Some(name) = r.used.get(done).cloned() {
        done += 1;
        let f = r.constant_fn(&name);
        program.items.push(TopItem::Func(f));
    }
    program.next_id = r.next_id;
    if !r.shared.is_empty() {
        for item in &mut program.items {
            if let TopItem::Stmt(s) = item {
                rename_vars(std::slice::from_mut(s), &r.shared);
            }
        }
    }
    if r.diags.is_empty() {
        Ok(())
    } else {
        Err(r.diags)
    }
}

/// The name of a function that shares `name` with a variable. Comprehension variables have a
/// number at the end, so this is never one of them.
pub fn function_name(name: &str) -> String {
    format!("{}{}", name, MARK)
}

/// Turns the names made here back into what the user wrote.
pub fn original_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(MARK) {
        out.push_str(&rest[..i]);
        rest = rest[i + MARK.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    let out = crate::bases::original_names(&out);
    let out = crate::members::original_names(&crate::lift::original_names(&out).replace(GLOBAL, ""));
    let out = crate::defaults::original_names(&out);
    crate::nest::original_names(&out)
}

struct Renamer {
    next: usize,
    next_id: u32,
    /// (name in the source, new name), innermost last.
    names: Vec<(String, String)>,
    constants: HashMap<String, Constant>,
    /// Top-level code reads the variables themselves.
    in_script: bool,
    /// In a lambda of top-level code that can run after its variables have changed.
    in_later: bool,
    /// The next expression is a function that is only used by the call it is given to.
    runs_now: bool,
    /// The variables of the function. They hide constants with the same name.
    locals: HashSet<String>,
    /// Constants that need a function.
    used: Vec<String>,
    /// Every variable of the top level.
    top_names: HashSet<String>,
    /// The new names of those that functions use.
    shared: HashMap<String, String>,
    in_default: bool,
    diags: Vec<Diagnostic>,
}

impl Renamer {
    fn func(&mut self, f: &mut FnDef) {
        for d in f.params.iter_mut().filter_map(|p| p.default.as_mut()) {
            self.default(d);
        }
        let mut globals = HashMap::new();
        for (n, span) in global_names(&f.body) {
            if f.params.iter().any(|p| p.name == n) {
                let msg = format!("`{}` is a parameter, so it can't be `global` too", n);
                self.diags.push(Diagnostic::new(msg, span));
            }
            globals.insert(n.clone(), self.share(&n));
        }
        if !globals.is_empty() {
            rename_vars(&mut f.body, &globals);
        }
        self.locals = constants::local_names(f);
        self.block(&mut f.body);
        self.locals.clear();
    }

    /// The default value of a parameter or field. It can't use variables that change.
    fn default(&mut self, e: &mut Expr) {
        self.in_default = true;
        self.expr(e);
        self.in_default = false;
    }

    /// The name of the shared variable `name`.
    fn share(&mut self, name: &str) -> String {
        self.shared.entry(name.to_string()).or_insert_with(|| format!("{}{}", GLOBAL, name)).clone()
    }

    /// `def __rat_const_X(): return <the value of X>`
    fn constant_fn(&mut self, name: &str) -> FnDef {
        let c = self.constants[name].clone();
        let mut value = clone_expr_fresh(&c.value, &mut self.next_id);
        self.expr(&mut value);
        FnDef {
            id: self.fresh_id(),
            name: constants::fn_name(name),
            is_async: false,
            is_generator: false,
            type_params: Vec::new(),
            params: Vec::new(),
            ret_ann: c.ann,
            body: vec![Stmt { id: self.fresh_id(), kind: StmtKind::Return(Some(value)), span: c.span }],
            span: c.span,
            name_span: c.span,
            shares: Vec::new(),
            needs: Vec::new(),
            outer_type_params: Vec::new(),
        }
    }

    fn fresh_id(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id - 1)
    }

    /// What to put where a function reads the constant `name`.
    fn read_constant(&mut self, name: &str, span: Span) -> Option<ExprKind> {
        if self.in_script || self.locals.contains(name) {
            return None;
        }
        let c = self.constants.get(name)?;
        if constants::is_inline(c) {
            return Some(clone_expr_fresh(&c.value, &mut self.next_id).kind);
        }
        if !self.used.iter().any(|n| n == name) {
            self.used.push(name.to_string());
        }
        let kind = ExprKind::Name(constants::fn_name(name));
        let callee = Box::new(Expr { id: self.fresh_id(), kind, span });
        Some(ExprKind::Call { callee, args: Vec::new() })
    }

    fn block(&mut self, stmts: &mut [Stmt]) {
        stmts.iter_mut().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, s: &mut Stmt) {
        match &mut s.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::Expr(e) => self.expr(e),
            StmtKind::Return(e) => e.iter_mut().for_each(|e| self.expr(e)),
            StmtKind::Raise(e, cause) => e.iter_mut().chain(cause).for_each(|e| self.expr(e)),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    self.expr(c);
                    self.block(b);
                }
                else_body.iter_mut().for_each(|b| self.block(b));
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            StmtKind::For { iter, body, .. } => {
                self.expr(iter);
                self.block(body);
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                self.block(body);
                handlers.iter_mut().for_each(|h| self.block(&mut h.body));
                else_body.iter_mut().for_each(|b| self.block(b));
                finally_body.iter_mut().for_each(|b| self.block(b));
            }
            StmtKind::Match { subject, arms } => {
                self.expr(subject);
                for a in arms {
                    a.guard.iter_mut().for_each(|g| self.expr(g));
                    self.block(&mut a.body);
                }
            }
            StmtKind::With { ctx_expr, body, .. } => {
                self.expr(ctx_expr);
                self.block(body);
            }
            StmtKind::Assert { cond, msg } => {
                self.expr(cond);
                msg.iter_mut().for_each(|m| self.expr(m));
            }
            StmtKind::Delete(targets) => targets.iter_mut().for_each(|t| self.expr(t)),
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
        }
    }

    /// `len` becomes `lambda item: len(item)`.
    fn wrap_builtin(&mut self, e: &mut Expr) {
        if !matches!(&e.kind, ExprKind::Name(n) if ONE_ARG_BUILTINS.contains(&n.as_str())) {
            return;
        }
        let span = e.span;
        let name = format!("item{}{}", MARK, self.next);
        self.next += 1;
        let item = Expr { id: self.fresh_id(), kind: ExprKind::Name(name.clone()), span };
        let param = Param { id: self.fresh_id(), name, ann: None, default: None, span };
        let callee = Expr { id: self.fresh_id(), kind: e.kind.clone(), span };
        let args = vec![CallArg { name: None, value: item, span }];
        let body = Expr { id: self.fresh_id(), kind: ExprKind::Call { callee: Box::new(callee), args }, span };
        e.kind = ExprKind::Lambda { params: vec![param], body: Box::new(body) };
    }

    fn expr(&mut self, e: &mut Expr) {
        let runs_now = std::mem::take(&mut self.runs_now);
        match &mut e.kind {
            ExprKind::Name(n) => {
                if let Some((_, new)) = self.names.iter().rev().find(|(old, _)| old == n) {
                    *n = new.clone();
                } else {
                    let name = n.clone();
                    if let Some(kind) = self.read_constant(&name, e.span) {
                        e.kind = kind;
                    } else if (!self.in_script || self.in_later)
                        && !self.in_default
                        && !self.locals.contains(&name)
                        && self.top_names.contains(&name)
                        && !self.constants.contains_key(&name)
                    {
                        *n = self.share(&name);
                    }
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bytes(_)
            | ExprKind::Bool(_)
            | ExprKind::None => {}
            ExprKind::FString(parts) => {
                for p in parts {
                    if let FStringPart::Expr { expr, .. } = p {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::Unary { expr, .. }
            | ExprKind::Await(expr)
            | ExprKind::Attr { value: expr, .. } => self.expr(expr),
            ExprKind::Lambda { params, body } => {
                let depth = self.names.len();
                for p in params {
                    self.names.push((p.name.clone(), p.name.clone()));
                }
                let outside = self.in_later;
                self.in_later |= self.in_script && !runs_now;
                self.expr(body);
                self.in_later = outside;
                self.names.truncate(depth);
            }
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                value: left,
                index: right,
            } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::IfElse { cond, then, other } => {
                for e in [cond, then, other] {
                    self.expr(e);
                }
            }
            ExprKind::Compare { left, ops } => {
                self.expr(left);
                ops.iter_mut().for_each(|(_, r)| self.expr(r));
            }
            ExprKind::Call { callee, args } => {
                let maps = matches!(&callee.kind, ExprKind::Name(f) if f == "map" || f == "filter");
                for (i, a) in args.iter_mut().enumerate() {
                    if a.name.as_deref() == Some("key") || maps && i == 0 {
                        self.wrap_builtin(&mut a.value);
                    }
                }
                self.expr(callee);
                let sorts = match &callee.kind {
                    ExprKind::Name(f) => matches!(f.as_str(), "sorted" | "min" | "max"),
                    ExprKind::Attr { name, .. } => name == "sort",
                    _ => false,
                };
                for (i, a) in args.iter_mut().enumerate() {
                    self.runs_now = sorts && a.name.as_deref() == Some("key") || maps && i == 0;
                    self.expr(&mut a.value);
                }
            }
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => {
                self.expr(value);
                for part in [start, stop, step].into_iter().flatten() {
                    self.expr(part);
                }
            }
            ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
                es.iter_mut().for_each(|x| self.expr(x));
            }
            ExprKind::Dict(entries) => {
                for (k, v) in entries {
                    self.expr(k);
                    self.expr(v);
                }
            }
            ExprKind::ListComp {
                elt,
                target,
                iter,
                cond,
            }
            | ExprKind::SetComp {
                elt,
                target,
                iter,
                cond,
            }
            | ExprKind::DictComp {
                elt,
                target,
                iter,
                cond,
            }
            | ExprKind::Generator {
                elt,
                target,
                iter,
                cond,
            } => {
                // The first iterable belongs to the scope outside.
                self.expr(iter);
                let depth = self.names.len();
                let id = self.next;
                self.next += 1;
                let mut bind = |n: &mut String| {
                    let new = format!("{}{}{}", n, MARK, id);
                    self.names.push((std::mem::replace(n, new.clone()), new));
                };
                match target {
                    ForTarget::Name(n, _, _) => bind(n),
                    ForTarget::Tuple(items) => items.iter_mut().for_each(|(n, _, _)| bind(n)),
                }
                cond.iter_mut().for_each(|c| self.expr(c));
                self.expr(elt);
                self.names.truncate(depth);
            }
        }
    }
}
