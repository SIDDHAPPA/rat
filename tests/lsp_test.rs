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
