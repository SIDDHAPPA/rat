//! `name := value` inside an expression.
//!
//! While an expression is parsed, only the name stays in it and the value waits in `walrus`.
//! When the statement around it is complete, the value moves into an assignment in front of it:
//! `if (n := len(xs)) > 2:` becomes `n = len(xs)` and `if n > 2:`.

use super::*;
use crate::inherit::clone_stmt_fresh;
use crate::scope::COMP_MARK;

pub(super) struct Walrus {
    /// The name that stands in the expression.
    pub id: NodeId,
    pub span: Span,
    pub value: Expr,
}

/// A condition and what has to run in front of it. A condition with several of them, as in
/// `a and (n := b)`, is true if they all are, and stops at the first that isn't.
pub(super) type Level = (Vec<Stmt>, Expr);

fn no_place(span: Span) -> Diagnostic {
    Diagnostic::new("`:=` isn't supported in this place in Rat", span)
        .with_help("assign the variable on a line of its own, in front of this one")
}

fn is_name(e: &Expr, names: &[String]) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if names.contains(n))
}

fn rename(e: &mut Expr, from: &str, to: &str) {
    if let ExprKind::Name(n) = &mut e.kind {
        if n == from {
            *n = to.to_string();
        }
    }
    e.children_mut().into_iter().for_each(|c| rename(c, from, to));
}

impl Parser {
    /// `name := value`, if that is what comes next.
    pub(super) fn parse_walrus(&mut self) -> Result<Option<Expr>, Diagnostic> {
        if !matches!(self.peek_at(1), Some(TokenKind::ColonEq)) {
            return Ok(None);
        }
        let (name, name_span) = self.expect_ident("variable name")?;
        self.advance();
        let value = self.parse_expr()?;
        let span = name_span.merge(value.span);
        let id = self.fresh_id();
        self.walrus.push(Walrus { id, span, value });
        Ok(Some(Expr { id, kind: ExprKind::Name(name), span }))
    }

    pub(super) fn has_walrus(&self, e: &Expr) -> bool {
        if self.walrus.is_empty() {
            return false;
        }
        let mut found = false;
        e.walk(&mut |e| found |= self.walrus.iter().any(|w| w.id == e.id));
        found
    }

    /// The names that `:=` sets in `e`.
    fn walrus_names(&self, e: &Expr) -> Vec<String> {
        let mut names = Vec::new();
        e.walk(&mut |e| {
            if let (ExprKind::Name(n), Some(w)) = (&e.kind, self.walrus.iter().find(|w| w.id == e.id)) {
                names.push(n.clone());
                names.extend(self.walrus_names(&w.value));
            }
        });
        names
    }

    fn first_walrus(&self, e: &Expr) -> Span {
        let mut span = e.span;
        e.walk(&mut |e| {
            if let Some(w) = self.walrus.iter().find(|w| w.id == e.id) {
                span = w.span;
            }
        });
        span
    }

    /// Moves the assignments in `e` to `out`, with what is evaluated before them.
    pub(super) fn hoist(&mut self, e: &mut Expr, out: &mut Vec<Stmt>) -> Result<(), Diagnostic> {
        if !self.has_walrus(e) {
            return Ok(());
        }
        if let Some(i) = self.walrus.iter().position(|w| w.id == e.id) {
            let mut value = self.walrus.remove(i).value;
            self.hoist(&mut value, out)?;
            let target = self.again(e);
            out.push(self.plain_assign(target, value));
            return Ok(());
        }
        // The parts that are always evaluated, in that order.
        let always: Vec<&mut Expr> = match &mut e.kind {
            ExprKind::Binary { op: BinOp::And | BinOp::Or, left, .. } => vec![left],
            ExprKind::IfElse { cond, .. } => vec![cond],
            ExprKind::Compare { left, ops } => {
                std::iter::once(&mut **left).chain(ops.iter_mut().take(1).map(|(_, r)| r)).collect()
            }
            ExprKind::Lambda { .. } => Vec::new(),
            ExprKind::ListComp { iter, .. }
            | ExprKind::SetComp { iter, .. }
            | ExprKind::DictComp { iter, .. }
            | ExprKind::Generator { iter, .. } => vec![iter],
            _ => e.children_mut(),
        };
        let last = always.iter().rposition(|c| self.has_walrus(c));
        let mut parts = always;
        for i in 0..last.map_or(0, |l| l + 1) {
            self.hoist(parts[i], out)?;
            let later: Vec<String> = parts[i + 1..].iter().flat_map(|c| self.walrus_names(c)).collect();
            if Some(i) != last {
                self.keep_value(parts[i], &later, out);
            }
        }
        if self.has_walrus(e) {
            return Err(no_place(self.first_walrus(e)));
        }
        Ok(())
    }

    /// Works out `e` now, if doing that after the variables `later` are set could make a difference.
    fn keep_value(&mut self, e: &mut Expr, later: &[String], out: &mut Vec<Stmt>) {
        let is_later = is_name(e, later);
        match &mut e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) | ExprKind::Bytes(_) | ExprKind::Bool(_) | ExprKind::None => {}
            ExprKind::Lambda { .. } => {}
            ExprKind::Name(_) if !is_later => {}
            // `x.f` in `x.f(n := 1)` is a method.
            ExprKind::Attr { value, .. } => self.keep_value(value, later, out),
            ExprKind::Call { callee, args } if matches!(&callee.kind, ExprKind::Name(n) if n == STAR) => {
                self.keep_value(&mut args[0].value, later, out);
            }
            _ => {
                let hidden = self.hidden_var(e.span);
                let target = self.again(&hidden);
                let value = std::mem::replace(e, hidden);
                out.push(self.plain_assign(target, value));
            }
        }
    }

    /// Parses a statement, with the assignments that `:=` in it stands for in front.
    pub(super) fn hoisted(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<Stmt, Diagnostic>,
    ) -> Result<Stmt, Diagnostic> {
        let before = self.walrus.len();
        let mut stmt = parse(self)?;
        if self.walrus.len() == before {
            return Ok(stmt);
        }
        let exprs = match &mut stmt.kind {
            StmtKind::Assert { cond, .. } => vec![cond],
            StmtKind::Match { subject, .. } => vec![subject],
            StmtKind::If { .. } | StmtKind::While { .. } => Vec::new(),
            _ => stmt.own_exprs_mut(),
        };
        let mut out = Vec::new();
        for e in exprs {
            self.hoist(e, &mut out)?;
        }
        if self.walrus.len() > before {
            return Err(no_place(self.walrus[before].span));
        }
        out.push(stmt);
        let first = out.remove(0);
        out.append(&mut self.more_stmts);
        self.more_stmts = out;
        Ok(first)
    }

    fn both(&mut self, left: Expr, right: Expr) -> Expr {
        let span = left.span.merge(right.span);
        let kind = ExprKind::Binary { op: BinOp::And, left: Box::new(left), right: Box::new(right) };
        Expr { id: self.fresh_id(), kind, span }
    }

    pub(super) fn levels(&mut self, cond: Expr) -> Result<Vec<Level>, Diagnostic> {
        if !self.has_walrus(&cond) {
            return Ok(vec![(Vec::new(), cond)]);
        }
        let mut parts = Vec::new();
        let mut rest = cond;
        loop {
            match rest.kind {
                ExprKind::Binary { op: BinOp::And, left, right } => {
                    parts.push(*right);
                    rest = *left;
                }
                _ => {
                    parts.push(rest);
                    break;
                }
            }
        }
        let mut levels: Vec<Level> = Vec::new();
        for mut part in parts.into_iter().rev() {
            if self.has_walrus(&part) {
                let mut before = Vec::new();
                self.hoist(&mut part, &mut before)?;
                levels.push((before, part));
            } else if let Some((before, cond)) = levels.pop() {
                let cond = self.both(cond, part);
                levels.push((before, cond));
            } else {
                levels.push((Vec::new(), part));
            }
        }
        Ok(levels)
    }

    fn copy_block(&mut self, stmts: &[Stmt], span: Span) -> Result<Vec<Stmt>, Diagnostic> {
        let has_function = |s: &Stmt| {
            self.inner.iter().any(|(id, _)| *id == s.id) || self.inner_classes.iter().any(|c| c.id == s.id)
        };
        fn any(stmts: &[Stmt], test: &dyn Fn(&Stmt) -> bool) -> bool {
            stmts.iter().any(|s| test(s) || s.blocks().into_iter().any(|b| any(b, test)))
        }
        if any(stmts, &has_function) {
            return Err(no_place(span));
        }
        Ok(stmts.iter().map(|s| clone_stmt_fresh(s, &mut self.next_id)).collect())
    }

    /// `if` with a condition in several levels.
    pub(super) fn nested_if(
        &mut self,
        levels: Vec<Level>,
        body: Vec<Stmt>,
        otherwise: Option<Vec<Stmt>>,
        span: Span,
    ) -> Result<Vec<Stmt>, Diagnostic> {
        let count = levels.len();
        let mut inside = body;
        for (i, (mut before, cond)) in levels.into_iter().enumerate().rev() {
            let else_body = match &otherwise {
                Some(b) if i + 1 < count => Some(self.copy_block(b, cond.span)?),
                other => other.clone(),
            };
            let kind = StmtKind::If { branches: vec![(cond, inside)], else_body };
            before.push(Stmt { id: self.fresh_id(), kind, span });
            inside = before;
        }
        Ok(inside)
    }

    /// `if` and `elif`s, where the conditions may have several levels.
    pub(super) fn build_if(
        &mut self,
        mut branches: std::vec::IntoIter<(Vec<Level>, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
        span: Span,
    ) -> Result<Vec<Stmt>, Diagnostic> {
        let Some((mut levels, body)) = branches.next() else {
            return Ok(else_body.unwrap_or_default());
        };
        let is_plain = |b: &(Vec<Level>, Vec<Stmt>)| matches!(&b.0[..], [(before, _)] if before.is_empty());
        if levels.len() > 1 {
            let has_more = branches.len() > 0 || else_body.is_some();
            let otherwise = self.build_if(branches, else_body, span)?;
            return self.nested_if(levels, body, has_more.then_some(otherwise), span);
        }
        let (mut out, cond) = levels.remove(0);
        let mut plain = vec![(cond, body)];
        while branches.as_slice().first().is_some_and(is_plain) {
            let (mut levels, body) = branches.next().unwrap();
            plain.push((levels.remove(0).1, body));
        }
        let else_body = match branches.len() {
            0 => else_body,
            _ => Some(self.build_if(branches, else_body, span)?),
        };
        let kind = StmtKind::If { branches: plain, else_body };
        out.push(Stmt { id: self.fresh_id(), kind, span });
        Ok(out)
    }

    /// Turns `if (y := f(x)) > 0` in a comprehension into `for y in [f(x)] if y > 0`.
    pub(super) fn comp_condition(&mut self, cond: Expr, clauses: &mut Vec<Clause>) -> Result<(), Diagnostic> {
        for (before, cond) in self.levels(cond)? {
            self.comp_assignments(before, clauses)?;
            let last = clauses.last_mut().unwrap().2.take();
            let cond = match last {
                None => cond,
                Some(last) => self.both(last, cond),
            };
            clauses.last_mut().unwrap().2 = Some(cond);
        }
        Ok(())
    }

    pub(super) fn comp_assignments(
        &mut self,
        stmts: Vec<Stmt>,
        clauses: &mut Vec<Clause>,
    ) -> Result<(), Diagnostic> {
        for s in stmts {
            let StmtKind::Assign { target, value, .. } = s.kind else {
                unreachable!("only assignments are hoisted");
            };
            let ExprKind::Name(name) = target.kind else {
                unreachable!("only names are set with `:=`");
            };
            let mut uses_itself = false;
            value.walk(&mut |e| uses_itself |= is_name(e, std::slice::from_ref(&name)));
            if uses_itself {
                let message = format!("`{}` can't be set from its own value in a comprehension", name);
                return Err(Diagnostic::new(message, s.span).with_help("use a `for` loop"));
            }
            if !name.starts_with(CHAIN_NAME) {
                self.comp_names.push((name.clone(), s.span));
            }
            let span = value.span;
            let one = Expr { id: self.fresh_id(), kind: ExprKind::List(vec![value]), span };
            clauses.push((ForTarget::Name(name, target.id, target.span), one, None));
        }
        Ok(())
    }

    /// Gives the variables that `:=` set in a comprehension names of their own.
    pub(super) fn rename_comp_names(&mut self, from: usize, elt: &mut Expr, clauses: &mut [Clause]) {
        for i in from..self.comp_names.len() {
            let old = self.comp_names[i].0.clone();
            let new = format!("{}{}{}", old, COMP_MARK, self.fresh_id().0);
            rename(elt, &old, &new);
            for (target, iter, cond) in clauses.iter_mut() {
                if let ForTarget::Name(n, _, _) = target {
                    if *n == old {
                        *n = new.clone();
                    }
                }
                rename(iter, &old, &new);
                cond.iter_mut().for_each(|c| rename(c, &old, &new));
            }
        }
    }

    /// In Python, a variable set with `:=` in a comprehension belongs to the function around it.
    pub(super) fn check_comp_names<'s>(
        &mut self,
        from: usize,
        stmts: impl Iterator<Item = &'s Stmt> + Clone,
    ) -> Result<(), Diagnostic> {
        fn uses(s: &Stmt, name: &str) -> bool {
            let mut found = false;
            crate::constants::assigned_names(s, &mut |n| found |= n == name);
            for e in s.own_exprs() {
                e.walk(&mut |e| found |= matches!(&e.kind, ExprKind::Name(n) if n == name));
            }
            found || s.blocks().into_iter().flatten().any(|s| uses(s, name))
        }
        for (name, span) in self.comp_names.split_off(from) {
            if stmts.clone().any(|s| uses(s, &name)) {
                let message = format!("`{}` is also used outside of this comprehension", name);
                return Err(Diagnostic::new(message, span)
                    .with_help("use another name, or a `for` loop if you need its last value"));
            }
        }
        Ok(())
    }
}
