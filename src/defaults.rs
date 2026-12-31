//! Default values are worked out once, when the program gets to the `def`, as in Python.
//!
//! `def f(x: int = tick())` becomes a variable with the value of `tick()` right before `f`, and a
//! default that reads it. A list, dict, set or object as a default gets one too: every call without
//! that argument uses the same one.

use std::collections::HashMap;

use crate::ast::*;
use crate::check::changes::Changes;
use crate::constants::Values;
use crate::decorators::{is_made_init, make_init, Maker};
use crate::diagnostics::Diagnostic;
use crate::scope::GLOBAL;

/// In the names of the variables made here, after the mark of global variables.
const MARK: &str = "__rat_default";

/// Is `name` a variable with the default value of a parameter or field?
pub fn is_default(name: &str) -> bool {
    name.strip_prefix(GLOBAL).is_some_and(|n| n.starts_with(MARK))
}

/// The parameter or field whose default value `name` has.
pub fn param_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(GLOBAL)?.strip_prefix(MARK)?;
    rest.trim_start_matches(|c: char| c.is_ascii_digit()).strip_prefix('_')
}

/// The variable with the default value that `e` reads.
pub fn default_read(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) if is_default(n) => Some(n),
        _ => None,
    }
}

/// Turns the names made here into something that can be shown.
pub fn original_names(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(MARK) {
        out.push_str(&rest[..i]);
        out.push_str("default of ");
        rest = rest[i + MARK.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
        rest = rest.strip_prefix('_').unwrap_or(rest);
    }
    out.push_str(rest);
    out
}

struct Hoister {
    values: Values,
    next_id: u32,
    count: usize,
    /// The assignments to put before the function or class.
    before: Vec<TopItem>,
    diags: Vec<Diagnostic>,
}

pub fn hoist(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let values = Values::with_constants(program);
    let changes = Changes::find(program);
    let mut h = Hoister { values, next_id: program.next_id, count: 0, before: Vec::new(), diags: Vec::new() };
    let mut data = HashMap::new();
    let mut items = Vec::with_capacity(program.items.len());
    for mut item in std::mem::take(&mut program.items) {
        match &mut item {
            TopItem::Func(f) => h.function(f, &[], &[], &changes),
            TopItem::Class(c) => {
                for f in c.fields.iter_mut().filter(|f| !f.is_made_each) {
                    let FieldDef { name, ann, default: Some(d), .. } = f else { continue };
                    if !h.values.is_simple(d) && !names_type(ann, &c.type_params) {
                        h.move_out(name, Some(ann.clone()), d);
                    }
                }
                let made = h.dataclass(c, &mut data);
                for m in &mut c.methods {
                    let is_init = m.name == "__init__";
                    let made = if is_init { &made[..] } else { &[] };
                    h.function(m, &c.type_params, made, &changes);
                }
            }
            TopItem::Enum(e) => e.methods.iter_mut().for_each(|m| h.function(m, &e.type_params, &[], &changes)),
            _ => {}
        }
        items.append(&mut h.before);
        items.push(item);
    }
    program.items = items;
    program.next_id = h.next_id;
    if h.diags.is_empty() {
        Ok(())
    } else {
        Err(h.diags)
    }
}

/// Does `ann` name one of the type parameters?
fn names_type(ann: &TypeAnn, params: &[TypeParam]) -> bool {
    let text = format!("{:?}", ann);
    params.iter().any(|p| text.contains(&format!("{:?}", p.name)))
}

/// What a subclass of a dataclass needs to know about it.
#[derive(Clone, Default)]
struct DataClass {
    /// Also those of its bases, in the order of the parameters.
    fields: Vec<FieldDef>,
    has_post_init: bool,
}

impl Hoister {
    /// The `__init__` that `@dataclass` makes also sets the fields of the bases, and has the same
    /// default values as the fields. Gives the parameters that get a new value for every object.
    fn dataclass(&mut self, c: &mut ClassDef, known: &mut HashMap<String, DataClass>) -> Vec<String> {
        let mut data = c.base.as_ref().and_then(|(base, _)| known.get(base)).cloned().unwrap_or_default();
        data.has_post_init |= c.methods.iter().any(|m| m.name == "__post_init__");
        if c.is_dataclass {
            for f in &c.fields {
                match data.fields.iter_mut().find(|o| o.name == f.name) {
                    Some(old) => *old = f.clone(),
                    None => data.fields.push(f.clone()),
                }
            }
            let own = c.methods.iter().position(|m| m.name == "__init__");
            let is_made = own.is_none_or(|i| is_made_init(&c.methods[i]));
            if data.has_post_init && is_made && c.exc_base.is_none() {
                own.map(|i| c.methods.remove(i));
                make_init(c, &data.fields, &mut Maker { next_id: &mut self.next_id, span: c.span });
            }
        }
        known.insert(c.name.clone(), data.clone());
        data.fields.into_iter().filter(|f| c.is_dataclass && f.is_made_each).map(|f| f.name).collect()
    }

    /// `made`: parameters whose value is a new one for every object, from `field(default_factory=...)`.
    fn function(&mut self, f: &mut FnDef, type_params: &[TypeParam], made: &[String], changes: &Changes) {
        if crate::modules::is_bundled_name(&f.name) || f.params.iter().all(|p| p.default.is_none()) {
            return;
        }
        let is_inner = crate::nest::is_inner(&f.name);
        let changed = changes.changed_roots(&f.body);
        for p in &mut f.params {
            let Some(d) = &mut p.default else { continue };
            if default_read(d).is_some() {
                continue;
            }
            let is_simple = self.values.is_simple(d);
            if is_simple && !can_change(d, &self.values) || made.contains(&p.name) {
                continue;
            }
            let all = [type_params, &f.type_params, &f.outer_type_params];
            let is_generic = p.ann.as_ref().is_some_and(|a| all.iter().any(|ps| names_type(a, ps)));
            if !is_inner && !is_generic {
                self.move_out(&p.name, p.ann.clone(), d);
            } else if !is_simple {
                let msg = "the default value can only be a constant here";
                self.diags.push(Diagnostic::new(msg, d.span).with_help("use `None` as the default, and set the value in the function"));
            } else if changed.contains(p.name.as_str()) {
                let msg = format!("this function changes the default value of `{}`, which all its calls share in Python", p.name);
                self.diags.push(Diagnostic::new(msg, d.span).with_help("use `None` as the default, and make a new value in the function"));
            }
        }
    }

    fn fresh_id(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id - 1)
    }

    fn move_out(&mut self, param: &str, ann: Option<TypeAnn>, default: &mut Expr) {
        let span = default.span;
        let name = format!("{}{}{}_{}", GLOBAL, MARK, self.count, param);
        self.count += 1;
        let read = Expr { id: self.fresh_id(), kind: ExprKind::Name(name.clone()), span };
        let value = std::mem::replace(default, read);
        let target = Expr { id: self.fresh_id(), kind: ExprKind::Name(name), span };
        let kind = StmtKind::Assign { target, ann, value };
        let id = self.fresh_id();
        self.before.push(TopItem::Stmt(Stmt { id, kind, span }));
    }
}

/// Can a function change the value of `e`, so that it matters if there is one or many?
fn can_change(e: &Expr, values: &Values) -> bool {
    match &e.kind {
        ExprKind::List(_) | ExprKind::Dict(_) | ExprKind::Set(_) => true,
        ExprKind::ListComp { .. } | ExprKind::SetComp { .. } | ExprKind::DictComp { .. } => true,
        ExprKind::Call { callee, .. } => match &callee.kind {
            ExprKind::Name(n) => matches!(n.as_str(), "list" | "dict" | "set" | "hashdict" | "sorted") || values.is_class(n),
            _ => false,
        },
        ExprKind::Tuple(items) => items.iter().any(|e| can_change(e, values)),
        _ => false,
    }
}
