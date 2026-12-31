mod big;
pub mod expr;
pub mod stmt;
mod giving;
pub mod debug;
mod raising;
mod resized;

use crate::codegen::giving::{find_giving, find_self_reads, version_suffix, Giving, Version};
use crate::codegen::raising::{find_raising, Raising, RETURNS_ERR};
use crate::ast::*;
use crate::check::{holds_by_value, order_methods};
use crate::constants::constant_of_fn;
use crate::check::{CallKind, FuncSig, ParamMode, Typed, GLOBALS_ID, TOPLEVEL_ID};
use crate::nest::is_shared;
use crate::scope::original_names;
use crate::diagnostics::SourceMap;
use crate::types::{big_ints, escape_rust_ident, escape_rust_type_name, unmangle_display, Type};
use std::collections::{HashMap, HashSet};

use crate::check::hashable::HASHABLE;
use crate::check::shared::Writes;

/// The end of the name of the struct that a shared object is.
pub const SHARED_OBJECT: &str = "__rat_obj";

const PRELUDE: &str = concat!(include_str!("../runtime/prelude.rs"), include_str!("../runtime/printable.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Loop,
    TryClosure,
}

pub struct Codegen<'a> {
    pub typed: &'a Typed,
    pub source_map: Option<&'a SourceMap>,
    pub last_loc: (&'a str, usize),
    /// Does the program get a debugger? Then no variable loses its value to another place.
    pub debugs: bool,
    /// Does the function that is being written have a `RatFrame`?
    pub has_frame: bool,
    pub last_line: (&'a str, usize),
    /// Variables that got a value since the last line that the debugger knows.
    pub new_names: Vec<String>,
    pub debug_lines: debug::Lines,
    /// The classes with a function that shows their fields.
    pub looks: std::collections::BTreeSet<String>,
    pub out: String,
    pub indent: usize,
    pub tmp_counter: u32,
    pub frames: Vec<Frame>,
    pub exc_var_stack: Vec<String>,
    /// Parameters of the current function that are a `RatParam`: changed in place for the
    /// caller, and also given new values, which the caller doesn't see.
    pub rebound_params: HashSet<String>,
    /// The field being replaced by the current assignment that can be moved out of it.
    pub taken: Option<crate::ast::NodeId>,
    /// What can be moved out of objects, and into which results.
    pub giving: Giving,
    /// The version of the current function, if it isn't the usual one.
    pub version: Option<Version>,
    /// The argument that is lent as it is declared, even if it is known not to be None.
    pub lent_raw: Option<crate::ast::NodeId>,
    /// Arguments that are worked out already, and the variables that hold them.
    pub ready_args: HashMap<NodeId, String>,
    /// A variable that is still needed after an exception, so it isn't moved in a way that Rust
    /// can see.
    pub kept_var: Option<String>,
    /// Variables of loops over the characters of a text, which keep their memory.
    pub char_vars: HashSet<String>,
    /// Variables that were moved out of, so they may hold nothing.
    pub moved_vars: HashSet<String>,
    pub guarded: Option<giving::Guarded>,
    pub waiting: Vec<giving::Waiting>,
    /// A sort or reversal, and the variable for the old order of its list.
    pub noted_order: Option<(NodeId, String)>,
    /// Parameters whose values were moved into fields, and the places of those fields.
    pub stored_params: HashMap<String, String>,
    /// Names that are references to a place: how to write that place.
    pub borrowed: HashMap<String, String>,
    /// The fields of `self` that methods read.
    pub self_reads: HashMap<String, Option<HashSet<String>>>,
    /// Names of fields that are given new values outside of `__init__`.
    pub replaced_fields: HashSet<String>,
    /// The same, for what each function can do.
    pub replaced_in_calls: HashMap<String, HashSet<String>>,
    /// Global and captured variables that functions give new values.
    pub set_by_functions: HashSet<String>,
    /// What may change in shared objects while the references that are made now are in use.
    pub during: Writes,
    /// What has to run before the next global variable is read, and its name.
    pub before_read: Option<(String, String)>,
    /// Working out a constant doesn't change which line the program is at.
    pub in_constant: bool,
    /// Is this for `rat test`, where the file isn't the main program?
    is_test: bool,
    /// Classes that enums hold in a `Box`, because objects of them contain that enum again.
    pub boxed_classes: HashSet<String>,
    pub raising: Raising,
    /// Is this the version of a function that returns its exceptions?
    pub returns_err: bool,
}

pub struct FnCtx {
    pub param_modes: HashMap<String, ParamMode>,
    pub param_types: HashMap<String, Type>,
    pub has_self: bool,
    pub self_mut: bool,
    pub self_class: Option<String>,
    pub is_async: bool,
    /// In a generator: the type of its items. Then `is_async` is set as well, because Rust runs
    /// both in the same way.
    pub yields: Option<Type>,
    pub in_lambda: bool,
    pub ret_ty: Type,
    /// In a method that gives `self` itself, not a copy.
    pub gives_self: bool,
}

impl FnCtx {
    pub fn empty() -> Self {
        Self {
            param_modes: HashMap::new(),
            param_types: HashMap::new(),
            has_self: false,
            self_mut: false,
            self_class: None,
            is_async: false,
            yields: None,
            in_lambda: false,
            ret_ty: Type::None,
            gives_self: false,
        }
    }

    pub fn from_sig(sig: &FuncSig) -> Self {
        let mut param_modes = HashMap::new();
        let mut param_types = HashMap::new();
        for (i, p) in sig.params.iter().enumerate() {
            let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
            param_modes.insert(p.name.clone(), mode);
            param_types.insert(p.name.clone(), p.ty.clone());
        }
        if sig.has_self {
            if let Some(cn) = &sig.class_name {
                param_types.insert("self".into(), Type::Class(cn.clone()));
                param_modes.insert(
                    "self".into(),
                    if sig.self_mut {
                        ParamMode::BorrowMut
                    } else {
                        ParamMode::Borrow
                    },
                );
            }
        }
        Self {
            param_modes,
            param_types,
            has_self: sig.has_self,
            self_mut: sig.self_mut,
            self_class: sig.class_name.clone(),
            is_async: sig.is_async || sig.is_generator,
            yields: match &sig.ret {
                Type::Gen(t) if sig.is_generator => Some((**t).clone()),
                _ => None,
            },
            in_lambda: false,
            ret_ty: if sig.is_generator { Type::None } else { sig.ret.clone() },
            gives_self: false,
        }
    }
}

/// Rust needs to know the size of every type, so an enum for "a class or its subclasses" can't
/// directly hold a class with a field of that same enum.
fn find_boxed_classes(typed: &Typed) -> HashSet<String> {
    let parts = typed.by_value_parts();
    let mut boxed = HashSet::new();
    for (holder, classes) in typed.holders() {
        boxed.extend(classes.into_iter().filter(|c| holds_by_value(&parts, c, &holder)));
    }
    boxed
}

pub enum CodegenMode<'a> {
    Normal,
    TestHarness(&'a [String]),
}

pub fn generate(program: &Program, typed: &Typed, source_map: Option<&SourceMap>) -> String {
    generate_with_mode(program, typed, source_map, CodegenMode::Normal)
}

pub fn generate_with_mode(
    program: &Program,
    typed: &Typed,
    source_map: Option<&SourceMap>,
    mode: CodegenMode<'_>,
) -> String {
    let mut cg = Codegen {
        typed,
        source_map,
        last_loc: ("", 0),
        debugs: debug::has_debugger(program, typed),
        has_frame: false,
        last_line: ("", 0),
        new_names: Vec::new(),
        debug_lines: Default::default(),
        looks: Default::default(),
        out: String::new(),
        indent: 0,
        tmp_counter: 0,
        frames: Vec::new(),
        exc_var_stack: Vec::new(),
        rebound_params: HashSet::new(),
        taken: None,
        giving: Giving::default(),
        version: None,
        lent_raw: None,
        ready_args: HashMap::new(),
        kept_var: None,
        char_vars: HashSet::new(),
        moved_vars: HashSet::new(),
        guarded: None,
        waiting: Vec::new(),
        noted_order: None,
        stored_params: HashMap::new(),
        borrowed: HashMap::new(),
        self_reads: HashMap::new(),
        replaced_fields: crate::check::changes::replaced_fields(program),
        replaced_in_calls: crate::check::changes::replaced_in_calls(program, typed),
        set_by_functions: crate::check::changes::set_by_functions(program),
        during: Writes::default(),
        before_read: None,
        in_constant: false,
        is_test: matches!(mode, CodegenMode::TestHarness(_)),
        boxed_classes: find_boxed_classes(typed),
        raising: find_raising(program, typed),
        returns_err: false,
    };

    cg.self_reads = find_self_reads(&cg, program);
    match cg.debugs {
        // Exceptions unwind, so that the debugger sees where they come from.
        true => cg.raising = Default::default(),
        false => cg.giving = find_giving(&cg, program),
    }

    cg.line("#![allow(warnings, arithmetic_overflow, unconditional_panic)]");
    // Long expressions become deeply nested macros.
    cg.line("#![recursion_limit = \"8192\"]");
    match cg.debugs {
        true => {
            cg.out.push_str(PRELUDE);
            cg.out.push_str(include_str!("../runtime/debug.rs"));
        }
        false => cg.out.push_str(PRELUDE),
    }
    if !typed.shared.is_empty() {
        cg.out.push_str(include_str!("../runtime/shared.rs"));
        let uses_deepcopy = typed.call_info.values().any(|c| matches!(&c.kind, CallKind::UserFn(f) if f == "copy__deepcopy"));
        cg.line(&format!("const RAT_USES_DEEPCOPY: bool = {};", uses_deepcopy));
    }
    if typed.has_any_type {
        cg.out.push_str(include_str!("../runtime/any.rs"));
        let uses_deepcopy = typed.call_info.values().any(|c| matches!(&c.kind, CallKind::UserFn(f) if f == "copy__deepcopy"));
        cg.line(&format!("const RAT_ANY_DEEPCOPY: bool = {};", uses_deepcopy));
        if !typed.own_numpy {
            cg.out.push_str(include_str!("../runtime/no_numpy.rs"));
        }
        if typed.own_numpy {
            cg.line(crate::driver::NUMPY_CRATE);
            cg.out.push_str(include_str!("../runtime/numpy.rs"));
        } else if typed.has_python {
            cg.line("const RAT_PYTHON: bool = true;");
            cg.line(&format!("const RAT_PYTHON_HELPER: &str = {:?};", include_str!("../runtime/python_helper.py")));
            cg.line(&format!("const RAT_PYTHON_ERRORS: &str = {:?};", crate::check::BUILTIN_EXCEPTIONS.join(",")));
            cg.out.push_str(include_str!("../runtime/python.rs"));
        } else {
            cg.out.push_str(include_str!("../runtime/no_python.rs"));
        }
    }
    let uses = |modules: &str| {
        let is_in = |name: &str| modules.split(' ').any(|m| name.starts_with(m));
        program.items.iter().any(|i| match i {
            TopItem::Func(f) => is_in(&f.name),
            TopItem::ExternFunc(f) => is_in(&f.name),
            _ => false,
        })
    };
    for (module, code) in [
        ("argparse__", include_str!("../runtime/argparse.rs")),
        ("datetime__", include_str!("../runtime/datetime.rs")),
        ("base64__", include_str!("../runtime/base64.rs")),
        ("hashlib__", include_str!("../runtime/hashlib.rs")),
        ("json__ requests__", include_str!("../runtime/json.rs")),
        ("_os__ _ospath__ glob__ pathlib__", include_str!("../runtime/os.rs")),
        ("re__", include_str!("../runtime/re.rs")),
        ("requests__", include_str!("../runtime/requests.rs")),
        ("sqlite3__", include_str!("../runtime/sqlite3.rs")),
        ("subprocess__", include_str!("../runtime/subprocess.rs")),
        ("statistics__", include_str!("../runtime/statistics.rs")),
        ("web__", include_str!("../runtime/web.rs")),
    ] {
        if uses(module) {
            match big_ints() {
                true => cg.out.push_str(&big::module(module, code)),
                false => cg.out.push_str(code),
            }
        }
    }
    if typed.has_any_type && uses("json__ requests__") {
        cg.out.push_str(include_str!("../runtime/any_json.rs"));
    }
    let runtime_end = cg.out.len();
    let uses_rust = |i: &TopItem| match i {
        TopItem::ExternFunc(f) => !crate::modules::is_bundled_name(&f.name),
        i => matches!(i, TopItem::RustUse { .. } | TopItem::CrateDep { .. }),
    };
    let uses_rust = program.items.iter().any(uses_rust);
    cg.line(&format!("const RAT_USES_RUST_CODE: bool = {};", uses_rust));
    cg.out.push('\n');

    // Emit user Rust `use` imports.
    let mut emitted_uses: std::collections::HashSet<String> = std::collections::HashSet::new();
    for item in &program.items {
        if let TopItem::RustUse { path, alias, .. } = item {
            let line = match alias {
                Some(a) => format!("use {} as {};", path, a),
                None => format!("use {};", path),
            };
            if emitted_uses.insert(line.clone()) {
                cg.line(&line);
            }
        }
    }
    if !emitted_uses.is_empty() {
        cg.out.push('\n');
    }

    cg.line("fn rat_builtin_exc_parent(kind: &str) -> Option<&'static str> {");
    cg.line("    Some(match kind {");
    for name in crate::check::BUILTIN_EXCEPTIONS {
        if let Some(base) = crate::check::builtin_exception_base(name) {
            cg.line(&format!("        {:?} => {:?},", name, base));
        }
    }
    cg.line("        _ => return None,");
    cg.line("    })");
    cg.line("}");
    cg.out.push('\n');

    // Emit user exception hierarchy lookup.
    cg.line("fn rat_user_exc_parent(kind: &str) -> Option<&'static str> {");
    cg.indent += 1;
    if typed.user_exceptions.is_empty() {
        cg.line("let _ = kind;");
        cg.line("None");
    } else {
        cg.line("match kind {");
        cg.indent += 1;
        for (name, parent) in &typed.user_exceptions {
            cg.line(&format!("{:?} => Some({:?}),", name, parent));
        }
        cg.line("_ => None,");
        cg.indent -= 1;
        cg.line("}");
    }
    cg.indent -= 1;
    cg.line("}");
    cg.out.push('\n');

    // Emit classes first (skipping user exception classes and protocols).
    for item in &program.items {
        if let TopItem::Class(c) = item {
            if !typed.classes.contains_key(&c.name) || crate::bases::is_copy(&c.name) {
                continue;
            }
            cg.emit_class(c);
            cg.out.push('\n');
        }
    }

    cg.emit_looks(program);

    // Emit algebraic enums.
    for item in &program.items {
        if let TopItem::Enum(e) = item {
            cg.emit_enum(e);
            cg.out.push('\n');
        }
    }

    // Emit flat dynamic-dispatch enums for classes that have subclasses.
    let mut dyn_names: Vec<String> = typed.dyn_classes.iter().cloned().collect();
    dyn_names.sort();
    for dn in dyn_names {
        cg.emit_dyn_enum(&dn);
        cg.out.push('\n');
    }
    cg.emit_class_views();
    if typed.has_any_type {
        cg.emit_any_classes();
        cg.emit_any_views();
    }
    cg.emit_union();

    // Emit protocol traits, trait impls, and protocol dynamic-dispatch enums.
    let mut proto_names: Vec<String> = typed.protocols.keys().cloned().collect();
    proto_names.sort();
    for pn in proto_names {
        cg.emit_protocol(&pn);
        cg.out.push('\n');
    }

    // Emit top-level functions.
    for item in &program.items {
        if let TopItem::Func(f) = item {
            cg.in_constant = constant_of_fn(&f.name).is_some();
            cg.emit_func(f, &f.name, None);
            cg.in_constant = false;
            cg.out.push('\n');
            if let Some(name) = constant_of_fn(&f.name) {
                cg.emit_constant_getter(name, &f.name);
            }
        }
    }

    cg.emit_globals();

    // Emit top-level script statements if any.
    let top_stmts: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    let has_top_stmts = !top_stmts.is_empty();
    if has_top_stmts {
        cg.line("fn __rat_toplevel() {");
        cg.indent += 1;
        cg.tmp_counter = 0;
        cg.last_loc = ("", 0);
        let ctx = FnCtx::empty();
        cg.emit_hoisted_locals(TOPLEVEL_ID, &ctx);
        cg.emit_toplevel_frame(TOPLEVEL_ID, &ctx);
        cg.last_line = ("", 0);
        for s in top_stmts {
            cg.emit_stmt(s, &ctx);
        }
        cg.indent -= 1;
        cg.line("}");
        cg.out.push('\n');
    }

    let program_end = cg.out.len();
    if cg.debugs {
        let table = cg.debug_table();
        cg.out.push_str(&table);
    }
    if ["RatBytes", "rat_bytes", "rat_text_encode", "rat_bin_", "rat_open_binary", "rat_int_"].iter().any(|n| cg.out.contains(n)) {
        cg.out.push_str(include_str!("../runtime/bytes.rs"));
    }
    if big_ints() {
        let mut runtime = cg.out[..runtime_end].to_string();
        runtime.push_str(&cg.out[program_end..]);
        let (program, more) = big::replace_ints(&cg.out[runtime_end..program_end], &runtime);
        runtime = runtime.replace("const RAT_BIG_INTS: bool = false;", "const RAT_BIG_INTS: bool = true;");
        runtime.push_str(&big::runtime_for(&runtime));
        cg.out = format!("{}\n{}\n{}", runtime, more, program);
    }

    // Emit entry point.
    cg.line("fn main() {");
    cg.line("    rat_on_big_stack(rat_start);");
    cg.line("    rat_flush();");
    cg.line("}");
    cg.line("");
    cg.line("fn rat_start() {");
    cg.indent += 1;
    cg.line("rat_init();");
    if cg.debugs {
        cg.line("rat_debug_start();");
    }
    match mode {
        CodegenMode::TestHarness(tests) => {
            if has_top_stmts {
                cg.line("if let Err(__rat_p) = std::panic::catch_unwind(|| __rat_toplevel()) {");
                cg.line("    rat_report_uncaught(__rat_p);");
                cg.line("}");
            }
            cg.line("let __rat_tests: Vec<(&'static str, fn())> = vec![");
            cg.indent += 1;
            for tname in tests {
                let rname = Codegen::rust_fn_name(tname);
                let run = if typed.func_sigs.get(tname).is_some_and(|s| s.is_async) {
                    ".wait()"
                } else {
                    ""
                };
                cg.line(&format!("({:?}, || {{ let _ = {}(){}; }}),", tname, rname, run));
            }
            cg.indent -= 1;
            cg.line("];");
            cg.line("let mut __rat_passed = 0usize;");
            cg.line("let mut __rat_failed = 0usize;");
            cg.line("for (__rat_name, __rat_fn) in __rat_tests {");
            cg.indent += 1;
            cg.line("match std::panic::catch_unwind(__rat_fn) {");
            cg.indent += 1;
            cg.line("Ok(()) => { rat_finish_threads(); rat_print(&[format!(\"test {} ... ok\", __rat_name)], \"\", \"\\n\"); __rat_passed += 1; }");
            cg.line("Err(__rat_p) => {");
            cg.indent += 1;
            cg.line("rat_finish_threads();");
            cg.line("let __rat_exc = rat_exc_from_payload(__rat_p);");
            cg.line("let __rat_kind = rat_unmangle(&__rat_exc.kind);");
            cg.line("rat_print(&[format!(\"test {} ... FAILED\", __rat_name)], \"\", \"\\n\");");
            cg.line("rat_flush();");
            cg.line("if __rat_exc.kind == RAT_SYS_EXIT { eprintln!(\"  sys.exit({}) was called\", __rat_exc.msg); }");
            cg.line("else if __rat_exc.msg.is_empty() { eprintln!(\"  RatError: {}\", __rat_kind); } else { eprintln!(\"  RatError: {}: {}\", __rat_kind, __rat_exc.msg); }");
            cg.line("if !__rat_exc.file.is_empty() && __rat_exc.line > 0 { eprintln!(\"    --> {}:{}\", __rat_exc.file, __rat_exc.line); }");
            cg.line("__rat_failed += 1;");
            cg.indent -= 1;
            cg.line("}");
            cg.indent -= 1;
            cg.line("}");
            cg.indent -= 1;
            cg.line("}");
            cg.line("rat_print(&[format!(\"\ntest result: {} passed; {} failed\", __rat_passed, __rat_failed)], \"\", \"\\n\");");
            cg.line("rat_flush();");
            cg.line("if __rat_failed > 0 { std::process::exit(1); }");
        }
        CodegenMode::Normal => {
            if typed.has_toplevel_stmts {
                cg.line("if let Err(__rat_p) = std::panic::catch_unwind(|| __rat_toplevel()) {");
                cg.indent += 1;
                cg.line("rat_report_uncaught(__rat_p);");
                cg.indent -= 1;
                cg.line("}");
            }
            cg.line("rat_finish_threads();");
        }
    }
    cg.indent -= 1;
    cg.line("}");

    cg.out
}

impl<'a> Codegen<'a> {
    pub fn rt(&self, ty: &Type) -> String {
        ty.to_rust_with(&self.typed.dyn_classes, &self.typed.shared)
    }

    pub fn fresh_tmp(&mut self) -> String {
        let id = self.tmp_counter;
        self.tmp_counter += 1;
        format!("__rat_t{}", id)
    }

    pub fn line(&mut self, s: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// A function that runs `make` once and then always gives the same value.
    fn emit_constant_getter(&mut self, name: &str, make: &str) {
        let ty = self.rt(&self.typed.func_sigs[make].ret);
        self.line(&format!("fn {}() -> &'static {} {{", expr::constant_getter(name), ty));
        self.line(&format!(
            "    static VALUE: std::sync::OnceLock<{}> = std::sync::OnceLock::new();",
            ty
        ));
        self.line(&format!("    VALUE.get_or_init({})", Self::rust_fn_name(make)));
        self.line("}");
        self.line("");
    }

    pub fn rust_fn_name(name: &str) -> String {
        if name == "main" {
            "rat_main".to_string()
        } else {
            escape_rust_ident(name)
        }
    }

    /// The top-level variables that functions use.
    fn emit_globals(&mut self) {
        let mut globals: Vec<(&String, &Type)> =
            self.typed.locals.get(&GLOBALS_ID).into_iter().flatten().collect();
        globals.sort_by_key(|(n, _)| *n);
        for (name, ty) in globals.into_iter().filter(|(n, _)| !is_shared(n)) {
            self.line(&format!(
                "static {}: RatGlobal<{}> = RatGlobal::new({:?});",
                escape_rust_ident(name),
                self.rt(ty),
                unmangle_display(&original_names(name))
            ));
        }
    }

    fn shared_type(&self, name: &str) -> String {
        let ty = self.typed.locals.get(&GLOBALS_ID).and_then(|l| l.get(name)).unwrap_or(&Type::Unknown);
        format!("std::sync::Arc<RatGlobal<{}>>", self.rt(ty))
    }

    /// The variables of `f` that the functions inside it use too.
    fn emit_shared(&mut self, f: &FnDef, sig: &FuncSig, class_name: Option<&str>) {
        for s in &f.shares {
            let name = escape_rust_ident(&s.name);
            let shown = unmangle_display(&original_names(&s.name));
            let ty = self.shared_type(&s.name);
            self.line(&format!("let {}: {} = std::sync::Arc::new(RatGlobal::new({:?}));", name, ty, shown));
            let Some(param) = &s.param else { continue };
            if param == "self" && sig.has_self {
                let class = class_name.unwrap_or_default();
                let (there, back) = if self.typed.dyn_classes.contains(class) {
                    let rc = escape_rust_type_name(class);
                    let value = if self.boxed_classes.contains(class) { "*v" } else { "v" };
                    let is_only = !self.typed.class_descendants.get(class).is_some_and(|d| !d.is_empty());
                    let other = if is_only { "" } else { ", _ => unreachable!()" };
                    (
                        format!("|v| {}Dyn::from(v)", rc),
                        format!("|v| match v {{ {}Dyn::{}(v) => {}{} }}", rc, rc, value, other),
                    )
                } else {
                    ("|v| v".to_string(), "|v| v".to_string())
                };
                if sig.self_mut {
                    let arg = format!("&mut *self, {}.clone(), {}, {}", name, there, back);
                    self.line(&format!("let _back_{} = RatGiveBack::new({});", name, arg));
                } else {
                    self.line(&format!("*{}.slot() = ({})(self.clone());", name, there));
                }
                continue;
            }
            let mode = sig.params.iter().position(|p| p.name == *param).map(|i| sig.param_modes[i]);
            let param = escape_rust_ident(param);
            self.line(&match mode {
                Some(ParamMode::BorrowMut) => format!(
                    "let _back_{} = RatGiveBack::new(&mut *{}, {}.clone(), |v| v, |v| v);",
                    name, param, name
                ),
                Some(ParamMode::Borrow) => format!("*{}.slot() = {}.clone();", name, param),
                _ => format!("*{}.slot() = {};", name, param),
            });
        }
    }

    /// What a call of a function that was inside another one gives it from there: its shared
    /// variables, and the type parameters to write after its name.
    pub fn from_outside(&self, sig: &FuncSig) -> (Vec<String>, String) {
        let vars = sig.needs.iter().map(|n| match sig.is_async {
            true => format!("{}.clone()", escape_rust_ident(n)),
            false => format!("&{}", escape_rust_ident(n)),
        });
        let mut types: Vec<&str> = sig.outer_type_params.iter().map(|tp| tp.name.as_str()).collect();
        if types.is_empty() {
            return (vars.collect(), String::new());
        }
        types.extend(sig.type_params.iter().map(|_| "_"));
        (vars.collect(), format!("::<{}>", types.join(", ")))
    }

    pub fn emit_hoisted_locals(&mut self, fn_id: NodeId, ctx: &FnCtx) {
        if let Some(locals) = self.typed.locals.get(&fn_id) {
            let mut names: Vec<(&String, &Type)> = locals.iter().collect();
            names.sort_by_key(|(n, _)| *n);
            for (name, ty) in names {
                if ctx.param_types.contains_key(name) {
                    continue;
                }
                self.line(&format!(
                    "let mut {}: {} = Default::default();",
                    escape_rust_ident(name),
                    self.rt(ty)
                ));
            }
        }
    }

    /// Comparison traits that aren't written by the user's own methods.
    fn derives(&self, type_name: &str) -> String {
        let ops = self.typed.compare_methods(type_name);
        let mut traits = vec!["Clone", "Debug"];
        if !ops.contains("__eq__") {
            traits.push("PartialEq");
        }
        if !ops.iter().any(|m| !matches!(*m, "__eq__" | "__ne__")) {
            traits.push("PartialOrd");
        }
        if self.is_key_type(type_name) {
            // With `__hash__`, `emit_compare_impls` adds both.
            if !self.typed.has_own_hash(type_name) {
                traits.extend(["Eq", "Hash"]);
            }
        }
        format!("#[derive({})]", traits.join(", "))
    }

    /// `==` and `<` for a class whose values are pointers to objects.
    fn emit_shared_compare(&mut self, c: &ClassDef, rust_type: &str, tp_decl: &str) {
        let ops = self.typed.compare_methods(&c.name);
        if !ops.contains("__eq__") {
            // Without `__eq__`, only an object itself is equal to it. A class that is just its
            // fields gets one from Python.
            // Without `black_box`, Rust makes a loop of this, which never ends for a cycle.
            let has_init = c.methods.iter().any(|m| m.name == "__init__");
            let rest = if has_init && !c.is_dataclass { "" } else { " || { rat_stack_check(); *std::hint::black_box(&(**self == **__rat_o)) }" };
            self.line(&format!("impl{} PartialEq for {} {{", tp_decl, rust_type));
            self.line(&format!("    fn eq(&self, __rat_o: &Self) -> bool {{ self.rat_id() == __rat_o.rat_id(){} }}", rest));
            self.line("}");
        }
        if !ops.iter().any(|m| !matches!(*m, "__eq__" | "__ne__")) {
            self.line(&format!("impl{} PartialOrd for {} {{", tp_decl, rust_type));
            self.line("    fn partial_cmp(&self, __rat_o: &Self) -> Option<std::cmp::Ordering> {");
            self.line("        rat_stack_check();");
            self.line("        *std::hint::black_box(&(**self).partial_cmp(&**__rat_o))");
            self.line("    }");
            self.line("}");
        }
    }

    fn is_key_type(&self, name: &str) -> bool {
        let ty = match self.typed.enums.contains_key(name) {
            true => Type::Enum(name.to_string(), Vec::new()),
            false => Type::Class(name.to_string()),
        };
        let has_params = self.typed.enums.get(name).is_some_and(|e| !e.type_params.is_empty());
        let has_eq = self.typed.has_method(name, "__eq__") && !self.typed.has_own_hash(name);
        !has_params && self.typed.is_hashable(&ty) && !has_eq
    }

    /// Makes Rust's operators call the user's `__eq__`, `__lt__`, ...
    fn emit_compare_impls(&mut self, type_name: &str, rust_type: &str, tp_decl: &str) {
        let ops = self.typed.compare_methods(type_name);
        // `method(x)` with `x: &rust_type` converted to what the method takes.
        let call = |recv: &str, method: &str, x: &str| {
            let sig = &self.typed.func_sigs[&format!("{}::{}", type_name, method)];
            let want = self.rt(&sig.params[0].ty);
            let owned = if want == rust_type {
                format!("{}.clone()", x)
            } else {
                format!("{}::from({}.clone())", want, x)
            };
            let arg = match sig.param_modes[0] {
                ParamMode::Borrow if want == rust_type => x.to_string(),
                ParamMode::Borrow => format!("&{}", owned),
                ParamMode::BorrowMut => format!("&mut {}", owned),
                ParamMode::Owned => owned,
            };
            format!("{}.{}({})", recv, method, arg)
        };
        let mut lines = Vec::new();
        if ops.contains("__eq__") {
            lines.push(format!("impl{} PartialEq for {} {{", tp_decl, rust_type));
            lines.push(format!(
                "    fn eq(&self, __rat_o: &Self) -> bool {{ {} }}",
                call("self", "__eq__", "__rat_o")
            ));
            if ops.contains("__ne__") {
                lines.push(format!(
                    "    fn ne(&self, __rat_o: &Self) -> bool {{ {} }}",
                    call("self", "__ne__", "__rat_o")
                ));
            }
            lines.push("}".to_string());
        }
        // `a <op> b`, asked either way round.
        let order = |op: CmpOp, a: &str, b: &str| {
            let (own, swapped) = order_methods(op)?;
            if ops.contains(own) {
                Some(call(a, own, b))
            } else if ops.contains(swapped) {
                Some(call(b, swapped, a))
            } else {
                None
            }
        };
        let (lt, le) = (CmpOp::Lt, CmpOp::LtEq);
        let (a, b) = ("self", "__rat_o");
        let by_lt = order(lt, a, b).zip(order(lt, b, a));
        let by_le = order(le, a, b).zip(order(le, b, a));
        if by_lt.is_some() || by_le.is_some() {
            lines.push(format!("impl{} PartialOrd for {} {{", tp_decl, rust_type));
            lines.push(
                "    fn partial_cmp(&self, __rat_o: &Self) -> Option<std::cmp::Ordering> {".into(),
            );
            let ord = "std::cmp::Ordering";
            lines.push(match (by_lt, by_le) {
                (Some((x, y)), _) => format!(
                    "        Some(if {x} {{ {ord}::Less }} else if {y} {{ {ord}::Greater }} else {{ {ord}::Equal }})"
                ),
                (None, Some((x, y))) => format!(
                    "        Some(if !({y}) {{ {ord}::Less }} else if !({x}) {{ {ord}::Greater }} else {{ {ord}::Equal }})"
                ),
                (None, None) => String::new(),
            });
            lines.push("    }".to_string());
            for (op, f) in [
                (CmpOp::Lt, "lt"),
                (CmpOp::LtEq, "le"),
                (CmpOp::Gt, "gt"),
                (CmpOp::GtEq, "ge"),
            ] {
                if let Some(c) = order(op, a, b) {
                    lines.push(format!("    fn {}(&self, __rat_o: &Self) -> bool {{ {} }}", f, c));
                }
            }
            lines.push("}".to_string());
        }
        if self.is_key_type(type_name) && self.typed.has_own_hash(type_name) {
            let hash = if big_ints() { "self.__hash__().hash(h)" } else { "h.write_i64(self.__hash__())" };
            lines.push(format!("impl Eq for {} {{}}", rust_type));
            lines.push(format!("impl std::hash::Hash for {} {{", rust_type));
            lines.push(format!("    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {{ {}; }}", hash));
            lines.push("}".to_string());
            // Any order will do for a set, if only equal values are the same.
            lines.push(format!("impl Ord for {} {{", rust_type));
            lines.push("    fn cmp(&self, o: &Self) -> std::cmp::Ordering {".to_string());
            lines.push("        if self == o { return std::cmp::Ordering::Equal; }".to_string());
            lines.push("        let by_text = || format!(\"{:?}\", self).cmp(&format!(\"{:?}\", o));".to_string());
            lines.push("        self.__hash__().cmp(&o.__hash__()).then_with(by_text)".to_string());
            lines.push("    }".to_string());
            lines.push("}".to_string());
        } else if self.is_key_type(type_name) {
            lines.push(format!(
                "impl Ord for {} {{ fn cmp(&self, o: &Self) -> std::cmp::Ordering {{ self.partial_cmp(o).unwrap_or(std::cmp::Ordering::Equal) }} }}",
                rust_type
            ));
        }
        for l in &lines {
            self.line(l);
        }
    }

    /// The enum that holds the values of all types like `int | str` in the program.
    fn emit_union(&mut self) {
        let typed = self.typed;
        let mut found: Vec<&Type> = Vec::new();
        let sigs = typed.func_sigs.values();
        let methods = typed.protocols.values().flat_map(|p| &p.methods);
        let types = typed.node_types.values().chain(typed.arg_types.values());
        let types = types.chain(typed.locals.values().flat_map(|l| l.values()));
        let types = types.chain(sigs.flat_map(|s| s.params.iter().map(|p| &p.ty).chain([&s.ret])));
        let types = types.chain(methods.flat_map(|m| m.params.iter().map(|p| &p.ty).chain([&m.ret])));
        let types = types.chain(typed.classes.values().flat_map(|c| c.fields.iter().map(|f| &f.ty)));
        let types = types.chain(typed.narrowed_union.values().map(|(t, _)| t));
        let fields = typed.enums.values().flat_map(|e| e.variants.iter().flat_map(|v| &v.fields));
        types.chain(fields.map(|f| &f.1)).for_each(|t| t.find_members(&mut found));
        if found.is_empty() {
            return;
        }
        let members: std::collections::BTreeMap<String, &Type> =
            found.into_iter().map(|t| (t.variant()["RatUnion::".len()..].to_string(), t)).collect();
        let arms = |f: &dyn Fn(&str, &Type) -> String| -> String {
            members.iter().map(|(v, t)| f(v, t)).collect::<Vec<_>>().join("\n")
        };
        let number = |t: &Type| match t {
            Type::Int => Some("*x as f64"),
            Type::Float => Some("*x"),
            Type::Bool => Some("*x as i64 as f64"),
            _ => None,
        };
        let variants = arms(&|v, t| match t.is_boxed_member() {
            true => format!("    {}(std::boxed::Box<{}>),", v, self.rt(t)),
            false => format!("    {}({}),", v, self.rt(t)),
        });
        let numbers = arms(&|v, t| number(t).map_or(String::new(), |n| format!("            Self::{}(x) => Some({}),", v, n)));
        let names = arms(&|v, t| {
            let name = t.display();
            let name = t.builtin_name().unwrap_or(&name);
            format!("            Self::{}(_) => {:?},", v, name)
        });
        let same = |test: &str| {
            arms(&|v, _| format!("            (Self::{v}(a), Self::{v}(b)) => {test},"))
        };
        let show = |f: &str| arms(&|v, _| format!("            Self::{}(x) => x.{}(),", v, f));
        let views = arms(&|v, t| {
            let (rt, name) = (self.rt(t), &v[2..]);
            let part = if t.is_boxed_member() { "&**x" } else { "x" };
            let part_mut = if t.is_boxed_member() { "&mut **x" } else { "x" };
            format!(
                "    fn get_{name}(&self) -> &{rt} {{ match self {{ Self::{v}(x) => {part}, _ => unreachable!() }} }}\n    fn mut_{name}(&mut self) -> &mut {rt} {{ match self {{ Self::{v}(x) => {part_mut}, _ => unreachable!() }} }}"
            )
        });
        let code = format!(
            "#[derive(Clone, Debug, Default)]
enum RatUnion {{
    #[default]
    Empty,
{variants}
}}
impl RatUnion {{
{views}
    fn number(&self) -> Option<f64> {{
        match self {{
{numbers}
            _ => None,
        }}
    }}
    fn type_name(&self) -> &'static str {{
        match self {{
            Self::Empty => \"None\",
{names}
        }}
    }}
}}
impl PartialEq for RatUnion {{
    fn eq(&self, other: &Self) -> bool {{
        match (self, other) {{
            (Self::Empty, Self::Empty) => true,
{equal}
            _ => self.number().is_some() && self.number() == other.number(),
        }}
    }}
}}
impl PartialOrd for RatUnion {{
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {{
        match (self, other) {{
{order}
            _ => match (self.number(), other.number()) {{
                (Some(a), Some(b)) => a.partial_cmp(&b),
                _ => rat_raise(\"TypeError\", format!(\"can't order '{{}}' and '{{}}'\", self.type_name(), other.type_name())),
            }},
        }}
    }}
}}
impl RatShow for RatUnion {{
    fn rat_repr(&self) -> String {{
        match self {{
            Self::Empty => String::new(),
{repr}
        }}
    }}
    fn rat_str(&self) -> String {{
        match self {{
            Self::Empty => String::new(),
{str}
        }}
    }}
}}",
            equal = same("a == b"),
            order = same("a.partial_cmp(b)"),
            repr = show("rat_repr"),
            str = show("rat_str"),
        );
        for l in code.lines().filter(|l| !l.is_empty()) {
            self.line(l);
        }
        if members.contains_key("V_int") && members.contains_key("V_float") {
            let int_div = if big_ints() { "big_rat_int_div(a, b)" } else { "rat_div(a as f64, b as f64)" };
            for l in UNION_NUMBERS.replace("INT_DIV", int_div).lines() {
                self.line(l);
            }
        }
        if self.typed.has_any_type {
            let is_plain = |t: &Type| !matches!(t, Type::GenericClass(..) | Type::Exception | Type::Fn(..) | Type::Task(_) | Type::Gen(_) | Type::Mutex(_));
            let into: String = members.iter().filter(|(_, t)| is_plain(t)).map(|(v, _)| format!("Self::{v}(x) => x.into_any(), ")).collect();
            let from: String = members
                .iter()
                .filter(|(_, t)| is_plain(t) && ***t != Type::Float)
                .chain(members.iter().filter(|(_, t)| ***t == Type::Float))
                .map(|(v, t)| match t.is_boxed_member() {
                    true => format!("if let Some(x) = RatAnyValue::from_any(v) {{ return Some(Self::{v}(std::boxed::Box::new(x))); }} "),
                    false => format!("if let Some(x) = RatAnyValue::from_any(v) {{ return Some(Self::{v}(x)); }} "),
                })
                .collect();
            self.line(&format!("impl RatAnyValue for RatUnion {{ fn into_any(self) -> RatAny {{ match self {{ {into} _ => RatAny::None }} }} fn from_any(v: &RatAny) -> Option<Self> {{ {from} None }} }}"));
        }
        if self.typed.func_sigs.contains_key("json__dumps") {
            self.line("impl RatJson for RatUnion {");
            self.line("    fn write_json(&self, w: &mut RatJsonWriter) {");
            self.line("        match self {");
            for (v, t) in &members {
                if crate::check::is_json(t) {
                    self.line(&format!("            Self::{}(x) => x.write_json(w),", v));
                }
            }
            self.line("            _ => {}");
            self.line("        }");
            self.line("    }");
            self.line("}");
        }
        self.out.push('\n');
    }

    /// What a `RatAny` needs to know about the classes and enums of the program.
    fn emit_any_classes(&mut self) {
        let mut lines = Vec::new();
        let into = "fn into_any(self) -> RatAny";
        let from = "fn from_any(v: &RatAny) -> Option<Self>";
        let mut names: Vec<(&String, Type)> = Vec::new();
        for (name, c) in &self.typed.classes {
            if c.type_params.is_empty() && !crate::bases::is_copy(name) {
                names.push((name, Type::Class(name.clone())));
            }
        }
        for (name, e) in &self.typed.enums {
            if e.type_params.is_empty() {
                names.push((name, Type::Enum(name.clone(), Vec::new())));
            }
        }
        names.sort_by_key(|(n, _)| n.to_string());
        for (name, ty) in &names {
            let rt = match ty {
                Type::Class(_) => escape_rust_type_name(name),
                ty => self.rt(ty),
            };
            let bases: Vec<String> = names
                .iter()
                .filter(|(n, _)| n == name || matches!(ty, Type::Class(_)) && self.is_instance_class(name, n))
                .map(|(n, _)| format!("{:?}", unmangle_display(n)))
                .collect();
            let shown = unmangle_display(name);
            let has_own_truth = ["__bool__", "__len__"].iter().any(|m| {
                matches!(ty, Type::Class(_))
                    && names.iter().any(|(n, _)| (n == name || self.is_instance_class(name, n)) && self.typed.func_sigs.keys().any(|k| *k == format!("{}::{}", n, m) || *k == crate::lift::method_fn(n, m)))
            });
            let truth = match has_own_truth {
                true => format!("rat_raise(\"TypeError\", \"check the type of this `{}` with isinstance before using it as a condition\".to_string())", shown),
                false => "true".to_string(),
            };
            lines.push(format!("impl RatAnyClass for {rt} {{ fn class(&self) -> &'static str {{ {shown:?} }} fn is_a(&self, name: &str) -> bool {{ matches!(name, {}) }} fn same(&self, other: &Self) -> bool {{ self == other }} fn truth(&self) -> bool {{ {truth} }} }}", bases.join(" | ")));
            lines.push(format!("impl RatAnyValue for {rt} {{ {into} {{ rat_any_object(self) }} {from} {{ v.object::<Self>().cloned() }} }}"));
        }
        for (holder, classes) in self.typed.holders() {
            let arms: Vec<String> = classes
                .iter()
                .filter(|c| !crate::bases::is_copy(c))
                .map(|c| format!("{}::{}(x) => x.into_any(),", holder, escape_rust_type_name(c)))
                .collect();
            let tries: Vec<String> = classes
                .iter()
                .filter(|c| !crate::bases::is_copy(c))
                .map(|c| {
                    let rc = escape_rust_type_name(c);
                    format!("if let Some(x) = v.object::<{}>() {{ return Some({}::{}({})); }}", rc, holder, rc, self.held(c, "x.clone()"))
                })
                .collect();
            lines.push(format!("impl RatAnyValue for {holder} {{ {into} {{ match self {{ {} _ => RatAny::None }} }} {from} {{ {} None }} }}", arms.join(" "), tries.join(" ")));
        }
        for l in lines {
            self.line(&l);
        }
    }

    /// The object in a `RatAny` seen as a `class`, after `isinstance`.
    fn emit_any_views(&mut self) {
        let classes: std::collections::BTreeSet<String> = self
            .typed
            .narrowed_class
            .values()
            .filter(|(t, c)| *t == Type::Any && self.typed.classes.contains_key(c))
            .map(|(_, c)| c.clone())
            .collect();
        for class in classes {
            let rc = escape_rust_type_name(&class);
            let fail = format!("rat_raise(\"TypeError\", \"not a {}\".to_string())", unmangle_display(&class));
            let mut lines = Vec::new();
            if self.typed.dyn_classes.contains(&class) {
                let to = format!("{}Dyn", rc);
                let subclasses = self.typed.class_descendants.get(&class).into_iter().flatten();
                let (mut reads, mut writes) = (String::new(), String::new());
                for c in std::iter::once(&class).chain(subclasses).filter(|c| !crate::bases::is_copy(c)) {
                    let n = escape_rust_type_name(c);
                    let read = self.held(c, "unsafe { std::ptr::read(p) }");
                    let object = if self.boxed_classes.contains(c) { "*o" } else { "o" };
                    reads.push_str(&format!("if let Some(p) = self.object_ptr::<{n}>() {{ return RatView::new({to}::{n}({read})); }} "));
                    writes.push_str(&format!("if let Some(p) = self.object_ptr::<{n}>() {{ return RatAnyViewMut {{ value: std::mem::ManuallyDrop::new({to}::{n}({read})), back: std::boxed::Box::new(move |v| if let {to}::{n}(o) = v {{ unsafe {{ std::ptr::write(p, {object}) }} }}) }}; }} "));
                }
                lines.push(format!("fn __rat_as_{rc}(&self) -> RatView<'_, {to}> {{ {reads} {fail} }}"));
                lines.push(format!("fn __rat_as_{rc}_mut(&mut self) -> RatAnyViewMut<{to}> {{ {writes} {fail} }}"));
            } else {
                lines.push(format!("fn __rat_as_{rc}(&self) -> &{rc} {{ self.object::<{rc}>().unwrap_or_else(|| {fail}) }}"));
                lines.push(format!("fn __rat_as_{rc}_mut(&mut self) -> &mut {rc} {{ match self.object_ptr::<{rc}>() {{ Some(p) => unsafe {{ &mut *p }}, None => {fail} }} }}"));
            }
            self.line("impl RatAny {");
            for l in &lines {
                self.line(l);
            }
            self.line("}");
        }
    }

    /// Methods that see a value of a base class or protocol as one of its classes,
    /// for the uses of a variable after `isinstance`.
    fn emit_class_views(&mut self) {
        let mut views: Vec<(String, &str, &String)> = Vec::new();
        for (ty, class) in self.typed.narrowed_class.values() {
            match ty {
                Type::Class(c) => views.push((c.clone(), "Dyn", class)),
                Type::Protocol(p) => views.push((p.clone(), "ProtoDyn", class)),
                _ => {}
            }
        }
        views.sort();
        views.dedup();
        for (from, kind, class) in views {
            let rc = escape_rust_type_name(class);
            let from = format!("{}{}", escape_rust_type_name(&from), kind);
            let fail = format!("_ => rat_raise(\"TypeError\", \"not a {}\".to_string())", class);
            let lines = if self.typed.dyn_classes.contains(class) {
                // Another enum holds `class` and its subclasses, so the object is moved into
                // one for as long as it is in use.
                let to = format!("{}Dyn", rc);
                let subclasses = self.typed.class_descendants.get(class).into_iter().flatten();
                let arms: Vec<String> = std::iter::once(class)
                    .chain(subclasses)
                    .map(|c| {
                        let c = escape_rust_type_name(c);
                        format!("{from}::{c}(__rat_o) => {to}::{c}(unsafe {{ std::ptr::read(__rat_o) }}),")
                    })
                    .collect();
                let arms = arms.join(" ");
                vec![
                    format!("fn __rat_as_{rc}(&self) -> RatView<'_, {to}> {{"),
                    "    // SAFETY: the view never drops the copy, and it borrows `self`.".into(),
                    format!("    RatView::new(match self {{ {arms} {fail} }})"),
                    "}".into(),
                    format!("fn __rat_as_{rc}_mut(&mut self) -> RatViewMut<'_, {from}, {to}> {{"),
                    "    // SAFETY: nothing uses `self` until the view writes the object back.".into(),
                    format!("    let __rat_v = match &*self {{ {arms} {fail} }};"),
                    "    RatViewMut::new(self, __rat_v)".into(),
                    "}".into(),
                ]
            } else {
                let deref = if self.boxed_classes.contains(class) { "**" } else { "*" };
                vec![
                    format!("fn __rat_as_{rc}(&self) -> &{rc} {{"),
                    format!("    match self {{ {from}::{rc}(__rat_o) => &{deref}__rat_o, {fail} }}"),
                    "}".into(),
                    format!("fn __rat_as_{rc}_mut(&mut self) -> &mut {rc} {{"),
                    format!("    match self {{ {from}::{rc}(__rat_o) => &mut {deref}__rat_o, {fail} }}"),
                    "}".into(),
                ]
            };
            self.line(&format!("impl {} {{", from));
            self.indent += 1;
            for l in lines {
                self.line(&l);
            }
            self.indent -= 1;
            self.line("}");
            self.out.push('\n');
        }
    }

    /// How the enums for "this class or a subclass" and for protocols hold an object.
    fn held_type(&self, class: &str) -> String {
        let rc = escape_rust_type_name(class);
        if self.boxed_classes.contains(class) {
            format!("std::boxed::Box<{}>", rc)
        } else {
            rc
        }
    }

    pub fn held(&self, class: &str, val: &str) -> String {
        if self.boxed_classes.contains(class) {
            format!("std::boxed::Box::new({})", val)
        } else {
            val.to_string()
        }
    }

    /// The versions of the method `key` to write: what to add to its name, and the return type.
    fn versions(&self, key: &str, ret: &Type) -> Vec<(&'static str, String)> {
        let plain = match ret {
            Type::None => String::new(),
            ret => format!(" -> {}", self.rt(ret)),
        };
        let mut out = vec![("", plain)];
        if self.raising.fns.contains(key) {
            out.push((RETURNS_ERR, format!(" -> Result<{}, RatPayload>", self.rt(ret))));
        }
        out
    }

    fn emit_dyn_enum(&mut self, cname: &str) {
        let rc = escape_rust_type_name(cname);
        let enum_name = format!("{}Dyn", rc);
        let descs = self
            .typed
            .class_descendants
            .get(cname)
            .cloned()
            .unwrap_or_default();
        let mut variants = vec![cname.to_string()];
        variants.extend(descs.iter().cloned());

        self.line(&self.derives(cname));
        self.line(&format!("enum {} {{", enum_name));
        self.indent += 1;
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("{}({}),", rv, self.held_type(v)));
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');
        self.emit_compare_impls(cname, &enum_name, "");

        // Default
        self.line(&format!("impl Default for {} {{", enum_name));
        self.indent += 1;
        self.line("fn default() -> Self {");
        self.indent += 1;
        let first = self.held(cname, &format!("{}::default()", rc));
        self.line(&format!("{}::{}({})", enum_name, rc, first));
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // RatShow
        self.line(&format!("impl RatShow for {} {{", enum_name));
        self.indent += 1;
        self.line("fn rat_repr(&self) -> String {");
        self.indent += 1;
        self.line("match self {");
        self.indent += 1;
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("{}::{}(__rat_o) => __rat_o.rat_repr(),", enum_name, rv));
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.line("fn rat_str(&self) -> String {");
        self.indent += 1;
        self.line("match self {");
        self.indent += 1;
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("{}::{}(__rat_o) => __rat_o.rat_str(),", enum_name, rv));
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        if self.typed.is_raisable(&Type::Class(cname.to_string())) {
            let arms: String = variants
                .iter()
                .map(|v| format!("            {}::{}(__rat_o) => __rat_o.rat_exc(),\n", enum_name, escape_rust_type_name(v)))
                .collect();
            let tests: String = variants
                .iter()
                .map(|v| format!("        if let Some(o) = exc.data.get::<{}>() {{ return o.into(); }}\n", escape_rust_type_name(v)))
                .collect();
            self.line(&format!(
                "impl RatIntoExc for {0} {{
    fn rat_exc(self) -> RatException {{
        match self {{
{1}        }}
    }}
}}
impl {0} {{
    fn rat_of(exc: &RatException) -> Self {{
{2}        Self::default()
    }}
}}
",
                enum_name, arms, tests
            ));
        }

        // From<VariantStruct> for CDyn
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("impl From<{}> for {} {{", rv, enum_name));
            self.indent += 1;
            self.line(&format!("fn from(__rat_o: {}) -> Self {{", rv));
            self.indent += 1;
            self.line(&format!("{}::{}({})", enum_name, rv, self.held(v, "__rat_o")));
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }

        // From<DescDyn> for CDyn
        for d in &descs {
            if !self.typed.dyn_classes.contains(d) {
                continue;
            }
            let rd = escape_rust_type_name(d);
            let d_enum = format!("{}Dyn", rd);
            let d_descs = self
                .typed
                .class_descendants
                .get(d)
                .cloned()
                .unwrap_or_default();
            let mut d_variants = vec![d.clone()];
            d_variants.extend(d_descs);
            self.line(&format!("impl From<{}> for {} {{", d_enum, enum_name));
            self.indent += 1;
            self.line(&format!("fn from(__rat_o: {}) -> Self {{", d_enum));
            self.indent += 1;
            self.line("match __rat_o {");
            self.indent += 1;
            for dv in &d_variants {
                let rdv = escape_rust_type_name(dv);
                self.line(&format!(
                    "{}::{}(__rat_x) => {}::{}(__rat_x),",
                    d_enum, rdv, enum_name, rdv
                ));
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.out.push('\n');

        // Field getters and dynamic dispatch methods.
        let cinfo = self.typed.classes.get(cname).unwrap().clone();
        self.line(&format!("impl {} {{", enum_name));
        self.indent += 1;
        for f in &cinfo.fields {
            let rf = escape_rust_ident(&f.name);
            let getter = &&f.name;
            let rty = self.rt(&f.ty);
            self.line(&format!("fn __rat_get_{}(&self) -> &{} {{", getter, rty));
            self.indent += 1;
            self.line("match self {");
            self.indent += 1;
            for v in &variants {
                let rv = escape_rust_type_name(v);
                self.line(&format!(
                    "{}::{}(__rat_o) => &__rat_o.{},",
                    enum_name, rv, rf
                ));
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");

            self.line(&format!("fn __rat_get_{}_mut(&mut self) -> &mut {} {{", getter, rty));
            self.indent += 1;
            self.line("match self {");
            self.indent += 1;
            for v in &variants {
                let rv = escape_rust_type_name(v);
                self.line(&format!(
                    "{}::{}(__rat_o) => &mut __rat_o.{},",
                    enum_name, rv, rf
                ));
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }

        for mname in &cinfo.methods {
            if mname == "__init__" || mname.starts_with("__rat_super_") {
                continue;
            }
            let key = format!("{}::{}", cname, mname);
            let Some(sig) = self.typed.func_sigs.get(&key).cloned() else {
                continue;
            };
            let mut params = vec![if sig.self_mut {
                "&mut self".to_string()
            } else {
                "&self".to_string()
            }];
            let mut arg_names = Vec::new();
            for (i, p) in sig.params.iter().enumerate() {
                let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                let rn = escape_rust_ident(&p.name);
                let rty = self.rt(&p.ty);
                match mode {
                    ParamMode::Owned => params.push(format!("{}: {}", rn, rty)),
                    ParamMode::Borrow => params.push(format!("{}: &{}", rn, rty)),
                    ParamMode::BorrowMut => params.push(format!("{}: &mut {}", rn, rty)),
                }
                arg_names.push(rn);
            }
            for (suffix, ret_str) in self.versions(&key, &sig.ret) {
                let method = format!("{}{}", escape_rust_ident(mname), suffix);
                self.line(&format!("fn {}({}){} {{", method, params.join(", "), ret_str));
                self.indent += 1;
                self.line("match self {");
                self.indent += 1;
                for v in &variants {
                    let rv = escape_rust_type_name(v);
                    self.line(&format!(
                        "{}::{}(__rat_o) => __rat_o.{}({}),",
                        enum_name,
                        rv,
                        method,
                        arg_names.join(", ")
                    ));
                }
                self.indent -= 1;
                self.line("}");
                self.indent -= 1;
                self.line("}");
            }
        }
        self.indent -= 1;
        self.line("}");
    }

    fn format_type_params_decl(&self, tps: &[TypeParam]) -> String {
        if tps.is_empty() {
            return String::new();
        }
        let bounds: Vec<String> = tps
            .iter()
            .map(|tp| {
                if let Some((HASHABLE, _)) = tp.bound.as_ref().map(|(b, s)| (b.as_str(), s)) {
                    format!(
                        "{}: Clone + Default + PartialEq + PartialOrd + RatShow + std::fmt::Debug + Send + Sync + 'static + std::hash::Hash + Eq + Ord",
                        tp.name
                    )
                } else if let Some((b, _)) = tp.bound.as_ref().filter(|(b, _)| !b.starts_with(crate::modules::ORDER)) {
                    format!(
                        "{}: Clone + Default + PartialEq + PartialOrd + RatShow + std::fmt::Debug + Send + Sync + 'static + {}_Trait",
                        tp.name,
                        escape_rust_type_name(b)
                    )
                } else {
                    format!(
                        "{}: Clone + Default + PartialEq + PartialOrd + RatShow + std::fmt::Debug + Send + Sync + 'static",
                        tp.name
                    )
                }
            })
            .collect();
        format!("<{}>", bounds.join(", "))
    }

    fn format_type_params_use(&self, tps: &[TypeParam]) -> String {
        if tps.is_empty() {
            return String::new();
        }
        let names: Vec<&str> = tps.iter().map(|tp| tp.name.as_str()).collect();
        format!("<{}>", names.join(", "))
    }

    fn emit_protocol(&mut self, pname: &str) {
        let Some(pinfo) = self.typed.protocols.get(pname).cloned() else {
            return;
        };
        let rp = escape_rust_type_name(pname);
        let trait_name = format!("{}_Trait", rp);
        let enum_name = format!("{}ProtoDyn", rp);
        let impls = self
            .typed
            .protocol_impls
            .get(pname)
            .cloned()
            .unwrap_or_default();

        // Emit trait definition.
        self.line(&format!(
            "trait {}: Clone + RatShow + std::fmt::Debug {{",
            trait_name
        ));
        self.indent += 1;
        for pm in &pinfo.methods {
            let mut params = vec![if pm.self_mut {
                "&mut self".to_string()
            } else {
                "&self".to_string()
            }];
            for (i, p) in pm.params.iter().enumerate() {
                let mode = pm.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                let rn = escape_rust_ident(&p.name);
                let rty = self.rt(&p.ty);
                match mode {
                    ParamMode::Owned => params.push(format!("{}: {}", rn, rty)),
                    ParamMode::Borrow => params.push(format!("{}: &{}", rn, rty)),
                    ParamMode::BorrowMut => params.push(format!("{}: &mut {}", rn, rty)),
                }
            }
            let key = format!("{}::{}", pname, pm.name);
            for (suffix, ret_str) in self.versions(&key, &pm.ret) {
                let method = format!("{}{}", escape_rust_ident(&pm.name), suffix);
                self.line(&format!("fn {}({}){};", method, params.join(", "), ret_str));
            }
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // Emit impl P_Trait for every conforming concrete class (and CDyn if dyn).
        for cname in &impls {
            let rc = escape_rust_type_name(cname);
            let targets: Vec<String> = if self.typed.dyn_classes.contains(cname) {
                vec![rc.clone(), format!("{}Dyn", rc)]
            } else {
                vec![rc.clone()]
            };
            for target in targets {
                self.line(&format!("impl {} for {} {{", trait_name, target));
                self.indent += 1;
                for pm in &pinfo.methods {
                    let mut params = vec![if pm.self_mut {
                        "&mut self".to_string()
                    } else {
                        "&self".to_string()
                    }];
                    let mut arg_names = Vec::new();
                    for (i, p) in pm.params.iter().enumerate() {
                        let mode = pm.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                        let rn = escape_rust_ident(&p.name);
                        let rty = self.rt(&p.ty);
                        match mode {
                            ParamMode::Owned => params.push(format!("{}: {}", rn, rty)),
                            ParamMode::Borrow => params.push(format!("{}: &{}", rn, rty)),
                            ParamMode::BorrowMut => params.push(format!("{}: &mut {}", rn, rty)),
                        }
                        arg_names.push(rn);
                    }
                    let key = format!("{}::{}", pname, pm.name);
                    for (suffix, ret_str) in self.versions(&key, &pm.ret) {
                        let method = format!("{}{}", escape_rust_ident(&pm.name), suffix);
                        self.line(&format!("fn {}({}){} {{", method, params.join(", "), ret_str));
                        self.indent += 1;
                        let args: Vec<&str> =
                            std::iter::once("self").chain(arg_names.iter().map(|a| a.as_str())).collect();
                        self.line(&format!("{}::{}({})", target, method, args.join(", ")));
                        self.indent -= 1;
                        self.line("}");
                    }
                }
                self.indent -= 1;
                self.line("}");
            }
        }
        self.out.push('\n');

        // Emit flat enum {P}ProtoDyn for dynamic dispatch when stored as a Protocol type.
        self.line("#[derive(Clone, Debug, PartialEq, PartialOrd)]");
        self.line(&format!("enum {} {{", enum_name));
        self.indent += 1;
        self.line("__RatEmpty,");
        for cname in &impls {
            let rc = escape_rust_type_name(cname);
            self.line(&format!("{}({}),", rc, self.held_type(cname)));
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        self.line(&format!("impl Default for {} {{", enum_name));
        self.indent += 1;
        self.line("fn default() -> Self { Self::__RatEmpty }");
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        self.line(&format!("impl RatShow for {} {{", enum_name));
        self.indent += 1;
        self.line("fn rat_repr(&self) -> String {");
        self.indent += 1;
        self.line("match self {");
        self.indent += 1;
        self.line(&format!(
            "{}::__RatEmpty => String::from(\"<Protocol>\"),",
            enum_name
        ));
        for cname in &impls {
            let rc = escape_rust_type_name(cname);
            self.line(&format!(
                "{}::{}(__rat_o) => __rat_o.rat_repr(),",
                enum_name, rc
            ));
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.line("fn rat_str(&self) -> String {");
        self.indent += 1;
        self.line("match self {");
        self.indent += 1;
        self.line(&format!(
            "{}::__RatEmpty => String::from(\"<Protocol>\"),",
            enum_name
        ));
        for cname in &impls {
            let rc = escape_rust_type_name(cname);
            self.line(&format!(
                "{}::{}(__rat_o) => __rat_o.rat_str(),",
                enum_name, rc
            ));
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // From<C> and From<CDyn> impls.
        for cname in &impls {
            let rc = escape_rust_type_name(cname);
            self.line(&format!("impl From<{}> for {} {{", rc, enum_name));
            self.indent += 1;
            self.line(&format!(
                "fn from(__rat_o: {}) -> Self {{ {}::{}({}) }}",
                rc,
                enum_name,
                rc,
                self.held(cname, "__rat_o")
            ));
            self.indent -= 1;
            self.line("}");
            if self.typed.dyn_classes.contains(cname) {
                let d_enum = format!("{}Dyn", rc);
                let descs = self
                    .typed
                    .class_descendants
                    .get(cname)
                    .cloned()
                    .unwrap_or_default();
                let mut variants = vec![cname.clone()];
                variants.extend(descs);
                self.line(&format!("impl From<{}> for {} {{", d_enum, enum_name));
                self.indent += 1;
                self.line(&format!("fn from(__rat_o: {}) -> Self {{", d_enum));
                self.indent += 1;
                self.line("match __rat_o {");
                self.indent += 1;
                for v in &variants {
                    let rv = escape_rust_type_name(v);
                    if impls.contains(v) {
                        self.line(&format!(
                            "{}::{}(__rat_x) => {}::{}(__rat_x),",
                            d_enum, rv, enum_name, rv
                        ));
                    } else {
                        self.line(&format!(
                            "{}::{}(_) => {}::__RatEmpty,",
                            d_enum, rv, enum_name
                        ));
                    }
                }
                self.indent -= 1;
                self.line("}");
                self.indent -= 1;
                self.line("}");
                self.indent -= 1;
                self.line("}");
            }
        }
        self.out.push('\n');

        // Implement P_Trait for PProtoDyn.
        self.line(&format!("impl {} for {} {{", trait_name, enum_name));
        self.indent += 1;
        for pm in &pinfo.methods {
            let mut params = vec![if pm.self_mut {
                "&mut self".to_string()
            } else {
                "&self".to_string()
            }];
            let mut arg_names = Vec::new();
            for (i, p) in pm.params.iter().enumerate() {
                let mode = pm.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                let rn = escape_rust_ident(&p.name);
                let rty = self.rt(&p.ty);
                match mode {
                    ParamMode::Owned => params.push(format!("{}: {}", rn, rty)),
                    ParamMode::Borrow => params.push(format!("{}: &{}", rn, rty)),
                    ParamMode::BorrowMut => params.push(format!("{}: &mut {}", rn, rty)),
                }
                arg_names.push(rn);
            }
            let key = format!("{}::{}", pname, pm.name);
            for (suffix, ret_str) in self.versions(&key, &pm.ret) {
                let method = format!("{}{}", escape_rust_ident(&pm.name), suffix);
                self.line(&format!("fn {}({}){} {{", method, params.join(", "), ret_str));
                self.indent += 1;
                self.line("match self {");
                self.indent += 1;
                self.line(&format!("{}::__RatEmpty => unreachable!(),", enum_name));
                for cname in &impls {
                    self.line(&format!(
                        "{}::{}(__rat_o) => __rat_o.{}({}),",
                        enum_name,
                        escape_rust_type_name(cname),
                        method,
                        arg_names.join(", ")
                    ));
                }
                self.indent -= 1;
                self.line("}");
                self.indent -= 1;
                self.line("}");
            }
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_enum(&mut self, e: &EnumDef) {
        let ename = escape_rust_type_name(&e.name);
        let einfo = self.typed.enums.get(&e.name).unwrap().clone();
        let tp_decl = self.format_type_params_decl(&einfo.type_params);
        let tp_use = self.format_type_params_use(&einfo.type_params);

        self.line(&self.derives(&e.name));
        self.line(&format!("enum {}{} {{", ename, tp_decl));
        self.indent += 1;
        for v in &einfo.variants {
            let rv = escape_rust_ident(&v.name);
            if v.fields.is_empty() {
                self.line(&format!("{},", rv));
            } else {
                let ftys: Vec<String> = v
                    .fields
                    .iter()
                    .map(|(_, ty, is_boxed)| {
                        let rt = self.rt(ty);
                        if *is_boxed {
                            format!("std::boxed::Box<{}>", rt)
                        } else {
                            rt
                        }
                    })
                    .collect();
                self.line(&format!("{}({}),", rv, ftys.join(", ")));
            }
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // Manual Default using a variant that doesn't need another value of this enum.
        if let Some(dv) = einfo.variants.get(einfo.default_variant) {
            self.line(&format!(
                "impl{} Default for {}{} {{",
                tp_decl, ename, tp_use
            ));
            self.indent += 1;
            self.line("fn default() -> Self {");
            self.indent += 1;
            let rv = escape_rust_ident(&dv.name);
            if dv.fields.is_empty() {
                self.line(&format!("Self::{}", rv));
            } else {
                let defs: Vec<String> = dv
                    .fields
                    .iter()
                    .map(|(_, _, b)| {
                        if *b {
                            "std::boxed::Box::new(Default::default())".to_string()
                        } else {
                            "Default::default()".to_string()
                        }
                    })
                    .collect();
                self.line(&format!("Self::{}({})", rv, defs.join(", ")));
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
            self.out.push('\n');
        }

        self.emit_compare_impls(&e.name, &format!("{}{}", ename, tp_use), &tp_decl);

        // Methods
        if !e.methods.is_empty() {
            self.line(&format!("impl{} {}{} {{", tp_decl, ename, tp_use));
            self.indent += 1;
            for m in &e.methods {
                let key = format!("{}::{}", e.name, m.name);
                self.emit_func(m, &key, Some(&e.name));
                self.out.push('\n');
            }
            self.indent -= 1;
            self.line("}");
            self.out.push('\n');
        }

        // RatShow
        self.line(&format!(
            "impl{} RatShow for {}{} {{",
            tp_decl, ename, tp_use
        ));
        self.indent += 1;
        self.line("fn rat_repr(&self) -> String {");
        self.indent += 1;
        let disp_ename = crate::types::unmangle_display(&e.name);
        // Python shows these as `<Color.RED: 1>` inside a list.
        let has_values = e.variants.iter().all(|v| v.value.as_ref().and_then(crate::enums::shown).is_some());
        if self.typed.has_method(&e.name, "__repr__") {
            self.line("return self.__repr__();");
        }
        self.line("match self {");
        self.indent += 1;
        for v in &einfo.variants {
            let rv = escape_rust_ident(&v.name);
            if v.fields.is_empty() {
                let value = e.variants.iter().find(|d| d.name == v.name).and_then(|d| crate::enums::shown(d.value.as_ref()?));
                let text = match value {
                    Some(value) if has_values => format!("<{}.{}: {}>", disp_ename, v.name, value),
                    _ => format!("{}.{}", disp_ename, v.name),
                };
                self.line(&format!("Self::{} => {:?}.to_string(),", rv, text));
            } else {
                let binds: Vec<String> = (0..v.fields.len())
                    .map(|i| format!("__f{}", i))
                    .collect();
                let parts: Vec<String> = v
                    .fields
                    .iter()
                    .enumerate()
                    .map(|(i, (_, _, b))| {
                        if *b {
                            format!("(&**__f{}).rat_repr()", i)
                        } else {
                            format!("__f{}.rat_repr()", i)
                        }
                    })
                    .collect();
                self.line(&format!(
                    "Self::{}({}) => format!(\"{}.{}{{}}\", format!(\"({{}})\", [{}].join(\", \"))),",
                    rv,
                    binds.join(", "),
                    disp_ename,
                    v.name,
                    parts.join(", ")
                ));
            }
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        if einfo.has_str {
            self.line("fn rat_str(&self) -> String { self.__str__() }");
        } else if has_values && !self.typed.has_method(&e.name, "__repr__") {
            let arms = e.variants.iter().map(|v| {
                format!("Self::{} => {:?}.to_string(),", escape_rust_ident(&v.name), format!("{}.{}", disp_ename, v.name))
            });
            let arms = arms.collect::<Vec<_>>().join(" ");
            self.line(&format!("fn rat_str(&self) -> String {{ match self {{ {} }} }}", arms));
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_class(&mut self, c: &ClassDef) {
        let cname = escape_rust_type_name(&c.name);
        let cinfo = self.typed.classes.get(&c.name).unwrap().clone();
        let tp_decl = self.format_type_params_decl(&cinfo.type_params);
        let tp_use = self.format_type_params_use(&cinfo.type_params);

        let is_shared = self.typed.shared.contains(&c.name);
        // The struct with the fields.
        let object = if is_shared { format!("{}{}", cname, SHARED_OBJECT) } else { cname.clone() };
        if is_shared {
            self.line(&format!("type {}{} = RatShared<{}{}>;", cname, tp_use, object, tp_use));
            self.line("#[derive(Clone, PartialEq, PartialOrd)]");
        } else {
            self.line(&self.derives(&c.name));
        }
        self.line(&format!("struct {}{} {{", object, tp_decl));
        self.indent += 1;
        for f in &cinfo.fields {
            self.line(&format!(
                "{}: {},",
                escape_rust_ident(&f.name),
                self.rt(&f.ty)
            ));
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // Default impl using optional field default expressions.
        let empty_ctx = FnCtx::empty();
        self.line(&format!("impl{} Default for {}{} {{", tp_decl, object, tp_use));
        self.indent += 1;
        self.line("fn default() -> Self {");
        self.indent += 1;
        self.line("Self {");
        self.indent += 1;
        for f in &cinfo.fields {
            // This is for variables without a value yet, so it must not run anything.
            let default = f.default.as_ref().filter(|d| {
                let mut runs = crate::defaults::default_read(d).is_some();
                d.walk(&mut |e| runs |= matches!(e.kind, ExprKind::Call { .. }));
                !runs
            });
            let val = if let Some(d) = default {
                self.emit_value_coerced(d, Some(&f.ty), &empty_ctx)
            } else {
                "Default::default()".to_string()
            };
            self.line(&format!("{}: {},", escape_rust_ident(&f.name), val));
        }
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        self.emit_compare_impls(&c.name, &format!("{}{}", cname, tp_use), &tp_decl);
        if is_shared {
            self.emit_shared_compare(c, &format!("{}{}", cname, tp_use), &tp_decl);
        }

        if c.exc_base.is_some() {
            self.line(&format!(
                "impl RatIntoExc for {cname} {{
    fn rat_exc(self) -> RatException {{
        let mut exc = RatException::new({name:?}, self.rat_str());
        exc.shown = Some(self.rat_repr());
        exc.data = RatExcData::new(self);
        exc
    }}
}}
impl {cname} {{
    fn rat_of(exc: &RatException) -> Self {{
        exc.data.get::<Self>().unwrap_or_default()
    }}
}}
",
                cname = cname,
                name = c.name
            ));
        }

        // RatShow impl.
        let disp_name = crate::types::unmangle_display(&c.name);
        self.line(&format!("impl{} RatShow for {}{} {{", tp_decl, cname, tp_use));
        self.indent += 1;
        let has_repr = self.typed.has_method(&c.name, "__repr__");
        if has_repr {
            self.line("fn rat_repr(&self) -> String { self.__repr__() }");
            if cinfo.has_str {
                self.line("fn rat_str(&self) -> String { self.__str__() }");
            }
        } else if cinfo.has_str {
            self.line("fn rat_repr(&self) -> String {");
            self.indent += 1;
            self.line("self.__str__()");
            self.indent -= 1;
            self.line("}");
        } else {
            self.line("fn rat_repr(&self) -> String {");
            self.indent += 1;
            if is_shared {
                self.line("let Some(_shown) = self.rat_show() else { return \"...\".to_string() };");
            }
            if cinfo.fields.is_empty() {
                self.line(&format!("format!(\"{}()\")", disp_name));
            } else {
                let mut parts = Vec::new();
                for f in &cinfo.fields {
                    parts.push(format!(
                        "format!(\"{}={{}}\", self.{}.rat_repr())",
                        f.name,
                        escape_rust_ident(&f.name)
                    ));
                }
                self.line(&format!(
                    "format!(\"{}({{}})\", [{}].join(\", \"))",
                    disp_name,
                    parts.join(", ")
                ));
            }
            self.indent -= 1;
            self.line("}");
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // Methods impl block.
        if !c.methods.is_empty() {
            self.line(&format!("impl{} {}{} {{", tp_decl, cname, tp_use));
            self.indent += 1;
            for m in &c.methods {
                let key = format!("{}::{}", c.name, m.name);
                self.emit_func(m, &key, Some(&c.name));
                self.out.push('\n');
            }
            if cinfo.has_init {
                let init_key = format!("{}::__init__", c.name);
                let init_sig = self.typed.func_sigs.get(&init_key).unwrap();
                self.emit_new(&init_key, init_sig, None);
                for param in 0..init_sig.params.len() {
                    if self.giving.versions.contains_key(&(init_key.clone(), param)) {
                        self.emit_new(&init_key, init_sig, Some(param));
                    }
                }
            }
            self.indent -= 1;
            self.line("}");
        }
    }

    /// Emits the functions that make an object with `__init__`, or with its version for the
    /// parameter `lent`.
    fn emit_new(&mut self, key: &str, sig: &FuncSig, lent: Option<usize>) {
        let mut params = Vec::new();
        let mut args = Vec::new();
        for (i, p) in sig.params.iter().enumerate() {
            let rname = escape_rust_ident(&p.name);
            let by = match sig.param_modes.get(i) {
                _ if lent == Some(i) => "&mut ",
                Some(ParamMode::Borrow) => "&",
                Some(ParamMode::BorrowMut) => "&mut ",
                _ => "",
            };
            params.push(format!("{}: {}{}", rname, by, self.rt(&p.ty)));
            args.push(rname);
        }
        let version = lent.map(version_suffix).unwrap_or_default();
        let (params, args) = (params.join(", "), args.join(", "));
        let is_shared = sig.class_name.as_ref().is_some_and(|c| self.typed.shared.contains(c));
        let object = if is_shared { "rat_share(Default::default())" } else { "Self::default()" };
        self.line(&format!("fn __rat_new{}({}) -> Self {{", version, params));
        self.line(&format!("    let mut __rat_obj: Self = {};", object));
        self.line(&format!("    __rat_obj.__init__{}({});", version, args));
        self.line("    __rat_obj");
        self.line("}");
        if self.raising.fns.contains(key) {
            self.line(&format!(
                "fn __rat_new{}{}({}) -> Result<Self, RatPayload> {{",
                version, RETURNS_ERR, params
            ));
            self.line(&format!("    let mut __rat_obj: Self = {};", object));
            self.line(&format!("    __rat_obj.__init__{}{}({})?;", version, RETURNS_ERR, args));
            self.line("    Ok(__rat_obj)");
            self.line("}");
        }
    }

    fn emit_func(&mut self, f: &FnDef, sig_key: &str, class_name: Option<&str>) {
        let sig = self.typed.func_sigs.get(sig_key).unwrap();
        let mut ctx = FnCtx::from_sig(sig);
        // These run for each `d[k]`, so they can't copy the dict.
        ctx.gives_self = matches!(sig_key, "collections__defaultdict::slot" | "collections__Counter::slot");
        let lent = self.version.as_ref().map(|(_, param)| *param);
        if let Some(param) = lent {
            ctx.param_modes.insert(sig.params[param].name.clone(), ParamMode::BorrowMut);
        }
        self.stored_params.clear();
        let needs_stack_check = self.typed.recursive_fns.contains(sig_key);
        self.tmp_counter = 0;
        self.last_loc = ("", 0);
        self.last_line = ("", 0);
        self.rebound_params = self.typed.rebound_params.get(sig_key).cloned().unwrap_or_default();

        let mut params = Vec::new();
        if sig.has_self {
            if sig.self_mut {
                params.push("&mut self".to_string());
            } else {
                params.push("&self".to_string());
            }
        }
        for (i, p) in sig.params.iter().enumerate() {
            let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
            let rname = escape_rust_ident(&p.name);
            let rty = self.rt(&p.ty);
            match mode {
                _ if lent == Some(i) => params.push(format!("mut {}: &mut {}", rname, rty)),
                ParamMode::Owned => params.push(format!("mut {}: {}", rname, rty)),
                ParamMode::Borrow => params.push(format!("mut {}: &{}", rname, rty)),
                ParamMode::BorrowMut if sig.is_async => {
                    params.push(format!("mut {}: RatLent<{}>", rname, rty))
                }
                ParamMode::BorrowMut => params.push(format!("mut {}: &mut {}", rname, rty)),
            }
        }
        for name in &sig.needs {
            let by_ref = if sig.is_async { "" } else { "&" };
            params.push(format!("{}: {}{}", escape_rust_ident(name), by_ref, self.shared_type(name)));
        }

        if let Some(param) = lent.filter(|_| giving::is_super_init_key(sig_key)) {
            let rty = self.rt(&sig.params[param].ty);
            params.push(format!("__rat_out: &mut Option<std::boxed::Box<dyn FnOnce(&mut Self) -> {}>>", rty));
        }

        let fn_name = if class_name.is_some() {
            escape_rust_ident(&f.name)
        } else {
            Self::rust_fn_name(&f.name)
        };
        let fn_name = match &self.version {
            Some((_, param)) => fn_name + &version_suffix(*param),
            None => fn_name,
        };
        let fn_name = if self.returns_err { fn_name + RETURNS_ERR } else { fn_name };
        let type_params: Vec<TypeParam> = sig.outer_type_params.iter().chain(&sig.type_params).cloned().collect();
        let generics = self.format_type_params_decl(&type_params);
        let ret_str = if sig.is_async {
            format!(" -> RatTask<{}>", self.rt(&sig.ret))
        } else if self.returns_err {
            let place = if ctx.gives_self { "&mut Self".to_string() } else { self.rt(&sig.ret) };
            format!(" -> Result<{}, RatPayload>", place)
        } else if ctx.gives_self {
            " -> &mut Self".to_string()
        } else if sig.ret == Type::None {
            String::new()
        } else {
            format!(" -> {}", self.rt(&sig.ret))
        };
        self.line(&format!(
            "fn {}{}({}){} {{",
            fn_name,
            generics,
            params.join(", "),
            ret_str
        ));
        self.indent += 1;
        if sig.is_async || sig.is_generator {
            if sig.is_generator {
                for name in sig.needs.iter().map(|n| escape_rust_ident(n)) {
                    self.line(&format!("let {} = std::sync::Arc::clone({});", name, name));
                }
                self.line("RatGen::new(move |__rat_out| async move {");
            } else {
                self.line("RatTask::from_future(async move {");
            }
            self.indent += 1;
            for p in &sig.params {
                if self.rebound_params.contains(&p.name) {
                    let rname = escape_rust_ident(&p.name);
                    self.line(&format!("let mut __rat_lent_{} = {};", p.name, rname));
                    self.line(&format!(
                        "let mut {} = RatParam::new(&mut *__rat_lent_{});",
                        rname, p.name
                    ));
                }
            }
            self.emit_shared(f, sig, class_name);
            self.emit_hoisted_locals(f.id, &ctx);
            self.emit_frame(f, sig_key, &ctx);
            self.line("'rat_body: {");
            self.indent += 1;
            if needs_stack_check {
                self.line("rat_stack_check();");
            }
            self.emit_block(&f.body, &ctx);
            if ctx.ret_ty == Type::None {
                self.line("()");
            } else if matches!(sig.ret, Type::Optional(_)) {
                self.line("None");
            } else {
                self.line("unreachable!()");
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("})");
        } else {
            if needs_stack_check {
                self.line("rat_stack_check();");
                // Keep a frame for every call. Otherwise Rust can turn `return f(n)` into a
                // loop, and endless recursion would hang instead of being a RecursionError.
                self.line("let __rat_frame = 0u8;");
                self.line("std::hint::black_box(&__rat_frame);");
            }
            for p in &sig.params {
                if !self.rebound_params.contains(&p.name) {
                    continue;
                }
                let rname = escape_rust_ident(&p.name);
                self.line(&format!("let mut {} = RatParam::new({});", rname, rname));
            }
            self.emit_shared(f, sig, class_name);
            self.emit_hoisted_locals(f.id, &ctx);
            self.emit_frame(f, sig_key, &ctx);
            self.emit_block(&f.body, &ctx);
            if self.returns_err && matches!(sig.ret, Type::Optional(_) | Type::None) {
                self.line("return Ok(Default::default());");
            } else if matches!(sig.ret, Type::Optional(_)) {
                self.line("return None;");
            } else if sig.ret != Type::None {
                self.line("unreachable!();");
            }
        }
        self.indent -= 1;
        self.line("}");
        self.rebound_params.clear();
        self.char_vars.clear();
        self.moved_vars.clear();
        self.stored_params.clear();
        if self.raising.fns.contains(sig_key) && !self.returns_err {
            self.returns_err = true;
            self.emit_func(f, sig_key, class_name);
            self.returns_err = false;
        }
        if self.version.is_none() && !self.returns_err {
            for param in 0..sig.params.len() {
                let version = (sig_key.to_string(), param);
                if self.giving.versions.contains_key(&version) {
                    self.version = Some(version);
                    self.emit_func(f, sig_key, class_name);
                    self.version = None;
                }
            }
        }
    }
}

/// Arithmetic with `int | float` values.
const UNION_NUMBERS: &str = "\
impl RatUnion {
    #[inline(always)]
    fn rat_number(op: &str, a: Self, b: Self) -> Self {
        match (a, b) {
            (Self::V_int(a), Self::V_int(b)) => match op {
                \"+\" => Self::V_int((a) + (b)),
                \"-\" => Self::V_int((a) - (b)),
                \"*\" => Self::V_int((a) * (b)),
                \"//\" => Self::V_int(rat_floordiv(a, b)),
                \"%\" => Self::V_int(rat_mod(a, b)),
                \"/\" => Self::V_float(INT_DIV),
                _ if b < 0i64 => Self::V_float(rat_fpow(a as f64, b as f64)),
                _ => Self::V_int(rat_ipow(a, b)),
            },
            (a, b) => {
                let (a, b) = (a.number().unwrap_or_default(), b.number().unwrap_or_default());
                Self::V_float(match op {
                    \"+\" => a + b,
                    \"-\" => a - b,
                    \"*\" => a * b,
                    \"//\" => rat_floordiv_f(a, b),
                    \"%\" => rat_mod_f(a, b),
                    \"/\" => rat_div(a, b),
                    _ => rat_fpow(a, b),
                })
            }
        }
    }
    fn rat_abs(self) -> Self {
        match self {
            Self::V_int(x) => Self::V_int((x).abs()),
            x => Self::V_float(x.number().unwrap_or_default().abs()),
        }
    }
    fn rat_round(self) -> i64 {
        match self {
            Self::V_int(x) => x,
            x => rat_float_to_int(rat_round_even(x.number().unwrap_or_default())),
        }
    }
    fn rat_round_to(self, digits: i64) -> Self {
        match self {
            Self::V_int(x) => Self::V_int(rat_round_int_digits(x, digits)),
            x => Self::V_float(rat_round_digits(x.number().unwrap_or_default(), digits)),
        }
    }
    /// Like Python's `sum`, which keeps what rounding of the floats loses.
    fn rat_sum(items: impl Iterator<Item = Self>, start: Self) -> Self {
        let (mut sum, mut lost) = (start, 0.0f64);
        for x in items {
            let (Self::V_float(s), Self::V_float(x)) = (&sum, &x) else {
                sum = if let (Self::V_int(_), Self::V_float(_)) = (&sum, &x) {
                    let s = sum.number().unwrap_or_default();
                    let x = x.number().unwrap_or_default();
                    let next = s + x;
                    lost += if s.abs() >= x.abs() { (s - next) + x } else { (x - next) + s };
                    Self::V_float(next)
                } else {
                    Self::rat_number(\"+\", sum, x)
                };
                continue;
            };
            let next = *s + *x;
            lost += if s.abs() >= x.abs() { (*s - next) + *x } else { (*x - next) + *s };
            sum = Self::V_float(next);
        }
        match sum {
            Self::V_float(s) if lost != 0.0 && lost.is_finite() => Self::V_float(s + lost),
            sum => sum,
        }
    }
}";
