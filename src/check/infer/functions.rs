//! Checking whole functions and settling the types of their variables.

use super::*;

impl<'a> Checker<'a> {
    /// Has a `return` above told the type already?
    fn is_known(&self, ret: &Type) -> bool {
        let ret = self.store.deep_resolve(ret);
        !ret.has_unresolved_var() && !matches!(ret, Type::None | Type::Unknown)
    }

    pub(super) fn ensure_checked(&mut self, key: &str, call_span: Span) {
        let state = self
            .fn_state
            .get(key)
            .copied()
            .unwrap_or(VisitState::Done);
        if state == VisitState::Done {
            return;
        }
        if state == VisitState::Visiting {
            let gives_value = self.fn_defs.get(key).is_some_and(|f| returns_value(&f.body));
            let sig = self.typed.func_sigs.get(key).unwrap();
            if !sig.ret_annotated && !gives_value {
                let ret = sig.ret.clone();
                let _ = self.store.unify(&ret, &Type::None);
            } else if !sig.ret_annotated && !self.is_known(&sig.ret) {
                let param_str = sig
                    .params
                    .iter()
                    .map(|p| format!("{}: {}", p.name, p.ty.display()))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.diags.push(Diagnostic::new(
                    format!(
                        "recursive function `{}` needs a return type: `def {}({}) -> int:`",
                        sig.name, sig.name, param_str
                    ),
                    call_span,
                ));
            }
            return;
        }

        let Some(fdef) = self.fn_defs.get(key).copied() else {
            return;
        };
        let sig = self.typed.func_sigs.get(key).unwrap().clone();

        // Save caller context.
        let saved_fn_id = self.cur_fn_id;
        let saved_fn_key = self.cur_fn_key.clone();
        let saved_class = self.cur_class.clone();
        let saved_locals = std::mem::take(&mut self.cur_locals);
        let saved_local_spans = std::mem::take(&mut self.cur_local_spans);
        let saved_params = std::mem::take(&mut self.cur_params);
        let saved_narrowed = std::mem::take(&mut self.cur_narrowed);
        let saved_loops = std::mem::take(&mut self.cur_loops);
        let saved_lost = std::mem::take(&mut self.lost_facts);
        let saved_tps = std::mem::take(&mut self.cur_type_params);
        let saved_bounds = std::mem::take(&mut self.cur_type_param_bounds);
        let saved_is_async = std::mem::replace(&mut self.cur_is_async, sig.is_async);
        let (ret_ty, yield_ty) = match &sig.ret {
            Type::Gen(t) if sig.is_generator => (Type::None, Some((**t).clone())),
            _ if sig.is_generator => (Type::None, Some(Type::Unknown)),
            t => (t.clone(), None),
        };
        let saved_yield_ty = std::mem::replace(&mut self.cur_yield_ty, yield_ty);
        let saved_ret_ty = std::mem::replace(&mut self.cur_ret_ty, ret_ty);
        if let Some(cn) = &sig.class_name {
            if let Some(ci) = self.typed.classes.get(cn) {
                for tp in &ci.type_params {
                    self.cur_type_params.insert(tp.name.clone());
                    if let Some((b, _)) = &tp.bound {
                        self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
                    }
                }
            }
        }
        for tp in sig.outer_type_params.iter().chain(&sig.type_params) {
            self.cur_type_params.insert(tp.name.clone());
            if let Some((b, _)) = &tp.bound {
                self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
            }
        }
        let saved_ret_ann = std::mem::replace(&mut self.cur_ret_annotated, sig.ret_annotated);
        let saved_saw_ret = std::mem::replace(&mut self.cur_saw_return_value, false);

        self.fn_state.insert(key.to_string(), VisitState::Visiting);
        let errors = self.start_fn_errors();
        self.cur_fn_id = fdef.id;
        self.cur_fn_key = Some(key.to_string());
        self.cur_class = sig.class_name.clone();

        if sig.has_self {
            if let Some(cn) = &sig.class_name {
                let self_ty = if let Some(ei) = self.typed.enums.get(cn) {
                    Type::Enum(
                        cn.clone(),
                        ei.type_params
                            .iter()
                            .map(|tp| Type::Param(tp.name.clone()))
                            .collect(),
                    )
                } else {
                    let c_tps = self
                        .typed
                        .classes
                        .get(cn)
                        .map(|c| c.type_params.clone())
                        .unwrap_or_default();
                    if c_tps.is_empty() {
                        Type::Class(cn.clone())
                    } else {
                        Type::GenericClass(
                            cn.clone(),
                            c_tps.iter().map(|tp| Type::Param(tp.name.clone())).collect(),
                        )
                    }
                };
                self.cur_params.insert("self".to_string(), self_ty);
            }
        }
        for p in &sig.params {
            self.cur_params.insert(p.name.clone(), p.ty.clone());
            if let Some(d) = &p.default {
                let got = self.check_expr(d, Some(&p.ty), false);
                self.check_assign_compat(&p.ty, &got, d, None);
            }
        }

        for s in &fdef.shares {
            if let Some(ty) = s.param.as_ref().and_then(|p| self.cur_params.get(p)).cloned() {
                self.globals.insert(s.name.clone(), ty);
                self.global_spans.insert(s.name.clone(), fdef.name_span);
            }
        }

        for s in &fdef.body {
            self.check_stmt(s);
        }

        if !self.cur_ret_annotated {
            let final_ret = if sig.is_generator {
                self.store.deep_resolve(&sig.ret)
            } else if !self.cur_saw_return_value {
                let _ = self.store.unify(&self.cur_ret_ty, &Type::None);
                Type::None
            } else {
                self.store.deep_resolve(&self.cur_ret_ty)
            };
            if let Some(s) = self.typed.func_sigs.get_mut(key) {
                s.ret = final_ret;
            }
        }

        self.check_special_method(key, fdef.name_span);
        self.finalize_locals(fdef.id);
        self.end_fn_errors(fdef.id, errors);
        self.fn_state.insert(key.to_string(), VisitState::Done);

        // Restore caller context.
        self.cur_fn_id = saved_fn_id;
        self.cur_fn_key = saved_fn_key;
        self.cur_class = saved_class;
        self.cur_locals = saved_locals;
        self.cur_local_spans = saved_local_spans;
        self.cur_params = saved_params;
        self.cur_narrowed = saved_narrowed;
        self.cur_loops = saved_loops;
        self.lost_facts = saved_lost;
        self.cur_type_params = saved_tps;
        self.cur_type_param_bounds = saved_bounds;
        self.cur_is_async = saved_is_async;
        self.cur_ret_ty = saved_ret_ty;
        self.cur_yield_ty = saved_yield_ty;
        self.cur_ret_annotated = saved_ret_ann;
        self.cur_saw_return_value = saved_saw_ret;
    }

    /// Checks the signature of a method that Rat calls by itself, such as `__str__`.
    pub(super) fn check_special_method(&mut self, key: &str, span: Span) {
        let Some(sig) = self.typed.func_sigs.get(key).cloned() else {
            return;
        };
        let (Some(class), true) = (sig.class_name.clone(), sig.is_method) else {
            return;
        };
        let name = sig.name.as_str();
        if !is_read_only_method(name) {
            return;
        }
        let is_compare = COMPARE_METHODS.contains(&name);
        let want = match name {
            "__str__" | "__repr__" => Type::Str,
            "__len__" => Type::Int,
            _ => Type::Bool,
        };
        let ret = self.store.deep_resolve(&sig.ret);
        if ret != want && ret != Type::Unknown {
            self.diags.push(Diagnostic::new(
                format!("`{}` must return `{}`, not `{}`", name, want.display(), ret.display()),
                span,
            ));
        }
        if sig.is_async {
            self.diags.push(Diagnostic::new(format!("`{}` can't be `async`", name), span));
        }
        if !is_compare {
            if !sig.params.is_empty() {
                self.diags.push(Diagnostic::new(
                    format!("`{}` takes no arguments besides `self`", name),
                    span,
                ));
            }
            return;
        }
        let own = match sig.params.as_slice() {
            [p] => match self.store.deep_resolve(&p.ty) {
                Type::Class(c) => self.typed.is_subtype(&class, &c),
                Type::GenericClass(c, _) | Type::Enum(c, _) => c == class,
                Type::Unknown => true,
                _ => false,
            },
            _ => false,
        };
        if !own {
            let shown = crate::types::unmangle_display(&class);
            self.diags.push(
                Diagnostic::new(
                    format!("`{}` must take one other `{}`", name, shown),
                    span,
                )
                .with_help(format!("write `def {}(self, other: {}) -> bool:`", name, shown)),
            );
        }
        if name == "__ne__" && !self.typed.has_method(&class, "__eq__") {
            self.diags.push(Diagnostic::new("`__ne__` needs `__eq__` as well", span));
        }
    }

    /// Settles the types of the top-level variables that functions use.
    pub(super) fn finalize_globals(&mut self) {
        if !self.globals.is_empty() {
            self.cur_locals = std::mem::take(&mut self.globals);
            self.cur_local_spans = std::mem::take(&mut self.global_spans);
            self.finalize_locals(GLOBALS_ID);
        }
    }

    pub(super) fn finalize_locals(&mut self, fn_id: NodeId) {
        let numbers = std::mem::take(&mut self.pending_numbers);
        for (id, ty, span) in numbers {
            if id != fn_id {
                self.pending_numbers.push((id, ty, span));
                continue;
            }
            match self.store.deep_resolve(&ty) {
                t @ Type::Var(_) => {
                    let _ = self.store.unify(&t, &Type::Int);
                }
                Type::Int | Type::Float | Type::Unknown => {}
                other => self.diags.push(
                    Diagnostic::new(
                        format!("`sum` adds numbers, not `{}` values", other.display()),
                        span,
                    )
                    .with_help("annotate the list where it is created, e.g. `xs: list[int] = []`"),
                ),
            }
        }
        let defaults = std::mem::take(&mut self.pending_defaults);
        for (id, ty) in defaults {
            if id != fn_id {
                self.pending_defaults.push((id, ty));
                continue;
            }
            let t = self.store.deep_resolve(&ty);
            if let Type::Var(_) = t {
                let _ = self.store.unify(&t, &Type::Int);
            }
        }
        let mut out = HashMap::new();
        let locals = std::mem::take(&mut self.cur_locals);
        let spans = std::mem::take(&mut self.cur_local_spans);
        for (name, ty) in locals {
            let resolved = self.store.deep_resolve(&ty);
            // In `a = b = []`, `a` and `b` get the error.
            let is_hidden = name.starts_with(crate::parser::CHAIN_NAME);
            if resolved.has_unresolved_var() && !matches!(resolved, Type::Unknown) && !is_hidden {
                let span = spans.get(&name).copied().unwrap_or_else(Span::dummy);
                let msg = match &resolved {
                    Type::List(_) => format!(
                        "can't tell what type of items `{}` holds; write `{}: list[int] = []`",
                        name, name
                    ),
                    Type::Dict(_, _) => format!(
                        "can't tell what types `{}` holds; write `{}: dict[str, int] = {{}}`",
                        name, name
                    ),
                    Type::Set(_) => format!(
                        "can't tell what type of items `{}` holds; write `{}: set[int] = set()`",
                        name, name
                    ),
                    Type::Fn(_, _) => format!(
                        "can't infer the parameter types of `{}`; annotate them, e.g. `lambda (x: int): x`",
                        name
                    ),
                    _ => format!(
                        "can't infer type for `{}`; add a type annotation",
                        name
                    ),
                };
                self.diags.push(Diagnostic::new(msg, span));
            }
            out.insert(name, resolved);
        }
        self.typed.locals.insert(fn_id, out);
    }
}
