//! `rat dap`: connects the debugger to editors with the Debug Adapter Protocol.
//!
//! The editor talks to this program, which builds the Rat program and starts it. The Rat program
//! then connects to a local port and tells where it stops, see `runtime/debug.rs`.

use crate::codegen::debug::read_table;
use crate::diagnostics::render_with;
use crate::driver::compile_project_to_binary;
use crate::lsp::{read_message, write_message, Json};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};

enum Event {
    Editor(Json),
    /// The editor is gone.
    NoEditor,
    Connected(TcpStream),
    /// A line from the debugger in the program.
    Line(String),
    /// The program closed the connection.
    Ended,
    /// The program has ended with this code, and all its output is in the events before this one.
    AllShown(Option<i32>),
    Output(&'static str, String),
}

struct Call {
    name: String,
    file: String,
    line: usize,
    vars: Vec<(String, String)>,
}

struct Adapter<W: Write> {
    out: W,
    seq: usize,
    events: Sender<Event>,
    can_use_terminal: bool,
    starts_from_one: bool,
    /// The file, its full path and its lines with statements.
    files: Vec<(String, PathBuf, Vec<u32>)>,
    /// Breakpoints as the editor wants them, by full path. `launch` may come later than these.
    wanted: BTreeMap<PathBuf, Vec<u32>>,
    program: Option<PathBuf>,
    args: Vec<String>,
    script: String,
    folder: Option<String>,
    stops_first: bool,
    token: String,
    link: Option<TcpStream>,
    child: Option<Child>,
    calls: Vec<Call>,
    /// The calls that are still being read.
    reading: Vec<Call>,
    reason: String,
    is_stopped: bool,
    has_ended: bool,
    /// Gets nothing, but closes when all output of the program was read.
    output_read: Option<Receiver<()>>,
}

pub fn run_stdio() -> Result<(), String> {
    let (send, events) = channel();
    let from_editor = send.clone();
    std::thread::spawn(move || {
        let mut input = BufReader::new(std::io::stdin());
        while let Ok(Some(message)) = read_message(&mut input) {
            if from_editor.send(Event::Editor(message)).is_err() {
                return;
            }
        }
        let _ = from_editor.send(Event::NoEditor);
    });
    let adapter = Adapter {
        out: std::io::stdout(),
        seq: 0,
        events: send,
        can_use_terminal: false,
        starts_from_one: true,
        files: Vec::new(),
        wanted: BTreeMap::new(),
        program: None,
        args: Vec::new(),
        script: String::new(),
        folder: None,
        stops_first: false,
        token: new_token(),
        link: None,
        child: None,
        calls: Vec::new(),
        reading: Vec::new(),
        reason: String::new(),
        is_stopped: false,
        has_ended: false,
        output_read: None,
    };
    adapter.run(events)
}

/// A text that other programs can't guess.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", random(), random())
}

fn text(s: &str) -> Json {
    Json::Str(s.to_string())
}

fn number(n: usize) -> Json {
    Json::Num(n as f64)
}

fn full(path: &str) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path))
}

/// Turns `\t` and `\n` back.
fn decoded(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some(c) => c,
                None => '\\',
            },
            c => c,
        });
    }
    out
}

fn is_true(args: Option<&Json>, key: &str) -> bool {
    matches!(args.and_then(|a| a.get(key)), Some(Json::Bool(true)))
}

impl<W: Write> Adapter<W> {
    fn run(mut self, events: Receiver<Event>) -> Result<(), String> {
        for event in events {
            match event {
                Event::Editor(message) => {
                    let command = message.get("command").and_then(|c| c.as_str()).unwrap_or_default().to_string();
                    let is_request = message.get("type").and_then(|t| t.as_str()) == Some("request");
                    if is_request && !self.answer(&command, &message)? {
                        break;
                    }
                }
                Event::NoEditor => break,
                Event::Connected(link) => self.start(link)?,
                Event::Line(line) => self.read_line(&line)?,
                Event::Output(kind, output) => {
                    self.event("output", vec![("category", text(kind)), ("output", text(&output))])?;
                }
                Event::Ended => self.end()?,
                Event::AllShown(code) => self.tell_end(code)?,
            }
        }
        self.stop_program();
        Ok(())
    }

    fn send(&mut self, kind: &str, mut entries: Vec<(&str, Json)>) -> Result<(), String> {
        self.seq += 1;
        entries.splice(0..0, [("seq", number(self.seq)), ("type", text(kind))]);
        write_message(&mut self.out, &Json::obj(entries))
    }

    fn event(&mut self, name: &str, body: Vec<(&str, Json)>) -> Result<(), String> {
        self.send("event", vec![("event", text(name)), ("body", Json::obj(body))])
    }

    fn respond(&mut self, request: &Json, command: &str, result: Result<Vec<(&str, Json)>, String>) -> Result<(), String> {
        let id = request.get("seq").cloned().unwrap_or(Json::Null);
        let mut entries = vec![("request_seq", id), ("command", text(command)), ("success", Json::Bool(result.is_ok()))];
        match result {
            Ok(body) => entries.push(("body", Json::obj(body))),
            Err(message) => {
                entries.push(("message", text(&message)));
                let error = vec![("id", number(1)), ("format", text(&message.replace('{', "(").replace('}', ")"))), ("showUser", Json::Bool(true))];
                entries.push(("body", Json::obj(vec![("error", Json::obj(error))])));
            }
        }
        self.send("response", entries)
    }

    fn tell(&mut self, line: &str) {
        if let Some(link) = &mut self.link {
            let _ = link.write_all(format!("{}\n", line).as_bytes());
        }
    }

    fn goes_on(&mut self, how: &str) {
        self.is_stopped = false;
        self.calls.clear();
        self.tell(how);
    }

    /// Answers a request of the editor. False if that was the last one.
    fn answer(&mut self, command: &str, request: &Json) -> Result<bool, String> {
        let args = request.get("arguments");
        let thread = |_: &Self| vec![("allThreadsContinued", Json::Bool(true))];
        let reply = match command {
            "initialize" => {
                self.can_use_terminal = is_true(args, "supportsRunInTerminalRequest");
                self.starts_from_one = !matches!(args.and_then(|a| a.get("linesStartAt1")), Some(Json::Bool(false)));
                let can = ["supportsConfigurationDoneRequest", "supportsEvaluateForHovers", "supportsTerminateRequest"];
                Ok(can.into_iter().map(|c| (c, Json::Bool(true))).collect())
            }
            "launch" => {
                let built = self.build(args);
                let is_built = built.is_ok();
                self.respond(request, command, built.map(|_| Vec::new()))?;
                if is_built {
                    self.event("initialized", Vec::new())?;
                }
                return Ok(true);
            }
            "setBreakpoints" => Ok(vec![("breakpoints", self.set_breakpoints(args))]),
            "configurationDone" => {
                let started = self.start_program();
                let is_started = started.is_ok();
                self.respond(request, command, started.map(|_| Vec::new()))?;
                if !is_started {
                    self.end()?;
                }
                return Ok(true);
            }
            "threads" => Ok(vec![("threads", Json::Arr(vec![Json::obj(vec![("id", number(1)), ("name", text("Rat"))])]))]),
            "stackTrace" => Ok(self.stack(args)),
            "scopes" => Ok(vec![("scopes", self.scopes(args))]),
            "variables" => Ok(vec![("variables", self.variables(args))]),
            "evaluate" => self.evaluate(args),
            "continue" | "next" | "stepIn" | "stepOut" if !self.is_stopped => Err("the program isn't stopped".to_string()),
            "continue" => {
                self.goes_on("continue");
                Ok(thread(self))
            }
            "next" | "stepIn" | "stepOut" => {
                self.goes_on(match command {
                    "next" => "next",
                    "stepIn" => "step",
                    _ => "out",
                });
                Ok(Vec::new())
            }
            "pause" => {
                self.tell("pause");
                Ok(Vec::new())
            }
            "setExceptionBreakpoints" => Ok(Vec::new()),
            "terminate" => {
                self.respond(request, command, Ok(Vec::new()))?;
                self.stop_program();
                self.end()?;
                return Ok(true);
            }
            "disconnect" => {
                self.stop_program();
                self.respond(request, command, Ok(Vec::new()))?;
                return Ok(false);
            }
            _ => Err(format!("Rat's debugger doesn't know `{}`", command)),
        };
        self.respond(request, command, reply)?;
        Ok(true)
    }

    fn build(&mut self, args: Option<&Json>) -> Result<(), String> {
        let get = |key: &str| args.and_then(|a| a.get(key)).and_then(|v| v.as_str()).filter(|v| !v.is_empty());
        let script = get("program").ok_or("the setting `program` must name a .rat file")?.to_string();
        self.folder = get("cwd").map(str::to_string);
        self.stops_first = is_true(args, "stopOnEntry");
        self.can_use_terminal &= get("console") != Some("internalConsole");
        if let Some(Json::Arr(items)) = args.and_then(|a| a.get("args")) {
            self.args = items.iter().filter_map(|i| i.as_str()).map(str::to_string).collect();
        }
        let source = std::fs::read_to_string(&script).map_err(|e| format!("could not read `{}`: {}", script, e))?;
        let is_big = is_true(args, "bigInts");
        // The compiler follows the program's nesting recursively, so give it plenty of stack.
        let path = script.clone();
        let built = std::thread::Builder::new().stack_size(512 * 1024 * 1024).spawn(move || {
            crate::types::set_debugs(true);
            crate::types::set_big_ints(is_big);
            let project = crate::compile_project_ext(&source, &path).map_err(|(found, map)| {
                let shown: Vec<String> = found.iter().map(|d| render_with(d, &map)).collect();
                shown.join("\n")
            })?;
            let program = compile_project_to_binary(&project, None)?;
            Ok::<_, String>((read_table(&project.rust_src), program))
        });
        let built = built.map_err(|e| format!("could not start the compiler: {}", e))?.join();
        let (table, program) = match built.unwrap_or_else(|_| Err("the compiler stopped".to_string())) {
            Ok(done) => done,
            Err(message) => {
                self.event("output", vec![("category", text("stderr")), ("output", text(&message))])?;
                let first = message.lines().next().unwrap_or_default().trim_start_matches("error: ").to_string();
                return Err(format!("The program has an error: {}", first));
            }
        };
        self.files = table.into_iter().map(|(f, lines)| (f.clone(), full(&f), lines)).collect();
        self.program = Some(program);
        self.script = script;
        Ok(())
    }

    /// The first line with a statement from `line` on.
    fn real_line(&self, path: &Path, line: u32) -> Option<u32> {
        let lines = &self.files.iter().find(|(_, p, _)| p == path)?.2;
        lines.iter().find(|l| **l >= line).copied()
    }

    fn set_breakpoints(&mut self, args: Option<&Json>) -> Json {
        let source = args.and_then(|a| a.get("source")).and_then(|s| s.get("path")).and_then(|p| p.as_str());
        let path = full(source.unwrap_or_default());
        let shift = usize::from(!self.starts_from_one);
        let mut lines = Vec::new();
        if let Some(Json::Arr(items)) = args.and_then(|a| a.get("breakpoints")) {
            lines.extend(items.iter().map(|b| b.get("line").and_then(|l| l.as_usize()).unwrap_or(0) + shift));
        }
        let mut out = Vec::new();
        let mut real = Vec::new();
        for line in lines {
            let found = self.real_line(&path, line as u32);
            real.extend(found);
            let mut entries = vec![("verified", Json::Bool(found.is_some())), ("line", number(found.map_or(line, |l| l as usize) - shift))];
            if found.is_none() {
                entries.push(("message", text("The program doesn't come here")));
            }
            out.push(Json::obj(entries));
        }
        self.wanted.insert(path.clone(), real);
        self.send_breakpoints(&path);
        Json::Arr(out)
    }

    fn send_breakpoints(&mut self, path: &Path) {
        let Some(file) = self.files.iter().position(|(_, p, _)| p == path) else { return };
        let lines: Vec<String> = self.wanted.get(path).into_iter().flatten().map(|l| l.to_string()).collect();
        self.tell(&format!("breaks\t{}\t{}", file, lines.join(",")));
    }

    fn start_program(&mut self) -> Result<(), String> {
        let program = self.program.clone().ok_or("there is no program to start")?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let (events, hello) = (self.events.clone(), format!("hello\t{}", self.token));
        std::thread::spawn(move || {
            for link in listener.incoming().flatten() {
                let Ok(other) = link.try_clone() else { continue };
                let mut reader = BufReader::new(other);
                let mut line = String::new();
                let _ = link.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                let is_ours = (&mut reader).take(200).read_line(&mut line).is_ok() && line.trim_end() == hello;
                if !is_ours {
                    continue;
                }
                let _ = (link.set_read_timeout(None), link.set_nodelay(true));
                let _ = events.send(Event::Connected(link));
                for line in reader.lines().map_while(Result::ok) {
                    let _ = events.send(Event::Line(line));
                }
                let _ = events.send(Event::Ended);
                return;
            }
        });
        let folder = self.folder.clone().or_else(|| Path::new(&self.script).parent().map(|p| p.to_string_lossy().to_string()));
        let env = [
            ("RAT_DEBUG_PORT", format!("{}:{}", port, self.token)),
            ("RAT_DEBUG", if self.stops_first { "step" } else { "run" }.to_string()),
            ("RAT_SCRIPT", format!("{}\n{}", program.display(), self.script)),
        ];
        if self.can_use_terminal {
            let command = std::iter::once(program.to_string_lossy().to_string()).chain(self.args.iter().cloned());
            let arguments = vec![
                ("kind", text("integrated")),
                ("title", text("Rat")),
                ("cwd", text(folder.as_deref().unwrap_or("."))),
                ("args", Json::Arr(command.map(Json::Str).collect())),
                ("env", Json::obj(env.iter().map(|(k, v)| (*k, text(v))).collect())),
            ];
            return self.send("request", vec![("command", text("runInTerminal")), ("arguments", Json::obj(arguments))]);
        }
        let mut command = Command::new(&program);
        command.args(&self.args).envs(env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(folder) = folder.filter(|f| !f.is_empty()) {
            command.current_dir(folder);
        }
        let mut child = command.spawn().map_err(|e| format!("could not start the program: {}", e))?;
        let (reads, output_read) = channel();
        if let Some(out) = child.stdout.take() {
            self.pass_on("stdout", out, reads.clone());
        }
        if let Some(err) = child.stderr.take() {
            self.pass_on("stderr", err, reads);
        }
        self.output_read = Some(output_read);
        self.child = Some(child);
        Ok(())
    }

    /// Shows what the program prints in the editor.
    fn pass_on(&self, kind: &'static str, from: impl Read + Send + 'static, reads: Sender<()>) {
        let events = self.events.clone();
        std::thread::spawn(move || {
            let _reads = reads;
            let mut from = BufReader::new(from);
            let mut line = Vec::new();
            while matches!(from.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                let output = String::from_utf8_lossy(&line).to_string();
                line.clear();
                if events.send(Event::Output(kind, output)).is_err() {
                    return;
                }
            }
        });
    }

    /// The program is there: it gets its breakpoints and can begin.
    fn start(&mut self, link: TcpStream) -> Result<(), String> {
        self.link = Some(link);
        for path in self.wanted.keys().cloned().collect::<Vec<_>>() {
            self.send_breakpoints(&path);
        }
        self.tell("go");
        Ok(())
    }

    fn read_line(&mut self, line: &str) -> Result<(), String> {
        let mut parts: VecDeque<&str> = line.split('\t').collect();
        let kind = parts.pop_front().unwrap_or_default();
        let mut next = || decoded(parts.pop_front().unwrap_or_default());
        match kind {
            "stop" => {
                self.reason = next();
                self.reading.clear();
            }
            "call" => {
                let (name, file) = (next(), next());
                self.reading.push(Call { name, file, line: next().parse().unwrap_or(0), vars: Vec::new() });
            }
            "var" => {
                let var = (next(), next());
                if let Some(call) = self.reading.last_mut() {
                    call.vars.push(var);
                }
            }
            "end" => {
                self.calls = std::mem::take(&mut self.reading);
                self.is_stopped = true;
                let reason = if self.reason == "start" { "entry" } else { &self.reason };
                let mut body = vec![("reason", text(reason)), ("threadId", number(1)), ("allThreadsStopped", Json::Bool(true))];
                if reason == "exception" {
                    body.push(("text", text("An exception that nothing catches comes from here")));
                }
                self.event("stopped", body)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn stack(&self, args: Option<&Json>) -> Vec<(&'static str, Json)> {
        let get = |key: &str| args.and_then(|a| a.get(key)).and_then(|v| v.as_usize()).unwrap_or(0);
        let shift = usize::from(!self.starts_from_one);
        let levels = Some(get("levels")).filter(|l| *l > 0).unwrap_or(usize::MAX);
        let frames = self.calls.iter().enumerate().skip(get("startFrame")).take(levels).map(|(i, call)| {
            let path = self.files.iter().find(|(f, ..)| *f == call.file).map_or(PathBuf::from(&call.file), |f| f.1.clone());
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let source = vec![("name", text(&name)), ("path", text(&crate::driver::plain_path(&path)))];
            Json::obj(vec![
                ("id", number(i + 1)),
                ("name", text(&call.name)),
                ("source", Json::obj(source)),
                ("line", number(call.line.saturating_sub(shift))),
                ("column", number(self.starts_from_one.into())),
            ])
        });
        vec![("stackFrames", Json::Arr(frames.collect())), ("totalFrames", number(self.calls.len()))]
    }

    /// Variables have the number of their call.
    fn scopes(&self, args: Option<&Json>) -> Json {
        let id = args.and_then(|a| a.get("frameId")).and_then(|v| v.as_usize()).unwrap_or(0);
        let scope = |name: &str, id: usize| {
            Json::obj(vec![("name", text(name)), ("variablesReference", number(id)), ("expensive", Json::Bool(false))])
        };
        let mut out = vec![scope("Variables", id)];
        let is_module = |i: usize| self.calls.get(i.wrapping_sub(1)).is_some_and(|c| c.name == "<module>");
        if id != self.calls.len() && is_module(self.calls.len()) {
            out.push(scope("Top-level variables", self.calls.len()));
        }
        Json::Arr(out)
    }

    fn variables(&self, args: Option<&Json>) -> Json {
        let id = args.and_then(|a| a.get("variablesReference")).and_then(|v| v.as_usize()).unwrap_or(0);
        let vars = self.calls.get(id.wrapping_sub(1)).map_or(&[][..], |c| &c.vars);
        let show = |(name, value): &(String, String)| {
            Json::obj(vec![("name", text(name)), ("value", text(value)), ("evaluateName", text(name)), ("variablesReference", number(0))])
        };
        Json::Arr(vars.iter().map(show).collect())
    }

    /// Only names: the program is compiled, so it can't run new code.
    fn evaluate(&self, args: Option<&Json>) -> Result<Vec<(&'static str, Json)>, String> {
        let name = args.and_then(|a| a.get("expression")).and_then(|e| e.as_str()).unwrap_or_default().trim();
        let id = args.and_then(|a| a.get("frameId")).and_then(|v| v.as_usize()).unwrap_or(1);
        let module = self.calls.last().filter(|c| c.name == "<module>");
        let mut places = self.calls.get(id.wrapping_sub(1)).into_iter().chain(module);
        let found = places.find_map(|c| c.vars.iter().find(|(n, _)| n == name));
        match found {
            Some((_, value)) => Ok(vec![("result", text(value)), ("variablesReference", number(0))]),
            None => Err(format!("`{}` isn't a variable with a value here. Only names of variables can be shown", name)),
        }
    }

    fn stop_program(&mut self) {
        // Without the connection, the program ends itself.
        if let Some(link) = self.link.take() {
            let _ = link.shutdown(std::net::Shutdown::Both);
        }
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn end(&mut self) -> Result<(), String> {
        if std::mem::replace(&mut self.has_ended, true) {
            return Ok(());
        }
        self.is_stopped = false;
        let code = self.child.as_mut().and_then(|c| c.wait().ok()).and_then(|s| s.code());
        let Some(output_read) = self.output_read.take() else { return self.tell_end(code) };
        let events = self.events.clone();
        std::thread::spawn(move || {
            // Another program that this one started may keep the output open, so this doesn't wait forever.
            let _ = output_read.recv_timeout(std::time::Duration::from_secs(2));
            let _ = events.send(Event::AllShown(code));
        });
        Ok(())
    }

    fn tell_end(&mut self, code: Option<i32>) -> Result<(), String> {
        if let Some(code) = code {
            self.event("exited", vec![("exitCode", Json::Num(code as f64))])?;
        }
        self.event("terminated", Vec::new())
    }
}
