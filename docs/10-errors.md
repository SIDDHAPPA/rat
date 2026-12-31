# 10. Errors and exceptions

## Catching

```python
def parse(text: str) -> int:
    try:
        n = int(text)
    except ValueError as e:
        print("problem:", e)
        return 0
    else:
        print("fine")
        return n
    finally:
        print("done")


print(parse("12"))
print(parse("abc"))
```

```text
fine
done
12
problem: invalid literal for int() with base 10: 'abc'
done
0
```

- `else` runs if nothing was raised, and `finally` always runs.
- `except (KeyError, IndexError) as e:` catches several kinds. Without `as`, the brackets can be left out.
- `except Exception:` catches all ordinary errors, and `except:` catches everything.

## Raising

```python
def withdraw(balance: int, amount: int) -> int:
    if amount > balance:
        raise ValueError(f"only {balance} left")
    return balance - amount


try:
    withdraw(10, 50)
except ValueError as e:
    print(type(e).__name__, e, repr(e))
```

```text
ValueError only 10 left ValueError('only 10 left')
```

`raise` without a value raises the caught exception again. `raise B(...) from e` works, though only `B` is shown if the program ends with it.

## Errors that nobody catches

They end the program with exit status 1, and show the place in your file:

```python
def main():
    xs = [1, 2, 3]
    print(xs[7])
```

```text
RatError: IndexError: list index out of range
  --> example.rat:3
```

## Your own exceptions

```python
class ShopError(Exception):
    pass


class ShortStock(ShopError):
    def __init__(self, item: str, missing: int) -> None:
        self.item = item
        self.missing = missing
        super().__init__(f"{missing} more {item} needed")


try:
    raise ShortStock("tea", 3)
except ShortStock as e:
    print(e, "|", e.item, e.missing)

try:
    raise ShortStock("milk", 1)
except ShopError as e:
    print("shop problem:", e)
```

```text
3 more tea needed | tea 3
shop problem: 1 more milk needed
```

## Errors that Rat raises

| Exception | When |
|---|---|
| `IndexError` | a list or text has no such position |
| `KeyError` | a dict has no such key |
| `ValueError` | a value makes no sense, as in `int("abc")` |
| `ZeroDivisionError` | dividing by zero |
| `OverflowError` | a number doesn't fit in 64 bits; [`--big-ints`](library/numbers.md#whole-numbers-of-any-size) allows larger ones |
| `RecursionError` | functions call each other too deeply |
| `AssertionError` | an `assert` is false |
| `FileNotFoundError`, `PermissionError` and other `OSError`s | files |
| `EOFError` | `input()` has nothing left to read |
| `StopIteration` | `next()` on a generator that has ended |
| `NameError` | a global variable is read before it has a value |

The whole list is in the [reference](library/exceptions.md).

## Speed

A caught exception is passed on like an ordinary result, so it is cheap. A few kinds are slower, about 20 microseconds each: integer overflow, a `raise` in `__str__`, `__len__`, `__eq__` or `__lt__`, and exceptions from `async` functions and other threads.

Next: [Modules and files](11-modules-and-files.md)
