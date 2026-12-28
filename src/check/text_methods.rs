//! The methods of `str` that are functions of the runtime with the name `rat_text_<method>`.

use crate::ast::{CallArg, ExprKind};
use crate::types::Type;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Arg {
    Str,
    Int,
    Bool,
    /// A `str`, or None for the usual way to split.
    StrOrNone,
    IntOrNone,
    /// A `str`, or a tuple of them.
    Many,
    Bytes,
    BytesOrNone,
    /// Some `bytes`, or the number of a single one.
    BytesOrInt,
    /// Some `bytes`, or a tuple of them.
    ManyBytes,
    /// Anything that gives `bytes` one by one.
    BytesItems,
}

pub struct TextMethod {
    /// The names of the parameters, their types, and the Rust value of those that can be left out.
    pub params: &'static [(&'static str, Arg, Option<&'static str>)],
    pub ret: fn() -> Type,
}

pub const TEXT_METHODS: &[&str] = &[
    "capitalize", "casefold", "center", "encode", "expandtabs", "index", "isalnum", "isalpha", "isascii", "isdecimal",
    "isidentifier", "islower", "isnumeric", "isspace", "istitle", "isupper", "ljust", "partition", "removeprefix",
    "removesuffix", "rfind", "rindex", "rjust", "rpartition", "rsplit", "splitlines", "swapcase", "zfill",
];

/// The runtime function behind `text.method(args)`, if it is one. Common calls like
/// `text.split(",")` have their own code.
pub fn text_method(method: &str, args: &[CallArg]) -> Option<TextMethod> {
    use Arg::*;
    let is_tuple = args.first().is_some_and(|a| matches!(a.value.kind, ExprKind::Tuple(_)));
    let (params, ret): (&'static [_], fn() -> Type) = match method {
        "encode" => (&[("encoding", Str, Some("\"utf-8\"")), ("errors", Str, Some("\"strict\""))], || Type::Bytes),
        "capitalize" | "casefold" | "swapcase" => (&[], || Type::Str),
        "isalnum" | "isalpha" | "isascii" | "isdecimal" | "isidentifier" | "islower" | "isnumeric" | "isspace"
        | "istitle" | "isupper" => (&[], || Type::Bool),
        "center" | "ljust" | "rjust" => (&[("", Int, None), ("", Str, Some("\" \""))], || Type::Str),
        "zfill" => (&[("", Int, None)], || Type::Str),
        "expandtabs" => (&[("tabsize", Int, Some("8"))], || Type::Str),
        "removeprefix" | "removesuffix" => (&[("", Str, None)], || Type::Str),
        "partition" | "rpartition" => (&[("", Str, None)], || Type::Tuple(vec![Type::Str, Type::Str, Type::Str])),
        "splitlines" => (&[("keepends", Bool, Some("false"))], || Type::List(Box::new(Type::Str))),
        "rsplit" => (SPLIT, || Type::List(Box::new(Type::Str))),
        "split" if args.len() > 1 || args.iter().any(|a| a.name.as_deref() == Some("maxsplit")) || is_none(args) => {
            (SPLIT, || Type::List(Box::new(Type::Str)))
        }
        "index" | "rindex" | "rfind" => (SEARCH, || Type::Int),
        "find" | "count" if args.len() > 1 => (SEARCH, || Type::Int),
        "startswith" | "endswith" if args.len() > 1 || is_tuple => {
            (&[("", Many, None), ("", IntOrNone, Some("None")), ("", IntOrNone, Some("None"))], || Type::Bool)
        }
        "replace" if args.len() > 2 => (&[("", Str, None), ("", Str, None), ("count", Int, None)], || Type::Str),
        _ => return None,
    };
    Some(TextMethod { params, ret })
}

fn is_none(args: &[CallArg]) -> bool {
    matches!(args, [a] if matches!(a.value.kind, ExprKind::None))
}

const SPLIT: &[(&str, Arg, Option<&str>)] = &[("sep", Arg::StrOrNone, Some("None")), ("maxsplit", Arg::Int, Some("-1"))];
const SEARCH: &[(&str, Arg, Option<&str>)] =
    &[("", Arg::Str, None), ("", Arg::IntOrNone, Some("None")), ("", Arg::IntOrNone, Some("None"))];
