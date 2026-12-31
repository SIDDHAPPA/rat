# 2. Values, variables and operators

## Variables

A variable gets its type from its first value and keeps it. You don't have to write the type, but you can.

```python
count = 3
price: float = 2.5
name = "tea"
is_hot = True
print(count, price, name, is_hot)

count += 1
a, b = 1, 2
a, b = b, a
x = y = 0
print(count, a, b, x, y)
```

```text
3 2.5 tea True
4 2 1 0 0
```

Giving it a value of another type is an error:

```python
count = 3
count = "three"
```

```text
error: `count` was int, now str
  --> example.rat:2:1
   |
 2 | count = "three"
   | ^^^^^
```

A variable must have a value on every path that reads it:

```python
def sign(n: int) -> str:
    if n < 0:
        text = "negative"
    return text


print(sign(1))
```

```text
error: `text` might not be set here (it's only assigned inside an `if`)
  --> example.rat:4:12
   |
 4 |     return text
   |            ^^^^
   = help: give `text` a value before that
```

To write the type before there is a value, leave the value out:

```python
def sign(n: int) -> str:
    text: str
    if n < 0:
        text = "negative"
    else:
        text = "not negative"
    return text


print(sign(1))
```

```text
not negative
```

This only sets the type. Reading `text` before it has a value is still an error.

## Basic types

| Type | Values | Notes |
|---|---|---|
| `int` | `42`, `-7`, `1_000_000`, `0xff`, `0b101`, `0o17` | 64 bits, or [any size](library/numbers.md#whole-numbers-of-any-size) |
| `float` | `3.14`, `.5`, `1.`, `1e-9` | 64 bits |
| `bool` | `True`, `False` | |
| `bytes` | `b"raw\x00"` | raw data, see [Bytes](library/bytes.md) |
| `str` | `"text"`, `'text'`, `"""several lines"""`, `r"raw\d"` | Unicode, can't be changed |
| `None` | `None` | see [Types](09-types.md) |

## Numbers

```python
print(7 + 2, 7 - 2, 7 * 2)
print(7 / 2, 7 // 2, 7 % 2)
print(-7 // 2, -7 % 2)
print(2 ** 10, 2 ** -1)
print(1 + 2.5, 10 / 5)
print(abs(-3), round(2.567, 2), min(3, 1, 2), max(3, 1, 2))
print(divmod(17, 5), pow(3, 4, 5))
print(int("42"), int(3.9), float("1.5"))
```

```text
9 5 14
3.5 3 1
-4 1
1024 0.5
3.5 2.0
3 2.57 1 3
(3, 2) 1
42 3 1.5
```

- `/` always gives a `float`. `//` rounds down, and `%` has the sign of the right side, as in Python.
- `int` with `float` gives a `float`.
- `10 ** -5` gives a `float`, as in Python. If the exponent is in a variable, write `10.0 ** n`: for two whole numbers, `10 ** n` is always an `int`, so a negative `n` raises `ValueError`.

An `int` never wraps around. A result that doesn't fit raises an error:

```python
big = 9223372036854775807
print(big + 1)
```

```text
RatError: OverflowError: integer overflow
  --> example.rat:2
  = help: for whole numbers of any size, run the program with `rat run --big-ints`
```

With `--big-ints`, the same program prints `9223372036854775808`. See [whole numbers of any size](library/numbers.md#whole-numbers-of-any-size).

### Bits

```python
print(6 & 3, 6 | 3, 6 ^ 3, ~6, 1 << 4, 256 >> 2)
print(bin(10), oct(8), hex(255))
```

```text
2 7 5 -7 16 64
0b1010 0o10 0xff
```

## Comparing and combining

```python
age = 20
print(age == 20, age != 20, age > 18, age <= 18)
print(18 <= age < 65)
print(age > 18 and age < 30, age < 18 or age > 60, not age > 18)
print("an" in "banana", 3 not in [1, 2])
```

```text
True False True False
True
True False False
True True
```

`and` and `or` stop as soon as the result is known. They give one of the two values if both have the same type, so `or` can supply a default:

```python
name = ""
print(name or "nobody")
```

```text
nobody
```

### What counts as false

`False`, `0`, `0.0`, `""`, `None` and empty lists, dicts, sets and tuples count as false in `if`, `while`, `and`, `or` and `not`. Everything else counts as true. A class can decide for itself with `__bool__` or `__len__`.

## Assigning inside an expression

`:=` gives a value to a variable and uses it at once:

```python
words = ["red", "green", "blue"]
if (n := len(words)) > 2:
    print(f"{n} words")
```

```text
3 words
```

It isn't supported to the right of `or`, in a `lambda` or in default values.

## Choosing between two values

```python
stock = 0
print("in stock" if stock > 0 else "sold out")
```

```text
sold out
```

## Constants

A variable at the top level of a file that is set once and never changed is a constant. Functions, methods and other files can read it. Write such names in capitals.

```python
LIMIT = 3


def is_full(n: int) -> bool:
    return n >= LIMIT


print(is_full(2), is_full(3))
```

```text
False True
```

## Printing

```python
print("a", 1, 2.5, True, None)
print("a", "b", sep="-", end="!\n")
print([1, 2], {"k": "v"}, (1, "x"))
print()
print(repr("text"), str(5) + "%")
```

```text
a 1 2.5 True None
a-b!
[1, 2] {'k': 'v'} (1, 'x')

'text' 5%
```

## Reading input

`input()` reads one line as text. Convert it to get a number:

```python
def ask(question: str) -> int:
    while True:
        try:
            return int(input(question))
        except ValueError:
            print("Please enter a number.")
        except EOFError:
            print("(no input)")
            return 0


print(ask("How many? "))
```

```text
How many? (no input)
0
```

At the end of the input, `input()` raises `EOFError`, as it did here.

Next: [Control flow](03-control-flow.md)
