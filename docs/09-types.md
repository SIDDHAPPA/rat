# 9. Types

Rat knows the type of everything before the program runs. You write types for parameters, fields and empty collections. Rat works out the rest.

| Type | Meaning |
|---|---|
| `int` `float` `bool` `str` `None` | basic values |
| `list[T]` `dict[K, V]` `set[T]` | collections |
| `tuple[A, B]` | a fixed number of values |
| `T \| None`, `Optional[T]` | a value or nothing |
| `int \| str`, `Union[int, str]` | one of several types |
| `Callable[[A, B], R]` | a function |
| `Iterator[T]` | a generator |
| `File` | an open file |
| `Task[T]`, `Mutex[T]` | see [Threads and `async`](12-concurrency.md) |
| a class, enum or protocol | |

An `int` can be used where a `float` is expected. Other conversions are written out: `str(n)`, `int(text)`.

## Values that can be missing

`T | None` can be a `T` or `None`. Check it before you use it. After the check, Rat knows that there is a value.

```python
def find(names: list[str], start: str) -> str | None:
    for n in names:
        if n.startswith(start):
            return n
    return None


def main():
    hit = find(["Ann", "Bob"], "B")
    if hit is not None:
        print(hit.upper())

    miss = find(["Ann", "Bob"], "Z")
    print(miss, miss.upper() if miss else "nobody")
```

```text
BOB
None nobody
```

Forgetting the check is a compile error, so there are no surprises when the program runs:

```python
def main():
    ages = {"Ann": 30}
    age = ages.get("Bob")
    print(age + 1)
```

```text
error: can't add `int | None` and `int`
  --> example.rat:4:11
   |
 4 |     print(age + 1)
   |           ^^^^^^^
   = help: `age` might be None; check `if age is not None:` first
```

These all count as a check: `if x is not None:`, `if x:`, `if x is None: return`, `while node:`, `x is not None and x > 3`, and giving it a value, as in `if xs is None: xs = []`.

## Unions

A value of `int | str` can be either. Use `isinstance` or `match` to find out which.

```python
def double(v: int | str) -> int | str:
    if isinstance(v, int):
        return v * 2
    return v + v


print(double(4), double("ab"))
mixed: list[int | str] = [1, "two", 3]
print(sum([x for x in mixed if isinstance(x, int)]))
```

```text
8 abab
4
```

Printing, `==`, `in`, `str(x)`, `int(x)` and `float(x)` work without a check. A union can't contain two kinds of list, dict, set or tuple, or a type parameter, and can't be a dict key or set item.

## Names for types

```python
type Row = list[int]
Grid = list[Row]
UserId = NewType("UserId", int)


def total(g: Grid) -> int:
    return sum([sum(row) for row in g])


def show(id: UserId) -> str:
    return f"#{id}"


print(total([[1, 2], [3]]), show(UserId(7)))
```

```text
6 #7
```

## Generics

A type parameter stands for a type that is chosen when the function or class is used.

```python
class Stack[T]:
    items: list[T]

    def push(self, item: T) -> None:
        self.items.append(item)

    def pop(self) -> T | None:
        return self.items.pop() if self.items else None


def largest[T](xs: list[T]) -> T:
    best = xs[0]
    for x in xs:
        if x > best:
            best = x
    return best


s: Stack[str] = Stack([])
s.push("a")
s.push("b")
print(s.pop(), s.pop(), s.pop())
print(largest([3, 9, 2]), largest(["fig", "pear"]))
```

```text
b a None
9 pear
```

## Protocols

A protocol names the methods that a class needs. Any class that has them fits, without saying so.

```python
class Drawable(Protocol):
    def draw(self) -> str: ...


class Circle:
    radius: int

    def draw(self) -> str:
        return f"circle {self.radius}"


class Label:
    text: str

    def draw(self) -> str:
        return f"label {self.text}"


def render[T: Drawable](item: T) -> str:
    return "<" + item.draw() + ">"


print(render(Circle(2)), render(Label("hi")))
things: list[Drawable] = [Circle(1), Label("x")]
for t in things:
    print(t.draw())
```

```text
<circle 2> <label hi>
circle 1
label x
```

Generic protocols, `async` methods in protocols, and inheritance with generic classes aren't supported yet.

## Lists of subclasses

A `Dog` can be used as an `Animal`, but a `list[Dog]` isn't a `list[Animal]`, because someone could add a cat to it. Write the type down when you make the list: `pets: list[Animal] = [Dog("Rex")]`.

Next: [Errors and exceptions](10-errors.md)
