//! Global constants: top-level variables that functions can read.
//!
//! `LIMIT = 10` at the top level is a constant if nothing ever changes it, and if its value can
//! be worked out without running the program's own functions. Where a function reads it, `scope`
//! puts the value itself if it is a number or a bool, or else a call of a function made here
//! that gives the value. Code generation keeps that value, so it is only worked out once.

use crate::ast::*;
use crate::check::builtins::{
    DICT_MUTATING_METHODS, LIST_MUTATING_METHODS, MATH_FUNCTIONS, SET_MUTATING_METHODS,
};
use crate::check::changes::Changes;
use crate::diagnostics::{Diagnostic, Span};
use crate::types::unmangle_display;
use std::collections::{HashMap, HashSet};

/// Starts the name of a function that gives the value of a constant.
const FN_PREFIX: &str = "__rat_const_";

/// Built-in functions that only work out a value from their arguments.
const PURE_BUILTINS: &[&str] = &[
    "len", "range", "str", "bytes", "int", "float", "bool", "abs", "min", "max", "sum", "any", "all",
    "sorted", "reversed", "enumerate", "zip", "list", "set", "dict", "hashdict", "round",
    "repr", "divmod", "ord", "chr", "bin", "oct", "hex", "pow", "hash", crate::parser::AT_LEAST, crate::parser::COLUMNS, crate::parser::FORMAT, crate::parser::JSON_DUMPS, crate::parser::MERGE, crate::parser::SHOW_REPR, crate::parser::SHOW_STR,
    crate::parser::NUMBER, crate::parser::TYPE_NAME, crate::parser::TYPE_SHOWN,
];

#[derive(Clone)]
pub struct Constant {
    pub ann: Option<TypeAnn>,
    pub value: Expr,
    pub span: Span,
}

/// The name of the function that gives the constant `name`.
pub fn fn_name(name: &str) -> String {
    format!("{}{}", FN_PREFIX, name)
}

/// The constant that the function `name` gives, if it was made here.
pub fn constant_of_fn(name: &str) -> Option<&str> {
    name.strip_prefix(FN_PREFIX)
}

/// The constant that `expr` reads.
pub fn constant_read(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Name(f) => constant_of_fn(f),
            _ => None,
        },
        _ => None,
    }
}

fn top_stmts(program: &Program) -> impl Iterator<Item = &Stmt> {
    program.items.iter().filter_map(|i| match i {
        TopItem::Stmt(s) => Some(s),
        _ => None,
    })
}

fn is_docstring(s: &Stmt) -> bool {
    matches!(&s.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)))
}

/// Is this `import x` of a Python package?
pub fn is_python_import(s: &Stmt) -> bool {
    matches!(&s.kind, StmtKind::Assign { value: Expr { kind: ExprKind::Call { callee, .. }, .. }, .. }
        if matches!(&callee.kind, ExprKind::Name(n) if n == crate::parser::PYTHON_IMPORT))
}

/// Is this `import numpy` of Rat's own module? It needs no program to run Python.
pub fn is_own_numpy(s: &Stmt) -> bool {
    matches!(&s.kind, StmtKind::Assign { value: Expr { kind: ExprKind::Call { args, .. }, .. }, .. }
        if is_python_import(s) && matches!(args.get(2).map(|a| &a.value.kind), Some(ExprKind::Str(p)) if p.is_empty()))
}

pub struct Found {
    pub constants: HashMap<String, Constant>,
    /// Variables that would be constants if functions didn't change them.
    pub initial: HashSet<String>,
    /// Lines that give a variable a constant value, also if it gets another one later.
    simple: HashSet<NodeId>,
    /// Why other top-level variables aren't constants.
    pub not_constant: HashMap<String, String>,
}

/// Finds the constants of a program.
pub fn find(program: &Program) -> Found {
    let mut found = Found {
        constants: HashMap::new(),
        initial: HashSet::new(),
        simple: HashSet::new(),
        not_constant: HashMap::new(),
    };
    let mut assigned: HashMap<String, usize> = HashMap::new();
    for s in top_stmts(program) {
        count_assigned(s, &mut assigned);
    }
    if assigned.is_empty() {
        return found;
    }
    let changes = Changes::find(program);
    let changed: HashSet<&str> = top_stmts(program)
        .flat_map(|s| changes.changed_roots(std::slice::from_ref(s)))
        .collect();
    let changed_in_functions = changed_in_functions(program, &changes);
    let mut values = Values::new(program);
    // A constant can use the ones before it.
    for s in top_stmts(program) {
        let StmtKind::Assign { target, ann, value } = &s.kind else {
            continue;
        };
        let ExprKind::Name(name) = &target.kind else {
            continue;
        };
        // One that has the default value of a parameter is shared by the calls.
        if crate::defaults::is_default(name) {
            continue;
        }
        if values.is_constant(value) {
            found.simple.insert(s.id);
        }
        let reason = if assigned.get(name) != Some(&1) {
            "it is assigned more than once"
        } else if changed.contains(name.as_str()) {
            "it is changed after it is made"
        } else if values.known.contains(name) || !values.is_constant(value) {
            "its value isn't a constant"
        } else if changed_in_functions.contains(name) {
            found.initial.insert(name.clone());
            "a function changes it"
        } else {
            values.known.insert(name.clone());
            let c = Constant { ann: ann.clone(), value: value.clone(), span: s.span };
            found.constants.insert(name.clone(), c);
            continue;
        };
        found.not_constant.insert(name.clone(), reason.to_string());
    }
    for name in assigned.into_keys() {
        if !found.constants.contains_key(&name) {
            let reason = || "it isn't set by a simple `name = value` line".to_string();
            found.not_constant.entry(name).or_insert_with(reason);
        }
    }
    found
}

/// The parameters and other variables of a function, without those it declares `global`.
pub fn local_names(f: &FnDef) -> HashSet<String> {
    let mut names: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
    for s in &f.body {
        assigned_names(s, &mut |n| {
            names.insert(n.to_string());
        });
    }
    for (n, _) in global_names(&f.body) {
        names.remove(&n);
    }
    names
}

pub fn functions(program: &Program) -> impl Iterator<Item = &FnDef> {
    program.items.iter().flat_map(|i| match i {
        TopItem::Func(f) => std::slice::from_ref(f),
        TopItem::Class(c) => &c.methods,
        TopItem::Enum(e) => &e.methods,
        _ => &[],
    })
}

/// The variables of the top level that functions give new values or change in place.
fn changed_in_functions(program: &Program, changes: &Changes) -> HashSet<String> {
    let mut out = HashSet::new();
    for f in functions(program) {
        let local = local_names(f);
        for s in &f.body {
            assigned_names(s, &mut |n| {
                if !local.contains(n) {
                    out.insert(n.to_string());
                }
            });
        }
        let changed = changes.changed_roots(&f.body).into_iter();
        out.extend(changed.filter(|n| !local.contains(*n)).map(|n| n.to_string()));
    }
    out
}

/// Does the program have top-level code other than constants and docstrings?
pub fn has_script(program: &Program) -> bool {
    let found = find(program);
    let is_script = |s: &Stmt| match &s.kind {
        StmtKind::Assign { target, .. } => {
            let is_value = |n| found.constants.contains_key(n) || found.initial.contains(n);
            !matches!(&target.kind, ExprKind::Name(n) if is_value(n))
        }
        _ => !is_docstring(s),
    };
    let is_script = |s: &Stmt| is_script(s) && !is_python_import(s);
    top_stmts(program).any(is_script)
}

/// Imported files can only have constants at the top level.
pub fn check_modules(program: &Program) -> Result<(), Vec<Diagnostic>> {
    if top_stmts(program).all(|s| s.span.file == 0) {
        return Ok(());
    }
    let found = find(program);
    let mut diags = Vec::new();
    for s in top_stmts(program).filter(|s| s.span.file != 0 && !is_docstring(s) && !is_python_import(s)) {
        let name = match &s.kind {
            StmtKind::Assign { target, .. } => match &target.kind {
                ExprKind::Name(n) => Some(n),
                _ => None,
            },
            _ => None,
        };
        let help = match name {
            Some(_) if found.simple.contains(&s.id) => continue,
            Some(n) => {
                let reason = found.not_constant.get(n).map_or("", |r| r.as_str());
                format!("`{}` isn't a constant: {}", unmangle_display(n), reason)
            }
            None if matches!(s.kind, StmtKind::Declare(..)) => "write the type and the value on one line: `x: int = 1`".to_string(),
            None => "put this code in a function".to_string(),
        };
        let message = "modules can only contain `def`, `class`, `import` and constants";
        diags.push(Diagnostic::new(message, s.span).with_help(help));
    }
    if diags.is_empty() {
        Ok(())
    } else {
        Err(diags)
    }
}

fn target_names(target: &Expr, add: &mut dyn FnMut(&str)) {
    match &target.kind {
        ExprKind::Name(n) => add(n),
        ExprKind::Tuple(items) => items.iter().for_each(|t| target_names(t, add)),
        _ => {}
    }
}

pub fn pattern_names(pattern: &Pattern, add: &mut dyn FnMut(&str)) {
    match &pattern.kind {
        PatternKind::Bind(n) => add(n),
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => {
            ps.iter().for_each(|p| pattern_names(p, add));
        }
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            args.iter().for_each(|(_, p)| pattern_names(p, add));
        }
        _ => {}
    }
}

/// Every name that running `s` can give a value.
pub fn assigned_names(s: &Stmt, add: &mut dyn FnMut(&str)) {
    match &s.kind {
        StmtKind::Declare(name, ..) => add(name),
        StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => {
            target_names(target, add);
        }
        StmtKind::For { target, .. } => match target {
            ForTarget::Name(n, _, _) => add(n),
            ForTarget::Tuple(items) => items.iter().for_each(|(n, _, _)| add(n)),
        },
        StmtKind::With { var: Some((n, _, _)), .. } => add(n),
        StmtKind::Try { handlers, .. } => {
            handlers.iter().filter_map(|h| h.name.as_ref()).for_each(|(n, _, _)| add(n));
        }
        StmtKind::Match { arms, .. } => arms.iter().for_each(|a| pattern_names(&a.pattern, add)),
        _ => {}
    }
    s.blocks().into_iter().flatten().for_each(|s| assigned_names(s, add));
}

fn count_assigned(s: &Stmt, counts: &mut HashMap<String, usize>) {
    assigned_names(s, &mut |n| *counts.entry(n.to_string()).or_default() += 1);
}

/// What a constant's value can be made of.
pub struct Values {
    /// Constants, and the variables of comprehensions and lambdas around an expression.
    known: HashSet<String>,
    /// Functions, classes and other names that the program defines.
    defined: HashSet<String>,
    enums: HashSet<String>,
    /// Classes without an `__init__`, and the default values of their fields.
    plain_classes: HashMap<String, Vec<Expr>>,
    /// Methods of the program's classes.
    methods: HashSet<String>,
    /// Names that the `math` module, and things in it, are imported as.
    math: HashSet<String>,
    math_items: HashSet<String>,
}

impl Values {
    /// Knows the constants of the program too.
    pub fn with_constants(program: &Program) -> Values {
        let mut v = Values::new(program);
        v.known = find(program).constants.into_keys().collect();
        v
    }

    pub fn is_class(&self, name: &str) -> bool {
        self.plain_classes.contains_key(name)
    }

    /// Is `e` the same whenever it is worked out, such as a constant or a function?
    pub fn is_simple(&mut self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(n) => self.defined.contains(n) || PURE_BUILTINS.contains(&n.as_str()) || self.is_constant(e),
            ExprKind::Lambda { .. } => true,
            _ => self.is_constant(e),
        }
    }

    fn new(program: &Program) -> Values {
        let mut v = Values {
            known: HashSet::new(),
            defined: HashSet::new(),
            enums: HashSet::new(),
            plain_classes: HashMap::new(),
            methods: HashSet::new(),
            math: HashSet::new(),
            math_items: HashSet::new(),
        };
        let mut classes: HashMap<&str, &ClassDef> = HashMap::new();
        for item in &program.items {
            match item {
                TopItem::Func(f) => {
                    v.defined.insert(f.name.clone());
                }
                TopItem::ExternFunc(f) => {
                    v.defined.insert(f.name.clone());
                }
                TopItem::RustUse { path, alias, .. } => {
                    let last = path.rsplit("::").next().unwrap_or(path);
                    v.defined.insert(alias.clone().unwrap_or_else(|| last.to_string()));
                }
                TopItem::Class(c) => {
                    v.defined.insert(c.name.clone());
                    v.methods.extend(c.methods.iter().map(|m| m.name.clone()));
                    classes.insert(&c.name, c);
                }
                TopItem::Enum(e) => {
                    v.defined.insert(e.name.clone());
                    v.methods.extend(e.methods.iter().map(|m| m.name.clone()));
                    v.enums.insert(e.name.clone());
                }
                TopItem::Import(ImportStmt::Import { module, alias, .. }) if module == "math" => {
                    v.math.insert(alias.clone().unwrap_or_else(|| module.clone()));
                }
                TopItem::Import(ImportStmt::FromImport { module, names, .. })
                    if module == "math" =>
                {
                    let local = |(n, alias): &(String, Option<String>)| {
                        alias.clone().unwrap_or_else(|| n.clone())
                    };
                    v.math_items.extend(names.iter().map(local));
                }
                _ => {}
            }
        }
        for (name, class) in &classes {
            let mut next = Some(*class);
            let mut plain = true;
            let mut defaults = Vec::new();
            // An inheritance cycle is an error of its own.
            for _ in 0..=classes.len() {
                let Some(c) = next else { break };
                plain &= !c.methods.iter().any(|m| m.name == "__init__");
                defaults.extend(c.fields.iter().filter_map(|f| f.default.clone()));
                next = c.base.as_ref().and_then(|(b, _)| classes.get(b.as_str()).copied());
            }
            if plain {
                v.plain_classes.insert(name.to_string(), defaults);
            }
        }
        v
    }

    fn are_constant<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) -> bool {
        exprs.into_iter().all(|e| self.is_constant(e))
    }

    /// Runs `check` with more known names.
    fn with_names(&mut self, names: Vec<String>, check: impl FnOnce(&mut Self) -> bool) -> bool {
        let added: Vec<String> =
            names.into_iter().filter(|n| self.known.insert(n.clone())).collect();
        let result = check(self);
        for n in added {
            self.known.remove(&n);
        }
        result
    }

    fn is_constant(&mut self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(n) => self.known.contains(n) || self.math_items.contains(n),
            ExprKind::Await(_) | ExprKind::Lambda { .. } => false,
            ExprKind::Attr { value, .. } => match &value.kind {
                ExprKind::Name(n) if self.enums.contains(n) || self.math.contains(n) => true,
                _ => self.is_constant(value),
            },
            ExprKind::Call { callee, args } => {
                self.is_pure_callee(callee) && args.iter().all(|a| self.is_constant_arg(&a.value))
            }
            ExprKind::ListComp { elt, target, iter, cond }
            | ExprKind::SetComp { elt, target, iter, cond }
            | ExprKind::DictComp { elt, target, iter, cond }
            | ExprKind::Generator { elt, target, iter, cond } => {
                let names = match target {
                    ForTarget::Name(n, _, _) => vec![n.clone()],
                    ForTarget::Tuple(items) => items.iter().map(|(n, _, _)| n.clone()).collect(),
                };
                self.is_constant(iter)
                    && self.with_names(names, |v| {
                        v.are_constant(cond.as_deref()) && v.is_constant(elt)
                    })
            }
            _ => self.are_constant(e.children()),
        }
    }

    fn is_constant_arg(&mut self, e: &Expr) -> bool {
        match &e.kind {
            // As in `sorted(words, key=lambda w: w.lower())`.
            ExprKind::Lambda { params, body } => {
                let names = params.iter().map(|p| p.name.clone()).collect();
                self.with_names(names, |v| v.is_constant(body))
            }
            // As in `sorted(words, key=len)`.
            ExprKind::Name(n) if self.is_pure_builtin(n) => true,
            _ => self.is_constant(e),
        }
    }

    fn is_pure_builtin(&self, name: &str) -> bool {
        PURE_BUILTINS.contains(&name) && !self.defined.contains(name)
    }

    fn is_pure_callee(&mut self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::Name(n) => {
                if let Some(defaults) = self.plain_classes.remove(n) {
                    let pure = self.are_constant(&defaults);
                    self.plain_classes.insert(n.clone(), defaults);
                    return pure;
                }
                self.is_pure_builtin(n) || self.math_items.contains(n)
            }
            ExprKind::Attr { value, name } => match &value.kind {
                ExprKind::Name(n) if self.enums.contains(n) => true,
                ExprKind::Name(n) if self.math.contains(n) => {
                    MATH_FUNCTIONS.contains(&name.as_str())
                }
                _ => {
                    let name = name.as_str();
                    let changes = [LIST_MUTATING_METHODS, DICT_MUTATING_METHODS, SET_MUTATING_METHODS]
                        .iter()
                        .any(|ms| ms.contains(&name));
                    !changes && !self.methods.contains(name) && self.is_constant(value)
                }
            },
            _ => false,
        }
    }
}

/// Is the value of `c` a number or a bool that can stand where the constant is read?
pub fn is_inline(c: &Constant) -> bool {
    let ann = match c.ann.as_ref().map(|a| &a.kind) {
        None => None,
        Some(TypeAnnKind::Named(n)) => Some(n.as_str()),
        Some(_) => return false,
    };
    let number = match &c.value.kind {
        ExprKind::Unary { op: UnaryOp::Neg, expr } => expr,
        ExprKind::Bool(_) => return ann.is_none_or(|a| a == "bool"),
        _ => &c.value,
    };
    match &number.kind {
        ExprKind::Int(_) => ann.is_none_or(|a| a == "int"),
        ExprKind::Float(_) => ann.is_none_or(|a| a == "float"),
        _ => false,
    }
}
