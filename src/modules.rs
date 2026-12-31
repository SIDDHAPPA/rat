use crate::check::bytes_methods::{SEND_DATA, SEND_FILES};
use crate::ast::*;
use crate::library_calls::Known;
use crate::check::builtins::{MATH_CONSTANTS, MATH_FUNCTIONS, OS_FUNCTIONS, SYS_FUNCTIONS};
use crate::constants;
use crate::diagnostics::{Diagnostic, SourceMap};
use crate::lexer::{lex, plain_lines, set_file};
use crate::{members, names};
use crate::parser::parse_with;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub fn load_project(
    main_src: &str,
    main_path: &str,
) -> Result<(Program, SourceMap), (Vec<Diagnostic>, SourceMap)> {
    load_project_as(main_src, main_path, "__main__")
}

/// Loads the program, whose main file has the given `__name__`.
pub fn load_project_as(
    main_src: &str,
    main_path: &str,
    main_name: &str,
) -> Result<(Program, SourceMap), (Vec<Diagnostic>, SourceMap)> {
    let mut map = SourceMap::default();
    let main_src = &*plain_lines(main_src);
    let main_file = map.add(main_path, main_src);
    let base_dir = Path::new(main_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let mut next_id = 0u32;
    let mut loaded: HashSet<String> = HashSet::new();
    let mut loading: HashSet<String> = HashSet::new();
    let mut merged_items: Vec<TopItem> = Vec::new();
    let mut diags: Vec<Diagnostic> = Vec::new();

    let mut main_tokens = match lex(main_src) {
        Ok(t) => t,
        Err(d) => return Err((vec![d.with_span_file(main_file)], map)),
    };
    set_file(&mut main_tokens, main_file);
    let main_prog = match parse_with(main_tokens, main_file, next_id) {
        Ok(p) => p,
        Err(d) => return Err((vec![d], map)),
    };
    next_id = main_prog.next_id;

    let mut main_aliases: HashMap<String, String> = HashMap::new(); // alias -> mod_prefix
    let mut main_from: HashMap<String, String> = HashMap::new(); // local_name -> mod_prefix__orig
    let mut kept_main_items: Vec<TopItem> = Vec::new();

    let (main_items, python_names) = python_imports(main_prog.items, &base_dir, &mut next_id, &mut diags);
    for item in split_package_imports(split_std_imports(main_items), &base_dir) {
        match item {
            TopItem::Import(imp) => match &imp {
                ImportStmt::Import {
                    module,
                    alias,
                    span,
                } => {
                    if module == TYPING {
                        main_aliases.insert(alias.clone().unwrap_or_else(|| module.clone()), module.clone());
                    }
                    if matches!(module.as_str(), "math" | "typing" | "os" | "sys") {
                        kept_main_items.push(TopItem::Import(imp));
                    } else {
                        let prefix = module.replace('.', "__");
                        let local = alias.clone().unwrap_or_else(|| module.clone());
                        main_aliases.insert(local, prefix);
                        load_module(
                            module,
                            *span,
                            &base_dir,
                            &mut map,
                            &mut next_id,
                            &mut loaded,
                            &mut loading,
                            &mut merged_items,
                            &mut diags,
                        );
                    }
                }
                ImportStmt::FromImport {
                    module,
                    names,
                    span,
                } => {
                    if matches!(module.as_str(), "math" | "typing" | "os" | "sys") {
                        kept_main_items.push(TopItem::Import(imp));
                    } else {
                        let prefix = module.replace('.', "__");
                        for (orig, alias) in names {
                            let local = alias.clone().unwrap_or_else(|| orig.clone());
                            main_from.insert(local, format!("{}__{}", prefix, orig));
                        }
                        load_module(
                            module,
                            *span,
                            &base_dir,
                            &mut map,
                            &mut next_id,
                            &mut loaded,
                            &mut loading,
                            &mut merged_items,
                            &mut diags,
                        );
                    }
                }
            },
            TopItem::CrateDep { mut spec, span, name } => {
                resolve_crate_spec_path(&mut spec, &base_dir);
                kept_main_items.push(TopItem::CrateDep { name, spec, span });
            }
            TopItem::RustUse { path, alias, span } => {
                kept_main_items.push(TopItem::RustUse { path, alias, span });
            }
            TopItem::ExternFunc(ef) => {
                kept_main_items.push(TopItem::ExternFunc(ef));
            }
            other => kept_main_items.push(other),
        }
    }

    if !diags.is_empty() {
        return Err((diags, map));
    }

    let is_class = |full: &str| {
        merged_items.iter().any(|i| match i {
            TopItem::Class(c) => c.name == full,
            TopItem::Enum(e) => e.name == full,
            _ => false,
        })
    };
    let separated = names::separate_imported(&mut kept_main_items, &mut main_from, &is_class)
        .and_then(|()| names::separate_imported(&mut kept_main_items, &mut main_aliases, &|_| false));
    if let Err(diags) = separated {
        return Err((diags, map));
    }
    main_aliases.extend(python_names.into_iter().map(|n| (n, PYTHON.to_string())));
    rewrite_items(
        &mut kept_main_items,
        &HashMap::new(),
        &main_from,
        &main_aliases,
    );
    merged_items.extend(kept_main_items);

    let mut program = Program { items: merged_items, next_id };
    if let Err(diags) = crate::argparse::prepare(&mut program).and_then(|()| crate::processes::prepare(&mut program)) {
        return Err((diags, map));
    }
    pick_variants(&mut program, main_name);
    mark_order_bounds(&mut program);
    drop_unused(&mut program, &map);
    if let Err(diags) = crate::bases::put_in_line(&mut program) {
        return Err((diags, map));
    }
    match members::resolve(&mut program) {
        Ok(()) => Ok((program, map)),
        Err(diags) => Err((diags, map)),
    }
}

/// Takes out what the program doesn't use of the bundled modules, so that it compiles faster.
fn drop_unused(program: &mut Program, map: &SourceMap) {
    let is_bundled = |span: &crate::diagnostics::Span| map.get(span.file).0.starts_with('<');
    let mut waiting: HashMap<String, TopItem> = HashMap::new();
    let mut order: Vec<Result<TopItem, String>> = Vec::new();
    for item in std::mem::take(&mut program.items) {
        let name = match &item {
            TopItem::Func(f) if is_bundled(&f.span) => f.name.clone(),
            TopItem::ExternFunc(f) if is_bundled(&f.span) => f.name.clone(),
            // The program may see an exception that it doesn't name.
            TopItem::Class(c) if is_bundled(&c.span) && c.base.is_none() => c.name.clone(),
            _ => {
                order.push(Ok(item));
                continue;
            }
        };
        waiting.insert(name.clone(), item);
        order.push(Err(name));
    }
    // A name counts wherever it stands in the code.
    let names_in = |item: &TopItem| -> Vec<String> {
        let text = format!("{:?}", item);
        let words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
        let is_json = |w: &str| w == crate::parser::JSON_DUMPS || w == crate::parser::JSON_LOADS;
        let words = words.filter(|w| w.contains("__"));
        let mut names: Vec<String> =
            words.map(|w| if is_json(w) { "json__dumps".to_string() } else { w.to_string() }).collect();
        // The checker chooses between them.
        if names.iter().any(|n| n == PROD) {
            names.push(PROD_FLOAT.to_string());
        }
        for name in WHOLE_STATISTICS.iter().filter(|n| names.iter().any(|m| m == *n)).map(|n| format!("{}_whole", n)).collect::<Vec<_>>() {
            names.push(name);
        }
        if names.iter().any(|n| n == crate::argparse::NAMESPACE) {
            names.push(crate::argparse::KNOWN.to_string());
        }
        if names.iter().any(|n| n == SEND_DATA) {
            names.push("json__dumps".to_string());
        }
        if names.iter().any(|n| n == SEND_FILES) {
            names.extend(["part", "name_of", "name_of_text"].map(|n| format!("requests__{}", n)));
        }
        names
    };
    let mut todo: Vec<String> = order.iter().flatten().flat_map(&names_in).collect();
    let mut used: HashMap<String, TopItem> = HashMap::new();
    while let Some(name) = todo.pop() {
        if let Some(item) = waiting.remove(&name) {
            todo.extend(names_in(&item));
            used.insert(name, item);
        }
    }
    program.items = order.into_iter().filter_map(|i| i.map_or_else(|name| used.remove(&name), Some)).collect();
}

trait DiagFileExt {
    fn with_span_file(self, file: u32) -> Self;
}

impl DiagFileExt for Diagnostic {
    fn with_span_file(mut self, file: u32) -> Self {
        self.span.file = file;
        self
    }
}

fn resolve_crate_spec_path(spec: &mut CrateSpec, dir: &Path) {
    if let CrateSpec::Path(p) = spec {
        let pb = Path::new(p.as_str());
        if pb.is_relative() {
            *p = dir.join(pb).to_string_lossy().to_string();
        }
    }
}

/// The modules of Python's standard library that are written in Rat. A file of the program with
/// the same name comes first.
fn bundled_module(name: &str) -> Option<&'static str> {
    Some(match name {
        MORE_MATH => include_str!("std/_math.rat"),
        MORE_OS if cfg!(windows) => {
            concat!(include_str!("std/_os.rat"), "\n\nsep = \"\\\\\"\nlinesep = \"\\r\\n\"\nname = \"nt\"\n")
        }
        MORE_OS => concat!(include_str!("std/_os.rat"), "\n\nsep = \"/\"\nlinesep = \"\\n\"\nname = \"posix\"\n"),
        MORE_SYS => include_str!("std/_sys.rat"),
        OS_PATH if cfg!(windows) => include_str!("std/_ospath_windows.rat"),
        OS_PATH => include_str!("std/_ospath.rat"),
        "argparse" => include_str!("std/argparse.rat"),
        "asyncio" => include_str!("std/asyncio.rat"),
        "base64" => include_str!("std/base64.rat"),
        "bisect" => include_str!("std/bisect.rat"),
        "collections" => include_str!("std/collections.rat"),
        "copy" => include_str!("std/copy.rat"),
        "csv" => include_str!("std/csv.rat"),
        "dataclasses" => include_str!("std/dataclasses.rat"),
        "datetime" => include_str!("std/datetime.rat"),
        "functools" => include_str!("std/functools.rat"),
        "glob" => include_str!("std/glob.rat"),
        "hashlib" => include_str!("std/hashlib.rat"),
        "heapq" => include_str!("std/heapq.rat"),
        "fractions" => include_str!("std/fractions.rat"),
        "queue" => include_str!("std/queue.rat"),
        "hmac" => include_str!("std/hmac.rat"),
        "itertools" => include_str!("std/itertools.rat"),
        "json" => include_str!("std/json.rat"),
        "logging" => include_str!("std/logging.rat"),
        "operator" => include_str!("std/operator.rat"),
        "pathlib" => include_str!("std/pathlib.rat"),
        "random" => include_str!("std/random.rat"),
        "re" => include_str!("std/re.rat"),
        "requests" => include_str!("std/requests.rat"),
        "sqlite3" => include_str!("std/sqlite3.rat"),
        "statistics" => include_str!("std/statistics.rat"),
        "string" => include_str!("std/string.rat"),
        "subprocess" => include_str!("std/subprocess.rat"),
        "textwrap" => include_str!("std/textwrap.rat"),
        "time" => include_str!("std/time.rat"),
        "web" => include_str!("std/web.rat"),
        _ => return None,
    })
}

fn module_to_path(base_dir: &Path, module: &str) -> PathBuf {
    let path = own_module_path(base_dir, module);
    match path.exists() {
        true => path,
        false => crate::packages::module_file(base_dir, module).ok().flatten().unwrap_or(path),
    }
}

/// The file of a module of the program itself.
fn own_module_path(base_dir: &Path, module: &str) -> PathBuf {
    let mut p = base_dir.to_path_buf();
    for seg in module.split('.') {
        p.push(seg);
    }
    p.set_extension("rat");
    p
}

/// The modules that a program can import, for messages.
/// Writes `functools__reduce` as `functools.reduce`, and `_os__getcwd` as `os.getcwd`.
pub fn show_module_names(text: &str) -> String {
    let mut out = text.to_string();
    let hidden = [(MORE_MATH, "math"), (MORE_OS, "os"), (MORE_SYS, "sys"), (OS_PATH, "os.path")];
    for name in ["permutations", "combinations", "combinations_with_replacement"] {
        out = out.replace(&format!("`itertools__{}_any`", name), &format!("`itertools.{}`", name));
    }
    for (module, shown) in hidden.into_iter().chain(BUNDLED.into_iter().map(|m| (m, m))) {
        for joint in ["__", "."] {
            let name = format!("`{}{}", module, joint);
            if (joint == "__" || module != shown) && out.contains(&name) {
                out = out.replace(&name, &format!("`{}.", shown));
            }
        }
    }
    out
}

const BUNDLED: [&str; 38] = [
    "argparse", "asyncio", "bisect", "collections", "copy", "csv", "dataclasses", "datetime", "enum", "fractions", "functools", "glob", "heapq",
    "itertools", "json", "logging", "math", "operator", "os", "pathlib", "queue", "random", "re", "statistics", "string", "sys", "textwrap",
    "time", "typing", "abc", "web", "requests", "base64", "hashlib", "hmac", "sqlite3", "subprocess", "numpy",
];

/// Names that programs often use without their import, for messages. Words that a program may well
/// use for something of its own, such as `add` or `search`, are left out.
const IMPORTED_NAMES: [(&str, &str); 15] = [
    ("bisect", "bisect_left bisect_right insort insort_left insort_right"),
    ("collections", "deque defaultdict Counter"),
    ("copy", "copy deepcopy"),
    ("csv", "DictReader DictWriter"),
    ("dataclasses", "asdict astuple"),
    ("datetime", "datetime date timedelta"),
    ("functools", "reduce partial"),
    ("heapq", "heappush heappop heapify heappushpop heapreplace nsmallest nlargest"),
    ("itertools", "accumulate chain combinations cycle islice pairwise permutations takewhile dropwhile"),
    ("math", "sqrt ceil floor log log2 log10 exp sin cos tan gcd factorial isqrt pi inf"),
    ("pathlib", "Path"),
    ("random", "randint randrange shuffle uniform"),
    ("statistics", "mean median stdev variance"),
    ("time", "time sleep perf_counter monotonic"),
    ("web", "serve send_file"),
];

/// The import that is probably missing if `name` isn't known. `is_value` says that it isn't called
/// and isn't a type, so it can be a module.
pub fn missing_import(name: &str, is_value: bool) -> Option<String> {
    let from = IMPORTED_NAMES.iter().find(|(_, names)| names.split(' ').any(|n| n == name));
    let from = from.map(|(module, _)| format!("`from {} import {}`", module, name));
    let whole = (is_value && BUNDLED.contains(&name)).then(|| format!("`import {}`", name));
    let import = match (whole, from) {
        (Some(whole), Some(from)) => format!("{} or {}", whole, from),
        (whole, from) => whole.or(from)?,
    };
    Some(format!("it has to be imported: write {} at the top of the file", import))
}

/// What to do about a part of Python's `requests` that Rat's module lacks.
pub fn requests_help(name: &str) -> Option<&'static str> {
    Some(match name {
        "Session" | "session" => "call `requests.get` and the others directly: they keep connections open by themselves",
        "raw" => "`content` has the bytes of the answer",
        "verify" | "cert" => "Rat always checks certificates, against a list that comes with the module",
        "stream" | "iter_lines" => "the whole answer is read at once; use `content`, `text` or `iter_content`",
        "proxies" => "set the environment variable HTTPS_PROXY or HTTP_PROXY",
        _ => return None,
    })
}

/// The bundled module with the functions of `math` that aren't built in.
const MORE_MATH: &str = "_math";
/// `math.prod` for ints and for floats.
pub const PROD: &str = "_math__prod";
pub const PROD_FLOAT: &str = "_math__prod_float";
/// Functions of `statistics` with another one for ints, called `..._whole`.
pub const WHOLE_STATISTICS: [&str; 4] =
    ["statistics__mean", "statistics__median", "statistics__variance", "statistics__pvariance"];
/// The same for `os`, and the module `os.path`.
const MORE_OS: &str = "_os";
const OS_PATH: &str = "_ospath";
const MORE_SYS: &str = "_sys";

fn is_builtin_sys(name: &str) -> bool {
    name == "argv" || SYS_FUNCTIONS.contains(&name)
}

/// Is `name` the full name of something in a bundled module?
/// Is it a module that comes with Rat?
pub fn is_rat_module(name: &str) -> bool {
    BUNDLED.contains(&name) || matches!(name, "math" | "typing" | "os" | "sys")
}

pub fn is_bundled_name(name: &str) -> bool {
    name.split_once("__").is_some_and(|(module, _)| bundled_module(module).is_some())
}

fn is_builtin_math(name: &str) -> bool {
    MATH_FUNCTIONS.contains(&name) || MATH_CONSTANTS.contains(&name)
}

const TYPING: &str = "typing";
/// Python has the types of `typing` in this module too.
const COLLECTIONS_ABC: &str = "collections.abc";

fn is_abc(item: &TopItem) -> bool {
    let TopItem::Import(ImportStmt::Import { module, .. } | ImportStmt::FromImport { module, .. }) = item else { return false };
    module == COLLECTIONS_ABC
}

/// Adds imports of `MORE_MATH`, `MORE_OS` and `OS_PATH` to each import of `math` and `os`.
fn split_std_imports(items: Vec<TopItem>) -> Vec<TopItem> {
    let mut out = Vec::new();
    for item in items {
        match item {
            TopItem::Import(ImportStmt::Import { alias, span, .. }) if is_abc(&item) => {
                let alias = alias.clone().or(Some(COLLECTIONS_ABC.to_string()));
                out.push(TopItem::Import(ImportStmt::Import { module: TYPING.to_string(), alias, span }));
            }
            TopItem::Import(ImportStmt::FromImport { names, span, .. }) if is_abc(&item) => {
                out.push(TopItem::Import(ImportStmt::FromImport { module: TYPING.to_string(), names, span }));
            }
            TopItem::Import(ImportStmt::Import { module, alias, span }) if module == "math" => {
                let local = Some(alias.clone().unwrap_or_else(|| module.clone()));
                let more = ImportStmt::Import { module: MORE_MATH.to_string(), alias: local, span };
                out.push(TopItem::Import(ImportStmt::Import { module, alias, span }));
                out.push(TopItem::Import(more));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) if module == "math" => {
                let (names, more): (Vec<_>, Vec<_>) = names.into_iter().partition(|(n, _)| is_builtin_math(n));
                if !more.is_empty() {
                    let module = MORE_MATH.to_string();
                    out.push(TopItem::Import(ImportStmt::FromImport { module, names: more, span }));
                }
                if !names.is_empty() {
                    out.push(TopItem::Import(ImportStmt::FromImport { module, names, span }));
                }
            }
            TopItem::Import(ImportStmt::Import { module, alias, span }) if module == "sys" => {
                let local = Some(alias.clone().unwrap_or_else(|| module.clone()));
                out.push(TopItem::Import(ImportStmt::Import { module: MORE_SYS.to_string(), alias: local, span }));
                out.push(TopItem::Import(ImportStmt::Import { module, alias, span }));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) if module == "sys" => {
                let (names, more): (Vec<_>, Vec<_>) = names.into_iter().partition(|(n, _)| is_builtin_sys(n));
                for (module, names) in [(MORE_SYS, more), ("sys", names)] {
                    if !names.is_empty() {
                        out.push(TopItem::Import(ImportStmt::FromImport { module: module.to_string(), names, span }));
                    }
                }
            }
            TopItem::Import(ImportStmt::Import { module, alias, span })
                if module == "os" || module == "os.path" && alias.is_none() =>
            {
                let local = alias.clone().unwrap_or_else(|| "os".to_string());
                for (part, name) in [(MORE_OS, local.clone()), (OS_PATH, format!("{}.path", local))] {
                    out.push(TopItem::Import(ImportStmt::Import { module: part.to_string(), alias: Some(name), span }));
                }
                out.push(TopItem::Import(ImportStmt::Import { module: "os".to_string(), alias, span }));
            }
            TopItem::Import(ImportStmt::Import { module, alias, span }) if module == "os.path" => {
                out.push(TopItem::Import(ImportStmt::Import { module: OS_PATH.to_string(), alias, span }));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) if module == "os.path" => {
                out.push(TopItem::Import(ImportStmt::FromImport { module: OS_PATH.to_string(), names, span }));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) if module == "os" => {
                let (path, names): (Vec<_>, Vec<_>) = names.into_iter().partition(|(n, _)| n == "path");
                for (name, alias) in path {
                    let alias = Some(alias.unwrap_or(name));
                    out.push(TopItem::Import(ImportStmt::Import { module: OS_PATH.to_string(), alias, span }));
                }
                let (names, more): (Vec<_>, Vec<_>) = names.into_iter().partition(|(n, _)| OS_FUNCTIONS.contains(&n.as_str()));
                for (module, names) in [(MORE_OS, more), ("os", names)] {
                    if !names.is_empty() {
                        out.push(TopItem::Import(ImportStmt::FromImport { module: module.to_string(), names, span }));
                    }
                }
            }
            // Its exceptions are in `requests` too.
            TopItem::Import(ImportStmt::Import { module, alias, span })
                if module == "requests" || module == "requests.exceptions" && alias.is_none() =>
            {
                let local = alias.clone().unwrap_or_else(|| "requests".to_string());
                let module = "requests".to_string();
                for alias in [local.clone(), format!("{}.exceptions", local)] {
                    out.push(TopItem::Import(ImportStmt::Import { module: module.clone(), alias: Some(alias), span }));
                }
            }
            TopItem::Import(ImportStmt::Import { module, alias, span }) if module == "requests.exceptions" => {
                out.push(TopItem::Import(ImportStmt::Import { module: "requests".to_string(), alias, span }));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) if module == "requests.exceptions" => {
                out.push(TopItem::Import(ImportStmt::FromImport { module: "requests".to_string(), names, span }));
            }
            item => out.push(item),
        }
    }
    out
}

/// The bundled function for a call that Python's function of that name handles too, but with
/// another type: `combinations(xs, 2)` gives pairs. Changes `args` to fit.
fn pick_variant(name: &str, args: &mut Vec<CallArg>, fresh: &mut dyn FnMut() -> NodeId) -> Option<String> {
    let by_size = |args: &mut Vec<CallArg>| match args.as_slice() {
        [_, CallArg { value: Expr { kind: ExprKind::Int(n @ (2 | 3)), .. }, .. }] => {
            let n = *n;
            args.pop();
            Some(format!("{}{}", name, n))
        }
        _ => Some(format!("{}_any", name)),
    };
    let is_plain = args.iter().all(|a| a.name.is_none());
    let is_star = |a: &CallArg| match &a.value.kind {
        ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(n) if n == crate::parser::STAR),
        _ => false,
    };
    let has_star = args.iter().any(is_star);
    match name {
        "itertools__combinations" | "itertools__permutations" | "itertools__combinations_with_replacement" => by_size(args),
        "itertools__product" => match args.as_mut_slice() {
            [_, CallArg { name: Some(n), value: Expr { kind: ExprKind::Int(times @ (2 | 3)), .. }, .. }] if n == "repeat" && !has_star => {
                let variant = if *times == 2 { "itertools__product_twice" } else { "itertools__product_thrice" };
                args.pop();
                Some(variant.to_string())
            }
            [_, _] | [_, _, _] if is_plain && !has_star => {
                Some(format!("{}{}", name, args.len()))
            }
            // `product(*lists)`
            [first] | [first, CallArg { name: Some(_), .. }] if is_star(first) => {
                if let ExprKind::Call { args: inner, .. } = &mut first.value.kind {
                    first.value = inner.remove(0).value;
                }
                Some("itertools__product_any".to_string())
            }
            _ if has_star => None,
            _ => {
                let repeat = args.iter().position(|a| a.name.as_deref() == Some("repeat")).map(|i| args.remove(i));
                let span = args.first()?.span;
                let lists = std::mem::take(args).into_iter().map(|a| {
                    let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name("list".to_string()), span });
                    Expr { id: fresh(), kind: ExprKind::Call { callee, args: vec![a] }, span }
                });
                let lists = ExprKind::List(lists.collect());
                args.push(CallArg { name: None, value: Expr { id: fresh(), kind: lists, span }, span });
                args.extend(repeat);
                Some("itertools__product_any".to_string())
            }
        },
        "collections__defaultdict" => {
            let [first, rest @ ..] = args.as_slice() else { return None };
            let ExprKind::Name(ty) = &first.value.kind else { return None };
            let (ty, span) = (ty.clone(), first.span);
            let made = match ty.as_str() {
                "int" => ExprKind::Int(0),
                "float" => ExprKind::Float(0.0),
                "bool" => ExprKind::Bool(false),
                "str" => ExprKind::Str(String::new()),
                "list" => ExprKind::List(Vec::new()),
                "dict" => ExprKind::Dict(Vec::new()),
                "set" => {
                    let callee = Box::new(Expr { id: fresh(), kind: ExprKind::Name(ty.clone()), span });
                    ExprKind::Call { callee, args: Vec::new() }
                }
                _ => return None,
            };
            let mut arg = |kind| CallArg { name: None, value: Expr { id: fresh(), kind, span }, span };
            let shown = arg(ExprKind::Str(format!("<class '{}'>", ty)));
            let body = Box::new(arg(made).value);
            let mut new = vec![arg(ExprKind::Lambda { params: Vec::new(), body }), shown];
            new.extend(rest.iter().cloned());
            *args = new;
            None
        }
        // A `dict` keeps its order.
        "collections__OrderedDict" => Some("dict".to_string()),
        "itertools__repeat" if args.len() == 1 => Some("itertools__repeat_forever".to_string()),
        "itertools__islice" if args.len() == 2 => Some("itertools__islice_to".to_string()),
        "itertools__accumulate" if args.len() == 2 => Some("itertools__accumulate_with".to_string()),
        "itertools__chain__from_iterable" => Some("itertools__chain_from_iterable".to_string()),
        "functools__reduce" if args.len() == 3 => Some("functools__reduce_from".to_string()),
        _ => None,
    }
}

/// Stands in front of the name of a protocol that only asks for comparisons.
pub const ORDER: &str = "__rat_order ";

/// Marks the `Comparable` of `[T: Comparable]` if that protocol only asks for comparisons, which
/// numbers and texts have too.
fn mark_order_bounds(program: &mut Program) {
    let order = ["__lt__", "__gt__", "__le__", "__ge__", "__eq__"];
    let is_order = |c: &ClassDef| {
        let is_protocol = c.base.as_ref().is_some_and(|(b, _)| b == "Protocol");
        is_protocol && c.fields.is_empty() && !c.methods.is_empty() && c.methods.iter().all(|m| order.contains(&m.name.as_str()))
    };
    let names: HashSet<String> = program.items.iter().filter_map(|item| match item {
        TopItem::Class(c) if is_order(c) => Some(c.name.clone()),
        _ => None,
    }).collect();
    fn calls_order(e: &Expr, order: &[&str]) -> bool {
        matches!(&e.kind, ExprKind::Attr { name, .. } if order.contains(&name.as_str())) || e.children().into_iter().any(|c| calls_order(c, order))
    }
    fn uses_order(stmts: &[Stmt], order: &[&str]) -> bool {
        stmts.iter().any(|s| {
            s.own_exprs().into_iter().any(|e| calls_order(e, order)) || s.blocks().into_iter().any(|b| uses_order(b, order))
        })
    }
    // `a.__lt__(b)` needs the protocol itself.
    let is_used = program.items.iter().any(|item| match item {
        TopItem::Func(f) => uses_order(&f.body, &order),
        TopItem::Class(c) => c.methods.iter().any(|m| uses_order(&m.body, &order)),
        _ => false,
    });
    if is_used {
        return;
    }
    let mark = |params: &mut Vec<TypeParam>| {
        for (bound, _) in params.iter_mut().filter_map(|p| p.bound.as_mut()) {
            if names.contains(bound) {
                *bound = format!("{}{}", ORDER, bound);
            }
        }
    };
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => mark(&mut f.type_params),
            TopItem::Class(c) => {
                mark(&mut c.type_params);
                c.methods.iter_mut().for_each(|m| mark(&mut m.type_params));
            }
            _ => {}
        }
    }
}

fn pick_variants(program: &mut Program, main_name: &str) {
    fn in_expr(e: &mut Expr, known: &Known, fresh: &mut dyn FnMut() -> NodeId) {
        e.children_mut().into_iter().for_each(|c| in_expr(c, known, fresh));
        crate::library_calls::rewrite(e, known, fresh);
        if let ExprKind::Call { callee, args } = &mut e.kind {
            let name = match &callee.kind {
                ExprKind::Name(n) => n.clone(),
                ExprKind::Attr { value, name } => match &value.kind {
                    ExprKind::Name(n) if n == "itertools__chain" => format!("{}__{}", n, name),
                    _ => return,
                },
                _ => return,
            };
            if let Some(variant) = pick_variant(&name, args, fresh) {
                callee.kind = ExprKind::Name(variant);
            }
        }
    }
    fn in_block(stmts: &mut [Stmt], known: &Known, fresh: &mut dyn FnMut() -> NodeId) {
        for s in stmts {
            s.own_exprs_mut().into_iter().for_each(|e| in_expr(e, known, fresh));
            // `d: dict[str, int] = defaultdict(int)` has the type of what it holds.
            if let StmtKind::Assign { ann: Some(TypeAnn { kind: TypeAnnKind::Generic(n, args), .. }), value, .. } = &mut s.kind {
                let made = match &value.kind {
                    ExprKind::Call { callee, .. } => match &callee.kind {
                        ExprKind::Name(f) => f.as_str(),
                        _ => "",
                    },
                    _ => "",
                };
                if matches!(n.as_str(), "dict" | "Dict") && args.len() == 2 {
                    match made {
                        "collections__defaultdict" => *n = made.to_string(),
                        "collections__Counter" => {
                            *n = made.to_string();
                            args.pop();
                        }
                        _ => {}
                    }
                }
            }
            s.blocks_mut().into_iter().for_each(|b| in_block(b, known, fresh));
        }
    }
    fn in_fn(f: &mut FnDef, known: &Known, fresh: &mut dyn FnMut() -> NodeId) {
        f.params.iter_mut().filter_map(|p| p.default.as_mut()).for_each(|d| in_expr(d, known, fresh));
        known.enter(f);
        in_block(&mut f.body, known, fresh);
        known.leave();
    }
    let known = Known::new(program, main_name);
    let mut next_id = program.next_id;
    let mut fresh = || {
        next_id += 1;
        NodeId(next_id - 1)
    };
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => in_fn(f, &known, &mut fresh),
            TopItem::Class(ClassDef { methods, fields, .. }) => {
                fields.iter_mut().filter_map(|f| f.default.as_mut()).for_each(|d| in_expr(d, &known, &mut fresh));
                methods.iter_mut().for_each(|m| in_fn(m, &known, &mut fresh));
            }
            TopItem::Enum(EnumDef { methods, .. }) => methods.iter_mut().for_each(|m| in_fn(m, &known, &mut fresh)),
            TopItem::Stmt(s) => in_block(std::slice::from_mut(s), &known, &mut fresh),
            _ => {}
        }
    }
    program.next_id = next_id;
}

/// Turns `from pkg import util` into `import pkg.util as util` if `pkg` is a folder.
fn split_package_imports(items: Vec<TopItem>, base_dir: &Path) -> Vec<TopItem> {
    let mut out = Vec::new();
    for item in items {
        let TopItem::Import(ImportStmt::FromImport { module, names, span }) = item else {
            out.push(item);
            continue;
        };
        let is_std = matches!(module.as_str(), "math" | "typing" | "os" | "sys");
        let is_folder = !is_std && !own_module_path(base_dir, &module).exists();
        let (files, names): (Vec<_>, Vec<_>) = names.into_iter().partition(|(name, _)| {
            is_folder && module_to_path(base_dir, &format!("{}.{}", module, name)).exists()
        });
        let has_files = !files.is_empty();
        for (name, alias) in files {
            out.push(TopItem::Import(ImportStmt::Import {
                module: format!("{}.{}", module, name),
                alias: Some(alias.unwrap_or(name)),
                span,
            }));
        }
        if !names.is_empty() || !has_files {
            out.push(TopItem::Import(ImportStmt::FromImport { module, names, span }));
        }
    }
    out
}

/// The module of arrays. Its functions are in `src/numpy`.
pub const NUMPY: &str = "numpy";

/// The mark of names that stand for Python modules or what is in them.
const PYTHON: &str = "<python>";

/// Makes `import numpy as np` of a package that `rat.toml` names under `[python]` a variable:
/// `np: Any = ...`. Gives their names too.
fn python_imports(items: Vec<TopItem>, base_dir: &Path, next_id: &mut u32, diags: &mut Vec<Diagnostic>) -> (Vec<TopItem>, HashSet<String>) {
    let mut names = HashSet::new();
    if !items.iter().any(|i| matches!(i, TopItem::Import(_))) {
        return (items, names);
    }
    let python = crate::packages::python(base_dir);
    let in_python = |name: &str| python.as_ref().is_some_and(|python| python.packages.iter().any(|p| p == name));
    let (program, folder) = python.as_ref().map(|p| (p.program.clone(), p.folder.clone())).unwrap_or_default();
    let mut out = Vec::new();
    for item in items {
        let (module, found, span) = match &item {
            TopItem::Import(ImportStmt::Import { module, alias: Some(alias), span }) => (module, vec![(alias.clone(), ".".to_string())], *span),
            TopItem::Import(ImportStmt::Import { module, alias: None, span }) => {
                let first = module.split('.').next().unwrap_or(module).to_string();
                (module, vec![(first, String::new())], *span)
            }
            TopItem::Import(ImportStmt::FromImport { module, names, span }) => {
                (module, names.iter().map(|(n, alias)| (alias.clone().unwrap_or_else(|| n.clone()), n.clone())).collect(), *span)
            }
            _ => {
                out.push(item);
                continue;
            }
        };
        let package = module.split('.').next().unwrap_or(module);
        // Rat has its own `numpy`, for programs that don't ask for the one of Python.
        let is_own = package == NUMPY && !in_python(package) && !module_to_path(base_dir, package).exists();
        if !is_own && !in_python(package) {
            out.push(item);
            continue;
        }
        if is_own && python.is_some() {
            let d = Diagnostic::new("a program with Python packages needs the `numpy` of Python, too", span);
            diags.push(d.with_help("run `rat add --python numpy`"));
        }
        let (program, folder) = if is_own { Default::default() } else { (program.clone(), folder.clone()) };
        for (local, what) in found {
            if local == "LinAlgError" && what == local {
                // An exception class that Rat has itself.
                continue;
            }
            let mut new = |kind: ExprKind| {
                *next_id += 1;
                Expr { id: NodeId(*next_id - 1), kind, span }
            };
            let args = [module, &what, &program, &folder];
            let args = args.map(|a| CallArg { name: None, value: new(ExprKind::Str(a.clone())), span }).to_vec();
            let callee = Box::new(new(ExprKind::Name(crate::parser::PYTHON_IMPORT.to_string())));
            let value = new(ExprKind::Call { callee, args });
            let target = new(ExprKind::Name(local.clone()));
            let id = target.id;
            let ann = Some(TypeAnn { kind: TypeAnnKind::Named("Any".to_string()), span });
            *next_id += 1;
            out.push(TopItem::Stmt(Stmt { id: NodeId(id.0 + 1), kind: StmtKind::Assign { target, ann, value }, span }));
            names.insert(local);
        }
    }
    (out, names)
}

/// Splits `util.f`, or `pkg.util.f` after `import pkg.util`, into the module's prefix and `f`.
fn split_module<'n>(
    name: &'n str,
    aliases: &HashMap<String, String>,
) -> Option<(String, &'n str)> {
    name.rmatch_indices('.')
        .find_map(|(i, _)| Some((aliases.get(&name[..i])?.clone(), &name[i + 1..])))
        .filter(|(prefix, _)| prefix != PYTHON)
        .filter(|(prefix, rest)| prefix != MORE_MATH || !is_builtin_math(rest))
        .filter(|(prefix, rest)| prefix != MORE_SYS || !is_builtin_sys(rest))
        .filter(|(prefix, rest)| prefix != MORE_OS || !OS_FUNCTIONS.contains(rest))
}

#[allow(clippy::too_many_arguments)]
fn load_module(
    module: &str,
    imp_span: crate::diagnostics::Span,
    base_dir: &Path,
    map: &mut SourceMap,
    next_id: &mut u32,
    loaded: &mut HashSet<String>,
    loading: &mut HashSet<String>,
    merged_items: &mut Vec<TopItem>,
    diags: &mut Vec<Diagnostic>,
) {
    if loaded.contains(module) {
        return;
    }
    if loading.contains(module) {
        diags.push(Diagnostic::new(
            format!("circular import involving `{}`", module),
            imp_span,
        ));
        return;
    }
    let mut path = module_to_path(base_dir, module);
    let bundled = if path.exists() { None } else { bundled_module(module) };
    if bundled.is_none() && !path.exists() {
        // It is in `rat.toml`, but can't be used now.
        if let Err(message) = crate::packages::module_file(base_dir, module) {
            diags.push(Diagnostic::new(message, imp_span));
            return;
        }
    }
    if bundled.is_some() {
        path = PathBuf::from(format!("<{}>", module));
    }
    let src = match bundled.map_or_else(|| fs::read_to_string(&path), |src| Ok(src.to_string())) {
        Ok(s) => plain_lines(&s).into_owned(),
        Err(_) => {
            diags.push(Diagnostic::new(
                format!(
                    "module `{}` not found (looked for `{}`)",
                    module,
                    path.display()
                ),
                imp_span,
            )
            .with_help(format!(
                "{}Rat has these modules: {}. To use one of an installed Python, run `rat add --python {}`",
                if module.starts_with("urllib") || module.starts_with("http") { "Rat has `requests` for this. " } else { "" },
                BUNDLED.join(", "),
                module.split('.').next().unwrap_or(module)
            )));
            return;
        }
    };

    loading.insert(module.to_string());
    let file_id = map.add(path.display().to_string(), &src);
    let mut tokens = match lex(&src) {
        Ok(t) => t,
        Err(d) => {
            diags.push(d.with_span_file(file_id));
            loading.remove(module);
            return;
        }
    };
    set_file(&mut tokens, file_id);
    let prog = match parse_with(tokens, file_id, *next_id) {
        Ok(p) => p,
        Err(d) => {
            diags.push(d);
            loading.remove(module);
            return;
        }
    };
    *next_id = prog.next_id;

    let prefix = module.replace('.', "__");
    let mut mod_aliases: HashMap<String, String> = HashMap::new();
    let mut mod_from: HashMap<String, String> = HashMap::new();
    let mut own_items: Vec<TopItem> = Vec::new();
    let mut own_names: HashMap<String, String> = HashMap::new();

    let (items, python_names) = match bundled {
        Some(_) => (prog.items, HashSet::new()),
        None => python_imports(prog.items, base_dir, next_id, diags),
    };
    let items = if matches!(module, MORE_MATH | MORE_OS | MORE_SYS | OS_PATH) { items } else { split_std_imports(items) };
    for item in split_package_imports(items, base_dir) {
        match item {
            TopItem::Import(imp) => match &imp {
                ImportStmt::Import {
                    module: sub,
                    alias,
                    span,
                } => {
                    if sub == TYPING {
                        mod_aliases.insert(alias.clone().unwrap_or_else(|| sub.clone()), sub.clone());
                    }
                    if matches!(sub.as_str(), "math" | "typing" | "os" | "sys") {
                        own_items.push(TopItem::Import(imp));
                    } else {
                        let sprefix = sub.replace('.', "__");
                        let local = alias.clone().unwrap_or_else(|| sub.clone());
                        mod_aliases.insert(local, sprefix);
                        load_module(
                            sub,
                            *span,
                            base_dir,
                            map,
                            next_id,
                            loaded,
                            loading,
                            merged_items,
                            diags,
                        );
                    }
                }
                ImportStmt::FromImport {
                    module: sub,
                    names,
                    span,
                } => {
                    if matches!(sub.as_str(), "math" | "typing" | "os" | "sys") {
                        own_items.push(TopItem::Import(imp));
                    } else {
                        let sprefix = sub.replace('.', "__");
                        for (orig, alias) in names {
                            let local = alias.clone().unwrap_or_else(|| orig.clone());
                            mod_from.insert(local, format!("{}__{}", sprefix, orig));
                        }
                        load_module(
                            sub,
                            *span,
                            base_dir,
                            map,
                            next_id,
                            loaded,
                            loading,
                            merged_items,
                            diags,
                        );
                    }
                }
            },
            TopItem::Func(f) => {
                own_names.insert(f.name.clone(), format!("{}__{}", prefix, f.name));
                own_items.push(TopItem::Func(f));
            }
            TopItem::ExternFunc(mut ef) => {
                if ef.rust_target.is_none() {
                    ef.rust_target = Some(ef.name.clone());
                }
                own_names.insert(ef.name.clone(), format!("{}__{}", prefix, ef.name));
                own_items.push(TopItem::ExternFunc(ef));
            }
            TopItem::CrateDep {
                name,
                mut spec,
                span,
            } => {
                let mod_dir = path.parent().unwrap_or(base_dir);
                resolve_crate_spec_path(&mut spec, mod_dir);
                merged_items.push(TopItem::CrateDep { name, spec, span });
            }
            TopItem::RustUse { path, alias, span } => {
                merged_items.push(TopItem::RustUse { path, alias, span });
            }
            TopItem::Class(c) => {
                own_names.insert(c.name.clone(), format!("{}__{}", prefix, c.name));
                own_items.push(TopItem::Class(c));
            }
            TopItem::Enum(e) => {
                own_names.insert(e.name.clone(), format!("{}__{}", prefix, e.name));
                own_items.push(TopItem::Enum(e));
            }
            // An imported file isn't the main program.
            TopItem::Stmt(Stmt { kind: StmtKind::If { branches, else_body: None }, .. })
                if branches.len() == 1 && is_name_main_guard(&branches[0].0) => {}
            // `constants::check_modules` reports anything but constants.
            TopItem::Stmt(s) => {
                constants::assigned_names(&s, &mut |n| {
                    own_names.insert(n.to_string(), format!("{}__{}", prefix, n));
                });
                own_items.push(TopItem::Stmt(s));
            }
        }
    }

    // A variable that only functions set, after `global x`.
    let methods = own_items.iter().flat_map(|i| match i {
        TopItem::Func(f) => std::slice::from_ref(f),
        TopItem::Class(c) => &c.methods,
        TopItem::Enum(e) => &e.methods,
        _ => &[],
    });
    for (n, _) in methods.flat_map(|f| global_names(&f.body)) {
        own_names.entry(n.clone()).or_insert_with(|| format!("{}__{}", prefix, n));
    }

    own_names.insert("__name__".to_string(), format!("{}____name__", prefix));

    // Rename top-level definitions and internal references inside the module.
    for item in &mut own_items {
        match item {
            TopItem::Func(f) => {
                if let Some(mangled) = own_names.get(&f.name) {
                    f.name = mangled.clone();
                }
            }
            TopItem::ExternFunc(ef) => {
                if let Some(mangled) = own_names.get(&ef.name) {
                    ef.name = mangled.clone();
                }
            }
            TopItem::Class(c) => {
                if let Some(mangled) = own_names.get(&c.name) {
                    c.name = mangled.clone();
                }
            }
            TopItem::Enum(e) => {
                if let Some(mangled) = own_names.get(&e.name) {
                    e.name = mangled.clone();
                }
            }
            TopItem::Stmt(Stmt { kind: StmtKind::Assign { target, .. }, .. }) => {
                if let ExprKind::Name(n) = &mut target.kind {
                    if let Some(mangled) = own_names.get(n) {
                        *n = mangled.clone();
                    }
                }
            }
            TopItem::Stmt(Stmt { kind: StmtKind::Declare(n, ..), .. }) => {
                if let Some(mangled) = own_names.get(n) {
                    *n = mangled.clone();
                }
            }
            _ => {}
        }
    }
    mod_aliases.extend(python_names.into_iter().map(|n| (n, PYTHON.to_string())));
    rewrite_items(&mut own_items, &own_names, &mod_from, &mod_aliases);
    merged_items.extend(own_items);

    loading.remove(module);
    loaded.insert(module.to_string());
}

fn rewrite_type_name(
    name: &str,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) -> String {
    if aliases.get(name.split('.').next().unwrap_or(name)).is_some_and(|m| m == PYTHON) {
        return "Any".to_string();
    }
    if let Some((prefix, rest)) = split_module(name, aliases) {
        return match prefix == TYPING {
            // These names are built in.
            true => rest.to_string(),
            false => format!("{}__{}", prefix, rest.replace('.', "__")),
        };
    }
    if let Some(m) = from.get(name) {
        return if m == "collections__OrderedDict" { "dict".to_string() } else { m.clone() };
    }
    if let Some(m) = own.get(name) {
        return m.clone();
    }
    name.to_string()
}

fn rewrite_type_ann(
    ann: &mut TypeAnn,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut ann.kind {
        TypeAnnKind::Named(n) => {
            *n = rewrite_type_name(n, own, from, aliases);
        }
        TypeAnnKind::Generic(n, args) => {
            *n = rewrite_type_name(n, own, from, aliases);
            for a in args {
                rewrite_type_ann(a, own, from, aliases);
            }
        }
        TypeAnnKind::Union(ms) | TypeAnnKind::ParamList(ms) => {
            for m in ms {
                rewrite_type_ann(m, own, from, aliases);
            }
        }
        TypeAnnKind::None => {}
    }
}

/// Gives `own` names to what they stand for, in types, patterns and code.
pub fn rewrite_items(
    items: &mut [TopItem],
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    for item in items {
        match item {
            TopItem::Func(f) => rewrite_fn(f, &HashSet::new(), own, from, aliases),
            TopItem::Class(c) => {
                let mut cls_tps = HashSet::new();
                for tp in &mut c.type_params {
                    cls_tps.insert(tp.name.clone());
                    if let Some((b, _)) = &mut tp.bound {
                        *b = rewrite_type_name(b, own, from, aliases);
                    }
                }
                for (bname, _) in c.base.iter_mut().chain(&mut c.more_bases) {
                    *bname = rewrite_type_name(bname, own, from, aliases);
                }
                for f in &mut c.fields {
                    rewrite_type_ann(&mut f.ann, own, from, aliases);
                    if let Some(d) = &mut f.default {
                        rewrite_expr(d, &HashSet::new(), own, from, aliases);
                    }
                }
                for m in &mut c.methods {
                    rewrite_fn(m, &cls_tps, own, from, aliases);
                }
            }
            TopItem::Enum(e) => {
                let mut enum_tps = HashSet::new();
                for tp in &mut e.type_params {
                    enum_tps.insert(tp.name.clone());
                    if let Some((b, _)) = &mut tp.bound {
                        *b = rewrite_type_name(b, own, from, aliases);
                    }
                }
                for v in &mut e.variants {
                    for (_, ann, _) in &mut v.fields {
                        rewrite_type_ann(ann, own, from, aliases);
                    }
                }
                for m in &mut e.methods {
                    rewrite_fn(m, &enum_tps, own, from, aliases);
                }
            }
            TopItem::Stmt(s) => rewrite_stmt(s, &HashSet::new(), own, from, aliases),
            TopItem::ExternFunc(ef) => {
                for p in &mut ef.params {
                    if let Some(a) = &mut p.ann {
                        rewrite_type_ann(a, own, from, aliases);
                    }
                }
                if let Some(r) = &mut ef.ret_ann {
                    rewrite_type_ann(r, own, from, aliases);
                }
            }
            TopItem::Import(_) | TopItem::CrateDep { .. } | TopItem::RustUse { .. } => {}
        }
    }
}

pub fn rewrite_fn(
    f: &mut FnDef,
    outer_tps: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    let _ = outer_tps;
    for tp in &mut f.type_params {
        if let Some((b, _)) = &mut tp.bound {
            *b = rewrite_type_name(b, own, from, aliases);
        }
    }
    let mut shadowed: HashSet<String> = HashSet::new();
    for p in &mut f.params {
        shadowed.insert(p.name.clone());
        if let Some(a) = &mut p.ann {
            rewrite_type_ann(a, own, from, aliases);
        }
        if let Some(d) = &mut p.default {
            rewrite_expr(d, &HashSet::new(), own, from, aliases);
        }
    }
    if let Some(r) = &mut f.ret_ann {
        rewrite_type_ann(r, own, from, aliases);
    }
    for s in &f.body {
        collect_assigned_names_stmt(s, &mut shadowed);
    }
    let globals = global_names(&f.body);
    for (n, _) in &globals {
        shadowed.remove(n);
    }
    let renamed: HashMap<String, String> = globals
        .iter()
        .filter_map(|(n, _)| Some((n.clone(), own.get(n)?.clone())))
        .collect();
    if !renamed.is_empty() {
        rename_vars(&mut f.body, &renamed);
    }
    let mut known = shadowed.clone();
    known.extend(renamed.into_values());
    known.extend(globals.into_iter().map(|(n, _)| n));
    for s in &f.body {
        crate::constants::assigned_names(s, &mut |n| {
            known.insert(n.to_string());
        });
    }
    for s in &mut f.body {
        rewrite_stmt(s, &shadowed, own, from, aliases);
    }
    // `module.x = 1` sets a variable of that module, not one of this function.
    let mut assigned = HashSet::new();
    for s in &f.body {
        crate::constants::assigned_names(s, &mut |n| {
            assigned.insert(n.to_string());
        });
    }
    let mut outside: Vec<String> = assigned.difference(&known).cloned().collect();
    if !outside.is_empty() {
        outside.sort();
        let names = outside.into_iter().map(|n| (n, f.span)).collect();
        // It makes no code, so nothing looks for its id.
        let id = NodeId(u32::MAX - 2);
        f.body.insert(0, Stmt { id, kind: StmtKind::Global(names), span: f.span });
    }
}

fn collect_assigned_names_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::Assign { target, .. } => collect_target_names(target, out),
        StmtKind::Declare(name, ..) => {
            out.insert(name.clone());
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (_, b) in branches {
                for st in b {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::While { body, .. } => {
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        StmtKind::For { target, body, .. } => {
            match target {
                ForTarget::Name(n, _, _) => {
                    out.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        out.insert(n.clone());
                    }
                }
            }
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
            for h in handlers {
                if let Some((n, _, _)) = &h.name {
                    out.insert(n.clone());
                }
                for st in &h.body {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    collect_assigned_names_stmt(st, out);
                }
            }
            if let Some(fb) = finally_body {
                for st in fb {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::Match { arms, .. } => {
            for arm in arms {
                collect_pattern_binds(&arm.pattern, out);
                for st in &arm.body {
                    collect_assigned_names_stmt(st, out);
                }
            }
        }
        StmtKind::With { var, body, .. } => {
            if let Some((n, _, _)) = var {
                out.insert(n.clone());
            }
            for st in body {
                collect_assigned_names_stmt(st, out);
            }
        }
        _ => {}
    }
}

fn collect_target_names(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for x in elts {
                collect_target_names(x, out);
            }
        }
        _ => {}
    }
}

fn rewrite_stmt(
    s: &mut Stmt,
    shadowed: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut s.kind {
        StmtKind::Assign { target, ann, value } => {
            if let Some(a) = ann {
                rewrite_type_ann(a, own, from, aliases);
            }
            rewrite_expr(value, shadowed, own, from, aliases);
            if !matches!(target.kind, ExprKind::Name(_) | ExprKind::Tuple(_)) {
                rewrite_expr(target, shadowed, own, from, aliases);
            }
        }
        StmtKind::Declare(_, ann, _) => rewrite_type_ann(ann, own, from, aliases),
        StmtKind::AugAssign { target, value, .. } => {
            rewrite_expr(target, shadowed, own, from, aliases);
            rewrite_expr(value, shadowed, own, from, aliases);
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => {
            rewrite_expr(e, shadowed, own, from, aliases);
        }
        StmtKind::Raise(e, cause) => {
            for e in e.iter_mut().chain(cause) {
                match &mut e.kind {
                    ExprKind::Name(n) => {
                        *n = rewrite_type_name(n, own, from, aliases);
                    }
                    ExprKind::Call { callee, args } => {
                        if let ExprKind::Name(n) = &mut callee.kind {
                            *n = rewrite_type_name(n, own, from, aliases);
                        } else {
                            rewrite_expr(callee, shadowed, own, from, aliases);
                        }
                        for a in args {
                            rewrite_expr(&mut a.value, shadowed, own, from, aliases);
                        }
                    }
                    _ => rewrite_expr(e, shadowed, own, from, aliases),
                }
            }
        }
        StmtKind::Assert { cond, msg } => {
            rewrite_expr(cond, shadowed, own, from, aliases);
            if let Some(m) = msg {
                rewrite_expr(m, shadowed, own, from, aliases);
            }
        }
        StmtKind::Delete(targets) => {
            for t in targets {
                rewrite_expr(t, shadowed, own, from, aliases);
            }
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (c, b) in branches {
                rewrite_expr(c, shadowed, own, from, aliases);
                for st in b {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
        }
        StmtKind::While { cond, body } => {
            rewrite_expr(cond, shadowed, own, from, aliases);
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
        }
        StmtKind::With {
            ctx_expr,
            var,
            body,
        } => {
            rewrite_expr(ctx_expr, shadowed, own, from, aliases);
            let mut inner = shadowed.clone();
            if let Some((n, _, _)) = var {
                inner.insert(n.clone());
            }
            for st in body {
                rewrite_stmt(st, &inner, own, from, aliases);
            }
        }
        StmtKind::Match { subject, arms } => {
            rewrite_expr(subject, shadowed, own, from, aliases);
            for arm in arms {
                rewrite_pattern(&mut arm.pattern, own, from, aliases);
                let mut arm_shadowed = shadowed.clone();
                collect_pattern_binds(&arm.pattern, &mut arm_shadowed);
                if let Some(g) = &mut arm.guard {
                    rewrite_expr(g, &arm_shadowed, own, from, aliases);
                }
                for st in &mut arm.body {
                    rewrite_stmt(st, &arm_shadowed, own, from, aliases);
                }
            }
        }
        StmtKind::For { iter, body, .. } => {
            rewrite_expr(iter, shadowed, own, from, aliases);
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            for st in body {
                rewrite_stmt(st, shadowed, own, from, aliases);
            }
            for h in handlers {
                for (tname, _) in &mut h.types {
                    *tname = rewrite_type_name(tname, own, from, aliases);
                }
                for st in &mut h.body {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(eb) = else_body {
                for st in eb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
            if let Some(fb) = finally_body {
                for st in fb {
                    rewrite_stmt(st, shadowed, own, from, aliases);
                }
            }
        }
        _ => {}
    }
}

pub fn collect_pattern_binds(pat: &Pattern, out: &mut HashSet<String>) {
    match &pat.kind {
        PatternKind::Bind(n) => {
            out.insert(n.clone());
        }
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                collect_pattern_binds(p, out);
            }
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            for (_, p) in args {
                collect_pattern_binds(p, out);
            }
        }
        _ => {}
    }
}

fn rewrite_pattern(
    pat: &mut Pattern,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    match &mut pat.kind {
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            for p in ps {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        PatternKind::Variant {
            enum_path, args, ..
        } => {
            *enum_path = rewrite_type_name(enum_path, own, from, aliases);
            for (_, p) in args {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        PatternKind::Class { class_name, args } => {
            *class_name = rewrite_type_name(class_name, own, from, aliases);
            for (_, p) in args {
                rewrite_pattern(p, own, from, aliases);
            }
        }
        _ => {}
    }
}

fn rewrite_expr(
    e: &mut Expr,
    shadowed: &HashSet<String>,
    own: &HashMap<String, String>,
    from: &HashMap<String, String>,
    aliases: &HashMap<String, String>,
) {
    // Collapse `alias.Name` (and `a.b.Name`) into `prefix__Name`,
    // while keeping `alias.Enum.Variant` as `Attr(Name("prefix__Enum"), "Variant")`.
    if let ExprKind::Attr { .. } = &e.kind {
        if let Some(dotted) = extract_dotted_attr(e) {
            let root = dotted.split('.').next().unwrap_or_default();
            if let Some((prefix, rest)) = split_module(&dotted, aliases) {
                if !rest.contains('.') && !shadowed.contains(root) {
                    e.kind = ExprKind::Name(format!("{}__{}", prefix, rest));
                    return;
                }
            }
        }
    }

    match &mut e.kind {
        ExprKind::Name(n) => {
            if !shadowed.contains(n.as_str()) {
                if let Some(m) = from.get(n.as_str()) {
                    *n = m.clone();
                } else if let Some(m) = own.get(n.as_str()) {
                    *n = m.clone();
                }
            }
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => {
            rewrite_expr(expr, shadowed, own, from, aliases);
        }
        ExprKind::Lambda { params, body } => {
            let mut inner = shadowed.clone();
            for p in params {
                inner.insert(p.name.clone());
                if let Some(a) = &mut p.ann {
                    rewrite_type_ann(a, own, from, aliases);
                }
            }
            rewrite_expr(body, &inner, own, from, aliases);
        }
        ExprKind::Binary { left, right, .. } | ExprKind::Index { value: left, index: right } => {
            rewrite_expr(left, shadowed, own, from, aliases);
            rewrite_expr(right, shadowed, own, from, aliases);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                rewrite_expr(e, shadowed, own, from, aliases);
            }
        }
        ExprKind::Compare { left, ops } => {
            rewrite_expr(left, shadowed, own, from, aliases);
            for (_, r) in ops {
                rewrite_expr(r, shadowed, own, from, aliases);
            }
        }
        ExprKind::Call { callee, args } => {
            rewrite_expr(callee, shadowed, own, from, aliases);
            for a in args.iter_mut() {
                rewrite_expr(&mut a.value, shadowed, own, from, aliases);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            rewrite_expr(value, shadowed, own, from, aliases);
            if let Some(s) = start {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
            if let Some(s) = stop {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
            if let Some(s) = step {
                rewrite_expr(s, shadowed, own, from, aliases);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                rewrite_expr(x, shadowed, own, from, aliases);
            }
        }
        ExprKind::Dict(entries) => {
            for (k, v) in entries {
                rewrite_expr(k, shadowed, own, from, aliases);
                rewrite_expr(v, shadowed, own, from, aliases);
            }
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr, .. } = p {
                    rewrite_expr(expr, shadowed, own, from, aliases);
                }
            }
        }
        ExprKind::ListComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::SetComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::DictComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::Generator {
            elt,
            target,
            iter,
            cond,
        } => {
            rewrite_expr(iter, shadowed, own, from, aliases);
            let mut inner = shadowed.clone();
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.insert(n.clone());
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.insert(n.clone());
                    }
                }
            }
            if let Some(c) = cond {
                rewrite_expr(c, &inner, own, from, aliases);
            }
            rewrite_expr(elt, &inner, own, from, aliases);
        }
        _ => {}
    }
}

fn extract_dotted_attr(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { value, name } => {
            let mut base = extract_dotted_attr(value)?;
            base.push('.');
            base.push_str(name);
            Some(base)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name that a message says to import has to be there.
    #[test]
    fn imported_names_exist() {
        for (module, names) in IMPORTED_NAMES {
            for name in names.split(' ') {
                let source = bundled_module(if module == "math" { MORE_MATH } else { module }).unwrap();
                let is_there = ["def", "class", "extern def"].iter().any(|kind| {
                    let start = format!("{} {}", kind, name);
                    source.lines().any(|l| {
                        l.strip_prefix(&start).is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphabetic() || c == '_'))
                    })
                });
                assert!(is_there || module == "math" && is_builtin_math(name), "{}.{}", module, name);
            }
        }
    }
}
