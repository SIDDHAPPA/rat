
// ---- A small web server, for `import web` ----

const RAT_WEB_MAX_HEAD: u64 = 64 << 10;
const RAT_WEB_MAX_BODY: usize = 32 << 20;
const RAT_WEB_MAX_CONNECTIONS: usize = 256;

struct RatWebRequest {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    answer: std::sync::mpsc::Sender<RatWebAnswer>,
}

struct RatWebAnswer {
    status: i64,
    headers: String,
    body: Vec<u8>,
}

struct RatWebServer {
    requests: std::sync::Mutex<std::sync::mpsc::Receiver<RatWebRequest>>,
    current: std::sync::Mutex<Option<std::sync::mpsc::Sender<RatWebAnswer>>>,
}

static RAT_WEB_SERVERS: std::sync::Mutex<std::collections::BTreeMap<i64, std::sync::Arc<RatWebServer>>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
static RAT_WEB_CONNECTIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct RatWebConnection;

impl RatWebConnection {
    /// `None` if there are too many.
    fn new() -> Option<Self> {
        let before = RAT_WEB_CONNECTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let connection = Self;
        (before < RAT_WEB_MAX_CONNECTIONS).then_some(connection)
    }
}

impl Drop for RatWebConnection {
    fn drop(&mut self) {
        RAT_WEB_CONNECTIONS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

fn rat_web_server(port: i64) -> std::sync::Arc<RatWebServer> {
    std::sync::Arc::clone(&rat_lock(&RAT_WEB_SERVERS)[&port])
}

/// Starts to listen, and gives the port, which the system chooses for port 0.
fn rat_web_listen(host: String, port: i64) -> i64 {
    let Ok(number) = u16::try_from(port) else {
        rat_raise("OverflowError", "port must be 0-65535.".to_string());
    };
    let listener = match std::net::TcpListener::bind((host.as_str(), number)) {
        Ok(listener) => listener,
        Err(e) => std::panic::resume_unwind(rat_io_err(e, &format!("{}:{}", host, port))),
    };
    let port = listener.local_addr().map_or(port, |a| i64::from(a.port()));
    let (sender, requests) = std::sync::mpsc::channel();
    let server = RatWebServer { requests: std::sync::Mutex::new(requests), current: Default::default() };
    rat_lock(&RAT_WEB_SERVERS).insert(port, std::sync::Arc::new(server));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // Such as too many open files, which needs time to get better.
                std::thread::sleep(std::time::Duration::from_millis(20));
                continue;
            };
            // Browsers open connections before they need them, so each one waits by itself.
            let Some(connection) = RatWebConnection::new() else { continue };
            let sender = sender.clone();
            let _ = std::thread::Builder::new().spawn(move || {
                let _connection = connection;
                rat_web_connection(stream, sender);
            });
        }
    });
    port
}

type RatWebParts = (String, String, RatDict<String, String>, RatDict<String, String>, RatBytes);

/// Waits for the next request.
fn rat_web_next(port: i64) -> RatWebParts {
    rat_flush();
    let server = rat_web_server(port);
    let request = rat_lock(&server.requests).recv();
    let Ok(r) = request else {
        rat_raise("OSError", "the web server has stopped".to_string());
    };
    *rat_lock(&server.current) = Some(r.answer);
    (r.method, r.path, r.query.into_iter().collect(), r.headers.into_iter().collect(), rat_bytes(r.body))
}

/// Answers the request that `rat_web_next` gave.
fn rat_web_reply(port: i64, status: i64, kind: String, more: RatDict<String, String>, body: RatBytes, file: String) {
    if !(200..=599).contains(&status) {
        rat_raise("ValueError", format!("a status must be from 200 to 599, not {}", status));
    }
    let mut headers = String::new();
    for (name, value) in std::iter::once(("Content-Type".to_string(), kind)).chain(more) {
        let is_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        if !is_name || value.chars().any(|c| c.is_control() && c != '\t') {
            rat_raise("ValueError", format!("the header {} can't be sent", rat_repr_text(&name)));
        }
        if ["content-length", "connection", "transfer-encoding"].contains(&&*name.to_lowercase()) {
            rat_raise("ValueError", format!("the server sets the header {} itself", rat_repr_text(&name)));
        }
        headers.push_str(&format!("{}: {}\r\n", name, value));
    }
    let body = match file.as_str() {
        "" => body.to_vec(),
        path => rat_ok(std::fs::read(path).map_err(|e| rat_io_err(e, path))),
    };
    if let Some(answer) = rat_lock(&rat_web_server(port).current).take() {
        // The browser may have gone away, which is fine.
        let _ = answer.send(RatWebAnswer { status, headers, body });
    }
}

/// Shows an error of the handler, which doesn't stop the server.
fn rat_web_print_error(request: String, e: RatException) {
    eprintln!("Error while answering {}", request.escape_debug());
    rat_print_error(&e);
}

fn rat_repr_text(text: &str) -> String {
    text.to_string().rat_repr()
}

/// Handles the requests of one connection, one after the other.
fn rat_web_connection(mut stream: std::net::TcpStream, sender: std::sync::mpsc::Sender<RatWebRequest>) {
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_secs(60)));
    let Ok(copy) = stream.try_clone() else { return };
    let mut reader = std::io::BufReader::new(copy);
    let (answer, answers) = std::sync::mpsc::channel();
    loop {
        let (request, keep) = match rat_web_read(&mut reader, &mut stream, &answer) {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err((status, message)) => {
                let headers = "Content-Type: text/plain; charset=utf-8\r\n".to_string();
                let refused = RatWebAnswer { status, headers, body: message.as_bytes().to_vec() };
                let _ = rat_web_write(&mut stream, refused, false, false);
                rat_web_drain(&mut reader, &stream);
                return;
            }
        };
        let is_head = request.method == "HEAD";
        if sender.send(request).is_err() {
            return;
        }
        let Ok(answer) = answers.recv() else { return };
        if rat_web_write(&mut stream, answer, is_head, keep).is_err() || !keep {
            return;
        }
    }
}

/// Reads the rest of a refused request, because closing at once could lose the answer.
fn rat_web_drain(reader: &mut impl std::io::Read, stream: &std::net::TcpStream) {
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
    let mut part = [0u8; 8192];
    for _ in 0..8192 {
        if !matches!(reader.read(&mut part), Ok(n) if n > 0) {
            return;
        }
    }
}

fn rat_web_write(stream: &mut std::net::TcpStream, answer: RatWebAnswer, is_head: bool, keep: bool) -> std::io::Result<()> {
    use std::io::Write;
    let has_body = answer.status != 204 && answer.status != 304;
    let mut out = format!("HTTP/1.1 {} {}\r\n{}", answer.status, rat_web_reason(answer.status), answer.headers).into_bytes();
    if has_body {
        out.extend(format!("Content-Length: {}\r\n", answer.body.len()).bytes());
    }
    out.extend_from_slice(if keep { b"\r\n" } else { b"Connection: close\r\n\r\n" });
    if has_body && !is_head {
        out.extend(answer.body);
    }
    stream.write_all(&out)
}

fn rat_web_reason(status: i64) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

type RatWebRefusal = (i64, &'static str);

/// One line without its end. `None` if the connection ended.
fn rat_web_line(reader: &mut impl std::io::BufRead, left: &mut u64) -> Result<Option<String>, RatWebRefusal> {
    use std::io::{BufRead, Read};
    let mut line = Vec::new();
    let read = reader.take(*left).read_until(b'\n', &mut line);
    if !matches!(read, Ok(n) if n > 0) {
        return if *left == 0 { Err((431, "the headers are too long")) } else { Ok(None) };
    }
    *left -= line.len() as u64;
    if line.pop() != Some(b'\n') {
        return if *left == 0 { Err((431, "the headers are too long")) } else { Ok(None) };
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(String::from_utf8_lossy(&line).into_owned()))
}

/// The next request of a connection, and whether another one can follow it.
fn rat_web_read(
    reader: &mut impl std::io::BufRead,
    stream: &mut std::net::TcpStream,
    answer: &std::sync::mpsc::Sender<RatWebAnswer>,
) -> Result<Option<(RatWebRequest, bool)>, RatWebRefusal> {
    use std::io::{Read, Write};
    let mut left = RAT_WEB_MAX_HEAD;
    let Some(first) = rat_web_line(reader, &mut left)? else { return Ok(None) };
    let parts: Vec<&str> = first.split(' ').collect();
    let [method, target, version] = parts[..] else {
        return Err((400, "this isn't an HTTP request"));
    };
    if !version.starts_with("HTTP/1.") || method.is_empty() || !target.starts_with('/') {
        return Err((400, "this isn't an HTTP request"));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let Some(line) = rat_web_line(reader, &mut left)? else { return Ok(None) };
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or((400, "a header has no colon"))?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return Err((400, "a header has a wrong name"));
        }
        let (name, value) = (name.to_lowercase(), value.trim());
        match headers.iter_mut().find(|h| h.0 == name) {
            Some(_) if name == "content-length" || name == "host" => return Err((400, "a header is there twice")),
            Some(h) => h.1 = format!("{}, {}", h.1, value),
            None => headers.push((name, value.to_string())),
        }
    }
    let header = |name: &str| headers.iter().find(|h| h.0 == name).map_or("", |h| h.1.as_str());
    if !header("transfer-encoding").is_empty() {
        return Err((411, "the request must say how long its body is"));
    }
    let length = match header("content-length") {
        "" => 0,
        n if n.bytes().all(|b| b.is_ascii_digit()) => n.parse().unwrap_or(usize::MAX),
        _ => return Err((400, "Content-Length isn't a number")),
    };
    if length > RAT_WEB_MAX_BODY {
        return Err((413, "the body is larger than 32 MB"));
    }
    if length > 0 && header("expect").eq_ignore_ascii_case("100-continue") {
        let _ = stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    let mut body = Vec::new();
    if !matches!(reader.take(length as u64).read_to_end(&mut body), Ok(n) if n == length) {
        return Ok(None);
    }
    let connection = header("connection").to_lowercase();
    let keep = if version == "HTTP/1.0" { connection.contains("keep-alive") } else { !connection.contains("close") };
    let target = target.split('#').next().unwrap_or(target);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let request = RatWebRequest {
        method: method.to_string(),
        path: rat_web_unquote(path),
        query: rat_web_pairs(query),
        headers,
        body,
        answer: answer.clone(),
    };
    Ok(Some((request, keep)))
}

/// Replaces `%20` and the like.
fn rat_web_unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let digit = |at: usize| bytes.get(at).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], digit(i + 1), digit(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The names and values in `a=1&b=two+words`.
fn rat_web_pairs(text: &str) -> Vec<(String, String)> {
    let plain = |s: &str| rat_web_unquote(&s.replace('+', " "));
    let parts = text.split('&').filter(|p| !p.is_empty());
    parts.map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (plain(k), plain(v))).collect()
}

fn rat_web_form(text: String) -> RatDict<String, String> {
    rat_web_pairs(&text).into_iter().collect()
}

/// The parts of a form with files: the field, the name of the file, its type and the content.
fn rat_web_parts(kind: String, data: RatBytes) -> Vec<(String, Option<String>, String, RatBytes)> {
    // The value of `name="..."` in a header.
    let option = |header: &str, name: &str| {
        let mut rest = header;
        while let Some((_, after)) = rest.split_once(';') {
            // A `;` may be in quotes.
            let (key, value) = after.split_once('=')?;
            let value = value.trim_start();
            let (value, next) = match value.strip_prefix('"') {
                Some(v) => v.split_once('"')?,
                None => value.split_at(value.find(';').unwrap_or(value.len())),
            };
            if key.trim().eq_ignore_ascii_case(name) {
                return Some(value.trim().to_string());
            }
            rest = next;
        }
        None
    };
    let plain = |text: String| text.replace("%0A", "\n").replace("%0D", "\r").replace("%22", "\"");
    let mut out = Vec::new();
    let is_form = kind.trim_start().to_lowercase().starts_with("multipart/form-data");
    let Some(mark) = option(&kind, "boundary").filter(|m| is_form && !m.is_empty()) else { return out };
    let mark = format!("\r\n--{}", mark).into_bytes();
    // The first mark has no line before it.
    let mut at = if data.starts_with(&mark[2..]) { mark.len() - 2 } else {
        match rat_bytes_seek(&data, &mark, 0) {
            Some(i) => i + mark.len(),
            None => return out,
        }
    };
    while !data[at..].starts_with(b"--") {
        let (Some(start), Some(end)) = (rat_bytes_seek(&data, b"\r\n", at), rat_bytes_seek(&data, &mark, at)) else { break };
        let part = data.get(start + 2..end).unwrap_or_default();
        at = end + mark.len();
        let Some(split) = rat_bytes_seek(part, b"\r\n\r\n", 0) else { continue };
        let head = String::from_utf8_lossy(&part[..split]).into_owned();
        let header = |name: &str| head.split("\r\n").filter_map(|l| l.split_once(':')).find(|h| h.0.trim().eq_ignore_ascii_case(name)).map(|h| h.1.trim().to_string());
        let place = header("content-disposition").unwrap_or_default();
        let Some(field) = option(&place, "name") else { continue };
        let name = option(&place, "filename").map(plain);
        let kind = header("content-type").unwrap_or_else(|| if name.is_some() { "application/octet-stream" } else { "text/plain" }.to_string());
        out.push((plain(field), name, kind, rat_bytes(part[split + 4..].to_vec())));
    }
    out
}

/// The file `path` in `folder`, or an empty text if there is none or it is outside of the folder.
fn rat_web_find(folder: String, path: String) -> String {
    let path = path.trim_start_matches(['/', '\\']);
    let found = std::fs::canonicalize(&folder).and_then(|folder| {
        let mut file = std::fs::canonicalize(folder.join(path))?;
        if file.is_dir() {
            file = std::fs::canonicalize(file.join("index.html"))?;
        }
        Ok((file.is_file() && file.starts_with(&folder)).then_some(file))
    });
    found.ok().flatten().map_or(String::new(), |f| f.to_string_lossy().into_owned())
}
