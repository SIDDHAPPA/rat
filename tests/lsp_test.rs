use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn send(stdin: &mut impl Write, body: &str) {
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    stdin.flush().unwrap();
}

fn recv(stdout: &mut impl BufRead) -> String {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = stdout.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF from rat lsp");
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("Content-Length") {
                content_length = Some(v.trim().parse().unwrap());
            }
        }
    }
    let len = content_length.expect("missing Content-Length");
    let mut buf = vec![0u8; len];
    stdout.read_exact(&mut buf).unwrap();
    String::from_utf8(buf).unwrap()
}

#[test]
fn lsp_full_lifecycle() {
    let bin = env!("CARGO_BIN_EXE_rat");
    let mut child = Command::new(bin)
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("failed to spawn rat lsp");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // 1. initialize
    send(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":null,"rootUri":null,"capabilities":{}}}"#,
    );
    let init_resp = recv(&mut stdout);
    assert!(init_resp.contains("\"hoverProvider\":true"), "{}", init_resp);
    assert!(init_resp.contains("\"definitionProvider\":true"), "{}", init_resp);
    assert!(init_resp.contains("\"documentSymbolProvider\":true"), "{}", init_resp);
    assert!(init_resp.contains("\"completionProvider\":"), "{}", init_resp);
    assert!(init_resp.contains("\"inlayHintProvider\":true"), "{}", init_resp);

    // 2. initialized
    send(
        &mut stdin,
        r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#,
    );

    // 3. didOpen (valid program)
    let uri = "file:///tmp/rat_lsp_demo.rat";
    let src = "class Point:\n    x: int\n\ndef add(a: int, b: int) -> int:\n    return a + b\n\nresult = add(1, 2)\n";
    let escaped_src = src.replace('\n', "\\n");
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"rat","version":1,"text":"{}"}}}}}}"#,
            uri, escaped_src
        ),
    );
    let diag_ok = recv(&mut stdout);
    assert!(diag_ok.contains("publishDiagnostics"), "{}", diag_ok);
    assert!(diag_ok.contains("\"diagnostics\":[]"), "{}", diag_ok);

    // 4. hover on `add` call at line 6, char 10
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":6,"character":10}}}}}}"#,
            uri
        ),
    );
    let hover = recv(&mut stdout);
    assert!(hover.contains("def add(a: int, b: int) -> int"), "{}", hover);

    // 5. definition on `add` call at line 6, char 10 -> line 3 (`def add`)
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"textDocument/definition","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":6,"character":10}}}}}}"#,
            uri
        ),
    );
    let def = recv(&mut stdout);
    assert!(def.contains("\"line\":3"), "{}", def);

    // 6. documentSymbol
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"textDocument/documentSymbol","params":{{"textDocument":{{"uri":"{}"}}}}}}"#,
            uri
        ),
    );
    let syms = recv(&mut stdout);
    assert!(syms.contains("\"name\":\"Point\""), "{}", syms);
    assert!(syms.contains("\"name\":\"add\""), "{}", syms);
    assert!(syms.contains("\"name\":\"result\""), "{}", syms);

    // 6b. completion (scope)
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":10,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":6,"character":12}}}}}}"#,
            uri
        ),
    );
    let comp = recv(&mut stdout);
    assert!(comp.contains("\"label\":\"add\""), "{}", comp);

    // 6c. inlayHint (for `result = add(1, 2)`)
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":11,"method":"textDocument/inlayHint","params":{{"textDocument":{{"uri":"{}"}},"range":{{"start":{{"line":0,"character":0}},"end":{{"line":10,"character":0}}}}}}}}"#,
            uri
        ),
    );
    let hints = recv(&mut stdout);
    assert!(hints.contains(": int"), "{}", hints);

    // 7. didChange introducing a type error
    let bad_src = "def broken(n: int) -> int:\n    return n + \"oops\"\n".replace('\n', "\\n").replace('"', "\\\"");
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{}","version":2}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
            uri, bad_src
        ),
    );
    let diag_err = recv(&mut stdout);
    assert!(diag_err.contains("publishDiagnostics"), "{}", diag_err);
    assert!(!diag_err.contains("\"diagnostics\":[]"), "{}", diag_err);

    // 8. shutdown + exit
    send(
        &mut stdin,
        r#"{"jsonrpc":"2.0","id":5,"method":"shutdown","params":null}"#,
    );
    let shut = recv(&mut stdout);
    assert!(shut.contains("\"result\":null"), "{}", shut);
    send(&mut stdin, r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);

    let status = child.wait().expect("failed waiting on rat lsp");
    assert!(status.success(), "rat lsp exited with {:?}", status);
}

/// Open `src` in a fresh server, send one request and return its response.
fn ask(src: &str, method: &str, extra_params: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rat"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("failed to spawn rat lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let uri = "file:///tmp/rat_lsp_ask.rat";
    let text = src
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"rat","version":1,"text":"{text}"}}}}}}"#
        ),
    );
    recv(&mut stdout); // diagnostics
    send(
        &mut stdin,
        &format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"textDocument/{method}","params":{{"textDocument":{{"uri":"{uri}"}},{extra_params}}}}}"#
        ),
    );
    let resp = recv(&mut stdout);
    send(&mut stdin, r#"{"jsonrpc":"2.0","id":2,"method":"shutdown","params":null}"#);
    recv(&mut stdout);
    send(&mut stdin, r#"{"jsonrpc":"2.0","method":"exit","params":null}"#);
    child.wait().unwrap();
    resp
}

/// Completions at the `|` in `src`.
fn complete_at(src: &str) -> String {
    let before = &src[..src.find('|').expect("no cursor mark")];
    let line = before.matches('\n').count();
    let col = before.rsplit('\n').next().unwrap().encode_utf16().count();
    ask(
        &src.replacen('|', "", 1),
        "completion",
        &format!(r#""position":{{"line":{line},"character":{col}}}"#),
    )
}

#[test]
fn completes_self_params_and_chained_fields() {
    let class = "class Pt:\n    xval: int\n    tags: list[str]\n    def norm(self) -> int:\n        return self.xval\n";
    let method = format!("{class}    def go(self, other: Pt):\n");
    // Both while the line is still incomplete and once it is valid.
    for src in [
        format!("{method}        self.|\n"),
        format!("{method}        print(\"é😀\", self.x|val)\n"),
        format!("{method}        other.|\n"),
        format!("{class}def f(p: Pt):\n    p.|\n"),
    ] {
        let got = complete_at(&src);
        assert!(got.contains("\"label\":\"xval\""), "{src}\n{got}");
    }
    let methods = complete_at(&format!("{method}        self.n|\n"));
    assert!(methods.contains("\"label\":\"norm\""), "{methods}");
    let chained = complete_at(&format!("{method}        self.tags.|\n"));
    assert!(chained.contains("\"label\":\"append\""), "{chained}");
    let scope = complete_at(&format!("{method}        print(ot|her.xval)\n"));
    assert!(scope.contains("\"label\":\"other\""), "{scope}");
}

#[test]
fn return_type_hint_sits_before_the_header_colon() {
    let range = r#""range":{"start":{"line":0,"character":0},"end":{"line":9,"character":0}}"#;
    let one = ask("def f(a: int):  # note: x\n    return a\n", "inlayHint", range);
    assert!(one.contains("-> int"), "{one}");
    assert!(one.contains("\"character\":13"), "{one}");
    // Positions count UTF-16 units, and the header may span lines.
    let wide = ask("def g(s: str = \"é😀\"):\n    return s\n", "inlayHint", range);
    assert!(wide.contains("\"character\":21"), "{wide}");
    let multi = ask("def h(\n    a: int,\n):\n    return a\n", "inlayHint", range);
    assert!(multi.contains("\"line\":2"), "{multi}");
}

/// The answer to a completion request at the end of `src`.
fn complete_at_end(src: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rat"))
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("failed to spawn rat lsp");
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    // `file:///c%3A/...` on Windows, as VS Code writes it.
    let root = env!("CARGO_MANIFEST_DIR").replace('\\', "/").replace(':', "%3A");
    let uri = format!("file:///{}/editors/vscode/test/files/main.rat", root.trim_start_matches('/'));
    let text = src.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    send(&mut stdin, &format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{uri}","languageId":"rat","version":1,"text":"{text}"}}}}}}"#
    ));
    recv(&mut stdout);
    let line = src.matches('\n').count();
    let column = src.rsplit('\n').next().unwrap().len();
    send(&mut stdin, &format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{uri}"}},"position":{{"line":{line},"character":{column}}}}}}}"#
    ));
    let answer = recv(&mut stdout);
    drop(stdin);
    child.wait().unwrap();
    answer
}

#[test]
fn completion_on_unfinished_lines() {
    let base = "from shop import price\nimport shop\nimport json\nimport os\n\nclass Cart:\n    size: int\n\ncount = price(\"tea\")\n";
    for (typed, wanted) in [
        ("pri", "price"),
        ("cou", "count"),
        ("Ca", "Cart"),
        ("if cou", "count"),
        ("print(cou", "count"),
        ("def f(alpha: int) -> int:\n    loc = 1\n    return al", "alpha"),
        ("def f(alpha: int) -> int:\n    loc = 1\n    return lo", "loc"),
        ("shop.pr", "price"),
        ("json.du", "dumps"),
        ("os.path.jo", "join"),
        ("x = Cart(1)\nx.si", "size"),
    ] {
        let answer = complete_at_end(&format!("{base}{typed}"));
        assert!(answer.contains(&format!("\"label\":\"{wanted}\"")), "{typed}: {answer}");
        assert!(!answer.contains("shop__"), "{typed}: {answer}");
    }
}
