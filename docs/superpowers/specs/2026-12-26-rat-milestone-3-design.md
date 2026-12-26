# Rat Language Design — Milestone 3

## Goals
Bring Rat closer to full Rust capabilities while keeping Python-like readability and zero external dependencies in the `rat` compiler itself:
1. Runtime errors mapped back to exact `.rat` file and line numbers.
2. Static move inference to eliminate unnecessary `.clone()` calls.
3. Python-style protocols (`Protocol`) and generic classes/methods.
4. Threads (`spawn`, `Mutex[T]`, `sleep_ms`) and `async def` / `await` / `gather`.
5. Direct Rust stdlib and Cargo crate imports (`use`, `extern def`, `rat.toml`).
6. A built-in zero-dependency LSP server (`rat lsp`) over stdio.

## Phase A — Runtime Error Location Mapping
- Track `(file: &'static str, line: u32)` in a thread-local `RAT_LOC` inside the embedded prelude.
- Emit `rat_set_loc(file, line)` whenever codegen emits a statement on a new source location (using `SourceMap`).
- Capture `(file, line)` into `RatException` at raise/panic conversion time and preserve it across bare re-`raise`.
- Print `  --> file:line` below `RatError: Kind: msg` when location info is present.

## Phase B — Move Inference
- Backward liveness dataflow analysis (`src/check/moves.rs`) runs per function/method/toplevel after parameter mode inference.
- Candidate variables: non-Copy locals and `ParamMode::Owned` params (excluding `self`, narrowed nodes, and any variable referenced inside a `try` block because `catch_unwind` closures capture hoisted locals by `&mut`).
- When a candidate variable is dead after a statement and appears as a single owned-value read inside that statement (not as the base of `.field`, `[idx]`, or slicing), mark its `NodeId` in `Typed.moved_nodes` so codegen emits `x` instead of `(x).clone()`.

## Phase C — Protocols (Traits) and Generic Classes / Methods
- `...` lexes as `TokenKind::Ellipsis` and parses as a bare stub statement (`StmtKind::Pass`).
- `TypeParam { name, bound: Option<(String, Span)>, span }` supports bounded generics on both `def` and `class`.
- Rust std prelude type names (`Box`, `Option`, `Result`, `Vec`, `String`, etc.) are escaped in `escape_rust_type_name` to `Rat_<Name>`, and internal boxing uses `std::boxed::Box`.
- `class P(Protocol):` defines a structural protocol (methods only). Both implicit structural conformance and explicit `class C(P):` are supported. Codegen emits `P_Trait` and a flat enum `PProtoDyn`.
- Generic classes (`class Box[T]:`) and generic methods (`def map_to[U](self, ...)`) are supported with both inferred and explicit instantiation (`Box[int](42)`). Inheritance with generic classes is deferred.

## Phase D — Threads and `async` / `await`
- `async def f(...) -> R:` returns `Task[R]` (backed by `RatTask<R>` using `Arc<Mutex<Option<RatTaskInner<R>>>>`).
- `await expr` lowers to `.await` inside `async def` and `.wait()` inside synchronous functions.
- `spawn(fn, args...)` launches an OS thread returning `Task[R]`, propagating exceptions on `.join()` / `await`.
- `gather(tasks)` awaits `list[Task[T]]` and returns `list[T]`.
- `Mutex[T]` wraps `Arc<Mutex<T>>` with `.get()` and `.set(v)`. `sleep_ms(ms)` sleeps the current thread.

## Phase E — Direct Rust Imports & Cargo Integration
- `use std::path::Item [as alias]` and `use crate = "ver"` / `use crate = { path = "..." }` plus `extern def name(...) -> Ret [= "rust::path"]`.
- Optional `rat.toml` `[dependencies]` in the entry file's directory merges into `crate_deps`.
- Single-file / stdlib-only programs continue using the fast `rustc` cache; programs with Cargo crate dependencies generate a temporary Cargo crate (using `--offline` when all deps are local paths) and compile with `cargo build --release`.

## Phase F — Built-in LSP Server (`rat lsp`)
- Zero-dependency JSON parser/serializer and `Content-Length` stdio framing in `src/lsp.rs`.
- Capabilities: `textDocumentSync` (Full) publishing diagnostics, `hover`, `definition`, and `documentSymbol`.
