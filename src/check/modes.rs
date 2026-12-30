use crate::ast::*;
use crate::check::is_read_only_method;
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::{CallInfo, CallKind, FuncSig, ParamMode, Typed};
use crate::check::callables::{lambda_key, Change};
use crate::nest::{is_inner, is_shared};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Marks `self` as possibly modified by a `Callable`. The methods in
/// `is_read_only_method` always take `&self`, so there it is ignored rather than making the method `&mut self`.
const SELF_VIA_CALLABLE: &str = "<self via callable>";

/// Compute parameter passing modes (`Owned`, `Borrow`, `BorrowMut`) and method
/// receiver mutability (`&self` vs `&mut self`) to a fixpoint across all
/// functions and methods.
pub fn analyze_modes(program: &Program, typed: &mut Typed) {
    // Initialize Copy params to Owned (passed by value) and non-Copy params to Borrow.
    for sig in typed.func_sigs.values_mut() {
        if sig.extern_rust_path.is_some() {
            sig.param_modes = vec![ParamMode::Owned; sig.params.len()];
            sig.self_mut = false;
            continue;
        }
        sig.param_modes = sig
            .params
            .iter()
            .map(|p| {
                if p.ty.is_copy() {
                    ParamMode::Owned
                } else {
                    ParamMode::Borrow
                }
            })
            .collect();
        sig.self_mut = false;
    }

    // Collect function bodies by sig key.
    let mut fn_bodies: Vec<(String, &FnDef)> = Vec::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) => {
                fn_bodies.push((f.name.clone(), f));
            }
            TopItem::Class(c) => {
                if !typed.classes.contains_key(&c.name) {
                    continue;
                }
                for m in &c.methods {
                    fn_bodies.push((format!("{}::{}", c.name, m.name), m));
                }
            }
            TopItem::Enum(e) => {
                for m in &e.methods {
                    fn_bodies.push((format!("{}::{}", e.name, m.name), m));
                }
            }
            _ => {}
        }
    }

    // The shared variables that each function inside another one changes in place, itself or
    // through one that it uses, and those that any function gives a new value.
    let mut changed_inside: HashMap<String, HashSet<String>> = HashMap::new();
    let mut set_inside: HashSet<String> = HashSet::new();

    loop {
        let mut changed = false;
        let snapshot_sigs = typed.func_sigs.clone();
        typed.rebound_params.clear();

        changed |= find_changing(program, typed);

        for (sig_key, fdef) in &fn_bodies {
            let mut rebound: HashSet<String> = HashSet::new();
            let mut mutated: HashSet<String> = HashSet::new();

            // Once a parameter has a new value for sure, changes to it are not the caller's.
            let mut replaced: HashSet<String> = HashSet::new();
            for stmt in &fdef.body {
                let mut changed_here = HashSet::new();
                visit_stmt(stmt, &snapshot_sigs, typed, &mut rebound, &mut changed_here);
                walk_stmts(std::slice::from_ref(stmt), &mut |e| {
                    if let ExprKind::Name(n) = &e.kind {
                        changed_here.extend(changed_inside.get(n).into_iter().flatten().cloned());
                    }
                });
                mutated.extend(changed_here.into_iter().filter(|n| {
                    !replaced.contains(conditional_parts(n).map_or(n.as_str(), |(root, _, _)| root))
                }));
                if let StmtKind::Assign { target, .. } = &stmt.kind {
                    mark_target(typed, target, &mut replaced, &mut HashSet::new());
                }
            }

            if let Some(mut callables) = typed.callables.take() {
                for name in mutated.clone() {
                    let Some((root, param, i)) = conditional_parts(&name) else { continue };
                    let (is_sure, is_new) = callables.add_conditional(typed, sig_key, root, param, i);
                    if is_sure {
                        mutated.insert(root.to_string());
                    }
                    changed |= is_new;
                    mutated.remove(&name);
                }
                typed.callables = Some(callables);
            }

            if is_inner(sig_key) {
                let shared: HashSet<String> = mutated.iter().filter(|n| is_shared(n)).cloned().collect();
                let count = shared.len();
                changed |= changed_inside.insert(sig_key.clone(), shared).map_or(0, |old| old.len()) != count;
                let set = rebound.iter().filter(|n| is_shared(n)).cloned();
                set_inside.extend(set);
            }
            for s in &fdef.shares {
                let Some(param) = &s.param else { continue };
                if mutated.contains(&s.name) {
                    mutated.insert(param.clone());
                    if rebound.contains(&s.name) || set_inside.contains(&s.name) {
                        typed.unclear_params.insert(s.name.clone(), fdef.name_span);
                    }
                } else {
                    // It needs a value of its own.
                    rebound.insert(param.clone());
                }
            }
            typed.rebound_params.insert(sig_key.clone(), rebound.clone());
            let sig = typed.func_sigs.get_mut(sig_key).unwrap();
            if sig.is_method && sig.has_self {
                let want_mut = mutated.contains("self")
                    || (mutated.contains(SELF_VIA_CALLABLE) && !is_read_only_method(&fdef.name));
                if want_mut && !sig.self_mut {
                    sig.self_mut = true;
                    changed = true;
                }
            }

            // `self.next = next` in `__init__` keeps the value, so a new one needn't be copied.
            let is_kept = |name: &str| is_init(&fdef.name) && keeps(&fdef.body, name, &typed.call_info, &snapshot_sigs);
            for (i, p) in sig.params.iter().enumerate() {
                if p.ty.is_copy() {
                    continue;
                }
                let old = sig.param_modes[i];
                let new_mode = if mutated.contains(&p.name) {
                    ParamMode::BorrowMut
                } else if sig.is_async || sig.is_generator || rebound.contains(&p.name) || is_kept(&p.name) {
                    ParamMode::Owned
                } else {
                    ParamMode::Borrow
                };
                // Monotone lattice: Borrow < Owned < BorrowMut
                let merged = merge_mode(old, new_mode);
                if merged != old {
                    sig.param_modes[i] = merged;
                    changed = true;
                }
            }
        }

        // Unify self_mut (OR) and param modes (max) across inheritance override families.
        let dyn_list: Vec<String> = typed.dyn_classes.iter().cloned().collect();
        for base in &dyn_list {
            let Some(base_methods) = typed.classes.get(base).map(|c| c.methods.clone()) else {
                continue;
            };
            let descs = typed
                .class_descendants
                .get(base)
                .cloned()
                .unwrap_or_default();
            for mname in base_methods {
                if mname == "__init__" || mname.starts_with("__rat_super_") {
                    continue;
                }
                let mut family_keys = vec![format!("{}::{}", base, mname)];
                for d in &descs {
                    let dk = format!("{}::{}", d, mname);
                    if typed.func_sigs.contains_key(&dk) {
                        family_keys.push(dk);
                    }
                }
                let any_self_mut = family_keys
                    .iter()
                    .any(|k| typed.func_sigs.get(k).map(|s| s.self_mut).unwrap_or(false));
                let nparams = typed
                    .func_sigs
                    .get(&family_keys[0])
                    .map(|s| s.params.len())
                    .unwrap_or(0);
                let mut max_modes = vec![ParamMode::Borrow; nparams];
                for k in &family_keys {
                    if let Some(s) = typed.func_sigs.get(k) {
                        for (i, m) in s.param_modes.iter().enumerate() {
                            if i < max_modes.len() {
                                max_modes[i] = merge_mode(max_modes[i], *m);
                            }
                        }
                    }
                }
                for k in &family_keys {
                    if let Some(s) = typed.func_sigs.get_mut(k) {
                        if any_self_mut && !s.self_mut {
                            s.self_mut = true;
                            changed = true;
                        }
                        for (i, mm) in max_modes.iter().enumerate() {
                            if i < s.param_modes.len() && s.param_modes[i] != *mm
                                && !s.params[i].ty.is_copy()
                            {
                                s.param_modes[i] = *mm;
                                changed = true;
                            }
                        }
                    }
                }
            }
        }

        // Unify self_mut and param modes across every Protocol and its conforming classes.
        let proto_names: Vec<String> = typed.protocols.keys().cloned().collect();
        for pname in &proto_names {
            let impls = typed
                .protocol_impls
                .get(pname)
                .cloned()
                .unwrap_or_default();
            let pm_count = typed
                .protocols
                .get(pname)
                .map(|p| p.methods.len())
                .unwrap_or(0);
            for mi in 0..pm_count {
                let (mname, cur_self_mut, cur_modes) = {
                    let pm = &typed.protocols[pname].methods[mi];
                    (pm.name.clone(), pm.self_mut, pm.param_modes.clone())
                };
                let mut any_self_mut = cur_self_mut;
                let mut max_modes = cur_modes;
                for cname in &impls {
                    let key = format!("{}::{}", cname, mname);
                    if let Some(s) = typed.func_sigs.get(&key) {
                        if s.self_mut {
                            any_self_mut = true;
                        }
                        for (i, m) in s.param_modes.iter().enumerate() {
                            if i < max_modes.len() {
                                max_modes[i] = merge_mode(max_modes[i], *m);
                            }
                        }
                    }
                }
                if let Some(pinfo) = typed.protocols.get_mut(pname) {
                    let pm = &mut pinfo.methods[mi];
                    if any_self_mut && !pm.self_mut {
                        pm.self_mut = true;
                        changed = true;
                    }
                    for (i, mm) in max_modes.iter().enumerate() {
                        if i < pm.param_modes.len() && pm.param_modes[i] != *mm
                            && !pm.params[i].ty.is_copy()
                        {
                            pm.param_modes[i] = *mm;
                            changed = true;
                        }
                    }
                }
                for cname in &impls {
                    let key = format!("{}::{}", cname, mname);
                    if let Some(s) = typed.func_sigs.get_mut(&key) {
                        if any_self_mut && !s.self_mut {
                            s.self_mut = true;
                            changed = true;
                        }
                        for (i, mm) in max_modes.iter().enumerate() {
                            if i < s.param_modes.len() && s.param_modes[i] != *mm
                                && !s.params[i].ty.is_copy()
                            {
                                s.param_modes[i] = *mm;
                                changed = true;
                            }
                        }
                    }
                }
            }
        }

        if !changed {
            break;
        }
    }

    for (key, names) in &mut typed.rebound_params {
        let sig = &typed.func_sigs[key];
        let modes = sig.params.iter().zip(&sig.param_modes);
        names.retain(|n| modes.clone().any(|(p, m)| p.name == *n && *m == ParamMode::BorrowMut));
    }
}

/// Adds the functions that change an argument, by what the modes say so far. Returns whether there
/// was something new.
fn find_changing(program: &Program, typed: &mut Typed) -> bool {
    let Some(mut callables) = typed.callables.take() else {
        return false;
    };
    let mut is_new = callables.add_from_modes(typed);
    typed.callables = Some(callables);
    let mut found = Vec::new();
    walk_program(program, &mut |e| {
        if let ExprKind::Lambda { params, body } = &e.kind {
            let mut mutated = HashSet::new();
            visit_expr(body, &typed.func_sigs, typed, &mut HashSet::new(), &mut mutated);
            let changed = params.iter().enumerate().filter(|(_, p)| mutated.contains(&p.name));
            found.extend(changed.map(|(i, _)| (lambda_key(e.id), i)));
        }
    });
    if let Some(callables) = &mut typed.callables {
        for (key, i) in found {
            is_new |= callables.add_changing(key, i);
        }
    }
    is_new
}

/// Visits every expression, also in default values.
fn walk_program(program: &Program, visit: &mut dyn FnMut(&Expr)) {
    for f in crate::constants::functions(program) {
        f.params.iter().filter_map(|p| p.default.as_ref()).for_each(|d| d.walk(visit));
        walk_stmts(&f.body, visit);
    }
    for item in &program.items {
        match item {
            TopItem::Stmt(s) => walk_stmts(std::slice::from_ref(s), visit),
            TopItem::Class(c) => {
                c.fields.iter().filter_map(|f| f.default.as_ref()).for_each(|d| d.walk(visit));
            }
            _ => {}
        }
    }
}

/// Stands for `root` where it only changes if the function in the parameter `param` changes its
/// argument `i`.
fn conditional_name(root: &str, param: usize, i: usize) -> String {
    format!("{} {} {}", root, param, i)
}

fn conditional_parts(name: &str) -> Option<(&str, usize, usize)> {
    let mut parts = name.split(' ');
    let root = parts.next()?;
    Some((root, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// Notes that calling the `Callable` in `callee` may change its argument `i`, which is `place`.
fn mark_called(typed: &Typed, callee: &Expr, i: usize, place: &Expr, mutated: &mut HashSet<String>) {
    let is_mutable = typed.node_types.get(&place.id).is_some_and(|t| t.is_mutable_value());
    let Some(root) = typed.place_root(place).filter(|_| is_mutable) else {
        return;
    };
    // While code is generated the function isn't known, so assume that it changes its arguments.
    let change = typed.callables.as_ref().map_or(Change::Yes, |c| c.change(callee, i));
    match change {
        Change::No => {}
        Change::Yes if root == "self" => {
            mutated.insert(SELF_VIA_CALLABLE.to_string());
        }
        Change::Yes => {
            mutated.insert(root.to_string());
        }
        Change::If(param, i) => {
            mutated.insert(conditional_name(root, param, i));
        }
    }
}

/// Is this `__init__`, or the copy of it that `super().__init__()` calls?
pub fn is_init(method: &str) -> bool {
    method == "__init__" || method.starts_with("__rat_super_") && method.ends_with("___init__")
}

/// Does `__init__` store its parameter `name`, whatever else happens? `super().__init__(name)`
/// may do it too.
fn keeps(stmts: &[Stmt], name: &str, calls: &HashMap<NodeId, CallInfo>, sigs: &HashMap<String, FuncSig>) -> bool {
    let is_name = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == name);
    // None has nothing to store.
    let is_none_test = |e: &Expr| {
        is_name(e)
            || matches!(&e.kind, ExprKind::Compare { left, ops }
                if is_name(left) && matches!(ops.as_slice(), [(CmpOp::IsNot, e)] if e.kind == ExprKind::None))
    };
    let keeps = |b: &[Stmt]| keeps(b, name, calls, sigs);
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Expr(Expr { id, kind: ExprKind::Call { args, .. }, .. }) => {
            let Some(info) = calls.get(id) else {
                return false;
            };
            let CallKind::ClassMethod { class_name, method } = &info.kind else {
                return false;
            };
            let callee = sigs.get(&format!("{}::{}", class_name, method));
            is_init(method)
                && callee.is_some_and(|c| {
                    c.param_modes.iter().zip(&info.arg_map).any(|(mode, ai)| {
                        *mode == ParamMode::Owned && ai.is_some_and(|ai| is_name(&args[ai].value))
                    })
                })
        }
        StmtKind::Assign { target, value, .. } => matches!(target.kind, ExprKind::Attr { .. }) && is_name(value),
        StmtKind::If { branches, else_body: None } => {
            branches.len() == 1 && is_none_test(&branches[0].0) && keeps(&branches[0].1)
        }
        StmtKind::If { .. } | StmtKind::Match { .. } => s.blocks().into_iter().all(keeps),
        StmtKind::Try { body, else_body, .. } => keeps(body) || else_body.as_deref().is_some_and(keeps),
        StmtKind::With { body, .. } => keeps(body),
        _ => false,
    })
}

fn merge_mode(a: ParamMode, b: ParamMode) -> ParamMode {
    use ParamMode::*;
    match (a, b) {
        (BorrowMut, _) | (_, BorrowMut) => BorrowMut,
        (Owned, _) | (_, Owned) => Owned,
        _ => Borrow,
    }
}

pub fn collect_pat_rebound(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                collect_pat_rebound(p, out);
            }
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            for (_, p) in args {
                collect_pat_rebound(p, out);
            }
        }
        _ => {}
    }
}

fn mark_target(typed: &Typed, target: &Expr, rebound: &mut HashSet<String>, mutated: &mut HashSet<String>) {
    match &target.kind {
        ExprKind::Name(n) => {
            rebound.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                mark_target(typed, e, rebound, mutated);
            }
        }
        ExprKind::Attr { .. } | ExprKind::Index { .. } => {
            if let Some(r) = typed.place_root(target) {
                mutated.insert(r.to_string());
            }
        }
        _ => {}
    }
}

fn visit_stmt(
    stmt: &Stmt,
    sigs: &HashMap<String, crate::check::FuncSig>,
    typed: &Typed,
    rebound: &mut HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    match &stmt.kind {
        StmtKind::Assign { target, value, .. } => {
            visit_expr(value, sigs, typed, rebound, mutated);
            visit_target_subexprs(target, sigs, typed, rebound, mutated);
            mark_target(typed, target, rebound, mutated);
        }
        StmtKind::AugAssign { target, op, value } => {
            visit_expr(value, sigs, typed, rebound, mutated);
            visit_target_subexprs(target, sigs, typed, rebound, mutated);
            match &target.kind {
                ExprKind::Name(n) => {
                    let ty = typed.node_types.get(&target.id);
                    if ty.is_some_and(|t| t.changes_in_place(*op)) {
                        mutated.insert(n.clone());
                    } else {
                        rebound.insert(n.clone());
                    }
                }
                ExprKind::Attr { .. } | ExprKind::Index { .. } => {
                    if let Some(r) = typed.place_root(target) {
                        mutated.insert(r.to_string());
                    }
                }
                _ => {}
            }
        }
        StmtKind::Expr(e) => visit_expr(e, sigs, typed, rebound, mutated),
        StmtKind::Return(Some(e)) => visit_expr(e, sigs, typed, rebound, mutated),
        StmtKind::Return(None) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (c, b) in branches {
                visit_expr(c, sigs, typed, rebound, mutated);
                for s in b {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
        }
        StmtKind::While { cond, body } => {
            visit_expr(cond, sigs, typed, rebound, mutated);
            for s in body {
                visit_stmt(s, sigs, typed, rebound, mutated);
            }
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            visit_expr(ctx_expr, sigs, typed, rebound, mutated);
            let is_shared = matches!(
                typed.node_types.get(&ctx_expr.id),
                Some(Type::Mutex(_) | Type::File | Type::BinaryFile)
            );
            if let Some(r) = typed.place_root(ctx_expr).filter(|_| !is_shared) {
                mutated.insert(r.to_string());
            }
            if let Some((n, _, _)) = var {
                rebound.insert(n.clone());
                if typed.with_self.contains(&ctx_expr.id) {
                    mutated.insert(n.clone());
                }
            }
            for s in body {
                visit_stmt(s, sigs, typed, rebound, mutated);
            }
        }
        StmtKind::For { target, iter, body } => {
            visit_expr(iter, sigs, typed, rebound, mutated);
            match target {
                ForTarget::Name(n, _, _) => {
                    rebound.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        rebound.insert(n.clone());
                    }
                }
            }
            for s in body {
                visit_stmt(s, sigs, typed, rebound, mutated);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for s in body {
                visit_stmt(s, sigs, typed, rebound, mutated);
            }
            for h in handlers {
                if let Some((n, _, _)) = &h.name {
                    rebound.insert(n.clone());
                }
                for s in &h.body {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
            if let Some(fb) = finally_body {
                for s in fb {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
        }
        StmtKind::Match { subject, arms } => {
            visit_expr(subject, sigs, typed, rebound, mutated);
            for arm in arms {
                collect_pat_rebound(&arm.pattern, rebound);
                if let Some(g) = &arm.guard {
                    visit_expr(g, sigs, typed, rebound, mutated);
                }
                for s in &arm.body {
                    visit_stmt(s, sigs, typed, rebound, mutated);
                }
            }
        }
        StmtKind::Raise(e, cause) => {
            for e in e.iter().chain(cause) {
                visit_expr(e, sigs, typed, rebound, mutated);
            }
        }
        StmtKind::Assert { cond, msg } => {
            visit_expr(cond, sigs, typed, rebound, mutated);
            if let Some(m) = msg {
                visit_expr(m, sigs, typed, rebound, mutated);
            }
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                visit_expr(t, sigs, typed, rebound, mutated);
                if let Some(r) = typed.place_root(t) {
                    mutated.insert(r.to_string());
                }
            }
        }
    }
}

fn visit_target_subexprs(
    target: &Expr,
    sigs: &HashMap<String, crate::check::FuncSig>,
    typed: &Typed,
    rebound: &mut HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    match &target.kind {
        ExprKind::Index { value, index } => {
            visit_target_subexprs(value, sigs, typed, rebound, mutated);
            visit_expr(index, sigs, typed, rebound, mutated);
        }
        ExprKind::Attr { value, .. } => {
            visit_target_subexprs(value, sigs, typed, rebound, mutated);
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                visit_target_subexprs(e, sigs, typed, rebound, mutated);
            }
        }
        _ => {}
    }
}

fn visit_expr(
    expr: &Expr,
    sigs: &HashMap<String, crate::check::FuncSig>,
    typed: &Typed,
    rebound: &mut HashSet<String>,
    mutated: &mut HashSet<String>,
) {
    match &expr.kind {
        ExprKind::Unary { expr: inner, .. } | ExprKind::Await(inner) => {
            visit_expr(inner, sigs, typed, rebound, mutated)
        }
        ExprKind::Binary { left, right, .. } => {
            visit_expr(left, sigs, typed, rebound, mutated);
            visit_expr(right, sigs, typed, rebound, mutated);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                visit_expr(e, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::Compare { left, ops } => {
            visit_expr(left, sigs, typed, rebound, mutated);
            for (_, r) in ops {
                visit_expr(r, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::Attr { value, .. } => visit_expr(value, sigs, typed, rebound, mutated),
        ExprKind::Index { value, index } => {
            visit_expr(value, sigs, typed, rebound, mutated);
            visit_expr(index, sigs, typed, rebound, mutated);
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            visit_expr(value, sigs, typed, rebound, mutated);
            if let Some(s) = start {
                visit_expr(s, sigs, typed, rebound, mutated);
            }
            if let Some(s) = stop {
                visit_expr(s, sigs, typed, rebound, mutated);
            }
            if let Some(s) = step {
                visit_expr(s, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::List(elts) | ExprKind::Set(elts) | ExprKind::Tuple(elts) => {
            for e in elts {
                visit_expr(e, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                visit_expr(k, sigs, typed, rebound, mutated);
                visit_expr(v, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    visit_expr(expr, sigs, typed, rebound, mutated);
                }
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
            visit_expr(iter, sigs, typed, rebound, mutated);
            match target {
                ForTarget::Name(n, _, _) => {
                    rebound.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        rebound.insert(n.clone());
                    }
                }
            }
            if let Some(c) = cond {
                visit_expr(c, sigs, typed, rebound, mutated);
            }
            visit_expr(elt, sigs, typed, rebound, mutated);
        }
        ExprKind::Call { callee, args } => {
            for a in args {
                visit_expr(&a.value, sigs, typed, rebound, mutated);
            }
            if let Some(cinfo) = typed.call_info.get(&expr.id) {
                if let (Some(callables), Some(key)) = (&typed.callables, cinfo.kind.function_key()) {
                    for (place, given, i) in callables.changed_by_given(typed, &key, cinfo, callee, args) {
                        mark_called(typed, given, i, place, mutated);
                    }
                }
                match &cinfo.kind {
                    CallKind::UserFn(fname) => {
                        if let Some(sig) = sigs.get(fname) {
                            for (param_idx, arg_idx) in cinfo.arg_map.iter().enumerate() {
                                if let Some(ai) = arg_idx {
                                    if sig.param_modes.get(param_idx) == Some(&ParamMode::BorrowMut)
                                    {
                                        if let Some(r) = typed.place_root(&args[*ai].value) {
                                            mutated.insert(r.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    CallKind::ClassMethod { class_name, method }
                    | CallKind::EnumMethod {
                        enum_name: class_name,
                        method,
                    } => {
                        if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                            visit_expr(recv, sigs, typed, rebound, mutated);
                            let key = format!("{}::{}", class_name, method);
                            if let Some(sig) = sigs.get(&key) {
                                if sig.self_mut {
                                    if let Some(r) = typed.place_root(recv) {
                                        mutated.insert(r.to_string());
                                    }
                                }
                                for (param_idx, arg_idx) in cinfo.arg_map.iter().enumerate() {
                                    if let Some(ai) = arg_idx {
                                        if sig.param_modes.get(param_idx)
                                            == Some(&ParamMode::BorrowMut)
                                        {
                                            if let Some(r) = typed.place_root(&args[*ai].value) {
                                                mutated.insert(r.to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    CallKind::ProtocolMethod { protocol, method } => {
                        if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                            visit_expr(recv, sigs, typed, rebound, mutated);
                            if let Some(pinfo) = typed.protocols.get(protocol) {
                                if let Some(pm) = pinfo.methods.iter().find(|m| m.name == *method) {
                                    if pm.self_mut {
                                        if let Some(r) = typed.place_root(recv) {
                                            mutated.insert(r.to_string());
                                        }
                                    }
                                    for (param_idx, arg_idx) in cinfo.arg_map.iter().enumerate() {
                                        if let Some(ai) = arg_idx {
                                            if pm.param_modes.get(param_idx)
                                                == Some(&ParamMode::BorrowMut)
                                            {
                                                if let Some(r) = typed.place_root(&args[*ai].value) {
                                                    mutated.insert(r.to_string());
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    CallKind::BuiltinMethod { method } => {
                        if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                            visit_expr(recv, sigs, typed, rebound, mutated);
                            let recv_ty = typed.node_types.get(&recv.id);
                            let is_list = matches!(recv_ty, Some(Type::List(_)));
                            let is_dict = matches!(recv_ty, Some(Type::Dict(_, _)));
                            if is_mutating_builtin_method(is_list, is_dict, method) {
                                if let Some(r) = typed.place_root(recv) {
                                    mutated.insert(r.to_string());
                                }
                            }
                        }
                    }
                    CallKind::ClassInit(cls) => {
                        let key = format!("{}::__init__", cls);
                        if let Some(sig) = sigs.get(&key) {
                            for (param_idx, arg_idx) in cinfo.arg_map.iter().enumerate() {
                                if let Some(ai) = arg_idx {
                                    if sig.param_modes.get(param_idx) == Some(&ParamMode::BorrowMut)
                                    {
                                        if let Some(r) = typed.place_root(&args[*ai].value) {
                                            mutated.insert(r.to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                    CallKind::CallableValue => {
                        visit_expr(callee, sigs, typed, rebound, mutated);
                        for (i, a) in args.iter().enumerate() {
                            mark_called(typed, callee, i, &a.value, mutated);
                        }
                    }
                    CallKind::ClassFieldInit(_)
                    | CallKind::EnumVariant { .. }
                    | CallKind::ExternFn { .. }
                    | CallKind::Builtin(_)
                    | CallKind::IsInstance { .. }
                    | CallKind::Spawn(_)
                    | CallKind::TaskJoin
                    | CallKind::MutexNew
                    | CallKind::MutexGet
                    | CallKind::MutexSet
                    | CallKind::MathFn(_)
                    | CallKind::FileMethod(_)
                    | CallKind::OsFn(_)
                    | CallKind::SysFn(_) => {}
                }
            } else {
                visit_expr(callee, sigs, typed, rebound, mutated);
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_) | ExprKind::Bytes(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_) => {}
        ExprKind::Lambda { .. } => {
            // Captures are copies and parameters are the lambda's own, so nothing in the body
            // changes this function's variables.
        }
    }
}
