//! Whole-program checks and facts about calls, computed once parameter modes are known.

use crate::ast::*;
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::{is_read_only_method, CallInfo, CallKind, ParamMode, Typed, GLOBALS_ID};
use crate::diagnostics::{Diagnostic, Span};
use crate::parser::CHAIN_NAME;
use crate::constants::{constant_of_fn, constant_read};
use crate::nest::is_shared;
use crate::scope::is_global;
use crate::members::{CLASS_GET, GET};
use crate::types::{unmangle_display, Type};
use std::collections::{HashMap, HashSet};

/// Every function body with its signature key.
pub fn bodies<'a>(program: &'a Program, typed: &Typed) -> Vec<(String, &'a FnDef)> {
    let mut out = Vec::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) => out.push((f.name.clone(), f)),
            TopItem::Class(c) if typed.classes.contains_key(&c.name) => {
                out.extend(c.methods.iter().map(|m| (format!("{}::{}", c.name, m.name), m)));
            }
            TopItem::Enum(e) => {
                out.extend(e.methods.iter().map(|m| (format!("{}::{}", e.name, m.name), m)));
            }
            _ => {}
        }
    }
    out
}

/// How a call treats its receiver and arguments.
struct CallModes<'a> {
    name: String,
    receiver: Option<(&'a Expr, bool)>,
    args: Vec<(&'a Expr, ParamMode)>,
}

fn call_modes<'a>(
    cinfo: &CallInfo,
    callee: &'a Expr,
    args: &'a [CallArg],
    typed: &Typed,
) -> Option<CallModes<'a>> {
    let recv = match &callee.kind {
        ExprKind::Attr { value, .. } => Some(value.as_ref()),
        _ => None,
    };
    let (name, modes, self_mut) = match &cinfo.kind {
        CallKind::UserFn(f) => (f.clone(), &typed.func_sigs.get(f)?.param_modes, None),
        CallKind::ClassInit(c) => (
            c.clone(),
            &typed.func_sigs.get(&format!("{}::__init__", c))?.param_modes,
            None,
        ),
        CallKind::ClassMethod { class_name, method }
        | CallKind::EnumMethod {
            enum_name: class_name,
            method,
        } => {
            let sig = typed.func_sigs.get(&format!("{}::{}", class_name, method))?;
            (method.clone(), &sig.param_modes, Some(sig.self_mut))
        }
        CallKind::ProtocolMethod { protocol, method } => {
            let pm = typed
                .protocols
                .get(protocol)?
                .methods
                .iter()
                .find(|m| m.name == *method)?;
            (method.clone(), &pm.param_modes, Some(pm.self_mut))
        }
        _ => return None,
    };
    Some(CallModes {
        name,
        receiver: recv.zip(self_mut),
        args: cinfo
            .arg_map
            .iter()
            .enumerate()
            .filter_map(|(pi, ai)| {
                let mode = modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                Some((&args.get((*ai)?)?.value, mode))
            })
            .collect(),
    })
}

/// Split `a.b[i].c` into its root name and the steps after it.
fn place_path(expr: &Expr) -> Option<(&str, Vec<&Expr>)> {
    match &expr.kind {
        ExprKind::Name(n) => Some((n, Vec::new())),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => {
            let (root, mut steps) = place_path(value)?;
            steps.push(expr);
            Some((root, steps))
        }
        _ => None,
    }
}

/// Could both places refer to the same storage? With `exact_index`, two different-looking
/// indexes (`xs[i]`, `xs[j]`) are assumed to be different items.
fn may_overlap(a: &Expr, b: &Expr, exact_index: bool) -> bool {
    let (Some((ra, sa)), Some((rb, sb))) = (place_path(a), place_path(b)) else {
        return false;
    };
    if ra != rb {
        return false;
    }
    for (x, y) in sa.iter().zip(&sb) {
        match (&x.kind, &y.kind) {
            (ExprKind::Attr { name: n1, .. }, ExprKind::Attr { name: n2, .. }) if n1 != n2 => {
                return false;
            }
            (ExprKind::Index { index: i1, .. }, ExprKind::Index { index: i2, .. })
                if exact_index && !same_simple_index(i1, i2) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

fn same_simple_index(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Int(x), ExprKind::Int(y)) => x == y,
        (ExprKind::Str(x), ExprKind::Str(y)) => x == y,
        (ExprKind::Name(x), ExprKind::Name(y)) => x == y,
        _ => false,
    }
}

/// The variables that the call `expr` itself definitely modifies in place.
fn changed_by_call<'a>(expr: &'a Expr, typed: &'a Typed) -> Vec<&'a str> {
    changed_places(expr, typed).into_iter().filter_map(|p| changed_root(p, typed)).collect()
}

pub fn changed_places<'a>(expr: &'a Expr, typed: &'a Typed) -> Vec<&'a Expr> {
    let ExprKind::Call { callee, args } = &expr.kind else {
        return Vec::new();
    };
    let Some(cinfo) = typed.call_info.get(&expr.id) else {
        return Vec::new();
    };
    let mut places = Vec::new();
    if let (CallKind::BuiltinMethod { method }, ExprKind::Attr { value: recv, .. }) =
        (&cinfo.kind, &callee.kind)
    {
        let ty = typed.node_types.get(&recv.id);
        let is_list = matches!(ty, Some(Type::List(_)));
        let is_dict = matches!(ty, Some(Type::Dict(_, _)));
        if !matches!(ty, Some(Type::Str)) && is_mutating_builtin_method(is_list, is_dict, method) {
            places.push(recv.as_ref());
        }
    }
    if let Some(callables) = &typed.callables {
        let is_mutable = |e: &Expr| typed.node_types.get(&e.id).is_some_and(|t| t.is_mutable_value());
        if matches!(cinfo.kind, CallKind::CallableValue) {
            let changed = args.iter().enumerate().filter(|(i, _)| callables.may_change(callee, *i));
            places.extend(changed.map(|(_, a)| &a.value).filter(|e| is_mutable(e)));
        } else if let Some(key) = cinfo.kind.function_key() {
            let changed = callables.changed_by_given(typed, &key, cinfo, callee, args).into_iter();
            let changed = changed.filter(|(place, given, i)| is_mutable(place) && callables.may_change(given, *i));
            places.extend(changed.map(|(place, _, _)| place));
        }
    }
    if let Some(m) = call_modes(cinfo, callee, args, typed) {
        places.extend(m.receiver.filter(|(_, is_mut)| *is_mut).map(|(r, _)| r));
        let changed = m.args.iter().filter(|(_, mode)| *mode == ParamMode::BorrowMut);
        places.extend(changed.map(|(a, _)| *a));
    }
    places
}

/// Is `place` an `Any` or a part of one? All copies of that are the same object.
pub fn is_in_any(place: &Expr, typed: &Typed) -> bool {
    let whole = typed.narrowed_class.get(&place.id).map(|(t, _)| t).or(typed.node_types.get(&place.id));
    whole == Some(&Type::Any)
        || match &place.kind {
            ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => is_in_any(value, typed),
            _ => false,
        }
}

/// The property that `place` is a part of, and if that is a class variable.
fn property_of(place: &Expr) -> Option<(&str, bool)> {
    match &place.kind {
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => property_of(value),
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Attr { name, .. } => match name.strip_prefix(CLASS_GET) {
                Some(name) => Some((name, true)),
                None => name.strip_prefix(GET).map(|n| (n, false)),
            },
            _ => None,
        },
        _ => None,
    }
}

/// The variable or global constant that changes when `expr` is modified in place.
fn changed_root<'e>(expr: &'e Expr, typed: &Typed) -> Option<&'e str> {
    let mut e = expr;
    loop {
        e = match &e.kind {
            ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => value,
            _ => match typed.returned_receiver(e) {
                Some(value) => value,
                None => break,
            },
        };
    }
    match &e.kind {
        ExprKind::Call { callee, .. } if constant_read(e).is_some() => match &callee.kind {
            ExprKind::Name(n) => Some(n),
            _ => None,
        },
        _ => typed.place_root(expr),
    }
}

/// Names of variables that `expr` definitely modifies in place.
fn mutated_names(expr: &Expr, typed: &Typed, out: &mut HashSet<String>) {
    if let ExprKind::Lambda { params, body } = &expr.kind {
        let mut inner = HashSet::new();
        mutated_names(body, typed, &mut inner);
        out.extend(inner.into_iter().filter(|n| params.iter().all(|p| p.name != *n)));
        return;
    }
    out.extend(changed_by_call(expr, typed).into_iter().map(str::to_string));
    for c in expr.children() {
        mutated_names(c, typed, out);
    }
}

/// Whose items a loop variable holds copies of.
#[derive(Clone, Copy, PartialEq)]
enum CopiedFrom {
    List,
    Dict,
}

fn constant_changed(name: &str, span: Span) -> Diagnostic {
    if name.contains(crate::members::VARIABLE) {
        // Through the class, it wouldn't be a constant.
        let name = unmangle_display(name);
        return Diagnostic::new(format!("the class variable `{}` can't be changed through an object here", name), span)
            .with_help(format!("use the class: `{}`", name));
    }
    let name = unmangle_display(name);
    Diagnostic::new(format!("`{}` is a constant here, so it can't be changed", name), span)
        .with_help(format!("change a copy (`new = {}`), or pass it as a parameter", name))
}

/// The hidden variable that `value` takes a part of.
fn hidden_source(value: &Expr) -> Option<&str> {
    match &value.kind {
        ExprKind::Name(n) => n.starts_with(CHAIN_NAME).then_some(n),
        ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => hidden_source(value),
        ExprKind::ListComp { iter, .. } => hidden_source(iter),
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == crate::parser::UNPACK) => {
            hidden_source(&args[0].value)
        }
        _ => None,
    }
}

/// Reports changes to loop items: Rat copies them, so the change would be lost.
struct LostChanges<'t, 'd> {
    typed: &'t Typed,
    diags: &'d mut Vec<Diagnostic>,
    /// The variables that hold a copy now.
    copies: HashMap<String, CopiedFrom>,
}

impl LostChanges<'_, '_> {
    fn report(&mut self, name: &str, span: Span) {
        if let Some(constant) = constant_of_fn(name) {
            self.diags.push(constant_changed(constant, span));
            return;
        }
        let Some(from) = self.copies.get(name) else {
            return;
        };
        let message = match from {
            CopiedFrom::List => format!(
                "changing `{}` here won't change the list (Rat copies items in a for loop); use `for i in range(len(points)): points[i].x += 1`",
                name
            ),
            CopiedFrom::Dict => format!(
                "changing `{}` here won't change the dict (Rat copies items in a for loop); use `for k in d: d[k].x += 1`",
                name
            ),
        };
        self.diags.push(Diagnostic::new(message, span).with_help(format!(
            "if only the copy should change, give it a name of its own first: `new_{} = {}`",
            name, name
        )));
    }

    /// Reports a change to what a property gave.
    fn report_property(&mut self, place: &Expr, span: Span) {
        if self.typed.shared_part(place).is_some() {
            return;
        }
        let Some((name, is_class_var)) = property_of(place) else { return };
        let (message, help) = if is_class_var {
            (
                format!("changing `{}` here won't change the class variable (an object has a copy of it)", name),
                format!("write the name of the class: `Class.{}`", name),
            )
        } else {
            (
                format!("changing the property `{}` here won't change the object (a property gives a copy)", name),
                "change the field itself, do it in a method of the class, or store the value in a variable first".to_string(),
            )
        };
        self.diags.push(Diagnostic::new(message, span).with_help(help));
    }

    /// Where the items of `iter` come from, if they are also stored somewhere else.
    fn source(&self, iter: &Expr) -> Option<CopiedFrom> {
        let is_shared = |e: &Expr| {
            let is_mutable = self.typed.node_types.get(&e.id).is_some_and(|t| t.is_mutable_value());
            (is_mutable && changed_root(e, self.typed).is_some()).then_some(CopiedFrom::List)
        };
        match &iter.kind {
            _ if constant_read(iter).is_some() => Some(CopiedFrom::List),
            ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. } => {
                Some(CopiedFrom::List)
            }
            ExprKind::Slice { value, .. } => self.source(value),
            ExprKind::List(items) | ExprKind::Tuple(items) => items.iter().find_map(is_shared),
            ExprKind::ListComp { elt, iter: inner, .. } | ExprKind::Generator { elt, iter: inner, .. } => {
                // `for a, b in rows` with lists in `rows`
                let is_unpacked = matches!(&elt.kind, ExprKind::Call { callee, .. }
                    if matches!(&callee.kind, ExprKind::Name(n) if n == crate::parser::UNPACK));
                if is_unpacked { self.source(inner) } else { is_shared(elt.innermost()) }
            }
            ExprKind::Binary { left, right, .. } => {
                self.source(left).or_else(|| self.source(right))
            }
            ExprKind::IfElse { then, other, .. } => {
                self.source(then).or_else(|| self.source(other))
            }
            ExprKind::Call { callee, args } => match &self.typed.call_info.get(&iter.id)?.kind {
                CallKind::Builtin(f) => match f.as_str() {
                    "enumerate" | "zip" | "reversed" | "sorted" | "list" | "filter" => {
                        args.iter().find_map(|a| self.source(&a.value))
                    }
                    _ => None,
                },
                CallKind::BuiltinMethod { method } => {
                    let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                        return None;
                    };
                    let from = self.source(recv)?;
                    match method.as_str() {
                        "values" | "items" => Some(CopiedFrom::Dict),
                        "copy" => Some(from),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Notes the new values of loop variables.
    fn bind_target(&mut self, target: &ForTarget, from: Option<CopiedFrom>) {
        let names: Vec<&String> = match target {
            ForTarget::Name(n, _, _) => vec![n],
            ForTarget::Tuple(items) => items.iter().map(|(n, _, _)| n).collect(),
        };
        for n in names {
            match from {
                Some(from) => self.copies.insert(n.clone(), from),
                None => self.copies.remove(n),
            };
        }
    }

    fn exprs<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) {
        for e in exprs {
            self.expr(e);
        }
    }

    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::ListComp { elt, target, iter, cond }
            | ExprKind::SetComp { elt, target, iter, cond }
            | ExprKind::DictComp { elt, target, iter, cond }
            | ExprKind::Generator { elt, target, iter, cond } => {
                self.expr(iter);
                let outside = self.copies.clone();
                let from = self.source(iter);
                self.bind_target(target, from);
                self.exprs(cond.as_deref());
                self.expr(elt);
                self.copies = outside;
            }
            // Changing a captured variable is an error of its own.
            ExprKind::Lambda { .. } => {}
            _ => {
                self.exprs(e.children());
                for place in changed_places(e, self.typed) {
                    self.report_property(place, e.span);
                    if let Some(name) = changed_root(place, self.typed).filter(|_| !is_in_any(place, self.typed)) {
                        self.report(name, e.span);
                    }
                }
            }
        }
    }

    fn assign(&mut self, target: &Expr) {
        match &target.kind {
            ExprKind::Name(n) => {
                self.copies.remove(n);
            }
            ExprKind::Tuple(items) => items.iter().for_each(|t| self.assign(t)),
            _ => {
                self.exprs(target.children());
                self.report_property(target, target.span);
                if let Some(root) = changed_root(target, self.typed).filter(|_| !is_in_any(target, self.typed)) {
                    self.report(root, target.span);
                }
            }
        }
    }

    fn note_copies(&mut self, target: &Expr, from: CopiedFrom) {
        match &target.kind {
            ExprKind::Name(n) => {
                self.copies.insert(n.clone(), from);
            }
            ExprKind::Tuple(items) => items.iter().for_each(|t| self.note_copies(t, from)),
            _ => {}
        }
    }

    /// Checks blocks of which any one may run. A variable still holds a copy after them if it
    /// does at the end of one of them.
    fn branches<'e>(&mut self, blocks: impl IntoIterator<Item = &'e [Stmt]>, may_skip: bool) {
        let before = self.copies.clone();
        let mut after = if may_skip { before.clone() } else { HashMap::new() };
        for b in blocks {
            self.copies = before.clone();
            self.block(b);
            after.extend(self.copies.drain());
        }
        self.copies = after;
    }

    fn block(&mut self, stmts: &[Stmt]) {
        stmts.iter().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Assign { target, value, .. } => {
                self.expr(value);
                self.assign(target);
                // The parts of an item, as in `for i, (a, b) in x`, are copies too.
                let from = hidden_source(value).and_then(|n| self.copies.get(n).copied());
                if let Some(from) = from {
                    self.note_copies(target, from);
                }
            }
            StmtKind::AugAssign { target, op, value } => {
                self.expr(value);
                let ty = self.typed.node_types.get(&target.id);
                let in_place = ty.is_some_and(|t| t.changes_in_place(*op));
                match &target.kind {
                    ExprKind::Name(n) if in_place => self.report(n, s.span),
                    _ => self.assign(target),
                }
            }
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => self.expr(e),
            StmtKind::Raise(e, cause) => e.iter().chain(cause).for_each(|e| self.expr(e)),
            StmtKind::Assert { cond, msg } => {
                self.expr(cond);
                self.exprs(msg.as_ref());
            }
            StmtKind::Delete(targets) => targets.iter().for_each(|t| self.assign(t)),
            StmtKind::If { branches, else_body } => {
                self.exprs(branches.iter().map(|(c, _)| c));
                let blocks = branches.iter().map(|(_, b)| b.as_slice()).chain(else_body.as_deref());
                self.branches(blocks, else_body.is_none());
            }
            StmtKind::While { cond, body } => {
                self.expr(cond);
                self.branches([body.as_slice()], true);
            }
            StmtKind::For { target, iter, body } => {
                self.expr(iter);
                let from = self.source(iter);
                let before = self.copies.clone();
                self.bind_target(target, from);
                self.block(body);
                self.copies.extend(before);
            }
            StmtKind::With { ctx_expr, var, body } => {
                self.expr(ctx_expr);
                if let Some(Type::Class(c) | Type::GenericClass(c, _)) =
                    self.typed.node_types.get(&ctx_expr.id)
                {
                    let changes = ["__enter__", "__exit__"].iter().any(|m| {
                        let sig = self.typed.func_sigs.get(&format!("{}::{}", c, m));
                        sig.is_some_and(|s| s.self_mut)
                    });
                    if let Some(root) = changed_root(ctx_expr, self.typed).filter(|_| changes) {
                        self.report(root, ctx_expr.span);
                    }
                }
                if let Some((n, _, _)) = var {
                    self.copies.remove(n);
                }
                self.block(body);
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                self.branches([body.as_slice()], true);
                self.branches(handlers.iter().map(|h| h.body.as_slice()), true);
                self.branches(else_body.as_deref(), true);
                self.block(finally_body.as_deref().unwrap_or_default());
            }
            StmtKind::Match { subject, arms } => {
                self.expr(subject);
                let before = self.copies.clone();
                let mut after = HashMap::new();
                for arm in arms {
                    self.copies = before.clone();
                    let mut names = HashSet::new();
                    pattern_names(&arm.pattern, &mut names);
                    self.copies.retain(|n, _| !names.contains(n));
                    self.exprs(arm.guard.as_ref());
                    self.block(&arm.body);
                    after.extend(self.copies.drain());
                }
                self.copies = after;
            }
            StmtKind::Return(None)
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
        }
    }
}

pub fn pattern_names(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            ps.iter().for_each(|p| pattern_names(p, out));
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            args.iter().for_each(|(_, p)| pattern_names(p, out));
        }
        _ => {}
    }
}

/// Report changes to copies that the program wants to see in the original.
pub fn check_lost_changes(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    let mut check = LostChanges { typed, diags, copies: HashMap::new() };
    for (_, f) in bodies(program, typed) {
        check.copies.clear();
        check.block(&f.body);
    }
    check.copies.clear();
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            check.stmt(s);
        }
    }
}

/// The fields and methods that a method uses through `self`, or None if it uses `self` as a whole.
pub fn fields_used(f: &FnDef) -> Option<HashSet<String>> {
    let (mut fields, mut selfs) = (HashSet::new(), 0);
    let mut on_self = 0;
    walk_stmts(&f.body, &mut |e| match &e.kind {
        ExprKind::Name(n) if n == "self" => selfs += 1,
        ExprKind::Attr { value, name } if matches!(&value.kind, ExprKind::Name(n) if n == "self") => {
            on_self += 1;
            fields.insert(name.clone());
        }
        _ => {}
    });
    (selfs == on_self).then_some(fields)
}

/// Finds arguments like `self.root` of `self.insert(self.root, x)` where nothing in the method uses
/// `self.root`, so that it can change both.
pub fn find_apart(program: &Program, typed: &Typed) -> HashSet<NodeId> {
    let fns = bodies(program, typed);
    let mut used: HashMap<&str, Vec<Option<HashSet<String>>>> = HashMap::new();
    for (key, f) in &fns {
        if let Some((_, method)) = key.split_once("::") {
            used.entry(method).or_default().push(fields_used(f));
        }
    }
    let is_field = |name: &str| typed.classes.values().any(|c| c.fields.iter().any(|f| f.name == name));
    // Any method of the same name counts, so that it holds for subclasses too.
    let leaves_alone = |method: &str, field: &str| {
        let (mut seen, mut todo) = (HashSet::new(), vec![method.to_string()]);
        while let Some(m) = todo.pop() {
            if !seen.insert(m.clone()) {
                continue;
            }
            let Some(bodies) = used.get(m.as_str()) else { return false };
            for names in bodies {
                let Some(names) = names else { return false };
                if names.contains(field) {
                    return false;
                }
                todo.extend(names.iter().filter(|n| !is_field(n)).cloned());
            }
        }
        true
    };
    let mut apart = HashSet::new();
    let mut visit = |e: &Expr| {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let Some(info @ CallInfo { kind: CallKind::ClassMethod { method, .. }, .. }) = typed.call_info.get(&e.id) else {
            return;
        };
        let Some(modes) = call_modes(info, callee, args, typed) else { return };
        let Some((object, _)) = modes.receiver else { return };
        let Some((root, steps)) = place_path(object) else { return };
        if !steps.iter().all(|s| matches!(s.kind, ExprKind::Attr { .. })) {
            return;
        }
        let changed: Vec<_> = modes.args.iter().filter(|(_, m)| *m == ParamMode::BorrowMut).collect();
        let [(arg, _)] = changed[..] else { return };
        let Some((arg_root, arg_steps)) = place_path(arg) else { return };
        let is_inside = arg_root == root && may_overlap(object, arg, false) && arg_steps.len() > steps.len();
        let is_apart = is_inside
            && matches!(&arg_steps[steps.len()].kind, ExprKind::Attr { name, .. } if leaves_alone(method, name));
        if is_apart {
            apart.insert(arg.id);
        }
    };
    for (_, f) in &fns {
        walk_stmts(&f.body, &mut visit);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut visit);
        }
    }
    apart
}

/// Report programs whose in-place changes can't be expressed: one variable modified through two
/// parameters at once, and lambdas that modify a captured variable.
pub fn check_mutation(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    let mut visit = |e: &Expr| match &e.kind {
        ExprKind::Lambda { .. } => {
            let mut mutated = HashSet::new();
            mutated_names(e, typed, &mut mutated);
            for name in mutated.iter().filter_map(|n| constant_of_fn(n)) {
                diags.push(constant_changed(name, e.span));
            }
            for (name, _) in typed.lambda_captures.get(&e.id).into_iter().flatten() {
                if mutated.contains(name) && !is_global(name) {
                    diags.push(
                        Diagnostic::new(
                            format!("`lambda` can't modify `{}` because it captures a copy", name),
                            e.span,
                        )
                        .with_help(format!(
                            "pass `{}` in as a parameter, or share it with a `Mutex`",
                            name
                        )),
                    );
                }
            }
        }
        ExprKind::Call { callee, args } => {
            let Some(cinfo) = typed.call_info.get(&e.id) else {
                return;
            };
            let via_value = matches!(cinfo.kind, CallKind::CallableValue);
            let (name, places): (String, Vec<&Expr>) = if via_value {
                let places = args
                    .iter()
                    .map(|a| &a.value)
                    .filter(|a| {
                        typed
                            .node_types
                            .get(&a.id)
                            .is_some_and(|t| t.is_mutable_value())
                    })
                    .collect();
                ("the called function".to_string(), places)
            } else if let Some(m) = call_modes(cinfo, callee, args, typed) {
                let recv = m.receiver.filter(|(_, is_mut)| *is_mut).map(|(r, _)| r);
                let changed = m
                    .args
                    .iter()
                    .filter(|(_, mode)| *mode == ParamMode::BorrowMut)
                    .map(|(a, _)| *a);
                (format!("`{}`", m.name), recv.into_iter().chain(changed).collect())
            } else {
                return;
            };
            for (i, b) in places.iter().enumerate() {
                if typed.apart_args.contains(&b.id) {
                    continue;
                }
                if let Some(a) = places[..i].iter().find(|a| may_overlap(a, b, via_value)) {
                    let root = place_path(a).map(|(r, _)| r).unwrap_or("value");
                    diags.push(
                        Diagnostic::new(
                            format!(
                                "`{}` is passed to {} twice, and {} modify both",
                                root,
                                name,
                                if via_value { "it may" } else { "it would" }
                            ),
                            b.span,
                        )
                        .with_help("copy it to a new variable first and pass the copy"),
                    );
                    break;
                }
            }
        }
        _ => {}
    };
    let fns = bodies(program, typed);
    for (_, f) in &fns {
        walk_stmts(&f.body, &mut visit);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut visit);
        }
    }
    for (key, f) in &fns {
        let Some(sig) = typed.func_sigs.get(key).filter(|s| s.is_method) else {
            continue;
        };
        if !is_read_only_method(&f.name) {
            continue;
        }
        let changed = if sig.self_mut {
            Some("self")
        } else {
            let i = sig.param_modes.iter().position(|m| *m == ParamMode::BorrowMut);
            i.map(|i| sig.params[i].name.as_str())
        };
        if let Some(name) = changed {
            diags.push(
                Diagnostic::new(format!("`{}` can't modify `{}`", f.name, name), f.name_span)
                    .with_help(format!("copy it to a new variable, or modify `{}` in another method", name)),
            );
        }
    }
}

/// `await f(xs)` gives `xs` back when `f` is done. Reports other uses of an `async def` that
/// changes its arguments, where the change would be lost.
pub fn check_async_changes(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    let changed_param = |f: &str| {
        let sig = typed.func_sigs.get(f).filter(|s| s.is_async)?;
        sig.param_modes.iter().position(|m| *m == ParamMode::BorrowMut)
    };
    // A generator runs after the call, so it has copies of its arguments.
    for (key, f) in bodies(program, typed) {
        let Some(sig) = typed.func_sigs.get(&key).filter(|s| s.is_generator) else { continue };
        if let Some(i) = sig.param_modes.iter().position(|m| *m == ParamMode::BorrowMut) {
            let msg = format!("a function with `yield` can't modify its parameter `{}`", sig.params[i].name);
            diags.push(
                Diagnostic::new(msg, f.name_span)
                    .with_help("copy it to a new variable first, and modify that one"),
            );
        }
    }
    let mut awaited: HashSet<NodeId> = HashSet::new();
    let mut visit = |e: &Expr| {
        if let ExprKind::Await(inner) = &e.kind {
            awaited.insert(inner.id);
        }
        if let Some(f) = typed.fn_values.get(&e.id) {
            if let Some(i) = changed_param(f) {
                let param = &typed.func_sigs[f].params[i].name;
                diags.push(Diagnostic::new(
                    format!("`{}` changes `{}`, so it can only be called directly: `await {}(...)`", f, param, f),
                    e.span,
                ));
            }
        }
        let ExprKind::Call { args, .. } = &e.kind else {
            return;
        };
        let Some(cinfo) = typed.call_info.get(&e.id).filter(|_| !awaited.contains(&e.id)) else {
            return;
        };
        let CallKind::UserFn(f) = &cinfo.kind else {
            return;
        };
        if changed_param(f).is_none() {
            return;
        }
        for (mode, ai) in typed.func_sigs[f].param_modes.iter().zip(&cinfo.arg_map) {
            let arg = ai.map(|ai| &args[ai].value).filter(|_| *mode == ParamMode::BorrowMut);
            if let Some(root) = arg.and_then(|a| typed.place_root(a)) {
                diags.push(
                    Diagnostic::new(
                        format!("`{}` changes `{}`, but the change is lost unless the call is awaited right here", f, root),
                        e.span,
                    )
                    .with_help(format!("write `await {}(...)`, or share the value with a `Mutex`", f)),
                );
            }
        }
    };
    for (_, f) in bodies(program, typed) {
        walk_stmts(&f.body, &mut visit);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut visit);
        }
    }
}

/// Calls through a `Callable` could reach any function used as a value or any lambda body.
const DYNAMIC: &str = "<callable>";
/// Printing, comparing or measuring an object can call any of its special methods.
const SHOW: &str = "<str>";

/// The functions that each function may call.
fn call_graph(program: &Program, typed: &Typed) -> HashMap<String, HashSet<String>> {
    fn targets(e: &Expr, typed: &Typed, out: &mut HashSet<String>) {
        if let Some(f) = typed.fn_values.get(&e.id) {
            out.insert(f.clone());
        }
        let is_object = |e: &Expr| {
            !matches!(
                typed.node_types.get(&e.id),
                Some(Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::None)
            )
        };
        if matches!(e.kind, ExprKind::FString(_))
            || matches!(&e.kind, ExprKind::Compare { left, .. } if is_object(left))
        {
            out.insert(SHOW.to_string());
        }
        let Some(cinfo) = typed.call_info.get(&e.id) else {
            return;
        };
        match &cinfo.kind {
            CallKind::UserFn(f) => {
                out.insert(f.clone());
            }
            CallKind::ClassInit(c) => {
                out.insert(format!("{}::__init__", c));
            }
            CallKind::ClassMethod { class_name, method }
            | CallKind::EnumMethod {
                enum_name: class_name,
                method,
            } => {
                out.insert(format!("{}::{}", class_name, method));
                for d in typed.class_descendants.get(class_name).into_iter().flatten() {
                    out.insert(format!("{}::{}", d, method));
                }
            }
            CallKind::ProtocolMethod { protocol, method } => {
                for c in typed.protocol_impls.get(protocol).into_iter().flatten() {
                    out.insert(format!("{}::{}", c, method));
                }
            }
            CallKind::CallableValue => {
                out.insert(DYNAMIC.to_string());
            }
            CallKind::BuiltinMethod { .. } => {
                out.insert(SHOW.to_string());
            }
            CallKind::Builtin(_) => {
                out.insert(DYNAMIC.to_string());
                out.insert(SHOW.to_string());
            }
            _ => {}
        }
    }

    let mut edges: HashMap<String, HashSet<String>> = HashMap::new();
    let mut dynamic: HashSet<String> = typed.fn_values.values().cloned().collect();
    let mut in_lambda = |e: &Expr| {
        if let ExprKind::Lambda { body, .. } = &e.kind {
            body.walk(&mut |x| targets(x, typed, &mut dynamic));
        }
    };
    let fns = bodies(program, typed);
    for (key, f) in &fns {
        let out = edges.entry(key.clone()).or_default();
        walk_stmts(&f.body, &mut |e| targets(e, typed, out));
        walk_stmts(&f.body, &mut in_lambda);
        // `with obj:` calls `__enter__` / `__exit__` without a call expression.
        walk_stmts(&f.body, &mut |e| {
            if let Some(Type::Class(c)) = typed.node_types.get(&e.id) {
                for m in ["__enter__", "__exit__"] {
                    let k = format!("{}::{}", c, m);
                    if typed.func_sigs.contains_key(&k) {
                        out.insert(k);
                    }
                }
            }
        });
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut in_lambda);
        }
    }
    edges.insert(DYNAMIC.to_string(), dynamic);
    edges.insert(
        SHOW.to_string(),
        fns.iter()
            .map(|(k, _)| k.clone())
            .filter(|k| k.rsplit("::").next().is_some_and(is_read_only_method))
            .collect(),
    );
    edges
}

/// May the function `start`, or one that it calls, use the global variable `name`?
pub fn may_use_global(program: &Program, typed: &Typed, start: &str, name: &str) -> bool {
    let fns = bodies(program, typed);
    let edges = call_graph(program, typed);
    let mut seen: HashSet<&str> = HashSet::from([start]);
    let mut todo = vec![start];
    while let Some(k) = todo.pop() {
        if k == DYNAMIC || k == SHOW {
            return true;
        }
        for (_, f) in fns.iter().filter(|(key, _)| key == k) {
            let mut found = false;
            walk_stmts(&f.body, &mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == name));
            if found {
                return true;
            }
        }
        todo.extend(edges.get(k).into_iter().flatten().map(|n| n.as_str()).filter(|n| seen.insert(n)));
    }
    false
}

/// Reports calls that change a shared variable while the function called uses it by its name.
pub fn check_shared_changes(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    if !typed.locals.contains_key(&GLOBALS_ID) {
        return;
    }
    for (name, span) in &typed.unclear_params {
        diags.push(
            Diagnostic::new(
                format!("the parameter `{}` is changed by a function inside this one, and also gets a new value", name),
                *span,
            )
            .with_help("use another variable for the new value"),
        );
    }
    let fns = bodies(program, typed);
    let edges = call_graph(program, typed);
    let uses = |f: &FnDef, name: &str| {
        let mut found = false;
        walk_stmts(&f.body, &mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == name));
        found
    };
    let reaches_use = |start: &str, name: &str| {
        let mut seen: HashSet<&str> = HashSet::from([start]);
        let mut todo = vec![start];
        while let Some(k) = todo.pop() {
            if fns.iter().any(|(key, f)| key == k && uses(f, name)) {
                return true;
            }
            for n in edges.get(k).into_iter().flatten() {
                if n != DYNAMIC && n != SHOW && seen.insert(n) {
                    todo.push(n);
                }
            }
        }
        false
    };
    let mut visit = |e: &Expr| {
        let ExprKind::Call { callee, args } = &e.kind else {
            return;
        };
        let Some(info) = typed.call_info.get(&e.id) else {
            return;
        };
        let key = match &info.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassInit(c) => format!("{}::__init__", c),
            CallKind::ClassMethod { class_name: c, method: m } | CallKind::EnumMethod { enum_name: c, method: m } => {
                format!("{}::{}", c, m)
            }
            _ => return,
        };
        let Some(sig) = typed.func_sigs.get(&key) else {
            return;
        };
        let given = sig.param_modes.iter().zip(&info.arg_map);
        let mut changed: Vec<&Expr> = given
            .filter(|(mode, _)| **mode == ParamMode::BorrowMut)
            .filter_map(|(_, ai)| ai.map(|ai| &args[ai].value))
            .collect();
        if let (ExprKind::Attr { value, .. }, true) = (&callee.kind, sig.self_mut) {
            changed.push(value);
        }
        for name in changed.into_iter().filter_map(|e| typed.place_root(e)).filter(|n| is_global(n)) {
            if reaches_use(&key, name) {
                let shown = key.replace("::", ".");
                let kind = if is_shared(name) { "" } else { "top-level " };
                if let Some(param) = crate::defaults::param_of(name) {
                    let msg = format!("`{}` changes the default value of `{}` here, and also uses it again in a call without `{}`", shown, param, param);
                    let help = format!("give that call the argument too: `{0}={0}`", param);
                    diags.push(Diagnostic::new(msg, e.span).with_help(help));
                    continue;
                }
                diags.push(
                    Diagnostic::new(
                        format!("`{}` changes `{}` here, and also uses the {}variable `{}` itself", shown, name, kind, name),
                        e.span,
                    )
                    .with_help("use either the parameter or the variable, not both"),
                );
            }
        }
    };
    for (_, f) in &fns {
        walk_stmts(&f.body, &mut visit);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut visit);
        }
    }
}

/// Functions that might (directly or not) call themselves, so need a stack check on entry.
pub fn find_recursive(program: &Program, typed: &Typed) -> HashSet<String> {
    let fns = bodies(program, typed);
    let edges = call_graph(program, typed);
    let reaches_itself = |start: &str| {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut todo = vec![start];
        while let Some(k) = todo.pop() {
            for n in edges.get(k).into_iter().flatten() {
                if n == start {
                    return true;
                }
                if seen.insert(n) {
                    todo.push(n);
                }
            }
        }
        false
    };
    fns.iter()
        .map(|(k, _)| k)
        .filter(|k| reaches_itself(k))
        .cloned()
        .collect()
}

/// Finds the methods that always end in `return self`, in their class and in every subclass.
pub fn find_returns_self(program: &Program, typed: &Typed) -> HashSet<String> {
    let fns = bodies(program, typed);
    let mut found = HashSet::new();
    for (key, f) in &fns {
        if typed.func_sigs.get(key).is_some_and(|s| s.is_method && s.has_self) && only_returns_self(f) {
            found.insert(key.clone());
        }
    }
    let same_in_subclasses = |key: &String| {
        let Some((class, method)) = key.split_once("::") else {
            return false;
        };
        typed.class_descendants.get(class).into_iter().flatten().all(|d| {
            let sub = format!("{}::{}", d, method);
            found.contains(&sub) || !typed.func_sigs.contains_key(&sub)
        })
    };
    found.iter().filter(|k| same_in_subclasses(k)).cloned().collect()
}

/// Is every `return` of `f` a `return self`?
pub fn only_returns_self(f: &FnDef) -> bool {
    let (mut returns, mut only_self) = (0, true);
    walk_returns(&f.body, &mut |value| {
        returns += 1;
        only_self &= matches!(value.map(|e| &e.kind), Some(ExprKind::Name(n)) if n == "self");
    });
    only_self && returns > 0
}

fn walk_returns(stmts: &[Stmt], visit: &mut dyn FnMut(Option<&Expr>)) {
    for s in stmts {
        match &s.kind {
            StmtKind::Return(e) => visit(e.as_ref()),
            StmtKind::If { branches, else_body } => {
                for (_, b) in branches {
                    walk_returns(b, visit);
                }
                walk_returns(else_body.as_deref().unwrap_or_default(), visit);
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } => {
                walk_returns(body, visit)
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                walk_returns(body, visit);
                for h in handlers {
                    walk_returns(&h.body, visit);
                }
                walk_returns(else_body.as_deref().unwrap_or_default(), visit);
                walk_returns(finally_body.as_deref().unwrap_or_default(), visit);
            }
            StmtKind::Match { arms, .. } => {
                for a in arms {
                    walk_returns(&a.body, visit);
                }
            }
            _ => {}
        }
    }
}
