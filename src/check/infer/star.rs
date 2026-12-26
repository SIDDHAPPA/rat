//! `f(*values)`: puts the arguments that `*values` stands for into the call.

use super::*;
use crate::parser::{EXACTLY, STAR};

/// The `values` of the argument `*values`.
pub(super) fn operand(arg: &Expr) -> Option<&Expr> {
    match &arg.kind {
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == STAR) => {
            Some(&args[0].value)
        }
        _ => None,
    }
}

fn can_repeat(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { value, .. } => can_repeat(value),
        _ => false,
    }
}

impl<'a> Checker<'a> {
    fn new_expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.synthetic_id(), kind, span }
    }

    fn copy_expr(&mut self, e: &Expr) -> Expr {
        crate::inherit::clone_expr_fresh(e, &mut self.next_synthetic)
    }

    /// `value[i]`
    fn item_of(&mut self, value: Expr, i: usize) -> Expr {
        let span = value.span;
        let index = Box::new(self.new_expr(ExprKind::Int(i as i64), span));
        self.new_expr(ExprKind::Index { value: Box::new(value), index }, span)
    }

    /// `[item for x in values]`, where `item` is made from `x`.
    fn list_from(&mut self, values: Expr, item: impl Fn(&mut Self, Expr) -> Expr) -> Expr {
        let span = values.span;
        let id = self.synthetic_id();
        let name = format!("{}{}", crate::parser::CHAIN_NAME, id.0);
        let x = self.new_expr(ExprKind::Name(name.clone()), span);
        let kind = ExprKind::ListComp {
            elt: Box::new(item(self, x)),
            target: ForTarget::Name(name, id, span),
            iter: Box::new(values),
            cond: None,
        };
        self.new_expr(kind, span)
    }

    /// The items of all `args` in one list.
    fn all_items(&mut self, args: &[&CallArg], item: impl Fn(&mut Self, Expr) -> Expr) -> Expr {
        let mut all: Option<Expr> = None;
        for a in args {
            let list = match operand(&a.value) {
                Some(values) => {
                    let values = self.copy_expr(values);
                    self.list_from(values, &item)
                }
                None => {
                    let value = self.copy_expr(&a.value);
                    let value = item(self, value);
                    self.new_expr(ExprKind::List(vec![value]), a.span)
                }
            };
            all = Some(match all {
                None => list,
                Some(before) => {
                    let (left, right) = (Box::new(before), Box::new(list));
                    self.new_expr(ExprKind::Binary { op: BinOp::Add, left, right }, a.span)
                }
            });
        }
        all.unwrap_or_else(|| unreachable!("a call with `*` has an argument"))
    }

    /// Checks a call with other arguments than the program has, and puts it into the program.
    pub(super) fn check_changed_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: Vec<CallArg>,
        span: Span,
    ) -> Type {
        let ty = self.check_call(call_id, callee, &args, span);
        // The check may already have replaced the call.
        self.typed.operator_calls.entry(call_id).or_insert_with(|| Expr {
            id: call_id,
            kind: ExprKind::Call { callee: Box::new(callee.clone()), args },
            span,
        });
        ty
    }

    /// Checks a call of a method that has become a function (see `lift`).
    pub(super) fn check_lifted_call(
        &mut self,
        call_id: NodeId,
        method: &Expr,
        object: &Expr,
        function: String,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let callee = self.new_expr(ExprKind::Name(function), method.span);
        let object = CallArg { name: None, value: object.clone(), span: object.span };
        let args = std::iter::once(object).chain(args.iter().cloned()).collect();
        self.check_changed_call(call_id, &callee, args, span)
    }

    /// The arguments of `f(1, 2, 3)` for `def f(a: int, *rest: int)`: `f(1, rest=[2, 3])`.
    pub(super) fn collect_rest(&mut self, callee: &Expr, args: &[CallArg]) -> Option<Vec<CallArg>> {
        if self.rest_params.is_empty() {
            return None;
        }
        let (key, skipped) = self.callee_key(callee)?;
        let (at, name) = self.rest_params.get(&key)?.clone();
        let at = at - skipped;
        let positional = args.iter().take_while(|a| a.name.is_none()).count();
        let is_star = |a: &CallArg| operand(&a.value).is_some();
        if positional <= at || args[..at].iter().any(is_star) {
            return None;
        }
        let rest: Vec<&CallArg> = args[at..positional].iter().collect();
        let value = match rest[..] {
            _ if !rest.iter().any(|a| is_star(a)) => {
                let items = rest.iter().map(|a| a.value.clone()).collect();
                self.new_expr(ExprKind::List(items), rest[0].span)
            }
            _ => self.all_items(&rest, |_, x| x),
        };
        let mut new = args[..at].to_vec();
        new.push(CallArg { name: Some(name), span: value.span, value });
        new.extend(args[positional..].iter().cloned());
        Some(new)
    }

    pub(super) fn check_star_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let errors = self.diags.len();
        let mut new: Vec<CallArg> = Vec::new();
        let mut has_list = false;
        for a in args {
            let Some(values) = operand(&a.value) else {
                new.push(a.clone());
                continue;
            };
            if let ExprKind::Tuple(items) | ExprKind::List(items) = &values.kind {
                new.extend(items.iter().map(|e| CallArg { name: None, value: e.clone(), span: e.span }));
                continue;
            }
            let ty = self.check_expr(values, None, false);
            match self.store.deep_resolve(&ty) {
                Type::Unknown => return Type::Unknown,
                Type::Tuple(ts) if can_repeat(values) => {
                    for i in 0..ts.len() {
                        let tuple = self.copy_expr(values);
                        let value = self.item_of(tuple, i);
                        new.push(CallArg { name: None, value, span: a.span });
                    }
                }
                Type::Tuple(_) => self.diags.push(
                    Diagnostic::new("`*` needs a variable here", values.span)
                        .with_help("store the tuple in a variable first"),
                ),
                other if other.iter_item_type().is_some() => {
                    has_list = true;
                    new.push(a.clone());
                }
                other => self.diags.push(Diagnostic::new(
                    format!("`{}` is not iterable", other.display()),
                    values.span,
                )),
            }
        }
        if self.diags.len() > errors {
            return Type::Unknown;
        }
        if has_list {
            let Some(args) = self.spread_lists(callee, new) else {
                return Type::Unknown;
            };
            new = args;
        }
        self.check_changed_call(call_id, callee, new, span)
    }

    /// The arguments of a call where some are `*values` with an unknown number of values.
    fn spread_lists(&mut self, callee: &Expr, args: Vec<CallArg>) -> Option<Vec<CallArg>> {
        let name = match &callee.kind {
            ExprKind::Name(n) if self.lookup_declared(n).is_none() && !self.typed.func_sigs.contains_key(n) => {
                n.as_str()
            }
            _ => "",
        };
        let (items, named): (Vec<&CallArg>, Vec<&CallArg>) = args.iter().partition(|a| a.name.is_none());
        let first = items.iter().find(|a| operand(&a.value).is_some())?;
        let one = |value: Expr| CallArg { name: None, span: value.span, value };
        if name == "print" {
            let list = self.all_items(&items, |c, x| {
                let span = x.span;
                let part = FStringPart::Expr { expr: Box::new(x), format_spec: None, spec_span: None };
                c.new_expr(ExprKind::FString(vec![part]), span)
            });
            let is_sep = |a: &&&CallArg| a.name.as_deref() == Some("sep");
            let sep = match named.iter().find(is_sep) {
                Some(a) => a.value.clone(),
                None => self.new_expr(ExprKind::Str(" ".to_string()), first.span),
            };
            let join = ExprKind::Attr { value: Box::new(sep), name: "join".to_string() };
            let join = self.new_expr(join, first.span);
            let text = ExprKind::Call { callee: Box::new(join), args: vec![one(list)] };
            let text = self.new_expr(text, first.span);
            let rest = named.iter().filter(|a| !is_sep(a)).map(|a| (*a).clone());
            return Some(std::iter::once(one(text)).chain(rest).collect());
        }
        if name == "min" || name == "max" {
            let list = match items[..] {
                [a] => operand(&a.value)?.clone(),
                _ => self.all_items(&items, |_, x| x),
            };
            return Some(std::iter::once(one(list)).chain(named.into_iter().cloned()).collect());
        }
        if let Some(new) = self.collect_rest(callee, &args) {
            return Some(new);
        }
        let Some(params) = self.params_of(callee) else {
            let mut d = Diagnostic::new("`*` needs a tuple here", first.span);
            if name == "zip" {
                d = d.with_help(
                    "to turn rows into columns, write `[[row[i] for row in rows] for i in range(len(rows[0]))]`",
                );
            }
            self.diags.push(d);
            return None;
        };
        let at = args.iter().position(|a| operand(&a.value).is_some())?;
        let after: Vec<&CallArg> = args[at + 1..].iter().filter(|a| a.name.is_none()).collect();
        let is_free = |(name, _): &&(String, bool)| !named.iter().any(|a| a.name.as_ref() == Some(name));
        let free: Vec<_> = params.iter().skip(at).take_while(is_free).collect();
        let values = operand(&args[at].value)?;
        let mut problem = None;
        if after.iter().any(|a| operand(&a.value).is_some()) {
            problem = Some("only one list can be passed with `*`");
        } else if free.len() <= after.len() {
            problem = Some("there is no parameter left for this argument");
        } else if free.iter().any(|(_, has_default)| *has_default) {
            problem = Some("`*` needs a tuple here, as some parameters have a default");
        } else if !can_repeat(values) {
            problem = Some("`*` needs a variable here");
        }
        if let Some(problem) = problem {
            self.diags.push(Diagnostic::new(problem, args[at].span));
            return None;
        }
        let count = free.len() - after.len();
        let mut new: Vec<CallArg> = args[..at].to_vec();
        for i in 0..count {
            let mut list = self.copy_expr(values);
            if i == 0 {
                let span = list.span;
                let count = self.new_expr(ExprKind::Int(count as i64), span);
                let callee = Box::new(self.new_expr(ExprKind::Name(EXACTLY.to_string()), span));
                let args = vec![one(list), one(count)];
                list = self.new_expr(ExprKind::Call { callee, args }, span);
            }
            new.push(CallArg { name: None, value: self.item_of(list, i), span: args[at].span });
        }
        new.extend(args[at + 1..].iter().cloned());
        Some(new)
    }

    /// The function, method or `__init__` that a call of `callee` runs, if that is known, and how
    /// many of its parameters aren't in the call: the object of a method that became a function.
    fn callee_key(&mut self, callee: &Expr) -> Option<(String, usize)> {
        let mut skipped = 0;
        let key = match &callee.kind {
            ExprKind::Name(n) if self.lookup_declared(n).is_none() => {
                if self.typed.classes.contains_key(n) { format!("{}::__init__", n) } else { n.clone() }
            }
            ExprKind::Attr { value, name } => {
                let errors = self.diags.len();
                let ty = self.check_expr(value, None, false);
                self.diags.truncate(errors);
                match self.store.deep_resolve(&ty) {
                    Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                        let function = crate::lift::method_fn(&c, name);
                        if self.typed.func_sigs.contains_key(&function) {
                            skipped = 1;
                            function
                        } else {
                            format!("{}::{}", c, name)
                        }
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        self.typed.func_sigs.contains_key(&key).then_some((key, skipped))
    }

    /// The parameters that `callee` takes, and if they have a default.
    fn params_of(&mut self, callee: &Expr) -> Option<Vec<(String, bool)>> {
        if let Some((key, skipped)) = self.callee_key(callee) {
            let params = self.typed.func_sigs[&key].params.iter().skip(skipped);
            return Some(params.map(|p| (p.name.clone(), p.default.is_some())).collect());
        }
        if let ExprKind::Name(n) = &callee.kind {
            if let Some(ci) = self.typed.classes.get(n).filter(|_| self.lookup_declared(n).is_none()) {
                return Some(ci.fields.iter().map(|f| (f.name.clone(), f.default.is_some())).collect());
            }
        }
        let errors = self.diags.len();
        let ty = self.check_expr(callee, None, false);
        self.diags.truncate(errors);
        match self.store.deep_resolve(&ty) {
            Type::Fn(params, _) => Some(params.iter().map(|_| (String::new(), false)).collect()),
            _ => None,
        }
    }
}
