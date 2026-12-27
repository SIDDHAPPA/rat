# dataclasses

In Rat, every class with fields gets its `__init__`, its text and `==` by itself, so you often don't need this module. It is there for code from Python, and for its options.

### `@dataclass(frozen=False, order=False)`

| Option | Meaning |
|---|---|
| `frozen=True` | objects can't be changed, and can be keys of a dict |
| `order=True` | objects can be compared with `<` and sorted, field by field |

```python
from dataclasses import dataclass, field


@dataclass(frozen=True, order=True)
class Version:
    major: int
    minor: int = 0


@dataclass
class Order:
    name: str
    items: list[str] = field(default_factory=list)


print(sorted([Version(2, 1), Version(1, 9), Version(2)]))
names = {Version(1): "old"}
order = Order("Ann")
order.items.append("tea")
print(names[Version(1)], order)
```

```text
[Version(major=1, minor=9), Version(major=2, minor=0), Version(major=2, minor=1)]
old Order(name='Ann', items=['tea'])
```

### `field(default=None, default_factory=None)`

Gives a field a default value, or a function that makes one, such as `list`.

### `replace(obj: T, **changes) -> T`

A copy of an object in which some fields have another value.

### `asdict(obj) -> dict`

The fields as a dict, with their names as keys.

### `astuple(obj) -> tuple`

The values of the fields as a tuple.

```python
from dataclasses import asdict, astuple, dataclass, replace


@dataclass
class Point:
    x: int
    y: int


p = Point(1, 2)
print(replace(p, y=5), asdict(p), astuple(p))
```

```text
Point(x=1, y=5) {'x': 1, 'y': 2} (1, 2)
```

More about classes is in [Classes](../07-classes.md).
