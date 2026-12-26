pub mod diagnostics;
pub mod lexer;

use diagnostics::Diagnostic;

pub fn compile_to_rust(_src: &str, _filename: &str) -> Result<String, Vec<Diagnostic>> {
    Err(vec![Diagnostic::new(
        "compiler not implemented yet",
        diagnostics::Span::dummy(),
    )])
}
