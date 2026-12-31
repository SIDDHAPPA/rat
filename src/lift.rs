//! Turns `async` methods, and those with `yield`, into functions of their own.
//!
//! `async def add(self, n: int)` in `class Counter` becomes a function whose first parameter is the
//! object. A call `c.add(1)` is replaced while types are checked, so that changes to the object
//! reach the caller in the same way as those to any other argument of an `async def`.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::parser::YIELD;
use std::collections::{HashMap, HashSet};

const PREFIX: &str = "__rat_method_";
const DOT: &str = "__rat_dot_";
/// What `self` is called in the function.
const SELF: &str = "__rat_self";

/// The function that the method became, if it is `async`.
pub fn method_fn(class: &str, method: &str) -> String {
    format!("{}{}{}{}", PREFIX, class, DOT, method)
}

/// Turns the names made here back into what the user wrote.
pub fn original_names(text: &str) -> String {
    text.replace(PREFIX, "").replace(DOT, ".").replace(SELF, "self")
}

struct Lifter<'a> {
    next_id: &'a mut u32,
    diags: Vec<Diagnostic>,
}

/// All classes above each class, without copies.
fn classes_above(program: &Program) -> HashMap<String, Vec<String>> {
    let classes = program.items.iter().filter_map(|i| match i {
        TopItem::Class(c) => Some((c.name.as_str(), c.base.as_ref().map(|(b, _)| b.as_str()))),
        _ => None,
    });
    let bases: HashMap<&str, Option<&str>> = classes.collect();
    let line = |class: &str| {
        let mut out = Vec::new();
        let mut at = bases.get(class).copied().flatten();
        while let Some(base) = at {
            out.push(crate::bases::original(base).to_string());
            at = bases.get(base).copied().flatten();
        }
        out
    };
    bases.keys().map(|c| (c.to_string(), line(c))).collect()
}

pub fn lift_methods(program: &mut Program, protocols: &HashSet<String>) -> Result<(), Vec<Diagnostic>> {
    let mut next_id = program.next_id;
    let mut lifter = Lifter { next_id: &mut next_id, diags: Vec::new() };
    let mut lifted = Vec::new();
    // The `async` methods of every class with a base: (base, class, method).
    let mut inherited: Vec<(String, String, FnDef)> = Vec::new();
    lifter.check_overrides(program);
    let above = classes_above(program);
    for item in &mut program.items {
        let (name, type_params, methods) = match item {
            TopItem::Class(c) => (&c.name, &c.type_params, &mut c.methods),
            TopItem::Enum(e) => (&e.name, &e.type_params, &mut e.methods),
            _ => continue,
        };
        let (moved, kept) = std::mem::take(methods).into_iter().partition(|m: &FnDef| m.is_async || m.is_generator);
        *methods = kept;
        for m in moved {
            if protocols.contains(name) {
                let what = if m.is_async { "`async` methods" } else { "methods with `yield`" };
                lifter.error(format!("a protocol can't have {} yet", what), m.name_span);
                continue;
            }
            for base in above.get(name).into_iter().flatten() {
                inherited.push((base.clone(), name.clone(), m.clone()));
            }
            lifted.extend(lifter.lift(name, type_params, m));
        }
    }
    for f in &mut lifted {
        for (base, class, m) in &inherited {
            // An inherited method that isn't overridden is a copy, with the same place in the source.
            if method_fn(base, &m.name) == f.name && m.span != f.span {
                lifter.pass_on(f, class, m);
            }
        }
    }
    let diags = lifter.diags;
    program.items.extend(lifted.into_iter().map(TopItem::Func));
    program.next_id = next_id;
    if diags.is_empty() {
        Ok(())
    } else {
        Err(diags)
    }
}

impl Lifter<'_> {
    fn error(&mut self, message: impl Into<String>, span: Span) {
        self.diags.push(Diagnostic::new(message, span));
    }

    /// A method and the one it overrides have to be both `async` or both not.
    fn check_overrides(&mut self, program: &Program) {
        let classes: HashMap<&str, &ClassDef> = program
            .items
            .iter()
            .filter_map(|i| match i {
                TopItem::Class(c) => Some((c.name.as_str(), c)),
                _ => None,
            })
            .collect();
        for c in classes.values() {
            let base = c.base.as_ref().and_then(|(b, _)| classes.get(crate::bases::original(b)));
            for (m, old) in c.methods.iter().filter_map(|m| {
                let old = base?.methods.iter().find(|old| old.name == m.name)?;
                let is_same = old.is_async == m.is_async && old.is_generator == m.is_generator;
                (!is_same).then_some((m, old))
            }) {
                if old.is_generator != m.is_generator {
                    let (new, other) = if old.is_generator { ("no", "one") } else { ("a", "none") };
                    let msg = format!("`{}` has {} `yield`, but the method it overrides has {}", m.name, new, other);
                    self.error(msg, m.name_span);
                    continue;
                }
                let (new, old) = if old.is_async { ("isn't", "is") } else { ("is", "isn't") };
                let msg = format!("`{}` {} `async`, but the method it overrides {}", m.name, new, old);
                self.error(msg, m.name_span);
            }
        }
    }

    fn fresh_id(&mut self) -> NodeId {
        *self.next_id += 1;
        NodeId(*self.next_id - 1)
    }

    fn expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.fresh_id(), kind, span }
    }

    fn lift(&mut self, class: &str, type_params: &[TypeParam], mut f: FnDef) -> Option<FnDef> {
        if f.name.starts_with("__") && f.name.ends_with("__") && (f.is_async || f.name != "__iter__") {
            let what = if f.is_async { "be `async`" } else { "have a `yield`" };
            self.error(format!("`{}` can't {}", f.name, what), f.name_span);
            return None;
        }
        let Some(me) = f.params.first_mut().filter(|p| p.name == "self") else {
            let what = if f.is_async { "an `async` method" } else { "a method with `yield`" };
            self.error(format!("{} needs `self` as its first parameter", what), f.name_span);
            return None;
        };
        let named = |n: &str| TypeAnn { kind: TypeAnnKind::Named(n.to_string()), span: me.span };
        let args: Vec<TypeAnn> = type_params.iter().map(|tp| named(&tp.name)).collect();
        me.ann = Some(match args.is_empty() {
            true => named(class),
            false => TypeAnn { kind: TypeAnnKind::Generic(class.to_string(), args), span: me.span },
        });
        me.name = SELF.to_string();
        rename_vars(&mut f.body, &HashMap::from([("self".to_string(), SELF.to_string())]));
        for s in f.shares.iter_mut().filter(|s| s.param.as_deref() == Some("self")) {
            s.param = Some(SELF.to_string());
        }
        f.name = method_fn(class, &f.name);
        f.type_params.splice(0..0, type_params.iter().cloned());
        Some(f)
    }

    /// Lets the method `f` of a class run `m` instead for objects of the subclass `class`.
    fn pass_on(&mut self, f: &mut FnDef, class: &str, m: &FnDef) {
        let names = |f: &FnDef| f.params[1..].iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        if names(f) != names(m) {
            let msg = format!("`{}` must have the same parameters as in the class it overrides", m.name);
            self.error(msg, m.name_span);
            return;
        }
        let span = f.name_span;
        let me = |l: &mut Self| l.expr(ExprKind::Name(SELF.to_string()), span);
        let positional = |value| CallArg { name: None, value, span };
        let test_args = vec![
            positional(me(self)),
            positional(self.expr(ExprKind::Name(class.to_string()), span)),
        ];
        let callee = Box::new(self.expr(ExprKind::Name("isinstance".to_string()), span));
        let test = self.expr(ExprKind::Call { callee, args: test_args }, span);
        let mut args = vec![positional(me(self))];
        for n in names(f) {
            args.push(positional(self.expr(ExprKind::Name(n), span)));
        }
        let callee = Box::new(self.expr(ExprKind::Name(method_fn(class, &m.name)), span));
        let call = self.expr(ExprKind::Call { callee, args }, span);
        let run = if m.is_generator {
            // `yield from call` and `return`
            let var_id = self.fresh_id();
            let name = format!("__rat_item_{}", var_id.0);
            let item = positional(self.expr(ExprKind::Name(name.clone()), span));
            let callee = Box::new(self.expr(ExprKind::Name(YIELD.to_string()), span));
            let give = self.expr(ExprKind::Call { callee, args: vec![item] }, span);
            let body = vec![Stmt { id: self.fresh_id(), kind: StmtKind::Expr(give), span }];
            let kind = StmtKind::For { target: ForTarget::Name(name, var_id, span), iter: call, body };
            let all = Stmt { id: self.fresh_id(), kind, span };
            vec![all, Stmt { id: self.fresh_id(), kind: StmtKind::Return(None), span }]
        } else {
            let value = self.expr(ExprKind::Await(Box::new(call)), span);
            vec![Stmt { id: self.fresh_id(), kind: StmtKind::Return(Some(value)), span }]
        };
        let kind = StmtKind::If { branches: vec![(test, run)], else_body: None };
        f.body.insert(0, Stmt { id: self.fresh_id(), kind, span });
    }
}
