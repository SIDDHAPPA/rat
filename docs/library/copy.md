# copy

### `copy(x: T) -> T`

### `deepcopy(x: T) -> T`

Give a copy of a value. In Rat, a copy of an ordinary list, dict or object is always a full one, so for them both do the same. In Python, `copy.copy` shares the inner lists.

```python
import copy

grid = [[1, 2], [3, 4]]
other = copy.deepcopy(grid)
other[0][0] = 99
print(grid, other)
```

```text
[[1, 2], [3, 4]] [[99, 2], [3, 4]]
```

When do you need this? If Rat reports that a change would only reach one of two copies, `copy.deepcopy` says that this is what you want. See [Two names for one object](../15-differences-from-python.md#two-names-for-one-object).

For a list, dict or set, the method `copy()` is shorter: `b = a.copy()`.
