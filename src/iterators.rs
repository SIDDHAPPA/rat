//! Gives each class with a `__next__` a hidden method that returns the rest of its items as a
//! list, for `list(it)`, `sum(it)` and so on.

use crate::ast::*;
use crate::diagnostics::Span;
use crate::parser::{COLUMNS, STAR};

pub const REST_ITEMS: &str = "__rat_rest_items";

struct Maker {
    next_id: u32,
    span: Span,
}

impl Maker {
    fn id(&mut self) -> NodeId {
        self.next_id += 1;
        NodeId(self.next_id - 1)
    }

    fn expr(&mut self, kind: ExprKind) -> Expr {
        Expr { id: self.id(), kind, span: self.span }
    }

    fn stmt(&mut self, kind: StmtKind) -> Stmt {
        Stmt { id: self.id(), kind, span: self.span }
    }

    fn name(&mut self, name: &str) -> Expr {
        self.expr(ExprKind::Name(name.to_string()))
    }

    fn call(&mut self, object: &str, method: &str, args: Vec<Expr>) -> Expr {
        let value = Box::new(self.name(object));
        let callee = Box::new(self.expr(ExprKind::Attr { value, name: method.to_string() }));
        let span = self.span;
        let args = args.into_iter().map(|value| CallArg { name: None, value, span }).collect();
        self.expr(ExprKind::Call { callee, args })
    }
}

pub fn add_rest(program: &mut Program) {
    let mut next_id = program.next_id;
    for item in &mut program.items {
        let TopItem::Class(c) = item else { continue };
        let Some(next) = c.methods.iter().find(|m| m.name == "__next__" && !m.is_async) else { continue };
        let mut m = Maker { next_id, span: next.name_span };
        let rest = rest_method(&mut m, next);
        next_id = m.next_id;
        c.methods.push(rest);
    }
    program.next_id = next_id;
}

/// ```python
/// def __rat_rest_items(self):
///     items = []
///     while True:
///         try:
///             items.append(self.__next__())
///         except StopIteration:
///             return items
/// ```
fn rest_method(m: &mut Maker, next: &FnDef) -> FnDef {
    let items = "__rat_items";
    let empty = m.expr(ExprKind::List(Vec::new()));
    let target = m.name(items);
    let start = m.stmt(StmtKind::Assign { target, ann: None, value: empty });
    let item = m.call("self", "__next__", Vec::new());
    let add = m.call(items, "append", vec![item]);
    let add = m.stmt(StmtKind::Expr(add));
    let result = m.name(items);
    let result = m.stmt(StmtKind::Return(Some(result)));
    let step = m.stmt(until_stop(vec![add], vec![result], m.span));
    let yes = m.expr(ExprKind::Bool(true));
    let all = m.stmt(StmtKind::While { cond: yes, body: vec![step] });
    let ret_ann = next.ret_ann.clone().map(|t| TypeAnn {
        span: t.span,
        kind: TypeAnnKind::Generic("list".to_string(), vec![t]),
    });
    let params = next.params.iter().map(|p| Param { id: m.id(), ..p.clone() }).collect();
    FnDef { id: m.id(), name: REST_ITEMS.to_string(), params, ret_ann, body: vec![start, all], ..next.clone() }
}

/// `try: body`, `except StopIteration: stop`
pub fn until_stop(body: Vec<Stmt>, stop: Vec<Stmt>, span: Span) -> StmtKind {
    let types = vec![("StopIteration".to_string(), span)];
    let handler = ExceptHandler { types, name: None, body: stop, span };
    StmtKind::Try { body, handlers: vec![handler], else_body: None, finally_body: None }
}

/// Can an argument for this parameter be anything that can be looped over?
pub fn takes_items(ann: &TypeAnn) -> bool {
    matches!(&ann.kind, TypeAnnKind::Generic(n, _) if matches!(n.as_str(), "Iterable" | "Sequence" | "Collection" | "Iterator"))
}

/// Makes an `Iterable` parameter an `Iterator` if the function goes over it only once, and a list
/// otherwise. In `def __eq__(self, other: object)`, `other` gets the type of the class.
pub fn choose_types(program: &mut Program) {
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => choose(f),
            TopItem::Class(c) => {
                for f in &mut c.methods {
                    choose(f);
                    if c.type_params.is_empty() && matches!(f.name.as_str(), "__eq__" | "__ne__" | "__lt__" | "__le__" | "__gt__" | "__ge__") {
                        compare_own(f, crate::bases::original(&c.name));
                    }
                }
            }
            TopItem::Enum(e) => e.methods.iter_mut().for_each(choose),
            _ => {}
        }
    }
}

fn choose(f: &mut FnDef) {
    if let (true, Some(TypeAnn { kind: TypeAnnKind::Generic(n, _), .. })) = (f.is_generator, &mut f.ret_ann) {
        if n == "Iterable" {
            *n = "Iterator".to_string();
        }
    }
    for p in &mut f.params {
        let Some(TypeAnn { kind: TypeAnnKind::Generic(n, _), .. }) = &mut p.ann else { continue };
        if n == "Iterable" && is_used_once(&f.body, &p.name) {
            *n = "Iterator".to_string();
        }
    }
}

/// Does a function with this body go over the items of `name` once, and use it for nothing else?
fn is_used_once(body: &[Stmt], name: &str) -> bool {
    fn count(stmts: &[Stmt], name: &str) -> usize {
        let mut n = 0;
        walk_stmts(stmts, &mut |e| n += usize::from(matches!(&e.kind, ExprKind::Name(x) if x == name)));
        n
    }
    fn goes_over(e: &Expr, name: &str) -> bool {
        let is_it = |e: &Expr| matches!(&e.kind, ExprKind::Name(x) if x == name);
        match &e.kind {
            ExprKind::ListComp { iter, .. } | ExprKind::SetComp { iter, .. } | ExprKind::DictComp { iter, .. }
            | ExprKind::Generator { iter, .. } => is_it(iter) || goes_over(iter, name),
            ExprKind::Lambda { .. } => false,
            ExprKind::Call { callee, args } => {
                let is_len = matches!(&callee.kind, ExprKind::Name(n) if n == "len" || n == "print" || n == "str" || n == "repr");
                args.iter().any(|a| !is_len && is_it(&a.value)) || e.children().into_iter().any(|c| goes_over(c, name))
            }
            _ => e.children().into_iter().any(|c| goes_over(c, name)),
        }
    }
    fn in_block(stmts: &[Stmt], name: &str) -> bool {
        stmts.iter().any(|s| match &s.kind {
            StmtKind::For { iter, .. } => matches!(&iter.kind, ExprKind::Name(x) if x == name) || goes_over(iter, name),
            StmtKind::While { .. } => false,
            _ => s.own_exprs().into_iter().any(|e| goes_over(e, name)) || s.blocks().into_iter().any(|b| in_block(b, name)),
        })
    }
    count(body, name) == 1 && in_block(body, name)
}

/// Values of different classes can't be compared in Rat, so `other` is one of the same class, and
/// `if not isinstance(other, Point): return NotImplemented` isn't needed.
fn compare_own(f: &mut FnDef, class: &str) {
    let [_, other] = f.params.as_mut_slice() else { return };
    let Some(ann) = &mut other.ann else { return };
    if matches!(&ann.kind, TypeAnnKind::Named(n) if n == "object" || n == "Any") {
        ann.kind = TypeAnnKind::Named(class.to_string());
    }
    let is_check = |e: &Expr| {
        let ExprKind::Unary { op: UnaryOp::Not, expr } = &e.kind else { return false };
        let ExprKind::Call { callee, args } = &expr.kind else { return false };
        let is_class = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == class);
        matches!(&callee.kind, ExprKind::Name(n) if n == "isinstance") && args.len() == 2 && is_class(&args[1].value)
    };
    f.body.retain(|s| match &s.kind {
        StmtKind::If { branches, else_body: None } => !matches!(branches.as_slice(), [(cond, body)]
            if is_check(cond) && matches!(body.as_slice(), [Stmt { kind: StmtKind::Return(Some(_)), .. }])),
        _ => true,
    });
}

/// Replaces `zip(*rows)` by the list of columns, where it doesn't matter that they aren't tuples.
pub fn add_columns(program: &mut Program) {
    for item in &mut program.items {
        match item {
            TopItem::Func(f) => columns_in(&mut f.body),
            TopItem::Class(ClassDef { methods, .. }) | TopItem::Enum(EnumDef { methods, .. }) => {
                methods.iter_mut().for_each(|m| columns_in(&mut m.body));
            }
            TopItem::Stmt(s) => columns_in(std::slice::from_mut(s)),
            _ => {}
        }
    }
}

fn columns_in(stmts: &mut [Stmt]) {
    for s in stmts {
        s.own_exprs_mut().into_iter().for_each(columns_of);
        if let StmtKind::For { target, iter, body } = &mut s.kind {
            let mut uses = (0, 0);
            if let ForTarget::Name(n, ..) = target {
                walk_stmts(body, &mut |e| count_uses(e, n, &mut uses));
                body.iter().for_each(|s| for_uses(s, n, &mut uses));
            }
            if uses.0 == uses.1 {
                put_columns(iter);
            }
        }
        s.blocks_mut().into_iter().for_each(|b| columns_in(b));
    }
}

fn columns_of(e: &mut Expr) {
    e.children_mut().into_iter().for_each(columns_of);
    match &mut e.kind {
        ExprKind::ListComp { elt, target, iter, cond }
        | ExprKind::SetComp { elt, target, iter, cond }
        | ExprKind::DictComp { elt, target, iter, cond }
        | ExprKind::Generator { elt, target, iter, cond } => {
            let mut uses = (0, 0);
            if let ForTarget::Name(n, ..) = target {
                elt.walk(&mut |e| count_uses(e, n, &mut uses));
                cond.iter().for_each(|c| c.walk(&mut |e| count_uses(e, n, &mut uses)));
            }
            if uses.0 == uses.1 {
                put_columns(iter);
            }
        }
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == "map") => {
            if let [f, rows] = args.as_mut_slice() {
                let ExprKind::Lambda { params, body } = &f.value.kind else { return };
                let mut uses = (0, 0);
                if let [p] = params.as_slice() {
                    body.walk(&mut |e| count_uses(e, &p.name, &mut uses));
                }
                if uses.0 == uses.1 {
                    put_columns(&mut rows.value);
                }
            }
        }
        _ => {}
    }
}

const READS_ITEMS: &[&str] = &["list", "sum", "min", "max", "len", "sorted", "set", "any", "all", "enumerate", "zip"];

/// Counts how often `name` is used, and how often in a way that is the same for a list and a tuple.
fn count_uses(e: &Expr, name: &str, uses: &mut (usize, usize)) {
    let is_it = |e: &Expr| usize::from(matches!(&e.kind, ExprKind::Name(n) if n == name));
    uses.0 += is_it(e);
    match &e.kind {
        ExprKind::Call { callee, args } => match &callee.kind {
            ExprKind::Name(n) if READS_ITEMS.contains(&n.as_str()) => {
                uses.1 += args.iter().map(|a| is_it(&a.value)).sum::<usize>();
            }
            ExprKind::Attr { name, .. } if name == "join" || name == "extend" => {
                uses.1 += args.iter().map(|a| is_it(&a.value)).sum::<usize>();
            }
            _ => {}
        },
        ExprKind::Index { value, index } if !matches!(index.kind, ExprKind::Slice { .. }) => uses.1 += is_it(value),
        ExprKind::ListComp { iter, .. } | ExprKind::SetComp { iter, .. } | ExprKind::DictComp { iter, .. }
        | ExprKind::Generator { iter, .. } => uses.1 += is_it(iter),
        ExprKind::Compare { ops, .. } => {
            let is_in = |(op, e): &(CmpOp, Expr)| if matches!(op, CmpOp::In | CmpOp::NotIn) { is_it(e) } else { 0 };
            uses.1 += ops.iter().map(is_in).sum::<usize>();
        }
        _ => {}
    }
}

fn for_uses(s: &Stmt, name: &str, uses: &mut (usize, usize)) {
    if let StmtKind::For { iter, .. } = &s.kind {
        uses.1 += usize::from(matches!(&iter.kind, ExprKind::Name(n) if n == name));
    }
    s.blocks().into_iter().flatten().for_each(|s| for_uses(s, name, uses));
}

/// Changes `zip(*rows)` or `enumerate(zip(*rows))`.
fn put_columns(iter: &mut Expr) {
    let ExprKind::Call { callee, args } = &mut iter.kind else { return };
    let ExprKind::Name(function) = &mut callee.kind else { return };
    let [arg, ..] = args.as_mut_slice() else { return };
    if function == "enumerate" {
        return put_columns(&mut arg.value);
    }
    let rows = match &arg.value.kind {
        ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == STAR) => args[0].value.clone(),
        _ => return,
    };
    if function == "zip" && args.len() == 1 {
        *function = COLUMNS.to_string();
        args[0].value = rows;
    }
}
