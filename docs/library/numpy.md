# numpy

Arrays: calculate with many numbers at once, as with the NumPy of Python. Rat has its own `numpy`, written for Rat. It needs no Python and no installation, and a program made with `rat build` contains it.

> **Note:** this needs a Rat newer than 1.0.6. `rat --version` shows yours.

```python
import numpy as np

a = np.arange(6).reshape(2, 3)
print(a)
print(a * 10 + 1)
print(a.sum(), a.mean(axis=0), a[:, 1], a[a > 2])
```

```text
[[0 1 2]
 [3 4 5]]
[[ 1 11 21]
 [31 41 51]]
15 [1.5 2.5 3.5] [1 4] [3 4 5]
```

Names, arguments and results are the ones of NumPy 2. Random numbers with a seed are the same, too:

```python
import numpy as np

rng = np.random.default_rng(42)
print(rng.integers(1, 7, size=5), rng.normal(size=2))
```

```text
[1 5 4 3 3] [ 0.94056472 -1.95103519]
```

## What it has

| | |
|---|---|
| make arrays | `array`, `zeros`, `ones`, `full`, `empty`, `arange`, `linspace`, `logspace`, `geomspace`, `eye`, `diag`, `meshgrid`, `tri`, `tril`, `triu`, `zeros_like` and the like |
| change the shape | `reshape`, `ravel`, `transpose`, `a.T`, `swapaxes`, `moveaxis`, `squeeze`, `expand_dims`, `concatenate`, `stack`, `vstack`, `hstack`, `column_stack`, `split`, `tile`, `repeat`, `pad`, `flip`, `roll`, `rot90` |
| select | `a[1:3, ::2]`, `a[a > 0]`, `a[[2, 0]]`, `a[..., None]`, `where`, `take`, `nonzero`, `argwhere`, `select`, `extract`, `ix_` |
| calculate | all operators, and functions such as `sqrt`, `exp`, `log`, `sin`, `tanh`, `abs`, `round`, `clip`, `maximum`, `hypot`, `floor`, `isnan`, `gcd` |
| sum up | `sum`, `prod`, `mean`, `std`, `var`, `min`, `max`, `argmin`, `argmax`, `median`, `percentile`, `quantile`, `cumsum`, `diff`, `any`, `all`, `average`, `nansum` and the like |
| sort and count | `sort`, `argsort`, `lexsort`, `partition`, `searchsorted`, `unique`, `bincount`, `histogram`, `digitize`, `isin`, `intersect1d`, `union1d` |
| matrices | `@`, `dot`, `outer`, `kron`, `einsum`, `tensordot`, `trace`, and in `np.linalg`: `solve`, `inv`, `det`, `norm`, `qr`, `svd`, `cholesky`, `eigh`, `lstsq`, `pinv`, `matrix_rank`, `matrix_power` |
| random numbers | `np.random.default_rng(seed)` with `random`, `integers`, `normal`, `uniform`, `choice`, `shuffle`, `permutation`, `exponential`, `poisson`, `binomial`, `gamma`, `beta`; and the older `np.random.seed`, `rand`, `randn`, `randint` |
| more | `interp`, `convolve`, `polyfit`, `polyval`, `gradient`, `cov`, `corrcoef`, `allclose`, `array_equal` |

The types are `bool`, `int8` to `int64`, `uint8` to `uint32`, `float32`, `float64` and text.

A function that is missing raises an `AttributeError` that names it. For such a program, use the [NumPy of Python](#the-numpy-of-python).

## Types

Arrays and what comes out of them have the type [`Any`](../09-types.md#any). In a parameter, write `np.ndarray` for the reader. Where Rat needs one of its own types, such as for an index, it converts the value:

```python
import numpy as np

def norm(x: np.ndarray) -> float:
    return np.sqrt((x ** 2).sum())

names = ["ann", "bob", "cat"]
scores = np.array([71, 93, 88])
print(names[scores.argmax()], norm(np.array([3.0, 4.0])))

best: list[int] = scores[scores > 80].tolist()
print(sorted(best))
```

```text
bob 5.0
[88, 93]
```

Mistakes with arrays are found while the program runs, as in Python, and not by `rat check`.

## Speed

Measured on an Apple M5, with NumPy 2.5 in Python 3.14:

| | Rat's own, against Python's |
|---|---|
| `a * b + 1`, one million numbers | about 3 times slower |
| `sum`, `sin`, `exp`, masks | 1 to 2 times slower |
| `m @ m`, 500 × 500 | about the same |
| `solve` and `inv`, 500 × 500 | 9 times slower |
| `sort` | 1.7 times faster |
| calculations with arrays of 3 numbers | 2 times faster |
| `a[i]`, `m[i, j]` in a loop | 3 to 7 times faster |

In a loop over single items, a list of Rat is still much faster than an array: about 1 ns for `xs[i]` and 15 ns for `a[i]`. For such a loop, take the numbers over first: `xs: list[float] = a.tolist()`.

## Differences from NumPy

- **Functions of the program** can't be given to it: `np.vectorize(f)` and `np.apply_along_axis(f, ...)` are errors. Write a loop, or calculate with whole arrays.
- **Not there:** complex numbers, dates, `uint64`, `float16`, arrays of objects, `linalg.eig` for matrices that aren't symmetric, `np.r_`, `np.c_`, `np.char`, and files (`np.load`, `np.save`). `out=`, `where=` and `initial=` raise a `NotImplementedError`.
- **The shape can't be set in place:** write `a = a.reshape(2, 3)` instead of `a.shape = (2, 3)`.
- **Eigenvectors and the parts of `svd`** can have the opposite sign, and the last digit of a result can differ.
- **`np.int64` in a list of Rat** becomes an `int`: `[1, 2]` stays a `list[int]` after `xs.append(a[0])`.
- **It can't be used together with** `--big-ints`.

## The NumPy of Python

`rat add --python numpy` makes a program use the NumPy of the installed Python. It has every function, but each operation takes about 30 µs more, and the program needs Python where it runs. Programs that use other Python packages, such as pandas, need this one. See [Use Python packages](../guides/python-packages.md).

A file `numpy.rat` next to the program comes before both.
