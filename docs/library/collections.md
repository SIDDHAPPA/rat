# collections

More kinds of collections, for jobs that `list` and `dict` do less well.

| Type | Use it for |
|---|---|
| [`Counter`](#counter) | counting things |
| [`defaultdict`](#defaultdict) | a dict whose values start by themselves |
| [`deque`](#deque) | a queue: fast at both ends |
| [`OrderedDict`](#ordereddict) | a dict in which you can move keys to the end |

## Counter

### `Counter(items=None)`

A dict that counts. Something that was never counted gives `0`, not an error.

```python
from collections import Counter

votes = Counter(["tea", "milk", "tea"])
votes["juice"] += 1
print(votes["tea"], votes["water"], votes.most_common(1), votes.total())
print(Counter("banana"))
```

```text
2 0 [('tea', 2)] 4
Counter({'a': 3, 'n': 2, 'b': 1})
```

### `Counter.most_common(n: int = None) -> list[tuple[T, int]]`

The items with their counts, from the highest down; all of them, or the first `n`.

### `Counter.update(items) -> None`

Counts more items.

### `Counter.subtract(items) -> None`

Takes items away. Counts can become negative.

### `Counter.elements() -> list[T]`

Every item as often as it was counted.

### `Counter.total() -> int`

The sum of all counts.

### `Counter.copy() -> Counter[T]`

```python
from collections import Counter

a = Counter("aab")
a.update("bbb")
print(a, a.total(), sorted(a.elements()))
print(a + Counter("a"), a - Counter("bb"))
a.subtract("a")
print(a["a"])
```

```text
Counter({'b': 4, 'a': 2}) 6 ['a', 'a', 'b', 'b', 'b', 'b']
Counter({'b': 4, 'a': 3}) Counter({'a': 2, 'b': 2})
1
```

`+` adds counts, `-` subtracts them and keeps what is above zero, `&` takes the smaller and `|` the larger count.

## defaultdict

### `defaultdict(default_factory)`

A dict that makes a value when a key is used for the first time. Give it the type of the values, such as `int`, `list` or `set`, or a function without parameters.

```python
from collections import defaultdict

by_length: defaultdict[int, list[str]] = defaultdict(list)
for word in ["fig", "pear", "nut"]:
    by_length[len(word)].append(word)
print(by_length[3], by_length[4], 9 in by_length)

points: defaultdict[str, int] = defaultdict(int)
points["ann"] += 5
print(points["ann"], points["bob"])
```

```text
['fig', 'nut'] ['pear'] False
5 0
```

It also has everything that a [`dict`](dict.md) has. Reading a missing key with `d[k]` adds it; `d.get(k)` doesn't.

## deque

### `deque(items=None, maxlen: int = None)`

A row of items that is fast at both ends. Taking the first item from a long `list` is slow, from a `deque` it isn't. With `maxlen`, it drops items at the other end when it is full.

```python
from collections import deque

queue = deque(["ann", "bob"])
queue.append("cid")
print(queue.popleft(), len(queue), queue[0])

last_three: deque[int] = deque(maxlen=3)
for n in range(6):
    last_three.append(n)
print(last_three)
```

```text
ann 2 bob
deque([3, 4, 5], maxlen=3)
```

### `deque.append(x: T) -> None`

### `deque.appendleft(x: T) -> None`

Add an item on the right or on the left.

`d[0]` is the first item and `d[-1]` the last one. An item that can be changed is changed in the deque itself:

```python
from collections import deque

d = deque([[1], [2]])
d[0].append(5)
d[-1][0] = 7
print(d)
```

```text
deque([[1, 5], [7]])
```

In a loop, use the index for that: `for i in range(len(d)): d[i].append(0)`.

### `deque.pop() -> T`

### `deque.popleft() -> T`

Remove and give the item on the right or on the left. They raise `IndexError` if there is none.

### `deque.extend(items) -> None`

### `deque.extendleft(items) -> None`

Add several items. `extendleft` adds them one by one, so they end up the other way around.

### `deque.rotate(n: int = 1) -> None`

Moves all items `n` places to the right, and the ones that fall off to the left.

### `deque.insert(i: int, x: T) -> None`

### `deque.remove(x: T) -> None`

### `deque.index(x: T) -> int`

### `deque.count(x: T) -> int`

### `deque.reverse() -> None`

### `deque.copy() -> deque[T]`

### `deque.clear() -> None`

These work like the methods of a [`list`](list.md).

```python
from collections import deque

d = deque([1, 2, 3, 4])
d.rotate(1)
print(d)
d.extendleft([8, 9])
print(d, d.index(4), 3 in d)
```

```text
deque([4, 1, 2, 3])
deque([9, 8, 4, 1, 2, 3]) 2 True
```

## OrderedDict

### `OrderedDict()`

An ordinary `dict` in Rat, which keeps its order too. Its extra method also works for every dict. `print` shows it as a dict, so without the word `OrderedDict`.

### `OrderedDict.move_to_end(key: K, last: bool = True) -> None`

Moves a key to the end, or with `last=False` to the start. With this you can write a cache that forgets what wasn't used for the longest time.

```python
from collections import OrderedDict

seen: OrderedDict[str, int] = OrderedDict()
seen["a"] = 1
seen["b"] = 2
seen.move_to_end("a")
print(list(seen.keys()))
```

```text
['b', 'a']
```
