//! Finds the fields that a class doesn't declare, but gives a value in `__init__`.
//!
//! `add` gives each a type that stands for "not known yet", before a class gets the members of its
//! parents. Later `set_types` lets the checker find out what the values are, as often as that
//! helps, and puts the real types in.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::members::{CLASS_GET, GET, PUT};
use crate::types::{unmangle_display, Type};
use std::collections::{HashMap, HashSet};

/// Starts the name of the type of such a field.
pub const FOUND: &str = "__rat_found_";

/// The type of a field, if it isn't known yet.
pub fn unknown_type(ann: &TypeAnn) -> Option<&str> {
    match &ann.kind {
        TypeAnnKind::Named(n) if n.starts_with(FOUND) => Some(n),
        _ => None,
    }
}

/// `f` in `self.f`.
fn own_field(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Attr { value, name } if matches!(&value.kind, ExprKind::Name(n) if n == "self") => Some(name),
        _ => None,
    }
}

/// The fields that an assignment to `target` sets.
fn set_fields(target: &Expr) -> Vec<(&str, Span)> {
    match &target.kind {
        ExprKind::Tuple(items) | ExprKind::List(items) => items.iter().flat_map(set_fields).collect(),
        _ => own_field(target).map(|n| (n, target.span)).into_iter().collect(),
    }
}

fn blocks(s: &Stmt) -> Vec<&[Stmt]> {
    match &s.kind {
        StmtKind::If { branches, else_body } => {
            branches.iter().map(|(_, b)| b.as_slice()).chain(else_body.as_deref()).collect()
        }
        StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } => vec![body],
        StmtKind::Try { body, handlers, else_body, finally_body } => std::iter::once(body.as_slice())
            .chain(handlers.iter().map(|h| h.body.as_slice()))
            .chain(else_body.as_deref())
            .chain(finally_body.as_deref())
            .collect(),
        StmtKind::Match { arms, .. } => arms.iter().map(|a| a.body.as_slice()).collect(),
        _ => Vec::new(),
    }
}

fn walk<'a>(stmts: &'a [Stmt], visit: &mut impl FnMut(&'a Stmt)) {
    for s in stmts {
        visit(s);
        blocks(s).into_iter().for_each(|b| walk(b, visit));
    }
}

fn returns(s: &Stmt) -> bool {
    let mut found = false;
    walk(std::slice::from_ref(s), &mut |s| found |= matches!(s.kind, StmtKind::Return(_)));
    found
}

/// Does `stmts` always give `self.field` a value, unless it raises an exception?
fn always_sets(stmts: &[Stmt], field: &str) -> bool {
    for s in stmts {
        let sets = match &s.kind {
            StmtKind::Raise(..) => true,
            StmtKind::Assign { target, .. } => set_fields(target).iter().any(|(n, _)| *n == field),
            StmtKind::With { body, .. } => always_sets(body, field),
            StmtKind::If { else_body: Some(_), .. } | StmtKind::Match { .. } => {
                blocks(s).into_iter().all(|b| always_sets(b, field))
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                let sets_in = |b: &Option<Vec<Stmt>>| b.as_ref().is_some_and(|b| always_sets(b, field));
                sets_in(finally_body)
                    || (always_sets(body, field) || sets_in(else_body))
                        && handlers.iter().all(|h| always_sets(&h.body, field))
            }
            _ => false,
        };
        if sets {
            return true;
        }
        if returns(s) {
            return false;
        }
    }
    false
}

/// Adds the fields that `__init__` sets to their classes.
pub fn add(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let mut bases: HashMap<String, String> = HashMap::new();
    // The names of the members that each class has itself.
    let mut members: HashMap<String, HashSet<String>> = HashMap::new();
    for item in &program.items {
        let TopItem::Class(c) = item else { continue };
        if let Some((base, _)) = &c.base {
            bases.insert(c.name.clone(), base.clone());
        }
        let mut own: HashSet<String> = c.fields.iter().map(|f| f.name.clone()).collect();
        for m in &c.methods {
            let name = [GET, CLASS_GET, PUT].iter().find_map(|p| m.name.strip_prefix(p));
            own.insert(name.unwrap_or(&m.name).to_string());
        }
        members.insert(c.name.clone(), own);
    }
    let parents = |name: &str| {
        let mut out: Vec<String> = Vec::new();
        let mut at = name;
        while let Some(base) = bases.get(at).filter(|b| !out.contains(b)) {
            out.push(base.clone());
            at = base;
        }
        out
    };
    let mut classes: Vec<(Vec<String>, &mut ClassDef)> = program
        .items
        .iter_mut()
        .filter_map(|i| match i {
            TopItem::Class(c) => Some((parents(&c.name), c)),
            _ => None,
        })
        .collect();
    // A field belongs to the first class that sets it.
    classes.sort_by_key(|(parents, _)| parents.len());

    let mut diags = Vec::new();
    for (parents, c) in classes {
        let Some(init) = c.methods.iter().find(|m| m.name == "__init__") else { continue };
        let mut found: Vec<(String, Span, Option<TypeAnn>)> = Vec::new();
        walk(&init.body, &mut |s| {
            let StmtKind::Assign { target, ann, .. } = &s.kind else { return };
            for (name, span) in set_fields(target) {
                match found.iter_mut().find(|(n, ..)| n == name) {
                    Some((_, _, known)) if known.is_none() => *known = ann.clone(),
                    Some(_) => {}
                    None => found.push((name.to_string(), span, ann.clone())),
                }
            }
        });
        let is_known = |name: &str| {
            std::iter::once(&c.name).chain(&parents).any(|c| members.get(c).is_some_and(|m| m.contains(name)))
        };
        found.retain(|(name, ..)| !is_known(name));
        for (name, span, ann) in found {
            if !always_sets(&init.body, &name) {
                let class = unmangle_display(&c.name);
                let msg = format!("`{}.__init__` doesn't always give `self.{}` a value", class, name);
                let help = format!("set it first, or declare it in the class, such as `{}: int = 0`", name);
                diags.push(Diagnostic::new(msg, span).with_help(help));
            }
            let kind = TypeAnnKind::Named(format!("{}{}.{}", FOUND, c.name, name));
            let ann = ann.unwrap_or(TypeAnn { kind, span });
            members.entry(c.name.clone()).or_default().insert(name.clone());
            c.fields.push(FieldDef { name, ann, default: None, is_made_each: false, span });
        }
    }
    if diags.is_empty() { Ok(()) } else { Err(diags) }
}

/// Gives the fields without a type the one of their values.
pub fn set_types(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    loop {
        let bare = crate::bare::left(program);
        let mut left: Vec<(String, String, Span)> = Vec::new();
        for item in &program.items {
            let TopItem::Class(c) = item else { continue };
            for f in &c.fields {
                if let Some(id) = unknown_type(&f.ann).filter(|id| !crate::bare::is_bare(id)) {
                    if !left.iter().any(|(i, ..)| i == id) {
                        left.push((id.to_string(), f.name.clone(), f.span));
                    }
                }
            }
        }
        if left.is_empty() && bare.is_empty() {
            return Ok(());
        }
        let (types, collections, errors) = crate::check::infer::found_types(program, &values(program));
        let anns: HashMap<&String, TypeAnnKind> =
            types.iter().filter(|(_, t)| **t != Type::None).filter_map(|(id, ty)| Some((id, to_ann(ty, Span::dummy())?.kind))).collect();
        let chosen = collections.choose(&bare);
        crate::bare::put(program, &chosen);
        if anns.is_empty() && !chosen.is_empty() {
            continue;
        }
        if anns.is_empty() && !bare.is_empty() {
            return Err(collections.errors(&bare));
        }
        if anns.is_empty() {
            // What is wrong elsewhere can be the reason.
            let inits: Vec<Span> = program
                .items
                .iter()
                .filter_map(|i| match i {
                    TopItem::Class(c) if c.fields.iter().any(|f| unknown_type(&f.ann).is_some()) => Some(c),
                    _ => None,
                })
                .flat_map(|c| c.methods.iter().filter(|m| m.name == "__init__").map(|m| m.span))
                .collect();
            let mut other: Vec<Diagnostic> = errors;
            other.retain(|d| inits.iter().any(|s| s.file == d.span.file && (s.start..s.end).contains(&d.span.start)));
            if !other.is_empty() {
                return Err(other);
            }
            return Err(left
                .iter()
                .map(|(id, name, span)| {
                    let (msg, example) = match types.get(id) {
                        Some(Type::List(_)) => ("what this list holds isn't known", "list[int] = []"),
                        Some(Type::Set(_)) => ("what this set holds isn't known", "set[int] = set()"),
                        Some(Type::Dict(..)) => ("what this dict holds isn't known", "dict[str, int] = {}"),
                        Some(Type::None) => ("what this can be other than None isn't known", "int | None = None"),
                        _ => ("the type of this field isn't known", "int = 0"),
                    };
                    let help = format!("write its type: `self.{}: {}`", name, example);
                    Diagnostic::new(msg, *span).with_help(help)
                })
                .collect());
        }
        for item in &mut program.items {
            let TopItem::Class(c) = item else { continue };
            for f in &mut c.fields {
                if let Some(kind) = unknown_type(&f.ann).and_then(|id| anns.get(&id.to_string())) {
                    f.ann = TypeAnn { kind: kind.clone(), span: f.span };
                }
            }
        }
    }
}

/// An expression whose value a field gets.
pub struct Value {
    /// The type that stands for the one of the field.
    pub field: String,
    pub expr: NodeId,
    /// Where it is in the value, for `self.a, self.b = 1, 2`.
    pub item: Option<usize>,
}

fn values(program: &Program) -> Vec<Value> {
    let mut out = Vec::new();
    for item in &program.items {
        let TopItem::Class(c) = item else { continue };
        let unknown: HashMap<&str, &str> =
            c.fields.iter().filter_map(|f| Some((f.name.as_str(), unknown_type(&f.ann)?))).collect();
        if unknown.is_empty() {
            continue;
        }
        let mut add = |target: &Expr, value: &Expr, item: Option<usize>| {
            if let Some(id) = own_field(target).and_then(|n| unknown.get(n)) {
                out.push(Value { field: id.to_string(), expr: value.id, item });
            }
        };
        for m in &c.methods {
            walk(&m.body, &mut |s| match &s.kind {
                StmtKind::Assign { target, value, .. } => match (&target.kind, &value.kind) {
                    (ExprKind::Tuple(ts), ExprKind::Tuple(vs)) if ts.len() == vs.len() => {
                        ts.iter().zip(vs).for_each(|(t, v)| add(t, v, None));
                    }
                    (ExprKind::Tuple(ts), _) => {
                        ts.iter().enumerate().for_each(|(i, t)| add(t, value, Some(i)));
                    }
                    _ => add(target, value, None),
                },
                StmtKind::AugAssign { target, value, op } if !matches!(op, AugOp::Mul) => add(target, value, None),
                _ => {}
            });
        }
    }
    out
}

/// The type of a field that gets values of the types `types`, the first one in `__init__`.
pub fn common_type(types: &[Type]) -> Option<Type> {
    let has_none = types.iter().any(|t| matches!(t, Type::None | Type::Optional(_)));
    let mut plain = types.iter().map(Type::not_none).filter(|t| !matches!(t, Type::None | Type::Unknown | Type::Var(_)));
    let mut ty = plain.next()?.clone();
    for t in plain {
        if ty == Type::Int && *t == Type::Float || ty.has_unresolved_var() && !t.has_unresolved_var() {
            ty = t.clone();
        }
    }
    Some(if has_none { Type::Optional(Box::new(ty)) } else { ty })
}

/// The type as it is written in a program.
pub fn to_ann(ty: &Type, span: Span) -> Option<TypeAnn> {
    let all = |ts: &[Type]| ts.iter().map(|t| to_ann(t, span)).collect::<Option<Vec<_>>>();
    let named = |n: &str| TypeAnnKind::Named(n.to_string());
    let generic = |n: &str, ts: &[Type]| Some(TypeAnnKind::Generic(n.to_string(), all(ts)?));
    let one = |n: &str, t: &Type| generic(n, std::slice::from_ref(t));
    let kind = match ty {
        Type::Int => named("int"),
        Type::Float => named("float"),
        Type::Bool => named("bool"),
        Type::Str => named("str"),
        Type::Bytes => named("bytes"),
        Type::Any => named("Any"),
        Type::None => TypeAnnKind::None,
        Type::File => named("File"),
        Type::BinaryFile => named("BinaryIO"),
        Type::Exception => named("Exception"),
        Type::List(t) => one("list", t)?,
        Type::Set(t) => one("set", t)?,
        Type::Mutex(t) => one("Mutex", t)?,
        Type::Dict(k, v) => TypeAnnKind::Generic("dict".to_string(), vec![to_ann(k, span)?, to_ann(v, span)?]),
        Type::Tuple(ts) => generic("tuple", ts)?,
        Type::Items(t) => {
            let dots = TypeAnn { kind: named(crate::parser::ANY_LENGTH), span };
            TypeAnnKind::Generic("tuple".to_string(), vec![to_ann(t, span)?, dots])
        }
        Type::Class(n) | Type::Protocol(n) | Type::Param(n) => named(n),
        Type::Enum(n, ts) if ts.is_empty() => named(n),
        Type::GenericClass(n, ts) | Type::Enum(n, ts) => generic(n, ts)?,
        Type::Optional(t) => TypeAnnKind::Union(vec![to_ann(t, span)?, TypeAnn { kind: TypeAnnKind::None, span }]),
        Type::Union(ts) => TypeAnnKind::Union(all(ts)?),
        Type::Fn(ps, r) => {
            let params = TypeAnn { kind: TypeAnnKind::ParamList(all(ps)?), span };
            TypeAnnKind::Generic("Callable".to_string(), vec![params, to_ann(r, span)?])
        }
        _ => return None,
    };
    Some(TypeAnn { kind, span })
}
