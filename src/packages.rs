//! The package manager: `rat new`, `rat add`, `rat remove`, `rat install` and `rat update`.
//!
//! A package is a folder or git repository with `.rat` files. A program names the ones it needs in
//! `rat.toml`:
//!
//! ```toml
//! [packages]
//! textkit = { git = "https://github.com/someone/textkit", tag = "v1.2.0" }
//! helpers = { path = "../helpers" }
//! ```
//!
//! `rat install` puts those from git in the folder `rat_packages`, and writes the exact commits to
//! `rat.lock`, so that everyone who works on the program gets the same code. Installing only copies
//! files: nothing of a package runs.

use crate::driver::strip_toml_comment;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FOLDER: &str = "rat_packages";
const TOML: &str = "rat.toml";
const LOCK: &str = "rat.lock";
/// The file that says which commit is in a folder of `rat_packages`.
const MARK: &str = ".rat-commit";
const LOCK_START: &str = "# Written by `rat install`. Commit this file: it gives everyone the same packages.\n";

/// Where a package comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Path(String),
    Git { url: String, at: At },
}

/// Which version of a git repository.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    /// The newest one.
    Newest,
    Tag(String),
    Branch(String),
    Commit(String),
}

impl At {
    fn parts(&self) -> Option<(&'static str, &str)> {
        match self {
            At::Newest => None,
            At::Tag(t) => Some(("tag", t)),
            At::Branch(b) => Some(("branch", b)),
            At::Commit(c) => Some(("commit", c)),
        }
    }
}

impl Source {
    /// How it is written in `rat.toml`.
    fn show(&self) -> String {
        match self {
            Source::Path(p) => format!("{{ path = {} }}", quoted(p)),
            Source::Git { url, at } => match at.parts() {
                Some((kind, name)) => format!("{{ git = {}, {} = {} }}", quoted(url), kind, quoted(name)),
                None => format!("{{ git = {} }}", quoted(url)),
            },
        }
    }

    fn is_same(&self, other: &Source) -> bool {
        match (self, other) {
            (Source::Git { url: a, at }, Source::Git { url: b, at: other }) => plain_url(a) == plain_url(b) && at == other,
            _ => self == other,
        }
    }
}

fn plain_url(url: &str) -> &str {
    let url = url.trim_end_matches('/');
    url.strip_suffix(".git").unwrap_or(url)
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// What `rat.toml` says about packages.
#[derive(Default)]
pub struct Manifest {
    /// The name of the program or package itself.
    pub name: Option<String>,
    pub packages: Vec<(String, Source)>,
    /// The Python packages that the program can import, under `[python]`.
    pub python: Vec<String>,
    pub python_program: Option<String>,
}

/// The text in `"..."`.
fn unquoted(value: &str) -> Option<String> {
    let inner = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(match chars.next()? {
                'n' => '\n',
                't' => '\t',
                c @ ('\\' | '"') => c,
                _ => return None,
            }),
            '"' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

/// The parts of `a = "x", b = "y"`. A comma can be in a text.
fn table_parts(inner: &str) -> Vec<&str> {
    let (mut parts, mut start, mut in_text, mut escaped) = (Vec::new(), 0, false, false);
    for (i, c) in inner.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if in_text => escaped = true,
            '"' => in_text = !in_text,
            ',' if !in_text => {
                parts.push(&inner[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    parts.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

fn parse_source(value: &str) -> Result<Source, String> {
    let wanted = "needs `{ git = \"...\" }` or `{ path = \"...\" }`";
    let inner = value.strip_prefix('{').and_then(|v| v.strip_suffix('}')).ok_or(wanted)?;
    let (mut path, mut url, mut at) = (None, None, At::Newest);
    for part in table_parts(inner) {
        let (key, value) = part.split_once('=').ok_or(wanted)?;
        let value = unquoted(value.trim()).ok_or_else(|| format!("needs a text in quotes for `{}`", key.trim()))?;
        let is_first = at == At::Newest;
        match key.trim() {
            "path" => path = Some(value),
            "git" => url = Some(value),
            "tag" if is_first => at = At::Tag(value),
            "branch" if is_first => at = At::Branch(value),
            "commit" | "rev" if is_first => at = At::Commit(value),
            "tag" | "branch" | "commit" | "rev" => return Err("can have only one of `tag`, `branch` and `commit`".to_string()),
            other => return Err(format!("has an unknown part `{}`", other)),
        }
    }
    match (path, url) {
        (Some(path), None) if at == At::Newest => Ok(Source::Path(path)),
        (None, Some(url)) => Ok(Source::Git { url, at }),
        _ => Err(wanted.to_string()),
    }
}

/// Is it a name that `import` can have?
fn check_name(name: &str) -> Result<(), String> {
    let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !is_name || name.contains("__") {
        return Err(format!("`{}` can't be the name of a package: use letters, digits and `_`, as in `import text_kit`", name));
    }
    if crate::modules::is_rat_module(name) {
        return Err(format!("Rat has a module `{}` already, so a package can't have this name", name));
    }
    Ok(())
}

pub fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let file = dir.join(TOML);
    match fs::read_to_string(&file) {
        Ok(text) => parse_manifest(&text).map_err(|e| format!("`{}`: {}", file.display(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
        Err(e) => Err(format!("could not read `{}`: {}", file.display(), e)),
    }
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut manifest = Manifest::default();
    let mut section = String::new();
    for (i, line) in text.lines().enumerate() {
        let line = strip_toml_comment(line).trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if line.is_empty() || !matches!(section.as_str(), "package" | "packages" | "python") {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("line {} isn't `name = value`", i + 1));
        };
        let (key, value) = (key.trim(), value.trim());
        if section == "packages" {
            check_name(key).map_err(|e| format!("line {}: {}", i + 1, e))?;
            if manifest.packages.iter().any(|(n, _)| n == key) {
                return Err(format!("line {}: `{}` is there twice", i + 1, key));
            }
            let source = parse_source(value).map_err(|e| format!("line {}: `{}` {}", i + 1, key, e))?;
            manifest.packages.push((key.to_string(), source));
        } else if section == "python" {
            let wrong = |what: &str| format!("line {}: `{}` needs {}", i + 1, key, what);
            match key {
                "packages" => {
                    let list = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')).ok_or_else(|| wrong("a list in one line, such as `[\"numpy\"]`"))?;
                    for name in table_parts(list).into_iter().map(str::trim).filter(|p| !p.is_empty()) {
                        let name = unquoted(name).ok_or_else(|| wrong("names in quotes"))?;
                        check_python_name(&name).map_err(|e| format!("line {}: {}", i + 1, e))?;
                        manifest.python.push(name);
                    }
                }
                "program" => manifest.python_program = Some(unquoted(value).ok_or_else(|| wrong("a text in quotes"))?),
                _ => return Err(format!("line {}: `[python]` has no `{}`, only `packages` and `program`", i + 1, key)),
            }
        } else if key == "name" {
            manifest.name = unquoted(value);
        }
    }
    Ok(manifest)
}

fn check_python_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return Err(format!("`{}` isn't the name of a Python module, as it is in `import`", name));
    }
    // Rat's own `numpy` has only the usual part, and programs for Rat 1.1.0 use the others of Python.
    if crate::modules::is_rat_module(name) && ![crate::modules::NUMPY, "fractions", "queue"].contains(&name) {
        return Err(format!("Rat has its own `{}`", name));
    }
    Ok(())
}

/// The Python packages that a program can import.
pub struct Python {
    pub packages: Vec<String>,
    /// The Python to run.
    pub program: String,
    /// The folder of the program, whose own `.py` files can be imported too.
    pub folder: String,
}

/// What `rat.toml` says about Python for the program in `base_dir`.
pub fn python(base_dir: &Path) -> Option<Python> {
    let root = project_root(base_dir)?;
    let own = read_manifest(&root).ok()?;
    let mut packages = own.python;
    for folder in all_folders(base_dir) {
        packages.extend(read_manifest(&folder).ok().into_iter().flat_map(|m| m.python));
    }
    if packages.is_empty() {
        return None;
    }
    let full = plain_path(&root.canonicalize().unwrap_or(root));
    let program = match own.python_program {
        Some(p) if p.contains(['/', '\\']) => full.join(p).display().to_string(),
        Some(p) => p,
        None => {
            let own = [".venv", "venv"].iter().flat_map(|v| [full.join(v).join("bin/python"), full.join(v).join("Scripts/python.exe")]).find(|p| p.is_file());
            own.map_or_else(|| if cfg!(windows) { "python" } else { "python3" }.to_string(), |p| p.display().to_string())
        }
    };
    Some(Python { packages, program, folder: full.display().to_string() })
}

/// Windows writes full paths as `\\?\C:\...`, which Python doesn't take everywhere.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

/// Changes the Python packages in the text of a `rat.toml`.
fn change_python(text: &str, packages: &[String]) -> String {
    let list = packages.iter().map(|p| quoted(p)).collect::<Vec<_>>().join(", ");
    change_line(text, "python", "packages", (!packages.is_empty()).then(|| format!("packages = [{}]", list)))
}

/// The folder of the program that `dir` is a part of: the nearest one with a `rat.toml`.
pub fn project_root(dir: &Path) -> Option<PathBuf> {
    let full = dir.canonicalize().ok()?;
    let steps = full.ancestors().position(|d| d.join(TOML).is_file())?;
    // `../..` instead of the full path, which messages would show.
    let mut root = dir.to_path_buf();
    (0..steps).for_each(|_| root.push(".."));
    Some(if steps == 0 { dir.to_path_buf() } else { root })
}

/// Where the package `name` is for the program in `root`. The error says what to do.
fn package_folder(root: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    let manifest = read_manifest(root)?;
    if let Some((_, Source::Path(path))) = manifest.packages.iter().find(|(n, _)| n == name) {
        return Ok(Some(root.join(path)));
    }
    let locked = read_lock(root)?;
    let is_wanted = manifest.packages.iter().any(|(n, _)| n == name);
    if let Some(package) = locked.get(name) {
        if let Some(path) = &package.path {
            return Ok(Some(root.join(path)));
        }
        let folder = root.join(FOLDER).join(name);
        return match installed_commit(&folder) {
            Some(commit) if commit == package.commit => Ok(Some(folder)),
            Some(_) => Err(format!("another version of the package `{}` is installed than `{}` says. Run `rat install`", name, LOCK)),
            None => Err(format!("the package `{}` isn't installed. Run `rat install`", name)),
        };
    }
    if is_wanted {
        return Err(format!("the package `{}` isn't installed. Run `rat install`", name));
    }
    // A package that is being written can use its own name.
    Ok((manifest.name.as_deref() == Some(name)).then(|| root.to_path_buf()))
}

/// The file of `module` if a package has it: `textkit` is `textkit.rat` in the package `textkit`,
/// and `textkit.words` is `words.rat`.
pub fn module_file(base_dir: &Path, module: &str) -> Result<Option<PathBuf>, String> {
    let Some(root) = project_root(base_dir) else { return Ok(None) };
    let (package, rest) = module.split_once('.').unwrap_or((module, ""));
    let Some(folder) = package_folder(&root, package)? else { return Ok(None) };
    if !rest.is_empty() {
        let mut path = folder;
        path.extend(rest.split('.'));
        path.set_extension("rat");
        return Ok(Some(path));
    }
    let main = folder.join("__init__.rat");
    Ok(Some(if main.is_file() { main } else { folder.join(format!("{}.rat", package)) }))
}

/// The folders of all packages of the program in `base_dir`, which can need Rust crates.
pub fn all_folders(base_dir: &Path) -> Vec<PathBuf> {
    let Some(root) = project_root(base_dir) else { return Vec::new() };
    let locked = read_lock(&root).unwrap_or_default();
    let mut names: Vec<String> = locked.into_keys().collect();
    names.extend(read_manifest(&root).unwrap_or_default().packages.into_iter().map(|(n, _)| n));
    names.sort();
    names.dedup();
    let mut out: Vec<PathBuf> = names.iter().filter_map(|n| package_folder(&root, n).ok().flatten()).collect();
    if root != base_dir {
        out.push(root);
    }
    out
}

/// What `rat.lock` says about one package.
#[derive(Clone, Debug, PartialEq)]
struct Locked {
    /// What `rat.toml` asked for.
    source: Source,
    /// The commit, if it is from git.
    commit: String,
    /// The folder, if a package in a folder needs this one.
    path: Option<String>,
}

fn read_lock(root: &Path) -> Result<BTreeMap<String, Locked>, String> {
    let file = root.join(LOCK);
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("could not read `{}`: {}", file.display(), e)),
    };
    let bad = |i: usize| format!("`{}`: line {} is broken. Delete the file and run `rat install`", file.display(), i + 1);
    let mut out = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        let line = strip_toml_comment(line).trim();
        if line.is_empty() || line == "[packages]" {
            continue;
        }
        let (name, value) = line.split_once('=').ok_or_else(|| bad(i))?;
        let name = name.trim();
        check_name(name).map_err(|_| bad(i))?;
        let inner = value.trim().strip_prefix('{').and_then(|v| v.strip_suffix('}')).ok_or_else(|| bad(i))?;
        let (mut commit, mut is_path) = (String::new(), false);
        let mut rest = Vec::new();
        for part in table_parts(inner) {
            match part.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("is", v)) => commit = unquoted(v).filter(|c| is_commit(c)).ok_or_else(|| bad(i))?,
                Some((k, _)) => {
                    is_path |= k == "path";
                    rest.push(part);
                }
                None => return Err(bad(i)),
            }
        }
        if commit.is_empty() != is_path {
            return Err(bad(i));
        }
        let source = parse_source(&format!("{{{}}}", rest.join(", "))).map_err(|_| bad(i))?;
        let path = if let Source::Path(p) = &source { Some(p.clone()) } else { None };
        out.insert(name.to_string(), Locked { source, commit, path });
    }
    Ok(out)
}

fn write_lock(root: &Path, all: &BTreeMap<String, Locked>) -> Result<(), String> {
    let mut text = format!("{}[packages]\n", LOCK_START);
    for (name, p) in all {
        let source = p.source.show();
        let line = match p.path {
            Some(_) => source,
            None => format!("{}, is = {} }}", source.trim_end_matches(" }"), quoted(&p.commit)),
        };
        text.push_str(&format!("{} = {}\n", name, line));
    }
    write_file(&root.join(LOCK), &text)
}

/// Writes a file so that it is never half there.
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let new = path.with_extension(format!("new{}", std::process::id()));
    fs::write(&new, text).and_then(|_| fs::rename(&new, path)).map_err(|e| {
        let _ = fs::remove_file(&new);
        format!("could not write `{}`: {}", path.display(), e)
    })
}

fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn installed_commit(folder: &Path) -> Option<String> {
    fs::read_to_string(folder.join(MARK)).ok().map(|s| s.trim().to_string())
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    // Links in a package could point at files outside of it.
    command.args(["-c", "core.symlinks=false", "-c", "core.autocrlf=false", "-c", "protocol.ext.allow=never", "-c", "advice.detachedHead=false"]);
    command.args(args).current_dir(dir);
    // A hook that runs `rat` has these, and they are about another repository.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(name);
    }
    command.env("GIT_TERMINAL_PROMPT", "0");
    let out = command.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "packages need the program `git`, which isn't installed".to_string(),
        _ => format!("could not run `git`: {}", e),
    })?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A folder that is deleted at the end.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Gets one version of a repository, puts it in `rat_packages` and gives its commit.
fn fetch(root: &Path, name: &str, url: &str, at: &At, locked: Option<&str>) -> Result<String, String> {
    let folder = root.join(FOLDER).join(name);
    if let Some(commit) = locked.filter(|c| installed_commit(&folder).as_deref() == Some(*c)) {
        return Ok(commit.to_string());
    }
    let fail = |e: String| format!("could not get the package `{}` from `{}`: {}", name, url, e);
    let all = root.join(FOLDER);
    fs::create_dir_all(&all).map_err(|e| fail(e.to_string()))?;
    let ignore = all.join(".gitignore");
    if !ignore.exists() {
        fs::write(&ignore, "*\n").map_err(|e| fail(e.to_string()))?;
    }
    let new = Temporary(all.join(format!(".{}-{}", name, std::process::id())));
    fs::create_dir_all(&new.0).map_err(|e| fail(e.to_string()))?;
    let dir = new.0.as_path();
    // A folder in the URL is meant from where `rat.toml` is.
    let full = root.join(url);
    let from = if full.is_dir() { full.canonicalize().map(|p| crate::driver::plain_path(&p)).unwrap_or(url.to_string()) } else { url.to_string() };
    git(dir, &["init", "-q"]).map_err(fail)?;
    let wanted = match (locked, at) {
        (Some(commit), _) => commit.to_string(),
        (_, At::Newest) => "HEAD".to_string(),
        (_, At::Tag(t)) => format!("refs/tags/{}", t),
        (_, At::Branch(b)) => format!("refs/heads/{}", b),
        (_, At::Commit(c)) => c.clone(),
    };
    let commit = match git(dir, &["fetch", "-q", "--depth", "1", "--", &from, &wanted]) {
        Ok(_) => git(dir, &["rev-parse", "FETCH_HEAD^{commit}"]).map_err(fail)?,
        // Not all servers give a commit by its name.
        Err(_) if locked.is_some() || matches!(at, At::Commit(_)) => {
            git(dir, &["fetch", "-q", "--", &from, "+refs/heads/*:refs/remotes/o/*", "+refs/tags/*:refs/tags/*"]).map_err(fail)?;
            git(dir, &["rev-parse", "--verify", "--end-of-options", &format!("{}^{{commit}}", wanted)])
                .map_err(|_| fail(format!("it has no commit `{}`", wanted)))?
        }
        Err(e) => {
            let missing = e.contains("couldn't find remote ref");
            return Err(fail(match at.parts() {
                Some((kind, name)) if missing => format!("it has no {} `{}`", kind, name),
                _ => e,
            }));
        }
    };
    if !is_commit(&commit) || locked.is_some_and(|c| c != commit) {
        return Err(fail("it gave another commit than the one asked for".to_string()));
    }
    git(dir, &["checkout", "-q", "--detach", &commit]).map_err(fail)?;
    fs::remove_dir_all(dir.join(".git")).map_err(|e| fail(e.to_string()))?;
    if !dir.join("__init__.rat").is_file() && !dir.join(format!("{}.rat", name)).is_file() {
        let has_files = fs::read_dir(dir).is_ok_and(|mut d| d.any(|f| f.is_ok_and(|f| f.path().extension().is_some_and(|e| e == "rat"))));
        if !has_files {
            return Err(fail(format!("it isn't a Rat package: it has no `{}.rat`", name)));
        }
    }
    fs::write(dir.join(MARK), format!("{}\n", commit)).map_err(|e| fail(e.to_string()))?;
    remove_installed(&folder)?;
    fs::rename(dir, &folder).map_err(|e| fail(e.to_string()))?;
    Ok(commit)
}

/// Deletes a folder that `rat install` made. Others stay.
fn remove_installed(folder: &Path) -> Result<(), String> {
    if !folder.exists() {
        return Ok(());
    }
    if installed_commit(folder).is_none() {
        return Err(format!("`{}` wasn't made by `rat install`. Move it away first", folder.display()));
    }
    fs::remove_dir_all(folder).map_err(|e| format!("could not delete `{}`: {}", folder.display(), e))
}

/// Which packages get their newest version.
enum Renew<'a> {
    None,
    All,
    Only(&'a str),
}

/// Installs all packages of the program in `root`, and those that they need.
fn install(root: &Path, renew: Renew, must_be_locked: bool) -> Result<BTreeMap<String, Locked>, String> {
    let manifest = read_manifest(root)?;
    let old = read_lock(root)?;
    let mut new: BTreeMap<String, Locked> = BTreeMap::new();
    // The package that asks for it, and the folder that a path is meant from.
    let mut todo: VecDeque<(String, Source, String, PathBuf)> = VecDeque::new();
    let own: Vec<String> = manifest.packages.iter().map(|(n, _)| n.clone()).collect();
    for (name, source) in manifest.packages {
        todo.push_back((name, source, String::new(), PathBuf::new()));
    }
    let mut asked: BTreeMap<String, (Source, String)> = BTreeMap::new();
    while let Some((name, source, by, dir)) = todo.pop_front() {
        // Paths are kept as seen from the program.
        let source = match source {
            Source::Path(p) if !by.is_empty() => Source::Path(dir.join(p).to_string_lossy().replace('\\', "/")),
            source => source,
        };
        if let Some((known, first)) = asked.get(&name) {
            // What the program itself says counts.
            if !own.contains(&name) && !known.is_same(&source) {
                return Err(format!(
                    "`{}` and `{}` need different versions of the package `{}`. Choose one in your own `{}`: `{} = {}`",
                    first, by, name, TOML, name, known.show()
                ));
            }
            continue;
        }
        asked.insert(name.clone(), (source.clone(), by));
        let folder = match &source {
            Source::Path(path) => {
                let folder = root.join(path);
                if !folder.is_dir() {
                    return Err(format!("the package `{}` isn't there: `{}` is no folder", name, folder.display()));
                }
                new.insert(name.clone(), Locked { source: source.clone(), commit: String::new(), path: Some(path.clone()) });
                PathBuf::from(path)
            }
            Source::Git { url, at } => {
                let is_renewed = match renew {
                    Renew::None => false,
                    Renew::All => true,
                    Renew::Only(n) => n == name,
                };
                let locked = old.get(&name).filter(|p| p.source.is_same(&source) && !is_renewed).map(|p| p.commit.as_str());
                if locked.is_none() && must_be_locked {
                    return Err(format!("`{}` doesn't fit `{}`: it has no commit for `{}`. Run `rat install` without `--locked`", LOCK, TOML, name));
                }
                let commit = fetch(root, &name, url, at, locked)?;
                new.insert(name.clone(), Locked { source: source.clone(), commit, path: None });
                Path::new(FOLDER).join(&name)
            }
        };
        for (needed, from) in read_manifest(&root.join(&folder))?.packages {
            if let (Source::Path(_), Source::Git { .. }) = (&from, &source) {
                return Err(format!("the package `{}` needs `{}` from a folder, which only its author has", name, needed));
            }
            todo.push_back((needed, from, name.clone(), folder.clone()));
        }
    }
    if new != old {
        if must_be_locked {
            return Err(format!("`{}` doesn't fit `{}`. Run `rat install` without `--locked`", LOCK, TOML));
        }
        write_lock(root, &new)?;
    }
    // Those that nothing needs now.
    for name in old.keys().filter(|n| new.get(*n).is_none_or(|p| p.path.is_some())) {
        let folder = root.join(FOLDER).join(name);
        if installed_commit(&folder).is_some() {
            remove_installed(&folder)?;
        }
    }
    Ok(new)
}

/// Puts `name = source` in `[packages]`, or takes `name` out. All else in the file stays.
fn change_manifest(text: &str, name: &str, source: Option<&Source>) -> String {
    change_line(text, "packages", name, source.map(|s| format!("{} = {}", name, s.show())))
}

/// Puts the line `new` for `name` in the `section`, or takes it out.
fn change_line(text: &str, section: &str, name: &str, new: Option<String>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let section_of = |line: &str| {
        let line = strip_toml_comment(line).trim();
        (line.starts_with('[') && line.ends_with(']')).then(|| line[1..line.len() - 1].trim().to_string())
    };
    let start = lines.iter().position(|l| section_of(l).as_deref() == Some(section));
    let Some(start) = start else {
        if let Some(new) = new {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.extend([format!("[{}]", section), new]);
        }
        return lines.join("\n") + "\n";
    };
    let end = (start + 1..lines.len()).find(|i| section_of(&lines[*i]).is_some()).unwrap_or(lines.len());
    let is_it = |l: &String| strip_toml_comment(l).split_once('=').is_some_and(|(k, _)| k.trim() == name);
    let old = (start + 1..end).find(|i| is_it(&lines[*i]));
    match (old, new) {
        (Some(i), Some(new)) => lines[i] = new,
        (Some(i), None) => {
            lines.remove(i);
        }
        (None, Some(new)) => {
            let after = (start..end).rev().find(|i| !lines[*i].trim().is_empty()).unwrap_or(start);
            lines.insert(after + 1, new);
        }
        (None, None) => {}
    }
    lines.join("\n") + "\n"
}

/// Changes `rat.toml` and installs. If that fails, `rat.toml` is as before.
fn change_and_install(root: &Path, name: &str, source: Option<&Source>) -> Result<BTreeMap<String, Locked>, String> {
    let file = root.join(TOML);
    let before = match fs::read_to_string(&file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("could not read `{}`: {}", file.display(), e)),
    };
    write_file(&file, &change_manifest(before.as_deref().unwrap_or(""), name, source))?;
    install(root, Renew::Only(name), false).inspect_err(|_| {
        let _ = match &before {
            Some(text) => write_file(&file, text),
            None => fs::remove_file(&file).map_err(|e| e.to_string()),
        };
    })
}

pub const USAGE: &str = "    rat new <name>                   Make a folder with a new program
    rat add <git-url or folder>      Add a package: [--name n] [--tag t | --branch b | --commit c]
    rat add --python <name>          Let the program import a package of the installed Python
    rat remove <name>                Take a package out
    rat install [--locked]           Get all packages that `rat.toml` names
    rat update [name]                Get newer versions of the packages
";

/// Runs one of the commands. Gives what to print.
pub fn run(command: &str, args: &[String]) -> Result<String, String> {
    let here = Path::new(".");
    let root = project_root(here).unwrap_or_else(|| here.to_path_buf());
    let mut plain: Vec<&str> = Vec::new();
    let mut options: BTreeMap<&str, &str> = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let known: &[&str] = match command {
            "add" => &["--name", "--tag", "--branch", "--commit"],
            _ => &[],
        };
        if known.contains(&arg) {
            let value = args.get(i + 1).filter(|v| !v.starts_with('-') && !v.is_empty());
            options.insert(arg, value.ok_or_else(|| format!("`{}` needs a value", arg))?);
            i += 1;
        } else if arg == "--locked" && command == "install" || arg == "--python" && command == "add" {
            options.insert(arg, "");
        } else if arg.starts_with('-') {
            return Err(format!("`rat {}` has no option `{}`", command, arg));
        } else {
            plain.push(arg);
        }
        i += 1;
    }
    let is_ok = match command {
        "install" => plain.is_empty(),
        "update" => plain.len() < 2,
        _ => plain.len() == 1,
    };
    if !is_ok {
        let line = USAGE.lines().find(|l| l.trim().starts_with(&format!("rat {}", command))).unwrap_or_default();
        return Err(format!("wrong arguments. Usage:\n{}", line));
    }
    let list = |all: &BTreeMap<String, Locked>| {
        let show = |(name, p): (&String, &Locked)| match (&p.path, &p.source) {
            (Some(path), _) => format!("  {} (folder {})\n", name, path),
            (None, Source::Git { at, .. }) => {
                let at = at.parts().filter(|(k, _)| *k != "commit").map(|(k, n)| format!("{} {}, ", k, n)).unwrap_or_default();
                format!("  {} ({}commit {})\n", name, at, &p.commit[..10])
            }
            _ => String::new(),
        };
        all.iter().map(show).collect::<String>()
    };
    match command {
        "new" => new_project(plain[0]),
        "add" if options.contains_key("--python") => {
            if options.len() > 1 {
                return Err("`--python` can't be used with other options".to_string());
            }
            let name = plain[0];
            check_python_name(name)?;
            let mut all = read_manifest(&root)?.python;
            if !all.iter().any(|p| p == name) {
                all.push(name.to_string());
            }
            save_python(&root, &all)?;
            let python = python(&root).ok_or_else(|| format!("could not read `{}`", TOML))?;
            let has_it = Command::new(&python.program)
                .args(["-c", "import sys, importlib.util as u; sys.path.insert(0, sys.argv[2]); sys.exit(0 if u.find_spec(sys.argv[1]) else 1)", name, &python.folder])
                .output();
            let note = match has_it {
                Ok(o) if o.status.success() => String::new(),
                Ok(_) => format!("`{}` doesn't have it yet. To install it: {} -m pip install {}\n", python.program, python.program, name),
                Err(_) => format!("There is no program `{}`: install Python first.\n", python.program),
            };
            Ok(format!("Added the Python package `{}`. Use it with `import {}`.\n{}", name, name, note))
        }
        "add" => {
            let from = plain[0].trim_end_matches('/');
            let is_folder = Path::new(from).is_dir() && !Path::new(from).join(".git").exists() && options.keys().all(|k| *k == "--name");
            let kinds = ["--tag", "--branch", "--commit"].iter().filter(|k| options.contains_key(*k)).count();
            if kinds > 1 {
                return Err("use only one of `--tag`, `--branch` and `--commit`".to_string());
            }
            let is_url = from.contains("://") || from.contains('@') || Path::new(from).is_dir();
            if !is_url {
                return Err(format!("`{}` is no folder and no address of a git repository, such as `https://github.com/someone/textkit`", from));
            }
            let last = plain_url(from).rsplit(['/', ':', '\\']).next().unwrap_or_default();
            let name = options.get("--name").map_or_else(|| last.replace('-', "_"), |n| n.to_string());
            check_name(&name)?;
            if read_manifest(&root)?.name.as_deref() == Some(&name) {
                return Err(format!("this program has the name `{}` itself", name));
            }
            let source = match is_folder {
                true => Source::Path(from_root(&root, from)),
                false => {
                    let at = match (options.get("--tag"), options.get("--branch"), options.get("--commit")) {
                        (Some(t), ..) => At::Tag(t.to_string()),
                        (_, Some(b), _) => At::Branch(b.to_string()),
                        (.., Some(c)) if is_commit(c) => At::Commit(c.to_string()),
                        (.., Some(_)) => return Err("`--commit` needs the full name of the commit, with 40 characters".to_string()),
                        _ => At::Newest,
                    };
                    let url = if Path::new(from).is_dir() { from_root(&root, from) } else { from.to_string() };
                    Source::Git { url, at }
                }
            };
            let all = change_and_install(&root, &name, Some(&source))?;
            Ok(format!("Added `{}`. Use it with `import {}`.\n{}", name, name, list(&all)))
        }
        "remove" => {
            let mut python = read_manifest(&root)?.python;
            if python.iter().any(|p| p == plain[0]) {
                python.retain(|p| p != plain[0]);
                save_python(&root, &python)?;
                return Ok(format!("Removed the Python package `{}`.\n", plain[0]));
            }
            if !read_manifest(&root)?.packages.iter().any(|(n, _)| n == plain[0]) {
                return Err(format!("`{}` has no package `{}`", TOML, plain[0]));
            }
            let all = change_and_install(&root, plain[0], None)?;
            let still = if all.contains_key(plain[0]) { " Another package still needs it." } else { "" };
            Ok(format!("Removed `{}`.{}\n", plain[0], still))
        }
        _ => {
            if !root.join(TOML).is_file() {
                return Err(format!("there is no `{}` here. `rat add` makes one", TOML));
            }
            let renew = match (command, plain.first()) {
                ("update", Some(name)) if !read_lock(&root)?.contains_key(*name) => {
                    return Err(format!("the package `{}` isn't installed", name));
                }
                ("update", Some(name)) => Renew::Only(name),
                ("update", None) => Renew::All,
                _ => Renew::None,
            };
            let all = install(&root, renew, options.contains_key("--locked"))?;
            Ok(match all.len() {
                0 => "This program needs no packages.\n".to_string(),
                _ => format!("Installed:\n{}", list(&all)),
            })
        }
    }
}

fn save_python(root: &Path, packages: &[String]) -> Result<(), String> {
    let file = root.join(TOML);
    let before = match fs::read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("could not read `{}`: {}", file.display(), e)),
    };
    write_file(&file, &change_python(&before, packages))
}

/// A folder as seen from the one with `rat.toml`.
fn from_root(root: &Path, folder: &str) -> String {
    let steps = root.components().filter(|c| matches!(c, std::path::Component::ParentDir)).count();
    let folder = folder.replace('\\', "/");
    if steps == 0 || Path::new(&folder).is_absolute() {
        return folder;
    }
    // The folders between the two.
    let here = Path::new(".").canonicalize().unwrap_or_default();
    let names: Vec<String> = here.components().rev().take(steps).map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    names.into_iter().rev().chain([folder]).collect::<Vec<_>>().join("/")
}

fn new_project(name: &str) -> Result<String, String> {
    check_name(name)?;
    let dir = Path::new(name);
    if dir.exists() {
        return Err(format!("`{}` is there already", name));
    }
    let files = [
        (TOML, format!("[package]\nname = {}\nversion = \"0.1.0\"\n", quoted(name))),
        ("main.rat", format!("from {0} import greeting\n\n\ndef main():\n    print(greeting(\"world\"))\n\n\nif __name__ == \"__main__\":\n    main()\n", name)),
        (&*format!("{}.rat", name), "def greeting(name: str) -> str:\n    return f\"Hello, {name}!\"\n".to_string()),
        (&*format!("test_{}.rat", name), format!("from {} import greeting\n\n\ndef test_greeting():\n    assert greeting(\"Ann\") == \"Hello, Ann!\"\n", name)),
        (".gitignore", format!("{}/\n", FOLDER)),
    ]
    .map(|(file, text)| (dir.join(file), text));
    fs::create_dir(dir).map_err(|e| format!("could not make `{}`: {}", name, e))?;
    for (file, text) in files {
        write_file(&file, &text)?;
    }
    Ok(format!("Made `{0}`. Try it:\n\n    cd {0}\n    rat run main.rat\n    rat test\n", name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_its_own_line() {
        let text = "[package]\nname = \"a\" # mine\n\n[packages]\nx = { path = \"../x\" }\n\n[dependencies]\nrand = \"0.8\"\n";
        let source = Source::Git { url: "https://example.com/y".to_string(), at: At::Tag("v1".to_string()) };
        let added = change_manifest(text, "y", Some(&source));
        assert!(added.contains("x = { path = \"../x\" }\ny = { git = \"https://example.com/y\", tag = \"v1\" }\n\n[dep"));
        assert_eq!(change_manifest(&added, "y", None), text);
        assert_eq!(parse_manifest(&added).unwrap().packages[1], ("y".to_string(), source));
    }

    #[test]
    fn refuses_wrong_lines() {
        for line in ["x = \"1.0\"", "json = { path = \"a\" }", "a-b = { path = \"a\" }", "x = { git = \"a\", tag = \"b\", branch = \"c\" }", "x = { path = \"a\", tag = \"b\" }", "x"] {
            assert!(parse_manifest(&format!("[packages]\n{}\n", line)).is_err(), "{}", line);
        }
    }
}
