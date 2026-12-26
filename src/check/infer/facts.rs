//! What conditions say about variables: `is not None` and `isinstance`.

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn check_condition_facts(&mut self, expr: &Expr) -> (Facts, Facts) {
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let (t, f) = self.check_condition_facts(inner);
                self.typed.node_types.insert(expr.id, Type::Bool);
                (f, t)
            }
            ExprKind::Binary {
                op: BinOp::And,
                left,
                right,
            } => {
                let (mut t, _) = self.check_condition_facts(left);
                let ((rt, _), lost) = self.with_facts(t.clone(), |c| c.check_condition_facts(right));
                self.typed.node_types.insert(expr.id, Type::Bool);
                t.retain(|f| !lost.contains(f));
                t.extend(rt);
                (t, HashSet::new())
            }
            ExprKind::Binary {
                op: BinOp::Or,
                left,
                right,
            } => {
                let (_, mut f) = self.check_condition_facts(left);
                let ((_, rf), lost) = self.with_facts(f.clone(), |c| c.check_condition_facts(right));
                self.typed.node_types.insert(expr.id, Type::Bool);
                f.retain(|x| !lost.contains(x));
                f.extend(rf);
                (HashSet::new(), f)
            }
            ExprKind::Compare { left, ops } if ops.len() == 1 && matches!(ops[0].0, CmpOp::Is | CmpOp::IsNot) => {
                let op = ops[0].0;
                let mut t = HashSet::new();
                let mut f = HashSet::new();
                // Check against declared type (don't narrow just to test `is None`).
                if let ExprKind::Name(n) = &left.kind {
                    let decl = self.lookup_declared(n).map(|ty| self.store.deep_resolve(&ty));
                    match decl {
                        Some(ty @ Type::Optional(_)) => {
                            self.typed.node_types.insert(left.id, ty);
                            if op == CmpOp::IsNot {
                                t.insert((n.clone(), Fact::NotNone));
                            } else {
                                f.insert((n.clone(), Fact::NotNone));
                            }
                        }
                        Some(Type::None) => {
                            self.typed.node_types.insert(left.id, Type::None);
                        }
                        Some(other) if other != Type::Unknown => {
                            self.typed.node_types.insert(left.id, other.clone());
                            self.diags.push(Diagnostic::new(
                                format!("`{}` can never be None (its type is `{}`)", n, other.display()),
                                left.span,
                            ));
                        }
                        _ => {
                            let _ = self.check_expr(left, None, false);
                        }
                    }
                } else {
                    let lt = self.check_declared(left);
                    let rlt = self.store.deep_resolve(&lt);
                    if let (Type::Optional(_), Some(path)) = (&rlt, field_path(left)) {
                        let facts = if op == CmpOp::IsNot { &mut t } else { &mut f };
                        facts.insert((path, Fact::NotNone));
                    }
                    if !matches!(rlt, Type::Optional(_) | Type::None | Type::Unknown) {
                        self.diags.push(Diagnostic::new(
                            format!("expression of type `{}` can never be None", rlt.display()),
                            left.span,
                        ));
                    }
                }
                self.typed.node_types.insert(ops[0].1.id, Type::None);
                self.typed.node_types.insert(expr.id, Type::Bool);
                (t, f)
            }
            _ => {
                self.check_condition(expr);
                self.known_facts(expr)
            }
        }
    }

    /// What holds if the condition `expr`, which is checked already, is true, and if it is false.
    pub(super) fn known_facts(&self, expr: &Expr) -> (Facts, Facts) {
        let (mut yes, mut no) = (Facts::new(), Facts::new());
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                (no, yes) = self.known_facts(inner);
            }
            ExprKind::Binary { op, left, right } if matches!(op, BinOp::And | BinOp::Or) => {
                let (lt, lf) = self.known_facts(left);
                let (rt, rf) = self.known_facts(right);
                if *op == BinOp::And {
                    yes = lt.into_iter().chain(rt).collect();
                } else {
                    no = lf.into_iter().chain(rf).collect();
                }
            }
            ExprKind::Compare { left, ops } => {
                let optional = matches!(self.typed.node_types.get(&left.id), Some(Type::Optional(_)));
                if let (Some(path), [(op, _)], true) = (field_path(left), ops.as_slice(), optional) {
                    match op {
                        CmpOp::IsNot => yes.insert((path, Fact::NotNone)),
                        CmpOp::Is => no.insert((path, Fact::NotNone)),
                        _ => false,
                    };
                }
            }
            ExprKind::Call { args, .. } => {
                let target = match self.typed.call_info.get(&expr.id).map(|c| &c.kind) {
                    Some(CallKind::IsInstance { target_class }) => target_class,
                    _ => return (yes, no),
                };
                let name = match args.first().map(|a| &a.value.kind) {
                    Some(ExprKind::Name(n)) if n != "self" => n,
                    _ => return (yes, no),
                };
                let Some(declared) = self.lookup_declared(name) else {
                    return (yes, no);
                };
                let declared = match self.store.deep_resolve(&declared) {
                    Type::Optional(t) => {
                        yes.insert((name.clone(), Fact::NotNone));
                        *t
                    }
                    t => t,
                };
                if self.can_be_class(&declared, target) {
                    yes.insert((name.clone(), Fact::IsClass(target.clone())));
                }
            }
            _ => {}
        }
        (yes, no)
    }

    /// Can a variable of type `ty` hold an object of `class`, more specific than `ty` says?
    pub(super) fn can_be_class(&self, ty: &Type, class: &str) -> bool {
        match ty {
            Type::Class(c) => c != class && self.typed.is_subtype(class, c),
            Type::Protocol(p) => {
                let is_impl = |c: &str| {
                    self.typed.protocol_impls.get(p).is_some_and(|v| v.iter().any(|x| x == c))
                };
                let subclasses = self.typed.class_descendants.get(class);
                is_impl(class) && subclasses.into_iter().flatten().all(|c| is_impl(c))
            }
            _ => false,
        }
    }

    /// Drops the facts that `is_lost` picks, which stopped being true.
    pub(super) fn lose_facts(&mut self, is_lost: impl Fn(&(String, Fact)) -> bool) {
        let (lost, kept): (Facts, Facts) =
            std::mem::take(&mut self.cur_narrowed).into_iter().partition(is_lost);
        self.cur_narrowed = kept;
        for all in &mut self.lost_facts {
            all.extend(lost.iter().cloned());
        }
    }

    /// Runs `check` where `extra` holds too. Gives its result and the facts that stopped being
    /// true meanwhile; the others hold again afterwards.
    pub(super) fn with_facts<R>(
        &mut self,
        extra: Facts,
        check: impl FnOnce(&mut Self) -> R,
    ) -> (R, Facts) {
        let mut before = self.cur_narrowed.clone();
        self.cur_narrowed.extend(extra);
        self.lost_facts.push(Facts::new());
        let result = check(self);
        let lost = self.lost_facts.pop().unwrap_or_default();
        before.retain(|f| !lost.contains(f));
        self.cur_narrowed = before;
        (result, lost)
    }

    /// Checks `expr`, such as `self.left`, without using that it isn't None now.
    pub(super) fn check_declared(&mut self, expr: &Expr) -> Type {
        let fact = match &expr.kind {
            ExprKind::Attr { .. } => field_path(expr).map(|p| (p, Fact::NotNone)),
            _ => None,
        };
        let known = fact.filter(|f| self.cur_narrowed.remove(f));
        let ty = self.check_expr(expr, None, false);
        self.cur_narrowed.extend(known);
        ty
    }

    /// Other code may have run, which can change shared variables.
    pub(super) fn lose_global_facts(&mut self) {
        self.lose_facts(|(n, _)| is_global(n));
    }

    /// The object at `path` was changed in place, so its fields may be None now.
    pub(super) fn lose_fields(&mut self, path: &str) {
        self.lose_facts(|(n, _)| is_inside(n, path));
    }

    /// The object that a call may change through `expr`. A method may return its own object.
    fn changed_path(expr: &Expr) -> Option<String> {
        match &expr.kind {
            ExprKind::Call { callee, .. } => match &callee.kind {
                ExprKind::Attr { value, .. } => Self::changed_path(value),
                _ => None,
            },
            _ => field_path(expr),
        }
    }

    /// Drops what a call may have made untrue about the fields of its receiver and arguments.
    pub(super) fn lose_facts_in_call(&mut self, callee: &Expr, args: &[CallArg]) {
        if !self.cur_narrowed.iter().any(|(n, _)| n.contains('.') || is_global(n)) {
            return;
        }
        let is_builtin = match &callee.kind {
            ExprKind::Name(n) => BUILTIN_NAMES.contains(&n.as_str()) && n != "sleep_ms",
            // A method that no class has is one of `list`, `str` and so on.
            ExprKind::Attr { name, .. } => !self.fn_defs.values().any(|f| {
                f.name == *name || original_names(&f.name).rsplit('.').next() == Some(name)
            }),
            _ => false,
        };
        if !is_builtin {
            self.lose_global_facts();
        }
        if let ExprKind::Attr { value, name } = &callee.kind {
            if self.changes.changes_self.contains(name) {
                if let Some(path) = Self::changed_path(value) {
                    self.lose_fields(&path);
                }
            }
        }
        if self.changes.call_changes_args(callee) {
            for path in args.iter().filter_map(|a| Self::changed_path(&a.value)) {
                self.lose_fields(&path);
            }
        }
    }

    /// The fields that must not be None for the call `callee(...)` to work.
    pub(super) fn needed_fields(&self, callee: &Expr) -> Facts {
        let ExprKind::Attr { value, .. } = &callee.kind else {
            return Facts::new();
        };
        let Some(path) = field_path(value) else {
            return Facts::new();
        };
        let is_needed = |n: &str| n.contains('.') && (n == path || is_inside(&path, n));
        self.cur_narrowed.iter().filter(|(n, _)| is_needed(n)).cloned().collect()
    }

    pub(super) fn check_condition(&mut self, expr: &Expr) {
        let ty = self.check_expr(expr, None, true);
        let rt = self.store.deep_resolve(&ty);
        if !is_condition_type(&rt) {
            self.diags.push(Diagnostic::new(
                format!("can't use `{}` as a condition", rt.display()),
                expr.span,
            ));
        }
    }
}
