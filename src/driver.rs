use crate::ast::CrateSpec;
use crate::CompiledProject;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn load_rat_toml_deps(dir: &Path) -> Result<Vec<(String, CrateSpec)>, String> {
    let toml_path = dir.join("rat.toml");
    if !toml_path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&toml_path)
        .map_err(|e| format!("failed to read `{}`: {}", toml_path.display(), e))?;
    let mut deps = Vec::new();
    let mut in_deps = false;
    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].trim();
            in_deps = section == "dependencies";
            continue;
        }
        if !in_deps {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("invalid line {} in `rat.toml`: `{}`", line_no, line));
        };
        let name = k.trim().to_string();
        let val = v.trim();
        let spec = if val.starts_with('"') && val.ends_with('"') && val.len() >= 2 {
            CrateSpec::Version(val[1..val.len() - 1].to_string())
        } else if val.starts_with('{') && val.ends_with('}') {
            let inner = val[1..val.len() - 1].trim();
            let mut found = None;
            for part in inner.split(',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let Some((pk, pv)) = part.split_once('=') else {
                    return Err(format!(
                        "invalid inline table on line {} in `rat.toml`",
                        line_no
                    ));
                };
                let pk = pk.trim();
                let pv = pv.trim();
                if !(pv.starts_with('"') && pv.ends_with('"') && pv.len() >= 2) {
                    return Err(format!(
                        "expected string value for `{}` on line {} in `rat.toml`",
                        pk, line_no
                    ));
                }
                let s = pv[1..pv.len() - 1].to_string();
                match pk {
                    "path" => {
                        let pb = Path::new(&s);
                        let resolved = if pb.is_relative() {
                            dir.join(pb).to_string_lossy().to_string()
                        } else {
                            s
                        };
                        found = Some(CrateSpec::Path(resolved));
                    }
                    "version" => {
                        found = Some(CrateSpec::Version(s));
                    }
                    _ => {}
                }
            }
            found.ok_or_else(|| {
                format!(
                    "dependency `{}` on line {} in `rat.toml` needs `path` or `version`",
                    name, line_no
                )
            })?
        } else {
            return Err(format!(
                "invalid dependency value for `{}` on line {} in `rat.toml`",
                name, line_no
            ));
        };
        deps.push((name, spec));
    }
    Ok(deps)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_str = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_str {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
        } else if ch == '#' {
            return &line[..i];
        }
    }
    line
}

pub fn compile_project_to_binary(
    proj: &CompiledProject,
    out_path: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(p) = out_path {
        let dir = p.parent().filter(|d| !d.as_os_str().is_empty());
        if let Some(dir) = dir.filter(|d| !d.is_dir()) {
            return Err(format!("the folder `{}` doesn't exist", dir.display()));
        }
        if p.is_dir() {
            return Err(format!("`{}` is a folder; choose another output name with `-o`", p.display()));
        }
    }
    if proj.crate_deps.is_empty() {
        return compile_rust_to_binary(&proj.rust_src, out_path)
            .map_err(|e| rust_item_error(proj, &e).unwrap_or(e));
    }

    let mut canonical_deps: Vec<(String, CrateSpec)> = Vec::new();
    let mut all_path_deps = true;
    for (name, spec) in &proj.crate_deps {
        match spec {
            CrateSpec::Version(v) => {
                all_path_deps = false;
                canonical_deps.push((name.clone(), CrateSpec::Version(v.clone())));
            }
            CrateSpec::Path(p) => {
                let canon = fs::canonicalize(p).map_err(|e| {
                    format!("crate dependency `{}` path `{}` not found: {}", name, p, e)
                })?;
                canonical_deps.push((name.clone(), CrateSpec::Path(canon.to_string_lossy().to_string())));
            }
        }
    }

    let mut hasher = DefaultHasher::new();
    proj.rust_src.hash(&mut hasher);
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    for (name, spec) in &canonical_deps {
        name.hash(&mut hasher);
        match spec {
            CrateSpec::Version(v) => {
                "ver".hash(&mut hasher);
                v.hash(&mut hasher);
            }
            CrateSpec::Path(p) => {
                "path".hash(&mut hasher);
                p.hash(&mut hasher);
            }
        }
    }
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = std::env::temp_dir().join("rat-cargo-cache").join(key);
    let src_dir = cache_dir.join("src");
    fs::create_dir_all(&src_dir)
        .map_err(|e| format!("failed to create cargo cache directory: {}", e))?;

    let built_bin = cache_dir
        .join("target")
        .join("release")
        .join(if cfg!(windows) {
            "rat_app.exe"
        } else {
            "rat_app"
        });

    // Path crates can change at any time (any file, or their own path dependencies), so let
    // Cargo's own change tracking decide whether they need a rebuild.
    let has_path_dep = canonical_deps
        .iter()
        .any(|(_, spec)| matches!(spec, CrateSpec::Path(_)));
    if has_path_dep || !built_bin.exists() {
        let mut cargo_toml = String::from(
            "[package]\nname = \"rat_app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n",
        );
        for (name, spec) in &canonical_deps {
            match spec {
                CrateSpec::Version(v) => {
                    cargo_toml.push_str(&format!("{} = {:?}\n", name, v));
                }
                CrateSpec::Path(p) => {
                    cargo_toml.push_str(&format!("{} = {{ path = {:?} }}\n", name, p));
                }
            }
        }
        cargo_toml.push_str("\n[profile.release]\noverflow-checks = true\n");

        let manifest_path = cache_dir.join("Cargo.toml");
        let main_rs = src_dir.join("main.rs");
        write_if_changed(&manifest_path, &cargo_toml)
            .map_err(|e| format!("failed to write Cargo.toml: {}", e))?;
        write_if_changed(&main_rs, &proj.rust_src)
            .map_err(|e| format!("failed to write generated Rust file: {}", e))?;

        let mut cmd = Command::new("cargo");
        cmd.arg("build")
            .arg("--release")
            .arg("--quiet")
            .arg("--manifest-path")
            .arg(&manifest_path);
        if all_path_deps {
            cmd.arg("--offline");
        }
        let output = match cmd.output() {
            Ok(o) => o,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(
                    "Rat needs Cargo to build programs with Rust crate dependencies. Install it from https://rustup.rs"
                        .to_string(),
                );
            }
            Err(e) => return Err(format!("failed to invoke cargo: {}", e)),
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if let Some(e) = rust_item_error(proj, &stderr) {
                return Err(e);
            }
            return Err(format!(
                "failed to compile Rust crate dependencies for `{}`:\n{}",
                manifest_path.display(),
                stderr
            ));
        }
    }

    match out_path {
        Some(p) => {
            fs::copy(&built_bin, p)
                .map_err(|e| format!("failed to copy binary to `{}`: {}", p.display(), e))?;
            Ok(p.to_path_buf())
        }
        None => Ok(built_bin),
    }
}

/// Explains a Rust compiler error on a line that uses an `extern def` or `use` item: such a
/// mistake is in the Rat program, which declared the item wrongly.
fn rust_item_error(proj: &CompiledProject, rustc_output: &str) -> Option<String> {
    let lines: Vec<&str> = proj.rust_src.lines().collect();
    let mut problem = "";
    for out in rustc_output.lines() {
        if out.starts_with("error") {
            problem = out.split_once(": ").map_or(out, |(_, text)| text);
        }
        let Some((_, at)) = out.trim_start().strip_prefix("--> ").and_then(|p| p.split_once("main.rs:"))
        else {
            continue;
        };
        let line_no: usize = at.split(':').next()?.parse().ok()?;
        let line = lines.get(line_no.wrapping_sub(1)).copied().unwrap_or("");
        let uses = |path: &str| {
            line.match_indices(path).any(|(i, _)| {
                let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
                !line[..i].ends_with(is_word) && !line[i + path.len()..].starts_with(is_word)
            })
        };
        if let Some(item) = proj.rust_items.iter().find(|r| uses(&r.path)) {
            return Some(format!("{}Rust says: {}", item.error, problem));
        }
    }
    None
}

/// Leave the file (and its modification time) alone when it is already up to date.
fn write_if_changed(path: &Path, content: &str) -> std::io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    fs::write(path, content)
}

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
