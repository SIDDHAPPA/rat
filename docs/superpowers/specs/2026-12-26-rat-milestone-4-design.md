# Rat Language Design — Milestone 4

## Goals
Round out Rat into a practical, batteries-included, Python-friendly systems language while keeping `[dependencies]` in `Cargo.toml` completely empty:
1. Algebraic enums (`Enum`) and Python 3.10-style exhaustive `match` / `case` pattern matching.
2. First-class functions, closures (`Callable[[A, ...], R]`), `lambda`, `map`, and `filter`.
3. `set[T]`, set literals/comprehensions, tuple keys for `dict`/`set`, and `del` on `list`/`dict` indexing.
4. Context managers (`with`), `File`/`open`, `OSError`/`IOError`/`FileNotFoundError`, and built-in `sys`/`os` modules.
5. Developer toolchain: `rat test`, `rat fmt [--check]`, and LSP `completion` + `inlayHint`.

## Phase A — Algebraic Enums & Exhaustive Pattern Matching
- `class Shape(Enum):` (and generic `class Maybe[T](Enum):`) supports unit variants (`Empty`, `Red = 1`), named payload variants (`Circle(r: float)`), positional payload variants (`Num(int)`), recursive enums (auto-boxed whenever a field type is `Type::Enum(_, _)`), and enum methods (no `async def` or `__init__`).
- Soft keywords `match` / `case` (keeping `match` usable as an ordinary identifier outside `match <expr>:` headers) support wildcard (`_`), binding (`x`), literal (`int`, `float`, `str`, `bool`, `None`), tuple, `|`, variant (`Shape.Circle(r)` / `Shape.Rect(w=w, h=h)` / `Shape.Empty`), class (`Point(x, y)`), and `if` guard patterns.
- Compile-time exhaustiveness checking enforces that `bool`, `Optional`, `Enum`, and other types have unguarded covering arms.

## Phase B — First-Class Functions & Closures
- `RatFn<Args, R>` wraps `Option<Arc<dyn Fn(Args) -> R + Send + Sync>>` for `Clone`, `Default`, `PartialEq`, `PartialOrd`, `Debug`, and `RatShow`.
- `Callable[[A, ...], R]` type annotations (`Type::Fn`), `lambda x, y: expr` (plus optional parenthesized typed params and 0-arg `lambda: expr`), top-level non-generic functions as values, lexical value capture (no capturing `self`), and built-ins `map`/`filter`.

## Phase C — `set[T]`, Tuple Keys & `del`
- `Type::Set(T)` lowered to `std::collections::BTreeSet<T>` with set literals `{1, 2, 3}`, set comprehensions `{e for x in it if c}`, `set()`, operators (`|`, `&`, `-`, `^`, subset/superset comparisons), and methods (`add`, `remove`, `discard`, `pop`, `clear`, `copy`, `union`, `intersection`, `difference`, `issubset`, `issuperset`).
- Non-empty tuples of valid key types (e.g. `tuple[int, int]`) are allowed as `dict` and `set` keys.
- `del xs[i]` and `del d[k]` delete from lists (with negative index support and `IndexError`) and dicts (raising `KeyError` if missing).

## Phase D — Context Managers & File / System I/O
- `with expr [as v]:` (multi-item `with` desugars into nested nodes) works on `File` and user classes defining `__enter__(self) -> T` and `__exit__(self)`, guaranteeing cleanup via `catch_unwind` even when exceptions or early returns occur.
- Built-in `open(path, mode="r") -> File` and `File` methods (`read`, `readlines`, `readline`, `write`, `close`, line iteration).
- Built-in exceptions `OSError`, `IOError`, `FileNotFoundError`.
- Built-in modules `sys` (`argv`, `exit`) and `os` (`getenv`, `exists`, `read_text`, `write_text`, `remove`, `listdir`).

## Phase E — Developer Toolchain
- `rat test [path]` discovers `test_*.rat` / `*_test.rat` files and runs all top-level zero-arg sync `def test_*()` functions inside `catch_unwind` with a summary and exit code.
- `rat fmt [--check] <path...>` normalizes indentation (tabs to 4 spaces), trailing whitespace, blank lines (including 2 blank lines before top-level defs/classes), and trailing newline while preserving strings and comments verbatim.
- `rat lsp` adds `textDocument/completion` (dot-member and scope completions) and `textDocument/inlayHint` (local variable and unannotated return type hints).

## Phase F — Examples, Clippy Cleanup & Verification
- Showcase examples (`examples/enums_match.rat`, `examples/closures.rat`, `examples/sets_and_files.rat`).
- Zero-warning `cargo clippy --all-targets -- -D warnings`, updated `README.md`, release build, and full verification.
