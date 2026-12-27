//! Finds the loops over a dict or set that may add or remove items of it. As in Python, that is
//! an error, which the loop notices when it goes on to the next item.

use crate::ast::*;
use crate::check::CallKind;
use crate::codegen::{Codegen, FnCtx};
use crate::constants::assigned_names;
use crate::scope::is_global;
use crate::types::Type;

/// Methods of dicts and sets that leave them as they are.
const READING_METHODS: &[&str] = &[
    "get", "keys", "values", "items", "copy", "union", "intersection", "difference", "symmetric_difference", "issubset",
    "issuperset", "isdisjoint",
];

/// A variable, a field, or an item with a simple index: `x`, `self.items` or `graph[node]`.
fn path_of(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { value, name } => Some(format!("{}.{}", path_of(value)?, name)),
        ExprKind::Index { value, index } => match &index.kind {
            ExprKind::Name(n) => Some(format!("{}[{}]", path_of(value)?, n)),
            ExprKind::Int(n) => Some(format!("{}[{}]", path_of(value)?, n)),
            ExprKind::Str(s) => Some(format!("{}[{:?}]", path_of(value)?, s)),
            _ => None,
        },
        _ => None,
    }
}

/// What the body of a loop may do with the dict or set at `path`.
#[derive(Default)]
struct Changes {
    /// It changes that dict or set by its name.
    direct: bool,
    /// It changes something that contains it, or calls a function that may do so.
    outer: bool,
    /// The path may lead to another object afterwards.
    is_other: bool,
    calls_function: bool,
}

impl Changes {
    fn at(&mut self, e: &Expr, path: &str) {
        let Some(p) = path_of(e) else { return };
        self.direct |= p == path;
        self.outer |= path.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with(['.', '[']));
    }

    fn assigned(&mut self, target: &Expr, path: &str) {
        match &target.kind {
            ExprKind::Tuple(all) | ExprKind::List(all) => all.iter().for_each(|t| self.assigned(t, path)),
            ExprKind::Attr { .. } | ExprKind::Index { .. } => {
                let is_part = |p: &str| path == p || path.strip_prefix(p).is_some_and(|rest| rest.starts_with(['.', '[']));
                self.is_other |= path_of(target).is_some_and(|p| is_part(&p));
                if let ExprKind::Index { value, .. } = &target.kind {
                    self.at(value, path);
                }
            }
            _ => {}
        }
    }
}

impl Codegen<'_> {
    /// The dict or set that `for ... in iter` goes over, if `body` may add or remove items.
    pub fn resized_in_loop<'e>(&self, iter: &'e Expr, body: &[Stmt]) -> Option<&'e Expr> {
        let source = self.loop_source(iter)?;
        let path = path_of(source)?;
        let (mut first, mut indexes, mut is_narrowed) = (source, Vec::new(), false);
        loop {
            is_narrowed |= self.typed.narrowed.contains(&first.id) || self.typed.is_specific(&first.id);
            first = match &first.kind {
                ExprKind::Attr { value, .. } => value,
                ExprKind::Index { value, index } => {
                    indexes.push(&index.kind);
                    value
                }
                _ => break,
            };
        }
        let ExprKind::Name(root) = &first.kind else { return None };

        let mut found = Changes::default();
        for s in body {
            assigned_names(s, &mut |n| {
                found.is_other |= n == root || indexes.iter().any(|i| matches!(i, ExprKind::Name(x) if x == n));
            });
            self.changes_of(s, &path, &mut found);
        }
        walk_stmts(body, &mut |e| self.changes_in_call(e, &path, &mut found));
        let by_function = is_global(root) && found.calls_function;
        // A dict knows whether it is still the same one, but a set doesn't.
        let is_known = matches!(self.node_type(source), Type::Dict(..)) && indexes.is_empty() && !is_narrowed;
        let may_resize = match is_known {
            true => found.direct || found.outer || by_function,
            false => found.direct && !found.outer && !found.is_other && !by_function,
        };
        may_resize.then_some(source)
    }

    /// The dict or set behind `d`, `d.items()` or `enumerate(d)`.
    fn loop_source<'e>(&self, iter: &'e Expr) -> Option<&'e Expr> {
        if let ExprKind::Call { callee, args } = &iter.kind {
            return match (&callee.kind, self.typed.call_info.get(&iter.id).map(|c| &c.kind)?) {
                (ExprKind::Attr { value, .. }, CallKind::BuiltinMethod { method })
                    if matches!(method.as_str(), "keys" | "values" | "items")
                        && matches!(self.node_type(value), Type::Dict(..)) =>
                {
                    Some(value)
                }
                (_, CallKind::Builtin(f)) if f == "enumerate" => self.loop_source(&args.first()?.value),
                _ => None,
            };
        }
        matches!(self.node_type(iter), Type::Dict(..) | Type::Set(_)).then_some(iter)
    }

    fn changes_of(&self, s: &Stmt, path: &str, found: &mut Changes) {
        match &s.kind {
            StmtKind::Assign { target, .. } => found.assigned(target, path),
            StmtKind::AugAssign { target, .. } => found.at(target, path),
            StmtKind::Delete(targets) => {
                for t in targets {
                    if let ExprKind::Index { value, .. } = &t.kind {
                        found.at(value, path);
                    }
                }
            }
            _ => {}
        }
        s.blocks().into_iter().flatten().for_each(|s| self.changes_of(s, path, found));
    }

    fn changes_in_call(&self, e: &Expr, path: &str, found: &mut Changes) {
        let ExprKind::Call { callee, args } = &e.kind else { return };
        let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
        if let (ExprKind::Attr { value, .. }, Some(CallKind::BuiltinMethod { method })) = (&callee.kind, kind) {
            if !READING_METHODS.contains(&method.as_str()) {
                found.at(value, path);
            }
            return;
        }
        if matches!(kind, Some(CallKind::Builtin(_) | CallKind::MathFn(_) | CallKind::OsFn(_) | CallKind::SysFn(_))) {
            return;
        }
        found.calls_function = true;
        if let ExprKind::Attr { value, .. } = &callee.kind {
            found.at(value, path);
        }
        args.iter().for_each(|a| found.at(&a.value, path));
    }

    /// The start of a loop that notices when the dict or set `source` gets more or fewer items.
    /// `items` is what it goes over, and `line` sets the line for the error.
    pub fn emit_watched_loop(&mut self, source: &Expr, items: &str, item: &str, line: &str, ctx: &FnCtx) {
        let (watch, rest) = (self.fresh_tmp(), self.fresh_tmp());
        let place = self.emit_place(source, ctx);
        self.line(&format!("let {} = ({}).rat_watch();", watch, place));
        self.line(&format!("let mut {} = ({}).into_iter();", rest, items));
        self.line("loop {");
        self.indent += 1;
        self.line(&format!("let {} = {}.next();", item, rest));
        let raise = self.raise_new("RuntimeError", "__rat_wrong.to_string()");
        self.line(&format!(
            "if let Some(__rat_wrong) = ({}).rat_changed(&{}, {}.is_none()) {{ {} {}; }}",
            place, watch, item, line, raise
        ));
        self.line(&format!("let Some({}) = {} else {{ break; }};", item, item));
    }
}
