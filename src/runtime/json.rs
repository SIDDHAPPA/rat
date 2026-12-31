
// ---- JSON, for `import json` ----

struct RatJsonWriter {
    out: String,
    indent: Option<String>,
    level: usize,
    sort: bool,
    ascii: bool,
    comma: String,
    colon: String,
}

impl RatJsonWriter {
    fn text(&mut self, s: &str) {
        self.out.push('"');
        for c in s.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                '\x08' => self.out.push_str("\\b"),
                '\x0c' => self.out.push_str("\\f"),
                c if (c as u32) < 32 || self.ascii && (c as u32) > 126 => {
                    let mut units = [0u16; 2];
                    for u in c.encode_utf16(&mut units) {
                        self.out.push_str(&format!("\\u{:04x}", u));
                    }
                }
                c => self.out.push(c),
            }
        }
        self.out.push('"');
    }

    fn line(&mut self) {
        if let Some(indent) = &self.indent {
            self.out.push('\n');
            (0..self.level).for_each(|_| self.out.push_str(indent));
        }
    }

    fn items<T>(&mut self, open: char, close: char, items: impl Iterator<Item = T>, write: impl Fn(&mut Self, T)) {
        self.out.push(open);
        self.level += 1;
        let mut is_empty = true;
        for item in items {
            if !is_empty {
                let comma = std::mem::take(&mut self.comma);
                self.out.push_str(&comma);
                self.comma = comma;
            }
            is_empty = false;
            self.line();
            write(self, item);
        }
        self.level -= 1;
        if !is_empty {
            self.line();
        }
        self.out.push(close);
    }
}

trait RatJson {
    fn write_json(&self, w: &mut RatJsonWriter);
    /// The text of a key.
    fn json_key(&self) -> String {
        String::new()
    }
}

impl RatJson for i64 {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.out.push_str(&self.to_string());
    }
    fn json_key(&self) -> String {
        self.to_string()
    }
}

impl RatJson for f64 {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.out.push_str(&self.json_key());
    }
    fn json_key(&self) -> String {
        match self {
            x if x.is_nan() => "NaN".to_string(),
            x if x.is_infinite() => if *x > 0.0 { "Infinity" } else { "-Infinity" }.to_string(),
            x => x.rat_repr(),
        }
    }
}

impl RatJson for bool {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.out.push_str(if *self { "true" } else { "false" });
    }
    fn json_key(&self) -> String {
        self.to_string()
    }
}

impl RatJson for () {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.out.push_str("null");
    }
}

impl RatJson for String {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.text(self);
    }
    fn json_key(&self) -> String {
        self.clone()
    }
}

impl<T: RatJson> RatJson for Box<T> {
    fn write_json(&self, w: &mut RatJsonWriter) {
        (**self).write_json(w);
    }
}

impl<T: RatJson> RatJson for Option<T> {
    fn write_json(&self, w: &mut RatJsonWriter) {
        match self {
            Some(x) => x.write_json(w),
            None => ().write_json(w),
        }
    }
}

impl<T: RatJson> RatJson for Vec<T> {
    fn write_json(&self, w: &mut RatJsonWriter) {
        w.items('[', ']', self.iter(), |w, x| x.write_json(w));
    }
}

impl<T: RatJson> RatJson for RatTuple<T> {
    fn write_json(&self, w: &mut RatJsonWriter) {
        self.tuple_items.write_json(w);
    }
}

impl<K: RatJson + PartialOrd + std::hash::Hash + Eq, V: RatJson> RatJson for RatDict<K, V> {
    fn write_json(&self, w: &mut RatJsonWriter) {
        let mut entries: Vec<(&K, &V)> = self.iter().collect();
        if w.sort {
            entries.sort_by(|a, b| a.0.partial_cmp(b.0).unwrap_or(std::cmp::Ordering::Equal));
        }
        w.items('{', '}', entries.into_iter(), |w, (k, v)| {
            w.text(&k.json_key());
            let colon = std::mem::take(&mut w.colon);
            w.out.push_str(&colon);
            w.colon = colon;
            v.write_json(w);
        });
    }
}

macro_rules! rat_json_tuple {
    ($($t:ident $i:tt),+) => {
        impl<$($t: RatJson),+> RatJson for ($($t,)+) {
            fn write_json(&self, w: &mut RatJsonWriter) {
                let parts: Vec<&dyn RatJson> = vec![$(&self.$i),+];
                w.items('[', ']', parts.into_iter(), |w, x| x.write_json(w));
            }
        }
    };
}

rat_json_tuple!(A 0);
rat_json_tuple!(A 0, B 1);
rat_json_tuple!(A 0, B 1, C 2);
rat_json_tuple!(A 0, B 1, C 2, D 3);
rat_json_tuple!(A 0, B 1, C 2, D 3, E 4);
rat_json_tuple!(A 0, B 1, C 2, D 3, E 4, F 5);
rat_json_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
rat_json_tuple!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

fn rat_json_dumps(
    x: &impl RatJson,
    indent: Option<String>,
    sort: bool,
    ascii: bool,
    comma: Option<String>,
    colon: Option<String>,
) -> String {
    let usual = if indent.is_some() { "," } else { ", " };
    let comma = comma.unwrap_or(usual.to_string());
    let colon = colon.unwrap_or(": ".to_string());
    let mut w = RatJsonWriter { out: String::new(), indent, level: 0, sort, ascii, comma, colon };
    x.write_json(&mut w);
    w.out
}

enum RatJsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<RatJsonValue>),
    Dict(Vec<(String, RatJsonValue)>),
}

struct RatJsonParser<'a> {
    text: &'a str,
    pos: usize,
}

type RatJsonResult<T> = Result<T, RatPayload>;

impl RatJsonParser<'_> {
    fn fail<T>(&self, why: &str, at: usize) -> RatJsonResult<T> {
        let before = &self.text[..at];
        let line = before.matches('\n').count() + 1;
        let column = before[before.rfind('\n').map_or(0, |i| i + 1)..].chars().count() + 1;
        let msg = format!("{}: line {} column {} (char {})", why, line, column, before.chars().count());
        Err(rat_payload("json__JSONDecodeError", msg))
    }

    fn peek(&self) -> u8 {
        self.text.as_bytes().get(self.pos).copied().unwrap_or(0)
    }

    fn space(&mut self) {
        while matches!(self.peek(), b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn word(&mut self, word: &str) -> bool {
        let found = self.text.as_bytes()[self.pos..].starts_with(word.as_bytes());
        self.pos += if found { word.len() } else { 0 };
        found
    }

    fn value(&mut self, depth: usize) -> RatJsonResult<RatJsonValue> {
        if depth > 900 {
            return Err(rat_payload("RecursionError", "maximum recursion depth exceeded while decoding a JSON document".to_string()));
        }
        Ok(match self.peek() {
            b'"' => RatJsonValue::Str(self.string()?),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.space();
                if self.word("]") {
                    return Ok(RatJsonValue::List(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    self.space();
                    if self.word("]") {
                        return Ok(RatJsonValue::List(items));
                    }
                    let comma = self.pos;
                    if !self.word(",") {
                        return self.fail("Expecting ',' delimiter", self.pos);
                    }
                    self.space();
                    if self.peek() == b']' {
                        return self.fail("Illegal trailing comma before end of array", comma);
                    }
                }
            }
            b'{' => {
                self.pos += 1;
                let mut entries = Vec::new();
                self.space();
                if self.word("}") {
                    return Ok(RatJsonValue::Dict(entries));
                }
                loop {
                    if self.peek() != b'"' {
                        return self.fail("Expecting property name enclosed in double quotes", self.pos);
                    }
                    let key = self.string()?;
                    self.space();
                    if !self.word(":") {
                        return self.fail("Expecting ':' delimiter", self.pos);
                    }
                    self.space();
                    entries.push((key, self.value(depth + 1)?));
                    self.space();
                    if self.word("}") {
                        return Ok(RatJsonValue::Dict(entries));
                    }
                    let comma = self.pos;
                    if !self.word(",") {
                        return self.fail("Expecting ',' delimiter", self.pos);
                    }
                    self.space();
                    if self.peek() == b'}' {
                        return self.fail("Illegal trailing comma before end of object", comma);
                    }
                }
            }
            b'n' if self.word("null") => RatJsonValue::Null,
            b't' if self.word("true") => RatJsonValue::Bool(true),
            b'f' if self.word("false") => RatJsonValue::Bool(false),
            b'N' if self.word("NaN") => RatJsonValue::Float(f64::NAN),
            b'I' if self.word("Infinity") => RatJsonValue::Float(f64::INFINITY),
            b'-' if self.word("-Infinity") => RatJsonValue::Float(f64::NEG_INFINITY),
            _ => return self.number(),
        })
    }

    fn digits(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_ascii_digit() {
            self.pos += 1;
        }
        self.pos > start
    }

    fn number(&mut self) -> RatJsonResult<RatJsonValue> {
        let start = self.pos;
        self.word("-");
        if !self.word("0") && !self.digits() {
            self.pos = start;
            return self.fail("Expecting value", start);
        }
        let mut end = self.pos;
        if self.word(".") && self.digits() {
            end = self.pos;
        }
        self.pos = end;
        if self.word("e") || self.word("E") {
            let _ = self.word("+") || self.word("-");
            if self.digits() {
                end = self.pos;
            }
        }
        self.pos = end;
        let text = &self.text[start..end];
        if text.contains(['.', 'e', 'E']) {
            return Ok(RatJsonValue::Float(text.parse().unwrap_or(f64::NAN)));
        }
        let too_large = |_| rat_payload("OverflowError", format!("the JSON number {} doesn't fit in 64 bits", text));
        text.parse().map(RatJsonValue::Int).map_err(too_large)
    }

    fn string(&mut self) -> RatJsonResult<String> {
        let start = self.pos;
        self.pos += 1;
        let mut out = String::new();
        loop {
            let from = self.pos;
            while !matches!(self.peek(), b'"' | b'\\' | 0..=31) {
                self.pos += 1;
            }
            out.push_str(&self.text[from..self.pos]);
            match self.peek() {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    let at = self.pos;
                    self.pos += 2;
                    match self.text.as_bytes().get(at + 1) {
                        None => return self.fail("Unterminated string starting at", start),
                        Some(b'n') => out.push('\n'),
                        Some(b't') => out.push('\t'),
                        Some(b'r') => out.push('\r'),
                        Some(b'b') => out.push('\x08'),
                        Some(b'f') => out.push('\x0c'),
                        Some(c @ (b'"' | b'\\' | b'/')) => out.push(*c as char),
                        Some(b'u') => {
                            let mut code = self.hex(at)?;
                            if (0xd800..0xdc00).contains(&code) && self.word("\\u") {
                                let low = self.hex(self.pos - 2)?;
                                if (0xdc00..0xe000).contains(&low) {
                                    code = 0x10000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                                }
                            }
                            // Half of a pair isn't a character.
                            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                        }
                        Some(_) => return self.fail("Invalid \\escape", at),
                    }
                }
                _ if self.pos >= self.text.len() => return self.fail("Unterminated string starting at", start),
                _ => return self.fail("Invalid control character at", self.pos),
            }
        }
    }

    fn hex(&mut self, at: usize) -> RatJsonResult<u32> {
        let digits = self.text.get(self.pos..self.pos + 4).filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(code) = digits.and_then(|d| u32::from_str_radix(d, 16).ok()) else {
            return self.fail("Invalid \\uXXXX escape", at + 1);
        };
        self.pos += 4;
        Ok(code)
    }
}

/// Reads `text`, and makes a value of the declared type of it with `read`.
fn rat_json_loads_or<T>(text: String, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> RatJsonResult<T> {
    let mut p = RatJsonParser { text: &text, pos: 0 };
    p.space();
    let value = p.value(0)?;
    p.space();
    if p.pos < text.len() {
        return p.fail("Extra data", p.pos);
    }
    read(&value).map_err(RatJsonWrong::payload)
}

fn rat_json_loads<T>(text: String, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> T {
    rat_ok(rat_json_loads_or(text, read))
}

/// A value that isn't of the declared type. It is only put into words if nothing else fits.
struct RatJsonWrong<'a> {
    wanted: &'static str,
    value: &'a RatJsonValue,
}

type RatJsonRead<'a, T> = Result<T, RatJsonWrong<'a>>;

impl RatJsonWrong<'_> {
    fn payload(self) -> RatPayload {
        let got = match self.value {
            RatJsonValue::Null => "null".to_string(),
            RatJsonValue::Bool(b) => b.to_string(),
            RatJsonValue::Int(n) => n.to_string(),
            RatJsonValue::Float(x) => x.rat_repr(),
            RatJsonValue::Str(s) => rat_repr_str(s),
            RatJsonValue::List(_) => "a list".to_string(),
            RatJsonValue::Dict(_) => "a dict".to_string(),
        };
        rat_payload("TypeError", format!("the JSON has {} where `{}` is declared", got, self.wanted))
    }
}

fn rat_json_wrong<'a, T>(wanted: &'static str, value: &'a RatJsonValue) -> RatJsonRead<'a, T> {
    Err(RatJsonWrong { wanted, value })
}

/// Tries to read one of the types that the value can have.
fn rat_json_try<T>(v: &RatJsonValue, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> Option<T> {
    read(v).ok()
}

fn rat_json_none(v: &RatJsonValue) -> RatJsonRead<'_, ()> {
    if let RatJsonValue::Null = v { Ok(()) } else { rat_json_wrong("None", v) }
}

fn rat_json_bool(v: &RatJsonValue) -> RatJsonRead<'_, bool> {
    if let RatJsonValue::Bool(b) = v { Ok(*b) } else { rat_json_wrong("bool", v) }
}

fn rat_json_int(v: &RatJsonValue) -> RatJsonRead<'_, i64> {
    if let RatJsonValue::Int(n) = v { Ok(*n) } else { rat_json_wrong("int", v) }
}

fn rat_json_float(v: &RatJsonValue) -> RatJsonRead<'_, f64> {
    match v {
        RatJsonValue::Float(x) => Ok(*x),
        RatJsonValue::Int(n) => Ok(*n as f64),
        _ => rat_json_wrong("float", v),
    }
}

fn rat_json_str(v: &RatJsonValue) -> RatJsonRead<'_, String> {
    if let RatJsonValue::Str(s) = v { Ok(s.clone()) } else { rat_json_wrong("str", v) }
}

fn rat_json_option<T>(v: &RatJsonValue, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> RatJsonRead<'_, Option<T>> {
    if let RatJsonValue::Null = v { Ok(None) } else { read(v).map(Some) }
}

fn rat_json_list<T>(v: &RatJsonValue, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> RatJsonRead<'_, Vec<T>> {
    if let RatJsonValue::List(items) = v { items.iter().map(read).collect() } else { rat_json_wrong("list", v) }
}

fn rat_json_dict<T>(v: &RatJsonValue, read: impl Fn(&RatJsonValue) -> RatJsonRead<'_, T>) -> RatJsonRead<'_, RatDict<String, T>> {
    let RatJsonValue::Dict(entries) = v else { return rat_json_wrong("dict", v) };
    let mut out = RatDict::default();
    for (k, v) in entries {
        out.insert(k.clone(), read(v)?);
    }
    Ok(out)
}
