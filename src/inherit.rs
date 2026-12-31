use crate::ast::*;
use crate::check::BUILTIN_EXCEPTIONS;
use crate::diagnostics::{Diagnostic, Span};
use crate::members::{CLASS_GET, GET};
use crate::nest::{copy_inner, is_inner};
use std::collections::{HashMap, HashSet};

pub const BUILTIN_TYPE_NAMES: &[&str] = &[
    "int", "float", "bool", "str", "bytes", "None", "list", "List", "dict", "Dict", "hashdict", "tuple", "Tuple",
    "Optional",
];

pub fn desugar_inheritance(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    crate::defaults::hoist(program)?;
    crate::scope::resolve_names(program)?;
    crate::bare::mark(program);
    crate::fields::add(program)?;
    crate::iterators::choose_types(program);
    crate::iterators::add_columns(program);
    crate::iterators::add_rest(program);
    crate::enums::add_functions(program)?;
    crate::exceptions::desugar(program)?;
    let mut diags = Vec::new();
    let mut next_id = program.next_id;

    // 1. Identify user exception classes, Protocol definitions, and Enums so we leave them untouched.
    let mut protocols: HashSet<String> = HashSet::new();
    let mut enum_names: HashSet<String> = HashSet::new();
    for item in &program.items {
        if let TopItem::Class(c) = item {
            if c.base.as_ref().map(|(b, _)| b.as_str()) == Some("Protocol") {
                protocols.insert(c.name.clone());
            }
        } else if let TopItem::Enum(e) = item {
            enum_names.insert(e.name.clone());
        }
    }

    let mut exc_names: HashSet<String> = BUILTIN_EXCEPTIONS
        .iter()
        .map(|s| s.to_string())
        .filter(|s| !program.items.iter().any(|i| matches!(i, TopItem::Class(c) if c.name == *s)))
        .collect();
    let mut user_excs: HashSet<String> = HashSet::new();
    loop {
        let mut added = false;
        for item in &program.items {
            if let TopItem::Class(c) = item {
                if user_excs.contains(&c.name) {
                    continue;
                }
                if let Some((base, _)) = &c.base {
                    if exc_names.contains(base) {
                        user_excs.insert(c.name.clone());
                        exc_names.insert(c.name.clone());
                        added = true;
                    }
                }
            }
        }
        if !added {
            break;
        }
    }

    // 2. Collect regular classes by index. Strip explicit Protocol base markers.
    let mut class_indices: HashMap<String, usize> = HashMap::new();
    let mut bases: HashMap<String, Option<(String, Span)>> = HashMap::new();
    for (idx, item) in program.items.iter_mut().enumerate() {
        if let TopItem::Class(c) = item {
            if user_excs.contains(&c.name) || protocols.contains(&c.name) {
                continue;
            }
            if let Some((bname, _)) = &c.base {
                if protocols.contains(bname) {
                    c.base = None;
                }
            }
            if !class_indices.contains_key(&c.name) {
                class_indices.insert(c.name.clone(), idx);
                bases.insert(c.name.clone(), c.base.clone());
            }
        }
    }

    // 3. Validate bases.
    for (name, opt_base) in &bases {
        if let Some((bname, bspan)) = opt_base {
            let child_has_tp = program.items.get(class_indices[name]).and_then(|it| match it {
                TopItem::Class(c) => Some(!c.type_params.is_empty()),
                _ => None,
            }).unwrap_or(false);
            let parent_has_tp = class_indices.get(bname).and_then(|&idx| match &program.items[idx] {
                TopItem::Class(c) => Some(!c.type_params.is_empty()),
                _ => None,
            }).unwrap_or(false);
            if child_has_tp || parent_has_tp {
                diags.push(Diagnostic::new(
                    "inheritance with generic classes isn't supported yet",
                    *bspan,
                ));
            } else if BUILTIN_TYPE_NAMES.contains(&bname.as_str()) {
                diags.push(Diagnostic::new(
                    format!("can't inherit from `{}`", bname),
                    *bspan,
                ));
            } else if enum_names.contains(bname) {
                diags.push(Diagnostic::new(
                    format!("can't inherit from enum `{}`", bname),
                    *bspan,
                ));
            } else if !class_indices.contains_key(bname) {
                diags.push(Diagnostic::new(
                    format!("unknown base class `{}`", bname),
                    *bspan,
                ));
            } else if name == bname {
                diags.push(Diagnostic::new("class inheritance cycle", *bspan));
            }
        }
    }

    // 4. Topological order (parent before child) with cycle detection.
    let mut order = Vec::new();
    let mut state: HashMap<String, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=done
    let mut names: Vec<String> = class_indices.keys().cloned().collect();
    names.sort();

    for n in &names {
        dfs_order(n, &bases, &class_indices, &mut state, &mut order, &mut diags);
    }

    if !diags.is_empty() {
        return Err(diags);
    }

    // 5. Expand fields, methods, and `super().m(...)` in parent-first order.
    let mut expanded_fields: HashMap<String, Vec<FieldDef>> = HashMap::new();
    let mut expanded_methods: HashMap<String, Vec<FnDef>> = HashMap::new();

    // The functions inside methods. Every copy of a method needs its own.
    let mut inner: HashMap<String, FnDef> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Func(f) if is_inner(&f.name) => Some((f.name.clone(), f.clone())),
            _ => None,
        })
        .collect();
    let mut copied: Vec<FnDef> = Vec::new();

    for cname in order {
        let idx = class_indices[&cname];
        let cls = match &program.items[idx] {
            TopItem::Class(c) => c.clone(),
            _ => continue,
        };

        let mut fields = Vec::new();
        let mut parent_methods_map: HashMap<String, FnDef> = HashMap::new();
        let mut parent_method_order: Vec<String> = Vec::new();
        let parent_name = cls.base.as_ref().map(|(b, _)| b.clone());

        if let Some(ref pn) = parent_name {
            if let Some(pf) = expanded_fields.get(pn) {
                for f in pf {
                    fields.push(f.clone());
                }
            }
            if let Some(pm) = expanded_methods.get(pn) {
                for m in pm {
                    parent_method_order.push(m.name.clone());
                    parent_methods_map.insert(m.name.clone(), m.clone());
                }
            }
        }

        for f in &cls.fields {
            if let Some(old) = fields.iter_mut().find(|old: &&mut FieldDef| old.name == f.name) {
                let Some(pn) = &parent_name else { continue };
                // Two bases can have the same field. The first one decides what is in it.
                let is_one = crate::bases::is_copy(&cname) || crate::bases::is_copy(pn);
                if is_one && crate::bases::same_type(&old.ann, &f.ann) {
                    *old = FieldDef { default: f.default.clone().or(old.default.take()), ..f.clone() };
                } else {
                    let pn = crate::types::unmangle_display(pn);
                    diags.push(Diagnostic::new(
                        format!("field `{}` is already defined in parent `{}`", f.name, pn),
                        f.span,
                    ));
                }
            } else {
                fields.push(f.clone());
            }
        }

        let mut above: Vec<(&str, &[FnDef])> = Vec::new();
        let mut at = parent_name.as_deref();
        while let Some(class) = at {
            above.push((class, &expanded_methods[class]));
            at = bases[class].as_ref().map(|(b, _)| b.as_str());
        }
        let mut own_methods = cls.methods.clone();
        let mut supers = Supers { above: &above, needed: Vec::new(), next_id: &mut next_id, diags: &mut diags };
        for m in &mut own_methods {
            supers.block(&mut m.body);
            // `super()` was just turned into uses of `self`.
            if let Some(s) = m.shares.iter().find(|s| s.param.as_deref() == Some("self")) {
                rename_vars(&mut m.body, &HashMap::from([("self".to_string(), s.name.clone())]));
            }
        }

        let needed = supers.needed;
        let mut own_names: HashSet<String> = own_methods.iter().map(|m| m.name.clone()).collect();
        let mut final_methods = own_methods;

        // Copies of the methods above that are called by name or with `super()`.
        for (class, method) in needed {
            let (class, methods) = above[class];
            let Some(m) = methods.iter().find(|m| m.name == method) else { continue };
            let mut cloned = clone_fn_fresh(m, &mut next_id);
            let copies = copy_inner(&mut cloned, &inner, &mut |g| clone_fn_fresh(g, &mut next_id));
            inner.extend(copies.iter().map(|g| (g.name.clone(), g.clone())));
            copied.extend(copies);
            cloned.name = format!("__rat_super_{}_{}", class, method);
            own_names.insert(cloned.name.clone());
            final_methods.push(cloned);
        }

        // Inherit every parent method not overridden by child (including parent __rat_super_*).
        for mname in parent_method_order {
            if !own_names.contains(&mname) {
                if let Some(pm) = parent_methods_map.get(&mname) {
                    let mut cloned = clone_fn_fresh(pm, &mut next_id);
                    let copies = copy_inner(&mut cloned, &inner, &mut |g| clone_fn_fresh(g, &mut next_id));
                    inner.extend(copies.iter().map(|g| (g.name.clone(), g.clone())));
                    copied.extend(copies);
                    final_methods.push(cloned);
                }
            }
        }

        expanded_fields.insert(cname.clone(), fields.clone());
        expanded_methods.insert(cname.clone(), final_methods.clone());

        if let TopItem::Class(c_mut) = &mut program.items[idx] {
            c_mut.fields = fields;
            c_mut.methods = final_methods;
        }
    }

    program.items.extend(copied.into_iter().map(TopItem::Func));
    program.next_id = next_id;
    if diags.is_empty() {
        // From here on only the names of the copies are needed.
        for item in &mut program.items {
            if let TopItem::Class(c) = item {
                if crate::bases::is_copy(&c.name) {
                    c.methods.clear();
                    c.fields.clear();
                }
            }
        }
        crate::lift::lift_methods(program, &protocols)
    } else {
        Err(diags)
    }
}

fn dfs_order(
    name: &str,
    bases: &HashMap<String, Option<(String, Span)>>,
    class_indices: &HashMap<String, usize>,
    state: &mut HashMap<String, u8>,
    order: &mut Vec<String>,
    diags: &mut Vec<Diagnostic>,
) {
    match state.get(name).copied().unwrap_or(0) {
        2 => return,
        1 => return,
        _ => {}
    }
    state.insert(name.to_string(), 1);
    if let Some(Some((bname, bspan))) = bases.get(name) {
        if class_indices.contains_key(bname) {
            if state.get(bname).copied().unwrap_or(0) == 1 {
                diags.push(Diagnostic::new("class inheritance cycle", *bspan));
            } else {
                dfs_order(bname, bases, class_indices, state, order, diags);
            }
        }
    }
    state.insert(name.to_string(), 2);
    order.push(name.to_string());
}

pub fn is_super_call(expr: &Expr) -> bool {
    matches!(
        &expr.kind,
        ExprKind::Call { callee, args }
            if args.is_empty() && matches!(&callee.kind, ExprKind::Name(n) if n == "super")
    )
}

/// Turns `super().m(...)` and `Parent.m(self, ...)` in the methods of a class into calls of copies
/// that the class gets of those methods.
struct Supers<'a> {
    /// The classes above, the nearest first, with their methods.
    above: &'a [(&'a str, &'a [FnDef])],
    /// The methods that are used: (number of the class in `above`, name).
    needed: Vec<(usize, String)>,
    next_id: &'a mut u32,
    diags: &'a mut Vec<Diagnostic>,
}

impl Supers<'_> {
    fn block(&mut self, stmts: &mut [Stmt]) {
        for s in stmts {
            if self.does_nothing(s) {
                s.kind = StmtKind::Pass;
                continue;
            }
            s.own_exprs_mut().into_iter().for_each(|e| self.expr(e));
            s.blocks_mut().into_iter().for_each(|b| self.block(b));
        }
    }

    fn has(&self, class: usize, method: &str) -> bool {
        self.above[class].1.iter().any(|m| m.name == method)
    }

    /// Is it `super().__init__()` where no class above has an `__init__`?
    fn does_nothing(&self, s: &Stmt) -> bool {
        let StmtKind::Expr(Expr { kind: ExprKind::Call { callee, args }, .. }) = &s.kind else { return false };
        let ExprKind::Attr { value, name } = &callee.kind else { return false };
        let args = match &value.kind {
            _ if is_super_call(value) => args.len(),
            ExprKind::Name(n) if args.first().is_some_and(is_self) => match self.find(n) {
                Some(class) if !self.has(class, name) => args.len() - 1,
                _ => return false,
            },
            _ => return false,
        };
        name == "__init__" && args == 0 && self.above.first().is_none_or(|_| !self.has(0, name))
    }

    fn find(&self, class: &str) -> Option<usize> {
        self.above.iter().position(|(c, _)| crate::bases::original(c) == class)
    }

    fn need(&mut self, class: usize, method: &str) -> String {
        let key = (class, method.to_string());
        if !self.needed.contains(&key) {
            self.needed.push(key);
        }
        format!("__rat_super_{}_{}", self.above[class].0, method)
    }

    fn expr(&mut self, e: &mut Expr) {
        // `Parent.m(self, 1)` is `self.m(1)` with the method of `Parent`.
        if let ExprKind::Call { callee, args } = &mut e.kind {
            if let ExprKind::Attr { value, name } = &mut callee.kind {
                let class = match &value.kind {
                    ExprKind::Name(n) if args.first().is_some_and(is_self) => self.find(n),
                    _ => None,
                };
                if let Some(class) = class.filter(|c| self.has(*c, name)) {
                    *name = self.need(class, name);
                    **value = args.remove(0).value;
                }
            }
        }
        if let ExprKind::Attr { value, name } = &mut e.kind {
            if is_super_call(value) {
                let Some((parent, _)) = self.above.first() else {
                    self.diags.push(Diagnostic::new("`super()` can only be used in a subclass", value.span));
                    return;
                };
                let getter = [GET, CLASS_GET].iter().map(|p| format!("{}{}", p, name)).find(|g| self.has(0, g));
                if getter.is_none() && !self.has(0, name) {
                    let message = format!("parent `{}` has no method `{}`", crate::types::unmangle_display(parent), name);
                    self.diags.push(Diagnostic::new(message, e.span));
                    return;
                }
                value.kind = ExprKind::Name("self".to_string());
                *name = self.need(0, getter.as_ref().unwrap_or(name));
                if getter.is_some() {
                    // A property: `super().area` runs its method.
                    let callee = Expr { id: e.id, kind: e.kind.clone(), span: e.span };
                    e.id = fresh(self.next_id);
                    e.kind = ExprKind::Call { callee: Box::new(callee), args: Vec::new() };
                }
                return;
            }
        }
        if is_super_call(e) && self.above.is_empty() {
            self.diags.push(Diagnostic::new("`super()` can only be used in a subclass", e.span));
            return;
        }
        e.children_mut().into_iter().for_each(|c| self.expr(c));
    }
}

fn is_self(arg: &CallArg) -> bool {
    arg.name.is_none() && matches!(&arg.value.kind, ExprKind::Name(n) if n == "self")
}

fn fresh(next_id: &mut u32) -> NodeId {
    let id = NodeId(*next_id);
    *next_id += 1;
    id
}

pub fn clone_fn_fresh(f: &FnDef, next_id: &mut u32) -> FnDef {
    FnDef {
        id: fresh(next_id),
        name: f.name.clone(),
        is_async: f.is_async,
        is_generator: f.is_generator,
        type_params: f.type_params.clone(),
        params: f
            .params
            .iter()
            .map(|p| Param {
                id: fresh(next_id),
                name: p.name.clone(),
                ann: p.ann.clone(),
                default: p.default.as_ref().map(|e| clone_expr_fresh(e, next_id)),
                span: p.span,
            })
            .collect(),
        ret_ann: f.ret_ann.clone(),
        body: f.body.iter().map(|s| clone_stmt_fresh(s, next_id)).collect(),
        span: f.span,
        name_span: f.name_span,
        shares: f.shares.clone(),
        needs: f.needs.clone(),
        outer_type_params: f.outer_type_params.clone(),
    }
}

fn clone_for_target_fresh(t: &ForTarget, next_id: &mut u32) -> ForTarget {
    match t {
        ForTarget::Name(n, _, s) => ForTarget::Name(n.clone(), fresh(next_id), *s),
        ForTarget::Tuple(items) => ForTarget::Tuple(
            items
                .iter()
                .map(|(n, _, s)| (n.clone(), fresh(next_id), *s))
                .collect(),
        ),
    }
}

pub fn clone_stmt_fresh(s: &Stmt, next_id: &mut u32) -> Stmt {
    let kind = match &s.kind {
        StmtKind::Assign { target, ann, value } => StmtKind::Assign {
            target: clone_expr_fresh(target, next_id),
            ann: ann.clone(),
            value: clone_expr_fresh(value, next_id),
        },
        StmtKind::AugAssign { target, op, value } => StmtKind::AugAssign {
            target: clone_expr_fresh(target, next_id),
            op: *op,
            value: clone_expr_fresh(value, next_id),
        },
        StmtKind::Expr(e) => StmtKind::Expr(clone_expr_fresh(e, next_id)),
        StmtKind::Return(opt) => {
            StmtKind::Return(opt.as_ref().map(|e| clone_expr_fresh(e, next_id)))
        }
        StmtKind::If {
            branches,
            else_body,
        } => StmtKind::If {
            branches: branches
                .iter()
                .map(|(c, b)| {
                    (
                        clone_expr_fresh(c, next_id),
                        b.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
                    )
                })
                .collect(),
            else_body: else_body
                .as_ref()
                .map(|b| b.iter().map(|st| clone_stmt_fresh(st, next_id)).collect()),
        },
        StmtKind::While { cond, body } => StmtKind::While {
            cond: clone_expr_fresh(cond, next_id),
            body: body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
        },
        StmtKind::For { target, iter, body } => StmtKind::For {
            target: clone_for_target_fresh(target, next_id),
            iter: clone_expr_fresh(iter, next_id),
            body: body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
        },
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => StmtKind::Try {
            body: body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
            handlers: handlers
                .iter()
                .map(|h| ExceptHandler {
                    types: h.types.clone(),
                    name: h
                        .name
                        .as_ref()
                        .map(|(n, _, sp)| (n.clone(), fresh(next_id), *sp)),
                    body: h.body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
                    span: h.span,
                })
                .collect(),
            else_body: else_body
                .as_ref()
                .map(|b| b.iter().map(|st| clone_stmt_fresh(st, next_id)).collect()),
            finally_body: finally_body
                .as_ref()
                .map(|b| b.iter().map(|st| clone_stmt_fresh(st, next_id)).collect()),
        },
        StmtKind::Raise(e, cause) => {
            let e = e.as_ref().map(|e| clone_expr_fresh(e, next_id));
            StmtKind::Raise(e, cause.as_ref().map(|c| clone_expr_fresh(c, next_id)))
        }
        StmtKind::Assert { cond, msg } => StmtKind::Assert {
            cond: clone_expr_fresh(cond, next_id),
            msg: msg.as_ref().map(|e| clone_expr_fresh(e, next_id)),
        },
        StmtKind::Delete(targets) => {
            StmtKind::Delete(targets.iter().map(|t| clone_expr_fresh(t, next_id)).collect())
        }
        StmtKind::Break => StmtKind::Break,
        StmtKind::Continue => StmtKind::Continue,
        StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => s.kind.clone(),
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => StmtKind::With {
            ctx_expr: clone_expr_fresh(ctx_expr, next_id),
            var: var.as_ref().map(|(n, _, sp)| (n.clone(), fresh(next_id), *sp)),
            body: body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
        },
        StmtKind::Match { subject, arms } => StmtKind::Match {
            subject: clone_expr_fresh(subject, next_id),
            arms: arms
                .iter()
                .map(|a| MatchArm {
                    pattern: clone_pattern_fresh(&a.pattern, next_id),
                    guard: a.guard.as_ref().map(|g| clone_expr_fresh(g, next_id)),
                    body: a.body.iter().map(|st| clone_stmt_fresh(st, next_id)).collect(),
                    span: a.span,
                })
                .collect(),
        },
    };
    Stmt {
        id: fresh(next_id),
        kind,
        span: s.span,
    }
}

fn clone_pattern_fresh(p: &Pattern, next_id: &mut u32) -> Pattern {
    let kind = match &p.kind {
        PatternKind::Wildcard => PatternKind::Wildcard,
        PatternKind::Bind(n) => PatternKind::Bind(n.clone()),
        PatternKind::Int(v) => PatternKind::Int(*v),
        PatternKind::Float(v) => PatternKind::Float(*v),
        PatternKind::Str(s) => PatternKind::Str(s.clone()),
        PatternKind::Bytes(b) => PatternKind::Bytes(b.clone()),
        PatternKind::Bool(b) => PatternKind::Bool(*b),
        PatternKind::None => PatternKind::None,
        PatternKind::Tuple(ps) => PatternKind::Tuple(
            ps.iter().map(|x| clone_pattern_fresh(x, next_id)).collect(),
        ),
        PatternKind::Or(ps) => {
            PatternKind::Or(ps.iter().map(|x| clone_pattern_fresh(x, next_id)).collect())
        }
        PatternKind::Variant {
            enum_path,
            variant,
            args,
            is_paren,
        } => PatternKind::Variant {
            enum_path: enum_path.clone(),
            variant: variant.clone(),
            args: args
                .iter()
                .map(|(k, x)| (k.clone(), clone_pattern_fresh(x, next_id)))
                .collect(),
            is_paren: *is_paren,
        },
        PatternKind::Class { class_name, args } => PatternKind::Class {
            class_name: class_name.clone(),
            args: args
                .iter()
                .map(|(k, x)| (k.clone(), clone_pattern_fresh(x, next_id)))
                .collect(),
        },
    };
    Pattern {
        id: fresh(next_id),
        kind,
        span: p.span,
    }
}

pub fn clone_expr_fresh(e: &Expr, next_id: &mut u32) -> Expr {
    let kind = match &e.kind {
        ExprKind::Int(v) => ExprKind::Int(*v),
        ExprKind::Float(v) => ExprKind::Float(*v),
        ExprKind::Str(s) => ExprKind::Str(s.clone()),
        ExprKind::Bytes(b) => ExprKind::Bytes(b.clone()),
        ExprKind::Bool(b) => ExprKind::Bool(*b),
        ExprKind::None => ExprKind::None,
        ExprKind::Name(n) => ExprKind::Name(n.clone()),
        ExprKind::FString(parts) => ExprKind::FString(
            parts
                .iter()
                .map(|p| match p {
                    FStringPart::Text(t) => FStringPart::Text(t.clone()),
                    FStringPart::Expr {
                        expr,
                        format_spec,
                        spec_span,
                    } => FStringPart::Expr {
                        expr: Box::new(clone_expr_fresh(expr, next_id)),
                        format_spec: format_spec.clone(),
                        spec_span: *spec_span,
                    },
                })
                .collect(),
        ),
        ExprKind::Unary { op, expr } => ExprKind::Unary {
            op: *op,
            expr: Box::new(clone_expr_fresh(expr, next_id)),
        },
        ExprKind::Await(expr) => ExprKind::Await(Box::new(clone_expr_fresh(expr, next_id))),
        ExprKind::Binary { op, left, right } => ExprKind::Binary {
            op: *op,
            left: Box::new(clone_expr_fresh(left, next_id)),
            right: Box::new(clone_expr_fresh(right, next_id)),
        },
        ExprKind::Compare { left, ops } => ExprKind::Compare {
            left: Box::new(clone_expr_fresh(left, next_id)),
            ops: ops
                .iter()
                .map(|(op, r)| (*op, clone_expr_fresh(r, next_id)))
                .collect(),
        },
        ExprKind::Call { callee, args } => ExprKind::Call {
            callee: Box::new(clone_expr_fresh(callee, next_id)),
            args: args
                .iter()
                .map(|a| CallArg {
                    name: a.name.clone(),
                    value: clone_expr_fresh(&a.value, next_id),
                    span: a.span,
                })
                .collect(),
        },
        ExprKind::Attr { value, name } => ExprKind::Attr {
            value: Box::new(clone_expr_fresh(value, next_id)),
            name: name.clone(),
        },
        ExprKind::Index { value, index } => ExprKind::Index {
            value: Box::new(clone_expr_fresh(value, next_id)),
            index: Box::new(clone_expr_fresh(index, next_id)),
        },
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => ExprKind::Slice {
            value: Box::new(clone_expr_fresh(value, next_id)),
            start: start.as_ref().map(|x| Box::new(clone_expr_fresh(x, next_id))),
            stop: stop.as_ref().map(|x| Box::new(clone_expr_fresh(x, next_id))),
            step: step.as_ref().map(|x| Box::new(clone_expr_fresh(x, next_id))),
        },
        ExprKind::List(es) => ExprKind::List(es.iter().map(|x| clone_expr_fresh(x, next_id)).collect()),
        ExprKind::Set(es) => ExprKind::Set(es.iter().map(|x| clone_expr_fresh(x, next_id)).collect()),
        ExprKind::Tuple(es) => ExprKind::Tuple(es.iter().map(|x| clone_expr_fresh(x, next_id)).collect()),
        ExprKind::Dict(entries) => ExprKind::Dict(
            entries
                .iter()
                .map(|(k, v)| (clone_expr_fresh(k, next_id), clone_expr_fresh(v, next_id)))
                .collect(),
        ),
        ExprKind::ListComp {
            elt,
            target,
            iter,
            cond,
        } => ExprKind::ListComp {
            elt: Box::new(clone_expr_fresh(elt, next_id)),
            target: clone_for_target_fresh(target, next_id),
            iter: Box::new(clone_expr_fresh(iter, next_id)),
            cond: cond.as_ref().map(|c| Box::new(clone_expr_fresh(c, next_id))),
        },
        ExprKind::SetComp {
            elt,
            target,
            iter,
            cond,
        } => ExprKind::SetComp {
            elt: Box::new(clone_expr_fresh(elt, next_id)),
            target: clone_for_target_fresh(target, next_id),
            iter: Box::new(clone_expr_fresh(iter, next_id)),
            cond: cond.as_ref().map(|c| Box::new(clone_expr_fresh(c, next_id))),
        },
        ExprKind::DictComp {
            elt,
            target,
            iter,
            cond,
        } => ExprKind::DictComp {
            elt: Box::new(clone_expr_fresh(elt, next_id)),
            target: clone_for_target_fresh(target, next_id),
            iter: Box::new(clone_expr_fresh(iter, next_id)),
            cond: cond.as_ref().map(|c| Box::new(clone_expr_fresh(c, next_id))),
        },
        ExprKind::Generator {
            elt,
            target,
            iter,
            cond,
        } => ExprKind::Generator {
            elt: Box::new(clone_expr_fresh(elt, next_id)),
            target: clone_for_target_fresh(target, next_id),
            iter: Box::new(clone_expr_fresh(iter, next_id)),
            cond: cond.as_ref().map(|c| Box::new(clone_expr_fresh(c, next_id))),
        },
        ExprKind::IfElse { cond, then, other } => ExprKind::IfElse {
            cond: Box::new(clone_expr_fresh(cond, next_id)),
            then: Box::new(clone_expr_fresh(then, next_id)),
            other: Box::new(clone_expr_fresh(other, next_id)),
        },
        ExprKind::Lambda { params, body } => ExprKind::Lambda {
            params: params
                .iter()
                .map(|p| Param {
                    id: fresh(next_id),
                    name: p.name.clone(),
                    ann: p.ann.clone(),
                    default: p.default.as_ref().map(|d| clone_expr_fresh(d, next_id)),
                    span: p.span,
                })
                .collect(),
            body: Box::new(clone_expr_fresh(body, next_id)),
        },
    };
    Expr {
        id: fresh(next_id),
        kind,
        span: e.span,
    }
}
