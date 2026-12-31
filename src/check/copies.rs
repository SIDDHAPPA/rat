//! Finds programs that would print something else in Python because values are copied in Rat.
//!
//! After `p = people[0]`, both names are the same object in Python, while Rat's `p` is a copy.
//! That only shows if one of them is changed in place and the other one is used after that, so
//! this looks for a change of one side of such a pair, followed by a use of the other.

use super::calls::{bodies, changed_places};
use crate::parser::ANY;
use std::cell::RefCell;
use super::{CallInfo, CallKind, ParamMode, Typed};
use crate::ast::*;
use super::builtins::{DICT_MUTATING_METHODS, LIST_MUTATING_METHODS, SET_MUTATING_METHODS};
use crate::constants::{constant_read, local_names};
use super::infer::DEQUE_SIDES;
use super::kept::{can_hold_function, Kept};
use crate::parser::{AT_LEAST, CHAIN_NAME, EXACTLY, MERGE, UNPACK, YIELD};
use crate::diagnostics::{Diagnostic, Span};
use crate::scope::is_global;
use crate::types::Type;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Longer places end in `Step::More`.
const MAX_STEPS: usize = 4;
const MAX_PAIRS: usize = 200;
/// How the step from a value to a variable starts that a function in it keeps.
const KEPT: char = ' ';
/// The part of an iterator or of `d.keys()` that is the list or dict it goes over.
const VIEW: &str = "\u{1}";
/// How the name of a changed value without a name starts.
const NO_NAME: &str = "the value ";
const NO_NAME_HELP: &str = "in Python they are one object. Change the original itself, such as `box.rows[0].append(x)`, or do that in a \
                            method of its class. If you want a copy, write `copy.deepcopy(...)`";
/// Marks what a parameter was at the start of the function, after it got another value.
const AT_START: char = '@';
const COPY_HELP: &str = "in Python they are one object: change it through one name only, or put the changed value back. \
                         If you want a copy, write `copy.deepcopy(...)`";

/// How the name of the place starts that stands for what Python has: `<python 12 given>` for what
/// the call 12 gives to it, and `<python 12 got>` for what that call gets.
const IN_PYTHON: &str = "<python ";
/// Marks for `Typed::python_watch`. The program changes its copy of a list that Python got.
pub const GIVEN_CHANGED: u8 = 1;
/// It uses its copy after Python may have changed the list.
pub const GIVEN_USED: u8 = 2;
/// The same for a list that comes from Python.
pub const GOT_CHANGED: u8 = 4;
pub const GOT_USED: u8 = 8;

/// What a call that runs in Python has to check.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    pub marks: u8,
    /// The numbers of lists (see `list_number`) that it mustn't change, as the program uses its
    /// copies after it.
    pub lists: BTreeSet<u32>,
}

/// The number of the lists that the call `id` gives to Python or gets from it.
pub fn list_number(id: NodeId, is_given: bool) -> u32 {
    id.0.wrapping_mul(2) + u32::from(is_given)
}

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
    /// The calls that may have changed a list that is in Python.
    ops: Vec<NodeId>,
}

/// What a call does with its arguments. The places start with names of parameters, or `self`.
#[derive(Clone, Debug, Default, PartialEq)]
struct Summary {
    /// Parts of the result that are parts of arguments.
    returns: Vec<(Vec<Step>, Place)>,
    /// The same for the items that a generator gives.
    yields: Vec<(Vec<Step>, Place)>,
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
    /// The calls in it that can change something in Python.
    python_ops: Vec<NodeId>,
    /// Parts of variables outside of the function that it uses.
    outer_reads: Vec<Place>,
}

impl Place {
    fn new(root: &str, steps: Vec<Step>) -> Place {
        Place { root: root.to_string(), steps, base: String::new() }
    }

    /// The object `base` of a class with shared objects.
    fn object(class: &str, base: String) -> Place {
        Place { root: format!("<{}>", class), steps: Vec::new(), base }
    }

    fn in_python(id: NodeId, what: &str) -> Place {
        let root = format!("{}{} {}>", IN_PYTHON, id.0, what);
        Place { base: root.clone(), root, steps: Vec::new() }
    }

    fn is_in_python(&self) -> bool {
        self.root.starts_with(IN_PYTHON)
    }

    /// Does it come from Python?
    fn is_got(&self) -> bool {
        self.is_in_python() && self.root.ends_with("got>")
    }

    /// Is this what an iterator or a dict view goes over?
    fn is_view(&self) -> bool {
        matches!(self.steps.last(), Some(Step::Field(f)) if f == VIEW)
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
        if self.is_in_python() {
            return self.root.clone();
        }
        let mut out = match self.is_in_object() {
            true if self.base.is_empty() => self.root.trim_matches(['<', '>']).to_string(),
            true => self.base.clone(),
            false => self.root.trim_end_matches(AT_START).to_string(),
        };
        for (i, s) in self.steps.iter().enumerate() {
            let is_side = i > 0 && self.steps[i - 1] == Step::Field(DEQUE_SIDES.to_string());
            match s {
                // `d[0]` for a deque.
                Step::Field(f) if f == DEQUE_SIDES => {}
                Step::Item(_) if is_side => {}
                // The number of items.
                Step::Field(f) if f.is_empty() || f.starts_with(KEPT) || f == VIEW => break,
                Step::Field(f) => out.push_str(&format!(".{}", f)),
                Step::Item(Some(i)) => out.push_str(&format!("[{}]", i)),
                Step::Item(None) => out.push_str("[...]"),
                Step::More => break,
            }
        }
        out
    }
}

pub fn check_copies(program: &Program, typed: &Typed, diags: &mut Vec<Diagnostic>) -> HashMap<NodeId, Watch> {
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
        replaced: super::changes::replaced_in_calls(program, typed),
        constants: HashSet::new(),
        locals: HashSet::new(),
        kept: super::kept::kept_params(program, typed),
        shares: Vec::new(),
        late_reads: Vec::new(),
        repeated: Vec::new(),
        sets: None,
        roots: RefCell::new(HashMap::new()),
        watch: HashMap::new(),
    };
    for (key, f) in &fns {
        finder.reads.insert(key.clone(), super::calls::fields_used(f));
        walk_stmts(&f.body, &mut |e| finder.constants.extend(constant_read(e).map(str::to_string)));
    }
    let later = run_later(program, &fns);
    // A function can call others that come later.
    for _ in 0..20 {
        let mut changed = false;
        finder.add_late_reads(&later);
        for (key, f) in &fns {
            let new = finder.function(key, f);
            changed |= finder.summaries.get(key) != Some(&new);
            finder.summaries.insert(key.clone(), new);
        }
        if !changed {
            break;
        }
    }
    finder.add_late_reads(&later);
    finder.found.clear();
    for (key, f) in &fns {
        finder.function(key, f);
    }
    finder.roots.borrow_mut().clear();
    finder.params.clear();
    finder.locals.clear();
    finder.shares.clear();
    finder.pairs.clear();
    finder.repeated.clear();
    let top: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    top.into_iter().for_each(|s| finder.stmt(s));
    finder.found.retain(|new| diags.iter().all(|old| old.span != new.span));
    diags.append(&mut finder.found);
    finder.watch
}

/// The functions that can run where the program doesn't call them by name: those that are used as
/// values, generators, `async` functions and methods such as `__str__`.
fn run_later(program: &Program, fns: &[(String, &FnDef)]) -> HashSet<String> {
    let names: HashSet<&str> = fns.iter().map(|(key, _)| key.as_str()).collect();
    let is_special = |f: &FnDef| f.name.starts_with("__") && f.name.ends_with("__") && f.name != "__init__";
    let special = fns.iter().filter(|(_, f)| f.is_generator || f.is_async || is_special(f));
    let mut out: HashSet<String> = special.map(|(key, _)| key.clone()).collect();
    let mut called = HashSet::new();
    let mut add = |e: &Expr| match &e.kind {
        ExprKind::Call { callee, .. } => drop(called.insert(callee.id)),
        ExprKind::Name(n) if names.contains(n.as_str()) && !called.contains(&e.id) => drop(out.insert(n.clone())),
        _ => {}
    };
    fns.iter().for_each(|(_, f)| walk_stmts(&f.body, &mut |e| add(e)));
    for item in &program.items {
        if let TopItem::Stmt(s) = item {
            walk_stmts(std::slice::from_ref(s), &mut |e| add(e));
        }
    }
    out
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
    /// For each function, the fields that a call of it can give a new value.
    replaced: HashMap<String, HashSet<String>>,
    /// The constants that functions read, which are variables of the program.
    constants: HashSet<String>,
    /// The variables of the function, which hide constants with the same name.
    locals: HashSet<String>,
    /// For each function, the parameters that functions inside it keep.
    kept: HashMap<String, Vec<Kept>>,
    /// What functions use that can run at places where the program doesn't call them.
    late_reads: Vec<Place>,
    /// The variables that the function shares with those inside it.
    shares: Vec<Shared>,
    /// Lists that have the same object more than once in Python, as in `[[0]] * 3`.
    repeated: Vec<Place>,
    /// Those that have one at every end of the function so far.
    sets: Option<Vec<Place>>,
    /// The types of the variables, if the program has an `Any`.
    roots: RefCell<HashMap<String, Type>>,
    /// See `Typed::python_watch`.
    watch: HashMap<NodeId, Watch>,
}

/// Parts of a value that are the same as a place.
type Same = Vec<(Vec<Step>, Place)>;

impl Finder<'_> {
    fn add_late_reads(&mut self, later: &HashSet<String>) {
        let reads = later.iter().filter_map(|key| self.summaries.get(key)).flat_map(|s| s.outer_reads.iter().cloned());
        let reads: Vec<Place> = reads.collect();
        self.late_reads = reads;
    }

    /// Remembers that the function uses a variable outside of it.
    fn read_outer(&mut self, place: &Place, only: Option<&HashSet<String>>) {
        if !self.is_outer(place) || self.fresh.iter().any(|p| p.contains(place)) {
            return;
        }
        let whole = Place { base: String::new(), ..place.clone() };
        let mut places = match only {
            Some(names) => names.iter().map(|f| whole.with(&[Step::Field(f.clone())])).collect(),
            None => vec![whole],
        };
        places.sort_by_key(Place::show);
        for mut p in places {
            if self.current.outer_reads.len() >= MAX_PAIRS {
                p.steps.clear();
            }
            if !self.current.outer_reads.contains(&p) {
                self.current.outer_reads.push(p);
            }
        }
    }

    fn function(&mut self, key: &str, f: &FnDef) -> Summary {
        if self.typed.has_any_type {
            let sig = self.typed.func_sigs.get(key);
            let params = sig.into_iter().flat_map(|s| &s.params).map(|p| (p.name.clone(), p.ty.clone()));
            let mut roots: HashMap<String, Type> = params.collect();
            if let Some((class, _)) = key.split_once("::") {
                roots.insert("self".to_string(), Type::Class(class.to_string()));
            }
            self.roots.replace(roots);
        }
        self.pairs.clear();
        self.repeated.clear();
        self.rebound.clear();
        self.current = Summary::default();
        self.params = f.params.iter().map(|p| p.name.clone()).collect();
        self.locals = local_names(f);
        self.shares.clone_from(&f.shares);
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
        self.current.sets = sets.into_iter().filter(|p| !p.steps.is_empty() || self.is_outer(p)).collect();
        self.current.sets.retain(|p| self.shares.iter().all(|s| s.name != p.root));
        for p in std::mem::take(&mut self.raised) {
            if let Some(lost) = self.lost_for_caller(&p).filter(|l| !self.current.lost_if_raised.contains(l)) {
                self.current.lost_if_raised.push(lost);
            }
        }
        self.add_kept(key);
        std::mem::take(&mut self.current)
    }

    fn is_mutable(&self, e: &Expr) -> bool {
        self.typed.node_types.get(&e.id).is_some_and(|t| self.is_copied(t))
    }

    /// The same, or an `Any`: that can have been made from a list, which is a copy then.
    fn is_tracked(&self, e: &Expr) -> bool {
        self.is_mutable(e) || self.is_any(e) || self.has_items_of_any(e) || self.may_keep(e)
    }

    /// Can there be a function in `e` that keeps a parameter of the one that made it?
    fn may_keep(&self, e: &Expr) -> bool {
        !self.kept.is_empty() && self.typed.node_types.get(&e.id).is_some_and(|t| can_hold_function(t, self.typed, &mut HashSet::new()))
    }

    fn is_any(&self, e: &Expr) -> bool {
        self.typed.has_any_type && self.typed.node_types.get(&e.id) == Some(&Type::Any)
    }

    fn has_items_of_any(&self, e: &Expr) -> bool {
        self.typed.has_any_type
            && match self.typed.node_types.get(&e.id) {
                Some(Type::Any) => true,
                Some(Type::Dict(_, t)) => **t == Type::Any,
                Some(t) => t.iter_item_type() == Some(Type::Any),
                None => false,
            }
    }

    /// Is `place` an `Any` or a part of one?
    fn is_any_place(&self, place: &Place) -> bool {
        if !self.typed.has_any_type {
            return false;
        }
        if place.is_in_python() {
            // An `Any` with a Python object is that object.
            return place.is_got();
        }
        let root = place.root.trim_end_matches(AT_START);
        let mut ty = match place.is_in_object() {
            true => Type::Class(root.trim_matches(['<', '>']).to_string()),
            false => match self.roots.borrow().get(root) {
                Some(t) => t.clone(),
                None => return false,
            },
        };
        for step in &place.steps {
            ty = match (ty.not_none().clone(), step) {
                (Type::Any, _) => return true,
                (Type::Class(c) | Type::GenericClass(c, _), Step::Field(f)) => {
                    let fields = self.typed.classes.get(&c).map(|c| c.fields.as_slice()).unwrap_or_default();
                    match fields.iter().find(|i| i.name == *f) {
                        Some(f) => f.ty.clone(),
                        None => return false,
                    }
                }
                (Type::Dict(_, t) | Type::List(t) | Type::Set(t) | Type::Items(t), Step::Item(_)) => *t,
                (Type::Tuple(ts), Step::Item(Some(i))) => match i.parse::<usize>().ok().and_then(|i| ts.get(i)) {
                    Some(t) => t.clone(),
                    None => return false,
                },
                _ => return false,
            };
        }
        ty == Type::Any
    }

    /// Both are parts of an `Any`, which share what is in it.
    fn is_shared(&self, sides: &[Place; 2]) -> bool {
        self.typed.has_any_type && sides.iter().all(|s| self.is_any_place(s))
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
            let [Some(a), Some(b)] = [&p.sides[0], &p.sides[1]].map(|s| self.for_caller(s)) else { continue };
            let sides = [a, b];
            let is_part = |s: &Place| !s.steps.is_empty();
            let is_new = sides[0].root != sides[1].root || sides.iter().all(is_part);
            if is_new && !self.current.pairs.contains(&sides) {
                self.current.pairs.push(sides);
            }
        }
    }

    /// What the caller calls `place`, if it can use that.
    fn for_caller(&self, place: &Place) -> Option<Place> {
        if let Some(own) = self.shares.iter().find(|s| s.name == place.root) {
            // Each call has a new one, but a parameter starts as what the caller gave.
            let param = own.param.clone().filter(|_| !self.is_replaced(place))?;
            return Some(Place { root: param, ..place.clone() });
        }
        (self.is_param(&place.root) || place.is_in_object() || self.is_outer(place)).then(|| place.clone())
    }

    /// Has the variable of `place` got another value in this function?
    fn is_replaced(&self, place: &Place) -> bool {
        self.fresh.iter().any(|p| p.steps.is_empty() && p.root == place.root)
    }

    /// What functions inside this one do with its parameters after it has ended.
    fn add_kept(&mut self, key: &str) {
        for k in self.kept.get(key).cloned().unwrap_or_default() {
            let param = Place::new(&k.param, Vec::new());
            if let Some(span) = k.changed {
                let change = Change { side: 0, span, from: k.param.clone(), to: KEPT.to_string(), ops: Vec::new() };
                // Nobody has the new object under a name yet.
                match self.is_init && k.param == "self" {
                    true => self.report(&change),
                    false => self.current.lost.push((param.clone(), change)),
                }
            }
            let step = vec![Step::Field(format!("{}{}", KEPT, k.param))];
            if k.is_returned {
                self.current.returns.push((step.clone(), param.clone()));
            }
            for holder in k.holders.iter().filter(|h| **h != k.param) {
                self.current.pairs.push([Place::new(holder, step.clone()), param.clone()]);
            }
        }
    }

    /// The part of an argument that doesn't have a change that it has in Python. Reports the
    /// change if other code can see that without the argument.
    fn lost_for_caller(&mut self, p: &Pair) -> Option<(Place, Change)> {
        let change = p.changed.as_ref()?;
        let (from, to) = (&p.sides[change.side], &p.sides[1 - change.side]);
        let is_local = !self.is_param(&from.root) && !self.is_outer(from);
        // Nobody has the new object under a name yet, but it is there to be used.
        let is_new = self.is_init && to.root == "self";
        let is_own = self.shares.iter().any(|s| s.name == to.root);
        let is_outer = self.is_outer(to);
        // The caller can see if anything uses it after this, but not if that runs at any time.
        let is_used = is_outer && self.late_reads.iter().any(|p| to.overlaps(p));
        if is_used || is_new || is_local && to.is_in_object() {
            self.report(change);
            return None;
        }
        (is_outer && !is_own || self.is_param(&to.root) || to.is_in_object()).then(|| (to.clone(), change.clone()))
    }

    fn report(&mut self, change: &Change) {
        // Only the running program knows if Python still has the list.
        if change.to.starts_with(IN_PYTHON) {
            return self.watch_python(&change.to, &[]);
        }
        if change.from.starts_with(IN_PYTHON) {
            return self.watch_python(&change.from, &change.ops);
        }
        if change.to.starts_with(KEPT) {
            if !self.found.iter().any(|o| o.span == change.span) {
                let msg = format!("this function can run after the one around it has ended, and then it changes its own copy of `{}`", change.from);
                let help = "in Python it changes what the caller gave: use a variable outside of the functions, or a class with a method that does this";
                self.found.push(Diagnostic::new(msg, change.span).with_help(help));
            }
            return;
        }
        if let Some(view) = change.to.strip_prefix(VIEW) {
            if !self.found.iter().any(|o| o.span == change.span) {
                let msg = format!("this changes `{}`, but `{}` still has what was in it before", change.from, view);
                let help = format!("in Python it sees the change: make `{}` after this line", view);
                self.found.push(Diagnostic::new(msg, change.span).with_help(help));
            }
            return;
        }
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
            let help = if change.from.starts_with(NO_NAME) { NO_NAME_HELP } else { COPY_HELP };
            self.found.push(Diagnostic::new(msg, change.span).with_help(help));
        }
    }

    /// Remembers that the program changes its copy of the list `name` in Python, or uses it after
    /// the calls `ops`.
    fn watch_python(&mut self, name: &str, ops: &[NodeId]) {
        let mut words = name[IN_PYTHON.len()..].split([' ', '>']);
        let Some(id) = words.next().and_then(|n| n.parse().ok()).map(NodeId) else { return };
        let is_given = words.next() == Some("given");
        let mark = match (is_given, ops.is_empty()) {
            (true, true) => GIVEN_CHANGED,
            (true, false) => GIVEN_USED,
            (false, true) => GOT_CHANGED,
            (false, false) => GOT_USED,
        };
        self.watch.entry(id).or_default().marks |= mark;
        for op in ops {
            self.watch.entry(*op).or_default().lists.insert(list_number(id, is_given));
        }
    }

    /// Something runs in Python, which can use and change all the lists that it has.
    fn run_python(&mut self, span: Span, ops: &[NodeId]) {
        for op in ops {
            if !self.current.python_ops.contains(op) {
                self.current.python_ops.push(*op);
            }
        }
        for mut p in std::mem::take(&mut self.pairs) {
            if let Some(side) = (0..2).find(|s| p.sides[*s].is_in_python()).filter(|_| !self.is_shared(&p.sides)) {
                match p.changed.take() {
                    Some(c) if c.side != side => {
                        self.report(&c);
                        continue;
                    }
                    Some(mut c) => {
                        c.ops.extend(ops.iter().filter(|o| !c.ops.contains(o)).copied().collect::<Vec<_>>());
                        p.changed = Some(c);
                    }
                    None => p.changed = Some(Change { side, span, from: p.sides[side].show(), to: p.sides[1 - side].show(), ops: ops.to_vec() }),
                }
            }
            if !self.pairs.contains(&p) {
                self.pairs.push(p);
            }
        }
    }

    /// `e`, which isn't a place, is changed in place, as in `box.get(0).append(1)`. If it is a part
    /// of something in Python, that misses the change.
    fn change_value(&mut self, e: &Expr, span: Span) {
        let from = value_name(e);
        for (_, place) in self.same(e).into_iter().filter(|(steps, _)| steps.is_empty()) {
            if self.is_any(e) && self.is_any_place(&place) {
                self.change(&place, span);
                continue;
            }
            let change = Change { side: 0, span, from: from.clone(), to: place.show(), ops: Vec::new() };
            let pair = Pair { sides: [Place::new("", Vec::new()), place], changed: Some(change) };
            if !self.pairs.contains(&pair) && self.pairs.len() < MAX_PAIRS {
                self.pairs.push(pair);
            }
        }
    }

    /// Reports `box.rows[box.next()] = 1` if `next` gives `box.rows` another list: Python changes the
    /// old one.
    fn check_index(&mut self, place: &Expr, span: Span) {
        let (value, index) = match &place.kind {
            ExprKind::Attr { value, .. } => return self.check_index(value, span),
            ExprKind::Index { value, index } => (value, index),
            _ => return,
        };
        self.check_index(value, span);
        if let Some(list) = self.replaced_by(value, index).filter(|_| !self.found.iter().any(|o| o.span == span)) {
            let msg = format!("working out this index can replace `{}`, and Python would change the old value", list.show());
            self.found.push(Diagnostic::new(msg, span).with_help("store the index in a variable before this line"));
        }
    }

    /// The place `value`, if a call in `later` can give it another value.
    fn replaced_by(&self, value: &Expr, later: &Expr) -> Option<Place> {
        let list = self.place(value)?;
        let mut found = false;
        later.walk(&mut |e| {
            let ExprKind::Call { callee, args } = &e.kind else { return };
            let Some(info) = self.typed.call_info.get(&e.id) else { return };
            let called = self.called(&info.kind);
            let names: HashSet<&String> = called.iter().filter_map(|(key, _)| self.replaced.get(key)).flatten().collect();
            let object = match &callee.kind {
                ExprKind::Attr { value, .. } => Some(value.as_ref()),
                _ => None,
            };
            // Only if the function gets that object: others can have a field with the same name.
            let mut given = object.into_iter().chain(args.iter().map(|a| &a.value)).filter_map(|e| self.place(e));
            let is_replaced = |s: &Step| matches!(s, Step::Field(f) if names.contains(f));
            found |= names.contains(&list.root)
                || given.any(|g| g.contains(&list) && list.steps.get(g.steps.len()..).is_some_and(|s| s.iter().any(is_replaced)));
        });
        found.then_some(list)
    }

    /// The same for `box.get(0)[1] = 2` and `box.get(0).x = 2`.
    fn change_target(&mut self, target: &Expr, span: Span) {
        self.check_index(target, span);
        match &target.kind {
            ExprKind::Tuple(items) => items.iter().for_each(|t| self.change_target(t, span)),
            ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } | ExprKind::Slice { value, .. }
                if self.place(target).is_none() && self.place(value).is_none() =>
            {
                self.change_value(value, span);
            }
            _ => {}
        }
    }

    /// The program uses `place`.
    fn read(&mut self, place: &Place, only: Option<&HashSet<String>>) {
        self.read_late(place, only);
        self.read_outer(place, only);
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
                (Some(fields), Some(Step::Field(f))) if place.contains(other) => fields.contains(f) || f.starts_with(KEPT) || f == VIEW,
                // Every use of an iterator depends on what it goes over, also `len(keys)`.
                _ if other.is_view() => place.overlaps(&Place { steps: other.steps[..other.steps.len() - 1].to_vec(), ..other.clone() }),
                _ => other.overlaps(place),
            };
            if is_used {
                self.report(change);
                if change.ops.is_empty() {
                    self.pairs.remove(i);
                } else {
                    // Python can change it again.
                    self.pairs[i].changed = None;
                }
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
        let is_one_of = |p: &&Place| p.contains(place) && place.steps.len() > p.steps.len();
        if let Some(list) = self.repeated.iter().find(is_one_of).filter(|_| !self.found.iter().any(|o| o.span == span)) {
            let msg = format!("this changes one item of `{}`, but in Python it has the same object more than once", list.show());
            let help = "make a new item each time: `[[0] * 3 for _ in range(3)]` or `rows.append(row[:])`";
            self.found.push(Diagnostic::new(msg, span).with_help(help));
        }
        if self.copied_fields.iter().any(|p| p.contains(place)) && !self.found.iter().any(|o| o.span == span) {
            let msg = format!("this changes `{}`, but another object got its own copy of that", place.show());
            self.found.push(Diagnostic::new(msg, span).with_help(COPY_HELP));
        }
        self.change_known(place, span);
    }

    /// The same, if the change itself was already looked at.
    fn change_known(&mut self, place: &Place, span: Span) {
        if place.is_in_python() {
            self.watch_python(&place.root, &[]);
        }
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
            p.changed = Some(Change { side: 1 - old.side, span, from, to, ops: Vec::new() });
            if !self.pairs.contains(&p) && self.pairs.len() < MAX_PAIRS {
                self.pairs.push(p);
            }
        }
        if self.typed.has_any_type {
            self.change_shared(place, span);
        }
        let shared: Vec<bool> = self.pairs.iter().map(|p| self.is_shared(&p.sides)).collect();
        for (p, is_shared) in self.pairs.iter_mut().zip(shared) {
            if p.changed.is_none() && !is_shared {
                // What `d.keys()` gives only changes with the dict itself, not with something in it.
                let shows = |s: usize| !p.sides[1 - s].is_view() || p.sides[s].steps.len() == place.steps.len();
                let side = (0..2).find(|s| p.sides[*s].contains(place) && shows(*s));
                // Not if that is a part of both.
                let side = side.filter(|s| !p.sides[1 - s].contains(place));
                p.changed = side.map(|side| {
                    let (from, mut to) = (p.sides[side].show(), p.sides[1 - side].show());
                    if p.sides[1 - side].is_view() {
                        to.insert_str(0, VIEW);
                    }
                    Change { side, span, from, to, ops: Vec::new() }
                });
            }
        }
    }

    /// A change of an `Any` is one of all its names. The caller has to know if it is an argument.
    fn change_shared(&mut self, place: &Place, span: Span) {
        if !self.is_any_place(place) {
            return;
        }
        let mut names = vec![place.clone()];
        for p in self.pairs.iter().filter(|p| self.is_shared(&p.sides)) {
            for side in (0..2).filter(|s| p.sides[*s].contains(place)) {
                names.push(p.sides[1 - side].with(place.steps.get(p.sides[side].steps.len()..).unwrap_or_default()));
            }
        }
        for name in names {
            for i in 0..self.pairs.len() {
                let sides = &self.pairs[i].sides;
                if self.pairs[i].changed.is_some() || self.is_shared(sides) {
                    continue;
                }
                let Some(side) = (0..2).find(|s| sides[*s].contains(&name) && !sides[1 - s].contains(&name)) else { continue };
                let (from, to) = (sides[side].show(), sides[1 - side].show());
                self.pairs[i].changed = Some(Change { side, span, from, to, ops: Vec::new() });
            }
            let is_arg = self.is_param(&name.root) || name.is_in_object() || is_global(&name.root);
            let root = name.root.trim_end_matches(AT_START).to_string();
            let own = Place { base: String::new(), root, ..name };
            if is_arg && !self.current.changes.contains(&own) {
                self.current.changes.push(own);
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
        self.repeated.retain(|p| !place.contains(p));
        let is_field = place.steps.iter().all(|s| matches!(s, Step::Field(_)));
        if is_field && (self.params.contains(&place.root) || self.is_outer(place)) && !self.fresh.contains(place) {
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

    /// Remembers that `target`, which is any item of a list, gets an object that the list has already.
    fn add_repeated(&mut self, target: &Place, same: &Same) {
        for (steps, from) in same {
            let item = target.with(steps);
            let Some((Step::Item(None), list)) = item.steps.split_last() else { continue };
            // `rows[i]` can be another object each time.
            let is_fixed = |p: &Place| p.steps.iter().all(|s| !matches!(s, Step::Item(None) | Step::More)) && !p.is_in_object();
            let is_one = same.iter().filter(|(s, _)| s == steps).all(|(_, p)| is_fixed(p) || target.contains(p));
            let sides = [&item, from];
            if is_one && self.pairs.iter().any(|p| p.changed.is_none() && p.sides.iter().eq(sides)) {
                let list = Place { steps: list.to_vec(), ..item.clone() };
                if !self.repeated.contains(&list) {
                    self.repeated.push(list);
                }
            }
        }
    }

    fn add(&mut self, target: &Place, same: &Same) {
        self.add_repeated(target, same);
        for (steps, place) in same {
            let sides = [target.with(steps), place.clone()];
            if sides[0].is_in_object() && sides[0].overlaps(&sides[1]) && sides[0].base != sides[1].base {
                if !self.copied_fields.contains(&sides[0]) && !self.is_shared(&sides) {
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
        if self.typed.has_any_type {
            e.walk(&mut |e| {
                if let ExprKind::Name(n) = &e.kind {
                    let whole = self.typed.narrowed_class.get(&e.id).map(|(t, _)| t);
                    if let Some(t) = whole.or(self.typed.node_types.get(&e.id)) {
                        self.roots.borrow_mut().entry(n.clone()).or_insert_with(|| t.clone());
                    }
                }
            });
        }
        place_of(e, self.typed)
    }

    /// The places that hold the same objects as the value of `e`, as Python sees it.
    fn same(&self, e: &Expr) -> Same {
        let mut views = self.views(e);
        if !self.is_tracked(e) && !self.has_mutable_items(e) {
            return views;
        }
        views.extend(self.same_value(e));
        views
    }

    /// What the iterator or dict view `e` goes over.
    fn views(&self, e: &Expr) -> Same {
        let sources: Vec<&Expr> = match &e.kind {
            ExprKind::Generator { iter, .. } => vec![iter],
            ExprKind::Call { callee, args } => match self.typed.call_info.get(&e.id).map(|c| &c.kind) {
                Some(CallKind::Builtin(f)) if matches!(f.as_str(), "iter" | "enumerate" | "zip" | "map" | "filter" | "reversed") => {
                    args.iter().map(|a| &a.value).collect()
                }
                Some(CallKind::BuiltinMethod { method }) if matches!(method.as_str(), "keys" | "values" | "items") => match &callee.kind {
                    ExprKind::Attr { value, .. } => vec![value],
                    _ => return Vec::new(),
                },
                Some(CallKind::UserFn(f)) if self.typed.func_sigs.get(f).is_some_and(|s| s.is_generator) => {
                    args.iter().map(|a| &a.value).collect()
                }
                // A function can give a view of what it got.
                Some(kind) if kind.function_key().is_some() => {
                    let same = self.same_as_result(e, callee, args).into_iter();
                    return same.filter(|(steps, _)| steps[..] == [Step::Field(VIEW.to_string())]).collect();
                }
                _ => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        let view = Step::Field(VIEW.to_string());
        let all = sources.into_iter().flat_map(|s| self.same(s));
        all.filter(|(steps, _)| steps.is_empty() || steps[..] == [view.clone()]).map(|(_, p)| (vec![view.clone()], p)).collect()
    }

    fn same_value(&self, e: &Expr) -> Same {
        if let Some(place) = self.place(e) {
            return self.with_names(vec![(Vec::new(), place)]);
        }
        match &e.kind {
            ExprKind::List(items) | ExprKind::Tuple(items) => {
                let items = items.iter().enumerate();
                items.flat_map(|(i, e)| put_in(Step::Item(Some(i.to_string())), self.same(e))).collect()
            }
            ExprKind::Dict(items) => items.iter().flat_map(|(_, v)| put_in(Step::Item(None), self.same(v))).collect(),
            ExprKind::IfElse { then, other, .. } => [self.same(then), self.same(other)].concat(),
            ExprKind::Binary { op: BinOp::Or | BinOp::And, left, right } => [self.same(left), self.same(right)].concat(),
            ExprKind::Await(e) => self.same(e),
            ExprKind::Attr { value, name } if is_tuple_list(value, name, self.typed) => self.same(value),
            // A part of a value that has no name.
            ExprKind::Attr { value, name } => parts_at(self.same(value), &Step::Field(name.clone())),
            ExprKind::Index { value, index } => parts_at(self.same(value), &item(index)),
            ExprKind::Binary { op: BinOp::Add | BinOp::BitOr, left, right } => [self.same_items(left), self.same_items(right)].concat(),
            ExprKind::Binary { op: BinOp::Mul, left, right } => [self.same_items(left), self.same_items(right)].concat(),
            ExprKind::ListComp { elt, target, .. } | ExprKind::SetComp { elt, target, .. } | ExprKind::Generator { elt, target, .. } => {
                put_in(Step::Item(None), self.same_in_loop(elt, target))
            }
            ExprKind::DictComp { elt, target, .. } => match &elt.kind {
                ExprKind::Tuple(items) if items.len() == 2 => put_in(Step::Item(None), self.same_in_loop(&items[1], target)),
                _ => Vec::new(),
            },
            // A copy of a list still has the same items.
            ExprKind::Slice { value, .. } => self.same_items(value),
            ExprKind::Call { callee, args } => self.same_as_result(e, callee, args),
            _ => Vec::new(),
        }
    }

    /// Adds what is the same as those places as far as that is known.
    fn with_names(&self, same: Same) -> Same {
        let mut out = same.clone();
        for (steps, place) in same {
            for p in &self.pairs {
                for side in 0..2 {
                    let (own, other) = (&p.sides[side], &p.sides[1 - side]);
                    if other.root.is_empty() || !own.contains(&place) {
                        continue;
                    }
                    let new = (steps.clone(), other.with(place.steps.get(own.steps.len()..).unwrap_or_default()));
                    if !out.contains(&new) {
                        out.push(new);
                    }
                }
            }
        }
        out
    }

    /// Is `place` a variable outside of the functions, which one of them may have used?
    fn is_outer(&self, place: &Place) -> bool {
        is_global(&place.root) || self.constants.contains(&place.root) && !self.locals.contains(&place.root)
    }

    /// Are all items of `e` one object in Python?
    fn repeats(&self, e: &Expr) -> bool {
        let is_new = |e: &Expr, target: &ForTarget| {
            let names: Vec<&String> = match target {
                ForTarget::Name(n, ..) => vec![n],
                ForTarget::Tuple(items) => items.iter().map(|(n, ..)| n).collect(),
            };
            let mut uses = false;
            e.walk(&mut |e| uses |= matches!(&e.kind, ExprKind::Name(n) if names.contains(&n)));
            uses || self.place(e).is_none()
        };
        self.has_mutable_items(e) && match &e.kind {
            ExprKind::Binary { op: BinOp::Mul, left, right } => {
                let (list, count) = if matches!(self.typed.node_types.get(&left.id), Some(Type::Int)) { (right, left) } else { (left, right) };
                let has_objects = match &list.kind {
                    ExprKind::List(items) => items.iter().any(|e| !matches!(e.kind, ExprKind::None) && self.is_mutable(e)),
                    _ => !matches!(self.typed.node_types.get(&list.id), Some(Type::List(t)) if matches!(**t, Type::Optional(_))),
                };
                has_objects && !matches!(count.kind, ExprKind::Int(0 | 1))
            }
            ExprKind::ListComp { elt, target, .. } => self.is_mutable(elt) && !is_new(elt, target),
            ExprKind::DictComp { elt, target, .. } => match &elt.kind {
                ExprKind::Tuple(items) if items.len() == 2 => {
                    // `dict.fromkeys(keys, [0])` makes the list once.
                    let is_once = matches!(target, ForTarget::Name(n, ..) if n.starts_with(CHAIN_NAME));
                    self.is_mutable(&items[1]) && !matches!(items[1].kind, ExprKind::None) && (is_once || !is_new(&items[1], target))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// Has `e` items, or values of a dict, that are copied and can be changed?
    fn has_mutable_items(&self, e: &Expr) -> bool {
        match self.typed.node_types.get(&e.id) {
            Some(Type::Dict(_, t)) => self.is_copied(t),
            Some(t) => t.iter_item_type().is_some_and(|t| self.is_copied(&t)),
            None => false,
        }
    }

    /// What the item `elt` of a comprehension is, without the variables that only exist there.
    fn same_in_loop(&self, elt: &Expr, target: &ForTarget) -> Same {
        let is_own = |name: &String| match target {
            ForTarget::Name(n, ..) => n == name,
            ForTarget::Tuple(items) => items.iter().any(|(n, ..)| n == name),
        };
        self.same(elt).into_iter().filter(|(_, p)| !is_own(&p.root)).collect()
    }

    fn same_items(&self, e: &Expr) -> Same {
        if !self.has_mutable_items(e) && !self.has_items_of_any(e) {
            return Vec::new();
        }
        let step = || vec![Step::Item(None)];
        let is_view = |s: &Vec<Step>| s.first() == Some(&Step::Field(VIEW.to_string()));
        self.same(e).into_iter().filter(|(s, _)| !is_view(s)).map(|(mut s, p)| match s.is_empty() {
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
            CallKind::Builtin(f) if f.starts_with(ANY) => self.same_as_any(e.id, &f[ANY.len()..], args),
            CallKind::Builtin(f) if matches!(f.as_str(), "list" | "tuple" | "sorted" | "dict" | "reversed" | "iter") && !args.is_empty() => {
                let same = self.same_items(&args[0].value);
                let is_dict = matches!(self.typed.node_types.get(&args[0].value.id), Some(Type::Dict(..)));
                match f == "dict" && !is_dict {
                    // Pairs of a key and a value.
                    true => {
                        let values = parts_at(parts_at(same, &Step::Item(None)), &Step::Item(Some("1".to_string())));
                        put_in(Step::Item(None), values)
                    }
                    false => same,
                }
            }
            CallKind::Builtin(f) if f == "filter" && args.len() == 2 => self.same_items(&args[1].value),
            CallKind::Builtin(f) if f == MERGE => args.iter().flat_map(|a| self.same_items(&a.value)).collect(),
            CallKind::Builtin(f) if matches!(f.as_str(), AT_LEAST | EXACTLY | UNPACK) && !args.is_empty() => self.same(&args[0].value),
            CallKind::Builtin(f) if f == "enumerate" && !args.is_empty() => {
                let items = parts_at(self.same_items(&args[0].value), &Step::Item(None));
                put_in(Step::Item(None), put_in(Step::Item(Some("1".to_string())), items))
            }
            CallKind::Builtin(f) if f == "zip" => {
                let items = args.iter().enumerate().flat_map(|(i, a)| {
                    put_in(Step::Item(Some(i.to_string())), parts_at(self.same_items(&a.value), &Step::Item(None)))
                });
                put_in(Step::Item(None), items.collect())
            }
            CallKind::Builtin(f) if matches!(f.as_str(), "min" | "max" | "next") => {
                let given: Vec<&Expr> = args.iter().filter(|a| a.name.is_none()).map(|a| &a.value).collect();
                match given.as_slice() {
                    [items] => parts_at(self.same_items(items), &Step::Item(None)),
                    [items, or] if f == "next" => [parts_at(self.same_items(items), &Step::Item(None)), self.same(or)].concat(),
                    _ => given.into_iter().flat_map(|e| self.same(e)).collect(),
                }
            }
            CallKind::BuiltinMethod { method } => {
                let ExprKind::Attr { value, .. } = &callee.kind else { return Vec::new() };
                match method.as_str() {
                    "copy" | "values" => self.same_items(value),
                    "items" => {
                        let items = parts_at(self.same_items(value), &Step::Item(None));
                        put_in(Step::Item(None), put_in(Step::Item(Some("1".to_string())), items))
                    }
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
                    for (rest, given) in self.same_as_given(info, callee, args, place) {
                        out.push((steps.iter().cloned().chain(rest).collect(), given));
                    }
                }
                for (steps, place) in &summary.yields {
                    for (rest, given) in self.same_as_given(info, callee, args, place) {
                        out.push((std::iter::once(Step::Item(None)).chain(steps.iter().cloned()).chain(rest).collect(), given));
                    }
                }
                out = self.with_names(out);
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

    /// What the function `name` for an `Any` gives.
    fn same_as_any(&self, id: NodeId, name: &str, args: &[CallArg]) -> Same {
        let mut same = match any_op(name, args) {
            Some((name, args)) => self.same_as_any_op(name, &args),
            None => Vec::new(),
        };
        if self.typed.watches_python() && matches!(name, "attr" | "method" | "run" | "index" | "op") {
            same.push((Vec::new(), Place::in_python(id, "got")));
        }
        same
    }

    fn same_as_any_op(&self, name: &str, args: &[&Expr]) -> Same {
        let value = args[0];
        match (name, &args.get(1).map(|a| &a.kind)) {
            ("index", _) => parts_at(self.same(value), &item(args[1])),
            ("items" | "slice", _) => self.same_items(value),
            ("add" | "mul", _) => args.iter().flat_map(|a| self.same_items(a)).collect(),
            ("iadd" | "wrap", _) => self.same(value),
            ("call", Some(ExprKind::Str(method))) => match method.as_str() {
                "get" | "pop" | "setdefault" => parts_at(self.same(value), &Step::Item(None)),
                "copy" | "values" => self.same_items(value),
                "items" => {
                    let items = parts_at(self.same_items(value), &Step::Item(None));
                    put_in(Step::Item(None), put_in(Step::Item(Some("1".to_string())), items))
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Looks at what the function `name` for an `Any` changes.
    fn call_any(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) {
        if let Some((name, args)) = any_op(name, args) {
            self.call_any_op(name, &args, span);
        }
        if !self.typed.watches_python() || !matches!(name, "run" | "method" | "setattr" | "set" | "del" | "op") {
            return;
        }
        let is_op = name == "op" && !matches!(&args[0].value.kind, ExprKind::Str(s) if changes_in_place(s));
        if !is_op {
            self.run_python(span, &[id]);
        }
        // The function or object itself isn't copied.
        let first = if name == "method" || name == "setattr" { 2 } else { 1 };
        for a in args.iter().skip(first) {
            let same = self.same(&a.value);
            if same.iter().any(|(steps, p)| steps.is_empty() && p.is_got()) {
                continue;
            }
            for (_, place) in same {
                if !place.is_in_python() {
                    self.add(&place, &vec![(Vec::new(), Place::in_python(id, "given"))]);
                }
            }
        }
    }

    fn call_any_op(&mut self, name: &str, args: &[&Expr], span: Span) {
        let value = args[0];
        let stored: Vec<&Expr> = match (name, args.get(1).map(|a| &a.kind)) {
            ("set", _) => vec![args[2]],
            ("del" | "iadd", _) => Vec::new(),
            ("call", Some(ExprKind::Str(method))) => match (method.as_str(), args.get(2).map(|a| &a.kind)) {
                ("get" | "keys" | "values" | "items" | "copy" | "index" | "count", _) => return,
                (_, Some(ExprKind::Tuple(values) | ExprKind::List(values))) => values.iter().collect(),
                _ => Vec::new(),
            },
            _ => return,
        };
        match self.place(value) {
            Some(place) => {
                self.change(&place, span);
                for v in stored {
                    let same = put_in(Step::Item(None), self.same(v));
                    self.add(&place, &same);
                }
            }
            None => self.change_value(value, span),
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

    /// Is the parameter `name` an `Any` that is made from a list or the like here?
    fn gets_any_copy(&self, key: &str, info: &CallInfo, args: &[CallArg], name: &str) -> bool {
        if !self.typed.has_any_type {
            return false;
        }
        let Some(sig) = self.typed.func_sigs.get(key) else { return false };
        let Some(i) = sig.params.iter().position(|p| p.name == name) else { return false };
        let arg = info.arg_map.get(i).copied().flatten().and_then(|i| args.get(i));
        let Some(got) = arg.and_then(|a| self.typed.node_types.get(&a.value.id)) else { return false };
        let is_any = |t: &Type| t.replaced(&|t| (*t == Type::Any).then_some(Type::Unknown)) != *t;
        is_any(&sig.params[i].ty) && *got != sig.params[i].ty && self.is_copied(got)
    }

    fn is_any_param(&self, key: &str, name: &str) -> bool {
        let sig = self.typed.func_sigs.get(key);
        sig.is_some_and(|s| s.params.iter().any(|p| p.name == name.trim_end_matches(AT_START) && p.ty == Type::Any))
    }

    /// The places that a call gives as the parameter `name`.
    fn given(&self, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        self.given_to(&info.kind.function_key().unwrap_or_default(), info, callee, args, name)
    }

    /// The same, for the function `key`.
    fn given_to(&self, key: &str, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        self.same_as_param(key, info, callee, args, name).into_iter().filter(|(s, _)| s.is_empty()).map(|(_, p)| p).collect()
    }

    /// The places that get the changes of the parameter `name` of the function `key`: the argument
    /// itself, but not other names for the same object.
    fn lent_to(&self, key: &str, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Vec<Place> {
        let all = self.given_to(key, info, callee, args, name);
        let arg = match (name, &callee.kind) {
            ("self", ExprKind::Attr { value, .. }) => Some(value.as_ref()),
            _ => {
                let i = self.typed.func_sigs.get(key).and_then(|s| s.params.iter().position(|p| p.name == name));
                i.and_then(|i| *info.arg_map.get(i)?).and_then(|i| args.get(i)).map(|a| &a.value)
            }
        };
        let own = arg.filter(|e| !self.is_any(e)).and_then(|e| self.place(e));
        match own.filter(|p| all.contains(p)) {
            Some(place) => vec![place],
            None => all,
        }
    }

    /// What `place` of the called function is here. For `f([a])`, a part of the parameter is `a`.
    fn same_as_given(&self, info: &CallInfo, callee: &Expr, args: &[CallArg], place: &Place) -> Same {
        let same = self.same_as_param(&info.kind.function_key().unwrap_or_default(), info, callee, args, &place.root);
        place.steps.iter().fold(same, parts_at)
    }

    fn same_as_param(&self, key: &str, info: &CallInfo, callee: &Expr, args: &[CallArg], name: &str) -> Same {
        let name = name.trim_end_matches(AT_START);
        let is_param = || self.typed.func_sigs.get(key).is_some_and(|s| s.params.iter().any(|p| p.name == name));
        if name.starts_with('<') || is_global(name) || name != "self" && self.constants.contains(name) && !is_param() {
            // A variable of this function hides it.
            let is_hidden = !name.starts_with('<') && !is_global(name) && self.locals.contains(name);
            return if is_hidden { Vec::new() } else { vec![(Vec::new(), Place::new(name, Vec::new()))] };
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
        value.map(|v| self.same(v)).unwrap_or_default()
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
        // This can show what is in Python.
        if self.typed.watches_python() && self.is_any(e) {
            let is_missed = |p: &Pair| p.changed.as_ref().is_some_and(|c| p.sides[1 - c.side].is_in_python());
            let missed: Vec<Change> = self.pairs.iter().filter(|p| is_missed(p)).filter_map(|p| p.changed.clone()).collect();
            missed.iter().for_each(|c| self.report(c));
        }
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
        let changed_values = changed_places(e, self.typed);
        let changed: Vec<(NodeId, Option<Place>)> = changed_values.iter().map(|p| (p.id, self.place(p))).collect();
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
        } else if let Some(p) = self.place(callee).filter(|_| matches!(kind, Some(CallKind::CallableValue))) {
            self.read(&p, None);
        }
        for place in changed.into_iter().filter_map(|(_, p)| p) {
            self.change(&place, e.span);
        }
        for value in changed_values {
            self.check_index(value, e.span);
            let is_receiver = matches!(&callee.kind, ExprKind::Attr { value: v, .. } if v.id == value.id);
            if is_receiver && !self.typed.is_handle_expr(value) && !self.found.iter().any(|o| o.span == e.span) {
                if let Some(old) = args.iter().find_map(|a| self.replaced_by(value, &a.value)) {
                    let msg = format!("this argument can replace `{}`, and Python would change the old value", old.show());
                    self.found.push(Diagnostic::new(msg, e.span).with_help("store the argument in a variable before this line"));
                }
            }
            if self.place(value).is_none() {
                self.change_value(value, e.span);
            }
        }
        let Some(info) = info else { return };
        if let CallKind::Builtin(f) = &info.kind {
            if let Some(name) = f.strip_prefix(ANY) {
                self.call_any(e.id, name, args, e.span);
            }
        }
        if let (CallKind::Builtin(f), [item]) = (&info.kind, args) {
            if f == YIELD {
                for found in self.same(&item.value) {
                    if (self.is_param(&found.1.root) || self.is_outer(&found.1)) && !self.current.yields.contains(&found) {
                        self.current.yields.push(found);
                    }
                }
            }
        }
        self.check_key(e, &info.kind, args);
        let called = self.called(&info.kind);
        let may_raise = called.iter().any(|(_, s)| s.may_raise);
        if may_raise {
            self.raise();
        }
        let ops: Vec<NodeId> = called.iter().flat_map(|(_, s)| s.python_ops.clone()).collect();
        if !ops.is_empty() {
            self.run_python(e.span, &ops);
        }
        let reads = called.iter().flat_map(|(_, s)| s.outer_reads.iter().cloned());
        // A variable of this function can have the same name.
        let reads: Vec<Place> = reads.filter(|p| is_global(&p.root) || !self.locals.contains(&p.root)).collect();
        reads.iter().for_each(|p| self.read(p, None));
        for (key, summary) in &called {
            self.check_late(key, summary, e, &info, callee, args);
            for place in &summary.changes {
                let is_copy = self.gets_any_copy(key, &info, args, &place.root);
                for given in self.lent_to(key, &info, callee, args, &place.root) {
                    let given = given.with(&place.steps);
                    if given.is_got() && self.is_any_param(key, &place.root) {
                        // Then it was changed in Python.
                    } else if !is_copy {
                        self.change_known(&given, e.span);
                    } else if self.pairs.len() < MAX_PAIRS {
                        let change = Change { side: 0, span: e.span, from: format!("{}passed here", NO_NAME), to: given.show(), ops: Vec::new() };
                        self.pairs.push(Pair { sides: [Place::new("", Vec::new()), given], changed: Some(change) });
                    }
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
        if self.typed.watches_python() {
            // A new object isn't one of the cases below.
            for (key, summary) in &called {
                for sides in &summary.pairs {
                    let Some(i) = (0..2).find(|i| sides[*i].is_in_python()) else { continue };
                    for place in self.given_to(key, &info, callee, args, &sides[1 - i].root) {
                        self.add(&place.with(&sides[1 - i].steps), &vec![(Vec::new(), sides[i].clone())]);
                    }
                }
            }
        }
        for (key, summary) in called {
            let changes = summary.changes.iter().flat_map(|c| self.lent_to(&key, &info, callee, args, &c.root).into_iter().map(|g| g.with(&c.steps)));
            let changes: Vec<Place> = changes.collect();
            self.add_lost(&key, (summary.lost, false), &info, callee, args, &changes);
            self.add_lost(&key, (summary.lost_if_raised, true), &info, callee, args, &changes);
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
                            let change = Change { side: 1, span: e.span, from: from.show(), to: target.show(), ops: Vec::new() };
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
                let change = Change { side: 0, span: e.span, from, to, ops: Vec::new() };
                self.pairs.push(Pair { sides: [Place::new("", Vec::new()), place], changed: Some(change) });
            }
        }
    }

    /// Remembers which arguments miss a change after a call of the function `key`.
    fn add_lost(
        &mut self,
        key: &str,
        (lost, if_raised): (Vec<(Place, Change)>, bool),
        info: &CallInfo,
        callee: &Expr,
        args: &[CallArg],
        changes: &[Place],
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
                    // Not the one that was changed itself.
                    let has_change = |n: &Place| changes.iter().any(|c| n.contains(c) || c.contains(n));
                    places.extend(new.filter(|n| !places.contains(n) && !has_change(n)));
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
        let same = self.same_loop_items(iter);
        let names: Vec<&String> = match target {
            ForTarget::Name(n, ..) => vec![n],
            ForTarget::Tuple(items) => items.iter().map(|(n, ..)| n).collect(),
        };
        for n in &names {
            self.set(&Place::new(n, Vec::new()), iter.span);
        }
        match target {
            ForTarget::Name(n, ..) => self.add(&Place::new(n, Vec::new()), &same),
            ForTarget::Tuple(items) => {
                for (i, (n, id, _)) in items.iter().enumerate() {
                    if self.typed.node_types.get(id).is_none_or(|t| self.is_copied(t)) {
                        let part = parts_at(same.clone(), &Step::Item(Some(i.to_string())));
                        self.add(&Place::new(n, Vec::new()), &part);
                    }
                }
            }
        }
    }

    fn same_loop_items(&self, iter: &Expr) -> Same {
        // `for i, x in enumerate(xs)` and `for k, x in d.items()`
        let second = |same: Same| put_in(Step::Item(Some("1".to_string())), same);
        let source = match &iter.kind {
            ExprKind::Call { callee, args } => match (self.typed.call_info.get(&iter.id).map(|i| &i.kind), &callee.kind) {
                (Some(CallKind::Builtin(f)), _) if matches!(f.as_str(), "enumerate" | "reversed" | "sorted" | "list") => {
                    let same = args.first().map(|a| self.same_loop_items(&a.value)).unwrap_or_default();
                    return if f == "enumerate" { second(same) } else { same };
                }
                (Some(CallKind::BuiltinMethod { method }), ExprKind::Attr { value, .. }) if method == "items" => {
                    return second(self.same_loop_items(value));
                }
                (Some(CallKind::BuiltinMethod { method }), ExprKind::Attr { value, .. }) if method == "values" => value,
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
            // In `a, b = swap(a, b)`, all of them have new values.
            let places: Vec<Place> = items.iter().filter_map(|t| self.place(t)).collect();
            same.retain(|(_, from)| !places.iter().any(|p| p.contains(from)));
            for (i, t) in items.iter().enumerate() {
                let index = i.to_string();
                let part = if self.is_tracked(t) { parts_at(same.clone(), &Step::Item(Some(index))) } else { Vec::new() };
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
        self.add_repeated(&place, &same);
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
                self.change_target(target, s.span);
                self.assign(target, value);
                if let Some(place) = self.place(target).filter(|_| self.repeats(value)) {
                    self.repeated.push(place);
                }
                self.add_new_object(target, value);
            }
            StmtKind::AugAssign { target, op, value } => {
                self.expr(value);
                self.check_index(target, s.span);
                self.indexes(target);
                if can_divide_by_zero(matches!(op, AugOp::Div | AugOp::FloorDiv | AugOp::Mod), value) {
                    self.raise();
                }
                let in_place = self.typed.node_types.get(&target.id).is_some_and(|t| t.changes_in_place(*op));
                let Some(place) = self.place(target) else {
                    match in_place {
                        true => self.change_value(target, s.span),
                        false => self.change_target(target, s.span),
                    }
                    return;
                };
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
                        if (self.is_param(&found.1.root) || self.is_outer(&found.1) || found.1.is_in_python()) && !self.current.returns.contains(&found) {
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
                    self.change_target(t, t.span);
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

/// The function for an `Any` that does the same as `name` does for one that isn't a Python object.
fn any_op<'e>(name: &'e str, args: &'e [CallArg]) -> Option<(&'e str, Vec<&'e Expr>)> {
    let all: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
    let text = |i: usize| match all.get(i).map(|e| &e.kind) {
        Some(ExprKind::Str(s)) => s.as_str(),
        _ => "",
    };
    Some(match name {
        "method" => {
            let method = text(1);
            // `get()` is a method of another class.
            let is_known = method == "get" && matches!(all.get(2).map(|e| &e.kind), Some(ExprKind::List(xs)) if !xs.is_empty())
                || matches!(method, "keys" | "values" | "items" | "copy" | "index" | "count");
            let changes = [LIST_MUTATING_METHODS, DICT_MUTATING_METHODS, SET_MUTATING_METHODS].iter().any(|m| m.contains(&method));
            if !is_known && !changes {
                return None;
            }
            ("call", all)
        }
        "op" => match text(0) {
            "+" => ("add", all[1..].to_vec()),
            "*" => ("mul", all[1..].to_vec()),
            sign if changes_in_place(sign) => ("iadd", all[1..].to_vec()),
            _ => return None,
        },
        "attr" | "run" | "setattr" => return None,
        _ => (name, all),
    })
}

/// Is `sign` one like `+=`?
fn changes_in_place(sign: &str) -> bool {
    sign.ends_with('=') && !matches!(sign, "==" | "!=" | "<=" | ">=")
}

fn is_tuple_list(value: &Expr, name: &str, typed: &Typed) -> bool {
    name == crate::check::TUPLE_ITEMS && matches!(typed.node_types.get(&value.id), Some(Type::Items(_)))
}

pub fn place_of(e: &Expr, typed: &Typed) -> Option<Place> {
    match &e.kind {
        ExprKind::Name(n) => Some(Place::new(n, Vec::new())),
        // The list inside of a tuple of any length stands for the tuple.
        ExprKind::Attr { value, name } if is_tuple_list(value, name, typed) => place_of(value, typed),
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

/// What a value is the same as if `same` holds for its part `step`.
fn put_in(step: Step, same: Same) -> Same {
    same.into_iter().map(|(steps, p)| (std::iter::once(step.clone()).chain(steps).collect(), p)).collect()
}

/// What the part `at` of a value is the same as.
fn parts_at(same: Same, at: &Step) -> Same {
    let part = |(steps, place): (Vec<Step>, Place)| match steps.split_first() {
        None => Some((Vec::new(), place.with(std::slice::from_ref(at)))),
        Some((Step::More, _)) => Some((steps, place)),
        Some((first, rest)) => {
            let is_same = match (first, at) {
                (Step::Item(Some(a)), Step::Item(Some(b))) => a == b,
                (Step::Item(_), Step::Item(_)) => true,
                _ => first == at,
            };
            is_same.then(|| (rest.to_vec(), place))
        }
    };
    same.into_iter().filter_map(part).collect()
}

/// How messages call a value that has no name.
fn value_name(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } | ExprKind::Slice { value, .. } => value_name(value),
        ExprKind::Call { callee, args } => match &callee.kind {
            ExprKind::Name(name) if name.starts_with(ANY) && !args.is_empty() => match &name[ANY.len()..] {
                "index" | "slice" => format!("{}that `[...]` gives", NO_NAME),
                _ => format!("{}of this call", NO_NAME),
            },
            ExprKind::Attr { name, .. } if name == "__getitem__" => format!("{}that `[...]` gives", NO_NAME),
            ExprKind::Attr { name, .. } | ExprKind::Name(name) => {
                format!("{}that `{}` gives", NO_NAME, name.rsplit("__").next().filter(|n| !n.is_empty()).unwrap_or(name))
            }
            _ => format!("{}of this call", NO_NAME),
        },
        _ => format!("{}here", NO_NAME),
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
