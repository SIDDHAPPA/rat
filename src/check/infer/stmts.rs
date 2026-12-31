//! Checking statements and assignments.

use crate::check::calls::only_returns_self;
use super::*;
use crate::parser::is_loop_else;

impl<'a> Checker<'a> {
    pub(super) fn lookup_declared(&self, name: &str) -> Option<Type> {
        if let Some(t) = self.cur_params.get(name) {
            return Some(self.store.resolve(t));
        }
        if let Some(t) = self.variables(name).get(name) {
            return Some(self.store.resolve(t));
        }
        None
    }

    /// The variables that `name` belongs to: those of this function or the shared ones.
    fn variables(&self, name: &str) -> &HashMap<String, Type> {
        if is_global(name) { &self.globals } else { &self.cur_locals }
    }

    fn add_variable(&mut self, name: String, ty: Type, span: Span) {
        let (types, spans) = if is_global(&name) {
            (&mut self.globals, &mut self.global_spans)
        } else {
            (&mut self.cur_locals, &mut self.cur_local_spans)
        };
        types.insert(name.clone(), ty);
        spans.insert(name, span);
    }

    pub(super) fn compat(&mut self, expected: &Type, got: &Type) -> Result<Type, (Type, Type)> {
        let re = self.store.deep_resolve(expected);
        let rg = self.store.deep_resolve(got);
        if re == Type::Unknown || rg == Type::Unknown {
            return Ok(if re == Type::Unknown { rg } else { re });
        }
        if self.has_any_type && !matches!(rg, Type::Var(_)) && !matches!(re, Type::Var(_)) {
            let is_ours = super::any::has_any(&re) != super::any::has_any(&rg) || re == Type::Any || rg == Type::Any;
            if is_ours && self.any_compat(&re, &rg) {
                return Ok(re);
            }
        }
        if re == Type::Float && rg == Type::Int {
            return Ok(Type::Float);
        }
        if re == Type::Exception && self.typed.is_raisable(&rg) {
            return Ok(re);
        }
        if let Type::Class(sup) = &re {
            if let Type::Class(sub) = &rg {
                if self.typed.is_subtype(sub, sup) {
                    return Ok(re.clone());
                }
            }
        }
        if let (Type::Union(got), false) = (&rg, matches!(re, Type::Union(_) | Type::Optional(_) | Type::Var(_))) {
            for t in got {
                self.compat(&re, t).map_err(|_| (re.clone(), rg.clone()))?;
            }
            return Ok(re);
        }
        if let (Type::Union(members), false) = (&re, matches!(rg, Type::Var(_))) {
            for t in rg.members().unwrap_or(std::slice::from_ref(&rg)) {
                let mut found = false;
                for m in members {
                    // The item type of a new `[]` is known only now.
                    let is_open = t.has_unresolved_var();
                    if is_open && m.builtin_name() != t.builtin_name() {
                        continue;
                    }
                    if self.compat(m, t).is_ok() {
                        found = true;
                        break;
                    }
                }
                if !found {
                    return Err((re, rg));
                }
            }
            return Ok(re);
        }
        if let (Type::Items(want), Type::Tuple(ts)) = (&re, &rg) {
            for t in ts {
                self.compat(want, t).map_err(|_| (re.clone(), rg.clone()))?;
            }
            return Ok(re);
        }
        if let Type::Protocol(pname) = &re {
            match &rg {
                Type::Protocol(q) if q == pname => return Ok(re.clone()),
                Type::Class(cname) => {
                    if self.class_conforms_to_protocol(cname, pname).is_ok() {
                        return Ok(re.clone());
                    }
                    return Err((re, rg));
                }
                _ => return Err((re, rg)),
            }
        }
        if let Type::Optional(inner) = &re {
            if rg == Type::None {
                return Ok(re.clone());
            }
            if let Type::Optional(got_inner) = &rg {
                let u = self.compat(inner, got_inner)?;
                return Ok(Type::Optional(Box::new(u)));
            }
            if **inner == Type::Float && rg == Type::Int {
                return Ok(re.clone());
            }
            let u = self.compat(inner, &rg)?;
            return Ok(Type::Optional(Box::new(u)));
        }
        self.store.unify(expected, got)
    }

    pub(super) fn bind_var(&mut self, name: &str, new_ty: Type, span: Span, is_int_lit: bool) {
        self.lose_facts(|(n, f)| (n == name && *f != Fact::NotNone) || is_inside(n, name));
        if let Some(existing) = self
            .cur_params
            .get(name)
            .or_else(|| self.variables(name).get(name))
            .cloned()
        {
            let re = self.store.deep_resolve(&existing);
            let rn = self.store.deep_resolve(&new_ty);
            if re == Type::Float && rn == Type::Int && is_int_lit {
                return;
            }
            if re == Type::Unknown || rn == Type::Unknown {
                return;
            }
            if self.has_python && rn == Type::Any && re != Type::Any {
                // `total = 0` and `total += a[i]`: the variable holds a value of any type from the
                // start on. If its type is given, the value is converted.
                let spans = if is_global(name) { &self.global_spans } else { &self.cur_local_spans };
                let key = spans.get(name).map(|s| place_key(*s)).filter(|k| !self.none_first.contains_key(k));
                let is_plain = matches!(re.not_none(), Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes);
                if key.is_some() || !is_plain {
                    let d = Diagnostic::new(format!("`{}` was {}, now {}", name, re.display(), rn.display()), span);
                    self.diags.push(d.with_help("use another name for the new value"));
                    if let Some(key) = key {
                        self.found_none_first.entry(key).or_insert(Type::Any);
                    }
                    return;
                }
            }
            if let Err((a, b)) = self.compat(&existing, &new_ty) {
                let ad = self.store.deep_resolve(&a).display();
                let bd = self.store.deep_resolve(&b).display();
                let mut d = Diagnostic::new(
                    format!("`{}` was {}, now {}", name, ad, bd),
                    span,
                );
                if a == Type::None && b != Type::None {
                    let spans = if is_global(name) { &self.global_spans } else { &self.cur_local_spans };
                    if let Some(first) = spans.get(name).filter(|_| re == Type::None) {
                        let key = place_key(*first);
                        self.found_none_first.entry(key).or_insert(rn.not_none().clone());
                    }
                    d = d.with_help(format!("declare it as `{}: {} | None = None`", name, bd));
                }
                self.diags.push(d);
            }
            // Update narrowing on reassignment. The item type of a new `[]` is known only now.
            if matches!(re, Type::Optional(_)) {
                let rn = self.store.deep_resolve(&new_ty);
                if !matches!(rn, Type::None | Type::Optional(_) | Type::Var(_)) {
                    self.cur_narrowed.insert((name.to_string(), Fact::NotNone));
                } else {
                    self.lose_facts(|(n, _)| n == name);
                }
            }
            self.note_member(name, &re, &new_ty);
        } else {
            let ty = match (&new_ty, self.none_first.get(&place_key(span))) {
                (_, Some(Type::Any)) => Type::Any,
                (Type::None, Some(t)) => Type::Optional(Box::new(t.clone())),
                _ => new_ty,
            };
            self.add_variable(name.to_string(), ty, span);
        }
    }

    /// After a value of type `got` was stored in `path`, only a part of its union `declared` is left.
    pub(super) fn note_member(&mut self, path: &str, declared: &Type, got: &Type) {
        let Some(members) = declared.not_none().members() else {
            return;
        };
        let got = self.store.deep_resolve(got);
        let kept: Vec<&Type> = match &got {
            Type::Union(ts) => ts.iter().filter_map(|t| self.typed.member_for(members, t)).collect(),
            Type::None | Type::Optional(_) | Type::Var(_) | Type::Unknown => return,
            t => self.typed.member_for(members, t).into_iter().collect(),
        };
        if kept.is_empty() {
            return;
        }
        for m in members.iter().filter(|m| !kept.contains(m)) {
            self.cur_narrowed.insert((path.to_string(), Fact::IsNot(m.clone())));
        }
    }

    pub(super) fn check_assign_compat(
        &mut self,
        expected: &Type,
        got: &Type,
        expr: &Expr,
        help: Option<String>,
    ) {
        let got = &self.out_of_any(expr, expected, got.clone());
        let inner = self.as_dict(expr, expected, got);
        let got = inner.as_ref().unwrap_or(got);
        if let Err((a, b)) = self.compat(expected, got) {
            let ad = self.store.deep_resolve(&a).display();
            let bd = self.store.deep_resolve(&b).display();
            let mut d = Diagnostic::new(format!("expected `{}`, got `{}`", ad, bd), expr.span);
            if let Some(h) = help {
                d = d.with_help(h);
            } else if let (Type::Protocol(pname), Type::Class(cname)) =
                (self.store.deep_resolve(&a), self.store.deep_resolve(&b))
            {
                if let Err(reason) = self.class_conforms_to_protocol(&cname, &pname) {
                    d = Diagnostic::new(
                        format!(
                            "`{}` does not implement protocol `{}` ({})",
                            cname, pname, reason
                        ),
                        expr.span,
                    );
                }
            } else if matches!(self.store.deep_resolve(&b), Type::Optional(_)) {
                d = d.with_help_from(self.none_help(expr));
            } else if let Some(help) = union_help(expr, &self.store.deep_resolve(&b)) {
                d = d.with_help(help);
            }
            self.diags.push(d);
        }
    }

    /// The type of `e` in `except types as e`: a class if they all have it as a base.
    fn caught_type(&self, types: &[(String, Span)]) -> Type {
        let first = types.first().filter(|(t, _)| self.typed.classes.contains_key(t));
        let line = first.map(|(t, _)| self.typed.line_of(t)).unwrap_or_default();
        let shared = line.into_iter().find(|c| types.iter().all(|(t, _)| self.typed.is_subtype(t, c)));
        shared.map_or(Type::Exception, Type::Class)
    }

    /// Checks the `X` of `raise X`: an exception class, or an exception.
    fn check_raised(&mut self, e: &Expr) {
        if matches!(&e.kind, ExprKind::Name(n) if self.typed.is_plain_exception(n)) {
            return;
        }
        let ty = self.check_expr(e, None, false);
        let ty = self.store.deep_resolve(&ty);
        if ty != Type::Unknown && !self.typed.is_raisable(&ty) {
            let mut d = Diagnostic::new("can only raise exceptions", e.span);
            if ty.not_none() != &ty && self.typed.is_raisable(ty.not_none()) {
                d = d.with_help_from(self.none_help(e));
            }
            self.diags.push(d);
        }
    }

    /// Checks the `X` of `raise ... from X`.
    fn check_cause(&mut self, cause: &Expr) {
        match &cause.kind {
            ExprKind::None => {}
            ExprKind::Name(n) if self.typed.is_plain_exception(n) => {}
            _ => {
                let ty = self.check_expr(cause, None, false);
                let ty = self.store.deep_resolve(&ty);
                if ty != Type::Unknown && !self.typed.is_raisable(&ty) {
                    self.diags.push(
                        Diagnostic::new("the cause after `from` must be an exception or `None`", cause.span)
                            .with_help("use the name after `as`: `except ValueError as e:`"),
                    );
                }
            }
        }
    }

    pub(super) fn check_stmt(&mut self, stmt: &Stmt) {
        if self.store_keys(stmt) {
            return;
        }
        match &stmt.kind {
            StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) => {}
            StmtKind::Break => {
                if let Some(l) = self.cur_loops.last_mut() {
                    l.breaks.push(self.cur_narrowed.clone());
                }
            }
            StmtKind::Continue => {
                if let Some(l) = self.cur_loops.last_mut() {
                    l.continues.push(self.cur_narrowed.clone());
                }
            }
            StmtKind::Raise(opt, cause) => {
                match opt {
                    None => {
                        if self.cur_except_depth == 0 {
                            self.diags.push(Diagnostic::new(
                                "bare `raise` is only allowed inside `except`",
                                stmt.span,
                            ));
                        }
                    }
                    Some(e) => self.check_raised(e),
                }
                if let Some(cause) = cause {
                    self.check_cause(cause);
                }
            }
            StmtKind::Assert { cond, msg } => {
                let (yes, _) = self.check_condition_facts(cond);
                if let Some(m) = msg {
                    let mt = self.check_expr(m, Some(&Type::Str), false);
                    let rmt = self.store.deep_resolve(&mt);
                    if rmt != Type::Str && rmt != Type::Unknown {
                        self.diags.push(Diagnostic::new(
                            "assert message must be a `str`",
                            m.span,
                        ));
                    }
                }
                self.cur_narrowed.extend(yes);
            }
            StmtKind::Delete(targets) => {
                if self.check_any_delete(stmt, targets) || self.check_subscript_delete(stmt, targets) {
                    return;
                }
                for t in targets {
                    match &t.kind {
                        ExprKind::Index { value, index } => {
                            let vt = self.check_expr(value, None, false);
                            let rv = self.store.deep_resolve(&vt);
                            match rv {
                                Type::List(_) => {
                                    let it = self.check_expr(index, Some(&Type::Int), false);
                                    self.check_assign_compat(&Type::Int, &it, index, None);
                                }
                                Type::Dict(k, _) => {
                                    let kt = self.check_expr(index, Some(&k), false);
                                    let kt = self.wrap_any(index, &k, kt);
                                    let kt = self.out_of_any(index, &k, kt);
                                    if let Err((a, b)) = self.store.unify(&k, &kt) {
                                        self.diags.push(Diagnostic::new(
                                            format!(
                                                "expected dict key `{}`, got `{}`",
                                                self.store.deep_resolve(&a).display(),
                                                self.store.deep_resolve(&b).display()
                                            ),
                                            index.span,
                                        ));
                                    }
                                }
                                Type::Unknown => {
                                    self.check_expr(index, None, false);
                                }
                                other => {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "`del` is only supported on `list` and `dict`, not `{}`",
                                            other.display()
                                        ),
                                        t.span,
                                    ));
                                }
                            }
                        }
                        // The name is gone. `check::assign` finds uses after it.
                        ExprKind::Name(n) if self.lookup_declared(n).is_some() && !crate::scope::is_global(n) => {
                            self.check_expr(t, None, false);
                        }
                        _ => {
                            self.diags.push(Diagnostic::new(
                                "can only `del` local variables and items of a list or dict (`del xs[i]`, `del d[k]`)",
                                t.span,
                            ));
                        }
                    }
                }
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                let before = self.cur_narrowed.clone();
                let loop_ends = self
                    .cur_loops
                    .last()
                    .map_or((0, 0), |l| (l.breaks.len(), l.continues.len()));
                self.lost_facts.push(Facts::new());
                for s in body {
                    self.check_stmt(s);
                }
                // An error can happen anywhere in the body.
                let at_error: Facts =
                    before.difference(self.lost_facts.last().unwrap()).cloned().collect();
                for s in else_body.iter().flatten() {
                    self.check_stmt(s);
                }
                // What holds at the end of each part that goes on after the `try`.
                let mut ends = Vec::new();
                if !body_always_exits(body)
                    && !else_body.as_ref().is_some_and(|b| body_always_exits(b))
                {
                    ends.push(self.cur_narrowed.clone());
                }
                for h in handlers {
                    for (tname, tspan) in &h.types {
                        if !self.is_exception_class(tname) {
                            self.diags.push(Diagnostic::new(
                                format!("`{}` is not an exception class", tname),
                                *tspan,
                            ));
                        }
                    }
                    self.cur_narrowed = at_error.clone();
                    self.cur_except_depth += 1;
                    if let Some((ename, eid, espan)) = &h.name {
                        let ty = self.caught_type(&h.types);
                        self.typed.node_types.insert(*eid, ty.clone());
                        self.bind_var(ename, ty, *espan, false);
                    }
                    for s in &h.body {
                        self.check_stmt(s);
                    }
                    self.cur_except_depth -= 1;
                    if !body_always_exits(&h.body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                }
                let lost = self.lost_facts.pop().unwrap_or_default();
                let anywhere: Facts = before.difference(&lost).cloned().collect();
                let mut after = common_facts(ends).unwrap_or_else(|| anywhere.clone());
                if let Some(fb) = finally_body {
                    self.cur_narrowed = anywhere;
                    self.lost_facts.push(Facts::new());
                    for s in fb {
                        self.check_stmt(s);
                    }
                    // The `finally` also runs on the way out of a `break` or `continue`.
                    let lost = self.lost_facts.pop().unwrap_or_default();
                    after.retain(|f| !lost.contains(f));
                    after.extend(self.cur_narrowed.iter().cloned());
                    if let Some(l) = self.cur_loops.last_mut() {
                        let breaks = l.breaks.iter_mut().skip(loop_ends.0);
                        for facts in breaks.chain(l.continues.iter_mut().skip(loop_ends.1)) {
                            facts.retain(|f| !lost.contains(f));
                        }
                    }
                }
                self.cur_narrowed = after;
            }
            StmtKind::Match { subject, arms } => {
                let subj_ty = self.check_expr(subject, None, false);
                let subj_resolved = self.store.deep_resolve(&subj_ty);
                if subj_resolved == Type::Any {
                    return self.check_any_match(stmt, subject, arms);
                }
                let mut before = self.cur_narrowed.clone();
                // What holds at the end of each arm that goes on after the `match`.
                let mut ends = Vec::new();
                let path = field_path(subject).filter(|p| p != "self");
                let mut rest = subj_resolved.clone();
                for (i, arm) in arms.iter().enumerate() {
                    self.cur_narrowed = before.clone();
                    let mut binds = Vec::new();
                    let mut seen_binds = HashSet::new();
                    let (yes, no) = self.arm_facts(path.as_deref(), &subj_resolved, &arms[..=i]);
                    self.cur_narrowed.extend(yes);
                    before.extend(no);
                    self.check_pattern(
                        &arm.pattern,
                        &rest,
                        &mut binds,
                        &mut seen_binds,
                    );
                    rest = self.uncovered(&subj_resolved, &arms[..=i]);
                    for (bname, bty, bspan) in binds {
                        self.lose_facts(|(n, _)| *n == bname || is_inside(n, &bname));
                        if let Some(existing) = self.variables(&bname).get(&bname).cloned() {
                            if let Err((a, b)) = self.compat(&existing, &bty) {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "pattern binding `{}` has type `{}`, expected `{}`",
                                        bname,
                                        self.store.deep_resolve(&b).display(),
                                        self.store.deep_resolve(&a).display()
                                    ),
                                    bspan,
                                ));
                            }
                        } else {
                            self.add_variable(bname, bty, bspan);
                        }
                    }
                    if let Some(g) = &arm.guard {
                        self.lost_facts.push(Facts::new());
                        let _ = self.check_expr(g, Some(&Type::Bool), true);
                        let lost = self.lost_facts.pop().unwrap_or_default();
                        before.retain(|f| !lost.contains(f));
                        let (yes, _) = self.known_facts(g);
                        self.cur_narrowed.extend(yes.difference(&lost).cloned());
                    }
                    for s in &arm.body {
                        self.check_stmt(s);
                    }
                    if !body_always_exits(&arm.body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                }
                self.cur_narrowed = common_facts(ends).unwrap_or(before);
                self.check_match_exhaustive(&subj_resolved, arms, stmt.span);
            }
            StmtKind::With {
                ctx_expr,
                var,
                body,
            } => {
                let ct = self.check_expr(ctx_expr, None, false);
                let rc = self.store.deep_resolve(&ct);
                let enter_ty = match &rc {
                    Type::File | Type::BinaryFile => rc.clone(),
                    Type::Mutex(inner) => (**inner).clone(),
                    Type::Class(cn) | Type::GenericClass(cn, _) => {
                        let ek = format!("{}::__enter__", cn);
                        let xk = format!("{}::__exit__", cn);
                        if !self.typed.func_sigs.contains_key(&ek)
                            || !self.typed.func_sigs.contains_key(&xk)
                        {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "class `{}` used in `with` must define `__enter__(self)` and `__exit__(self, exc_type, exc, tb)`",
                                    cn
                                ),
                                ctx_expr.span,
                            ));
                            Type::Unknown
                        } else {
                            self.ensure_checked(&ek, ctx_expr.span);
                            self.ensure_checked(&xk, ctx_expr.span);
                            let esig = self.typed.func_sigs.get(&ek).unwrap().clone();
                            let xsig = self.typed.func_sigs.get(&xk).unwrap().clone();
                            if !esig.params.is_empty() || !matches!(xsig.params.len(), 0 | 3) {
                                self.diags.push(
                                    Diagnostic::new("`__enter__` or `__exit__` has the wrong parameters", ctx_expr.span)
                                        .with_help("write `__enter__(self)` and `__exit__(self, exc_type, exc, tb)`"),
                                );
                            }
                            let gives = self.store.deep_resolve(&xsig.ret);
                            if !matches!(gives.not_none(), Type::Bool | Type::None | Type::Unknown) {
                                let msg = format!("`__exit__` must return a bool or nothing, not `{}`", gives.display());
                                self.diags.push(Diagnostic::new(msg, ctx_expr.span));
                            }
                            let mut ret = self.store.deep_resolve(&esig.ret);
                            if var.is_some() && self.fn_defs.get(&ek).is_some_and(|f| only_returns_self(f)) {
                                self.typed.with_self.insert(ctx_expr.id);
                                ret = rc.clone();
                            }
                            if let Type::GenericClass(_, targs) = &rc {
                                if let Some(ci) = self.typed.classes.get(cn) {
                                    let subst: HashMap<String, Type> = ci
                                        .type_params
                                        .iter()
                                        .zip(targs.iter())
                                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                                        .collect();
                                    ret = subst_type_params(&ret, &subst);
                                }
                            }
                            ret
                        }
                    }
                    Type::Any if self.has_python => Type::Any,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("cannot use `{}` in `with` statement", other.display()),
                            ctx_expr.span,
                        ));
                        Type::Unknown
                    }
                };
                if let Some((vname, vid, vspan)) = var {
                    self.typed.node_types.insert(*vid, enter_ty.clone());
                    self.bind_var(vname, enter_ty, *vspan, false);
                }
                // `__enter__` and `__exit__` may change the object.
                let object = field_path(ctx_expr);
                if let Some(path) = &object {
                    self.lose_fields(path);
                }
                if let (Some(path), Some((name, ..)), true) = (&object, var, self.typed.with_self.contains(&ctx_expr.id)) {
                    let mut other = None;
                    crate::ast::walk_stmts(body, &mut |e| {
                        if field_path(e).as_ref() == Some(path) {
                            other.get_or_insert(e.span);
                        }
                    });
                    if let Some(span) = other.filter(|_| name != path) {
                        let msg = format!("inside this `with`, `{}` is called `{}`", path, name);
                        self.diags.push(Diagnostic::new(msg, span).with_help(format!("use `{}` here", name)));
                    }
                }
                for s in body {
                    self.check_stmt(s);
                }
                if let Some(path) = &object {
                    self.lose_fields(path);
                }
            }
            StmtKind::Expr(e) => {
                // Bare string literal is a docstring and ignored.
                if matches!(e.kind, ExprKind::Str(_)) {
                    return;
                }
                self.check_expr(e, None, false);
            }
            StmtKind::Return(Some(e)) if self.cur_yield_ty.is_some() => {
                self.diags.push(
                    Diagnostic::new("a function with `yield` can't return a value", e.span)
                        .with_help("write just `return` to stop, or `yield` the value first"),
                );
            }
            StmtKind::Return(opt) => {
                if let Some(e) = opt {
                    self.cur_saw_return_value = true;
                    let ret_expected = self.store.deep_resolve(&self.cur_ret_ty);
                    let hint = if !ret_expected.has_unresolved_var() && ret_expected != Type::Unknown {
                        Some(ret_expected.clone())
                    } else {
                        None
                    };
                    let got = self.check_stored(e, hint.as_ref());
                    let got = self.as_dict(e, &ret_expected, &got).unwrap_or(got);
                    if let Err((a, b)) = self.compat(&self.cur_ret_ty.clone(), &got) {
                        let ad = self.store.deep_resolve(&a).display();
                        let bd = self.store.deep_resolve(&b).display();
                        let help = union_help(e, &self.store.deep_resolve(&got));
                        let d = Diagnostic::new(
                            format!("expected return type `{}`, got `{}`", ad, bd),
                            e.span,
                        );
                        self.diags.push(d.with_help_from(help.filter(|_| !bd.contains("None"))));
                    }
                } else {
                    if self.cur_ret_annotated {
                        let re = self.store.resolve(&self.cur_ret_ty);
                        if re != Type::None && !matches!(re, Type::Optional(_)) && re != Type::Unknown {
                            self.diags.push(Diagnostic::new(
                                format!("expected return value of type `{}`", re.display()),
                                stmt.span,
                            ));
                        }
                    } else {
                        let _ = self.store.unify(&self.cur_ret_ty, &Type::None);
                    }
                }
            }
            StmtKind::Assign { target, ann, value } => {
                self.check_frozen(target);
                if ann.is_none()
                    && (self.check_any_set(stmt, target, value) || self.check_python_setattr(stmt, target, value) || self.check_property_assign(stmt, target, value) || self.check_subscript_assign(stmt, target, value))
                {
                    return;
                }
                let ann_ty = ann.as_ref().map(|a| self.resolve_type_ann(a));
                // `y = x` tells the same about `y` as was known about `x`.
                let mut copied: Vec<(String, Fact)> = Vec::new();
                if let (ExprKind::Name(to), ExprKind::Name(from), None) =
                    (&target.kind, &value.kind, ann)
                {
                    if self.widened_fns.contains(&self.cur_fn_id) {
                        let facts = self.cur_narrowed.iter().filter(|(n, _)| n == from);
                        copied = facts.map(|(_, f)| (to.clone(), f.clone())).collect();
                        copied.retain(|(_, f)| matches!(f, Fact::IsClass(_) | Fact::IsNot(_)));
                    }
                }
                let want = ann_ty.clone().or_else(|| self.target_type(target));
                let mut val_ty = self.check_stored(value, want.as_ref());
                if ann_ty.is_none() {
                    val_ty = self.unpack_value(target, value, val_ty);
                }
                let is_int_lit = matches!(value.kind, ExprKind::Int(_));

                if let Some(at) = ann_ty {
                    self.check_assign_compat(&at, &val_ty, value, None);
                    self.assign_target(target, at.clone(), value.span, is_int_lit);
                    if let Some(path) = field_path(target) {
                        self.note_member(&path, &at, &val_ty);
                        if at.not_none().members().is_some()
                            && matches!(at, Type::Optional(_))
                            && !matches!(self.store.deep_resolve(&val_ty), Type::None | Type::Optional(_) | Type::Unknown)
                        {
                            self.cur_narrowed.insert((path, Fact::NotNone));
                        }
                    }
                } else {
                    self.assign_target(target, val_ty, value.span, is_int_lit);
                }
                self.cur_narrowed.extend(copied);
            }
            StmtKind::Declare(name, ann, span) => {
                let ty = self.resolve_type_ann(ann);
                self.bind_var(name, ty, *span, false);
            }
            StmtKind::AugAssign { target, op, value } => {
                self.check_frozen(target);
                if self.check_subscript_change(stmt, target, *op, value) {
                    return;
                }
                if self.property_target(target).is_some() {
                    let read = crate::inherit::clone_expr_fresh(target, &mut self.next_synthetic);
                    let kind = ExprKind::Binary {
                        op: op.binary(),
                        left: Box::new(read),
                        right: Box::new(value.clone()),
                    };
                    let value = Expr { id: self.synthetic_id(), kind, span: stmt.span };
                    self.check_property_assign(stmt, target, &value);
                    return;
                }
                if self.check_any_assign(stmt, *op, target, value) {
                    return;
                }
                let tgt_ty = self.check_expr(target, None, false);
                let val_ty = self.check_expr(value, None, false);
                if let Some(path) = field_path(target) {
                    self.lose_fields(&path);
                }
                let rt = self.store.deep_resolve(&tgt_ty);
                let rv = self.store.deep_resolve(&val_ty);
                if rt == Type::Unknown || rv == Type::Unknown {
                    return;
                }
                if self.check_tuple_assign(stmt, *op, (target, &rt), (value, &rv)) {
                    return;
                }
                if self.check_operator_assign(stmt, *op, (target, &rt), (value, &rv)) {
                    return;
                }
                if self.check_number_assign(stmt, *op, (target, &rt), (value, &rv)) {
                    return;
                }
                match (op, &rt, &rv) {
                    (AugOp::Add, Type::Str, Type::Str) | (AugOp::Add, Type::Bytes, Type::Bytes) => {}
                    (AugOp::Add, Type::List(a), Type::List(b)) => {
                        if self.store.unify(a, b).is_err() {
                            self.diags.push(Diagnostic::new(
                                format!("can't extend `{}` with `{}`", rt.display(), rv.display()),
                                stmt.span,
                            ));
                        }
                    }
                    (_, Type::Set(a), Type::Set(b))
                        if matches!(op, AugOp::Sub | AugOp::BitOr | AugOp::BitXor | AugOp::BitAnd) =>
                    {
                        if self.store.unify(a, b).is_err() {
                            self.diags.push(Diagnostic::new(
                                format!("can't combine `{}` and `{}`", rt.display(), rv.display()),
                                stmt.span,
                            ));
                        }
                    }
                    (AugOp::BitOr, Type::Dict(..), Type::Dict(..)) => {
                        self.merged_dict((target.span, &rt), (value.span, &rv));
                    }
                    (_, Type::Int, Type::Int) => {
                        if *op == AugOp::Div {
                            self.diags.push(Diagnostic::new(
                                "`int` cannot hold the `float` result of `/=`".to_string(),
                                stmt.span,
                            ));
                        }
                        if *op == AugOp::Pow && is_negative_int(value) {
                            let msg = "`int` cannot hold the `float` result of a negative power".to_string();
                            self.diags.push(Diagnostic::new(msg, stmt.span));
                        }
                    }
                    (
                        AugOp::Add | AugOp::Sub | AugOp::Mul | AugOp::Div | AugOp::FloorDiv | AugOp::Mod | AugOp::Pow,
                        Type::Float,
                        Type::Int | Type::Float,
                    ) => {}
                    _ => {
                        let help = union_help(target, &rt).or_else(|| union_help(value, &rv));
                        let msg = format!(
                            "can't apply `{}` to `{}` and `{}`",
                            aug_op_str(*op),
                            rt.display(),
                            rv.display()
                        );
                        self.diags.push(Diagnostic::new(msg, stmt.span).with_help_from(help));
                    }
                }
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                if branches.len() == 1
                    && else_body.is_none()
                    && is_name_main_guard(&branches[0].0)
                {
                    for s in &branches[0].1 {
                        self.check_stmt(s);
                    }
                    return;
                }
                let mut false_acc = self.cur_narrowed.clone();
                if is_loop_else(&branches[0].0) {
                    let (mut ends, done) = std::mem::take(&mut self.last_loop);
                    let (cond, body) = &branches[0];
                    self.check_expr(cond, None, true);
                    self.cur_narrowed = done.unwrap_or_default();
                    body.iter().for_each(|s| self.check_stmt(s));
                    if !body_always_exits(body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                    self.cur_narrowed = common_facts(ends).unwrap_or(false_acc);
                    return;
                }
                // What holds at the end of each branch that goes on after the `if`.
                let mut ends: Vec<Facts> = Vec::new();
                for (cond, body) in branches {
                    self.cur_narrowed = false_acc.clone();
                    self.lost_facts.push(Facts::new());
                    let (t_facts, f_facts) = self.check_condition_facts(cond);
                    let lost = self.lost_facts.pop().unwrap_or_default();
                    false_acc.retain(|f| !lost.contains(f));
                    self.cur_narrowed.extend(t_facts);
                    for s in body {
                        self.check_stmt(s);
                    }
                    if !body_always_exits(body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                    false_acc.extend(f_facts);
                }
                self.cur_narrowed = false_acc.clone();
                for s in else_body.iter().flatten() {
                    self.check_stmt(s);
                }
                if !else_body.as_ref().is_some_and(|b| body_always_exits(b)) {
                    ends.push(self.cur_narrowed.clone());
                }
                self.cur_narrowed = common_facts(ends).unwrap_or(false_acc);
            }
            StmtKind::While { cond, body } => self.check_loop(LoopHead::While(cond), body),
            StmtKind::For { target, iter, body } => {
                let items = self.check_expr(iter, None, false);
                if self.check_iterator_loop(stmt, &items) {
                    return;
                }
                let items = self.as_iterable(iter, items);
                if let Some(new) = self.unpacking_loop(stmt, &items) {
                    self.check_stmt(&new);
                    self.typed.operator_stmts.insert(stmt.id, new);
                    return;
                }
                self.check_loop(LoopHead::For(target, &items, iter.span), body);
            }
        }
    }

    /// Checks a loop. A fact from before the loop holds in the body only if it still holds
    /// whenever the body starts again, so the body is checked again without the others.
    pub(super) fn check_loop(&mut self, head: LoopHead, body: &[Stmt]) {
        let mut assigned = HashSet::new();
        collect_loop_assigned_vars(body, &mut assigned);
        if let LoopHead::For(target, ..) = head {
            collect_for_names(target, &mut assigned);
        }
        let mut known = self.cur_narrowed.clone();
        let can_change = known.iter().any(|(n, _)| assigned.contains(n) || n.contains('.') || is_global(n));
        loop {
            let start = can_change.then(|| self.clone());
            self.cur_loops.push(LoopEnds::default());
            // What holds when the loop ends by itself, if it can.
            let mut done = Some(known.clone());
            match head {
                LoopHead::While(cond) => {
                    self.lost_facts.push(Facts::new());
                    let (yes, no) = self.check_condition_facts(cond);
                    let lost = self.lost_facts.pop().unwrap_or_default();
                    self.cur_narrowed.extend(yes);
                    done = match cond.kind {
                        ExprKind::Bool(true) => None,
                        _ => Some(known.difference(&lost).cloned().chain(no).collect()),
                    };
                }
                LoopHead::For(target, items, span) => {
                    self.bind_for_target(target, items, span);
                }
            }
            for s in body {
                self.check_stmt(s);
            }
            let ends = self.cur_loops.pop().unwrap_or_default();
            let mut again = ends.continues;
            if !body_always_exits(body) {
                again.push(self.cur_narrowed.clone());
            }
            let still: Facts =
                known.iter().filter(|f| again.iter().all(|a| a.contains(f))).cloned().collect();
            match start {
                Some(start) if still.len() < known.len() => {
                    *self = start;
                    self.lose_facts(|f| !still.contains(f));
                    known = still;
                }
                _ => {
                    self.last_loop = (ends.breaks.clone(), done.clone());
                    let exits = ends.breaks.into_iter().chain(done).collect();
                    self.cur_narrowed = common_facts(exits).unwrap_or(known);
                    return;
                }
            }
        }
    }

    /// Declares the variables of a `for` over a value of type `iter_ty`.
    pub(super) fn bind_for_target(&mut self, target: &ForTarget, iter_ty: &Type, span: Span) {
        let item_ty = self.iter_item(iter_ty, span);
        let vars: Vec<(&String, NodeId, Span, Type)> = match target {
            ForTarget::Name(name, id, span) => vec![(name, *id, *span, item_ty)],
            ForTarget::Tuple(items) => {
                let mut r = self.store.deep_resolve(&item_ty);
                if let Type::Var(_) = r {
                    let parts = items.iter().map(|_| self.store.fresh_var()).collect();
                    let _ = self.store.unify(&r, &Type::Tuple(parts));
                    r = self.store.deep_resolve(&r);
                }
                let types = match r {
                    Type::Tuple(ts) if ts.len() == items.len() => ts,
                    Type::Unknown => vec![Type::Unknown; items.len()],
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't unpack `{}` into {} variables",
                                other.display(),
                                items.len()
                            ),
                            span,
                        ));
                        vec![Type::Unknown; items.len()]
                    }
                };
                items.iter().zip(types).map(|((n, id, span), t)| (n, *id, *span, t)).collect()
            }
        };
        for (name, id, span, ty) in vars {
            self.typed.node_types.insert(id, ty.clone());
            self.bind_var(name, ty, span, false);
        }
    }

    /// The type of a place that already exists, so that `self.prices = [1, 2]` can store floats.
    pub(super) fn target_type(&self, target: &Expr) -> Option<Type> {
        let ty = match &target.kind {
            ExprKind::Name(n) => match self.lookup_declared(n) {
                Some(t) => t,
                None => match self.none_first.get(&place_key(target.span))?.clone() {
                    Type::Any => Type::Any,
                    t => Type::Optional(Box::new(t)),
                },
            },
            ExprKind::Attr { value, name } => {
                let (class, args) = match self.target_type(value)? {
                    Type::Class(c) => (c, Vec::new()),
                    Type::GenericClass(c, args) => (c, args),
                    Type::Optional(t) => match *t {
                        Type::Class(c) => (c, Vec::new()),
                        Type::GenericClass(c, args) => (c, args),
                        _ => return None,
                    },
                    _ => return None,
                };
                let info = self.typed.classes.get(&class)?;
                let names = info.type_params.iter().map(|tp| tp.name.clone());
                let field = info.fields.iter().find(|f| f.name == *name)?;
                subst_type_params(&field.ty, &names.zip(args).collect())
            }
            ExprKind::Index { value, .. } => match self.target_type(value)? {
                Type::List(t) | Type::Dict(_, t) => *t,
                _ => return None,
            },
            ExprKind::Tuple(items) => {
                let parts = items.iter().map(|t| self.target_type(t).unwrap_or(Type::Unknown));
                Type::Tuple(parts.collect())
            }
            _ => return None,
        };
        let ty = self.store.deep_resolve(&ty);
        // New variables in a tuple have no type yet.
        let is_tuple = matches!(target.kind, ExprKind::Tuple(_));
        (is_tuple || !ty.has_unresolved_var()).then_some(ty)
    }

    pub(super) fn assign_target(&mut self, target: &Expr, val_ty: Type, span: Span, is_int_lit: bool) {
        match &target.kind {
            ExprKind::Name(name) => {
                self.bind_var(name, val_ty.clone(), target.span, is_int_lit);
                let final_ty = self
                    .lookup_declared(name)
                    .unwrap_or_else(|| val_ty.clone());
                self.typed.node_types.insert(target.id, final_ty);
            }
            ExprKind::Tuple(elts) => {
                let rv = self.store.deep_resolve(&val_ty);
                match rv {
                    Type::Tuple(ts) if ts.len() == elts.len() => {
                        for (e, t) in elts.iter().zip(ts) {
                            self.assign_target(e, t, span, false);
                        }
                    }
                    Type::Unknown => {
                        for e in elts {
                            self.assign_target(e, Type::Unknown, span, false);
                        }
                    }
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't unpack `{}` into {} targets",
                                other.display(),
                                elts.len()
                            ),
                            target.span,
                        ));
                        for e in elts {
                            self.assign_target(e, Type::Unknown, span, false);
                        }
                    }
                }
            }
            ExprKind::Attr { .. } | ExprKind::Index { .. } => {
                if self.property_target(target).is_some() {
                    self.diags.push(
                        Diagnostic::new("a property can't be set together with other variables", target.span)
                            .with_help("set it on a line of its own"),
                    );
                    return;
                }
                if let ExprKind::Index { value, index } = &target.kind {
                    let vt = self.check_expr(value, None, false);
                    let rvt = self.store.deep_resolve(&vt);
                    match rvt {
                        Type::List(elem) => {
                            let it = self.check_expr(index, Some(&Type::Int), false);
                            self.check_assign_compat(&Type::Int, &it, index, None);
                            let _ = self.compat(&elem, &val_ty).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    span,
                                ));
                            });
                            self.typed
                                .node_types
                                .insert(target.id, self.store.resolve(&elem));
                        }
                        Type::Dict(k, v) => {
                            let kt = self.check_expr(index, Some(&k), false);
                            let kt = self.wrap_any(index, &k, kt);
                            let kt = self.out_of_any(index, &k, kt);
                            if !self.is_key(&self.store.deep_resolve(&kt))
                                && self.store.deep_resolve(&kt) != Type::Unknown
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "dict key must be `int`, `str`, or `bool`, not `{}`",
                                        self.store.deep_resolve(&kt).display()
                                    ),
                                    index.span,
                                ));
                            }
                            let _ = self.store.unify(&k, &kt).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected dict key `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    index.span,
                                ));
                            });
                            let _ = self.compat(&v, &val_ty).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected dict value `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    span,
                                ));
                            });
                            self.typed
                                .node_types
                                .insert(target.id, self.store.resolve(&v));
                        }
                        Type::Str | Type::Bytes => {
                            let what = if rvt == Type::Str { "strings are" } else { "`bytes` are" };
                            self.diags.push(Diagnostic::new(
                                format!("{} immutable; can't assign to an index", what),
                                target.span,
                            ));
                        }
                        Type::Unknown => {}
                        other => {
                            self.diags.push(Diagnostic::new(
                                format!("can't assign to index of `{}`", other.display()),
                                target.span,
                            ));
                        }
                    }
                } else {
                    let tgt_ty = self.check_declared(target);
                    let rt = self.store.deep_resolve(&tgt_ty);
                    let rv = self.store.deep_resolve(&val_ty);
                    if rt != Type::Unknown && rv != Type::Unknown && !(rt == Type::Float && rv == Type::Int) {
                        if let Err((a, b)) = self.compat(&tgt_ty, &val_ty) {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "expected `{}`, got `{}`",
                                    self.store.deep_resolve(&a).display(),
                                    self.store.deep_resolve(&b).display()
                                ),
                                span,
                            ));
                        }
                    }
                    if let Some(path) = field_path(target) {
                        self.lose_fields(&path);
                        self.lose_facts(|(n, _)| *n == path);
                        // The item type of a new `[]` is known only now.
                        let rv = self.store.deep_resolve(&val_ty);
                        let is_set = !matches!(
                            rv,
                            Type::None | Type::Optional(_) | Type::Var(_) | Type::Unknown
                        );
                        if matches!(rt, Type::Optional(_)) && is_set {
                            self.cur_narrowed.insert((path.clone(), Fact::NotNone));
                        }
                        self.note_member(&path, &rt, &val_ty);
                    }
                }
            }
            _ => {
                self.diags.push(Diagnostic::new(
                    "invalid assignment target",
                    target.span,
                ));
            }
        }
    }
}

fn place_key(span: Span) -> (usize, usize, usize) {
    (span.file as usize, span.line, span.col)
}
