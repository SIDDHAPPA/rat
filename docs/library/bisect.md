# bisect

Finds places in a list that is sorted already. It needs about 20 steps for a million items, where `in` and `index` look at each one.

### `bisect_left(a: list[T], x: T, lo: int = 0, hi: int = None) -> int`

The position at which `x` can be put so that the list stays sorted, in front of items equal to `x`.

### `bisect_right(a: list[T], x: T, lo: int = 0, hi: int = None) -> int`

The same, but behind items equal to `x`.

### `bisect(a: list[T], x: T, lo: int = 0, hi: int = None) -> int`

Another name for `bisect_right`.

```python
import bisect


def grade(points: int) -> str:
    return "FDCBA"[bisect.bisect([50, 60, 70, 85], points)]


print([grade(p) for p in [42, 60, 84, 99]])
xs = [10, 20, 20, 30]
print(bisect.bisect_left(xs, 20), bisect.bisect_right(xs, 20))
```

```text
['F', 'C', 'B', 'A']
1 3
```

### `insort(a: list[T], x: T) -> None`

Puts `x` in its place, behind equal items.

### `insort_right(a: list[T], x: T) -> None`

Another name for `insort`.

### `insort_left(a: list[T], x: T) -> None`

The same, but in front of equal items.

```python
import bisect

xs = [10, 30]
bisect.insort(xs, 20)
print(xs)
```

```text
[10, 20, 30]
```

Is an item in a sorted list?

```python
import bisect


def has(xs: list[int], x: int) -> bool:
    i = bisect.bisect_left(xs, x)
    return i < len(xs) and xs[i] == x


print(has([2, 4, 6], 4), has([2, 4, 6], 5))
```

```text
True False
```
