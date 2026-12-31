use crate::parser::CHAIN_NAME;
use crate::names;
use crate::scope::original_names;
use crate::types::unmangle_display;
use crate::ast::*;
use crate::check::{self, Typed};
use crate::diagnostics::{Diagnostic, SourceMap, Span};
use crate::{inherit, lexer, modules, parser};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;

// ---------- Minimal zero-dependency JSON ----------

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub(crate) fn as_usize(&self) -> Option<usize> {
        match self {
            Json::Num(n) if *n >= 0.0 => Some(*n as usize),
            _ => None,
        }
    }

    pub(crate) fn obj(entries: Vec<(&str, Json)>) -> Json {
        Json::Obj(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    pub(crate) fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => {
                if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
                    out.push_str(&format!("{}", *n as i64));
                } else {
                    out.push_str(&format!("{}", n));
                }
            }
            Json::Str(s) => write_json_str(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_to(out);
                }
                out.push(']');
            }
            Json::Obj(entries) => {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_str(k, out);
                    out.push(':');
                    v.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_json_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err("unexpected EOF in JSON".into());
        };
        match b {
            b'n' => {
                self.expect_lit(b"null")?;
                Ok(Json::Null)
            }
            b't' => {
                self.expect_lit(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.expect_lit(b"false")?;
                Ok(Json::Bool(false))
            }
            b'"' => Ok(Json::Str(self.parse_str()?)),
            b'[' => self.parse_arr(),
            b'{' => self.parse_obj(),
            b'-' | b'0'..=b'9' => self.parse_num(),
            _ => Err(format!("unexpected byte `{}` in JSON", b as char)),
        }
    }

    fn expect_lit(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err("invalid JSON literal".into())
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "truncated \\u escape".to_string())?;
        let s = std::str::from_utf8(slice).map_err(|_| "invalid \\u escape".to_string())?;
        let v = u16::from_str_radix(s, 16).map_err(|_| "invalid \\u hex".to_string())?;
        self.pos += 4;
        Ok(v)
    }

    fn parse_str(&mut self) -> Result<String, String> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| "unterminated escape".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            let combined =
                                0x10000 + (((code - 0xD800) as u32) << 10) + ((low - 0xDC00) as u32);
                            if let Some(ch) = char::from_u32(combined) {
                                out.push(ch);
                            }
                        } else if let Some(ch) = char::from_u32(code as u32) {
                            out.push(ch);
                        }
                    }
                    other => return Err(format!("invalid escape `\\{}`", other as char)),
                }
            } else {
                let rest = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                let ch = rest.chars().next().unwrap();
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_arr(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b']') => {
                    self.pos += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err("expected `,` or `]` in JSON array".into()),
            }
        }
    }

    fn parse_obj(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Obj(entries));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err("expected string key in JSON object".into());
            }
            let key = self.parse_str()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err("expected `:` in JSON object".into());
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b'}') => {
                    self.pos += 1;
                    return Ok(Json::Obj(entries));
                }
                _ => return Err("expected `,` or `}` in JSON object".into()),
            }
        }
    }

    fn parse_num(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-') {
                self.pos += 1;
            } else {
                break;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "invalid JSON number".to_string())?;
        let n: f64 = s.parse().map_err(|_| format!("invalid JSON number `{}`", s))?;
        Ok(Json::Num(n))
    }
}

pub(crate) fn parse_json(input: &str) -> Result<Json, String> {
    JsonParser::new(input).parse_value()
}

// ---------- LSP Framing ----------

pub(crate) fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<Json>, String> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("failed reading LSP header: {}", e))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("Content-Length") {
                content_length = Some(
                    v.trim()
                        .parse::<usize>()
                        .map_err(|_| format!("invalid Content-Length `{}`", v.trim()))?,
                );
            }
        }
    }
    let len = content_length.ok_or_else(|| "missing Content-Length header".to_string())?;
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("failed reading LSP body: {}", e))?;
    let text = String::from_utf8(buf).map_err(|_| "LSP body is not valid UTF-8".to_string())?;
    parse_json(&text).map(Some)
}

pub(crate) fn write_message<W: Write>(writer: &mut W, msg: &Json) -> Result<(), String> {
    let body = msg.to_json();
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)
        .and_then(|_| writer.flush())
        .map_err(|e| format!("failed writing LSP message: {}", e))
}

// ---------- URI & Position Helpers ----------

fn uri_to_path(uri: &str) -> String {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    let path = percent_decode(raw);
    // `/c:/folder/a.rat` on Windows.
    match path.strip_prefix('/') {
        Some(rest) if cfg!(windows) && rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => path,
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn path_to_uri(path: &str) -> String {
    let abs = if Path::new(path).is_absolute() {
        path.to_string()
    } else {
        std::fs::canonicalize(path)
            .map(|p| crate::driver::plain_path(&p))
            .unwrap_or_else(|_| path.to_string())
    };
    let abs = if cfg!(windows) { abs.replace('\\', "/") } else { abs };
    let mut out = String::from("file://");
    if !abs.starts_with('/') {
        out.push('/');
    }
    for b in abs.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn pos_to_offset(src: &str, line0: usize, col0_utf16: usize) -> usize {
    let mut cur_line = 0usize;
    let mut line_start = 0usize;
    for (idx, b) in src.bytes().enumerate() {
        if cur_line == line0 {
            line_start = idx;
            break;
        }
        if b == b'\n' {
            cur_line += 1;
            line_start = idx + 1;
        }
    }
    if cur_line < line0 {
        return src.len();
    }
    let line_slice = src[line_start..]
        .split('\n')
        .next()
        .unwrap_or("")
        .strip_suffix('\r')
        .unwrap_or_else(|| src[line_start..].split('\n').next().unwrap_or(""));
    let mut utf16 = 0usize;
    for (off, ch) in line_slice.char_indices() {
        if utf16 >= col0_utf16 {
            return line_start + off;
        }
        utf16 += ch.len_utf16();
    }
    line_start + line_slice.len()
}

fn offset_to_line_col(src: &str, offset: usize) -> (usize, usize) {
    let clamped = offset.min(src.len());
    let mut line = 0usize;
    let mut col_utf16 = 0usize;
    for ch in src[..clamped].chars() {
        if ch == '\n' {
            line += 1;
            col_utf16 = 0;
        } else {
            col_utf16 += ch.len_utf16();
        }
    }
    (line, col_utf16)
}

fn span_to_lsp_range(span: Span, src: &str) -> Json {
    let (sl, sc) = if span.line > 0 && span.col > 0 {
        (span.line - 1, span.col - 1)
    } else {
        offset_to_line_col(src, span.start)
    };
    let end_off = if span.end > span.start {
        span.end.min(src.len())
    } else {
        span.start.min(src.len())
    };
    let (el, ec) = if end_off > span.start {
        offset_to_line_col(src, end_off)
    } else {
        (sl, sc + 1)
    };
    Json::obj(vec![
        (
            "start",
            Json::obj(vec![
                ("line", Json::Num(sl as f64)),
                ("character", Json::Num(sc as f64)),
            ]),
        ),
        (
            "end",
            Json::obj(vec![
                ("line", Json::Num(el as f64)),
                ("character", Json::Num(ec as f64)),
            ]),
        ),
    ])
}

fn span_contains(span: Span, offset: usize) -> bool {
    span.file == 0 && span.start <= offset && offset < span.end.max(span.start + 1)
}

// ---------- Document State & Analysis ----------

struct DocState {
    src: String,
    raw_program: Option<Program>,
    map: SourceMap,
    typed: Option<Typed>,
    diags: Vec<Diagnostic>,
}

fn analyze_doc(src: &str, path: &str) -> DocState {
    let src = &*crate::lexer::plain_lines(src);
    match modules::load_project(src, path) {
        Ok((mut program, map)) => {
            let raw_program = program.clone();
            let mut diags = Vec::new();
            let mut typed = None;
            if let Err(ds) = names::separate(&mut program)
                .and_then(|()| inherit::desugar_inheritance(&mut program))
            {
                diags.extend(ds);
            } else {
                match check::check(&mut program) {
                    Ok(t) => typed = Some(t),
                    Err(ds) => diags.extend(ds),
                }
            }
            DocState {
                src: src.to_string(),
                raw_program: Some(raw_program),
                map,
                typed,
                diags,
            }
        }
        Err((diags, map)) => {
            // Fall back to single-file parse so outline keeps working while editing.
            let raw_program = lexer::lex(src)
                .ok()
                .and_then(|mut toks| {
                    lexer::set_file(&mut toks, 0);
                    parser::parse_with(toks, 0, 0).ok()
                });
            DocState {
                src: src.to_string(),
                raw_program,
                map,
                typed: None,
                diags,
            }
        }
    }
}

fn diagnostics_notification(uri: &str, doc: &DocState) -> Json {
    let items: Vec<Json> = doc
        .diags
        .iter()
        .map(|d| {
            let (fname, fsrc) = doc.map.get(d.span.file);
            let msg = if d.span.file == 0 {
                match &d.help {
                    Some(h) => format!("{} (help: {})", d.message, h),
                    None => d.message.clone(),
                }
            } else {
                format!("{} (in {}:{})", d.message, fname, d.span.line)
            };
            let range = if d.span.file == 0 {
                span_to_lsp_range(d.span, fsrc)
            } else {
                span_to_lsp_range(Span::dummy(), &doc.src)
            };
            Json::obj(vec![
                ("range", range),
                ("severity", Json::Num(1.0)), // Error
                ("source", Json::Str("rat".into())),
                ("message", Json::Str(msg)),
            ])
        })
        .collect();
    Json::obj(vec![
        ("jsonrpc", Json::Str("2.0".into())),
        ("method", Json::Str("textDocument/publishDiagnostics".into())),
        (
            "params",
            Json::obj(vec![
                ("uri", Json::Str(uri.to_string())),
                ("diagnostics", Json::Arr(items)),
            ]),
        ),
    ])
}

// ---------- Hover ----------

fn format_sig_hover(sig: &check::FuncSig) -> String {
    let kw = if sig.extern_rust_path.is_some() {
        "extern def"
    } else if sig.is_async {
        "async def"
    } else {
        "def"
    };
    let mut parts = Vec::new();
    if sig.has_self {
        parts.push("self".to_string());
    }
    for p in &sig.params {
        parts.push(format!("{}: {}", p.name, p.ty.display()));
    }
    let ret = if sig.is_async {
        format!("Task[{}]", sig.ret.display())
    } else {
        sig.ret.display()
    };
    format!("```rat\n{} {}({}) -> {}\n```", kw, unmangle_display(&sig.name), parts.join(", "), ret)
}

fn find_expr_at(expr: &Expr, offset: usize) -> Option<&Expr> {
    if !span_contains(expr.span, offset) {
        return None;
    }
    let child = match &expr.kind {
        ExprKind::Unary { expr: e, .. } | ExprKind::Await(e) => find_expr_at(e, offset),
        ExprKind::Lambda { body, .. } => find_expr_at(body, offset),
        ExprKind::IfElse { cond, then, other } => {
            [cond, then, other].into_iter().find_map(|e| find_expr_at(e, offset))
        }
        ExprKind::Binary { left, right, .. } => {
            find_expr_at(left, offset).or_else(|| find_expr_at(right, offset))
        }
        ExprKind::Compare { left, ops } => find_expr_at(left, offset)
            .or_else(|| ops.iter().find_map(|(_, e)| find_expr_at(e, offset))),
        ExprKind::Call { callee, args } => find_expr_at(callee, offset)
            .or_else(|| args.iter().find_map(|a| find_expr_at(&a.value, offset))),
        ExprKind::Attr { value, .. } => find_expr_at(value, offset),
        ExprKind::Index { value, index } => {
            find_expr_at(value, offset).or_else(|| find_expr_at(index, offset))
        }
        ExprKind::Slice {
            value,
            start,
            stop,
            step,
        } => find_expr_at(value, offset)
            .or_else(|| start.as_deref().and_then(|e| find_expr_at(e, offset)))
            .or_else(|| stop.as_deref().and_then(|e| find_expr_at(e, offset)))
            .or_else(|| step.as_deref().and_then(|e| find_expr_at(e, offset))),
        ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => {
            es.iter().find_map(|e| find_expr_at(e, offset))
        }
        ExprKind::Dict(pairs) => pairs
            .iter()
            .find_map(|(k, v)| find_expr_at(k, offset).or_else(|| find_expr_at(v, offset))),
        ExprKind::ListComp {
            elt, iter, cond, ..
        }
        | ExprKind::SetComp {
            elt, iter, cond, ..
        }
        | ExprKind::DictComp {
            elt, iter, cond, ..
        }
        | ExprKind::Generator {
            elt, iter, cond, ..
        } => find_expr_at(elt, offset)
            .or_else(|| find_expr_at(iter, offset))
            .or_else(|| cond.as_deref().and_then(|e| find_expr_at(e, offset))),
        ExprKind::FString(parts) => parts.iter().find_map(|p| match p {
            FStringPart::Expr { expr: e, .. } => find_expr_at(e, offset),
            FStringPart::Text(_) => None,
        }),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_) | ExprKind::Bytes(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_) => None,
    };
    child.or(Some(expr))
}

struct Enclosing<'a> {
    /// Name of the class or enum around `func`.
    owner: Option<&'a str>,
    func: Option<&'a FnDef>,
    expr: Option<&'a Expr>,
}

fn find_in_stmts(stmts: &[Stmt], offset: usize) -> Option<&Expr> {
    for s in stmts {
        if let Some(e) = find_in_stmt(s, offset) {
            return Some(e);
        }
    }
    None
}

fn find_in_stmt(stmt: &Stmt, offset: usize) -> Option<&Expr> {
    match &stmt.kind {
        StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
            find_expr_at(value, offset).or_else(|| find_expr_at(target, offset))
        }
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) => find_expr_at(e, offset),
        StmtKind::Raise(e, cause) => e.iter().chain(cause).find_map(|e| find_expr_at(e, offset)),
        StmtKind::Assert { cond, msg } => find_expr_at(cond, offset)
            .or_else(|| msg.as_ref().and_then(|m| find_expr_at(m, offset))),
        StmtKind::If {
            branches,
            else_body,
        } => branches
            .iter()
            .find_map(|(c, b)| find_expr_at(c, offset).or_else(|| find_in_stmts(b, offset)))
            .or_else(|| else_body.as_deref().and_then(|b| find_in_stmts(b, offset))),
        StmtKind::While { cond, body } => {
            find_expr_at(cond, offset).or_else(|| find_in_stmts(body, offset))
        }
        StmtKind::For { iter, body, .. } => {
            find_expr_at(iter, offset).or_else(|| find_in_stmts(body, offset))
        }
        StmtKind::Try {
            body,
            handlers,
            else_body,
            finally_body,
        } => find_in_stmts(body, offset)
            .or_else(|| handlers.iter().find_map(|h| find_in_stmts(&h.body, offset)))
            .or_else(|| else_body.as_deref().and_then(|b| find_in_stmts(b, offset)))
            .or_else(|| {
                finally_body
                    .as_deref()
                    .and_then(|b| find_in_stmts(b, offset))
            }),
        StmtKind::Delete(targets) => targets.iter().find_map(|t| find_expr_at(t, offset)),
        StmtKind::With { ctx_expr, body, .. } => {
            find_expr_at(ctx_expr, offset).or_else(|| find_in_stmts(body, offset))
        }
        StmtKind::Match { subject, arms } => find_expr_at(subject, offset).or_else(|| {
            arms.iter().find_map(|a| {
                a.guard
                    .as_ref()
                    .and_then(|g| find_expr_at(g, offset))
                    .or_else(|| find_in_stmts(&a.body, offset))
            })
        }),
        StmtKind::Return(None)
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => None,
    }
}

fn find_enclosing<'a>(program: &'a Program, offset: usize) -> Enclosing<'a> {
    for item in &program.items {
        match item {
            TopItem::Func(f) => {
                if span_contains(f.span, offset) {
                    let e = find_in_stmts(&f.body, offset);
                    return Enclosing {
                        owner: None,
                        func: Some(f),
                        expr: e,
                    };
                }
            }
            TopItem::Class(c) => {
                if span_contains(c.span, offset) {
                    for m in &c.methods {
                        if span_contains(m.span, offset) {
                            let e = find_in_stmts(&m.body, offset);
                            return Enclosing {
                                owner: Some(&c.name),
                                func: Some(m),
                                expr: e,
                            };
                        }
                    }
                    for fld in &c.fields {
                        if let Some(d) = &fld.default {
                            if let Some(e) = find_expr_at(d, offset) {
                                return Enclosing {
                                    owner: None,
                                    func: None,
                                    expr: Some(e),
                                };
                            }
                        }
                    }
                }
            }
            TopItem::Enum(e) => {
                if span_contains(e.span, offset) {
                    for m in &e.methods {
                        if span_contains(m.span, offset) {
                            let ex = find_in_stmts(&m.body, offset);
                            return Enclosing {
                                owner: Some(&e.name),
                                func: Some(m),
                                expr: ex,
                            };
                        }
                    }
                }
            }
            TopItem::Stmt(s) => {
                if let Some(e) = find_in_stmt(s, offset) {
                    return Enclosing {
                        owner: None,
                        func: None,
                        expr: Some(e),
                    };
                }
            }
            _ => {}
        }
    }
    Enclosing {
        owner: None,
        func: None,
        expr: None,
    }
}

impl Enclosing<'_> {
    /// Type of a local variable, a parameter or `self` in this function.
    fn var_type(&self, name: &str, typed: &Typed) -> Option<crate::types::Type> {
        let fid = self.func.map_or(crate::check::TOPLEVEL_ID, |f| f.id);
        self.params(typed)
            .into_iter()
            .find(|(n, _)| n == name)
            .map(|(_, ty)| ty)
            .or_else(|| {
                let locals = typed.locals.get(&fid)?;
                let comp_var = || {
                    locals.iter().find(|(n, _)| original_names(n) == name).map(|(_, ty)| ty)
                };
                locals.get(name).or_else(comp_var).cloned()
            })
    }

    fn params(&self, typed: &Typed) -> Vec<(String, crate::types::Type)> {
        let Some(f) = self.func else {
            return Vec::new();
        };
        let key = match self.owner {
            Some(o) => method_key(o, f),
            None => f.name.clone(),
        };
        let mut out = Vec::new();
        if let Some(o) = self.owner {
            if typed.classes.contains_key(o) {
                out.push(("self".to_string(), crate::types::Type::Class(o.to_string())));
            } else if typed.enums.contains_key(o) {
                out.push((
                    "self".to_string(),
                    crate::types::Type::Enum(o.to_string(), Vec::new()),
                ));
            }
        }
        if let Some(sig) = typed.func_sigs.get(&key) {
            out.extend(
                sig.params
                    .iter()
                    .filter(|p| original_names(&p.name) != "self")
                    .map(|p| (p.name.clone(), p.ty.clone())),
            );
        }
        out
    }
}

/// Where the signature of a method is.
fn method_key(class: &str, m: &FnDef) -> String {
    match m.is_async {
        true => crate::lift::method_fn(class, &m.name),
        false => format!("{}::{}", class, m.name),
    }
}

fn handle_hover(doc: &DocState, line0: usize, col0: usize) -> Json {
    let Some(program) = &doc.raw_program else {
        return Json::Null;
    };
    let offset = pos_to_offset(&doc.src, line0, col0);

    // Direct declaration header hovers.
    if let Some(typed) = &doc.typed {
        for item in &program.items {
            match item {
                TopItem::Func(f) if span_contains(f.name_span, offset) => {
                    if let Some(sig) = typed.func_sigs.get(&f.name) {
                        return hover_markdown(&format_sig_hover(sig));
                    }
                }
                TopItem::ExternFunc(ef) if span_contains(ef.name_span, offset) => {
                    if let Some(sig) = typed.func_sigs.get(&ef.name) {
                        return hover_markdown(&format_sig_hover(sig));
                    }
                }
                TopItem::Class(c) => {
                    for m in &c.methods {
                        if span_contains(m.name_span, offset) {
                            let key = method_key(&c.name, m);
                            if let Some(sig) = typed.func_sigs.get(&key) {
                                return hover_markdown(&format_sig_hover(sig));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let enc = find_enclosing(program, offset);
    let Some(expr) = enc.expr else {
        return Json::Null;
    };
    let Some(typed) = &doc.typed else {
        return Json::Null;
    };
    let text = match &expr.kind {
        ExprKind::Name(n) => {
            if let Some(sig) = typed.func_sigs.get(n) {
                format_sig_hover(sig)
            } else if typed.protocols.contains_key(n) {
                format!("```rat\nclass {}(Protocol)\n```", unmangle_display(n))
            } else if typed.classes.contains_key(n) {
                format!("```rat\nclass {}\n```", unmangle_display(n))
            } else if let Some(ty) = typed.node_types.get(&expr.id) {
                format!("```rat\n{}: {}\n```", n, ty.display())
            } else {
                return Json::Null;
            }
        }
        ExprKind::Attr { name, .. } => {
            if let Some(ty) = typed.node_types.get(&expr.id) {
                format!("```rat\n{}: {}\n```", name, ty.display())
            } else {
                return Json::Null;
            }
        }
        _ => {
            if let Some(ty) = typed.node_types.get(&expr.id) {
                format!("```rat\n{}\n```", ty.display())
            } else {
                return Json::Null;
            }
        }
    };
    hover_markdown(&text)
}

fn hover_markdown(md: &str) -> Json {
    Json::obj(vec![(
        "contents",
        Json::obj(vec![
            ("kind", Json::Str("markdown".into())),
            ("value", Json::Str(md.to_string())),
        ]),
    )])
}

// ---------- Definition ----------

fn find_first_assign_span(stmts: &[Stmt], name: &str) -> Option<Span> {
    for s in stmts {
        match &s.kind {
            StmtKind::Declare(n, _, span) if n == name => return Some(*span),
            StmtKind::Assign { target, .. } => {
                if let ExprKind::Name(n) = &target.kind {
                    if n == name {
                        return Some(target.span);
                    }
                } else if let ExprKind::Tuple(elts) = &target.kind {
                    for e in elts {
                        if let ExprKind::Name(n) = &e.kind {
                            if n == name {
                                return Some(e.span);
                            }
                        }
                    }
                }
            }
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (_, b) in branches {
                    if let Some(sp) = find_first_assign_span(b, name) {
                        return Some(sp);
                    }
                }
                if let Some(eb) = else_body {
                    if let Some(sp) = find_first_assign_span(eb, name) {
                        return Some(sp);
                    }
                }
            }
            StmtKind::While { body, .. } | StmtKind::For { body, .. } => {
                if let Some(sp) = find_first_assign_span(body, name) {
                    return Some(sp);
                }
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                if let Some(sp) = find_first_assign_span(body, name) {
                    return Some(sp);
                }
                for h in handlers {
                    if let Some((hn, _, hs)) = &h.name {
                        if hn == name {
                            return Some(*hs);
                        }
                    }
                    if let Some(sp) = find_first_assign_span(&h.body, name) {
                        return Some(sp);
                    }
                }
                if let Some(eb) = else_body {
                    if let Some(sp) = find_first_assign_span(eb, name) {
                        return Some(sp);
                    }
                }
                if let Some(fb) = finally_body {
                    if let Some(sp) = find_first_assign_span(fb, name) {
                        return Some(sp);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn find_top_def_span(program: &Program, name: &str) -> Option<Span> {
    for item in &program.items {
        match item {
            TopItem::Func(f) if f.name == name => return Some(f.name_span),
            TopItem::ExternFunc(ef) if ef.name == name => return Some(ef.name_span),
            TopItem::Class(c) if c.name == name => return Some(c.span),
            TopItem::Enum(e) if e.name == name => return Some(e.name_span),
            _ => {}
        }
    }
    // Check mangled names from imported modules (`prefix__name`).
    let suffix = format!("__{}", name);
    for item in &program.items {
        match item {
            TopItem::Func(f) if f.name.ends_with(&suffix) => return Some(f.name_span),
            TopItem::ExternFunc(ef) if ef.name.ends_with(&suffix) => return Some(ef.name_span),
            TopItem::Class(c) if c.name.ends_with(&suffix) => return Some(c.span),
            TopItem::Enum(e) if e.name.ends_with(&suffix) => return Some(e.name_span),
            _ => {}
        }
    }
    None
}

fn class_name_of_type(ty: &crate::types::Type) -> Option<&str> {
    match ty {
        crate::types::Type::Class(c)
        | crate::types::Type::Protocol(c)
        | crate::types::Type::GenericClass(c, _)
        | crate::types::Type::Enum(c, _) => Some(c.as_str()),
        crate::types::Type::Optional(inner) => class_name_of_type(inner),
        _ => None,
    }
}

fn handle_definition(doc: &DocState, line0: usize, col0: usize) -> Json {
    let Some(program) = &doc.raw_program else {
        return Json::Null;
    };
    let offset = pos_to_offset(&doc.src, line0, col0);
    let enc = find_enclosing(program, offset);
    let Some(expr) = enc.expr else {
        return Json::Null;
    };

    let def_span = match &expr.kind {
        ExprKind::Name(n) => {
            let local_sp = enc.func.and_then(|f| {
                f.params
                    .iter()
                    .find(|p| p.name == *n)
                    .map(|p| p.span)
                    .or_else(|| find_first_assign_span(&f.body, n))
            });
            local_sp
                .or_else(|| find_top_def_span(program, n))
                .or_else(|| {
                    let top_stmts: Vec<Stmt> = program
                        .items
                        .iter()
                        .filter_map(|it| match it {
                            TopItem::Stmt(s) => Some(s.clone()),
                            _ => None,
                        })
                        .collect();
                    find_first_assign_span(&top_stmts, n)
                })
        }
        ExprKind::Attr { value, name } => {
            let cn = doc
                .typed
                .as_ref()
                .and_then(|t| t.node_types.get(&value.id))
                .and_then(class_name_of_type);
            if let Some(cn) = cn {
                program.items.iter().find_map(|item| {
                    if let TopItem::Class(c) = item {
                        if c.name == cn {
                            if let Some(fld) = c.fields.iter().find(|f| f.name == *name) {
                                return Some(fld.span);
                            }
                            if let Some(m) = c.methods.iter().find(|m| m.name == *name) {
                                return Some(m.name_span);
                            }
                        }
                    }
                    None
                })
            } else {
                None
            }
        }
        _ => None,
    };

    let Some(span) = def_span else {
        return Json::Null;
    };
    let (fname, fsrc) = doc.map.get(span.file);
    Json::obj(vec![
        ("uri", Json::Str(path_to_uri(fname))),
        ("range", span_to_lsp_range(span, fsrc)),
    ])
}

// ---------- Document Symbols ----------

fn handle_document_symbols(doc: &DocState) -> Json {
    let Some(program) = &doc.raw_program else {
        return Json::Arr(Vec::new());
    };
    let mut syms = Vec::new();
    let mut seen_vars = HashSet::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) if f.span.file == 0 => {
                syms.push(Json::obj(vec![
                    ("name", Json::Str(f.name.clone())),
                    ("kind", Json::Num(12.0)), // Function
                    ("range", span_to_lsp_range(f.span, &doc.src)),
                    ("selectionRange", span_to_lsp_range(f.name_span, &doc.src)),
                ]));
            }
            TopItem::ExternFunc(ef) if ef.span.file == 0 => {
                syms.push(Json::obj(vec![
                    ("name", Json::Str(ef.name.clone())),
                    ("kind", Json::Num(12.0)), // Function
                    ("range", span_to_lsp_range(ef.span, &doc.src)),
                    ("selectionRange", span_to_lsp_range(ef.name_span, &doc.src)),
                ]));
            }
            TopItem::Class(c) if c.span.file == 0 => {
                let mut children = Vec::new();
                for fld in &c.fields {
                    children.push(Json::obj(vec![
                        ("name", Json::Str(fld.name.clone())),
                        ("kind", Json::Num(8.0)), // Field
                        ("range", span_to_lsp_range(fld.span, &doc.src)),
                        ("selectionRange", span_to_lsp_range(fld.span, &doc.src)),
                    ]));
                }
                for m in &c.methods {
                    children.push(Json::obj(vec![
                        ("name", Json::Str(m.name.clone())),
                        ("kind", Json::Num(6.0)), // Method
                        ("range", span_to_lsp_range(m.span, &doc.src)),
                        ("selectionRange", span_to_lsp_range(m.name_span, &doc.src)),
                    ]));
                }
                syms.push(Json::obj(vec![
                    ("name", Json::Str(c.name.clone())),
                    ("kind", Json::Num(5.0)), // Class
                    ("range", span_to_lsp_range(c.span, &doc.src)),
                    ("selectionRange", span_to_lsp_range(c.span, &doc.src)),
                    ("children", Json::Arr(children)),
                ]));
            }
            TopItem::Enum(e) if e.span.file == 0 => {
                let mut children = Vec::new();
                for v in &e.variants {
                    children.push(Json::obj(vec![
                        ("name", Json::Str(v.name.clone())),
                        ("kind", Json::Num(22.0)), // EnumMember
                        ("range", span_to_lsp_range(v.span, &doc.src)),
                        ("selectionRange", span_to_lsp_range(v.name_span, &doc.src)),
                    ]));
                }
                for m in &e.methods {
                    children.push(Json::obj(vec![
                        ("name", Json::Str(m.name.clone())),
                        ("kind", Json::Num(6.0)), // Method
                        ("range", span_to_lsp_range(m.span, &doc.src)),
                        ("selectionRange", span_to_lsp_range(m.name_span, &doc.src)),
                    ]));
                }
                syms.push(Json::obj(vec![
                    ("name", Json::Str(e.name.clone())),
                    ("kind", Json::Num(10.0)), // Enum
                    ("range", span_to_lsp_range(e.span, &doc.src)),
                    ("selectionRange", span_to_lsp_range(e.name_span, &doc.src)),
                    ("children", Json::Arr(children)),
                ]));
            }
            TopItem::Stmt(s) if s.span.file == 0 => {
                if let StmtKind::Assign { target, .. } = &s.kind {
                    if let ExprKind::Name(n) = &target.kind {
                        if !n.starts_with(CHAIN_NAME) && seen_vars.insert(n.clone()) {
                            syms.push(Json::obj(vec![
                                ("name", Json::Str(n.clone())),
                                ("kind", Json::Num(13.0)), // Variable
                                ("range", span_to_lsp_range(s.span, &doc.src)),
                                ("selectionRange", span_to_lsp_range(target.span, &doc.src)),
                            ]));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Json::Arr(syms)
}

// ---------- Completion & Inlay Hints ----------

fn completion_item(label: &str, kind: f64, detail: Option<&str>) -> Json {
    let mut fields = vec![
        ("label", Json::Str(label.to_string())),
        ("kind", Json::Num(kind)),
    ];
    if let Some(d) = detail {
        fields.push(("detail", Json::Str(d.to_string())));
    }
    Json::obj(fields)
}

/// The names in the standard modules, as in docs/14-standard-library.md.
const STD_NAMES: &[(&str, &str)] = &[
    ("asyncio", "gather run sleep"),
    ("base64", "b64decode b64encode standard_b64decode standard_b64encode urlsafe_b64decode urlsafe_b64encode"),
    ("bisect", "bisect bisect_left bisect_right insort insort_left insort_right"),
    ("collections", "Counter OrderedDict defaultdict deque"),
    ("copy", "copy deepcopy"),
    ("csv", "DictReader DictWriter reader writer"),
    ("dataclasses", "asdict astuple dataclass field replace"),
    ("datetime", "date datetime timedelta"),
    ("fractions", "Fraction"),
    ("functools", "cache lru_cache partial reduce wraps"),
    ("glob", "glob"),
    ("hashlib", "file_digest md5 new pbkdf2_hmac sha1 sha224 sha256 sha384 sha512"),
    ("hmac", "compare_digest digest new"),
    ("heapq", "heapify heappop heappush heappushpop heapreplace nlargest nsmallest"),
    (
        "itertools",
        "accumulate chain combinations combinations_with_replacement compress count cycle \
         dropwhile filterfalse islice pairwise permutations product repeat takewhile",
    ),
    ("json", "JSONDecodeError dump dumps load loads"),
    (
        "logging",
        "CRITICAL DEBUG ERROR INFO WARNING basicConfig critical debug error exception \
         getLogger info log warning",
    ),
    (
        "math",
        "acos asin atan atan2 cbrt ceil comb cos cosh degrees e exp expm1 fabs factorial floor \
         fmod gcd hypot inf isclose isfinite isinf isnan isqrt lcm log log10 log1p log2 nan \
         perm pi pow prod radians sin sinh sqrt tan tanh tau trunc",
    ),
    (
        "operator",
        "add and_ attrgetter concat contains eq floordiv ge getitem gt itemgetter le lt mod \
         mul ne neg not_ or_ pow sub truediv truth xor",
    ),
    (
        "os",
        "chdir cpu_count environ getcwd getenv getpid linesep listdir makedirs mkdir name path \
         read_text remove rename replace rmdir sep unlink urandom walk write_text",
    ),
    (
        "os.path",
        "abspath basename dirname exists expanduser getmtime getsize isabs isdir isfile join \
         normpath realpath relpath split splitext",
    ),
    ("pathlib", "Path"),
    ("queue", "Empty Full LifoQueue PriorityQueue Queue SimpleQueue"),
    ("random", "Random choice choices expovariate gauss randint random randrange sample seed shuffle uniform"),
    (
        "re",
        "DOTALL I IGNORECASE M MULTILINE S VERBOSE X compile escape findall finditer fullmatch \
         match search split sub subn",
    ),
    (
        "statistics",
        "fmean geometric_mean mean median median_high median_low mode multimode pstdev \
         pvariance stdev variance",
    ),
    ("string", "ascii_letters ascii_lowercase ascii_uppercase digits hexdigits octdigits punctuation"),
    (
        "sys",
        "argv byteorder exit getrecursionlimit maxsize platform setrecursionlimit stderr stdin \
         stdout",
    ),
    ("textwrap", "dedent fill indent shorten wrap"),
    ("time", "monotonic monotonic_ns perf_counter perf_counter_ns sleep time time_ns"),
    ("sqlite3", "Connection Cursor DataError DatabaseError Error IntegrityError InterfaceError InternalError NotSupportedError OperationalError ProgrammingError Row Warning complete_statement connect sqlite_version"),
    ("argparse", "ArgumentDefaultsHelpFormatter ArgumentParser ArgumentTypeError BooleanOptionalAction HelpFormatter Namespace ONE_OR_MORE OPTIONAL REMAINDER RawDescriptionHelpFormatter RawTextHelpFormatter SUPPRESS ZERO_OR_MORE"),
    ("subprocess", "CalledProcessError CompletedProcess DEVNULL PIPE Popen STDOUT SubprocessError TimeoutExpired call check_call check_output getoutput getstatusoutput list2cmdline run"),
    ("requests", "ChunkedEncodingError ConnectTimeout ConnectionError HTTPError InvalidHeader InvalidSchema InvalidURL JSONDecodeError MissingSchema ReadTimeout RequestException Response SSLError Timeout TooManyRedirects delete exceptions get head options patch post put request"),
    ("web", "Request Response escape redirect send_file serve"),
];

/// The document with the unfinished line `line0` replaced, so that the rest of it can be checked.
fn without_line(doc: &DocState, uri: &str, line0: usize) -> DocState {
    let lines: Vec<&str> = doc.src.split('\n').collect();
    let line = lines.get(line0).copied().unwrap_or("");
    let width = |l: &str| l.len() - l.trim_start().len();
    let indent = &line[..width(line)];
    let next = lines.iter().skip(line0 + 1).find(|l| !l.trim().is_empty());
    let starts_block = next.is_some_and(|l| width(l) > indent.len());
    // `pass` can leave a function without a result, and `raise` can't.
    let fillers: &[&str] = if starts_block { &["if True:"] } else { &["pass", "raise Exception()"] };
    let mut best = None;
    for filler in fillers {
        let filled = format!("{}{}", indent, filler);
        let mut patched = lines.clone();
        if let Some(l) = patched.get_mut(line0) {
            *l = &filled;
        }
        let state = analyze_doc(&patched.join("\n"), &uri_to_path(uri));
        if state.typed.is_some() {
            return state;
        }
        best.get_or_insert(state);
    }
    best.expect("there is at least one filler")
}

/// The names that the imports of `src` make, each with the name it has in the merged program.
/// The last value tells whether it is a module.
fn imported_names(src: &str) -> Vec<(String, String, bool)> {
    let program = lexer::lex(src).ok().and_then(|toks| parser::parse_with(toks, 0, 0).ok());
    let mut found = Vec::new();
    for item in program.into_iter().flat_map(|p| p.items) {
        match item {
            TopItem::Import(ImportStmt::Import { module, alias, .. }) => {
                let prefix = module.replace('.', "__");
                found.push((alias.unwrap_or(module), prefix, true));
            }
            TopItem::Import(ImportStmt::FromImport { module, names, .. }) => {
                let prefix = module.replace('.', "__");
                for (name, alias) in names {
                    let target = format!("{}__{}", prefix, name);
                    found.push((alias.unwrap_or(name), target, false));
                }
            }
            _ => {}
        }
    }
    found
}

/// The kind and the description of a function, class, enum or protocol.
fn describe_definition(typed: &Typed, name: &str) -> Option<(f64, String)> {
    if let Some(sig) = typed.func_sigs.get(name) {
        Some((3.0, sig.ret.display()))
    } else if typed.enums.contains_key(name) {
        Some((13.0, "enum".to_string()))
    } else if typed.protocols.contains_key(name) {
        Some((8.0, "Protocol".to_string()))
    } else if typed.classes.contains_key(name) {
        Some((7.0, "class".to_string()))
    } else {
        None
    }
}

fn handle_completion(doc: &DocState, uri: &str, line0: usize, col0: usize) -> Json {
    let lines: Vec<&str> = doc.src.split('\n').collect();
    let cur_line = lines.get(line0).copied().unwrap_or("");
    let cursor = pos_to_offset(&doc.src, line0, col0);
    let line_start = doc.src[..cursor].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &doc.src[line_start..cursor];

    // Check if completing after `<receiver>.<partial>`.
    let mut items = Vec::new();
    if let Some(dot_idx) = prefix.rfind('.') {
        let partial = &prefix[dot_idx + 1..];
        if partial.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            let before_dot = prefix[..dot_idx].trim_end();
            let recv_name: String = before_dot
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect::<String>()
                .chars()
                .rev()
                .collect();

            if !recv_name.is_empty() {
                // Re-analyze with `.<partial>` stripped if needed so receiver type is available while typing.
                let owned_recovered;
                let sem = if doc.typed.is_some() {
                    doc
                } else {
                    let mut patched: Vec<String> = lines.iter().map(|s| (*s).to_string()).collect();
                    if let Some(pl) = patched.get_mut(line0) {
                        let rest = &cur_line[prefix.len().min(cur_line.len())..];
                        *pl = format!("{}{}", before_dot, rest);
                    }
                    let new_src = patched.join("\n");
                    owned_recovered = analyze_doc(&new_src, &uri_to_path(uri));
                    &owned_recovered
                };
                // `a.b.<cursor>`: `b` is a field, not a variable or module.
                let is_chained = before_dot[..before_dot.len() - recv_name.len()].ends_with('.');

                let whole;
                let filled = if doc.typed.is_some() {
                    doc
                } else {
                    whole = without_line(doc, uri, line0);
                    &whole
                };
                let module_of = |local_name: &str| {
                    let mut imports = imported_names(&filled.src).into_iter();
                    imports.find(|(local, _, is_module)| *is_module && *local == local_name)
                };
                let module = if is_chained { None } else { module_of(&recv_name) };
                let std_module = match &module {
                    Some((_, name, _)) => Some(name.as_str()),
                    None => {
                        let of_os = before_dot.strip_suffix(".path").and_then(|b| {
                            module_of(b.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next()?)
                        });
                        of_os.filter(|(_, name, _)| name == "os").map(|_| "os.path")
                    }
                };
                if let Some((name, names)) = STD_NAMES.iter().find(|(name, _)| Some(*name) == std_module) {
                    for member in names.split(' ').filter(|n| n.starts_with(partial)) {
                        let kind = match member {
                            "path" => 9.0,
                            "pi" | "e" | "tau" | "inf" | "nan" => 21.0,
                            _ if *name == "string" => 21.0,
                            _ if member.chars().all(|c| c.is_ascii_uppercase()) => 21.0,
                            _ if member.starts_with(|c: char| c.is_ascii_uppercase()) => 7.0,
                            _ => 3.0,
                        };
                        items.push(completion_item(member, kind, Some(name)));
                    }
                    return Json::Arr(items);
                }
                if let (Some((_, prefix, _)), Some(typed)) = (module, &filled.typed) {
                    let prefix = format!("{}__", prefix);
                    let keys = typed.func_sigs.keys().chain(typed.classes.keys());
                    let keys = keys.chain(typed.enums.keys()).chain(typed.protocols.keys());
                    let mut seen = HashSet::new();
                    for key in keys {
                        let Some(name) = key.strip_prefix(&prefix) else { continue };
                        if name.starts_with(partial)
                            && !name.starts_with('_')
                            && !name.contains("__")
                            && !name.contains("::")
                            && seen.insert(name)
                        {
                            if let Some((kind, detail)) = describe_definition(typed, key) {
                                items.push(completion_item(name, kind, Some(&detail)));
                            }
                        }
                    }
                    if !items.is_empty() {
                        return Json::Arr(items);
                    }
                }

                if let Some(typed) = &sem.typed {
                    if let Some(ei) = typed.enums.get(&recv_name).filter(|_| !is_chained) {
                        for v in &ei.variants {
                            if v.name.starts_with(partial) {
                                items.push(completion_item(&v.name, 20.0, Some(&ei.name)));
                            }
                        }
                    } else {
                        // Prefer the checked type of the expression before the dot, then look the
                        // name up as a variable.
                        let recv_off = line_start + before_dot.len() - 1;
                        let var_ty = sem.raw_program.as_ref().and_then(|p| {
                            let enc = find_enclosing(p, recv_off);
                            let expr_ty = enc
                                .expr
                                .and_then(|e| typed.node_types.get(&e.id))
                                .filter(|t| !matches!(t, crate::types::Type::Unknown))
                                .cloned();
                            if is_chained {
                                return expr_ty;
                            }
                            expr_ty
                                .or_else(|| enc.var_type(&recv_name, typed))
                                .or_else(|| {
                                    typed
                                        .locals
                                        .get(&crate::check::TOPLEVEL_ID)?
                                        .get(&recv_name)
                                        .cloned()
                                })
                        });
                        if let Some(ty) = var_ty {
                            match ty {
                                crate::types::Type::Class(cn)
                                | crate::types::Type::GenericClass(cn, _) => {
                                    if let Some(ci) = typed.classes.get(&cn) {
                                        for f in &ci.fields {
                                            if f.name.starts_with(partial) {
                                                items.push(completion_item(
                                                    &f.name,
                                                    5.0,
                                                    Some(&f.ty.display()),
                                                ));
                                            }
                                        }
                                        for m in &ci.methods {
                                            if m.starts_with(partial) && !m.starts_with("__rat_") {
                                                items.push(completion_item(m, 2.0, Some(&cn)));
                                            }
                                        }
                                    }
                                }
                                crate::types::Type::Enum(en, _) => {
                                    if let Some(ei) = typed.enums.get(&en) {
                                        for m in &ei.methods {
                                            if m.starts_with(partial) {
                                                items.push(completion_item(m, 2.0, Some(&en)));
                                            }
                                        }
                                    }
                                }
                                crate::types::Type::List(_) => {
                                    for m in crate::check::builtins::LIST_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("list")));
                                        }
                                    }
                                }
                                crate::types::Type::Str => {
                                    for m in crate::check::builtins::STR_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("str")));
                                        }
                                    }
                                }
                                crate::types::Type::Dict(_, _) => {
                                    for m in crate::check::builtins::DICT_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("dict")));
                                        }
                                    }
                                }
                                crate::types::Type::Set(_) => {
                                    for m in crate::check::builtins::SET_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("set")));
                                        }
                                    }
                                }
                                crate::types::Type::Bytes => {
                                    for m in crate::check::bytes_methods::BYTES_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("bytes")));
                                        }
                                    }
                                }
                                crate::types::Type::File | crate::types::Type::BinaryFile => {
                                    for m in crate::check::builtins::FILE_METHODS {
                                        if m.starts_with(partial) {
                                            items.push(completion_item(m, 2.0, Some("File")));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                return Json::Arr(items);
            }
        }
    }

    // Scope completion.
    let partial: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let whole;
    let (doc, cursor) = if doc.typed.is_some() {
        (doc, cursor)
    } else {
        whole = without_line(doc, uri, line0);
        let indent = cur_line.len() - cur_line.trim_start().len();
        (&whole, line_start + indent)
    };
    let mut seen = HashSet::new();
    if let Some(program) = &doc.raw_program {
        let enc = find_enclosing(program, cursor);
        if let Some(typed) = &doc.typed {
            for (name, ty) in enc.params(typed) {
                if name.starts_with(&partial) && seen.insert(name.clone()) {
                    items.push(completion_item(&name, 6.0, Some(&ty.display())));
                }
            }
            // A function also sees the variables at the top level.
            let own = enc.func.map(|f| f.id);
            for fid in own.into_iter().chain([crate::check::TOPLEVEL_ID]) {
                for (name, ty) in typed.locals.get(&fid).into_iter().flatten() {
                    let name = &original_names(name);
                    let is_hidden = name.contains("__");
                    if !is_hidden && name.starts_with(&partial) && seen.insert(name.clone()) {
                        items.push(completion_item(name, 6.0, Some(&ty.display())));
                    }
                }
            }
        }
        // These are known even if there is a mistake somewhere else.
        for item in &program.items {
            let (name, span, kind) = match item {
                TopItem::Func(f) => (&f.name, f.name_span, 3.0),
                TopItem::ExternFunc(f) => (&f.name, f.name_span, 3.0),
                TopItem::Class(c) => (&c.name, c.span, 7.0),
                TopItem::Enum(e) => (&e.name, e.name_span, 13.0),
                _ => continue,
            };
            if span.file == 0 && name.starts_with(&partial) && seen.insert(name.clone()) {
                let known = doc.typed.as_ref().and_then(|t| describe_definition(t, name));
                let (kind, detail) = known.map_or((kind, None), |(k, d)| (k, Some(d)));
                items.push(completion_item(name, kind, detail.as_deref()));
            }
        }
    }
    for (local, target, is_module) in imported_names(&doc.src) {
        if local.starts_with(&partial) && seen.insert(local.clone()) {
            let known = doc.typed.as_ref().and_then(|t| describe_definition(t, &target));
            let (kind, detail) = match known {
                _ if is_module => (9.0, "module".to_string()),
                Some(known) => known,
                None => (6.0, format!("from {}", unmangle_display(&target))),
            };
            items.push(completion_item(&local, kind, Some(&detail)));
        }
    }
    for b in crate::check::builtins::BUILTIN_NAMES {
        if b.starts_with(&partial) && seen.insert((*b).to_string()) {
            items.push(completion_item(b, 3.0, Some("builtin")));
        }
    }
    for kw in [
        "def", "async", "await", "class", "return", "if", "elif", "else", "while", "for", "in",
        "try", "except", "finally", "raise", "with", "as", "match", "case", "lambda", "del",
        "import", "from", "use", "extern", "True", "False", "None", "and", "or", "not", "pass",
        "break", "continue", "assert",
    ] {
        if kw.starts_with(&partial) && seen.insert(kw.to_string()) {
            items.push(completion_item(kw, 14.0, None));
        }
    }
    Json::Arr(items)
}

/// Offset of the `:` that ends a `def` header, given the end of the function's name.
fn header_colon(tokens: &[lexer::Token], name_end: usize) -> Option<usize> {
    use lexer::TokenKind::*;
    let mut depth = 0usize;
    for t in tokens.iter().skip_while(|t| t.span.start < name_end) {
        match t.kind {
            LParen | LBracket | LBrace => depth += 1,
            RParen | RBracket | RBrace => depth = depth.saturating_sub(1),
            Colon if depth == 0 => return Some(t.span.start),
            Newline => return Option::None,
            _ => {}
        }
    }
    Option::None
}

fn handle_inlay_hints(doc: &DocState) -> Json {
    let (Some(program), Some(typed)) = (&doc.raw_program, &doc.typed) else {
        return Json::Arr(Vec::new());
    };
    let mut hints = Vec::new();
    let tokens = lexer::lex(&doc.src).unwrap_or_default();

    fn collect_stmt_hints(
        stmts: &[Stmt],
        typed: &Typed,
        seen: &mut HashSet<String>,
        src: &str,
        hints: &mut Vec<Json>,
    ) {
        for s in stmts {
            match &s.kind {
                StmtKind::Assign {
                    target,
                    ann: None,
                    value,
                } => {
                    if let ExprKind::Name(n) = &target.kind {
                        if !n.starts_with(CHAIN_NAME)
                            && seen.insert(n.clone())
                            && !matches!(
                                value.kind,
                                ExprKind::Int(_)
                                    | ExprKind::Float(_)
                                    | ExprKind::Str(_) | ExprKind::Bytes(_)
                                    | ExprKind::Bool(_)
                                    | ExprKind::None
                            )
                        {
                            if let Some(ty) = typed.node_types.get(&value.id) {
                                if !matches!(ty, crate::types::Type::Unknown | crate::types::Type::Var(_))
                                {
                                    let (el, ec) = offset_to_line_col(src, target.span.end);
                                    hints.push(Json::obj(vec![
                                        (
                                            "position",
                                            Json::obj(vec![
                                                ("line", Json::Num(el as f64)),
                                                ("character", Json::Num(ec as f64)),
                                            ]),
                                        ),
                                        ("label", Json::Str(format!(": {}", ty.display()))),
                                        ("kind", Json::Num(1.0)), // Type
                                    ]));
                                }
                            }
                        }
                    }
                }
                StmtKind::If {
                    branches,
                    else_body,
                } => {
                    for (_, b) in branches {
                        collect_stmt_hints(b, typed, seen, src, hints);
                    }
                    if let Some(eb) = else_body {
                        collect_stmt_hints(eb, typed, seen, src, hints);
                    }
                }
                StmtKind::While { body, .. }
                | StmtKind::For { body, .. }
                | StmtKind::With { body, .. } => {
                    collect_stmt_hints(body, typed, seen, src, hints);
                }
                StmtKind::Match { arms, .. } => {
                    for a in arms {
                        collect_stmt_hints(&a.body, typed, seen, src, hints);
                    }
                }
                StmtKind::Try {
                    body,
                    handlers,
                    else_body,
                    finally_body,
                } => {
                    collect_stmt_hints(body, typed, seen, src, hints);
                    for h in handlers {
                        collect_stmt_hints(&h.body, typed, seen, src, hints);
                    }
                    if let Some(eb) = else_body {
                        collect_stmt_hints(eb, typed, seen, src, hints);
                    }
                    if let Some(fb) = finally_body {
                        collect_stmt_hints(fb, typed, seen, src, hints);
                    }
                }
                _ => {}
            }
        }
    }

    let mut top_seen = HashSet::new();
    for item in &program.items {
        match item {
            TopItem::Func(f) if f.span.file == 0 => {
                if f.ret_ann.is_none() {
                    if let Some(sig) = typed.func_sigs.get(&f.name) {
                        if !matches!(
                            sig.ret,
                            crate::types::Type::None
                                | crate::types::Type::Unknown
                                | crate::types::Type::Var(_)
                        ) {
                            if let Some(colon) = header_colon(&tokens, f.name_span.end) {
                                let (line0, colon_pos) = offset_to_line_col(&doc.src, colon);
                                let ret_label = if f.is_async {
                                    format!(" -> Task[{}]", sig.ret.display())
                                } else {
                                    format!(" -> {}", sig.ret.display())
                                };
                                hints.push(Json::obj(vec![
                                    (
                                        "position",
                                        Json::obj(vec![
                                            ("line", Json::Num(line0 as f64)),
                                            ("character", Json::Num(colon_pos as f64)),
                                        ]),
                                    ),
                                    ("label", Json::Str(ret_label)),
                                    ("kind", Json::Num(1.0)),
                                ]));
                            }
                        }
                    }
                }
                let mut seen: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
                collect_stmt_hints(&f.body, typed, &mut seen, &doc.src, &mut hints);
            }
            TopItem::Stmt(s) if s.span.file == 0 => {
                collect_stmt_hints(
                    std::slice::from_ref(s),
                    typed,
                    &mut top_seen,
                    &doc.src,
                    &mut hints,
                );
            }
            _ => {}
        }
    }
    Json::Arr(hints)
}

// ---------- Server Loop ----------

pub fn run_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = BufReader::new(stdin.lock());
    let writer = BufWriter::new(stdout.lock());
    run_server(reader, writer)
}

pub fn run_server<R: BufRead, W: Write>(mut reader: R, mut writer: W) -> Result<(), String> {
    let mut docs: HashMap<String, DocState> = HashMap::new();
    let mut shutdown_requested = false;

    while let Some(msg) = read_message(&mut reader)? {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = msg.get("params");

        match method {
            "initialize" => {
                let result = Json::obj(vec![
                    (
                        "capabilities",
                        Json::obj(vec![
                            ("textDocumentSync", Json::Num(1.0)), // Full
                            ("hoverProvider", Json::Bool(true)),
                            ("definitionProvider", Json::Bool(true)),
                            ("documentSymbolProvider", Json::Bool(true)),
                            (
                                "completionProvider",
                                Json::obj(vec![(
                                    "triggerCharacters",
                                    Json::Arr(vec![
                                        Json::Str(".".into()),
                                        Json::Str(":".into()),
                                    ]),
                                )]),
                            ),
                            ("inlayHintProvider", Json::Bool(true)),
                        ]),
                    ),
                    (
                        "serverInfo",
                        Json::obj(vec![
                            ("name", Json::Str("rat-lsp".into())),
                            ("version", Json::Str(env!("CARGO_PKG_VERSION").into())),
                        ]),
                    ),
                ]);
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            "initialized" => {}
            "shutdown" => {
                shutdown_requested = true;
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", Json::Null),
                        ]),
                    )?;
                }
            }
            "exit" => {
                if shutdown_requested {
                    return Ok(());
                } else {
                    return Err("exit received before shutdown".into());
                }
            }
            "textDocument/didOpen" => {
                if let Some(td) = params.and_then(|p| p.get("textDocument")) {
                    if let (Some(uri), Some(text)) = (
                        td.get("uri").and_then(|u| u.as_str()),
                        td.get("text").and_then(|t| t.as_str()),
                    ) {
                        let path = uri_to_path(uri);
                        let state = analyze_doc(text, &path);
                        let notif = diagnostics_notification(uri, &state);
                        docs.insert(uri.to_string(), state);
                        write_message(&mut writer, &notif)?;
                    }
                }
            }
            "textDocument/didChange" => {
                if let Some(p) = params {
                    let uri = p
                        .get("textDocument")
                        .and_then(|t| t.get("uri"))
                        .and_then(|u| u.as_str());
                    let text = p
                        .get("contentChanges")
                        .and_then(|c| match c {
                            Json::Arr(a) => a.last(),
                            _ => None,
                        })
                        .and_then(|item| item.get("text"))
                        .and_then(|t| t.as_str());
                    if let (Some(uri), Some(text)) = (uri, text) {
                        let path = uri_to_path(uri);
                        let state = analyze_doc(text, &path);
                        let notif = diagnostics_notification(uri, &state);
                        docs.insert(uri.to_string(), state);
                        write_message(&mut writer, &notif)?;
                    }
                }
            }
            "textDocument/didSave" => {
                if let Some(p) = params {
                    let uri = p
                        .get("textDocument")
                        .and_then(|t| t.get("uri"))
                        .and_then(|u| u.as_str());
                    let opt_text = p.get("text").and_then(|t| t.as_str());
                    if let Some(uri) = uri {
                        let src = match opt_text {
                            Some(t) => Some(t.to_string()),
                            None => docs.get(uri).map(|d| d.src.clone()),
                        };
                        if let Some(text) = src {
                            let path = uri_to_path(uri);
                            let state = analyze_doc(&text, &path);
                            let notif = diagnostics_notification(uri, &state);
                            docs.insert(uri.to_string(), state);
                            write_message(&mut writer, &notif)?;
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(|u| u.as_str())
                {
                    docs.remove(uri);
                }
            }
            "textDocument/hover" => {
                let result = params
                    .and_then(|p| {
                        let uri = p.get("textDocument")?.get("uri")?.as_str()?;
                        let pos = p.get("position")?;
                        let line = pos.get("line")?.as_usize()?;
                        let ch = pos.get("character")?.as_usize()?;
                        let doc = docs.get(uri)?;
                        Some(handle_hover(doc, line, ch))
                    })
                    .unwrap_or(Json::Null);
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            "textDocument/definition" => {
                let result = params
                    .and_then(|p| {
                        let uri = p.get("textDocument")?.get("uri")?.as_str()?;
                        let pos = p.get("position")?;
                        let line = pos.get("line")?.as_usize()?;
                        let ch = pos.get("character")?.as_usize()?;
                        let doc = docs.get(uri)?;
                        Some(handle_definition(doc, line, ch))
                    })
                    .unwrap_or(Json::Null);
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            "textDocument/documentSymbol" => {
                let result = params
                    .and_then(|p| {
                        let uri = p.get("textDocument")?.get("uri")?.as_str()?;
                        let doc = docs.get(uri)?;
                        Some(handle_document_symbols(doc))
                    })
                    .unwrap_or_else(|| Json::Arr(Vec::new()));
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            "textDocument/completion" => {
                let result = params
                    .and_then(|p| {
                        let uri = p.get("textDocument")?.get("uri")?.as_str()?;
                        let pos = p.get("position")?;
                        let line = pos.get("line")?.as_usize()?;
                        let ch = pos.get("character")?.as_usize()?;
                        let doc = docs.get(uri)?;
                        Some(handle_completion(doc, uri, line, ch))
                    })
                    .unwrap_or_else(|| Json::Arr(Vec::new()));
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            "textDocument/inlayHint" => {
                let result = params
                    .and_then(|p| {
                        let uri = p.get("textDocument")?.get("uri")?.as_str()?;
                        let doc = docs.get(uri)?;
                        Some(handle_inlay_hints(doc))
                    })
                    .unwrap_or_else(|| Json::Arr(Vec::new()));
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            ("result", result),
                        ]),
                    )?;
                }
            }
            _ => {
                if let Some(req_id) = id {
                    write_message(
                        &mut writer,
                        &Json::obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", req_id),
                            (
                                "error",
                                Json::obj(vec![
                                    ("code", Json::Num(-32601.0)),
                                    ("message", Json::Str(format!("method not found: {}", method))),
                                ]),
                            ),
                        ]),
                    )?;
                }
            }
        }
    }

    Ok(())
}
