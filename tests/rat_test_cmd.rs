use std::fs;
use std::process::Command;

#[test]
fn rat_test_and_fmt_commands() {
    let bin = env!("CARGO_BIN_EXE_rat");
    let dir = std::env::temp_dir().join("rat_toolchain_test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let test_file = dir.join("test_math.rat");
    fs::write(
        &test_file,
        "def test_add():\n    assert 2 + 2 == 4\n\n\ndef test_fail():\n    assert 1 == 2, \"nope\"\n",
    )
    .unwrap();

    // fmt --check passes on already formatted file
    let fmt_ok = Command::new(bin)
        .args(["fmt", "--check"])
        .arg(&test_file)
        .output()
        .unwrap();
    assert!(
        fmt_ok.status.success(),
        "fmt --check failed: {}",
        String::from_utf8_lossy(&fmt_ok.stderr)
    );

    // rat test catches failing test and reports both pass and fail
    let test_out = Command::new(bin)
        .arg("test")
        .arg(&test_file)
        .output()
        .unwrap();
    assert!(!test_out.status.success(), "expected failure exit code");
    let stdout = String::from_utf8_lossy(&test_out.stdout);
    let stderr = String::from_utf8_lossy(&test_out.stderr);
    assert!(stdout.contains("test test_add ... ok"), "{}", stdout);
    assert!(stdout.contains("test test_fail ... FAILED"), "{}", stdout);
    assert!(stdout.contains("1 passed; 1 failed"), "{}", stdout);
    assert!(stderr.contains("AssertionError: nope"), "{}", stderr);

    let _ = fs::remove_dir_all(&dir);
}

/// A fresh directory for one test, removed again when the test passes.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rat_{}_{}", name, std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> std::path::PathBuf {
        let p = self.0.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn rat(args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rat"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn missing_paths_are_errors() {
    for args in [
        &["fmt", "no_such_file.rat"][..],
        &["fmt", "--check", "no_such_file.rat"],
        &["test", "no_such_dir"],
    ] {
        let (ok, _, stderr) = rat(args);
        assert!(!ok, "{:?} should fail", args);
        assert!(stderr.contains("could not read `no_such_"), "{}", stderr);
    }
}

#[test]
fn runs_async_and_value_returning_tests() {
    let dir = TempDir::new("test_kinds");
    let f = dir.write(
        "test_kinds.rat",
        "def test_value() -> int:\n    return 1\n\n\nasync def test_async():\n    sleep_ms(1)\n    assert 1 == 2, \"ran\"\n",
    );
    let (ok, stdout, stderr) = rat(&["test", f.to_str().unwrap()]);
    assert!(!ok);
    assert!(stdout.contains("test test_value ... ok"), "{}{}", stdout, stderr);
    assert!(stdout.contains("test test_async ... FAILED"), "{}{}", stdout, stderr);
    assert!(stdout.contains("1 passed; 1 failed"), "{}", stdout);
}

#[test]
fn test_with_parameters_is_an_error() {
    let dir = TempDir::new("test_params");
    let f = dir.write("test_params.rat", "def test_p(x: int):\n    assert x == 1\n");
    let (ok, _, stderr) = rat(&["test", f.to_str().unwrap()]);
    assert!(!ok);
    assert!(
        stderr.contains("test function `test_p` can't take parameters"),
        "{}",
        stderr
    );
}

#[test]
fn rebuilds_when_any_file_of_a_path_crate_changes() {
    let dir = TempDir::new("path_crate");
    dir.write(
        "dep/Cargo.toml",
        "[package]\nname = \"rat_stale_dep\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    dir.write("dep/src/lib.rs", "mod m;\npub use m::v;\n");
    let main = dir.write(
        "main.rat",
        "use rat_stale_dep = { path = \"dep\" }\nextern def v() -> int = \"rat_stale_dep::v\"\nprint(v())\n",
    );
    for want in ["7001", "9001"] {
        dir.write("dep/src/m.rs", &format!("pub fn v() -> i64 {{ {} }}\n", want));
        let (ok, stdout, stderr) = rat(&["run", main.to_str().unwrap()]);
        assert!(ok, "{}", stderr);
        assert_eq!(stdout.trim(), want);
    }
}

#[test]
fn examples_are_formatted() {
    let (ok, _, stderr) = rat(&["fmt", "--check", "examples"]);
    assert!(ok, "{}", stderr);
}
