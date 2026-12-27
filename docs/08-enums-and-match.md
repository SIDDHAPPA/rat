# 8. Enums and `match`

## Simple enums

```python
class Color(Enum):
    RED = 1
    GREEN = 2
    BLUE = 3


c = Color.GREEN
print(c, c.name, c.value, Color(3), c == Color.GREEN)
for color in Color:
    print(color.name, end=" ")
print()
```

```text
Color.GREEN GREEN 2 Color.BLUE True
RED GREEN BLUE 
```

`auto()` numbers the members for you. Enums can have methods, and can be dict keys. Writing `from enum import Enum, auto` is allowed, but not needed for `Enum`.

```python
from enum import Enum, auto


class Light(Enum):
    RED = auto()
    GREEN = auto()

    def next(self) -> Light:
        return Light.GREEN if self == Light.RED else Light.RED


print(Light.RED.next(), Light.GREEN.value)
```

```text
Light.GREEN 2
```

## Enums that carry data

The variants of an enum can have values of their own. Python doesn't have these.

```python
class Shape(Enum):
    Circle(radius: float)
    Rect(width: float, height: float)
    Empty


def area(s: Shape) -> float:
    match s:
        case Shape.Circle(r):
            return 3.14159 * r * r
        case Shape.Rect(w, h):
            return w * h
        case Shape.Empty:
            return 0.0


for s in [Shape.Circle(1.0), Shape.Rect(2.0, 3.0), Shape.Empty]:
    print(f"{area(s):.2f}")
```

```text
3.14
6.00
0.00
```

A variant can contain the enum itself, which is handy for things like expressions:

```python
class Expr(Enum):
    Num(value: int)
    Add(left: Expr, right: Expr)
    Mul(left: Expr, right: Expr)


def evaluate(e: Expr) -> int:
    match e:
        case Expr.Num(n):
            return n
        case Expr.Add(a, b):
            return evaluate(a) + evaluate(b)
        case Expr.Mul(a, b):
            return evaluate(a) * evaluate(b)


print(evaluate(Expr.Add(Expr.Num(1), Expr.Mul(Expr.Num(2), Expr.Num(3)))))
```

```text
7
```

## Every case has to be covered

If a `match` on an enum, `bool` or union forgets a case, the program doesn't compile:

```python
class Answer(Enum):
    YES = 1
    NO = 2


def text(a: Answer) -> str:
    match a:
        case Answer.YES:
            return "yes"


print(text(Answer.YES))
```

```text
error: non-exhaustive match on `Answer`: missing Answer.NO
  --> example.rat:7:5
   |
 7 |     match a:
   |     ^^^^^^^^
```

## Patterns

```python
def number(n: int) -> str:
    match n:
        case 0:
            return "zero"
        case 1 | 2 | 3:
            return "a few"
        case x if x < 0:
            return "negative"
        case _:
            return "many"


def place(p: tuple[int, int]) -> str:
    match p:
        case (0, 0):
            return "origin"
        case (x, 0):
            return f"on the x axis at {x}"
        case (x, y):
            return f"at {x}, {y}"


class Dog:
    name: str


def kind(v: int | str | Dog) -> str:
    match v:
        case int():
            return "a number"
        case str(s):
            return f"the text {s}"
        case Dog(name=n):
            return f"a dog called {n}"


print(number(0), number(2), number(-5), number(50))
print(place((0, 0)), place((4, 0)), place((1, 2)))
print(kind(3), kind("hi"), kind(Dog("Rex")))
```

```text
zero a few negative many
origin on the x axis at 4 at 1, 2
a number the text hi a dog called Rex
```

| Pattern | Matches |
|---|---|
| `0`, `"yes"`, `True` | this value |
| `Color.RED` | this enum member |
| `Shape.Circle(r)` | this variant; `r` gets its value |
| `(a, 0)` | a tuple, part by part |
| `int()`, `str(s)` | a type of a union |
| `Dog(name=n)` | an object of the class |
| `A \| B` | one of several |
| `x` | anything; `x` gets the value |
| `_` | anything |
| `... if condition` | only if the condition is true too |

The first pattern that matches is used. Names in a pattern get copies.

Next: [Types](09-types.md)
