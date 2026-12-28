//! Makes the functions behind `C.RED.name`, `C.RED.value`, `C(1)` and `C["RED"]` for enums whose
//! variants hold nothing.

use crate::ast::*;
use crate::decorators::Maker;
use crate::diagnostics::Diagnostic;
use crate::types::unmangle_display;

const NAME: &str = "__rat_enum_name_";
const VALUE: &str = "__rat_enum_value_";
const OF_VALUE: &str = "__rat_enum_of_";
const OF_NAME: &str = "__rat_enum_named_";

/// The function that gives `.name` or `.value` of an `enum`.
pub fn reader(of: &str, attr: &str) -> Option<String> {
    match attr {
        "name" => Some(format!("{}{}", NAME, of)),
        "value" => Some(format!("{}{}", VALUE, of)),
        _ => None,
    }
}

/// The function behind `C(1)`.
pub fn by_value(of: &str) -> String {
    format!("{}{}", OF_VALUE, of)
}

/// The function behind `C["RED"]`.
pub fn by_name(of: &str) -> String {
    format!("{}{}", OF_NAME, of)
}

pub fn add_functions(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let mut next_id = program.next_id;
    let mut functions = Vec::new();
    let mut diags = Vec::new();
    for item in &mut program.items {
        let TopItem::Enum(e) = item else { continue };
        if e.variants.iter().any(|v| !v.fields.is_empty()) || !e.type_params.is_empty() || e.variants.is_empty() {
            continue;
        }
        let mut m = Maker { next_id: &mut next_id, span: e.name_span };
        let str_type = || TypeAnnKind::Named("str".to_string());
        let names: Vec<Expr> = e.variants.iter().map(|v| m.expr(ExprKind::Str(v.name.clone()))).collect();
        functions.push(read(&mut m, e, NAME, str_type(), &names));
        functions.push(find(&mut m, e, OF_NAME, str_type(), &names));
        if e.variants.iter().any(|v| v.value.is_none()) {
            continue;
        }
        number_autos(e);
        let values: Vec<Expr> = e.variants.iter().filter_map(|v| v.value.clone()).collect();
        for (i, v) in e.variants.iter().enumerate() {
            if let Some(old) = values[..i].iter().position(|x| Some(&x.kind) == v.value.as_ref().map(|e| &e.kind)) {
                let old = &e.variants[old].name;
                let text = format!("`{}` has the same value as `{}`", v.name, old);
                diags.push(Diagnostic::new(text, v.span).with_help("Rat has no second names for enum members"));
            }
        }
        let mut types: Vec<TypeAnnKind> = Vec::new();
        for t in values.iter().map(type_of) {
            match t {
                Some(t) if types.contains(&t) => {}
                Some(t) => types.push(t),
                None => types.clear(),
            }
        }
        let count = types.len();
        let Some(first) = types.first().cloned() else { continue };
        let span = e.name_span;
        let all = types.into_iter().map(|kind| TypeAnn { kind, span }).collect();
        let ty = if count == 1 { first } else { TypeAnnKind::Union(all) };
        functions.push(read(&mut m, e, VALUE, ty.clone(), &values));
        if count == 1 {
            functions.push(find(&mut m, e, OF_VALUE, ty, &values));
        }
    }
    program.items.extend(functions.into_iter().map(TopItem::Func));
    program.next_id = next_id;
    if diags.is_empty() { Ok(()) } else { Err(diags) }
}

/// Gives each `auto()` one more than the highest number so far.
fn number_autos(e: &mut EnumDef) {
    let mut last = 0;
    for v in &mut e.variants {
        let Some(value) = &mut v.value else { continue };
        if let ExprKind::Call { callee, args } = &value.kind {
            let is_auto = match &callee.kind {
                ExprKind::Name(n) => n == "auto",
                ExprKind::Attr { name, .. } => name == "auto",
                _ => false,
            };
            if is_auto && args.is_empty() {
                value.kind = ExprKind::Int(last + 1);
            }
        }
        if let ExprKind::Int(n) = value.kind {
            last = last.max(n);
        }
    }
}

fn type_of(e: &Expr) -> Option<TypeAnnKind> {
    let name = match &e.kind {
        ExprKind::Int(_) => "int",
        ExprKind::Float(_) => "float",
        ExprKind::Str(_) => "str",
        ExprKind::Bytes(_) => "bytes",
        ExprKind::Bool(_) => "bool",
        ExprKind::Unary { op: UnaryOp::Neg, expr } => return type_of(expr),
        ExprKind::Tuple(items) => {
            let types = items.iter().map(|i| Some(TypeAnn { kind: type_of(i)?, span: e.span }));
            return Some(TypeAnnKind::Generic("tuple".to_string(), types.collect::<Option<_>>()?));
        }
        _ => return None,
    };
    Some(TypeAnnKind::Named(name.to_string()))
}

fn variant(m: &mut Maker, e: &EnumDef, i: usize) -> Expr {
    let value = Box::new(m.name(&e.name));
    m.expr(ExprKind::Attr { value, name: e.variants[i].name.clone() })
}

/// `def f(x: C) -> T:` with an `if x == C.RED: return 1` for each variant.
fn read(m: &mut Maker, e: &EnumDef, prefix: &str, ret: TypeAnnKind, values: &[Expr]) -> FnDef {
    let mut body = Vec::new();
    for (i, value) in values.iter().enumerate() {
        let value = crate::inherit::clone_expr_fresh(value, m.next_id);
        let give = m.stmt(StmtKind::Return(Some(value)));
        if i + 1 == values.len() {
            body.push(give);
            break;
        }
        let (left, right) = (Box::new(m.name("x")), variant(m, e, i));
        let is_it = m.expr(ExprKind::Compare { left, ops: vec![(CmpOp::Eq, right)] });
        body.push(m.stmt(StmtKind::If { branches: vec![(is_it, vec![give])], else_body: None }));
    }
    function(m, format!("{}{}", prefix, e.name), TypeAnnKind::Named(e.name.clone()), ret, body)
}

/// `def f(x: T) -> C:` with an `if x == 1: return C.RED` for each variant.
fn find(m: &mut Maker, e: &EnumDef, prefix: &str, ty: TypeAnnKind, values: &[Expr]) -> FnDef {
    let mut body = Vec::new();
    for (i, value) in values.iter().enumerate() {
        let (left, right) = (Box::new(m.name("x")), crate::inherit::clone_expr_fresh(value, m.next_id));
        let is_it = m.expr(ExprKind::Compare { left, ops: vec![(CmpOp::Eq, right)] });
        let found = variant(m, e, i);
        let give = m.stmt(StmtKind::Return(Some(found)));
        body.push(m.stmt(StmtKind::If { branches: vec![(is_it, vec![give])], else_body: None }));
    }
    let x = m.name("x");
    let error = if prefix == OF_NAME {
        m.call("KeyError", vec![x])
    } else {
        let shown = m.call("repr", vec![x]);
        let rest = m.expr(ExprKind::Str(format!(" is not a valid {}", unmangle_display(&e.name))));
        let text = m.expr(ExprKind::Binary { op: BinOp::Add, left: Box::new(shown), right: Box::new(rest) });
        m.call("ValueError", vec![text])
    };
    body.push(m.stmt(StmtKind::Raise(Some(error), None)));
    function(m, format!("{}{}", prefix, e.name), ty, TypeAnnKind::Named(e.name.clone()), body)
}

fn function(m: &mut Maker, name: String, param: TypeAnnKind, ret: TypeAnnKind, body: Vec<Stmt>) -> FnDef {
    let span = m.span;
    let ann = Some(TypeAnn { kind: param, span });
    FnDef {
        id: m.id(),
        name,
        is_async: false,
        is_generator: false,
        type_params: Vec::new(),
        params: vec![Param { id: m.id(), name: "x".to_string(), ann, default: None, span }],
        ret_ann: Some(TypeAnn { kind: ret, span }),
        body,
        span,
        name_span: span,
        shares: Vec::new(),
        needs: Vec::new(),
        outer_type_params: Vec::new(),
    }
}

/// How Python shows the value of a variant.
pub fn shown(e: &Expr) -> Option<String> {
    Some(match &e.kind {
        ExprKind::Int(n) => n.to_string(),
        ExprKind::Float(x) => format!("{:?}", x),
        ExprKind::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        ExprKind::Str(s) if s.contains('\'') && !s.contains('"') => format!("\"{}\"", s),
        ExprKind::Str(s) if !s.chars().any(|c| c == '\'' || c == '\\' || c.is_control()) => format!("'{}'", s),
        ExprKind::Unary { op: UnaryOp::Neg, expr } => format!("-{}", shown(expr)?),
        ExprKind::Tuple(items) if items.len() > 1 => {
            format!("({})", items.iter().map(shown).collect::<Option<Vec<_>>>()?.join(", "))
        }
        _ => return None,
    })
}
