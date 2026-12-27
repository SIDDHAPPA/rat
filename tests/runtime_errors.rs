use rat_lang::compile_to_rust;
use rat_lang::diagnostics::render;
use rat_lang::driver::compile_rust_to_binary;
use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn check_all_runtime_errors() {
    let dir = Path::new("tests/runtime_errors");
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("tests/runtime_errors missing")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rat"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "no runtime error test files found");

    for path in entries {
        let name = path.display().to_string();
        let src = fs::read_to_string(&path).unwrap();
        let expected = fs::read_to_string(path.with_extension("err"))
            .unwrap()
            .trim()
            .to_string();

        let rust_src = compile_to_rust(&src, &name).unwrap_or_else(|diags| {
            let rendered: String = diags.iter().map(|d| render(d, &src, &name)).collect();
            panic!("compile failed for {}:\n{}", name, rendered);
        });
        let bin = compile_rust_to_binary(&rust_src, None)
            .unwrap_or_else(|e| panic!("rustc failed for {}:\n{}", name, e));
        let output = Command::new(&bin)
            .output()
            .unwrap_or_else(|e| panic!("failed running {}: {}", name, e));

        assert_eq!(
            output.status.code(),
            Some(1),
            "expected exit code 1 for {}, got {:?}",
            name,
            output.status
        );
        // Windows shows `\` in paths.
        let stderr = String::from_utf8_lossy(&output.stderr).replace('\\', "/");
        let expected = expected.replace('\\', "/");
        assert!(
            stderr.contains(&expected),
            "for {}: expected stderr containing {:?}, got:\n{}",
            name,
            expected,
            stderr
        );
    }
}
