# heapq

Keeps a list as a *heap*, so that its smallest item is always first and quick to take. Use it for tasks with priorities, or for shortest paths.

```python
import heapq

jobs: list[tuple[int, str]] = []
heapq.heappush(jobs, (3, "clean up"))
heapq.heappush(jobs, (1, "put out the fire"))
heapq.heappush(jobs, (2, "answer the phone"))
while jobs:
    priority, name = heapq.heappop(jobs)
    print(priority, name)
```

```text
1 put out the fire
2 answer the phone
3 clean up
```

The list isn't sorted; only `heap[0]` is sure to be the smallest item. To get the largest first, store negative numbers.

### `heappush(heap: list[T], item: T) -> None`

Adds an item.

### `heappop(heap: list[T]) -> T`

Removes and gives the smallest item. Raises `IndexError` if there is none.

### `heapify(items: list[T]) -> None`

Turns an ordinary list into a heap.

### `heappushpop(heap: list[T], item: T) -> T`

Adds an item, then takes the smallest. Faster than two calls.

### `heapreplace(heap: list[T], item: T) -> T`

Takes the smallest, then adds an item.

```python
import heapq

heap = [5, 3, 8, 1]
heapq.heapify(heap)
print(heap[0], heapq.heappushpop(heap, 0), heapq.heapreplace(heap, 9), heap[0])
```

```text
1 0 1 3
```

### `nsmallest(n: int, items: list[T]) -> list[T]`

### `nlargest(n: int, items: list[T]) -> list[T]`

The `n` smallest or largest items, in order. They work with any list, not only with a heap.

```python
import heapq

print(heapq.nsmallest(2, [5, 3, 8, 1]), heapq.nlargest(2, [5, 3, 8, 1]))
```

```text
[1, 3] [8, 5]
```
