# Changelog

## Unreleased

- `x: int` without a value gives a variable its type before it gets a value. Reading it too early is an error.
- `collections.abc` can be imported, for types such as `Callable`, `Iterator` and `Sequence`. Types can also be written with their module: `typing.Sequence[int]`.
- `itertools.permutations(items)` works without a length, and the length for `permutations`, `combinations` and `combinations_with_replacement` can be any number, also one from a variable.
- `", ".join(d)` and `a, b = d` work for a `deque` and other objects with an `__iter__`.
- `list`, `set`, `dict`, `tuple`, `deque`, `Counter` and `defaultdict` can be written without item types where the program shows what they hold, such as in `def positive(numbers: list) -> list:`.
- `a, b = (1, 2) if c else (3, 4)` works for new variables. Before, Rat stopped with an internal error.
- The same for reading a `defaultdict` in a global variable from a function, and for using a `range` in a variable more than once.

## 1.0.6

- The new module [`requests`](https://ratlang.github.io/library/requests.html) gets data from the internet, also over HTTPS. It works like the Python package: `requests.get(url, params={"page": 2}, timeout=10).json()`. There is a [guide](https://ratlang.github.io/guides/internet.html).
- The new type [`bytes`](https://ratlang.github.io/library/bytes.html) holds data that isn't text. Files can be opened with `"rb"` and `"wb"`.
- `requests` uploads files with `files=`, and `content` has an answer as `bytes`. The module `web` gets files from a form with `request.file("photo")`, and sends `bytes`.
- The new modules [`hashlib`](https://ratlang.github.io/library/hashlib.html), [`hmac`](https://ratlang.github.io/library/hmac.html) and [`base64`](https://ratlang.github.io/library/base64.html).
- The new module [`sqlite3`](https://ratlang.github.io/library/sqlite3.html) keeps data in a database. There is a [guide](https://ratlang.github.io/guides/database.html).
- The new module [`argparse`](https://ratlang.github.io/library/argparse.html) reads options and commands. Rat checks the names and types of the arguments before the program runs.
- The new module [`subprocess`](https://ratlang.github.io/library/subprocess.html) runs other programs.
- `person.name or "nobody"` works if `name` is a property that can be None.
- A loop can give its variable a value of fewer types than the variable has, such as an `int` for `int | str`.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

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
