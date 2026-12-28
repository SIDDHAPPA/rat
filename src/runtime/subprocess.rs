
// ---- Other programs, for `import subprocess` ----

struct RatChild {
    child: std::sync::Mutex<std::process::Child>,
    pid: i64,
    code: std::sync::Mutex<Option<i64>>,
    pipes: [Option<RatFile>; 3],
    /// What was read of `stdout` and `stderr`, once `communicate` started.
    reads: std::sync::Mutex<Option<[Option<std::sync::Arc<RatRead>>; 2]>>,
}

/// What a thread has read from a pipe, and whether it is at the end.
#[derive(Default)]
struct RatRead {
    found: std::sync::Mutex<(Vec<u8>, bool)>,
    is_new: std::sync::Condvar,
}

static RAT_CHILDREN: std::sync::Mutex<Vec<std::sync::Arc<RatChild>>> = std::sync::Mutex::new(Vec::new());

fn rat_sub_child(handle: &RatBytes) -> std::sync::Arc<RatChild> {
    let at = handle.iter().fold(0, |n, b| n << 8 | *b as usize);
    rat_lock(&RAT_CHILDREN)[at].clone()
}

/// What Python's numbers for `stdin`, `stdout` and `stderr` stand for. The second value is this
/// program's end of a pipe.
fn rat_sub_stream(what: Option<i64>, is_input: bool) -> std::io::Result<(std::process::Stdio, Option<std::fs::File>)> {
    use std::process::Stdio;
    Ok(match what {
        None => (Stdio::inherit(), None),
        Some(-1) => {
            let (reader, writer) = std::io::pipe()?;
            #[cfg(unix)]
            type Owned = std::os::fd::OwnedFd;
            #[cfg(windows)]
            type Owned = std::os::windows::io::OwnedHandle;
            match is_input {
                true => (reader.into(), Some(Owned::from(writer).into())),
                false => (writer.into(), Some(Owned::from(reader).into())),
            }
        }
        Some(-3) => (Stdio::null(), None),
        Some(n) => (rat_sub_copy_file(n)?.into(), None),
    })
}

/// Another handle of the open file that `fileno()` gave the number `n` for.
#[cfg(unix)]
fn rat_sub_copy_file(n: i64) -> std::io::Result<std::fs::File> {
    if n < 0 || n > i32::MAX as i64 {
        return Err(std::io::Error::from_raw_os_error(9));
    }
    let file = unsafe { std::os::fd::BorrowedFd::borrow_raw(n as i32) };
    Ok(file.try_clone_to_owned()?.into())
}

#[cfg(windows)]
fn rat_sub_copy_file(n: i64) -> std::io::Result<std::fs::File> {
    use std::os::windows::io::{AsHandle, BorrowedHandle};
    Ok(match n {
        0 => std::io::stdin().as_handle().try_clone_to_owned()?.into(),
        1 => std::io::stdout().as_handle().try_clone_to_owned()?.into(),
        2 => std::io::stderr().as_handle().try_clone_to_owned()?.into(),
        _ => unsafe { BorrowedHandle::borrow_raw(n as usize as *mut std::ffi::c_void) }.try_clone_to_owned()?.into(),
    })
}

fn rat_sub_as_file(file: std::fs::File, name: &str) -> RatFile {
    let open = RatOpenFile {
        file,
        raw: false,
        path: name.to_string(),
        text: Vec::new(),
        written_at: None,
        collects: false,
        ahead: Vec::new(),
        used: 0,
    };
    RatFile { inner: std::sync::Arc::new(std::sync::Mutex::new(Some(open))), path: name.to_string(), std: None }
}

fn rat_sub_command(args: &[String], shell: bool) -> std::process::Command {
    use std::process::Command;
    if !shell {
        let mut command = Command::new(&args[0]);
        command.args(&args[1..]);
        return command;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string()));
        let line = if args.len() == 1 { args[0].clone() } else { rat_sub_quote(args.to_vec()) };
        command.raw_arg(format!("/c \"{}\"", line));
        command
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new("/bin/sh");
        command.arg("-c").args(args);
        command
    }
}

#[allow(clippy::too_many_arguments)]
fn rat_sub_start(
    args: Vec<String>,
    shell: bool,
    cwd: Option<String>,
    env: Option<RatDict<String, String>>,
    stdin: Option<i64>,
    stdout: Option<i64>,
    stderr: Option<i64>,
    new_session: bool,
) -> RatBytes {
    rat_flush();
    if args.iter().any(|a| a.contains('\0')) {
        rat_raise("ValueError", "embedded null byte".to_string());
    }
    let fail = |e: std::io::Error, what: &str| -> ! { std::panic::resume_unwind(rat_io_err(e, what)) };
    let mut command = rat_sub_command(&args, shell);
    let mut pipes = [None, None, None];
    let mut put = |i: usize, file: Option<std::fs::File>| {
        pipes[i] = file.map(|f| rat_sub_as_file(f, ["<stdin>", "<stdout>", "<stderr>"][i]));
    };
    let (input, end) = rat_sub_stream(stdin, true).unwrap_or_else(|e| fail(e, "stdin"));
    command.stdin(input);
    put(0, end);
    if stderr == Some(-2) {
        // Both write to the same place.
        let (reader, writer): (Option<std::fs::File>, std::fs::File) = match stdout {
            Some(-1) => {
                let (reader, writer) = std::io::pipe().unwrap_or_else(|e| fail(e, "stdout"));
                #[cfg(unix)]
                type Owned = std::os::fd::OwnedFd;
                #[cfg(windows)]
                type Owned = std::os::windows::io::OwnedHandle;
                (Some(Owned::from(reader).into()), Owned::from(writer).into())
            }
            Some(-3) => {
                let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
                (None, std::fs::OpenOptions::new().write(true).open(null).unwrap_or_else(|e| fail(e, null)))
            }
            n => (None, rat_sub_copy_file(n.unwrap_or(1)).unwrap_or_else(|e| fail(e, "stdout"))),
        };
        command.stderr(writer.try_clone().unwrap_or_else(|e| fail(e, "stderr")));
        command.stdout(writer);
        put(1, reader);
    } else {
        let (output, end) = rat_sub_stream(stdout, false).unwrap_or_else(|e| fail(e, "stdout"));
        command.stdout(output);
        put(1, end);
        let (errors, end) = rat_sub_stream(stderr, false).unwrap_or_else(|e| fail(e, "stderr"));
        command.stderr(errors);
        put(2, end);
    }
    if let Some(dir) = &cwd {
        command.current_dir(dir);
    }
    if let Some(vars) = env {
        command.env_clear().envs(vars);
    }
    #[cfg(unix)]
    if new_session {
        use std::os::unix::process::CommandExt;
        extern "C" {
            fn setsid() -> i32;
        }
        // Safety: `setsid` may be called between `fork` and `exec`.
        unsafe {
            command.pre_exec(|| {
                setsid();
                Ok(())
            });
        }
    }
    let child = command.spawn().unwrap_or_else(|e| {
        let is_dir_wrong = cwd.as_ref().is_some_and(|d| !std::path::Path::new(d).is_dir());
        fail(e, if is_dir_wrong { cwd.as_deref().unwrap_or_default() } else if shell { "/bin/sh" } else { &args[0] })
    });
    let new = RatChild {
        pid: child.id() as i64,
        child: std::sync::Mutex::new(child),
        code: Default::default(),
        pipes,
        reads: Default::default(),
    };
    let mut all = rat_lock(&RAT_CHILDREN);
    all.push(std::sync::Arc::new(new));
    rat_bytes((all.len() as u64 - 1).to_be_bytes().to_vec())
}

fn rat_sub_pipe(handle: RatBytes, which: i64) -> RatFile {
    let child = rat_sub_child(&handle);
    child.pipes[which as usize].clone().unwrap_or_else(|| {
        let name = ["stdin", "stdout", "stderr"][which as usize];
        rat_raise("TypeError", format!("`{}` is None: write `{}=subprocess.PIPE` to use it", name, name))
    })
}

fn rat_sub_pid(handle: RatBytes) -> i64 {
    rat_sub_child(&handle).pid
}

fn rat_sub_code(handle: RatBytes) -> Option<i64> {
    *rat_lock(&rat_sub_child(&handle).code)
}

fn rat_sub_poll(handle: RatBytes) -> Option<i64> {
    rat_sub_child(&handle).poll()
}

impl RatChild {
    fn poll(&self) -> Option<i64> {
        let mut code = rat_lock(&self.code);
        if code.is_none() {
            let status = rat_lock(&self.child).try_wait().ok().flatten()?;
            #[cfg(unix)]
            let signal = std::os::unix::process::ExitStatusExt::signal(&status);
            #[cfg(not(unix))]
            let signal: Option<i32> = None;
            // Python shows the codes of Windows without a sign.
            let exit = |n: i32| if cfg!(windows) { n as u32 as i64 } else { n as i64 };
            *code = Some(signal.map_or_else(|| exit(status.code().unwrap_or(0)), |s| -(s as i64)));
        }
        *code
    }

    /// Waits until the program ends. Another thread can still end it.
    fn wait(&self, end: Option<std::time::Instant>) -> bool {
        #[cfg(unix)]
        if end.is_none() && rat_lock(&self.code).is_none() {
            extern "C" {
                fn waitid(kind: i32, id: u32, info: *mut u64, options: i32) -> i32;
            }
            // `P_PID`, and `WEXITED | WNOWAIT`: the program stays there for `try_wait`.
            let options = 4 | if cfg!(target_os = "macos") { 0x20 } else { 0x0100_0000 };
            let mut info = [0u64; 32];
            unsafe { waitid(1, self.pid as u32, info.as_mut_ptr(), options) };
        }
        let mut pause = std::time::Duration::from_micros(200);
        while self.poll().is_none() {
            if end.is_some_and(|t| std::time::Instant::now() >= t) {
                return false;
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(std::time::Duration::from_millis(10));
        }
        true
    }
}

fn rat_sub_end(timeout: Option<f64>) -> Option<std::time::Instant> {
    let time = std::time::Duration::try_from_secs_f64(timeout?.max(0.0)).ok()?;
    std::time::Instant::now().checked_add(time)
}

fn rat_sub_wait(handle: RatBytes, timeout: Option<f64>) -> bool {
    rat_sub_child(&handle).wait(rat_sub_end(timeout))
}

/// Reads the rest of a pipe in a thread, so that neither pipe can fill up.
fn rat_sub_read(file: &RatFile) -> std::sync::Arc<RatRead> {
    let read = std::sync::Arc::new(RatRead::default());
    let (file, found) = (file.clone(), read.clone());
    std::thread::spawn(move || {
        use std::io::Read;
        let mut open = rat_lock(&file.inner).take();
        if let Some(open) = &mut open {
            let ahead = std::mem::take(&mut open.ahead);
            rat_lock(&found.found).0.extend_from_slice(&ahead[open.used..]);
            let mut part = vec![0; 65536];
            loop {
                match open.file.read(&mut part) {
                    Ok(0) => break,
                    Ok(n) => rat_lock(&found.found).0.extend_from_slice(&part[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        rat_lock(&found.found).1 = true;
        found.is_new.notify_all();
    });
    read
}

/// Sends `data`, reads both outputs, and waits for the end. Gives false after `timeout` seconds,
/// and goes on from there if it is called again.
fn rat_sub_talk(handle: RatBytes, data: RatBytes, timeout: Option<f64>) -> (Option<RatBytes>, Option<RatBytes>, bool) {
    let child = rat_sub_child(&handle);
    let end = rat_sub_end(timeout);
    let mut reads = rat_lock(&child.reads);
    let reads = reads.get_or_insert_with(|| {
        if let Some(input) = &child.pipes[0] {
            let input = input.clone();
            std::thread::spawn(move || {
                use std::io::Write;
                if let Some(mut open) = rat_lock(&input.inner).take() {
                    // A program may end before it has read everything.
                    let _ = open.file.write_all(&data);
                }
            });
        }
        [1, 2].map(|i| child.pipes[i].as_ref().map(rat_sub_read))
    });
    let mut is_done = true;
    for read in reads.iter().flatten() {
        let mut found = rat_lock(&read.found);
        while !found.1 && is_done {
            match end {
                None => found = read.is_new.wait(found).unwrap_or_else(|e| e.into_inner()),
                Some(end) => {
                    let left = end.saturating_duration_since(std::time::Instant::now());
                    is_done = !left.is_zero();
                    found = read.is_new.wait_timeout(found, left).unwrap_or_else(|e| e.into_inner()).0;
                }
            }
        }
    }
    is_done = is_done && child.wait(end);
    let text = |i: usize| {
        reads[i].as_ref().map(|read| {
            let mut found = rat_lock(&read.found);
            // The next call gives everything again, but only after a timeout.
            rat_bytes(if is_done { std::mem::take(&mut found.0) } else { found.0.clone() })
        })
    };
    (text(0), text(1), is_done)
}

fn rat_sub_send(handle: RatBytes, number: i64) {
    let child = rat_sub_child(&handle);
    #[cfg(unix)]
    {
        extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        // While `code` is empty, the number can't belong to another program.
        let code = rat_lock(&child.code);
        if code.is_none() {
            unsafe { kill(child.pid as i32, number as i32) };
        }
    }
    #[cfg(not(unix))]
    {
        let _ = number;
        let _ = rat_lock(&child.child).kill();
    }
}

fn rat_sub_close(handle: RatBytes) {
    for pipe in rat_sub_child(&handle).pipes.iter().flatten() {
        rat_lock(&pipe.inner).take();
    }
}

fn rat_sub_signal(number: i64) -> String {
    let is_mac = cfg!(any(target_os = "macos", target_os = "ios"));
    let name = match number {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        n if n == if is_mac { 10 } else { 7 } => "SIGBUS",
        n if n == if is_mac { 30 } else { 10 } => "SIGUSR1",
        n if n == if is_mac { 31 } else { 12 } => "SIGUSR2",
        n => return format!("unknown signal {}", n),
    };
    format!("<Signals.{}: {}>", name, number)
}

/// The arguments as one line, as Windows programs take them apart.
fn rat_sub_quote(args: Vec<String>) -> String {
    let quote = |a: &String| {
        let needs = a.is_empty() || a.contains(' ') || a.contains('\t');
        let mut out = String::from(if needs { "\"" } else { "" });
        let mut slashes = 0;
        for c in a.chars() {
            match c {
                '\\' => {
                    slashes += 1;
                    continue;
                }
                '"' => out.push_str(&"\\".repeat(slashes * 2 + 1)),
                _ => out.push_str(&"\\".repeat(slashes)),
            }
            slashes = 0;
            out.push(c);
        }
        out.push_str(&"\\".repeat(if needs { slashes * 2 } else { slashes }));
        if needs {
            out.push('"');
        }
        out
    };
    args.iter().map(quote).collect::<Vec<_>>().join(" ")
}
