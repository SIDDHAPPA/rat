use crate::ast::*;
use crate::check::{self, Typed};
use crate::diagnostics::{Diagnostic, SourceMap, Span};
use crate::{inherit, lexer, modules, parser};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;

// ---------- Minimal zero-dependency JSON ----------

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_usize(&self) -> Option<usize> {
        match self {
            Json::Num(n) if *n >= 0.0 => Some(*n as usize),
            _ => None,
        }
    }

    fn obj(entries: Vec<(&str, Json)>) -> Json {
        Json::Obj(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    fn to_json(&self) -> String {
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

fn parse_json(input: &str) -> Result<Json, String> {
    JsonParser::new(input).parse_value()
}

// ---------- LSP Framing ----------

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<Json>, String> {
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

fn write_message<W: Write>(writer: &mut W, msg: &Json) -> Result<(), String> {
    let body = msg.to_json();
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)
        .and_then(|_| writer.flush())
        .map_err(|e| format!("failed writing LSP message: {}", e))
}

// ---------- URI & Position Helpers ----------

fn uri_to_path(uri: &str) -> String {
    let raw = uri.strip_prefix("file://").unwrap_or(uri);
    percent_decode(raw)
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
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| path.to_string())
    };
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
    match modules::load_project(src, path) {
        Ok((mut program, map)) => {
            let raw_program = program.clone();
            let mut diags = Vec::new();
            let mut typed = None;
            if let Err(ds) = inherit::desugar_inheritance(&mut program) {
                diags.extend(ds);
            } else {
                match check::check(&program) {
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
    format!("```rat\n{} {}({}) -> {}\n```", kw, sig.name, parts.join(", "), ret)
}

fn find_expr_at(expr: &Expr, offset: usize) -> Option<&Expr> {
    if !span_contains(expr.span, offset) {
        return None;
    }
    let child = match &expr.kind {
        ExprKind::Unary { expr: e, .. } | ExprKind::Await(e) => find_expr_at(e, offset),
        ExprKind::Lambda { body, .. } => find_expr_at(body, offset),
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
        } => find_expr_at(elt, offset)
            .or_else(|| find_expr_at(iter, offset))
            .or_else(|| cond.as_deref().and_then(|e| find_expr_at(e, offset))),
        ExprKind::FString(parts) => parts.iter().find_map(|p| match p {
            FStringPart::Expr { expr: e, .. } => find_expr_at(e, offset),
            FStringPart::Text(_) => None,
        }),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Name(_) => None,
    };
    child.or(Some(expr))
}

struct Enclosing<'a> {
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
        StmtKind::Expr(e) | StmtKind::Return(Some(e)) | StmtKind::Raise(Some(e)) => {
            find_expr_at(e, offset)
        }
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
        | StmtKind::Raise(None)
        | StmtKind::Break
        | StmtKind::Continue
        | StmtKind::Pass => None,
    }
}

fn find_enclosing<'a>(program: &'a Program, offset: usize) -> Enclosing<'a> {
    for item in &program.items {
        match item {
            TopItem::Func(f) => {
                if span_contains(f.span, offset) {
                    let e = find_in_stmts(&f.body, offset);
                    return Enclosing {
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
                                func: Some(m),
                                expr: e,
                            };
                        }
                    }
                    for fld in &c.fields {
                        if let Some(d) = &fld.default {
                            if let Some(e) = find_expr_at(d, offset) {
                                return Enclosing {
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
                        func: None,
                        expr: Some(e),
                    };
                }
            }
            _ => {}
        }
    }
    Enclosing {
        func: None,
        expr: None,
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
                            let key = format!("{}::{}", c.name, m.name);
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
                format!("```rat\nclass {}(Protocol)\n```", n)
            } else if typed.classes.contains_key(n) {
                format!("```rat\nclass {}\n```", n)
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
                        if seen_vars.insert(n.clone()) {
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
