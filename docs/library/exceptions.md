# Exceptions

An exception stops what the program is doing, and goes up until an `except` catches it. For an introduction, see [Errors and exceptions](../10-errors.md).

## All exceptions

An `except` also catches everything below the exception that it names: `except LookupError:` catches a `KeyError`.

```text
BaseException
├── KeyboardInterrupt
└── Exception
    ├── ArithmeticError
    │   ├── ZeroDivisionError
    │   ├── OverflowError
    │   └── FloatingPointError
    ├── AssertionError
    ├── AttributeError
    ├── BufferError
    ├── EOFError
    ├── ImportError
    │   └── ModuleNotFoundError
    ├── LookupError
    │   ├── IndexError
    │   └── KeyError
    ├── MemoryError
    ├── NameError
    │   └── UnboundLocalError
    ├── OSError
    │   ├── FileNotFoundError
    │   ├── FileExistsError
    │   ├── PermissionError
    │   ├── IsADirectoryError
    │   ├── NotADirectoryError
    │   ├── TimeoutError
    │   ├── InterruptedError
    │   ├── BlockingIOError
    │   └── ConnectionError
    │       └── BrokenPipeError, ConnectionAbortedError, ConnectionRefusedError, ConnectionResetError
    ├── RuntimeError
    │   ├── NotImplementedError
    │   └── RecursionError
    ├── StopIteration
    ├── SyntaxError
    ├── SystemError
    ├── TypeError
    ├── ValueError
    │   └── UnicodeError
    └── Warning
        └── DeprecationWarning, RuntimeWarning, UserWarning
```

## The ones you will meet

### `ValueError`

A value has the right type, but makes no sense, as in `int("abc")`. Raise it yourself when a function gets such a value.

### `IndexError`

A list, tuple or text has no such position.

### `KeyError`

A dict has no such key, or a set no such value. Use [`get`](dict.md#get) if a missing key is normal.

### `ZeroDivisionError`

Something was divided by zero.

### `OverflowError`

A whole number doesn't fit in 64 bits. With [`--big-ints`](numbers.md#whole-numbers-of-any-size), numbers can be larger.

### `RecursionError`

Functions call each other too deeply, often because a recursive function never stops.

### `AssertionError`

An `assert` was false.

### `FileNotFoundError`

There is no such file. Like the other file errors, it is an `OSError`.

### `EOFError`

`input()` has nothing left to read.

### `StopIteration`

`next()` was called on an iterator that has ended.

```python
def attempt(text: str) -> str:
    try:
        numbers = [10, 20, 30]
        return str(numbers[int(text)])
    except ValueError:
        return "not a number"
    except IndexError as e:
        return f"{type(e).__name__}: {e}"


print(attempt("1"), attempt("x"), attempt("9"), sep="\n")
```

```text
20
not a number
IndexError: list index out of range
```

## Your own

```python
class PaymentError(Exception):
    pass


class CardExpired(PaymentError):
    pass


try:
    raise CardExpired("the card ended in May")
except PaymentError as e:
    print(type(e).__name__, "-", e)
```

```text
CardExpired - the card ended in May
```
