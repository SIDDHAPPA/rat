//! What `requests` sends: `data=` and `files=`, which take values of several types.

use super::*;
use crate::check::bytes_methods::SEND_FILES;
use crate::parser::{CHAIN_NAME, JSON_DUMPS};

/// Makes the parts of an upload: the field, the file name, the content and its type.
const PART: &str = "requests__part";

impl<'a> Checker<'a> {
    fn type_of(&mut self, e: &Expr) -> Type {
        let ty = self.check_expr(e, None, false);
        self.store.deep_resolve(&ty)
    }

    pub(super) fn check_sent(&mut self, id: NodeId, name: &str, args: &[CallArg], span: Span) -> Type {
        let value = &args[0].value;
        if name == SEND_FILES {
            let new = match self.parts_of(value, span) {
                Some(new) => new,
                None => return Type::Unknown,
            };
            return self.put_instead(id, new);
        }
        let errors = self.diags.len();
        let ty = self.type_of(value);
        self.diags.truncate(errors);
        let copy = self.copy_expr(value);
        let new = match ty {
            Type::Bytes => copy,
            Type::BinaryFile | Type::File => self.content_of(copy, &ty),
            _ => {
                let all = args.iter().map(|a| self.copy_expr(&a.value)).collect();
                self.hidden_call(JSON_DUMPS, all)
            }
        };
        self.put_instead(id, new)
    }

    /// The `bytes` in a file or text.
    fn content_of(&mut self, e: Expr, ty: &Type) -> Expr {
        let span = e.span;
        match ty {
            Type::BinaryFile => self.method_call(e, "read", Vec::new(), span),
            Type::File => {
                let text = self.method_call(e, "read", Vec::new(), span);
                self.method_call(text, "encode", Vec::new(), span)
            }
            Type::Str => self.method_call(e, "encode", Vec::new(), span),
            _ => e,
        }
    }

    fn parts_of(&mut self, value: &Expr, span: Span) -> Option<Expr> {
        let pairs: Vec<(Expr, Expr)> = match &value.kind {
            ExprKind::Dict(pairs) => pairs.clone(),
            ExprKind::List(items) if items.iter().all(|i| matches!(&i.kind, ExprKind::Tuple(t) if t.len() == 2)) => {
                let pair = |i: &Expr| match &i.kind {
                    ExprKind::Tuple(t) => Some((t[0].clone(), t[1].clone())),
                    _ => None,
                };
                items.iter().filter_map(pair).collect()
            }
            _ => return self.parts_of_known(value, span),
        };
        let mut parts = Vec::new();
        for (field, file) in &pairs {
            let ty = match &file.kind {
                ExprKind::Tuple(_) => Type::Unknown,
                _ => self.type_of(file),
            };
            let field = self.copy_expr(field);
            parts.push(self.part_of(field, file, &ty)?);
        }
        Some(self.new_expr(ExprKind::List(parts), span))
    }

    /// For files that are in a variable.
    fn parts_of_known(&mut self, value: &Expr, span: Span) -> Option<Expr> {
        let ty = self.type_of(value);
        let (iter, file) = match &ty {
            Type::Dict(_, file) => {
                let dict = self.copy_expr(value);
                (self.method_call(dict, "items", Vec::new(), span), (**file).clone())
            }
            Type::List(pair) => match &**pair {
                Type::Tuple(pair) if pair.len() == 2 => (self.copy_expr(value), pair[1].clone()),
                _ => return self.push_bad_files(&ty, value.span),
            },
            Type::Unknown => return None,
            _ => return self.push_bad_files(&ty, value.span),
        };
        let name = |what: &str| format!("{}{}_{}", CHAIN_NAME, value.id.0, what);
        let names = vec![(name("k"), self.synthetic_id(), span), (name("v"), self.synthetic_id(), span)];
        let field = self.new_expr(ExprKind::Name(name("k")), span);
        let content = self.new_expr(ExprKind::Name(name("v")), value.span);
        let elt = Box::new(self.part_of(field, &content, &file)?);
        Some(self.new_expr(ExprKind::ListComp { elt, target: ForTarget::Tuple(names), iter: Box::new(iter), cond: None }, span))
    }

    fn push_bad_files(&mut self, ty: &Type, span: Span) -> Option<Expr> {
        let message = format!("`files` can't be `{}`", ty.display());
        self.diags.push(Diagnostic::new(message, span).with_help(
            "write `files={\"field\": open(path, \"rb\")}`, or `(name, data)` or `(name, data, content_type)` for the file",
        ));
        None
    }

    /// `file` is the content, or a tuple with the name, the content and perhaps its type.
    fn part_of(&mut self, field: Expr, file: &Expr, ty: &Type) -> Option<Expr> {
        let span = file.span;
        let (name, content, content_ty, kind) = match (&file.kind, ty) {
            (ExprKind::Tuple(all), _) if matches!(all.len(), 2 | 3) => {
                let content_ty = self.type_of(&all[1]);
                (self.copy_expr(&all[0]), self.copy_expr(&all[1]), content_ty, all.get(2).map(|k| self.copy_expr(k)))
            }
            (_, Type::Tuple(ts)) if matches!(ts.len(), 2 | 3) && matches!(file.kind, ExprKind::Name(_)) => {
                let mut at = |i: i64| {
                    let (value, index) = (Box::new(self.copy_expr(file)), Box::new(self.new_expr(ExprKind::Int(i), span)));
                    self.new_expr(ExprKind::Index { value, index }, span)
                };
                let (name, content) = (at(0), at(1));
                let kind = (ts.len() == 3).then(|| at(2));
                (name, content, ts[1].clone(), kind)
            }
            (_, Type::BinaryFile | Type::File) => {
                let (field, file) = (self.copy_expr(&field), self.copy_expr(file));
                let content = self.copy_expr(&file);
                let name_of = if *ty == Type::File { "requests__name_of_text" } else { "requests__name_of" };
                (self.hidden_call(name_of, vec![field, file]), content, ty.clone(), None)
            }
            _ => (self.copy_expr(&field), self.copy_expr(file), ty.clone(), None),
        };
        if !matches!(content_ty, Type::BinaryFile | Type::File | Type::Bytes | Type::Str) {
            if content_ty != Type::Unknown || matches!(file.kind, ExprKind::Tuple(_)) {
                self.push_bad_files(&content_ty, span);
            }
            return None;
        }
        let content = self.content_of(content, &content_ty);
        let mut all = vec![field, name, content];
        all.extend(kind);
        Some(self.hidden_call(PART, all))
    }
}
