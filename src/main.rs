use rat_lang::diagnostics::render_with;
use rat_lang::driver::{compile_project_to_binary, run_binary};
use rat_lang::types::{set_big_ints, set_debugs};
use rat_lang::{compile_project_ext, compile_test_project_ext, fmt, CompiledProject};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
Rat — Python syntax, Rust speed and safety

Usage:
    rat run <file.rat> [args...]     Compile and run a Rat program
    rat build <file.rat> [-o out]    Compile a Rat program to a native binary
    rat debug <file.rat> [args...]   Run it line by line, and look at the variables
    rat emit <file.rat>              Print the generated Rust source
    rat check <file.rat>             Type-check without compiling
    rat test [path]                  Discover and run `def test_*()` tests
    rat fmt [--check] <path...>      Format Rat source files
    rat lsp                          Start the built-in LSP server (stdio)
    rat dap                          Start the debugger for editors (stdio)
    rat --version                    Print version
    rat help                         Show this message

Packages:
{}
Options:
    --big-ints                       Whole numbers of any size, as in Python, which are slower
                                     (after `run`, `debug`, `build`, `check`, `emit` or `test`)
";

fn usage() -> String {
    USAGE.replacen("{}", rat_lang::packages::USAGE, 1)
}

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
    // The compiler follows the program's nesting recursively, so give it plenty of stack.
    let compiler = std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(run_command);
    match compiler.map(|t| t.join()) {
        Ok(Ok(code)) => code,
        Ok(Err(_)) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: could not start the compiler: {}", e);
            ExitCode::FAILURE
        }
    }
}

fn run_command() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // Only before the file: what is after it belongs to the program.
    if args.get(1).is_some_and(|a| a == "--big-ints") && matches!(args[0].as_str(), "run" | "debug" | "build" | "check" | "emit" | "test" | "lsp") {
        args.remove(1);
        set_big_ints(true);
    }
    if args.is_empty() {
        eprint!("{}", usage());
        return ExitCode::FAILURE;
    }

    match args[0].as_str() {
        "--version" | "-V" => {
            println!("rat {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        command @ ("new" | "add" | "remove" | "install" | "update") => match rat_lang::packages::run(command, &args[1..]) {
            Ok(text) => {
                print!("{}", text);
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("error: {}", message);
                ExitCode::FAILURE
            }
        },
        "help" | "--help" | "-h" => {
            print!("{}", usage());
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
        "dap" => match rat_lang::dap::run_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("error: {}", msg);
                ExitCode::FAILURE
            }
        },
        "fmt" => {
            // Large numbers are fine here: the option only matters for running.
            set_big_ints(true);
            let mut check_only = false;
            let mut paths = Vec::new();
            for a in &args[1..] {
                if a == "--check" {
                    check_only = true;
                } else {
                    paths.push(PathBuf::from(a));
                }
            }
            if paths.is_empty() {
                paths.push(PathBuf::from("."));
            }
            let mut files = Vec::new();
            for p in &paths {
                if p.is_file() {
                    files.push(p.clone());
                } else if let Err(e) = collect_rat_files(p, false, &mut HashSet::new(), &mut files) {
                    eprintln!("error: {}", e);
                    return ExitCode::FAILURE;
                }
            }
            files.sort();
            let mut unformatted = 0usize;
            for f in files {
                let Ok(src) = fs::read_to_string(&f) else {
                    eprintln!("error: could not read `{}`", f.display());
                    return ExitCode::FAILURE;
                };
                match fmt::format_source(&src) {
                    Ok(formatted) => {
                        // Keeps the line ends of Windows.
                        let formatted = match src.split_once('\n') {
                            Some((first, _)) if first.ends_with('\r') => formatted.replace('\n', "\r\n"),
                            _ => formatted,
                        };
                        if formatted != src {
                            if check_only {
                                eprintln!("needs formatting: {}", f.display());
                                unformatted += 1;
                            } else if let Err(e) = fs::write(&f, formatted) {
                                eprintln!("error: could not write `{}`: {}", f.display(), e);
                                return ExitCode::FAILURE;
                            }
                        }
                    }
                    Err(d) => {
                        eprintln!("error: {}: {}", f.display(), d.message);
                        return ExitCode::FAILURE;
                    }
                }
            }
            if check_only && unformatted > 0 {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        "test" => {
            let target = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            let mut files = Vec::new();
            if target.is_file() {
                files.push(target);
            } else if let Err(e) = collect_rat_files(&target, true, &mut HashSet::new(), &mut files) {
                eprintln!("error: {}", e);
                return ExitCode::FAILURE;
            }
            files.sort();
            if files.is_empty() {
                println!("no test files found");
                return ExitCode::SUCCESS;
            }
            let mut any_failed = false;
            for f in files {
                let fstr = f.display().to_string();
                let Ok(src) = fs::read_to_string(&f) else {
                    eprintln!("error: could not read `{}`", fstr);
                    return ExitCode::FAILURE;
                };
                let (proj, tests) = match compile_test_project_ext(&src, &fstr) {
                    Ok(res) => res,
                    Err((diags, map)) => {
                        for d in &diags {
                            eprint!("{}", render_with(d, &map));
                        }
                        any_failed = true;
                        continue;
                    }
                };
                println!("running {} test(s) from {}", tests.len(), fstr);
                let bin = match compile_project_to_binary(&proj, None) {
                    Ok(b) => b,
                    Err(msg) => {
                        eprintln!("error: {}", msg);
                        any_failed = true;
                        continue;
                    }
                };
                match run_binary(&bin, &[], Path::new(&fstr)) {
                    Ok(code) if code == ExitCode::SUCCESS => {}
                    Ok(_) => any_failed = true,
                    Err(msg) => {
                        eprintln!("error: {}", msg);
                        any_failed = true;
                    }
                }
            }
            if any_failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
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
            // Windows only starts programs whose names end like this.
            let out = match out.extension() {
                None if cfg!(windows) && !out.is_dir() => out.with_extension("exe"),
                _ => out,
            };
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
        "run" | "debug" => {
            set_debugs(args[0] == "debug");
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
            match run_binary(&bin, &args[2..], Path::new(file)) {
                Ok(code) => code,
                Err(msg) => {
                    eprintln!("error: {}", msg);
                    ExitCode::FAILURE
                }
            }
        }
        other => {
            eprintln!("error: unknown command `{}`\n\n{}", other, usage());
            ExitCode::FAILURE
        }
    }
}

/// Find `.rat` files (or only test files) in a directory and its subdirectories.
fn collect_rat_files(
    path: &Path,
    tests_only: bool,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    // A link can lead back to a folder we have already been in.
    if let Ok(real) = path.canonicalize() {
        if !visited.insert(real) {
            return Ok(());
        }
    }
    let rd =
        fs::read_dir(path).map_err(|e| format!("could not read `{}`: {}", path.display(), e))?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, "target" | ".git" | "node_modules" | rat_lang::packages::FOLDER) {
                continue;
            }
            collect_rat_files(&p, tests_only, visited, out)?;
        } else if p.extension().and_then(|s| s.to_str()) == Some("rat") {
            if !tests_only {
                out.push(p);
            } else {
                let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                if stem.starts_with("test_") || stem.ends_with("_test") {
                    out.push(p);
                }
            }
        }
    }
    Ok(())
}
