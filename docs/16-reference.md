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

## Built-in functions

| Function | Gives |
|---|---|
| `abs(x)` | the size of a number |
| `all(xs)`, `any(xs)` | are all, or is any, of them true? |
| `bin(n)`, `oct(n)`, `hex(n)` | a number as text in base 2, 8 or 16 |
| `bool(x)`, `int(x)`, `float(x)`, `str(x)` | the value as another type |
| `chr(n)`, `ord(c)` | a character from its number, and back |
| `dict(pairs)`, `list(xs)`, `set(xs)` | a new collection |
| `divmod(a, b)` | `(a // b, a % b)` |
| `enumerate(xs, start=0)` | pairs of number and item |
| `filter(f, xs)`, `map(f, xs)` | a list |
| `format(x, spec)` | `x` as text, as in an f-string |
| `gather(tasks)` | the results of `async` calls |
| `hash(x)` | a number for a value; differs in each run |
| `input(prompt="")` | a line of input |
| `isinstance(x, T)` | is `x` a `T`? |
| `iter(xs)`, `next(it)`, `next(it, default)` | step through values by hand |
| `len(x)` | the number of items |
| `max(xs)`, `min(xs)` | also `max(a, b, ...)` and `key=` |
| `Mutex(x)` | a value that threads can share |
| `open(path, mode="r")` | a file |
| `pow(a, b)`, `pow(a, b, mod)` | a power |
| `print(..., sep=" ", end="\n", file=f)` | `None` |
| `range(stop)`, `range(start, stop, step)` | numbers |
| `repr(x)` | text as you would write it in a program |
| `reversed(xs)`, `sorted(xs, key=, reverse=)` | a list of the items in another order |
| `round(x)`, `round(x, digits)` | halves go to the even number |
| `sleep_ms(ms)` | waits |
| `spawn(f, args...)` | a `Task` |
| `sum(xs, start=0)` | |
| `type(x).__name__` | the name of the type of `x` |
| `zip(a, b, ...)` | tuples of items at the same position |

## Exceptions

They form a tree. `except LookupError:` also catches a `KeyError`.

```text
BaseException
├── KeyboardInterrupt
└── Exception
    ├── ArithmeticError: ZeroDivisionError, OverflowError, FloatingPointError
    ├── AssertionError, AttributeError, BufferError, EOFError, MemoryError
    ├── ImportError: ModuleNotFoundError
    ├── LookupError: IndexError, KeyError
    ├── NameError: UnboundLocalError
    ├── OSError: FileNotFoundError, FileExistsError, PermissionError, IsADirectoryError,
    │            NotADirectoryError, TimeoutError, InterruptedError, BlockingIOError
    │   └── ConnectionError: BrokenPipeError, ConnectionAbortedError, ConnectionRefusedError,
    │                        ConnectionResetError
    ├── RuntimeError: NotImplementedError, RecursionError
    ├── StopIteration, SyntaxError, SystemError, TypeError
    ├── ValueError: UnicodeError
    └── Warning: DeprecationWarning, RuntimeWarning, UserWarning
```

## Common compile errors

| Message | What to do |
|---|---|
| ``parameter `x` needs a type`` | write `x: int`, or the type it has |
| `` `x` was int, now str`` | use a second variable, or a union type: `x: int \| str = 1` |
| `` `x` might not be set here`` | give `x` a value before the `if` or loop |
| `` `str \| None` has no method `upper` `` | check `if x is not None:` first |
| `` can't add `int` and `str` `` | convert: `str(n) + text`, or use an f-string |
| `non-exhaustive match` | add the missing `case`, or `case _:` |
| ``this changes `b`, but not `a`, which has its own copy`` | see [Two names for one object](15-differences-from-python.md#two-names-for-one-object) |

If Rat reports that it "generated Rust code that didn't compile", you have found a bug in Rat. Please [report it](https://github.com/SIDDHAPPA/rat/issues) with your program.
