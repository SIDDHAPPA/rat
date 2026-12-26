pub mod ast;
pub mod check;
pub mod codegen;
pub mod diagnostics;
pub mod driver;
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

pub fn compile_project_ext(
    main_src: &str,
    main_path: &str,
) -> Result<CompiledProject, (Vec<Diagnostic>, SourceMap)> {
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
    Ok(CompiledProject {
        rust_src: codegen::generate(&program, &typed, Some(&map)),
        crate_deps,
    })
}

pub fn compile_project(
    main_src: &str,
    main_path: &str,
) -> Result<String, (Vec<Diagnostic>, SourceMap)> {
    compile_project_ext(main_src, main_path).map(|p| p.rust_src)
}

pub fn compile_to_rust(src: &str, filename: &str) -> Result<String, Vec<Diagnostic>> {
    compile_project(src, filename).map_err(|(diags, _)| diags)
}
