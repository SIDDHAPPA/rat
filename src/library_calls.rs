//! Calls of `json`, `operator` and `re` functions whose types depend on more than the types of the
//! arguments.

use crate::ast::*;
use crate::check::bytes_methods::{FROM_BYTES, FROM_HEX, SEND_DATA, SEND_FILES};
use crate::parser::{JSON_DUMPS, JSON_LOADS, STAR};
use std::collections::{HashMap, HashSet};

/// The most groups that `re.findall` can give as a tuple.
const MOST_GROUPS: usize = 6;

/// What the program says about names that patterns and functions have.
#[derive(Default)]
pub struct Known {
    functions: HashSet<String>,
    params: HashMap<String, Vec<Param>>,
    /// The number of groups of each `NAME = re.compile("...")`.
    patterns: HashMap<String, usize>,
    /// The variables that only hold what `re.compile` gives, and those that hold something else.
    compiled: HashSet<String>,
    not_compiled: HashSet<String>,
    /// The same for the function that is being changed.
    local: std::cell::RefCell<(HashSet<String>, HashSet<String>)>,
    has_asyncio: bool,
    /// The `__name__` of the main file.
    main_name: String,
}

impl Known {
    pub fn new(program: &Program, main_name: &str) -> Self {
        let mut known = Self { main_name: main_name.to_string(), ..Self::default() };
        let mut times: HashMap<String, usize> = HashMap::new();
        for item in &program.items {
            match item {
                TopItem::Func(f) => {
                    known.has_asyncio |= f.name.starts_with("asyncio__");
                    known.functions.insert(f.name.clone());
                    known.params.insert(f.name.clone(), f.params.clone());
                    known.add_patterns(&f.body, &mut times);
                    f.params.iter().for_each(|p| *times.entry(p.name.clone()).or_default() += 2);
                }
                TopItem::Class(ClassDef { methods, .. }) | TopItem::Enum(EnumDef { methods, .. }) => {
                    methods.iter().for_each(|m| known.add_patterns(&m.body, &mut times));
                }
                TopItem::Stmt(s) => {
                    known.add_patterns(std::slice::from_ref(s), &mut times);
                    find_compiled(std::slice::from_ref(s), &mut known.compiled, &mut known.not_compiled);
                }
                _ => {}
            }
        }
        known.patterns.retain(|n, _| times.get(n) == Some(&1));
        known
    }

    fn add_patterns(&mut self, stmts: &[Stmt], times: &mut HashMap<String, usize>) {
        for s in stmts {
            crate::constants::assigned_names(s, &mut |n| *times.entry(n.to_string()).or_default() += 1);
            if let StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, .. } = &s.kind {
                let is_compile = matches!(&value.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(f) if f == "re__compile"));
                if let ExprKind::Call { args, .. } = &value.kind {
                    if let Some(groups) = args.first().filter(|_| is_compile).and_then(|a| groups(&a.value)) {
                        self.patterns.insert(n.clone(), groups);
                    }
                }
            }
            s.blocks().into_iter().for_each(|b| self.add_patterns(b, times));
        }
    }

    /// Call this before the calls in `f` are changed.
    pub fn enter(&self, f: &FnDef) {
        let (mut yes, mut no) = (HashSet::new(), HashSet::new());
        for p in &f.params {
            let is_pattern = matches!(&p.ann, Some(TypeAnn { kind: TypeAnnKind::Named(n) | TypeAnnKind::Generic(n, _), .. }) if n == "re__Pattern");
            if is_pattern { &mut yes } else { &mut no }.insert(p.name.clone());
        }
        find_compiled(&f.body, &mut yes, &mut no);
        *self.local.borrow_mut() = (yes, no);
    }

    pub fn leave(&self) {
        self.local.take();
    }

    /// Does the variable `name` certainly hold what `re.compile` gave?
    fn is_compiled(&self, name: &str) -> bool {
        let (yes, no) = &*self.local.borrow();
        match yes.contains(name) || no.contains(name) {
            true => !no.contains(name),
            false => self.compiled.contains(name) && !self.not_compiled.contains(name),
        }
    }

    fn is_function(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Lambda { .. } => true,
            ExprKind::Name(n) => self.functions.contains(n),
            _ => false,
        }
    }
}

/// Sorts the variables of `stmts` by whether `re.compile` gives their value.
fn find_compiled(stmts: &[Stmt], yes: &mut HashSet<String>, no: &mut HashSet<String>) {
    for s in stmts {
        let is_compile = |e: &Expr| match &e.kind {
            ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(f) if f == "re__compile"),
            _ => false,
        };
        match &s.kind {
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, .. } if is_compile(value) => {
                yes.insert(n.clone());
            }
            _ => crate::constants::assigned_names(s, &mut |n| {
                no.insert(n.to_string());
            }),
        }
        s.blocks().into_iter().for_each(|b| find_compiled(b, yes, no));
    }
}

/// How many groups the pattern `e` has, if it is plain text.
fn groups(e: &Expr) -> Option<usize> {
    let ExprKind::Str(text) = &e.kind else { return None };
    let chars: Vec<char> = text.chars().collect();
    let (mut count, mut i, mut set_start) = (0, 0, None);
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' if set_start.is_none() => {
                i += (chars.get(i + 1) == Some(&'^')) as usize;
                set_start = Some(i);
            }
            ']' if set_start.is_some_and(|s| i > s + 1) => set_start = None,
            '(' if set_start.is_none() => {
                let is_named = chars[i..].starts_with(&['(', '?', 'P', '<']);
                count += (is_named || chars.get(i + 1) != Some(&'?')) as usize;
            }
            _ => {}
        }
        i += 1;
    }
    Some(count)
}

/// Changes the call `e` if it needs it.
pub fn rewrite(e: &mut Expr, known: &Known, fresh: &mut dyn FnMut() -> NodeId) {
    let span = e.span;
    if let Some(kind) = operator(e, fresh) {
        e.kind = kind;
        return;
    }
    if matches!(&e.kind, ExprKind::Name(n) if n == "sqlite3__sqlite_version") {
        // A constant in Python, but only the library knows it.
        let callee = Box::new(Expr { id: fresh(), kind: e.kind.clone(), span });
        e.kind = ExprKind::Call { callee, args: Vec::new() };
        return;
    }
    if let ExprKind::Await(inner) = &mut e.kind {
        // `await asyncio.sleep(1)` is a call of its own in Rat.
        let is_call = |e: &Expr| match &e.kind {
            ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(n) if n == "sleep_ms" || n == "gather"),
            _ => false,
        };
        if is_call(inner) && known.has_asyncio {
            let inner = std::mem::replace(&mut inner.kind, ExprKind::None);
            e.kind = inner;
        }
        return;
    }
    if matches!(&e.kind, ExprKind::Name(n) if n == "_os__environ") {
        let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name("_os__env".to_string()), span });
        e.kind = ExprKind::Call { callee, args: Vec::new() };
        return;
    }
    let std_file = match &e.kind {
        ExprKind::Name(n) => ["_sys__stdin", "_sys__stdout", "_sys__stderr"].iter().position(|f| f == n),
        _ => None,
    };
    if let Some(which) = std_file {
        let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name("_sys__std_file".to_string()), span });
        let value = Expr { id: fresh(), kind: ExprKind::Int(which as i64), span };
        e.kind = ExprKind::Call { callee, args: vec![CallArg { name: None, value, span }] };
        return;
    }
    if let ExprKind::Name(n) = &e.kind {
        if let Some(module) = n.strip_suffix("__name__") {
            let module = module.strip_suffix("__").unwrap_or("__main__").replace("__", ".");
            let module = if n == "__name__" { known.main_name.clone() } else { module };
            e.kind = ExprKind::Str(module);
            return;
        }
    }
    if matches!(&e.kind, ExprKind::Name(n) if n == "_sys__platform") {
        let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name("_sys__platform_name".to_string()), span });
        e.kind = ExprKind::Call { callee, args: Vec::new() };
        return;
    }
    if let ExprKind::Call { callee, args } = &e.kind {
        if matches!(&callee.kind, ExprKind::Name(n) if n == "asyncio__run") && args.len() == 1 && args[0].name.is_none() {
            e.kind = ExprKind::Await(Box::new(args[0].value.clone()));
            return;
        }
    }
    if let ExprKind::Attr { value, name } = &mut e.kind {
        // `sys.stdout.buffer`
        if name == "buffer" {
            if let ExprKind::Call { callee, args } = &mut value.kind {
                if matches!(&callee.kind, ExprKind::Name(n) if n == "_sys__std_file") {
                    let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name("_sys__std_buffer".to_string()), span });
                    e.kind = ExprKind::Call { callee, args: std::mem::take(args) };
                }
            }
        }
        return;
    }
    let ExprKind::Call { callee, args } = &mut e.kind else { return };
    if let ExprKind::Attr { value, name } = &callee.kind {
        let function = match (&value.kind, name.as_str()) {
            (ExprKind::Name(n), "fromhex") if n == "bytes" => Some(FROM_HEX),
            (ExprKind::Name(n), "from_bytes") if n == "int" => Some(FROM_BYTES),
            _ => None,
        };
        if let Some(function) = function {
            callee.kind = ExprKind::Name(function.to_string());
            return;
        }
    }
    if matches!(&callee.kind, ExprKind::Name(n) if (n == "str" || n == "bytes") && !known.functions.contains(n)) && args.len() > 1 {
        // `str(data, "utf-8")` and `bytes(text, "utf-8")`
        let name = if matches!(&callee.kind, ExprKind::Name(n) if n == "str") { "decode" } else { "encode" };
        let value = Box::new(args.remove(0).value);
        callee.kind = ExprKind::Attr { value, name: name.to_string() };
        return;
    }
    // `re.search(PATTERN, text)` is `PATTERN.search(text)`.
    if let (ExprKind::Name(function), Some(first)) = (&callee.kind, args.first().filter(|a| a.name.is_none())) {
        let is_pattern = match &first.value.kind {
            ExprKind::Name(n) => known.is_compiled(n),
            ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(n) if n == "re__compile"),
            _ => false,
        };
        let method = function.strip_prefix("re__").filter(|m| {
            matches!(*m, "search" | "match" | "fullmatch" | "finditer" | "findall" | "split" | "sub" | "subn")
        });
        if let Some(name) = method.filter(|_| is_pattern).map(str::to_string) {
            callee.kind = ExprKind::Attr { value: Box::new(args.remove(0).value), name };
        }
    }
    let mut new = |kind| Expr { id: fresh(), kind, span };
    let arg = |value: Expr| CallArg { name: None, value, span };
    if let ExprKind::Attr { value, name } = &callee.kind {
        // `PATTERN.findall(text)` is `re.findall(PATTERN.pattern, text, PATTERN.flags)`.
        let ExprKind::Name(pattern) = &value.kind else { return };
        let Some(groups) = known.patterns.get(pattern) else { return };
        let plain = args.iter().all(|a| a.name.is_none());
        let function = match (name.as_str(), args.as_slice()) {
            ("findall", [_]) if plain && (2..=MOST_GROUPS).contains(groups) => format!("re__findall{}", groups),
            ("sub", [f, _] | [f, _, _]) if plain && known.is_function(&f.value) => "re__sub_with".to_string(),
            _ => return,
        };
        let mut part = |field: &str| {
            let object = Box::new(new(ExprKind::Name(pattern.clone())));
            arg(new(ExprKind::Attr { value: object, name: field.to_string() }))
        };
        args.insert(0, part("pattern"));
        let mut flags = part("flags");
        flags.name = Some("flags".to_string());
        args.push(flags);
        callee.kind = ExprKind::Name(function);
        return;
    }
    let ExprKind::Name(name) = &mut callee.kind else { return };
    if known.functions.contains("requests__wait_of") {
        if let Some(function) = name.strip_prefix("requests__") {
            requests_args(function, args, &mut new);
        }
    }
    if matches!(name.as_str(), "hmac__new" | "hmac__digest" | "hashlib__file_digest") {
        // These take the name of a checksum, or its function in `hashlib`.
        for a in args.iter_mut() {
            if let ExprKind::Name(n) = &a.value.kind {
                if let Some(hash @ ("md5" | "sha1" | "sha224" | "sha256" | "sha384" | "sha512")) = n.strip_prefix("hashlib__") {
                    a.value.kind = ExprKind::Str(hash.to_string());
                }
            }
        }
    }
    match name.as_str() {
        "functools__partial" => {
            if let Some(lambda) = partial(known, args, &mut new) {
                e.kind = lambda;
            }
        }
        "asyncio__sleep" if args.len() == 1 => {
            let secs = args[0].value.clone();
            args[0] = arg(match secs.kind {
                ExprKind::Int(n) => new(ExprKind::Int(n.saturating_mul(1000))),
                ExprKind::Float(x) => new(ExprKind::Int((x * 1000.0).ceil() as i64)),
                _ => {
                    let (left, right) = (Box::new(secs), Box::new(new(ExprKind::Int(1000))));
                    let ms = arg(new(ExprKind::Binary { op: BinOp::Mul, left, right }));
                    let int = Box::new(new(ExprKind::Name("int".to_string())));
                    new(ExprKind::Call { callee: int, args: vec![ms] })
                }
            });
            *name = "sleep_ms".to_string();
        }
        "asyncio__gather" if args.iter().all(|a| a.name.is_none()) => {
            let starred = match args.as_slice() {
                [CallArg { value: Expr { kind: ExprKind::Call { callee, args }, .. }, .. }]
                    if matches!(&callee.kind, ExprKind::Name(n) if n == STAR) => args.first().map(|a| a.value.clone()),
                _ => None,
            };
            let tasks = match starred {
                Some(all) => all,
                None => new(ExprKind::List(args.iter().map(|a| a.value.clone()).collect())),
            };
            *args = vec![arg(tasks)];
            *name = "gather".to_string();
        }
        // Text is always UTF-8.
        "open" if !known.functions.contains("open") => {
            let keeps_ends = |a: &CallArg| a.name.as_deref() == Some("newline") && a.value.kind == ExprKind::Str(String::new());
            if args.iter().any(keeps_ends) {
                let is_mode = |a: &CallArg| a.name.as_deref() == Some("mode");
                let at = args.iter().position(is_mode).or((args.len() > 1 && args[1].name.is_none()).then_some(1));
                match at.map(|i| &mut args[i].value.kind) {
                    Some(ExprKind::Str(mode)) => mode.push('\0'),
                    Some(_) => return,
                    None => {
                        let mut mode = arg(new(ExprKind::Str("r\0".to_string())));
                        mode.name = Some("mode".to_string());
                        args.push(mode);
                    }
                }
            }
            args.retain(|a| match (a.name.as_deref(), &a.value.kind) {
            (Some("encoding"), ExprKind::Str(e)) => {
                !matches!(e.to_lowercase().replace('_', "-").as_str(), "utf-8" | "utf8" | "ascii" | "us-ascii")
            }
            (Some("newline"), ExprKind::Str(e)) => !matches!(e.as_str(), "" | "\n"),
            (Some("encoding" | "newline" | "errors"), ExprKind::None) => false,
            _ => true,
            })
        }
        "re__findall" => {
            if let Some(n @ 2..=MOST_GROUPS) = args.first().and_then(|a| groups(&a.value)) {
                *name = format!("re__findall{}", n);
            }
        }
        "re__sub" if args.get(1).is_some_and(|a| a.name.is_none() && known.is_function(&a.value)) => {
            *name = "re__sub_with".to_string();
        }
        "json__dumps" => {
            if let Some(all) = dumps_args(args, &mut new) {
                *name = JSON_DUMPS.to_string();
                *args = all;
            }
        }
        "json__loads" if args.len() == 1 => {
            args[0].name = None;
            *name = JSON_LOADS.to_string();
        }
        "json__load" if args.len() == 1 => {
            let read = Box::new(new(ExprKind::Attr { value: Box::new(args[0].value.clone()), name: "read".to_string() }));
            args[0] = arg(new(ExprKind::Call { callee: read, args: Vec::new() }));
            *name = JSON_LOADS.to_string();
        }
        "json__dump" if args.len() >= 2 && args[..2].iter().all(|a| a.name.is_none()) => {
            let file = args.remove(1).value;
            if let Some(all) = dumps_args(args, &mut new) {
                let dumps = Box::new(new(ExprKind::Name(JSON_DUMPS.to_string())));
                let text = new(ExprKind::Call { callee: dumps, args: all });
                callee.kind = ExprKind::Attr { value: Box::new(file), name: "write".to_string() };
                *args = vec![arg(text)];
            }
        }
        _ => {}
    }
}

/// `partial(f, 1, b=2)` as a lambda with the other parameters of `f`.
fn partial(known: &Known, args: &[CallArg], new: &mut dyn FnMut(ExprKind) -> Expr) -> Option<ExprKind> {
    let (f, given) = args.split_first()?;
    let ExprKind::Name(name) = &f.value.kind else { return None };
    let mut calls = false;
    given.iter().for_each(|a| a.value.walk(&mut |e| calls |= matches!(e.kind, ExprKind::Call { .. })));
    if calls {
        return None;
    }
    let count = given.iter().filter(|a| a.name.is_none()).count();
    let rest = known.params.get(name)?.iter().skip(count).filter(|p| {
        p.default.is_none() && !p.is_rest() && !p.is_named_rest() && !given.iter().any(|a| a.name.as_ref() == Some(&p.name))
    });
    let mut params = Vec::new();
    let mut all: Vec<CallArg> = given.iter().filter(|a| a.name.is_none()).cloned().collect();
    let mut named: Vec<CallArg> = given.iter().filter(|a| a.name.is_some()).cloned().collect();
    for p in rest {
        let value = new(ExprKind::Name(p.name.clone()));
        let is_after_named = !named.is_empty() || !params.is_empty() && all.last().is_some_and(|a| a.name.is_some());
        let arg = CallArg { name: is_after_named.then(|| p.name.clone()), span: value.span, value };
        if is_after_named { named.push(arg) } else { all.push(arg) }
        params.push(Param { id: new(ExprKind::None).id, default: None, ..p.clone() });
    }
    all.append(&mut named);
    let callee = Box::new(f.value.clone());
    Some(ExprKind::Lambda { params, body: Box::new(new(ExprKind::Call { callee, args: all })) })
}

/// Writes what `params`, `data` and `json` of a call of `requests` get as JSON, since they take
/// values of any type. The first number in `timeout=(3, 10)` becomes `connect_timeout`.
fn requests_args(function: &str, args: &mut Vec<CallArg>, new: &mut dyn FnMut(ExprKind) -> Expr) {
    let names: &[&str] = match function {
        "get" | "options" | "head" | "delete" => &["url", "params", "data", "json"],
        "post" | "put" | "patch" => &["url", "data", "json", "params"],
        "request" => &["method", "url", "params", "data", "json"],
        _ => return,
    };
    let mut connect = None;
    for (i, a) in args.iter_mut().enumerate() {
        let name = a.name.as_deref().or(names.get(i).copied()).unwrap_or("");
        if matches!(name, "params" | "data" | "json") {
            let value = CallArg { name: None, value: a.value.clone(), span: a.span };
            if let Some(all) = dumps_args(&[value], new) {
                let function = if name == "data" { SEND_DATA } else { JSON_DUMPS };
                let callee = Box::new(new(ExprKind::Name(function.to_string())));
                a.value = Expr { span: a.value.span, ..new(ExprKind::Call { callee, args: all }) };
            }
        } else if name == "files" && a.value.kind != ExprKind::None {
            let value = CallArg { name: None, value: a.value.clone(), span: a.span };
            let callee = Box::new(new(ExprKind::Name(SEND_FILES.to_string())));
            a.value = Expr { span: a.value.span, ..new(ExprKind::Call { callee, args: vec![value] }) };
        } else if let ("timeout", ExprKind::Tuple(parts)) = (name, &a.value.kind) {
            if let [first, second] = parts.as_slice() {
                connect = Some(CallArg { name: Some("connect_timeout".to_string()), value: first.clone(), span: a.span });
                a.value = second.clone();
            }
        }
    }
    args.extend(connect);
}

/// The value, `indent`, `sort_keys`, `ensure_ascii` and both separators.
fn dumps_args(args: &[CallArg], new: &mut dyn FnMut(ExprKind) -> Expr) -> Option<Vec<CallArg>> {
    let (first, rest) = args.split_first()?;
    let mut all = vec![
        first.value.clone(),
        new(ExprKind::None),
        new(ExprKind::Bool(false)),
        new(ExprKind::Bool(true)),
        new(ExprKind::None),
        new(ExprKind::None),
    ];
    for a in rest {
        let place = match a.name.as_deref()? {
            "indent" => 1,
            "sort_keys" => 2,
            "ensure_ascii" => 3,
            "separators" => {
                let ExprKind::Tuple(parts) = &a.value.kind else { return None };
                let [comma, colon] = parts.as_slice() else { return None };
                all[4] = comma.clone();
                all[5] = colon.clone();
                continue;
            }
            _ => return None,
        };
        all[place] = a.value.clone();
    }
    Some(all.into_iter().map(|value| CallArg { name: None, span: value.span, value }).collect())
}

/// The lambda or operator that a name or call from the module `operator` stands for.
fn operator(e: &Expr, fresh: &mut dyn FnMut() -> NodeId) -> Option<ExprKind> {
    let span = e.span;
    let mut new = |kind| Expr { id: fresh(), kind, span };
    let (function, args) = match &e.kind {
        ExprKind::Name(n) => (n, None),
        ExprKind::Call { callee, args } => match &callee.kind {
            // The callee became a lambda already.
            ExprKind::Lambda { params, body } if params.iter().all(|p| p.name.starts_with(ARG)) => {
                let same = params.len() == args.len() && args.iter().all(|a| a.name.is_none());
                return same.then(|| put_args(body, args).kind);
            }
            ExprKind::Name(n) => (n, Some(args)),
            _ => return None,
        },
        _ => return None,
    };
    let function = function.strip_prefix("operator__")?;
    let var = |i: usize| ExprKind::Name(format!("{}{}", ARG, i));
    let mut boxed = |kind| Box::new(new(kind));
    let (count, body) = match (function, args) {
        ("itemgetter" | "attrgetter", Some(args)) if !args.is_empty() => {
            let mut parts = Vec::new();
            for a in args {
                let mut part = *boxed(var(0));
                if function == "itemgetter" {
                    part = *boxed(ExprKind::Index { value: Box::new(part), index: Box::new(a.value.clone()) });
                } else {
                    let ExprKind::Str(names) = &a.value.kind else { return None };
                    for name in names.split('.') {
                        part = *boxed(ExprKind::Attr { value: Box::new(part), name: name.to_string() });
                    }
                }
                parts.push(part);
            }
            (1, if parts.len() == 1 { parts.remove(0).kind } else { ExprKind::Tuple(parts) })
        }
        ("neg", None) => (1, ExprKind::Unary { op: UnaryOp::Neg, expr: boxed(var(0)) }),
        ("not_", None) => (1, ExprKind::Unary { op: UnaryOp::Not, expr: boxed(var(0)) }),
        ("truth", None) => {
            let not = ExprKind::Unary { op: UnaryOp::Not, expr: boxed(var(0)) };
            (1, ExprKind::Unary { op: UnaryOp::Not, expr: boxed(not) })
        }
        ("getitem", None) => (2, ExprKind::Index { value: boxed(var(0)), index: boxed(var(1)) }),
        ("contains", None) => {
            let ops = vec![(CmpOp::In, *boxed(var(0)))];
            (2, ExprKind::Compare { left: boxed(var(1)), ops })
        }
        (name, None) => {
            let compare = match name {
                "lt" => Some(CmpOp::Lt),
                "le" => Some(CmpOp::LtEq),
                "gt" => Some(CmpOp::Gt),
                "ge" => Some(CmpOp::GtEq),
                "eq" => Some(CmpOp::Eq),
                "ne" => Some(CmpOp::NotEq),
                _ => None,
            };
            if let Some(op) = compare {
                let ops = vec![(op, *boxed(var(1)))];
                (2, ExprKind::Compare { left: boxed(var(0)), ops })
            } else {
                let op = match name {
                    "add" | "concat" => BinOp::Add,
                    "sub" => BinOp::Sub,
                    "mul" => BinOp::Mul,
                    "truediv" => BinOp::Div,
                    "floordiv" => BinOp::FloorDiv,
                    "mod" => BinOp::Mod,
                    "pow" => BinOp::Pow,
                    "and_" => BinOp::BitAnd,
                    "or_" => BinOp::BitOr,
                    "xor" => BinOp::BitXor,
                    _ => return None,
                };
                (2, ExprKind::Binary { op, left: boxed(var(0)), right: boxed(var(1)) })
            }
        }
        _ => return None,
    };
    let body = boxed(body);
    let params = (0..count).map(|i| Param { id: fresh(), name: format!("{}{}", ARG, i), ann: None, default: None, span });
    Some(ExprKind::Lambda { params: params.collect(), body })
}

/// Starts the names of the parameters of lambdas made here.
pub const ARG: &str = "__rat_arg";

/// `body` with the arguments in place of the parameters. Each parameter is there once.
fn put_args(body: &Expr, args: &[CallArg]) -> Expr {
    fn put(e: &mut Expr, args: &[CallArg]) {
        if let ExprKind::Name(n) = &e.kind {
            if let Some(i) = n.strip_prefix(ARG).and_then(|i| i.parse::<usize>().ok()) {
                *e = args[i].value.clone();
                return;
            }
        }
        e.children_mut().into_iter().for_each(|c| put(c, args));
    }
    let mut body = body.clone();
    put(&mut body, args);
    body
}
