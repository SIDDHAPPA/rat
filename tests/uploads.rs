use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// A server of the module `web` that takes files and other `bytes`.
const SERVER: &str = r#"import hashlib
from web import Request, Response, serve

def handle(r: Request) -> Response:
    if r.path == "/raw":
        return Response(r.data, content_type="application/octet-stream")
    if r.path == "/kind":
        return Response(r.headers.get("content-type", "-").split(";")[0] + " " + str(len(r.data)), content_type="text/plain")
    if r.path == "/mask":
        mark = r.headers["content-type"].split("boundary=")[1].encode()
        return Response(r.data.replace(mark, b"MARK"), content_type="application/x-thing")
    if r.path == "/up":
        out = str(r.form()) + "\n"
        for f in ["file", "other", "pic"]:
            for u in r.files(f):
                out += f"{f} {u.filename!r} {u.content_type} {len(u.data)} {hashlib.md5(u.data).hexdigest()}\n"
        one = r.file("file")
        if one is not None:
            one.save("saved.bin")
        return Response(out, content_type="text/plain")
    if r.path == "/text":
        return Response(r.body)
    if r.path == "/png":
        return Response(b"\x89PNG\x00\xff", content_type="image/png")
    return Response("no", 404)

serve(handle, port=0)
"#;

/// Sends them, with the module `requests`.
const CLIENT: &str = r#"import sys
import requests
base = "http://" + sys.argv[1]
data = bytes(range(256)) * 40
with open("a b.bin", "wb") as f:
    f.write(data)
with open("t.txt", "wb") as g:
    g.write("héllo\n".encode())
print(requests.post(base + "/raw", data=data).content == data)
print(requests.post(base + "/kind", data=data).text, requests.post(base + "/kind", data={"a": 1}).text)
with open("a b.bin", "rb") as f:
    print(requests.post(base + "/kind", data=f).text)
with open("a b.bin", "rb") as f:
    print(requests.post(base + "/up", files={"file": f}).text)
with open("a b.bin", "rb") as f:
    print(requests.post(base + "/up", files={"file": ("x\"y.png", f, "image/png")}, data={"title": "Hé", "n": [1, 2], "none": None}).text)
print(requests.post(base + "/mask", files={"file": b"abc"}).content)
print(requests.post(base + "/mask", files={"file": ("n.txt", "text", "text/plain"), "other": ("m.bin", b"\x00\xff")}, data={"a": "b"}).content)
print(requests.post(base + "/mask", files=[("pic", ("1.txt", b"1")), ("pic", ("2.txt", b"2", "a/b"))]).content)
files = {"file": ("v.txt", b"var")}
print(requests.post(base + "/mask", files=files).content)
three = {"file": ("v.txt", b"var", "text/x")}
print(requests.put(base + "/up", files=three).text)
with open("t.txt", "rb") as f:
    opened = {"file": f}
    print(requests.post(base + "/up", files=opened).text)
print(requests.post(base + "/up", files={"file": (None, "value")}).text)
r = requests.get(base + "/png")
print(r.content, len(r.content), r.headers["content-type"])
print([c for c in r.iter_content(4)], list(r.iter_content(chunk_size=100)))
r = requests.post(base + "/text", data=b"\xff\xfe")
print(r.status_code, r.text)
print(requests.post(base + "/text", data="é".encode()).text.encode())
try:
    print(requests.post(base + "/text", data="x", files={"a": b"b"}).text)
except ValueError as e:
    print(e)
"#;

/// What the same client prints with Python's `requests`.
const OUTPUT: &str = r#"True
- 10240 application/x-www-form-urlencoded 3
- 10240
{}
file 'a b.bin' application/octet-stream 10240 c3cd26e07e555c0116db237fbc06d99c

{'title': 'Hé', 'n': '2'}
file 'x"y.png' image/png 10240 c3cd26e07e555c0116db237fbc06d99c

b'--MARK\r\nContent-Disposition: form-data; name="file"; filename="file"\r\n\r\nabc\r\n--MARK--\r\n'
b'--MARK\r\nContent-Disposition: form-data; name="a"\r\n\r\nb\r\n--MARK\r\nContent-Disposition: form-data; name="file"; filename="n.txt"\r\nContent-Type: text/plain\r\n\r\ntext\r\n--MARK\r\nContent-Disposition: form-data; name="other"; filename="m.bin"\r\n\r\n\x00\xff\r\n--MARK--\r\n'
b'--MARK\r\nContent-Disposition: form-data; name="pic"; filename="1.txt"\r\n\r\n1\r\n--MARK\r\nContent-Disposition: form-data; name="pic"; filename="2.txt"\r\nContent-Type: a/b\r\n\r\n2\r\n--MARK--\r\n'
b'--MARK\r\nContent-Disposition: form-data; name="file"; filename="v.txt"\r\n\r\nvar\r\n--MARK--\r\n'
{}
file 'v.txt' text/x 3 b2145aac704ce76dbe1ac7adac535b23

{}
file 't.txt' application/octet-stream 7 1082e4bdaee22cfa4057c4f6a5e4c3da

{'file': 'value'}

b'\x89PNG\x00\xff' 6 image/png
[b'\x89PNG', b'\x00\xff'] [b'\x89PNG\x00\xff']
415 the body isn't UTF-8 text
b'\xc3\xa9'
Data must not be a string.
"#;

/// Stops the server also if the test fails.
struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn uploads() {
    let dir = std::env::temp_dir().join(format!("rat_uploads_test_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let build = |name: &str, source: &str| {
        let (file, program) = (dir.join(format!("{}.rat", name)), dir.join(format!("{}{}", name, std::env::consts::EXE_SUFFIX)));
        std::fs::write(&file, source).unwrap();
        let built = Command::new(env!("CARGO_BIN_EXE_rat")).arg("build").arg(&file).arg("-o").arg(&program).output().unwrap();
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        program
    };
    let (server, client) = (build("server", SERVER), build("client", CLIENT));
    let mut server = Server(Command::new(server).current_dir(&dir).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut lines = BufReader::new(server.0.stdout.take().unwrap());
    let mut line = String::new();
    lines.read_line(&mut line).unwrap();
    let port = line.split("localhost:").nth(1).and_then(|l| l.split(' ').next()).unwrap();
    // The server also prints a line for each request.
    std::thread::spawn(move || lines.lines().count());

    let run = Command::new(client).arg(format!("127.0.0.1:{}", port)).current_dir(&dir).env("NO_PROXY", "127.0.0.1").output().unwrap();
    let errors = String::from_utf8_lossy(&run.stderr);
    assert_eq!(String::from_utf8_lossy(&run.stdout).replace('\r', ""), OUTPUT, "{}", errors);
    assert!(run.status.success(), "{}", errors);
    assert_eq!(std::fs::read(dir.join("saved.bin")).unwrap(), "héllo\n".as_bytes());
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}
