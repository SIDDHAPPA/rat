# 5. Lists, dicts, sets and tuples

| Type | Example | Order | Can be changed |
|---|---|---|---|
| `list[T]` | `[1, 2, 3]` | as added | yes |
| `dict[K, V]` | `{"a": 1}` | as added | yes |
| `set[T]` | `{1, 2}` | sorted | yes |
| `tuple[A, B]` | `(1, "a")` | fixed | no |

All items of a list, set or dict have the same type. An empty one gets its type from how it is used, or from you: `names: list[str] = []`.

## Lists

```python
xs = [5, 3, 8]
xs.append(1)
xs.insert(0, 9)
xs.extend([2, 2])
print(xs, len(xs), xs[0], xs[-1])
print(xs.pop(), xs.pop(0), xs)
xs.remove(3)
print(xs, xs.index(8), xs.count(2), 8 in xs)
xs.sort()
print(xs)
xs.reverse()
print(xs, sum(xs), min(xs), max(xs))
print([0] * 3, [1] + [2, 3], [1, 2] == [1, 2], [1, 2] < [1, 3])
```

```text
[9, 5, 3, 8, 1, 2, 2] 7 9 2
2 9 [5, 3, 8, 1, 2]
[5, 8, 1, 2] 1 1 True
[1, 2, 5, 8]
[8, 5, 2, 1] 16 1 8
[0, 0, 0] [1, 2, 3] True True
```

| Method | What it does |
|---|---|
| `append(x)`, `insert(i, x)`, `extend(items)` | add |
| `pop()`, `pop(i)`, `remove(x)`, `clear()` | remove |
| `index(x)`, `count(x)` | search |
| `sort(key=, reverse=)`, `reverse()` | change the order |
| `copy()` | a new list with the same items |

An index outside the list raises `IndexError`.

### Slices

`xs[start:stop:step]` gives a new list. Each part can be left out.

```python
xs = [0, 1, 2, 3, 4, 5]
print(xs[1:4], xs[:2], xs[4:], xs[-2:], xs[::2], xs[::-1])
xs[1:3] = [10, 20, 30]
print(xs)
del xs[:2]
print(xs)
```

```text
[1, 2, 3] [0, 1] [4, 5] [4, 5] [0, 2, 4] [5, 4, 3, 2, 1, 0]
[0, 10, 20, 30, 3, 4, 5]
[20, 30, 3, 4, 5]
```

### Lists of lists

```python
grid = [[0] * 3 for _ in range(2)]
grid[1][2] = 7
print(grid)
for row in grid:
    print(" ".join([str(v) for v in row]))
```

```text
[[0, 0, 0], [0, 0, 7]]
0 0 0
0 0 7
```

## Unpacking

```python
first, *rest = [1, 2, 3]
print(first, rest)
a, b = "key=value".split("=")
print(a, b)
print([*rest, 4], {**{"x": 1}, **{"y": 2}})
```

```text
1 [2, 3]
key value
[2, 3, 4] {'x': 1, 'y': 2}
```

## Tuples

A tuple has a fixed number of values, which can have different types.

```python
point = (3, 4)
x, y = point
person: tuple[str, int] = ("Ann", 30)
print(point[0], x + y, person[0], len(person))
print((1, "b") < (2, "a"))
```

```text
3 7 Ann 2
True
```

## Dicts

```python
stock = {"tea": 5, "cake": 2}
stock["milk"] = 7
stock["tea"] += 1
print(stock, len(stock), "tea" in stock)
print(stock["tea"], stock.get("rice", 0))
del stock["cake"]
print(list(stock.keys()), list(stock.values()))
for name, count in stock.items():
    print(name, count)
print(stock.pop("milk"), stock)
stock.update({"rice": 1})
stock.setdefault("salt", 9)
print(stock, stock | {"tea": 0})
```

```text
{'tea': 6, 'cake': 2, 'milk': 7} 3 True
6 0
['tea', 'milk'] [6, 7]
tea 6
milk 7
7 {'tea': 6}
{'tea': 6, 'rice': 1, 'salt': 9} {'tea': 0, 'rice': 1, 'salt': 9}
```

| Method | What it does |
|---|---|
| `d[k]` | the value of `k`; raises `KeyError` if there is none |
| `get(k)` | the value, or `None` |
| `get(k, other)` | the value, or `other` |
| `keys()`, `values()`, `items()` | for loops and lists |
| `pop(k)`, `popitem()`, `clear()` | remove |
| `setdefault(k, v)`, `update(other)` | add |
| `copy()` | a new dict with the same items |

Keys can be `int`, `str`, `bool`, enum members, tuples of these, and objects of frozen dataclasses or of classes with `__eq__` and `__hash__`.

## Sets

A set has each value once. In Rat it is sorted.

```python
a = {3, 1, 2, 3}
b = {2, 3, 4}
a.add(9)
a.discard(100)
print(a, len(a), 2 in a)
print(a | b, a & b, a - b, a ^ b)
print({1, 2}.issubset(b | {1}), set("hello"))
empty: set[int] = set()
print(len(empty))
```

```text
{1, 2, 3, 9} 4 True
{1, 2, 3, 4, 9} {2, 3} {1, 9} {1, 4, 9}
True {'e', 'h', 'l', 'o'}
0
```

Methods: `add`, `remove` (raises `KeyError` if missing), `discard`, `pop`, `clear`, `copy`, `update`, `union`, `intersection`, `difference`, `symmetric_difference`, `issubset`, `issuperset`, `isdisjoint`, and `intersection_update`, `difference_update`, `symmetric_difference_update`.

## Comprehensions

A short way to build a list, set or dict from something else:

```python
print([n * n for n in range(6) if n % 2 == 0])
print({len(w) for w in ["a", "bb", "cc"]})
print({w: len(w) for w in ["tea", "cake"]})
print([(x, y) for x in range(2) for y in "ab"])
print(sum(n * n for n in range(4)), any(n > 2 for n in [1, 2, 3]))
```

```text
[0, 4, 16]
{1, 2}
{'tea': 3, 'cake': 4}
[(0, 'a'), (0, 'b'), (1, 'a'), (1, 'b')]
14 True
```

The form without brackets works as the only argument of `sum`, `min`, `max`, `any`, `all`, `sorted`, `list`, `set`, `join` and `extend`.

## Sorting

`sorted` gives a new list. `list.sort` changes the list. Items with the same key keep their order.

```python
words = ["pear", "fig", "banana"]
print(sorted(words), sorted(words, reverse=True))
print(sorted(words, key=len), max(words, key=len))

sales = {"tea": 5, "cake": 9, "milk": 5}
print(sorted(sales.items(), key=lambda pair: (-pair[1], pair[0])))
```

```text
['banana', 'fig', 'pear'] ['pear', 'fig', 'banana']
['fig', 'pear', 'banana'] banana
[('cake', 9), ('milk', 5), ('tea', 5)]
```

## `map` and `filter`

```python
print(map(lambda x: x * 2, [1, 2, 3]))
print(filter(lambda x: x > 1, [1, 2, 3]))
```

```text
[2, 4, 6]
[2, 3]
```

In Rat they give a list.

## Copies

`b = a` doesn't make a second name for the same list, as Python does. Where the difference would matter, the program doesn't compile. Use `a.copy()` or `a[:]` for a copy. See [Differences from Python](15-differences-from-python.md#two-names-for-one-object).

More kinds of collections, such as `deque` and `Counter`, are in the [standard library](14-standard-library.md).

Next: [Text](06-text.md)
