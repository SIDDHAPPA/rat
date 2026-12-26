pub mod ast;
pub mod check;
pub mod codegen;
pub mod diagnostics;
pub mod driver;
pub mod inherit;
pub mod lexer;
pub mod parser;
pub mod types;

use diagnostics::Diagnostic;

pub fn compile_to_rust(src: &str, _filename: &str) -> Result<String, Vec<Diagnostic>> {
    let tokens = lexer::lex(src).map_err(|d| vec![d])?;
    let mut program = parser::parse(tokens).map_err(|d| vec![d])?;
    inherit::desugar_inheritance(&mut program)?;
    let typed = check::check(&program)?;
    Ok(codegen::generate(&program, &typed))
}
