//! Checking enum variants, enum methods and `match` patterns.

use super::*;

impl<'a> Checker<'a> {
    pub(super) fn check_enum_unit_variant(
        &mut self,
        expr_id: NodeId,
        ei: &EnumInfo,
        explicit_targs: Option<Vec<Type>>,
        variant: &str,
        span: Span,
    ) -> Type {
        let Some(vi) = ei.variants.iter().find(|v| v.name == variant) else {
            self.diags.push(Diagnostic::new(
                format!("enum `{}` has no variant `{}`", ei.name, variant),
                span,
            ));
            return self.record_type(expr_id, Type::Unknown);
        };
        if !vi.fields.is_empty() {
            self.diags.push(Diagnostic::new(
                format!(
                    "variant `{}.{}` expects {} argument(s)",
                    ei.name,
                    variant,
                    vi.fields.len()
                ),
                span,
            ));
            return self.record_type(expr_id, Type::Unknown);
        }
        let targs = if let Some(et) = explicit_targs {
            if et.len() != ei.type_params.len() {
                self.diags.push(Diagnostic::new(
                    format!(
                        "`{}` expects {} type argument(s), got {}",
                        ei.name,
                        ei.type_params.len(),
                        et.len()
                    ),
                    span,
                ));
                return self.record_type(expr_id, Type::Unknown);
            }
            et
        } else {
            ei.type_params
                .iter()
                .map(|_| self.store.fresh_var())
                .collect()
        };
        self.typed.attr_info.insert(
            expr_id,
            AttrKind::EnumUnitVariant {
                enum_name: ei.name.clone(),
                variant: variant.to_string(),
            },
        );
        self.record_type(expr_id, Type::Enum(ei.name.clone(), targs))
    }

    pub(super) fn check_enum_variant_call(
        &mut self,
        call_id: NodeId,
        ei: &EnumInfo,
        explicit_targs: Option<Vec<Type>>,
        variant: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let Some(vi) = ei.variants.iter().find(|v| v.name == variant).cloned() else {
            self.diags.push(Diagnostic::new(
                format!("enum `{}` has no variant `{}`", ei.name, variant),
                span,
            ));
            return Type::Unknown;
        };
        let targs = if let Some(et) = explicit_targs {
            if et.len() != ei.type_params.len() {
                self.diags.push(Diagnostic::new(
                    format!(
                        "`{}` expects {} type argument(s), got {}",
                        ei.name,
                        ei.type_params.len(),
                        et.len()
                    ),
                    span,
                ));
                return Type::Unknown;
            }
            et
        } else {
            ei.type_params
                .iter()
                .map(|_| self.store.fresh_var())
                .collect()
        };
        let subst: HashMap<String, Type> = ei
            .type_params
            .iter()
            .zip(targs.iter())
            .map(|(tp, t)| (tp.name.clone(), t.clone()))
            .collect();
        let params: Vec<ParamInfo> = vi
            .fields
            .iter()
            .map(|(fn_name, fty, _)| ParamInfo {
                name: fn_name.clone(),
                ty: subst_type_params(fty, &subst),
                default: None,
                takes_items: false,
            })
            .collect();
        let label = format!("{}.{}", ei.name, variant);
        let arg_map = self.match_args(&label, &params, args, span);
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::EnumVariant {
                    enum_name: ei.name.clone(),
                    variant: variant.to_string(),
                },
                arg_map,
            },
        );
        self.store.deep_resolve(&Type::Enum(ei.name.clone(), targs))
    }

    pub(super) fn check_enum_method_call(
        &mut self,
        call_id: NodeId,
        enum_name: &str,
        enum_targs: &[Type],
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let key = format!("{}::{}", enum_name, method);
        if !self.typed.func_sigs.contains_key(&key) {
            let methods: Vec<String> = self
                .typed
                .enums
                .get(enum_name)
                .map(|e| e.methods.clone())
                .unwrap_or_default();
            let mut d = Diagnostic::new(
                format!("`{}` has no method `{}`", enum_name, method),
                span,
            );
            if let Some(s) = find_similar(method, methods.iter().map(|s| s.as_str())) {
                d = d.with_help(format!("did you mean `{}`?", s));
            }
            self.diags.push(d);
            return Type::Unknown;
        }
        self.ensure_checked(&key, span);
        let sig = self.typed.func_sigs.get(&key).unwrap().clone();
        let mut subst: HashMap<String, Type> = HashMap::new();
        if let Some(ei) = self.typed.enums.get(enum_name) {
            for (tp, t) in ei.type_params.iter().zip(enum_targs.iter()) {
                subst.insert(tp.name.clone(), t.clone());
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
        let arg_map = self.match_args(method, &inst_params, args, span);
        self.check_type_param_bounds(&sig.type_params, &subst, span);
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::EnumMethod {
                    enum_name: enum_name.to_string(),
                    method: method.to_string(),
                },
                arg_map,
            },
        );
        self.store.deep_resolve(&inst_ret)
    }

    pub(super) fn check_pattern(
        &mut self,
        pat: &Pattern,
        expected: &Type,
        binds: &mut Vec<(String, Type, Span)>,
        seen: &mut HashSet<String>,
    ) {
        let exp = self.store.deep_resolve(expected);
        self.record_type(pat.id, exp.clone());
        let is_any = matches!(pat.kind, PatternKind::Wildcard | PatternKind::Bind(_) | PatternKind::Or(_) | PatternKind::None);
        if let (Some(members), false) = (exp.members(), is_any) {
            let fits: Vec<Type> = members.iter().filter(|m| self.pattern_can_match(pat, m)).cloned().collect();
            match (&pat.kind, fits.as_slice()) {
                (_, []) => {
                    self.diags.push(Diagnostic::new(
                        format!("this pattern can't match `{}` here", exp.display()),
                        pat.span,
                    ));
                }
                (_, [one]) => self.check_pattern(pat, one, binds, seen),
                (PatternKind::Class { args, .. }, _) if args.is_empty() => {}
                (PatternKind::Class { class_name, args }, _)
                    if super::facts::BUILTIN_TYPES.contains(&class_name.as_str()) && args.len() == 1 && args[0].0.is_none() =>
                {
                    let all = Type::union(fits);
                    self.record_type(pat.id, all.clone());
                    self.check_pattern(&args[0].1, &all, binds, seen);
                }
                _ => {
                    let names: Vec<String> = fits.iter().map(|t| format!("`{}`", t.display())).collect();
                    self.diags.push(Diagnostic::new(
                        format!("this pattern matches {}; write a `case` for each", names.join(" and ")),
                        pat.span,
                    ));
                }
            }
            return;
        }
        match &pat.kind {
            PatternKind::Wildcard => {}
            PatternKind::Bind(name) => {
                if !seen.insert(name.clone()) {
                    self.diags.push(Diagnostic::new(
                        format!("duplicate pattern binding `{}`", name),
                        pat.span,
                    ));
                } else {
                    binds.push((name.clone(), exp, pat.span));
                }
            }
            PatternKind::None => {
                if !matches!(exp, Type::None | Type::Optional(_) | Type::Unknown) {
                    self.diags.push(Diagnostic::new(
                        format!("pattern `None` does not match `{}`", exp.display()),
                        pat.span,
                    ));
                }
            }
            PatternKind::Int(_) => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                if !matches!(exp, Type::Int | Type::Unknown) {
                    self.diags.push(Diagnostic::new(
                        format!("integer pattern does not match `{}`", exp.display()),
                        pat.span,
                    ));
                }
            }
            PatternKind::Float(_) => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                if !matches!(exp, Type::Float | Type::Unknown) {
                    self.diags.push(Diagnostic::new(
                        format!("float pattern does not match `{}`", exp.display()),
                        pat.span,
                    ));
                }
            }
            PatternKind::Bytes(_) => match &exp {
                Type::Optional(inner) => self.check_pattern(pat, inner, binds, seen),
                Type::Bytes | Type::Unknown => {}
                _ => self.diags.push(Diagnostic::new(format!("`bytes` pattern does not match `{}`", exp.display()), pat.span)),
            },
            PatternKind::Str(_) => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                if !matches!(exp, Type::Str | Type::Unknown) {
                    self.diags.push(Diagnostic::new(
                        format!("string pattern does not match `{}`", exp.display()),
                        pat.span,
                    ));
                }
            }
            PatternKind::Bool(_) => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                if !matches!(exp, Type::Bool | Type::Unknown) {
                    self.diags.push(Diagnostic::new(
                        format!("boolean pattern does not match `{}`", exp.display()),
                        pat.span,
                    ));
                }
            }
            PatternKind::Or(alts) => {
                for alt in alts {
                    let mut alt_binds = Vec::new();
                    let mut alt_seen = HashSet::new();
                    self.check_pattern(alt, &exp, &mut alt_binds, &mut alt_seen);
                    if !alt_binds.is_empty() {
                        self.diags.push(Diagnostic::new(
                            "bindings aren't allowed inside `|` patterns",
                            alt.span,
                        ));
                    }
                }
            }
            PatternKind::Tuple(elts) => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                match &exp {
                    Type::Tuple(tys) => {
                        if elts.len() != tys.len() {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "tuple pattern has {} elements, expected {}",
                                    elts.len(),
                                    tys.len()
                                ),
                                pat.span,
                            ));
                        } else {
                            for (p, t) in elts.iter().zip(tys.iter()) {
                                self.check_pattern(p, t, binds, seen);
                            }
                        }
                    }
                    Type::Unknown => {
                        for p in elts {
                            self.check_pattern(p, &Type::Unknown, binds, seen);
                        }
                    }
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("tuple pattern does not match `{}`", other.display()),
                            pat.span,
                        ));
                    }
                }
            }
            PatternKind::Variant {
                enum_path,
                variant,
                args,
                ..
            } => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                let Some(ei) = self.typed.enums.get(enum_path).cloned() else {
                    self.diags.push(Diagnostic::new(
                        format!("unknown enum `{}`", enum_path),
                        pat.span,
                    ));
                    return;
                };
                let targs = match &exp {
                    Type::Enum(en, ts) if en == enum_path => ts.clone(),
                    Type::Unknown => ei
                        .type_params
                        .iter()
                        .map(|_| self.store.fresh_var())
                        .collect(),
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "pattern `{}.{}` does not match `{}`",
                                enum_path,
                                variant,
                                other.display()
                            ),
                            pat.span,
                        ));
                        return;
                    }
                };
                let Some(vi) = ei.variants.iter().find(|v| v.name == *variant) else {
                    self.diags.push(Diagnostic::new(
                        format!("enum `{}` has no variant `{}`", enum_path, variant),
                        pat.span,
                    ));
                    return;
                };
                let subst: HashMap<String, Type> = ei
                    .type_params
                    .iter()
                    .zip(targs.iter())
                    .map(|(tp, t)| (tp.name.clone(), t.clone()))
                    .collect();
                let has_kw = args.iter().any(|(k, _)| k.is_some());
                if !has_kw {
                    if args.len() != vi.fields.len() {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "variant `{}.{}` expects {} field pattern(s), got {}",
                                enum_path,
                                variant,
                                vi.fields.len(),
                                args.len()
                            ),
                            pat.span,
                        ));
                        return;
                    }
                    for ((_, p), (_, fty, _)) in args.iter().zip(vi.fields.iter()) {
                        let resolved = subst_type_params(fty, &subst);
                        self.check_pattern(p, &resolved, binds, seen);
                    }
                } else {
                    for (kw, p) in args {
                        let Some(kname) = kw else {
                            self.diags.push(Diagnostic::new(
                                "mix of positional and keyword field patterns isn't supported",
                                p.span,
                            ));
                            continue;
                        };
                        if let Some((_, fty, _)) = vi.fields.iter().find(|(fn_n, _, _)| fn_n == kname)
                        {
                            let resolved = subst_type_params(fty, &subst);
                            self.check_pattern(p, &resolved, binds, seen);
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "variant `{}.{}` has no field `{}`",
                                    enum_path, variant, kname
                                ),
                                p.span,
                            ));
                        }
                    }
                }
            }
            PatternKind::Class { class_name, args } => {
                if let Type::Optional(inner) = &exp {
                    self.check_pattern(pat, inner, binds, seen);
                    return;
                }
                if super::facts::BUILTIN_TYPES.contains(&class_name.as_str()) && !self.typed.classes.contains_key(class_name) {
                    if exp != Type::Unknown && !exp.is_builtin(class_name) {
                        self.diags.push(Diagnostic::new(
                            format!("pattern `{}()` does not match `{}`", class_name, exp.display()),
                            pat.span,
                        ));
                    } else if args.len() > 1 || args.iter().any(|(name, _)| name.is_some()) {
                        self.diags.push(Diagnostic::new(
                            format!("pattern `{}()` takes at most one name for the value, e.g. `{}(x)`", class_name, class_name),
                            pat.span,
                        ));
                    } else if let Some((_, p)) = args.first() {
                        self.check_pattern(p, &exp, binds, seen);
                    }
                    return;
                }
                let Some(ci) = self.typed.classes.get(class_name).cloned() else {
                    self.diags.push(Diagnostic::new(
                        format!("unknown class `{}`", class_name),
                        pat.span,
                    ));
                    return;
                };
                let subst: HashMap<String, Type> = match &exp {
                    Type::Class(cn) if self.typed.is_subtype(class_name, cn) || cn == class_name => {
                        HashMap::new()
                    }
                    Type::GenericClass(cn, ts) if cn == class_name => ci
                        .type_params
                        .iter()
                        .zip(ts.iter())
                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                        .collect(),
                    Type::Unknown => HashMap::new(),
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "class pattern `{}` does not match `{}`",
                                class_name,
                                other.display()
                            ),
                            pat.span,
                        ));
                        return;
                    }
                };
                let has_kw = args.iter().any(|(k, _)| k.is_some());
                if !has_kw {
                    if args.len() > ci.fields.len() {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "class `{}` has {} field(s), got {} pattern(s)",
                                class_name,
                                ci.fields.len(),
                                args.len()
                            ),
                            pat.span,
                        ));
                        return;
                    }
                    for ((_, p), fi) in args.iter().zip(ci.fields.iter()) {
                        let resolved = subst_type_params(&fi.ty, &subst);
                        self.check_pattern(p, &resolved, binds, seen);
                    }
                } else {
                    for (kw, p) in args {
                        let Some(kname) = kw else {
                            self.diags.push(Diagnostic::new(
                                "mix of positional and keyword field patterns isn't supported",
                                p.span,
                            ));
                            continue;
                        };
                        if let Some(fi) = ci.fields.iter().find(|f| f.name == *kname) {
                            let resolved = subst_type_params(&fi.ty, &subst);
                            self.check_pattern(p, &resolved, binds, seen);
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("class `{}` has no field `{}`", class_name, kname),
                                p.span,
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Can `pat` match a value of type `ty`?
    pub(super) fn pattern_can_match(&self, pat: &Pattern, ty: &Type) -> bool {
        match &pat.kind {
            PatternKind::Wildcard | PatternKind::Bind(_) => true,
            PatternKind::None => matches!(ty, Type::None | Type::Optional(_)),
            PatternKind::Int(_) => *ty == Type::Int,
            PatternKind::Float(_) => *ty == Type::Float,
            PatternKind::Str(_) => *ty == Type::Str,
            PatternKind::Bytes(_) => *ty == Type::Bytes,
            PatternKind::Bool(_) => *ty == Type::Bool,
            PatternKind::Or(alts) => alts.iter().any(|a| self.pattern_can_match(a, ty)),
            PatternKind::Tuple(items) => matches!(ty, Type::Tuple(ts) if ts.len() == items.len()),
            PatternKind::Variant { enum_path, .. } => matches!(ty, Type::Enum(e, _) if e == enum_path),
            PatternKind::Class { class_name, .. } => self.typed.instance_of(ty, class_name).0,
        }
    }

    /// Do the unguarded ones of `arms` match every value of type `ty`?
    pub(super) fn arms_cover(&mut self, ty: &Type, arms: &[MatchArm]) -> bool {
        let count = self.diags.len();
        let span = arms.last().map_or(Span::new(0, 0, 0, 0), |a| a.span);
        self.check_match_exhaustive(ty, arms, span);
        let is_all = self.diags.len() == count;
        self.diags.truncate(count);
        is_all
    }

    pub(super) fn pattern_is_irrefutable(&self, pat: &Pattern, ty: &Type) -> bool {
        match &pat.kind {
            PatternKind::Wildcard | PatternKind::Bind(_) => true,
            PatternKind::None => *ty == Type::None,
            PatternKind::Or(alts) => alts.iter().any(|a| self.pattern_is_irrefutable(a, ty)),
            PatternKind::Tuple(elts) => match ty {
                Type::Tuple(tys) if tys.len() == elts.len() => elts
                    .iter()
                    .zip(tys.iter())
                    .all(|(p, t)| self.pattern_is_irrefutable(p, t)),
                _ => false,
            },
            PatternKind::Class { class_name, args } if ty.is_builtin(class_name) => {
                args.iter().all(|(_, p)| self.pattern_is_irrefutable(p, ty))
            }
            PatternKind::Class { class_name, args } => {
                let matches_exact = match ty {
                    Type::Class(_) | Type::Protocol(_) => self.typed.instance_of(ty, class_name).1,
                    Type::GenericClass(cn, _) => cn == class_name,
                    _ => false,
                };
                if !matches_exact {
                    return false;
                }
                let Some(ci) = self.typed.classes.get(class_name) else {
                    return false;
                };
                args.iter().enumerate().all(|(i, (kw, p))| {
                    let fty = match kw {
                        Some(k) => ci.fields.iter().find(|f| f.name == *k).map(|f| &f.ty),
                        None => ci.fields.get(i).map(|f| &f.ty),
                    };
                    fty.map(|t| self.pattern_is_irrefutable(p, t))
                        .unwrap_or(false)
                })
            }
            _ => false,
        }
    }

    pub(super) fn collect_covered_variants(
        &self,
        pat: &Pattern,
        enum_name: &str,
        targs: &[Type],
        out: &mut HashSet<String>,
    ) {
        match &pat.kind {
            PatternKind::Or(alts) => {
                for a in alts {
                    self.collect_covered_variants(a, enum_name, targs, out);
                }
            }
            PatternKind::Variant {
                enum_path,
                variant,
                args,
                ..
            } if enum_path == enum_name => {
                let Some(ei) = self.typed.enums.get(enum_name) else {
                    return;
                };
                let Some(vi) = ei.variants.iter().find(|v| v.name == *variant) else {
                    return;
                };
                let subst: HashMap<String, Type> = ei
                    .type_params
                    .iter()
                    .zip(targs.iter())
                    .map(|(tp, t)| (tp.name.clone(), t.clone()))
                    .collect();
                let all_irref = args.iter().enumerate().all(|(i, (kw, p))| {
                    let fty = match kw {
                        Some(k) => vi.fields.iter().find(|(n, _, _)| n == k).map(|(_, t, _)| t),
                        None => vi.fields.get(i).map(|(_, t, _)| t),
                    };
                    fty.map(|t| {
                        let resolved = subst_type_params(t, &subst);
                        self.pattern_is_irrefutable(p, &resolved)
                    })
                    .unwrap_or(false)
                });
                if all_irref {
                    out.insert(variant.clone());
                }
            }
            _ => {}
        }
    }

    pub(super) fn check_match_exhaustive(&mut self, subj_ty: &Type, arms: &[MatchArm], span: Span) {
        if matches!(subj_ty, Type::Unknown) {
            return;
        }
        let unguarded: Vec<&Pattern> = arms
            .iter()
            .filter(|a| a.guard.is_none())
            .map(|a| &a.pattern)
            .collect();
        if unguarded
            .iter()
            .any(|p| self.pattern_is_irrefutable(p, subj_ty))
        {
            return;
        }
        match subj_ty {
            Type::Bool => {
                let mut seen_t = false;
                let mut seen_f = false;
                fn mark_bool(p: &Pattern, t: &mut bool, f: &mut bool) {
                    match &p.kind {
                        PatternKind::Bool(true) => *t = true,
                        PatternKind::Bool(false) => *f = true,
                        PatternKind::Or(alts) => {
                            for a in alts {
                                mark_bool(a, t, f);
                            }
                        }
                        _ => {}
                    }
                }
                for p in unguarded {
                    mark_bool(p, &mut seen_t, &mut seen_f);
                }
                if !(seen_t && seen_f) {
                    self.diags.push(Diagnostic::new(
                        "non-exhaustive match on `bool`: cover both `True` and `False` or add `case _:`",
                        span,
                    ));
                }
            }
            Type::Union(members) => {
                let mut missing = Vec::new();
                for m in members {
                    if !self.arms_cover(m, arms) {
                        missing.push(format!("`{}`", m.display()));
                    }
                }
                if !missing.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!("non-exhaustive match on `{}`: missing {}", subj_ty.display(), missing.join(", ")),
                        span,
                    ));
                }
            }
            Type::Optional(inner) => {
                let has_none = unguarded.iter().any(|p| {
                    fn is_none_pat(p: &Pattern) -> bool {
                        match &p.kind {
                            PatternKind::None => true,
                            PatternKind::Or(alts) => alts.iter().any(is_none_pat),
                            _ => false,
                        }
                    }
                    is_none_pat(p)
                });
                let has_some = self.arms_cover(inner, arms);
                if !has_none || !has_some {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "non-exhaustive match on `{}`: cover `None` and add a catch-all `case _:` arm",
                            subj_ty.display()
                        ),
                        span,
                    ));
                }
            }
            Type::Enum(en, targs) => {
                let Some(ei) = self.typed.enums.get(en).cloned() else {
                    return;
                };
                let mut covered = HashSet::new();
                for p in unguarded {
                    self.collect_covered_variants(p, en, targs, &mut covered);
                }
                let missing: Vec<String> = ei
                    .variants
                    .iter()
                    .filter(|v| !covered.contains(&v.name))
                    .map(|v| format!("{}.{}", en, v.name))
                    .collect();
                if !missing.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "non-exhaustive match on `{}`: missing {}",
                            subj_ty.display(),
                            missing.join(", ")
                        ),
                        span,
                    ));
                }
            }
            other => {
                self.diags.push(Diagnostic::new(
                    format!(
                        "non-exhaustive match on `{}`: add a catch-all `case _:` arm",
                        other.display()
                    ),
                    span,
                ));
            }
        }
    }
}
