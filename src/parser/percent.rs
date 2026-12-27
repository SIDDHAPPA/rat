//! Turns `"%d %s" % (a, b)` into an f-string.

use super::{Parser, SHOW_REPR, SHOW_STR};
use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};

/// `%(name)-5.2f`
struct Spec {
    name: Option<String>,
    flags: String,
    width: String,
    precision: Option<String>,
    kind: char,
}

enum Part {
    Text(String),
    Value(Spec),
}

fn split(text: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut plain = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            plain.push(c);
            continue;
        }
        if chars.next_if_eq(&'%').is_some() {
            plain.push('%');
            continue;
        }
        let mut name = None;
        if chars.next_if_eq(&'(').is_some() {
            name = Some(chars.by_ref().take_while(|c| *c != ')').collect());
        }
        let mut take = |test: fn(&char) -> bool| {
            let mut out = String::new();
            while let Some(c) = chars.next_if(test) {
                out.push(c);
            }
            out
        };
        let flags = take(|c| "-+ 0#".contains(*c));
        let width = take(char::is_ascii_digit);
        let has_dot = !take(|c| *c == '.').is_empty();
        let precision = has_dot.then(|| take(char::is_ascii_digit));
        let kind = match chars.next() {
            Some(c) if "sdifgeExXorcGFu".contains(c) => c,
            Some(c) => return Err(format!("`%{}` isn't supported in Rat", c)),
            None => return Err("incomplete format".to_string()),
        };
        if !plain.is_empty() {
            parts.push(Part::Text(std::mem::take(&mut plain)));
        }
        parts.push(Part::Value(Spec { name, flags, width, precision, kind }));
    }
    if !plain.is_empty() {
        parts.push(Part::Text(plain));
    }
    Ok(parts)
}

impl Spec {
    fn format_spec(&self) -> String {
        let has = |c| self.flags.contains(c);
        let is_text = matches!(self.kind, 's' | 'r' | 'c');
        let mut out = String::new();
        if has('-') {
            out.push('<');
        } else if !self.width.is_empty() && !(has('0') && !is_text) {
            out.push('>');
        }
        if !is_text {
            if has('+') {
                out.push('+');
            } else if has(' ') {
                out.push(' ');
            }
            if has('#') {
                out.push('#');
            }
            if has('0') && !has('-') && !self.width.is_empty() {
                out.push('0');
            }
        }
        out.push_str(&self.width);
        match (&self.precision, self.kind) {
            (Some(p), 's' | 'r') => out.push_str(&format!(".{}", if p.is_empty() { "0" } else { p })),
            (Some(p), 'f' | 'F' | 'e' | 'E' | 'g' | 'G') => {
                out.push_str(&format!(".{}", if p.is_empty() { "0" } else { p }));
            }
            _ => {}
        }
        match self.kind {
            's' | 'r' | 'c' => {}
            'i' | 'u' => out.push('d'),
            'F' => out.push('f'),
            c => out.push(c),
        }
        out
    }
}

impl Parser {
    /// The f-string for `text % values`.
    pub(super) fn percent(&mut self, text: &str, values: Expr, span: Span) -> Result<Expr, Diagnostic> {
        let split = split(text).map_err(|e| Diagnostic::new(e, span).with_help("use an f-string instead"))?;
        let wanted = split.iter().filter(|p| matches!(p, Part::Value(_))).count();
        let mut items = match values.kind.clone() {
            ExprKind::Tuple(items) => items,
            ExprKind::Name(_) if wanted > 1 => (0..wanted as i64)
                .map(|i| {
                    let index = Box::new(self.new_expr(ExprKind::Int(i), span));
                    let value = Box::new(self.new_expr(values.kind.clone(), values.span));
                    self.new_expr(ExprKind::Index { value, index }, span)
                })
                .collect(),
            _ => vec![values.clone()],
        }
        .into_iter();
        let mut parts = Vec::new();
        for p in split {
            let spec = match p {
                Part::Text(t) => {
                    parts.push(FStringPart::Text(t));
                    continue;
                }
                Part::Value(spec) => spec,
            };
            let mut value = match &spec.name {
                Some(name) => self.named_value(&values, name)?,
                None => items.next().ok_or_else(|| Diagnostic::new("not enough values for this format", span))?,
            };
            let show = match spec.kind {
                's' => Some(SHOW_STR),
                'r' => Some(SHOW_REPR),
                _ => None,
            };
            if let Some(show) = show {
                value = self.hidden_call(show, vec![value], span);
            }
            let format_spec = Some(spec.format_spec()).filter(|s| !s.is_empty());
            let spec_span = format_spec.is_some().then_some(span);
            parts.push(FStringPart::Expr { expr: Box::new(value), format_spec, spec_span });
        }
        if items.next().is_some() && !text.contains("%(") {
            return Err(Diagnostic::new("too many values for this format", span));
        }
        Ok(self.new_expr(ExprKind::FString(parts), span))
    }

    /// `values["name"]`
    fn named_value(&mut self, values: &Expr, name: &str) -> Result<Expr, Diagnostic> {
        if let ExprKind::Dict(items) = &values.kind {
            let found = items.iter().find(|(k, _)| matches!(&k.kind, ExprKind::Str(s) if s == name));
            let Some((_, value)) = found else {
                return Err(Diagnostic::new(format!("there is no value for `%({})`", name), values.span));
            };
            return Ok(crate::inherit::clone_expr_fresh(value, &mut self.next_id));
        }
        let index = Box::new(self.new_expr(ExprKind::Str(name.to_string()), values.span));
        let value = Box::new(crate::inherit::clone_expr_fresh(values, &mut self.next_id));
        Ok(self.new_expr(ExprKind::Index { value, index }, values.span))
    }

    fn new_expr(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.fresh_id(), kind, span }
    }
}
