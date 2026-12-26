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
}

impl RatException {
    fn new(kind: impl Into<String>, msg: impl Into<String>) -> Self {
        let (file, line) = rat_get_loc();
        Self {
            kind: kind.into(),
            msg: msg.into(),
            file,
            line,
        }
    }
}

type RatPayload = Box<dyn std::any::Any + Send + 'static>;

enum RatFlow<R> {
    Normal,
    Return(R),
    Break,
    Continue,
}

fn rat_builtin_exc_parent(kind: &str) -> Option<&'static str> {
    match kind {
        "ArithmeticError" | "LookupError" | "ValueError" | "TypeError" | "RuntimeError"
        | "AssertionError" | "NotImplementedError" | "OSError" => Some("Exception"),
        "IOError" | "FileNotFoundError" => Some("OSError"),
        "RecursionError" => Some("RuntimeError"),
        "ZeroDivisionError" | "OverflowError" => Some("ArithmeticError"),
        "IndexError" | "KeyError" => Some("LookupError"),
        _ => None,
    }
}

fn rat_exc_parent(kind: &str) -> Option<String> {
    if let Some(p) = rat_builtin_exc_parent(kind) {
        return Some(p.to_string());
    }
    rat_user_exc_parent(kind).map(|s| s.to_string())
}

fn rat_exc_matches(exc: &RatException, targets: &[&str]) -> bool {
    let mut cur = Some(exc.kind.clone());
    while let Some(k) = cur {
        if targets.iter().any(|t| *t == k) {
            return true;
        }
        cur = rat_exc_parent(&k);
    }
    false
}

fn rat_raise(kind: &str, msg: String) -> ! {
    std::panic::resume_unwind(Box::new(RatException::new(kind, msg)));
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
    if raw.contains("list index out of range")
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

fn rat_report_uncaught(payload: RatPayload) -> ! {
    let exc = rat_exc_from_payload(payload);
    let kind = rat_unmangle(&exc.kind);
    if exc.msg.is_empty() {
        eprintln!("RatError: {}", kind);
    } else {
        eprintln!("RatError: {}: {}", kind, exc.msg);
    }
    if !exc.file.is_empty() && exc.line > 0 {
        eprintln!("  --> {}:{}", exc.file, exc.line);
    }
    std::process::exit(1);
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

// Usable stack per thread. The rest of the thread's stack is headroom for the runtime.
const RAT_THREAD_STACK: usize = 8 * 1024 * 1024;
const RAT_STACK_BUDGET: usize = if cfg!(windows) { 700 * 1024 } else { 7 * 1024 * 1024 };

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

fn rat_spawn_thread<R: Send + 'static>(
    f: impl FnOnce() -> Result<R, RatPayload> + Send + 'static,
) -> RatTask<R> {
    let started = std::thread::Builder::new()
        .stack_size(RAT_THREAD_STACK)
        .spawn(move || {
            rat_stack_init();
            f()
        });
    match started {
        Ok(jh) => RatTask::from_thread(jh),
        Err(e) => rat_raise("RuntimeError", format!("could not start thread: {}", e)),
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
        } else if self.fract() == 0.0 && self.abs() < 1e16 {
            let v = if *self == 0.0 && self.is_sign_negative() {
                return "-0.0".to_string();
            } else {
                *self as i64
            };
            format!("{}.0", v)
        } else {
            format!("{}", self)
        }
    }
}

impl RatShow for bool {
    fn rat_repr(&self) -> String {
        if *self { "True" } else { "False" }.to_string()
    }
}

impl RatShow for String {
    fn rat_repr(&self) -> String {
        let escaped = self.replace('\\', "\\\\").replace('\'', "\\'");
        format!("'{}'", escaped)
    }
    fn rat_str(&self) -> String {
        self.clone()
    }
}

impl RatShow for &str {
    fn rat_repr(&self) -> String {
        let escaped = self.replace('\\', "\\\\").replace('\'', "\\'");
        format!("'{}'", escaped)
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

impl RatShow for RatException {
    fn rat_repr(&self) -> String {
        let escaped = self.msg.replace('\\', "\\\\").replace('\'', "\\'");
        format!("{}('{}')", self.kind, escaped)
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

impl<K: RatShow, V: RatShow> RatShow for std::collections::BTreeMap<K, V> {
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

fn rat_set_remove<T: Ord>(s: &mut std::collections::BTreeSet<T>, v: &T) {
    if !s.remove(v) {
        rat_raise("KeyError", "element not in set".to_string());
    }
}

fn rat_set_pop<T: Ord + Clone>(s: &mut std::collections::BTreeSet<T>) -> T {
    match s.pop_first() {
        Some(v) => v,
        None => rat_raise("KeyError", "pop from empty set".to_string()),
    }
}

fn rat_list_del<T>(v: &mut Vec<T>, idx: i64) {
    let len = v.len() as i64;
    let i = if idx < 0 { idx + len } else { idx };
    if i < 0 || i >= len {
        rat_raise("IndexError", "list index out of range".to_string());
    }
    v.remove(i as usize);
}

fn rat_dict_del<K: Ord + RatShow, V>(m: &mut std::collections::BTreeMap<K, V>, k: &K) {
    if m.remove(k).is_none() {
        rat_raise("KeyError", k.rat_repr());
    }
}

impl<A: RatShow> RatShow for (A,) {
    fn rat_repr(&self) -> String {
        format!("({},)", self.0.rat_repr())
    }
}

impl<A: RatShow, B: RatShow> RatShow for (A, B) {
    fn rat_repr(&self) -> String {
        format!("({}, {})", self.0.rat_repr(), self.1.rat_repr())
    }
}

impl<A: RatShow, B: RatShow, C: RatShow> RatShow for (A, B, C) {
    fn rat_repr(&self) -> String {
        format!(
            "({}, {}, {})",
            self.0.rat_repr(),
            self.1.rat_repr(),
            self.2.rat_repr()
        )
    }
}

impl<A: RatShow, B: RatShow, C: RatShow, D: RatShow> RatShow for (A, B, C, D) {
    fn rat_repr(&self) -> String {
        format!(
            "({}, {}, {}, {})",
            self.0.rat_repr(),
            self.1.rat_repr(),
            self.2.rat_repr(),
            self.3.rat_repr()
        )
    }
}

fn rat_format_value(s: String, align: char, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        return s;
    }
    let pad = width - len;
    match align {
        '>' => format!("{}{}", " ".repeat(pad), s),
        '<' => format!("{}{}", s, " ".repeat(pad)),
        '^' => {
            let left = pad / 2;
            let right = pad - left;
            format!("{}{}{}", " ".repeat(left), s, " ".repeat(right))
        }
        _ => s,
    }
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

fn rat_at_mut<T>(xs: &mut Vec<T>, idx: i64) -> &mut T {
    match rat_norm_index(xs.len(), idx) {
        Some(i) => &mut xs[i],
        None => panic!("list index out of range"),
    }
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

fn rat_list_insert<T>(xs: &mut Vec<T>, idx: i64, val: T) {
    let len = xs.len() as i64;
    let pos = if idx < 0 {
        (idx + len).max(0) as usize
    } else {
        (idx as usize).min(xs.len())
    };
    xs.insert(pos, val);
}

fn rat_list_index<T: PartialEq>(xs: &Vec<T>, val: &T) -> i64 {
    match xs.iter().position(|x| x == val) {
        Some(i) => i as i64,
        None => panic!("ValueError: item is not in list"),
    }
}

fn rat_list_remove<T: PartialEq>(xs: &mut Vec<T>, val: &T) {
    match xs.iter().position(|x| x == val) {
        Some(i) => {
            xs.remove(i);
        }
        None => panic!("ValueError: item is not in list"),
    }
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

fn rat_dict_ref<'a, K: Ord + RatShow, V>(
    d: &'a std::collections::BTreeMap<K, V>,
    k: &K,
) -> &'a V {
    match d.get(k) {
        Some(v) => v,
        None => panic!("KeyError: {}", k.rat_repr()),
    }
}

fn rat_dict_mut<'a, K: Ord + RatShow, V>(
    d: &'a mut std::collections::BTreeMap<K, V>,
    k: &K,
) -> &'a mut V {
    match d.get_mut(k) {
        Some(v) => v,
        None => panic!("KeyError: {}", k.rat_repr()),
    }
}

fn rat_dict_pop<K: Ord + RatShow, V>(
    d: &mut std::collections::BTreeMap<K, V>,
    k: &K,
) -> V {
    match d.remove(k) {
        Some(v) => v,
        None => panic!("KeyError: {}", k.rat_repr()),
    }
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
    if b == 0.0 {
        panic!("division by zero");
    }
    (a / b).floor()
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
    if b == 0.0 {
        panic!("division by zero");
    }
    let r = a % b;
    if r != 0.0 && ((r < 0.0) != (b < 0.0)) {
        r + b
    } else {
        r
    }
}

fn rat_ipow(base: i64, exp: i64) -> i64 {
    if exp < 0 {
        panic!("negative exponent in integer power");
    }
    base.checked_pow(exp as u32)
        .unwrap_or_else(|| panic!("integer overflow"))
}

fn rat_slice_bounds(len: i64, start: Option<i64>, stop: Option<i64>, step: i64) -> Vec<usize> {
    if step == 0 {
        panic!("ValueError: slice step cannot be zero");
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
    out
}

fn rat_slice_list<T: Clone>(xs: &Vec<T>, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> Vec<T> {
    let idxs = rat_slice_bounds(xs.len() as i64, start, stop, step.unwrap_or(1));
    idxs.into_iter().map(|i| xs[i].clone()).collect()
}

fn rat_slice_str(s: &str, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> String {
    let chars: Vec<char> = s.chars().collect();
    let idxs = rat_slice_bounds(chars.len() as i64, start, stop, step.unwrap_or(1));
    idxs.into_iter().map(|i| chars[i]).collect()
}

fn rat_str_at(s: &str, idx: i64) -> String {
    let chars: Vec<char> = s.chars().collect();
    match rat_norm_index(chars.len(), idx) {
        Some(i) => chars[i].to_string(),
        None => panic!("string index out of range"),
    }
}

#[derive(Default)]
struct RatRange {
    cur: i64,
    stop: i64,
    step: i64,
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
        print!("{}", prompt);
        let _ = std::io::stdout().flush();
    }
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    line
}

fn rat_parse_int(s: &str) -> i64 {
    let t = s.trim();
    match t.parse::<i64>() {
        Ok(v) => v,
        Err(_) => panic!("ValueError: invalid literal for int(): '{}'", s),
    }
}

fn rat_parse_float(s: &str) -> f64 {
    let t = s.trim();
    match t.parse::<f64>() {
        Ok(v) => v,
        Err(_) => panic!("ValueError: could not convert string to float: '{}'", s),
    }
}

fn rat_round_int(x: f64) -> i64 {
    x.round_ties_even() as i64
}

fn rat_round_digits(x: f64, digits: i64) -> f64 {
    if digits >= 0 {
        let factor = 10f64.powi(digits as i32);
        (x * factor).round_ties_even() / factor
    } else {
        let factor = 10f64.powi((-digits) as i32);
        (x / factor).round_ties_even() * factor
    }
}

fn rat_sort_list<T: PartialOrd>(xs: &mut Vec<T>) {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
}

fn rat_sorted<T: Clone + PartialOrd>(xs: &Vec<T>) -> Vec<T> {
    let mut out = xs.clone();
    rat_sort_list(&mut out);
    out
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

fn rat_str_count(s: &str, sub: &str) -> i64 {
    if sub.is_empty() {
        (s.chars().count() + 1) as i64
    } else {
        s.matches(sub).count() as i64
    }
}

fn rat_sleep_ms(ms: i64) {
    if ms > 0 {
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
        Some(t) => std::thread::sleep(t.saturating_duration_since(std::time::Instant::now())),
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
    Thread(std::thread::JoinHandle<Result<R, RatPayload>>),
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

    fn from_thread(jh: std::thread::JoinHandle<Result<R, RatPayload>>) -> Self {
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
            RatTaskInner::Thread(jh) => match jh.join() {
                Ok(Ok(v)) => v,
                Ok(Err(p)) => std::panic::resume_unwind(p),
                Err(p) => std::panic::resume_unwind(p),
            },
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
        let mut guard = self.0.lock().unwrap();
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
                match jh.join() {
                    Ok(Ok(v)) => std::task::Poll::Ready(v),
                    Ok(Err(p)) => std::panic::resume_unwind(p),
                    Err(p) => std::panic::resume_unwind(p),
                }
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
        .map(|t| t.0.lock().unwrap().take())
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
                    match jh.join() {
                        Ok(Ok(v)) => results[i] = Some(v),
                        Ok(Err(p)) => std::panic::resume_unwind(p),
                        Err(p) => std::panic::resume_unwind(p),
                    }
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
        let mut owner = self.0.owner.lock().unwrap();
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
        let mut owner = self.0.owner.lock().unwrap();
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
        *self.0.value.lock().unwrap() = v;
    }
}

impl<T: Clone> RatMutex<T> {
    fn get(&self) -> T {
        let _g = self.guard();
        let v = self.0.value.lock().unwrap().clone();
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
        f.debug_tuple("Mutex").field(&*self.0.value.lock().unwrap()).finish()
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
        let s = self.0.value.lock().unwrap().rat_repr();
        format!("Mutex({})", s)
    }
}

/// A callable value. Arguments are passed by `&mut` so that a function which modifies its
/// parameter can hand the change back to the caller.
struct RatFn<Args, R>(Option<std::sync::Arc<dyn Fn(&mut Args) -> R + Send + Sync>>);

impl<Args, R> Clone for RatFn<Args, R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<Args, R> Default for RatFn<Args, R> {
    fn default() -> Self {
        Self(None)
    }
}

impl<Args, R> std::fmt::Debug for RatFn<Args, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<function>")
    }
}

impl<Args, R> PartialEq for RatFn<Args, R> {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl<Args, R> PartialOrd for RatFn<Args, R> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        let a = self.0.as_ref().map(|p| std::sync::Arc::as_ptr(p) as *const () as usize).unwrap_or(0);
        let b = other.0.as_ref().map(|p| std::sync::Arc::as_ptr(p) as *const () as usize).unwrap_or(0);
        a.partial_cmp(&b)
    }
}

impl<Args, R> RatShow for RatFn<Args, R> {
    fn rat_repr(&self) -> String {
        "<function>".to_string()
    }
}

impl<Args, R> RatFn<Args, R> {
    fn new<F: Fn(&mut Args) -> R + Send + Sync + 'static>(f: F) -> Self {
        Self(Some(std::sync::Arc::new(f)))
    }

    fn call(&self, args: &mut Args) -> R {
        match &self.0 {
            Some(f) => f(args),
            None => rat_raise("TypeError", "called uninitialized function".to_string()),
        }
    }
}

#[derive(Clone)]
struct RatFile {
    inner: std::sync::Arc<std::sync::Mutex<Option<std::fs::File>>>,
    path: String,
}

impl Default for RatFile {
    fn default() -> Self {
        Self {
            inner: std::sync::Arc::new(std::sync::Mutex::new(None)),
            path: String::new(),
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

fn rat_io_err(e: std::io::Error, path: &str) -> ! {
    if e.kind() == std::io::ErrorKind::NotFound {
        rat_raise("FileNotFoundError", format!("{}: {}", path, e));
    } else {
        rat_raise("OSError", format!("{}: {}", path, e));
    }
}

fn rat_open(path: &str, mode: &str) -> RatFile {
    let mut opts = std::fs::OpenOptions::new();
    match mode {
        "r" | "rt" | "rb" => {
            opts.read(true);
        }
        "w" | "wt" | "wb" => {
            opts.write(true).create(true).truncate(true);
        }
        "a" | "at" | "ab" => {
            opts.write(true).create(true).append(true);
        }
        "r+" | "w+" => {
            opts.read(true).write(true).create(mode == "w+").truncate(mode == "w+");
        }
        _ => rat_raise("ValueError", format!("unsupported file mode: {}", mode)),
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) => rat_io_err(e, path),
    };
    RatFile {
        inner: std::sync::Arc::new(std::sync::Mutex::new(Some(file))),
        path: path.to_string(),
    }
}

fn rat_file_read(f: &RatFile) -> String {
    use std::io::Read;
    let mut guard = f.inner.lock().unwrap();
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file".to_string());
    };
    let mut buf = String::new();
    if let Err(e) = file.read_to_string(&mut buf) {
        rat_io_err(e, &f.path);
    }
    buf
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

fn rat_file_readline(f: &RatFile) -> String {
    use std::io::Read;
    let mut guard = f.inner.lock().unwrap();
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file".to_string());
    };
    let mut bytes = Vec::new();
    let mut b = [0u8; 1];
    loop {
        match file.read(&mut b) {
            Ok(0) => break,
            Ok(_) => {
                bytes.push(b[0]);
                if b[0] == b'\n' {
                    break;
                }
            }
            Err(e) => rat_io_err(e, &f.path),
        }
    }
    String::from_utf8_lossy(&bytes).to_string()
}

fn rat_file_write(f: &RatFile, s: &str) -> i64 {
    use std::io::Write;
    let mut guard = f.inner.lock().unwrap();
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file".to_string());
    };
    if let Err(e) = file.write_all(s.as_bytes()) {
        rat_io_err(e, &f.path);
    }
    s.chars().count() as i64
}

fn rat_file_close(f: &RatFile) {
    let mut guard = f.inner.lock().unwrap();
    *guard = None;
}

fn rat_sys_argv() -> Vec<String> {
    std::env::args().collect()
}

fn rat_sys_exit(code: i64) -> ! {
    std::process::exit((code & 0xff) as i32);
}

fn rat_os_getenv(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn rat_os_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

fn rat_os_read_text(path: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => rat_io_err(e, path),
    }
}

fn rat_os_write_text(path: &str, content: &str) {
    if let Err(e) = std::fs::write(path, content) {
        rat_io_err(e, path);
    }
}

fn rat_os_remove(path: &str) {
    if let Err(e) = std::fs::remove_file(path) {
        rat_io_err(e, path);
    }
}

fn rat_os_listdir(path: &str) -> Vec<String> {
    let rd = match std::fs::read_dir(path) {
        Ok(r) => r,
        Err(e) => rat_io_err(e, path),
    };
    let mut out = Vec::new();
    for entry in rd {
        if let Ok(e) = entry {
            out.push(e.file_name().to_string_lossy().to_string());
        }
    }
    out.sort();
    out
}
