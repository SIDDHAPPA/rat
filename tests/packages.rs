//! `rat new`, `add`, `remove`, `install` and `update`, with git repositories in a temporary folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("rat_packages_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Runs `rat` in `dir`. Gives if that worked, and all it printed.
fn rat(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rat")).args(args).current_dir(dir).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text.replace("\r\n", "\n"))
}

fn ok(dir: &Path, args: &[&str]) -> String {
    let (is_ok, text) = rat(dir, args);
    assert!(is_ok, "rat {:?} failed:\n{}", args, text);
    text
}

fn fails(dir: &Path, args: &[&str], with: &str) {
    let (is_ok, text) = rat(dir, args);
    assert!(!is_ok && text.contains(with), "rat {:?} should say {:?}, but gave:\n{}", args, with, text);
}

fn git(dir: &Path, args: &[&str]) {
    let own = ["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"];
    let out = Command::new("git").args(own).args(args).current_dir(dir).output().unwrap();
    assert!(out.status.success(), "git {:?}: {}", args, String::from_utf8_lossy(&out.stderr));
}

fn write(dir: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

fn commit(dir: &Path, files: &[(&str, &str)], tag: &str) {
    if !dir.exists() {
        fs::create_dir_all(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
    }
    write(dir, files);
    git(dir, &["add", "."]);
    git(dir, &["commit", "-q", "-m", tag]);
    git(dir, &["tag", tag]);
}

#[test]
fn packages_from_git() {
    let all = Folder::new("git");
    let (kit, app) = (all.0.join("text-kit"), all.0.join("app"));
    commit(
        &kit,
        &[
            ("text_kit.rat", "from text_kit.words import count\n\ndef shout(s: str) -> str:\n    return s.upper() + str(count(s))\n"),
            ("words.rat", "def count(s: str) -> int:\n    return len(s.split())\n"),
            ("rat.toml", "[package]\nname = \"text_kit\"\n"),
            ("test_kit.rat", "import text_kit\n\ndef test_shout():\n    assert text_kit.shout(\"a b\") == \"A B2\"\n"),
        ],
        "v1",
    );
    // A package can import itself while it is written.
    assert!(ok(&kit, &["test"]).contains("1 passed"));
    write(&app, &[("main.rat", "import text_kit\nfrom text_kit import words\n\nprint(text_kit.shout(\"hi you\"), words.count(\"a\"))\n")]);
    fails(&app, &["run", "main.rat"], "module `text_kit` not found");

    assert!(ok(&app, &["add", "../text-kit", "--tag", "v1"]).contains("Added `text_kit`"));
    assert_eq!(ok(&app, &["run", "main.rat"]), "HI YOU2 1\n");
    let toml = fs::read_to_string(app.join("rat.toml")).unwrap();
    assert_eq!(toml, "[packages]\ntext_kit = { git = \"../text-kit\", tag = \"v1\" }\n");
    // From a folder below, too.
    write(&app, &[("tests/test_a.rat", "import text_kit\n\ndef test_a():\n    assert text_kit.shout(\"x\") == \"X1\"\n")]);
    assert!(ok(&app, &["test"]).contains("1 passed"));

    // A new version comes only with `update`.
    ok(&app, &["add", "../text-kit"]);
    commit(&kit, &[("words.rat", "def count(s: str) -> int:\n    return 100\n")], "v2");
    ok(&app, &["install"]);
    assert_eq!(ok(&app, &["run", "main.rat"]), "HI YOU2 1\n");
    let old_lock = fs::read_to_string(app.join("rat.lock")).unwrap();
    ok(&app, &["update"]);
    assert_eq!(ok(&app, &["run", "main.rat"]), "HI YOU100 100\n");

    // Someone else has the old lock file, and nothing installed.
    fs::write(app.join("rat.lock"), &old_lock).unwrap();
    fails(&app, &["run", "main.rat"], "another version of the package `text_kit` is installed");
    fs::remove_dir_all(app.join("rat_packages")).unwrap();
    fails(&app, &["check", "main.rat"], "the package `text_kit` isn't installed. Run `rat install`");
    ok(&app, &["install", "--locked"]);
    assert_eq!(ok(&app, &["run", "main.rat"]), "HI YOU2 1\n");
    assert_eq!(fs::read_to_string(app.join("rat.lock")).unwrap(), old_lock);

    // What fails changes nothing.
    fails(&app, &["add", "../text-kit", "--tag", "v9"], "it has no tag `v9`");
    assert_eq!(ok(&app, &["run", "main.rat"]), "HI YOU2 1\n");
    fails(&app, &["add", "../text-kit", "--name", "json"], "Rat has a module `json` already");
    fails(&app, &["add", "text-kit"], "is no folder and no address");
    fails(&app, &["add", "--upload-pack=x"], "has no option");
    fails(&app, &["remove", "other"], "has no package `other`");

    ok(&app, &["remove", "text_kit"]);
    assert!(!app.join("rat_packages/text_kit").exists());
    fails(&app, &["run", "main.rat"], "module `text_kit` not found");
}

#[test]
fn packages_that_need_others() {
    let all = Folder::new("nested");
    let (a, b, c, app) = (all.0.join("a"), all.0.join("b"), all.0.join("c"), all.0.join("app"));
    let url = |p: &Path| p.to_string_lossy().replace('\\', "/");
    commit(&c, &[("c.rat", "def n() -> int:\n    return 1\n")], "v1");
    commit(&c, &[("c.rat", "def n() -> int:\n    return 2\n")], "v2");
    let needs = |tag: &str| format!("[packages]\nc = {{ git = \"{}\", tag = \"{}\" }}\n", url(&c), tag);
    commit(&a, &[("a.rat", "import c\n\ndef f() -> int:\n    return c.n() * 10\n"), ("rat.toml", &needs("v1"))], "v1");
    commit(&b, &[("b.rat", "import c\n\ndef g() -> int:\n    return c.n() * 100\n"), ("rat.toml", &needs("v2"))], "v1");
    write(&app, &[("main.rat", "import a\nprint(a.f())\n"), ("both.rat", "import a\nimport b\nprint(a.f(), b.g())\n")]);
    ok(&app, &["add", &url(&a)]);
    assert_eq!(ok(&app, &["run", "main.rat"]), "10\n");
    let before = fs::read_to_string(app.join("rat.toml")).unwrap();
    fails(&app, &["add", &url(&b)], "`a` and `b` need different versions of the package `c`");
    assert_eq!(fs::read_to_string(app.join("rat.toml")).unwrap(), before);
    // The program chooses.
    ok(&app, &["add", &url(&c), "--tag", "v2"]);
    ok(&app, &["add", &url(&b)]);
    assert_eq!(ok(&app, &["run", "both.rat"]), "20 200\n");
}

#[test]
fn packages_in_folders() {
    let all = Folder::new("folders");
    let app = all.0.join("shop");
    assert!(ok(&all.0, &["new", "shop"]).contains("Made `shop`"));
    fails(&all.0, &["new", "shop"], "is there already");
    fails(&all.0, &["new", "a-b"], "can't be the name of a package");
    assert_eq!(ok(&app, &["run", "main.rat"]), "Hello, world!\n");
    assert!(ok(&app, &["test"]).contains("1 passed"));
    write(&all.0, &[("libs/tools/tools.rat", "import more\n\ndef twice(n: int) -> int:\n    return more.add(n, n)\n")]);
    write(&all.0, &[("libs/tools/rat.toml", "[packages]\nmore = { path = \"../more\" }\n")]);
    write(&all.0, &[("libs/more/more.rat", "def add(a: int, b: int) -> int:\n    return a + b\n")]);
    ok(&app, &["add", "../libs/tools"]);
    write(&app, &[("n.rat", "import tools\nprint(tools.twice(4))\n")]);
    assert_eq!(ok(&app, &["run", "n.rat"]), "8\n");
    // A change is there at once.
    write(&all.0, &[("libs/more/more.rat", "def add(a: int, b: int) -> int:\n    return a + b + 1\n")]);
    assert_eq!(ok(&app, &["run", "n.rat"]), "9\n");
    // Folders that nobody asked to delete stay.
    ok(&app, &["remove", "tools"]);
    assert!(all.0.join("libs/tools/tools.rat").exists());
    write(&app, &[("rat_packages/mine/mine.rat", "x = 1\n")]);
    commit(&all.0.join("mine"), &[("mine.rat", "x = 2\n")], "v1");
    fails(&app, &["add", "../mine"], "wasn't made by `rat install`");
    assert!(app.join("rat_packages/mine/mine.rat").exists());
}
