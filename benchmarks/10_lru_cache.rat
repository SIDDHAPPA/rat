# LRU cache: a dict and a doubly linked list, as in a real cache.
class Entry:
    def __init__(self, key: int, value: int) -> None:
        self.key: int = key
        self.value: int = value
        self.prev: Entry | None = None
        self.next: Entry | None = None


class Cache:
    def __init__(self, size: int) -> None:
        self.size: int = size
        self.items: dict[int, Entry] = {}
        self.head: Entry = Entry(-1, 0)
        self.tail: Entry = Entry(-2, 0)
        self.head.next = self.tail
        self.tail.prev = self.head
        self.hits: int = 0
        self.misses: int = 0

    def unlink(self, e: Entry) -> None:
        before = e.prev
        after = e.next
        if before is not None and after is not None:
            before.next = after
            after.prev = before

    def add_first(self, e: Entry) -> None:
        first = self.head.next
        e.prev = self.head
        e.next = first
        self.head.next = e
        if first is not None:
            first.prev = e

    def get(self, key: int) -> int | None:
        e = self.items.get(key)
        if e is None:
            self.misses += 1
            return None
        self.hits += 1
        self.unlink(e)
        self.add_first(e)
        return e.value

    def put(self, key: int, value: int) -> None:
        if key in self.items:
            self.unlink(self.items[key])
        elif len(self.items) >= self.size:
            last = self.tail.prev
            if last is not None:
                self.unlink(last)
                del self.items[last.key]
        e = Entry(key, value)
        self.items[key] = e
        self.add_first(e)

    def newest(self, n: int) -> list[int]:
        out: list[int] = []
        cur = self.head.next
        while cur is not None and cur.key >= 0 and len(out) < n:
            out.append(cur.key)
            cur = cur.next
        return out


def main() -> None:
    cache = Cache(5000)
    seed = 11
    total = 0
    for _ in range(2000000):
        seed = (seed * 48271) % 2147483647
        key = seed % 3000 if seed // 3000 % 4 > 0 else seed % 40000
        value = cache.get(key)
        if value is None:
            value = key * key % 9973
            cache.put(key, value)
        total += value
    print("hits:", cache.hits, "misses:", cache.misses, "total:", total)
    print("kept:", len(cache.items), "newest:", cache.newest(10))


main()
