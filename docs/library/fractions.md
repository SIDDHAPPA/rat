# fractions

Exact fractions, such as one third. A `float` can only come close to it. This module needs a Rat newer than 1.1.0.

```python
from fractions import Fraction

third = Fraction(1, 3)
print(third + third + third, third * 2 + Fraction(1, 6))
print(0.1 + 0.2, Fraction("0.1") + Fraction("0.2"))
```

```text
1 5/6
0.30000000000000004 3/10
```

### `Fraction(numerator, denominator=1)`

Makes a fraction, and shortens it. The first value can also be a text such as `"3/4"` or `"0.75"`, or a `float`. A denominator of `0` raises `ZeroDivisionError`.

- `+`, `-`, `*`, `/`, `//` and `%` work with other fractions and with an `int`, and `**` with an `int`.
- `==` and `<` compare two fractions. To compare with a number, write `x < Fraction(1)`.
- `float(x)`, `int(x)`, `round(x)` and `abs(x)` work too.
- `x.numerator` and `x.denominator` are the two parts.
- For `sum`, give a fraction to start with: `sum(xs, Fraction(0))`.

### `x.limit_denominator(max_denominator: int = 1000000) -> Fraction`

The nearest fraction with a denominator that isn't larger.

### `x.as_integer_ratio() -> tuple[int, int]`

Both parts as a tuple.

### `x.is_integer() -> bool`

Tells whether it is a whole number.

```python
from fractions import Fraction

x = Fraction("0.75")
print(x, x.numerator, x.denominator, float(x), x.is_integer())
print(Fraction(3.14159265).limit_denominator(100), x.as_integer_ratio())
print(sum([x, Fraction(1, 4)], Fraction(0)), x < Fraction(1))
```

```text
3/4 3 4 0.75 False
311/99 (3, 4)
1 True
```

The numerator and denominator are ordinary `int`s, so they have 64 bits. Long calculations can need more: use [`--big-ints`](numbers.md#whole-numbers-of-any-size) for them.
