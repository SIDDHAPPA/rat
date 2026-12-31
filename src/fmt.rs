use crate::diagnostics::{Diagnostic, Span};
use crate::lexer::{self, FStringRawPart, Token, TokenKind};

/// Format Rat source code deterministically while preserving strings and comments verbatim.
pub fn format_source(src: &str) -> Result<String, Diagnostic> {
    let input = expand_tabs(&src.replace("\r\n", "\n").replace('\r', "\n"));
    let tokens = lexer::lex(&input)?;
    let normalized = normalize_spacing(&input, &tokens);

    let mut formatted_lines: Vec<(String, bool, bool)> = Vec::new(); // (line, is_blank, in_triple)
    let mut in_triple: Option<(u8, usize)> = None; // (quote byte, count=3)

    for raw in normalized.split('\n') {
        if let Some((q, _)) = in_triple {
            formatted_lines.push((raw.to_string(), false, true));
            update_triple_state(raw, q, &mut in_triple);
            continue;
        }
        let mut next_triple = in_triple;
        scan_line_for_triple(raw, &mut next_triple);
        let kept = if next_triple.is_some() {
            raw.to_string()
        } else {
            raw.trim_end_matches([' ', '\t']).to_string()
        };
        in_triple = next_triple;
        if kept.is_empty() {
            formatted_lines.push((String::new(), true, false));
        } else {
            formatted_lines.push((kept, false, false));
        }
    }

    // Trim leading & trailing blank lines.
    while formatted_lines.first().map(|(_, b, _)| *b).unwrap_or(false) {
        formatted_lines.remove(0);
    }
    while formatted_lines.last().map(|(_, b, _)| *b).unwrap_or(false) {
        formatted_lines.pop();
    }

    let mut out_lines: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    let mut saw_code = false;

    for (line, is_blank, in_tr) in &formatted_lines {
        if *in_tr {
            out_lines.push(line.clone());
            blank_run = 0;
            saw_code = true;
            continue;
        }
        if *is_blank {
            blank_run += 1;
            continue;
        }

        let is_top_decl = is_top_level_decl(line);
        let is_top_level = !line.starts_with(' ');
        if saw_code {
            let prev_is_comment = out_lines
                .last()
                .map(|l| l.trim_start().starts_with('#'))
                .unwrap_or(false);
            if is_top_decl && !prev_is_comment {
                out_lines.extend([String::new(), String::new()]);
            } else {
                let max_blanks = if is_top_level { 2 } else { 1 };
                for _ in 0..blank_run.min(max_blanks) {
                    out_lines.push(String::new());
                }
            }
        }
        out_lines.push(line.clone());
        blank_run = 0;
        saw_code = true;
    }

    let mut result = out_lines.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }

    // Formatting must never change what the program means.
    if !same_tokens(&tokens, &lexer::lex(&result)?) {
        return Err(Diagnostic::new(
            "internal error: formatting would change this file, so it was left alone",
            Span::dummy(),
        ));
    }
    Ok(result)
}

/// Turn tab indentation into spaces, except inside triple-quoted strings.
fn expand_tabs(src: &str) -> String {
    let mut in_triple: Option<(u8, usize)> = None;
    let lines: Vec<String> = src
        .split('\n')
        .map(|line| {
            if let Some((q, _)) = in_triple {
                update_triple_state(line, q, &mut in_triple);
                return line.to_string();
            }
            scan_line_for_triple(line, &mut in_triple);
            expand_leading_tabs(line)
        })
        .collect();
    lines.join("\n")
}

fn expand_leading_tabs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut leading = true;
    for ch in line.chars() {
        if leading && ch == '\t' {
            out.push_str("    ");
        } else {
            if ch != ' ' {
                leading = false;
            }
            out.push(ch);
        }
    }
    out
}

fn is_top_level_decl(line: &str) -> bool {
    !line.starts_with(' ')
        && (line.starts_with("def ")
            || line.starts_with("async def ")
            || line.starts_with("class "))
}

fn same_tokens(a: &[Token], b: &[Token]) -> bool {
    let same_part = |x: &FStringRawPart, y: &FStringRawPart| match (x, y) {
        (FStringRawPart::Text(s), FStringRawPart::Text(t)) => s == t,
        (
            FStringRawPart::Expr {
                raw: r1,
                format_spec: f1,
                ..
            },
            FStringRawPart::Expr {
                raw: r2,
                format_spec: f2,
                ..
            },
        ) => r1 == r2 && f1 == f2,
        _ => false,
    };
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| match (&x.kind, &y.kind) {
            (TokenKind::FString(p), TokenKind::FString(q)) => {
                p.len() == q.len() && p.iter().zip(q).all(|(x, y)| same_part(x, y))
            }
            (k1, k2) => k1 == k2,
        })
}

/// An open bracket, or the statement itself at the bottom of the stack.
#[derive(Default)]
struct Group {
    is_call: bool,
    is_index: bool,
    /// A `:` was seen since the last comma, so `=` is an annotated default.
    annotated: bool,
    /// Lambdas whose `:` hasn't been reached yet.
    open_lambdas: usize,
}

fn ends_operand(k: &TokenKind) -> bool {
    use TokenKind::*;
    matches!(
        k,
        Ident(_) | Int(_) | MinInt | BigInt(_) | Float(_) | Str(_) | FString(_) | True | False | None | Ellipsis
            | RParen | RBracket | RBrace
    )
}

/// Use standard spacing between tokens on the same line: `x   =   f( 1+2 )` -> `x = f(1 + 2)`.
fn normalize_spacing(src: &str, tokens: &[Token]) -> String {
    use TokenKind::*;
    let mut out = String::with_capacity(src.len());
    let mut copied = 0; // `src[..copied]` has been written to `out`
    let mut groups = vec![Group::default()];
    let mut prev: Option<&Token> = Option::None;
    let mut before_prev: Option<&TokenKind> = Option::None;
    let mut line_start = true;
    let mut verbatim = false; // `use` lines hold Rust paths and inline tables
    let mut prev_unary = false;
    let mut prev_soft_keyword = false; // `match x:` / `case -1:`
    let mut prev_tight = false; // no space around the previous `=` or slice `:`

    for tok in tokens {
        if matches!(tok.kind, Newline | Indent | Dedent | Eof) {
            line_start = true;
            continue;
        }
        if line_start {
            prev = Option::None;
            before_prev = Option::None;
            verbatim = tok.kind == Use;
            groups = vec![Group::default()];
            (prev_unary, prev_soft_keyword, prev_tight) = (false, false, false);
        }

        let after_operand = prev.is_some_and(|p| ends_operand(&p.kind)) && !prev_soft_keyword;
        let unary = match tok.kind {
            Minus | Plus | Star | StarStar => !after_operand,
            Tilde => true,
            _ => false,
        };
        let top = groups.last_mut().expect("bottom group is never popped");
        let tight = match tok.kind {
            Eq => (top.is_call && !top.annotated) || top.open_lambdas > 0,
            Colon if top.open_lambdas > 0 => {
                top.open_lambdas -= 1;
                false
            }
            Colon => {
                top.annotated = true;
                top.is_index
            }
            _ => false,
        };

        if let Some(p) = prev.filter(|_| !verbatim) {
            let gap = &src[p.span.end..tok.span.start];
            if gap.bytes().all(|b| b == b' ' || b == b'\t') {
                let had_space = !gap.is_empty();
                let space = match (&p.kind, &tok.kind) {
                    (LParen | LBracket | LBrace, _) => false,
                    (_, RParen | RBracket | RBrace | Comma | Semicolon | Colon) => false,
                    (Colon, _) => !prev_tight,
                    (Comma | Semicolon, _) => true,
                    (ColonColon, _) | (_, ColonColon) => false,
                    _ if prev_unary => false,
                    (From, Dot | Ellipsis) | (Dot | Ellipsis, Import) => true,
                    (Int(_) | Float(_), Dot) => had_space,
                    (Dot, _) | (_, Dot) => false,
                    (At, _) => false,
                    (ColonEq, _) | (_, ColonEq) => true,
                    (Eq, _) => !prev_tight,
                    (_, Eq) => !tight,
                    _ if prev_soft_keyword => had_space,
                    (Str(_) | FString(_), LParen | LBracket) => had_space,
                    (Ident(_) | RParen | RBracket | RBrace, LParen | LBracket) => false,
                    _ => true,
                };
                out.push_str(&src[copied..p.span.end]);
                if space {
                    out.push(' ');
                }
                copied = tok.span.start;
            }
        }

        match tok.kind {
            LParen | LBracket | LBrace => {
                // `def f[T: Bound]` / `class Box[T: Bound]` hold type parameters, not a slice.
                let type_params = matches!(before_prev, Some(Def | Class));
                groups.push(Group {
                    is_call: tok.kind == LParen,
                    is_index: tok.kind == LBracket && !type_params,
                    ..Group::default()
                });
            }
            RParen | RBracket | RBrace if groups.len() > 1 => {
                groups.pop();
            }
            _ => {
                let top = groups.last_mut().expect("bottom group is never popped");
                match tok.kind {
                    Comma => top.annotated = false,
                    Lambda => top.open_lambdas += 1,
                    _ => {}
                }
            }
        }

        // Keep at least two spaces before a trailing comment.
        let rest = src[tok.span.end..].trim_start_matches([' ', '\t']);
        let gap = src.len() - rest.len() - tok.span.end;
        if rest.starts_with('#') && gap < 2 {
            out.push_str(&src[copied..tok.span.end]);
            out.push_str("  ");
            copied = tok.span.end + gap;
        }

        prev_soft_keyword =
            line_start && matches!(&tok.kind, Ident(s) if s == "match" || s == "case");
        prev_unary = unary;
        prev_tight = tight;
        before_prev = prev.map(|p| &p.kind);
        prev = Some(tok);
        line_start = false;
    }
    out.push_str(&src[copied..]);
    out
}

fn scan_line_for_triple(line: &str, state: &mut Option<(u8, usize)>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_single: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_single {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_single = None;
            }
            i += 1;
            continue;
        }
        if b == b'#' {
            break;
        }
        if (b == b'"' || b == b'\'')
            && bytes.get(i + 1) == Some(&b)
            && bytes.get(i + 2) == Some(&b)
        {
            i += 3;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b
                    && bytes.get(i + 1) == Some(&b)
                    && bytes.get(i + 2) == Some(&b)
                {
                    i += 3;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                *state = Some((b, 3));
                return;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            in_single = Some(b);
        }
        i += 1;
    }
}

fn update_triple_state(line: &str, q: u8, state: &mut Option<(u8, usize)>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == q && bytes.get(i + 1) == Some(&q) && bytes.get(i + 2) == Some(&q) {
            i += 3;
            *state = None;
            if i < bytes.len() {
                let rest = std::str::from_utf8(&bytes[i..]).unwrap_or("");
                scan_line_for_triple(rest, state);
            }
            return;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_tabs_blanks_and_top_decls() {
        let raw = "\n\nimport math   \n\n\n\ndef f(x: int) -> int:\n\treturn x + 1   \n\n\n\ndef g() -> int:\n    return f(1)\n\n";
        let got = format_source(raw).unwrap();
        let expected = "import math\n\n\ndef f(x: int) -> int:\n    return x + 1\n\n\ndef g() -> int:\n    return f(1)\n";
        assert_eq!(got, expected);
    }

    #[test]
    fn preserves_multiline_string() {
        let raw = "s = \"\"\"line1   \n\n\nline2\"\"\"\n";
        let got = format_source(raw).unwrap();
        assert_eq!(got, raw);
    }

    fn fmt_line(src: &str) -> String {
        let once = format_source(src).unwrap();
        assert_eq!(format_source(&once).unwrap(), once, "not idempotent");
        once.trim_end().to_string()
    }

    #[test]
    fn normalizes_spacing_inside_lines() {
        for (raw, want) in [
            ("x   =   1+2", "x = 1 + 2"),
            ("print( x ,y )", "print(x, y)"),
            ("print (x)", "print(x)"),
            ("f(a = 1,b=-2)", "f(a=1, b=-2)"),
            ("y = xs[ 1 : -1 ]", "y = xs[1:-1]"),
            ("d:dict[str,int]={ 'a':1 }", "d: dict[str, int] = {'a': 1}"),
            ("z = - x*-3 if not(a==b) else ~ c", "z = -x * -3 if not (a == b) else ~c"),
            ("g = lambda a,b=2:a+b", "g = lambda a, b=2: a + b"),
            ("ks = [lambda x:x+1]", "ks = [lambda x: x + 1]"),
            ("h = lambda (x:int):x", "h = lambda (x: int): x"),
            ("s = 'a  =  b'#  c  =  d", "s = 'a  =  b'  #  c  =  d"),
            ("s = f\"{a+b}  {c}\"", "s = f\"{a+b}  {c}\""),
            ("use std::cmp::max  as m", "use std::cmp::max  as m"),
            ("v = m [0] [1] . w", "v = m[0][1].w"),
        ] {
            assert_eq!(fmt_line(raw), want, "for {:?}", raw);
        }
        assert_eq!(
            fmt_line("def f[T:P](a:T,b:int=3)->T:\n    return a"),
            "def f[T: P](a: T, b: int = 3) -> T:\n    return a"
        );
        assert_eq!(
            fmt_line("match n:\n    case -1:\n        pass\n    case (0,1)|(1,0):\n        pass"),
            "match n:\n    case -1:\n        pass\n    case (0, 1) | (1, 0):\n        pass"
        );
    }

    #[test]
    fn refuses_source_that_does_not_lex() {
        assert!(format_source("s = \"open\n").is_err());
    }
}
