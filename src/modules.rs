use crate::ast::*;
use crate::constants;
use crate::diagnostics::{Diagnostic, SourceMap};
use crate::lexer::{lex, set_file};
use crate::{members, names};
use crate::parser::parse_with;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub fn load_project(
    main_src: &str,
    main_path: &str,
) -> Result<(Program, SourceMap), (Vec<Diagnostic>, SourceMap)> {
    let mut map = SourceMap::default();
    let main_file = map.add(main_path, main_src);
    let base_dir = Path::new(main_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let mut next_id = 0u32;
    let mut loaded: HashSet<String> = HashSet::new();
    let mut loading: HashSet<String> = HashSet::new();
    let mut merged_items: Vec<TopItem> = Vec::new();
    let mut diags: Vec<Diagnostic> = Vec::new();

    let mut main_tokens = match lex(main_src) {
        Ok(t) => t,
        Err(d) => return Err((vec![d.with_span_file(main_file)], map)),
    };
    set_file(&mut main_tokens, main_file);
    let main_prog = match parse_with(main_tokens, main_file, next_id) {
        Ok(p) => p,
        Err(d) => return Err((vec![d], map)),
    };
    next_id = main_prog.next_id;

    let mut main_aliases: HashMap<String, String> = HashMap::new(); // alias -> mod_prefix
    let mut main_from: HashMap<String, String> = HashMap::new(); // local_name -> mod_prefix__orig
    let mut kept_main_items: Vec<TopItem> = Vec::new();

    for item in split_package_imports(main_prog.items, &base_dir) {
        match item {
            TopItem::Import(imp) => match &imp {
                ImportStmt::Import {
                    module,
                    alias,
                    span,
                } => {
                    if matches!(module.as_str(), "math" | "typing" | "os" | "sys") {
                        kept_main_items.push(TopItem::Import(imp));
                    } else {
                        let prefix = module.replace('.', "__");
                        let local = alias.clone().unwrap_or_else(|| module.clone());
                        main_aliases.insert(local, prefix);
                        load_module(
                            module,
                            *span,
                            &base_dir,
                            &mut map,
                            &mut next_id,
                            &mut loaded,
                            &mut loading,
                            &mut merged_items,
                            &mut diags,
                        );
                    }
                }
                ImportStmt::FromImport {
                    module,
                    names,
                    span,
                } => {
                    if matches!(module.as_str(), "math" | "typing" | "os" | "sys") {
                        kept_main_items.push(TopItem::Import(imp));
                    } else {
                        let prefix = module.replace('.', "__");
                        for (orig, alias) in names {
                            let local = alias.clone().unwrap_or_else(|| orig.clone());
                            main_from.insert(local, format!("{}__{}", prefix, orig));
                        }
                        load_module(
                            module,
                            *span,
                            &base_dir,
                            &mut map,
                            &mut next_id,
                            &mut loaded,
                            &mut loading,
                            &mut merged_items,
                            &mut diags,
                        );
                    }
                }
            },
            TopItem::CrateDep { mut spec, span, name } => {
                resolve_crate_spec_path(&mut spec, &base_dir);
                kept_main_items.push(TopItem::CrateDep { name, spec, span });
            }
            TopItem::RustUse { path, alias, span } => {
                kept_main_items.push(TopItem::RustUse { path, alias, span });
            }
            TopItem::ExternFunc(ef) => {
                kept_main_items.push(TopItem::ExternFunc(ef));
            }
            other => kept_main_items.push(other),
        }
    }

    if !diags.is_empty() {
        return Err((diags, map));
    }

    let is_class = |full: &str| {
        merged_items.iter().any(|i| match i {
            TopItem::Class(c) => c.name == full,
            TopItem::Enum(e) => e.name == full,
            _ => false,
        })
    };
    let separated = names::separate_imported(&mut kept_main_items, &mut main_from, &is_class)
        .and_then(|()| names::separate_imported(&mut kept_main_items, &mut main_aliases, &|_| false));
    if let Err(diags) = separated {
        return Err((diags, map));
    }
    rewrite_items(
        &mut kept_main_items,
        &HashMap::new(),
        &main_from,
        &main_aliases,
    );
    merged_items.extend(kept_main_items);

    let mut program = Program { items: merged_items, next_id };
    match members::resolve(&mut program) {
        Ok(()) => Ok((program, map)),
        Err(diags) => Err((diags, map)),
    }
}

trait DiagFileExt {
    fn with_span_file(self, file: u32) -> Self;
}

impl DiagFileExt for Diagnostic {
    fn with_span_file(mut self, file: u32) -> Self {
        self.span.file = file;
        self
    }
}

fn resolve_crate_spec_path(spec: &mut CrateSpec, dir: &Path) {
    if let CrateSpec::Path(p) = spec {
        let pb = Path::new(p.as_str());
        if pb.is_relative() {
            *p = dir.join(pb).to_string_lossy().to_string();
        }
    }
}

fn module_to_path(base_dir: &Path, module: &str) -> PathBuf {
    let mut p = base_dir.to_path_buf();
    for seg in module.split('.') {
        p.push(seg);
    }
    p.set_extension("rat");
    p
}

/// Turns `from pkg import util` into `import pkg.util as util` if `pkg` is a folder.
fn split_package_imports(items: Vec<TopItem>, base_dir: &Path) -> Vec<TopItem> {
    let mut out = Vec::new();
    for item in items {
        let TopItem::Import(ImportStmt::FromImport { module, names, span }) = item else {
            out.push(item);
            continue;
        };
        let is_std = matches!(module.as_str(), "math" | "typing" | "os" | "sys");
        let is_folder = !is_std && !module_to_path(base_dir, &module).exists();
        let (files, names): (Vec<_>, Vec<_>) = names.into_iter().partition(|(name, _)| {
            is_folder && module_to_path(base_dir, &format!("{}.{}", module, name)).exists()
        });
        let has_files = !files.is_empty();
        for (name, alias) in files {
            out.push(TopItem::Import(ImportStmt::Import {
                module: format!("{}.{}", module, name),
                alias: Some(alias.unwrap_or(name)),
                span,
            }));
        }
        if !names.is_empty() || !has_files {
            out.push(TopItem::Import(ImportStmt::FromImport { module, names, span }));
        }
    }
    out
}

/// Splits `util.f`, or `pkg.util.f` after `import pkg.util`, into the module's prefix and `f`.
fn split_module<'n>(
    name: &'n str,
    aliases: &HashMap<String, String>,
) -> Option<(String, &'n str)> {
    name.rmatch_indices('.')
        .find_map(|(i, _)| Some((aliases.get(&name[..i])?.clone(), &name[i + 1..])))
}

#[allow(clippy::too_many_arguments)]
fn load_module(
    module: &str,
    imp_span: crate::diagnostics::Span,
    base_dir: &Path,
    map: &mut SourceMap,
    next_id: &mut u32,
    loaded: &mut HashSet<String>,
    loading: &mut HashSet<String>,
    merged_items: &mut Vec<TopItem>,
    diags: &mut Vec<Diagnostic>,
) {
    if loaded.contains(module) {
        return;
    }
    if loading.contains(module) {
        diags.push(Diagnostic::new(
            format!("circular import involving `{}`", module),
            imp_span,
        ));
        return;
    }
    let path = module_to_path(base_dir, module);
    let src = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => {
            diags.push(Diagnostic::new(
                format!(
                    "module `{}` not found (looked for `{}`)",
                    module,
                    path.display()
                ),
                imp_span,
            ));
            return;
        }
    };

    loading.insert(module.to_string());
    let file_id = map.add(path.display().to_string(), &src);
    let mut tokens = match lex(&src) {
        Ok(t) => t,
        Err(d) => {
            diags.push(d.with_span_file(file_id));
            loading.remove(module);
            return;
        }
    };
    set_file(&mut tokens, file_id);
    let prog = match parse_with(tokens, file_id, *next_id) {
        Ok(p) => p,
        Err(d) => {
            diags.push(d);
            loading.remove(module);
            return;
        }
    };
    *next_id = prog.next_id;

    let prefix = module.replace('.', "__");
    let mut mod_aliases: HashMap<String, String> = HashMap::new();
    let mut mod_from: HashMap<String, String> = HashMap::new();
    let mut own_items: Vec<TopItem> = Vec::new();
    let mut own_names: HashMap<String, String> = HashMap::new();

    for item in split_package_imports(prog.items, base_dir) {
        match item {
            TopItem::Import(imp) => match &imp {
                ImportStmt::Import {
                    module: sub,
                    alias,
                    span,
                } => {
                    if matches!(sub.as_str(), "math" | "typing" | "os" | "sys") {
                        own_items.push(TopItem::Import(imp));
                    } else {
                        let sprefix = sub.replace('.', "__");
                        let local = alias.clone().unwrap_or_else(|| sub.clone());
                        mod_aliases.insert(local, sprefix);
                        load_module(
                            sub,
                            *span,
                            base_dir,
                            map,
                            next_id,
                            loaded,
                            loading,
                            merged_items,
                            diags,
                        );
                    }
                }
                ImportStmt::FromImport {
                    module: sub,
                    names,
                    span,
                } => {
                    if matches!(sub.as_str(), "math" | "typing" | "os" | "sys") {
                        own_items.push(TopItem::Import(imp));
                    } else {
                        let sprefix = sub.replace('.', "__");
                        for (orig, alias) in names {
                            let local = alias.clone().unwrap_or_else(|| orig.clone());
                            mod_from.insert(local, format!("{}__{}", sprefix, orig));
                        }
                        load_module(
                            sub,
                            *span,
                            base_dir,
                            map,
                            next_id,
                            loaded,
                            loading,
                            merged_items,
                            diags,
                        );
                    }
                }
            },
            TopItem::Func(f) => {
                own_names.insert(f.name.clone(), format!("{}__{}", prefix, f.name));
                own_items.push(TopItem::Func(f));
            }
            TopItem::ExternFunc(mut ef) => {
                if ef.rust_target.is_none() {
                    ef.rust_target = Some(ef.name.clone());
                }
                own_names.insert(ef.name.clone(), format!("{}__{}", prefix, ef.name));
                own_items.push(TopItem::ExternFunc(ef));
            }
            TopItem::CrateDep {
                name,
                mut spec,
                span,
            } => {
                let mod_dir = path.parent().unwrap_or(base_dir);
                resolve_crate_spec_path(&mut spec, mod_dir);
                merged_items.push(TopItem::CrateDep { name, spec, span });
            }
            TopItem::RustUse { path, alias, span } => {
                merged_items.push(TopItem::RustUse { path, alias, span });
            }
            TopItem::Class(c) => {
                own_names.insert(c.name.clone(), format!("{}__{}", prefix, c.name));
                own_items.push(TopItem::Class(c));
            }
            TopItem::Enum(e) => {
                own_names.insert(e.name.clone(), format!("{}__{}", prefix, e.name));
                own_items.push(TopItem::Enum(e));
            }
            // An imported file isn't the main program.
            TopItem::Stmt(Stmt { kind: StmtKind::If { branches, else_body: None }, .. })
                if branches.len() == 1 && is_name_main_guard(&branches[0].0) => {}
            // `constants::check_modules` reports anything but constants.
            TopItem::Stmt(s) => {
                constants::assigned_names(&s, &mut |n| {
                    own_names.insert(n.to_string(), format!("{}__{}", prefix, n));
                });
                own_items.push(TopItem::Stmt(s));
            }
        }
    }

    // A variable that only functions set, after `global x`.
    let methods = own_items.iter().flat_map(|i| match i {
        TopItem::Func(f) => std::slice::from_ref(f),
        TopItem::Class(c) => &c.methods,
        TopItem::Enum(e) => &e.methods,
        _ => &[],
    });
    for (n, _) in methods.flat_map(|f| global_names(&f.body)) {
        own_names.entry(n.clone()).or_insert_with(|| format!("{}__{}", prefix, n));
    }

    // Rename top-level definitions and internal references inside the module.
    for item in &mut own_items {
        match item {
            TopItem::Func(f) => {
                if let Some(mangled) = own_names.get(&f.name) {
                    f.name = mangled.clone();
                }
            }
            TopItem::ExternFunc(ef) => {
                if let Some(mangled) = own_names.get(&ef.name) {
                    ef.name = mangled.clone();
                }
            }
            TopItem::Class(c) => {
                if let Some(mangled) = own_names.get(&c.name) {
                    c.name = mangled.clone();
                }
            }
            TopItem::Enum(e) => {
                if let Some(mangled) = own_names.get(&e.name) {
                    e.name = mangled.clone();
                }
            }
            TopItem::Stmt(Stmt { kind: StmtKind::Assign { target, .. }, .. }) => {
                if let ExprKind::Name(n) = &mut target.kind {
                    if let Some(mangled) = own_names.get(n) {
                        *n = mangled.clone();
                    }
                }
            }
            _ => {}
        }
    }
    rewrite_items(&mut own_items, &own_names, &mod_from, &mod_aliases);
    merged_items.extend(own_items);

    loading.remove(module);
    loaded.insert(module.to_string());
}

fn rewrite_type_name(
    name: &str,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) -> String {
    if let Some((prefix, rest)) = split_module(name, aliases) {
        return format!("{}__{}", prefix, rest.replace('.', "__"));
    }
    if let Some(m) = from.get(name) {
        return m.clone();
    }
    if let Some(m) = own.get(name) {
        return m.clone();
    }
    name.to_string()
}

fn rewrite_type_ann(
    ann: &mut TypeAnn,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut ann.kind {
        TypeAnnKind::Named(n) => {
            *n = rewrite_type_name(n, own, from, aliases);
        }
        TypeAnnKind::Generic(n, args) => {
            *n = rewrite_type_name(n, own, from, aliases);
            for a in args {
                rewrite_type_ann(a, own, from, aliases);
            }
        }
        TypeAnnKind::Union(ms) | TypeAnnKind::ParamList(ms) => {
            for m in ms {
                rewrite_type_ann(m, own, from, aliases);
            }
        }
        TypeAnnKind::None => {}
    }
}

/// Gives `own` names to what they stand for, in types, patterns and code.
pub fn rewrite_items(
    items: &mut [TopItem],
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    for item in items {
        match item {
            TopItem::Func(f) => rewrite_fn(f, &HashSet::new(), own, from, aliases),
            TopItem::Class(c) => {
                let mut cls_tps = HashSet::new();
                for tp in &mut c.type_params {
                    cls_tps.insert(tp.name.clone());
                    if let Some((b, _)) = &mut tp.bound {
                        *b = rewrite_type_name(b, own, from, aliases);
                    }
                }
                if let Some((bname, _)) = &mut c.base {
                    *bname = rewrite_type_name(bname, own, from, aliases);
                }
                for f in &mut c.fields {
                    rewrite_type_ann(&mut f.ann, own, from, aliases);
                    if let Some(d) = &mut f.default {
                        rewrite_expr(d, &HashSet::new(), own, from, aliases);
                    }
                }
                for m in &mut c.methods {
                    rewrite_fn(m, &cls_tps, own, from, aliases);
                }
            }
            TopItem::Enum(e) => {
                let mut enum_tps = HashSet::new();
                for tp in &mut e.type_params {
                    enum_tps.insert(tp.name.clone());
                    if let Some((b, _)) = &mut tp.bound {
                        *b = rewrite_type_name(b, own, from, aliases);
                    }
                }
                for v in &mut e.variants {
                    for (_, ann, _) in &mut v.fields {
                        rewrite_type_ann(ann, own, from, aliases);
                    }
                }
                for m in &mut e.methods {
                    rewrite_fn(m, &enum_tps, own, from, aliases);
                }
            }
            TopItem::Stmt(s) => rewrite_stmt(s, &HashSet::new(), own, from, aliases),
            TopItem::ExternFunc(ef) => {
                for p in &mut ef.params {
                    if let Some(a) = &mut p.ann {
                        rewrite_type_ann(a, own, from, aliases);
                    }
                }
                if let Some(r) = &mut ef.ret_ann {
                    rewrite_type_ann(r, own, from, aliases);
                }
            }
            TopItem::Import(_) | TopItem::CrateDep { .. } | TopItem::RustUse { .. } => {}
        }
    }
}

pub fn rewrite_fn(
    f: &mut FnDef,
    outer_tps: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    let _ = outer_tps;
    for tp in &mut f.type_params {
        if let Some((b, _)) = &mut tp.bound {
            *b = rewrite_type_name(b, own, from, aliases);
        }
    }
    let mut shadowed: HashSet<String> = HashSet::new();
    for p in &mut f.params {
        shadowed.insert(p.name.clone());
        if let Some(a) = &mut p.ann {
            rewrite_type_ann(a, own, from, aliases);
        }
        if let Some(d) = &mut p.default {
            rewrite_expr(d, &HashSet::new(), own, from, aliases);
        }
    }
    if let Some(r) = &mut f.ret_ann {
        rewrite_type_ann(r, own, from, aliases);
    }
    for s in &f.body {
        collect_assigned_names_stmt(s, &mut shadowed);
    }
    let globals = global_names(&f.body);
    for (n, _) in &globals {
        shadowed.remove(n);
    }
    let renamed: HashMap<String, String> = globals
        .iter()
        .filter_map(|(n, _)| Some((n.clone(), own.get(n)?.clone())))
        .collect();
    if !renamed.is_empty() {
        rename_vars(&mut f.body, &renamed);
    }
    let mut known = shadowed.clone();
    known.extend(renamed.into_values());
    known.extend(globals.into_iter().map(|(n, _)| n));
    for s in &f.body {
        crate::constants::assigned_names(s, &mut |n| {
            known.insert(n.to_string());
        });
    }
    for s in &mut f.body {
        rewrite_stmt(s, &shadowed, own, from, aliases);
    }
    // `module.x = 1` sets a variable of that module, not one of this function.
    let mut assigned = HashSet::new();
    for s in &f.body {
        crate::constants::assigned_names(s, &mut |n| {
            assigned.insert(n.to_string());
        });
    }
    let mut outside: Vec<String> = assigned.difference(&known).cloned().collect();
    if !outside.is_empty() {
        outside.sort();
        let names = outside.into_iter().map(|n| (n, f.span)).collect();
        // It makes no code, so nothing looks for its id.
        let id = NodeId(u32::MAX - 2);
        f.body.insert(0, Stmt { id, kind: StmtKind::Global(names), span: f.span });
    }
}

fn collect_assigned_names_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::Assign { target, .. } => collect_target_names(target, out),
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (_, b) in branches {
                for st in b {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::While { body, .. } => {
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        StmtKind::For { target, body, .. } => {
            match target {
                ForTarget::Name(n, _, _) => {
                    out.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        out.insert(n.clone());
                    }
                }
            }
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
            for h in handlers {
                if let Some((n, _, _)) = &h.name {
                    out.insert(n.clone());
                }
                for st in &h.body {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(fb) = finally_body {
                for st in fb {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                collect_pattern_binds(&arm.pattern, out);
                for st in &arm.body {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::With { var, body, .. } => {
            if let Some((n, _, _)) = var {
                out.insert(n.clone());
            }
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        _ => {}
    }
}

fn collect_target_names(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for x in elts {
                collect_target_names(x, out);
            }
        }
        _ => {}
    }
}

fn rewrite_stmt(
    s: &mut Stmt,
    shadowed: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut s.kind {
        StmtKind::Assign { target, ann, value } => {
            if let Some(a) = ann {
                rewrite_type_ann(a, own, from, aliases);
            }
            rewrite_expr(value, shadowed, own, from, aliases);
            if !matches!(target.kind, ExprKind::Name(_) | ExprKind::Tuple(_)) {
                rewrite_expr(target, shadowed, own, from, aliases);
            }
        }
        StmtKind::AugAssign { target, value, .. } => {
            rewrite_expr(target, shadowed, own, from, aliases);
            rewrite_expr(value, shadowed, own, from, aliases);
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => {
            rewrite_expr(e, shadowed, own, from, aliases);
        }
        StmtKind::Raise(e, cause) => {
            for e in e.iter_mut().chain(cause) {
                match &mut e.kind {
                    ExprKind::Name(n) => {
                        *n = rewrite_type_name(n, own, from, aliases);
                    }
                    ExprKind::Call { callee, args } => {
                        if let ExprKind::Name(n) = &mut callee.kind {
                            *n = rewrite_type_name(n, own, from, aliases);
                        } else {
                            rewrite_expr(callee, shadowed, own, from, aliases);
                        }
                        for a in args {
                            rewrite_expr(&mut a.value, shadowed, own, from, aliases);
                        }
                    }
                    _ => rewrite_expr(e, shadowed, own, from, aliases),
                }
            }
        }
        StmtKind::Assert { cond, msg } => {
            rewrite_expr(cond, shadowed, own, from, aliases);
            if let Some(m) = msg {
                rewrite_expr(m, shadowed, own, from, aliases);
            }
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                rewrite_expr(t, shadowed, own, from, aliases);
            }
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (c, b) in branches {
                rewrite_expr(c, shadowed, own, from, aliases);
                for st in b {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
        }
        StmtKind::While { cond, body } => {
            rewrite_expr(cond, shadowed, own, from, aliases);
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            rewrite_expr(ctx_expr, shadowed, own, from, aliases);
            let mut inner = shadowed.clone();
            if let Some((n, _, _)) = var {
                inner.insert(n.clone());
            }
            for st in body {
                rewrite_stmt(st, &inner, own, from, aliases);
            }
        }
        StmtKind::Match { subject, arms } => {
            rewrite_expr(subject, shadowed, own, from, aliases);
            for arm in arms {
                rewrite_pattern(&mut arm.pattern, own, from, aliases);
                let mut arm_shadowed = shadowed.clone();
                collect_pattern_binds(&arm.pattern, &mut arm_shadowed);
                if let Some(g) = &mut arm.guard {
                    rewrite_expr(g, &arm_shadowed, own, from, aliases);
                }
                for st in &mut arm.body {
                    rewrite_stmt(st, &arm_shadowed, own, from, aliases);
                }
            }
        }
        StmtKind::For { iter, body, .. } => {
            rewrite_expr(iter, shadowed, own, from, aliases);
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
            for h in handlers {
                for (tname, _) in &mut h.types {
                    *tname = rewrite_type_name(tname, own, from, aliases);
                }
                for st in &mut h.body {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(fb) = finally_body {
                for st in fb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
        }
        _ => {}
    }
}

fn collect_pattern_binds(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                collect_pattern_binds(p, out);
            }
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            for (_, p) in args {
                collect_pattern_binds(p, out);
            }
        }
        _ => {}
    }
}

fn rewrite_pattern(
    pat: &mut Pattern,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut pat.kind {
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        PatternKind::Variant {
            enum_path, args, ..
        } => {
            *enum_path = rewrite_type_name(enum_path, own, from, aliases);
            for (_, p) in args {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        PatternKind::Class { class_name, args } => {
            *class_name = rewrite_type_name(class_name, own, from, aliases);
            for (_, p) in args {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        _ => {}
    }
}

fn rewrite_expr(
    e: &mut Expr,
    shadowed: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    // Collapse `alias.Name` (and `a.b.Name`) into `prefix__Name`,
    // while keeping `alias.Enum.Variant` as `Attr(Name("prefix__Enum"), "Variant")`.
    if let ExprKind::Attr { .. } = &e.kind {
        if let Some(dotted) = extract_dotted_attr(e) {
            let root = dotted.split('.').next().unwrap_or_default();
            if let Some((prefix, rest)) = split_module(&dotted, aliases) {
                if !rest.contains('.') && !shadowed.contains(root) {
                    e.kind = ExprKind::Name(format!("{}__{}", prefix, rest));
                    return;
                }
            }
        }
    }

    match &mut e.kind {
        ExprKind::Name(n) => {
            if !shadowed.contains(n.as_str()) {
                if let Some(m) = from.get(n.as_str()) {
                    *n = m.clone();
                } else if let Some(m) = own.get(n.as_str()) {
                    *n = m.clone();
                }
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => {
            rewrite_expr(expr, shadowed, own, from, aliases);
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = shadowed.clone();
            for p in params {
                inner.insert(p.name.clone());
                if let Some(a) = &mut p.ann {
                    rewrite_type_ann(a, own, from, aliases);
                }
            }
            rewrite_expr(body, &inner, own, from, aliases);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Index { value: left, index: right } => {
            rewrite_expr(left, shadowed, own, from, aliases);
            rewrite_expr(right, shadowed, own, from, aliases);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                rewrite_expr(e, shadowed, own, from, aliases);
            }
        }
        ExprKind::Compare { left, ops } => {
            rewrite_expr(left, shadowed, own, from, aliases);
            for (_, r) in ops {
                rewrite_expr(r, shadowed, own, from, aliases);
            }
        }
        ExprKind::Call { callee, args } => {
            rewrite_expr(callee, shadowed, own, from, aliases);
            for a in args {
                rewrite_expr(&mut a.value, shadowed, own, from, aliases);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            rewrite_expr(value, shadowed, own, from, aliases);
            if let Some(s) = start {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
            if let Some(s) = stop {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
            if let Some(s) = step {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                rewrite_expr(x, shadowed, own, from, aliases);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                rewrite_expr(k, shadowed, own, from, aliases);
                rewrite_expr(v, shadowed, own, from, aliases);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    rewrite_expr(expr, shadowed, own, from, aliases);
                }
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
            rewrite_expr(iter, shadowed, own, from, aliases);
            let mut inner = shadowed.clone();
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.insert(n.clone());
                    }
                }
            }
            if let Some(c) = cond {
                rewrite_expr(c, &inner, own, from, aliases);
            }
            rewrite_expr(elt, &inner, own, from, aliases);
        }
        _ => {}
    }
}

fn extract_dotted_attr(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { value, name } => {
            let mut base = extract_dotted_attr(value)?;
            base.push('.');
            base.push_str(name);
            Some(base)
        }
        _ => None,
    }
}
