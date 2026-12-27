# time

Measures time, and waits. For dates, see [`datetime`](datetime.md).

### `sleep(seconds: float) -> None`

Waits.

### `perf_counter() -> float`

A clock in seconds for measuring how long something takes. Only the difference of two values means something.

```python
import time

start = time.perf_counter()
time.sleep(0.02)
took = time.perf_counter() - start
print(took >= 0.02, took < 2)
```

```text
True True
```

### `perf_counter_ns() -> int`

The same in nanoseconds.

### `monotonic() -> float`

### `monotonic_ns() -> int`

In Rat the same clock as `perf_counter`.

### `time() -> float`

The seconds since 1 January 1970. This clock can jump when the computer sets its time.

### `time_ns() -> int`

The same in nanoseconds.
