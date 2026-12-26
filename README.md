# Rat

**Python syntax. Rust speed and safety.**

Rat is a programming language designed so anyone who knows Python can immediately write programs that compile to fast, memory-safe, zero-GC native binaries powered by Rust.

```python
from math import sqrt

class Point:
    x: float = 0.0
    y: float = 0.0

    def distance(self, other: Point) -> float:
        dx = self.x - other.x
        dy = self.y - other.y
        return sqrt(dx * dx + dy * dy)

    def translate(self, dx: float, dy: float):
        self.x += dx
        self.y += dy

    def __str__(self) -> str:
        return f"Point({self.x:.1f}, {self.y:.1f})"

def main():
    a = Point(0.0, 0.0)
    b = Point(x=3.0, y=4.0)
    print(f"a = {a}, b = {b}")
    print(f"distance = {a.distance(b):.2f}")
    a.translate(1.0, 2.0)
    print(f"moved a = {a}")
```

## How It Works

```text
  app.rat  ──►  Lexer  ──►  Parser  ──►  Type & Mode Checker  ──►  Rust Codegen  ──►  rustc -O  ──►  native binary
```

Rat compiles `.rat` source into clean, self-contained Rust code and builds it with `rustc --edition 2021 -O -C overflow-checks=on`.

- **Speed:** native machine code optimized by LLVM via `rustc`.
- **Safety:** Rust's type system, borrow checker, and overflow checks verify every program.
- **Ease of use:** Rat infers local types and parameter passing modes (`&T`, `&mut T`, owned) so you never write lifetimes, `&`, `mut`, or `.clone()`.
- **Friendly errors:** compile and runtime errors are reported in plain Rat terms pointing at your `.rat` file.

## Install

Requires Rust (`rustc` and `cargo` — install from [rustup.rs](https://rustup.rs)). The `rat` compiler itself has **zero external crate dependencies**.

```bash
git clone https://github.com/SIDDHAPPA/rat.git
cd rat
cargo install --path .
```

## Usage

```bash
rat run examples/hello.rat          # compile (cached) and run
rat build examples/fib.rat -o fib   # build a standalone native binary
rat emit examples/classes.rat       # inspect the generated Rust code
rat check examples/primes.rat       # type-check without compiling
rat --version
rat help
```

## Benchmark

Recursive `fib(35)` (`examples/fib.rat`), measured on this machine with `/usr/bin/time -p` (warmed binary vs Python 3.14.8):

| Runtime | Result | Real Time | User Time |
|---|---:|---:|---:|
| **Rat** (`rustc -O -C overflow-checks=on`) | `9227465` | `0.02s` | `0.02s` |
| **Python 3.14.8** | `9227465` | `0.50s` | `0.49s` |

## Quick Tour (Milestone 1)

- **Types:** `int` (`i64`), `float` (`f64`), `bool`, `str`, `None`, `list[T]`, `dict[K, V]`, `tuple[A, B, ...]`, classes (`List`/`Dict`/`Tuple` aliases accepted).
- **Control flow:** `if`/`elif`/`else`, `while`, `for`, `break`, `continue`, `pass`, `return`.
- **Functions:** inferred return types, default parameter values, keyword arguments, automatic `&T`/`&mut T`/owned parameter inference.
- **Classes:** typed fields with optional defaults, positional/keyword construction, `__init__`, `__str__`, inferred `&self` vs `&mut self` methods.
- **Expressions:** f-strings (`{expr}`, `{x:.2f}`, `{x:>10}`, `{x:<5}`, `{x:^7}`, `{{ }}`), slicing (`a[i:j:k]`), negative indexing, list comprehensions, tuple unpacking/swap (`a, b = b, a`), chained comparisons, right-associative `**`.
- **Builtins:** `print`, `len`, `range`, `str`, `int`, `float`, `bool`, `abs`, `min`, `max`, `sum`, `sorted`, `reversed`, `enumerate`, `zip`, `input`, `list`, `round`.
- **Methods:** common `list`, `str`, and `dict` methods.
- **Math:** `import math` / `from math import sqrt, floor, ceil, sin, cos, tan, log, exp, pow, pi, e, inf`.

## Friendly Diagnostics

```text
error: can't add `int` and `str`
  --> examples/bad.rat:3:13
   |
 3 |     total = n + "x"
   |             ^^^^^^^
   = help: convert with str(...)
```

Runtime errors print `RatError: ...` and exit with status `1` without Rust stack traces or internal file paths.

## Differences from Python

- **Static types:** every variable keeps one type; function parameters (except `self`) need type annotations. Local variable types, non-empty list/dict literals, and non-recursive return types are inferred.
- **Value semantics:** assigning or passing a `list`, `str`, `dict`, or object makes an independent copy. The exception is a function parameter mutated in place, which updates the caller's value just like Python.
- **Sorted dicts:** `dict` uses `BTreeMap`, so iteration order is sorted by key. Dict keys must be `int`, `str`, or `bool`.
- **Truthiness in conditions only:** `if`/`while`/`not` and `and`/`or` inside conditions support truthiness; `x = a or b` outside conditions requires `bool` operands.
- **Not in Milestone 1:** `try`/`except`/`raise`, `with`, `lambda`, `yield`, `async`/`await`, `global`, `is`, `Optional`, generics, inheritance, user modules, and importing arbitrary crates.

## Examples

- [`examples/hello.rat`](examples/hello.rat)
- [`examples/fib.rat`](examples/fib.rat)
- [`examples/classes.rat`](examples/classes.rat)
- [`examples/collections.rat`](examples/collections.rat)
- [`examples/primes.rat`](examples/primes.rat)
- [`examples/strings.rat`](examples/strings.rat)

## Roadmap

- **Milestone 2:** `Optional` / `None` narrowing, `try`/`except` compiled to `Result` & `?`, generics, traits expressed as Python-style protocols, class inheritance, user modules.
- **Milestone 3:** direct Rust crate imports (`use`) via Cargo integration, move inference to eliminate unnecessary clones, runtime errors mapped back to Rat line numbers, threads & `async`/`await`, and an LSP server.

## License

MIT — Copyright (c) 2026 Siddhappa
