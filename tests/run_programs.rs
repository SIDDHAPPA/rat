use rat_lang::compile_project_ext;
use rat_lang::diagnostics::render_with;
use rat_lang::driver::compile_project_to_binary;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn run_program(path: &Path) -> Result<(), String> {
    let name = path.display().to_string();
    let src = fs::read_to_string(path).unwrap();
    // Paths look different on Windows.
    let windows = path.with_extension("windows.out");
    let out_file = if cfg!(windows) && windows.exists() { windows } else { path.with_extension("out") };
    let expected = fs::read_to_string(out_file)
        .map_err(|e| format!("missing .out file: {}", e))?;

    let proj = compile_project_ext(&src, &name).map_err(|(diags, map)| {
        let rendered: String = diags.iter().map(|d| render_with(d, &map)).collect();
        format!("compile failed:\n{}", rendered)
    })?;
    let bin = compile_project_to_binary(&proj, None).map_err(|e| format!("build failed:\n{}", e))?;
    // Times are shown in the local time zone, so use the same one on every machine.
    let output = Command::new(&bin)
        .env("TZ", "IST-5:30")
        .output()
        .map_err(|e| format!("failed to run: {}", e))?;
    if !output.status.success() {
        return Err(format!(
            "exited with {:?}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let got = String::from_utf8_lossy(&output.stdout);
    if got != expected {
        return Err(format!(
            "output mismatch\n--- expected\n{}\n--- got\n{}",
            expected, got
        ));
    }
    Ok(())
}

/// Runs every program, a few at a time, and reports all failures together.
#[test]
fn run_all_programs() {
    let mut paths: Vec<PathBuf> = fs::read_dir("tests/programs")
        .expect("tests/programs missing")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("rat"))
        // These use programs such as `cat`, which Windows doesn't have.
        .filter(|p| !cfg!(windows) || !p.to_string_lossy().ends_with("_unix.rat"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no .rat test programs found");

    let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(1, 4));
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = run_program(path) {
                        failures
                            .lock()
                            .unwrap()
                            .push(format!("{}: {}", path.display(), e));
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} of {} programs failed\n\n{}",
        failures.len(),
        paths.len(),
        failures.join("\n\n")
    );
}
