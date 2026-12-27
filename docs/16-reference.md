# 16. Language reference

## Keywords

`and` `as` `assert` `async` `await` `break` `class` `continue` `def` `del` `elif` `else` `except` `extern` `False` `finally` `for` `from` `global` `if` `import` `in` `is` `lambda` `None` `nonlocal` `not` `or` `pass` `raise` `return` `True` `try` `use` `while` `with` `yield`

`match`, `case` and `type` have a meaning only at the start of a statement.

## Operators

From the ones that bind most to the ones that bind least:

| Operators | Meaning |
|---|---|
| `(...)` `[...]` `{...}` | brackets, lists, dicts, sets |
| `x[i]` `x[a:b]` `f(x)` `x.name` | index, slice, call, attribute |
| `await x` | |
| `**` | power, from right to left |
| `+x` `-x` `~x` | sign, flip bits |
| `*` `/` `//` `%` | |
| `+` `-` | |
| `<<` `>>` | shift bits |
| `&` | bits, or set intersection |
| `^` | bits, or set difference both ways |
| `\|` | bits, set union, dict merge |
| `in` `not in` `is` `is not` `<` `<=` `>` `>=` `!=` `==` | comparing; can be chained |
| `not x` | |
| `and` | |
| `or` | |
| `a if c else b` | |
| `lambda` | |
| `:=` | |

Assignments: `=` `+=` `-=` `*=` `/=` `//=` `%=` `**=` `&=` `|=` `^=` `<<=` `>>=`

```python
print(2 + 3 * 4, (2 + 3) * 4, 2 ** 3 ** 2, -2 ** 2)
print(not 1 == 2, 1 < 2 < 3, 6 & 3 == 2)
```

```text
14 20 512 -4
True True True
```

## Statements

| Statement | Page |
|---|---|
| `x = v`, `x: T = v`, `a, b = v`, `x += v` | [Values, variables and operators](02-basics.md) |
| `if` `for` `while` `with` `break` `continue` `pass` `del` `assert` | [Control flow](03-control-flow.md) |
| `def` `return` `yield` `global` `nonlocal`, `@decorator` | [Functions](04-functions.md) |
| `class` | [Classes](07-classes.md) |
| `match` | [Enums and `match`](08-enums-and-match.md) |
| `type X = ...` | [Types](09-types.md) |
| `try` `raise` | [Errors and exceptions](10-errors.md) |
| `import` `from` | [Modules and files](11-modules-and-files.md) |
| `async def` | [Threads and `async`](12-concurrency.md) |
| `use` `extern def` | [Tools and Rust interop](13-tools-and-rust.md) |

## Look up more

- [Built-in functions](library/functions.md)
- [All exceptions](library/exceptions.md)
- [Compile errors](compile-errors.md), and how to fix them
