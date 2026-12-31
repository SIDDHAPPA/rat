//! `f(*values)`: puts the arguments that `*values` stands for into the call.

use super::*;
use crate::parser::{EXACTLY, MERGE, NAMED_STAR, NO_NAMES, STAR, UNPACK};

/// The `values` of the argument `*values`.
pub(super) fn operand(arg: &Expr) -> Option<&Expr> {
    match &arg.kind {
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == STAR) => {
            Some(&args[0].value)
        }
        _ => None,
    }
}

/// Are these the items of a value that isn't a list, and has an end?
fn can_unpack(ty: &Type) -> bool {
    matches!(ty, Type::Str | Type::Bytes | Type::Set(_) | Type::DictKeys(_) | Type::DictValues(_) | Type::Dict(..) | Type::Items(_) | Type::Any)
}

fn can_repeat(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Name(_) => true,
        ExprKind::Attr { value, .. } => can_repeat(value),
        _ => false,
    }
}

impl<'a> Checker<'a> {
    pub(super) fn new_expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.synthetic_id(), kind, span }
    }

    pub(super) fn copy_expr(&mut self, e: &Expr) -> Expr {
        crate::inherit::clone_expr_fresh(e, &mut self.next_synthetic)
    }

    /// `value[i]`
    fn item_of(&mut self, value: Expr, i: usize) -> Expr {
        let span = value.span;
        let index = Box::new(self.new_expr(ExprKind::Int(i as i64), span));
        self.new_expr(ExprKind::Index { value: Box::new(value), index }, span)
    }

    /// `[item for x in values]`, where `item` is made from `x`.
    pub(super) fn list_from(&mut self, values: Expr, item: impl Fn(&mut Self, Expr) -> Expr) -> Expr {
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
    pub(super) fn all_items(&mut self, args: &[&CallArg], item: impl Fn(&mut Self, Expr) -> Expr) -> Expr {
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

    /// The arguments of `f(1, a=2, b=3)` for `def f(x: int, **more: int)`:
    /// `f(1, more={"a": 2, "b": 3})`. Gives None if nothing changes, and an error if it was reported.
    pub(super) fn collect_named(&mut self, callee: &Expr, args: &[CallArg]) -> Result<Option<Vec<CallArg>>, ()> {
        if args.iter().any(|a| self.named_rest.contains(&a.value.id)) {
            return Ok(None);
        }
        let is_star = |a: &CallArg| a.name.as_deref() == Some(NAMED_STAR);
        let star = args.iter().find(|a| is_star(a));
        let found = self.callee_key(callee).and_then(|(key, skipped)| {
            Some((self.named_rest_params.get(&key)?.clone(), key, skipped))
        });
        let Some((rest, key, skipped)) = found else {
            if let Some(star) = star {
                self.diags.push(
                    Diagnostic::new("`**` needs a function that has a parameter with `**`", star.span)
                        .with_help("pass the arguments by name, as in `f(size=d[\"size\"])`"),
                );
                return Err(());
            }
            return Ok(None);
        };
        let sig = &self.typed.func_sigs[&key];
        let function = sig.name.clone();
        let names: Vec<String> =
            sig.params.iter().map(|p| p.name.clone()).filter(|n| *n != rest && n != "self").collect();
        let takes = names.len() - skipped;
        if let Some(a) = args.iter().filter(|a| a.name.is_none()).nth(takes) {
            let s = if takes == 1 { "" } else { "s" };
            self.diags.push(
                Diagnostic::new(format!("`{}` takes {} argument{} without a name", function, takes, s), a.span)
                    .with_help(format!("the arguments for `**{}` need a name", rest)),
            );
            return Err(());
        }
        let is_extra = |a: &CallArg| a.name.as_ref().is_some_and(|n| !names.contains(n));
        let (extra, mut new): (Vec<CallArg>, Vec<CallArg>) = args.iter().cloned().partition(is_extra);
        let Some(span) = extra.first().map(|a| a.span) else { return Ok(None) };
        // The dict is made after the other arguments.
        let first = args.iter().position(is_extra).unwrap_or(0);
        let has_call = |a: &CallArg| super::operators::has_call(&a.value);
        if args[first..].iter().any(|a| !is_extra(a) && has_call(a)) && extra.iter().any(has_call) {
            self.diags.push(
                Diagnostic::new(format!("this argument for `**{}` is too early", rest), span)
                    .with_help("put the arguments that aren't parameters last"),
            );
            return Err(());
        }
        // The names in front of and after each `**values`, which it can't have again.
        let given: Vec<String> = extra.iter().filter(|a| !is_star(a)).filter_map(|a| a.name.clone()).collect();
        let stars = extra.iter().filter(|a| is_star(a)).count();
        if stars > 1 {
            self.diags.push(
                Diagnostic::new("only one argument can have a `**`", span)
                    .with_help("merge the dicts first: `{**a, **b}`"),
            );
            return Err(());
        }
        let mut parts: Vec<Expr> = Vec::new();
        let mut is_open = false;
        for a in extra {
            let name = a.name.unwrap_or_default();
            if name == NAMED_STAR {
                let ty = self.check_expr(&a.value, None, false);
                let ty = self.store.deep_resolve(&ty);
                let key_is_str = |k: &Type| matches!(k, Type::Str | Type::Var(_));
                if !matches!(&ty, Type::Dict(k, _) if key_is_str(k)) {
                    if ty != Type::Unknown {
                        let message = format!("`**` needs a `dict[str, ...]` here, not `{}`", ty.display());
                        self.diags.push(Diagnostic::new(message, a.value.span));
                    }
                    return Err(());
                }
                is_open = false;
                if names.is_empty() && given.is_empty() {
                    // The function gets a dict of its own.
                    let empty = self.new_expr(ExprKind::Dict(Vec::new()), a.span);
                    parts.push(self.hidden_call(MERGE, vec![empty, a.value]));
                    continue;
                }
                let texts = names.iter().chain(&given).cloned().map(ExprKind::Str).collect::<Vec<_>>();
                let texts = texts.into_iter().map(|t| self.new_expr(t, a.span)).collect();
                let texts = self.new_expr(ExprKind::List(texts), a.span);
                let function = self.new_expr(ExprKind::Str(function.clone()), a.span);
                parts.push(self.hidden_call(NO_NAMES, vec![a.value, texts, function]));
                continue;
            }
            if !is_open {
                parts.push(self.new_expr(ExprKind::Dict(Vec::new()), a.span));
                is_open = true;
            }
            let key = self.new_expr(ExprKind::Str(name), a.span);
            if let Some(Expr { kind: ExprKind::Dict(entries), span, .. }) = parts.last_mut() {
                *span = span.merge(a.span);
                entries.push((key, a.value));
            }
        }
        let value = parts.into_iter().reduce(|all, part| self.hidden_call(MERGE, vec![all, part]));
        let Some(value) = value else { return Ok(None) };
        self.named_rest.insert(value.id);
        new.push(CallArg { name: Some(rest), span, value });
        Ok(Some(new))
    }

    /// Makes a tuple of the items of `value` if it is a list or the like, for `a, b = value`.
    /// Gives the type of what there is to unpack.
    pub(super) fn unpack_value(&mut self, target: &Expr, value: &Expr, ty: Type) -> Type {
        let ExprKind::Tuple(targets) = &target.kind else { return ty };
        let count = targets.len();
        if let (ExprKind::Tuple(values), Type::Tuple(types)) = (&value.kind, &ty) {
            if values.len() == count {
                let parts = targets.iter().zip(values).zip(types);
                return Type::Tuple(parts.map(|((t, v), ty)| self.unpack_value(t, v, ty.clone())).collect());
            }
        }
        let is_object = self.has_items(&ty);
        if let Some(values) = self.values_of_row(value, &ty) {
            let span = value.span;
            let count = self.new_expr(ExprKind::Int(count as i64), span);
            let call = self.hidden_call(UNPACK, vec![values, count]);
            let ty = self.check_expr(&call, None, false);
            self.typed.operator_calls.insert(value.id, call);
            return ty;
        }
        let is_tuple = matches!(self.store.deep_resolve(&ty), Type::Items(_));
        let is_any = self.is_any(&ty);
        let ty = self.as_iterable(value, ty);
        let found = self.store.deep_resolve(&ty);
        let is_list = matches!(found, Type::List(_));
        if !is_list && !is_object && !can_unpack(&found) {
            return ty;
        }
        let copy = self.copy_expr(value);
        let list = if is_tuple { self.items_inside(copy) } else if is_any { self.any_call("items", vec![copy], value.span) } else if is_list { copy } else { self.list_from(copy, |_, x| x) };
        let count = self.new_expr(ExprKind::Int(count as i64), value.span);
        let call = self.hidden_call(UNPACK, vec![list, count]);
        let ty = self.check_expr(&call, None, false);
        self.typed.operator_calls.insert(value.id, call);
        ty
    }

    /// Is it an object with an `__iter__`?
    fn has_items(&self, ty: &Type) -> bool {
        self.has_special(&self.store.deep_resolve(ty), "__iter__")
    }

    /// Does `for` give one of its variables, which has a type like `int | str` or `int | None`
    /// already, a value of one of these types?
    fn widens(&self, target: &ForTarget, item: &Type) -> bool {
        let is_wider = |name: &str, ty: &Type| {
            let known = self.lookup_declared(name).map(|t| self.store.deep_resolve(&t));
            known.is_some_and(|known| known != *ty && matches!(known, Type::Optional(_) | Type::Union(_)))
        };
        match (target, item) {
            (ForTarget::Name(n, ..), ty) => is_wider(n, ty),
            (ForTarget::Tuple(names), Type::Tuple(types)) => names.iter().zip(types).any(|((n, ..), ty)| is_wider(n, ty)),
            _ => false,
        }
    }

    /// `for a, b in rows` with a list of lists: a loop that starts with `a, b = item`.
    pub(super) fn unpacking_loop(&mut self, stmt: &Stmt, items: &Type) -> Option<Stmt> {
        let StmtKind::For { target, iter, body } = &stmt.kind else { return None };
        let item = self.store.deep_resolve(items).iter_item_type()?;
        let item = self.store.deep_resolve(&item);
        let has_items = matches!(item, Type::List(_)) || can_unpack(&item) || self.is_row(&item) || self.has_items(&item);
        if !(has_items && matches!(target, ForTarget::Tuple(_))) && !self.widens(target, &item) {
            return None;
        }
        let id = self.synthetic_id();
        let name = format!("{}{}", crate::parser::CHAIN_NAME, id.0);
        let variable = |(n, id, span): &(String, NodeId, Span)| Expr { id: *id, kind: ExprKind::Name(n.clone()), span: *span };
        let target = match target {
            ForTarget::Tuple(names) => {
                let names = names.iter().map(variable).collect();
                self.new_expr(ExprKind::Tuple(names), iter.span)
            }
            ForTarget::Name(n, id, span) => variable(&(n.clone(), *id, *span)),
        };
        let value = self.new_expr(ExprKind::Name(name.clone()), iter.span);
        let kind = StmtKind::Assign { target, ann: None, value };
        let mut all = vec![Stmt { id: self.synthetic_id(), kind, span: iter.span }];
        all.extend(body.iter().cloned());
        let kind = StmtKind::For { target: ForTarget::Name(name, id, iter.span), iter: iter.clone(), body: all };
        Some(Stmt { id: self.synthetic_id(), kind, span: stmt.span })
    }

    /// The same for each item of `iter`, for `for a, b in iter` in a comprehension.
    pub(super) fn unpack_items(&mut self, iter: &Expr, ty: Type, target: &ForTarget) -> Type {
        let ForTarget::Tuple(names) = target else { return ty };
        let found = self.store.deep_resolve(&ty);
        let Some(item) = found.iter_item_type().map(|t| self.store.deep_resolve(&t)) else { return ty };
        let is_list = matches!(item, Type::List(_));
        let is_row = self.is_row(&item);
        let is_tuple = matches!(item, Type::Items(_));
        let is_any = item == Type::Any;
        if !is_list && !can_unpack(&item) && !is_row && !self.has_items(&item) {
            return ty;
        }
        let copy = self.copy_expr(iter);
        let count = names.len() as i64;
        let items = self.list_from(copy, |c, x| {
            let list = match () {
                _ if is_row => c.new_expr(ExprKind::Attr { value: Box::new(x), name: "values".to_string() }, iter.span),
                _ if is_list => x,
                _ if is_tuple => c.items_inside(x),
                _ if is_any => c.any_call("items", vec![x], iter.span),
                _ => c.list_from(x, |_, x| x),
            };
            let count = c.new_expr(ExprKind::Int(count), list.span);
            c.hidden_call(UNPACK, vec![list, count])
        });
        let ty = self.check_expr(&items, None, false);
        self.typed.operator_calls.insert(iter.id, items);
        ty
    }

    pub(super) fn hidden_call(&mut self, name: &str, args: Vec<Expr>) -> Expr {
        let span = args[0].span.merge(args[args.len() - 1].span);
        let callee = Box::new(self.new_expr(ExprKind::Name(name.to_string()), span));
        let args = args.into_iter().map(|value| CallArg { name: None, span: value.span, value }).collect();
        self.new_expr(ExprKind::Call { callee, args }, span)
    }

    pub(super) fn check_star_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        if let Some(ty) = self.check_python_star(call_id, callee, args, span) {
            return ty;
        }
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
            let ty = self.as_item_list(values, &ty).unwrap_or(ty);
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
