# asyncio

Runs tasks that mostly wait, at the same time. For an introduction, see [Threads and `async`](../12-concurrency.md#async-and-await).

```python
import asyncio


async def fetch(name: str, seconds: float) -> str:
    await asyncio.sleep(seconds)
    return name.upper()


async def main():
    print(await asyncio.gather(fetch("slow", 0.03), fetch("fast", 0.01)))


asyncio.run(main())
```

```text
['SLOW', 'FAST']
```

### `run(main())`

Starts an `async` function and waits until it is done. In Rat you can leave it out: an `async def main()` runs by itself.

### `gather(*tasks) -> list[T]`

Runs several calls at the same time, and gives their results in the order of the calls. All results have the same type.

### `sleep(seconds: float)`

Waits, while other tasks go on. Use it with `await`.

Other parts of Python's `asyncio`, such as `create_task`, queues and network connections, aren't in Rat. For a web server, see [`web`](web.md). To get data from other servers, see [`requests`](requests.md).
