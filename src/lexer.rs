use crate::diagnostics::{Diagnostic, Span};
use crate::types::big_ints;

#[derive(Clone, Debug, PartialEq)]
pub enum FStringRawPart {
    Text(String),
    Expr {
        raw: String,
        start: usize,
        line: usize,
        col: usize,
        /// The `r` in `{x!r}`.
        conversion: Option<char>,
        format_spec: Option<String>,
        spec_span: Option<Span>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    // Structure
    Indent,
    Dedent,
    Newline,
    Eof,

    // Literals & identifiers
    Ident(String),
    Int(i64),
    /// 9223372036854775808, which is only an `int` with a `-` before it.
    MinInt,
    /// The digits of a number that needs `--big-ints`.
    BigInt(String),
    Float(f64),
    Str(String),
    /// `b"..."`
    Bytes(Vec<u8>),
    FString(Vec<FStringRawPart>),

    // Keywords
    Def,
    Class,
    Return,
    If,
    Elif,
    Else,
    While,
    For,
    In,
    Not,
    And,
    Or,
    Break,
    Continue,
    Pass,
    Import,
    From,
    As,
    Use,
    Extern,
    True,
    False,
    None,

    // Reserved keywords (explicit "isn't supported in Rat yet" errors)
    Try,
    Except,
    Finally,
    Raise,
    With,
    Lambda,
    Yield,
    Async,
    Await,
    Global,
    Nonlocal,
    Is,
    Del,
    Assert,

    // Delimiters
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Colon,
    ColonColon,
    ColonEq,
    At,
    Comma,
    Dot,
    Ellipsis,
    Semicolon,
    Arrow,

    // Operators
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    SlashSlash,
    Percent,
    Eq,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,

    // Augmented assignment
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    SlashSlashEq,
    PercentEq,
    StarStarEq,
    PipeEq,
    AmpEq,
    CaretEq,
    ShlEq,
    ShrEq,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// The words that have a meaning of their own. `use` only has one at the start of a line.
static KEYWORDS: &[(&str, TokenKind)] = &[
    ("def", TokenKind::Def),
    ("class", TokenKind::Class),
    ("return", TokenKind::Return),
    ("if", TokenKind::If),
    ("elif", TokenKind::Elif),
    ("else", TokenKind::Else),
    ("while", TokenKind::While),
    ("for", TokenKind::For),
    ("in", TokenKind::In),
    ("not", TokenKind::Not),
    ("and", TokenKind::And),
    ("or", TokenKind::Or),
    ("break", TokenKind::Break),
    ("continue", TokenKind::Continue),
    ("pass", TokenKind::Pass),
    ("import", TokenKind::Import),
    ("from", TokenKind::From),
    ("as", TokenKind::As),
    ("use", TokenKind::Use),
    ("extern", TokenKind::Extern),
    ("True", TokenKind::True),
    ("False", TokenKind::False),
    ("None", TokenKind::None),
    ("try", TokenKind::Try),
    ("except", TokenKind::Except),
    ("finally", TokenKind::Finally),
    ("raise", TokenKind::Raise),
    ("with", TokenKind::With),
    ("lambda", TokenKind::Lambda),
    ("yield", TokenKind::Yield),
    ("async", TokenKind::Async),
    ("await", TokenKind::Await),
    ("global", TokenKind::Global),
    ("nonlocal", TokenKind::Nonlocal),
    ("is", TokenKind::Is),
    ("del", TokenKind::Del),
    ("assert", TokenKind::Assert),
];

/// The text of `kind` if it is a keyword.
pub fn keyword_text(kind: &TokenKind) -> Option<&'static str> {
    KEYWORDS.iter().find(|(_, k)| k == kind).map(|(name, _)| *name)
}

/// Does the next token start a line?
fn is_line_start(tokens: &[Token]) -> bool {
    tokens.last().is_none_or(|t| {
        matches!(t.kind, TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent | TokenKind::Semicolon)
    })
}

pub const INT_TOO_LARGE: &str = "integer literal is too large for `int`";

/// The number that only fits in an `int` with a `-` before it.
const MIN_INT_DIGITS: u64 = 1 << 63;

pub fn int_too_large(span: Span) -> Diagnostic {
    Diagnostic::new(INT_TOO_LARGE, span).with_help("for whole numbers of any size, run the program with `rat run --big-ints`")
}

/// The digits of the same number with radix 10.
fn decimal_digits(digits: &str, radix: u32) -> String {
    const GROUP: u64 = 1_000_000_000;
    if radix == 10 {
        return digits.to_string();
    }
    let mut groups = vec![0u64];
    for c in digits.chars() {
        let mut carry = c.to_digit(radix).unwrap_or(0) as u64;
        for g in &mut groups {
            let n = *g * radix as u64 + carry;
            *g = n % GROUP;
            carry = n / GROUP;
        }
        if carry > 0 {
            groups.push(carry);
        }
    }
    let first = groups.pop().unwrap_or(0).to_string();
    groups.iter().rev().fold(first, |out, g| format!("{}{:09}", out, g))
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
    base_offset: usize,
    at_line_start: bool,
    bracket_depth: usize,
    indent_stack: Vec<usize>,
    pending: Vec<Token>,
    /// Is this inside `b"..."`? There, `\u` is nothing special.
    in_bytes: bool,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str, base_offset: usize, base_line: usize, base_col: usize) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: base_line,
            col: base_col,
            base_offset,
            at_line_start: true,
            bracket_depth: 0,
            indent_stack: vec![0],
            pending: Vec::new(),
            in_bytes: false,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn abs_pos(&self) -> usize {
        self.base_offset + self.pos
    }

    fn advance_char(&mut self) -> Option<char> {
        if self.pos >= self.src.len() {
            return None;
        }
        let ch = self.src[self.pos..].chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(ch)
    }

    fn span_from(&self, start_abs: usize, start_line: usize, start_col: usize) -> Span {
        Span::new(start_abs, self.abs_pos(), start_line, start_col)
    }

    fn handle_indentation(&mut self) -> Result<(), Diagnostic> {
        loop {
            let line_start_abs = self.abs_pos();
            let line_num = self.line;
            let mut indent = 0usize;
            while let Some(b) = self.peek() {
                match b {
                    b' ' => {
                        self.advance_char();
                        indent += 1;
                    }
                    b'\t' => {
                        let start = self.abs_pos();
                        let col = self.col;
                        self.advance_char();
                        return Err(Diagnostic::new(
                            "use spaces for indentation",
                            Span::new(start, self.abs_pos(), line_num, col),
                        ));
                    }
                    _ => break,
                }
            }

            // Skip blank lines and comment-only lines.
            match self.peek() {
                Some(b'\n') => {
                    self.advance_char();
                    continue;
                }
                Some(b'\r') => {
                    self.advance_char();
                    if self.peek() == Some(b'\n') {
                        self.advance_char();
                    }
                    continue;
                }
                Some(b'#') => {
                    while let Some(b) = self.peek() {
                        if b == b'\n' {
                            break;
                        }
                        self.advance_char();
                    }
                    if self.peek() == Some(b'\n') {
                        self.advance_char();
                        continue;
                    }
                    // EOF after comment
                    self.at_line_start = false;
                    return Ok(());
                }
                None => {
                    self.at_line_start = false;
                    return Ok(());
                }
                _ => {}
            }

            self.at_line_start = false;
            let current = *self.indent_stack.last().unwrap();
            let span = Span::new(line_start_abs, self.abs_pos(), line_num, 1);
            if indent > current {
                self.indent_stack.push(indent);
                self.pending.push(Token::new(TokenKind::Indent, span));
            } else if indent < current {
                while let Some(&top) = self.indent_stack.last() {
                    if top == indent {
                        break;
                    }
                    if top < indent {
                        return Err(Diagnostic::new(
                            "unindent does not match any outer indentation level",
                            span,
                        ));
                    }
                    self.indent_stack.pop();
                    self.pending.push(Token::new(TokenKind::Dedent, span));
                }
                if *self.indent_stack.last().unwrap() != indent {
                    return Err(Diagnostic::new(
                        "unindent does not match any outer indentation level",
                        span,
                    ));
                }
            }
            return Ok(());
        }
    }

    fn lex_all(mut self) -> Result<Vec<Token>, Diagnostic> {
        let mut tokens = Vec::new();
        while self.pos < self.src.len() {
            if self.at_line_start && self.bracket_depth == 0 {
                self.handle_indentation()?;
                if !self.pending.is_empty() {
                    tokens.append(&mut self.pending);
                }
                if self.pos >= self.src.len() {
                    break;
                }
            }

            let Some(b) = self.peek() else { break };

            match b {
                b' ' | b'\t' | b'\r' => {
                    self.advance_char();
                }
                b'\n' => {
                    let s_abs = self.abs_pos();
                    let s_line = self.line;
                    let s_col = self.col;
                    self.advance_char();
                    if self.bracket_depth == 0 {
                        if let Some(last) = tokens.last() {
                            if !matches!(
                                last.kind,
                                TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent
                            ) {
                                tokens.push(Token::new(
                                    TokenKind::Newline,
                                    self.span_from(s_abs, s_line, s_col),
                                ));
                            }
                        }
                        self.at_line_start = true;
                    }
                }
                b'\\' if matches!(self.peek_at(1), Some(b'\n') | Some(b'\r')) => {
                    self.advance_char();
                    if self.peek() == Some(b'\r') {
                        self.advance_char();
                    }
                    if self.peek() == Some(b'\n') {
                        self.advance_char();
                    }
                }
                b'#' => {
                    while let Some(c) = self.peek() {
                        if c == b'\n' {
                            break;
                        }
                        self.advance_char();
                    }
                }
                b'f' | b'F' if matches!(self.peek_at(1), Some(b'\'') | Some(b'"')) => {
                    let tok = self.lex_fstring()?;
                    tokens.push(tok);
                }
                b'b' | b'B' | b'r' | b'R' if self.starts_bytes() => {
                    let from = self.pos;
                    self.in_bytes = true;
                    let tok = self.lex_string();
                    self.in_bytes = false;
                    let tok = tok?;
                    if !self.src[from..self.pos].is_ascii() {
                        return Err(Diagnostic::new("`bytes` can only contain ASCII characters", tok.span)
                            .with_help("write the text as a `str` and add `.encode()`"));
                    }
                    let TokenKind::Str(text) = tok.kind else { unreachable!() };
                    // Every character stands for the byte with its number.
                    let data = text.chars().map(|c| c as u32 as u8).collect();
                    tokens.push(Token::new(TokenKind::Bytes(data), tok.span));
                }
                b'r' | b'R' | b'f' | b'F' if self.starts_raw_string() => {
                    let is_format = [self.peek(), self.peek_at(1)].iter().any(|c| matches!(c, Some(b'f' | b'F')));
                    let tok = if is_format { self.lex_fstring()? } else { self.lex_string()? };
                    tokens.push(tok);
                }
                b'\'' | b'"' => {
                    let tok = self.lex_string()?;
                    tokens.push(tok);
                }
                b'0'..=b'9' | b'.' if b != b'.' || self.peek_at(1).is_some_and(|c| c.is_ascii_digit()) => {
                    let tok = self.lex_number()?;
                    tokens.push(tok);
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    let tok = self.lex_ident_or_keyword(is_line_start(&tokens));
                    tokens.push(tok);
                }
                _ => {
                    // Check non-ASCII identifier start
                    if let Some(ch) = self.src[self.pos..].chars().next() {
                        if ch.is_alphabetic() {
                            let tok = self.lex_ident_or_keyword(is_line_start(&tokens));
                            tokens.push(tok);
                            continue;
                        }
                    }
                    let tok = self.lex_punct()?;
                    tokens.push(tok);
                }
            }
        }

        // Flush remaining dedents & trailing newline at EOF.
        let eof_span = Span::new(self.abs_pos(), self.abs_pos(), self.line, self.col);
        if let Some(last) = tokens.last() {
            if !matches!(
                last.kind,
                TokenKind::Newline | TokenKind::Dedent | TokenKind::Indent
            ) {
                tokens.push(Token::new(TokenKind::Newline, eof_span));
            }
        }
        while self.indent_stack.len() > 1 {
            self.indent_stack.pop();
            tokens.push(Token::new(TokenKind::Dedent, eof_span));
        }
        tokens.push(Token::new(TokenKind::Eof, eof_span));
        Ok(tokens)
    }

    fn lex_ident_or_keyword(&mut self, line_start: bool) -> Token {
        let s_abs = self.abs_pos();
        let s_line = self.line;
        let s_col = self.col;
        let start = self.pos;
        while let Some(ch) = self.src[self.pos..].chars().next() {
            if ch.is_alphanumeric() || ch == '_' {
                self.advance_char();
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let starts_use_line = line_start && self.is_name_next();
        let keyword = KEYWORDS.iter().find(|(name, _)| *name == text);
        let kind = match keyword {
            Some((_, TokenKind::Use)) if !starts_use_line => TokenKind::Ident(text.to_string()),
            Some((_, kind)) => kind.clone(),
            None => TokenKind::Ident(text.to_string()),
        };
        Token::new(kind, self.span_from(s_abs, s_line, s_col))
    }

    /// Is there a name after the spaces, as in `use std::cmp::max`? An operator such as `in` isn't.
    fn is_name_next(&self) -> bool {
        let rest = &self.src[self.pos..];
        let next = rest.trim_start_matches([' ', '\t']);
        let word = next.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("");
        next.len() < rest.len()
            && word.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && !matches!(word, "if" | "in" | "is" | "and" | "or" | "not")
    }

    /// An integer written as `digits`, without underscores.
    fn int_token(digits: &str, radix: u32, span: Span) -> Result<Token, Diagnostic> {
        let kind = match u64::from_str_radix(digits, radix) {
            Ok(MIN_INT_DIGITS) => TokenKind::MinInt,
            Ok(v) if v < MIN_INT_DIGITS => TokenKind::Int(v as i64),
            _ if digits.is_empty() => {
                return Err(Diagnostic::new("expected digits after the number's prefix", span));
            }
            _ if big_ints() => TokenKind::BigInt(decimal_digits(digits, radix)),
            _ => return Err(int_too_large(span)),
        };
        Ok(Token::new(kind, span))
    }

    fn lex_number(&mut self) -> Result<Token, Diagnostic> {
        let s_abs = self.abs_pos();
        let s_line = self.line;
        let s_col = self.col;
        let start = self.pos;

        // Hex / binary / octal integer literals.
        if self.peek() == Some(b'0') {
            match self.peek_at(1) {
                Some(b'x' | b'X') => {
                    self.advance_char();
                    self.advance_char();
                    while let Some(b) = self.peek() {
                        if b.is_ascii_hexdigit() || b == b'_' {
                            self.advance_char();
                        } else {
                            break;
                        }
                    }
                    let digits: String = self.src[start + 2..self.pos]
                        .chars()
                        .filter(|&c| c != '_')
                        .collect();
                    let span = self.span_from(s_abs, s_line, s_col);
                    return Self::int_token(&digits, 16, span);
                }
                Some(b'b' | b'B') => {
                    self.advance_char();
                    self.advance_char();
                    while let Some(b) = self.peek() {
                        if b == b'0' || b == b'1' || b == b'_' {
                            self.advance_char();
                        } else {
                            break;
                        }
                    }
                    let digits: String = self.src[start + 2..self.pos]
                        .chars()
                        .filter(|&c| c != '_')
                        .collect();
                    let span = self.span_from(s_abs, s_line, s_col);
                    return Self::int_token(&digits, 2, span);
                }
                Some(b'o' | b'O') => {
                    self.advance_char();
                    self.advance_char();
                    while let Some(b) = self.peek() {
                        if matches!(b, b'0'..=b'7') || b == b'_' {
                            self.advance_char();
                        } else {
                            break;
                        }
                    }
                    let digits: String = self.src[start + 2..self.pos]
                        .chars()
                        .filter(|&c| c != '_')
                        .collect();
                    let span = self.span_from(s_abs, s_line, s_col);
                    return Self::int_token(&digits, 8, span);
                }
                _ => {}
            }
        }

        while let Some(b) = self.peek() {
            if b.is_ascii_digit() || b == b'_' {
                self.advance_char();
            } else {
                break;
            }
        }

        let mut is_float = false;
        // `1.5` and `.5`, but also `1.` and `1.e3`.
        let after_dot = |i: usize| self.peek_at(i + 1);
        let is_fraction = match after_dot(0) {
            Some(b'e' | b'E') => match after_dot(1) {
                Some(b'+' | b'-') => after_dot(2).is_some_and(|c| c.is_ascii_digit()),
                next => next.is_some_and(|c| c.is_ascii_digit()),
            },
            Some(b'.' | b'_') => false,
            Some(c) => !c.is_ascii_alphabetic() && c.is_ascii(),
            None => true,
        };
        if self.peek() == Some(b'.') && is_fraction {
            is_float = true;
            self.advance_char();
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.advance_char();
                } else {
                    break;
                }
            }
        }

        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.advance_char();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.advance_char();
            }
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() || b == b'_' {
                    self.advance_char();
                } else {
                    break;
                }
            }
        }

        let cleaned: String = self.src[start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        let span = self.span_from(s_abs, s_line, s_col);
        if is_float {
            let val: f64 = cleaned
                .parse()
                .map_err(|_| Diagnostic::new("invalid float literal", span))?;
            Ok(Token::new(TokenKind::Float(val), span))
        } else {
            Self::int_token(&cleaned, 10, span)
        }
    }

    /// Is this `b"..."`, `rb"..."` or `br"..."`?
    fn starts_bytes(&self) -> bool {
        let at = |i: usize| self.peek_at(i).map_or(0, |c| c.to_ascii_lowercase());
        let is_quote = |i: usize| matches!(at(i), b'\'' | b'"');
        at(0) == b'b' && is_quote(1) || matches!((at(0), at(1)), (b'r', b'b') | (b'b', b'r')) && is_quote(2)
    }

    /// Is this `r"..."`, `rf"..."` or `fr"..."`?
    fn starts_raw_string(&self) -> bool {
        let at = |i: usize| self.peek_at(i).map_or(0, |c| c.to_ascii_lowercase());
        let is_quote = |i: usize| matches!(at(i), b'\'' | b'"');
        at(0) == b'r' && is_quote(1) || matches!((at(0), at(1)), (b'r', b'f') | (b'f', b'r')) && is_quote(2)
    }

    /// Goes over the letters before a string. Gives whether it is a raw one, and its quote.
    fn string_start(&mut self) -> (bool, u8) {
        let mut is_raw = false;
        loop {
            match self.advance_char() {
                Some('r' | 'R') => is_raw = true,
                Some(quote @ ('"' | '\'')) => return (is_raw, quote as u8),
                _ => {}
            }
        }
    }

    /// A backslash in a raw string stays, also with the quote after it.
    fn lex_raw_escape(&mut self, out: &mut String) {
        out.push('\\');
        out.extend(self.advance_char());
    }

    fn lex_escape(&mut self, out: &mut String, err_span: Span) -> Result<(), Diagnostic> {
        let Some(ch) = self.advance_char() else {
            return Err(Diagnostic::new("unterminated escape sequence", err_span));
        };
        match ch {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'v' => out.push('\x0b'),
            '0'..='7' => {
                let mut code = ch as u32 - '0' as u32;
                for _ in 0..2 {
                    if let Some(d) = self.peek().and_then(|b| (b as char).to_digit(8)) {
                        self.advance_char();
                        code = code * 8 + d;
                    }
                }
                out.extend(char::from_u32(code));
            }
            'x' | 'u' | 'U' if ch == 'x' || !self.in_bytes => {
                let digits = match ch {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let mut code = 0u32;
                for _ in 0..digits {
                    let Some(d) = self.peek().and_then(|b| (b as char).to_digit(16)) else {
                        return Err(Diagnostic::new(
                            format!("`\\{}` needs {} hex digits after it", ch, digits),
                            self.span_from(err_span.start, err_span.line, err_span.col),
                        ));
                    };
                    self.advance_char();
                    code = code << 4 | d;
                }
                let Some(c) = char::from_u32(code) else {
                    return Err(Diagnostic::new(
                        format!("`\\{}{:0w$x}` is not a character", ch, code, w = digits),
                        self.span_from(err_span.start, err_span.line, err_span.col),
                    ));
                };
                out.push(c);
            }
            'N' if !self.in_bytes && self.peek() == Some(b'{') => {
                return Err(Diagnostic::new(
                    "`\\N{...}` isn't supported in Rat yet",
                    self.span_from(err_span.start, err_span.line, err_span.col),
                )
                .with_help("write the character itself, or its number as in `\\u2022`"));
            }
            '\n' => {
                // line continuation inside string
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
        Ok(())
    }

    fn lex_string(&mut self) -> Result<Token, Diagnostic> {
        let s_abs = self.abs_pos();
        let s_line = self.line;
        let s_col = self.col;
        let (is_raw, quote) = self.string_start();
        let triple = self.peek() == Some(quote) && self.peek_at(1) == Some(quote);
        if triple {
            self.advance_char();
            self.advance_char();
        }

        let mut out = String::new();
        loop {
            let Some(b) = self.peek() else {
                return Err(Diagnostic::new(
                    "unterminated string literal",
                    self.span_from(s_abs, s_line, s_col),
                ));
            };
            if b == b'\\' {
                let esc_span = Span::new(self.abs_pos(), self.abs_pos() + 1, self.line, self.col);
                self.advance_char();
                match is_raw {
                    true => self.lex_raw_escape(&mut out),
                    false => self.lex_escape(&mut out, esc_span)?,
                }
            } else if b == quote {
                if triple {
                    if self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                        self.advance_char();
                        self.advance_char();
                        self.advance_char();
                        break;
                    } else {
                        out.push(self.advance_char().unwrap());
                    }
                } else {
                    self.advance_char();
                    break;
                }
            } else if b == b'\n' && !triple {
                return Err(Diagnostic::new(
                    "unterminated string literal",
                    self.span_from(s_abs, s_line, s_col),
                ));
            } else {
                out.push(self.advance_char().unwrap());
            }
        }
        Ok(Token::new(
            TokenKind::Str(out),
            self.span_from(s_abs, s_line, s_col),
        ))
    }

    fn lex_fstring(&mut self) -> Result<Token, Diagnostic> {
        let s_abs = self.abs_pos();
        let s_line = self.line;
        let s_col = self.col;
        let (is_raw, quote) = self.string_start();
        let triple = self.peek() == Some(quote) && self.peek_at(1) == Some(quote);
        if triple {
            self.advance_char();
            self.advance_char();
        }

        let mut parts = Vec::new();
        let mut text = String::new();

        loop {
            let Some(b) = self.peek() else {
                return Err(Diagnostic::new(
                    "unterminated f-string",
                    self.span_from(s_abs, s_line, s_col),
                ));
            };
            if b == b'\\' {
                let esc_span = Span::new(self.abs_pos(), self.abs_pos() + 1, self.line, self.col);
                self.advance_char();
                match is_raw {
                    true if matches!(self.peek(), Some(b'{' | b'}')) => text.push('\\'),
                    true => self.lex_raw_escape(&mut text),
                    false => self.lex_escape(&mut text, esc_span)?,
                }
            } else if b == b'{' {
                if self.peek_at(1) == Some(b'{') {
                    self.advance_char();
                    self.advance_char();
                    text.push('{');
                    continue;
                }
                if !text.is_empty() {
                    parts.push(FStringRawPart::Text(std::mem::take(&mut text)));
                }
                let brace_abs = self.abs_pos();
                let brace_line = self.line;
                let brace_col = self.col;
                self.advance_char(); // '{'
                let expr_start_pos = self.pos;
                let expr_start_abs = self.abs_pos();
                let expr_line = self.line;
                let expr_col = self.col;

                let mut depth = 1usize;
                let mut colon_split: Option<(usize, usize, usize, usize)> = None;
                let mut in_quote: Option<u8> = None;
                while let Some(c) = self.peek() {
                    if let Some(q) = in_quote {
                        if c == b'\\' {
                            self.advance_char();
                            self.advance_char();
                            continue;
                        }
                        if c == q {
                            in_quote = None;
                        }
                        self.advance_char();
                        continue;
                    }
                    match c {
                        b'\'' | b'"' => {
                            in_quote = Some(c);
                            self.advance_char();
                        }
                        b'{' | b'(' | b'[' => {
                            depth += 1;
                            self.advance_char();
                        }
                        b')' | b']' => {
                            depth = depth.saturating_sub(1);
                            self.advance_char();
                        }
                        b'}' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                break;
                            }
                            self.advance_char();
                        }
                        b':' if depth == 1 && colon_split.is_none() => {
                            colon_split = Some((self.pos, self.abs_pos(), self.line, self.col));
                            self.advance_char();
                        }
                        _ => {
                            self.advance_char();
                        }
                    }
                }
                if self.peek() != Some(b'}') {
                    return Err(Diagnostic::new(
                        "unclosed `{` in f-string",
                        Span::new(brace_abs, self.abs_pos(), brace_line, brace_col),
                    ));
                }
                let expr_end_pos = self.pos;
                let expr_end_abs = self.abs_pos();
                self.advance_char(); // '}'

                let (raw, format_spec, spec_span) = if let Some((cp, ca, cl, cc)) = colon_split {
                    let r = self.src[expr_start_pos..cp].to_string();
                    let s = self.src[cp + 1..expr_end_pos].to_string();
                    (
                        r,
                        Some(s),
                        Some(Span::new(ca + 1, expr_end_abs, cl, cc + 1)),
                    )
                } else {
                    (self.src[expr_start_pos..expr_end_pos].to_string(), None, None)
                };

                // `{x!r}`
                let mut raw = raw;
                let mut conversion = None;
                if let Some((before, name)) = raw.rsplit_once('!') {
                    let letters = name.trim_end();
                    if !letters.is_empty() && letters.chars().all(|c| c.is_ascii_alphabetic()) {
                        let at = expr_start_pos + before.len();
                        let has_newline = self.src[expr_start_pos..at].contains('\n');
                        let span = match has_newline {
                            true => Span::new(brace_abs, self.abs_pos(), brace_line, brace_col),
                            false => {
                                let start = expr_start_abs + before.len();
                                let col = expr_col + before.chars().count();
                                Span::new(start, start + 1 + letters.len(), expr_line, col)
                            }
                        };
                        if !matches!(letters, "r" | "s") {
                            return Err(Diagnostic::new(format!("`!{}` isn't supported in an f-string", letters), span)
                                .with_help("use `!r` for the text that `repr` gives, or `!s` for that of `str`"));
                        }
                        conversion = letters.chars().next();
                        raw = before.to_string();
                    }
                }

                // `{x=}` shows the code too, just as it is written.
                let is_equals = |code: &str| {
                    let before = code.trim_end().strip_suffix('=');
                    before.is_some_and(|b| !b.ends_with(['=', '!', '<', '>', ':']))
                };
                if is_equals(&raw) {
                    match parts.last_mut() {
                        Some(FStringRawPart::Text(t)) => t.push_str(&raw),
                        _ => parts.push(FStringRawPart::Text(raw.clone())),
                    }
                    raw = raw.trim_end().trim_end_matches('=').to_string();
                    if conversion.is_none() && format_spec.is_none() {
                        conversion = Some('r');
                    }
                }

                if raw.trim().is_empty() {
                    return Err(Diagnostic::new(
                        "empty expression in f-string",
                        Span::new(brace_abs, self.abs_pos(), brace_line, brace_col),
                    ));
                }

                // `{ x }`: a space in front would look like an indented line.
                let code = raw.trim_start();
                let skipped = &raw[..raw.len() - code.len()];
                let col = match skipped.rsplit_once('\n') {
                    Some((_, last)) => last.chars().count() + 1,
                    None => expr_col + skipped.chars().count(),
                };
                parts.push(FStringRawPart::Expr {
                    start: expr_start_abs + skipped.len(),
                    line: expr_line + skipped.matches('\n').count(),
                    col,
                    raw: code.to_string(),
                    conversion,
                    format_spec,
                    spec_span,
                });
            } else if b == b'}' {
                if self.peek_at(1) == Some(b'}') {
                    self.advance_char();
                    self.advance_char();
                    text.push('}');
                } else {
                    return Err(Diagnostic::new(
                        "single `}` in f-string (use `}}` for a literal brace)",
                        Span::new(self.abs_pos(), self.abs_pos() + 1, self.line, self.col),
                    ));
                }
            } else if b == quote {
                if triple {
                    if self.peek_at(1) == Some(quote) && self.peek_at(2) == Some(quote) {
                        self.advance_char();
                        self.advance_char();
                        self.advance_char();
                        break;
                    } else {
                        text.push(self.advance_char().unwrap());
                    }
                } else {
                    self.advance_char();
                    break;
                }
            } else if b == b'\n' && !triple {
                return Err(Diagnostic::new(
                    "unterminated f-string",
                    self.span_from(s_abs, s_line, s_col),
                ));
            } else {
                text.push(self.advance_char().unwrap());
            }
        }

        if !text.is_empty() {
            parts.push(FStringRawPart::Text(text));
        }

        Ok(Token::new(
            TokenKind::FString(parts),
            self.span_from(s_abs, s_line, s_col),
        ))
    }

    /// `assign` if a `=` comes next, else `op`.
    fn or_assign(&mut self, op: TokenKind, assign: TokenKind) -> TokenKind {
        if self.peek() == Some(b'=') {
            self.advance_char();
            assign
        } else {
            op
        }
    }

    fn lex_punct(&mut self) -> Result<Token, Diagnostic> {
        let s_abs = self.abs_pos();
        let s_line = self.line;
        let s_col = self.col;
        let ch = self.advance_char().unwrap();
        let kind = match ch {
            '(' => {
                self.bracket_depth += 1;
                TokenKind::LParen
            }
            ')' => {
                self.bracket_depth = self.bracket_depth.saturating_sub(1);
                TokenKind::RParen
            }
            '[' => {
                self.bracket_depth += 1;
                TokenKind::LBracket
            }
            ']' => {
                self.bracket_depth = self.bracket_depth.saturating_sub(1);
                TokenKind::RBracket
            }
            '{' => {
                self.bracket_depth += 1;
                TokenKind::LBrace
            }
            '}' => {
                self.bracket_depth = self.bracket_depth.saturating_sub(1);
                TokenKind::RBrace
            }
            ':' => {
                if self.bracket_depth == 0 && self.peek() == Some(b':') {
                    self.advance_char();
                    TokenKind::ColonColon
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::ColonEq
                } else {
                    TokenKind::Colon
                }
            }
            '@' => TokenKind::At,
            ',' => TokenKind::Comma,
            '.' => {
                if self.peek() == Some(b'.') && self.peek_at(1) == Some(b'.') {
                    self.advance_char();
                    self.advance_char();
                    TokenKind::Ellipsis
                } else {
                    TokenKind::Dot
                }
            }
            ';' => TokenKind::Semicolon,
            '~' => TokenKind::Tilde,
            '&' => self.or_assign(TokenKind::Amp, TokenKind::AmpEq),
            '|' => self.or_assign(TokenKind::Pipe, TokenKind::PipeEq),
            '^' => self.or_assign(TokenKind::Caret, TokenKind::CaretEq),
            '+' => {
                if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::PlusEq
                } else {
                    TokenKind::Plus
                }
            }
            '-' => {
                if self.peek() == Some(b'>') {
                    self.advance_char();
                    TokenKind::Arrow
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::MinusEq
                } else {
                    TokenKind::Minus
                }
            }
            '*' => {
                if self.peek() == Some(b'*') {
                    self.advance_char();
                    self.or_assign(TokenKind::StarStar, TokenKind::StarStarEq)
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::StarEq
                } else {
                    TokenKind::Star
                }
            }
            '/' => {
                if self.peek() == Some(b'/') {
                    self.advance_char();
                    if self.peek() == Some(b'=') {
                        self.advance_char();
                        TokenKind::SlashSlashEq
                    } else {
                        TokenKind::SlashSlash
                    }
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::SlashEq
                } else {
                    TokenKind::Slash
                }
            }
            '%' => {
                if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::PercentEq
                } else {
                    TokenKind::Percent
                }
            }
            '=' => {
                if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::EqEq
                } else {
                    TokenKind::Eq
                }
            }
            '!' => {
                if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::BangEq
                } else {
                    return Err(Diagnostic::new(
                        "unexpected character `!` (use `not` instead)",
                        self.span_from(s_abs, s_line, s_col),
                    ));
                }
            }
            '<' => {
                if self.peek() == Some(b'<') {
                    self.advance_char();
                    self.or_assign(TokenKind::Shl, TokenKind::ShlEq)
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::LtEq
                } else {
                    TokenKind::Lt
                }
            }
            '>' => {
                if self.peek() == Some(b'>') {
                    self.advance_char();
                    self.or_assign(TokenKind::Shr, TokenKind::ShrEq)
                } else if self.peek() == Some(b'=') {
                    self.advance_char();
                    TokenKind::GtEq
                } else {
                    TokenKind::Gt
                }
            }
            other => {
                return Err(Diagnostic::new(
                    format!("unexpected character `{}`", other),
                    self.span_from(s_abs, s_line, s_col),
                ));
            }
        };
        Ok(Token::new(kind, self.span_from(s_abs, s_line, s_col)))
    }
}

/// The text with `\n` at the end of each line. Windows editors write `\r\n`.
pub fn plain_lines(src: &str) -> std::borrow::Cow<'_, str> {
    if src.contains('\r') {
        return src.replace("\r\n", "\n").replace('\r', "\n").into();
    }
    src.into()
}

pub fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    // Some editors start a file with a byte order mark.
    match src.strip_prefix('\u{feff}') {
        Some(rest) => Lexer::new(rest, '\u{feff}'.len_utf8(), 1, 1).lex_all(),
        None => Lexer::new(src, 0, 1, 1).lex_all(),
    }
}

pub fn set_file(tokens: &mut [Token], file: u32) {
    for tok in tokens {
        tok.span.file = file;
        if let TokenKind::FString(parts) = &mut tok.kind {
            for p in parts {
                if let FStringRawPart::Expr { spec_span: Some(sp), .. } = p {
                    sp.file = file;
                }
            }
        }
    }
}

pub fn lex_fragment(
    src: &str,
    base_offset: usize,
    base_line: usize,
    base_col: usize,
) -> Result<Vec<Token>, Diagnostic> {
    Lexer::new(src, base_offset, base_line, base_col).lex_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn indent_dedent_and_newlines() {
        let src = "def f():\n    x = 1\n    if True:\n        x = 2\ny = 3\n";
        let k = kinds(src);
        assert_eq!(
            k,
            vec![
                TokenKind::Def,
                TokenKind::Ident("f".into()),
                TokenKind::LParen,
                TokenKind::RParen,
                TokenKind::Colon,
                TokenKind::Newline,
                TokenKind::Indent,
                TokenKind::Ident("x".into()),
                TokenKind::Eq,
                TokenKind::Int(1),
                TokenKind::Newline,
                TokenKind::If,
                TokenKind::True,
                TokenKind::Colon,
                TokenKind::Newline,
                TokenKind::Indent,
                TokenKind::Ident("x".into()),
                TokenKind::Eq,
                TokenKind::Int(2),
                TokenKind::Newline,
                TokenKind::Dedent,
                TokenKind::Dedent,
                TokenKind::Ident("y".into()),
                TokenKind::Eq,
                TokenKind::Int(3),
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn no_newlines_inside_brackets() {
        let src = "xs = [\n    1,\n    2,\n]\n";
        let k = kinds(src);
        assert_eq!(
            k,
            vec![
                TokenKind::Ident("xs".into()),
                TokenKind::Eq,
                TokenKind::LBracket,
                TokenKind::Int(1),
                TokenKind::Comma,
                TokenKind::Int(2),
                TokenKind::Comma,
                TokenKind::RBracket,
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn rejects_tabs_and_bad_unindent() {
        let err = lex("if True:\n\tx = 1\n").unwrap_err();
        assert!(err.message.contains("use spaces for indentation"));

        let err2 = lex("if True:\n    x = 1\n  y = 2\n").unwrap_err();
        assert!(err2
            .message
            .contains("unindent does not match any outer indentation level"));
    }

    #[test]
    fn strings_escapes_and_triple_quotes() {
        let k = kinds("\"hi\\n\" 'a\\'b' \"\"\"line1\nline2\"\"\"");
        assert_eq!(
            k,
            vec![
                TokenKind::Str("hi\n".into()),
                TokenKind::Str("a'b".into()),
                TokenKind::Str("line1\nline2".into()),
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }

    #[test]
    fn fstrings_with_format_spec_and_escaped_braces() {
        let k = kinds("f\"{{x}}={x:.2f}\"");
        assert_eq!(k.len(), 3);
        match &k[0] {
            TokenKind::FString(parts) => {
                assert_eq!(parts.len(), 2);
                assert_eq!(parts[0], FStringRawPart::Text("{x}=".into()));
                match &parts[1] {
                    FStringRawPart::Expr {
                        raw, format_spec, ..
                    } => {
                        assert_eq!(raw, "x");
                        assert_eq!(format_spec.as_deref(), Some(".2f"));
                    }
                    _ => panic!("expected expr part"),
                }
            }
            _ => panic!("expected fstring"),
        }
    }

    #[test]
    #[allow(clippy::approx_constant)]
    fn numbers_and_keywords() {
        let k = kinds("1_000 0xff 3.14 1e-3 try async is");
        assert_eq!(
            k,
            vec![
                TokenKind::Int(1000),
                TokenKind::Int(255),
                TokenKind::Float(3.14),
                TokenKind::Float(1e-3),
                TokenKind::Try,
                TokenKind::Async,
                TokenKind::Is,
                TokenKind::Newline,
                TokenKind::Eof,
            ]
        );
    }
}
