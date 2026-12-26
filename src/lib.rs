pub mod ast;
pub mod check;
pub mod codegen;
pub mod diagnostics;
pub mod driver;
pub mod inherit;
pub mod lexer;
pub mod modules;
pub mod parser;
pub mod types;

use diagnostics::{Diagnostic, SourceMap};

pub fn compile_project(
    main_src: &str,
    main_path: &str,
) -> Result<String, (Vec<Diagnostic>, SourceMap)> {
    let (mut program, map) = modules::load_project(main_src, main_path)?;
    if let Err(diags) = inherit::desugar_inheritance(&mut program) {
        return Err((diags, map));
    }
    let typed = match check::check(&program) {
        Ok(t) => t,
        Err(diags) => return Err((diags, map)),
    };
    Ok(codegen::generate(&program, &typed, Some(&map)))
}

pub fn compile_to_rust(src: &str, filename: &str) -> Result<String, Vec<Diagnostic>> {
    compile_project(src, filename).map_err(|(diags, _)| diags)
}
