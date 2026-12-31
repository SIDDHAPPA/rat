//! Checking expressions.

use super::*;

impl<'a> Checker<'a> {
    /// The type of the items a comprehension makes.
    /// The type of a value that is `a` or `b`, such as `x if ok else y`.
    /// The class above the objects `values`, if they aren't all of one class.
    fn common_type<'e>(&self, values: impl IntoIterator<Item = &'e Expr>) -> Option<Type> {
        let mut types: Vec<Type> = Vec::new();
        for v in values {
            let ty = self.store.deep_resolve(self.typed.node_types.get(&v.id)?);
            if !types.contains(&ty) {
                types.push(ty);
            }
        }
        if types.len() < 2 {
            return None;
        }
        let line = match &types[0] {
            Type::Class(c) => self.typed.line_of(c),
            _ => Vec::new(),
        };
        for c in line {
            if types.iter().all(|t| matches!(t, Type::Class(t) if self.typed.is_subtype(t, &c))) {
                return Some(Type::Class(c));
            }
        }
        if types.contains(&Type::Any) {
            return Some(Type::Any);
        }
        if let Some(any_length) = types.iter().find(|t| matches!(t, Type::Items(_))) {
            return types.iter().all(|t| self.typed.converts(t, any_length)).then(|| any_length.clone());
        }
        types.iter().all(|t| self.typed.is_raisable(t)).then_some(Type::Exception)
    }

    pub(super) fn either_type(&mut self, expected: Option<&Type>, a: &Type, b: &Type, span: Span) -> Type {
        let (ra, rb) = (self.store.deep_resolve(a), self.store.deep_resolve(b));
        if ra == Type::Unknown || rb == Type::Unknown {
            return if ra == Type::Unknown { rb } else { ra };
        }
        if let Some(mut want) = expected.map(|t| self.store.deep_resolve(t)) {
            // If neither side can be None, the variable isn't None after the assignment.
            let maybe_none = |t: &Type| matches!(t, Type::None | Type::Optional(_));
            if let (Type::Optional(t), false) = (&want, maybe_none(&ra) || maybe_none(&rb)) {
                want = (**t).clone();
            }
            // New variables in `a, b = (1, 2) if c else (3, 4)` have no type yet.
            let is_new = matches!(&want, Type::Tuple(ts) if ts.contains(&Type::Unknown));
            let is_known = !is_new && !matches!(want, Type::Unknown | Type::Var(_));
            if is_known && self.compat(&want, &ra).is_ok() && self.compat(&want, &rb).is_ok() {
                return self.store.deep_resolve(&want);
            }
        }
        let is_number = |t: &Type| matches!(t, Type::Int | Type::Float);
        if ra == rb {
            return ra;
        }
        if !(is_number(&ra) && is_number(&rb)) {
            let joined = match (&ra, &rb) {
                (Type::None, t) | (t, Type::None) => match t {
                    Type::Optional(_) => Some(t.clone()),
                    _ => Some(Type::Optional(Box::new(t.clone()))),
                },
                (Type::Optional(_), _) => self.compat(&ra, &rb).ok(),
                (_, Type::Optional(_)) => self.compat(&rb, &ra).ok(),
                (Type::Class(x), Type::Class(y)) => {
                    self.typed.line_of(x).into_iter().find(|c| self.typed.is_subtype(y, c)).map(Type::Class)
                }
                (_, Type::Protocol(_) | Type::Union(_)) => self.compat(&rb, &ra).ok(),
                _ => self.compat(&ra, &rb).ok(),
            };
            if let Some(t) = joined {
                return self.store.deep_resolve(&t);
            }
        }
        let mut d = Diagnostic::new(
            format!(
                "the two sides of this `if`-`else` have different types: `{}` and `{}`",
                ra.display(),
                rb.display()
            ),
            span,
        );
        if is_number(&ra) && is_number(&rb) {
            d = d.with_help("make both `float`, e.g. `1.0` or `float(n)`");
        } else if let Some(t) = mixed_type(&ra, &rb) {
            d = d.with_help(format!("if it can be both, give the variable the type `{}`", t));
        }
        self.diags.push(d);
        Type::Unknown
    }

    pub(super) fn check_comprehension(
        &mut self,
        elt: &Expr,
        target: &ForTarget,
        iter: &Expr,
        cond: Option<&Expr>,
        expected: Option<&Type>,
    ) -> Type {
        let items = self.check_expr(iter, None, false);
        let items = self.as_iterable(iter, items);
        let items = self.unpack_items(iter, items, target);
        self.bind_for_target(target, &items, iter.span);
        let (ty, lost) = self.with_facts(Facts::new(), |c| {
            if let Some(cond) = cond {
                let (yes, _) = c.check_condition_facts(cond);
                c.cur_narrowed.extend(yes);
            }
            c.check_comp_item(elt, expected)
        });
        if !lost.is_empty() {
            // The code runs once per item, so what it makes untrue doesn't hold inside it either.
            self.with_facts(Facts::new(), |c| {
                if let Some(cond) = cond {
                    let (yes, _) = c.check_condition_facts(cond);
                    c.cur_narrowed.extend(yes);
                }
                c.check_comp_item(elt, expected)
            });
        }
        ty
    }

    /// Checks the item of a comprehension, or the other `for`s in it.
    fn check_comp_item(&mut self, elt: &Expr, expected: Option<&Type>) -> Type {
        let ExprKind::Generator { elt: inner, target, iter, cond } = &elt.kind else {
            return self.check_part(elt, expected);
        };
        let ty = self.check_comprehension(inner, target, iter, cond.as_deref(), expected);
        self.typed.node_types.insert(elt.id, Type::List(Box::new(ty.clone())));
        ty
    }

    /// Checks a part of a tuple or comprehension. If it fits the `expected` type, that is its
    /// type there, so that `(B(), 1)` can be a `tuple[A, int]`.
    pub(super) fn check_part(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let got = self.check_stored(expr, expected);
        let want = expected.map(|t| self.store.deep_resolve(t));
        match want {
            Some(want) if !want.has_unresolved_var() && want != Type::Unknown => {
                match self.compat(&want, &got) {
                    Ok(_) => want,
                    Err(_) => got,
                }
            }
            _ => got,
        }
    }

    pub(super) fn check_expr(&mut self, expr: &Expr, expected: Option<&Type>, in_cond: bool) -> Type {
        if let Some(t) = self.known_types.get(&expr.id) {
            return t.clone();
        }
        // `[1]` as a `list[float] | None` is a list of floats.
        let mut mixed = None;
        if self.mixes && matches!(expr.kind, ExprKind::Dict(_) | ExprKind::List(_)) {
            let is_open = |t: &Type| matches!(self.store.deep_resolve(t), Type::Var(_) | Type::Unknown);
            if expected.is_none_or(is_open) {
                let errors = self.diags.len();
                mixed = self.json_type(&[expr]);
                self.diags.truncate(errors);
            }
        }
        if expected.is_some_and(|t| self.has_any_type && self.is_any(t)) {
            mixed = self.literal_for_any(expr);
        }
        let expected = mixed.as_ref().or(expected);
        let inner = match (expected.map(|t| self.store.deep_resolve(t)), &expr.kind) {
            (
                Some(Type::Optional(t)),
                ExprKind::List(_)
                | ExprKind::Dict(_)
                | ExprKind::Set(_)
                | ExprKind::Tuple(_)
                | ExprKind::Lambda { .. }
                | ExprKind::ListComp { .. }
                | ExprKind::SetComp { .. }
                | ExprKind::DictComp { .. },
            ) => Some(*t),
            _ => None,
        };
        let expected = inner.as_ref().or(expected);
        // `[]` as an `int | list[float]` is a list of floats.
        let member = expected.map(|t| self.store.deep_resolve(t)).and_then(|t| {
            let is_kind = |m: &&Type| match &expr.kind {
                ExprKind::List(_) | ExprKind::ListComp { .. } => m.is_builtin("list"),
                ExprKind::Dict(_) | ExprKind::DictComp { .. } => m.is_builtin("dict"),
                ExprKind::Set(_) | ExprKind::SetComp { .. } => m.is_builtin("set"),
                ExprKind::Tuple(_) => m.is_builtin("tuple"),
                ExprKind::Lambda { .. } => matches!(m, Type::Fn(_, _)),
                _ => false,
            };
            let fitting: Vec<Type> = t.members()?.iter().filter(is_kind).cloned().collect();
            if fitting.len() > 1 {
                // `{"a": {}}` as a `dict[str, int] | dict[str, dict[str, int]]`
                let errors = self.diags.len();
                let alone = self.check_expr(expr, None, false);
                let alone = self.store.deep_resolve(&alone);
                self.diags.truncate(errors);
                if fitting.contains(&alone) {
                    return Some(alone);
                }
            }
            fitting.into_iter().next()
        });
        let expected = member.as_ref().or(expected);
        let ty = match &expr.kind {
            ExprKind::Int(_) => {
                if matches!(expected.map(|t| self.store.resolve(t)), Some(Type::Float)) {
                    Type::Float
                } else {
                    Type::Int
                }
            }
            ExprKind::Float(_) => Type::Float,
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bytes(_) => Type::Bytes,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::None => Type::None,
            ExprKind::Name(_) | ExprKind::Attr { .. } if self.needs_lambda(expr) => self.as_lambda(expr, expected),
            ExprKind::Name(_) if self.enum_name(expr).is_some() => match self.enum_members(expr) {
                Some(ty) => ty,
                None => {
                    self.diags.push(Diagnostic::new("an enum with fields can't be used as a value", expr.span));
                    Type::Unknown
                }
            },
            ExprKind::Name(name) => self.check_name(name, expr.id, expr.span),
            ExprKind::FString(parts) => {
                if let Some(ty) = self.check_formats(expr, parts) {
                    return ty;
                }
                for p in parts {
                    if let FStringPart::Expr {
                        expr: sub,
                        format_spec,
                        spec_span,
                    } = p
                    {
                        let st = self.check_expr(sub, None, false);
                        if let Some(spec) = format_spec {
                            let mut ty = self.store.deep_resolve(&st);
                            let kind = format_spec::FormatSpec::parse(spec).and_then(|s| s.kind);
                            if ty.is_int_or_float() && matches!(kind, Some('f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%')) {
                                // Python shows an `int` as a `float` here.
                                ty = self.use_as_float(sub);
                            }
                            if let Err(message) = format_spec::check(spec, &ty) {
                                let span = spec_span.unwrap_or(sub.span);
                                self.diags.push(Diagnostic::new(message, span));
                            }
                        }
                    }
                }
                Type::Str
            }
            ExprKind::Await(inner) => {
                let it = self.check_expr(inner, None, false);
                self.lose_global_facts();
                let ri = self.store.deep_resolve(&it);
                match ri {
                    Type::Task(t) => *t,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`await` requires a `Task[T]`, got `{}`", other.display()),
                            inner.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Lambda { params, body } => {
                if let Some(by_reference) = self.is_direct.take() {
                    self.typed.direct_lambdas.insert(expr.id, by_reference);
                }
                let (hint_ps, hint_ret) = match expected.map(|h| self.store.deep_resolve(h)) {
                    Some(Type::Fn(ps, r)) if ps.len() == params.len() => (Some(ps), Some(*r)),
                    _ => (None, None),
                };
                let mut saved_entries: Vec<(String, Option<Type>)> = Vec::new();
                let narrowed_outside = self.cur_narrowed.clone();
                self.cur_narrowed
                    .retain(|(n, _)| params.iter().all(|p| p.name != *n && !is_inside(n, &p.name)));
                let mut param_tys = Vec::new();
                for (i, p) in params.iter().enumerate() {
                    let pty = if let Some(ann) = &p.ann {
                        self.resolve_type_ann(ann)
                    } else if let Some(hps) = &hint_ps {
                        hps[i].clone()
                    } else {
                        self.store.fresh_var()
                    };
                    self.record_type(p.id, pty.clone());
                    let prev = self.cur_locals.insert(p.name.clone(), pty.clone());
                    saved_entries.push((p.name.clone(), prev));
                    param_tys.push(pty);
                }
                let mut ret_ty = self.check_expr(body, hint_ret.as_ref(), false);
                if let Some(wanted) = &hint_ret {
                    ret_ty = self.wrap_any(body, wanted, ret_ty);
                }
                if let Some(hr) = &hint_ret {
                    if let Err((a, b)) = self.compat(hr, &ret_ty) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "expected lambda return type `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            body.span,
                        ));
                    }
                }
                self.cur_narrowed = narrowed_outside;
                for (name, prev) in saved_entries {
                    match prev {
                        Some(t) => {
                            self.cur_locals.insert(name, t);
                        }
                        None => {
                            self.cur_locals.remove(&name);
                        }
                    }
                }
                let mut free = HashSet::new();
                collect_free_vars_expr(body, &mut free);
                // Calling a function that was inside this one takes the variables that it needs.
                let called = free.iter().filter_map(|n| self.typed.func_sigs.get(n));
                let needed: Vec<String> = called.flat_map(|s| s.needs.iter().cloned()).collect();
                free.extend(needed);
                for p in params {
                    free.remove(&p.name);
                }
                let mut captures: Vec<(String, Type)> = Vec::new();
                let mut free_sorted: Vec<String> = free.into_iter().collect();
                free_sorted.sort();
                for fname in free_sorted {
                    if fname == "self" && self.cur_class.is_some() && !self.typed.direct_lambdas.contains_key(&expr.id) {
                        self.diags.push(Diagnostic::new(
                            "cannot capture `self` inside `lambda`; bind needed fields to local variables first",
                            expr.span,
                        ));
                        continue;
                    }
                    // A lambda uses the shared variable itself.
                    if let Some(t) = self.lookup_declared(&fname).filter(|_| !is_global(&fname) || is_shared(&fname)) {
                        captures.push((fname, self.store.deep_resolve(&t)));
                    }
                }
                self.typed.lambda_captures.insert(expr.id, captures);
                self.lambda_spans.insert(expr.id, expr.span);
                Type::Fn(param_tys, Box::new(ret_ty))
            }
            ExprKind::Unary { op, expr: inner } => {
                let it = self.check_expr(inner, None, *op == UnaryOp::Not && in_cond);
                let ri = self.store.deep_resolve(&it);
                let method = match op {
                    UnaryOp::Neg => "__neg__",
                    UnaryOp::Pos => "__pos__",
                    UnaryOp::BitNot => "__invert__",
                    UnaryOp::Not => "",
                };
                if self.defines_method(&ri, method) {
                    let ty =
                        self.check_operator_call(expr.id, (inner, &ri), method, None, expr.span);
                    return self.record_type(expr.id, ty);
                }
                match op {
                    UnaryOp::Not => {
                        if !in_cond && ri != Type::Bool && ri != Type::Unknown {
                            let object = self.copy_expr(inner);
                            let value = self.hidden_call("bool", vec![object]);
                            self.put_instead(inner.id, value);
                        }
                        Type::Bool
                    }
                    UnaryOp::Neg if ri == Type::Any => self.check_any_negative(expr, inner, &ri).unwrap_or(Type::Any),
                    UnaryOp::Pos | UnaryOp::BitNot if self.has_python && ri == Type::Any => {
                        let sign = if *op == UnaryOp::Pos { "pos" } else { "~" };
                        self.check_python_sign(expr, inner, sign, &ri).unwrap_or(Type::Any)
                    }
                    UnaryOp::Neg | UnaryOp::Pos if ri == Type::Bool || ri.is_int_or_float() => {
                        self.known_types.insert(inner.id, ri.clone());
                        let sign = self.new_expr(ExprKind::Int(if *op == UnaryOp::Neg { -1 } else { 1 }), expr.span);
                        let kind = ExprKind::Binary { op: BinOp::Mul, left: inner.clone(), right: Box::new(sign) };
                        let new = self.new_expr(kind, expr.span);
                        let ty = self.put_instead(expr.id, new);
                        self.known_types.remove(&inner.id);
                        ty
                    }
                    UnaryOp::Neg | UnaryOp::Pos => {
                        if ri.is_numeric() || ri == Type::Unknown {
                            ri
                        } else {
                            let sign = if *op == UnaryOp::Neg { "-" } else { "+" };
                            let msg = format!("can't apply unary `{}` to `{}`", sign, ri.display());
                            let d = Diagnostic::new(msg, expr.span);
                            self.diags.push(d.with_help_from(union_help(inner, &ri)));
                            Type::Unknown
                        }
                    }
                    UnaryOp::BitNot => {
                        if ri == Type::Int || ri == Type::Unknown {
                            Type::Int
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("can't apply `~` to `{}`", ri.display()),
                                expr.span,
                            ));
                            Type::Unknown
                        }
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                if !in_cond && matches!(op, BinOp::And | BinOp::Or) {
                    if let Some(ty) = self.check_either(expr, *op, (left, right), expected) {
                        return self.record_type(expr.id, ty);
                    }
                }
                self.check_binary(expr, *op, (left, right), expected, in_cond)
            }
            ExprKind::Compare { left, ops } => {
                if let Some(ty) = self.check_any_chain(expr, left, ops) {
                    return self.record_type(expr.id, ty);
                }
                if let [(op, right)] = ops.as_slice() {
                    if let Some(ty) = self.check_any_compare(expr, left, *op, right) {
                        return self.record_type(expr.id, ty);
                    }
                    if let Some(ty) = self.check_same(expr, left, *op, right) {
                        return self.record_type(expr.id, ty);
                    }
                    if let Some(ty) = self.check_tuple_compare(expr, left, *op, right) {
                        return self.record_type(expr.id, ty);
                    }
                    if let Some(ty) = self.check_contains(expr, left, *op, right) {
                        return self.record_type(expr.id, ty);
                    }
                }
                let is_none_check = matches!(ops.first(), Some((CmpOp::Is | CmpOp::IsNot, _)));
                let mut prev: &Expr = left;
                let mut prev_ty = if is_none_check {
                    self.check_declared(left)
                } else {
                    self.check_expr(left, None, false)
                };
                for (op, rhs) in ops {
                    // `xs == [1, 2]` for an `xs` of type `list[int | str]`.
                    let same = Some(self.store.deep_resolve(&prev_ty))
                        .filter(|t| matches!(op, CmpOp::Eq | CmpOp::NotEq) && t.members().is_none() && holds_union(t));
                    let rhs_ty = self.check_expr(rhs, same.as_ref(), false);
                    if !matches!(op, CmpOp::Is | CmpOp::IsNot | CmpOp::In | CmpOp::NotIn) {
                        // An unannotated lambda parameter or an empty list takes the type it is
                        // compared with.
                        let l = self.store.deep_resolve(&prev_ty);
                        let r = self.store.deep_resolve(&rhs_ty);
                        if l.has_unresolved_var() || r.has_unresolved_var() {
                            let _ = self.store.unify(&l, &r);
                        }
                    }
                    let mut lp = self.store.deep_resolve(&prev_ty);
                    let mut rr = self.store.deep_resolve(&rhs_ty);
                    if let (CmpOp::In | CmpOp::NotIn, Some(list)) = (op, rr.view_as_list()) {
                        rr = list;
                    }
                    if !matches!(op, CmpOp::Is | CmpOp::IsNot) {
                        // `x: int | str = 1` can still be compared with a `str`.
                        let item = match &rr {
                            Type::List(t) | Type::Set(t) | Type::Dict(t, _)
                                if matches!(op, CmpOp::In | CmpOp::NotIn) => (**t).clone(),
                            t => t.clone(),
                        };
                        let fits = match (&item, op) {
                            (Type::Tuple(ts), CmpOp::In | CmpOp::NotIn) => ts.iter().all(|t| self.can_compare(&lp, t)),
                            _ => self.can_compare(&lp, &item),
                        };
                        if !fits {
                            lp = self.widen(prev).unwrap_or(lp);
                            rr = self.widen(rhs).unwrap_or(rr);
                        }
                    }
                    match op {
                        CmpOp::Is | CmpOp::IsNot => {
                            if !matches!(lp, Type::Optional(_) | Type::None | Type::Unknown) {
                                let name_hint = if let ExprKind::Name(n) = &left.kind {
                                    format!("`{}` can never be None", n)
                                } else {
                                    format!("expression of type `{}` can never be None", lp.display())
                                };
                                self.diags.push(Diagnostic::new(name_hint, left.span));
                            }
                        }
                        CmpOp::In | CmpOp::NotIn => match &rr {
                            // `x == item` is fine for each item, such as `None in xs`.
                            Type::List(elem) if is_optional(&lp) != is_optional(elem) && self.can_equal(&lp, elem) => {}
                            Type::List(elem) | Type::Set(elem) => {
                                if !self.can_be_in(&lp, elem) && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't check `{}` in `{}`",
                                            lp.display(),
                                            rr.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Dict(k, _) => {
                                if !self.can_be_in(&lp, k) && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't check `{}` in `{}`",
                                            lp.display(),
                                            rr.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Bytes => {
                                if !matches!(lp, Type::Bytes | Type::Int | Type::Unknown) {
                                    self.diags.push(Diagnostic::new(
                                        format!("`in bytes` requires `bytes` or `int`, not `{}`", lp.display()),
                                        left.span,
                                    ));
                                }
                            }
                            Type::Str => {
                                if lp != Type::Str && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!("`in str` requires `str`, not `{}`", lp.display()),
                                        left.span,
                                    ));
                                }
                            }
                            Type::Tuple(ts) => {
                                if let Some(t) = ts.iter().find(|t| !self.can_equal(&lp, t)) {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't compare `{}` and `{}`",
                                            lp.display(),
                                            t.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Unknown => {}
                            other => {
                                self.diags.push(Diagnostic::new(
                                    format!("can't use `in` on `{}`", other.display()),
                                    rhs.span,
                                ));
                            }
                        },
                        CmpOp::Eq | CmpOp::NotEq => {
                            if lp != Type::Unknown
                                && rr != Type::Unknown
                                && !self.can_equal(&lp, &rr)
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "can't compare `{}` and `{}`",
                                        lp.display(),
                                        rr.display()
                                    ),
                                    rhs.span,
                                ));
                            }
                        }
                        _ => {
                            if lp != Type::Unknown
                                && rr != Type::Unknown
                                && !self.can_compare(&lp, &rr)
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "can't compare `{}` and `{}`",
                                        lp.display(),
                                        rr.display()
                                    ),
                                    rhs.span,
                                ));
                            } else if matches!((&lp, &rr), (Type::Class(x), Type::Class(y))
                                if self.typed.is_subtype(x, y))
                            {
                                self.check_order_op(*op, &rr, rhs.span);
                            } else {
                                self.check_order_op(*op, &lp, rhs.span);
                            }
                        }
                    }
                    prev_ty = self.typed.node_types.get(&rhs.id).cloned().unwrap_or(rhs_ty);
                    prev = rhs;
                }
                Type::Bool
            }
            ExprKind::List(elts) => {
                let elem_hint = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::List(inner)) => Some(*inner),
                    _ => None,
                };
                if elts.is_empty() {
                    let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                    Type::List(Box::new(elem))
                } else {
                    let has_elem_hint = elem_hint.is_some();
                    let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                    let mut saw_float = false;
                    let mut all_num = true;
                    let is_nested = matches!(
                        elem,
                        Type::Fn(_, _) | Type::Tuple(_) | Type::Items(_) | Type::List(_) | Type::Dict(_, _) | Type::Union(_) | Type::Any
                    );
                    let is_union = matches!(elem, Type::Union(_));
                    let pass_hint = if has_elem_hint && is_nested {
                        Some(elem.clone())
                    } else {
                        None
                    };
                    for e in elts {
                        let et = if has_elem_hint {
                            self.check_expr(e, pass_hint.as_ref(), false)
                        } else {
                            self.check_stored(e, None)
                        };
                        let re = self.store.deep_resolve(&et);
                        if re == Type::Float {
                            saw_float = true;
                        }
                        if !re.is_numeric() && re != Type::Unknown {
                            all_num = false;
                        }
                    }
                    let mut has_elem_hint = has_elem_hint;
                    let mut elem = elem;
                    if !has_elem_hint {
                        if let Some(t) = self.common_type(elts) {
                            (elem, has_elem_hint) = (t, true);
                        }
                    }
                    // `[3, 1.5]` keeps its int where the type is `Any`.
                    let is_mixed = elem == Type::Any && elts.iter().any(|e| self.typed.node_types.get(&e.id) != Some(&Type::Float));
                    if all_num && saw_float && !is_union && !is_mixed {
                        let _ = self.store.unify(&elem, &Type::Float);
                        Type::List(Box::new(Type::Float))
                    } else if has_elem_hint {
                        for e in elts {
                            let et = self
                                .typed
                                .node_types
                                .get(&e.id)
                                .cloned()
                                .unwrap_or(Type::Unknown);
                            if let Err((a, b)) = self.compat(&elem, &et) {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "list elements must have the same type: expected `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    e.span,
                                ));
                            }
                        }
                        Type::List(Box::new(self.store.resolve(&elem)))
                    } else {
                        let mut class_list: Vec<String> = Vec::new();
                        for e in elts {
                            let et = self.typed.node_types.get(&e.id).cloned().unwrap_or(Type::Unknown);
                            if let Type::Class(cn) = self.store.deep_resolve(&et) {
                                class_list.push(cn);
                            }
                            if let Err((a, b)) = self.store.unify(&elem, &et) {
                                let ra = self.store.deep_resolve(&a);
                                let rb = self.store.deep_resolve(&b);
                                let mut d = Diagnostic::new(
                                    format!(
                                        "list elements must have the same type: expected `{}`, got `{}`",
                                        ra.display(),
                                        rb.display()
                                    ),
                                    e.span,
                                );
                                if let Some(t) = mixed_type(&ra, &rb) {
                                    d = d.with_help(format!("write `xs: list[{}] = [...]`", t));
                                }
                                if let (Type::Class(ca), Type::Class(cb)) = (&ra, &rb) {
                                    // Find common ancestor if any.
                                    let above = self.typed.classes_above(ca);
                                    if let Some(anc) = above.iter().find(|c| self.typed.is_subtype(cb, c)) {
                                        d = d.with_help(format!("write `xs: list[{}] = [...]`", anc));
                                    }
                                    let _ = &class_list;
                                }
                                self.diags.push(d);
                            }
                        }
                        Type::List(Box::new(self.store.resolve(&elem)))
                    }
                }
            }
            ExprKind::Tuple(elts) => {
                let any_length = expected.map(|t| self.store.deep_resolve(t).not_none().clone());
                let want = match expected.map(|t| self.store.deep_resolve(t)) {
                    _ if matches!(any_length, Some(Type::Items(_))) => match &any_length {
                        Some(Type::Items(t)) => vec![(**t).clone(); elts.len()],
                        _ => Vec::new(),
                    },
                    Some(Type::Tuple(ts)) if ts.len() == elts.len() => ts,
                    Some(Type::Optional(t)) => match *t {
                        Type::Tuple(ts) if ts.len() == elts.len() => ts,
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                let parts: Vec<Type> = elts.iter().enumerate().map(|(i, e)| self.check_part(e, want.get(i))).collect();
                match any_length {
                    // `(1, 2)` where a `tuple[int, ...]` is needed.
                    Some(Type::Items(t)) if parts.iter().all(|p| self.compat(&t, p).is_ok()) => Type::Items(t),
                    _ => Type::Tuple(parts),
                }
            }
            ExprKind::Dict(entries) => {
                let want = expected.map(|t| self.store.deep_resolve(t));
                let (kh, vh) = match want {
                    Some(Type::Dict(k, v)) => (Some(*k), Some(*v)),
                    _ => (None, None),
                };
                let key_ty = kh.unwrap_or_else(|| self.store.fresh_var());
                let common = if vh.is_none() && entries.len() > 1 {
                    let errors = self.diags.len();
                    for (_, v) in entries {
                        if matches!(v.kind, ExprKind::Call { .. } | ExprKind::Name(_)) {
                            self.check_stored(v, None);
                        }
                    }
                    self.diags.truncate(errors);
                    self.common_type(entries.iter().map(|(_, v)| v))
                } else {
                    None
                };
                let val_ty = vh.or(common).unwrap_or_else(|| self.store.fresh_var());
                for (k, v) in entries {
                    let kt = self.check_expr(k, Some(&key_ty), false);
                    let rkt = self.store.deep_resolve(&kt);
                    if rkt != Type::Unknown && !self.is_key(&rkt) {
                        self.push_bad_key("dict key", &rkt, k.span);
                    }
                    if key_ty == Type::Any {
                        self.check_assign_compat(&key_ty, &kt, k, None);
                    } else if let Err((a, b)) = self.store.unify(&key_ty, &kt) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "dict keys must match: expected `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            k.span,
                        ));
                    }
                    let vt = self.check_stored(v, Some(&val_ty));
                    if let Err((a, b)) = self.compat(&val_ty, &vt) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "dict values must match: expected `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            v.span,
                        ));
                    }
                }
                Type::Dict(Box::new(self.store.resolve(&key_ty)), Box::new(self.store.resolve(&val_ty)))
            }
            ExprKind::Set(elts) => {
                let elem_hint = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::Set(inner)) => Some(*inner),
                    _ => None,
                };
                let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                for e in elts {
                    let hint = Some(&elem).filter(|t| matches!(t, Type::Items(_) | Type::Any));
                    let et = self.check_expr(e, hint, false);
                    let re = self.store.deep_resolve(&et);
                    if re != Type::Unknown && !self.is_key(&re) {
                        self.push_bad_key("set item", &re, e.span);
                    } else if elem == Type::Any {
                        self.wrap_any(e, &elem, re);
                    } else if let Err((a, b)) = self.store.unify(&elem, &re) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "expected set item `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            e.span,
                        ));
                    }
                }
                Type::Set(Box::new(self.store.deep_resolve(&elem)))
            }
            ExprKind::DictComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let want = expected.map(|t| self.store.deep_resolve(t));
                let want = match want {
                    Some(Type::Dict(k, v)) => Some(Type::Tuple(vec![*k, *v])),
                    _ => None,
                };
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), want.as_ref());
                let Type::Tuple(kv) = self.store.deep_resolve(&et) else {
                    unreachable!("the parser builds a tuple");
                };
                if kv[0] != Type::Unknown && !self.is_key(&kv[0]) {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "dict key must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                            kv[0].display()
                        ),
                        elt.innermost().children()[0].span,
                    ));
                }
                Type::Dict(Box::new(kv[0].clone()), Box::new(kv[1].clone()))
            }
            ExprKind::Generator {
                elt,
                target,
                iter,
                cond,
            } => {
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), None);
                Type::List(Box::new(et))
            }
            ExprKind::IfElse { cond, then, other } => {
                let (yes, no) = self.check_condition_facts(cond);
                let ((t, o), _) = self.with_facts(Facts::new(), |c| {
                    let (t, _) = c.with_facts(yes, |c| c.check_stored(then, expected));
                    let (o, _) = c.with_facts(no, |c| c.check_stored(other, expected));
                    (t, o)
                });
                self.either_type(expected, &t, &o, expr.span)
            }
            ExprKind::SetComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), None);
                let re = self.store.deep_resolve(&et);
                if re != Type::Unknown && !self.is_key(&re) {
                    self.push_bad_key("set item", &re, elt.span);
                }
                Type::Set(Box::new(re))
            }
            ExprKind::ListComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let want = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::List(t)) => Some(*t),
                    _ => None,
                };
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), want.as_ref());
                Type::List(Box::new(et))
            }
            ExprKind::Index { value, index } => {
                if let Some(e) = self.enum_name(value) {
                    let by_name = crate::enums::by_name(e);
                    if let Some(ty) = self.check_enum_function(expr.id, Some(by_name), index) {
                        return self.record_type(expr.id, ty);
                    }
                }
                if let Some(ty) = self.check_row_index(expr, value, index) {
                    let ty = self.as_column(expr, &ty, expected).unwrap_or(ty);
                    return self.record_type(expr.id, ty);
                }
                let vt = self.check_expr(value, None, false);
                let rv = self.store.deep_resolve(&vt);
                if let Some(ty) = self.check_any_index(expr, value, index, &rv) {
                    return self.record_type(expr.id, ty);
                }
                if let Some(ty) = self.check_tuple_index(expr, value, index, &rv) {
                    return self.record_type(expr.id, ty);
                }
                if let Some(ty) = self.check_subscript(expr, value, index, &rv) {
                    let ty = self.as_column(expr, &ty, expected).unwrap_or(ty);
                    return self.record_type(expr.id, ty);
                }
                match rv {
                    Type::List(elem) => {
                        let it = self.check_expr(index, Some(&Type::Int), false);
                        self.check_assign_compat(&Type::Int, &it, index, None);
                        self.store.resolve(&elem)
                    }
                    Type::Str | Type::Bytes => {
                        let it = self.check_expr(index, Some(&Type::Int), false);
                        self.check_assign_compat(&Type::Int, &it, index, None);
                        if rv == Type::Str { Type::Str } else { Type::Int }
                    }
                    Type::Dict(k, v) => {
                        let mut stmts = String::new();
                        let _ = &mut stmts;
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
                        self.store.resolve(&v)
                    }
                    Type::Tuple(ts) => {
                        if let Some(idx) = const_int_expr(index) {
                            let i = if idx < 0 {
                                ts.len() as i64 + idx
                            } else {
                                idx
                            };
                            if i >= 0 && (i as usize) < ts.len() {
                                ts[i as usize].clone()
                            } else {
                                self.diags.push(Diagnostic::new(
                                    format!("tuple index {} out of range", idx),
                                    index.span,
                                ));
                                Type::Unknown
                            }
                        } else {
                            self.diags.push(Diagnostic::new(
                                "tuple index must be a constant integer",
                                index.span,
                            ));
                            Type::Unknown
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    other => {
                        let d = Diagnostic::new(
                            format!("`{}` does not support indexing", other.display()),
                            expr.span,
                        );
                        self.diags.push(d.with_help_from(union_help(value, &other)));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => {
                let vt = self.check_expr(value, None, false);
                if let Some(ty) = self.check_any_slice(expr, &vt) {
                    return self.record_type(expr.id, ty);
                }
                if let Some(ty) = self.check_tuple_slice(expr, &vt) {
                    return self.record_type(expr.id, ty);
                }
                if let Some(s) = start {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                if let Some(s) = stop {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                if let Some(s) = step {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                let rv = self.store.deep_resolve(&vt);
                match rv {
                    Type::List(_) | Type::Str | Type::Bytes | Type::Unknown => rv,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` does not support slicing", other.display()),
                            expr.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Attr { value, name } => {
                if let ExprKind::Name(obj_name) = &value.kind {
                    if self.typed.imports.math_alias.as_deref() == Some(obj_name.as_str()) {
                        if MATH_CONSTANTS.contains(&name.as_str()) {
                            self.typed
                                .attr_info
                                .insert(expr.id, AttrKind::MathConst(name.clone()));
                            return self.record_type(expr.id, Type::Float);
                        }
                        self.diags.push(Diagnostic::new(
                            format!("`math` has no constant `{}`", name),
                            expr.span,
                        ));
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.is_os(obj_name) {
                        self.diags.push(
                            Diagnostic::new(format!("`os` has no attribute `{}`", name), expr.span)
                                .with_help(format!(
                                    "supported os functions: {}",
                                    OS_FUNCTIONS.join(", ")
                                )),
                        );
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.typed.imports.sys_alias.as_deref() == Some(obj_name.as_str()) {
                        if name == "argv" {
                            self.typed.attr_info.insert(expr.id, AttrKind::SysArgv);
                            return self.record_type(expr.id, Type::List(Box::new(Type::Str)));
                        }
                        self.diags.push(Diagnostic::new(
                            format!("`sys` has no attribute `{}`", name),
                            expr.span,
                        ));
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.lookup_declared(obj_name).is_none() {
                        if let Some(ei) = self.typed.enums.get(obj_name).cloned() {
                            return self.check_enum_unit_variant(expr.id, &ei, None, name, expr.span);
                        }
                        if let Some(c) = self.typed.classes.get(obj_name) {
                            let shown = unmangle_display(obj_name);
                            let is_field = c.fields.iter().any(|f| f.name == *name);
                            let is_property = self.typed.has_method(obj_name, &format!("{}{}", GET, name));
                            let what = match (is_field, is_property) {
                                (true, _) => format!("`{}` is a field, so it needs an object of `{}`", name, shown),
                                (_, true) => format!("`{}` is a property, so it needs an object of `{}`", name, shown),
                                _ if self.typed.has_method(obj_name, name) => {
                                    format!("`{}` is a method, so it needs an object of `{}`", name, shown)
                                }
                                _ => format!("class `{}` has no variable `{}`", shown, name),
                            };
                            self.diags.push(Diagnostic::new(what, expr.span));
                            return self.record_type(expr.id, Type::Unknown);
                        }
                    }
                } else if let ExprKind::Index { value: ev, index } = &value.kind {
                    if let ExprKind::Name(ename) = &ev.kind {
                        if self.lookup_declared(ename).is_none() {
                            if let Some(ei) = self.typed.enums.get(ename).cloned() {
                                let raw: Vec<&Expr> = match &index.kind {
                                    ExprKind::Tuple(elts) => elts.iter().collect(),
                                    _ => vec![index.as_ref()],
                                };
                                let targs: Vec<Type> =
                                    raw.iter().map(|a| self.expr_to_type(a)).collect();
                                return self.check_enum_unit_variant(
                                    expr.id,
                                    &ei,
                                    Some(targs),
                                    name,
                                    expr.span,
                                );
                            }
                        }
                    }
                }
                let vt = self.check_expr(value, None, false);
                let rv = self.store.deep_resolve(&vt);
                if let Some(ty) = self.check_python_attr(expr, value, name, &rv).or_else(|| self.check_item_field(&rv, name)) {
                    return self.record_type(expr.id, ty);
                }
                if let Some(getter) = self.getter(&rv, name) {
                    self.typed.property_reads.insert(expr.id, name.clone());
                    let ty = self.check_property(expr, (value, &rv), &getter);
                    if let Some(ty) = self.known_argument(expr, &rv, &ty) {
                        return self.record_type(expr.id, ty);
                    }
                    return self.record_type(expr.id, ty);
                }
                if let Type::Enum(e, _) = &rv {
                    let reader = crate::enums::reader(e, name);
                    if let Some(ty) = self.check_enum_function(expr.id, reader, value) {
                        return self.record_type(expr.id, ty);
                    }
                }
                match rv {
                    Type::Class(cn) => {
                        if let Some(ci) = self.typed.classes.get(&cn) {
                            if let Some(fi) = ci.fields.iter().find(|f| f.name == *name) {
                                self.typed.attr_info.insert(expr.id, AttrKind::Field);
                                let ty = fi.ty.clone();
                                self.known_field_type(expr, ty)
                            } else {
                                let cands: Vec<&str> =
                                    ci.fields.iter().map(|f| f.name.as_str()).collect();
                                let mut d = Diagnostic::new(
                                    format!("`{}` has no field `{}`", cn, name),
                                    expr.span,
                                );
                                if let Some(help) = crate::modules::requests_help(name).filter(|_| cn == super::calls::RESPONSE) {
                                    d = d.with_help(help);
                                } else if let Some(s) = find_similar(name, cands) {
                                    d = d.with_help(format!("did you mean `{}`?", s));
                                }
                                self.diags.push(d);
                                Type::Unknown
                            }
                        } else {
                            Type::Unknown
                        }
                    }
                    Type::GenericClass(cn, targs) => {
                        if let Some(ci) = self.typed.classes.get(&cn) {
                            if let Some(fi) = ci.fields.iter().find(|f| f.name == *name) {
                                let subst: HashMap<String, Type> = ci
                                    .type_params
                                    .iter()
                                    .zip(targs.iter())
                                    .map(|(tp, t)| (tp.name.clone(), t.clone()))
                                    .collect();
                                self.typed.attr_info.insert(expr.id, AttrKind::Field);
                                let ty = subst_type_params(&fi.ty, &subst);
                                self.known_field_type(expr, ty)
                            } else {
                                let cands: Vec<&str> =
                                    ci.fields.iter().map(|f| f.name.as_str()).collect();
                                let mut d = Diagnostic::new(
                                    format!("`{}` has no field `{}`", cn, name),
                                    expr.span,
                                );
                                if let Some(s) = find_similar(name, cands) {
                                    d = d.with_help(format!("did you mean `{}`?", s));
                                }
                                self.diags.push(d);
                                Type::Unknown
                            }
                        } else {
                            Type::Unknown
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    Type::Optional(inner) => {
                        let mut d = Diagnostic::new(
                            format!(
                                "`{}` has no attribute `{}`",
                                Type::Optional(inner).display(),
                                name
                            ),
                            expr.span,
                        );
                        d = d.with_help_from(self.none_help(value));
                        self.diags.push(d);
                        Type::Unknown
                    }
                    other => {
                        let mut d = Diagnostic::new(
                            format!("`{}` has no attribute `{}`", other.display(), name),
                            expr.span,
                        );
                        if let Some(help) = union_help(value, &other) {
                            d = d.with_help(help);
                        } else if other == Type::Exception {
                            d = d.with_help(match name.as_str() {
                                "args" => "`str(e)` gives the message, and a class of your own can have fields",
                                _ => "catch it by its class to use its fields: `except NotFound as e:`",
                            });
                        }
                        self.diags.push(d);
                        Type::Unknown
                    }
                }
            }
            ExprKind::Call { callee, args } => {
                self.wanted_result = expected.map(|t| self.store.deep_resolve(t));
                self.check_call(expr.id, callee, args, expr.span)
            }
        };
        let ty = self.as_column(expr, &ty, expected).unwrap_or(ty);
        self.record_type(expr.id, ty)
    }

    /// An argument of the program that isn't None, since a check said so. Nothing but the program
    /// itself changes the arguments, so they are as good as fields.
    fn known_argument(&mut self, expr: &Expr, object: &Type, ty: &Type) -> Option<Type> {
        if !matches!(object, Type::Class(c) if c == crate::argparse::NAMESPACE) {
            return None;
        }
        let fact = (field_path(expr)?, Fact::NotNone);
        let Type::Optional(inner) = self.store.deep_resolve(ty) else { return None };
        if !self.cur_narrowed.remove(&fact) {
            return None;
        }
        let read = self.copy_expr(expr);
        let call = self.hidden_call(crate::argparse::KNOWN, vec![read]);
        self.check_expr(&call, None, false);
        self.typed.operator_calls.insert(expr.id, call);
        self.cur_narrowed.insert(fact);
        Some(*inner)
    }

    /// The type of the field `expr`: not None if a check said so.
    fn known_field_type(&mut self, expr: &Expr, declared: Type) -> Type {
        self.typed.narrowed.remove(&expr.id);
        self.typed.narrowed_union.remove(&expr.id);
        let Some(path) = field_path(expr) else {
            return declared;
        };
        let is_known = self.cur_narrowed.contains(&(path.clone(), Fact::NotNone));
        let ty = match self.store.resolve(&declared) {
            Type::Optional(inner) if is_known => {
                self.typed.narrowed.insert(expr.id);
                self.narrowed_field = true;
                *inner
            }
            _ => declared,
        };
        self.rest_of_union(&path, expr.id, ty)
    }

    /// Forgets which part of its union `expr` can only be. Gives its type if that says more.
    fn widen(&mut self, expr: &Expr) -> Option<Type> {
        let whole = self.wide_types.remove(&expr.id)?;
        self.typed.narrowed_union.remove(&expr.id);
        self.typed.narrowed_class.remove(&expr.id);
        Some(self.record_type(expr.id, whole))
    }

    /// The part of the union `ty` that `path` can still be, where `id` uses it.
    fn rest_of_union(&mut self, path: &str, id: NodeId, ty: Type) -> Type {
        self.typed.narrowed_union.remove(&id);
        self.wide_types.remove(&id);
        let Some(members) = ty.members() else {
            return ty;
        };
        let is_left = |t: &&Type| !self.cur_narrowed.contains(&(path.to_string(), Fact::IsNot((*t).clone())));
        let left: Vec<Type> = members.iter().filter(is_left).cloned().collect();
        if left.is_empty() || left.len() == members.len() {
            return ty;
        }
        let rest = Type::union(left);
        self.wide_types.insert(id, ty.clone());
        if rest.members().is_none() {
            self.typed.narrowed_union.insert(id, (ty, rest.clone()));
        }
        rest
    }

    pub(super) fn record_type(&mut self, id: NodeId, ty: Type) -> Type {
        self.typed.node_types.insert(id, ty.clone());
        ty
    }

    /// Explains why the variable `name` can't be read here, if it is one.
    pub(super) fn report_unreadable(&mut self, name: &str, span: Span) -> bool {
        if is_global(name) {
            let help = match is_shared(name) {
                true => "give it a value before the function that reads it is used".to_string(),
                false => format!("set it above, outside of functions, e.g. `{} = 0`", name),
            };
            let msg = format!("`{}` is read before it has a value", name);
            self.diags.push(Diagnostic::new(msg, span).with_help(help));
            return true;
        }
        let function = self.fn_defs.values().find(|f| f.id == self.cur_fn_id);
        let is_top_level = self.typed.toplevel_vars.contains(name);
        if function.is_some_and(|f| {
            (is_top_level || is_inner(&f.name)) && crate::constants::local_names(f).contains(name)
        }) {
            let (word, place) = match is_top_level {
                true => ("global", "top-level variable"),
                false => ("nonlocal", "variable of the function around this one"),
            };
            let msg = format!("`{}` is a variable of this function here, and it has no value yet", name);
            self.diags.push(
                Diagnostic::new(msg, span)
                    .with_help(format!("write `{} {}` first to change the {}", word, name, place)),
            );
            return true;
        }
        if self.cur_fn_id != TOPLEVEL_ID && self.typed.toplevel_vars.contains(name) {
            let found = crate::constants::find(self.program);
            let reason = found.not_constant.get(name).map_or("it can change", |r| r.as_str());
            self.diags.push(
                Diagnostic::new(
                    format!("a default value can only use global constants, and `{}` isn't one", name),
                    span,
                )
                .with_help(format!("{}; use `None` as the default and set it in the function", reason)),
            );
            return true;
        }
        if self.typed.func_sigs.contains_key(&crate::scope::function_name(name)) {
            self.diags.push(
                Diagnostic::new(
                    format!("`{}` is a variable here, not the function, and it has no value yet", name),
                    span,
                )
                .with_help("give the variable another name to use both"),
            );
            return true;
        }
        false
    }

    pub(super) fn check_name(&mut self, name: &str, node_id: NodeId, span: Span) -> Type {
        if is_global(name) && !self.globals.contains_key(name) {
            // Maybe a function that sets it wasn't checked yet.
            let sets = |f: &FnDef| {
                crate::ast::global_names(&f.body).iter().any(|(n, _)| n == name)
                    || f.needs.iter().any(|n| n == name) && self.cur_fn_key.as_ref() != Some(&f.name)
            };
            let mut setters: Vec<(u32, String)> = self
                .fn_defs
                .iter()
                .filter(|(_, f)| sets(f))
                .map(|(k, f)| (f.id.0, k.clone()))
                .collect();
            setters.sort();
            for (_, key) in setters {
                self.ensure_checked(&key, span);
            }
        }
        if let Some(t) = self.lookup_declared(name) {
            let mut ty = self.store.deep_resolve(&t);
            self.typed.narrowed.remove(&node_id);
            self.typed.narrowed_class.remove(&node_id);
            if self.cur_narrowed.contains(&(name.to_string(), Fact::NotNone)) {
                if let Type::Optional(inner) = ty {
                    self.typed.narrowed.insert(node_id);
                    ty = *inner;
                }
            }
            ty = self.rest_of_union(name, node_id, ty);
            // The most specific class that fits. Sorted, so that it is always the same one.
            let mut classes: Vec<&String> = self
                .cur_narrowed
                .iter()
                .filter_map(|(n, f)| match f {
                    Fact::IsClass(c) if n == name => Some(c),
                    _ => None,
                })
                .filter(|c| self.can_be_class(&ty, c))
                .collect();
            classes.sort();
            let best = classes
                .iter()
                .find(|c| !classes.iter().any(|d| d != *c && self.typed.is_subtype(d, c)))
                .map(|c| c.to_string());
            if let Some(class) = best {
                let seen_as = match class.as_str() {
                    "int" => Type::Int,
                    "float" => Type::Float,
                    "bool" => Type::Bool,
                    "str" => Type::Str,
                    "bytes" => Type::Bytes,
                    _ => Type::Class(class.clone()),
                };
                self.typed.narrowed_class.insert(node_id, (ty, class));
                return seen_as;
            }
            return ty;
        }
        if let Some(math_item) = self.typed.imports.math_from.get(name) {
            if MATH_CONSTANTS.contains(&math_item.as_str()) {
                let constant = AttrKind::MathConst(math_item.clone());
                self.typed.attr_info.insert(node_id, constant);
                return Type::Float;
            }
        }
        if let Some(sys_item) = self.typed.imports.sys_from.get(name) {
            if sys_item == "argv" {
                self.typed.attr_info.insert(node_id, AttrKind::SysArgv);
                return Type::List(Box::new(Type::Str));
            }
        }
        if let Some(sig) = self.typed.func_sigs.get(name).cloned() {
            if !sig.is_method {
                if !sig.type_params.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "generic function `{}` cannot be used as a value directly; wrap it in a `lambda`",
                            name
                        ),
                        span,
                    ));
                    return Type::Unknown;
                }
                self.ensure_checked(name, span);
                let sig = self.typed.func_sigs.get(name).unwrap().clone();
                let ptys: Vec<Type> = sig
                    .params
                    .iter()
                    .map(|p| self.store.deep_resolve(&p.ty))
                    .collect();
                let rt = self.store.deep_resolve(&sig.ret);
                let eff_ret = if sig.is_async {
                    Type::Task(Box::new(rt))
                } else {
                    rt
                };
                self.typed.fn_values.insert(node_id, name.to_string());
                return Type::Fn(ptys, Box::new(eff_ret));
            }
        }
        if self.report_unreadable(name, span) {
            return Type::Unknown;
        }
        let mut cands: Vec<String> = Vec::new();
        cands.extend(self.cur_params.keys().cloned());
        cands.extend(self.cur_locals.keys().cloned());
        let mut d = Diagnostic::new(format!("`{}` is not defined", name), span);
        if let Some(import) = crate::modules::missing_import(name, true) {
            d = d.with_help(import);
        } else if let Some(s) = find_similar(name, cands.iter().map(|s| s.as_str())) {
            d = d.with_help(format!("did you mean `{}`?", s));
        }
        self.diags.push(d);
        Type::Unknown
    }
}
