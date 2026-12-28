//! The module `argparse`: writes the class `Namespace` that fits the arguments of the program, with
//! one variable for each.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::processes::visit;
use std::collections::{HashMap, HashSet};

const PARSER: &str = "argparse__ArgumentParser";
pub const NAMESPACE: &str = "argparse__Namespace";
/// Gives the value of an argument that isn't None.
pub const KNOWN: &str = "argparse__known";
const HOLE: &str = "argparse__hole_";
/// The other formatters in `class Both(ArgumentDefaultsHelpFormatter, RawTextHelpFormatter)`.
pub const MORE_BASES: &str = "__rat_formatter";

type Diags = Vec<Diagnostic>;

/// The types that a value can have, as text, or None if only the checker can tell.
type Types = Option<Vec<String>>;

struct Value {
    code: String,
    types: Types,
}

/// A place in the program that gives an argument a value.
struct Site {
    id: usize,
    dest: String,
    span: Span,
    /// Does each parser of the program have it?
    is_sure: bool,
    given: Option<Value>,
    default: Option<Value>,
    /// With these, the values of several places come together.
    adds: Option<String>,
}

struct Writer {
    next_id: u32,
    /// Expressions of the program, for the code that is written here.
    holes: Vec<Expr>,
    sites: Vec<Site>,
    count: usize,
    /// The code of the functions that convert a text, and the place of each.
    converters: Vec<(String, Span)>,
    convert_types: Vec<Types>,
    functions: HashMap<String, FnDef>,
    classes: HashSet<String>,
    /// The variables of the whole file that get a value once, and those that change.
    constants: HashMap<String, Expr>,
    changing: HashSet<String>,
    global_parsers: HashSet<String>,
    parser_count: usize,
    shows_defaults: bool,
    /// The functions in `set_defaults(func=run)`, for each name.
    handlers: HashMap<String, Vec<String>>,
    calls: Vec<(String, usize, bool, Span)>,
    wants_vars: Option<Span>,
    diags: Diags,
}

/// The function that the code around an argument is in.
#[derive(Default)]
struct Scope {
    locals: HashSet<String>,
    types: HashMap<String, TypeAnn>,
    parsers: HashSet<String>,
    /// The only parser of the program, and its groups.
    roots: HashSet<String>,
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 32 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out + "\""
}

fn is_name(e: &Expr, name: &str) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if n == name)
}

/// The name of the variable for the argument `dest`.
fn field(dest: &str) -> String {
    let is_word = !dest.is_empty() && !dest.starts_with(|c: char| c.is_ascii_digit()) && dest.chars().all(|c| c.is_alphanumeric() || c == '_');
    let is_free = is_word
        && crate::lexer::lex(dest).is_ok_and(|t| t.first().is_some_and(|t| matches!(t.kind, crate::lexer::TokenKind::Ident(_))));
    if is_free && !dest.starts_with("rat_") {
        return dest.to_string();
    }
    let clean: String = dest.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    format!("rat_of_{}", clean)
}

fn ann_text(ann: &TypeAnn) -> String {
    let list = |parts: &[TypeAnn], sep: &str| parts.iter().map(ann_text).collect::<Vec<_>>().join(sep);
    match &ann.kind {
        TypeAnnKind::Named(n) => n.clone(),
        TypeAnnKind::Generic(n, parts) => format!("{}[{}]", n, list(parts, ", ")),
        TypeAnnKind::Union(parts) => list(parts, " | "),
        TypeAnnKind::ParamList(parts) => format!("[{}]", list(parts, ", ")),
        TypeAnnKind::None => "None".to_string(),
    }
}

fn ann_types(ann: &TypeAnn) -> Vec<String> {
    match &ann.kind {
        TypeAnnKind::Union(parts) => parts.iter().map(ann_text).collect(),
        TypeAnnKind::Generic(n, parts) if n == "Optional" => vec![ann_text(&parts[0]), "None".to_string()],
        _ => vec![ann_text(ann)],
    }
}

/// The type that holds all of `all`, as text.
fn union(all: &[&Types]) -> Option<String> {
    let mut found: Vec<&String> = Vec::new();
    for types in all {
        for t in (*types).as_ref()? {
            if !found.contains(&t) {
                found.push(t);
            }
        }
    }
    // A whole number becomes a `float`, as elsewhere in Rat.
    if found.iter().any(|t| *t == "float") {
        found.retain(|t| *t != "int");
    }
    let is_list = |t: &str| t.starts_with("list[");
    if found.iter().any(|t| is_list(t) && *t != "list[]") {
        found.retain(|t| *t != "list[]");
    }
    if found.iter().any(|t| *t == "list[]") || found.iter().filter(|t| is_list(t)).count() > 1 {
        return None;
    }
    found.sort_by_key(|t| *t == "None");
    (!found.is_empty()).then(|| found.iter().map(|t| t.as_str()).collect::<Vec<_>>().join(" | "))
}

fn one(t: &str) -> Types {
    Some(vec![t.to_string()])
}

fn has_call(e: &Expr) -> bool {
    let mut found = false;
    e.walk(&mut |e| found |= matches!(e.kind, ExprKind::Call { .. }));
    found
}

pub fn prepare(program: &mut Program) -> Result<(), Diags> {
    let is_class = |i: &TopItem, name: &str| matches!(i, TopItem::Class(c) if c.name == name);
    if !program.items.iter().any(|i| is_class(i, PARSER)) {
        return Ok(());
    }
    use_formatters(program);
    let is_own = |name: &str| !crate::modules::is_bundled_name(name);
    let mut w = Writer {
        next_id: program.next_id,
        holes: Vec::new(),
        sites: Vec::new(),
        count: 0,
        converters: Vec::new(),
        convert_types: Vec::new(),
        functions: HashMap::new(),
        classes: HashSet::new(),
        constants: HashMap::new(),
        changing: HashSet::new(),
        global_parsers: HashSet::new(),
        parser_count: 0,
        shows_defaults: false,
        handlers: HashMap::new(),
        calls: Vec::new(),
        wants_vars: None,
        diags: Vec::new(),
    };
    let mut set: HashMap<String, usize> = HashMap::new();
    for item in &mut program.items {
        let is_bundled = matches!(item, TopItem::Class(c) if !is_own(&c.name));
        visit(item, &mut |e| {
            if let ExprKind::Call { callee, .. } = &e.kind {
                w.parser_count += (!is_bundled && is_name(callee, PARSER)) as usize;
            }
            w.shows_defaults |= matches!(&e.kind, ExprKind::Str(s) if s.contains("%(default)") || s.contains("ArgumentDefaults"))
                || is_name(e, "argparse__ArgumentDefaultsHelpFormatter");
        });
        match item {
            TopItem::Func(f) => _ = w.functions.insert(f.name.clone(), f.clone()),
            TopItem::Class(c) => _ = w.classes.insert(c.name.clone()),
            TopItem::Enum(e) => _ = w.classes.insert(e.name.clone()),
            TopItem::Stmt(s) => {
                crate::constants::assigned_names(s, &mut |n| *set.entry(n.to_string()).or_default() += 1);
                if let StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, .. } = &s.kind {
                    w.constants.insert(n.clone(), value.clone());
                    if w.makes_parser(value) {
                        w.global_parsers.insert(n.clone());
                    }
                } else {
                    crate::constants::assigned_names(s, &mut |n| *set.entry(n.to_string()).or_default() += 1);
                }
            }
            _ => {}
        }
    }
    w.changing = set.into_iter().filter(|(_, n)| *n > 1).map(|(n, _)| n).collect();
    w.constants.retain(|n, _| !w.changing.contains(n));

    let mut top = Scope { parsers: w.global_parsers.clone(), ..Scope::default() };
    let mut items = Vec::new();
    for item in std::mem::take(&mut program.items) {
        match item {
            TopItem::Stmt(s) => items.extend(w.block(vec![s], &mut top, true).into_iter().map(TopItem::Stmt)),
            TopItem::Func(mut f) if is_own(&f.name) => {
                w.function(&mut f);
                items.push(TopItem::Func(f));
            }
            TopItem::Class(mut c) if is_own(&c.name) => {
                c.methods.iter_mut().for_each(|m| w.function(m));
                items.push(TopItem::Class(c));
            }
            TopItem::Enum(mut e) => {
                e.methods.iter_mut().for_each(|m| w.function(m));
                items.push(TopItem::Enum(e));
            }
            item => items.push(item),
        }
    }
    program.items = items;
    w.use_names(program);
    let old = program.items.iter().position(|i| is_class(i, NAMESPACE));
    let Some((old, TopItem::Class(class))) = old.map(|i| (i, &program.items[i])) else { return Ok(()) };
    let span = class.span;
    let written = w.write(span);
    if !w.diags.is_empty() {
        return Err(w.diags);
    }
    match w.parse(written) {
        Ok(new) => program.items.splice(old..old + 1, new).for_each(drop),
        Err(d) => return Err(vec![d]),
    }
    program.next_id = w.next_id;
    Ok(())
}

/// Puts the names of the formatters in the place of the program's own classes, which only join them.
fn use_formatters(program: &mut Program) {
    let is_formatter = |n: &str| n.starts_with("argparse__") && n.ends_with("HelpFormatter");
    let mut own: HashMap<String, String> = HashMap::new();
    program.items.retain(|i| {
        let TopItem::Class(c) = i else { return true };
        let Some((base, _)) = c.base.as_ref().filter(|(b, _)| is_formatter(b)) else { return true };
        let more = c.fields.iter().filter(|f| f.name == MORE_BASES).map(|f| ann_text(&f.ann));
        let all: Vec<String> = std::iter::once(base.clone()).chain(more).map(|n| n.replace("argparse__", "")).collect();
        own.insert(c.name.clone(), all.join("+"));
        false
    });
    for item in &mut program.items {
        visit(item, &mut |e| {
            if let Some(style) = if let ExprKind::Name(n) = &e.kind { own.get(n) } else { None } {
                e.kind = ExprKind::Str(style.clone());
            }
        });
    }
}

impl Writer {
    fn error(&mut self, text: impl Into<String>, span: Span, help: &str) {
        self.diags.push(Diagnostic::new(text.into(), span).with_help(help.to_string()));
    }

    fn makes_parser(&self, e: &Expr) -> bool {
        matches!(&e.kind, ExprKind::Call { callee, .. }
            if is_name(callee, PARSER) || matches!(&callee.kind, ExprKind::Attr { name, .. } if name == "add_parser"))
    }

    /// Code for `e`, which `parse` puts in.
    fn hole(&mut self, e: &Expr) -> String {
        self.holes.push(e.clone());
        format!("{}{}", HOLE, self.holes.len() - 1)
    }

    /// Makes items of lines of code. A line's span is that of the program's code that it is for.
    fn parse(&mut self, lines: Vec<(String, Span)>) -> Result<Vec<TopItem>, Diagnostic> {
        let text: String = lines.iter().map(|(l, _)| format!("{}\n", l)).collect();
        let mut tokens = crate::lexer::lex(&text)?;
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        for t in &mut tokens {
            let line = starts.partition_point(|s| *s <= t.span.start) - 1;
            t.span = lines[line.min(lines.len() - 1)].1;
        }
        let made = crate::parser::parse_with(tokens, lines[0].1.file, self.next_id)?;
        self.next_id = made.next_id;
        let mut items = made.items;
        for item in &mut items {
            visit(item, &mut |e| self.fill(e));
        }
        Ok(items)
    }

    fn fill(&mut self, e: &mut Expr) {
        let number = if let ExprKind::Name(n) = &e.kind { n.strip_prefix(HOLE).and_then(|n| n.parse::<usize>().ok()) } else { None };
        if let Some(i) = number {
            *e = crate::inherit::clone_expr_fresh(&self.holes[i], &mut self.next_id);
        }
    }

    fn parse_expr(&mut self, code: String, span: Span) -> Expr {
        match self.parse(vec![(code, span)]).map(|mut i| i.pop()) {
            Ok(Some(TopItem::Stmt(Stmt { kind: StmtKind::Expr(e), .. }))) => e,
            Err(d) => {
                self.diags.push(d);
                Expr { id: NodeId(0), kind: ExprKind::None, span }
            }
            _ => Expr { id: NodeId(0), kind: ExprKind::None, span },
        }
    }

    fn function(&mut self, f: &mut FnDef) {
        let mut scope = Scope::default();
        for p in &f.params {
            scope.locals.insert(p.name.clone());
            if let Some(ann) = &p.ann {
                scope.types.insert(p.name.clone(), ann.clone());
                if ann_text(ann) == PARSER {
                    scope.parsers.insert(p.name.clone());
                }
            }
        }
        let mut shared = HashSet::new();
        for s in &f.body {
            crate::constants::assigned_names(s, &mut |n| _ = scope.locals.insert(n.to_string()));
            if let StmtKind::Global(names) = &s.kind {
                shared.extend(names.iter().map(|(n, _)| n.clone()));
            }
        }
        scope.locals.retain(|n| !shared.contains(n));
        scope.parsers.extend(self.global_parsers.iter().filter(|n| !scope.locals.contains(*n)).cloned());
        f.body = self.block(std::mem::take(&mut f.body), &mut scope, true);
    }

    fn block(&mut self, stmts: Vec<Stmt>, scope: &mut Scope, is_outer: bool) -> Vec<Stmt> {
        let mut out = Vec::new();
        for mut s in stmts {
            let span = s.span;
            if let StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, ann } = &s.kind {
                if let Some(ann) = ann {
                    scope.types.insert(n.clone(), ann.clone());
                }
                if self.makes_parser(value) {
                    scope.parsers.insert(n.clone());
                }
                let is_root = match &value.kind {
                    ExprKind::Call { callee, .. } => match &callee.kind {
                        ExprKind::Name(c) => c == PARSER && self.parser_count == 1,
                        ExprKind::Attr { value, name } => {
                            let is_group = matches!(name.as_str(), "add_argument_group" | "add_mutually_exclusive_group");
                            is_group && matches!(&value.kind, ExprKind::Name(v) if scope.roots.contains(v))
                        }
                        _ => false,
                    },
                    _ => false,
                };
                if is_root && is_outer {
                    scope.roots.insert(n.clone());
                } else {
                    scope.roots.remove(n);
                }
            }
            if let Some(calls) = self.set_defaults(&s, scope) {
                out.extend(calls);
                continue;
            }
            for e in s.own_exprs_mut() {
                self.exprs(e, scope, is_outer);
            }
            for b in s.blocks_mut() {
                *b = self.block(std::mem::take(b), scope, false);
            }
            let stops = match &s.kind {
                StmtKind::Expr(Expr { kind: ExprKind::Call { callee, .. }, .. }) => match &callee.kind {
                    ExprKind::Attr { value, name } if name == "error" || name == "exit" => match &value.kind {
                        ExprKind::Name(n) => scope.parsers.contains(n),
                        // `self.parser.error(...)`
                        ExprKind::Attr { name, .. } => name.trim_start_matches('_') == "parser",
                        _ => false,
                    },
                    _ => false,
                },
                _ => false,
            };
            out.push(s);
            if stops {
                // The checker sees that nothing runs after it.
                let error = self.parse_expr("argparse__ArgumentTypeError(\"\")".to_string(), span);
                self.next_id += 1;
                out.push(Stmt { id: NodeId(self.next_id - 1), kind: StmtKind::Raise(Some(error), None), span });
            }
        }
        out
    }

    fn exprs(&mut self, e: &mut Expr, scope: &Scope, is_outer: bool) {
        for c in e.children_mut() {
            self.exprs(c, scope, is_outer);
        }
        let span = e.span;
        let ExprKind::Call { callee, args } = &mut e.kind else { return };
        if is_name(callee, NAMESPACE) {
            self.error("Rat can't make a `Namespace` this way", span, "`parser.parse_args([\"--port\", \"80\"])` makes one from a list");
            return;
        }
        let ExprKind::Attr { value, name } = &mut callee.kind else { return };
        match name.as_str() {
            "add_argument" => {
                let is_root = matches!(&value.kind, ExprKind::Name(n) if scope.roots.contains(n));
                let receiver = value.clone();
                let args = std::mem::take(args);
                *e = self.add_argument(*receiver, args, (is_root && is_outer, span), scope);
            }
            "add_subparsers" => {
                let is_root = matches!(&value.kind, ExprKind::Name(n) if scope.roots.contains(n));
                self.add_subparsers(args, (is_root && is_outer, span));
            }
            "set_defaults" => self.error(
                "`set_defaults` has to be a statement of its own",
                span,
                "write it in its own line: `parser.set_defaults(name=value)`",
            ),
            "print_help" | "print_usage" if args.len() == 1 => {
                let to = match &args[0].value.kind {
                    ExprKind::Attr { value, name } if is_name(value, "sys") => name.clone(),
                    _ => return,
                };
                if to == "stderr" {
                    name.push_str("_error");
                }
                if to == "stderr" || to == "stdout" {
                    args.clear();
                }
            }
            _ => {}
        }
    }

    /// What `e` is, if it is a constant of the program.
    fn constant<'e>(&'e self, e: &'e Expr, scope: &Scope) -> &'e Expr {
        match &e.kind {
            ExprKind::Name(n) if !scope.locals.contains(n) => self.constants.get(n).unwrap_or(e),
            _ => e,
        }
    }

    fn text_of(&self, e: &Expr, scope: &Scope) -> Option<String> {
        match &self.constant(e, scope).kind {
            ExprKind::Str(s) => Some(s.clone()),
            _ => None,
        }
    }

    fn types_of(&self, e: &Expr, scope: &Scope) -> Types {
        match &e.kind {
            ExprKind::None => one("None"),
            ExprKind::Bool(_) => one("bool"),
            ExprKind::Int(_) => one("int"),
            ExprKind::Float(_) => one("float"),
            ExprKind::Str(_) | ExprKind::FString(_) => one("str"),
            ExprKind::Unary { op: UnaryOp::Neg, expr } => self.types_of(expr, scope),
            ExprKind::Name(n) => match scope.types.get(n) {
                Some(ann) => Some(ann_types(ann)),
                None if scope.locals.contains(n) => None,
                None => self.constants.get(n).filter(|c| !is_name(c, n)).and_then(|c| self.types_of(c, scope)),
            },
            ExprKind::List(items) if items.is_empty() => one("list[]"),
            ExprKind::List(items) => {
                let types: Vec<Types> = items.iter().map(|i| self.types_of(i, scope)).collect();
                union(&types.iter().collect::<Vec<_>>()).map(|t| vec![format!("list[{}]", t)])
            }
            ExprKind::Binary { op, left, right } => {
                let (l, r) = (self.types_of(left, scope)?, self.types_of(right, scope)?);
                let is_whole = matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::FloorDiv | BinOp::Mod);
                match (l.as_slice(), r.as_slice()) {
                    ([l], [r]) if is_whole && l == "int" && r == "int" => one("int"),
                    ([l], [r]) if l == "str" && r == "str" && *op == BinOp::Add => one("str"),
                    _ => None,
                }
            }
            ExprKind::IfElse { then, other, .. } => {
                let (mut a, b) = (self.types_of(then, scope)?, self.types_of(other, scope)?);
                a.extend(b);
                Some(a)
            }
            ExprKind::Call { callee, args } => {
                let ExprKind::Attr { value, name } = &callee.kind else {
                    let ExprKind::Name(n) = &callee.kind else { return None };
                    return match self.functions.get(n) {
                        Some(f) => f.ret_ann.as_ref().map(ann_types),
                        None if matches!(n.as_str(), "str" | "int" | "float" | "bool") || self.classes.contains(n) => one(n),
                        None => None,
                    };
                };
                let is_env = match &value.kind {
                    ExprKind::Attr { value, name: of } => name == "get" && of == "environ" && is_name(value, "os"),
                    ExprKind::Name(n) => n == "os" && name == "getenv" || n == "_os__environ" && name == "get",
                    _ => false,
                };
                match args.as_slice() {
                    [_] if is_env => Some(vec!["str".to_string(), "None".to_string()]),
                    [_, other] if is_env => {
                        let mut types = self.types_of(&other.value, scope)?;
                        types.insert(0, "str".to_string());
                        Some(types)
                    }
                    [] if name == "getcwd" && is_name(value, "os") => one("str"),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Checks that `e`, which is the `what` of an argument, means the same when the arguments are read.
    fn check_free(&mut self, e: &Expr, what: &str, scope: &Scope) {
        let mut found = None;
        e.walk(&mut |e| {
            if let ExprKind::Name(n) = &e.kind {
                if scope.locals.contains(n) || self.changing.contains(n) {
                    found = Some((n.clone(), e.span));
                }
            }
        });
        if let Some((name, span)) = found {
            let help = "Rat needs this value again when it reads the arguments, so it can only use names of the whole file that never change";
            self.error(format!("`{}=` can't use the variable `{}` here", what, name), span, help);
        }
    }

    fn new_site(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    /// The number of the function that makes a value of a text with `ty`.
    fn converter(&mut self, ty: &Expr, choices: Option<&Expr>, span: Span, scope: &Scope) -> usize {
        self.check_free(ty, "type", scope);
        if let Some(c) = choices {
            self.check_free(c, "choices", scope);
        }
        let n = self.convert_types.len();
        let mut lines = Vec::new();
        let mut types = None;
        let (function, shown) = match &ty.kind {
            ExprKind::Lambda { params, body } if params.len() == 1 => {
                let body = self.hole(body);
                lines.push(format!("def argparse__lambda_{}({}: str):", n, params[0].name));
                lines.push(format!("    return {}", body));
                (format!("argparse__lambda_{}", n), "<lambda>".to_string())
            }
            ExprKind::Name(name) => {
                types = match self.functions.get(name) {
                    Some(f) => f.ret_ann.as_ref().map(ann_types),
                    None if name == "bool" || self.classes.contains(name) => one(name),
                    None => None,
                };
                let shown = name.rsplit("__").next().unwrap_or(name).to_string();
                (self.hole(ty), shown)
            }
            ExprKind::Attr { name, .. } => (self.hole(ty), name.clone()),
            _ => {
                self.error("`type=` has to be a function or a class here", ty.span, "write a function that takes the text and returns the value");
                (self.hole(ty), String::new())
            }
        };
        lines.push(format!("def argparse__convert_{}(run: int, text: str, has_choices: bool):", n));
        lines.push("    message = \"\"".to_string());
        lines.push("    try:".to_string());
        lines.push(format!("        made = {}(text)", function));
        match choices {
            Some(c) => {
                let c = self.hole(c);
                lines.push(format!("        if not has_choices or made in {}:", c));
                lines.push("            return made".to_string());
                lines.push(format!(
                    "        message = \"invalid choice: \" + repr(str(made)) + \" (choose from \" + \", \".join([repr(str(c)) for c in {}]) + \")\"",
                    c
                ));
            }
            None => lines.push("        return made".to_string()),
        }
        lines.push("    except argparse__ArgumentTypeError as e:".to_string());
        lines.push("        message = str(e)".to_string());
        lines.push("    except (ValueError, TypeError):".to_string());
        lines.push(format!("        message = \"invalid {} value: \" + repr(text)", shown));
        lines.push("    argparse__fail(run, message)".to_string());
        lines.push("    raise argparse__ArgumentTypeError(message)".to_string());
        self.converters.extend(lines.into_iter().map(|l| (l, span)));
        self.convert_types.push(types);
        n
    }

    fn add_argument(&mut self, receiver: Expr, args: Vec<CallArg>, (is_sure, span): (bool, Span), scope: &Scope) -> Expr {
        let nothing = Expr { id: receiver.id, kind: ExprKind::None, span };
        let id = self.new_site();
        let mut names = Vec::new();
        let mut given: HashMap<String, Expr> = HashMap::new();
        for a in &args {
            match &a.name {
                Some(n) => _ = given.insert(n.clone(), a.value.clone()),
                None => match self.text_of(&a.value, scope) {
                    Some(n) => names.push(n),
                    None => {
                        let help = "Rat makes a variable for each argument before the program runs, so it needs names such as `\"--port\"`";
                        self.error("the name of an argument has to be a text here", a.value.span, help);
                        return nothing;
                    }
                },
            }
        }
        let text = |w: &Self, what: &str| given.get(what).and_then(|e| w.text_of(e, scope));
        let is_option = names.iter().any(|n| n.starts_with('-'));
        if names.len() > 1 && names.iter().any(|n| !n.starts_with('-')) {
            self.error("an option starts with `-`", span, "write a name without `-` alone, or start all the names with `-`");
            return nothing;
        }
        let action = match given.get("action") {
            None => "store".to_string(),
            Some(e) if is_name(e, "argparse__BooleanOptionalAction") => "boolean".to_string(),
            Some(e) => match self.text_of(e, scope) {
                Some(a) => a,
                None => {
                    let help = "use one of the actions that have a name, such as `\"store_true\"`, or `argparse.BooleanOptionalAction`";
                    self.error("Rat doesn't support actions of your own", e.span, help);
                    return nothing;
                }
            },
        };
        let allowed = match action.as_str() {
            "store" | "append" | "extend" => "nargs const default type choices required help metavar dest",
            "store_const" | "append_const" => "const default required help metavar dest",
            "store_true" | "store_false" | "count" | "boolean" => "default required help dest",
            "version" => "version help dest default",
            "help" => "help dest default",
            _ => {
                self.error(format!("unknown action `{}`", action), span, "the actions are `store`, `store_true`, `store_false`, `store_const`, `append`, `append_const`, `extend`, `count`, `help` and `version`");
                return nothing;
            }
        };
        for a in &args {
            let Some(n) = a.name.as_deref().filter(|n| *n != "action" && !allowed.split(' ').any(|k| k == *n)) else { continue };
            let what = if action == "store" { String::new() } else { format!(" with the action `{}`", action) };
            self.error(format!("`add_argument` doesn't take `{}`{}", n, what), a.value.span, &format!("it takes: {}", allowed.replace(' ', ", ")));
            return nothing;
        }
        if !is_option && !matches!(action.as_str(), "store" | "append" | "extend") {
            self.error(format!("the action `{}` needs an option, such as `--name`", action), span, "start the name with `--`");
            return nothing;
        }
        if !is_option && given.contains_key("required") {
            self.error("`required` is only for options", span, "`nargs=\"?\"` makes an argument optional");
            return nothing;
        }
        if given.contains_key("dest") && text(self, "dest").is_none() {
            self.error("`dest` has to be a text here", span, "Rat makes a variable with this name before the program runs");
            return nothing;
        }
        let dest = text(self, "dest").unwrap_or_else(|| {
            let long = names.iter().find(|n| n.starts_with("--")).or(names.first());
            long.map_or(String::new(), |n| if is_option { n.trim_start_matches('-').replace('-', "_") } else { n.clone() })
        });
        if dest.is_empty() {
            self.error("this argument needs a name", span, "write `add_argument(\"--name\")` or `add_argument(\"name\")`");
            return nothing;
        }

        let nargs = match given.get("nargs").map(|e| self.constant(e, scope).kind.clone()) {
            _ if !matches!(action.as_str(), "store" | "append" | "extend") => "0".to_string(),
            None | Some(ExprKind::None) => "1".to_string(),
            Some(ExprKind::Int(n)) if n > 0 => format!("={}", n),
            Some(ExprKind::Str(s)) if matches!(s.as_str(), "?" | "*" | "+" | "...") => s,
            Some(_) => {
                self.error("`nargs` has to be a number above 0, `\"?\"`, `\"*\"` or `\"+\"` here", span, "it decides the type of the argument, so Rat has to know it before the program runs");
                return nothing;
            }
        };
        let is_one = matches!(nargs.as_str(), "1" | "?");
        if action == "extend" && is_one || action == "append" && nargs == "?" {
            self.error(format!("the action `{}` doesn't go with this `nargs`", action), span, "`nargs=\"+\"` takes one or more values");
            return nothing;
        }
        let choices = given.get("choices").filter(|c| c.kind != ExprKind::None).cloned();
        let ty = given.get("type").filter(|t| t.kind != ExprKind::None).cloned();
        let (convert, type_name, item) = match &ty {
            None => ("str".to_string(), String::new(), one("str")),
            Some(Expr { kind: ExprKind::Name(n), .. }) if matches!(n.as_str(), "str" | "int" | "float") => (n.clone(), n.clone(), one(n)),
            Some(t) => {
                let n = self.converter(t, choices.as_ref(), span, scope);
                let shown = match &t.kind {
                    ExprKind::Name(n) | ExprKind::Attr { name: n, .. } => n.rsplit("__").next().unwrap_or(n).to_string(),
                    _ => "<lambda>".to_string(),
                };
                (n.to_string(), shown, self.convert_types[n].clone())
            }
        };
        if let (Some(c), "str") = (&choices, convert.as_str()) {
            if self.types_of(self.constant(c, scope), scope).is_some_and(|t| t[0] == "list[int]" || t[0] == "list[float]") {
                self.error("a text is never one of these numbers", c.span, "add `type=int`");
                return nothing;
            }
        }

        // How the code gets the value, and what types it has.
        let q = quote(&dest);
        let of_text = |t: &str| match convert.as_str() {
            "str" => t.to_string(),
            c => format!("{}({})", c, t),
        };
        let is_plain = matches!(convert.as_str(), "str" | "int" | "float");
        let list_of = |types: &Types| {
            let all = types.as_ref()?;
            Some(vec![format!("list[{}]", if all.is_empty() { return None } else { all.join(" | ") })])
        };
        let single = match is_plain {
            true => of_text(&format!("argparse__text(run, {})", q)),
            false => format!("made_{}[argparse__made(run, {})]", convert, q),
        };
        let flat = match (convert.as_str(), is_plain) {
            ("str", _) => format!("argparse__texts(run, {})", q),
            (_, true) => format!("[{} for t in argparse__texts(run, {})]", of_text("t"), q),
            _ => format!("[made_{}[i] for i in argparse__mades(run, {})]", convert, q),
        };
        let rows = match (convert.as_str(), is_plain) {
            ("str", _) => format!("argparse__text_rows(run, {})", q),
            (_, true) => format!("[[{} for t in row] for row in argparse__text_rows(run, {})]", of_text("t"), q),
            _ => format!("[[made_{}[i] for i in row] for row in argparse__made_rows(run, {})]", convert, q),
        };

        for what in ["default", "const"] {
            let Some(e) = given.get(what) else { continue };
            let is_function = |n: &String| {
                let is_builtin = matches!(n.as_str(), "sum" | "max" | "min" | "len" | "sorted" | "print" | "abs" | "any" | "all");
                !scope.locals.contains(n) && (self.functions.contains_key(n) || is_builtin && !self.constants.contains_key(n))
            };
            if matches!(&e.kind, ExprKind::Lambda { .. }) || matches!(&e.kind, ExprKind::Name(n) if is_function(n)) {
                let help = "use a text or `action=\"store_true\"`, and choose the function with an `if`";
                self.error(format!("`{}=` can't be a function here", what), e.span, help);
                return nothing;
            }
        }
        let default = given.get("default").cloned();
        let is_hidden = default.as_ref().and_then(|d| self.text_of(d, scope)).is_some_and(|t| t == "==SUPPRESS==");
        let default_types = default.as_ref().and_then(|d| self.types_of(d, scope));
        let is_text = |types: &Types| types.as_ref().is_some_and(|t| t[0] == "str" && t.iter().all(|t| t == "str" || t == "None"));
        let may_be_none = default_types.as_ref().is_some_and(|t| t.iter().any(|t| t == "None"));
        let uses_locals = default.as_ref().is_some_and(|d| {
            let mut found = false;
            d.walk(&mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if scope.locals.contains(n) || self.changing.contains(n)));
            found
        });
        // A text goes through the type, and so can a local number.
        let same = default_types.as_ref().is_some_and(|t| matches!(t.as_slice(), [t] if *t == convert || t == "int" && convert == "float"));
        let as_text = action == "store" && is_one && !is_hidden && (is_text(&default_types) || uses_locals && same);
        let is_tuple = default.as_ref().is_some_and(|d| matches!(self.constant(d, scope).kind, ExprKind::Tuple(_)));
        if !is_hidden && !is_one && (is_tuple || convert != "str" && is_text(&default_types)) {
            self.error("this default has to be a list", span, "for example `default=[1, 2]`");
            return nothing;
        }

        let mut constant_text = "None".to_string();
        let mut constant = None;
        if let Some(c) = given.get("const") {
            let types = self.types_of(c, scope);
            if action == "store" && nargs != "?" {
                self.error("`const` needs `nargs=\"?\"` here", c.span, "with `nargs=\"?\"` it is the value of `--name` alone");
                return nothing;
            }
            if action == "store" && is_text(&types) {
                constant_text = self.hole(c);
            } else {
                self.check_free(c, "const", scope);
                constant = Some(Value { code: self.hole(c), types });
            }
        }
        let has_default = default.as_ref().is_some_and(|d| d.kind != ExprKind::None) && !is_hidden && !as_text;
        let mut own_default = None;
        if has_default {
            let d = default.clone().unwrap_or(nothing.clone());
            self.check_free(&d, "default", scope);
            own_default = Some(Value { code: format!("({})", self.hole(&d)), types: default_types.clone() });
        }
        let is_required = !is_option && !matches!(nargs.as_str(), "?" | "*" | "...")
            || matches!(given.get("required").map(|r| &r.kind), Some(ExprKind::Bool(true)));
        let mut adds = None;
        let start = own_default.as_ref().map_or(String::new(), |d| format!("{} + ", d.code));
        let value = match action.as_str() {
            "store_true" | "store_false" | "boolean" => Some(Value { code: format!("argparse__flag(run, {})", q), types: one("bool") }),
            "count" => {
                adds = Some("count".to_string());
                Some(Value { code: format!("{}len(argparse__sites(run, {}))", start, q), types: one("int") })
            }
            "store_const" => Some(constant.unwrap_or(Value { code: "None".to_string(), types: one("None") })),
            "append_const" => {
                adds = Some("append_const".to_string());
                constant
            }
            "append" | "extend" => {
                adds = Some(format!("{} {} {}", action, convert, nargs == "1"));
                let (code, types) = match (action.as_str(), nargs.as_str()) {
                    ("append", "1") | ("extend", _) => (flat, list_of(&item)),
                    _ => (rows, list_of(&list_of(&item))),
                };
                Some(Value { code: format!("{}{}", start, code), types })
            }
            "store" => match nargs.as_str() {
                "1" => Some(Value { code: single, types: item }),
                "?" if is_option && constant_text == "None" => {
                    let c = constant.unwrap_or(Value { code: "None".to_string(), types: one("None") });
                    let types = item.zip(c.types).map(|(a, b)| [a, b].concat());
                    Some(Value { code: format!("({} if argparse__is_const(run, {}) else {})", c.code, q, single), types })
                }
                "?" => Some(Value { code: single, types: item }),
                _ => Some(Value { code: flat, types: list_of(&item) }),
            },
            _ => None,
        };
        if action == "append_const" && value.is_none() {
            self.error("the action `append_const` needs `const`", span, "`const` is the value that the option adds");
            return nothing;
        }
        let mut shown = match action.as_str() {
            "store_true" => "\"False\"".to_string(),
            "store_false" => "\"True\"".to_string(),
            _ => "None".to_string(),
        };
        let default_value = if is_hidden || is_required || matches!(action.as_str(), "help" | "version") {
            None
        } else if let Some(d) = own_default {
            let e = default.as_ref();
            let is_quiet = !self.shows_defaults && e.is_some_and(has_call);
            shown = if is_quiet { "\"\"".to_string() } else { format!("str{}", d.code) };
            Some(d)
        } else {
            match action.as_str() {
                "store_true" | "store_false" if default.is_none() => {
                    let code = if action == "store_true" { "False" } else { "True" };
                    Some(Value { code: code.to_string(), types: one("bool") })
                }
                _ if as_text && !may_be_none => None,
                // Without any values, `nargs="*"` gives an empty list.
                _ if !is_option && matches!(nargs.as_str(), "*" | "...") => None,
                _ => Some(Value { code: "None".to_string(), types: one("None") }),
            }
        };
        if is_hidden {
            shown = "\"==SUPPRESS==\"".to_string();
        }
        let default_text = match &default {
            Some(d) if as_text => {
                let code = self.hole(d);
                if is_text(&default_types) { code } else { format!("str({})", code) }
            }
            _ => "None".to_string(),
        };
        if let Some(value) = value {
            self.sites.push(Site {
                id,
                dest: dest.clone(),
                span,
                is_sure: is_sure && !is_hidden,
                given: Some(value),
                default: default_value,
                adds,
            });
        }

        let mut code_of = |what: &str| given.get(what).map_or("None".to_string(), |e| self.hole(e));
        let (mut help, version) = (code_of("help"), code_of("version"));
        if help == "None" && action == "version" {
            help = quote("show program's version number and exit");
        }

        let required = if given.contains_key("required") { code_of("required") } else { "False".to_string() };
        let choices = choices.map_or("None".to_string(), |c| format!("[str(c) for c in {}]", self.hole(&c)));
        let metavar = match given.get("metavar") {
            None => "None".to_string(),
            Some(Expr { kind: ExprKind::Tuple(all), .. }) => {
                let all: Vec<String> = all.iter().map(|e| self.hole(e)).collect();
                format!("[{}]", all.join(", "))
            }
            Some(e) if e.kind == ExprKind::None => "None".to_string(),
            Some(e) => format!("[{}]", self.hole(e)),
        };
        let texts = |all: &[&str]| format!("[{}]", all.iter().map(|t| quote(t)).collect::<Vec<_>>().join(", "));
        let all_names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
        let spec = texts(&[&action, &convert, &type_name, &nargs, &dest]);
        let receiver = self.hole(&receiver);
        let code = format!(
            "{}.add_argument({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {})",
            receiver, id, texts(&all_names), spec, required, choices, metavar, help, shown, default_text, constant_text, version
        );
        self.parse_expr(code, span)
    }

    fn add_subparsers(&mut self, args: &mut Vec<CallArg>, (is_sure, span): (bool, Span)) {
        let id = self.new_site();
        let given = |what: &str| args.iter().find(|a| a.name.as_deref() == Some(what)).map(|a| a.value.kind.clone());
        let is_required = match given("required") {
            None | Some(ExprKind::Bool(false)) => false,
            Some(ExprKind::Bool(true)) => true,
            Some(_) => {
                self.error("`required` has to be `True` or `False` here", span, "it decides whether the command can be None");
                return;
            }
        };
        match given("dest") {
            None | Some(ExprKind::None) => {}
            Some(ExprKind::Str(dest)) => self.sites.push(Site {
                id,
                span,
                is_sure,
                given: Some(Value { code: format!("argparse__text(run, {})", quote(&dest)), types: one("str") }),
                default: (!is_required).then(|| Value { code: "None".to_string(), types: one("None") }),
                adds: None,
                dest,
            }),
            Some(_) => self.error("`dest` has to be a text here", span, "Rat makes a variable with this name before the program runs"),
        }
        let site = self.parse_expr(id.to_string(), span);
        args.insert(0, CallArg { name: None, span, value: site });
    }

    /// The calls for `parser.set_defaults(a=1, b=2)`.
    fn set_defaults(&mut self, s: &Stmt, scope: &Scope) -> Option<Vec<Stmt>> {
        let StmtKind::Expr(Expr { kind: ExprKind::Call { callee, args }, .. }) = &s.kind else { return None };
        let ExprKind::Attr { value: receiver, name } = &callee.kind else { return None };
        if name != "set_defaults" {
            return None;
        }
        let mut out = Vec::new();
        for a in args {
            let span = a.value.span;
            let Some(dest) = a.name.clone() else {
                self.error("`set_defaults` needs names", span, "for example `parser.set_defaults(port=80)`");
                continue;
            };
            if let ExprKind::Lambda { .. } = &a.value.kind {
                self.error(format!("`{}` can't be a `lambda` here", dest), span, "write a function with `def` and use its name");
                continue;
            }
            let id = self.new_site();
            let function = match &a.value.kind {
                ExprKind::Name(n) if !scope.locals.contains(n) && self.functions.contains_key(n) => Some(n.clone()),
                _ => None,
            };
            let types = self.types_of(&a.value, scope);
            let is_text = types.as_ref().is_some_and(|t| t.len() == 1 && t[0] == "str");
            let mut site = Site { id, dest: dest.clone(), span, is_sure: false, given: None, default: None, adds: None };
            let as_text = Value { code: format!("argparse__text(run, {})", quote(&dest)), types: one("str") };
            let (shown, text) = if let Some(f) = function {
                self.handlers.entry(dest.clone()).or_default().push(f.clone());
                site.given = Some(as_text);
                ("None".to_string(), quote(&f))
            } else if is_text {
                site.given = Some(as_text);
                ("None".to_string(), self.hole(&a.value))
            } else {
                self.check_free(&a.value, &dest, scope);
                let value = self.hole(&a.value);
                let shown = if a.value.kind == ExprKind::None { "None".to_string() } else { format!("str({})", value) };
                site.default = Some(Value { code: format!("({})", value), types });
                (shown, "None".to_string())
            };
            self.sites.push(site);
            let to = self.hole(receiver);
            let call = self.parse_expr(format!("{}.set_default({}, {}, {}, {})", to, id, quote(&dest), shown, text), span);
            self.next_id += 1;
            out.push(Stmt { id: NodeId(self.next_id - 1), kind: StmtKind::Expr(call), span: s.span });
        }
        Some(out)
    }

    /// Rewrites `args.func(args)`, `vars(args)`, `getattr(args, "x")` and `hasattr(args, "x")`.
    fn use_names(&mut self, program: &mut Program) {
        let is_ours = |i: &TopItem| match i {
            TopItem::Func(f) => crate::modules::is_bundled_name(&f.name),
            TopItem::Class(c) => crate::modules::is_bundled_name(&c.name),
            _ => false,
        };
        let dests: HashSet<String> = self.sites.iter().map(|s| s.dest.clone()).collect();
        let handlers: HashSet<String> = self.handlers.values().flatten().cloned().collect();
        for item in &mut program.items {
            if is_ours(item) {
                continue;
            }
            if let TopItem::Func(f) = item {
                // `def run(args):` gets the arguments, as nothing else says what `args` is.
                let is_handler = handlers.contains(&f.name);
                for (i, p) in f.params.iter_mut().enumerate().filter(|(_, p)| p.ann.is_none() && p.default.is_none()) {
                    if is_handler && i == 0 || ["args", "opts", "options", "ns", "namespace"].contains(&p.name.as_str()) {
                        p.ann = Some(TypeAnn { kind: TypeAnnKind::Named(NAMESPACE.to_string()), span: p.span });
                    }
                }
                if is_handler {
                    self.functions.insert(f.name.clone(), f.clone());
                }
            }
            let mut alone = HashSet::new();
            fn statements(stmts: &[Stmt], out: &mut HashSet<NodeId>) {
                for s in stmts {
                    if let StmtKind::Expr(e) = &s.kind {
                        out.insert(e.id);
                    }
                    s.blocks().into_iter().for_each(|b| statements(b, out));
                }
            }
            match &*item {
                TopItem::Func(f) => statements(&f.body, &mut alone),
                TopItem::Class(c) => c.methods.iter().for_each(|m| statements(&m.body, &mut alone)),
                TopItem::Stmt(s) => statements(std::slice::from_ref(s), &mut alone),
                _ => {}
            }
            let mut found = Vec::new();
            visit(item, &mut |e| found.extend(self.use_name(e, &dests, &alone)));
            visit(item, &mut |e| if is_name(e, "argparse__vars_of") {
                self.wants_vars = Some(e.span);
            });
        }
    }

    fn use_name(&mut self, e: &mut Expr, dests: &HashSet<String>, alone: &HashSet<NodeId>) -> Option<()> {
        let span = e.span;
        // `vars(args)["x"]`
        if let ExprKind::Index { value, index } = &e.kind {
            if let (ExprKind::Call { callee, args }, ExprKind::Str(name)) = (&value.kind, &index.kind) {
                if is_name(callee, "argparse__vars_of") && dests.contains(name) {
                    let object = Box::new(args[0].value.clone());
                    e.kind = ExprKind::Attr { value: object, name: field(name) };
                }
            }
            return None;
        }
        let ExprKind::Call { callee, args } = &mut e.kind else { return None };
        let text = |a: &CallArg| if let ExprKind::Str(s) = &a.value.kind { Some(s.clone()).filter(|s| dests.contains(s)) } else { None };
        match &mut callee.kind {
            ExprKind::Name(n) if n == "vars" && args.len() == 1 && !self.functions.contains_key("vars") => {
                *n = "argparse__vars_of".to_string();
            }
            ExprKind::Name(n) if n == "hasattr" && args.len() == 2 => {
                let name = text(&args[1])?;
                let object = self.hole(&args[0].value);
                *e = self.parse_expr(format!("{}.rat_has({})", object, quote(&name)), span);
            }
            ExprKind::Name(n) if n == "getattr" && (args.len() == 2 || args.len() == 3) => {
                let name = text(&args[1])?;
                let object = self.hole(&args[0].value);
                let read = format!("{}.{}", object, field(&name));
                let code = match args.get(2) {
                    Some(other) => format!("({} if {}.rat_has({}) else {})", read, object, quote(&name), self.hole(&other.value)),
                    None => read,
                };
                *e = self.parse_expr(code, span);
            }
            ExprKind::Attr { value, name } if self.handlers.contains_key(name) => {
                let is_alone = alone.contains(&e.id);
                self.calls.push((name.clone(), args.len(), is_alone, span));
                let object = CallArg { name: None, span: value.span, value: (**value).clone() };
                let function = format!("argparse__{}_{}", if is_alone { "do" } else { "call" }, name);
                args.insert(0, object);
                callee.kind = ExprKind::Name(function);
            }
            _ => {}
        }
        None
    }

    fn write(&mut self, span: Span) -> Vec<(String, Span)> {
        let span = self.sites.first().map_or(span, |s| s.span);
        let mut dests: Vec<String> = Vec::new();
        for s in &self.sites {
            if !dests.contains(&s.dest) {
                dests.push(s.dest.clone());
            }
        }
        let mut lines: Vec<(String, Span)> = std::mem::take(&mut self.converters);
        let mut add = |text: String, span: Span| lines.push((text, span));
        add(format!("class {}:", NAMESPACE), span);
        add("    def __init__(self, run: int):".to_string(), span);
        for (n, types) in self.convert_types.iter().enumerate() {
            match types.as_ref().map(|t| t.join(" | ")) {
                Some(t) => add(format!("        made_{}: list[{}] = []", n, t), span),
                None => add(format!("        made_{} = []", n), span),
            }
        }
        if !self.convert_types.is_empty() {
            add("        while True:".to_string(), span);
            add("            kind, text, has_choices = argparse__next_text(run)".to_string(), span);
            add("            if kind < 0:".to_string(), span);
            add("                break".to_string(), span);
            for n in 0..self.convert_types.len() {
                add(format!("            if kind == {}:", n), span);
                add(format!("                made_{}.append(argparse__convert_{}(run, text, has_choices))", n, n), span);
            }
        }
        add("        help = argparse__finish(run)".to_string(), span);
        add("        if help is not None:".to_string(), span);
        add("            print(help, end=\"\")".to_string(), span);
        add("            argparse__leave(0, None)".to_string(), span);
        add("        self.rat_names = argparse__names(run)".to_string(), span);
        add("        self.rat_extras = argparse__extras(run)".to_string(), span);
        let mut later: Vec<(String, Span)> = Vec::new();
        let mut all_types: Vec<Types> = Vec::new();
        for dest in &dests {
            let sites: Vec<&Site> = self.sites.iter().filter(|s| s.dest == *dest).collect();
            let (at, q, f) = (sites[0].span, quote(dest), field(dest));
            // All the options that add to one list.
            let adding: Vec<&&Site> = sites.iter().filter(|s| s.adds.is_some()).collect();
            if let Some(odd) = adding.iter().find(|s| s.adds != adding[0].adds) {
                let help = "they need the same `action`, `type` and `nargs`";
                self.diags.push(Diagnostic::new(format!("two arguments add different values to `{}`", dest), odd.span).with_help(help.to_string()));
            }
            let mut sources: Vec<(String, String, &Types)> = Vec::new();
            for s in &sites {
                if let Some(v) = &s.given {
                    let mut code = v.code.clone();
                    if s.adds.as_deref() == Some("append_const") {
                        let mut item = String::new();
                        for (i, other) in adding.iter().enumerate() {
                            let value = other.given.as_ref().map_or("None", |g| g.code.as_str());
                            item += &if i + 1 < adding.len() { format!("{} if i == {} else ", value, other.id) } else { value.to_string() };
                        }
                        code = format!("[{} for i in argparse__sites(run, {})]", item, q);
                        if let Some(d) = &s.default.as_ref().filter(|d| d.code != "None") {
                            code = format!("{} + {}", d.code, code);
                        }
                    }
                    sources.push((format!("argparse__is_given(run, {}, {})", q, s.id), code, &v.types));
                }
                if let Some(d) = &s.default {
                    sources.push((format!("argparse__is_default(run, {}, {})", q, s.id), d.code.clone(), &d.types));
                }
            }
            // Each `append_const` has the type of its own value only.
            let constants = adding.iter().filter(|s| s.adds.as_deref() == Some("append_const"));
            let items: Vec<&Types> = constants.filter_map(|s| s.given.as_ref()).map(|g| &g.types).collect();
            let of_items: Types = union(&items).map(|t| vec![format!("list[{}]", t)]);
            let known = if items.is_empty() {
                union(&sources.iter().map(|s| s.2).collect::<Vec<_>>())
            } else {
                let defaults = sites.iter().filter_map(|s| s.default.as_ref()).map(|d| &d.types);
                union(&defaults.chain([&of_items]).collect::<Vec<_>>())
            };
            let is_sure = sites.iter().any(|s| s.is_sure);
            let mut code = String::new();
            for (i, (test, value, _)) in sources.iter().enumerate() {
                if is_sure {
                    code += &if i + 1 < sources.len() { format!("({} if {} else ", value, test) } else { value.clone() };
                } else {
                    code += &format!("([{}] if {} else ", value, test);
                }
            }
            let parens = if is_sure { sources.len() - 1 } else { sources.len() };
            code += if is_sure { "" } else { "[]" };
            code += &")".repeat(parens);
            if is_sure {
                let ann = known.as_ref().map_or(String::new(), |t| format!(": {}", t));
                add(format!("        self.{}{} = {}", f, ann, code), at);
            } else {
                let ann = known.as_ref().map_or(String::new(), |t| format!(": list[{}]", t));
                add(format!("        self.rat_at_{}{} = {}", f, ann, code), at);
                let message = quote(&format!("'Namespace' object has no attribute '{}'", dest));
                let mut line = |text: String| later.push((text, at));
                line("    @property".to_string());
                line(format!("    def {}(self):", f));
                line(format!("        if not self.rat_at_{}:", f));
                line(format!("            raise AttributeError({})", message));
                line(format!("        return self.rat_at_{}[0]", f));
                if let Some(t) = &known {
                    line(format!("    @{}.setter", f));
                    line(format!("    def {}(self, value: {}):", f, t));
                    line(format!("        if not self.rat_at_{}:", f));
                    line(format!("            self.rat_names.append({})", q));
                    line(format!("        self.rat_at_{} = [value]", f));
                }
            }
            all_types.push(known.map(|t| t.split(" | ").map(|t| t.to_string()).collect()));
        }
        add("        argparse__done(run)".to_string(), span);
        later.into_iter().for_each(|(l, s)| add(l, s));
        add("    def rat_has(self, name: str) -> bool:".to_string(), span);
        add("        return name in self.rat_names".to_string(), span);
        add("    def __repr__(self) -> str:".to_string(), span);
        add("        parts: list[str] = []".to_string(), span);
        add("        for name in self.rat_names:".to_string(), span);
        for dest in &dests {
            add(format!("            if name == {}:", quote(dest)), span);
            if self.handlers.contains_key(dest) {
                add(format!("                parts.append({} + str(self.{}) + \">\")", quote(&format!("{}=<function ", dest)), field(dest)), span);
            } else {
                let is_word = dest.chars().all(|c| c.is_alphanumeric() || c == '_') && !dest.starts_with(|c: char| c.is_ascii_digit());
                let start = if is_word { format!("{}=", dest) } else { format!("{}: ", quote(dest)) };
                add(format!("                parts.append({} + repr(self.{}))", quote(&start), field(dest)), span);
            }
        }
        if dests.is_empty() {
            add("            parts.append(name)".to_string(), span);
        }
        add("        return \"Namespace(\" + \", \".join(parts) + \")\"".to_string(), span);

        if let Some(at) = self.wants_vars {
            match union(&all_types.iter().collect::<Vec<_>>()) {
                Some(t) => {
                    add(format!("def argparse__vars_of(space: {}) -> dict[str, {}]:", NAMESPACE, t), at);
                    add(format!("    found: dict[str, {}] = {{}}", t), at);
                    add("    for name in space.rat_names:".to_string(), at);
                    for dest in &dests {
                        add(format!("        if name == {}:", quote(dest)), at);
                        add(format!("            found[name] = space.{}", field(dest)), at);
                    }
                    add("    return found".to_string(), at);
                }
                None => {
                    let help = "write the arguments that you need: `{\"port\": args.port}`";
                    self.diags.push(Diagnostic::new("Rat can't find one type for all these arguments", at).with_help(help.to_string()));
                }
            }
        }

        let mut written = HashSet::new();
        for (dest, count, is_alone, at) in std::mem::take(&mut self.calls) {
            if !written.insert((dest.clone(), is_alone)) {
                continue;
            }
            let names = self.handlers[&dest].clone();
            let functions: Vec<&FnDef> = names.iter().filter_map(|n| self.functions.get(n)).collect();
            let params: Vec<String> = (0..count)
                .map(|i| {
                    let ann = functions.iter().find_map(|f| f.params.get(i).and_then(|p| p.ann.as_ref()));
                    format!(", a{}: {}", i, ann.map_or("int".to_string(), ann_text))
                })
                .collect();
            let gives = |f: &FnDef| {
                let mut found = false;
                fn look(stmts: &[Stmt], found: &mut bool) {
                    for s in stmts {
                        *found |= matches!(&s.kind, StmtKind::Return(Some(e)) if e.kind != ExprKind::None);
                        s.blocks().into_iter().for_each(|b| look(b, found));
                    }
                }
                look(&f.body, &mut found);
                found
            };
            let any_gives = !is_alone && functions.iter().any(|f| gives(f));
            let types: Vec<Types> = functions
                .iter()
                .map(|f| if gives(f) { f.ret_ann.as_ref().map(ann_types) } else { one("None") })
                .collect();
            let ret = match union(&types.iter().collect::<Vec<_>>()) {
                Some(t) if any_gives => format!(" -> {}", t),
                _ => String::new(),
            };
            let kind = if is_alone { "do" } else { "call" };
            add(format!("def argparse__{}_{}(space: {}{}){}:", kind, dest, NAMESPACE, params.concat(), ret), at);
            add(format!("    name = space.{}", field(&dest)), at);
            let values: Vec<String> = (0..count).map(|i| format!("a{}", i)).collect();
            let mut seen = HashSet::new();
            for f in functions.iter().filter(|f| seen.insert(&f.name)) {
                add(format!("    if name == {}:", quote(&f.name)), at);
                let call = format!("{}({})", f.name, values.join(", "));
                if any_gives && gives(f) {
                    add(format!("        return {}", call), at);
                } else {
                    add(format!("        {}", call), at);
                    add(format!("        return{}", if any_gives { " None" } else { "" }), at);
                }
            }
            add("    raise TypeError(\"'NoneType' object is not callable\")".to_string(), at);
        }
        lines
    }
}
