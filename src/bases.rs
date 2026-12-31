//! Classes with several bases.
//!
//! Python puts a class and everything above it in one line, its method resolution order, and
//! `super()` in a class goes to the next one in the line of the object's class. The rest of the
//! compiler knows one base per class, so this module makes that line real: for
//! `class Duck(Walker, Swimmer)` it adds a copy of `Walker` whose base is `Swimmer`, and makes that
//! copy the base of `Duck`. No object ever has the class of a copy.

use crate::ast::*;
use crate::check::{builtin_exception_base, is_exception};
use crate::diagnostics::{Diagnostic, Span};
use crate::inherit::clone_fn_fresh;
use crate::members::{CLASS, STATIC};
use crate::nest::{copy_inner, is_inner};
use std::collections::HashMap;

/// Between the name of a class and the number of its copy.
const COPY: &str = "__rat_copy_";

/// The class that `name` is a copy of, or `name` itself.
pub fn original(name: &str) -> &str {
    name.split_once(COPY).map_or(name, |(class, _)| class)
}

pub fn is_copy(name: &str) -> bool {
    name.contains(COPY)
}

/// Turns the names made here back into what the user wrote.
pub fn original_names(text: &str) -> String {
    let mut parts = text.split(COPY);
    let mut out = parts.next().unwrap_or_default().to_string();
    parts.for_each(|p| out.push_str(p.trim_start_matches(|c: char| c.is_ascii_digit())));
    out
}

/// Are two annotations written the same way?
pub fn same_type(a: &TypeAnn, b: &TypeAnn) -> bool {
    let all = |a: &[TypeAnn], b: &[TypeAnn]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_type(a, b));
    match (&a.kind, &b.kind) {
        (TypeAnnKind::Named(a), TypeAnnKind::Named(b)) => a == b,
        (TypeAnnKind::Generic(a, xs), TypeAnnKind::Generic(b, ys)) => a == b && all(xs, ys),
        (TypeAnnKind::Union(xs), TypeAnnKind::Union(ys)) | (TypeAnnKind::ParamList(xs), TypeAnnKind::ParamList(ys)) => all(xs, ys),
        (TypeAnnKind::None, TypeAnnKind::None) => true,
        _ => false,
    }
}

struct Lines<'p> {
    classes: HashMap<String, &'p ClassDef>,
    /// The functions inside of methods.
    inner: HashMap<String, FnDef>,
    /// The class at the start of each line that was needed so far.
    made: HashMap<Vec<String>, String>,
    new: Vec<TopItem>,
    next_id: u32,
}

impl Lines<'_> {
    fn bases(&self, class: &str) -> Vec<String> {
        match self.classes.get(class) {
            Some(c) => c.base.iter().chain(&c.more_bases).map(|(b, _)| b.clone()).collect(),
            None => builtin_exception_base(class).map(str::to_string).into_iter().collect(),
        }
    }

    /// `class` and all classes above it, in the order in which Python looks for a method.
    /// None if there is no such order.
    fn line(&self, class: &str, depth: usize) -> Option<Vec<String>> {
        let bases = self.bases(class);
        // A class that inherits from itself is reported later.
        if depth > self.classes.len() + 8 {
            return None;
        }
        let mut lines: Vec<Vec<String>> = Vec::new();
        for b in &bases {
            lines.push(self.line(b, depth + 1)?);
        }
        lines.push(bases);
        let mut out = vec![class.to_string()];
        loop {
            lines.retain(|l| !l.is_empty());
            if lines.is_empty() {
                return Some(out);
            }
            let is_free = |c: &String| lines.iter().all(|l| !l[1..].contains(c));
            let next = lines.iter().map(|l| &l[0]).find(|c| is_free(c))?.clone();
            lines.iter_mut().filter(|l| l[0] == next).for_each(|l| drop(l.remove(0)));
            out.push(next);
        }
    }

    /// The name of a class whose own line is `line`.
    fn class_for(&mut self, line: &[String]) -> Option<String> {
        let (first, rest) = line.split_first()?;
        if self.line(first, 0).as_deref() == Some(line) {
            return Some(first.clone());
        }
        if let Some(name) = self.made.get(line) {
            return Some(name.clone());
        }
        let name = format!("{}{}{}", first, COPY, self.made.len() + 1);
        self.made.insert(line.to_vec(), name.clone());
        let base = self.class_for(rest);
        let mut c = match self.classes.get(first) {
            Some(c) => ClassDef::clone(c),
            // A built-in exception.
            None => ClassDef {
                id: NodeId(0),
                name: String::new(),
                type_params: Vec::new(),
                base: None,
                more_bases: Vec::new(),
                exc_base: None,
                is_dataclass: false,
                is_frozen: false,
                fields: Vec::new(),
                methods: Vec::new(),
                span: Span::dummy(),
            },
        };
        let next_id = &mut self.next_id;
        *next_id += 1;
        c.id = NodeId(*next_id - 1);
        c.base = base.map(|b| (b, c.span));
        c.more_bases.clear();
        // What belongs to a class and not to its objects exists once.
        c.methods.retain(|m| !m.name.starts_with(STATIC) && !m.name.starts_with(CLASS));
        for m in &mut c.methods {
            *m = clone_fn_fresh(m, next_id);
            let copies = copy_inner(m, &self.inner, &mut |g| clone_fn_fresh(g, next_id));
            self.new.extend(copies.into_iter().map(TopItem::Func));
        }
        c.name = name.clone();
        self.new.push(TopItem::Class(c));
        Some(name)
    }
}

pub fn put_in_line(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let has_several = |i: &TopItem| matches!(i, TopItem::Class(c) if !c.more_bases.is_empty());
    if !program.items.iter().any(has_several) {
        return Ok(());
    }
    crate::bare::mark(program);
    let mut diags = Vec::new();
    let mut protocols: Vec<String> = Vec::new();
    let mut enums: Vec<String> = Vec::new();
    for item in &program.items {
        match item {
            TopItem::Class(c) if c.base.as_ref().is_some_and(|(b, _)| b == "Protocol") => protocols.push(c.name.clone()),
            TopItem::Enum(e) => enums.push(e.name.clone()),
            _ => {}
        }
    }
    // A class fits a protocol if it has the methods, so naming it as a base changes nothing.
    for item in &mut program.items {
        let TopItem::Class(c) = item else { continue };
        if c.more_bases.is_empty() {
            continue;
        }
        let mut all: Vec<(String, Span)> = c.base.take().into_iter().chain(std::mem::take(&mut c.more_bases)).collect();
        if let Some((_, span)) = all.iter().find(|(b, _)| b == "Protocol") {
            diags.push(Diagnostic::new("a protocol can't have other base classes yet", *span));
        }
        all.retain(|(b, _)| !protocols.contains(b));
        for (i, (b, span)) in all.iter().enumerate() {
            if all[..i].iter().any(|(other, _)| other == b) {
                diags.push(Diagnostic::new(format!("`{}` is a base class twice", crate::types::unmangle_display(b)), *span));
            }
        }
        let mut all = all.into_iter();
        c.base = all.next();
        c.more_bases = all.collect();
    }

    let mut lines = Lines { classes: HashMap::new(), inner: HashMap::new(), made: HashMap::new(), new: Vec::new(), next_id: program.next_id };
    for item in &program.items {
        match item {
            TopItem::Class(c) => drop(lines.classes.insert(c.name.clone(), c)),
            TopItem::Func(f) if is_inner(&f.name) => drop(lines.inner.insert(f.name.clone(), f.clone())),
            _ => {}
        }
    }
    let mut new_bases: HashMap<String, Option<String>> = HashMap::new();
    let mut names: Vec<&str> = Vec::new();
    for item in &program.items {
        let TopItem::Class(c) = item else { continue };
        if c.more_bases.is_empty() {
            continue;
        }
        names.push(&c.name);
        let mut is_known = true;
        for (b, span) in c.base.iter().chain(&c.more_bases) {
            let shown = crate::types::unmangle_display(b);
            let message = match lines.classes.get(b) {
                _ if b == "Protocol" => continue,
                Some(base) if !base.type_params.is_empty() => "inheritance with generic classes isn't supported yet".to_string(),
                Some(_) => continue,
                None if is_exception(b) => continue,
                None if enums.contains(b) => format!("can't inherit from enum `{}`", shown),
                None if crate::inherit::BUILTIN_TYPE_NAMES.contains(&b.as_str()) => format!("can't inherit from `{}`", shown),
                None if b == "Enum" || b == "enum.Enum" => "an enum can't have other base classes yet".to_string(),
                None => format!("unknown base class `{}`", shown),
            };
            is_known = false;
            diags.push(Diagnostic::new(message, *span));
        }
        if !c.type_params.is_empty() {
            is_known = false;
            diags.push(Diagnostic::new("inheritance with generic classes isn't supported yet", c.span));
        }
        if !is_known {
            continue;
        }
        let Some(line) = lines.line(&c.name, 0) else {
            let shown: Vec<_> = lines.bases(&c.name).iter().map(|b| format!("`{}`", crate::types::unmangle_display(b))).collect();
            let message = format!("the base classes {} have no order that fits all of them", shown.join(" and "));
            let help = "a class has to come before its own base classes: `class C(Child, Parent)`";
            diags.push(Diagnostic::new(message, c.more_bases[0].1).with_help(help));
            continue;
        };
        new_bases.insert(c.name.clone(), lines.class_for(&line[1..]));
    }
    if !diags.is_empty() {
        return Err(diags);
    }
    let (new, next_id) = (lines.new, lines.next_id);
    for item in &mut program.items {
        let TopItem::Class(c) = item else { continue };
        if let Some(base) = new_bases.remove(&c.name) {
            let span = c.base.as_ref().map_or(c.span, |(_, span)| *span);
            c.base = base.map(|b| (b, span));
            c.more_bases.clear();
        }
    }
    program.items.extend(new);
    program.next_id = next_id;
    Ok(())
}
