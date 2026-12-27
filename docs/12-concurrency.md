# 12. Threads and `async`

Use threads to compute on several processor cores at once. Use `async` for tasks that mostly wait.

## Threads

`spawn(function, arguments...)` runs a function in a thread of its own and gives a `Task`. `join()` waits for its result.

```python
def count_primes(start: int, stop: int) -> int:
    count = 0
    for n in range(max(start, 2), stop):
        if all(n % d != 0 for d in range(2, int(n ** 0.5) + 1)):
            count += 1
    return count


def main():
    tasks = [spawn(count_primes, i * 2500, (i + 1) * 2500) for i in range(4)]
    print(sum([t.join() for t in tasks]))
```

```text
1229
```

- Each thread has copies of its arguments. To share something that changes, use a `Mutex`.
- An exception in a thread is raised again by `join()`.
- The program waits for threads that were never joined, and shows their errors.

## Sharing with a `Mutex`

A `Mutex` holds a value that several threads can use, one at a time.

```python
def add_many(counter: Mutex[int], times: int) -> None:
    for _ in range(times):
        counter.set(counter.get() + 1)


def main():
    counter = Mutex(0)
    tasks = [spawn(add_many, counter, 1000) for _ in range(4)]
    for t in tasks:
        t.join()
    print(counter.get())
```

```text
4000
```

`m.set(m.get() + 1)` is a single step. For a change that takes several steps, hold the lock with `with`:

```python
def take(tickets: Mutex[int]) -> bool:
    with tickets:
        n = tickets.get()
        if n > 0:
            tickets.set(n - 1)
            return True
    return False


tickets = Mutex(2)
print(take(tickets), take(tickets), take(tickets))
```

```text
True True False
```

## `async` and `await`

`await` waits for an `async` function. `gather` runs several at the same time and gives their results in order.

```python
async def fetch(name: str, ms: int) -> str:
    sleep_ms(ms)
    return name.upper()


async def main():
    print(await fetch("one", 5))
    print(gather([fetch("two", 20), fetch("three", 10)]))
```

```text
ONE
['TWO', 'THREE']
```

While one task waits in `sleep_ms`, the others go on. `asyncio.run`, `asyncio.gather` and `asyncio.sleep` work too:

```python
import asyncio


async def work(n: int) -> int:
    await asyncio.sleep(0.01)
    return n * n


async def main():
    results = await asyncio.gather(work(2), work(3))
    print(results)


asyncio.run(main())
```

```text
[4, 9]
```

An `async` function that changes one of its arguments, or a method that changes its object, has to be awaited right where it is called.

Next: [Tools and Rust interop](13-tools-and-rust.md)
