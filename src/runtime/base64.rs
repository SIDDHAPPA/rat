// ---- `import base64` ----

const RAT_BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn rat_base64_write(data: RatBytes) -> RatBytes {
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let at = |i: usize| *part.get(i).unwrap_or(&0) as usize;
        let n = at(0) << 16 | at(1) << 8 | at(2);
        let mut four = [18, 12, 6, 0].map(|by| RAT_BASE64[n >> by & 63]);
        four[part.len() + 1..].fill(b'=');
        out.extend(four);
    }
    rat_bytes(out)
}

/// Leaves out characters that don't belong there, unless it is `strict`.
fn rat_base64_read(data: RatBytes, strict: bool) -> RatBytes {
    let mut values = [64u8; 256];
    for (i, c) in RAT_BASE64.iter().enumerate() {
        values[*c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(data.len() / 4 * 3);
    let (mut n, mut count, mut pads) = (0u32, 0, 0);
    let wrong = |why: &str| rat_raise("ValueError", why.to_string());
    let alone = |len: usize| {
        let chars = len / 3 * 4 + 1;
        wrong(&format!("Invalid base64-encoded string: number of data characters ({}) cannot be 1 more than a multiple of 4", chars));
    };
    for (i, c) in data.iter().enumerate() {
        if *c == b'=' {
            pads += 1;
            if strict && count == 1 {
                alone(out.len());
            }
            if strict && (count == 0 || pads > 4 - count) {
                wrong(if i == 0 { "Leading padding not allowed" } else { "Excess padding not allowed" });
            }
            continue;
        }
        let value = values[*c as usize];
        if value == 64 {
            if strict {
                wrong("Only base64 data is allowed");
            }
            continue;
        }
        if strict && pads > 0 {
            wrong(if count + pads == 4 { "Excess data after padding" } else { "Discontinuous padding not allowed" });
        }
        pads = 0;
        n = n << 6 | value as u32;
        count += 1;
        match count {
            1 => {}
            2 => out.push((n >> 4) as u8),
            3 => out.push((n >> 2) as u8),
            _ => {
                out.push(n as u8);
                count = 0;
            }
        }
    }
    if count >= 2 && pads + count >= 4 {
        count = 0;
    }
    if count == 1 {
        alone(out.len());
    }
    if count > 0 {
        wrong("Incorrect padding");
    }
    rat_bytes(out)
}
