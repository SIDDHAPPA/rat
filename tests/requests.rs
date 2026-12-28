use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;

const PROGRAM: &str = r#"import sys
import requests
from requests.exceptions import HTTPError

base = "http://" + sys.argv[1]


def show(r: requests.Response) -> None:
    print(r.status_code, r.url.removeprefix(base), r.text)


show(requests.get(base + "/echo", params={"q": "a b&c", "page": 2, "none": None, "list": [1, 1.5], "é": True}))
show(requests.post(base + "/echo?x=1#part", data={"name": "Ann Lee", "n": 3}))
show(requests.post(base + "/echo", data="plain", headers={"X-Mine": "yes"}))
show(requests.put(base + "/echo", json={"a": [1, None], "b": {"c": "é"}}, auth=("me", "secret")))
show(requests.delete(base + "/echo", cookies={"a": "1", "b": "2"}))
show(requests.head(base + "/echo"))
show(requests.post(base + "/away", json={"a": 1}))
show(requests.get(base + "/away", allow_redirects=False))

data: dict[str, int | list[str]] = requests.get(base + "/json").json()
print(data["n"], data["xs"])
r = requests.get(base + "/json")
print(r.headers["CONTENT-TYPE"], r.headers.get("nope"), r.headers.get("nope", "-").upper(), "content-type" in r.headers)
r = requests.get(base + "/latin")
print(r.text, r.encoding, r, bool(r), r.ok)
try:
    requests.get(base + "/missing").raise_for_status()
except HTTPError as e:
    print(str(e).replace(base, ""), "/", e.response.status_code, e.response.reason)


def attempt(url: str, timeout: float) -> str:
    try:
        requests.get(url, timeout=timeout)
        return "fine"
    except requests.Timeout:
        return "timeout"
    except requests.exceptions.SSLError:
        return "not secure"
    except requests.TooManyRedirects as e:
        return str(e)
    except requests.ConnectionError:
        return "no connection"
    except requests.exceptions.ChunkedEncodingError:
        return "broken off"
    except (requests.exceptions.MissingSchema, ValueError) as e:
        return str(e)


print(attempt(base + "/slow", 0.2))
print(attempt(base + "/loop", 5))
print(attempt(base + "/cut", 5))
print(attempt("https://" + sys.argv[1], 5))
print(attempt("example.com", 5))
print(attempt(base, 0))
tasks = [spawn(attempt, base + "/json", 20.0) for _ in range(20)]
print({t.join() for t in tasks})
"#;

const OUTPUT: &str = r#"200 /echo?q=a+b%26c&page=2&list=1&list=1.5&%C3%A9=True GET /echo?q=a+b%26c&page=2&list=1&list=1.5&%C3%A9=True 
200 /echo?x=1#part POST /echo?x=1 content-length: 16, content-type: application/x-www-form-urlencoded, name=Ann+Lee&n=3
200 /echo POST /echo content-length: 5, x-mine: yes, plain
200 /echo PUT /echo authorization: Basic bWU6c2VjcmV0, content-length: 38, content-type: application/json, {"a": [1, null], "b": {"c": "\u00e9"}}
200 /echo DELETE /echo content-length: 0, cookie: a=1; b=2, 
200 /echo 
200 /echo?moved=1 GET /echo?moved=1 cookie: seen=yes, 
302 /away 
7 ['a', 'b']
application/json None - True
hé ISO-8859-1 <Response [200]> True True
404 Client Error: Not Found for url: /missing / 404 Not Found
timeout
Exceeded 30 redirects.
broken off
not secure
Invalid URL 'example.com': No scheme supplied. Perhaps you meant https://example.com?
the timeout must be more than 0 seconds, not 0.0
{'fine'}
"#;

/// Answers the requests of one connection.
fn answer(stream: TcpStream) -> Option<()> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut stream = stream;
    // The start of an encrypted connection, which this server doesn't have.
    if reader.fill_buf().ok()?.first() == Some(&0x16) {
        stream.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").ok()?;
        return None;
    }
    loop {
        let mut first = String::new();
        reader.read_line(&mut first).ok().filter(|n| *n > 0)?;
        let mut parts = first.split(' ');
        let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
        let (mut headers, mut length) = (Vec::new(), 0);
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).ok()?;
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(": ")?;
            let name = name.to_lowercase();
            if name == "content-length" {
                length = value.parse().ok()?;
            }
            if !["host", "user-agent", "accept", "accept-encoding", "connection"].contains(&name.as_str()) {
                headers.push(format!("{}: {}, ", name, value));
            }
        }
        headers.sort();
        let mut body = vec![0; length];
        reader.read_exact(&mut body).ok()?;
        let echo = format!("{} {} {}{}", method, path, headers.concat(), String::from_utf8(body).ok()?);
        let (status, extra, body) = match path.split('?').next()? {
            "/echo" => ("200 OK", "Content-Type: text/plain; charset=utf-8\r\n", echo.into_bytes()),
            "/away" => ("302 Found", "Set-Cookie: seen=yes; Path=/\r\nLocation: /echo?moved=1\r\n", Vec::new()),
            "/loop" => ("302 Found", "Location: loop\r\n", Vec::new()),
            "/json" => ("200 OK", "Content-Type: application/json\r\n", br#"{"n": 7, "xs": ["a", "b"]}"#.to_vec()),
            "/latin" => ("200 OK", "Content-Type: text/html\r\n", b"h\xe9".to_vec()),
            "/slow" => {
                std::thread::sleep(std::time::Duration::from_secs(2));
                ("200 OK", "", Vec::new())
            }
            "/cut" => {
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nabc").ok()?;
                return None;
            }
            _ => ("404 Not Found", "", Vec::new()),
        };
        write!(stream, "HTTP/1.1 {}\r\n{}Content-Length: {}\r\n\r\n", status, extra, body.len()).ok()?;
        if method != "HEAD" {
            stream.write_all(&body).ok()?;
        }
    }
}

/// The output is what Python's `requests` gives too, apart from the text for the wrong timeout.
#[test]
fn requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(|| answer(stream));
        }
    });
    let dir = std::env::temp_dir().join(format!("rat_requests_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("client.rat"), PROGRAM).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_rat"))
        .arg("run")
        .arg(dir.join("client.rat"))
        .arg(&address)
        .env("NO_PROXY", "127.0.0.1")
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&run.stderr);
    assert_eq!(String::from_utf8_lossy(&run.stdout), OUTPUT, "{}", errors);
    assert!(run.status.success(), "{}", errors);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Runs the tests in `src/http/lib.rs`, which is a package of its own.
#[test]
fn http_library() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("http");
    std::fs::create_dir_all(&dir).unwrap();
    for (from, to) in [("manifest.toml", "Cargo.toml"), ("lock.toml", "Cargo.lock"), ("lib.rs", "lib.rs")] {
        std::fs::copy(std::path::Path::new("src/http").join(from), dir.join(to)).unwrap();
    }
    let run = Command::new("cargo").args(["test", "--locked", "--lib"]).current_dir(&dir).output().unwrap();
    assert!(run.status.success(), "{}{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
}
