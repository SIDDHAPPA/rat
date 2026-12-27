# list

A list keeps items in order, and can grow and shrink. All its items have the same type: `list[int]`, `list[str]`, `list[list[float]]`. For a first introduction, see [Lists, dicts, sets and tuples](../05-collections.md#lists).

```python
empty: list[int] = []
primes = [2, 3, 5]
squares = [n * n for n in range(4)]
print(empty, primes, squares, [0] * 3)
```

```text
[] [2, 3, 5] [0, 1, 4, 9] [0, 0, 0]
```

## Operators

| Expression | Gives | Time |
|---|---|---|
| `xs[i]`, `xs[-1]` | one item; `IndexError` if there is none | constant |
| `xs[i] = x` | changes one item | constant |
| `xs[a:b]`, `xs[::2]` | a new list with a part | grows with the part |
| `x in xs` | is `x` one of the items? | grows with the list |
| `xs + ys`, `xs * 3` | a new, longer list | grows with the result |
| `xs == ys`, `xs < ys` | comparing, item by item | grows with the list |
| `del xs[i]`, `del xs[a:b]` | removes items | grows with the items after them |

```python
xs = [10, 20, 30, 40]
print(xs[0], xs[-1], xs[1:3], xs[::-1], 20 in xs)
xs[0] = 11
del xs[1]
print(xs, xs + [50])
```

```text
10 40 [20, 30] [40, 30, 20, 10] True
[11, 30, 40] [11, 30, 40, 50]
```

## Add

### `append(x: T) -> None`

Adds an item at the end. This is the fastest way to grow a list.

### `extend(items) -> None`

Adds all items of another collection. `xs += items` does the same.

### `insert(i: int, x: T) -> None`

Puts an item in front of position `i`. All items after it move, so this is slow at the start of a long list. Use a [`deque`](collections.md#deque) for that.

```python
xs = [1, 2]
xs.append(3)
xs.extend([4, 5])
xs.insert(0, 0)
print(xs)
```

```text
[0, 1, 2, 3, 4, 5]
```

## Remove

### `pop(i: int = -1) -> T`

Removes and gives the item at position `i`, or the last one. Raises `IndexError` if there is none.

### `remove(x: T) -> None`

Removes the first item equal to `x`. Raises `ValueError` if there is none.

### `clear() -> None`

Removes everything.

```python
xs = [5, 6, 7, 6]
print(xs.pop(), xs.pop(0), xs)
xs.remove(7)
print(xs)
try:
    xs.remove(99)
except ValueError as e:
    print(e)
xs.clear()
print(xs)
```

```text
6 5 [6, 7]
[6]
list.remove(x): x not in list
[]
```

> **Careful:** don't add or remove items of a list while a `for` loop goes through it. Make a new list instead: `xs = [x for x in xs if x > 0]`.

## Search

### `index(x: T) -> int`

Gives the position of the first item equal to `x`. Raises `ValueError` if there is none.

### `count(x: T) -> int`

Counts the items equal to `x`.

```python
xs = ["a", "b", "a"]
print(xs.index("b"), xs.count("a"), xs.count("z"))
```

```text
1 2 0
```

## Order

### `sort(key=None, reverse: bool = False) -> None`

Sorts the list itself. Items that are equal keep their order. To keep the original, use [`sorted`](functions.md#sorted).

### `reverse() -> None`

Turns the order around.

```python
xs = ["pear", "fig", "banana"]
xs.sort()
print(xs)
xs.sort(key=len, reverse=True)
print(xs)
xs.reverse()
print(xs)
```

```text
['banana', 'fig', 'pear']
['banana', 'pear', 'fig']
['fig', 'pear', 'banana']
```

## Copy

### `copy() -> list[T]`

Gives a new list with the same items. In Rat, `b = a` is a copy too, but Rat stops you where a program would depend on that. See [Two names for one object](../15-differences-from-python.md#two-names-for-one-object).

```python
a = [1, 2]
b = a.copy()
b.append(3)
print(a, b)
```

```text
[1, 2] [1, 2, 3]
```
