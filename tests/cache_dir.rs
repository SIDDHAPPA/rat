//! Where compiled programs are kept.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

fn new_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rat_cache_test_{}_{}", name, std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a program with only `vars` to find a cache folder with.
fn run(dir: &Path, vars: &[(&str, &Path)]) -> (bool, String) {
    let file = dir.join("hi.rat");
    fs::write(&file, "print(\"hi\")\n").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rat"));
    // `rustc` may be a rustup command, which looks in the home folder too.
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    for (var, folder) in [("RUSTUP_HOME", ".rustup"), ("CARGO_HOME", ".cargo")] {
        if std::env::var_os(var).is_none() && home.join(folder).is_dir() {
            cmd.env(var, home.join(folder));
        }
    }
    for var in ["RAT_CACHE_DIR", "XDG_CACHE_HOME", "HOME"] {
        cmd.env_remove(var);
    }
    let out = cmd.envs(vars.iter().copied()).arg("run").arg(&file).output().unwrap();
    let text = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8_lossy(&text).to_string())
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn set_age(path: &Path, days: u64) {
    let time = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

#[test]
fn uses_a_private_folder_and_removes_old_programs() {
    let dir = new_dir("private");
    let cache = dir.join("cache");
    let vars = [("RAT_CACHE_DIR", cache.as_path())];
    assert_eq!(run(&dir, &vars), (true, "hi\n".to_string()));
    assert_eq!(mode(&cache), 0o700);
    let programs = cache.join("programs");
    let entry = fs::read_dir(&programs).unwrap().next().unwrap().unwrap().path();
    assert_eq!(mode(&entry), 0o700);

    for (name, days) in [("00000000000000aa", 40), ("00000000000000bb", 10), ("notes", 40)] {
        fs::create_dir(programs.join(name)).unwrap();
        fs::write(programs.join(name).join("last-used"), "").unwrap();
        set_age(&programs.join(name).join("last-used"), days);
    }
    // It looked for old programs just now.
    assert!(run(&dir, &vars).0);
    assert!(programs.join("00000000000000aa").exists());
    set_age(&cache.join("last-cleanup"), 2);
    assert!(run(&dir, &vars).0);
    assert!(!programs.join("00000000000000aa").exists());
    assert!(programs.join("00000000000000bb").exists());
    assert!(programs.join("notes").exists());
    assert!(entry.exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn without_a_home_folder() {
    let dir = new_dir("no_home");
    // The shared temp folder of this test.
    let temp = dir.join("tmp");
    fs::create_dir(&temp).unwrap();
    let vars = [("TMPDIR", temp.as_path())];
    assert_eq!(run(&dir, &vars), (true, "hi\n".to_string()));
    let cache = fs::read_dir(&temp).unwrap().next().unwrap().unwrap().path();
    assert!(cache.file_name().unwrap().to_str().unwrap().starts_with("rat-cache-"));
    assert_eq!(mode(&cache), 0o700);

    // Someone else could have put a program in this one.
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o777)).unwrap();
    let (ok, text) = run(&dir, &vars);
    assert!(!ok && text.contains("can be changed by other users"), "{}", text);
    fs::remove_dir_all(&dir).unwrap();
}
