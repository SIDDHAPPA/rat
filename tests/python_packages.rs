//! Programs that import packages of the installed Python (`[python]` in `rat.toml`).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

fn rat(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rat"));
    c.args(args).current_dir(dir).env("PYTHONDONTWRITEBYTECODE", "1").env_remove("RAT_PYTHON");
    c
}

fn text(out: &Output) -> String {
    let all = [&out.stdout[..], &out.stderr[..]].concat();
    String::from_utf8_lossy(&all).replace("\r\n", "\n")
}

fn programs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/python_packages")
}

fn same_as_python(names: &[&str]) {
    for name in names {
        let out = rat(&programs(), &["run", &format!("{}.rat", name)]).output().unwrap();
        let wanted = std::fs::read_to_string(programs().join(format!("{}.out", name))).unwrap().replace("\r\n", "\n");
        assert_eq!(text(&out), wanted, "{}", name);
        assert!(out.status.success(), "{}", name);
    }
}

#[test]
fn own_python_files_and_the_library() {
    same_as_python(&["own_module", "with_and_star", "own_copies", "shared_lists"]);
}

/// Only where NumPy is installed.
#[test]
fn numpy() {
    let has_it = Command::new(PYTHON).args(["-c", "import numpy"]).output().is_ok_and(|o| o.status.success());
    if !has_it {
        eprintln!("NumPy isn't installed, so this test does nothing");
        return;
    }
    same_as_python(&["numpy_basics", "numpy_model", "numpy_more", "numpy_lists", "numpy_rows"]);
    let out = text(&rat(&programs(), &["test", "test_np.rat"]).output().unwrap());
    assert!(out.contains("test test_scale ... ok") && out.contains("test test_bad ... FAILED") && out.contains("2 passed; 1 failed"), "{}", out);
}

/// Python and the program both have a list, one of them changes it, and the other one uses it.
#[test]
fn lost_changes() {
    let mut count = 0;
    for file in std::fs::read_dir(programs()).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if name.starts_with("lost_") {
            let out = text(&rat(&programs(), &["run", &name]).output().unwrap());
            assert!(out.contains("but Rat has a copy, so a change would be lost"), "{}: {}", name, out);
            count += 1;
        }
    }
    assert_eq!(count, 12);
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("rat_python_{}_{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(programs().join("mine.py"), dir.join("mine.py")).unwrap();
        Folder(dir)
    }

    fn run(&self, program: &str) -> String {
        std::fs::write(self.0.join("main.rat"), program).unwrap();
        text(&rat(&self.0, &["run", "main.rat"]).output().unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn adding_and_errors() {
    let dir = Folder::new("errors");
    let out = dir.run("import mine\n");
    assert!(out.contains("module `mine` not found") && out.contains("run `rat add --python mine`"), "{}", out);
    let add = |args: &[&str]| text(&rat(&dir.0, args).output().unwrap());
    assert_eq!(add(&["add", "--python", "mine"]), "Added the Python package `mine`. Use it with `import mine`.\n");
    assert!(add(&["add", "--python", "not_there_xyz"]).contains("-m pip install not_there_xyz"));
    assert!(add(&["add", "--python", "json"]).contains("Rat has its own `json`"));
    let toml = || std::fs::read_to_string(dir.0.join("rat.toml")).unwrap();
    assert_eq!(toml(), "[python]\npackages = [\"mine\", \"not_there_xyz\"]\n");

    let has = |program: &str, wanted: &str| {
        let out = dir.run(program);
        assert!(out.contains(wanted), "{}\n{}", program, out);
    };
    has("import not_there_xyz\n", "ModuleNotFoundError: No module named 'not_there_xyz'. If it isn't installed: ");
    has("import mine\nxs = [1]\nmine.grow(xs)\n", "RuntimeError: Python changed a list of the Rat program");
    has("import mine\nn: int = mine.mixed()\n", "TypeError: expected int, got a Python `list`");
    has("import mine\nn: int = mine.big()\n", "OverflowError: this Python int needs more than 64 bits");
    has("import mine\nmine.larger(lambda x: x, 1)\n", "Python can't call a function of the Rat program");
    has("class P:\n    n: int = 1\n\nimport mine\nmine.talk(P())\n", "TypeError: Python can't use a 'P' of the Rat program");
    has("xs = [[1, 2]]\nprint(xs[0:1, 1])\n", "an index with `:` and `,` together is only for objects of Python packages");
    std::fs::write(dir.0.join("main.rat"), "import mine\nprint(\"bye\")\nmine.quit(3)\n").unwrap();
    let out = rat(&dir.0, &["run", "main.rat"]).output().unwrap();
    assert_eq!((text(&out).as_str(), out.status.code()), ("bye\n", Some(3)));
    let out = rat(&dir.0, &["run", "main.rat"]).env("RAT_PYTHON", "no_such_python").output().unwrap();
    assert!(text(&out).contains("could not start Python: there is no program `no_such_python`"), "{}", text(&out));

    assert_eq!(add(&["remove", "not_there_xyz"]), "Removed the Python package `not_there_xyz`.\n");
    assert_eq!(toml(), "[python]\npackages = [\"mine\"]\n");
}
