use crate::ast::*;
use crate::check::aliases::{each_stmt, simple_root};
use crate::check::changes::{field_path, is_inside};
use crate::check::shared::Writes;
use crate::check::{AttrKind, CallKind, ParamMode};
use crate::codegen::expr::{literal_index, tuple_position};
use crate::codegen::giving::{Guard, Guarded, How, Waiting};
use crate::codegen::{Codegen, FnCtx, Frame};
use crate::parser::YIELD;
use crate::scope::is_global;
use crate::types::{big_ints, escape_rust_ident, escape_rust_type_name, Type};

impl<'a> Codegen<'a> {
    /// How to run `body` so that its exceptions are caught: the code before and after it.
    fn protect(&self, body: &[Stmt], ctx: &FnCtx) -> (String, &'static str) {
        if ctx.is_async && self.contains_wait(body, ctx) {
            ("rat_try_async(async {".to_string(), "}).await")
        } else {
            (format!("rat_try(|| -> RatFlow<{}> {{", self.rt(&ctx.ret_ty)), "})")
        }
    }

    /// Does `body` wait for something that lets other tasks run?
    fn contains_wait(&self, body: &[Stmt], ctx: &FnCtx) -> bool {
        let mut found = false;
        walk_stmts(body, &mut |e| {
            let call = self.typed.call_info.get(&e.id).map(|c| &c.kind);
            found |= match call {
                Some(CallKind::Builtin(f)) if f == YIELD => true,
                Some(CallKind::Builtin(f)) if f == "sleep_ms" => ctx.yields.is_none(),
                _ => matches!(e.kind, ExprKind::Await(_)) && ctx.yields.is_none(),
            };
        });
        found
    }

    pub(super) fn in_try_closure(&self) -> bool {
        self.frames.contains(&Frame::TryClosure)
    }

    fn emit_return_val(&mut self, val: &str, is_async: bool) {
        if self.in_try_closure() {
            self.line(&format!("return RatFlow::Return({});", val));
        } else if self.returns_err {
            self.line(&format!("return Ok({});", val));
        } else if is_async {
            self.line(&format!("break 'rat_body {};", val));
        } else {
            self.line(&format!("return {};", val));
        }
    }

    fn emit_break(&mut self) {
        match self.frames.last() {
            Some(Frame::TryClosure) => self.line("return RatFlow::Break;"),
            _ => self.line("break;"),
        }
    }

    fn emit_continue(&mut self) {
        match self.frames.last() {
            Some(Frame::TryClosure) => self.line("return RatFlow::Continue;"),
            _ => self.line("continue;"),
        }
    }

    pub fn emit_block(&mut self, stmts: &[Stmt], ctx: &FnCtx) {
        let mut stored = Vec::new();
        let borrowed = self.borrowed.clone();
        for (i, s) in stmts.iter().enumerate() {
            if let Some(guard) = self.guard().filter(|g| g.start == s.id && self.guarded.is_none()) {
                self.emit_guarded(&guard, &stmts[i..], ctx);
                break;
            }
            if self.emit_borrow(s, &stmts[i + 1..], ctx) {
                continue;
            }
            let delayed = self.delayed(s);
            if delayed.iter().all(|d| d.is_lent) {
                self.emit_storing(s, &mut stored, ctx);
            }
            for d in delayed {
                let ExprKind::Name(name) = &d.param.kind else {
                    continue;
                };
                let param = self.emit_raw_ref(&d.param, ctx);
                let field = self.emit_raw_ref(&d.field, ctx);
                if d.is_lent {
                    self.line(&format!("*({}) = std::mem::take({});", param, field));
                }
                // Until it is stored, reads of the parameter must not move it.
                let place = self.emit_place_name(name, ctx);
                self.stored_params.insert(name.clone(), place);
                let mut lines = vec![format!("*({}) = std::mem::take({});", field, param)];
                if let Some(flag) = self.guarded.as_ref().and_then(|g| g.moved.get(&s.id)) {
                    lines.push(format!("{} = true;", flag));
                }
                self.waiting.push(Waiting { after: d.after, param: name.clone(), lines });
            }
            let (now, later): (Vec<_>, Vec<_>) =
                std::mem::take(&mut self.waiting).into_iter().partition(|w| w.after == s.id);
            self.waiting = later;
            for w in now {
                self.stored_params.remove(&w.param);
                w.lines.iter().for_each(|l| self.line(l));
            }
            if let Some((from, to)) = self.put_back(s) {
                self.emit_put_back(&from, &to, &stmts[i + 1..], ctx);
                break;
            }
        }
        for param in stored {
            self.stored_params.remove(&param);
        }
        self.borrowed = borrowed;
    }

    /// Makes the name in `row = grid[i]` a reference instead of a copy, if that is possible.
    fn emit_borrow(&mut self, s: &Stmt, scope: &[Stmt], ctx: &FnCtx) -> bool {
        let StmtKind::Assign { target, value, .. } = &s.kind else { return false };
        let ExprKind::Name(name) = &target.kind else { return false };
        if self.debugs || !self.typed.borrows.contains(&s.id) {
            return false;
        }
        let Some(root) = simple_root(value, self.typed) else { return false };
        // Nothing may move the variable, or a part of it, to another place meanwhile.
        let mut is_moved = self.is_taken(value) || self.put_back(s).is_some() || !self.waiting.is_empty() || self.guard().is_some();
        each_stmt(std::slice::from_ref(s), &mut |s| is_moved |= !self.delayed(s).is_empty() || !self.stored(s).is_empty());
        each_stmt(scope, &mut |s| is_moved |= !self.delayed(s).is_empty() || !self.stored(s).is_empty());
        walk_stmts(scope, &mut |e| {
            let is_given = matches!(e.kind, ExprKind::Call { .. }) && self.given_param(e.id).is_some();
            let is_part = simple_root(e, self.typed) == Some(root) || is_given;
            is_moved |= is_part && (is_given || self.typed.moved_nodes.contains(&e.id) || self.is_taken(e));
        });
        if is_moved {
            return false;
        }
        self.emit_line_number(s);
        let number = self.fresh_tmp();
        let outer = self.borrowed.get(root).cloned();
        if is_global(root) {
            // Holds the value that the variable has now.
            self.line(&format!("let {}_all = {}.get();", number, escape_rust_ident(root)));
            self.borrowed.insert(root.to_string(), format!("(*{}_all)", number));
        }
        let place = self.emit_ref(value, ctx);
        self.line(&format!("let {} = {};", number, place));
        if is_global(root) {
            match outer {
                Some(p) => drop(self.borrowed.insert(root.to_string(), p)),
                None => drop(self.borrowed.remove(root)),
            }
        }
        self.borrowed.insert(name.clone(), format!("(*{})", number));
        true
    }

    /// Emits `s`, and notes what it stores.
    fn emit_storing(&mut self, s: &Stmt, stored: &mut Vec<String>, ctx: &FnCtx) {
        self.emit_saves(s, ctx);
        self.emit_stmt(s, ctx);
        // Other versions of the function have other variables.
        self.noted_order = None;
        if self.delayed(s).is_empty() {
            if let Some(flag) = self.guarded.as_ref().and_then(|g| g.moved.get(&s.id)) {
                self.line(&format!("{} = true;", flag));
            }
        }
        for (param, field) in self.stored(s) {
            let place = self.emit_place(&field, ctx);
            self.stored_params.insert(param.clone(), place);
            stored.push(param);
        }
    }

    /// A reference to the place `e` as it is declared, whatever is known about its value.
    fn emit_raw_ref(&mut self, e: &Expr, ctx: &FnCtx) -> String {
        self.lent_raw = Some(e.id);
        let place = self.emit_mut_ref(e, ctx);
        self.lent_raw = None;
        place
    }

    /// Saves what `s` may change in a value that has to be given back after an exception.
    fn emit_saves(&mut self, s: &Stmt, ctx: &FnCtx) {
        let saves = self.guarded.as_ref().and_then(|g| g.saves.get(&s.id)).cloned();
        for (flag, old, save, is_moved) in saves.unwrap_or_default() {
            let place = self.emit_raw_ref(&save.place, ctx);
            if let (How::Order, StmtKind::Expr(call)) = (save.how, &s.kind) {
                self.noted_order = Some((call.id, old.clone()));
            }
            let value = if save.how == How::Len {
                format!("(*({})).len()", place)
            } else if save.how == How::Order {
                format!("RatOrder::new((*({})).len())", place)
            } else if is_moved {
                format!("std::mem::take({})", place)
            } else {
                format!("(*({})).clone()", place)
            };
            self.line(&format!("if {} && {}.is_none() {{ {} = Some({}); }}", flag, old, old, value));
        }
    }

    /// Runs the statements of an `__init__` that is lent a parameter. After an exception, moves
    /// the parameter back out of the object, which nobody gets.
    fn emit_guarded(&mut self, guard: &Guard, stmts: &[Stmt], ctx: &FnCtx) {
        let mut guarded = Guarded::default();
        // What to do after an exception, and otherwise.
        let mut undo = Vec::new();
        let mut done = Vec::new();
        let to = self.emit_raw_ref(&guard.param, ctx);
        if guard.stores.iter().any(|s| s.is_lent) {
            self.line("let mut __rat_undo = None;");
        }
        for store in &guard.stores {
            let flag = self.fresh_tmp();
            self.line(&format!("let mut {} = false;", flag));
            let mut restore = String::new();
            for save in &store.saves {
                let old = self.fresh_tmp();
                self.line(&format!("let mut {} = None;", old));
                for (stmt, is_moved) in &save.at {
                    let entry = (flag.clone(), old.clone(), save.clone(), *is_moved);
                    guarded.saves.entry(*stmt).or_default().push(entry);
                }
                let place = self.emit_raw_ref(&save.place, ctx);
                let back = match save.how {
                    How::Len => format!("(*({})).truncate(__rat_v)", place),
                    How::Order => format!("__rat_v.restore({})", place),
                    How::Copy => format!("*({}) = __rat_v", place),
                };
                restore.push_str(&format!("if let Some(__rat_v) = {} {{ {}; }} ", old, back));
            }
            let (is_moved, value) = match &store.field {
                Some(field) => {
                    let from = self.emit_raw_ref(field, ctx);
                    (flag.clone(), format!("std::mem::take({})", from))
                }
                None => {
                    ("let Some(__rat_f) = __rat_undo.take()".to_string(), "__rat_f(&mut (*self))".to_string())
                }
            };
            undo.push(format!("if {} {{ {}*({}) = {}; }}", is_moved, restore, to, value));
            if guard.gives_undo {
                let body = format!("{}{}", restore, value).replace("(*self)", "(*__rat_obj)");
                done.push(format!(
                    "if {} {{ *__rat_out = Some(std::boxed::Box::new(move |__rat_obj: &mut Self| {{ {} }})); }}",
                    is_moved, body
                ));
            }
            guarded.moved.insert(store.stmt, flag);
        }
        self.guarded = Some(guarded);
        let result = self.emit_caught(stmts, ctx);
        self.guarded = None;
        self.emit_after_caught(&result, &undo, &done);
    }

    /// Runs `stmts` in a closure that catches exceptions. Gives the name of the result.
    fn emit_caught(&mut self, stmts: &[Stmt], ctx: &FnCtx) -> String {
        let result = self.fresh_tmp();
        let ret = self.rt(&ctx.ret_ty);
        self.line(&format!("let {} = rat_try(|| -> RatFlow<{}> {{", result, ret));
        self.indent += 1;
        self.frames.push(Frame::TryClosure);
        self.last_loc = ("", 0);
        self.emit_block(stmts, ctx);
        self.frames.pop();
        self.line("RatFlow::Normal");
        self.indent -= 1;
        self.line("});");
        result
    }

    /// Goes on after `emit_caught`. Runs `undo` if there was an exception, and raises it again.
    /// Runs `done` otherwise.
    fn emit_after_caught(&mut self, result: &str, undo: &[String], done: &[String]) {
        self.line(&format!("match {} {{", result));
        self.indent += 1;
        self.line("Ok(RatFlow::Normal) => {");
        done.iter().for_each(|l| self.line(l));
        self.line("}");
        self.line("Ok(RatFlow::Return(__rat_v)) => {");
        self.indent += 1;
        done.iter().for_each(|l| self.line(l));
        self.emit_return_val("__rat_v", false);
        self.indent -= 1;
        self.line("}");
        self.line("Ok(RatFlow::Raise(__rat_p)) | Err(__rat_p) => {");
        self.indent += 1;
        undo.iter().for_each(|l| self.line(l));
        self.line(&self.raise_payload("__rat_p"));
        self.indent -= 1;
        self.line("}");
        self.line("_ => unreachable!(),");
        self.indent -= 1;
        self.line("}");
        self.last_loc = ("", 0);
    }

    /// Runs `rest`, and copies `from` to `to` if there is an exception.
    fn emit_put_back(&mut self, from: &Expr, to: &Expr, rest: &[Stmt], ctx: &FnCtx) {
        self.kept_var = field_path(from).and_then(|p| p.split('.').next().map(str::to_string));
        let result = self.emit_caught(rest, ctx);
        self.kept_var = None;
        let source = self.emit_raw_ref(from, ctx);
        let place = self.emit_raw_ref(to, ctx);
        let undo = if self.declared_type(from) == self.declared_type(to) {
            vec![format!("let __rat_v = (*({})).clone();", source), format!("*({}) = __rat_v;", place)]
        } else {
            let is_boxed = self.typed.is_boxed(&self.declared_type(to));
            vec![
                format!("if let Some(__rat_v) = (*({})).clone() {{", source),
                format!("    *({}) = {}__rat_v;", place, if is_boxed { "*" } else { "" }),
                "}".to_string(),
            ]
        };
        self.emit_after_caught(&result, &undo, &[]);
    }

    /// Code that sets the line of `stmt` as the one that is running.
    fn line_marker(&self, stmt: &Stmt) -> String {
        let place = self.source_map.map(|map| (map.get(stmt.span.file).0, stmt.span.line));
        match place {
            Some((file, line)) if !file.is_empty() && line > 0 => format!("rat_set_loc({:?}, {});", file, line),
            _ => String::new(),
        }
    }

    pub fn emit_stmt(&mut self, stmt: &Stmt, ctx: &FnCtx) {
        // The debugger doesn't stop at the imports of modules.
        if stmt.span.file == 0 || !crate::constants::is_python_import(stmt) {
            self.emit_debug_line(stmt);
        }
        self.emit_stmt_code(stmt, ctx);
        self.emit_debug_set(stmt);
        if !matches!(stmt.kind, StmtKind::Assign { .. } | StmtKind::AugAssign { .. } | StmtKind::Expr(_)) {
            self.debug_starts_with([]);
        }
    }

    fn emit_line_number(&mut self, stmt: &Stmt) {
        let Some(map) = self.source_map else { return };
        let (filename, _) = map.get(stmt.span.file);
        let line = stmt.span.line;
        if !filename.is_empty() && line > 0 && self.last_loc != (filename, line) {
            self.line(&format!("rat_set_loc({:?}, {});", filename, line));
            self.last_loc = (filename, line);
        }
    }

    fn emit_stmt_code(&mut self, stmt: &Stmt, ctx: &FnCtx) {
        let skip_loc = self.in_constant
            || matches!(&stmt.kind, StmtKind::Pass)
            || matches!(&stmt.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)));
        if !skip_loc {
            self.emit_line_number(stmt);
        }
        match &stmt.kind {
            StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
            StmtKind::Break => self.emit_break(),
            StmtKind::Continue => self.emit_continue(),
            StmtKind::Expr(e) => {
                if matches!(e.kind, ExprKind::Str(_)) {
                    // Docstring
                    return;
                }
                let s = self.emit_expr_val(e, ctx);
                self.line(&format!("{};", s));
            }
            StmtKind::Return(opt) => {
                let lines: Vec<String> = self.waiting.iter().flat_map(|w| w.lines.clone()).collect();
                lines.iter().for_each(|l| self.line(l));
                if let Some(e) = opt {
                    let v = match ctx.gives_self {
                        true => "self".to_string(),
                        false => self.emit_value_coerced(e, Some(&ctx.ret_ty), ctx),
                    };
                    self.emit_return_val(&v, ctx.is_async);
                } else if self.in_try_closure() {
                    self.line("return RatFlow::Return(());");
                } else if self.returns_err {
                    self.line("return Ok(());");
                } else if ctx.is_async {
                    self.line("break 'rat_body ();");
                } else {
                    self.line("return;");
                }
            }
            StmtKind::Raise(opt, cause) => match opt {
                None => {
                    if let Some(ev) = self.exc_var_stack.last().cloned() {
                        self.line(&format!("{};", self.raise_again(&ev)));
                    } else {
                        self.line(&format!("{};", self.raise_new("RuntimeError", "String::new()")));
                    }
                }
                Some(e) => match &e.kind {
                    ExprKind::Name(n) if self.typed.is_plain_exception(n) => {
                        self.emit_cause(cause.as_ref(), ctx);
                        self.line(&format!("{};", self.raise_new(n, "String::new()")));
                    }
                    ExprKind::Call { callee, args } if self.is_plain_message(callee, args) => {
                        let ExprKind::Name(kind) = &callee.kind else { unreachable!() };
                        let msg = match args.first() {
                            Some(a) => {
                                let text = self.emit_expr_val(&a.value, ctx);
                                // As in Python, a `KeyError` shows the key itself.
                                match self.typed.is_exception_below(kind, "KeyError") {
                                    true => format!("rat_repr_str(&{})", text),
                                    false => text,
                                }
                            }
                            None => "String::new()".to_string(),
                        };
                        let msg = if matches!(cause, Some(Expr { kind: ExprKind::Call { .. }, .. })) {
                            let first = self.fresh_tmp();
                            self.line(&format!("let {} = {};", first, msg));
                            self.emit_cause(cause.as_ref(), ctx);
                            first
                        } else {
                            msg
                        };
                        self.line(&format!("{};", self.raise_new(kind, &msg)));
                    }
                    _ => {
                        let is_new = matches!(e.kind, ExprKind::Call { .. });
                        let value = self.emit_expr_val(e, ctx);
                        let value = self.coerce(value, &self.node_type(e), &Type::Exception);
                        let exc = self.fresh_tmp();
                        self.line(&format!("let mut {}: RatException = {};", exc, value));
                        self.emit_cause(cause.as_ref(), ctx);
                        if let (true, Some(map)) = (is_new, self.source_map) {
                            // The line of the `raise`, not one in `__init__`.
                            let (file, line) = (map.get(stmt.span.file).0, stmt.span.line);
                            self.line(&format!("({0}.file, {0}.line) = ({1:?}, {2});", exc, file, line));
                        }
                        self.line(&format!("{};", self.raise_again(&exc)));
                    }
                },
            },
            StmtKind::Assert { cond, msg } => {
                let cs = self.emit_truthy(cond, ctx);
                let m = if let Some(me) = msg {
                    self.emit_expr_val(me, ctx)
                } else {
                    "String::new()".to_string()
                };
                self.line(&format!(
                    "if !({}) {{ {}; }}",
                    cs,
                    self.raise_new("AssertionError", &m)
                ));
            }
            StmtKind::Delete(targets) => {
                for t in targets {
                    if let ExprKind::Index { value, index } = &t.kind {
                        let vt = self
                            .typed
                            .node_types
                            .get(&value.id)
                            .cloned()
                            .unwrap_or(Type::Unknown);
                        let idx_val = self.emit_expr_val(index, ctx);
                        let idx_tmp = self.fresh_tmp();
                        self.line(&format!("let {} = {};", idx_tmp, idx_val));
                        let mr = self.emit_mut_ref(value, ctx);
                        match vt {
                            Type::Dict(_, _) => {
                                let args = format!("{}, &{}", mr, idx_tmp);
                                let del = self.emit_checked(t.id, "rat_dict_del", &args);
                                self.line(&format!("{};", del));
                            }
                            _ => {
                                let args = format!("{}, {}", mr, idx_tmp);
                                let del = self.emit_checked(t.id, "rat_list_del", &args);
                                self.line(&format!("{};", del));
                            }
                        }
                    }
                }
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                self.emit_try(body, handlers, else_body.as_deref(), finally_body.as_deref(), ctx);
            }
            StmtKind::Match { subject, arms } => {
                self.emit_match(subject, arms, ctx);
            }
            StmtKind::With {
                ctx_expr,
                var,
                body,
            } => {
                self.emit_with(ctx_expr, var.as_ref(), body, ctx);
            }
            StmtKind::Assign { target, value, .. } => {
                self.emit_assign(target, value, ctx);
            }
            StmtKind::AugAssign { target, op, value } => {
                self.emit_aug_assign(target, *op, value, ctx);
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                if branches.len() == 1
                    && else_body.is_none()
                    && is_name_main_guard(&branches[0].0)
                {
                    if !self.is_test {
                        self.emit_block(&branches[0].1, ctx);
                    }
                    return;
                }
                for (i, (cond, body)) in branches.iter().enumerate() {
                    let cs = self.emit_truthy(cond, ctx);
                    if i == 0 {
                        self.line(&format!("if {} {{", cs));
                    } else {
                        self.line(&format!("}} else if {} {{", cs));
                    }
                    self.indent += 1;
                    self.last_loc = ("", 0);
                    self.emit_block(body, ctx);
                    self.indent -= 1;
                }
                if let Some(eb) = else_body {
                    self.line("} else {");
                    self.indent += 1;
                    self.last_loc = ("", 0);
                    self.emit_block(eb, ctx);
                    self.indent -= 1;
                }
                self.line("}");
                self.last_loc = ("", 0);
            }
            StmtKind::While { cond, body } => {
                let cs = self.emit_truthy(cond, ctx);
                self.line(&format!("while {} {{", cs));
                self.indent += 1;
                self.last_loc = ("", 0);
                self.frames.push(Frame::Loop);
                self.emit_block(body, ctx);
                self.frames.pop();
                self.indent -= 1;
                self.line("}");
                self.last_loc = ("", 0);
            }
            StmtKind::For { target, iter, body } => {
                // Some loops look at the items one by one.
                let during = self.changes_in_loop(iter, body);
                let outer = std::mem::replace(&mut self.during, during);
                let (it_expr, char_at) = match self.emit_char_loop(target, iter, ctx) {
                    Some((items, at)) => (items, Some(at)),
                    None => (self.emit_for_iter(iter, ctx), None),
                };
                self.during = outer;
                let it_var = self.fresh_tmp();
                match self.resized_in_loop(iter, body) {
                    Some(source) => {
                        let line = self.line_marker(stmt);
                        self.emit_watched_loop(source, &it_expr, &it_var, &line, ctx);
                    }
                    None => {
                        self.line(&format!("for {} in {} {{", it_var, it_expr));
                        self.indent += 1;
                    }
                }
                self.last_loc = ("", 0);
                match target {
                    ForTarget::Name(n, _, _) if char_at.is_some() => {
                        self.line(&format!("rat_put_char(&mut {}, {}.0);", self.bind_place(n), it_var));
                    }
                    ForTarget::Name(n, _, _) => {
                        self.line(&format!("{} = {};", self.bind_place(n), it_var));
                    }
                    ForTarget::Tuple(items) => {
                        for (i, (n, _, _)) in items.iter().enumerate() {
                            if char_at == Some(i) {
                                self.line(&format!("rat_put_char(&mut {}, {}.{});", self.bind_place(n), it_var, i));
                                continue;
                            }
                            self.line(&format!("{} = {}.{};", self.bind_place(n), it_var, i));
                        }
                    }
                }
                self.frames.push(Frame::Loop);
                match target {
                    ForTarget::Name(n, _, _) => self.debug_starts_with([n.clone()]),
                    ForTarget::Tuple(items) => self.debug_starts_with(items.iter().map(|(n, _, _)| n.clone())),
                }
                self.emit_block(body, ctx);
                self.frames.pop();
                self.indent -= 1;
                self.line("}");
                self.last_loc = ("", 0);
            }
        }
    }

    fn emit_try(
        &mut self,
        body: &[Stmt],
        handlers: &[ExceptHandler],
        else_body: Option<&[Stmt]>,
        finally_body: Option<&[Stmt]>,
        ctx: &FnCtx,
    ) {
        let r_var = self.fresh_tmp();
        let e_var = self.fresh_tmp();
        let ret_r = self.rt(&ctx.ret_ty);

        self.line("{");
        self.indent += 1;

        // Run try body inside catch_unwind closure.
        let (open, close) = self.protect(body, ctx);
        self.line(&format!("let {}: Result<RatFlow<{}>, RatPayload> = {}", r_var, ret_r, open));
        self.indent += 1;
        if self.debugs {
            self.line("let _in_try = RatInTry::new();");
        }
        self.frames.push(Frame::TryClosure);
        self.emit_block(body, ctx);
        self.frames.pop();
        self.line("RatFlow::Normal");
        self.indent -= 1;
        self.line(&format!("{};", close));

        // Match result to run else or except handlers.
        self.line(&format!(
            "let {}: Result<RatFlow<{}>, RatPayload> = match {} {{",
            r_var, ret_r, r_var
        ));
        self.indent += 1;

        if let Some(eb) = else_body {
            let (open, close) = self.protect(eb, ctx);
            self.line(&format!("Ok(RatFlow::Normal) => {}", open));
            self.indent += 1;
            self.frames.push(Frame::TryClosure);
            self.emit_block(eb, ctx);
            self.frames.pop();
            self.line("RatFlow::Normal");
            self.indent -= 1;
            self.line(&format!("{},", close));
        } else {
            self.line("Ok(RatFlow::Normal) => Ok(RatFlow::Normal),");
        }
        self.line("Ok(__rat_f) => Ok(__rat_f),");
        self.line("Err(__rat_p) => {");
        self.indent += 1;
        self.line(&format!("let {} = rat_exc_from_payload(__rat_p);", e_var));
        if handlers.is_empty() {
            self.line(&format!("Err(Box::new({}) as RatPayload)", e_var));
        } else {
            let mut has_bare = false;
            for (hi, h) in handlers.iter().enumerate() {
                if h.types.is_empty() {
                    has_bare = true;
                    if hi == 0 {
                        self.line("{");
                    } else {
                        self.line("} else {");
                    }
                } else {
                    let type_lits: Vec<String> =
                        h.types.iter().map(|(t, _)| format!("{:?}", t)).collect();
                    let cond = format!("rat_exc_matches(&{}, &[{}])", e_var, type_lits.join(", "));
                    if hi == 0 {
                        self.line(&format!("if {} {{", cond));
                    } else {
                        self.line(&format!("}} else if {} {{", cond));
                    }
                }
                self.indent += 1;
                let mut caught = format!("{}.clone()", e_var);
                if let Some((n, _, _)) = &h.name {
                    let place = self.bind_place(n);
                    if let Some(from) = self.caught_class(h) {
                        // `raise` raises the object with the changes that were made to it.
                        caught = format!("{}.again({}.clone())", e_var, place);
                        self.line(&format!("{} = {}(&{});", place, from, e_var));
                    } else {
                        self.line(&format!("{} = {}.clone();", place, e_var));
                    }
                }
                let (open, close) = self.protect(&h.body, ctx);
                self.line(&open);
                self.indent += 1;
                self.frames.push(Frame::TryClosure);
                self.exc_var_stack.push(caught);
                self.debug_starts_with(h.name.as_ref().map(|(n, ..)| n.clone()));
                self.emit_block(&h.body, ctx);
                self.exc_var_stack.pop();
                self.frames.pop();
                self.line("RatFlow::Normal");
                self.indent -= 1;
                self.line(close);
                self.indent -= 1;
            }
            if has_bare {
                self.line("}");
            } else {
                self.line("} else {");
                self.indent += 1;
                self.line(&format!("Err(Box::new({}) as RatPayload)", e_var));
                self.indent -= 1;
                self.line("}");
            }
        }
        self.indent -= 1;
        self.line("}");

        self.indent -= 1;
        self.line("};");

        // Run finally inline before propagating control flow or uncaught errors.
        if let Some(fb) = finally_body {
            self.emit_block(fb, ctx);
        }

        let has_enclosing_loop_or_try = !self.frames.is_empty();
        self.line(&format!("match {} {{", r_var));
        self.indent += 1;
        self.line("Ok(RatFlow::Normal) => {},");
        if self.in_try_closure() {
            self.line("Ok(RatFlow::Return(__rat_v)) => return RatFlow::Return(__rat_v),");
        } else if self.returns_err {
            self.line("Ok(RatFlow::Return(__rat_v)) => return Ok(__rat_v),");
        } else {
            self.line("Ok(RatFlow::Return(__rat_v)) => return __rat_v,");
        }
        if has_enclosing_loop_or_try {
            match self.frames.last() {
                Some(Frame::TryClosure) => {
                    self.line("Ok(RatFlow::Break) => return RatFlow::Break,");
                    self.line("Ok(RatFlow::Continue) => return RatFlow::Continue,");
                }
                Some(Frame::Loop) => {
                    self.line("Ok(RatFlow::Break) => break,");
                    self.line("Ok(RatFlow::Continue) => continue,");
                }
                None => {}
            }
        } else {
            self.line("Ok(RatFlow::Break) | Ok(RatFlow::Continue) => unreachable!(),");
        }
        self.line("Ok(RatFlow::Raise(__rat_p)) | Err(__rat_p) => {");
        self.line(&format!("    {}", self.raise_payload("__rat_p")));
        self.line("}");
        self.indent -= 1;
        self.line("}");

        self.indent -= 1;
        self.line("};");
        self.last_loc = ("", 0);
    }

    /// What a loop may change in shared objects while it still needs `iter`.
    fn changes_in_loop(&self, iter: &Expr, body: &[Stmt]) -> Writes {
        let mut out = Writes::default();
        // The others are read before the loop starts.
        let is_done = matches!(self.node_type(iter), Type::Range | Type::List(_) | Type::Set(_) | Type::Dict(..) | Type::File | Type::BinaryFile | Type::Bytes);
        if self.typed.shared.is_empty() || is_done {
            return out;
        }
        body.iter().for_each(|s| self.typed.effects.add_stmt(self.typed, s, true, &mut out));
        let mut waits = false;
        walk_stmts(body, &mut |e| {
            waits |= matches!(self.typed.call_info.get(&e.id).map(|c| &c.kind), Some(CallKind::Builtin(f)) if f == YIELD);
        });
        if waits {
            out.add(&self.typed.effects.all);
        }
        out
    }

    /// Is this an exception with only a text, or nothing at all?
    fn is_plain_message(&self, callee: &Expr, args: &[CallArg]) -> bool {
        let is_plain = matches!(&callee.kind, ExprKind::Name(n) if self.typed.is_plain_exception(n));
        is_plain && args.len() < 2 && args.iter().all(|a| self.node_type(&a.value) == Type::Str)
    }

    /// The function that takes the object out of the exception, for `except NotFound as e`.
    fn caught_class(&self, h: &ExceptHandler) -> Option<String> {
        let (_, id, _) = h.name.as_ref()?;
        match self.typed.node_types.get(id)? {
            ty @ Type::Class(_) => Some(format!("{}::rat_of", self.rt(ty))),
            _ => None,
        }
    }

    /// In `cur = cur.next`, the old value of the target isn't needed any more, so it can be taken
    /// instead of copied. Copying would make walking a list take quadratic time. Gives the part of `value` to take.
    fn part_to_take<'e>(&self, target: &Expr, value: &'e Expr, ctx: &FnCtx) -> Option<&'e Expr> {
        let path = field_path(target)?;
        let can_change = match &target.kind {
            ExprKind::Name(n) => {
                !is_global(n)
                    && matches!(ctx.param_modes.get(n), None | Some(ParamMode::Owned))
                    && !self.rebound_params.contains(n)
            }
            _ => !self.gives_unboxed(target),
        };
        // Others can see a shared object.
        if self.is_shared_object(value) || self.typed.shared_part(value).is_some() {
            return None;
        }
        if !can_change || !matches!(self.declared_type(target), Type::Optional(_)) {
            return None;
        }
        let part = match &value.kind {
            ExprKind::Attr { .. } => {
                field_path(value).filter(|p| is_inside(p, &path))?;
                (self.declared_type(value) == self.declared_type(target)).then_some(value)?
            }
            _ => return None,
        };
        let is_field = matches!(part.kind, ExprKind::Attr { .. })
            && matches!(self.typed.attr_info.get(&part.id), Some(AttrKind::Field));
        let is_whole = !self.typed.narrowed_union.contains_key(&part.id);
        (is_field && is_whole && !self.gives_unboxed(part)).then_some(part)
    }

    fn emit_assign(&mut self, target: &Expr, value: &Expr, ctx: &FnCtx) {
        self.taken = self.part_to_take(target, value, ctx).map(|e| e.id);
        match &target.kind {
            ExprKind::Name(n) => {
                let expected = self.typed.node_types.get(&target.id);
                let rhs = self.emit_value_coerced(value, expected, ctx);
                let place = self.bind_place(n);
                self.line(&format!("{} = {};", place, rhs));
            }
            ExprKind::Tuple(elts) => {
                let tmp = self.fresh_tmp();
                let rhs = self.emit_expr_val(value, ctx);
                let got = self.node_type(value);
                self.line(&format!("let {} = {};", tmp, rhs));
                self.emit_unpack(elts, &tmp, &got, ctx);
            }
            ExprKind::Index { .. } => {
                let val_ty = self.typed.node_types.get(&target.id);
                let rhs_tmp = self.fresh_tmp();
                let rhs = self.emit_value_coerced(value, val_ty, ctx);
                self.line("{");
                self.indent += 1;
                self.line(&format!("let {} = {};", rhs_tmp, rhs));
                self.emit_store_item(target, &rhs_tmp, ctx);
                self.indent -= 1;
                self.line("}");
            }
            ExprKind::Attr { .. } => {
                let rhs_tmp = self.fresh_tmp();
                let rhs = self.emit_field_value(target, value, ctx);
                let mut temps = Vec::new();
                let lhs = self.emit_mut_place_with_temps(target, ctx, &mut temps);
                self.line("{");
                self.indent += 1;
                self.line(&format!("let {} = {};", rhs_tmp, rhs));
                for (tname, tval) in temps {
                    self.line(&format!("let {} = {};", tname, tval));
                }
                self.line(&format!("{} = {};", lhs, rhs_tmp));
                self.indent -= 1;
                self.line("}");
            }
            _ => {}
        }
    }

    /// Emits `target = val` for an indexed target, evaluating its parts left to right.
    fn emit_store_item(&mut self, target: &Expr, val: &str, ctx: &FnCtx) {
        let mut temps = Vec::new();
        let store = match &target.kind {
            ExprKind::Index { value: base, index }
                if matches!(self.node_type(base), Type::Dict(_, _)) =>
            {
                let object = self.object_first(base, &[index], ctx);
                if let Some((_, tmp, object)) = &object {
                    temps.push((tmp.clone(), object.clone()));
                }
                let map = self.emit_mut_place_with_temps(base, ctx, &mut temps);
                if let Some((id, ..)) = object {
                    self.ready_args.remove(&id);
                }
                let key = self.fresh_tmp();
                temps.push((key.clone(), self.emit_expr_val(index, ctx)));
                format!("({}).insert({}, {});", map, key, val)
            }
            _ => {
                let place = self.emit_mut_place_with_temps(target, ctx, &mut temps);
                format!("{} = {};", place, val)
            }
        };
        for (name, v) in temps {
            self.line(&format!("let {} = {};", name, v));
        }
        self.line(&store);
    }

    /// Assigns the parts of the tuple `tmp` to `targets`, left to right.
    fn emit_unpack(&mut self, targets: &[Expr], tmp: &str, ty: &Type, ctx: &FnCtx) {
        for (i, e) in targets.iter().enumerate() {
            let got = match ty {
                Type::Tuple(ts) => ts.get(i).cloned().unwrap_or(Type::Unknown),
                _ => Type::Unknown,
            };
            let part = format!("{}.{}", tmp, i);
            if let ExprKind::Tuple(inner) = &e.kind {
                self.emit_unpack(inner, &part, &got, ctx);
                continue;
            }
            let want = self.node_type(e);
            let val = self.coerce(part, &got, &want);
            match &e.kind {
                ExprKind::Name(n) => {
                    let place = self.bind_place(n);
                    self.line(&format!("{} = {};", place, val));
                }
                _ => {
                    self.line("{");
                    self.indent += 1;
                    self.emit_store_item(e, &val, ctx);
                    self.indent -= 1;
                    self.line("}");
                }
            }
        }
    }

    /// Rat shows only the last exception, so all that is left of `from X(message)` is what
    /// computing the message does.
    fn emit_cause(&mut self, cause: Option<&Expr>, ctx: &FnCtx) {
        if let Some(Expr { kind: ExprKind::Call { args, callee }, .. }) = cause {
            if !matches!(&callee.kind, ExprKind::Name(n) if self.typed.is_plain_exception(n)) {
                let v = self.emit_expr_val(cause.unwrap(), ctx);
                self.line(&format!("let _ = {};", v));
                return;
            }
            for a in args {
                let v = self.emit_expr_val(&a.value, ctx);
                self.line(&format!("let _ = {};", v));
            }
        }
    }

    /// `place = name(place, rhs)`, where `name` can raise.
    fn emit_aug_checked(&mut self, target: &Expr, name: &str, place: &str, rhs: &str) {
        let is_int = matches!(name, "rat_floordiv" | "rat_mod" | "rat_ipow" | "rat_shl" | "rat_shr");
        let read = if is_int && big_ints() { "&" } else { "" };
        let v = self.emit_checked(target.id, name, &format!("{}{}, {}", read, place, rhs));
        let new = self.fresh_tmp();
        self.line(&format!("let {} = {};", new, v));
        self.line(&format!("{} = {};", place, new));
    }

    fn emit_aug_assign(&mut self, target: &Expr, op: AugOp, value: &Expr, ctx: &FnCtx) {
        let tgt_ty = self
            .typed
            .node_types
            .get(&target.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let val_ty = self
            .typed
            .node_types
            .get(&value.id)
            .cloned()
            .unwrap_or(Type::Unknown);

        // As in Python: first the target's index, then the value.
        let mut temps = Vec::new();
        let object = self.object_first(target, &[value], ctx);
        if let Some((_, tmp, object)) = &object {
            temps.push((tmp.clone(), object.clone()));
        }
        let place = self.emit_mut_place_with_temps(target, ctx, &mut temps);
        if let Some((id, ..)) = object {
            self.ready_args.remove(&id);
        }
        let is_list = matches!(tgt_ty, Type::List(_));
        // `self.n += self.f()` adds to what `self.n` was before the call.
        let in_place = tgt_ty.changes_in_place(op);
        let is_local = matches!(&target.kind, ExprKind::Name(n) if !is_global(n));
        let old = (!in_place && !is_local && !self.is_repeatable(value))
            .then(|| self.fresh_tmp());
        // Another variable's text can be added without copying it first.
        let is_text = op == AugOp::Add && tgt_ty == Type::Str && val_ty == Type::Str;
        let adds_ref = is_text
            && match &value.kind {
                ExprKind::Str(_) => true,
                ExprKind::Name(n) => {
                    !is_global(n) && matches!(&target.kind, ExprKind::Name(t) if t != n && !is_global(t))
                }
                _ => false,
            };
        let rhs = if is_list && !matches!(val_ty, Type::List(_)) {
            format!("{}.collect::<Vec<_>>()", self.emit_items(value, ctx))
        } else if adds_ref {
            self.emit_ref(value, ctx)
        } else {
            self.emit_value_coerced(value, Some(&tgt_ty), ctx)
        };
        let rhs_tmp = self.fresh_tmp();
        self.line("{");
        self.indent += 1;
        for (tname, tval) in temps {
            self.line(&format!("let {} = {};", tname, tval));
        }
        if let Some(old) = &old {
            self.line(&format!("let {} = ({}).clone();", old, place));
        }
        self.line(&format!("let {} = {};", rhs_tmp, rhs));
        if let Some(old) = &old {
            self.line(&format!("{} = {};", place, old));
        }
        match op {
            AugOp::Add if is_list => self.line(&format!("({}).extend({});", place, rhs_tmp)),
            AugOp::Add if tgt_ty == Type::Str => {
                self.line(&format!("({}).push_str(&{});", place, rhs_tmp))
            }
            AugOp::Add => self.line(&format!("{} += {};", place, rhs_tmp)),
            AugOp::Sub if in_place => {
                self.line(&format!("rat_set_remove_all(&mut ({}), &{});", place, rhs_tmp))
            }
            AugOp::Sub => self.line(&format!("{} -= {};", place, rhs_tmp)),
            AugOp::Mul => self.line(&format!("{} *= {};", place, rhs_tmp)),
            AugOp::Div => self.emit_aug_checked(target, "rat_div", &place, &rhs_tmp),
            AugOp::FloorDiv => {
                if tgt_ty == Type::Float {
                    self.emit_aug_checked(target, "rat_floordiv_f", &place, &rhs_tmp);
                } else {
                    self.emit_aug_checked(target, "rat_floordiv", &place, &rhs_tmp);
                }
            }
            AugOp::Mod => {
                if tgt_ty == Type::Float {
                    self.emit_aug_checked(target, "rat_mod_f", &place, &rhs_tmp);
                } else {
                    self.emit_aug_checked(target, "rat_mod", &place, &rhs_tmp);
                }
            }
            AugOp::Pow => {
                let name = if tgt_ty == Type::Float { "rat_fpow" } else { "rat_ipow" };
                self.emit_aug_checked(target, name, &place, &rhs_tmp);
            }
            AugOp::BitOr if in_place => self.line(&format!("({}).extend({});", place, rhs_tmp)),
            AugOp::BitXor if in_place => {
                self.line(&format!("let {} = &({}) ^ &{};", rhs_tmp, place, rhs_tmp));
                self.line(&format!("{} = {};", place, rhs_tmp));
            }
            AugOp::BitAnd if in_place => {
                self.line(&format!("({}).retain(|x| {}.contains(x));", place, rhs_tmp))
            }
            AugOp::BitOr => self.line(&format!("{} |= {};", place, rhs_tmp)),
            AugOp::BitXor => self.line(&format!("{} ^= {};", place, rhs_tmp)),
            AugOp::BitAnd => self.line(&format!("{} &= {};", place, rhs_tmp)),
            AugOp::Shl => self.emit_aug_checked(target, "rat_shl", &place, &rhs_tmp),
            AugOp::Shr => self.emit_aug_checked(target, "rat_shr", &place, &rhs_tmp),
        }
        self.indent -= 1;
        self.line("};");
    }

    pub fn emit_mut_place_with_temps(
        &mut self,
        expr: &Expr,
        ctx: &FnCtx,
        temps: &mut Vec<(String, String)>,
    ) -> String {
        match &expr.kind {
            ExprKind::Name(n) => {
                let p = self.emit_mut_place_name(n, ctx);
                self.narrowed_place(expr, p, true)
            }
            ExprKind::Attr { value, name } => {
                let is_self_base = ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_dyn = !is_self_base
                    && matches!(&vt, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let base = if !self.is_shared_object(value) {
                    self.emit_mut_place_with_temps(value, ctx, temps)
                } else if field_path(value).is_some() || self.ready_args.contains_key(&value.id) {
                    format!("{}.rat_mut()", self.emit_place(value, ctx))
                } else {
                    // This may only be worked out once.
                    let object = self.emit_expr_val(value, ctx);
                    let tmp = self.fresh_tmp();
                    temps.push((tmp.clone(), object));
                    format!("{}.rat_mut()", tmp)
                };
                let p = if is_dyn {
                    format!("(*({}).__rat_get_{}_mut())", base, name)
                } else {
                    format!("{}.{}", base, escape_rust_ident(name))
                };
                if self.taken == Some(expr.id) {
                    p
                } else {
                    self.narrowed_place(expr, p, true)
                }
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let object = self.object_first(value, &[index], ctx);
                if let Some((_, tmp, object)) = &object {
                    temps.push((tmp.clone(), object.clone()));
                }
                let base = self.emit_mut_place_with_temps(value, ctx, temps);
                if let Some((id, ..)) = object {
                    self.ready_args.remove(&id);
                }
                if let (Type::Tuple(ts), Some(i)) = (&vt, literal_index(index)) {
                    return format!("{}.{}", base, tuple_position(i, ts.len()));
                }
                let idx_val = self.emit_expr_val(index, ctx);
                let idx_tmp = self.fresh_tmp();
                temps.push((idx_tmp.clone(), idx_val));
                match vt {
                    Type::Dict(_, _) => {
                        let args = format!("&mut ({}), &{}", base, idx_tmp);
                        format!("(*{})", self.emit_checked(expr.id, "rat_dict_mut", &args))
                    },
                    _ => {
                        let args = format!("&mut ({}), {}", base, idx_tmp);
                        format!("(*{})", self.emit_checked(expr.id, "rat_at_mut", &args))
                    }
                }
            }
            ExprKind::Call { callee, args } if self.typed.place_root(expr).is_some() => {
                // A method that returns `self`: run it, then go on with the object itself.
                let ExprKind::Attr { value: recv, name } = &callee.kind else {
                    return self.emit_expr_val(expr, ctx);
                };
                let place = self.emit_mut_place_with_temps(recv, ctx, temps);
                let info = &self.typed.call_info[&expr.id];
                let CallKind::ClassMethod { class_name, .. } = &info.kind else {
                    return self.emit_expr_val(expr, ctx);
                };
                let key = format!("{}::{}", class_name, name);
                let root = self.typed.place_root(recv);
                let arg_map = &info.arg_map;
                let call =
                    self.emit_method_on(expr.id, &format!("&mut {}", place), root, &key, arg_map, args, ctx);
                temps.push((self.fresh_tmp(), call));
                place
            }
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    fn emit_with(
        &mut self,
        ctx_expr: &Expr,
        var: Option<&(String, NodeId, crate::diagnostics::Span)>,
        body: &[Stmt],
        ctx: &FnCtx,
    ) {
        let ct = self
            .typed
            .node_types
            .get(&ctx_expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let is_file = matches!(ct, Type::File | Type::BinaryFile);
        let is_mutex = matches!(ct, Type::Mutex(_));
        let is_object = !is_file && !is_mutex;
        let mut place = None;
        if is_object && !self.is_shared_object(ctx_expr) && matches!(ctx_expr.kind, ExprKind::Name(_) | ExprKind::Attr { .. }) {
            let mut temps = Vec::new();
            let found = self.emit_mut_place_with_temps(ctx_expr, ctx, &mut temps);
            place = temps.is_empty().then_some(found);
        }
        let ctx_tmp = if let Some(p) = &place {
            p.clone()
        } else {
            let t = self.fresh_tmp();
            let cv = self.emit_expr_val(ctx_expr, ctx);
            self.line(&format!("let mut {} = {};", t, cv));
            t
        };
        // In `with x as y`, `y` can be `x` itself.
        let same = var.filter(|_| self.typed.with_self.contains(&ctx_expr.id)).map(|(n, ..)| n);
        let res_tmp = self.fresh_tmp();
        if is_file {
            if let Some((vname, _, _)) = var {
                self.line(&format!("{} = {}.clone();", self.bind_place(vname), ctx_tmp));
            }
        } else if is_mutex {
            self.line(&format!("{}.acquire();", ctx_tmp));
            if let Some((vname, _, _)) = var {
                self.line(&format!("{} = {}.get();", self.bind_place(vname), ctx_tmp));
            }
        } else if let Some(vname) = same {
            self.line(&format!("let _ = {}.__enter__();", ctx_tmp));
            let object = if place.is_some() { format!("{}.clone()", ctx_tmp) } else { ctx_tmp.clone() };
            self.line(&format!("{} = {};", self.bind_place(vname), object));
        } else if let Some((vname, _, _)) = var {
            self.line(&format!(
                "{} = {}.__enter__();",
                self.bind_place(vname),
                ctx_tmp
            ));
        } else {
            self.line(&format!("let _ = {}.__enter__();", ctx_tmp));
        }

        let (open, close) = self.protect(body, ctx);
        let ret_r = self.rt(&ctx.ret_ty);
        self.line(&format!("let {}: Result<RatFlow<{}>, RatPayload> = {}", res_tmp, ret_r, open));
        self.indent += 1;
        self.frames.push(Frame::TryClosure);
        self.debug_starts_with(var.map(|(n, ..)| n.clone()));
        self.emit_block(body, ctx);
        self.frames.pop();
        self.line("RatFlow::Normal");
        self.indent -= 1;
        self.line(&format!("{};", close));

        let mut stops = None;
        if is_file {
            self.line(&format!("rat_file_close(&{});", ctx_tmp));
        } else if is_mutex {
            self.line(&format!("{}.release();", ctx_tmp));
        } else if let Type::Class(class) | Type::GenericClass(class, _) = &ct {
            let object = match same {
                Some(name) => self.emit_mut_place_name(name, ctx),
                None => ctx_tmp.clone(),
            };
            let sig = &self.typed.func_sigs[&format!("{}::__exit__", class)];
            let mut args = Vec::new();
            if !sig.params.is_empty() {
                let exc = self.fresh_tmp();
                args = sig
                    .param_modes
                    .iter()
                    .map(|m| match m {
                        ParamMode::Owned => format!("{}.clone()", exc),
                        ParamMode::Borrow => format!("&{}", exc),
                        ParamMode::BorrowMut => format!("&mut {}.clone()", exc),
                    })
                    .collect();
                self.line(&format!("let ({}, {}) = rat_with_exc({});", res_tmp, exc, res_tmp));
            }
            let call = format!("{}.__exit__({})", object, args.join(", "));
            match &sig.ret {
                Type::Bool => stops = Some(call),
                Type::Optional(_) => stops = Some(format!("{} == Some(true)", call)),
                _ => self.line(&format!("{};", call)),
            }
            if let Some(call) = &mut stops {
                let result = self.fresh_tmp();
                self.line(&format!("let {} = {};", result, call));
                *call = result;
            }
            if let (Some(_), Some(place)) = (same, &place) {
                self.line(&format!("{} = {}.clone();", place, object));
            }
        } else if ct == Type::Any {
            let (exc, result) = (self.fresh_tmp(), self.fresh_tmp());
            self.line(&format!("let ({}, {}) = rat_with_exc({});", res_tmp, exc, res_tmp));
            self.line(&format!("let {} = {}.__exit__(&{});", result, ctx_tmp, exc));
            stops = Some(result);
        }

        self.line(&format!("match {} {{", res_tmp));
        self.indent += 1;
        if let Some(stops) = &stops {
            self.line(&format!("Ok(RatFlow::Raise(_)) | Err(_) if {} => {{}}", stops));
        }
        self.line("Ok(RatFlow::Normal) => {}");
        if self.in_try_closure() {
            self.line("Ok(__rat_f) => return __rat_f,");
        } else {
            if ctx.is_async {
                self.line("Ok(RatFlow::Return(__rat_v)) => break 'rat_body __rat_v,");
            } else if self.returns_err {
                self.line("Ok(RatFlow::Return(__rat_v)) => return Ok(__rat_v),");
            } else {
                self.line("Ok(RatFlow::Return(__rat_v)) => return __rat_v,");
            }
            if self.frames.contains(&Frame::Loop) {
                self.line("Ok(RatFlow::Break) => break,");
                self.line("Ok(RatFlow::Continue) => continue,");
            } else {
                self.line("Ok(RatFlow::Break | RatFlow::Continue) => unreachable!(),");
            }
        }
        self.line("Ok(RatFlow::Raise(__rat_p)) | Err(__rat_p) => {");
        self.line(&format!("    {}", self.raise_payload("__rat_p")));
        self.line("}");
        self.indent -= 1;
        self.line("}");
    }

    /// Is `e` a variable or field that can be looked at without a copy?
    fn is_plain_place(&self, e: &Expr) -> bool {
        let is_known = !self.typed.is_specific(&e.id) && !self.typed.fn_values.contains_key(&e.id);
        is_known
            && !self.gives_unboxed(e)
            && match &e.kind {
                ExprKind::Name(n) => n != "self",
                ExprKind::Attr { value, .. } => {
                    matches!(self.typed.attr_info.get(&e.id), Some(AttrKind::Field))
                        && (matches!(&value.kind, ExprKind::Name(n) if n == "self") || self.is_plain_place(value))
                }
                _ => false,
            }
    }

    fn emit_match(&mut self, subject: &Expr, arms: &[MatchArm], ctx: &FnCtx) {
        let subj_ty = self
            .typed
            .node_types
            .get(&subject.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let subj_tmp = self.fresh_tmp();
        let matched_flag = self.fresh_tmp();
        // A variable or field is looked at where it is. Only one arm runs, so none can change what
        // another one looks at.
        let is_plain = |g: &Expr| {
            let mut calls = false;
            g.walk(&mut |e| calls |= matches!(e.kind, ExprKind::Call { .. }));
            !calls
        };
        let is_place = self.is_plain_place(subject) && arms.iter().filter_map(|a| a.guard.as_ref()).all(is_plain);
        let subj_ref = if is_place {
            format!("&({})", self.emit_place(subject, ctx))
        } else {
            let sv = self.emit_expr_val(subject, ctx);
            self.line(&format!("let {} = {};", subj_tmp, sv));
            format!("&{}", subj_tmp)
        };
        self.line(&format!("let mut {} = false;", matched_flag));
        for arm in arms {
            self.line(&format!("if !{} {{", matched_flag));
            self.indent += 1;
            let mut bindings: Vec<(String, String)> = Vec::new();
            let cond = self.emit_pat_cond(&arm.pattern, &subj_ref, &subj_ty, &mut bindings);
            self.line(&format!("if {} {{", cond));
            self.indent += 1;
            for (vname, expr_str) in bindings {
                self.line(&format!("{} = {};", self.bind_place(&vname), expr_str));
            }
            if let Some(g) = &arm.guard {
                let gv = self.emit_truthy(g, ctx);
                self.line(&format!("if {} {{", gv));
                self.indent += 1;
                self.line(&format!("{} = true;", matched_flag));
                self.debug_starts_with_pattern(&arm.pattern);
                self.emit_block(&arm.body, ctx);
                self.indent -= 1;
                self.line("}");
            } else {
                self.line(&format!("{} = true;", matched_flag));
                self.debug_starts_with_pattern(&arm.pattern);
                self.emit_block(&arm.body, ctx);
            }
            self.indent -= 1;
            self.line("}");
            self.indent -= 1;
            self.line("}");
        }
    }

    /// `pat` for the union behind `val_ref`, of which it can only match the type `member`.
    fn emit_member_cond(
        &mut self,
        pat: &Pattern,
        val_ref: &str,
        member: &Type,
    ) -> String {
        let item = self.fresh_tmp();
        let item_ref = if member.is_boxed_member() { format!("&**{}", item) } else { item.clone() };
        let cond = self.emit_bound_cond(pat, &item_ref, member);
        format!("match {} {{ {}({}) => {}, _ => false }}", val_ref, member.variant(), item, cond)
    }

    /// Like `emit_pat_cond`, but sets the names in `pat` itself, for where only the condition can
    /// see `val_ref`.
    fn emit_bound_cond(&mut self, pat: &Pattern, val_ref: &str, ty: &Type) -> String {
        let mut bindings = Vec::new();
        let cond = self.emit_pat_cond(pat, val_ref, ty, &mut bindings);
        if bindings.is_empty() {
            return format!("({})", cond);
        }
        let sets: Vec<String> =
            bindings.iter().map(|(name, v)| format!("{} = {};", self.bind_place(name), v)).collect();
        format!("{{ let __rat_ok = {}; if __rat_ok {{ {} }} __rat_ok }}", cond, sets.join(" "))
    }

    fn emit_pat_cond(
        &mut self,
        pat: &Pattern,
        val_ref: &str,
        ty: &Type,
        bindings: &mut Vec<(String, String)>,
    ) -> String {
        if let (Type::Union(members), false) = (ty, matches!(pat.kind, PatternKind::Wildcard | PatternKind::Or(_))) {
            let left = self.typed.node_types.get(&pat.id).cloned().unwrap_or(Type::Unknown);
            if let PatternKind::Bind(name) = &pat.kind {
                let value = self.coerce(format!("({}).clone()", val_ref), ty, &left);
                bindings.push((name.clone(), value));
                return "true".to_string();
            }
            let PatternKind::Class { class_name, args } = &pat.kind else {
                return self.emit_member_cond(pat, val_ref, &left);
            };
            if left.members().is_none() {
                return self.emit_member_cond(pat, val_ref, &left);
            }
            let fits: Vec<Type> = members.iter().filter(|m| left.members().is_some_and(|l| l.contains(m))).cloned().collect();
            let test = self.instance_test(&Type::Union(fits), class_name, &format!("*({})", val_ref));
            return match args.first() {
                Some((_, p)) => {
                    let inner = self.emit_pat_cond(p, val_ref, ty, bindings);
                    format!("({} && {})", test, inner)
                }
                None => test,
            };
        }
        // Handle matching non-None patterns against Optional<T>.
        if !matches!(pat.kind, PatternKind::Wildcard | PatternKind::Bind(_) | PatternKind::None | PatternKind::Or(_)) {
            if let Type::Optional(inner) = ty {
                let inner_tmp = self.fresh_tmp();
                let is_boxed_class = self.typed.is_boxed(inner);
                let inner_ref = if is_boxed_class {
                    format!("&**{}", inner_tmp)
                } else {
                    inner_tmp.clone()
                };
                let inner_cond = self.emit_bound_cond(pat, &inner_ref, inner);
                return format!(
                    "match {} {{ Some({}) => {}, None => false }}",
                    val_ref, inner_tmp, inner_cond
                );
            }
        }
        match &pat.kind {
            PatternKind::Wildcard => "true".to_string(),
            PatternKind::Bind(name) if ty.not_none().members().is_some() => {
                let left = self.typed.node_types.get(&pat.id).unwrap_or(ty);
                let value = self.coerce(format!("({}).clone()", val_ref), ty, left);
                bindings.push((name.clone(), value));
                "true".to_string()
            }
            PatternKind::Bind(name) => {
                if ty.is_copy() {
                    bindings.push((name.clone(), format!("(*({}))", val_ref)));
                } else {
                    bindings.push((name.clone(), format!("({}).clone()", val_ref)));
                }
                "true".to_string()
            }
            PatternKind::None => match ty {
                Type::Optional(_) => format!("matches!({}, None)", val_ref),
                _ => "true".to_string(),
            },
            PatternKind::Bool(b) => format!("(*({}) == {})", val_ref, b),
            PatternKind::Int(v) => format!("(*({}) == {}i64)", val_ref, v),
            PatternKind::Float(v) => format!("(*({}) == {:?}f64)", val_ref, v),
            PatternKind::Bytes(b) => format!("(({})[..] == b\"{}\"[..])", val_ref, b.escape_ascii()),
            PatternKind::Str(s) => format!("(({}).as_str() == {:?})", val_ref, s),
            PatternKind::Or(alts) => {
                let parts: Vec<String> = alts
                    .iter()
                    .map(|a| {
                        let mut dummy = Vec::new();
                        self.emit_pat_cond(a, val_ref, ty, &mut dummy)
                    })
                    .collect();
                format!("({})", parts.join(" || "))
            }
            PatternKind::Tuple(elts) => {
                let tys = match ty {
                    Type::Tuple(ts) => ts.clone(),
                    _ => Vec::new(),
                };
                let mut conds = Vec::new();
                for (i, p) in elts.iter().enumerate() {
                    let elem_ty = tys.get(i).cloned().unwrap_or(Type::Unknown);
                    let elem_ref = format!("&(({}).{})", val_ref, i);
                    conds.push(self.emit_pat_cond(p, &elem_ref, &elem_ty, bindings));
                }
                if conds.is_empty() {
                    "true".to_string()
                } else {
                    format!("({})", conds.join(" && "))
                }
            }
            PatternKind::Variant {
                enum_path,
                variant,
                args,
                ..
            } => {
                let re = crate::types::escape_rust_type_name(enum_path);
                let rv = escape_rust_ident(variant);
                let Some(einfo) = self.typed.enums.get(enum_path).cloned() else {
                    return "false".to_string();
                };
                let Some(vi) = einfo.variants.iter().find(|v| v.name == *variant).cloned() else {
                    return "false".to_string();
                };
                let subst: std::collections::HashMap<String, Type> = match ty {
                    Type::Enum(_, ts) => einfo
                        .type_params
                        .iter()
                        .zip(ts.iter())
                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                        .collect(),
                    _ => std::collections::HashMap::new(),
                };
                if vi.fields.is_empty() {
                    return format!("matches!({}, {}::{})", val_ref, re, rv);
                }
                let fvars: Vec<String> = (0..vi.fields.len()).map(|_| self.fresh_tmp()).collect();
                let mut conds = Vec::new();
                let mut sub_binds: Vec<(String, String)> = Vec::new();
                for (i, (kw, p)) in args.iter().enumerate() {
                    let fidx = match kw {
                        Some(k) => vi.fields.iter().position(|(n, _, _)| n == k).unwrap_or(i),
                        None => i,
                    };
                    let (_, fty, is_boxed) = &vi.fields[fidx];
                    let resolved = crate::types::subst_type_params(fty, &subst);
                    let fref = if *is_boxed {
                        format!("&**{}", fvars[fidx])
                    } else {
                        fvars[fidx].clone()
                    };
                    let c = self.emit_pat_cond(p, &fref, &resolved, &mut sub_binds);
                    conds.push(c);
                }
                // Hoist sub-bindings cleanly by matching once into Option<tuple> of bound values?
                // Even simpler: return a block expression returning bool is only valid if bindings are emitted
                // inside `if cond`. Wait: push directly only when single arm matches — actually for nested
                // enum patterns, bind into Option via `if let`!
                let body_expr = if conds.is_empty() {
                    "true".to_string()
                } else {
                    format!("({})", conds.join(" && "))
                };
                let mut assign_stmts = String::new();
                for (bn, be) in sub_binds {
                    bindings.push((bn.clone(), format!("({}).clone()", escape_rust_ident(&bn))));
                    // Actually assign directly right inside the match arm!
                    assign_stmts.push_str(&format!("{} = {}; ", self.bind_place(&bn), be));
                }
                // Avoid double-assigning in outer loop by popping those we just handled directly.
                let handled = assign_stmts.matches(" = ").count();
                for _ in 0..handled {
                    bindings.pop();
                }
                format!(
                    "match {} {{ {}::{}({}) => {{ let __rat_ok = {}; if __rat_ok {{ {} }} __rat_ok }} _ => false }}",
                    val_ref,
                    re,
                    rv,
                    fvars.join(", "),
                    body_expr,
                    assign_stmts
                )
            }
            PatternKind::Class { class_name, args } if ty.is_builtin(class_name) => match args.first() {
                Some((_, p)) => self.emit_pat_cond(p, val_ref, ty, bindings),
                None => "true".to_string(),
            },
            PatternKind::Class { class_name, args } => {
                let Some(ci) = self.typed.classes.get(class_name).cloned() else {
                    return "false".to_string();
                };
                let is_dyn_subj = matches!(ty, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let subst: std::collections::HashMap<String, Type> = match ty {
                    Type::GenericClass(_, ts) => ci
                        .type_params
                        .iter()
                        .zip(ts.iter())
                        .map(|(tp, t)| (tp.name.clone(), t.clone()))
                        .collect(),
                    _ => std::collections::HashMap::new(),
                };
                // The variants of the subject's enum that are a `class_name`.
                let mut variants = Vec::new();
                let mut base_fields = Vec::new();
                if let Type::Class(base) = ty {
                    let subclasses = self.typed.class_descendants.get(base).into_iter().flatten();
                    variants = std::iter::once(base)
                        .chain(subclasses)
                        .filter(|c| self.typed.is_subtype(c, class_name))
                        .map(|c| {
                            let (from, to) = (escape_rust_type_name(base), escape_rust_type_name(c));
                            format!("{}Dyn::{}", from, to)
                        })
                        .collect();
                    base_fields = self.typed.classes[base].fields.iter().map(|f| &f.name).collect();
                }
                let mut conds = Vec::new();
                let mut sub_binds = Vec::new();
                for (i, (kw, p)) in args.iter().enumerate() {
                    let fidx = match kw {
                        Some(k) => ci.fields.iter().position(|f| f.name == *k).unwrap_or(i),
                        None => i,
                    };
                    let fi = &ci.fields[fidx];
                    let resolved = crate::types::subst_type_params(&fi.ty, &subst);
                    let fref = if is_dyn_subj && !base_fields.contains(&&fi.name) {
                        let field = escape_rust_ident(&fi.name);
                        let arms: Vec<String> = variants
                            .iter()
                            .map(|v| format!("{}(__rat_o) => &__rat_o.{},", v, field))
                            .collect();
                        format!("(match {} {{ {} _ => unreachable!() }})", val_ref, arms.join(" "))
                    } else if is_dyn_subj {
                        format!("({}).__rat_get_{}()", val_ref, fi.name)
                    } else {
                        format!("&(({}).{})", val_ref, escape_rust_ident(&fi.name))
                    };
                    conds.push(self.emit_pat_cond(p, &fref, &resolved, &mut sub_binds));
                }
                let mut assign_stmts = String::new();
                for (bn, be) in sub_binds {
                    assign_stmts.push_str(&format!("{} = {}; ", self.bind_place(&bn), be));
                }
                let inner_ok = if conds.is_empty() {
                    "true".to_string()
                } else {
                    format!("({})", conds.join(" && "))
                };
                let check_expr = format!(
                    "{{ let __rat_ok = {}; if __rat_ok {{ {} }} __rat_ok }}",
                    inner_ok, assign_stmts
                );
                if is_dyn_subj {
                    let arms: Vec<String> = variants.iter().map(|v| format!("{}(_)", v)).collect();
                    if arms.is_empty() {
                        "false".to_string()
                    } else {
                        format!(
                            "(matches!({}, {}) && {})",
                            val_ref,
                            arms.join(" | "),
                            check_expr
                        )
                    }
                } else {
                    check_expr
                }
            }
        }
    }
}
