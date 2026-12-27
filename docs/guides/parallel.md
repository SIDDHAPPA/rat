# Run work in parallel

## Split the work over threads

Cut the work in parts, start a thread for each with `spawn`, and join the results. Rat threads run at the same time on different processor cores.

```python
def count_primes(start: int, stop: int) -> int:
    return sum(1 for n in range(max(start, 2), stop) if all(n % d for d in range(2, int(n ** 0.5) + 1)))


def main():
    size = 5_000
    tasks = [spawn(count_primes, i * size, (i + 1) * size) for i in range(4)]
    print(sum(t.join() for t in tasks))
```

```text
2262
```

Use about as many threads as there are cores: [`os.cpu_count()`](../library/os.md#cpu_count). Each thread should have work for at least some milliseconds, as starting one takes time too.

## Give parts of a list

```python
def total_length(words: list[str]) -> int:
    return sum(len(w) for w in words)


def main():
    words = ["tea", "cake", "milk", "bread", "rice"]
    size = 2
    parts = [words[i:i + size] for i in range(0, len(words), size)]
    tasks = [spawn(total_length, part) for part in parts]
    print(sum(t.join() for t in tasks))
```

```text
20
```

## Collect results in one place

The easiest way is to return them, as above. If threads have to change something together, use a [`Mutex`](../library/threads.md#Mutex):

```python
def collect(found: Mutex[list[int]], start: int) -> None:
    for n in range(start, start + 10):
        if n % 7 == 0:
            with found:
                xs = found.get()
                xs.append(n)
                found.set(xs)


def main():
    found = Mutex([0])
    tasks = [spawn(collect, found, start) for start in [1, 11, 21]]
    for t in tasks:
        t.join()
    print(sorted(found.get()))
```

```text
[0, 7, 14, 21, 28]
```

`get` copies the value, so for large lists it is much faster to let each thread return its own.

## Handle errors

`join` raises the exception of the thread again:

```python
def half(n: int) -> int:
    if n % 2 == 1:
        raise ValueError(f"{n} is odd")
    return n // 2


def main():
    for task in [spawn(half, n) for n in [4, 5]]:
        try:
            print(task.join())
        except ValueError as e:
            print("failed:", e)
```

```text
2
failed: 5 is odd
```

## Wait for many things at once

If tasks mostly wait, use `async` and `gather`. See [Threads and `async`](../12-concurrency.md#async-and-await).
