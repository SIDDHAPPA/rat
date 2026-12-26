use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use std::collections::HashSet;

#[derive(Clone)]
struct Flow {
    assigned: HashSet<String>,
    reachable: bool,
}

pub fn check_definite_assignment(
    body: &[Stmt],
    initial: HashSet<String>,
    diags: &mut Vec<Diagnostic>,
) {
    let mut flow = Flow {
        assigned: initial,
        reachable: true,
    };
    let mut if_assigned = HashSet::new();
    for stmt in body {
        flow = check_stmt(stmt, flow, &mut if_assigned, diags, &mut false);
    }
}

fn check_stmt(
    stmt: &Stmt,
    mut flow: Flow,
    if_only: &mut HashSet<String>,
    diags: &mut Vec<Diagnostic>,
    saw_break: &mut bool,
) -> Flow {
    if !flow.reachable {
        return flow;
    }
    match &stmt.kind {
        StmtKind::Assign { target, value, .. } => {
            check_expr(value, &flow.assigned, if_only, diags);
            check_target_reads(target, &flow.assigned, if_only, diags);
            collect_assigned_names(target, &mut flow.assigned);
            flow
        }
        StmtKind::AugAssign { target, value, .. } => {
            check_expr(value, &flow.assigned, if_only, diags);
            check_expr(target, &flow.assigned, if_only, diags);
            flow
        }
        StmtKind::Expr(e) => {
            check_expr(e, &flow.assigned, if_only, diags);
            flow
        }
        StmtKind::Return(opt) => {
            if let Some(e) = opt {
                check_expr(e, &flow.assigned, if_only, diags);
            }
            flow.reachable = false;
            flow
        }
        StmtKind::Raise(opt) => {
            if let Some(e) = opt {
                match &e.kind {
                    ExprKind::Call { args, .. } => {
                        for a in args {
                            check_expr(&a.value, &flow.assigned, if_only, diags);
                        }
                    }
                    _ => {}
                }
            }
            flow.reachable = false;
            flow
        }
        StmtKind::Assert { cond, msg } => {
            check_expr(cond, &flow.assigned, if_only, diags);
            if let Some(m) = msg {
                check_expr(m, &flow.assigned, if_only, diags);
            }
            flow
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                check_expr(t, &flow.assigned, if_only, diags);
            }
            flow
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            check_expr(ctx_expr, &flow.assigned, if_only, diags);
            if let Some((n, _, _)) = var {
                flow.assigned.insert(n.clone());
            }
            for s in body {
                flow = check_stmt(s, flow, if_only, diags, saw_break);
            }
            flow
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            let pre = flow.clone();
            let mut try_flow = pre.clone();
            for s in body {
                try_flow = check_stmt(s, try_flow, if_only, diags, saw_break);
            }
            if let Some(eb) = else_body {
                for s in eb {
                    try_flow = check_stmt(s, try_flow, if_only, diags, saw_break);
                }
            }
            let mut flows = vec![try_flow];
            for h in handlers {
                let mut hf = pre.clone();
                if let Some((n, _, _)) = &h.name {
                    hf.assigned.insert(n.clone());
                }
                for s in &h.body {
                    hf = check_stmt(s, hf, if_only, diags, saw_break);
                }
                flows.push(hf);
            }
            let live: Vec<&Flow> = flows.iter().filter(|f| f.reachable).collect();
            let mut after = if live.is_empty() {
                Flow {
                    assigned: pre.assigned.clone(),
                    reachable: false,
                }
            } else {
                let mut inter = live[0].assigned.clone();
                for lf in &live[1..] {
                    inter.retain(|x| lf.assigned.contains(x));
                }
                Flow {
                    assigned: inter,
                    reachable: true,
                }
            };
            if let Some(fb) = finally_body {
                let mut ff = pre.clone();
                for s in fb {
                    ff = check_stmt(s, ff, if_only, diags, saw_break);
                }
                for n in ff.assigned {
                    after.assigned.insert(n);
                }
            }
            after
        }
        StmtKind::Match { subject, arms } => {
            check_expr(subject, &flow.assigned, if_only, diags);
            let pre = flow.clone();
            let mut arm_flows = Vec::new();
            for arm in arms {
                let mut af = pre.clone();
                collect_pattern_binds(&arm.pattern, &mut af.assigned);
                if let Some(g) = &arm.guard {
                    check_expr(g, &af.assigned, if_only, diags);
                }
                for s in &arm.body {
                    af = check_stmt(s, af, if_only, diags, saw_break);
                }
                arm_flows.push(af);
            }
            let live: Vec<&Flow> = arm_flows.iter().filter(|f| f.reachable).collect();
            if live.is_empty() {
                Flow {
                    assigned: pre.assigned,
                    reachable: false,
                }
            } else {
                let mut inter = live[0].assigned.clone();
                for lf in &live[1..] {
                    inter.retain(|x| lf.assigned.contains(x));
                }
                Flow {
                    assigned: inter,
                    reachable: true,
                }
            }
        }
        StmtKind::Break => {
            *saw_break = true;
            flow.reachable = false;
            flow
        }
        StmtKind::Continue => {
            flow.reachable = false;
            flow
        }
        StmtKind::Pass => flow,
        StmtKind::If {
            branches,
            else_body,
        } => {
            // Special case: `if __name__ == "__main__":` is always true.
            if branches.len() == 1 && else_body.is_none() && is_name_main_guard(&branches[0].0) {
                for s in &branches[0].1 {
                    flow = check_stmt(s, flow, if_only, diags, saw_break);
                }
                return flow;
            }

            let mut pre = flow.clone();
            let mut branch_flows = Vec::new();
            let mut union_assigned = HashSet::new();

            for (cond, b) in branches {
                check_expr(cond, &pre.assigned, if_only, diags);
                let mut bf = pre.clone();
                for s in b {
                    bf = check_stmt(s, bf, if_only, diags, saw_break);
                }
                for n in &bf.assigned {
                    if !pre.assigned.contains(n) {
                        union_assigned.insert(n.clone());
                    }
                }
                branch_flows.push(bf);
                // Subsequent elif/else branches run with pre-state
                let _ = &mut pre;
            }

            let else_flow = if let Some(eb) = else_body {
                let mut ef = pre.clone();
                for s in eb {
                    ef = check_stmt(s, ef, if_only, diags, saw_break);
                }
                for n in &ef.assigned {
                    if !pre.assigned.contains(n) {
                        union_assigned.insert(n.clone());
                    }
                }
                ef
            } else {
                pre.clone()
            };
            branch_flows.push(else_flow);

            let live: Vec<&Flow> = branch_flows.iter().filter(|f| f.reachable).collect();
            if live.is_empty() {
                return Flow {
                    assigned: flow.assigned,
                    reachable: false,
                };
            }
            let mut inter = live[0].assigned.clone();
            for lf in &live[1..] {
                inter.retain(|x| lf.assigned.contains(x));
            }
            for n in union_assigned {
                if !inter.contains(&n) {
                    if_only.insert(n);
                }
            }
            Flow {
                assigned: inter,
                reachable: true,
            }
        }
        StmtKind::While { cond, body } => {
            check_expr(cond, &flow.assigned, if_only, diags);
            let is_while_true = matches!(cond.kind, ExprKind::Bool(true));
            let mut body_flow = flow.clone();
            let mut body_saw_break = false;
            for s in body {
                body_flow = check_stmt(s, body_flow, if_only, diags, &mut body_saw_break);
            }
            for n in &body_flow.assigned {
                if !flow.assigned.contains(n) {
                    if_only.insert(n.clone());
                }
            }
            if is_while_true && !body_saw_break {
                flow.reachable = false;
            }
            flow
        }
        StmtKind::For { target, iter, body } => {
            check_expr(iter, &flow.assigned, if_only, diags);
            let mut body_flow = flow.clone();
            match target {
                ForTarget::Name(n, _, _) => {
                    body_flow.assigned.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        body_flow.assigned.insert(n.clone());
                    }
                }
            }
            let mut body_saw_break = false;
            for s in body {
                body_flow = check_stmt(s, body_flow, if_only, diags, &mut body_saw_break);
            }
            // Loop body doesn't guarantee assignment after loop.
            flow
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
    if_only: &HashSet<String>,
    diags: &mut Vec<Diagnostic>,
) {
    match &target.kind {
        ExprKind::Attr { value, .. } => check_expr(value, assigned, if_only, diags),
        ExprKind::Index { value, index } => {
            check_expr(value, assigned, if_only, diags);
            check_expr(index, assigned, if_only, diags);
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                check_target_reads(e, assigned, if_only, diags);
            }
        }
        _ => {}
    }
}

fn check_expr(
    expr: &Expr,
    assigned: &HashSet<String>,
    if_only: &HashSet<String>,
    diags: &mut Vec<Diagnostic>,
) {
    match &expr.kind {
        ExprKind::Name(n) => {
            if !assigned.contains(n) {
                if if_only.contains(n) {
                    diags.push(Diagnostic::new(
                        format!("`{}` might not be set here (it's only assigned inside an `if`)", n),
                        expr.span,
                    ));
                }
            }
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Await(inner) => {
            check_expr(inner, assigned, if_only, diags)
        }
        ExprKind::Binary { left, right, .. } => {
            check_expr(left, assigned, if_only, diags);
            check_expr(right, assigned, if_only, diags);
        }
        ExprKind::Compare { left, ops } => {
            check_expr(left, assigned, if_only, diags);
            for (_, r) in ops {
                check_expr(r, assigned, if_only, diags);
            }
        }
        ExprKind::Call { callee, args } => {
            // Skip bare callee name if it's a function/builtin/class (not in if_only).
            if let ExprKind::Name(n) = &callee.kind {
                if if_only.contains(n) && !assigned.contains(n) {
                    report_maybe_unset(n, callee.span, diags);
                }
            } else {
                check_expr(callee, assigned, if_only, diags);
            }
            for a in args {
                check_expr(&a.value, assigned, if_only, diags);
            }
        }
        ExprKind::Attr { value, .. } => {
            if let ExprKind::Name(n) = &value.kind {
                if if_only.contains(n) && !assigned.contains(n) {
                    report_maybe_unset(n, value.span, diags);
                }
            } else {
                check_expr(value, assigned, if_only, diags);
            }
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = assigned.clone();
            for p in params {
                inner.insert(p.name.clone());
            }
            check_expr(body, &inner, if_only, diags);
        }
        ExprKind::Index { value, index } => {
            check_expr(value, assigned, if_only, diags);
            check_expr(index, assigned, if_only, diags);
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            check_expr(value, assigned, if_only, diags);
            if let Some(s) = start {
                check_expr(s, assigned, if_only, diags);
            }
            if let Some(s) = stop {
                check_expr(s, assigned, if_only, diags);
            }
            if let Some(s) = step {
                check_expr(s, assigned, if_only, diags);
            }
        }
        ExprKind::List(elts) | ExprKind::Set(elts) | ExprKind::Tuple(elts) => {
            for e in elts {
                check_expr(e, assigned, if_only, diags);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                check_expr(k, assigned, if_only, diags);
                check_expr(v, assigned, if_only, diags);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    check_expr(expr, assigned, if_only, diags);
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
        } => {
            check_expr(iter, assigned, if_only, diags);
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
                check_expr(c, &inner, if_only, diags);
            }
            check_expr(elt, &inner, if_only, diags);
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None => {}
    }
}

fn report_maybe_unset(name: &str, span: Span, diags: &mut Vec<Diagnostic>) {
    diags.push(Diagnostic::new(
        format!(
            "`{}` might not be set here (it's only assigned inside an `if`)",
            name
        ),
        span,
    ));
}
