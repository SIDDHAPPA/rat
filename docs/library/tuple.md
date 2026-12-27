# tuple

A tuple has a fixed number of values, which can have different types: `tuple[str, int]`. It can't be changed. Use it to give back several values, or as the key of a dict.

```python
def smallest_and_largest(xs: list[int]) -> tuple[int, int]:
    return min(xs), max(xs)


low, high = smallest_and_largest([4, 9, 2])
print(low, high)

seats: dict[tuple[int, int], str] = {(0, 1): "Ann"}
seats[(2, 3)] = "Bob"
print(seats[(0, 1)], (2, 3) in seats)
```

```text
2 9
Ann True
```

## Operators

| Expression | Gives |
|---|---|
| `t[0]`, `t[-1]` | one value; the position must be a written number |
| `a, b = t` | takes it apart |
| `t == u`, `t < u` | comparing, value by value |
| `len(t)` | the number of values |

```python
t = ("Ann", 31, True)
name, age, _ = t
print(t[0], t[-1], name, age, len(t))
print((1, "b") < (1, "c"), (2, 0) < (1, 9))
```

```text
Ann True Ann 31 3
True False
```

A tuple with one value needs a comma: `(5,)`. The function `tuple()` isn't supported; use a `list` when you don't know the number of items beforehand.

> **Tip:** when a tuple gets more than two or three values, a [dataclass](dataclasses.md) is easier to read, because its values have names.
