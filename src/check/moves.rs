use crate::ast::*;
use crate::check::{CallKind, ParamMode, Typed, TOPLEVEL_ID};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Run backward liveness analysis per function, method, and top-level script
/// to mark last-use `ExprKind::Name` nodes that can be moved instead of cloned.
pub fn analyze_moves(program: &Program, typed: &mut Typed) {
    let mut moved = HashSet::new();

    for item in &program.items {
        match item {
            TopItem::Func(f) => {
                let candidates = collect_candidates(f.id, Some(&f.name), typed);
                analyze_body(&f.body, candidates, typed, &mut moved);
            }
            TopItem::Class(c) => {
                if !typed.classes.contains_key(&c.name) {
                    continue;
                }
                for m in &c.methods {
                    let key = format!("{}::{}", c.name, m.name);
                    let candidates = collect_candidates(m.id, Some(&key), typed);
                    analyze_body(&m.body, candidates, typed, &mut moved);
                }
            }
            TopItem::Enum(e) => {
                for m in &e.methods {
                    let key = format!("{}::{}", e.name, m.name);
                    let candidates = collect_candidates(m.id, Some(&key), typed);
                    analyze_body(&m.body, candidates, typed, &mut moved);
                }
            }
            _ => {}
        }
    }

    let top_stmts: Vec<Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Stmt(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        let candidates = collect_candidates(TOPLEVEL_ID, None, typed);
        analyze_body(&top_stmts, candidates, typed, &mut moved);
    }

    typed.moved_nodes = moved;
}

fn collect_candidates(
    fn_id: NodeId,
    sig_key: Option<&str>,
    typed: &Typed,
) -> HashSet<String> {
    let mut cands = HashSet::new();
    let mut param_names = HashSet::new();

    if let Some(key) = sig_key {
        if let Some(sig) = typed.func_sigs.get(key) {
            for (i, p) in sig.params.iter().enumerate() {
                param_names.insert(p.name.clone());
                let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                if mode == ParamMode::Owned && !p.ty.is_copy() && p.name != "self" {
                    cands.insert(p.name.clone());
                }
            }
        }
    }

    if let Some(locals) = typed.locals.get(&fn_id) {
        for (name, ty) in locals {
            if !param_names.contains(name) && !ty.is_copy() && name != "self" {
                cands.insert(name.clone());
            }
        }
    }
    cands
}

fn analyze_body(
    body: &[Stmt],
    mut candidates: HashSet<String>,
    typed: &Typed,
    moved: &mut HashSet<NodeId>,
) {
    if candidates.is_empty() {
        return;
    }
    // Exclude any variable referenced inside a `try` statement because
    // `catch_unwind` closures capture hoisted locals by `&mut`.
    let mut in_try = HashSet::new();
    for s in body {
        collect_vars_in_try(s, &mut in_try);
    }
    for v in in_try {
        candidates.remove(&v);
    }
    if candidates.is_empty() {
        return;
    }

    let empty = HashSet::new();
    let mut stmt_live_after: HashMap<NodeId, HashSet<String>> = HashMap::new();
    let _ = liveness_block(body, &empty, &empty, &empty, &mut stmt_live_after);

    mark_block(body, &candidates, &stmt_live_after, typed, moved);
}

fn collect_vars_in_try(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
            for h in handlers {
                if let Some((n, _, _)) = &h.name {
                    out.insert(n.clone());
                }
                for s in &h.body {
                    collect_all_vars_in_stmt(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_all_vars_in_stmt(s, out);
                }
            }
            if let Some(fb) = finally_body {
                for s in fb {
                    collect_all_vars_in_stmt(s, out);
                }
            }
        }
        StmtKind::Match { subject, arms } => {
            collect_reads_expr(subject, out);
            for arm in arms {
                collect_pat_binds_moves(&arm.pattern, out);
                if let Some(g) = &arm.guard {
                    collect_reads_expr(g, out);
                }
                for s in &arm.body {
                    collect_all_vars_in_stmt(s, out);
                }
            }
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (_, b) in branches {
                for s in b {
                    collect_vars_in_try(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_vars_in_try(s, out);
                }
            }
        }
        StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
            for s in body {
                collect_vars_in_try(s, out);
            }
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            collect_reads_expr(ctx_expr, out);
            if let Some((n, _, _)) = var {
                out.insert(n.clone());
            }
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
        }
        _ => {}
    }
}

fn collect_pat_binds_moves(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                collect_pat_binds_moves(p, out);
            }
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            for (_, p) in args {
                collect_pat_binds_moves(p, out);
            }
        }
        _ => {}
    }
}

fn collect_all_vars_in_stmt(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::Assign { target, value, .. } => {
            collect_reads_expr(target, out);
            collect_reads_expr(value, out);
        }
        StmtKind::AugAssign { target, value, .. } => {
            collect_reads_expr(target, out);
            collect_reads_expr(value, out);
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => collect_reads_expr(e, out),
        StmtKind::Raise(e, cause) => {
            e.iter().chain(cause).for_each(|e| collect_reads_expr(e, out));
        }
        StmtKind::Assert { cond, msg } => {
            collect_reads_expr(cond, out);
            if let Some(m) = msg {
                collect_reads_expr(m, out);
            }
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                collect_reads_expr(t, out);
            }
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            collect_reads_expr(ctx_expr, out);
            if let Some((n, _, _)) = var {
                out.insert(n.clone());
            }
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (c, b) in branches {
                collect_reads_expr(c, out);
                for s in b {
                    collect_all_vars_in_stmt(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_all_vars_in_stmt(s, out);
                }
            }
        }
        StmtKind::While { cond, body } => {
            collect_reads_expr(cond, out);
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
        }
        StmtKind::For { target, iter, body } => {
            match target {
                ForTarget::Name(n, _, _) => {
                    out.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        out.insert(n.clone());
                    }
                }
            }
            collect_reads_expr(iter, out);
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for s in body {
                collect_all_vars_in_stmt(s, out);
            }
            for h in handlers {
                if let Some((n, _, _)) = &h.name {
                    out.insert(n.clone());
                }
                for s in &h.body {
                    collect_all_vars_in_stmt(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_all_vars_in_stmt(s, out);
                }
            }
            if let Some(fb) = finally_body {
                for s in fb {
                    collect_all_vars_in_stmt(s, out);
                }
            }
        }
        StmtKind::Match { subject, arms } => {
            collect_reads_expr(subject, out);
            for arm in arms {
                collect_pat_binds_moves(&arm.pattern, out);
                if let Some(g) = &arm.guard {
                    collect_reads_expr(g, out);
                }
                for s in &arm.body {
                    collect_all_vars_in_stmt(s, out);
                }
            }
        }
        _ => {}
    }
}

/// The variables that are read later, after each statement of `body` and of the blocks in it.
pub fn read_after(body: &[Stmt]) -> HashMap<NodeId, HashSet<String>> {
    let empty = HashSet::new();
    let mut out = HashMap::new();
    liveness_block(body, &empty, &empty, &empty, &mut out);
    out
}

fn liveness_block(
    stmts: &[Stmt],
    live_out: &HashSet<String>,
    break_live: &HashSet<String>,
    continue_live: &HashSet<String>,
    stmt_live_after: &mut HashMap<NodeId, HashSet<String>>,
) -> HashSet<String> {
    let mut live = live_out.clone();
    for stmt in stmts.iter().rev() {
        stmt_live_after.insert(stmt.id, live.clone());
        live = liveness_stmt(stmt, &live, break_live, continue_live, stmt_live_after);
    }
    live
}

fn liveness_stmt(
    stmt: &Stmt,
    live_after: &HashSet<String>,
    break_live: &HashSet<String>,
    continue_live: &HashSet<String>,
    stmt_live_after: &mut HashMap<NodeId, HashSet<String>>,
) -> HashSet<String> {
    match &stmt.kind {
        StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => live_after.clone(),
        StmtKind::Break => break_live.clone(),
        StmtKind::Continue => continue_live.clone(),
        StmtKind::Return(opt) => {
            let mut l = HashSet::new();
            opt.iter().for_each(|e| collect_reads_expr(e, &mut l));
            l
        }
        StmtKind::Raise(e, cause) => {
            let mut l = HashSet::new();
            e.iter().chain(cause).for_each(|e| collect_reads_expr(e, &mut l));
            l
        }
        StmtKind::Expr(e) => {
            let mut l = live_after.clone();
            collect_reads_expr(e, &mut l);
            l
        }
        StmtKind::Assert { cond, msg } => {
            let mut l = live_after.clone();
            collect_reads_expr(cond, &mut l);
            if let Some(m) = msg {
                collect_reads_expr(m, &mut l);
            }
            l
        }
        StmtKind::Delete(targets) => {
            let mut l = live_after.clone();
            for t in targets {
                collect_reads_expr(t, &mut l);
            }
            l
        }
        StmtKind::Assign { target, value, .. } => {
            let mut l = live_after.clone();
            match &target.kind {
                ExprKind::Name(n) => {
                    l.remove(n);
                }
                ExprKind::Tuple(elts) => {
                    for e in elts {
                        if let ExprKind::Name(n) = &e.kind {
                            l.remove(n);
                        } else {
                            collect_reads_expr(e, &mut l);
                        }
                    }
                }
                _ => {
                    // Attribute / index write reads and keeps the base alive.
                    collect_reads_expr(target, &mut l);
                }
            }
            collect_reads_expr(value, &mut l);
            l
        }
        StmtKind::AugAssign { target, value, .. } => {
            let mut l = live_after.clone();
            collect_reads_expr(target, &mut l);
            collect_reads_expr(value, &mut l);
            l
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            let mut out = if let Some(eb) = else_body {
                liveness_block(eb, live_after, break_live, continue_live, stmt_live_after)
            } else {
                live_after.clone()
            };
            for (cond, b) in branches.iter().rev() {
                let b_in =
                    liveness_block(b, live_after, break_live, continue_live, stmt_live_after);
                out.extend(b_in);
                collect_reads_expr(cond, &mut out);
            }
            out
        }
            StmtKind::Match { subject, arms } => {
                let mut out = HashSet::new();
                for arm in arms {
                    let mut a_in = liveness_block(
                        &arm.body,
                        live_after,
                        break_live,
                        continue_live,
                        stmt_live_after,
                    );
                    if let Some(g) = &arm.guard {
                        collect_reads_expr(g, &mut a_in);
                    }
                    let mut binds = HashSet::new();
                    collect_pat_binds_moves(&arm.pattern, &mut binds);
                    for b in binds {
                        a_in.remove(&b);
                    }
                    out.extend(a_in);
                }
                collect_reads_expr(subject, &mut out);
                out
            }
            StmtKind::With {
                ctx_expr,
                var,
                body,
            } => {
                let mut l = liveness_block(
                    body,
                    live_after,
                    break_live,
                    continue_live,
                    stmt_live_after,
                );
                if let Some((n, _, _)) = var {
                    l.remove(n);
                }
                collect_reads_expr(ctx_expr, &mut l);
                l
            }
        StmtKind::While { cond, body } => {
            let mut cond_reads = HashSet::new();
            collect_reads_expr(cond, &mut cond_reads);
            let mut header_live = live_after.clone();
            header_live.extend(cond_reads.iter().cloned());
            loop {
                let body_in =
                    liveness_block(body, &header_live, live_after, &header_live, stmt_live_after);
                let mut next_header = live_after.clone();
                next_header.extend(cond_reads.iter().cloned());
                next_header.extend(body_in);
                if next_header == header_live {
                    return header_live;
                }
                header_live = next_header;
            }
        }
        StmtKind::For { target, iter, body } => {
            let mut header_live = live_after.clone();
            loop {
                let mut body_in =
                    liveness_block(body, &header_live, live_after, &header_live, stmt_live_after);
                match target {
                    ForTarget::Name(n, _, _) => {
                        body_in.remove(n);
                    }
                    ForTarget::Tuple(items) => {
                        for (n, _, _) in items {
                            body_in.remove(n);
                        }
                    }
                }
                let mut next_header = live_after.clone();
                next_header.extend(body_in);
                if next_header == header_live {
                    collect_reads_expr(iter, &mut header_live);
                    return header_live;
                }
                header_live = next_header;
            }
        }
        StmtKind::Try { .. } => {
            // Variables referenced inside `try` are excluded from move candidates.
            let mut l = live_after.clone();
            collect_all_vars_in_stmt(stmt, &mut l);
            l
        }
    }
}

fn mark_block(
    stmts: &[Stmt],
    candidates: &HashSet<String>,
    stmt_live_after: &HashMap<NodeId, HashSet<String>>,
    typed: &Typed,
    moved: &mut HashSet<NodeId>,
) {
    for stmt in stmts {
        let empty = HashSet::new();
        let live_after = stmt_live_after.get(&stmt.id).unwrap_or(&empty);
        match &stmt.kind {
            StmtKind::Assign { target, value, .. } => {
                let mut counts: HashMap<String, usize> = HashMap::new();
                count_reads_expr(value, &mut counts);
                if !matches!(target.kind, ExprKind::Name(_) | ExprKind::Tuple(_)) {
                    count_reads_expr(target, &mut counts);
                }
                let mut mutated = HashSet::new();
                if let Some(r) = target_root_if_partial(typed, target) {
                    mutated.insert(r.to_string());
                }
                // `head = Node(v, head)` replaces the old value.
                let mut live_after = live_after.clone();
                if let ExprKind::Name(n) = &target.kind {
                    live_after.remove(n);
                }
                try_mark_owned_expr(value, candidates, &live_after, &counts, &mutated, typed, moved);
            }
            StmtKind::AugAssign { target, value, .. } => {
                let mut counts: HashMap<String, usize> = HashMap::new();
                count_reads_expr(target, &mut counts);
                count_reads_expr(value, &mut counts);
                let mut mutated = HashSet::new();
                if let Some(r) = typed.place_root(target) {
                    mutated.insert(r.to_string());
                }
                try_mark_owned_subexprs(
                    value, candidates, live_after, &counts, &mutated, typed, moved,
                );
            }
            StmtKind::Return(Some(e)) => {
                let mut counts: HashMap<String, usize> = HashMap::new();
                count_reads_expr(e, &mut counts);
                let mutated = HashSet::new();
                let empty_after = HashSet::new();
                try_mark_owned_expr(e, candidates, &empty_after, &counts, &mutated, typed, moved);
            }
            StmtKind::Expr(e) => {
                let mut counts: HashMap<String, usize> = HashMap::new();
                count_reads_expr(e, &mut counts);
                let mut mutated = HashSet::new();
                collect_mutated_in_expr(e, typed, &mut mutated);
                try_mark_owned_subexprs(
                    e, candidates, live_after, &counts, &mutated, typed, moved,
                );
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (_, b) in branches {
                    mark_block(b, candidates, stmt_live_after, typed, moved);
                }
                if let Some(eb) = else_body {
                    mark_block(eb, candidates, stmt_live_after, typed, moved);
                }
            }
            StmtKind::While { body, .. } => {
                mark_block(body, candidates, stmt_live_after, typed, moved);
            }
            StmtKind::Match { arms, .. } => {
                for arm in arms {
                    mark_block(&arm.body, candidates, stmt_live_after, typed, moved);
                }
            }
            StmtKind::For { iter, body, .. } => {
                if matches!(typed.node_types.get(&iter.id), Some(Type::List(_))) {
                    let mut counts: HashMap<String, usize> = HashMap::new();
                    count_reads_expr(iter, &mut counts);
                    let empty_mut = HashSet::new();
                    let mut live = live_after.clone();
                    for s in body {
                        collect_all_vars_in_stmt(s, &mut live);
                    }
                    try_mark_owned_expr(
                        iter, candidates, &live, &counts, &empty_mut, typed, moved,
                    );
                }
                mark_block(body, candidates, stmt_live_after, typed, moved);
            }
            StmtKind::Try { .. }
            | StmtKind::With { .. }
            | StmtKind::Delete(_)
            | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..)
            | StmtKind::Break
            | StmtKind::Continue
            | StmtKind::Return(None)
            | StmtKind::Raise(..)
            | StmtKind::Assert { .. } => {}
        }
    }
}

fn can_move(
    name: &str,
    node_id: NodeId,
    candidates: &HashSet<String>,
    live_after: &HashSet<String>,
    counts: &HashMap<String, usize>,
    mutated: &HashSet<String>,
    typed: &Typed,
) -> bool {
    candidates.contains(name)
        && !live_after.contains(name)
        && !mutated.contains(name)
        && !typed.is_specific(&node_id)
        && counts.get(name).copied().unwrap_or(0) == 1
}

/// Mark `expr` directly if it is a movable `Name`, or recurse into direct owned subexpressions.
fn try_mark_owned_expr(
    expr: &Expr,
    candidates: &HashSet<String>,
    live_after: &HashSet<String>,
    counts: &HashMap<String, usize>,
    mutated: &HashSet<String>,
    typed: &Typed,
    moved: &mut HashSet<NodeId>,
) {
    match &expr.kind {
        ExprKind::Name(n) => {
            if can_move(n, expr.id, candidates, live_after, counts, mutated, typed) {
                moved.insert(expr.id);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for e in es {
                try_mark_owned_expr(e, candidates, live_after, counts, mutated, typed, moved);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                try_mark_owned_expr(k, candidates, live_after, counts, mutated, typed, moved);
                try_mark_owned_expr(v, candidates, live_after, counts, mutated, typed, moved);
            }
        }
        _ => {
            try_mark_owned_subexprs(expr, candidates, live_after, counts, mutated, typed, moved);
        }
    }
}

/// Recurse into `expr` looking for call arguments that take owned values.
fn try_mark_owned_subexprs(
    expr: &Expr,
    candidates: &HashSet<String>,
    live_after: &HashSet<String>,
    counts: &HashMap<String, usize>,
    mutated: &HashSet<String>,
    typed: &Typed,
    moved: &mut HashSet<NodeId>,
) {
    match &expr.kind {
        ExprKind::Call { callee, args } => {
            let Some(cinfo) = typed.call_info.get(&expr.id) else {
                return;
            };
            match &cinfo.kind {
                CallKind::UserFn(fname) => {
                    if let Some(sig) = typed.func_sigs.get(fname) {
                        for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                            if let Some(ai) = opt_ai {
                                let mode = sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                                if mode == ParamMode::Owned {
                                    try_mark_owned_expr(
                                        &args[*ai].value,
                                        candidates,
                                        live_after,
                                        counts,
                                        mutated,
                                        typed,
                                        moved,
                                    );
                                }
                            }
                        }
                    }
                }
                CallKind::ClassInit(cname) => {
                    let key = format!("{}::__init__", cname);
                    if let Some(sig) = typed.func_sigs.get(&key) {
                        for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                            if let Some(ai) = opt_ai {
                                let mode = sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                                if mode == ParamMode::Owned {
                                    try_mark_owned_expr(
                                        &args[*ai].value,
                                        candidates,
                                        live_after,
                                        counts,
                                        mutated,
                                        typed,
                                        moved,
                                    );
                                }
                            }
                        }
                    }
                }
                CallKind::ClassFieldInit(_)
                | CallKind::ExternFn { .. }
                | CallKind::EnumVariant { .. }
                | CallKind::CallableValue => {
                    for a in args {
                        try_mark_owned_expr(
                            &a.value, candidates, live_after, counts, mutated, typed, moved,
                        );
                    }
                }
                CallKind::ClassMethod { class_name, method } => {
                    let key = format!("{}::{}", class_name, method);
                    if let Some(sig) = typed.func_sigs.get(&key) {
                        for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                            if let Some(ai) = opt_ai {
                                let mode = sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                                if mode == ParamMode::Owned {
                                    try_mark_owned_expr(
                                        &args[*ai].value,
                                        candidates,
                                        live_after,
                                        counts,
                                        mutated,
                                        typed,
                                        moved,
                                    );
                                }
                            }
                        }
                    }
                    let _ = callee;
                }
                CallKind::EnumMethod { enum_name, method } => {
                    let key = format!("{}::{}", enum_name, method);
                    if let Some(sig) = typed.func_sigs.get(&key) {
                        for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                            if let Some(ai) = opt_ai {
                                let mode =
                                    sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                                if mode == ParamMode::Owned {
                                    try_mark_owned_expr(
                                        &args[*ai].value,
                                        candidates,
                                        live_after,
                                        counts,
                                        mutated,
                                        typed,
                                        moved,
                                    );
                                }
                            }
                        }
                    }
                    let _ = callee;
                }
                CallKind::ProtocolMethod { protocol, method } => {
                    if let Some(pinfo) = typed.protocols.get(protocol) {
                        if let Some(pm) = pinfo.methods.iter().find(|m| m.name == *method) {
                            for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                                if let Some(ai) = opt_ai {
                                    let mode =
                                        pm.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                                    if mode == ParamMode::Owned {
                                        try_mark_owned_expr(
                                            &args[*ai].value,
                                            candidates,
                                            live_after,
                                            counts,
                                            mutated,
                                            typed,
                                            moved,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                CallKind::BuiltinMethod { method } => {
                    if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                        let is_list = matches!(typed.node_types.get(&recv.id), Some(Type::List(_)));
                        let is_dict =
                            matches!(typed.node_types.get(&recv.id), Some(Type::Dict(_, _)));
                        if (is_list && matches!(method.as_str(), "append" | "insert" | "extend"))
                            || (is_dict && method == "pop")
                        {
                            let arg_idx = if method == "insert" { 1 } else { 0 };
                            if let Some(a) = args.get(arg_idx) {
                                try_mark_owned_expr(
                                    &a.value, candidates, live_after, counts, mutated, typed, moved,
                                );
                            }
                        }
                    }
                }
                CallKind::Builtin(_)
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
        }
        ExprKind::Binary {
            op: BinOp::Add,
            left,
            right,
        } if matches!(typed.node_types.get(&left.id), Some(Type::List(_)))
            && matches!(typed.node_types.get(&right.id), Some(Type::List(_))) =>
        {
            try_mark_owned_expr(left, candidates, live_after, counts, mutated, typed, moved);
            try_mark_owned_expr(right, candidates, live_after, counts, mutated, typed, moved);
        }
        _ => {}
    }
}

fn collect_mutated_in_expr(expr: &Expr, typed: &Typed, out: &mut HashSet<String>) {
    if let ExprKind::Call { callee, args } = &expr.kind {
        if let Some(cinfo) = typed.call_info.get(&expr.id) {
            match &cinfo.kind {
                CallKind::UserFn(fname) => {
                    if let Some(sig) = typed.func_sigs.get(fname) {
                        for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                            if let Some(ai) = opt_ai {
                                if sig.param_modes.get(pi) == Some(&ParamMode::BorrowMut) {
                                    if let Some(r) = typed.place_root(&args[*ai].value) {
                                        out.insert(r.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
                CallKind::ClassMethod { class_name, method } => {
                    if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                        let key = format!("{}::{}", class_name, method);
                        if let Some(sig) = typed.func_sigs.get(&key) {
                            if sig.self_mut {
                                if let Some(r) = typed.place_root(recv) {
                                    out.insert(r.to_string());
                                }
                            }
                        }
                    }
                }
                CallKind::ProtocolMethod { protocol, method } => {
                    if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                        if let Some(pinfo) = typed.protocols.get(protocol) {
                            if let Some(pm) = pinfo.methods.iter().find(|m| m.name == *method) {
                                if pm.self_mut {
                                    if let Some(r) = typed.place_root(recv) {
                                        out.insert(r.to_string());
                                    }
                                }
                            }
                        }
                    }
                }
                CallKind::BuiltinMethod { method } => {
                    if let ExprKind::Attr { value: recv, .. } = &callee.kind {
                        let is_list = matches!(typed.node_types.get(&recv.id), Some(Type::List(_)));
                        let is_dict =
                            matches!(typed.node_types.get(&recv.id), Some(Type::Dict(_, _)));
                        if crate::check::builtins::is_mutating_builtin_method(
                            is_list, is_dict, method,
                        ) {
                            if let Some(r) = typed.place_root(recv) {
                                out.insert(r.to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn target_root_if_partial<'e>(typed: &Typed, expr: &'e Expr) -> Option<&'e str> {
    match &expr.kind {
        ExprKind::Attr { .. } | ExprKind::Index { .. } => typed.place_root(expr),
        _ => None,
    }
}

fn collect_reads_expr(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => {
            collect_reads_expr(expr, out);
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = HashSet::new();
            collect_reads_expr(body, &mut inner);
            for p in params {
                inner.remove(&p.name);
            }
            out.extend(inner);
        }
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            collect_reads_expr(left, out);
            collect_reads_expr(right, out);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                collect_reads_expr(e, out);
            }
        }
        ExprKind::Compare { left, ops } => {
            collect_reads_expr(left, out);
            for (_, r) in ops {
                collect_reads_expr(r, out);
            }
        }
        ExprKind::Call { callee, args } => {
            collect_reads_expr(callee, out);
            for a in args {
                collect_reads_expr(&a.value, out);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            collect_reads_expr(value, out);
            if let Some(s) = start {
                collect_reads_expr(s, out);
            }
            if let Some(s) = stop {
                collect_reads_expr(s, out);
            }
            if let Some(s) = step {
                collect_reads_expr(s, out);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                collect_reads_expr(x, out);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                collect_reads_expr(k, out);
                collect_reads_expr(v, out);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    collect_reads_expr(expr, out);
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
            collect_reads_expr(iter, out);
            let mut inner = HashSet::new();
            if let Some(c) = cond {
                collect_reads_expr(c, &mut inner);
            }
            collect_reads_expr(elt, &mut inner);
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.remove(n);
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.remove(n);
                    }
                }
            }
            out.extend(inner);
        }
        _ => {}
    }
}

fn count_reads_expr(e: &Expr, counts: &mut HashMap<String, usize>) {
    match &e.kind {
        ExprKind::Name(n) => {
            *counts.entry(n.clone()).or_insert(0) += 1;
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => {
            count_reads_expr(expr, counts);
        }
        ExprKind::Lambda { params, body } => {
            let mut inner: HashMap<String, usize> = HashMap::new();
            count_reads_expr(body, &mut inner);
            for p in params {
                inner.remove(&p.name);
            }
            for (k, v) in inner {
                *counts.entry(k).or_insert(0) += v;
            }
        }
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            count_reads_expr(left, counts);
            count_reads_expr(right, counts);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                count_reads_expr(e, counts);
            }
        }
        ExprKind::Compare { left, ops } => {
            count_reads_expr(left, counts);
            for (_, r) in ops {
                count_reads_expr(r, counts);
            }
        }
        ExprKind::Call { callee, args } => {
            count_reads_expr(callee, counts);
            for a in args {
                count_reads_expr(&a.value, counts);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            count_reads_expr(value, counts);
            if let Some(s) = start {
                count_reads_expr(s, counts);
            }
            if let Some(s) = stop {
                count_reads_expr(s, counts);
            }
            if let Some(s) = step {
                count_reads_expr(s, counts);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                count_reads_expr(x, counts);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                count_reads_expr(k, counts);
                count_reads_expr(v, counts);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    count_reads_expr(expr, counts);
                }
            }
        }
        ExprKind::SetComp {
            elt, iter, cond, ..
        }
        | ExprKind::DictComp {
            elt, iter, cond, ..
        }
        | ExprKind::Generator {
            elt, iter, cond, ..
        }
        | ExprKind::ListComp {
            elt,
            iter,
            cond,
            ..
        } => {
            count_reads_expr(iter, counts);
            if let Some(c) = cond {
                count_reads_expr(c, counts);
            }
            count_reads_expr(elt, counts);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn elides_clone_on_last_use_and_loop_temp() {
        let src = "\
def make() -> list[int]:
    xs = [1, 2, 3]
    ys = xs
    return ys

def build() -> list[str]:
    out: list[str] = []
    for i in range(3):
        s = f\"item {i}\"
        out.append(s)
    return out
";
        let rust = crate::compile_to_rust(src, "test.rat").unwrap();
        assert!(!rust.contains("(xs).clone()"), "unexpected clone of xs:\n{}", rust);
        assert!(!rust.contains("(ys).clone()"), "unexpected clone of ys:\n{}", rust);
        assert!(!rust.contains("(s).clone()"), "unexpected clone of s:\n{}", rust);
    }
}
