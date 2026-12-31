# Use Python packages

A Rat program can import packages of the Python on your computer, and your own `.py` files.

> **Note:** this needs Rat 1.1.0 or newer. `rat --version` shows yours.

> **For NumPy, you may not need this.** Rat has [its own `numpy`](../library/numpy.md), which works without Python and is faster for small steps. Use the NumPy of Python for functions that Rat's own doesn't have, and together with other packages. The examples here use it because it is well known.

```bash
rat add --python numpy
```

This adds the name to `rat.toml`:

```toml
[python]
packages = ["numpy"]
```

Rat doesn't install Python packages. If this one is missing, `rat add` shows the `pip` command that gets it.

<!-- skip -->
```python
import numpy as np

a = np.arange(6).reshape(2, 3)
print(a * 2)
print(a.sum(), a.mean(axis=0), a[:, 1])

xs: list[float] = np.linspace(0, 1, 5).tolist()
print(sum(xs))
```

```text
[[ 0  2  4]
 [ 6  8 10]]
15 [1.5 2.5 3.5] [1 4]
2.5
```

## How it works

Rat starts Python next to your program, and Python does the work of the package. The objects stay there, and your program holds on to them. So each `a[i]`, `a + b` or `a.sum()` is a short message to Python and back, which takes about 30 µs, whatever the size of `a`.

- **Let the package work on whole arrays.** `(a * 2).sum()` is two messages. A loop over a million items is a million of them.
- **For loops in Rat, take the values over first,** with a type: `xs: list[float] = a.tolist()`. From then on they are ordinary Rat values with Rat's full speed.

## Types

What a package gives has the type [`Any`](../09-types.md#any), which is checked while the program runs. A variable with a type converts and checks the value:

<!-- skip -->
```python
total: float = a.mean()        # a number of Rat
names: list[str] = table.names()
```

Names of the package can be used as types too, for the reader: `def norm(x: np.ndarray) -> float:`. Rat doesn't check those.

## Which Python

Rat takes the first one that there is:

1. the program in the environment variable `RAT_PYTHON`
2. `program = "/path/to/python3"` under `[python]` in `rat.toml`
3. the folder `.venv` or `venv` next to `rat.toml`
4. `python3` or `python`

A program made with `rat build` needs Python and the packages on the computer where it runs.

## Limits

- **Lists are copied.** Python gets a copy of a list or dict of Rat. If it changes the copy, as in `random.shuffle(xs)`, the program stops with an error, so no change gets lost. Make it an object of the package first, such as `np.array(xs)`.
- **So are lists that you take over.** After `xs: list[int] = model.items`, `xs` is a copy. If one side changes the list and the other one uses it, that is an error as well. Leave out the type, `xs = model.items`, to work with the list in Python, or write `copy.deepcopy(...)`.
- **Python can't call functions of Rat.** `np.vectorize(f)` needs a function from a `.py` file. Objects of your Rat classes can't be given to Python either.
- **An endless generator of Python hangs,** because a loop reads all of it first.
- **Exceptions** arrive as the nearest built-in one. A `LinAlgError` is caught with `except ValueError`.
- **Whole numbers** from Python have to fit in 64 bits, and `--big-ints` can't be used together with Python packages.
- **Modules that Rat has itself,** such as `json` or `math`, are always the ones of Rat. The exceptions are `numpy`, `fractions` and `queue`, if they are under `[python]`.
