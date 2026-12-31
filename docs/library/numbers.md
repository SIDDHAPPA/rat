# Numbers: int, float and bool

An `int` is a whole number with 64 bits: from -9,223,372,036,854,775,808 to 9,223,372,036,854,775,807. A `float` is a number with a decimal point, as in Python. A `bool` is `True` or `False`.

## Operators

| Operator | Meaning | Example | Result |
|---|---|---|---|
| `a + b` `a - b` `a * b` | add, subtract, multiply | `3 * 4` | `12` |
| `a / b` | divide; always a `float` | `6 / 4` | `1.5` |
| `a // b` | divide and round down | `-7 // 2` | `-4` |
| `a % b` | what is left; has the sign of `b` | `-7 % 3` | `2` |
| `a ** b` | power | `2 ** 10` | `1024` |
| `a & b` `a \| b` `a ^ b` `~a` | bits, only for `int` | `6 & 3` | `2` |
| `a << n` `a >> n` | shift bits, only for `int` | `1 << 4` | `16` |

```python
print(6 / 4, 7 // 2, -7 // 2, 7 % 3, -7 % 3, 2 ** 10)
print(6 & 3, 6 | 3, 6 ^ 3, ~6, 1 << 4)
print(1 + 2.5, 3 == 3.0, int(True) + 1)
```

```text
1.5 3 -4 1 2 1024
2 7 5 -7 16
3.5 True 2
```

An `int` and a `float` together give a `float`.

## Writing numbers

```python
print(1_000_000, 0xff, 0b101, 0o17)
print(1.5, 2e3, 1e-4)
```

```text
1000000 255 5 15
1.5 2000.0 0.0001
```

## Numbers that are too large

A result that doesn't fit in 64 bits raises `OverflowError`. It never turns into a wrong number.

```python
big = 9223372036854775807
try:
    print(big + 1)
except OverflowError as e:
    print(type(e).__name__)
print(big * 2.0)
```

```text
OverflowError
1.8446744073709552e+19
```

For large powers with a remainder, use [`pow(a, b, mod)`](functions.md#pow). If about 16 exact digits are enough, use a `float`. For everything else, there is an option:

## Whole numbers of any size

<!-- skip -->
```python
print(2 ** 100)
print(123456789012345678901234567890 * 10)
```

```bash
rat run --big-ints example.rat
```

```text
1267650600228229401496703205376
1234567890123456789012345678900
```

With `--big-ints`, every `int` in the program can have any size, as in Python. This needs Rat 1.1.0 or newer. Nothing in the program changes. The option goes before the file, and `rat build`, `rat check`, `rat test` and `rat emit` have it too. A program made with `rat build --big-ints` needs no option when it runs.

- **Speed:** the [ten benchmarks](https://github.com/SIDDHAPPA/rat/tree/main/benchmarks) take between the same time and 1.8 times as long. They are still 3 to 33 times as fast as in Python. Without the option, programs are as fast as before.
- **Still 64 bits:** numbers in SQLite, as in Python, and numbers for Rust functions (`extern def`). A larger one raises `OverflowError`. To keep a larger number in a database, store it as text: `str(n)`, and `int(text)` to get it back.
- **Editors:** in VS Code, turn on the setting `rat.bigInts`. Large numbers in the code are then no error, and the run button uses the option. Other editors can start `rat lsp --big-ints`.

## Dividing by zero

`/`, `//` and `%` raise `ZeroDivisionError`, for `float` too.

```python
def share(total: float, people: int) -> float:
    try:
        return total / people
    except ZeroDivisionError:
        return 0.0


print(share(10.0, 4), share(10.0, 0))
```

```text
2.5 0.0
```

## Comparing floats

Most decimal numbers can't be stored exactly in a `float`, so don't compare results with `==`. Use [`math.isclose`](math.md#isclose).

```python
import math

print(0.1 + 0.2, 0.1 + 0.2 == 0.3, math.isclose(0.1 + 0.2, 0.3))
```

```text
0.30000000000000004 False True
```

## Showing numbers

```python
price = 1234.5
print(f"{price:.2f}", f"{price:,.2f}", f"{0.257:.1%}", f"{42:05}")
```

```text
1234.50 1,234.50 25.7% 00042
```

All formats are in [Text](../06-text.md#f-strings).

> **See also:** [`math`](math.md), [`random`](random.md), [`statistics`](statistics.md), and `abs`, `round`, `divmod` and `pow` in the [built-in functions](functions.md#calculate).
