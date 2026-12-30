# itertools

Building blocks for loops. The functions give an iterator: a loop can go through it, and `list` turns it into a list.

```python
import itertools

for n, name in zip(itertools.count(1), ["Ann", "Bob"]):
    print(n, name)
print(list(itertools.product("AB", [1, 2])))
```

```text
1 Ann
2 Bob
[('A', 1), ('A', 2), ('B', 1), ('B', 2)]
```

## Without an end

Stop these with `break`, `zip` or `islice`.

### `count(start: int = 0, step: int = 1) -> Iterator[int]`

Counts up for ever.

### `cycle(items) -> Iterator[T]`

Goes through the items again and again.

### `repeat(x: T, times: int = None) -> Iterator[T]`

Gives the same value for ever, or `times` times.

```python
import itertools

print(list(itertools.islice(itertools.count(10, 5), 3)))
print(list(itertools.islice(itertools.cycle(["red", "green"]), 5)))
print(list(itertools.repeat("x", 3)))
```

```text
[10, 15, 20]
['red', 'green', 'red', 'green', 'red']
['x', 'x', 'x']
```

## Join and cut

### `chain(*lists) -> Iterator[T]`

One list after the other.

### `chain.from_iterable(lists: list[list[T]]) -> Iterator[T]`

The same, for a list of lists.

### `islice(items, start: int, stop: int, step: int = 1) -> Iterator[T]`

A part of an iterator, like a slice of a list. `islice(items, 3)` gives the first three.

### `takewhile(test, items) -> Iterator[T]`

Items until the test fails for the first time.

### `dropwhile(test, items) -> Iterator[T]`

Items from the first one for which the test fails.

### `filterfalse(test, items) -> Iterator[T]`

The items for which the test is false.

### `compress(items, selectors) -> Iterator[T]`

The items that have a true value at the same position in `selectors`.

### `pairwise(items) -> Iterator[tuple[T, T]]`

Each item with the one after it.

```python
import itertools

print(list(itertools.chain([1, 2], [3])), list(itertools.chain.from_iterable([[1], [2, 3]])))
temperatures = [3, 5, 9, 4]
print(list(itertools.takewhile(lambda t: t < 6, temperatures)), list(itertools.dropwhile(lambda t: t < 6, temperatures)))
print(list(itertools.filterfalse(lambda t: t > 4, temperatures)), list(itertools.compress("abc", [True, False, True])))
print([b - a for a, b in itertools.pairwise(temperatures)])
```

```text
[1, 2, 3] [1, 2, 3]
[3, 5] [9, 4]
[3, 4] ['a', 'c']
[2, 4, -5]
```

## Calculate

### `accumulate(items, func=None) -> Iterator[T]`

Running totals, or what another function makes of the total and the next item.

```python
import itertools

print(list(itertools.accumulate([1, 2, 3, 4])), list(itertools.accumulate([3, 1, 4, 2], max)))
```

```text
[1, 3, 6, 10] [3, 3, 4, 4]
```

## Combine

### `product(a, b, ...) -> Iterator[tuple]`

Each item of one with each of the other, like loops inside each other. It takes two or three lists, or one with `repeat=2`.

### `combinations(items, r: int) -> Iterator[tuple]`

All ways to choose `r` items, if the order doesn't matter.

### `combinations_with_replacement(items, r: int) -> Iterator[tuple]`

The same, but an item can be chosen again.

### `permutations(items, r: int | None = None) -> Iterator[tuple]`

All ways to choose `r` items, if the order does matter. Without `r`, it puts all items in every possible order.

```python
import itertools

print(list(itertools.combinations(["a", "b", "c"], 2)))
print(list(itertools.permutations([1, 2, 3], 2)))
print(len(list(itertools.product([1, 2, 3], repeat=2))), list(itertools.combinations_with_replacement([1, 2], 2)))
```

```text
[('a', 'b'), ('a', 'c'), ('b', 'c')]
[(1, 2), (1, 3), (2, 1), (2, 3), (3, 1), (3, 2)]
9 [(1, 1), (1, 2), (2, 2)]
```

A tuple in Rat has a fixed length. So these three give real tuples only if `r` is written as `2` or `3`. For any other length, or a length in a variable, they give a `Selection`. It prints like a tuple, and works with `len`, `in`, `[i]`, `==`, loops, `join`, `sum`, `sorted` and `a, b, c = selection`:

```python
from itertools import combinations, permutations

print(["".join(p) for p in permutations("abc")])
for size in range(3):
    print(size, list(combinations([1, 2], size)))
best = max(permutations([3, 1, 2]), key=lambda p: p[0] * p[1] - p[2])
print(best, len(best), sum(best))
```

```text
['abc', 'acb', 'bac', 'bca', 'cab', 'cba']
0 [()]
1 [(1,), (2,)]
2 [(1, 2)]
(3, 2, 1) 3 6
```

Use `list(p)` to get a list, for slices such as `list(p)[1:]`, for `+`, and for functions that take a `list`. A `Selection` can't be a key of a `dict` or be in a `set`. For texts, `"".join(p)` can.
