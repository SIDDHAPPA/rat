//! Finds programs that would print something else in Python because values are copied in Rat.
//!
//! After `p = people[0]`, both names are the same object in Python, while Rat's `p` is a copy.
//! That only shows if one of them is changed in place and the other one is used after that, so
//! this looks for a change of one side of such a pair, followed by a use of the other.

use super::calls::{bodies, changed_places};
use super::{CallInfo, CallKind, ParamMode, Typed};
use crate::ast::*;
use crate::constants::constant_read;
use crate::diagnostics::{Diagnostic, Span};
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Longer places end in `Step::More`.
const MAX_STEPS: usize = 4;
const MAX_PAIRS: usize = 200;
/// Marks what a parameter was at the start of the function, after it got another value.
const AT_START: char = '@';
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
    /// The same, if the call ends with an exception.
    lost_if_raised: Vec<(Place, Change)>,
    /// Parts of arguments and global variables that are changed in place.
    changes: Vec<Place>,
    /// Parts of arguments that always have another value afterwards.
    sets: Vec<Place>,
    /// Parts of arguments that are used after something else that the caller can see was changed.
    late: Vec<(Place, Place)>,
    /// Can it end with an exception?
    may_raise: bool,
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

    /// Does a use of this place show a change of `changed`?
    fn sees(&self, changed: &Place) -> bool {
        match self.steps.split_last() {
            // The number of items.
            Some((Step::Field(f), list)) if f.is_empty() => self.root == changed.root && *list == changed.steps,
            _ => self.contains(changed),
        }
    }

    fn show(&self) -> String {
        let mut out = match self.is_in_object() {
            true if self.base.is_empty() => self.root.trim_matches(['<', '>']).to_string(),
            true => self.base.clone(),
            false => self.root.trim_end_matches(AT_START).to_string(),
        };
        for s in &self.steps {
            match s {
                // The number of items.
                Step::Field(f) if f.is_empty() => break,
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
        raised: Vec::new(),
        is_init: false,
        fresh: Vec::new(),
        touched: Vec::new(),
        sets: None,
    };
    for (key, f) in &fns {
        finder.reads.insert(key.clone(), super::calls::fields_used(f));
    }
    // A function can call others that come later.
    for _ in 0..20 {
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
    /// Changed pairs at places where an exception leaves the block.
    raised: Vec<Pair>,
    /// Is this an `__init__`?
    is_init: bool,
    /// Parameters and parts of them that have another value than at the start.
    fresh: Vec<Place>,
    /// Whole parameters that were changed in place so far.
    touched: Vec<Place>,
    /// Those that have one at every end of the function so far.
    sets: Option<Vec<Place>>,
}

/// Parts of a value that are the same as a place.
type Same = Vec<(Vec<Step>, Place)>;

impl Finder<'_> {
    fn function(&mut self, f: &FnDef) -> Summary {
        self.pairs.clear();
        self.rebound.clear();
        self.current = Summary::default();
        self.params = f.params.iter().map(|p| p.name.clone()).collect();
        self.raised.clear();
        self.fresh.clear();
        self.touched.clear();
        self.sets = None;
        self.is_init = f.name == "__init__";
        self.block(&f.body);
        if !leaves(&f.body) {
            self.end();
        }
        let sets = self.sets.take().unwrap_or_default();
        self.current.sets = sets.into_iter().filter(|p| !p.steps.is_empty()).collect();
        for p in std::mem::take(&mut self.raised) {
            if let Some(lost) = self.lost_for_caller(&p).filter(|l| !self.current.lost_if_raised.contains(l)) {
                self.current.lost_if_raised.push(lost);
            }
        }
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
        name.ends_with(AT_START) || self.params.iter().any(|p| p == name) && !self.rebound.contains(name)
    }

    /// The function ends here. Its caller can still use `self` and the arguments.
    fn end(&mut self) {
        match &mut self.sets {
            Some(sets) => sets.retain(|p| self.fresh.contains(p)),
            None => self.sets = Some(self.fresh.clone()),
        }
        for p in self.pairs.clone() {
            if let Some(lost) = self.lost_for_caller(&p).filter(|l| !self.current.lost.contains(l)) {
                self.current.lost.push(lost);
            }
            let both = p.sides.iter().all(|s| self.is_param(&s.root) || s.is_in_object());
            let is_part = |s: &Place| !s.steps.is_empty();
            let is_new = p.sides[0].root != p.sides[1].root || p.sides.iter().all(is_part);
            if both && is_new && !self.current.pairs.contains(&p.sides) {
                self.current.pairs.push(p.sides);
            }
        }
    }

    /// The part of an argument that doesn't have a change that it has in Python. Reports the
    /// change if other code can see that without the argument.
    fn lost_for_caller(&mut self, p: &Pair) -> Option<(Place, Change)> {
        let change = p.changed.as_ref()?;
        let (from, to) = (&p.sides[change.side], &p.sides[1 - change.side]);
        let is_local = !self.is_param(&from.root) && !is_global(&from.root);
        // Nobody has the new object under a name yet, but it is there to be used.
        let is_new = self.is_init && to.root == "self";
        if is_global(&to.root) || is_new || is_local && to.is_in_object() {
            self.report(change);
            return None;
        }
        (self.is_param(&to.root) || to.is_in_object()).then(|| (to.clone(), change.clone()))
    }

    fn report(&mut self, change: &Change) {
        // Values that were read before an assignment have a hidden name.
        let name = |n: &str| match n.starts_with(crate::parser::CHAIN_NAME) {
            _ if n.starts_with("the ") => n.to_string(),
            true => "the value read before it".to_string(),
            false => format!("`{}`", n),
        };
        let (from, to) = match change.from == change.to {
            true => (name(&change.from), "what the caller gave".to_string()),
            false => (name(&change.from), name(&change.to)),
        };
        let msg = format!("this changes {}, but not {}, which has its own copy", from, to);
        if !self.found.iter().any(|o| o.span == change.span) {
            self.found.push(Diagnostic::new(msg, change.span).with_help(COPY_HELP));
        }
    }

    /// The program uses `place`.
    fn read(&mut self, place: &Place, only: Option<&HashSet<String>>) {
        self.read_late(place, only);
        // Another name for an argument.
        for p in self.pairs.clone() {
            for side in (0..2).filter(|s| p.sides[*s].contains(place)) {
                let rest = place.steps.get(p.sides[side].steps.len()..).unwrap_or_default();
                self.read_late(&p.sides[1 - side].with(rest), only);
            }
        }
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

    /// Remembers uses of an argument that would see an earlier change of another one in Python, if
    /// both are the same object.
    fn read_late(&mut self, place: &Place, only: Option<&HashSet<String>>) {
        let is_start = place.root.ends_with(AT_START);
        if !is_start && !self.params.contains(&place.root) {
            return;
        }
        let place = &Place { root: place.root.trim_end_matches(AT_START).to_string(), ..place.clone() };
        let fields = only.map(|names| {
            let mut names: Vec<&String> = names.iter().collect();
            names.sort();
            names.into_iter().map(|f| place.with(&[Step::Field(f.clone())])).collect()
        });
        for place in fields.unwrap_or_else(|| vec![place.clone()]) {
            if !is_start && self.fresh.iter().any(|p| p.contains(&place)) {
                continue;
            }
            for changed in self.current.changes.iter().chain(&self.touched).filter(|c| c.root != place.root) {
                let late = (place.clone(), changed.clone());
                if !self.current.late.contains(&late) && self.current.late.len() < MAX_PAIRS {
                    self.current.late.push(late);
                }
            }
        }
    }

    /// `place` is changed in place.
    fn change(&mut self, place: &Place, span: Span) {
        if self.copied_fields.iter().any(|p| p.contains(place)) && !self.found.iter().any(|o| o.span == span) {
            let msg = format!("this changes `{}`, but another object got its own copy of that", place.show());
            self.found.push(Diagnostic::new(msg, span).with_help(COPY_HELP));
        }
        self.change_known(place, span);
    }

    /// The same, if the change itself was already looked at.
    fn change_known(&mut self, place: &Place, span: Span) {
        let is_whole = self.params.contains(&place.root) && place.steps.is_empty() && !self.fresh.contains(place);
        if is_whole && place.root != "self" && !self.touched.contains(place) {
            self.touched.push(place.clone());
        }
        // That a whole argument is changed is known where the call is: it can depend on the call.
        let is_part = self.params.contains(&place.root) && !place.steps.is_empty();
        let is_visible = is_part || place.is_in_object() || is_global(&place.root);
        if is_visible && !self.fresh.iter().any(|p| p.contains(place)) {
            let own = Place { base: String::new(), ..place.clone() };
            if !self.current.changes.contains(&own) {
                self.current.changes.push(own);
            }
        }
        // Then neither side has both changes.
        let is_other = |p: &&Pair| p.changed.as_ref().is_some_and(|c| p.sides[1 - c.side].contains(place) && !p.sides[c.side].contains(place));
        let both: Vec<Pair> = self.pairs.iter().filter(is_other).cloned().collect();
        for mut p in both {
            let Some(old) = p.changed.take() else { continue };
            let (from, to) = (p.sides[1 - old.side].show(), p.sides[old.side].show());
            p.changed = Some(Change { side: 1 - old.side, span, from, to });
            if !self.pairs.contains(&p) && self.pairs.len() < MAX_PAIRS {
                self.pairs.push(p);
            }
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
        if place.steps.is_empty() && self.params.contains(&place.root) && !self.fresh.contains(place) {
            for side in self.pairs.iter_mut().flat_map(|p| &mut p.sides).filter(|s| s.root == place.root) {
                side.root.push(AT_START);
            }
        }
        let is_field = place.steps.iter().all(|s| matches!(s, Step::Field(_)));
        if is_field && self.params.contains(&place.root) && !self.fresh.contains(place) {
            self.fresh.push(place.clone());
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
                    if p.changed.as_ref().is_some_and(|c| c.side == side) {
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

    /// The functions that a call may run, with what they do.
    fn called(&self, kind: &CallKind) -> Vec<(String, Summary)> {
        let mut keys: Vec<String> = kind.function_key().into_iter().collect();
        let (classes, method) = match kind {
            CallKind::ClassMethod { class_name, method } => (self.typed.class_descendants.get(class_name), method.as_str()),
            CallKind::ProtocolMethod { protocol, method } => (self.typed.protocol_impls.get(protocol), method.as_str()),
            _ => (None, ""),
        };
        keys.extend(classes.into_iter().flatten().map(|c| format!("{}::{}", c, method)));
        keys.into_iter().filter_map(|k| self.summaries.get(&k).map(|s| (k.clone(), s.clone()))).collect()
    }

    /// The places that a call gives as the parameter `name`.
    fn given(&self, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        self.given_to(&info.kind.function_key().unwrap_or_default(), info, callee, args, name)
    }

    /// The same, for the function `key`.
    fn given_to(&self, key: &str, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        let name = name.trim_end_matches(AT_START);
        if name.starts_with('<') || is_global(name) {
            return vec![Place::new(name, Vec::new())];
        }
        let value = if name == "self" {
            match &callee.kind {
                ExprKind::Attr { value, .. } => Some(value.as_ref()),
                _ => None,
            }
        } else {
            let sig = self.typed.func_sigs.get(key);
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
        self.parts(e);
        if self.can_raise(e) {
            self.raise();
        }
    }

    /// There may be an exception here. What handles it doesn't get what comes after this.
    fn raise(&mut self) {
        self.current.may_raise = true;
        let changed = self.pairs.iter().filter(|p| p.changed.is_some());
        let new: Vec<Pair> = changed.filter(|p| !self.raised.contains(p)).cloned().collect();
        self.raised.extend(new);
    }

    /// Can `e` itself raise an exception, apart from its parts?
    fn can_raise(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Index { .. } | ExprKind::Await(_) => true,
            ExprKind::Binary { op, right, .. } => can_divide_by_zero(matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod), right),
            ExprKind::Call { .. } => match self.typed.call_info.get(&e.id).map(|i| &i.kind) {
                Some(CallKind::Builtin(f)) => matches!(f.as_str(), "int" | "float" | "next" | "open" | "input" | "min" | "max"),
                Some(CallKind::BuiltinMethod { method }) => matches!(method.as_str(), "pop" | "remove" | "index" | "popitem"),
                Some(CallKind::CallableValue | CallKind::MathFn(_)) => true,
                // For functions, `call` looks at what was changed before that.
                _ => false,
            },
            _ => false,
        }
    }

    fn parts(&mut self, e: &Expr) {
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
        self.check_key(e, &info.kind, args);
        let called = self.called(&info.kind);
        let may_raise = called.iter().any(|(_, s)| s.may_raise);
        if may_raise {
            self.raise();
        }
        for (key, summary) in &called {
            self.check_late(key, summary, e, &info, callee, args);
            for place in &summary.changes {
                for given in self.given_to(key, &info, callee, args, &place.root) {
                    self.change_known(&given.with(&place.steps), e.span);
                }
            }
        }
        if may_raise {
            self.raise();
        }
        if let Some(((key, first), rest)) = called.split_first() {
            for place in first.sets.iter().filter(|p| rest.iter().all(|(_, s)| s.sets.contains(p))) {
                // Only the place itself: other names still have the old value.
                if let Some(given) = self.given_to(key, &info, callee, args, &place.root).first() {
                    self.set(&given.with(&place.steps), e.span);
                }
            }
        }
        for (key, summary) in called {
            self.add_lost(&key, summary.lost, false, &info, callee, args);
            self.add_lost(&key, summary.lost_if_raised, true, &info, callee, args);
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
                        let target = p.with(&a.steps);
                        // `self.f(self.xs)` stores a copy that misses what `f` changes in `self.xs`.
                        let changes = summary.changes.iter().filter(|c| c.root != b.root && !c.is_in_object());
                        let changes: Vec<Place> = changes
                            .flat_map(|c| self.given(&info, callee, args, &c.root).into_iter().map(|g| g.with(&c.steps)))
                            .collect();
                        for (_, from) in same.iter().filter(|(_, p)| !target.overlaps(p) && changes.iter().any(|c| p.contains(c))) {
                            let change = Change { side: 1, span: e.span, from: from.show(), to: target.show() };
                            self.pairs.push(Pair { sides: [target.clone(), from.clone()], changed: Some(change) });
                        }
                        self.add(&target, &same);
                    }
                }
            }
            _ => {}
        }
    }

    /// Reports `self.f(self.items)` if `f` changes `self.items` and then uses its parameter, which
    /// is a copy, or the other way around.
    fn check_late(&mut self, key: &str, summary: &Summary, e: &Expr, info: &CallInfo, callee: &Expr, args: &[CallArg]) {
        for (used, changed) in &summary.late {
            // Those have a check of their own.
            if changed.is_in_object() || self.found.iter().any(|o| o.span == e.span) {
                continue;
            }
            let places = |p: &Place| -> Vec<Place> {
                let given = self.given_to(key, info, callee, args, &p.root);
                given.iter().map(|g| g.with(&p.steps)).collect()
            };
            let (used_places, changed_places) = (places(used), places(changed));
            // A new value for `self.xs` doesn't change the list that was there.
            if let Some(place) = used_places.iter().find(|u| changed_places.iter().any(|c| u.sees(c))) {
                let name = if used.steps.is_empty() { used } else { changed };
                let msg = format!("this call may change `{}` while it also uses it as `{}`", place.show(), name.show());
                let help = "give the function a copy such as `xs[:]`, or let it use only one of the two names";
                self.found.push(Diagnostic::new(msg, e.span).with_help(help));
                continue;
            }
            for (used, changed) in used_places.iter().zip(&changed_places) {
                let is_own = |p: &Place| self.params.contains(&p.root) && !self.fresh.iter().any(|f| f.contains(p));
                let late = (used.clone(), changed.clone());
                let is_new = used.root != changed.root && !self.current.late.contains(&late);
                if is_new && is_own(used) && is_own(changed) && self.current.late.len() < MAX_PAIRS {
                    self.current.late.push(late);
                }
            }
        }
    }

    /// `sorted(xs, key=f)` gives `f` copies of the items.
    fn check_key(&mut self, e: &Expr, kind: &CallKind, args: &[CallArg]) {
        let CallKind::Builtin(name) = kind else { return };
        let (function, items) = match (name.as_str(), args) {
            ("map" | "filter", [f, items, ..]) => (f, items),
            ("sorted" | "min" | "max", [items, ..]) => {
                let Some(key) = args.iter().find(|a| a.name.as_deref() == Some("key")) else { return };
                (key, items)
            }
            _ => return,
        };
        let changes = match &function.value.kind {
            ExprKind::Lambda { params, body } => {
                let mut found = false;
                body.walk(&mut |e| {
                    let places = changed_places(e, self.typed).into_iter().filter_map(|p| self.place(p));
                    found |= places.into_iter().any(|p| params.first().is_some_and(|own| own.name == p.root));
                });
                found
            }
            ExprKind::Name(n) if self.typed.func_sigs.contains_key(n) => {
                self.typed.func_sigs[n].param_modes.first() == Some(&ParamMode::BorrowMut)
            }
            _ => self.typed.callables.as_ref().is_some_and(|c| c.may_change(&function.value, 0)),
        };
        if !changes {
            return;
        }
        for (steps, place) in self.same_items(&items.value) {
            if steps.len() == 1 {
                let (from, to) = ("the item in the function".to_string(), place.show());
                let change = Change { side: 0, span: e.span, from, to };
                self.pairs.push(Pair { sides: [Place::new("", Vec::new()), place], changed: Some(change) });
            }
        }
    }

    /// Remembers which arguments miss a change after a call of the function `key`.
    fn add_lost(
        &mut self,
        key: &str,
        lost: Vec<(Place, Change)>,
        if_raised: bool,
        info: &CallInfo,
        callee: &Expr,
        args: &[CallArg],
    ) {
        for (place, change) in lost {
            let given = self.given_to(key, info, callee, args, &place.root);
            let mut places: Vec<Place> = given.iter().map(|g| g.with(&place.steps)).collect();
            // Other names of the same object miss it too.
            for p in &self.pairs {
                for side in 0..2 {
                    let (own, other) = (&p.sides[side], &p.sides[1 - side]);
                    let rest = places.iter().find(|p| own.contains(p)).map(|p| p.steps.get(own.steps.len()..).unwrap_or_default().to_vec());
                    let new = rest.filter(|_| !other.root.is_empty()).map(|rest| other.with(&rest));
                    places.extend(new.filter(|n| !places.contains(n)));
                }
            }
            for place in places {
                let sides = [Place::new("", Vec::new()), place];
                let pair = Pair { sides, changed: Some(Change { side: 0, ..change.clone() }) };
                let pairs = if if_raised { &mut self.raised } else { &mut self.pairs };
                if !pairs.contains(&pair) && pairs.len() < MAX_PAIRS {
                    pairs.push(pair);
                }
            }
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

    /// `x = C(...)`, where `__init__` gives one list to two fields.
    fn add_new_object(&mut self, target: &Expr, value: &Expr) {
        let (Some(info), Some(place)) = (self.typed.call_info.get(&value.id), self.place(target)) else { return };
        let CallKind::ClassInit(class) = &info.kind else { return };
        let Some(summary) = self.summaries.get(&format!("{}::__init__", class)) else { return };
        for [a, b] in summary.pairs.clone() {
            if a.root == "self" && b.root == "self" {
                self.add(&place.with(&a.steps), &vec![(Vec::new(), place.with(&b.steps))]);
            }
        }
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
        if place.steps.is_empty() && self.params.contains(&place.root) && !self.fresh.contains(&place) {
            // `xs = xs or []` may still be what the caller gave.
            for (_, from) in same.iter_mut().filter(|(_, from)| from.root == place.root) {
                from.root.push(AT_START);
            }
        }
        // `self.xs = self.xs or []` may leave it as it is.
        let may_stay = same.iter().any(|(steps, from)| steps.is_empty() && *from == place);
        match place.steps.split_last() {
            Some((_, outer)) if may_stay => self.change(&Place { steps: outer.to_vec(), ..place.clone() }, target.span),
            _ => self.set(&place, target.span),
        }
        same.retain(|(_, from)| !place.contains(from));
        self.add(&place, &same);
    }

    /// Checks blocks of which any one may run.
    fn branches<'e>(&mut self, blocks: impl IntoIterator<Item = &'e [Stmt]>, may_skip: bool) {
        let before = self.pairs.clone();
        let mut after = if may_skip { before.clone() } else { Vec::new() };
        let fresh = self.fresh.clone();
        let mut fresh_after = may_skip.then(|| fresh.clone());
        for b in blocks {
            self.pairs = before.clone();
            self.fresh.clone_from(&fresh);
            self.block(b);
            if !leaves(b) {
                match &mut fresh_after {
                    Some(all) => all.retain(|p| self.fresh.contains(p)),
                    None => fresh_after = Some(self.fresh.clone()),
                }
            }
            // What comes after it only runs if it doesn't leave.
            if !leaves(b) {
                for p in self.pairs.drain(..) {
                    if !after.contains(&p) {
                        after.push(p);
                    }
                }
            }
        }
        self.fresh = fresh_after.unwrap_or(fresh);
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
                self.add_new_object(target, value);
            }
            StmtKind::AugAssign { target, op, value } => {
                self.expr(value);
                self.indexes(target);
                if can_divide_by_zero(matches!(op, AugOp::Div | AugOp::FloorDiv | AugOp::Mod), value) {
                    self.raise();
                }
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
            StmtKind::Raise(e, cause) => {
                self.exprs(e.iter().chain(cause));
                self.raise();
            }
            StmtKind::Assert { cond, msg } => {
                self.exprs(std::iter::once(cond).chain(msg));
                self.raise();
            }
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
                let outer = std::mem::take(&mut self.raised);
                self.branches([body.as_slice()], true);
                let raised = std::mem::replace(&mut self.raised, outer);
                let normal = self.pairs.clone();
                let add = |pairs: &mut Vec<Pair>, more: Vec<Pair>| {
                    more.into_iter().for_each(|p| if !pairs.contains(&p) { pairs.push(p) });
                };
                add(&mut self.pairs, raised);
                self.branches(handlers.iter().map(|h| h.body.as_slice()), handlers.is_empty());
                add(&mut self.pairs, normal);
                self.branches(else_body.as_deref(), true);
                self.block(finally_body.as_deref().unwrap_or_default());
            }
            StmtKind::Match { subject, arms } => {
                self.expr(subject);
                self.exprs(arms.iter().filter_map(|a| a.guard.as_ref()));
                self.branches(arms.iter().map(|a| a.body.as_slice()), true);
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
        }
    }

    /// Does `to = from` put a changed copy back?
    fn is_back(&self, from: &Place, to: &Place) -> bool {
        self.pairs.iter().any(|p| {
            // Not if `to` is the side that was changed.
            let is_old = |s: usize| p.changed.as_ref().is_some_and(|c| c.side == 1 - s);
            (0..2).any(|s| p.sides[s] == *from && to.contains(&p.sides[1 - s]) && !is_old(s))
        })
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

fn can_divide_by_zero(divides: bool, by: &Expr) -> bool {
    divides && !matches!(by.kind, ExprKind::Int(n) if n != 0)
}

fn leaves(block: &[Stmt]) -> bool {
    matches!(block.last().map(|s| &s.kind), Some(StmtKind::Return(_) | StmtKind::Raise(..)))
}
