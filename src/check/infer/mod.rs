mod any;
mod builtin_calls;
pub use builtin_calls::is_json;
mod calls;
mod database;
mod decls;
mod enums;
mod exprs;
mod facts;
mod functions;
mod helpers;
mod methods;
pub use methods::DEQUE_SIDES;
mod operators;
mod processes;
mod star;
mod stmts;
mod system;
mod tuples;
mod uploads;

use crate::bare::{is_bare, Found};
use crate::fields::{common_type, Value};
use crate::ast::*;
use crate::check::builtins::*;
use crate::check::changes::{field_path, is_inside, set_by_functions, Changes};
use crate::check::*;
use crate::diagnostics::{find_similar, Diagnostic, Span};
use crate::format_spec;
use crate::members::{CLASS, CLASS_GET, GET, PUT, STATIC};
use crate::nest::{is_inner, is_shared};
use crate::scope::is_global;
use helpers::*;
use crate::types::{subst_type_params, unmangle_display, Type, TypeStore};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Unvisited,
    Visiting,
    Done,
}

/// How a loop starts: `while cond` or `for target in items`.
#[derive(Clone, Copy)]
enum LoopHead<'e> {
    While(&'e Expr),
    For(&'e ForTarget, &'e Type, Span),
}

/// What a condition says about a variable, or about a field such as `self.left`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Fact {
    NotNone,
    IsClass(String),
    /// Its type is a union, but it isn't this one of it.
    IsNot(Type),
}

type Facts = HashSet<(String, Fact)>;

/// What is known at each `break` and `continue` of a loop.
#[derive(Clone, Default)]
struct LoopEnds {
    breaks: Vec<Facts>,
    continues: Vec<Facts>,
}

/// What holds after any one of `ends`, or `None` if there are none.
fn common_facts(ends: Vec<Facts>) -> Option<Facts> {
    ends.into_iter().reduce(|a, b| a.intersection(&b).cloned().collect())
}

#[derive(Clone)]
struct Checker<'a> {
    program: &'a Program,
    store: TypeStore,
    typed: Typed,
    fn_defs: HashMap<String, &'a FnDef>,
    /// Arguments for parameters that take anything with items.
    item_args: HashSet<NodeId>,
    /// Can lists and dicts have items of several types here, without saying so?
    mixes: bool,
    /// Set for the lambda that is checked next, as in `Typed::direct_lambdas`.
    is_direct: Option<bool>,
    fn_state: HashMap<String, VisitState>,
    lambda_spans: HashMap<NodeId, Span>,
    diags: Vec<Diagnostic>,
    // Current function context
    cur_fn_id: NodeId,
    cur_fn_key: Option<String>,
    cur_class: Option<String>,
    cur_locals: HashMap<String, Type>,
    /// The top-level variables that functions use, and where they are first set.
    globals: HashMap<String, Type>,
    global_spans: HashMap<String, Span>,
    cur_local_spans: HashMap<String, Span>,
    cur_params: HashMap<String, Type>,
    cur_narrowed: Facts,
    /// The loops around the current statement.
    cur_loops: Vec<LoopEnds>,
    /// What is known at each `break` of the last loop, and when it ends by itself.
    last_loop: (Vec<Facts>, Option<Facts>),
    /// The facts that stopped being true since each enclosing `try` or `finally` started.
    lost_facts: Vec<Facts>,
    /// Types of operands that are part of an operator being checked.
    known_types: HashMap<NodeId, Type>,
    /// The last id given to an expression that isn't in the source.
    /// Does the program have tuples of any length?
    has_any_length: bool,
    /// Does the program have an `Any`?
    has_any_type: bool,
    /// Then an `Any` can be a Python object.
    has_python: bool,
    next_synthetic: u32,
    /// The position and name of the `*values` parameter of each function that has one.
    rest_params: HashMap<String, (usize, String)>,
    /// The name of the parameter `**values` of functions that have one.
    named_rest_params: HashMap<String, String>,
    /// The dicts that calls pass to such parameters.
    named_rest: HashSet<NodeId>,
    cur_except_depth: usize,
    cur_type_params: HashSet<String>,
    cur_type_param_bounds: HashMap<String, String>,
    cur_is_async: bool,
    /// What each `yield` in this function gives.
    cur_yield_ty: Option<Type>,
    cur_ret_ty: Type,
    cur_ret_annotated: bool,
    cur_saw_return_value: bool,
    /// Item types that `sum` was used on before they were known.
    pending_numbers: Vec<(NodeId, Type, Span)>,
    changes: Changes,
    /// Global and shared variables that functions give new values, see `changes::set_by_functions`.
    set_by_functions: HashSet<String>,
    /// Was any field, such as `self.left`, known not to be None where it was used?
    narrowed_field: bool,
    /// What the call that is checked next should give, if that is known.
    wanted_result: Option<Type>,
    /// The whole type of variables and fields where only a part of their union is left.
    wide_types: HashMap<NodeId, Type>,
    /// Item types that may stay unknown (the list is always empty).
    pending_defaults: Vec<(NodeId, Type)>,
    /// Functions where storing a variable forgets what `isinstance` said about it.
    widened_fns: HashSet<NodeId>,
    none_first: NoneFirst,
    /// Variables that turned out to belong in `none_first`.
    found_none_first: NoneFirst,
    /// The names of all `@property`s, and of class variables that are read from objects.
    property_names: HashSet<String>,
    /// Functions with errors of their own, and the errors of the functions checked meanwhile.
    failed_fns: HashSet<NodeId>,
    nested_errors: usize,
    /// The types of fields that aren't known yet, see `fields`.
    found_fields: HashMap<String, Type>,
    /// What calls pass for the types that aren't known yet, see `bare`.
    given_types: Vec<(String, Type)>,
}

/// What `values` tell about the types of the fields that get them, and the errors on the way.
pub fn found_types(program: &Program, values: &[Value]) -> (HashMap<String, Type>, Found, Vec<Diagnostic>) {
    let checker = check_all(program, &HashSet::new(), &NoneFirst::new());
    let mut types: HashMap<String, Vec<Type>> = HashMap::new();
    for v in values {
        let ty = checker.typed.node_types.get(&v.expr).map_or(Type::Unknown, |t| checker.store.deep_resolve(t));
        let ty = match (v.item, ty) {
            (None, ty) => ty,
            (Some(i), Type::Tuple(ts)) => ts.get(i).cloned().unwrap_or(Type::Unknown),
            (Some(_), Type::List(t)) => *t,
            _ => Type::Unknown,
        };
        types.entry(v.field.clone()).or_default().push(ty);
    }
    let mut collections = Found::default();
    for (id, ty) in &checker.given_types {
        let ty = checker.store.deep_resolve(ty);
        let known = collections.given.entry(id.clone()).or_default();
        // A tuple of any length tells something even without the type of its items.
        let is_open = ty.has_unresolved_var() && !matches!(&ty, Type::Items(t) if matches!(**t, Type::Var(_) | Type::Unknown));
        if !is_open && !known.contains(&ty) {
            known.push(ty);
        }
    }
    for (field, ty) in &checker.found_fields {
        if is_bare(field) {
            collections.used.insert(field.clone(), checker.store.deep_resolve(ty));
            continue;
        }
        types.entry(field.clone()).or_default().push(checker.store.deep_resolve(ty));
    }
    let known = types.into_iter().filter_map(|(field, ts)| {
        let is_none = ts.contains(&Type::None);
        Some((field, common_type(&ts).or(is_none.then_some(Type::None))?))
    });
    (known.collect(), collections, checker.diags)
}

/// After `isinstance(x, B)`, `ys = [x]` could mean a list of `B` or of the declared type of `x`.
/// `B` is tried first. Functions where that is an error are checked again with the declared type.
/// Variables that start as None and later get a value of the given type. The key is the place
/// (file, line and column) of the first assignment.
type NoneFirst = HashMap<(usize, usize, usize), Type>;

/// The error for `a is b` where Rat copies the values.
pub fn cant_compare_identity(span: Span) -> Diagnostic {
    Diagnostic::new("`is` only works with `None`, enum members and `bool`s in Rat", span)
        .with_help("use `==` to compare the values")
}

pub fn infer_program(program: &Program) -> Result<Typed, Vec<Diagnostic>> {
    let mut widened = HashSet::new();
    let mut none_first = HashMap::new();
    let mut first_errors = None;
    loop {
        let (result, failed, found) = infer_with(program, &widened, &none_first);
        let diags = match result {
            Ok(typed) => return Ok(typed),
            Err(diags) => first_errors.get_or_insert(diags),
        };
        let count = widened.len() + none_first.len();
        // The first type that a variable gets after None is the one it can have.
        let is_new = found.keys().any(|k| !none_first.contains_key(k));
        // That may be all that is wrong.
        if !is_new {
            widened.extend(failed);
        }
        found.into_iter().for_each(|(k, t)| {
            none_first.entry(k).or_insert(t);
        });
        if widened.len() + none_first.len() == count {
            return Err(std::mem::take(diags));
        }
        if is_new {
            first_errors = None;
        }
    }
}

/// The result, and the functions with errors that use `isinstance`.
fn infer_with(
    program: &Program,
    widened: &HashSet<NodeId>,
    none_first: &NoneFirst,
) -> (Result<Typed, Vec<Diagnostic>>, HashSet<NodeId>, NoneFirst) {
    let mut checker = check_all(program, widened, none_first);
    let mut found = std::mem::take(&mut checker.found_none_first);
    found.values_mut().for_each(|t| *t = checker.store.deep_resolve(t));
    found.retain(|_, t| !t.has_unresolved_var());
    let (result, failed) = finish(checker);
    (result, failed, found)
}

fn check_all<'a>(program: &'a Program, widened: &HashSet<NodeId>, none_first: &NoneFirst) -> Checker<'a> {
    let imports: Vec<&Stmt> = program.items.iter().filter_map(|i| match i {
        TopItem::Stmt(s) if crate::constants::is_python_import(s) => Some(s),
        _ => None,
    }).collect();
    let has_python = !imports.is_empty();
    let own_numpy = imports.iter().any(|s| crate::constants::is_own_numpy(s));
    let mut checker = Checker {
        program,
        store: TypeStore::new(),
        typed: Typed {
            returns_self: HashSet::new(),
            node_types: HashMap::new(),
            func_sigs: HashMap::new(),
            classes: HashMap::new(),
            enums: HashMap::new(),
            locals: HashMap::new(),
            call_info: HashMap::new(),
            arg_types: HashMap::new(),
            attr_info: HashMap::new(),
            narrowed: HashSet::new(),
            narrowed_class: HashMap::new(),
            narrowed_union: HashMap::new(),
            moved_nodes: HashSet::new(),
            borrows: HashSet::new(),
            fn_values: HashMap::new(),
            unclear_params: HashMap::new(),
            lambda_captures: HashMap::new(),
            callables: None,
            recursive_fns: HashSet::new(),
            rebound_params: HashMap::new(),
            user_exceptions: Vec::new(),
            dyn_classes: HashSet::new(),
            shared: HashSet::new(),
            has_any_type: false,
            python_watch: HashMap::new(),
            has_python,
            own_numpy,
            effects: Default::default(),
            same_objects: Vec::new(),
            class_descendants: HashMap::new(),
            class_bases: HashMap::new(),
            protocols: HashMap::new(),
            protocol_impls: HashMap::new(),
            imports: ImportInfo::default(),
            crate_deps: Vec::new(),
            has_toplevel_stmts: false,
            toplevel_vars: HashSet::new(),
            operator_calls: HashMap::new(),
            property_reads: HashMap::new(),
            operator_stmts: HashMap::new(),
            apart_args: HashSet::new(),
            direct_lambdas: HashMap::new(),
            stmts_before: HashMap::new(),
            in_place_calls: Vec::new(),
            with_self: HashSet::new(),
            formats: HashMap::new(),
        },
        fn_defs: HashMap::new(),
        item_args: HashSet::new(),
        is_direct: None,
        mixes: false,
        fn_state: HashMap::new(),
        lambda_spans: HashMap::new(),
        diags: Vec::new(),
        cur_fn_id: TOPLEVEL_ID,
        cur_fn_key: None,
        cur_class: None,
        cur_locals: HashMap::new(),
        globals: HashMap::new(),
        global_spans: HashMap::new(),
        cur_local_spans: HashMap::new(),
        cur_params: HashMap::new(),
        cur_narrowed: HashSet::new(),
        cur_loops: Vec::new(),
        last_loop: Default::default(),
        lost_facts: Vec::new(),
        known_types: HashMap::new(),
        has_any_length: false,
        has_any_type: has_python,
        has_python,
        next_synthetic: 1 << 31,
        rest_params: HashMap::new(),
        named_rest_params: HashMap::new(),
        named_rest: HashSet::new(),
        cur_except_depth: 0,
        cur_type_params: HashSet::new(),
        cur_type_param_bounds: HashMap::new(),
        cur_is_async: false,
        cur_yield_ty: None,
        cur_ret_ty: Type::None,
        cur_ret_annotated: true,
        cur_saw_return_value: false,
        pending_numbers: Vec::new(),
        changes: Changes::find(program),
        set_by_functions: set_by_functions(program),
        narrowed_field: false,
        wide_types: HashMap::new(),
        wanted_result: None,
        pending_defaults: Vec::new(),
        widened_fns: widened.clone(),
        none_first: none_first.clone(),
        found_none_first: HashMap::new(),
        property_names: crate::constants::functions(program)
            .filter_map(|f| [GET, CLASS_GET].iter().find_map(|p| f.name.strip_prefix(p)))
            .map(str::to_string)
            .collect(),
        failed_fns: HashSet::new(),
        nested_errors: 0,
        found_fields: HashMap::new(),
        given_types: Vec::new(),
    };

    checker.collect_imports();
    checker.register_enums();
    checker.collect_classes();
    checker.collect_enums();
    checker.check_class_cycles();
    checker.collect_functions();
    checker.compute_protocol_impls();
    checker.box_recursive_enums();
    checker.check_method_overrides();
    checker.collect_toplevel_vars();

    // Check functions & methods in DFS callee-before-caller order. Top-level code comes first if
    // it gives variables their types that functions use.
    let shares = checker.typed.toplevel_vars.iter().any(|n| is_global(n));
    if !shares {
        checker.check_class_field_defaults();
        checker.check_functions();
    }

    // Check top-level statements.
    let top_stmts: Vec<&Stmt> = program
        .items
        .iter()
        .filter_map(|it| match it {
            TopItem::Stmt(s) => Some(s),
            _ => None,
        })
        .collect();
    if !top_stmts.is_empty() {
        checker.typed.has_toplevel_stmts = true;
        checker.cur_fn_id = TOPLEVEL_ID;
        checker.cur_fn_key = None;
        checker.cur_class = None;
        checker.cur_locals = HashMap::new();
        checker.cur_local_spans = HashMap::new();
        checker.cur_params = HashMap::new();
        checker.cur_narrowed = HashSet::new();
        checker.cur_ret_ty = Type::None;
        checker.cur_ret_annotated = true;
        checker.cur_saw_return_value = false;

        let (errors, _) = checker.start_fn_errors();
        for s in top_stmts {
            checker.check_stmt(s);
        }
        checker.end_fn_errors(TOPLEVEL_ID, (errors, 0));
        if shares {
            checker.check_class_field_defaults();
            checker.check_functions();
        }
        checker.finalize_locals(TOPLEVEL_ID);
    }
    checker.finalize_globals();
    checker
}

fn finish(mut checker: Checker) -> (Result<Typed, Vec<Diagnostic>>, HashSet<NodeId>) {
    // Deep-resolve every node type and signature type.
    let resolved_nodes: HashMap<NodeId, Type> = checker
        .typed
        .node_types
        .iter()
        .map(|(k, v)| (*k, checker.store.deep_resolve(v)))
        .collect();
    checker.typed.node_types = resolved_nodes;
    for ty in checker.typed.arg_types.values_mut() {
        *ty = checker.store.deep_resolve(ty);
    }

    checker.typed.has_any_type = checker.has_any_type;
    for sig in checker.typed.func_sigs.values_mut() {
        sig.ret = checker.store.deep_resolve(&sig.ret);
        for p in &mut sig.params {
            p.ty = checker.store.deep_resolve(&p.ty);
        }
    }

    for locals in checker.typed.locals.values_mut() {
        for v in locals.values_mut() {
            *v = checker.store.deep_resolve(v);
        }
    }

    for caps in checker.typed.lambda_captures.values_mut() {
        for (_, ty) in caps.iter_mut() {
            *ty = checker.store.deep_resolve(ty);
        }
    }

    // Every lambda needs known parameter & return types. Skip this if something else already
    // failed, since that is usually the cause.
    if checker.diags.is_empty() {
        for (nid, span) in &checker.lambda_spans {
            if let Some(ty) = checker.typed.node_types.get(nid) {
                if ty.has_unresolved_var() {
                    checker.diags.push(Diagnostic::new(
                        "cannot infer parameter types for `lambda`; add a type annotation or pass to a typed `Callable`",
                        *span,
                    ));
                }
            }
        }
    }

    if checker.diags.is_empty() {
        (Ok(checker.typed), HashSet::new())
    } else {
        // Without an `isinstance` or a known field, checking again changes nothing.
        let failed = if checker.typed.narrowed_class.is_empty()
            && checker.wide_types.is_empty()
            && !checker.narrowed_field
        {
            HashSet::new()
        } else {
            checker.failed_fns
        };
        (Err(checker.diags), failed)
    }
}

impl<'a> Checker<'a> {
    fn check_functions(&mut self) {
        // Those that set a shared variable come first, as others may read it.
        let sets = |f: &FnDef| !crate::ast::global_names(&f.body).is_empty();
        // Those inside others come last, as they get the types of variables from those.
        let mut keys: Vec<(bool, bool, u32, String)> =
            self.fn_defs.iter().map(|(k, f)| (is_inner(k), !sets(f), f.id.0, k.clone())).collect();
        keys.sort();
        for (_, _, _, k) in keys {
            self.ensure_checked(&k, Span::dummy());
        }
    }

    pub(super) fn start_fn_errors(&mut self) -> (usize, usize) {
        (self.diags.len(), std::mem::take(&mut self.nested_errors))
    }

    /// Notes whether the function `id` itself had errors since `start_fn_errors`.
    pub(super) fn end_fn_errors(&mut self, id: NodeId, (start, nested): (usize, usize)) {
        let errors = self.diags.len() - start;
        if errors > self.nested_errors {
            self.failed_fns.insert(id);
        }
        self.nested_errors = nested + errors;
    }

    /// Checks an expression whose value is stored somewhere, such as in a variable or a list.
    pub(super) fn check_stored(&mut self, expr: &Expr, expected: Option<&Type>) -> Type {
        let ty = self.check_expr(expr, expected, false);
        let is_open = expected
            .map(|t| self.store.deep_resolve(t))
            .is_none_or(|t| matches!(t, Type::Var(_) | Type::Unknown));
        if is_open && self.widened_fns.contains(&self.cur_fn_id) {
            if let Some((declared, _)) = self.typed.narrowed_class.remove(&expr.id) {
                return self.record_type(expr.id, declared);
            }
            if let Some(declared) = self.wide_types.remove(&expr.id) {
                self.typed.narrowed_union.remove(&expr.id);
                return self.record_type(expr.id, declared);
            }
            // `cur = self.head` can be meant to become None later, even if it isn't now.
            if matches!(expr.kind, ExprKind::Attr { .. }) && self.typed.narrowed.remove(&expr.id) {
                return self.record_type(expr.id, Type::Optional(Box::new(ty)));
            }
        }
        ty
    }
}
