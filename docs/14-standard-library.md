# 14. Standard library

These modules are built into Rat. They work like Python's modules of the same name, and have the parts listed here. Only what a program uses ends up in it.

[asyncio](#asyncio) · [bisect](#bisect) · [collections](#collections) · [copy](#copy) · [csv](#csv) · [dataclasses](#dataclasses) · [datetime](#datetime) · [functools](#functools) · [glob](#glob) · [heapq](#heapq) · [itertools](#itertools) · [json](#json) · [logging](#logging) · [math](#math) · [operator](#operator) · [os](#os-and-ospath) · [pathlib](#pathlib) · [random](#random) · [re](#re) · [statistics](#statistics) · [string](#string) · [sys](#sys) · [textwrap](#textwrap) · [time](#time)

`abc`, `enum` and `typing` can be imported too. `Callable`, `Iterator`, `Optional`, `Union`, `Protocol` and `Enum` work without an import.

## math

Functions: `sqrt` `cbrt` `floor` `ceil` `trunc` `fabs` `fmod` `pow` `exp` `expm1` `log` `log2` `log10` `log1p` `sin` `cos` `tan` `asin` `acos` `atan` `atan2` `sinh` `cosh` `tanh` `degrees` `radians` `hypot` `isnan` `isinf` `isfinite` `isclose` `gcd` `lcm` `factorial` `comb` `perm` `isqrt` `prod`. Constants: `pi` `e` `tau` `inf` `nan`.

```python
import math

print(math.sqrt(2.0), math.floor(2.7), math.ceil(2.1))
print(math.gcd(12, 18), math.factorial(5), math.comb(5, 2), math.isqrt(17))
print(f"{math.sin(math.pi / 2):.1f} {math.log(math.e):.1f} {math.degrees(math.pi):.0f}")
```

```text
1.4142135623730951 2 3
6 120 10 4
1.0 1.0 180
```

## random

Functions: `seed` `random` `randint` `randrange` `uniform` `gauss` `expovariate` `choice` `choices` `sample` `shuffle`.

```python
import random

random.seed(1)
n = random.randint(1, 6)
print(1 <= n <= 6, 0.0 <= random.random() < 1.0)
cards = [1, 2, 3, 4]
random.shuffle(cards)
print(sorted(cards), random.choice(["a", "a"]), len(random.sample(cards, 2)))
```

```text
True True
[1, 2, 3, 4] a 2
```

## collections

```python
from collections import Counter, defaultdict, deque

queue = deque([1, 2])
queue.append(3)
queue.appendleft(0)
print(queue.popleft(), queue.pop(), len(queue), queue)

groups: defaultdict[str, list[str]] = defaultdict(list)
for word in ["ant", "bee", "ape"]:
    groups[word[0]].append(word)
print(groups["a"], groups["b"])

counts = Counter("banana")
print(counts["a"], counts["z"], counts.most_common(2))
```

```text
0 3 2 deque([1, 2])
['ant', 'ape'] ['bee']
3 0 [('a', 3), ('n', 2)]
```

- `deque`: `append` `appendleft` `pop` `popleft` `extend` `extendleft` `insert` `remove` `index` `count` `rotate` `reverse` `copy` `clear`.
- `Counter`: `most_common` `update` `subtract` `elements` `total` `copy`, and `+` and `-`.
- `defaultdict` and `OrderedDict`: like `dict`, which also keeps its order.

## heapq

Functions: `heappush` `heappop` `heapify` `heappushpop` `heapreplace` `nsmallest` `nlargest`.

```python
import heapq

heap: list[tuple[int, str]] = []
heapq.heappush(heap, (3, "low"))
heapq.heappush(heap, (1, "urgent"))
print(heapq.heappop(heap), heapq.nlargest(2, [4, 9, 1]))
```

```text
(1, 'urgent') [9, 4]
```

## bisect

Functions: `bisect` `bisect_left` `bisect_right` `insort` `insort_left` `insort_right`.

```python
import bisect

xs = [10, 20, 20, 30]
print(bisect.bisect_left(xs, 20), bisect.bisect_right(xs, 20))
bisect.insort(xs, 25)
print(xs)
```

```text
1 3
[10, 20, 20, 25, 30]
```

## itertools

Functions: `count` `cycle` `repeat` `chain` `chain.from_iterable` `islice` `takewhile` `dropwhile` `filterfalse` `compress` `pairwise` `accumulate` `product` `combinations` `combinations_with_replacement` `permutations`.

```python
import itertools

print(list(itertools.combinations([1, 2, 3], 2)))
print(list(itertools.product([1, 2], ["a", "b"])))
print(list(itertools.chain([1], [2, 3])), list(itertools.accumulate([1, 2, 3])))
print(list(itertools.islice(itertools.count(5), 3)), list(itertools.pairwise([1, 2, 3])))
```

```text
[(1, 2), (1, 3), (2, 3)]
[(1, 'a'), (1, 'b'), (2, 'a'), (2, 'b')]
[1, 2, 3] [1, 3, 6]
[5, 6, 7] [(1, 2), (2, 3)]
```

The number of items of `combinations` and `permutations` must be written as `2` or `3`. `product` takes two or three lists, or one with `repeat=2`.

## functools

`reduce` `partial` `cache` `lru_cache` `wraps`. `partial` works with a function made with `def`.

```python
from functools import partial, reduce


def power(base: int, exponent: int) -> int:
    return base ** exponent


square = partial(power, exponent=2)
print(square(7), reduce(lambda a, b: a * b, [1, 2, 3, 4]))
```

```text
49 24
```

## operator

`itemgetter` `attrgetter`, and functions for the operators: `add` `sub` `mul` `truediv` `floordiv` `mod` `pow` `neg` `lt` `le` `gt` `ge` `eq` `ne` `and_` `or_` `xor` `not_` `contains` `getitem` `concat` `truth`.

```python
from operator import itemgetter

print(sorted([("b", 1), ("a", 2)], key=itemgetter(0)))
```

```text
[('a', 2), ('b', 1)]
```

## json

`dumps` `loads` `dump` `load`, and `JSONDecodeError`. `loads` needs to know the type that it reads. `dumps` writes built-in types, not objects of classes.

```python
import json

print(json.dumps({"name": "Ann", "tags": "a,b"}), json.dumps([1, 2, 3]))
data: dict[str, int] = json.loads('{"tea": 2, "cake": 4}')
print(data["cake"])
try:
    bad: list[int] = json.loads("[1, 2")
except json.JSONDecodeError:
    print("not JSON")
```

```text
{"name": "Ann", "tags": "a,b"} [1, 2, 3]
4
not JSON
```

## csv

`reader` `writer` `DictReader` `DictWriter`, with `delimiter` and `quotechar`.

```python
import csv
import os

with open("people.csv", "w") as f:
    w = csv.writer(f)
    w.writerow(["name", "age"])
    w.writerow(["Ann, A.", 30])

with open("people.csv") as f:
    for row in csv.DictReader(f):
        print(row["name"], int(row["age"]) + 1)
os.remove("people.csv")
```

```text
Ann, A. 31
```

## re

Functions: `search` `match` `fullmatch` `findall` `finditer` `split` `sub` `subn` `escape` `compile`. Flags: `IGNORECASE` (`I`), `MULTILINE` (`M`), `DOTALL` (`S`), `VERBOSE` (`X`). A match has `group` `groups` `groupdict` `start` `end` `span`; `groups()` gives a list.

```python
import re

m = re.search(r"(?P<year>\d{4})-(\d\d)", "born 1990-05")
if m:
    print(m.group(0), m.group("year"), m.group(2), m.span())
print(re.findall(r"\d+", "3 cats, 12 dogs"), re.sub(r"\s+", " ", "a   b"))
print(re.split(r"[,;]", "a,b;c"), re.match(r"x", "abc") is None)
```

```text
1990-05 1990 05 (5, 12)
['3', '12'] a b
['a', 'b', 'c'] True
```

`search` and `match` can give `None`, so check that first. A program that does very many small matches can be slower than in Python.

## datetime

`date` `datetime` `timedelta`, without time zones.

```python
from datetime import date, datetime, timedelta

d = date(2024, 2, 28)
print(d + timedelta(days=2), d.weekday(), d.strftime("%d %B %Y"))
print((date(2024, 12, 25) - d).days)
t = datetime.strptime("2024-05-01 14:30", "%Y-%m-%d %H:%M")
print(t, t.hour, (t + timedelta(hours=10)).isoformat())
```

```text
2024-03-01 2 28 February 2024
301
2024-05-01 14:30:00 14 2024-05-02T00:30:00
```

## time

`time` `time_ns` `perf_counter` `perf_counter_ns` `monotonic` `monotonic_ns` `sleep`.

```python
import time

start = time.perf_counter()
time.sleep(0.01)
print(time.perf_counter() - start >= 0.01)
```

```text
True
```

## statistics

`mean` `fmean` `geometric_mean` `median` `median_low` `median_high` `mode` `multimode` `variance` `pvariance` `stdev` `pstdev`. The functions that calculate take a `list[float]`, and `mean` always gives a `float`. `mode`, `multimode`, `median_low` and `median_high` also take other types, but `mode` and `multimode` don't work with `float`s.

```python
import statistics

xs = [2.0, 4.0, 4.0, 6.0]
print(statistics.mean(xs), statistics.median(xs), round(statistics.stdev(xs), 3))
print(statistics.mode(["a", "b", "a"]))
```

```text
4.0 4.0 1.633
a
```

## string

`ascii_lowercase` `ascii_uppercase` `ascii_letters` `digits` `hexdigits` `octdigits` `punctuation`.

```python
import string

print(string.ascii_lowercase[:5], string.digits)
```

```text
abcde 0123456789
```

## textwrap

`wrap` `fill` `shorten` `dedent` `indent`.

```python
import textwrap

print(textwrap.fill("Rat checks the types before it runs.", width=20))
print(textwrap.shorten("a long line of words", width=14))
```

```text
Rat checks the types
before it runs.
a long [...]
```

## os and os.path

- `os`: `getcwd` `chdir` `listdir` `walk` `mkdir` `makedirs` `remove` `unlink` `rmdir` `rename` `replace` `getenv` `environ` `getpid` `cpu_count` `sep` `linesep` `name`.
- `os.path`: `join` `split` `splitext` `basename` `dirname` `exists` `isfile` `isdir` `isabs` `abspath` `normpath` `relpath` `realpath` `expanduser` `getsize` `getmtime`.
- Only in Rat: `os.read_text(path)` and `os.write_text(path, text)`.

```python
import os

path = os.path.join("logs", "app.txt")
print(path, os.path.basename(path), os.path.splitext(path))
print(os.path.exists(path), os.getenv("NO_SUCH_NAME", "unset"))
```

```text
logs/app.txt app.txt ('logs/app', '.txt')
False unset
```

## pathlib

`Path` has:

- parts: `name` `stem` `suffix` `parent` `parents` `parts` (a list), `with_name` `with_suffix` `joinpath` and `/`
- questions: `exists` `is_file` `is_dir` `is_absolute` `match`
- files: `read_text` `write_text` `open` `touch` `unlink` `rename`
- folders: `mkdir` `rmdir` `iterdir` `glob` `rglob`
- others: `Path.cwd()` `Path.home()` `resolve` `absolute` `expanduser` `relative_to` `as_posix`

There is an example in [Modules and files](11-modules-and-files.md#paths-and-folders).

## glob

`glob.glob("*.txt")`, also with `recursive=True` and `**`.

## sys

`argv` `exit` `stdin` `stdout` `stderr` `platform` `maxsize` `byteorder` `getrecursionlimit`. `setrecursionlimit` is accepted, but has no effect.

```python
import sys

print("a warning", file=sys.stderr)
print(sys.maxsize)
```

```text
a warning
9223372036854775807
```

## logging

`debug` `info` `warning` `error` `critical` `exception` `log` `basicConfig` `getLogger`, and the levels `DEBUG` to `CRITICAL`. Messages go to the error output or to a file.

```python
import logging

logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
logging.info("started %d jobs", 3)
logging.debug("not shown")
logging.getLogger("db").error("lost")
```

```text
INFO started 3 jobs
ERROR lost
```

## copy

`copy` and `deepcopy`. In Rat both give a full copy of ordinary values.

## dataclasses

`dataclass` `field` `replace` `asdict` `astuple`. See [Classes](07-classes.md#dataclasses).

## asyncio

`run` `gather` `sleep`. See [Threads and `async`](12-concurrency.md#async-and-await).

## Not included

`argparse`, `contextlib`, `threading` (use `spawn` and `Mutex`), `hashlib`, `subprocess`, `socket` and anything for the web. Python packages such as `numpy` and `requests` don't work in Rat. For Rust crates, see [Tools and Rust interop](13-tools-and-rust.md#using-rust-crates).

Next: [Differences from Python](15-differences-from-python.md)
