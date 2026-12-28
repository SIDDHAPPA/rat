use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

const PROGRAM: &str = r#"import sys
from web import Request, Response, escape, redirect, send_file, serve

visits = {"n": 0}


def handle(r: Request) -> Response:
    visits["n"] += 1
    if r.path == "/hello":
        return Response(f"Hello {escape(r.query.get('name', ''))}, visit {visits['n']}")
    if r.path == "/form":
        return Response(str(r.form()), 201, "text/plain", {"X-Method": r.method})
    if r.path == "/away":
        return redirect("/hello")
    if r.path == "/crash":
        return Response(str(1 // len(r.query)))
    if r.path == "/header":
        return Response("x", headers={"A": "b\r\nSet-Cookie: c"})
    if r.path == "/stop":
        sys.exit(0)
    return send_file("site", r.path)


serve(handle, port=0)
"#;

/// Stops the server also if the test fails.
struct Server(Child, u16);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Server {
    /// Sends `request` and gives everything that comes back until the server closes.
    fn raw(&self, request: &[u8]) -> Vec<u8> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.1)).unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        stream.write_all(request).unwrap();
        let mut out = Vec::new();
        if let Err(e) = stream.read_to_end(&mut out) {
            let shown = String::from_utf8_lossy(request);
            panic!("{}: {} after {} bytes", shown, e, out.len());
        }
        out
    }

    fn send(&self, request: &str) -> String {
        String::from_utf8(self.raw(request.as_bytes())).unwrap()
    }

    fn get(&self, path: &str) -> String {
        self.send(&format!("GET {} HTTP/1.1\r\nConnection: close\r\n\r\n", path))
    }
}

#[test]
fn web_server() {
    let dir = std::env::temp_dir().join(format!("rat_web_test_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("site")).unwrap();
    std::fs::write(dir.join("server.rat"), PROGRAM).unwrap();
    std::fs::write(dir.join("secret.txt"), "secret").unwrap();
    std::fs::write(dir.join("site/index.html"), "<p>home</p>").unwrap();
    let picture: Vec<u8> = (0..=255).collect();
    std::fs::write(dir.join("site/a b.png"), &picture).unwrap();

    let program = dir.join(format!("server{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_rat"))
        .arg("build")
        .arg(dir.join("server.rat"))
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let mut child = Command::new(&program)
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("localhost:").nth(1).and_then(|l| l.split(' ').next()).unwrap().parse().unwrap();
    let mut server = Server(child, port);

    let hello = server.get("/hello?name=%3Cb%3E+J%C3%BCrg");
    assert!(hello.starts_with("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n"), "{}", hello);
    assert!(hello.ends_with("\r\n\r\nHello &lt;b&gt; Jürg, visit 1"), "{}", hello);

    let form = "POST /form HTTP/1.1\r\nConnection: close\r\nContent-Length: 15\r\n\r\na=1&b=two+words";
    let form = server.send(form);
    assert!(form.starts_with("HTTP/1.1 201 Created\r\n") && form.contains("X-Method: POST\r\n"), "{}", form);
    assert!(form.ends_with("{'a': '1', 'b': 'two words'}"), "{}", form);

    let away = server.get("/away");
    assert!(away.starts_with("HTTP/1.1 303 ") && away.contains("Location: /hello\r\n"), "{}", away);

    // Files, but only those in the folder.
    assert!(server.get("/").ends_with("<p>home</p>"));
    let file = server.raw(b"GET /a%20b.png HTTP/1.0\r\n\r\n");
    assert!(file.ends_with(&picture) && String::from_utf8_lossy(&file).contains("Content-Type: image/png\r\n"));
    for path in ["/none", "/../secret.txt", "/%2e%2e/secret.txt", "/..%5csecret.txt", "/%00"] {
        assert!(server.get(path).starts_with("HTTP/1.1 404 "), "{}", path);
    }

    // Mistakes in the program don't stop the server.
    assert!(server.get("/crash").starts_with("HTTP/1.1 500 "));
    let header = server.get("/header");
    assert!(header.starts_with("HTTP/1.1 500 ") && !header.contains("Set-Cookie"), "{}", header);

    // Two requests in one connection.
    let two = "GET /hello HTTP/1.1\r\n\r\nHEAD /hello HTTP/1.1\r\nConnection: close\r\n\r\n";
    let two = server.send(two);
    assert_eq!((two.matches("200 OK").count(), two.matches("Hello ").count()), (2, 1), "{}", two);

    for (request, status) in [
        ("nonsense\r\n\r\n", 400),
        ("POST /form HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nab", 400),
        ("POST /form HTTP/1.1\r\nContent-Length: -1\r\n\r\n", 400),
        ("POST /form HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", 411),
        ("POST /form HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n", 413),
    ] {
        let answer = server.send(request);
        assert!(answer.starts_with(&format!("HTTP/1.1 {} ", status)), "{}: {}", request, answer);
    }

    // A connection that sends nothing doesn't hold up the others.
    let _idle: Vec<_> = (0..20).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
    assert!(server.get("/hello").contains("200 OK"));

    // The program ends without an answer, and Windows then resets the connection.
    let mut stop = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stop.write_all(b"GET /stop HTTP/1.1\r\n\r\n").unwrap();
    let _ = stop.read_to_end(&mut Vec::new());
    assert!(server.0.wait().unwrap().success());
    let mut errors = String::new();
    server.0.stderr.take().unwrap().read_to_string(&mut errors).unwrap();
    assert!(errors.contains("Error while answering GET /crash\nRatError: ZeroDivisionError"), "{}", errors);
    assert!(errors.contains("server.rat:16"), "{}", errors);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
