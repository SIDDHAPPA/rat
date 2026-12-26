use rat_lang::diagnostics::render_with;
use rat_lang::driver::{compile_project_to_binary, run_binary};
use rat_lang::{compile_project_ext, CompiledProject};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Rat — Python syntax, Rust speed and safety

Usage:
    rat run <file.rat> [args...]     Compile and run a Rat program
    rat build <file.rat> [-o out]    Compile a Rat program to a native binary
    rat emit <file.rat>              Print the generated Rust source
    rat check <file.rat>             Type-check without compiling
    rat lsp                          Start the built-in LSP server (stdio)
    rat --version                    Print version
    rat help                         Show this message
";

fn read_source(path: &str) -> Result<String, ExitCode> {
    fs::read_to_string(path).map_err(|e| {
        eprintln!("error: could not read `{}`: {}", path, e);
        ExitCode::FAILURE
    })
}

fn compile_file(path: &str) -> Result<CompiledProject, ExitCode> {
    let src = read_source(path)?;
    match compile_project_ext(&src, path) {
        Ok(proj) => Ok(proj),
        Err((diags, map)) => {
            for d in &diags {
                eprint!("{}", render_with(d, &map));
            }
            Err(ExitCode::FAILURE)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprint!("{}", USAGE);
        return ExitCode::FAILURE;
    }

    match args[0].as_str() {
        "--version" | "-V" => {
            println!("rat {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "help" | "--help" | "-h" => {
            print!("{}", USAGE);
            ExitCode::SUCCESS
        }
        "check" => {
            let Some(file) = args.get(1) else {
                eprintln!("error: missing input file");
                return ExitCode::FAILURE;
            };
            if compile_file(file).is_ok() {
                println!("ok");
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "lsp" => match rat_lang::lsp::run_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("error: {}", msg);
                ExitCode::FAILURE
            }
        },
        "emit" => {
            let Some(file) = args.get(1) else {
                eprintln!("error: missing input file");
                return ExitCode::FAILURE;
            };
            match compile_file(file) {
                Ok(proj) => {
                    print!("{}", proj.rust_src);
                    ExitCode::SUCCESS
                }
                Err(code) => code,
            }
        }
        "build" => {
            let Some(file) = args.get(1) else {
                eprintln!("error: missing input file");
                return ExitCode::FAILURE;
            };
            let mut out_path: Option<PathBuf> = None;
            let mut i = 2;
            while i < args.len() {
                if args[i] == "-o" {
                    if let Some(p) = args.get(i + 1) {
                        out_path = Some(PathBuf::from(p));
                        i += 2;
                        continue;
                    } else {
                        eprintln!("error: `-o` requires an output path");
                        return ExitCode::FAILURE;
                    }
                }
                eprintln!("error: unexpected argument `{}`", args[i]);
                return ExitCode::FAILURE;
            }
            let out = out_path.unwrap_or_else(|| {
                let stem = Path::new(file)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("a.out");
                PathBuf::from(stem)
            });
            let proj = match compile_file(file) {
                Ok(p) => p,
                Err(code) => return code,
            };
            match compile_project_to_binary(&proj, Some(&out)) {
                Ok(_) => ExitCode::SUCCESS,
                Err(msg) => {
                    eprintln!("error: {}", msg);
                    ExitCode::FAILURE
                }
            }
        }
        "run" => {
            let Some(file) = args.get(1) else {
                eprintln!("error: missing input file");
                return ExitCode::FAILURE;
            };
            let proj = match compile_file(file) {
                Ok(p) => p,
                Err(code) => return code,
            };
            let bin = match compile_project_to_binary(&proj, None) {
                Ok(b) => b,
                Err(msg) => {
                    eprintln!("error: {}", msg);
                    return ExitCode::FAILURE;
                }
            };
            match run_binary(&bin, &args[2..]) {
                Ok(code) => code,
                Err(msg) => {
                    eprintln!("error: {}", msg);
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("error: unknown command `{}`\n\n{}", other, USAGE);
            ExitCode::FAILURE
        }
    }
}
