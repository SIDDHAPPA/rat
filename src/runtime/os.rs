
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
    let text = |s: std::ffi::OsString| s.to_string_lossy().into_owned();
    // Windows ignores the case of the names, which Python shows in capitals.
    let name = |s| if cfg!(windows) { text(s).to_uppercase() } else { text(s) };
    std::env::vars_os().map(|(k, v)| (name(k), text(v))).collect()
}

fn rat_os_home() -> String {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var(var).unwrap_or_else(|_| if cfg!(windows) { "~" } else { "/" }.to_string())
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
    let mut known = std::path::PathBuf::new();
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
            std::path::Component::CurDir => {}
            start => known.push(start),
        }
    }
    let text = known.to_string_lossy().into_owned();
    if !cfg!(windows) {
        return text;
    }
    // Windows gives full paths in a long form: `\\?\C:\x` or `\\?\UNC\server\x`.
    match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{}", share),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    }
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
    rat_os_find(path, pattern, true)
}

/// Like `rat_os_glob`, but names that start with a dot need a pattern that does so too.
fn rat_os_glob_shown(path: String, pattern: String) -> Vec<String> {
    rat_os_find(path, pattern, false)
}

fn rat_os_find(path: String, pattern: String, with_hidden: bool) -> Vec<String> {
    fn find(dir: &str, parts: &[&str], with_hidden: bool, out: &mut Vec<String>) {
        let Some((first, rest)) = parts.split_first() else { return };
        let between = if dir.ends_with(std::path::is_separator) { "" } else { std::path::MAIN_SEPARATOR_STR };
        let inside = |name: &str| format!("{}{}{}", dir, between, name);
        if *first == "**" {
            if rest.is_empty() {
                out.push(dir.to_string());
            }
            find(dir, rest, with_hidden, out);
        }
        let mut names: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let name = e.file_name().to_string_lossy().into_owned();
            if !with_hidden && name.starts_with('.') && !first.starts_with('.') {
                continue;
            }
            if *first == "**" {
                // Doesn't follow links, which could go in circles.
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    find(&inside(&name), parts, with_hidden, out);
                }
            } else if fits(&name, first) {
                if rest.is_empty() {
                    out.push(inside(&name));
                } else if e.path().is_dir() {
                    find(&inside(&name), rest, with_hidden, out);
                }
            }
        }
    }
    fn fits(name: &str, pattern: &str) -> bool {
        if cfg!(windows) {
            return rat_os_match(name.to_lowercase(), pattern.to_lowercase());
        }
        rat_os_match(name.to_string(), pattern.to_string())
    }
    rat_flush_files();
    let parts: Vec<&str> = pattern.split(std::path::is_separator).filter(|p| !p.is_empty() && *p != ".").collect();
    let mut out = Vec::new();
    find(&path, &parts, with_hidden, &mut out);
    out
}

/// Random bytes from the system, which nobody can guess.
fn rat_os_random(size: i64) -> RatBytes {
    let Ok(size) = usize::try_from(size) else {
        rat_raise("ValueError", "negative argument not allowed".to_string());
    };
    let mut out = vec![0; size];
    #[cfg(unix)]
    {
        use std::io::Read;
        let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut out));
        read.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, "/dev/urandom")));
    }
    #[cfg(windows)]
    {
        #[link(name = "advapi32")]
        extern "system" {
            #[link_name = "SystemFunction036"]
            fn fill_random(out: *mut u8, size: u32) -> u8;
        }
        for part in out.chunks_mut(1 << 20) {
            if unsafe { fill_random(part.as_mut_ptr(), part.len() as u32) } == 0 {
                rat_raise("OSError", "the system gives no random numbers".to_string());
            }
        }
    }
    rat_bytes(out)
}
