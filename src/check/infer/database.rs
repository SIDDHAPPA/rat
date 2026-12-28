//! The module `sqlite3`: what a query gets and gives has types that only the program knows.

use super::*;
use crate::check::bytes_methods::{SQL_AS, SQL_ONE, SQL_PARAMS, SQL_ROWS};

const ROW: &str = "sqlite3__Row";
const CURSOR: &str = "sqlite3__Cursor";
const CONNECTION: &str = "sqlite3__Connection";

/// `int | float | str | bytes | None`: a value whose type the program doesn't write.
pub(super) fn is_database_value(ty: &Type) -> bool {
    matches!(ty, Type::Optional(t) if matches!(&**t, Type::Union(ts)
        if ts.len() == 4 && [Type::Int, Type::Float, Type::Str, Type::Bytes].iter().all(|t| ts.contains(t))))
}

/// Can a column be read as this type?
fn is_column(ty: &Type) -> bool {
    match ty {
        Type::Int | Type::Float | Type::Str | Type::Bytes => true,
        Type::Optional(t) => !matches!(**t, Type::Optional(_)) && is_column(t),
        Type::Union(ts) => ts.iter().all(is_column),
        _ => false,
    }
}

/// Can SQLite store this type?
fn is_stored(ty: &Type) -> bool {
    match ty {
        Type::Bool | Type::None | Type::Unknown => true,
        Type::Optional(t) => is_stored(t),
        Type::Union(ts) => ts.iter().all(is_stored),
        t => is_column(t),
    }
}

impl<'a> Checker<'a> {
    fn has_database(&self) -> bool {
        self.typed.classes.contains_key(ROW)
    }

    /// The type of `e`, without any errors in it.
    pub(super) fn quiet_type(&mut self, e: &Expr) -> Type {
        let errors = self.diags.len();
        let wanted = self.wanted_result.take();
        let ty = self.check_expr(e, None, false);
        self.wanted_result = wanted;
        self.diags.truncate(errors);
        self.store.deep_resolve(&ty)
    }

    pub(super) fn check_instead(&mut self, id: NodeId, new: Expr, wanted: Option<&Type>) -> Type {
        let ty = self.check_expr(&new, wanted, false);
        self.typed.operator_calls.insert(id, new);
        self.store.deep_resolve(&ty)
    }

    fn handle_of(&mut self, cursor: &Expr) -> Expr {
        let value = Box::new(self.copy_expr(cursor));
        self.new_expr(ExprKind::Attr { value, name: "handle".to_string() }, cursor.span)
    }

    /// Checks the methods of a connection and a cursor that take or give values of any type.
    pub(super) fn check_database_method(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        if let (ExprKind::Name(n), [first, ..]) = (&callee.kind, args) {
            // `sqlite3.connect(path)` with a `Path`
            if n == "sqlite3__connect" && self.quiet_type(&first.value) == Type::Class("pathlib__Path".to_string()) {
                let path = self.copy_expr(&first.value);
                let path = self.hidden_call("str", vec![path]);
                let args = std::iter::once(CallArg { value: path, ..first.clone() }).chain(args[1..].iter().cloned()).collect();
                let call = self.new_expr(ExprKind::Call { callee: Box::new(callee.clone()), args }, span);
                return Some(self.check_instead(call_id, call, None));
            }
            return None;
        }
        let ExprKind::Attr { value: object, name } = &callee.kind else { return None };
        if !matches!(name.as_str(), "execute" | "executemany" | "fetchall" | "fetchmany" | "fetchone") || !self.has_database() {
            return None;
        }
        let ty = self.quiet_type(object);
        let Type::Class(class) = &ty else { return None };
        match (name.as_str(), args) {
            ("execute" | "executemany", [sql, given]) if class == CURSOR || class == CONNECTION => {
                if given.name.is_some() || sql.name.is_some() {
                    return None;
                }
                // Other names than the program's, or this would never end.
                let method = if name == "execute" { "execute_with" } else { "executemany_with" };
                let given = if name == "execute" { self.parameters(&given.value)? } else { self.many_parameters(&given.value) };
                let (object, sql) = (self.copy_expr(object), self.copy_expr(&sql.value));
                let call = self.method_call(object, method, vec![sql, given], span);
                Some(self.check_instead(call_id, call, None))
            }
            ("fetchall" | "fetchone", []) | ("fetchmany", [_]) if class == CURSOR => {
                let wanted = self.wanted_result.clone().map(|t| self.store.deep_resolve(&t))?;
                let row = match (name.as_str(), &wanted) {
                    ("fetchone", Type::Optional(t)) => (**t).clone(),
                    ("fetchone", Type::Tuple(_)) if !wanted.has_unresolved_var() => {
                        let message = "`fetchone()` gives None if there is no row";
                        let help = format!("write `{} | None`, and check it with `if row is not None:`", wanted.display());
                        self.diags.push(Diagnostic::new(message, span).with_help(help));
                        return Some(wanted);
                    }
                    ("fetchall" | "fetchmany", Type::List(t)) => (**t).clone(),
                    _ => return None,
                };
                if !self.check_row_type(&row, span) {
                    return None;
                }
                let mut given = vec![self.handle_of(object)];
                let function = if name == "fetchone" { SQL_ONE } else { SQL_ROWS };
                if name == "fetchall" {
                    given.push(self.new_expr(ExprKind::Int(-1), span));
                }
                given.extend(args.iter().map(|a| self.copy_expr(&a.value)));
                let call = self.hidden_call(function, given);
                Some(self.check_instead(call_id, call, Some(&wanted)))
            }
            _ => None,
        }
    }

    /// Is this a tuple? If so, reports the types that a column can't have.
    fn check_row_type(&mut self, row: &Type, span: Span) -> bool {
        let Type::Tuple(columns) = row else { return false };
        if let Some(bad) = columns.iter().find(|t| !is_column(t)) {
            let help = match bad.not_none() {
                Type::Bool => "SQLite stores a `bool` as 0 or 1: declare an `int`, and use `bool(x)`",
                _ => "a column is an `int`, `float`, `str` or `bytes`, or one of them `| None`",
            };
            let message = format!("a column of a database can't be `{}`", bad.display());
            self.diags.push(Diagnostic::new(message, span).with_help(help));
        }
        true
    }

    /// The names and the values in `given`, for one run of a statement.
    fn parameters(&mut self, given: &Expr) -> Option<Expr> {
        let span = given.span;
        // The items may have several types, so they can't stay in a list or a dict.
        Some(match &given.kind {
            ExprKind::List(items) => {
                let items = items.iter().map(|i| self.copy_expr(i)).collect();
                let tuple = self.new_expr(ExprKind::Tuple(items), span);
                self.hidden_call(SQL_PARAMS, vec![tuple])
            }
            ExprKind::Dict(entries) if !entries.is_empty() => {
                let names = entries.iter().map(|(k, _)| self.copy_expr(k)).collect();
                let values = entries.iter().map(|(_, v)| self.copy_expr(v)).collect();
                let names = self.new_expr(ExprKind::List(names), span);
                let values = self.new_expr(ExprKind::Tuple(values), span);
                self.hidden_call(SQL_PARAMS, vec![values, names])
            }
            ExprKind::Dict(_) => {
                // A name that no query has: this isn't the same as no values.
                let (name, none) = (self.new_expr(ExprKind::Str(String::new()), span), self.new_expr(ExprKind::None, span));
                let names = self.new_expr(ExprKind::List(vec![name]), span);
                let values = self.new_expr(ExprKind::Tuple(vec![none]), span);
                self.hidden_call(SQL_PARAMS, vec![values, names])
            }
            _ => {
                let copy = self.copy_expr(given);
                self.hidden_call(SQL_PARAMS, vec![copy])
            }
        })
    }

    /// The same for each item of `given`.
    fn many_parameters(&mut self, given: &Expr) -> Expr {
        let span = given.span;
        let is_literal = |e: &Expr| matches!(e.kind, ExprKind::Tuple(_) | ExprKind::List(_) | ExprKind::Dict(_));
        let kind = match &given.kind {
            ExprKind::List(items) | ExprKind::Tuple(items) if items.iter().all(is_literal) => {
                ExprKind::List(items.iter().filter_map(|i| self.parameters(i)).collect())
            }
            ExprKind::Generator { elt, target, iter, cond } | ExprKind::ListComp { elt, target, iter, cond } if is_literal(elt) => {
                let ExprKind::ListComp { elt, target, iter, cond } = self
                    .copy_expr(&Expr {
                        id: given.id,
                        kind: ExprKind::ListComp { elt: elt.clone(), target: target.clone(), iter: iter.clone(), cond: cond.clone() },
                        span,
                    })
                    .kind
                else {
                    unreachable!("it was made here")
                };
                let elt = Box::new(self.parameters(&elt).unwrap_or(*elt));
                ExprKind::ListComp { elt, target, iter, cond }
            }
            _ => {
                let id = self.synthetic_id();
                let name = format!("{}{}", crate::parser::CHAIN_NAME, id.0);
                let item = self.new_expr(ExprKind::Name(name.clone()), span);
                let elt = Box::new(self.hidden_call(SQL_PARAMS, vec![item]));
                let iter = Box::new(self.copy_expr(given));
                ExprKind::ListComp { elt, target: ForTarget::Name(name, id, span), iter, cond: None }
            }
        };
        self.new_expr(kind, span)
    }

    /// Checks the calls that the functions above make.
    pub(super) fn check_sql_call(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Type {
        let wanted = self.wanted_result.take();
        let info = CallInfo { kind: CallKind::Builtin(name.to_string()), arg_map: (0..args.len()).map(Some).collect() };
        self.typed.call_info.insert(id, info);
        let given = self.check_expr(&args[0].value, None, false);
        let given = self.store.deep_resolve(&given);
        if name != SQL_PARAMS {
            if let Some(count) = args.get(1) {
                let ty = self.check_expr(&count.value, Some(&Type::Int), false);
                self.check_assign_compat(&Type::Int, &ty, &count.value, None);
            }
            return wanted.unwrap_or(Type::Unknown);
        }
        let texts = Type::List(Box::new(Type::Str));
        if let Some(names) = args.get(1) {
            let ty = self.check_expr(&names.value, Some(&texts), false);
            self.check_assign_compat(&texts, &ty, &names.value, None);
        }
        let types = match &given {
            Type::Tuple(ts) => ts.clone(),
            Type::List(t) => vec![(**t).clone()],
            Type::Dict(k, v) if **k == Type::Str => vec![(**v).clone()],
            Type::Class(c) if c == ROW => Vec::new(),
            Type::Unknown => Vec::new(),
            _ => {
                let message = format!("the values for a query can't be `{}`", given.display());
                let help = if is_stored(&given) {
                    "for one value, write a tuple with a comma: `(x,)`"
                } else {
                    "write a tuple, a list, or a dict for names like `:name`"
                };
                self.diags.push(Diagnostic::new(message, args[0].value.span).with_help(help));
                Vec::new()
            }
        };
        for (i, ty) in types.iter().enumerate() {
            if is_stored(ty) || matches!(ty, Type::Var(_)) {
                continue;
            }
            let at = match &args[0].value.kind {
                ExprKind::Tuple(items) if items.len() == types.len() => items[i].span,
                _ => args[0].value.span,
            };
            let help = match ty.not_none() {
                Type::Class(c) if c == "pathlib__Path" => "write `str(path)`".to_string(),
                Type::Class(c) if c.starts_with("datetime__") => "write `x.isoformat()`".to_string(),
                Type::List(_) | Type::Dict(..) => "write `json.dumps(x)` to store it as text".to_string(),
                _ => "it stores `int`, `float`, `str`, `bytes`, `bool` and `None`".to_string(),
            };
            self.diags.push(Diagnostic::new(format!("SQLite can't store `{}`", ty.display()), at).with_help(help));
        }
        let _ = span;
        let value = Type::union(vec![Type::Int, Type::Float, Type::Str, Type::Bytes, Type::None]);
        Type::Tuple(vec![texts, Type::List(Box::new(value))])
    }

    /// Checks `row["name"]`, and `cursor.fetchone()[0]`, which fails if there is no row.
    pub(super) fn check_row_index(&mut self, expr: &Expr, value: &Expr, index: &Expr) -> Option<Type> {
        if !self.has_database() {
            return None;
        }
        if let Some(row) = self.only_row(value) {
            let index = Box::new(self.copy_expr(index));
            let new = self.new_expr(ExprKind::Index { value: Box::new(row), index }, expr.span);
            return Some(self.check_instead(expr.id, new, None));
        }
        if self.quiet_type(value) != Type::Class(ROW.to_string()) || self.quiet_type(index) != Type::Str {
            return None;
        }
        let (row, name) = (self.copy_expr(value), self.copy_expr(index));
        let call = self.method_call(row, "named", vec![name], expr.span);
        Some(self.check_instead(expr.id, call, None))
    }

    /// `cursor.one()` for `cursor.fetchone()`.
    fn only_row(&mut self, e: &Expr) -> Option<Expr> {
        let ExprKind::Call { callee, args } = &e.kind else { return None };
        let ExprKind::Attr { value, name } = &callee.kind else { return None };
        if name != "fetchone" || !args.is_empty() || self.quiet_type(value) != Type::Class(CURSOR.to_string()) {
            return None;
        }
        let cursor = self.copy_expr(value);
        Some(self.method_call(cursor, "one", Vec::new(), e.span))
    }

    /// The list of the values of `row`, for `a, b = row`.
    pub(super) fn values_of_row(&mut self, row: &Expr, ty: &Type) -> Option<Expr> {
        if !self.has_database() {
            return None;
        }
        let row = match self.only_row(row) {
            Some(row) => row,
            None if self.is_row(ty) => self.copy_expr(row),
            None => return None,
        };
        let span = row.span;
        Some(self.new_expr(ExprKind::Attr { value: Box::new(row), name: "values".to_string() }, span))
    }

    pub(super) fn is_row(&self, ty: &Type) -> bool {
        matches!(ty, Type::Class(c) if c == ROW)
    }

    /// Checks `dict(row)`, `tuple(row)` and `list(cursor)`.
    pub(super) fn check_of_rows(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Option<Type> {
        let [CallArg { name: None, value, .. }] = args else { return None };
        if !matches!(name, "dict" | "list" | "tuple") || !self.has_database() {
            return None;
        }
        let Type::Class(class) = self.quiet_type(value) else { return None };
        match name {
            "dict" if class == ROW => {
                let row = self.copy_expr(value);
                let call = self.method_call(row, "as_dict", Vec::new(), span);
                Some(self.check_instead(id, call, None))
            }
            "list" if class == CURSOR => {
                let cursor = self.copy_expr(value);
                let wanted = self.wanted_result.clone();
                let call = self.method_call(cursor, "fetchall", Vec::new(), span);
                Some(self.check_instead(id, call, wanted.as_ref()))
            }
            _ => None,
        }
    }

    /// Where a value of a database must have the type `expected`, it is read as one. If the
    /// database has something else, the program gets a `TypeError`.
    pub(super) fn as_column(&mut self, expr: &Expr, ty: &Type, expected: Option<&Type>) -> Option<Type> {
        if !self.has_database() || !is_database_value(&self.store.deep_resolve(ty)) {
            return None;
        }
        let expected = self.store.deep_resolve(expected?);
        if !is_column(&expected) || is_database_value(&expected) {
            return None;
        }
        let copy = self.copy_expr(expr);
        let call = self.hidden_call(SQL_AS, vec![copy]);
        Some(self.check_instead(expr.id, call, Some(&expected)))
    }

    /// The value for `row_factory`: `sqlite3.Row` is the only one that Rat has.
    pub(super) fn row_factory(&mut self, value: &Expr) -> Expr {
        let kind = match &value.kind {
            ExprKind::Name(n) if n == ROW => ExprKind::Bool(true),
            ExprKind::None => ExprKind::Bool(false),
            _ => {
                self.diags.push(
                    Diagnostic::new("`row_factory` can only be `sqlite3.Row` or None", value.span)
                        .with_help("a row then has names, and `dict(row)` makes a dict of it"),
                );
                ExprKind::Bool(false)
            }
        };
        self.new_expr(kind, value.span)
    }
}
