//! Functions on types and syntax that the checker uses.

use super::*;

pub(super) fn is_optional(ty: &Type) -> bool {
    matches!(ty, Type::Optional(_))
}

pub(super) fn is_condition_type(ty: &Type) -> bool {
    if let Type::Union(ts) = ty {
        return ts.iter().all(is_condition_type);
    }
    matches!(
        ty,
        Type::Bool
            | Type::Int
            | Type::Float
            | Type::Str
            | Type::Bytes
            | Type::List(_)
            | Type::Set(_)
            | Type::Dict(_, _)
            | Type::Optional(_)
            | Type::None
            | Type::Unknown
            | Type::Var(_)
    )
}

pub(super) fn collect_stmt_assigned_vars(stmt: &Stmt, out: &mut HashSet<String>) {
    match &stmt.kind {
        StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } => collect_target_names(target, out),
        StmtKind::Declare(name, ..) => {
            out.insert(name.clone());
        }
        StmtKind::If {
            branches,
            else_body,
        } => {
            for (_, b) in branches {
                for s in b {
                    collect_stmt_assigned_vars(s, out);
                }
            }
            if let Some(eb) = else_body {
                for s in eb {
                    collect_stmt_assigned_vars(s, out);
                }
            }
        }
        StmtKind::While { body, .. } => collect_loop_assigned_vars(body, out),
        StmtKind::For { target, body, .. } => {
            collect_for_names(target, out);
            collect_loop_assigned_vars(body, out);
        }
        StmtKind::With { var, body, .. } => {
            out.extend(var.iter().map(|(n, _, _)| n.clone()));
            collect_loop_assigned_vars(body, out);
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => {
            collect_loop_assigned_vars(body, out);
            for h in handlers {
                collect_loop_assigned_vars(&h.body, out);
            }
            for b in [else_body, finally_body].into_iter().flatten() {
                collect_loop_assigned_vars(b, out);
            }
        }
        StmtKind::Match { arms, .. } => {
            for a in arms {
                collect_loop_assigned_vars(&a.body, out);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_for_names(target: &ForTarget, out: &mut HashSet<String>) {
    match target {
        ForTarget::Name(n, _, _) => {
            out.insert(n.clone());
        }
        ForTarget::Tuple(items) => out.extend(items.iter().map(|(n, _, _)| n.clone())),
    }
}

pub(super) fn collect_target_names(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Tuple(elts) => {
            for e in elts {
                collect_target_names(e, out);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_free_vars_expr(e: &Expr, out: &mut HashSet<String>) {
    match &e.kind {
        ExprKind::Name(n) => {
            out.insert(n.clone());
        }
        ExprKind::Unary { expr, .. }
        | ExprKind::Attr { value: expr, .. }
        | ExprKind::Await(expr) => collect_free_vars_expr(expr, out),
        ExprKind::Lambda { params, body } => {
            let mut inner = HashSet::new();
            collect_free_vars_expr(body, &mut inner);
            for p in params {
                inner.remove(&p.name);
            }
            out.extend(inner);
        }
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            collect_free_vars_expr(left, out);
            collect_free_vars_expr(right, out);
        }
        ExprKind::IfElse { cond, then, other } => {
            for e in [cond, then, other] {
                collect_free_vars_expr(e, out);
            }
        }
        ExprKind::Compare { left, ops } => {
            collect_free_vars_expr(left, out);
            for (_, r) in ops {
                collect_free_vars_expr(r, out);
            }
        }
        ExprKind::Call { callee, args } => {
            collect_free_vars_expr(callee, out);
            for a in args {
                collect_free_vars_expr(&a.value, out);
            }
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => {
            collect_free_vars_expr(value, out);
            if let Some(s) = start {
                collect_free_vars_expr(s, out);
            }
            if let Some(s) = stop {
                collect_free_vars_expr(s, out);
            }
            if let Some(s) = step {
                collect_free_vars_expr(s, out);
            }
        }
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            for x in es {
                collect_free_vars_expr(x, out);
            }
        }
        ExprKind::Dict(pairs) => {
            for (k, v) in pairs {
                collect_free_vars_expr(k, out);
                collect_free_vars_expr(v, out);
            }
        }
        ExprKind::ListComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::SetComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::DictComp {
            elt,
            target,
            iter,
            cond,
        }
        | ExprKind::Generator {
            elt,
            target,
            iter,
            cond,
        } => {
            collect_free_vars_expr(iter, out);
            let mut inner = HashSet::new();
            collect_free_vars_expr(elt, &mut inner);
            if let Some(c) = cond {
                collect_free_vars_expr(c, &mut inner);
            }
            match target {
                ForTarget::Name(n, _, _) => {
                    inner.remove(n);
                }
                ForTarget::Tuple(items) => {
                    for (n, _, _) in items {
                        inner.remove(n);
                    }
                }
            }
            out.extend(inner);
        }
        ExprKind::FString(parts) => {
            for p in parts {
                if let FStringPart::Expr { expr: sub, .. } = p {
                    collect_free_vars_expr(sub, out);
                }
            }
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_) | ExprKind::Bytes(_)
        | ExprKind::Bool(_)
        | ExprKind::None => {}
    }
}

/// Is an enum stored directly in a value of this type, with no list or dict between?
pub(super) fn holds_enum(ty: &Type) -> bool {
    match ty {
        Type::Enum(_, _) => true,
        Type::Optional(t) => holds_enum(t),
        Type::Tuple(ts) => ts.iter().any(holds_enum),
        _ => false,
    }
}

pub(super) fn body_always_exits(stmts: &[Stmt]) -> bool {
    let exits = |b: &Option<Vec<Stmt>>| b.as_ref().is_some_and(|b| body_always_exits(b));
    match stmts.last().map(|s| &s.kind) {
        Some(StmtKind::Return(_) | StmtKind::Raise(..) | StmtKind::Break | StmtKind::Continue) => {
            true
        }
        Some(StmtKind::If { branches, else_body }) => {
            exits(else_body) && branches.iter().all(|(_, b)| body_always_exits(b))
        }
        Some(StmtKind::Match { arms, .. }) => arms.iter().all(|a| body_always_exits(&a.body)),
        Some(StmtKind::With { body, .. }) => body_always_exits(body),
        Some(StmtKind::Try { body, handlers, else_body, finally_body }) => {
            let main = body_always_exits(body) || exits(else_body);
            exits(finally_body) || main && handlers.iter().all(|h| body_always_exits(&h.body))
        }
        _ => false,
    }
}

pub(super) fn collect_loop_assigned_vars(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        collect_stmt_assigned_vars(s, out);
    }
}

impl Checker<'_> {
    /// What to do before using `e`, which can be None.
    pub(super) fn none_help(&self, e: &Expr) -> Option<String> {
        let path = field_path(e)?;
        let mut property = None;
        // A check says enough about the arguments of the program.
        let is_argument = |e: &Expr| {
            let ExprKind::Attr { value, .. } = &e.kind else { return false };
            matches!(self.typed.node_types.get(&value.id), Some(Type::Class(c)) if c == crate::argparse::NAMESPACE)
        };
        e.walk(&mut |e| property = property.take().or(self.typed.property_reads.get(&e.id).filter(|_| !is_argument(e))));
        Some(match property {
            Some(name) => format!(
                "a property can give something else each time, so store it first: `{0} = {1}`, then check `if {0} is not None:`",
                name, path
            ),
            None => format!("`{0}` might be None; check `if {0} is not None:` first", path),
        })
    }

    pub(super) fn optional_operand_help(&self, left: &Expr, lt: &Type, right: &Expr, rt: &Type) -> Option<String> {
        if let Some(t) = [lt, rt].into_iter().find(|t| super::database::is_database_value(t)) {
            return union_help(left, t);
        }
        for (e, t) in [(left, lt), (right, rt)] {
            if let (Type::Optional(_), Some(help)) = (t, self.none_help(e)) {
                return Some(help);
            }
        }
        [(left, lt), (right, rt)].into_iter().find_map(|(e, t)| union_help(e, t))
    }
}

/// Is there a type like `int | str` in `ty`?
pub(super) fn holds_union(ty: &Type) -> bool {
    let mut found = Vec::new();
    ty.find_members(&mut found);
    !found.is_empty()
}

/// The type to write for something that is an `a` or a `b`, where these are simple types.
pub(super) fn mixed_type(a: &Type, b: &Type) -> Option<String> {
    let is_simple = |t: &Type| matches!(t, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes);
    (is_simple(a) && is_simple(b) && a != b).then(|| Type::union(vec![a.clone(), b.clone()]).display())
}

/// What to do before using `expr` of type `ty` as one of the types in its union.
pub(super) fn union_help(expr: &Expr, ty: &Type) -> Option<String> {
    let first = ty.not_none().members()?.iter().find_map(|t| match t {
        Type::Class(c) | Type::GenericClass(c, _) => Some(unmangle_display(c)),
        t => t.builtin_name().map(|n| n.to_string()),
    })?;
    let name = field_path(expr).unwrap_or_else(|| "x".to_string());
    if super::database::is_database_value(ty) {
        return Some("a value of a database can have any type: write it, as in `n: int = row[0]`, or for all rows: `rows: list[tuple[int, str]] = cursor.fetchall()`".to_string());
    }
    if ty.members().is_some_and(|ts| ts.iter().all(|t| t.is_numeric())) {
        return Some(format!("write `float({})` first", name));
    }
    Some(format!("check its type first, e.g. `if isinstance({}, {}):`", name, first))
}

pub(super) fn const_int_expr(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Int(v) => Some(*v),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr: inner,
        } => {
            if let ExprKind::Int(v) = inner.kind {
                v.checked_neg()
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Splits the text of `"...".format(args)` into plain text and arguments.
pub(super) fn parse_format(template: &str, args: &[CallArg]) -> Result<Vec<FormatPart>, String> {
    let positional = args.iter().filter(|a| a.name.is_none()).count();
    let mut parts = Vec::new();
    let mut text = String::new();
    let (mut next_auto, mut numbered) = (0, false);
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if (c == '{' || c == '}') && chars.peek() == Some(&c) {
            chars.next();
            text.push(c);
            continue;
        }
        if c == '}' {
            return Err("single `}` in this format text (use `}}` for a literal brace)".into());
        }
        if c != '{' {
            text.push(c);
            continue;
        }
        let mut field = String::new();
        loop {
            match chars.next() {
                Some('}') => break,
                Some('{') => return Err("`{` inside `{}` isn't supported in `format`".into()),
                Some(c) => field.push(c),
                None => return Err("unclosed `{` in this format text".into()),
            }
        }
        let (name, spec) = field.split_once(':').unwrap_or((&field, ""));
        let index = if name.is_empty() {
            next_auto += 1;
            next_auto - 1
        } else if name.chars().all(|c| c.is_ascii_digit()) {
            numbered = true;
            name.parse().unwrap_or(usize::MAX)
        } else if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            args.iter()
                .position(|a| a.name.as_deref() == Some(name))
                .ok_or_else(|| format!("`format` got no argument named `{}`", name))?
        } else {
            return Err(format!("`{{{}}}` isn't supported in `format`; use an f-string", name));
        };
        if numbered && next_auto > 0 {
            return Err("can't mix `{}` and `{0}` in one format text".into());
        }
        let by_name = name.starts_with(|c: char| !c.is_ascii_digit());
        if !by_name && index >= positional {
            return Err(format!(
                "this format text needs argument number {}, but `format` got {}",
                index.saturating_add(1),
                positional
            ));
        }
        if !text.is_empty() {
            parts.push(FormatPart::Text(std::mem::take(&mut text)));
        }
        parts.push(FormatPart::Arg(index, spec.to_string()));
    }
    if !text.is_empty() {
        parts.push(FormatPart::Text(text));
    }
    Ok(parts)
}

pub(super) fn aug_op_str(op: AugOp) -> &'static str {
    match op {
        AugOp::Add => "+=",
        AugOp::Sub => "-=",
        AugOp::Mul => "*=",
        AugOp::Div => "/=",
        AugOp::FloorDiv => "//=",
        AugOp::Mod => "%=",
        AugOp::Pow => "**=",
        AugOp::BitOr => "|=",
        AugOp::BitXor => "^=",
        AugOp::BitAnd => "&=",
        AugOp::Shl => "<<=",
        AugOp::Shr => ">>=",
    }
}

pub(super) fn bin_op_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Or => "or",
        BinOp::And => "and",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::BitAnd => "&",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::FloorDiv => "//",
        BinOp::Mod => "%",
        BinOp::Pow => "**",
        BinOp::MatMul => "@",
    }
}

/// Is there a `return` with a value in `stmts`?
pub(super) fn returns_value(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| {
        matches!(s.kind, StmtKind::Return(Some(_))) || s.blocks().into_iter().any(returns_value)
    })
}

/// The argument `key=...`, if there is one.
pub(super) fn key_arg(args: &[CallArg]) -> Option<&CallArg> {
    args.iter().find(|a| a.name.as_deref() == Some("key"))
}
