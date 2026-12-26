use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn compile_rust_to_binary(rust_src: &str, out_path: Option<&Path>) -> Result<PathBuf, String> {
    let mut hasher = DefaultHasher::new();
    rust_src.hash(&mut hasher);
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = std::env::temp_dir().join("rat-cache").join(key);
    fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("failed to create cache directory: {}", e))?;

    let rs_path = cache_dir.join("main.rs");
    let bin_path = match out_path {
        Some(p) => p.to_path_buf(),
        None => cache_dir.join(if cfg!(windows) { "prog.exe" } else { "prog" }),
    };

    if out_path.is_none() && bin_path.exists() {
        return Ok(bin_path);
    }

    fs::write(&rs_path, rust_src)
        .map_err(|e| format!("failed to write generated Rust file: {}", e))?;

    let status = Command::new("rustc")
        .args([
            "--edition",
            "2021",
            "-O",
            "-C",
            "overflow-checks=on",
            "-o",
        ])
        .arg(&bin_path)
        .arg(&rs_path)
        .output();

    let output = match status {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(
                "Rat needs the Rust compiler (rustc). Install it from https://rustup.rs".to_string(),
            );
        }
        Err(e) => return Err(format!("failed to invoke rustc: {}", e)),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "internal error: Rat generated Rust code that didn't compile — this is a Rat bug, please report it. Generated file: {}\n{}",
            rs_path.display(),
            stderr
        ));
    }

    Ok(bin_path)
}

pub fn run_binary(bin: &Path, args: &[String]) -> Result<ExitCode, String> {
    let status = Command::new(bin)
        .args(args)
        .status()
        .map_err(|e| format!("failed to run compiled program: {}", e))?;
    match status.code() {
        Some(0) => Ok(ExitCode::SUCCESS),
        Some(code) => Ok(ExitCode::from((code & 0xff) as u8)),
        None => Ok(ExitCode::FAILURE),
    }
}
