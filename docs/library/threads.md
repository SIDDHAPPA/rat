# Threads and tasks

These are built into Rat, without an import. Python doesn't have them. For an introduction, see [Threads and `async`](../12-concurrency.md).

## Threads

### `spawn(function, *args) -> Task[T]`

Runs `function(*args)` in a thread of its own, and goes on at once. The thread gets copies of the arguments, so it can't change yours by accident.

### `Task.join() -> T`

Waits until the thread is done, and gives what the function returned. If the function raised an exception, `join` raises it again.

```python
def slow_square(n: int) -> int:
    sleep_ms(10)
    return n * n


def main():
    tasks = [spawn(slow_square, n) for n in [2, 3, 4]]
    print([t.join() for t in tasks])
```

```text
[4, 9, 16]
```

## Shared values

### `Mutex(value: T)`

Holds a value that several threads can use, one at a time.

### `Mutex.get() -> T`

Gives a copy of the value.

### `Mutex.set(value: T) -> None`

Replaces the value. `m.set(m.get() + 1)` is a single step: no other thread can come in between.

```python
def add(counter: Mutex[int], times: int) -> None:
    for _ in range(times):
        counter.set(counter.get() + 1)


def main():
    counter = Mutex(0)
    tasks = [spawn(add, counter, 500) for _ in range(4)]
    for t in tasks:
        t.join()
    print(counter.get())
```

```text
2000
```

If a change needs several steps, hold the lock with `with`:

```python
def reserve(seats: Mutex[int]) -> bool:
    with seats:
        free = seats.get()
        if free == 0:
            return False
        seats.set(free - 1)
        return True
```

## Waiting

### `gather(tasks: list) -> list[T]`

Runs several `async` calls at the same time, and gives their results in order.

### `sleep_ms(ms: int) -> None`

Waits for some milliseconds. In an `async` function, other tasks go on meanwhile.

```python
async def load(name: str) -> str:
    sleep_ms(10)
    return name.upper()


async def main():
    print(gather([load("a"), load("b")]))
```

```text
['A', 'B']
```
