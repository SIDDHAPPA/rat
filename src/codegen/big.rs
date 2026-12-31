//! `--big-ints`: an `int` of any size.
//!
//! The runtime and the generated code use `i64` for an `int`. With this option, a pass over the
//! generated code replaces the type with `RatInt`, and puts a function around each function of
//! the runtime that takes or returns an `i64`. The runtime itself stays as it is.

use std::collections::{BTreeSet, HashMap};

pub const RUNTIME: &str = include_str!("../runtime/bigint.rs");

/// A function of the runtime with an `i64` in its signature.
struct Function {
    generics: String,
    params: Vec<String>,
    ret: String,
    bounds: String,
}

/// Functions that take a place in a list or text, or a count where a very large number means
/// "all": the nearest number of 64 bits gives the same result.
fn takes_place(name: &str) -> bool {
    let name = name.strip_suffix("_or").unwrap_or(name);
    let starts = ["rat_at", "rat_tuple_at", "rat_list_del", "rat_list_pop", "rat_list_insert", "rat_set_slice", "rat_slice", "rat_str_at", "rat_text_", "rat_bytes_"];
    starts.iter().any(|s| name.starts_with(s)) && name != "rat_bytes_zeros" && name != "rat_bytes_repeat"
        || name == "rat_round_digits"
}

/// Splits at the commas that are outside of all brackets.
fn split(text: &str) -> Vec<String> {
    let (mut parts, mut depth, mut start) = (Vec::new(), 0, 0);
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '<' | '{' => depth += 1,
            '>' if before == '-' => {}
            ')' | ']' | '>' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..i].trim().to_string());
                start = i + 1;
            }
            _ => {}
        }
        before = c;
    }
    parts.push(text[start..].trim().to_string());
    parts.retain(|p| !p.is_empty());
    parts
}

/// The end of the brackets that `text` starts with.
fn closing(text: &str) -> usize {
    let (mut depth, mut before) = (0, ' ');
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '<' => depth += 1,
            '>' if before == '-' => {}
            ')' | ']' | '>' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return i + 1;
        }
        before = c;
    }
    text.len()
}

/// The functions of `runtime` with an `i64`, except those that are written by hand.
fn functions(runtime: &str) -> HashMap<String, Function> {
    let mut found = HashMap::new();
    for part in runtime.split("\nfn rat_").skip(1) {
        let end = part.find(['(', '<']).unwrap_or(0);
        let name = format!("rat_{}", &part[..end]);
        let rest = &part[end..];
        let after = if rest.starts_with('<') { closing(rest) } else { 0 };
        let (generics, rest) = rest.split_at(after);
        let (params, rest) = rest.split_at(closing(rest));
        let tail = rest[..rest.find('{').unwrap_or(0)].replace("RatReMatch", "(Vec<i64>, Vec<String>)");
        let (ret, bounds) = match tail.split_once("where") {
            Some((ret, bounds)) => (ret, format!(" where {}", bounds.trim())),
            None => (tail.as_str(), String::new()),
        };
        let params: Vec<String> = split(&params[1..params.len() - 1])
            .iter()
            .map(|p| p[top_colon(p) + 1..].trim().to_string())
            .collect();
        let ret = ret.trim().trim_start_matches("->").trim().to_string();
        let is_plain = |t: &String| !t.contains("i64") || !t.contains("impl ") && !t.starts_with('&');
        if params.iter().chain([&ret]).any(|t| t.contains("i64")) && params.iter().all(is_plain) {
            found.insert(name, Function { generics: generics.to_string(), params, ret, bounds });
        }
    }
    found
}

/// The colon between a parameter, which may be `(a, b)`, and its type.
fn top_colon(param: &str) -> usize {
    let start = if param.starts_with('(') { closing(param) } else { 0 };
    start + param[start..].find(':').unwrap_or(0)
}

/// Turns `value` of the type `ty`, as it is written with `i64`, from a `RatInt` into an `i64` or
/// back.
pub fn convert(value: &str, ty: &str, to_big: bool, near: bool) -> String {
    let ty = ty.trim();
    if !ty.contains("i64") {
        return value.to_string();
    }
    let inner = |start: &str| ty.strip_prefix(start).and_then(|t| t.strip_suffix('>'));
    if ty == "i64" {
        return match (to_big, near) {
            (true, _) => format!("RatSmall({})", value),
            (_, true) => format!("({}).near()", value),
            _ => format!("({}).small()", value),
        };
    }
    if let Some(t) = inner("Option<") {
        return format!("({}).map(|x| {})", value, convert("x", t, to_big, near));
    }
    if let Some(t) = inner("Result<") {
        let ok = &split(t)[0];
        return format!("({}).map(|x| {})", value, convert("x", ok, to_big, near));
    }
    if let Some(t) = inner("Vec<") {
        return format!("({}).into_iter().map(|x| {}).collect::<Vec<_>>()", value, convert("x", t, to_big, near));
    }
    if let Some(t) = inner("RatDict<").or(inner("std::collections::BTreeSet<")) {
        let parts = split(t);
        let item = if parts.len() == 2 { format!("({}, {})", parts[0], parts[1]) } else { parts[0].clone() };
        return format!("({}).into_iter().map(|x| {}).collect()", value, convert("x", &item, to_big, near));
    }
    if ty.starts_with('(') {
        let parts = split(&ty[1..ty.len() - 1]);
        let names: String = (0..parts.len()).map(|i| format!("x{}, ", i)).collect();
        let values: String =
            parts.iter().enumerate().map(|(i, t)| convert(&format!("x{}", i), t, to_big, near) + ", ").collect();
        return format!("{{ let ({}) = {}; ({}) }}", names, value, values);
    }
    value.to_string()
}

fn wrapper(name: &str, f: &Function) -> String {
    let near = takes_place(name);
    let big = |t: &str| t.replace("i64", "RatInt");
    let param = |t: &str| if t == "i64" { "impl RatAsSmall".to_string() } else { big(t) };
    let params: Vec<String> = f.params.iter().enumerate().map(|(i, t)| format!("p{}: {}", i, param(t))).collect();
    let args: Vec<String> =
        f.params.iter().enumerate().map(|(i, t)| convert(&format!("p{}", i), t, false, near)).collect();
    let call = convert(&format!("{}({})", name, args.join(", ")), &f.ret, true, false);
    let ret = if f.ret.is_empty() { String::new() } else { format!(" -> {}", big(&f.ret)) };
    format!("#[inline(always)]\nfn big_{}{}({}){}{} {{ {} }}\n", name, f.generics, params.join(", "), ret, f.bounds, call)
}

/// Replaces the `i64`s in the generated `code`. Also returns the functions that it needs then.
/// `runtime` is what else is in the program.
pub fn replace_ints(code: &str, runtime: &str) -> (String, String) {
    let known = functions(runtime);
    let by_hand: BTreeSet<&str> = RUNTIME
        .split("\nfn big_")
        .skip(1)
        .map(|p| &p[..p.find(['(', '<']).unwrap_or(0)])
        .collect();
    let mut out = String::with_capacity(code.len() * 5 / 4);
    let mut used = BTreeSet::new();
    // The open brackets: is each a call that gets an item of a list?
    let mut calls: Vec<bool> = Vec::new();
    let bytes = code.as_bytes();
    let is_word = |b: u8| b == b'_' || b.is_ascii_alphanumeric() || b >= 128;
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        match bytes[i] {
            b'"' => {
                i += 1;
                while bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            // A character, or the name of a lifetime.
            b'\'' => {
                let next = code[i + 1..].chars().next().map_or(0, |c| c.len_utf8());
                if bytes[i + 1] == b'\\' {
                    i += 3;
                    while bytes[i] != b'\'' {
                        i += 1;
                    }
                    i += 1;
                } else if bytes.get(i + 1 + next) == Some(&b'\'') {
                    i += next + 2;
                } else {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b if is_word(b) => {
                while i < bytes.len() && is_word(bytes[i]) {
                    i += 1;
                }
                let word = &code[start..i];
                let is_number = b.is_ascii_digit();
                if let (true, Some(n)) = (is_number, word.strip_suffix("i64")) {
                    let minus = out.ends_with('-') && !out.ends_with("--");
                    if minus {
                        out.pop();
                    }
                    out.push_str(&format!("RatSmall({}{}i64)", if minus { "-" } else { "" }, n));
                    continue;
                }
                if word == "as" {
                    let ty = ["i64", "f64", "usize"].into_iter().find(|t| {
                        code[i..].trim_start().strip_prefix(*t).is_some_and(|r| !r.bytes().next().is_some_and(is_word))
                    });
                    if let Some(ty) = ty {
                        out.truncate(out.trim_end().len());
                        // `(*x as f64)`: calling a method needs no `*`.
                        let name = out.rfind(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(0);
                        if out[..name + 1].ends_with("(*") {
                            out.remove(name);
                        }
                        out.push_str(if ty == "i64" { ".rat_as_int()" } else if ty == "f64" { ".rat_as_f64()" } else { ".rat_as_usize()" });
                        i += code[i..].find(ty).unwrap_or(0) + ty.len();
                        continue;
                    }
                }
                match word {
                    "i64" => out.push_str("RatInt"),
                    "RatRange" => out.push_str("RatIntRange"),
                    _ if by_hand.contains(word) => {
                        out.push_str("big_");
                        out.push_str(word);
                    }
                    // The variable may be used again.
                    _ if word.starts_with("__rat_t")
                        && calls.last() == Some(&true)
                        && out.ends_with(", ")
                        && code[i..].starts_with(')') => {
                        out.push('&');
                        out.push_str(word);
                    }
                    _ => {
                        if let Some((name, _)) = known.get_key_value(word) {
                            used.insert(name.as_str());
                            out.push_str("big_");
                        }
                        out.push_str(word);
                    }
                }
                continue;
            }
            b'(' => {
                let gets_item = |f| out.ends_with(f);
                calls.push(["rat_at", "rat_at_or", "rat_tuple_at", "rat_tuple_at_or", "rat_at_mut", "rat_at_mut_or"].into_iter().any(gets_item));
                i += 1;
            }
            b')' => {
                calls.pop();
                i += 1;
            }
            _ => i += 1,
        }
        // Part of a character that takes several bytes is never a start.
        while !code.is_char_boundary(i) {
            i += 1;
        }
        out.push_str(&code[start..i]);
    }
    let more = used.iter().map(|n| wrapper(n, &known[*n])).collect();
    (out, more)
}

/// The parts of the number type that the modules in `runtime` need.
pub fn runtime_for(runtime: &str) -> String {
    let mut out = String::new();
    for (i, part) in RUNTIME.split("// --- ").enumerate() {
        let (name, code) = part.split_once('\n').unwrap_or((part, ""));
        let is_used = match name {
            "bytes" => runtime.contains("struct RatBytes("),
            "json" => runtime.contains("trait RatJson "),
            _ => false,
        };
        match i {
            0 => out.push_str(part),
            _ if is_used => out.push_str(code),
            _ => {}
        }
    }
    out
}

/// The values that JSON and SQLite give the program are the program's own numbers.
pub fn module(module: &str, code: &str) -> String {
    let changes: &[(&str, &str)] = match module {
        "json__ requests__" => &[
            ("    Int(i64),", "    Int(RatInt),"),
            ("fn rat_json_int(v: &RatJsonValue) -> RatJsonRead<'_, i64> {", "fn rat_json_int(v: &RatJsonValue) -> RatJsonRead<'_, RatInt> {"),
            ("RatJsonValue::Int(n) = v { Ok(*n) }", "RatJsonValue::Int(n) = v { Ok(n.clone()) }"),
            ("RatJsonValue::Int(n) => Ok(*n as f64)", "RatJsonValue::Int(n) => Ok(n.rat_as_f64())"),
        ],
        "sqlite3__" => &[
            ("(s.stmt, i, *n)", "(s.stmt, i, n.small_or()?)"),
            ("RatUnion::V_int(unsafe { (rat_sql().column_int64)(self.stmt, i) })", "RatUnion::V_int(RatSmall(unsafe { (rat_sql().column_int64)(self.stmt, i) }))"),
            ("Ok(RatUnion::V_float(n as f64)),\n            _", "Ok(RatUnion::V_float(n.rat_as_f64())),\n            _"),
            ("Ok(RatUnion::V_float(n as f64)),\n        v", "Ok(RatUnion::V_float(n.rat_as_f64())),\n        v"),
            ("RatUnion::V_int(n) => Ok(n as f64)", "RatUnion::V_int(n) => Ok(n.rat_as_f64())"),
            ("fn rat_sql_as_int(v: RatUnion) -> Result<i64, RatUnion> {", "fn rat_sql_as_int(v: RatUnion) -> Result<RatInt, RatUnion> {"),
            ("fn int(&self, i: c_int) -> RatSqlResult<i64> {", "fn int(&self, i: c_int) -> RatSqlResult<RatInt> {"),
            ("Ok(unsafe { (rat_sql().column_int64)(self.stmt, i) })", "Ok(RatSmall(unsafe { (rat_sql().column_int64)(self.stmt, i) }))"),
        ],
        _ => &[],
    };
    changes.iter().fold(code.to_string(), |code, (from, to)| {
        assert!(code.contains(from), "the runtime of {} doesn't have `{}`", module, from);
        code.replace(from, to)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_only_code() {
        let code = "let s = \"5i64 as i64 \\\" rat_mod(\"; let c = '\"'; f(-5i64, 6i64, x as i64, 'a') // i64\n";
        let (out, _) = replace_ints(code, "");
        let want = "let s = \"5i64 as i64 \\\" rat_mod(\"; let c = '\"'; f(RatSmall(-5i64), RatSmall(6i64), x.rat_as_int(), 'a') // i64\n";
        assert_eq!(out, want);
    }

    #[test]
    fn wraps_functions() {
        let runtime = "\nfn rat_find(s: &str, at: Option<i64>) -> (i64, String) {\n}\n";
        let (out, more) = replace_ints("rat_find(s, None)", runtime);
        assert_eq!(out, "big_rat_find(s, None)");
        assert!(more.contains("fn big_rat_find(p0: &str, p1: Option<RatInt>) -> (RatInt, String) {"), "{}", more);
        assert!(more.contains("rat_find(p0, (p1).map(|x| (x).small()))"), "{}", more);
    }

    #[test]
    fn modules_still_have_what_is_replaced() {
        module("json__ requests__", include_str!("../runtime/json.rs"));
        module("sqlite3__", include_str!("../runtime/sqlite3.rs"));
    }
}
