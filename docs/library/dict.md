# dict

A dict stores a value for each key, and finds it at once, however large the dict is. It keeps the order in which keys were added. The type is `dict[K, V]`, such as `dict[str, int]`.

```python
empty: dict[str, int] = {}
stock = {"tea": 5, "cake": 2}
lengths = {w: len(w) for w in ["fig", "pear"]}
print(empty, stock, lengths)
```

```text
{} {'tea': 5, 'cake': 2} {'fig': 3, 'pear': 4}
```

Keys can be `int`, `str`, `bool`, enum members, tuples of these, and objects of frozen dataclasses or of classes with `__eq__` and `__hash__`.

## Operators

| Expression | Gives |
|---|---|
| `d[k]` | the value of `k`; `KeyError` if there is none |
| `d[k] = v` | sets or replaces a value |
| `del d[k]` | removes a key; `KeyError` if there is none |
| `k in d` | is there such a key? |
| `len(d)` | the number of keys |
| `a \| b` | a new dict with both; `b` wins |
| `for k in d:` | goes through the keys |

```python
stock = {"tea": 5}
stock["cake"] = 2
stock["tea"] += 1
print(stock, "tea" in stock, len(stock), stock | {"tea": 0})
try:
    print(stock["rice"])
except KeyError as e:
    print("no", e)
```

```text
{'tea': 6, 'cake': 2} True 2 {'tea': 0, 'cake': 2}
no 'rice'
```

## Read

### `get(key: K, default: V = None) -> V | None`

Gives the value, or `default` if there is no such key. Without `default` it gives `None`, so check for that.

```python
stock = {"tea": 5}
print(stock.get("tea", 0), stock.get("rice", 0), stock.get("rice"))
```

```text
5 0 None
```

### `keys()`

### `values()`

### `items()`

For loops, and to make lists. `items()` gives pairs.

```python
stock = {"tea": 5, "cake": 2}
for name, count in stock.items():
    print(name, count)
print(list(stock.keys()), sum(stock.values()))
print(sorted(stock.items(), key=lambda pair: pair[1]))
```

```text
tea 5
cake 2
['tea', 'cake'] 7
[('cake', 2), ('tea', 5)]
```

## Add

### `setdefault(key: K, default: V) -> V`

Gives the value of `key`. If there is none, it stores `default` first.

```python
groups: dict[str, list[str]] = {}
for word in ["ant", "bee", "ape"]:
    groups.setdefault(word[0], []).append(word)
print(groups)
```

```text
{'a': ['ant', 'ape'], 'b': ['bee']}
```

### `update(other) -> None`

Adds all pairs of another dict. Keys that exist get the new value.

```python
stock = {"tea": 5, "cake": 2}
stock.update({"cake": 9, "milk": 1})
print(stock)
```

```text
{'tea': 5, 'cake': 9, 'milk': 1}
```

## Remove

### `pop(key: K, default: V = None) -> V`

Removes a key and gives its value. If there is no such key, it gives `default`, or raises `KeyError` if you gave none.

### `popitem() -> tuple[K, V]`

Removes and gives the pair that was added last.

### `clear() -> None`

Removes everything.

```python
stock = {"tea": 5, "cake": 2, "milk": 1}
print(stock.pop("cake"), stock.pop("rice", 0), stock.popitem(), stock)
stock.clear()
print(stock)
```

```text
2 0 ('milk', 1) {'tea': 5}
{}
```

> **Careful:** adding or removing keys while a `for` loop goes through the dict raises a `RuntimeError`. Loop over a list of the keys instead: `for k in list(d):`.

## Copy

### `copy() -> dict[K, V]`

Gives a new dict with the same pairs.

> **See also:** [`Counter`](collections.md#counter) to count things, and [`defaultdict`](collections.md#defaultdict) for values that start by themselves.
