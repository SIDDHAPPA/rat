# 4. Functions

## Parameters and results

Parameters need a type. The type of the result is worked out if you leave it out, except for functions that call themselves.

```python
def area(width: float, height: float) -> float:
    return width * height


def shout(text: str):
    print(text.upper() + "!")


print(area(2.0, 3.5))
shout("hello")
```

```text
7.0
HELLO!
```

A function without `return` gives `None`. A function with a result has to return one on every path.

A `list`, `set`, `dict` or `tuple` can be written without the types of its items if the calls show what they are:

```python
def positive(numbers: list) -> list:
    return [n for n in numbers if n > 0]


print(positive([-1, 2, 5]), positive([]))
```

```text
[2, 5] []
```

All calls have to pass items of one type. If they don't, or if nothing calls the function, Rat asks you to write it, such as `list[int]`. For a function that takes several types, see [Generics](09-types.md#generics).

## Default values and names

```python
def order(item: str, count: int = 1, gift: bool = False) -> str:
    text = f"{count} x {item}"
    return text + " (gift)" if gift else text


print(order("tea"))
print(order("tea", 2))
print(order("tea", gift=True))
print(order(count=3, item="cake"))
```

```text
1 x tea
2 x tea
1 x tea (gift)
3 x cake
```

A default value is made once, when the program reaches the `def`. As in Python, all calls share it, so a list that the function changes keeps its items. This needs Rat 1.1.2 or newer:

```python
def note(word: str, seen: list[str] = []) -> int:
    seen.append(word)
    return len(seen)


print(note("a"), note("b"), note("c", []))
```

```text
1 2 1
```

If every call needs a new list, use `None` as the default and make the list in the function.

Parameters after `*` can only be given by name, and those before `/` only by position:

```python
def scale(x: int, /, *, by: int) -> int:
    return x * by


print(scale(3, by=4))
```

```text
12
```

## Any number of arguments

`*args` collects positional arguments in a list, and `**kwargs` collects named ones in a `dict`. The type is that of one value.

```python
def total(*nums: int) -> int:
    return sum(nums)


def show(**options: str) -> None:
    for key, value in options.items():
        print(f"{key}={value}")


print(total(), total(1, 2, 3))
values = [4, 5, 6]
print(total(*values))
show(color="red", size="big")
show(**{"mode": "fast"})
```

```text
0 6
15
color=red
size=big
mode=fast
```

## Several results

Return a tuple, and unpack it where the function is called:

```python
def min_max(xs: list[int]) -> tuple[int, int]:
    return min(xs), max(xs)


low, high = min_max([3, 9, 4])
print(low, high)
```

```text
3 9
```

## Changing an argument

A function that changes a list, dict, set or object changes the one of the caller. Giving the parameter a new value doesn't.

```python
def add_item(xs: list[int]) -> None:
    xs.append(99)


def replace(xs: list[int]) -> None:
    xs = [0]
    print("inside:", xs)


numbers = [1, 2]
add_item(numbers)
replace(numbers)
print(numbers)
```

```text
inside: [0]
[1, 2, 99]
```

You don't write how an argument is passed. Rat finds out whether the function reads, changes or keeps it.

## Functions as values

A function can be stored, passed on and returned. Its type is `Callable[[parameters], result]`.

```python
def apply(f: Callable[[int], int], xs: list[int]) -> list[int]:
    return [f(x) for x in xs]


def square(n: int) -> int:
    return n * n


print(apply(square, [1, 2, 3]))
print(apply(lambda n: n + 10, [1, 2, 3]))

operations = {"double": lambda (x: int): x * 2, "negate": lambda (x: int): -x}
print(operations["double"](21), operations["negate"](5))
```

```text
[1, 4, 9]
[11, 12, 13]
42 -5
```

The types of a `lambda`'s parameters come from where it is used. Where that isn't enough, write them in brackets, as in `lambda (x: int): x * 2`.

A `lambda` copies the variables of its function that it uses at the moment it is created. Later changes to them aren't seen.

## Functions inside functions

An inner function can read the variables around it, and change them after `nonlocal`:

```python
def make_counter(start: int) -> Callable[[], int]:
    count = start

    def step() -> int:
        nonlocal count
        count += 1
        return count

    return step


tick = make_counter(10)
print(tick(), tick(), tick())
```

```text
11 12 13
```

## Global variables

Functions can read top-level variables and change what is in them. To give one a new value, declare it `global`:

```python
hits = 0
log: list[str] = []


def visit(page: str) -> None:
    global hits
    hits += 1
    log.append(page)


visit("home")
visit("about")
print(hits, log)
```

```text
2 ['home', 'about']
```

## Decorators

A decorator is a function that takes a function and gives back another one.

```python
def logged(f: Callable[[int], int]) -> Callable[[int], int]:
    def wrapper(n: int) -> int:
        result = f(n)
        print(f"{n} -> {result}")
        return result

    return wrapper


@logged
def triple(n: int) -> int:
    return n * 3


triple(5)
```

```text
5 -> 15
```

`@cache` and `@lru_cache` from `functools` remember results:

```python
from functools import cache


@cache
def fib(n: int) -> int:
    return n if n < 2 else fib(n - 1) + fib(n - 2)


print(fib(80))
```

```text
23416728348467685
```

## Generators

A function with `yield` gives its values one at a time, when they are asked for. Its type is `Iterator[T]`.

```python
def count_up(start: int) -> Iterator[int]:
    n = start
    while True:
        yield n
        n += 1


def both(a: list[int], b: list[int]) -> Iterator[int]:
    yield from a
    yield from b


for n in count_up(5):
    if n > 8:
        break
    print(n, end=" ")
print()

it = both([1, 2], [3])
print(next(it), next(it), next(it), next(it, -1))
print(sum(both([10], [20])))
```

```text
5 6 7 8 
1 2 3 -1
30
```

- `map`, `filter` and `list` read a generator to its end, so don't give them an endless one.
- A generator has copies of its arguments.
- `x = yield` and `yield` in an `async def` aren't supported.

## Generic functions

A type parameter in square brackets makes a function work with several types. See [Types](09-types.md).

```python
def last[T](xs: list[T]) -> T:
    return xs[-1]


print(last([1, 2, 3]), last(["a", "b"]))
```

```text
3 b
```

Next: [Lists, dicts, sets and tuples](05-collections.md)
