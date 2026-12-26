use crate::ast::*;
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::{AttrKind, CallKind, ParamMode};
use crate::codegen::{Codegen, FnCtx};
use crate::types::{escape_rust_ident, escape_rust_type_name, Type};
use std::collections::HashSet;

impl<'a> Codegen<'a> {
    pub fn emit_place_name(&self, name: &str, ctx: &FnCtx) -> String {
        let rname = escape_rust_ident(name);
        if name == "self" && ctx.has_self {
            return "(*self)".to_string();
        }
        match ctx.param_modes.get(name) {
            Some(ParamMode::Borrow | ParamMode::BorrowMut) => format!("(*{})", rname),
            _ => rname,
        }
    }

    pub fn wrap_some(val: String, inner: &Type) -> String {
        if matches!(inner, Type::Class(_) | Type::GenericClass(_, _)) {
            format!("Some(std::boxed::Box::new({}))", val)
        } else {
            format!("Some({})", val)
        }
    }

    pub fn emit_place(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        match &expr.kind {
            ExprKind::Name(n) => {
                let p = self.emit_place_name(n, ctx);
                if self.typed.narrowed.contains(&expr.id) {
                    let ty = self
                        .typed
                        .node_types
                        .get(&expr.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    if matches!(ty, Type::Class(_) | Type::GenericClass(_, _)) {
                        format!("(**({}).as_ref().unwrap())", p)
                    } else {
                        format!("(*({}).as_ref().unwrap())", p)
                    }
                } else {
                    p
                }
            }
            ExprKind::Attr { value, name } => {
                if let Some(AttrKind::MathConst(mc)) = self.typed.attr_info.get(&expr.id) {
                    return math_const_rust(mc).to_string();
                }
                if let Some(AttrKind::SysArgv) = self.typed.attr_info.get(&expr.id) {
                    return "rat_sys_argv()".to_string();
                }
                if let Some(AttrKind::EnumUnitVariant { enum_name, variant }) =
                    self.typed.attr_info.get(&expr.id)
                {
                    return format!(
                        "{}::{}",
                        escape_rust_type_name(enum_name),
                        escape_rust_ident(variant)
                    );
                }
                let is_self_base = ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_dyn = !is_self_base
                    && matches!(&vt, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let base = self.emit_place(value, ctx);
                if is_dyn {
                    format!("(*({}).__rat_get_{}())", base, escape_rust_ident(name))
                } else {
                    format!("{}.{}", base, escape_rust_ident(name))
                }
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let idx = self.emit_expr_val(index, ctx);
                match vt {
                    Type::List(_) => {
                        let base = self.emit_ref(value, ctx);
                        format!("(*rat_at({}, {}))", base, idx)
                    }
                    Type::Dict(_, _) => {
                        let base = self.emit_ref(value, ctx);
                        format!("(*rat_dict_ref({}, &({})))", base, idx)
                    }
                    Type::Str => {
                        let base = self.emit_ref(value, ctx);
                        format!("rat_str_at({}, {})", base, idx)
                    }
                    Type::Tuple(ts) => {
                        let base = self.emit_place(value, ctx);
                        let maybe_idx = match &index.kind {
                            ExprKind::Int(i) => Some(*i),
                            ExprKind::Unary {
                                op: UnaryOp::Neg,
                                expr: inner,
                            } => {
                                if let ExprKind::Int(i) = inner.kind {
                                    Some(-i)
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };
                        if let Some(i) = maybe_idx {
                            let pos = if i < 0 { ts.len() as i64 + i } else { i };
                            format!("{}.{}", base, pos)
                        } else {
                            format!("{}.0", base)
                        }
                    }
                    _ => self.emit_expr_val(expr, ctx),
                }
            }
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    pub fn emit_ref(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if is_place_expr(expr) && !self.typed.fn_values.contains_key(&expr.id) {
            let p = self.emit_place(expr, ctx);
            format!("&({})", p)
        } else {
            let v = self.emit_expr_val(expr, ctx);
            format!("&({})", v)
        }
    }

    pub fn emit_mut_ref(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        match &expr.kind {
            ExprKind::Name(n) => {
                let rname = escape_rust_ident(n);
                let base_place = self.emit_place_name(n, ctx);
                if self.typed.narrowed.contains(&expr.id) {
                    let ty = self
                        .typed
                        .node_types
                        .get(&expr.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    if matches!(ty, Type::Class(_) | Type::GenericClass(_, _)) {
                        format!("&mut **({}).as_mut().unwrap()", base_place)
                    } else {
                        format!("&mut *({}).as_mut().unwrap()", base_place)
                    }
                } else if n == "self" && ctx.has_self {
                    "self".to_string()
                } else if ctx.param_modes.get(n) == Some(&ParamMode::BorrowMut) {
                    rname
                } else {
                    format!("&mut {}", rname)
                }
            }
            ExprKind::Attr { value, name } => {
                let is_self_base = ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_dyn = !is_self_base
                    && matches!(&vt, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let base = self.emit_place(value, ctx);
                if is_dyn {
                    format!("({}).__rat_get_{}_mut()", base, escape_rust_ident(name))
                } else {
                    format!("&mut {}.{}", base, escape_rust_ident(name))
                }
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let idx = self.emit_expr_val(index, ctx);
                let base_mut = self.emit_mut_ref(value, ctx);
                // `xs[len(xs) - 1]`: finish reading `xs` before borrowing it mutably.
                let is_simple = index.children().is_empty();
                let (pre, idx) = if is_simple {
                    (String::new(), idx)
                } else {
                    let t = self.fresh_tmp();
                    (format!("let {} = {}; ", t, idx), t)
                };
                let place = match vt {
                    Type::Dict(_, _) => format!("rat_dict_mut({}, &({}))", base_mut, idx),
                    _ => format!("rat_at_mut({}, {})", base_mut, idx),
                };
                if is_simple {
                    place
                } else {
                    format!("{{ {}{} }}", pre, place)
                }
            }
            _ => {
                let v = self.emit_expr_val(expr, ctx);
                format!("&mut ({})", v)
            }
        }
    }

    pub fn emit_value_coerced(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        ctx: &FnCtx,
    ) -> String {
        let got = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        if let Some(Type::Optional(inner)) = expected {
            if got == Type::None || matches!(expr.kind, ExprKind::None) {
                return "None".to_string();
            }
            if !matches!(got, Type::Optional(_)) {
                let v = self.emit_value_coerced(expr, Some(inner), ctx);
                return Self::wrap_some(v, inner);
            }
            if let (Type::Optional(got_inner), Type::Class(sup)) = (&got, inner.as_ref()) {
                if let Type::Class(sub) = got_inner.as_ref() {
                    if sub != sup && self.typed.dyn_classes.contains(sup) {
                        let v = self.emit_expr_val(expr, ctx);
                        let sup_dyn = format!("{}Dyn", escape_rust_type_name(sup));
                        return format!(
                            "{}.map(|__rat_b| std::boxed::Box::new({}::from(*__rat_b)))",
                            v, sup_dyn
                        );
                    }
                }
            }
        }
        if let Some(Type::Class(sup)) = expected {
            if let Type::Class(sub) = &got {
                if sub != sup && self.typed.dyn_classes.contains(sup) {
                    let v = self.emit_expr_val(expr, ctx);
                    let sup_dyn = format!("{}Dyn", escape_rust_type_name(sup));
                    return format!("{}::from({})", sup_dyn, v);
                }
            }
        }
        if let Some(Type::Protocol(pname)) = expected {
            if let Type::Class(_) = &got {
                let v = self.emit_expr_val(expr, ctx);
                let pdyn = format!("{}ProtoDyn", escape_rust_type_name(pname));
                return format!("{}::from({})", pdyn, v);
            }
        }
        if matches!(expected, Some(Type::Float)) {
            if let ExprKind::Int(v) = expr.kind {
                return format!("({}f64)", v as f64);
            }
            if got == Type::Int {
                return format!("({} as f64)", self.emit_expr_val(expr, ctx));
            }
        }
        self.emit_expr_val(expr, ctx)
    }

    pub fn emit_truthy(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let t = self.emit_truthy(inner, ctx);
                return format!("!({})", t);
            }
            ExprKind::Binary {
                op: BinOp::And,
                left,
                right,
            } => {
                let l = self.emit_truthy(left, ctx);
                let r = self.emit_truthy(right, ctx);
                return format!("(({}) && ({}))", l, r);
            }
            ExprKind::Binary {
                op: BinOp::Or,
                left,
                right,
            } => {
                let l = self.emit_truthy(left, ctx);
                let r = self.emit_truthy(right, ctx);
                return format!("(({}) || ({}))", l, r);
            }
            _ => {}
        }
        match ty {
            Type::Bool => self.emit_expr_val(expr, ctx),
            Type::Int => format!("(({}) != 0)", self.emit_expr_val(expr, ctx)),
            Type::Float => format!("(({}) != 0.0)", self.emit_expr_val(expr, ctx)),
            Type::Str | Type::List(_) | Type::Set(_) | Type::Dict(_, _) => {
                let r = self.emit_ref(expr, ctx);
                format!("(!({}).is_empty())", r)
            }
            Type::Optional(_) => {
                let r = self.emit_ref(expr, ctx);
                format!("({}).is_some()", r)
            }
            Type::None => "false".to_string(),
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    pub fn emit_for_iter(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match ty {
            Type::Range => self.emit_expr_val(expr, ctx),
            Type::List(_) => {
                let v = self.emit_expr_val(expr, ctx);
                format!("({})", v)
            }
            Type::Set(_) => {
                let r = self.emit_ref(expr, ctx);
                format!("({}).iter().cloned().collect::<Vec<_>>()", r)
            }
            Type::Str => {
                let r = self.emit_ref(expr, ctx);
                format!(
                    "({}).chars().map(|c| c.to_string()).collect::<Vec<String>>()",
                    r
                )
            }
            Type::Dict(_, _) => {
                let r = self.emit_ref(expr, ctx);
                format!("({}).keys().cloned().collect::<Vec<_>>()", r)
            }
            Type::File => {
                let r = self.emit_ref(expr, ctx);
                format!("rat_file_readlines({})", r)
            }
            Type::Enumerate(_)
            | Type::Zip(_, _)
            | Type::Reversed(_)
            | Type::DictKeys(_)
            | Type::DictValues(_)
            | Type::DictItems(_, _) => self.emit_expr_val(expr, ctx),
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    pub fn emit_expr_val(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match &expr.kind {
            ExprKind::Int(v) => {
                if ty == Type::Float {
                    format!("({} as f64)", v)
                } else {
                    format!("{}i64", v)
                }
            }
            ExprKind::Float(v) => format_float_lit(*v),
            ExprKind::Bool(b) => (if *b { "true" } else { "false" }).to_string(),
            ExprKind::None => "()".to_string(),
            ExprKind::Str(s) => format!("String::from({:?})", s),
            ExprKind::Name(n) => {
                if let Some(mc) = self.typed.imports.math_from.get(n) {
                    if matches!(mc.as_str(), "pi" | "e" | "inf") {
                        return math_const_rust(mc).to_string();
                    }
                }
                if let Some(si) = self.typed.imports.sys_from.get(n) {
                    if si == "argv" {
                        return "rat_sys_argv()".to_string();
                    }
                }
                if let Some(fname) = self.typed.fn_values.get(&expr.id).cloned() {
                    let sig = self.typed.func_sigs.get(&fname).unwrap().clone();
                    let arg_binds: Vec<String> = (0..sig.params.len())
                        .map(|i| format!("__a{}", i))
                        .collect();
                    let param_tys: Vec<String> =
                        sig.params.iter().map(|p| self.rt(&p.ty)).collect();
                    let pat = if arg_binds.is_empty() {
                        "()".to_string()
                    } else if arg_binds.len() == 1 {
                        format!("({},)", arg_binds[0])
                    } else {
                        format!("({})", arg_binds.join(", "))
                    };
                    let pty_tup = if param_tys.is_empty() {
                        "()".to_string()
                    } else if param_tys.len() == 1 {
                        format!("({},)", param_tys[0])
                    } else {
                        format!("({})", param_tys.join(", "))
                    };
                    let mut pass = Vec::new();
                    for (i, ab) in arg_binds.iter().enumerate() {
                        let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                        match mode {
                            ParamMode::Owned => pass.push(format!("({}).clone()", ab)),
                            ParamMode::Borrow => pass.push(format!("&*{}", ab)),
                            ParamMode::BorrowMut => pass.push(format!("&mut *{}", ab)),
                        }
                    }
                    let rname = match &sig.extern_rust_path {
                        Some(rp) => rp.clone(),
                        None => Self::rust_fn_name(&fname),
                    };
                    return format!(
                        "RatFn::new(|{}: &mut {}| {{ {}({}) }})",
                        pat,
                        pty_tup,
                        rname,
                        pass.join(", ")
                    );
                }
                let p = self.emit_place_name(n, ctx);
                if self.typed.narrowed.contains(&expr.id) {
                    if matches!(ty, Type::Class(_) | Type::GenericClass(_, _)) {
                        format!("(*({}).clone().unwrap())", p)
                    } else if ty.is_copy() {
                        format!("({}).unwrap()", p)
                    } else {
                        format!("({}).clone().unwrap()", p)
                    }
                } else if n == "self" && ctx.has_self {
                    if let Some(sc) = &ctx.self_class {
                        if self.typed.dyn_classes.contains(sc) {
                            let s_dyn = format!("{}Dyn", escape_rust_type_name(sc));
                            return format!("{}::from(({}).clone())", s_dyn, p);
                        }
                    }
                    format!("({}).clone()", p)
                } else if self.typed.moved_nodes.contains(&expr.id) {
                    p
                } else if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Attr { .. } => {
                if let Some(AttrKind::MathConst(mc)) = self.typed.attr_info.get(&expr.id) {
                    return math_const_rust(mc).to_string();
                }
                if let Some(AttrKind::SysArgv) = self.typed.attr_info.get(&expr.id) {
                    return "rat_sys_argv()".to_string();
                }
                if let Some(AttrKind::EnumUnitVariant { enum_name, variant }) =
                    self.typed.attr_info.get(&expr.id)
                {
                    return format!(
                        "{}::{}",
                        escape_rust_type_name(enum_name),
                        escape_rust_ident(variant)
                    );
                }
                let p = self.emit_place(expr, ctx);
                if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Index { value, .. } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let p = self.emit_place(expr, ctx);
                if vt == Type::Str {
                    // rat_str_at already returns owned String.
                    p
                } else if self.typed.moved_nodes.contains(&expr.id) {
                    p
                } else if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let base = self.emit_ref(value, ctx);
                let s = opt_expr_rust(self, start.as_deref(), ctx);
                let e = opt_expr_rust(self, stop.as_deref(), ctx);
                let st = opt_expr_rust(self, step.as_deref(), ctx);
                if vt == Type::Str {
                    format!("rat_slice_str({}, {}, {}, {})", base, s, e, st)
                } else {
                    format!("rat_slice_list({}, {}, {}, {})", base, s, e, st)
                }
            }
            ExprKind::FString(parts) => {
                if parts.is_empty() {
                    return "String::new()".to_string();
                }
                let mut pieces = Vec::new();
                for p in parts {
                    match p {
                        FStringPart::Text(t) => pieces.push(format!("String::from({:?})", t)),
                        FStringPart::Expr {
                            expr: sub,
                            format_spec,
                            ..
                        } => {
                            let val_str = self.emit_fstring_expr(sub, format_spec.as_deref(), ctx);
                            pieces.push(val_str);
                        }
                    }
                }
                format!("[{}].concat()", pieces.join(", "))
            }
            ExprKind::Await(inner) => {
                let v = self.emit_expr_val(inner, ctx);
                if ctx.is_async {
                    format!("({}).await", v)
                } else {
                    format!("({}).wait()", v)
                }
            }
            ExprKind::Lambda { params, body } => {
                let caps = self
                    .typed
                    .lambda_captures
                    .get(&expr.id)
                    .cloned()
                    .unwrap_or_default();
                let mut pre = String::new();
                let mut inner_binds = String::new();
                let mut child_ctx = FnCtx::empty();
                child_ctx.in_lambda = true;
                for (cname, cty) in &caps {
                    let cap_tmp = self.fresh_tmp();
                    let cv = self.emit_place_name(cname, ctx);
                    let cap_expr = if cty.is_copy() {
                        cv
                    } else {
                        format!("({}).clone()", cv)
                    };
                    pre.push_str(&format!("let {} = {}; ", cap_tmp, cap_expr));
                    let rident = escape_rust_ident(cname);
                    if cty.is_copy() {
                        inner_binds.push_str(&format!("let mut {} = {}; ", rident, cap_tmp));
                    } else {
                        inner_binds
                            .push_str(&format!("let mut {} = ({}).clone(); ", rident, cap_tmp));
                    }
                    child_ctx.param_modes.insert(cname.clone(), ParamMode::Owned);
                    child_ctx.param_types.insert(cname.clone(), cty.clone());
                }
                let mut pat_names = Vec::new();
                let mut pat_tys = Vec::new();
                for p in params {
                    let pty = self
                        .typed
                        .node_types
                        .get(&p.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    let rident = escape_rust_ident(&p.name);
                    let mode = if pty.is_copy() {
                        inner_binds.push_str(&format!("let mut {} = *{}; ", rident, rident));
                        ParamMode::Owned
                    } else {
                        ParamMode::BorrowMut
                    };
                    pat_names.push(rident);
                    pat_tys.push(self.rt(&pty));
                    child_ctx.param_modes.insert(p.name.clone(), mode);
                    child_ctx.param_types.insert(p.name.clone(), pty);
                }
                let pat = if pat_names.is_empty() {
                    "()".to_string()
                } else if pat_names.len() == 1 {
                    format!("({},)", pat_names[0])
                } else {
                    format!("({})", pat_names.join(", "))
                };
                let pty_tup = if pat_tys.is_empty() {
                    "()".to_string()
                } else if pat_tys.len() == 1 {
                    format!("({},)", pat_tys[0])
                } else {
                    format!("({})", pat_tys.join(", "))
                };
                let ret_ty = match &ty {
                    Type::Fn(_, r) => (**r).clone(),
                    _ => Type::Unknown,
                };
                let body_s = self.emit_value_coerced(body, Some(&ret_ty), &child_ctx);
                format!(
                    "{{ {}RatFn::new(move |{}: &mut {}| -> {} {{ {}{} }}) }}",
                    pre,
                    pat,
                    pty_tup,
                    self.rt(&ret_ty),
                    inner_binds,
                    body_s
                )
            }
            ExprKind::Unary { op, expr: inner } => {
                let iv = self.emit_expr_val(inner, ctx);
                match op {
                    UnaryOp::Neg => format!("(-({}))", iv),
                    UnaryOp::Pos => format!("(+({}))", iv),
                    UnaryOp::BitNot => format!("(!({}))", iv),
                    UnaryOp::Not => {
                        let t = self.emit_truthy(inner, ctx);
                        format!("(!({}))", t)
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.emit_binary(*op, left, right, ctx),
            ExprKind::Compare { left, ops } => self.emit_compare(left, ops, ctx),
            ExprKind::List(elts) => {
                if elts.is_empty() {
                    "Vec::new()".to_string()
                } else {
                    let elem_ty = match &ty {
                        Type::List(t) => Some((**t).clone()),
                        _ => None,
                    };
                    let items: Vec<String> = elts
                        .iter()
                        .map(|e| self.emit_value_coerced(e, elem_ty.as_ref(), ctx))
                        .collect();
                    format!("vec![{}]", items.join(", "))
                }
            }
            ExprKind::Tuple(elts) => {
                if elts.is_empty() {
                    "()".to_string()
                } else if elts.len() == 1 {
                    format!("({},)", self.emit_expr_val(&elts[0], ctx))
                } else {
                    let items: Vec<String> = elts.iter().map(|e| self.emit_expr_val(e, ctx)).collect();
                    format!("({})", items.join(", "))
                }
            }
            ExprKind::Dict(entries) => {
                if entries.is_empty() {
                    "std::collections::BTreeMap::new()".to_string()
                } else {
                    let (k_ty, v_ty) = match &ty {
                        Type::Dict(k, v) => (Some((**k).clone()), Some((**v).clone())),
                        _ => (None, None),
                    };
                    let mut stmts = String::from("{ let mut __rat_m = std::collections::BTreeMap::new(); ");
                    for (k, v) in entries {
                        let ks = self.emit_value_coerced(k, k_ty.as_ref(), ctx);
                        let vs = self.emit_value_coerced(v, v_ty.as_ref(), ctx);
                        stmts.push_str(&format!("__rat_m.insert({}, {}); ", ks, vs));
                    }
                    stmts.push_str("__rat_m }");
                    stmts
                }
            }
            ExprKind::Set(elts) => {
                if elts.is_empty() {
                    "std::collections::BTreeSet::new()".to_string()
                } else {
                    let s_var = self.fresh_tmp();
                    let mut stmts = format!("{{ let mut {} = std::collections::BTreeSet::new(); ", s_var);
                    for e in elts {
                        let ev = self.emit_expr_val(e, ctx);
                        stmts.push_str(&format!("{}.insert({}); ", s_var, ev));
                    }
                    stmts.push_str(&format!("{} }}", s_var));
                    stmts
                }
            }
            ExprKind::SetComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let it = self.emit_for_iter(iter, ctx);
                let c_var = self.fresh_tmp();
                let it_var = self.fresh_tmp();
                let mut assign_t = String::new();
                // Function locals are declared up front; a lambda body has no such place.
                let decl = if ctx.in_lambda { "let mut " } else { "" };
                match target {
                    ForTarget::Name(n, _, _) => {
                        assign_t.push_str(&format!("{}{} = {}; ", decl, escape_rust_ident(n), it_var));
                    }
                    ForTarget::Tuple(items) => {
                        for (i, (n, _, _)) in items.iter().enumerate() {
                            assign_t.push_str(&format!(
                                "{}{} = {}.{}; ",
                                decl,
                                escape_rust_ident(n),
                                it_var,
                                i
                            ));
                        }
                    }
                }
                let elt_s = self.emit_expr_val(elt, ctx);
                if let Some(c) = cond {
                    let cs = self.emit_truthy(c, ctx);
                    format!(
                        "{{ let mut {} = std::collections::BTreeSet::new(); for {} in {} {{ {}if {} {{ {}.insert({}); }} }} {} }}",
                        c_var, it_var, it, assign_t, cs, c_var, elt_s, c_var
                    )
                } else {
                    format!(
                        "{{ let mut {} = std::collections::BTreeSet::new(); for {} in {} {{ {}{}.insert({}); }} {} }}",
                        c_var, it_var, it, assign_t, c_var, elt_s, c_var
                    )
                }
            }
            ExprKind::ListComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let it = self.emit_for_iter(iter, ctx);
                let c_var = self.fresh_tmp();
                let it_var = self.fresh_tmp();
                let mut assign_t = String::new();
                // Function locals are declared up front; a lambda body has no such place.
                let decl = if ctx.in_lambda { "let mut " } else { "" };
                match target {
                    ForTarget::Name(n, _, _) => {
                        assign_t.push_str(&format!("{}{} = {}; ", decl, escape_rust_ident(n), it_var));
                    }
                    ForTarget::Tuple(items) => {
                        for (i, (n, _, _)) in items.iter().enumerate() {
                            assign_t.push_str(&format!(
                                "{}{} = {}.{}; ",
                                decl,
                                escape_rust_ident(n),
                                it_var,
                                i
                            ));
                        }
                    }
                }
                let elt_s = self.emit_expr_val(elt, ctx);
                if let Some(c) = cond {
                    let cs = self.emit_truthy(c, ctx);
                    format!(
                        "{{ let mut {} = Vec::new(); for {} in {} {{ {}if {} {{ {}.push({}); }} }} {} }}",
                        c_var, it_var, it, assign_t, cs, c_var, elt_s, c_var
                    )
                } else {
                    format!(
                        "{{ let mut {} = Vec::new(); for {} in {} {{ {}{}.push({}); }} {} }}",
                        c_var, it_var, it, assign_t, c_var, elt_s, c_var
                    )
                }
            }
            ExprKind::Call { callee, args } => self.emit_call(expr.id, callee, args, ctx),
        }
    }

    fn emit_fstring_expr(&mut self, expr: &Expr, spec: Option<&str>, ctx: &FnCtx) -> String {
        let Some(spec) = spec else {
            let r = self.emit_ref(expr, ctx);
            return format!("({}).rat_str()", r);
        };
        if spec.is_empty() {
            let r = self.emit_ref(expr, ctx);
            return format!("({}).rat_str()", r);
        }
        if let Some(rest) = spec.strip_prefix('.') {
            if let Some(digits) = rest.strip_suffix('f') {
                let prec: usize = digits.parse().unwrap_or(2);
                let v = self.emit_expr_val(expr, ctx);
                return format!("format!(\"{{:.{}}}\", ({}) as f64)", prec, v);
            }
        }
        let first = spec.chars().next().unwrap();
        if matches!(first, '>' | '<' | '^') {
            let width: usize = spec[1..].parse().unwrap_or(0);
            let r = self.emit_ref(expr, ctx);
            return format!("rat_format_value(({}).rat_str(), {:?}, {})", r, first, width);
        }
        let r = self.emit_ref(expr, ctx);
        format!("({}).rat_str()", r)
    }

    fn emit_binary(&mut self, op: BinOp, left: &Expr, right: &Expr, ctx: &FnCtx) -> String {
        let lt = self
            .typed
            .node_types
            .get(&left.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let rt = self
            .typed
            .node_types
            .get(&right.id)
            .cloned()
            .unwrap_or(Type::Unknown);

        // String / List helpers
        if op == BinOp::Add && lt == Type::Str && rt == Type::Str {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("format!(\"{{}}{{}}\", {}, {})", l, r);
        }
        if op == BinOp::Add && matches!(lt, Type::List(_)) && matches!(rt, Type::List(_)) {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("{{ let mut __rat_l = {}; __rat_l.extend({}); __rat_l }}", l, r);
        }
        if op == BinOp::Mul && lt == Type::Str && rt == Type::Int {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("rat_str_repeat({}, {})", l, r);
        }
        if op == BinOp::Mul && lt == Type::Int && rt == Type::Str {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("rat_str_repeat({}, {})", r, l);
        }
        if op == BinOp::Mul && matches!(lt, Type::List(_)) && rt == Type::Int {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("rat_list_repeat({}, {})", l, r);
        }
        if op == BinOp::Mul && lt == Type::Int && matches!(rt, Type::List(_)) {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("rat_list_repeat({}, {})", r, l);
        }

        if op == BinOp::And {
            return format!(
                "(({}) && ({}))",
                self.emit_expr_val(left, ctx),
                self.emit_expr_val(right, ctx)
            );
        }
        if op == BinOp::Or {
            return format!(
                "(({}) || ({}))",
                self.emit_expr_val(left, ctx),
                self.emit_expr_val(right, ctx)
            );
        }

        if op == BinOp::Div {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("rat_div(({}) as f64, ({}) as f64)", l, r);
        }

        let is_float = lt == Type::Float || rt == Type::Float;
        let (lv, rv) = if is_float {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            let l_f = if lt == Type::Int {
                format!("({} as f64)", l)
            } else {
                l
            };
            let r_f = if rt == Type::Int {
                format!("({} as f64)", r)
            } else {
                r
            };
            (l_f, r_f)
        } else {
            (self.emit_expr_val(left, ctx), self.emit_expr_val(right, ctx))
        };

        match op {
            BinOp::Add => format!("(({}) + ({}))", lv, rv),
            BinOp::Sub => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) - ({}))", lr, rr)
                } else {
                    format!("(({}) - ({}))", lv, rv)
                }
            }
            BinOp::Mul => format!("(({}) * ({}))", lv, rv),
            BinOp::FloorDiv => {
                if is_float {
                    format!("rat_floordiv_f({}, {})", lv, rv)
                } else {
                    format!("rat_floordiv({}, {})", lv, rv)
                }
            }
            BinOp::Mod => {
                if is_float {
                    format!("rat_mod_f({}, {})", lv, rv)
                } else {
                    format!("rat_mod({}, {})", lv, rv)
                }
            }
            BinOp::Pow => {
                if is_float {
                    format!("({}).powf({})", lv, rv)
                } else {
                    format!("rat_ipow({}, {})", lv, rv)
                }
            }
            BinOp::BitOr => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) | ({}))", lr, rr)
                } else {
                    format!("(({}) | ({}))", lv, rv)
                }
            }
            BinOp::BitXor => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) ^ ({}))", lr, rr)
                } else {
                    format!("(({}) ^ ({}))", lv, rv)
                }
            }
            BinOp::BitAnd => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) & ({}))", lr, rr)
                } else {
                    format!("(({}) & ({}))", lv, rv)
                }
            }
            BinOp::Shl => format!("(({}) << ({}))", lv, rv),
            BinOp::Shr => format!("(({}) >> ({}))", lv, rv),
            BinOp::Div | BinOp::And | BinOp::Or => unreachable!(),
        }
    }

    fn emit_compare(&mut self, left: &Expr, ops: &[(CmpOp, Expr)], ctx: &FnCtx) -> String {
        let mut parts = Vec::new();
        let mut prev_expr = left;
        for (op, rhs) in ops {
            let lt = self
                .typed
                .node_types
                .get(&prev_expr.id)
                .cloned()
                .unwrap_or(Type::Unknown);
            let rt = self
                .typed
                .node_types
                .get(&rhs.id)
                .cloned()
                .unwrap_or(Type::Unknown);
            let s = match op {
                CmpOp::Is => {
                    if lt == Type::None {
                        "true".to_string()
                    } else {
                        let r = self.emit_ref(prev_expr, ctx);
                        format!("({}).is_none()", r)
                    }
                }
                CmpOp::IsNot => {
                    if lt == Type::None {
                        "false".to_string()
                    } else {
                        let r = self.emit_ref(prev_expr, ctx);
                        format!("({}).is_some()", r)
                    }
                }
                CmpOp::In | CmpOp::NotIn => {
                    let neg = if *op == CmpOp::NotIn { "!" } else { "" };
                    match rt {
                        Type::List(_) | Type::Set(_) => {
                            let l = self.emit_ref(prev_expr, ctx);
                            let r = self.emit_ref(rhs, ctx);
                            format!("{}({}).contains({})", neg, r, l)
                        }
                        Type::Dict(_, _) => {
                            let l = self.emit_ref(prev_expr, ctx);
                            let r = self.emit_ref(rhs, ctx);
                            format!("{}({}).contains_key({})", neg, r, l)
                        }
                        Type::Str => {
                            let l = self.emit_ref(prev_expr, ctx);
                            let r = self.emit_ref(rhs, ctx);
                            format!("{}({}).contains(({}).as_str())", neg, r, l)
                        }
                        _ => "false".to_string(),
                    }
                }
                _ => {
                    if matches!(lt, Type::Set(_))
                        && matches!(rt, Type::Set(_))
                        && matches!(op, CmpOp::Lt | CmpOp::LtEq | CmpOp::Gt | CmpOp::GtEq)
                    {
                        let l = self.emit_ref(prev_expr, ctx);
                        let r = self.emit_ref(rhs, ctx);
                        match op {
                            CmpOp::LtEq => format!("({}).is_subset({})", l, r),
                            CmpOp::GtEq => format!("({}).is_superset({})", l, r),
                            CmpOp::Lt => format!(
                                "({{ let __a = {}; let __b = {}; __a.len() < __b.len() && __a.is_subset(__b) }})",
                                l, r
                            ),
                            CmpOp::Gt => format!(
                                "({{ let __a = {}; let __b = {}; __a.len() > __b.len() && __a.is_superset(__b) }})",
                                l, r
                            ),
                            _ => unreachable!(),
                        }
                    } else {
                        let sym = match op {
                            CmpOp::Eq => "==",
                            CmpOp::NotEq => "!=",
                            CmpOp::Lt => "<",
                            CmpOp::LtEq => "<=",
                            CmpOp::Gt => ">",
                            CmpOp::GtEq => ">=",
                            _ => unreachable!(),
                        };
                        if lt.is_numeric() && rt.is_numeric() && lt != rt {
                            let l = self.emit_expr_val(prev_expr, ctx);
                            let r = self.emit_expr_val(rhs, ctx);
                            format!("(({} as f64) {} ({} as f64))", l, sym, r)
                        } else if !lt.is_copy() && is_place_expr(prev_expr) && is_place_expr(rhs) {
                            let l = self.emit_ref(prev_expr, ctx);
                            let r = self.emit_ref(rhs, ctx);
                            format!("(({}) {} ({}))", l, sym, r)
                        } else {
                            let l = self.emit_expr_val(prev_expr, ctx);
                            let r = self.emit_expr_val(rhs, ctx);
                            format!("(({}) {} ({}))", l, sym, r)
                        }
                    }
                }
            };
            parts.push(s);
            prev_expr = rhs;
        }
        format!("({})", parts.join(" && "))
    }

    fn emit_call(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], ctx: &FnCtx) -> String {
        let Some(cinfo) = self.typed.call_info.get(&call_id).cloned() else {
            return "()".to_string();
        };
        match &cinfo.kind {
            CallKind::UserFn(fname) => {
                let sig = self.typed.func_sigs.get(fname).unwrap();
                let call_args = self.emit_mapped_args(
                    &sig.params,
                    &sig.param_modes,
                    &cinfo.arg_map,
                    args,
                    None,
                    ctx,
                );
                let rname = Self::rust_fn_name(fname);
                format!("{}{}({})", call_args.0, rname, call_args.1.join(", "))
                    .with_optional_block(call_args.2)
            }
            CallKind::ExternFn { rust_path } => {
                let mut rendered = Vec::new();
                for ai in cinfo.arg_map.iter().flatten() {
                    rendered.push(self.emit_expr_val(&args[*ai].value, ctx));
                }
                format!("{}({})", rust_path, rendered.join(", "))
            }
            CallKind::ClassInit(cname) => {
                let key = format!("{}::__init__", cname);
                let sig = self.typed.func_sigs.get(&key).unwrap();
                let call_args = self.emit_mapped_args(
                    &sig.params,
                    &sig.param_modes,
                    &cinfo.arg_map,
                    args,
                    None,
                    ctx,
                );
                let rc = escape_rust_type_name(cname);
                let inner = format!("{}{}::__rat_new({})", call_args.0, rc, call_args.1.join(", "))
                    .with_optional_block(call_args.2);
                if self.typed.dyn_classes.contains(cname) {
                    format!("{}Dyn::{}({})", rc, rc, inner)
                } else {
                    inner
                }
            }
            CallKind::ClassFieldInit(cname) => {
                let cinfo_cls = self.typed.classes.get(cname).unwrap();
                let rc = escape_rust_type_name(cname);
                let mut fields = Vec::new();
                for (i, f) in cinfo_cls.fields.iter().enumerate() {
                    let val = if let Some(Some(ai)) = cinfo.arg_map.get(i) {
                        self.emit_value_coerced(&args[*ai].value, Some(&f.ty), ctx)
                    } else if let Some(d) = &f.default {
                        self.emit_value_coerced(d, Some(&f.ty), ctx)
                    } else {
                        "Default::default()".to_string()
                    };
                    fields.push(format!("{}: {}", escape_rust_ident(&f.name), val));
                }
                let inner = format!("{} {{ {} }}", rc, fields.join(", "));
                if self.typed.dyn_classes.contains(cname) {
                    format!("{}Dyn::{}({})", rc, rc, inner)
                } else {
                    inner
                }
            }
            CallKind::ClassMethod { class_name, method }
            | CallKind::EnumMethod {
                enum_name: class_name,
                method,
            } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let key = format!("{}::{}", class_name, method);
                let sig = self.typed.func_sigs.get(&key).unwrap();
                let recv_root = if sig.self_mut {
                    root_var_name(recv).map(|s| s.to_string())
                } else {
                    None
                };
                let (preamble, call_arg_strs, has_block) = self.emit_mapped_args(
                    &sig.params,
                    &sig.param_modes,
                    &cinfo.arg_map,
                    args,
                    recv_root.as_deref(),
                    ctx,
                );
                let recv_str = if sig.self_mut {
                    self.emit_mut_ref(recv, ctx)
                } else {
                    self.emit_ref(recv, ctx)
                };
                let call = format!(
                    "({}).{}({})",
                    recv_str,
                    escape_rust_ident(method),
                    call_arg_strs.join(", ")
                );
                format!("{}{}", preamble, call).with_optional_block(has_block)
            }
            CallKind::ProtocolMethod { protocol, method } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let Some(pinfo) = self.typed.protocols.get(protocol) else {
                    return "()".to_string();
                };
                let Some(pm) = pinfo.methods.iter().find(|m| m.name == *method) else {
                    return "()".to_string();
                };
                let recv_root = if pm.self_mut {
                    root_var_name(recv).map(|s| s.to_string())
                } else {
                    None
                };
                let (preamble, call_arg_strs, has_block) = self.emit_mapped_args(
                    &pm.params,
                    &pm.param_modes,
                    &cinfo.arg_map,
                    args,
                    recv_root.as_deref(),
                    ctx,
                );
                let recv_str = if pm.self_mut {
                    self.emit_mut_ref(recv, ctx)
                } else {
                    self.emit_ref(recv, ctx)
                };
                let call = format!(
                    "({}).{}({})",
                    recv_str,
                    escape_rust_ident(method),
                    call_arg_strs.join(", ")
                );
                format!("{}{}", preamble, call).with_optional_block(has_block)
            }
            CallKind::EnumVariant { enum_name, variant } => {
                let einfo = self.typed.enums.get(enum_name).unwrap().clone();
                let vi = einfo
                    .variants
                    .iter()
                    .find(|v| v.name == *variant)
                    .unwrap()
                    .clone();
                let re = escape_rust_type_name(enum_name);
                let rv = escape_rust_ident(variant);
                if vi.fields.is_empty() {
                    format!("{}::{}", re, rv)
                } else {
                    let mut rendered = Vec::new();
                    for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                        let (_, fty, is_boxed) = &vi.fields[pi];
                        let val = if let Some(ai) = opt_ai {
                            self.emit_value_coerced(&args[*ai].value, Some(fty), ctx)
                        } else {
                            "Default::default()".to_string()
                        };
                        if *is_boxed {
                            rendered.push(format!("std::boxed::Box::new({})", val));
                        } else {
                            rendered.push(val);
                        }
                    }
                    format!("{}::{}({})", re, rv, rendered.join(", "))
                }
            }
            CallKind::BuiltinMethod { method } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                self.emit_builtin_method(recv, method, args, ctx)
            }
            CallKind::Builtin(bname) => self.emit_builtin(bname, args, ctx),
            CallKind::FileMethod(method) => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let r = self.emit_ref(recv, ctx);
                match method.as_str() {
                    "read" => format!("rat_file_read({})", r),
                    "readlines" => format!("rat_file_readlines({})", r),
                    "readline" => format!("rat_file_readline({})", r),
                    "write" => format!("rat_file_write({}, {})", r, self.emit_ref(&args[0].value, ctx)),
                    "close" => format!("rat_file_close({})", r),
                    _ => "()".to_string(),
                }
            }
            CallKind::OsFn(func) => match func.as_str() {
                "getenv" => {
                    let k = self.emit_ref(&args[0].value, ctx);
                    if args.len() == 2 {
                        let d_ty = self.typed.node_types.get(&args[1].value.id).cloned().unwrap_or(Type::Unknown);
                        if d_ty == Type::None {
                            format!("rat_os_getenv({})", k)
                        } else if matches!(d_ty, Type::Optional(_)) {
                            format!("rat_os_getenv({}).or({})", k, self.emit_expr_val(&args[1].value, ctx))
                        } else {
                            format!("rat_os_getenv({}).unwrap_or({})", k, self.emit_expr_val(&args[1].value, ctx))
                        }
                    } else {
                        format!("rat_os_getenv({})", k)
                    }
                }
                "exists" => format!("rat_os_exists({})", self.emit_ref(&args[0].value, ctx)),
                "read_text" => format!("rat_os_read_text({})", self.emit_ref(&args[0].value, ctx)),
                "write_text" => format!(
                    "rat_os_write_text({}, {})",
                    self.emit_ref(&args[0].value, ctx),
                    self.emit_ref(&args[1].value, ctx)
                ),
                "remove" => format!("rat_os_remove({})", self.emit_ref(&args[0].value, ctx)),
                "listdir" => {
                    if args.is_empty() {
                        "rat_os_listdir(\".\")".to_string()
                    } else {
                        format!("rat_os_listdir({})", self.emit_ref(&args[0].value, ctx))
                    }
                }
                _ => "()".to_string(),
            },
            CallKind::SysFn(func) => match func.as_str() {
                "exit" => {
                    if args.is_empty() {
                        "rat_sys_exit(0)".to_string()
                    } else {
                        format!("rat_sys_exit({})", self.emit_expr_val(&args[0].value, ctx))
                    }
                }
                _ => "()".to_string(),
            },
            CallKind::CallableValue => self.emit_callable_call(callee, args, ctx),
            CallKind::IsInstance { target_class } => {
                let val_expr = &args[0].value;
                let vt = self
                    .typed
                    .node_types
                    .get(&val_expr.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                match vt {
                    Type::Enum(en, _) => {
                        if &en == target_class {
                            "true".to_string()
                        } else {
                            "false".to_string()
                        }
                    }
                    Type::Protocol(pname) => {
                        if &pname == target_class {
                            "true".to_string()
                        } else {
                            let enum_name = format!("{}ProtoDyn", escape_rust_type_name(&pname));
                            let impls = self
                                .typed
                                .protocol_impls
                                .get(&pname)
                                .cloned()
                                .unwrap_or_default();
                            let mut match_arms = Vec::new();
                            for cand in impls {
                                if &cand == target_class || self.typed.is_subtype(&cand, target_class) {
                                    let rv = escape_rust_type_name(&cand);
                                    match_arms.push(format!("{}::{}(_)", enum_name, rv));
                                }
                            }
                            if match_arms.is_empty() {
                                "false".to_string()
                            } else {
                                let p = self.emit_place(val_expr, ctx);
                                format!("matches!({}, {})", p, match_arms.join(" | "))
                            }
                        }
                    }
                    Type::Class(cn) if self.typed.protocols.contains_key(target_class) => {
                        if self.typed.protocol_impls.get(target_class).map(|v| v.contains(&cn)).unwrap_or(false) {
                            "true".to_string()
                        } else {
                            "false".to_string()
                        }
                    }
                    Type::Class(cn) => {
                        let is_self_base = ctx.has_self
                            && matches!(&val_expr.kind, ExprKind::Name(n) if n == "self");
                        if is_self_base || !self.typed.dyn_classes.contains(&cn) {
                            if self.typed.is_subtype(&cn, target_class) {
                                "true".to_string()
                            } else {
                                "false".to_string()
                            }
                        } else {
                            let enum_name = format!("{}Dyn", escape_rust_type_name(&cn));
                            let mut match_arms = Vec::new();
                            let descs = self
                                .typed
                                .class_descendants
                                .get(&cn)
                                .cloned()
                                .unwrap_or_default();
                            for cand in std::iter::once(cn.clone()).chain(descs) {
                                if self.typed.is_subtype(&cand, target_class) {
                                    let rv = escape_rust_type_name(&cand);
                                    match_arms.push(format!("{}::{}(_)", enum_name, rv));
                                }
                            }
                            if match_arms.is_empty() {
                                "false".to_string()
                            } else {
                                let p = self.emit_place(val_expr, ctx);
                                format!("matches!({}, {})", p, match_arms.join(" | "))
                            }
                        }
                    }
                    _ => "false".to_string(),
                }
            }
            CallKind::Spawn(fname) => {
                let sig = self.typed.func_sigs.get(fname).unwrap().clone();
                let mut pre = String::new();
                let mut inner_binds = String::new();
                let mut pass_args = Vec::new();
                for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                    let p = &sig.params[pi];
                    let expr_ref = if let Some(ai) = opt_ai {
                        &args[*ai].value
                    } else if let Some(d) = &p.default {
                        d
                    } else {
                        pass_args.push("Default::default()".to_string());
                        continue;
                    };
                    let tmp = self.fresh_tmp();
                    let inner_tmp = self.fresh_tmp();
                    let v = self.emit_value_coerced(expr_ref, Some(&p.ty), ctx);
                    pre.push_str(&format!("let {} = {}; ", tmp, v));
                    inner_binds.push_str(&format!("let mut {} = {}; ", inner_tmp, tmp));
                    let mode = sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                    match mode {
                        ParamMode::Owned => pass_args.push(inner_tmp),
                        ParamMode::Borrow => pass_args.push(format!("&{}", inner_tmp)),
                        ParamMode::BorrowMut => pass_args.push(format!("&mut {}", inner_tmp)),
                    }
                }
                let rname = match &sig.extern_rust_path {
                    Some(rp) => rp.clone(),
                    None => Self::rust_fn_name(fname),
                };
                format!(
                    "{{ {}rat_spawn_thread(move || {{ {}std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {}({}))) }}) }}",
                    pre,
                    inner_binds,
                    rname,
                    pass_args.join(", ")
                )
            }
            CallKind::TaskJoin => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                format!("({}).wait()", self.emit_ref(recv, ctx))
            }
            CallKind::MutexNew => {
                let v = self.emit_expr_val(&args[0].value, ctx);
                format!("RatMutex::new({})", v)
            }
            CallKind::MutexGet => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                format!("({}).get()", self.emit_ref(recv, ctx))
            }
            CallKind::MutexSet => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let inner_ty = match self.typed.node_types.get(&recv.id) {
                    Some(Type::Mutex(t)) => Some((**t).clone()),
                    _ => None,
                };
                let v = self.emit_value_coerced(&args[0].value, inner_ty.as_ref(), ctx);
                let m = self.emit_ref(recv, ctx);
                // `m.set(m.get() + 1)`: hold the lock from the read to the write. Only when
                // nothing else is called meanwhile, so this can't cause a deadlock.
                let mut reads_itself = false;
                args[0].value.walk(&mut |e| {
                    let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
                    reads_itself |= matches!(kind, Some(CallKind::MutexGet));
                });
                let same_mutex = |k: &CallKind, callee: &Expr| {
                    matches!(k, CallKind::MutexGet)
                        && matches!((&callee.kind, &recv.kind),
                            (ExprKind::Attr { value, .. }, ExprKind::Name(r))
                                if matches!(&value.kind, ExprKind::Name(n) if n == r))
                };
                if reads_itself && self.calls_only(&args[0].value, &same_mutex) {
                    let g = self.fresh_tmp();
                    format!("{{ let {} = ({}).guard(); ({}).set({}); }}", g, m, m, v)
                } else {
                    format!("({}).set({})", m, v)
                }
            }
            CallKind::MathFn(mname) => self.emit_math_fn(mname, args, ctx),
        }
    }

    /// Call a function value. Arguments are copied into a tuple; anything the function changed is
    /// then copied back, matching how direct calls treat modified parameters.
    fn emit_callable_call(&mut self, callee: &Expr, args: &[CallArg], ctx: &FnCtx) -> String {
        let param_tys = match self.typed.node_types.get(&callee.id) {
            Some(Type::Fn(ps, _)) => ps.clone(),
            _ => Vec::new(),
        };
        let func = self.emit_expr_val(callee, ctx);
        let tup_var = self.fresh_tmp();
        let mut vals = String::new();
        let mut write_back = String::new();
        for (i, a) in args.iter().enumerate() {
            vals.push_str(&self.emit_value_coerced(&a.value, param_tys.get(i), ctx));
            vals.push_str(", ");
            if self.wants_write_back(&a.value, param_tys.get(i), ctx) {
                let place = self.emit_mut_ref(&a.value, ctx);
                write_back.push_str(&format!("*({}) = {}.{}; ", place, tup_var, i));
            }
        }
        if write_back.is_empty() {
            return format!("({}).call(&mut ({}))", func, vals);
        }
        let ret_var = self.fresh_tmp();
        format!(
            "{{ let mut {tup_var} = ({vals}); let {ret_var} = ({func}).call(&mut {tup_var}); {write_back}{ret_var} }}"
        )
    }

    fn wants_write_back(&self, arg: &Expr, param_ty: Option<&Type>, ctx: &FnCtx) -> bool {
        let Some(root) = root_var_name(arg) else {
            return false;
        };
        let ty = self.typed.node_types.get(&arg.id);
        if ty != param_ty || !ty.is_some_and(|t| t.is_mutable_value()) {
            return false;
        }
        // A moved variable is never read again.
        if self.typed.moved_nodes.contains(&arg.id) {
            return false;
        }
        if root == "self" && ctx.has_self {
            let is_whole_self = matches!(arg.kind, ExprKind::Name(_));
            let is_dyn = matches!(ty, Some(Type::Class(c)) if self.typed.dyn_classes.contains(c));
            return ctx.self_mut && !(is_whole_self && is_dyn) && self.is_repeatable(arg);
        }
        ctx.param_modes.get(root) != Some(&ParamMode::Borrow) && self.is_repeatable(arg)
    }

    /// Can `expr` be evaluated twice with the same result and no extra side effects?
    fn is_repeatable(&self, expr: &Expr) -> bool {
        self.calls_only(expr, &|_, _| false)
    }

    /// Are all calls inside `expr` to side-effect-free builtins, or accepted by `also`?
    fn calls_only(&self, expr: &Expr, also: &dyn Fn(&CallKind, &Expr) -> bool) -> bool {
        let mut ok = true;
        expr.walk(&mut |e| {
            match &e.kind {
                ExprKind::Await(_) => ok = false,
                ExprKind::Call { callee, .. } => {
                    let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
                    ok &= match kind {
                        Some(CallKind::MathFn(_)) => true,
                        Some(CallKind::Builtin(b)) => matches!(
                            b.as_str(),
                            "len" | "str" | "int" | "float" | "bool" | "abs" | "min" | "max"
                                | "sum" | "sorted" | "round" | "range"
                        ),
                        Some(k) => also(k, callee),
                        None => false,
                    };
                }
                _ => {}
            }
        });
        ok
    }

    /// Returns (preamble_lets, arg_strings, wrap_in_block).
    fn emit_mapped_args(
        &mut self,
        params: &[crate::check::ParamInfo],
        modes: &[ParamMode],
        arg_map: &[Option<usize>],
        args: &[CallArg],
        mut_recv_root: Option<&str>,
        ctx: &FnCtx,
    ) -> (String, Vec<String>, bool) {
        let mut mut_roots: HashSet<String> = HashSet::new();
        if let Some(r) = mut_recv_root {
            mut_roots.insert(r.to_string());
        }
        let mut has_any_mut = mut_recv_root.is_some();
        for (pi, opt_ai) in arg_map.iter().enumerate() {
            let mode = modes.get(pi).copied().unwrap_or(ParamMode::Owned);
            if mode == ParamMode::BorrowMut {
                has_any_mut = true;
                if let Some(ai) = opt_ai {
                    if let Some(r) = root_var_name(&args[*ai].value) {
                        mut_roots.insert(r.to_string());
                    }
                }
            }
        }

        let mut preamble = String::new();
        let mut out_args = Vec::new();
        let mut need_block = false;

        for (pi, p) in params.iter().enumerate() {
            let mode = modes.get(pi).copied().unwrap_or(ParamMode::Owned);
            let expr_ref = if let Some(Some(ai)) = arg_map.get(pi) {
                &args[*ai].value
            } else if let Some(d) = &p.default {
                d
            } else {
                out_args.push("Default::default()".to_string());
                continue;
            };

            match mode {
                ParamMode::Owned => {
                    let v = self.emit_value_coerced(expr_ref, Some(&p.ty), ctx);
                    if has_any_mut {
                        let tmp = self.fresh_tmp();
                        preamble.push_str(&format!("let {} = {}; ", tmp, v));
                        out_args.push(tmp);
                        need_block = true;
                    } else {
                        out_args.push(v);
                    }
                }
                ParamMode::Borrow => {
                    let got_ty = self
                        .typed
                        .node_types
                        .get(&expr_ref.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    let needs_opt_wrap = matches!(&p.ty, Type::Optional(_))
                        && !matches!(&got_ty, Type::Optional(_));
                    let needs_dyn_upcast = matches!((&p.ty, &got_ty), (Type::Class(sup), Type::Class(sub)) if sup != sub && self.typed.dyn_classes.contains(sup))
                        || matches!((&p.ty, &got_ty), (Type::Protocol(_), Type::Class(_)));
                    if needs_opt_wrap || needs_dyn_upcast {
                        let v = self.emit_value_coerced(expr_ref, Some(&p.ty), ctx);
                        if has_any_mut {
                            let tmp = self.fresh_tmp();
                            preamble.push_str(&format!("let {} = {}; ", tmp, v));
                            out_args.push(format!("&{}", tmp));
                            need_block = true;
                        } else {
                            out_args.push(format!("&({})", v));
                        }
                    } else {
                        let aliases_mut = root_var_name(expr_ref)
                            .map(|r| mut_roots.contains(r))
                            .unwrap_or(false);
                        if aliases_mut {
                            let tmp = self.fresh_tmp();
                            let v = self.emit_expr_val(expr_ref, ctx);
                            preamble.push_str(&format!("let {} = {}; ", tmp, v));
                            out_args.push(format!("&{}", tmp));
                            need_block = true;
                        } else {
                            out_args.push(self.emit_ref(expr_ref, ctx));
                        }
                    }
                }
                ParamMode::BorrowMut => {
                    out_args.push(self.emit_mut_ref(expr_ref, ctx));
                }
            }
        }

        (preamble, out_args, need_block)
    }

    fn emit_builtin_method(
        &mut self,
        recv: &Expr,
        method: &str,
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let rt = self
            .typed
            .node_types
            .get(&recv.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let is_list = matches!(rt, Type::List(_));
        let is_dict = matches!(rt, Type::Dict(_, _));

        // Pre-bind value arguments for mutating methods to avoid borrow conflicts.
        let mut pre = String::new();
        let mut arg_tmps = Vec::new();
        let mutating = is_mutating_builtin_method(is_list, is_dict, method);
        if mutating && !args.is_empty() {
            for a in args {
                let tmp = self.fresh_tmp();
                let v = self.emit_expr_val(&a.value, ctx);
                pre.push_str(&format!("let {} = {}; ", tmp, v));
                arg_tmps.push(tmp);
            }
        }

        let body = match &rt {
            Type::List(_) => match method {
                "append" => format!("({}).push({})", self.emit_mut_ref(recv, ctx), arg_tmps[0]),
                "pop" => {
                    let r = self.emit_mut_ref(recv, ctx);
                    if args.is_empty() {
                        format!("rat_list_pop({}, None)", r)
                    } else {
                        format!("rat_list_pop({}, Some({}))", r, arg_tmps[0])
                    }
                }
                "insert" => format!(
                    "rat_list_insert({}, {}, {})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0],
                    arg_tmps[1]
                ),
                "extend" => format!("({}).extend({})", self.emit_mut_ref(recv, ctx), arg_tmps[0]),
                "reverse" => format!("({}).reverse()", self.emit_mut_ref(recv, ctx)),
                "sort" => format!("rat_sort_list({})", self.emit_mut_ref(recv, ctx)),
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                "index" => format!(
                    "rat_list_index({}, {})",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "remove" => format!(
                    "rat_list_remove({}, &{})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                _ => "()".to_string(),
            },
            Type::Str => match method {
                "upper" => format!("({}).to_uppercase()", self.emit_ref(recv, ctx)),
                "lower" => format!("({}).to_lowercase()", self.emit_ref(recv, ctx)),
                "strip" => format!("({}).trim().to_string()", self.emit_ref(recv, ctx)),
                "lstrip" => format!("({}).trim_start().to_string()", self.emit_ref(recv, ctx)),
                "rstrip" => format!("({}).trim_end().to_string()", self.emit_ref(recv, ctx)),
                "split" => {
                    let r = self.emit_ref(recv, ctx);
                    if args.is_empty() {
                        format!("rat_str_split({}, None)", r)
                    } else {
                        let sep = self.emit_ref(&args[0].value, ctx);
                        format!("rat_str_split({}, Some(({}).as_str()))", r, sep)
                    }
                }
                "join" => {
                    let sep = self.emit_ref(recv, ctx);
                    let list = self.emit_ref(&args[0].value, ctx);
                    format!("({}).join(({}).as_str())", list, sep)
                }
                "replace" => format!(
                    "({}).replace(({}).as_str(), ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx),
                    self.emit_ref(&args[1].value, ctx)
                ),
                "startswith" => format!(
                    "({}).starts_with(({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "endswith" => format!(
                    "({}).ends_with(({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "find" => format!(
                    "rat_str_find({}, ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "count" => format!(
                    "rat_str_count({}, ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "isdigit" => format!(
                    "{{ let __rat_s = {}; !__rat_s.is_empty() && __rat_s.chars().all(|c| c.is_ascii_digit()) }}",
                    self.emit_ref(recv, ctx)
                ),
                _ => "()".to_string(),
            },
            Type::Dict(_, v_ty) => match method {
                "get" => {
                    let r = self.emit_ref(recv, ctx);
                    let k = self.emit_ref(&args[0].value, ctx);
                    if args.len() == 2 {
                        let d = self.emit_expr_val(&args[1].value, ctx);
                        format!("({}).get({}).cloned().unwrap_or({})", r, k, d)
                    } else if matches!(v_ty.as_ref(), Type::Class(_)) {
                        format!("({}).get({}).cloned().map(Box::new)", r, k)
                    } else {
                        format!("({}).get({}).cloned()", r, k)
                    }
                }
                "keys" => format!(
                    "({}).keys().cloned().collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "values" => format!(
                    "({}).values().cloned().collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "items" => format!(
                    "({}).iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "pop" => format!(
                    "rat_dict_pop({}, &{})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                _ => "()".to_string(),
            },
            Type::Set(_) => match method {
                "add" => format!(
                    "({{ ({}).insert({}); }})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "remove" => format!(
                    "rat_set_remove({}, &{})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "discard" => format!(
                    "({{ ({}).remove(&{}); }})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "pop" => format!("rat_set_pop({})", self.emit_mut_ref(recv, ctx)),
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                "union" => format!(
                    "({}).union(&{}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "intersection" => format!(
                    "({}).intersection(&{}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "difference" => format!(
                    "({}).difference(&{}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "issubset" => format!(
                    "({}).is_subset(&{})",
                    self.emit_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "issuperset" => format!(
                    "({}).is_superset(&{})",
                    self.emit_ref(recv, ctx),
                    arg_tmps[0]
                ),
                _ => "()".to_string(),
            },
            _ => "()".to_string(),
        };

        if !pre.is_empty() {
            format!("{{ {}{} }}", pre, body)
        } else {
            body
        }
    }

    fn emit_builtin(&mut self, name: &str, args: &[CallArg], ctx: &FnCtx) -> String {
        match name {
            "print" => {
                let mut sep = "String::from(\" \")".to_string();
                let mut end = "String::from(\"\\n\")".to_string();
                let mut parts = Vec::new();
                for a in args {
                    if let Some(kw) = &a.name {
                        if kw == "sep" {
                            sep = self.emit_expr_val(&a.value, ctx);
                        } else if kw == "end" {
                            end = self.emit_expr_val(&a.value, ctx);
                        }
                    } else {
                        let r = self.emit_ref(&a.value, ctx);
                        parts.push(format!("({}).rat_str()", r));
                    }
                }
                format!(
                    "{{ let __rat_parts = vec![{}]; print!(\"{{}}{{}}\", __rat_parts.join(&{}), {}); }}",
                    parts.join(", "),
                    sep,
                    end
                )
            }
            "len" => {
                let a0 = &args[0].value;
                let t = self.typed.node_types.get(&a0.id).cloned().unwrap_or(Type::Unknown);
                let r = self.emit_ref(a0, ctx);
                if t == Type::Str {
                    format!("(({}).chars().count() as i64)", r)
                } else {
                    format!("(({}).len() as i64)", r)
                }
            }
            "range" => match args.len() {
                1 => {
                    let stop = self.emit_expr_val(&args[0].value, ctx);
                    format!("RatRange::new(0i64, {}, 1i64)", stop)
                }
                2 => {
                    let start = self.emit_expr_val(&args[0].value, ctx);
                    let stop = self.emit_expr_val(&args[1].value, ctx);
                    format!("RatRange::new({}, {}, 1i64)", start, stop)
                }
                _ => {
                    let start = self.emit_expr_val(&args[0].value, ctx);
                    let stop = self.emit_expr_val(&args[1].value, ctx);
                    let step = self.emit_expr_val(&args[2].value, ctx);
                    format!("RatRange::new({}, {}, {})", start, stop, step)
                }
            },
            "str" => {
                if args.is_empty() {
                    "String::new()".to_string()
                } else {
                    let r = self.emit_ref(&args[0].value, ctx);
                    format!("({}).rat_str()", r)
                }
            }
            "int" => {
                let a0 = &args[0].value;
                let t = self.typed.node_types.get(&a0.id).cloned().unwrap_or(Type::Unknown);
                match t {
                    Type::Str => format!("rat_parse_int({})", self.emit_ref(a0, ctx)),
                    Type::Float | Type::Bool => format!("(({}) as i64)", self.emit_expr_val(a0, ctx)),
                    _ => self.emit_expr_val(a0, ctx),
                }
            }
            "float" => {
                let a0 = &args[0].value;
                let t = self.typed.node_types.get(&a0.id).cloned().unwrap_or(Type::Unknown);
                match t {
                    Type::Str => format!("rat_parse_float({})", self.emit_ref(a0, ctx)),
                    Type::Int => format!("(({}) as f64)", self.emit_expr_val(a0, ctx)),
                    Type::Bool => format!("(if {} {{ 1.0f64 }} else {{ 0.0f64 }})", self.emit_expr_val(a0, ctx)),
                    _ => self.emit_expr_val(a0, ctx),
                }
            }
            "bool" => self.emit_truthy(&args[0].value, ctx),
            "abs" => format!("({}).abs()", self.emit_expr_val(&args[0].value, ctx)),
            "min" | "max" => {
                let op = if name == "min" { "<" } else { ">" };
                if args.len() == 1 {
                    let r = self.emit_ref(&args[0].value, ctx);
                    format!(
                        "{{ let __rat_xs = {}; let mut __rat_best = __rat_xs[0].clone(); for __rat_x in __rat_xs.iter().skip(1) {{ if __rat_x {} &__rat_best {{ __rat_best = __rat_x.clone(); }} }} __rat_best }}",
                        r, op
                    )
                } else {
                    let mut is_float = false;
                    for a in args {
                        if self.typed.node_types.get(&a.value.id) == Some(&Type::Float) {
                            is_float = true;
                        }
                    }
                    let mut s = String::from("{ ");
                    let first = self.emit_value_coerced(
                        &args[0].value,
                        if is_float { Some(&Type::Float) } else { None },
                        ctx,
                    );
                    s.push_str(&format!("let mut __rat_best = {}; ", first));
                    for a in &args[1..] {
                        let v = self.emit_value_coerced(
                            &a.value,
                            if is_float { Some(&Type::Float) } else { None },
                            ctx,
                        );
                        s.push_str(&format!(
                            "let __rat_c = {}; if __rat_c {} __rat_best {{ __rat_best = __rat_c; }} ",
                            v, op
                        ));
                    }
                    s.push_str("__rat_best }");
                    s
                }
            }
            "sum" => {
                let a0 = &args[0].value;
                let t = self.typed.node_types.get(&a0.id).cloned().unwrap_or(Type::Unknown);
                let r = self.emit_ref(a0, ctx);
                match t {
                    Type::List(inner) | Type::Set(inner) if *inner == Type::Float => {
                        format!("({}).iter().copied().sum::<f64>()", r)
                    }
                    _ => format!("({}).iter().copied().sum::<i64>()", r),
                }
            }
            "sorted" => {
                let a0 = &args[0].value;
                let t = self.typed.node_types.get(&a0.id).cloned().unwrap_or(Type::Unknown);
                let r = self.emit_ref(a0, ctx);
                match t {
                    Type::Str => format!(
                        "{{ let mut __rat_v: Vec<String> = ({}).chars().map(|c| c.to_string()).collect(); rat_sort_list(&mut __rat_v); __rat_v }}",
                        r
                    ),
                    Type::Dict(_, _) => format!(
                        "({}).keys().cloned().collect::<Vec<_>>()",
                        r
                    ),
                    Type::Set(_) => format!("({}).iter().cloned().collect::<Vec<_>>()", r),
                    _ => format!("rat_sorted({})", r),
                }
            }
            "reversed" => {
                let it = self.emit_for_iter(&args[0].value, ctx);
                format!(
                    "{{ let mut __rat_v = ({}).into_iter().collect::<Vec<_>>(); __rat_v.reverse(); __rat_v }}",
                    it
                )
            }
            "enumerate" => {
                let it = self.emit_for_iter(&args[0].value, ctx);
                format!(
                    "({}).into_iter().enumerate().map(|(i, x)| (i as i64, x)).collect::<Vec<_>>()",
                    it
                )
            }
            "zip" => {
                let a = self.emit_for_iter(&args[0].value, ctx);
                let b = self.emit_for_iter(&args[1].value, ctx);
                format!(
                    "({}).into_iter().zip(({}).into_iter()).collect::<Vec<_>>()",
                    a, b
                )
            }
            "input" => {
                if args.is_empty() {
                    "rat_input(\"\")".to_string()
                } else {
                    format!("rat_input({})", self.emit_ref(&args[0].value, ctx))
                }
            }
            "list" => {
                if args.is_empty() {
                    "Vec::new()".to_string()
                } else {
                    let it = self.emit_for_iter(&args[0].value, ctx);
                    format!("({}).into_iter().collect::<Vec<_>>()", it)
                }
            }
            "set" => {
                if args.is_empty() {
                    "std::collections::BTreeSet::new()".to_string()
                } else {
                    let it = self.emit_for_iter(&args[0].value, ctx);
                    format!("({}).into_iter().collect::<std::collections::BTreeSet<_>>()", it)
                }
            }
            "open" => {
                let p = self.emit_ref(&args[0].value, ctx);
                let m = if args.len() == 2 {
                    self.emit_ref(&args[1].value, ctx)
                } else {
                    "\"r\"".to_string()
                };
                format!("rat_open({}, {})", p, m)
            }
            "round" => {
                let x = self.emit_expr_val(&args[0].value, ctx);
                if args.len() == 2 {
                    let n = self.emit_expr_val(&args[1].value, ctx);
                    format!("rat_round_digits(({}) as f64, {})", x, n)
                } else {
                    format!("rat_round_int(({}) as f64)", x)
                }
            }
            "gather" => {
                let tasks = self.emit_expr_val(&args[0].value, ctx);
                format!("rat_gather({})", tasks)
            }
            "sleep_ms" => {
                let ms = self.emit_expr_val(&args[0].value, ctx);
                if ctx.is_async && !self.in_try_closure() {
                    format!("rat_sleep_ms_async({}).await", ms)
                } else {
                    format!("rat_sleep_ms({})", ms)
                }
            }
            "map" => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_for_iter(&args[1].value, ctx);
                format!(
                    "{{ let __rat_f = {}; ({}).into_iter().map(|__rat_x| __rat_f.call(&mut (__rat_x,))).collect::<Vec<_>>() }}",
                    f, it
                )
            }
            "filter" => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_for_iter(&args[1].value, ctx);
                format!(
                    "{{ let __rat_f = {}; ({}).into_iter().filter(|__rat_x| __rat_f.call(&mut ((__rat_x).clone(),))).collect::<Vec<_>>() }}",
                    f, it
                )
            }
            _ => "()".to_string(),
        }
    }

    fn emit_math_fn(&mut self, name: &str, args: &[CallArg], ctx: &FnCtx) -> String {
        let a0 = self.emit_expr_val(&args[0].value, ctx);
        match name {
            "sqrt" => format!("(({}) as f64).sqrt()", a0),
            "floor" => format!("((({}) as f64).floor() as i64)", a0),
            "ceil" => format!("((({}) as f64).ceil() as i64)", a0),
            "sin" => format!("(({}) as f64).sin()", a0),
            "cos" => format!("(({}) as f64).cos()", a0),
            "tan" => format!("(({}) as f64).tan()", a0),
            "log" => format!("(({}) as f64).ln()", a0),
            "exp" => format!("(({}) as f64).exp()", a0),
            "pow" => {
                let a1 = self.emit_expr_val(&args[1].value, ctx);
                format!("(({}) as f64).powf(({}) as f64)", a0, a1)
            }
            _ => "0.0".to_string(),
        }
    }
}

trait OptionalBlock {
    fn with_optional_block(self, wrap: bool) -> String;
}

impl OptionalBlock for String {
    fn with_optional_block(self, wrap: bool) -> String {
        if wrap {
            format!("{{ {} }}", self)
        } else {
            self
        }
    }
}

fn is_place_expr(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. }
    )
}

fn root_var_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Name(n) => Some(n.as_str()),
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } => root_var_name(value),
        _ => None,
    }
}

fn opt_expr_rust(cg: &mut Codegen, opt: Option<&Expr>, ctx: &FnCtx) -> String {
    match opt {
        Some(e) => format!("Some({})", cg.emit_expr_val(e, ctx)),
        None => "None".to_string(),
    }
}

fn math_const_rust(name: &str) -> &'static str {
    match name {
        "pi" => "std::f64::consts::PI",
        "e" => "std::f64::consts::E",
        "inf" => "f64::INFINITY",
        _ => "0.0",
    }
}

fn format_float_lit(v: f64) -> String {
    if v.is_nan() {
        "f64::NAN".to_string()
    } else if v.is_infinite() {
        if v.is_sign_negative() {
            "f64::NEG_INFINITY".to_string()
        } else {
            "f64::INFINITY".to_string()
        }
    } else {
        let s = format!("{:?}", v);
        if s.contains('.') || s.contains('e') || s.contains('E') {
            format!("{}f64", s)
        } else {
            format!("{}.0f64", s)
        }
    }
}
