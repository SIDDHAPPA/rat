# Built-in functions

These functions are always there, without an import. `T` stands for any type.

| | |
|---|---|
| **Convert** | [`int`](#int) [`float`](#float) [`str`](#str) [`bool`](#bool) [`chr`](#chr) [`ord`](#ord) [`bin`](#bin) [`oct`](#oct) [`hex`](#hex) |
| **Calculate** | [`abs`](#abs) [`divmod`](#divmod) [`max`](#max) [`min`](#min) [`pow`](#pow) [`round`](#round) [`sum`](#sum) |
| **Collections** | [`len`](#len) [`list`](#list) [`dict`](#dict) [`set`](#set) [`sorted`](#sorted) [`reversed`](#reversed) |
| **Loops** | [`range`](#range) [`enumerate`](#enumerate) [`zip`](#zip) [`map`](#map) [`filter`](#filter) [`all`](#all) [`any`](#any) [`iter`](#iter) [`next`](#next) |
| **Input and output** | [`print`](#print) [`input`](#input) [`open`](#open) |
| **Look at a value** | [`repr`](#repr) [`format`](#format) [`isinstance`](#isinstance) [`type`](#type) [`hash`](#hash) |

For `spawn`, `Mutex`, `gather` and `sleep_ms`, see [Threads and tasks](threads.md).

## Convert

### `int(x: int | float | bool | str) -> int`

Turns a value into a whole number. A `float` is cut off towards zero. A text may have spaces around the number, and raises `ValueError` if it isn't a whole number.

```python
print(int("42"), int(" -7 "), int(3.9), int(-3.9), int(True))
try:
    int("3.5")
except ValueError as e:
    print(e)
```

```text
42 -7 3 -3 1
invalid literal for int() with base 10: '3.5'
```

`int(text, base)` isn't supported.

### `float(x: int | float | bool | str) -> float`

Turns a value into a number with a decimal point. It also reads `"inf"`, `"nan"` and forms such as `"1e3"`.

```python
print(float("2.5"), float(3), float("1e3"), float("-inf"))
```

```text
2.5 3.0 1000.0 -inf
```

### `str(x: T) -> str`

Gives the text of any value, as `print` shows it. For your own classes, it uses the method `__str__`.

```python
print(str(42) + "!", str([1, 2]), str(None), str(2.0))
```

```text
42! [1, 2] None 2.0
```

### `bool(x: T) -> bool`

Tells if a value counts as true. `0`, `0.0`, `None`, and empty texts and collections are false; everything else is true.

```python
print(bool(0), bool(7), bool(""), bool("0"), bool([]))
```

```text
False True False True False
```

### `chr(n: int) -> str`

Gives the character with a Unicode number. The opposite is `ord`.

```python
print(chr(65), chr(233), chr(8364))
```

```text
A é €
```

### `ord(c: str) -> int`

Gives the Unicode number of one character.

```python
print(ord("A"), ord("é"))
print([chr(ord("a") + i) for i in range(5)])
```

```text
65 233
['a', 'b', 'c', 'd', 'e']
```

### `bin(n: int) -> str`

Gives a number as text in base 2, starting with `0b`.

```python
print(bin(10), bin(-3), f"{10:08b}")
```

```text
0b1010 -0b11 00001010
```

### `oct(n: int) -> str`

Gives a number as text in base 8, starting with `0o`.

```python
print(oct(8), oct(64))
```

```text
0o10 0o100
```

### `hex(n: int) -> str`

Gives a number as text in base 16, starting with `0x`.

```python
print(hex(255), f"{255:X}")
```

```text
0xff FF
```

## Calculate

### `abs(x: int | float) -> int | float`

Gives the size of a number, without its sign.

```python
print(abs(-5), abs(2.5))
```

```text
5 2.5
```

### `divmod(a: int, b: int) -> tuple[int, int]`

Gives `(a // b, a % b)`: how often `b` fits, and what is left.

```python
minutes, seconds = divmod(200, 60)
print(f"{minutes}:{seconds:02}")
print(divmod(-7, 2))
```

```text
3:20
(-4, 1)
```

### `max(items, key=None)`

Gives the largest item of a collection, or of the values that you list. With `key`, it compares what `key` gives for each item. An empty collection raises `ValueError`.

```python
print(max([3, 9, 4]), max(2, 8), max("tea", "cake", key=len))
```

```text
9 8 cake
```

### `min(items, key=None)`

Gives the smallest item. It works like [`max`](#max).

```python
print(min([3, 9, 4]), min(2.5, 1.5), min(["pear", "fig"], key=len))
```

```text
3 1.5 fig
```

### `pow(base, exponent, mod=None)`

The same as `base ** exponent`. With three whole numbers, it calculates `base ** exponent % mod`, also when the power itself wouldn't fit in 64 bits.

```python
print(pow(2, 10), pow(2.0, -1), pow(7, 1000, 13))
```

```text
1024 0.5 9
```

### `round(x: float, digits: int = None)`

Rounds to a whole number, which is an `int`, or to a number of digits, which is a `float`. A number exactly in the middle goes to the even neighbour.

```python
print(round(2.7), round(3.14159, 2), round(2.5), round(3.5))
```

```text
3 3.14 2 4
```

### `sum(items, start=0)`

Adds up numbers.

```python
print(sum([1, 2, 3]), sum([0.5, 0.25]), sum(n * n for n in range(4)))
```

```text
6 0.75 14
```

## Collections

### `len(x) -> int`

Gives the number of items of a collection, or of characters of a text. For your own classes, it uses the method `__len__`.

```python
print(len([4, 5, 6]), len("Wörld"), len({"a": 1}))
```

```text
3 5 1
```

### `list(items) -> list[T]`

Makes a new list of the items of any collection, text or generator.

```python
print(list("abc"), list(range(3)), list({"x": 1, "y": 2}))
```

```text
['a', 'b', 'c'] [0, 1, 2] ['x', 'y']
```

See [`list`](list.md) for all methods.

### `dict(pairs) -> dict[K, V]`

Makes a new dict from pairs, or from another dict.

```python
print(dict([("tea", 2), ("cake", 4)]), dict(zip("ab", [1, 2])))
```

```text
{'tea': 2, 'cake': 4} {'a': 1, 'b': 2}
```

See [`dict`](dict.md) for all methods.

### `set(items) -> set[T]`

Makes a new set, which has each value once.

```python
print(set([3, 1, 3]), len(set("hello")))
```

```text
{1, 3} 4
```

See [`set`](set.md) for all methods.

### `sorted(items, key=None, reverse=False) -> list[T]`

Gives a new list with the items in order. The original doesn't change. Items that are equal keep their order.

```python
words = ["pear", "fig", "banana"]
print(sorted(words), sorted(words, key=len), sorted(words, reverse=True))
people = [("Ann", 31), ("Bob", 25)]
print(sorted(people, key=lambda p: p[1]))
```

```text
['banana', 'fig', 'pear'] ['fig', 'pear', 'banana'] ['pear', 'fig', 'banana']
[('Bob', 25), ('Ann', 31)]
```

To sort by two things, give a tuple. A minus sign turns the order of a number around: `key=lambda p: (-p[1], p[0])`.

### `reversed(items) -> list[T]`

Gives the items from last to first.

```python
for n in reversed([1, 2, 3]):
    print(n, end=" ")
print()
```

```text
3 2 1 
```

## Loops

### `range(start: int, stop: int, step: int = 1)`

Counts from `start` up to, but not including, `stop`. With one argument, it starts at `0`.

```python
print(list(range(4)), list(range(2, 5)), list(range(10, 0, -3)))
```

```text
[0, 1, 2, 3] [2, 3, 4] [10, 7, 4, 1]
```

### `enumerate(items, start: int = 0)`

Gives pairs of a number and an item.

```python
for number, name in enumerate(["Ann", "Bob"], start=1):
    print(number, name)
```

```text
1 Ann
2 Bob
```

### `zip(a, b, ...)`

Goes through several collections side by side. It stops at the end of the shortest one.

```python
for name, age in zip(["Ann", "Bob", "Cid"], [31, 25]):
    print(name, age)
```

```text
Ann 31
Bob 25
```

### `map(function, items) -> list[T]`

Calls a function with each item, and gives a list of the results. In Python it gives an iterator.

```python
print(map(lambda n: n * 2, [1, 2, 3]), map(int, ["4", "5"]))
```

```text
[2, 4, 6] [4, 5]
```

### `filter(function, items) -> list[T]`

Gives a list of the items for which the function gives true.

```python
print(filter(lambda n: n % 2 == 0, [1, 2, 3, 4]))
```

```text
[2, 4]
```

### `all(items) -> bool`

Is every item true? It stops at the first one that isn't. For no items at all, the answer is `True`.

```python
print(all([True, True]), all(n > 0 for n in [1, -1]), all([1, 2]))
```

```text
True False True
```

### `any(items) -> bool`

Is at least one item true? It stops at the first one that is.

```python
print(any([False, True]), any(n > 5 for n in [1, 2]))
```

```text
True False
```

### `iter(items) -> Iterator[T]`

Gives an iterator, to step through items by hand with `next`.

### `next(iterator, default=None)`

Gives the next item. At the end it gives `default`, or raises `StopIteration` if you gave none.

```python
steps = iter([10, 20])
print(next(steps), next(steps), next(steps, -1))
```

```text
10 20 -1
```

## Input and output

### `print(*values, sep: str = " ", end: str = "\n", file: File = sys.stdout)`

Writes values, with `sep` between them and `end` after them.

```python
print("a", 1, 2.5, None, [True])
print("a", "b", sep="-", end="!\n")
```

```text
a 1 2.5 None [True]
a-b!
```

Use `file=sys.stderr` for messages that aren't part of the result, or an open file.

### `input(prompt: str = "") -> str`

Shows the prompt, waits for a line, and gives it without the line end. If there is nothing left to read, it raises `EOFError`.

```python
name = input("Your name: ")
age = int(input("Your age: "))
print(f"{name} will be {age + 1}")
```

### `open(path: str, mode: str = "r") -> File`

Opens a text file. Use it with `with`, which closes the file for you. See [Files](file.md).

## Look at a value

### `repr(x: T) -> str`

Gives the text of a value as you would write it in a program: a text gets quotes.

```python
print(repr("it's"), repr("a\nb"), repr(["x"]))
```

```text
"it's" 'a\nb' ['x']
```

### `format(x, spec: str) -> str`

Gives a value as text in a [format](../06-text.md#f-strings), as in an f-string.

```python
print(format(1234.5, ",.2f"), format(7, "03"), format("ab", ">5"))
```

```text
1,234.50 007    ab
```

### `isinstance(x, T) -> bool`

Is `x` a `T`? Inside the `if`, Rat then knows the type.

```python
def show(x: int | str) -> str:
    if isinstance(x, int):
        return f"number {x + 1}"
    return f"text {x.upper()}"


print(show(1), show("hi"))
```

```text
number 2 text HI
```

### `type(x).__name__`

Gives the name of the type of a value.

```python
print(type(3).__name__, type("a").__name__, type(ValueError("x")).__name__)
```

```text
int str ValueError
```

### `hash(x) -> int`

Gives a number for a value, the same for equal values. It is different each time the program runs, so don't store it.

```python
print(hash("tea") == hash("t" + "ea"))
```

```text
True
```
