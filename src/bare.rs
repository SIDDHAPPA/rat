//! Finds what a `list`, `set`, `dict` or `tuple` holds if its type doesn't say.
//!
//! `mark` gives each a type that stands for "not known yet". While types are checked, calls note
//! what they pass for a parameter, and `choose` picks the type if that is clear.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::fields::{to_ann, unknown_type, FOUND};
use crate::processes::{types, types_in};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Comes after `FOUND`, before a number, the place (`PARAM` or `OTHER`) and the name of the type.
const BARE: &str = "bare:";
const PARAM: &str = "param";
const OTHER: &str = "other";
const TUPLE: &str = "tuple";

/// How many types a collection needs, or None if that depends on the values.
fn parts(name: &str) -> Option<Option<usize>> {
    Some(match name {
        "tuple" | "Tuple" => None,
        "list" | "List" | "set" | "Set" | "collections__Counter" | "collections__deque" => Some(1),
        "dict" | "Dict" | "hashdict" | "collections__defaultdict" => Some(2),
        _ => return None,
    })
}

/// The place and the name of the type that `id` belongs to.
fn split(id: &str) -> Option<(&str, &str)> {
    let mut words = id.strip_prefix(FOUND)?.strip_prefix(BARE)?.splitn(3, ':');
    words.next()?;
    Some((words.next()?, words.next()?))
}

pub fn is_bare(id: &str) -> bool {
    split(id).is_some()
}

/// Gives every collection without item types new ones that aren't known yet.
pub fn mark(program: &mut Program) {
    let own: HashSet<String> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Class(c) => Some(&c.name),
            TopItem::Enum(e) => Some(&e.name),
            _ => None,
        })
        .filter(|n| !n.contains("__"))
        .cloned()
        .collect();
    let mut count = 0;
    let mut change = |ann: &mut TypeAnn, place: &str| {
        let TypeAnnKind::Named(name) = &ann.kind else { return };
        let Some(parts) = parts(name).filter(|_| !own.contains(name)) else { return };
        let mut new = || {
            count += 1;
            TypeAnnKind::Named(format!("{}{}{}:{}:{}", FOUND, BARE, count, place, name))
        };
        ann.kind = match parts {
            None => new(),
            Some(n) => {
                let items = (0..n).map(|_| TypeAnn { kind: new(), span: ann.span }).collect();
                TypeAnnKind::Generic(name.clone(), items)
            }
        };
    };
    for item in &mut program.items {
        let functions = match item {
            TopItem::Func(f) => std::slice::from_mut(f),
            TopItem::Class(c) => &mut c.methods,
            TopItem::Enum(e) => &mut e.methods,
            _ => &mut [],
        };
        for p in functions.iter_mut().flat_map(|f| &mut f.params) {
            if let Some(ann) = &mut p.ann {
                types_in(ann, &mut |a| change(a, PARAM));
            }
        }
        types(item, &mut |a| change(a, OTHER));
    }
}

/// The types that still aren't known, and where they are.
pub fn left(program: &mut Program) -> Vec<(String, Span)> {
    let mut out: Vec<(String, Span)> = Vec::new();
    for item in &mut program.items {
        types(item, &mut |a| {
            if let Some(id) = unknown_type(a).filter(|id| is_bare(id)) {
                if !out.iter().any(|(i, _)| i == id) {
                    out.push((id.to_string(), a.span));
                }
            }
        });
    }
    out
}

/// `tuple[int, ...]` for calls that pass tuples of ints with different lengths.
fn tuple_of_any_length(types: &[Type]) -> Option<Type> {
    let mut item: Option<&Type> = None;
    for ty in types {
        let items = match ty {
            Type::Tuple(ts) => ts.as_slice(),
            Type::Items(t) => std::slice::from_ref(&**t),
            _ => return None,
        };
        for t in items.iter().filter(|t| !matches!(t, Type::Var(_) | Type::Unknown)) {
            if **item.get_or_insert(t) != *t {
                return None;
            }
        }
    }
    Some(Type::Items(Box::new(item?.clone())))
}

/// What was found out about these types.
#[derive(Default)]
pub struct Found {
    /// What calls pass.
    pub given: HashMap<String, Vec<Type>>,
    /// What the rest of the program does with the values.
    pub used: HashMap<String, Type>,
}

impl Found {
    fn is_unclear(&self, id: &str) -> bool {
        self.given.get(id).is_some_and(|ts| ts.len() > 1 && tuple_of_any_length(ts).is_none())
    }

    /// The types to use from now on. What calls pass comes first, as that can tell the others.
    pub fn choose(&self, left: &[(String, Span)]) -> HashMap<String, TypeAnnKind> {
        let fits = |id: &str, ty: &Type| {
            let is_tuple = split(id).is_some_and(|(_, name)| name.eq_ignore_ascii_case(TUPLE));
            !ty.has_unresolved_var() && ty.with_params_as("") == *ty && (!is_tuple || matches!(ty, Type::Tuple(_) | Type::Items(_)))
        };
        let pick = |get: &dyn Fn(&str) -> Option<Type>| -> HashMap<String, TypeAnnKind> {
            left.iter()
                .filter_map(|(id, span)| {
                    let ty = get(id).filter(|t| fits(id, t))?;
                    Some((id.clone(), to_ann(&ty, *span)?.kind))
                })
                .collect()
        };
        let given = pick(&|id| match self.given.get(id)?.as_slice() {
            [ty] if !ty.has_unresolved_var() => Some(ty.clone()),
            all => tuple_of_any_length(all),
        });
        if !given.is_empty() {
            return given;
        }
        let used = |place: &'static str| {
            pick(&move |id| {
                let is_there = split(id).is_some_and(|(p, _)| p == place) && !self.is_unclear(id);
                self.used.get(id).filter(|_| is_there).cloned()
            })
        };
        let others = used(OTHER);
        if others.is_empty() { used(PARAM) } else { others }
    }

    pub fn errors(&self, left: &[(String, Span)]) -> Vec<Diagnostic> {
        let mut seen: Vec<Span> = Vec::new();
        let mut out = Vec::new();
        for (id, span) in left {
            let Some((_, name)) = split(id) else { continue };
            let is_unclear = self.is_unclear(id);
            if !is_unclear && left.iter().any(|(i, s)| s == span && self.is_unclear(i)) || seen.contains(span) {
                continue;
            }
            seen.push(*span);
            let name = name.trim_start_matches("collections__");
            let (what, example) = match parts(name).unwrap_or(Some(if name == "defaultdict" { 2 } else { 1 })) {
                None => ("element types", "int, str"),
                Some(1) => ("an item type", "int"),
                Some(_) => ("key and value types", "str, int"),
            };
            let example = format!("`{}[{}]`", name, example);
            out.push(match self.given.get(id) {
                Some(given) if is_unclear => {
                    let is_tuple = name.eq_ignore_ascii_case(TUPLE);
                    let what = if is_tuple { "is different" } else { "holds different things" };
                    let types: Vec<String> = given.iter().take(3).map(|t| format!("`{}`", t.display())).collect();
                    let message = format!("this `{}` {} in different calls: {}", name, what, types.join(" and "));
                    let is_number = given.iter().all(|t| matches!(t, Type::Int | Type::Float));
                    let help = match is_number {
                        true => format!("write `{}[float]` to make all of them `float`", name),
                        false => "write its type, and use another function for the other calls".to_string(),
                    };
                    Diagnostic::new(message, *span).with_help(help)
                }
                _ => Diagnostic::new(format!("`{}` needs {}, e.g. {}", name, what, example), *span),
            });
        }
        out
    }
}

/// Puts the types in that were found.
pub fn put(program: &mut Program, found: &HashMap<String, TypeAnnKind>) {
    for item in &mut program.items {
        types(item, &mut |a| {
            if let Some(kind) = unknown_type(a).and_then(|id| found.get(id)) {
                a.kind = kind.clone();
            }
        });
    }
}
