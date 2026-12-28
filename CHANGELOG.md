# Changelog

## Unreleased

- The new module [`requests`](https://ratlang.github.io/library/requests.html) gets data from the internet, also over HTTPS. It works like the Python package: `requests.get(url, params={"page": 2}, timeout=10).json()`. There is a [guide](https://ratlang.github.io/guides/internet.html).

## 1.0.5

- The new module [`web`](https://ratlang.github.io/library/web.html) is a small web server: `serve(handle, port=8000)`. It has forms, files and redirects, and there is a [guide](https://ratlang.github.io/guides/web.html).
- `rat test` runs the top level of a test file before its tests, as Python does. Before, only variables with a constant value could be used.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.4

- Variables that functions share, such as those at the top level or of the function around an inner one, are up to about three times as fast while a program has one thread.
- `json.loads` is faster if a value can have several types, such as `int | str`.
- If a name such as `deque`, `sqrt` or `json` isn't known, the message says which import is missing.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.3

- Rat runs on Windows, with its own download for Intel and AMD computers. `os.path`, `pathlib` and `glob` handle Windows paths as Python does, and `rat build` makes an `.exe`.
- Texts over several lines no longer contain `\r` when the file has Windows line ends. `rat fmt` keeps such line ends.
- `glob.glob` finds names that start with a dot only if the pattern starts with a dot, as in Python.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.2

- `math.log(x, base)`, and `math.prod` for floats.
- `f"{x=}"` shows the code and its value.
- `@lru_cache(maxsize=...)` forgets the results that weren't used for the longest time. Without `maxsize`, it keeps 128 results, as in Python. `@cache` keeps all.
- `for line in file` reads one line at a time instead of the whole file, and `break` leaves the rest of the file to be read.
- Adding or removing items of a dict or set while a loop goes over it raises a `RuntimeError`, as in Python.
- The [website](https://ratlang.github.io/) has a new design, how-to guides, and a page for every module.
- The VS Code extension opens the install page at its new address.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.1

- A VS Code extension, with colours, live errors, completion, formatting and a run button. Download `rat-vscode.vsix` below, and see [how to install it](https://ratlang.github.io/13-tools-and-rust.html#editors).
- `rat lsp` completes names on lines that aren't finished, and the members of imported modules.
- `rat lsp` shows imported functions by their own names.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.0

The first release of Rat, a compiled language with Python's syntax. Rat checks the types of your program before it runs, then turns it into a native program through Rust.

**Language:** functions, closures, decorators and generators; classes with inheritance, properties and dataclasses; enums that carry data, and `match`; generics and protocols; unions and `None` checks; exceptions; modules; threads and `async`; Rust functions and crates.

**Standard library:** parts of 24 of Python's modules, such as `math`, `json`, `re`, `datetime`, `collections`, `itertools` and `pathlib`.

**Tools:** `rat run`, `build`, `check`, `test`, `fmt`, `emit`, and a language server for editors.

**Speed:** 3 to 59 times as fast as Python in the ten [benchmark programs](https://github.com/SIDDHAPPA/rat/tree/main/benchmarks), measured on an Apple M5.

### Install

Rat needs [Rust](https://rustup.rs). Then see the [install steps](https://ratlang.github.io/01-getting-started.html). There are programs for Macs with Apple silicon (`macos-arm64`), and for Linux on Intel or AMD (`linux-x64`) and ARM (`linux-arm64`). On a Mac with an Intel processor, build Rat yourself.

### Good to know

- Rat is its own language, and not every Python program runs in it. See the [differences from Python](https://ratlang.github.io/15-differences-from-python.html).
- Python packages, such as `numpy`, don't work in Rat.
- There is no ready-made program for Windows, and Rat isn't tested there.

Found a problem? Please [report it](https://github.com/SIDDHAPPA/rat/issues) with your program.
