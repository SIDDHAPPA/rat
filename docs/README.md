# The Rat language guide

Rat is a compiled programming language with Python's syntax. It checks the types of your program before it runs, then turns it into a native binary through Rust. You write no memory management, and there is no garbage collector.

New to Rat? Read pages 1 to 5 in order. If you know Python, start with [Differences from Python](15-differences-from-python.md).

## Learn

1. [Getting started](01-getting-started.md): install Rat, run a first program, where a program starts
2. [Values, variables and operators](02-basics.md): numbers, text, booleans, printing and input
3. [Control flow](03-control-flow.md): `if`, loops, `with`
4. [Functions](04-functions.md): parameters, lambdas, decorators, generators
5. [Lists, dicts, sets and tuples](05-collections.md): and slices, sorting and comprehensions
6. [Text](06-text.md): string methods, f-strings and number formats
7. [Classes](07-classes.md): fields, methods, inheritance, properties, dataclasses
8. [Enums and `match`](08-enums-and-match.md)
9. [Types](09-types.md): `None`, unions, aliases, generics and protocols
10. [Errors and exceptions](10-errors.md)
11. [Modules and files](11-modules-and-files.md)
12. [Threads and `async`](12-concurrency.md)

## Look up

- [13. Tools and Rust interop](13-tools-and-rust.md): the `rat` command, tests, formatting, editor support, Rust crates
- [14. Standard library](14-standard-library.md)
- [15. Differences from Python](15-differences-from-python.md): and how objects are copied and shared
- [16. Language reference](16-reference.md): keywords, operators, built-in functions, exceptions, common compile errors

## About the examples

Every program in this guide that is followed by its output is a complete program. Save it as `example.rat` and run it with `rat run example.rat`. [`check_examples.py`](check_examples.py) runs them all and compares the output, so the guide stays true to the language:

```bash
cargo build --release
python3 docs/check_examples.py
```
