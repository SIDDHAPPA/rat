use crate::ast::CrateSpec;
use crate::cache;
use crate::lsp::Json;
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

/// A full path as text. Windows gives them as `\\?\C:\x`, which many programs don't understand.
pub fn plain_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if cfg!(windows) && !rest.starts_with("UNC") => rest.to_string(),
        _ => text.to_string(),
    }
}

pub fn strip_toml_comment(line: &str) -> &str {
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
                canonical_deps.push((name.clone(), CrateSpec::Path(plain_path(&canon))));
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
    if uses_numpy(&proj.rust_src) {
        numpy_source()?.hash(&mut hasher);
    }
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = cache::entry("crates", &key)?;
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
        if proj.rust_src.lines().any(|l| l == HTTP_CRATE) {
            all_path_deps = false;
            let path = plain_path(&fs::canonicalize(http_source()?).map_err(|e| e.to_string())?);
            cargo_toml.push_str(&format!("rat_http = {{ path = {:?} }}\n", path));
        }
        let uses_numpy = uses_numpy(&proj.rust_src);
        if uses_numpy {
            let path = plain_path(&fs::canonicalize(numpy_source()?).map_err(|e| e.to_string())?);
            cargo_toml.push_str(&format!("rat_numpy = {{ path = {:?} }}\n", path));
        }
        cargo_toml.push_str("\n[profile.release]\noverflow-checks = true\n");
        if uses_numpy {
            // Whole numbers in arrays wrap around.
            cargo_toml.push_str("\n[profile.release.package.rat_numpy]\noverflow-checks = false\n");
        }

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
        if cfg!(windows) && std::env::var_os("RUSTFLAGS").is_none() {
            cmd.env("RUSTFLAGS", WINDOWS_FLAGS.join(" "));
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

/// Leave the file (and its modification time) alone when it is already up to date. Otherwise
/// replace it in one step, since another `rat` may be reading it.
fn write_if_changed(path: &Path, content: &str) -> std::io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|old| old == content) {
        return Ok(());
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let new = path.with_file_name(name);
    fs::write(&new, content)?;
    fs::rename(&new, path)
}

pub fn compile_rust_to_binary(rust_src: &str, out_path: Option<&Path>) -> Result<PathBuf, String> {
    let mut hasher = DefaultHasher::new();
    rust_src.hash(&mut hasher);
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    if uses_numpy(rust_src) {
        // The program contains this library.
        numpy_source()?.hash(&mut hasher);
    }
    let key = format!("{:016x}", hasher.finish());

    let cache_dir = cache::entry("programs", &key)?;

    let rs_path = cache_dir.join("main.rs");
    let bin_name = if cfg!(windows) { "prog.exe" } else { "prog" };
    let bin_path = cache_dir.join(bin_name);
    if out_path.is_none() && bin_path.exists() {
        return Ok(bin_path);
    }

    // Another `rat` may be compiling the same program right now, so work in a folder of our own
    // and move the finished program into place.
    let work_dir = new_work_dir(&cache_dir)
        .map_err(|e| format!("failed to create cache directory: {}", e))?;
    let built = Libraries::of(rust_src).and_then(|libs| compile_in(&work_dir, rust_src, bin_name, &rs_path, &libs));
    // Kept to look at when something goes wrong.
    let _ = fs::rename(work_dir.join("main.rs"), &rs_path);
    let result = built.and_then(|bin| match out_path {
        Some(p) => {
            install(&bin, p)
                .map_err(|e| format!("failed to write `{}`: {}", p.display(), e))?;
            Ok(p.to_path_buf())
        }
        None => match fs::rename(&bin, &bin_path) {
            Ok(()) => Ok(bin_path.clone()),
            // Windows can't replace a program that is running, but that one is the same.
            Err(_) if bin_path.exists() => Ok(bin_path.clone()),
            Err(e) => Err(format!("failed to write `{}`: {}", bin_path.display(), e)),
        },
    });
    let _ = fs::remove_dir_all(&work_dir);
    result
}

/// Makes a new folder in `parent` that no other `rat` uses.
fn new_work_dir(parent: &Path) -> std::io::Result<PathBuf> {
    let mut n = 0;
    loop {
        let dir = parent.join(format!("work-{}-{}", std::process::id(), n));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Puts the finished program at `to` in one step, so nobody sees half of it.
fn install(bin: &Path, to: &Path) -> std::io::Result<()> {
    if fs::rename(bin, to).is_ok() {
        return Ok(());
    }
    // `to` may be on another disk.
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let near = to.with_file_name(name);
    let done = fs::copy(bin, &near).and_then(|_| fs::rename(&near, to));
    if done.is_err() {
        let _ = fs::remove_file(&near);
    }
    done
}

/// The line in a program that uses the module `requests`.
const HTTP_CRATE: &str = "extern crate rat_http;";

/// The line in a program that uses the module `numpy`.
pub const NUMPY_CRATE: &str = "extern crate rat_numpy;";

fn uses_numpy(rust_src: &str) -> bool {
    rust_src.lines().any(|l| l == NUMPY_CRATE)
}

/// The files of libraries that a program needs.
#[derive(Default)]
struct Libraries {
    http: Option<Vec<PathBuf>>,
    numpy: Option<PathBuf>,
}

impl Libraries {
    fn of(rust_src: &str) -> Result<Libraries, String> {
        Ok(Libraries { http: http_library(rust_src)?, numpy: numpy_library(rust_src)? })
    }
}

/// Writes the library of the module `requests` into the cache, and gives its folder.
fn http_source() -> Result<PathBuf, String> {
    library_source(&[
        ("Cargo.toml", include_str!("http/manifest.toml")),
        ("Cargo.lock", include_str!("http/lock.toml")),
        ("lib.rs", include_str!("http/lib.rs")),
    ])
}

/// Writes the library of the module `numpy` into the cache, and gives its folder.
fn numpy_source() -> Result<PathBuf, String> {
    library_source(&[
        ("Cargo.toml", "[package]\nname = \"rat_numpy\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\npath = \"lib.rs\"\n"),
        ("call.rs", include_str!("numpy/call.rs")),
        ("index.rs", include_str!("numpy/index.rs")),
        ("lib.rs", include_str!("numpy/lib.rs")),
        ("linalg.rs", include_str!("numpy/linalg.rs")),
        ("math.rs", include_str!("numpy/math.rs")),
        ("ops.rs", include_str!("numpy/ops.rs")),
        ("print.rs", include_str!("numpy/print.rs")),
        ("random.rs", include_str!("numpy/random.rs")),
        ("reduce.rs", include_str!("numpy/reduce.rs")),
        ("shape.rs", include_str!("numpy/shape.rs")),
        ("ziggurat.rs", include_str!("numpy/ziggurat.rs")),
    ])
}

/// Compiles that library if the program uses it. It is kept for the next programs.
fn numpy_library(rust_src: &str) -> Result<Option<PathBuf>, String> {
    if !uses_numpy(rust_src) {
        return Ok(None);
    }
    let dir = numpy_source()?;
    // A library works only with the version of Rust that made it.
    let version = Command::new("rustc").arg("-vV").output().map_err(no_rustc)?;
    let mut hasher = DefaultHasher::new();
    version.stdout.hash(&mut hasher);
    let library = dir.join(format!("{:016x}", hasher.finish())).join("librat_numpy.rlib");
    if library.exists() {
        return Ok(Some(library));
    }
    let work_dir = new_work_dir(&dir).map_err(|e| format!("failed to create cache directory: {}", e))?;
    let new = work_dir.join("librat_numpy.rlib");
    let output = Command::new("rustc")
        .args(["--crate-name", "rat_numpy", "--crate-type", "rlib", "--edition", "2021", "-O", "-C", "debuginfo=0"])
        .args(WINDOWS_FLAGS)
        .arg("-o")
        .arg(&new)
        .arg(dir.join("lib.rs"))
        .output();
    let result = output.map_err(no_rustc).and_then(|output| match output.status.success() {
        true => {
            let folder = library.parent().unwrap_or(&dir);
            // Another `rat` may have been faster.
            fs::create_dir_all(folder)
                .and_then(|_| fs::rename(&new, &library))
                .or_else(|e| if library.exists() { Ok(()) } else { Err(e) })
                .map_err(|e| format!("failed to write `{}`: {}", library.display(), e))
        }
        false => Err(format!("can't build the module `numpy`:\n{}", String::from_utf8_lossy(&output.stderr))),
    });
    let _ = fs::remove_dir_all(&work_dir);
    result.map(|_| Some(library))
}

/// Why `rustc` doesn't start.
fn no_rustc(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "Rat needs the Rust compiler (rustc). Install it from https://rustup.rs".to_string(),
        _ => format!("failed to invoke rustc: {}", e),
    }
}

fn library_source(files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let mut hasher = DefaultHasher::new();
    files.hash(&mut hasher);
    let dir = cache::entry("crates", &format!("{:016x}", hasher.finish()))?;
    for (name, content) in files {
        write_if_changed(&dir.join(name), content)
            .map_err(|e| format!("failed to write `{}`: {}", dir.join(name).display(), e))?;
    }
    Ok(dir)
}

/// Builds that library if the program uses it, and gives the files of it and of what it needs.
/// Cargo does nothing if they are already there, and builds them again for another Rust version.
fn http_library(rust_src: &str) -> Result<Option<Vec<PathBuf>>, String> {
    if !rust_src.lines().any(|l| l == HTTP_CRATE) {
        return Ok(None);
    }
    let dir = http_source()?;
    let target = dir.join("target");
    if !target.join("release").exists() {
        eprintln!("Preparing the module `requests`. This happens once, and needs the internet.");
    }
    let mut cmd = Command::new("cargo");
    cmd.args(["build", "--release", "--quiet", "--locked", "--message-format=json-render-diagnostics", "--manifest-path"])
        .arg(dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        .env_remove("CARGO_BUILD_TARGET");
    if cfg!(windows) {
        cmd.env("RUSTFLAGS", WINDOWS_FLAGS.join(" "));
    }
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err("the module `requests` needs Cargo. Install it from https://rustup.rs".to_string());
        }
        Err(e) => return Err(format!("failed to invoke cargo: {}", e)),
    };
    if output.status.success() {
        // Where Cargo puts the files depends on its version, so it has to say it.
        return Ok(Some(built_files(&String::from_utf8_lossy(&output.stdout))));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let is_offline = ["failed to download", "failed to get", "no matching package"];
    Err(if is_offline.iter().any(|t| stderr.contains(t)) {
        let cause = stderr.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
        format!("the module `requests` has to be downloaded once, and that failed. Is this computer online?\n  = Cargo says: {}", cause)
    } else {
        format!("can't build the module `requests`:\n{}", stderr)
    })
}

/// The files that Cargo's messages, one JSON object per line, name as built.
fn built_files(messages: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for message in messages.lines().filter_map(|l| crate::lsp::parse_json(l).ok()) {
        if let Some(Json::Arr(names)) = message.get("filenames") {
            files.extend(names.iter().filter_map(|n| n.as_str()).map(PathBuf::from));
        }
    }
    files
}

/// Windows programs contain the C library, so that they also run where it isn't installed.
const WINDOWS_FLAGS: &[&str] = if cfg!(windows) { &["-C", "target-feature=+crt-static"] } else { &[] };

/// Compiles `rust_src` in the folder `dir`. Errors name `kept`, where the Rust file ends up.
fn compile_in(dir: &Path, rust_src: &str, bin_name: &str, kept: &Path, libraries: &Libraries) -> Result<PathBuf, String> {
    let rs_path = dir.join("main.rs");
    let bin_path = dir.join(bin_name);
    fs::write(&rs_path, rust_src)
        .map_err(|e| format!("failed to write generated Rust file: {}", e))?;

    let mut cmd = Command::new("rustc");
    let with = |start: &str, path: &Path| {
        let mut arg = std::ffi::OsString::from(start);
        arg.push(path);
        arg
    };
    if let Some(library) = &libraries.numpy {
        cmd.arg("--extern").arg(with("rat_numpy=", library));
    }
    if let Some(files) = &libraries.http {
        let folders: std::collections::BTreeSet<&Path> = files.iter().filter_map(|f| f.parent()).collect();
        for folder in folders {
            cmd.arg("-L").arg(with("dependency=", folder));
            // Older versions of Cargo name only a copy outside of the folder with the others.
            let deps = folder.join("deps");
            if deps.is_dir() {
                cmd.arg("-L").arg(with("dependency=", &deps));
            }
        }
        let is_library = |f: &&PathBuf| f.extension().is_some_and(|e| e == "rlib") && f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("librat_http"));
        if let Some(library) = files.iter().find(is_library) {
            cmd.arg("--extern").arg(with("rat_http=", library));
        }
    }
    let status = cmd
        .args([
            "--edition",
            "2021",
            // The debugger reads variables, which optimised code doesn't always keep in memory.
            if rust_src.contains(crate::codegen::debug::TABLE) { "-Copt-level=0" } else { "-O" },
            "-C",
            "overflow-checks=on",
        ])
        .args(WINDOWS_FLAGS)
        .arg("-o")
        .arg(&bin_path)
        .arg(&rs_path)
        .output();

    let output = match status {
        Ok(o) => o,
        Err(e) => return Err(no_rustc(e)),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "internal error: Rat generated Rust code that didn't compile — this is a Rat bug, please report it. Generated file: {}\n{}",
            kept.display(),
            stderr
        ));
    }

    Ok(bin_path)
}

/// Runs the program `bin`, which was made of the file `script`.
pub fn run_binary(bin: &Path, args: &[String], script: &Path) -> Result<ExitCode, String> {
    let mut command = Command::new(bin);
    if crate::types::debugs() {
        command.env("RAT_DEBUG", "step");
    }
    let status = command
        .args(args)
        // For the messages of `argparse`.
        .env("RAT_SCRIPT", format!("{}\n{}", bin.display(), script.display()))
        .status()
        .map_err(|e| format!("failed to run compiled program: {}", e))?;
    match status.code() {
        Some(0) => Ok(ExitCode::SUCCESS),
        Some(code) => Ok(ExitCode::from((code & 0xff) as u8)),
        None => Ok(ExitCode::FAILURE),
    }
}
