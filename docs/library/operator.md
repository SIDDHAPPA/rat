# operator

The operators as functions, to give to `sorted`, `map` or `reduce`.

### `itemgetter(position)`

A function that gets one item, for sorting tuples and dicts.

### `attrgetter(name: str)`

A function that gets one field, for sorting objects.

```python
from operator import attrgetter, itemgetter


class Dog:
    name: str
    age: int


scores = [("ann", 7), ("bob", 9)]
print(sorted(scores, key=itemgetter(1), reverse=True))
dogs = [Dog("Rex", 5), Dog("Ada", 2)]
print([d.name for d in sorted(dogs, key=attrgetter("age"))])
```

```text
[('bob', 9), ('ann', 7)]
['Ada', 'Rex']
```

## Operators

| Function | The same as |
|---|---|
| `add(a, b)` `sub(a, b)` `mul(a, b)` | `a + b` `a - b` `a * b` |
| `truediv(a, b)` `floordiv(a, b)` `mod(a, b)` `pow(a, b)` | `a / b` `a // b` `a % b` `a ** b` |
| `neg(a)` | `-a` |
| `lt(a, b)` `le(a, b)` `gt(a, b)` `ge(a, b)` | `a < b` `a <= b` `a > b` `a >= b` |
| `eq(a, b)` `ne(a, b)` | `a == b` `a != b` |
| `and_(a, b)` `or_(a, b)` `xor(a, b)` | `a & b` `a \| b` `a ^ b` |
| `not_(a)` `truth(a)` | `not a` `bool(a)` |
| `contains(a, b)` | `b in a` |
| `getitem(a, b)` | `a[b]` |
| `concat(a, b)` | `a + b` for texts and lists |

```python
import operator
from functools import reduce

print(reduce(operator.mul, [2, 3, 4]), operator.add(1, 2), operator.contains([1, 2], 2))
```

```text
24 3 True
```
