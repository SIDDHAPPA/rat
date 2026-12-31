//! What the debugger needs in the generated program: a `RatFrame` in each function, which knows its
//! variables, and a call of `RatFrame::line` before each statement. See `runtime/debug.rs`.

use crate::ast::*;
use crate::check::ParamMode;
use crate::codegen::expr::short_name;
use crate::codegen::{Codegen, FnCtx, GLOBALS_ID};
use crate::nest::is_shared;
use crate::scope::is_global;
use crate::types::{debugs, escape_rust_ident, unmangle_display, Type};
use std::collections::{BTreeMap, BTreeSet};

/// The lines with statements, by file.
pub type Lines = BTreeMap<String, BTreeSet<usize>>;

/// The builtin function that stops the program.
pub const BREAKPOINT: &str = "breakpoint";

fn shown(name: &str) -> String {
    unmangle_display(&crate::nest::original_names(name))
}

/// Does this program get a debugger?
pub fn has_debugger(program: &Program, typed: &crate::check::Typed) -> bool {
    use crate::check::CallKind;
    debugs() || (!program.items.is_empty() && typed.call_info.values().any(|c| matches!(&c.kind, CallKind::Builtin(f) if f == BREAKPOINT)))
}

fn target_names(target: &Expr, out: &mut Vec<String>) {
    match &target.kind {
        ExprKind::Name(n) => out.push(n.clone()),
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().for_each(|i| target_names(i, out)),
        _ => {}
    }
}

fn pattern_names(p: &Pattern, out: &mut Vec<String>) {
    let mut found = std::collections::HashSet::new();
    crate::modules::collect_pattern_binds(p, &mut found);
    out.extend(found);
}

impl<'a> Codegen<'a> {
    /// The file of `span`, unless it is one of Rat's own modules.
    fn debug_file(&self, span: crate::diagnostics::Span) -> Option<&'a str> {
        let file = self.source_map?.get(span.file).0;
        (self.debugs && span.line > 0 && !file.is_empty() && !file.starts_with('<')).then_some(file)
    }

    fn quoted_names(names: &[String]) -> String {
        let names: Vec<String> = names.iter().map(|n| format!("{:?}", shown(n))).collect();
        format!("&[{}]", names.join(", "))
    }

    /// Starts the frame of a function, after its variables.
    pub fn emit_frame(&mut self, f: &FnDef, sig_key: &str, ctx: &FnCtx) {
        self.has_frame = !self.in_constant && self.debug_file(f.span).is_some();
        self.new_names.clear();
        if !self.has_frame {
            return;
        }
        let sig = &self.typed.func_sigs[sig_key];
        let name = shown(&sig_key.replace("::", "."));
        self.line(&format!("let __rat_here = RatFrame::new({:?}, {});", name, sig.is_async || sig.is_generator));
        let is_shared = f.shares.iter().any(|s| s.param.as_deref() == Some("self"));
        if let (true, Some(class)) = (sig.has_self && !is_shared, &sig.class_name) {
            let look = self.look_fields("v", class, false);
            self.line(&format!("__rat_here.watch(\"self\", true, std::ptr::addr_of!(*self), |v| {{ let d = 0u32; {} }});", look));
        }
        // Those that inner functions use too are in `shares`.
        for p in sig.params.iter().filter(|p| !f.shares.iter().any(|s| s.param.as_ref() == Some(&p.name))) {
            let by_ref = matches!(ctx.param_modes.get(&p.name), Some(ParamMode::Borrow | ParamMode::BorrowMut));
            self.emit_watch(&p.name, &p.ty, if by_ref { "(&**v)" } else { "v" }, true);
        }
        self.emit_watched_locals(f.id, ctx);
        let shared = f.shares.iter().map(|s| &s.name).chain(&sig.needs);
        for name in shared.collect::<BTreeSet<_>>() {
            let ty = self.typed.locals.get(&GLOBALS_ID).and_then(|l| l.get(name)).cloned().unwrap_or(Type::Unknown);
            let look = self.look("v", &ty, "0");
            self.line(&format!("__rat_here.watch_shared({:?}, &{}, |v| {});", shown(name), escape_rust_ident(name), look));
        }
    }

    /// The frame of the statements outside of functions.
    pub fn emit_toplevel_frame(&mut self, id: NodeId, ctx: &FnCtx) {
        self.has_frame = self.debugs;
        self.new_names.clear();
        if !self.debugs {
            return;
        }
        self.line("let __rat_here = RatFrame::new(\"<module>\", false);");
        self.emit_watched_locals(id, ctx);
        let mut globals: Vec<(&String, &Type)> = self.typed.locals.get(&GLOBALS_ID).into_iter().flatten().collect();
        globals.sort_by_key(|(n, _)| *n);
        for (name, ty) in globals.into_iter().filter(|(n, _)| !is_shared(n)) {
            if crate::modules::is_bundled_name(&crate::scope::original_names(name)) {
                continue;
            }
            let look = self.look("v", ty, "0");
            self.line(&format!("__rat_here.watch_global({:?}, &{}, |v| {});", shown(name), escape_rust_ident(name), look));
        }
    }

    fn emit_watched_locals(&mut self, id: NodeId, ctx: &FnCtx) {
        let mut locals: Vec<(&String, &Type)> = self.typed.locals.get(&id).into_iter().flatten().collect();
        locals.sort_by_key(|(n, _)| *n);
        for (name, ty) in locals {
            if !ctx.param_types.contains_key(name) && !is_global(name) && !name.starts_with("__") && !crate::modules::is_bundled_name(name) {
                self.emit_watch(name, ty, "v", false);
            }
        }
    }

    fn emit_watch(&mut self, name: &str, ty: &Type, place: &str, is_set: bool) {
        let look = self.look(place, ty, "0");
        let var = escape_rust_ident(name);
        self.line(&format!("__rat_here.watch({:?}, {}, std::ptr::addr_of!({}), |v| {});", shown(name), is_set, var, look));
    }

    /// Rust code for the text of `v`, a reference to a value of type `ty`. `depth` says how many
    /// objects it is inside of.
    fn look(&self, v: &str, ty: &Type, depth: &str) -> String {
        let has_look = |c: &String| self.looks.contains(c);
        let has_objects = |t: &Type| match t {
            Type::Class(c) => has_look(c),
            Type::Optional(t) => matches!(&**t, Type::Class(c) if has_look(c)),
            _ => false,
        };
        match ty {
            Type::Class(c) if has_look(c) => format!("{}({}, {})", look_name(c), v, depth),
            Type::Optional(t) if has_objects(t) => {
                let item = if self.typed.is_boxed(t) { "&**v" } else { "v" };
                format!("match {} {{ None => \"None\".to_string(), Some(v) => {} }}", v, self.look(item, t, depth))
            }
            Type::List(t) if has_objects(t) => {
                format!("format!(\"[{{}}]\", rat_look_items({0}.iter().map(|v| {1}), {0}.len()))", v, self.look("v", t, depth))
            }
            Type::Dict(k, t) if has_objects(t) => format!(
                "format!(\"{{{{{{}}}}}}\", rat_look_items({0}.iter().map(|(k, v)| format!(\"{{}}: {{}}\", {1}, {2})), {0}.len()))",
                v,
                self.look("k", k, depth),
                self.look("v", t, depth)
            ),
            // Its text waits for the thread that holds it.
            Type::Mutex(_) => "\"<Mutex>\".to_string()".to_string(),
            _ => format!("({}).rat_repr()", v),
        }
    }

    fn look_fields(&self, v: &str, class: &str, is_dyn: bool) -> String {
        let fields = self.typed.classes.get(class).map_or(&[][..], |c| &c.fields);
        let fields: Vec<String> = fields
            .iter()
            .filter(|f| !f.name.starts_with("__"))
            .map(|f| {
                let place = match is_dyn {
                    true => format!("{}.__rat_get_{}()", v, f.name),
                    false => format!("&{}.{}", v, escape_rust_ident(&f.name)),
                };
                format!("({:?}, &|| {{ let v = {}; {} }})", shown(&f.name), place, self.look("v", &f.ty, "d + 1"))
            })
            .collect();
        format!("rat_look_fields({:?}, &[{}])", short_name(class), fields.join(", "))
    }

    /// One function for each class, which shows an object with its fields.
    pub fn emit_looks(&mut self, program: &Program) {
        for item in program.items.iter().filter(|_| self.debugs) {
            if let TopItem::Class(c) = item {
                let is_plain = c.type_params.is_empty() && self.typed.classes.contains_key(&c.name);
                if is_plain && !crate::bases::is_copy(&c.name) && !crate::modules::is_bundled_name(&c.name) {
                    self.looks.insert(c.name.clone());
                }
            }
        }
        for class in self.looks.clone() {
            let ty = self.rt(&Type::Class(class.clone()));
            let is_dyn = self.typed.dyn_classes.contains(&class);
            let body = self.look_fields("v", &class, is_dyn);
            self.line(&format!("fn {}(v: &{}, d: u32) -> String {{", look_name(&class), ty));
            self.line(&format!("    if d > 2 {{ return {:?}.to_string(); }}", format!("{}(...)", short_name(&class))));
            self.line(&format!("    {}", body));
            self.line("}");
        }
    }

    /// Tells the debugger where the program is, and which variables were set before that.
    pub fn emit_debug_line(&mut self, stmt: &Stmt) {
        let is_text = matches!(&stmt.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)));
        let is_code = !is_text && !matches!(stmt.kind, StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..));
        let Some(file) = self.debug_file(stmt.span).filter(|_| self.has_frame && is_code) else { return };
        if self.last_line == (file, stmt.span.line) && self.new_names.is_empty() {
            return;
        }
        self.last_line = (file, stmt.span.line);
        self.debug_lines.entry(file.to_string()).or_default().insert(stmt.span.line);
        let names = std::mem::take(&mut self.new_names);
        self.line(&format!("__rat_here.line({:?}, {}u32, {});", file, stmt.span.line, Self::quoted_names(&names)));
    }

    /// Tells the debugger which variables `stmt` has set.
    pub fn emit_debug_set(&mut self, stmt: &Stmt) {
        let mut names = Vec::new();
        if let (true, StmtKind::Assign { target, .. }) = (self.has_frame, &stmt.kind) {
            target_names(target, &mut names);
        }
        names.retain(|n| !is_global(n));
        if !names.is_empty() {
            self.line(&format!("__rat_here.set({});", Self::quoted_names(&names)));
        }
    }

    /// The block that comes next starts with these variables set.
    pub fn debug_starts_with(&mut self, names: impl IntoIterator<Item = String>) {
        self.last_line = ("", 0);
        if self.has_frame {
            self.new_names = names.into_iter().filter(|n| !is_global(n)).collect();
        }
    }

    pub fn debug_starts_with_pattern(&mut self, p: &Pattern) {
        let mut names = Vec::new();
        pattern_names(p, &mut names);
        self.debug_starts_with(names);
    }

    /// The table that `rat_find_line` and the editor use.
    pub fn debug_table(&self) -> String {
        let files: Vec<String> = self
            .debug_lines
            .iter()
            .map(|(file, lines)| format!("({:?}, &[{}])", file, lines.iter().map(|l| l.to_string()).collect::<Vec<_>>().join(", ")))
            .collect();
        format!("{}[{}];\n", TABLE, files.join(", "))
    }
}

fn look_name(class: &str) -> String {
    escape_rust_ident(&format!("__rat_look_{}", class))
}

pub const TABLE: &str = "static RAT_DEBUG_LINES: &[(&str, &[u32])] = &";

/// Reads the table back from a generated program: its files, and the lines with statements.
pub fn read_table(rust_src: &str) -> Vec<(String, Vec<u32>)> {
    let Some(line) = rust_src.lines().find_map(|l| l.strip_prefix(TABLE)) else { return Vec::new() };
    let mut out = Vec::new();
    for part in line.trim_start_matches('[').split("])").filter(|p| p.contains("\", &[")) {
        let Some((file, lines)) = part.rsplit_once("\", &[") else { continue };
        let file = file.split_once('"').map_or("", |(_, f)| f);
        let lines = lines.split(", ").filter_map(|l| l.parse().ok()).collect();
        out.push((file.replace("\\\\", "\\").replace("\\'", "'").replace("\\\"", "\""), lines));
    }
    out
}
