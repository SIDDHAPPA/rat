use crate::format_spec::FormatSpec;
use crate::ast::*;
use crate::check::builtins::is_mutating_builtin_method;
use crate::check::calls::changed_places;
use crate::check::shared::Writes;
use crate::check::builtins::BINARY;
use crate::check::bytes_methods::{bytes_function, bytes_method, is_binary_mode, FROM_BYTES, FROM_HEX, TO_BYTES};
use crate::check::text_methods::{text_method, Arg};
use crate::check::{AttrKind, CallKind, FormatPart, ParamMode};
use crate::codegen::giving::{is_super_init_key, version_suffix};
use crate::codegen::big;
use crate::codegen::raising::RETURNS_ERR;
use crate::codegen::{Codegen, FnCtx, SHARED_OBJECT};
use crate::constants::constant_read;
use crate::check::bytes_methods::{SQL_AS, SQL_ONE, SQL_PARAMS, SQL_ROWS};
use crate::parser::{AT_LEAST, COLUMNS, EXACTLY, EXCEPTION, FOLD, FORMAT, JSON_DUMPS, JSON_LOADS, MERGE, NO_NAMES, NUMBER, SET_SLICE, TYPE_NAME, TYPE_SHOWN, UNPACK};
use crate::nest::is_shared;
use crate::parser::YIELD;
use crate::scope::is_global;
use crate::types::{big_ints, escape_rust_ident, escape_rust_type_name, Type};
use std::collections::HashSet;

/// Takes a shared variable to change it. Nothing can read it until that is dropped.
const CHANGE: &str = ".change()";

impl<'a> Codegen<'a> {
    pub fn emit_place_name(&mut self, name: &str, ctx: &FnCtx) -> String {
        let rname = escape_rust_ident(name);
        if name == "self" && ctx.has_self {
            return "(*self)".to_string();
        }
        if let Some(place) = self.borrowed.get(name).or_else(|| self.stored_params.get(name)) {
            return place.clone();
        }
        if is_global(name) {
            if let Some((before, _)) = self.before_read.take_if(|(_, n)| n == name) {
                return format!("(*{{ {} {}.get() }})", before, rname);
            }
            return format!("(*{}.get())", rname);
        }
        match ctx.param_modes.get(name) {
            Some(ParamMode::Borrow | ParamMode::BorrowMut) => format!("(*{})", rname),
            _ => rname,
        }
    }

    /// The variable `name`, to be changed in place.
    pub fn emit_mut_place_name(&mut self, name: &str, ctx: &FnCtx) -> String {
        match is_global(name) {
            true => format!("(*{}{})", escape_rust_ident(name), CHANGE),
            false => self.emit_place_name(name, ctx),
        }
    }

    /// Can the value of the name with this id be moved, because nothing reads it later?
    fn is_last_use(&self, id: &NodeId) -> bool {
        !self.debugs && self.typed.moved_nodes.contains(id)
    }

    /// Takes the value out of a global variable, which can be used again right after it.
    fn take_global(place: &str) -> String {
        format!("{{ let __rat_v = std::mem::take({}); __rat_v }}", place)
    }

    /// Where a new value of the variable `name` goes.
    pub fn bind_place(&self, name: &str) -> String {
        let rname = escape_rust_ident(name);
        if self.rebound_params.contains(name) || is_global(name) {
            format!("*{}.slot()", rname)
        } else {
            rname
        }
    }

    pub fn wrap_some(&self, val: String, inner: &Type) -> String {
        if self.typed.is_boxed(inner) {
            format!("Some(std::boxed::Box::new({}))", val)
        } else {
            format!("Some({})", val)
        }
    }

    /// The place `p` of a variable or field, seen as what `is not None` and `isinstance` say it is.
    pub fn narrowed_place(&self, expr: &Expr, p: String, mutable: bool) -> String {
        let class = self.typed.narrowed_class.get(&expr.id);
        let mut p = p;
        if self.typed.narrowed.contains(&expr.id) {
            let node_ty = self.typed.node_types.get(&expr.id);
            let whole = self.typed.narrowed_union.get(&expr.id).map(|(t, _)| t);
            let ty = whole.or(class.map(|(t, _)| t)).or(node_ty).unwrap_or(&Type::Unknown);
            // Generic code holds a `T | None` field without a box.
            let is_boxed = self.typed.is_boxed(ty)
                && !matches!(self.declared_field(expr), Some(Type::Optional(t)) if matches!(**t, Type::Param(_)));
            let deref = if is_boxed { "**" } else { "*" };
            let get = if mutable { "as_mut" } else { "as_ref" };
            p = if matches!(expr.kind, ExprKind::Attr { .. }) {
                format!("({}rat_not_none(({}).{}()))", deref, p, get)
            } else {
                format!("({}({}).{}().unwrap())", deref, p, get)
            };
        }
        if let Some((_, member)) = self.typed.narrowed_union.get(&expr.id) {
            let get = if mutable { "mut" } else { "get" };
            p = format!("(*({}).{}_{}())", p, get, &member.variant()["RatUnion::V_".len()..]);
        }
        if let Some((_, c)) = class {
            let suffix = if mutable { "_mut" } else { "" };
            let name = match self.typed.classes.contains_key(c) {
                true => escape_rust_type_name(c),
                false => c.clone(),
            };
            p = format!("(*({}).__rat_as_{}{}())", p, name, suffix);
        }
        p
    }

    fn is_narrowed(&self, expr: &Expr) -> bool {
        if self.lent_raw == Some(expr.id) {
            return false;
        }
        self.typed.narrowed.contains(&expr.id) || self.typed.is_specific(&expr.id)
    }

    pub fn emit_place(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if let Some(name) = constant_read(expr) {
            return format!("(*{}())", constant_getter(name));
        }
        if let Some(tmp) = self.ready_args.get(&expr.id) {
            return tmp.clone();
        }
        match &expr.kind {
            ExprKind::Name(n) => {
                match self.typed.attr_info.get(&expr.id) {
                    Some(AttrKind::MathConst(mc)) => return math_const_rust(mc).to_string(),
                    Some(AttrKind::SysArgv) => return "rat_sys_argv()".to_string(),
                    _ => {}
                }
                let p = self.emit_place_name(n, ctx);
                self.narrowed_place(expr, p, false)
            }
            ExprKind::Attr { value, name } => {
                if let Some(AttrKind::MathConst(mc)) = self.typed.attr_info.get(&expr.id) {
                    return math_const_rust(mc).to_string();
                }
                if let Some(AttrKind::SysArgv) = self.typed.attr_info.get(&expr.id) {
                    return "rat_sys_argv()".to_string();
                }
                if let Some(AttrKind::EnumUnitVariant { enum_name, variant }) =
                    self.typed.attr_info.get(&expr.id)
                {
                    return format!(
                        "{}::{}",
                        escape_rust_type_name(enum_name),
                        escape_rust_ident(variant)
                    );
                }
                let is_self_base = ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_dyn = !is_self_base
                    && matches!(&vt, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let base = match self.is_shared_object(value) {
                    true => self.shared_object(value, ctx),
                    false => self.emit_place(value, ctx),
                };
                let p = if is_dyn {
                    format!("(*({}).__rat_get_{}())", base, name)
                } else {
                    format!("{}.{}", base, escape_rust_ident(name))
                };
                self.narrowed_place(expr, p, false)
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_text_key = self.text_key(value, index);
                let before = self.before_read.take();
                let idx = match is_text_key {
                    true => self.emit_ref(index, ctx),
                    false => self.emit_expr_val(index, ctx),
                };
                self.before_read = before;
                let is_later = is_place_expr(value) && !self.is_repeatable(index) && !matches!(vt, Type::Tuple(_));
                if is_later && !self.leaves_place(value, index) {
                    return self.emit_item_after(expr, value, index, idx, ctx);
                }
                // The list is only needed until the item is found.
                let during = self.changes_in(index);
                let outer = std::mem::replace(&mut self.during, during);
                let place = match vt {
                    Type::List(_) => {
                        let base = self.emit_ref(value, ctx);
                        let function = if is_tuple_list(value) { "rat_tuple_at" } else { "rat_at" };
                        format!("(*{})", self.emit_checked(expr.id, function, &format!("{}, {}", base, only_read(idx))))
                    }
                    Type::Dict(_, _) => {
                        let base = self.emit_ref(value, ctx);
                        let args = match is_text_key {
                            true => format!("{}, {}", base, idx),
                            false => format!("{}, &({})", base, idx),
                        };
                        format!("(*{})", self.emit_checked(expr.id, "rat_dict_ref", &args))
                    }
                    Type::Bytes => format!("rat_bytes_at({}, {})", self.emit_ref(value, ctx), idx),
                    Type::Str => {
                        let base = self.emit_ref(value, ctx);
                        self.emit_checked(expr.id, "rat_str_at", &format!("{}, {}", base, idx))
                    }
                    Type::Tuple(ts) => {
                        let base = self.emit_place(value, ctx);
                        if let Some(i) = literal_index(index) {
                            format!("{}.{}", base, tuple_position(i, ts.len()))
                        } else {
                            format!("{}.0", base)
                        }
                    }
                    _ => self.emit_expr_val(expr, ctx),
                };
                self.during = outer;
                place
            }
            ExprKind::Call { callee, args } => match self.emit_global_slot(expr, callee, args, ctx) {
                Some(place) => place,
                None => self.emit_expr_val(expr, ctx),
            },
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    /// `d.slot(key)` for a `defaultdict` in a global variable, where the result is only read. The
    /// variable is given back before that, so other parts of the statement can read it too.
    fn emit_global_slot(&mut self, expr: &Expr, callee: &Expr, args: &[CallArg], ctx: &FnCtx) -> Option<String> {
        let is_slot = matches!(
            self.typed.call_info.get(&expr.id).map(|c| &c.kind),
            Some(CallKind::ClassMethod { class_name, method })
                if method == "slot" && class_name == "collections__defaultdict"
        );
        let root = self.typed.place_root(expr).filter(|r| is_slot && is_global(r))?.to_string();
        let (ExprKind::Attr { value: object, .. }, [key]) = (&callee.kind, args) else { return None };
        let outer = self.before_read.take();
        let changed = HashSet::from([object.id]);
        let (ready, call) = self.emit_ready_call(expr.id, callee, args, &changed, ctx);
        let mut before = format!("{{ {}{}; }}", ready, call);
        // Changing it copies the dict if anything else still reads that.
        if matches!(self.node_type(object), Type::GenericClass(_, ts) if ts[0] == self.node_type(&key.value)) {
            let key = self.emit_ref(&key.value, ctx);
            before = format!("if !{}.data.contains_key({}) {}", self.emit_place(object, ctx), key, before);
        }
        let outer = outer.map(|(b, _)| b).unwrap_or_default();
        self.before_read = Some((format!("{} {}", before, outer), root));
        let place = self.emit_place(object, ctx);
        Some(match self.before_read.take() {
            Some((before, _)) => format!("{{ {} ({}).clone() }}", before, place),
            None => place,
        })
    }

    /// Is `index` a text that exists already, so that looking for it in the dict `value` needs
    /// no copy?
    fn text_key(&self, value: &Expr, index: &Expr) -> bool {
        matches!(self.node_type(value), Type::Dict(k, _) if *k == Type::Str)
            && matches!(index.kind, ExprKind::Name(_) | ExprKind::Str(_))
            && self.node_type(index) == Type::Str
    }

    /// `value[index]`, where working out `index` runs code that can change `value`.
    fn emit_item_after(&mut self, expr: &Expr, value: &Expr, index: &Expr, idx: String, ctx: &FnCtx) -> String {
        let mut lets = String::new();
        let object = self.object_first(value, &[index], ctx);
        if let Some((_, tmp, v)) = &object {
            lets.push_str(&format!("let {} = {}; ", tmp, v));
        }
        let later = [CallArg { name: None, value: index.clone(), span: index.span }];
        let is_kept = match self.typed.shared_part(value) {
            Some((_, _, field)) => !self.replaced_by(&later).contains(&field.to_string()),
            None => self.keeps_object(value, &later) || !self.is_touched(value, later.iter()),
        };
        // Calls in `value` run before those in `index`.
        let is_replaced = root_name(value).is_some_and(|r| is_global(r) && self.replaced_by(&later).iter().any(|n| *n == r));
        let is_kept = is_kept && !is_replaced && self.is_repeatable(value);
        let at = self.fresh_tmp();
        let base = match is_kept {
            true => {
                lets.push_str(&format!("let {} = {}; ", at, idx));
                self.emit_ref(value, ctx)
            }
            false => {
                // The index gives the variable another list, and this is about the old one.
                let old = self.fresh_tmp();
                let v = self.emit_ref(value, ctx);
                lets.push_str(&format!("let {} = ({}).clone(); let {} = {}; ", old, v, at, idx));
                format!("&{}", old)
            }
        };
        if let Some((id, ..)) = object {
            self.ready_args.remove(&id);
        }
        let item = match self.node_type(value) {
            Type::Dict(_, _) => self.emit_checked(expr.id, "rat_dict_ref", &format!("{}, &({})", base, at)),
            Type::Bytes => return format!("{{ {}rat_bytes_at({}, {}) }}", lets, base, at),
            Type::Str => return format!("{{ {}{} }}", lets, self.emit_checked(expr.id, "rat_str_at", &format!("{}, {}", base, at))),
            _ => {
                let function = if is_tuple_list(value) { "rat_tuple_at" } else { "rat_at" };
                self.emit_checked(expr.id, function, &format!("{}, {}", base, only_read(at)))
            }
        };
        let item_tmp = self.fresh_tmp();
        format!("{{ {}let {} = (*{}).clone(); {} }}", lets, item_tmp, item, item_tmp)
    }

    /// What code that runs while `e` is worked out may change in shared objects.
    pub fn changes_in(&self, e: &Expr) -> Writes {
        let mut out = Writes::default();
        if !self.typed.shared.is_empty() {
            self.typed.effects.during(self.typed, e, &mut out);
        }
        out
    }

    /// Can the place `e` get another value, or be gone, while a reference to it is in use?
    fn may_change(&self, e: &Expr) -> bool {
        let mut at = e;
        while let Some((object, class, field)) = self.typed.shared_part(at).filter(|_| !self.during.is_empty()) {
            if self.during.fields.contains(&(class.to_string(), field.to_string())) {
                return true;
            }
            at = object;
        }
        false
    }

    /// Is `e` an object that other variables can have too?
    pub fn is_shared_object(&self, e: &Expr) -> bool {
        self.typed.is_handle_expr(e)
    }

    /// The shared object `e`, which exists for as long as its parts are used.
    pub fn shared_object(&mut self, e: &Expr, ctx: &FnCtx) -> String {
        let p = self.emit_place(e, ctx);
        match is_place_expr(e) && self.may_change(e) {
            true => format!("({}).clone()", p),
            false => p,
        }
    }

    /// The enum for "this class or a subclass" when `expr` is `self` in a class that has
    /// subclasses. There `self` is a plain struct, while every other value is the enum.
    fn self_enum(&self, expr: &Expr, ctx: &FnCtx) -> Option<String> {
        if !ctx.has_self || !matches!(&expr.kind, ExprKind::Name(n) if n == "self") {
            return None;
        }
        match self.typed.node_types.get(&expr.id) {
            Some(Type::Class(c)) if self.typed.dyn_classes.contains(c) => {
                Some(format!("{}Dyn", escape_rust_type_name(c)))
            }
            _ => None,
        }
    }

    /// A reference for calling a method on `expr`.
    fn emit_receiver(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if self.self_enum(expr, ctx).is_some() {
            "&(*self)".to_string()
        } else {
            self.emit_ref(expr, ctx)
        }
    }

    pub fn emit_ref(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if let Some(e) = self.self_enum(expr, ctx) {
            return format!("&({}::from((*self).clone()))", e);
        }
        if is_place_expr(expr)
            && !self.typed.fn_values.contains_key(&expr.id)
            && !self.gives_unboxed(expr)
        {
            let p = self.emit_place(expr, ctx);
            match self.may_change(expr) {
                true => format!("&(({}).clone())", p),
                false => format!("&({})", p),
            }
        } else if let (ExprKind::Str(s), Type::Str) = (&expr.kind, self.node_type(expr)) {
            // Made once, not each time the program gets here.
            format!("(rat_text!({:?}))", s)
        } else if let ExprKind::Bytes(b) = &expr.kind {
            format!("({})", bytes_literal(b))
        } else {
            let v = self.emit_expr_val(expr, ctx);
            format!("&({})", v)
        }
    }

    pub fn emit_mut_ref(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        match &expr.kind {
            ExprKind::Call { .. }
                if self.typed.returned_receiver(expr).is_some()
                    && self.typed.place_root(expr).is_some() =>
            {
                let mut temps = Vec::new();
                let place = self.emit_mut_place_with_temps(expr, ctx, &mut temps);
                format!("{{ {}&mut {} }}", join_lets(temps), place)
            }
            ExprKind::Name(n) => {
                let rname = escape_rust_ident(n);
                let base_place = self.emit_mut_place_name(n, ctx);
                if self.is_narrowed(expr) {
                    format!("&mut {}", self.narrowed_place(expr, base_place, true))
                } else if n == "self" && ctx.has_self {
                    "self".to_string()
                } else if ctx.param_modes.get(n) == Some(&ParamMode::BorrowMut) {
                    if ctx.is_async || self.rebound_params.contains(n) {
                        format!("&mut *{}", rname)
                    } else {
                        rname
                    }
                } else {
                    format!("&mut {}", base_place)
                }
            }
            ExprKind::Attr { value, name } => {
                let is_self_base = ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self");
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let is_dyn = !is_self_base
                    && matches!(&vt, Type::Class(cn) if self.typed.dyn_classes.contains(cn));
                let base = match &value.kind {
                    _ if self.is_shared_object(value) => {
                        format!("{}.rat_mut()", self.shared_object(value, ctx))
                    }
                    ExprKind::Name(n) if !self.is_narrowed(value) && !is_global(n) => {
                        self.emit_place(value, ctx)
                    }
                    _ => format!("(*({}))", self.emit_mut_ref(value, ctx)),
                };
                let field = if is_dyn {
                    format!("({}).__rat_get_{}_mut()", base, name)
                } else {
                    format!("&mut {}.{}", base, escape_rust_ident(name))
                };
                if self.is_narrowed(expr) {
                    format!("&mut {}", self.narrowed_place(expr, format!("(*{})", field), true))
                } else {
                    field
                }
            }
            ExprKind::Index { value, index } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                if let (Type::Tuple(ts), Some(i)) = (&vt, literal_index(index)) {
                    let base = self.emit_mut_ref(value, ctx);
                    return format!("&mut (*({})).{}", base, tuple_position(i, ts.len()));
                }
                let is_text_key = self.text_key(value, index);
                let idx = match is_text_key {
                    true => self.emit_ref(index, ctx),
                    false => self.emit_expr_val(index, ctx),
                };
                let base_mut = self.emit_mut_ref(value, ctx);
                // `xs[len(xs) - 1]`: finish reading `xs` before borrowing it mutably.
                let is_simple = index.children().is_empty();
                let (pre, idx) = if is_simple {
                    (String::new(), idx)
                } else {
                    let t = self.fresh_tmp();
                    (format!("let {} = {}; ", t, idx), t)
                };
                let place = match vt {
                    Type::Dict(_, _) => {
                        let args = match is_text_key {
                            true => format!("{}, {}", base_mut, idx),
                            false => format!("{}, &({})", base_mut, idx),
                        };
                        self.emit_checked(expr.id, "rat_dict_mut", &args)
                    }
                    _ => {
                        let args = format!("{}, {}", base_mut, idx);
                        self.emit_checked(expr.id, "rat_at_mut", &args)
                    }
                };
                if is_simple {
                    place
                } else {
                    format!("{{ {}{} }}", pre, place)
                }
            }
            _ => {
                let v = self.emit_expr_val(expr, ctx);
                format!("&mut ({})", v)
            }
        }
    }

    /// A reference to `e` as an `Any`. If nothing can change a variable meanwhile (`is_calm`), one
    /// of the function needs no copy.
    fn emit_any_arg(&mut self, e: &Expr, is_calm: bool, ctx: &FnCtx) -> String {
        if self.node_type(e) != Type::Any || !is_place_expr(e) || self.typed.is_specific(&e.id) {
            return format!("&({})", self.emit_value_coerced(e, Some(&Type::Any), ctx));
        }
        let place = self.emit_ref(e, ctx);
        // The name alone: a call would lock something until the end of the statement.
        let name = place.trim_matches(['&', '*', '(', ')', ' ']);
        if is_calm && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return format!("&*({})", place);
        }
        format!("&({}).clone()", place)
    }

    pub fn emit_value_coerced(
        &mut self,
        expr: &Expr,
        expected: Option<&Type>,
        ctx: &FnCtx,
    ) -> String {
        let got = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        if let Some(want) = expected {
            if matches!(want, Type::Optional(_)) && matches!(expr.kind, ExprKind::None) {
                return "None".to_string();
            }
            let number = want.not_none();
            if let (Type::Float, ExprKind::Int(v)) = (number, &expr.kind) {
                let lit = format!("({}f64)", *v as f64);
                return self.coerce(lit, &Type::Float, want);
            }
            let v = self.emit_expr_val(expr, ctx);
            return self.coerce(v, &got, want);
        }
        self.emit_expr_val(expr, ctx)
    }

    /// Converts the Rust expression `v` of type `got` where a `want` is needed.
    pub fn coerce(&self, v: String, got: &Type, want: &Type) -> String {
        if got == want {
            return v;
        }
        let is_any = |t: &Type| t.replaced(&|t| (*t == Type::Any).then_some(Type::Unknown)) != *t;
        if *got != Type::Unknown && (is_any(got) || is_any(want)) {
            let value = if *got == Type::Any { v } else { format!("rat_any::<{}>({})", self.rt(got), v) };
            return match want {
                Type::Any => value,
                want => format!("rat_any_to::<{}>(&({}), {:?})", self.rt(want), value, want.display()),
            };
        }
        match (got, want) {
            (Type::None, Type::Optional(_)) => format!("{{ let _ = {}; None }}", v),
            (Type::Optional(g), Type::Optional(w)) => {
                let is_class = |t: &Type| self.typed.is_boxed(t);
                let item = if is_class(g) { "*__rat_x" } else { "__rat_x" };
                let new = self.coerce(item.to_string(), g, w);
                if new == item {
                    v
                } else if is_class(w) {
                    format!("({}).map(|__rat_x| std::boxed::Box::new({}))", v, new)
                } else {
                    format!("({}).map(|__rat_x| {})", v, new)
                }
            }
            (Type::Unknown, Type::Optional(_)) => v,
            (_, Type::Optional(w)) if matches!(got, Type::Union(_)) => self.wrap_some(self.coerce(v, got, w), w),
            (Type::Union(g), Type::Union(w)) if g.iter().all(|t| w.contains(t)) || w.iter().all(|t| g.contains(t)) => v,
            (Type::Union(g), _) => {
                let arms: String = g
                    .iter()
                    .filter(|t| self.typed.converts(t, want))
                    .map(|t| {
                        let item = if t.is_boxed_member() { "*__rat_x" } else { "__rat_x" };
                        format!("{}(__rat_x) => {}, ", t.variant(), self.coerce(item.to_string(), t, want))
                    })
                    .collect();
                format!("match {} {{ {}_ => unreachable!() }}", v, arms)
            }
            (_, Type::Union(w)) => {
                let member = self.typed.member_for(w, got).unwrap_or(got);
                let v = self.coerce(v, got, member);
                match member.is_boxed_member() {
                    true => format!("{}(std::boxed::Box::new({}))", member.variant(), v),
                    false => format!("{}({})", member.variant(), v),
                }
            }
            (_, Type::Optional(w)) => self.wrap_some(self.coerce(v, got, w), w),
            (Type::Class(_), Type::Exception) => format!("({}).rat_exc()", v),
            (Type::Int, Type::Float) => format!("({} as f64)", v),
            (Type::Tuple(ts), Type::Items(t)) => {
                let parts = ts.iter().enumerate().map(|(i, got)| self.coerce(format!("__rat_t.{}", i), got, t));
                let parts: Vec<String> = parts.collect();
                format!("{{ let __rat_t = {}; RatTuple::<{}> {{ tuple_items: vec![{}] }} }}", v, self.rt(t), parts.join(", "))
            }
            (Type::Class(sub), Type::Class(sup))
                if sub != sup && self.typed.dyn_classes.contains(sup) =>
            {
                format!("{}Dyn::from({})", escape_rust_type_name(sup), v)
            }
            (Type::Class(_), Type::Protocol(p)) => {
                format!("{}ProtoDyn::from({})", escape_rust_type_name(p), v)
            }
            _ => v,
        }
    }

    /// Whether the value behind the reference `r` counts as true.
    fn truthy_ref(ty: &Type, r: &str) -> String {
        match ty {
            Type::Bool => format!("(*{})", r),
            Type::Int => format!("(*{} != 0)", r),
            Type::Float => format!("(*{} != 0.0)", r),
            Type::Str | Type::Bytes | Type::List(_) | Type::Set(_) | Type::Dict(_, _) => {
                format!("(!{}.is_empty())", r)
            }
            Type::Optional(t) => match Self::truthy_ref(t, "__rat_x") {
                always if always == "true" => format!("{}.is_some()", r),
                test => format!("{}.as_ref().is_some_and(|__rat_x| {})", r, test),
            },
            Type::Union(ts) => {
                let arms = ts.iter().map(|t| {
                    let test = Self::truthy_ref(t, "__rat_x");
                    format!("{}(__rat_x) => {}, ", t.variant(), test)
                });
                format!("(match {} {{ {}_ => false }})", r, arms.collect::<String>())
            }
            Type::Tuple(ts) if ts.is_empty() => "false".to_string(),
            Type::Items(_) => format!("(!{}.tuple_items.is_empty())", r),
            // No value at all, like the items of `all([])`.
            Type::None | Type::Unknown | Type::Var(_) => "false".to_string(),
            _ => "true".to_string(),
        }
    }

    pub fn emit_truthy(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match &expr.kind {
            ExprKind::Unary {
                op: UnaryOp::Not,
                expr: inner,
            } => {
                let t = self.emit_truthy(inner, ctx);
                return format!("!({})", t);
            }
            ExprKind::Binary {
                op: BinOp::And,
                left,
                right,
            } => {
                let l = self.emit_truthy(left, ctx);
                let r = self.emit_truthy(right, ctx);
                return format!("(({}) && ({}))", l, r);
            }
            ExprKind::Binary {
                op: BinOp::Or,
                left,
                right,
            } => {
                let l = self.emit_truthy(left, ctx);
                let r = self.emit_truthy(right, ctx);
                return format!("(({}) || ({}))", l, r);
            }
            _ => {}
        }
        match ty {
            Type::Bool => self.emit_expr_val(expr, ctx),
            Type::Int => format!("(({}) != 0)", self.emit_expr_val(expr, ctx)),
            Type::Float => format!("(({}) != 0.0)", self.emit_expr_val(expr, ctx)),
            Type::Str | Type::Bytes | Type::List(_) | Type::Set(_) | Type::Dict(_, _) => {
                let r = self.emit_ref(expr, ctx);
                format!("(!({}).is_empty())", r)
            }
            Type::Optional(_) | Type::Union(_) => {
                let r = self.emit_ref(expr, ctx);
                Self::truthy_ref(&ty, &format!("({})", r))
            }
            Type::None => "false".to_string(),
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    /// `enumerate` and `zip` of generators, which must not run further than the loop does.
    fn emit_lazy(&mut self, expr: &Expr, ctx: &FnCtx) -> Option<String> {
        let ExprKind::Call { args, .. } = &expr.kind else {
            return None;
        };
        let info = self.typed.call_info.get(&expr.id)?;
        let CallKind::Builtin(name) = &info.kind else {
            return None;
        };
        let arg = |p: usize| Some(&args[(*info.arg_map.get(p)?)?].value);
        if !args.iter().any(|a| self.is_lazy(&a.value)) {
            return None;
        }
        match name.as_str() {
            "enumerate" => {
                let items = self.emit_items(arg(0)?, ctx);
                let start = arg(1).map(|e| self.emit_expr_val(e, ctx)).unwrap_or("0i64".to_string());
                let numbers = if big_ints() { format!("rat_int_from({})", start) } else { format!("{}..", start) };
                Some(format!("({}).zip({}).map(|(x, i)| (i, x))", items, numbers))
            }
            "zip" => Some(self.emit_zip(args, ctx)),
            _ => None,
        }
    }

    fn emit_zip(&mut self, args: &[CallArg], ctx: &FnCtx) -> String {
        let mut out = format!("({})", self.emit_items(&args[0].value, ctx));
        for a in &args[1..] {
            out = format!("{}.zip({})", out, self.emit_items(&a.value, ctx));
        }
        if args.len() > 2 {
            let names: Vec<String> = (0..args.len()).map(|i| format!("x{}", i)).collect();
            let nested = names[1..].iter().fold(names[0].clone(), |all, n| format!("({}, {})", all, n));
            out = format!("{}.map(|{}| ({}))", out, nested, names.join(", "));
        }
        out
    }

    fn is_lazy(&self, expr: &Expr) -> bool {
        let is_call = |args: &[CallArg]| {
            matches!(self.typed.call_info.get(&expr.id).map(|c| &c.kind),
                Some(CallKind::Builtin(f)) if f == "enumerate" || f == "zip")
                && args.iter().any(|a| self.is_lazy(&a.value))
        };
        matches!(self.node_type(expr), Type::Gen(_) | Type::File | Type::BinaryFile) || matches!(&expr.kind, ExprKind::Call { args, .. } if is_call(args))
    }

    /// `enumerate(text)`
    fn emit_numbered_chars(&mut self, expr: &Expr, chars: &str, ctx: &FnCtx) -> Option<String> {
        let ExprKind::Call { args, .. } = &expr.kind else { return None };
        let info = self.typed.call_info.get(&expr.id)?;
        if !matches!(&info.kind, CallKind::Builtin(f) if f == "enumerate") {
            return None;
        }
        let arg = |p: usize| Some(&args[(*info.arg_map.get(p)?)?].value);
        let (text, start) = (arg(0)?, arg(1));
        if self.node_type(text) != Type::Str {
            return None;
        }
        let text = self.emit_ref(text, ctx);
        let start = start.map_or("0i64".to_string(), |e| self.emit_expr_val(e, ctx));
        let numbers = if big_ints() { format!("rat_int_from({})", start) } else { format!("{}..", start) };
        Some(format!("{}({}).zip({}).map(|(x, i)| (i, x))", chars, text, numbers))
    }

    /// `for c in text` and `for i, c in enumerate(text)`: what to go over, and which part of an
    /// item is the character. The variable is a `String` that is filled again each time.
    pub fn emit_char_loop(&mut self, target: &ForTarget, iter: &Expr, ctx: &FnCtx) -> Option<(String, usize)> {
        let (name, chars, at) = match target {
            ForTarget::Name(n, _, _) if self.node_type(iter) == Type::Str => {
                let text = self.emit_ref(iter, ctx);
                (n, format!("rat_letters({}).map(|c| (c,))", text), 0)
            }
            ForTarget::Tuple(names) if names.len() == 2 && names[0].0 != names[1].0 => {
                (&names[1].0, self.emit_numbered_chars(iter, "rat_letters", ctx)?, 1)
            }
            _ => return None,
        };
        if self.moved_vars.contains(name) {
            return None;
        }
        self.char_vars.insert(name.clone());
        Some((chars, at))
    }

    pub fn emit_for_iter(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if let Some(lazy) = self.emit_lazy(expr, ctx).or_else(|| self.emit_numbered_chars(expr, "rat_chars", ctx)) {
            return lazy;
        }
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match ty {
            Type::Range => self.emit_expr_val(expr, ctx),
            Type::List(_) => {
                let v = self.emit_expr_val(expr, ctx);
                format!("({})", v)
            }
            Type::Set(_) => {
                let r = self.emit_ref(expr, ctx);
                format!("({}).iter().cloned().collect::<Vec<_>>()", r)
            }
            Type::Str => {
                let r = self.emit_ref(expr, ctx);
                format!("rat_chars({})", r)
            }
            Type::Bytes => format!("rat_bytes_items({})", self.emit_ref(expr, ctx)),
            Type::BinaryFile => format!("rat_bin_lines({})", self.emit_ref(expr, ctx)),
            Type::Dict(_, _) => {
                let r = self.emit_ref(expr, ctx);
                format!("({}).keys().cloned().collect::<Vec<_>>()", r)
            }
            Type::File => {
                let r = self.emit_ref(expr, ctx);
                format!("rat_file_lines({})", r)
            }
            Type::Tuple(_) => self.emit_items(expr, ctx),
            Type::Enumerate(_)
            | Type::Zip(_, _)
            | Type::Reversed(_)
            | Type::DictKeys(_)
            | Type::DictValues(_)
            | Type::DictItems(_, _) => self.emit_expr_val(expr, ctx),
            _ => self.emit_expr_val(expr, ctx),
        }
    }

    /// Generic code holds a `T | None` as `Option<T>`, but elsewhere an `A | None` is an
    /// `Option<Box<A>>`. Is this the first when `T` is filled in as `actual`?
    fn is_unboxed(&self, declared: &Type, actual: &Type) -> bool {
        let (Type::Optional(d), Type::Optional(a)) = (declared, actual) else {
            return false;
        };
        matches!(**d, Type::Param(_)) && self.typed.is_boxed(a)
    }

    /// Does a place of type `actual` hold just what generic code expects for `declared`?
    pub fn fits(declared: &Type, actual: &Type) -> bool {
        let all = |d: &[Type], a: &[Type]| d.len() == a.len() && d.iter().zip(a).all(|(d, a)| Self::fits(d, a));
        match (declared, actual) {
            _ if declared == actual => true,
            // Generic code holds `T | None` without a box.
            (Type::Optional(d), Type::Optional(a)) => !matches!(**d, Type::Param(_)) && Self::fits(d, a),
            (Type::Param(_), a) => !matches!(a, Type::Unknown),
            (Type::List(d), Type::List(a)) | (Type::Set(d), Type::Set(a)) | (Type::Items(d), Type::Items(a)) => Self::fits(d, a),
            (Type::Dict(dk, dv), Type::Dict(ak, av)) => {
                Self::fits(dk, ak) && Self::fits(dv, av)
            }
            (Type::Tuple(d), Type::Tuple(a)) => all(d, a),
            (Type::GenericClass(dn, d), Type::GenericClass(an, a)) => dn == an && all(d, a),
            _ => false,
        }
    }

    /// The type of the field `expr` as its generic class declares it.
    fn declared_field(&self, expr: &Expr) -> Option<&Type> {
        let ExprKind::Attr { value, name } = &expr.kind else {
            return None;
        };
        let Some(Type::GenericClass(c, _)) = self.typed.node_types.get(&value.id) else {
            return None;
        };
        self.typed.classes.get(c)?.fields.iter().find(|f| f.name == *name).map(|f| &f.ty)
    }

    /// Does `expr` get an unboxed option out of generic code?
    pub fn gives_unboxed(&self, expr: &Expr) -> bool {
        let declared = match &expr.kind {
            ExprKind::Attr { .. } => self.declared_field(expr),
            ExprKind::Await(call) if matches!(call.kind, ExprKind::Call { .. }) => {
                self.declared_return(call)
            }
            ExprKind::Call { .. } => self.declared_return(expr),
            _ => None,
        };
        declared.is_some_and(|d| self.is_unboxed(d, &self.node_type(expr)))
    }

    fn declared_return(&self, call: &Expr) -> Option<&Type> {
        let key = match &self.typed.call_info.get(&call.id)?.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassMethod { class_name: owner, method }
            | CallKind::EnumMethod { enum_name: owner, method } => format!("{}::{}", owner, method),
            _ => return None,
        };
        Some(&self.typed.func_sigs.get(&key)?.ret)
    }

    /// Emits `arg` for a parameter, or a field, that is declared as `declared`.
    fn emit_arg(&mut self, arg: &Expr, declared: &Type, ctx: &FnCtx) -> String {
        let want = self.arg_type(arg, declared);
        let v = self.emit_value_coerced(arg, Some(&want), ctx);
        if self.is_unboxed(declared, &want) {
            self.unbox_option(arg, v)
        } else {
            v
        }
    }

    /// Turns the `Option<Box<A>>` that `v` makes out of `arg` into an `Option<A>`.
    fn unbox_option(&self, arg: &Expr, v: String) -> String {
        if matches!(arg.kind, ExprKind::None) {
            v
        } else {
            format!("({}).map(|__rat_b| *__rat_b)", v)
        }
    }

    /// Emits a value to store in the field `target`.
    pub fn emit_field_value(&mut self, target: &Expr, value: &Expr, ctx: &FnCtx) -> String {
        let want = self.node_type(target);
        let v = self.emit_value_coerced(value, Some(&want), ctx);
        if self.gives_unboxed(target) {
            self.unbox_option(value, v)
        } else {
            v
        }
    }

    pub fn emit_expr_val(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if let Some(tmp) = self.ready_args.get(&expr.id) {
            return tmp.clone();
        }
        let during = self.changes_in(expr);
        let outer = std::mem::replace(&mut self.during, during);
        let v = self.emit_plain_val(expr, ctx);
        self.during = outer;
        if self.gives_unboxed(expr) {
            format!("({}).map(std::boxed::Box::new)", v)
        } else {
            v
        }
    }

    fn emit_plain_val(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        let ty = self
            .typed
            .node_types
            .get(&expr.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        match &expr.kind {
            ExprKind::Int(v) => {
                if ty == Type::Float {
                    format!("({}i64 as f64)", v)
                } else if *v < 0 {
                    format!("({}i64)", v)
                } else {
                    format!("{}i64", v)
                }
            }
            ExprKind::Float(v) => format_float_lit(*v),
            ExprKind::Bool(b) => (if *b { "true" } else { "false" }).to_string(),
            ExprKind::None => "()".to_string(),
            ExprKind::Str(s) => format!("String::from({:?})", s),
            ExprKind::Bytes(b) => format!("({}).clone()", bytes_literal(b)),
            ExprKind::Name(n) => {
                match self.typed.attr_info.get(&expr.id) {
                    Some(AttrKind::MathConst(mc)) => return math_const_rust(mc).to_string(),
                    Some(AttrKind::SysArgv) => return "rat_sys_argv()".to_string(),
                    _ => {}
                }
                if let Some(fname) = self.typed.fn_values.get(&expr.id).cloned() {
                    let sig = self.typed.func_sigs.get(&fname).unwrap().clone();
                    let arg_binds: Vec<String> = (0..sig.params.len())
                        .map(|i| format!("__a{}", i))
                        .collect();
                    let param_tys: Vec<String> =
                        sig.params.iter().map(|p| self.rt(&p.ty)).collect();
                    let pat = if arg_binds.is_empty() {
                        "()".to_string()
                    } else if arg_binds.len() == 1 {
                        format!("({},)", arg_binds[0])
                    } else {
                        format!("({})", arg_binds.join(", "))
                    };
                    let pty_tup = if param_tys.is_empty() {
                        "()".to_string()
                    } else if param_tys.len() == 1 {
                        format!("({},)", param_tys[0])
                    } else {
                        format!("({})", param_tys.join(", "))
                    };
                    let mut pass = Vec::new();
                    for (i, ab) in arg_binds.iter().enumerate() {
                        let mode = sig.param_modes.get(i).copied().unwrap_or(ParamMode::Owned);
                        match mode {
                            ParamMode::Owned => pass.push(format!("({}).clone()", ab)),
                            ParamMode::Borrow => pass.push(format!("&*{}", ab)),
                            ParamMode::BorrowMut => pass.push(format!("&mut *{}", ab)),
                        }
                    }
                    let rname = match &sig.extern_rust_path {
                        Some(rp) => rp.clone(),
                        None => Self::rust_fn_name(&fname),
                    };
                    let (shared, types) = self.from_outside(&sig);
                    pass.extend(shared);
                    let (new, suffix) = if self.raising.fns.contains(&fname) {
                        ("raising", RETURNS_ERR)
                    } else {
                        ("new", "")
                    };
                    let value = format!(
                        "RatFn::{}(move |{}: &mut {}| {{ {}{}{}({}) }}){}",
                        new,
                        pat,
                        pty_tup,
                        rname,
                        suffix,
                        types,
                        pass.join(", "),
                        if sig.param_modes.contains(&ParamMode::BorrowMut) { "" } else { ".reading()" }
                    );
                    if sig.needs.is_empty() {
                        return value;
                    }
                    let keep = |n: &String| {
                        let n = escape_rust_ident(n);
                        format!("let {} = std::sync::Arc::clone(&{}); ", n, n)
                    };
                    return format!("{{ {}{} }}", sig.needs.iter().map(keep).collect::<String>(), value);
                }
                if let Some(e) = self.self_enum(expr, ctx) {
                    return format!("{}::from((*self).clone())", e);
                }
                let p = self.emit_place_name(n, ctx);
                let is_stored = self.stored_params.contains_key(n);
                let is_borrowed = self.borrowed.contains_key(n);
                let is_moved = self.is_last_use(&expr.id) && !is_stored;
                if !is_borrowed && (is_moved || self.is_taken(expr)) {
                    let v = if is_global(n) {
                        Self::take_global(&format!("&mut {}", self.emit_mut_place_name(n, ctx)))
                    } else if !self.is_taken(expr) && self.kept_var.as_ref() != Some(n) && !self.char_vars.contains(n) {
                        self.moved_vars.insert(n.clone());
                        p
                    } else {
                        format!("std::mem::take(&mut {})", p)
                    };
                    return match (self.typed.narrowed.contains(&expr.id), &ty) {
                        (false, _) => v,
                        (true, ty) if self.typed.is_boxed(ty) => format!("(*({}).unwrap())", v),
                        (true, _) => format!("({}).unwrap()", v),
                    };
                }
                if self.typed.is_specific(&expr.id) {
                    format!("({}).clone()", self.narrowed_place(expr, p, false))
                } else if self.typed.narrowed.contains(&expr.id) {
                    if self.typed.is_boxed(&ty) {
                        format!("(*({}).clone().unwrap())", p)
                    } else if ty.is_copy() {
                        format!("({}).unwrap()", p)
                    } else {
                        format!("({}).clone().unwrap()", p)
                    }
                } else if n == "self" && ctx.has_self {
                    if let Some(sc) = &ctx.self_class {
                        if self.typed.dyn_classes.contains(sc) {
                            let s_dyn = format!("{}Dyn", escape_rust_type_name(sc));
                            return format!("{}::from(({}).clone())", s_dyn, p);
                        }
                    }
                    format!("({}).clone()", p)
                } else if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Attr { .. } => {
                if let Some(AttrKind::MathConst(mc)) = self.typed.attr_info.get(&expr.id) {
                    return math_const_rust(mc).to_string();
                }
                if let Some(AttrKind::SysArgv) = self.typed.attr_info.get(&expr.id) {
                    return "rat_sys_argv()".to_string();
                }
                if let Some(AttrKind::EnumUnitVariant { enum_name, variant }) =
                    self.typed.attr_info.get(&expr.id)
                {
                    return format!(
                        "{}::{}",
                        escape_rust_type_name(enum_name),
                        escape_rust_ident(variant)
                    );
                }
                if self.is_taken(expr) {
                    self.lent_raw = Some(expr.id);
                    let place = self.emit_mut_ref(expr, ctx);
                    self.lent_raw = None;
                    let v = match self.typed.place_root(expr).is_some_and(is_global) {
                        true => Self::take_global(&place),
                        false => format!("std::mem::take({})", place),
                    };
                    return match (self.typed.narrowed.contains(&expr.id), &ty) {
                        (false, _) => v,
                        (true, ty) if self.typed.is_boxed(ty) => {
                            format!("(*rat_not_none({}))", v)
                        }
                        (true, _) => format!("rat_not_none({})", v),
                    };
                }
                let p = self.emit_place(expr, ctx);
                if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Index { value, .. } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let p = self.emit_place(expr, ctx);
                if vt == Type::Str {
                    // rat_str_at already returns owned String.
                    p
                } else if self.is_last_use(&expr.id) {
                    p
                } else if !ty.is_copy() {
                    format!("({}).clone()", p)
                } else {
                    p
                }
            }
            ExprKind::Slice {
                value,
                start,
                stop,
                step,
            } => {
                let vt = self
                    .typed
                    .node_types
                    .get(&value.id)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let base = self.emit_ref(value, ctx);
                let s = opt_expr_rust(self, start.as_deref(), ctx);
                let e = opt_expr_rust(self, stop.as_deref(), ctx);
                let st = opt_expr_rust(self, step.as_deref(), ctx);
                if vt == Type::Bytes {
                    format!("rat_bytes_slice({}, {}, {}, {})", base, s, e, st)
                } else if vt == Type::Str {
                    self.emit_checked(expr.id, "rat_slice_str", &format!("{}, {}, {}, {}", base, s, e, st))
                } else {
                    self.emit_checked(expr.id, "rat_slice_list", &format!("{}, {}, {}, {}", base, s, e, st))
                }
            }
            ExprKind::FString(parts) => {
                if parts.is_empty() {
                    return "String::new()".to_string();
                }
                let mut pieces = Vec::new();
                for p in parts {
                    match p {
                        FStringPart::Text(t) => pieces.push(format!("String::from({:?})", t)),
                        FStringPart::Expr {
                            expr: sub,
                            format_spec,
                            ..
                        } => {
                            let val_str = self.emit_fstring_expr(sub, format_spec.as_deref(), ctx);
                            pieces.push(val_str);
                        }
                    }
                }
                format!("[{}].concat()", pieces.join(", "))
            }
            ExprKind::Await(inner) => {
                if let Some(call) = self.emit_lending_await(inner, ctx) {
                    return call;
                }
                let v = self.emit_expr_val(inner, ctx);
                if ctx.is_async && ctx.yields.is_none() {
                    format!("({}).await", v)
                } else {
                    format!("({}).wait()", v)
                }
            }
            ExprKind::Lambda { params, body } => {
                let caps = self
                    .typed
                    .lambda_captures
                    .get(&expr.id)
                    .cloned()
                    .unwrap_or_default();
                let mut pre = String::new();
                let mut inner_binds = String::new();
                let mut child_ctx = FnCtx::empty();
                child_ctx.in_lambda = true;
                for (cname, cty) in &caps {
                    if is_shared(cname) {
                        let keep = format!("let {0} = std::sync::Arc::clone(&{0}); ", escape_rust_ident(cname));
                        pre.push_str(&keep);
                        inner_binds.push_str(&keep);
                        continue;
                    }
                    let cap_tmp = self.fresh_tmp();
                    let cv = self.emit_place_name(cname, ctx);
                    if !cty.is_copy() {
                        let rident = escape_rust_ident(cname);
                        let may_borrow = self.typed.direct_lambdas.get(&expr.id) == Some(&true);
                        if may_borrow && !is_global(cname) {
                            // The function is gone before anything can change the value.
                            pre.push_str(&format!("let {} = unsafe {{ rat_borrowed(&{}) }}; ", cap_tmp, cv));
                            inner_binds.push_str(&format!("let {} = {}; ", rident, cap_tmp));
                        } else {
                            pre.push_str(&format!("let {} = ({}).clone(); ", cap_tmp, cv));
                            inner_binds.push_str(&format!("let {} = &{}; ", rident, cap_tmp));
                        }
                        child_ctx.param_modes.insert(cname.clone(), ParamMode::Borrow);
                        child_ctx.param_types.insert(cname.clone(), cty.clone());
                        continue;
                    }
                    pre.push_str(&format!("let {} = {}; ", cap_tmp, cv));
                    inner_binds.push_str(&format!("let mut {} = {}; ", escape_rust_ident(cname), cap_tmp));
                    child_ctx.param_modes.insert(cname.clone(), ParamMode::Owned);
                    child_ctx.param_types.insert(cname.clone(), cty.clone());
                }
                // Inside, names mean the copies.
                let stored_params = std::mem::take(&mut self.stored_params);
                let mut pat_names = Vec::new();
                let mut pat_tys = Vec::new();
                for p in params {
                    let pty = self
                        .typed
                        .node_types
                        .get(&p.id)
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    let rident = escape_rust_ident(&p.name);
                    let mode = if pty.is_copy() {
                        inner_binds.push_str(&format!("let mut {} = *{}; ", rident, rident));
                        ParamMode::Owned
                    } else {
                        ParamMode::BorrowMut
                    };
                    pat_names.push(rident);
                    pat_tys.push(self.rt(&pty));
                    child_ctx.param_modes.insert(p.name.clone(), mode);
                    child_ctx.param_types.insert(p.name.clone(), pty);
                }
                let pat = if pat_names.is_empty() {
                    "()".to_string()
                } else if pat_names.len() == 1 {
                    format!("({},)", pat_names[0])
                } else {
                    format!("({})", pat_names.join(", "))
                };
                let pty_tup = if pat_tys.is_empty() {
                    "()".to_string()
                } else if pat_tys.len() == 1 {
                    format!("({},)", pat_tys[0])
                } else {
                    format!("({})", pat_tys.join(", "))
                };
                let ret_ty = match &ty {
                    Type::Fn(_, r) => (**r).clone(),
                    _ => Type::Unknown,
                };
                // The body is a function of its own, also inside a `try`.
                let raises = self.raising.lambdas.contains(&expr.id);
                let frames = std::mem::take(&mut self.frames);
                let returns_err = std::mem::replace(&mut self.returns_err, raises);
                let mut body_s = self.emit_value_coerced(body, Some(&ret_ty), &child_ctx);
                self.frames = frames;
                self.returns_err = returns_err;
                self.stored_params = stored_params;
                let mut rust_ret = self.rt(&ret_ty);
                if raises {
                    body_s = format!("Ok({})", body_s);
                    rust_ret = format!("Result<{}, RatPayload>", rust_ret);
                }
                format!(
                    "{{ {}RatFn::{}(move |{}: &mut {}| -> {} {{ {}{} }}){} }}",
                    pre,
                    if raises { "raising" } else { "new" },
                    pat,
                    pty_tup,
                    rust_ret,
                    inner_binds,
                    body_s,
                    if self.only_reads(body) { ".reading()" } else { "" }
                )
            }
            ExprKind::Unary { op, expr: inner } => {
                let iv = self.emit_expr_val(inner, ctx);
                match op {
                    UnaryOp::Neg => format!("(-({}))", iv),
                    UnaryOp::Pos => format!("({})", iv),
                    UnaryOp::BitNot => format!("(!({}))", iv),
                    UnaryOp::Not => {
                        let t = self.emit_truthy(inner, ctx);
                        format!("(!({}))", t)
                    }
                }
            }
            ExprKind::Binary { op, left, right } => self.emit_binary(expr.id, *op, left, right, ctx),
            ExprKind::Compare { left, ops } => self.emit_compare(left, ops, ctx),
            ExprKind::List(elts) => {
                if elts.is_empty() {
                    self.emit_empty(&ty)
                } else {
                    let elem_ty = match &ty {
                        Type::List(t) => Some((**t).clone()),
                        _ => None,
                    };
                    let items: Vec<String> = elts
                        .iter()
                        .map(|e| self.emit_value_coerced(e, elem_ty.as_ref(), ctx))
                        .collect();
                    format!("vec![{}]", items.join(", "))
                }
            }
            ExprKind::Tuple(elts) if matches!(ty, Type::Items(_)) => {
                let Type::Items(item) = &ty else { return String::new() };
                let items: Vec<String> = elts.iter().map(|e| self.emit_value_coerced(e, Some(item), ctx)).collect();
                format!("RatTuple::<{}> {{ tuple_items: vec![{}] }}", self.rt(item), items.join(", "))
            }
            ExprKind::Tuple(elts) => {
                let tys = match &ty {
                    Type::Tuple(ts) => ts.clone(),
                    _ => Vec::new(),
                };
                let items: Vec<String> = elts
                    .iter()
                    .enumerate()
                    .map(|(i, e)| self.emit_value_coerced(e, tys.get(i), ctx))
                    .collect();
                match items.as_slice() {
                    [] => "RatEmptyTuple".to_string(),
                    [one] => format!("({},)", one),
                    _ => format!("({})", items.join(", ")),
                }
            }
            ExprKind::Dict(entries) => {
                if entries.is_empty() {
                    self.emit_empty(&ty)
                } else {
                    let (k_ty, v_ty) = match &ty {
                        Type::Dict(k, v) => (Some((**k).clone()), Some((**v).clone())),
                        _ => (None, None),
                    };
                    let mut stmts = String::from("{ let mut __rat_m = RatDict::new(); ");
                    for (k, v) in entries {
                        let ks = self.emit_value_coerced(k, k_ty.as_ref(), ctx);
                        let vs = self.emit_value_coerced(v, v_ty.as_ref(), ctx);
                        stmts.push_str(&format!("__rat_m.insert({}, {}); ", ks, vs));
                    }
                    stmts.push_str("__rat_m }");
                    stmts
                }
            }
            ExprKind::Set(elts) => {
                if elts.is_empty() {
                    self.emit_empty(&ty)
                } else {
                    let s_var = self.fresh_tmp();
                    let mut stmts = format!("{{ let mut {} = std::collections::BTreeSet::new(); ", s_var);
                    for e in elts {
                        let ev = self.emit_expr_val(e, ctx);
                        stmts.push_str(&format!("{}.insert({}); ", s_var, ev));
                    }
                    stmts.push_str(&format!("{} }}", s_var));
                    stmts
                }
            }
            ExprKind::ListComp {
                elt,
                target,
                iter,
                cond,
            }
            | ExprKind::Generator {
                elt,
                target,
                iter,
                cond,
            } => {
                let out = self.fresh_tmp();
                let want = match &ty {
                    Type::List(t) => Some(t.as_ref()),
                    _ => None,
                };
                let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
                    format!("{}.push({});", out, cg.emit_value_coerced(elt, want, ctx))
                });
                format!("{{ let mut {} = Vec::new(); {} {} }}", out, looping, out)
            }
            ExprKind::SetComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let out = self.fresh_tmp();
                let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
                    format!("{}.insert({});", out, cg.emit_expr_val(elt, ctx))
                });
                format!(
                    "{{ let mut {} = std::collections::BTreeSet::new(); {} {} }}",
                    out, looping, out
                )
            }
            ExprKind::DictComp {
                elt,
                target,
                iter,
                cond,
            } => {
                let out = self.fresh_tmp();
                let want = match &ty {
                    Type::Dict(k, v) => [Some(k.as_ref()), Some(v.as_ref())],
                    _ => [None, None],
                };
                let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
                    let kv: Vec<String> = elt
                        .children()
                        .into_iter()
                        .zip(want)
                        .map(|(e, t)| cg.emit_value_coerced(e, t, ctx))
                        .collect();
                    format!("{}.insert({});", out, kv.join(", "))
                });
                format!(
                    "{{ let mut {} = RatDict::new(); {} {} }}",
                    out,
                    looping,
                    out
                )
            }
            ExprKind::IfElse { cond, then, other } => {
                let c = self.emit_truthy(cond, ctx);
                let t = self.emit_value_coerced(then, Some(&ty), ctx);
                let o = self.emit_value_coerced(other, Some(&ty), ctx);
                format!("(if {} {{ {} }} else {{ {} }})", c, t, o)
            }
            ExprKind::Call { .. } if constant_read(expr).is_some() => {
                let place = self.emit_place(expr, ctx);
                if ty.is_copy() {
                    place
                } else {
                    format!("{}.clone()", place)
                }
            }
            ExprKind::Call { callee, args } => self.emit_call(expr.id, callee, args, ctx),
        }
    }

    /// `", ".join([... for ...])`: adds each text to the result, without a list of them.
    fn emit_join_loop(&mut self, sep: &Expr, items: &Expr, ctx: &FnCtx) -> Option<String> {
        let ExprKind::Str(sep) = &sep.kind else { return None };
        let (ExprKind::ListComp { elt, target, iter, cond } | ExprKind::Generator { elt, target, iter, cond }) =
            &items.kind
        else {
            return None;
        };
        let mut text = elt;
        while let ExprKind::Generator { elt, .. } = &text.kind {
            text = elt;
        }
        if self.node_type(text) != Type::Str {
            return None;
        }
        let (out, is_first) = (self.fresh_tmp(), self.fresh_tmp());
        let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
            let item = cg.emit_ref(elt, ctx);
            if sep.is_empty() {
                return format!("{}.push_str({});", out, item);
            }
            format!(
                "{{ let __rat_s: &String = {}; if !std::mem::take(&mut {}) {{ {}.push_str({:?}); }} {}.push_str(__rat_s); }}",
                item, is_first, out, sep, out
            )
        });
        let first = match sep.is_empty() {
            true => String::new(),
            false => format!("let mut {} = true; ", is_first),
        };
        Some(format!("{{ let mut {} = String::new(); {}{} {} }}", out, first, looping, out))
    }

    /// The loop of a comprehension; `body` emits what happens for each item that is kept.
    fn emit_comp_loop(
        &mut self,
        elt: &Expr,
        target: &ForTarget,
        iter: &Expr,
        cond: Option<&Expr>,
        ctx: &FnCtx,
        body: &mut dyn FnMut(&mut Self, &Expr) -> String,
    ) -> String {
        let chars = if ctx.in_lambda { None } else { self.emit_char_loop(target, iter, ctx) };
        let (items, char_at) = match chars {
            Some((items, at)) => (items, Some(at)),
            None => (self.emit_for_iter(iter, ctx), None),
        };
        let item = self.fresh_tmp();
        // Function locals are declared up front; a lambda body has no such place.
        let place = |cg: &Self, n: &str| {
            if ctx.in_lambda {
                format!("let mut {}", escape_rust_ident(n))
            } else {
                cg.bind_place(n)
            }
        };
        let mut assign = String::new();
        match target {
            ForTarget::Name(n, _, _) if char_at.is_some() => {
                assign.push_str(&format!("rat_put_char(&mut {}, {}.0); ", place(self, n), item));
            }
            ForTarget::Name(n, _, _) => {
                assign.push_str(&format!("{} = {}; ", place(self, n), item));
            }
            ForTarget::Tuple(names) => {
                for (i, (n, _, _)) in names.iter().enumerate() {
                    if char_at == Some(i) {
                        assign.push_str(&format!("rat_put_char(&mut {}, {}.{}); ", place(self, n), item, i));
                        continue;
                    }
                    assign.push_str(&format!("{} = {}.{}; ", place(self, n), item, i));
                }
            }
        }
        let cond = cond.map(|c| self.emit_truthy(c, ctx));
        let body = match &elt.kind {
            // The other `for`s.
            ExprKind::Generator { elt, target, iter, cond } => {
                self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, body)
            }
            _ => body(self, elt),
        };
        match cond {
            Some(c) => format!("for {} in {} {{ {}if {} {{ {} }} }}", item, items, assign, c, body),
            None => format!("for {} in {} {{ {}{} }}", item, items, assign, body),
        }
    }

    fn emit_fstring_expr(&mut self, expr: &Expr, spec: Option<&str>, ctx: &FnCtx) -> String {
        let r = self.emit_ref(expr, ctx);
        Self::format_ref(&r, spec.unwrap_or(""), &self.node_type(expr))
    }

    /// The text for `print` or `repr` of the value of type `ty` behind the reference `r`.
    fn shown(r: &str, ty: &Type, method: &str) -> String {
        let view = match ty {
            Type::DictKeys(_) => "dict_keys",
            Type::DictValues(_) => "dict_values",
            Type::DictItems(..) => "dict_items",
            _ => return format!("({}).{}()", r, method),
        };
        format!("rat_show_view({:?}, {})", view, r)
    }

    /// The text of the value of type `ty` behind the reference `r`.
    fn format_ref(r: &str, spec: &str, ty: &Type) -> String {
        match FormatSpec::parse(spec).filter(|_| !spec.is_empty()).and_then(|f| f.resolve(ty).ok()) {
            Some(f) => f.emit(r, ty),
            None => Self::shown(r, ty, "rat_str"),
        }
    }

    /// `"{} is {}".format(a, b)`: every argument runs once, in the order it is written.
    fn emit_format(&mut self, call_id: NodeId, args: &[CallArg], ctx: &FnCtx) -> String {
        let borrow = args.iter().all(|a| self.is_repeatable(&a.value));
        let mut out = String::from("{ ");
        let mut refs = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if self.is_changed_later(args, i) {
                let later: Vec<&Expr> = args[i + 1..].iter().map(|a| &a.value).collect();
                let object = self.object_first(&a.value, &later, ctx);
                refs.push(self.emit_ref(&a.value, ctx));
                if let Some((id, tmp, v)) = object {
                    self.ready_args.remove(&id);
                    out.push_str(&format!("let {} = {}; ", tmp, v));
                }
                continue;
            }
            let t = self.fresh_tmp();
            let v = if borrow {
                self.emit_ref(&a.value, ctx)
            } else {
                self.emit_expr_val(&a.value, ctx)
            };
            out.push_str(&format!("let {} = {}; ", t, v));
            refs.push(if borrow { t } else { format!("&{}", t) });
        }
        let mut pieces = vec!["String::new()".to_string()];
        for p in self.typed.formats.get(&call_id).into_iter().flatten() {
            pieces.push(match p {
                FormatPart::Text(t) => format!("String::from({:?})", t),
                FormatPart::Arg(i, spec) => {
                    Self::format_ref(&refs[*i], spec, &self.node_type(&args[*i].value))
                }
            });
        }
        out.push_str(&format!("[{}].concat() }}", pieces.join(", ")));
        out
    }

    fn emit_binary(&mut self, id: NodeId, op: BinOp, left: &Expr, right: &Expr, ctx: &FnCtx) -> String {
        let lt = self
            .typed
            .node_types
            .get(&left.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let rt = self
            .typed
            .node_types
            .get(&right.id)
            .cloned()
            .unwrap_or(Type::Unknown);

        // String / List helpers
        if op == BinOp::Add && lt == Type::Str && rt == Type::Str {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("format!(\"{{}}{{}}\", {}, {})", l, r);
        }
        if op == BinOp::Add && matches!(lt, Type::List(_)) && matches!(rt, Type::List(_)) {
            // `xs + [f(xs)]` starts with the list as it is after the call.
            let both = (!self.is_repeatable(right)).then(|| {
                [left, right].map(|e| CallArg { name: None, value: e.clone(), span: e.span })
            });
            let is_late = both.is_some_and(|both| self.is_changed_later(&both, 0));
            let object = is_late.then(|| self.object_first(left, &[right], ctx)).flatten();
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            if is_late {
                let first = object.map(|(id, tmp, v)| {
                    self.ready_args.remove(&id);
                    format!("let {} = {}; ", tmp, v)
                });
                return format!(
                    "{{ {}let __rat_r = {}; let mut __rat_l = {}; __rat_l.extend(__rat_r); __rat_l }}",
                    first.unwrap_or_default(), r, l
                );
            }
            return format!("{{ let mut __rat_l = {}; __rat_l.extend({}); __rat_l }}", l, r);
        }
        if op == BinOp::Add && lt == Type::Bytes {
            // The left side is worked out first, also if the right side changes it.
            let l = self.emit_expr_val(left, ctx);
            return format!("rat_bytes_add(&{}, {})", l, self.emit_ref(right, ctx));
        }
        if op == BinOp::Mul && (lt == Type::Bytes || rt == Type::Bytes) {
            let (l, r) = (self.emit_expr_val(left, ctx), self.emit_expr_val(right, ctx));
            return match lt {
                Type::Bytes => format!("rat_bytes_repeat(&{}, {})", l, r),
                _ => format!("{{ let __rat_n = {}; rat_bytes_repeat(&{}, __rat_n) }}", l, r),
            };
        }
        if op == BinOp::Mul && lt == Type::Str && rt == Type::Int {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("rat_str_repeat({}, {})", l, r);
        }
        if op == BinOp::Mul && lt == Type::Int && rt == Type::Str {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("rat_str_repeat({}, {})", r, l);
        }
        if op == BinOp::Mul && matches!(lt, Type::List(_)) && rt == Type::Int {
            let l = self.emit_ref(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            return format!("rat_list_repeat({}, {})", l, r);
        }
        if op == BinOp::Mul && lt == Type::Int && matches!(rt, Type::List(_)) {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_ref(right, ctx);
            return format!("rat_list_repeat({}, {})", r, l);
        }

        if op == BinOp::And {
            return format!(
                "(({}) && ({}))",
                self.emit_expr_val(left, ctx),
                self.emit_expr_val(right, ctx)
            );
        }
        if op == BinOp::Or {
            return format!(
                "(({}) || ({}))",
                self.emit_expr_val(left, ctx),
                self.emit_expr_val(right, ctx)
            );
        }

        if op == BinOp::Div {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            if big_ints() && lt == Type::Int && rt == Type::Int {
                let (l, r) = self.int_refs(l, r, right);
                return self.emit_checked(id, "big_rat_int_div", &format!("{}, {}", l, r));
            }
            return self.emit_checked(id, "rat_div", &format!("({}) as f64, ({}) as f64", l, r));
        }

        // `10 ** -5` is a float.
        let is_float = lt == Type::Float || rt == Type::Float || op == BinOp::Pow && is_negative_int(right);
        let (lv, rv) = if is_float {
            let l = self.emit_expr_val(left, ctx);
            let r = self.emit_expr_val(right, ctx);
            let l_f = if lt == Type::Int {
                format!("({} as f64)", l)
            } else {
                l
            };
            let r_f = if rt == Type::Int {
                format!("({} as f64)", r)
            } else {
                r
            };
            (l_f, r_f)
        } else {
            (self.emit_expr_val(left, ctx), self.emit_expr_val(right, ctx))
        };
        let (lv, rv) = match big_ints() && !is_float && lt == Type::Int && rt == Type::Int {
            true => self.int_refs(lv, rv, right),
            false => (lv, rv),
        };

        match op {
            BinOp::Add => format!("(({}) + ({}))", lv, rv),
            BinOp::Sub => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) - ({}))", lr, rr)
                } else {
                    format!("(({}) - ({}))", lv, rv)
                }
            }
            BinOp::Mul => format!("(({}) * ({}))", lv, rv),
            BinOp::FloorDiv => {
                if is_float {
                    self.emit_checked(id, "rat_floordiv_f", &format!("{}, {}", lv, rv))
                } else {
                    self.emit_checked(id, "rat_floordiv", &format!("{}, {}", lv, rv))
                }
            }
            BinOp::Mod => {
                if is_float {
                    self.emit_checked(id, "rat_mod_f", &format!("{}, {}", lv, rv))
                } else {
                    self.emit_checked(id, "rat_mod", &format!("{}, {}", lv, rv))
                }
            }
            BinOp::Pow => {
                if is_float {
                    self.emit_checked(id, "rat_fpow", &format!("{}, {}", lv, rv))
                } else {
                    self.emit_checked(id, "rat_ipow", &format!("{}, {}", lv, rv))
                }
            }
            BinOp::BitOr => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) | ({}))", lr, rr)
                } else {
                    format!("(({}) | ({}))", lv, rv)
                }
            }
            BinOp::BitXor => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) ^ ({}))", lr, rr)
                } else {
                    format!("(({}) ^ ({}))", lv, rv)
                }
            }
            BinOp::BitAnd => {
                if matches!(lt, Type::Set(_)) && matches!(rt, Type::Set(_)) {
                    let lr = self.emit_ref(left, ctx);
                    let rr = self.emit_ref(right, ctx);
                    format!("(({}) & ({}))", lr, rr)
                } else {
                    format!("(({}) & ({}))", lv, rv)
                }
            }
            BinOp::Shl => self.emit_checked(id, "rat_shl", &format!("{}, {}", lv, rv)),
            BinOp::Shr => self.emit_checked(id, "rat_shr", &format!("{}, {}", lv, rv)),
            BinOp::Div | BinOp::And | BinOp::Or | BinOp::MatMul => unreachable!(),
        }
    }

    /// Two `int`s of any size, which arithmetic only needs to look at.
    fn int_refs(&self, l: String, r: String, right: &Expr) -> (String, String) {
        // `right` could change what is in `left`.
        let l = if self.is_repeatable(right) { only_read(l) } else { l };
        (l, only_read(r))
    }

    fn emit_compare(&mut self, left: &Expr, ops: &[(CmpOp, Expr)], ctx: &FnCtx) -> String {
        // `a < f() < b` calls `f` once.
        let middle_once = ops[..ops.len() - 1].iter().all(|(_, e)| self.is_repeatable(e));
        if !middle_once {
            let mut prev = self.operand_in_temp(left, ctx);
            let mut out = format!("{{ {}", prev.0);
            for (i, (op, rhs)) in ops.iter().enumerate() {
                let cur = self.operand_in_temp(rhs, ctx);
                let test = self.emit_compare_pair(*op, &prev.1, &cur.1, ctx);
                let last = i + 1 == ops.len();
                out.push_str(&cur.0);
                if last {
                    out.push_str(&test);
                } else {
                    out.push_str(&format!("{} && {{ ", test));
                }
                prev = cur;
            }
            out.push_str(&" }".repeat(ops.len()));
            return format!("({})", out);
        }
        let mut parts = Vec::new();
        let mut prev_expr = left;
        for (op, rhs) in ops {
            parts.push(self.emit_compare_in_order(*op, prev_expr, rhs, ctx));
            prev_expr = rhs;
        }
        format!("({})", parts.join(" && "))
    }

    /// `left op right`, where `left` is read before `right` can change it.
    fn emit_compare_in_order(&mut self, op: CmpOp, left: &Expr, right: &Expr, ctx: &FnCtx) -> String {
        let (l, r) = (self.operand(left), self.operand(right));
        if !self.can_change_value(left, right) {
            return self.emit_compare_pair(op, &l, &r, ctx);
        }
        let both = [left, right].map(|e| CallArg { name: None, value: e.clone(), span: e.span });
        // Functions can change global and captured variables that they aren't given.
        let is_same_global = root_name(left).is_some_and(|n| is_global(n) && !self.set_by_functions.contains(n))
            && self.node_type(left).is_mutable_value()
            && !self.is_shared_object(left)
            && self.typed.shared_part(left).is_none()
            && self.keeps_object(left, &both[1..]);
        if !is_same_global && !self.is_changed_later(&both, 0) {
            let (first, l) = self.operand_in_temp(left, ctx);
            return format!("({{ {}{} }})", first, self.emit_compare_pair(op, &l, &r, ctx));
        }
        // `xs == f(xs)` compares the list as it is after the call.
        let object = self.object_first(left, &[right], ctx);
        let (second, r) = self.operand_in_temp(right, ctx);
        let test = self.emit_compare_pair(op, &l, &r, ctx);
        let first = object.map(|(id, tmp, v)| {
            self.ready_args.remove(&id);
            format!("let {} = {}; ", tmp, v)
        });
        format!("({{ {}{}{} }})", first.unwrap_or_default(), second, test)
    }

    /// Can running `later` change what `e` reads?
    fn can_change_value(&self, e: &Expr, later: &Expr) -> bool {
        if self.is_repeatable(later) {
            return false;
        }
        let mut changed = Vec::new();
        later.walk(&mut |x| changed.extend(changed_places(x, self.typed).into_iter().map(|p| self.typed.place_root(p))));
        let mut found = false;
        e.walk(&mut |x| {
            found |= match &x.kind {
                ExprKind::Name(n) => {
                    is_global(n) || changed.iter().any(|root| root.is_none_or(|root| root == n))
                }
                ExprKind::Attr { .. } => self.typed.shared_part(x).is_some(),
                _ => false,
            }
        });
        found
    }

    fn operand<'e>(&self, e: &'e Expr) -> Operand<'e> {
        Operand {
            ty: self.node_type(e),
            is_place: is_place_expr(e),
            source: OperandSource::Expr(e),
        }
    }

    /// Evaluates `e` now: a `let` and an operand that reads it.
    fn operand_in_temp(&mut self, e: &Expr, ctx: &FnCtx) -> (String, Operand<'static>) {
        let t = self.fresh_tmp();
        let v = self.emit_expr_val(e, ctx);
        let op = Operand {
            ty: self.node_type(e),
            is_place: true,
            source: OperandSource::Temp(t.clone()),
        };
        (format!("let {} = {}; ", t, v), op)
    }

    fn operand_ref(&mut self, o: &Operand, ctx: &FnCtx) -> String {
        match &o.source {
            OperandSource::Expr(e) => self.emit_ref(e, ctx),
            OperandSource::Temp(t) => format!("&({})", t),
        }
    }

    fn operand_val(&mut self, o: &Operand, ctx: &FnCtx) -> String {
        match &o.source {
            OperandSource::Expr(e) => self.emit_expr_val(e, ctx),
            OperandSource::Temp(t) if o.ty.is_copy() => t.clone(),
            OperandSource::Temp(t) => format!("{}.clone()", t),
        }
    }

    /// `op` where one side is a union: asks which of its types the value has.
    fn emit_compare_union(&mut self, op: CmpOp, a: &Operand, b: &Operand, ctx: &FnCtx) -> Option<String> {
        let is_in = matches!(op, CmpOp::In | CmpOp::NotIn);
        let (union, is_left) = match (a.ty.members(), b.ty.members()) {
            (Some(_), Some(_)) => return None,
            (Some(ts), None) => (ts.to_vec(), true),
            (None, Some(ts)) if !is_in => (ts.to_vec(), false),
            _ => return None,
        };
        let item = match &b.ty {
            Type::List(t) | Type::Set(t) | Type::Dict(t, _) if is_in => Some(t.as_ref()),
            Type::Tuple(_) if is_in => return None,
            _ => None,
        };
        if matches!(op, CmpOp::Is | CmpOp::IsNot) || item.is_some_and(|t| t.not_none().members().is_some()) {
            return None;
        }
        let (ta, tb, x) = (self.fresh_tmp(), self.fresh_tmp(), self.fresh_tmp());
        let lets = format!(
            "let {} = {}; let {} = {};",
            ta,
            self.operand_ref(a, ctx),
            tb,
            self.operand_ref(b, ctx)
        );
        let at = |t: &Type, place: String| Operand {
            ty: t.clone(),
            is_place: true,
            source: OperandSource::Temp(place),
        };
        let (one, other, other_ty) = if is_left { (&ta, &tb, &b.ty) } else { (&tb, &ta, &a.ty) };
        let mut arms = String::new();
        for t in &union {
            let can = match item {
                Some(item) => self.typed.converts(t, item.not_none()),
                None => is_in || self.comparable(t, other_ty) || is_number(t) && is_number(other_ty),
            };
            if !can {
                continue;
            }
            let part = at(t, format!("({}{})", if t.is_boxed_member() { "**" } else { "*" }, x));
            let whole = at(other_ty, format!("(*{})", other));
            let test = match is_left {
                true => self.emit_compare_pair(op, &part, &whole, ctx),
                false => self.emit_compare_pair(op, &whole, &part, ctx),
            };
            arms.push_str(&format!("{}({}) => {}, ", t.variant(), x, test));
        }
        let no = matches!(op, CmpOp::NotEq | CmpOp::NotIn);
        Some(format!("({{ {} match {} {{ {}_ => {} }} }})", lets, one, arms, no))
    }

    fn comparable(&self, a: &Type, b: &Type) -> bool {
        self.typed.converts(a, b) || self.typed.converts(b, a)
    }

    /// `op` between two values that are each evaluated exactly once.
    fn emit_compare_pair(&mut self, op: CmpOp, a: &Operand, b: &Operand, ctx: &FnCtx) -> String {
        if let (CmpOp::In | CmpOp::NotIn, Some(ty)) = (op, b.ty.view_as_list()) {
            // `d.keys()` in a variable is a list when the program runs.
            let source = match &b.source {
                OperandSource::Expr(e) => OperandSource::Expr(e),
                OperandSource::Temp(name) => OperandSource::Temp(name.clone()),
            };
            return self.emit_compare_pair(op, a, &Operand { ty, is_place: b.is_place, source }, ctx);
        }
        // First None, then the types of a union.
        let is_optional = |o: &Operand| matches!(o.ty, Type::Optional(_));
        if matches!(op, CmpOp::Eq | CmpOp::NotEq) && a.ty != b.ty && (is_optional(a) || is_optional(b)) {
            return self.emit_compare_optional(op, a, b, ctx);
        }
        if matches!(op, CmpOp::Is | CmpOp::IsNot) && self.typed.is_handle(&a.ty) && self.typed.is_handle(&b.ty) {
            let sym = if op == CmpOp::Is { "==" } else { "!=" };
            let (l, r) = (self.operand_ref(a, ctx), self.operand_ref(b, ctx));
            return format!("(rat_same_id({}) {} rat_same_id({}))", l, sym, r);
        }
        if let Some(test) = self.emit_compare_union(op, a, b, ctx) {
            return test;
        }
        match op {
            CmpOp::Is if a.ty == Type::None => return "true".to_string(),
            CmpOp::IsNot if a.ty == Type::None => return "false".to_string(),
            CmpOp::Is => return format!("({}).is_none()", self.operand_ref(a, ctx)),
            CmpOp::IsNot => return format!("({}).is_some()", self.operand_ref(a, ctx)),
            CmpOp::In | CmpOp::NotIn => {
                let neg = if op == CmpOp::NotIn { "!" } else { "" };
                if let (Type::Str, Some(texts)) = (&a.ty, fixed_texts(b)) {
                    let texts: Vec<String> = texts.iter().map(|t| format!("{:?}", t)).collect();
                    let l = self.operand_ref(a, ctx);
                    return format!("({}matches!(({}).as_str(), {}))", neg, l, texts.join(" | "));
                }
                if let Type::Tuple(ts) = &b.ty {
                    // `x in (1, 2)`: compare with each item.
                    let (ta, tb) = (self.fresh_tmp(), self.fresh_tmp());
                    let lets = format!(
                        "let {} = {}; let {} = {};",
                        ta,
                        self.operand_val(a, ctx),
                        tb,
                        self.operand_val(b, ctx)
                    );
                    let left = Operand {
                        ty: a.ty.clone(),
                        is_place: true,
                        source: OperandSource::Temp(ta),
                    };
                    let mut tests = vec!["false".to_string()];
                    for (i, t) in ts.iter().enumerate() {
                        let item = Operand {
                            ty: t.clone(),
                            is_place: true,
                            source: OperandSource::Temp(format!("{}.{}", tb, i)),
                        };
                        tests.push(self.emit_compare_pair(CmpOp::Eq, &left, &item, ctx));
                    }
                    return format!("{}({{ {} {} }})", neg, lets, tests.join(" || "));
                }
                if let Type::List(t) = &b.ty {
                    let is_optional = |t: &Type| matches!(t, Type::Optional(_));
                    if is_optional(&a.ty) != is_optional(t) {
                        // `None in xs`: compare with each item.
                        let (ta, tb) = (self.fresh_tmp(), self.fresh_tmp());
                        let (l, r) = (self.operand_val(a, ctx), self.operand_ref(b, ctx));
                        let temp = |ty: &Type, place: &str| Operand {
                            ty: ty.clone(),
                            is_place: true,
                            source: OperandSource::Temp(place.to_string()),
                        };
                        let test = self.emit_compare_pair(CmpOp::Eq, &temp(&a.ty, &ta), &temp(t, "(*__item)"), ctx);
                        return format!(
                            "{}({{ let {} = {}; let {} = {}; {}.iter().any(|__item| {}) }})",
                            neg, ta, l, tb, r, tb, test
                        );
                    }
                }
                if let Type::List(item) | Type::Set(item) = &b.ty {
                    if a.ty.members().is_none() && item.members().is_some() {
                        let l = self.operand_val(a, ctx);
                        let l = self.coerce(l, &a.ty, item);
                        let r = self.operand_ref(b, ctx);
                        return format!("{}({{ let __rat_i = {}; ({}).contains(&__rat_i) }})", neg, l, r);
                    }
                }
                let (mut l, r) = (self.operand_ref(a, ctx), self.operand_ref(b, ctx));
                if b.ty == Type::Bytes {
                    let part = match a.ty {
                        Type::Int if big_ints() => format!("[rat_byte(({}).clone())]", l),
                        Type::Int => format!("[rat_byte(*{})]", l),
                        _ => format!("({}).clone()", l),
                    };
                    return format!("({}{{ let __rat_b = {}; rat_bytes_has({}, &__rat_b) }})", neg, part, r);
                }
                if matches!((&a.source, &b.source), (OperandSource::Expr(e), OperandSource::Expr(o))
                    if !self.is_repeatable(e) && !matches!(o.kind, ExprKind::Str(_)))
                {
                    // `f(xs) in xs` looks in the list as it is after the call.
                    let first = std::mem::replace(&mut l, self.fresh_tmp());
                    let place = match b.ty {
                        Type::List(_) | Type::Set(_) => format!("({}).contains({})", r, l),
                        Type::Dict(_, _) => format!("({}).contains_key({})", r, l),
                        _ => format!("({}).contains(({}).as_str())", r, l),
                    };
                    return format!("{}({{ let {} = {}; {} }})", neg, l, first, place);
                }
                return match b.ty {
                    Type::List(_) | Type::Set(_) => format!("{}({}).contains({})", neg, r, l),
                    Type::Dict(_, _) => format!("{}({}).contains_key({})", neg, r, l),
                    Type::Str => format!("{}({}).contains(({}).as_str())", neg, r, l),
                    _ => "false".to_string(),
                };
            }
            _ => {}
        }
        if matches!((&a.ty, &b.ty), (Type::Set(_), Type::Set(_))) {
            let test = match op {
                CmpOp::LtEq => "__a.is_subset(__b)",
                CmpOp::GtEq => "__a.is_superset(__b)",
                CmpOp::Lt => "__a.len() < __b.len() && __a.is_subset(__b)",
                CmpOp::Gt => "__a.len() > __b.len() && __a.is_superset(__b)",
                _ => "",
            };
            if !test.is_empty() {
                let (l, r) = (self.operand_ref(a, ctx), self.operand_ref(b, ctx));
                return format!("({{ let __a = {}; let __b = {}; {} }})", l, r, test);
            }
        }
        let sym = match op {
            CmpOp::Eq => "==",
            CmpOp::NotEq => "!=",
            CmpOp::Lt => "<",
            CmpOp::LtEq => "<=",
            CmpOp::Gt => ">",
            _ => ">=",
        };
        if a.ty != b.ty && is_number(&a.ty) && is_number(&b.ty) && (a.ty == Type::Bool || b.ty == Type::Bool) {
            // `True` is 1.
            let number = |v: String, own: &Type, other: &Type| match (own, other) {
                (Type::Bool, Type::Float) => format!("(({}) as i64 as f64)", v),
                (Type::Bool, _) => format!("(({}) as i64)", v),
                _ => format!("({})", v),
            };
            let (l, r) = (self.operand_val(a, ctx), self.operand_val(b, ctx));
            return format!("({} {} {})", number(l, &a.ty, &b.ty), sym, number(r, &b.ty, &a.ty));
        }
        if a.ty.is_numeric() && b.ty.is_numeric() && a.ty != b.ty {
            let (l, r) = (self.operand_val(a, ctx), self.operand_val(b, ctx));
            // A small number is the same as a float.
            let is_small = |o: &Operand| {
                let e = match &o.source {
                    OperandSource::Expr(e) => *e,
                    OperandSource::Temp(_) => return false,
                };
                let e = match &e.kind {
                    ExprKind::Unary { op: UnaryOp::Neg, expr } => &**expr,
                    _ => e,
                };
                matches!(e.kind, ExprKind::Int(n) if n.unsigned_abs() <= 1 << 53)
            };
            if is_small(a) || is_small(b) {
                return format!("(({} as f64) {} ({} as f64))", l, sym, r);
            }
            let test = match op {
                CmpOp::Eq => "is_eq",
                CmpOp::NotEq => return format!("(!rat_compare_numbers({}, {}).is_some_and(|o| o.is_eq()))", l, r),
                CmpOp::Lt => "is_lt",
                CmpOp::LtEq => "is_le",
                CmpOp::Gt => "is_gt",
                _ => "is_ge",
            };
            return format!("(rat_compare_numbers({}, {}).is_some_and(|o| o.{}()))", l, r, test);
        }
        if let (Type::Class(x), Type::Class(y)) = (&a.ty, &b.ty) {
            // A class and its base class: compare both as the base class.
            if x != y {
                let base = if self.typed.is_subtype(x, y) { y } else { x };
                let (l, r) = (self.operand_val(a, ctx), self.operand_val(b, ctx));
                let up = |v: String, c: &String| {
                    if c == base {
                        v
                    } else {
                        format!("{}Dyn::from({})", escape_rust_type_name(base), v)
                    }
                };
                return format!("(({}) {} ({}))", up(l, x), sym, up(r, y));
            }
        }
        // Text that is written in the program needs no copy.
        let written = |o: &Operand| match &o.source {
            OperandSource::Expr(Expr { kind: ExprKind::Str(s), .. }) => Some(format!("{:?}", s)),
            _ => None,
        };
        if a.ty == Type::Str && b.ty == Type::Str && written(a).is_some() != written(b).is_some() {
            let mut text = |o: &Operand| match written(o) {
                Some(s) => s,
                None => format!("({}).as_str()", self.operand_ref(o, ctx)),
            };
            return format!("({} {} {})", text(a), sym, text(b));
        }
        // A call in `b` could change what is in `a`, and `d[k]` of a `defaultdict` changes `d`.
        let only_reads = |o: &Operand| match &o.source {
            OperandSource::Expr(e) => {
                let mut found = false;
                e.walk(&mut |e| found |= matches!(e.kind, ExprKind::Call { .. } | ExprKind::Await(_)));
                !found
            }
            OperandSource::Temp(_) => true,
        };
        if !a.ty.is_copy() && (a.is_place || b.is_place) && only_reads(a) && only_reads(b) {
            let (l, r) = (self.operand_ref(a, ctx), self.operand_ref(b, ctx));
            format!("(({}) {} ({}))", l, sym, r)
        } else {
            // Comparing a variable doesn't take its value.
            let mut value = |o: &Operand| match &o.source {
                OperandSource::Temp(t) => t.clone(),
                OperandSource::Expr(e) => self.emit_expr_val(e, ctx),
            };
            format!("(({}) {} ({}))", value(a), sym, value(b))
        }
    }

    /// `==` or `!=` between a `T | None` and None, a `T`, or another kind of option.
    fn emit_compare_optional(&mut self, op: CmpOp, a: &Operand, b: &Operand, ctx: &FnCtx) -> String {
        // What is it inside of the option in the variable `name`, which may be in a box?
        let inside = |ty: &Type, name: &str| match ty {
            Type::Optional(t) => Operand {
                ty: (**t).clone(),
                is_place: true,
                source: OperandSource::Temp(match self.typed.is_boxed(t) {
                    true => format!("(**{})", name),
                    false => format!("(*{})", name),
                }),
            },
            other => Operand {
                ty: other.clone(),
                is_place: true,
                source: OperandSource::Temp(format!("(*{})", name)),
            },
        };
        let (ta, tb) = (self.fresh_tmp(), self.fresh_tmp());
        let (l, r) = if a.is_place && b.is_place {
            (self.operand_ref(a, ctx), self.operand_ref(b, ctx))
        } else {
            (format!("&({})", self.operand_val(a, ctx)), format!("&({})", self.operand_val(b, ctx)))
        };
        let differs = op == CmpOp::NotEq;
        let test = match (&a.ty, &b.ty) {
            (_, Type::None) => format!("{}.is_none() != {}", ta, differs),
            (Type::None, _) => format!("{}.is_none() != {}", tb, differs),
            (Type::Optional(_), Type::Optional(_)) => {
                let both = self.emit_compare_pair(op, &inside(&a.ty, "__a"), &inside(&b.ty, "__b"), ctx);
                format!(
                    "match ({}, {}) {{ (Some(__a), Some(__b)) => {}, (None, None) => {}, _ => {} }}",
                    ta, tb, both, !differs, differs
                )
            }
            (Type::Optional(_), _) => {
                let some = self.emit_compare_pair(op, &inside(&a.ty, "__a"), &inside(&b.ty, &tb), ctx);
                format!("match {} {{ Some(__a) => {}, None => {} }}", ta, some, differs)
            }
            _ => {
                let some = self.emit_compare_pair(op, &inside(&a.ty, &ta), &inside(&b.ty, "__b"), ctx);
                format!("match {} {{ Some(__b) => {}, None => {} }}", tb, some, differs)
            }
        };
        format!("({{ let {} = {}; let {} = {}; {} }})", ta, l, tb, r, test)
    }

    fn emit_call(&mut self, call_id: NodeId, callee: &Expr, args: &[CallArg], ctx: &FnCtx) -> String {
        let changed = self.changed_by_call(call_id, callee, args);
        if changed.iter().any(|e| self.typed.place_root(e).is_some_and(is_global)) {
            let changed = changed.iter().map(|e| e.id).collect();
            return self.emit_call_with_global(call_id, callee, args, &changed, ctx);
        }
        let call = self.emit_plain_call(call_id, callee, args, ctx);
        // A `RatViewMut` puts the object back when it is dropped, which must happen right after
        // the call and not at the end of the whole statement.
        let mut has_view = false;
        for e in std::iter::once(callee).chain(args.iter().map(|a| &a.value)) {
            e.walk(&mut |x| {
                let class = self.typed.narrowed_class.get(&x.id);
                has_view |= class.is_some_and(|(_, c)| self.typed.dyn_classes.contains(c));
            });
        }
        if has_view && call.contains("_mut())") {
            let t = self.fresh_tmp();
            return format!("{{ let {} = {}; {} }}", t, call, t);
        }
        call
    }

    /// The arguments that a call may change, and the object of a method that may change it.
    fn changed_by_call<'e>(&self, call_id: NodeId, callee: &'e Expr, args: &'e [CallArg]) -> Vec<&'e Expr> {
        let Some(info) = self.typed.call_info.get(&call_id) else {
            return Vec::new();
        };
        let object = match &callee.kind {
            ExprKind::Attr { value, .. } => Some(&**value),
            _ => None,
        };
        let key = match &info.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassInit(c) => format!("{}::__init__", c),
            CallKind::ClassMethod { class_name: c, method: m }
            | CallKind::EnumMethod { enum_name: c, method: m }
            | CallKind::ProtocolMethod { protocol: c, method: m } => format!("{}::{}", c, m),
            CallKind::BuiltinMethod { .. } => return object.into_iter().collect(),
            _ => return Vec::new(),
        };
        let Some(sig) = self.typed.func_sigs.get(&key) else {
            return object.into_iter().collect();
        };
        let lent = self.given_param(call_id);
        let given = sig.param_modes.iter().zip(&info.arg_map).enumerate();
        let mut out: Vec<&Expr> = given
            .filter(|(pi, (mode, _))| **mode == ParamMode::BorrowMut || lent == Some(*pi))
            .filter_map(|(_, (_, i))| i.map(|i| &args[i].value))
            .collect();
        out.extend(object.filter(|_| sig.self_mut));
        out
    }

    /// A call that may change a shared variable. The arguments that could read it have to be
    /// ready before it is taken, and it has to be given back right after the call.
    fn emit_call_with_global(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        changed: &HashSet<NodeId>,
        ctx: &FnCtx,
    ) -> String {
        let (before, call) = self.emit_ready_call(call_id, callee, args, changed, ctx);
        if before.is_empty() && !call.contains(CHANGE) {
            return call;
        }
        let t = self.fresh_tmp();
        format!("{{ {}let {} = {}; {} }}", before, t, call, t)
    }

    /// The call, and what has to run before it.
    fn emit_ready_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        changed: &HashSet<NodeId>,
        ctx: &FnCtx,
    ) -> (String, String) {
        let mut ready = Vec::new();
        for a in args {
            if changed.contains(&a.value.id) || matches!(a.value.kind, ExprKind::Lambda { .. }) {
                continue;
            }
            let mut may_read = false;
            a.value.walk(&mut |e| {
                may_read |= match &e.kind {
                    ExprKind::Name(n) => is_global(n),
                    ExprKind::Call { .. } => !matches!(
                        self.typed.call_info.get(&e.id).map(|c| &c.kind),
                        Some(CallKind::Builtin(_) | CallKind::MathFn(_))
                    ),
                    _ => false,
                };
            });
            if may_read {
                let value = self.emit_expr_val(&a.value, ctx);
                let tmp = self.fresh_tmp();
                self.ready_args.insert(a.value.id, tmp.clone());
                ready.push((a.value.id, tmp, value));
            }
        }
        let call = self.emit_plain_call(call_id, callee, args, ctx);
        let mut before = String::new();
        for (id, tmp, value) in ready {
            self.ready_args.remove(&id);
            // Not every kind of call asks for the plain value.
            if call.contains(&tmp) {
                before.push_str(&format!("let mut {} = {}; ", tmp, value));
            }
        }
        (before, call)
    }

    /// `await f(xs)` where `f` changes `xs`: lends `xs` to the task and takes it back when the
    /// task ends, also if it ends with an error.
    fn emit_lending_await(&mut self, call: &Expr, ctx: &FnCtx) -> Option<String> {
        let ExprKind::Call { args, .. } = &call.kind else {
            return None;
        };
        let cinfo = self.typed.call_info.get(&call.id)?;
        let CallKind::UserFn(fname) = &cinfo.kind else {
            return None;
        };
        let sig = self.typed.func_sigs.get(fname)?;
        if !sig.is_async || !sig.param_modes.contains(&ParamMode::BorrowMut) {
            return None;
        }
        let modes = lent_modes(sig);
        let mut call_args =
            self.emit_mapped_args(&sig.params, &modes, &cinfo.arg_map, args, None, ctx);
        let mut before = String::new();
        let mut after = String::new();
        for (i, mode) in sig.param_modes.iter().enumerate() {
            if *mode != ParamMode::BorrowMut {
                continue;
            }
            let loan = self.fresh_tmp();
            before.push_str(&format!("let {} = RatLoan::new(); ", loan));
            let given = cinfo.arg_map[i].map(|ai| &args[ai].value);
            if let Some(arg) = given.filter(|a| self.typed.place_root(a).is_some()) {
                let (got, want) = (self.node_type(arg), &self.arg_type(arg, &sig.params[i].ty));
                let is_self = self.self_enum(arg, ctx).is_some();
                let place = if is_self {
                    "self".to_string()
                } else if self.is_repeatable(arg) {
                    self.emit_mut_ref(arg, ctx)
                } else {
                    // Evaluate `xs[next()]` only once.
                    let mut temps = Vec::new();
                    let place = self.emit_mut_place_with_temps(arg, ctx, &mut temps);
                    before.push_str(&join_lets(temps));
                    let value = format!("({}).clone()", place);
                    call_args.args[i] = self.coerce(value, &got, want);
                    format!("&mut {}", place)
                };
                let back = self.uncoerce("__rat_v", &got, want, is_self);
                after.push_str(&format!(
                    "if let Some(__rat_v) = {}.take() {{ *({}) = {}; }} ",
                    loan, place, back
                ));
            }
            call_args.args[i] = format!("{}.lend({})", loan, call_args.args[i]);
        }
        let (shared, types) = self.from_outside(sig);
        call_args.args.extend(shared);
        let task = format!("{}{}({})", Self::rust_fn_name(fname), types, call_args.args.join(", "));
        let outcome = if ctx.is_async && ctx.yields.is_none() {
            format!("RatOutcome({}).await", task)
        } else {
            format!("rat_outcome({})", task)
        };
        Some(format!(
            "{{ {}{}let __rat_ret = {}; {}rat_unwrap_outcome(__rat_ret) }}",
            call_args.before, before, outcome, after
        ))
    }

    fn emit_plain_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let Some(cinfo) = self.typed.call_info.get(&call_id).cloned() else {
            return "()".to_string();
        };
        match &cinfo.kind {
            CallKind::UserFn(f) if f == "copy__deepcopy" && self.typed.has_any_type => {
                let value = self.emit_ref(&args[0].value, ctx);
                let copy = if self.typed.shared.is_empty() { "Clone::clone" } else { "rat_deepcopy" };
                format!("{{ let __rat_x = {}; rat_any_deepcopy(|| {}(__rat_x)) }}", value, copy)
            }
            CallKind::UserFn(f) if f == "copy__deepcopy" && !self.typed.shared.is_empty() => {
                format!("rat_deepcopy({})", self.emit_ref(&args[0].value, ctx))
            }
            CallKind::UserFn(f) if f == "copy__copy" && self.is_shared_object(&args[0].value) => {
                format!("({}).rat_copy()", self.emit_ref(&args[0].value, ctx))
            }
            CallKind::UserFn(fname) => {
                let sig = self.typed.func_sigs.get(fname).unwrap();
                let mut modes = lent_modes(sig);
                if let Some(param) = self.given_param(call_id) {
                    modes[param] = ParamMode::BorrowMut;
                }
                self.lent_raw = self.given_arg(call_id, &cinfo.arg_map, args);
                let mut call_args =
                    self.emit_mapped_args(&sig.params, &modes, &cinfo.arg_map, args, None, ctx);
                for (arg, mode) in call_args.args.iter_mut().zip(&sig.param_modes) {
                    if sig.is_async && *mode == ParamMode::BorrowMut {
                        *arg = format!("RatLent::new({})", arg);
                    }
                }
                let (shared, types) = self.from_outside(sig);
                call_args.args.extend(shared);
                call_args.types = types;
                let rname = Self::rust_fn_name(fname);
                self.call_or_return(call_id, fname, &rname, &call_args)
            }
            CallKind::ExternFn { rust_path } => {
                let types: Vec<Type> = self
                    .extern_params(callee)
                    .unwrap_or_default();
                let n = types.len();
                let vals: Vec<(usize, &Expr, Option<Type>)> = cinfo
                    .arg_map
                    .iter()
                    .enumerate()
                    .filter_map(|(i, ai)| {
                        let t = types.get(i).cloned().filter(|_| i < n);
                        ai.map(|ai| (ai, &args[ai].value, t))
                    })
                    .collect();
                let (pre, mut rendered) = self.emit_in_call_order(&vals, ctx);
                // Functions of the runtime get their numbers from `replace_ints`.
                let is_rust = big_ints() && (rust_path.contains("::") || !rust_path.starts_with("rat_"));
                if is_rust {
                    for (v, t) in rendered.iter_mut().zip(&types) {
                        *v = big::convert(v, &self.rt(t), false, false);
                    }
                }
                let mut call = format!("{}({})", rust_path, rendered.join(", "));
                if is_rust {
                    let ret = self.typed.node_types.get(&call_id).map_or(String::new(), |t| self.rt(t));
                    call = big::convert(&call, &ret, true, false);
                }
                format!("{}{}", pre, call).with_optional_block(!pre.is_empty())
            }
            CallKind::ClassInit(cname) => {
                let key = format!("{}::__init__", cname);
                let sig = self.typed.func_sigs.get(&key).unwrap();
                let mut modes = sig.param_modes.clone();
                if let Some(param) = self.given_param(call_id) {
                    modes[param] = ParamMode::BorrowMut;
                }
                self.lent_raw = self.given_arg(call_id, &cinfo.arg_map, args);
                let call_args = self.emit_mapped_args(
                    &sig.params,
                    &modes,
                    &cinfo.arg_map,
                    args,
                    None,
                    ctx,
                );
                let rc = escape_rust_type_name(cname);
                let inner = self.call_or_return(call_id, &key, &format!("{}::__rat_new", rc), &call_args);
                if self.typed.dyn_classes.contains(cname) {
                    format!("{}Dyn::{}({})", rc, rc, self.held(cname, &inner))
                } else {
                    inner
                }
            }
            CallKind::ClassFieldInit(cname) => {
                let cinfo_cls = self.typed.classes.get(cname).unwrap();
                let rc = escape_rust_type_name(cname);
                // A struct literal evaluates its fields as written, so write the arguments first.
                let mut fields = Vec::new();
                for (i, f) in cinfo_cls.fields.iter().enumerate() {
                    let (order, val) = if let Some(Some(ai)) = cinfo.arg_map.get(i) {
                        // Move a value only when nothing can go wrong, or read it, any more.
                        let is_moved = self.is_taken(&args[*ai].value);
                        (if is_moved { usize::MAX } else { *ai }, self.emit_arg(&args[*ai].value, &f.ty, ctx))
                    } else if let Some(d) = &f.default {
                        (args.len(), self.emit_value_coerced(d, Some(&f.ty), &FnCtx::empty()))
                    } else {
                        (args.len(), "Default::default()".to_string())
                    };
                    fields.push((order, format!("{}: {}", escape_rust_ident(&f.name), val)));
                }
                fields.sort_by_key(|(order, _)| *order);
                let fields: Vec<String> = fields.into_iter().map(|(_, f)| f).collect();
                let inner = match self.typed.shared.contains(cname) {
                    true => format!("rat_share({}{} {{ {} }})", rc, SHARED_OBJECT, fields.join(", ")),
                    false => format!("{} {{ {} }}", rc, fields.join(", ")),
                };
                if self.typed.dyn_classes.contains(cname) {
                    format!("{}Dyn::{}({})", rc, rc, self.held(cname, &inner))
                } else {
                    inner
                }
            }
            CallKind::ClassMethod { class_name, method }
            | CallKind::EnumMethod {
                enum_name: class_name,
                method,
            } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let key = format!("{}::{}", class_name, method);
                if !self.typed.func_sigs[&key].self_mut {
                    let mut recv_str = self.emit_receiver(recv, ctx);
                    if self.is_touched(recv, args.iter()) && self.self_enum(recv, ctx).is_none() {
                        if self.is_shared_object(recv) || !self.keeps_object(recv, args) {
                            let object = format!("&(({}).clone())", recv_str);
                            return self.emit_method_on(call_id, &object, None, &key, &cinfo.arg_map, args, ctx);
                        }
                        // The arguments change the object, so they come first.
                        let root = root_name(recv);
                        return self.emit_method_on(call_id, &recv_str, root, &key, &cinfo.arg_map, args, ctx);
                    }
                    let modes = &self.typed.func_sigs[&key].param_modes;
                    if let Some(copy) =
                        self.receiver_copy(recv, &recv_str, &key, &cinfo.arg_map, args, modes)
                    {
                        recv_str = copy;
                    }
                    return self.emit_method_on(call_id, &recv_str, None, &key, &cinfo.arg_map, args, ctx);
                }
                let root = self.typed.place_root(recv);
                if root.is_some() && self.typed.returned_receiver(recv).is_some() {
                    // `c.add(1).add(2)`: both calls change `c`.
                    let mut temps = Vec::new();
                    let place = self.emit_mut_place_with_temps(recv, ctx, &mut temps);
                    let recv_str = format!("&mut {}", place);
                    let call =
                        self.emit_method_on(call_id, &recv_str, root, &key, &cinfo.arg_map, args, ctx);
                    return format!("{{ {}{} }}", join_lets(temps), call);
                }
                let recv_str = self.emit_mut_ref(recv, ctx);
                self.emit_method_on(call_id, &recv_str, root, &key, &cinfo.arg_map, args, ctx)
            }
            CallKind::ProtocolMethod { protocol, method } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let Some(pinfo) = self.typed.protocols.get(protocol) else {
                    return "()".to_string();
                };
                let Some(pm) = pinfo.methods.iter().find(|m| m.name == *method) else {
                    return "()".to_string();
                };
                let recv_root = if pm.self_mut {
                    self.typed.place_root(recv).map(|s| s.to_string())
                } else {
                    None
                };
                let call_args = self.emit_mapped_args(
                    &pm.params,
                    &pm.param_modes,
                    &cinfo.arg_map,
                    args,
                    recv_root.as_deref(),
                    ctx,
                );
                let recv_str = if pm.self_mut {
                    self.emit_mut_ref(recv, ctx)
                } else {
                    let recv_str = self.emit_ref(recv, ctx);
                    let key = format!("{}::{}", protocol, method);
                    self.receiver_copy(recv, &recv_str, &key, &cinfo.arg_map, args, &pm.param_modes)
                        .unwrap_or(recv_str)
                };
                let callee = format!("({}).{}", recv_str, escape_rust_ident(method));
                let key = format!("{}::{}", protocol, method);
                self.call_or_return(call_id, &key, &callee, &call_args)
            }
            CallKind::EnumVariant { enum_name, variant } => {
                let einfo = self.typed.enums.get(enum_name).unwrap().clone();
                let vi = einfo
                    .variants
                    .iter()
                    .find(|v| v.name == *variant)
                    .unwrap()
                    .clone();
                let re = escape_rust_type_name(enum_name);
                let rv = escape_rust_ident(variant);
                if vi.fields.is_empty() {
                    format!("{}::{}", re, rv)
                } else {
                    let vals: Vec<(usize, &Expr, Option<Type>)> = cinfo
                        .arg_map
                        .iter()
                        .enumerate()
                        .filter_map(|(pi, ai)| {
                            ai.map(|ai| (ai, &args[ai].value, Some(vi.fields[pi].1.clone())))
                        })
                        .collect();
                    let (pre, mut rendered) = self.emit_in_call_order(&vals, ctx);
                    for (r, (_, _, is_boxed)) in rendered.iter_mut().zip(&vi.fields) {
                        if *is_boxed {
                            *r = format!("std::boxed::Box::new({})", r);
                        }
                    }
                    format!("{}{}::{}({})", pre, re, rv, rendered.join(", "))
                        .with_optional_block(!pre.is_empty())
                }
            }
            CallKind::BuiltinMethod { method } => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                if self.typed.formats.contains_key(&call_id) {
                    return self.emit_format(call_id, args, ctx);
                }
                self.emit_builtin_method(call_id, recv, method, args, ctx)
            }
            CallKind::Builtin(bname) => {
                let result = self.typed.node_types.get(&call_id).cloned().unwrap_or(Type::Unknown);
                self.emit_builtin(call_id, bname, args, &cinfo.arg_map, &result, ctx)
            }
            CallKind::FileMethod(method) => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                if let Some(name) = method.strip_prefix(BINARY) {
                    let params: &'static [_] = match name {
                        "read" => &[("", Arg::IntOrNone, Some("None"))],
                        "write" => &[("", Arg::Bytes, None)],
                        "seek" => &[("", Arg::Int, None), ("", Arg::Int, Some("0"))],
                        _ => &[],
                    };
                    let is_same = matches!(name, "close" | "flush" | "fileno");
                    let function = if is_same { format!("rat_file_{}", name) } else { format!("rat_bin_{}", name) };
                    return self.emit_table_call(call_id, &function, Some(recv), params, args, ctx);
                }
                let r = self.emit_ref(recv, ctx);
                match method.as_str() {
                    "read" => format!("rat_file_read({})", r),
                    "readlines" => format!("rat_file_readlines({})", r),
                    "readline" => format!("rat_file_readline({})", r),
                    "write" => format!("rat_file_write({}, {})", r, self.emit_ref(&args[0].value, ctx)),
                    "close" => format!("rat_file_close({})", r),
                    "flush" => format!("rat_file_flush({})", r),
                    "fileno" => format!("rat_file_fileno({})", r),
                    _ => "()".to_string(),
                }
            }
            CallKind::OsFn(func) => match func.as_str() {
                "getenv" => {
                    let k = self.emit_ref(&args[0].value, ctx);
                    if args.len() == 2 {
                        let d_ty = self.typed.node_types.get(&args[1].value.id).cloned().unwrap_or(Type::Unknown);
                        if d_ty == Type::None {
                            format!("rat_os_getenv({})", k)
                        } else if matches!(d_ty, Type::Optional(_)) {
                            format!("rat_os_getenv({}).or({})", k, self.emit_expr_val(&args[1].value, ctx))
                        } else {
                            format!("rat_os_getenv({}).unwrap_or({})", k, self.emit_expr_val(&args[1].value, ctx))
                        }
                    } else {
                        format!("rat_os_getenv({})", k)
                    }
                }
                "exists" => format!("rat_os_exists({})", self.emit_ref(&args[0].value, ctx)),
                "read_text" => {
                    let path = self.emit_ref(&args[0].value, ctx);
                    self.emit_checked(call_id, "rat_os_read_text", &path)
                }
                "write_text" => {
                    let path = self.emit_ref(&args[0].value, ctx);
                    let args = format!("{}, {}", path, self.emit_ref(&args[1].value, ctx));
                    self.emit_checked(call_id, "rat_os_write_text", &args)
                }
                "remove" => {
                    let path = self.emit_ref(&args[0].value, ctx);
                    self.emit_checked(call_id, "rat_os_remove", &path)
                }
                "listdir" => {
                    if args.is_empty() {
                        "rat_os_listdir(\".\")".to_string()
                    } else {
                        let path = self.emit_ref(&args[0].value, ctx);
                        self.emit_checked(call_id, "rat_os_listdir", &path)
                    }
                }
                _ => "()".to_string(),
            },
            CallKind::SysFn(func) => match func.as_str() {
                "exit" => {
                    if args.is_empty() {
                        "rat_sys_exit(0)".to_string()
                    } else {
                        let value = self.emit_expr_val(&args[0].value, ctx);
                        match self.node_type(&args[0].value) {
                            Type::Str => format!("rat_sys_exit_with({})", value),
                            Type::None => "rat_sys_exit(0)".to_string(),
                            _ => format!("rat_sys_exit({})", value),
                        }
                    }
                }
                _ => "()".to_string(),
            },
            CallKind::CallableValue => self.emit_callable_call(call_id, callee, args, ctx),
            CallKind::IsInstance { targets } => {
                let value = &args[0].value;
                let ty = self.node_type(value);
                if ctx.has_self && matches!(&value.kind, ExprKind::Name(n) if n == "self") {
                    let is_it = targets.iter().any(|t| match &ty {
                        Type::Class(c) => self.is_instance_class(c, t),
                        _ => self.instance_test(&ty, t, "") == "true",
                    });
                    return is_it.to_string();
                }
                let is_place = is_place_expr(value);
                let v = if is_place {
                    self.emit_place(value, ctx)
                } else {
                    self.emit_expr_val(value, ctx)
                };
                if self.is_repeatable(value) && is_place {
                    return self.instance_tests(&ty, targets, &v);
                }
                let test = self.instance_tests(&ty, targets, "__rat_i");
                if is_place {
                    format!("{{ let _ = &{}; {} }}", v, self.instance_tests(&ty, targets, &v))
                } else {
                    format!("{{ let __rat_i = {}; {} }}", v, test)
                }
            }
            CallKind::Spawn(fname) => {
                let sig = self.typed.func_sigs.get(fname).unwrap().clone();
                let mut lets = Vec::new();
                let mut inner_binds = String::new();
                let mut pass_args = Vec::new();
                for (pi, opt_ai) in cinfo.arg_map.iter().enumerate() {
                    let p = &sig.params[pi];
                    let empty = FnCtx::empty();
                    let (order, expr_ref, c) = if let Some(ai) = opt_ai {
                        (*ai, &args[*ai].value, ctx)
                    } else if let Some(d) = &p.default {
                        (args.len(), d, &empty)
                    } else {
                        pass_args.push("Default::default()".to_string());
                        continue;
                    };
                    let tmp = self.fresh_tmp();
                    let inner_tmp = self.fresh_tmp();
                    let v = self.emit_value_coerced(expr_ref, Some(&p.ty), c);
                    lets.push((order, format!("let {} = {}; ", tmp, v)));
                    inner_binds.push_str(&format!("let mut {} = {}; ", inner_tmp, tmp));
                    let mode = sig.param_modes.get(pi).copied().unwrap_or(ParamMode::Owned);
                    match mode {
                        ParamMode::Owned => pass_args.push(inner_tmp),
                        ParamMode::Borrow => pass_args.push(format!("&{}", inner_tmp)),
                        ParamMode::BorrowMut => pass_args.push(format!("&mut {}", inner_tmp)),
                    }
                }
                lets.sort_by_key(|(order, _)| *order);
                let pre: String = lets.into_iter().map(|(_, l)| l).collect();
                let rname = match &sig.extern_rust_path {
                    Some(rp) => rp.clone(),
                    None => Self::rust_fn_name(fname),
                };
                format!(
                    "{{ {}rat_spawn_thread(move || {{ {}std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {}({}))) }}) }}",
                    pre,
                    inner_binds,
                    rname,
                    pass_args.join(", ")
                )
            }
            CallKind::TaskJoin => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                format!("({}).wait()", self.emit_ref(recv, ctx))
            }
            CallKind::MutexNew => {
                let v = self.emit_expr_val(&args[0].value, ctx);
                format!("RatMutex::new({})", v)
            }
            CallKind::MutexGet => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                format!("({}).get()", self.emit_ref(recv, ctx))
            }
            CallKind::MutexSet => {
                let ExprKind::Attr { value: recv, .. } = &callee.kind else {
                    return "()".to_string();
                };
                let inner_ty = match self.typed.node_types.get(&recv.id) {
                    Some(Type::Mutex(t)) => Some((**t).clone()),
                    _ => None,
                };
                let v = self.emit_value_coerced(&args[0].value, inner_ty.as_ref(), ctx);
                let m = self.emit_ref(recv, ctx);
                // `m.set(m.get() + 1)`: hold the lock from the read to the write. Only when
                // nothing else is called meanwhile, so this can't cause a deadlock.
                let mut reads_itself = false;
                args[0].value.walk(&mut |e| {
                    let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
                    reads_itself |= matches!(kind, Some(CallKind::MutexGet));
                });
                let same_mutex = |k: &CallKind, callee: &Expr| {
                    matches!(k, CallKind::MutexGet)
                        && matches!(&callee.kind,
                            ExprKind::Attr { value, .. } if same_place(value, recv))
                };
                if reads_itself && self.calls_only(&args[0].value, &same_mutex) {
                    let g = self.fresh_tmp();
                    format!("{{ let {} = ({}).guard(); ({}).set({}); }}", g, m, m, v)
                } else {
                    format!("({}).set({})", m, v)
                }
            }
            CallKind::MathFn(mname) => self.emit_math_fn(call_id, mname, args, ctx),
        }
    }

    /// Call a function value. Arguments are copied into a tuple; anything the function changed is
    /// then copied back, matching how direct calls treat modified parameters.
    fn emit_callable_call(
        &mut self,
        call_id: NodeId,
        callee: &Expr,
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let param_tys = match self.typed.node_types.get(&callee.id) {
            Some(Type::Fn(ps, _)) => ps.clone(),
            _ => Vec::new(),
        };
        let func = self.emit_expr_val(callee, ctx);
        let tup_var = self.fresh_tmp();
        let mut vals = String::new();
        let mut write_back = String::new();
        for (i, a) in args.iter().enumerate() {
            vals.push_str(&self.emit_value_coerced(&a.value, param_tys.get(i), ctx));
            vals.push_str(", ");
            if self.wants_write_back(&a.value, param_tys.get(i), ctx) {
                let place = self.emit_mut_ref(&a.value, ctx);
                write_back.push_str(&format!("*({}) = {}.{}; ", place, tup_var, i));
            }
        }
        let returns = self.can_return_from(call_id);
        let wrap = |cg: &Self, call: String| if returns { cg.or_return(&call) } else { call };
        let call = if returns { "call_or" } else { "call" };
        if write_back.is_empty() {
            return wrap(self, format!("({}).{}(&mut ({}))", func, call, vals));
        }
        let ret_var = self.fresh_tmp();
        let call = format!(
            "{{ let mut {tup_var} = ({vals}); let {ret_var} = ({func}).{call}(&mut {tup_var}); {write_back}{ret_var} }}"
        );
        wrap(self, call)
    }

    fn wants_write_back(&self, arg: &Expr, param_ty: Option<&Type>, ctx: &FnCtx) -> bool {
        let Some(root) = self.typed.place_root(arg) else {
            return false;
        };
        let ty = self.typed.node_types.get(&arg.id);
        if ty != param_ty || !ty.is_some_and(|t| t.is_mutable_value()) {
            return false;
        }
        // A moved variable is never read again.
        if self.is_last_use(&arg.id) {
            return false;
        }
        if root == "self" && ctx.has_self {
            let is_whole_self = matches!(arg.kind, ExprKind::Name(_));
            let is_dyn = matches!(ty, Some(Type::Class(c)) if self.typed.dyn_classes.contains(c));
            return ctx.self_mut && !(is_whole_self && is_dyn) && self.is_repeatable(arg);
        }
        ctx.param_modes.get(root) != Some(&ParamMode::Borrow) && self.is_repeatable(arg)
    }

    /// Can `expr` be evaluated twice with the same result and no extra side effects?
    pub fn is_repeatable(&self, expr: &Expr) -> bool {
        self.calls_only(expr, &|_, _| false)
    }

    /// Is it clear that the calls in `index` only read, so that `value` can be in use meanwhile?
    fn leaves_place(&self, value: &Expr, index: &Expr) -> bool {
        // Other functions could change a global variable or a shared object.
        let is_local = self.typed.shared.is_empty() && root_name(value).is_some_and(|r| !is_global(r));
        self.calls_only(index, &|kind, _| match kind {
            CallKind::ClassMethod { class_name, method } if class_name == "collections__deque" => {
                matches!(method.as_str(), "side" | "offset" | "__len__")
            }
            CallKind::UserFn(_) | CallKind::ClassMethod { .. } if is_local => {
                let is_dyn = matches!(kind, CallKind::ClassMethod { class_name, .. } if self.typed.dyn_classes.contains(class_name));
                let sig = kind.function_key().and_then(|k| self.typed.func_sigs.get(&k));
                !is_dyn && sig.is_some_and(|s| !s.self_mut && !s.is_async && s.param_modes.iter().all(|m| *m != ParamMode::BorrowMut))
            }
            _ => false,
        })
    }

    /// Are all calls inside `expr` to side-effect-free builtins, or accepted by `also`?
    fn calls_only(&self, expr: &Expr, also: &dyn Fn(&CallKind, &Expr) -> bool) -> bool {
        let mut ok = true;
        expr.walk(&mut |e| {
            match &e.kind {
                ExprKind::Await(_) => ok = false,
                ExprKind::Call { callee, args } => {
                    let kind = self.typed.call_info.get(&e.id).map(|c| &c.kind);
                    ok &= match kind {
                        Some(CallKind::MathFn(_)) => true,
                        // `key` can be any function.
                        Some(CallKind::Builtin(_))
                            if args.iter().any(|a| a.name.as_deref() == Some("key")) => false,
                        Some(CallKind::Builtin(b)) => matches!(
                            b.as_str(),
                            "len" | "str" | "int" | "float" | "bool" | "abs" | "min" | "max"
                                | "sum" | "sorted" | "round" | "range" | "repr" | "divmod"
                                | "ord" | "chr" | "bin" | "oct" | "hex" | "pow"
                        ),
                        Some(k) => also(k, callee),
                        None => false,
                    };
                }
                _ => {}
            }
        });
        ok
    }

    /// Calls the method `key` on the Rust expression `recv`. `mut_root` is the variable that a
    /// method taking `&mut self` changes.
    /// Calls the user function or method `key` as `callee`. If the code here can return an
    /// exception, uses the version of the function that does too.
    fn call_or_return(&self, call_id: NodeId, key: &str, callee: &str, args: &MappedArgs) -> String {
        let callee = match self.given_param(call_id) {
            Some(param) => format!("{}{}", callee, version_suffix(param)),
            None => callee.to_string(),
        };
        if self.raising.fns.contains(key) && self.can_return_from(call_id) {
            self.or_return(&args.call(&format!("{}{}", callee, RETURNS_ERR)))
        } else {
            args.call(&callee)
        }
    }

    fn given_arg(&self, call_id: NodeId, arg_map: &[Option<usize>], args: &[CallArg]) -> Option<NodeId> {
        let param = self.given_param(call_id)?;
        let arg = &args[arg_map[param]?].value;
        // A parameter that can't be None gets the object inside.
        let key = match &self.typed.call_info.get(&call_id)?.kind {
            CallKind::UserFn(f) => f.clone(),
            CallKind::ClassMethod { class_name, method } => format!("{}::{}", class_name, method),
            CallKind::ClassInit(class) => format!("{}::__init__", class),
            _ => return None,
        };
        Self::fits(&self.typed.func_sigs[&key].params[param].ty, &self.declared_type(arg)).then_some(arg.id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn emit_method_on(
        &mut self,
        call_id: NodeId,
        recv: &str,
        mut_root: Option<&str>,
        key: &str,
        arg_map: &[Option<usize>],
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let sig = self.typed.func_sigs.get(key).unwrap();
        self.lent_raw = self.given_arg(call_id, arg_map, args);
        let mut modes = sig.param_modes.clone();
        if let Some(param) = self.given_param(call_id) {
            modes[param] = ParamMode::BorrowMut;
        }
        let mut call_args = self.emit_mapped_args(&sig.params, &modes, arg_map, args, mut_root, ctx);
        if self.given_param(call_id).is_some() && is_super_init_key(key) {
            // Here it says how to undo what it did.
            let undo = if self.guarded.is_some() { "&mut __rat_undo" } else { "&mut None" };
            call_args.args.push(undo.to_string());
        }
        let method = key.rsplit("::").next().unwrap_or(key);
        // `super().m()` calls the method of just this class. Its object is an "or a subclass" enum
        // if functions inside the method share it.
        let class = key.split("::").next().unwrap_or_default();
        let is_super = method.starts_with("__rat_super_") && recv.contains(crate::nest::SHARED);
        let recv = match is_super && self.typed.dyn_classes.contains(class) {
            true => {
                let rc = escape_rust_type_name(class);
                format!("match {} {{ {}Dyn::{}(v) => v, _ => unreachable!() }}", recv, rc, rc)
            }
            false => recv.to_string(),
        };
        let callee = format!("({}).{}", recv, escape_rust_ident(method));
        self.call_or_return(call_id, key, &callee, &call_args)
    }

    /// The parameter types of an `extern` function.
    fn extern_params(&self, callee: &Expr) -> Option<Vec<Type>> {
        let ExprKind::Name(n) = &callee.kind else {
            return None;
        };
        let sig = self.typed.func_sigs.get(n)?;
        Some(sig.params.iter().map(|p| p.ty.clone()).collect())
    }

    /// Calls the function `function` of the runtime with `recv` and with `args`, as `params`
    /// describe them.
    fn emit_table_call(
        &mut self,
        call_id: NodeId,
        function: &str,
        recv: Option<&Expr>,
        params: &[(&str, Arg, Option<&str>)],
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let map = self.typed.call_info.get(&call_id).map(|i| i.arg_map.clone()).unwrap_or_default();
        let mut parts = Vec::new();
        if let Some(recv) = recv {
            parts.push(match self.node_type(recv).is_copy() {
                true => self.emit_expr_val(recv, ctx),
                false => self.emit_ref(recv, ctx),
            });
        }
        for (i, (_, arg, default)) in params.iter().enumerate() {
            let given = map.get(i).copied().flatten().and_then(|i| args.get(i)).map(|a| &a.value);
            let is_none = given.is_some_and(|v| matches!(v.kind, ExprKind::None));
            let text = match (given, arg) {
                (None, _) => default.unwrap_or_default().to_string(),
                (_, Arg::StrOrNone | Arg::IntOrNone | Arg::BytesOrNone) if is_none => "None".to_string(),
                (Some(v), Arg::Str) => format!("({}).as_str()", self.emit_ref(v, ctx)),
                (Some(v), Arg::StrOrNone) => format!("Some(({}).as_str())", self.emit_ref(v, ctx)),
                (Some(v), Arg::IntOrNone) => format!("Some({})", self.emit_expr_val(v, ctx)),
                (Some(v), Arg::Bytes) => self.emit_ref(v, ctx),
                (Some(v), Arg::BytesOrNone) => format!("Some(&({})[..])", self.emit_ref(v, ctx)),
                (Some(v), Arg::BytesOrInt) if self.node_type(v) == Type::Int => format!("&[rat_byte({})]", self.emit_expr_val(v, ctx)),
                (Some(v), Arg::BytesOrInt) => self.emit_ref(v, ctx),
                (Some(v), Arg::BytesItems) => format!("({}).collect::<Vec<RatBytes>>()", self.emit_items(v, ctx)),
                (Some(v), Arg::Int | Arg::Bool) => self.emit_expr_val(v, ctx),
                (Some(v), Arg::Many | Arg::ManyBytes) => {
                    let items = match &v.kind {
                        ExprKind::Tuple(items) => items.iter().collect(),
                        _ => vec![v],
                    };
                    let items: Vec<String> =
                        items.into_iter().map(|v| format!("({}){}", self.emit_ref(v, ctx), if *arg == Arg::Many { ".as_str()" } else { "[..].as_ref()" })).collect();
                    format!("&[{}]", items.join(", "))
                }
            };
            parts.push(text);
        }
        format!("{}({})", function, parts.join(", "))
    }

    /// Where the sort or reversal `call_id` has to note the old order, if anywhere.
    fn noted_order(&self, call_id: NodeId) -> Option<String> {
        let (call, order) = self.noted_order.as_ref()?;
        (*call == call_id).then(|| format!("{}.as_mut()", order))
    }

    /// Can sorting the list type `list` compare values whose order may contradict itself, other
    /// than NaNs? Classes can, with their own `__lt__`. `args` are those of the sort.
    fn may_order_oddly(&self, list: &Type, args: &[CallArg]) -> bool {
        fn is_odd(ty: &Type) -> bool {
            match ty {
                Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::None => false,
                Type::List(t) | Type::Optional(t) => is_odd(t),
                Type::Tuple(items) => items.iter().any(is_odd),
                _ => true,
            }
        }
        match args.iter().find(|a| a.name.as_deref() == Some("key")) {
            Some(key) => match self.node_type(&key.value) {
                Type::Fn(_, result) => is_odd(&result),
                _ => true,
            },
            None => is_odd(list),
        }
    }

    /// Does the lambda with this body surely leave what it is given as it is?
    fn only_reads(&self, body: &Expr) -> bool {
        let mut ok = !self.has_changing_operators();
        body.walk(&mut |e| {
            ok &= match &e.kind {
                ExprKind::Lambda { .. } | ExprKind::Await(_) => false,
                ExprKind::Call { callee, .. } => {
                    let key = match self.typed.call_info.get(&e.id).map(|c| &c.kind) {
                        Some(CallKind::Builtin(_)) => return,
                        Some(CallKind::BuiltinMethod { method, .. }) => {
                            if let ExprKind::Attr { value, .. } = &callee.kind {
                                let ty = self.node_type(value);
                                let is_dict = matches!(ty, Type::Dict(_, _));
                                let is_list = matches!(ty, Type::List(_));
                                ok &= !is_mutating_builtin_method(is_list, is_dict, method);
                            }
                            return;
                        }
                        Some(CallKind::UserFn(f)) => f.clone(),
                        Some(CallKind::ClassMethod { class_name, method }) => format!("{}::{}", class_name, method),
                        _ => {
                            ok = false;
                            return;
                        }
                    };
                    self.typed.func_sigs.get(&key).is_some_and(|s| {
                        !s.self_mut && !s.is_async && !s.param_modes.contains(&ParamMode::BorrowMut)
                    })
                }
                _ => true,
            }
        });
        ok
    }

    /// Can the arguments after the one at `i` change the object that it stands for in place?
    fn is_changed_later(&self, args: &[CallArg], i: usize) -> bool {
        let e = &args[i].value;
        if self.is_shared_object(e) {
            return false;
        }
        if let Some((_, class, field)) = self.typed.shared_part(e).filter(|_| self.node_type(e).is_mutable_value()) {
            let part = (class.to_string(), field.to_string());
            return !self.replaced_by(&args[i + 1..]).contains(&part.1)
                && args[i + 1..].iter().any(|a| self.changes_in(&a.value).fields.contains(&part));
        }
        let Some(root) = root_name(e).filter(|_| self.node_type(e).is_mutable_value()) else {
            return false;
        };
        let mut uses = Vec::new();
        for a in &args[i + 1..] {
            a.value.walk(&mut |x| {
                if matches!(x.kind, ExprKind::Call { .. }) && !self.is_repeatable(x) {
                    uses.push(x);
                }
            });
        }
        uses.retain(|x| {
            let mut found = false;
            x.walk(&mut |y| found |= matches!(&y.kind, ExprKind::Name(n) if n == root));
            found
        });
        // If the place may hold another object afterwards, then this is about the old one.
        !uses.is_empty() && (self.keeps_object(e, &args[i + 1..]) || uses.iter().all(|x| only_uses(x, e, root)))
    }

    /// Can `later`, which runs after the place `e` was looked up, change the variable it is in?
    fn is_touched<'e>(&self, e: &Expr, mut later: impl Iterator<Item = &'e CallArg>) -> bool {
        if !is_place_expr(e) || self.node_type(e).is_copy() {
            return false;
        }
        let is_plain = matches!(e.kind, ExprKind::Name(_));
        let is_object = self.is_shared_object(e);
        let Some(root) = root_name(e).filter(|_| !(is_plain && is_object)) else { return false };
        later.any(|a| {
            let mut found = false;
            a.value.walk(&mut |x| {
                if !found && matches!(x.kind, ExprKind::Call { .. }) && !self.is_repeatable(x) {
                    x.walk(&mut |y| found |= is_object || matches!(&y.kind, ExprKind::Name(n) if n == root));
                }
            });
            found
        })
    }

    /// The names of the fields that the calls in `args` can give a new value.
    fn replaced_by(&self, args: &[CallArg]) -> HashSet<&String> {
        let mut replaced = HashSet::new();
        for a in args {
            a.value.walk(&mut |x| {
                let Some(info) = self.typed.call_info.get(&x.id) else { return };
                match (&info.kind, info.kind.function_key()) {
                    (CallKind::Builtin(_) | CallKind::BuiltinMethod { .. } | CallKind::MathFn(_), _) => {}
                    (CallKind::ClassMethod { class_name, .. }, _) if self.typed.dyn_classes.contains(class_name) => {
                        replaced.extend(&self.replaced_fields)
                    }
                    (_, Some(key)) => replaced.extend(self.replaced_in_calls.get(&key).into_iter().flatten()),
                    _ => replaced.extend(&self.replaced_fields),
                }
            });
        }
        replaced
    }

    /// Does the place `e` keep its object while the calls in `args` run?
    fn keeps_object(&self, e: &Expr, args: &[CallArg]) -> bool {
        fn keeps(e: &Expr, replaced: &HashSet<&String>) -> bool {
            match &e.kind {
                ExprKind::Attr { value, name } => !replaced.contains(name) && keeps(value, replaced),
                ExprKind::Name(_) => true,
                _ => false,
            }
        }
        keeps(e, &self.replaced_by(args))
    }

    /// If working out `e`, which comes after the shared object that `place` is a part of, can do
    /// more than read, the object has to be looked up first. Gives its id, a variable for it, and
    /// its value.
    pub fn object_first(&mut self, place: &Expr, e: &[&Expr], ctx: &FnCtx) -> Option<(NodeId, String, String)> {
        let (object, ..) = self.typed.shared_part(place)?;
        if matches!(object.kind, ExprKind::Name(_))
            || self.ready_args.contains_key(&object.id)
            || self.is_repeatable(object) && e.iter().all(|e| self.is_repeatable(e))
        {
            return None;
        }
        let value = self.emit_expr_val(object, ctx);
        let tmp = self.fresh_tmp();
        self.ready_args.insert(object.id, tmp.clone());
        Some((object.id, tmp, value))
    }

    /// Must arguments be stored in variables first, to run in the order they are written?
    /// `order` lists the position in the call of each value, in parameter order.
    fn needs_call_order(&self, vals: &[(usize, &Expr)]) -> bool {
        vals.windows(2).any(|w| w[0].0 > w[1].0)
            && vals.iter().filter(|(_, e)| !self.is_repeatable(e)).count() > 0
    }

    /// Emits values given in parameter order as (position in the call, value, wanted type).
    /// Returns the `let`s to run first, if any, and the values.
    fn emit_in_call_order(
        &mut self,
        vals: &[(usize, &Expr, Option<Type>)],
        ctx: &FnCtx,
    ) -> (String, Vec<String>) {
        let order: Vec<(usize, &Expr)> = vals.iter().map(|(i, e, _)| (*i, *e)).collect();
        let mut out: Vec<String> =
            vals.iter().map(|(_, e, t)| self.emit_arg(e, t.as_ref().unwrap_or(&Type::Unknown), ctx)).collect();
        if !self.needs_call_order(&order) {
            return (String::new(), out);
        }
        let mut lets = Vec::new();
        for (v, (i, _)) in out.iter_mut().zip(&order) {
            let tmp = self.fresh_tmp();
            lets.push((*i, format!("let {} = {}; ", tmp, v)));
            *v = tmp;
        }
        lets.sort_by_key(|(i, _)| *i);
        (lets.into_iter().map(|(_, l)| l).collect(), out)
    }

    /// The type that `arg` is passed as, for a parameter declared as `declared`.
    fn arg_type(&self, arg: &Expr, declared: &Type) -> Type {
        let known = self.typed.arg_types.get(&arg.id).filter(|t| !t.has_unresolved_var());
        known.filter(|t| **t != Type::Unknown).unwrap_or(declared).clone()
    }

    /// Emits the arguments of a call to a user function.
    fn emit_mapped_args(
        &mut self,
        params: &[crate::check::ParamInfo],
        modes: &[ParamMode],
        arg_map: &[Option<usize>],
        args: &[CallArg],
        mut_recv_root: Option<&str>,
        ctx: &FnCtx,
    ) -> MappedArgs {
        let lent_raw = self.lent_raw.take();
        let mut mut_roots: HashSet<String> = HashSet::new();
        if let Some(r) = mut_recv_root {
            mut_roots.insert(r.to_string());
        }
        let mut has_any_mut = mut_recv_root.is_some();
        for (pi, opt_ai) in arg_map.iter().enumerate() {
            let mode = modes.get(pi).copied().unwrap_or(ParamMode::Owned);
            if mode == ParamMode::BorrowMut {
                has_any_mut = true;
                if let Some(ai) = opt_ai {
                    if let Some(r) = self.typed.place_root(&args[*ai].value) {
                        mut_roots.insert(r.to_string());
                    }
                }
            }
        }
        let given: Vec<(usize, &Expr)> =
            arg_map.iter().flatten().map(|ai| (*ai, &args[*ai].value)).collect();
        let late: Vec<bool> = (0..args.len()).map(|i| self.is_changed_later(args, i)).collect();
        let reorder = self.needs_call_order(&given) || late.contains(&true);
        let defaults_ctx = FnCtx::empty();

        // (position in the call, `let`), sorted at the end.
        let mut lets: Vec<(usize, String)> = Vec::new();
        let mut out = MappedArgs::default();
        let mut objects = Vec::new();

        for (pi, p) in params.iter().enumerate() {
            let mode = modes.get(pi).copied().unwrap_or(ParamMode::Owned);
            let (order, expr_ref, ctx) = if let Some(Some(ai)) = arg_map.get(pi) {
                (*ai, &args[*ai].value, ctx)
            } else if let Some(d) = &p.default {
                (args.len(), d, &defaults_ctx)
            } else {
                out.args.push("Default::default()".to_string());
                continue;
            };
            // `f(xs, xs.pop())` gives `f` the list as it is after the `pop`.
            if late.get(order) == Some(&true) {
                let later: Vec<&Expr> = args[order + 1..].iter().map(|a| &a.value).collect();
                if let Some((id, tmp, v)) = self.object_first(expr_ref, &later, ctx) {
                    lets.push((order, format!("let {} = {}; ", tmp, v)));
                    objects.push(id);
                }
            }
            let order = if late.get(order) == Some(&true) { order + args.len() + 1 } else { order };
            let mut in_temp = |this: &mut Self, v: String| {
                let tmp = this.fresh_tmp();
                lets.push((order, format!("let mut {} = {}; ", tmp, v)));
                tmp
            };
            let want = self.arg_type(expr_ref, &p.ty);
            let got_ty = self.node_type(expr_ref);
            let unboxed = self.is_unboxed(&p.ty, &want);
            let converts = unboxed
                || got_ty != want
                    && !matches!(got_ty, Type::Unknown)
                    && self.coerce("x".to_string(), &got_ty, &want) != "x";
            let is_self = self.self_enum(expr_ref, ctx).is_some();

            match mode {
                ParamMode::Owned => {
                    let v = self.emit_arg(expr_ref, &p.ty, ctx);
                    if has_any_mut || reorder {
                        let tmp = in_temp(self, v);
                        out.args.push(tmp);
                    } else {
                        out.args.push(v);
                    }
                }
                ParamMode::Borrow => {
                    let aliases_mut = self.typed.place_root(expr_ref)
                        .map(|r| mut_roots.contains(r))
                        .unwrap_or(false);
                    let by_value = converts || is_self || !is_place_expr(expr_ref);
                    if aliases_mut || (by_value && (has_any_mut || reorder)) {
                        let v = self.emit_arg(expr_ref, &p.ty, ctx);
                        let tmp = in_temp(self, v);
                        out.args.push(format!("&{}", tmp));
                    } else if converts {
                        let v = self.emit_arg(expr_ref, &p.ty, ctx);
                        out.args.push(format!("&({})", v));
                    } else {
                        let r = self.emit_ref(expr_ref, ctx);
                        let is_late = args.iter().position(|a| a.value.id == expr_ref.id).is_some_and(|i| late[i]);
                        let after = args.iter().skip_while(|a| a.value.id != expr_ref.id).skip(1);
                        // `f(c.name, c.rename())` gives `f` the old name.
                        match !is_late && self.is_touched(expr_ref, after) {
                            true => out.args.push(format!("&(({}).clone())", r)),
                            false => out.args.push(r),
                        }
                    }
                }
                ParamMode::BorrowMut if lent_raw == Some(expr_ref.id) && self.typed.apart_args.contains(&expr_ref.id) => {
                    self.lent_raw = lent_raw;
                    let place = self.emit_mut_ref(expr_ref, ctx);
                    self.lent_raw = None;
                    let tmp = in_temp(self, format!("{} as *mut _", place));
                    out.args.push(format!("unsafe {{ &mut *{} }}", tmp));
                }
                ParamMode::BorrowMut if lent_raw == Some(expr_ref.id) => {
                    self.lent_raw = lent_raw;
                    out.args.push(self.emit_mut_ref(expr_ref, ctx));
                    self.lent_raw = None;
                }
                ParamMode::BorrowMut if self.typed.apart_args.contains(&expr_ref.id) && !converts && !is_self => {
                    // The method doesn't use this part of its object.
                    let place = self.emit_mut_ref(expr_ref, ctx);
                    let tmp = in_temp(self, format!("{} as *mut _", place));
                    out.args.push(format!("unsafe {{ &mut *{} }}", tmp));
                }
                ParamMode::BorrowMut if converts || is_self => {
                    // `f(sub)` where `f` changes its `Base` parameter: pass a copy as the base
                    // class, then take the changed object back.
                    let v = self.emit_arg(expr_ref, &p.ty, ctx);
                    let tmp = in_temp(self, v);
                    if is_place_expr(expr_ref)
                        && self.is_repeatable(expr_ref)
                        && !self.is_last_use(&expr_ref.id)
                    {
                        let place = if is_self {
                            "self".to_string()
                        } else {
                            self.emit_mut_ref(expr_ref, ctx)
                        };
                        let given = if unboxed {
                            format!("({}).map(std::boxed::Box::new)", tmp)
                        } else {
                            tmp.clone()
                        };
                        let back = self.uncoerce(&given, &got_ty, &want, is_self);
                        out.after.push_str(&format!("*({}) = {}; ", place, back));
                    }
                    out.args.push(format!("&mut {}", tmp));
                }
                ParamMode::BorrowMut => {
                    let r = self.emit_mut_ref(expr_ref, ctx);
                    if reorder && !is_place_expr(expr_ref) {
                        let v = self.emit_arg(expr_ref, &p.ty, ctx);
                        let tmp = in_temp(self, v);
                        out.args.push(format!("&mut {}", tmp));
                    } else {
                        out.args.push(r);
                    }
                }
            }
        }
        objects.iter().for_each(|id| drop(self.ready_args.remove(id)));
        lets.sort_by_key(|(order, _)| *order);
        out.before = lets.into_iter().map(|(_, l)| l).collect();
        out
    }

    /// The opposite of `coerce`: takes a `was` back out of the variable `v` of type `now`.
    /// `plain` asks for the struct of the class itself rather than its "or a subclass" enum.
    fn uncoerce(&self, v: &str, was: &Type, now: &Type, plain: bool) -> String {
        if was == now && !plain {
            return v.to_string();
        }
        match (was, now) {
            (Type::Optional(w), Type::Optional(n)) => {
                let item = self.uncoerce("__rat_x", w, n, false);
                match self.typed.is_boxed(w) {
                    true => format!(
                        "({}).map(|__rat_b| {{ let __rat_x = *__rat_b; std::boxed::Box::new({}) }})",
                        v, item
                    ),
                    false => format!("({}).map(|__rat_x| {})", v, item),
                }
            }
            (_, Type::Optional(n)) => {
                let item = self.uncoerce("__rat_x", was, n, plain);
                let unbox = if self.typed.is_boxed(n) { "*__rat_b" } else { "__rat_b" };
                format!(
                    "match {} {{ Some(__rat_b) => {{ let __rat_x = {}; {} }}, None => rat_raise(\"TypeError\", \"the function replaced its argument with None\".to_string()) }}",
                    v, unbox, item
                )
            }
            (Type::Union(_), Type::Union(_)) => v.to_string(),
            (_, Type::Union(ts)) => {
                let Some(member) = self.typed.member_for(ts, was) else {
                    return v.to_string();
                };
                let object = if member.is_boxed_member() { "*__rat_u" } else { "__rat_u" };
                let item = self.uncoerce("__rat_x", was, member, plain);
                format!(
                    "match {} {{ {}(__rat_u) => {{ let __rat_x = {}; {} }}, _ => rat_raise(\"TypeError\", \"the function replaced its argument with a value of another type\".to_string()) }}",
                    v, member.variant(), object, item
                )
            }
            (Type::Union(ts), Type::Class(_) | Type::Protocol(_)) => {
                let from = self.rt(now);
                let mut arms = String::new();
                for t in ts {
                    let Type::Class(c) = t else { continue };
                    let subclasses = self.typed.class_descendants.get(c).into_iter().flatten();
                    for k in std::iter::once(c).chain(subclasses) {
                        let object = if self.boxed_classes.contains(k) { "*__rat_o" } else { "__rat_o" };
                        let object = match self.typed.dyn_classes.contains(k) {
                            true => format!("{}Dyn::from({})", escape_rust_type_name(k), object),
                            false => object.to_string(),
                        };
                        let value = self.coerce(object, &Type::Class(k.clone()), was);
                        arms.push_str(&format!("{}::{}(__rat_o) => {}, ", from, escape_rust_type_name(k), value));
                    }
                }
                format!(
                    "match {} {{ {}_ => rat_raise(\"TypeError\", \"the function replaced its argument with an object of another class\".to_string()) }}",
                    v, arms
                )
            }
            (Type::Class(c), Type::Class(_) | Type::Protocol(_)) => {
                let from = match now {
                    Type::Protocol(p) => format!("{}ProtoDyn", escape_rust_type_name(p)),
                    _ => self.rt(now),
                };
                let is_dyn = !plain && self.typed.dyn_classes.contains(c);
                let mut classes = vec![c.clone()];
                if is_dyn {
                    classes.extend(self.typed.class_descendants.get(c).cloned().unwrap_or_default());
                }
                let arms: String = classes
                    .iter()
                    .map(|k| {
                        let rk = escape_rust_type_name(k);
                        let object = if self.boxed_classes.contains(k) { "*__rat_o" } else { "__rat_o" };
                        let val = if is_dyn {
                            format!("{}Dyn::from({})", escape_rust_type_name(c), object)
                        } else {
                            object.to_string()
                        };
                        format!("{}::{}(__rat_o) => {}, ", from, rk, val)
                    })
                    .collect();
                format!(
                    "match {} {{ {}_ => rat_raise(\"TypeError\", \"the function replaced its argument with an object of another class\".to_string()) }}",
                    v, arms
                )
            }
            _ => v.to_string(),
        }
    }

    pub fn is_instance_class(&self, class: &str, target: &str) -> bool {
        self.typed.is_subtype(class, target)
            || self.typed.is_exception_below(class, target)
            || self.typed.protocol_impls.get(target).is_some_and(|v| v.iter().any(|c| c == class))
    }

    fn instance_tests(&self, ty: &Type, targets: &[String], p: &str) -> String {
        let tests: Vec<String> = targets.iter().map(|t| self.instance_test(ty, t, p)).collect();
        match tests.as_slice() {
            [] => "false".to_string(),
            [one] => one.clone(),
            _ => format!("({})", tests.join(" || ")),
        }
    }

    /// The name of the class of the value at the place `p`.
    fn type_name(&self, ty: &Type, p: &str) -> String {
        let name = match ty {
            Type::Int => "int",
            Type::Float => "float",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Bytes => "bytes",
            Type::None => "NoneType",
            Type::List(_) => "list",
            Type::Set(_) => "set",
            Type::Dict(..) => "dict",
            Type::Tuple(_) | Type::Items(_) => "tuple",
            Type::Any => return format!("rat_any_type_name(&({}))", p),
            Type::Fn(..) => "function",
            Type::Gen(_) => "generator",
            Type::Range => "range",
            Type::Exception => return format!("rat_class_name(&({}).kind)", p),
            Type::Optional(t) => {
                let is_boxed = self.typed.is_boxed(t);
                let item = self.type_name(t, if is_boxed { "**__rat_x" } else { "*__rat_x" });
                return format!("match &({}) {{ Some(__rat_x) => {}, None => \"NoneType\".to_string() }}", p, item);
            }
            Type::Union(ts) => {
                let arms = ts.iter().map(|t| {
                    let item = self.type_name(t, if t.is_boxed_member() { "**__rat_x" } else { "*__rat_x" });
                    format!("{}(__rat_x) => {}, ", t.variant(), item)
                });
                return format!("match &({}) {{ {}_ => String::new() }}", p, arms.collect::<String>());
            }
            Type::Class(c) if self.typed.dyn_classes.contains(c) => {
                let mut all = vec![c];
                all.extend(self.typed.class_descendants.get(c).into_iter().flatten());
                let arms = all.into_iter().map(|d| {
                    let (enum_name, variant) = (escape_rust_type_name(c), escape_rust_type_name(d));
                    format!("{}Dyn::{}(_) => {:?}, ", enum_name, variant, short_name(d))
                });
                return format!("match &({}) {{ {} }}.to_string()", p, arms.collect::<String>());
            }
            Type::Protocol(name) => {
                let all = self.typed.protocol_impls.get(name).into_iter().flatten();
                let arms = all.map(|d| {
                    let (enum_name, variant) = (escape_rust_type_name(name), escape_rust_type_name(d));
                    format!("{}ProtoDyn::{}(_) => {:?}, ", enum_name, variant, short_name(d))
                });
                return format!("match &({}) {{ {}_ => {:?} }}.to_string()", p, arms.collect::<String>(), short_name(name));
            }
            Type::Class(c) | Type::GenericClass(c, _) | Type::Enum(c, _) => return format!("{:?}.to_string()", short_name(c)),
            _ => "object",
        };
        format!("{:?}.to_string()", name)
    }

    /// `isinstance` for the place `p` of type `ty`.
    pub fn instance_test(&self, ty: &Type, target: &str, p: &str) -> String {
        let (enum_name, mut classes) = match ty {
            Type::Optional(t) => {
                let is_boxed = self.typed.is_boxed(t);
                let item = if is_boxed { "**__rat_x" } else { "*__rat_x" };
                let test = self.instance_test(t, target, item);
                return format!("({}).as_ref().is_some_and(|__rat_x| {})", p, test);
            }
            Type::Class(c) if self.typed.dyn_classes.contains(c) => {
                let mut all = vec![c.clone()];
                all.extend(self.typed.class_descendants.get(c).into_iter().flatten().cloned());
                (format!("{}Dyn", escape_rust_type_name(c)), all)
            }
            Type::Protocol(name) if name != target => (
                format!("{}ProtoDyn", escape_rust_type_name(name)),
                self.typed.protocol_impls.get(name).cloned().unwrap_or_default(),
            ),
            Type::Protocol(_) => return "true".to_string(),
            Type::Class(c) | Type::GenericClass(c, _) => {
                return self.is_instance_class(c, target).to_string();
            }
            Type::Enum(e, _) => return (e == target).to_string(),
            Type::Union(ts) => {
                let mut arms = String::new();
                for t in ts {
                    let item = if t.is_boxed_member() { "**__rat_x" } else { "*__rat_x" };
                    let test = self.instance_test(t, target, item);
                    if test != "false" {
                        arms.push_str(&format!("{}(__rat_x) => {}, ", t.variant(), test));
                    }
                }
                return format!("(match &({}) {{ {}_ => false }})", p, arms);
            }
            Type::Exception => return format!("rat_exc_matches(&({}), &[{:?}])", p, target),
            Type::Any => return format!("({}).is_a({:?})", p, crate::types::unmangle_display(target)),
            t => return t.is_builtin(target).to_string(),
        };
        classes.retain(|c| self.is_instance_class(c, target));
        if classes.is_empty() {
            return "false".to_string();
        }
        let variants: Vec<String> = classes
            .iter()
            .map(|c| format!("{}::{}(_)", enum_name, escape_rust_type_name(c)))
            .collect();
        format!("matches!({}, {})", p, variants.join(" | "))
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_builtin_method(
        &mut self,
        call_id: NodeId,
        recv: &Expr,
        method: &str,
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let values: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
        if let Some((id, tmp, object)) = self.object_first(recv, &values, ctx) {
            let call = self.emit_builtin_method(call_id, recv, method, args, ctx);
            self.ready_args.remove(&id);
            return format!("{{ let {} = {}; {} }}", tmp, object, call);
        }
        let rt = self
            .typed
            .node_types
            .get(&recv.id)
            .cloned()
            .unwrap_or(Type::Unknown);
        let is_list = matches!(rt, Type::List(_));
        let is_dict = matches!(rt, Type::Dict(_, _));

        // Pre-bind value arguments for mutating methods to avoid borrow conflicts.
        let mut pre = String::new();
        let mut arg_tmps = Vec::new();
        let mutating = is_mutating_builtin_method(is_list, is_dict, method);
        if mutating && !args.is_empty() {
            for (i, a) in args.iter().enumerate() {
                let tmp = self.fresh_tmp();
                let v = match (&rt, method, i) {
                    (Type::List(t), "append" | "remove", _) | (Type::List(t), "insert", 1) => {
                        self.emit_value_coerced(&a.value, Some(t), ctx)
                    }
                    (Type::Dict(_, _), "pop", 1) if matches!(a.value.kind, ExprKind::None) => "()".to_string(),
                    (Type::Dict(_, v), "pop" | "setdefault", 1) => self.emit_value_coerced(&a.value, Some(v), ctx),
                    (Type::List(_), "extend", _) | (Type::List(_), SET_SLICE, 0) => {
                        format!("{}.collect::<Vec<_>>()", self.emit_items(&a.value, ctx))
                    }
                    _ => self.emit_expr_val(&a.value, ctx),
                };
                pre.push_str(&format!("let {} = {}; ", tmp, v));
                arg_tmps.push(tmp);
            }
        }

        let body = match &rt {
            Type::List(_) => match method {
                "append" => format!("({}).push({})", self.emit_mut_ref(recv, ctx), arg_tmps[0]),
                "pop" => {
                    let r = self.emit_mut_ref(recv, ctx);
                    if args.is_empty() {
                        self.emit_checked(call_id, "rat_list_pop", &format!("{}, None", r))
                    } else {
                        let args = format!("{}, Some({})", r, arg_tmps[0]);
                        self.emit_checked(call_id, "rat_list_pop", &args)
                    }
                }
                "insert" => format!(
                    "rat_list_insert({}, {}, {})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0],
                    arg_tmps[1]
                ),
                SET_SLICE if args.len() == 4 => {
                    let list = self.emit_mut_ref(recv, ctx);
                    self.emit_checked(call_id, "rat_set_slice_by", &format!("{}, {}", list, arg_tmps.join(", ")))
                }
                SET_SLICE => format!(
                    "rat_set_slice({}, {}, {}, {})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0],
                    arg_tmps[1],
                    arg_tmps[2]
                ),
                "extend" => format!("({}).extend({})", self.emit_mut_ref(recv, ctx), arg_tmps[0]),
                "reverse" => {
                    let list = self.emit_mut_ref(recv, ctx);
                    match self.noted_order(call_id) {
                        Some(order) => format!("rat_reverse_noted({}, {})", list, order),
                        None => format!("({}).reverse()", list),
                    }
                }
                "sort" => {
                    let arg = |name: &str| {
                        let i = args.iter().position(|a| a.name.as_deref() == Some(name))?;
                        Some(arg_tmps[i].clone())
                    };
                    let list = self.emit_mut_ref(recv, ctx);
                    let reverse = arg("reverse").unwrap_or("false".to_string());
                    let odd = self.may_order_oddly(&rt, args);
                    match arg("key") {
                        Some(key) => {
                            let order = self.noted_order(call_id).unwrap_or("None".to_string());
                            let args = format!("{}, &{}, {}, {}, {}", list, key, reverse, odd, order);
                            self.emit_checked(call_id, "rat_sort_by_key", &args)
                        }
                        None => match self.noted_order(call_id) {
                            Some(order) => format!("rat_sort_list_noted({}, {}, {}, {})", list, reverse, odd, order),
                            None => format!("rat_sort_list({}, {}, {})", list, reverse, odd),
                        },
                    }
                }
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                "index" | "count" => {
                    let r = self.emit_ref(recv, ctx);
                    let v = &args[0].value;
                    let item = match &rt {
                        Type::List(t) if **t != self.node_type(v) => {
                            format!("&({})", self.emit_value_coerced(v, Some(t), ctx))
                        }
                        _ => self.emit_ref(v, ctx),
                    };
                    if method == "count" {
                        return format!("rat_list_count({}, {})", r, item);
                    }
                    self.emit_checked(call_id, "rat_list_index", &format!("{}, {}", r, item))
                }
                "remove" => {
                    let args = format!("{}, &{}", self.emit_mut_ref(recv, ctx), arg_tmps[0]);
                    self.emit_checked(call_id, "rat_list_remove", &args)
                }
                _ => "()".to_string(),
            },
            Type::Bytes => {
                let spec = bytes_method(method).unwrap();
                self.emit_table_call(call_id, &format!("rat_bytes_{}", method), Some(recv), spec.params, args, ctx)
            }
            Type::Int if method == TO_BYTES => {
                let (function, spec) = bytes_function(TO_BYTES).unwrap();
                self.emit_table_call(call_id, function, Some(recv), spec.params, args, ctx)
            }
            Type::Int | Type::Float => {
                let kind = if rt == Type::Int { "int" } else { "float" };
                format!("rat_{}_{}({})", kind, method, self.emit_expr_val(recv, ctx))
            }
            Type::Str if text_method(method, args).is_some() => {
                let params = text_method(method, args).map(|m| m.params).unwrap_or_default();
                self.emit_table_call(call_id, &format!("rat_text_{}", method), Some(recv), params, args, ctx)
            }
            Type::Str => match method {
                "upper" => format!("({}).to_uppercase()", self.emit_ref(recv, ctx)),
                "title" => format!("rat_str_title({})", self.emit_ref(recv, ctx)),
                "lower" => format!("({}).to_lowercase()", self.emit_ref(recv, ctx)),
                "strip" | "lstrip" | "rstrip" if !args.is_empty() => {
                    let trim = match method {
                        "strip" => "trim_matches",
                        "lstrip" => "trim_start_matches",
                        _ => "trim_end_matches",
                    };
                    format!(
                        "{{ let __rat_chars = {}; ({}).{}(|c| __rat_chars.contains(c)).to_string() }}",
                        self.emit_expr_val(&args[0].value, ctx),
                        self.emit_ref(recv, ctx),
                        trim
                    )
                }
                "strip" => format!("({}).trim().to_string()", self.emit_ref(recv, ctx)),
                "lstrip" => format!("({}).trim_start().to_string()", self.emit_ref(recv, ctx)),
                "rstrip" => format!("({}).trim_end().to_string()", self.emit_ref(recv, ctx)),
                "split" => {
                    let r = self.emit_ref(recv, ctx);
                    if args.is_empty() {
                        format!("rat_str_split({}, None)", r)
                    } else {
                        let sep = self.emit_ref(&args[0].value, ctx);
                        format!("rat_str_split({}, Some(({}).as_str()))", r, sep)
                    }
                }
                "join" => {
                    let v = &args[0].value;
                    if let Some(joined) = self.emit_join_loop(recv, v, ctx) {
                        return joined;
                    }
                    let sep = self.emit_ref(recv, ctx);
                    let list = match self.node_type(v) {
                        Type::List(_) => self.emit_ref(v, ctx),
                        _ => format!("{}.collect::<Vec<String>>()", self.emit_items(v, ctx)),
                    };
                    format!("({}).join(({}).as_str())", list, sep)
                }
                "replace" => format!(
                    "({}).replace(({}).as_str(), ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx),
                    self.emit_ref(&args[1].value, ctx)
                ),
                "startswith" => format!(
                    "({}).starts_with(({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "endswith" => format!(
                    "({}).ends_with(({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "find" => format!(
                    "rat_str_find({}, ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "count" => format!(
                    "rat_str_count({}, ({}).as_str())",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "isdigit" => format!(
                    "rat_text_isdigit({})",
                    self.emit_ref(recv, ctx)
                ),
                _ => "()".to_string(),
            },
            Type::Dict(_, v_ty) => match method {
                "get" => {
                    let r = self.emit_ref(recv, ctx);
                    let k = self.emit_ref(&args[0].value, ctx);
                    if args.len() == 2 && !matches!(args[1].value.kind, ExprKind::None) {
                        let d = self.emit_value_coerced(&args[1].value, Some(v_ty), ctx);
                        return format!("({}).get({}).cloned().unwrap_or({})", r, k, d);
                    }
                    let found = format!("({}).get({}).cloned()", r, k);
                    match v_ty.as_ref() {
                        Type::Any => format!("{}.unwrap_or(RatAny::None)", found),
                        t if self.typed.is_boxed(t) => {
                            format!("{}.map(std::boxed::Box::new)", found)
                        }
                        Type::Optional(_) => format!("{}.flatten()", found),
                        _ => found,
                    }
                }
                "keys" => format!(
                    "({}).keys().cloned().collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "values" => format!(
                    "({}).values().cloned().collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "items" => format!(
                    "({}).iter().map(|(k, v)| (k.clone(), v.clone())).collect::<Vec<_>>()",
                    self.emit_ref(recv, ctx)
                ),
                "pop" if args.len() == 2 => {
                    let found = format!("({}).remove(&{})", self.emit_mut_ref(recv, ctx), arg_tmps[0]);
                    match (&args[1].value.kind, v_ty.as_ref()) {
                        (ExprKind::None, t) if self.typed.is_boxed(t) => {
                            format!("{}.map(std::boxed::Box::new)", found)
                        }
                        (ExprKind::None, Type::Optional(_)) => format!("{}.flatten()", found),
                        (ExprKind::None, Type::Any) => format!("{}.unwrap_or(RatAny::None)", found),
                        (ExprKind::None, _) => found,
                        _ => format!("{}.unwrap_or({})", found, arg_tmps[1]),
                    }
                }
                "pop" => {
                    let args = format!("{}, &{}", self.emit_mut_ref(recv, ctx), arg_tmps[0]);
                    self.emit_checked(call_id, "rat_dict_pop", &args)
                }
                "setdefault" => {
                    format!("rat_dict_setdefault({}, {}, {})", self.emit_mut_ref(recv, ctx), arg_tmps[0], arg_tmps[1])
                }
                "popitem" => {
                    let last = arg_tmps.first().map_or("true", |s| s.as_str());
                    format!("rat_dict_popitem({}, {})", self.emit_mut_ref(recv, ctx), last)
                }
                "move_to_end" => {
                    let last = arg_tmps.get(1).map_or("true", |t| t.as_str());
                    format!("rat_dict_move_to_end({}, {}, {})", self.emit_mut_ref(recv, ctx), arg_tmps[0], last)
                }
                "update" => {
                    let new = self.emit_expr_val(&args[0].value, ctx);
                    format!("{{ let __rat_new = {}; ({}).extend(__rat_new); }}", new, self.emit_mut_ref(recv, ctx))
                }
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                _ => "()".to_string(),
            },
            Type::Set(_) => match method {
                "add" => format!(
                    "({{ ({}).insert({}); }})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "remove" => {
                    let args = format!("{}, &{}", self.emit_mut_ref(recv, ctx), arg_tmps[0]);
                    self.emit_checked(call_id, "rat_set_remove", &args)
                }
                "discard" => format!(
                    "({{ ({}).remove(&{}); }})",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "pop" => {
                    let set = self.emit_mut_ref(recv, ctx);
                    self.emit_checked(call_id, "rat_set_pop", &set)
                }
                "clear" => format!("({}).clear()", self.emit_mut_ref(recv, ctx)),
                "copy" => format!("({}).clone()", self.emit_ref(recv, ctx)),
                "union" => format!(
                    "({}).union({}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "intersection" => format!(
                    "({}).intersection({}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "difference" => format!(
                    "({}).difference({}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "symmetric_difference" => format!(
                    "({}).symmetric_difference({}).cloned().collect::<std::collections::BTreeSet<_>>()",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "isdisjoint" => {
                    format!("({}).is_disjoint({})", self.emit_ref(recv, ctx), self.emit_ref(&args[0].value, ctx))
                }
                "update" => format!("({}).extend({})", self.emit_mut_ref(recv, ctx), arg_tmps[0]),
                "intersection_update" => {
                    format!("({}).retain(|x| {}.contains(x))", self.emit_mut_ref(recv, ctx), arg_tmps[0])
                }
                "difference_update" => {
                    format!("rat_set_remove_all(&mut *({}), &{})", self.emit_mut_ref(recv, ctx), arg_tmps[0])
                }
                "symmetric_difference_update" => format!(
                    "{{ let __rat_set = {}; for x in {} {{ if !__rat_set.remove(&x) {{ __rat_set.insert(x); }} }} }}",
                    self.emit_mut_ref(recv, ctx),
                    arg_tmps[0]
                ),
                "issubset" => format!(
                    "({}).is_subset({})",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                "issuperset" => format!(
                    "({}).is_superset({})",
                    self.emit_ref(recv, ctx),
                    self.emit_ref(&args[0].value, ctx)
                ),
                _ => "()".to_string(),
            },
            _ => "()".to_string(),
        };

        if !pre.is_empty() {
            format!("{{ {}{} }}", pre, body)
        } else {
            body
        }
    }

    /// The type of a variable or field, as if nothing was known about whether it is None.
    pub fn declared_type(&self, expr: &Expr) -> Type {
        let whole = self.typed.narrowed_union.get(&expr.id).map(|(t, _)| t.clone());
        let ty = whole.unwrap_or_else(|| self.node_type(expr));
        match self.typed.narrowed.contains(&expr.id) {
            true => Type::Optional(Box::new(ty)),
            false => ty,
        }
    }

    pub fn node_type(&self, expr: &Expr) -> Type {
        self.typed.node_types.get(&expr.id).cloned().unwrap_or(Type::Unknown)
    }

    /// An empty container with its item types spelled out, since nothing else may tell
    /// rustc what they are.
    fn emit_empty(&self, ty: &Type) -> String {
        match ty {
            Type::List(_) | Type::Dict(_, _) | Type::Set(_) => {
                // A default value can be used outside the generic code that names `T`.
                format!("<{}>::new()", self.rt(&ty.with_params_as("_")))
            }
            _ => "Default::default()".to_string(),
        }
    }

    /// An iterator over owned items of `expr`, without cloning a whole container first.
    pub fn emit_items(&mut self, expr: &Expr, ctx: &FnCtx) -> String {
        if let Some(lazy) = self.emit_lazy(expr, ctx) {
            return format!("({})", lazy);
        }
        let ty = self.node_type(expr);
        let place = is_place_expr(expr);
        match ty {
            Type::List(_)
            | Type::Set(_)
            | Type::DictKeys(_)
            | Type::DictValues(_)
            | Type::DictItems(_, _)
            | Type::Enumerate(_)
            | Type::Zip(_, _)
            | Type::Reversed(_)
                if place =>
            {
                format!("({}).iter().cloned()", self.emit_ref(expr, ctx))
            }
            Type::Dict(_, _) => format!("({}).keys().cloned()", self.emit_ref(expr, ctx)),
            Type::Str => format!("({}).chars().map(|c| c.to_string())", self.emit_ref(expr, ctx)),
            Type::Range => self.emit_expr_val(expr, ctx),
            Type::Tuple(ts) => {
                let v = self.emit_expr_val(expr, ctx);
                let parts: Vec<String> = (0..ts.len()).map(|i| format!("__rat_t.{}", i)).collect();
                let item = ts.first().map(|t| self.rt(t)).unwrap_or_else(|| "()".into());
                format!(
                    "({{ let __rat_t = {}; Vec::<{}>::from([{}]) }}).into_iter()",
                    v,
                    item,
                    parts.join(", ")
                )
            }
            Type::Bytes => format!("rat_bytes_items({})", self.emit_ref(expr, ctx)),
            Type::File | Type::BinaryFile => format!("({}).into_iter()", self.emit_for_iter(expr, ctx)),
            _ => format!("({}).into_iter()", self.emit_expr_val(expr, ctx)),
        }
    }

    /// A number converted to `target` (`Int` or `Float`).
    fn emit_number(&mut self, expr: &Expr, target: &Type, ctx: &FnCtx) -> String {
        let got = self.node_type(expr);
        match (&got, target) {
            (Type::Bool, Type::Int) => format!("(({}) as i64)", self.emit_expr_val(expr, ctx)),
            (Type::Bool, Type::Float) => {
                format!("(({}) as i64 as f64)", self.emit_expr_val(expr, ctx))
            }
            _ => self.emit_value_coerced(expr, Some(target), ctx),
        }
    }

    fn emit_builtin(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        map: &[Option<usize>],
        result: &Type,
        ctx: &FnCtx,
    ) -> String {
        let param = |p: usize| map.get(p).copied().flatten().and_then(|i| args.get(i));
        match name {
            "print" if args.iter().any(|a| matches!(a.name.as_deref(), Some("file" | "flush"))) => {
                let (extra, rest): (Vec<CallArg>, Vec<CallArg>) =
                    args.iter().cloned().partition(|a| matches!(a.name.as_deref(), Some("file" | "flush")));
                let print = self.emit_builtin(call_id, "print", &rest, map, result, ctx);
                let mut out = String::from("{ ");
                let mut after = String::new();
                let mut print = print;
                for a in &extra {
                    let v = self.emit_expr_val(&a.value, ctx);
                    if a.name.as_deref() == Some("file") {
                        out.push_str(&format!("let __rat_file = {}; ", v));
                        print = print.replacen("rat_print(", "rat_print_to(&__rat_file, ", 1);
                        after.insert_str(0, "if __rat_flush { rat_file_flush(&__rat_file); } ");
                    } else {
                        out.push_str(&format!("let __rat_flush = {}; ", v));
                    }
                }
                if extra.len() == 1 {
                    let is_file = extra[0].name.as_deref() == Some("file");
                    after = if is_file { String::new() } else { "if __rat_flush { rat_flush(); } ".to_string() };
                }
                format!("{}{}; {}}}", out, print, after)
            }
            "print" => {
                // Keyword arguments run in the order they are written.
                let mut lets = String::new();
                let mut sep = "\" \"".to_string();
                let mut end = "\"\\n\"".to_string();
                let mut parts = Vec::new();
                let has_kw = args.iter().any(|a| a.name.is_some());
                let late: Vec<bool> = (0..args.len()).map(|i| self.is_changed_later(args, i)).collect();
                if late.contains(&true) {
                    // `print(xs, xs.pop())` shows `xs` as it is after the `pop`.
                    let mut objects = Vec::new();
                    for (i, (a, late)) in args.iter().zip(&late).enumerate() {
                        let later: Vec<&Expr> = args[i + 1..].iter().map(|a| &a.value).collect();
                        if let Some((id, tmp, v)) = late.then(|| self.object_first(&a.value, &later, ctx)).flatten() {
                            lets.push_str(&format!("let {} = {}; ", tmp, v));
                            objects.push(id);
                        }
                        let v = if a.name.is_some() {
                            self.emit_expr_val(&a.value, ctx)
                        } else {
                            let r = self.emit_ref(&a.value, ctx);
                            Self::shown(&r, &self.node_type(&a.value), "rat_str")
                        };
                        let v = if *late {
                            v
                        } else {
                            let t = self.fresh_tmp();
                            lets.push_str(&format!("let {} = {}; ", t, v));
                            t
                        };
                        match a.name.as_deref() {
                            Some("sep") => sep = format!("&{}", v),
                            Some(_) => end = format!("&{}", v),
                            None => parts.push(v),
                        }
                    }
                    objects.iter().for_each(|id| drop(self.ready_args.remove(id)));
                    return format!("{{ {}rat_print(&[{}], {}, {}); }}", lets, parts.join(", "), sep, end);
                }
                for a in args {
                    if let Some(kw) = &a.name {
                        let v = self.emit_expr_val(&a.value, ctx);
                        lets.push_str(&format!("let __rat_{}: String = {}; ", kw, v));
                        if kw == "sep" {
                            sep = "&__rat_sep".to_string();
                        } else {
                            end = "&__rat_end".to_string();
                        }
                    } else {
                        let r = self.emit_ref(&a.value, ctx);
                        let part = Self::shown(&r, &self.node_type(&a.value), "rat_str");
                        if has_kw {
                            lets.push_str(&format!("__rat_parts.push({}); ", part));
                        } else {
                            parts.push(part);
                        }
                    }
                }
                if has_kw {
                    format!(
                        "{{ let mut __rat_parts: Vec<String> = Vec::new(); {}rat_print(&__rat_parts, {}, {}); }}",
                        lets, sep, end
                    )
                } else {
                    format!("rat_print(&[{}], {}, {})", parts.join(", "), sep, end)
                }
            }
            "len" => {
                let a0 = &args[0].value;
                let t = self.node_type(a0);
                match &t {
                    Type::Tuple(ts) => {
                        let r = self.emit_ref(a0, ctx);
                        format!("{{ let _ = {}; {}i64 }}", r, ts.len())
                    }
                    Type::Range => format!("({}).rat_len()", self.emit_expr_val(a0, ctx)),
                    Type::Class(_) | Type::GenericClass(_, _) | Type::Enum(_, _) => {
                        let r = self.emit_receiver(a0, ctx);
                        format!("rat_check_len(({}).__len__())", r)
                    }
                    Type::Str => format!("rat_str_len({})", self.emit_ref(a0, ctx)),
                    _ => format!("(({}).len() as i64)", self.emit_ref(a0, ctx)),
                }
            }
            "range" => {
                let vals: Vec<String> =
                    args.iter().map(|a| self.emit_expr_val(&a.value, ctx)).collect();
                match vals.as_slice() {
                    [stop] => format!("RatRange::new(0i64, {}, 1i64)", stop),
                    [start, stop] => format!("RatRange::new({}, {}, 1i64)", start, stop),
                    _ => self.emit_checked(call_id, "rat_range", &vals.join(", ")),
                }
            }
            "str" => {
                if args.is_empty() {
                    "String::new()".to_string()
                } else {
                    let r = self.emit_ref(&args[0].value, ctx);
                    Self::shown(&r, &self.node_type(&args[0].value), "rat_str")
                }
            }
            "bytes" => match args.first().map(|a| (&a.value, self.node_type(&a.value))) {
                None => "rat_bytes(Vec::new())".to_string(),
                Some((v, Type::Bytes)) => self.emit_expr_val(v, ctx),
                Some((v, Type::Int)) => format!("rat_bytes_zeros({})", self.emit_expr_val(v, ctx)),
                Some((v, _)) => format!("rat_bytes_of({})", self.emit_items(v, ctx)),
            },
            FROM_HEX | FROM_BYTES => {
                let (function, spec) = bytes_function(name).unwrap();
                self.emit_table_call(call_id, function, None, spec.params, args, ctx)
            }
            "int" | "float" if self.node_type(&args[0].value).members().is_some() => {
                let ty = self.node_type(&args[0].value);
                let value = self.emit_ref(&args[0].value, ctx);
                let mut arms = String::new();
                for t in ty.members().unwrap_or_default() {
                    let part = match (t, name) {
                        (Type::Str, "int") => self.emit_checked(call_id, "rat_parse_int", "__rat_x"),
                        (Type::Str, _) => self.emit_checked(call_id, "rat_parse_float", "__rat_x"),
                        (Type::Float, "int") => self.emit_checked(call_id, "rat_float_to_int", "*__rat_x"),
                        (_, "int") => "(*__rat_x as i64)".to_string(),
                        (Type::Float, _) => "*__rat_x".to_string(),
                        _ => "(*__rat_x as i64 as f64)".to_string(),
                    };
                    arms.push_str(&format!("{}(__rat_x) => {}, ", t.variant(), part));
                }
                format!("match {} {{ {}_ => unreachable!() }}", value, arms)
            }
            "int" => {
                let a0 = &args[0].value;
                match self.node_type(a0) {
                    Type::Str => {
                        let arg = self.emit_ref(a0, ctx);
                        self.emit_checked(call_id, "rat_parse_int", &arg)
                    },
                    Type::Float => {
                        let arg = self.emit_expr_val(a0, ctx);
                        self.emit_checked(call_id, "rat_float_to_int", &arg)
                    },
                    Type::Bool => format!("(({}) as i64)", self.emit_expr_val(a0, ctx)),
                    _ => self.emit_expr_val(a0, ctx),
                }
            }
            "float" => {
                let a0 = &args[0].value;
                match self.node_type(a0) {
                    Type::Str => {
                        let arg = self.emit_ref(a0, ctx);
                        self.emit_checked(call_id, "rat_parse_float", &arg)
                    },
                    Type::Int | Type::Bool => self.emit_number(a0, &Type::Float, ctx),
                    _ => self.emit_expr_val(a0, ctx),
                }
            }
            "bool" => match args.first() {
                Some(a) => self.emit_truthy(&a.value, ctx),
                None => "false".to_string(),
            },
            "repr" => {
                let r = self.emit_ref(&args[0].value, ctx);
                Self::shown(&r, &self.node_type(&args[0].value), "rat_repr")
            }
            TYPE_NAME => {
                let value = self.emit_ref(&args[0].value, ctx);
                let ty = self.node_type(&args[0].value);
                format!("{{ let __rat_v = &{}; {} }}", value, self.type_name(&ty, "*__rat_v"))
            }
            TYPE_SHOWN => {
                let value = self.emit_ref(&args[0].value, ctx);
                let ty = self.node_type(&args[0].value);
                let is_plain = matches!(ty, Type::Int | Type::Float | Type::Bool | Type::Str | Type::Bytes | Type::None
                    | Type::List(_) | Type::Set(_) | Type::Dict(..) | Type::Tuple(_) | Type::Items(_));
                let mut known = Vec::new();
                if !is_plain {
                    for c in self.typed.classes.keys() {
                        let shown = crate::types::unmangle_display(c);
                        let module = if shown.contains('.') { "" } else { "__main__." };
                        known.push(format!("({:?}, \"<class '{}{}'>\")", short_name(c), module, shown));
                    }
                    known.extend(self.typed.user_exceptions.iter().map(|(c, _)| {
                        let shown = crate::types::unmangle_display(c);
                        let module = if shown.contains('.') { "" } else { "__main__." };
                        format!("({:?}, \"<class '{}{}'>\")", short_name(c), module, shown)
                    }));
                    known.extend(self.typed.enums.keys().map(|c| format!("({0:?}, \"<enum '{0}'>\")", short_name(c))));
                    known.sort();
                }
                let name = self.type_name(&ty, "*__rat_v");
                format!("{{ let __rat_v = &{}; rat_type_shown({}, &[{}]) }}", value, name, known.join(", "))
            }
            MERGE => {
                let first = self.emit_expr_val(&args[0].value, ctx);
                format!("rat_merge({}, {})", first, self.emit_expr_val(&args[1].value, ctx))
            }
            UNPACK => {
                let Some(Type::Tuple(items)) = self.typed.node_types.get(&call_id) else { return "()".to_string() };
                let names: Vec<_> = items.iter().map(|_| self.fresh_tmp()).collect();
                let list = self.emit_expr_val(&args[0].value, ctx);
                let array = self.emit_checked(call_id, "rat_unpack", &list);
                format!("{{ let [{0}] = {1}; ({0},) }}", names.join(", "), array)
            }
            NO_NAMES => {
                let parts: Vec<_> = args.iter().map(|a| self.emit_expr_val(&a.value, ctx)).collect();
                self.emit_checked(call_id, "rat_no_names", &parts.join(", "))
            }
            AT_LEAST | EXACTLY => {
                let function = if name == AT_LEAST { "rat_at_least" } else { "rat_exactly" };
                let list = self.emit_expr_val(&args[0].value, ctx);
                let count = self.emit_expr_val(&args[1].value, ctx);
                self.emit_checked(call_id, function, &format!("{}, {}", list, count))
            }
            _ if name.starts_with(EXCEPTION) => {
                let kind = &name[EXCEPTION.len()..];
                let parts: Vec<_> = args
                    .iter()
                    .map(|a| {
                        let v = self.emit_ref(&a.value, ctx);
                        let v = if v.starts_with('&') { format!("({})", v) } else { format!("(&{})", v) };
                        format!("({0}.rat_str(), {0}.rat_repr())", v)
                    })
                    .collect();
                format!("rat_new_exc({:?}, vec![{}])", kind, parts.join(", "))
            }
            "ord" => {
                let arg = self.emit_ref(&args[0].value, ctx);
                self.emit_checked(call_id, "rat_ord", &arg)
            }
            "chr" | "pow" => {
                let numbers: Vec<_> =
                    args.iter().map(|a| self.emit_number(&a.value, &Type::Int, ctx)).collect();
                self.emit_checked(call_id, if name == "chr" { "rat_chr" } else { "rat_pow_mod" }, &numbers.join(", "))
            }
            "bin" | "oct" | "hex" => {
                let (prefix, format) = match name {
                    "bin" => ("0b", "b"),
                    "oct" => ("0o", "o"),
                    _ => ("0x", "x"),
                };
                let number = self.emit_number(&args[0].value, &Type::Int, ctx);
                if big_ints() {
                    let radix = match name { "bin" => 2, "oct" => 8, _ => 16 };
                    return format!("rat_big_radix({}, {:?}, {})", number, prefix, radix);
                }
                format!(
                    "{{ let __rat_n: i64 = {}; format!(\"{{}}{}{{:{}}}\", if __rat_n < 0 {{ \"-\" }} else {{ \"\" }}, __rat_n.unsigned_abs()) }}",
                    number, prefix, format
                )
            }
            "divmod" => {
                let is_float = matches!(result, Type::Tuple(ts) if ts.contains(&Type::Float));
                let (target, function) = if is_float {
                    (Type::Float, "rat_divmod_f")
                } else {
                    (Type::Int, "rat_divmod")
                };
                let numbers: Vec<_> =
                    args.iter().map(|a| self.emit_number(&a.value, &target, ctx)).collect();
                self.emit_checked(call_id, function, &numbers.join(", "))
            }
            NUMBER => {
                let ExprKind::Str(op) = &args[0].value.kind else { return String::new() };
                let any = Type::union(vec![Type::Int, Type::Float]);
                let [a, b] = [1, 2].map(|i| self.emit_value_coerced(&args[i].value, Some(&any), ctx));
                let made = format!("RatUnion::rat_number({:?}, {}, {})", op, a, b);
                if *result == Type::Float { format!("{}.number().unwrap_or_default()", made) } else { made }
            }
            "abs" if result.is_int_or_float() => format!("({}).rat_abs()", self.emit_expr_val(&args[0].value, ctx)),
            "abs" => {
                let target = if *result == Type::Float { Type::Float } else { Type::Int };
                format!("({}).abs()", self.emit_number(&args[0].value, &target, ctx))
            }
            "min" | "max" if args.last().is_some_and(|a| a.name.is_some()) => {
                let (key, args) = args.split_last().unwrap();
                let items = match args {
                    [a] => format!("{}.collect::<Vec<_>>()", self.emit_items(&a.value, ctx)),
                    _ => {
                        let items: Vec<String> = args
                            .iter()
                            .map(|a| match result {
                                Type::Int | Type::Float => self.emit_number(&a.value, result, ctx),
                                _ => self.emit_value_coerced(&a.value, Some(result), ctx),
                            })
                            .collect();
                        format!("vec![{}]", items.join(", "))
                    }
                };
                let key = self.emit_expr_val(&key.value, ctx);
                let args = format!("__tuple_items, &{}, {:?}", key, name);
                let best = self.emit_checked(call_id, "rat_best_by_key", &args);
                format!("{{ let __tuple_items = {}; {} }}", items, best)
            }
            "min" | "max" => {
                if let [a] = args {
                    let v = &a.value;
                    let best = format!("rat_{}_of", name);
                    let iter = match self.node_type(v) {
                        Type::List(_) | Type::Set(_) => "iter",
                        Type::Dict(_, _) => "keys",
                        _ => {
                            let items = self.emit_items(v, ctx);
                            return self.emit_checked(call_id, &best, &items);
                        }
                    };
                    let items = format!("({}).{}()", self.emit_ref(v, ctx), iter);
                    return format!("{}.clone()", self.emit_checked(call_id, &best, &items));
                }
                let op = if name == "min" { "<" } else { ">" };
                let mut s = String::from("{ ");
                for (i, a) in args.iter().enumerate() {
                    let v = match result {
                        Type::Int | Type::Float => self.emit_number(&a.value, result, ctx),
                        _ => self.emit_value_coerced(&a.value, Some(result), ctx),
                    };
                    let var = if i == 0 { "mut __rat_best" } else { &format!("__rat_c{}", i) };
                    s.push_str(&format!("let {} = {}; ", var, v));
                }
                for i in 1..args.len() {
                    s.push_str(&format!(
                        "if __rat_c{i} {op} __rat_best {{ __rat_best = __rat_c{i}; }} "
                    ));
                }
                s.push_str("__rat_best }");
                s
            }
            "any" | "all" => {
                let a0 = &args[0].value;
                let is_any = name == "any";
                let not = if is_any { "" } else { "!" };
                if let ExprKind::Generator {
                    elt,
                    target,
                    iter,
                    cond,
                } = &a0.kind
                {
                    // Stops at the first item that decides the answer, like Python.
                    let label = self.fresh_tmp();
                    let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
                        let t = cg.emit_truthy(elt, ctx);
                        format!("if {}({}) {{ break '{} {}; }}", not, t, label, is_any)
                    });
                    return format!("('{}: {{ {} {} }})", label, looping, !is_any);
                }
                let item = self.node_type(a0).iter_item_type().unwrap_or(Type::Unknown);
                let test = Self::truthy_ref(&item, "__rat_x");
                format!(
                    "{}.{}(|__rat_x| {{ let __rat_x = &__rat_x; {} }})",
                    self.emit_items(a0, ctx),
                    name,
                    test
                )
            }
            "format" | FORMAT => {
                let ty = self.node_type(&args[0].value);
                let value = self.emit_expr_val(&args[0].value, ctx);
                let spec = args.get(1).map_or("String::new()".to_string(), |a| self.emit_expr_val(&a.value, ctx));
                let function = match ty {
                    Type::Int | Type::Bool => "rat_format_any_int",
                    Type::Float => "rat_format_any_float",
                    _ => "rat_format_any_text",
                };
                let value = if ty == Type::Bool { format!("({}) as i64", value) } else { value };
                self.emit_checked(call_id, function, &format!("{}, {}", value, spec))
            }
            "hash" => {
                let value = self.emit_ref(&args[0].value, ctx);
                format!("{{ let __rat_h = {}; {} }}", value, hash_of(&self.node_type(&args[0].value), "(*__rat_h)"))
            }
            "sum" => {
                let a0 = &args[0].value;
                let item = self.node_type(a0).iter_item_type().unwrap_or(Type::Unknown);
                let it = self.emit_items(a0, ctx);
                if item.is_int_or_float() {
                    let any = Type::union(vec![Type::Int, Type::Float]);
                    let start = args.get(1).and_then(|a| param(1).or(Some(a)));
                    let start = match start {
                        Some(a) => self.emit_value_coerced(&a.value, Some(&any), ctx),
                        None => "RatUnion::V_int(0i64)".to_string(),
                    };
                    let sum = format!("RatUnion::rat_sum({}, {})", it, start);
                    return if *result == Type::Float { format!("{}.number().unwrap_or_default()", sum) } else { sum };
                }
                let float = *result == Type::Float;
                let it = match (&item, float) {
                    (Type::Float, _) | (Type::Int, false) => it,
                    (Type::Bool, false) => format!("{}.map(|x| x as i64)", it),
                    (Type::Bool, true) => format!("{}.map(|x| x as i64 as f64)", it),
                    (_, true) => format!("{}.map(|x| x as f64)", it),
                    _ => it,
                };
                let start = match args.get(1) {
                    Some(a) => {
                        let v = param(1).unwrap_or(a);
                        self.emit_number(&v.value, if float { &Type::Float } else { &Type::Int }, ctx)
                    }
                    None if float => "0.0f64".to_string(),
                    None => "0i64".to_string(),
                };
                let sum = if item == Type::Float { "rat_sum_floats" } else { "rat_sum" };
                format!("{}({}, {})", sum, it, start)
            }
            "sorted" => {
                let a0 = &args[0].value;
                let items = match self.node_type(a0) {
                    Type::List(_) => self.emit_expr_val(a0, ctx),
                    _ => format!("{}.collect::<Vec<_>>()", self.emit_items(a0, ctx)),
                };
                // In the order they are written.
                let mut lets = format!("let mut __tuple_items = {}; ", items);
                for a in &args[1..] {
                    let v = self.emit_expr_val(&a.value, ctx);
                    let name = a.name.as_deref().unwrap_or("reverse");
                    lets.push_str(&format!("let __rat_{} = {}; ", name, v));
                }
                let reverse = if param(2).is_some() { "__rat_reverse" } else { "false" };
                let odd = self.may_order_oddly(result, args);
                let sort = if param(1).is_some() {
                    let args = format!("&mut __tuple_items, &__rat_key, {}, {}, None", reverse, odd);
                    self.emit_checked(call_id, "rat_sort_by_key", &args)
                } else {
                    format!("rat_sort_list(&mut __tuple_items, {}, {})", reverse, odd)
                };
                format!("{{ {}{}; __tuple_items }}", lets, sort)
            }
            "reversed" => format!(
                "{{ let mut __rat_v = {}.collect::<Vec<_>>(); __rat_v.reverse(); __rat_v }}",
                self.emit_items(&args[0].value, ctx)
            ),
            "enumerate" => {
                let it = self.emit_items(&args[0].value, ctx);
                match param(1) {
                    None => format!(
                        "{}.enumerate().map(|(i, x)| (i as i64, x)).collect::<Vec<_>>()",
                        it
                    ),
                    Some(a) => format!(
                        "rat_enumerate({}, {})",
                        it,
                        self.emit_expr_val(&a.value, ctx)
                    ),
                }
            }
            "zip" => {
                format!("{}.collect::<Vec<_>>()", self.emit_zip(args, ctx))
            }
            JSON_DUMPS => {
                let value = self.emit_ref(&args[0].value, ctx);
                let indent = self.emit_expr_val(&args[1].value, ctx);
                let spaces = match big_ints() {
                    true => "|n: i64| \" \".repeat(n.nearest().max(0) as usize)",
                    false => "|n: i64| \" \".repeat(n.max(0) as usize)",
                };
                let indent = match self.node_type(&args[1].value) {
                    Type::Int => format!("Some(({})({}))", spaces, indent),
                    Type::Str => format!("Some({})", indent),
                    Type::Optional(t) if *t == Type::Int => format!("({}).map({})", indent, spaces),
                    Type::Optional(_) => indent,
                    _ => "None".to_string(),
                };
                let mut parts = vec![value, indent];
                parts.extend(args[2..4].iter().map(|a| self.emit_expr_val(&a.value, ctx)));
                for a in &args[4..] {
                    parts.push(match self.node_type(&a.value) {
                        Type::Str => format!("Some({})", self.emit_expr_val(&a.value, ctx)),
                        _ => "None".to_string(),
                    });
                }
                format!("rat_json_dumps({})", parts.join(", "))
            }
            SQL_PARAMS => {
                let ty = self.node_type(&args[0].value);
                let given = self.emit_expr_val(&args[0].value, ctx);
                let names = args.get(1).map_or("vec![]".to_string(), |a| self.emit_expr_val(&a.value, ctx));
                match &ty {
                    Type::Tuple(ts) if ts.is_empty() => format!("({}, vec![])", names),
                    Type::Tuple(ts) => {
                        let values: Vec<String> = ts.iter().enumerate().map(|(i, t)| sql_value(t, &format!("t.{}", i))).collect();
                        format!("{{ let t = {}; ({}, vec![{}]) }}", given, names, values.join(", "))
                    }
                    Type::List(t) => format!("(vec![], {}.into_iter().map(|x| {}).collect::<Vec<_>>())", given, sql_value(t, "x")),
                    Type::Dict(_, t) => {
                        format!("{}.iter().map(|(k, x)| (k.clone(), {})).unzip::<_, _, Vec<_>, Vec<_>>()", given, sql_value(t, "x.clone()"))
                    }
                    _ => format!("(vec![], {}.values)", given),
                }
            }
            SQL_ROWS | SQL_ONE => {
                let handle = self.emit_expr_val(&args[0].value, ctx);
                let ty = self.typed.node_types.get(&call_id).cloned().unwrap_or(Type::Unknown);
                let row = match &ty {
                    Type::List(t) | Type::Optional(t) => (**t).clone(),
                    t => t.clone(),
                };
                let Type::Tuple(ts) = row else { return "unreachable!()".to_string() };
                let cells: String = ts.iter().enumerate().map(|(i, t)| format!("{}?, ", sql_cell(t, i))).collect();
                let read = format!("|r: &RatSqlRow| {{ r.count({})?; Ok(({})) }}", ts.len(), cells);
                match args.get(1) {
                    Some(count) => format!("rat_sql_rows(&{}, {}, {})", handle, self.emit_expr_val(&count.value, ctx), read),
                    None => format!("rat_sql_one(&{}, {})", handle, read),
                }
            }
            SQL_AS => {
                let value = self.emit_expr_val(&args[0].value, ctx);
                let ty = self.typed.node_types.get(&call_id).cloned().unwrap_or(Type::Unknown);
                let read = match ty.not_none() {
                    Type::Int => "rat_sql_as_int".to_string(),
                    Type::Float => "rat_sql_as_float".to_string(),
                    Type::Str => "rat_sql_as_str".to_string(),
                    Type::Bytes => "rat_sql_as_bytes".to_string(),
                    t => format!("|v| rat_sql_as_union(v, {:?})", t.display()),
                };
                match &ty {
                    Type::Optional(_) => format!("({}).map(|v| rat_sql_as(Some(v), {:?}, {}))", value, ty.display(), read),
                    _ => format!("rat_sql_as({}, {:?}, {})", value, ty.display(), read),
                }
            }
            JSON_LOADS => {
                let text = self.emit_expr_val(&args[0].value, ctx);
                let read = self.typed.node_types.get(&call_id).map(json_reader).unwrap_or_default();
                self.emit_checked(call_id, "rat_json_loads", &format!("{}, {}", text, read))
            }
            COLUMNS => {
                let rows = self.emit_items(&args[0].value, ctx);
                let row = match self.node_type(&args[0].value).iter_item_type() {
                    Some(Type::Tuple(ts)) => {
                        format!("|r| vec![{}]", (0..ts.len()).map(|i| format!("r.{}", i)).collect::<Vec<_>>().join(", "))
                    }
                    Some(Type::Str) => "|r| r.chars().map(|c| c.to_string()).collect::<Vec<_>>()".to_string(),
                    _ => "|r| r.into_iter().collect::<Vec<_>>()".to_string(),
                };
                format!("rat_columns({}.map({}).collect())", rows, row)
            }
            crate::codegen::debug::BREAKPOINT => "rat_breakpoint()".to_string(),
            "input" => {
                if args.is_empty() {
                    "rat_input(\"\")".to_string()
                } else {
                    format!("rat_input(&({}).rat_str())", self.emit_ref(&args[0].value, ctx))
                }
            }
            "list" => {
                if args.is_empty() {
                    let t = self.rt(result);
                    format!("<{}>::new()", t)
                } else if matches!(self.node_type(&args[0].value), Type::List(_)) {
                    self.emit_expr_val(&args[0].value, ctx)
                } else {
                    format!("{}.collect::<Vec<_>>()", self.emit_items(&args[0].value, ctx))
                }
            }
            _ if name.starts_with(crate::parser::ANY) => {
                let mut parts = Vec::new();
                // The place of the argument that is a name or a sign.
                let word = match &name[crate::parser::ANY.len()..] {
                    "op" | "unary" => Some(0),
                    "attr" | "setattr" | "method" | "round" | "format" => Some(1),
                    _ => None,
                };
                // Without a call, nothing can change a variable meanwhile.
                let mut is_calm = true;
                args.iter().for_each(|a| a.value.walk(&mut |x| {
                    is_calm &= match &x.kind {
                        ExprKind::Call { callee, .. } => matches!(&callee.kind, ExprKind::Name(n) if matches!(n.strip_prefix(crate::parser::ANY), Some("index" | "op" | "wrap"))),
                        ExprKind::Await(_) => false,
                        _ => true,
                    };
                }));
                if let ("index", true, [object, at]) = (&name[crate::parser::ANY.len()..], self.typed.own_numpy, args) {
                    if self.node_type(&at.value) == Type::Int {
                        let object = self.emit_any_arg(&object.value, is_calm, ctx);
                        return format!("rat_np_index1({}, {})", object, self.emit_value_coerced(&at.value, Some(&Type::Int), ctx));
                    }
                }
                if let ("index", true, [object, CallArg { value: Expr { id, kind: ExprKind::Tuple(ks), .. }, .. }]) = (&name[crate::parser::ANY.len()..], self.typed.own_numpy, args) {
                    // `a[i, j]` needs no tuple.
                    if let ([i, j], false) = (&ks[..], self.typed.operator_calls.contains_key(id)) {
                        if [i, j].iter().all(|k| self.node_type(k) == Type::Int) {
                            let object = self.emit_any_arg(&object.value, is_calm, ctx);
                            let [i, j] = [i, j].map(|k| self.emit_value_coerced(k, Some(&Type::Int), ctx));
                            return format!("rat_np_index2({}, {}, {})", object, i, j);
                        }
                    }
                }
                for (i, a) in args.iter().enumerate() {
                    if let (true, ExprKind::Str(text)) = (word == Some(i), &a.value.kind) {
                        parts.push(format!("{:?}", text));
                        continue;
                    }
                    parts.push(self.emit_any_arg(&a.value, is_calm, ctx));
                }
                match &name[crate::parser::ANY.len()..] {
                    "or" => format!("{{ let __rat_l = {}.clone(); if rat_any_truth(&__rat_l) {{ __rat_l }} else {{ {}.clone() }} }}", parts[0].replacen('&', "", 1), parts[1].replacen('&', "", 1)),
                    "and" => format!("{{ let __rat_l = {}.clone(); if rat_any_truth(&__rat_l) {{ {}.clone() }} else {{ __rat_l }} }}", parts[0].replacen('&', "", 1), parts[1].replacen('&', "", 1)),
                    _ => match self.typed.python_watch.get(&call_id) {
                        // The arguments are worked out first: they can use Python too.
                        Some(watch) => {
                            let lists: Vec<String> = watch.lists.iter().map(|n| n.to_string()).collect();
                            let own = crate::check::copies::list_number(call_id, false);
                            let names: Vec<String> = (0..parts.len()).map(|i| format!("__rat_a.{}", i)).collect();
                            let call = format!("{}({})", &name["__".len()..], names.join(", "));
                            format!("(match ({},) {{ __rat_a => {{ rat_python_watch({}, {}, &[{}]); let __rat_r = {}; rat_python_watch(0, 0, &[]); __rat_r }} }})", parts.join(", "), watch.marks, own, lists.join(", "), call)
                        }
                        None => format!("{}({})", &name["__".len()..], parts.join(", ")),
                    },
                }
            }
            "tuple" => format!("RatTuple {{ tuple_items: {} }}", self.emit_expr_val(&args[0].value, ctx)),
            "set" => {
                if args.is_empty() {
                    let t = self.rt(result);
                    format!("<{}>::new()", t)
                } else {
                    let it = self.emit_items(&args[0].value, ctx);
                    format!("{}.collect::<{}>()", it, self.rt(result))
                }
            }
            "dict" | "hashdict" => {
                let t = self.rt(result);
                match args {
                    [] => format!("<{}>::new()", t),
                    [a] if self.node_type(&a.value) == *result => self.emit_expr_val(&a.value, ctx),
                    [a, ..] => {
                        let pairs = match self.node_type(&a.value) {
                            Type::Dict(_, _) => format!(
                                "({}).iter().map(|(k, v)| (k.clone(), v.clone()))",
                                self.emit_ref(&a.value, ctx)
                            ),
                            _ => self.emit_items(&a.value, ctx),
                        };
                        format!("{}.collect::<{}>()", pairs, t)
                    }
                }
            }
            "open" => {
                let p = self.emit_ref(&args[0].value, ctx);
                match param(1) {
                    Some(m) if is_binary_mode(&m.value) => format!("rat_open_binary({}, {})", p, self.emit_ref(&m.value, ctx)),
                    Some(m) => {
                        let args = format!("{}, {}", p, self.emit_ref(&m.value, ctx));
                        self.emit_checked(call_id, "rat_open", &args)
                    }
                    None => self.emit_checked(call_id, "rat_open", &format!("{}, \"r\"", p)),
                }
            }
            "round" if self.node_type(&args[0].value).is_int_or_float() => {
                let x = self.emit_expr_val(&args[0].value, ctx);
                match param(1) {
                    Some(n) => format!("({}).rat_round_to({})", x, self.emit_expr_val(&n.value, ctx)),
                    None => format!("({}).rat_round()", x),
                }
            }
            "round" => {
                let float = self.node_type(&args[0].value) == Type::Float;
                let target = if float { Type::Float } else { Type::Int };
                let x = self.emit_number(&args[0].value, &target, ctx);
                match (param(1), float) {
                    (Some(n), true) => {
                        format!("rat_round_digits({}, {})", x, self.emit_expr_val(&n.value, ctx))
                    }
                    (Some(n), false) => {
                        format!("rat_round_int_digits({}, {})", x, self.emit_expr_val(&n.value, ctx))
                    }
                    (None, true) => self.emit_checked(call_id, "rat_float_to_int", &format!("rat_round_even({})", x)),
                    (None, false) => x,
                }
            }
            "gather" => {
                let tasks = self.emit_expr_val(&args[0].value, ctx);
                format!("rat_gather({})", tasks)
            }
            YIELD => {
                let v = self.emit_value_coerced(&args[0].value, ctx.yields.as_ref(), ctx);
                format!("{{ let __rat_y = {}; rat_yield(&__rat_out, __rat_y).await }}", v)
            }
            "iter" => {
                let a0 = &args[0].value;
                if matches!(self.node_type(a0), Type::Gen(_)) {
                    return self.emit_expr_val(a0, ctx);
                }
                format!("RatGen::from_items({}.collect::<Vec<_>>())", self.emit_items(a0, ctx))
            }
            "next" => {
                let a0 = &args[0].value;
                let (item, found) = match (&a0.kind, self.node_type(a0)) {
                    (ExprKind::Generator { elt, target, iter, cond }, Type::List(t)) => {
                        // Stops at the first item, like Python.
                        let label = self.fresh_tmp();
                        let looping = self.emit_comp_loop(elt, target, iter, cond.as_deref(), ctx, &mut |cg, elt| {
                            format!("break '{} Some({});", label, cg.emit_value_coerced(elt, Some(&t), ctx))
                        });
                        (*t, format!("('{}: {{ {} None }})", label, looping))
                    }
                    (_, Type::Gen(t)) => (*t, format!("({}).next()", self.emit_expr_val(a0, ctx))),
                    _ => return "unreachable!()".to_string(),
                };
                let Some(default) = args.get(1) else {
                    return format!("rat_next({})", found);
                };
                if *result != item {
                    let boxed = self.typed.is_boxed(&item);
                    return if boxed { format!("{}.map(std::boxed::Box::new)", found) } else { found };
                }
                let default = self.emit_value_coerced(&default.value, Some(&item), ctx);
                format!("{{ let __rat_found = {}; let __rat_other = {}; __rat_found.unwrap_or(__rat_other) }}", found, default)
            }
            "sleep_ms" => {
                let ms = self.emit_expr_val(&args[0].value, ctx);
                if ctx.is_async && ctx.yields.is_none() {
                    format!("rat_sleep_ms_async({}).await", ms)
                } else {
                    format!("rat_sleep_ms({})", ms)
                }
            }
            "map" | "filter" if self.can_return_from(call_id) => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_for_iter(&args[1].value, ctx);
                let step = if name == "map" {
                    let call = self.or_return("__rat_f.call_or(&mut (__rat_x,))");
                    format!("__rat_out.push({});", call)
                } else {
                    let call = self.or_return("__rat_f.call_or(&mut (__rat_x.clone(),))");
                    format!("if {} {{ __rat_out.push(__rat_x); }}", call)
                };
                format!(
                    "{{ let __rat_f = {}; let mut __rat_out = Vec::new(); for __rat_x in {} {{ {} }} __rat_out }}",
                    f, it, step
                )
            }
            FOLD => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_items(&args[1].value, ctx);
                let start = self.emit_value_coerced(&args[2].value, Some(result), ctx);
                let step = match result {
                    Type::List(_) => "__rat_sum.extend(__rat_x);".to_string(),
                    _ if self.can_return_from(call_id) => {
                        format!("__rat_sum = {};", self.or_return("__rat_f.call_or(&mut (__rat_sum, __rat_x))"))
                    }
                    _ => "__rat_sum = __rat_f.call(&mut (__rat_sum, __rat_x));".to_string(),
                };
                format!("{{ let __rat_f = {}; let mut __rat_sum = {}; for __rat_x in {} {{ {} }} __rat_sum }}", f, start, it, step)
            }
            "map" => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_for_iter(&args[1].value, ctx);
                format!(
                    "{{ let __rat_f = {}; ({}).into_iter().map(|__rat_x| __rat_f.call(&mut (__rat_x,))).collect::<Vec<_>>() }}",
                    f, it
                )
            }
            "filter" => {
                let f = self.emit_expr_val(&args[0].value, ctx);
                let it = self.emit_for_iter(&args[1].value, ctx);
                format!(
                    "{{ let __rat_f = {}; ({}).into_iter().filter(|__rat_x| __rat_f.call(&mut ((__rat_x).clone(),))).collect::<Vec<_>>() }}",
                    f, it
                )
            }
            _ => "()".to_string(),
        }
    }

    fn emit_math_fn(
        &mut self,
        call_id: NodeId,
        name: &str,
        args: &[CallArg],
        ctx: &FnCtx,
    ) -> String {
        let a0 = self.emit_expr_val(&args[0].value, ctx);
        match name {
            "sqrt" => self.emit_checked(call_id, "rat_sqrt", &format!("({}) as f64", a0)),
            "floor" => self.emit_checked(call_id, "rat_float_to_int", &format!("(({}) as f64).floor()", a0)),
            "ceil" => self.emit_checked(call_id, "rat_float_to_int", &format!("(({}) as f64).ceil()", a0)),
            "sin" | "cos" | "tan" | "exp" => {
                let x = self.fresh_tmp();
                let check = format!("{x}.{name}(), &[{x}], false, \"expected a finite input, got \"");
                let check = self.emit_checked(call_id, "rat_math_check", &check);
                format!("{{ let {x} = ({a0}) as f64; {check} }}")
            }
            "log" if args.len() == 2 => {
                let a1 = self.emit_expr_val(&args[1].value, ctx);
                let (x, base) = (self.fresh_tmp(), self.fresh_tmp());
                let log = |of: &str, arg: &Expr| {
                    let got = if self.node_type(arg) == Type::Float { ", got " } else { "" };
                    let check = format!("{of}.ln(), &[{of}], {of} == 0.0, \"expected a positive input{got}\"");
                    self.emit_checked(call_id, "rat_math_check", &check)
                };
                let (top, bottom) = (log(&x, &args[0].value), log(&base, &args[1].value));
                let divided = self.emit_checked(call_id, "rat_div", &format!("{top}, {bottom}"));
                format!("{{ let {x} = ({a0}) as f64; let {base} = ({a1}) as f64; {divided} }}")
            }
            "log" => {
                let x = self.fresh_tmp();
                let got = if self.node_type(&args[0].value) == Type::Float { ", got " } else { "" };
                let check = format!("{x}.ln(), &[{x}], {x} == 0.0, \"expected a positive input{got}\"");
                let check = self.emit_checked(call_id, "rat_math_check", &check);
                format!("{{ let {x} = ({a0}) as f64; {check} }}")
            }
            "pow" => {
                let a1 = self.emit_expr_val(&args[1].value, ctx);
                let (x, y) = (self.fresh_tmp(), self.fresh_tmp());
                let check = format!("{x}.powf({y}), &[{x}, {y}], {x} == 0.0 && {y} < 0.0, \"math domain error\"");
                let check = self.emit_checked(call_id, "rat_math_check", &check);
                format!(
                    "{{ let {x} = ({a0}) as f64; let {y} = ({a1}) as f64; {check} }}"
                )
            }
            _ => "0.0".to_string(),
        }
    }
}

/// One side of a comparison.
struct Operand<'e> {
    ty: Type,
    is_place: bool,
    source: OperandSource<'e>,
}

enum OperandSource<'e> {
    Expr(&'e Expr),
    Temp(String),
}

/// The arguments of a call, with what has to run before and after it.
#[derive(Default)]
struct MappedArgs {
    before: String,
    args: Vec<String>,
    after: String,
    /// `::<T>` after the name of the function.
    types: String,
}

impl MappedArgs {
    /// `callee(args)` with everything around it.
    fn call(&self, callee: &str) -> String {
        let call = format!("{}{}({})", callee, self.types, self.args.join(", "));
        if !self.after.is_empty() {
            format!("{{ {}let __rat_ret = {}; {}__rat_ret }}", self.before, call, self.after)
        } else {
            format!("{}{}", self.before, call).with_optional_block(!self.before.is_empty())
        }
    }
}

trait OptionalBlock {
    fn with_optional_block(self, wrap: bool) -> String;
}

impl OptionalBlock for String {
    fn with_optional_block(self, wrap: bool) -> String {
        if wrap {
            format!("{{ {} }}", self)
        } else {
            self
        }
    }
}

pub fn join_lets(temps: Vec<(String, String)>) -> String {
    temps.into_iter().map(|(n, v)| format!("let {} = {}; ", n, v)).collect()
}

/// With `--big-ints`, `value` for code that only looks at it: `(x).clone()` isn't copied then.
fn only_read(value: String) -> String {
    let inner = value.strip_prefix('(').and_then(|v| v.strip_suffix(").clone()"));
    let Some(inner) = inner.filter(|v| big_ints() && !v.contains(['"', '\''])) else {
        return value;
    };
    let mut depth = 0;
    let is_whole = inner.chars().all(|c| {
        depth += (c == '(') as i32 - (c == ')') as i32;
        depth >= 0
    });
    if is_whole { format!("&({})", inner) } else { value }
}

/// The value of an index written as a number, such as `0` or `-1`.
pub fn literal_index(index: &Expr) -> Option<i64> {
    match &index.kind {
        ExprKind::Int(i) => Some(*i),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            expr,
        } => match expr.kind {
            ExprKind::Int(i) => i.checked_neg(),
            _ => None,
        },
        _ => None,
    }
}

pub fn tuple_position(i: i64, len: usize) -> i64 {
    if i < 0 {
        i + len as i64
    } else {
        i
    }
}

/// Do `a` and `b` name the same variable, field or item?
fn same_place(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Name(x), ExprKind::Name(y)) => x == y,
        (ExprKind::Int(x), ExprKind::Int(y)) => x == y,
        (ExprKind::Str(x), ExprKind::Str(y)) => x == y,
        (ExprKind::Attr { value: v, name: n }, ExprKind::Attr { value: w, name: m }) => {
            n == m && same_place(v, w)
        }
        (ExprKind::Index { value: v, index: i }, ExprKind::Index { value: w, index: j }) => {
            same_place(v, w) && same_place(i, j)
        }
        _ => false,
    }
}

/// How to pass arguments to a function. An `async def` gets values, even to change them.
fn lent_modes(sig: &crate::check::FuncSig) -> Vec<ParamMode> {
    let modes = sig.param_modes.iter();
    modes
        .map(|m| match m {
            ParamMode::BorrowMut if sig.is_async => ParamMode::Owned,
            m => *m,
        })
        .collect()
}

/// Can values of this type be equal to an int?
fn is_number(ty: &Type) -> bool {
    ty.is_numeric() || *ty == Type::Bool
}

/// The variable that the place `e`, such as `x.a[0]`, starts at.
fn root_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Attr { value, .. } => root_name(value),
        ExprKind::Index { value, index } if matches!(index.kind, ExprKind::Name(_) | ExprKind::Int(_) | ExprKind::Str(_)) => {
            root_name(value)
        }
        _ => None,
    }
}

fn is_same_place(a: &Expr, b: &Expr) -> bool {
    match (&a.kind, &b.kind) {
        (ExprKind::Name(a), ExprKind::Name(b)) | (ExprKind::Str(a), ExprKind::Str(b)) => a == b,
        (ExprKind::Int(a), ExprKind::Int(b)) => a == b,
        (ExprKind::Attr { value: a, name: n }, ExprKind::Attr { value: b, name: m }) => n == m && is_same_place(a, b),
        (ExprKind::Index { value: a, index: i }, ExprKind::Index { value: b, index: j }) => {
            is_same_place(a, b) && is_same_place(i, j)
        }
        _ => false,
    }
}

/// Does `e` use the variable `root` only to reach `place`?
fn only_uses(e: &Expr, place: &Expr, root: &str) -> bool {
    is_same_place(e, place)
        || !matches!(&e.kind, ExprKind::Name(n) if n == root)
            && e.children().into_iter().all(|c| only_uses(c, place, root))
}

/// The texts in `("a", "b")` or `["a", "b"]`.
fn fixed_texts<'a>(o: &'a Operand) -> Option<Vec<&'a str>> {
    let OperandSource::Expr(e) = &o.source else { return None };
    let (ExprKind::Tuple(items) | ExprKind::List(items)) = &e.kind else { return None };
    let texts = items.iter().map(|e| match &e.kind {
        ExprKind::Str(s) => Some(s.as_str()),
        _ => None,
    });
    texts.collect::<Option<Vec<_>>>().filter(|t| !t.is_empty())
}

fn is_place_expr(expr: &Expr) -> bool {
    constant_read(expr).is_some() || matches!(
        expr.kind,
        ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. }
    )
}


fn opt_expr_rust(cg: &mut Codegen, opt: Option<&Expr>, ctx: &FnCtx) -> String {
    match opt {
        Some(e) => format!("Some({})", cg.emit_expr_val(e, ctx)),
        None => "None".to_string(),
    }
}

fn math_const_rust(name: &str) -> &'static str {
    match name {
        "pi" => "std::f64::consts::PI",
        "e" => "std::f64::consts::E",
        "inf" => "f64::INFINITY",
        "tau" => "std::f64::consts::TAU",
        "nan" => "f64::NAN",
        _ => "0.0",
    }
}

fn format_float_lit(v: f64) -> String {
    if v.is_nan() {
        "f64::NAN".to_string()
    } else if v.is_infinite() {
        if v.is_sign_negative() {
            "f64::NEG_INFINITY".to_string()
        } else {
            "f64::INFINITY".to_string()
        }
    } else {
        let s = format!("{:?}", v);
        if s.contains('.') || s.contains('e') || s.contains('E') {
            format!("{}f64", s)
        } else {
            format!("{}.0f64", s)
        }
    }
}

/// The Rust function that gives a reference to the value of a global constant.
pub fn constant_getter(name: &str) -> String {
    escape_rust_ident(&format!("__rat_get_const_{}", name))
}

/// The name of a class as Python shows it.
pub fn short_name(class: &str) -> String {
    let shown = crate::types::unmangle_display(class);
    shown.rsplit('.').next().unwrap_or_default().to_string()
}

/// What SQLite stores for `x`, a value of type `t`.
fn sql_value(t: &Type, x: &str) -> String {
    match t {
        Type::Int => format!("Some(RatUnion::V_int({}))", x),
        Type::Bool => format!("Some(RatUnion::V_int(i64::from({})))", x),
        Type::Float => format!("Some(RatUnion::V_float({}))", x),
        Type::Str => format!("Some(RatUnion::V_str({}))", x),
        Type::Bytes => format!("Some(RatUnion::V_bytes(std::boxed::Box::new({})))", x),
        Type::Optional(t) => format!("({}).and_then(|x| {})", x, sql_value(t, "x")),
        Type::Union(ts) if ts.contains(&Type::Bool) => {
            format!("Some(match {} {{ RatUnion::V_bool(b) => RatUnion::V_int(i64::from(b)), x => x }})", x)
        }
        Type::Union(_) => format!("Some({})", x),
        _ => format!("{{ let _ = {}; None }}", x),
    }
}

/// Reads the column `i` as a value of type `t`.
fn sql_cell(t: &Type, i: usize) -> String {
    match t {
        Type::Int => format!("r.int({})", i),
        Type::Float => format!("r.float({})", i),
        Type::Str => format!("r.str({})", i),
        Type::Bytes => format!("r.bytes({})", i),
        Type::Optional(t) => format!("r.option({}, || {})", i, sql_cell(t, i)),
        t => format!("r.union({}, {:?})", i, t.display()),
    }
}

/// A closure that makes a value of type `t` from a part of a JSON text.
fn json_reader(t: &Type) -> String {
    let inner = |function: &str, t: &Type| format!("|v: &RatJsonValue| {}(v, {})", function, json_reader(t));
    match t {
        Type::Int => "rat_json_int".to_string(),
        Type::Float => "rat_json_float".to_string(),
        Type::Bool => "rat_json_bool".to_string(),
        Type::Str => "rat_json_str".to_string(),
        Type::Optional(t) => inner("rat_json_option", t),
        Type::List(t) => inner("rat_json_list", t),
        Type::Dict(_, t) => inner("rat_json_dict", t),
        Type::Any => "rat_json_any".to_string(),
        Type::Union(ts) => {
            // An int only becomes a float if there is no better type for it.
            let (last, first): (Vec<&Type>, Vec<&Type>) = ts.iter().partition(|t| **t == Type::Float);
            let tries = first.into_iter().chain(last).map(|t| {
                let made = if t.is_boxed_member() { "std::boxed::Box::new(x)" } else { "x" };
                format!("if let Some(x) = rat_json_try(v, {}) {{ return Ok({}({})); }}", json_reader(t), t.variant(), made)
            });
            let tries: Vec<String> = tries.collect();
            format!("|v: &RatJsonValue| {{ {} rat_json_wrong({:?}, v) }}", tries.join(" "), t.display())
        }
        _ => "rat_json_none".to_string(),
    }
}

/// The hash of the place `x`. Equal numbers have the same one.
/// A `&RatBytes` that is made once.
fn bytes_literal(data: &[u8]) -> String {
    let text = data.escape_ascii();
    format!("{{ static DATA: std::sync::OnceLock<RatBytes> = std::sync::OnceLock::new(); DATA.get_or_init(|| rat_bytes(b\"{}\".to_vec())) }}", text)
}

fn hash_of(ty: &Type, x: &str) -> String {
    match ty {
        Type::Float => format!("rat_hash_float({})", x),
        Type::Optional(t) => format!("(match &{} {{ Some(x) => {}, None => 0 }})", x, hash_of(t, "(*x)")),
        Type::Tuple(ts) => {
            let parts: Vec<String> = ts.iter().enumerate().map(|(i, t)| hash_of(t, &format!("{}.{}", x, i))).collect();
            format!("rat_hash_all(&[{}])", parts.join(", "))
        }
        Type::None => "0".to_string(),
        Type::Items(t) => {
            format!("rat_hash_all(&({}).tuple_items.iter().map(|x| {}).collect::<Vec<_>>())", x, hash_of(t, "(*x)"))
        }
        _ => format!("rat_hash_value(&{})", x),
    }
}

/// Is `e` the list inside a tuple of any length?
fn is_tuple_list(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Attr { name, .. } if name == crate::check::TUPLE_ITEMS)
}
