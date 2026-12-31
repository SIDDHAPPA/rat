//! What conditions say about variables: `is not None`, `if x:`, `x == 3` and `isinstance`.

use super::*;

/// The built-in types that `isinstance` and `case int():` know.
pub(super) const BUILTIN_TYPES: &[&str] = &["int", "float", "bool", "str", "bytes", "list", "dict", "set", "tuple"];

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
                let (mut t, lf) = self.check_condition_facts(left);
                let ((rt, rf), lost) = self.with_facts(t.clone(), |c| c.check_condition_facts(right));
                self.typed.node_types.insert(expr.id, Type::Bool);
                t.retain(|f| !lost.contains(f));
                // It is false because of `left`, or because of `right` only.
                let f = lf.iter().filter(|f| !lost.contains(f) && (t.contains(f) || rf.contains(f)));
                let f = f.cloned().collect();
                t.extend(rt);
                (t, f)
            }
            ExprKind::Binary {
                op: BinOp::Or,
                left,
                right,
            } => {
                let (lt, mut f) = self.check_condition_facts(left);
                let ((rt, rf), lost) = self.with_facts(f.clone(), |c| c.check_condition_facts(right));
                self.typed.node_types.insert(expr.id, Type::Bool);
                f.retain(|x| !lost.contains(x));
                let t = lt.iter().filter(|x| !lost.contains(x) && (f.contains(x) || rt.contains(x)));
                let t = t.cloned().collect();
                f.extend(rf);
                (t, f)
            }
            ExprKind::Compare { left, ops }
                if matches!(ops.as_slice(), [(CmpOp::Is | CmpOp::IsNot, e)] if e.kind == ExprKind::None)
                    && !(self.has_any_type && self.quiet_type(left) == Type::Any) =>
            {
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
                    no = lf.into_iter().filter(|f| lt.contains(f) || rf.contains(f)).collect();
                    yes = lt.into_iter().chain(rt).collect();
                } else {
                    yes = lt.into_iter().filter(|f| lf.contains(f) || rt.contains(f)).collect();
                    no = lf.into_iter().chain(rf).collect();
                }
            }
            ExprKind::Compare { left, ops } => {
                let [(op, right)] = ops.as_slice() else {
                    return (yes, no);
                };
                for (e, other) in [(&**left, right), (right, &**left)] {
                    let Some(path) = self.optional_path(e) else {
                        continue;
                    };
                    let known = match self.typed.node_types.get(&other.id).map(|t| self.store.deep_resolve(t)) {
                        Some(Type::None) => match op {
                            CmpOp::IsNot | CmpOp::NotEq => &mut yes,
                            CmpOp::Is | CmpOp::Eq => &mut no,
                            _ => continue,
                        },
                        // Only None is equal to None.
                        Some(Type::Optional(_) | Type::Unknown | Type::Var(_)) | None => continue,
                        Some(_) => match op {
                            CmpOp::Eq => &mut yes,
                            CmpOp::NotEq => &mut no,
                            _ => continue,
                        },
                    };
                    known.insert((path, Fact::NotNone));
                }
            }
            ExprKind::Call { args, .. } => {
                let targets = match self.typed.call_info.get(&expr.id).map(|c| &c.kind) {
                    Some(CallKind::IsInstance { targets }) => targets,
                    _ => return (yes, no),
                };
                let Some(value) = args.first().map(|a| &a.value) else {
                    return (yes, no);
                };
                let declared = match &value.kind {
                    ExprKind::Name(n) if n != "self" => self.lookup_declared(n),
                    ExprKind::Attr { .. } => self.target_type(value).filter(|t| t.not_none().members().is_some()),
                    _ => None,
                };
                let (Some(path), Some(declared)) = (field_path(value), declared) else {
                    return (yes, no);
                };
                let declared = self.store.deep_resolve(&declared);
                if matches!(declared, Type::Optional(_)) {
                    yes.insert((path.clone(), Fact::NotNone));
                }
                let ty = declared.not_none();
                for m in ty.members().unwrap_or_default() {
                    let each: Vec<_> = targets.iter().map(|t| self.typed.instance_of(m, t)).collect();
                    if !each.iter().any(|(can_be, _)| *can_be) {
                        yes.insert((path.clone(), Fact::IsNot(m.clone())));
                    } else if each.iter().any(|(_, must_be)| *must_be) {
                        no.insert((path.clone(), Fact::IsNot(m.clone())));
                    }
                }
                if let ([target], ExprKind::Name(_)) = (targets.as_slice(), &value.kind) {
                    let types = ty.members().unwrap_or(std::slice::from_ref(ty));
                    if types.iter().any(|t| self.can_be_class(t, target)) {
                        yes.insert((path, Fact::IsClass(target.clone())));
                    }
                }
            }
            // `if x:` is false for None, but also for 0 and "".
            ExprKind::Name(_) | ExprKind::Attr { .. } => {
                yes.extend(self.optional_path(expr).map(|p| (p, Fact::NotNone)));
            }
            _ => {}
        }
        (yes, no)
    }

    /// Finds the types of `isinstance(x, (A, int))` or `isinstance(x, A | int)`.
    pub(super) fn instance_targets(&mut self, expr: &Expr, out: &mut Vec<String>) -> bool {
        let problem = match &expr.kind {
            ExprKind::Name(n) => {
                let is_known = BUILTIN_TYPES.contains(&n.as_str())
                    || self.typed.classes.contains_key(n)
                    || self.is_exception_class(n)
                    || self.typed.enums.contains_key(n)
                    || self.typed.protocols.contains_key(n);
                if is_known {
                    out.push(n.clone());
                    return true;
                }
                format!("unknown class or protocol `{}`", n)
            }
            ExprKind::Tuple(items) => {
                return items.iter().all(|e| self.instance_targets(e, out));
            }
            ExprKind::Binary { op: BinOp::BitOr, left, right } => {
                return self.instance_targets(left, out) && self.instance_targets(right, out);
            }
            _ => "`isinstance` second argument must be a class or protocol name".to_string(),
        };
        self.diags.push(Diagnostic::new(problem, expr.span));
        false
    }

    /// The part of the type `ty` that `arms` leave over, if it is a union.
    pub(super) fn uncovered(&mut self, ty: &Type, arms: &[MatchArm]) -> Type {
        let Some(members) = ty.not_none().members() else {
            return ty.clone();
        };
        let mut rest = Vec::new();
        for m in members {
            if !self.arms_cover(m, arms) {
                rest.push(m.clone());
            }
        }
        if rest.is_empty() {
            return ty.clone();
        }
        if matches!(ty, Type::Optional(_)) {
            rest.push(Type::None);
        }
        Type::union(rest)
    }

    /// What holds about `path`, the subject of type `ty`, in the last one of `arms`, and what
    /// holds after it if it doesn't match.
    pub(super) fn arm_facts(&mut self, path: Option<&str>, ty: &Type, arms: &[MatchArm]) -> (Facts, Facts) {
        let (mut yes, mut no) = (Facts::new(), Facts::new());
        let (Some(path), Some(arm)) = (path, arms.last()) else {
            return (yes, no);
        };
        let add = |to: &mut Facts, fact: Fact| {
            to.insert((path.to_string(), fact));
        };
        let inner = ty.not_none();
        if matches!(ty, Type::Optional(_)) {
            if !self.pattern_can_match(&arm.pattern, &Type::None) {
                add(&mut yes, Fact::NotNone);
            }
            if self.arms_cover(&Type::None, arms) {
                add(&mut no, Fact::NotNone);
            }
        }
        for m in inner.members().unwrap_or_default() {
            if !self.pattern_can_match(&arm.pattern, m) {
                add(&mut yes, Fact::IsNot(m.clone()));
            }
            if self.arms_cover(m, arms) {
                add(&mut no, Fact::IsNot(m.clone()));
            }
        }
        if let PatternKind::Class { class_name, .. } = &arm.pattern.kind {
            let types = inner.members().unwrap_or(std::slice::from_ref(inner));
            if types.iter().any(|t| self.can_be_class(t, class_name)) {
                add(&mut yes, Fact::IsClass(class_name.clone()));
            }
        }
        (yes, no)
    }

    /// The path of a variable or field that is a `T | None` here.
    fn optional_path(&self, expr: &Expr) -> Option<String> {
        let path = field_path(expr)?;
        let ty = self.store.deep_resolve(self.typed.node_types.get(&expr.id)?);
        matches!(ty, Type::Optional(_)).then_some(path)
    }

    /// Can a variable of type `ty` hold an object of `class`, more specific than `ty` says?
    pub(super) fn can_be_class(&self, ty: &Type, class: &str) -> bool {
        match ty {
            Type::Class(c) => c != class && self.typed.is_subtype(class, c),
            // A `bool` is an `int` too, so that `int` alone says less.
            Type::Any => matches!(class, "float" | "bool" | "str" | "bytes" | "int") || self.typed.classes.contains_key(class),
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
        let path = field_path(expr).filter(|_| matches!(expr.kind, ExprKind::Attr { .. }));
        let is_about = |(n, _): &(String, Fact)| Some(n) == path.as_ref();
        let known: Facts = self.cur_narrowed.iter().filter(|f| is_about(f)).cloned().collect();
        self.cur_narrowed.retain(|f| !known.contains(f));
        let ty = self.check_expr(expr, None, false);
        self.cur_narrowed.extend(known);
        ty
    }

    /// Other code may have run, which can change shared variables.
    pub(super) fn lose_global_facts(&mut self) {
        self.lose_facts(|(n, _)| is_global(n));
    }

    /// A function was called. It may give shared variables a new value and change their fields.
    fn lose_facts_in_function(&mut self) {
        let set = std::mem::take(&mut self.set_by_functions);
        self.lose_facts(|(n, _)| is_global(n) && (n.contains('.') || set.contains(n)));
        self.set_by_functions = set;
    }

    /// The object at `path` was changed in place, so its fields may be None now.
    pub(super) fn lose_fields(&mut self, path: &str) {
        if path.split('.').skip(1).any(|p| self.property_names.contains(p)) {
            // The object that the property gave may also have another name.
            self.lose_facts(|(n, _)| n.contains('.'));
        }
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
            self.lose_facts_in_function();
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
        let mut ty = self.check_expr(expr, None, true);
        let mut rt = self.store.deep_resolve(&ty);
        // `if node:` is fine for a `Node | None`, also where it is known not to be None.
        let path = field_path(expr).filter(|_| !is_condition_type(&rt));
        let is_about = |(n, _): &(String, Fact)| Some(n) == path.as_ref();
        let known: Facts = self.cur_narrowed.iter().filter(|f| is_about(f)).cloned().collect();
        if !known.is_empty() {
            self.cur_narrowed.retain(|f| !known.contains(f));
            ty = self.check_expr(expr, None, true);
            rt = self.store.deep_resolve(&ty);
            self.cur_narrowed.extend(known);
        }
        if self.as_condition(expr, &rt).is_some() {
            return;
        }
        if !is_condition_type(&rt) {
            self.diags.push(Diagnostic::new(
                format!("can't use `{}` as a condition", rt.display()),
                expr.span,
            ));
        }
    }
}
