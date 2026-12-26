# Rat Language Design — Milestone 2

## Scope Decisions
- **Protocols/traits and generic classes** move to Milestone 3. Milestone 2 adds **generic functions** only.
- **Exceptions use Rust unwinding** (`catch_unwind` / `resume_unwind`) rather than `Result` rewriting. This has zero cost when no exception is raised and lets built-in runtime errors (`IndexError`, `ZeroDivisionError`, `ValueError`, `OverflowError`, `KeyError`) be caught with `except`, matching Python expectations.

## Phase A — Optional Types and `None` Narrowing
- Syntax: `T | None`, `None | T`, and `Optional[T]` all resolve to `Type::Optional(T)`. Other unions are rejected.
- `is None` / `is not None` are valid comparison operators; using `is` with anything other than `None` is a parse error, and using it on a non-Optional left operand is a type error.
- Rust representation: `Option<T>`, except `Option<Box<C>>` for class inner types so recursive classes (linked lists, trees) work naturally.
- Flow-sensitive narrowing tracks locals and parameters (not attributes) through `if`/`elif`/`else`, `while`, `and`/`or`/`not`, and early-exit guards (`return`/`raise`/`break`/`continue`).
- `dict.get(k)` with no default returns `V | None`.
- Type errors involving an Optional operand suggest checking `if x is not None:` first.

## Phase B — Exceptions
- Syntax: `try`/`except`/`else`/`finally`, `except T`, `except (A, B)`, `as e`, bare `except:`, `raise`, `raise Exc(msg)`, bare `raise` inside `except`, and `assert cond, msg?`.
- Built-in hierarchy: `Exception`, `ArithmeticError` (`ZeroDivisionError`, `OverflowError`), `LookupError` (`IndexError`, `KeyError`), `ValueError`, `TypeError`, `RuntimeError`, `AssertionError`, `NotImplementedError`.
- User exception classes (`class MyError(Exception): pass`) inherit exception matching without fields or methods in M2.
- Control flow (`return`, `break`, `continue`) inside `try`/`except`/`else` propagates through `RatFlow<R>` after running `finally`. `return`/`break`/`continue` inside `finally` is rejected in M2.
- Uncaught exceptions print `RatError: Kind: msg` (or `RatError: Kind` when `msg` is empty) and exit with status `1`.

## Phase C — Class Inheritance and Polymorphism
- Single inheritance: `class Dog(Animal):`. Base classes must exist, cannot be built-in types, and cannot form cycles.
- Desugaring pass (`src/inherit.rs`) flattens inherited fields and clones inherited methods with fresh `NodeId`s. `super().m(args)` rewrites to a cloned parent helper method `__rat_super_<Parent>_m`.
- Overrides must match the parent method's parameter and return types.
- Subtype compatibility: a subclass value is accepted where a base class is expected, while containers (`list[T]`, `dict[K, V]`) remain invariant.
- Codegen represents any class with subclasses as a flat enum `{C}Dyn` with `From` impls and dynamic dispatch methods, enabling polymorphic lists, method dispatch, field access, and `isinstance(x, ClassName)`.

## Phase D — Generic Functions
- Syntax: `def name[T, U](...) -> ...:`. (Generic methods and generic classes are deferred to M3.)
- Type parameters (`Type::Param`) are opaque inside the body: allowed for assignment, passing, returning, containers, comparisons (`==`, `!=`, `<`, `<=`, `>`, `>=`), `in`, printing/`str`/f-strings, and `sorted`/`min`/`max` on `list[T]`.
- Instantiated at each call site with fresh type variables; emitted in Rust with trait bounds `Clone + Default + PartialEq + PartialOrd + RatShow + std::fmt::Debug`.

## Phase E — Multi-File User Modules
- `Span` carries a `file: u32` index backed by `SourceMap` so diagnostics point to the exact file, line, and column.
- `import m [as a]` and `from m import x [as y]` resolve `<dir>/m.rat` (dotted paths map to subdirectories). `math` and `typing` remain built in.
- Modules may contain `def`, `class`, and `import` only in M2. Top-level names are mangled to `m__N` in the merged program and unmangled to `m.N` in diagnostics and `RatShow` output.
- Public API adds `compile_project(main_src, main_path)` and `render_with(diag, source_map)`.
