//! `rat debug` in the terminal, `breakpoint()`, and `rat dap` for editors.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, program: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("rat_debugger_{}_{}", name, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.rat"), program).unwrap();
        Folder(dir.canonicalize().unwrap())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PROGRAM: &str = "\
class Item:
    def __init__(self, name: str, price: float):
        self.name = name
        self.price = price

    def cost(self, n: int) -> float:
        c = self.price * n
        return c


def total(items: list[Item]) -> float:
    t = 0.0
    for i in items:
        t += i.cost(2)
    return t


rate = 3


def main():
    items = [Item(\"tea\", 1.5), Item(\"jam\", 2.0)]
    t = total(items)
    print(t)
    print([1, 2][rate])


main()
";

fn talk(dir: &Path, command: &str, input: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rat"))
        .args([command, "main.rat"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr)).replace("\r\n", "\n")
}

#[test]
fn debugger_in_the_terminal() {
    let dir = Folder::new("terminal", PROGRAM);
    let out = talk(&dir.0, "debug", "b 14\nc\nv\ns\ns\nv\nw\nu\no\nclear 14\nc\np items\np rate\np x\nc\n");
    let wanted = "\
main.rat:18 in <module>
->   18 | rate = 3
(rat) Breakpoint at main.rat:14
(rat) main.rat:14 in total
->   14 |         t += i.cost(2)
(rat) items = [Item(name='tea', price=1.5), Item(name='jam', price=2.0)]
i = Item(name='tea', price=1.5)
t = 0.0
(rat) main.rat:7 in Item.cost
->    7 |         c = self.price * n
(rat) main.rat:8 in Item.cost
->    8 |         return c
(rat) self = Item(name='tea', price=1.5)
n = 2
c = 3.0
(rat) > main.rat:8 in Item.cost
  main.rat:14 in total
  main.rat:23 in main
  main.rat:28 in <module>
(rat) main.rat:14 in total
->   14 |         t += i.cost(2)
(rat) main.rat:14 in total
->   14 |         t += i.cost(2)
(rat) Removed the breakpoint at main.rat:14
(rat) 7.0
An exception that nothing catches comes from here:
main.rat:25 in main
->   25 |     print([1, 2][rate])
(rat) [Item(name='tea', price=1.5), Item(name='jam', price=2.0)]
(rat) 3
(rat) `x` isn't a variable with a value here. `p` takes a name; `v` shows all.
(rat) RatError: IndexError";
    assert!(out.contains(wanted), "{}", out);
}

#[test]
fn breakpoint_function() {
    let dir = Folder::new("function", "def f(n: int) -> int:\n    m = n * 2\n    breakpoint()\n    return m\n\nprint(f(4))\n");
    let out = talk(&dir.0, "run", "p m\nn\nc\n");
    assert_eq!(out, "main.rat:3 in f\n->    3 |     breakpoint()\n(rat) 8\n(rat) main.rat:4 in f\n->    4 |     return m\n(rat) 8\n");
    // Without anyone to ask, it goes on.
    assert!(talk(&dir.0, "run", "").ends_with("(rat) \n8\n"));
}

/// An editor that talks to `rat dap`.
struct Editor {
    child: Child,
    to: ChildStdin,
    from: Receiver<String>,
    seq: usize,
}

impl Editor {
    fn new() -> Editor {
        let mut child =
            Command::new(env!("CARGO_BIN_EXE_rat")).arg("dap").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let (send, from) = channel();
        std::thread::spawn(move || loop {
            let mut line = String::new();
            let mut len = 0;
            while matches!(out.read_line(&mut line), Ok(n) if n > 0) && !line.trim().is_empty() {
                if let Some(n) = line.trim().strip_prefix("Content-Length: ") {
                    len = n.parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; len];
            if len == 0 || out.read_exact(&mut body).is_err() || send.send(String::from_utf8(body).unwrap()).is_err() {
                return;
            }
        });
        Editor { to: child.stdin.take().unwrap(), child, from, seq: 0 }
    }

    /// Messages until one that contains `text`, which it gives.
    fn wait(&mut self, text: &str) -> String {
        let mut seen = String::new();
        loop {
            match self.from.recv_timeout(Duration::from_secs(60)) {
                Ok(message) if message.contains(text) => return message,
                Ok(message) => seen += &(message + "\n"),
                Err(_) => panic!("no message with {}; got:\n{}", text, seen),
            }
        }
    }

    fn ask(&mut self, command: &str, args: &str) -> String {
        self.seq += 1;
        let body = format!("{{\"seq\":{},\"type\":\"request\",\"command\":\"{}\",\"arguments\":{}}}", self.seq, command, args);
        write!(self.to, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        self.to.flush().unwrap();
        self.wait(&format!("\"request_seq\":{},", self.seq))
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn debugger_for_editors() {
    let dir = Folder::new("editor", PROGRAM);
    let path = dir.0.join("main.rat").to_string_lossy().replace(r"\\?\", "").replace('\\', "\\\\");
    let mut editor = Editor::new();
    editor.ask("initialize", "{\"adapterID\":\"rat\"}");
    assert!(editor.ask("launch", &format!("{{\"program\":\"{}\"}}", path)).contains("\"success\":true"));
    editor.wait("\"event\":\"initialized\"");
    let set = format!("{{\"source\":{{\"path\":\"{}\"}},\"breakpoints\":[{{\"line\":14}},{{\"line\":16}},{{\"line\":99}}]}}", path);
    let set = editor.ask("setBreakpoints", &set);
    assert!(set.contains("{\"verified\":true,\"line\":14},{\"verified\":true,\"line\":18}") && set.contains("{\"verified\":false,\"line\":99,"), "{}", set);
    editor.ask("configurationDone", "{}");
    assert!(editor.wait("\"event\":\"stopped\"").contains("\"reason\":\"breakpoint\""));
    editor.ask("continue", "{\"threadId\":1}");
    assert!(editor.wait("\"event\":\"stopped\"").contains("\"reason\":\"breakpoint\""));
    let stack = editor.ask("stackTrace", "{\"threadId\":1}");
    assert!(stack.contains("\"name\":\"total\"") && stack.contains("\"line\":14") && stack.contains("\"totalFrames\":3"), "{}", stack);
    let vars = editor.ask("variables", "{\"variablesReference\":1}");
    assert!(vars.contains("\"name\":\"i\",\"value\":\"Item(name='tea', price=1.5)\""), "{}", vars);
    assert!(editor.ask("evaluate", "{\"expression\":\"rate\",\"frameId\":1}").contains("\"result\":\"3\""));
    assert!(editor.ask("evaluate", "{\"expression\":\"1 + 1\",\"frameId\":1}").contains("Only names of variables"));
    editor.ask("stepIn", "{\"threadId\":1}");
    assert!(editor.wait("\"event\":\"stopped\"").contains("\"reason\":\"step\""));
    assert!(editor.ask("stackTrace", "{\"threadId\":1}").contains("\"name\":\"Item.cost\""));
    editor.ask("setBreakpoints", &format!("{{\"source\":{{\"path\":\"{}\"}},\"breakpoints\":[]}}", path));
    editor.ask("continue", "{\"threadId\":1}");
    assert!(editor.wait("\"event\":\"stopped\"").contains("\"reason\":\"exception\""));
    editor.ask("continue", "{\"threadId\":1}");
    editor.wait("IndexError: list index out of range");
    assert!(editor.wait("\"event\":\"exited\"").contains("\"exitCode\":1"));
    editor.wait("\"event\":\"terminated\"");
    editor.ask("disconnect", "{}");
}

/// Output that comes when the program has already ended is still shown before the end.
#[test]
#[cfg(unix)]
fn late_output() {
    let program = "import subprocess\nsubprocess.run([\"sh\", \"-c\", \"(sleep 0.3; echo late) &\"])\n";
    let dir = Folder::new("late", program);
    let mut editor = Editor::new();
    editor.ask("initialize", "{}");
    assert!(editor.ask("launch", &format!("{{\"program\":\"{}\"}}", dir.0.join("main.rat").display())).contains("\"success\":true"));
    editor.wait("\"event\":\"initialized\"");
    editor.ask("configurationDone", "{}");
    editor.wait("late");
    assert!(editor.wait("\"event\":\"exited\"").contains("\"exitCode\":0"));
    editor.wait("\"event\":\"terminated\"");
}

#[test]
fn an_error_in_the_program() {
    let dir = Folder::new("error", "x: int = \"a\"\n");
    let path = dir.0.join("main.rat").to_string_lossy().replace(r"\\?\", "").replace('\\', "\\\\");
    let mut editor = Editor::new();
    editor.ask("initialize", "{}");
    let answer = editor.ask("launch", &format!("{{\"program\":\"{}\"}}", path));
    assert!(answer.contains("\"success\":false") && answer.contains("The program has an error"), "{}", answer);
}
