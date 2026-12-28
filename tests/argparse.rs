use std::path::Path;
use std::process::Command;

/// Runs the program `name` with each line of its `.args` file. The `.out` file has what Python
/// prints (see `expected.py`).
fn check(name: &str) {
    let source = Path::new("tests/argparse").join(format!("{}.rat", name));
    let read = |ending| std::fs::read_to_string(source.with_extension(ending)).unwrap().replace('\r', "");
    let dir = std::env::temp_dir().join(format!("rat_argparse_{}_{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join(format!("{}{}", name, std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_rat")).arg("build").arg(&source).arg("-o").arg(&program).output().unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut got = String::new();
    for line in read("args").lines() {
        let (width, words) = line.split_once(' ').unwrap();
        let words = words.split('|').filter(|_| !words.is_empty());
        let run = Command::new(&program).args(words).env("COLUMNS", width).output().unwrap();
        let (out, err) = (String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
        got += &format!("$ {}\n{}{}= {}\n", line, out, err, run.status.code().unwrap());
    }
    let _ = std::fs::remove_dir_all(&dir);
    let (got, wanted) = (got.replace('\r', ""), read("out"));
    // Shows the first command line that differs, not the whole file.
    for (got, wanted) in got.split("\n$ ").zip(wanted.split("\n$ ")) {
        assert_eq!(got, wanted, "{}", name);
    }
    assert_eq!(got.len(), wanted.len(), "{}", name);
}

#[test]
fn commands_with_functions() {
    check("todo");
    check("commands");
}

#[test]
fn actions_and_groups() {
    check("actions");
}

#[test]
fn types_and_defaults() {
    check("defaults");
    check("types");
}
