//! Programs that run with `--big-ints`, so with whole numbers of any size.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn rat(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rat")).args(args).env("TZ", "IST-5:30").output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).replace("\r\n", "\n")
}

/// Compares what each program prints with its `.out` file.
fn check(paths: &[PathBuf]) {
    assert!(!paths.is_empty());
    std::thread::scope(|s| {
        for half in paths.chunks(paths.len().div_ceil(2)) {
            s.spawn(move || {
                for path in half {
                    let name = path.to_str().unwrap();
                    let out = rat(&["run", "--big-ints", name]);
                    let expected = fs::read_to_string(path.with_extension("out")).unwrap().replace("\r\n", "\n");
                    assert!(out.status.success(), "{}:\n{}", name, text(&out.stderr));
                    assert_eq!(text(&out.stdout), expected, "{}", name);
                }
            });
        }
    });
}

/// Python printed the `.out` files of these.
#[test]
fn numbers_of_any_size() {
    let programs = fs::read_dir("tests/big_ints").unwrap().map(|e| e.unwrap().path());
    let mut programs: Vec<_> = programs.filter(|p| p.extension().is_some_and(|e| e == "rat")).collect();
    programs.sort();
    check(&programs);
}

/// Programs without large numbers print the same with the option.
#[test]
fn other_programs_stay_the_same() {
    let names = [
        "assign_bits", "assign_index_once", "bytes_values", "collections_deque", "either_pair_and_ranges",
        "evaluation_order", "exceptions_builtins", "generators", "itertools_any_length", "lib_file_lines",
        "lib_hashlib_base64", "lib_sqlite3", "number_formats", "rust_interop", "shared_changes", "text_splits",
    ];
    let programs: Vec<_> = names.iter().map(|n| Path::new("tests/programs").join(format!("{}.rat", n))).collect();
    check(&programs);
}

#[test]
fn errors_name_the_option() {
    let dir = std::env::temp_dir().join(format!("rat_big_ints_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let hint = "`rat run --big-ints`";
    let file = |name: &str, code: &str| {
        let path = dir.join(name);
        fs::write(&path, code).unwrap();
        path.to_str().unwrap().to_string()
    };

    let too_large = file("result.rat", "x = 2\nfor i in range(7):\n    x = x * x\nprint(x)\n");
    let out = rat(&["run", &too_large]);
    assert_eq!(out.status.code(), Some(1));
    let err = text(&out.stderr);
    assert!(err.contains("OverflowError: integer overflow") && err.contains(hint), "{}", err);
    assert_eq!(text(&rat(&["run", "--big-ints", &too_large]).stdout), format!("{}\n", u128::MAX).replace("455\n", "456\n"));

    let literal = file("literal.rat", "print(100000000000000000000 + 1)\n");
    let out = rat(&["check", &literal]);
    assert!(!out.status.success() && text(&out.stderr).contains(hint), "{}", text(&out.stderr));
    assert!(rat(&["check", "--big-ints", &literal]).status.success());
    let program = dir.join(if cfg!(windows) { "program.exe" } else { "program" });
    assert!(rat(&["build", "--big-ints", &literal, "-o", program.to_str().unwrap()]).status.success());
    assert_eq!(text(&Command::new(&program).output().unwrap().stdout), "100000000000000000001\n");

    // The language server for editors.
    let uri = format!("file:///{}", literal.replace('\\', "/").trim_start_matches('/'));
    let open = format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"rat","version":1,"text":"print(100000000000000000000 + 1)\n"}}}}}}"#,
        uri
    );
    for (options, is_error) in [(&["lsp"][..], true), (&["lsp", "--big-ints"][..], false)] {
        let mut server = Command::new(env!("CARGO_BIN_EXE_rat"))
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = server.stdin.take().unwrap();
        let start = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#;
        for message in [start, open.as_str(), r#"{"jsonrpc":"2.0","method":"exit"}"#] {
            write!(input, "Content-Length: {}\r\n\r\n{}", message.len(), message).unwrap();
        }
        drop(input);
        let answer = text(&server.wait_with_output().unwrap().stdout);
        assert!(answer.contains("publishDiagnostics"), "{}", answer);
        assert_eq!(answer.contains(hint), is_error, "{}", answer);
    }

    // An error that the option doesn't help with.
    let other = file("other.rat", "print(int(float(\"inf\")))\n");
    assert!(!text(&rat(&["run", &other]).stderr).contains(hint));

    let test = file("test_large.rat", "def test_large():\n    assert 10**30 // 10**29 == 10\n");
    assert!(!rat(&["test", &test]).status.success());
    let out = rat(&["test", "--big-ints", &test]);
    assert!(out.status.success(), "{}", text(&out.stdout));

    let _ = fs::remove_dir_all(&dir);
}
