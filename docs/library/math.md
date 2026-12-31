# math

Mathematical functions. Unless it says otherwise, they take a `float` or an `int` and give a `float`.

```python
import math

print(math.sqrt(2.0), math.pi)
print(f"{math.sin(math.radians(30)):.3f}")
```

```text
1.4142135623730951 3.141592653589793
0.500
```

## Constants

| Name | Value |
|---|---|
| `math.pi` | 3.141592653589793 |
| `math.e` | 2.718281828459045 |
| `math.tau` | 2 × pi |
| `math.inf` | larger than every number |
| `math.nan` | "not a number"; it isn't equal to anything, not even itself |

## Rounding

### `floor(x: float) -> int`

Rounds down.

### `ceil(x: float) -> int`

Rounds up.

### `trunc(x: float) -> int`

Cuts off what is behind the point.

```python
import math

print(math.floor(2.7), math.ceil(2.1), math.trunc(2.7))
print(math.floor(-2.7), math.ceil(-2.1), math.trunc(-2.7))
```

```text
2 3 2
-3 -2 -2
```

### `fabs(x: float) -> float`

The size of a number, without its sign.

### `fmod(x: float, y: float) -> float`

What is left after dividing. The result has the sign of `x`, while the result of `x % y` has the sign of `y`.

```python
import math

print(math.fabs(-3), math.fmod(-7, 3), -7.0 % 3.0)
```

```text
3.0 -1.0 2.0
```

## Powers and logarithms

### `sqrt(x: float) -> float`

The square root. Raises `ValueError` for a negative number.

### `cbrt(x: float) -> float`

The cube root.

### `pow(x: float, y: float) -> float`

`x` to the power `y`, always as a `float`.

### `hypot(x: float, y: float) -> float`

The length of the long side of a right triangle: `sqrt(x*x + y*y)`.

```python
import math

print(math.sqrt(16), math.cbrt(27.0), math.pow(2, 10), math.hypot(3, 4))
try:
    math.sqrt(-1.0)
except ValueError as e:
    print(type(e).__name__)
```

```text
4.0 3.0 1024.0 5.0
ValueError
```

### `exp(x: float) -> float`

`e` to the power `x`.

### `expm1(x: float) -> float`

`exp(x) - 1`, exact also for a very small `x`.

### `log(x: float, base: float = math.e) -> float`

The logarithm of `x`: the natural one, or the one with the base that you give. Raises `ValueError` if `x` or `base` isn't above zero.

### `log2(x: float) -> float`

### `log10(x: float) -> float`

The logarithms with base 2 and 10. They are more exact than dividing two logarithms.

### `log1p(x: float) -> float`

`log(1 + x)`, exact also for a very small `x`.

```python
import math

print(math.exp(0), math.log(math.e), math.log(8, 2), math.log2(1024), math.log10(1000))
```

```text
1.0 1.0 3.0 10.0 3.0
```

## Angles

Angles are in radians: `pi` is half a turn.

### `degrees(x: float) -> float`

From radians to degrees.

### `radians(x: float) -> float`

From degrees to radians.

### `sin(x: float) -> float`

### `cos(x: float) -> float`

### `tan(x: float) -> float`

### `asin(x: float) -> float`

### `acos(x: float) -> float`

### `atan(x: float) -> float`

The opposites of `sin`, `cos` and `tan`.

### `atan2(y: float, x: float) -> float`

The angle of the point `(x, y)`, in the right quarter of the circle.

### `sinh(x: float) -> float`

### `cosh(x: float) -> float`

### `tanh(x: float) -> float`

The hyperbolic functions.

```python
import math

print(math.degrees(math.pi), f"{math.cos(math.pi):.1f}", f"{math.degrees(math.atan2(1, -1)):.1f}")
```

```text
180.0 -1.0 135.0
```

## Whole numbers

These take and give an `int`.

### `gcd(*integers: int) -> int`

The largest number that divides all of them.

### `lcm(*integers: int) -> int`

The smallest number that all of them divide.

### `factorial(n: int) -> int`

`1 * 2 * ... * n`. From 21 on, the result doesn't fit in 64 bits, and it raises `OverflowError`, unless the program runs with [`--big-ints`](numbers.md#whole-numbers-of-any-size).

### `comb(n: int, k: int) -> int`

In how many ways can you choose `k` out of `n`, if the order doesn't matter?

### `perm(n: int, k: int = None) -> int`

In how many ways, if the order does matter? Without `k`, all `n` are used.

### `isqrt(n: int) -> int`

The square root, rounded down.

```python
import math

print(math.gcd(12, 18), math.lcm(4, 6), math.factorial(5))
print(math.comb(5, 2), math.perm(5, 2), math.isqrt(17))
```

```text
6 12 120
10 20 4
```

### `prod(items: list[T], start: T = 1) -> T`

Multiplies numbers. The result is a `float` if there is a `float` among them.

```python
import math

print(math.prod([2, 3, 4]), math.prod([2, 5], start=10), math.prod([1.5, 2.0]))
```

```text
24 100 3.0
```

## Asking about a number

### `isclose(a: float, b: float, rel_tol: float = 1e-09, abs_tol: float = 0.0) -> bool`

Are two numbers nearly equal? Use it instead of `==` for calculated floats. To compare with zero, set `abs_tol`.

### `isnan(x: float) -> bool`

### `isinf(x: float) -> bool`

### `isfinite(x: float) -> bool`

`isfinite` is true for every ordinary number.

```python
import math

print(math.isclose(0.1 + 0.2, 0.3), math.isclose(1e-12, 0.0, abs_tol=1e-9))
print(math.isnan(math.nan), math.isinf(-math.inf), math.isfinite(2.5))
```

```text
True True
True True True
```
