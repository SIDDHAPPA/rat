pub mod assign;
pub mod builtins;
pub mod calls;
pub mod infer;
pub mod modes;
pub mod moves;

use crate::ast::{CrateSpec, Expr, NodeId, Program, TypeParam};
use crate::diagnostics::Diagnostic;
use crate::types::Type;
use std::collections::{HashMap, HashSet};

pub const TOPLEVEL_ID: NodeId = NodeId(u32::MAX);

pub const BUILTIN_EXCEPTIONS: &[&str] = &[
    "Exception",
    "ArithmeticError",
    "ZeroDivisionError",
    "OverflowError",
    "LookupError",
    "IndexError",
    "KeyError",
    "ValueError",
    "TypeError",
    "RuntimeError",
    "AssertionError",
    "NotImplementedError",
    "RecursionError",
    "OSError",
    "IOError",
    "FileNotFoundError",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamMode {
    Owned,
    Borrow,
    BorrowMut,
}

#[derive(Clone, Debug)]
pub struct ParamInfo {
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct FuncSig {
    pub key: String,
    pub name: String,
    pub is_async: bool,
    pub type_params: Vec<TypeParam>,
    pub params: Vec<ParamInfo>, // excludes `self`
    pub ret: Type,
    pub ret_annotated: bool,
    pub param_modes: Vec<ParamMode>,
    pub is_method: bool,
    pub has_self: bool,
    pub self_mut: bool,
    pub class_name: Option<String>,
    pub extern_rust_path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FieldInfo {
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
}

#[derive(Clone, Debug)]
pub struct ClassInfo {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub base: Option<String>,
    pub fields: Vec<FieldInfo>,
    pub methods: Vec<String>,
    pub has_init: bool,
    pub has_str: bool,
}

#[derive(Clone, Debug)]
pub struct ProtocolMethodInfo {
    pub name: String,
    pub params: Vec<ParamInfo>,
    pub ret: Type,
    pub self_mut: bool,
    pub param_modes: Vec<ParamMode>,
}

#[derive(Clone, Debug)]
pub struct ProtocolInfo {
    pub name: String,
    pub methods: Vec<ProtocolMethodInfo>,
}

#[derive(Clone, Debug)]
pub struct EnumVariantInfo {
    pub name: String,
    pub fields: Vec<(String, Type, bool)>, // (field_name, ty, is_boxed)
}

#[derive(Clone, Debug)]
pub struct EnumInfo {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<EnumVariantInfo>,
    pub methods: Vec<String>,
    pub has_str: bool,
}

#[derive(Clone, Debug)]
pub enum CallKind {
    UserFn(String),
    ExternFn { rust_path: String },
    ClassInit(String),     // has __init__
    ClassFieldInit(String), // direct field construction
    ClassMethod { class_name: String, method: String },
    EnumVariant { enum_name: String, variant: String },
    EnumMethod { enum_name: String, method: String },
    ProtocolMethod { protocol: String, method: String },
    BuiltinMethod { method: String },
    Builtin(String),
    CallableValue,
    IsInstance { target_class: String },
    Spawn(String),
    TaskJoin,
    MutexNew,
    MutexGet,
    MutexSet,
    MathFn(String),
    FileMethod(String),
    OsFn(String),
    SysFn(String),
}

#[derive(Clone, Debug)]
pub struct CallInfo {
    pub kind: CallKind,
    /// Maps each callee parameter index to an index in `Call.args` (None => use default).
    pub arg_map: Vec<Option<usize>>,
}

#[derive(Clone, Debug)]
pub enum AttrKind {
    Field,
    MathConst(String),
    SysArgv,
    EnumUnitVariant { enum_name: String, variant: String },
}

#[derive(Clone, Debug, Default)]
pub struct ImportInfo {
    pub math_alias: Option<String>,
    pub math_from: HashMap<String, String>, // local name -> math item name
    pub os_alias: Option<String>,
    pub os_from: HashMap<String, String>,
    pub sys_alias: Option<String>,
    pub sys_from: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Typed {
    pub node_types: HashMap<NodeId, Type>,
    pub func_sigs: HashMap<String, FuncSig>,
    pub classes: HashMap<String, ClassInfo>,
    pub enums: HashMap<String, EnumInfo>,
    pub locals: HashMap<NodeId, HashMap<String, Type>>,
    pub call_info: HashMap<NodeId, CallInfo>,
    pub attr_info: HashMap<NodeId, AttrKind>,
    pub narrowed: HashSet<NodeId>,
    pub moved_nodes: HashSet<NodeId>,
    pub fn_values: HashMap<NodeId, String>,
    pub lambda_captures: HashMap<NodeId, Vec<(String, Type)>>,
    /// Keys of functions that might call themselves (see `calls::find_recursive`).
    pub recursive_fns: HashSet<String>,
    pub user_exceptions: Vec<(String, String)>,
    pub dyn_classes: HashSet<String>,
    pub class_descendants: HashMap<String, Vec<String>>,
    pub class_bases: HashMap<String, Option<String>>,
    pub protocols: HashMap<String, ProtocolInfo>,
    pub protocol_impls: HashMap<String, Vec<String>>,
    pub imports: ImportInfo,
    pub crate_deps: Vec<(String, CrateSpec)>,
    pub has_toplevel_stmts: bool,
    pub has_user_main: bool,
    pub toplevel_vars: HashSet<String>,
}

impl Typed {
    pub fn is_subtype(&self, sub: &str, sup: &str) -> bool {
        let mut cur = Some(sub.to_string());
        while let Some(c) = cur {
            if c == sup {
                return true;
            }
            cur = self.class_bases.get(&c).and_then(|b| b.clone());
        }
        false
    }
}

pub fn check(program: &Program) -> Result<Typed, Vec<Diagnostic>> {
    let mut typed = infer::infer_program(program)?;
    modes::analyze_modes(program, &mut typed);
    moves::analyze_moves(program, &mut typed);
    typed.recursive_fns = calls::find_recursive(program, &typed);

    // Definite assignment checks for every function, method, and top-level script.
    let mut diags = Vec::new();
    calls::check_mutation(program, &typed, &mut diags);
    for item in &program.items {
        match item {
            crate::ast::TopItem::Func(f) => {
                let init: HashSet<String> = f.params.iter().map(|p| p.name.clone()).collect();
                assign::check_definite_assignment(&f.body, init, &mut diags);
            }
            crate::ast::TopItem::Class(c) => {
                if !typed.classes.contains_key(&c.name) {
                    continue;
                }
                for m in &c.methods {
                    let init: HashSet<String> = m.params.iter().map(|p| p.name.clone()).collect();
                    assign::check_definite_assignment(&m.body, init, &mut diags);
                }
            }
            crate::ast::TopItem::Enum(e) => {
                for m in &e.methods {
                    let init: HashSet<String> = m.params.iter().map(|p| p.name.clone()).collect();
                    assign::check_definite_assignment(&m.body, init, &mut diags);
                }
            }
            _ => {}
        }
    }
    let top_stmts: Vec<crate::ast::Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            crate::ast::TopItem::Stmt(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        assign::check_definite_assignment(&top_stmts, HashSet::new(), &mut diags);
    }

    if diags.is_empty() {
        Ok(typed)
    } else {
        Err(diags)
    }
}
