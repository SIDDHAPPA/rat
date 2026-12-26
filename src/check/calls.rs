//! Whole-program checks and facts about calls, computed once parameter modes are known.

use crate::ast::*;
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::{is_read_only_method, CallInfo, CallKind, ParamMode, Typed};
use crate::diagnostics::Diagnostic;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Every function body with its signature key.
fn bodies<'a>(program: &'a Program, typed: &Typed) -> Vec<(String, &'a FnDef)> {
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

/// Names of variables that `expr` definitely modifies in place.
fn mutated_names(expr: &Expr, typed: &Typed, out: &mut HashSet<String>) {
    if let ExprKind::Lambda { params, body } = &expr.kind {
        let mut inner = HashSet::new();
        mutated_names(body, typed, &mut inner);
        out.extend(inner.into_iter().filter(|n| params.iter().all(|p| p.name != *n)));
        return;
    }
    if let ExprKind::Call { callee, args } = &expr.kind {
        if let Some(cinfo) = typed.call_info.get(&expr.id) {
            let mut add = |e: &Expr| {
                if let Some((root, _)) = place_path(e) {
                    out.insert(root.to_string());
                }
            };
            if let (CallKind::BuiltinMethod { method }, ExprKind::Attr { value: recv, .. }) =
                (&cinfo.kind, &callee.kind)
            {
                let ty = typed.node_types.get(&recv.id);
                if is_mutating_builtin_method(
                    matches!(ty, Some(Type::List(_))),
                    matches!(ty, Some(Type::Dict(_, _))),
                    method,
                ) && !matches!(ty, Some(Type::Str))
                {
                    add(recv);
                }
            }
            if let Some(m) = call_modes(cinfo, callee, args, typed) {
                if let Some((recv, true)) = m.receiver {
                    add(recv);
                }
                for (a, mode) in m.args {
                    if mode == ParamMode::BorrowMut {
                        add(a);
                    }
                }
            }
        }
    }
    for c in expr.children() {
        mutated_names(c, typed, out);
    }
}

/// Report programs whose in-place changes can't be expressed: one variable modified through two
/// parameters at once, and lambdas that modify a captured variable.
pub fn check_mutation(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    let mut visit = |e: &Expr| match &e.kind {
        ExprKind::Lambda { .. } => {
            let mut mutated = HashSet::new();
            mutated_names(e, typed, &mut mutated);
            for (name, _) in typed.lambda_captures.get(&e.id).into_iter().flatten() {
                if mutated.contains(name) {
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

/// Functions that might (directly or not) call themselves, so need a stack check on entry.
pub fn find_recursive(program: &Program, typed: &Typed) -> HashSet<String> {
    // Calls through a `Callable` could reach any function used as a value or any lambda body.
    const DYNAMIC: &str = "<callable>";
    // Printing, comparing or measuring an object can call any of its special methods.
    const SHOW: &str = "<str>";

    fn targets(e: &Expr, typed: &Typed, out: &mut HashSet<String>) {
        if let Some(f) = typed.fn_values.get(&e.id) {
            out.insert(f.clone());
        }
        let is_object = |e: &Expr| {
            !matches!(
                typed.node_types.get(&e.id),
                Some(Type::Int | Type::Float | Type::Bool | Type::Str | Type::None)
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
        let mut returns = 0;
        let mut only_self = typed.func_sigs.get(key).is_some_and(|s| s.is_method && s.has_self);
        walk_returns(&f.body, &mut |value| {
            returns += 1;
            only_self &= matches!(value.map(|e| &e.kind), Some(ExprKind::Name(n)) if n == "self");
        });
        if only_self && returns > 0 {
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
