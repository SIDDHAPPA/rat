# Compile errors

Rat checks a program before it runs. If something doesn't fit, it shows the place and often how to fix it. `rat check file.rat` only checks, which is quicker than running.

```python
def double(n: int) -> int:
    return n * 2


print(double("4"))
```

```text
error: expected `int`, got `str`
  --> example.rat:5:14
   |
 5 | print(double("4"))
   |              ^^^
```

The first line says what is wrong. Below it are the file, the line, the column, and the code with a mark under the problem. Start with the first error; the others are often caused by it.

## Types

### A parameter needs a type

```python
def greet(name):
    print("Hello", name)


greet("Ann")
```

```text
error: parameter `name` needs a type, e.g. `name: int`
  --> example.rat:1:11
   |
 1 | def greet(name):
   |           ^^^^
```

Write the type after the name: `name: str`.

### A variable changes its type

```python
answer = 42
answer = "forty-two"
```

```text
error: `answer` was int, now str
  --> example.rat:2:1
   |
 2 | answer = "forty-two"
   | ^^^^^^
```

A variable keeps its first type. Use a second variable, or allow both from the start: `answer: int | str = 42`.

### Text and numbers don't mix

```python
count = 3
print("Items: " + count)
```

```text
error: can't add `str` and `int`
  --> example.rat:2:7
   |
 2 | print("Items: " + count)
   |       ^^^^^^^^^^^^^^^^^
   = help: convert with str(...)
```

Use an f-string, `f"Items: {count}"`, or turn the number into text with `str(count)`.

### Different types in one list

```python
row = ["tea", 2.5]
```

```text
error: list elements must have the same type: expected `str`, got `float`
  --> example.rat:1:15
   |
 1 | row = ["tea", 2.5]
   |               ^^^
   = help: write `xs: list[float | str] = [...]`
```

If the values belong together, use a tuple, `("tea", 2.5)`, or a class. Otherwise, name both types: `row: list[str | float] = ["tea", 2.5]`.

### An empty list without a type

```python
def main():
    xs = []
    print(len(xs))
```

```text
error: can't tell what type of items `xs` holds; write `xs: list[int] = []`
  --> example.rat:2:5
   |
 2 |     xs = []
   |     ^^
```

If nothing shows what the list is for, write its type: `xs: list[int] = []`.

### A `list` that holds different things in different calls

```python
def show(xs: list) -> None:
    print(xs)


show([1, 2])
show(["a"])
```

```text
error: this `list` holds different things in different calls: `int` and `str`
  --> example.rat:1:14
   |
 1 | def show(xs: list) -> None:
   |              ^^^^
   = help: write its type, and use another function for the other calls
```

`list` without an item type gets the one that the calls pass, so they have to agree. A function for any item type is written `def show[T](xs: list[T])`.

## None

### Something might be None

```python
def find(names: list[str], start: str) -> str | None:
    for name in names:
        if name.startswith(start):
            return name
    return None


print(find(["Ann"], "A").upper())
```

```text
error: `str | None` has no method `upper`
  --> example.rat:8:7
   |
 8 | print(find(["Ann"], "A").upper())
   |       ^^^^^^^^^^^^^^^^^^^^^^^^
```

Store the result, and check it with `if found is not None:` before you use it.

## Variables

### A variable might not be set

```python
def sign(n: int) -> str:
    if n > 0:
        text = "plus"
    elif n < 0:
        text = "minus"
    return text


print(sign(0))
```

```text
error: `text` might not be set here (it's only assigned inside an `if`)
  --> example.rat:6:12
   |
 6 |     return text
   |            ^^^^
   = help: give `text` a value before that
```

There is a way through the function on which the variable never gets a value: here, when `n` is `0`. Add an `else`, or set a value before the `if`.

### A name doesn't exist

```python
total = 5
print(totl)
```

```text
error: `totl` is not defined
  --> example.rat:2:7
   |
 2 | print(totl)
   |       ^^^^
   = help: did you mean `total`?
```

Mostly a typing mistake, or a missing `import`.

## Copies

### A change would only reach one copy

```python
def main():
    a = [1, 2]
    b = a
    b.append(3)
    print(a)
```

```text
error: this changes `b`, but not `a`, which has its own copy
  --> example.rat:4:5
   |
 4 |     b.append(3)
   |     ^^^^^^^^^^^
   = help: in Python they are one object: change it through one name only, or put the changed value back. If you want a copy, write `copy.deepcopy(...)`
```

In Python, `a` and `b` would be one list. In Rat they are two. Use only one of the names, or write `b = a.copy()` if you want two lists. See [Two names for one object](15-differences-from-python.md#two-names-for-one-object).

## match

### A case is missing

```python
class Light(Enum):
    Red
    Green


def go(light: Light) -> bool:
    match light:
        case Light.Green:
            return True


print(go(Light.Red))
```

```text
error: non-exhaustive match on `Light`: missing Light.Red
  --> example.rat:7:5
   |
 7 |     match light:
   |     ^^^^^^^^^^^^
```

Add the missing `case`, or `case _:` for everything else.

## Functions and methods

### Wrong number of arguments

```python
def area(width: float, height: float) -> float:
    return width * height


print(area(2.0))
```

```text
error: missing required argument `height` for `area`
  --> example.rat:5:7
   |
 5 | print(area(2.0))
   |       ^^^^^^^^^
```

### No such method

```python
xs = [1, 2]
xs.push(3)
```

```text
error: `list` has no method `push`
  --> example.rat:2:1
   |
 2 | xs.push(3)
   | ^^^^^^^^^^
   = help: supported list methods: append, pop, insert, extend, reverse, sort, clear, copy, index, count, remove
```

All methods are in the [library](14-standard-library.md): for a list, see [`list`](library/list.md).

## If Rat says it generated wrong Rust code

"Rat generated Rust code that didn't compile" means that you found a mistake in Rat, not in your program. Please [report it](https://github.com/SIDDHAPPA/rat/issues) with your program.
