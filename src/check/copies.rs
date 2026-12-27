//! Finds programs that would print something else in Python because values are copied in Rat.
//!
//! After `p = people[0]`, both names are the same object in Python, while Rat's `p` is a copy.
//! That only shows if one of them is changed in place and the other one is used after that, so
//! this looks for a change of one side of such a pair, followed by a use of the other.

use super::calls::{bodies, changed_places};
use super::{CallInfo, CallKind, Typed};
use crate::ast::*;
use crate::constants::constant_read;
use crate::diagnostics::{Diagnostic, Span};
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Longer places end in `Step::More`.
const MAX_STEPS: usize = 4;
const MAX_PAIRS: usize = 200;
const COPY_HELP: &str = "in Python they are one object: change it through one name only, or put the changed value back. \
                         If you want a copy, write `copy.deepcopy(...)`";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Field(String),
    /// An item, with its index or key if that is a literal.
    Item(Option<String>),
    /// Any number of steps.
    More,
}

/// A variable, or a part of what is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Empty if the variable has got another value since. A part of a shared object has the class
    /// here, like `<Node>`, because any variable can have that object.
    pub root: String,
    steps: Vec<Step>,
    /// How the program calls the shared object, if it still does.
    base: String,
}

/// The same object in Python.
#[derive(Clone, Debug, PartialEq)]
struct Pair {
    sides: [Place; 2],
    changed: Option<Change>,
}

#[derive(Clone, Debug, PartialEq)]
struct Change {
    /// Which side was changed.
    side: usize,
    span: Span,
    /// The names of that side and the other one, where that happened.
    from: String,
    to: String,
}

/// What a call does with its arguments. The places start with names of parameters, or `self`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Summary {
    /// Parts of the result that are parts of arguments.
    returns: Vec<(Vec<Step>, Place)>,
    /// Parts of arguments that are the same afterwards.
    pairs: Vec<[Place; 2]>,
    /// Arguments that would be changed in Python.
    lost: Vec<(Place, Change)>,
}

impl Place {
    fn new(root: &str, steps: Vec<Step>) -> Place {
        Place { root: root.to_string(), steps, base: String::new() }
    }

    /// The object `base` of a class with shared objects.
    fn object(class: &str, base: String) -> Place {
        Place { root: format!("<{}>", class), steps: Vec::new(), base }
    }

    /// Is this a part of a shared object?
    pub fn is_in_object(&self) -> bool {
        self.root.starts_with('<')
    }

    fn with(&self, steps: &[Step]) -> Place {
        let mut all = self.steps.clone();
        all.extend_from_slice(steps);
        if let Some(i) = all.iter().position(|s| *s == Step::More) {
            all.truncate(i + 1);
        }
        if all.len() > MAX_STEPS {
            all.truncate(MAX_STEPS);
            all.push(Step::More);
        }
        Place { root: self.root.clone(), steps: all, base: self.base.clone() }
    }

    /// Can `other` be this place or a part of it?
    pub fn contains(&self, other: &Place) -> bool {
        fn go(a: &[Step], b: &[Step]) -> bool {
            match (a, b) {
                ([], _) | ([Step::More, ..], _) => true,
                (_, [Step::More, ..]) => true,
                (_, []) => false,
                ([Step::Item(Some(x)), ..], [Step::Item(Some(y)), ..]) if x != y => false,
                ([Step::Item(_), a @ ..], [Step::Item(_), b @ ..]) => go(a, b),
                ([x, a @ ..], [y, b @ ..]) => x == y && go(a, b),
            }
        }
        !self.root.is_empty() && self.root == other.root && go(&self.steps, &other.steps)
    }

    /// Any item of this list or dict.
    pub fn item(&self) -> Place {
        self.with(&[Step::Item(None)])
    }

    fn overlaps(&self, other: &Place) -> bool {
        self.contains(other) || other.contains(self)
    }

    fn show(&self) -> String {
        let mut out = match self.is_in_object() {
            true if self.base.is_empty() => self.root.trim_matches(['<', '>']).to_string(),
            true => self.base.clone(),
            false => self.root.clone(),
        };
        for s in &self.steps {
            match s {
                Step::Field(f) => out.push_str(&format!(".{}", f)),
                Step::Item(Some(i)) => out.push_str(&format!("[{}]", i)),
                Step::Item(None) => out.push_str("[...]"),
                Step::More => break,
            }
        }
        out
    }
}

pub fn check_copies(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) {
    let fns = bodies(program, typed);
    let mut finder = Finder {
        typed,
        summaries: HashMap::new(),
        reads: HashMap::new(),
        pairs: Vec::new(),
        found: Vec::new(),
        params: Vec::new(),
        current: Summary::default(),
        rebound: HashSet::new(),
        copied_fields: Vec::new(),
    };
    for (key, f) in &fns {
        finder.reads.insert(key.clone(), super::calls::fields_used(f));
    }
    // A function can call others that come later.
    for _ in 0..4 {
        let mut changed = false;
        for (key, f) in &fns {
            let new = finder.function(f);
            changed |= finder.summaries.get(key) != Some(&new);
            finder.summaries.insert(key.clone(), new);
        }
        if !changed {
            break;
        }
    }
    finder.found.clear();
    for (_, f) in &fns {
        finder.function(f);
    }
    finder.params.clear();
    finder.pairs.clear();
    let top: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    top.into_iter().for_each(|s| finder.stmt(s));
    diags.append(&mut finder.found);
}

struct Finder<'a> {
    typed: &'a Typed,
    summaries: HashMap<String, Summary>,
    reads: HashMap<String, Option<HashSet<String>>>,
    pairs: Vec<Pair>,
    found: Vec<Diagnostic>,
    params: Vec<String>,
    current: Summary,
    /// Parameters that got other values.
    rebound: HashSet<String>,
    /// Parts of shared objects that were copied to the same part of another one.
    copied_fields: Vec<Place>,
}

/// Parts of a value that are the same as a place.
type Same = Vec<(Vec<Step>, Place)>;

impl Finder<'_> {
    fn function(&mut self, f: &FnDef) -> Summary {
        self.pairs.clear();
        self.rebound.clear();
        self.current = Summary::default();
        self.params = f.params.iter().map(|p| p.name.clone()).collect();
        self.block(&f.body);
        self.end();
        std::mem::take(&mut self.current)
    }

    fn is_mutable(&self, e: &Expr) -> bool {
        self.typed.node_types.get(&e.id).is_some_and(|t| self.is_copied(t))
    }

    /// Does `y = x` make a copy that can be changed?
    fn is_copied(&self, ty: &Type) -> bool {
        ty.is_mutable_value() && !self.typed.is_handle(ty)
    }

    fn is_param(&self, name: &str) -> bool {
        self.params.iter().any(|p| p == name) && !self.rebound.contains(name)
    }

    /// The function ends here. Its caller can still use `self` and the arguments.
    fn end(&mut self) {
        for p in self.pairs.clone() {
            if let Some(change) = &p.changed {
                let (from, to) = (&p.sides[change.side], &p.sides[1 - change.side]);
                let is_local = !self.is_param(&from.root) && !is_global(&from.root);
                if is_local && (is_global(&to.root) || to.is_in_object()) {
                    self.report(change);
                } else if is_local && self.is_param(&to.root) {
                    let lost = (to.clone(), change.clone());
                    if !self.current.lost.contains(&lost) {
                        self.current.lost.push(lost);
                    }
                }
            }
            let both = p.sides.iter().all(|s| self.is_param(&s.root) || s.is_in_object());
            if both && p.sides[0].root != p.sides[1].root && !self.current.pairs.contains(&p.sides) {
                self.current.pairs.push(p.sides);
            }
        }
    }

    fn report(&mut self, change: &Change) {
        // Values that were read before an assignment have a hidden name.
        let name = |n: &str| match n.starts_with(crate::parser::CHAIN_NAME) {
            true => "the value read before it".to_string(),
            false => format!("`{}`", n),
        };
        let (from, to) = (name(&change.from), name(&change.to));
        let msg = format!("this changes {}, but not {}, which has its own copy", from, to);
        if !self.found.iter().any(|o| o.span == change.span) {
            self.found.push(Diagnostic::new(msg, change.span).with_help(COPY_HELP));
        }
    }

    /// The program uses `place`.
    fn read(&mut self, place: &Place, only: Option<&HashSet<String>>) {
        let mut i = 0;
        while i < self.pairs.len() {
            let p = self.pairs[i].clone();
            let Some(change) = &p.changed else {
                i += 1;
                continue;
            };
            let other = &p.sides[1 - change.side];
            let is_used = match (only, other.steps.get(place.steps.len())) {
                (Some(fields), Some(Step::Field(f))) if place.contains(other) => fields.contains(f),
                _ => other.overlaps(place),
            };
            if is_used {
                self.report(change);
                self.pairs.remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// `place` is changed in place.
    fn change(&mut self, place: &Place, span: Span) {
        if self.copied_fields.iter().any(|p| p.contains(place)) && !self.found.iter().any(|o| o.span == span) {
            let msg = format!("this changes `{}`, but another object got its own copy of that", place.show());
            self.found.push(Diagnostic::new(msg, span).with_help(COPY_HELP));
        }
        for p in &mut self.pairs {
            if p.changed.is_none() {
                let side = (0..2).find(|s| p.sides[*s].contains(place));
                // Not if that is a part of both.
                let side = side.filter(|s| !p.sides[1 - s].contains(place));
                p.changed = side.map(|side| {
                    let (from, to) = (p.sides[side].show(), p.sides[1 - side].show());
                    Change { side, span, from, to }
                });
            }
        }
    }

    /// `place` gets another value.
    fn set(&mut self, place: &Place, span: Span) {
        if place.steps.is_empty() && self.params.contains(&place.root) {
            self.rebound.insert(place.root.clone());
        }
        for p in &mut self.pairs {
            for side in p.sides.iter_mut().filter(|s| place.steps.is_empty() && mentions(&s.base, &place.root)) {
                side.base.clear();
            }
        }
        // It may be another object of the class.
        let is_same = |side: &Place| !place.is_in_object() || !place.base.is_empty() && side.base == place.base;
        self.pairs.retain_mut(|p| {
            for side in 0..2 {
                if place.contains(&p.sides[side]) && is_same(&p.sides[side]) {
                    // Its last value was changed, and the other side doesn't have that.
                    if p.changed.as_ref().is_some_and(|c| c.side == side) && place.steps.is_empty() {
                        p.sides[side].root.clear();
                    } else {
                        return false;
                    }
                }
            }
            true
        });
        if let Some((_, outer)) = place.steps.split_last() {
            self.change(&Place { steps: outer.to_vec(), ..place.clone() }, span);
        }
    }

    fn add(&mut self, target: &Place, same: &Same) {
        for (steps, place) in same {
            let sides = [target.with(steps), place.clone()];
            if sides[0].is_in_object() && sides[0].overlaps(&sides[1]) && sides[0].base != sides[1].base {
                if !self.copied_fields.contains(&sides[0]) {
                    self.copied_fields.push(sides[0].clone());
                }
                continue;
            }
            if sides[0].overlaps(&sides[1]) || self.pairs.iter().any(|p| p.sides == sides && p.changed.is_none()) {
                continue;
            }
            if self.pairs.len() < MAX_PAIRS {
                self.pairs.push(Pair { sides, changed: None });
            }
        }
    }

    fn place(&self, e: &Expr) -> Option<Place> {
        place_of(e, self.typed)
    }

    /// The places that hold the same objects as the value of `e`, as Python sees it.
    fn same(&self, e: &Expr) -> Same {
        if !self.is_mutable(e) {
            return Vec::new();
        }
        if let Some(place) = self.place(e) {
            let mut out = vec![(Vec::new(), place.clone())];
            for p in &self.pairs {
                for side in 0..2 {
                    let (own, other) = (&p.sides[side], &p.sides[1 - side]);
                    if other.root.is_empty() || own.root != place.root {
                        continue;
                    }
                    if place.steps.starts_with(&own.steps) {
                        out.push((Vec::new(), other.with(&place.steps[own.steps.len()..])));
                    }
                }
            }
            return out;
        }
        let inside = |step: Step, same: Same| -> Same {
            let add = |(mut steps, place): (Vec<Step>, Place)| {
                steps.insert(0, step.clone());
                (steps, place)
            };
            same.into_iter().map(add).collect()
        };
        match &e.kind {
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                let items = items.iter().enumerate();
                items.flat_map(|(i, e)| inside(Step::Item(Some(i.to_string())), self.same(e))).collect()
            }
            ExprKind::Dict(items) => items.iter().flat_map(|(_, v)| inside(Step::Item(None), self.same(v))).collect(),
            ExprKind::IfElse { then, other, .. } => [self.same(then), self.same(other)].concat(),
            ExprKind::Binary { op: BinOp::Or | BinOp::And, left, right } => [self.same(left), self.same(right)].concat(),
            ExprKind::Await(e) => self.same(e),
            // A copy of a list still has the same items.
            ExprKind::Slice { value, .. } => self.same_items(value),
            ExprKind::Call { callee, args } => self.same_as_result(e, callee, args),
            _ => Vec::new(),
        }
    }

    fn same_items(&self, e: &Expr) -> Same {
        let is_mutable = match self.typed.node_types.get(&e.id) {
            Some(Type::List(t) | Type::Dict(_, t) | Type::DictValues(t)) => self.is_copied(t),
            _ => false,
        };
        if !is_mutable {
            return Vec::new();
        }
        let step = || vec![Step::Item(None)];
        self.same(e).into_iter().map(|(mut s, p)| match s.is_empty() {
            true => (step(), p.with(&step())),
            false => {
                s.truncate(MAX_STEPS);
                (s, p)
            }
        }).collect()
    }

    /// What `copy.copy(e)` shares with `e`.
    fn same_parts(&self, e: &Expr) -> Same {
        let class = match self.typed.node_types.get(&e.id) {
            Some(Type::Class(c) | Type::GenericClass(c, _)) => self.typed.classes.get(c),
            _ => return self.same_items(e),
        };
        let mut out = Vec::new();
        for f in class.iter().flat_map(|c| &c.fields).filter(|f| f.ty.is_mutable_value()) {
            let step = [Step::Field(f.name.clone())];
            let places = self.same(e).into_iter().filter(|(s, _)| s.is_empty());
            out.extend(places.map(|(_, p)| (step.to_vec(), p.with(&step))));
        }
        out
    }

    fn same_as_result(&self, e: &Expr, callee: &Expr, args: &[CallArg]) -> Same {
        let Some(info) = self.typed.call_info.get(&e.id) else { return Vec::new() };
        match &info.kind {
            CallKind::Builtin(f) if matches!(f.as_str(), "list" | "sorted" | "dict") && !args.is_empty() => {
                self.same_items(&args[0].value)
            }
            CallKind::BuiltinMethod { method } => {
                let ExprKind::Attr { value, .. } = &callee.kind else { return Vec::new() };
                match method.as_str() {
                    "copy" => self.same_items(value),
                    "get" => {
                        let item = args.first().map_or(Step::Item(None), |a| item(&a.value));
                        let places = self.same(value).into_iter().filter(|(s, _)| s.is_empty());
                        places.map(|(s, p)| (s, p.with(std::slice::from_ref(&item)))).collect()
                    }
                    _ => Vec::new(),
                }
            }
            CallKind::ClassFieldInit(class) => {
                let Some(class) = self.typed.classes.get(class) else { return Vec::new() };
                let mut out = Vec::new();
                for (f, arg) in class.fields.iter().zip(&info.arg_map) {
                    let Some(arg) = arg.and_then(|i| args.get(i)) else { continue };
                    for (mut steps, place) in self.same(&arg.value) {
                        steps.insert(0, Step::Field(f.name.clone()));
                        out.push((steps, place));
                    }
                }
                out
            }
            // The bundled `copy` module.
            CallKind::UserFn(f) if f == "copy__deepcopy" => Vec::new(),
            CallKind::UserFn(f) if f == "copy__copy" && !args.is_empty() => self.same_parts(&args[0].value),
            kind => {
                let Some(summary) = kind.function_key().and_then(|k| self.summaries.get(&k)) else { return Vec::new() };
                let mut out = Vec::new();
                for (steps, place) in &summary.returns {
                    for given in self.given(info, callee, args, &place.root) {
                        out.push((steps.clone(), given.with(&place.steps)));
                    }
                }
                if matches!(kind, CallKind::ClassInit(c) if !self.typed.shared.contains(c)) {
                    for pair in &summary.pairs {
                        let Some(side) = (0..2).find(|s| pair[*s].root == "self") else { continue };
                        for given in self.given(info, callee, args, &pair[1 - side].root) {
                            out.push((pair[side].steps.clone(), given.with(&pair[1 - side].steps)));
                        }
                    }
                }
                out
            }
        }
    }

    /// The places that a call gives as the parameter `name`.
    fn given(&self, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        if name.starts_with('<') {
            return vec![Place::new(name, Vec::new())];
        }
        let value = if name == "self" {
            match &callee.kind {
                ExprKind::Attr { value, .. } => Some(value.as_ref()),
                _ => None,
            }
        } else {
            let sig = info.kind.function_key().and_then(|k| self.typed.func_sigs.get(&k));
            let i = sig.and_then(|s| s.params.iter().position(|p| p.name == name));
            i.and_then(|i| *info.arg_map.get(i)?).and_then(|i| args.get(i)).map(|a| &a.value)
        };
        let same = value.map(|v| self.same(v)).unwrap_or_default();
        same.into_iter().filter(|(s, _)| s.is_empty()).map(|(_, p)| p).collect()
    }

    fn exprs<'e>(&mut self, exprs: impl IntoIterator<Item = &'e Expr>) {
        exprs.into_iter().for_each(|e| self.expr(e));
    }

    /// The indexes in a place, without the place itself.
    fn indexes(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Attr { value, .. } => self.indexes(value),
            ExprKind::Index { value, index } => {
                self.indexes(value);
                self.expr(index);
            }
            ExprKind::Name(_) => {}
            _ => self.expr(e),
        }
    }

    fn expr(&mut self, e: &Expr) {
        if let Some(place) = self.place(e) {
            self.indexes_of(e);
            self.read(&place, None);
            if !matches!(e.kind, ExprKind::Call { .. }) {
                return;
            }
        }
        match &e.kind {
            ExprKind::ListComp { elt, target, iter, cond }
            | ExprKind::SetComp { elt, target, iter, cond }
            | ExprKind::DictComp { elt, target, iter, cond }
            | ExprKind::Generator { elt, target, iter, cond } => {
                self.expr(iter);
                self.bind(target, iter);
                self.exprs(cond.as_deref());
                self.expr(elt);
            }
            // Only looks which object it is.
            ExprKind::Compare { left, ops }
                if ops.iter().all(|(op, r)| matches!(op, CmpOp::Is | CmpOp::IsNot) && matches!(r.kind, ExprKind::None)) =>
            {
                self.indexes(left);
            }
            ExprKind::Call { callee, args } => self.call(e, callee, args),
            _ => self.exprs(e.children()),
        }
    }

    fn indexes_of(&mut self, e: &Expr) {
        if !matches!(e.kind, ExprKind::Call { .. }) {
            self.indexes(e);
        }
    }

    fn call(&mut self, e: &Expr, callee: &Expr, args: &[CallArg]) {
        let info = self.typed.call_info.get(&e.id).cloned();
        let kind = info.as_ref().map(|i| &i.kind);
        let changed: Vec<(NodeId, Option<Place>)> =
            changed_places(e, self.typed).into_iter().map(|p| (p.id, self.place(p))).collect();
        let is_len = matches!(kind, Some(CallKind::Builtin(f)) if f == "len");
        for a in args {
            match self.place(&a.value) {
                // The number of items is the same.
                Some(p) if is_len => {
                    self.indexes(&a.value);
                    self.read(&p.with(&[Step::Field(String::new())]), None);
                }
                _ => self.expr(&a.value),
            }
        }
        if let ExprKind::Attr { value, .. } = &callee.kind {
            match (self.place(value), kind) {
                (Some(p), Some(CallKind::BuiltinMethod { method })) => {
                    self.indexes_of(value);
                    // `xs.append(x)` doesn't look at the items that are there.
                    let only_adds = matches!(method.as_str(), "append" | "add" | "clear" | "extend" | "insert" | "update");
                    let is_changed = changed.iter().any(|(id, _)| *id == value.id);
                    if !(only_adds && is_changed) {
                        self.read(&p, None);
                    }
                }
                (Some(p), Some(kind)) => {
                    self.indexes_of(value);
                    let fields = kind.function_key().and_then(|k| self.fields_read(&k, &mut HashSet::new()));
                    self.read(&p, fields.as_ref());
                }
                _ => self.expr(value),
            }
        } else if !matches!(callee.kind, ExprKind::Name(_)) {
            self.expr(callee);
        }
        for place in changed.into_iter().filter_map(|(_, p)| p) {
            self.change(&place, e.span);
        }
        let Some(info) = info else { return };
        let lost = info.kind.function_key().and_then(|k| self.summaries.get(&k)).map(|s| s.lost.clone());
        for (place, change) in lost.unwrap_or_default() {
            for given in self.given(&info, callee, args, &place.root) {
                let sides = [Place::new("", Vec::new()), given.with(&place.steps)];
                let pair = Pair { sides, changed: Some(Change { side: 0, ..change.clone() }) };
                if !self.pairs.contains(&pair) && self.pairs.len() < MAX_PAIRS {
                    self.pairs.push(pair);
                }
            }
        }
        match (&info.kind, &callee.kind) {
            (CallKind::BuiltinMethod { method }, ExprKind::Attr { value, .. }) => {
                let Some(list) = self.place(value) else { return };
                let same = match (method.as_str(), args) {
                    ("append", [v]) | ("insert", [_, v]) => {
                        self.same(&v.value).into_iter().map(|(mut s, p)| {
                            s.insert(0, Step::Item(None));
                            (s, p)
                        }).collect()
                    }
                    ("setdefault", [_, v]) => {
                        self.same(&v.value).into_iter().map(|(mut s, p)| {
                            s.insert(0, Step::Item(None));
                            (s, p)
                        }).collect()
                    }
                    ("extend" | "update", [v]) => self.same_items(&v.value),
                    _ => return,
                };
                self.add(&list, &same);
            }
            (CallKind::ClassFieldInit(class), _) if self.typed.shared.contains(class) => {
                let fields = self.typed.classes.get(class).map(|c| c.fields.as_slice()).unwrap_or_default();
                for (f, arg) in fields.iter().zip(&info.arg_map) {
                    let Some(arg) = arg.and_then(|i| args.get(i)) else { continue };
                    let same = self.same(&arg.value);
                    self.add(&Place::object(class, String::new()).with(&[Step::Field(f.name.clone())]), &same);
                }
            }
            (CallKind::UserFn(f), _) if f == "copy__copy" && args.first().is_some_and(|a| self.typed.is_handle_expr(&a.value)) => {
                let Some(Type::Class(c) | Type::GenericClass(c, _)) = self.typed.node_types.get(&args[0].value.id) else { return };
                let fields = self.typed.classes.get(c).map(|c| c.fields.as_slice()).unwrap_or_default();
                let copied = fields.iter().filter(|f| self.is_copied(&f.ty));
                let places = copied.map(|f| Place::object(c, String::new()).with(&[Step::Field(f.name.clone())]));
                let places: Vec<Place> = places.collect();
                self.copied_fields.extend(places);
            }
            (kind, _) if !matches!(kind, CallKind::ClassInit(c) if !self.typed.shared.contains(c)) => {
                let Some(summary) = kind.function_key().and_then(|k| self.summaries.get(&k)).cloned() else { return };
                for [a, b] in &summary.pairs {
                    let same: Same = self
                        .given(&info, callee, args, &b.root)
                        .into_iter()
                        .map(|p| (Vec::new(), p.with(&b.steps)))
                        .collect();
                    // Only the place itself: the others are known to be the same as that one.
                    if let Some(p) = self.given(&info, callee, args, &a.root).first() {
                        self.add(&p.with(&a.steps), &same);
                    }
                }
            }
            _ => {}
        }
    }

    /// The fields of `self` that a call of the method `key` can use, or None for all.
    fn fields_read(&self, key: &str, seen: &mut HashSet<String>) -> Option<HashSet<String>> {
        if !seen.insert(key.to_string()) {
            return Some(HashSet::new());
        }
        let used = self.reads.get(key)?.clone()?;
        let class = key.split_once("::")?.0;
        let mut out = HashSet::new();
        for name in used {
            let method = format!("{}::{}", class, name);
            match self.reads.contains_key(&method) {
                true => out.extend(self.fields_read(&method, seen)?),
                false => drop(out.insert(name)),
            }
        }
        Some(out)
    }

    /// The variables of a loop over `iter` get new values.
    fn bind(&mut self, target: &ForTarget, iter: &Expr) {
        let (names, same): (Vec<&String>, Same) = match target {
            ForTarget::Name(n, ..) => (vec![n], self.same_loop_items(iter)),
            ForTarget::Tuple(items) => (items.iter().map(|(n, ..)| n).collect(), self.same_loop_items(iter)),
        };
        for n in &names {
            self.set(&Place::new(n, Vec::new()), iter.span);
        }
        // `for i, x in enumerate(xs)` and `for k, x in d.items()`
        if let Some(last) = names.last() {
            self.add(&Place::new(last, Vec::new()), &same);
        }
    }

    fn same_loop_items(&self, iter: &Expr) -> Same {
        let source = match &iter.kind {
            ExprKind::Call { callee, args } => match (self.typed.call_info.get(&iter.id).map(|i| &i.kind), &callee.kind) {
                (Some(CallKind::Builtin(f)), _) if matches!(f.as_str(), "enumerate" | "reversed" | "sorted" | "list") => {
                    return args.first().map(|a| self.same_loop_items(&a.value)).unwrap_or_default();
                }
                (Some(CallKind::BuiltinMethod { method }), ExprKind::Attr { value, .. })
                    if matches!(method.as_str(), "values" | "items") =>
                {
                    value
                }
                _ => iter,
            },
            _ => iter,
        };
        let same = self.same_items(source).into_iter();
        same.filter_map(|(s, p)| Some((s.split_first()?.1.to_vec(), p))).collect()
    }

    fn assign(&mut self, target: &Expr, value: &Expr) {
        if let (ExprKind::Tuple(ts), ExprKind::Tuple(vs)) = (&target.kind, &value.kind) {
            if ts.len() == vs.len() {
                let same: Vec<Same> = vs.iter().map(|v| self.same(v)).collect();
                let places: Vec<Option<Place>> = ts.iter().map(|t| self.place(t)).collect();
                for (t, p) in ts.iter().zip(&places) {
                    self.indexes(t);
                    if let Some(p) = p {
                        self.set(p, target.span);
                    }
                }
                for (p, mut same) in places.iter().zip(same) {
                    // The others have new values too.
                    same.retain(|(_, from)| !places.iter().flatten().any(|p| p.contains(from)));
                    if let Some(p) = p {
                        self.add(p, &same);
                    }
                }
                return;
            }
        }
        let same = self.same(value);
        self.assign_same(target, same);
    }

    fn assign_same(&mut self, target: &Expr, mut same: Same) {
        if let ExprKind::Tuple(items) = &target.kind {
            for (i, t) in items.iter().enumerate() {
                let index = i.to_string();
                let part = same.iter().filter_map(|(s, p)| match s.split_first() {
                    None => Some((Vec::new(), p.with(&[Step::Item(Some(index.clone()))]))),
                    Some((Step::Item(None), rest)) => Some((rest.to_vec(), p.clone())),
                    Some((Step::Item(Some(n)), rest)) if *n == index => Some((rest.to_vec(), p.clone())),
                    _ => None,
                });
                let part = if self.is_mutable(t) { part.collect() } else { Vec::new() };
                self.assign_same(t, part);
            }
            return;
        }
        self.indexes(target);
        let Some(place) = self.place(target) else { return };
        self.set(&place, target.span);
        same.retain(|(_, from)| !place.contains(from));
        self.add(&place, &same);
    }

    /// Checks blocks of which any one may run.
    fn branches<'e>(&mut self, blocks: impl IntoIterator<Item = &'e [Stmt]>, may_skip: bool) {
        let before = self.pairs.clone();
        let mut after = if may_skip { before.clone() } else { Vec::new() };
        for b in blocks {
            self.pairs = before.clone();
            self.block(b);
            // What comes after it only runs if it doesn't leave.
            if !leaves(b) {
                for p in self.pairs.drain(..) {
                    if !after.contains(&p) {
                        after.push(p);
                    }
                }
            }
        }
        after.truncate(MAX_PAIRS);
        self.pairs = after;
    }

    fn block(&mut self, stmts: &[Stmt]) {
        stmts.iter().for_each(|s| self.stmt(s));
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Assign { target, value, .. } => {
                // `y = x` itself shows nothing.
                match self.place(value).filter(|_| self.is_mutable(value) && !matches!(value.kind, ExprKind::Call { .. })) {
                    Some(place) => {
                        self.indexes(value);
                        if self.place(target).is_none_or(|t| !self.is_back(&place, &t)) {
                            self.read(&place, None);
                        }
                    }
                    None => self.expr(value),
                }
                self.assign(target, value);
            }
            StmtKind::AugAssign { target, op, value } => {
                self.expr(value);
                self.indexes(target);
                let Some(place) = self.place(target) else { return };
                let in_place = self.typed.node_types.get(&target.id).is_some_and(|t| t.changes_in_place(*op));
                if in_place {
                    self.change(&place, s.span);
                    let same = self.same_items(value);
                    self.add(&place, &same);
                } else {
                    self.read(&place, None);
                    self.set(&place, s.span);
                }
            }
            StmtKind::Expr(e) => self.expr(e),
            StmtKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e);
                    for (steps, place) in self.same(e) {
                        let found = (steps, place);
                        if self.is_param(&found.1.root) && !self.current.returns.contains(&found) {
                            self.current.returns.push(found);
                        }
                    }
                }
                self.end();
            }
            StmtKind::Raise(e, cause) => self.exprs(e.iter().chain(cause)),
            StmtKind::Assert { cond, msg } => self.exprs(std::iter::once(cond).chain(msg)),
            StmtKind::Delete(targets) => {
                for t in targets {
                    self.indexes(t);
                    if let Some(p) = self.place(t) {
                        self.set(&p, t.span);
                    }
                }
            }
            StmtKind::If { branches, else_body } => {
                self.exprs(branches.iter().map(|(c, _)| c));
                let blocks = branches.iter().map(|(_, b)| b.as_slice()).chain(else_body.as_deref());
                self.branches(blocks, else_body.is_none());
            }
            StmtKind::While { cond, body } => {
                // The end of the loop comes before its start.
                for _ in 0..2 {
                    self.expr(cond);
                    self.branches([body.as_slice()], true);
                }
                self.expr(cond);
            }
            StmtKind::For { target, iter, body } => {
                self.expr(iter);
                for _ in 0..2 {
                    self.bind(target, iter);
                    self.branches([body.as_slice()], true);
                }
            }
            StmtKind::With { ctx_expr, var, body } => {
                self.expr(ctx_expr);
                if let Some((n, ..)) = var {
                    self.set(&Place::new(n, Vec::new()), ctx_expr.span);
                }
                self.block(body);
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                self.branches([body.as_slice()], true);
                self.branches(handlers.iter().map(|h| h.body.as_slice()), true);
                self.branches(else_body.as_deref(), true);
                self.block(finally_body.as_deref().unwrap_or_default());
            }
            StmtKind::Match { subject, arms } => {
                self.expr(subject);
                self.exprs(arms.iter().filter_map(|a| a.guard.as_ref()));
                self.branches(arms.iter().map(|a| a.body.as_slice()), true);
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) => {}
        }
    }

    /// Does `to = from` put a changed copy back?
    fn is_back(&self, from: &Place, to: &Place) -> bool {
        self.pairs.iter().any(|p| (0..2).any(|s| p.sides[s] == *from && to.contains(&p.sides[1 - s])))
    }
}

pub fn place_of(e: &Expr, typed: &Typed) -> Option<Place> {
    match &e.kind {
        ExprKind::Name(n) => Some(Place::new(n, Vec::new())),
        ExprKind::Attr { value, name } if typed.is_handle_expr(value) => {
            let (_, class, _) = typed.shared_part(e)?;
            Some(Place::object(class, base_name(value)).with(&[Step::Field(name.clone())]))
        }
        ExprKind::Attr { value, name } => Some(place_of(value, typed)?.with(&[Step::Field(name.clone())])),
        ExprKind::Index { value, index } => Some(place_of(value, typed)?.with(&[item(index)])),
        ExprKind::Call { .. } => match constant_read(e) {
            Some(n) => Some(Place::new(n, Vec::new())),
            None => place_of(typed.returned_receiver(e)?, typed),
        },
        _ => None,
    }
}

/// `self.head` as text, or nothing if it could mean another object each time.
fn base_name(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Name(n) => n.clone(),
        ExprKind::Attr { value, name } => match base_name(value) {
            base if base.is_empty() => base,
            base => format!("{}.{}", base, name),
        },
        _ => String::new(),
    }
}

/// Does the base `text` start with the variable `name`?
fn mentions(text: &str, name: &str) -> bool {
    text.split('.').next() == Some(name)
}

fn item(index: &Expr) -> Step {
    Step::Item(match &index.kind {
        ExprKind::Int(i) => Some(i.to_string()),
        ExprKind::Str(s) => Some(format!("{:?}", s)),
        _ => None,
    })
}

fn leaves(block: &[Stmt]) -> bool {
    matches!(block.last().map(|s| &s.kind), Some(StmtKind::Return(_) | StmtKind::Raise(..)))
}
