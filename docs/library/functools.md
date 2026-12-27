# functools

Functions that work with other functions.

### `@cache`

Remembers the results of a function. A call with the same arguments then gives the stored result.

```python
from functools import cache


@cache
def ways(stairs: int) -> int:
    if stairs <= 1:
        return 1
    return ways(stairs - 1) + ways(stairs - 2)


print(ways(80))
```

```text
37889062373143906
```

Without `@cache`, this program would need years. Use it only for functions that always give the same result for the same arguments.

### `@lru_cache(maxsize: int = 128)`

Like `@cache`, but keeps only `maxsize` results, so that the memory doesn't fill up. When there are more, it forgets the one that wasn't used for the longest time. With `maxsize=None`, it keeps all of them.

```python
from functools import lru_cache


@lru_cache(maxsize=2)
def square(n: int) -> int:
    print("working on", n)
    return n * n


for n in [1, 2, 1, 3, 2]:
    square(n)
```

```text
working on 1
working on 2
working on 3
working on 2
```

`1` comes from the cache the second time. `3` takes the place of `2`, so `2` has to be worked out again.

### `reduce(function, items, initial=None)`

Combines all items into one value, from left to right.

```python
from functools import reduce

print(reduce(lambda a, b: a * b, [1, 2, 3, 4]), reduce(lambda total, w: total + len(w), ["ab", "c"], 0))
```

```text
24 3
```

For sums, use `sum`; for products, [`math.prod`](math.md#prod).

### `partial(function, *args, **kwargs)`

A function with some arguments filled in already. It needs a function made with `def`.

```python
from functools import partial


def price(amount: float, tax: float) -> float:
    return round(amount * (1 + tax), 2)


with_vat = partial(price, tax=0.2)
print(with_vat(10.0), with_vat(2.5))
```

```text
12.0 3.0
```

### `@wraps(function)`

For [decorators](../04-functions.md#decorators): gives the new function the name of the old one.
