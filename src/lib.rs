pub mod ast;
pub mod bare;
pub mod bases;
pub mod cache;
pub mod dap;
pub mod check;
pub mod codegen;
pub mod constants;
pub mod decorators;
pub mod defaults;
pub mod diagnostics;
pub mod driver;
pub mod fmt;
pub mod format_spec;
pub mod enums;
pub mod exceptions;
pub mod fields;
pub mod inherit;
pub mod iterators;
pub mod library_calls;
pub mod lift;
pub mod lexer;
pub mod lsp;
pub mod members;
pub mod modules;
pub mod packages;
pub mod names;
pub mod nest;
pub mod parser;
pub mod argparse;
pub mod processes;
pub mod scope;
pub mod types;

use ast::CrateSpec;
use diagnostics::{Diagnostic, Span, SourceMap};
use std::path::Path;

pub struct CompiledProject {
    pub rust_src: String,
    pub crate_deps: Vec<(String, CrateSpec)>,
    pub rust_items: Vec<RustItem>,
}

/// Something written in Rust that the program names with `use` or `extern def`.
pub struct RustItem {
    pub path: String,
    /// The error to show if Rust can't compile a line that uses it.
    pub error: String,
}

fn rust_items(p: &CheckedProject) -> Vec<RustItem> {
    let mut out = Vec::new();
    for item in &p.program.items {
        let (path, span, message) = match item {
            ast::TopItem::ExternFunc(f) => {
                let path = f.rust_target.as_ref().unwrap_or(&f.name);
                let name = scope::original_names(&f.name);
                let msg = format!("`extern def {}` doesn't match the Rust function `{}`", name, path);
                (path.clone(), f.span, msg)
            }
            ast::TopItem::RustUse { path, span, .. } => {
                (path.clone(), *span, format!("can't use `{}` from Rust", path))
            }
            _ => continue,
        };
        let shown = diagnostics::render_with(&Diagnostic::new(message, span), &p.map);
        let error = shown.strip_prefix("error: ").unwrap_or(&shown).to_string();
        out.push(RustItem { path, error });
    }
    out
}

type CompileError = (Vec<Diagnostic>, SourceMap);

struct CheckedProject {
    program: ast::Program,
    typed: check::Typed,
    map: SourceMap,
    crate_deps: Vec<(String, CrateSpec)>,
}

/// Adds `main()` or `await main()` to a file that defines `main` but has no top-level code
/// other than constants.
fn add_main_call(program: &mut ast::Program) {
    use ast::{Expr, ExprKind, NodeId, Stmt, StmtKind, TopItem};
    let main = program.items.iter().find_map(|i| match i {
        TopItem::Func(f) if f.name == "main" && f.span.file == 0 => Some((f.is_async, f.name_span)),
        _ => None,
    });
    let Some((is_async, span)) = main else {
        return;
    };
    if constants::has_script(program) {
        return;
    }
    let mut fresh_id = || {
        program.next_id += 1;
        NodeId(program.next_id - 1)
    };
    let mut expr = |kind| Expr {
        id: fresh_id(),
        kind,
        span,
    };
    let callee = Box::new(expr(ExprKind::Name("main".to_string())));
    let mut call = expr(ExprKind::Call {
        callee,
        args: Vec::new(),
    });
    if is_async {
        call = expr(ExprKind::Await(Box::new(call)));
    }
    let id = fresh_id();
    let kind = StmtKind::Expr(call);
    program.items.push(TopItem::Stmt(Stmt { id, kind, span }));
}

/// Everything before code generation: load, desugar, check and collect crate dependencies.
///
/// With `run_main`, a file without top-level code runs its `main` function.
fn check_project(
    main_src: &str,
    main_path: &str,
    run_main: bool,
) -> Result<CheckedProject, CompileError> {
    // Tests import their file, so its `if __name__ == "__main__":` doesn't run.
    let stem = Path::new(main_path).file_stem().map(|s| s.to_string_lossy());
    let name = stem.filter(|_| !run_main).unwrap_or("__main__".into());
    let (mut program, map) = modules::load_project_as(main_src, main_path, &name)?;
    if let Err(diags) = constants::check_modules(&program) {
        return Err((diags, map));
    }
    if run_main {
        add_main_call(&mut program);
    }
    if let Err(diags) = names::separate(&mut program) {
        return Err((diags, map));
    }
    if let Err(diags) = inherit::desugar_inheritance(&mut program) {
        return Err((diags, map));
    }
    let typed = match check::check(&mut program) {
        Ok(t) => t,
        Err(diags) => return Err((diags, map)),
    };
    let mut crate_deps = typed.crate_deps.clone();
    let base_dir = Path::new(main_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Packages can need Rust crates too. The program's own choice counts.
    let mut from_packages: Vec<(String, CrateSpec, String)> = Vec::new();
    for dir in std::iter::once(base_dir.to_path_buf()).chain(packages::all_folders(base_dir)) {
        let toml_deps = match driver::load_rat_toml_deps(&dir) {
            Ok(deps) => deps,
            Err(msg) => return Err((vec![Diagnostic::new(msg, Span::dummy())], map)),
        };
        for (name, spec) in toml_deps {
            if let Some((_, other, first)) = from_packages.iter().find(|(n, ..)| *n == name) {
                if *other != spec {
                    let msg = format!("`{}` and `{}` need different versions of the Rust crate `{}`", first, dir.display(), name);
                    let help = "write the one to use in `[dependencies]` of your own `rat.toml`";
                    return Err((vec![Diagnostic::new(msg, Span::dummy()).with_help(help)], map));
                }
            } else if !crate_deps.iter().any(|(n, _)| n == &name) {
                crate_deps.push((name.clone(), spec.clone()));
                if dir != base_dir {
                    from_packages.push((name, spec, dir.display().to_string()));
                }
            }
        }
    }
    Ok(CheckedProject {
        program,
        typed,
        map,
        crate_deps,
    })
}

pub fn compile_project_ext(
    main_src: &str,
    main_path: &str,
) -> Result<CompiledProject, CompileError> {
    let p = check_project(main_src, main_path, true)?;
    Ok(CompiledProject {
        rust_src: codegen::generate(&p.program, &p.typed, Some(&p.map)),
        rust_items: rust_items(&p),
        crate_deps: p.crate_deps,
    })
}

pub fn compile_project(
    main_src: &str,
    main_path: &str,
) -> Result<String, (Vec<Diagnostic>, SourceMap)> {
    compile_project_ext(main_src, main_path).map(|p| p.rust_src)
}

/// Build the file's `test_*` functions into a test runner. Also returns their names.
pub fn compile_test_project_ext(
    main_src: &str,
    main_path: &str,
) -> Result<(CompiledProject, Vec<String>), CompileError> {
    let p = check_project(main_src, main_path, false)?;
    let mut test_names = Vec::new();
    let mut diags = Vec::new();
    for item in &p.program.items {
        let ast::TopItem::Func(f) = item else {
            continue;
        };
        if f.span.file != 0 || !f.name.starts_with("test_") {
            continue;
        }
        if f.params.is_empty() && f.type_params.is_empty() {
            test_names.push(f.name.clone());
        } else {
            diags.push(
                Diagnostic::new(
                    format!("test function `{}` can't take parameters", f.name),
                    f.name_span,
                )
                .with_help("if it is a helper, give it a name that doesn't start with `test_`"),
            );
        }
    }
    if !diags.is_empty() {
        return Err((diags, p.map));
    }
    let rust_src = codegen::generate_with_mode(
        &p.program,
        &p.typed,
        Some(&p.map),
        codegen::CodegenMode::TestHarness(&test_names),
    );
    Ok((
        CompiledProject {
            rust_src,
            rust_items: rust_items(&p),
            crate_deps: p.crate_deps,
        },
        test_names,
    ))
}

pub fn compile_to_rust(src: &str, filename: &str) -> Result<String, Vec<Diagnostic>> {
    compile_project(src, filename).map_err(|(diags, _)| diags)
}
