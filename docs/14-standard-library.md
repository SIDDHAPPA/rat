# 14. Standard library

Everything that comes with Rat. The modules work like Python's modules of the same name, and have the parts that these pages list. Only what a program uses ends up in it.

Import a module before you use it: `import math`, or `from math import sqrt`.

## Built in, no import

| | |
|---|---|
| [Built-in functions](library/functions.md) | `print`, `len`, `sorted`, `range` and all other built-in functions |
| [Numbers](library/numbers.md) | `int`, `float`, `bool` and their operators |
| [`str`](library/str.md) | text and its methods |
| [`list`](library/list.md) | items in order |
| [`bytes`](library/bytes.md) | raw data, such as a picture |
| [`tuple`](library/tuple.md) | a fixed number of values |
| [`dict`](library/dict.md) | find a value by its key |
| [`set`](library/set.md) | each value once |
| [Files](library/file.md) | read and write files |
| [Threads and tasks](library/threads.md) | `spawn`, `Mutex` and `gather` |
| [Exceptions](library/exceptions.md) | all exceptions, and when they are raised |

## Numbers

| | |
|---|---|
| [`math`](library/math.md) | roots, logarithms, angles, rounding |
| [`random`](library/random.md) | numbers and choices by chance |
| [`statistics`](library/statistics.md) | averages and spread |
| [`fractions`](library/fractions.md) | exact fractions, such as 1/3 |
| [`numpy`](library/numpy.md) | arrays, matrices and random numbers, as in NumPy |

## Text

| | |
|---|---|
| [`re`](library/re.md) | find and replace with patterns |
| [`string`](library/string.md) | groups of characters, such as all digits |
| [`textwrap`](library/textwrap.md) | break long text into lines |

## Data

| | |
|---|---|
| [`collections`](library/collections.md) | `Counter`, `defaultdict`, `deque` |
| [`heapq`](library/heapq.md) | always the smallest item first |
| [`queue`](library/queue.md) | waiting lines, also with priorities |
| [`bisect`](library/bisect.md) | find places in a sorted list |
| [`copy`](library/copy.md) | full copies |
| [`dataclasses`](library/dataclasses.md) | options for classes with fields |
| [`datetime`](library/datetime.md) | dates, times, and lengths of time |

## Functions and loops

| | |
|---|---|
| [`itertools`](library/itertools.md) | combine, cut and join lists in loops |
| [`functools`](library/functools.md) | remember results, fill in arguments |
| [`operator`](library/operator.md) | operators as functions |

## Files and formats

| | |
|---|---|
| [`pathlib`](library/pathlib.md) | paths as objects |
| [`os`](library/os.md) | folders and the environment |
| [`os.path`](library/os-path.md) | paths as text |
| [`glob`](library/glob.md) | find files by pattern |
| [`json`](library/json.md) | read and write JSON |
| [`csv`](library/csv.md) | read and write tables |
| [`sqlite3`](library/sqlite3.md) | a database in one file |
| [`base64`](library/base64.md) | write bytes as text |
| [`hashlib`](library/hashlib.md) | checksums, such as SHA-256 |
| [`hmac`](library/hmac.md) | checksums with a secret key |

## Programs

| | |
|---|---|
| [`sys`](library/sys.md) | arguments, input and output, exit |
| [`argparse`](library/argparse.md) | options and commands, with a help page |
| [`subprocess`](library/subprocess.md) | run other programs |
| [`time`](library/time.md) | measure and wait |
| [`logging`](library/logging.md) | messages with levels |
| [`asyncio`](library/asyncio.md) | `async` tasks, as in Python |
| [`requests`](library/requests.md) | get data from the internet, as with the Python package |
| [`web`](library/web.md) | a small web server, only in Rat |

`abc`, `collections.abc`, `enum` and `typing` can be imported too. `Callable`, `Iterator`, `Optional`, `Union`, `Protocol` and `Enum` work without an import.

## Not included

`contextlib`, `threading` (use [`spawn` and `Mutex`](library/threads.md)), `shlex`, `signal`, and `socket`. For a web server, use [`web`](library/web.md) instead of Python's `http.server`, and [`requests`](library/requests.md) instead of `urllib.request`. For packages of Python, such as pandas, see [Use Python packages](guides/python-packages.md), and for Rust crates [Tools and Rust interop](13-tools-and-rust.md#using-rust-crates).

Next: [Differences from Python](15-differences-from-python.md)
