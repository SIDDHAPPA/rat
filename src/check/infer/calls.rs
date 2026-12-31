//! Checking calls of functions, constructors and methods.

use super::*;
use crate::check::bytes_methods::{bytes_function, is_binary_mode, TO_BYTES};
use crate::parser::{AT_LEAST, COLUMNS, EXCEPTION, EXACTLY, FOLD, FORMAT, JSON_DUMPS, JSON_LOADS, MERGE, NAMED_STAR, NO_NAMES, NUMBER, TYPE_NAME, TYPE_SHOWN, UNPACK, YIELD};
use crate::modules::{requests_help, PROD, PROD_FLOAT, WHOLE_STATISTICS};

/// The class of what the functions of `requests` return.
pub(super) const RESPONSE: &str = "requests__Response";
const HEADERS: &str = "requests__Headers";

impl<'a> Checker<'a> {
    pub(super) fn check_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        if matches!(&callee.kind, ExprKind::Name(n) if n == "functools__partial") {
            let message = "`functools.partial` only works with a function made with `def` in Rat";
            self.diags.push(
                Diagnostic::new(message, span)
                    .with_help("the arguments can't have calls in them; you can also write a `lambda`"),
            );
            return Type::Unknown;
        }
        if args.iter().any(|a| star::operand(&a.value).is_some()) {
            return self.check_star_call(call_id, callee, args, span);
        }
        if let Some(args) = self.collect_rest(callee, args) {
            return self.check_changed_call(call_id, callee, args, span);
        }
        let has_named_star = args.iter().any(|a| a.name.as_deref() == Some(NAMED_STAR));
        if has_named_star || !self.named_rest_params.is_empty() {
            match self.collect_named(callee, args) {
                Ok(Some(args)) => return self.check_changed_call(call_id, callee, args, span),
                Err(()) => return Type::Unknown,
                Ok(None) => {}
            }
        }
        let errors_before = self.diags.len();
        let needed = self.needed_fields(callee);
        let ty = self.check_call_kind(call_id, callee, args, span);
        if let Some((path, _)) = needed.iter().find(|f| !self.cur_narrowed.contains(f)) {
            self.diags.push(
                Diagnostic::new(
                    format!("an argument of this call may change `{}` to None", path),
                    span,
                )
                .with_help("store the argument in a variable before the `is not None` check"),
            );
        }
        self.lose_facts_in_call(callee, args);
        if let Some(CallArg { value, .. }) = args.first() {
            if matches!(value.kind, ExprKind::Generator { .. }) && !self.typed.operator_calls.contains_key(&value.id) {
                let reads_items = match self.typed.call_info.get(&call_id).map(|c| &c.kind) {
                    Some(CallKind::Builtin(f)) => matches!(
                        f.as_str(),
                        "sum" | "min" | "max" | "sorted" | "list" | "set" | "dict" | "hashdict" | "bytes"
                            | "any" | "all" | "next" | "iter"
                    ),
                    Some(CallKind::BuiltinMethod { method }) => {
                        matches!(method.as_str(), "join" | "extend")
                    }
                    _ => false,
                };
                let is_replaced = self.typed.operator_calls.contains_key(&call_id);
                if !reads_items && !is_replaced && self.diags.len() == errors_before {
                    self.diags.push(
                        Diagnostic::new("a generator isn't supported here", value.span)
                            .with_help("make it a list: put `[` and `]` around it"),
                    );
                }
            }
        }
        let positional_only = match self.typed.call_info.get(&call_id).map(|c| &c.kind) {
            Some(CallKind::Builtin(f)) => {
                matches!(f.as_str(), "map" | "filter" | "gather" | "sleep_ms")
            }
            Some(
                CallKind::IsInstance { .. }
                | CallKind::MutexNew
                | CallKind::MutexSet
                | CallKind::MathFn(_)
                | CallKind::FileMethod(_)
                | CallKind::OsFn(_)
                | CallKind::SysFn(_),
            ) => true,
            _ => false,
        };
        if positional_only && self.diags.len() == errors_before {
            let name = match &callee.kind {
                ExprKind::Name(n) | ExprKind::Attr { name: n, .. } => n.clone(),
                _ => "this function".to_string(),
            };
            if let Some((kw, a)) = args.iter().find_map(|a| Some((a.name.clone()?, a))) {
                self.push_no_keyword(&name, &kw, a.span);
            }
        }
        ty
    }

    pub(super) fn check_call_kind(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        if let Some(ty) = self.check_python_call(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_fromkeys(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_dataclass_call(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_whole_statistics(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_float_prod(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_requests_method(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_process_call(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ty) = self.check_database_method(call_id, callee, args, span) {
            return ty;
        }
        // Method call, math.fn call, or Enum.Variant(...) constructor call
        if let ExprKind::Attr { value, name } = &callee.kind {
            if let ExprKind::Name(obj_name) = &value.kind {
                if self.typed.imports.math_alias.as_deref() == Some(obj_name.as_str()) {
                    return self.check_math_call(call_id, name, args, span);
                }
                if self.is_os(obj_name) {
                    return self.check_os_call(call_id, name, args, span);
                }
                if self.typed.imports.sys_alias.as_deref() == Some(obj_name.as_str()) {
                    return self.check_sys_call(call_id, name, args, span);
                }
                if self.lookup_declared(obj_name).is_none() {
                    if let Some(ei) = self.typed.enums.get(obj_name).cloned() {
                        return self.check_enum_variant_call(call_id, &ei, None, name, args, span);
                    }
                }
            } else if matches!(&value.kind, ExprKind::Attr { value: v, name: n }
                if n == "path" && matches!(&v.kind, ExprKind::Name(os) if self.is_os(os)))
            {
                if name == "exists" {
                    return self.check_os_call(call_id, name, args, span);
                }
                self.diags.push(
                    Diagnostic::new(format!("`os.path` has no function `{}`", name), span)
                        .with_help("supported os.path functions: exists"),
                );
                return Type::Unknown;
            } else if let ExprKind::Index { value: ev, index } = &value.kind {
                if let ExprKind::Name(ename) = &ev.kind {
                    if self.lookup_declared(ename).is_none() {
                        if let Some(ei) = self.typed.enums.get(ename).cloned() {
                            let raw: Vec<&Expr> = match &index.kind {
                                ExprKind::Tuple(elts) => elts.iter().collect(),
                                _ => vec![index.as_ref()],
                            };
                            let targs: Vec<Type> =
                                raw.iter().map(|a| self.expr_to_type(a)).collect();
                            return self.check_enum_variant_call(
                                call_id,
                                &ei,
                                Some(targs),
                                name,
                                args,
                                span,
                            );
                        }
                    }
                }
            }
            if let (ExprKind::Str(template), "format") = (&value.kind, name.as_str()) {
                self.check_expr(value, None, false);
                return self.check_format_call(call_id, template, value.span, args);
            }
            let recv_ty = self.check_expr(value, None, false);
            let rr = self.store.deep_resolve(&recv_ty);
            if let Type::Class(cn) | Type::GenericClass(cn, _) | Type::Enum(cn, _) = &rr {
                let function = crate::lift::method_fn(cn, name);
                if self.typed.func_sigs.contains_key(&function) {
                    return self.check_lifted_call(call_id, callee, value, function, args, span);
                }
            }
            if let Some(ty) = self.check_any_method(call_id, (value, &rr), name, args, span) {
                return ty;
            }
            if let Some(ty) = self.check_tuple_method(call_id, (value, &rr), name, args, span) {
                return ty;
            }
            if let Some(ty) = self.check_counts_method(call_id, (value, &rr), name, args, span) {
                return ty;
            }
            if let Some(ty) = self.check_inner_method(call_id, (value, &rr), name, args, span) {
                return ty;
            }
            if let Type::Class(cn) = &rr {
                if let Some(function) = self.static_method(cn, name) {
                    let what = match function {
                        _ if !matches!(value.kind, ExprKind::Name(_)) => Some("store the object in a variable first"),
                        Ok(_) => None,
                        Err(()) => Some("write the name of the class instead of the object"),
                    };
                    if let (Ok(function), None) = (&function, what) {
                        let callee = Expr { kind: ExprKind::Name(function.clone()), ..callee.clone() };
                        return self.check_changed_call(call_id, &callee, args.to_vec(), span);
                    }
                    let message = format!("`{}` doesn't belong to an object, so it can't be called like this", name);
                    self.diags.push(Diagnostic::new(message, callee.span).with_help_from(what.map(String::from)));
                    return Type::Unknown;
                }
            }
            match rr {
                Type::Class(cn) | Type::GenericClass(cn, _)
                    if self.is_callable_field(&cn, name) =>
                {
                    let ct = self.check_expr(callee, None, false);
                    let rc = self.store.deep_resolve(&ct);
                    return self.check_callable_value_call(call_id, callee, rc, args, span);
                }
                Type::Class(cn) if cn == "pathlib__Path" && name == "open" && args.iter().any(|a| is_binary_mode(&a.value)) => {
                    // `open(str(path), "rb")`, which gives another type than for text.
                    let path = self.copy_expr(value);
                    let path = self.hidden_call("str", vec![path]);
                    let mut new = self.hidden_call("open", vec![path]);
                    if let ExprKind::Call { args: all, .. } = &mut new.kind {
                        all.extend(args.iter().map(|a| CallArg { value: self.copy_expr(&a.value), ..a.clone() }));
                    }
                    return self.put_instead(call_id, new);
                }
                Type::Class(cn) => {
                    return self.check_class_method_call(call_id, &cn, None, name, args, span);
                }
                Type::GenericClass(cn, targs) => {
                    return self.check_class_method_call(
                        call_id,
                        &cn,
                        Some(&targs),
                        name,
                        args,
                        span,
                    );
                }
                Type::Enum(en, targs) => {
                    return self.check_enum_method_call(call_id, &en, &targs, name, args, span);
                }
                Type::Protocol(pname) => {
                    return self.check_protocol_method_call(call_id, &pname, name, args, span);
                }
                Type::Param(tp) => {
                    if let Some(pname) = self.cur_type_param_bounds.get(&tp).filter(|p| self.typed.protocols.contains_key(*p)).cloned() {
                        return self.check_protocol_method_call(call_id, &pname, name, args, span);
                    }
                    self.diags.push(Diagnostic::new(
                        format!("`{}` has no method `{}`", tp, name),
                        callee.span,
                    ));
                    return Type::Unknown;
                }
                Type::List(_) | Type::Set(_) | Type::Str | Type::Bytes | Type::Dict(_, _) => {
                    if let Some(ty) = self.check_with_items(call_id, (value, &rr), name, args, span) {
                        return ty;
                    }
                    return self.check_builtin_method_call(call_id, &rr, name, args, span);
                }
                Type::BinaryFile => {
                    if let ("writelines", [lines]) = (name.as_str(), args) {
                        return self.check_write_lines(call_id, value, &lines.value, span);
                    }
                    return self.check_binary_file_call(call_id, name, args, span);
                }
                Type::File => {
                    if let ("writelines", [lines]) = (name.as_str(), args) {
                        return self.check_write_lines(call_id, value, &lines.value, span);
                    }
                    return self.check_file_method_call(call_id, name, args, span);
                }
                Type::Task(inner) => {
                    if name == "join" {
                        if !args.is_empty() {
                            self.diags.push(Diagnostic::new("`join` takes no arguments", span));
                        }
                        self.typed.call_info.insert(
                            call_id,
                            CallInfo {
                                kind: CallKind::TaskJoin,
                                arg_map: Vec::new(),
                            },
                        );
                        return *inner;
                    }
                    self.diags.push(Diagnostic::new(
                        format!("`Task` has no method `{}` (use `join` or `await`)", name),
                        callee.span,
                    ));
                    return Type::Unknown;
                }
                Type::Mutex(inner) => {
                    if name == "get" {
                        if !args.is_empty() {
                            self.diags.push(Diagnostic::new("`get` takes no arguments", span));
                        }
                        self.typed.call_info.insert(
                            call_id,
                            CallInfo {
                                kind: CallKind::MutexGet,
                                arg_map: Vec::new(),
                            },
                        );
                        return *inner;
                    }
                    if name == "set" {
                        if args.len() != 1 {
                            self.diags.push(Diagnostic::new("`set` expects 1 argument", span));
                        } else {
                            let vt = self.check_expr(&args[0].value, Some(&inner), false);
                            self.check_assign_compat(&inner, &vt, &args[0].value, None);
                        }
                        self.typed.call_info.insert(
                            call_id,
                            CallInfo {
                                kind: CallKind::MutexSet,
                                arg_map: (0..args.len()).map(Some).collect(),
                            },
                        );
                        return Type::None;
                    }
                    self.diags.push(Diagnostic::new(
                        format!("`Mutex` has no method `{}` (supported: get, set)", name),
                        callee.span,
                    ));
                    return Type::Unknown;
                }
                Type::Int if name == TO_BYTES => {
                    let (_, spec) = bytes_function(TO_BYTES).unwrap();
                    let kind = CallKind::BuiltinMethod { method: name.clone() };
                    return self.check_table_call(call_id, name, kind, &spec, args, span);
                }
                Type::Float | Type::Int => {
                    let ret = match (&rr, name.as_str()) {
                        (Type::Int, "bit_length" | "bit_count") => Some(Type::Int),
                        (Type::Float, "is_integer") => Some(Type::Bool),
                        _ => None,
                    };
                    if let (Some(ret), true) = (ret, args.is_empty()) {
                        let kind = CallKind::BuiltinMethod { method: name.clone() };
                        self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: Vec::new() });
                        return ret;
                    }
                    // Convenience: support `.sqrt()`? Keep strict unless in math.
                    self.diags.push(Diagnostic::new(
                        format!("`{}` has no method `{}`", rr.display(), name),
                        callee.span,
                    ));
                    return Type::Unknown;
                }
                Type::Unknown => return Type::Unknown,
                Type::Optional(inner) => {
                    let mut d = Diagnostic::new(
                        format!("`{}` has no method `{}`", Type::Optional(inner).display(), name),
                        callee.span,
                    );
                    d = d.with_help_from(self.none_help(value));
                    self.diags.push(d);
                    return Type::Unknown;
                }
                other => {
                    let d = Diagnostic::new(
                        format!("`{}` has no method `{}`", other.display(), name),
                        callee.span,
                    );
                    self.diags.push(d.with_help_from(union_help(value, &other)));
                    return Type::Unknown;
                }
            }
        }

        // Explicit generic class instantiation: `Box[int](42)` or `Pair[int, str](1, "a")`.
        if let ExprKind::Index { value, index } = &callee.kind {
            if let ExprKind::Name(cname) = &value.kind {
                if let Some(ci) = self.typed.classes.get(cname).cloned() {
                    if !ci.type_params.is_empty() {
                        let raw_args: Vec<&Expr> = match &index.kind {
                            ExprKind::Tuple(elts) => elts.iter().collect(),
                            _ => vec![index.as_ref()],
                        };
                        if raw_args.len() != ci.type_params.len() {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "`{}` expects {} type argument(s), got {}",
                                    cname,
                                    ci.type_params.len(),
                                    raw_args.len()
                                ),
                                callee.span,
                            ));
                            return Type::Unknown;
                        }
                        let mut explicit_tys = Vec::new();
                        for ra in raw_args {
                            explicit_tys.push(self.expr_to_type(ra));
                        }
                        return self.check_class_constructor(
                            call_id,
                            &ci,
                            Some(explicit_tys),
                            args,
                            span,
                        );
                    }
                }
            }
        }

        // Direct call by name (or calling a local/param Callable value or arbitrary Fn expression)
        let name = match &callee.kind {
            ExprKind::Name(n) => {
                if self.lookup_declared(n).is_some() {
                    let ct = self.check_expr(callee, None, false);
                    let rd = self.store.deep_resolve(&ct);
                    return self.check_callable_value_call(call_id, callee, rd, args, span);
                }
                n.clone()
            }
            _ => {
                let ct = self.check_expr(callee, None, false);
                let rc = self.store.deep_resolve(&ct);
                return self.check_callable_value_call(call_id, callee, rc, args, span);
            }
        };
        let name = &name;

        // 1. `from math|os|sys import fn`
        if let Some(math_name) = self.typed.imports.math_from.get(name).cloned() {
            return self.check_math_call(call_id, &math_name, args, span);
        }
        if let Some(os_name) = self.typed.imports.os_from.get(name).cloned() {
            return self.check_os_call(call_id, &os_name, args, span);
        }
        if let Some(sys_name) = self.typed.imports.sys_from.get(name).cloned() {
            return self.check_sys_call(call_id, &sys_name, args, span);
        }

        // 2. User function
        if self.typed.func_sigs.contains_key(name) {
            self.ensure_checked(name, span);
            let sig = self.typed.func_sigs.get(name).unwrap().clone();
            if sig.type_params.is_empty() {
                let arg_map = self.match_args(&sig.name, &sig.params, args, span);
                let kind = if let Some(rp) = &sig.extern_rust_path {
                    CallKind::ExternFn {
                        rust_path: rp.clone(),
                    }
                } else {
                    CallKind::UserFn(name.clone())
                };
                self.typed.call_info.insert(
                    call_id,
                    CallInfo { kind, arg_map },
                );
                let ret_ty = self.store.deep_resolve(&sig.ret);
                return if sig.is_async {
                    Type::Task(Box::new(ret_ty))
                } else {
                    ret_ty
                };
            } else {
                let mut subst: HashMap<String, Type> = HashMap::new();
                for tp in &sig.type_params {
                    subst.insert(tp.name.clone(), self.store.fresh_var());
                }
                let inst_params: Vec<ParamInfo> = sig
                    .params
                    .iter()
                    .map(|p| ParamInfo {
                        name: p.name.clone(),
                        ty: subst_type_params(&p.ty, &subst),
                        default: p.default.clone(),
                        takes_items: p.takes_items,
                    })
                    .collect();
                let inst_ret = subst_type_params(&sig.ret, &subst);
                let arg_map = self.match_args(&sig.name, &inst_params, args, span);
                self.check_type_param_bounds(&sig.type_params, &subst, span);
                self.typed.call_info.insert(
                    call_id,
                    CallInfo {
                        kind: CallKind::UserFn(name.clone()),
                        arg_map,
                    },
                );
                let ret_ty = self.store.deep_resolve(&inst_ret);
                return if sig.is_async {
                    Type::Task(Box::new(ret_ty))
                } else {
                    ret_ty
                };
            }
        }

        // 3. Class constructor
        if let (Some(e), [a]) = (self.enum_name(callee), args) {
            let by_value = crate::enums::by_value(e);
            if let Some(ty) = self.check_enum_function(call_id, Some(by_value), &a.value) {
                return ty;
            }
        }
        if let Some(ty) = self.check_counter_of_dict(call_id, callee, args, span) {
            return ty;
        }
        if let Some(ci) = self.typed.classes.get(name).cloned() {
            return self.check_class_constructor(call_id, &ci, None, args, span);
        }

        // 4. Builtin function
        if name == "isinstance" {
            if args.len() != 2 {
                self.diags.push(Diagnostic::new(
                    "`isinstance` expects 2 arguments (value, ClassName)",
                    span,
                ));
                return Type::Bool;
            }
            if let Some(ty) = self.check_python_isinstance(call_id, args, span) {
                return ty;
            }
            let ty = self.check_expr(&args[0].value, None, false);
            if let Type::Param(p) = self.store.deep_resolve(&ty) {
                self.diags.push(Diagnostic::new(
                    format!("`isinstance` can't check a `{}`, as that is a type parameter", p),
                    args[0].span,
                ));
            }
            let mut targets = Vec::new();
            if self.instance_targets(&args[1].value, &mut targets) {
                let kind = CallKind::IsInstance { targets };
                self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: vec![Some(0)] });
            }
            return Type::Bool;
        }
        if name == "spawn" {
            if args.is_empty() {
                self.diags.push(Diagnostic::new(
                    "`spawn` expects a function name followed by its arguments",
                    span,
                ));
                return Type::Unknown;
            }
            let ExprKind::Name(target_fn) = &args[0].value.kind else {
                self.diags.push(Diagnostic::new(
                    "`spawn` first argument must be a function name",
                    args[0].span,
                ));
                return Type::Unknown;
            };
            let target_fn = target_fn.clone();
            if !self.typed.func_sigs.contains_key(&target_fn) {
                self.diags.push(Diagnostic::new(
                    format!("unknown function `{}`", target_fn),
                    args[0].span,
                ));
                return Type::Unknown;
            }
            self.ensure_checked(&target_fn, args[0].span);
            let sig = self.typed.func_sigs.get(&target_fn).unwrap().clone();
            if sig.is_async {
                self.diags.push(Diagnostic::new(
                    format!("`{}` is `async def`; call it directly or `await` it instead of `spawn`", target_fn),
                    args[0].span,
                ));
                return Type::Task(Box::new(self.store.deep_resolve(&sig.ret)));
            }
            let rest = &args[1..];
            let arg_map = self.match_args(&target_fn, &sig.params, rest, span);
            let shifted: Vec<Option<usize>> = arg_map.into_iter().map(|o| o.map(|i| i + 1)).collect();
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Spawn(target_fn),
                    arg_map: shifted,
                },
            );
            return Type::Task(Box::new(self.store.deep_resolve(&sig.ret)));
        }
        if name == "Mutex" {
            if args.len() != 1 {
                self.diags.push(Diagnostic::new(
                    "`Mutex` expects 1 initial value argument",
                    span,
                ));
                return Type::Unknown;
            }
            let vt = self.check_expr(&args[0].value, None, false);
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::MutexNew,
                    arg_map: vec![Some(0)],
                },
            );
            return Type::Mutex(Box::new(self.store.deep_resolve(&vt)));
        }
        if name == "gather" {
            if args.len() != 1 {
                self.diags.push(Diagnostic::new(
                    "`gather` expects 1 argument (a list of Tasks)",
                    span,
                ));
                return Type::Unknown;
            }
            let lt = self.check_expr(&args[0].value, None, false);
            let rlt = self.store.deep_resolve(&lt);
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Builtin("gather".into()),
                    arg_map: vec![Some(0)],
                },
            );
            return match rlt {
                Type::List(inner) => match *inner {
                    Type::Task(t) => Type::List(t),
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`gather` expects `list[Task[T]]`, got `list[{}]`", other.display()),
                            args[0].span,
                        ));
                        Type::Unknown
                    }
                },
                Type::Unknown => Type::Unknown,
                other => {
                    self.diags.push(Diagnostic::new(
                        format!("`gather` expects `list[Task[T]]`, got `{}`", other.display()),
                        args[0].span,
                    ));
                    Type::Unknown
                }
            };
        }
        if name == YIELD {
            let want = self.cur_yield_ty.clone().unwrap_or(Type::Unknown);
            let hint = Some(self.store.deep_resolve(&want)).filter(|t| !t.has_unresolved_var());
            let got = self.check_stored(&args[0].value, hint.as_ref());
            if let Err((a, b)) = self.compat(&want, &got) {
                let (a, b) = (self.store.deep_resolve(&a), self.store.deep_resolve(&b));
                let msg = format!("this `yield` should give `{}`, not `{}`", a.display(), b.display());
                self.diags.push(Diagnostic::new(msg, args[0].span));
            }
            // The rest of the program runs until the next item is needed.
            self.lose_global_facts();
            let kind = CallKind::Builtin(YIELD.into());
            self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: vec![Some(0)] });
            return Type::None;
        }
        if name == "sleep_ms" {
            if args.len() != 1 {
                self.diags.push(Diagnostic::new("`sleep_ms` expects 1 argument", span));
            } else {
                let t = self.check_expr(&args[0].value, Some(&Type::Int), false);
                self.check_assign_compat(&Type::Int, &t, &args[0].value, None);
            }
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Builtin("sleep_ms".into()),
                    arg_map: (0..args.len()).map(Some).collect(),
                },
            );
            return Type::None;
        }
        if name == "map" {
            if args.len() != 2 {
                self.diags.push(Diagnostic::new(
                    "`map` expects 2 arguments: `map(fn, iterable)`",
                    span,
                ));
                return Type::Unknown;
            }
            let iter_ty = self.check_expr(&args[1].value, None, false);
            let iter_ty = self.as_iterable(&args[1].value, iter_ty);
            let ri = self.store.deep_resolve(&iter_ty);
            let Some(item_ty) = ri.iter_item_type() else {
                if ri != Type::Unknown {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` is not iterable", ri.display()),
                        args[1].span,
                    ));
                }
                return Type::Unknown;
            };
            let ret_var = self.store.fresh_var();
            let hint = Type::Fn(vec![item_ty], Box::new(ret_var.clone()));
            let ft = self.check_direct(&args[0].value, &hint, true);
            if let Err((a, b)) = self.compat(&hint, &ft) {
                self.diags.push(Diagnostic::new(
                    format!(
                        "`map` expected `{}`, got `{}`",
                        self.store.deep_resolve(&a).display(),
                        self.store.deep_resolve(&b).display()
                    ),
                    args[0].span,
                ));
            }
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Builtin("map".into()),
                    arg_map: vec![Some(0), Some(1)],
                },
            );
            return Type::List(Box::new(self.store.deep_resolve(&ret_var)));
        }
        if let (FOLD, [add, items, start]) = (name.as_str(), args) {
            let wanted = self.wanted_result.take();
            let total = self.check_expr(&start.value, wanted.as_ref(), false);
            let total = self.store.deep_resolve(&total);
            let items_ty = self.check_expr(&items.value, None, false);
            let items_ty = self.as_iterable(&items.value, items_ty);
            let item = self.store.deep_resolve(&items_ty).iter_item_type().unwrap_or(Type::Unknown);
            let hint = Type::Fn(vec![total.clone(), item], Box::new(total.clone()));
            self.check_direct(&add.value, &hint, true);
            let kind = CallKind::Builtin(FOLD.into());
            self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: vec![Some(0), Some(1), Some(2)] });
            return total;
        }
        if name == "filter" {
            if args.len() != 2 {
                self.diags.push(Diagnostic::new(
                    "`filter` expects 2 arguments: `filter(pred, iterable)`",
                    span,
                ));
                return Type::Unknown;
            }
            let iter_ty = self.check_expr(&args[1].value, None, false);
            let iter_ty = self.as_iterable(&args[1].value, iter_ty);
            let ri = self.store.deep_resolve(&iter_ty);
            let Some(item_ty) = ri.iter_item_type() else {
                if ri != Type::Unknown {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` is not iterable", ri.display()),
                        args[1].span,
                    ));
                }
                return Type::Unknown;
            };
            let hint = Type::Fn(vec![item_ty.clone()], Box::new(Type::Bool));
            let ft = self.check_direct(&args[0].value, &hint, true);
            if let Err((a, b)) = self.compat(&hint, &ft) {
                self.diags.push(Diagnostic::new(
                    format!(
                        "`filter` expected `{}`, got `{}`",
                        self.store.deep_resolve(&a).display(),
                        self.store.deep_resolve(&b).display()
                    ),
                    args[0].span,
                ));
            }
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::Builtin("filter".into()),
                    arg_map: vec![Some(0), Some(1)],
                },
            );
            return Type::List(Box::new(item_ty));
        }
        if let ("pow", [base, exponent]) = (name.as_str(), args) {
            // `pow(a, b)` is `a ** b`.
            if base.name.is_none() && exponent.name.is_none() {
                let (left, right) = (Box::new(base.value.clone()), Box::new(exponent.value.clone()));
                let power = Expr { id: call_id, kind: ExprKind::Binary { op: BinOp::Pow, left, right }, span };
                let ty = self.check_expr(&power, None, false);
                self.typed.operator_calls.entry(call_id).or_insert(power);
                return ty;
            }
        }
        if name.starts_with(crate::parser::ANY) {
            return self.check_any_call(call_id, name, args);
        }
        if BUILTIN_NAMES.contains(&name.as_str()) || matches!(name.as_str(), AT_LEAST | COLUMNS | EXACTLY | FORMAT | JSON_DUMPS | JSON_LOADS | MERGE | NO_NAMES | NUMBER | TYPE_NAME | TYPE_SHOWN | UNPACK) {
            return self.check_builtin_call(call_id, name, args, span);
        }

        if self.is_exception_class(name) {
            for a in args {
                self.check_expr(&a.value, None, false);
                if let Some(kw) = &a.name {
                    self.push_no_keyword(name, kw, a.span);
                }
            }
            let kind = CallKind::Builtin(format!("{}{}", EXCEPTION, name));
            self.typed.call_info.insert(call_id, CallInfo { kind, arg_map: (0..args.len()).map(Some).collect() });
            return Type::Exception;
        }

        if self.report_unreadable(name, span) {
            return Type::Unknown;
        }
        let mut cands: Vec<&str> = Vec::new();
        cands.extend(BUILTIN_NAMES.iter().copied());
        cands.extend(self.typed.func_sigs.keys().map(|s| s.as_str()).filter(|k| !k.contains("::")));
        cands.extend(self.typed.classes.keys().map(|s| s.as_str()));
        let mut d = Diagnostic::new(
            format!("unknown function `{}`", unmangle_display(name)),
            callee.span,
        );
        if name == "SystemExit" || name == "exit" || name == "quit" {
            d = d.with_help("write `import sys` and `sys.exit(...)`");
        } else if name.starts_with("itertools__") && name.ends_with("product") {
            d = d.with_help("it takes two or three lists, or one list and `repeat=2`");
        } else if name == "bytearray" || name == "memoryview" {
            d = d.with_help("use `bytes`, where `data += more` is fast, or a `list[int]` to change single bytes");
        } else if let Some(help) = name.strip_prefix("requests__").and_then(requests_help) {
            d = d.with_help(help);
        } else if let Some(import) = crate::modules::missing_import(name, false) {
            d = d.with_help(import);
        } else if let Some(s) = find_similar(name, cands) {
            d = d.with_help(format!("did you mean `{}`?", unmangle_display(s)));
        } else if !unmangle_display(name).contains('.') {
            let known: Vec<&str> = BUILTIN_NAMES.iter().copied().filter(|n| !n.starts_with("__")).collect();
            d = d.with_help(format!("supported builtins: {}", known.join(", ")));
        }
        self.diags.push(d);
        Type::Unknown
    }

    pub(super) fn match_args(
        &mut self,
        fn_name: &str,
        params: &[ParamInfo],
        args: &[CallArg],
        span: Span,
    ) -> Vec<Option<usize>> {
        self.match_args_of(fn_name, crate::modules::is_bundled_name(fn_name), params, args, span)
    }

    /// `is_std`: is it a function of a bundled module?
    fn match_args_of(
        &mut self,
        fn_name: &str,
        is_std: bool,
        params: &[ParamInfo],
        args: &[CallArg],
        span: Span,
    ) -> Vec<Option<usize>> {
        let new_params;
        let params = match self.found_fields.is_empty() {
            true => params,
            false => {
                new_params = params.iter().map(|p| ParamInfo { ty: self.open_param(&p.ty), ..p.clone() }).collect::<Vec<_>>();
                &new_params
            }
        };
        let mut map: Vec<Option<usize>> = vec![None; params.len()];
        let mut pos_idx = 0usize;
        let mut saw_kw = false;

        for (ai, arg) in args.iter().enumerate() {
            if let Some(kw) = &arg.name {
                saw_kw = true;
                if let Some(pi) = params.iter().position(|p| p.name == *kw) {
                    if map[pi].is_some() {
                        self.diags.push(Diagnostic::new(
                            format!("duplicate argument `{}` for `{}`", kw, fn_name),
                            arg.span,
                        ));
                    } else {
                        map[pi] = Some(ai);
                    }
                } else {
                    let mut d = Diagnostic::new(format!("`{}` has no parameter named `{}`", fn_name, kw), arg.span);
                    let is_request = fn_name.starts_with("requests.") || fn_name.starts_with("requests__");
                    if let Some(help) = requests_help(kw).filter(|_| is_request) {
                        d = d.with_help(help);
                    }
                    self.diags.push(d);
                }
            } else {
                if saw_kw {
                    self.diags.push(Diagnostic::new(
                        "positional argument cannot follow keyword argument",
                        arg.span,
                    ));
                    continue;
                }
                if pos_idx >= params.len() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "`{}` expects at most {} argument(s), got {}",
                            fn_name,
                            params.len(),
                            args.len()
                        ),
                        arg.span,
                    ));
                    continue;
                }
                map[pos_idx] = Some(ai);
                pos_idx += 1;
            }
        }

        for (pi, p) in params.iter().enumerate() {
            if map[pi].is_none() && p.default.is_none() {
                self.diags.push(Diagnostic::new(
                    format!("missing required argument `{}` for `{}`", p.name, fn_name),
                    span,
                ));
            }
        }

        let takes = params.iter().zip(&map).filter(|(p, _)| p.takes_items || matches!(p.ty, Type::Gen(_)));
        self.item_args.extend(takes.filter_map(|(_, ai)| Some(args[(*ai)?].value.id)));
        let mut given: Vec<(&Type, &Expr)> = params
            .iter()
            .zip(&map)
            .filter_map(|(p, ai)| Some((&p.ty, &args[(*ai)?].value)))
            .collect();
        // The other arguments can tell what a `lambda` gets.
        given.sort_by_key(|(t, e)| {
            let is_open = matches!(&e.kind, ExprKind::Lambda { params, .. } if params.iter().any(|p| p.ann.is_none()));
            (is_open || self.needs_lambda(e)) && t.has_unresolved_var()
        });
        // In `put(B(), xs)` with a `list[A]`, `T` has to come from `xs`. So if the arguments
        // don't fit in the order of the parameters, try plain `T` values last.
        let is_open = |t: &Type| matches!(self.store.deep_resolve(t), Type::Var(_));
        let (plain, mut last): (Vec<_>, Vec<_>) =
            given.iter().copied().partition(|(t, _)| !is_open(t));
        let start = (!plain.is_empty() && !last.is_empty()).then(|| self.clone());
        let errors = self.diags.len();
        self.check_args(&given, is_std);
        if let Some(start) = start.filter(|_| self.diags.len() > errors) {
            let mut reordered = plain;
            reordered.append(&mut last);
            let first_try = std::mem::replace(self, start);
            self.check_args(&reordered, is_std);
            if self.diags.len() > errors {
                *self = first_try;
            }
        }

        map
    }

    /// The type of a parameter for one call, which can tell what isn't known about it yet.
    fn open_param(&mut self, ty: &Type) -> Type {
        let mut ty = ty.clone();
        let bare: Vec<(String, Type)> =
            self.found_fields.iter().filter(|(id, _)| crate::bare::is_bare(id)).map(|(i, t)| (i.clone(), t.clone())).collect();
        for (id, old) in bare {
            let new = self.store.fresh_var();
            let opened = ty.replaced(&|t| (*t == old).then(|| new.clone()));
            if opened != ty {
                ty = opened;
                self.given_types.push((id, new));
            }
        }
        ty
    }

    /// `is_std`: is it a function of a bundled module?
    pub(super) fn check_args(&mut self, given: &[(&Type, &Expr)], is_std: bool) {
        for (want, arg) in given {
            let mut got = self.check_expr(arg, Some(want), false);
            if is_std || self.item_args.contains(&arg.id) {
                got = self.as_wanted(arg, want, got);
            }
            self.check_assign_compat(want, &got, arg, None);
            self.typed.arg_types.insert(arg.id, (*want).clone());
        }
    }

    /// `statistics.mean` of ints gives an `int` where it can, so it is another function.
    /// `statistics.stdev` and others make floats of ints.
    fn check_whole_statistics(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        const FLOAT: [&str; 4] =
            ["statistics__fmean", "statistics__geometric_mean", "statistics__stdev", "statistics__pstdev"];
        let ExprKind::Name(name) = &callee.kind else { return None };
        let has_whole = WHOLE_STATISTICS.contains(&name.as_str());
        let ([data], true) = (args, has_whole || FLOAT.contains(&name.as_str())) else { return None };
        let errors = self.diags.len();
        let ty = self.check_expr(&data.value, None, false);
        self.diags.truncate(errors);
        let is_whole = match self.store.deep_resolve(&ty).iter_item_type()? {
            Type::Int => has_whole,
            t if t.is_int_or_float() && name != "statistics__median" => false,
            _ => return None,
        };
        let name = if is_whole { format!("{}_whole", name) } else { name.clone() };
        let callee = Box::new(self.new_expr(ExprKind::Name(name), callee.span));
        let mut value = self.copy_expr(&data.value);
        if !is_whole {
            value = self.list_from(value, |this, x| this.hidden_call("float", vec![x]));
        }
        let args = vec![CallArg { name: data.name.clone(), value, span: data.span }];
        let call = self.new_expr(ExprKind::Call { callee, args }, span);
        Some(self.put_instead(call_id, call))
    }

    /// `math.prod` of floats, or with a float to start from, is another function.
    fn check_float_prod(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        if !matches!(&callee.kind, ExprKind::Name(n) if n == PROD) {
            return None;
        }
        let errors = self.diags.len();
        let has_float = args.iter().any(|a| {
            let ty = self.check_expr(&a.value, None, false);
            let ty = self.store.deep_resolve(&ty);
            ty == Type::Float || ty.iter_item_type() == Some(Type::Float)
        });
        self.diags.truncate(errors);
        if !has_float {
            return None;
        }
        let callee = Box::new(self.new_expr(ExprKind::Name(PROD_FLOAT.to_string()), callee.span));
        let args = args.iter().map(|a| CallArg { name: a.name.clone(), value: self.copy_expr(&a.value), span: a.span });
        let args = args.collect();
        let call = self.new_expr(ExprKind::Call { callee, args }, span);
        Some(self.put_instead(call_id, call))
    }

    /// In the module `requests`, `response.json()` is `json.loads(response.text)`, and
    /// `headers.get(name, default)` never gives None.
    fn check_requests_method(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        let ExprKind::Attr { value, name } = &callee.kind else { return None };
        let class = match (name.as_str(), args) {
            ("json", []) => RESPONSE,
            ("get", [first, second]) if first.name.is_none() && second.name.is_none() => HEADERS,
            _ => return None,
        };
        if !self.typed.classes.contains_key(class) {
            return None;
        }
        let wanted = self.wanted_result.clone();
        let errors = self.diags.len();
        let ty = self.check_expr(value, None, false);
        let ty = self.store.deep_resolve(&ty);
        self.diags.truncate(errors);
        self.wanted_result = wanted.clone();
        if !matches!(&ty, Type::Class(c) if c == class) {
            return None;
        }
        let response = self.copy_expr(value);
        if class == HEADERS {
            let args = args.iter().map(|a| self.copy_expr(&a.value)).collect();
            let call = self.method_call(response, "get_or", args, span);
            return Some(self.put_instead(call_id, call));
        }
        let text = self.new_expr(ExprKind::Attr { value: Box::new(response), name: "text".to_string() }, span);
        let loads = Box::new(self.new_expr(ExprKind::Name(JSON_LOADS.to_string()), span));
        let args = vec![CallArg { name: None, value: text, span }];
        let call = self.new_expr(ExprKind::Call { callee: loads, args }, span);
        let ty = self.check_expr(&call, wanted.as_ref(), false);
        self.typed.operator_calls.insert(call_id, call);
        Some(self.store.deep_resolve(&ty))
    }

    pub(super) fn check_math_call(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let fits = match name {
            "pow" => args.len() == 2,
            "log" => matches!(args.len(), 1 | 2),
            _ => args.len() == 1,
        };
        if !MATH_FUNCTIONS.contains(&name) {
            self.diags.push(Diagnostic::new(
                format!(
                    "unknown math function `{}` (supported: {})",
                    name,
                    MATH_FUNCTIONS.join(", ")
                ),
                span,
            ));
            return Type::Unknown;
        }
        if !fits {
            let expected = match name {
                "pow" => "2",
                "log" => "1 or 2",
                _ => "1",
            };
            self.diags.push(Diagnostic::new(
                format!(
                    "`math.{}` expects {} argument(s), got {}",
                    name,
                    expected,
                    args.len()
                ),
                span,
            ));
        }
        for a in args {
            let t = self.check_expr(&a.value, Some(&Type::Float), false);
            let t = self.out_of_any(&a.value, &Type::Float, t);
            let rt = self.store.deep_resolve(&t);
            if rt.is_int_or_float() {
                if matches!(name, "floor" | "ceil") {
                    let new = self.round_number(&a.value, name == "ceil");
                    return self.put_instead(call_id, new);
                }
                self.use_as_float(&a.value);
                continue;
            }
            if !rt.is_numeric() && rt != Type::Unknown {
                self.diags.push(Diagnostic::new(
                    format!("`math.{}` expects a number, got `{}`", name, rt.display()),
                    a.span,
                ));
            }
        }
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::MathFn(name.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        if matches!(name, "floor" | "ceil") {
            Type::Int
        } else {
            Type::Float
        }
    }

    pub(super) fn check_class_constructor(
        &mut self,
        call_id: NodeId,
        ci: &ClassInfo,
        explicit_targs: Option<Vec<Type>>,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let name = &ci.name;
        let is_abstract = |m: &&String| {
            self.fn_defs.get(&format!("{}::{}", name, m)).is_some_and(|f| crate::decorators::is_abstract(f))
        };
        if let Some(m) = ci.methods.iter().find(is_abstract) {
            let method = crate::members::original_names(m);
            self.diags.push(
                Diagnostic::new(format!("can't make a `{}`, as its method `{}` is abstract", name, method), span)
                    .with_help("make an object of a subclass that defines the method"),
            );
        }
        // `b: Box[int | str] = Box(1)`
        let explicit_targs = explicit_targs.or(match self.wanted_result.take().map(|t| t.not_none().clone()) {
            Some(Type::GenericClass(c, ts))
                if c == *name && ts.iter().any(holds_union) && !ts.iter().any(|t| t.has_unresolved_var()) =>
            {
                Some(ts)
            }
            _ => None,
        });
        let mut subst: HashMap<String, Type> = HashMap::new();
        let class_targs: Vec<Type> = if ci.type_params.is_empty() {
            Vec::new()
        } else if let Some(ets) = explicit_targs {
            for (tp, t) in ci.type_params.iter().zip(ets.iter()) {
                subst.insert(tp.name.clone(), t.clone());
            }
            ets
        } else {
            let mut vars = Vec::new();
            for tp in &ci.type_params {
                let v = self.store.fresh_var();
                subst.insert(tp.name.clone(), v.clone());
                vars.push(v);
            }
            vars
        };

        if ci.has_init {
            let key = format!("{}::__init__", name);
            self.ensure_checked(&key, span);
            let sig = self.typed.func_sigs.get(&key).unwrap().clone();
            let inst_params: Vec<ParamInfo> = if subst.is_empty() {
                sig.params.clone()
            } else {
                sig.params
                    .iter()
                    .map(|p| ParamInfo {
                        name: p.name.clone(),
                        ty: subst_type_params(&p.ty, &subst),
                        default: p.default.clone(),
                        takes_items: p.takes_items,
                    })
                    .collect()
            };
            let arg_map = self.match_args(name, &inst_params, args, span);
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::ClassInit(name.clone()),
                    arg_map,
                },
            );
        } else {
            let pseudo_params: Vec<ParamInfo> = ci
                .fields
                .iter()
                .map(|f| ParamInfo {
                    name: f.name.clone(),
                    ty: if subst.is_empty() {
                        f.ty.clone()
                    } else {
                        subst_type_params(&f.ty, &subst)
                    },
                    default: f.default.clone(),
                    takes_items: false,
                })
                .collect();
            let arg_map = self.match_args(name, &pseudo_params, args, span);
            self.typed.call_info.insert(
                call_id,
                CallInfo {
                    kind: CallKind::ClassFieldInit(name.clone()),
                    arg_map,
                },
            );
        }

        if !ci.type_params.is_empty() {
            self.check_type_param_bounds(&ci.type_params, &subst, span);
            let resolved: Vec<Type> = class_targs
                .iter()
                .map(|t| self.store.deep_resolve(t))
                .collect();
            Type::GenericClass(name.clone(), resolved)
        } else {
            Type::Class(name.clone())
        }
    }

    /// Does the class have a field `name` holding a function (and no method of that name)?
    pub(super) fn is_callable_field(&self, class_name: &str, name: &str) -> bool {
        !self
            .typed
            .func_sigs
            .contains_key(&format!("{}::{}", class_name, name))
            && self.typed.classes.get(class_name).is_some_and(|c| {
                c.fields
                    .iter()
                    .any(|f| f.name == name && matches!(f.ty, Type::Fn(_, _)))
            })
    }

    pub(super) fn check_callable_value_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        callee_ty: Type,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        if let Some(ty) = self.check_object_call(call_id, callee, &callee_ty, args, span) {
            return ty;
        }
        let Type::Fn(ptys, rty) = callee_ty else {
            if callee_ty != Type::Unknown {
                self.diags.push(Diagnostic::new(
                    format!("`{}` is not callable", callee_ty.display()),
                    callee.span,
                ));
            }
            return Type::Unknown;
        };
        if args.len() != ptys.len() {
            self.diags.push(Diagnostic::new(
                format!("expected {} argument(s), got {}", ptys.len(), args.len()),
                span,
            ));
        }
        let mut arg_map = Vec::with_capacity(ptys.len());
        for (i, a) in args.iter().enumerate() {
            if a.name.is_some() {
                self.diags.push(Diagnostic::new(
                    "keyword arguments aren't supported when calling a `Callable` value",
                    a.span,
                ));
            }
            let expected = ptys.get(i).cloned();
            let got = self.check_expr(&a.value, expected.as_ref(), false);
            if let Some(exp) = &expected {
                self.check_assign_compat(exp, &got, &a.value, None);
            }
            arg_map.push(Some(i));
        }
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::CallableValue,
                arg_map,
            },
        );
        self.store.deep_resolve(&rty)
    }

    pub(super) fn expr_to_type(&mut self, expr: &Expr) -> Type {
        match &expr.kind {
            ExprKind::None => Type::None,
            ExprKind::Name(n) => self.resolve_type_ann(&TypeAnn {
                kind: TypeAnnKind::Named(n.clone()),
                span: expr.span,
            }),
            ExprKind::Index { value, index } => {
                if let ExprKind::Name(n) = &value.kind {
                    let arg_exprs: Vec<&Expr> = match &index.kind {
                        ExprKind::Tuple(es) => es.iter().collect(),
                        _ => vec![index.as_ref()],
                    };
                    let mut anns = Vec::new();
                    for ae in arg_exprs {
                        let ty = self.expr_to_type(ae);
                        // Wrap already-resolved type via a synthetic helper if simple.
                        match ty {
                            Type::Int => anns.push(TypeAnn {
                                kind: TypeAnnKind::Named("int".into()),
                                span: ae.span,
                            }),
                            Type::Float => anns.push(TypeAnn {
                                kind: TypeAnnKind::Named("float".into()),
                                span: ae.span,
                            }),
                            Type::Bool => anns.push(TypeAnn {
                                kind: TypeAnnKind::Named("bool".into()),
                                span: ae.span,
                            }),
                            Type::Str => anns.push(TypeAnn {
                                kind: TypeAnnKind::Named("str".into()),
                                span: ae.span,
                            }),
                            Type::None => anns.push(TypeAnn {
                                kind: TypeAnnKind::None,
                                span: ae.span,
                            }),
                            Type::Class(c) | Type::Protocol(c) | Type::Param(c) => {
                                anns.push(TypeAnn {
                                    kind: TypeAnnKind::Named(c),
                                    span: ae.span,
                                })
                            }
                            Type::Enum(e, args) if args.is_empty() => anns.push(TypeAnn {
                                kind: TypeAnnKind::Named(e),
                                span: ae.span,
                            }),
                            _ => {
                                self.diags.push(Diagnostic::new(
                                    "unsupported nested type expression in constructor",
                                    ae.span,
                                ));
                                return Type::Unknown;
                            }
                        }
                    }
                    self.resolve_type_ann(&TypeAnn {
                        kind: TypeAnnKind::Generic(n.clone(), anns),
                        span: expr.span,
                    })
                } else {
                    self.diags.push(Diagnostic::new(
                        "expected type argument",
                        expr.span,
                    ));
                    Type::Unknown
                }
            }
            _ => {
                self.diags.push(Diagnostic::new(
                    "expected type argument",
                    expr.span,
                ));
                Type::Unknown
            }
        }
    }

    pub(super) fn check_protocol_method_call(
        &mut self,
        call_id: NodeId,
        pname: &str,
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let Some(pinfo) = self.typed.protocols.get(pname).cloned() else {
            return Type::Unknown;
        };
        let Some(pm) = pinfo.methods.iter().find(|m| m.name == method) else {
            let methods: Vec<&str> = pinfo.methods.iter().map(|m| m.name.as_str()).collect();
            let mut d = Diagnostic::new(
                format!("protocol `{}` has no method `{}`", pname, method),
                span,
            );
            if let Some(s) = find_similar(method, methods.iter().copied()) {
                d = d.with_help(format!("did you mean `{}`?", s));
            } else if !methods.is_empty() {
                d = d.with_help(format!("methods on `{}`: {}", pname, methods.join(", ")));
            }
            self.diags.push(d);
            return Type::Unknown;
        };
        let arg_map = self.match_args(method, &pm.params, args, span);
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::ProtocolMethod {
                    protocol: pname.to_string(),
                    method: method.to_string(),
                },
                arg_map,
            },
        );
        self.store.deep_resolve(&pm.ret)
    }

    /// The function for the static or class method `name` of `class`, or an error if the object
    /// can be of a class for which it is another one.
    fn static_method(&self, class: &str, name: &str) -> Option<Result<String, ()>> {
        if self.typed.has_method(class, name) {
            return None;
        }
        let (owner, function, prefix) = self.typed.line_of(class).into_iter().find_map(|owner| {
            let find = |prefix| (owner.clone(), format!("{}{}{}", owner, prefix, name), prefix);
            [find(STATIC), find(CLASS)].into_iter().find(|(_, f, _)| self.typed.func_sigs.contains_key(f))
        })?;
        let below = self.typed.class_bases.keys().filter(|c| *c != class && !crate::bases::is_copy(c) && self.typed.is_subtype(c, class));
        let mut others = below.map(|c| format!("{}{}{}", c, prefix, name));
        let is_certain = match prefix {
            CLASS => owner == class && others.next().is_none(),
            _ => !others.any(|f| self.typed.func_sigs.contains_key(&f)),
        };
        Some(if is_certain { Ok(function) } else { Err(()) })
    }

    pub(super) fn check_class_method_call(
        &mut self,
        call_id: NodeId,
        class_name: &str,
        class_targs: Option<&[Type]>,
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let key = format!("{}::{}", class_name, method);
        if !self.typed.func_sigs.contains_key(&key) {
            let methods: Vec<String> = self
                .typed
                .classes
                .get(class_name)
                .map(|c| c.methods.clone())
                .unwrap_or_default();
            let mut d = Diagnostic::new(
                format!("`{}` has no method `{}`", class_name, method),
                span,
            );
            if let Some(s) = find_similar(method, methods.iter().map(|s| s.as_str())) {
                d = d.with_help(format!("did you mean `{}`?", s));
            } else if !methods.is_empty() {
                d = d.with_help(format!("methods on `{}`: {}", class_name, methods.join(", ")));
            }
            self.diags.push(d);
            return Type::Unknown;
        }
        self.ensure_checked(&key, span);
        let sig = self.typed.func_sigs.get(&key).unwrap().clone();
        let mut subst: HashMap<String, Type> = HashMap::new();
        if let Some(targs) = class_targs {
            if let Some(ci) = self.typed.classes.get(class_name) {
                for (tp, t) in ci.type_params.iter().zip(targs.iter()) {
                    subst.insert(tp.name.clone(), t.clone());
                }
            }
        }
        for tp in &sig.type_params {
            subst.insert(tp.name.clone(), self.store.fresh_var());
        }
        let inst_params: Vec<ParamInfo> = if subst.is_empty() {
            sig.params.clone()
        } else {
            sig.params
                .iter()
                .map(|p| ParamInfo {
                    name: p.name.clone(),
                    ty: subst_type_params(&p.ty, &subst),
                    default: p.default.clone(),
                    takes_items: p.takes_items,
                })
                .collect()
        };
        let inst_ret = if subst.is_empty() {
            sig.ret.clone()
        } else {
            subst_type_params(&sig.ret, &subst)
        };
        let is_std = crate::modules::is_bundled_name(class_name);
        let arg_map = self.match_args_of(method, is_std, &inst_params, args, span);
        if !sig.type_params.is_empty() {
            self.check_type_param_bounds(&sig.type_params, &subst, span);
        }
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::ClassMethod {
                    class_name: class_name.to_string(),
                    method: method.to_string(),
                },
                arg_map,
            },
        );
        self.store.deep_resolve(&inst_ret)
    }
}
