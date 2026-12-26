//! Puts the method calls that operators stand for into the program.
//!
//! Type checking finds out that `a + b` means `a.__add__(b)`. The passes after it see the call,
//! so they treat operators exactly like any other method.

use crate::ast::*;
use crate::check::Typed;

pub fn apply_operators(program: &mut Program, typed: &Typed) {
    if typed.operator_calls.is_empty() && typed.operator_stmts.is_empty() {
        return;
    }
    let func = |f: &mut FnDef| {
        for d in f.params.iter_mut().filter_map(|p| p.default.as_mut()) {
            expr(d, typed);
        }
        block(&mut f.body, typed);
    };
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => func(f),
            TopItem::Class(c) => {
                for d in c.fields.iter_mut().filter_map(|f| f.default.as_mut()) {
                    expr(d, typed);
                }
                c.methods.iter_mut().for_each(func);
            }
            TopItem::Enum(e) => e.methods.iter_mut().for_each(func),
            TopItem::Stmt(s) => stmt(s, typed),
            _ => {}
        }
    }
}

fn block(stmts: &mut [Stmt], typed: &Typed) {
    stmts.iter_mut().for_each(|s| stmt(s, typed));
}

fn stmt(s: &mut Stmt, typed: &Typed) {
    if let Some(new) = typed.operator_stmts.get(&s.id) {
        *s = new.clone();
    }
    match &mut s.kind {
        StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
            expr(target, typed);
            expr(value, typed);
        }
        StmtKind::Expr(e) => expr(e, typed),
        StmtKind::Return(e) => e.iter_mut().for_each(|e| expr(e, typed)),
        StmtKind::Raise(e, cause) => e.iter_mut().chain(cause).for_each(|e| expr(e, typed)),
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (c, b) in branches {
                expr(c, typed);
                block(b, typed);
            }
            else_body.iter_mut().for_each(|b| block(b, typed));
        }
        StmtKind::While { cond, body } => {
            expr(cond, typed);
            block(body, typed);
        }
        StmtKind::For { iter, body, .. } => {
            expr(iter, typed);
            block(body, typed);
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            block(body, typed);
            handlers.iter_mut().for_each(|h| block(&mut h.body, typed));
            else_body.iter_mut().for_each(|b| block(b, typed));
            finally_body.iter_mut().for_each(|b| block(b, typed));
        }
        StmtKind::Match { subject, arms } => {
            expr(subject, typed);
            for a in arms {
                a.guard.iter_mut().for_each(|g| expr(g, typed));
                block(&mut a.body, typed);
            }
        }
        StmtKind::With { ctx_expr, body, .. } => {
            expr(ctx_expr, typed);
            block(body, typed);
        }
        StmtKind::Assert { cond, msg } => {
            expr(cond, typed);
            msg.iter_mut().for_each(|m| expr(m, typed));
        }
        StmtKind::Delete(targets) => targets.iter_mut().for_each(|t| expr(t, typed)),
        StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) => {}
    }
}

fn expr(e: &mut Expr, typed: &Typed) {
    // The call has the id of the operator that it replaces.
    if let Some(call) = typed.operator_calls.get(&e.id) {
        *e = call.clone();
    }
    e.children_mut().into_iter().for_each(|c| expr(c, typed));
}
