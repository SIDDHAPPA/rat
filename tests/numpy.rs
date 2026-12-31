//! Rat's own `numpy`. The `.out` files of `tests/numpy` are what the NumPy of Python prints for the
//! same programs. Running them needs no Python.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn rat(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rat")).args(args).current_dir(dir).output().unwrap()
}

fn text(out: &Output) -> String {
    let all = [&out.stdout[..], &out.stderr[..]].concat();
    String::from_utf8_lossy(&all).replace("\r\n", "\n")
}

fn programs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/numpy")
}

/// A new folder with these files.
fn folder(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rat_numpy_{}_{}", name, std::process::id()));
    for (file, content) in files {
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    dir
}

/// The last digits of `exp` and others depend on the system.
fn rounded(text: &str) -> String {
    let is_part = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_';
    text.split_inclusive(|c| !is_part(c))
        .map(|word| {
            let number = word.trim_end_matches(|c| !is_part(c));
            match number.parse::<f64>() {
                Ok(x) if number.len() > 14 && number.contains('.') => format!("{:.11e}{}", x, &word[number.len()..]),
                _ => word.to_string(),
            }
        })
        .collect()
}

fn same_as_numpy(names: &[&str]) {
    for name in names {
        let out = rat(&programs(), &["run", &format!("{}.rat", name)]);
        let wanted = std::fs::read_to_string(programs().join(format!("{}.out", name))).unwrap().replace("\r\n", "\n");
        let printed = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        assert!(out.status.success(), "{}: {}", name, text(&out));
        for (got, wanted) in rounded(&printed).lines().zip(rounded(&wanted).lines()) {
            assert_eq!(got, wanted, "{}", name);
        }
        assert_eq!(printed.lines().count(), wanted.lines().count(), "{}", name);
    }
}

#[test]
fn making_and_changing_arrays() {
    same_as_numpy(&["create", "shape", "index"]);
}

#[test]
fn calculating() {
    same_as_numpy(&["arith", "math", "reduce", "sort"]);
}

#[test]
fn matrices_and_random_numbers() {
    same_as_numpy(&["linalg", "random"]);
}

#[test]
fn whole_programs() {
    same_as_numpy(&["kmeans", "life", "regress", "nn", "stats", "image", "monte", "solve", "loops2", "loops4"]);
}

#[test]
fn a_built_program_needs_nothing_else() {
    let dir = folder("built", &[("m.rat", "import numpy as np\nprint(np.arange(6).reshape(2, 3) @ np.ones(3))\n")]);
    let program = dir.join(if cfg!(windows) { "m.exe" } else { "m" });
    let out = rat(&dir, &["build", "m.rat", "-o", program.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out));
    let out = Command::new(&program).env("PATH", "").output().unwrap();
    assert_eq!(text(&out), "[ 3. 12.]\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_of_the_program_comes_first() {
    let dir = folder("file", &[("numpy.rat", "def hello() -> str:\n    return \"mine\"\n"), ("m.rat", "import numpy as np\nprint(np.hello())\n")]);
    assert_eq!(text(&rat(&dir, &["run", "m.rat"])), "mine\n");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn errors() {
    let start = "import numpy as np\n";
    for (code, wanted) in [
        ("np.nothing(1)", "AttributeError: Rat's own numpy has no `nothing`. To use the NumPy of Python instead: `rat add --python numpy`"),
        ("np.zeros(3) + np.zeros(4)", "ValueError: operands could not be broadcast together with shapes (3,) (4,)"),
        ("print(np.zeros(3)[5])", "IndexError: index 5 is out of bounds for axis 0 with size 3"),
        ("def f(x: float) -> float:\n    return x\nnp.vectorize(f)", "error: Rat's own `numpy` can't call a function of the program"),
        ("def f(xs: list[float]):\n    xs = np.array(xs)\nf([1.0])", "error: `xs` was list[float], now Any"),
        ("n: int = np.float64(1.5)", "TypeError: expected int, got"),
    ] {
        let dir = folder("error", &[("m.rat", &format!("{}{}\n", start, code))]);
        let out = text(&rat(&dir, &["run", "m.rat"]));
        assert!(out.contains(wanted), "{}: {}", code, out);
    }
    let dir = folder("error", &[("m.rat", start)]);
    let out = text(&rat(&dir, &["run", "--big-ints", "m.rat"]));
    assert!(out.contains("error: `numpy` can't be used with `--big-ints` yet"), "{}", out);
    std::fs::remove_dir_all(dir).unwrap();
}
