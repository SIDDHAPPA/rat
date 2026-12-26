# Rat Milestone 1 Implementation Plan

**Goal:** Build the `rat` compiler CLI (`rat run`, `rat build`, `rat emit`, `rat check`) transpiling Python-like `.rat` programs to safe, fast native Rust with zero external crate dependencies.

**Architecture:** `.rat` → lexer → parser (AST with `NodeId`/`Span`) → checker (type inference, param modes, definite assignment) → codegen (single Rust file with embedded prelude) → `rustc --edition 2021 -O -C overflow-checks=on` with temp-dir caching.

**Tech Stack:** Rust 2021 edition, `rustc`/`cargo` stdlib only.

**Spec:** `docs/superpowers/specs/2026-12-26-rat-language-design.md`

## Tasks
- [x] 1. Scaffold repo, Cargo.toml, docs, and `diagnostics.rs` with render unit test.
- [x] 2. Implement lexer (INDENT/DEDENT, strings, f-strings, numbers, keywords) with unit tests.
- [x] 3. Implement AST and Pratt parser with unit tests and reserved-keyword errors.
- [x] 4. End-to-end thin slice (checker, codegen, prelude, driver, CLI) with `hello`, `arith`, `fib`, `loops`.
- [x] 5. Widen features: lists, strs, dicts, tuples, classes, param modes, truthiness, math, enumerate/zip, defaults/kwargs, entry forms.
- [x] 6. Compile-time and runtime error test suites.
- [x] 7. Six examples, README, and real `fib(32)` benchmark vs Python.
- [x] 8. Full test/clippy/release verification and push to GitHub.
