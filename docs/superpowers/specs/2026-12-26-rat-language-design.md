# Rat Language Design (Milestone 1)

## Intent and Why
Rat is a programming language that combines Python's approachable, indentation-based syntax with Rust's native execution speed, memory safety, and zero-GC guarantees. Any Python developer should be able to read and write Rat immediately while producing fast, safe native binaries.

## Goals
- Python-like syntax: indentation blocks, `def`, `class`, f-strings, list comprehensions, slicing, negative indexing, `if`/`elif`/`else`/`while`/`for`.
- Rust-grade speed and safety by compiling Rat source into clean, self-contained Rust and compiling with `rustc -O`.
- Zero-boilerplate ownership ergonomics: infer parameter passing modes (`&T`, `&mut T`, owned) and local types so Python users do not write lifetimes, `&`, or `.clone()`.
- Friendly Rat-native compile and runtime diagnostics pointing at Rat source lines, without leaking Rust jargon.
- Zero external crate dependencies for the compiler itself.

## Non-Goals (Milestone 1)
- Full dynamic Python semantics (`eval`, monkey-patching, heterogeneous variables).
- Complete feature parity with Rust (traits, lifetimes, generics, crates.io imports come in later milestones).
- Line-mapped runtime stack traces pointing to Rat lines (planned for M3).

## Anti-Goals
- Slow bytecode interpretation as the primary execution model.
- Exposing raw `rustc` borrow-checker errors or Rust paths to users.

## Approaches Considered
1. **Option A — Transpile Rat to Rust, compile with `rustc` (Chosen).**
   - *Pros:* Exact Rust speed, real borrow-checker safety, direct path to using crates.io in later milestones, fast to deliver a working compiler.
   - *Cons:* Must translate/prevent Rust errors so users see friendly Rat diagnostics; adds `rustc` compile latency (mitigated by content-hash caching).
2. **Option B — Custom compiler backend (LLVM/Cranelift + custom borrow checker).**
   - *Pros:* Total control over codegen and compile times.
   - *Cons:* Years of work before matching Rust's optimizer and safety guarantees.
3. **Option C — Tree-walk or bytecode interpreter in Rust.**
   - *Pros:* Very quick to implement.
   - *Cons:* 10–50× slower than native Rust, directly contradicting the core goal.

## Milestone 1 Language Spec
- **Types:** `int` (`i64`), `float` (`f64`), `bool`, `str` (`String`), `None` (`()`), `list[T]` (`Vec<T>`), `dict[K, V]` (`BTreeMap<K, V>`), `tuple[A, B, ...]` (`(A, B, ...)`), `ClassName` (`struct`). Dict keys must be `int`, `str`, or `bool` and iterate in sorted key order. `List`, `Dict`, `Tuple` aliases are accepted; `from typing import ...` is ignored.
- **Statements:** `def` (default params, keyword args), `class`, `return`, `if`/`elif`/`else`, `while`, `for`, `break`, `continue`, `pass`, assignment, augmented assignment (`+= -= *= /= //= %=`), tuple unpacking, expression statements, docstrings (ignored), `import math` / `from math import ...`, `if __name__ == "__main__":` (always true).
- **Expressions:** literals, f-strings (`{expr}`, `{x:.2f}`, `{x:>10}`, `{x:<5}`, `{x:^7}`, `{{`/`}}`), lists, dicts, tuples, list comprehensions with optional `if`, indexing (negative allowed), slicing `a[i:j:k]`, attribute access, calls, full Python operator precedence including chained comparisons and right-associative `**`.
- **Python semantics:** int `/` int → float; floor `//` and `%` toward −∞; `**` on ints errors on negative exponents; int/float mixing promotes to float; `str * int`, `list * int`, `list + list`, `str + str`; truthiness allowed in conditions only.
- **Classes:** typed fields at top of body (optional defaults), positional or keyword construction, optional `__init__` and `__str__`, derive `Clone, Debug, PartialEq, Default`. No inheritance or recursive value fields in M1.
- **Value semantics:** assignment and passing clone non-Copy values (`str`, `list`, `dict`, objects) except when a function parameter is mutated in place (inferred `&mut T`), in which case the caller observes the mutation as in Python.
- **Builtins:** `print`, `len`, `range`, `str`, `int`, `float`, `bool`, `abs`, `min`, `max`, `sum`, `sorted`, `reversed`, `enumerate`, `zip`, `input`, `list`, `round`; list/str/dict methods; `math` module (`sqrt floor ceil sin cos tan log exp pow pi e inf`).
- **Deferred (explicit errors in M1):** `try`/`except`/`raise`, `with`, `lambda`, `yield`, `async`/`await`, `global`, `is`, Optional types, generics, inheritance, user modules, arbitrary Rust crates.

## Architecture
`.rat` → Lexer (INDENT/DEDENT) → Pratt Parser (AST with `NodeId` & `Span`) → Checker (collect, Hindley–Milner-lite unification, parameter mutation mode fixpoint, definite assignment) → Codegen (single self-contained Rust file with embedded prelude) → `rustc --edition 2021 -O -C overflow-checks=on` (cached in temp dir).

## Decisions Left to Builder
- Internal AST/IR representation details and temp-variable naming counters.
- Exact wording of help hints where not pinned by tests.
- Benchmark input size tuning if `fib(32)` finishes too quickly or slowly.
