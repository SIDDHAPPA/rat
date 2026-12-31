# Rat

**Python-like syntax. Rust speed and safety.**

Rat is a compiled programming language with Python-like syntax and Rust's speed and safety. Programs become native binaries without a garbage collector. Rat is its own language, not a way to run Python code: see [Differences from Python](#differences-from-python).

```python
from math import sqrt

class Point:
    x: float = 0.0
    y: float = 0.0

    def distance(self, other: Point) -> float:
        dx = self.x - other.x
        dy = self.y - other.y
        return sqrt(dx * dx + dy * dy)

    def translate(self, dx: float, dy: float):
        self.x += dx
        self.y += dy

    def __str__(self) -> str:
        return f"Point({self.x:.1f}, {self.y:.1f})"

def main():
    a = Point(0.0, 0.0)
    b = Point(x=3.0, y=4.0)
    print(f"a = {a}, b = {b}")
    print(f"distance = {a.distance(b):.2f}")
    a.translate(1.0, 2.0)
    print(f"moved a = {a}")
```

A file without top-level code (other than constants) runs its `main()` function, which can also be `async def main()`. If the file has top-level code, that runs instead, and it has to call `main()` itself.

## How It Works

```text
  app.rat  ──►  Modules & Inheritance  ──►  Type & Mode Checker  ──►  Rust Codegen  ──►  rustc -O  ──►  native binary
```

Rat loads any local `.rat` modules, desugars inheritance, infers types and ownership modes, emits clean self-contained Rust code, and compiles it with `rustc --edition 2021 -O -C overflow-checks=on`.

- **Speed:** native machine code optimized by LLVM via `rustc`.
- **Safety:** Rust's type system, borrow checker, and overflow checks verify every program.
- **Ease of use:** Rat infers local types, `None` narrowing, and parameter passing modes (`&T`, `&mut T`, owned) so you never write lifetimes, `&`, `mut`, or `.clone()`.
- **Friendly errors:** compile and runtime errors are reported in plain Rat terms pointing at the exact `.rat` file, line, and column.

## Install

Requires Rust (`rustc` and `cargo` — install from [rustup.rs](https://rustup.rs)). The `rat` compiler itself has **zero external crate dependencies**. With Rust installed, run the command for your computer:

Mac with Apple silicon:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-macos-arm64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Linux on Intel or AMD:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-linux-x64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Linux on ARM:

```bash
curl -fL https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-linux-arm64.tar.gz | tar xz -C ~/.cargo/bin rat
```

Windows, in PowerShell:

```bash
curl.exe -fLO https://github.com/SIDDHAPPA/rat/releases/latest/download/rat-windows-x64.zip
tar -xf rat-windows-x64.zip -C $HOME\.cargo\bin rat.exe
```

This puts `rat` next to the Rust tools, in `~/.cargo/bin`. To update Rat later, run the same command again.

On other computers, such as a Mac with an Intel processor, build it yourself:

```bash
git clone https://github.com/SIDDHAPPA/rat.git
cd rat
cargo install --path .
```

## Usage

```bash
rat run examples/hello.rat          # compile (cached) and run
rat build examples/fib.rat -o fib   # build a standalone native binary
rat emit examples/classes.rat       # inspect the generated Rust code
rat check examples/primes.rat       # type-check without compiling
rat test                            # run `def test_*()` functions in test_*.rat / *_test.rat files
rat fmt --check examples            # check formatting (drop --check to rewrite files)
rat lsp                             # start the built-in LSP server over stdio
rat --version
rat help
```

Compiled programs are kept in your own cache folder (`~/.cache/rat` on Linux, `~/Library/Caches/rat` on macOS, `%LOCALAPPDATA%\rat` on Windows), so running a program again starts at once. Programs that weren't run for 30 days are removed. Set `RAT_CACHE_DIR` to use another folder.

## VS Code

The extension in [editors/vscode](editors/vscode) adds colours, live errors, completion, formatting and a run button for `.rat` files. The guide tells you [how to install it](docs/13-tools-and-rust.md#editors).

## Benchmark

Ten algorithms, each written once and run as Rat and as Python. Both print exactly the same output. The programs are in [`benchmarks/`](benchmarks/).

| Program | Python | Rat | Rat is faster by |
|---|---:|---:|---:|
| N-Queens (backtracking) | 97 ms | 9.9 ms | **9.8x** |
| Dijkstra (shortest paths, heap) | 867 ms | 100.3 ms | **8.6x** |
| Matrix power and determinant | 808 ms | 53.1 ms | **15.2x** |
| Sudoku solver | 164 ms | 3.5 ms | **46.6x** |
| Edit distance (dynamic programming) | 1170 ms | 88.3 ms | **13.3x** |
| AVL tree (balanced search tree) | 598 ms | 36.4 ms | **16.5x** |
| N-body (planet simulation) | 823 ms | 13.9 ms | **59.0x** |
| Expression parser | 776 ms | 163.0 ms | **4.8x** |
| Huffman coding (compression) | 794 ms | 231.4 ms | **3.4x** |
| LRU cache (dict and linked list) | 594 ms | 55.5 ms | **10.7x** |

Best of 5 runs of the whole program on an Apple M5 with Python 3.14.8, starting it included. Rat's compile time isn't: it takes about half a second to a second, the first time you run a program or after you change it. So a short program that runs only once can finish sooner in Python.

To measure on your own computer (`--show` also prints the outputs):

```bash
cargo build --release
python3 benchmarks/compare.py
```

## Documentation

The [language guide](docs/README.md) explains all of Rat, from the first program to threads and Rust crates, with examples that you can run. It also has a [standard library](docs/14-standard-library.md) page, a [reference](docs/16-reference.md), and the [differences from Python](docs/15-differences-from-python.md).

## Language Tour

- **Types:** `int` (`i64`), `float` (`f64`), `bool`, `str`, `None`, `T | None` / `Optional[T]`, `int | str` / `Union[int, str]`, `list[T]`, `dict[K, V]` (keeps insertion order), `hashdict[K, V]` (another name for `dict`), `set[T]`, `tuple[A, B, ...]`, `Callable[[A], R]`, `File`, `Task[T]`, `Mutex[T]`, classes, protocols (`List`/`Dict`/`Tuple` aliases accepted), and type aliases (`Grid = list[list[int]]`, `UserId = NewType("UserId", int)`, `type Row = list[int]`).
- **Control flow:** `if`/`elif`/`else`, `while`, `for`, loop `else`, `break`, `continue`, `pass`, `return`, `del`, `with`, and `match`/`case`.
- **Functions:** inferred return types, default parameter values, keyword arguments, `*values` in a call (`f(*pair)`, `print(*xs)`) and in a definition (`def total(*nums: int)`, where `nums` is a list), `**` parameters (`def f(**opts: int)`, where `opts` is a `dict[str, int]`) and `f(**d)`, keyword-only and positional-only parameters (`*,` and `/`), your own decorators, `@cache` and `@lru_cache`, automatic `&T`/`&mut T`/owned parameter inference, **move inference** (eliding unnecessary `.clone()` calls on last-use values), and **generic functions** (`def largest[T](xs: list[T]) -> T:`).
- **Constants:** a top-level `LIMIT = 10` that is set once and never changed can be read in functions, methods and importing files.
- **Enums & pattern matching:** Python enums (`RED = 1`, `auto()`, `.name`, `.value`, `Color(1)`, `for c in Color`), algebraic enums whose variants carry data and can be class fields, and exhaustive `match`/`case` with guards, `|` alternatives, and tuple, class and variant patterns.
- **Closures:** functions are values (`Callable`), plus `lambda`, `map` and `filter`. Lambda parameter types come from the context, or can be annotated: `lambda (x: int): x + 1`.
- **Files & system:** `with` context managers (`__enter__`/`__exit__`), `open`, and the `os` and `sys` modules.
- **Classes, inheritance, protocols & generics:** typed fields with optional defaults, positional/keyword construction, `__init__`, `__str__`, `__repr__`, `__len__`, comparison methods (`__eq__`, `__lt__`, ...), operator methods (`__add__`, `__rmul__`, `__iadd__`, `__neg__`, ...), `__getitem__`, `__setitem__`, `__contains__`, `__iter__`, `__next__`, `__hash__`, `__format__`, `__call__`, fields found from `self.x = ...` in `__init__`, inferred `&self` vs `&mut self`, `@property` with setters, class variables (`LIMIT = 10` in the class, read as `C.LIMIT`), `@staticmethod`, `@classmethod`, `@dataclass` (also `frozen=True`, `order=True` and `field(default_factory=list)`), abstract classes (`ABC`, `@abstractmethod`), one or several base classes (`class Dog(Animal):`), `super()`, dynamic dispatch across polymorphic lists, `isinstance(x, ClassName)` (after which `x` can be used as a `ClassName`), structural **protocols** (`class Drawable(Protocol):`), bounded type parameters (`[T: Drawable]`), **generic classes** (`class Box[T]:`), and **generic methods** (`def map_to[U](self, ...) -> U:`).
- **Concurrency:** OS threads via `spawn(fn, args...)` returning `Task[T]`, shared mutable state via `Mutex[T]` (`.get()` / `.set()`, and `with m:` to hold the lock), `sleep_ms(ms)` (lets other gathered tasks run when used in `async def`), and `async def` (also for methods of classes and enums) / `await` / `gather(tasks)`. The program waits for threads that were never joined, and shows their errors.
- **Rust interop & Cargo integration:** import Rust stdlib or crate items directly with `use std::cmp::max as rust_max`, declare Cargo crate dependencies with `use mycrate = "1.0"` or `use mycrate = { path = "../mycrate" }` (or in `rat.toml` under `[dependencies]`), and bind typed callables via `extern def name(p: T) -> R [= "rust::path"]`.
- **Built-in LSP server:** `rat lsp` provides zero-dependency stdio LSP support with live diagnostics (`publishDiagnostics`), `hover`, go-to-`definition` (including cross-module jumps), `documentSymbol`, completion and inlay type hints.
- **Tooling:** `rat test` runs `test_*` functions (sync or `async`, without parameters) and `rat fmt` formats source files.
- **Optional & `None` narrowing:** recursive classes (`next: Node | None = None` whose objects are shared as in Python, or `left: Expr` in a subclass of `Expr`), `is None` / `is not None` / `== None`, comparing with a plain value (`x == 3`), flow-sensitive narrowing through `if`/`elif`/`while`/`and`/`or`/early-exit guards and assignments (`if xs is None: xs = []`), also with just the value (`while node:`, `s.upper() if s else "-"`) and for fields (`if self.left: self.left.insert(v)`), and `dict.get(k)` returning `V | None`.
- **Exceptions:** `try`/`except`/`else`/`finally`, `except (A, B) as e:`, bare `except:`, `raise`, bare re-`raise`, `assert`, your own exception classes with fields and methods, `raise ... from e`, and `e.args` for exceptions without fields of their own. Built-in runtime errors (`IndexError`, `KeyError`, `ValueError`, `ZeroDivisionError`, `OverflowError`, `RecursionError`, `AssertionError`, and `EOFError` from `input()`) are catchable and report exact `.rat` file and line numbers.
- **Modules:** multi-file local imports (`import geometry as geo`, `from geometry import add, PI`, dotted paths for subdirectories: `import pkg.util`, `from pkg import util`) with exact multi-file error spans.
- **Expressions:** f-strings (`{expr}`, `{x!r}`, `{x!s}`, `{x:.2f}`, `{x:>10}`, `{x:<5}`, `{x:^7}`, `{n:,}`, `{n:05d}`, `{n:#x}`, `{x:.1%}` and Python's other number formats, `{{ }}`), slicing (`a[i:j:k]`), negative indexing, list, set and dict comprehensions (with several `for`s and `if`s), `a if x else b`, `a = b = 3`, `:=` (`if (n := len(xs)) > 2:`), `{**a, **b}`, `a | b` for dicts, changing slices (`xs[1:3] = [7]`, `xs[::2] = [0, 0]`, `del xs[:2]`), generators as an argument (`sum(x * x for x in xs)`), tuple and list unpacking/swap (`a, b = b, a`, `k, v = line.split("=")`, `first, *rest = xs`, `[*xs, 1]`, `for i, (k, v) in enumerate(d.items())`), chained comparisons, right-associative `**`, strings next to each other (`"a" "b"`), raw strings (`r"\d+"`), `"%d items" % n`, and numbers such as `1_000`, `.5` and `1.`.
- **Builtins & math:** `print`, `len`, `range`, `str`, `int`, `float`, `bool`, `abs`, `min`, `max`, `sum`, `any`, `all`, `sorted`, `reversed`, `enumerate`, `zip`, `input`, `list`, `set`, `dict`, `hashdict`, `map`, `filter`, `open`, `round`, `divmod`, `pow`, `ord`, `chr`, `bin`, `oct`, `hex`, `repr`, `hash`, `format`, `isinstance`, `spawn`, `gather`, `sleep_ms`, `Mutex`, with the usual options (`sorted(xs, reverse=True)`, `key=` for `sorted`, `min`, `max` and `list.sort`, `enumerate(xs, start=1)`, `sum(xs, 10)`); common `list`/`str`/`dict`/`set` methods, including `"{} is {:.2f}".format(a, b)`.
- **Standard library:** the common parts of `math`, `random`, `statistics`, `string`, `textwrap`, `re`, `json`, `csv`, `datetime`, `time`, `collections` (`defaultdict`, `Counter`, `deque`, `OrderedDict`), `itertools`, `functools`, `operator`, `heapq`, `bisect`, `copy`, `dataclasses`, `enum`, `os`, `os.path`, `pathlib`, `glob`, `sys`, `logging`, `asyncio`, `numpy` and `typing`. They are built into Rat, and only what a program uses ends up in it. See [Standard library limits](#standard-library-limits).

### Optional & Linked List
```python
class Node:
    value: int
    next: Node | None = None

cur: Node | None = Node(1, Node(2, Node(3)))
total = 0
while cur is not None:
    total += cur.value
    cur = cur.next
```

### Trees
```python
class Node:
    key: int
    left: Node | None = None
    right: Node | None = None

def insert(node: Node | None, key: int) -> Node:
    if node is None:
        return Node(key)
    if key < node.key:
        node.left = insert(node.left, key)
    else:
        node.right = insert(node.right, key)
    return node
```

Nodes are shared, never copied, so a loop can walk down a tree and change it too: `cur = root; while cur.left: cur = cur.left; cur.left = Node(1)`.

### Constants & Sorting by a Key
```python
TOP = 3

def most_common(words: list[str]) -> list[tuple[str, int]]:
    counts: dict[str, int] = {}
    for w in words:
        counts[w] = counts.get(w, 0) + 1
    return sorted(counts.items(), key=lambda pair: pair[1], reverse=True)[:TOP]
```

### Exceptions
```python
try:
    port = int("abc")
except ValueError as e:
    print(f"bad port: {e}")
finally:
    print("done")
```

```python
class ShortStock(Exception):
    def __init__(self, item: str, missing: int):
        self.item = item
        self.missing = missing
        super().__init__(f"{missing} more {item} needed")
```

### Inheritance & Polymorphism
```python
shapes: list[Shape] = [Circle("c", 1.0), Rectangle("r", 3.0, 5.0)]
for s in shapes:
    print(s.describe(), isinstance(s, Circle))
```

### Generic Functions
```python
def largest[T](xs: list[T]) -> T:
    best = xs[0]
    for x in xs:
        if x > best:
            best = x
    return best
```

### Protocols & Generic Classes
```python
class Drawable(Protocol):
    def draw(self) -> str:
        ...

class Box[T]:
    value: T

    def get(self) -> T:
        return self.value

def render[T: Drawable](item: T) -> str:
    return item.draw()
```

### Threads & `async` / `await`
```python
async def fetch(x: int) -> int:
    return x * 10

shared = Mutex(10)
worker = spawn(bump, shared, 5)
worker.join()
results = gather([fetch(1), fetch(2), fetch(3)])
```

Hold a `Mutex` with `with` when a change takes more than one step. `m.set(m.get() + 1)` is already a single step.

```python
with shared:
    n = shared.get()
    if n < 100:
        shared.set(n + 1)
```

### Enums, `match` & Closures
```python
class Shape(Enum):
    Circle(radius: float)
    Rect(w: float, h: float)

def area(s: Shape) -> float:
    match s:
        case Shape.Circle(r):
            return 3.14 * r * r
        case Shape.Rect(w, h):
            return w * h

doubled = map(lambda x: x * 2, [1, 2, 3])
```

### Direct Rust Imports
```python
use std::cmp::max as rust_max
use rat_math_crate = { path = "../fixtures/rat_math_crate" }

extern def rust_max(a: int, b: int) -> int
extern def triple_add(a: int, b: int) -> int = "rat_math_crate::triple_add"
```

Programs using only Rust's standard library still compile through the fast cached `rustc` path; programs with external Cargo crate dependencies automatically build through `cargo build --release`.

## Friendly Diagnostics

```text
error: can't add `int` and `str`
  --> examples/bad.rat:3:13
   |
 3 |     total = n + "x"
   |             ^^^^^^^
   = help: convert with str(...)
```

Uncaught exceptions print `RatError: Kind: message` followed by `  --> file:line` and exit with status `1` without Rust stack traces or internal paths.

## Differences from Python

- **Static types:** every variable keeps one type; function parameters (except `self`) need type annotations. Local variable types, non-empty list/dict literals, and non-recursive return types are inferred. A variable that starts as `None` gets its type from the next value it is given.
- **Variables must be set on every path:** reading a variable that was only assigned inside an `if`, a `try` or a loop that might not run is a compile error, and so is a function that can end without returning its value.
- **Names are defined once:** two functions, classes, methods, fields or parameters with the same name are a compile error.
- **Unions such as `int | str`:** before using a value as one of its types, check it with `isinstance(x, int)`, `isinstance(x, (int, str))` or `match` (`case int():`, `case str(s):`, `case Dog(name=n):`); after an assignment Rat knows the type too. Printing, `==`, `in`, `str(x)`, `int(x)` and `float(x)` work without a check. A `match` must cover every type. A union can't hold two kinds of `list` (or `dict`, `set`, `tuple`) or a type parameter, and can't be a dict key or set item. Mixed literals need the type written down: `xs: list[int | str] = [1, "a"]`.
- **Two names for one object:** in Python, `b = a` gives a list or object a second name, so `b.append(1)` changes `a` too. Rat has no garbage collector, so `b` has its own copy (except for linked lists and trees, see below). Where that would give another result than in Python, the program doesn't compile: Rat never loses a change silently. Write `b = a.copy()` or `copy.deepcopy(a)` if you want a copy. Rat accepts a second name if it can follow it, as in `p = people[0]; p.age += 1` and `for p in people: p.age += 1`, and a function parameter that is changed in place updates the caller's value. Passing one variable to two parameters that both modify it is a compile error. The same holds for a list that an object stores: after `self.xs = xs` in `__init__` or another method, `self.xs.append(1)` changes only the copy in the object, so using the caller's list after that is a compile error. Store a copy with `self.xs = xs[:]`, or use only `obj.xs` from then on.
- **Linked lists, trees and graphs:** objects of a class that can contain objects of the same class (`next: Node | None`, `children: list[Node]`) are shared as in Python. `cur = self.head; while cur.next: cur = cur.next; cur.next = Node(v)` works, and so do `prev` and `parent` links, two names for one node, and `is`. The memory of nodes that point at each other in a circle is only freed when the program ends. The rule about two names above still holds for a few such classes: those with subclasses, a base class or a protocol, frozen ones, those given to `extern` functions, and all of them in programs that use `async`, `spawn` or `Mutex`. If a function uses `node.items` both as a parameter and through the node, and changes it, that is a compile error: give it only the node.
- **`*xs` with a list:** `print`, `min`, `max` and `*` parameters take any number of values. Elsewhere, the list must have exactly as many values as there are parameters left, which is checked when the program runs. `for col in zip(*rows)` works if the loop reads the items of `col` (`sum(col)`, `list(col)`, `col[0]`); `a, b = zip(*rows)` isn't supported.
- **`**opts`:** the values of a `**` parameter all have one type. `f(**d)` needs a function that has a `**` parameter.
- **Changing what a property gives:** `obj.items.append(1)` works if the `@property` `items` only does `return self._items`. A property that does more gives a copy, so changing that is a compile error: add a method to the class that makes the change. Change a class variable through its class: `C.items.append(1)`.
- **Class variables belong to the class:** set them with `C.count = 1`, not through an object or `self`. Only classes at the top level of a file can have them. In a class, `x = 5` without a type is a class variable, `x: int = 5` is a field with a default value, and `x: ClassVar[int] = 5` is a class variable too.
- **`:=` in some places only:** it isn't supported to the right of `or`, in a `lambda` or in default values.
- **Loops go over the items that the list had at the start,** so adding to the list in the loop doesn't make it longer. The parts that a `match` gives names to are copies.
- **`async` functions that change an argument, and `async` methods that change their object,** have to be awaited right where they are called (`await add(xs)`, `await counter.add(1)`), because the caller gets the change when the call ends.
- **Lambdas capture copies:** a `lambda` copies the variables of its function that it uses when it is created, so later changes to them aren't seen, and modifying a captured variable is a compile error. A `lambda` outside of functions uses the top-level variables themselves, as in Python. Pass it as a parameter or share it with a `Mutex`.
- **Subclasses & invariant containers:** a subclass can't declare a field again with another type. A `Dog` works where `Animal` is expected, while `list[Dog]` is not a subtype of `list[Animal]`.
- **Fast exceptions:** an exception that a `try` catches is returned like a Rust `Result`, which is faster than in Python. That includes exceptions from functions, methods, constructors, lambdas, comprehensions and built-ins. A few rare ones still use Rust unwinding, which takes about 20 µs per exception: integer overflow, a `raise` in `__str__`, `__len__`, `__eq__` or `__lt__`, and exceptions from `async` functions and other threads.
- **`raise ... from e`:** works, but if the program ends with that exception, only the last one is shown, not its cause.
- **Dicts and sets:** a `dict` keeps insertion order, as in Python. A `set` is sorted. Dict keys and set items can be `int`, `str`, `bool`, enum members, tuples of these, and objects of frozen dataclasses or classes with `__eq__` and `__hash__`.
- **Modules:** imported `.rat` files may only contain `def`, `class`, `import` and constants (no top-level script statements). An `if __name__ == "__main__":` block in them is left out.
- **Functions inside functions:** they can read, change and return the variables around them, with `nonlocal` as in Python. Parameters need types, like everywhere else. A variable that both use takes a little longer to read and change. Two functions with the same name in one function are a compile error, and `super()` only works in the method itself.
- **Generators:** `yield`, `yield from`, `next(it)`, `next(it, default)` and `iter(xs)`. The type is `Iterator[int]`, and can be left out after `->`. Endless ones work in `for`, `enumerate`, `zip`, `next`, `any` and `all`, while `map`, `filter` and `list` read everything first. A generator has copies of its arguments, so changing one of them is a compile error. If a loop stops early, the `finally` blocks of its generator don't run. `x = yield` and `yield` in an `async def` aren't supported.
- **Global variables:** functions can read top-level variables, change them in place, and give them new values after `global x`, also from several tasks at once. A default value of a parameter can only use constants, and passing a global variable to a function that changes its parameter and also uses that variable by name is a compile error. Reading one that isn't set yet raises `NameError`.
- **`a or b`:** gives one of the two values, as in Python, if both have the same type (or one can be `None`).
- **Operators on classes:** `__iadd__` and the like must always end with `return self`. If only `__add__` is defined, `a += b` means `a = a + b`.
- **`isinstance` works on variables:** `if isinstance(x, Dog):` lets you use `x` as a `Dog` until `x` is assigned again. Built-in types work too: `isinstance(x, int)`. Fields such as `self.pet` also work if their type is a union; otherwise, and for `pets[0]`, store it in a variable first.
- **`str.format` needs its text right before it:** `"{}".format(x)` works, `text.format(x)` is a compile error. It accepts the same format specs as f-strings.
- **Generators only as an argument:** of `sum`, `min`, `max`, `any`, `all`, `sorted`, `list`, `set`, `join` and `extend`.
- **Classes inside functions:** classes, enums and exceptions can be declared in a function and used there. Their methods can't use the function's variables, its inner functions or its type parameters: pass values to `__init__`. The function can't name such a class in its own `->` type.
- **Numbers:** an `int` has 64 bits. A result that doesn't fit raises `OverflowError`; it never wraps around. With `rat run --big-ints app.rat`, an `int` has any size, as in Python, and the program is somewhat slower.
- **`is`:** works with `None`, enum members, `bool`s and nodes of linked lists and trees. Use `==` for other values.
- **`numpy`:** Rat has its own, which needs no Python. The usual functions are there, with the same results; some are missing, and it can't call functions of your program. See [`numpy`](docs/library/numpy.md).
- **Python packages:** `rat add --python pandas` lets a program import a package of the installed Python. It runs in Python, next to the program: every operation takes about 30 µs, lists are copied, and Python can't call functions of Rat. See [Use Python packages](docs/guides/python-packages.md).
- **`Any`:** is checked while the program runs, and is slower than other types. It can't be used with `--big-ints`.
- **Not yet supported:** `bytearray`, `raise SystemExit` (use `sys.exit`), default values in a `lambda`, `lambda` or `def` parameters without a type that Rat can't find out, classes inside classes, `async` methods in protocols, generic protocols, and inheritance with generic classes.

### Standard library limits

- **`json`:** `json.loads` checks the type if you write one, `data: dict[str, int] = json.loads(text)`, and gives an `Any` otherwise. `json.dumps` writes built-in types, not objects.
- **`statistics.mean`** always gives a `float`.
- **`re`:** has groups, named groups, look-ahead and flags; patterns are checked when the program runs. `re.search` and `re.match` can give `None`, so check that before using `.group()`. A program that spends most of its time in many small matches can be slower than Python, whose regex engine is written in C.
- **`datetime`:** has `date`, `datetime` and `timedelta`, without time zones.
- **`itertools.combinations` and `permutations`:** they give tuples if the number of items is written as `2` or `3`. Any other number gives objects that look like tuples, but can't be sliced, added or used as a key. `product` takes two or three lists, or one with `repeat=2`.
- **`pathlib`:** `path.parts` is a list, not a tuple.
- **`argparse`:** the names of the arguments have to be written out, not made in a loop. There are no own `Action` classes and no `FileType`.
- **`subprocess`:** `text=` has to be `True` or `False`, not a variable, and only a captured output can be read.
- **`sqlite3`:** uses the SQLite library of the system. Write the type of the rows that you read: `rows: list[tuple[int, str]] = cur.fetchall()`.
- **`functools.partial`:** works with a function made with `def`.
- **`asyncio`:** has `run`, `gather` and `sleep`.
- **Not included:** `contextlib`, `threading` (use `spawn` and `Mutex`), `shlex`, `signal`, and `socket`. A small web server is in the module `web`, which Python doesn't have.
- **`requests`:** works like the Python package, with encrypted connections. It has no sessions, and an answer or upload is in memory as a whole. The first program that uses it needs the internet to be built.

## Examples

- [`examples/hello.rat`](examples/hello.rat)
- [`examples/fib.rat`](examples/fib.rat)
- [`examples/classes.rat`](examples/classes.rat)
- [`examples/collections.rat`](examples/collections.rat)
- [`examples/primes.rat`](examples/primes.rat)
- [`examples/strings.rat`](examples/strings.rat)
- [`examples/optional.rat`](examples/optional.rat)
- [`examples/tree.rat`](examples/tree.rat)
- [`examples/word_count.rat`](examples/word_count.rat)
- [`examples/enums_match.rat`](examples/enums_match.rat)
- [`examples/closures.rat`](examples/closures.rat)
- [`examples/sets_and_files.rat`](examples/sets_and_files.rat)
- [`examples/exceptions.rat`](examples/exceptions.rat)
- [`examples/shapes.rat`](examples/shapes.rat)
- [`examples/generics.rat`](examples/generics.rat)
- [`examples/protocols.rat`](examples/protocols.rat)
- [`examples/generic_box.rat`](examples/generic_box.rat)
- [`examples/concurrency.rat`](examples/concurrency.rat)
- [`examples/rust_interop.rat`](examples/rust_interop.rat)
- [`examples/modules_demo.rat`](examples/modules_demo.rat) (imports [`examples/geometry.rat`](examples/geometry.rat))

## Roadmap

- **Milestone 3 (Complete):** runtime error file:line tracebacks, static move inference, protocols & generic classes/methods, threads (`spawn`, `Mutex`) & `async`/`await`/`gather`, direct Rust imports (`use`, `extern def`, `rat.toml`) with Cargo integration, and a built-in zero-dependency LSP server (`rat lsp`).
- **Milestone 4 (Complete):** algebraic enums and `match`/`case`, closures/`lambda`, sets, `del`, `with` and file I/O, `os`/`sys`, `rat test`, `rat fmt`, and LSP completion/inlay hints.
- **Later (Ideas):** generic protocols, and package publishing.

## License

MIT — Copyright (c) 2026 Siddhappa
