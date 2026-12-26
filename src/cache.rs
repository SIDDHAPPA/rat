//! Where compiled programs are kept between runs.
//!
//! Programs in the cache are run without being compiled again, so nobody else may be able to put
//! one there. The cache is in the user's own cache folder, not in a temp folder that all users of
//! a computer share.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Programs that weren't run for this long are removed.
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The file in an entry whose age says when it was last used.
const USED: &str = "last-used";

/// The folder for the program `key` in the part `kind` of the cache. Makes it if needed.
pub fn entry(kind: &str, key: &str) -> Result<PathBuf, String> {
    let root = root()?;
    remove_old(&root);
    let dir = root.join(kind).join(key);
    make_private_dir(&dir)
        .and_then(|_| fs::write(dir.join(USED), ""))
        .map_err(|e| format!("failed to create the cache folder `{}`: {}", dir.display(), e))?;
    Ok(dir)
}

fn root() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = var("RAT_CACHE_DIR") {
        make_private_dir(&dir)
            .map_err(|e| format!("can't use RAT_CACHE_DIR `{}`: {}", dir.display(), e))?;
        return Ok(dir);
    }
    let user_dir = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Caches"))
    } else {
        // A relative path is invalid here, says the XDG specification.
        let xdg = var("XDG_CACHE_HOME").filter(|d| d.is_absolute());
        xdg.or_else(|| var("HOME").map(|h| h.join(".cache")))
    };
    if let Some(dir) = user_dir.filter(|d| d.is_absolute()).map(|d| d.join("rat")) {
        if make_private_dir(&dir).is_ok() && is_writable(&dir) {
            return Ok(dir);
        }
    }
    // Some build machines and services have no home folder.
    private_temp_dir().map_err(|e| {
        format!("no folder for compiled programs: {} (set RAT_CACHE_DIR to a folder of yours)", e)
    })
}

/// Makes `dir` and the folders above it. New ones can only be used by this user.
fn make_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!("probe-{}", std::process::id()));
    let ok = fs::write(&probe, "").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// A folder in the shared temp folder that belongs to this user and that no one else can use.
#[cfg(unix)]
fn private_temp_dir() -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let temp = std::env::temp_dir();
    let make = |dir: &Path| fs::DirBuilder::new().mode(0o700).create(dir);
    // The owner of a new folder is this user.
    let mut n = 0;
    let user = loop {
        let probe = temp.join(format!("rat-user-{}-{}", std::process::id(), n));
        match make(&probe) {
            Ok(()) => {
                let user = fs::symlink_metadata(&probe).map(|m| m.uid());
                let _ = fs::remove_dir(&probe);
                break user?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(e),
        }
    };
    let dir = temp.join(format!("rat-cache-{}", user));
    match make(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(&dir)?;
    if meta.is_dir() && meta.uid() == user && meta.mode() & 0o077 == 0 {
        Ok(dir)
    } else {
        Err(io::Error::other(format!("`{}` can be changed by other users", dir.display())))
    }
}

/// The temp folder of Windows belongs to one user.
#[cfg(not(unix))]
fn private_temp_dir() -> io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("rat-cache");
    make_private_dir(&dir)?;
    Ok(dir)
}

fn age(path: &Path) -> Option<Duration> {
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    SystemTime::now().duration_since(modified).ok()
}

/// Removes programs that weren't used for a long time. Looks for them once a day.
fn remove_old(root: &Path) {
    let stamp = root.join("last-cleanup");
    if stamp.exists() && age(&stamp).is_none_or(|a| a < DAY) {
        return;
    }
    if fs::write(&stamp, "").is_err() {
        return;
    }
    for kind in ["programs", "crates"] {
        let Ok(entries) = fs::read_dir(root.join(kind)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let is_key = name.len() == 16
                && name.to_str().is_some_and(|n| n.bytes().all(|b| b.is_ascii_hexdigit()));
            let dir = entry.path();
            if is_key && age(&dir.join(USED)).is_some_and(|a| a > KEEP) {
                let _ = fs::remove_dir_all(&dir);
            }
        }
    }
}
