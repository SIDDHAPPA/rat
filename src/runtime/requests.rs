extern crate rat_http;

/// A value in a form, or after `?`: none for `None`, several for a list.
fn rat_requests_texts(v: &RatJsonValue) -> Vec<String> {
    match v {
        RatJsonValue::Null => Vec::new(),
        RatJsonValue::Bool(b) => vec![if *b { "True" } else { "False" }.to_string()],
        RatJsonValue::Int(n) => vec![n.to_string()],
        RatJsonValue::Float(x) => vec![x.rat_repr()],
        RatJsonValue::Str(s) => vec![s.clone()],
        RatJsonValue::List(items) => items.iter().flat_map(rat_requests_texts).collect(),
        RatJsonValue::Dict(pairs) => pairs.iter().map(|(k, _)| k.clone()).collect(),
    }
}

/// `{"a": 1, "b": [2, 3]}` or `[("a", 1), ("b", 2)]` as `a=1&b=2&b=3`.
fn rat_requests_form(v: &RatJsonValue) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut add = |key: &str, value: &RatJsonValue| {
        let key = rat_http::quote_plus(key);
        out.extend(rat_requests_texts(value).iter().map(|v| format!("{}={}", key, rat_http::quote_plus(v))));
    };
    match v {
        RatJsonValue::Dict(pairs) => pairs.iter().for_each(|(k, v)| add(k, v)),
        RatJsonValue::List(pairs) => {
            for pair in pairs {
                match pair {
                    RatJsonValue::List(pair) if pair.len() == 2 => {
                        add(&rat_requests_texts(&pair[0]).concat(), &pair[1]);
                    }
                    _ => rat_raise("ValueError", "cannot encode objects that are not 2-tuples".to_string()),
                }
            }
        }
        RatJsonValue::Null => {}
        other => return rat_requests_texts(other).concat(),
    }
    out.join("&")
}

/// What went wrong (or nothing), the status, its name, the address, the headers and the body.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn rat_requests_send(
    method: String,
    url: String,
    params: String,
    data: String,
    raw: Option<RatBytes>,
    files: Vec<(String, Option<String>, RatBytes, Option<String>)>,
    json: String,
    headers: RatDict<String, String>,
    cookies: RatDict<String, String>,
    login: String,
    waits: (f64, f64),
    follow: bool,
) -> (String, i64, String, String, Vec<(String, String)>, RatBytes) {
    let read = |text: String| rat_ok(rat_json_loads_or(text, |v| Ok(rat_requests_form(v))));
    let mut all: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut add = |name: &str, value: String| {
        if !all.iter().any(|h| h.0.eq_ignore_ascii_case(name)) {
            all.push((name.to_string(), value));
        }
    };
    let is_text = data.starts_with('"');
    if !files.is_empty() && (is_text || raw.is_some()) {
        rat_raise("ValueError", "Data must not be a string.".to_string());
    }
    let fields = if files.is_empty() { None } else { Some(rat_ok(rat_json_loads_or(data.clone(), |v| Ok(rat_requests_fields(v))))) };
    let data = read(data);
    let body = if let Some(fields) = fields {
        let (kind, body) = rat_requests_parts(&fields, &files);
        add("Content-Type", kind);
        Some(body)
    } else if let Some(raw) = raw {
        Some(raw.to_vec())
    } else if !data.is_empty() {
        if !is_text {
            add("Content-Type", "application/x-www-form-urlencoded".to_string());
        }
        Some(data.into_bytes())
    } else if json != "null" {
        add("Content-Type", "application/json".to_string());
        Some(json.into_bytes())
    } else {
        None
    };
    add("User-Agent", "rat-requests".to_string());
    add("Accept", "*/*".to_string());
    add("Accept-Encoding", "gzip".to_string());
    if cookies.iter().next().is_some() {
        add("Cookie", cookies.iter().map(|(k, v)| format!("{}={}", k, v)).collect::<Vec<_>>().join("; "));
    }
    if !login.is_empty() {
        all.retain(|h| !h.0.eq_ignore_ascii_case("authorization"));
        all.push(("Authorization".to_string(), rat_http::basic_auth(&login)));
    }
    let request = rat_http::Request {
        method,
        url,
        query: read(params),
        headers: all,
        body,
        connect_timeout: Some(waits.0).filter(|t| *t > 0.0),
        read_timeout: Some(waits.1).filter(|t| *t > 0.0),
        follow,
    };
    match rat_http::send(request) {
        Ok(a) => (String::new(), i64::from(a.status), a.reason, a.url, a.headers, rat_bytes(a.body)),
        Err((kind, message)) => (kind.to_string(), 0, message, String::new(), Vec::new(), RatBytes::default()),
    }
}

/// `{"a": 1, "b": [2, 3]}` as the fields of a form.
fn rat_requests_fields(v: &RatJsonValue) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut add = |key: &str, value: &RatJsonValue| {
        out.extend(rat_requests_texts(value).into_iter().map(|v| (key.to_string(), v)));
    };
    match v {
        RatJsonValue::Dict(pairs) => pairs.iter().for_each(|(k, v)| add(k, v)),
        RatJsonValue::List(pairs) => pairs.iter().for_each(|pair| match pair {
            RatJsonValue::List(pair) if pair.len() == 2 => add(&rat_requests_texts(&pair[0]).concat(), &pair[1]),
            _ => rat_raise("ValueError", "cannot encode objects that are not 2-tuples".to_string()),
        }),
        _ => {}
    }
    out
}

/// A form with files, and its type.
fn rat_requests_parts(
    fields: &[(String, String)],
    files: &[(String, Option<String>, RatBytes, Option<String>)],
) -> (String, Vec<u8>) {
    use std::hash::{BuildHasher, Hasher};
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let mark = format!("{:016x}{:016x}", random(), random());
    let plain = |text: &str| text.replace('\n', "%0A").replace('\r', "%0D").replace('"', "%22");
    let mut out = Vec::new();
    let mut add = |field: &str, name: Option<&str>, kind: Option<&str>, content: &[u8]| {
        let mut head = format!("--{}\r\nContent-Disposition: form-data; name=\"{}\"", mark, plain(field));
        if let Some(name) = name {
            head += &format!("; filename=\"{}\"", plain(name));
        }
        if let Some(kind) = kind {
            if kind.contains(['\r', '\n']) {
                rat_raise("ValueError", "a content type can't have several lines".to_string());
            }
            head += &format!("\r\nContent-Type: {}", kind);
        }
        out.extend(head.bytes());
        out.extend(b"\r\n\r\n");
        out.extend(content);
        out.extend(b"\r\n");
    };
    fields.iter().for_each(|(field, value)| add(field, None, None, value.as_bytes()));
    files.iter().for_each(|(field, name, content, kind)| add(field, name.as_deref(), kind.as_deref(), content));
    out.extend(format!("--{}--\r\n", mark).bytes());
    (format!("multipart/form-data; boundary={}", mark), out)
}

/// The name of an open file without its folder, or the name of the field if it has none.
fn rat_requests_name(field: String, file: RatFile) -> String {
    let name = std::path::Path::new(&file.path).file_name();
    name.filter(|_| file.std.is_none()).map_or(field, |n| n.to_string_lossy().into_owned())
}

/// The text in `raw`.
fn rat_requests_decode(raw: RatBytes, encoding: String) -> String {
    if raw.is_ascii() && !encoding.to_lowercase().starts_with("utf-16") {
        return String::from_utf8_lossy(&raw).into_owned();
    }
    let bytes = || raw.to_vec();
    let chars = || raw.iter().map(|b| *b as char);
    let as_utf8 = |bytes: Vec<u8>| {
        String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    };
    match encoding.to_lowercase().replace('_', "-").as_str() {
        "" | "utf-8" | "utf8" | "ascii" | "us-ascii" => as_utf8(bytes()),
        "utf-8-sig" => as_utf8(bytes()).trim_start_matches('\u{feff}').to_string(),
        "iso-8859-1" | "latin-1" | "latin1" | "iso8859-1" => chars().collect(),
        "windows-1252" | "cp1252" => {
            const HIGH: [char; 32] = [
                '€', '\u{fffd}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{fffd}', 'Ž', '\u{fffd}',
                '\u{fffd}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{fffd}', 'ž', 'Ÿ',
            ];
            chars().map(|c| if ('\u{80}'..='\u{9f}').contains(&c) { HIGH[c as usize - 0x80] } else { c }).collect()
        }
        name @ ("utf-16" | "utf-16le" | "utf-16-le" | "utf-16be" | "utf-16-be") => {
            let mut bytes = bytes();
            let mut is_big = name.ends_with("be");
            if name == "utf-16" && (bytes.starts_with(&[0xfe, 0xff]) || bytes.starts_with(&[0xff, 0xfe])) {
                is_big = bytes[0] == 0xfe;
                bytes.drain(..2);
            }
            let units = bytes.chunks(2).map(|p| match (p, is_big) {
                ([a, b], true) => u16::from_be_bytes([*a, *b]),
                ([a, b], false) => u16::from_le_bytes([*a, *b]),
                _ => 0xfffd,
            });
            char::decode_utf16(units).map(|c| c.unwrap_or('\u{fffd}')).collect()
        }
        _ => rat_raise("LookupError", format!("`requests` can't read text in the encoding {}", encoding)),
    }
}
