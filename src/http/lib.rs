//! The part of the module `requests` that needs a library for encrypted connections. Rat builds
//! it once per computer, and links it to the programs that use it.
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const MAX_REDIRECTS: usize = 30;

pub struct Request {
    pub method: String,
    pub url: String,
    /// Added after the `?` of the address.
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// In seconds.
    pub connect_timeout: Option<f64>,
    /// In seconds, for each wait for data.
    pub read_timeout: Option<f64>,
    pub follow: bool,
}

pub struct Answer {
    pub status: u16,
    pub reason: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The name of the exception, and its text.
pub type Problem = (&'static str, String);

/// The parts of `https://user:password@host:port/path?query`.
struct Url {
    scheme: String,
    /// As it was written.
    login: Option<String>,
    host: String,
    /// With the `?` and what follows.
    path: String,
    /// What follows the `#`. It isn't sent.
    fragment: Option<String>,
}

impl Url {
    fn parse(text: &str) -> Result<Self, Problem> {
        let text = text.trim_start();
        let Some((scheme, rest)) = text.split_once("://").filter(|(s, _)| !s.contains(['/', '?', '#'])) else {
            let message = format!("Invalid URL '{0}': No scheme supplied. Perhaps you meant https://{0}?", text);
            return Err(("MissingSchema", message));
        };
        let scheme = scheme.to_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(("InvalidSchema", format!("No connection adapters were found for '{}'", text)));
        }
        let (rest, fragment) = match rest.split_once('#') {
            Some((rest, fragment)) => (rest, Some(quote(fragment))),
            None => (rest, None),
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (place, path) = rest.split_at(end);
        let (login, host) = match place.rsplit_once('@') {
            Some((login, host)) => (Some(login.to_string()), host),
            None => (None, place),
        };
        if host.is_empty() || host.starts_with(':') {
            return Err(("InvalidURL", format!("Invalid URL '{}': No host supplied", text)));
        }
        let is_host = |c: char| c.is_ascii_alphanumeric() || "-._:[]%".contains(c);
        if !host.chars().all(is_host) {
            return Err(("InvalidURL", format!("Invalid URL '{}': the host has characters that Rat can't use", text)));
        }
        let slash = if path.starts_with('/') { "" } else { "/" };
        Ok(Self { scheme, login, host: host.to_lowercase(), path: format!("{}{}", slash, quote(path)), fragment })
    }

    fn origin(&self) -> String {
        format!("{}://{}", self.scheme, self.host)
    }

    /// The start of the address, with the login.
    fn start(&self) -> String {
        match &self.login {
            Some(login) => format!("{}://{}@{}", self.scheme, login, self.host),
            None => self.origin(),
        }
    }

    fn sent(&self) -> String {
        self.origin() + &self.path
    }

    fn text(&self) -> String {
        let text = self.start() + &self.path;
        match &self.fragment {
            Some(f) => format!("{}#{}", text, f),
            None => text,
        }
    }

    /// The address that a redirect to `target` leads to.
    fn join(&self, target: &str) -> Result<Self, Problem> {
        let mut next = self.join_path(target.split('#').next().unwrap_or(""))?;
        let own = target.split_once('#').map(|(_, f)| quote(f));
        next.fragment = own.or_else(|| self.fragment.clone());
        Ok(next)
    }

    fn join_path(&self, target: &str) -> Result<Self, Problem> {
        let start = target.split(['/', '?']).next().unwrap_or("");
        if start.contains(':') {
            return Self::parse(target);
        }
        if target.starts_with("//") {
            return Self::parse(&format!("{}:{}", self.scheme, target));
        }
        let old = self.path.split('?').next().unwrap_or("/");
        let path = if target.starts_with('/') {
            target.to_string()
        } else if target.is_empty() {
            self.path.clone()
        } else if target.starts_with('?') {
            format!("{}{}", old, target)
        } else {
            format!("{}{}", &old[..=old.rfind('/').unwrap_or(0)], target)
        };
        let (path, query) = path.split_at(path.find('?').unwrap_or(path.len()));
        Self::parse(&format!("{}{}{}", self.start(), without_dots(path), query))
    }
}

/// Resolves `/a/./b/../c`.
fn without_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    for (i, part) in parts.iter().enumerate() {
        let is_last = i + 1 == parts.len();
        match *part {
            "." | ".." => {
                if *part == ".." {
                    out.pop();
                }
                if is_last {
                    out.push("");
                }
            }
            part => out.push(part),
        }
    }
    format!("/{}", out.join("/"))
}

/// Writes characters that can't be in an address as `%20` and the like, and plain ones that are
/// written like that as themselves. If a `%` has no such meaning, none has.
fn quote(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    let code = |i: usize| bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_alphanumeric));
    let value = |h: &[u8]| std::str::from_utf8(h).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
    let has_codes = (0..bytes.len()).all(|i| bytes[i] != b'%' || code(i).is_none_or(|h| value(h).is_some()));
    let mut out = String::new();
    let mut skip = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let meant = code(i).and_then(value).filter(|m| b == b'%' && has_codes && is_plain(*m));
        if let Some(meant) = meant {
            out.push(meant as char);
            skip = 2;
        } else if b == b'%' && has_codes || b.is_ascii_alphanumeric() || b"-_.~!#$&'()*+,/:;=?@[]".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Writes a header in ISO-8859-1, as `requests` does.
fn header_bytes(text: &str) -> Option<Vec<u8>> {
    text.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect()
}

/// As `quote`, for a name or value in a form or after `?`.
pub fn quote_plus(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b' ' => out.push('+'),
            b if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) => out.push(b as char),
            b => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn unquote(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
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

/// The header for a user name and a password, given as `name:password`.
pub fn basic_auth(login: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = "Basic ".to_string();
    for part in login.as_bytes().chunks(3) {
        let n = part.iter().chain([0, 0].iter()).take(3).fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char;
            out.push(if i <= part.len() { letter } else { '=' });
        }
    }
    out
}

/// The value of the environment variable `name`, in small letters or else in capitals.
fn setting(name: &str) -> Option<String> {
    let value = |name: String| std::env::var(name).ok().filter(|v| !v.is_empty());
    value(name.to_string()).or_else(|| value(name.to_uppercase()))
}

/// Does the list `no_proxy` name this server?
fn is_direct(list: &str, place: &str) -> bool {
    let host = match place.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => place,
    };
    let number = |ip: &str| ip.parse::<std::net::Ipv4Addr>().ok().map(u32::from);
    list.split(',').map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).any(|entry| match number(host) {
        _ if entry == "*" => true,
        Some(ip) => match entry.split_once('/') {
            Some((net, bits)) => match (number(net), bits.parse::<u32>()) {
                (Some(net), Ok(bits @ 1..=32)) => ip >> (32 - bits) == net >> (32 - bits),
                _ => false,
            },
            None => entry == host || entry == place,
        },
        None => {
            // `example.com` and `.example.com` stand for all names that end like that.
            let name = entry.trim_start_matches('.');
            let ends = |text: &str| text.strip_suffix(name).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'));
            ends(host) || ends(place)
        }
    })
}

/// The proxy that the environment names for this address.
fn proxy_for(url: &Url) -> Result<Option<ureq::Proxy>, Problem> {
    let Some(proxy) = setting(&format!("{}_proxy", url.scheme)).or_else(|| setting("all_proxy")) else {
        return Ok(None);
    };
    if setting("no_proxy").is_some_and(|list| is_direct(&list, &url.host)) {
        return Ok(None);
    }
    let address = if proxy.contains("://") { proxy } else { format!("http://{}", proxy) };
    let wrong = |_| ("ConnectionError", "the proxy that the environment names can't be used".to_string());
    ureq::Proxy::new(&address).map(Some).map_err(wrong)
}

/// `ring` lacks the newest key exchanges, but it builds everywhere without more tools.
#[allow(deprecated)]
fn new_agent(idle_connections: usize) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        // `send` follows them, as `requests` does.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .allow_non_standard_methods(true)
        .max_idle_connections(idle_connections)
        .build()
        .new_agent()
}

/// Keeps connections open for the next request.
fn keeping() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| new_agent(10))
}

/// Makes a new connection for each request.
fn fresh() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| new_agent(0))
}

/// Did the server close the connection? It may do so at any time with one that was kept.
fn is_closed(e: &ureq::Error) -> bool {
    use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, NotConnected, UnexpectedEof};
    let closed = [BrokenPipe, ConnectionAborted, ConnectionReset, NotConnected, UnexpectedEof];
    matches!(e, ureq::Error::Io(e) if closed.contains(&e.kind()))
}

pub fn send(request: Request) -> Result<Answer, Problem> {
    let Request { mut method, url, query, mut headers, mut body, connect_timeout, read_timeout, follow } = request;
    let mut url = Url::parse(&url)?;
    if !query.is_empty() {
        let joint = if !url.path.contains('?') { "?" } else if url.path.ends_with('?') { "" } else { "&" };
        url.path = format!("{}{}{}", url.path, joint, quote(&query));
    }
    let has = |headers: &[(String, String)], name: &str| headers.iter().any(|h| h.0.eq_ignore_ascii_case(name));
    if let Some(login) = &url.login {
        if !has(&headers, "authorization") {
            headers.push(("Authorization".to_string(), basic_auth(&unquote(login))));
        }
    }
    // What the server at an origin asked to send back during these redirects.
    let mut cookies: Vec<(String, String, String)> = Vec::new();
    for _ in 0..=MAX_REDIRECTS {
        let mut all = headers.clone();
        let own: Vec<String> =
            cookies.iter().filter(|c| c.0 == url.origin()).map(|c| format!("{}={}", c.1, c.2)).collect();
        if !own.is_empty() && !has(&all, "cookie") {
            all.push(("Cookie".to_string(), own.join("; ")));
        }
        let answer = send_once(&method, &url, &all, body.clone(), (connect_timeout, read_timeout))?;
        let target = answer.headers.iter().find(|h| h.0 == "location").map(|h| h.1.clone());
        let Some(target) = target.filter(|_| follow && matches!(answer.status, 301 | 302 | 303 | 307 | 308)) else {
            return Ok(answer);
        };
        for (_, value) in answer.headers.iter().filter(|h| h.0 == "set-cookie") {
            if let Some((name, value)) = value.split(';').next().and_then(|c| c.split_once('=')) {
                let (name, value) = (name.trim().to_string(), value.trim().to_string());
                cookies.retain(|c| c.0 != url.origin() || c.1 != name);
                cookies.push((url.origin(), name, value));
            }
        }
        let next = url.join(&target)?;
        // A password is only for the server that it was given for.
        let is_upgrade = url.host == next.host && url.scheme == "http" && next.scheme == "https";
        if url.origin() != next.origin() && !is_upgrade {
            headers.retain(|h| !h.0.eq_ignore_ascii_case("authorization") && !h.0.eq_ignore_ascii_case("cookie"));
        }
        let becomes_get = answer.status == 303 && method != "HEAD"
            || answer.status == 302 && method != "HEAD"
            || answer.status == 301 && method == "POST";
        if becomes_get {
            method = "GET".to_string();
        }
        if !matches!(answer.status, 307 | 308) {
            body = None;
            headers.retain(|h| !["content-type", "content-length"].contains(&&*h.0.to_lowercase()));
        }
        url = next;
    }
    Err(("TooManyRedirects", format!("Exceeded {} redirects.", MAX_REDIRECTS)))
}

fn send_once(
    method: &str,
    url: &Url,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
    timeouts: (Option<f64>, Option<f64>),
) -> Result<Answer, Problem> {
    let mut lines = ureq::http::HeaderMap::new();
    for (name, value) in headers {
        let wrong = |what| ("InvalidHeader", format!("the header {:?} has {} that can't be sent", name, what));
        let name = ureq::http::HeaderName::from_bytes(name.as_bytes()).map_err(|_| wrong("a name"))?;
        let value = header_bytes(value).and_then(|b| ureq::http::HeaderValue::from_bytes(&b).ok());
        lines.append(name, value.ok_or_else(|| wrong("a value"))?);
    }
    let wait = |t: Option<f64>| t.and_then(|t| Duration::try_from_secs_f64(t).ok());
    let (connect, read) = (wait(timeouts.0), wait(timeouts.1));
    let wrong = |e: ureq::http::Error| ("InvalidURL", format!("Invalid request to '{}': {}", url.text(), e));
    let start = || {
        let mut request = ureq::http::Request::builder().method(method).uri(url.sent());
        if let Some(all) = request.headers_mut() {
            *all = lines.clone();
        }
        request
    };
    let proxy = proxy_for(url)?;
    let result = if body.is_none() && matches!(method, "GET" | "HEAD") {
        let run = |agent: &ureq::Agent| {
            let request = agent.configure_request(start().body(()).map_err(wrong)?);
            Ok(agent.run(request.timeout_connect(connect).timeout_per_read(read).proxy(proxy.clone()).build()))
        };
        match run(keeping())? {
            Err(e) if is_closed(&e) => run(fresh())?,
            result => result,
        }
    } else {
        let request = fresh().configure_request(start().body(body.unwrap_or_default()).map_err(wrong)?);
        fresh().run(request.timeout_connect(connect).timeout_per_read(read).proxy(proxy.clone()).build())
    };
    let mut response = result.map_err(|e| problem(e, url))?;
    let status = response.status();
    let as_text = |v: &ureq::http::HeaderValue| v.as_bytes().iter().map(|b| *b as char).collect::<String>();
    let headers = response.headers().iter().map(|(n, v)| (n.as_str().to_string(), as_text(v))).collect();
    let body = response.body_mut().with_config().limit(u64::MAX).read_to_vec().map_err(|e| {
        let (kind, message) = problem(e, url);
        // As `requests` calls them once the answer has begun.
        (if kind == "ReadTimeout" { "ConnectionError" } else { "ChunkedEncodingError" }, message)
    })?;
    let reason = status.canonical_reason().unwrap_or("").to_string();
    Ok(Answer { status: status.as_u16(), reason, url: url.text(), headers, body })
}

fn problem(e: ureq::Error, url: &Url) -> Problem {
    let place = &url.host;
    match &e {
        ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            ("ConnectTimeout", format!("{} didn't accept the connection in time", place))
        }
        ureq::Error::Timeout(_) => ("ReadTimeout", format!("{} didn't answer in time", place)),
        ureq::Error::Rustls(e) => ("SSLError", format!("no secure connection to {}: {}", place, e)),
        ureq::Error::Tls(e) => ("SSLError", format!("no secure connection to {}: {}", place, e)),
        ureq::Error::HostNotFound => ("ConnectionError", format!("the host {} wasn't found", place)),
        ureq::Error::BadUri(e) => ("InvalidURL", format!("Invalid URL '{}': {}", url.text(), e)),
        ureq::Error::Io(io) => match io.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
            Some(e) => ("SSLError", format!("no secure connection to {}: {}", place, e)),
            None => ("ConnectionError", format!("the connection to {} failed: {}", place, io)),
        },
        e => ("ConnectionError", format!("the connection to {} failed: {}", place, e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_without_proxy() {
        for (list, host, direct) in [
            ("example.com", "example.com", true),
            ("example.com", "api.example.com:8080", true),
            (".example.com", "api.example.com", true),
            ("example.com", "notexample.com", false),
            ("a.org, *", "x.org", true),
            ("127.0.0.1", "127.0.0.1:80", true),
            ("10.0.0.0/8", "10.1.2.3", true),
            ("10.0.0.0/8", "11.1.2.3", false),
            ("", "x.org", false),
        ] {
            assert_eq!(is_direct(list, host), direct, "{} {}", list, host);
        }
    }

    #[test]
    fn addresses() {
        let base = Url::parse("http://Example.com/a/b?c#d").unwrap();
        for (target, whole) in [
            ("x", "http://example.com/a/x#d"),
            ("../../x/./y/..", "http://example.com/x/#d"),
            ("?q", "http://example.com/a/b?q#d"),
            ("//other.org#e", "http://other.org/#e"),
            ("https://other.org/%41%zz", "https://other.org/%2541%25zz#d"),
        ] {
            assert_eq!(base.join(target).unwrap().text(), whole);
        }
    }
}
