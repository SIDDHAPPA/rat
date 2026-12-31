use crate::diagnostics::Span;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub items: Vec<TopItem>,
    pub next_id: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CrateSpec {
    Version(String),
    Path(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternFnDef {
    pub id: NodeId,
    pub name: String,
    pub name_span: Span,
    pub params: Vec<Param>,
    pub ret_ann: Option<TypeAnn>,
    pub rust_target: Option<String>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumVariantDef {
    pub name: String,
    /// The `1` of `RED = 1`.
    pub value: Option<Expr>,
    pub name_span: Span,
    pub fields: Vec<(String, TypeAnn, Span)>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumDef {
    pub id: NodeId,
    pub name: String,
    pub name_span: Span,
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<EnumVariantDef>,
    pub methods: Vec<FnDef>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TopItem {
    Func(FnDef),
    ExternFunc(ExternFnDef),
    Class(ClassDef),
    Enum(EnumDef),
    Import(ImportStmt),
    CrateDep {
        name: String,
        spec: CrateSpec,
        span: Span,
    },
    RustUse {
        path: String,
        alias: Option<String>,
        span: Span,
    },
    Stmt(Stmt),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImportStmt {
    Import {
        module: String,
        alias: Option<String>,
        span: Span,
    },
    FromImport {
        module: String,
        names: Vec<(String, Option<String>)>,
        span: Span,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeAnn {
    pub kind: TypeAnnKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TypeAnnKind {
    Named(String),
    Generic(String, Vec<TypeAnn>),
    Union(Vec<TypeAnn>),
    ParamList(Vec<TypeAnn>),
    None,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub id: NodeId,
    pub name: String,
    pub ann: Option<TypeAnn>,
    pub default: Option<Expr>,
    pub span: Span,
}

/// The name of the type of `*values: int`: a list of what is in the brackets.
pub const REST_TYPE: &str = "__rat_rest";
/// The name of the type of `**values: int`: a dict with values of the type in the brackets.
pub const NAMED_REST_TYPE: &str = "__rat_named_rest";

impl Param {
    /// Is it `*values`, which gets all the arguments that are left?
    pub fn is_rest(&self) -> bool {
        matches!(&self.ann, Some(TypeAnn { kind: TypeAnnKind::Generic(name, _), .. }) if name == REST_TYPE)
    }

    /// Is it `**values`, which gets all the named arguments that are left?
    pub fn is_named_rest(&self) -> bool {
        matches!(&self.ann, Some(TypeAnn { kind: TypeAnnKind::Generic(name, _), .. }) if name == NAMED_REST_TYPE)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeParam {
    pub name: String,
    pub bound: Option<(String, Span)>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnDef {
    pub id: NodeId,
    pub name: String,
    pub is_async: bool,
    /// Does it have a `yield`?
    pub is_generator: bool,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret_ann: Option<TypeAnn>,
    pub body: Vec<Stmt>,
    pub span: Span,
    pub name_span: Span,
    /// Variables that functions inside this one use too. `nest` fills in these last three.
    pub shares: Vec<Shared>,
    /// The shared variables of outer functions that this one needs.
    pub needs: Vec<String>,
    /// The type parameters of the functions and the class around this one.
    pub outer_type_params: Vec<TypeParam>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shared {
    pub name: String,
    /// The parameter that it starts as, if any.
    pub param: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ann: TypeAnn,
    pub default: Option<Expr>,
    /// Does every object get its own default, as with `field(default_factory=list)`?
    pub is_made_each: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassDef {
    pub id: NodeId,
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub base: Option<(String, Span)>,
    /// The other bases, until `bases` puts them all in one line.
    pub more_bases: Vec<(String, Span)>,
    /// The base of an exception class that `exceptions` made an ordinary class of.
    pub exc_base: Option<String>,
    /// Was it written with `@dataclass`?
    pub is_dataclass: bool,
    /// Was it written with `@dataclass(frozen=True)`?
    pub is_frozen: bool,
    pub fields: Vec<FieldDef>,
    pub methods: Vec<FnDef>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub id: NodeId,
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForTarget {
    Name(String, NodeId, Span),
    Tuple(Vec<(String, NodeId, Span)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExceptHandler {
    pub types: Vec<(String, Span)>, // empty = bare `except:`
    pub name: Option<(String, NodeId, Span)>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub id: NodeId,
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternKind {
    Wildcard,
    Bind(String),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    Bool(bool),
    None,
    Tuple(Vec<Pattern>),
    Or(Vec<Pattern>),
    Variant {
        enum_path: String,
        variant: String,
        args: Vec<(Option<String>, Pattern)>,
        is_paren: bool,
    },
    Class {
        class_name: String,
        args: Vec<(Option<String>, Pattern)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: Vec<Stmt>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    Assign {
        target: Expr,
        ann: Option<TypeAnn>,
        value: Expr,
    },
    /// `x: int` without a value. It only gives `x` its type.
    Declare(String, TypeAnn, Span),
    AugAssign {
        target: Expr,
        op: AugOp,
        value: Expr,
    },
    Expr(Expr),
    Return(Option<Expr>),
    If {
        branches: Vec<(Expr, Vec<Stmt>)>,
        else_body: Option<Vec<Stmt>>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    For {
        target: ForTarget,
        iter: Expr,
        body: Vec<Stmt>,
    },
    Try {
        body: Vec<Stmt>,
        handlers: Vec<ExceptHandler>,
        else_body: Option<Vec<Stmt>>,
        finally_body: Option<Vec<Stmt>>,
    },
    Match {
        subject: Expr,
        arms: Vec<MatchArm>,
    },
    With {
        ctx_expr: Expr,
        var: Option<(String, NodeId, Span)>,
        body: Vec<Stmt>,
    },
    /// `raise exception from cause`
    Raise(Option<Expr>, Option<Expr>),
    Assert {
        cond: Expr,
        msg: Option<Expr>,
    },
    Delete(Vec<Expr>),
    Break,
    Continue,
    Pass,
    /// `global x, y`
    Global(Vec<(String, Span)>),
    Nonlocal(Vec<(String, Span)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AugOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    BitOr,
    BitXor,
    BitAnd,
    Shl,
    Shr,
}

impl AugOp {
    /// The operator of `a = a + b` for `a += b`.
    pub fn binary(self) -> BinOp {
        match self {
            AugOp::Add => BinOp::Add,
            AugOp::Sub => BinOp::Sub,
            AugOp::Mul => BinOp::Mul,
            AugOp::Div => BinOp::Div,
            AugOp::FloorDiv => BinOp::FloorDiv,
            AugOp::Mod => BinOp::Mod,
            AugOp::Pow => BinOp::Pow,
            AugOp::BitOr => BinOp::BitOr,
            AugOp::BitXor => BinOp::BitXor,
            AugOp::BitAnd => BinOp::BitAnd,
            AugOp::Shl => BinOp::Shl,
            AugOp::Shr => BinOp::Shr,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    BitNot,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Or,
    And,
    BitOr,
    BitXor,
    BitAnd,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    MatMul,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    In,
    NotIn,
    Is,
    IsNot,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallArg {
    pub name: Option<String>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FStringPart {
    Text(String),
    Expr {
        expr: Box<Expr>,
        format_spec: Option<String>,
        spec_span: Option<Span>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub id: NodeId,
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    Bool(bool),
    None,
    FString(Vec<FStringPart>),
    Name(String),
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Await(Box<Expr>),
    Lambda {
        params: Vec<Param>,
        body: Box<Expr>,
    },
    Binary {
        op: BinOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Compare {
        left: Box<Expr>,
        ops: Vec<(CmpOp, Expr)>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<CallArg>,
    },
    Attr {
        value: Box<Expr>,
        name: String,
    },
    Index {
        value: Box<Expr>,
        index: Box<Expr>,
    },
    Slice {
        value: Box<Expr>,
        start: Option<Box<Expr>>,
        stop: Option<Box<Expr>>,
        step: Option<Box<Expr>>,
    },
    List(Vec<Expr>),
    Set(Vec<Expr>),
    Tuple(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    ListComp {
        elt: Box<Expr>,
        target: ForTarget,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    SetComp {
        elt: Box<Expr>,
        target: ForTarget,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    /// `elt` is a tuple of the key and the value.
    DictComp {
        elt: Box<Expr>,
        target: ForTarget,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    /// `(x for x in xs)`, only as the single argument of a call.
    Generator {
        elt: Box<Expr>,
        target: ForTarget,
        iter: Box<Expr>,
        cond: Option<Box<Expr>>,
    },
    /// `then if cond else other`
    IfElse {
        cond: Box<Expr>,
        then: Box<Expr>,
        other: Box<Expr>,
    },
}

impl Expr {
    /// The item of a comprehension. With more than one `for`, `elt` is a generator with the others.
    pub fn innermost(&self) -> &Expr {
        match &self.kind {
            ExprKind::Generator { elt, .. } => elt.innermost(),
            _ => self,
        }
    }
}

pub fn is_name_main_guard(expr: &Expr) -> bool {
    if let ExprKind::Compare { left, ops } = &expr.kind {
        if ops.len() == 1 && ops[0].0 == CmpOp::Eq {
            match (&left.kind, &ops[0].1.kind) {
                (ExprKind::Name(n), ExprKind::Str(s)) if n == "__name__" && s == "__main__" => {
                    return true;
                }
                (ExprKind::Str(s), ExprKind::Name(n)) if n == "__name__" && s == "__main__" => {
                    return true;
                }
                _ => {}
            }
        }
    }
    false
}

impl Stmt {
    /// The blocks nested directly in this statement.
    pub fn blocks(&self) -> Vec<&[Stmt]> {
        match &self.kind {
            StmtKind::If { branches, else_body } => {
                branches.iter().map(|(_, b)| b.as_slice()).chain(else_body.as_deref()).collect()
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => vec![body],
            StmtKind::Try { body, handlers, else_body, finally_body } => {
                std::iter::once(body.as_slice())
                    .chain(handlers.iter().map(|h| h.body.as_slice()))
                    .chain(else_body.as_deref())
                    .chain(finally_body.as_deref())
                    .collect()
            }
            StmtKind::Match { arms, .. } => arms.iter().map(|a| a.body.as_slice()).collect(),
            _ => Vec::new(),
        }
    }

    pub fn blocks_mut(&mut self) -> Vec<&mut Vec<Stmt>> {
        match &mut self.kind {
            StmtKind::If { branches, else_body } => {
                branches.iter_mut().map(|(_, b)| b).chain(else_body).collect()
            }
            StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::With { body, .. } => vec![body],
            StmtKind::Try { body, handlers, else_body, finally_body } => std::iter::once(body)
                .chain(handlers.iter_mut().map(|h| &mut h.body))
                .chain(else_body)
                .chain(finally_body)
                .collect(),
            StmtKind::Match { arms, .. } => arms.iter_mut().map(|a| &mut a.body).collect(),
            _ => Vec::new(),
        }
    }

    /// The expressions directly in this statement, not in its blocks.
    pub fn own_exprs(&self) -> Vec<&Expr> {
        match &self.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                vec![value, target]
            }
            StmtKind::Expr(e) => vec![e],
            StmtKind::Return(e) => e.iter().collect(),
            StmtKind::Raise(e, cause) => e.iter().chain(cause).collect(),
            StmtKind::If { branches, .. } => branches.iter().map(|(c, _)| c).collect(),
            StmtKind::While { cond, .. } => vec![cond],
            StmtKind::For { iter, .. } => vec![iter],
            StmtKind::Match { subject, arms } => {
                std::iter::once(subject).chain(arms.iter().filter_map(|a| a.guard.as_ref())).collect()
            }
            StmtKind::With { ctx_expr, .. } => vec![ctx_expr],
            StmtKind::Assert { cond, msg } => std::iter::once(cond).chain(msg).collect(),
            StmtKind::Delete(targets) => targets.iter().collect(),
            StmtKind::Try { .. } | StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => Vec::new(),
        }
    }
    /// The expressions directly in this statement, not in its blocks.
    pub fn own_exprs_mut(&mut self) -> Vec<&mut Expr> {
        match &mut self.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                vec![value, target]
            }
            StmtKind::Expr(e) => vec![e],
            StmtKind::Return(e) => e.iter_mut().collect(),
            StmtKind::Raise(e, cause) => e.iter_mut().chain(cause).collect(),
            StmtKind::If { branches, .. } => branches.iter_mut().map(|(c, _)| c).collect(),
            StmtKind::While { cond, .. } => vec![cond],
            StmtKind::For { iter, .. } => vec![iter],
            StmtKind::Match { subject, arms } => {
                std::iter::once(subject).chain(arms.iter_mut().filter_map(|a| a.guard.as_mut())).collect()
            }
            StmtKind::With { ctx_expr, .. } => vec![ctx_expr],
            StmtKind::Assert { cond, msg } => std::iter::once(cond).chain(msg).collect(),
            StmtKind::Delete(targets) => targets.iter_mut().collect(),
            StmtKind::Try { .. } | StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => Vec::new(),
        }
    }
}

impl Expr {
    /// Direct sub-expressions, in evaluation order.
    pub fn children(&self) -> Vec<&Expr> {
        match &self.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bytes(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Name(_) => Vec::new(),
            ExprKind::FString(parts) => parts
                .iter()
                .filter_map(|p| match p {
                    FStringPart::Expr { expr, .. } => Some(expr.as_ref()),
                    FStringPart::Text(_) => None,
                })
                .collect(),
            ExprKind::Unary { expr, .. }
            | ExprKind::Await(expr)
            | ExprKind::Attr { value: expr, .. }
            | ExprKind::Lambda { body: expr, .. } => vec![expr],
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                value: left,
                index: right,
            } => vec![left, right],
            ExprKind::IfElse { cond, then, other } => vec![cond, then, other],
            ExprKind::Compare { left, ops } => std::iter::once(left.as_ref())
                .chain(ops.iter().map(|(_, r)| r))
                .collect(),
            ExprKind::Call { callee, args } => std::iter::once(callee.as_ref())
                .chain(args.iter().map(|a| &a.value))
                .collect(),
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => std::iter::once(value.as_ref())
                .chain([start, stop, step].into_iter().filter_map(|e| e.as_deref()))
                .collect(),
            ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => es.iter().collect(),
            ExprKind::Dict(entries) => entries.iter().flat_map(|(k, v)| [k, v]).collect(),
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
            } => std::iter::once(iter.as_ref())
                .chain(cond.as_deref())
                .chain(std::iter::once(elt.as_ref()))
                .collect(),
        }
    }

    /// The same as `children`, for changing them.
    pub fn children_mut(&mut self) -> Vec<&mut Expr> {
        match &mut self.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Str(_)
            | ExprKind::Bytes(_)
            | ExprKind::Bool(_)
            | ExprKind::None
            | ExprKind::Name(_) => Vec::new(),
            ExprKind::FString(parts) => parts
                .iter_mut()
                .filter_map(|p| match p {
                    FStringPart::Expr { expr, .. } => Some(expr.as_mut()),
                    FStringPart::Text(_) => None,
                })
                .collect(),
            ExprKind::Unary { expr, .. }
            | ExprKind::Await(expr)
            | ExprKind::Attr { value: expr, .. }
            | ExprKind::Lambda { body: expr, .. } => vec![expr],
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                value: left,
                index: right,
            } => vec![left, right],
            ExprKind::IfElse { cond, then, other } => vec![cond, then, other],
            ExprKind::Compare { left, ops } => std::iter::once(left.as_mut())
                .chain(ops.iter_mut().map(|(_, r)| r))
                .collect(),
            ExprKind::Call { callee, args } => std::iter::once(callee.as_mut())
                .chain(args.iter_mut().map(|a| &mut a.value))
                .collect(),
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => std::iter::once(value.as_mut())
                .chain([start, stop, step].into_iter().filter_map(|e| e.as_deref_mut()))
                .collect(),
            ExprKind::List(es) | ExprKind::Set(es) | ExprKind::Tuple(es) => es.iter_mut().collect(),
            ExprKind::Dict(entries) => entries.iter_mut().flat_map(|(k, v)| [k, v]).collect(),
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
            } => std::iter::once(iter.as_mut())
                .chain(cond.as_deref_mut())
                .chain(std::iter::once(elt.as_mut()))
                .collect(),
        }
    }

    /// Visit this expression and everything below it.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        f(self);
        for c in self.children() {
            c.walk(f);
        }
    }
}

/// The names in every `global` statement of a function.
pub fn global_names(stmts: &[Stmt]) -> Vec<(String, Span)> {
    let mut out = Vec::new();
    for s in stmts {
        if let StmtKind::Global(names) = &s.kind {
            out.extend(names.iter().cloned());
        }
        s.blocks().into_iter().for_each(|b| out.extend(global_names(b)));
    }
    out
}

/// Gives variables other names. Names inside lambdas and comprehensions that hide them stay.
pub fn rename_vars(stmts: &mut [Stmt], names: &HashMap<String, String>) {
    for s in stmts.iter_mut() {
        s.own_exprs_mut().into_iter().for_each(|e| rename_vars_in(e, names));
        match &mut s.kind {
            StmtKind::For { target, .. } => match target {
                ForTarget::Name(n, _, _) => rename(n, names),
                ForTarget::Tuple(items) => items.iter_mut().for_each(|(n, _, _)| rename(n, names)),
            },
            StmtKind::With { var: Some((n, _, _)), .. } => rename(n, names),
            StmtKind::Try { handlers, .. } => {
                for h in handlers {
                    h.name.iter_mut().for_each(|(n, _, _)| rename(n, names));
                }
            }
            StmtKind::Match { arms, .. } => arms.iter_mut().for_each(|a| rename_pattern(&mut a.pattern, names)),
            StmtKind::Declare(n, ..) => rename(n, names),
            StmtKind::Global(vars) | StmtKind::Nonlocal(vars) => vars.iter_mut().for_each(|(n, _)| rename(n, names)),
            _ => {}
        }
        s.blocks_mut().into_iter().for_each(|b| rename_vars(b, names));
    }
}

/// Does what `rename_vars` does, for one expression.
pub fn rename_vars_in(e: &mut Expr, names: &HashMap<String, String>) {
    match &mut e.kind {
        ExprKind::Name(n) => rename(n, names),
        ExprKind::Lambda { params, body } if params.iter().any(|p| names.contains_key(&p.name)) => {
            let mut names = names.clone();
            params.iter().for_each(|p| {
                names.remove(&p.name);
            });
            rename_vars_in(body, &names);
        }
        ExprKind::ListComp { elt, target, iter, cond }
        | ExprKind::SetComp { elt, target, iter, cond }
        | ExprKind::DictComp { elt, target, iter, cond }
        | ExprKind::Generator { elt, target, iter, cond } => {
            rename_vars_in(iter, names);
            let mut names = names.clone();
            match target {
                ForTarget::Name(n, _, _) => drop(names.remove(n)),
                ForTarget::Tuple(items) => items.iter().for_each(|(n, _, _)| drop(names.remove(n))),
            }
            cond.iter_mut().for_each(|c| rename_vars_in(c, &names));
            rename_vars_in(elt, &names);
        }
        _ => e.children_mut().into_iter().for_each(|c| rename_vars_in(c, names)),
    }
}

fn rename(n: &mut String, names: &HashMap<String, String>) {
    if let Some(new) = names.get(n) {
        *n = new.clone();
    }
}

fn rename_pattern(p: &mut Pattern, names: &HashMap<String, String>) {
    match &mut p.kind {
        PatternKind::Bind(n) => rename(n, names),
        PatternKind::Tuple(ps) | PatternKind::Or(ps) => ps.iter_mut().for_each(|p| rename_pattern(p, names)),
        PatternKind::Variant { args, .. } | PatternKind::Class { args, .. } => {
            args.iter_mut().for_each(|(_, p)| rename_pattern(p, names))
        }
        _ => {}
    }
}

/// Visit every expression in a block, including nested blocks.
/// Is `left ** e` a float for whole numbers, because `e` is written as a negative number?
pub fn is_negative_int(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(n) => *n < 0,
        ExprKind::Unary { op: UnaryOp::Neg, expr } => matches!(expr.kind, ExprKind::Int(n) if n > 0),
        _ => false,
    }
}

pub fn walk_stmts<'a>(stmts: &'a [Stmt], f: &mut dyn FnMut(&'a Expr)) {
    for s in stmts {
        match &s.kind {
            StmtKind::Assign { target, value, .. } | StmtKind::AugAssign { target, value, .. } => {
                value.walk(f);
                target.walk(f);
            }
            StmtKind::Expr(e) => e.walk(f),
            StmtKind::Return(e) => e.iter().for_each(|e| e.walk(f)),
            StmtKind::Raise(e, cause) => e.iter().chain(cause).for_each(|e| e.walk(f)),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (c, b) in branches {
                    c.walk(f);
                    walk_stmts(b, f);
                }
                if let Some(b) = else_body {
                    walk_stmts(b, f);
                }
            }
            StmtKind::While { cond, body } => {
                cond.walk(f);
                walk_stmts(body, f);
            }
            StmtKind::For { iter, body, .. } => {
                iter.walk(f);
                walk_stmts(body, f);
            }
            StmtKind::Try {
                body,
                handlers,
                else_body,
                finally_body,
            } => {
                walk_stmts(body, f);
                for h in handlers {
                    walk_stmts(&h.body, f);
                }
                for b in [else_body, finally_body].into_iter().flatten() {
                    walk_stmts(b, f);
                }
            }
            StmtKind::Match { subject, arms } => {
                subject.walk(f);
                for a in arms {
                    if let Some(g) = &a.guard {
                        g.walk(f);
                    }
                    walk_stmts(&a.body, f);
                }
            }
            StmtKind::With { ctx_expr, body, .. } => {
                ctx_expr.walk(f);
                walk_stmts(body, f);
            }
            StmtKind::Assert { cond, msg } => {
                cond.walk(f);
                if let Some(m) = msg {
                    m.walk(f);
                }
            }
            StmtKind::Delete(targets) => {
                for t in targets {
                    t.walk(f);
                }
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass | StmtKind::Global(_) | StmtKind::Nonlocal(_) | StmtKind::Declare(..) => {}
        }
    }
}
