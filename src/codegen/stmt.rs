use crate::ast::*;
use crate::codegen::{Codegen, FnCtx, Frame};
use crate::types::{escape_rust_ident, Type};

impl<'a> Codegen<'a> {
    fn in_try_closure(&self) -> bool {
        self.frames.contains(&Frame::TryClosure)
    }

    fn emit_return_val(&mut self, val: &str, is_async: bool) {
        if self.in_try_closure() {
            self.line(&format!("return RatFlow::Return({});", val));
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

    pub fn emit_stmt(&mut self, stmt: &Stmt, ctx: &FnCtx) {
        let skip_loc = matches!(&stmt.kind, StmtKind::Pass)
            || matches!(&stmt.kind, StmtKind::Expr(e) if matches!(e.kind, ExprKind::Str(_)));
        if !skip_loc {
            if let Some(map) = self.source_map {
                let (filename, _) = map.get(stmt.span.file);
                let line = stmt.span.line;
                if !filename.is_empty() && line > 0 && self.last_loc != (filename, line) {
                    self.line(&format!("rat_set_loc({:?}, {});", filename, line));
                    self.last_loc = (filename, line);
                }
            }
        }
        match &stmt.kind {
            StmtKind::Pass => {}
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
                if let Some(e) = opt {
                    let v = self.emit_value_coerced(e, Some(&ctx.ret_ty), ctx);
                    self.emit_return_val(&v, ctx.is_async);
                } else if self.in_try_closure() {
                    self.line("return RatFlow::Return(());");
                } else if ctx.is_async {
                    self.line("break 'rat_body ();");
                } else {
                    self.line("return;");
                }
            }
            StmtKind::Raise(opt) => match opt {
                None => {
                    if let Some(ev) = self.exc_var_stack.last().cloned() {
                        self.line(&format!("rat_raise_exc({}.clone());", ev));
                    } else {
                        self.line("rat_raise(\"RuntimeError\", String::new());");
                    }
                }
                Some(e) => match &e.kind {
                    ExprKind::Name(n) => {
                        self.line(&format!("rat_raise({:?}, String::new());", n));
                    }
                    ExprKind::Call { callee, args } => {
                        let kind = match &callee.kind {
                            ExprKind::Name(n) => n.as_str(),
                            _ => "RuntimeError",
                        };
                        let msg = if let Some(a) = args.first() {
                            self.emit_expr_val(&a.value, ctx)
                        } else {
                            "String::new()".to_string()
                        };
                        self.line(&format!("rat_raise({:?}, {});", kind, msg));
                    }
                    _ => self.line("rat_raise(\"RuntimeError\", String::new());"),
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
                    "if !({}) {{ rat_raise(\"AssertionError\", {}); }}",
                    cs, m
                ));
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                self.emit_try(body, handlers, else_body.as_deref(), finally_body.as_deref(), ctx);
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
                    for s in &branches[0].1 {
                        self.emit_stmt(s, ctx);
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
                    for s in body {
                        self.emit_stmt(s, ctx);
                    }
                    self.indent -= 1;
                }
                if let Some(eb) = else_body {
                    self.line("} else {");
                    self.indent += 1;
                    self.last_loc = ("", 0);
                    for s in eb {
                        self.emit_stmt(s, ctx);
                    }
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
                for s in body {
                    self.emit_stmt(s, ctx);
                }
                self.frames.pop();
                self.indent -= 1;
                self.line("}");
                self.last_loc = ("", 0);
            }
            StmtKind::For { target, iter, body } => {
                let it_expr = self.emit_for_iter(iter, ctx);
                let it_var = self.fresh_tmp();
                self.line(&format!("for {} in {} {{", it_var, it_expr));
                self.indent += 1;
                self.last_loc = ("", 0);
                match target {
                    ForTarget::Name(n, _, _) => {
                        self.line(&format!("{} = {};", escape_rust_ident(n), it_var));
                    }
                    ForTarget::Tuple(items) => {
                        for (i, (n, _, _)) in items.iter().enumerate() {
                            self.line(&format!("{} = {}.{};", escape_rust_ident(n), it_var, i));
                        }
                    }
                }
                self.frames.push(Frame::Loop);
                for s in body {
                    self.emit_stmt(s, ctx);
                }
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
        self.line(&format!(
            "let {}: Result<RatFlow<{}>, RatPayload> = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> RatFlow<{}> {{",
            r_var, ret_r, ret_r
        ));
        self.indent += 1;
        self.frames.push(Frame::TryClosure);
        for s in body {
            self.emit_stmt(s, ctx);
        }
        self.frames.pop();
        self.line("RatFlow::Normal");
        self.indent -= 1;
        self.line("}));");

        // Match result to run else or except handlers.
        self.line(&format!(
            "let {}: Result<RatFlow<{}>, RatPayload> = match {} {{",
            r_var, ret_r, r_var
        ));
        self.indent += 1;

        if let Some(eb) = else_body {
            self.line(&format!(
                "Ok(RatFlow::Normal) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> RatFlow<{}> {{",
                ret_r
            ));
            self.indent += 1;
            self.frames.push(Frame::TryClosure);
            for s in eb {
                self.emit_stmt(s, ctx);
            }
            self.frames.pop();
            self.line("RatFlow::Normal");
            self.indent -= 1;
            self.line("})),");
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
                if let Some((n, _, _)) = &h.name {
                    self.line(&format!("{} = {}.clone();", escape_rust_ident(n), e_var));
                }
                self.line(&format!(
                    "std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> RatFlow<{}> {{",
                    ret_r
                ));
                self.indent += 1;
                self.frames.push(Frame::TryClosure);
                self.exc_var_stack.push(e_var.clone());
                for s in &h.body {
                    self.emit_stmt(s, ctx);
                }
                self.exc_var_stack.pop();
                self.frames.pop();
                self.line("RatFlow::Normal");
                self.indent -= 1;
                self.line("}))");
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
            for s in fb {
                self.emit_stmt(s, ctx);
            }
        }

        let has_enclosing_loop_or_try = !self.frames.is_empty();
        self.line(&format!("match {} {{", r_var));
        self.indent += 1;
        self.line("Ok(RatFlow::Normal) => {},");
        if self.in_try_closure() {
            self.line("Ok(RatFlow::Return(__rat_v)) => return RatFlow::Return(__rat_v),");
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
        self.line("Err(__rat_p) => std::panic::resume_unwind(__rat_p),");
        self.indent -= 1;
        self.line("}");

        self.indent -= 1;
        self.line("};");
        self.last_loc = ("", 0);
    }

    fn emit_assign(&mut self, target: &Expr, value: &Expr, ctx: &FnCtx) {
        match &target.kind {
            ExprKind::Name(n) => {
                let expected = self.typed.node_types.get(&target.id);
                let rhs = self.emit_value_coerced(value, expected, ctx);
                let place = self.emit_place_name(n, ctx);
                self.line(&format!("{} = {};", place, rhs));
            }
            ExprKind::Tuple(elts) => {
                let tmp = self.fresh_tmp();
                let rhs = self.emit_expr_val(value, ctx);
                self.line(&format!("let {} = {};", tmp, rhs));
                for (i, e) in elts.iter().enumerate() {
                    match &e.kind {
                        ExprKind::Name(n) => {
                            let place = self.emit_place_name(n, ctx);
                            self.line(&format!("{} = {}.{};", place, tmp, i));
                        }
                        _ => {
                            // Evaluate target index/attr using temp assignment.
                            let lhs = self.emit_mut_place_no_dict_insert(e, ctx);
                            self.line(&format!("{} = {}.{};", lhs, tmp, i));
                        }
                    }
                }
            }
            ExprKind::Index { value: base, index } => {
                let base_ty = self.typed.node_types.get(&base.id).cloned().unwrap_or(Type::Unknown);
                let val_ty = self.typed.node_types.get(&target.id);
                let rhs_tmp = self.fresh_tmp();
                let idx_tmp = self.fresh_tmp();
                let rhs = self.emit_value_coerced(value, val_ty, ctx);
                let idx = self.emit_expr_val(index, ctx);
                self.line("{");
                self.indent += 1;
                self.line(&format!("let {} = {};", rhs_tmp, rhs));
                self.line(&format!("let {} = {};", idx_tmp, idx));
                match base_ty {
                    Type::Dict(_, _) => {
                        let base_mut = self.emit_mut_ref(base, ctx);
                        self.line(&format!("({}).insert({}, {});", base_mut, idx_tmp, rhs_tmp));
                    }
                    _ => {
                        let base_mut = self.emit_mut_ref(base, ctx);
                        self.line(&format!(
                            "(*rat_at_mut({}, {})) = {};",
                            base_mut, idx_tmp, rhs_tmp
                        ));
                    }
                }
                self.indent -= 1;
                self.line("}");
            }
            ExprKind::Attr { .. } => {
                let val_ty = self.typed.node_types.get(&target.id);
                let rhs_tmp = self.fresh_tmp();
                let rhs = self.emit_value_coerced(value, val_ty, ctx);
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

        // Special cases: list += list, str += str
        if op == AugOp::Add && matches!(tgt_ty, Type::List(_)) {
            let rhs_tmp = self.fresh_tmp();
            let rhs = self.emit_expr_val(value, ctx);
            let mut temps = Vec::new();
            let place = self.emit_mut_place_with_temps(target, ctx, &mut temps);
            self.line("{");
            self.indent += 1;
            self.line(&format!("let {} = {};", rhs_tmp, rhs));
            for (tname, tval) in temps {
                self.line(&format!("let {} = {};", tname, tval));
            }
            self.line(&format!("({}).extend({});", place, rhs_tmp));
            self.indent -= 1;
            self.line("}");
            return;
        }
        if op == AugOp::Add && tgt_ty == Type::Str {
            let rhs_tmp = self.fresh_tmp();
            let rhs = self.emit_expr_val(value, ctx);
            let mut temps = Vec::new();
            let place = self.emit_mut_place_with_temps(target, ctx, &mut temps);
            self.line("{");
            self.indent += 1;
            self.line(&format!("let {} = {};", rhs_tmp, rhs));
            for (tname, tval) in temps {
                self.line(&format!("let {} = {};", tname, tval));
            }
            self.line(&format!("({}).push_str(&{});", place, rhs_tmp));
            self.indent -= 1;
            self.line("}");
            return;
        }

        let rhs_raw = if tgt_ty == Type::Float && val_ty == Type::Int {
            format!("({} as f64)", self.emit_expr_val(value, ctx))
        } else {
            self.emit_expr_val(value, ctx)
        };
        let rhs_tmp = self.fresh_tmp();
        let mut temps = Vec::new();
        let place = self.emit_mut_place_with_temps(target, ctx, &mut temps);
        self.line("{");
        self.indent += 1;
        self.line(&format!("let {} = {};", rhs_tmp, rhs_raw));
        for (tname, tval) in temps {
            self.line(&format!("let {} = {};", tname, tval));
        }
        match op {
            AugOp::Add => self.line(&format!("{} += {};", place, rhs_tmp)),
            AugOp::Sub => self.line(&format!("{} -= {};", place, rhs_tmp)),
            AugOp::Mul => self.line(&format!("{} *= {};", place, rhs_tmp)),
            AugOp::Div => self.line(&format!("{} /= {};", place, rhs_tmp)),
            AugOp::FloorDiv => {
                if tgt_ty == Type::Float {
                    self.line(&format!("{} = rat_floordiv_f({}, {});", place, place, rhs_tmp));
                } else {
                    self.line(&format!("{} = rat_floordiv({}, {});", place, place, rhs_tmp));
                }
            }
            AugOp::Mod => {
                if tgt_ty == Type::Float {
                    self.line(&format!("{} = rat_mod_f({}, {});", place, place, rhs_tmp));
                } else {
                    self.line(&format!("{} = rat_mod({}, {});", place, place, rhs_tmp));
                }
            }
        }
        self.indent -= 1;
        self.line("};");
    }

    fn emit_mut_place_no_dict_insert(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let mut temps = Vec::new();
        let s = self.emit_mut_place_with_temps(expr, ctx, &mut temps);
        assert!(temps.is_empty());
        s
    }

    pub fn emit_mut_place_with_temps(
        &mut self,
        expr: &Expr,
        ctx: &FnCtx,
        temps: &mut Vec<(String, String)>,
    ) -> String {
        match &expr.kind {
            ExprKind::Name(n) => {
                let p = self.emit_place_name(n, ctx);
                if self.typed.narrowed.contains(&expr.id) {
                    let ty = self
                        .typed
                        .node_types
                        .get(&expr.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    if matches!(ty, Type::Class(_) | Type::GenericClass(_, _)) {
                        format!("(**({}).as_mut().unwrap())", p)
                    } else {
                        format!("(*({}).as_mut().unwrap())", p)
                    }
                } else {
                    p
                }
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
                let base = self.emit_mut_place_with_temps(value, ctx, temps);
                if is_dyn {
                    format!("(*({}).__rat_get_{}_mut())", base, escape_rust_ident(name))
                } else {
                    format!("{}.{}", base, escape_rust_ident(name))
                }
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let idx_val = self.emit_expr_val(index, ctx);
                let idx_tmp = self.fresh_tmp();
                temps.push((idx_tmp.clone(), idx_val));
                let base = self.emit_mut_place_with_temps(value, ctx, temps);
                match vt {
                    Type::Dict(_, _) => format!("(*rat_dict_mut(&mut ({}), &{}))", base, idx_tmp),
                    _ => format!("(*rat_at_mut(&mut ({}), {}))", base, idx_tmp),
                }
            }
            _ => self.emit_expr_val(expr, ctx),
        }
    }
}
