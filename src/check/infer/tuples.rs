//! Tuples of any length: `tuple[int, ...]`.
//!
//! In the generated program such a tuple holds a list, and `xs.tuple_items` is that list. This puts
//! the list in wherever a tuple is only read, so everything that works for a list works for it.

use super::operators::has_call;
use super::*;
use crate::check::TUPLE_ITEMS as ITEMS;




impl Checker<'_> {
    /// The list inside `tuple`.
    pub(super) fn items_inside(&mut self, tuple: Expr) -> Expr {
        let span = tuple.span;
        self.new_expr(ExprKind::Attr { value: Box::new(tuple), name: ITEMS.to_string() }, span)
    }

    /// Reads the list inside `value` instead of `value`, if it is a tuple of any length.
    pub(super) fn as_item_list(&mut self, value: &Expr, ty: &Type) -> Option<Type> {
        if !matches!(self.store.deep_resolve(ty), Type::Items(_)) {
            return None;
        }
        let copy = self.copy_expr(value);
        let items = self.items_inside(copy);
        Some(self.put_instead(value.id, items))
    }

    /// The type of `value.tuple_items`.
    pub(super) fn check_item_field(&self, ty: &Type, name: &str) -> Option<Type> {
        match self.store.deep_resolve(ty) {
            Type::Items(t) if name == ITEMS => Some(Type::List(t)),
            _ => None,
        }
    }

    /// Checks `a += b` and `a *= n` for a tuple of any length, and `xs += a` for a list.
    pub(super) fn check_tuple_assign(&mut self, stmt: &Stmt, op: AugOp, (target, tt): (&Expr, &Type), (value, vt): (&Expr, &Type)) -> bool {
        let kind = match (tt, vt) {
            (Type::Items(_), _) if matches!(op, AugOp::Add | AugOp::Mul) => {
                if has_call(target) {
                    let d = Diagnostic::new("the target of this would run twice", target.span);
                    self.diags.push(d.with_help("store what the call gives in a variable first"));
                    return true;
                }
                let (left, right) = (Box::new(self.copy_expr(target)), Box::new(self.copy_expr(value)));
                let value = self.new_expr(ExprKind::Binary { op: op.binary(), left, right }, stmt.span);
                StmtKind::Assign { target: self.copy_expr(target), ann: None, value }
            }
            (Type::List(_), Type::Items(_)) if op == AugOp::Add => {
                let copy = self.copy_expr(value);
                StmtKind::AugAssign { target: self.copy_expr(target), op, value: self.items_inside(copy) }
            }
            _ => return false,
        };
        self.put_stmt(stmt, kind);
        true
    }

    /// Checks `tuple(x)`.
    pub(super) fn check_tuple_call(&mut self, call_id: NodeId, args: &[CallArg], span: Span) -> Type {
        self.has_any_length = true;
        let arg = match args {
            [] => {
                let empty = self.new_expr(ExprKind::Tuple(Vec::new()), span);
                return self.put_instead(call_id, empty);
            }
            [arg] if arg.name.is_none() => &arg.value,
            _ => {
                self.diags.push(Diagnostic::new(format!("`tuple` expects 0 or 1 arguments, got {}", args.len()), span));
                return Type::Unknown;
            }
        };
        let ty = self.check_expr(arg, None, false);
        match self.store.deep_resolve(&ty) {
            Type::Unknown => Type::Unknown,
            Type::Tuple(_) | Type::Items(_) => {
                let same = self.copy_expr(arg);
                self.put_instead(call_id, same)
            }
            Type::List(t) if !matches!(arg.kind, ExprKind::Generator { .. }) => {
                let info = CallInfo { kind: CallKind::Builtin("tuple".to_string()), arg_map: vec![Some(0)] };
                self.typed.call_info.insert(call_id, info);
                Type::Items(t)
            }
            _ => {
                let copy = self.copy_expr(arg);
                let list = self.hidden_call("list", vec![copy]);
                let new = self.hidden_call("tuple", vec![list]);
                self.put_instead(call_id, new)
            }
        }
    }

    /// Checks `value[index]` for a tuple of any length.
    pub(super) fn check_tuple_index(&mut self, expr: &Expr, value: &Expr, index: &Expr, ty: &Type) -> Option<Type> {
        if !matches!(ty, Type::Items(_)) {
            return None;
        }
        let (copy, index) = (self.copy_expr(value), Box::new(self.copy_expr(index)));
        let items = Box::new(self.items_inside(copy));
        let new = self.new_expr(ExprKind::Index { value: items, index }, expr.span);
        Some(self.put_instead(expr.id, new))
    }

    /// Checks `value[1:]` for a tuple of any length.
    pub(super) fn check_tuple_slice(&mut self, expr: &Expr, ty: &Type) -> Option<Type> {
        let ExprKind::Slice { value, .. } = &expr.kind else { return None };
        if !matches!(self.store.deep_resolve(ty), Type::Items(_)) {
            return None;
        }
        let mut slice = self.copy_expr(expr);
        if let ExprKind::Slice { value: inside, .. } = &mut slice.kind {
            let copy = self.copy_expr(value);
            **inside = self.items_inside(copy);
        }
        let new = self.hidden_call("tuple", vec![slice]);
        Some(self.put_instead(expr.id, new))
    }

    /// The items of `e` as a list, for a tuple of any length or a fixed one.
    fn tuple_items(&mut self, e: &Expr, ty: &Type) -> Option<Expr> {
        let copy = self.copy_expr(e);
        Some(match (ty, copy.kind) {
            (Type::Items(_), kind) => self.items_inside(Expr { kind, ..copy }),
            (Type::Tuple(_), ExprKind::Tuple(items)) => self.new_expr(ExprKind::List(items), e.span),
            (Type::Tuple(ts), kind) if !ts.is_empty() => self.hidden_call("list", vec![Expr { kind, ..copy }]),
            (Type::Tuple(_), _) => self.new_expr(ExprKind::List(Vec::new()), e.span),
            _ => return None,
        })
    }

    /// Checks `a + b` and `a * n` with a tuple of any length.
    pub(super) fn check_tuple_operator(&mut self, id: NodeId, op: BinOp, (left, lt): (&Expr, &Type), (right, rt): (&Expr, &Type), span: Span) -> Option<Type> {
        if !matches!(lt, Type::Items(_)) && !matches!(rt, Type::Items(_)) {
            return None;
        }
        let (l, r) = match op {
            BinOp::Add => (self.tuple_items(left, lt)?, self.tuple_items(right, rt)?),
            BinOp::Mul if matches!(lt, Type::Items(_)) => (self.tuple_items(left, lt)?, self.copy_expr(right)),
            BinOp::Mul => (self.copy_expr(left), self.tuple_items(right, rt)?),
            _ => return None,
        };
        let both = self.new_expr(ExprKind::Binary { op, left: Box::new(l), right: Box::new(r) }, span);
        let new = self.hidden_call("tuple", vec![both]);
        Some(self.put_instead(id, new))
    }

    /// Checks `a == b`, `a < b` and `x in a` with a tuple of any length and one of another type.
    pub(super) fn check_tuple_compare(&mut self, expr: &Expr, left: &Expr, op: CmpOp, right: &Expr) -> Option<Type> {
        if !self.has_any_length || matches!(op, CmpOp::Is | CmpOp::IsNot) {
            return None;
        }
        let errors = self.diags.len();
        let tys = [left, right].map(|e| {
            let ty = self.check_expr(e, None, false);
            self.store.deep_resolve(&ty)
        });
        self.diags.truncate(errors);
        let is_items = tys.each_ref().map(|t| matches!(t, Type::Items(_)));
        let (l, r) = match op {
            CmpOp::In | CmpOp::NotIn if is_items[1] => (self.copy_expr(left), self.tuple_items(right, &tys[1])?),
            CmpOp::In | CmpOp::NotIn => {
                // `(1, 2) in xs` for a `list[tuple[int, ...]]`.
                let has_items = match &tys[1] {
                    Type::List(t) | Type::Set(t) | Type::Dict(t, _) => matches!(**t, Type::Items(_)),
                    _ => false,
                };
                if !has_items || !matches!(tys[0], Type::Tuple(_)) {
                    return None;
                }
                let items = self.tuple_items(left, &tys[0])?;
                (self.hidden_call("tuple", vec![items]), self.copy_expr(right))
            }
            _ if is_items[0] || is_items[1] => (self.tuple_items(left, &tys[0])?, self.tuple_items(right, &tys[1])?),
            _ => return None,
        };
        let new = self.new_expr(ExprKind::Compare { left: Box::new(l), ops: vec![(op, r)] }, expr.span);
        Some(self.put_instead(expr.id, new))
    }

    /// Checks `a.count(x)` and `a.index(x)` for a tuple of any length.
    pub(super) fn check_tuple_method(&mut self, id: NodeId, (object, ty): (&Expr, &Type), method: &str, args: &[CallArg], span: Span) -> Option<Type> {
        if !matches!(ty, Type::Items(_)) {
            return None;
        }
        if !matches!(method, "count" | "index") {
            let message = format!("`{}` has no method `{}`", ty.display(), method);
            let d = Diagnostic::new(message, span).with_help("a tuple can't change: `list(...)` makes a list of its items");
            self.diags.push(d);
            return Some(Type::Unknown);
        }
        let copy = self.copy_expr(object);
        let items = self.items_inside(copy);
        let mut call = self.method_call(items, method, Vec::new(), span);
        if let ExprKind::Call { args: new, .. } = &mut call.kind {
            *new = args.iter().map(|a| CallArg { value: self.copy_expr(&a.value), ..a.clone() }).collect();
        }
        Some(self.put_instead(id, call))
    }
}
