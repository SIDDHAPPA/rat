//! Checking operators, including the ones that classes define.

use super::*;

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
            (BinOp::Mul, Type::Str | Type::List(_)) => Type::Int,
            (BinOp::Add, Type::Str | Type::List(_)) => other.clone(),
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
        let has_call = |e: &Expr| {
            let mut found = false;
            e.walk(&mut |x| found |= matches!(x.kind, ExprKind::Call { .. } | ExprKind::Await(_)));
            found
        };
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
        let (in_place, op) = match op {
            AugOp::Add => ("__iadd__", BinOp::Add),
            AugOp::Sub => ("__isub__", BinOp::Sub),
            AugOp::Mul => ("__imul__", BinOp::Mul),
            AugOp::Div => ("__itruediv__", BinOp::Div),
            AugOp::FloorDiv => ("__ifloordiv__", BinOp::FloorDiv),
            AugOp::Mod => ("__imod__", BinOp::Mod),
            AugOp::Pow => ("__ipow__", BinOp::Pow),
            AugOp::BitOr => ("__ior__", BinOp::BitOr),
            AugOp::BitXor => ("__ixor__", BinOp::BitXor),
            AugOp::BitAnd => ("__iand__", BinOp::BitAnd),
            AugOp::Shl => ("__ilshift__", BinOp::Shl),
            AugOp::Shr => ("__irshift__", BinOp::Shr),
        };
        let (method, reflected) = crate::check::operator_methods(op).unwrap();
        let is_in_place = self.defines_method(target_ty, in_place);
        if !is_in_place
            && !self.defines_method(target_ty, method)
            && !self.defines_method(value_ty, reflected)
        {
            return false;
        }
        let mut has_call = false;
        target.walk(&mut |e| has_call |= matches!(e.kind, ExprKind::Call { .. } | ExprKind::Await(_)));
        if has_call {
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

    pub(super) fn check_binary(
        &mut self,
        id: NodeId,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        span: Span,
        in_cond: bool,
    ) -> Type {
        let lt = self.check_expr(left, None, in_cond && matches!(op, BinOp::And | BinOp::Or));
        let known = match (op, self.known_facts(left)) {
            (BinOp::And, (yes, _)) => yes,
            (BinOp::Or, (_, no)) => no,
            _ => Facts::new(),
        };
        let (rt, _) = self.with_facts(known, |c| {
            c.check_expr(right, None, in_cond && matches!(op, BinOp::And | BinOp::Or))
        });
        self.pin_unknown_operand(op, &lt, &rt);
        let rl = self.store.deep_resolve(&lt);
        let rr = self.store.deep_resolve(&rt);
        if !matches!(op, BinOp::And | BinOp::Or) {
            if let Some((e, _)) = [(left, &rl), (right, &rr)]
                .into_iter()
                .find(|(_, t)| matches!(t, Type::Var(_)))
            {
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
        if let Some(t) = self.check_operator(id, op, (left, &rl), (right, &rr), span) {
            return t;
        }

        match op {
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
                    } else if matches!(rl, Type::Param(_)) || matches!(rr, Type::Param(_)) {
                        d = Diagnostic::new(
                            format!(
                                "can't add `{}` and `{}` (generic types only support comparison and printing)",
                                rl.display(),
                                rr.display()
                            ),
                            span,
                        );
                    } else if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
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
                    if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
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
                (Type::List(a), Type::Int) | (Type::Int, Type::List(a)) => {
                    Type::List(a.clone())
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't multiply `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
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
