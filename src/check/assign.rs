use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::parser::is_loop_else;
use std::collections::{HashMap, HashSet};

/// Where a variable got a value that not every path to here gives it.
type Maybe = HashMap<String, &'static str>;
type Names = HashSet<String>;

/// The place of a variable that has only a type so far: `x: int`.
const DECLARED: &str = "";
/// The place of a variable after `del x`.
const DELETED: &str = "del";

#[derive(Clone)]
struct Flow {
    assigned: Names,
    reachable: bool,
}

impl Flow {
    /// The state after paths that come together: only what every one of them assigned.
    fn join(flows: Vec<Flow>, otherwise: Names) -> Flow {
        let mut live = flows.into_iter().filter(|f| f.reachable);
        let Some(mut out) = live.next() else {
            return Flow { assigned: otherwise, reachable: false };
        };
        for f in live {
            out.assigned.retain(|n| f.assigned.contains(n));
        }
        out
    }
}

/// The states at each `break` and `continue` of the innermost loop.
#[derive(Default)]
struct Jumps {
    breaks: Vec<Flow>,
    continues: Vec<Flow>,
    /// How the last loop directly in this block ended: by itself, and at each `break`.
    last_loop: Option<(Flow, Vec<Flow>)>,
}

/// Reports variables that might be read before they are set. Returns whether the end of `body`
/// can be reached.
pub fn check_definite_assignment(
    body: &[Stmt],
    initial: HashSet<String>,
    diags: &mut Vec<Diagnostic>,
) -> bool {
    let flow = Flow { assigned: initial, reachable: true };
    check_block(body, flow, &mut Maybe::new(), diags, &mut Jumps::default()).reachable
}

fn check_block(
    body: &[Stmt],
    mut flow: Flow,
    maybe: &mut Maybe,
    diags: &mut Vec<Diagnostic>,
    jumps: &mut Jumps,
) -> Flow {
    for s in body {
        flow = check_stmt(s, flow, maybe, diags, jumps);
    }
    flow
}

/// Notes the names assigned somewhere in `stmts` that aren't set in `after`.
fn note_maybe(stmts: &[Stmt], after: &Names, place: &'static str, maybe: &mut Maybe) {
    let mut names = Names::new();
    collect_block_names(stmts, &mut names);
    note_names(names, after, place, maybe);
}

fn note_names(names: Names, after: &Names, place: &'static str, maybe: &mut Maybe) {
    for n in names {
        if !after.contains(&n) {
            let known = maybe.entry(n).or_insert(place);
            if *known == DECLARED {
                *known = place;
            }
        }
    }
}

/// Every name that `stmts` can assign.
fn collect_block_names(stmts: &[Stmt], out: &mut Names) {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { target, .. } => collect_assigned_names(target, out),
            StmtKind::With { var, body, .. } => {
                out.extend(var.iter().map(|(n, _, _)| n.clone()));
                collect_block_names(body, out);
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                collect_block_names(body, out);
                for h in handlers {
                    collect_block_names(&h.body, out);
                }
                collect_block_names(else_body.as_deref().unwrap_or_default(), out);
                collect_block_names(finally_body.as_deref().unwrap_or_default(), out);
            }
            StmtKind::Match { arms, .. } => {
                for a in arms {
                    collect_pattern_binds(&a.pattern, out);
                    collect_block_names(&a.body, out);
                }
            }
            StmtKind::If { branches, else_body } => {
                for (_, b) in branches {
                    collect_block_names(b, out);
                }
                collect_block_names(else_body.as_deref().unwrap_or_default(), out);
            }
            StmtKind::While { body, .. } => collect_block_names(body, out),
            StmtKind::For { target, body, .. } => {
                collect_for_target(target, out);
                collect_block_names(body, out);
            }
            _ => {}
        }
    }
}

/// The variables with a `del` in a block that may run again, or not to its end.
fn forget_deleted(stmts: &[Stmt], assigned: &mut Names, maybe: &mut Maybe) {
    for s in stmts {
        if let StmtKind::Delete(targets) = &s.kind {
            for t in targets {
                if let ExprKind::Name(n) = &t.kind {
                    if assigned.remove(n) {
                        maybe.insert(n.clone(), DELETED);
                    }
                }
            }
        }
        s.blocks().into_iter().for_each(|b| forget_deleted(b, assigned, maybe));
    }
}

fn collect_for_target(target: &ForTarget, out: &mut Names) {
    match target {
        ForTarget::Name(n, _, _) => {
            out.insert(n.clone());
        }
        ForTarget::Tuple(items) => out.extend(items.iter().map(|(n, _, _)| n.clone())),
    }
}

/// Does a loop over `iter` certainly run at least once?
fn is_never_empty(iter: &Expr) -> bool {
    match &iter.kind {
        ExprKind::List(xs) | ExprKind::Set(xs) => !xs.is_empty(),
        ExprKind::Dict(xs) => !xs.is_empty(),
        ExprKind::Str(s) => !s.is_empty(),
        ExprKind::Call { callee, args } => {
            let ExprKind::Name(f) = &callee.kind else {
                return false;
            };
            if matches!(f.as_str(), "enumerate" | "reversed" | "sorted" | "zip") {
                return !args.is_empty()
                    && args.iter().filter(|a| a.name.is_none()).all(|a| is_never_empty(&a.value));
            }
            let ints: Vec<i64> = args
                .iter()
                .filter_map(|a| match a.value.kind {
                    ExprKind::Int(n) => Some(n),
                    _ => None,
                })
                .collect();
            match ints[..] {
                _ if f != "range" || ints.len() != args.len() => false,
                [stop] => stop > 0,
                [start, stop] => start < stop,
                [start, stop, step] => step > 0 && start < stop,
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_sys_exit(e: &Expr) -> bool {
    let ExprKind::Call { callee, .. } = &e.kind else {
        return false;
    };
    matches!(&callee.kind, ExprKind::Attr { value, name }
        if name == "exit" && matches!(&value.kind, ExprKind::Name(m) if m == "sys"))
}

fn check_stmt(
    stmt: &Stmt,
    mut flow: Flow,
    maybe: &mut Maybe,
    diags: &mut Vec<Diagnostic>,
    jumps: &mut Jumps,
) -> Flow {
    if !flow.reachable {
        return flow;
    }
    match &stmt.kind {
        StmtKind::Assign { target, value, .. } => {
            check_expr(value, &flow.assigned, maybe, diags);
            check_target_reads(target, &flow.assigned, maybe, diags);
            collect_assigned_names(target, &mut flow.assigned);
            flow
        }
        StmtKind::AugAssign { target, value, .. } => {
            check_expr(target, &flow.assigned, maybe, diags);
            check_expr(value, &flow.assigned, maybe, diags);
            flow
        }
        StmtKind::Expr(e) => {
            check_expr(e, &flow.assigned, maybe, diags);
            flow.reachable = !is_sys_exit(e);
            flow
        }
        StmtKind::Return(opt) => {
            if let Some(e) = opt {
                check_expr(e, &flow.assigned, maybe, diags);
            }
            flow.reachable = false;
            flow
        }
        StmtKind::Raise(e, cause) => {
            for e in e.iter().chain(cause) {
                check_expr(e, &flow.assigned, maybe, diags);
            }
            flow.reachable = false;
            flow
        }
        StmtKind::Assert { cond, msg } => {
            check_expr(cond, &flow.assigned, maybe, diags);
            if let Some(m) = msg {
                check_expr(m, &flow.assigned, maybe, diags);
            }
            flow.reachable = !matches!(cond.kind, ExprKind::Bool(false));
            flow
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                check_expr(t, &flow.assigned, maybe, diags);
                if let ExprKind::Name(n) = &t.kind {
                    flow.assigned.remove(n);
                    maybe.insert(n.clone(), DELETED);
                }
            }
            flow
        }
        StmtKind::With { ctx_expr, var, body } => {
            check_expr(ctx_expr, &flow.assigned, maybe, diags);
            if let Some((n, _, _)) = var {
                flow.assigned.insert(n.clone());
            }
            check_block(body, flow, maybe, diags, jumps)
        }
        StmtKind::Try { body, handlers, else_body, finally_body } => {
            let mut pre = flow;
            let whole = pre.clone();
            // An error can come before or after a `del` in the block.
            forget_deleted(body, &mut pre.assigned, maybe);
            let mut done = check_block(body, whole, maybe, diags, jumps);
            note_maybe(body, &pre.assigned, "a `try`", maybe);
            if let Some(eb) = else_body {
                done = check_block(eb, done, maybe, diags, jumps);
                note_maybe(eb, &pre.assigned, "a `try`", maybe);
            }
            let mut flows = vec![done];
            for h in handlers {
                let mut hf = pre.clone();
                if let Some((n, _, _)) = &h.name {
                    hf.assigned.insert(n.clone());
                }
                flows.push(check_block(&h.body, hf, maybe, diags, jumps));
                note_maybe(&h.body, &pre.assigned, "an `except`", maybe);
            }
            let mut after = Flow::join(flows, pre.assigned.clone());
            if let Some(fb) = finally_body {
                let ff = check_block(fb, pre, maybe, diags, jumps);
                after.assigned.extend(ff.assigned);
                after.reachable &= ff.reachable;
            }
            after
        }
        StmtKind::Match { subject, arms } => {
            check_expr(subject, &flow.assigned, maybe, diags);
            let mut flows = Vec::new();
            for arm in arms {
                let mut af = flow.clone();
                collect_pattern_binds(&arm.pattern, &mut af.assigned);
                if let Some(g) = &arm.guard {
                    check_expr(g, &af.assigned, maybe, diags);
                }
                flows.push(check_block(&arm.body, af, maybe, diags, jumps));
            }
            let after = Flow::join(flows, flow.assigned);
            for arm in arms {
                let mut names = Names::new();
                collect_pattern_binds(&arm.pattern, &mut names);
                collect_block_names(&arm.body, &mut names);
                note_names(names, &after.assigned, "a `match`", maybe);
            }
            after
        }
        StmtKind::Break => {
            jumps.breaks.push(flow.clone());
            flow.reachable = false;
            flow
        }
        StmtKind::Continue => {
            jumps.continues.push(flow.clone());
            flow.reachable = false;
            flow
        }
        StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) => flow,
        StmtKind::Declare(name, ..) => {
            if !flow.assigned.contains(name) {
                maybe.entry(name.clone()).or_insert(DECLARED);
            }
            flow
        }
        StmtKind::If { branches, else_body } => {
            // Special case: `if __name__ == "__main__":` is always true.
            if branches.len() == 1 && else_body.is_none() && is_name_main_guard(&branches[0].0) {
                return check_block(&branches[0].1, flow, maybe, diags, jumps);
            }
            if is_loop_else(&branches[0].0) {
                if let Some((done, mut flows)) = jumps.last_loop.take() {
                    let body = &branches[0].1;
                    flows.push(check_block(body, done, maybe, diags, jumps));
                    let after = Flow::join(flows, flow.assigned);
                    note_maybe(body, &after.assigned, "a loop", maybe);
                    return after;
                }
            }
            let mut flows = Vec::new();
            for (cond, b) in branches {
                check_expr(cond, &flow.assigned, maybe, diags);
                flows.push(check_block(b, flow.clone(), maybe, diags, jumps));
            }
            let else_body = else_body.as_deref().unwrap_or_default();
            flows.push(check_block(else_body, flow.clone(), maybe, diags, jumps));
            let after = Flow::join(flows, flow.assigned);
            for (_, b) in branches {
                note_maybe(b, &after.assigned, "an `if`", maybe);
            }
            note_maybe(else_body, &after.assigned, "an `if`", maybe);
            after
        }
        StmtKind::While { cond, body } => {
            forget_deleted(body, &mut flow.assigned, maybe);
            check_expr(cond, &flow.assigned, maybe, diags);
            let mut inner = Jumps::default();
            check_block(body, flow.clone(), maybe, diags, &mut inner);
            let endless = matches!(cond.kind, ExprKind::Bool(true));
            let done = Flow { reachable: !endless, ..flow.clone() };
            jumps.last_loop = Some((done, inner.breaks.clone()));
            let after = if endless {
                Flow::join(inner.breaks, flow.assigned)
            } else {
                flow
            };
            note_maybe(body, &after.assigned, "a loop", maybe);
            after
        }
        StmtKind::For { target, iter, body } => {
            check_expr(iter, &flow.assigned, maybe, diags);
            forget_deleted(body, &mut flow.assigned, maybe);
            let mut start = flow.clone();
            collect_for_target(target, &mut start.assigned);
            let mut inner = Jumps::default();
            let end = check_block(body, start, maybe, diags, &mut inner);
            let mut done = flow.clone();
            let after = if is_never_empty(iter) {
                let mut ends = vec![end];
                ends.extend(inner.continues);
                done = Flow::join(ends.clone(), flow.assigned.clone());
                ends.extend(inner.breaks.clone());
                let returns = !ends.iter().any(|f| f.reachable);
                Flow { reachable: !returns, ..Flow::join(ends, flow.assigned) }
            } else {
                flow
            };
            jumps.last_loop = Some((done, inner.breaks));
            let mut names = Names::new();
            collect_for_target(target, &mut names);
            note_names(names, &after.assigned, "a loop", maybe);
            note_maybe(body, &after.assigned, "a loop", maybe);
            after
        }
    }
}

fn collect_pattern_binds(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                collect_pattern_binds(p, out);
            }
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            for (_, p) in args {
                collect_pattern_binds(p, out);
            }
        }
        _ => {}
    }
}

fn collect_assigned_names(target: &Expr, out: &mut HashSet<String>) {
    match &target.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                collect_assigned_names(e, out);
            }
        }
        _ => {}
    }
}

fn check_target_reads(
    target: &Expr,
    assigned: &HashSet<String>,
    maybe: &Maybe,
    diags: &mut Vec<Diagnostic>,
) {
    match &target.kind {
        ExprKind::Attr { value, .. } => check_expr(value, assigned, maybe, diags),
        ExprKind::Index { value, index } => {
            check_expr(value, assigned, maybe, diags);
            check_expr(index, assigned, maybe, diags);
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                check_target_reads(e, assigned, maybe, diags);
            }
        }
        _ => {}
    }
}

fn check_expr(
    expr: &Expr,
    assigned: &HashSet<String>,
    maybe: &Maybe,
    diags: &mut Vec<Diagnostic>,
) {
    match &expr.kind {
        ExprKind::Name(n) => {
            check_name(n, expr.span, assigned, maybe, diags);
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Await(inner) => {
            check_expr(inner, assigned, maybe, diags)
        }
        ExprKind::Binary { left, right, .. } => {
            check_expr(left, assigned, maybe, diags);
            check_expr(right, assigned, maybe, diags);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                check_expr(e, assigned, maybe, diags);
            }
        }
        ExprKind::Compare { left, ops } => {
            check_expr(left, assigned, maybe, diags);
            for (_, r) in ops {
                check_expr(r, assigned, maybe, diags);
            }
        }
        ExprKind::Call { callee, args } => {
            // Skip bare callee name if it's a function/builtin/class (not in maybe).
            if let ExprKind::Name(n) = &callee.kind {
                check_name(n, callee.span, assigned, maybe, diags);
            } else {
                check_expr(callee, assigned, maybe, diags);
            }
            for a in args {
                check_expr(&a.value, assigned, maybe, diags);
            }
        }
        ExprKind::Attr { value, .. } => {
            if let ExprKind::Name(n) = &value.kind {
                check_name(n, value.span, assigned, maybe, diags);
            } else {
                check_expr(value, assigned, maybe, diags);
            }
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = assigned.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            check_expr(body, &inner, maybe, diags);
        }
        ExprKind::Index { value, index } => {
            check_expr(value, assigned, maybe, diags);
            check_expr(index, assigned, maybe, diags);
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            check_expr(value, assigned, maybe, diags);
            if let Some(s) = start {
                check_expr(s, assigned, maybe, diags);
            }
            if let Some(s) = stop {
                check_expr(s, assigned, maybe, diags);
            }
            if let Some(s) = step {
                check_expr(s, assigned, maybe, diags);
            }
        }
        ExprKind::List(elts) | ExprKind::Set(elts) | ExprKind::Tuple(elts) => {
            for e in elts {
                check_expr(e, assigned, maybe, diags);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                check_expr(k, assigned, maybe, diags);
                check_expr(v, assigned, maybe, diags);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    check_expr(expr, assigned, maybe, diags);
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
            check_expr(iter, assigned, maybe, diags);
            let mut inner = assigned.clone();
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.insert(n.clone());
                    }
                }
            }
            if let Some(c) = cond {
                check_expr(c, &inner, maybe, diags);
            }
            check_expr(elt, &inner, maybe, diags);
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_) | ExprKind::Bytes(_)
        | ExprKind::Bool(_)
        | ExprKind::None => {}
    }
}

fn check_name(
    name: &str,
    span: Span,
    assigned: &HashSet<String>,
    maybe: &Maybe,
    diags: &mut Vec<Diagnostic>,
) {
    // Functions can set a shared variable too.
    if assigned.contains(name) || crate::scope::is_global(name) {
        return;
    }
    if let Some(place) = maybe.get(name) {
        let message = match *place {
            DECLARED => format!("`{}` has a type, but no value yet", name),
            DELETED => format!("`{}` might be deleted here", name),
            _ => format!("`{}` might not be set here (it's only assigned inside {})", name, place),
        };
        diags.push(
            Diagnostic::new(message, span)
            .with_help(format!("give `{}` a value before that", name)),
        );
    }
}
