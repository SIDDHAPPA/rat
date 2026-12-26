use crate::diagnostics::Span;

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
    pub type_params: Vec<TypeParam>,
    pub params: Vec<Param>,
    pub ret_ann: Option<TypeAnn>,
    pub body: Vec<Stmt>,
    pub span: Span,
    pub name_span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDef {
    pub name: String,
    pub ann: TypeAnn,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassDef {
    pub id: NodeId,
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub base: Option<(String, Span)>,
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
    Raise(Option<Expr>),
    Assert {
        cond: Expr,
        msg: Option<Expr>,
    },
    Delete(Vec<Expr>),
    Break,
    Continue,
    Pass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AugOp {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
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
