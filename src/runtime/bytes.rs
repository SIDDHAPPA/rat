/// A `bytes` value. Copies share the data, and `data += more` is as fast as with a list.
#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct RatBytes(std::sync::Arc<Vec<u8>>);

impl std::ops::Deref for RatBytes {
    type Target = [u8];
    #[inline(always)]
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl std::ops::AddAssign for RatBytes {
    fn add_assign(&mut self, other: RatBytes) {
        std::sync::Arc::make_mut(&mut self.0).extend_from_slice(&other);
    }
}

impl std::fmt::Debug for RatBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.rat_repr())
    }
}

impl RatShow for RatBytes {
    fn rat_repr(&self) -> String {
        let quote = if self.contains(&b'\'') && !self.contains(&b'"') { '"' } else { '\'' };
        let mut out = String::with_capacity(self.len() + 3);
        out.push('b');
        out.push(quote);
        for &b in self.iter() {
            match b {
                b'\\' => out.push_str("\\\\"),
                b'\n' => out.push_str("\\n"),
                b'\r' => out.push_str("\\r"),
                b'\t' => out.push_str("\\t"),
                b if b as char == quote => {
                    out.push('\\');
                    out.push(quote);
                }
                b' '..=b'~' => out.push(b as char),
                b => {
                    out.push_str("\\x");
                    rat_push_hex(&mut out, b);
                }
            }
        }
        out.push(quote);
        out
    }
}

fn rat_push_hex(out: &mut String, b: u8) {
    for digit in [b >> 4, b & 15] {
        out.push(b"0123456789abcdef"[digit as usize] as char);
    }
}

fn rat_bytes(data: Vec<u8>) -> RatBytes {
    RatBytes(std::sync::Arc::new(data))
}

fn rat_byte(n: i64) -> u8 {
    u8::try_from(n).unwrap_or_else(|_| rat_raise("ValueError", "byte must be in range(0, 256)".to_string()))
}

/// `bytes(5)`
fn rat_bytes_zeros(n: i64) -> RatBytes {
    if n < 0 {
        rat_raise("ValueError", "negative count".to_string());
    }
    rat_bytes(vec![0; n as usize])
}

/// `bytes([1, 2])`
fn rat_bytes_of(items: impl Iterator<Item = i64>) -> RatBytes {
    let byte = |n| u8::try_from(n).unwrap_or_else(|_| rat_raise("ValueError", "bytes must be in range(0, 256)".to_string()));
    rat_bytes(items.map(byte).collect())
}

struct RatBytesItems(RatBytes, usize);

impl Iterator for RatBytesItems {
    type Item = i64;
    #[inline]
    fn next(&mut self) -> Option<i64> {
        let b = *self.0.0.get(self.1)?;
        self.1 += 1;
        Some(b as i64)
    }
}

fn rat_bytes_items(b: &RatBytes) -> RatBytesItems {
    RatBytesItems(b.clone(), 0)
}

#[inline]
fn rat_bytes_at(b: &[u8], i: i64) -> i64 {
    match rat_norm_index(b.len(), i) {
        Some(i) => b[i] as i64,
        None => rat_raise("IndexError", "index out of range".to_string()),
    }
}

fn rat_bytes_slice(b: &RatBytes, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RatBytes {
    rat_bytes(rat_slice_list(&b.0, start, stop, step))
}

fn rat_bytes_add(a: &[u8], b: &[u8]) -> RatBytes {
    rat_bytes([a, b].concat())
}

fn rat_bytes_repeat(b: &[u8], n: i64) -> RatBytes {
    rat_bytes(b.repeat(n.max(0) as usize))
}

/// The first place of `part` in `data` from `from` on.
fn rat_bytes_seek(data: &[u8], part: &[u8], from: usize) -> Option<usize> {
    let Some(&first) = part.first() else { return (from <= data.len()).then_some(from) };
    let mut at = from;
    while at + part.len() <= data.len() {
        at += data[at..=data.len() - part.len()].iter().position(|b| *b == first)?;
        if data[at..].starts_with(part) {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn rat_bytes_has(data: &[u8], part: &[u8]) -> bool {
    rat_bytes_seek(data, part, 0).is_some()
}

/// The part of `data` that `find(x, start, end)` looks at, and where it starts.
fn rat_bytes_range(data: &[u8], start: Option<i64>, end: Option<i64>) -> Option<(usize, &[u8])> {
    let len = data.len() as i64;
    let place = |i: i64| if i < 0 { (i + len).max(0) } else { i };
    let (start, end) = (place(start.unwrap_or(0)), place(end.unwrap_or(len)).min(len));
    (start <= end).then(|| (start as usize, &data[start as usize..end as usize]))
}

fn rat_bytes_find(data: &[u8], part: &[u8], start: Option<i64>, end: Option<i64>) -> i64 {
    let found = rat_bytes_range(data, start, end).and_then(|(s, d)| Some(s + rat_bytes_seek(d, part, 0)?));
    found.map_or(-1, |i| i as i64)
}

fn rat_bytes_rfind(data: &[u8], part: &[u8], start: Option<i64>, end: Option<i64>) -> i64 {
    let last = |d: &[u8]| (0..(d.len() + 1).saturating_sub(part.len())).rev().find(|&i| d[i..].starts_with(part));
    let found = rat_bytes_range(data, start, end).and_then(|(s, d)| Some(s + last(d)?));
    found.map_or(-1, |i| i as i64)
}

fn rat_bytes_found(i: i64) -> i64 {
    if i < 0 {
        rat_raise("ValueError", "subsection not found".to_string());
    }
    i
}

fn rat_bytes_index(data: &[u8], part: &[u8], start: Option<i64>, end: Option<i64>) -> i64 {
    rat_bytes_found(rat_bytes_find(data, part, start, end))
}

fn rat_bytes_rindex(data: &[u8], part: &[u8], start: Option<i64>, end: Option<i64>) -> i64 {
    rat_bytes_found(rat_bytes_rfind(data, part, start, end))
}

fn rat_bytes_count(data: &[u8], part: &[u8], start: Option<i64>, end: Option<i64>) -> i64 {
    let Some((_, data)) = rat_bytes_range(data, start, end) else { return 0 };
    if part.is_empty() {
        return data.len() as i64 + 1;
    }
    let (mut at, mut count) = (0, 0);
    while let Some(i) = rat_bytes_seek(data, part, at) {
        at = i + part.len();
        count += 1;
    }
    count
}

fn rat_bytes_startswith(data: &[u8], parts: &[&[u8]], start: Option<i64>, end: Option<i64>) -> bool {
    rat_bytes_range(data, start, end).is_some_and(|(_, d)| parts.iter().any(|p| d.starts_with(p)))
}

fn rat_bytes_endswith(data: &[u8], parts: &[&[u8]], start: Option<i64>, end: Option<i64>) -> bool {
    rat_bytes_range(data, start, end).is_some_and(|(_, d)| parts.iter().any(|p| d.ends_with(p)))
}

/// What `split`, `strip` and `isspace` take for white space.
fn rat_byte_is_space(b: &u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn rat_bytes_sep(sep: &[u8]) {
    if sep.is_empty() {
        rat_raise("ValueError", "empty separator".to_string());
    }
}

fn rat_bytes_split(data: &[u8], sep: Option<&[u8]>, most: i64) -> Vec<RatBytes> {
    let most = usize::try_from(most).unwrap_or(usize::MAX);
    let (mut out, mut at) = (Vec::new(), 0);
    let Some(sep) = sep else {
        loop {
            at += data[at..].iter().take_while(|b| rat_byte_is_space(b)).count();
            if at == data.len() {
                return out;
            }
            let end = match out.len() < most {
                true => data[at..].iter().position(rat_byte_is_space).map_or(data.len(), |i| at + i),
                false => data.len(),
            };
            out.push(rat_bytes(data[at..end].to_vec()));
            at = end;
        }
    };
    rat_bytes_sep(sep);
    while out.len() < most {
        let Some(i) = rat_bytes_seek(data, sep, at) else { break };
        out.push(rat_bytes(data[at..i].to_vec()));
        at = i + sep.len();
    }
    out.push(rat_bytes(data[at..].to_vec()));
    out
}

fn rat_bytes_rsplit(data: &[u8], sep: Option<&[u8]>, most: i64) -> Vec<RatBytes> {
    if most < 0 {
        return rat_bytes_split(data, sep, most);
    }
    // The same from the other end.
    let back = |d: &[u8]| d.iter().rev().copied().collect::<Vec<u8>>();
    let parts = rat_bytes_split(&back(data), sep.map(back).as_deref(), most);
    parts.into_iter().rev().map(|p| rat_bytes(back(&p))).collect()
}

fn rat_bytes_splitlines(data: &[u8], keeps: bool) -> Vec<RatBytes> {
    let (mut out, mut at) = (Vec::new(), 0);
    while at < data.len() {
        let end = data[at..].iter().position(|b| matches!(b, b'\n' | b'\r')).map_or(data.len(), |i| at + i);
        let next = end + if data[end..].starts_with(b"\r\n") { 2 } else { (end < data.len()) as usize };
        out.push(rat_bytes(data[at..if keeps { next } else { end }].to_vec()));
        at = next;
    }
    out
}

fn rat_bytes_cut(data: &[u8], at: usize, len: usize) -> (RatBytes, RatBytes, RatBytes) {
    (rat_bytes(data[..at].to_vec()), rat_bytes(data[at..at + len].to_vec()), rat_bytes(data[at + len..].to_vec()))
}

fn rat_bytes_partition(data: &[u8], sep: &[u8]) -> (RatBytes, RatBytes, RatBytes) {
    rat_bytes_sep(sep);
    match rat_bytes_seek(data, sep, 0) {
        Some(i) => rat_bytes_cut(data, i, sep.len()),
        None => rat_bytes_cut(data, data.len(), 0),
    }
}

fn rat_bytes_rpartition(data: &[u8], sep: &[u8]) -> (RatBytes, RatBytes, RatBytes) {
    rat_bytes_sep(sep);
    match rat_bytes_rfind(data, sep, None, None) {
        -1 => rat_bytes_cut(data, 0, 0),
        i => rat_bytes_cut(data, i as usize, sep.len()),
    }
}

fn rat_bytes_join(sep: &[u8], parts: Vec<RatBytes>) -> RatBytes {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.len() + sep.len()).sum());
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(sep);
        }
        out.extend_from_slice(p);
    }
    rat_bytes(out)
}

fn rat_bytes_replace(data: &[u8], old: &[u8], new: &[u8], count: i64) -> RatBytes {
    let most = usize::try_from(count).unwrap_or(usize::MAX);
    let (mut out, mut at) = (Vec::with_capacity(data.len()), 0);
    for _ in 0..most {
        let Some(i) = rat_bytes_seek(data, old, if old.is_empty() && !out.is_empty() { at + 1 } else { at }) else { break };
        out.extend_from_slice(&data[at..i]);
        out.extend_from_slice(new);
        at = i + old.len();
        if old.is_empty() && new.is_empty() {
            break;
        }
    }
    out.extend_from_slice(&data[at..]);
    rat_bytes(out)
}

fn rat_bytes_trim(data: &[u8], set: Option<&[u8]>, left: bool, right: bool) -> RatBytes {
    let goes = |b: &u8| set.map_or_else(|| rat_byte_is_space(b), |s| s.contains(b));
    let start = if left { data.iter().take_while(|b| goes(b)).count() } else { 0 };
    let end = if right { data.len() - data[start..].iter().rev().take_while(|b| goes(b)).count() } else { data.len() };
    rat_bytes(data[start..end].to_vec())
}

fn rat_bytes_strip(data: &[u8], set: Option<&[u8]>) -> RatBytes {
    rat_bytes_trim(data, set, true, true)
}

fn rat_bytes_lstrip(data: &[u8], set: Option<&[u8]>) -> RatBytes {
    rat_bytes_trim(data, set, true, false)
}

fn rat_bytes_rstrip(data: &[u8], set: Option<&[u8]>) -> RatBytes {
    rat_bytes_trim(data, set, false, true)
}

fn rat_bytes_removeprefix(data: &[u8], part: &[u8]) -> RatBytes {
    rat_bytes(data.strip_prefix(part).unwrap_or(data).to_vec())
}

fn rat_bytes_removesuffix(data: &[u8], part: &[u8]) -> RatBytes {
    rat_bytes(data.strip_suffix(part).unwrap_or(data).to_vec())
}

fn rat_bytes_upper(data: &[u8]) -> RatBytes {
    rat_bytes(data.to_ascii_uppercase())
}

fn rat_bytes_lower(data: &[u8]) -> RatBytes {
    rat_bytes(data.to_ascii_lowercase())
}

/// Do all bytes pass, and is there at least one?
fn rat_bytes_all(data: &[u8], test: fn(&u8) -> bool) -> bool {
    !data.is_empty() && data.iter().all(test)
}

fn rat_bytes_isdigit(data: &[u8]) -> bool {
    rat_bytes_all(data, u8::is_ascii_digit)
}

fn rat_bytes_isalpha(data: &[u8]) -> bool {
    rat_bytes_all(data, u8::is_ascii_alphabetic)
}

fn rat_bytes_isalnum(data: &[u8]) -> bool {
    rat_bytes_all(data, u8::is_ascii_alphanumeric)
}

fn rat_bytes_isspace(data: &[u8]) -> bool {
    rat_bytes_all(data, rat_byte_is_space)
}

fn rat_bytes_isascii(data: &[u8]) -> bool {
    data.is_ascii()
}

fn rat_bytes_isupper(data: &[u8]) -> bool {
    data.iter().any(u8::is_ascii_uppercase) && !data.iter().any(u8::is_ascii_lowercase)
}

fn rat_bytes_islower(data: &[u8]) -> bool {
    data.iter().any(u8::is_ascii_lowercase) && !data.iter().any(u8::is_ascii_uppercase)
}

fn rat_bytes_pad(data: &[u8], left: i64, right: i64, fill: &[u8]) -> RatBytes {
    let [fill] = fill else {
        rat_raise("TypeError", "the fill character must be a byte string of length 1".to_string());
    };
    let pad = |n: i64| vec![*fill; n.max(0) as usize];
    rat_bytes([pad(left), data.to_vec(), pad(right)].concat())
}

fn rat_bytes_ljust(data: &[u8], width: i64, fill: &[u8]) -> RatBytes {
    rat_bytes_pad(data, 0, width - data.len() as i64, fill)
}

fn rat_bytes_rjust(data: &[u8], width: i64, fill: &[u8]) -> RatBytes {
    rat_bytes_pad(data, width - data.len() as i64, 0, fill)
}

fn rat_bytes_hex(data: &[u8], sep: Option<&str>, every: i64) -> String {
    let Some(sep) = sep else {
        let mut out = String::with_capacity(data.len() * 2);
        data.iter().for_each(|b| rat_push_hex(&mut out, *b));
        return out;
    };
    if sep.len() != 1 {
        rat_raise("ValueError", if sep.chars().count() == 1 { "sep must be ASCII." } else { "sep must be length 1." }.to_string());
    }
    let mut out = String::new();
    for (i, b) in data.iter().enumerate() {
        // Groups are counted from the right, or from the left if `every` is below 0.
        let n = if every < 0 { i } else { data.len() - i } as i64;
        if i > 0 && every != 0 && n % every == 0 {
            out.push_str(sep);
        }
        rat_push_hex(&mut out, *b);
    }
    out
}

fn rat_bytes_fromhex(text: &str) -> RatBytes {
    let (mut out, mut first) = (Vec::with_capacity(text.len() / 2), None);
    for (i, c) in text.chars().enumerate() {
        if first.is_none() && c.is_ascii_whitespace() {
            continue;
        }
        let Some(d) = c.to_digit(16) else {
            rat_raise("ValueError", format!("non-hexadecimal number found in fromhex() arg at position {}", i));
        };
        match first.take() {
            Some(high) => out.push((high << 4 | d) as u8),
            None => first = Some(d),
        }
    }
    if first.is_some() {
        rat_raise("ValueError", "fromhex() arg must contain an even number of hexadecimal digits".to_string());
    }
    rat_bytes(out)
}

fn rat_is_big(order: &str) -> bool {
    match order {
        "big" => true,
        "little" => false,
        _ => rat_raise("ValueError", "byteorder must be either 'little' or 'big'".to_string()),
    }
}

fn rat_int_from_bytes(data: &[u8], order: &str, signed: bool) -> i64 {
    let mut data = data.to_vec();
    if !rat_is_big(order) {
        data.reverse();
    }
    let is_negative = signed && data.first().is_some_and(|b| *b > 127);
    let start = if is_negative { -1i128 } else { 0 };
    let value = data.iter().try_fold(start, |n, b| {
        let n = n << 8 | *b as i128;
        (i64::MIN as i128..=i64::MAX as i128).contains(&n).then_some(n)
    });
    value.map(|n| n as i64).unwrap_or_else(|| rat_raise("OverflowError", "these bytes are a number that is too large for `int`".to_string()))
}

fn rat_int_to_bytes(n: i64, length: i64, order: &str, signed: bool) -> RatBytes {
    let is_big = rat_is_big(order);
    if length < 0 {
        rat_raise("ValueError", "length argument must be non-negative".to_string());
    }
    if n < 0 && !signed {
        rat_raise("OverflowError", "can't convert negative int to unsigned".to_string());
    }
    let bits = 64 - if n < 0 { n.leading_ones() } else { n.leading_zeros() } as i64 + signed as i64;
    if bits > length.saturating_mul(8) && (n != 0 || length < 0) {
        rat_raise("OverflowError", "int too big to convert".to_string());
    }
    let byte = |i: i64| if i < 8 { (n >> (8 * i)) as u8 } else if n < 0 { 255 } else { 0 };
    let mut out: Vec<u8> = (0..length).map(byte).collect();
    if is_big {
        out.reverse();
    }
    rat_bytes(out)
}

#[derive(Clone, Copy, PartialEq)]
enum RatCoding {
    Utf8,
    Utf8Sig,
    Ascii,
    Latin1,
    /// With the order of the bytes, or with a mark at the start that says it.
    Utf16(Option<bool>),
}

fn rat_coding(name: &str) -> RatCoding {
    match name.to_lowercase().replace(['_', ' '], "-").as_str() {
        "utf-8" | "utf8" | "u8" => RatCoding::Utf8,
        "utf-8-sig" => RatCoding::Utf8Sig,
        "ascii" | "us-ascii" | "646" => RatCoding::Ascii,
        "latin-1" | "latin1" | "iso-8859-1" | "iso8859-1" | "8859" | "l1" => RatCoding::Latin1,
        "utf-16" | "utf16" => RatCoding::Utf16(None),
        "utf-16-le" | "utf-16le" => RatCoding::Utf16(Some(false)),
        "utf-16-be" | "utf-16be" => RatCoding::Utf16(Some(true)),
        _ => rat_raise("LookupError", format!("unknown encoding: {}", name)),
    }
}

fn rat_wrong_errors(errors: &str) -> ! {
    rat_raise("LookupError", format!("unknown error handler name '{}'", errors))
}

fn rat_bytes_decode(data: &[u8], encoding: &str, errors: &str) -> String {
    let coding = rat_coding(encoding);
    let mut out = String::with_capacity(data.len());
    // Adds something for the bytes that don't fit.
    let wrong = |out: &mut String, at: usize, len: usize, coding: &str, why: &str| match errors {
        "strict" => {
            let what = match len {
                1 => format!("byte 0x{:02x} in position {}", data[at], at),
                _ => format!("bytes in position {}-{}", at, at + len - 1),
            };
            rat_raise("UnicodeDecodeError", format!("'{}' codec can't decode {}: {}", coding, what, why))
        }
        "ignore" => {}
        "replace" => out.push('\u{fffd}'),
        "backslashreplace" => data[at..at + len].iter().for_each(|b| out.push_str(&format!("\\x{:02x}", b))),
        _ => rat_wrong_errors(errors),
    };
    match coding {
        RatCoding::Utf8 | RatCoding::Utf8Sig => {
            let mut at = if coding == RatCoding::Utf8Sig && data.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
            loop {
                match std::str::from_utf8(&data[at..]) {
                    Ok(text) => {
                        out.push_str(text);
                        return out;
                    }
                    Err(e) => {
                        let good = at + e.valid_up_to();
                        out.push_str(&String::from_utf8_lossy(&data[at..good]));
                        let len = e.error_len().unwrap_or(data.len() - good);
                        let why = match (e.error_len(), data[good]) {
                            (None, _) => "unexpected end of data",
                            (_, 0xc2..=0xf4) => "invalid continuation byte",
                            _ => "invalid start byte",
                        };
                        wrong(&mut out, good, len, "utf-8", why);
                        at = good + len;
                    }
                }
            }
        }
        RatCoding::Ascii => {
            for (i, b) in data.iter().enumerate() {
                match b.is_ascii() {
                    true => out.push(*b as char),
                    false => wrong(&mut out, i, 1, "ascii", "ordinal not in range(128)"),
                }
            }
        }
        RatCoding::Latin1 => out.extend(data.iter().map(|b| *b as char)),
        RatCoding::Utf16(order) => {
            let (is_big, skip) = match (order, data) {
                (Some(is_big), _) => (is_big, 0),
                (None, [0xfe, 0xff, ..]) => (true, 2),
                (None, [0xff, 0xfe, ..]) => (false, 2),
                _ => (false, 0),
            };
            let name = match order {
                None if skip == 0 => "utf-16-le",
                None => "utf-16",
                Some(true) => "utf-16-be",
                Some(false) => "utf-16-le",
            };
            let units = data[skip..].chunks_exact(2).map(|p| if is_big { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) });
            let mut at = skip;
            for c in char::decode_utf16(units) {
                match c {
                    Ok(c) => {
                        out.push(c);
                        at += 2 * c.len_utf16();
                    }
                    Err(_) => {
                        wrong(&mut out, at, 2, name, "illegal UTF-16 surrogate");
                        at += 2;
                    }
                }
            }
            if data.len() % 2 == 1 {
                wrong(&mut out, data.len() - 1, 1, name, "truncated data");
            }
        }
    }
    out
}

/// `text.encode(encoding, errors)`
fn rat_text_encode(text: &str, encoding: &str, errors: &str) -> RatBytes {
    let coding = rat_coding(encoding);
    rat_bytes(match coding {
        RatCoding::Utf8 => text.as_bytes().to_vec(),
        RatCoding::Utf8Sig => [b"\xef\xbb\xbf", text.as_bytes()].concat(),
        RatCoding::Utf16(order) => {
            let mark = if order.is_none() { "\u{feff}" } else { "" };
            let units = mark.encode_utf16().chain(text.encode_utf16());
            units.flat_map(|u| if order == Some(true) { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
        }
        RatCoding::Ascii | RatCoding::Latin1 => {
            let (most, name) = if coding == RatCoding::Ascii { (128, "ascii") } else { (256, "latin-1") };
            let chars: Vec<char> = text.chars().collect();
            let mut out = Vec::with_capacity(chars.len());
            for (i, c) in chars.iter().enumerate() {
                let code = *c as u32;
                match errors {
                    _ if code < most => out.push(code as u8),
                    "strict" => {
                        let count = chars[i..].iter().take_while(|c| **c as u32 >= most).count();
                        let shown = match code {
                            _ if count > 1 => format!("characters in position {}-{}", i, i + count - 1),
                            ..=0xff => format!("character '\\x{:02x}' in position {}", code, i),
                            ..=0xffff => format!("character '\\u{:04x}' in position {}", code, i),
                            _ => format!("character '\\U{:08x}' in position {}", code, i),
                        };
                        rat_raise("UnicodeEncodeError", format!("'{}' codec can't encode {}: ordinal not in range({})", name, shown, most));
                    }
                    "ignore" => {}
                    "replace" => out.push(b'?'),
                    "xmlcharrefreplace" => out.extend(format!("&#{};", code).bytes()),
                    "backslashreplace" => out.extend(match code {
                        ..=0xff => format!("\\x{:02x}", code),
                        ..=0xffff => format!("\\u{:04x}", code),
                        _ => format!("\\U{:08x}", code),
                    }.bytes()),
                    _ => rat_wrong_errors(errors),
                }
            }
            out
        }
    })
}

fn rat_open_binary(path: &str, mode: &str) -> RatFile {
    rat_ok(rat_open_as(path, mode, true))
}

/// Does something with the open binary file `f`.
fn rat_bin_with<T>(f: &RatFile, run: impl FnOnce(&mut RatOpenFile) -> std::io::Result<T>) -> T {
    let mut guard = rat_lock(&f.inner);
    let Some(file) = guard.as_mut() else {
        rat_raise("ValueError", "I/O operation on closed file.".to_string());
    };
    let result = run(file);
    drop(guard);
    result.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)))
}

/// `f.read(size)`
fn rat_bin_read(f: &RatFile, size: Option<i64>) -> RatBytes {
    use std::io::Read;
    let size = size.and_then(|n| u64::try_from(n).ok()).unwrap_or(u64::MAX);
    let mut out = Vec::new();
    if f.std.is_some() {
        rat_flush();
        let read = std::io::stdin().take(size).read_to_end(&mut out);
        read.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)));
        return rat_bytes(out);
    }
    rat_bin_with(f, |file| {
        file.flush()?;
        loop {
            let ahead = &file.ahead[file.used..];
            let missing = size - out.len() as u64;
            let count = ahead.len().min(usize::try_from(missing).unwrap_or(usize::MAX));
            out.extend_from_slice(&ahead[..count]);
            file.used += count;
            let missing = missing - count as u64;
            if missing >= RAT_AHEAD as u64 {
                (&mut file.file).take(missing).read_to_end(&mut out)?;
                return Ok(());
            }
            if missing == 0 {
                return Ok(());
            }
            file.used = 0;
            file.ahead.resize(RAT_AHEAD, 0);
            let read = file.file.read(&mut file.ahead);
            file.ahead.truncate(*read.as_ref().unwrap_or(&0));
            if read? == 0 {
                return Ok(());
            }
        }
    });
    rat_bytes(out)
}

fn rat_bin_readline(f: &RatFile) -> RatBytes {
    if f.std.is_some() {
        rat_flush();
        let mut line = Vec::new();
        let read = std::io::BufRead::read_until(&mut std::io::stdin().lock(), b'\n', &mut line);
        read.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)));
        return rat_bytes(line);
    }
    rat_bytes(rat_bin_with(f, |file| file.read_line_bytes()))
}

fn rat_bin_lines(f: &RatFile) -> impl Iterator<Item = RatBytes> {
    let f = f.clone();
    std::iter::from_fn(move || Some(rat_bin_readline(&f)).filter(|line| !line.is_empty()))
}

fn rat_bin_readlines(f: &RatFile) -> Vec<RatBytes> {
    rat_bin_lines(f).collect()
}

fn rat_bin_write(f: &RatFile, data: &[u8]) -> i64 {
    use std::io::Write;
    if let Some(which) = f.std {
        rat_flush();
        let done = match which {
            1 => std::io::stdout().write_all(data).and_then(|_| std::io::stdout().flush()),
            _ => std::io::stderr().write_all(data),
        };
        done.unwrap_or_else(|e| std::panic::resume_unwind(rat_io_err(e, &f.path)));
    } else {
        rat_bin_with(f, |file| {
            if file.used < file.ahead.len() {
                file.to_place()?;
            }
            file.write_bytes(data)
        });
    }
    data.len() as i64
}

fn rat_bin_tell(f: &RatFile) -> i64 {
    use std::io::Seek;
    rat_bin_with(f, |file| {
        file.to_place()?;
        file.file.stream_position()
    }) as i64
}

fn rat_bin_seek(f: &RatFile, to: i64, from: i64) -> i64 {
    use std::io::{Seek, SeekFrom};
    let to = match from {
        0 if to < 0 => rat_raise("ValueError", format!("negative seek value {}", to)),
        0 => SeekFrom::Start(to as u64),
        1 => SeekFrom::Current(to),
        2 => SeekFrom::End(to),
        _ => rat_raise("ValueError", format!("invalid whence ({}, should be 0, 1 or 2)", from)),
    };
    rat_bin_with(f, |file| {
        file.to_place()?;
        file.file.seek(to)
    }) as i64
}

impl RatOpenFile {
    /// Moves the file to where the program is, which `readline` may have read past.
    fn to_place(&mut self) -> std::io::Result<()> {
        use std::io::Seek;
        self.flush()?;
        let unread = self.ahead.len() - self.used;
        (self.ahead, self.used) = (Vec::new(), 0);
        if unread > 0 {
            self.file.seek(std::io::SeekFrom::Current(-(unread as i64)))?;
        }
        Ok(())
    }
}
