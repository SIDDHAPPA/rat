
// ---------- The debugger, only in programs built with `rat debug` or with `breakpoint()` ----------

/// A variable of a function that is running.
struct RatWatched {
    name: &'static str,
    is_set: bool,
    /// The value as text, or None if it has none now.
    show: Box<dyn Fn() -> Option<String> + Send + Sync>,
}

/// One call of a function that is running.
struct RatCall {
    id: u64,
    name: &'static str,
    caller: Option<std::sync::Arc<RatCall>>,
    /// Other tasks can run between its statements.
    is_task: bool,
    at: std::sync::Mutex<(&'static str, u32)>,
    thread: std::sync::Mutex<std::thread::ThreadId>,
    vars: std::sync::Mutex<Vec<RatWatched>>,
}

/// Belongs to a call. The end of the call drops it before the variables, which it points to.
struct RatFrame(std::sync::Arc<RatCall>);

struct RatPeek<T>(T);
// SAFETY: only the thread that runs the call uses it, see `RatCall::shown`.
unsafe impl<T> Send for RatPeek<T> {}
unsafe impl<T> Sync for RatPeek<T> {}

impl<T> RatPeek<T> {
    fn get(&self) -> &T {
        &self.0
    }
}

std::thread_local! {
    static RAT_CURRENT: std::cell::RefCell<Option<std::sync::Arc<RatCall>>> = const { std::cell::RefCell::new(None) };
    /// The debugger itself runs `__repr__` methods, which must not stop.
    static RAT_LOOKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RAT_TRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Counts the `try`s around the code that runs.
struct RatInTry;

impl RatInTry {
    fn new() -> Self {
        RAT_TRIES.with(|t| t.set(t.get() + 1));
        RatInTry
    }
}

impl Drop for RatInTry {
    fn drop(&mut self) {
        RAT_TRIES.with(|t| t.set(t.get() - 1));
    }
}

impl RatFrame {
    fn new(name: &'static str, is_task: bool) -> Self {
        static IDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        RatFrame(std::sync::Arc::new(RatCall {
            id: IDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            name,
            caller: RAT_CURRENT.with(|c| c.borrow().clone()),
            is_task,
            at: std::sync::Mutex::new(("", 0)),
            thread: std::sync::Mutex::new(std::thread::current().id()),
            vars: std::sync::Mutex::new(Vec::new()),
        }))
    }

    fn add<'a>(&self, name: &'static str, is_set: bool, show: Box<dyn Fn() -> Option<String> + 'a>) {
        // SAFETY: `drop` removes it before what it uses is gone.
        let show: Box<dyn Fn() -> Option<String>> = unsafe { std::mem::transmute(show) };
        let show = RatPeek(show);
        let show = Box::new(move || (show.get())());
        rat_lock(&self.0.vars).push(RatWatched { name, is_set, show });
    }

    fn watch<T>(&self, name: &'static str, is_set: bool, place: *const T, look: fn(&T) -> String) {
        // SAFETY: the variable lives longer than this frame, and is in the same thread.
        self.add(name, is_set, Box::new(move || Some(look(unsafe { &*place }))));
    }

    fn watch_global<T: Clone + Default>(&self, name: &'static str, global: &'static RatGlobal<T>, look: fn(&T) -> String) {
        self.add(name, true, Box::new(move || global.peek().map(|v| look(&v))));
    }

    fn watch_shared<T: Clone + Default>(&self, name: &'static str, shared: &std::sync::Arc<RatGlobal<T>>, look: fn(&T) -> String) {
        let shared = std::sync::Arc::clone(shared);
        self.add(name, true, Box::new(move || shared.peek().map(|v| look(&v))));
    }

    /// These variables have a value now.
    fn set(&self, names: &[&str]) {
        if !names.is_empty() {
            rat_lock(&self.0.vars).iter_mut().filter(|v| names.contains(&v.name)).for_each(|v| v.is_set = true);
        }
    }

    /// The program comes to this line. `new` are the variables that were just set.
    fn line(&self, file: &'static str, line: u32, new: &[&str]) {
        self.set(new);
        if RAT_LOOKING.get() {
            return;
        }
        *rat_lock(&self.0.at) = (file, line);
        *rat_lock(&self.0.thread) = std::thread::current().id();
        RAT_CURRENT.with(|c| *c.borrow_mut() = Some(self.0.clone()));
        let debugger = rat_debugger();
        if debugger.reason(&self.0).is_some() {
            debugger.stop(&self.0, None);
        }
    }
}

impl Drop for RatFrame {
    fn drop(&mut self) {
        let is_main = RAT_FIRST_THREAD.get().is_none_or(|id| *id == std::thread::current().id());
        if std::thread::panicking() && is_main && !self.0.is_task && !RAT_LOOKING.get() && RAT_TRIES.get() == 0 {
            rat_debugger().on_error(&self.0);
        }
        rat_lock(&self.0.vars).clear();
        // The last use of a variable can be in the function that called this one.
        let _ = RAT_CURRENT.try_with(|c| *c.borrow_mut() = self.0.caller.clone());
    }
}

impl RatCall {
    /// The names and values of its variables.
    fn shown(&self) -> Vec<(&'static str, String)> {
        if *rat_lock(&self.thread) != std::thread::current().id() {
            return Vec::new();
        }
        RAT_LOOKING.set(true);
        let mut out = Vec::new();
        for v in rat_lock(&self.vars).iter().filter(|v| v.is_set) {
            let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (v.show)()));
            let text = text.unwrap_or_else(|_| Some("(can't be shown)".to_string()));
            if let Some(mut text) = text {
                if let Some((end, _)) = text.char_indices().nth(2000) {
                    text.truncate(end);
                    text.push_str("...");
                }
                out.push((v.name, text));
            }
        }
        RAT_LOOKING.set(false);
        out
    }

    fn callers(self: &std::sync::Arc<Self>) -> Vec<std::sync::Arc<RatCall>> {
        let mut out = vec![self.clone()];
        while let Some(next) = out.last().and_then(|c| c.caller.clone()) {
            out.push(next);
        }
        out
    }
}

/// The text of an object: its class and fields.
fn rat_look_fields(name: &str, fields: &[(&str, &dyn Fn() -> String)]) -> String {
    let fields: Vec<String> = fields.iter().map(|(n, v)| format!("{}={}", n, v())).collect();
    format!("{}({})", name, fields.join(", "))
}

fn rat_look_items(items: impl Iterator<Item = String>, len: usize) -> String {
    let mut shown: Vec<String> = items.take(50).collect();
    if len > shown.len() {
        shown.push(format!("... {} more", len - shown.len()));
    }
    shown.join(", ")
}

/// When the program stops next.
enum RatStep {
    /// Only at a breakpoint.
    Run,
    /// At the next line, wherever that is.
    Line,
    /// At the next line of one of these calls.
    Calls(Vec<u64>),
}

struct RatDebugger {
    step: std::sync::Mutex<(RatStep, &'static str)>,
    /// The lines of breakpoints, with the number of the file in `RAT_DEBUG_LINES`.
    breaks: std::sync::Mutex<std::collections::BTreeSet<(usize, u32)>>,
    /// Is held while the program is stopped, so other threads wait at their next line.
    stopped: std::sync::Mutex<()>,
    /// The editor, if it is not the terminal that controls the program.
    editor: Option<RatEditor>,
    had_error: std::sync::atomic::AtomicBool,
    last: std::sync::Mutex<String>,
}

struct RatEditor {
    out: std::sync::Mutex<std::net::TcpStream>,
    commands: std::sync::Mutex<std::sync::mpsc::Receiver<String>>,
}

fn rat_debugger() -> &'static RatDebugger {
    static DEBUGGER: std::sync::OnceLock<RatDebugger> = std::sync::OnceLock::new();
    DEBUGGER.get_or_init(|| {
        let (editor, commands) = match std::env::var("RAT_DEBUG_PORT") {
            Ok(address) => RatEditor::connect(&address),
            Err(_) => (None, None),
        };
        let step = match std::env::var("RAT_DEBUG").as_deref() {
            Ok("step") => (RatStep::Line, "start"),
            _ => (RatStep::Run, ""),
        };
        if let Some(reader) = commands {
            std::thread::spawn(move || rat_read_editor(reader));
        }
        RatDebugger {
            step: std::sync::Mutex::new(step),
            breaks: Default::default(),
            stopped: std::sync::Mutex::new(()),
            editor,
            had_error: false.into(),
            last: std::sync::Mutex::new("next".to_string()),
        }
    })
}

type RatEditorReader = (std::io::BufReader<std::net::TcpStream>, std::sync::mpsc::Sender<String>);

impl RatEditor {
    /// `address` is the port and a secret, so that the editor knows its own program.
    fn connect(address: &str) -> (Option<RatEditor>, Option<RatEditorReader>) {
        use std::io::Write;
        let (port, secret) = address.split_once(':').unwrap_or((address, ""));
        let port: u16 = port.parse().unwrap_or(0);
        let Ok(mut out) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
            eprintln!("error: the debugger of the editor isn't there any more");
            std::process::exit(1);
        };
        let _ = out.set_nodelay(true);
        let _ = writeln!(out, "hello\t{}", secret);
        let reader = std::io::BufReader::new(out.try_clone().expect("a second handle"));
        let (send, commands) = std::sync::mpsc::channel();
        let editor = RatEditor { out: std::sync::Mutex::new(out), commands: std::sync::Mutex::new(commands) };
        (Some(editor), Some((reader, send)))
    }
}

/// Reads what the editor sends, also while the program runs.
fn rat_read_editor((mut reader, send): RatEditorReader) {
    use std::io::BufRead;
    let mut line = String::new();
    while matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
        let text = std::mem::take(&mut line).trim_end().to_string();
        let mut parts = text.split('\t');
        match parts.next().unwrap_or_default() {
            "breaks" => {
                let file: usize = parts.next().and_then(|f| f.parse().ok()).unwrap_or(usize::MAX);
                let lines = parts.next().unwrap_or_default().split(',').filter_map(|l| l.parse().ok());
                let mut breaks = rat_lock(&rat_debugger().breaks);
                breaks.retain(|(f, _)| *f != file);
                breaks.extend(lines.map(|l: u32| (file, l)));
            }
            "pause" => *rat_lock(&rat_debugger().step) = (RatStep::Line, "pause"),
            _ => {
                let _ = send.send(text);
            }
        }
    }
    // The editor is gone.
    rat_flush();
    std::process::exit(1);
}

/// Waits until the editor has set its breakpoints.
fn rat_debug_start() {
    if let Some(editor) = &rat_debugger().editor {
        let _ = rat_lock(&editor.commands).recv();
    }
}

/// `breakpoint()`
fn rat_breakpoint() {
    let here = RAT_CURRENT.with(|c| c.borrow().clone());
    if let Some(here) = here.filter(|_| !RAT_LOOKING.get()) {
        rat_debugger().stop(&here, Some("breakpoint"));
    }
}

impl RatDebugger {
    /// Why the program has to stop at the line where `here` is, if it does.
    fn reason(&self, here: &RatCall) -> Option<&'static str> {
        let (file, line) = *rat_lock(&here.at);
        {
            let breaks = rat_lock(&self.breaks);
            if !breaks.is_empty() && breaks.iter().any(|(f, l)| *l == line && RAT_DEBUG_LINES.get(*f).is_some_and(|(n, _)| *n == file)) {
                return Some("breakpoint");
            }
        }
        let step = rat_lock(&self.step);
        match &step.0 {
            RatStep::Run => None,
            RatStep::Line => Some(step.1),
            RatStep::Calls(ids) => ids.contains(&here.id).then_some(step.1),
        }
    }

    fn stop(&self, here: &std::sync::Arc<RatCall>, reason: Option<&'static str>) {
        let _stopped = rat_lock(&self.stopped);
        // Another thread may have stopped in the meantime, and the user let the program run.
        let Some(reason) = reason.or_else(|| self.reason(here)) else { return };
        *rat_lock(&self.step) = (RatStep::Run, "");
        rat_flush();
        let next = match &self.editor {
            Some(editor) => editor.ask(here, reason),
            None => self.ask_terminal(here, reason),
        };
        let ids = |skip: usize| here.callers().iter().skip(skip).map(|c| c.id).collect();
        *rat_lock(&self.step) = match next.as_str() {
            "step" => (RatStep::Line, "step"),
            "next" => (RatStep::Calls(ids(0)), "step"),
            "out" => (RatStep::Calls(ids(1)), "step"),
            _ => (RatStep::Run, ""),
        };
    }

    /// An exception that nothing catches ends the call `here`.
    fn on_error(&self, here: &std::sync::Arc<RatCall>) {
        use std::sync::atomic::Ordering::Relaxed;
        let is_asked = std::env::var_os("RAT_DEBUG").is_some() || self.editor.is_some();
        if is_asked && !RAT_EXITS.load(Relaxed) && !self.had_error.swap(true, Relaxed) {
            self.stop(here, Some("exception"));
            *rat_lock(&self.step) = (RatStep::Run, "");
        }
    }

    fn ask_terminal(&self, here: &std::sync::Arc<RatCall>, reason: &str) -> String {
        use std::io::Write;
        let calls = here.callers();
        let mut chosen = 0;
        if reason == "start" {
            println!("Rat debugger. `h` shows the commands.");
        }
        if reason == "exception" {
            println!("An exception that nothing catches comes from here:");
        }
        let place = |c: &RatCall| {
            let (file, line) = *rat_lock(&c.at);
            println!("{}:{} in {}", file, line, c.name);
            rat_show_source(file, line, 0);
        };
        place(here);
        loop {
            print!("(rat) ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            if !matches!(std::io::stdin().read_line(&mut line), Ok(n) if n > 0) {
                println!();
                return "continue".to_string();
            }
            let mut text = line.trim().to_string();
            // An empty line does the last command again.
            match text.is_empty() {
                true => text = rat_lock(&self.last).clone(),
                false => *rat_lock(&self.last) = text.clone(),
            }
            let (command, arg) = text.split_once(char::is_whitespace).unwrap_or((&text, ""));
            let arg = arg.trim();
            let call = &calls[chosen];
            match command {
                "n" | "next" => return "next".to_string(),
                "s" | "step" => return "step".to_string(),
                "o" | "out" | "r" | "return" => return "out".to_string(),
                "c" | "cont" | "continue" => return "continue".to_string(),
                "q" | "quit" | "exit" => {
                    rat_flush();
                    std::process::exit(0);
                }
                "v" | "vars" => {
                    let vars = call.shown();
                    if vars.is_empty() {
                        println!("No variables here yet.");
                    }
                    vars.iter().for_each(|(name, value)| println!("{} = {}", name, value));
                }
                "p" | "print" if !arg.is_empty() => match rat_find_shown(&calls[chosen..], arg) {
                    Some(value) => println!("{}", value),
                    None => println!("`{}` isn't a variable with a value here. `p` takes a name; `v` shows all.", arg),
                },
                "w" | "where" | "bt" => {
                    for (i, c) in calls.iter().enumerate() {
                        let (file, line) = *rat_lock(&c.at);
                        println!("{} {}:{} in {}", if i == chosen { ">" } else { " " }, file, line, c.name);
                    }
                }
                "u" | "up" if chosen + 1 < calls.len() => {
                    chosen += 1;
                    place(&calls[chosen]);
                }
                "d" | "down" if chosen > 0 => {
                    chosen -= 1;
                    place(&calls[chosen]);
                }
                "u" | "up" => println!("This is the outermost call."),
                "d" | "down" => println!("This is the innermost call."),
                "l" | "list" => {
                    let (file, line) = *rat_lock(&call.at);
                    rat_show_source(file, line, 5);
                }
                "b" | "break" if arg.is_empty() => {
                    let breaks = rat_lock(&self.breaks);
                    if breaks.is_empty() {
                        println!("No breakpoints. `b 12` sets one at line 12.");
                    }
                    breaks.iter().for_each(|(f, l)| println!("{}:{}", RAT_DEBUG_LINES[*f].0, l));
                }
                "b" | "break" | "clear" => match rat_find_line(rat_lock(&call.at).0, arg) {
                    Ok((file, line)) if command == "clear" => {
                        let was = rat_lock(&self.breaks).remove(&(file, line));
                        println!("{} {}:{}", if was { "Removed the breakpoint at" } else { "There is no breakpoint at" }, RAT_DEBUG_LINES[file].0, line);
                    }
                    Ok((file, line)) => {
                        rat_lock(&self.breaks).insert((file, line));
                        println!("Breakpoint at {}:{}", RAT_DEBUG_LINES[file].0, line);
                    }
                    Err(message) => println!("{}", message),
                },
                "h" | "help" | "?" => println!("{}", RAT_DEBUG_HELP),
                // Like `p`, if it is a name.
                _ => match rat_find_shown(&calls[chosen..], &text) {
                    Some(value) => println!("{}", value),
                    None => println!("I don't know `{}`. `h` shows the commands.", text),
                },
            }
        }
    }
}

const RAT_DEBUG_HELP: &str = "\
n  next       Go to the next line of this function
s  step       Go to the next line, also into a function that is called
o  out        Go on until this function ends
c  continue   Go on until the next breakpoint
b 12          Stop at line 12; `b util.rat:12` for another file; `b` shows all
clear 12      Remove that breakpoint
v  vars       Show all variables
p x           Show the variable x
w  where      Show the calls that led here
u  up         Look at the function that called this one
d  down       Go back from there
l  list       Show the lines around this one
q  quit       End the program
An empty line does the last command again.";

/// The value of `name` in the first of `calls`, or else a top-level variable.
fn rat_find_shown(calls: &[std::sync::Arc<RatCall>], name: &str) -> Option<String> {
    let find = |c: &RatCall| c.shown().into_iter().find(|(n, _)| *n == name).map(|(_, v)| v);
    find(&calls[0]).or_else(|| calls.last().filter(|c| c.name == "<module>").and_then(|c| find(c)))
}

/// The first line with a statement from `text` on: `12` or `util.rat:12`.
fn rat_find_line(current: &str, text: &str) -> Result<(usize, u32), String> {
    let (file, line) = text.rsplit_once(':').unwrap_or((current, text));
    let line: u32 = line.trim().parse().map_err(|_| format!("`{}` isn't the number of a line", line))?;
    let is_it = |name: &str| name == file || std::path::Path::new(name).ends_with(file);
    let Some(at) = RAT_DEBUG_LINES.iter().position(|(name, _)| is_it(name)) else {
        return Err(format!("the program has no file `{}`", file));
    };
    match RAT_DEBUG_LINES[at].1.iter().find(|l| **l >= line) {
        Some(line) => Ok((at, *line)),
        None => Err(format!("no statement in line {} or below", line)),
    }
}

/// Shows a line of the program, and `around` ones before and after it.
fn rat_show_source(file: &str, line: u32, around: u32) {
    let Ok(text) = std::fs::read_to_string(file) else { return };
    let first = line.saturating_sub(around).max(1);
    for (i, source) in text.lines().enumerate().skip(first as usize - 1).take((line + around + 1 - first) as usize) {
        println!("{} {:>4} | {}", if i as u32 + 1 == line { "->" } else { "  " }, i + 1, source);
    }
}

impl RatEditor {
    /// Tells the editor everything about this place, and waits for what to do next.
    fn ask(&self, here: &std::sync::Arc<RatCall>, reason: &str) -> String {
        use std::io::Write;
        let clean = |t: &str| t.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "\\r");
        let mut text = format!("stop\t{}\n", reason);
        for (i, call) in here.callers().iter().take(200).enumerate() {
            let (file, line) = *rat_lock(&call.at);
            text.push_str(&format!("call\t{}\t{}\t{}\n", clean(call.name), clean(file), line));
            for (name, value) in if i < 20 || call.name == "<module>" { call.shown() } else { Vec::new() } {
                text.push_str(&format!("var\t{}\t{}\n", clean(name), clean(&value)));
            }
        }
        text.push_str("end\n");
        let commands = rat_lock(&self.commands);
        let _ = rat_lock(&self.out).write_all(text.as_bytes());
        commands.recv().unwrap_or_default()
    }
}
