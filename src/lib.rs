pub mod ast;
pub mod check;
pub mod codegen;
pub mod diagnostics;
pub mod driver;
pub mod fmt;
pub mod inherit;
pub mod lexer;
pub mod lsp;
pub mod modules;
pub mod parser;
pub mod types;

use ast::CrateSpec;
use diagnostics::{Diagnostic, Span, SourceMap};
use std::path::Path;

pub struct CompiledProject {
    pub rust_src: String,
    pub crate_deps: Vec<(String, CrateSpec)>,
}

type CompileError = (Vec<Diagnostic>, SourceMap);

struct CheckedProject {
    program: ast::Program,
    typed: check::Typed,
    map: SourceMap,
    crate_deps: Vec<(String, CrateSpec)>,
}

/// Everything before code generation: load, desugar, check and collect crate dependencies.
fn check_project(main_src: &str, main_path: &str) -> Result<CheckedProject, CompileError> {
    let (mut program, map) = modules::load_project(main_src, main_path)?;
    if let Err(diags) = inherit::desugar_inheritance(&mut program) {
        return Err((diags, map));
    }
    let typed = match check::check(&program) {
        Ok(t) => t,
        Err(diags) => return Err((diags, map)),
    };
    let mut crate_deps = typed.crate_deps.clone();
    let base_dir = Path::new(main_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    match driver::load_rat_toml_deps(base_dir) {
        Ok(toml_deps) => {
            for (name, spec) in toml_deps {
                if !crate_deps.iter().any(|(n, _)| n == &name) {
                    crate_deps.push((name, spec));
                }
            }
        }
        Err(msg) => {
            return Err((vec![Diagnostic::new(msg, Span::dummy())], map));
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
    let p = check_project(main_src, main_path)?;
    Ok(CompiledProject {
        rust_src: codegen::generate(&p.program, &p.typed, Some(&p.map)),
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
    let p = check_project(main_src, main_path)?;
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
            crate_deps: p.crate_deps,
        },
        test_names,
    ))
}

pub fn compile_to_rust(src: &str, filename: &str) -> Result<String, Vec<Diagnostic>> {
    compile_project(src, filename).map_err(|(diags, _)| diags)
}
