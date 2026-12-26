use crate::ast::*;
use crate::codegen::{Codegen, FnCtx};
use crate::types::{escape_rust_ident, Type};

impl<'a> Codegen<'a> {
    pub fn emit_stmt(&mut self, stmt: &Stmt, ctx: &FnCtx) {
        match &stmt.kind {
            StmtKind::Pass => {}
            StmtKind::Break => self.line("break;"),
            StmtKind::Continue => self.line("continue;"),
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
                    self.line(&format!("return {};", v));
                } else {
                    self.line("return;");
                }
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
                    for s in body {
                        self.emit_stmt(s, ctx);
                    }
                    self.indent -= 1;
                }
                if let Some(eb) = else_body {
                    self.line("} else {");
                    self.indent += 1;
                    for s in eb {
                        self.emit_stmt(s, ctx);
                    }
                    self.indent -= 1;
                }
                self.line("}");
            }
            StmtKind::While { cond, body } => {
                let cs = self.emit_truthy(cond, ctx);
                self.line(&format!("while {} {{", cs));
                self.indent += 1;
                for s in body {
                    self.emit_stmt(s, ctx);
                }
                self.indent -= 1;
                self.line("}");
            }
            StmtKind::For { target, iter, body } => {
                let it_expr = self.emit_for_iter(iter, ctx);
                let it_var = self.fresh_tmp();
                self.line(&format!("for {} in {} {{", it_var, it_expr));
                self.indent += 1;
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
                for s in body {
                    self.emit_stmt(s, ctx);
                }
                self.indent -= 1;
                self.line("}");
            }
        }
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
        self.line("}");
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
                    if matches!(ty, Type::Class(_)) {
                        format!("(**({}).as_mut().unwrap())", p)
                    } else {
                        format!("(*({}).as_mut().unwrap())", p)
                    }
                } else {
                    p
                }
            }
            ExprKind::Attr { value, name } => {
                let base = self.emit_mut_place_with_temps(value, ctx, temps);
                format!("{}.{}", base, escape_rust_ident(name))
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
