use crate::parser::{SET_SLICE, SHOW_REPR, SHOW_STR, YIELD};

pub const BUILTIN_NAMES: &[&str] = &[
    "print",
    "len",
    "range",
    "str",
    "int",
    "float",
    "bool",
    "abs",
    "min",
    "max",
    "sum",
    "any",
    "all",
    "sorted",
    "reversed",
    "enumerate",
    "zip",
    "input",
    "list",
    "set",
    "dict",
    "hashdict",
    "round",
    "repr",
    "divmod",
    "ord",
    "chr",
    "bin",
    "oct",
    "hex",
    "pow",
    "isinstance",
    "spawn",
    "gather",
    "sleep_ms",
    "Mutex",
    "map",
    "filter",
    "open",
    "next",
    "iter",
    YIELD,
    SHOW_REPR,
    SHOW_STR,
];

pub const LIST_METHODS: &[&str] = &[
    "append", "pop", "insert", "extend", "reverse", "sort", "clear", "copy", "index",
    "count", "remove",
];

pub const LIST_MUTATING_METHODS: &[&str] = &[
    "append", "pop", "insert", "extend", "reverse", "sort", "clear", "remove", SET_SLICE,
];

pub const STR_METHODS: &[&str] = &[
    "upper",
    "lower",
    "strip",
    "lstrip",
    "rstrip",
    "split",
    "join",
    "replace",
    "startswith",
    "endswith",
    "find",
    "count",
    "isdigit",
    "title",
    "format",
];

pub const DICT_METHODS: &[&str] = &["get", "keys", "values", "items", "pop", "clear", "copy", "update"];

pub const DICT_MUTATING_METHODS: &[&str] = &["pop", "clear", "update"];

pub const SET_METHODS: &[&str] = &[
    "add",
    "remove",
    "discard",
    "pop",
    "clear",
    "copy",
    "union",
    "intersection",
    "difference",
    "issubset",
    "issuperset",
];

pub const SET_MUTATING_METHODS: &[&str] = &["add", "remove", "discard", "pop", "clear"];

pub const MATH_FUNCTIONS: &[&str] = &["sqrt", "floor", "ceil", "sin", "cos", "tan", "log", "exp", "pow"];

pub const MATH_CONSTANTS: &[&str] = &["pi", "e", "inf"];

pub const FILE_METHODS: &[&str] = &["read", "readlines", "readline", "write", "close"];

pub const OS_FUNCTIONS: &[&str] = &[
    "getenv",
    "exists",
    "read_text",
    "write_text",
    "remove",
    "listdir",
];

pub const SYS_FUNCTIONS: &[&str] = &["exit"];

pub fn is_mutating_builtin_method(is_list: bool, is_dict: bool, method: &str) -> bool {
    if is_list {
        LIST_MUTATING_METHODS.contains(&method)
    } else if is_dict {
        DICT_MUTATING_METHODS.contains(&method)
    } else {
        SET_MUTATING_METHODS.contains(&method)
    }
}
