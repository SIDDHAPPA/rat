# 13. Tools and Rust interop

## The `rat` command

| Command | What it does |
|---|---|
| `rat run file.rat [args...]` | compile and run |
| `rat build file.rat [-o out]` | make a native program |
| `rat debug file.rat [args...]` | run line by line and [look at the variables](guides/debugging.md) |
| `rat check file.rat` | look for errors, without compiling |
| `rat test [path]` | run tests |
| `rat fmt [--check] path...` | format files, or only check them |
| `rat emit file.rat` | print the Rust code that Rat makes |
| `rat new name` | make a folder with a new program |
| `rat add`, `remove`, `install`, `update` | [packages](guides/packages.md) |
| `rat lsp`, `rat dap` | start the language server or the debugger for editors |
| `rat --version`, `rat help` | |

`run`, `debug`, `build`, `check`, `test`, `emit` and `lsp` take the option `--big-ints` before the file, for [whole numbers of any size](library/numbers.md#whole-numbers-of-any-size): `rat run --big-ints file.rat`.

Compiled programs are kept in a cache folder: `~/.cache/rat` on Linux, `~/Library/Caches/rat` on macOS, `%LOCALAPPDATA%\rat` on Windows. Programs that weren't run for 30 days are removed. Set `RAT_CACHE_DIR` to use another folder.

## Tests

`rat test` looks for files called `test_*.rat` or `*_test.rat`, and runs every function in them whose name starts with `test_`. Such functions have no parameters, and can be `async`.

```python
# file: test_prices.rat
def with_tax(price: float) -> float:
    return price * 1.2


def test_with_tax():
    assert with_tax(10.0) == 12.0


def test_zero():
    assert with_tax(0.0) == 0.0, "nothing stays nothing"
```

```bash
rat test                    # this folder and the ones in it
rat test test_prices.rat    # one file
```

The exit status isn't 0 if a test failed, so it works in scripts and CI.

## Formatting

`rat fmt src` rewrites the files in a consistent style. `rat fmt --check src` changes nothing and fails if a file isn't formatted.

## Editors

For **VS Code** there is an extension with colours, errors while you type, completion, formatting, a run button and a debugger. It isn't in the Marketplace yet. Download [rat-vscode.vsix](https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-vscode.vsix), choose **Extensions: Install from VSIX...** in the Command Palette, and open the file.

**Other editors:** `rat lsp` speaks the Language Server Protocol over standard input and output. Set it as the server for `.rat` files in any editor that supports this. It gives errors while you type, types on hover, go to definition (also in other files), a list of symbols, completion, and hints for inferred types. `rat dap` speaks the Debug Adapter Protocol, for breakpoints and variables.

## Using Rust functions

`extern def` declares a Rust function with Rat types. `use` gives a Rust path a short name.

```python
use std::cmp::max as rust_max

extern def rust_max(a: int, b: int) -> int
extern def rust_min(a: int, b: int) -> int = "std::cmp::min"

print(rust_max(42, 17), rust_min(42, 17))
```

```text
42 17
```

| Rat | Rust |
|---|---|
| `int` | `i64` |
| `float` | `f64` |
| `bool` | `bool` |
| `str` | `String` |
| `list[T]` | `Vec<T>` |
| `T \| None` | `Option<T>` |

With `--big-ints`, Rust functions still get and give `i64`. A number that doesn't fit raises `OverflowError`.

## Using Rust crates

Name the crate in the program:

<!-- skip -->
```python
use my_crate = "1.0"
use my_local_crate = { path = "../my_local_crate" }

extern def triple_add(a: int, b: int) -> int = "my_local_crate::triple_add"
```

or in a `rat.toml` next to it:

```toml
[dependencies]
my_crate = "1.0"
my_local_crate = { path = "../my_local_crate" }
```

Programs with crates are built with `cargo`, which downloads them from crates.io the first time.

## How a program is compiled

```text
file.rat → modules → type check → Rust code → rustc -O → native program
```

`rat emit file.rat` shows the Rust code in the middle. Programs are compiled with optimization, and with checks for integer overflow.

Next: [Standard library](14-standard-library.md)
