//! Collecting imports, classes, enums and function signatures, and resolving annotations.

use super::*;
use crate::check::hashable::HASHABLE;

impl<'a> Checker<'a> {
    pub(super) fn collect_imports(&mut self) {
        let mut seen_crates: HashMap<String, (CrateSpec, Span)> = HashMap::new();
        for item in &self.program.items {
            if let TopItem::CrateDep { name, spec, span } = item {
                if let Some((prev, _)) = seen_crates.get(name) {
                    if prev != spec {
                        self.diags.push(Diagnostic::new(
                            format!("conflicting dependency specifications for crate `{}`", name),
                            *span,
                        ));
                    }
                } else {
                    seen_crates.insert(name.clone(), (spec.clone(), *span));
                    self.typed.crate_deps.push((name.clone(), spec.clone()));
                }
            }
            if let TopItem::Import(imp) = item {
                match imp {
                    ImportStmt::Import {
                        module,
                        alias,
                        span,
                    } => {
                        if module == "math" {
                            let local = alias.clone().unwrap_or_else(|| "math".into());
                            self.typed.imports.math_alias = Some(local);
                        } else if module == "os" {
                            let local = alias.clone().unwrap_or_else(|| "os".into());
                            self.typed.imports.os_alias = Some(local);
                        } else if module == "sys" {
                            let local = alias.clone().unwrap_or_else(|| "sys".into());
                            self.typed.imports.sys_alias = Some(local);
                        } else if module == "typing" {
                            // Ignored.
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("module `{}` isn't supported in Rat yet", module),
                                *span,
                            ));
                        }
                    }
                    ImportStmt::FromImport {
                        module,
                        names,
                        span,
                    } => {
                        if module == "typing" {
                            // Ignored.
                        } else if module == "math" {
                            for (name, alias) in names {
                                if !MATH_FUNCTIONS.contains(&name.as_str())
                                    && !MATH_CONSTANTS.contains(&name.as_str())
                                {
                                    self.diags.push(Diagnostic::new(
                                        format!("`math` has no `{}`", name),
                                        *span,
                                    ));
                                    continue;
                                }
                                let local = alias.clone().unwrap_or_else(|| name.clone());
                                self.typed.imports.math_from.insert(local, name.clone());
                            }
                        } else if module == "os" {
                            for (name, alias) in names {
                                if !OS_FUNCTIONS.contains(&name.as_str()) {
                                    self.diags.push(Diagnostic::new(
                                        format!("`os` has no `{}`", name),
                                        *span,
                                    ));
                                    continue;
                                }
                                let local = alias.clone().unwrap_or_else(|| name.clone());
                                self.typed.imports.os_from.insert(local, name.clone());
                            }
                        } else if module == "sys" {
                            for (name, alias) in names {
                                if name != "argv" && !SYS_FUNCTIONS.contains(&name.as_str()) {
                                    self.diags.push(Diagnostic::new(
                                        format!("`sys` has no `{}`", name),
                                        *span,
                                    ));
                                    continue;
                                }
                                let local = alias.clone().unwrap_or_else(|| name.clone());
                                self.typed.imports.sys_from.insert(local, name.clone());
                            }
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("module `{}` isn't supported in Rat yet", module),
                                *span,
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Does `name` mean the `os` module here?
    pub(super) fn is_os(&self, name: &str) -> bool {
        self.typed.imports.os_alias.as_deref() == Some(name) && self.lookup_declared(name).is_none()
    }

    pub(super) fn is_exception_class(&self, name: &str) -> bool {
        is_exception(name) && !self.typed.classes.contains_key(name)
            || self.typed.user_exceptions.iter().any(|(n, _)| n == name)
    }

    pub(super) fn collect_classes(&mut self) {
        // First detect Protocol definitions (`class P(Protocol):`).
        let mut proto_names: HashSet<String> = HashSet::new();
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                if c.base.as_ref().map(|(b, _)| b.as_str()) == Some("Protocol") {
                    if !c.fields.is_empty() {
                        self.diags.push(Diagnostic::new(
                            "protocols can only declare methods, not fields",
                            c.fields[0].span,
                        ));
                    }
                    if !c.type_params.is_empty() {
                        self.diags.push(Diagnostic::new(
                            "generic protocols aren't supported yet",
                            c.span,
                        ));
                    }
                    proto_names.insert(c.name.clone());
                    self.typed.protocols.insert(
                        c.name.clone(),
                        ProtocolInfo {
                            name: c.name.clone(),
                            methods: Vec::new(),
                        },
                    );
                }
            }
        }

        // First detect user exception classes (fixpoint handles chains like DbError(AppError)).
        let mut exc_names: HashSet<String> = BUILTIN_EXCEPTIONS
            .iter()
            .map(|s| s.to_string())
            .filter(|s| !self.program.items.iter().any(|i| matches!(i, TopItem::Class(c) if c.name == *s)))
            .collect();
        let mut user_exc_set: HashSet<String> = HashSet::new();
        loop {
            let mut added = false;
            for item in &self.program.items {
                if let TopItem::Class(c) = item {
                    if user_exc_set.contains(&c.name) {
                        continue;
                    }
                    if let Some(base) = c.exc_base.as_ref().or(c.base.as_ref().map(|(b, _)| b)) {
                        if exc_names.contains(base) {
                            user_exc_set.insert(c.name.clone());
                            exc_names.insert(c.name.clone());
                            self.typed
                                .user_exceptions
                                .push((c.name.clone(), base.clone()));
                            added = true;
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }

        // Register regular class names so field types can reference other classes.
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                if user_exc_set.contains(&c.name) && c.exc_base.is_none() || proto_names.contains(&c.name) {
                    continue;
                }
                self.typed
                    .class_bases
                    .insert(c.name.clone(), c.base.as_ref().map(|(b, _)| b.clone()));
                if self.typed.classes.contains_key(&c.name) {
                    self.diags.push(Diagnostic::new(
                        format!("class `{}` is defined more than once", c.name),
                        c.span,
                    ));
                    continue;
                }
                self.typed.classes.insert(
                    c.name.clone(),
                    ClassInfo {
                        name: c.name.clone(),
                        type_params: c.type_params.clone(),
                        base: c.base.as_ref().map(|(b, _)| b.clone()),
                        fields: Vec::new(),
                        methods: Vec::new(),
                        has_init: false,
                        is_frozen: c.is_frozen,
                        has_str: false,
                    },
                );
            }
        }

        // Resolve protocol method signatures now that all class and protocol names exist.
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                if !proto_names.contains(&c.name) {
                    continue;
                }
                let mut pmethods = Vec::new();
                for m in &c.methods {
                    if !m.type_params.is_empty() {
                        self.diags.push(Diagnostic::new(
                            "generic methods aren't supported on protocols or base classes with subclasses yet",
                            m.name_span,
                        ));
                    }
                    let has_self =
                        m.params.first().map(|p| p.name == "self").unwrap_or(false);
                    let mut params = Vec::new();
                    let mut pmodes = Vec::new();
                    for (i, p) in m.params.iter().enumerate() {
                        if i == 0 && has_self {
                            continue;
                        }
                        let ty = if let Some(ann) = &p.ann {
                            self.resolve_type_ann(ann)
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "parameter `{}` needs a type, e.g. `{}: int`",
                                    p.name, p.name
                                ),
                                p.span,
                            ));
                            Type::Unknown
                        };
                        pmodes.push(if ty.is_copy() {
                            ParamMode::Owned
                        } else {
                            ParamMode::Borrow
                        });
                        params.push(ParamInfo {
                            name: p.name.clone(),
                            ty,
                            default: p.default.clone(),
                            takes_items: p.ann.as_ref().is_some_and(crate::iterators::takes_items),
                        });
                    }
                    let ret = if let Some(ann) = &m.ret_ann {
                        self.resolve_type_ann(ann)
                    } else {
                        Type::None
                    };
                    pmethods.push(ProtocolMethodInfo {
                        name: m.name.clone(),
                        params,
                        ret,
                        self_mut: false,
                        param_modes: pmodes,
                    });
                }
                if let Some(pi) = self.typed.protocols.get_mut(&c.name) {
                    pi.methods = pmethods;
                }
            }
        }

        // Now resolve field types (with class type params in scope).
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                if user_exc_set.contains(&c.name) && c.exc_base.is_none() || proto_names.contains(&c.name) {
                    continue;
                }
                let saved_tps = std::mem::take(&mut self.cur_type_params);
                let saved_bounds = std::mem::take(&mut self.cur_type_param_bounds);
                for tp in &c.type_params {
                    self.cur_type_params.insert(tp.name.clone());
                    if let Some((b, _)) = &tp.bound {
                        self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
                    }
                }
                let mut fields = Vec::new();
                for f in &c.fields {
                    let ty = self.resolve_type_ann(&f.ann);
                    fields.push(FieldInfo {
                        name: f.name.clone(),
                        ty,
                        default: f.default.clone(),
                    });
                }
                self.cur_type_params = saved_tps;
                self.cur_type_param_bounds = saved_bounds;
                let mut methods = Vec::new();
                let mut has_init = false;
                let mut has_str = false;
                for m in &c.methods {
                    methods.push(m.name.clone());
                    if m.name == "__init__" {
                        has_init = true;
                    }
                    if m.name == "__str__" {
                        has_str = true;
                    }
                }
                if let Some(info) = self.typed.classes.get_mut(&c.name) {
                    info.fields = fields;
                    info.methods = methods;
                    info.has_init = has_init;
                    info.has_str = has_str;
                }
            }
        }

        // Compute descendants and dyn_classes (any class with at least one subclass).
        let class_names: Vec<String> = self.typed.classes.keys().cloned().collect();
        for cname in class_names.iter().filter(|c| !crate::bases::is_copy(c)) {
            let mut cur = self.typed.class_bases.get(cname).and_then(|b| b.clone());
            while let Some(base) = cur {
                let anc = crate::bases::original(&base).to_string();
                self.typed
                    .class_descendants
                    .entry(anc.clone())
                    .or_default()
                    .push(cname.clone());
                self.typed.dyn_classes.insert(anc.clone());
                cur = self.typed.class_bases.get(&base).and_then(|b| b.clone());
            }
        }
        for v in self.typed.class_descendants.values_mut() {
            v.sort();
            v.dedup();
        }
    }

    pub(super) fn check_method_overrides(&mut self) {
        let mut checks = Vec::new();
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                // The nearest class has the methods of those above it, unless it is a copy.
                let above = self.typed.classes_above(&c.name);
                let is_line = c.base.as_ref().is_some_and(|(b, _)| crate::bases::is_copy(b));
                let above = &above[..if is_line { above.len() } else { above.len().min(1) }];
                for m in &c.methods {
                    if m.name == "__init__" || m.name.starts_with("__rat_super_") {
                        continue;
                    }
                    let child_key = format!("{}::{}", c.name, m.name);
                    let Some(csig) = self.typed.func_sigs.get(&child_key) else { continue };
                    for bname in above {
                        let Some(psig) = self.typed.func_sigs.get(&format!("{}::{}", bname, m.name)) else { continue };
                        let params_match = csig.params.len() == psig.params.len()
                            && csig
                                .params
                                .iter()
                                .zip(psig.params.iter())
                                .all(|(a, b)| a.ty == b.ty);
                        let ret_match = !csig.ret_annotated
                            || !psig.ret_annotated
                            || csig.ret == psig.ret;
                        if !params_match || !ret_match {
                            checks.push((m.name.clone(), bname.clone(), m.name_span));
                            break;
                        }
                    }
                }
            }
        }
        for (mname, bname, span) in checks {
            self.diags.push(Diagnostic::new(
                format!(
                    "override `{}` must have the same parameters and return type as in `{}`",
                    mname, bname
                ),
                span,
            ));
        }
    }

    pub(super) fn check_class_cycles(&mut self) {
        let names: Vec<String> = self.typed.classes.keys().cloned().collect();
        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        for name in names {
            self.dfs_class_cycle(&name, &mut visiting, &mut visited);
        }
    }

    pub(super) fn dfs_class_cycle(
        &mut self,
        name: &str,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) {
        if visited.contains(name) {
            return;
        }
        visiting.insert(name.to_string());
        let field_types: Vec<(String, Type)> = self
            .typed
            .classes
            .get(name)
            .map(|c| c.fields.iter().map(|f| (f.name.clone(), f.ty.clone())).collect())
            .unwrap_or_default();
        for (fname, fty) in field_types {
            let mut deps = Vec::new();
            self.direct_class_deps(&fty, &mut deps);
            for dep in deps {
                if visiting.contains(&dep) {
                    let span = self
                        .program
                        .items
                        .iter()
                        .find_map(|it| match it {
                            TopItem::Class(c) if c.name == name => {
                                c.fields.iter().find(|f| f.name == fname).map(|f| f.span)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(Span::dummy);
                    self.diags.push(Diagnostic::new(
                        format!(
                            "class `{}` contains itself directly via field `{}` (not supported yet)",
                            name, fname
                        ),
                        span,
                    ));
                } else {
                    self.dfs_class_cycle(&dep, visiting, visited);
                }
            }
        }
        visiting.remove(name);
        visited.insert(name.to_string());
    }

    pub(super) fn check_class_field_defaults(&mut self) {
        let mut checks = Vec::new();
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                for f in &c.fields {
                    if let Some(d) = &f.default {
                        let ty = self
                            .typed
                            .classes
                            .get(&c.name)
                            .and_then(|ci| ci.fields.iter().find(|fi| fi.name == f.name))
                            .map(|fi| fi.ty.clone())
                            .unwrap_or(Type::Unknown);
                        checks.push((d, ty));
                    }
                }
            }
        }
        for (expr, expected) in checks {
            let got = self.check_expr(expr, Some(&expected), false);
            self.check_assign_compat(&expected, &got, expr, None);
        }
    }

    pub(super) fn compute_protocol_impls(&mut self) {
        let pnames: Vec<String> = self.typed.protocols.keys().cloned().collect();
        let mut cnames: Vec<String> = self.typed.classes.keys().cloned().collect();
        cnames.sort();
        for pname in pnames {
            let mut impls = Vec::new();
            for cname in &cnames {
                let is_generic = self
                    .typed
                    .classes
                    .get(cname)
                    .map(|c| !c.type_params.is_empty())
                    .unwrap_or(true);
                if is_generic {
                    continue;
                }
                if self.class_conforms_to_protocol(cname, &pname).is_ok() {
                    impls.push(cname.clone());
                }
            }
            self.typed.protocol_impls.insert(pname, impls);
        }
    }

    pub(super) fn class_conforms_to_protocol(&self, cname: &str, pname: &str) -> Result<(), String> {
        let Some(pinfo) = self.typed.protocols.get(pname) else {
            return Err(format!("unknown protocol `{}`", pname));
        };
        for pm in &pinfo.methods {
            let key = format!("{}::{}", cname, pm.name);
            let Some(csig) = self.typed.func_sigs.get(&key) else {
                return Err(format!("missing method `{}`", pm.name));
            };
            if csig.params.len() != pm.params.len() {
                return Err(format!(
                    "method `{}` has {} parameter(s), expected {}",
                    pm.name,
                    csig.params.len(),
                    pm.params.len()
                ));
            }
            for (cp, pp) in csig.params.iter().zip(pm.params.iter()) {
                let ct = self.store.deep_resolve(&cp.ty);
                let pt = self.store.deep_resolve(&pp.ty);
                if ct != pt {
                    return Err(format!(
                        "method `{}` parameter `{}` has type `{}`, expected `{}`",
                        pm.name,
                        cp.name,
                        ct.display(),
                        pt.display()
                    ));
                }
            }
            let cret = self.store.deep_resolve(&csig.ret);
            let pret = self.store.deep_resolve(&pm.ret);
            if csig.ret_annotated && cret != pret {
                return Err(format!(
                    "method `{}` returns `{}`, expected `{}`",
                    pm.name,
                    cret.display(),
                    pret.display()
                ));
            }
            if !csig.ret_annotated && pret != Type::None {
                return Err(format!(
                    "method `{}` needs return type annotation `-> {}`",
                    pm.name,
                    pret.display()
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_type_param_bounds(
        &mut self,
        type_params: &[TypeParam],
        subst: &HashMap<String, Type>,
        span: Span,
    ) {
        for tp in type_params {
            let Some((pname, _)) = &tp.bound else {
                continue;
            };
            if pname == HASHABLE {
                let ty = subst.get(&tp.name).map(|t| self.store.deep_resolve(t));
                if let Some(ty) = ty.filter(|t| !matches!(t, Type::Unknown | Type::Var(_)) && !self.is_key(t)) {
                    let d = Diagnostic::new(
                        format!("`{}` can't be a dict key or set item, as `{}` has to be here", ty.display(), tp.name),
                        span,
                    );
                    self.diags.push(d.with_help_from(match ty {
                        Type::Param(p) => Some(format!("write `[{}: Hashable]`", p)),
                        _ => None,
                    }));
                }
                continue;
            }
            let is_order = pname.starts_with(crate::modules::ORDER);
            let full = pname;
            let pname = &pname.trim_start_matches(crate::modules::ORDER).to_string();
            if !self.typed.protocols.contains_key(pname) {
                self.diags.push(Diagnostic::new(
                    format!("unknown protocol bound `{}`", pname),
                    tp.span,
                ));
                continue;
            }
            let Some(raw_ty) = subst.get(&tp.name) else {
                continue;
            };
            let ty = self.store.deep_resolve(raw_ty);
            if ty == Type::Unknown || matches!(ty, Type::Var(_)) {
                continue;
            }
            match &ty {
                Type::Class(cname) => {
                    if let Err(reason) = self.class_conforms_to_protocol(cname, pname) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "`{}` does not implement protocol `{}` ({})",
                                cname, pname, reason
                            ),
                            span,
                        ));
                    }
                }
                Type::Protocol(q) if q == pname => {}
                Type::Param(u) if self.cur_type_param_bounds.get(u) == Some(full) => {}
                Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::List(_) | Type::Tuple(_) | Type::Items(_) if is_order => {}
                other => {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "`{}` does not implement protocol `{}`",
                            other.display(),
                            pname
                        ),
                        span,
                    ));
                }
            }
        }
    }

    pub(super) fn collect_functions(&mut self) {
        for item in &self.program.items {
            match item {
                TopItem::Func(f) => {
                    self.register_func(&f.name, f, None);
                }
                TopItem::ExternFunc(ef) => {
                    let mut params = Vec::new();
                    for p in &ef.params {
                        let ty = if let Some(ann) = &p.ann {
                            self.resolve_type_ann(ann)
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "extern function parameter `{}` needs a type, e.g. `{}: int`",
                                    p.name, p.name
                                ),
                                p.span,
                            ));
                            Type::Unknown
                        };
                        params.push(ParamInfo {
                            name: p.name.clone(),
                            ty,
                            default: None,
                            takes_items: p.ann.as_ref().is_some_and(crate::iterators::takes_items),
                        });
                    }
                    let ret = if let Some(ann) = &ef.ret_ann {
                        self.resolve_type_ann(ann)
                    } else {
                        Type::None
                    };
                    let rust_path = ef
                        .rust_target
                        .clone()
                        .unwrap_or_else(|| ef.name.clone());
                    let param_modes = vec![ParamMode::Owned; params.len()];
                    self.typed.func_sigs.insert(
                        ef.name.clone(),
                        FuncSig {
                            key: ef.name.clone(),
                            name: ef.name.clone(),
                            is_async: false,
                            is_generator: false,
                            type_params: Vec::new(),
                            params,
                            ret,
                            ret_annotated: true,
                            param_modes,
                            is_method: false,
                            has_self: false,
                            self_mut: false,
                            class_name: None,
                            extern_rust_path: Some(rust_path),
                            needs: Vec::new(),
                            outer_type_params: Vec::new(),
                        },
                    );
                    self.fn_state.insert(ef.name.clone(), VisitState::Done);
                }
                TopItem::Class(c) => {
                    if self.typed.is_plain_exception(&c.name)
                        || self.typed.protocols.contains_key(&c.name)
                    {
                        continue;
                    }
                    let saved_tps = std::mem::take(&mut self.cur_type_params);
                    let saved_bounds = std::mem::take(&mut self.cur_type_param_bounds);
                    for tp in &c.type_params {
                        self.cur_type_params.insert(tp.name.clone());
                        if let Some((b, _)) = &tp.bound {
                            self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
                        }
                    }
                    for m in &c.methods {
                        let key = format!("{}::{}", c.name, m.name);
                        self.register_func(&key, m, Some(&c.name));
                    }
                    self.cur_type_params = saved_tps;
                    self.cur_type_param_bounds = saved_bounds;
                }
                TopItem::Enum(e) => {
                    let saved_tps = std::mem::take(&mut self.cur_type_params);
                    let saved_bounds = std::mem::take(&mut self.cur_type_param_bounds);
                    for tp in &e.type_params {
                        self.cur_type_params.insert(tp.name.clone());
                        if let Some((b, _)) = &tp.bound {
                            self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
                        }
                    }
                    for m in &e.methods {
                        let key = format!("{}::{}", e.name, m.name);
                        self.register_func(&key, m, Some(&e.name));
                    }
                    self.cur_type_params = saved_tps;
                    self.cur_type_param_bounds = saved_bounds;
                }
                _ => {}
            }
        }
    }

    pub(super) fn register_func(&mut self, key: &str, f: &'a FnDef, class_name: Option<&str>) {
        let is_method = class_name.is_some();
        if is_method && !f.type_params.is_empty() {
            if let Some(cn) = class_name {
                if self.typed.dyn_classes.contains(cn) || self.typed.protocols.contains_key(cn) {
                    self.diags.push(Diagnostic::new(
                        "generic methods aren't supported on protocols or base classes with subclasses yet",
                        f.name_span,
                    ));
                }
            }
        }
        let saved_tps = self.cur_type_params.clone();
        let saved_bounds = self.cur_type_param_bounds.clone();
        for tp in f.outer_type_params.iter().chain(&f.type_params) {
            self.cur_type_params.insert(tp.name.clone());
            if let Some((b, _)) = &tp.bound {
                self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
            }
        }
        let has_self = is_method && f.params.first().map(|p| p.name == "self").unwrap_or(false);
        let mut params = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            if i == 0 && has_self {
                continue;
            }
            let ty = if let Some(ann) = &p.ann {
                self.resolve_type_ann(ann)
            } else {
                self.diags.push(Diagnostic::new(
                    format!(
                        "parameter `{}` needs a type, e.g. `{}: int`",
                        p.name, p.name
                    ),
                    p.span,
                ));
                Type::Unknown
            };
            params.push(ParamInfo {
                name: p.name.clone(),
                ty,
                default: p.default.clone(),
                takes_items: p.ann.as_ref().is_some_and(crate::iterators::takes_items),
            });
        }

        let (ret, ret_annotated) = if let Some(ann) = &f.ret_ann {
            (self.resolve_type_ann(ann), true)
        } else if f.name == "__init__" && is_method {
            (Type::None, true)
        } else {
            (self.store.fresh_var(), false)
        };
        let ret = match ret {
            _ if !f.is_generator => ret,
            Type::Var(_) => Type::Gen(Box::new(ret)),
            Type::Gen(_) | Type::Unknown => ret,
            _ => {
                let span = f.ret_ann.as_ref().map_or(f.name_span, |a| a.span);
                let msg = format!("a function with `yield` returns an `Iterator[...]`, not `{}`", ret.display());
                self.diags.push(
                    Diagnostic::new(msg, span)
                        .with_help(format!("if each `yield` gives `{0}`, write `Iterator[{0}]`", ret.display())),
                );
                Type::Unknown
            }
        };
        self.cur_type_params = saved_tps;
        self.cur_type_param_bounds = saved_bounds;

        self.typed.func_sigs.insert(
            key.to_string(),
            FuncSig {
                key: key.to_string(),
                name: f.name.clone(),
                is_async: f.is_async,
                is_generator: f.is_generator,
                type_params: f.type_params.clone(),
                params,
                ret,
                ret_annotated,
                param_modes: Vec::new(),
                is_method,
                has_self,
                self_mut: false,
                class_name: class_name.map(|s| s.to_string()),
                extern_rust_path: None,
                needs: f.needs.clone(),
                outer_type_params: f.outer_type_params.clone(),
            },
        );
        if let Some(i) = f.params.iter().position(Param::is_rest) {
            let at = if has_self { i - 1 } else { i };
            self.rest_params.insert(key.to_string(), (at, f.params[i].name.clone()));
        }
        if let Some(p) = f.params.iter().find(|p| p.is_named_rest()) {
            self.named_rest_params.insert(key.to_string(), p.name.clone());
        }
        self.fn_defs.insert(key.to_string(), f);
        self.fn_state.insert(key.to_string(), VisitState::Unvisited);
    }

    pub(super) fn collect_toplevel_vars(&mut self) {
        for item in &self.program.items {
            if let TopItem::Stmt(s) = item {
                collect_stmt_assigned_vars(s, &mut self.typed.toplevel_vars);
            }
        }
        // Default values still have the names that the user wrote.
        let names: Vec<String> = self.typed.toplevel_vars.iter().map(|n| original_names(n)).collect();
        self.typed.toplevel_vars.extend(names);
    }

    /// Registers the enum names, so that classes, protocols and other enums can use them.
    pub(super) fn register_enums(&mut self) {
        for item in &self.program.items {
            if let TopItem::Enum(e) = item {
                if self.typed.enums.contains_key(&e.name) {
                    self.diags.push(Diagnostic::new(
                        format!("enum `{}` is already defined", e.name),
                        e.name_span,
                    ));
                    continue;
                }
                self.typed.enums.insert(
                    e.name.clone(),
                    EnumInfo {
                        name: e.name.clone(),
                        type_params: e.type_params.clone(),
                        variants: Vec::new(),
                        default_variant: 0,
                        methods: e.methods.iter().map(|m| m.name.clone()).collect(),
                        has_str: e.methods.iter().any(|m| m.name == "__str__"),
                    },
                );
            }
        }
    }

    pub(super) fn collect_enums(&mut self) {
        // Resolve variant field types and auto-box recursive enum fields.
        let mut resolved_enums: Vec<(String, Vec<EnumVariantInfo>)> = Vec::new();
        for item in &self.program.items {
            if let TopItem::Enum(e) = item {
                let saved_tps = std::mem::take(&mut self.cur_type_params);
                let saved_bounds = std::mem::take(&mut self.cur_type_param_bounds);
                for tp in &e.type_params {
                    self.cur_type_params.insert(tp.name.clone());
                    if let Some((b, _)) = &tp.bound {
                        self.cur_type_param_bounds.insert(tp.name.clone(), b.clone());
                    }
                }
                let mut seen_vars = HashSet::new();
                let mut vinfos = Vec::new();
                for v in &e.variants {
                    if !seen_vars.insert(v.name.clone()) {
                        self.diags.push(Diagnostic::new(
                            format!("duplicate variant `{}` in enum `{}`", v.name, e.name),
                            v.name_span,
                        ));
                        continue;
                    }
                    let mut fields = Vec::new();
                    for (fname, fann, _) in &v.fields {
                        let fty = self.resolve_type_ann(fann);
                        let is_boxed = holds_enum(&fty);
                        fields.push((fname.clone(), fty, is_boxed));
                    }
                    vinfos.push(EnumVariantInfo {
                        name: v.name.clone(),
                        fields,
                    });
                }
                self.cur_type_params = saved_tps;
                self.cur_type_param_bounds = saved_bounds;
                resolved_enums.push((e.name.clone(), vinfos));
            }
        }
        for (name, variants) in resolved_enums {
            if let Some(ei) = self.typed.enums.get_mut(&name) {
                ei.variants = variants;
            }
        }
        self.find_default_variants();
    }

    /// Finds a variant of each enum that can be made without already having a value of that enum.
    pub(super) fn find_default_variants(&mut self) {
        let mut ready: HashSet<String> = HashSet::new();
        loop {
            let before = ready.len();
            for item in &self.program.items {
                let TopItem::Enum(e) = item else { continue };
                if ready.contains(&e.name) {
                    continue;
                }
                let found = self.typed.enums[&e.name].variants.iter().position(|v| {
                    v.fields.iter().all(|(_, ty, _)| self.can_make(ty, &ready, &mut Vec::new()))
                });
                if let Some(i) = found {
                    self.typed.enums.get_mut(&e.name).unwrap().default_variant = i;
                    ready.insert(e.name.clone());
                }
            }
            if ready.len() == before {
                break;
            }
        }
        for item in &self.program.items {
            let TopItem::Enum(e) = item else { continue };
            if !ready.contains(&e.name) && !self.typed.enums[&e.name].variants.is_empty() {
                self.diags.push(Diagnostic::new(
                    format!("recursive enum `{}` needs at least one non-recursive variant", e.name),
                    e.name_span,
                ));
            }
        }
    }

    /// Can a value of type `ty` be made with only the enums in `ready`?
    pub(super) fn can_make(&self, ty: &Type, ready: &HashSet<String>, inside: &mut Vec<String>) -> bool {
        match ty {
            Type::Tuple(ts) => ts.iter().all(|t| self.can_make(t, ready, inside)),
            Type::Enum(n, ts) => {
                ready.contains(n) && ts.iter().all(|t| self.can_make(t, ready, inside))
            }
            Type::GenericClass(n, _) | Type::Class(n) => {
                if let Type::GenericClass(_, ts) = ty {
                    if !ts.iter().all(|t| self.can_make(t, ready, inside)) {
                        return false;
                    }
                }
                // A class that holds itself has its own error.
                if inside.contains(n) {
                    return true;
                }
                inside.push(n.clone());
                let fields = self.typed.classes.get(n).map(|c| c.fields.as_slice());
                let ok = fields
                    .unwrap_or_default()
                    .iter()
                    .all(|f| f.default.is_some() || self.can_make(&f.ty, ready, inside));
                inside.pop();
                ok
            }
            _ => true,
        }
    }

    /// Rust needs to know the size of every type, so an enum can't directly hold a class that
    /// holds the same enum.
    pub(super) fn box_recursive_enums(&mut self) {
        let parts = self.typed.by_value_parts();
        let mut found = Vec::new();
        for (name, e) in &self.typed.enums {
            for (vi, v) in e.variants.iter().enumerate() {
                for (fi, (_, ty, _)) in v.fields.iter().enumerate() {
                    let mut direct = Vec::new();
                    direct_parts(ty, &self.typed, &mut direct);
                    if direct.iter().any(|p| p == name || holds_by_value(&parts, p, name)) {
                        found.push((name.clone(), vi, fi));
                    }
                }
            }
        }
        for (name, vi, fi) in found {
            self.typed.enums.get_mut(&name).unwrap().variants[vi].fields[fi].2 = true;
        }
    }

    /// Adds the classes that a value of type `ty` holds inside itself.
    pub(super) fn direct_class_deps(&self, ty: &Type, out: &mut Vec<String>) {
        match ty {
            Type::Class(c) => out.push(c.clone()),
            Type::Tuple(ts) => ts.iter().for_each(|t| self.direct_class_deps(t, out)),
            Type::GenericClass(n, ts) | Type::Enum(n, ts) => {
                for (i, t) in ts.iter().enumerate() {
                    if self.holds_param(n, i, &mut Vec::new()) {
                        self.direct_class_deps(t, out);
                    }
                }
            }
            _ => {}
        }
    }

    /// Does the generic class or enum `name` hold a value of its type parameter `index` inside
    /// itself, and not in a list or similar?
    pub(super) fn holds_param(&self, name: &str, index: usize, seen: &mut Vec<(String, usize)>) -> bool {
        if seen.contains(&(name.to_string(), index)) {
            return false;
        }
        seen.push((name.to_string(), index));
        let (params, fields): (_, Vec<&Type>) = if let Some(c) = self.typed.classes.get(name) {
            (&c.type_params, c.fields.iter().map(|f| &f.ty).collect())
        } else if let Some(e) = self.typed.enums.get(name) {
            let fields = e.variants.iter().flat_map(|v| &v.fields);
            (&e.type_params, fields.filter(|f| !f.2).map(|f| &f.1).collect())
        } else {
            return false;
        };
        let Some(param) = params.get(index) else {
            return false;
        };
        fields.into_iter().any(|t| self.type_holds_param(t, &param.name, seen))
    }

    pub(super) fn type_holds_param(&self, ty: &Type, param: &str, seen: &mut Vec<(String, usize)>) -> bool {
        match ty {
            Type::Param(p) => p == param,
            Type::Optional(t) if matches!(**t, Type::Class(_) | Type::GenericClass(_, _)) => false,
            Type::Optional(t) => self.type_holds_param(t, param, seen),
            Type::Tuple(ts) => ts.iter().any(|t| self.type_holds_param(t, param, seen)),
            Type::GenericClass(n, ts) | Type::Enum(n, ts) => ts.iter().enumerate().any(|(i, t)| {
                self.type_holds_param(t, param, seen) && self.holds_param(n, i, seen)
            }),
            _ => false,
        }
    }

    /// The type `a | b | c`, if a value can show which of them it is.
    fn union_type(&mut self, parts: Vec<Type>, span: Span) -> Type {
        if parts.contains(&Type::Unknown) {
            return Type::Unknown;
        }
        let ty = Type::union(parts);
        let Some(members) = ty.not_none().members() else {
            return ty;
        };
        let is_none = matches!(ty, Type::Optional(_));
        // `Dog | Animal` is any animal.
        let is_covered = |t: &Type| {
            members.iter().any(|m| {
                matches!((t, m), (Type::Class(t), Type::Class(m)) if t != m && self.typed.is_subtype(t, m))
            })
        };
        if members.contains(&Type::Any) {
            return Type::Any;
        }
        let kept: Vec<Type> = members.iter().filter(|t| !is_covered(t)).cloned().collect();
        let kind = |t: &Type| match t {
            Type::GenericClass(c, _) | Type::Enum(c, _) => Some(unmangle_display(c)),
            Type::Fn(_, _) => Some("Callable".to_string()),
            Type::Task(_) => Some("Task".to_string()),
            Type::Gen(_) => Some("Iterator".to_string()),
            Type::Mutex(_) => Some("Mutex".to_string()),
            t => t.builtin_name().map(|n| n.to_string()),
        };
        for (i, t) in kept.iter().enumerate() {
            let problem = if t.with_params_as("") != *t {
                format!("`{}` can't be part of a union, as it has a type parameter", t.display())
            } else if let Some(other) = kept[..i].iter().find(|o| kind(o).is_some() && kind(o) == kind(t)) {
                format!("`{}` and `{}` can't be in one union, as `isinstance` can't tell them apart", other.display(), t.display())
            } else {
                continue;
            };
            self.diags.push(Diagnostic::new(problem, span));
            return Type::Unknown;
        }
        let kept = Type::union(kept);
        if is_none { Type::Optional(Box::new(kept)) } else { kept }
    }

    pub(super) fn resolve_type_ann(&mut self, ann: &TypeAnn) -> Type {
        match &ann.kind {
            TypeAnnKind::None => Type::None,
            TypeAnnKind::ParamList(_) => {
                self.diags.push(Diagnostic::new(
                    "type list `[...]` is only allowed inside `Callable[[...], R]`",
                    ann.span,
                ));
                Type::Unknown
            }
            TypeAnnKind::Union(members) => {
                let members = members.iter().map(|m| self.resolve_type_ann(m)).collect();
                self.union_type(members, ann.span)
            }
            TypeAnnKind::Named(name) if crate::fields::unknown_type(ann).is_some() => {
                let store = &mut self.store;
                self.found_fields.entry(name.clone()).or_insert_with(|| store.fresh_var()).clone()
            }
            TypeAnnKind::Named(name) => match name.as_str() {
                "int" => Type::Int,
                "float" => Type::Float,
                "bool" => Type::Bool,
                "str" => Type::Str,
                "bytes" => Type::Bytes,
                "File" | "TextIO" => Type::File,
                "BinaryIO" => Type::BinaryFile,
                "None" => Type::None,
                "list" | "List" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` needs an item type, e.g. `list[int]`", name),
                        ann.span,
                    ));
                    Type::Unknown
                }
                "set" | "Set" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` needs an item type, e.g. `set[int]`", name),
                        ann.span,
                    ));
                    Type::Unknown
                }
                "dict" | "Dict" | "hashdict" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{0}` needs key and value types, e.g. `{0}[str, int]`", name),
                        ann.span,
                    ));
                    Type::Unknown
                }
                "tuple" | "Tuple" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` needs element types, e.g. `tuple[int, str]`", name),
                        ann.span,
                    ));
                    Type::Unknown
                }
                other if self.cur_type_params.contains(other) => Type::Param(other.to_string()),
                other if self.typed.protocols.contains_key(other) => {
                    Type::Protocol(other.to_string())
                }
                other if self.typed.enums.contains_key(other) => {
                    let tp_len = self
                        .typed
                        .enums
                        .get(other)
                        .map(|e| e.type_params.len())
                        .unwrap_or(0);
                    if tp_len > 0 {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "`{}` expects {} type argument(s), e.g. `{}[int]`",
                                other, tp_len, other
                            ),
                            ann.span,
                        ));
                        Type::Unknown
                    } else {
                        Type::Enum(other.to_string(), Vec::new())
                    }
                }
                other if self.typed.classes.contains_key(other) => {
                    let tp_len = self
                        .typed
                        .classes
                        .get(other)
                        .map(|c| c.type_params.len())
                        .unwrap_or(0);
                    if tp_len > 0 {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "`{}` expects {} type argument(s), e.g. `{}[int]`",
                                other, tp_len, other
                            ),
                            ann.span,
                        ));
                        Type::Unknown
                    } else {
                        Type::Class(other.to_string())
                    }
                }
                "Optional" => {
                    self.diags.push(Diagnostic::new(
                        "`Optional` needs a type parameter, e.g. `Optional[int]`",
                        ann.span,
                    ));
                    Type::Unknown
                }
                "Union" => {
                    self.diags.push(Diagnostic::new(
                        "`Union` needs the types it can be, e.g. `Union[int, str]`",
                        ann.span,
                    ));
                    Type::Unknown
                }
                "Any" | "object" if crate::types::big_ints() && self.has_python => {
                    let what = if self.typed.own_numpy { "`numpy`" } else { "a Python package" };
                    let message = format!("{} can't be used with `--big-ints` yet", what);
                    // Once is enough: every array has this type.
                    if !self.diags.iter().any(|d| d.message == message) {
                        self.diags.push(Diagnostic::new(message, ann.span));
                    }
                    Type::Unknown
                }
                "Any" | "object" if crate::types::big_ints() => {
                    self.diags.push(Diagnostic::new(format!("`{}` can't be used with `--big-ints` yet", name), ann.span));
                    Type::Unknown
                }
                "Any" | "object" => {
                    self.has_any_type = true;
                    Type::Any
                }
                "Callable" => {
                    self.diags.push(Diagnostic::new(
                        "`Callable` needs parameter and return types, e.g. `Callable[[int], int]`",
                        ann.span,
                    ));
                    Type::Unknown
                }
                other if self.is_exception_class(other) => Type::Exception,
                other => {
                    self.push_unknown_type(other, format!("unknown type `{}`", other), ann.span);
                    Type::Unknown
                }
            },
            TypeAnnKind::Generic(name, args) => match name.as_str() {
                REST_TYPE => Type::List(Box::new(self.resolve_type_ann(&args[0]))),
                NAMED_REST_TYPE => {
                    Type::Dict(Box::new(Type::Str), Box::new(self.resolve_type_ann(&args[0])))
                }
                "Callable" => {
                    if args.len() != 2 {
                        self.diags.push(Diagnostic::new(
                            "`Callable` expects 2 arguments, e.g. `Callable[[int, str], bool]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let param_tys = match &args[0].kind {
                        TypeAnnKind::ParamList(ps) => {
                            ps.iter().map(|a| self.resolve_type_ann(a)).collect()
                        }
                        _ => {
                            self.diags.push(Diagnostic::new(
                                "first argument to `Callable` must be a type list, e.g. `[int, str]`",
                                args[0].span,
                            ));
                            return Type::Unknown;
                        }
                    };
                    let ret_ty = self.resolve_type_ann(&args[1]);
                    Type::Fn(param_tys, Box::new(ret_ty))
                }
                "Union" => {
                    let members = args.iter().map(|m| self.resolve_type_ann(m)).collect();
                    self.union_type(members, ann.span)
                }
                "Optional" => {
                    if args.len() != 1 {
                        self.diags.push(Diagnostic::new(
                            "`Optional` expects 1 type parameter, e.g. `Optional[int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let inner = self.resolve_type_ann(&args[0]);
                    if inner == Type::None {
                        Type::None
                    } else if matches!(inner, Type::Optional(_) | Type::Any) {
                        inner
                    } else {
                        Type::Optional(Box::new(inner))
                    }
                }
                "list" | "List" => {
                    if args.len() != 1 {
                        self.diags.push(Diagnostic::new(
                            "`list` expects 1 type parameter, e.g. `list[int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    Type::List(Box::new(self.resolve_type_ann(&args[0])))
                }
                "set" | "Set" => {
                    if args.len() != 1 {
                        self.diags.push(Diagnostic::new(
                            "`set` expects 1 type parameter, e.g. `set[int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let k = self.resolve_type_ann(&args[0]);
                    if k != Type::Unknown && !self.is_key(&k) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "set item must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                                k.display()
                            ),
                            args[0].span,
                        ));
                    }
                    Type::Set(Box::new(k))
                }
                "dict" | "Dict" | "hashdict" => {
                    if args.len() != 2 {
                        self.diags.push(Diagnostic::new(
                            format!("`{0}` expects 2 type parameters, e.g. `{0}[str, int]`", name),
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let k = self.resolve_type_ann(&args[0]);
                    if k != Type::Unknown && !self.is_key(&k) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "dict key must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                                k.display()
                            ),
                            args[0].span,
                        ));
                    }
                    let v = self.resolve_type_ann(&args[1]);
                    Type::Dict(Box::new(k), Box::new(v))
                }
                "tuple" | "Tuple" => {
                    if let [item, TypeAnn { kind: TypeAnnKind::Named(n), .. }] = args.as_slice() {
                        if n == crate::parser::ANY_LENGTH {
                            self.has_any_length = true;
                            return Type::Items(Box::new(self.resolve_type_ann(item)));
                        }
                    }
                    let ts: Vec<Type> = args.iter().map(|a| self.resolve_type_ann(a)).collect();
                    Type::Tuple(ts)
                }
                "Task" => {
                    if args.len() != 1 {
                        self.diags.push(Diagnostic::new(
                            "`Task` expects 1 type parameter, e.g. `Task[int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    Type::Task(Box::new(self.resolve_type_ann(&args[0])))
                }
                "Iterable" | "Sequence" | "Collection" | "MutableSequence" => {
                    let [item] = args.as_slice() else {
                        let msg = format!("`{0}` expects 1 type parameter, e.g. `{0}[int]`", name);
                        self.diags.push(Diagnostic::new(msg, ann.span));
                        return Type::Unknown;
                    };
                    Type::List(Box::new(self.resolve_type_ann(item)))
                }
                "Mapping" | "MutableMapping" => {
                    let kind = TypeAnnKind::Generic("dict".to_string(), args.clone());
                    self.resolve_type_ann(&TypeAnn { kind, span: ann.span })
                }
                "Iterator" | "Generator" => {
                    let is_nothing = |a: &TypeAnn| self.resolve_type_ann(a) == Type::None;
                    if args.is_empty() || args.len() > 1 && (name != "Generator" || !args[1..].iter().all(is_nothing)) {
                        let msg = format!("`{0}` expects 1 type parameter, e.g. `{0}[int]`", name);
                        self.diags.push(Diagnostic::new(msg, ann.span));
                        return Type::Unknown;
                    }
                    Type::Gen(Box::new(self.resolve_type_ann(&args[0])))
                }
                "Mutex" => {
                    if args.len() != 1 {
                        self.diags.push(Diagnostic::new(
                            "`Mutex` expects 1 type parameter, e.g. `Mutex[int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    Type::Mutex(Box::new(self.resolve_type_ann(&args[0])))
                }
                other if self.typed.enums.contains_key(other) => {
                    let e_tps = self
                        .typed
                        .enums
                        .get(other)
                        .map(|e| e.type_params.clone())
                        .unwrap_or_default();
                    if e_tps.is_empty() {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` is not a generic enum", other),
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    if args.len() != e_tps.len() {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "`{}` expects {} type argument(s), got {}",
                                other,
                                e_tps.len(),
                                args.len()
                            ),
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let resolved_args: Vec<Type> =
                        args.iter().map(|a| self.resolve_type_ann(a)).collect();
                    Type::Enum(other.to_string(), resolved_args)
                }
                other if self.typed.classes.contains_key(other) => {
                    let c_tps = self
                        .typed
                        .classes
                        .get(other)
                        .map(|c| c.type_params.clone())
                        .unwrap_or_default();
                    if c_tps.is_empty() {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` is not a generic class", other),
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    if args.len() != c_tps.len() {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "`{}` expects {} type argument(s), got {}",
                                other,
                                c_tps.len(),
                                args.len()
                            ),
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let resolved_args: Vec<Type> =
                        args.iter().map(|a| self.resolve_type_ann(a)).collect();
                    let subst: HashMap<String, Type> = c_tps
                        .iter()
                        .zip(resolved_args.iter())
                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                        .collect();
                    self.check_type_param_bounds(&c_tps, &subst, ann.span);
                    Type::GenericClass(other.to_string(), resolved_args)
                }
                other => {
                    self.push_unknown_type(other, format!("`{}` isn't supported in Rat yet", other), ann.span);
                    Type::Unknown
                }
            },
        }
    }

    fn push_unknown_type(&mut self, name: &str, message: String, span: Span) {
        self.diags.push(match crate::modules::missing_import(name, false) {
            Some(import) => Diagnostic::new(format!("unknown type `{}`", name), span).with_help(import),
            None => Diagnostic::new(message, span),
        });
    }
}
