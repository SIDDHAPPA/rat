//! Checking built-in functions and the methods of built-in types.

use super::*;
use crate::check::bytes_methods::{bytes_function, bytes_method, is_binary_mode, BYTES_METHODS, FROM_HEX, SEND_DATA, SEND_FILES, SQL_AS, SQL_ONE, SQL_PARAMS, SQL_ROWS};
use crate::check::text_methods::{text_method, Arg, TextMethod, TEXT_METHODS};
use crate::parser::{AT_LEAST, COLUMNS, EXACTLY, FORMAT, JSON_DUMPS, JSON_LOADS, MERGE, NO_NAMES, NUMBER, SET_SLICE, SHOW_REPR, SHOW_STR, TYPE_NAME, TYPE_SHOWN, UNPACK};

/// Rust can compare and copy tuples of up to 12 items.
const MOST_ZIPPED: usize = 12;

impl<'a> Checker<'a> {
    /// Checks an argument that is stored in or looked up in a container of `want` items.
    pub(super) fn check_item_arg(&mut self, arg: &CallArg, want: &Type) {
        let got = self.check_stored(&arg.value, Some(want));
        self.check_assign_compat(want, &got, &arg.value, None);
        self.wrap_any(&arg.value, want, got);
    }

    /// The type of a value for `json.dumps`, whose parts can have several types:
    /// `{"name": "Ann", "age": 3}`. Of several `values`, it is one that fits all.
    pub(super) fn json_type(&mut self, values: &[&Expr]) -> Option<Type> {
        let (mut keys, mut dict_values, mut items) = (Vec::new(), Vec::new(), Vec::new());
        let (mut has_dict, mut has_list) = (false, false);
        let mut types = Vec::new();
        for e in values {
            match &e.kind {
                ExprKind::Dict(entries) => {
                    has_dict = true;
                    for (k, v) in entries {
                        let key = self.check_expr(k, None, false);
                        keys.push(self.store.deep_resolve(&key));
                        dict_values.push(v);
                    }
                }
                ExprKind::List(list) => {
                    has_list = true;
                    items.extend(list);
                }
                _ => {
                    let ty = self.check_expr(e, None, false);
                    let ty = self.store.deep_resolve(&ty);
                    if ty.has_unresolved_var() || ty == Type::Unknown {
                        return None;
                    }
                    types.push(ty);
                }
            }
        }
        if has_dict {
            let key = keys.into_iter().next().unwrap_or(Type::Str);
            types.push(Type::Dict(Box::new(key), Box::new(self.json_type(&dict_values)?)));
        }
        if has_list {
            types.push(Type::List(Box::new(self.json_type(&items)?)));
        }
        Some(if types.is_empty() { Type::Int } else { Type::union(types) })
    }

    /// `"{} is {}".format(a, b)`
    pub(super) fn check_format_call(
        &mut self,
        call_id: NodeId,
        template: &str,
        span: Span,
        args: &[CallArg],
    ) -> Type {
        let tys: Vec<Type> = args
            .iter()
            .map(|a| {
                let t = self.check_expr(&a.value, None, false);
                self.store.deep_resolve(&t)
            })
            .collect();
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::BuiltinMethod {
                    method: "format".to_string(),
                },
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        match parse_format(template, args) {
            Err(msg) => self.diags.push(Diagnostic::new(msg, span)),
            Ok(parts) => {
                for p in &parts {
                    let FormatPart::Arg(i, spec) = p else {
                        continue;
                    };
                    if let Err(message) = format_spec::check(spec, &tys[*i]) {
                        self.diags.push(Diagnostic::new(message, args[*i].value.span));
                    }
                }
                self.typed.formats.insert(call_id, parts);
            }
        }
        Type::Str
    }

    pub(super) fn check_builtin_method_call(
        &mut self,
        call_id: NodeId,
        recv_ty: &Type,
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let set_info = |this: &mut Self, arg_map: Vec<Option<usize>>| {
            this.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::BuiltinMethod {
                        method: method.to_string(),
                    },
                    arg_map,
                },
            );
        };
        set_info(self, (0..args.len()).map(Some).collect());

        let (kind, known) = match recv_ty {
            Type::List(_) => ("list", LIST_METHODS),
            Type::Str => ("str", STR_METHODS),
            Type::Bytes => ("bytes", BYTES_METHODS),
            Type::Dict(_, _) => ("dict", DICT_METHODS),
            _ => ("set", SET_METHODS),
        };
        if method == SET_SLICE && kind != "list" {
            for a in args {
                self.check_expr(&a.value, None, false);
            }
            self.diags.push(
                Diagnostic::new(format!("can't change a part of a `{}`", kind), span)
                    .with_help("only slices of a list can be changed"),
            );
            return Type::Unknown;
        }
        if let Some(m) = text_method(method, args).filter(|_| kind == "str") {
            let kind = CallKind::BuiltinMethod { method: method.to_string() };
            return self.check_table_call(call_id, method, kind, &m, args, span);
        }
        if let Some(m) = bytes_method(method).filter(|_| kind == "bytes") {
            let kind = CallKind::BuiltinMethod { method: method.to_string() };
            return self.check_table_call(call_id, method, kind, &m, args, span);
        }
        if !known.contains(&method) && method != SET_SLICE {
            for a in args {
                self.check_expr(&a.value, None, false);
            }
            let mut all = known.to_vec();
            if kind == "str" {
                all.extend(TEXT_METHODS);
            }
            self.diags.push(
                Diagnostic::new(format!("`{}` has no method `{}`", kind, method), span)
                    .with_help(format!("supported {} methods: {}", kind, all.join(", "))),
            );
            return Type::Unknown;
        }

        if (kind, method) == ("str", "format") {
            for a in args {
                self.check_expr(&a.value, None, false);
            }
            self.diags.push(
                Diagnostic::new("`format` needs the text written right before it", span)
                    .with_help("write `\"{} is {}\".format(a, b)`, or use an f-string"),
            );
            return Type::Str;
        }

        let (params, required): (&[&str], usize) = match (kind, method) {
            ("list", "append" | "remove" | "extend" | "index" | "count") => (&[""], 1),
            ("list", "insert") => (&["", ""], 2),
            ("list", "pop") => (&[""], 0),
            ("list", "sort") => (&["*key", "*reverse"], 0),
            ("str", "join" | "startswith" | "endswith" | "find" | "count") => (&[""], 1),
            ("str", "replace") => (&["", ""], 2),
            ("str", "split") => (&["sep"], 0),
            ("str", "strip" | "lstrip" | "rstrip") => (&[""], 0),
            ("list", SET_SLICE) => (&["", "", "", ""], 3),
            ("dict", "get") => (&["", ""], 1),
            ("dict", "pop") => (&["", ""], 1),
            ("dict", "setdefault") => (&["", ""], 2),
            ("dict", "move_to_end") => (&["", "last"], 1),
            ("dict", "popitem") => (&["last"], 0),
            ("dict", "update") => (&[""], 1),
            (
                "set",
                "add" | "remove" | "discard",
            ) => (&[""], 1),
            ("set", _) if SET_WITH_ITEMS.contains(&method) => (&[""], 1),
            _ => (&[], 0),
        };
        let map = self.match_builtin_args(method, params, required, args, span);
        let ok = map.is_some();
        if let Some(map) = map {
            set_info(self, map);
        } else {
            for a in args {
                self.check_expr(&a.value, None, false);
            }
        }

        match recv_ty {
            Type::List(elem) => match method {
                "append" | "remove" | "index" | "count" => {
                    if ok {
                        self.check_item_arg(&args[0], elem);
                    }
                    if matches!(method, "index" | "count") {
                        Type::Int
                    } else {
                        Type::None
                    }
                }
                "pop" => {
                    if ok {
                        self.check_typed_args("`pop` index", args, Type::Int);
                    }
                    self.store.resolve(elem)
                }
                "insert" => {
                    if ok {
                        self.check_typed_args("`insert` index", &args[..1], Type::Int);
                        self.check_item_arg(&args[1], elem);
                    }
                    Type::None
                }
                "extend" | SET_SLICE => {
                    if ok {
                        if method == SET_SLICE {
                            self.check_typed_args("slice index", &args[1..], Type::Int);
                        }
                        let hint = Type::List(elem.clone());
                        let at = self.check_expr(&args[0].value, Some(&hint), false);
                        let at = self.as_item_list(&args[0].value, &at).unwrap_or(at);
                        let span = args[0].value.span;
                        let item = match self.store.deep_resolve(&at) {
                            Type::Tuple(ts) => self.tuple_as_items(&ts, span),
                            t => self.iter_item(&t, span),
                        };
                        if let Err((a, b)) = self.store.unify(elem, &item) {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "expected `{}` items, got `{}`",
                                    self.store.deep_resolve(&a).display(),
                                    self.store.deep_resolve(&b).display()
                                ),
                                span,
                            ));
                        }
                    }
                    Type::None
                }
                "sort" => {
                    if ok {
                        if let Some(r) = args.iter().find(|a| a.name.as_deref() == Some("reverse")) {
                            let r = std::slice::from_ref(r);
                            self.check_typed_args("`sort` argument `reverse`", r, Type::Bool);
                        }
                        self.check_order_by("sort", elem, key_arg(args), span);
                    }
                    Type::None
                }
                "copy" => recv_ty.clone(),
                _ => Type::None,
            },
            Type::Str => {
                if ok && method == "join" {
                    let at = self.check_expr(&args[0].value, None, false);
                    let at = self.as_iterable(&args[0].value, at);
                    let span = args[0].value.span;
                    let item = match self.store.deep_resolve(&at) {
                        Type::Tuple(ts) => self.tuple_as_items(&ts, span),
                        t => self.iter_item(&t, span),
                    };
                    if self.store.unify(&Type::Str, &item).is_err() {
                        let item = self.store.deep_resolve(&item);
                        self.diags.push(
                            Diagnostic::new(
                                format!("`join` needs `str` items, not `{}`", item.display()),
                                span,
                            )
                            .with_help("convert them first, e.g. `[str(x) for x in xs]`"),
                        );
                    }
                } else if ok {
                    self.check_typed_args(&format!("`{}` argument", method), args, Type::Str);
                }
                match method {
                    "split" => Type::List(Box::new(Type::Str)),
                    "startswith" | "endswith" | "isdigit" => Type::Bool,
                    "find" | "count" => Type::Int,
                    _ => Type::Str,
                }
            }
            Type::Dict(k, v) => match method {
                "get" => {
                    if !ok {
                        return Type::Unknown;
                    }
                    self.check_item_arg(&args[0], k);
                    let val = self.store.deep_resolve(v);
                    match args.get(1) {
                        Some(d) if !matches!(d.value.kind, ExprKind::None) => {
                            self.check_item_arg(d, v);
                            self.store.resolve(v)
                        }
                        _ => {
                            if let Some(d) = args.get(1) {
                                self.check_expr(&d.value, None, false);
                            }
                            if matches!(val, Type::Optional(_) | Type::Any) {
                                val
                            } else {
                                Type::Optional(Box::new(val))
                            }
                        }
                    }
                }
                "keys" => Type::DictKeys(k.clone()),
                "values" => Type::DictValues(v.clone()),
                "items" => Type::DictItems(k.clone(), v.clone()),
                "update" => {
                    if ok {
                        let ty = self.check_expr(&args[0].value, Some(recv_ty), false);
                        let ty = self.store.deep_resolve(&ty);
                        if !matches!(ty, Type::Dict(..) | Type::Unknown) {
                            let message = format!("`update` needs a dict, not `{}`", ty.display());
                            self.diags.push(Diagnostic::new(message, args[0].value.span));
                        } else {
                            self.merged_dict((span, recv_ty), (args[0].value.span, &ty));
                        }
                    }
                    Type::None
                }
                "pop" | "setdefault" => {
                    if ok {
                        self.check_item_arg(&args[0], k);
                        if let Some(d) = args.get(1) {
                            if method == "pop" && matches!(d.value.kind, ExprKind::None) {
                                self.check_expr(&d.value, None, false);
                                let val = self.store.deep_resolve(v);
                                return match val {
                                    Type::Optional(_) | Type::Any => val,
                                    _ => Type::Optional(Box::new(val)),
                                };
                            }
                            self.check_item_arg(d, v);
                        }
                    }
                    self.store.resolve(v)
                }
                "popitem" => {
                    self.check_typed_args("`popitem` argument `last`", args, Type::Bool);
                    Type::Tuple(vec![self.store.resolve(k), self.store.resolve(v)])
                }
                "move_to_end" => {
                    if ok {
                        self.check_item_arg(&args[0], k);
                        self.check_typed_args("`move_to_end` argument `last`", &args[1..], Type::Bool);
                    }
                    Type::None
                }
                "copy" => recv_ty.clone(),
                _ => Type::None,
            },
            Type::Set(elem) => match method {
                "add" | "remove" | "discard" => {
                    if ok {
                        self.check_item_arg(&args[0], elem);
                        let item = self.store.deep_resolve(elem);
                        if method == "add"
                            && !matches!(item, Type::Unknown | Type::Var(_))
                            && !self.is_key(&item)
                        {
                            self.push_bad_key("set item", &item, args[0].value.span);
                        }
                    }
                    Type::None
                }
                "pop" => self.store.resolve(elem),
                "clear" => Type::None,
                "copy" => recv_ty.clone(),
                _ => {
                    if ok {
                        let at = self.check_expr(&args[0].value, Some(recv_ty), false);
                        let r = self.store.deep_resolve(&at);
                        let span = args[0].value.span;
                        if self.store.unify(recv_ty, &r).is_err() {
                            let mut d = Diagnostic::new(
                                format!(
                                    "`{}` needs a `{}`, not `{}`",
                                    method,
                                    self.store.deep_resolve(recv_ty).display(),
                                    r.display()
                                ),
                                span,
                            );
                            if !matches!(r, Type::Set(_)) && r.iter_item_type().is_some() {
                                d = d.with_help("wrap it in `set(...)`");
                            }
                            self.diags.push(d);
                        }
                    }
                    if method.ends_with("update") {
                        Type::None
                    } else if method.starts_with("is") {
                        Type::Bool
                    } else {
                        recv_ty.clone()
                    }
                }
            },
            _ => Type::Unknown,
        }
    }

    /// Checks a call of a function of the runtime, which `m` describes.
    pub(super) fn check_table_call(&mut self, call_id: NodeId, method: &str, kind: CallKind, m: &TextMethod, args: &[CallArg], span: Span) -> Type {
        let names: Vec<&str> = m.params.iter().map(|(name, ..)| *name).collect();
        let required = m.params.iter().filter(|(.., default)| default.is_none()).count();
        let Some(map) = self.match_builtin_args(method, &names, required, args, span) else {
            args.iter().for_each(|a| {
                self.check_expr(&a.value, None, false);
            });
            return (m.ret)();
        };
        for ((_, arg, _), given) in m.params.iter().zip(&map) {
            let Some(a) = given.and_then(|i| args.get(i)) else { continue };
            let is_none = matches!(a.value.kind, ExprKind::None);
            let want = match arg {
                Arg::Str => Type::Str,
                Arg::StrOrNone | Arg::IntOrNone | Arg::BytesOrNone if is_none => {
                    self.check_expr(&a.value, None, false);
                    continue;
                }
                Arg::StrOrNone => Type::Str,
                Arg::Int | Arg::IntOrNone => Type::Int,
                Arg::Bool => Type::Bool,
                Arg::Bytes | Arg::BytesOrNone => Type::Bytes,
                Arg::BytesOrInt => {
                    let t = self.check_expr(&a.value, None, false);
                    if self.store.deep_resolve(&t) != Type::Int {
                        self.check_arg_type(&format!("`{}` argument", method), a, &t, Type::Bytes);
                    }
                    continue;
                }
                Arg::BytesItems => {
                    let t = self.check_expr(&a.value, Some(&Type::List(Box::new(Type::Bytes))), false);
                    let item = self.iter_item(&t, a.value.span);
                    let item = self.store.deep_resolve(&item);
                    if self.store.unify(&item, &Type::Bytes).is_err() {
                        let message = format!("`{}` joins `bytes` values, not `{}`", method, item.display());
                        self.diags.push(Diagnostic::new(message, a.value.span));
                    }
                    continue;
                }
                Arg::Many | Arg::ManyBytes => match &a.value.kind {
                    ExprKind::Tuple(items) => {
                        self.check_expr(&a.value, None, false);
                        let items: Vec<CallArg> =
                            items.iter().map(|v| CallArg { name: None, value: v.clone(), span: v.span }).collect();
                        let want = if *arg == Arg::Many { Type::Str } else { Type::Bytes };
                        self.check_typed_args(&format!("`{}` argument", method), &items, want);
                        continue;
                    }
                    _ if *arg == Arg::ManyBytes => Type::Bytes,
                    _ => Type::Str,
                },
            };
            self.check_typed_args(&format!("`{}` argument", method), std::slice::from_ref(a), want);
        }
        self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: map });
        (m.ret)()
    }

    /// Checks arguments that must all be a `want`.
    pub(super) fn check_typed_args(&mut self, what: &str, args: &[CallArg], want: Type) {
        for a in args {
            let t = self.check_expr(&a.value, Some(&want), false);
            self.check_arg_type(what, a, &t, want.clone());
        }
    }

    /// The type of the items `ty` produces when looped over, or an error if it
    /// can't be looped over.
    pub(super) fn iter_item(&mut self, ty: &Type, span: Span) -> Type {
        let r = self.store.deep_resolve(ty);
        if let Some(t) = r.iter_item_type() {
            return t;
        }
        if let Type::Tuple(ts) = &r {
            return self.tuple_as_items(ts, span);
        }
        if !matches!(r, Type::Unknown | Type::Var(_)) {
            self.diags
                .push(Diagnostic::new(format!("`{}` is not iterable", r.display()), span));
        }
        Type::Unknown
    }

    /// The type of `a | b` for two dicts.
    pub(super) fn merged_dict(&mut self, (a_span, a): (Span, &Type), (b_span, b): (Span, &Type)) -> Type {
        let (a, b) = (self.store.deep_resolve(a), self.store.deep_resolve(b));
        for (ty, span) in [(&a, a_span), (&b, b_span)] {
            if *ty == Type::Unknown {
                return Type::Unknown;
            }
            if !matches!(ty, Type::Dict(..)) {
                self.diags.push(Diagnostic::new(format!("`**` needs a dict here, not `{}`", ty.display()), span));
                return Type::Unknown;
            }
        }
        if self.store.unify(&a, &b).is_err() {
            let (a, b) = (self.store.deep_resolve(&a).display(), self.store.deep_resolve(&b).display());
            self.diags.push(Diagnostic::new(format!("can't combine `{}` and `{}`", a, b), a_span.merge(b_span)));
            return Type::Unknown;
        }
        self.store.deep_resolve(&a)
    }

    /// The part of `ty` that has no order (`<`), if any.
    pub(super) fn unordered_part(&self, ty: &Type) -> Option<Type> {
        match ty {
            Type::List(t) | Type::Items(t) | Type::Optional(t) => self.unordered_part(t),
            Type::Tuple(ts) => ts.iter().find_map(|t| self.unordered_part(t)),
            Type::Union(ts) => {
                let is_number = |t: &Type| matches!(t, Type::Int | Type::Float | Type::Bool);
                (!ts.iter().all(is_number)).then(|| ty.clone())
            }
            Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                let ops = self.typed.compare_methods(c);
                let any = ["__lt__", "__gt__", "__le__", "__ge__"]
                    .iter()
                    .any(|m| ops.contains(*m));
                let sortable = ops.contains("__lt__") || ops.contains("__gt__");
                (any && !sortable).then(|| ty.clone())
            }
            Type::Set(_)
            | Type::Dict(_, _)
            | Type::Fn(_, _)
            | Type::File
            | Type::BinaryFile
            | Type::Mutex(_)
            | Type::Task(_)
            | Type::Exception
            | Type::Range
            | Type::None => Some(ty.clone()),
            _ => None,
        }
    }

    /// Can `x in items` be asked for an `x` of type `ty`, if the items are of type `item`?
    pub(super) fn can_be_in(&mut self, ty: &Type, item: &Type) -> bool {
        let item = self.store.deep_resolve(item);
        match ty.members().is_some() || item.members().is_some() {
            true => self.can_compare(ty, &item),
            false => self.store.unify(&item, ty).is_ok(),
        }
    }

    /// Can these types be compared? Not only equal ones: also two numbers, and a class
    /// with its base class.
    pub(super) fn can_compare(&self, a: &Type, b: &Type) -> bool {
        if let Some(ts) = a.members() {
            return ts.iter().any(|t| self.can_compare(t, b));
        }
        if let Some(ts) = b.members() {
            return ts.iter().any(|t| self.can_compare(a, t));
        }
        a == b
            || a.is_numeric() && b.is_numeric()
            || matches!((a, b), (Type::Class(x), Type::Class(y))
                if self.typed.is_subtype(x, y) || self.typed.is_subtype(y, x))
    }

    /// Can `==` compare these types? Also a `T | None` with None or a `T`.
    pub(super) fn can_equal(&self, a: &Type, b: &Type) -> bool {
        match (a, b) {
            _ if self.can_compare(a, b) => true,
            (Type::Optional(_), Type::None) | (Type::None, Type::Optional(_)) => true,
            (Type::Optional(a), Type::Optional(b)) => self.can_equal(a, b),
            (Type::Optional(t), other) | (other, Type::Optional(t)) => self.can_equal(t, other),
            _ => false,
        }
    }

    /// Checks that two values of type `ty` can be compared with `<`, `<=`, `>` or `>=`.
    pub(super) fn check_order_op(&mut self, op: CmpOp, ty: &Type, span: Span) {
        let Some((own, swapped)) = order_methods(op) else {
            return;
        };
        let missing = match ty {
            Type::Set(_) => None,
            Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                let ops = self.typed.compare_methods(c);
                let any = ops.iter().any(|m| !matches!(*m, "__eq__" | "__ne__"));
                (any && !ops.contains(own) && !ops.contains(swapped)).then(|| ty.clone())
            }
            _ => self.unordered_part(ty),
        };
        if let Some(t) = missing {
            let sym = match op {
                CmpOp::Lt => "<",
                CmpOp::LtEq => "<=",
                CmpOp::Gt => ">",
                _ => ">=",
            };
            let mut d =
                Diagnostic::new(format!("can't use `{}` on `{}` values", sym, t.display()), span);
            if let Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) = &t {
                d = d.with_help(format!(
                    "define `{}` in `{}`",
                    own,
                    crate::types::unmangle_display(c)
                ));
            }
            self.diags.push(d);
        }
    }

    pub(super) fn check_orderable(&mut self, what: &str, ty: &Type, span: Span) {
        let r = self.store.deep_resolve(ty);
        if let Some(t) = self.unordered_part(&r) {
            let mut d = Diagnostic::new(
                format!("`{}` can't order `{}` values", what, t.display()),
                span,
            );
            if let Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) = &t {
                d = d.with_help(format!("define `__lt__` in `{}`", c));
            }
            self.diags.push(d);
        }
    }

    pub(super) fn check_arg_type(&mut self, what: &str, arg: &CallArg, ty: &Type, want: Type) {
        let ty = self.out_of_any(&arg.value, &want, ty.clone());
        let r = self.store.deep_resolve(&ty);
        if let Type::Var(_) = r {
            let _ = self.store.unify(&r, &want);
            return;
        }
        if r != Type::Unknown && r != want {
            self.diags.push(Diagnostic::new(
                format!("{} must be `{}`, not `{}`", what, want.display(), r.display()),
                arg.value.span,
            ));
        }
    }

    /// Matches the arguments of a builtin with its parameters. `params` lists the
    /// parameter names; an empty name can only be passed by position, and a name
    /// starting with `*` only by keyword.
    pub(super) fn match_builtin_args(
        &mut self,
        name: &str,
        params: &[&str],
        required: usize,
        args: &[CallArg],
        span: Span,
    ) -> Option<Vec<Option<usize>>> {
        let mut map: Vec<Option<usize>> = vec![None; params.len()];
        let positional = params.iter().filter(|p| !p.starts_with('*')).count();
        let mut ok = true;
        let mut pos = 0;
        for (i, a) in args.iter().enumerate() {
            if let Some(kw) = &a.name {
                match params
                    .iter()
                    .position(|p| !p.is_empty() && p.trim_start_matches('*') == kw)
                {
                    Some(p) if map[p].is_none() => map[p] = Some(i),
                    Some(_) => {
                        ok = false;
                        self.diags.push(Diagnostic::new(
                            format!("`{}` got `{}` more than once", name, kw),
                            a.span,
                        ));
                    }
                    None => {
                        ok = false;
                        self.push_no_keyword(name, kw, a.span);
                    }
                }
            } else {
                if pos < positional {
                    map[pos] = Some(i);
                }
                pos += 1;
            }
        }
        if ok && (pos > positional || map[..required].iter().any(|m| m.is_none())) {
            ok = false;
            let plural = |n: usize| if n == 1 { "argument" } else { "arguments" };
            let count = if positional == 0 {
                "no arguments".to_string()
            } else if required == positional {
                format!("{} {}", required, plural(required))
            } else if required + 1 == positional {
                format!("{} or {} arguments", required, positional)
            } else {
                format!("{} to {} arguments", required, positional)
            };
            let mut d = Diagnostic::new(format!("`{}` expects {}, got {}", name, count, pos), span);
            if let Some(kw) = params.iter().find(|p| p.starts_with('*')) {
                if pos > positional {
                    let kw = kw.trim_start_matches('*');
                    d = d.with_help(format!("pass `{}` by name, e.g. `{}=...`", kw, kw));
                }
            }
            self.diags.push(d);
        }
        ok.then_some(map)
    }

    pub(super) fn push_no_keyword(&mut self, name: &str, kw: &str, span: Span) {
        self.diags.push(Diagnostic::new(
            format!("`{}` has no keyword argument `{}`", name, kw),
            span,
        ));
    }

    pub(super) fn check_builtin_call(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let name = match name {
            SHOW_REPR => "repr",
            SHOW_STR => "str",
            "format" => FORMAT,
            _ => name,
        };
        if let Some(ty) = self.check_any_builtin(call_id, name, args, span) {
            return ty;
        }
        if name == "tuple" {
            return self.check_tuple_call(call_id, args, span);
        }
        if let Some(ty) = self.check_default(call_id, name, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_special_function(call_id, name, args, span) {
            return ty;
        }
        if matches!(name, SQL_PARAMS | SQL_ROWS | SQL_ONE | SQL_AS) {
            return self.check_sql_call(call_id, name, args, span);
        }
        if let Some(ty) = self.check_of_rows(call_id, name, args, span) {
            return ty;
        }
        if name == SEND_DATA || name == SEND_FILES {
            return self.check_sent(call_id, name, args, span);
        }
        if let Some((_, spec)) = bytes_function(name) {
            let shown = if name == FROM_HEX { "fromhex" } else { "from_bytes" };
            return self.check_table_call(call_id, shown, CallKind::Builtin(name.to_string()), &spec, args, span);
        }
        let wanted = if name == JSON_LOADS { self.wanted_result.take() } else { None };
        let orders = matches!(name, "sorted" | "min" | "max");
        let tys: Vec<Type> = args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                if orders && a.name.as_deref() == Some("key") {
                    // Checked once the type of the items is known.
                    return Type::Unknown;
                }
                self.mixes = name == JSON_DUMPS && i == 0;
                let mut t = self.check_expr(&a.value, None, false);
                self.mixes = false;
                let goes_over = ["all", "any", "dict", "enumerate", "list", "max", "min", "reversed", "set", "sorted", "sum", "zip"];
                // `max(a, b)` compares whole tuples.
                let is_one_of_many = matches!(name, "min" | "max") && args.iter().filter(|a| a.name.is_none()).count() > 1;
                if is_one_of_many && matches!(self.store.deep_resolve(&t), Type::Items(_)) {
                    // Nothing goes over its items.
                } else if name == "enumerate" && i > 0 {
                    // The number of the first item.
                } else if goes_over.contains(&name) {
                    t = self.as_iterable(&a.value, t);
                } else if matches!(name, "len" | "iter" | COLUMNS) {
                    t = self.as_item_list(&a.value, &t).unwrap_or(t);
                } else if name == "bool" {
                    let found = self.store.deep_resolve(&t);
                    t = self.as_condition(&a.value, &found).unwrap_or(t);
                }
                self.store.deep_resolve(&t)
            })
            .collect();
        let set_info = |this: &mut Self, arg_map: Vec<Option<usize>>| {
            this.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Builtin(name.to_string()),
                    arg_map,
                },
            );
        };
        set_info(self, (0..args.len()).map(Some).collect());

        // The result when the arguments are wrong, so that one mistake gives one error.
        let fallback = match name {
            "print" | crate::codegen::debug::BREAKPOINT => Type::None,
            "len" | "int" => Type::Int,
            "range" => Type::Range,
            "str" | "repr" | "input" => Type::Str,
            "float" => Type::Float,
            "bool" | "any" | "all" => Type::Bool,
            "bytes" => Type::Bytes,
            "open" => Type::File,
            _ => Type::Unknown,
        };

        if name == "print" {
            for (a, t) in args.iter().zip(&tys) {
                match a.name.as_deref() {
                    None => {}
                    Some(kw @ ("sep" | "end")) => {
                        self.check_arg_type(&format!("`print` argument `{}`", kw), a, t, Type::Str)
                    }
                    Some("file") => self.check_arg_type("`print` argument `file`", a, t, Type::File),
                    Some("flush") => self.check_arg_type("`print` argument `flush`", a, t, Type::Bool),
                    Some(kw) => self.push_no_keyword(name, kw, a.span),
                }
            }
            return Type::None;
        }
        if name == "min" || name == "max" {
            if let Some(a) = args.iter().find(|a| a.name.as_deref().is_some_and(|n| n != "key")) {
                self.push_no_keyword(name, a.name.as_deref().unwrap_or(""), a.span);
                return Type::Unknown;
            }
            let is_item = |a: &&CallArg| a.name.is_none();
            let count = args.iter().filter(is_item).count();
            if args.len() > count + 1 {
                self.diags.push(Diagnostic::new(
                    format!("`{}` got `key` more than once", name),
                    args[count + 1].span,
                ));
                return Type::Unknown;
            }
            // The parser only accepts names after the other arguments.
            return self.check_min_max(name, &args[..count], &tys, args.get(count), span);
        }

        let (params, required): (&[&str], usize) = match name {
            "len" | "abs" | "reversed" | "any" | "all" | "iter" => (&[""], 1),
            "next" => (&["", ""], 1),
            "int" | "float" => (&[""], 1),
            "range" => (&["", "", ""], 1),
            "str" | "bytes" | "bool" | "input" | "list" | "set" | "dict" | "hashdict" => (&[""], 0),
            crate::codegen::debug::BREAKPOINT => (&[], 0),
            "sum" => (&["", "start"], 1),
            "sorted" => (&["", "*key", "*reverse"], 1),
            "enumerate" => (&["", "start"], 1),
            "zip" => (&[""; MOST_ZIPPED][..args.len().clamp(2, MOST_ZIPPED)], 2),
            COLUMNS | JSON_LOADS => (&[""], 1),
            JSON_DUMPS => (&["", "", "", "", "", ""], 6),
            "round" => (&["", "ndigits"], 1),
            "repr" => (&[""], 1),
            "ord" | "chr" | "bin" | "oct" | "hex" | "hash" => (&[""], 1),
            FORMAT => (&["", ""], 1),
            "pow" => (&["", "", ""], 2),
            "divmod" | AT_LEAST | EXACTLY | MERGE | UNPACK => (&["", ""], 2),
            NO_NAMES => (&["", "", ""], 3),
            NUMBER => (&["", "", ""], 3),
            TYPE_NAME | TYPE_SHOWN => (&[""], 1),
            "open" => (&["file", "mode"], 1),
            _ => return Type::Unknown,
        };
        let Some(map) = self.match_builtin_args(name, params, required, args, span) else {
            return fallback;
        };
        let arg = |p: usize| map.get(p).copied().flatten().map(|i| (&args[i], tys[i].clone()));
        set_info(self, map.clone());

        let bad_type = |this: &mut Self, what: &str, a: &CallArg, t: &Type| {
            this.diags.push(Diagnostic::new(
                format!("`{}` needs {}, not `{}`", name, what, t.display()),
                a.value.span,
            ).with_help_from(union_help(&a.value, t)));
        };
        let first = arg(0);
        match name {
            "len" => {
                let (a, t) = first.unwrap();
                match &t {
                    Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                        if !self.typed.has_method(c, "__len__") {
                            self.diags.push(
                                Diagnostic::new(
                                    format!("`{}` has no length", t.display()),
                                    a.value.span,
                                )
                                .with_help(format!("define `__len__` in `{}`", c)),
                            );
                        }
                    }
                    Type::Str | Type::Bytes | Type::Range | Type::Tuple(_) | Type::Unknown | Type::Var(_) => {}
                    Type::List(_)
                    | Type::Set(_)
                    | Type::Dict(_, _)
                    | Type::DictKeys(_)
                    | Type::DictValues(_)
                    | Type::DictItems(_, _) => {}
                    _ => {
                        let mut d = Diagnostic::new(
                            format!("`{}` has no length", t.display()),
                            a.value.span,
                        )
                        .with_help_from(union_help(&a.value, &t));
                        if t.iter_item_type().is_some() {
                            d = d.with_help("wrap it in `list(...)` first");
                        }
                        self.diags.push(d);
                    }
                }
                Type::Int
            }
            "iter" => {
                let (a, t) = first.unwrap();
                if self.has_special(&t, "__iter__") {
                    let object = self.copy_expr(&a.value);
                    let call = self.method_call(object, "__iter__", Vec::new(), span);
                    return self.put_instead(call_id, call);
                }
                Type::Gen(Box::new(self.iter_item(&t, a.value.span)))
            }
            "next" => {
                let (a, t) = first.unwrap();
                let is_lazy = matches!(a.value.kind, ExprKind::Generator { .. });
                if args.len() == 1 && self.defines_method(&t, "__next__") {
                    let object = self.copy_expr(&a.value);
                    let call = self.method_call(object, "__next__", Vec::new(), span);
                    return self.put_instead(call_id, call);
                }
                let item = match t {
                    Type::Gen(t) => *t,
                    Type::List(t) if is_lazy => *t,
                    Type::Unknown => return Type::Unknown,
                    _ => {
                        bad_type(self, "an iterator", a, &t);
                        if let (Some(d), true) = (self.diags.last_mut(), t.iter_item_type().is_some()) {
                            d.help = Some("make one with `iter(...)`, and keep it in a variable".to_string());
                        }
                        return Type::Unknown;
                    }
                };
                match arg(1) {
                    Some((_, Type::None)) if !matches!(item, Type::Optional(_)) => {
                        Type::Optional(Box::new(item))
                    }
                    Some((d, dt)) => {
                        self.check_assign_compat(&item, &dt, &d.value, None);
                        item
                    }
                    None => item,
                }
            }
            "range" => {
                for (a, t) in args.iter().zip(&tys) {
                    self.check_arg_type("`range` argument", a, t, Type::Int);
                }
                Type::Range
            }
            "str" | "repr" | "input" => Type::Str,
            crate::codegen::debug::BREAKPOINT => Type::None,
            "int" | "float" => {
                let (a, t) = first.unwrap();
                let fits = |t: &Type| {
                    matches!(t, Type::Str | Type::Int | Type::Float | Type::Bool | Type::Unknown | Type::Var(_))
                };
                if !t.members().unwrap_or(std::slice::from_ref(&t)).iter().all(fits) {
                    bad_type(self, "a string or a number", a, &t);
                }
                fallback
            }
            "bytes" => {
                if let Some((a, t)) = first {
                    if t == Type::Str {
                        let d = Diagnostic::new("`bytes` needs to know the encoding of a `str`", a.value.span);
                        self.diags.push(d.with_help("write `text.encode()`"));
                    } else if !matches!(t, Type::Int | Type::Bytes | Type::Unknown) {
                        let item = self.iter_item(&t, a.value.span);
                        let item = self.store.deep_resolve(&item);
                        if self.store.unify(&item, &Type::Int).is_err() {
                            bad_type(self, "a number, or numbers from 0 to 255", a, &t);
                        }
                    }
                }
                Type::Bytes
            }
            "bool" => {
                if let Some((a, t)) = first {
                    if !is_condition_type(&t) {
                        self.diags.push(Diagnostic::new(
                            format!("can't turn `{}` into a `bool`", t.display()),
                            a.value.span,
                        ));
                    }
                }
                Type::Bool
            }
            "abs" => {
                let (a, t) = first.unwrap();
                match t {
                    Type::Float => Type::Float,
                    Type::Int | Type::Bool => Type::Int,
                    t if t.is_int_or_float() => t,
                    Type::Unknown => Type::Unknown,
                    Type::Var(_) => {
                        let _ = self.store.unify(&t, &Type::Int);
                        Type::Int
                    }
                    _ => {
                        bad_type(self, "a number", a, &t);
                        Type::Unknown
                    }
                }
            }
            "any" | "all" => {
                let (a, t) = first.unwrap();
                let item = self.iter_item(&t, a.value.span);
                let item = self.store.deep_resolve(&item);
                if !is_condition_type(&item) {
                    self.diags.push(Diagnostic::new(
                        format!("can't use `{}` as a condition", item.display()),
                        a.value.span,
                    ));
                }
                Type::Bool
            }
            FORMAT => {
                let (a, t) = first.unwrap();
                if !matches!(t, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Unknown) {
                    let message = format!("a format spec from a variable needs a number or `str`, not `{}`", t.display());
                    self.diags.push(Diagnostic::new(message, a.value.span).with_help("write `str(...)` around it"));
                }
                if let Some((a, t)) = arg(1).filter(|(_, t)| !matches!(t, Type::Str | Type::Unknown)) {
                    self.diags.push(Diagnostic::new(format!("a format spec is a `str`, not `{}`", t.display()), a.value.span));
                }
                Type::Str
            }
            "hash" => {
                let (a, t) = first.unwrap();
                fn has_hash(typed: &Typed, t: &Type) -> bool {
                    match t {
                        Type::Float | Type::None | Type::Unknown => true,
                        Type::Optional(t) | Type::Items(t) => has_hash(typed, t),
                        Type::Tuple(ts) => ts.iter().all(|t| has_hash(typed, t)),
                        t => t.is_valid_dict_key(&|t| typed.is_hashable(t)),
                    }
                }
                if !has_hash(&self.typed, &t) {
                    bad_type(self, "a value that can't change, such as a number, `str` or tuple of these", a, &t);
                }
                Type::Int
            }
            "sum" => {
                let (a, t) = first.unwrap();
                let item = self.iter_item(&t, a.value.span);
                let start = arg(1);
                if let Some((sa, st @ (Type::List(_) | Type::Class(_)))) = &start {
                    return self.check_sum_of(call_id, (a, &item), (sa, st), span);
                }
                if let Some((sa, st)) = &start {
                    if !matches!(st, Type::Int | Type::Float | Type::Bool | Type::Unknown) {
                        self.diags.push(Diagnostic::new(
                            format!("`sum` start must be a number, not `{}`", st.display()),
                            sa.value.span,
                        ));
                    }
                }
                let float_start = matches!(start, Some((_, Type::Float)));
                match item {
                    Type::Float => Type::Float,
                    Type::Int | Type::Bool if float_start => Type::Float,
                    Type::Int | Type::Bool => Type::Int,
                    t if t.is_int_or_float() => if float_start { Type::Float } else { t },
                    Type::Unknown => Type::Unknown,
                    Type::Var(_) => {
                        self.pending_numbers.push((self.cur_fn_id, item.clone(), a.value.span));
                        if float_start {
                            Type::Float
                        } else {
                            item
                        }
                    }
                    other => {
                        let mut d = Diagnostic::new(
                            format!("`sum` adds numbers, not `{}` values", other.display()),
                            a.value.span,
                        );
                        if other == Type::Str {
                            d = d.with_help("use `\"\".join(...)` to join strings");
                        }
                        self.diags.push(d);
                        Type::Unknown
                    }
                }
            }
            "sorted" => {
                let (a, t) = first.unwrap();
                let item = self.iter_item(&t, a.value.span);
                self.check_order_by("sorted", &item, key_arg(args), a.value.span);
                if let Some((ra, rt)) = arg(2) {
                    self.check_arg_type("`sorted` argument `reverse`", ra, &rt, Type::Bool);
                }
                Type::List(Box::new(item))
            }
            "reversed" => {
                let (a, t) = first.unwrap();
                match t {
                    Type::Set(_) => {
                        self.diags.push(
                            Diagnostic::new(
                                format!("`{}` has no order to reverse", t.display()),
                                a.value.span,
                            )
                            .with_help("use `sorted(..., reverse=True)`"),
                        );
                        Type::Unknown
                    }
                    Type::Enumerate(_) | Type::Zip(_, _) | Type::Reversed(_) | Type::File | Type::BinaryFile => {
                        self.diags.push(
                            Diagnostic::new(
                                format!("`{}` can't be reversed", t.display()),
                                a.value.span,
                            )
                            .with_help("wrap it in `list(...)` first"),
                        );
                        Type::Unknown
                    }
                    _ => Type::Reversed(Box::new(self.iter_item(&t, a.value.span))),
                }
            }
            "enumerate" => {
                let (a, t) = first.unwrap();
                let item = self.iter_item(&t, a.value.span);
                if let Some((sa, st)) = arg(1) {
                    self.check_arg_type("`enumerate` start", sa, &st, Type::Int);
                }
                Type::Enumerate(Box::new(item))
            }
            JSON_DUMPS => {
                let (a, t) = first.unwrap();
                if let Some(part) = not_json(&t, false) {
                    let message = format!("`json.dumps` can't write `{}`", part.display());
                    self.diags.push(Diagnostic::new(message, a.value.span).with_help(match part {
                        Type::Class(_) | Type::GenericClass(..) => "write its fields as a dict: `json.dumps({\"name\": x.name})`",
                        Type::Set(_) => "make a list of it: `json.dumps(sorted(x))`",
                        _ => "it writes `int`, `float`, `bool`, `str`, `None`, and lists, tuples and dicts of these",
                    }));
                }
                let (indent, t) = arg(1).unwrap();
                if !matches!(t.not_none(), Type::Int | Type::Str | Type::None | Type::Unknown) {
                    self.diags.push(Diagnostic::new(format!("`indent` needs `int` or `str`, not `{}`", t.display()), indent.value.span));
                }
                for (i, want) in [(2, Type::Bool), (3, Type::Bool), (4, Type::Str), (5, Type::Str)] {
                    let (a, t) = arg(i).unwrap();
                    if t != want && t != Type::Unknown && !(i > 3 && t == Type::None) {
                        let message = format!("`json.dumps` needs `{}` here, not `{}`", want.display(), t.display());
                        self.diags.push(Diagnostic::new(message, a.value.span));
                    }
                }
                Type::Str
            }
            JSON_LOADS => {
                let (a, t) = first.unwrap();
                if t == Type::Bytes {
                    let data = self.copy_expr(&a.value);
                    let text = self.method_call(data, "decode", Vec::new(), a.value.span);
                    self.put_instead(a.value.id, text);
                } else if t != Type::Str && t != Type::Unknown {
                    self.diags.push(Diagnostic::new(format!("`json.loads` needs `str`, not `{}`", t.display()), a.value.span));
                }
                let wanted = wanted.map(|t| self.store.deep_resolve(&t));
                match wanted.filter(|t| !t.has_unresolved_var() && *t != Type::Unknown) {
                    None if !crate::types::big_ints() => {
                        self.has_any_type = true;
                        Type::Any
                    }
                    None => {
                        self.diags.push(
                            Diagnostic::new("the type of the value that `json` reads must be written", span)
                                .with_help("store it first: `data: dict[str, int] = json.loads(text)`; for values of several types, write `dict[str, int | str]`"),
                        );
                        Type::Unknown
                    }
                    Some(t) => {
                        if let Some(part) = not_json(&t, true) {
                            self.diags.push(
                                Diagnostic::new(format!("`json` can't read a `{}`", part.display()), span)
                                    .with_help("it reads `int`, `float`, `bool`, `str`, `None`, lists, and dicts with `str` keys"),
                            );
                        }
                        t
                    }
                }
            }
            COLUMNS => {
                let (a, t) = first.unwrap();
                let rows = self.iter_item(&t, a.value.span);
                let item = match self.store.deep_resolve(&rows) {
                    Type::Tuple(ts) => self.tuple_as_items(&ts, a.value.span),
                    t => self.iter_item(&t, a.value.span),
                };
                Type::List(Box::new(Type::List(Box::new(item))))
            }
            "zip" if args.len() > 2 => {
                let items = args.iter().zip(&tys).map(|(a, t)| self.iter_item(t, a.value.span)).collect();
                Type::List(Box::new(Type::Tuple(items)))
            }
            "zip" => {
                let (a, at) = first.unwrap();
                let (b, bt) = arg(1).unwrap();
                let x = self.iter_item(&at, a.value.span);
                let y = self.iter_item(&bt, b.value.span);
                Type::Zip(Box::new(x), Box::new(y))
            }
            "list" => {
                let item = match first {
                    Some((a, Type::Tuple(ts))) => self.tuple_as_items(&ts, a.value.span),
                    Some((a, t)) => self.iter_item(&t, a.value.span),
                    None => self.store.fresh_var(),
                };
                Type::List(Box::new(item))
            }
            "set" => {
                let Some((a, t)) = first else {
                    return Type::Set(Box::new(self.store.fresh_var()));
                };
                let item = match t {
                    Type::Tuple(ts) => self.tuple_as_items(&ts, a.value.span),
                    _ => self.iter_item(&t, a.value.span),
                };
                if !matches!(item, Type::Unknown | Type::Var(_)) && !self.is_key(&item) {
                    self.push_bad_key("set item", &item, args[0].span);
                }
                Type::Set(Box::new(item))
            }
            "dict" | "hashdict" => {
                let (k, v) = match first {
                    None => (self.store.fresh_var(), self.store.fresh_var()),
                    Some((_, Type::Dict(k, v))) => (*k, *v),
                    Some((a, t)) => match self.iter_item(&t, a.value.span) {
                        Type::Tuple(kv) if kv.len() == 2 => (kv[0].clone(), kv[1].clone()),
                        Type::Unknown => return Type::Unknown,
                        _ => {
                            bad_type(self, "a dict or a list of key and value pairs", a, &t);
                            return Type::Unknown;
                        }
                    },
                };
                if !matches!(k, Type::Unknown | Type::Var(_)) && !self.is_key(&k) {
                    self.push_bad_key("dict key", &k, args[0].span);
                }
                Type::Dict(Box::new(k), Box::new(v))
            }
            "open" => {
                let (a, t) = first.unwrap();
                if t == Type::Class("pathlib__Path".to_string()) {
                    let path = self.copy_expr(&a.value);
                    let path = self.hidden_call("str", vec![path]);
                    self.put_instead(a.value.id, path);
                } else {
                    self.check_arg_type("`open` path", a, &t, Type::Str);
                }
                match arg(1) {
                    Some((ma, _)) if is_binary_mode(&ma.value) => return Type::BinaryFile,
                    Some((ma, mt)) => self.check_arg_type("`open` mode", ma, &mt, Type::Str),
                    None => {}
                }
                Type::File
            }
            // Made by the compiler, always with a list and a number.
            AT_LEAST | EXACTLY | NO_NAMES => tys[0].clone(),
            UNPACK => match (tys[0].iter_item_type(), &args[1].value.kind) {
                (Some(item), ExprKind::Int(count)) => Type::Tuple(vec![item; *count as usize]),
                _ => Type::Unknown,
            },
            TYPE_NAME => Type::Str,
            NUMBER => match &args[0].value.kind {
                ExprKind::Str(op) if op != "/" && !tys[1..].contains(&Type::Float) => Type::union(vec![Type::Int, Type::Float]),
                _ => Type::Float,
            },
            TYPE_SHOWN => {
                let ty = self.store.deep_resolve(&tys[0]);
                let inner = if let Type::Optional(t) = &ty { t } else { &ty };
                let is_known = match inner {
                    Type::Class(c) | Type::GenericClass(c, _) => {
                        const SAME: [&str; 7] = ["collections__Counter", "collections__deque", "collections__defaultdict",
                            "datetime__datetime", "datetime__date", "datetime__timedelta", "datetime__time"];
                        let module = c.rsplit_once("__").map_or("", |(m, _)| m);
                        !crate::modules::is_rat_module(module) || SAME.contains(&c.as_str())
                    }
                    Type::File | Type::BinaryFile => false,
                    _ => true,
                };
                if !is_known {
                    let message = format!("can't show the type of a `{}`", inner.display());
                    self.diags.push(Diagnostic::new(message, args[0].value.span));
                }
                Type::Str
            }
            MERGE => self.merged_dict((args[0].value.span, &tys[0]), (args[1].value.span, &tys[1])),
            "ord" => {
                self.check_arg_type("`ord` argument", args.first().unwrap(), &tys[0], Type::Str);
                Type::Int
            }
            "chr" | "bin" | "oct" | "hex" | "pow" => {
                for (a, t) in args.iter().zip(&tys) {
                    if *t != Type::Bool {
                        self.check_arg_type(&format!("`{}` argument", name), a, t, Type::Int);
                    }
                }
                if name == "pow" { Type::Int } else { Type::Str }
            }
            "divmod" => {
                for (a, t) in args.iter().zip(&tys) {
                    match t {
                        Type::Int | Type::Float | Type::Bool | Type::Unknown => {}
                        Type::Var(_) => {
                            let _ = self.store.unify(t, &Type::Int);
                        }
                        _ => {
                            bad_type(self, "numbers", a, t);
                            return Type::Unknown;
                        }
                    }
                }
                let t = if tys.contains(&Type::Float) { Type::Float } else { Type::Int };
                Type::Tuple(vec![t.clone(), t])
            }
            "round" => {
                let (a, t) = first.unwrap();
                let digits = arg(1);
                if let Some((da, dt)) = &digits {
                    self.check_arg_type("`round` digits", da, dt, Type::Int);
                }
                match t {
                    Type::Float if digits.is_some() => Type::Float,
                    Type::Float | Type::Int | Type::Bool => Type::Int,
                    t if t.is_int_or_float() => if digits.is_some() { t } else { Type::Int },
                    Type::Unknown | Type::Var(_) => Type::Unknown,
                    _ => {
                        bad_type(self, "a number", a, &t);
                        Type::Unknown
                    }
                }
            }
            _ => Type::Unknown,
        }
    }

    /// The item type of `list(t)` or `set(t)` for a tuple `t`.
    pub(super) fn tuple_as_items(&mut self, ts: &[Type], span: Span) -> Type {
        let item = self.store.fresh_var();
        for t in ts {
            if let Err((a, b)) = self.store.unify(&item, t) {
                self.diags.push(Diagnostic::new(
                    format!(
                        "the items of this tuple have different types: `{}` and `{}`",
                        self.store.deep_resolve(&a).display(),
                        self.store.deep_resolve(&b).display()
                    ),
                    span,
                ));
                return Type::Unknown;
            }
        }
        self.store.deep_resolve(&item)
    }

    /// Checks that items can be put in order, by what `key` gives for each if there is one.
    pub(super) fn check_order_by(
        &mut self,
        what: &str,
        item: &Type,
        key: Option<&CallArg>,
        span: Span,
    ) {
        let Some(key) = key else {
            return self.check_orderable(what, item, span);
        };
        let ret = self.store.fresh_var();
        let hint = Type::Fn(vec![item.clone()], Box::new(ret.clone()));
        // `xs.sort` changes `xs` while the key may read it.
        let ft = self.check_direct(&key.value, &hint, what != "sort");
        if let Err((want, got)) = self.compat(&hint, &ft) {
            self.diags.push(
                Diagnostic::new(
                    format!(
                        "`{}` expected a `key` of type `{}`, got `{}`",
                        what,
                        self.store.deep_resolve(&want).display(),
                        self.store.deep_resolve(&got).display()
                    ),
                    key.value.span,
                )
                .with_help("`key` is a function that takes an item, e.g. `key=lambda x: x.name`"),
            );
            return;
        }
        self.check_orderable(what, &ret, key.value.span);
    }

    pub(super) fn check_min_max(
        &mut self,
        name: &str,
        args: &[CallArg],
        tys: &[Type],
        key: Option<&CallArg>,
        span: Span,
    ) -> Type {
        match args {
            [] => {
                self.diags.push(Diagnostic::new(
                    format!("`{}` expects at least 1 argument, got 0", name),
                    span,
                ));
                Type::Unknown
            }
            [a] => {
                let item = match &tys[0] {
                    t @ (Type::Int | Type::Float | Type::Bool) => {
                        self.diags.push(
                            Diagnostic::new(
                                format!("`{}` is not iterable", t.display()),
                                a.value.span,
                            )
                            .with_help(format!(
                                "`{}` takes a list, or two or more values",
                                name
                            )),
                        );
                        return Type::Unknown;
                    }
                    t => self.iter_item(t, a.value.span),
                };
                self.check_order_by(name, &item, key, a.value.span);
                if let Type::Var(_) = item {
                    // The item type of a list that is always empty doesn't matter.
                    self.pending_defaults.push((self.cur_fn_id, item.clone()));
                }
                item
            }
            _ => {
                let is_num = |t: &Type| matches!(t, Type::Int | Type::Float | Type::Bool);
                let mut best = tys[0].clone();
                for (a, t) in args.iter().zip(tys).skip(1) {
                    let cur = self.store.deep_resolve(&best);
                    let t = self.store.deep_resolve(t);
                    if is_num(&cur) && is_num(&t) {
                        if cur != t {
                            best = if cur == Type::Float || t == Type::Float {
                                Type::Float
                            } else {
                                Type::Int
                            };
                        }
                    } else if self.store.unify(&cur, &t).is_err() {
                        self.diags.push(Diagnostic::new(
                            format!("can't compare `{}` and `{}`", cur.display(), t.display()),
                            a.value.span,
                        ));
                        return Type::Unknown;
                    }
                }
                let best = self.store.deep_resolve(&best);
                self.check_order_by(name, &best, key, args[0].value.span);
                self.store.deep_resolve(&best)
            }
        }
    }
}

/// The part of `t` that JSON can't hold, or can't give back if it `reads`.
fn not_json(t: &Type, reads: bool) -> Option<&Type> {
    match t {
        Type::Int | Type::Float | Type::Bool | Type::Str | Type::None | Type::Any | Type::Unknown | Type::Var(_) => None,
        Type::Optional(t) | Type::List(t) => not_json(t, reads),
        Type::Items(t) if !reads => not_json(t, reads),
        Type::Tuple(ts) if !reads && (1..=8).contains(&ts.len()) => ts.iter().find_map(|t| not_json(t, reads)),
        Type::Union(ts) => ts.iter().find_map(|t| not_json(t, reads)),
        Type::Dict(k, v) => match &**k {
            Type::Str | Type::Unknown | Type::Var(_) => not_json(v, reads),
            Type::Int | Type::Float | Type::Bool if !reads => not_json(v, reads),
            _ => Some(t),
        },
        t => Some(t),
    }
}

/// Can `json.dumps` write a value of this type?
pub fn is_json(t: &Type) -> bool {
    not_json(t, false).is_none()
}
