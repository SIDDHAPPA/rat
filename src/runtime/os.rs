
// ---- Files and folders, for `import os` and `import pathlib` ----

fn rat_os_make_dir(path: String, parents: bool, exist_ok: bool) {
    let made = if parents {
        let p = std::path::Path::new(&path);
        let above = p.parent().filter(|a| !a.as_os_str().is_empty());
        above.map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::create_dir(p))
    } else {
        std::fs::create_dir(&path)
    };
    if let Err(e) = made {
        if e.kind() == std::io::ErrorKind::AlreadyExists && exist_ok && std::path::Path::new(&path).is_dir() {
            return;
        }
        std::panic::resume_unwind(rat_io_err(e, &path));
    }
}

fn rat_os_rmdir(path: String) {
    rat_ok(std::fs::remove_dir(&path).map_err(|e| rat_io_err(e, &path)))
}

fn rat_os_unlink(path: String) {
    rat_os_remove(&path)
}

fn rat_os_touch(path: String) {
    let made = std::fs::OpenOptions::new().append(true).create(true).open(&path);
    rat_ok(made.map(|_| ()).map_err(|e| rat_io_err(e, &path)))
}

fn rat_os_rename(from: String, to: String) {
    rat_flush_files();
    if let Err(e) = std::fs::rename(&from, &to) {
        let both = rat_io_err(e, &from);
        std::panic::resume_unwind(both);
    }
}

fn rat_os_getcwd() -> String {
    std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| ".".to_string())
}

fn rat_os_chdir(path: String) {
    rat_flush_files();
    rat_ok(std::env::set_current_dir(&path).map_err(|e| rat_io_err(e, &path)))
}

fn rat_os_getpid() -> i64 {
    std::process::id() as i64
}

fn rat_os_cpu_count() -> i64 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as i64)
}

fn rat_os_env() -> RatDict<String, String> {
    std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect()
}

fn rat_os_home() -> String {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| "/".to_string())
}

fn rat_os_path_exists(path: String) -> bool {
    rat_os_exists(&path)
}

fn rat_os_isfile(path: String) -> bool {
    rat_flush_files();
    std::path::Path::new(&path).is_file()
}

fn rat_os_isdir(path: String) -> bool {
    std::path::Path::new(&path).is_dir()
}

fn rat_os_getsize(path: String) -> i64 {
    rat_flush_files();
    rat_ok(std::fs::metadata(&path).map(|m| m.len() as i64).map_err(|e| rat_io_err(e, &path)))
}

fn rat_os_getmtime(path: String) -> f64 {
    rat_flush_files();
    let time = rat_ok(std::fs::metadata(&path).and_then(|m| m.modified()).map_err(|e| rat_io_err(e, &path)));
    time.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// The full path without links. What doesn't exist stays as it is written.
fn rat_os_realpath(path: String) -> String {
    let full = std::env::current_dir().unwrap_or_default().join(&path);
    let mut known = std::path::PathBuf::from("/");
    let parts: Vec<_> = full.components().collect();
    for part in &parts {
        match part {
            std::path::Component::ParentDir => drop(known.pop()),
            std::path::Component::Normal(n) => {
                known.push(n);
                if let Ok(real) = std::fs::canonicalize(&known) {
                    known = real;
                }
            }
            _ => {}
        }
    }
    known.to_string_lossy().into_owned()
}

/// The folders and the other files in `path`.
fn rat_os_entries(path: String) -> (Vec<String>, Vec<String>) {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    // `os.walk` skips what it can't read.
    for e in std::fs::read_dir(&path).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // A link to a folder counts as a folder.
        if e.path().is_dir() { dirs.push(name) } else { files.push(name) }
    }
    (dirs, files)
}

/// Does `name` fit the pattern with `*`, `?` and `[...]`?
fn rat_os_match(name: String, pattern: String) -> bool {
    fn fits(n: &[char], p: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|i| fits(&n[i..], &p[1..])),
            Some('?') => !n.is_empty() && fits(&n[1..], &p[1..]),
            Some('[') => {
                let not = matches!(p.get(1), Some('!'));
                let start = 1 + not as usize;
                let Some(end) = p.iter().skip(start + 1).position(|c| *c == ']').map(|i| i + start + 1) else {
                    return n.first() == Some(&'[') && fits(&n[1..], &p[1..]);
                };
                let Some(c) = n.first() else { return false };
                let (mut i, mut found) = (start, false);
                while i < end {
                    if i + 2 < end && p[i + 1] == '-' {
                        found |= p[i] <= *c && *c <= p[i + 2];
                        i += 3;
                    } else {
                        found |= p[i] == *c;
                        i += 1;
                    }
                }
                found != not && fits(&n[1..], &p[end + 1..])
            }
            Some(c) => n.first() == Some(c) && fits(&n[1..], &p[1..]),
        }
    }
    let (n, p): (Vec<char>, Vec<char>) = (name.chars().collect(), pattern.chars().collect());
    fits(&n, &p)
}

fn rat_os_glob(path: String, pattern: String) -> Vec<String> {
    fn find(dir: &str, parts: &[&str], out: &mut Vec<String>) {
        let Some((first, rest)) = parts.split_first() else { return };
        let inside = |name: &str| if dir.ends_with('/') { format!("{}{}", dir, name) } else { format!("{}/{}", dir, name) };
        if *first == "**" {
            if rest.is_empty() {
                out.push(dir.to_string());
            }
            find(dir, rest, out);
        }
        let mut names: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            if *first == "**" {
                // Doesn't follow links, which could go in circles.
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    find(&inside(&name), parts, out);
                }
            } else if rat_os_match(name.clone(), first.to_string()) {
                if rest.is_empty() {
                    out.push(inside(&name));
                } else if e.path().is_dir() {
                    find(&inside(&name), rest, out);
                }
            }
        }
    }
    rat_flush_files();
    let parts: Vec<&str> = pattern.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    let mut out = Vec::new();
    find(&path, &parts, &mut out);
    out
}
