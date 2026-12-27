use rat_lang::compile_project;
use rat_lang::diagnostics::render_with;
use std::fs;
use std::path::Path;

#[test]
fn check_all_compile_errors() {
    // Like the `rat` command, which gives the compiler a big stack.
    let checks = std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(check_all);
    checks.unwrap().join().unwrap();
}

fn check_all() {
    let dir = Path::new("tests/errors");
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("tests/errors missing")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rat"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "no error test files found");

    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let full_path = path.display().to_string();
        let src = fs::read_to_string(&path).unwrap();
        let err_spec = fs::read_to_string(path.with_extension("err")).unwrap();
        let mut lines = err_spec.lines();
        let expected_msg = lines.next().expect("missing message line in .err").trim();
        let expected_loc = lines.next().expect("missing line:col line in .err").trim();

        let (diags, map) = compile_project(&src, &full_path)
            .expect_err(&format!("expected compile error for {}, but it compiled", name));
        let rendered: String = diags.iter().map(|d| render_with(d, &map)).collect();
        // Windows shows `\` in paths.
        let rendered = rendered.replace('\\', "/");
        let expected_msg = &expected_msg.replace('\\', "/");

        assert!(
            rendered.contains(expected_msg),
            "for {}: expected diagnostic containing {:?}, got:\n{}",
            name,
            expected_msg,
            rendered
        );
        let loc_needle = format!("{}:{}", name, expected_loc);
        assert!(
            rendered.contains(&loc_needle),
            "for {}: expected location {:?}, got:\n{}",
            name,
            loc_needle,
            rendered
        );
    }
}
