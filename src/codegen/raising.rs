//! Fast exceptions. Unwinding the stack takes much longer than an exception does in Python, so
//! an exception that is raised where Rust code can return is passed on as a return value:
//! inside a `try`, in lambdas, and in a second version of the functions that these call. Anything
//! else, such as an integer overflow, still unwinds. Both can be mixed freely.

use crate::ast::*;
use crate::check::{CallKind, Typed};
use crate::codegen::{Codegen, Frame};
use crate::types::Type;
use std::collections::{HashMap, HashSet};

/// Added to the name of the version of a function that returns its exceptions.
pub const RETURNS_ERR: &str = "__rat_try";

/// What `find_raising` found out about a program.
#[derive(Default)]
pub struct Raising {
    /// Expressions that aren't inside a Rust closure of their own, so they can `return`.
    direct: HashSet<NodeId>,
    /// Functions, `Class::method`s and `Protocol::method`s that need a version that returns its
    /// exceptions.
    pub fns: HashSet<String>,
    /// Lambdas that return their exceptions.
    pub lambdas: HashSet<NodeId>,
}

pub fn find_raising(program: &Program, typed: &Typed) -> Raising {
    let mut bodies: Vec<(Option<String>, &[Stmt])> = Vec::new();
    for item in &program.items {
        let (owner, methods) = match item {
            TopItem::Func(f) => {
                bodies.push((Some(f.name.clone()), &f.body));
                continue;
            }
            TopItem::Stmt(s) => {
                bodies.push((None, std::slice::from_ref(s)));
                continue;
            }
            TopItem::Class(c) => (&c.name, &c.methods),
            TopItem::Enum(e) => (&e.name, &e.methods),
            _ => continue,
        };
        for m in methods {
            bodies.push((Some(format!("{}::{}", owner, m.name)), &m.body));
        }
    }

    let mut found = Raising::default();
    let mut calls: HashMap<String, Vec<String>> = HashMap::new();
    let mut raising: HashSet<String> = HashSet::new();
    // Functions that are called where an exception can be returned.
    let mut next: Vec<String> = Vec::new();
    let mut lambdas = Vec::new();
    let mut has_try = false;
    for (key, body) in bodies {
        let mut scan = Scan::new(typed);
        scan.stmts(body, false);
        has_try |= scan.has_try;
        next.extend(scan.in_try.iter().filter_map(|e| called_fn(e, typed)));
        if let Some(key) = key {
            if scan.raises {
                raising.insert(key.clone());
            }
            calls.insert(key, scan.called());
        }
        found.direct.extend(scan.direct.iter().map(|e| e.id));

        walk_stmts(body, &mut |e| {
            if let ExprKind::Lambda { body, .. } = &e.kind {
                let mut scan = Scan::new(typed);
                scan.expr(body);
                lambdas.push((e.id, scan.raises, scan.called()));
                found.direct.extend(scan.direct.iter().map(|e| e.id));
            }
        });
    }
    if !has_try {
        // Every exception ends the program.
        return Raising::default();
    }

    // A call of a method can run the one of a subclass, or of any class that fits a protocol.
    for owner in typed.class_descendants.keys().chain(typed.protocol_impls.keys()) {
        let methods: Vec<String> = match (typed.classes.get(owner), typed.protocols.get(owner)) {
            (Some(c), _) => c.methods.clone(),
            (_, Some(p)) => p.methods.iter().map(|m| m.name.clone()).collect(),
            _ => continue,
        };
        for m in methods {
            let key = format!("{}::{}", owner, m);
            let family = other_versions(&key, typed);
            calls.entry(key).or_default().extend(family);
        }
    }

    loop {
        let more: Vec<String> = calls
            .iter()
            .filter(|(f, called)| !raising.contains(*f) && called.iter().any(|c| raising.contains(c)))
            .map(|(f, _)| f.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        raising.extend(more);
    }

    for (id, raises, called) in lambdas {
        if raises || called.iter().any(|f| raising.contains(f)) {
            found.lambdas.insert(id);
            next.extend(called);
        }
    }
    next.extend(typed.fn_values.values().filter(|f| can_return(f, typed)).cloned());

    next.retain(|f| raising.contains(f));
    while let Some(f) = next.pop() {
        if found.fns.insert(f.clone()) {
            // All versions of a method are needed, also those that don't raise.
            next.extend(other_versions(&f, typed));
            let called = calls.get(&f).into_iter().flatten();
            next.extend(called.filter(|c| raising.contains(*c)).cloned());
        }
    }
    found
}

/// The methods that calling the method `key` can run instead.
fn other_versions(key: &str, typed: &Typed) -> Vec<String> {
    let Some((owner, method)) = key.split_once("::") else {
        return Vec::new();
    };
    let classes = typed.class_descendants.get(owner).into_iter().flatten();
    let classes = classes.chain(typed.protocol_impls.get(owner).into_iter().flatten());
    classes
        .map(|c| format!("{}::{}", c, method))
        .filter(|k| typed.func_sigs.contains_key(k))
        .collect()
}

fn can_return(key: &str, typed: &Typed) -> bool {
    typed.func_sigs.get(key).is_some_and(|s| !s.is_async && !s.is_generator && s.extern_rust_path.is_none())
}

/// The function that `call` runs, if a version that returns its exceptions can exist.
fn called_fn(call: &Expr, typed: &Typed) -> Option<String> {
    if !matches!(call.kind, ExprKind::Call { .. }) {
        return None;
    }
    let key = match &typed.call_info.get(&call.id)?.kind {
        CallKind::UserFn(f) => f.clone(),
        CallKind::ClassInit(c) => format!("{}::__init__", c),
        CallKind::ProtocolMethod { protocol, method } => {
            return Some(format!("{}::{}", protocol, method));
        }
        CallKind::ClassMethod { class_name: owner, method }
        | CallKind::EnumMethod { enum_name: owner, method } => format!("{}::{}", owner, method),
        _ => return None,
    };
    can_return(&key, typed).then_some(key)
}

struct Scan<'a> {
    typed: &'a Typed,
    direct: Vec<&'a Expr>,
    /// The part of `direct` that is in a `try`.
    in_try: Vec<&'a Expr>,
    raises: bool,
    has_try: bool,
}

impl<'a> Scan<'a> {
    fn new(typed: &'a Typed) -> Self {
        Scan { typed, direct: Vec::new(), in_try: Vec::new(), raises: false, has_try: false }
    }

    fn called(&self) -> Vec<String> {
        self.direct.iter().filter_map(|e| called_fn(e, self.typed)).collect()
    }

    fn stmts(&mut self, body: &'a [Stmt], in_try: bool) {
        for s in body {
            self.stmt(s, in_try);
        }
    }

    fn stmt(&mut self, s: &'a Stmt, in_try: bool) {
        match &s.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                self.raises |= matches!(&s.kind, StmtKind::AugAssign { op, .. }
                    if !matches!(op, AugOp::Add | AugOp::Sub | AugOp::Mul));
                self.root(value, in_try);
                self.root(target, in_try);
            }
            StmtKind::Expr(e) | StmtKind::Return(Some(e)) => self.root(e, in_try),
            StmtKind::Raise(e, cause) => {
                self.raises = true;
                for e in e.iter().chain(cause) {
                    self.root(e, in_try);
                }
            }
            StmtKind::Assert { cond, msg } => {
                self.raises = true;
                self.root(cond, in_try);
                if let Some(msg) = msg {
                    self.root(msg, in_try);
                }
            }
            StmtKind::Delete(targets) => {
                self.raises = true;
                for t in targets {
                    self.root(t, in_try);
                }
            }
            StmtKind::If { branches, else_body } => {
                for (cond, body) in branches {
                    self.root(cond, in_try);
                    self.stmts(body, in_try);
                }
                self.stmts(else_body.as_deref().unwrap_or_default(), in_try);
            }
            StmtKind::While { cond, body } => {
                self.root(cond, in_try);
                self.stmts(body, in_try);
            }
            StmtKind::With { ctx_expr, body, .. }
                if matches!(self.typed.node_types.get(&ctx_expr.id), Some(Type::Class(_) | Type::GenericClass(..))) =>
            {
                // `__exit__` can end the exception.
                self.root(ctx_expr, in_try);
                self.has_try = true;
                self.stmts(body, true);
            }
            StmtKind::For { iter: e, body, .. } | StmtKind::With { ctx_expr: e, body, .. } => {
                self.root(e, in_try);
                self.stmts(body, in_try);
            }
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                self.has_try = true;
                self.stmts(body, true);
                for h in handlers {
                    self.stmts(&h.body, true);
                }
                self.stmts(else_body.as_deref().unwrap_or_default(), true);
                self.stmts(finally_body.as_deref().unwrap_or_default(), in_try);
            }
            StmtKind::Match { subject, arms } => {
                self.root(subject, in_try);
                for arm in arms {
                    self.stmts(&arm.body, in_try);
                }
            }
            _ => {}
        }
    }

    fn root(&mut self, e: &'a Expr, in_try: bool) {
        let start = self.direct.len();
        self.expr(e);
        if in_try {
            self.in_try.extend_from_slice(&self.direct[start..]);
        }
    }

    /// Adds `e`, and the parts of it that are evaluated outside of any closure.
    fn expr(&mut self, e: &'a Expr) {
        self.direct.push(e);
        match &e.kind {
            // Its body is a function of its own.
            ExprKind::Lambda { .. } => return,
            ExprKind::Index { value, .. } => {
                let ty = self.typed.node_types.get(&value.id);
                self.raises |= matches!(ty, Some(Type::Dict(_, _) | Type::List(_) | Type::Str));
            }
            ExprKind::Binary { op, .. } => {
                self.raises |=
                    matches!(op, BinOp::Div | BinOp::FloorDiv | BinOp::Mod | BinOp::Pow | BinOp::Shl | BinOp::Shr);
            }
            ExprKind::Slice { step, .. } => self.raises |= step.is_some(),
            ExprKind::Call { args, .. } => {
                let has_key = args.iter().any(|a| a.name.as_deref() == Some("key"));
                match self.typed.call_info.get(&e.id).map(|info| &info.kind) {
                    // The arguments are evaluated in the new thread, or used in a closure.
                    None | Some(CallKind::Spawn(_) | CallKind::IsInstance { .. }) => return,
                    Some(CallKind::Builtin(name)) => {
                        self.raises |= match name.as_str() {
                            name if name.starts_with(crate::parser::ANY) => true,
                            "map" | "filter" | crate::parser::FOLD | crate::parser::FORMAT | "int" | "float" | "open" | "round" | "divmod" | "ord" | "chr" | "pow" => true,
                            crate::parser::AT_LEAST | crate::parser::EXACTLY | crate::parser::JSON_LOADS | crate::parser::NO_NAMES | crate::parser::UNPACK => true,
                            crate::check::bytes_methods::SQL_ROWS | crate::check::bytes_methods::SQL_ONE | crate::check::bytes_methods::SQL_AS => true,
                            "min" | "max" => args.len() == 1 || has_key,
                            "sorted" => has_key,
                            "range" => args.len() == 3,
                            _ => false,
                        };
                    }
                    Some(CallKind::BuiltinMethod { method }) => {
                        self.raises |= has_key
                            || method == crate::parser::SET_SLICE && args.len() == 4
                            || matches!(
                                method.as_str(),
                                "pop" | "remove" | "index" | "rindex" | "split" | "rsplit" | "partition" | "rpartition"
                                    | "center" | "ljust" | "rjust" | "popitem" | "move_to_end"
                            );
                    }
                    Some(CallKind::CallableValue | CallKind::MathFn(_) | CallKind::OsFn(_)) => {
                        self.raises = true;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        for child in e.children() {
            self.expr(child);
        }
    }
}

impl Codegen<'_> {
    /// Code that returns the exception `payload` to the `try` around it, or to the caller.
    /// None if the code here can only unwind.
    fn return_exception(&self, payload: &str) -> Option<String> {
        if self.frames.contains(&Frame::TryClosure) {
            Some(format!("return RatFlow::Raise({})", payload))
        } else if self.returns_err {
            Some(format!("return Err({})", payload))
        } else {
            None
        }
    }

    pub fn raise_new(&self, kind: &str, msg: &str) -> String {
        self.return_exception(&format!("rat_payload({:?}, {})", kind, msg))
            .unwrap_or_else(|| format!("rat_raise({:?}, {})", kind, msg))
    }

    pub fn raise_again(&self, exc: &str) -> String {
        self.return_exception(&format!("Box::new({})", exc))
            .unwrap_or_else(|| format!("rat_raise_exc({})", exc))
    }

    pub fn raise_payload(&self, payload: &str) -> String {
        self.return_exception(payload)
            .unwrap_or_else(|| format!("std::panic::resume_unwind({})", payload))
    }

    /// Can the code of `expr` return an exception?
    pub fn can_return_from(&self, expr: NodeId) -> bool {
        self.raising.direct.contains(&expr) && self.return_exception("").is_some()
    }

    /// The value of `result`, a `Result<_, RatPayload>`, or else returns its exception.
    pub fn or_return(&self, result: &str) -> String {
        let ret = self.return_exception("__rat_p").unwrap_or_default();
        format!("(match {} {{ Ok(__rat_v) => __rat_v, Err(__rat_p) => {} }})", result, ret)
    }

    /// Calls the runtime function `name`, or its `_or` version if `expr` can return the
    /// exception.
    pub fn emit_checked(&self, expr: NodeId, name: &str, args: &str) -> String {
        if self.can_return_from(expr) {
            self.or_return(&format!("{}_or({})", name, args))
        } else {
            format!("{}({})", name, args)
        }
    }
}
