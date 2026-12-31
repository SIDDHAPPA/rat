//! Checking operators, including the ones that classes define.

use super::*;
use crate::parser::NUMBER;

impl<'a> Checker<'a> {
    /// In `x + 1`, a not-yet-known `x` (such as an unannotated lambda parameter) takes the
    /// type of the other operand.
    pub(super) fn pin_unknown_operand(&mut self, op: BinOp, lt: &Type, rt: &Type) {
        if matches!(op, BinOp::And | BinOp::Or) {
            return;
        }
        let rl = self.store.deep_resolve(lt);
        let rr = self.store.deep_resolve(rt);
        let (var, other) = match (&rl, &rr) {
            (Type::Var(_), Type::Var(_)) => return,
            (Type::Var(_), other) => (&rl, other),
            (other, Type::Var(_)) => (&rr, other),
            _ => return,
        };
        let pinned = match (op, other) {
            (_, Type::Int | Type::Float) => other.clone(),
            // Repetition: `"ab" * n`.
            (BinOp::Mul, Type::Str | Type::Bytes | Type::List(_)) => Type::Int,
            (BinOp::Add, Type::Str | Type::Bytes | Type::List(_)) => other.clone(),
            (BinOp::Sub | BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor, Type::Set(_)) => {
                other.clone()
            }
            _ => return,
        };
        let _ = self.store.unify(var, &pinned);
    }

    /// Does a value of type `ty` have a method `name` that the program defines?
    pub(super) fn defines_method(&self, ty: &Type, name: &str) -> bool {
        let in_protocol = |p: &String| {
            self.typed
                .protocols
                .get(p)
                .is_some_and(|p| p.methods.iter().any(|m| m.name == name))
        };
        match ty {
            Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                self.typed.has_method(c, name)
            }
            Type::Protocol(p) => in_protocol(p),
            Type::Param(t) => self.cur_type_param_bounds.get(t).is_some_and(in_protocol),
            _ => false,
        }
    }

    pub(super) fn synthetic_id(&mut self) -> NodeId {
        self.next_synthetic += 1;
        NodeId(self.next_synthetic - 1)
    }

    /// Checks `recv.method(arg)` written as an operator. `known` are the operands' types.
    /// The method that gives `object.name`, if that isn't a field.
    pub(super) fn getter(&self, ty: &Type, name: &str) -> Option<String> {
        let method = |prefix| format!("{}{}", prefix, name);
        [method(GET), method(CLASS_GET)].into_iter().find(|m| self.defines_method(ty, m))
    }

    /// Checks `object.name` if `name` is a property.
    pub(super) fn check_property(&mut self, expr: &Expr, (object, ty): (&Expr, &Type), getter: &str) -> Type {
        if let Some(mut read) = self.simple_getter(ty, getter).filter(|_| !has_call(object)) {
            // `return self._items` alone needs no call, and no copy of the list.
            put_object(&mut read, object);
            read.id = expr.id;
            let errors = self.diags.len();
            self.known_types.insert(object.id, ty.clone());
            let found = self.check_expr(&read, None, false);
            self.known_types.remove(&object.id);
            let want = match ty {
                Type::Class(c) => self.typed.func_sigs.get(&format!("{}::{}", c, getter)).map(|s| s.ret.clone()),
                _ => None,
            };
            let want = want.map(|t| self.store.deep_resolve(&t));
            let found = self.store.deep_resolve(&found);
            if self.diags.len() == errors && want.is_some_and(|w| w == found || matches!(w, Type::Var(_))) {
                self.typed.operator_calls.insert(expr.id, read);
                return found;
            }
            self.diags.truncate(errors);
            self.typed.attr_info.remove(&expr.id);
        }
        self.check_operator_call(expr.id, (object, ty), getter, None, expr.span)
    }

    /// What the method `getter` returns, if it only reads a field or a class variable, in every
    /// class that an object of type `ty` can have.
    fn simple_getter(&mut self, ty: &Type, getter: &str) -> Option<Expr> {
        let Type::Class(class) = ty else { return None };
        let read = simple_read(self.fn_defs.get(&format!("{}::{}", class, getter))?)?;
        let mut below = self.typed.class_bases.keys().filter(|c| *c != class && !crate::bases::is_copy(c) && self.typed.is_subtype(c, class));
        let is_same = |c: &String| {
            let f = self.fn_defs.get(&format!("{}::{}", c, getter));
            f.and_then(|f| simple_read(f)).is_some_and(|other| same_read(read, other))
        };
        if !below.all(is_same) {
            return None;
        }
        Some(crate::inherit::clone_expr_fresh(read, &mut self.next_synthetic))
    }

    /// Checks `object.name = value` if `name` is a property.
    pub(super) fn check_property_assign(&mut self, stmt: &Stmt, target: &Expr, value: &Expr) -> bool {
        let Some((object, object_ty, getter)) = self.property_target(target) else { return false };
        let ExprKind::Attr { name, .. } = &target.kind else { return false };
        if getter.starts_with(CLASS_GET) {
            self.diags.push(
                Diagnostic::new(
                    format!("`{}` belongs to the class, so it can't be set for one object", name),
                    target.span,
                )
                .with_help(format!(
                    "write `{0}.{1} = ...` to set it for all of them, or declare a field: `{1}: int = 0`",
                    object_ty.display(),
                    name
                )),
            );
            return true;
        }
        let setter = format!("{}{}", PUT, name);
        if !self.defines_method(&object_ty, &setter) {
            self.diags.push(
                Diagnostic::new(format!("the property `{}` can't be set", name), target.span)
                    .with_help(format!("add a method for it, with `@{}.setter` in front", name)),
            );
            return true;
        }
        if has_call(object) && has_call(value) {
            self.diags.push(
                Diagnostic::new("this target can't contain a call", target.span)
                    .with_help("store the result of the call in a variable first"),
            );
            return true;
        }
        let want = match &object_ty {
            Type::Class(c) => {
                self.typed.func_sigs.get(&format!("{}::{}", c, setter)).and_then(|s| s.params.last()).map(|p| p.ty.clone())
            }
            _ => None,
        };
        let factory = matches!(&object_ty, Type::Class(c) if name == "row_factory" && c.starts_with("sqlite3__"));
        let factory = factory.then(|| self.row_factory(value));
        let value = factory.as_ref().unwrap_or(value);
        let value_ty = self.check_expr(value, want.as_ref(), false);
        let id = self.synthetic_id();
        self.check_operator_call(id, (object, &object_ty), &setter, Some((value, &value_ty)), stmt.span);
        if let Some(call) = self.typed.operator_calls.get(&id).cloned() {
            let kind = StmtKind::Expr(call);
            self.typed.operator_stmts.insert(stmt.id, Stmt { id: stmt.id, kind, span: stmt.span });
        }
        true
    }

    /// The object of the property `target`, its type and the method that reads it.
    pub(super) fn property_target<'e>(&mut self, target: &'e Expr) -> Option<(&'e Expr, Type, String)> {
        let ExprKind::Attr { value, name } = &target.kind else { return None };
        // Most programs have no property with this name.
        if !self.property_names.contains(name) {
            return None;
        }
        let ty = self.check_expr(value, None, false);
        let ty = self.store.deep_resolve(&ty);
        let getter = self.getter(&ty, name)?;
        Some((value, ty, getter))
    }

    pub(super) fn check_operator_call(
        &mut self,
        id: NodeId,
        (recv, recv_ty): (&Expr, &Type),
        method: &str,
        arg: Option<(&Expr, &Type)>,
        span: Span,
    ) -> Type {
        let callee = Expr {
            id: self.synthetic_id(),
            kind: ExprKind::Attr {
                value: Box::new(recv.clone()),
                name: method.to_string(),
            },
            span,
        };
        let args: Vec<CallArg> = arg
            .iter()
            .map(|(a, _)| CallArg {
                name: None,
                value: (*a).clone(),
                span: a.span,
            })
            .collect();
        // The operands are checked already; doing it again for every level of `a + b + c`
        // would take exponential time.
        let operands = std::iter::once((recv, recv_ty)).chain(arg);
        let ids: Vec<NodeId> = operands
            .map(|(e, t)| {
                self.known_types.insert(e.id, t.clone());
                e.id
            })
            .collect();
        let ty = self.check_call(id, &callee, &args, span);
        for i in ids {
            self.known_types.remove(&i);
        }
        let kind = ExprKind::Call {
            callee: Box::new(callee),
            args,
        };
        self.typed.operator_calls.insert(id, Expr { id, kind, span });
        ty
    }

    /// Checks `left op right` if one of them defines the operator.
    pub(super) fn check_operator(
        &mut self,
        id: NodeId,
        op: BinOp,
        left: (&Expr, &Type),
        right: (&Expr, &Type),
        span: Span,
    ) -> Option<Type> {
        let (method, reflected) = crate::check::operator_methods(op)?;
        let has_reflected = self.defines_method(right.1, reflected);
        if self.defines_method(left.1, method) {
            let fits = match left.1 {
                Type::Class(c) => {
                    let sig = self.typed.func_sigs.get(&format!("{}::{}", c, method));
                    let want = sig.and_then(|s| s.params.first()).map(|p| p.ty.clone());
                    want.is_none_or(|w| self.compat(&w, right.1).is_ok())
                }
                _ => true,
            };
            if fits || !has_reflected {
                return Some(self.check_operator_call(id, left, method, Some(right), span));
            }
        }
        if !has_reflected {
            return None;
        }
        if has_call(left.0) && has_call(right.0) {
            self.diags.push(
                Diagnostic::new(
                    format!("can't tell which side of `{}` to run first", reflected),
                    span,
                )
                .with_help("store the left side in a variable first"),
            );
            return Some(Type::Unknown);
        }
        Some(self.check_operator_call(id, right, reflected, Some(left), span))
    }

    /// Checks `target op= value` if the class of one of them defines the operator.
    pub(super) fn check_operator_assign(
        &mut self,
        stmt: &Stmt,
        op: AugOp,
        (target, target_ty): (&Expr, &Type),
        (value, value_ty): (&Expr, &Type),
    ) -> bool {
        let in_place = match op {
            AugOp::Add => "__iadd__",
            AugOp::Sub => "__isub__",
            AugOp::Mul => "__imul__",
            AugOp::Div => "__itruediv__",
            AugOp::FloorDiv => "__ifloordiv__",
            AugOp::Mod => "__imod__",
            AugOp::Pow => "__ipow__",
            AugOp::BitOr => "__ior__",
            AugOp::BitXor => "__ixor__",
            AugOp::BitAnd => "__iand__",
            AugOp::Shl => "__ilshift__",
            AugOp::Shr => "__irshift__",
        };
        let op = op.binary();
        let (method, reflected) = crate::check::operator_methods(op).unwrap();
        let is_in_place = self.defines_method(target_ty, in_place);
        if !is_in_place
            && !self.defines_method(target_ty, method)
            && !self.defines_method(value_ty, reflected)
        {
            return false;
        }
        if has_call(target) {
            self.diags.push(
                Diagnostic::new("this target can't contain a call", target.span)
                    .with_help("store the result of the call in a variable first"),
            );
            return true;
        }
        let read = crate::inherit::clone_expr_fresh(target, &mut self.next_synthetic);
        let read_ty = self.check_expr(&read, None, false);
        let read_ty = self.store.deep_resolve(&read_ty);
        let id = self.synthetic_id();
        let (left, right) = ((&read, &read_ty), (value, value_ty));
        if is_in_place {
            // `a.__iadd__(b)` changes `a` itself, also when `a` belongs to the caller.
            // `check_program` makes sure that the method gives back `self`.
            self.check_operator_call(id, left, in_place, Some(right), stmt.span);
            if let Some(call) = self.typed.operator_calls.get(&id).cloned() {
                self.typed.in_place_calls.push((id, stmt.span));
                self.typed.operator_stmts.insert(
                    stmt.id,
                    Stmt {
                        id: stmt.id,
                        kind: StmtKind::Expr(call),
                        span: stmt.span,
                    },
                );
            }
            return true;
        }
        let new_ty = self.check_operator(id, op, left, right, stmt.span);
        let Some(call) = self.typed.operator_calls.get(&id).cloned() else {
            return true;
        };
        let new = Stmt {
            id: stmt.id,
            kind: StmtKind::Assign {
                target: target.clone(),
                ann: None,
                value: call,
            },
            span: stmt.span,
        };
        self.known_types.insert(id, new_ty.unwrap_or(Type::Unknown));
        self.check_stmt(&new);
        self.known_types.remove(&id);
        self.typed.operator_stmts.insert(stmt.id, new);
        true
    }

    /// `int(e)` for a `bool`, which Python's operators treat that way.
    fn bool_as_int(&mut self, e: &Expr, ty: &Type) -> Expr {
        match ty {
            Type::Bool => self.hidden_call("int", vec![e.clone()]),
            _ => e.clone(),
        }
    }

    /// What `left op right` stands for if one of them is a `bool` or an `int | float`, and both
    /// are numbers.
    fn number_operator(&mut self, op: BinOp, left: (&Expr, &Type), right: (&Expr, &Type), span: Span) -> Option<Expr> {
        use BinOp::*;
        let is_whole = |t: &Type| matches!(t, Type::Int | Type::Bool);
        let types = [left.1, right.1];
        let fits = match op {
            Add | Sub | Mul | Div | FloorDiv | Mod | Pow => {
                types.iter().all(|t| is_whole(t) || **t == Type::Float || t.is_int_or_float())
            }
            BitOr | BitXor | BitAnd => types.iter().all(|t| is_whole(t)) && types.contains(&&Type::Int),
            Shl | Shr => types.iter().all(|t| is_whole(t)),
            _ => false,
        };
        let has_union = types.iter().any(|t| t.is_int_or_float());
        if !fits || !has_union && !types.contains(&&Type::Bool) {
            return None;
        }
        let (left, right) = (self.bool_as_int(left.0, left.1), self.bool_as_int(right.0, right.1));
        if has_union {
            return Some(self.number_call(bin_op_str(op), vec![left, right]));
        }
        let kind = ExprKind::Binary { op, left: Box::new(left), right: Box::new(right) };
        Some(self.new_expr(kind, span))
    }

    /// Puts `float(e)` where the program has `e`, an `int | float`.
    pub(super) fn use_as_float(&mut self, e: &Expr) -> Type {
        let value = self.copy_expr(e);
        let number = self.hidden_call("float", vec![value]);
        let ty = self.put_instead(e.id, number);
        self.known_types.insert(e.id, ty.clone());
        self.check_expr(e, None, false);
        self.known_types.remove(&e.id);
        ty
    }

    /// `floor(e)` and `ceil(e)` of an `int | float`.
    pub(super) fn round_number(&mut self, e: &Expr, is_up: bool) -> Expr {
        let sign = if is_up { -1 } else { 1 };
        let [sign, one, back] = [sign, 1, sign].map(|n| self.new_expr(ExprKind::Int(n), e.span));
        let value = self.copy_expr(e);
        let value = self.number_call("*", vec![value, sign]);
        let value = self.number_call("//", vec![value, one]);
        let whole = self.hidden_call("int", vec![value]);
        self.new_expr(ExprKind::Binary { op: BinOp::Mul, left: Box::new(whole), right: Box::new(back) }, e.span)
    }

    fn number_call(&mut self, op: &str, values: Vec<Expr>) -> Expr {
        let mut args = vec![self.new_expr(ExprKind::Str(op.to_string()), values[0].span)];
        args.extend(values);
        self.hidden_call(NUMBER, args)
    }

    /// Checks `target op= value` if one of them is a `bool` or an `int | float`.
    pub(super) fn check_number_assign(
        &mut self,
        stmt: &Stmt,
        op: AugOp,
        (target, target_ty): (&Expr, &Type),
        (value, value_ty): (&Expr, &Type),
    ) -> bool {
        let is_same = value_ty.is_numeric() && op != AugOp::Div && (*target_ty == Type::Float || value_ty == target_ty);
        if let Some(path) = field_path(target).filter(|_| target_ty.is_numeric() && !is_same) {
            // An `int | float` that is known to be an `int` here may become a `float`.
            let known = self.cur_narrowed.clone();
            self.lose_facts(|(n, _)| *n == path);
            let whole = crate::inherit::clone_expr_fresh(target, &mut self.next_synthetic);
            let ty = self.check_expr(&whole, None, false);
            let ty = self.store.deep_resolve(&ty);
            if ty.is_int_or_float() {
                return self.check_number_assign(stmt, op, (&whole, &ty), (value, value_ty));
            }
            self.cur_narrowed = known;
        }
        let new = match (target_ty, value_ty) {
            (Type::Int, Type::Bool) | (Type::Float, Type::Bool) => {
                self.known_types.insert(value.id, value_ty.clone());
                let value = self.bool_as_int(value, value_ty);
                StmtKind::AugAssign { target: target.clone(), op, value }
            }
            (Type::Float, t) if t.is_int_or_float() => {
                self.known_types.insert(value.id, value_ty.clone());
                let value = self.hidden_call("float", vec![value.clone()]);
                StmtKind::AugAssign { target: target.clone(), op, value }
            }
            (t, Type::Int | Type::Float | Type::Bool | Type::Union(_)) if t.is_int_or_float() && !has_call(target) => {
                let read = crate::inherit::clone_expr_fresh(target, &mut self.next_synthetic);
                self.known_types.insert(value.id, value_ty.clone());
                let Some(sum) = self.number_operator(op.binary(), (&read, target_ty), (value, value_ty), stmt.span) else {
                    self.known_types.remove(&value.id);
                    return false;
                };
                StmtKind::Assign { target: target.clone(), ann: None, value: sum }
            }
            _ => return false,
        };
        let new = Stmt { id: stmt.id, kind: new, span: stmt.span };
        self.check_stmt(&new);
        self.known_types.remove(&value.id);
        self.typed.operator_stmts.insert(stmt.id, new);
        true
    }

    pub(super) fn check_binary(
        &mut self,
        expr: &Expr,
        op: BinOp,
        (left, right): (&Expr, &Expr),
        expected: Option<&Type>,
        in_cond: bool,
    ) -> Type {
        let (id, span) = (expr.id, expr.span);
        // `[None] * n` for a `list[Node | None]`.
        let list = expected.map(|t| self.store.deep_resolve(t));
        let list = list.filter(|t| matches!(op, BinOp::Mul | BinOp::Add) && matches!(t, Type::List(_)));
        let wanted = |e: &Expr| list.as_ref().filter(|_| matches!(e.kind, ExprKind::List(_)));
        let lt = self.check_expr(left, wanted(left), in_cond && matches!(op, BinOp::And | BinOp::Or));
        let known = match (op, self.known_facts(left)) {
            (BinOp::And, (yes, _)) => yes,
            (BinOp::Or, (_, no)) => no,
            _ => Facts::new(),
        };
        let (rt, _) = self.with_facts(known, |c| {
            c.check_expr(right, wanted(right), in_cond && matches!(op, BinOp::And | BinOp::Or))
        });
        self.pin_unknown_operand(op, &lt, &rt);
        let rl = self.store.deep_resolve(&lt);
        let rr = self.store.deep_resolve(&rt);
        if !matches!(op, BinOp::And | BinOp::Or) {
            if let Some((e, _)) = [(left, &rl), (right, &rr)]
                .into_iter()
                .find(|(_, t)| matches!(t, Type::Var(_)))
            {
                if matches!(&e.kind, ExprKind::Name(n) if n.starts_with(crate::library_calls::ARG)) {
                    self.diags.push(
                        Diagnostic::new("can't tell what types this function gets", e.span)
                            .with_help("write the type of the variable that holds it, such as `dict[str, Callable[[int, int], int]]`"),
                    );
                    return Type::Unknown;
                }
                let what = match &e.kind {
                    ExprKind::Name(n) => format!("`{}`", n),
                    _ => "this value".to_string(),
                };
                self.diags.push(
                    Diagnostic::new(format!("can't tell the type of {}", what), e.span)
                        .with_help("add a type annotation, e.g. `lambda (x: int): x + x`"),
                );
                return Type::Unknown;
            }
        }
        if rl == Type::Unknown || rr == Type::Unknown {
            return if matches!(op, BinOp::And | BinOp::Or) {
                Type::Bool
            } else {
                Type::Unknown
            };
        }
        if let Some(t) = self.check_any_operator(id, op, (left, &rl), (right, &rr), span) {
            return t;
        }
        if let Some(t) = self.check_tuple_operator(id, op, (left, &rl), (right, &rr), span) {
            return t;
        }
        if let Some(t) = self.check_operator(id, op, (left, &rl), (right, &rr), span) {
            return t;
        }
        if let Some(new) = self.number_operator(op, (left, &rl), (right, &rr), span) {
            for (e, t) in [(left, &rl), (right, &rr)] {
                self.known_types.insert(e.id, t.clone());
            }
            let ty = self.put_instead(id, new);
            for e in [left, right] {
                self.known_types.remove(&e.id);
            }
            return ty;
        }

        match op {
            BinOp::And | BinOp::Or if !in_cond && rl == Type::Bool && rr == Type::Any => {
                // `x and y` is `y if x else x`, and `x` is a `bool` here.
                let cond = Box::new(self.copy_expr(left));
                let known = self.new_expr(ExprKind::Bool(op == BinOp::Or), left.span);
                let right = self.copy_expr(right);
                let [known, right] = [known, right].map(|e| {
                    let span = e.span;
                    Box::new(self.any_call("wrap", vec![e], span))
                });
                let (then, other) = if op == BinOp::Or { (known, right) } else { (right, known) };
                let new = self.new_expr(ExprKind::IfElse { cond, then, other }, span);
                self.put_instead(id, new)
            }
            BinOp::And | BinOp::Or => {
                if !in_cond && (rl != Type::Bool || rr != Type::Bool) {
                    self.diags.push(
                        Diagnostic::new(
                            format!(
                                "`{}` on `{}` and `{}` is only allowed inside conditions (`if`/`while`)",
                                if op == BinOp::And { "and" } else { "or" },
                                rl.display(),
                                rr.display()
                            ),
                            span,
                        )
                        .with_help("use `bool` values or write an explicit `if`/`else`"),
                    );
                }
                Type::Bool
            }
            BinOp::Add => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Str, Type::Str) => Type::Str,
                (Type::Bytes, Type::Bytes) => Type::Bytes,
                (Type::List(a), Type::List(b)) => {
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't concatenate `{}` and `{}`",
                                Type::List(Box::new(self.store.deep_resolve(&x))).display(),
                                Type::List(Box::new(self.store.deep_resolve(&y))).display()
                            ),
                            span,
                        ));
                    }
                    Type::List(Box::new(self.store.resolve(a)))
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't add `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if (rl == Type::Int && rr == Type::Str) || (rl == Type::Str && rr == Type::Int)
                    {
                        d = d.with_help("convert with str(...)");
                    } else if matches!((&rl, &rr), (Type::Str, Type::Bytes) | (Type::Bytes, Type::Str)) {
                        d = d.with_help("`text.encode()` makes `bytes` of a `str`, and `data.decode()` a `str` of `bytes`");
                    } else if matches!(rl, Type::Param(_)) || matches!(rr, Type::Param(_)) {
                        d = Diagnostic::new(
                            format!(
                                "can't add `{}` and `{}` (generic types only support comparison and printing)",
                                rl.display(),
                                rr.display()
                            ),
                            span,
                        );
                    } else if let Some(h) = self.optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Sub => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Set(a), Type::Set(b)) => {
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't subtract `set[{}]` and `set[{}]`",
                                self.store.deep_resolve(&x).display(),
                                self.store.deep_resolve(&y).display()
                            ),
                            span,
                        ));
                    }
                    Type::Set(Box::new(self.store.deep_resolve(a)))
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't subtract `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if let Some(h) = self.optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Mul => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Str, Type::Int) | (Type::Int, Type::Str) => Type::Str,
                (Type::Bytes, Type::Int) | (Type::Int, Type::Bytes) => Type::Bytes,
                (Type::List(a), Type::Int) | (Type::Int, Type::List(a)) => {
                    Type::List(a.clone())
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't multiply `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if let Some(h) = self.optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Div => {
                if rl.is_numeric() && rr.is_numeric() {
                    Type::Float
                } else {
                    self.diags.push(Diagnostic::new(
                        format!("can't divide `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    ));
                    Type::Unknown
                }
            }
            BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => match (&rl, &rr) {
                (Type::Int, Type::Int) if op == BinOp::Pow && is_negative_int(right) => Type::Float,
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                _ => {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "can't apply `{}` to `{}` and `{}`",
                            bin_op_str(op),
                            rl.display(),
                            rr.display()
                        ),
                        span,
                    ));
                    Type::Unknown
                }
            },
            BinOp::BitOr
                if matches!(rl, Type::Dict(..))
                    && matches!(rr, Type::Dict(..)) =>
            {
                for (e, t) in [(left, &rl), (right, &rr)] {
                    self.known_types.insert(e.id, t.clone());
                }
                let mut call = self.hidden_call(crate::parser::MERGE, vec![left.clone(), right.clone()]);
                call.id = id;
                let ty = self.check_expr(&call, None, false);
                for e in [left, right] {
                    self.known_types.remove(&e.id);
                }
                self.typed.operator_calls.insert(id, call);
                ty
            }
            BinOp::MatMul => {
                let text = format!("can't use `@` with `{}` and `{}`", rl.display(), rr.display());
                self.diags.push(Diagnostic::new(text, span).with_help("a class can define `__matmul__`"));
                Type::Unknown
            }
            BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => {
                if rl == Type::Int && rr == Type::Int {
                    Type::Int
                } else if matches!(op, BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor)
                    && matches!((&rl, &rr), (Type::Set(_), Type::Set(_)))
                {
                    let (Type::Set(a), Type::Set(b)) = (&rl, &rr) else {
                        unreachable!()
                    };
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't combine `set[{}]` and `set[{}]`",
                                self.store.deep_resolve(&x).display(),
                                self.store.deep_resolve(&y).display()
                            ),
                            span,
                        ));
                    }
                    Type::Set(Box::new(self.store.deep_resolve(a)))
                } else {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "bitwise `{}` requires `int` operands, got `{}` and `{}`",
                            bin_op_str(op),
                            rl.display(),
                            rr.display()
                        ),
                        span,
                    ));
                    Type::Unknown
                }
            }
        }
    }
}

/// `self._x` in a method that is only `return self._x`, or the variable of the top level there.
fn simple_read(f: &FnDef) -> Option<&Expr> {
    let is_text = |s: &&Stmt| matches!(&s.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)));
    let mut body = f.body.iter().skip_while(is_text);
    let (Some(Stmt { kind: StmtKind::Return(Some(e)), .. }), None) = (body.next(), body.next()) else {
        return None;
    };
    let is_field = matches!(&e.kind, ExprKind::Attr { value, .. }
        if matches!(&value.kind, ExprKind::Name(n) if n == "self"));
    let is_variable = f.name.starts_with(CLASS_GET);
    (is_field || is_variable).then_some(e)
}

fn same_read(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Attr { name: a, .. }, ExprKind::Attr { name: b, .. }) => a == b,
        (ExprKind::Name(a), ExprKind::Name(b)) => a == b,
        _ => crate::constants::constant_read(a).is_some_and(|n| crate::constants::constant_read(b) == Some(n)),
    }
}

/// Puts `object` in place of the `self` in `read`.
fn put_object(read: &mut Expr, object: &Expr) {
    if let ExprKind::Attr { value, .. } = &mut read.kind {
        **value = object.clone();
    }
}

pub(super) fn has_call(e: &Expr) -> bool {
    let mut found = false;
    // `a:b` in an index runs nothing.
    let is_part = |f: &Expr| matches!(&f.kind, ExprKind::Name(n) if n == crate::parser::PART || n == crate::parser::DOTS);
    e.walk(&mut |x| {
        found |= match &x.kind {
            ExprKind::Call { callee, .. } => !is_part(callee),
            ExprKind::Await(_) => true,
            _ => false,
        }
    });
    found
}
