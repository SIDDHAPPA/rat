//! The module `subprocess`: open files and paths among the arguments.

use super::*;

impl<'a> Checker<'a> {
    /// Checks a call that has a `Path` where the module wants a `str`, or an open file where it
    /// wants the number of one.
    pub(super) fn check_process_call(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], span: Span) -> Option<Type> {
        let ExprKind::Name(name) = &callee.kind else { return None };
        if !name.starts_with("subprocess__") {
            return None;
        }
        let is_public = name.starts_with("subprocess__Popen") || ["run", "run_bytes", "check_output", "check_output_bytes", "call", "check_call"].contains(&&name[12..]);
        if !is_public {
            return None;
        }
        let mut new = args.to_vec();
        let mut is_changed = false;
        for (i, a) in new.iter_mut().enumerate() {
            match a.name.as_deref() {
                None | Some("args") if i == 0 || a.name.is_some() => {
                    if let ExprKind::List(items) = &mut a.value.kind {
                        for item in items {
                            is_changed |= self.path_to_str(item);
                        }
                    } else {
                        is_changed |= self.path_to_str(&mut a.value);
                    }
                }
                Some("cwd") => is_changed |= self.path_to_str(&mut a.value),
                Some("stdin" | "stdout" | "stderr") => is_changed |= self.file_to_number(&mut a.value),
                None => {
                    let help = "only the command comes without a name: write `cwd=...`, `check=True` and so on";
                    let message = format!("`{}` takes its other arguments by name", unmangle_display(name));
                    self.diags.push(Diagnostic::new(message, a.span).with_help(help));
                    return Some(Type::Unknown);
                }
                _ => {}
            }
        }
        if !is_changed {
            return None;
        }
        let call = self.new_expr(ExprKind::Call { callee: Box::new(callee.clone()), args: new }, span);
        Some(self.check_instead(call_id, call, None))
    }

    fn path_to_str(&mut self, e: &mut Expr) -> bool {
        // Most arguments are plain text.
        if matches!(e.kind, ExprKind::Str(_) | ExprKind::FString(_) | ExprKind::None) {
            return false;
        }
        let is_path = self.quiet_type(e) == Type::Class("pathlib__Path".to_string());
        if is_path {
            let path = self.copy_expr(e);
            *e = self.hidden_call("str", vec![path]);
        }
        is_path
    }

    fn file_to_number(&mut self, e: &mut Expr) -> bool {
        if let ExprKind::IfElse { then, other, .. } = &mut e.kind {
            let is_changed = self.file_to_number(then);
            return self.file_to_number(other) || is_changed;
        }
        let is_file = !matches!(e.kind, ExprKind::None) && matches!(self.quiet_type(e), Type::File | Type::BinaryFile);
        if is_file {
            let file = self.copy_expr(e);
            *e = self.method_call(file, "fileno", Vec::new(), e.span);
        }
        is_file
    }
}
