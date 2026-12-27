//! Checking built-in functions and the methods of built-in types.

use super::*;
use crate::parser::{AT_LEAST, EXACTLY, MERGE, NO_NAMES, SET_SLICE, SHOW_REPR, SHOW_STR, UNPACK};

impl<'a> Checker<'a> {
    /// Checks an argument that is stored in or looked up in a container of `want` items.
    pub(super) fn check_item_arg(&mut self, arg: &CallArg, want: &Type) {
        let got = self.check_stored(&arg.value, Some(want));
        self.check_assign_compat(want, &got, &arg.value, None);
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
            Type::Dict(_, _) | Type::HashDict(_, _) => ("dict", DICT_METHODS),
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
        if !known.contains(&method) && method != SET_SLICE {
            for a in args {
                self.check_expr(&a.value, None, false);
            }
            self.diags.push(
                Diagnostic::new(format!("`{}` has no method `{}`", kind, method), span)
                    .with_help(format!("supported {} methods: {}", kind, known.join(", "))),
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
            ("list", SET_SLICE) => (&["", "", ""], 3),
            ("dict", "get") => (&["", ""], 1),
            ("dict", "pop" | "update") => (&[""], 1),
            (
                "set",
                "add" | "remove" | "discard" | "union" | "intersection" | "difference" | "issubset"
                | "issuperset",
            ) => (&[""], 1),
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
            Type::Dict(k, v) | Type::HashDict(k, v) => match method {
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
                            if matches!(val, Type::Optional(_)) {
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
                        if !matches!(ty, Type::Dict(..) | Type::HashDict(..) | Type::Unknown) {
                            let message = format!("`update` needs a dict, not `{}`", ty.display());
                            self.diags.push(Diagnostic::new(message, args[0].value.span));
                        } else {
                            self.merged_dict((span, recv_ty), (args[0].value.span, &ty));
                        }
                    }
                    Type::None
                }
                "pop" => {
                    if ok {
                        self.check_item_arg(&args[0], k);
                    }
                    self.store.resolve(v)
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
                            && !item.is_valid_dict_key()
                        {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "set item must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                                    item.display()
                                ),
                                args[0].value.span,
                            ));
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
                    if method.starts_with("is") {
                        Type::Bool
                    } else {
                        recv_ty.clone()
                    }
                }
            },
            _ => Type::Unknown,
        }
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
            if !matches!(ty, Type::Dict(..) | Type::HashDict(..)) {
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
            Type::List(t) | Type::Optional(t) => self.unordered_part(t),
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
            | Type::Dict(_, _) | Type::HashDict(_, _)
            | Type::Fn(_, _)
            | Type::File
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
        let r = self.store.deep_resolve(ty);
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
            _ => name,
        };
        let orders = matches!(name, "sorted" | "min" | "max");
        let tys: Vec<Type> = args
            .iter()
            .map(|a| {
                if orders && a.name.as_deref() == Some("key") {
                    // Checked once the type of the items is known.
                    return Type::Unknown;
                }
                let t = self.check_expr(&a.value, None, false);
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
            "print" => Type::None,
            "len" | "int" => Type::Int,
            "range" => Type::Range,
            "str" | "repr" | "input" => Type::Str,
            "float" => Type::Float,
            "bool" | "any" | "all" => Type::Bool,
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
            "str" | "bool" | "input" | "list" | "set" | "dict" | "hashdict" => (&[""], 0),
            "sum" => (&["", "start"], 1),
            "sorted" => (&["", "*key", "*reverse"], 1),
            "enumerate" => (&["", "start"], 1),
            "zip" => (&["", ""], 2),
            "round" => (&["", "ndigits"], 1),
            "repr" => (&[""], 1),
            "ord" | "chr" | "bin" | "oct" | "hex" => (&[""], 1),
            "pow" => (&["", "", ""], 2),
            "divmod" | AT_LEAST | EXACTLY | MERGE | UNPACK => (&["", ""], 2),
            NO_NAMES => (&["", "", ""], 3),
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
                    Type::Str | Type::Range | Type::Tuple(_) | Type::Unknown | Type::Var(_) => {}
                    Type::List(_)
                    | Type::Set(_)
                    | Type::Dict(_, _) | Type::HashDict(_, _)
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
                Type::Gen(Box::new(self.iter_item(&t, a.value.span)))
            }
            "next" => {
                let (a, t) = first.unwrap();
                let is_lazy = matches!(a.value.kind, ExprKind::Generator { .. });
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
            "sum" => {
                let (a, t) = first.unwrap();
                let item = self.iter_item(&t, a.value.span);
                let start = arg(1);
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
                    Type::Enumerate(_) | Type::Zip(_, _) | Type::Reversed(_) | Type::File => {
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
                if !matches!(item, Type::Unknown | Type::Var(_)) && !item.is_valid_dict_key() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "set item must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                            item.display()
                        ),
                        args[0].span,
                    ));
                }
                Type::Set(Box::new(item))
            }
            "dict" | "hashdict" => {
                let (k, v) = match first {
                    None => (self.store.fresh_var(), self.store.fresh_var()),
                    Some((_, Type::Dict(k, v) | Type::HashDict(k, v))) => (*k, *v),
                    Some((a, t)) => match self.iter_item(&t, a.value.span) {
                        Type::Tuple(kv) if kv.len() == 2 => (kv[0].clone(), kv[1].clone()),
                        Type::Unknown => return Type::Unknown,
                        _ => {
                            bad_type(self, "a dict or a list of key and value pairs", a, &t);
                            return Type::Unknown;
                        }
                    },
                };
                if !matches!(k, Type::Unknown | Type::Var(_)) && !k.is_valid_dict_key() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "dict key must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                            k.display()
                        ),
                        args[0].span,
                    ));
                }
                dict_type(name == "hashdict", k, v)
            }
            "open" => {
                let (a, t) = first.unwrap();
                self.check_arg_type("`open` path", a, &t, Type::Str);
                if let Some((ma, mt)) = arg(1) {
                    self.check_arg_type("`open` mode", ma, &mt, Type::Str);
                }
                Type::File
            }
            // Made by the compiler, always with a list and a number.
            AT_LEAST | EXACTLY | NO_NAMES => tys[0].clone(),
            UNPACK => match (tys[0].iter_item_type(), &args[1].value.kind) {
                (Some(item), ExprKind::Int(count)) => Type::Tuple(vec![item; *count as usize]),
                _ => Type::Unknown,
            },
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
        let ft = self.check_expr(&key.value, Some(&hint), false);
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
