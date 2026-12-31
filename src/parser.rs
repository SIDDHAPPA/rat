use crate::ast::*;
use crate::diagnostics::{Diagnostic, Span};
use crate::lexer::{int_too_large, lex_fragment, FStringRawPart, Token, TokenKind};
use crate::members::{CLASS, GET, PUT, STATIC};
use crate::types::big_ints;
use crate::nest::{flatten, InnerClass, Inside};
use std::collections::HashMap;

mod percent;
mod walrus;

use crate::decorators::Decorator;

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    next_id: u32,
    file: u32,
    /// How many expressions, types, patterns or blocks we are inside of.
    depth: usize,
    block_depth: usize,
    /// Statements that belong right after the one just returned.
    more_stmts: Vec<Stmt>,
    /// The names of `T = TypeVar("T")`.
    type_vars: Vec<String>,
    /// The type parameters of the functions that we are in.
    open_type_vars: Vec<String>,
    /// The types that names stand for: `Grid = list[list[int]]`.
    type_aliases: std::collections::HashMap<String, TypeAnn>,
    /// The `name` of each `*name` in the tuples of the current statement.
    starred: Vec<(NodeId, Span)>,
    /// How many functions we are inside of.
    fn_depth: usize,
    /// Does the function that is being parsed have a `yield` so far?
    has_yield: bool,
    /// Generators in parentheses of their own, outside of a call that can use them.
    loose_generators: Vec<(NodeId, Span)>,
    /// Functions inside the one that is being parsed.
    inner: crate::nest::Inner,
    /// Those that got a place of their own.
    moved_out: Vec<FnDef>,
    /// Classes and enums inside functions.
    inner_classes: Vec<InnerClass>,
    /// The imports inside of functions and other blocks.
    inner_imports: Vec<ImportStmt>,
    class_type_params: Vec<TypeParam>,
    /// The class variables of the class that was just parsed.
    class_vars: Vec<Stmt>,
    /// The `name := value`s of the statement that is being parsed.
    walrus: Vec<walrus::Walrus>,
    /// The variables that were set that way in the comprehensions of the current function.
    comp_names: Vec<(String, Span)>,
    /// Does the program need the module `functools`, even if it doesn't import it?
    needs_functools: bool,
}

/// Start of the name of the hidden variable that is True if no `break` ended a loop.
const ELSE_NAME: &str = "__rat_chain_else";

/// Does an `if` with this condition hold the `else` of the loop in front of it?
pub fn is_loop_else(cond: &Expr) -> bool {
    matches!(&cond.kind, ExprKind::Name(n) if n.starts_with(ELSE_NAME))
}

/// What a `for` assigns its items to.
#[derive(Clone)]
enum Target {
    Name(String, NodeId, Span),
    Tuple(Vec<Target>, Span),
    /// `*rest`
    Star(String, Span),
}

/// `for target in iter if cond` in a comprehension.
type Clause = (ForTarget, Expr, Option<Expr>);

/// Each bracket counts three times: as an expression, a `not` operand and a unary operand.
const MAX_NESTING: usize = 600;
const MAX_BLOCKS: usize = 100;
/// Longest chain of operators or calls in one expression.
const MAX_EXPR_DEPTH: usize = 1000;

/// Start of the name of the hidden variable that holds the value in `a = b = value`.
pub const CHAIN_NAME: &str = "__rat_chain";

/// Names of the functions that `*` stands for. `__rat_star(xs)` is the argument `*xs`.
pub const STAR: &str = "__rat_star";
/// The built-in that hands a value to the loop over a generator.
pub const YIELD: &str = "__rat_yield";
/// The built-ins `repr` and `str` for `{x!r}` and `{x!s}`, also where those names mean something else.
pub const SHOW_REPR: &str = "__rat_repr";
pub const SHOW_STR: &str = "__rat_str";
/// The method that `xs[a:b] = values` stands for: `xs.__rat_set_slice(values, a, b)`.
pub const SET_SLICE: &str = "__rat_set_slice";
/// `(xs, n)`: the list `xs`, if it has `n` items or more.
pub const AT_LEAST: &str = "__rat_at_least";
/// `format(x, spec)`.
pub const FORMAT: &str = "__rat_format";
/// `(add, items, start)`: `sum` of lists or objects.
pub const FOLD: &str = "__rat_fold";
/// `json.dumps` and `json.loads`.
pub const JSON_DUMPS: &str = "__rat_json_dumps";
pub const JSON_LOADS: &str = "__rat_json_loads";
/// The columns of a list of rows: `zip(*rows)`.
pub const COLUMNS: &str = "__rat_columns";
/// `(xs, n)`: the list `xs`, if it has just `n` items.
pub const EXACTLY: &str = "__rat_exactly";
/// The items of a list as a tuple of a certain length, for `a, b = xs`.
/// Starts the names of the functions that work on an `Any`.
pub const ANY: &str = "__rat_any_";
/// The second part of `tuple[int, ...]`.
pub const ANY_LENGTH: &str = "...";
/// `a:b:c` and `...` in an index with more parts, for Python objects.
pub const PART: &str = "__rat_any_part";
pub const DOTS: &str = "__rat_any_dots";
/// `import x` of a Python package.
pub const PYTHON_IMPORT: &str = "__rat_any_import";

/// One of the parts of `x[a, b:c, ...]`.
enum IndexPart {
    Value(Expr),
    Slice(Box<[Option<Expr>; 3]>, Span),
    Dots(Span),
}

pub const UNPACK: &str = "__rat_unpack";
/// With the name of its class, this makes an exception without raising it: `err = ValueError("no")`.
pub const EXCEPTION: &str = "__rat_exception_";
/// The name of the class of a value: `type(x).__name__`.
/// `NUMBER("+", a, b)` for values that are an `int` or a `float`.
pub const NUMBER: &str = "__rat_number";
pub const TYPE_NAME: &str = "__rat_type_name";
/// What Python shows for `type(x)`: `<class 'int'>`.
pub const TYPE_SHOWN: &str = "__rat_type_shown";
/// Makes one dict from two.
pub const MERGE: &str = "__rat_merge";
/// The dict of `f(**values)`, which can't have the names of the parameters of `f`.
pub const NO_NAMES: &str = "__rat_no_names";
/// The name of the argument `**values`.
pub const NAMED_STAR: &str = "**";

/// `expr as name` in a `with` statement.
type WithItem = (Expr, Option<(String, NodeId, Span)>);
/// `pattern` or `field=pattern`.
type PatternArg = (Option<String>, Pattern);

impl Parser {
    fn new(tokens: Vec<Token>, next_id: u32, file: u32) -> Self {
        Self {
            tokens,
            pos: 0,
            next_id,
            file,
            depth: 0,
            block_depth: 0,
            more_stmts: Vec::new(),
            type_vars: Vec::new(),
            open_type_vars: Vec::new(),
            type_aliases: Default::default(),
            starred: Vec::new(),
            fn_depth: 0,
            has_yield: false,
            loose_generators: Vec::new(),
            inner: Vec::new(),
            moved_out: Vec::new(),
            inner_classes: Vec::new(),
            inner_imports: Vec::new(),
            class_type_params: Vec::new(),
            class_vars: Vec::new(),
            needs_functools: false,
            walrus: Vec::new(),
            comp_names: Vec::new(),
        }
    }

    /// Runs `parse` one level deeper, with an error instead of a crash for absurd nesting.
    fn nested<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        if self.depth >= MAX_NESTING {
            return Err(Diagnostic::new("this is nested too deeply", self.peek().span)
                .with_help("split it into smaller parts, stored in variables"));
        }
        self.depth += 1;
        let out = parse(self);
        self.depth -= 1;
        out
    }

    fn fresh_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    fn peek(&self) -> &Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_at(&self, offset: usize) -> Option<&TokenKind> {
        self.tokens.get(self.pos + offset).map(|t| &t.kind)
    }

    fn advance(&mut self) -> Token {
        let tok = self.peek().clone();
        if self.pos < self.tokens.len().saturating_sub(1) {
            self.pos += 1;
        }
        tok
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek_kind(), TokenKind::Newline | TokenKind::Semicolon) {
            self.advance();
        }
    }

    fn expect(&mut self, expected: &TokenKind, what: &str) -> Result<Token, Diagnostic> {
        if self.peek_kind() == expected {
            Ok(self.advance())
        } else {
            Err(Diagnostic::new(
                format!("expected {}", what),
                self.peek().span,
            ))
        }
    }

    fn check_ident_allowed(&self, name: &str, span: Span) -> Result<(), Diagnostic> {
        if name.starts_with("__rat_") {
            return Err(Diagnostic::new(
                format!("identifier `{}` is reserved by Rat (names starting with `__rat_` aren't allowed)", name),
                span,
            ));
        }
        Ok(())
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Ident(name) => {
                self.check_ident_allowed(&name, tok.span)?;
                self.advance();
                Ok((name, tok.span))
            }
            _ => {
                let error = Diagnostic::new(format!("expected {}", what), tok.span);
                Err(match crate::lexer::keyword_text(&tok.kind) {
                    Some(word) => error.with_help(format!("`{}` is a reserved word; pick another name", word)),
                    None => error,
                })
            }
        }
    }

    fn reserved_error(&self, tok: &Token) -> Option<Diagnostic> {
        (tok.kind == TokenKind::Yield).then(|| {
            Diagnostic::new("`yield` only works on a line of its own", tok.span)
                .with_help("Rat's generators can't be sent values, so `yield` gives nothing back")
        })
    }

    fn parse_program(&mut self) -> Result<Program, Diagnostic> {
        let mut items = Vec::new();
        self.skip_newlines();
        while !matches!(self.peek_kind(), TokenKind::Eof) {
            if matches!(self.peek_kind(), TokenKind::Indent) {
                return Err(Diagnostic::new("unexpected indent", self.peek().span));
            }
            if matches!(self.peek_kind(), TokenKind::Dedent) {
                return Err(Diagnostic::new(
                    "unindent does not match any outer indentation level",
                    self.peek().span,
                ));
            }
            let decorators = self.parse_decorators()?;
            if self.skip_type_var() || self.skip_type_alias()? {
                continue;
            }
            let item = match self.peek_kind() {
                TokenKind::Def | TokenKind::Async => {
                    let f = self.parse_def()?;
                    let all = crate::decorators::function(f, decorators, &mut self.next_id)?;
                    self.needs_functools |= all.needs_functools;
                    items.extend(all.before.into_iter().map(TopItem::Stmt));
                    items.extend(all.functions.into_iter().map(TopItem::Func));
                    items.extend(all.after.into_iter().map(TopItem::Stmt));
                    self.skip_newlines();
                    continue;
                }
                TokenKind::Extern => TopItem::ExternFunc(self.parse_extern_def()?),
                TokenKind::Class => {
                    let mut class = self.parse_class_or_enum()?;
                    if let TopItem::Class(c) = &mut class {
                        self.decorate_class(c, decorators)?;
                    }
                    items.push(class);
                    items.extend(self.class_vars.drain(..).map(TopItem::Stmt));
                    self.skip_newlines();
                    continue;
                }
                TokenKind::Import | TokenKind::From => {
                    let mut import = self.parse_import()?;
                    if is_known_import(&mut import) {
                        self.skip_newlines();
                        continue;
                    }
                    TopItem::Import(import)
                }
                TokenKind::Use => self.parse_use_item()?,
                _ => {
                    let s = self.parse_stmt()?;
                    items.push(TopItem::Stmt(s));
                    items.extend(self.more_stmts.drain(..).map(TopItem::Stmt));
                    self.skip_newlines();
                    continue;
                }
            };
            items.push(item);
            self.skip_newlines();
        }
        let script = items.iter().filter_map(|i| match i {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        });
        self.check_comp_names(0, script)?;
        if let Some(w) = self.walrus.first() {
            return Err(Diagnostic::new("`:=` can't be used here", w.span));
        }
        items.extend(self.moved_out.drain(..).map(TopItem::Func));
        items.extend(self.inner_classes.drain(..).map(|c| c.item));
        let imports = std::mem::take(&mut self.inner_imports);
        check_inner_imports(&imports, &items)?;
        items.extend(imports.into_iter().map(TopItem::Import));
        if self.needs_functools {
            let span = self.peek().span;
            items.push(TopItem::Import(ImportStmt::FromImport { module: "functools".to_string(), names: Vec::new(), span }));
        }
        Ok(Program {
            items,
            next_id: self.next_id,
        })
    }

    /// The lines with `@name` or `@name(...)` in front of a function or class.
    fn parse_decorators(&mut self) -> Result<Vec<Decorator>, Diagnostic> {
        let mut found = Vec::new();
        while matches!(self.peek_kind(), TokenKind::At) {
            let at = self.advance().span;
            let expr = self.parse_postfix()?;
            let span = at.merge(expr.span);
            if !matches!(self.peek_kind(), TokenKind::Newline) {
                return Err(Diagnostic::new("expected a new line after the decorator", self.peek().span));
            }
            self.skip_newlines();
            found.push(Decorator::new(expr, span)?);
        }
        let is_next = matches!(self.peek_kind(), TokenKind::Def | TokenKind::Async | TokenKind::Class);
        if !found.is_empty() && !is_next {
            return Err(Diagnostic::new("expected `def` or `class` after the decorator", self.peek().span));
        }
        Ok(found)
    }

    fn decorate_class(&mut self, c: &mut ClassDef, decorators: Vec<Decorator>) -> Result<(), Diagnostic> {
        for d in decorators {
            if d.name != "dataclass" {
                return Err(Diagnostic::new("this decorator isn't supported in Rat yet", d.span)
                    .with_help("a class can only have `@dataclass`"));
            }
            c.is_dataclass = true;
            crate::decorators::dataclass(c, &d, &mut self.next_id)?;
        }
        Ok(())
    }

    /// Remembers `Grid = list[list[int]]` and the like, and skips it.
    fn skip_type_alias(&mut self) -> Result<bool, Diagnostic> {
        const GENERIC: [&str; 14] = [
            "list", "dict", "set", "tuple", "hashdict", "List", "Dict", "Set", "Tuple", "Callable", "Optional", "Union",
            "Iterable", "Iterator",
        ];
        const PLAIN: [&str; 4] = ["int", "float", "str", "bool"];
        let ident = |c: &Self, i: usize| match c.peek_at(i) {
            Some(TokenKind::Ident(n)) => n.clone(),
            _ => String::new(),
        };
        // `type Grid = ...` and `Grid: TypeAlias = ...`
        let has_word = ident(self, 0) == "type" && !ident(self, 1).is_empty() && self.peek_at(2) == Some(&TokenKind::Eq);
        let has_ann = self.peek_at(1) == Some(&TokenKind::Colon) && ident(self, 2) == "TypeAlias";
        let name = ident(self, has_word as usize);
        let start = if has_ann { 3 } else { 1 + has_word as usize };
        if name.is_empty() || self.peek_at(start) != Some(&TokenKind::Eq) {
            return Ok(false);
        }
        let is_type_name = name.starts_with(|c: char| c.is_uppercase());
        let first = ident(self, start + 1);
        let is_new_type = first == "NewType" && self.peek_at(start + 2) == Some(&TokenKind::LParen);
        let is_plain = match self.peek_at(start + 2) {
            Some(TokenKind::Newline | TokenKind::Eof) | None => PLAIN.contains(&first.as_str()) && is_type_name,
            Some(TokenKind::LBracket) => GENERIC.contains(&first.as_str()),
            Some(TokenKind::Pipe) => is_type_name && (PLAIN.contains(&first.as_str()) || self.peek_at(start + 3) == Some(&TokenKind::None)),
            _ => false,
        };
        if !(has_word || has_ann || is_new_type || is_plain) {
            return Ok(false);
        }
        (0..=start).for_each(|_| drop(self.advance()));
        if is_new_type {
            // `UserId = NewType("UserId", int)`
            (0..4).for_each(|_| drop(self.advance()));
        }
        let ann = self.parse_type_ann()?;
        if is_new_type {
            self.expect(&TokenKind::RParen, "`)`")?;
        }
        self.expect_stmt_end()?;
        self.type_aliases.insert(name, ann);
        Ok(true)
    }

    /// Remembers `T = TypeVar("T")` and skips it: a function or class that uses `T` is generic.
    fn skip_type_var(&mut self) -> bool {
        let is_one = match (self.peek_kind(), self.peek_at(1), self.peek_at(2), self.peek_at(3)) {
            (TokenKind::Ident(_), Some(TokenKind::Eq), Some(TokenKind::Ident(f)), Some(TokenKind::LParen)) => f == "TypeVar",
            _ => false,
        };
        if !is_one {
            return false;
        }
        if let TokenKind::Ident(name) = self.peek_kind() {
            let name = name.clone();
            self.type_vars.push(name);
        }
        while !matches!(self.peek_kind(), TokenKind::Newline | TokenKind::Eof) {
            self.advance();
        }
        self.skip_newlines();
        true
    }

    fn parse_import(&mut self) -> Result<ImportStmt, Diagnostic> {
        let start_tok = self.advance();
        match start_tok.kind {
            TokenKind::Import => {
                let (module, mut end) = self.parse_dotted_name("module name")?;
                let alias = if matches!(self.peek_kind(), TokenKind::As) {
                    self.advance();
                    let (a, a_span) = self.expect_ident("alias name")?;
                    end = a_span;
                    Some(a)
                } else {
                    None
                };
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    // `import os, sys` goes on as `import sys`.
                    self.tokens[self.pos].kind = TokenKind::Import;
                } else {
                    self.expect_stmt_end()?;
                }
                Ok(ImportStmt::Import {
                    module,
                    alias,
                    span: start_tok.span.merge(end),
                })
            }
            TokenKind::From => {
                let (mut module, _) = self.expect_ident("module name")?;
                let mut end;
                while matches!(self.peek_kind(), TokenKind::Dot) {
                    self.advance();
                    let (seg, _) = self.expect_ident("module name")?;
                    module.push('.');
                    module.push_str(&seg);
                }
                self.expect(&TokenKind::Import, "`import`")?;
                let mut names = Vec::new();
                loop {
                    let (name, n_span) = self.expect_ident("imported name")?;
                    end = n_span;
                    let alias = if matches!(self.peek_kind(), TokenKind::As) {
                        self.advance();
                        let (a, a_span) = self.expect_ident("alias name")?;
                        end = a_span;
                        Some(a)
                    } else {
                        None
                    };
                    names.push((name, alias));
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        continue;
                    }
                    break;
                }
                self.expect_stmt_end()?;
                Ok(ImportStmt::FromImport {
                    module,
                    names,
                    span: start_tok.span.merge(end),
                })
            }
            _ => unreachable!(),
        }
    }

    fn parse_use_item(&mut self) -> Result<TopItem, Diagnostic> {
        let start_tok = self.expect(&TokenKind::Use, "`use`")?;
        let (first, first_span) = self.expect_ident("crate or module name")?;
        if matches!(self.peek_kind(), TokenKind::Eq) {
            self.advance();
            let (spec, end_span) = match self.peek().clone() {
                Token {
                    kind: TokenKind::Str(ver),
                    span,
                } => {
                    self.advance();
                    (CrateSpec::Version(ver), span)
                }
                Token {
                    kind: TokenKind::LBrace,
                    ..
                } => {
                    self.advance();
                    let (key, kspan) = self.expect_ident("dependency key (`path` or `version`)")?;
                    self.expect(&TokenKind::Eq, "`=`")?;
                    let val_tok = self.advance();
                    let val = match val_tok.kind {
                        TokenKind::Str(s) => s,
                        _ => {
                            return Err(Diagnostic::new(
                                "expected string literal for dependency value",
                                val_tok.span,
                            ));
                        }
                    };
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                    }
                    let end = self.expect(&TokenKind::RBrace, "`}`")?;
                    let spec = match key.as_str() {
                        "path" => CrateSpec::Path(val),
                        "version" => CrateSpec::Version(val),
                        _ => {
                            return Err(Diagnostic::new(
                                format!("unsupported dependency key `{}` (expected `path` or `version`)", key),
                                kspan,
                            ));
                        }
                    };
                    (spec, end.span)
                }
                other => {
                    return Err(Diagnostic::new(
                        "expected version string or `{ path = \"...\" }`",
                        other.span,
                    ));
                }
            };
            self.expect_stmt_end()?;
            return Ok(TopItem::CrateDep {
                name: first,
                spec,
                span: start_tok.span.merge(end_span),
            });
        }

        // Rust path import: `use std::cmp::max [as alias]` or `use foo::*`
        let mut path = first;
        let mut end = first_span;
        if !matches!(self.peek_kind(), TokenKind::ColonColon) {
            return Err(Diagnostic::new(
                "expected `::` for a Rust import or `=` for a Cargo crate dependency",
                self.peek().span,
            ));
        }
        while matches!(self.peek_kind(), TokenKind::ColonColon) {
            self.advance();
            path.push_str("::");
            if matches!(self.peek_kind(), TokenKind::Star) {
                let st = self.advance();
                path.push('*');
                end = st.span;
                break;
            }
            let (seg, sspan) = self.expect_ident("path segment")?;
            path.push_str(&seg);
            end = sspan;
        }
        let alias = if matches!(self.peek_kind(), TokenKind::As) {
            self.advance();
            let (a, a_span) = self.expect_ident("alias name")?;
            end = a_span;
            Some(a)
        } else {
            None
        };
        self.expect_stmt_end()?;
        Ok(TopItem::RustUse {
            path,
            alias,
            span: start_tok.span.merge(end),
        })
    }

    fn parse_extern_def(&mut self) -> Result<ExternFnDef, Diagnostic> {
        let ext_tok = self.expect(&TokenKind::Extern, "`extern`")?;
        self.expect(&TokenKind::Def, "`def`")?;
        let (name, name_span) = self.expect_ident("extern function name")?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RParen) {
            let (p_name, p_span) = self.expect_ident("parameter name")?;
            let mut end_span = p_span;
            let ann = if matches!(self.peek_kind(), TokenKind::Colon) {
                self.advance();
                let a = self.parse_type_ann()?;
                end_span = a.span;
                Some(a)
            } else {
                None
            };
            params.push(Param {
                id: self.fresh_id(),
                name: p_name,
                ann,
                default: None,
                span: p_span.merge(end_span),
            });
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        let mut end = self.expect(&TokenKind::RParen, "`)`")?.span;
        check_unique(params.iter().map(|p| (&p.name, p.span)), "parameter", &format!("`{}`", name))?;
        let ret_ann = if matches!(self.peek_kind(), TokenKind::Arrow) {
            self.advance();
            let r = self.parse_type_ann()?;
            end = r.span;
            Some(r)
        } else {
            None
        };
        let rust_target = if matches!(self.peek_kind(), TokenKind::Eq) {
            self.advance();
            let tok = self.advance();
            match tok.kind {
                TokenKind::Str(s) => {
                    end = tok.span;
                    Some(s)
                }
                _ => {
                    return Err(Diagnostic::new(
                        "expected Rust callable path string after `=`",
                        tok.span,
                    ));
                }
            }
        } else {
            None
        };
        self.expect_stmt_end()?;
        Ok(ExternFnDef {
            id: self.fresh_id(),
            name,
            name_span,
            params,
            ret_ann,
            rust_target,
            span: ext_tok.span.merge(end),
        })
    }

    fn parse_type_params(&mut self) -> Result<Vec<TypeParam>, Diagnostic> {
        let mut type_params = Vec::new();
        if matches!(self.peek_kind(), TokenKind::LBracket) {
            self.advance();
            while !matches!(self.peek_kind(), TokenKind::RBracket) {
                let (tp_name, tp_span) = self.expect_ident("type parameter name")?;
                let mut end_span = tp_span;
                let bound = if matches!(self.peek_kind(), TokenKind::Colon) {
                    self.advance();
                    let (bname, bspan) = self.parse_dotted_name("protocol bound")?;
                    end_span = bspan;
                    Some((bname, bspan))
                } else {
                    None
                };
                type_params.push(TypeParam {
                    name: tp_name,
                    bound,
                    span: tp_span.merge(end_span),
                });
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect(&TokenKind::RBracket, "`]`")?;
        }
        check_unique(type_params.iter().map(|t| (&t.name, t.span)), "type parameter", "this list")?;
        Ok(type_params)
    }

    /// `yield x` becomes a call of the built-in `YIELD`, and `yield from xs` a loop with one.
    fn parse_yield(&mut self) -> Result<Stmt, Diagnostic> {
        let tok = self.advance();
        if self.fn_depth == 0 {
            return Err(Diagnostic::new("`yield` only works in a function", tok.span));
        }
        self.has_yield = true;
        let is_from = matches!(self.peek_kind(), TokenKind::From);
        if is_from {
            self.advance();
        }
        let ends = matches!(
            self.peek_kind(),
            TokenKind::Newline | TokenKind::Semicolon | TokenKind::Dedent | TokenKind::Eof
        );
        let value = match ends && !is_from {
            true => Expr { id: self.fresh_id(), kind: ExprKind::None, span: tok.span },
            false => self.parse_expr_or_tuple()?,
        };
        let span = tok.span.merge(value.span);
        self.expect_stmt_end()?;
        if !is_from {
            return Ok(self.yield_stmt(value, span));
        }
        let var_id = self.fresh_id();
        let name = format!("__rat_item_{}", var_id.0);
        let item = Expr { id: self.fresh_id(), kind: ExprKind::Name(name.clone()), span: value.span };
        let body = vec![self.yield_stmt(item, span)];
        let target = ForTarget::Name(name, var_id, value.span);
        Ok(Stmt { id: self.fresh_id(), kind: StmtKind::For { target, iter: value, body }, span })
    }

    fn yield_stmt(&mut self, value: Expr, span: Span) -> Stmt {
        let callee = Box::new(Expr { id: self.fresh_id(), kind: ExprKind::Name(YIELD.to_string()), span });
        let args = vec![CallArg { name: None, span: value.span, value }];
        let call = Expr { id: self.fresh_id(), kind: ExprKind::Call { callee, args }, span };
        Stmt { id: self.fresh_id(), kind: StmtKind::Expr(call), span }
    }

    fn parse_def(&mut self) -> Result<FnDef, Diagnostic> {
        let is_async = if matches!(self.peek_kind(), TokenKind::Async) {
            self.advance();
            true
        } else {
            false
        };
        let def_tok = self.expect(&TokenKind::Def, "`def`")?;
        let (name, name_span) = self.expect_ident("function name")?;
        let mut type_params = self.parse_type_params()?;
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut params: Vec<Param> = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RParen) {
            if matches!(self.peek_kind(), TokenKind::StarStar) {
                let star = self.advance().span;
                let (name, name_span) = self.expect_ident("parameter name")?;
                let mut span = star.merge(name_span);
                let mut ann = None;
                if matches!(self.peek_kind(), TokenKind::Colon) {
                    self.advance();
                    let a = self.parse_type_ann()?;
                    span = span.merge(a.span);
                    ann = Some(TypeAnn {
                        span: a.span,
                        kind: TypeAnnKind::Generic(NAMED_REST_TYPE.to_string(), vec![a]),
                    });
                }
                let default = Expr { id: self.fresh_id(), kind: ExprKind::Dict(Vec::new()), span: name_span };
                params.push(Param { id: self.fresh_id(), name, ann, default: Some(default), span });
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                }
                if !matches!(self.peek_kind(), TokenKind::RParen) {
                    return Err(Diagnostic::new("the parameter with `**` must be the last one", span));
                }
                break;
            }
            let star = matches!(self.peek_kind(), TokenKind::Star | TokenKind::Slash).then(|| self.advance().span);
            if star.is_some() && matches!(self.peek_kind(), TokenKind::Comma | TokenKind::RParen) {
                // `*,`: calls name the parameters after it. Here they may.
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                }
                continue;
            }
            let (p_name, p_span) = self.expect_ident("parameter name")?;
            let mut end_span = p_span;
            let mut ann = if matches!(self.peek_kind(), TokenKind::Colon) {
                self.advance();
                let a = self.parse_type_ann()?;
                end_span = a.span;
                Some(a)
            } else {
                None
            };
            if let Some(star) = star {
                if params.iter().any(Param::is_rest) {
                    return Err(Diagnostic::new("only one parameter can have a `*`", star));
                }
                ann = ann.map(|a| TypeAnn {
                    span: a.span,
                    kind: TypeAnnKind::Generic(REST_TYPE.to_string(), vec![a]),
                });
                if matches!(self.peek_kind(), TokenKind::Eq) {
                    return Err(Diagnostic::new("a `*` parameter can't have a default", self.peek().span));
                }
                params.push(Param {
                    id: self.fresh_id(),
                    name: p_name,
                    ann,
                    default: Some(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::List(Vec::new()),
                        span: p_span,
                    }),
                    span: star.merge(end_span),
                });
                if !matches!(self.peek_kind(), TokenKind::Comma) {
                    break;
                }
                self.advance();
                continue;
            }
            let default = if matches!(self.peek_kind(), TokenKind::Eq) {
                self.advance();
                let d = self.parse_expr()?;
                end_span = d.span;
                Some(d)
            } else {
                None
            };
            params.push(Param {
                id: self.fresh_id(),
                name: p_name,
                ann,
                default,
                span: p_span.merge(end_span),
            });
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "`)`")?;
        check_unique(params.iter().map(|p| (&p.name, p.span)), "parameter", &format!("`{}`", name))?;
        let ret_ann = if matches!(self.peek_kind(), TokenKind::Arrow) {
            self.advance();
            Some(self.parse_type_ann()?)
        } else {
            None
        };
        let open = self.open_type_vars.len();
        let used = params.iter().filter_map(|p| p.ann.as_ref()).chain(&ret_ann);
        let mut names = Vec::new();
        used.for_each(|t| type_names(t, &mut names));
        for n in names {
            let is_known = type_params.iter().chain(&self.class_type_params).any(|p| p.name == n)
                || self.open_type_vars.contains(&n);
            if !is_known && self.type_vars.contains(&n) {
                type_params.push(TypeParam { name: n, bound: None, span: name_span });
            }
        }
        self.open_type_vars.extend(type_params.iter().map(|p| p.name.clone()));
        self.expect(&TokenKind::Colon, "`:`")?;
        self.fn_depth += 1;
        let outer_has_yield = std::mem::take(&mut self.has_yield);
        let before = (self.inner.len(), self.moved_out.len(), self.inner_classes.len());
        let comp_names = self.comp_names.len();
        let body = self.parse_suite()?;
        let inside = self.inner[before.0..].iter().flat_map(|(_, f)| &f.body).cloned().collect::<Vec<_>>();
        self.check_comp_names(comp_names, body.iter().chain(&inside))?;
        self.open_type_vars.truncate(open);
        let is_generator = std::mem::replace(&mut self.has_yield, outer_has_yield);
        self.fn_depth -= 1;
        if is_async && is_generator {
            return Err(Diagnostic::new("`yield` in an `async def` isn't supported in Rat yet", name_span));
        }
        let end_span = body.last().map(|s| s.span).unwrap_or(name_span);
        let mut f = FnDef {
            id: self.fresh_id(),
            name,
            is_async,
            is_generator,
            type_params,
            params,
            ret_ann,
            body,
            span: def_tok.span.merge(end_span),
            name_span,
            shares: Vec::new(),
            needs: Vec::new(),
            outer_type_params: Vec::new(),
        };
        if self.inner_classes.len() > before.2 {
            let inside = Inside {
                functions: &mut self.inner[before.0..],
                moved_out: &mut self.moved_out[before.1..],
                classes: &mut self.inner_classes[before.2..],
            };
            crate::nest::name_classes(&mut f, inside)?;
        }
        if self.fn_depth == 0 {
            self.moved_out.extend(flatten(&mut f, &mut self.inner, &self.class_type_params)?);
        }
        Ok(f)
    }

    /// Starts the body of a class. Is it on the same line, as in `class Empty: pass`?
    fn start_body(&mut self, what: &str) -> Result<bool, Diagnostic> {
        if !matches!(self.peek_kind(), TokenKind::Newline) {
            return Ok(true);
        }
        self.advance();
        self.expect(&TokenKind::Indent, what)?;
        self.skip_newlines();
        Ok(false)
    }

    /// Is this the end of a class body that `start_body` started?
    fn at_body_end(&mut self, one_line: bool) -> bool {
        if !one_line {
            return matches!(self.peek_kind(), TokenKind::Dedent | TokenKind::Eof);
        }
        // The line may end with a `;`.
        let after = |p: &Self, kind| p.tokens[p.pos - 1].kind == kind;
        if after(self, TokenKind::Semicolon) && matches!(self.peek_kind(), TokenKind::Newline) {
            self.advance();
        }
        after(self, TokenKind::Newline) || matches!(self.peek_kind(), TokenKind::Dedent | TokenKind::Eof)
    }

    fn parse_class_or_enum(&mut self) -> Result<TopItem, Diagnostic> {
        let cls_tok = self.expect(&TokenKind::Class, "`class`")?;
        let (name, name_span) = self.expect_ident("class name")?;
        let type_params = self.parse_type_params()?;
        self.class_type_params = type_params.clone();
        let item = self.parse_class_rest(cls_tok, name, name_span, type_params);
        self.class_type_params.clear();
        item
    }

    /// A class that isn't at the top level of the file. It leaves a `pass` where it was.
    fn parse_inner_class(&mut self) -> Result<Stmt, Diagnostic> {
        let id = self.fresh_id();
        // Its methods are no functions inside the one around the class.
        let fn_depth = std::mem::take(&mut self.fn_depth);
        let has_yield = std::mem::take(&mut self.has_yield);
        let type_params = std::mem::take(&mut self.class_type_params);
        let start = self.peek().span;
        let name_span = self.tokens.get(self.pos + 1).map_or(start, |t| t.span);
        let item = self.parse_class_or_enum()?;
        if let Some(s) = self.class_vars.first() {
            return Err(Diagnostic::new("only a class at the top level of a file can have class variables", s.span)
                .with_help("move the class out, or use a variable in front of it"));
        }
        self.fn_depth = fn_depth;
        self.has_yield = has_yield;
        self.class_type_params = type_params;
        self.inner_classes.push(InnerClass { id, item, name_span, is_named: fn_depth == 0 });
        Ok(Stmt { id, kind: StmtKind::Pass, span: start })
    }

    /// Is this `LIMIT = 10` or `count: ClassVar[int] = 0` in a class?
    fn at_class_var(&self) -> bool {
        match self.peek_at(1) {
            Some(TokenKind::Eq) => true,
            Some(TokenKind::Colon) => {
                matches!(self.peek_at(2), Some(TokenKind::Ident(n)) if n == "ClassVar" || n == "Final")
            }
            _ => false,
        }
    }

    fn parse_class_var_type(&mut self) -> Result<Option<TypeAnn>, Diagnostic> {
        if !matches!(self.peek_kind(), TokenKind::Colon) {
            return Ok(None);
        }
        self.advance();
        if matches!(self.peek_at(1), Some(TokenKind::Eq)) {
            self.advance();
            return Ok(None);
        }
        Ok(match self.parse_type_ann()?.kind {
            TypeAnnKind::Generic(_, mut args) if args.len() == 1 => Some(args.remove(0)),
            _ => None,
        })
    }

    /// A method with `@property`, `@area.setter`, `@staticmethod`, `@classmethod` or
    /// `@abstractmethod`.
    fn parse_decorated(&mut self) -> Result<FnDef, Diagnostic> {
        let mut prefix = "";
        let mut name = String::new();
        let mut is_abstract = false;
        for d in self.parse_decorators()? {
            let new = match d.name.as_str() {
                _ if d.is_setter => PUT,
                "property" | "cached_property" => GET,
                "staticmethod" => STATIC,
                "classmethod" => CLASS,
                "abstractmethod" => {
                    is_abstract = true;
                    continue;
                }
                "override" | "final" => continue,
                _ => {
                    return Err(Diagnostic::new("this decorator isn't supported in Rat yet", d.span).with_help(
                        "methods can have `@property`, `@name.setter`, `@staticmethod`, `@classmethod` or `@abstractmethod`",
                    ));
                }
            };
            if !prefix.is_empty() {
                return Err(Diagnostic::new("these decorators don't go together", d.span));
            }
            prefix = new;
            name = d.name;
        }
        if matches!(self.peek_kind(), TokenKind::Class) {
            return Err(Diagnostic::new("expected `def` after the decorator", self.peek().span));
        }
        let mut f = self.parse_def()?;
        let has_self = f.params.first().is_some_and(|p| p.name == "self");
        let problem = match prefix {
            PUT if f.name != name => Some(format!("the setter of `{0}` must be called `{0}` too", name)),
            PUT if !has_self || f.params.len() != 2 => {
                Some("a setter has two parameters: `self` and the new value".to_string())
            }
            GET if !has_self || f.params.len() != 1 => Some("a property has one parameter: `self`".to_string()),
            GET | PUT if f.is_generator => Some("a property can't have a `yield`".to_string()),
            STATIC if has_self => Some("a static method has no `self`".to_string()),
            CLASS if f.params.first().is_none_or(|p| p.ann.is_some() || p.name == "self") => {
                Some("the first parameter of a class method is `cls`".to_string())
            }
            _ => None,
        };
        if let Some(problem) = problem {
            return Err(Diagnostic::new(problem, f.name_span));
        }
        f.name = format!("{}{}", prefix, f.name);
        if is_abstract {
            crate::decorators::make_abstract(&mut f, &mut self.next_id);
        }
        Ok(f)
    }

    fn parse_class_rest(
        &mut self,
        cls_tok: Token,
        name: String,
        name_span: Span,
        mut type_params: Vec<TypeParam>,
    ) -> Result<TopItem, Diagnostic> {
        let mut formatters: Vec<FieldDef> = Vec::new();
        let mut more_bases: Vec<(String, Span)> = Vec::new();
        let base = if matches!(self.peek_kind(), TokenKind::LParen) {
            self.advance();
            if matches!(self.peek_kind(), TokenKind::RParen) {
                self.advance();
                None
            } else {
                let mut found: Option<(String, Span)> = None;
                while !matches!(self.peek_kind(), TokenKind::RParen) {
                    let (mut bname, mut bspan) = self.expect_ident("base class name")?;
                    if bname == "metaclass" && matches!(self.peek_kind(), TokenKind::Eq) {
                        self.advance();
                        self.expect_ident("the metaclass")?;
                        bname = "ABC".to_string();
                    }
                    while matches!(self.peek_kind(), TokenKind::Dot) {
                        self.advance();
                        let (seg, sspan) = self.expect_ident("base class name")?;
                        bname.push('.');
                        bname.push_str(&seg);
                        bspan = bspan.merge(sspan);
                    }
                    match bname.as_str() {
                        // Any class can have abstract methods.
                        "ABC" | "abc.ABC" | "object" => {}
                        "Generic" if matches!(self.peek_kind(), TokenKind::LBracket) => {
                            self.advance();
                            while let TokenKind::Ident(n) = self.peek_kind() {
                                type_params.push(TypeParam { name: n.clone(), bound: None, span: self.peek().span });
                                self.advance();
                                if matches!(self.peek_kind(), TokenKind::Comma) {
                                    self.advance();
                                }
                            }
                            self.expect(&TokenKind::RBracket, "`]`")?;
                            self.class_type_params = type_params.clone();
                        }
                        // The members of `class Color(str, Enum)` only differ from others as text.
                        "Enum" | "enum.Enum" if matches!(&found, Some((b, _)) if b == "str" || b == "int") => {
                            found = Some((bname, bspan));
                        }
                        // How `argparse` writes its help.
                        _ if found.as_ref().is_some_and(|(b, _)| b.ends_with("HelpFormatter")) && bname.ends_with("HelpFormatter") => {
                            formatters.push(FieldDef {
                                name: crate::argparse::MORE_BASES.to_string(),
                                ann: TypeAnn { kind: TypeAnnKind::Named(bname), span: bspan },
                                default: None,
                                is_made_each: false,
                                span: bspan,
                            });
                        }
                        _ if found.is_some() => {
                            more_bases.push((bname, bspan));
                        }
                        _ => found = Some((bname, bspan)),
                    }
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen, "`)`")?;
                found
            }
        } else {
            None
        };
        if matches!(base.as_ref().map(|(b, _)| b.as_str()), Some("Enum" | "enum.Enum")) {
            return Ok(TopItem::Enum(self.parse_enum_body(
                cls_tok.span,
                name,
                name_span,
                type_params,
            )?));
        }
        self.expect(&TokenKind::Colon, "`:`")?;
        let one_line = self.start_body("indented class body")?;

        let mut fields = formatters;
        let mut methods: Vec<FnDef> = Vec::new();
        let mut end_span = name_span;
        // The class variables so far, which the body can use without the name of the class.
        let mut variables: HashMap<String, String> = HashMap::new();
        let mut set: Vec<(String, Span)> = Vec::new();

        while !self.at_body_end(one_line) {
            match self.peek_kind() {
                TokenKind::At => {
                    let m = self.parse_decorated()?;
                    end_span = m.span;
                    methods.push(m);
                }
                TokenKind::Pass | TokenKind::Ellipsis => {
                    end_span = self.advance().span;
                    self.expect_stmt_end()?;
                }
                TokenKind::Str(_) => {
                    // Docstring
                    end_span = self.advance().span;
                    while matches!(self.peek_kind(), TokenKind::Str(_)) {
                        self.advance();
                    }
                    self.expect_stmt_end()?;
                }
                TokenKind::Def | TokenKind::Async if !one_line => {
                    let m = self.parse_def()?;
                    end_span = m.span;
                    methods.push(m);
                }
                TokenKind::Ident(_) => {
                    let is_var = self.at_class_var();
                    if !methods.is_empty() && !is_var {
                        return Err(Diagnostic::new(
                            "class fields must be declared before methods",
                            self.peek().span,
                        ));
                    }
                    let (f_name, f_span) = self.expect_ident("field name")?;
                    if is_var {
                        let ann = self.parse_class_var_type()?;
                        self.expect(&TokenKind::Eq, "`=` and the value of the class variable")?;
                        let mut value = self.parse_expr_or_tuple()?;
                        end_span = value.span;
                        self.expect_stmt_end()?;
                        if !one_line {
                            self.skip_newlines();
                        }
                        // It tells Python which fields there are, as the class itself does here.
                        if f_name == "__slots__" {
                            continue;
                        }
                        rename_vars_in(&mut value, &variables);
                        let variable = crate::members::variable(&name, &f_name);
                        let target = Expr { id: self.fresh_id(), kind: ExprKind::Name(variable.clone()), span: f_span };
                        let kind = StmtKind::Assign { target, ann, value };
                        let id = self.fresh_id();
                        self.class_vars.push(Stmt { id, kind, span: f_span.merge(end_span) });
                        set.push((f_name.clone(), f_span));
                        variables.insert(f_name, variable);
                        continue;
                    }
                    self.expect(&TokenKind::Colon, "`:` and a field type")?;
                    let ann = self.parse_type_ann()?;
                    let mut f_end = ann.span;
                    let default = if matches!(self.peek_kind(), TokenKind::Eq) {
                        self.advance();
                        let d = self.parse_expr()?;
                        f_end = d.span;
                        Some(d)
                    } else {
                        None
                    };
                    self.expect_stmt_end()?;
                    end_span = f_end;
                    fields.push(FieldDef {
                        name: f_name,
                        ann,
                        default,
                        is_made_each: false,
                        span: f_span.merge(f_end),
                    });
                }
                _ => {
                    if let Some(err) = self.reserved_error(self.peek()) {
                        return Err(err);
                    }
                    if matches!(self.peek_kind(), TokenKind::Class) {
                        return Err(Diagnostic::new("a class can't be inside another class", self.peek().span)
                            .with_help("move it out, in front of this one"));
                    }
                    return Err(Diagnostic::new(
                        "expected field declaration or method definition in class body",
                        self.peek().span,
                    ));
                }
            }
            if !one_line {
                self.skip_newlines();
            }
        }
        if !one_line {
            self.expect(&TokenKind::Dedent, "dedent")?;
        }
        let owner = format!("class `{}`", name);
        let field_names = fields.iter().map(|f| (&f.name, f.span));
        check_unique(field_names.clone(), "field", &owner)?;
        check_unique(methods.iter().map(|m| (&m.name, m.name_span)), "method", &owner)?;
        let shown: Vec<(String, Span)> = methods
            .iter()
            .filter(|m| !m.name.starts_with(PUT))
            .map(|m| (crate::members::original_names(&m.name), m.name_span))
            .collect();
        let is_plain = |(m, (n, _)): (&FnDef, &(String, Span))| m.name == *n;
        let all_plain = methods.iter().filter(|m| !m.name.starts_with(PUT)).zip(&shown).all(is_plain);
        if !all_plain || !set.is_empty() {
            let others = set.iter().chain(&shown).map(|(n, s)| (n, *s));
            check_unique(field_names.chain(others), "name", &owner)?;
        }
        for m in methods.iter().filter(|m| m.name.starts_with(PUT)) {
            let name = crate::members::original_names(&m.name);
            if !methods.iter().any(|g| g.name == format!("{}{}", GET, name)) {
                return Err(Diagnostic::new(format!("`{}` has a setter, but no `@property`", name), m.name_span));
            }
        }
        let defaults = fields.iter_mut().filter_map(|f| f.default.as_mut());
        let params = methods.iter_mut().flat_map(|m| &mut m.params).filter_map(|p| p.default.as_mut());
        defaults.chain(params).for_each(|d| rename_vars_in(d, &variables));
        Ok(TopItem::Class(ClassDef {
            id: self.fresh_id(),
            name,
            type_params,
            base,
            more_bases,
            exc_base: None,
            is_dataclass: false,
            is_frozen: false,
            fields,
            methods,
            span: cls_tok.span.merge(end_span),
        }))
    }

    fn parse_enum_body(
        &mut self,
        cls_span: Span,
        name: String,
        name_span: Span,
        type_params: Vec<TypeParam>,
    ) -> Result<EnumDef, Diagnostic> {
        self.expect(&TokenKind::Colon, "`:`")?;
        let one_line = self.start_body("indented enum body")?;

        let mut variants = Vec::new();
        let mut methods = Vec::new();
        let mut end_span = name_span;

        while !self.at_body_end(one_line) {
            match self.peek_kind() {
                TokenKind::Pass | TokenKind::Ellipsis => {
                    end_span = self.advance().span;
                    self.expect_stmt_end()?;
                }
                TokenKind::Str(_) => {
                    end_span = self.advance().span;
                    while matches!(self.peek_kind(), TokenKind::Str(_)) {
                        self.advance();
                    }
                    self.expect_stmt_end()?;
                }
                TokenKind::Def | TokenKind::Async if !one_line => {
                    let m = self.parse_def()?;
                    if m.name == "__init__" {
                        return Err(Diagnostic::new(
                            "enums cannot define `__init__`",
                            m.name_span,
                        ));
                    }
                    end_span = m.span;
                    methods.push(m);
                }
                TokenKind::Ident(_) => {
                    if !methods.is_empty() {
                        return Err(Diagnostic::new(
                            "enum variants must be declared before methods",
                            self.peek().span,
                        ));
                    }
                    let (vname, vspan) = self.expect_ident("enum variant name")?;
                    let mut v_end = vspan;
                    let mut value = None;
                    let mut fields = Vec::new();
                    if matches!(self.peek_kind(), TokenKind::Eq) {
                        // Python-style unit variant tag (`Red = 1`).
                        self.advance();
                        let val = self.parse_expr_or_tuple()?;
                        v_end = val.span;
                        value = Some(val);
                    } else if matches!(self.peek_kind(), TokenKind::LParen) {
                        self.advance();
                        let mut pos_idx = 0usize;
                        while !matches!(self.peek_kind(), TokenKind::RParen) {
                            let is_named = matches!(self.peek_kind(), TokenKind::Ident(_))
                                && matches!(self.peek_at(1), Some(TokenKind::Colon));
                            if is_named {
                                let (fn_name, fn_span) = self.expect_ident("variant field name")?;
                                self.expect(&TokenKind::Colon, "`:`")?;
                                let ann = self.parse_type_ann()?;
                                let sp = fn_span.merge(ann.span);
                                fields.push((fn_name, ann, sp));
                            } else {
                                let ann = self.parse_type_ann()?;
                                let sp = ann.span;
                                fields.push((format!("_{}", pos_idx), ann, sp));
                                pos_idx += 1;
                            }
                            if matches!(self.peek_kind(), TokenKind::Comma) {
                                self.advance();
                            } else {
                                break;
                            }
                        }
                        v_end = self.expect(&TokenKind::RParen, "`)`")?.span;
                    }
                    self.expect_stmt_end()?;
                    end_span = v_end;
                    variants.push(EnumVariantDef {
                        name: vname,
                        value,
                        name_span: vspan,
                        fields,
                        span: vspan.merge(v_end),
                    });
                }
                _ => {
                    return Err(Diagnostic::new(
                        "expected enum variant or method definition in enum body",
                        self.peek().span,
                    ));
                }
            }
            if !one_line {
                self.skip_newlines();
            }
        }
        if !one_line {
            self.expect(&TokenKind::Dedent, "dedent")?;
        }
        let owner = format!("enum `{}`", name);
        check_unique(methods.iter().map(|m| (&m.name, m.name_span)), "method", &owner)?;
        for v in &variants {
            let owner = format!("`{}.{}`", name, v.name);
            check_unique(v.fields.iter().map(|(n, _, span)| (n, *span)), "field", &owner)?;
        }
        Ok(EnumDef {
            id: self.fresh_id(),
            name,
            name_span,
            type_params,
            variants,
            methods,
            span: cls_span.merge(end_span),
        })
    }

    fn parse_type_ann(&mut self) -> Result<TypeAnn, Diagnostic> {
        self.nested(Self::parse_type_ann_inner)
    }

    fn parse_type_ann_inner(&mut self) -> Result<TypeAnn, Diagnostic> {
        let first = self.parse_single_type_ann()?;
        if matches!(self.peek_kind(), TokenKind::Pipe) {
            let mut members = vec![first];
            while matches!(self.peek_kind(), TokenKind::Pipe) {
                self.advance();
                members.push(self.parse_single_type_ann()?);
            }
            let span = members
                .first()
                .unwrap()
                .span
                .merge(members.last().unwrap().span);
            Ok(TypeAnn {
                kind: TypeAnnKind::Union(members),
                span,
            })
        } else {
            Ok(first)
        }
    }

    fn parse_single_type_ann(&mut self) -> Result<TypeAnn, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::LBracket => {
                self.advance();
                let mut items = Vec::new();
                while !matches!(self.peek_kind(), TokenKind::RBracket) {
                    items.push(self.parse_type_ann()?);
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                    } else {
                        break;
                    }
                }
                let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                Ok(TypeAnn {
                    kind: TypeAnnKind::ParamList(items),
                    span: tok.span.merge(rb.span),
                })
            }
            TokenKind::None => {
                self.advance();
                Ok(TypeAnn {
                    kind: TypeAnnKind::None,
                    span: tok.span,
                })
            }
            TokenKind::Ident(first_name) => {
                self.advance();
                let mut name = first_name;
                let mut span = tok.span;
                while matches!(self.peek_kind(), TokenKind::Dot) {
                    self.advance();
                    let (seg, sspan) = self.expect_ident("type name")?;
                    name.push('.');
                    name.push_str(&seg);
                    span = span.merge(sspan);
                }
                // `typing` has other names for the types of `collections`.
                let collection = name.strip_prefix("typing.").and_then(|n| {
                    Some(match n {
                        "Counter" | "OrderedDict" => n,
                        "Deque" => "deque",
                        "DefaultDict" => "defaultdict",
                        _ => return None,
                    })
                });
                if let Some(real) = collection {
                    name = format!("collections.{}", real);
                    self.inner_imports.push(ImportStmt::Import { module: "collections".to_string(), alias: None, span });
                }
                if matches!(self.peek_kind(), TokenKind::LBracket) {
                    self.advance();
                    let mut args = Vec::new();
                    while !matches!(self.peek_kind(), TokenKind::RBracket) {
                        // `tuple[int, ...]`
                        if matches!(self.peek_kind(), TokenKind::Ellipsis) && args.len() == 1 && matches!(name.as_str(), "tuple" | "Tuple") {
                            let dots = self.advance();
                            args.push(TypeAnn { kind: TypeAnnKind::Named(ANY_LENGTH.to_string()), span: dots.span });
                            break;
                        }
                        args.push(self.parse_type_ann()?);
                        if matches!(self.peek_kind(), TokenKind::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                    Ok(TypeAnn {
                        kind: TypeAnnKind::Generic(name, args),
                        span: span.merge(rb.span),
                    })
                } else if let Some(ann) = self.type_aliases.get(&name) {
                    Ok(TypeAnn { kind: ann.kind.clone(), span })
                } else {
                    Ok(TypeAnn {
                        kind: TypeAnnKind::Named(name),
                        span,
                    })
                }
            }
            // `other: "Point"`, as Python needs inside `class Point` itself.
            TokenKind::Str(text) => {
                self.advance();
                let bad = || Diagnostic::new("expected type annotation", tok.span);
                let mut tokens = crate::lexer::lex(&text).map_err(|_| bad())?;
                for t in &mut tokens {
                    t.span = tok.span;
                }
                let mut inner = Parser::new(tokens, self.next_id, self.file);
                inner.depth = self.depth;
                inner.type_aliases = self.type_aliases.clone();
                let ann = inner.parse_type_ann().map_err(|_| bad())?;
                self.inner_imports.append(&mut inner.inner_imports);
                if !matches!(inner.peek_kind(), TokenKind::Newline | TokenKind::Eof) {
                    return Err(bad());
                }
                Ok(ann)
            }
            _ => Err(Diagnostic::new("expected type annotation", tok.span)),
        }
    }

    fn parse_suite(&mut self) -> Result<Vec<Stmt>, Diagnostic> {
        if matches!(self.peek_kind(), TokenKind::Newline) {
            self.advance();
            let indent = self.expect(&TokenKind::Indent, "indented block")?;
            if self.block_depth >= MAX_BLOCKS {
                return Err(Diagnostic::new("too many levels of indentation", indent.span));
            }
            self.block_depth += 1;
            let mut stmts = Vec::new();
            self.skip_newlines();
            while !matches!(self.peek_kind(), TokenKind::Dedent | TokenKind::Eof) {
                stmts.push(self.parse_stmt()?);
                stmts.append(&mut self.more_stmts);
                self.skip_newlines();
            }
            self.block_depth -= 1;
            self.expect(&TokenKind::Dedent, "dedent")?;
            Ok(stmts)
        } else {
            // Everything up to the end of the line: `if ok: a(); b()`.
            let mut stmts = Vec::new();
            loop {
                stmts.push(self.hoisted(Self::parse_simple_stmt)?);
                self.no_star()?;
                stmts.append(&mut self.more_stmts);
                let after_semicolon = matches!(self.tokens[self.pos - 1].kind, TokenKind::Semicolon);
                if !after_semicolon {
                    break;
                }
                if matches!(self.peek_kind(), TokenKind::Newline) {
                    self.advance();
                    break;
                }
            }
            Ok(stmts)
        }
    }

    fn expect_stmt_end(&mut self) -> Result<(), Diagnostic> {
        match self.peek_kind() {
            TokenKind::Newline | TokenKind::Semicolon => {
                self.advance();
                Ok(())
            }
            TokenKind::Dedent | TokenKind::Eof => Ok(()),
            _ => Err(Diagnostic::new(
                "expected end of line",
                self.peek().span,
            )),
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        if matches!(self.peek_kind(), TokenKind::Indent) {
            return Err(Diagnostic::new("unexpected indent", self.peek().span));
        }
        let stmt = self.hoisted(Self::parse_any_stmt)?;
        self.no_star()?;
        if let Some((_, span)) = self.loose_generators.first() {
            return Err(Diagnostic::new("a generator isn't supported here", *span)
                .with_help("make it a list: put `[` and `]` around it"));
        }
        Ok(stmt)
    }

    fn parse_any_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        if self.is_match_stmt_start() {
            return self.parse_match_stmt();
        }
        match self.peek_kind() {
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Try => self.parse_try(),
            TokenKind::With => self.parse_with(),
            TokenKind::Def | TokenKind::Async => {
                let f = self.parse_def()?;
                Ok(self.add_inner(f))
            }
            TokenKind::At => {
                let decorators = self.parse_decorators()?;
                if matches!(self.peek_kind(), TokenKind::Class) {
                    let pass = self.parse_inner_class()?;
                    if let Some(InnerClass { item: TopItem::Class(c), .. }) = self.inner_classes.last_mut() {
                        let mut c = c.clone();
                        self.decorate_class(&mut c, decorators)?;
                        if let Some(last) = self.inner_classes.last_mut() {
                            last.item = TopItem::Class(c);
                        }
                    }
                    return Ok(pass);
                }
                let f = self.parse_def()?;
                let all = crate::decorators::function(f, decorators, &mut self.next_id)?;
                self.needs_functools |= all.needs_functools;
                let mut stmts = all.before;
                for f in all.functions {
                    let pass = self.add_inner(f);
                    stmts.push(pass);
                }
                stmts.extend(all.after);
                let first = stmts.remove(0);
                self.more_stmts = stmts;
                Ok(first)
            }
            TokenKind::Class => self.parse_inner_class(),
            _ => self.parse_simple_stmt(),
        }
    }

    /// An `import` inside of a function or another block, which counts for the whole file.
    fn parse_inner_import(&mut self) -> Result<Stmt, Diagnostic> {
        let mut import = self.parse_import()?;
        let (ImportStmt::Import { span, .. } | ImportStmt::FromImport { span, .. }) = &import;
        let span = *span;
        if !is_known_import(&mut import) {
            self.inner_imports.push(import);
        }
        Ok(Stmt { id: self.fresh_id(), kind: StmtKind::Pass, span })
    }

    /// Takes a function out of a block, which gets a `pass` for it.
    fn add_inner(&mut self, f: FnDef) -> Stmt {
        let (id, span) = (self.fresh_id(), f.span);
        match self.fn_depth {
            // In an `if` or a loop outside of functions, it can only use global variables.
            0 => self.moved_out.push(f),
            _ => self.inner.push((id, f)),
        }
        Stmt { id, kind: StmtKind::Pass, span }
    }

    fn parse_with(&mut self) -> Result<Stmt, Diagnostic> {
        let with_tok = self.expect(&TokenKind::With, "`with`")?;
        let mut items: Vec<WithItem> = Vec::new();
        loop {
            let ctx_expr = self.parse_expr()?;
            let var = if matches!(self.peek_kind(), TokenKind::As) {
                self.advance();
                let (vname, vspan) = self.expect_ident("variable name")?;
                Some((vname, self.fresh_id(), vspan))
            } else {
                None
            };
            items.push((ctx_expr, var));
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(&TokenKind::Colon, "`:`")?;
        let mut body = self.parse_suite()?;
        let end_span = body.last().map(|s| s.span).unwrap_or(with_tok.span);
        // Desugar multi-item `with a as x, b as y:` right-to-left into nested With nodes.
        while let Some((ctx_expr, var)) = items.pop() {
            let sp = with_tok.span.merge(end_span);
            body = vec![Stmt {
                id: self.fresh_id(),
                kind: StmtKind::With {
                    ctx_expr,
                    var,
                    body,
                },
                span: sp,
            }];
        }
        Ok(body.pop().unwrap())
    }

    fn is_match_stmt_start(&self) -> bool {
        let TokenKind::Ident(s) = self.peek_kind() else {
            return false;
        };
        if s != "match" {
            return false;
        }
        if matches!(
            self.peek_at(1),
            None | Some(
                TokenKind::Colon
                    | TokenKind::Eq
                    | TokenKind::PlusEq
                    | TokenKind::MinusEq
                    | TokenKind::StarEq
                    | TokenKind::SlashEq
                    | TokenKind::SlashSlashEq
                    | TokenKind::PercentEq
                    | TokenKind::StarStarEq
                    | TokenKind::PipeEq
                    | TokenKind::AmpEq
                    | TokenKind::CaretEq
                    | TokenKind::ShlEq
                    | TokenKind::ShrEq
                    | TokenKind::Newline
                    | TokenKind::Semicolon
                    | TokenKind::Eof
            )
        ) {
            return false;
        }
        let mut depth = 0usize;
        let mut i = self.pos + 1;
        while let Some(tok) = self.tokens.get(i) {
            match tok.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                    depth = depth.saturating_sub(1);
                }
                TokenKind::Colon if depth == 0 => return true,
                TokenKind::Newline | TokenKind::Semicolon | TokenKind::Eof | TokenKind::Eq
                    if depth == 0 =>
                {
                    return false;
                }
                _ => {}
            }
            i += 1;
        }
        false
    }

    fn parse_match_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let match_tok = self.advance(); // soft keyword `match`
        let subject = self.parse_expr_or_tuple()?;
        self.expect(&TokenKind::Colon, "`:`")?;
        self.expect(&TokenKind::Newline, "newline after `:`")?;
        self.expect(&TokenKind::Indent, "indented `match` body")?;
        self.skip_newlines();

        let mut arms = Vec::new();
        let mut end_span = subject.span;
        while !matches!(self.peek_kind(), TokenKind::Dedent | TokenKind::Eof) {
            let is_case = matches!(self.peek_kind(), TokenKind::Ident(s) if s == "case");
            if !is_case {
                return Err(Diagnostic::new(
                    "expected `case` arm in `match` statement",
                    self.peek().span,
                ));
            }
            let case_tok = self.advance();
            let pattern = self.parse_pattern()?;
            let guard = if matches!(self.peek_kind(), TokenKind::If) {
                self.advance();
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(&TokenKind::Colon, "`:`")?;
            let body = self.parse_suite()?;
            let arm_end = body.last().map(|s| s.span).unwrap_or(pattern.span);
            end_span = arm_end;
            arms.push(MatchArm {
                pattern,
                guard,
                body,
                span: case_tok.span.merge(arm_end),
            });
            self.skip_newlines();
        }
        self.expect(&TokenKind::Dedent, "dedent")?;
        if arms.is_empty() {
            return Err(Diagnostic::new(
                "`match` statement needs at least one `case` arm",
                match_tok.span,
            ));
        }
        Ok(Stmt {
            id: self.fresh_id(),
            kind: StmtKind::Match { subject, arms },
            span: match_tok.span.merge(end_span),
        })
    }

    fn parse_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        self.nested(Self::parse_pattern_inner)
    }

    fn parse_pattern_inner(&mut self) -> Result<Pattern, Diagnostic> {
        let first = self.parse_closed_pattern()?;
        if matches!(self.peek_kind(), TokenKind::Pipe) {
            let mut alts = vec![first];
            while matches!(self.peek_kind(), TokenKind::Pipe) {
                self.advance();
                alts.push(self.parse_closed_pattern()?);
            }
            let sp = alts.first().unwrap().span.merge(alts.last().unwrap().span);
            Ok(Pattern {
                id: self.fresh_id(),
                kind: PatternKind::Or(alts),
                span: sp,
            })
        } else {
            Ok(first)
        }
    }

    fn parse_pattern_args(&mut self) -> Result<(Vec<PatternArg>, Span), Diagnostic> {
        self.expect(&TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        while !matches!(self.peek_kind(), TokenKind::RParen) {
            let is_kw = matches!(self.peek_kind(), TokenKind::Ident(_))
                && matches!(self.peek_at(1), Some(TokenKind::Eq));
            if is_kw {
                let (kw, _) = self.expect_ident("field name")?;
                self.expect(&TokenKind::Eq, "`=`")?;
                let p = self.parse_pattern()?;
                args.push((Some(kw), p));
            } else {
                let p = self.parse_pattern()?;
                args.push((None, p));
            }
            if matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        let rp = self.expect(&TokenKind::RParen, "`)`")?;
        Ok((args, rp.span))
    }

    fn parse_closed_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::None => {
                self.advance();
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::None,
                    span: tok.span,
                })
            }
            TokenKind::True => {
                self.advance();
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.advance();
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::Int(v) => {
                self.advance();
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::MinInt => Err(int_too_large(tok.span)),
            TokenKind::Float(v) => {
                self.advance();
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::Str(mut s) => {
                self.advance();
                let mut span = tok.span;
                while let TokenKind::Str(more) = self.peek_kind() {
                    s.push_str(more);
                    span = span.merge(self.advance().span);
                }
                Ok(Pattern {
                    id: self.fresh_id(),
                    kind: PatternKind::Str(s),
                    span,
                })
            }
            TokenKind::Bytes(_) => {
                let (data, span) = self.parse_bytes()?;
                Ok(Pattern { id: self.fresh_id(), kind: PatternKind::Bytes(data), span })
            }
            TokenKind::Minus => {
                self.advance();
                let nt = self.advance();
                match nt.kind {
                    TokenKind::Int(v) => Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Int(v.wrapping_neg()),
                        span: tok.span.merge(nt.span),
                    }),
                    TokenKind::MinInt => Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Int(i64::MIN),
                        span: tok.span.merge(nt.span),
                    }),
                    TokenKind::Float(v) => Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Float(-v),
                        span: tok.span.merge(nt.span),
                    }),
                    _ => Err(Diagnostic::new(
                        "expected numeric literal after `-` in pattern",
                        nt.span,
                    )),
                }
            }
            TokenKind::LParen => {
                self.advance();
                if matches!(self.peek_kind(), TokenKind::RParen) {
                    let rp = self.advance();
                    return Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Tuple(Vec::new()),
                        span: tok.span.merge(rp.span),
                    });
                }
                let first = self.parse_pattern()?;
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    let mut elts = vec![first];
                    while matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        if matches!(self.peek_kind(), TokenKind::RParen) {
                            break;
                        }
                        elts.push(self.parse_pattern()?);
                    }
                    let rp = self.expect(&TokenKind::RParen, "`)`")?;
                    Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Tuple(elts),
                        span: tok.span.merge(rp.span),
                    })
                } else {
                    let rp = self.expect(&TokenKind::RParen, "`)`")?;
                    Ok(Pattern {
                        id: first.id,
                        kind: first.kind,
                        span: tok.span.merge(rp.span),
                    })
                }
            }
            TokenKind::Ident(first) => {
                self.advance();
                if first == "_"
                    && !matches!(self.peek_kind(), TokenKind::Dot | TokenKind::LParen)
                {
                    return Ok(Pattern {
                        id: self.fresh_id(),
                        kind: PatternKind::Wildcard,
                        span: tok.span,
                    });
                }
                let mut segs = vec![first];
                let mut end = tok.span;
                while matches!(self.peek_kind(), TokenKind::Dot) {
                    self.advance();
                    let (seg, sspan) = self.expect_ident("pattern name")?;
                    segs.push(seg);
                    end = sspan;
                }
                if segs.len() == 1 {
                    let name = segs.pop().unwrap();
                    if matches!(self.peek_kind(), TokenKind::LParen) {
                        let (args, rp_span) = self.parse_pattern_args()?;
                        Ok(Pattern {
                            id: self.fresh_id(),
                            kind: PatternKind::Class {
                                class_name: name,
                                args,
                            },
                            span: tok.span.merge(rp_span),
                        })
                    } else {
                        Ok(Pattern {
                            id: self.fresh_id(),
                            kind: PatternKind::Bind(name),
                            span: end,
                        })
                    }
                } else {
                    let variant = segs.pop().unwrap();
                    let enum_path = segs.join(".");
                    if matches!(self.peek_kind(), TokenKind::LParen) {
                        let (args, rp_span) = self.parse_pattern_args()?;
                        Ok(Pattern {
                            id: self.fresh_id(),
                            kind: PatternKind::Variant {
                                enum_path,
                                variant,
                                args,
                                is_paren: true,
                            },
                            span: tok.span.merge(rp_span),
                        })
                    } else {
                        Ok(Pattern {
                            id: self.fresh_id(),
                            kind: PatternKind::Variant {
                                enum_path,
                                variant,
                                args: Vec::new(),
                                is_paren: false,
                            },
                            span: tok.span.merge(end),
                        })
                    }
                }
            }
            _ => Err(Diagnostic::new("expected pattern in `case` arm", tok.span)),
        }
    }

    fn parse_if(&mut self) -> Result<Stmt, Diagnostic> {
        let if_tok = self.expect(&TokenKind::If, "`if`")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let mut end_span = cond.span;
        let levels = self.levels(cond)?;
        let body = self.parse_suite()?;
        end_span = body.last().map_or(end_span, |s| s.span);
        let mut branches = vec![(levels, body)];

        self.skip_newlines();
        while matches!(self.peek_kind(), TokenKind::Elif) {
            self.advance();
            let c = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "`:`")?;
            end_span = c.span;
            let levels = self.levels(c)?;
            let b = self.parse_suite()?;
            end_span = b.last().map_or(end_span, |s| s.span);
            branches.push((levels, b));
            self.skip_newlines();
        }
        let else_body = if matches!(self.peek_kind(), TokenKind::Else) {
            self.advance();
            self.expect(&TokenKind::Colon, "`:`")?;
            let b = self.parse_suite()?;
            end_span = b.last().map(|s| s.span).unwrap_or(end_span);
            Some(b)
        } else {
            None
        };
        let span = if_tok.span.merge(end_span);
        let mut stmts = self.build_if(branches.into_iter(), else_body, span)?;
        let first = stmts.remove(0);
        self.more_stmts = stmts;
        Ok(first)
    }

    fn parse_while(&mut self) -> Result<Stmt, Diagnostic> {
        let w_tok = self.expect(&TokenKind::While, "`while`")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let cond_span = cond.span;
        let mut levels = self.levels(cond)?;
        let body = self.parse_suite()?;
        let end_span = body.last().map(|s| s.span).unwrap_or(cond_span);
        let span = w_tok.span.merge(end_span);
        self.finish_loop(span, body, |this, body| {
            if matches!(&levels[..], [(before, _)] if before.is_empty()) {
                return Ok(StmtKind::While { cond: levels.remove(0).1, body });
            }
            let stop = Stmt { id: this.fresh_id(), kind: StmtKind::Break, span: cond_span };
            let body = this.nested_if(levels, body, Some(vec![stop]), span)?;
            let cond = Expr { id: this.fresh_id(), kind: ExprKind::Bool(true), span: cond_span };
            Ok(StmtKind::While { cond, body })
        })
    }

    /// Parses what a `for` assigns to: `x`, `i, x`, `i, (a, b)` or `first, *rest`.
    fn parse_target(&mut self) -> Result<Target, Diagnostic> {
        let first = self.parse_target_item()?;
        if !matches!(self.peek_kind(), TokenKind::Comma) {
            return match first {
                Target::Star(_, span) => Err(star_needs_list(span)),
                first => Ok(first),
            };
        }
        let mut span = first.span();
        let mut items = vec![first];
        while matches!(self.peek_kind(), TokenKind::Comma) {
            self.advance();
            if matches!(self.peek_kind(), TokenKind::In | TokenKind::RParen) {
                break;
            }
            let item = self.parse_target_item()?;
            span = span.merge(item.span());
            items.push(item);
        }
        Ok(Target::Tuple(items, span))
    }

    fn parse_target_item(&mut self) -> Result<Target, Diagnostic> {
        match self.peek_kind() {
            TokenKind::LParen => {
                self.advance();
                let target = self.nested(Self::parse_target)?;
                self.expect(&TokenKind::RParen, "`)`")?;
                Ok(target)
            }
            TokenKind::Star => {
                let star = self.advance();
                let (name, span) = self.expect_ident("loop variable")?;
                Ok(Target::Star(name, star.span.merge(span)))
            }
            _ => {
                let (name, span) = self.expect_ident("loop variable")?;
                Ok(Target::Name(name, self.fresh_id(), span))
            }
        }
    }

    /// A `for` can only assign to names. Every other part gets a hidden variable, which is
    /// returned with the part to assign it to.
    fn plain_target(&mut self, target: Target) -> (ForTarget, Vec<(Expr, Target)>) {
        let mut parts = Vec::new();
        let mut plain = |this: &mut Self, target: Target| match target {
            Target::Name(name, id, span) => (name, id, span),
            target => {
                let span = target.span();
                let hidden = this.hidden_var(span);
                let ExprKind::Name(name) = hidden.kind.clone() else {
                    unreachable!("a hidden variable is a name");
                };
                parts.push((hidden, target));
                (name, this.fresh_id(), span)
            }
        };
        let target = match target {
            Target::Tuple(items, _) if !items.iter().any(|t| matches!(t, Target::Star(..))) => {
                ForTarget::Tuple(items.into_iter().map(|t| plain(self, t)).collect())
            }
            target => {
                let (name, id, span) = plain(self, target);
                ForTarget::Name(name, id, span)
            }
        };
        (target, parts)
    }

    /// `target` as the left side of an assignment.
    fn target_expr(&mut self, target: Target) -> Expr {
        let span = target.span();
        let kind = match target {
            Target::Name(name, _, _) => ExprKind::Name(name),
            Target::Star(name, _) => {
                let id = self.fresh_id();
                self.starred.push((id, span));
                return Expr { id, kind: ExprKind::Name(name), span };
            }
            Target::Tuple(items, _) => {
                ExprKind::Tuple(items.into_iter().map(|t| self.target_expr(t)).collect())
            }
        };
        Expr { id: self.fresh_id(), kind, span }
    }

    fn parse_for(&mut self) -> Result<Stmt, Diagnostic> {
        let f_tok = self.expect(&TokenKind::For, "`for`")?;
        let target = self.parse_target()?;
        self.expect(&TokenKind::In, "`in`")?;
        let iter = self.parse_expr()?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let (target, parts) = self.plain_target(target);
        let mut unpacked = Vec::new();
        for (hidden, part) in parts {
            let part = self.target_expr(part);
            unpacked.extend(self.assign(part, hidden)?);
        }
        let mut body = self.parse_suite()?;
        let end_span = body.last().map(|s| s.span).unwrap_or(iter.span);
        body.splice(0..0, unpacked);
        let span = f_tok.span.merge(end_span);
        self.finish_loop(span, body, |_, body| Ok(StmtKind::For { target, iter, body }))
    }

    /// Makes the loop, with the `else` that may follow. That runs unless a `break` ended the loop,
    /// which a hidden variable remembers. Returns the first statement and leaves the others in
    /// `more_stmts`.
    fn finish_loop(
        &mut self,
        span: Span,
        mut body: Vec<Stmt>,
        make: impl FnOnce(&mut Self, Vec<Stmt>) -> Result<StmtKind, Diagnostic>,
    ) -> Result<Stmt, Diagnostic> {
        // Blank lines end in front of the `else`.
        let mut at = self.pos;
        while matches!(self.tokens.get(at).map(|t| &t.kind), Some(TokenKind::Newline)) {
            at += 1;
        }
        if !matches!(self.tokens.get(at).map(|t| &t.kind), Some(TokenKind::Else)) {
            let kind = make(self, body)?;
            return Ok(Stmt { id: self.fresh_id(), kind, span });
        }
        self.pos = at;
        let else_span = self.advance().span;
        self.expect(&TokenKind::Colon, "`:`")?;
        let else_body = self.parse_suite()?;
        let mut hidden = self.hidden_var(else_span);
        hidden.kind = ExprKind::Name(format!("{}{}", ELSE_NAME, self.fresh_id().0));
        let has_break = self.note_breaks(&mut body, &hidden);
        let kind = make(self, body)?;
        let looping = Stmt { id: self.fresh_id(), kind, span };
        if !has_break {
            self.more_stmts = else_body;
            return Ok(looping);
        }
        let start = self.set_flag(&hidden, true);
        let after = Stmt {
            id: self.fresh_id(),
            kind: StmtKind::If { branches: vec![(self.again(&hidden), else_body)], else_body: None },
            span: else_span,
        };
        self.more_stmts = vec![looping, after];
        Ok(start)
    }

    /// Sets `flag` to False before each `break` of the loop with the body `stmts`.
    fn note_breaks(&mut self, stmts: &mut Vec<Stmt>, flag: &Expr) -> bool {
        let mut found = false;
        let mut i = 0;
        while i < stmts.len() {
            match &mut stmts[i].kind {
                StmtKind::Break => {
                    found = true;
                    let stop = self.set_flag(flag, false);
                    stmts.insert(i, stop);
                    i += 1;
                }
                // Those have their own `break`.
                StmtKind::While { .. } | StmtKind::For { .. } => {}
                kind => {
                    for block in blocks_mut(kind) {
                        found |= self.note_breaks(block, flag);
                    }
                }
            }
            i += 1;
        }
        found
    }

    fn set_flag(&mut self, flag: &Expr, value: bool) -> Stmt {
        let value = Expr { id: self.fresh_id(), kind: ExprKind::Bool(value), span: flag.span };
        let target = self.again(flag);
        self.plain_assign(target, value)
    }

    /// A new variable that the program can't name.
    fn hidden_var(&mut self, span: Span) -> Expr {
        let name = format!("{}{}", CHAIN_NAME, self.fresh_id().0);
        Expr { id: self.fresh_id(), kind: ExprKind::Name(name), span }
    }

    /// Another read of the variable `var`.
    fn again(&mut self, var: &Expr) -> Expr {
        Expr { id: self.fresh_id(), ..var.clone() }
    }

    fn plain_assign(&mut self, target: Expr, value: Expr) -> Stmt {
        let span = target.span.merge(value.span);
        Stmt { id: self.fresh_id(), kind: StmtKind::Assign { target, ann: None, value }, span }
    }

    /// `target = value`, where the target may be a tuple with a `*rest` in it.
    fn assign(&mut self, target: Expr, value: Expr) -> Result<Vec<Stmt>, Diagnostic> {
        let starred = std::mem::take(&mut self.starred);
        let mut stmts = Vec::new();
        self.assign_parts(target, value, &starred, &mut stmts)?;
        Ok(stmts)
    }

    fn assign_parts(
        &mut self,
        target: Expr,
        value: Expr,
        starred: &[(NodeId, Span)],
        out: &mut Vec<Stmt>,
    ) -> Result<(), Diagnostic> {
        let star = |e: &Expr| starred.iter().find(|(id, _)| *id == e.id).map(|(_, span)| *span);
        let has_star = |e: &Expr| {
            let mut found = false;
            e.walk(&mut |e| found |= star(e).is_some());
            found
        };
        if !has_star(&target) {
            if matches!(target.kind, ExprKind::Slice { .. }) {
                out.push(self.set_slice(target, value)?);
                return Ok(());
            }
            let has_slice = matches!(&target.kind, ExprKind::Tuple(items)
                if items.iter().any(|e| matches!(e.kind, ExprKind::Slice { .. })));
            if !has_slice {
                if let (ExprKind::Tuple(targets), ExprKind::Tuple(values)) = (&target.kind, &value.kind) {
                    if changes_its_values(targets, values) {
                        let (targets, values) = (targets.clone(), values.clone());
                        return self.assign_in_order(targets, values, out);
                    }
                }
                out.push(self.plain_assign(target, value));
                return Ok(());
            }
        }
        let ExprKind::Tuple(items) = target.kind else {
            return Err(star_needs_list(star(&target).unwrap_or(target.span)));
        };
        let stars: Vec<usize> = (0..items.len()).filter(|i| star(&items[*i]).is_some()).collect();
        if let [_, second, ..] = stars[..] {
            let message = "only one `*name` can be used in an assignment, next to the other names";
            return Err(Diagnostic::new(message, star(&items[second]).unwrap_or(value.span)));
        }
        let values = match stars.first() {
            Some(at) => {
                let list = self.hidden_var(value.span);
                let unpacked = self.at_least(value, items.len() - 1);
                let target = self.again(&list);
                out.push(self.plain_assign(target, unpacked));
                self.star_parts(&list, *at, items.len())
            }
            None => {
                let parts: Vec<Expr> = items.iter().map(|e| self.hidden_var(e.span)).collect();
                let copies = parts.iter().map(|p| self.again(p)).collect();
                let kind = ExprKind::Tuple(copies);
                let target = Expr { id: self.fresh_id(), kind, span: target.span };
                out.push(self.plain_assign(target, value));
                parts
            }
        };
        for (item, value) in items.into_iter().zip(values) {
            if star(&item).is_some() {
                out.push(self.plain_assign(item, value));
            } else {
                self.assign_parts(item, value, starred, out)?;
            }
        }
        Ok(())
    }

    /// `cur.next, prev, cur = prev, cur, cur.next`: here `prev` has to get the changed `cur`. So
    /// the fields and items are set first, and then the variables.
    fn assign_in_order(&mut self, targets: Vec<Expr>, values: Vec<Expr>, out: &mut Vec<Stmt>) -> Result<(), Diagnostic> {
        let mut names: Vec<&str> = Vec::new();
        for t in &targets {
            let mut uses_new = false;
            match &t.kind {
                ExprKind::Name(n) => names.push(n),
                _ => t.walk(&mut |e| uses_new |= matches!(&e.kind, ExprKind::Name(n) if names.contains(&n.as_str()))),
            }
            if uses_new {
                return Err(Diagnostic::new("this changes a value that is also assigned here", t.span)
                    .with_help("use one statement for each assignment"));
            }
        }
        let mut kept = Vec::new();
        for value in values {
            let is_plain = matches!(value.kind, ExprKind::Name(_) | ExprKind::None | ExprKind::Int(_) | ExprKind::Str(_) | ExprKind::Bytes(_)
                | ExprKind::Bool(_) | ExprKind::Float(_));
            kept.push(if is_plain {
                value
            } else {
                let temp = self.hidden_var(value.span);
                let read = self.again(&temp);
                out.push(self.plain_assign(temp, value));
                read
            });
        }
        let (names, places): (Vec<_>, Vec<_>) =
            targets.into_iter().zip(kept).partition(|(t, _)| matches!(t.kind, ExprKind::Name(_)));
        for (target, value) in places {
            out.push(self.plain_assign(target, value));
        }
        if names.len() < 2 {
            out.extend(names.into_iter().map(|(t, v)| self.plain_assign(t, v)));
            return Ok(());
        }
        let (targets, values): (Vec<Expr>, Vec<Expr>) = names.into_iter().unzip();
        let span = |es: &[Expr]| es[0].span.merge(es[es.len() - 1].span);
        let target = Expr { id: self.fresh_id(), span: span(&targets), kind: ExprKind::Tuple(targets) };
        let value = Expr { id: self.fresh_id(), span: span(&values), kind: ExprKind::Tuple(values) };
        out.push(self.plain_assign(target, value));
        Ok(())
    }

    /// `xs[a:b] = value`
    fn set_slice(&mut self, target: Expr, value: Expr) -> Result<Stmt, Diagnostic> {
        let span = target.span.merge(value.span);
        let ExprKind::Slice { value: list, start, stop, step } = target.kind else {
            unreachable!("only called for slices");
        };
        let mut end = |e: Option<Box<Expr>>, default: i64| match e {
            Some(e) => *e,
            None => Expr { id: self.fresh_id(), kind: ExprKind::Int(default), span: target.span },
        };
        let mut args = match step {
            None => vec![value, end(start, 0), end(stop, i64::MAX)],
            // Which end is the default depends on the step.
            Some(step) => vec![value, end(start, i64::MIN), end(stop, i64::MIN), *step],
        };
        let args: Vec<CallArg> = args.drain(..).map(|value| CallArg { name: None, span: value.span, value }).collect();
        let method = ExprKind::Attr { value: list, name: SET_SLICE.to_string() };
        let callee = Box::new(Expr { id: self.fresh_id(), kind: method, span: target.span });
        let call = Expr { id: self.fresh_id(), kind: ExprKind::Call { callee, args }, span };
        Ok(Stmt { id: self.fresh_id(), kind: StmtKind::Expr(call), span })
    }

    /// The list of what `value` gives, which must be `count` items or more.
    fn at_least(&mut self, value: Expr, count: usize) -> Expr {
        let span = value.span;
        let list = self.list_of(value);
        if count == 0 {
            return list;
        }
        let count = Expr { id: self.fresh_id(), kind: ExprKind::Int(count as i64), span };
        self.hidden_call(AT_LEAST, vec![list, count], span)
    }

    /// `[x for x in value]`
    fn list_of(&mut self, value: Expr) -> Expr {
        let span = value.span;
        let item = self.hidden_var(span);
        let ExprKind::Name(name) = item.kind.clone() else {
            unreachable!("a hidden variable is a name");
        };
        let kind = ExprKind::ListComp {
            elt: Box::new(item),
            target: ForTarget::Name(name, self.fresh_id(), span),
            iter: Box::new(value),
            cond: None,
        };
        Expr { id: self.fresh_id(), kind, span }
    }

    /// The text of `type(x)`, for places that only show it.
    fn shown_type(&mut self, e: Expr) -> Expr {
        let span = e.span;
        match typed_value(e) {
            Ok(value) => self.hidden_call(TYPE_SHOWN, vec![value], span),
            Err(e) => *e,
        }
    }

    fn hidden_call(&mut self, name: &str, args: Vec<Expr>, span: Span) -> Expr {
        let callee = Expr { id: self.fresh_id(), kind: ExprKind::Name(name.to_string()), span };
        let args = args.into_iter().map(|value| CallArg { name: None, value, span }).collect();
        Expr { id: self.fresh_id(), kind: ExprKind::Call { callee: Box::new(callee), args }, span }
    }

    /// The parts of `list` for `count` targets, of which number `at` gets all that is left.
    fn star_parts(&mut self, list: &Expr, at: usize, count: usize) -> Vec<Expr> {
        let span = list.span;
        let int = |this: &mut Self, n: usize| Expr {
            id: this.fresh_id(),
            kind: ExprKind::Int(n as i64),
            span,
        };
        // Counts from the end of the list.
        let from_end = |this: &mut Self, n: usize| Expr {
            id: this.fresh_id(),
            kind: ExprKind::Unary { op: UnaryOp::Neg, expr: Box::new(int(this, n)) },
            span,
        };
        let mut parts = Vec::new();
        for i in 0..count {
            let value = Box::new(self.again(list));
            let kind = if i == at {
                let stop = count - 1 - at;
                ExprKind::Slice {
                    value,
                    start: Some(Box::new(int(self, at))),
                    stop: if stop == 0 { None } else { Some(Box::new(from_end(self, stop))) },
                    step: None,
                }
            } else {
                let index = if i < at { int(self, i) } else { from_end(self, count - i) };
                ExprKind::Index { value, index: Box::new(index) }
            };
            parts.push(Expr { id: self.fresh_id(), kind, span });
        }
        parts
    }

    fn parse_exception_type(&mut self) -> Result<(String, Span), Diagnostic> {
        let (name, span) = self.parse_dotted_name("exception type")?;
        // The one of `numpy.linalg` counts as built in.
        let name = if name.ends_with(".LinAlgError") { "LinAlgError".to_string() } else { name };
        Ok((name, span))
    }

    /// `sys.exit(...)` for `raise SystemExit(...)`, which does the same.
    fn system_exit(&mut self, raised: &Expr) -> Option<Expr> {
        let is_it = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == "SystemExit");
        let args = match &raised.kind {
            ExprKind::Call { callee, args } if is_it(callee) => args.clone(),
            _ if is_it(raised) => Vec::new(),
            _ => return None,
        };
        let span = raised.span;
        self.inner_imports.push(ImportStmt::Import { module: "sys".to_string(), alias: None, span });
        let sys = Expr { id: self.fresh_id(), kind: ExprKind::Name("sys".to_string()), span };
        let exit = ExprKind::Attr { value: Box::new(sys), name: "exit".to_string() };
        let callee = Box::new(Expr { id: self.fresh_id(), kind: exit, span });
        Some(Expr { id: self.fresh_id(), kind: ExprKind::Call { callee, args }, span })
    }

    fn parse_dotted_name(&mut self, what: &str) -> Result<(String, Span), Diagnostic> {
        let (mut name, mut span) = self.expect_ident(what)?;
        while matches!(self.peek_kind(), TokenKind::Dot) {
            self.advance();
            let (seg, sspan) = self.expect_ident(what)?;
            name.push('.');
            name.push_str(&seg);
            span = span.merge(sspan);
        }
        Ok((name, span))
    }

    fn parse_try(&mut self) -> Result<Stmt, Diagnostic> {
        let try_tok = self.expect(&TokenKind::Try, "`try`")?;
        self.expect(&TokenKind::Colon, "`:`")?;
        let body = self.parse_suite()?;
        let mut end_span = body.last().map(|s| s.span).unwrap_or(try_tok.span);
        let mut handlers = Vec::new();
        self.skip_newlines();
        while matches!(self.peek_kind(), TokenKind::Except) {
            let ex_tok = self.advance();
            let mut types = Vec::new();
            let mut name = None;
            if !matches!(self.peek_kind(), TokenKind::Colon) {
                if matches!(self.peek_kind(), TokenKind::LParen) {
                    self.advance();
                    while !matches!(self.peek_kind(), TokenKind::RParen) {
                        types.push(self.parse_exception_type()?);
                        if matches!(self.peek_kind(), TokenKind::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RParen, "`)`")?;
                } else {
                    types.push(self.parse_exception_type()?);
                    // `except A, B:`, from Python 3.14 on.
                    while matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        types.push(self.parse_exception_type()?);
                    }
                    if types.len() > 1 && matches!(self.peek_kind(), TokenKind::As) {
                        return Err(Diagnostic::new("several exceptions with `as` need parentheses", self.peek().span)
                            .with_help("write `except (A, B) as e:`"));
                    }
                }
                if matches!(self.peek_kind(), TokenKind::As) {
                    self.advance();
                    let (n, nspan) = self.expect_ident("exception variable name")?;
                    name = Some((n, self.fresh_id(), nspan));
                }
            }
            self.expect(&TokenKind::Colon, "`:`")?;
            let hbody = self.parse_suite()?;
            let hend = hbody.last().map(|s| s.span).unwrap_or(ex_tok.span);
            end_span = hend;
            handlers.push(ExceptHandler {
                types,
                name,
                body: hbody,
                span: ex_tok.span.merge(hend),
            });
            self.skip_newlines();
        }
        let else_body = if matches!(self.peek_kind(), TokenKind::Else) {
            if handlers.is_empty() {
                return Err(Diagnostic::new(
                    "`try` with `else` needs at least one `except` clause",
                    self.peek().span,
                ));
            }
            self.advance();
            self.expect(&TokenKind::Colon, "`:`")?;
            let eb = self.parse_suite()?;
            end_span = eb.last().map(|s| s.span).unwrap_or(end_span);
            Some(eb)
        } else {
            None
        };
        self.skip_newlines();
        let finally_body = if matches!(self.peek_kind(), TokenKind::Finally) {
            self.advance();
            self.expect(&TokenKind::Colon, "`:`")?;
            let fb = self.parse_suite()?;
            end_span = fb.last().map(|s| s.span).unwrap_or(end_span);
            Some(fb)
        } else {
            None
        };
        if handlers.is_empty() && finally_body.is_none() {
            return Err(Diagnostic::new(
                "`try` statement needs at least one `except` or `finally` clause",
                try_tok.span,
            ));
        }
        Ok(Stmt {
            id: self.fresh_id(),
            kind: StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            },
            span: try_tok.span.merge(end_span),
        })
    }

    fn parse_simple_stmt(&mut self) -> Result<Stmt, Diagnostic> {
        match self.peek_kind() {
            TokenKind::Import | TokenKind::From => self.parse_inner_import(),
            TokenKind::Raise => {
                let tok = self.advance();
                if matches!(
                    self.peek_kind(),
                    TokenKind::Newline | TokenKind::Semicolon | TokenKind::Dedent | TokenKind::Eof
                ) {
                    self.expect_stmt_end()?;
                    return Ok(Stmt {
                        id: self.fresh_id(),
                        kind: StmtKind::Raise(None, None),
                        span: tok.span,
                    });
                }
                let val = self.parse_expr()?;
                let mut span = tok.span.merge(val.span);
                let cause = if matches!(self.peek_kind(), TokenKind::From) {
                    self.advance();
                    let cause = self.parse_expr()?;
                    span = span.merge(cause.span);
                    Some(cause)
                } else {
                    None
                };
                self.expect_stmt_end()?;
                let kind = match self.system_exit(&val) {
                    Some(exit) => StmtKind::Expr(exit),
                    None => StmtKind::Raise(Some(val), cause),
                };
                Ok(Stmt { id: self.fresh_id(), kind, span })
            }
            TokenKind::Assert => {
                let tok = self.advance();
                let cond = self.parse_expr()?;
                let mut end = cond.span;
                let msg = if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                    let m = self.parse_expr()?;
                    end = m.span;
                    Some(m)
                } else {
                    None
                };
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Assert { cond, msg },
                    span: tok.span.merge(end),
                })
            }
            TokenKind::Del => {
                let tok = self.advance();
                let mut targets = Vec::new();
                loop {
                    let t = self.parse_expr()?;
                    targets.push(t);
                    if matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        if matches!(
                            self.peek_kind(),
                            TokenKind::Newline
                                | TokenKind::Semicolon
                                | TokenKind::Dedent
                                | TokenKind::Eof
                        ) {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                self.expect_stmt_end()?;
                let mut stmts = Vec::new();
                for t in targets {
                    let span = tok.span.merge(t.span);
                    if matches!(t.kind, ExprKind::Slice { .. }) {
                        let nothing = Expr { id: self.fresh_id(), kind: ExprKind::List(Vec::new()), span: t.span };
                        stmts.push(self.set_slice(t, nothing)?);
                    } else {
                        stmts.push(Stmt { id: self.fresh_id(), kind: StmtKind::Delete(vec![t]), span });
                    }
                }
                let first = stmts.remove(0);
                self.more_stmts = stmts;
                Ok(first)
            }
            TokenKind::Return => {
                let tok = self.advance();
                if matches!(
                    self.peek_kind(),
                    TokenKind::Newline | TokenKind::Semicolon | TokenKind::Dedent | TokenKind::Eof
                ) {
                    self.expect_stmt_end()?;
                    return Ok(Stmt {
                        id: self.fresh_id(),
                        kind: StmtKind::Return(None),
                        span: tok.span,
                    });
                }
                let val = self.parse_expr_or_tuple()?;
                let span = tok.span.merge(val.span);
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Return(Some(val)),
                    span,
                })
            }
            TokenKind::Yield => self.parse_yield(),
            TokenKind::Break => {
                let tok = self.advance();
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Break,
                    span: tok.span,
                })
            }
            TokenKind::Continue => {
                let tok = self.advance();
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Continue,
                    span: tok.span,
                })
            }
            TokenKind::Global | TokenKind::Nonlocal => {
                let tok = self.advance();
                let mut names = vec![self.expect_ident("variable name")?];
                while matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                    names.push(self.expect_ident("variable name")?);
                }
                self.expect_stmt_end()?;
                let span = names.iter().fold(tok.span, |s, (_, n)| s.merge(*n));
                let kind = match tok.kind {
                    TokenKind::Nonlocal if self.fn_depth < 2 => {
                        let msg = "`nonlocal` only works in a function inside another function";
                        return Err(Diagnostic::new(msg, span));
                    }
                    TokenKind::Nonlocal => StmtKind::Nonlocal(names),
                    _ => StmtKind::Global(names),
                };
                Ok(Stmt { id: self.fresh_id(), kind, span })
            }
            TokenKind::Pass | TokenKind::Ellipsis => {
                let tok = self.advance();
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Pass,
                    span: tok.span,
                })
            }
            _ => {
                let target = self.parse_expr_or_tuple()?;
                if !matches!(self.peek_kind(), TokenKind::Eq) {
                    self.no_star()?;
                }
                // Annotated assignment: `x: T = expr`
                if matches!(self.peek_kind(), TokenKind::Colon) {
                    self.advance();
                    let ann = self.parse_type_ann()?;
                    if let (ExprKind::Name(name), false) = (&target.kind, matches!(self.peek_kind(), TokenKind::Eq)) {
                        self.expect_stmt_end()?;
                        let span = target.span.merge(ann.span);
                        let kind = StmtKind::Declare(name.clone(), ann, target.span);
                        return Ok(Stmt { id: self.fresh_id(), kind, span });
                    }
                    self.expect(&TokenKind::Eq, "`=` after type annotation")?;
                    let value = self.parse_expr_or_tuple()?;
                    let span = target.span.merge(value.span);
                    self.expect_stmt_end()?;
                    return Ok(Stmt {
                        id: self.fresh_id(),
                        kind: StmtKind::Assign {
                            target,
                            ann: Some(ann),
                            value,
                        },
                        span,
                    });
                }
                // Plain assignment: `target = value`
                if matches!(self.peek_kind(), TokenKind::Eq) {
                    self.advance();
                    let mut stars = vec![std::mem::take(&mut self.starred)];
                    let mut targets = vec![target, self.parse_expr_or_tuple()?];
                    while matches!(self.peek_kind(), TokenKind::Eq) {
                        self.advance();
                        stars.push(std::mem::take(&mut self.starred));
                        targets.push(self.parse_expr_or_tuple()?);
                    }
                    self.no_star()?;
                    let value = targets.pop().unwrap();
                    self.expect_stmt_end()?;
                    let targets: Vec<_> = targets.into_iter().zip(stars).collect();
                    return self.assignments(targets, value);
                }
                // Augmented assignment: `target += value`
                let aug_op = match self.peek_kind() {
                    TokenKind::PlusEq => Some(AugOp::Add),
                    TokenKind::MinusEq => Some(AugOp::Sub),
                    TokenKind::StarEq => Some(AugOp::Mul),
                    TokenKind::SlashEq => Some(AugOp::Div),
                    TokenKind::SlashSlashEq => Some(AugOp::FloorDiv),
                    TokenKind::PercentEq => Some(AugOp::Mod),
                    TokenKind::StarStarEq => Some(AugOp::Pow),
                    TokenKind::PipeEq => Some(AugOp::BitOr),
                    TokenKind::CaretEq => Some(AugOp::BitXor),
                    TokenKind::AmpEq => Some(AugOp::BitAnd),
                    TokenKind::ShlEq => Some(AugOp::Shl),
                    TokenKind::ShrEq => Some(AugOp::Shr),
                    _ => None,
                };
                if let Some(op) = aug_op {
                    self.advance();
                    let value = self.parse_expr_or_tuple()?;
                    let span = target.span.merge(value.span);
                    self.expect_stmt_end()?;
                    return Ok(Stmt {
                        id: self.fresh_id(),
                        kind: StmtKind::AugAssign { target, op, value },
                        span,
                    });
                }
                let span = target.span;
                self.expect_stmt_end()?;
                Ok(Stmt {
                    id: self.fresh_id(),
                    kind: StmtKind::Expr(target),
                    span,
                })
            }
        }
    }

    /// `a = b = value`: evaluates `value` once, then assigns it from left to right. Each target
    /// comes with its `*name`s. Returns the first statement and leaves the others in `more_stmts`.
    fn assignments(
        &mut self,
        targets: Vec<(Expr, Vec<(NodeId, Span)>)>,
        value: Expr,
    ) -> Result<Stmt, Diagnostic> {
        let is_literal = matches!(
            value.kind,
            ExprKind::Int(_)
                | ExprKind::Float(_)
                | ExprKind::Str(_)
                | ExprKind::Bytes(_)
                | ExprKind::Bool(_)
                | ExprKind::None
        );
        let mut stmts = Vec::new();
        let mut source = value;
        if targets.len() > 1 && !is_literal {
            let hidden = self.hidden_var(source.span);
            let target = self.again(&hidden);
            stmts.push(self.plain_assign(target, source));
            source = hidden;
        }
        for (target, starred) in targets {
            let value = self.again(&source);
            self.starred = starred;
            stmts.extend(self.assign(target, value)?);
        }
        let first = stmts.remove(0);
        self.more_stmts = stmts;
        Ok(first)
    }

    /// An item of a tuple without parentheses, which may be `*name` in front of a `=`.
    fn parse_tuple_item(&mut self) -> Result<Expr, Diagnostic> {
        if !matches!(self.peek_kind(), TokenKind::Star) {
            return self.parse_expr();
        }
        let star = self.advance();
        let item = self.parse_expr()?;
        self.starred.push((item.id, star.span.merge(item.span)));
        Ok(item)
    }

    /// `[a, *b]` is `[a] + [x for x in b]`.
    fn join_lists(&mut self, items: Vec<Expr>, starred: &[(NodeId, Span)], span: Span) -> Expr {
        let mut lists: Vec<Expr> = Vec::new();
        let mut plain = Vec::new();
        let count = items.len();
        for (i, item) in items.into_iter().enumerate() {
            let is_star = starred.iter().any(|(id, _)| *id == item.id);
            let star = if is_star {
                Some(self.list_of(item))
            } else {
                plain.push(item);
                None
            };
            if !plain.is_empty() && (star.is_some() || i + 1 == count) {
                let kind = ExprKind::List(std::mem::take(&mut plain));
                lists.push(Expr { id: self.fresh_id(), kind, span });
            }
            lists.extend(star);
        }
        let mut lists = lists.into_iter();
        let first = lists.next().unwrap();
        lists.fold(first, |left, right| Expr {
            id: self.fresh_id(),
            kind: ExprKind::Binary { op: BinOp::Add, left: Box::new(left), right: Box::new(right) },
            span,
        })
    }

    /// Is what was just read a part of what a `=` or a `for` sets?
    fn is_before_target_end(&self) -> bool {
        let mut depth = 0;
        for tok in &self.tokens[self.pos..] {
            match tok.kind {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace if depth == 0 => return false,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
                TokenKind::Eq | TokenKind::In if depth == 0 => return true,
                TokenKind::Newline | TokenKind::Eof | TokenKind::Colon if depth == 0 => return false,
                _ => {}
            }
        }
        false
    }

    /// Reports a `*name` that isn't on the left side of a `=`.
    fn no_star(&self) -> Result<(), Diagnostic> {
        match self.starred.last() {
            Some((_, span)) => Err(star_needs_list(*span)),
            None => Ok(()),
        }
    }

    fn parse_expr_or_tuple(&mut self) -> Result<Expr, Diagnostic> {
        let first = self.parse_tuple_item()?;
        if matches!(self.peek_kind(), TokenKind::Comma) {
            let mut elts = vec![first];
            while matches!(self.peek_kind(), TokenKind::Comma) {
                self.advance();
                if matches!(
                    self.peek_kind(),
                    TokenKind::Eq
                        | TokenKind::Colon
                        | TokenKind::Newline
                        | TokenKind::Semicolon
                        | TokenKind::Dedent
                        | TokenKind::Eof
                        | TokenKind::RParen
                        | TokenKind::RBracket
                ) {
                    break;
                }
                elts.push(self.parse_tuple_item()?);
            }
            let span = elts.first().unwrap().span.merge(elts.last().unwrap().span);
            Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Tuple(elts),
                span,
            })
        } else {
            Ok(first)
        }
    }

    fn parse_expr(&mut self) -> Result<Expr, Diagnostic> {
        let e = self.nested(Self::parse_expr_inner)?;
        if self.depth == 0 && is_deeper_than(&e, MAX_EXPR_DEPTH) {
            return Err(Diagnostic::new("this expression is too long", e.span)
                .with_help("split it into smaller parts, stored in variables"));
        }
        Ok(e)
    }

    fn parse_expr_inner(&mut self) -> Result<Expr, Diagnostic> {
        if matches!(self.peek_kind(), TokenKind::Lambda) {
            return self.parse_lambda();
        }
        if let Some(e) = self.parse_walrus()? {
            return Ok(e);
        }
        let then = self.parse_or()?;
        if !matches!(self.peek_kind(), TokenKind::If) {
            return Ok(then);
        }
        self.advance();
        let cond = self.parse_or()?;
        self.expect(&TokenKind::Else, "`else` (as in `a if ok else b`)")?;
        let other = self.parse_expr()?;
        let span = then.span.merge(other.span);
        Ok(Expr {
            id: self.fresh_id(),
            kind: ExprKind::IfElse {
                cond: Box::new(cond),
                then: Box::new(then),
                other: Box::new(other),
            },
            span,
        })
    }

    /// The part of a comprehension after the item `elt`: `for x in xs if ok`. With more than one
    /// `for`, the item is a generator with the others, and all that gives is used.
    #[allow(clippy::type_complexity)]
    fn parse_comp_for(
        &mut self,
        elt: Expr,
    ) -> Result<(Box<Expr>, ForTarget, Box<Expr>, Option<Box<Expr>>), Diagnostic> {
        let mut clauses: Vec<Clause> = Vec::new();
        let names = self.comp_names.len();
        while matches!(self.peek_kind(), TokenKind::For) {
            self.advance();
            let target = self.parse_target()?;
            self.expect(&TokenKind::In, "`in`")?;
            let iter = self.parse_or()?;
            self.add_clause(target, iter, &mut clauses)?;
            while matches!(self.peek_kind(), TokenKind::If) {
                self.advance();
                let cond = match self.parse_walrus()? {
                    Some(e) => e,
                    None => self.parse_or()?,
                };
                self.comp_condition(cond, &mut clauses)?;
            }
        }
        let mut elt = elt;
        let mut before = Vec::new();
        self.hoist(&mut elt, &mut before)?;
        self.comp_assignments(before, &mut clauses)?;
        self.rename_comp_names(names, &mut elt, &mut clauses);
        while clauses.len() > 1 {
            let (target, iter, cond) = clauses.pop().unwrap();
            elt = Expr {
                id: self.fresh_id(),
                span: elt.span,
                kind: ExprKind::Generator {
                    elt: Box::new(elt),
                    target,
                    iter: Box::new(iter),
                    cond: cond.map(Box::new),
                },
            };
        }
        let (target, iter, cond) = clauses.pop().unwrap();
        Ok((Box::new(elt), target, Box::new(iter), cond.map(Box::new)))
    }

    /// `for i, (a, b) in x` becomes `for i, hidden in x for a, b in [hidden]`.
    fn add_clause(
        &mut self,
        target: Target,
        iter: Expr,
        clauses: &mut Vec<Clause>,
    ) -> Result<(), Diagnostic> {
        let (target, parts) = self.plain_target(target);
        clauses.push((target, iter, None));
        for (hidden, part) in parts {
            let span = hidden.span;
            let one = |this: &mut Self, item| Expr {
                id: this.fresh_id(),
                kind: ExprKind::List(vec![item]),
                span,
            };
            let Some((items, at)) = self.star_items(&part)? else {
                let one = one(self, hidden);
                self.add_clause(part, one, clauses)?;
                continue;
            };
            // `for a, *b in x` is `for hidden in x for list in [hidden] for a in [list[0]] ...`.
            let list = self.hidden_var(span);
            let ExprKind::Name(name) = list.kind.clone() else {
                unreachable!("a hidden variable is a name");
            };
            let unpacked = self.at_least(hidden, items.len() - 1);
            let unpacked = one(self, unpacked);
            clauses.push((ForTarget::Name(name, self.fresh_id(), span), unpacked, None));
            let values = self.star_parts(&list, at, items.len());
            for (item, value) in items.into_iter().zip(values) {
                let value = one(self, value);
                self.add_clause(item, value, clauses)?;
            }
        }
        Ok(())
    }

    /// The parts of a target such as `first, *rest`, with the star taken off, and which it was.
    fn star_items(&mut self, target: &Target) -> Result<Option<(Vec<Target>, usize)>, Diagnostic> {
        let Target::Tuple(items, _) = target else {
            return Ok(None);
        };
        let mut at = None;
        let mut out = Vec::new();
        for (i, item) in items.iter().enumerate() {
            out.push(match item {
                Target::Star(_, span) if at.is_some() => {
                    let message = "only one `*name` can be used in an assignment, next to the other names";
                    return Err(Diagnostic::new(message, *span));
                }
                Target::Star(name, span) => {
                    at = Some(i);
                    Target::Name(name.clone(), self.fresh_id(), *span)
                }
                item => item.clone(),
            });
        }
        Ok(at.map(|at| (out, at)))
    }

    fn parse_lambda(&mut self) -> Result<Expr, Diagnostic> {
        let tok = self.expect(&TokenKind::Lambda, "`lambda`")?;
        let mut params = Vec::new();
        if matches!(self.peek_kind(), TokenKind::LParen) {
            self.advance();
            while !matches!(self.peek_kind(), TokenKind::RParen) {
                let (p_name, p_span) = self.expect_ident("parameter name")?;
                let mut end = p_span;
                let ann = if matches!(self.peek_kind(), TokenKind::Colon) {
                    self.advance();
                    let a = self.parse_type_ann()?;
                    end = a.span;
                    Some(a)
                } else {
                    None
                };
                params.push(Param {
                    id: self.fresh_id(),
                    name: p_name,
                    ann,
                    default: None,
                    span: p_span.merge(end),
                });
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
            self.expect(&TokenKind::RParen, "`)`")?;
        } else {
            while !matches!(self.peek_kind(), TokenKind::Colon) {
                let (p_name, p_span) = self.expect_ident("parameter name")?;
                let mut end = p_span;
                let ann = if matches!(self.peek_kind(), TokenKind::Colon)
                    && !matches!(self.peek_at(1), Some(TokenKind::Newline | TokenKind::Eof))
                {
                    // Plain `lambda x: body` uses `:` to start the body, not a type annotation.
                    None
                } else {
                    None
                };
                let _ = &mut end;
                params.push(Param {
                    id: self.fresh_id(),
                    name: p_name,
                    ann,
                    default: None,
                    span: p_span,
                });
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek_kind(), TokenKind::Eq) && !params.is_empty() {
            return Err(Diagnostic::new("a `lambda` parameter can't have a default value in Rat yet", self.peek().span)
                .with_help("use `functools.partial`, or a `def` with the default value"));
        }
        self.expect(&TokenKind::Colon, "`:`")?;
        check_unique(params.iter().map(|p| (&p.name, p.span)), "parameter", "this lambda")?;
        let body = self.parse_expr()?;
        let span = tok.span.merge(body.span);
        Ok(Expr {
            id: self.fresh_id(),
            kind: ExprKind::Lambda {
                params,
                body: Box::new(body),
            },
            span,
        })
    }

    fn parse_or(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_and()?;
        while matches!(self.peek_kind(), TokenKind::Or) {
            self.advance();
            let right = self.parse_and()?;
            let span = left.span.merge(right.span);
            left = Expr {
                id: self.fresh_id(),
                kind: ExprKind::Binary {
                    op: BinOp::Or,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, Diagnostic> {
        let mut left = self.parse_not()?;
        while matches!(self.peek_kind(), TokenKind::And) {
            self.advance();
            let right = self.parse_not()?;
            let span = left.span.merge(right.span);
            left = Expr {
                id: self.fresh_id(),
                kind: ExprKind::Binary {
                    op: BinOp::And,
                    left: Box::new(left),
                    right: Box::new(right),
                },
                span,
            };
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr, Diagnostic> {
        self.nested(Self::parse_not_inner)
    }

    fn parse_not_inner(&mut self) -> Result<Expr, Diagnostic> {
        if matches!(self.peek_kind(), TokenKind::Not) {
            let tok = self.advance();
            let expr = self.parse_not()?;
            let span = tok.span.merge(expr.span);
            Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(expr),
                },
                span,
            })
        } else {
            self.parse_comparison()
        }
    }

    /// One or more `b"..."` in a row.
    fn parse_bytes(&mut self) -> Result<(Vec<u8>, Span), Diagnostic> {
        let (mut data, mut span) = (Vec::new(), self.peek().span);
        while let TokenKind::Bytes(more) = self.peek_kind() {
            data.extend(more);
            span = span.merge(self.advance().span);
        }
        match self.peek_kind() {
            TokenKind::Str(_) | TokenKind::FString(_) => {
                Err(Diagnostic::new("can't join `bytes` and `str`", self.peek().span))
            }
            _ => Ok((data, span)),
        }
    }

    /// One or more strings in a row, which are joined: `"a" f"{b}"`.
    fn parse_strings(&mut self) -> Result<Expr, Diagnostic> {
        let mut span = self.peek().span;
        let mut parts: Vec<FStringPart> = Vec::new();
        let mut is_plain = true;
        let add_text = |parts: &mut Vec<FStringPart>, text: String| match parts.last_mut() {
            Some(FStringPart::Text(t)) => t.push_str(&text),
            _ => parts.push(FStringPart::Text(text)),
        };
        loop {
            let tok = self.peek().clone();
            match tok.kind {
                TokenKind::Str(s) => add_text(&mut parts, s),
                TokenKind::FString(raw_parts) => {
                    is_plain = false;
                    for raw in raw_parts {
                        match raw {
                            FStringRawPart::Text(t) => add_text(&mut parts, t),
                            FStringRawPart::Expr {
                                raw,
                                start,
                                line,
                                col,
                                conversion,
                                format_spec,
                                spec_span,
                            } => {
                                let mut expr = self.parse_fstring_expr(&raw, start, line, col)?;
                                if format_spec.is_none() {
                                    expr = self.shown_type(expr);
                                }
                                if let Some(c) = conversion {
                                    let span = expr.span;
                                    let name = if c == 'r' { SHOW_REPR } else { SHOW_STR };
                                    let kind = ExprKind::Name(name.to_string());
                                    let callee = Box::new(Expr { id: self.fresh_id(), kind, span });
                                    let args = vec![CallArg { name: None, value: expr, span }];
                                    let kind = ExprKind::Call { callee, args };
                                    expr = Expr { id: self.fresh_id(), kind, span };
                                }
                                if let Some(spec) = format_spec.as_ref().filter(|s| s.contains('{')) {
                                    // `{x:{width}}`: the spec is an f-string itself.
                                    let at = spec_span.unwrap_or(expr.span);
                                    let text = format!("f{:?}", spec);
                                    let is_plain = !spec.contains(['"', '\\', '\n']);
                                    let spec = match is_plain {
                                        true => self.parse_fstring_expr(&text, at.start.saturating_sub(2), at.line, at.col.saturating_sub(2))?,
                                        false => {
                                            let help = "work it out before, and store it in a variable";
                                            return Err(Diagnostic::new("this format spec is too complex", at).with_help(help));
                                        }
                                    };
                                    let span = expr.span;
                                    let callee = Box::new(Expr { id: self.fresh_id(), kind: ExprKind::Name(FORMAT.to_string()), span });
                                    let args = [expr, spec].map(|value| CallArg { name: None, span: value.span, value });
                                    expr = Expr { id: self.fresh_id(), kind: ExprKind::Call { callee, args: args.to_vec() }, span };
                                    parts.push(FStringPart::Expr { expr: Box::new(expr), format_spec: None, spec_span: None });
                                    continue;
                                }
                                let expr = Box::new(expr);
                                parts.push(FStringPart::Expr { expr, format_spec, spec_span });
                            }
                        }
                    }
                }
                _ => break,
            }
            self.advance();
            span = span.merge(tok.span);
        }
        if matches!(self.peek_kind(), TokenKind::Bytes(_)) {
            return Err(Diagnostic::new("can't join `str` and `bytes`", self.peek().span));
        }
        let kind = match parts.pop() {
            Some(FStringPart::Text(s)) if is_plain => ExprKind::Str(s),
            last => {
                parts.extend(last);
                ExprKind::FString(parts)
            }
        };
        Ok(Expr { id: self.fresh_id(), kind, span })
    }

    fn parse_fstring_expr(&mut self, raw: &str, start: usize, line: usize, col: usize) -> Result<Expr, Diagnostic> {
        let mut tokens = lex_fragment(raw, start, line, col)?;
        crate::lexer::set_file(&mut tokens, self.file);
        let mut inner = Parser::new(tokens, self.next_id, self.file);
        let expr = inner.parse_expr()?;
        if !matches!(inner.peek_kind(), TokenKind::Newline | TokenKind::Eof) {
            return Err(Diagnostic::new(
                "unexpected token inside f-string expression",
                inner.peek().span,
            ));
        }
        self.next_id = inner.next_id;
        self.walrus.append(&mut inner.walrus);
        self.comp_names.append(&mut inner.comp_names);
        Ok(expr)
    }

    fn parse_comparison(&mut self) -> Result<Expr, Diagnostic> {
        let left = self.parse_bitor()?;
        let mut ops = Vec::new();
        loop {
            let cmp = match self.peek_kind() {
                TokenKind::EqEq => {
                    self.advance();
                    Some(CmpOp::Eq)
                }
                TokenKind::BangEq => {
                    self.advance();
                    Some(CmpOp::NotEq)
                }
                TokenKind::Lt => {
                    self.advance();
                    Some(CmpOp::Lt)
                }
                TokenKind::LtEq => {
                    self.advance();
                    Some(CmpOp::LtEq)
                }
                TokenKind::Gt => {
                    self.advance();
                    Some(CmpOp::Gt)
                }
                TokenKind::GtEq => {
                    self.advance();
                    Some(CmpOp::GtEq)
                }
                TokenKind::In => {
                    self.advance();
                    Some(CmpOp::In)
                }
                TokenKind::Not if matches!(self.peek_at(1), Some(TokenKind::In)) => {
                    self.advance();
                    self.advance();
                    Some(CmpOp::NotIn)
                }
                TokenKind::Is => {
                    self.advance();
                    if matches!(self.peek_kind(), TokenKind::Not) {
                        self.advance();
                        Some(CmpOp::IsNot)
                    } else {
                        Some(CmpOp::Is)
                    }
                }
                _ => None,
            };
            if let Some(op) = cmp {
                let rhs = self.parse_bitor()?;
                ops.push((op, rhs));
            } else {
                break;
            }
        }
        let is_same = |(op, rhs): &(CmpOp, Expr)| matches!(op, CmpOp::Is | CmpOp::IsNot) && !matches!(rhs.kind, ExprKind::None);
        if let Some((_, rhs)) = ops.iter().find(|o| is_same(o)).filter(|_| ops.len() > 1) {
            return Err(Diagnostic::new("`is` can't be part of a chain of comparisons", rhs.span)
                .with_help("join two comparisons with `and`"));
        }
        if ops.is_empty() {
            Ok(left)
        } else {
            let end_span = ops.last().unwrap().1.span;
            Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Compare {
                    left: Box::new(left.clone()),
                    ops,
                },
                span: left.span.merge(end_span),
            })
        }
    }

    fn parse_bitor(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(&[(TokenKind::Pipe, BinOp::BitOr)], Self::parse_bitxor)
    }

    fn parse_bitxor(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(&[(TokenKind::Caret, BinOp::BitXor)], Self::parse_bitand)
    }

    fn parse_bitand(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(&[(TokenKind::Amp, BinOp::BitAnd)], Self::parse_shift)
    }

    fn parse_shift(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(
            &[(TokenKind::Shl, BinOp::Shl), (TokenKind::Shr, BinOp::Shr)],
            Self::parse_add,
        )
    }

    fn parse_add(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(
            &[(TokenKind::Plus, BinOp::Add), (TokenKind::Minus, BinOp::Sub)],
            Self::parse_mul,
        )
    }

    fn parse_mul(&mut self) -> Result<Expr, Diagnostic> {
        self.parse_left_bin(
            &[
                (TokenKind::Star, BinOp::Mul),
                (TokenKind::Slash, BinOp::Div),
                (TokenKind::SlashSlash, BinOp::FloorDiv),
                (TokenKind::Percent, BinOp::Mod),
                (TokenKind::At, BinOp::MatMul),
            ],
            Self::parse_unary,
        )
    }

    fn parse_left_bin(
        &mut self,
        ops: &[(TokenKind, BinOp)],
        sub: fn(&mut Self) -> Result<Expr, Diagnostic>,
    ) -> Result<Expr, Diagnostic> {
        let mut left = sub(self)?;
        loop {
            let mut matched = None;
            for (tk, op) in ops {
                if self.peek_kind() == tk {
                    matched = Some(*op);
                    break;
                }
            }
            if let Some(op) = matched {
                self.advance();
                let right = sub(self)?;
                let span = left.span.merge(right.span);
                if let (BinOp::Mod, ExprKind::Str(text)) = (op, &left.kind) {
                    let text = text.clone();
                    left = self.percent(&text, right, span)?;
                    continue;
                }
                left = Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Binary {
                        op,
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    span,
                };
            } else {
                break;
            }
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr, Diagnostic> {
        self.nested(Self::parse_unary_inner)
    }

    fn parse_unary_inner(&mut self) -> Result<Expr, Diagnostic> {
        if matches!(self.peek_kind(), TokenKind::Await) {
            let tok = self.advance();
            let expr = self.parse_unary()?;
            let span = tok.span.merge(expr.span);
            return Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Await(Box::new(expr)),
                span,
            });
        }
        let op = match self.peek_kind() {
            TokenKind::Minus => Some(UnaryOp::Neg),
            TokenKind::Plus => Some(UnaryOp::Pos),
            TokenKind::Tilde => Some(UnaryOp::BitNot),
            _ => None,
        };
        if let Some(op) = op {
            let tok = self.advance();
            // `-x ** 2` is `-(x ** 2)`, so there the number stands for itself.
            if op == UnaryOp::Neg
                && matches!(self.peek_kind(), TokenKind::MinInt)
                && !matches!(self.peek_at(1), Some(TokenKind::StarStar))
            {
                let number = self.advance();
                return Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Int(i64::MIN),
                    span: tok.span.merge(number.span),
                });
            }
            let expr = self.parse_unary()?;
            let span = tok.span.merge(expr.span);
            Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Unary {
                    op,
                    expr: Box::new(expr),
                },
                span,
            })
        } else {
            self.parse_power()
        }
    }

    fn parse_power(&mut self) -> Result<Expr, Diagnostic> {
        let base = self.parse_postfix()?;
        if matches!(self.peek_kind(), TokenKind::StarStar) {
            self.advance();
            // Right-associative; exponent binds unary tightly (`2**-3` is `2**(-3)`).
            let exp = self.parse_unary()?;
            let span = base.span.merge(exp.span);
            Ok(Expr {
                id: self.fresh_id(),
                kind: ExprKind::Binary {
                    op: BinOp::Pow,
                    left: Box::new(base),
                    right: Box::new(exp),
                },
                span,
            })
        } else {
            Ok(base)
        }
    }

    /// Does the `{` before this start a dict with a `**` in it?
    fn has_dict_star(&self) -> bool {
        let mut depth = 0;
        let mut at_start = true;
        for t in &self.tokens[self.pos..] {
            match t.kind {
                TokenKind::StarStar if depth == 0 && at_start => return true,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RBrace if depth == 0 => return false,
                TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => depth -= 1,
                TokenKind::Eof => return false,
                _ => {}
            }
            at_start = depth == 0 && matches!(t.kind, TokenKind::Comma);
        }
        false
    }

    /// Parses the rest of `{**a, "k": 1}`, which merges dicts.
    fn parse_merged_dict(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let mut parts: Vec<Expr> = Vec::new();
        let mut is_open = false;
        while !matches!(self.peek_kind(), TokenKind::RBrace) {
            if matches!(self.peek_kind(), TokenKind::StarStar) {
                self.advance();
                parts.push(self.parse_expr()?);
                is_open = false;
            } else {
                let key = self.parse_expr()?;
                self.expect(&TokenKind::Colon, "`:`")?;
                let value = self.parse_expr()?;
                if !is_open {
                    let kind = ExprKind::Dict(Vec::new());
                    parts.push(Expr { id: self.fresh_id(), kind, span: key.span });
                    is_open = true;
                }
                if let Some(Expr { kind: ExprKind::Dict(entries), span, .. }) = parts.last_mut() {
                    *span = span.merge(value.span);
                    entries.push((key, value));
                }
            }
            if !matches!(self.peek_kind(), TokenKind::Comma) {
                break;
            }
            self.advance();
        }
        let span = start.merge(self.expect(&TokenKind::RBrace, "`}`")?.span);
        if parts.len() == 1 {
            parts.insert(0, Expr { id: self.fresh_id(), kind: ExprKind::Dict(Vec::new()), span });
        }
        let mut parts = parts.into_iter();
        let first = parts.next().unwrap();
        Ok(parts.fold(first, |all, part| self.hidden_call(MERGE, vec![all, part], span)))
    }

    fn parse_postfix(&mut self) -> Result<Expr, Diagnostic> {
        let mut expr = self.parse_primary()?;
        loop {
            match self.peek_kind() {
                TokenKind::LParen => {
                    self.advance();
                    let mut args = Vec::new();
                    while !matches!(self.peek_kind(), TokenKind::RParen) {
                        let is_kw = matches!(self.peek_kind(), TokenKind::Ident(_))
                            && matches!(self.peek_at(1), Some(TokenKind::Eq));
                        if is_kw {
                            let (kw_name, kw_span) = self.expect_ident("keyword argument name")?;
                            self.advance(); // '='
                            let val = self.parse_expr()?;
                            let span = kw_span.merge(val.span);
                            args.push(CallArg {
                                name: Some(kw_name),
                                value: val,
                                span,
                            });
                        } else if matches!(self.peek_kind(), TokenKind::Star) {
                            let star = self.advance().span;
                            let value = self.parse_expr()?;
                            let span = star.merge(value.span);
                            let value = self.hidden_call(STAR, vec![value], span);
                            args.push(CallArg { name: None, value, span });
                        } else if matches!(self.peek_kind(), TokenKind::StarStar) {
                            let star = self.advance().span;
                            let value = self.parse_expr()?;
                            let span = star.merge(value.span);
                            args.push(CallArg { name: Some(NAMED_STAR.to_string()), value, span });
                        } else {
                            let mut val = self.parse_expr()?;
                            if matches!(self.peek_kind(), TokenKind::For) {
                                let start = val.span;
                                let (elt, target, iter, cond) = self.parse_comp_for(val)?;
                                let end = cond.as_ref().map_or(iter.span, |c| c.span);
                                let span = start.merge(end);
                                if !args.is_empty()
                                    || !matches!(self.peek_kind(), TokenKind::RParen)
                                {
                                    return Err(Diagnostic::new(
                                        "a generator must be the only argument",
                                        span,
                                    )
                                    .with_help("put `[` and `]` around it"));
                                }
                                val = Expr {
                                    id: self.fresh_id(),
                                    kind: ExprKind::Generator {
                                        elt,
                                        target,
                                        iter,
                                        cond,
                                    },
                                    span,
                                };
                            }
                            let span = val.span;
                            if args.iter().any(|a: &CallArg| a.name.is_some()) {
                                return Err(Diagnostic::new(
                                    "positional argument cannot follow keyword argument",
                                    span,
                                ));
                            }
                            args.push(CallArg {
                                name: None,
                                value: val,
                                span,
                            });
                        }
                        if matches!(self.peek_kind(), TokenKind::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                    let rp = self.expect(&TokenKind::RParen, "`)`")?;
                    let span = expr.span.merge(rp.span);
                    if matches!(&expr.kind, ExprKind::Name(n) if n == "print" || n == "str") {
                        let given = std::mem::take(&mut args);
                        args = given.into_iter().map(|a| CallArg { value: self.shown_type(a.value), ..a }).collect();
                    }
                    if matches!(&expr.kind, ExprKind::Attr { name, .. } if name == "executemany") {
                        // The rows for a database may come from a generator.
                        if let Some(CallArg { value, .. }) = args.get_mut(1) {
                            if let ExprKind::Generator { elt, target, iter, cond } = value.kind.clone() {
                                value.kind = ExprKind::ListComp { elt, target, iter, cond };
                                self.loose_generators.retain(|(id, _)| *id != value.id);
                            }
                        }
                    }
                    let is_next = matches!(&expr.kind, ExprKind::Name(n) if n == "next" || n == "sum");
                    let has_one = args.len() == 1 || args.iter().skip(1).all(|a| a.name.is_some());
                    if let Some(first) = args.first().filter(|_| is_next || has_one) {
                        self.loose_generators.retain(|(id, _)| *id != first.value.id);
                    }
                    expr = Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                        },
                        span,
                    };
                }
                TokenKind::Dot => {
                    self.advance();
                    let (name, n_span) = self.expect_ident("attribute or method name")?;
                    let span = expr.span.merge(n_span);
                    if name == "__name__" {
                        match typed_value(expr) {
                            Ok(value) => {
                                expr = self.hidden_call(TYPE_NAME, vec![value], span);
                                continue;
                            }
                            Err(e) => expr = *e,
                        }
                    }
                    expr = Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Attr {
                            value: Box::new(expr),
                            name,
                        },
                        span,
                    };
                }
                TokenKind::LBracket => {
                    self.advance();
                    let first = self.parse_index_part()?;
                    let has_more = matches!(self.peek_kind(), TokenKind::Comma);
                    let kind = match first {
                        IndexPart::Slice(ends, _) if !has_more => {
                            let [start, stop, step] = ends.map(|e| e.map(Box::new));
                            ExprKind::Slice { value: Box::new(expr.clone()), start, stop, step }
                        }
                        first => {
                            let mut index = self.index_value(first);
                            if has_more {
                                // `m[1, 2]` is `m[(1, 2)]`.
                                let start = index.span;
                                let mut items = vec![index];
                                while matches!(self.peek_kind(), TokenKind::Comma) {
                                    self.advance();
                                    if matches!(self.peek_kind(), TokenKind::RBracket) {
                                        break;
                                    }
                                    let part = self.parse_index_part()?;
                                    items.push(self.index_value(part));
                                }
                                let span = items.last().map_or(start, |e| start.merge(e.span));
                                index = Expr { id: self.fresh_id(), kind: ExprKind::Tuple(items), span };
                            }
                            ExprKind::Index { value: Box::new(expr.clone()), index: Box::new(index) }
                        }
                    };
                    let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                    let span = expr.span.merge(rb.span);
                    expr = Expr { id: self.fresh_id(), kind, span };
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// One of the parts between the commas of `x[...]`.
    fn parse_index_part(&mut self) -> Result<IndexPart, Diagnostic> {
        let start_span = self.peek().span;
        if matches!(self.peek_kind(), TokenKind::Ellipsis) {
            self.advance();
            return Ok(IndexPart::Dots(start_span));
        }
        let is_end = |p: &Self| matches!(p.peek_kind(), TokenKind::Colon | TokenKind::RBracket | TokenKind::Comma);
        let start = if matches!(self.peek_kind(), TokenKind::Colon) { None } else { Some(self.parse_expr()?) };
        if !matches!(self.peek_kind(), TokenKind::Colon) {
            return Ok(match start {
                Some(e) => IndexPart::Value(e),
                None => IndexPart::Slice(Box::new([None, None, None]), start_span),
            });
        }
        let mut span = start_span.merge(self.advance().span);
        let mut ends = [start, None, None];
        if !is_end(self) {
            ends[1] = Some(self.parse_expr()?);
        }
        if matches!(self.peek_kind(), TokenKind::Colon) {
            span = span.merge(self.advance().span);
            if !is_end(self) {
                ends[2] = Some(self.parse_expr()?);
            }
        }
        if let Some(last) = ends.iter().flatten().last() {
            span = span.merge(last.span);
        }
        Ok(IndexPart::Slice(Box::new(ends), span))
    }

    fn index_value(&mut self, part: IndexPart) -> Expr {
        let none = |p: &mut Self, span| Expr { id: p.fresh_id(), kind: ExprKind::None, span };
        match part {
            IndexPart::Value(e) => e,
            IndexPart::Dots(span) => {
                let value = none(self, span);
                self.hidden_call(DOTS, vec![value], span)
            }
            IndexPart::Slice(ends, span) => {
                let ends = ends.map(|e| e.unwrap_or_else(|| none(self, span))).to_vec();
                self.hidden_call(PART, ends, span)
            }
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, Diagnostic> {
        if let Some(err) = self.reserved_error(self.peek()) {
            return Err(err);
        }
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Int(v) => {
                self.advance();
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Int(v),
                    span: tok.span,
                })
            }
            TokenKind::MinInt | TokenKind::BigInt(_) if big_ints() => {
                self.advance();
                let digits = match tok.kind {
                    TokenKind::BigInt(digits) => digits,
                    _ => i64::MIN.unsigned_abs().to_string(),
                };
                // The number is read when the program runs: `int("...")`.
                let mut expr = |kind| Expr { id: self.fresh_id(), kind, span: tok.span };
                let callee = Box::new(expr(ExprKind::Name("int".to_string())));
                let value = expr(ExprKind::Str(digits));
                let args = vec![CallArg { name: None, value, span: tok.span }];
                Ok(expr(ExprKind::Call { callee, args }))
            }
            TokenKind::MinInt => Err(int_too_large(tok.span)),
            TokenKind::Float(v) => {
                self.advance();
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Float(v),
                    span: tok.span,
                })
            }
            TokenKind::Str(_) | TokenKind::FString(_) => self.parse_strings(),
            TokenKind::Bytes(_) => {
                let (data, span) = self.parse_bytes()?;
                Ok(Expr { id: self.fresh_id(), kind: ExprKind::Bytes(data), span })
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Bool(true),
                    span: tok.span,
                })
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Bool(false),
                    span: tok.span,
                })
            }
            TokenKind::None => {
                self.advance();
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::None,
                    span: tok.span,
                })
            }
            TokenKind::Ident(name) => {
                self.check_ident_allowed(&name, tok.span)?;
                self.advance();
                // `UserId(5)` for `UserId = int`
                let name = match self.type_aliases.get(&name).map(|a| &a.kind) {
                    Some(TypeAnnKind::Named(n)) => n.clone(),
                    _ => name,
                };
                Ok(Expr {
                    id: self.fresh_id(),
                    kind: ExprKind::Name(name),
                    span: tok.span,
                })
            }
            TokenKind::LParen => {
                self.advance();
                if matches!(self.peek_kind(), TokenKind::RParen) {
                    let rp = self.advance();
                    return Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Tuple(Vec::new()),
                        span: tok.span.merge(rp.span),
                    });
                }
                let stars = self.starred.len();
                let first = self.parse_tuple_item()?;
                if matches!(self.peek_kind(), TokenKind::For) {
                    let span = tok.span.merge(first.span);
                    let (elt, target, iter, cond) = self.parse_comp_for(first)?;
                    self.expect(&TokenKind::RParen, "`)`")?;
                    let id = self.fresh_id();
                    self.loose_generators.push((id, span));
                    return Ok(Expr { id, kind: ExprKind::Generator { elt, target, iter, cond }, span });
                }
                if matches!(self.peek_kind(), TokenKind::Comma) {
                    let mut elts = vec![first];
                    while matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        if matches!(self.peek_kind(), TokenKind::RParen) {
                            break;
                        }
                        elts.push(self.parse_tuple_item()?);
                    }
                    let rp = self.expect(&TokenKind::RParen, "`)`")?;
                    if self.starred.len() > stars && !self.is_before_target_end() {
                        // `(*a, b)` is `tuple([*a, b])`.
                        let span = tok.span.merge(rp.span);
                        let starred = self.starred.split_off(stars);
                        let list = self.join_lists(elts, &starred, span);
                        return Ok(self.hidden_call("tuple", vec![list], span));
                    }
                    Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Tuple(elts),
                        span: tok.span.merge(rp.span),
                    })
                } else {
                    if self.starred.last().is_some_and(|(id, _)| *id == first.id) {
                        self.no_star()?;
                    }
                    self.expect(&TokenKind::RParen, "`)`")?;
                    Ok(first)
                }
            }
            TokenKind::LBracket => {
                self.advance();
                if matches!(self.peek_kind(), TokenKind::RBracket) {
                    let rb = self.advance();
                    return Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::List(Vec::new()),
                        span: tok.span.merge(rb.span),
                    });
                }
                let stars = self.starred.len();
                let first = self.parse_tuple_item()?;
                if matches!(self.peek_kind(), TokenKind::For) {
                    let (elt, target, iter, cond) = self.parse_comp_for(first)?;
                    let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                    return Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::ListComp {
                            elt,
                            target,
                            iter,
                            cond,
                        },
                        span: tok.span.merge(rb.span),
                    });
                }
                let mut elts = vec![first];
                while matches!(self.peek_kind(), TokenKind::Comma) {
                    self.advance();
                    if matches!(self.peek_kind(), TokenKind::RBracket) {
                        break;
                    }
                    elts.push(self.parse_tuple_item()?);
                }
                let rb = self.expect(&TokenKind::RBracket, "`]`")?;
                let starred = self.starred.split_off(stars);
                Ok(self.join_lists(elts, &starred, tok.span.merge(rb.span)))
            }
            TokenKind::LBrace => {
                self.advance();
                if matches!(self.peek_kind(), TokenKind::RBrace) {
                    let rb = self.advance();
                    return Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Dict(Vec::new()),
                        span: tok.span.merge(rb.span),
                    });
                }
                if self.has_dict_star() {
                    return self.parse_merged_dict(tok.span);
                }
                let first = self.parse_expr()?;
                if matches!(self.peek_kind(), TokenKind::Colon) {
                    self.advance();
                    let v0 = self.parse_expr()?;
                    if matches!(self.peek_kind(), TokenKind::For) {
                        let span = first.span.merge(v0.span);
                        let elt = Expr {
                            id: self.fresh_id(),
                            kind: ExprKind::Tuple(vec![first, v0]),
                            span,
                        };
                        let (elt, target, iter, cond) = self.parse_comp_for(elt)?;
                        let rb = self.expect(&TokenKind::RBrace, "`}`")?;
                        return Ok(Expr {
                            id: self.fresh_id(),
                            kind: ExprKind::DictComp {
                                elt,
                                target,
                                iter,
                                cond,
                            },
                            span: tok.span.merge(rb.span),
                        });
                    }
                    let mut entries = vec![(first, v0)];
                    while matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        if matches!(self.peek_kind(), TokenKind::RBrace) {
                            break;
                        }
                        let k = self.parse_expr()?;
                        self.expect(&TokenKind::Colon, "`:` in dict literal")?;
                        let v = self.parse_expr()?;
                        entries.push((k, v));
                    }
                    let rb = self.expect(&TokenKind::RBrace, "`}`")?;
                    Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Dict(entries),
                        span: tok.span.merge(rb.span),
                    })
                } else if matches!(self.peek_kind(), TokenKind::For) {
                    let (elt, target, iter, cond) = self.parse_comp_for(first)?;
                    let rb = self.expect(&TokenKind::RBrace, "`}`")?;
                    Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::SetComp {
                            elt,
                            target,
                            iter,
                            cond,
                        },
                        span: tok.span.merge(rb.span),
                    })
                } else {
                    let mut elts = vec![first];
                    while matches!(self.peek_kind(), TokenKind::Comma) {
                        self.advance();
                        if matches!(self.peek_kind(), TokenKind::RBrace) {
                            break;
                        }
                        elts.push(self.parse_expr()?);
                    }
                    let rb = self.expect(&TokenKind::RBrace, "`}`")?;
                    Ok(Expr {
                        id: self.fresh_id(),
                        kind: ExprKind::Set(elts),
                        span: tok.span.merge(rb.span),
                    })
                }
            }
            _ => Err(Diagnostic::new(
                "expected expression",
                tok.span,
            )),
        }
    }
}

pub fn parse(tokens: Vec<Token>) -> Result<Program, Diagnostic> {
    Parser::new(tokens, 0, 0).parse_program()
}

impl Target {
    fn span(&self) -> Span {
        match self {
            Target::Name(_, _, span) | Target::Tuple(_, span) | Target::Star(_, span) => *span,
        }
    }
}

fn star_needs_list(span: Span) -> Diagnostic {
    Diagnostic::new("`*` can only be used to unpack values here", span)
        .with_help("write `first, *rest = values`")
}

/// The blocks directly inside a statement.
fn blocks_mut(kind: &mut StmtKind) -> Vec<&mut Vec<Stmt>> {
    match kind {
        StmtKind::If { branches, else_body } => {
            branches.iter_mut().map(|(_, b)| b).chain(else_body).collect()
        }
        StmtKind::While { body, .. } | StmtKind::For { body, .. } | StmtKind::With { body, .. } => vec![body],
        StmtKind::Try { body, handlers, else_body, finally_body } => {
            let handlers = handlers.iter_mut().map(|h| &mut h.body);
            [body].into_iter().chain(handlers).chain(else_body).chain(finally_body).collect()
        }
        StmtKind::Match { arms, .. } => arms.iter_mut().map(|a| &mut a.body).collect(),
        _ => Vec::new(),
    }
}

fn is_deeper_than(e: &Expr, limit: usize) -> bool {
    let mut todo = vec![(e, 1)];
    while let Some((e, depth)) = todo.pop() {
        if depth > limit {
            return true;
        }
        todo.extend(e.children().into_iter().map(|c| (c, depth + 1)));
    }
    false
}

/// `from dataclasses import dataclass` and the like, for what Rat has without an import. Other
/// names stay in the import.
/// The names that `import` gives something to, and what that is.
fn imported(import: &ImportStmt) -> Vec<(String, String)> {
    match import {
        ImportStmt::Import { module, alias: Some(name), .. } => vec![(name.clone(), module.clone())],
        ImportStmt::Import { module, alias: None, .. } => {
            let first = module.split('.').next().unwrap_or(module).to_string();
            vec![(first.clone(), first)]
        }
        ImportStmt::FromImport { module, names, .. } => {
            names.iter().map(|(n, alias)| (alias.clone().unwrap_or_else(|| n.clone()), format!("{}.{}", module, n))).collect()
        }
    }
}

/// An import inside of a function counts for the whole file, so nothing else there can have its name.
fn check_inner_imports(inner: &[ImportStmt], items: &[TopItem]) -> Result<(), Diagnostic> {
    if inner.is_empty() {
        return Ok(());
    }
    let mut known: HashMap<String, String> = HashMap::new();
    for item in items {
        match item {
            TopItem::Import(import) => known.extend(imported(import)),
            TopItem::Func(FnDef { name, .. }) | TopItem::Class(ClassDef { name, .. }) | TopItem::Enum(EnumDef { name, .. }) => {
                known.insert(name.clone(), String::new());
            }
            TopItem::Stmt(s) => crate::constants::assigned_names(s, &mut |n| {
                known.insert(n.to_string(), String::new());
            }),
            _ => {}
        }
    }
    for import in inner {
        let (ImportStmt::Import { span, .. } | ImportStmt::FromImport { span, .. }) = import;
        for (name, what) in imported(import) {
            if known.get(&name).is_some_and(|k| *k != what) {
                let message = format!("`{}` is something else in another place of this file", name);
                let help = format!("give it a name of its own here: `import ... as {}2`", name);
                return Err(Diagnostic::new(message, *span).with_help(help));
            }
            known.insert(name, what);
        }
    }
    Ok(())
}

fn is_known_import(import: &mut ImportStmt) -> bool {
    match import {
        ImportStmt::Import { module, alias: None, .. } => {
            matches!(module.as_str(), "enum" | "abc" | "__future__")
        }
        ImportStmt::Import { .. } => false,
        ImportStmt::FromImport { module, names, .. } => {
            let known: &[&str] = match module.as_str() {
                "dataclasses" => &["dataclass", "field"],
                "enum" => &["Enum", "auto"],
                "abc" => &["ABC", "ABCMeta", "abstractmethod"],
                "functools" => &["cache", "lru_cache", "wraps", "cached_property"],
                "__future__" => &["annotations"],
                _ => return false,
            };
            names.retain(|(n, alias)| !known.contains(&n.as_str()) || alias.is_some());
            names.is_empty()
        }
    }
}

fn type_names(t: &TypeAnn, out: &mut Vec<String>) {
    match &t.kind {
        TypeAnnKind::Named(n) => out.push(n.clone()),
        TypeAnnKind::Generic(_, args) | TypeAnnKind::Union(args) | TypeAnnKind::ParamList(args) => {
            args.iter().for_each(|a| type_names(a, out));
        }
        TypeAnnKind::None => {}
    }
}

/// Reports the second use of a name that must be unique.
fn check_unique<'a>(
    names: impl IntoIterator<Item = (&'a String, Span)>,
    what: &str,
    owner: &str,
) -> Result<(), Diagnostic> {
    let mut seen = std::collections::HashSet::new();
    for (name, span) in names {
        if !seen.insert(name) {
            return Err(Diagnostic::new(
                format!("{} `{}` is defined more than once in {}", what, name, owner),
                span,
            ));
        }
    }
    Ok(())
}

pub fn parse_with(tokens: Vec<Token>, file: u32, start_id: u32) -> Result<Program, Diagnostic> {
    Parser::new(tokens, start_id, file).parse_program()
}

/// `x` in `type(x)` and `x.__class__`.
fn typed_value(e: Expr) -> Result<Expr, Box<Expr>> {
    match e.kind {
        ExprKind::Attr { value, name } if name == "__class__" => Ok(*value),
        ExprKind::Call { callee, mut args }
            if args.len() == 1 && args[0].name.is_none() && matches!(&callee.kind, ExprKind::Name(n) if n == "type") =>
        {
            Ok(args.remove(0).value)
        }
        _ => Err(Box::new(e)),
    }
}

/// Is one of `values` changed when a field or item in `targets` is set?
fn changes_its_values(targets: &[Expr], values: &[Expr]) -> bool {
    fn is_same(a: &Expr, b: &Expr) -> bool {
        match (&a.kind, &b.kind) {
            (ExprKind::Name(a), ExprKind::Name(b)) => a == b,
            (ExprKind::Int(a), ExprKind::Int(b)) => a == b,
            (ExprKind::Str(a), ExprKind::Str(b)) => a == b,
            (ExprKind::Attr { value: a, name: x }, ExprKind::Attr { value: b, name: y }) => x == y && is_same(a, b),
            (ExprKind::Index { value: a, index: x }, ExprKind::Index { value: b, index: y }) => {
                is_same(a, b) && is_same(x, y)
            }
            _ => false,
        }
    }
    targets.len() == values.len()
        && targets.iter().any(|t| {
            let mut place = t;
            while let ExprKind::Attr { value, .. } | ExprKind::Index { value, .. } = &place.kind {
                place = value;
                if values.iter().any(|v| is_same(v, place)) {
                    return true;
                }
            }
            false
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::lex;

    fn parse_src(src: &str) -> Program {
        parse(lex(src).unwrap()).unwrap()
    }

    #[test]
    fn precedence_power_and_unary() {
        let p = parse_src("-2**2\n");
        let TopItem::Stmt(s) = &p.items[0] else {
            panic!("expected stmt");
        };
        let StmtKind::Expr(e) = &s.kind else {
            panic!("expected expr");
        };
        // Should be Unary(Neg, Binary(Pow, 2, 2)) == -4
        match &e.kind {
            ExprKind::Unary {
                op: UnaryOp::Neg,
                expr,
            } => match &expr.kind {
                ExprKind::Binary {
                    op: BinOp::Pow, ..
                } => {}
                other => panic!("expected pow inside neg, got {:?}", other),
            },
            other => panic!("expected unary neg, got {:?}", other),
        }
    }

    #[test]
    fn precedence_or_and_chained_cmp() {
        let p = parse_src("a or b and c < d < e\n");
        let TopItem::Stmt(Stmt {
            kind: StmtKind::Expr(e),
            ..
        }) = &p.items[0]
        else {
            panic!("expected expr");
        };
        match &e.kind {
            ExprKind::Binary {
                op: BinOp::Or,
                right,
                ..
            } => match &right.kind {
                ExprKind::Binary {
                    op: BinOp::And,
                    right: cmp,
                    ..
                } => match &cmp.kind {
                    ExprKind::Compare { ops, .. } => assert_eq!(ops.len(), 2),
                    other => panic!("expected chained compare, got {:?}", other),
                },
                other => panic!("expected and, got {:?}", other),
            },
            other => panic!("expected or, got {:?}", other),
        }
    }

    #[test]
    fn class_with_fields_defaults_and_method() {
        let src = "\
class Point:
    x: float = 0.0
    y: float = 0.0

    def dist(self, other: Point) -> float:
        return self.x
";
        let p = parse_src(src);
        let TopItem::Class(c) = &p.items[0] else {
            panic!("expected class");
        };
        assert_eq!(c.name, "Point");
        assert_eq!(c.fields.len(), 2);
        assert_eq!(c.methods.len(), 1);
    }

    #[test]
    fn slice_comprehension_and_kwargs() {
        let p = parse_src("xs = [i * 2 for i in range(10) if i % 2 == 0]\ny = xs[1:5:2]\nprint(y, sep=\", \")\n");
        assert_eq!(p.items.len(), 3);
    }

    #[test]
    fn reserved_keyword_error() {
        let err = parse(lex("x = yield 1\n").unwrap()).unwrap_err();
        assert!(err.message.contains("`yield` only works on a line of its own"));
    }

    #[test]
    fn unexpected_indent_error() {
        let err = parse(lex("    x = 1\n").unwrap()).unwrap_err();
        assert!(err.message.contains("unexpected indent"));
    }

    #[test]
    fn parses_class_inheritance() {
        let p = parse_src("class Dog(Animal):\n    pass\n");
        let TopItem::Class(c) = &p.items[0] else {
            panic!("expected class");
        };
        assert_eq!(c.base.as_ref().map(|(b, _)| b.as_str()), Some("Animal"));
    }
}
