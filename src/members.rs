//! Class variables, `@property`, `@staticmethod` and `@classmethod`.
//!
//! The parser gives these names of their own. Right after a program is loaded, this module turns
//! a class variable into a variable of the top level, and a static method into a function:
//! `Dog.count` and `Dog.make(1)` then read and call those. What a property does is a method, which
//! type checking puts in where `dog.age` isn't a field. A class variable that is read from an
//! object, as in `dog.count`, gets such a method too.

use crate::ast::*;
use crate::constants::local_names;
use crate::diagnostics::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

/// Starts the name of the method that gives the value of a property.
pub const GET: &str = "__rat_get_";
/// Starts the name of the method that gives a class variable.
pub const CLASS_GET: &str = "__rat_classget_";
/// Starts the name of the method that sets a property.
pub const PUT: &str = "__rat_put_";
/// Between a class and its variable.
pub const VARIABLE: &str = "__rat_classvar_";
/// Starts the name of a method without an object. Later it stands between the class and that name.
pub const STATIC: &str = "__rat_static_";
/// The same for a method that gets the class.
pub const CLASS: &str = "__rat_classmethod_";

pub fn variable(class: &str, name: &str) -> String {
    format!("{}{}{}", class, VARIABLE, name)
}

/// Turns the names made here back into what the user wrote.
pub fn original_names(text: &str) -> String {
    let mut out = text.replace(GET, "").replace(CLASS_GET, "").replace(PUT, "");
    for between in [VARIABLE, STATIC, CLASS] {
        while let Some(at) = out.find(between) {
            let has_class = out[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            out.replace_range(at..at + between.len(), if has_class { "." } else { "" });
        }
    }
    out
}

#[derive(Default)]
struct Class {
    base: Option<String>,
    fields: HashSet<String>,
    variables: HashSet<String>,
    /// Methods without an object, and whether they get the class.
    functions: HashMap<String, bool>,
    is_generic: bool,
}

/// The class that has the variables and the functions of `class`: a copy has none itself.
fn owner(class: &str) -> &str {
    crate::bases::original(class)
}

enum Member {
    Field,
    Variable(String),
    Function(String, String, bool),
}

struct Resolver {
    classes: HashMap<String, Class>,
    diags: Vec<Diagnostic>,
    /// The class of the methods that are being read.
    class: Option<String>,
    /// Variables with the name of a class.
    hidden: HashSet<String>,
    /// Class variables that the function gives a new value.
    assigned: Vec<(String, Span)>,
    /// Names of attributes that weren't resolved.
    left: HashSet<String>,
}

pub fn resolve(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let mut r = Resolver {
        classes: HashMap::new(),
        diags: Vec::new(),
        class: None,
        hidden: HashSet::new(),
        assigned: Vec::new(),
        left: HashSet::new(),
    };
    let mut has_any = false;
    for item in &program.items {
        if let TopItem::Class(c) = item {
            let mut class = Class {
                base: c.base.as_ref().map(|(b, _)| b.clone()),
                fields: c.fields.iter().map(|f| f.name.clone()).collect(),
                is_generic: !c.type_params.is_empty(),
                ..Class::default()
            };
            for m in &c.methods {
                for (prefix, gets_class) in [(STATIC, false), (CLASS, true)] {
                    if let Some(name) = m.name.strip_prefix(prefix) {
                        class.functions.insert(name.to_string(), gets_class);
                        has_any = true;
                    }
                }
            }
            r.classes.insert(c.name.clone(), class);
        }
    }
    let mut spans = HashMap::new();
    for item in &program.items {
        let TopItem::Stmt(Stmt { kind: StmtKind::Assign { target, .. }, .. }) = item else { continue };
        let ExprKind::Name(n) = &target.kind else { continue };
        if let Some((class, name)) = n.split_once(VARIABLE) {
            if let Some(c) = r.classes.get_mut(class) {
                c.variables.insert(name.to_string());
                spans.insert(n.clone(), target.span);
                has_any = true;
            }
        }
    }
    if !has_any {
        return Ok(());
    }

    let mut next_id = program.next_id;
    r.move_functions(program, &mut next_id);
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => r.function(f, None, &mut next_id),
            TopItem::Class(c) => {
                c.fields.iter_mut().filter_map(|f| f.default.as_mut()).for_each(|d| r.expr(d));
                c.methods.iter_mut().for_each(|m| r.function(m, Some(&c.name), &mut next_id));
            }
            TopItem::Enum(e) => e.methods.iter_mut().for_each(|m| r.function(m, None, &mut next_id)),
            TopItem::Stmt(s) => r.stmt(s),
            _ => {}
        }
    }
    r.add_getters(program, &spans, &mut next_id);
    program.next_id = next_id;
    if r.diags.is_empty() { Ok(()) } else { Err(r.diags) }
}

fn fresh(next_id: &mut u32) -> NodeId {
    *next_id += 1;
    NodeId(*next_id - 1)
}

impl Resolver {
    fn find(&self, class: &str, name: &str) -> Option<Member> {
        let mut class = class;
        // A class that inherits from itself is reported later.
        for _ in 0..=self.classes.len() {
            let c = self.classes.get(class)?;
            if c.fields.contains(name) {
                return Some(Member::Field);
            }
            let owner = owner(class);
            let own = self.classes.get(owner).unwrap_or(c);
            if own.variables.contains(name) {
                return Some(Member::Variable(variable(owner, name)));
            }
            if let Some(gets_class) = own.functions.get(name) {
                let prefix = if *gets_class { CLASS } else { STATIC };
                let function = format!("{}{}{}", owner, prefix, name);
                return Some(Member::Function(function, owner.to_string(), *gets_class));
            }
            class = c.base.as_deref()?;
        }
        None
    }

    fn inherits(&self, class: &str, from: &str) -> bool {
        let mut class = class;
        for _ in 0..=self.classes.len() {
            match self.classes.get(class).and_then(|c| c.base.as_deref()) {
                Some(base) if owner(base) == from => return true,
                Some(base) => class = base,
                None => return false,
            }
        }
        false
    }

    /// Does a class that inherits from `class` have its own `name`?
    fn is_overridden(&self, class: &str, name: &str) -> bool {
        self.classes.iter().any(|(c, info)| {
            let own = self.classes.get(owner(c)).unwrap_or(info);
            (own.variables.contains(name) || own.functions.contains_key(name)) && self.inherits(c, class)
        })
    }

    /// Takes the methods without an object out of their classes.
    fn move_functions(&mut self, program: &mut Program, next_id: &mut u32) {
        let mut moved = Vec::new();
        for item in &mut program.items {
            let TopItem::Class(c) = item else { continue };
            let methods = std::mem::take(&mut c.methods);
            for mut f in methods {
                let gets_class = f.name.starts_with(CLASS);
                if !gets_class && !f.name.starts_with(STATIC) {
                    c.methods.push(f);
                    continue;
                }
                if gets_class {
                    let cls = f.params.remove(0).name;
                    if f.shares.iter().any(|s| s.param.as_ref() == Some(&cls)) {
                        let message = format!("a function inside a class method can't use `{}`", cls);
                        self.diags.push(Diagnostic::new(message, f.name_span).with_help("use the name of the class"));
                    }
                    rename_vars(&mut f.body, &HashMap::from([(cls, c.name.clone())]));
                }
                f.name = format!("{}{}", c.name, f.name);
                f.type_params.splice(0..0, c.type_params.iter().cloned());
                f.id = fresh(next_id);
                moved.push(TopItem::Func(f));
            }
        }
        program.items.extend(moved);
    }

    fn function(&mut self, f: &mut FnDef, class: Option<&str>, next_id: &mut u32) {
        self.class = class.map(str::to_string);
        self.hidden = local_names(f).into_iter().filter(|n| self.classes.contains_key(n) || n == "self").collect();
        if f.params.first().is_some_and(|p| p.name == "self") {
            self.hidden.remove("self");
        }
        f.params.iter_mut().filter_map(|p| p.default.as_mut()).for_each(|d| self.expr(d));
        f.body.iter_mut().for_each(|s| self.stmt(s));
        self.class = None;
        self.hidden.clear();
        let mut assigned = std::mem::take(&mut self.assigned);
        assigned.dedup_by(|a, b| a.0 == b.0);
        if let Some((_, span)) = assigned.first() {
            let span = *span;
            f.body.insert(0, Stmt { id: fresh(next_id), kind: StmtKind::Global(assigned), span });
        }
    }

    fn stmt(&mut self, s: &mut Stmt) {
        if let StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } = &mut s.kind {
            self.target(target);
        }
        s.own_exprs_mut().into_iter().for_each(|e| self.expr(e));
        s.blocks_mut().into_iter().flatten().for_each(|s| self.stmt(s));
    }

    fn target(&mut self, target: &mut Expr) {
        match &mut target.kind {
            ExprKind::Tuple(items) => items.iter_mut().for_each(|t| self.target(t)),
            ExprKind::Attr { value, name } => {
                let on_self = matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let Some(Member::Variable(variable)) = self.member(value, name) else { return };
                if on_self {
                    let class = self.class.as_deref().unwrap_or("self");
                    let message = format!("`{}` belongs to the class, so it can't be set for one object", name);
                    let help = format!(
                        "write `{0}.{1} = ...` to set it for all of them, or declare a field: `{1}: int = 0`",
                        crate::types::unmangle_display(class),
                        name
                    );
                    self.diags.push(Diagnostic::new(message, target.span).with_help(help));
                    return;
                }
                self.assigned.push((variable, target.span));
            }
            _ => {}
        }
    }

    fn member(&self, value: &Expr, name: &str) -> Option<Member> {
        if crate::inherit::is_super_call(value) {
            let base = self.classes.get(self.class.as_deref()?)?.base.as_deref()?;
            return self.find(base, name);
        }
        let ExprKind::Name(n) = &value.kind else { return None };
        if self.hidden.contains(n) {
            return None;
        }
        if n != "self" {
            return self.find(n, name);
        }
        let class = self.class.as_deref()?;
        self.find(class, name)
    }

    fn expr(&mut self, e: &mut Expr) {
        if let ExprKind::Attr { value, name } = &e.kind {
            let on_self = matches!(&value.kind, ExprKind::Name(n) if n == "self");
            let class = match &value.kind {
                ExprKind::Name(_) if on_self => self.class.clone().unwrap_or_default(),
                ExprKind::Name(n) => n.clone(),
                _ => String::new(),
            };
            // `super().f()` in a class method gives it the class of the object.
            let on_self = on_self || crate::inherit::is_super_call(value);
            let is_dynamic = matches!(value.kind, ExprKind::Name(_)) && on_self && self.is_overridden(&class, name);
            match self.member(value, name) {
                Some(Member::Variable(variable)) if !is_dynamic => {
                    e.kind = ExprKind::Name(variable);
                    return;
                }
                Some(Member::Function(function, owner, gets_class)) => {
                    let is_other = gets_class && (owner != class || on_self && self.classes.keys().any(|c| self.inherits(c, &class)));
                    if is_dynamic || is_other {
                        let what = if gets_class { "class method" } else { "static method" };
                        let message = format!("can't tell which class the {} `{}` is for", what, name);
                        let help = format!("name the class: `{}.{}(...)`", crate::types::unmangle_display(&owner), name);
                        self.diags.push(Diagnostic::new(message, e.span).with_help(help));
                    }
                    e.kind = ExprKind::Name(function);
                    return;
                }
                _ => drop(self.left.insert(name.clone())),
            }
        }
        e.children_mut().into_iter().for_each(|c| self.expr(c));
    }

    fn is_plain_class(&self, class: &str) -> bool {
        let mut class = class;
        for _ in 0..=self.classes.len() {
            match self.classes.get(class).map(|c| c.base.as_deref()) {
                Some(Some(base)) => class = base,
                Some(None) => return true,
                None => return class != "Protocol",
            }
        }
        false
    }

    /// Adds a method that gives a class variable where an object is asked for it.
    fn add_getters(&self, program: &mut Program, spans: &HashMap<String, Span>, next_id: &mut u32) {
        for item in &mut program.items {
            let TopItem::Class(c) = item else { continue };
            if !self.is_plain_class(&c.name) || self.classes[&c.name].is_generic {
                continue;
            }
            let mut names: Vec<&String> =
                self.classes[owner(&c.name)].variables.iter().filter(|n| self.left.contains(*n)).collect();
            names.sort();
            for name in names {
                let variable = variable(owner(&c.name), name);
                let span = spans.get(&variable).copied().unwrap_or(c.span);
                let value = Expr { id: fresh(next_id), kind: ExprKind::Name(variable), span };
                let body = vec![Stmt { id: fresh(next_id), kind: StmtKind::Return(Some(value)), span }];
                let me = Param { id: fresh(next_id), name: "self".to_string(), ann: None, default: None, span };
                c.methods.push(FnDef {
                    id: fresh(next_id),
                    name: format!("{}{}", CLASS_GET, name),
                    is_async: false,
                    is_generator: false,
                    type_params: Vec::new(),
                    params: vec![me],
                    ret_ann: None,
                    body,
                    span,
                    name_span: span,
                    shares: Vec::new(),
                    needs: Vec::new(),
                    outer_type_params: Vec::new(),
                });
            }
        }
    }
}
