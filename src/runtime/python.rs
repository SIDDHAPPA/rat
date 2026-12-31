const RAT_OBJECT_OWNER: &str = "Python";

/// The Python that the program uses, which runs beside it. Rat sends what to do, and gets the
/// result: a plain value, or a number that stands for an object which stays in Python.
struct RatPython {
    link: std::net::TcpStream,
    child: std::process::Child,
}

static RAT_PYTHON_LINK: std::sync::Mutex<Option<RatPython>> = std::sync::Mutex::new(None);
/// The numbers of the objects that the program no longer has.
static RAT_PYTHON_DROPPED: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// An object in Python.
struct RatPy(u64);

impl Drop for RatPy {
    fn drop(&mut self) {
        RAT_PYTHON_DROPPED.lock().unwrap_or_else(|e| e.into_inner()).push(self.0);
    }
}

impl RatPy {
    fn ask(&self, what: &str) -> RatAny {
        rat_python_ask(what, 1, |out| rat_python_number(b'h', self.0, out))
    }
    fn text_of(&self, what: &str) -> String {
        match self.ask(what) {
            RatAny::Str(s) => s,
            _ => String::new(),
        }
    }
}

impl RatAnyObject for RatPy {
    fn object(&self) -> *mut () {
        self as *const RatPy as *mut ()
    }
    fn id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<RatPy>()
    }
    fn class(&self) -> &'static str {
        static NAMES: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());
        let name = self.text_of("class");
        let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(known) = names.iter().find(|n| **n == name) {
            return known;
        }
        names.push(std::boxed::Box::leak(name.into_boxed_str()));
        names[names.len() - 1]
    }
    fn is_a(&self, name: &str) -> bool {
        let answer = rat_python_ask("is_a", 2, |out| {
            rat_python_number(b'h', self.0, out);
            rat_python_bytes(b's', name.as_bytes(), out);
        });
        matches!(answer, RatAny::Bool(true))
    }
    fn repr(&self) -> String {
        self.text_of("repr")
    }
    fn text(&self) -> String {
        self.text_of("str")
    }
    fn same(&self, other: &RatAny) -> bool {
        let answer = rat_python_ask("==", 2, |out| {
            rat_python_number(b'h', self.0, out);
            rat_python_write(other, out);
        });
        rat_any_truth(&answer)
    }
    fn truth(&self) -> bool {
        matches!(self.ask("truth"), RatAny::Bool(true))
    }
    fn copied(&self) -> std::sync::Arc<dyn RatAnyObject> {
        match self.ask("copy") {
            RatAny::Object(o) => o,
            _ => rat_raise("TypeError", "this Python object can't be copied".to_string()),
        }
    }
}

impl RatAny {
    fn __enter__(&self) -> RatAny {
        rat_python("enter", &[self])
    }
    /// Gives whether the exception stops here.
    fn __exit__(&self, exc: &Option<RatException>) -> bool {
        let (kind, message) = match exc {
            Some(e) => (RatAny::Str(e.kind.clone()), RatAny::Str(e.msg.clone())),
            None => (RatAny::None, RatAny::None),
        };
        rat_any_truth(&rat_python("exit", &[self, &kind, &message])) && exc.is_some()
    }
    fn is_python(&self) -> bool {
        matches!(self, RatAny::Object(o) if o.id() == std::any::TypeId::of::<RatPy>())
    }
}

fn rat_python_number(tag: u8, n: u64, out: &mut Vec<u8>) {
    out.push(tag);
    out.extend(n.to_le_bytes());
}

fn rat_python_bytes(tag: u8, bytes: &[u8], out: &mut Vec<u8>) {
    rat_python_number(tag, bytes.len() as u64, out);
    out.extend(bytes);
}

fn rat_python_write(v: &RatAny, out: &mut Vec<u8>) {
    rat_stack_check();
    let all = |tag: u8, xs: &[RatAny], out: &mut Vec<u8>| {
        rat_python_number(tag, xs.len() as u64, out);
        xs.iter().for_each(|x| rat_python_write(x, out));
    };
    match v {
        RatAny::None => out.push(b'N'),
        RatAny::Bool(b) => out.push(if *b { b'T' } else { b'F' }),
        RatAny::Int(n) => rat_python_number(b'i', *n as u64, out),
        RatAny::Float(x) => rat_python_number(b'f', x.to_bits(), out),
        RatAny::Str(s) => rat_python_bytes(b's', s.as_bytes(), out),
        RatAny::Bytes(b) => {
            rat_python_bytes(b'b', &b.0, out);
        }
        RatAny::Tuple(xs) => all(b't', xs, out),
        RatAny::List(xs) => {
            let xs = xs.read();
            if !xs.is_empty() && xs.iter().all(|x| matches!(x, RatAny::Float(_))) {
                rat_python_number(b'D', xs.len() as u64, out);
                xs.iter().for_each(|x| if let RatAny::Float(x) = x { out.extend(x.to_le_bytes()) });
            } else if !xs.is_empty() && xs.iter().all(|x| matches!(x, RatAny::Int(_))) {
                rat_python_number(b'Q', xs.len() as u64, out);
                xs.iter().for_each(|x| if let RatAny::Int(x) = x { out.extend(x.to_le_bytes()) });
            } else {
                all(b'l', &xs, out);
            }
        }
        RatAny::Dict(d) => {
            let d = d.read();
            rat_python_number(b'd', d.len() as u64, out);
            for (k, x) in d.iter() {
                rat_python_write(k, out);
                rat_python_write(x, out);
            }
        }
        RatAny::Set(s) => {
            let s = s.read();
            rat_python_number(b'e', s.len() as u64, out);
            s.iter().for_each(|x| rat_python_write(x, out));
        }
        RatAny::Object(o) => match v.object::<RatPy>() {
            Some(py) => rat_python_number(b'h', py.0, out),
            None => rat_raise("TypeError", format!("Python can't use a '{}' of the Rat program", o.class())),
        },
        RatAny::Num(x) => match *x {},
    }
}

struct RatPythonAnswer<'a> {
    left: &'a [u8],
}

impl RatPythonAnswer<'_> {
    fn number(&mut self) -> [u8; 8] {
        let mut bytes = [0; 8];
        let n = self.left.len().min(8);
        bytes[..n].copy_from_slice(&self.left[..n]);
        self.left = &self.left[n..];
        bytes
    }
    fn bytes(&mut self) -> &[u8] {
        let n = u64::from_le_bytes(self.number()) as usize;
        let (bytes, left) = self.left.split_at(n.min(self.left.len()));
        self.left = left;
        bytes
    }
    fn text(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
    /// The next value, or nothing for the mark that it has another type.
    fn value(&mut self) -> Option<RatAny> {
        rat_stack_check();
        let (tag, left) = self.left.split_first()?;
        self.left = left;
        Some(match tag {
            b'N' => RatAny::None,
            b'T' => RatAny::Bool(true),
            b'F' => RatAny::Bool(false),
            b'i' => RatAny::Int(i64::from_le_bytes(self.number())),
            b'f' => RatAny::Float(f64::from_le_bytes(self.number())),
            b's' => RatAny::Str(self.text()),
            b'b' => RatAny::Bytes(RatBytes(std::sync::Arc::new(self.bytes().to_vec()))),
            b'h' => RatAny::Object(std::sync::Arc::new(RatPy(u64::from_le_bytes(self.number())))),
            b'X' => return None,
            tag => {
                let n = u64::from_le_bytes(self.number()) as usize;
                match tag {
                    b'D' => RatAny::List(RatAnyCell::new((0..n).map(|_| RatAny::Float(f64::from_le_bytes(self.number()))).collect())),
                    b'Q' => RatAny::List(RatAnyCell::new((0..n).map(|_| RatAny::Int(i64::from_le_bytes(self.number()))).collect())),
                    b't' => RatAny::Tuple(std::sync::Arc::new((0..n).filter_map(|_| self.value()).collect())),
                    b'l' => RatAny::List(RatAnyCell::new((0..n).filter_map(|_| self.value()).collect())),
                    b'e' => RatAny::Set(RatAnyCell::new((0..n).filter_map(|_| self.value()).collect())),
                    _ => {
                        let mut d = RatDict::default();
                        for _ in 0..n {
                            if let (Some(k), Some(v)) = (self.value(), self.value()) {
                                d.insert(k, v);
                            }
                        }
                        RatAny::Dict(RatAnyCell::new(d))
                    }
                }
            }
        })
    }
}

fn rat_python_start(program: &str, folder: &str) -> RatPython {
    let cant = |why: String| -> ! { rat_raise("RuntimeError", format!("could not start Python: {}", why)) };
    let program = std::env::var("RAT_PYTHON").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| program.to_string());
    let door = match std::net::TcpListener::bind(("127.0.0.1", 0)) {
        Ok(door) => door,
        Err(e) => cant(e.to_string()),
    };
    let port = door.local_addr().map_or(0, |a| a.port());
    // Only the Python that starts here knows this.
    let token: String = (0..4).map(|_| {
        use std::hash::{BuildHasher, Hasher};
        format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())
    }).collect();
    let child = std::process::Command::new(&program)
        .args(["-c", RAT_PYTHON_HELPER])
        .env("RAT_PYTHON_LINK", format!("{}|{}|{}|{}", port, token, folder, RAT_PYTHON_ERRORS))
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(_) => cant(format!("there is no program `{}`. Install Python, or name it in `rat.toml`: `program = \"...\"` under `[python]`", program)),
    };
    let _ = door.set_nonblocking(true);
    loop {
        match door.accept() {
            Ok((mut link, _)) => {
                let _ = link.set_nonblocking(false);
                let _ = link.set_nodelay(true);
                let _ = link.set_read_timeout(Some(std::time::Duration::from_secs(10)));
                let mut got = vec![0; token.len()];
                if std::io::Read::read_exact(&mut link, &mut got).is_ok() && got == token.as_bytes() {
                    let _ = link.set_read_timeout(None);
                    return RatPython { link, child };
                }
            }
            Err(_) => {
                if let Ok(Some(status)) = child.try_wait() {
                    cant(format!("`{}` ended with {}", program, status));
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
}

std::thread_local! {
    static RAT_PYTHON_WATCH: std::cell::Cell<(u8, u32, &'static [u32])> = const { std::cell::Cell::new((0, 0, &[])) };
}

/// Lets Python check in the next thing it does if it has a list that the program has a copy of.
fn rat_python_watch(marks: u8, own: u32, lists: &'static [u32]) {
    RAT_PYTHON_WATCH.set((marks, own, lists));
}

/// Runs `what` in Python with `count` values, which `write` writes.
fn rat_python_ask(what: &str, count: u64, write: impl FnOnce(&mut Vec<u8>)) -> RatAny {
    rat_python_try(what, count, write).unwrap_or(RatAny::None)
}

fn rat_python_try(what: &str, count: u64, write: impl FnOnce(&mut Vec<u8>)) -> Option<RatAny> {
    use std::io::{Read, Write};
    let mut values = Vec::new();
    write(&mut values);
    // What Python prints comes after what Rat printed.
    rat_flush();
    let answer = {
        let mut link = RAT_PYTHON_LINK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(python) = link.as_mut() else {
            drop(link);
            rat_raise("RuntimeError", "Python isn't running any more".to_string());
        };
        let mut message = vec![0; 8];
        {
            // Objects that this message still names are held by the caller, so they aren't in here.
            let mut dropped = RAT_PYTHON_DROPPED.lock().unwrap_or_else(|e| e.into_inner());
            message.extend((dropped.len() as u64).to_le_bytes());
            dropped.drain(..).for_each(|n| message.extend(n.to_le_bytes()));
        }
        let (marks, own, lists) = RAT_PYTHON_WATCH.replace((0, 0, &[]));
        message.push(marks);
        [&[own, lists.len() as u32], lists].concat().iter().for_each(|n| message.extend(n.to_le_bytes()));
        rat_python_bytes(b's', what.as_bytes(), &mut message);
        message.extend(count.to_le_bytes());
        message.extend(values);
        let size = (message.len() - 8) as u64;
        message[..8].copy_from_slice(&size.to_le_bytes());
        let mut talk = || -> std::io::Result<Vec<u8>> {
            python.link.write_all(&message)?;
            let mut size = [0; 8];
            python.link.read_exact(&mut size)?;
            let mut answer = vec![0; u64::from_le_bytes(size) as usize];
            python.link.read_exact(&mut answer)?;
            Ok(answer)
        };
        match talk() {
            Ok(answer) => answer,
            Err(_) => {
                let how = python.child.wait().map_or(String::new(), |s| format!(" ({})", s));
                *link = None;
                drop(link);
                rat_raise("RuntimeError", format!("Python stopped in the middle of its work{}", how));
            }
        }
    };
    match answer.split_first() {
        Some((0, left)) => RatPythonAnswer { left }.value(),
        Some((2, left)) => rat_sys_exit(i64::from(left.first().copied().unwrap_or(1))),
        Some((_, left)) => {
            let mut left = RatPythonAnswer { left: left.get(1..).unwrap_or_default() };
            let kind = left.text();
            left.left = left.left.get(1..).unwrap_or_default();
            let message = left.text();
            let kind = RAT_PYTHON_ERRORS.split(',').find(|k| *k == kind).unwrap_or("Exception");
            rat_raise(kind, message)
        }
        None => None,
    }
}

/// Runs `what` in Python.
fn rat_python(what: &str, args: &[&RatAny]) -> RatAny {
    rat_python_ask(what, args.len() as u64, |out| args.iter().for_each(|a| rat_python_write(a, out)))
}

/// The value of a Python object as one of Rat, if it has the type `kind`.
fn rat_python_as(v: &RatAny, kind: &str) -> Option<RatAny> {
    let kind = RatAny::Str(kind.to_string());
    rat_python_try("as", 2, |out| [v, &kind].iter().for_each(|a| rat_python_write(a, out)))
}

fn rat_python_text(what: &str, args: &[&RatAny]) -> String {
    match rat_python(what, args) {
        RatAny::Str(s) => s,
        v => v.rat_str(),
    }
}

/// `import module`. `name` is what to take from it: nothing for the first part of `a.b`, `.` for
/// the module itself.
fn rat_any_import(module: &RatAny, name: &RatAny, program: &RatAny, folder: &RatAny) -> RatAny {
    {
        let mut link = RAT_PYTHON_LINK.lock().unwrap_or_else(|e| e.into_inner());
        if link.is_none() {
            *link = Some(rat_python_start(&program.rat_str(), &folder.rat_str()));
        }
    }
    rat_python("import", &[module, name])
}

fn rat_any_attr(v: &RatAny, name: &str) -> RatAny { rat_python("attr", &[v, &rat_any(name.to_string())]) }
fn rat_any_setattr(v: &RatAny, name: &str, x: &RatAny) { rat_python("setattr", &[v, &rat_any(name.to_string()), x]); }
fn rat_any_isa(v: &RatAny, class: &RatAny) -> bool { rat_any_truth(&rat_python("isa", &[v, class])) }
fn rat_any_format(v: &RatAny, spec: &str) -> String { rat_python_text("format", &[v, &rat_any(spec.to_string())]) }
fn rat_any_kind(name: &RatAny) -> RatAny { RatAny::Tuple(std::sync::Arc::new(vec![RatAny::Str("\0type".to_string()), name.clone()])) }
fn rat_any_dots(_: &RatAny) -> RatAny { RatAny::Tuple(std::sync::Arc::new(vec![RatAny::Str("\0...".to_string())])) }
fn rat_any_part(start: &RatAny, stop: &RatAny, step: &RatAny) -> RatAny {
    let mark = RatAny::Str("\0slice".to_string());
    RatAny::Tuple(std::sync::Arc::new(vec![mark, start.clone(), stop.clone(), step.clone()]))
}

fn rat_any_round(v: &RatAny, name: &str, args: &RatAny, named: &RatAny) -> RatAny { rat_python("method", &[v, &rat_any(name.to_string()), args, named]) }

/// `f(*args, **named)`
fn rat_any_run(f: &RatAny, args: &RatAny, named: &RatAny) -> RatAny { rat_python("call", &[f, args, named]) }

fn rat_any_method(v: &RatAny, name: &str, args: &RatAny, named: &RatAny) -> RatAny {
    match v {
        RatAny::List(_) | RatAny::Dict(_) | RatAny::Set(_) if rat_any_len(named) == 0 => {
            let args = RatAny::Tuple(std::sync::Arc::new(rat_any_items(args)));
            rat_any_call(v, &rat_any(name.to_string()), &args)
        }
        _ => rat_python("method", &[v, &rat_any(name.to_string()), args, named]),
    }
}

fn rat_any_op(sign: &str, a: &RatAny, b: &RatAny) -> RatAny {
    let is_plain = |v: &RatAny| v.number().is_some() || matches!(v, RatAny::Str(_));
    let is_list = |v: &RatAny| matches!(v, RatAny::List(_) | RatAny::Dict(_) | RatAny::Set(_));
    if is_plain(a) && is_plain(b) {
        let found = match sign {
            "+" if matches!(a, RatAny::Str(_)) => None,
            sign @ ("+" | "-" | "*" | "/" | "//" | "%" | "**") => rat_any_math(a, b, sign),
            "<" => Some(RatAny::Bool(rat_any_lt(a, b))),
            "<=" => Some(RatAny::Bool(a <= b)),
            ">" => Some(RatAny::Bool(a > b)),
            ">=" => Some(RatAny::Bool(a >= b)),
            _ => None,
        };
        if let Some(found) = found {
            return found;
        }
    }
    if !a.is_python() && !b.is_python() {
        match sign {
            "+" => return rat_any_add(a, b),
            "*" => return rat_any_mul(a, b),
            "+=" => return rat_any_iadd(a, b),
            "==" => return RatAny::Bool(a == b),
            "!=" => return RatAny::Bool(a != b),
            _ => {}
        }
        if is_list(a) && sign.ends_with('=') && !matches!(sign, "<=" | ">=") {
            rat_raise("TypeError", format!("`{}` for a {} needs a variable with its type", sign, a.type_name()));
        }
    }
    rat_python(sign, &[a, b])
}

fn rat_any_unary(sign: &str, a: &RatAny) -> RatAny { rat_python(sign, &[a]) }
