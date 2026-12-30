//! The module `subprocess`: its functions give text or `bytes`, which the arguments of the calls
//! decide. So does the output that its exceptions have.

use crate::ast::*;
use crate::diagnostics::Diagnostic;
use std::collections::{BTreeSet, HashSet};

const RUN: &str = "subprocess__run";
const CHECK_OUTPUT: &str = "subprocess__check_output";
const POPEN: &str = "subprocess__Popen";
const DONE: &str = "subprocess__CompletedProcess";

/// What an output can be.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Output {
    Str,
    Bytes,
    None,
}

/// What the calls give for a placeholder in `std/subprocess.rat`, such as `Out`.
#[derive(Default)]
struct Outputs {
    raised: [BTreeSet<Output>; 2],
    text: [BTreeSet<Output>; 2],
    bytes: [BTreeSet<Output>; 2],
}

const PLACES: [[(&str, &str); 2]; 3] = [
    [("Out", "only_out"), ("Err", "only_err")],
    [("TalkOut", "only_talk_out"), ("TalkErr", "only_talk_err")],
    [("TalkBytesOut", "only_talk_bytes_out"), ("TalkBytesErr", "only_talk_bytes_err")],
];

/// Picks the functions and the types that fit the calls of the program.
pub fn prepare(program: &mut Program) -> Result<(), Vec<Diagnostic>> {
    let is_ours = |i: &TopItem| matches!(i, TopItem::Class(c) if c.name == POPEN);
    if !program.items.iter().any(is_ours) {
        return Ok(());
    }
    let is_module = |i: &TopItem| match i {
        TopItem::Func(f) => f.name.starts_with("subprocess__"),
        TopItem::Class(c) => c.name.starts_with("subprocess__"),
        TopItem::Stmt(Stmt { kind: StmtKind::Assign { target, .. }, .. }) => {
            matches!(&target.kind, ExprKind::Name(n) if n.starts_with("subprocess__"))
        }
        _ => false,
    };
    let mut outputs = Outputs::default();
    let mut diags = Vec::new();
    // `result.check_returncode()` raises too.
    let mut checks_later = false;
    for item in program.items.iter_mut().filter(|i| !is_module(i)) {
        visit(item, &mut |e| checks_later |= matches!(&e.kind, ExprKind::Attr { name, .. } if name == "check_returncode"));
    }
    let mut unread = HashSet::new();
    let top: Vec<Stmt> = program.items.iter().filter_map(|i| if let TopItem::Stmt(s) = i { Some(s.clone()) } else { None }).collect();
    let functions: Vec<&FnDef> = program.items.iter().flat_map(|i| match i {
        TopItem::Func(f) if !crate::modules::is_bundled_name(&f.name) => std::slice::from_ref(f),
        TopItem::Class(c) if !crate::modules::is_bundled_name(&c.name) => &c.methods,
        _ => &[],
    }).collect();
    find_unread(&top, &[], &functions, &mut unread);
    functions.iter().for_each(|f| find_unread(&f.body, &[], &[], &mut unread));
    for item in program.items.iter_mut().filter(|i| !is_module(i)) {
        visit(item, &mut |e| pick(e, checks_later, &unread, &mut outputs, &mut diags));
        types(item, &mut |ann| match &ann.kind {
            // `CompletedProcess[bytes]`
            TypeAnnKind::Generic(n, args) if n == DONE || n == POPEN => {
                let is_bytes = matches!(args.as_slice(), [TypeAnn { kind: TypeAnnKind::Named(a), .. }] if a == "bytes");
                ann.kind = TypeAnnKind::Named(format!("{}{}", n, if is_bytes { "Bytes" } else { "" }));
            }
            _ => {}
        });
    }
    if !diags.is_empty() {
        return Err(diags);
    }
    let all = [(outputs.raised, Output::Str), (outputs.text, Output::Str), (outputs.bytes, Output::Bytes)];
    let mut chosen = Vec::new();
    for (places, (kinds, usual)) in PLACES.iter().zip(all) {
        for ((ty, function), mut kinds) in places.iter().zip(kinds) {
            if kinds.iter().all(|k| *k == Output::None) {
                kinds.insert(usual);
            }
            chosen.push((*ty, *function, kinds));
        }
    }
    for item in program.items.iter_mut().filter(|i| is_module(i)) {
        types(item, &mut |ann| {
            let TypeAnnKind::Named(n) = &ann.kind else { return };
            let Some((_, _, kinds)) = chosen.iter().find(|(ty, ..)| ty == n) else { return };
            let member = |k: &Output| TypeAnn {
                kind: match k {
                    Output::Str => TypeAnnKind::Named("str".to_string()),
                    Output::Bytes => TypeAnnKind::Named("bytes".to_string()),
                    Output::None => TypeAnnKind::None,
                },
                span: ann.span,
            };
            let mut members: Vec<TypeAnn> = kinds.iter().map(member).collect();
            ann.kind = if members.len() == 1 { members.remove(0).kind } else { TypeAnnKind::Union(members) };
        });
        visit(item, &mut |e| {
            let ExprKind::Name(n) = &mut e.kind else { return };
            let Some((_, _, kinds)) = chosen.iter().find(|(_, function, _)| function == n) else { return };
            let is_talk = n.starts_with("only_talk");
            *n = "subprocess__only".to_string();
            for k in kinds {
                n.push_str(match k {
                    Output::Str => "_str",
                    Output::Bytes => "_bytes",
                    Output::None => "_none",
                });
            }
            // `communicate()` may give more than the program uses.
            if is_talk && !kinds.contains(&Output::None) {
                n.push_str("_else");
            }
        });
    }
    Ok(())
}

/// Picks the function for the call `e`, and notes what it gives.
fn pick(e: &mut Expr, checks_later: bool, unread: &HashSet<(NodeId, usize)>, outputs: &mut Outputs, diags: &mut Vec<Diagnostic>) {
    let id = e.id;
    let ExprKind::Call { callee, args } = &mut e.kind else { return };
    let ExprKind::Name(name) = &mut callee.kind else { return };
    if name == "subprocess__check_call" {
        outputs.raised.iter_mut().for_each(|o| _ = o.insert(Output::None));
        return;
    }
    if !matches!(name.as_str(), RUN | CHECK_OUTPUT | POPEN) {
        return;
    }
    let given = |what: &str| args.iter().find(|a| a.name.as_deref() == Some(what)).map(|a| &a.value.kind);
    let mut is_text = false;
    for option in ["text", "universal_newlines"] {
        match given(option) {
            None | Some(ExprKind::Bool(false) | ExprKind::None) => {}
            Some(ExprKind::Bool(true)) => is_text = true,
            Some(_) => {
                let at = args.iter().find(|a| a.name.as_deref() == Some(option)).map_or(e.span, |a| a.value.span);
                let help = "it decides whether the output is `str` or `bytes`, so Rat has to know it before the program runs";
                diags.push(Diagnostic::new(format!("`{}` has to be `True` or `False` here", option), at).with_help(help));
            }
        }
    }
    is_text |= ["encoding", "errors"].iter().any(|o| !matches!(given(o), None | Some(ExprKind::None)));
    let is_pipe = |value: Option<&ExprKind>| match value {
        None | Some(ExprKind::None) => Some(false),
        Some(ExprKind::Name(n)) if n == "subprocess__PIPE" => Some(true),
        // An open file, `DEVNULL` or `STDOUT`.
        Some(ExprKind::Name(n)) if n.starts_with("subprocess__") => Some(false),
        Some(ExprKind::Name(_) | ExprKind::IfElse { .. }) => None,
        Some(_) => Some(false),
    };
    let everything = match given("capture_output") {
        None | Some(ExprKind::Bool(false)) => Some(false),
        Some(ExprKind::Bool(true)) => Some(true),
        Some(_) => None,
    };
    let captured = |what: &str| match (everything, is_pipe(given(what))) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    };
    let out = if name == CHECK_OUTPUT { Some(true) } else { captured("stdout") };
    let found = [out, captured("stderr")];
    // Without any output or input, nobody can see a difference.
    let shows = found.iter().any(|f| *f != Some(false))
        || !matches!(given("input"), None | Some(ExprKind::None))
        || is_pipe(given("stdin")) != Some(false);
    let is_bytes = !is_text && shows;
    let raises = name == CHECK_OUTPUT
        || name == RUN && (checks_later || !matches!(given("check"), None | Some(ExprKind::Bool(false))));
    let note = |i: usize, place: &mut BTreeSet<Output>| {
        if found[i] != Some(false) {
            place.insert(if is_bytes { Output::Bytes } else { Output::Str });
        }
        if found[i] != Some(true) {
            place.insert(Output::None);
        }
    };
    if raises {
        outputs.raised.iter_mut().enumerate().for_each(|(i, place)| note(i, place));
    }
    if name == POPEN {
        let places = if is_bytes { &mut outputs.bytes } else { &mut outputs.text };
        for (i, place) in places.iter_mut().enumerate().filter(|(i, _)| !unread.contains(&(id, *i))) {
            note(i, place);
        }
    }
    if is_bytes {
        name.push_str(if name == POPEN { "Bytes" } else { "_bytes" });
    }
}

/// Finds the calls of `Popen` whose program never uses the first or the second value that
/// `communicate()` gives. `after` has what runs after `stmts`, and `functions` may use its variables.
fn find_unread(stmts: &[Stmt], after: &[&[Stmt]], functions: &[&FnDef], out: &mut HashSet<(NodeId, usize)>) {
    let popen = |e: &Expr| match &e.kind {
        ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(n) if n == POPEN) => Some(e.id),
        _ => None,
    };
    for (i, s) in stmts.iter().enumerate() {
        // The start of a loop runs after its end, and an `except` after its `try`.
        let runs_more = matches!(s.kind, StmtKind::While { .. } | StmtKind::For { .. } | StmtKind::Try { .. });
        let rest: Vec<&[Stmt]> = std::iter::once(&stmts[if runs_more { i } else { i + 1 }..]).chain(after.iter().copied()).collect();
        s.blocks().into_iter().for_each(|b| find_unread(b, &rest, functions, out));
        let (name, id, body): (_, _, &[Stmt]) = match &s.kind {
            StmtKind::Expr(e) => {
                out.extend(popen(e).into_iter().flat_map(|id| [(id, 0), (id, 1)]));
                continue;
            }
            StmtKind::Assign { target: Expr { kind: ExprKind::Name(n), .. }, value, .. } => (n, popen(value), &[]),
            StmtKind::With { ctx_expr, var: Some((n, ..)), body, .. } => (n, popen(ctx_expr), body),
            _ => continue,
        };
        let Some(id) = id else { continue };
        let is_next = |s: &Stmt| matches!(&s.kind, StmtKind::Assign { target, .. } if matches!(&target.kind, ExprKind::Name(n) if n == name));
        let mut used = [false; 2];
        body.iter().chain(rest.iter().copied().flatten()).take_while(|s| !is_next(s)).for_each(|s| find_reads(s, name, &mut used));
        for f in functions {
            let mut is_own = f.params.iter().any(|p| p.name == *name);
            f.body.iter().for_each(|s| crate::constants::assigned_names(s, &mut |n| is_own |= n == name));
            if !is_own {
                f.body.iter().for_each(|s| find_reads(s, name, &mut used));
            }
        }
        out.extend((0..2).filter(|i| !used[*i]).map(|i| (id, i)));
    }
}

/// Which of the two values of `name.communicate()` can `s` use?
fn find_reads(s: &Stmt, name: &str, used: &mut [bool; 2]) {
    let is_name = |e: &Expr| matches!(&e.kind, ExprKind::Name(n) if n == name);
    let is_talk = |e: &Expr| match &e.kind {
        ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Attr { value, name } if name == "communicate" && is_name(value)),
        _ => false,
    };
    match &s.kind {
        StmtKind::Expr(e) if is_talk(e) => return,
        // `out, _ = p.communicate()`
        StmtKind::Assign { target: Expr { kind: ExprKind::Tuple(parts), .. }, value, .. } if is_talk(value) && parts.len() == 2 => {
            for (used, part) in used.iter_mut().zip(parts) {
                *used |= !matches!(&part.kind, ExprKind::Name(n) if n == "_");
            }
            return;
        }
        _ => {}
    }
    for e in s.own_exprs() {
        // `p.communicate()[0]`, and any use of `name` but `name.something`.
        let (mut all, mut plain, mut talks, mut items) = (0, 0, 0, 0);
        e.walk(&mut |e| {
            all += is_name(e) as usize;
            talks += is_talk(e) as usize;
            match &e.kind {
                ExprKind::Attr { value, .. } => plain += is_name(value) as usize,
                ExprKind::Index { value, index } if is_talk(value) => {
                    if let ExprKind::Int(i @ (0 | 1)) = index.kind {
                        used[i as usize] = true;
                        items += 1;
                    }
                }
                _ => {}
            }
        });
        if all > plain || talks > items {
            *used = [true; 2];
        }
    }
    s.blocks().into_iter().flatten().for_each(|s| find_reads(s, name, used));
}

/// Calls `f` with every expression, inner ones first.
pub fn visit(item: &mut TopItem, f: &mut dyn FnMut(&mut Expr)) {
    fn in_expr(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
        e.children_mut().into_iter().for_each(|c| in_expr(c, f));
        f(e);
    }
    fn in_block(stmts: &mut [Stmt], f: &mut dyn FnMut(&mut Expr)) {
        for s in stmts {
            s.own_exprs_mut().into_iter().for_each(|e| in_expr(e, f));
            s.blocks_mut().into_iter().for_each(|b| in_block(b, f));
        }
    }
    let mut in_fn = |d: &mut FnDef| {
        d.params.iter_mut().filter_map(|p| p.default.as_mut()).for_each(|e| in_expr(e, f));
        in_block(&mut d.body, f);
    };
    match item {
        TopItem::Func(d) => in_fn(d),
        TopItem::Class(c) => {
            c.methods.iter_mut().for_each(&mut in_fn);
            c.fields.iter_mut().filter_map(|d| d.default.as_mut()).for_each(|e| in_expr(e, f));
        }
        TopItem::Enum(e) => e.methods.iter_mut().for_each(in_fn),
        TopItem::Stmt(s) => in_block(std::slice::from_mut(s), f),
        _ => {}
    }
}

/// Calls `f` with a type and the ones inside it.
pub fn types_in(ann: &mut TypeAnn, f: &mut dyn FnMut(&mut TypeAnn)) {
    f(ann);
    match &mut ann.kind {
        TypeAnnKind::Generic(_, parts) | TypeAnnKind::Union(parts) | TypeAnnKind::ParamList(parts) => {
            parts.iter_mut().for_each(|p| types_in(p, f));
        }
        _ => {}
    }
}

/// Calls `f` with every type that the program writes, outer ones first.
pub fn types(item: &mut TopItem, f: &mut dyn FnMut(&mut TypeAnn)) {
    fn in_block(stmts: &mut [Stmt], f: &mut dyn FnMut(&mut TypeAnn)) {
        for s in stmts {
            if let StmtKind::Assign { ann: Some(ann), .. } | StmtKind::Declare(_, ann, _) = &mut s.kind {
                types_in(ann, f);
            }
            s.blocks_mut().into_iter().for_each(|b| in_block(b, f));
        }
    }
    let mut in_fn = |d: &mut FnDef| {
        d.params.iter_mut().filter_map(|p| p.ann.as_mut()).chain(&mut d.ret_ann).for_each(|a| types_in(a, f));
        in_block(&mut d.body, f);
    };
    match item {
        TopItem::Func(d) => in_fn(d),
        TopItem::Class(c) => {
            c.methods.iter_mut().for_each(&mut in_fn);
            c.fields.iter_mut().for_each(|d| types_in(&mut d.ann, f));
        }
        TopItem::Enum(e) => e.methods.iter_mut().for_each(in_fn),
        TopItem::Stmt(s) => in_block(std::slice::from_mut(s), f),
        _ => {}
    }
}
