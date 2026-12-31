# Changelog

## 1.1.2

- Default values of parameters work as in Python: any expression is allowed (only constants in a function inside another function), it is worked out once, and all calls share it. Before, `def f(x, seen=[])` started with a new list in every call.
- A name for a part of something, such as `row = grid[i]`, no longer copies it if it is only read, and neither does a method that only does `return self.items`. Some programs are much faster.
- Changes that got lost without a word are errors now: to a global variable through a second name in a function, to a parameter by an inner function that is stored or returned, to a list that was saved in another list before, and to a list or dict after `it = iter(xs)` or `zip(xs, ys)`. Where Rat can follow the change, as for `keys = d.keys()`, it does what Python does.
- `print` shows `dict_keys(['a'])`, `dict_values([1])` and `dict_items([('a', 1)])`. `m.groups()` of a match and `parts` of a `Path` are tuples.
- `isdigit`, `isdecimal`, `isnumeric`, `int` and `float` know the digits of all scripts, and `repr` shows invisible characters as `\u200b`.
- The constructor of a dataclass with `__post_init__` takes the fields of its base classes too. Before, `B(5)` could set the wrong field.
- `x in keys` works for `keys = d.keys()`.
- `"\N{BULLET}"` is an error instead of a text with a backslash.

Some programs that ran with 1.1.1 now stop with an error, because a change in them got lost without a word. The message says what to write instead.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.1.1

- Arithmetic with `int | float` values and with `bool`s, as in Python: `total += x`, `count += name in seen`, `sum(prices)`, `round(x, 2)`, `f"{x:.2f}"`.
- `statistics.mean`, `median`, `variance` and `pvariance` of whole numbers give an `int` if the result is whole, as in Python. Before, `mean([1, 3])` gave `2.0`. `fmean`, `stdev` and `pstdev` take whole numbers too.
- The new modules [`fractions`](https://ratlang.github.io/library/fractions.html) and [`queue`](https://ratlang.github.io/library/queue.html), and the class `random.Random`, which gives the same numbers as Python for the same seed.
- `itertools.permutations`, `combinations` and `combinations_with_replacement` give real tuples for every length. `product` takes any number of lists, `product(*lists)`, and any `repeat`.
- `re.search(PATTERN, text)` and the other functions of `re` take a compiled pattern, and a match has `string`.
- `(*a, b)` makes a tuple.
- A change to an item of a `tuple[T, ...]`, as in `t = tuple(rows)` and `t[0].append(9)`, and of a list given inside another list, as in `f([row]).append(9)`, is an error. Before, it was lost without a word.
- `import` inside a function, `del x` for a variable of a function, `except ValueError, TypeError:` without brackets, `raise SystemExit(1)`, `/` at the end of parameters, and types such as `typing.Counter[int]`.
- `print(type(x))` shows `<class 'int'>`, as in Python.
- A function that calls itself needs no return type if a `return` above the call shows it.
- `tuple` alone as the type of a parameter works if calls pass tuples of different lengths.
- A protocol that only compares, such as one with `__lt__`, accepts numbers and texts.
- In an editor, the debugger shows all output of a program before it says that the program has ended. Before, the last lines, such as the error message, could come too late.

Some programs that ran with 1.1.0 now stop with an error, because a change in them got lost without a word. The message says what to write instead.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.1.0

- Rat has its own [`numpy`](https://ratlang.github.io/library/numpy.html), which needs no Python: arrays, matrices, statistics and random numbers, with the names and results of NumPy. A program made with `rat build` contains it.
- Programs can use Python packages such as pandas: `rat add --python pandas`, then `import pandas as pd`. The package runs in the Python on your computer. There is a [guide](https://ratlang.github.io/guides/python-packages.html).
- `rat new`, `add`, `remove`, `install` and `update` manage [packages](https://ratlang.github.io/guides/packages.html) from git repositories and folders. `rat.lock` gives everyone in a team the same versions.
- `rat debug app.rat` is a [debugger](https://ratlang.github.io/guides/debugging.html) with breakpoints, steps and variables. `breakpoint()` works too, and the VS Code extension has the debugger with F5.
- The type [`Any`](https://ratlang.github.io/09-types.html#any). `json.loads(text)` without a type gives one.
- Tuples with any number of values: `tuple[int, ...]` and `tuple(xs)`.
- A class can have [several base classes](https://ratlang.github.io/07-classes.html#several-base-classes), in the same order as in Python.
- `rat run --big-ints app.rat` runs a program with [whole numbers of any size](https://ratlang.github.io/library/numbers.html#whole-numbers-of-any-size), as in Python. `build`, `check`, `test` and `emit` have the option too. Programs are up to about twice as slow with it, and as fast as before without it. The message for a number that is too large names the option. In VS Code, the setting `rat.bigInts` turns it on.
- `x: int` without a value gives a variable its type before it gets a value. Reading it too early is an error.
- `collections.abc` can be imported, for types such as `Callable`, `Iterator` and `Sequence`. Types can also be written with their module: `typing.Sequence[int]`.
- `itertools.permutations(items)` works without a length, and the length for `permutations`, `combinations` and `combinations_with_replacement` can be any number, also one from a variable.
- `", ".join(d)` and `a, b = d` work for a `deque` and other objects with an `__iter__`.
- A change that would get lost is now an error in many more places. `box.get(0).append(9)` changed only a copy if `get` returns a list inside of `box`, and nothing said so. The same holds for `box[0]` with your own `__getitem__`, `a, b = rows`, `[r for r in rows]`, `rows + more`, `max(rows)`, `d.get(key, [])`, and items from a generator or an `__iter__`. A change to one item of `[[0] * 3] * 3` is an error too: in Python, all rows are the same list.
- `d[0].append(9)`, `d[0].x = 1` and `d[0][1] = 2` change the item of a `deque`, as in Python.
- `10 ** -5` gives a `float`. Before, a negative power of a whole number always stopped the program.
- In `m.g[m.next()][m.next()]`, the parts are worked out from left to right, also if `next` replaces `m.g`. Changing a list that way, as in `m.g[m.next()] = 1` or `m.g.append(m.next())`, is an error: Python would change the old list.
- `s -= other` and `s.difference_update(other)` are fast if `other` is much smaller than the set `s`.
- `rows[find(x)][0]` no longer copies the row if `find` only reads.
- `list`, `set`, `dict`, `tuple`, `deque`, `Counter` and `defaultdict` can be written without item types where the program shows what they hold, such as in `def positive(numbers: list) -> list:`.
- `a, b = (1, 2) if c else (3, 4)` works for new variables. Before, Rat stopped with an internal error.
- The same for reading a `defaultdict` in a global variable from a function, and for using a `range` in a variable more than once.

Some programs that ran with 1.0.6 now stop with an error, because a change in them got lost without a word. The message says what to write instead.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.6

- The new module [`requests`](https://ratlang.github.io/library/requests.html) gets data from the internet, also over HTTPS. It works like the Python package: `requests.get(url, params={"page": 2}, timeout=10).json()`. There is a [guide](https://ratlang.github.io/guides/internet.html).
- The new type [`bytes`](https://ratlang.github.io/library/bytes.html) holds data that isn't text. Files can be opened with `"rb"` and `"wb"`.
- `requests` uploads files with `files=`, and `content` has an answer as `bytes`. The module `web` gets files from a form with `request.file("photo")`, and sends `bytes`.
- The new modules [`hashlib`](https://ratlang.github.io/library/hashlib.html), [`hmac`](https://ratlang.github.io/library/hmac.html) and [`base64`](https://ratlang.github.io/library/base64.html).
- The new module [`sqlite3`](https://ratlang.github.io/library/sqlite3.html) keeps data in a database. There is a [guide](https://ratlang.github.io/guides/database.html).
- The new module [`argparse`](https://ratlang.github.io/library/argparse.html) reads options and commands. Rat checks the names and types of the arguments before the program runs.
- The new module [`subprocess`](https://ratlang.github.io/library/subprocess.html) runs other programs.
- `person.name or "nobody"` works if `name` is a property that can be None.
- A loop can give its variable a value of fewer types than the variable has, such as an `int` for `int | str`.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.5

- The new module [`web`](https://ratlang.github.io/library/web.html) is a small web server: `serve(handle, port=8000)`. It has forms, files and redirects, and there is a [guide](https://ratlang.github.io/guides/web.html).
- `rat test` runs the top level of a test file before its tests, as Python does. Before, only variables with a constant value could be used.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.4

- Variables that functions share, such as those at the top level or of the function around an inner one, are up to about three times as fast while a program has one thread.
- `json.loads` is faster if a value can have several types, such as `int | str`.
- If a name such as `deque`, `sqrt` or `json` isn't known, the message says which import is missing.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.3

- Rat runs on Windows, with its own download for Intel and AMD computers. `os.path`, `pathlib` and `glob` handle Windows paths as Python does, and `rat build` makes an `.exe`.
- Texts over several lines no longer contain `\r` when the file has Windows line ends. `rat fmt` keeps such line ends.
- `glob.glob` finds names that start with a dot only if the pattern starts with a dot, as in Python.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.2

- `math.log(x, base)`, and `math.prod` for floats.
- `f"{x=}"` shows the code and its value.
- `@lru_cache(maxsize=...)` forgets the results that weren't used for the longest time. Without `maxsize`, it keeps 128 results, as in Python. `@cache` keeps all.
- `for line in file` reads one line at a time instead of the whole file, and `break` leaves the rest of the file to be read.
- Adding or removing items of a dict or set while a loop goes over it raises a `RuntimeError`, as in Python.
- The [website](https://ratlang.github.io/) has a new design, how-to guides, and a page for every module.
- The VS Code extension opens the install page at its new address.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.1

- A VS Code extension, with colours, live errors, completion, formatting and a run button. Download `rat-vscode.vsix` below, and see [how to install it](https://ratlang.github.io/13-tools-and-rust.html#editors).
- `rat lsp` completes names on lines that aren't finished, and the members of imported modules.
- `rat lsp` shows imported functions by their own names.

To install or update Rat, see the [install steps](https://ratlang.github.io/01-getting-started.html).

## 1.0.0

The first release of Rat, a compiled language with Python's syntax. Rat checks the types of your program before it runs, then turns it into a native program through Rust.

**Language:** functions, closures, decorators and generators; classes with inheritance, properties and dataclasses; enums that carry data, and `match`; generics and protocols; unions and `None` checks; exceptions; modules; threads and `async`; Rust functions and crates.

**Standard library:** parts of 24 of Python's modules, such as `math`, `json`, `re`, `datetime`, `collections`, `itertools` and `pathlib`.

**Tools:** `rat run`, `build`, `check`, `test`, `fmt`, `emit`, and a language server for editors.

**Speed:** 3 to 59 times as fast as Python in the ten [benchmark programs](https://github.com/SIDDHAPPA/rat/tree/main/benchmarks), measured on an Apple M5.

### Install

Rat needs [Rust](https://rustup.rs). Then see the [install steps](https://ratlang.github.io/01-getting-started.html). There are programs for Macs with Apple silicon (`macos-arm64`), and for Linux on Intel or AMD (`linux-x64`) and ARM (`linux-arm64`). On a Mac with an Intel processor, build Rat yourself.

### Good to know

- Rat is its own language, and not every Python program runs in it. See the [differences from Python](https://ratlang.github.io/15-differences-from-python.html).
- Python packages, such as `numpy`, don't work in Rat.
- There is no ready-made program for Windows, and Rat isn't tested there.

Found a problem? Please [report it](https://github.com/SIDDHAPPA/rat/issues) with your program.
