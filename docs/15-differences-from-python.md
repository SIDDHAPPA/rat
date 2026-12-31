# 15. Differences from Python

Rat looks like Python, and most simple programs give the same output in both. It is still its own language. Where Rat can't do the same as Python, it aims to show an error instead of giving another result.

## At a glance

| | Python | Rat |
|---|---|---|
| Types | checked while running | checked before running |
| A variable | can change its type | keeps one type |
| Parameters | types optional | types needed; `list` alone is enough if the calls show what it holds |
| `int` | any size | 64 bits, `OverflowError` beyond; any size with [`--big-ints`](library/numbers.md#whole-numbers-of-any-size) |
| `b = a` for a list | second name for one list | a copy; an error where it matters |
| `set` | no fixed order | sorted |
| `map`, `filter` | lazy | give a list |
| An `int` where a `float` is expected | stays an `int`: `0` | becomes a `float`: `0.0` |
| `2 ** n` for a negative `n` in a variable | a `float` | `ValueError`; write `2.0 ** n` (`2 ** -1` works) |
| Line ends in files on Windows | writes `\r\n` | writes `\n`, as on every system |
| Runs as | interpreted | native program |
| Python packages | yes | through an installed Python, [with limits](guides/python-packages.md) |

## Whole numbers become `float`

In Python, `x: float` is only a note, and `x` can still hold an `int`. In Rat it is always a `float`. The value is the same, but it is printed with `.0`:

```python
def half(x: float) -> float:
    if x == 0:
        return x
    return x / 2


print(half(0), half(3))
print([1, 2.5])
```

```text
0.0 1.5
[1.0, 2.5]
```

Python prints `0 1.5` and `[1, 2.5]`. The same happens to fields, results and items of lists that are `float`. If the output has to look the same in both, write `float(0)` or `0.0` in the Python program too, or choose the format: `f"{x:.1f}"`.

## Two names for one object

This is the most important difference. In Python, `b = a` gives a list a second name, and a change through one name shows up through the other. Rat has no garbage collector, so `b` is a copy. Where that would change what your program does, it doesn't compile:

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

Say what you mean instead:

```python
def main():
    a = [1, 2]
    b = a.copy()
    b.append(3)
    print(a, b)
```

```text
[1, 2] [1, 2, 3]
```

These work as in Python, because Rat can follow them:

```python
class Person:
    name: str
    age: int


def birthday(p: Person) -> None:
    p.age += 1


def main():
    people = [Person("Ann", 30), Person("Bob", 40)]
    birthday(people[0])
    first = people[0]
    first.age += 1
    for p in people:
        p.age += 100
    print([p.age for p in people])
```

```text
[132, 140]
```

### Lists that an object stores

An object that stores a list has its own copy. If the list is then changed in one place and read in the other, that is an error too:

```python
class Team:
    def __init__(self, members: list[str]) -> None:
        self.members = members

    def add(self, name: str) -> None:
        self.members.append(name)


def main():
    names = ["Ann"]
    team = Team(names)
    team.add("Bob")
    print(names)
```

```text
error: this changes `team.members`, but not `names`, which has its own copy
  --> example.rat:12:5
    |
 12 |     team.add("Bob")
    |     ^^^^^^^^^^^^^^^
    = help: in Python they are one object: change it through one name only, or put the changed value back. If you want a copy, write `copy.deepcopy(...)`
```

Store a copy with `self.members = members[:]`, or use only `team.members` afterwards.

### Values that a method returns

A method that returns a list from inside its object gives a copy of it. Changing that copy is an error if the program uses the original again:

```python
class Box:
    def __init__(self) -> None:
        self.rows = [[1], [2]]

    def get(self, i: int) -> list[int]:
        return self.rows[i]


def main():
    box = Box()
    box.get(0).append(9)
    print(box.rows)
```

```text
error: this changes the value that `get` gives, but not `box.rows[...]`, which has its own copy
  --> example.rat:11:5
    |
 11 |     box.get(0).append(9)
    |     ^^^^^^^^^^^^^^^^^^^^
    = help: in Python they are one object. Change the original itself, such as `box.rows[0].append(x)`, or do that in a method of its class. If you want a copy, write `copy.deepcopy(...)`
```

Change the original itself with `box.rows[0].append(9)`, or write a method that does it, such as `box.add(0, 9)`. The same holds for items from `a, b = rows`, `[r for r in rows]`, `rows + more` and generators.

### Lists in an `Any`

A list that you put in a variable of type `Any`, or take out of one into a variable with a type, is a copy as well. Rat gives an error where a change would get lost.

### Items that are the same list

In Python, `[[0] * 3] * 3` is one row, three times. In Rat it would be three rows, so changing one of them is an error. Write `[[0] * 3 for _ in range(3)]`. It is the same if you append one list several times: write `rows.append(row[:])`.

### Nodes are shared

Objects of a class that can contain objects of the same class, such as `next: Node | None` or `children: list[Node]`, are shared as in Python. Linked lists, trees and graphs work the usual way, with `prev` and `parent` links and with `is`:

```python
class Node:
    value: int
    next: Node | None = None


head = Node(1)
tail = head
for v in [2, 3]:
    tail.next = Node(v)
    tail = tail.next

cur: Node | None = head
while cur is not None:
    print(cur.value, end=" ")
    cur = cur.next
print()
```

```text
1 2 3 
```

The memory of nodes that point at each other in a circle is only freed when the program ends. Nodes are not shared if their class has subclasses, a base class or a protocol, is frozen, is given to an `extern` function, or if the program uses `async`, `spawn` or `Mutex`. The rule about two names applies to those.

## Variables

- A variable must be set on every path before it is read.
- Two functions, classes, methods, fields or parameters can't have the same name.
- A variable that starts as `None` gets its type from the next value.

## Functions

- A `lambda` copies the variables that it uses from its function when it is created.
- A default value is made once and shared by all calls, as in Python. In a function inside another function, a default value can only be a constant, and changing it is an error.
- If a list or dict changes after `it = iter(xs)`, `zip(xs, ys)` or `d.keys()` was stored in a variable, reading that variable is an error where Rat can't follow the change. Make it again after the change.
- `"\N{BULLET}"` is an error. Write the character itself, or `"\u2022"`.
- One variable can't be given to two parameters that both change it.
- All values of `**options` have one type, and `f(**d)` needs a function with a `**` parameter.
- A list given as `*xs` to ordinary parameters must have exactly as many values as there are parameters left. This is checked when the program runs.
- Generators get copies of their arguments. If a loop leaves a generator early, the `finally` blocks in the generator don't run.

## Classes

- Set a class variable through its class: `C.count = 1`.
- `obj.items.append(1)` works for a property `items` that only does `return self._items`. A property that does more gives a copy, so changing that is an error.
- `isinstance` tells Rat the type of a variable. For `pets[0]` or a field, store it in a variable first.
- `is` works for `None`, enum members, `bool`s and nodes. Use `==` for everything else.

## Not supported yet

- `bytearray`
- `except SystemExit` (`raise SystemExit(1)` works, and is the same as `sys.exit(1)`)
- classes inside classes
- default values in a `lambda`
- `x = yield`, and `yield` in an `async def`
- generic protocols, `async` methods in protocols, inheritance with generic classes
- `text.format(x)` where `text` is a variable
- `a, b = zip(*rows)`; `for col in zip(*rows)` works

Limits of single modules are listed in the [standard library](14-standard-library.md).

Next: [Language reference](16-reference.md)
