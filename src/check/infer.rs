use crate::ast::*;
use crate::check::builtins::*;
use crate::check::*;
use crate::diagnostics::{find_similar, Diagnostic, Span};
use crate::types::{unmangle_display, Type, TypeStore};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Unvisited,
    Visiting,
    Done,
}

/// How a loop starts: `while cond` or `for target in items`.
#[derive(Clone, Copy)]
enum LoopHead<'e> {
    While(&'e Expr),
    For(&'e ForTarget, &'e Type, Span),
}

/// What a condition says about a variable.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Fact {
    NotNone,
    IsClass(String),
}

type Facts = HashSet<(String, Fact)>;

/// What is known at each `break` and `continue` of a loop.
#[derive(Clone, Default)]
struct LoopEnds {
    breaks: Vec<Facts>,
    continues: Vec<Facts>,
}

/// What holds after any one of `ends`, or `None` if there are none.
fn common_facts(ends: Vec<Facts>) -> Option<Facts> {
    ends.into_iter().reduce(|a, b| a.intersection(&b).cloned().collect())
}

#[derive(Clone)]
struct Checker<'a> {
    program: &'a Program,
    store: TypeStore,
    typed: Typed,
    fn_defs: HashMap<String, &'a FnDef>,
    fn_state: HashMap<String, VisitState>,
    lambda_spans: HashMap<NodeId, Span>,
    diags: Vec<Diagnostic>,
    // Current function context
    cur_fn_id: NodeId,
    cur_fn_key: Option<String>,
    cur_class: Option<String>,
    cur_locals: HashMap<String, Type>,
    cur_local_spans: HashMap<String, Span>,
    cur_params: HashMap<String, Type>,
    cur_narrowed: Facts,
    /// The loops around the current statement.
    cur_loops: Vec<LoopEnds>,
    /// The facts that stopped being true since each enclosing `try` or `finally` started.
    lost_facts: Vec<Facts>,
    /// Types of operands that are part of an operator being checked.
    known_types: HashMap<NodeId, Type>,
    /// The last id given to an expression that isn't in the source.
    next_synthetic: u32,
    cur_except_depth: usize,
    cur_finally_depth: usize,
    cur_type_params: HashSet<String>,
    cur_type_param_bounds: HashMap<String, String>,
    cur_is_async: bool,
    cur_ret_ty: Type,
    cur_ret_annotated: bool,
    cur_saw_return_value: bool,
    /// Item types that `sum` was used on before they were known.
    pending_numbers: Vec<(NodeId, Type, Span)>,
    /// Item types that may stay unknown (the list is always empty).
    pending_defaults: Vec<(NodeId, Type)>,
    /// Functions where storing a variable forgets what `isinstance` said about it.
    widened_fns: HashSet<NodeId>,
    /// Functions with errors of their own, and the errors of the functions checked meanwhile.
    failed_fns: HashSet<NodeId>,
    nested_errors: usize,
}

/// After `isinstance(x, B)`, `ys = [x]` could mean a list of `B` or of the declared type of `x`.
/// `B` is tried first. Functions where that is an error are checked again with the declared type.
pub fn infer_program(program: &Program) -> Result<Typed, Vec<Diagnostic>> {
    let mut widened = HashSet::new();
    let mut first_errors = None;
    loop {
        let (result, failed) = infer_with(program, &widened);
        let diags = match result {
            Ok(typed) => return Ok(typed),
            Err(diags) => first_errors.get_or_insert(diags),
        };
        let count = widened.len();
        widened.extend(failed);
        if widened.len() == count {
            return Err(std::mem::take(diags));
        }
    }
}

/// The result, and the functions with errors that use `isinstance`.
fn infer_with(
    program: &Program,
    widened: &HashSet<NodeId>,
) -> (Result<Typed, Vec<Diagnostic>>, HashSet<NodeId>) {
    let mut checker = Checker {
        program,
        store: TypeStore::new(),
        typed: Typed {
            returns_self: HashSet::new(),
            node_types: HashMap::new(),
            func_sigs: HashMap::new(),
            classes: HashMap::new(),
            enums: HashMap::new(),
            locals: HashMap::new(),
            call_info: HashMap::new(),
            arg_types: HashMap::new(),
            attr_info: HashMap::new(),
            narrowed: HashSet::new(),
            narrowed_class: HashMap::new(),
            moved_nodes: HashSet::new(),
            fn_values: HashMap::new(),
            lambda_captures: HashMap::new(),
            recursive_fns: HashSet::new(),
            rebound_params: HashMap::new(),
            user_exceptions: Vec::new(),
            dyn_classes: HashSet::new(),
            class_descendants: HashMap::new(),
            class_bases: HashMap::new(),
            protocols: HashMap::new(),
            protocol_impls: HashMap::new(),
            imports: ImportInfo::default(),
            crate_deps: Vec::new(),
            has_toplevel_stmts: false,
            toplevel_vars: HashSet::new(),
            operator_calls: HashMap::new(),
            operator_stmts: HashMap::new(),
            in_place_calls: Vec::new(),
            formats: HashMap::new(),
        },
        fn_defs: HashMap::new(),
        fn_state: HashMap::new(),
        lambda_spans: HashMap::new(),
        diags: Vec::new(),
        cur_fn_id: TOPLEVEL_ID,
        cur_fn_key: None,
        cur_class: None,
        cur_locals: HashMap::new(),
        cur_local_spans: HashMap::new(),
        cur_params: HashMap::new(),
        cur_narrowed: HashSet::new(),
        cur_loops: Vec::new(),
        lost_facts: Vec::new(),
        known_types: HashMap::new(),
        next_synthetic: 1 << 31,
        cur_except_depth: 0,
        cur_finally_depth: 0,
        cur_type_params: HashSet::new(),
        cur_type_param_bounds: HashMap::new(),
        cur_is_async: false,
        cur_ret_ty: Type::None,
        cur_ret_annotated: true,
        cur_saw_return_value: false,
        pending_numbers: Vec::new(),
        pending_defaults: Vec::new(),
        widened_fns: widened.clone(),
        failed_fns: HashSet::new(),
        nested_errors: 0,
    };

    checker.collect_imports();
    checker.register_enums();
    checker.collect_classes();
    checker.collect_enums();
    checker.check_class_cycles();
    checker.collect_functions();
    checker.compute_protocol_impls();
    checker.box_recursive_enums();
    checker.check_method_overrides();
    checker.collect_toplevel_vars();
    checker.check_class_field_defaults();

    // Check functions & methods in DFS callee-before-caller order.
    let keys: Vec<String> = checker.fn_defs.keys().cloned().collect();
    for k in keys {
        checker.ensure_checked(&k, Span::dummy());
    }

    // Check top-level statements.
    let top_stmts: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        checker.typed.has_toplevel_stmts = true;
        checker.cur_fn_id = TOPLEVEL_ID;
        checker.cur_fn_key = None;
        checker.cur_class = None;
        checker.cur_locals = HashMap::new();
        checker.cur_local_spans = HashMap::new();
        checker.cur_params = HashMap::new();
        checker.cur_narrowed = HashSet::new();
        checker.cur_ret_ty = Type::None;
        checker.cur_ret_annotated = true;
        checker.cur_saw_return_value = false;

        let (errors, _) = checker.start_fn_errors();
        for s in top_stmts {
            checker.check_stmt(s);
        }
        checker.finalize_locals(TOPLEVEL_ID);
        checker.end_fn_errors(TOPLEVEL_ID, (errors, 0));
    }

    // Deep-resolve every node type and signature type.
    let resolved_nodes: HashMap<NodeId, Type> = checker
        .typed
        .node_types
        .iter()
        .map(|(k, v)| (*k, checker.store.deep_resolve(v)))
        .collect();
    checker.typed.node_types = resolved_nodes;
    for ty in checker.typed.arg_types.values_mut() {
        *ty = checker.store.deep_resolve(ty);
    }

    for sig in checker.typed.func_sigs.values_mut() {
        sig.ret = checker.store.deep_resolve(&sig.ret);
        for p in &mut sig.params {
            p.ty = checker.store.deep_resolve(&p.ty);
        }
    }

    for locals in checker.typed.locals.values_mut() {
        for v in locals.values_mut() {
            *v = checker.store.deep_resolve(v);
        }
    }

    for caps in checker.typed.lambda_captures.values_mut() {
        for (_, ty) in caps.iter_mut() {
            *ty = checker.store.deep_resolve(ty);
        }
    }

    // Every lambda needs known parameter & return types. Skip this if something else already
    // failed, since that is usually the cause.
    if checker.diags.is_empty() {
        for (nid, span) in &checker.lambda_spans {
            if let Some(ty) = checker.typed.node_types.get(nid) {
                if ty.has_unresolved_var() {
                    checker.diags.push(Diagnostic::new(
                        "cannot infer parameter types for `lambda`; add a type annotation or pass to a typed `Callable`",
                        *span,
                    ));
                }
            }
        }
    }

    if checker.diags.is_empty() {
        (Ok(checker.typed), HashSet::new())
    } else {
        // Without an `isinstance`, checking again changes nothing.
        let failed = if checker.typed.narrowed_class.is_empty() {
            HashSet::new()
        } else {
            checker.failed_fns
        };
        (Err(checker.diags), failed)
    }
}

impl<'a> Checker<'a> {
    fn start_fn_errors(&mut self) -> (usize, usize) {
        (self.diags.len(), std::mem::take(&mut self.nested_errors))
    }

    /// Notes whether the function `id` itself had errors since `start_fn_errors`.
    fn end_fn_errors(&mut self, id: NodeId, (start, nested): (usize, usize)) {
        let errors = self.diags.len() - start;
        if errors > self.nested_errors {
            self.failed_fns.insert(id);
        }
        self.nested_errors = nested + errors;
    }

    /// Checks an expression whose value is stored somewhere, such as in a variable or a list.
    fn check_stored(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let ty = self.check_expr(expr, expected, false);
        let is_open = expected
            .map(|t| self.store.deep_resolve(t))
            .is_none_or(|t| matches!(t, Type::Var(_) | Type::Unknown));
        if is_open && self.widened_fns.contains(&self.cur_fn_id) {
            if let Some((declared, _)) = self.typed.narrowed_class.remove(&expr.id) {
                return self.record_type(expr.id, declared);
            }
        }
        ty
    }

    fn collect_imports(&mut self) {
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
    fn is_os(&self, name: &str) -> bool {
        self.typed.imports.os_alias.as_deref() == Some(name) && self.lookup_declared(name).is_none()
    }

    fn is_exception_class(&self, name: &str) -> bool {
        BUILTIN_EXCEPTIONS.contains(&name)
            || self.typed.user_exceptions.iter().any(|(n, _)| n == name)
    }

    fn collect_classes(&mut self) {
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
            .collect();
        let mut user_exc_set: HashSet<String> = HashSet::new();
        loop {
            let mut added = false;
            for item in &self.program.items {
                if let TopItem::Class(c) = item {
                    if user_exc_set.contains(&c.name) {
                        continue;
                    }
                    if let Some((base, _)) = &c.base {
                        if exc_names.contains(base) {
                            // Exception classes may only have `pass` or docstrings in M2.
                            if !c.fields.is_empty() || !c.methods.is_empty() {
                                self.diags.push(Diagnostic::new(
                                    "exception classes can't have fields or methods yet",
                                    c.span,
                                ));
                            }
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
                if user_exc_set.contains(&c.name) || proto_names.contains(&c.name) {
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
                if user_exc_set.contains(&c.name) || proto_names.contains(&c.name) {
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
        for cname in &class_names {
            let mut cur = self.typed.class_bases.get(cname).and_then(|b| b.clone());
            while let Some(anc) = cur {
                self.typed
                    .class_descendants
                    .entry(anc.clone())
                    .or_default()
                    .push(cname.clone());
                self.typed.dyn_classes.insert(anc.clone());
                cur = self.typed.class_bases.get(&anc).and_then(|b| b.clone());
            }
        }
        for v in self.typed.class_descendants.values_mut() {
            v.sort();
            v.dedup();
        }
    }

    fn check_method_overrides(&mut self) {
        let mut checks = Vec::new();
        for item in &self.program.items {
            if let TopItem::Class(c) = item {
                let Some((bname, _)) = &c.base else {
                    continue;
                };
                if !self.typed.classes.contains_key(bname) {
                    continue;
                }
                for m in &c.methods {
                    if m.name == "__init__" || m.name.starts_with("__rat_super_") {
                        continue;
                    }
                    let child_key = format!("{}::{}", c.name, m.name);
                    let parent_key = format!("{}::{}", bname, m.name);
                    if let (Some(csig), Some(psig)) = (
                        self.typed.func_sigs.get(&child_key),
                        self.typed.func_sigs.get(&parent_key),
                    ) {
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

    fn check_class_cycles(&mut self) {
        let names: Vec<String> = self.typed.classes.keys().cloned().collect();
        let mut visiting = HashSet::new();
        let mut visited = HashSet::new();
        for name in names {
            self.dfs_class_cycle(&name, &mut visiting, &mut visited);
        }
    }

    fn dfs_class_cycle(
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

    fn check_class_field_defaults(&mut self) {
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

    fn compute_protocol_impls(&mut self) {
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

    fn class_conforms_to_protocol(&self, cname: &str, pname: &str) -> Result<(), String> {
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

    fn check_type_param_bounds(
        &mut self,
        type_params: &[TypeParam],
        subst: &HashMap<String, Type>,
        span: Span,
    ) {
        for tp in type_params {
            let Some((pname, _)) = &tp.bound else {
                continue;
            };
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
                Type::Param(u) if self.cur_type_param_bounds.get(u) == Some(pname) => {}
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

    fn collect_functions(&mut self) {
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
                        },
                    );
                    self.fn_state.insert(ef.name.clone(), VisitState::Done);
                }
                TopItem::Class(c) => {
                    if self.is_exception_class(&c.name)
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

    fn register_func(&mut self, key: &str, f: &'a FnDef, class_name: Option<&str>) {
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
        for tp in &f.type_params {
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
            });
        }

        let (ret, ret_annotated) = if let Some(ann) = &f.ret_ann {
            (self.resolve_type_ann(ann), true)
        } else if f.name == "__init__" && is_method {
            (Type::None, true)
        } else {
            (self.store.fresh_var(), false)
        };
        self.cur_type_params = saved_tps;
        self.cur_type_param_bounds = saved_bounds;

        self.typed.func_sigs.insert(
            key.to_string(),
            FuncSig {
                key: key.to_string(),
                name: f.name.clone(),
                is_async: f.is_async,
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
            },
        );
        self.fn_defs.insert(key.to_string(), f);
        self.fn_state.insert(key.to_string(), VisitState::Unvisited);
    }

    fn collect_toplevel_vars(&mut self) {
        for item in &self.program.items {
            if let TopItem::Stmt(s) = item {
                collect_stmt_assigned_vars(s, &mut self.typed.toplevel_vars);
            }
        }
    }

    /// Registers the enum names, so that classes, protocols and other enums can use them.
    fn register_enums(&mut self) {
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

    fn collect_enums(&mut self) {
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
    fn find_default_variants(&mut self) {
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
    fn can_make(&self, ty: &Type, ready: &HashSet<String>, inside: &mut Vec<String>) -> bool {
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
    fn box_recursive_enums(&mut self) {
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
    fn direct_class_deps(&self, ty: &Type, out: &mut Vec<String>) {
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
    fn holds_param(&self, name: &str, index: usize, seen: &mut Vec<(String, usize)>) -> bool {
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

    fn type_holds_param(&self, ty: &Type, param: &str, seen: &mut Vec<(String, usize)>) -> bool {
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

    fn resolve_type_ann(&mut self, ann: &TypeAnn) -> Type {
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
                let mut non_none = Vec::new();
                let mut has_none = false;
                for m in members {
                    let t = self.resolve_type_ann(m);
                    if t == Type::None {
                        has_none = true;
                    } else {
                        non_none.push(t);
                    }
                }
                if has_none && non_none.len() == 1 {
                    let inner = non_none.pop().unwrap();
                    if matches!(inner, Type::Optional(_)) {
                        inner
                    } else {
                        Type::Optional(Box::new(inner))
                    }
                } else {
                    self.diags.push(Diagnostic::new(
                        "unions other than `T | None` aren't supported yet",
                        ann.span,
                    ));
                    Type::Unknown
                }
            }
            TypeAnnKind::Named(name) => match name.as_str() {
                "int" => Type::Int,
                "float" => Type::Float,
                "bool" => Type::Bool,
                "str" => Type::Str,
                "File" => Type::File,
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
                "dict" | "Dict" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` needs key and value types, e.g. `dict[str, int]`", name),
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
                "Union" | "Any" => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` isn't supported in Rat yet", name),
                        ann.span,
                    ));
                    Type::Unknown
                }
                "Callable" => {
                    self.diags.push(Diagnostic::new(
                        "`Callable` needs parameter and return types, e.g. `Callable[[int], int]`",
                        ann.span,
                    ));
                    Type::Unknown
                }
                other => {
                    self.diags.push(Diagnostic::new(
                        format!("unknown type `{}`", other),
                        ann.span,
                    ));
                    Type::Unknown
                }
            },
            TypeAnnKind::Generic(name, args) => match name.as_str() {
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
                    } else if matches!(inner, Type::Optional(_)) {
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
                    if k != Type::Unknown && !k.is_valid_dict_key() {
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
                "dict" | "Dict" => {
                    if args.len() != 2 {
                        self.diags.push(Diagnostic::new(
                            "`dict` expects 2 type parameters, e.g. `dict[str, int]`",
                            ann.span,
                        ));
                        return Type::Unknown;
                    }
                    let k = self.resolve_type_ann(&args[0]);
                    if k != Type::Unknown && !k.is_valid_dict_key() {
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
                    self.diags.push(Diagnostic::new(
                        format!("`{}` isn't supported in Rat yet", other),
                        ann.span,
                    ));
                    Type::Unknown
                }
            },
        }
    }

    fn ensure_checked(&mut self, key: &str, call_span: Span) {
        let state = self
            .fn_state
            .get(key)
            .copied()
            .unwrap_or(VisitState::Done);
        if state == VisitState::Done {
            return;
        }
        if state == VisitState::Visiting {
            let sig = self.typed.func_sigs.get(key).unwrap();
            if !sig.ret_annotated {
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
        let saved_ret_ty = std::mem::replace(&mut self.cur_ret_ty, sig.ret.clone());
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
        for tp in &sig.type_params {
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

        for s in &fdef.body {
            self.check_stmt(s);
        }

        if !self.cur_ret_annotated {
            let final_ret = if !self.cur_saw_return_value {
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
        self.cur_ret_annotated = saved_ret_ann;
        self.cur_saw_return_value = saved_saw_ret;
    }

    /// Checks the signature of a method that Rat calls by itself, such as `__str__`.
    fn check_special_method(&mut self, key: &str, span: Span) {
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

    fn finalize_locals(&mut self, fn_id: NodeId) {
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

    fn lookup_declared(&self, name: &str) -> Option<Type> {
        if let Some(t) = self.cur_params.get(name) {
            return Some(self.store.resolve(t));
        }
        if let Some(t) = self.cur_locals.get(name) {
            return Some(self.store.resolve(t));
        }
        None
    }

    fn compat(&mut self, expected: &Type, got: &Type) -> Result<Type, (Type, Type)> {
        let re = self.store.deep_resolve(expected);
        let rg = self.store.deep_resolve(got);
        if re == Type::Unknown || rg == Type::Unknown {
            return Ok(if re == Type::Unknown { rg } else { re });
        }
        if re == Type::Float && rg == Type::Int {
            return Ok(Type::Float);
        }
        if let Type::Class(sup) = &re {
            if let Type::Class(sub) = &rg {
                if self.typed.is_subtype(sub, sup) {
                    return Ok(re.clone());
                }
            }
        }
        if let Type::Protocol(pname) = &re {
            match &rg {
                Type::Protocol(q) if q == pname => return Ok(re.clone()),
                Type::Class(cname) => {
                    if self.class_conforms_to_protocol(cname, pname).is_ok() {
                        return Ok(re.clone());
                    }
                    return Err((re, rg));
                }
                _ => return Err((re, rg)),
            }
        }
        if let Type::Optional(inner) = &re {
            if rg == Type::None {
                return Ok(re.clone());
            }
            if let Type::Optional(got_inner) = &rg {
                let u = self.compat(inner, got_inner)?;
                return Ok(Type::Optional(Box::new(u)));
            }
            if **inner == Type::Float && rg == Type::Int {
                return Ok(re.clone());
            }
            let u = self.compat(inner, &rg)?;
            return Ok(Type::Optional(Box::new(u)));
        }
        self.store.unify(expected, got)
    }

    fn bind_var(&mut self, name: &str, new_ty: Type, span: Span, is_int_lit: bool) {
        self.lose_facts(|(n, f)| n == name && *f != Fact::NotNone);
        if let Some(existing) = self
            .cur_params
            .get(name)
            .or_else(|| self.cur_locals.get(name))
            .cloned()
        {
            let re = self.store.deep_resolve(&existing);
            let rn = self.store.deep_resolve(&new_ty);
            if re == Type::Float && rn == Type::Int && is_int_lit {
                return;
            }
            if re == Type::Unknown || rn == Type::Unknown {
                return;
            }
            if let Err((a, b)) = self.compat(&existing, &new_ty) {
                let ad = self.store.deep_resolve(&a).display();
                let bd = self.store.deep_resolve(&b).display();
                let mut d = Diagnostic::new(
                    format!("`{}` was {}, now {}", name, ad, bd),
                    span,
                );
                if a == Type::None && b != Type::None {
                    d = d.with_help(format!("declare it as `{}: {} | None = None`", name, bd));
                }
                self.diags.push(d);
            }
            // Update narrowing on reassignment. The item type of a new `[]` is known only now.
            if matches!(re, Type::Optional(_)) {
                let rn = self.store.deep_resolve(&new_ty);
                if !matches!(rn, Type::None | Type::Optional(_) | Type::Var(_)) {
                    self.cur_narrowed.insert((name.to_string(), Fact::NotNone));
                } else {
                    self.lose_facts(|(n, _)| n == name);
                }
            }
        } else {
            self.cur_locals.insert(name.to_string(), new_ty);
            self.cur_local_spans.insert(name.to_string(), span);
        }
    }

    fn check_assign_compat(
        &mut self,
        expected: &Type,
        got: &Type,
        expr: &Expr,
        help: Option<String>,
    ) {
        if let Err((a, b)) = self.compat(expected, got) {
            let ad = self.store.deep_resolve(&a).display();
            let bd = self.store.deep_resolve(&b).display();
            let mut d = Diagnostic::new(format!("expected `{}`, got `{}`", ad, bd), expr.span);
            if let Some(h) = help {
                d = d.with_help(h);
            } else if let (Type::Protocol(pname), Type::Class(cname)) =
                (self.store.deep_resolve(&a), self.store.deep_resolve(&b))
            {
                if let Err(reason) = self.class_conforms_to_protocol(&cname, &pname) {
                    d = Diagnostic::new(
                        format!(
                            "`{}` does not implement protocol `{}` ({})",
                            cname, pname, reason
                        ),
                        expr.span,
                    );
                }
            } else if matches!(self.store.deep_resolve(&b), Type::Optional(_)) {
                if let ExprKind::Name(n) = &expr.kind {
                    d = d.with_help(format!("`{}` might be None; check `if {} is not None:` first", n, n));
                }
            }
            self.diags.push(d);
        }
    }

    fn check_stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Pass => {}
            StmtKind::Break => {
                if self.cur_finally_depth > 0 {
                    self.diags.push(Diagnostic::new(
                        "`break` isn't supported inside `finally` yet",
                        stmt.span,
                    ));
                }
                if let Some(l) = self.cur_loops.last_mut() {
                    l.breaks.push(self.cur_narrowed.clone());
                }
            }
            StmtKind::Continue => {
                if self.cur_finally_depth > 0 {
                    self.diags.push(Diagnostic::new(
                        "`continue` isn't supported inside `finally` yet",
                        stmt.span,
                    ));
                }
                if let Some(l) = self.cur_loops.last_mut() {
                    l.continues.push(self.cur_narrowed.clone());
                }
            }
            StmtKind::Raise(opt) => {
                match opt {
                    None => {
                        if self.cur_except_depth == 0 {
                            self.diags.push(Diagnostic::new(
                                "bare `raise` is only allowed inside `except`",
                                stmt.span,
                            ));
                        }
                    }
                    Some(e) => match &e.kind {
                        ExprKind::Name(n) if self.is_exception_class(n) => {}
                        ExprKind::Call { callee, args } => {
                            if let ExprKind::Name(n) = &callee.kind {
                                if self.is_exception_class(n) {
                                    if args.len() > 1 {
                                        self.diags.push(Diagnostic::new(
                                            format!("`{}` takes at most 1 message argument", n),
                                            e.span,
                                        ));
                                    }
                                    if let Some(a) = args.first() {
                                        if let Some(kw) = &a.name {
                                            self.push_no_keyword(n, kw, a.span);
                                        }
                                        let mt = self.check_expr(&a.value, Some(&Type::Str), false);
                                        let rmt = self.store.deep_resolve(&mt);
                                        if rmt != Type::Str && rmt != Type::Unknown {
                                            self.diags.push(Diagnostic::new(
                                                "exception message must be a `str`",
                                                a.span,
                                            ));
                                        }
                                    }
                                } else {
                                    self.diags.push(Diagnostic::new(
                                        "can only raise exception classes",
                                        e.span,
                                    ));
                                }
                            } else {
                                self.diags.push(Diagnostic::new(
                                    "can only raise exception classes",
                                    e.span,
                                ));
                            }
                        }
                        _ => {
                            self.diags.push(Diagnostic::new(
                                "can only raise exception classes",
                                e.span,
                            ));
                        }
                    },
                }
            }
            StmtKind::Assert { cond, msg } => {
                let (yes, _) = self.check_condition_facts(cond);
                if let Some(m) = msg {
                    let mt = self.check_expr(m, Some(&Type::Str), false);
                    let rmt = self.store.deep_resolve(&mt);
                    if rmt != Type::Str && rmt != Type::Unknown {
                        self.diags.push(Diagnostic::new(
                            "assert message must be a `str`",
                            m.span,
                        ));
                    }
                }
                self.cur_narrowed.extend(yes);
            }
            StmtKind::Delete(targets) => {
                for t in targets {
                    match &t.kind {
                        ExprKind::Index { value, index } => {
                            let vt = self.check_expr(value, None, false);
                            let rv = self.store.deep_resolve(&vt);
                            match rv {
                                Type::List(_) => {
                                    let it = self.check_expr(index, Some(&Type::Int), false);
                                    self.check_assign_compat(&Type::Int, &it, index, None);
                                }
                                Type::Dict(k, _) => {
                                    let kt = self.check_expr(index, Some(&k), false);
                                    if let Err((a, b)) = self.store.unify(&k, &kt) {
                                        self.diags.push(Diagnostic::new(
                                            format!(
                                                "expected dict key `{}`, got `{}`",
                                                self.store.deep_resolve(&a).display(),
                                                self.store.deep_resolve(&b).display()
                                            ),
                                            index.span,
                                        ));
                                    }
                                }
                                Type::Unknown => {
                                    self.check_expr(index, None, false);
                                }
                                other => {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "`del` is only supported on `list` and `dict`, not `{}`",
                                            other.display()
                                        ),
                                        t.span,
                                    ));
                                }
                            }
                        }
                        _ => {
                            self.diags.push(Diagnostic::new(
                                "can only `del` list or dict items (`del xs[i]`, `del d[k]`)",
                                t.span,
                            ));
                        }
                    }
                }
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                if self.cur_is_async
                    && (stmts_contain_await(body)
                        || else_body.as_ref().map(|b| stmts_contain_await(b)).unwrap_or(false)
                        || handlers.iter().any(|h| stmts_contain_await(&h.body))
                        || finally_body.as_ref().map(|b| stmts_contain_await(b)).unwrap_or(false))
                {
                    self.diags.push(Diagnostic::new(
                        "cannot use `await` inside `try` directly; await inside a helper or catch around the caller",
                        stmt.span,
                    ));
                }
                let before = self.cur_narrowed.clone();
                let loop_ends = self
                    .cur_loops
                    .last()
                    .map_or((0, 0), |l| (l.breaks.len(), l.continues.len()));
                self.lost_facts.push(Facts::new());
                for s in body {
                    self.check_stmt(s);
                }
                // An error can happen anywhere in the body.
                let at_error: Facts =
                    before.difference(self.lost_facts.last().unwrap()).cloned().collect();
                for s in else_body.iter().flatten() {
                    self.check_stmt(s);
                }
                // What holds at the end of each part that goes on after the `try`.
                let mut ends = Vec::new();
                if !body_always_exits(body)
                    && !else_body.as_ref().is_some_and(|b| body_always_exits(b))
                {
                    ends.push(self.cur_narrowed.clone());
                }
                for h in handlers {
                    for (tname, tspan) in &h.types {
                        if !self.is_exception_class(tname) {
                            self.diags.push(Diagnostic::new(
                                format!("`{}` is not an exception class", tname),
                                *tspan,
                            ));
                        }
                    }
                    self.cur_narrowed = at_error.clone();
                    self.cur_except_depth += 1;
                    if let Some((ename, eid, espan)) = &h.name {
                        self.typed.node_types.insert(*eid, Type::Exception);
                        self.bind_var(ename, Type::Exception, *espan, false);
                    }
                    for s in &h.body {
                        self.check_stmt(s);
                    }
                    self.cur_except_depth -= 1;
                    if !body_always_exits(&h.body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                }
                let lost = self.lost_facts.pop().unwrap_or_default();
                let anywhere: Facts = before.difference(&lost).cloned().collect();
                let mut after = common_facts(ends).unwrap_or_else(|| anywhere.clone());
                if let Some(fb) = finally_body {
                    self.cur_narrowed = anywhere;
                    self.lost_facts.push(Facts::new());
                    self.cur_finally_depth += 1;
                    for s in fb {
                        self.check_stmt(s);
                    }
                    self.cur_finally_depth -= 1;
                    // The `finally` also runs on the way out of a `break` or `continue`.
                    let lost = self.lost_facts.pop().unwrap_or_default();
                    after.retain(|f| !lost.contains(f));
                    after.extend(self.cur_narrowed.iter().cloned());
                    if let Some(l) = self.cur_loops.last_mut() {
                        let breaks = l.breaks.iter_mut().skip(loop_ends.0);
                        for facts in breaks.chain(l.continues.iter_mut().skip(loop_ends.1)) {
                            facts.retain(|f| !lost.contains(f));
                        }
                    }
                }
                self.cur_narrowed = after;
            }
            StmtKind::Match { subject, arms } => {
                let subj_ty = self.check_expr(subject, None, false);
                let subj_resolved = self.store.deep_resolve(&subj_ty);
                let before = self.cur_narrowed.clone();
                // What holds at the end of each arm that goes on after the `match`.
                let mut ends = Vec::new();
                for arm in arms {
                    self.cur_narrowed = before.clone();
                    let mut binds = Vec::new();
                    let mut seen_binds = HashSet::new();
                    self.check_pattern(
                        &arm.pattern,
                        &subj_resolved,
                        &mut binds,
                        &mut seen_binds,
                    );
                    for (bname, bty, bspan) in binds {
                        self.lose_facts(|(n, _)| *n == bname);
                        if let Some(existing) = self.cur_locals.get(&bname).cloned() {
                            if let Err((a, b)) = self.compat(&existing, &bty) {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "pattern binding `{}` has type `{}`, expected `{}`",
                                        bname,
                                        self.store.deep_resolve(&b).display(),
                                        self.store.deep_resolve(&a).display()
                                    ),
                                    bspan,
                                ));
                            }
                        } else {
                            self.cur_locals.insert(bname.clone(), bty);
                            self.cur_local_spans.insert(bname, bspan);
                        }
                    }
                    if let Some(g) = &arm.guard {
                        let _ = self.check_expr(g, Some(&Type::Bool), true);
                        let (yes, _) = self.known_facts(g);
                        self.cur_narrowed.extend(yes);
                    }
                    for s in &arm.body {
                        self.check_stmt(s);
                    }
                    if !body_always_exits(&arm.body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                }
                self.cur_narrowed = common_facts(ends).unwrap_or(before);
                self.check_match_exhaustive(&subj_resolved, arms, stmt.span);
            }
            StmtKind::With {
                ctx_expr,
                var,
                body,
            } => {
                if self.cur_is_async && stmts_contain_await(body) {
                    self.diags.push(Diagnostic::new(
                        "`await` isn't supported directly inside `with` yet",
                        stmt.span,
                    ));
                }
                let ct = self.check_expr(ctx_expr, None, false);
                let rc = self.store.deep_resolve(&ct);
                let enter_ty = match &rc {
                    Type::File => Type::File,
                    Type::Mutex(inner) => (**inner).clone(),
                    Type::Class(cn) | Type::GenericClass(cn, _) => {
                        let ek = format!("{}::__enter__", cn);
                        let xk = format!("{}::__exit__", cn);
                        if !self.typed.func_sigs.contains_key(&ek)
                            || !self.typed.func_sigs.contains_key(&xk)
                        {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "class `{}` used in `with` must define `__enter__(self)` and `__exit__(self)`",
                                    cn
                                ),
                                ctx_expr.span,
                            ));
                            Type::Unknown
                        } else {
                            self.ensure_checked(&ek, ctx_expr.span);
                            self.ensure_checked(&xk, ctx_expr.span);
                            let esig = self.typed.func_sigs.get(&ek).unwrap().clone();
                            let xsig = self.typed.func_sigs.get(&xk).unwrap().clone();
                            if !esig.params.is_empty() || !xsig.params.is_empty() {
                                self.diags.push(Diagnostic::new(
                                    "`__enter__` and `__exit__` must take only `self`",
                                    ctx_expr.span,
                                ));
                            }
                            let mut ret = self.store.deep_resolve(&esig.ret);
                            if let Type::GenericClass(_, targs) = &rc {
                                if let Some(ci) = self.typed.classes.get(cn) {
                                    let subst: HashMap<String, Type> = ci
                                        .type_params
                                        .iter()
                                        .zip(targs.iter())
                                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                                        .collect();
                                    ret = subst_type_params(&ret, &subst);
                                }
                            }
                            ret
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("cannot use `{}` in `with` statement", other.display()),
                            ctx_expr.span,
                        ));
                        Type::Unknown
                    }
                };
                if let Some((vname, vid, vspan)) = var {
                    self.typed.node_types.insert(*vid, enter_ty.clone());
                    self.bind_var(vname, enter_ty, *vspan, false);
                }
                for s in body {
                    self.check_stmt(s);
                }
            }
            StmtKind::Expr(e) => {
                // Bare string literal is a docstring and ignored.
                if matches!(e.kind, ExprKind::Str(_)) {
                    return;
                }
                self.check_expr(e, None, false);
            }
            StmtKind::Return(opt) => {
                if self.cur_finally_depth > 0 {
                    self.diags.push(Diagnostic::new(
                        "`return` isn't supported inside `finally` yet",
                        stmt.span,
                    ));
                }
                if let Some(e) = opt {
                    self.cur_saw_return_value = true;
                    let ret_expected = self.store.deep_resolve(&self.cur_ret_ty);
                    let hint = if !ret_expected.has_unresolved_var() && ret_expected != Type::Unknown {
                        Some(ret_expected.clone())
                    } else {
                        None
                    };
                    let got = self.check_stored(e, hint.as_ref());
                    if let Err((a, b)) = self.compat(&self.cur_ret_ty.clone(), &got) {
                        let ad = self.store.deep_resolve(&a).display();
                        let bd = self.store.deep_resolve(&b).display();
                        self.diags.push(Diagnostic::new(
                            format!("expected return type `{}`, got `{}`", ad, bd),
                            e.span,
                        ));
                    }
                } else {
                    if self.cur_ret_annotated {
                        let re = self.store.resolve(&self.cur_ret_ty);
                        if re != Type::None && !matches!(re, Type::Optional(_)) && re != Type::Unknown {
                            self.diags.push(Diagnostic::new(
                                format!("expected return value of type `{}`", re.display()),
                                stmt.span,
                            ));
                        }
                    } else {
                        let _ = self.store.unify(&self.cur_ret_ty, &Type::None);
                    }
                }
            }
            StmtKind::Assign { target, ann, value } => {
                let ann_ty = ann.as_ref().map(|a| self.resolve_type_ann(a));
                // `y = x` tells the same about `y` as was known about `x`.
                let mut copied: Vec<(String, Fact)> = Vec::new();
                if let (ExprKind::Name(to), ExprKind::Name(from), None) =
                    (&target.kind, &value.kind, ann)
                {
                    if self.widened_fns.contains(&self.cur_fn_id) {
                        let facts = self.cur_narrowed.iter().filter(|(n, _)| n == from);
                        copied = facts.map(|(_, f)| (to.clone(), f.clone())).collect();
                        copied.retain(|(_, f)| matches!(f, Fact::IsClass(_)));
                    }
                }
                let want = ann_ty.clone().or_else(|| self.target_type(target));
                let val_ty = self.check_stored(value, want.as_ref());
                let is_int_lit = matches!(value.kind, ExprKind::Int(_));

                if let Some(at) = ann_ty {
                    self.check_assign_compat(&at, &val_ty, value, None);
                    self.assign_target(target, at, value.span, is_int_lit);
                } else {
                    self.assign_target(target, val_ty, value.span, is_int_lit);
                }
                self.cur_narrowed.extend(copied);
            }
            StmtKind::AugAssign { target, op, value } => {
                let tgt_ty = self.check_expr(target, None, false);
                let val_ty = self.check_expr(value, None, false);
                let rt = self.store.deep_resolve(&tgt_ty);
                let rv = self.store.deep_resolve(&val_ty);
                if rt == Type::Unknown || rv == Type::Unknown {
                    return;
                }
                if self.check_operator_assign(stmt, *op, (target, &rt), (value, &rv)) {
                    return;
                }
                match (op, &rt, &rv) {
                    (AugOp::Add, Type::Str, Type::Str) => {}
                    (AugOp::Add, Type::List(a), Type::List(b)) => {
                        if self.store.unify(a, b).is_err() {
                            self.diags.push(Diagnostic::new(
                                format!("can't extend `{}` with `{}`", rt.display(), rv.display()),
                                stmt.span,
                            ));
                        }
                    }
                    (_, Type::Int, Type::Int) => {
                        if *op == AugOp::Div {
                            self.diags.push(Diagnostic::new(
                                "`int` cannot hold the `float` result of `/=`".to_string(),
                                stmt.span,
                            ));
                        }
                    }
                    (_, Type::Float, Type::Int | Type::Float) => {}
                    _ => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't apply `{}` to `{}` and `{}`",
                                aug_op_str(*op),
                                rt.display(),
                                rv.display()
                            ),
                            stmt.span,
                        ));
                    }
                }
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                if branches.len() == 1
                    && else_body.is_none()
                    && is_name_main_guard(&branches[0].0)
                {
                    for s in &branches[0].1 {
                        self.check_stmt(s);
                    }
                    return;
                }
                let mut false_acc = self.cur_narrowed.clone();
                // What holds at the end of each branch that goes on after the `if`.
                let mut ends: Vec<Facts> = Vec::new();
                for (cond, body) in branches {
                    self.cur_narrowed = false_acc.clone();
                    let (t_facts, f_facts) = self.check_condition_facts(cond);
                    self.cur_narrowed.extend(t_facts);
                    for s in body {
                        self.check_stmt(s);
                    }
                    if !body_always_exits(body) {
                        ends.push(self.cur_narrowed.clone());
                    }
                    false_acc.extend(f_facts);
                }
                self.cur_narrowed = false_acc.clone();
                for s in else_body.iter().flatten() {
                    self.check_stmt(s);
                }
                if !else_body.as_ref().is_some_and(|b| body_always_exits(b)) {
                    ends.push(self.cur_narrowed.clone());
                }
                self.cur_narrowed = common_facts(ends).unwrap_or(false_acc);
            }
            StmtKind::While { cond, body } => self.check_loop(LoopHead::While(cond), body),
            StmtKind::For { target, iter, body } => {
                let items = self.check_expr(iter, None, false);
                self.check_loop(LoopHead::For(target, &items, iter.span), body);
            }
        }
    }

    /// Checks a loop. A fact from before the loop holds in the body only if it still holds
    /// whenever the body starts again, so the body is checked again without the others.
    fn check_loop(&mut self, head: LoopHead, body: &[Stmt]) {
        let mut assigned = HashSet::new();
        collect_loop_assigned_vars(body, &mut assigned);
        if let LoopHead::For(target, ..) = head {
            collect_for_names(target, &mut assigned);
        }
        let mut known = self.cur_narrowed.clone();
        let can_change = known.iter().any(|(n, _)| assigned.contains(n));
        loop {
            let start = can_change.then(|| self.clone());
            self.cur_loops.push(LoopEnds::default());
            // What holds when the loop ends by itself, if it can.
            let mut done = Some(known.clone());
            match head {
                LoopHead::While(cond) => {
                    let (yes, no) = self.check_condition_facts(cond);
                    self.cur_narrowed.extend(yes);
                    done = match cond.kind {
                        ExprKind::Bool(true) => None,
                        _ => Some(known.iter().cloned().chain(no).collect()),
                    };
                }
                LoopHead::For(target, items, span) => {
                    self.bind_for_target(target, items, span);
                }
            }
            for s in body {
                self.check_stmt(s);
            }
            let ends = self.cur_loops.pop().unwrap_or_default();
            let mut again = ends.continues;
            if !body_always_exits(body) {
                again.push(self.cur_narrowed.clone());
            }
            let still: Facts =
                known.iter().filter(|f| again.iter().all(|a| a.contains(f))).cloned().collect();
            match start {
                Some(start) if still.len() < known.len() => {
                    *self = start;
                    self.lose_facts(|f| !still.contains(f));
                    known = still;
                }
                _ => {
                    let exits = ends.breaks.into_iter().chain(done).collect();
                    self.cur_narrowed = common_facts(exits).unwrap_or(known);
                    return;
                }
            }
        }
    }

    /// Declares the variables of a `for` over a value of type `iter_ty`.
    fn bind_for_target(&mut self, target: &ForTarget, iter_ty: &Type, span: Span) {
        let item_ty = self.iter_item(iter_ty, span);
        let vars: Vec<(&String, NodeId, Span, Type)> = match target {
            ForTarget::Name(name, id, span) => vec![(name, *id, *span, item_ty)],
            ForTarget::Tuple(items) => {
                let mut r = self.store.deep_resolve(&item_ty);
                if let Type::Var(_) = r {
                    let parts = items.iter().map(|_| self.store.fresh_var()).collect();
                    let _ = self.store.unify(&r, &Type::Tuple(parts));
                    r = self.store.deep_resolve(&r);
                }
                let types = match r {
                    Type::Tuple(ts) if ts.len() == items.len() => ts,
                    Type::Unknown => vec![Type::Unknown; items.len()],
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't unpack `{}` into {} variables",
                                other.display(),
                                items.len()
                            ),
                            span,
                        ));
                        vec![Type::Unknown; items.len()]
                    }
                };
                items.iter().zip(types).map(|((n, id, span), t)| (n, *id, *span, t)).collect()
            }
        };
        for (name, id, span, ty) in vars {
            self.typed.node_types.insert(id, ty.clone());
            self.bind_var(name, ty, span, false);
        }
    }

    /// The type of the items a comprehension makes.
    /// The type of a value that is `a` or `b`, such as `x if ok else y`.
    fn either_type(&mut self, expected: Option<&Type>, a: &Type, b: &Type, span: Span) -> Type {
        let (ra, rb) = (self.store.deep_resolve(a), self.store.deep_resolve(b));
        if ra == Type::Unknown || rb == Type::Unknown {
            return if ra == Type::Unknown { rb } else { ra };
        }
        if let Some(mut want) = expected.map(|t| self.store.deep_resolve(t)) {
            // If neither side can be None, the variable isn't None after the assignment.
            let maybe_none = |t: &Type| matches!(t, Type::None | Type::Optional(_));
            if let (Type::Optional(t), false) = (&want, maybe_none(&ra) || maybe_none(&rb)) {
                want = (**t).clone();
            }
            let is_known = !matches!(want, Type::Unknown | Type::Var(_));
            if is_known && self.compat(&want, &ra).is_ok() && self.compat(&want, &rb).is_ok() {
                return self.store.deep_resolve(&want);
            }
        }
        let is_number = |t: &Type| matches!(t, Type::Int | Type::Float);
        if ra == rb {
            return ra;
        }
        if !(is_number(&ra) && is_number(&rb)) {
            let joined = match (&ra, &rb) {
                (Type::None, t) | (t, Type::None) => match t {
                    Type::Optional(_) => Some(t.clone()),
                    _ => Some(Type::Optional(Box::new(t.clone()))),
                },
                (Type::Optional(_), _) => self.compat(&ra, &rb).ok(),
                (_, Type::Optional(_)) => self.compat(&rb, &ra).ok(),
                (Type::Class(x), Type::Class(y)) => {
                    let mut base = Some(x.clone());
                    while let Some(c) = &base {
                        if self.typed.is_subtype(y, c) {
                            break;
                        }
                        base = self.typed.class_bases.get(c).cloned().flatten();
                    }
                    base.map(Type::Class)
                }
                (_, Type::Protocol(_)) => self.compat(&rb, &ra).ok(),
                _ => self.compat(&ra, &rb).ok(),
            };
            if let Some(t) = joined {
                return self.store.deep_resolve(&t);
            }
        }
        let mut d = Diagnostic::new(
            format!(
                "the two sides of this `if`-`else` have different types: `{}` and `{}`",
                ra.display(),
                rb.display()
            ),
            span,
        );
        if is_number(&ra) && is_number(&rb) {
            d = d.with_help("make both `float`, e.g. `1.0` or `float(n)`");
        }
        self.diags.push(d);
        Type::Unknown
    }

    fn check_comprehension(
        &mut self,
        elt: &Expr,
        target: &ForTarget,
        iter: &Expr,
        cond: Option<&Expr>,
        expected: Option<&Type>,
    ) -> Type {
        let items = self.check_expr(iter, None, false);
        self.bind_for_target(target, &items, iter.span);
        let saved = self.cur_narrowed.clone();
        if let Some(c) = cond {
            let (yes, _) = self.check_condition_facts(c);
            self.cur_narrowed.extend(yes);
        }
        let ty = self.check_part(elt, expected);
        self.cur_narrowed = saved;
        ty
    }

    /// Checks a part of a tuple or comprehension. If it fits the `expected` type, that is its
    /// type there, so that `(B(), 1)` can be a `tuple[A, int]`.
    fn check_part(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let got = self.check_stored(expr, expected);
        let want = expected.map(|t| self.store.deep_resolve(t));
        match want {
            Some(want) if !want.has_unresolved_var() && want != Type::Unknown => {
                match self.compat(&want, &got) {
                    Ok(_) => want,
                    Err(_) => got,
                }
            }
            _ => got,
        }
    }

    /// The type of a place that already exists, so that `self.prices = [1, 2]` can store floats.
    fn target_type(&self, target: &Expr) -> Option<Type> {
        let ty = match &target.kind {
            ExprKind::Name(n) => self.lookup_declared(n)?,
            ExprKind::Attr { value, name } => {
                let (class, args) = match self.target_type(value)? {
                    Type::Class(c) => (c, Vec::new()),
                    Type::GenericClass(c, args) => (c, args),
                    Type::Optional(t) => match *t {
                        Type::Class(c) => (c, Vec::new()),
                        Type::GenericClass(c, args) => (c, args),
                        _ => return None,
                    },
                    _ => return None,
                };
                let info = self.typed.classes.get(&class)?;
                let names = info.type_params.iter().map(|tp| tp.name.clone());
                let field = info.fields.iter().find(|f| f.name == *name)?;
                subst_type_params(&field.ty, &names.zip(args).collect())
            }
            ExprKind::Index { value, .. } => match self.target_type(value)? {
                Type::List(t) | Type::Dict(_, t) => *t,
                _ => return None,
            },
            ExprKind::Tuple(items) => {
                let parts = items.iter().map(|t| self.target_type(t).unwrap_or(Type::Unknown));
                Type::Tuple(parts.collect())
            }
            _ => return None,
        };
        let ty = self.store.deep_resolve(&ty);
        // New variables in a tuple have no type yet.
        let is_tuple = matches!(target.kind, ExprKind::Tuple(_));
        (is_tuple || !ty.has_unresolved_var()).then_some(ty)
    }

    fn assign_target(&mut self, target: &Expr, val_ty: Type, span: Span, is_int_lit: bool) {
        match &target.kind {
            ExprKind::Name(name) => {
                self.bind_var(name, val_ty.clone(), target.span, is_int_lit);
                let final_ty = self
                    .lookup_declared(name)
                    .unwrap_or_else(|| val_ty.clone());
                self.typed.node_types.insert(target.id, final_ty);
            }
            ExprKind::Tuple(elts) => {
                let rv = self.store.deep_resolve(&val_ty);
                match rv {
                    Type::Tuple(ts) if ts.len() == elts.len() => {
                        for (e, t) in elts.iter().zip(ts) {
                            self.assign_target(e, t, span, false);
                        }
                    }
                    Type::Unknown => {
                        for e in elts {
                            self.assign_target(e, Type::Unknown, span, false);
                        }
                    }
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't unpack `{}` into {} targets",
                                other.display(),
                                elts.len()
                            ),
                            target.span,
                        ));
                        for e in elts {
                            self.assign_target(e, Type::Unknown, span, false);
                        }
                    }
                }
            }
            ExprKind::Attr { .. } | ExprKind::Index { .. } => {
                if let ExprKind::Index { value, index } = &target.kind {
                    let vt = self.check_expr(value, None, false);
                    let rvt = self.store.deep_resolve(&vt);
                    match rvt {
                        Type::List(elem) => {
                            let it = self.check_expr(index, Some(&Type::Int), false);
                            self.check_assign_compat(&Type::Int, &it, index, None);
                            let _ = self.compat(&elem, &val_ty).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    span,
                                ));
                            });
                            self.typed
                                .node_types
                                .insert(target.id, self.store.resolve(&elem));
                        }
                        Type::Dict(k, v) => {
                            let kt = self.check_expr(index, Some(&k), false);
                            if !self.store.deep_resolve(&kt).is_valid_dict_key()
                                && self.store.deep_resolve(&kt) != Type::Unknown
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "dict key must be `int`, `str`, or `bool`, not `{}`",
                                        self.store.deep_resolve(&kt).display()
                                    ),
                                    index.span,
                                ));
                            }
                            let _ = self.store.unify(&k, &kt).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected dict key `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    index.span,
                                ));
                            });
                            let _ = self.compat(&v, &val_ty).map_err(|(a, b)| {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "expected dict value `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    span,
                                ));
                            });
                            self.typed
                                .node_types
                                .insert(target.id, self.store.resolve(&v));
                        }
                        Type::Str => {
                            self.diags.push(Diagnostic::new(
                                "strings are immutable; can't assign to an index",
                                target.span,
                            ));
                        }
                        Type::Unknown => {}
                        other => {
                            self.diags.push(Diagnostic::new(
                                format!("can't assign to index of `{}`", other.display()),
                                target.span,
                            ));
                        }
                    }
                } else {
                    let tgt_ty = self.check_expr(target, None, false);
                    let rt = self.store.deep_resolve(&tgt_ty);
                    let rv = self.store.deep_resolve(&val_ty);
                    if rt != Type::Unknown && rv != Type::Unknown && !(rt == Type::Float && rv == Type::Int) {
                        if let Err((a, b)) = self.compat(&tgt_ty, &val_ty) {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "expected `{}`, got `{}`",
                                    self.store.deep_resolve(&a).display(),
                                    self.store.deep_resolve(&b).display()
                                ),
                                span,
                            ));
                        }
                    }
                }
            }
            _ => {
                self.diags.push(Diagnostic::new(
                    "invalid assignment target",
                    target.span,
                ));
            }
        }
    }

    fn check_condition_facts(&mut self, expr: &Expr) -> (Facts, Facts) {
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let (t, f) = self.check_condition_facts(inner);
                self.typed.node_types.insert(expr.id, Type::Bool);
                (f, t)
            }
            ExprKind::Binary {
                op: BinOp::And,
                left,
                right,
            } => {
                let (lt, _lf) = self.check_condition_facts(left);
                let saved = self.cur_narrowed.clone();
                self.cur_narrowed.extend(lt.iter().cloned());
                let (rt, _rf) = self.check_condition_facts(right);
                self.cur_narrowed = saved;
                self.typed.node_types.insert(expr.id, Type::Bool);
                let mut t = lt;
                t.extend(rt);
                (t, HashSet::new())
            }
            ExprKind::Binary {
                op: BinOp::Or,
                left,
                right,
            } => {
                let (_lt, lf) = self.check_condition_facts(left);
                let saved = self.cur_narrowed.clone();
                self.cur_narrowed.extend(lf.iter().cloned());
                let (_rt, rf) = self.check_condition_facts(right);
                self.cur_narrowed = saved;
                self.typed.node_types.insert(expr.id, Type::Bool);
                let mut f = lf;
                f.extend(rf);
                (HashSet::new(), f)
            }
            ExprKind::Compare { left, ops } if ops.len() == 1 && matches!(ops[0].0, CmpOp::Is | CmpOp::IsNot) => {
                let op = ops[0].0;
                let mut t = HashSet::new();
                let mut f = HashSet::new();
                // Check against declared type (don't narrow just to test `is None`).
                if let ExprKind::Name(n) = &left.kind {
                    let decl = self.lookup_declared(n).map(|ty| self.store.deep_resolve(&ty));
                    match decl {
                        Some(ty @ Type::Optional(_)) => {
                            self.typed.node_types.insert(left.id, ty);
                            if op == CmpOp::IsNot {
                                t.insert((n.clone(), Fact::NotNone));
                            } else {
                                f.insert((n.clone(), Fact::NotNone));
                            }
                        }
                        Some(Type::None) => {
                            self.typed.node_types.insert(left.id, Type::None);
                        }
                        Some(other) if other != Type::Unknown => {
                            self.typed.node_types.insert(left.id, other.clone());
                            self.diags.push(Diagnostic::new(
                                format!("`{}` can never be None (its type is `{}`)", n, other.display()),
                                left.span,
                            ));
                        }
                        _ => {
                            let _ = self.check_expr(left, None, false);
                        }
                    }
                } else {
                    let lt = self.check_expr(left, None, false);
                    let rlt = self.store.deep_resolve(&lt);
                    if !matches!(rlt, Type::Optional(_) | Type::None | Type::Unknown) {
                        self.diags.push(Diagnostic::new(
                            format!("expression of type `{}` can never be None", rlt.display()),
                            left.span,
                        ));
                    }
                }
                self.typed.node_types.insert(ops[0].1.id, Type::None);
                self.typed.node_types.insert(expr.id, Type::Bool);
                (t, f)
            }
            _ => {
                self.check_condition(expr);
                self.known_facts(expr)
            }
        }
    }

    /// What holds if the condition `expr`, which is checked already, is true, and if it is false.
    fn known_facts(&self, expr: &Expr) -> (Facts, Facts) {
        let (mut yes, mut no) = (Facts::new(), Facts::new());
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                (no, yes) = self.known_facts(inner);
            }
            ExprKind::Binary { op, left, right } if matches!(op, BinOp::And | BinOp::Or) => {
                let (lt, lf) = self.known_facts(left);
                let (rt, rf) = self.known_facts(right);
                if *op == BinOp::And {
                    yes = lt.into_iter().chain(rt).collect();
                } else {
                    no = lf.into_iter().chain(rf).collect();
                }
            }
            ExprKind::Compare { left, ops } => {
                let optional = matches!(self.typed.node_types.get(&left.id), Some(Type::Optional(_)));
                if let (ExprKind::Name(n), [(op, _)], true) = (&left.kind, ops.as_slice(), optional) {
                    match op {
                        CmpOp::IsNot => yes.insert((n.clone(), Fact::NotNone)),
                        CmpOp::Is => no.insert((n.clone(), Fact::NotNone)),
                        _ => false,
                    };
                }
            }
            ExprKind::Call { args, .. } => {
                let target = match self.typed.call_info.get(&expr.id).map(|c| &c.kind) {
                    Some(CallKind::IsInstance { target_class }) => target_class,
                    _ => return (yes, no),
                };
                let name = match args.first().map(|a| &a.value.kind) {
                    Some(ExprKind::Name(n)) if n != "self" => n,
                    _ => return (yes, no),
                };
                let Some(declared) = self.lookup_declared(name) else {
                    return (yes, no);
                };
                let declared = match self.store.deep_resolve(&declared) {
                    Type::Optional(t) => {
                        yes.insert((name.clone(), Fact::NotNone));
                        *t
                    }
                    t => t,
                };
                if self.can_be_class(&declared, target) {
                    yes.insert((name.clone(), Fact::IsClass(target.clone())));
                }
            }
            _ => {}
        }
        (yes, no)
    }

    /// Can a variable of type `ty` hold an object of `class`, more specific than `ty` says?
    fn can_be_class(&self, ty: &Type, class: &str) -> bool {
        match ty {
            Type::Class(c) => c != class && self.typed.is_subtype(class, c),
            Type::Protocol(p) => {
                let is_impl = |c: &str| {
                    self.typed.protocol_impls.get(p).is_some_and(|v| v.iter().any(|x| x == c))
                };
                let subclasses = self.typed.class_descendants.get(class);
                is_impl(class) && subclasses.into_iter().flatten().all(|c| is_impl(c))
            }
            _ => false,
        }
    }

    /// Drops the facts that `is_lost` picks, which stopped being true.
    fn lose_facts(&mut self, is_lost: impl Fn(&(String, Fact)) -> bool) {
        let (lost, kept): (Facts, Facts) =
            std::mem::take(&mut self.cur_narrowed).into_iter().partition(is_lost);
        self.cur_narrowed = kept;
        for all in &mut self.lost_facts {
            all.extend(lost.iter().cloned());
        }
    }

    fn check_condition(&mut self, expr: &Expr) {
        let ty = self.check_expr(expr, None, true);
        let rt = self.store.deep_resolve(&ty);
        if !is_condition_type(&rt) {
            self.diags.push(Diagnostic::new(
                format!("can't use `{}` as a condition", rt.display()),
                expr.span,
            ));
        }
    }

    fn check_expr(&mut self, expr: &Expr, expected: Option<&Type>, in_cond: bool) -> Type {
        if let Some(t) = self.known_types.get(&expr.id) {
            return t.clone();
        }
        // `[1]` as a `list[float] | None` is a list of floats.
        let inner = match (expected.map(|t| self.store.deep_resolve(t)), &expr.kind) {
            (
                Some(Type::Optional(t)),
                ExprKind::List(_)
                | ExprKind::Dict(_)
                | ExprKind::Set(_)
                | ExprKind::Tuple(_)
                | ExprKind::Lambda { .. }
                | ExprKind::ListComp { .. }
                | ExprKind::SetComp { .. }
                | ExprKind::DictComp { .. },
            ) => Some(*t),
            _ => None,
        };
        let expected = inner.as_ref().or(expected);
        let ty = match &expr.kind {
            ExprKind::Int(_) => {
                if matches!(expected.map(|t| self.store.resolve(t)), Some(Type::Float)) {
                    Type::Float
                } else {
                    Type::Int
                }
            }
            ExprKind::Float(_) => Type::Float,
            ExprKind::Str(_) => Type::Str,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::None => Type::None,
            ExprKind::Name(name) => self.check_name(name, expr.id, expr.span),
            ExprKind::FString(parts) => {
                for p in parts {
                    if let FStringPart::Expr {
                        expr: sub,
                        format_spec,
                        spec_span,
                    } = p
                    {
                        let st = self.check_expr(sub, None, false);
                        if let Some(spec) = format_spec {
                            if !is_valid_format_spec(spec) {
                                self.diags.push(Diagnostic::new(
                                    format!("unsupported format spec `{}`", spec),
                                    spec_span.unwrap_or(sub.span),
                                ));
                            } else if spec.starts_with('.') && spec.ends_with('f') {
                                let rs = self.store.deep_resolve(&st);
                                if !rs.is_numeric() && rs != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "format spec `{}` requires a number, not `{}`",
                                            spec,
                                            rs.display()
                                        ),
                                        spec_span.unwrap_or(sub.span),
                                    ));
                                }
                            }
                        }
                    }
                }
                Type::Str
            }
            ExprKind::Await(inner) => {
                let it = self.check_expr(inner, None, false);
                let ri = self.store.deep_resolve(&it);
                match ri {
                    Type::Task(t) => *t,
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`await` requires a `Task[T]`, got `{}`", other.display()),
                            inner.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Lambda { params, body } => {
                let (hint_ps, hint_ret) = match expected.map(|h| self.store.deep_resolve(h)) {
                    Some(Type::Fn(ps, r)) if ps.len() == params.len() => (Some(ps), Some(*r)),
                    _ => (None, None),
                };
                let mut saved_entries: Vec<(String, Option<Type>)> = Vec::new();
                let narrowed_outside = self.cur_narrowed.clone();
                self.cur_narrowed
                    .retain(|(n, _)| params.iter().all(|p| p.name != *n));
                let mut param_tys = Vec::new();
                for (i, p) in params.iter().enumerate() {
                    let pty = if let Some(ann) = &p.ann {
                        self.resolve_type_ann(ann)
                    } else if let Some(hps) = &hint_ps {
                        hps[i].clone()
                    } else {
                        self.store.fresh_var()
                    };
                    self.record_type(p.id, pty.clone());
                    let prev = self.cur_locals.insert(p.name.clone(), pty.clone());
                    saved_entries.push((p.name.clone(), prev));
                    param_tys.push(pty);
                }
                let ret_ty = self.check_expr(body, hint_ret.as_ref(), false);
                if let Some(hr) = &hint_ret {
                    if let Err((a, b)) = self.compat(hr, &ret_ty) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "expected lambda return type `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            body.span,
                        ));
                    }
                }
                self.cur_narrowed = narrowed_outside;
                for (name, prev) in saved_entries {
                    match prev {
                        Some(t) => {
                            self.cur_locals.insert(name, t);
                        }
                        None => {
                            self.cur_locals.remove(&name);
                        }
                    }
                }
                let mut free = HashSet::new();
                collect_free_vars_expr(body, &mut free);
                for p in params {
                    free.remove(&p.name);
                }
                let mut captures: Vec<(String, Type)> = Vec::new();
                let mut free_sorted: Vec<String> = free.into_iter().collect();
                free_sorted.sort();
                for fname in free_sorted {
                    if fname == "self" && self.cur_class.is_some() {
                        self.diags.push(Diagnostic::new(
                            "cannot capture `self` inside `lambda`; bind needed fields to local variables first",
                            expr.span,
                        ));
                        continue;
                    }
                    if let Some(t) = self.lookup_declared(&fname) {
                        captures.push((fname, self.store.deep_resolve(&t)));
                    }
                }
                self.typed.lambda_captures.insert(expr.id, captures);
                self.lambda_spans.insert(expr.id, expr.span);
                Type::Fn(param_tys, Box::new(ret_ty))
            }
            ExprKind::Unary { op, expr: inner } => {
                let it = self.check_expr(inner, None, *op == UnaryOp::Not && in_cond);
                let ri = self.store.deep_resolve(&it);
                let method = match op {
                    UnaryOp::Neg => "__neg__",
                    UnaryOp::Pos => "__pos__",
                    UnaryOp::BitNot => "__invert__",
                    UnaryOp::Not => "",
                };
                if self.defines_method(&ri, method) {
                    let ty =
                        self.check_operator_call(expr.id, (inner, &ri), method, None, expr.span);
                    return self.record_type(expr.id, ty);
                }
                match op {
                    UnaryOp::Not => {
                        if !in_cond && ri != Type::Bool && ri != Type::Unknown {
                            // `not x` returning bool works in conditions and on bools;
                            // allow truthiness in `not` as a bool expr if in condition, else hint.
                            if matches!(
                                ri,
                                Type::Int
                                    | Type::Float
                                    | Type::Str
                                    | Type::List(_)
                                    | Type::Dict(_, _)
                            ) {
                                self.diags.push(
                                    Diagnostic::new(
                                        format!(
                                            "`not` on `{}` is only allowed inside conditions (`if`/`while`)",
                                            ri.display()
                                        ),
                                        expr.span,
                                    )
                                    .with_help("write an explicit check like `x == 0` or `len(xs) == 0`"),
                                );
                            } else {
                                self.diags.push(Diagnostic::new(
                                    format!("can't apply `not` to `{}`", ri.display()),
                                    expr.span,
                                ));
                            }
                        }
                        Type::Bool
                    }
                    UnaryOp::Neg | UnaryOp::Pos => {
                        if ri.is_numeric() || ri == Type::Unknown {
                            ri
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("can't apply unary `{}` to `{}`", if *op == UnaryOp::Neg { "-" } else { "+" }, ri.display()),
                                expr.span,
                            ));
                            Type::Unknown
                        }
                    }
                    UnaryOp::BitNot => {
                        if ri == Type::Int || ri == Type::Unknown {
                            Type::Int
                        } else {
                            self.diags.push(Diagnostic::new(
                                format!("can't apply `~` to `{}`", ri.display()),
                                expr.span,
                            ));
                            Type::Unknown
                        }
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                self.check_binary(expr.id, *op, left, right, expr.span, in_cond)
            }
            ExprKind::Compare { left, ops } => {
                let mut prev_ty = self.check_expr(left, None, false);
                for (op, rhs) in ops {
                    let rhs_ty = self.check_expr(rhs, None, false);
                    if !matches!(op, CmpOp::Is | CmpOp::IsNot | CmpOp::In | CmpOp::NotIn) {
                        // An unannotated lambda parameter or an empty list takes the type it is
                        // compared with.
                        let l = self.store.deep_resolve(&prev_ty);
                        let r = self.store.deep_resolve(&rhs_ty);
                        if l.has_unresolved_var() || r.has_unresolved_var() {
                            let _ = self.store.unify(&l, &r);
                        }
                    }
                    let lp = self.store.deep_resolve(&prev_ty);
                    let rr = self.store.deep_resolve(&rhs_ty);
                    match op {
                        CmpOp::Is | CmpOp::IsNot => {
                            if !matches!(lp, Type::Optional(_) | Type::None | Type::Unknown) {
                                let name_hint = if let ExprKind::Name(n) = &left.kind {
                                    format!("`{}` can never be None", n)
                                } else {
                                    format!("expression of type `{}` can never be None", lp.display())
                                };
                                self.diags.push(Diagnostic::new(name_hint, left.span));
                            }
                        }
                        CmpOp::In | CmpOp::NotIn => match &rr {
                            Type::List(elem) | Type::Set(elem) => {
                                if self.store.unify(elem, &lp).is_err() && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't check `{}` in `{}`",
                                            lp.display(),
                                            rr.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Dict(k, _) => {
                                if self.store.unify(k, &lp).is_err() && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't check `{}` in `{}`",
                                            lp.display(),
                                            rr.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Str => {
                                if lp != Type::Str && lp != Type::Unknown {
                                    self.diags.push(Diagnostic::new(
                                        format!("`in str` requires `str`, not `{}`", lp.display()),
                                        left.span,
                                    ));
                                }
                            }
                            Type::Tuple(ts) => {
                                if let Some(t) = ts.iter().find(|t| !self.can_compare(&lp, t)) {
                                    self.diags.push(Diagnostic::new(
                                        format!(
                                            "can't compare `{}` and `{}`",
                                            lp.display(),
                                            t.display()
                                        ),
                                        rhs.span,
                                    ));
                                }
                            }
                            Type::Unknown => {}
                            other => {
                                self.diags.push(Diagnostic::new(
                                    format!("can't use `in` on `{}`", other.display()),
                                    rhs.span,
                                ));
                            }
                        },
                        CmpOp::Eq | CmpOp::NotEq => {
                            if lp != Type::Unknown
                                && rr != Type::Unknown
                                && !self.can_compare(&lp, &rr)
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "can't compare `{}` and `{}`",
                                        lp.display(),
                                        rr.display()
                                    ),
                                    rhs.span,
                                ));
                            }
                        }
                        _ => {
                            if lp != Type::Unknown
                                && rr != Type::Unknown
                                && !self.can_compare(&lp, &rr)
                            {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "can't compare `{}` and `{}`",
                                        lp.display(),
                                        rr.display()
                                    ),
                                    rhs.span,
                                ));
                            } else if matches!((&lp, &rr), (Type::Class(x), Type::Class(y))
                                if self.typed.is_subtype(x, y))
                            {
                                self.check_order_op(*op, &rr, rhs.span);
                            } else {
                                self.check_order_op(*op, &lp, rhs.span);
                            }
                        }
                    }
                    prev_ty = rhs_ty;
                }
                Type::Bool
            }
            ExprKind::List(elts) => {
                let elem_hint = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::List(inner)) => Some(*inner),
                    _ => None,
                };
                if elts.is_empty() {
                    let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                    Type::List(Box::new(elem))
                } else {
                    let has_elem_hint = elem_hint.is_some();
                    let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                    let mut saw_float = false;
                    let mut all_num = true;
                    let is_nested = matches!(
                        elem,
                        Type::Fn(_, _) | Type::Tuple(_) | Type::List(_) | Type::Dict(_, _)
                    );
                    let pass_hint = if has_elem_hint && is_nested {
                        Some(elem.clone())
                    } else {
                        None
                    };
                    for e in elts {
                        let et = if has_elem_hint {
                            self.check_expr(e, pass_hint.as_ref(), false)
                        } else {
                            self.check_stored(e, None)
                        };
                        let re = self.store.deep_resolve(&et);
                        if re == Type::Float {
                            saw_float = true;
                        }
                        if !re.is_numeric() && re != Type::Unknown {
                            all_num = false;
                        }
                    }
                    if all_num && saw_float {
                        let _ = self.store.unify(&elem, &Type::Float);
                        Type::List(Box::new(Type::Float))
                    } else if has_elem_hint {
                        for e in elts {
                            let et = self
                                .typed
                                .node_types
                                .get(&e.id)
                                .cloned()
                                .unwrap_or(Type::Unknown);
                            if let Err((a, b)) = self.compat(&elem, &et) {
                                self.diags.push(Diagnostic::new(
                                    format!(
                                        "list elements must have the same type: expected `{}`, got `{}`",
                                        self.store.deep_resolve(&a).display(),
                                        self.store.deep_resolve(&b).display()
                                    ),
                                    e.span,
                                ));
                            }
                        }
                        Type::List(Box::new(self.store.resolve(&elem)))
                    } else {
                        let mut class_list: Vec<String> = Vec::new();
                        for e in elts {
                            let et = self.typed.node_types.get(&e.id).cloned().unwrap_or(Type::Unknown);
                            if let Type::Class(cn) = self.store.deep_resolve(&et) {
                                class_list.push(cn);
                            }
                            if let Err((a, b)) = self.store.unify(&elem, &et) {
                                let ra = self.store.deep_resolve(&a);
                                let rb = self.store.deep_resolve(&b);
                                let mut d = Diagnostic::new(
                                    format!(
                                        "list elements must have the same type: expected `{}`, got `{}`",
                                        ra.display(),
                                        rb.display()
                                    ),
                                    e.span,
                                );
                                if let (Type::Class(ca), Type::Class(cb)) = (&ra, &rb) {
                                    // Find common ancestor if any.
                                    let mut cur = self.typed.class_bases.get(ca).and_then(|x| x.clone());
                                    while let Some(anc) = cur {
                                        if self.typed.is_subtype(cb, &anc) {
                                            d = d.with_help(format!(
                                                "write `xs: list[{}] = [...]`",
                                                anc
                                            ));
                                            break;
                                        }
                                        cur = self.typed.class_bases.get(&anc).and_then(|x| x.clone());
                                    }
                                    let _ = &class_list;
                                }
                                self.diags.push(d);
                            }
                        }
                        Type::List(Box::new(self.store.resolve(&elem)))
                    }
                }
            }
            ExprKind::Tuple(elts) => {
                let want = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::Tuple(ts)) if ts.len() == elts.len() => ts,
                    Some(Type::Optional(t)) => match *t {
                        Type::Tuple(ts) if ts.len() == elts.len() => ts,
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                let parts = elts.iter().enumerate();
                Type::Tuple(parts.map(|(i, e)| self.check_part(e, want.get(i))).collect())
            }
            ExprKind::Dict(entries) => {
                let (kh, vh) = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::Dict(k, v)) => (Some(*k), Some(*v)),
                    _ => (None, None),
                };
                let key_ty = kh.unwrap_or_else(|| self.store.fresh_var());
                let val_ty = vh.unwrap_or_else(|| self.store.fresh_var());
                for (k, v) in entries {
                    let kt = self.check_expr(k, Some(&key_ty), false);
                    let rkt = self.store.deep_resolve(&kt);
                    if rkt != Type::Unknown && !rkt.is_valid_dict_key() {
                        self.diags.push(Diagnostic::new(
                            format!("dict key must be `int`, `str`, or `bool`, not `{}`", rkt.display()),
                            k.span,
                        ));
                    }
                    if let Err((a, b)) = self.store.unify(&key_ty, &kt) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "dict keys must match: expected `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            k.span,
                        ));
                    }
                    let vt = self.check_stored(v, Some(&val_ty));
                    if let Err((a, b)) = self.compat(&val_ty, &vt) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "dict values must match: expected `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            v.span,
                        ));
                    }
                }
                Type::Dict(
                    Box::new(self.store.resolve(&key_ty)),
                    Box::new(self.store.resolve(&val_ty)),
                )
            }
            ExprKind::Set(elts) => {
                let elem_hint = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::Set(inner)) => Some(*inner),
                    _ => None,
                };
                let elem = elem_hint.unwrap_or_else(|| self.store.fresh_var());
                for e in elts {
                    let et = self.check_expr(e, None, false);
                    let re = self.store.deep_resolve(&et);
                    if re != Type::Unknown && !re.is_valid_dict_key() {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "set item must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                                re.display()
                            ),
                            e.span,
                        ));
                    } else if let Err((a, b)) = self.store.unify(&elem, &re) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "expected set item `{}`, got `{}`",
                                self.store.deep_resolve(&a).display(),
                                self.store.deep_resolve(&b).display()
                            ),
                            e.span,
                        ));
                    }
                }
                Type::Set(Box::new(self.store.deep_resolve(&elem)))
            }
            ExprKind::DictComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let want = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::Dict(k, v)) => Some(Type::Tuple(vec![*k, *v])),
                    _ => None,
                };
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), want.as_ref());
                let Type::Tuple(kv) = self.store.deep_resolve(&et) else {
                    unreachable!("the parser builds a tuple");
                };
                if kv[0] != Type::Unknown && !kv[0].is_valid_dict_key() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "dict key must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                            kv[0].display()
                        ),
                        elt.children()[0].span,
                    ));
                }
                Type::Dict(Box::new(kv[0].clone()), Box::new(kv[1].clone()))
            }
            ExprKind::Generator {
                elt,
                target,
                iter,
                cond,
            } => {
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), None);
                Type::List(Box::new(et))
            }
            ExprKind::IfElse { cond, then, other } => {
                let (yes, no) = self.check_condition_facts(cond);
                let saved = self.cur_narrowed.clone();
                self.cur_narrowed.extend(yes);
                let t = self.check_stored(then, expected);
                self.cur_narrowed = saved.clone();
                self.cur_narrowed.extend(no);
                let o = self.check_stored(other, expected);
                self.cur_narrowed = saved;
                self.either_type(expected, &t, &o, expr.span)
            }
            ExprKind::SetComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), None);
                let re = self.store.deep_resolve(&et);
                if re != Type::Unknown && !re.is_valid_dict_key() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "set item must be `int`, `str`, `bool`, or a tuple of keys, not `{}`",
                            re.display()
                        ),
                        elt.span,
                    ));
                }
                Type::Set(Box::new(re))
            }
            ExprKind::ListComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let want = match expected.map(|t| self.store.deep_resolve(t)) {
                    Some(Type::List(t)) => Some(*t),
                    _ => None,
                };
                let et = self.check_comprehension(elt, target, iter, cond.as_deref(), want.as_ref());
                Type::List(Box::new(et))
            }
            ExprKind::Index { value, index } => {
                let vt = self.check_expr(value, None, false);
                let rv = self.store.deep_resolve(&vt);
                match rv {
                    Type::List(elem) => {
                        let it = self.check_expr(index, Some(&Type::Int), false);
                        self.check_assign_compat(&Type::Int, &it, index, None);
                        self.store.resolve(&elem)
                    }
                    Type::Str => {
                        let it = self.check_expr(index, Some(&Type::Int), false);
                        self.check_assign_compat(&Type::Int, &it, index, None);
                        Type::Str
                    }
                    Type::Dict(k, v) => {
                        let mut stmts = String::new();
                        let _ = &mut stmts;
                        let kt = self.check_expr(index, Some(&k), false);
                        if let Err((a, b)) = self.store.unify(&k, &kt) {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "expected dict key `{}`, got `{}`",
                                    self.store.deep_resolve(&a).display(),
                                    self.store.deep_resolve(&b).display()
                                ),
                                index.span,
                            ));
                        }
                        self.store.resolve(&v)
                    }
                    Type::Tuple(ts) => {
                        if let Some(idx) = const_int_expr(index) {
                            let i = if idx < 0 {
                                ts.len() as i64 + idx
                            } else {
                                idx
                            };
                            if i >= 0 && (i as usize) < ts.len() {
                                ts[i as usize].clone()
                            } else {
                                self.diags.push(Diagnostic::new(
                                    format!("tuple index {} out of range", idx),
                                    index.span,
                                ));
                                Type::Unknown
                            }
                        } else {
                            self.diags.push(Diagnostic::new(
                                "tuple index must be a constant integer",
                                index.span,
                            ));
                            Type::Unknown
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` does not support indexing", other.display()),
                            expr.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => {
                let vt = self.check_expr(value, None, false);
                if let Some(s) = start {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                if let Some(s) = stop {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                if let Some(s) = step {
                    let st = self.check_expr(s, Some(&Type::Int), false);
                    self.check_assign_compat(&Type::Int, &st, s, None);
                }
                let rv = self.store.deep_resolve(&vt);
                match rv {
                    Type::List(_) | Type::Str | Type::Unknown => rv,
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` does not support slicing", other.display()),
                            expr.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Attr { value, name } => {
                if let ExprKind::Name(obj_name) = &value.kind {
                    if self.typed.imports.math_alias.as_deref() == Some(obj_name.as_str()) {
                        if MATH_CONSTANTS.contains(&name.as_str()) {
                            self.typed
                                .attr_info
                                .insert(expr.id, AttrKind::MathConst(name.clone()));
                            return self.record_type(expr.id, Type::Float);
                        }
                        self.diags.push(Diagnostic::new(
                            format!("`math` has no constant `{}`", name),
                            expr.span,
                        ));
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.is_os(obj_name) {
                        self.diags.push(
                            Diagnostic::new(format!("`os` has no attribute `{}`", name), expr.span)
                                .with_help(format!(
                                    "supported os functions: {}",
                                    OS_FUNCTIONS.join(", ")
                                )),
                        );
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.typed.imports.sys_alias.as_deref() == Some(obj_name.as_str()) {
                        if name == "argv" {
                            self.typed.attr_info.insert(expr.id, AttrKind::SysArgv);
                            return self.record_type(expr.id, Type::List(Box::new(Type::Str)));
                        }
                        self.diags.push(Diagnostic::new(
                            format!("`sys` has no attribute `{}`", name),
                            expr.span,
                        ));
                        return self.record_type(expr.id, Type::Unknown);
                    }
                    if self.lookup_declared(obj_name).is_none() {
                        if let Some(ei) = self.typed.enums.get(obj_name).cloned() {
                            return self.check_enum_unit_variant(expr.id, &ei, None, name, expr.span);
                        }
                    }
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
                                return self.check_enum_unit_variant(
                                    expr.id,
                                    &ei,
                                    Some(targs),
                                    name,
                                    expr.span,
                                );
                            }
                        }
                    }
                }
                let vt = self.check_expr(value, None, false);
                let rv = self.store.deep_resolve(&vt);
                match rv {
                    Type::Class(cn) => {
                        if let Some(ci) = self.typed.classes.get(&cn) {
                            if let Some(fi) = ci.fields.iter().find(|f| f.name == *name) {
                                self.typed.attr_info.insert(expr.id, AttrKind::Field);
                                fi.ty.clone()
                            } else {
                                let cands: Vec<&str> =
                                    ci.fields.iter().map(|f| f.name.as_str()).collect();
                                let mut d = Diagnostic::new(
                                    format!("`{}` has no field `{}`", cn, name),
                                    expr.span,
                                );
                                if let Some(s) = find_similar(name, cands) {
                                    d = d.with_help(format!("did you mean `{}`?", s));
                                }
                                self.diags.push(d);
                                Type::Unknown
                            }
                        } else {
                            Type::Unknown
                        }
                    }
                    Type::GenericClass(cn, targs) => {
                        if let Some(ci) = self.typed.classes.get(&cn) {
                            if let Some(fi) = ci.fields.iter().find(|f| f.name == *name) {
                                let subst: HashMap<String, Type> = ci
                                    .type_params
                                    .iter()
                                    .zip(targs.iter())
                                    .map(|(tp, t)| (tp.name.clone(), t.clone()))
                                    .collect();
                                self.typed.attr_info.insert(expr.id, AttrKind::Field);
                                subst_type_params(&fi.ty, &subst)
                            } else {
                                let cands: Vec<&str> =
                                    ci.fields.iter().map(|f| f.name.as_str()).collect();
                                let mut d = Diagnostic::new(
                                    format!("`{}` has no field `{}`", cn, name),
                                    expr.span,
                                );
                                if let Some(s) = find_similar(name, cands) {
                                    d = d.with_help(format!("did you mean `{}`?", s));
                                }
                                self.diags.push(d);
                                Type::Unknown
                            }
                        } else {
                            Type::Unknown
                        }
                    }
                    Type::Unknown => Type::Unknown,
                    Type::Optional(inner) => {
                        let mut d = Diagnostic::new(
                            format!(
                                "`{}` has no attribute `{}`",
                                Type::Optional(inner).display(),
                                name
                            ),
                            expr.span,
                        );
                        if let ExprKind::Name(n) = &value.kind {
                            d = d.with_help(format!(
                                "`{}` might be None; check `if {} is not None:` first",
                                n, n
                            ));
                        }
                        self.diags.push(d);
                        Type::Unknown
                    }
                    other => {
                        self.diags.push(Diagnostic::new(
                            format!("`{}` has no attribute `{}`", other.display(), name),
                            expr.span,
                        ));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Call { callee, args } => self.check_call(expr.id, callee, args, expr.span),
        };
        self.record_type(expr.id, ty)
    }

    fn record_type(&mut self, id: NodeId, ty: Type) -> Type {
        self.typed.node_types.insert(id, ty.clone());
        ty
    }

    fn check_name(&mut self, name: &str, node_id: NodeId, span: Span) -> Type {
        if let Some(t) = self.lookup_declared(name) {
            let mut ty = self.store.deep_resolve(&t);
            self.typed.narrowed.remove(&node_id);
            self.typed.narrowed_class.remove(&node_id);
            if self.cur_narrowed.contains(&(name.to_string(), Fact::NotNone)) {
                if let Type::Optional(inner) = ty {
                    self.typed.narrowed.insert(node_id);
                    ty = *inner;
                }
            }
            // The most specific class that fits. Sorted, so that it is always the same one.
            let mut classes: Vec<&String> = self
                .cur_narrowed
                .iter()
                .filter_map(|(n, f)| match f {
                    Fact::IsClass(c) if n == name => Some(c),
                    _ => None,
                })
                .filter(|c| self.can_be_class(&ty, c))
                .collect();
            classes.sort();
            let best = classes
                .iter()
                .find(|c| !classes.iter().any(|d| d != *c && self.typed.is_subtype(d, c)))
                .map(|c| c.to_string());
            if let Some(class) = best {
                self.typed.narrowed_class.insert(node_id, (ty, class.clone()));
                return Type::Class(class);
            }
            return ty;
        }
        if let Some(math_item) = self.typed.imports.math_from.get(name) {
            if MATH_CONSTANTS.contains(&math_item.as_str()) {
                let constant = AttrKind::MathConst(math_item.clone());
                self.typed.attr_info.insert(node_id, constant);
                return Type::Float;
            }
        }
        if let Some(sys_item) = self.typed.imports.sys_from.get(name) {
            if sys_item == "argv" {
                self.typed.attr_info.insert(node_id, AttrKind::SysArgv);
                return Type::List(Box::new(Type::Str));
            }
        }
        if let Some(sig) = self.typed.func_sigs.get(name).cloned() {
            if !sig.is_method {
                if !sig.type_params.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "generic function `{}` cannot be used as a value directly; wrap it in a `lambda`",
                            name
                        ),
                        span,
                    ));
                    return Type::Unknown;
                }
                self.ensure_checked(name, span);
                let sig = self.typed.func_sigs.get(name).unwrap().clone();
                let ptys: Vec<Type> = sig
                    .params
                    .iter()
                    .map(|p| self.store.deep_resolve(&p.ty))
                    .collect();
                let rt = self.store.deep_resolve(&sig.ret);
                let eff_ret = if sig.is_async {
                    Type::Task(Box::new(rt))
                } else {
                    rt
                };
                self.typed.fn_values.insert(node_id, name.to_string());
                return Type::Fn(ptys, Box::new(eff_ret));
            }
        }
        if self.cur_fn_id != TOPLEVEL_ID && self.typed.toplevel_vars.contains(name) {
            self.diags.push(Diagnostic::new(
                "globals aren't supported yet; pass it as a parameter",
                span,
            ));
            return Type::Unknown;
        }
        let mut cands: Vec<String> = Vec::new();
        cands.extend(self.cur_params.keys().cloned());
        cands.extend(self.cur_locals.keys().cloned());
        let mut d = Diagnostic::new(format!("`{}` is not defined", name), span);
        if let Some(s) = find_similar(name, cands.iter().map(|s| s.as_str())) {
            d = d.with_help(format!("did you mean `{}`?", s));
        }
        self.diags.push(d);
        Type::Unknown
    }

    /// In `x + 1`, a not-yet-known `x` (such as an unannotated lambda parameter) takes the
    /// type of the other operand.
    fn pin_unknown_operand(&mut self, op: BinOp, lt: &Type, rt: &Type) {
        if matches!(op, BinOp::And | BinOp::Or) {
            return;
        }
        let rl = self.store.deep_resolve(lt);
        let rr = self.store.deep_resolve(rt);
        let (var, other) = match (&rl, &rr) {
            (Type::Var(_), Type::Var(_)) => return,
            (Type::Var(_), other) => (&rl, other),
            (other, Type::Var(_)) => (&rr, other),
            _ => return,
        };
        let pinned = match (op, other) {
            (_, Type::Int | Type::Float) => other.clone(),
            // Repetition: `"ab" * n`.
            (BinOp::Mul, Type::Str | Type::List(_)) => Type::Int,
            (BinOp::Add, Type::Str | Type::List(_)) => other.clone(),
            (BinOp::Sub | BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor, Type::Set(_)) => {
                other.clone()
            }
            _ => return,
        };
        let _ = self.store.unify(var, &pinned);
    }

    /// Does a value of type `ty` have a method `name` that the program defines?
    fn defines_method(&self, ty: &Type, name: &str) -> bool {
        let in_protocol = |p: &String| {
            self.typed
                .protocols
                .get(p)
                .is_some_and(|p| p.methods.iter().any(|m| m.name == name))
        };
        match ty {
            Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => {
                self.typed.has_method(c, name)
            }
            Type::Protocol(p) => in_protocol(p),
            Type::Param(t) => self.cur_type_param_bounds.get(t).is_some_and(in_protocol),
            _ => false,
        }
    }

    fn synthetic_id(&mut self) -> NodeId {
        self.next_synthetic += 1;
        NodeId(self.next_synthetic)
    }

    /// Checks `recv.method(arg)` written as an operator. `known` are the operands' types.
    fn check_operator_call(
        &mut self,
        id: NodeId,
        (recv, recv_ty): (&Expr, &Type),
        method: &str,
        arg: Option<(&Expr, &Type)>,
        span: Span,
    ) -> Type {
        let callee = Expr {
            id: self.synthetic_id(),
            kind: ExprKind::Attr {
                value: Box::new(recv.clone()),
                name: method.to_string(),
            },
            span,
        };
        let args: Vec<CallArg> = arg
            .iter()
            .map(|(a, _)| CallArg {
                name: None,
                value: (*a).clone(),
                span: a.span,
            })
            .collect();
        // The operands are checked already; doing it again for every level of `a + b + c`
        // would take exponential time.
        let operands = std::iter::once((recv, recv_ty)).chain(arg);
        let ids: Vec<NodeId> = operands
            .map(|(e, t)| {
                self.known_types.insert(e.id, t.clone());
                e.id
            })
            .collect();
        let ty = self.check_call(id, &callee, &args, span);
        for i in ids {
            self.known_types.remove(&i);
        }
        let kind = ExprKind::Call {
            callee: Box::new(callee),
            args,
        };
        self.typed.operator_calls.insert(id, Expr { id, kind, span });
        ty
    }

    /// Checks `left op right` if one of them defines the operator.
    fn check_operator(
        &mut self,
        id: NodeId,
        op: BinOp,
        left: (&Expr, &Type),
        right: (&Expr, &Type),
        span: Span,
    ) -> Option<Type> {
        let (method, reflected) = crate::check::operator_methods(op)?;
        let has_reflected = self.defines_method(right.1, reflected);
        if self.defines_method(left.1, method) {
            let fits = match left.1 {
                Type::Class(c) => {
                    let sig = self.typed.func_sigs.get(&format!("{}::{}", c, method));
                    let want = sig.and_then(|s| s.params.first()).map(|p| p.ty.clone());
                    want.is_none_or(|w| self.compat(&w, right.1).is_ok())
                }
                _ => true,
            };
            if fits || !has_reflected {
                return Some(self.check_operator_call(id, left, method, Some(right), span));
            }
        }
        if !has_reflected {
            return None;
        }
        let has_call = |e: &Expr| {
            let mut found = false;
            e.walk(&mut |x| found |= matches!(x.kind, ExprKind::Call { .. } | ExprKind::Await(_)));
            found
        };
        if has_call(left.0) && has_call(right.0) {
            self.diags.push(
                Diagnostic::new(
                    format!("can't tell which side of `{}` to run first", reflected),
                    span,
                )
                .with_help("store the left side in a variable first"),
            );
            return Some(Type::Unknown);
        }
        Some(self.check_operator_call(id, right, reflected, Some(left), span))
    }

    /// Checks `target op= value` if the class of one of them defines the operator.
    fn check_operator_assign(
        &mut self,
        stmt: &Stmt,
        op: AugOp,
        (target, target_ty): (&Expr, &Type),
        (value, value_ty): (&Expr, &Type),
    ) -> bool {
        let (in_place, op) = match op {
            AugOp::Add => ("__iadd__", BinOp::Add),
            AugOp::Sub => ("__isub__", BinOp::Sub),
            AugOp::Mul => ("__imul__", BinOp::Mul),
            AugOp::Div => ("__itruediv__", BinOp::Div),
            AugOp::FloorDiv => ("__ifloordiv__", BinOp::FloorDiv),
            AugOp::Mod => ("__imod__", BinOp::Mod),
        };
        let (method, reflected) = crate::check::operator_methods(op).unwrap();
        let is_in_place = self.defines_method(target_ty, in_place);
        if !is_in_place
            && !self.defines_method(target_ty, method)
            && !self.defines_method(value_ty, reflected)
        {
            return false;
        }
        let mut has_call = false;
        target.walk(&mut |e| has_call |= matches!(e.kind, ExprKind::Call { .. } | ExprKind::Await(_)));
        if has_call {
            self.diags.push(
                Diagnostic::new("this target can't contain a call", target.span)
                    .with_help("store the result of the call in a variable first"),
            );
            return true;
        }
        let read = crate::inherit::clone_expr_fresh(target, &mut self.next_synthetic);
        let read_ty = self.check_expr(&read, None, false);
        let read_ty = self.store.deep_resolve(&read_ty);
        let id = self.synthetic_id();
        let (left, right) = ((&read, &read_ty), (value, value_ty));
        if is_in_place {
            // `a.__iadd__(b)` changes `a` itself, also when `a` belongs to the caller.
            // `check_program` makes sure that the method gives back `self`.
            self.check_operator_call(id, left, in_place, Some(right), stmt.span);
            if let Some(call) = self.typed.operator_calls.get(&id).cloned() {
                self.typed.in_place_calls.push((id, stmt.span));
                self.typed.operator_stmts.insert(
                    stmt.id,
                    Stmt {
                        id: stmt.id,
                        kind: StmtKind::Expr(call),
                        span: stmt.span,
                    },
                );
            }
            return true;
        }
        let new_ty = self.check_operator(id, op, left, right, stmt.span);
        let Some(call) = self.typed.operator_calls.get(&id).cloned() else {
            return true;
        };
        let new = Stmt {
            id: stmt.id,
            kind: StmtKind::Assign {
                target: target.clone(),
                ann: None,
                value: call,
            },
            span: stmt.span,
        };
        self.known_types.insert(id, new_ty.unwrap_or(Type::Unknown));
        self.check_stmt(&new);
        self.known_types.remove(&id);
        self.typed.operator_stmts.insert(stmt.id, new);
        true
    }

    fn check_binary(
        &mut self,
        id: NodeId,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        span: Span,
        in_cond: bool,
    ) -> Type {
        let lt = self.check_expr(left, None, in_cond && matches!(op, BinOp::And | BinOp::Or));
        let saved = self.cur_narrowed.clone();
        if matches!(op, BinOp::And | BinOp::Or) {
            let (yes, no) = self.known_facts(left);
            self.cur_narrowed.extend(if op == BinOp::And { yes } else { no });
        }
        let rt = self.check_expr(right, None, in_cond && matches!(op, BinOp::And | BinOp::Or));
        self.cur_narrowed = saved;
        self.pin_unknown_operand(op, &lt, &rt);
        let rl = self.store.deep_resolve(&lt);
        let rr = self.store.deep_resolve(&rt);
        if !matches!(op, BinOp::And | BinOp::Or) {
            if let Some((e, _)) = [(left, &rl), (right, &rr)]
                .into_iter()
                .find(|(_, t)| matches!(t, Type::Var(_)))
            {
                let what = match &e.kind {
                    ExprKind::Name(n) => format!("`{}`", n),
                    _ => "this value".to_string(),
                };
                self.diags.push(
                    Diagnostic::new(format!("can't tell the type of {}", what), e.span)
                        .with_help("add a type annotation, e.g. `lambda (x: int): x + x`"),
                );
                return Type::Unknown;
            }
        }
        if rl == Type::Unknown || rr == Type::Unknown {
            return if matches!(op, BinOp::And | BinOp::Or) {
                Type::Bool
            } else {
                Type::Unknown
            };
        }
        if let Some(t) = self.check_operator(id, op, (left, &rl), (right, &rr), span) {
            return t;
        }

        match op {
            BinOp::And | BinOp::Or => {
                if !in_cond && (rl != Type::Bool || rr != Type::Bool) {
                    self.diags.push(
                        Diagnostic::new(
                            format!(
                                "`{}` on `{}` and `{}` is only allowed inside conditions (`if`/`while`)",
                                if op == BinOp::And { "and" } else { "or" },
                                rl.display(),
                                rr.display()
                            ),
                            span,
                        )
                        .with_help("use `bool` values or write an explicit `if`/`else`"),
                    );
                }
                Type::Bool
            }
            BinOp::Add => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Str, Type::Str) => Type::Str,
                (Type::List(a), Type::List(b)) => {
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't concatenate `{}` and `{}`",
                                Type::List(Box::new(self.store.deep_resolve(&x))).display(),
                                Type::List(Box::new(self.store.deep_resolve(&y))).display()
                            ),
                            span,
                        ));
                    }
                    Type::List(Box::new(self.store.resolve(a)))
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't add `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if (rl == Type::Int && rr == Type::Str) || (rl == Type::Str && rr == Type::Int)
                    {
                        d = d.with_help("convert with str(...)");
                    } else if matches!(rl, Type::Param(_)) || matches!(rr, Type::Param(_)) {
                        d = Diagnostic::new(
                            format!(
                                "can't add `{}` and `{}` (generic types only support comparison and printing)",
                                rl.display(),
                                rr.display()
                            ),
                            span,
                        );
                    } else if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Sub => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Set(a), Type::Set(b)) => {
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't subtract `set[{}]` and `set[{}]`",
                                self.store.deep_resolve(&x).display(),
                                self.store.deep_resolve(&y).display()
                            ),
                            span,
                        ));
                    }
                    Type::Set(Box::new(self.store.deep_resolve(a)))
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't subtract `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Mul => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                (Type::Str, Type::Int) | (Type::Int, Type::Str) => Type::Str,
                (Type::List(a), Type::Int) | (Type::Int, Type::List(a)) => {
                    Type::List(a.clone())
                }
                _ => {
                    let mut d = Diagnostic::new(
                        format!("can't multiply `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    );
                    if let Some(h) = optional_operand_help(left, &rl, right, &rr) {
                        d = d.with_help(h);
                    }
                    self.diags.push(d);
                    Type::Unknown
                }
            },
            BinOp::Div => {
                if rl.is_numeric() && rr.is_numeric() {
                    Type::Float
                } else {
                    self.diags.push(Diagnostic::new(
                        format!("can't divide `{}` and `{}`", rl.display(), rr.display()),
                        span,
                    ));
                    Type::Unknown
                }
            }
            BinOp::FloorDiv | BinOp::Mod | BinOp::Pow => match (&rl, &rr) {
                (Type::Int, Type::Int) => Type::Int,
                (Type::Float, Type::Float)
                | (Type::Int, Type::Float)
                | (Type::Float, Type::Int) => Type::Float,
                _ => {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "can't apply `{}` to `{}` and `{}`",
                            bin_op_str(op),
                            rl.display(),
                            rr.display()
                        ),
                        span,
                    ));
                    Type::Unknown
                }
            },
            BinOp::BitOr | BinOp::BitXor | BinOp::BitAnd | BinOp::Shl | BinOp::Shr => {
                if rl == Type::Int && rr == Type::Int {
                    Type::Int
                } else if matches!(op, BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor)
                    && matches!((&rl, &rr), (Type::Set(_), Type::Set(_)))
                {
                    let (Type::Set(a), Type::Set(b)) = (&rl, &rr) else {
                        unreachable!()
                    };
                    if let Err((x, y)) = self.store.unify(a, b) {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "can't combine `set[{}]` and `set[{}]`",
                                self.store.deep_resolve(&x).display(),
                                self.store.deep_resolve(&y).display()
                            ),
                            span,
                        ));
                    }
                    Type::Set(Box::new(self.store.deep_resolve(a)))
                } else {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "bitwise `{}` requires `int` operands, got `{}` and `{}`",
                            bin_op_str(op),
                            rl.display(),
                            rr.display()
                        ),
                        span,
                    ));
                    Type::Unknown
                }
            }
        }
    }

    fn check_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let errors_before = self.diags.len();
        let ty = self.check_call_kind(call_id, callee, args, span);
        if let [CallArg { value, .. }] = args {
            if matches!(value.kind, ExprKind::Generator { .. }) {
                let reads_items = match self.typed.call_info.get(&call_id).map(|c| &c.kind) {
                    Some(CallKind::Builtin(f)) => matches!(
                        f.as_str(),
                        "sum" | "min" | "max" | "sorted" | "list" | "set" | "any" | "all"
                    ),
                    Some(CallKind::BuiltinMethod { method }) => {
                        matches!(method.as_str(), "join" | "extend")
                    }
                    _ => false,
                };
                if !reads_items && self.diags.len() == errors_before {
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

    fn check_call_kind(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        span: Span,
    ) -> Type {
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
            match rr {
                Type::Class(cn) | Type::GenericClass(cn, _)
                    if self.is_callable_field(&cn, name) =>
                {
                    let ct = self.check_expr(callee, None, false);
                    let rc = self.store.deep_resolve(&ct);
                    return self.check_callable_value_call(call_id, callee, rc, args, span);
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
                    if let Some(pname) = self.cur_type_param_bounds.get(&tp).cloned() {
                        return self.check_protocol_method_call(call_id, &pname, name, args, span);
                    }
                    self.diags.push(Diagnostic::new(
                        format!("`{}` has no method `{}`", tp, name),
                        callee.span,
                    ));
                    return Type::Unknown;
                }
                Type::List(_) | Type::Set(_) | Type::Str | Type::Dict(_, _) => {
                    return self.check_builtin_method_call(call_id, &rr, name, args, span);
                }
                Type::File => {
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
                Type::Float | Type::Int => {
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
                    if let ExprKind::Name(n) = &value.kind {
                        d = d.with_help(format!(
                            "`{}` might be None; check `if {} is not None:` first",
                            n, n
                        ));
                    }
                    self.diags.push(d);
                    return Type::Unknown;
                }
                other => {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` has no method `{}`", other.display(), name),
                        callee.span,
                    ));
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
            let _ = self.check_expr(&args[0].value, None, false);
            let cls_name = match &args[1].value.kind {
                ExprKind::Name(n) => Some(n.clone()),
                _ => None,
            };
            match cls_name {
                Some(cn)
                    if self.typed.classes.contains_key(&cn)
                        || self.typed.enums.contains_key(&cn)
                        || self.typed.protocols.contains_key(&cn) =>
                {
                    self.typed.call_info.insert(
                        call_id,
                        CallInfo {
                            kind: CallKind::IsInstance { target_class: cn },
                            arg_map: vec![Some(0)],
                        },
                    );
                }
                Some(cn) => {
                    self.diags.push(Diagnostic::new(
                        format!("unknown class or protocol `{}`", cn),
                        args[1].span,
                    ));
                }
                None => {
                    self.diags.push(Diagnostic::new(
                        "`isinstance` second argument must be a class or protocol name",
                        args[1].span,
                    ));
                }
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
            let ft = self.check_expr(&args[0].value, Some(&hint), false);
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
        if name == "filter" {
            if args.len() != 2 {
                self.diags.push(Diagnostic::new(
                    "`filter` expects 2 arguments: `filter(pred, iterable)`",
                    span,
                ));
                return Type::Unknown;
            }
            let iter_ty = self.check_expr(&args[1].value, None, false);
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
            let ft = self.check_expr(&args[0].value, Some(&hint), false);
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
        if BUILTIN_NAMES.contains(&name.as_str()) {
            return self.check_builtin_call(call_id, name, args, span);
        }

        let mut cands: Vec<&str> = Vec::new();
        cands.extend(BUILTIN_NAMES.iter().copied());
        cands.extend(self.typed.func_sigs.keys().map(|s| s.as_str()).filter(|k| !k.contains("::")));
        cands.extend(self.typed.classes.keys().map(|s| s.as_str()));
        let mut d = Diagnostic::new(
            format!("unknown function `{}`", unmangle_display(name)),
            callee.span,
        );
        if let Some(s) = find_similar(name, cands) {
            d = d.with_help(format!("did you mean `{}`?", s));
        } else {
            d = d.with_help(format!("supported builtins: {}", BUILTIN_NAMES.join(", ")));
        }
        self.diags.push(d);
        Type::Unknown
    }

    fn match_args(
        &mut self,
        fn_name: &str,
        params: &[ParamInfo],
        args: &[CallArg],
        span: Span,
    ) -> Vec<Option<usize>> {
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
                    self.diags.push(Diagnostic::new(
                        format!("`{}` has no parameter named `{}`", fn_name, kw),
                        arg.span,
                    ));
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

        let given: Vec<(&Type, &Expr)> = params
            .iter()
            .zip(&map)
            .filter_map(|(p, ai)| Some((&p.ty, &args[(*ai)?].value)))
            .collect();
        // In `put(B(), xs)` with a `list[A]`, `T` has to come from `xs`. So if the arguments
        // don't fit in the order of the parameters, try plain `T` values last.
        let is_open = |t: &Type| matches!(self.store.deep_resolve(t), Type::Var(_));
        let (plain, mut last): (Vec<_>, Vec<_>) =
            given.iter().copied().partition(|(t, _)| !is_open(t));
        let start = (!plain.is_empty() && !last.is_empty()).then(|| self.clone());
        let errors = self.diags.len();
        self.check_args(&given);
        if let Some(start) = start.filter(|_| self.diags.len() > errors) {
            let mut reordered = plain;
            reordered.append(&mut last);
            let first_try = std::mem::replace(self, start);
            self.check_args(&reordered);
            if self.diags.len() > errors {
                *self = first_try;
            }
        }

        map
    }

    fn check_args(&mut self, given: &[(&Type, &Expr)]) {
        for (want, arg) in given {
            let got = self.check_expr(arg, Some(want), false);
            self.check_assign_compat(want, &got, arg, None);
            self.typed.arg_types.insert(arg.id, (*want).clone());
        }
    }

    fn check_math_call(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let expected_arity = if name == "pow" { 2 } else { 1 };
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
        if args.len() != expected_arity {
            self.diags.push(Diagnostic::new(
                format!(
                    "`math.{}` expects {} argument(s), got {}",
                    name,
                    expected_arity,
                    args.len()
                ),
                span,
            ));
        }
        for a in args {
            let t = self.check_expr(&a.value, Some(&Type::Float), false);
            let rt = self.store.deep_resolve(&t);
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

    fn check_class_constructor(
        &mut self,
        call_id: NodeId,
        ci: &ClassInfo,
        explicit_targs: Option<Vec<Type>>,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let name = &ci.name;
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

    fn check_enum_unit_variant(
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

    fn check_enum_variant_call(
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

    fn check_enum_method_call(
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

    fn check_pattern(
        &mut self,
        pat: &Pattern,
        expected: &Type,
        binds: &mut Vec<(String, Type, Span)>,
        seen: &mut HashSet<String>,
    ) {
        let exp = self.store.deep_resolve(expected);
        self.record_type(pat.id, exp.clone());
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

    fn pattern_is_irrefutable(&self, pat: &Pattern, ty: &Type) -> bool {
        match &pat.kind {
            PatternKind::Wildcard | PatternKind::Bind(_) => true,
            PatternKind::Or(alts) => alts.iter().any(|a| self.pattern_is_irrefutable(a, ty)),
            PatternKind::Tuple(elts) => match ty {
                Type::Tuple(tys) if tys.len() == elts.len() => elts
                    .iter()
                    .zip(tys.iter())
                    .all(|(p, t)| self.pattern_is_irrefutable(p, t)),
                _ => false,
            },
            PatternKind::Class { class_name, args } => {
                let matches_exact = match ty {
                    Type::Class(cn) => cn == class_name && !self.typed.dyn_classes.contains(cn),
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

    fn collect_covered_variants(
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

    fn check_match_exhaustive(&mut self, subj_ty: &Type, arms: &[MatchArm], span: Span) {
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
                let has_some = if let Type::Enum(en, targs) = inner.as_ref() {
                    let mut covered = HashSet::new();
                    for p in &unguarded {
                        self.collect_covered_variants(p, en, targs, &mut covered);
                    }
                    self.typed
                        .enums
                        .get(en)
                        .map(|ei| ei.variants.iter().all(|v| covered.contains(&v.name)))
                        .unwrap_or(false)
                } else {
                    false
                };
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

    fn check_file_method_call(
        &mut self,
        call_id: NodeId,
        method: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        for a in args {
            self.check_expr(&a.value, None, false);
        }
        let ret = match method {
            "read" | "readline" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new(
                        format!("`{}` takes no arguments", method),
                        span,
                    ));
                }
                Type::Str
            }
            "readlines" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new("`readlines` takes no arguments", span));
                }
                Type::List(Box::new(Type::Str))
            }
            "write" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`write` expects 1 `str` argument", span));
                } else {
                    let t = self.typed.node_types.get(&args[0].value.id).cloned().unwrap_or(Type::Unknown);
                    if t != Type::Str && t != Type::Unknown {
                        self.diags.push(Diagnostic::new(
                            format!("`write` expects `str`, not `{}`", t.display()),
                            args[0].span,
                        ));
                    }
                }
                Type::Int
            }
            "close" => {
                if !args.is_empty() {
                    self.diags.push(Diagnostic::new("`close` takes no arguments", span));
                }
                Type::None
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`File` has no method `{}`", other), span)
                        .with_help(format!("supported File methods: {}", FILE_METHODS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::FileMethod(method.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }

    /// Type-check positional arguments of a module function against `params`.
    fn check_module_args(&mut self, func: &str, args: &[CallArg], params: &[Type]) {
        for (i, a) in args.iter().enumerate() {
            if a.name.is_some() {
                self.diags.push(Diagnostic::new(
                    format!("`{}` doesn't take keyword arguments", func),
                    a.span,
                ));
            }
            let want = params.get(i);
            let got = self.check_expr(&a.value, want, false);
            let got = self.store.deep_resolve(&got);
            if let Some(want) = want {
                if got != Type::Unknown && self.store.unify(want, &got).is_err() {
                    self.diags.push(Diagnostic::new(
                        format!(
                            "`{}` expects `{}`, not `{}`",
                            func,
                            want.display(),
                            got.display()
                        ),
                        a.span,
                    ));
                }
            }
        }
    }

    fn check_os_call(
        &mut self,
        call_id: NodeId,
        func: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        // `os.getenv`'s default may be `str`, `None` or `str | None`.
        let has_default = func == "getenv" && args.len() == 2;
        let str_args = if has_default { &args[..1] } else { args };
        self.check_module_args(&format!("os.{}", func), str_args, &[Type::Str, Type::Str]);
        let ret = match func {
            "getenv" => {
                if args.len() == 1 {
                    Type::Optional(Box::new(Type::Str))
                } else if args.len() == 2 {
                    let opt_str = Type::Optional(Box::new(Type::Str));
                    let dt = self.check_expr(&args[1].value, None, false);
                    let dt = self.store.deep_resolve(&dt);
                    if dt == Type::None || dt == opt_str {
                        opt_str
                    } else {
                        if dt != Type::Str && dt != Type::Unknown {
                            self.diags.push(Diagnostic::new(
                                format!(
                                    "`os.getenv` default must be `str` or `None`, not `{}`",
                                    dt.display()
                                ),
                                args[1].span,
                            ));
                        }
                        Type::Str
                    }
                } else {
                    self.diags.push(Diagnostic::new("`os.getenv` expects 1 or 2 arguments", span));
                    Type::Optional(Box::new(Type::Str))
                }
            }
            "exists" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.exists` expects 1 argument", span));
                }
                Type::Bool
            }
            "read_text" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.read_text` expects 1 argument", span));
                }
                Type::Str
            }
            "write_text" => {
                if args.len() != 2 {
                    self.diags.push(Diagnostic::new("`os.write_text` expects 2 arguments", span));
                }
                Type::None
            }
            "remove" => {
                if args.len() != 1 {
                    self.diags.push(Diagnostic::new("`os.remove` expects 1 argument", span));
                }
                Type::None
            }
            "listdir" => {
                if args.len() > 1 {
                    self.diags.push(Diagnostic::new("`os.listdir` expects 0 or 1 argument", span));
                }
                Type::List(Box::new(Type::Str))
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`os` has no function `{}`", other), span)
                        .with_help(format!("supported os functions: {}", OS_FUNCTIONS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::OsFn(func.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }

    fn check_sys_call(
        &mut self,
        call_id: NodeId,
        func: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        self.check_module_args(&format!("sys.{}", func), args, &[Type::Int]);
        let ret = match func {
            "exit" => {
                if args.len() > 1 {
                    self.diags.push(Diagnostic::new("`sys.exit` expects 0 or 1 argument", span));
                }
                Type::None
            }
            other => {
                self.diags.push(
                    Diagnostic::new(format!("`sys` has no function `{}`", other), span)
                        .with_help(format!("supported sys functions: {}", SYS_FUNCTIONS.join(", "))),
                );
                return Type::Unknown;
            }
        };
        self.typed.call_info.insert(
            call_id,
            CallInfo {
                kind: CallKind::SysFn(func.to_string()),
                arg_map: (0..args.len()).map(Some).collect(),
            },
        );
        ret
    }

    /// Does the class have a field `name` holding a function (and no method of that name)?
    fn is_callable_field(&self, class_name: &str, name: &str) -> bool {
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

    fn check_callable_value_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        callee_ty: Type,
        args: &[CallArg],
        span: Span,
    ) -> Type {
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

    fn expr_to_type(&mut self, expr: &Expr) -> Type {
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

    fn check_protocol_method_call(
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

    fn check_class_method_call(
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
                })
                .collect()
        };
        let inst_ret = if subst.is_empty() {
            sig.ret.clone()
        } else {
            subst_type_params(&sig.ret, &subst)
        };
        let arg_map = self.match_args(method, &inst_params, args, span);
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

    /// Checks an argument that is stored in or looked up in a container of `want` items.
    fn check_item_arg(&mut self, arg: &CallArg, want: &Type) {
        let got = self.check_stored(&arg.value, Some(want));
        self.check_assign_compat(want, &got, &arg.value, None);
    }

    /// `"{} is {}".format(a, b)`
    fn check_format_call(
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
                    let is_number = tys[*i].is_numeric() || tys[*i] == Type::Unknown;
                    if !is_valid_format_spec(spec) {
                        self.diags
                            .push(Diagnostic::new(format!("unsupported format spec `{}`", spec), span));
                    } else if spec.starts_with('.') && !is_number {
                        self.diags.push(Diagnostic::new(
                            format!(
                                "format spec `{}` requires a number, not `{}`",
                                spec,
                                tys[*i].display()
                            ),
                            args[*i].value.span,
                        ));
                    }
                }
                self.typed.formats.insert(call_id, parts);
            }
        }
        Type::Str
    }

    fn check_builtin_method_call(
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
            Type::Dict(_, _) => ("dict", DICT_METHODS),
            _ => ("set", SET_METHODS),
        };
        if !known.contains(&method) {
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
            ("list", "append" | "remove" | "extend" | "index") => (&[""], 1),
            ("list", "insert") => (&["", ""], 2),
            ("list", "pop") => (&[""], 0),
            ("list", "sort") => (&["*reverse"], 0),
            ("str", "join" | "startswith" | "endswith" | "find" | "count") => (&[""], 1),
            ("str", "replace") => (&["", ""], 2),
            ("str", "split") => (&["sep"], 0),
            ("dict", "get") => (&["", ""], 1),
            ("dict", "pop") => (&[""], 1),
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
                "append" | "remove" | "index" => {
                    if ok {
                        self.check_item_arg(&args[0], elem);
                    }
                    if method == "index" {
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
                "extend" => {
                    if ok {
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
                        self.check_typed_args("`sort` argument `reverse`", args, Type::Bool);
                        self.check_orderable("sort", elem, span);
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
    fn check_typed_args(&mut self, what: &str, args: &[CallArg], want: Type) {
        for a in args {
            let t = self.check_expr(&a.value, Some(&want), false);
            self.check_arg_type(what, a, &t, want.clone());
        }
    }

    /// The type of the items `ty` produces when looped over, or an error if it
    /// can't be looped over.
    fn iter_item(&mut self, ty: &Type, span: Span) -> Type {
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

    /// The part of `ty` that has no order (`<`), if any.
    fn unordered_part(&self, ty: &Type) -> Option<Type> {
        match ty {
            Type::List(t) | Type::Optional(t) => self.unordered_part(t),
            Type::Tuple(ts) => ts.iter().find_map(|t| self.unordered_part(t)),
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
            | Type::Mutex(_)
            | Type::Task(_)
            | Type::Exception
            | Type::Range
            | Type::None => Some(ty.clone()),
            _ => None,
        }
    }

    /// Can `==` compare these types? Not only equal ones: also two numbers, and a class
    /// with its base class.
    fn can_compare(&self, a: &Type, b: &Type) -> bool {
        a == b
            || a.is_numeric() && b.is_numeric()
            || matches!((a, b), (Type::Class(x), Type::Class(y))
                if self.typed.is_subtype(x, y) || self.typed.is_subtype(y, x))
    }

    /// Checks that two values of type `ty` can be compared with `<`, `<=`, `>` or `>=`.
    fn check_order_op(&mut self, op: CmpOp, ty: &Type, span: Span) {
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

    fn check_orderable(&mut self, what: &str, ty: &Type, span: Span) {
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

    fn check_arg_type(&mut self, what: &str, arg: &CallArg, ty: &Type, want: Type) {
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
    fn match_builtin_args(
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

    fn push_no_keyword(&mut self, name: &str, kw: &str, span: Span) {
        self.diags.push(Diagnostic::new(
            format!("`{}` has no keyword argument `{}`", name, kw),
            span,
        ));
    }

    fn check_builtin_call(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Type {
        let tys: Vec<Type> = args
            .iter()
            .map(|a| {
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
            "str" | "input" => Type::Str,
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
            if let Some(a) = args.iter().find(|a| a.name.is_some()) {
                self.push_no_keyword(name, a.name.as_deref().unwrap_or(""), a.span);
                return Type::Unknown;
            }
            return self.check_min_max(name, args, &tys, span);
        }

        let (params, required): (&[&str], usize) = match name {
            "len" | "abs" | "reversed" | "any" | "all" => (&[""], 1),
            "int" | "float" => (&[""], 1),
            "range" => (&["", "", ""], 1),
            "str" | "bool" | "input" | "list" | "set" => (&[""], 0),
            "sum" => (&["", "start"], 1),
            "sorted" => (&["", "*reverse"], 1),
            "enumerate" => (&["", "start"], 1),
            "zip" => (&["", ""], 2),
            "round" => (&["", "ndigits"], 1),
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
            ));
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
                    | Type::Dict(_, _)
                    | Type::DictKeys(_)
                    | Type::DictValues(_)
                    | Type::DictItems(_, _) => {}
                    _ => {
                        let mut d = Diagnostic::new(
                            format!("`{}` has no length", t.display()),
                            a.value.span,
                        );
                        if t.iter_item_type().is_some() {
                            d = d.with_help("wrap it in `list(...)` first");
                        }
                        self.diags.push(d);
                    }
                }
                Type::Int
            }
            "range" => {
                for (a, t) in args.iter().zip(&tys) {
                    self.check_arg_type("`range` argument", a, t, Type::Int);
                }
                Type::Range
            }
            "str" => Type::Str,
            "input" => Type::Str,
            "int" | "float" => {
                let (a, t) = first.unwrap();
                if !matches!(
                    t,
                    Type::Str | Type::Int | Type::Float | Type::Bool | Type::Unknown | Type::Var(_)
                ) {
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
                self.check_orderable("sorted", &item, a.value.span);
                if let Some((ra, rt)) = arg(1) {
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
            "open" => {
                let (a, t) = first.unwrap();
                self.check_arg_type("`open` path", a, &t, Type::Str);
                if let Some((ma, mt)) = arg(1) {
                    self.check_arg_type("`open` mode", ma, &mt, Type::Str);
                }
                Type::File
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
    fn tuple_as_items(&mut self, ts: &[Type], span: Span) -> Type {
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

    fn check_min_max(&mut self, name: &str, args: &[CallArg], tys: &[Type], span: Span) -> Type {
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
                self.check_orderable(name, &item, a.value.span);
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
                self.check_orderable(name, &best, args[0].value.span);
                self.store.deep_resolve(&best)
            }
        }
    }
}

fn is_condition_type(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Bool
            | Type::Int
            | Type::Float
            | Type::Str
            | Type::List(_)
            | Type::Set(_)
            | Type::Dict(_, _)
            | Type::Optional(_)
            | Type::None
            | Type::Unknown
            | Type::Var(_)
    )
}

fn collect_stmt_assigned_vars(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::Assign { target, .. } => collect_target_names(target, out),
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (_, b) in branches {
                for s in b {
                    collect_stmt_assigned_vars(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_stmt_assigned_vars(s, out);
                }
            }
        }
        StmtKind::While { body, .. } => collect_loop_assigned_vars(body, out),
        StmtKind::For { target, body, .. } => {
            collect_for_names(target, out);
            collect_loop_assigned_vars(body, out);
        }
        StmtKind::With { var, body, .. } => {
            out.extend(var.iter().map(|(n, _, _)| n.clone()));
            collect_loop_assigned_vars(body, out);
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            collect_loop_assigned_vars(body, out);
            for h in handlers {
                collect_loop_assigned_vars(&h.body, out);
            }
            for b in [else_body, finally_body].into_iter().flatten() {
                collect_loop_assigned_vars(b, out);
            }
        }
        StmtKind::Match { arms, .. } => {
            for a in arms {
                collect_loop_assigned_vars(&a.body, out);
            }
        }
        _ => {}
    }
}

fn collect_for_names(target: &ForTarget, out: &mut HashSet<String>) {
    match target {
        ForTarget::Name(n, _, _) => {
            out.insert(n.clone());
        }
        ForTarget::Tuple(items) => out.extend(items.iter().map(|(n, _, _)| n.clone())),
    }
}

fn collect_target_names(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                collect_target_names(e, out);
            }
        }
        _ => {}
    }
}

fn subst_type_params(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Param(name) => subst.get(name).cloned().unwrap_or_else(|| ty.clone()),
        Type::List(t) => Type::List(Box::new(subst_type_params(t, subst))),
        Type::Dict(k, v) => Type::Dict(
            Box::new(subst_type_params(k, subst)),
            Box::new(subst_type_params(v, subst)),
        ),
        Type::Tuple(ts) => Type::Tuple(ts.iter().map(|t| subst_type_params(t, subst)).collect()),
        Type::GenericClass(n, ts) => Type::GenericClass(
            n.clone(),
            ts.iter().map(|t| subst_type_params(t, subst)).collect(),
        ),
        Type::Enum(n, ts) => Type::Enum(
            n.clone(),
            ts.iter().map(|t| subst_type_params(t, subst)).collect(),
        ),
        Type::Fn(ps, r) => Type::Fn(
            ps.iter().map(|t| subst_type_params(t, subst)).collect(),
            Box::new(subst_type_params(r, subst)),
        ),
        Type::Optional(t) => Type::Optional(Box::new(subst_type_params(t, subst))),
        other => other.clone(),
    }
}

fn stmts_contain_await(stmts: &[Stmt]) -> bool {
    let mut found = false;
    walk_stmts(stmts, &mut |e| found |= matches!(e.kind, ExprKind::Await(_)));
    found
}

fn collect_free_vars_expr(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => collect_free_vars_expr(expr, out),
        ExprKind::Lambda { params, body } => {
            let mut inner = HashSet::new();
            collect_free_vars_expr(body, &mut inner);
            for p in params {
                inner.remove(&p.name);
            }
            out.extend(inner);
        }
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            collect_free_vars_expr(left, out);
            collect_free_vars_expr(right, out);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                collect_free_vars_expr(e, out);
            }
        }
        ExprKind::Compare { left, ops } => {
            collect_free_vars_expr(left, out);
            for (_, r) in ops {
                collect_free_vars_expr(r, out);
            }
        }
        ExprKind::Call { callee, args } => {
            collect_free_vars_expr(callee, out);
            for a in args {
                collect_free_vars_expr(&a.value, out);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            collect_free_vars_expr(value, out);
            if let Some(s) = start {
                collect_free_vars_expr(s, out);
            }
            if let Some(s) = stop {
                collect_free_vars_expr(s, out);
            }
            if let Some(s) = step {
                collect_free_vars_expr(s, out);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                collect_free_vars_expr(x, out);
            }
        }
        ExprKind::Dict(pairs) => {
            for (k, v) in pairs {
                collect_free_vars_expr(k, out);
                collect_free_vars_expr(v, out);
            }
        }
        ExprKind::ListComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::SetComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::DictComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::Generator {
            elt,
            target,
            iter,
            cond,
        } => {
            collect_free_vars_expr(iter, out);
            let mut inner = HashSet::new();
            collect_free_vars_expr(elt, &mut inner);
            if let Some(c) = cond {
                collect_free_vars_expr(c, &mut inner);
            }
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.remove(n);
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.remove(n);
                    }
                }
            }
            out.extend(inner);
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr: sub, .. } = p {
                    collect_free_vars_expr(sub, out);
                }
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None => {}
    }
}

/// Is an enum stored directly in a value of this type, with no list or dict between?
fn holds_enum(ty: &Type) -> bool {
    match ty {
        Type::Enum(_, _) => true,
        Type::Optional(t) => holds_enum(t),
        Type::Tuple(ts) => ts.iter().any(holds_enum),
        _ => false,
    }
}

fn body_always_exits(stmts: &[Stmt]) -> bool {
    let exits = |b: &Option<Vec<Stmt>>| b.as_ref().is_some_and(|b| body_always_exits(b));
    match stmts.last().map(|s| &s.kind) {
        Some(StmtKind::Return(_) | StmtKind::Raise(_) | StmtKind::Break | StmtKind::Continue) => {
            true
        }
        Some(StmtKind::If { branches, else_body }) => {
            exits(else_body) && branches.iter().all(|(_, b)| body_always_exits(b))
        }
        Some(StmtKind::Match { arms, .. }) => arms.iter().all(|a| body_always_exits(&a.body)),
        Some(StmtKind::With { body, .. }) => body_always_exits(body),
        Some(StmtKind::Try { body, handlers, else_body, finally_body }) => {
            let main = body_always_exits(body) || exits(else_body);
            exits(finally_body) || main && handlers.iter().all(|h| body_always_exits(&h.body))
        }
        _ => false,
    }
}

fn collect_loop_assigned_vars(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        collect_stmt_assigned_vars(s, out);
    }
}

fn optional_operand_help(left: &Expr, lt: &Type, right: &Expr, rt: &Type) -> Option<String> {
    if matches!(lt, Type::Optional(_)) {
        if let ExprKind::Name(n) = &left.kind {
            return Some(format!(
                "`{}` might be None; check `if {} is not None:` first",
                n, n
            ));
        }
    }
    if matches!(rt, Type::Optional(_)) {
        if let ExprKind::Name(n) = &right.kind {
            return Some(format!(
                "`{}` might be None; check `if {} is not None:` first",
                n, n
            ));
        }
    }
    None
}

fn const_int_expr(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Int(v) => Some(*v),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr: inner,
        } => {
            if let ExprKind::Int(v) = inner.kind {
                Some(-v)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Splits the text of `"...".format(args)` into plain text and arguments.
fn parse_format(template: &str, args: &[CallArg]) -> Result<Vec<FormatPart>, String> {
    let positional = args.iter().filter(|a| a.name.is_none()).count();
    let mut parts = Vec::new();
    let mut text = String::new();
    let (mut next_auto, mut numbered) = (0, false);
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if (c == '{' || c == '}') && chars.peek() == Some(&c) {
            chars.next();
            text.push(c);
            continue;
        }
        if c == '}' {
            return Err("single `}` in this format text (use `}}` for a literal brace)".into());
        }
        if c != '{' {
            text.push(c);
            continue;
        }
        let mut field = String::new();
        loop {
            match chars.next() {
                Some('}') => break,
                Some('{') => return Err("`{` inside `{}` isn't supported in `format`".into()),
                Some(c) => field.push(c),
                None => return Err("unclosed `{` in this format text".into()),
            }
        }
        let (name, spec) = field.split_once(':').unwrap_or((&field, ""));
        let index = if name.is_empty() {
            next_auto += 1;
            next_auto - 1
        } else if name.chars().all(|c| c.is_ascii_digit()) {
            numbered = true;
            name.parse().unwrap_or(usize::MAX)
        } else if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            args.iter()
                .position(|a| a.name.as_deref() == Some(name))
                .ok_or_else(|| format!("`format` got no argument named `{}`", name))?
        } else {
            return Err(format!("`{{{}}}` isn't supported in `format`; use an f-string", name));
        };
        if numbered && next_auto > 0 {
            return Err("can't mix `{}` and `{0}` in one format text".into());
        }
        let by_name = name.starts_with(|c: char| !c.is_ascii_digit());
        if !by_name && index >= positional {
            return Err(format!(
                "this format text needs argument number {}, but `format` got {}",
                index.saturating_add(1),
                positional
            ));
        }
        if !text.is_empty() {
            parts.push(FormatPart::Text(std::mem::take(&mut text)));
        }
        parts.push(FormatPart::Arg(index, spec.to_string()));
    }
    if !text.is_empty() {
        parts.push(FormatPart::Text(text));
    }
    Ok(parts)
}

fn is_valid_format_spec(spec: &str) -> bool {
    if spec.is_empty() {
        return true;
    }
    if let Some(rest) = spec.strip_prefix('.') {
        if let Some(digits) = rest.strip_suffix('f') {
            return !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
        }
        return false;
    }
    let first = spec.chars().next().unwrap();
    if matches!(first, '>' | '<' | '^') {
        let rest = &spec[1..];
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit());
    }
    false
}

fn aug_op_str(op: AugOp) -> &'static str {
    match op {
        AugOp::Add => "+=",
        AugOp::Sub => "-=",
        AugOp::Mul => "*=",
        AugOp::Div => "/=",
        AugOp::FloorDiv => "//=",
        AugOp::Mod => "%=",
    }
}

fn bin_op_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "or",
        BinOp::And => "and",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::BitAnd => "&",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
    }
}
