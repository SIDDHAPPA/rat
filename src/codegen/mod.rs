pub mod expr;
pub mod stmt;

use crate::ast::*;
use crate::check::{FuncSig, ParamMode, Typed, TOPLEVEL_ID};
use crate::diagnostics::SourceMap;
use crate::types::{escape_rust_ident, escape_rust_type_name, Type};
use std::collections::HashMap;

const PRELUDE: &str = include_str!("../runtime/prelude.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Loop,
    TryClosure,
}

pub struct Codegen<'a> {
    pub typed: &'a Typed,
    pub source_map: Option<&'a SourceMap>,
    pub last_loc: (&'a str, usize),
    pub out: String,
    pub indent: usize,
    pub tmp_counter: u32,
    pub frames: Vec<Frame>,
    pub exc_var_stack: Vec<String>,
}

pub struct FnCtx {
    pub param_modes: HashMap<String, ParamMode>,
    pub param_types: HashMap<String, Type>,
    pub has_self: bool,
    pub self_mut: bool,
    pub self_class: Option<String>,
    pub ret_ty: Type,
}

impl FnCtx {
    pub fn empty() -> Self {
        Self {
            param_modes: HashMap::new(),
            param_types: HashMap::new(),
            has_self: false,
            self_mut: false,
            self_class: None,
            ret_ty: Type::None,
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
            ret_ty: sig.ret.clone(),
        }
    }
}

pub fn generate(program: &Program, typed: &Typed, source_map: Option<&SourceMap>) -> String {
    let mut cg = Codegen {
        typed,
        source_map,
        last_loc: ("", 0),
        out: String::new(),
        indent: 0,
        tmp_counter: 0,
        frames: Vec::new(),
        exc_var_stack: Vec::new(),
    };

    cg.line("#![allow(warnings, arithmetic_overflow, unconditional_panic)]");
    cg.out.push_str(PRELUDE);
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

    // Emit classes first.
    for item in &program.items {
        if let TopItem::Class(c) = item {
            if !typed.classes.contains_key(&c.name) {
                continue;
            }
            cg.emit_class(c);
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

    // Emit top-level functions.
    for item in &program.items {
        if let TopItem::Func(f) = item {
            cg.emit_func(f, &f.name, None);
            cg.out.push('\n');
        }
    }

    // Emit top-level script statements if any.
    let top_stmts: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        cg.line("fn __rat_toplevel() {");
        cg.indent += 1;
        cg.tmp_counter = 0;
        cg.last_loc = ("", 0);
        let ctx = FnCtx::empty();
        cg.emit_hoisted_locals(TOPLEVEL_ID, &ctx);
        for s in top_stmts {
            cg.emit_stmt(s, &ctx);
        }
        cg.indent -= 1;
        cg.line("}");
        cg.out.push('\n');
    }

    // Emit entry point.
    cg.line("fn main() {");
    cg.indent += 1;
    cg.line("rat_init();");
    if typed.has_toplevel_stmts {
        cg.line("if let Err(__rat_p) = std::panic::catch_unwind(|| __rat_toplevel()) {");
        cg.indent += 1;
        cg.line("rat_report_uncaught(__rat_p);");
        cg.indent -= 1;
        cg.line("}");
    } else if typed.has_user_main {
        cg.line("if let Err(__rat_p) = std::panic::catch_unwind(|| rat_main()) {");
        cg.indent += 1;
        cg.line("rat_report_uncaught(__rat_p);");
        cg.indent -= 1;
        cg.line("}");
    }
    cg.indent -= 1;
    cg.line("}");

    cg.out
}

impl<'a> Codegen<'a> {
    pub fn rt(&self, ty: &Type) -> String {
        ty.to_rust_with(&self.typed.dyn_classes)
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

    pub fn rust_fn_name(name: &str) -> String {
        if name == "main" {
            "rat_main".to_string()
        } else {
            escape_rust_ident(name)
        }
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

        self.line("#[derive(Clone, Debug, PartialEq, PartialOrd)]");
        self.line(&format!("enum {} {{", enum_name));
        self.indent += 1;
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("{}({}),", rv, rv));
        }
        self.indent -= 1;
        self.line("}");
        self.out.push('\n');

        // Default
        self.line(&format!("impl Default for {} {{", enum_name));
        self.indent += 1;
        self.line("fn default() -> Self {");
        self.indent += 1;
        self.line(&format!("{}::{}({}::default())", enum_name, rc, rc));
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

        // From<VariantStruct> for CDyn
        for v in &variants {
            let rv = escape_rust_type_name(v);
            self.line(&format!("impl From<{}> for {} {{", rv, enum_name));
            self.indent += 1;
            self.line(&format!("fn from(__rat_o: {}) -> Self {{", rv));
            self.indent += 1;
            self.line(&format!("{}::{}(__rat_o)", enum_name, rv));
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
            let rty = self.rt(&f.ty);
            self.line(&format!("fn __rat_get_{}(&self) -> &{} {{", rf, rty));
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

            self.line(&format!("fn __rat_get_{}_mut(&mut self) -> &mut {} {{", rf, rty));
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
            let ret_str = if sig.ret == Type::None {
                String::new()
            } else {
                format!(" -> {}", self.rt(&sig.ret))
            };
            self.line(&format!(
                "fn {}({}){} {{",
                escape_rust_ident(mname),
                params.join(", "),
                ret_str
            ));
            self.indent += 1;
            self.line("match self {");
            self.indent += 1;
            for v in &variants {
                let rv = escape_rust_type_name(v);
                self.line(&format!(
                    "{}::{}(__rat_o) => __rat_o.{}({}),",
                    enum_name,
                    rv,
                    escape_rust_ident(mname),
                    arg_names.join(", ")
                ));
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
        self.indent -= 1;
        self.line("}");
    }

    fn emit_class(&mut self, c: &ClassDef) {
        let cname = escape_rust_type_name(&c.name);
        let cinfo = self.typed.classes.get(&c.name).unwrap();

        self.line("#[derive(Clone, Debug, PartialEq, PartialOrd)]");
        self.line(&format!("struct {} {{", cname));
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
        self.line(&format!("impl Default for {} {{", cname));
        self.indent += 1;
        self.line("fn default() -> Self {");
        self.indent += 1;
        self.line("Self {");
        self.indent += 1;
        for f in &cinfo.fields {
            let val = if let Some(d) = &f.default {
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

        // RatShow impl.
        let disp_name = crate::types::unmangle_display(&c.name);
        self.line(&format!("impl RatShow for {} {{", cname));
        self.indent += 1;
        if cinfo.has_str {
            self.line("fn rat_repr(&self) -> String {");
            self.indent += 1;
            self.line("self.__str__()");
            self.indent -= 1;
            self.line("}");
        } else {
            self.line("fn rat_repr(&self) -> String {");
            self.indent += 1;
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
            self.line(&format!("impl {} {{", cname));
            self.indent += 1;
            for m in &c.methods {
                let key = format!("{}::{}", c.name, m.name);
                self.emit_func(m, &key, Some(&c.name));
                self.out.push('\n');
            }
            if cinfo.has_init {
                let init_key = format!("{}::__init__", c.name);
                let init_sig = self.typed.func_sigs.get(&init_key).unwrap();
                let mut param_list = Vec::new();
                let mut arg_list = Vec::new();
                for (i, p) in init_sig.params.iter().enumerate() {
                    let mode = init_sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                    let rname = escape_rust_ident(&p.name);
                    let rty = self.rt(&p.ty);
                    let p_str = match mode {
                        ParamMode::Owned => format!("{}: {}", rname, rty),
                        ParamMode::Borrow => format!("{}: &{}", rname, rty),
                        ParamMode::BorrowMut => format!("{}: &mut {}", rname, rty),
                    };
                    param_list.push(p_str);
                    arg_list.push(rname);
                }
                self.line(&format!(
                    "fn __rat_new({}) -> Self {{",
                    param_list.join(", ")
                ));
                self.indent += 1;
                self.line("let mut __rat_obj = Self::default();");
                self.line(&format!(
                    "__rat_obj.__init__({});",
                    arg_list.join(", ")
                ));
                self.line("__rat_obj");
                self.indent -= 1;
                self.line("}");
            }
            self.indent -= 1;
            self.line("}");
        }
    }

    fn emit_func(&mut self, f: &FnDef, sig_key: &str, class_name: Option<&str>) {
        let sig = self.typed.func_sigs.get(sig_key).unwrap();
        let ctx = FnCtx::from_sig(sig);
        self.tmp_counter = 0;
        self.last_loc = ("", 0);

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
                ParamMode::Owned => params.push(format!("mut {}: {}", rname, rty)),
                ParamMode::Borrow => params.push(format!("mut {}: &{}", rname, rty)),
                ParamMode::BorrowMut => params.push(format!("mut {}: &mut {}", rname, rty)),
            }
        }

        let fn_name = if class_name.is_some() {
            escape_rust_ident(&f.name)
        } else {
            Self::rust_fn_name(&f.name)
        };
        let generics = if sig.type_params.is_empty() {
            String::new()
        } else {
            let bounds: Vec<String> = sig
                .type_params
                .iter()
                .map(|tp| {
                    format!(
                        "{}: Clone + Default + PartialEq + PartialOrd + RatShow + std::fmt::Debug",
                        tp
                    )
                })
                .collect();
            format!("<{}>", bounds.join(", "))
        };
        let ret_str = if sig.ret == Type::None {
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
        self.emit_hoisted_locals(f.id, &ctx);
        for s in &f.body {
            self.emit_stmt(s, &ctx);
        }
        if sig.ret != Type::None {
            self.line("unreachable!();");
        }
        self.indent -= 1;
        self.line("}");
    }
}
