//! Finds the type parameters whose values have to work as dict keys, as `K` in `dict[K, V]`, and
//! gives them the bound `Hashable`.

use crate::ast::*;
use crate::diagnostics::Span;
use std::collections::{HashMap, HashSet};

pub const HASHABLE: &str = "Hashable";

/// For each generic class, which of its type parameters are `Hashable`.
type Classes = HashMap<String, Vec<bool>>;

pub fn mark(program: &mut Program) {
    let mut classes = Classes::new();
    loop {
        for item in &mut program.items {
            match item {
                TopItem::Func(f) => mark_fn(f, &classes),
                TopItem::Class(c) => {
                    let mut keys = HashSet::new();
                    c.fields.iter().for_each(|f| find(&f.ann, &classes, &mut keys));
                    c.methods.iter().for_each(|m| find_in_fn(m, &classes, &mut keys));
                    set_bounds(&mut c.type_params, &keys);
                    c.methods.iter_mut().for_each(|m| mark_fn(m, &classes));
                }
                _ => {}
            }
        }
        let found: Classes = program
            .items
            .iter()
            .filter_map(|item| match item {
                TopItem::Class(c) if !c.type_params.is_empty() => {
                    Some((c.name.clone(), c.type_params.iter().map(is_hashable).collect()))
                }
                _ => None,
            })
            .collect();
        if found == classes {
            return;
        }
        classes = found;
    }
}

fn is_hashable(tp: &TypeParam) -> bool {
    tp.bound.as_ref().is_some_and(|(b, _)| b == HASHABLE)
}

fn mark_fn(f: &mut FnDef, classes: &Classes) {
    if !f.type_params.is_empty() {
        let mut keys = HashSet::new();
        find_in_fn(f, classes, &mut keys);
        set_bounds(&mut f.type_params, &keys);
    }
}

fn set_bounds(params: &mut [TypeParam], keys: &HashSet<String>) {
    for tp in params.iter_mut().filter(|tp| tp.bound.is_none() && keys.contains(&tp.name)) {
        let span: Span = tp.span;
        tp.bound = Some((HASHABLE.to_string(), span));
    }
}

fn find_in_fn(f: &FnDef, classes: &Classes, keys: &mut HashSet<String>) {
    let anns = f.params.iter().filter_map(|p| p.ann.as_ref()).chain(&f.ret_ann);
    anns.for_each(|a| find(a, classes, keys));
    find_in_block(&f.body, classes, keys);
}

fn find_in_block(stmts: &[Stmt], classes: &Classes, keys: &mut HashSet<String>) {
    for s in stmts {
        if let StmtKind::Assign { ann: Some(a), .. } | StmtKind::Declare(_, a, _) = &s.kind {
            find(a, classes, keys);
        }
        s.blocks().into_iter().for_each(|b| find_in_block(b, classes, keys));
    }
}

fn find(ann: &TypeAnn, classes: &Classes, keys: &mut HashSet<String>) {
    match &ann.kind {
        TypeAnnKind::Generic(name, args) => {
            for (i, a) in args.iter().enumerate() {
                let is_key = match name.as_str() {
                    "dict" | "Dict" | "hashdict" | "set" | "Set" => i == 0,
                    _ => classes.get(name).is_some_and(|ps| ps.get(i) == Some(&true)),
                };
                if is_key {
                    names(a, keys);
                }
                find(a, classes, keys);
            }
        }
        TypeAnnKind::Union(ts) | TypeAnnKind::ParamList(ts) => ts.iter().for_each(|t| find(t, classes, keys)),
        TypeAnnKind::Named(_) | TypeAnnKind::None => {}
    }
}

/// The names in a key: `K`, or `tuple[K, int]`.
fn names(ann: &TypeAnn, out: &mut HashSet<String>) {
    match &ann.kind {
        TypeAnnKind::Named(n) => drop(out.insert(n.clone())),
        TypeAnnKind::Generic(_, args) => args.iter().for_each(|a| names(a, out)),
        _ => {}
    }
}
