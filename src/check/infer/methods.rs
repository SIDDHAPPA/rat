//! Uses the methods that a class defines for indexing, `in`, loops, conditions and calls.

use super::operators::has_call;
use super::*;
use crate::check::hashable::HASHABLE;
use crate::iterators::{until_stop, REST_ITEMS};
use crate::parser::{CHAIN_NAME, FOLD, FORMAT};

/// Classes of the bundled `collections` with a dict inside. What they don't define themselves,
/// they do like that dict.
const DEQUE: &str = "collections__deque";
/// The field of a `deque` with its two lists of items.
pub const DEQUE_SIDES: &str = "rat_sides";
const DICT_LIKE: &[&str] = &["collections__defaultdict", "collections__Counter"];
const COUNTER: &str = "collections__Counter";
/// Makes sure that there is a value for a key, and gives back the object.
const SLOT: &str = "slot";

impl Checker<'_> {
    /// Checks `new` and puts it where `old` was.
    pub(super) fn put_instead(&mut self, old: NodeId, new: Expr) -> Type {
        let ty = self.check_expr(&new, None, false);
        self.typed.operator_calls.insert(old, new);
        self.store.deep_resolve(&ty)
    }

    pub(super) fn method_call(&mut self, object: Expr, method: &str, args: Vec<Expr>, span: Span) -> Expr {
        let kind = ExprKind::Attr { value: Box::new(object), name: method.to_string() };
        let callee = Box::new(self.new_expr(kind, span));
        let args = args.into_iter().map(|value| CallArg { name: None, span: value.span, value }).collect();
        self.new_expr(ExprKind::Call { callee, args }, span)
    }

    pub(super) fn is_key(&self, ty: &Type) -> bool {
        ty.is_valid_dict_key(&|t| match t {
            Type::Param(p) => self.cur_type_param_bounds.get(p).is_some_and(|b| b == HASHABLE),
            _ => self.typed.is_hashable(t),
        })
    }

    /// Reports a change to `object.name` if the class of `object` is frozen.
    pub(super) fn check_frozen(&mut self, target: &Expr) {
        let ExprKind::Attr { value, name } = &target.kind else { return };
        if !self.typed.classes.values().any(|c| c.is_frozen) {
            return;
        }
        let errors = self.diags.len();
        let ty = self.check_expr(value, None, false);
        self.diags.truncate(errors);
        let Type::Class(c) = self.store.deep_resolve(&ty) else { return };
        let is_init = self.cur_fn_key.as_ref().is_some_and(|k| k.ends_with("::__init__"));
        if self.typed.classes.get(&c).is_some_and(|c| c.is_frozen) && !is_init {
            let text = format!("`{}` can't be changed, as `{}` is frozen", name, c);
            self.diags.push(
                Diagnostic::new(text, target.span)
                    .with_help("make a new object, or leave out `frozen=True`"),
            );
        }
    }

    /// The type of the enum `name` where a value is expected: the list of its members.
    pub(super) fn enum_members(&mut self, e: &Expr) -> Option<Type> {
        let ExprKind::Name(name) = &e.kind else { return None };
        if self.lookup_declared(name).is_some() {
            return None;
        }
        let info = self.typed.enums.get(name)?;
        if !info.type_params.is_empty() || info.variants.iter().any(|v| !v.fields.is_empty()) {
            return None;
        }
        let names: Vec<String> = info.variants.iter().map(|v| v.name.clone()).collect();
        let items = names
            .into_iter()
            .map(|variant| {
                let value = Box::new(self.new_expr(ExprKind::Name(name.clone()), e.span));
                self.new_expr(ExprKind::Attr { value, name: variant }, e.span)
            })
            .collect();
        let list = self.new_expr(ExprKind::List(items), e.span);
        Some(self.put_instead(e.id, list))
    }

    /// Checks `C.RED.value`, `C(1)` and `C["RED"]`, which are calls of `function`.
    pub(super) fn check_enum_function(&mut self, id: NodeId, function: Option<String>, value: &Expr) -> Option<Type> {
        let function = function.filter(|f| self.typed.func_sigs.contains_key(f))?;
        let value = self.copy_expr(value);
        let call = self.hidden_call(&function, vec![value]);
        Some(self.put_instead(id, call))
    }

    /// The enum that `e` is the name of.
    pub(super) fn enum_name<'e>(&self, e: &'e Expr) -> Option<&'e str> {
        match &e.kind {
            ExprKind::Name(n) if self.lookup_declared(n).is_none() && self.typed.enums.contains_key(n) => Some(n),
            _ => None,
        }
    }

    /// Like `defines_method`, also for methods that have become functions.
    pub(super) fn has_special(&self, ty: &Type, method: &str) -> bool {
        self.defines_method(ty, method)
            || matches!(ty, Type::Class(c) | Type::GenericClass(c, _)
                if self.typed.func_sigs.contains_key(&crate::lift::method_fn(c, method)))
    }

    fn is_dict_like(&self, ty: &Type) -> bool {
        matches!(ty, Type::GenericClass(c, _) if DICT_LIKE.contains(&c.as_str()))
    }

    /// `object.data`
    fn inner_dict(&mut self, object: Expr) -> Expr {
        let span = object.span;
        self.new_expr(ExprKind::Attr { value: Box::new(object), name: "data".to_string() }, span)
    }

    /// Gives the dict inside `value` where a dict is wanted.
    pub(super) fn as_dict(&mut self, value: &Expr, want: &Type, got: &Type) -> Option<Type> {
        let got = self.store.deep_resolve(got);
        if !self.is_dict_like(&got) || !matches!(self.store.deep_resolve(want), Type::Dict(..)) {
            return None;
        }
        let copy = self.copy_expr(value);
        let data = self.inner_dict(copy);
        Some(self.put_instead(value.id, data))
    }

    /// `value` as something that a loop can go over, if its class says how.
    pub(super) fn as_iterable(&mut self, value: &Expr, ty: Type) -> Type {
        let found = self.store.deep_resolve(&ty);
        let copy = if self.has_special(&found, "__iter__") {
            let copy = self.copy_expr(value);
            let items = self.method_call(copy, "__iter__", Vec::new(), value.span);
            let ty = self.check_expr(&items, None, false);
            let ty = self.store.deep_resolve(&ty);
            match self.has_special(&ty, "__next__") {
                true => {
                    let again = self.copy_expr(&items);
                    self.method_call(again, REST_ITEMS, Vec::new(), value.span)
                }
                false => items,
            }
        } else if self.is_dict_like(&found) {
            let copy = self.copy_expr(value);
            self.inner_dict(copy)
        } else if let Some(items) = self.as_item_list(value, &found) {
            return items;
        } else if let Some(items) = self.check_any_items(value, &found) {
            return items;
        } else {
            return ty;
        };
        self.put_instead(value.id, copy)
    }

    /// Checks `for x in object` if `object` has a `__next__`, or its `__iter__` gives such an object:
    ///
    /// ```python
    /// it = object.__iter__()
    /// while True:
    ///     try:
    ///         x = it.__next__()
    ///     except StopIteration:
    ///         break
    /// ```
    pub(super) fn check_iterator_loop(&mut self, stmt: &Stmt, ty: &Type) -> bool {
        let StmtKind::For { target, iter, body } = &stmt.kind else { return false };
        let ty = self.store.deep_resolve(ty);
        let (Type::Class(class) | Type::GenericClass(class, _)) = &ty else { return false };
        if !self.has_special(&ty, "__iter__") {
            return false;
        }
        let span = iter.span;
        let mut before = Vec::new();
        let mut store = |c: &mut Self, value: Expr| {
            let name = format!("{}{}", CHAIN_NAME, c.synthetic_id().0);
            let target = c.new_expr(ExprKind::Name(name.clone()), span);
            let kind = StmtKind::Assign { target, ann: None, value };
            let s = Stmt { id: c.synthetic_id(), kind, span };
            c.check_stmt(&s);
            before.push(s);
            c.new_expr(ExprKind::Name(name), span)
        };
        let object = match root_name(iter) {
            Some(_) => self.copy_expr(iter),
            None => {
                let copy = self.copy_expr(iter);
                store(self, copy)
            }
        };
        let gives_itself =
            self.fn_defs.get(&format!("{}::__iter__", class)).is_some_and(|f| crate::check::calls::only_returns_self(f));
        let copy = self.copy_expr(&object);
        let start = self.method_call(copy, "__iter__", Vec::new(), span);
        let items = self.check_expr(&start, None, false);
        let items = self.store.deep_resolve(&items);
        if !self.has_special(&items, "__next__") {
            return false;
        }
        let object = match gives_itself {
            true => {
                before.push(Stmt { id: self.synthetic_id(), kind: StmtKind::Expr(start), span });
                object
            }
            false => {
                let start = self.copy_expr(&start);
                let name = format!("{}{}", CHAIN_NAME, self.synthetic_id().0);
                let target = self.new_expr(ExprKind::Name(name.clone()), span);
                let kind = StmtKind::Assign { target, ann: None, value: start };
                let s = Stmt { id: self.synthetic_id(), kind, span };
                self.check_stmt(&s);
                before.push(s);
                self.new_expr(ExprKind::Name(name), span)
            }
        };
        let value = self.method_call(object, "__next__", Vec::new(), span);
        let target = match target {
            ForTarget::Name(n, id, span) => Expr { id: *id, kind: ExprKind::Name(n.clone()), span: *span },
            ForTarget::Tuple(names) => {
                let name = |(n, id, span): &(String, NodeId, Span)| Expr { id: *id, kind: ExprKind::Name(n.clone()), span: *span };
                let names = names.iter().map(name).collect();
                self.new_expr(ExprKind::Tuple(names), span)
            }
        };
        let step = Stmt { id: self.synthetic_id(), kind: StmtKind::Assign { target, ann: None, value }, span };
        let stop = Stmt { id: self.synthetic_id(), kind: StmtKind::Break, span };
        let mut all = vec![Stmt { id: self.synthetic_id(), kind: until_stop(vec![step], vec![stop], span), span }];
        all.extend(body.iter().cloned());
        let cond = self.new_expr(ExprKind::Bool(true), span);
        let new = Stmt { id: self.synthetic_id(), kind: StmtKind::While { cond, body: all }, span: stmt.span };
        self.check_stmt(&new);
        self.typed.stmts_before.insert(stmt.id, before);
        self.typed.operator_stmts.insert(stmt.id, new);
        true
    }

    /// Checks an argument of a function of a bundled module, which takes anything with items.
    pub(super) fn as_wanted(&mut self, value: &Expr, want: &Type, got: Type) -> Type {
        let (want, got) = (self.store.deep_resolve(want), self.store.deep_resolve(&got));
        let want = match want {
            Type::Optional(t) => *t,
            t => t,
        };
        let is_generator = matches!(value.kind, ExprKind::Generator { .. });
        let function = match (&want, &got) {
            (Type::List(_), _) if is_generator => "list",
            (Type::Gen(_), _) if is_generator => "iter",
            (Type::List(_), Type::List(_)) | (Type::Gen(_), Type::Gen(_)) => return got,
            (Type::List(_), _) => "list",
            (Type::Gen(_), _) => "iter",
            _ => return got,
        };
        let is_object = self.has_special(&got, "__iter__") || self.is_dict_like(&got);
        if !is_generator && !is_object && got.iter_item_type().is_none() {
            return got;
        }
        let copy = self.copy_expr(value);
        let call = self.hidden_call(function, vec![copy]);
        self.put_instead(value.id, call)
    }

    /// The place of `value[index]` in the dict inside, which has a value for `index` after that.
    fn slot(&mut self, value: &Expr, index: &Expr) -> Expr {
        let object = self.copy_expr(value);
        let span = value.span.merge(index.span);
        let (first, again) = (self.copy_expr(index), self.copy_expr(index));
        let ready = self.method_call(object, SLOT, vec![first], span);
        let data = self.inner_dict(ready);
        self.new_expr(ExprKind::Index { value: Box::new(data), index: Box::new(again) }, span)
    }

    /// Checks `value[index]` if the class of `value` defines it.
    pub(super) fn check_subscript(&mut self, expr: &Expr, value: &Expr, index: &Expr, ty: &Type) -> Option<Type> {
        let is_deque = matches!(ty, Type::GenericClass(c, items) if c == DEQUE && items.iter().any(|t| t.is_mutable_value()));
        let mut is_simple = true;
        index.walk(&mut |e| match &e.kind {
            ExprKind::Call { callee, .. } => is_simple &= matches!(&callee.kind, ExprKind::Name(n) if n == "len"),
            ExprKind::Await(_) => is_simple = false,
            _ => {}
        });
        let new = if is_deque && is_simple {
            // The place itself, so that `d[0].append(x)` changes the item.
            let span = expr.span;
            let mut part = |method: &str| {
                let (object, index) = (self.copy_expr(value), self.copy_expr(index));
                self.method_call(object, method, vec![index], span)
            };
            let (side, offset) = (part("side"), part("offset"));
            let object = self.copy_expr(value);
            let sides = self.new_expr(ExprKind::Attr { value: Box::new(object), name: DEQUE_SIDES.to_string() }, span);
            let items = self.new_expr(ExprKind::Index { value: Box::new(sides), index: Box::new(side) }, span);
            self.new_expr(ExprKind::Index { value: Box::new(items), index: Box::new(offset) }, span)
        } else if self.has_special(ty, "__getitem__") {
            let (object, index) = (self.copy_expr(value), self.copy_expr(index));
            self.method_call(object, "__getitem__", vec![index], expr.span)
        } else if self.is_dict_like(ty) {
            if has_call(index) {
                // Runs the call once.
                let (object, index) = (self.copy_expr(value), self.copy_expr(index));
                self.method_call(object, "fetch", vec![index], expr.span)
            } else {
                self.slot(value, index)
            }
        } else {
            return None;
        };
        Some(self.put_instead(expr.id, new))
    }

    /// In `d[f(x)].append(y)`, stores `f(x)` in a variable before the statement, as `d` needs it
    /// twice.
    pub(super) fn store_keys(&mut self, stmt: &Stmt) -> bool {
        if !DICT_LIKE.iter().any(|c| self.typed.classes.contains_key(*c)) && !has_setdefault(stmt) {
            return false;
        }
        let mut new = stmt.clone();
        let first = match &mut new.kind {
            StmtKind::Assign { target, value, .. } if matches!(target.kind, ExprKind::Name(_)) => value,
            StmtKind::Assign { target, value, .. } if !has_call(value) => target,
            StmtKind::AugAssign { target, .. } => target,
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => e,
            _ => return false,
        };
        let mut before = Vec::new();
        self.store_keys_in(first, false, &mut before);
        if before.is_empty() {
            return false;
        }
        for s in &before {
            self.check_stmt(s);
        }
        new.id = self.synthetic_id();
        self.check_stmt(&new);
        self.typed.stmts_before.insert(stmt.id, before);
        self.typed.operator_stmts.insert(stmt.id, new);
        true
    }

    /// `is_part`: is more done with `e` than reading it?
    fn store_keys_in(&mut self, e: &mut Expr, is_part: bool, before: &mut Vec<Stmt>) {
        if let Some(item) = self.store_default(e, is_part, before) {
            *e = item;
            return;
        }
        match &mut e.kind {
            ExprKind::Attr { value, .. } => self.store_keys_in(value, true, before),
            ExprKind::Call { callee, .. } if matches!(callee.kind, ExprKind::Attr { .. }) => {
                self.store_keys_in(callee, true, before);
            }
            ExprKind::Index { value, index } => {
                self.store_keys_in(value, true, before);
                if !has_call(index) || !before.is_empty() && !is_part {
                    return;
                }
                let errors = self.diags.len();
                let ty = self.check_expr(value, None, false);
                self.diags.truncate(errors);
                let ty = self.store.deep_resolve(&ty);
                if !self.is_dict_like(&ty) {
                    return;
                }
                let name = format!("{}{}", CHAIN_NAME, self.synthetic_id().0);
                let read = self.new_expr(ExprKind::Name(name.clone()), index.span);
                let target = self.new_expr(ExprKind::Name(name), index.span);
                let span = index.span;
                let value = std::mem::replace(index.as_mut(), read);
                let kind = StmtKind::Assign { target, ann: None, value };
                before.push(Stmt { id: self.synthetic_id(), kind, span });
            }
            _ => {}
        }
    }

    /// Puts `if k not in d: d[k] = v` before a statement with `d.setdefault(k, v)`, and gives `d[k]`.
    fn store_default(&mut self, e: &Expr, is_part: bool, before: &mut Vec<Stmt>) -> Option<Expr> {
        let ExprKind::Call { callee, args } = &e.kind else { return None };
        let ExprKind::Attr { value: object, name } = &callee.kind else { return None };
        let [CallArg { name: None, value: key, .. }, CallArg { name: None, value: default, .. }] = args.as_slice() else {
            return None;
        };
        if name != "setdefault" || !is_part && !matches!(default.kind, ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Call { .. }) {
            return None;
        }
        let mut object = self.copy_expr(object);
        self.store_keys_in(&mut object, true, before);
        if has_call(&object) || has_call(default) && !before.is_empty() && has_call(key) {
            return None;
        }
        let span = e.span;
        let mut key = self.copy_expr(key);
        if !matches!(key.kind, ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::Str(_)) {
            let name = format!("{}{}", CHAIN_NAME, self.synthetic_id().0);
            let target = self.new_expr(ExprKind::Name(name.clone()), span);
            before.push(Stmt { id: self.synthetic_id(), kind: StmtKind::Assign { target, ann: None, value: key }, span });
            key = self.new_expr(ExprKind::Name(name), span);
        }
        let item = |this: &mut Self| {
            let (value, index) = (Box::new(this.copy_expr(&object)), Box::new(this.copy_expr(&key)));
            this.new_expr(ExprKind::Index { value, index }, span)
        };
        let (left, right) = (Box::new(self.copy_expr(&key)), self.copy_expr(&object));
        let is_new = self.new_expr(ExprKind::Compare { left, ops: vec![(CmpOp::NotIn, right)] }, span);
        let kind = StmtKind::Assign { target: item(self), ann: None, value: self.copy_expr(default) };
        let store = Stmt { id: self.synthetic_id(), kind, span };
        let kind = StmtKind::If { branches: vec![(is_new, vec![store])], else_body: None };
        before.push(Stmt { id: self.synthetic_id(), kind, span });
        Some(item(self))
    }

    /// Checks methods of sets and dicts whose arguments have to become a set or dict first.
    pub(super) fn check_with_items(&mut self, id: NodeId, (object, ty): (&Expr, &Type), method: &str, args: &[CallArg], span: Span) -> Option<Type> {
        let given = |this: &mut Self, a: &CallArg| {
            let errors = this.diags.len();
            let t = this.check_expr(&a.value, None, false);
            this.diags.truncate(errors);
            this.store.deep_resolve(&t)
        };
        let new = match ty {
            Type::Dict(..) if method == "update" => {
                let named: Vec<(Expr, Expr)> = args
                    .iter()
                    .filter_map(|a| {
                        let key = self.new_expr(ExprKind::Str(a.name.clone()?), a.span);
                        Some((key, self.copy_expr(&a.value)))
                    })
                    .collect();
                let first = args.iter().find(|a| a.name.is_none());
                if args.len() - named.len() > 1 {
                    return None;
                }
                if named.is_empty() {
                    let first = first?;
                    if !matches!(given(self, first), Type::List(_) | Type::Gen(_) | Type::DictItems(..)) {
                        return None;
                    }
                    let items = self.copy_expr(&first.value);
                    self.hidden_call("dict", vec![items])
                } else {
                    let names = self.new_expr(ExprKind::Dict(named), span);
                    match first {
                        Some(first) => {
                            let first = self.copy_expr(&first.value);
                            self.hidden_call(crate::parser::MERGE, vec![first, names])
                        }
                        None => names,
                    }
                }
            }
            Type::Set(_) if SET_WITH_ITEMS.contains(&method) && args.iter().all(|a| a.name.is_none()) => {
                if args.is_empty() {
                    return None;
                }
                let mut is_changed = args.len() > 1;
                let mut sets = Vec::new();
                for a in args {
                    let t = given(self, a);
                    let value = self.copy_expr(&a.value);
                    if matches!(t, Type::Set(_) | Type::Unknown | Type::Var(_)) || t.iter_item_type().is_none() && !matches!(t, Type::Tuple(_)) {
                        sets.push(value);
                    } else {
                        is_changed = true;
                        sets.push(self.hidden_call("set", vec![value]));
                    }
                }
                if !is_changed {
                    return None;
                }
                let join = if method.starts_with("intersection") { "intersection" } else { "union" };
                let first = sets.remove(0);
                sets.into_iter().fold(first, |all, s| self.method_call(all, join, vec![s], span))
            }
            _ => return None,
        };
        let object = self.copy_expr(object);
        let call = self.method_call(object, method, vec![new], span);
        Some(self.put_instead(id, call))
    }

    /// Checks `dict.fromkeys(keys, value)`.
    pub(super) fn check_fromkeys(&mut self, id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        let ExprKind::Attr { value, name } = &callee.kind else { return None };
        if name != "fromkeys" || !matches!(&value.kind, ExprKind::Name(n) if n == "dict" && self.lookup_declared(n).is_none()) {
            return None;
        }
        let (keys, value) = match args {
            [keys] => (keys, None),
            [keys, value] => (keys, Some(&value.value)),
            _ => return None,
        };
        let name = format!("{}{}", CHAIN_NAME, self.synthetic_id().0);
        let key = self.new_expr(ExprKind::Name(name.clone()), span);
        let value = match value {
            Some(v) => self.copy_expr(v),
            None => self.new_expr(ExprKind::None, span),
        };
        let iter = Box::new(self.copy_expr(&keys.value));
        let elt = Box::new(self.new_expr(ExprKind::Tuple(vec![key, value]), span));
        let kind = ExprKind::DictComp { elt, target: ForTarget::Name(name, self.synthetic_id(), span), iter, cond: None };
        let new = self.new_expr(kind, span);
        Some(self.put_instead(id, new))
    }

    /// The object, if `target` is one of its items and its class defines how to set them.
    fn subscript_target<'e>(&mut self, target: &'e Expr) -> Option<(&'e Expr, &'e Expr, Type)> {
        let ExprKind::Index { value, index } = &target.kind else { return None };
        let errors = self.diags.len();
        let ty = self.check_expr(value, None, false);
        self.diags.truncate(errors);
        let ty = self.store.deep_resolve(&ty);
        let is_object = matches!(ty, Type::Class(_) | Type::GenericClass(..) | Type::Enum(..) | Type::Protocol(_));
        is_object.then_some((value, index, ty))
    }

    pub(super) fn put_stmt(&mut self, stmt: &Stmt, kind: StmtKind) {
        let new = Stmt { id: self.synthetic_id(), kind, span: stmt.span };
        self.check_stmt(&new);
        self.typed.operator_stmts.insert(stmt.id, new);
    }

    /// Checks `object[index] = new`.
    pub(super) fn check_subscript_assign(&mut self, stmt: &Stmt, target: &Expr, new: &Expr) -> bool {
        let Some((value, index, ty)) = self.subscript_target(target) else { return false };
        let kind = if self.has_special(&ty, "__setitem__") {
            if has_call(new) && (has_call(index) || has_call(value)) {
                self.diags.push(
                    Diagnostic::new("this target can't contain a call", target.span)
                        .with_help("store the result of the call in a variable first"),
                );
                return true;
            }
            let args = vec![self.copy_expr(index), self.copy_expr(new)];
            let object = self.copy_expr(value);
            StmtKind::Expr(self.method_call(object, "__setitem__", args, stmt.span))
        } else if self.is_dict_like(&ty) {
            let object = self.copy_expr(value);
            let data = Box::new(self.inner_dict(object));
            let index = Box::new(self.copy_expr(index));
            let target = self.new_expr(ExprKind::Index { value: data, index }, target.span);
            StmtKind::Assign { target, ann: None, value: self.copy_expr(new) }
        } else {
            return false;
        };
        self.put_stmt(stmt, kind);
        true
    }

    /// Checks `object[index] op= new`.
    pub(super) fn check_subscript_change(&mut self, stmt: &Stmt, target: &Expr, op: AugOp, new: &Expr) -> bool {
        let Some((value, index, ty)) = self.subscript_target(target) else { return false };
        if self.is_dict_like(&ty) {
            let target = self.slot(value, index);
            let value = self.copy_expr(new);
            self.put_stmt(stmt, StmtKind::AugAssign { target, op, value });
            return true;
        }
        if !self.has_special(&ty, "__getitem__") || !self.has_special(&ty, "__setitem__") {
            return false;
        }
        if has_call(target) {
            self.diags.push(
                Diagnostic::new("this target can't contain a call", target.span)
                    .with_help("store the result of the call in a variable first"),
            );
            return true;
        }
        let (left, right) = (Box::new(self.copy_expr(target)), Box::new(self.copy_expr(new)));
        let value = self.new_expr(ExprKind::Binary { op: op.binary(), left, right }, stmt.span);
        let target = self.copy_expr(target);
        self.put_stmt(stmt, StmtKind::Assign { target, ann: None, value });
        true
    }

    /// Checks `del object[index]`.
    pub(super) fn check_subscript_delete(&mut self, stmt: &Stmt, targets: &[Expr]) -> bool {
        let [target] = targets else { return false };
        let Some((value, index, ty)) = self.subscript_target(target) else { return false };
        let kind = if self.has_special(&ty, "__delitem__") {
            let (object, index) = (self.copy_expr(value), self.copy_expr(index));
            StmtKind::Expr(self.method_call(object, "__delitem__", vec![index], stmt.span))
        } else if self.is_dict_like(&ty) {
            let object = self.copy_expr(value);
            let data = Box::new(self.inner_dict(object));
            let index = Box::new(self.copy_expr(index));
            StmtKind::Delete(vec![self.new_expr(ExprKind::Index { value: data, index }, target.span)])
        } else {
            return false;
        };
        self.put_stmt(stmt, kind);
        true
    }

    /// Checks `left is right` for enum members and `bool`s, where it means `==`.
    pub(super) fn check_same(&mut self, e: &Expr, left: &Expr, op: CmpOp, right: &Expr) -> Option<Type> {
        let op = match op {
            CmpOp::Is => CmpOp::Eq,
            CmpOp::IsNot => CmpOp::NotEq,
            _ => return None,
        };
        if right.kind == ExprKind::None {
            return None;
        }
        let tys = [left, right].map(|e| {
            let ty = self.check_expr(e, None, false);
            self.store.deep_resolve(&ty).not_none().clone()
        });
        let is_value = |t: &Type| matches!(t, Type::Bool | Type::Unknown) || matches!(t, Type::Enum(..)) && self.typed.is_hashable(t);
        if matches!(tys[0], Type::Class(_) | Type::GenericClass(..)) && tys[0] == tys[1] {
            // Only works if the objects are shared, which isn't known yet.
            self.typed.same_objects.push((e.id, tys[0].clone(), e.span));
            return Some(Type::Bool);
        }
        if !tys.iter().all(is_value) || tys[0] != tys[1] && !tys.contains(&Type::Unknown) {
            self.diags.push(super::cant_compare_identity(e.span));
            return Some(Type::Bool);
        }
        let (left, right) = (Box::new(self.copy_expr(left)), self.copy_expr(right));
        let new = self.new_expr(ExprKind::Compare { left, ops: vec![(op, right)] }, e.span);
        Some(self.put_instead(e.id, new))
    }

    /// Checks `left in right` if the class of `right` defines it.
    pub(super) fn check_contains(&mut self, expr: &Expr, left: &Expr, op: CmpOp, right: &Expr) -> Option<Type> {
        if !matches!(op, CmpOp::In | CmpOp::NotIn) {
            return None;
        }
        let ty = self.check_expr(right, None, false);
        let ty = self.store.deep_resolve(&ty);
        let new = if self.has_special(&ty, "__contains__") {
            if has_call(left) && has_call(right) {
                self.diags.push(
                    Diagnostic::new("can't tell which side of `in` to run first", expr.span)
                        .with_help("store the left side in a variable first"),
                );
                return Some(Type::Bool);
            }
            let (object, item) = (self.copy_expr(right), self.copy_expr(left));
            self.method_call(object, "__contains__", vec![item], expr.span)
        } else if self.has_special(&ty, "__iter__") || self.is_dict_like(&ty) {
            let object = self.copy_expr(right);
            let items = if self.is_dict_like(&ty) {
                self.inner_dict(object)
            } else {
                let items = self.method_call(object, "__iter__", Vec::new(), right.span);
                self.hidden_call("list", vec![items])
            };
            let left = Box::new(self.copy_expr(left));
            let new = self.new_expr(ExprKind::Compare { left, ops: vec![(op, items)] }, expr.span);
            return Some(self.put_instead(expr.id, new));
        } else {
            return None;
        };
        let new = match op {
            CmpOp::In => new,
            _ => self.new_expr(ExprKind::Unary { op: UnaryOp::Not, expr: Box::new(new) }, expr.span),
        };
        Some(self.put_instead(expr.id, new))
    }

    /// The type of `value` as a condition, if its class has `__bool__` or `__len__`.
    pub(super) fn as_condition(&mut self, value: &Expr, ty: &Type) -> Option<Type> {
        let object = |c: &mut Self| c.copy_expr(value);
        let new = if matches!(ty, Type::Items(_)) {
            let object = object(self);
            let left = Box::new(self.hidden_call("len", vec![object]));
            let zero = self.new_expr(ExprKind::Int(0), value.span);
            self.new_expr(ExprKind::Compare { left, ops: vec![(CmpOp::NotEq, zero)] }, value.span)
        } else if *ty == Type::Any {
            self.any_condition(value)
        } else if self.has_special(ty, "__bool__") {
            let object = object(self);
            self.method_call(object, "__bool__", Vec::new(), value.span)
        } else if self.is_dict_like(ty) || self.has_special(ty, "__len__") {
            let object = object(self);
            let object = if self.is_dict_like(ty) { self.inner_dict(object) } else { object };
            let left = Box::new(self.hidden_call("len", vec![object]));
            let zero = self.new_expr(ExprKind::Int(0), value.span);
            self.new_expr(ExprKind::Compare { left, ops: vec![(CmpOp::NotEq, zero)] }, value.span)
        } else {
            return None;
        };
        Some(self.put_instead(value.id, new))
    }

    /// Checks `a or b` and `a and b` outside conditions if `a` isn't a `bool`: `a if a else b`.
    pub(super) fn check_either(&mut self, e: &Expr, op: BinOp, (left, right): (&Expr, &Expr), expected: Option<&Type>) -> Option<Type> {
        let errors = self.diags.len();
        let ty = self.check_expr(left, None, false);
        let ty = self.store.deep_resolve(&ty);
        self.diags.truncate(errors);
        if matches!(ty, Type::Bool | Type::Unknown | Type::Var(_)) {
            return None;
        }
        if self.has_python && ty == Type::Any {
            let args = vec![self.copy_expr(left), self.copy_expr(right)];
            let new = self.any_call(if op == BinOp::Or { "or" } else { "and" }, args, e.span);
            return Some(self.put_instead(e.id, new));
        }
        let either = |c: &mut Self, left: &Expr| {
            let (cond, again, right) = (c.copy_expr(left), c.copy_expr(left), c.copy_expr(right));
            let (then, other) = if op == BinOp::Or { (again, right) } else { (right, again) };
            let kind = ExprKind::IfElse { cond: Box::new(cond), then: Box::new(then), other: Box::new(other) };
            c.new_expr(kind, e.span)
        };
        // A second read of a property could be None again.
        let mut is_property = false;
        left.walk(&mut |e| is_property |= self.typed.property_reads.contains_key(&e.id));
        let is_read_once = has_call(left) || is_property && matches!(ty, Type::Optional(_));
        let new = if !is_read_once {
            either(self, left)
        } else if !has_call(right) {
            // Runs the call or the property once.
            let name = format!("{}{}", CHAIN_NAME, e.id.0);
            let value = self.new_expr(ExprKind::Name(name.clone()), left.span);
            let body = Box::new(either(self, &value));
            let ann = crate::fields::to_ann(&ty, left.span);
            let params = vec![Param { id: self.synthetic_id(), name, ann, default: None, span: left.span }];
            let callee = Box::new(self.new_expr(ExprKind::Lambda { params, body }, e.span));
            let value = self.copy_expr(left);
            let args = vec![CallArg { name: None, span: value.span, value }];
            self.new_expr(ExprKind::Call { callee, args }, e.span)
        } else {
            let word = if op == BinOp::Or { "or" } else { "and" };
            self.diags.push(
                Diagnostic::new(format!("this value is needed twice for `{}`", word), left.span)
                    .with_help("store it in a variable first"),
            );
            return Some(Type::Unknown);
        };
        let ty = self.check_expr(&new, expected, false);
        self.typed.operator_calls.insert(e.id, new);
        Some(ty)
    }

    /// Checks an f-string with a value whose class has `__format__`.
    pub(super) fn check_formats(&mut self, e: &Expr, parts: &[FStringPart]) -> Option<Type> {
        if !self.has_python && !self.typed.func_sigs.keys().any(|k| k.ends_with("__format__")) {
            return None;
        }
        let mut new = Vec::new();
        let mut is_changed = false;
        for p in parts {
            let FStringPart::Expr { expr, format_spec, .. } = p else {
                new.push(p.clone());
                continue;
            };
            let errors = self.diags.len();
            let ty = self.check_expr(expr, None, false);
            let ty = self.store.deep_resolve(&ty);
            self.diags.truncate(errors);
            if let Some(text) = self.python_format(expr, format_spec.as_deref().unwrap_or_default(), &ty) {
                is_changed = true;
                new.push(FStringPart::Expr { expr: Box::new(text), format_spec: None, spec_span: None });
                continue;
            }
            let value = self.copy_expr(expr);
            if !self.has_special(&ty, "__format__") {
                new.push(FStringPart::Expr { expr: Box::new(value), format_spec: format_spec.clone(), spec_span: None });
                continue;
            }
            is_changed = true;
            let spec = self.new_expr(ExprKind::Str(format_spec.clone().unwrap_or_default()), expr.span);
            let call = Box::new(self.method_call(value, "__format__", vec![spec], expr.span));
            new.push(FStringPart::Expr { expr: call, format_spec: None, spec_span: None });
        }
        if !is_changed {
            return None;
        }
        let new = self.new_expr(ExprKind::FString(new), e.span);
        Some(self.put_instead(e.id, new))
    }

    /// Checks `abs(x)` and others that call a method of the class of `x`.
    pub(super) fn check_special_function(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Option<Type> {
        let method = match name {
            "abs" => "__abs__",
            "int" => "__int__",
            "float" => "__float__",
            "round" => "__round__",
            FORMAT => "__format__",
            _ => return None,
        };
        let (first, rest) = args.split_first()?;
        if !self.typed.func_sigs.keys().any(|k| k.ends_with(method)) {
            return None;
        }
        let errors = self.diags.len();
        let ty = self.check_expr(&first.value, None, false);
        let ty = self.store.deep_resolve(&ty);
        self.diags.truncate(errors);
        if !self.has_special(&ty, method) {
            return None;
        }
        let object = self.copy_expr(&first.value);
        let mut rest: Vec<Expr> = rest.iter().map(|a| self.copy_expr(&a.value)).collect();
        if name == FORMAT && rest.is_empty() {
            rest.push(self.new_expr(ExprKind::Str(String::new()), span));
        }
        let call = self.method_call(object, method, rest, span);
        Some(self.put_instead(id, call))
    }

    /// Checks `sum(items, start)` of lists or objects.
    pub(super) fn check_sum_of(&mut self, id: NodeId, (items, item): (&CallArg, &Type), (start, ty): (&CallArg, &Type), span: Span) -> Type {
        let ty = match (ty, item) {
            // `sum(lists, [])`
            (Type::List(t), item) if self.store.deep_resolve(t).has_unresolved_var() => {
                let _ = self.compat(item, ty);
                item.clone()
            }
            _ => ty.clone(),
        };
        let name = |i: usize| format!("{}{}_{}", CHAIN_NAME, id.0, i);
        let part = |c: &mut Self, i| Box::new(c.new_expr(ExprKind::Name(name(i)), items.span));
        let (left, right) = (part(self, 0), part(self, 1));
        let body = Box::new(self.new_expr(ExprKind::Binary { op: BinOp::Add, left, right }, items.span));
        let params = (0..2).map(|i| Param { id: self.synthetic_id(), name: name(i), ann: None, default: None, span }).collect();
        let add = self.new_expr(ExprKind::Lambda { params, body }, span);
        let (mut items, start) = (self.copy_expr(&items.value), self.copy_expr(&start.value));
        if let ExprKind::Generator { elt, target, iter, cond } = items.kind {
            items.kind = ExprKind::ListComp { elt, target, iter, cond };
        }
        let new = self.hidden_call(FOLD, vec![add, items, start]);
        let got = self.check_expr(&new, Some(&ty), false);
        self.typed.operator_calls.insert(id, new);
        got
    }

    /// Reports a dict key or set item of type `ty`.
    pub(super) fn push_bad_key(&mut self, what: &str, ty: &Type, span: Span) {
        let message = format!("{} must be `int`, `str`, `bool`, or a tuple of keys, not `{}`", what, ty.display());
        let mut d = Diagnostic::new(message, span);
        d = match ty {
            Type::Class(c) if self.typed.class_bases.get(c).cloned().flatten().is_some()
                || self.typed.class_descendants.get(c).is_some_and(|d| !d.is_empty()) =>
            {
                d.with_help("a class with a base class or subclasses can't be a key")
            }
            Type::Class(_) => d.with_help("define `__eq__` and `__hash__` in the class, or make it a `@dataclass(frozen=True)` of such values"),
            Type::List(_) => d.with_help("use a tuple: `tuple(...)` of a known length, or join the items to a `str`"),
            Type::Float => d.with_help("round it to an `int`, or use its text: `str(x)`"),
            _ => d,
        };
        self.diags.push(d);
    }

    /// Checks `max(xs, default=0)`: `max(xs) if xs else 0`.
    pub(super) fn check_default(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Option<Type> {
        if !matches!(name, "min" | "max") {
            return None;
        }
        let at = args.iter().position(|a| a.name.as_deref() == Some("default"))?;
        let [first, ..] = args else { return None };
        if first.name.is_some() || args.iter().filter(|a| a.name.is_none()).count() != 1 {
            return None;
        }
        let errors = self.diags.len();
        let ty = self.check_expr(&first.value, None, false);
        let ty = self.store.deep_resolve(&ty);
        if self.diags.len() > errors {
            return Some(Type::Unknown);
        }
        let is_plain = matches!(first.value.kind, ExprKind::Name(_) | ExprKind::Attr { .. })
            && !has_call(&first.value)
            && matches!(ty, Type::List(_) | Type::Set(_) | Type::Dict(..) | Type::Str | Type::Bytes);
        let value_name = format!("{}{}", CHAIN_NAME, id.0);
        let items = |c: &mut Self| match is_plain {
            true => c.copy_expr(&first.value),
            false => c.new_expr(ExprKind::Name(value_name.clone()), first.value.span),
        };
        let mut rest = args.to_vec();
        let default = rest.remove(at).value;
        for a in &mut rest {
            a.value = self.copy_expr(&a.value);
        }
        rest[0].value = items(self);
        let callee = Box::new(self.new_expr(ExprKind::Name(name.to_string()), span));
        let then = Box::new(self.new_expr(ExprKind::Call { callee, args: rest }, span));
        let cond = Box::new(items(self));
        let other = Box::new(self.copy_expr(&default));
        let mut new = self.new_expr(ExprKind::IfElse { cond, then, other }, span);
        if !is_plain {
            let mut value = self.copy_expr(&first.value);
            if let ExprKind::Generator { elt, target, iter, cond } = value.kind {
                value.kind = ExprKind::ListComp { elt, target, iter, cond };
            } else if !matches!(ty, Type::List(_)) {
                value = self.hidden_call("list", vec![value]);
            }
            let mut got = self.check_expr(&value, None, false);
            if self.store.deep_resolve(&got).has_unresolved_var() {
                let item = self.check_expr(&default, None, false);
                let _ = self.compat(&got, &Type::List(Box::new(item)));
                got = self.store.deep_resolve(&got);
            }
            let ann = crate::fields::to_ann(&self.store.deep_resolve(&got), span);
            let params = vec![Param { id: self.synthetic_id(), name: value_name, ann, default: None, span }];
            let callee = Box::new(self.new_expr(ExprKind::Lambda { params, body: Box::new(new) }, span));
            new = self.new_expr(ExprKind::Call { callee, args: vec![CallArg { name: None, value, span }] }, span);
        }
        Some(self.put_instead(id, new))
    }

    /// `f.writelines(lines)` is `f.write("".join(lines))` without a result.
    pub(super) fn check_write_lines(&mut self, id: NodeId, file: &Expr, lines: &Expr, span: Span) -> Type {
        let is_binary = self.typed.node_types.get(&file.id).is_some_and(|t| self.store.deep_resolve(t) == Type::BinaryFile);
        let empty = if is_binary { ExprKind::Bytes(Vec::new()) } else { ExprKind::Str(String::new()) };
        let (empty, lines) = (self.new_expr(empty, span), self.copy_expr(lines));
        let text = self.method_call(empty, "join", vec![lines], span);
        let file = self.copy_expr(file);
        let new = self.method_call(file, "write", vec![text], span);
        self.put_instead(id, new);
        Type::None
    }

    /// Checks `asdict(x)`, `astuple(x)` and `replace(x, a=1)` of `dataclasses`.
    pub(super) fn check_dataclass_call(&mut self, id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        let ExprKind::Name(name) = &callee.kind else { return None };
        let what = name.strip_prefix("dataclasses__")?;
        let (first, changes) = args.split_first()?;
        if !matches!(what, "asdict" | "astuple" | "replace") || what != "replace" && !changes.is_empty() {
            return None;
        }
        let ty = self.check_expr(&first.value, None, false);
        let ty = self.store.deep_resolve(&ty);
        let class = match &ty {
            Type::Class(c) | Type::GenericClass(c, _) => c.clone(),
            Type::Unknown => return Some(Type::Unknown),
            _ => {
                let message = format!("`{}` needs an object of a dataclass, not `{}`", what, ty.display());
                self.diags.push(Diagnostic::new(message, first.value.span));
                return Some(Type::Unknown);
            }
        };
        // Runs a call once.
        let value_name = format!("{}{}", CHAIN_NAME, id.0);
        let is_plain = !has_call(&first.value);
        let object = match is_plain {
            true => self.copy_expr(&first.value),
            false => self.new_expr(ExprKind::Name(value_name.clone()), span),
        };
        let mut new = if what == "replace" {
            let mut new_args = Vec::new();
            for f in self.typed.classes[&class].fields.clone() {
                let value = match changes.iter().find(|a| a.name.as_ref() == Some(&f.name)) {
                    Some(a) => self.copy_expr(&a.value),
                    None => {
                        let value = Box::new(self.copy_expr(&object));
                        self.new_expr(ExprKind::Attr { value, name: f.name.clone() }, span)
                    }
                };
                new_args.push(CallArg { name: Some(f.name), value, span });
            }
            for a in changes {
                if !new_args.iter().any(|n| n.name == a.name) {
                    let field = a.name.clone().unwrap_or_default();
                    self.diags.push(Diagnostic::new(format!("`{}` has no field `{}`", ty.display(), field), a.span));
                    return Some(ty);
                }
            }
            let callee = Box::new(self.new_expr(ExprKind::Name(class), span));
            self.new_expr(ExprKind::Call { callee, args: new_args }, span)
        } else {
            self.fields_of(object, &ty, what == "asdict", 0)
        };
        if !is_plain {
            let ann = crate::fields::to_ann(&ty, span);
            let params = vec![Param { id: self.synthetic_id(), name: value_name, ann, default: None, span }];
            let callee = Box::new(self.new_expr(ExprKind::Lambda { params, body: Box::new(new) }, span));
            let value = self.copy_expr(&first.value);
            new = self.new_expr(ExprKind::Call { callee, args: vec![CallArg { name: None, value, span }] }, span);
        }
        let mixes = std::mem::replace(&mut self.mixes, what == "asdict");
        let got = self.put_instead(id, new);
        self.mixes = mixes;
        Some(got)
    }

    /// `e` of type `ty` with every object in it as a dict or tuple of its fields.
    fn fields_of(&mut self, e: Expr, ty: &Type, as_dict: bool, depth: usize) -> Expr {
        fn has_object(t: &Type) -> bool {
            match t {
                Type::Class(_) | Type::GenericClass(..) => true,
                Type::List(t) | Type::Optional(t) | Type::Dict(_, t) => has_object(t),
                _ => false,
            }
        }
        let span = e.span;
        if !has_object(ty) || depth > 20 {
            return e;
        }
        let name = format!("{}{}_{}", CHAIN_NAME, e.id.0, depth);
        let item = |c: &mut Self, name: &str| c.new_expr(ExprKind::Name(name.to_string()), span);
        let kind = match ty {
            Type::Class(class) | Type::GenericClass(class, _) => {
                let mut parts = Vec::new();
                for f in self.typed.classes[class].fields.clone() {
                    let value = Box::new(self.copy_expr(&e));
                    let value = self.new_expr(ExprKind::Attr { value, name: f.name.clone() }, span);
                    parts.push((f.name, self.fields_of(value, &f.ty, as_dict, depth + 1)));
                }
                if as_dict {
                    ExprKind::Dict(parts.into_iter().map(|(n, v)| (self.new_expr(ExprKind::Str(n), span), v)).collect())
                } else {
                    ExprKind::Tuple(parts.into_iter().map(|(_, v)| v).collect())
                }
            }
            Type::Optional(t) => {
                let (left, none, other) = (self.copy_expr(&e), self.new_expr(ExprKind::None, span), self.new_expr(ExprKind::None, span));
                let ops = vec![(CmpOp::Is, none)];
                let cond = Box::new(self.new_expr(ExprKind::Compare { left: Box::new(left), ops }, span));
                let other_side = Box::new(self.fields_of(e, t, as_dict, depth + 1));
                ExprKind::IfElse { cond, then: Box::new(other), other: other_side }
            }
            Type::List(t) => {
                let value = item(self, &name);
                let elt = Box::new(self.fields_of(value, t, as_dict, depth + 1));
                let target = ForTarget::Name(name, self.synthetic_id(), span);
                ExprKind::ListComp { elt, target, iter: Box::new(e), cond: None }
            }
            Type::Dict(_, t) => {
                let (key, value) = (item(self, &format!("{}k", name)), item(self, &name));
                let value = self.fields_of(value, t, as_dict, depth + 1);
                let elt = Box::new(self.new_expr(ExprKind::Tuple(vec![key, value]), span));
                let names = vec![(format!("{}k", name), self.synthetic_id(), span), (name, self.synthetic_id(), span)];
                let iter = Box::new(self.method_call(e, "items", Vec::new(), span));
                ExprKind::DictComp { elt, target: ForTarget::Tuple(names), iter, cond: None }
            }
            _ => return e,
        };
        self.new_expr(kind, span)
    }

    /// Checks `object(args)`.
    pub(super) fn check_object_call(&mut self, id: NodeId, callee: &Expr, ty: &Type, args: &[CallArg], span: Span) -> Option<Type> {
        if !self.has_special(ty, "__call__") {
            return None;
        }
        let object = self.copy_expr(callee);
        let mut call = self.method_call(object, "__call__", Vec::new(), span);
        if let ExprKind::Call { args: new, .. } = &mut call.kind {
            *new = args.iter().map(|a| CallArg { value: self.copy_expr(&a.value), ..a.clone() }).collect();
        }
        Some(self.put_instead(id, call))
    }

    /// Checks `object.method(args)` for a method of the dict inside `object`.
    pub(super) fn check_inner_method(&mut self, id: NodeId, (object, ty): (&Expr, &Type), method: &str, args: &[CallArg], span: Span) -> Option<Type> {
        if !self.is_dict_like(ty) || self.has_special(ty, method) {
            return None;
        }
        if matches!(ty, Type::GenericClass(c, _) if self.is_callable_field(c, method)) {
            return None;
        }
        let object = self.copy_expr(object);
        let data = self.inner_dict(object);
        let mut call = self.method_call(data, method, Vec::new(), span);
        if let ExprKind::Call { args: new, .. } = &mut call.kind {
            *new = args.iter().map(|a| CallArg { value: self.copy_expr(&a.value), ..a.clone() }).collect();
        }
        Some(self.put_instead(id, call))
    }

    /// The counts in `value`, if it is a dict or a `Counter`.
    fn counts(&mut self, value: &Expr) -> Option<Expr> {
        let ty = self.check_expr(value, None, false);
        let ty = self.store.deep_resolve(&ty);
        let copy = self.copy_expr(value);
        match ty {
            Type::Dict(..) => Some(copy),
            Type::GenericClass(c, _) if c == COUNTER => Some(self.inner_dict(copy)),
            _ => None,
        }
    }

    /// `Counter(d)` with a dict `d`.
    pub(super) fn check_counter_of_dict(&mut self, id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        let (ExprKind::Name(n), [CallArg { name: None, value, .. }]) = (&callee.kind, args) else { return None };
        if n != COUNTER {
            return None;
        }
        let data = self.counts(value)?;
        let none = self.new_expr(ExprKind::None, span);
        let call = self.hidden_call(COUNTER, vec![none, data]);
        Some(self.put_instead(id, call))
    }

    /// `c.update(d)` and `c.subtract(d)` with a dict or a `Counter` `d`.
    pub(super) fn check_counts_method(&mut self, id: NodeId, (object, ty): (&Expr, &Type), method: &str, args: &[CallArg], span: Span) -> Option<Type> {
        let [CallArg { name: None, value, .. }] = args else { return None };
        if !matches!(ty, Type::GenericClass(c, _) if c == COUNTER) || !matches!(method, "update" | "subtract") {
            return None;
        }
        let data = self.counts(value)?;
        let object = self.copy_expr(object);
        let call = self.method_call(object, &format!("{}_counts", method), vec![data], span);
        Some(self.put_instead(id, call))
    }

    /// Is `e` a function that only works as a value inside a `lambda`: a built-in one as `len`,
    /// `math.sqrt` and `str.upper`, or a generic one?
    pub(super) fn needs_lambda(&self, e: &Expr) -> bool {
        let is_free = |n: &str| self.lookup_declared(n).is_none();
        match &e.kind {
            ExprKind::Name(n) if is_free(n) => match self.typed.func_sigs.get(n) {
                Some(sig) => !sig.is_method && !sig.type_params.is_empty(),
                None => {
                    BUILTIN_NAMES.contains(&n.as_str()) && !n.starts_with("__")
                        || self.typed.classes.contains_key(n)
                        || self.typed.imports.math_from.get(n).is_some_and(|m| !MATH_CONSTANTS.contains(&m.as_str()))
                }
            },
            ExprKind::Attr { value, name } => match &value.kind {
                ExprKind::Name(n) if is_free(n) => match n.as_str() {
                    "str" => STR_METHODS.contains(&name.as_str()),
                    _ => self.typed.imports.math_alias.as_ref() == Some(n) && !MATH_CONSTANTS.contains(&name.as_str()),
                },
                _ => false,
            },
            _ => false,
        }
    }

    /// How many arguments does the class `e` need?
    fn init_params(&self, e: &Expr) -> Option<usize> {
        let ExprKind::Name(n) = &e.kind else { return None };
        let class = self.typed.classes.get(n)?;
        Some(match self.typed.func_sigs.get(&format!("{}::__init__", n)) {
            Some(init) => init.params.iter().filter(|p| p.default.is_none()).count(),
            None => class.fields.iter().filter(|f| f.default.is_none()).count(),
        })
    }

    /// Checks a function that is only used during the call that gets it.
    pub(super) fn check_direct(&mut self, e: &Expr, want: &Type, by_reference: bool) -> Type {
        if let Some(ty) = self.bound_method(e, want, by_reference) {
            return ty;
        }
        self.is_direct = matches!(e.kind, ExprKind::Lambda { .. }).then_some(by_reference);
        let ty = self.check_expr(e, Some(want), false);
        self.is_direct = None;
        ty
    }

    /// `key=d.get` and `key=obj.method` as a lambda.
    pub(super) fn bound_method(&mut self, e: &Expr, want: &Type, by_reference: bool) -> Option<Type> {
        let ExprKind::Attr { value, name } = &e.kind else { return None };
        if self.needs_lambda(e) || self.enum_name(value).is_some() {
            return None;
        }
        if matches!(&value.kind, ExprKind::Name(n) if self.lookup_declared(n).is_none() && n != "self") {
            return None;
        }
        let errors = self.diags.len();
        let ty = self.check_expr(value, None, false);
        self.diags.truncate(errors);
        let ty = self.store.deep_resolve(&ty);
        let is_dict = matches!(ty, Type::Dict(..)) || self.is_dict_like(&ty) && !self.has_special(&ty, name);
        let is_method = match &ty {
            Type::Class(c) | Type::GenericClass(c, _) => self.typed.has_method(c, name) || is_dict,
            Type::Str | Type::Bytes | Type::List(_) | Type::Set(_) => true,
            _ => is_dict,
        };
        if !is_method {
            return None;
        }
        let span = e.span;
        let param = format!("{}{}", CHAIN_NAME, e.id.0);
        let arg = self.new_expr(ExprKind::Name(param.clone()), span);
        let object = self.copy_expr(value);
        let body = if is_dict && matches!(name.as_str(), "get" | "__getitem__") {
            self.new_expr(ExprKind::Index { value: Box::new(object), index: Box::new(arg) }, span)
        } else {
            self.method_call(object, name, vec![arg], span)
        };
        let params = vec![Param { id: self.synthetic_id(), name: param, ann: None, default: None, span }];
        let lambda = self.new_expr(ExprKind::Lambda { params, body: Box::new(body) }, span);
        self.is_direct = Some(by_reference);
        let ty = self.check_expr(&lambda, Some(want), false);
        self.typed.operator_calls.insert(e.id, lambda);
        Some(ty)
    }

    pub(super) fn as_lambda(&mut self, e: &Expr, expected: Option<&Type>) -> Type {
        let span = e.span;
        let want = expected.map(|t| self.store.deep_resolve(t));
        let count = match want {
            Some(Type::Fn(params, _)) => params.len(),
            _ if self.init_params(e).is_some() => self.init_params(e).unwrap_or(0),
            _ => {
                let name = match &e.kind {
                    ExprKind::Attr { value, name } => match &value.kind {
                        ExprKind::Name(n) => format!("{}.{}", n, name),
                        _ => name.clone(),
                    },
                    ExprKind::Name(n) => n.clone(),
                    _ => String::new(),
                };
                self.diags.push(
                    Diagnostic::new(format!("`{}` can't be used as a value here", name), span)
                        .with_help(format!("put it in a function of its own: `lambda x: {}(x)`", name)),
                );
                return Type::Unknown;
            }
        };
        let names: Vec<String> = (0..count).map(|i| format!("{}{}_{}", CHAIN_NAME, e.id.0, i)).collect();
        let mut values: Vec<Expr> = names.iter().map(|n| self.new_expr(ExprKind::Name(n.clone()), span)).collect();
        let body = match &e.kind {
            ExprKind::Attr { value, name } if matches!(&value.kind, ExprKind::Name(n) if n == "str") && count > 0 => {
                let object = values.remove(0);
                self.method_call(object, name, values, span)
            }
            _ => {
                let callee = Box::new(self.copy_expr(e));
                let args = values.into_iter().map(|value| CallArg { name: None, span, value }).collect();
                self.new_expr(ExprKind::Call { callee, args }, span)
            }
        };
        let params = names
            .into_iter()
            .map(|name| Param { id: self.synthetic_id(), name, ann: None, default: None, span })
            .collect();
        let lambda = self.new_expr(ExprKind::Lambda { params, body: Box::new(body) }, span);
        let ty = self.check_expr(&lambda, expected, false);
        self.typed.operator_calls.insert(e.id, lambda);
        ty
    }
}

/// The variable that `e` is, or is a field of.
fn root_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } => root_name(value),
        _ => None,
    }
}

fn has_setdefault(stmt: &Stmt) -> bool {
    let mut found = false;
    for e in stmt.own_exprs() {
        e.walk(&mut |e| found |= matches!(&e.kind, ExprKind::Attr { name, .. } if name == "setdefault"));
    }
    found
}
