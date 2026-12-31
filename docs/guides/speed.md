# Make it fast

Rat programs are native programs, so most are fast enough as they are. If one isn't, measure first.

## Measure

```python
import time


def slow_part(n: int) -> int:
    return sum(i * i % 7 for i in range(n))


start = time.perf_counter()
result = slow_part(100_000)
took = time.perf_counter() - start
print(result, took < 5.0)
```

```text
199999 True
```

Print `took` for the parts of your program, and work on the one that takes the longest. The time for compiling isn't part of this: a changed program is compiled once, and then starts at once.

## Use the right collection

This matters more than anything else. `x in some_list` looks at every item, while a set or dict finds it at once:

```python
import time

names = [f"user{i}" for i in range(20_000)]
wanted = [f"user{i}" for i in range(0, 20_000, 40)]

start = time.perf_counter()
a = sum(1 for w in wanted if w in names)
with_list = time.perf_counter() - start

start = time.perf_counter()
known = set(names)
b = sum(1 for w in wanted if w in known)
with_set = time.perf_counter() - start

print(a, b, with_set < with_list)
```

```text
500 500 True
```

| Slow in a loop | Better |
|---|---|
| `x in xs` | `x in some_set` |
| `xs.pop(0)`, `xs.insert(0, x)` | [`deque`](../library/collections.md#deque) |
| sorting after each new item | [`heapq`](../library/heapq.md) or [`bisect.insort`](../library/bisect.md#insort) |
| `xs = xs + [x]` | `xs.append(x)` |
| calculating the same thing again | [`@cache`](../library/functools.md) |

## Avoid copies

A name for a part of something, such as `row = grid[i]` or `names = self.names`, costs nothing if the function only reads it. The same is true for a method that only does `return self.names`.

`xs[1:]` and `xs.copy()` make a new list. In a function that calls itself, give positions and not parts of the list:

```python
def find(xs: list[int], x: int, low: int, high: int) -> int:
    if low >= high:
        return -1
    middle = (low + high) // 2
    if xs[middle] == x:
        return middle
    if xs[middle] < x:
        return find(xs, x, middle + 1, high)
    return find(xs, x, low, middle)


xs = [2, 3, 5, 7, 11]
print(find(xs, 7, 0, len(xs)), find(xs, 4, 0, len(xs)))
```

```text
3 -1
```

## Use all processor cores

If the work can be split, [run it in parallel](parallel.md).

## Patterns

Many small matches with `re` can be slow. For fixed text, `in`, `startswith`, `split` and `partition` are much faster.
