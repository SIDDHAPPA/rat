use rat_lang::compile_to_rust;
use rat_lang::diagnostics::render;
use rat_lang::driver::compile_rust_to_binary;
use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn run_all_programs() {
    let dir = Path::new("tests/programs");
    let mut entries: Vec<_> = fs::read_dir(dir)
        .expect("tests/programs missing")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rat"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "no .rat test programs found");

    for path in entries {
        let name = path.display().to_string();
        let src = fs::read_to_string(&path).unwrap();
        let expected = fs::read_to_string(path.with_extension("out")).unwrap();

        let rust_src = compile_to_rust(&src, &name).unwrap_or_else(|diags| {
            let rendered: String = diags.iter().map(|d| render(d, &src, &name)).collect();
            panic!("compile failed for {}:\n{}", name, rendered);
        });
        let bin = compile_rust_to_binary(&rust_src, None)
            .unwrap_or_else(|e| panic!("rustc failed for {}:\n{}", name, e));
        let output = Command::new(&bin)
            .output()
            .unwrap_or_else(|e| panic!("failed running {}: {}", name, e));
        assert!(
            output.status.success(),
            "program {} exited with {:?}\nstderr: {}",
            name,
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let got = String::from_utf8_lossy(&output.stdout).to_string();
        assert_eq!(got, expected, "output mismatch for {}", name);
    }
}
