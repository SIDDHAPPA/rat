// Embedded Rat runtime prelude (Rust 2021).

std::thread_local! {
    static RAT_LOC: std::cell::Cell<(&'static str, u32)> = const { std::cell::Cell::new(("", 0)) };
}

#[inline(always)]
fn rat_set_loc(file: &'static str, line: u32) {
    RAT_LOC.with(|c| c.set((file, line)));
}

fn rat_get_loc() -> (&'static str, u32) {
    RAT_LOC.with(|c| c.get())
}

#[derive(Clone, Debug, PartialEq, Default)]
struct RatException {
    kind: String,
    msg: String,
    file: &'static str,
    line: u32,
    /// What `repr` gives, if that isn't the name and the message.
    shown: Option<String>,
    data: RatExcData,
}

/// The object that was raised, if its class has fields or methods.
#[derive(Clone, Default)]
struct RatExcData(Option<std::sync::Arc<std::sync::Mutex<dyn std::any::Any + Send>>>);

impl RatExcData {
    fn new<T: Send + 'static>(value: T) -> Self {
        RatExcData(Some(std::sync::Arc::new(std::sync::Mutex::new(value))))
    }

    fn get<T: Clone + 'static>(&self) -> Option<T> {
        let data = self.0.as_ref()?.lock().unwrap_or_else(|e| e.into_inner());
        data.downcast_ref::<T>().cloned()
    }
}

impl std::fmt::Debug for RatExcData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RatExcData")
    }
}

impl PartialEq for RatExcData {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

/// Classes with a field for an exception need this; the checker rejects `<` on exceptions.
impl PartialOrd for RatException {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.msg.partial_cmp(&other.msg)
    }
}

impl RatException {
    fn new(kind: impl Into<String>, msg: impl Into<String>) -> Self {
        let (file, line) = rat_get_loc();
        Self {
            kind: kind.into(),
            msg: msg.into(),
            file,
            line,
            shown: None,
            data: RatExcData::default(),
        }
    }

    /// `new`, raised in place of `self` by a `raise` without anything after it.
    fn again(&self, new: impl RatIntoExc) -> Self {
        RatException { file: self.file, line: self.line, ..new.rat_exc() }
    }
}

/// The result of the body of a `with`, and its exception for `__exit__`.
fn rat_with_exc<R>(result: Result<RatFlow<R>, RatPayload>) -> (Result<RatFlow<R>, RatPayload>, Option<RatException>) {
    match result {
        Ok(RatFlow::Raise(p)) | Err(p) => {
            let exc = rat_exc_from_payload(p);
            (Err(Box::new(exc.clone())), Some(exc))
        }
        done => (done, None),
    }
}

trait RatIntoExc {
    fn rat_exc(self) -> RatException;
}

/// `ValueError(...)` with the text and the code of each argument.
fn rat_new_exc(kind: &str, args: Vec<(String, String)>) -> RatException {
    let code = args.iter().map(|a| a.1.as_str()).collect::<Vec<_>>().join(", ");
    let mut exc = RatException::new(kind, "");
    exc.shown = Some(format!("{}({})", rat_class_name(kind), code));
    exc.msg = match args.into_iter().next() {
        None => String::new(),
        Some(_) if code.is_empty() => code,
        Some((text, repr)) if repr == code => if rat_exc_matches(&exc, &["KeyError"]) { repr } else { text },
        Some(_) => format!("({})", code),
    };
    exc
}

type RatPayload = Box<dyn std::any::Any + Send + 'static>;

enum RatFlow<R> {
    Normal,
    Return(R),
    Break,
    Continue,
    Raise(RatPayload),
}

/// Runs the code of a `try`, where an exception can be returned or can unwind.
fn rat_try<R>(body: impl FnOnce() -> RatFlow<R>) -> Result<RatFlow<R>, RatPayload> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(RatFlow::Raise(payload)) => Err(payload),
        result => result,
    }
}

/// The same for code with an `await` in it.
struct RatTryAsync<F>(std::pin::Pin<std::boxed::Box<F>>);

fn rat_try_async<R, F: std::future::Future<Output = RatFlow<R>>>(body: F) -> RatTryAsync<F> {
    RatTryAsync(std::boxed::Box::pin(body))
}

impl<R, F: std::future::Future<Output = RatFlow<R>>> std::future::Future for RatTryAsync<F> {
    type Output = Result<RatFlow<R>, RatPayload>;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let body = &mut self.0;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| body.as_mut().poll(cx))) {
            Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
            Ok(std::task::Poll::Ready(RatFlow::Raise(payload))) | Err(payload) => {
                std::task::Poll::Ready(Err(payload))
            }
            Ok(std::task::Poll::Ready(flow)) => std::task::Poll::Ready(Ok(flow)),
        }
    }
}

fn rat_exc_parent(kind: &str) -> Option<&'static str> {
    rat_user_exc_parent(kind).or_else(|| rat_builtin_exc_parent(kind))
}

fn rat_exc_matches(exc: &RatException, targets: &[&str]) -> bool {
    let mut cur = Some(exc.kind.as_str());
    while let Some(k) = cur {
        // A class with several bases is below copies of them.
        if targets.contains(&k) || k.split_once("__rat_copy_").is_some_and(|(class, _)| targets.contains(&class)) {
            return true;
        }
        cur = rat_exc_parent(k);
    }
    false
}

/// An object of a base class, seen as an object of a class that has subclasses of its own.
struct RatView<'a, T> {
    value: std::mem::ManuallyDrop<T>,
    _borrow: std::marker::PhantomData<&'a T>,
}

impl<T> RatView<'_, T> {
    fn new(value: T) -> Self {
        RatView { value: std::mem::ManuallyDrop::new(value), _borrow: std::marker::PhantomData }
    }
}

impl<T> std::ops::Deref for RatView<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

/// The same for changing the object: puts it back into `slot` at the end.
struct RatViewMut<'a, S: From<T>, T> {
    slot: &'a mut S,
    value: std::mem::ManuallyDrop<T>,
}

impl<'a, S: From<T>, T> RatViewMut<'a, S, T> {
    fn new(slot: &'a mut S, value: T) -> Self {
        RatViewMut { slot, value: std::mem::ManuallyDrop::new(value) }
    }
}

impl<S: From<T>, T> std::ops::Deref for RatViewMut<'_, S, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<S: From<T>, T> std::ops::DerefMut for RatViewMut<'_, S, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<S: From<T>, T> Drop for RatViewMut<'_, S, T> {
    fn drop(&mut self) {
        // SAFETY: `value` was read out of `slot`, and is taken only here.
        unsafe {
            let value = std::mem::ManuallyDrop::take(&mut self.value);
            std::ptr::write(self.slot, S::from(value));
        }
    }
}

fn rat_raise(kind: &str, msg: String) -> ! {
    std::panic::resume_unwind(Box::new(RatException::new(kind, msg)));
}

#[cold]
fn rat_payload(kind: &str, msg: String) -> RatPayload {
    Box::new(RatException::new(kind, msg))
}

/// The value of `result`, or else unwinds with its exception.
#[inline]
fn rat_ok<T>(result: Result<T, RatPayload>) -> T {
    result.unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

fn rat_raise_exc(exc: RatException) -> ! {
    std::panic::resume_unwind(Box::new(exc));
}

fn rat_exc_from_payload(payload: RatPayload) -> RatException {
    let payload = match payload.downcast::<RatException>() {
        Ok(exc) => return *exc,
        Err(p) => p,
    };
    let raw = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "runtime error".to_string()
    };
    if raw.contains("list index out of range") || raw.contains("tuple index out of range")
        || raw.contains("string index out of range")
        || raw.contains("pop from empty list")
        || raw.contains("pop index out of range")
    {
        RatException::new("IndexError", raw)
    } else if let Some(rest) = raw.strip_prefix("KeyError: ") {
        RatException::new("KeyError", rest.to_string())
    } else if let Some(rest) = raw.strip_prefix("ValueError: ") {
        RatException::new("ValueError", rest.to_string())
    } else if raw.contains("attempt to divide by zero")
        || raw.contains("attempt to calculate the remainder with a divisor of zero")
        || raw.contains("division by zero")
    {
        RatException::new("ZeroDivisionError", "division by zero")
    } else if raw.contains("overflow") {
        RatException::new("OverflowError", "integer overflow")
    } else if raw.contains("negative exponent") {
        RatException::new("ValueError", raw)
    } else {
        RatException::new("RuntimeError", raw)
    }
}

fn rat_unmangle(s: &str) -> String {
    if !s.starts_with("__") && s.contains("__") {
        s.replace("__", ".")
    } else {
        s.to_string()
    }
}

/// The name of a class without its module.
fn rat_class_name(kind: &str) -> String {
    let name = rat_unmangle(kind);
    name.rsplit('.').next().unwrap_or_default().to_string()
}

/// `x` as a fraction in its lowest terms.
fn rat_float_ratio(x: f64) -> (i64, i64) {
    if x.is_nan() {
        rat_raise("ValueError", "cannot convert NaN to integer ratio".to_string());
    }
    if x.is_infinite() {
        rat_raise("OverflowError", "cannot convert Infinity to integer ratio".to_string());
    }
    let (mut top, mut bottom) = (x, 1.0);
    while top.fract() != 0.0 && bottom < 2f64.powi(62) {
        top *= 2.0;
        bottom *= 2.0;
    }
    if top.fract() != 0.0 || top.abs() >= 2f64.powi(63) {
        rat_raise("OverflowError", format!("{:?} has a ratio that doesn't fit into 64 bits", x));
    }
    (top as i64, bottom as i64)
}

/// What Python shows for the class `name`. `known` has the classes and enums of the program.
fn rat_type_shown(name: String, known: &[(&str, &str)]) -> String {
    match known.iter().find(|(n, _)| *n == name) {
        Some((_, shown)) => shown.to_string(),
        None => format!("<class '{}'>", name),
    }
}

/// The kind of the exception behind `sys.exit()`. Only a bare `except:` catches it.
const RAT_SYS_EXIT: &str = "sys.exit";
/// Was `sys.exit()` called?
static RAT_EXITS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn rat_report_uncaught(payload: RatPayload) -> ! {
    let exc = rat_exc_from_payload(payload);
    if exc.kind == RAT_SYS_EXIT {
        rat_finish_threads();
        rat_flush();
        std::process::exit(exc.msg.parse::<i64>().map_or(0, |c| (c & 0xff) as i32));
    }
    rat_print_error(&exc);
    rat_finish_threads();
    rat_flush();
    std::process::exit(1);
}

fn rat_print_error(exc: &RatException) {
    rat_flush();
    let kind = rat_unmangle(&exc.kind);
    if exc.msg.is_empty() {
        eprintln!("RatError: {}", kind);
    } else {
        eprintln!("RatError: {}: {}", kind, exc.msg);
    }
    if !exc.file.is_empty() && exc.line > 0 {
        eprintln!("  --> {}:{}", exc.file, exc.line);
    }
    let is_too_large = kind == "OverflowError"
        && (exc.msg == "integer overflow" || exc.msg.ends_with("doesn't fit in 64 bits") || exc.msg.ends_with("too large for `int`"));
    if is_too_large && !RAT_BIG_INTS {
        eprintln!("  = help: for whole numbers of any size, run the program with `rat run --big-ints`");
    }
}

/// Was the program compiled with `--big-ints`?
const RAT_BIG_INTS: bool = false;

fn rat_div_or(a: f64, b: f64) -> Result<f64, RatPayload> {
    if b == 0.0 {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    Ok(a / b)
}

fn rat_div(a: f64, b: f64) -> f64 {
    if b == 0.0 {
        rat_raise("ZeroDivisionError", "division by zero".to_string());
    }
    a / b
}

fn rat_init() {
    std::panic::set_hook(Box::new(|_| {}));
    rat_stack_init();
    RAT_MAIN_STACK_LIMIT.store(
        RAT_STACK_LIMIT.with(|c| c.get()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Runs the program with room to copy and drop long linked lists, which Rust does one node
/// inside the other. The system only sets aside the memory that is used.
fn rat_on_big_stack(run: fn()) {
    const SIZE: usize = if cfg!(target_pointer_width = "64") { 1 << 30 } else { 64 << 20 };
    match std::thread::Builder::new().stack_size(SIZE).spawn(move || rat_with_blocks(run)) {
        Ok(program) => {
            let _ = program.join();
        }
        Err(_) => run(),
    }
}

// Usable stack per thread. The rest of the thread's stack is headroom for the runtime.
const RAT_THREAD_STACK: usize = 8 * 1024 * 1024;
const RAT_STACK_BUDGET: usize = 7 * 1024 * 1024;

/// Lowest usable stack address of the main thread, checked first because reading the
/// thread-local limit is slow.
static RAT_MAIN_STACK_LIMIT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

std::thread_local! {
    static RAT_STACK_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline(always)]
fn rat_stack_pos() -> usize {
    #[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
    {
        let sp: usize;
        // SAFETY: only copies the stack pointer into a register.
        unsafe {
            #[cfg(target_arch = "aarch64")]
            std::arch::asm!("mov {}, sp", out(reg) sp, options(nomem, nostack, preserves_flags));
            #[cfg(target_arch = "x86_64")]
            std::arch::asm!("mov {}, rsp", out(reg) sp, options(nomem, nostack, preserves_flags));
        }
        sp
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        let marker = 0u8;
        std::hint::black_box(&marker) as *const u8 as usize
    }
}

fn rat_stack_init() {
    RAT_STACK_LIMIT.with(|c| c.set(rat_stack_pos().saturating_sub(RAT_STACK_BUDGET)));
}

/// Called on entry to functions that can recurse, so running out of stack is a Rat error.
#[inline(always)]
fn rat_stack_check() {
    // Look at the limit only in a 4 KB window of every 32 KB of stack: frames smaller than that
    // can't jump over a window, and the headroom below the limit spans many of them.
    let pos = rat_stack_pos();
    if pos % 0x8000 < 0x1000 {
        let main_limit = RAT_MAIN_STACK_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
        if pos.wrapping_sub(main_limit) > RAT_STACK_BUDGET {
            rat_stack_check_slow();
        }
    }
}

/// Another thread, or the main thread out of stack.
#[cold]
#[inline(never)]
fn rat_stack_check_slow() {
    if rat_stack_pos() < RAT_STACK_LIMIT.with(|c| c.get()) {
        rat_recursion_error();
    }
}

#[cold]
#[inline(never)]
fn rat_recursion_error() -> ! {
    rat_raise("RecursionError", "maximum recursion depth exceeded".to_string());
}

/// The number of running threads that `spawn` started.
static RAT_THREADS: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
static RAT_THREAD_DONE: std::sync::Condvar = std::sync::Condvar::new();

fn rat_lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits for threads that nobody joined, as Python does when a program ends.
fn rat_finish_threads() {
    let mut running = rat_lock(&RAT_THREADS);
    while *running > 0 {
        running = RAT_THREAD_DONE.wait(running).unwrap_or_else(|e| e.into_inner());
    }
}

struct RatThreadRunning;

impl RatThreadRunning {
    fn new() -> Self {
        *rat_lock(&RAT_THREADS) += 1;
        Self
    }
}

impl Drop for RatThreadRunning {
    fn drop(&mut self) {
        *rat_lock(&RAT_THREADS) -= 1;
        RAT_THREAD_DONE.notify_all();
    }
}

/// What a thread and its task know about each other, so that an error is printed when
/// nobody is left to join the thread.
#[derive(Default)]
struct RatThreadLink {
    abandoned: bool,
    error: Option<RatException>,
}

type RatJoinHandle<R> = std::thread::JoinHandle<Result<R, RatPayload>>;

struct RatThread<R> {
    handle: Option<RatJoinHandle<R>>,
    link: std::sync::Arc<std::sync::Mutex<RatThreadLink>>,
}

impl<R> RatThread<R> {
    fn join(mut self) -> R {
        let result = match self.handle.take() {
            Some(h) => h.join(),
            None => rat_raise("RuntimeError", "task already awaited".to_string()),
        };
        rat_lock(&self.link).error = None;
        match result {
            Ok(Ok(v)) => v,
            Ok(Err(p)) | Err(p) => std::panic::resume_unwind(p),
        }
    }
}

impl<R> Drop for RatThread<R> {
    fn drop(&mut self) {
        let mut link = rat_lock(&self.link);
        link.abandoned = true;
        if let Some(exc) = link.error.take() {
            rat_print_error(&exc);
        }
    }
}

fn rat_spawn_thread<R: Send + 'static>(
    f: impl FnOnce() -> Result<R, RatPayload> + Send + 'static,
) -> RatTask<R> {
    let running = RatThreadRunning::new();
    let link = std::sync::Arc::new(std::sync::Mutex::new(RatThreadLink::default()));
    let link2 = std::sync::Arc::clone(&link);
    if !rat_has_threads() {
        let _ = RAT_FIRST_THREAD.set(rat_thread_id());
        RAT_HAS_THREADS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let started = std::thread::Builder::new()
        .stack_size(RAT_THREAD_STACK)
        .spawn(move || {
            let _running = running;
            rat_stack_init();
            rat_with_blocks(|| match f() {
                Ok(v) => Ok(v),
                Err(p) => {
                    let exc = rat_exc_from_payload(p);
                    if exc.kind != RAT_SYS_EXIT {
                        let mut link = rat_lock(&link2);
                        if link.abandoned {
                            rat_print_error(&exc);
                        } else {
                            link.error = Some(exc.clone());
                        }
                    }
                    Err(std::boxed::Box::new(exc) as RatPayload)
                }
            })
        });
    match started {
        Ok(jh) => RatTask::from_thread(RatThread {
            handle: Some(jh),
            link,
        }),
        Err(e) => rat_raise("RuntimeError", format!("could not start thread: {}", e)),
    }
}

/// Output that goes to a file or another program and isn't written yet.
struct RatOutput {
    text: Vec<u8>,
    written_at: Option<std::time::Instant>,
}

static RAT_OUTPUT: std::sync::Mutex<RatOutput> =
    std::sync::Mutex::new(RatOutput { text: Vec::new(), written_at: None });

impl RatOutput {
    fn write(&mut self) -> std::io::Result<()> {
        use std::io::Write;
        self.written_at = Some(std::time::Instant::now());
        let mut out = std::io::stdout().lock();
        let result = out.write_all(&self.text).and_then(|_| out.flush());
        self.text.clear();
        result
    }
}

/// Is output collected and written in big pieces? Not on a terminal, and not if Rust code of
/// the program may print too.
fn rat_collects_output() -> bool {
    use std::io::IsTerminal;
    static COLLECTS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *COLLECTS.get_or_init(|| !RAT_USES_RUST_CODE && !std::io::stdout().is_terminal())
}

/// Writes what `print` has collected, before anything else that others can notice.
fn rat_flush() {
    rat_flush_files();
    let mut out = rat_lock(&RAT_OUTPUT);
    if out.text.is_empty() {
        return;
    }
    if let Err(e) = out.write() {
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("RatError: OSError: can't write output: {}", e);
        }
        std::process::exit(1);
    }
}

/// Prints like Python's `print`. Ends the program quietly if nobody reads the output
/// any more, as in `rat run x.rat | head`.
fn rat_print(parts: &[String], sep: &str, end: &str) {
    use std::io::Write;
    fn write_to(out: &mut impl Write, parts: &[String], sep: &str, end: &str) -> std::io::Result<()> {
        for (i, p) in parts.iter().enumerate() {
            if i > 0 {
                out.write_all(sep.as_bytes())?;
            }
            out.write_all(p.as_bytes())?;
        }
        out.write_all(end.as_bytes())
    }
    let result = if rat_collects_output() {
        let mut out = rat_lock(&RAT_OUTPUT);
        let _ = write_to(&mut out.text, parts, sep, end);
        // A program that prints now and then shows it right away.
        if out.text.len() >= RAT_FULL || out.written_at.is_none_or(|t| t.elapsed() >= RAT_SOON) {
            out.write()
        } else {
            Ok(())
        }
    } else {
        write_to(&mut std::io::stdout().lock(), parts, sep, end)
    };
    if let Err(e) = result {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(1);
        }
        rat_raise("OSError", format!("can't write output: {}", e));
    }
}

trait RatShow {
    fn rat_repr(&self) -> String;
    fn rat_str(&self) -> String {
        self.rat_repr()
    }
}

impl RatShow for i64 {
    fn rat_repr(&self) -> String {
        self.to_string()
    }
}

impl RatShow for f64 {
    fn rat_repr(&self) -> String {
        if self.is_nan() {
            "nan".to_string()
        } else if self.is_infinite() {
            if self.is_sign_negative() {
                "-inf".to_string()
            } else {
                "inf".to_string()
            }
        } else if *self != 0.0 && !(1e-4..1e16).contains(&self.abs()) {
            // Like Python: `1e+16`, `1.5e-07`.
            let s = format!("{:e}", self);
            match s.split_once('e') {
                Some((m, e)) => {
                    let (sign, digits) = match e.strip_prefix('-') {
                        Some(d) => ('-', d),
                        None => ('+', e),
                    };
                    format!("{}e{}{:0>2}", m, sign, digits)
                }
                None => s,
            }
        } else {
            format!("{:?}", self)
        }
    }
}

impl RatShow for bool {
    fn rat_repr(&self) -> String {
        if *self { "True" } else { "False" }.to_string()
    }
}

/// A string in quotes, written as Python's `repr` writes it.
fn rat_repr_str(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_ascii() && !c.is_control() => out.push(c),
            c if rat_is_printable(c) => out.push(c),
            c => out.push_str(&match c as u32 {
                n @ 0..=0xff => format!("\\x{:02x}", n),
                n @ 0..=0xffff => format!("\\u{:04x}", n),
                n => format!("\\U{:08x}", n),
            }),
        }
    }
    out.push(quote);
    out
}

/// Can a text show `c`, unlike an invisible character?
fn rat_is_printable(c: char) -> bool {
    // After another character, Rust only escapes those that can't be seen.
    let text: String = ['a', c].iter().collect();
    let is_plain = matches!(c, '\'' | '"' | '\\' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}'
        | '\u{e0100}'..='\u{e01ef}');
    is_plain || text.escape_debug().count() == 2
}

/// `dict_keys([1, 2])` and the like.
fn rat_show_view<T: RatShow>(name: &str, items: &T) -> String {
    format!("{}({})", name, items.rat_repr())
}

impl RatShow for String {
    fn rat_repr(&self) -> String {
        rat_repr_str(self)
    }
    fn rat_str(&self) -> String {
        self.clone()
    }
}

impl RatShow for &str {
    fn rat_repr(&self) -> String {
        rat_repr_str(self)
    }
    fn rat_str(&self) -> String {
        (*self).to_string()
    }
}

impl RatShow for () {
    fn rat_repr(&self) -> String {
        "None".to_string()
    }
}

/// The value `()`. Rust's own `()` stands for `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct RatEmptyTuple;

impl RatShow for RatEmptyTuple {
    fn rat_repr(&self) -> String {
        "()".to_string()
    }
}

impl RatShow for RatException {
    fn rat_repr(&self) -> String {
        if let Some(shown) = &self.shown {
            return shown.clone();
        }
        // The text of a `KeyError` is already the key as code.
        let msg = if rat_exc_matches(self, &["KeyError"]) {
            self.msg.clone()
        } else {
            rat_repr_str(&self.msg)
        };
        format!("{}({})", rat_class_name(&self.kind), msg)
    }
    fn rat_str(&self) -> String {
        self.msg.clone()
    }
}

impl<T: RatShow> RatShow for Box<T> {
    fn rat_repr(&self) -> String {
        (**self).rat_repr()
    }
    fn rat_str(&self) -> String {
        (**self).rat_str()
    }
}

impl<T: RatShow> RatShow for Option<T> {
    fn rat_repr(&self) -> String {
        match self {
            None => "None".to_string(),
            Some(v) => v.rat_repr(),
        }
    }
    fn rat_str(&self) -> String {
        match self {
            None => "None".to_string(),
            Some(v) => v.rat_str(),
        }
    }
}

impl<T: RatShow> RatShow for Vec<T> {
    fn rat_repr(&self) -> String {
        let items: Vec<String> = self.iter().map(|x| x.rat_repr()).collect();
        format!("[{}]", items.join(", "))
    }
}

/// A tuple of any length.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct RatTuple<T> {
    tuple_items: Vec<T>,
}

impl<T> Default for RatTuple<T> {
    fn default() -> Self {
        RatTuple { tuple_items: Vec::new() }
    }
}

impl<T: RatShow> RatShow for RatTuple<T> {
    fn rat_repr(&self) -> String {
        let items: Vec<String> = self.tuple_items.iter().map(|x| x.rat_repr()).collect();
        let comma = if items.len() == 1 { "," } else { "" };
        format!("({}{})", items.join(", "), comma)
    }
}

/// The operations of `dict`.
trait RatMap {
    type Key: RatShow;
    type Value;
    fn find(&self, k: &Self::Key) -> Option<&Self::Value>;
    fn find_mut(&mut self, k: &Self::Key) -> Option<&mut Self::Value>;
    fn take(&mut self, k: &Self::Key) -> Option<Self::Value>;
}

impl<K: std::hash::Hash + Eq + RatShow, V> RatMap for RatDict<K, V> {
    type Key = K;
    type Value = V;

    fn find(&self, k: &K) -> Option<&V> {
        self.get(k)
    }

    fn find_mut(&mut self, k: &K) -> Option<&mut V> {
        self.get_mut(k)
    }

    fn take(&mut self, k: &K) -> Option<V> {
        self.remove(k)
    }
}

/// A `dict`: finds keys by hash, and keeps them in the order they were added.
struct RatDict<K, V> {
    /// `None` marks a removed entry, so that the others don't have to move.
    entries: Vec<Option<(K, V)>>,
    /// For each slot, part of the key's hash and the entry's position plus one. 0 is empty.
    /// The length is a power of two, and a key is in the first free slot from its own one on.
    slots: Vec<(u32, u32)>,
    len: usize,
    /// All entries before this one are removed.
    first: u32,
    /// Tells the dict that a loop goes over from others that take its place. 0 is none.
    id: std::sync::atomic::AtomicU32,
}

impl<K: Clone, V: Clone> Clone for RatDict<K, V> {
    fn clone(&self) -> Self {
        let (entries, slots) = (self.entries.clone(), self.slots.clone());
        Self { entries, slots, len: self.len, first: self.first, id: Default::default() }
    }
}

/// What a loop over a dict or set remembers, to find out that the body changes it.
struct RatWatch<K> {
    id: u32,
    len: usize,
    last: Option<K>,
}

impl<K: Clone + PartialEq, V> RatDict<K, V> {
    #[inline(never)]
    fn rat_watch(&self) -> RatWatch<K> {
        use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let new = NEXT.fetch_add(1, Relaxed).max(1);
        // It has one already in a loop inside of another.
        let id = self.id.compare_exchange(0, new, Relaxed, Relaxed).map_or_else(|old| old, |_| new);
        RatWatch { id, len: self.len, last: self.keys().next_back().cloned() }
    }

    #[inline]
    fn rat_changed(&self, watch: &RatWatch<K>, is_end: bool) -> Option<&'static str> {
        if self.id.load(std::sync::atomic::Ordering::Relaxed) != watch.id {
            return None;
        }
        if self.len != watch.len {
            return Some("dictionary changed size during iteration");
        }
        (is_end && self.keys().next_back() != watch.last.as_ref()).then_some("dictionary keys changed during iteration")
    }
}

trait RatWatchSet {
    fn rat_watch(&self) -> usize;
    fn rat_changed(&self, len: &usize, is_end: bool) -> Option<&'static str>;
}

impl<T> RatWatchSet for std::collections::BTreeSet<T> {
    fn rat_watch(&self) -> usize {
        self.len()
    }

    #[inline]
    fn rat_changed(&self, len: &usize, _is_end: bool) -> Option<&'static str> {
        (self.len() != *len).then_some("Set changed size during iteration")
    }
}

/// Hashes keys quickly. The seed differs in every run, so input can't be made to collide.
struct RatHasher(u64);

fn rat_hash_mix(a: u64, b: u64) -> u64 {
    let r = (a as u128).wrapping_mul(b as u128);
    (r as u64) ^ ((r >> 64) as u64)
}

impl std::hash::Hasher for RatHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.write_u64(u64::from_le_bytes(chunk.try_into().unwrap()));
        }
        let mut last = 0;
        for &b in chunks.remainder() {
            last = last << 8 | b as u64;
        }
        // The length tells apart texts that differ only in zero bytes at the end.
        self.write_u64(last);
        self.write_u64(bytes.len() as u64);
    }

    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }

    fn write_i64(&mut self, n: i64) {
        self.write_u64(n as u64);
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = rat_hash_mix(self.0 ^ n, 0x9e37_79b9_7f4a_7c15);
    }

    fn finish(&self) -> u64 {
        rat_hash_mix(self.0, 0xd6e8_feb8_6659_fd93)
    }
}

fn rat_hash<K: std::hash::Hash>(k: &K) -> u32 {
    static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let seed = *SEED.get_or_init(|| {
        use std::hash::{BuildHasher, Hasher};
        std::collections::hash_map::RandomState::new().build_hasher().finish()
    });
    let mut h = RatHasher(seed);
    k.hash(&mut h);
    std::hash::Hasher::finish(&h) as u32
}

impl<K, V> RatDict<K, V> {
    fn new() -> Self {
        Self { entries: Vec::new(), slots: Vec::new(), len: 0, first: 0, id: Default::default() }
    }

    fn len(&self) -> usize {
        self.len
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn clear(&mut self) {
        *self = Self { id: std::mem::take(&mut self.id), ..Self::new() };
    }

    fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> {
        self.entries[(self.first as usize).min(self.entries.len())..].iter().flatten().map(|(k, v)| (k, v))
    }

    fn keys(&self) -> impl DoubleEndedIterator<Item = &K> {
        self.iter().map(|(k, _)| k)
    }

    fn values(&self) -> impl DoubleEndedIterator<Item = &V> {
        self.iter().map(|(_, v)| v)
    }

    /// Puts entry number `at` in the first free slot for `hash`.
    fn fill_slot(&mut self, hash: u32, at: usize) {
        let mask = self.slots.len() - 1;
        let mut i = hash as usize & mask;
        while self.slots[i].1 != 0 {
            i = (i + 1) & mask;
        }
        self.slots[i] = (hash, at as u32 + 1);
    }
}

impl<K: std::hash::Hash + Eq, V> RatDict<K, V> {
    /// The slot and the entry number of `k`.
    fn position(&self, k: &K, hash: u32) -> Option<(usize, usize)> {
        if self.slots.is_empty() {
            return None;
        }
        let mask = self.slots.len() - 1;
        let mut i = hash as usize & mask;
        loop {
            let (h, at) = self.slots[i];
            if at == 0 {
                return None;
            }
            let at = at as usize - 1;
            if h == hash && self.entries[at].as_ref().is_some_and(|e| e.0 == *k) {
                return Some((i, at));
            }
            i = (i + 1) & mask;
        }
    }

    fn get(&self, k: &K) -> Option<&V> {
        let (_, at) = self.position(k, rat_hash(k))?;
        self.entries[at].as_ref().map(|e| &e.1)
    }

    fn get_mut(&mut self, k: &K) -> Option<&mut V> {
        let (_, at) = self.position(k, rat_hash(k))?;
        self.entries[at].as_mut().map(|e| &mut e.1)
    }

    fn contains_key(&self, k: &K) -> bool {
        self.position(k, rat_hash(k)).is_some()
    }

    fn insert(&mut self, k: K, v: V) -> Option<V> {
        let hash = rat_hash(&k);
        if let Some((_, at)) = self.position(&k, hash) {
            return self.entries[at].as_mut().map(|e| std::mem::replace(&mut e.1, v));
        }
        // At least a quarter of the slots stay free, so searches are short.
        if (self.entries.len() + 1) * 4 > self.slots.len() * 3 {
            self.rebuild();
        }
        self.fill_slot(hash, self.entries.len());
        self.entries.push(Some((k, v)));
        self.len += 1;
        None
    }

    /// Drops the removed entries and makes room for more.
    fn rebuild(&mut self) {
        self.entries.retain(|e| e.is_some());
        self.first = 0;
        let slots = ((self.len + 1) * 2).next_power_of_two().max(8);
        if slots > u32::MAX as usize {
            panic!("MemoryError: too many keys in a dict");
        }
        self.slots.clear();
        self.slots.resize(slots, (0, 0));
        for at in 0..self.entries.len() {
            if let Some((k, _)) = &self.entries[at] {
                let hash = rat_hash(k);
                self.fill_slot(hash, at);
            }
        }
    }

    fn remove(&mut self, k: &K) -> Option<V> {
        let (mut hole, at) = self.position(k, rat_hash(k))?;
        let (_, v) = self.entries[at].take()?;
        self.len -= 1;
        while let Some(None) = self.entries.get(self.first as usize) {
            self.first += 1;
        }
        // Move later keys back, so that no search stops at the hole before it finds them.
        let mask = self.slots.len() - 1;
        let mut i = hole;
        loop {
            i = (i + 1) & mask;
            let (hash, at) = self.slots[i];
            if at == 0 {
                break;
            }
            let from_home = i.wrapping_sub(hash as usize) & mask;
            if from_home >= i.wrapping_sub(hole) & mask {
                self.slots[hole] = self.slots[i];
                hole = i;
            }
        }
        self.slots[hole] = (0, 0);
        if self.entries.len() > 2 * self.len + 16 {
            self.rebuild();
        }
        Some(v)
    }
}

impl<K, V> IntoIterator for RatDict<K, V> {
    type Item = (K, V);
    type IntoIter = std::iter::Flatten<std::vec::IntoIter<Option<(K, V)>>>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter().flatten()
    }
}

impl<K, V> Default for RatDict<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: std::hash::Hash + Eq, V> Extend<(K, V)> for RatDict<K, V> {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, items: I) {
        for (k, v) in items {
            self.insert(k, v);
        }
    }
}

impl<K: std::hash::Hash + Eq, V> FromIterator<(K, V)> for RatDict<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(items: I) -> Self {
        let mut d = Self::new();
        for (k, v) in items {
            d.insert(k, v);
        }
        d
    }
}

/// Equal keys and values make equal dicts, whatever their order.
impl<K: std::hash::Hash + Eq, V: PartialEq> PartialEq for RatDict<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

/// Classes with a `dict` field need this; the checker rejects `<` on dicts.
impl<K: std::hash::Hash + Eq + PartialOrd, V: PartialOrd> PartialOrd for RatDict<K, V> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.iter().partial_cmp(other.iter())
    }
}

impl<K: std::fmt::Debug, V: std::fmt::Debug> std::fmt::Debug for RatDict<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K: RatShow, V: RatShow> RatShow for RatDict<K, V> {
    fn rat_repr(&self) -> String {
        let items: Vec<String> = self
            .iter()
            .map(|(k, v)| format!("{}: {}", k.rat_repr(), v.rat_repr()))
            .collect();
        format!("{{{}}}", items.join(", "))
    }
}

impl<T: RatShow> RatShow for std::collections::BTreeSet<T> {
    fn rat_repr(&self) -> String {
        if self.is_empty() {
            return "set()".to_string();
        }
        let items: Vec<String> = self.iter().map(|v| v.rat_repr()).collect();
        format!("{{{}}}", items.join(", "))
    }
}

fn rat_set_remove<T: Ord + RatShow>(s: &mut std::collections::BTreeSet<T>, v: &T) {
    rat_ok(rat_set_remove_or(s, v))
}

fn rat_set_remove_or<T: Ord + RatShow>(
    s: &mut std::collections::BTreeSet<T>,
    v: &T,
) -> Result<(), RatPayload> {
    if !s.remove(v) {
        return Err(rat_payload("KeyError", v.rat_repr()));
    }
    Ok(())
}

fn rat_set_pop<T: Ord + Clone>(s: &mut std::collections::BTreeSet<T>) -> T {
    rat_ok(rat_set_pop_or(s))
}

fn rat_set_pop_or<T: Ord + Clone>(s: &mut std::collections::BTreeSet<T>) -> Result<T, RatPayload> {
    Ok(match s.pop_first() {
        Some(v) => v,
        None => return Err(rat_payload("KeyError", "'pop from an empty set'".to_string())),
    })
}

fn rat_list_del<T>(v: &mut Vec<T>, idx: i64) {
    rat_ok(rat_list_del_or(v, idx))
}

fn rat_list_del_or<T>(v: &mut Vec<T>, idx: i64) -> Result<(), RatPayload> {
    let len = v.len() as i64;
    let i = if idx < 0 { idx + len } else { idx };
    if i < 0 || i >= len {
        return Err(rat_payload("IndexError", "list index out of range".to_string()));
    }
    v.remove(i as usize);
    Ok(())
}

/// The value of a field that a check found not to be None.
fn rat_not_none<T>(value: Option<T>) -> T {
    match value {
        Some(v) => v,
        None => rat_raise("RuntimeError", "a field became None after it was checked".to_string()),
    }
}

fn rat_dict_del<M: RatMap>(m: &mut M, k: &M::Key) {
    rat_ok(rat_dict_del_or(m, k))
}

fn rat_dict_del_or<M: RatMap>(m: &mut M, k: &M::Key) -> Result<(), RatPayload> {
    rat_dict_pop_or(m, k).map(|_| ())
}

impl<A: RatShow> RatShow for (A,) {
    fn rat_repr(&self) -> String {
        format!("({},)", self.0.rat_repr())
    }
}

macro_rules! rat_show_tuple {
    ($($t:ident $i:tt),+) => {
        impl<$($t: RatShow),+> RatShow for ($($t),+) {
            fn rat_repr(&self) -> String {
                format!("({})", [$(self.$i.rat_repr()),+].join(", "))
            }
        }
    };
}

rat_show_tuple!(A 0, B 1);
rat_show_tuple!(A 0, B 1, C 2);
rat_show_tuple!(A 0, B 1, C 2, D 3);
rat_show_tuple!(A 0, B 1, C 2, D 3, E 4);
rat_show_tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
rat_show_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
rat_show_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

/// How a value is written in an f-string: `{x:>10,.2f}`. The compiler checked that it fits.
struct RatFormat {
    fill: char,
    align: char,
    sign: char,
    prefix: bool,
    width: usize,
    group: Option<char>,
    precision: Option<usize>,
    /// A space if the spec has none.
    kind: char,
}

/// `sign` and `text`, filled up to the width.
fn rat_format_pad(sign: &str, text: &str, f: &RatFormat) -> String {
    let len = sign.chars().count() + text.chars().count();
    let pad = f.width.saturating_sub(len);
    let fill = |n: usize| f.fill.to_string().repeat(n);
    match f.align {
        '<' => format!("{}{}{}", sign, text, fill(pad)),
        '^' => format!("{}{}{}{}", fill(pad / 2), sign, text, fill(pad - pad / 2)),
        '=' => format!("{}{}{}", sign, fill(pad), text),
        _ => format!("{}{}{}", fill(pad), sign, text),
    }
}

fn rat_format_text(s: String, f: &RatFormat) -> String {
    match f.precision {
        Some(n) => rat_format_pad("", &s.chars().take(n).collect::<String>(), f),
        None => rat_format_pad("", &s, f),
    }
}

/// A number: its sign, `0x` or nothing, the digits before the point, and the rest.
fn rat_format_number(negative: bool, prefix: &str, digits: &str, rest: &str, f: &RatFormat) -> String {
    let sign = match f.sign {
        _ if negative => "-",
        '+' => "+",
        ' ' => " ",
        _ => "",
    };
    let sign = format!("{}{}", sign, prefix);
    let is_number = digits.starts_with(|c: char| c.is_ascii_hexdigit()) && digits != "inf";
    let Some(mark) = f.group.filter(|_| is_number) else {
        return rat_format_pad(&sign, &format!("{}{}", digits, rest), f);
    };
    let size = if matches!(f.kind, 'b' | 'o' | 'x' | 'X') { 4 } else { 3 };
    let mut count = digits.len();
    if f.fill == '0' && f.align == '=' {
        // The zeros in front are grouped too.
        while sign.len() + count + (count - 1) / size + rest.len() < f.width {
            count += 1;
        }
    }
    let digits = format!("{:0>1$}", digits, count);
    let mut text = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (count - i) % size == 0 {
            text.push(mark);
        }
        text.push(c);
    }
    text.push_str(rest);
    rat_format_pad(&sign, &text, f)
}

fn rat_format_int(n: i64, f: &RatFormat) -> String {
    let size = n.unsigned_abs();
    let (prefix, digits) = match f.kind {
        'b' => ("0b", format!("{:b}", size)),
        'o' => ("0o", format!("{:o}", size)),
        'x' => ("0x", format!("{:x}", size)),
        'X' => ("0X", format!("{:X}", size)),
        'c' => {
            let c = u32::try_from(n).ok().and_then(char::from_u32).unwrap_or_else(|| {
                rat_raise("OverflowError", format!("{} isn't the number of a character", n))
            });
            return rat_format_pad("", &c.to_string(), f);
        }
        _ => ("", size.to_string()),
    };
    rat_format_number(n < 0, if f.prefix { prefix } else { "" }, &digits, "", f)
}

/// `1.5e+07`, with `digits` digits after the point.
fn rat_format_exp(x: f64, digits: usize) -> (String, i32) {
    let text = format!("{:.*e}", digits, x);
    let (number, exp) = text.split_once('e').unwrap_or((&text, "0"));
    (number.to_string(), exp.parse().unwrap_or(0))
}

/// The shortest of `1500` and `1.5e+07`, with up to `digits` digits in all.
fn rat_format_general(x: f64, digits: usize, keep_point: bool, keep_zeros: bool) -> String {
    let digits = digits.max(1);
    let (number, exp) = rat_format_exp(x, digits - 1);
    let short = |s: &str| {
        if keep_zeros {
            if s.contains('.') { s.to_string() } else { format!("{}.", s) }
        } else if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    let limit = digits as i32 - if keep_point { 1 } else { 0 };
    if exp < -4 || exp >= limit {
        return format!("{}e{}{:02}", short(&number), if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let text = short(&format!("{:.*}", (digits as i32 - 1 - exp).max(0) as usize, x));
    if keep_point && !text.contains('.') {
        return format!("{}.0", text);
    }
    text
}

fn rat_format_float(x: f64, f: &RatFormat) -> String {
    let size = x.abs();
    let mut text = if x.is_nan() {
        "nan".to_string()
    } else if x.is_infinite() {
        "inf".to_string()
    } else {
        match (f.kind, f.precision) {
            ('e' | 'E', digits) => {
                let (number, exp) = rat_format_exp(size, digits.unwrap_or(6));
                format!("{}e{}{:02}", number, if exp < 0 { '-' } else { '+' }, exp.abs())
            }
            ('f' | 'F', digits) => format!("{:.*}", digits.unwrap_or(6), size),
            ('g' | 'G' | 'n', digits) => rat_format_general(size, digits.unwrap_or(6), false, f.prefix),
            ('%', digits) => {
                let size = size * 100.0;
                if size.is_infinite() {
                    "inf".to_string()
                } else {
                    format!("{:.*}", digits.unwrap_or(6), size)
                }
            }
            (_, Some(digits)) => rat_format_general(size, digits, true, f.prefix),
            (_, None) => size.rat_repr(),
        }
    };
    let end = text.find('e').unwrap_or(text.len());
    if f.prefix && size.is_finite() && !text[..end].contains('.') {
        text.insert(end, '.');
    }
    if f.kind == '%' {
        text.push('%');
    }
    if matches!(f.kind, 'E' | 'F' | 'G') {
        text = text.to_uppercase();
    }
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, rest) = text.split_at(end);
    rat_format_number(x.is_sign_negative() && !x.is_nan(), "", digits, rest, f)
}

fn rat_norm_index(len: usize, idx: i64) -> Option<usize> {
    let i = if idx < 0 { idx + len as i64 } else { idx };
    if i < 0 || i >= len as i64 {
        None
    } else {
        Some(i as usize)
    }
}

fn rat_at<T>(xs: &Vec<T>, idx: i64) -> &T {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => &xs[i],
        None => panic!("list index out of range"),
    }
}

fn rat_at_or<T>(xs: &Vec<T>, idx: i64) -> Result<&T, RatPayload> {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => Ok(&xs[i]),
        None => Err(rat_payload("IndexError", "list index out of range".to_string())),
    }
}

fn rat_tuple_at<T>(xs: &Vec<T>, idx: i64) -> &T {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => &xs[i],
        None => panic!("tuple index out of range"),
    }
}

fn rat_tuple_at_or<T>(xs: &Vec<T>, idx: i64) -> Result<&T, RatPayload> {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => Ok(&xs[i]),
        None => Err(rat_payload("IndexError", "tuple index out of range".to_string())),
    }
}

fn rat_at_mut<T>(xs: &mut Vec<T>, idx: i64) -> &mut T {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => &mut xs[i],
        None => panic!("list index out of range"),
    }
}

fn rat_at_mut_or<T>(xs: &mut Vec<T>, idx: i64) -> Result<&mut T, RatPayload> {
    Ok(match rat_norm_index(xs.len(), idx) {
        Some(i) => &mut xs[i],
        None => return Err(rat_payload("IndexError", "list index out of range".to_string())),
    })
}

fn rat_list_pop<T>(xs: &mut Vec<T>, idx: Option<i64>) -> T {
    if xs.is_empty() {
        panic!("pop from empty list");
    }
    match idx {
        None => xs.pop().unwrap(),
        Some(i) => match rat_norm_index(xs.len(), i) {
            Some(pos) => xs.remove(pos),
            None => panic!("pop index out of range"),
        },
    }
}

fn rat_list_pop_or<T>(xs: &mut Vec<T>, idx: Option<i64>) -> Result<T, RatPayload> {
    if xs.is_empty() {
        return Err(rat_payload("IndexError", "pop from empty list".to_string()));
    }
    Ok(match idx {
        None => xs.pop().unwrap(),
        Some(i) => match rat_norm_index(xs.len(), i) {
            Some(pos) => xs.remove(pos),
            None => return Err(rat_payload("IndexError", "pop index out of range".to_string())),
        },
    })
}

fn rat_list_insert<T>(xs: &mut Vec<T>, idx: i64, val: T) {
    let len = xs.len() as i64;
    let pos = if idx < 0 {
        (idx + len).max(0) as usize
    } else {
        (idx as usize).min(xs.len())
    };
    xs.insert(pos, val);
}

/// `xs[start:stop] = items`
fn rat_set_slice<T>(xs: &mut Vec<T>, items: Vec<T>, start: i64, stop: i64) {
    let len = xs.len() as i64;
    let place = |i: i64| (if i < 0 { i + len } else { i }).clamp(0, len) as usize;
    let start = place(start);
    xs.splice(start..place(stop).max(start), items);
}

/// `xs[start:stop:step] = items`
fn rat_set_slice_by<T>(xs: &mut Vec<T>, items: Vec<T>, start: i64, stop: i64, step: i64) {
    rat_ok(rat_set_slice_by_or(xs, items, start, stop, step))
}

fn rat_set_slice_by_or<T>(xs: &mut Vec<T>, items: Vec<T>, start: i64, stop: i64, step: i64) -> Result<(), RatPayload> {
    let end = |i: i64| Some(i).filter(|i| *i != i64::MIN);
    let len = xs.len() as i64;
    if step == 1 {
        rat_set_slice(xs, items, end(start).unwrap_or(0), end(stop).unwrap_or(len));
        return Ok(());
    }
    let (first, count) = if step > 0 {
        let place = |i: i64| (if i < 0 { i + len } else { i }).clamp(0, len);
        let (a, b) = (place(end(start).unwrap_or(0)), place(end(stop).unwrap_or(len)));
        (a as usize, if b > a { ((b - a - 1) / step + 1) as usize } else { 0 })
    } else {
        let places = rat_slice_bounds(len, end(start), end(stop), step)?;
        (places.first().copied().unwrap_or(0), places.len())
    };
    if items.len() != count {
        let text = format!("attempt to assign sequence of size {} to extended slice of size {}", items.len(), count);
        return Err(rat_payload("ValueError", text));
    }
    let mut at = first as i64;
    for x in items {
        xs[at as usize] = x;
        at = at.wrapping_add(step);
    }
    Ok(())
}

fn rat_ord(s: &str) -> i64 {
    rat_ok(rat_ord_or(s))
}

fn rat_ord_or(s: &str) -> Result<i64, RatPayload> {
    let mut chars = s.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(c as i64),
        _ => {
            let text = format!("ord() expected a character, but string of length {} found", s.chars().count());
            Err(rat_payload("TypeError", text))
        }
    }
}

fn rat_chr(n: i64) -> String {
    rat_ok(rat_chr_or(n))
}

fn rat_chr_or(n: i64) -> Result<String, RatPayload> {
    match u32::try_from(n).ok().and_then(char::from_u32) {
        Some(c) => Ok(c.to_string()),
        None => Err(rat_payload("ValueError", "chr() arg not in range(0x110000)".to_string())),
    }
}

/// `pow(base, exponent, modulus)`
fn rat_pow_mod(base: i64, exponent: i64, modulus: i64) -> i64 {
    rat_ok(rat_pow_mod_or(base, exponent, modulus))
}

fn rat_pow_mod_or(base: i64, exponent: i64, modulus: i64) -> Result<i64, RatPayload> {
    if modulus == 0 {
        return Err(rat_payload("ValueError", "pow() 3rd argument cannot be 0".to_string()));
    }
    let m = (modulus as i128).abs();
    let mut base = (base as i128).rem_euclid(m);
    if exponent < 0 {
        // The number that gives 1 when it is multiplied with `base`.
        let (mut a, mut b, mut x, mut y) = (base, m, 1i128, 0i128);
        while b != 0 {
            let q = a / b;
            (a, b) = (b, a - q * b);
            (x, y) = (y, x - q * y);
        }
        if a != 1 {
            let text = "base is not invertible for the given modulus".to_string();
            return Err(rat_payload("ValueError", text));
        }
        base = x.rem_euclid(m);
    }
    let mut left = exponent.unsigned_abs();
    let mut out = 1 % m;
    while left > 0 {
        if left & 1 == 1 {
            out = out * base % m;
        }
        base = base * base % m;
        left >>= 1;
    }
    Ok(if modulus < 0 && out != 0 { out + modulus as i128 } else { out } as i64)
}

fn rat_list_index<T: PartialEq>(xs: &Vec<T>, val: &T) -> i64 {
    rat_ok(rat_list_index_or(xs, val))
}

fn rat_list_index_or<T: PartialEq>(xs: &Vec<T>, val: &T) -> Result<i64, RatPayload> {
    Ok(match xs.iter().position(|x| x == val) {
        Some(i) => i as i64,
        None => return Err(rat_payload("ValueError", "list.index(x): x not in list".to_string())),
    })
}

fn rat_list_remove<T: PartialEq>(xs: &mut Vec<T>, val: &T) {
    rat_ok(rat_list_remove_or(xs, val))
}

fn rat_list_remove_or<T: PartialEq>(xs: &mut Vec<T>, val: &T) -> Result<(), RatPayload> {
    match xs.iter().position(|x| x == val) {
        Some(i) => {
            xs.remove(i);
        }
        None => return Err(rat_payload("ValueError", "list.remove(x): x not in list".to_string())),
    }
    Ok(())
}

fn rat_list_repeat<T: Clone>(xs: &Vec<T>, n: i64) -> Vec<T> {
    if n <= 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(xs.len() * (n as usize));
    for _ in 0..n {
        out.extend(xs.iter().cloned());
    }
    out
}

fn rat_str_repeat(s: &str, n: i64) -> String {
    if n <= 0 {
        String::new()
    } else {
        s.repeat(n as usize)
    }
}

fn rat_dict_ref<'a, M: RatMap>(d: &'a M, k: &M::Key) -> &'a M::Value {
    match d.find(k) {
        Some(v) => v,
        None => panic!("KeyError: {}", k.rat_repr()),
    }
}

fn rat_dict_ref_or<'a, M: RatMap>(d: &'a M, k: &M::Key) -> Result<&'a M::Value, RatPayload> {
    d.find(k).ok_or_else(|| rat_payload("KeyError", k.rat_repr()))
}

fn rat_dict_mut<'a, M: RatMap>(d: &'a mut M, k: &M::Key) -> &'a mut M::Value {
    match d.find_mut(k) {
        Some(v) => v,
        None => panic!("KeyError: {}", k.rat_repr()),
    }
}

fn rat_dict_mut_or<'a, M: RatMap>(
    d: &'a mut M,
    k: &M::Key,
) -> Result<&'a mut M::Value, RatPayload> {
    d.find_mut(k).ok_or_else(|| rat_payload("KeyError", k.rat_repr()))
}

fn rat_dict_pop<M: RatMap>(d: &mut M, k: &M::Key) -> M::Value {
    rat_ok(rat_dict_pop_or(d, k))
}

fn rat_dict_pop_or<M: RatMap>(d: &mut M, k: &M::Key) -> Result<M::Value, RatPayload> {
    d.take(k).ok_or_else(|| rat_payload("KeyError", k.rat_repr()))
}

fn rat_floordiv_or(a: i64, b: i64) -> Result<i64, RatPayload> {
    if b == 0 {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    Ok(rat_floordiv(a, b))
}

fn rat_mod_or(a: i64, b: i64) -> Result<i64, RatPayload> {
    if b == 0 {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    Ok(rat_mod(a, b))
}

fn rat_floordiv(a: i64, b: i64) -> i64 {
    if b == 0 {
        panic!("division by zero");
    }
    let q = a.checked_div(b).unwrap_or_else(|| panic!("integer overflow"));
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}

fn rat_floordiv_f(a: f64, b: f64) -> f64 {
    rat_ok(rat_floordiv_f_or(a, b))
}

fn rat_floordiv_f_or(a: f64, b: f64) -> Result<f64, RatPayload> {
    if b == 0.0 {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    Ok(rat_divmod_f_or(a, b)?.0)
}

fn rat_mod(a: i64, b: i64) -> i64 {
    if b == 0 {
        panic!("division by zero");
    }
    let r = a % b;
    if r != 0 && ((r < 0) != (b < 0)) {
        r + b
    } else {
        r
    }
}

fn rat_mod_f(a: f64, b: f64) -> f64 {
    rat_ok(rat_mod_f_or(a, b))
}

fn rat_mod_f_or(a: f64, b: f64) -> Result<f64, RatPayload> {
    Ok(rat_divmod_f_or(a, b)?.1)
}

fn rat_divmod(a: i64, b: i64) -> (i64, i64) {
    rat_ok(rat_divmod_or(a, b))
}

/// The items of `first, *rest = xs`, where `count` names need one each.
fn rat_at_least<T>(xs: Vec<T>, count: i64) -> Vec<T> {
    rat_ok(rat_at_least_or(xs, count))
}

fn rat_at_least_or<T>(xs: Vec<T>, count: i64) -> Result<Vec<T>, RatPayload> {
    if xs.len() as i64 >= count {
        return Ok(xs);
    }
    let text = format!("not enough values to unpack (expected at least {}, got {})", count, xs.len());
    Err(rat_payload("ValueError", text))
}

/// The items of `f(*xs)`, where `f` takes `count` more arguments.
fn rat_exactly<T>(xs: Vec<T>, count: i64) -> Vec<T> {
    rat_ok(rat_exactly_or(xs, count))
}

fn rat_exactly_or<T>(xs: Vec<T>, count: i64) -> Result<Vec<T>, RatPayload> {
    if xs.len() as i64 == count {
        return Ok(xs);
    }
    let text = format!("wrong number of values after `*` (expected {}, got {})", count, xs.len());
    Err(rat_payload("TypeError", text))
}

/// The items of `a, b = xs`.
fn rat_unpack<T, const N: usize>(xs: Vec<T>) -> [T; N] {
    rat_ok(rat_unpack_or(xs))
}

fn rat_unpack_or<T, const N: usize>(xs: Vec<T>) -> Result<[T; N], RatPayload> {
    let count = xs.len();
    xs.try_into().map_err(|_| {
        let text = match count < N {
            true => format!("not enough values to unpack (expected {}, got {})", N, count),
            false => format!("too many values to unpack (expected {}, got {})", N, count),
        };
        rat_payload("ValueError", text)
    })
}

/// `{**a, **b}`
fn rat_merge<T, D: IntoIterator<Item = T> + Extend<T>>(mut a: D, b: D) -> D {
    a.extend(b);
    a
}

/// The `values` of `f(**values)`, where `names` are the other arguments and parameters of `f`.
fn rat_no_names<V>(values: RatDict<String, V>, names: Vec<String>, f: String) -> RatDict<String, V> {
    rat_ok(rat_no_names_or(values, names, f))
}

fn rat_no_names_or<V>(
    values: RatDict<String, V>,
    names: Vec<String>,
    f: String,
) -> Result<RatDict<String, V>, RatPayload> {
    match names.iter().find(|n| values.contains_key(*n)) {
        None => Ok(values),
        Some(n) => {
            let text = format!("the dict after `**` can't have '{}', which is an argument of {}() already", n, f);
            Err(rat_payload("TypeError", text))
        }
    }
}

fn rat_divmod_or(a: i64, b: i64) -> Result<(i64, i64), RatPayload> {
    Ok((rat_floordiv_or(a, b)?, rat_mod(a, b)))
}

fn rat_divmod_f(a: f64, b: f64) -> (f64, f64) {
    rat_ok(rat_divmod_f_or(a, b))
}

/// Works like Python: `a / b` may be rounded up to a whole number, so it can't be used.
fn rat_divmod_f_or(a: f64, b: f64) -> Result<(f64, f64), RatPayload> {
    if b == 0.0 {
        return Err(rat_payload("ZeroDivisionError", "division by zero".to_string()));
    }
    let mut rest = a % b;
    let mut div = (a - rest) / b;
    if rest == 0.0 {
        rest = 0.0f64.copysign(b);
    } else if (rest < 0.0) != (b < 0.0) {
        rest += b;
        div -= 1.0;
    }
    if div == 0.0 {
        return Ok((0.0f64.copysign(a / b), rest));
    }
    let floor = div.floor();
    Ok((if div - floor > 0.5 { floor + 1.0 } else { floor }, rest))
}

#[inline]
fn rat_shl(a: i64, count: i64) -> i64 {
    rat_ok(rat_shl_or(a, count))
}

#[inline]
fn rat_shl_or(a: i64, count: i64) -> Result<i64, RatPayload> {
    if count < 0 {
        return Err(rat_payload("ValueError", "negative shift count".to_string()));
    }
    let shifted = a.wrapping_shl(count as u32);
    if a == 0 || count < 64 && shifted >> count == a {
        return Ok(if a == 0 { 0 } else { shifted });
    }
    Err(rat_payload("OverflowError", "integer overflow".to_string()))
}

#[inline]
fn rat_shr(a: i64, count: i64) -> i64 {
    rat_ok(rat_shr_or(a, count))
}

#[inline]
fn rat_shr_or(a: i64, count: i64) -> Result<i64, RatPayload> {
    if count < 0 {
        return Err(rat_payload("ValueError", "negative shift count".to_string()));
    }
    Ok(a >> count.min(63))
}

fn rat_ipow(base: i64, exp: i64) -> i64 {
    rat_ok(rat_ipow_or(base, exp))
}

fn rat_ipow_or(base: i64, exp: i64) -> Result<i64, RatPayload> {
    if exp < 0 {
        return Err(rat_payload("ValueError", "negative exponent in integer power; use a float such as 10.0 ** n".to_string()));
    }
    let small = match u32::try_from(exp) {
        Ok(e) => base.checked_pow(e),
        Err(_) => match base {
            0 | 1 => Some(base),
            -1 => Some(if exp % 2 == 0 { 1 } else { -1 }),
            _ => None,
        },
    };
    small.ok_or_else(|| rat_payload("OverflowError", "integer overflow".to_string()))
}

fn rat_fpow(a: f64, b: f64) -> f64 {
    rat_ok(rat_fpow_or(a, b))
}

fn rat_fpow_or(a: f64, b: f64) -> Result<f64, RatPayload> {
    if a == 0.0 && b < 0.0 {
        return Err(rat_payload(
            "ZeroDivisionError",
            "0.0 cannot be raised to a negative power".to_string(),
        ));
    }
    let r = a.powf(b);
    if a.is_finite() && b.is_finite() {
        if r.is_nan() {
            return Err(rat_payload(
                "ValueError",
                "negative number cannot be raised to a fractional power".to_string(),
            ));
        }
        if r.is_infinite() {
            return Err(rat_payload("OverflowError", "result is too large for a float".to_string()));
        }
    }
    Ok(r)
}

#[inline]
fn rat_sqrt(x: f64) -> f64 {
    rat_ok(rat_sqrt_or(x))
}

fn rat_sqrt_or(x: f64) -> Result<f64, RatPayload> {
    if x < 0.0 {
        return Err(rat_payload("ValueError", format!("expected a nonnegative input, got {}", x.rat_repr())));
    }
    Ok(x.sqrt())
}

/// Checks the result `r` of a `math` function called with `args`. If they are wrong, `wrong`
/// says why; it may end with "got ".
#[inline]
fn rat_math_check(r: f64, args: &[f64], pole: bool, wrong: &str) -> f64 {
    rat_ok(rat_math_check_or(r, args, pole, wrong))
}

fn rat_math_check_or(r: f64, args: &[f64], pole: bool, wrong: &str) -> Result<f64, RatPayload> {
    if r.is_nan() && !args.iter().any(|a| a.is_nan()) || pole {
        let got = if wrong.ends_with(' ') { args[0].rat_repr() } else { String::new() };
        return Err(rat_payload("ValueError", format!("{}{}", wrong, got)));
    }
    if r.is_infinite() && args.iter().all(|a| a.is_finite()) {
        return Err(rat_payload("OverflowError", "math range error".to_string()));
    }
    Ok(r)
}

#[inline]
fn rat_float_to_int(x: f64) -> i64 {
    rat_ok(rat_float_to_int_or(x))
}

fn rat_float_to_int_or(x: f64) -> Result<i64, RatPayload> {
    if x >= -9223372036854775808.0 && x < 9223372036854775808.0 {
        return Ok(x as i64);
    }
    if x.is_nan() {
        return Err(rat_payload("ValueError", "cannot convert float NaN to integer".to_string()));
    }
    if x.is_infinite() {
        return Err(rat_payload(
            "OverflowError",
            "cannot convert float infinity to integer".to_string(),
        ));
    }
    Err(rat_payload("OverflowError", "float too large to convert to int".to_string()))
}

fn rat_slice_bounds(len: i64, start: Option<i64>, stop: Option<i64>, step: i64) -> Result<Vec<usize>, RatPayload> {
    if step == 0 {
        return Err(rat_payload("ValueError", "slice step cannot be zero".to_string()));
    }
    let mut out = Vec::new();
    if step > 0 {
        let mut s = start.unwrap_or(0);
        let mut e = stop.unwrap_or(len);
        if s < 0 {
            s += len;
        }
        if e < 0 {
            e += len;
        }
        s = s.clamp(0, len);
        e = e.clamp(0, len);
        let mut i = s;
        while i < e {
            out.push(i as usize);
            i += step;
        }
    } else {
        let mut s = start.unwrap_or(len - 1);
        let mut e = stop.unwrap_or(-len - 1);
        if s < 0 {
            s += len;
        }
        if e < 0 {
            e += len;
        }
        s = s.clamp(-1, len - 1);
        e = e.clamp(-1, len - 1);
        let mut i = s;
        while i > e {
            out.push(i as usize);
            i += step;
        }
    }
    Ok(out)
}

fn rat_slice_list<T: Clone>(xs: &Vec<T>, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> Vec<T> {
    rat_ok(rat_slice_list_or(xs, start, stop, step))
}

fn rat_slice_list_or<T: Clone>(xs: &Vec<T>, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> Result<Vec<T>, RatPayload> {
    let (len, by) = (xs.len() as i64, step.unwrap_or(1));
    if by > 0 {
        let place = |i: i64| (if i < 0 { i.saturating_add(len) } else { i }).clamp(0, len) as usize;
        let (a, b) = (place(start.unwrap_or(0)), place(stop.unwrap_or(len)));
        let part = &xs[a..b.max(a)];
        return Ok(if by == 1 { part.to_vec() } else { part.iter().step_by(by as usize).cloned().collect() });
    }
    let idxs = rat_slice_bounds(len, start, stop, by)?;
    Ok(idxs.into_iter().map(|i| xs[i].clone()).collect())
}

/// Strings are UTF-8, where finding a character by its number means counting from the start.
/// So that a loop over `s[i]` stays fast, the last long strings used are remembered here.
#[derive(Clone, Copy)]
struct RatStrInfo {
    ptr: usize,
    len: usize,
    /// How many characters there are. The same as `len` if they are all ASCII.
    chars: usize,
    /// The last character that was looked up, and the byte where it starts.
    at_char: usize,
    at_byte: usize,
}

const RAT_STR_SLOTS: usize = 64;
/// Counting a shorter string is faster than looking it up.
const RAT_STR_MIN: usize = 64;

/// The two slots where the string at `ptr` can be.
#[inline(always)]
fn rat_str_slots(ptr: usize) -> [usize; 2] {
    let i = (ptr as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58;
    [i as usize, i as usize ^ 1]
}

std::thread_local! {
    static RAT_STR_INFO: [std::cell::Cell<RatStrInfo>; RAT_STR_SLOTS] = const {
        [const {
            std::cell::Cell::new(RatStrInfo { ptr: 0, len: 0, chars: 0, at_char: 0, at_byte: 0 })
        }; RAT_STR_SLOTS]
    };
}

/// The addresses of the remembered strings. `RatAlloc` clears an address when its memory is
/// given back, since another string could get the same one.
static RAT_STR_PTRS: [std::sync::atomic::AtomicUsize; RAT_STR_SLOTS] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; RAT_STR_SLOTS];

/// The thread that remembers strings: the first one to ask. Others count every time.
static RAT_STR_OWNER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct RatAlloc;

impl RatAlloc {
    #[inline(always)]
    fn forget(ptr: *mut u8) {
        use std::sync::atomic::Ordering::Relaxed;
        for i in rat_str_slots(ptr as usize) {
            if RAT_STR_PTRS[i].load(Relaxed) == ptr as usize {
                RAT_STR_PTRS[i].store(0, Relaxed);
            }
        }
    }
}

/// Small blocks come in sizes of 16, 32, ... bytes, and are cut from larger chunks.
const RAT_SMALL: usize = 128;
const RAT_KINDS: usize = RAT_SMALL / 16;
const RAT_CHUNK: usize = 1 << 16;
/// A thread with more free blocks of one size than this gives them to the others.
const RAT_MAX_FREE: usize = 4096;

/// A free block. All of them have room for this.
struct RatFree {
    next: *mut RatFree,
    /// In `RAT_SHARED_BLOCKS`, the first block of the next list.
    next_list: *mut RatFree,
}

/// The free blocks of one size that this thread can use.
#[derive(Clone, Copy)]
struct RatBlockList {
    first: *mut RatFree,
    len: usize,
}

struct RatBlocks {
    /// Only threads that call `rat_with_blocks` have blocks of their own, because those are given
    /// back when they end.
    is_on: std::cell::Cell<bool>,
    lists: [std::cell::Cell<RatBlockList>; RAT_KINDS],
}

std::thread_local! {
    static RAT_BLOCKS: RatBlocks = const {
        RatBlocks {
            is_on: std::cell::Cell::new(false),
            lists: [const {
                std::cell::Cell::new(RatBlockList { first: std::ptr::null_mut(), len: 0 })
            }; RAT_KINDS],
        }
    };
}

/// Lists of free blocks that any thread can take, for each size.
struct RatSharedBlocks {
    is_locked: std::sync::atomic::AtomicBool,
    first: std::cell::UnsafeCell<*mut RatFree>,
}

// SAFETY: `first` is only used in `with`, by one thread at a time.
unsafe impl Sync for RatSharedBlocks {}

static RAT_SHARED_BLOCKS: [RatSharedBlocks; RAT_KINDS] = [const {
    RatSharedBlocks {
        is_locked: std::sync::atomic::AtomicBool::new(false),
        first: std::cell::UnsafeCell::new(std::ptr::null_mut()),
    }
}; RAT_KINDS];

impl RatSharedBlocks {
    /// A `Mutex` could ask for memory itself. `f` only changes a few pointers.
    fn with<R>(&self, f: impl FnOnce(&mut *mut RatFree) -> R) -> R {
        use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
        let mut tries = 0u32;
        while self.is_locked.compare_exchange_weak(false, true, Acquire, Relaxed).is_err() {
            tries += 1;
            if tries % 64 == 0 { std::thread::yield_now() } else { std::hint::spin_loop() }
        }
        // SAFETY: this thread has the lock.
        let out = f(unsafe { &mut *self.first.get() });
        self.is_locked.store(false, Release);
        out
    }

    /// Adds the list that starts at `list`, which nothing else uses.
    unsafe fn give(&self, list: *mut RatFree) {
        self.with(|first| {
            (*list).next_list = *first;
            *first = list;
        });
    }

    /// Takes a list, or null if there is none.
    unsafe fn take(&self) -> *mut RatFree {
        self.with(|first| {
            let list = *first;
            if !list.is_null() {
                *first = (*list).next_list;
            }
            list
        })
    }
}

/// Free blocks of a size: from other threads, or a new chunk. Null if there is no memory left.
#[cold]
#[inline(never)]
unsafe fn rat_more_blocks(kind: usize) -> *mut RatFree {
    let list = RAT_SHARED_BLOCKS[kind].take();
    if !list.is_null() {
        return list;
    }
    let size = (kind + 1) * 16;
    let layout = std::alloc::Layout::from_size_align_unchecked(RAT_CHUNK, 16);
    let chunk = std::alloc::GlobalAlloc::alloc(&std::alloc::System, layout);
    if chunk.is_null() {
        return std::ptr::null_mut();
    }
    let mut next = std::ptr::null_mut();
    for i in (0..RAT_CHUNK / size).rev() {
        let block = chunk.add(i * size) as *mut RatFree;
        (*block).next = next;
        next = block;
    }
    next
}

#[inline(always)]
unsafe fn rat_take_block(kind: usize) -> *mut u8 {
    RAT_BLOCKS.with(|b| {
        let list = b.lists[kind].get();
        if list.first.is_null() {
            return rat_take_new_block(b, kind);
        }
        let first = (*list.first).next;
        b.lists[kind].set(RatBlockList { first, len: list.len.saturating_sub(1) });
        list.first as *mut u8
    })
}

/// When this thread has no free block of the size.
#[cold]
#[inline(never)]
unsafe fn rat_take_new_block(b: &RatBlocks, kind: usize) -> *mut u8 {
    let block = rat_more_blocks(kind);
    if block.is_null() {
        return std::ptr::null_mut();
    }
    let rest = (*block).next;
    if b.is_on.get() {
        b.lists[kind].set(RatBlockList { first: rest, len: 0 });
    } else if !rest.is_null() {
        RAT_SHARED_BLOCKS[kind].give(rest);
    }
    block as *mut u8
}

#[inline(always)]
unsafe fn rat_give_block(ptr: *mut u8, kind: usize) {
    let block = ptr as *mut RatFree;
    RAT_BLOCKS.with(|b| {
        let list = b.lists[kind].get();
        if !b.is_on.get() || list.len >= RAT_MAX_FREE {
            return rat_share_block(b, block, kind);
        }
        (*block).next = list.first;
        b.lists[kind].set(RatBlockList { first: block, len: list.len + 1 });
    })
}

/// When this thread has many free blocks of the size, or keeps none.
#[cold]
#[inline(never)]
unsafe fn rat_share_block(b: &RatBlocks, block: *mut RatFree, kind: usize) {
    (*block).next = std::ptr::null_mut();
    if !b.is_on.get() {
        return RAT_SHARED_BLOCKS[kind].give(block);
    }
    // The blocks so far are for the others, and this one starts a new list.
    let list = b.lists[kind].replace(RatBlockList { first: block, len: 1 });
    if !list.first.is_null() {
        RAT_SHARED_BLOCKS[kind].give(list.first);
    }
}

/// Runs `f` with free blocks of its own for this thread, which is faster.
fn rat_with_blocks<R>(f: impl FnOnce() -> R) -> R {
    struct GiveBack;
    impl Drop for GiveBack {
        fn drop(&mut self) {
            RAT_BLOCKS.with(|b| {
                b.is_on.set(false);
                for (list, shared) in b.lists.iter().zip(&RAT_SHARED_BLOCKS) {
                    let first = list.replace(RatBlockList { first: std::ptr::null_mut(), len: 0 }).first;
                    if !first.is_null() {
                        // SAFETY: the list was only used by this thread.
                        unsafe { shared.give(first) };
                    }
                }
            });
        }
    }
    RAT_BLOCKS.with(|b| b.is_on.set(true));
    let _give_back = GiveBack;
    f()
}

/// Which kind of small block fits, if any. Depends only on the layout, so that a block is given
/// back to where it came from.
#[inline(always)]
fn rat_block_kind(size: usize, align: usize) -> Option<usize> {
    (size <= RAT_SMALL && align <= 16 && size > 0).then(|| (size - 1) / 16)
}

// SAFETY: small blocks are at least as large as asked for and start at multiples of 16, and each
// is in one list or in use. Everything else is passed on to the system allocator.
unsafe impl std::alloc::GlobalAlloc for RatAlloc {
    #[inline]
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        match rat_block_kind(layout.size(), layout.align()) {
            Some(kind) => rat_take_block(kind),
            None => std::alloc::GlobalAlloc::alloc(&std::alloc::System, layout),
        }
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        let Some(kind) = rat_block_kind(layout.size(), layout.align()) else {
            return std::alloc::GlobalAlloc::alloc_zeroed(&std::alloc::System, layout);
        };
        let ptr = rat_take_block(kind);
        if !ptr.is_null() {
            std::ptr::write_bytes(ptr, 0, layout.size());
        }
        ptr
    }
    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // Shorter strings aren't remembered.
        if layout.size() >= RAT_STR_MIN {
            Self::forget(ptr);
        }
        match rat_block_kind(layout.size(), layout.align()) {
            Some(kind) => rat_give_block(ptr, kind),
            None => std::alloc::GlobalAlloc::dealloc(&std::alloc::System, ptr, layout),
        }
    }
    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        let (old, new) = (rat_block_kind(layout.size(), layout.align()), rat_block_kind(size, layout.align()));
        if old.is_none() && new.is_none() {
            Self::forget(ptr);
            return std::alloc::GlobalAlloc::realloc(&std::alloc::System, ptr, layout, size);
        }
        if old == new {
            if layout.size() >= RAT_STR_MIN {
                Self::forget(ptr);
            }
            return ptr;
        }
        let to = self.alloc(std::alloc::Layout::from_size_align_unchecked(size, layout.align()));
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(ptr, to, layout.size().min(size));
            self.dealloc(ptr, layout);
        }
        to
    }
}

#[global_allocator]
static RAT_ALLOC: RatAlloc = RatAlloc;

fn rat_str_info(s: &str) -> RatStrInfo {
    use std::sync::atomic::Ordering::Relaxed;
    let (ptr, len) = (s.as_ptr() as usize, s.len());
    let count = || {
        let chars = if s.is_ascii() { len } else { s.chars().count() };
        RatStrInfo { ptr, len, chars, at_char: 0, at_byte: 0 }
    };
    if len < RAT_STR_MIN {
        return count();
    }
    RAT_STR_INFO.with(|slots| {
        let me = slots.as_ptr() as usize;
        let owner = RAT_STR_OWNER.load(Relaxed);
        let is_owner = owner == me
            || (owner == 0 && RAT_STR_OWNER.compare_exchange(0, me, Relaxed, Relaxed).is_ok());
        if !is_owner {
            return count();
        }
        let [first, second] = rat_str_slots(ptr);
        for i in [first, second] {
            let known = slots[i].get();
            if RAT_STR_PTRS[i].load(Relaxed) == ptr && known.ptr == ptr && known.len == len {
                return known;
            }
        }
        let info = count();
        let held = RAT_STR_PTRS[first].load(Relaxed);
        let i = if held == 0 || held == ptr { first } else { second };
        slots[i].set(info);
        RAT_STR_PTRS[i].store(ptr, Relaxed);
        info
    })
}

fn rat_str_len(s: &str) -> i64 {
    rat_str_info(s).chars as i64
}

/// The byte where character number `i` starts. `i` can be one past the last character.
fn rat_str_byte(s: &str, info: &mut RatStrInfo, i: usize) -> usize {
    if info.chars == info.len {
        return i;
    }
    let bytes = s.as_bytes();
    let is_start = |b: usize| b >= bytes.len() || (bytes[b] & 0xC0) != 0x80;
    // Walk from the closest known character: the first, the last looked up, or the end.
    let known = [(0, 0), (info.at_char, info.at_byte), (info.chars, info.len)];
    let (mut c, mut b) = known.into_iter().min_by_key(|(c, _)| c.abs_diff(i)).unwrap();
    while c < i {
        b += 1;
        while !is_start(b) {
            b += 1;
        }
        c += 1;
    }
    while c > i {
        b -= 1;
        while !is_start(b) {
            b -= 1;
        }
        c -= 1;
    }
    (info.at_char, info.at_byte) = (c, b);
    if info.len >= 64 {
        RAT_STR_INFO.with(|slots| {
            for slot in rat_str_slots(info.ptr).map(|i| &slots[i]) {
                let known = slot.get();
                if known.ptr == info.ptr && known.len == info.len {
                    slot.set(*info);
                }
            }
        });
    }
    b
}

fn rat_slice_str(s: &str, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> String {
    rat_ok(rat_slice_str_or(s, start, stop, step))
}

fn rat_slice_str_or(s: &str, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> Result<String, RatPayload> {
    let mut info = rat_str_info(s);
    let step = step.unwrap_or(1);
    let idxs = rat_slice_bounds(info.chars as i64, start, stop, step)?;
    let (Some(&first), Some(&last)) = (idxs.first(), idxs.last()) else {
        return Ok(String::new());
    };
    if step == 1 {
        let from = rat_str_byte(s, &mut info, first);
        let to = rat_str_byte(s, &mut info, last + 1);
        return Ok(s[from..to].to_string());
    }
    Ok(idxs
        .into_iter()
        .filter_map(|i| s[rat_str_byte(s, &mut info, i)..].chars().next())
        .collect())
}

fn rat_str_at(s: &str, idx: i64) -> String {
    rat_ok(rat_str_at_or(s, idx))
}

fn rat_str_at_or(s: &str, idx: i64) -> Result<String, RatPayload> {
    let mut info = rat_str_info(s);
    Ok(match rat_norm_index(info.chars, idx) {
        Some(i) => s[rat_str_byte(s, &mut info, i)..].chars().take(1).collect(),
        None => return Err(rat_payload("IndexError", "string index out of range".to_string())),
    })
}

/// A parameter that the function changes in place, for the caller to see, and also gives new
/// values, which are its own.
struct RatParam<'a, T> {
    given: &'a mut T,
    own: Option<T>,
}

impl<'a, T> RatParam<'a, T> {
    fn new(given: &'a mut T) -> Self {
        RatParam { given, own: None }
    }
}

impl<T: Default> RatParam<'_, T> {
    /// Where to put a new value.
    fn slot(&mut self) -> &mut T {
        self.own.get_or_insert_with(T::default)
    }
}

impl<T> std::ops::Deref for RatParam<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.own.as_ref().unwrap_or(self.given)
    }
}

impl<T> std::ops::DerefMut for RatParam<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.own.as_mut().unwrap_or(self.given)
    }
}

/// Where a task leaves a value that it was lent.
struct RatLoan<T>(std::sync::Arc<std::sync::Mutex<Option<T>>>);

impl<T> RatLoan<T> {
    fn new() -> Self {
        RatLoan(std::sync::Arc::new(std::sync::Mutex::new(None)))
    }

    fn lend(&self, value: T) -> RatLent<T> {
        RatLent { value: Some(value), loan: Some(RatLoan(std::sync::Arc::clone(&self.0))) }
    }

    /// The value that the task gave back.
    fn take(&self) -> Option<T> {
        rat_lock(&self.0).take()
    }
}

/// A parameter that an `async def` changes. It goes back to the caller when the task ends.
struct RatLent<T> {
    value: Option<T>,
    loan: Option<RatLoan<T>>,
}

impl<T> RatLent<T> {
    fn new(value: T) -> Self {
        RatLent { value: Some(value), loan: None }
    }
}

impl<T> std::ops::Deref for RatLent<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value.as_ref().unwrap()
    }
}

impl<T> std::ops::DerefMut for RatLent<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().unwrap()
    }
}

impl<T> Drop for RatLent<T> {
    fn drop(&mut self) {
        if let Some(loan) = &self.loan {
            *rat_lock(&loan.0) = self.value.take();
        }
    }
}

/// Awaits a task and gives its error as a value.
struct RatOutcome<R>(RatTask<R>);

impl<R: Send + 'static> std::future::Future for RatOutcome<R> {
    type Output = Result<R, RatPayload>;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let task = std::pin::Pin::new(&mut self.0);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.poll(cx))) {
            Ok(poll) => poll.map(Ok),
            Err(p) => std::task::Poll::Ready(Err(p)),
        }
    }
}

fn rat_outcome<R: Send + 'static>(task: RatTask<R>) -> Result<R, RatPayload> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| task.wait()))
}

fn rat_unwrap_outcome<R>(outcome: Result<R, RatPayload>) -> R {
    outcome.unwrap_or_else(|p| std::panic::resume_unwind(p))
}

#[derive(Clone, Default)]
struct RatRange {
    cur: i64,
    stop: i64,
    step: i64,
}

fn rat_range_or(start: i64, stop: i64, step: i64) -> Result<RatRange, RatPayload> {
    if step == 0 {
        return Err(rat_payload("ValueError", "range() arg 3 must not be zero".to_string()));
    }
    Ok(RatRange { cur: start, stop, step })
}

fn rat_range(start: i64, stop: i64, step: i64) -> RatRange {
    rat_ok(rat_range_or(start, stop, step))
}

impl RatRange {
    fn new(start: i64, stop: i64, step: i64) -> Self {
        if step == 0 {
            panic!("ValueError: range() arg 3 must not be zero");
        }
        Self {
            cur: start,
            stop,
            step,
        }
    }

    fn rat_len(&self) -> i64 {
        let (lo, hi) = if self.step > 0 {
            (self.cur as i128, self.stop as i128)
        } else {
            (self.stop as i128, self.cur as i128)
        };
        let step = (self.step as i128).abs();
        ((hi - lo + step - 1).max(0) / step) as i64
    }
}

impl RatShow for RatRange {
    fn rat_repr(&self) -> String {
        if self.step == 1 {
            format!("range({}, {})", self.cur, self.stop)
        } else {
            format!("range({}, {}, {})", self.cur, self.stop, self.step)
        }
    }
}

impl Iterator for RatRange {
    type Item = i64;
    fn next(&mut self) -> Option<i64> {
        if self.step > 0 && self.cur < self.stop {
            let v = self.cur;
            self.cur += self.step;
            Some(v)
        } else if self.step < 0 && self.cur > self.stop {
            let v = self.cur;
            self.cur += self.step;
            Some(v)
        } else {
            None
        }
    }
}

fn rat_input(prompt: &str) -> String {
    use std::io::Write;
    if !prompt.is_empty() {
        rat_print(&[prompt.to_string()], "", "");
    }
    rat_flush();
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    if matches!(std::io::stdin().read_line(&mut line), Ok(0)) {
        rat_raise("EOFError", "EOF when reading a line".to_string());
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    line
}

/// The text of a number without the spaces around it and the `_` between its digits.
fn rat_number_text(s: &str) -> Option<std::borrow::Cow<'_, str>> {
    let s = s.trim();
    if !s.is_ascii() {
        // Digits of other scripts count too.
        let to_ascii = |c: char| rat_decimal(c).and_then(|d| char::from_digit(d, 10)).unwrap_or(c);
        let text: String = s.chars().map(to_ascii).collect();
        return if text.is_ascii() { rat_number_text(&text).map(|t| t.into_owned().into()) } else { None };
    }
    if !s.contains('_') {
        return Some(s.into());
    }
    let b = s.as_bytes();
    let is_digit = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_digit());
    let ok = (0..b.len()).all(|i| b[i] != b'_' || i > 0 && is_digit(i - 1) && is_digit(i + 1));
    ok.then(|| s.replace('_', "").into())
}

fn rat_parse_int_or(s: &str) -> Result<i64, RatPayload> {
    use std::num::IntErrorKind::{NegOverflow, PosOverflow};
    match rat_number_text(s).map(|t| t.parse::<i64>()) {
        Some(Ok(n)) => Ok(n),
        Some(Err(e)) if matches!(e.kind(), PosOverflow | NegOverflow) => {
            Err(rat_payload("OverflowError", "integer overflow".to_string()))
        }
        _ => Err(rat_payload(
            "ValueError",
            format!("invalid literal for int() with base 10: {}", rat_repr_str(s)),
        )),
    }
}

fn rat_parse_float_or(s: &str) -> Result<f64, RatPayload> {
    rat_number_text(s).and_then(|t| t.parse().ok()).ok_or_else(|| {
        rat_payload("ValueError", format!("could not convert string to float: {}", rat_repr_str(s)))
    })
}

fn rat_parse_int(s: &str) -> i64 {
    rat_ok(rat_parse_int_or(s))
}

fn rat_parse_float(s: &str) -> f64 {
    rat_ok(rat_parse_float_or(s))
}

fn rat_round_even(x: f64) -> f64 {
    x.round_ties_even()
}

fn rat_round_digits(x: f64, digits: i64) -> f64 {
    if !x.is_finite() || digits > 330 {
        return x;
    }
    if digits >= 0 {
        // Rounds the exact value, so `round(2.675, 2)` is `2.67`.
        let s = format!("{:.*}", digits as usize, x);
        s.parse().unwrap_or(x)
    } else if digits < -308 {
        0.0 * x
    } else {
        let factor = 10f64.powi((-digits) as i32);
        rat_round_even(x / factor) * factor
    }
}

fn rat_round_int_digits(x: i64, digits: i64) -> i64 {
    if digits >= 0 {
        return x;
    }
    if digits < -19 {
        return 0;
    }
    let p = 10i128.pow((-digits) as u32);
    let x = x as i128;
    let rem = x.rem_euclid(p);
    let low = x - rem;
    let up = rem * 2 > p || (rem * 2 == p && (low / p) % 2 != 0);
    let r = if up { low + p } else { low };
    i64::try_from(r).unwrap_or_else(|_| panic!("integer overflow"))
}

fn rat_sum<T: std::ops::Add<Output = T>>(items: impl Iterator<Item = T>, start: T) -> T {
    items.fold(start, |a, b| a + b)
}

/// Adds floats like Python, which also keeps track of what gets lost in rounding.
fn rat_sum_floats(items: impl Iterator<Item = f64>, start: f64) -> f64 {
    let (mut sum, mut lost) = (start, 0.0);
    for x in items {
        let next = sum + x;
        lost += if sum.abs() >= x.abs() { (sum - next) + x } else { (x - next) + sum };
        sum = next;
    }
    if lost != 0.0 && lost.is_finite() {
        sum + lost
    } else {
        sum
    }
}

/// Compares an `int` and a `float` by their exact values. A big `int` has no exact `float`.
trait RatCompareNumber<T> {
    fn rat_compare(self, other: T) -> Option<std::cmp::Ordering>;
}

impl RatCompareNumber<f64> for i64 {
    #[inline(always)]
    fn rat_compare(self, other: f64) -> Option<std::cmp::Ordering> {
        let near = self as f64;
        if near != other || self.unsigned_abs() <= 1 << 53 {
            return near.partial_cmp(&other);
        }
        if other >= 9223372036854775808.0 {
            return Some(std::cmp::Ordering::Less);
        }
        Some(self.cmp(&(other as i64)))
    }
}

impl RatCompareNumber<i64> for f64 {
    #[inline(always)]
    fn rat_compare(self, other: i64) -> Option<std::cmp::Ordering> {
        other.rat_compare(self).map(|o| o.reverse())
    }
}

#[inline(always)]
fn rat_compare_numbers<A: RatCompareNumber<B>, B>(a: A, b: B) -> Option<std::cmp::Ordering> {
    a.rat_compare(b)
}

fn rat_best_of<T: PartialOrd>(
    mut items: impl Iterator<Item = T>,
    name: &str,
    better: impl Fn(&T, &T) -> bool,
) -> Result<T, RatPayload> {
    let Some(mut best) = items.next() else {
        return Err(rat_payload("ValueError", format!("{}() iterable argument is empty", name)));
    };
    for x in items {
        if better(&x, &best) {
            best = x;
        }
    }
    Ok(best)
}

fn rat_min_of<T: PartialOrd>(items: impl Iterator<Item = T>) -> T {
    rat_ok(rat_min_of_or(items))
}

fn rat_min_of_or<T: PartialOrd>(items: impl Iterator<Item = T>) -> Result<T, RatPayload> {
    rat_best_of(items, "min", |a, b| b > a)
}

fn rat_max_of<T: PartialOrd>(items: impl Iterator<Item = T>) -> T {
    rat_ok(rat_max_of_or(items))
}

fn rat_max_of_or<T: PartialOrd>(items: impl Iterator<Item = T>) -> Result<T, RatPayload> {
    rat_best_of(items, "max", |a, b| a > b)
}

fn rat_enumerate<T>(items: impl Iterator<Item = T>, start: i64) -> Vec<(i64, T)> {
    items.enumerate().map(|(i, x)| (start + i as i64, x)).collect()
}

fn rat_check_len(n: i64) -> i64 {
    if n < 0 {
        rat_raise("ValueError", "__len__() should return >= 0".to_string());
    }
    n
}

/// Can Rust's own sort be used? It can panic if the order isn't consistent: with a NaN, which
/// isn't comparable, not even with itself, or if it `may_be_odd` because of a class with a `__lt__`.
fn rat_has_total_order<T: PartialOrd>(xs: &[T], may_be_odd: bool) -> bool {
    !may_be_odd && xs.iter().all(|x| x.partial_cmp(x).is_some())
}

/// The positions of `xs` in sorted order, for any order. A NaN goes after the rest. Equal items
/// keep their order, also in reverse.
fn rat_merge_sort<T: PartialOrd>(xs: &[T], reverse: bool) -> Vec<usize> {
    let is_after = |a: usize, b: usize| {
        let (a, b) = if reverse { (&xs[b], &xs[a]) } else { (&xs[a], &xs[b]) };
        let is_nan = |x: &T| x.partial_cmp(x).is_none();
        let order = a.partial_cmp(b).unwrap_or_else(|| is_nan(a).cmp(&is_nan(b)));
        order == std::cmp::Ordering::Greater
    };
    let mut from: Vec<usize> = (0..xs.len()).collect();
    let mut to = Vec::with_capacity(from.len());
    let mut size = 1;
    while size < from.len() {
        for pair in from.chunks(2 * size) {
            let (mut left, mut right) = pair.split_at(size.min(pair.len()));
            if right.is_empty() || !is_after(left[left.len() - 1], right[0]) {
                to.extend_from_slice(pair);
                continue;
            }
            while let ([a, left_rest @ ..], [b, right_rest @ ..]) = (left, right) {
                if is_after(*a, *b) {
                    to.push(*b);
                    right = right_rest;
                } else {
                    to.push(*a);
                    left = left_rest;
                }
            }
            to.extend_from_slice(left);
            to.extend_from_slice(right);
        }
        std::mem::swap(&mut from, &mut to);
        to.clear();
        size *= 2;
    }
    from
}

/// `xs -= gone`. Doesn't look at all of `xs` to remove a few.
fn rat_set_remove_all<T: Ord>(xs: &mut std::collections::BTreeSet<T>, gone: &std::collections::BTreeSet<T>) {
    if gone.len() < xs.len() / 8 {
        gone.iter().for_each(|x| {
            xs.remove(x);
        });
    } else {
        xs.retain(|x| !gone.contains(x));
    }
}

fn rat_sort_list<T: PartialOrd>(xs: &mut Vec<T>, reverse: bool, may_be_odd: bool) {
    let compare = |a: &T, b: &T| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
    if rat_has_total_order(xs, may_be_odd) {
        // Equal items keep their order, as in Python.
        return if reverse { xs.sort_by(|a, b| compare(b, a)) } else { xs.sort_by(compare) };
    }
    if may_be_odd && rat_has_total_order(xs, false) {
        // Most classes have a fine order, so try it. If it panics, all items are still there.
        let mut items: Vec<(T, usize)> = std::mem::take(xs).into_iter().zip(0..).collect();
        let sort = || {
            if reverse {
                items.sort_by(|a, b| compare(&b.0, &a.0));
            } else {
                items.sort_by(|a, b| compare(&a.0, &b.0));
            }
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(sort));
        if result.is_err() {
            items.sort_by_key(|(_, i)| *i);
        }
        xs.extend(items.into_iter().map(|(x, _)| x));
        match result {
            Ok(()) => return,
            Err(raised) if raised.is::<RatException>() => std::panic::resume_unwind(raised),
            Err(_) => {}
        }
    }
    let moved = rat_merge_sort(xs, reverse);
    rat_reorder(xs, &moved, None);
}

/// Which items a list had, and in which order, to undo sorting it and adding items.
struct RatOrder {
    len: usize,
    /// The old position of each item, once that has changed. New items have none.
    from: Option<Vec<usize>>,
}

impl RatOrder {
    fn new(len: usize) -> Self {
        RatOrder { len, from: None }
    }

    /// Notes that the item at `moved[i]` is now at `i`.
    fn note(&mut self, moved: &[usize]) {
        let from = self.from.take().unwrap_or_else(|| (0..self.len).collect());
        self.from = Some(moved.iter().map(|i| from.get(*i).copied().unwrap_or(usize::MAX)).collect());
    }

    fn restore<T>(self, xs: &mut Vec<T>) {
        let Some(from) = self.from else {
            return xs.truncate(self.len);
        };
        let items = std::mem::take(xs).into_iter().zip(from);
        let mut items: Vec<(T, usize)> = items.filter(|(_, i)| *i < self.len).collect();
        items.sort_by_key(|(_, i)| *i);
        xs.extend(items.into_iter().map(|(x, _)| x));
    }
}

/// Puts the item at `moved[i]` at `i`.
fn rat_reorder<T>(xs: &mut Vec<T>, moved: &[usize], order: Option<&mut RatOrder>) {
    let mut items: Vec<Option<T>> = std::mem::take(xs).into_iter().map(Some).collect();
    xs.extend(moved.iter().filter_map(|i| items[*i].take()));
    if let Some(order) = order {
        order.note(moved);
    }
}

fn rat_sort_list_noted<T: PartialOrd>(
    xs: &mut Vec<T>,
    reverse: bool,
    may_be_odd: bool,
    order: Option<&mut RatOrder>,
) {
    let moved = if rat_has_total_order(xs, may_be_odd) {
        let mut moved: Vec<usize> = (0..xs.len()).collect();
        moved.sort_by(|a, b| {
            let (a, b) = if reverse { (b, a) } else { (a, b) };
            xs[*a].partial_cmp(&xs[*b]).unwrap_or(std::cmp::Ordering::Equal)
        });
        moved
    } else {
        rat_merge_sort(xs, reverse)
    };
    rat_reorder(xs, &moved, order);
}

fn rat_reverse_noted<T>(xs: &mut Vec<T>, order: Option<&mut RatOrder>) {
    let moved: Vec<usize> = (0..xs.len()).rev().collect();
    rat_reorder(xs, &moved, order);
}

fn rat_sort_by_key<T: Clone, K: PartialOrd>(
    xs: &mut Vec<T>,
    key: &RatFn<(T,), K>,
    reverse: bool,
    may_be_odd: bool,
    order: Option<&mut RatOrder>,
) {
    rat_ok(rat_sort_by_key_or(xs, key, reverse, may_be_odd, order))
}

/// Leaves `xs` as it was if `key` or a comparison raises an exception.
fn rat_sort_by_key_or<T: Clone, K: PartialOrd>(
    xs: &mut Vec<T>,
    key: &RatFn<(T,), K>,
    reverse: bool,
    may_be_odd: bool,
    order: Option<&mut RatOrder>,
) -> Result<(), RatPayload> {
    let mut keys = Vec::with_capacity(xs.len());
    // `key` gets the items themselves, not copies: it may change them.
    let mut items: Vec<(T,)> = std::mem::take(xs).into_iter().map(|x| (x,)).collect();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for x in &mut items {
            keys.push(key.call_or(x)?);
        }
        Ok(())
    }));
    xs.extend(items.into_iter().map(|(x,)| x));
    match result {
        Ok(result) => result?,
        Err(panic) => std::panic::resume_unwind(panic),
    }
    let moved = if rat_has_total_order(&keys, may_be_odd) {
        let mut keys: Vec<(K, usize)> = keys.into_iter().zip(0..).collect();
        let compare = |a: &K, b: &K| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
        if reverse {
            keys.sort_by(|a, b| compare(&b.0, &a.0));
        } else {
            keys.sort_by(|a, b| compare(&a.0, &b.0));
        }
        keys.into_iter().map(|(_, i)| i).collect()
    } else {
        rat_merge_sort(&keys, reverse)
    };
    rat_reorder(xs, &moved, order);
    Ok(())
}

/// `min(items, key=key)` or `max(items, key=key)`.
fn rat_best_by_key<T: Clone, K: PartialOrd>(items: Vec<T>, key: &RatFn<(T,), K>, name: &str) -> T {
    rat_ok(rat_best_by_key_or(items, key, name))
}

fn rat_best_by_key_or<T: Clone, K: PartialOrd>(
    items: Vec<T>,
    key: &RatFn<(T,), K>,
    name: &str,
) -> Result<T, RatPayload> {
    let mut best: Option<(K, T)> = None;
    for x in items {
        let k = key.call_or(&mut (x.clone(),))?;
        let is_better = match &best {
            None => true,
            Some((b, _)) if name == "min" => k < *b,
            Some((b, _)) => k > *b,
        };
        if is_better {
            best = Some((k, x));
        }
    }
    best.map(|(_, x)| x)
        .ok_or_else(|| rat_payload("ValueError", format!("{}() iterable argument is empty", name)))
}

fn rat_str_split(s: &str, sep: Option<&str>) -> Vec<String> {
    match sep {
        None => s.split_whitespace().map(|p| p.to_string()).collect(),
        Some(p) => {
            if p.is_empty() {
                panic!("ValueError: empty separator");
            }
            s.split(p).map(|part| part.to_string()).collect()
        }
    }
}

fn rat_str_find(s: &str, sub: &str) -> i64 {
    match s.find(sub) {
        Some(byte_idx) => s[..byte_idx].chars().count() as i64,
        None => -1,
    }
}

/// Every word starts with a capital letter, and the rest of it is small.
fn rat_str_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_word = false;
    for c in s.chars() {
        if in_word {
            out.extend(c.to_lowercase());
        } else {
            let mut capital = c.to_uppercase();
            out.extend(capital.next());
            out.extend(capital.flat_map(char::to_lowercase));
        }
        in_word = c.is_lowercase() || c.is_uppercase();
    }
    out
}

fn rat_list_count<T: PartialEq>(xs: &[T], val: &T) -> i64 {
    xs.iter().filter(|x| *x == val).count() as i64
}

fn rat_str_count(s: &str, sub: &str) -> i64 {
    if sub.is_empty() {
        (s.chars().count() + 1) as i64
    } else {
        s.matches(sub).count() as i64
    }
}

fn rat_sleep_ms(ms: i64) {
    if ms > 0 {
        rat_flush();
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
}

std::thread_local! {
    /// Earliest time a sleeping async task wants to be polled again.
    static RAT_WAKE_AT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

fn rat_wake_by(t: std::time::Instant) {
    RAT_WAKE_AT.with(|c| c.set(Some(c.get().map_or(t, |cur| cur.min(t)))));
}

/// Nothing is ready: sleep until the next async timer, or yield if there is none.
fn rat_idle() {
    match RAT_WAKE_AT.with(|c| c.take()) {
        Some(t) => {
            rat_flush();
            std::thread::sleep(t.saturating_duration_since(std::time::Instant::now()))
        }
        None => std::thread::yield_now(),
    }
}

/// Run a nested event loop without losing timers registered by the outer one.
fn rat_nested_loop<R>(f: impl FnOnce() -> R) -> R {
    let outer = RAT_WAKE_AT.with(|c| c.take());
    let out = f();
    RAT_WAKE_AT.with(|c| c.set(outer));
    out
}

struct RatSleep(std::time::Instant);

impl std::future::Future for RatSleep {
    type Output = ();
    fn poll(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        if std::time::Instant::now() >= self.0 {
            std::task::Poll::Ready(())
        } else {
            rat_wake_by(self.0);
            std::task::Poll::Pending
        }
    }
}

/// `sleep_ms` inside `async def`: lets other gathered tasks run meanwhile.
fn rat_sleep_ms_async(ms: i64) -> RatSleep {
    RatSleep(std::time::Instant::now() + std::time::Duration::from_millis(ms.max(0) as u64))
}

enum RatTaskInner<R> {
    Future(std::pin::Pin<std::boxed::Box<dyn std::future::Future<Output = R> + Send + 'static>>),
    Thread(RatThread<R>),
}

struct RatTask<R>(std::sync::Arc<std::sync::Mutex<Option<RatTaskInner<R>>>>);

impl<R> Clone for RatTask<R> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<R> Default for RatTask<R> {
    fn default() -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(None)))
    }
}

impl<R> std::fmt::Debug for RatTask<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<Task>")
    }
}

impl<R> PartialEq for RatTask<R> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<R> PartialOrd for RatTask<R> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        let a = std::sync::Arc::as_ptr(&self.0) as usize;
        let b = std::sync::Arc::as_ptr(&other.0) as usize;
        a.partial_cmp(&b)
    }
}

impl<R> RatShow for RatTask<R> {
    fn rat_repr(&self) -> String {
        "<Task>".to_string()
    }
}

fn rat_noop_waker() -> std::task::Waker {
    use std::task::{RawWaker, RawWakerVTable, Waker};
    fn clone(p: *const ()) -> RawWaker {
        RawWaker::new(p, &VTABLE)
    }
    fn wake(_: *const ()) {}
    fn wake_by_ref(_: *const ()) {}
    fn drop(_: *const ()) {}
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, wake, wake_by_ref, drop);
    unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) }
}

impl<R: Send + 'static> RatTask<R> {
    fn from_future(
        fut: impl std::future::Future<Output = R> + Send + 'static,
    ) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Some(
            RatTaskInner::Future(std::boxed::Box::pin(fut)),
        ))))
    }

    fn from_thread(jh: RatThread<R>) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Some(
            RatTaskInner::Thread(jh),
        ))))
    }

    fn wait(&self) -> R {
        let inner = self
            .0
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| rat_raise("RuntimeError", "task already awaited".to_string()));
        match inner {
            RatTaskInner::Thread(jh) => jh.join(),
            RatTaskInner::Future(mut fut) => {
                let waker = rat_noop_waker();
                let mut cx = std::task::Context::from_waker(&waker);
                rat_nested_loop(|| loop {
                    match fut.as_mut().poll(&mut cx) {
                        std::task::Poll::Ready(v) => return v,
                        std::task::Poll::Pending => rat_idle(),
                    }
                })
            }
        }
    }
}

impl<R: Send + 'static> std::future::Future for RatTask<R> {
    type Output = R;
    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<R> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            None => rat_raise("RuntimeError", "task already awaited".to_string()),
            Some(RatTaskInner::Future(fut)) => {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    fut.as_mut().poll(cx)
                })) {
                    Ok(std::task::Poll::Ready(v)) => {
                        *guard = None;
                        std::task::Poll::Ready(v)
                    }
                    Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
                    Err(p) => {
                        *guard = None;
                        std::panic::resume_unwind(p);
                    }
                }
            }
            Some(RatTaskInner::Thread(_)) => {
                let Some(RatTaskInner::Thread(jh)) = guard.take() else {
                    unreachable!();
                };
                drop(guard);
                std::task::Poll::Ready(jh.join())
            }
        }
    }
}

fn rat_gather<R: Send + 'static>(tasks: Vec<RatTask<R>>) -> Vec<R> {
    rat_nested_loop(|| rat_gather_loop(tasks))
}

fn rat_gather_loop<R: Send + 'static>(tasks: Vec<RatTask<R>>) -> Vec<R> {
    let n = tasks.len();
    let mut results: Vec<Option<R>> = (0..n).map(|_| None).collect();
    let mut inners: Vec<Option<RatTaskInner<R>>> = tasks
        .into_iter()
        .map(|t| t.0.lock().unwrap_or_else(|e| e.into_inner()).take())
        .collect();
    let waker = rat_noop_waker();
    let mut cx = std::task::Context::from_waker(&waker);
    loop {
        let mut remaining = 0usize;
        for i in 0..n {
            if results[i].is_some() {
                continue;
            }
            let Some(inner) = inners[i].as_mut() else {
                rat_raise("RuntimeError", "task already awaited".to_string());
            };
            match inner {
                RatTaskInner::Future(fut) => {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        fut.as_mut().poll(&mut cx)
                    })) {
                        Ok(std::task::Poll::Ready(v)) => {
                            inners[i] = None;
                            results[i] = Some(v);
                        }
                        Ok(std::task::Poll::Pending) => remaining += 1,
                        Err(p) => std::panic::resume_unwind(p),
                    }
                }
                RatTaskInner::Thread(_) => {
                    let Some(RatTaskInner::Thread(jh)) = inners[i].take() else {
                        unreachable!();
                    };
                    results[i] = Some(jh.join());
                }
            }
        }
        if remaining == 0 {
            break;
        }
        rat_idle();
    }
    results.into_iter().map(|o| o.unwrap()).collect()
}

/// A generator. Copies share their place in it, like all iterators do in Python.
struct RatGen<T>(std::sync::Arc<RatGenCell<T>>);

/// Only the thread that has set `running` may use `items`, which is None once there are no more.
struct RatGenCell<T> {
    running: std::sync::atomic::AtomicBool,
    items: std::cell::UnsafeCell<Option<std::boxed::Box<dyn Iterator<Item = T> + Send>>>,
}

unsafe impl<T: Send> Sync for RatGenCell<T> {}

/// Where the body of a generator puts a value for the code that runs it. Both only use it while
/// `RatGenCell::running` is set for them.
struct RatOut<T>(std::sync::Arc<std::cell::UnsafeCell<Option<T>>>);

unsafe impl<T: Send> Send for RatOut<T> {}
unsafe impl<T: Send> Sync for RatOut<T> {}

/// The body of a generator, which stops at each `yield` after putting the value in `out`.
struct RatGenBody<T> {
    body: std::pin::Pin<std::boxed::Box<dyn std::future::Future<Output = ()> + Send>>,
    out: RatOut<T>,
}

impl<T> Iterator for RatGenBody<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        let waker = rat_noop_waker();
        let mut cx = std::task::Context::from_waker(&waker);
        match self.body.as_mut().poll(&mut cx) {
            std::task::Poll::Pending => unsafe { (*self.out.0.get()).take() },
            std::task::Poll::Ready(()) => None,
        }
    }
}

/// A `StopIteration` that a generator raises itself would look as if it was done.
fn rat_gen_error(payload: RatPayload) -> RatPayload {
    match payload.downcast_ref::<RatException>() {
        Some(e) if e.kind == "StopIteration" => {
            rat_payload("RuntimeError", "generator raised StopIteration".to_string())
        }
        _ => payload,
    }
}

struct RatYield(bool);

fn rat_yield<T>(out: &RatOut<T>, value: T) -> RatYield {
    unsafe { *out.0.get() = Some(value) };
    RatYield(false)
}

impl std::future::Future for RatYield {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        match std::mem::replace(&mut self.0, true) {
            true => std::task::Poll::Ready(()),
            false => std::task::Poll::Pending,
        }
    }
}

impl<T: Send + 'static> RatGen<T> {
    fn new<F: std::future::Future<Output = ()> + Send + 'static>(body: impl FnOnce(RatOut<T>) -> F) -> Self {
        let slot = std::sync::Arc::new(std::cell::UnsafeCell::new(None));
        let body = std::boxed::Box::pin(body(RatOut(slot.clone())));
        Self::with(Some(std::boxed::Box::new(RatGenBody { body, out: RatOut(slot) })))
    }

    fn from_items(items: Vec<T>) -> Self {
        Self::with(Some(std::boxed::Box::new(items.into_iter())))
    }
}

impl<T> RatGen<T> {
    fn with(items: Option<std::boxed::Box<dyn Iterator<Item = T> + Send>>) -> Self {
        RatGen(std::sync::Arc::new(RatGenCell {
            running: std::sync::atomic::AtomicBool::new(false),
            items: std::cell::UnsafeCell::new(items),
        }))
    }
}

impl<T> Iterator for RatGen<T> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        if self.0.running.swap(true, std::sync::atomic::Ordering::Acquire) {
            rat_raise("ValueError", "generator already executing".to_string());
        }
        let items = unsafe { &mut *self.0.items.get() };
        let item = match items {
            Some(items) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| items.next())),
            None => Ok(None),
        };
        if !matches!(item, Ok(Some(_))) {
            *items = None;
        }
        self.0.running.store(false, std::sync::atomic::Ordering::Release);
        item.unwrap_or_else(|payload| std::panic::resume_unwind(rat_gen_error(payload)))
    }
}

fn rat_next<T>(item: Option<T>) -> T {
    item.unwrap_or_else(|| rat_raise("StopIteration", String::new()))
}

impl<T> Clone for RatGen<T> {
    fn clone(&self) -> Self {
        RatGen(self.0.clone())
    }
}

impl<T> Default for RatGen<T> {
    fn default() -> Self {
        RatGen::with(None)
    }
}

impl<T> std::fmt::Debug for RatGen<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<generator>")
    }
}

impl<T> PartialEq for RatGen<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> PartialOrd for RatGen<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        std::sync::Arc::as_ptr(&self.0).partial_cmp(&std::sync::Arc::as_ptr(&other.0))
    }
}

impl<T> RatShow for RatGen<T> {
    fn rat_repr(&self) -> String {
        "<generator>".to_string()
    }
}

thread_local! {
    static RAT_THREAD_ID: std::thread::ThreadId = std::thread::current().id();
}

fn rat_thread_id() -> std::thread::ThreadId {
    RAT_THREAD_ID.with(|id| *id)
}

/// Can there be other threads? Is set before the first one starts, and stays set. Rust functions
/// of the program could start some too.
static RAT_HAS_THREADS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(RAT_USES_RUST_CODE);

fn rat_has_threads() -> bool {
    RAT_HAS_THREADS.load(std::sync::atomic::Ordering::Relaxed)
}

/// The thread that started the first other one, if that wasn't Rust code.
static RAT_FIRST_THREAD: std::sync::OnceLock<std::thread::ThreadId> = std::sync::OnceLock::new();

/// Like `Arc`, but counting is as fast as with `Rc` while there are no other threads.
struct RatSnapshot<T>(std::ptr::NonNull<RatCounted<T>>);

struct RatCounted<T> {
    count: std::sync::atomic::AtomicUsize,
    value: T,
}

// SAFETY: as for `Arc`. Without atomic steps, it only counts while no other thread can.
unsafe impl<T: Send + Sync> Send for RatSnapshot<T> {}
unsafe impl<T: Send + Sync> Sync for RatSnapshot<T> {}

impl<T> RatSnapshot<T> {
    fn new(value: T) -> Self {
        let counted = RatCounted { count: std::sync::atomic::AtomicUsize::new(1), value };
        RatSnapshot(std::ptr::NonNull::from(std::boxed::Box::leak(std::boxed::Box::new(counted))))
    }

    #[inline(always)]
    fn counted(&self) -> &RatCounted<T> {
        // SAFETY: it is freed with the last snapshot.
        unsafe { self.0.as_ref() }
    }

    fn is_only(&self) -> bool {
        self.counted().count.load(std::sync::atomic::Ordering::Acquire) == 1
    }
}

impl<T: Clone> RatSnapshot<T> {
    /// The value, for changing it. Other snapshots keep the one they have.
    #[inline(always)]
    fn make_mut(&mut self) -> &mut T {
        if !self.is_only() {
            *self = RatSnapshot::new(self.counted().value.clone());
        }
        // SAFETY: nobody else has it.
        unsafe { &mut self.0.as_mut().value }
    }

    fn into_value(mut self) -> T
    where
        T: Default,
    {
        std::mem::take(self.make_mut())
    }
}

impl<T> Clone for RatSnapshot<T> {
    #[inline(always)]
    fn clone(&self) -> Self {
        let count = &self.counted().count;
        if rat_has_threads() {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        } else {
            count.store(count.load(std::sync::atomic::Ordering::Relaxed) + 1, std::sync::atomic::Ordering::Relaxed);
        }
        RatSnapshot(self.0)
    }
}

impl<T> std::ops::Deref for RatSnapshot<T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        &self.counted().value
    }
}

impl<T> Drop for RatSnapshot<T> {
    #[inline(always)]
    fn drop(&mut self) {
        let count = &self.counted().count;
        let before = if rat_has_threads() {
            count.fetch_sub(1, std::sync::atomic::Ordering::AcqRel)
        } else {
            let n = count.load(std::sync::atomic::Ordering::Relaxed);
            count.store(n - 1, std::sync::atomic::Ordering::Relaxed);
            n
        };
        if before == 1 {
            // SAFETY: this was the last one.
            drop(unsafe { std::boxed::Box::from_raw(self.0.as_ptr()) });
        }
    }
}

/// A variable that several functions use. Reading it gives a snapshot, which stays the same when
/// the variable changes.
struct RatGlobal<T> {
    name: &'static str,
    /// Is only used while `lock` is held, or while there are no other threads: taking a lock is
    /// slow compared to most things that programs do with a variable.
    state: std::cell::UnsafeCell<RatGlobalState<T>>,
    lock: std::sync::Mutex<()>,
    given_back: std::sync::Condvar,
    /// How many threads wait for `given_back`. Only changes while `lock` is held.
    waiting: std::sync::atomic::AtomicUsize,
}

// SAFETY: see `state`. No reference to it is kept: values leave it as a `RatSnapshot`.
unsafe impl<T: Send + Sync> Sync for RatGlobal<T> {}
unsafe impl<T: Send + Sync> Send for RatGlobal<T> {}

enum RatGlobalState<T> {
    Unset,
    Set(RatSnapshot<T>),
    /// A thread is changing it. There is no id if it was the only thread.
    Taken(Option<std::thread::ThreadId>),
}

struct RatGlobalMut<'a, T: Clone + Default> {
    global: &'a RatGlobal<T>,
    /// Is only None while it is dropped.
    value: Option<RatSnapshot<T>>,
}

impl<T: Clone + Default> RatGlobal<T> {
    const fn new(name: &'static str) -> Self {
        RatGlobal {
            name,
            state: std::cell::UnsafeCell::new(RatGlobalState::Unset),
            lock: std::sync::Mutex::new(()),
            given_back: std::sync::Condvar::new(),
            waiting: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Holds the lock, if there can be other threads.
    #[inline(always)]
    fn hold(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        match rat_has_threads() {
            true => Some(rat_lock(&self.lock)),
            false => None,
        }
    }

    /// Runs `f`, which must not use the variable itself, when no other thread is changing it.
    #[inline(always)]
    fn with<R>(&self, f: impl FnOnce(&mut RatGlobalState<T>) -> R) -> R {
        let mut held = self.hold();
        // SAFETY: no other thread is here, as `held` says, and `f` doesn't come back here.
        while let RatGlobalState::Taken(id) = unsafe { &*self.state.get() } {
            held = self.wait(held, *id);
        }
        f(unsafe { &mut *self.state.get() })
    }

    #[cold]
    fn wait<'a>(
        &'a self,
        held: Option<std::sync::MutexGuard<'a, ()>>,
        id: Option<std::thread::ThreadId>,
    ) -> Option<std::sync::MutexGuard<'a, ()>> {
        let id = id.or(RAT_FIRST_THREAD.get().copied());
        let Some(held) = held.filter(|_| id != Some(rat_thread_id())) else {
            rat_raise("RuntimeError", format!("`{}` is used while a call that changes it is running", self.name));
        };
        self.waiting.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let held = self.given_back.wait(held).unwrap_or_else(|e| e.into_inner());
        self.waiting.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        Some(held)
    }

    #[cold]
    fn undefined(&self) -> ! {
        rat_raise("NameError", format!("name '{}' is not defined", self.name))
    }

    /// The value, if there is one and nothing is changing it.
    fn peek(&self) -> Option<RatSnapshot<T>> {
        let _held = self.hold();
        // SAFETY: as in `with`.
        match unsafe { &*self.state.get() } {
            RatGlobalState::Set(v) => Some(v.clone()),
            _ => None,
        }
    }

    #[inline(always)]
    fn get(&self) -> RatSnapshot<T> {
        let value = self.with(|state| match state {
            RatGlobalState::Set(v) => Some(v.clone()),
            _ => None,
        });
        value.unwrap_or_else(|| self.undefined())
    }

    #[inline(always)]
    fn take(&self, is_new: bool) -> RatGlobalMut<'_, T> {
        let value = self.with(|state| match state {
            RatGlobalState::Unset if !is_new => None,
            _ => match std::mem::replace(state, RatGlobalState::Taken(rat_has_threads().then(rat_thread_id))) {
                RatGlobalState::Set(v) => Some(v),
                _ => Some(RatSnapshot::new(T::default())),
            },
        });
        match value {
            Some(v) => RatGlobalMut { global: self, value: Some(v) },
            None => self.undefined(),
        }
    }

    /// For changing the value it has.
    fn change(&self) -> RatGlobalMut<'_, T> {
        self.take(false)
    }

    /// For giving it a new value.
    fn slot(&self) -> RatGlobalMut<'_, T> {
        self.take(true)
    }
}

impl<T: Clone + Default> std::ops::Deref for RatGlobalMut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value.as_ref().unwrap()
    }
}

impl<T: Clone + Default> std::ops::DerefMut for RatGlobalMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().unwrap().make_mut()
    }
}

impl<T: Clone + Default> Drop for RatGlobalMut<'_, T> {
    fn drop(&mut self) {
        if let Some(v) = self.value.take() {
            let held = self.global.hold();
            // SAFETY: no other thread is here, as `held` says.
            unsafe { *self.global.state.get() = RatGlobalState::Set(v) };
            // Waking up threads takes time, also if there are none.
            if self.global.waiting.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                drop(held);
                self.global.given_back.notify_all();
            }
        }
    }
}

/// Gives a parameter that inner functions changed back to the caller when the function ends.
struct RatGiveBack<'a, T, G: Clone + Default> {
    param: &'a mut T,
    shared: std::sync::Arc<RatGlobal<G>>,
    back: fn(G) -> T,
}

impl<'a, T: Default, G: Clone + Default> RatGiveBack<'a, T, G> {
    fn new(param: &'a mut T, shared: std::sync::Arc<RatGlobal<G>>, there: fn(T) -> G, back: fn(G) -> T) -> Self {
        *shared.slot() = there(std::mem::take(param));
        RatGiveBack { param, shared, back }
    }
}

impl<T, G: Clone + Default> Drop for RatGiveBack<'_, T, G> {
    fn drop(&mut self) {
        // An inner function that lives on still needs the value.
        let is_last = std::sync::Arc::strong_count(&self.shared) == 1;
        let value = self.shared.with(|state| match (is_last, &*state) {
            (true, _) => std::mem::replace(state, RatGlobalState::Unset),
            (false, RatGlobalState::Set(v)) => RatGlobalState::Set(v.clone()),
            (false, _) => RatGlobalState::Unset,
        });
        if let RatGlobalState::Set(v) = value {
            *self.param = (self.back)(v.into_value());
        }
    }
}

struct RatMutexInner<T> {
    value: std::sync::Mutex<T>,
    /// Which thread holds the lock, and how many times (it is re-entrant).
    owner: std::sync::Mutex<Option<(std::thread::ThreadId, usize)>>,
    released: std::sync::Condvar,
}

struct RatMutex<T>(std::sync::Arc<RatMutexInner<T>>);

struct RatMutexGuard<'a, T>(&'a RatMutex<T>);

impl<T> Drop for RatMutexGuard<'_, T> {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl<T> RatMutex<T> {
    fn new(v: T) -> Self {
        Self(std::sync::Arc::new(RatMutexInner {
            value: std::sync::Mutex::new(v),
            owner: std::sync::Mutex::new(None),
            released: std::sync::Condvar::new(),
        }))
    }

    /// Take the lock (`with m:`). Other threads' `get`/`set`/`with` wait until `release`.
    fn acquire(&self) {
        let me = std::thread::current().id();
        let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &mut *owner {
                None => {
                    *owner = Some((me, 1));
                    return;
                }
                Some((id, depth)) if *id == me => {
                    *depth += 1;
                    return;
                }
                Some(_) => owner = self.0.released.wait(owner).unwrap(),
            }
        }
    }

    fn release(&self) {
        let mut owner = self.0.owner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, depth)) = &mut *owner {
            *depth -= 1;
            if *depth == 0 {
                *owner = None;
                self.0.released.notify_one();
            }
        }
    }

    fn guard(&self) -> RatMutexGuard<'_, T> {
        self.acquire();
        RatMutexGuard(self)
    }

    fn set(&self, v: T) {
        let _g = self.guard();
        *self.0.value.lock().unwrap_or_else(|e| e.into_inner()) = v;
    }
}

impl<T: Clone> RatMutex<T> {
    fn get(&self) -> T {
        let _g = self.guard();
        let v = self.0.value.lock().unwrap_or_else(|e| e.into_inner()).clone();
        v
    }
}

impl<T> Clone for RatMutex<T> {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::clone(&self.0))
    }
}

impl<T: Default> Default for RatMutex<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for RatMutex<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let _g = self.guard();
        f.debug_tuple("Mutex").field(&*self.0.value.lock().unwrap_or_else(|e| e.into_inner())).finish()
    }
}

impl<T: PartialEq> PartialEq for RatMutex<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T: PartialOrd> PartialOrd for RatMutex<T> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        let a = std::sync::Arc::as_ptr(&self.0) as *const () as usize;
        let b = std::sync::Arc::as_ptr(&other.0) as *const () as usize;
        a.partial_cmp(&b)
    }
}

impl<T: RatShow> RatShow for RatMutex<T> {
    fn rat_repr(&self) -> String {
        let _g = self.guard();
        let s = self.0.value.lock().unwrap_or_else(|e| e.into_inner()).rat_repr();
        format!("Mutex({})", s)
    }
}

/// A callable value. Arguments are passed by `&mut` so that a function which modifies its
/// parameter can hand the change back to the caller.
struct RatFn<Args, R> {
    code: RatCode<Args, R>,
    /// Does it surely leave its arguments as they are?
    only_reads: bool,
}

enum RatCode<Args, R> {
    Missing,
    Plain(std::sync::Arc<dyn Fn(&mut Args) -> R + Send + Sync>),
    /// Returns its exceptions instead of unwinding.
    Raising(std::sync::Arc<dyn Fn(&mut Args) -> Result<R, RatPayload> + Send + Sync>),
}

impl<Args, R> Clone for RatFn<Args, R> {
    fn clone(&self) -> Self {
        let code = match &self.code {
            RatCode::Missing => RatCode::Missing,
            RatCode::Plain(f) => RatCode::Plain(f.clone()),
            RatCode::Raising(f) => RatCode::Raising(f.clone()),
        };
        Self { code, only_reads: self.only_reads }
    }
}

impl<Args, R> Default for RatFn<Args, R> {
    fn default() -> Self {
        Self { code: RatCode::Missing, only_reads: false }
    }
}

impl<Args, R> std::fmt::Debug for RatFn<Args, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<function>")
    }
}

impl<Args, R> PartialEq for RatFn<Args, R> {
    fn eq(&self, other: &Self) -> bool {
        self.address() == other.address()
    }
}

impl<Args, R> PartialOrd for RatFn<Args, R> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        self.address().partial_cmp(&other.address())
    }
}

impl<Args, R> RatShow for RatFn<Args, R> {
    fn rat_repr(&self) -> String {
        "<function>".to_string()
    }
}

impl<Args, R> RatFn<Args, R> {
    fn new<F: Fn(&mut Args) -> R + Send + Sync + 'static>(f: F) -> Self {
        Self { code: RatCode::Plain(std::sync::Arc::new(f)), only_reads: false }
    }

    fn raising<F>(f: F) -> Self
    where
        F: Fn(&mut Args) -> Result<R, RatPayload> + Send + Sync + 'static,
    {
        Self { code: RatCode::Raising(std::sync::Arc::new(f)), only_reads: false }
    }

    fn reading(self) -> Self {
        Self { only_reads: true, ..self }
    }

    fn address(&self) -> usize {
        match &self.code {
            RatCode::Missing => 0,
            RatCode::Plain(f) => std::sync::Arc::as_ptr(f) as *const () as usize,
            RatCode::Raising(f) => std::sync::Arc::as_ptr(f) as *const () as usize,
        }
    }

    fn call(&self, args: &mut Args) -> R {
        match &self.code {
            RatCode::Plain(f) => f(args),
            _ => rat_ok(self.call_or(args)),
        }
    }

    fn call_or(&self, args: &mut Args) -> Result<R, RatPayload> {
        match &self.code {
            RatCode::Plain(f) => Ok(f(args)),
            RatCode::Raising(f) => f(args),
            RatCode::Missing => {
                Err(rat_payload("TypeError", "called uninitialized function".to_string()))
            }
        }
    }
}

/// Collected output is written when there is this much of it, or after this time.
const RAT_FULL: usize = 1 << 16;
/// How much `readline` reads at once.
const RAT_AHEAD: usize = 1 << 13;
const RAT_SOON: std::time::Duration = std::time::Duration::from_millis(100);

/// An open file, and what was written to it but isn't on the disk yet.
struct RatOpenFile {
    /// Does it leave `\r\n` as it is?
    raw: bool,
    file: std::fs::File,
    path: String,
    text: Vec<u8>,
    written_at: Option<std::time::Instant>,
    /// Is output collected and written in big pieces? Only for normal files.
    collects: bool,
    /// What `readline` has read from the file already. `ahead[used..]` is still to be given out.
    ahead: Vec<u8>,
    used: usize,
}

type RatFileSlot = std::sync::Mutex<Option<RatOpenFile>>;

/// The files that may have collected output.
static RAT_FILES: std::sync::Mutex<Vec<std::sync::Weak<RatFileSlot>>> = std::sync::Mutex::new(Vec::new());

/// The text with `\n` for `\r\n` and `\r`, as Python reads files.
fn rat_plain_bytes(text: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (i, b) in text.iter().enumerate() {
        match b {
            b'\r' => out.push(b'\n'),
            b'\n' if i > 0 && text[i - 1] == b'\r' => {}
            b => out.push(*b),
        }
    }
    out
}

fn rat_plain_ends(text: Vec<u8>) -> String {
    String::from_utf8_lossy(&rat_plain_bytes(text)).into_owned()
}

impl RatOpenFile {
    fn write(&mut self, s: &str) -> std::io::Result<()> {
        self.write_bytes(s.as_bytes())
    }

    fn write_bytes(&mut self, data: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        // As in Python, writing goes on after what was read from the file.
        (self.ahead, self.used) = (Vec::new(), 0);
        if !self.collects {
            return self.file.write_all(data);
        }
        self.text.extend_from_slice(data);
        if self.text.len() >= RAT_FULL || self.written_at.is_none_or(|t| t.elapsed() >= RAT_SOON) {
            return self.flush();
        }
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        use std::io::Write;
        if self.text.is_empty() {
            return Ok(());
        }
        self.written_at = Some(std::time::Instant::now());
        let result = self.file.write_all(&self.text);
        self.text.clear();
        result
    }

    fn read(&mut self) -> std::io::Result<String> {
        use std::io::Read;
        self.flush()?;
        let mut text = String::new();
        let ahead = std::mem::take(&mut self.ahead);
        let used = std::mem::take(&mut self.used);
        if self.raw {
            (&ahead[used..]).chain(&mut self.file).read_to_string(&mut text)?;
            return Ok(text);
        }
        self.file.read_to_string(&mut text)?;
        if text.contains('\r') {
            text = rat_plain_ends(text.into_bytes());
        }
        if used < ahead.len() {
            text.insert_str(0, &String::from_utf8_lossy(&ahead[used..]));
        }
        Ok(text)
    }

    fn read_line(&mut self) -> std::io::Result<String> {
        let line = self.read_line_bytes()?;
        Ok(String::from_utf8(line).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }

    fn read_line_bytes(&mut self) -> std::io::Result<Vec<u8>> {
        use std::io::Read;
        self.flush()?;
        let mut line = Vec::new();
        loop {
            let mut rest = &self.ahead[self.used..];
            self.used += std::io::BufRead::read_until(&mut rest, b'\n', &mut line)?;
            if line.last() == Some(&b'\n') {
                break;
            }
            self.used = 0;
            self.ahead.resize(RAT_AHEAD, 0);
            let read = self.file.read(&mut self.ahead);
            self.ahead.truncate(*read.as_ref().unwrap_or(&0));
            if read? == 0 {
                break;
            }
            if !self.raw && self.ahead.contains(&b'\r') {
                // `\r\n` may be split between two reads.
                let mut next = [0];
                while self.ahead.last() == Some(&b'\r') && self.file.read(&mut next)? == 1 {
                    self.ahead.push(next[0]);
                }
                let ahead = std::mem::take(&mut self.ahead);
                self.ahead = rat_plain_bytes(ahead);
            }
        }
        Ok(line)
    }

    /// For when no code is left that could catch an exception.
    fn flush_or_report(&mut self) {
        if let Err(e) = self.flush() {
            let exc = rat_exc_from_payload(rat_io_err(e, &self.path));
            eprintln!("RatError: {}: {}", exc.kind, exc.msg);
        }
    }
}

impl Drop for RatOpenFile {
    fn drop(&mut self) {
        self.flush_or_report();
    }
}

/// Writes what is collected for all open files, before anything else can look at them.
fn rat_flush_files() {
    let files: Vec<_> = rat_lock(&RAT_FILES).iter().filter_map(|f| f.upgrade()).collect();
    for f in files {
        if let Some(file) = rat_lock(&f).as_mut() {
            file.flush_or_report();
        }
    }
}

#[derive(Clone)]
struct RatFile {
    inner: std::sync::Arc<RatFileSlot>,
    path: String,
    /// 0 for `sys.stdin`, 1 for `sys.stdout`, 2 for `sys.stderr`.
    std: Option<i64>,
}

impl Default for RatFile {
    fn default() -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(None)),
            path: String::new(),
            std: None,
        }
    }
}

impl std::fmt::Debug for RatFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<file '{}'>", self.path)
    }
}

impl PartialEq for RatFile {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl PartialOrd for RatFile {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        let a = std::sync::Arc::as_ptr(&self.inner) as usize;
        let b = std::sync::Arc::as_ptr(&other.inner) as usize;
        a.partial_cmp(&b)
    }
}

impl RatShow for RatFile {
    fn rat_repr(&self) -> String {
        format!("<file '{}'>", self.path)
    }
}

fn rat_io_err(e: std::io::Error, path: &str) -> RatPayload {
    let kind = match e.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        std::io::ErrorKind::AlreadyExists => "FileExistsError",
        std::io::ErrorKind::IsADirectory => "IsADirectoryError",
        std::io::ErrorKind::NotADirectory => "NotADirectoryError",
        _ => "OSError",
    };
    // Windows has its own numbers and texts for these.
    let known = match kind {
        _ if !cfg!(windows) => None,
        "FileNotFoundError" => Some((2, "No such file or directory")),
        "PermissionError" => Some((13, "Permission denied")),
        "FileExistsError" => Some((17, "File exists")),
        "NotADirectoryError" => Some((20, "Not a directory")),
        _ if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => Some((41, "Directory not empty")),
        _ => None,
    };
    let text = match e.raw_os_error() {
        Some(_) if known.is_some() => {
            let (code, why) = known.unwrap_or_default();
            format!("[Errno {}] {}: {}", code, why, rat_repr_str(path))
        }
        Some(code) => {
            let why = e.to_string();
            let why = why.split(" (os error").next().unwrap_or_default();
            format!("[Errno {}] {}: {}", code, why, rat_repr_str(path))
        }
        None => format!("{}: {}", path, e),
    };
    rat_payload(kind, text)
}

fn rat_open(path: &str, mode: &str) -> RatFile {
    rat_ok(rat_open_or(path, mode))
}

fn rat_open_or(path: &str, mode: &str) -> Result<RatFile, RatPayload> {
    if mode.contains('b') {
        let help = "write the mode of a binary file in the call itself, such as `open(path, \"rb\")`";
        return Err(rat_payload("ValueError", help.to_string()));
    }
    rat_open_as(path, mode, false)
}

fn rat_open_as(path: &str, mode: &str, is_binary: bool) -> Result<RatFile, RatPayload> {
    let mut opts = std::fs::OpenOptions::new();
    // The compiler marks `newline=""` that way.
    let raw = mode.ends_with('\0') || is_binary;
    let mode = mode.trim_end_matches('\0');
    match mode {
        "r" | "rt" | "rb" | "br" => {
            opts.read(true);
        }
        "w" | "wt" | "wb" | "bw" => {
            opts.write(true).create(true).truncate(true);
        }
        "a" | "at" | "ab" | "ba" => {
            opts.write(true).create(true).append(true);
        }
        "x" | "xt" | "xb" | "bx" => {
            opts.write(true).create_new(true);
        }
        "r+" | "w+" | "r+b" | "w+b" | "rb+" | "wb+" => {
            let is_new = mode.starts_with('w');
            opts.read(true).write(true).create(is_new).truncate(is_new);
        }
        _ => return Err(rat_payload("ValueError", format!("invalid mode: {}", rat_repr_str(mode)))),
    }
    rat_flush_files();
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) => return Err(rat_io_err(e, path)),
    };
    // Rust code of the program may look at the file at any time.
    let collects = !mode.starts_with('r') || mode.contains('+');
    let collects = collects && !RAT_USES_RUST_CODE && file.metadata().is_ok_and(|m| m.is_file());
    let open = RatOpenFile { file, raw, path: path.to_string(), text: Vec::new(), written_at: None, collects, ahead: Vec::new(), used: 0 };
    let inner = std::sync::Arc::new(std::sync::Mutex::new(Some(open)));
    if collects {
        let mut files = rat_lock(&RAT_FILES);
        files.retain(|f| f.strong_count() > 0);
        files.push(std::sync::Arc::downgrade(&inner));
    }
    Ok(RatFile { inner, path: path.to_string(), std: None })
}

fn rat_sys_file(which: i64) -> RatFile {
    let path = ["<stdin>", "<stdout>", "<stderr>"][which as usize].to_string();
    RatFile { path, std: Some(which), ..RatFile::default() }
}

fn rat_sys_platform() -> String {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    }
    .to_string()
}

/// `sys.exit("text")`
fn rat_sys_exit_with(text: String) {
    rat_flush();
    eprintln!("{}", text);
    rat_sys_exit(1)
}

fn rat_file_flush(f: &RatFile) {
    if f.std.is_some() {
        return rat_flush();
    }
    if let Some(Err(e)) = rat_lock(&f.inner).as_mut().map(|file| file.flush()) {
        std::panic::resume_unwind(rat_io_err(e, &f.path));
    }
}

/// `print(..., file=f)`
fn rat_print_to(f: &RatFile, parts: &[String], sep: &str, end: &str) {
    if f.std == Some(1) {
        return rat_print(parts, sep, end);
    }
    rat_file_write(f, &(parts.join(sep) + end));
}

/// A `&String` for a text in the program.
macro_rules! rat_text {
    ($text:expr) => {{
        static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        TEXT.get_or_init(|| String::from($text))
    }};
}

/// The characters of a text. The loop can change the variable that held it.
struct RatLetters {
    text: String,
    at: usize,
}

fn rat_letters(text: &str) -> RatLetters {
    RatLetters { text: text.to_string(), at: 0 }
}

impl Iterator for RatLetters {
    type Item = char;
    #[inline]
    fn next(&mut self) -> Option<char> {
        let c = self.text[self.at..].chars().next()?;
        self.at += c.len_utf8();
        Some(c)
    }
}

fn rat_chars(text: &str) -> impl Iterator<Item = String> {
    rat_letters(text).map(String::from)
}

#[inline]
fn rat_put_char(place: &mut String, c: char) {
    place.clear();
    place.push(c);
}

fn rat_stdin_text(text: String) -> String {
    if text.contains('\r') { rat_plain_ends(text.into_bytes()) } else { text }
}

fn rat_file_read(f: &RatFile) -> String {
    if f.std == Some(0) {
        rat_flush();
        let read = std::io::read_to_string(std::io::stdin());
        return rat_stdin_text(read.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path))));
    }
    let mut guard = f.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file.".to_string());
    };
    file.read().unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)))
}

fn rat_file_readlines(f: &RatFile) -> Vec<String> {
    let s = rat_file_read(f);
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, ch) in s.char_indices() {
        if ch == '\n' {
            out.push(s[start..=i].to_string());
            start = i + 1;
        }
    }
    if start < s.len() {
        out.push(s[start..].to_string());
    }
    out
}

/// The lines of a file, each read when the loop gets there.
struct RatFileLines(RatFile);

impl Iterator for RatFileLines {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        Some(rat_file_readline(&self.0)).filter(|line| !line.is_empty())
    }
}

fn rat_file_lines(f: &RatFile) -> RatFileLines {
    RatFileLines(f.clone())
}

fn rat_file_readline(f: &RatFile) -> String {
    if f.std == Some(0) {
        rat_flush();
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line);
        read.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)));
        return rat_stdin_text(line);
    }
    let mut guard = f.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file.".to_string());
    };
    file.read_line().unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)))
}

fn rat_file_write(f: &RatFile, s: &str) -> i64 {
    match f.std {
        Some(1) => rat_print(&[s.to_string()], "", ""),
        Some(2) => {
            use std::io::Write;
            rat_flush();
            let _ = std::io::stderr().write_all(s.as_bytes());
        }
        _ => {}
    }
    if f.std.is_some_and(|n| n > 0) {
        return s.chars().count() as i64;
    }
    let mut guard = f.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file.".to_string());
    };
    if let Err(e) = file.write(s) {
        std::panic::resume_unwind(rat_io_err(e, &f.path));
    }
    s.chars().count() as i64
}

fn rat_file_close(f: &RatFile) {
    let file = rat_lock(&f.inner).take();
    if let Some(Err(e)) = file.map(|mut file| file.flush()) {
        std::panic::resume_unwind(rat_io_err(e, &f.path));
    }
}

/// `f.fileno()`
fn rat_file_fileno(f: &RatFile) -> i64 {
    if let Some(n) = f.std {
        return n;
    }
    let guard = rat_lock(&f.inner);
    let Some(open) = guard.as_ref() else {
        rat_raise("ValueError", "I/O operation on closed file".to_string());
    };
    #[cfg(unix)]
    return std::os::fd::AsRawFd::as_raw_fd(&open.file) as i64;
    #[cfg(windows)]
    return std::os::windows::io::AsRawHandle::as_raw_handle(&open.file) as usize as i64;
}

fn rat_sys_argv() -> Vec<String> {
    std::env::args().collect()
}

fn rat_sys_exit(code: i64) -> ! {
    RAT_EXITS.store(true, std::sync::atomic::Ordering::Relaxed);
    rat_raise(RAT_SYS_EXIT, code.to_string());
}

fn rat_os_getenv(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn rat_os_exists(path: &str) -> bool {
    rat_flush_files();
    std::path::Path::new(path).exists()
}

fn rat_os_read_text(path: &str) -> String {
    rat_ok(rat_os_read_text_or(path))
}

fn rat_os_read_text_or(path: &str) -> Result<String, RatPayload> {
    rat_flush_files();
    std::fs::read_to_string(path).map_err(|e| rat_io_err(e, path))
}

fn rat_os_write_text(path: &str, content: &str) {
    rat_ok(rat_os_write_text_or(path, content))
}

fn rat_os_write_text_or(path: &str, content: &str) -> Result<(), RatPayload> {
    rat_flush_files();
    std::fs::write(path, content).map_err(|e| rat_io_err(e, path))
}

fn rat_os_remove(path: &str) {
    rat_ok(rat_os_remove_or(path))
}

fn rat_os_remove_or(path: &str) -> Result<(), RatPayload> {
    rat_flush_files();
    std::fs::remove_file(path).map_err(|e| rat_io_err(e, path))
}

fn rat_os_listdir(path: &str) -> Vec<String> {
    rat_ok(rat_os_listdir_or(path))
}

fn rat_os_listdir_or(path: &str) -> Result<Vec<String>, RatPayload> {
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => return Err(rat_io_err(e, path)),
    };
    let mut out = Vec::new();
    for entry in rd {
        if let Ok(e) = entry {
            out.push(e.file_name().to_string_lossy().to_string());
        }
    }
    out.sort();
    Ok(out)
}

/// `f"{x:.2f}"`
fn rat_fixed(x: f64, digits: usize) -> String {
    if x.is_nan() {
        "nan".to_string()
    } else {
        format!("{:.*}", digits, x)
    }
}

// The parts of the bundled modules that aren't written in Rat.

fn rat_time_ns() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64)
}

fn rat_time() -> f64 {
    rat_time_ns() as f64 / 1e9
}

fn rat_perf_counter_ns() -> i64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_nanos() as i64
}

fn rat_perf_counter() -> f64 {
    rat_perf_counter_ns() as f64 / 1e9
}

fn rat_sleep(secs: f64) {
    std::thread::sleep(std::time::Duration::try_from_secs_f64(secs).unwrap_or(std::time::Duration::MAX));
}

/// The Mersenne Twister, as in Python.
struct RatRandom {
    state: [u32; 624],
    next: usize,
    gauss: Option<f64>,
}

static RAT_RANDOM: std::sync::Mutex<Option<RatRandom>> = std::sync::Mutex::new(None);

impl RatRandom {
    fn new(seed: u64) -> Self {
        let key = [seed as u32, (seed >> 32) as u32];
        let key = if key[1] == 0 { &key[..1] } else { &key[..] };
        let mut s = [0u32; 624];
        s[0] = 19650218;
        for i in 1..624 {
            s[i] = 1812433253u32.wrapping_mul(s[i - 1] ^ (s[i - 1] >> 30)).wrapping_add(i as u32);
        }
        let (mut i, mut j) = (1, 0);
        for _ in 0..624 {
            s[i] = (s[i] ^ (s[i - 1] ^ (s[i - 1] >> 30)).wrapping_mul(1664525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j = (j + 1) % key.len();
            if i == 624 {
                s[0] = s[623];
                i = 1;
            }
        }
        for _ in 0..623 {
            s[i] = (s[i] ^ (s[i - 1] ^ (s[i - 1] >> 30)).wrapping_mul(1566083941)).wrapping_sub(i as u32);
            i += 1;
            if i == 624 {
                s[0] = s[623];
                i = 1;
            }
        }
        s[0] = 0x8000_0000;
        RatRandom { state: s, next: 624, gauss: None }
    }

    fn next_u32(&mut self) -> u32 {
        if self.next == 624 {
            let s = &mut self.state;
            for i in 0..624 {
                let y = (s[i] & 0x8000_0000) | (s[(i + 1) % 624] & 0x7fff_ffff);
                s[i] = s[(i + 397) % 624] ^ (y >> 1) ^ (if y & 1 == 1 { 0x9908_b0df } else { 0 });
            }
            self.next = 0;
        }
        let mut y = self.state[self.next];
        self.next += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }

    fn next_f64(&mut self) -> f64 {
        let (a, b) = (self.next_u32() >> 5, self.next_u32() >> 6);
        (a as f64 * 67108864.0 + b as f64) / 9007199254740992.0
    }

    fn below(&mut self, n: u64) -> u64 {
        let bits = 64 - n.leading_zeros();
        loop {
            let r = if bits <= 32 {
                (self.next_u32() >> (32 - bits)) as u64
            } else {
                let low = self.next_u32() as u64;
                low | ((self.next_u32() >> (64 - bits)) as u64) << 32
            };
            if r < n {
                return r;
            }
        }
    }
}

fn rat_with_random<R>(f: impl FnOnce(&mut RatRandom) -> R) -> R {
    let mut r = RAT_RANDOM.lock().unwrap_or_else(|e| e.into_inner());
    f(r.get_or_insert_with(|| RatRandom::new(rat_any_seed())))
}

fn rat_any_seed() -> u64 {
    use std::hash::BuildHasher;
    std::collections::hash_map::RandomState::new().hash_one(rat_time_ns())
}

fn rat_random_seed(n: i64) {
    rat_with_random(|r| *r = RatRandom::new(n.unsigned_abs()));
}

fn rat_random_seed_any() {
    rat_with_random(|r| *r = RatRandom::new(rat_any_seed()));
}

/// The first numbers inside of a `random.Random(n)`.
fn rat_random_state(n: i64) -> Vec<i64> {
    RatRandom::new(n.unsigned_abs()).state.iter().map(|&x| i64::from(x)).collect()
}

fn rat_random_state_any() -> Vec<i64> {
    RatRandom::new(rat_any_seed()).state.iter().map(|&x| i64::from(x)).collect()
}

fn rat_random() -> f64 {
    rat_with_random(|r| r.next_f64())
}

fn rat_random_below(n: i64) -> i64 {
    rat_with_random(|r| r.below(n as u64) as i64)
}

fn rat_random_gauss() -> f64 {
    rat_with_random(|r| {
        if let Some(z) = r.gauss.take() {
            return z;
        }
        let angle = r.next_f64() * std::f64::consts::TAU;
        let radius = (-2.0 * (1.0 - r.next_f64()).ln()).sqrt();
        r.gauss = Some(angle.sin() * radius);
        angle.cos() * radius
    })
}

fn rat_math1(name: String, x: f64) -> f64 {
    match name.as_str() {
        "log2" => x.log2(),
        "log10" => x.log10(),
        "log1p" => x.ln_1p(),
        "expm1" => x.exp_m1(),
        "asin" => x.asin(),
        "acos" => x.acos(),
        "atan" => x.atan(),
        "sinh" => x.sinh(),
        "cosh" => x.cosh(),
        "tanh" => x.tanh(),
        _ => x.cbrt(),
    }
}

/// The exact sum, rounded once.
fn rat_fsum(xs: Vec<f64>) -> f64 {
    let mut parts: Vec<f64> = Vec::new();
    let mut special = 0.0;
    for mut x in xs {
        if !x.is_finite() {
            special += x;
            continue;
        }
        let mut kept = 0;
        for i in 0..parts.len() {
            let mut y = parts[i];
            if x.abs() < y.abs() {
                std::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let lo = y - (hi - x);
            if lo != 0.0 {
                parts[kept] = lo;
                kept += 1;
            }
            x = hi;
        }
        parts.truncate(kept);
        parts.push(x);
    }
    if special != 0.0 || special.is_nan() {
        return special;
    }
    let Some(mut hi) = parts.pop() else { return 0.0 };
    let mut lo = 0.0;
    while let Some(y) = parts.pop() {
        let x = hi;
        hi = x + y;
        lo = y - (hi - x);
        if lo != 0.0 {
            break;
        }
    }
    // Half-way cases are rounded to even, looking at what is left.
    if parts.last().is_some_and(|p| (lo < 0.0 && *p < 0.0) || (lo > 0.0 && *p > 0.0)) {
        let y = lo * 2.0;
        let x = hi + y;
        if y == x - hi {
            hi = x;
        }
    }
    hi
}

fn rat_text_capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars.as_str().to_lowercase().chars()).collect(),
        None => String::new(),
    }
}

fn rat_text_casefold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

fn rat_text_swapcase(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_uppercase() {
            out.extend(c.to_lowercase());
        } else {
            out.extend(c.to_uppercase());
        }
    }
    out
}

fn rat_text_isalnum(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_alphanumeric)
}

fn rat_text_isalpha(s: &str) -> bool {
    !s.is_empty() && s.chars().all(char::is_alphabetic)
}

fn rat_text_isascii(s: &str) -> bool {
    s.is_ascii()
}

/// The zeros of other scripts than ours. The digits up to nine follow each of them.
const RAT_ZEROS: &[u32] = &[
    0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0,
    0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50,
    0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10, 0x104a0, 0x10d30, 0x10d40, 0x11066,
    0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x116d0, 0x116da, 0x11730,
    0x118e0, 0x11950, 0x11bf0, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16130, 0x16a60, 0x16ac0, 0x16b50,
    0x16d70, 0x1ccf0, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e5f1,
    0x1e950, 0x1fbf0,
];

/// Digits that aren't part of a decimal number, such as `²` and `①`: the first and the last one.
const RAT_OTHER_DIGITS: &[(u32, u32)] = &[
    (0xb2, 0xb3), (0xb9, 0xb9), (0x1369, 0x1371), (0x19da, 0x19da), (0x2070, 0x2070), (0x2074, 0x2079),
    (0x2080, 0x2089), (0x2460, 0x2468), (0x2474, 0x247c), (0x2488, 0x2490), (0x24ea, 0x24ea),
    (0x24f5, 0x24fd), (0x24ff, 0x24ff), (0x2776, 0x277e), (0x2780, 0x2788), (0x278a, 0x2792),
    (0x10a40, 0x10a43), (0x10e60, 0x10e68), (0x11052, 0x1105a), (0x1f100, 0x1f10a),
];

/// Chinese characters that are numbers.
const RAT_HAN_NUMBERS: &[u32] = &[
    0x3405, 0x3483, 0x382a, 0x3b4d, 0x4e00, 0x4e03, 0x4e07, 0x4e09, 0x4e24, 0x4e5d, 0x4e8c, 0x4e94, 0x4e96,
    0x4eac, 0x4ebf, 0x4ec0, 0x4edf, 0x4ee8, 0x4f0d, 0x4f70, 0x4fe9, 0x5006, 0x5104, 0x5146, 0x5169, 0x516b,
    0x516d, 0x5341, 0x5343, 0x5344, 0x5345, 0x534c, 0x53c1, 0x53c2, 0x53c3, 0x53c4, 0x56db, 0x58f1, 0x58f9,
    0x5e7a, 0x5efe, 0x5eff, 0x5f0c, 0x5f0d, 0x5f0e, 0x5f10, 0x62d0, 0x62fe, 0x634c, 0x67d2, 0x6d1e, 0x6f06,
    0x7396, 0x767e, 0x7695, 0x79ed, 0x8086, 0x842c, 0x8cae, 0x8cb3, 0x8d30, 0x920e, 0x94a9, 0x9621, 0x9646,
    0x964c, 0x9678, 0x96f6, 0xf96b, 0xf973, 0xf978, 0xf9b2, 0xf9d1, 0xf9d3, 0xf9fd, 0x20001, 0x20064, 0x200e2,
    0x20121, 0x2092a, 0x20983, 0x2098c, 0x2099c, 0x20aea, 0x20afd, 0x20b19, 0x22390, 0x22998, 0x23b1b,
    0x2626d, 0x2f890,
];

/// The value of a digit of any script.
fn rat_decimal(c: char) -> Option<u32> {
    if c.is_ascii() {
        return c.to_digit(10);
    }
    let c = c as u32;
    let at = RAT_ZEROS.partition_point(|zero| *zero <= c);
    at.checked_sub(1).map(|i| c - RAT_ZEROS[i]).filter(|d| *d < 10)
}

fn rat_is_digit(c: char) -> bool {
    let is_other = |c: u32| RAT_OTHER_DIGITS.iter().any(|(first, last)| (*first..=*last).contains(&c));
    rat_decimal(c).is_some() || !c.is_ascii() && is_other(c as u32)
}

fn rat_text_isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(rat_is_digit)
}

fn rat_text_isdecimal(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| rat_decimal(c).is_some())
}

fn rat_text_isnumeric(s: &str) -> bool {
    let is_number = |c: char| c.is_numeric() || RAT_HAN_NUMBERS.binary_search(&(c as u32)).is_ok();
    !s.is_empty() && s.chars().all(is_number)
}

fn rat_text_isspace(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c))
}

fn rat_text_isidentifier(s: &str) -> bool {
    let is_start = |c: char| c == '_' || c.is_alphabetic();
    s.chars().next().is_some_and(is_start) && s.chars().all(|c| is_start(c) || c.is_numeric())
}

fn rat_text_islower(s: &str) -> bool {
    s.chars().any(char::is_lowercase) && !s.chars().any(char::is_uppercase)
}

fn rat_text_isupper(s: &str) -> bool {
    s.chars().any(char::is_uppercase) && !s.chars().any(char::is_lowercase)
}

fn rat_text_istitle(s: &str) -> bool {
    let (mut in_word, mut found) = (false, false);
    for c in s.chars() {
        if c.is_uppercase() && in_word || c.is_lowercase() && !in_word {
            return false;
        }
        in_word = c.is_uppercase() || c.is_lowercase();
        found |= in_word;
    }
    found
}

/// How many characters are missing for `width`, and the one to use.
fn rat_text_missing(s: &str, width: i64, fill: &str) -> (usize, char) {
    let mut chars = fill.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        panic!("TypeError: The fill character must be exactly one character long");
    };
    ((width - s.chars().count() as i64).max(0) as usize, c)
}

fn rat_text_padded(s: &str, left: usize, right: usize, fill: char) -> String {
    let mut out = String::with_capacity(s.len() + (left + right) * fill.len_utf8());
    out.extend(std::iter::repeat(fill).take(left));
    out.push_str(s);
    out.extend(std::iter::repeat(fill).take(right));
    out
}

fn rat_text_center(s: &str, width: i64, fill: &str) -> String {
    let (n, c) = rat_text_missing(s, width, fill);
    let left = n / 2 + (n & width as usize & 1);
    rat_text_padded(s, left, n - left, c)
}

fn rat_text_ljust(s: &str, width: i64, fill: &str) -> String {
    let (n, c) = rat_text_missing(s, width, fill);
    rat_text_padded(s, 0, n, c)
}

fn rat_text_rjust(s: &str, width: i64, fill: &str) -> String {
    let (n, c) = rat_text_missing(s, width, fill);
    rat_text_padded(s, n, 0, c)
}

fn rat_text_zfill(s: &str, width: i64) -> String {
    let (n, _) = rat_text_missing(s, width, "0");
    let sign = if s.starts_with(['+', '-']) { 1 } else { 0 };
    format!("{}{}", &s[..sign], rat_text_padded(&s[sign..], n, 0, '0'))
}

fn rat_text_expandtabs(s: &str, size: i64) -> String {
    let (mut out, mut column) = (String::new(), 0);
    for c in s.chars() {
        if c == '\t' {
            let n = if size > 0 { size - column % size } else { 0 };
            out.extend(std::iter::repeat(' ').take(n as usize));
            column += n;
        } else {
            out.push(c);
            column = if c == '\n' || c == '\r' { 0 } else { column + 1 };
        }
    }
    out
}

fn rat_text_removeprefix(s: &str, part: &str) -> String {
    s.strip_prefix(part).unwrap_or(s).to_string()
}

fn rat_text_removesuffix(s: &str, part: &str) -> String {
    s.strip_suffix(part).unwrap_or(s).to_string()
}

fn rat_text_separator(sep: &str) -> &str {
    if sep.is_empty() {
        panic!("ValueError: empty separator");
    }
    sep
}

fn rat_text_partition(s: &str, sep: &str) -> (String, String, String) {
    match s.split_once(rat_text_separator(sep)) {
        Some((a, b)) => (a.to_string(), sep.to_string(), b.to_string()),
        None => (s.to_string(), String::new(), String::new()),
    }
}

fn rat_text_rpartition(s: &str, sep: &str) -> (String, String, String) {
    match s.rsplit_once(rat_text_separator(sep)) {
        Some((a, b)) => (a.to_string(), sep.to_string(), b.to_string()),
        None => (String::new(), String::new(), s.to_string()),
    }
}

fn rat_text_split(s: &str, sep: Option<&str>, most: i64) -> Vec<String> {
    let most = if most < 0 { usize::MAX } else { most as usize };
    if let Some(sep) = sep {
        return s.splitn(most.saturating_add(1), rat_text_separator(sep)).map(str::to_string).collect();
    }
    let (mut out, mut rest) = (Vec::new(), s.trim_start());
    while !rest.is_empty() {
        let end = if out.len() == most { rest.len() } else { rest.find(char::is_whitespace).unwrap_or(rest.len()) };
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    out
}

fn rat_text_rsplit(s: &str, sep: Option<&str>, most: i64) -> Vec<String> {
    let most = if most < 0 { usize::MAX } else { most as usize };
    let mut out: Vec<String> = Vec::new();
    if let Some(sep) = sep {
        out.extend(s.rsplitn(most.saturating_add(1), rat_text_separator(sep)).map(str::to_string));
    } else {
        let mut rest = s.trim_end();
        while !rest.is_empty() {
            let last = rest.char_indices().rev().find(|(_, c)| c.is_whitespace());
            let start = if out.len() == most { 0 } else { last.map_or(0, |(i, c)| i + c.len_utf8()) };
            out.push(rest[start..].to_string());
            rest = rest[..start].trim_end();
        }
    }
    out.reverse();
    out
}

fn rat_text_splitlines(s: &str, keep: bool) -> Vec<String> {
    let mut out = Vec::new();
    let (mut start, mut chars) = (0, s.char_indices().peekable());
    while let Some((i, c)) = chars.next() {
        if !matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            continue;
        }
        let mut end = i + c.len_utf8();
        if c == '\r' && chars.next_if(|(_, next)| *next == '\n').is_some() {
            end += 1;
        }
        out.push(s[start..if keep { end } else { i }].to_string());
        start = end;
    }
    if start < s.len() {
        out.push(s[start..].to_string());
    }
    out
}

/// The part of `s` from `start` to `end`, and how many characters are before it. `None` if `start`
/// is behind the end.
fn rat_text_part(s: &str, start: Option<i64>, end: Option<i64>) -> Option<(&str, i64)> {
    if start.is_none() && end.is_none() {
        return Some((s, 0));
    }
    let len = s.chars().count() as i64;
    let at = |i: i64| if i < 0 { (i + len).max(0) } else { i };
    let (start, end) = (at(start.unwrap_or(0)), at(end.unwrap_or(len)).min(len));
    if start > end {
        return None;
    }
    let byte = |n: i64| match s.is_ascii() {
        true => n as usize,
        false => s.char_indices().nth(n as usize).map_or(s.len(), |(i, _)| i),
    };
    Some((&s[byte(start)..byte(end)], start))
}

fn rat_text_find(s: &str, part: &str, start: Option<i64>, end: Option<i64>) -> i64 {
    let found = rat_text_part(s, start, end).and_then(|(s, n)| Some(n + s[..s.find(part)?].chars().count() as i64));
    found.unwrap_or(-1)
}

fn rat_text_rfind(s: &str, part: &str, start: Option<i64>, end: Option<i64>) -> i64 {
    let found = rat_text_part(s, start, end).and_then(|(s, n)| Some(n + s[..s.rfind(part)?].chars().count() as i64));
    found.unwrap_or(-1)
}

fn rat_text_index(s: &str, part: &str, start: Option<i64>, end: Option<i64>) -> i64 {
    match rat_text_find(s, part, start, end) {
        -1 => panic!("ValueError: substring not found"),
        i => i,
    }
}

fn rat_text_rindex(s: &str, part: &str, start: Option<i64>, end: Option<i64>) -> i64 {
    match rat_text_rfind(s, part, start, end) {
        -1 => panic!("ValueError: substring not found"),
        i => i,
    }
}

fn rat_text_count(s: &str, part: &str, start: Option<i64>, end: Option<i64>) -> i64 {
    rat_text_part(s, start, end).map_or(0, |(s, _)| rat_str_count(s, part))
}

fn rat_text_startswith(s: &str, parts: &[&str], start: Option<i64>, end: Option<i64>) -> bool {
    rat_text_part(s, start, end).is_some_and(|(s, _)| parts.iter().any(|p| s.starts_with(p)))
}

fn rat_text_endswith(s: &str, parts: &[&str], start: Option<i64>, end: Option<i64>) -> bool {
    rat_text_part(s, start, end).is_some_and(|(s, _)| parts.iter().any(|p| s.ends_with(p)))
}

fn rat_text_replace(s: &str, old: &str, new: &str, most: i64) -> String {
    if most < 0 { s.replace(old, new) } else { s.replacen(old, new, most as usize) }
}

fn rat_dict_setdefault<K: std::hash::Hash + Eq, V: Clone>(d: &mut RatDict<K, V>, k: K, v: V) -> V {
    if let Some(old) = d.get(&k) {
        return old.clone();
    }
    d.insert(k, v.clone());
    v
}

fn rat_dict_popitem<K: std::hash::Hash + Eq + Clone, V>(d: &mut RatDict<K, V>, last: bool) -> (K, V) {
    while let Some(None) = d.entries.last() {
        d.entries.pop();
    }
    d.first = d.first.min(d.entries.len() as u32);
    let found = if last { d.entries.last() } else { d.entries.get(d.first as usize) };
    let Some(Some((k, _))) = found else {
        panic!("KeyError: 'popitem(): dictionary is empty'");
    };
    let k = k.clone();
    match d.remove(&k) {
        Some(v) => (k, v),
        None => panic!("KeyError: 'popitem(): dictionary is empty'"),
    }
}

fn rat_dict_move_to_end<K: std::hash::Hash + Eq + Clone + RatShow, V>(d: &mut RatDict<K, V>, k: K, last: bool) {
    let v = rat_dict_pop(d, &k);
    if last {
        d.insert(k, v);
        return;
    }
    let mut old = std::mem::replace(d, RatDict::new());
    d.id = std::mem::take(&mut old.id);
    d.insert(k, v);
    d.extend(old);
}

fn rat_int_bit_length(n: i64) -> i64 {
    64 - n.unsigned_abs().leading_zeros() as i64
}

fn rat_int_bit_count(n: i64) -> i64 {
    n.unsigned_abs().count_ones() as i64
}

fn rat_float_is_integer(x: f64) -> bool {
    x.is_finite() && x.fract() == 0.0
}

fn rat_columns<T>(rows: Vec<Vec<T>>) -> Vec<Vec<T>> {
    let count = rows.iter().map(|r| r.len()).min().unwrap_or(0);
    let mut out: Vec<Vec<T>> = (0..count).map(|_| Vec::with_capacity(rows.len())).collect();
    for row in rows {
        for (column, x) in out.iter_mut().zip(row) {
            column.push(x);
        }
    }
    out
}

/// Borrows `x` for a function that is gone before `x` can change.
unsafe fn rat_borrowed<'a, T>(x: &T) -> &'a T {
    unsafe { &*(x as *const T) }
}

/// `hash(x)`. It is the same in every run.
fn rat_hash_value<T: std::hash::Hash>(x: &T) -> i64 {
    let mut h = RatHasher(7);
    x.hash(&mut h);
    std::hash::Hasher::finish(&h) as i64
}

fn rat_hash_float(x: f64) -> i64 {
    if x == x.trunc() && x.abs() < 9e18 { rat_hash_value(&(x as i64)) } else { rat_hash_value(&x.to_bits()) }
}

fn rat_hash_all(parts: &[i64]) -> i64 {
    rat_hash_value(&parts)
}

/// Reads a format spec that wasn't known before. `ty` is the name of the type of the value.
fn rat_format_spec(spec: &str, ty: &str) -> Result<RatFormat, RatPayload> {
    let fail = |msg: String| Err(rat_payload("ValueError", msg));
    let is_align = |c: &char| matches!(c, '<' | '>' | '^' | '=');
    let all: Vec<char> = spec.chars().collect();
    let mut i = 0;
    let (mut fill, mut align) = (None, None);
    if all.get(1).is_some_and(is_align) {
        (fill, align) = (Some(all[0]), Some(all[1]));
        i = 2;
    } else if all.first().is_some_and(is_align) {
        align = Some(all[0]);
        i = 1;
    }
    let mut next = |wanted: &[char]| {
        let found = all.get(i).copied().filter(|c| wanted.contains(c));
        i += found.is_some() as usize;
        found
    };
    let digits: Vec<char> = ('0'..='9').collect();
    let sign = next(&['+', '-', ' ']);
    let prefix = next(&['#']).is_some();
    let is_text = ty == "str";
    if next(&['0']).is_some() {
        fill = fill.or(Some('0'));
        align = align.or(if is_text { None } else { Some('=') });
    }
    let mut number = |next: &mut dyn FnMut(&[char]) -> Option<char>| {
        let mut n = None;
        while let Some(d) = next(&digits) {
            n = Some(n.unwrap_or(0usize).saturating_mul(10).saturating_add(d as usize - '0' as usize));
        }
        n
    };
    let width = number(&mut next).unwrap_or(0);
    let group = next(&[',', '_']);
    let has_point = next(&['.']).is_some();
    let precision = if has_point { number(&mut next) } else { None };
    if has_point && precision.is_none() {
        return fail("Format specifier missing precision".to_string());
    }
    if width.max(precision.unwrap_or(0)) > 100_000_000 {
        return fail("Too many decimal digits in format string".to_string());
    }
    let kind = all.get(i).copied();
    if all.len() > i + 1 {
        return fail(format!("Invalid format specifier '{}' for object of type '{}'", spec, ty));
    }
    let kinds = match ty {
        "str" => "s",
        "int" => "dboxXcneEfFgG%",
        _ => "neEfFgG%",
    };
    if let Some(k) = kind.filter(|k| !kinds.contains(*k)) {
        return fail(format!("Unknown format code '{}' for object of type '{}'", k, ty));
    }
    if is_text {
        if sign.is_some() {
            return fail("Sign not allowed in string format specifier".to_string());
        }
        if prefix {
            return fail("Alternate form (#) not allowed in string format specifier".to_string());
        }
        if align == Some('=') {
            return fail("'=' alignment not allowed in string format specifier".to_string());
        }
        if let Some(g) = group {
            return fail(format!("Cannot specify '{}' with 's'.", g));
        }
    }
    let is_whole = ty == "int" && matches!(kind, None | Some('d' | 'b' | 'o' | 'x' | 'X' | 'c' | 'n'));
    if is_whole && precision.is_some() {
        return fail("Precision not allowed in integer format specifier".to_string());
    }
    if let (Some(g), Some(k)) = (group, kind) {
        if k == 'n' || k == 'c' || g == ',' && matches!(k, 'b' | 'o' | 'x' | 'X') {
            return fail(format!("Cannot specify '{}' with '{}'.", g, k));
        }
    }
    if kind == Some('c') && sign.is_some() {
        return fail("Sign not allowed with integer format specifier 'c'".to_string());
    }
    Ok(RatFormat {
        fill: fill.unwrap_or(' '),
        align: align.unwrap_or(if is_text { '<' } else { '>' }),
        sign: sign.unwrap_or('-'),
        prefix,
        width,
        group,
        precision,
        kind: kind.unwrap_or(' '),
    })
}

fn rat_format_any_int_or(n: i64, spec: String) -> Result<String, RatPayload> {
    if spec.is_empty() {
        return Ok(n.to_string());
    }
    let f = rat_format_spec(&spec, "int")?;
    Ok(if matches!(f.kind, 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') { rat_format_float(n as f64, &f) } else { rat_format_int(n, &f) })
}

fn rat_format_any_float_or(x: f64, spec: String) -> Result<String, RatPayload> {
    if spec.is_empty() {
        return Ok(x.rat_repr());
    }
    rat_format_spec(&spec, "float").map(|f| rat_format_float(x, &f))
}

fn rat_format_any_text_or(s: String, spec: String) -> Result<String, RatPayload> {
    if spec.is_empty() {
        return Ok(s);
    }
    rat_format_spec(&spec, "str").map(|f| rat_format_text(s, &f))
}

fn rat_format_any_int(n: i64, spec: String) -> String {
    rat_ok(rat_format_any_int_or(n, spec))
}

fn rat_format_any_float(x: f64, spec: String) -> String {
    rat_ok(rat_format_any_float_or(x, spec))
}

fn rat_format_any_text(s: String, spec: String) -> String {
    rat_ok(rat_format_any_text_or(s, spec))
}
