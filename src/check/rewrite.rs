//! Puts the method calls that operators stand for into the program.
//!
//! Type checking finds out that `a + b` means `a.__add__(b)`. The passes after it see the call,
//! so they treat operators exactly like any other method.

use crate::ast::*;
use crate::check::{calls, AttrKind, CallKind, ParamInfo, Typed};
use crate::defaults::default_read;
use crate::types::Type;
use std::collections::HashMap;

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
            _ => {}
        }
    }
    if !typed.stmts_before.is_empty() {
        let items = std::mem::take(&mut program.items);
        program.items = items
            .into_iter()
            .flat_map(|item| {
                let before = match &item {
                    TopItem::Stmt(s) => typed.stmts_before.get(&s.id).cloned().unwrap_or_default(),
                    _ => Vec::new(),
                };
                before.into_iter().map(TopItem::Stmt).chain([item])
            })
            .collect();
    }
    for item in &mut program.items {
        if let TopItem::Stmt(s) = item {
            stmt(s, typed);
        }
    }
}

fn block(stmts: &mut Vec<Stmt>, typed: &Typed) {
    if stmts.iter().any(|s| typed.stmts_before.contains_key(&s.id)) {
        let all = std::mem::take(stmts).into_iter();
        *stmts = all
            .flat_map(|s| typed.stmts_before.get(&s.id).cloned().unwrap_or_default().into_iter().chain([s]))
            .collect();
    }
    stmts.iter_mut().for_each(|s| stmt(s, typed));
}

fn stmt(s: &mut Stmt, typed: &Typed) {
    while let Some(new) = typed.operator_stmts.get(&s.id) {
        let is_last = new.id == s.id;
        *s = new.clone();
        if is_last {
            break;
        }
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
        StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
    }
}

fn expr(e: &mut Expr, typed: &Typed) {
    // The new one can have the id of the one that it replaces, or be replaced itself.
    while let Some(new) = typed.operator_calls.get(&e.id) {
        let is_last = new.id == e.id;
        *e = new.clone();
        if is_last {
            break;
        }
    }
    e.children_mut().into_iter().for_each(|c| expr(c, typed));
}

/// Reads the field right away where a call such as `a.get()` only gives back a list, dict or set
/// that is a field of `a`. A call would copy it.
pub fn read_fields(program: &mut Program, typed: &mut Typed) {
    if crate::codegen::debug::has_debugger(program, typed) {
        return;
    }
    let getters: HashMap<String, String> = calls::bodies(program, typed)
        .into_iter()
        .filter_map(|(key, f)| Some((key.clone(), given_field(&key, f, typed)?)))
        .collect();
    if getters.is_empty() {
        return;
    }
    let mut fields = HashMap::new();
    let mut find = |e: &Expr| {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let ExprKind::Attr { value, .. } = &callee.kind else { return };
        let Some(CallKind::ClassMethod { class_name, method }) = typed.call_info.get(&e.id).map(|c| &c.kind) else { return };
        let is_place = matches!(value.kind, ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. });
        let field = getters.get(&format!("{}::{}", class_name, method)).filter(|_| args.is_empty() && is_place);
        let Some(field) = field.filter(|_| !typed.narrowed.contains(&e.id) && !typed.is_specific(&e.id)) else { return };
        let kind = ExprKind::Attr { value: value.clone(), name: field.clone() };
        fields.insert(e.id, Expr { id: e.id, kind, span: e.span });
    };
    for (_, f) in calls::bodies(program, typed) {
        walk_stmts(&f.body, &mut find);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut find);
        }
    }
    for id in fields.keys() {
        typed.call_info.remove(id);
        typed.attr_info.insert(*id, AttrKind::Field);
    }
    put(program, typed, fields);
}

/// Puts `new` in the place of the expressions with these ids.
fn put(program: &mut Program, typed: &mut Typed, new: HashMap<NodeId, Expr>) {
    // Only these are put in: the operators are there already.
    let operators = std::mem::replace(&mut typed.operator_calls, new);
    let stmts = std::mem::take(&mut typed.operator_stmts);
    let before = std::mem::take(&mut typed.stmts_before);
    apply_operators(program, typed);
    typed.operator_calls = operators;
    typed.operator_stmts = stmts;
    typed.stmts_before = before;
}

/// Gives calls the default values that `defaults` has put in variables, as arguments: a function
/// can change those. Numbers and texts can't change.
pub fn add_defaults(program: &mut Program, typed: &mut Typed) {
    let mut calls: Vec<(Expr, Vec<(usize, ParamInfo)>)> = Vec::new();
    let mut find = |e: &Expr| {
        let ExprKind::Call { .. } = &e.kind else { return };
        let Some(info) = typed.call_info.get(&e.id) else { return };
        let key = match &info.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassInit(c) => format!("{}::__init__", c),
            CallKind::ClassMethod { class_name: owner, method } | CallKind::EnumMethod { enum_name: owner, method } => {
                format!("{}::{}", owner, method)
            }
            _ => return,
        };
        let Some(sig) = typed.func_sigs.get(&key) else { return };
        let is_left_out = |(i, p): &(usize, &ParamInfo)| {
            let is_plain = matches!(p.ty, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes);
            !is_plain && info.arg_map.get(*i) == Some(&None) && p.default.as_ref().is_some_and(|d| default_read(d).is_some())
        };
        let left_out: Vec<_> = sig.params.iter().enumerate().filter(is_left_out).map(|(i, p)| (i, p.clone())).collect();
        if !left_out.is_empty() {
            calls.push((e.clone(), left_out));
        }
    };
    for (_, f) in calls::bodies(program, typed) {
        walk_stmts(&f.body, &mut find);
    }
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut find);
        }
    }
    let mut new = HashMap::new();
    for (mut call, params) in calls {
        let ExprKind::Call { args, .. } = &mut call.kind else { continue };
        for (i, p) in params {
            let Some(default) = p.default else { continue };
            let id = NodeId(program.next_id);
            program.next_id += 1;
            let ty = typed.node_types.get(&default.id).cloned().unwrap_or_else(|| p.ty.clone());
            typed.node_types.insert(id, ty);
            typed.arg_types.insert(id, p.ty);
            if let Some(info) = typed.call_info.get_mut(&call.id) {
                info.arg_map[i] = Some(args.len());
            }
            args.push(CallArg { name: Some(p.name), value: Expr { id, ..default }, span: call.span });
        }
        new.insert(call.id, call);
    }
    if !new.is_empty() {
        put(program, typed, new);
    }
}

/// The field that the method `key` gives back, if it does nothing else, in subclasses too.
fn given_field(key: &str, f: &FnDef, typed: &Typed) -> Option<String> {
    let (class, method) = key.split_once("::")?;
    let sig = typed.func_sigs.get(key).filter(|s| s.has_self && s.params.is_empty() && !s.is_async && !s.is_generator)?;
    let body: Vec<&Stmt> = f.body.iter().filter(|s| !matches!(&s.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)))).collect();
    let [Stmt { kind: StmtKind::Return(Some(e)), .. }] = body[..] else { return None };
    let ExprKind::Attr { value, name } = &e.kind else { return None };
    let is_self = matches!(&value.kind, ExprKind::Name(n) if n == "self");
    let field = typed.classes.get(class)?.fields.iter().find(|f| f.name == *name)?;
    let is_long = matches!(sig.ret, Type::List(_) | Type::Dict(..) | Type::Set(_) | Type::Items(_));
    let is_same = |c: &String| !typed.func_sigs.contains_key(&format!("{}::{}", c, method));
    let is_alone = typed.class_descendants.get(class).into_iter().flatten().all(is_same);
    (is_self && is_long && is_alone && field.ty == sig.ret).then(|| name.clone())
}
