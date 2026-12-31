# queue

Waiting lines: put values in at one end and take them out at the other. This module needs a Rat newer than 1.1.0.

```python
from queue import PriorityQueue, Queue

line: Queue[str] = Queue()
line.put("Ann")
line.put("Bob")
print(line.get(), line.qsize())

jobs: PriorityQueue[tuple[int, str]] = PriorityQueue()
jobs.put((3, "clean up"))
jobs.put((1, "put out the fire"))
while not jobs.empty():
    print(jobs.get())
```

```text
Ann 1
(1, 'put out the fire')
(3, 'clean up')
```

## Kinds

- `Queue(maxsize=0)` gives the oldest value first.
- `LifoQueue(maxsize=0)` gives the newest value first.
- `PriorityQueue(maxsize=0)` gives the smallest value first.
- `SimpleQueue()` is a `Queue` without a size limit.

With a `maxsize` above `0`, a queue holds that many values at most.

## Methods

### `put(item: T) -> None`

Adds a value.

### `get() -> T`

Takes a value out and gives it.

### `put_nowait(item: T) -> None`

### `get_nowait() -> T`

The same, but they raise `queue.Full` or `queue.Empty` if there is no room or no value. `put(item, block=False)` and `get(block=False)` do this too.

### `qsize() -> int`

### `empty() -> bool`

### `full() -> bool`

Tell how many values there are, and whether there are none or no room is left.

```python
import queue

q: queue.Queue[int] = queue.Queue(maxsize=1)
q.put(1)
try:
    q.put_nowait(2)
except queue.Full:
    print("full", q.full(), q.get())
try:
    q.get_nowait()
except queue.Empty:
    print("empty")
```

```text
full True 1
empty
```

In Python, `get` on an empty queue waits for another thread. In Rat, a queue belongs to one thread, so `get` would wait for ever and raises a `RuntimeError` instead. To share data between threads, see [threads](threads.md).
