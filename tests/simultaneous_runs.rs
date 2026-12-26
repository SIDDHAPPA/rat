use std::process::{Command, Stdio};

/// Starting the same new program several times at once compiles and runs it every time.
#[test]
fn same_program_at_once() {
    let dir = std::env::temp_dir().join(format!("rat_simultaneous_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A number that no earlier test run used, so that the program isn't compiled yet.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let text = format!("run {}", now.as_nanos());
    std::fs::write(dir.join("prog.rat"), format!("print(\"{}\")\n", text)).unwrap();

    let start = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rat"))
            .args(args)
            .current_dir(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let runs: Vec<_> = (0..4).map(|_| start(&["run", "prog.rat"])).collect();
    let builds: Vec<_> = (0..2).map(|_| start(&["build", "prog.rat", "-o", "built"])).collect();
    for run in runs {
        let out = run.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), text);
    }
    for build in builds {
        let out = build.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let out = Command::new(dir.join("built")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), text);
    std::fs::remove_dir_all(&dir).unwrap();
}
