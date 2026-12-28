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
fn sys_exit_in_a_test_is_a_failure() {
    let dir = TempDir::new("sys_exit");
    let file = dir.write(
        "test_exit.rat",
        "import sys\n\n\ndef test_quits():\n    sys.exit(0)\n\n\ndef test_after():\n    assert True\n",
    );
    let (ok, stdout, _) = rat(&["test", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(stdout.contains("1 passed; 1 failed"), "{}", stdout);
}

#[test]
fn errors_in_unjoined_threads_are_shown() {
    let dir = TempDir::new("thread_error");
    let file = dir.write(
        "a.rat",
        "def worker() -> int:\n    raise ValueError(\"in thread\")\n\n\nt = spawn(worker)\n",
    );
    let (_, _, stderr) = rat(&["run", file.to_str().unwrap()]);
    assert!(stderr.contains("ValueError: in thread"), "{}", stderr);
}

#[test]
fn build_into_a_missing_folder_is_a_clear_error() {
    let dir = TempDir::new("missing_out");
    let file = dir.write("a.rat", "print(1)\n");
    let out = dir.0.join("nodir").join("x");
    let (ok, _, stderr) = rat(&["build", file.to_str().unwrap(), "-o", out.to_str().unwrap()]);
    assert!(!ok);
    assert!(stderr.contains("doesn't exist") && !stderr.contains("Rat bug"), "{}", stderr);
}

#[test]
fn wrong_rust_paths_are_blamed_on_the_declaration() {
    let dir = TempDir::new("bad_extern");
    let file = dir.write(
        "a.rat",
        "extern def f(a: int) -> int = \"std::cmp::nope\"\nprint(f(1))\n",
    );
    let (ok, _, stderr) = rat(&["run", file.to_str().unwrap()]);
    assert!(!ok);
    assert!(
        stderr.contains("doesn't match the Rust function `std::cmp::nope`") && !stderr.contains("Rat bug"),
        "{}",
        stderr
    );
}

#[test]
fn a_byte_order_mark_is_ignored() {
    let dir = TempDir::new("bom");
    let file = dir.write("a.rat", "\u{feff}print(\"ok\")\n");
    let (ok, stdout, stderr) = rat(&["run", file.to_str().unwrap()]);
    assert!(ok, "{}", stderr);
    assert_eq!(stdout.trim(), "ok");
}

#[test]
fn files_with_windows_line_ends() {
    let dir = TempDir::new("crlf");
    dir.write("other.rat", "text = \"\"\"x\r\ny\"\"\"\r\n");
    let text = "import other\r\nt = \"\"\"\\\r\na\r\nb\"\"\"  # three\r\nprint(len(t), len(other.text), repr(t))\r\n";
    let file = dir.write("a.rat", text);
    let (ok, stdout, stderr) = rat(&["run", file.to_str().unwrap()]);
    assert!(ok, "{}", stderr);
    assert_eq!(stdout, "3 3 'a\\nb'\n");

    // Formatting keeps them.
    assert!(rat(&["fmt", "--check", file.to_str().unwrap()]).0);
    fs::write(&file, "x=1\r\nprint( x )\r\n").unwrap();
    assert!(rat(&["fmt", file.to_str().unwrap()]).0);
    assert_eq!(fs::read_to_string(&file).unwrap(), "x = 1\r\nprint(x)\r\n");
}

#[cfg(unix)]
#[test]
fn folder_links_that_loop_are_visited_once() {
    let dir = TempDir::new("link_loop");
    dir.write("sub/test_a.rat", "def test_a():\n    assert True\n");
    std::os::unix::fs::symlink(&dir.0, dir.0.join("sub/loop")).unwrap();
    let (ok, stdout, stderr) = rat(&["test", dir.0.to_str().unwrap()]);
    assert!(ok, "{}", stderr);
    assert_eq!(stdout.matches("running 1 test(s)").count(), 1, "{}", stdout);
}

#[test]
fn examples_are_formatted() {
    let (ok, _, stderr) = rat(&["fmt", "--check", "examples"]);
    assert!(ok, "{}", stderr);
}

/// Output to a pipe is written in big pieces, but nothing is lost or out of order.
#[test]
fn collected_output_is_complete() {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let dir = TempDir::new("output");
    let many = "for i in range(50000):\n    print(i)\n";
    let run = |name: &str, text: &str| {
        let file = dir.write(name, text);
        rat(&["run", file.to_str().unwrap()])
    };

    let (ok, out, err) = run("all.rat", many);
    assert!(ok, "{}", err);
    let want: String = (0..50000).map(|i| format!("{}\n", i)).collect();
    assert_eq!(out, want);

    let (ok, out, err) = run("fails.rat", &format!("{}xs = [1]\nprint(xs[3])\n", many));
    assert!(!ok);
    assert_eq!(out, want);
    assert!(err.contains("list index out of range"), "{}", err);

    let (ok, out, _) = run("exits.rat", &format!("import sys\n{}print(\"end\", end=\"\")\nsys.exit(3)\n", many));
    assert!(!ok);
    assert_eq!(out, format!("{}end", want));

    let threads = "def f(n: int) -> None:\n    print(n)\nfor i in range(20):\n    spawn(f, i)\n";
    let (ok, out, err) = run("threads.rat", threads);
    assert!(ok, "{}", err);
    assert_eq!(out.lines().count(), 20);

    // A question is shown before the program waits for the answer.
    let file = dir.write("asks.rat", "print(\"a\")\nprint(\"b\")\nn = input(\"name? \")\nprint(n)\nprint(input())\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_rat"))
        .arg("run")
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut asked = [0; 10];
    stdout.read_exact(&mut asked).unwrap();
    assert_eq!(&asked, b"a\nb\nname? ");
    stdin.write_all(b"bob\n").unwrap();
    let mut name = [0; 4];
    stdout.read_exact(&mut name).unwrap();
    assert_eq!(&name, b"bob\n");
    stdin.write_all(b"x\n").unwrap();
    assert!(child.wait().unwrap().success());
}

/// `rat test` runs the top level of the file first, but not what is only for the main program.
#[test]
fn top_level_code_runs_before_the_tests() {
    let dir = TempDir::new("test_top_level");
    let file = dir.write(
        "test_top.rat",
        r#"from datetime import date

TODAY = date(2026, 12, 28)
total = 0
for i in range(5):
    total += i


def test_values():
    assert TODAY.year == 2026 and total == 10


if __name__ == "__main__":
    print("main program")
if __name__ == "__main__" and total == 10:
    print("main program")
print("name", __name__)
"#,
    );
    let (ok, out, err) = rat(&["test", file.to_str().unwrap()]);
    assert!(ok, "{}{}", out, err);
    assert!(out.contains("name test_top\n") && out.contains("1 passed; 0 failed"), "{}", out);
    assert!(!out.contains("main program"), "{}", out);

    let file = dir.write("test_wrong.rat", "X = int(\"a\")\n\n\ndef test_x():\n    assert X == 1\n");
    let (ok, out, err) = rat(&["test", file.to_str().unwrap()]);
    assert!(!ok && err.contains("ValueError") && err.contains("test_wrong.rat:1"), "{}{}", out, err);
}
