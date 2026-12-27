# set

A set has each value only once, and knows at once if a value is in it. In Rat, a set is always sorted; in Python, its order is by chance. The type is `set[T]`.

```python
empty: set[int] = set()
print(empty, {3, 1, 3, 2}, set("hello"), {n % 3 for n in range(10)})
```

```text
set() {1, 2, 3} {'e', 'h', 'l', 'o'} {0, 1, 2}
```

## Operators

| Expression | Gives | The same as |
|---|---|---|
| `x in s` | is `x` in the set? | |
| `a \| b` | what is in either | `a.union(b)` |
| `a & b` | what is in both | `a.intersection(b)` |
| `a - b` | what is only in `a` | `a.difference(b)` |
| `a ^ b` | what is in just one of them | `a.symmetric_difference(b)` |
| `a <= b` | is all of `a` in `b`? | `a.issubset(b)` |
| `a >= b` | is all of `b` in `a`? | `a.issuperset(b)` |

```python
a = {1, 2, 3}
b = {3, 4}
print(a | b, a & b, a - b, a ^ b)
print(2 in a, {1, 2} <= a, a.isdisjoint({7, 8}))
```

```text
{1, 2, 3, 4} {3} {1, 2} {1, 2, 4}
True True True
```

The methods also take lists and other collections, while the operators need two sets.

## Change

### `add(x: T) -> None`

Adds a value. If it is there already, nothing changes.

### `remove(x: T) -> None`

Removes a value. Raises `KeyError` if it isn't there.

### `discard(x: T) -> None`

Removes a value if it is there.

### `pop() -> T`

Removes and gives one value. Raises `KeyError` if the set is empty.

### `clear() -> None`

Removes everything.

```python
s = {1, 2}
s.add(5)
s.add(5)
s.discard(100)
s.remove(1)
print(s)
```

```text
{2, 5}
```

### `update(items) -> None`

Adds all values of another collection.

### `intersection_update(items) -> None`

Keeps only what is also in the other collection.

### `difference_update(items) -> None`

Removes what is in the other collection.

### `symmetric_difference_update(items) -> None`

Keeps what is in just one of them.

```python
s = {1, 2, 3}
s.update([4, 5])
s.difference_update([1])
s.intersection_update([2, 3, 4])
print(s)
```

```text
{2, 3, 4}
```

## Compare

### `union(items) -> set[T]`

### `intersection(items) -> set[T]`

### `difference(items) -> set[T]`

### `symmetric_difference(items) -> set[T]`

Give a new set. See the [table of operators](#operators).

### `issubset(items) -> bool`

### `issuperset(items) -> bool`

### `isdisjoint(items) -> bool`

`isdisjoint` tells if the two have nothing in common.

### `copy() -> set[T]`

Gives a new set with the same values.

```python
print({1, 2}.union([2, 3]), {1, 2}.issubset([1, 2, 3]), {1, 2}.isdisjoint([3]))
```

```text
{1, 2, 3} True True
```

## Examples

Remove repeated items from a list, and keep its order:

```python
seen: set[str] = set()
names: list[str] = []
for name in ["Bob", "Ann", "Bob"]:
    if name not in seen:
        seen.add(name)
        names.append(name)
print(names)
```

```text
['Bob', 'Ann']
```
