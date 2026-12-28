//! The methods of `bytes`, and the functions that make or read one. Each is a function of the
//! runtime.

use crate::check::text_methods::{Arg, TextMethod};
use crate::types::Type;

/// `bytes.fromhex(text)`, `int.from_bytes(data, order)` and `n.to_bytes(length, order)`, as the
/// parser of library calls names them.
pub const FROM_HEX: &str = "__bytes_fromhex";
pub const FROM_BYTES: &str = "__int_from_bytes";
pub const TO_BYTES: &str = "to_bytes";

/// Rat writes `data=x` for `requests` as `data=SEND_DATA(x, ...)`, with the arguments of
/// `JSON_DUMPS`, and `files=x` as `files=SEND_FILES(x)`.
pub const SEND_DATA: &str = "__requests_data";
pub const SEND_FILES: &str = "__requests_files";

/// For `sqlite3`: the values for a query, its rows as tuples, the next one, and one value.
pub const SQL_PARAMS: &str = "__sql_params";
pub const SQL_ROWS: &str = "__sql_rows";
pub const SQL_ONE: &str = "__sql_one";
pub const SQL_AS: &str = "__sql_as";

pub const BYTES_METHODS: &[&str] = &[
    "count", "decode", "endswith", "find", "hex", "index", "isalnum", "isalpha", "isascii", "isdigit", "islower",
    "isspace", "isupper", "join", "ljust", "lower", "lstrip", "partition", "removeprefix", "removesuffix", "replace",
    "rfind", "rindex", "rjust", "rpartition", "rsplit", "rstrip", "split", "splitlines", "startswith", "strip", "upper",
];

type Params = &'static [(&'static str, Arg, Option<&'static str>)];

const ENDS: Params = &[("", Arg::ManyBytes, None), ("", Arg::IntOrNone, Some("None")), ("", Arg::IntOrNone, Some("None"))];
const SEARCH: Params = &[("", Arg::BytesOrInt, None), ("", Arg::IntOrNone, Some("None")), ("", Arg::IntOrNone, Some("None"))];
const SPLIT: Params = &[("sep", Arg::BytesOrNone, Some("None")), ("maxsplit", Arg::Int, Some("-1"))];
const PAD: Params = &[("", Arg::Int, None), ("", Arg::Bytes, Some("b\" \""))];

pub fn bytes_method(method: &str) -> Option<TextMethod> {
    use Arg::*;
    fn list() -> Type {
        Type::List(Box::new(Type::Bytes))
    }
    let (params, ret): (Params, fn() -> Type) = match method {
        "decode" => (&[("encoding", Str, Some("\"utf-8\"")), ("errors", Str, Some("\"strict\""))], || Type::Str),
        "hex" => (&[("sep", StrOrNone, Some("None")), ("bytes_per_sep", Int, Some("1"))], || Type::Str),
        "startswith" | "endswith" => (ENDS, || Type::Bool),
        "find" | "rfind" | "index" | "rindex" | "count" => (SEARCH, || Type::Int),
        "split" | "rsplit" => (SPLIT, list),
        "splitlines" => (&[("keepends", Bool, Some("false"))], list),
        "partition" | "rpartition" => {
            (&[("", Bytes, None)], || Type::Tuple(vec![Type::Bytes, Type::Bytes, Type::Bytes]))
        }
        "join" => (&[("", BytesItems, None)], || Type::Bytes),
        "replace" => (&[("", Bytes, None), ("", Bytes, None), ("", Int, Some("-1"))], || Type::Bytes),
        "strip" | "lstrip" | "rstrip" => (&[("", BytesOrNone, Some("None"))], || Type::Bytes),
        "removeprefix" | "removesuffix" => (&[("", Bytes, None)], || Type::Bytes),
        "upper" | "lower" => (&[], || Type::Bytes),
        "ljust" | "rjust" => (PAD, || Type::Bytes),
        "isalnum" | "isalpha" | "isascii" | "isdigit" | "islower" | "isspace" | "isupper" => (&[], || Type::Bool),
        _ => return None,
    };
    Some(TextMethod { params, ret })
}

/// The functions that take no value before a dot, and `n.to_bytes`.
pub fn bytes_function(name: &str) -> Option<(&'static str, TextMethod)> {
    use Arg::*;
    let (function, params, ret): (_, Params, fn() -> Type) = match name {
        FROM_HEX => ("rat_bytes_fromhex", &[("", Str, None)], || Type::Bytes),
        FROM_BYTES => (
            "rat_int_from_bytes",
            &[("bytes", Bytes, None), ("byteorder", Str, Some("\"big\"")), ("*signed", Bool, Some("false"))],
            || Type::Int,
        ),
        TO_BYTES => (
            "rat_int_to_bytes",
            &[("length", Int, Some("1")), ("byteorder", Str, Some("\"big\"")), ("*signed", Bool, Some("false"))],
            || Type::Bytes,
        ),
        _ => return None,
    };
    Some((function, TextMethod { params, ret }))
}

/// Is `mode` one that opens a binary file?
pub fn is_binary_mode(mode: &crate::ast::Expr) -> bool {
    matches!(&mode.kind, crate::ast::ExprKind::Str(m) if m.contains('b'))
}
