# subprocess

Runs other programs, and reads what they print.

> **Note:** this needs a version of Rat newer than 1.0.5. `rat --version` shows yours.

```python
import subprocess

result = subprocess.run(["echo", "hello"], capture_output=True, text=True)
print(result.returncode, result.stdout.strip())
```

```text
0 hello
```

The command is a list: the program, then its arguments. Spaces and quotes in them need no care. With `shell=True`, it is one text for the shell, so `|` and `*` work. Never put text from somebody else into such a command.

### `run(args, ...) -> CompletedProcess`

Runs a command and waits for its end. The other arguments are given by name:

| | |
|---|---|
| `capture_output=True` | keep what it prints, instead of showing it |
| `text=True` | give text; without it, `stdout` and `stderr` are [`bytes`](bytes.md) |
| `check=True` | raise `CalledProcessError` if the status isn't 0 |
| `timeout=10` | stop it after so many seconds, and raise `TimeoutExpired` |
| `input="..."` | what the program reads as its input |
| `cwd="folder"` | the folder to run it in |
| `env={...}` | the environment, instead of the one of your program |
| `shell=True` | the command is a text for the shell |
| `encoding`, `errors` | how text is read, such as `encoding="latin-1"` |
| `stdin`, `stdout`, `stderr` | an open file, `subprocess.PIPE` or `subprocess.DEVNULL` (nowhere); `stderr=subprocess.STDOUT` puts both outputs together |

The result has `returncode`, `stdout`, `stderr`, `args` and `check_returncode()`.

```python
import subprocess

try:
    subprocess.run("echo no such thing >&2; exit 3", shell=True, check=True, capture_output=True, text=True)
except subprocess.CalledProcessError as e:
    print("status", e.returncode, "and", e.stderr.strip())
try:
    subprocess.run(["no-such-program"])
except FileNotFoundError:
    print("not installed")
```

```text
status 3 and no such thing
not installed
```

### `check_output(args, ...) -> str`

Runs a command and gives its output: `bytes`, or a `str` with `text=True`. Raises `CalledProcessError` if the status isn't 0.

### `call(args, ...) -> int`, `check_call(args, ...) -> int`

Run a command, show its output, and give its status. `check_call` raises `CalledProcessError` if it isn't 0.

### `getoutput(cmd: str) -> str`, `getstatusoutput(cmd: str) -> tuple[int, str]`

Run a text in the shell, and give all that it prints, without the last line end.

## Popen

`Popen(args, ...)` starts a program and goes on at once. It takes the same arguments as `run`, apart from `input`, `timeout`, `check` and `capture_output`.

```python
import subprocess

p = subprocess.Popen(["sort"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
out, _ = p.communicate("pear\napple\n")
print(out.split(), p.returncode)

with subprocess.Popen(["echo", "one line"], stdout=subprocess.PIPE, text=True) as p:
    for line in p.stdout:
        print("got", line.rstrip())
```

```text
['apple', 'pear'] 0
got one line
```

| | |
|---|---|
| `communicate(input=None, timeout=None)` | sends the input, reads everything, waits, and gives `(stdout, stderr)` |
| `wait(timeout=None) -> int` | waits for the end, and gives the status |
| `poll() -> int \| None` | the status, or None while it runs |
| `terminate()`, `kill()` | ask it to stop, or stop it at once |
| `send_signal(number: int)` | sends a signal |
| `stdin`, `stdout`, `stderr` | the files for each `subprocess.PIPE` |
| `pid: int`, `returncode: int \| None`, `args` | about the program |

If you read `stdout` and write `stdin` yourself, both programs can end up waiting for each other. `communicate` avoids this.

## Exceptions

`CalledProcessError` has `returncode`, `cmd`, `stdout` (also called `output`) and `stderr`. `TimeoutExpired` has `cmd`, `timeout`, and what was printed so far, as `bytes`. Both are a `SubprocessError`. On a Mac and on Linux, a negative status means that a signal ended the program.

## Good to know

- **`text=` decides the type** of the output, so it has to be `True` or `False`, not a variable.
- **Capture what you read.** `result.stdout` raises `TypeError` if it wasn't captured. In Python, it is None.
- **`e.stderr` can be None** if any command in your program is checked without capturing its errors, for example by `check_output`. Then write `e.stderr or ""`.
- **Windows:** commands of the shell such as `dir` and `echo` need `shell=True`.

## Not included

`preexec_fn`, `pass_fds`, `creationflags`, and the modules `shlex` and `signal`.
